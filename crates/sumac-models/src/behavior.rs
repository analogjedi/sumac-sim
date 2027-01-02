/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Sources whose voltage, current or charge is given by an expression.
//!
//! Newton updates are not limited here, as nothing is known about the shape of
//! the expression. ngspice does the same.

use crate::card::{multiplier, Cards};
use crate::linear::{resistor_noise, ResistorNoise, RESISTOR};
use crate::{branch_current, error, only};
use sumac_circuit::{Circuit, DeviceId, Kind, Quantity};
use sumac_device::{
    first_change, BuildError, DeviceBatch, DeviceBuilder, EvalCx, EvalFlags, EvalOut, Jumps, Limiting, NoiseSource, Paths,
    Rule, System, Topology, Unknown, Unnoticed, GROUND_UNKNOWN,
};
use sumac_expr::{BinOp, Expr, Program};
use sumac_num::real;
use std::collections::BTreeMap;
use std::ops::Range;

/// Builder for behavioural voltage, current and charge sources.
pub struct Behavioral;

/// What the expression gives.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Gives {
    Voltage,
    Current,
    Charge,
}

/// Matrix entries of a source that fixes a voltage and of its current, the third unknown.
const WIRING: [(u8, u8); 4] = [(0, 2), (1, 2), (2, 0), (2, 1)];
/// Local unknowns are numbered with a byte.
const MAX_INPUTS: usize = 250;
const FEW_INPUTS: usize = 8;
/// Changes of state too small to count that are looked at one by one in a step.
const MANY: usize = 100;

impl DeviceBuilder for Behavioral {
    fn claims(&self, circuit: &Circuit, dev: DeviceId) -> bool {
        matches!(circuit.devices[dev as usize].kind, Kind::BehavioralV | Kind::BehavioralI | Kind::BehavioralQ)
    }

