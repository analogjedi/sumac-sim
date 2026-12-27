/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! From digital outputs to voltages: levels, edges and output resistance.
//!
//! An output never makes a voltage jump. It starts a ramp at the moment of the
//! change, from wherever it is, so the analog solution at that moment stays
//! valid and every effect of the change comes later.

use crate::engine::{Logic, Value};
use crate::sense::{Rail, Rails};
use crate::time::{seconds, tick_at, Tick, LATEST, NEVER};
use sumac_circuit::{Circuit, Device, DeviceId, Kind, NodeId, Source, Wave, GROUND};
use sumac_device::{
    BuildError, DeviceBatch, DeviceBuilder, EvalCx, EvalFlags, EvalOut, NoiseSource, System, Topology,
};
use sumac_num::{math, real, Dual, LaneWith};
use std::ops::Range;

/// Turns a digital output into a voltage behind a resistance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct D2a {
    pub node: NodeId,
    /// Voltages for 0 and 1; `X` lies halfway. A real output of value `v` gives
    /// `low + v (high - low)`, which is `v` volts with rails of 0 V and 1 V.
    pub rails: Rails,
    /// Duration of a full swing in seconds. A swing that starts halfway takes
    /// half as long. A real output takes this long for any change.
    pub rise: f64,
    pub fall: f64,
    /// Output resistance in ohms, with the thermal noise of a resistor. With 0 the
    /// output is an ideal voltage source, which needs rails in volts and cannot
    /// release its node.
    pub r_on: f64,
    /// Resistance that remains while the output is `Z`. On the way there and back
    /// the resistance moves evenly on a logarithmic scale. So an output has long
    /// reached its new level when it takes hold of the node, and two outputs that
    /// change places do not fight.
    pub r_off: Option<f64>,
    /// Time between the change of the output and the start of its edge.
    pub delay: f64,
}

impl D2a {
    /// Edges of 100 ps and 100 ohms, unless changed.
    pub fn new(node: NodeId, rails: Rails) -> D2a {
        D2a { node, rails, rise: 100e-12, fall: 100e-12, r_on: 100.0, r_off: None, delay: 0.0 }
    }
    pub fn volts(node: NodeId, low: f64, high: f64) -> D2a {
        D2a::new(node, Rails::volts(low, high))
    }
    pub fn edges(self, rise: f64, fall: f64) -> D2a {
        D2a { rise, fall, ..self }
    }
    pub fn resistance(self, r_on: f64) -> D2a {
        D2a { r_on, ..self }
    }
    /// Allow the output to be `Z`, with this resistance.
    pub fn release(self, r_off: f64) -> D2a {
        D2a { r_off: Some(r_off), ..self }
    }
    pub fn delay(self, delay: f64) -> D2a {
        D2a { delay, ..self }
    }
}

/// A straight line from one value to another.
#[derive(Clone, Copy, Debug)]
struct Ramp {
    from: f64,
    to: f64,
    start: f64,
    duration: f64,
}

impl Ramp {
    fn constant(v: f64) -> Ramp {
        Ramp { from: v, to: v, start: 0.0, duration: 0.0 }
    }
    fn at(&self, t: f64) -> f64 {
        if t >= self.start + self.duration {
            self.to
        } else {
            self.from + (self.to - self.from) * ((t - self.start) / self.duration).clamp(0.0, 1.0)
        }
    }
    /// How long it still takes after `t`, or `None` if it has ended.
    fn left(&self, t: f64) -> Option<f64> {
        Some(self.start + self.duration - t).filter(|&left| left > 0.0)
    }
}

/// What the analog engine has to be told: an external source, the value it goes
/// to, and how long that takes.
pub(crate) type Move = (DeviceId, f64, f64);

/// How a driver acts on the circuit.
#[derive(Clone, Copy, Debug)]
enum Stage {
    /// Constant rails: one external source with the value `low + level * span`.
    Direct { source: DeviceId, low: f64, span: f64 },
    /// Two external sources control an output stage.
    Controlled { level: DeviceId, grip: DeviceId },
}