    fn build(&self, circuit: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        // Sources with the same number of inputs have the same matrix pattern.
        let mut groups: BTreeMap<(Gives, usize), Expressions> = BTreeMap::new();
        let mut cards = Cards::new(circuit, &RESISTOR);
        for &device in devs {
            let d = &circuit.devices[device as usize];
            let resistor = d.behavior.as_ref().is_some_and(|b| b.resistance.is_some());
            let (gives, known): (_, &[&str]) = match d.kind {
                Kind::BehavioralV => (Gives::Voltage, &[]),
                Kind::BehavioralI if resistor => (Gives::Current, &["m", "noisy", "l", "w", "copies", "temp", "dtemp"]),
                Kind::BehavioralI => (Gives::Current, &["m"]),
                _ => (Gives::Charge, &["m"]),
            };
            only(d, known)?;
            let [p, n] = d.nodes[..] else {
                return Err(error(d, format!("needs 2 nodes, has {}", d.nodes.len())));
            };
            let behavior = d.behavior.as_ref().ok_or_else(|| error(d, "has no expression"))?;
            let count = behavior.inputs.len();
            for program in [Some(&behavior.program), behavior.resistance.as_ref()].into_iter().flatten() {
                if count != program.n_inputs() {
                    return Err(error(d, format!("gives {count} of {} inputs", program.n_inputs())));
                }
            }
            if count > MAX_INPUTS {
                return Err(error(d, format!("depends on {count} quantities, at most {MAX_INPUTS} are supported")));
            }

            let group = groups.entry((gives, count)).or_insert_with(|| Expressions::new(gives, count));
            let index = &mut group.topology.index;
            index.extend([p, n]);
            if gives == Gives::Voltage {
                index.push(sys.branch_unknown(circuit, device));
            }
            for input in &behavior.inputs {
                let (unknown, constant) = match *input {
                    Quantity::Voltage(node) => (node, None),
                    Quantity::Current(source) => (branch_current(circuit, d, source, sys)?, None),
                    // Not unknowns. Whatever is derived with respect to ground
                    // is ignored, so ground can stand for them.
                    Quantity::Time => (GROUND_UNKNOWN, Some(Constant::Time)),
                    Quantity::Temperature => (GROUND_UNKNOWN, Some(Constant::Value(circuit.options.temp))),
                };
                index.push(unknown);
                group.inputs.push(constant.map_or(Input::Unknown(unknown), Input::Constant));
            }
            group.topology.devices.push(device);
            group.topology.cost_ns = group.topology.cost_ns.max(20.0 + 3.0 * behavior.program.len() as f64);
            // One number to say that there is something to remember, then the states.
            if behavior.program.n_states() > 0 {
                group.topology.n_memory = group.topology.n_memory.max(1 + behavior.program.n_states());
            }
            if behavior.resistance.is_none() && behavior.program.can_divide_by_zero() {
                group.dividing.push(group.programs.len());
            }
            group.programs.push(behavior.program.clone());
            group.resistances.push(behavior.resistance.clone());
            let m = multiplier(d)?;
            group.multipliers.push(m);
            // A resistor whose value is an expression has the noise of any other.
            let copies = m * d.params.get_or("copies", 1.0);
            group.noise.push(if resistor && copies > 0.0 {
                let card = d.model.map(|_| cards.of(d)).transpose()?;
                resistor_noise(circuit, d, card, copies)?
            } else {
                None
            });
        }
        sys.batches.extend(groups.into_values().map(|g| Box::new(g) as Box<dyn DeviceBatch>));
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Constant {
    Time,
    Value(f64),
}

#[derive(Clone, Copy)]
enum Input {
    Unknown(Unknown),
    Constant(Constant),
}

/// Sources of one kind with equally many inputs. Their local unknowns are the
/// two nodes, the current if they fix the voltage, and the inputs.
struct Expressions {
    gives: Gives,
    count: usize,
    topology: Topology,
    programs: Vec<Program>,
    /// Of resistors: the expression for the resistance.
    resistances: Vec<Option<Program>>,
    /// Of those whose resistance is held: the expression for the current that belongs into
    /// `programs`.
    own: BTreeMap<usize, Program>,
    /// `count` for each source.
    inputs: Vec<Input>,
    multipliers: Vec<f64>,
    /// Of resistors that make noise.
    noise: Vec<Option<ResistorNoise>>,
    /// The sources that may divide by 0. A resistor is none: 1e-12 ohms in place of 0 are a closed
    /// contact, and 1e12 ohms in place of 1/0 an open one, as they are meant.
    dividing: Vec<usize>,
}

impl Expressions {
    fn new(gives: Gives, count: usize) -> Expressions {
        let first = if gives == Gives::Voltage { 3 } else { 2 };
        let inputs = (0..count).map(|k| (first + k) as u8);
        let jacobian = if gives == Gives::Voltage {
            WIRING.into_iter().chain(inputs.map(|k| (2, k))).collect()
        } else {
            inputs.clone().map(|k| (0, k)).chain(inputs.map(|k| (1, k))).collect()
        };
        let topology = Topology {
            devices: Vec::new(),
            n_local: first + count,
            n_private: 0,
            index: Vec::new(),
            jacobian,
            block: 1,
            n_limit: 0,
            n_memory: 0,
            cost_ns: 0.0,
        };
        Expressions {
            gives,
            count,
            topology,
            programs: Vec::new(),
            resistances: Vec::new(),
            own: BTreeMap::new(),
            inputs: Vec::new(),
            multipliers: Vec::new(),
            noise: Vec::new(),
            dividing: Vec::new(),
        }
    }

    /// Room for the inputs of one source. Clearing it for as many as there could ever be
    /// takes longer than most expressions.
    fn room<'a>(&self, few: &'a mut [f64; FEW_INPUTS], many: &'a mut Vec<f64>) -> &'a mut [f64] {
        if self.count <= FEW_INPUTS {
            return few;
        }
        many.resize(self.count, 0.0);
        many
    }

    /// Fill `values` with the inputs of source `i`.
    fn gather<'a>(&self, cx: &EvalCx<'_>, i: usize, values: &'a mut [f64]) -> &'a [f64] {
        self.gather_at(cx.x, cx.time, i, values)
    }

    fn gather_at<'a>(&self, x: &[f64], time: f64, i: usize, values: &'a mut [f64]) -> &'a [f64] {
        let values = &mut values[..self.count];
        for (v, input) in values.iter_mut().zip(&self.inputs[i * self.count..]) {
            *v = match *input {
                Input::Unknown(u) => x[u as usize],
                Input::Constant(Constant::Time) => time,
                Input::Constant(Constant::Value(v)) => v,
            };
        }
        values
    }

    /// What the expression of source `i` gives, and its derivatives if asked for, in
    /// the states that `memory` holds, if any. `new_memory` receives those that the
    /// inputs ask for.
    fn result(
        &self,
        i: usize,
        inputs: &[f64],
        slopes: Option<&mut [f64]>,
        memory: Option<&[f64]>,
        new_memory: &mut [f64],
    ) -> f64 {
        let program = &self.programs[i];
        let n = program.n_states();
        if n == 0 {
            return match slopes {
                Some(slopes) => program.eval(inputs, slopes),
                None => program.value(inputs),
            };
        }
        new_memory.fill(0.0);
        new_memory[0] = 1.0;
        let states = memory.filter(|m| m[0] != 0.0).map(|m| &m[1..=n]);
        program.held(inputs, slopes, states, &mut new_memory[1..=n])
    }

    fn eval_in(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>, held: bool) -> EvalFlags {
        let (n_local, n_entries) = (self.topology.n_local, self.topology.jacobian.len());
        let m = self.topology.n_memory;
        let (mut few, mut many) = ([0.0; FEW_INPUTS], Vec::new());
        let values = self.room(&mut few, &mut many);
        for (slot, i) in blocks.enumerate() {
            let f = &mut out.f[slot * n_local..][..n_local];
            let memory = held.then(|| &out.memory[slot * m..][..m]);
            let new_memory = &mut out.new_memory[slot * m..][..m];
            if !cx.derivatives {
                let y = self.result(i, self.gather(cx, i, values), None, memory, new_memory);
                f.fill(0.0);
                let q = &mut out.q[slot * n_local..][..n_local];
                if cx.charges {
                    q.fill(0.0);
                }
                let flow = self.multipliers[i] * y;
                match self.gives {
                    Gives::Voltage => {
                        let local = |k: usize| cx.x[self.topology.index[i * n_local + k] as usize];
                        f[..3].copy_from_slice(&[local(2), -local(2), local(0) - local(1) - y]);
                    }
                    Gives::Current => (f[0], f[1]) = (flow, -flow),
                    Gives::Charge if cx.charges => (q[0], q[1]) = (flow, -flow),
                    Gives::Charge => {}
                }
                continue;
            }
            let j = &mut out.j[slot * n_entries..][..n_entries];
            if self.gives == Gives::Voltage {
                let local = |k: usize| cx.x[self.topology.index[i * n_local + k] as usize];
                let (fixed, slopes) = j.split_at_mut(WIRING.len());
                let v = self.result(i, self.gather(cx, i, values), Some(slopes), memory, new_memory);
                fixed.copy_from_slice(&[1.0, -1.0, 1.0, -1.0]);
                slopes.iter_mut().for_each(|s| *s = -*s);
                f.fill(0.0);
                f[..3].copy_from_slice(&[local(2), -local(2), local(0) - local(1) - v]);
                if cx.charges {
                    out.q[slot * n_local..][..n_local].fill(0.0);
                    out.jc[slot * n_entries..][..n_entries].fill(0.0);
                }
                continue;
            }
            f.fill(0.0);
            j.fill(0.0);
            let (rows, entries) = if self.gives == Gives::Current {
                if cx.charges {
                    out.q[slot * n_local..][..n_local].fill(0.0);
                    out.jc[slot * n_entries..][..n_entries].fill(0.0);
                }
                (f, j)
            } else if cx.charges {
                (&mut out.q[slot * n_local..][..n_local], &mut out.jc[slot * n_entries..][..n_entries])
            } else {
                continue;
            };
            let (into, out_of) = entries.split_at_mut(self.count);
            let m = self.multipliers[i];
            let y = m * self.result(i, self.gather(cx, i, values), Some(into), memory, new_memory);
            rows.fill(0.0);
            (rows[0], rows[1]) = (y, -y);
            for (a, b) in into.iter_mut().zip(out_of) {
                *a *= m;
                *b = -*a;
            }
        }
        EvalFlags::default()
    }
}