/// One digital output and the node it drives.
pub(crate) struct Driver {
    /// The output, as in `dut.q[3]`, and the number of its engine.
    pub name: String,
    pub partner: usize,
    /// What the output is to become when the changes of the present moment are
    /// applied.
    pub wanted: Option<Value>,
    /// Value at the last operating point.
    pub settled: Option<Value>,
    stage: Stage,
    rise: f64,
    fall: f64,
    pub delay: Tick,
    /// Position between the rails.
    level: Ramp,
    /// Where the resistance is on its logarithmic scale: 1 driven, 0 released.
    grip: Ramp,
    /// When the output last changed, and the level and grip it would have if it
    /// had not.
    before: (Tick, Ramp, Ramp),
}

impl Driver {
    /// Add what this output needs to the circuit. The devices are called after
    /// `label`.
    pub fn new(d: &D2a, name: String, label: &str, partner: usize, c: &mut Circuit) -> Result<Driver, String> {
        let times = [("rise time", d.rise), ("fall time", d.fall), ("delay", d.delay)];
        if let Some((what, v)) = times.into_iter().find(|(_, v)| !(*v >= 0.0 && *v < seconds(LATEST))) {
            return Err(format!("its {what} is {v} s"));
        }
        if d.node == GROUND {
            return Err("it would drive ground".into());
        }
        if !(d.r_on >= 0.0 && d.r_on.is_finite()) || d.r_off.is_some_and(|r| !(r >= d.r_on && r.is_finite())) {
            return Err(format!("its resistances make no sense: {} ohms on, {:?} off", d.r_on, d.r_off));
        }
        let constant = |r: Rail| match r {
            Rail::Volts(v) => Some(v),
            Rail::Node(n) => (n == GROUND).then_some(0.0),
        };
        if [d.rails.low, d.rails.high].into_iter().any(|r| constant(r).is_some_and(|v| !v.is_finite())) {
            return Err("its levels are not finite".into());
        }
        let stage = match (constant(d.rails.low), constant(d.rails.high)) {
            (Some(low), Some(high)) if d.r_off.is_none() => {
                if d.r_on == 0.0 {
                    let source = external(c, label, Kind::VSource, &[d.node, GROUND])?;
                    Stage::Direct { source, low, span: high - low }
                } else {
                    let source = behind(c, label, d.node, d.r_on, 1.0)?;
                    Stage::Direct { source, low: low / d.r_on, span: (high - low) / d.r_on }
                }
            }
            _ if d.r_on == 0.0 => {
                return Err("an output on supply nodes, or one that can be Z, needs a resistance above 0".into());
            }
            _ => {
                let mut control = |what: &str| {
                    let label = format!("{label}#{what}");
                    let node = c.node(&label);
                    // Not a real resistor, so it must not make noise.
                    behind(c, &label, node, 1.0, 0.0).map(|source| (node, source))
                };
                let (level, level_source) = control("level")?;
                let (grip, grip_source) = control("grip")?;
                let split = |r: Rail| match r {
                    Rail::Volts(v) => (GROUND, v),
                    Rail::Node(n) => (n, 0.0),
                };
                let (high, low) = (split(d.rails.high), split(d.rails.low));
                let nodes = [d.node, high.0, low.0, level, grip];
                c.add(
                    Device::new(format!("{label}#stage"), Kind::Vccs, &nodes)
                        .with("on", 1.0 / d.r_on)
                        .with("range", d.r_off.map_or(0.0, |off| real::ln(off / d.r_on)))
                        .with("high", high.1)
                        .with("low", low.1),
                )?;
                Stage::Controlled { level: level_source, grip: grip_source }
            }
        };
        Ok(Driver {
            name,
            partner,
            wanted: None,
            settled: None,
            stage,
            rise: d.rise,
            fall: d.fall,
            delay: tick_at(d.delay),
            level: Ramp::constant(0.0),
            grip: Ramp::constant(1.0),
            before: (NEVER, Ramp::constant(0.0), Ramp::constant(1.0)),
        })
    }

    /// Level and grip for a value. `Z` leaves the level alone, which is `level`.
    fn target(&self, value: Value, level: f64) -> Result<(f64, f64), String> {
        match value {
            Value::Logic(Logic::L0) => Ok((0.0, 1.0)),
            Value::Logic(Logic::L1) => Ok((1.0, 1.0)),
            Value::Logic(Logic::X) => Ok((0.5, 1.0)),
            Value::Logic(Logic::Z) => match self.stage {
                Stage::Controlled { .. } => Ok((level, 0.0)),
                Stage::Direct { .. } => Err("the output is Z, but its bridge has no off resistance (r_off)".into()),
            },
            Value::Real(v) if v.is_finite() => Ok((v, 1.0)),
            Value::Real(v) => Err(format!("the output is {v}")),
        }
    }

    /// Values of the external sources if the output has always been `value`.
    pub fn settle(&mut self, value: Value) -> Result<Vec<(DeviceId, f64)>, String> {
        let (level, grip) = self.target(value, self.level.to)?;
        self.settled = Some(value);
        self.level = Ramp::constant(level);
        self.grip = Ramp::constant(grip);
        self.before.0 = NEVER;
        Ok(match self.stage {
            Stage::Direct { source, low, span } => vec![(source, low + level * span)],
            Stage::Controlled { level: l, grip: g } => vec![(l, level), (g, grip)],
        })
    }

    /// Start moving towards `value` at time `t`. No edge is faster than
    /// `shortest`. Of several changes at the same moment only the last one counts:
    /// if it takes the others back, an edge that was under way goes on.
    pub fn go(&mut self, value: Value, t: f64, shortest: f64, moves: &mut Vec<Move>) -> Result<(), String> {
        let tick = tick_at(t);
        if self.before.0 != tick {
            self.before = (tick, self.level, self.grip);
        }
        let (_, old_level, old_grip) = self.before;
        let (level, grip) = self.target(value, old_level.to)?;
        let (level_now, grip_now) = (self.level.at(t), self.grip.at(t));
        if level != self.level.to {
            let swing = level - level_now;
            let edge = if swing > 0.0 { self.rise } else { self.fall };
            let duration = match value {
                _ if level == old_level.to => old_level.left(t).unwrap_or(shortest),
                // Nothing held the node to the old level, so there is no edge to
                // see: be at the new one before the output takes hold.
                _ if old_grip.at(t) == 0.0 => shortest,
                Value::Real(_) => edge.max(shortest),
                Value::Logic(_) => (edge * swing.abs()).max(shortest),
            };
            self.level = Ramp { from: level_now, to: level, start: t, duration };
            moves.push(match self.stage {
                Stage::Direct { source, low, span } => (source, low + level * span, duration),
                Stage::Controlled { level: source, .. } => (source, level, duration),
            });
        }
        if grip != self.grip.to {
            let Stage::Controlled { grip: source, .. } = self.stage else {
                unreachable!("a direct stage cannot release")
            };
            let duration = match old_grip.left(t).filter(|_| grip == old_grip.to) {
                Some(left) => left,
                None => (self.rise.max(self.fall) * (grip - grip_now).abs()).max(shortest),
            };
            self.grip = Ramp { from: grip_now, to: grip, start: t, duration };
            moves.push((source, grip, duration));
        }
        Ok(())
    }
}

fn external(c: &mut Circuit, label: &str, kind: Kind, nodes: &[NodeId]) -> Result<DeviceId, String> {
    let wave = Source::wave(Wave::External { initial: 0.0 });
    c.add(Device::new(format!("{label}#source"), kind, nodes).with_source(wave))
}

/// A voltage set from outside behind a resistance `r`: the external source is a
/// current of voltage over `r`, with `r` beside it. That is the same to the rest
/// of the circuit and needs no unknown of its own.
fn behind(c: &mut Circuit, label: &str, node: NodeId, r: f64, noisy: f64) -> Result<DeviceId, String> {
    let resistor = Device::new(format!("{label}#out"), Kind::Resistor, &[node, GROUND]);
    c.add(resistor.with("r", r).with("noisy", noisy))?;
    external(c, label, Kind::ISource, &[GROUND, node])
}

/// Builds the output stages that [`Driver::new`] adds: voltage-controlled
/// current sources with five nodes, which no other builder accepts.
pub(crate) struct StageBuilder;