/// Whether a resistance is none that thermal noise could come from. The operating point asks
/// something else of the same number: with less than 0 ohms, and not with 0, a resistor delivers
/// power.
fn is_none(resistance: f64) -> bool {
    resistance <= 0.0
}

/// An expression as a function of time alone.
struct OfTime<'a, F> {
    program: &'a Program,
    values: &'a mut [f64],
    is_time: F,
}

impl<F: Fn(usize) -> bool> OfTime<'_, F> {
    fn at(&mut self, t: f64) -> f64 {
        for k in (0..self.values.len()).filter(|&k| (self.is_time)(k)) {
            self.values[k] = t;
        }
        self.program.value(self.values)
    }

    /// Longest step from `t` on, at most `dt`, that a straight line describes
    /// to within `part` of the range of values in `seen`, which grows by what
    /// is found on the way.
    fn straight(mut self, t: f64, dt: f64, part: f64, seen: &mut [f64; 2]) -> f64 {
        if self.follows_a_line(t, dt, part, seen) {
            return dt;
        }
        let (mut good, mut bad) = (0.0, dt);
        // Far enough below any feature that a circuit could notice.
        while bad > 1e-9 * dt {
            let h = if good > 0.0 { 0.5 * (good + bad) } else { 0.5 * bad };
            if self.follows_a_line(t, h, part, seen) {
                good = h;
                if good > 0.8 * bad {
                    break;
                }
            } else {
                bad = h;
            }
        }
        good
    }

    /// Whether the function stays near the line between its values at the ends.
    /// An interval counts only when its limits prove it; a point outside
    /// disproves it. Anything else is cut in two.
    fn follows_a_line(&mut self, t: f64, dt: f64, part: f64, seen: &mut [f64; 2]) -> bool {
        const DEPTH: u32 = 40;
        const EFFORT: usize = 4000;
        let ends = [self.at(t), self.at(t + dt)];
        let slope = (ends[1] - ends[0]) / dt;
        let line = |s: f64| ends[0] + slope * (s - t);
        for y in ends {
            *seen = [seen[0].min(y), seen[1].max(y)];
        }
        // Most steps are proved straight by one look at the whole: a curve that meets the
        // line at both ends, with a slope between `low` and `high` of the line's, stays
        // within the triangle of the two.
        if let Some(limits) = self.program.bounds(self.values, &self.is_time, t, t + dt) {
            let (low, high) = (slope - limits.slope[0], limits.slope[1] - slope);
            let off = if low + high > 0.0 { dt * low * high / (low + high) } else { 0.0 };
            if off <= part * (seen[1] - seen[0]) {
                return true;
            }
        }
        let mut open = vec![(t, t + dt, DEPTH)];
        for _ in 0..EFFORT {
            let Some((a, b, depth)) = open.pop() else { return true };
            let middle = 0.5 * (a + b);
            let y = self.at(middle);
            *seen = [seen[0].min(y), seen[1].max(y)];
            let allowed = part * (seen[1] - seen[0]);
            let off = (y - line(middle)).abs();
            if off > allowed {
                return false;
            }
            let Some(limits) = self.program.bounds(self.values, &self.is_time, a, b) else {
                // No limits to be had: samples have to do.
                if depth + 6 > DEPTH {
                    open.extend([(middle, b, depth - 1), (a, middle, depth - 1)]);
                }
                continue;
            };
            let (la, lb) = (line(a), line(b));
            let by_value = (limits.high - la.min(lb)).max(la.max(lb) - limits.low);
            let steepest = (limits.slope[1] - slope).max(slope - limits.slope[0]);
            let by_slope = off + 0.5 * (b - a) * steepest;
            if by_value.min(by_slope) <= allowed {
                continue;
            }
            if depth == 0 || !(a < middle && middle < b) {
                // A jump.
                return false;
            }
            open.extend([(middle, b, depth - 1), (a, middle, depth - 1)]);
        }
        false
    }
}