impl DeviceBuilder for StageBuilder {
    fn claims(&self, circuit: &Circuit, dev: DeviceId) -> bool {
        let d = &circuit.devices[dev as usize];
        d.kind == Kind::Vccs && d.nodes.len() == 5
    }
    fn build(&self, circuit: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        let mut index = Vec::new();
        let mut values = Vec::new();
        for &id in devs {
            let d = &circuit.devices[id as usize];
            index.extend(&d.nodes);
            let mut v = [0.0; 4];
            for (v, name) in v.iter_mut().zip(["on", "range", "high", "low"]) {
                *v = d.params.get(name).ok_or_else(|| BuildError {
                    device: d.name.clone(),
                    message: format!("a current source with five nodes is an output stage and needs '{name}'"),
                })?;
            }
            values.push(v);
        }
        sys.batches.push(Box::new(Stages::new(devs.to_vec(), index, values, circuit.options.temp)));
        Ok(())
    }
}

/// Unknowns of a stage: its node, the high and the low rail, level and grip.
const N: usize = 5;
/// Boltzmann's constant, joules per kelvin: the value resistors use.
const BOLTZMANN: f64 = 1.38064852e-23;

struct Stages {
    topo: Topology,
    /// Conductance when driven, logarithm of its ratio to that when released, and
    /// constant parts of the high and low rail.
    values: Vec<[f64; 4]>,
    /// Four times the thermal energy kT.
    four_kt: f64,
}

impl Stages {
    fn new(devices: Vec<DeviceId>, index: Vec<u32>, values: Vec<[f64; 4]>, celsius: f64) -> Stages {
        let jacobian = (0..3).flat_map(|r| (0..N as u8).map(move |c| (r, c))).collect();
        let topo = Topology {
            devices,
            n_local: N,
            n_private: 0,
            index,
            jacobian,
            block: 1,
            n_limit: 0,
            n_memory: 0,
            cost_ns: 10.0,
        };
        Stages { topo, values, four_kt: 4.0 * BOLTZMANN * (celsius + 273.15) }
    }
    fn inputs(&self, x: &[f64], instance: usize) -> [f64; N] {
        std::array::from_fn(|k| x[self.topo.index[instance * N + k] as usize])
    }
}

/// Currents that leave the node, the high and the low rail into the stage.
fn stage<L: LaneWith<Dual<L, N>>>(v: [Dual<L, N>; N], [on, range, high, low]: [L; 4]) -> [Dual<L, N>; 3] {
    let [node, hi, lo, level, grip] = v;
    let (hi, lo) = (hi + high, lo + low);
    let conductance = (grip * range - range).exp() * on;
    let i = conductance * (lo + level * (hi - lo) - node);
    // The rails share the load current. None flows from rail to rail.
    let from_high = level * i;
    [-i, from_high, i - from_high]
}

impl DeviceBatch for Stages {
    fn topology(&self) -> &Topology {
        &self.topo
    }
    fn eval(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        for (slot, k) in blocks.enumerate() {
            let x = self.inputs(cx.x, k);
            let v = std::array::from_fn(|k| Dual::input(x[k], k));
            let f = &mut out.f[slot * N..][..N];
            let j = &mut out.j[slot * 3 * N..][..3 * N];
            f.fill(0.0);
            for (row, i) in stage::<f64>(v, self.values[k]).into_iter().enumerate() {
                f[row] = i.v;
                if cx.derivatives {
                    j[row * N..][..N].copy_from_slice(&i.d);
                }
            }
            if cx.charges {
                out.q[slot * N..][..N].fill(0.0);
                if cx.derivatives {
                    out.jc[slot * 3 * N..][..3 * N].fill(0.0);
                }
            }
        }
        EvalFlags::default()
    }

    fn depends_on_x_only(&self) -> bool {
        true
    }