impl DeviceBatch for Expressions {
    fn topology(&self) -> &Topology {
        &self.topology
    }

    fn eval(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        self.eval_in(cx, blocks, out, false)
    }

    /// A division only. Beyond the edge of a square root the nearest point counts, and rounding
    /// alone may lead there.
    fn fault(&self, x: &[f64], time: f64) -> Option<(usize, &'static str)> {
        if self.dividing.is_empty() {
            return None;
        }
        let (mut few, mut many) = ([0.0; FEW_INPUTS], Vec::new());
        let values = self.room(&mut few, &mut many);
        let divides = |&i: &usize| self.programs[i].divides_by_zero(self.gather_at(x, time, i, values));
        self.dividing.iter().copied().find(divides).map(|i| (i, "division by zero"))
    }

    fn wiring(&self) -> usize {
        if self.gives == Gives::Voltage { WIRING.len() } else { 0 }
    }

    fn jumps(&self) -> Jumps {
        if self.topology.n_memory > 0 {
            Jumps::Perhaps
        } else {
            Jumps::Never
        }
    }

    fn eval_held(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        self.eval_in(cx, blocks, out, true)
    }

    fn first_jump(
        &self,
        at: &dyn Fn(Unknown, f64) -> f64,
        from: f64,
        to: f64,
        memory: &[f64],
        size: Option<Unnoticed<'_>>,
    ) -> Option<f64> {
        let m = self.topology.n_memory;
        let mut first = None;
        for (i, held) in memory.chunks_exact(m.max(1)).enumerate().filter(|(i, m)| self.programs[*i].n_states() > 0 && m[0] != 0.0) {
            let inputs = |t: f64| -> Vec<f64> {
                let input = |input: &Input| match *input {
                    Input::Unknown(u) => at(u, t),
                    Input::Constant(Constant::Time) => t,
                    Input::Constant(Constant::Value(v)) => v,
                };
                self.inputs[i * self.count..][..self.count].iter().map(input).collect()
            };
            let (mut held, mut asked) = (held.to_vec(), vec![0.0; m]);
            let (mut from, mut passed) = (from, 0);
            while let Some(t) = first_change(from, first.unwrap_or(to), |t| {
                self.result(i, &inputs(t), None, Some(&held), &mut asked);
                asked != held
            }) {
                let x = inputs(t);
                let before = self.result(i, &x, None, Some(&held), &mut asked);
                let after = self.programs[i].value(&x);
                let counts = |s: Unnoticed<'_>| {
                    let nodes = &self.topology.index[i * self.topology.n_local..][..2];
                    let (scale, least) = match self.gives {
                        Gives::Voltage => (nodes.iter().fold(0.0, |m, &u| f64::max(m, s.largest[u as usize])), s.voltage),
                        Gives::Current => (0.0, s.current),
                        Gives::Charge => (0.0, s.charge),
                    };
                    let scale = scale.max(before.abs()).max(after.abs());
                    (after - before).abs() > s.part * scale + least
                };
                if size.is_none_or(counts) || t <= from {
                    first = Some(t);
                    break;
                }
                // A fine staircase, no step of which counts.
                passed += 1;
                if passed > MANY {
                    break;
                }
                // Two formulas that meet here: go on from the other one.
                held.copy_from_slice(&asked);
                from = t;
            }
        }
        first
    }

    fn depends_on_x_only(&self) -> bool {
        !self.inputs.iter().any(|i| matches!(i, Input::Constant(Constant::Time)))
    }

    fn acts_by_itself(&self) -> bool {
        !self.depends_on_x_only()
    }

    fn moves_charge_by_itself(&self) -> bool {
        self.gives == Gives::Charge && self.acts_by_itself()
    }

    fn stores_anything(&self) -> bool {
        self.gives == Gives::Charge
    }

    /// Everything else stays as it is while time goes on.
    fn look_ahead(&self, x: &[f64], time: f64, dt: f64, part: f64, seen: &mut [[f64; 2]]) -> f64 {
        let mut limit = dt;
        let (mut few, mut many) = ([0.0; FEW_INPUTS], Vec::new());
        let values = self.room(&mut few, &mut many);
        for (i, seen) in seen.iter_mut().enumerate() {
            let is_time = |k: usize| matches!(self.inputs[i * self.count + k], Input::Constant(Constant::Time));
            if !(0..self.count).any(is_time) {
                continue;
            }
            let cx =
                EvalCx { x, from: &[], time, charges: false, derivatives: false, limiting: Limiting::Off, gmin: 0.0 };
            self.gather(&cx, i, values);
            let f = OfTime { program: &self.programs[i], values: &mut values[..self.count], is_time };
            limit = f.straight(time, limit, part, seen);
        }
        limit
    }

    fn resistance(&self, cx: &EvalCx<'_>, instance: usize) -> Option<f64> {
        let program = self.resistances[instance].as_ref()?;
        let (mut few, mut many) = ([0.0; FEW_INPUTS], Vec::new());
        let values = self.room(&mut few, &mut many);
        Some(program.value(self.gather(cx, instance, values)) / self.multipliers[instance])
    }

    fn hold_resistance(&mut self, instance: usize, ohms: f64, part: f64) {
        if let Some(own) = self.own.remove(&instance) {
            self.programs[instance] = own;
        }
        // See `Behavior::resistance`.
        let Expr::Bin(BinOp::Div, across, r) = self.programs[instance].expr() else { return };
        if part == 1.0 {
            return;
        }
        let mut held = Expr::Num((1.0 - part) * ohms * self.multipliers[instance]);
        // Where all is held, the expression need not give a number.
        if part > 0.0 {
            held = Expr::bin(BinOp::Add, held, Expr::bin(BinOp::Mul, Expr::Num(part), (**r).clone()));
        }
        let current = Program::new(Expr::bin(BinOp::Div, (**across).clone(), held), self.count);
        self.own.insert(instance, std::mem::replace(&mut self.programs[instance], current));
    }

    /// The value of the expression.
    fn internal_names(&self) -> &[&'static str] {
        match self.gives {
            Gives::Voltage => &["v"],
            Gives::Current => &["i"],
            Gives::Charge => &["q"],
        }
    }

    /// The noise of a resistor whose value is an expression. Its resistance is that value,
    /// not the slope that small signals see.
    fn noise(&self, cx: &EvalCx<'_>, instance: usize, out: &mut Vec<NoiseSource>) {
        let Some(noise) = &self.noise[instance] else { return };
        let source = |white, flicker, label| NoiseSource { from: 0, to: 1, white, flicker, exponent: noise.exponent, label };
        // A value that is not a number is left for the engine to refuse.
        if let Some(r) = self.resistance(cx, instance).filter(|r| !is_none(*r)) {
            out.push(source(noise.four_kt / r, 0.0, "thermal"));
        }
        if noise.flicker != 0.0 {
            let mut values = vec![0.0; self.count];
            let i = self.multipliers[instance] * self.programs[instance].value(self.gather(cx, instance, &mut values));
            out.push(source(0.0, noise.flicker * real::pow(i.abs(), noise.current_exponent), "flicker"));
        }
    }

    fn no_noise(&self, cx: &EvalCx<'_>, instance: usize) -> Option<&'static str> {
        self.noise[instance].as_ref()?;
        let r = self.resistance(cx, instance)?;
        is_none(r).then_some(sumac_device::NO_THERMAL_NOISE)
    }

    fn internals(&self, cx: &EvalCx<'_>, instance: usize, out: &mut [f64]) {
        let mut values = [0.0; MAX_INPUTS];
        let value = self.programs[instance].value(self.gather(cx, instance, &mut values));
        out[0] = value * self.multipliers[instance];
    }

    fn paths(&self) -> Paths {
        let n = self.topology.n_local;
        match self.gives {
            Gives::Voltage => Paths::joined(Rule::Voltage, n, [(0, 1)], []).with_own(2),
            Gives::Current => Paths::joined(Rule::Current, n, [(0, 1)], []),
            Gives::Charge => Paths::joined(Rule::Charge, n, [], [(0, 1)]),
        }
    }
}