    /// The rails share the noise as they share the current.
    fn noise(&self, cx: &EvalCx<'_>, instance: usize, out: &mut Vec<NoiseSource>) {
        let [.., level, grip] = self.inputs(cx.x, instance);
        let [on, range, ..] = self.values[instance];
        let white = self.four_kt * math::exp(grip * range - range) * on;
        let high = level.clamp(0.0, 1.0);
        for (to, share) in [(1, high), (2, 1.0 - high)] {
            out.push(NoiseSource { from: 0, to, white: white * share, flicker: 0.0, exponent: 1.0, label: "thermal" });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sumac_device::testing::{check_batch, Checks};
    use sumac_device::Limiting;

    #[test]
    fn the_output_stage_is_a_valid_device() {
        // Two stages: one between supply nodes, one between fixed levels.
        let values = vec![[1e-2, 1e7f64.ln(), 0.0, 0.0], [0.5, 0.0, 1.8, -0.2]];
        let b = Stages::new(vec![0, 1], vec![1, 2, 3, 4, 5, 1, 0, 0, 6, 7], values, 27.0);
        let corners = [0.0, 0.3, 1.0];
        for node in [-0.5, 0.9, 2.0] {
            for level in corners {
                for grip in corners {
                    let x = [0.0, node, 1.7, 0.1, level, grip, 1.0 - level, 1.0 - 0.5 * grip];
                    let floor = Checks { f_floor: 1e-10, ..Default::default() };
                    check_batch(&b, &x, 0.0, &floor).unwrap();
                }
            }
        }
    }

    #[test]
    fn the_rails_deliver_what_the_node_takes_and_no_more() {
        let at = |level: f64, node: f64| {
            let v = [node, 1.8, 0.0, level, 1.0].map(|v| Dual::<f64, N> { v, d: [0.0; N] });
            stage::<f64>(v, [1e-2, 0.0, 0.0, 0.0]).map(|i| i.v)
        };
        // Driving a 1 to 1.7 V: 1 mA from the high rail only.
        let [out, high, low] = at(1.0, 1.7);
        assert!((out + 1e-3).abs() < 1e-15 && (high - 1e-3).abs() < 1e-15 && low == 0.0);
        // Halfway without load: nothing flows from rail to rail.
        assert_eq!(at(0.5, 0.9), [0.0; 3]);
    }

    #[test]
    fn the_output_resistance_makes_noise() {
        // 1 kohm driven, 1 Gohm released.
        let b = Stages::new(vec![0], vec![1, 2, 3, 4, 5], vec![[1e-3, 1e6f64.ln(), 0.0, 0.0]], 27.0);
        let noise = |level: f64, grip: f64| {
            let x = [0.0, 0.9, 1.8, 0.0, level, grip];
            let mut found = Vec::new();
            b.noise(&EvalCx { x: &x, from: &[], time: 0.0, charges: false, derivatives: true, limiting: Limiting::Off, gmin: 0.0 }, 0, &mut found);
            assert!(found.iter().all(|n| n.from == 0 && n.flicker == 0.0));
            [found[0].white, found[1].white]
        };
        // 4 kT / R at 27 Celsius is 1.6576e-23 A^2/Hz for 1 kohm.
        let is = |a: f64, b: f64| assert!((a - b).abs() <= 1e-4 * b, "{a:e}, not {b:e}");
        for (level, high) in [(1.0, 1.0), (0.0, 0.0), (0.5, 0.5)] {
            for (grip, white) in [(1.0, 1.6576e-23), (0.0, 1.6576e-29)] {
                let [to_high, to_low] = noise(level, grip);
                is(to_high, high * white);
                is(to_low, (1.0 - high) * white);
            }
        }
    }

    #[test]
    fn an_edge_that_turns_round_keeps_its_slope() {
        let mut c = Circuit::new("");
        let a = c.node("a");
        let bridge = D2a::volts(a, 0.0, 2.0).edges(100e-12, 200e-12).resistance(0.0);
        let mut d = Driver::new(&bridge, "dut.q".into(), "q", 0, &mut c).unwrap();
        d.settle(Value::Logic(Logic::L0)).unwrap();
        let mut moves = Vec::new();
        d.go(Value::Logic(Logic::L1), 1e-9, 1e-12, &mut moves).unwrap();
        // A quarter of the way up it has to go back, at the slope of a falling edge.
        d.go(Value::Logic(Logic::L0), 1.025e-9, 1e-12, &mut moves).unwrap();
        assert_eq!(moves.len(), 2);
        assert_eq!((moves[0].1, moves[0].2), (2.0, 100e-12));
        assert_eq!(moves[1].1, 0.0);
        assert!((moves[1].2 - 50e-12).abs() < 1e-20, "{}", moves[1].2);
        assert!((d.level.at(1.05e-9) - 0.125).abs() < 1e-9);
        // Nothing new: nothing to do.
        d.go(Value::Logic(Logic::L0), 1.03e-9, 1e-12, &mut moves).unwrap();
        assert_eq!(moves.len(), 2);
    }

    #[test]
    fn only_the_last_of_several_changes_at_one_moment_counts() {
        // An edge to `to` at 1 ns, and after some time one or more changes at once, or
        // so close to each other that the solver has hardly moved. Returns what the
        // external sources do from then on.
        let run = |bridge: D2a, to: Value, after: f64, changes: &[Value], apart: f64| {
            let mut c = Circuit::new("");
            let mut d = Driver::new(&bridge, "dut.q".into(), "q", 0, &mut c).unwrap();
            let start = d.settle(Value::Logic(Logic::L0)).unwrap();
            let mut sources: Vec<_> = start.into_iter().map(|(s, v)| (s, Ramp::constant(v))).collect();
            let mut go = |value: Value, t: f64| {
                let mut moves = Vec::new();
                d.go(value, t, 1e-12, &mut moves).unwrap();
                for (source, to, duration) in moves {
                    let r = &mut sources.iter_mut().find(|s| s.0 == source).unwrap().1;
                    *r = Ramp { from: r.at(t), to, start: t, duration };
                }
            };
            go(to, 1e-9);
            for (k, &v) in changes.iter().enumerate() {
                go(v, 1e-9 + after + apart * k as f64);
            }
            let mut found = Vec::new();
            for later in [1e-15, 0.4e-12, 2e-12, 30e-12, 70e-12, 150e-12, 250e-12] {
                found.extend(sources.iter().map(|s| s.1.at(1e-9 + after + later)));
            }
            found
        };
        let logic = [Logic::L0, Logic::L1, Logic::X, Logic::Z].map(Value::Logic);
        let real = [0.0, 0.3, 1.0].map(Value::Real);
        let bridge = D2a::volts(1, 0.0, 1.0).edges(100e-12, 200e-12);
        for bridge in [bridge.resistance(0.0), bridge.release(1e9)] {
            // Without a resistance the output cannot be Z.
            let logic = if bridge.r_off.is_some() { &logic[..] } else { &logic[..3] };
            for values in [logic, &real] {
                for (&to, &detour, &last) in values.iter().flat_map(|a| {
                    values.iter().flat_map(move |b| values.iter().map(move |c| (a, b, c)))
                }) {
                    // Just begun, on the way, almost there (the level after 100 ps, the
                    // resistance after 200 ps), and long there.
                    for after in [0.0, 50e-12, 99.6e-12, 199.6e-12, 250e-12] {
                        let want = run(bridge, to, after, &[last], 0.0);
                        for (apart, allowed) in [(0.0, 1e-9), (0.4e-15, 1e-3)] {
                            let got = run(bridge, to, after, &[detour, last], apart);
                            let same = got.iter().zip(&want).all(|(a, b)| (a - b).abs() < allowed);
                            let what = format!("{to:?}, after {after:e} s {detour:?}, then {last:?}");
                            assert!(same, "{what}: {got:?}, not {want:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn impossible_drivers_are_refused() {
        let mut c = Circuit::new("");
        let (a, vdd) = (c.node("a"), c.node("vdd"));
        let good = D2a::volts(a, 0.0, 1.0);
        let bad = [
            (D2a { node: GROUND, ..good }, "ground"),
            (good.edges(-1.0, 0.0), "rise time"),
            (good.edges(0.0, f64::NAN), "fall time"),
            (good.delay(9.0), "delay"),
            (good.resistance(-5.0), "resistances"),
            (good.release(1.0), "resistances"),
            (good.resistance(0.0).release(1e9), "above 0"),
            (D2a::new(a, Rails::nodes(GROUND, vdd)).resistance(0.0), "above 0"),
            (D2a::volts(a, 0.0, f64::INFINITY), "levels"),
        ];
        for (k, (d, why)) in bad.into_iter().enumerate() {
            let made = Driver::new(&d, "dut.q".into(), &format!("q{k}"), 0, &mut c);
            let Err(e) = made else { panic!("{d:?} was accepted") };
            assert!(e.contains(why), "{e}");
        }
    }
}
