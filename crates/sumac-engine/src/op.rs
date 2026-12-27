/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The operating point: the state the circuit settles into with constant
//! sources.
//!
//! Where the DC equations leave something open, laws take the place of some of them: see
//! [`crate::open`].

mod integrals;
mod laws;

use crate::equations::{Equations, Hold, Mode, Values, Way};
use crate::open::{Law, Remark, Topic};
use crate::solver::{describe, explain, Solver};
use crate::tran::point::{settled, Basis, Candidate, Descent, BEND, SAME};
use crate::{Core, Error};
use sumac_circuit::{NodeId, Options};
use sumac_device::{Limiting, Unknown, UnknownKind};
pub(crate) use integrals::{given_in_loops, loops};
pub(crate) use laws::{Laws, Leftovers, Point};
use std::mem::replace;

/// Conductance that holds a node at a given voltage.
const HOLD: f64 = 1e10;
/// The least part of a resistance that its expression takes over at a time, see
/// [`Dc::search_held`]. The resistors of SKY130 let go of all at once. Of 798 load lines with
/// expressions that bend much more, 63 end without their solution at 1e-2, 16 at 1e-3 and 8 at
/// 1e-4. Where there is none, it takes 130, 270 and 480 evaluations to find that out.
const LEAST_PART: f64 = 1e-3;
/// Part of a voltage that rounding may be to blame for where a resistor has let go, see
/// [`Dc::determined`]. In 433 random circuits that ended far away it was more than all of it.
const DETERMINED: f64 = 1e-2;
/// Volts of which not even the cube is a number: an expression says nothing there.
const LARGEST: f64 = 1e100;

/// A DC problem, possibly made easier than the real one.
#[derive(Clone, Copy)]
struct Problem<'a> {
    drive: &'a [f64],
    /// Factor on all independent sources.
    scale: f64,
    /// Extra conductance from every node to `anchor`, or to ground.
    shunt: f64,
    anchor: Option<&'a [f64]>,
    hold: &'a [(Unknown, f64)],
    /// Nodes that are drawn to a voltage, each through a conductance.
    draw: &'a [(Unknown, f64, f64)],
}

impl Problem<'_> {
    /// Whether this is the problem itself, and no stage on the way to its solution.
    fn is_real(&self) -> bool {
        self.shunt == 0.0 && self.scale == 1.0 && self.draw.is_empty()
    }
}

/// How integrals are held at their start, see [`Dc::hold_softly`].
#[derive(Clone, Copy)]
enum Start {
    /// Nothing else is in their equations.
    Alone,
    /// They move in a step in time, and their slopes are so many farads for each second of it.
    Leaving(f64),
    /// Their slopes are those, but they do not move.
    Staying(f64),
}

/// Reusable work space for DC solutions.
pub(crate) struct Dc {
    pub values: Values,
    pub solver: Solver,
    /// What replaces some of the equations, if they leave something open.
    pub laws: Option<Laws>,
    /// The matrix without the laws, if there are any.
    plain: Vec<f64>,
    /// Nodes that are held at a voltage in the solution found last.
    held: Vec<(Unknown, f64)>,
    /// Nodes that are integrals, in their order.
    integrals: Vec<Unknown>,
    /// For each of them the places of its equation in the matrix.
    rows: Vec<Vec<usize>>,
    /// What stands for the equations of those that are held.
    start: Start,
    /// For each law the equation that bears what rounding leaves over in its region.
    bearers: Vec<Unknown>,
    /// See [`Equations::negative`]. In the solution found last there are some only if no other
    /// was found.
    negative: Vec<(usize, [f64; 2])>,
    residual: Vec<f64>,
    dx: Vec<f64>,
    scaled: Vec<f64>,
    /// The unknowns whose corrections tell when a solution is found: all but the currents
    /// that follow from the balance at a node.
    counting: Vec<usize>,
}

impl Dc {
    /// A solver for the circuit with these laws, in which these nodes are integrals.
    pub fn with(eq: &Equations, laws: Vec<Law>, integrals: &[NodeId]) -> Dc {
        let mut integrals = integrals.to_vec();
        integrals.sort_unstable();
        let laws = Laws::new(eq, laws);
        let mut rows = vec![Vec::new(); integrals.len()];
        for (k, &row) in eq.pattern.row_idx().iter().enumerate() {
            if let Ok(i) = integrals.binary_search(&(row + 1)) {
                rows[i].push(k);
            }
        }
        let zero = || vec![0.0; eq.len()];
        let mut counts = vec![true; eq.len()];
        eq.absorbed_currents().for_each(|u| counts[u] = false);
        Dc {
            values: eq.values(),
            solver: new_solver(eq, &laws),
            plain: laws.as_ref().map_or(Vec::new(), |_| vec![0.0; eq.pattern.nnz()]),
            held: Vec::new(),
            integrals,
            rows,
            start: Start::Alone,
            bearers: Vec::new(),
            negative: Vec::new(),
            laws,
            residual: zero(),
            dx: zero(),
            scaled: zero(),
            counting: (1..eq.len()).filter(|&u| counts[u]).collect(),
        }
    }

    /// Find the operating point. `x` is the starting guess and receives the
    /// solution. With `warm`, `x` is the solution of a similar problem.
    ///
    /// `guess` holds nodes near a voltage at first only; `hold` keeps them there.
    ///
    /// The equations may have a solution that the circuit does not have. The expression of a
    /// resistor is made for some volts, and some hundred volts away it may give less than 0
    /// ohms: there, two such resistors in series feed each other. No resistor delivers power,
    /// so a solution with a negative one counts only if none without is found.
    pub fn solve(
        &mut self,
        core: &mut Core,
        drive: &[f64],
        guess: &[(Unknown, f64)],
        hold: &[(Unknown, f64)],
        x: &mut Vec<f64>,
        warm: bool,
    ) -> Result<(), Error> {
        let mut other = x.clone();
        self.search(core, drive, guess, hold, x, warm)?;
        self.negative = core.eq.negative(x);
        if self.negative.is_empty() {
            return Ok(());
        }
        // What belongs to this solution waits.
        let new = (core.eq.values(), new_solver(&core.eq, &self.laws));
        let first = (replace(&mut self.values, new.0), replace(&mut self.solver, new.1), self.bearers.clone());
        self.values.memory.copy_from_slice(&first.0.memory);
        let mut held = Vec::new();
        let found = self.search_held(core, drive, guess, hold, &mut other, warm, &mut held);
        core.eq.hold_resistors(&held, 1.0);
        core.cancel.check()?;
        if found.is_ok() {
            *x = other;
            self.negative.clear();
        } else {
            (self.values, self.solver, self.bearers) = first;
        }
        Ok(())
    }

    /// Find a solution without negative resistors. Those that were negative are held at their
    /// resistance at rest, and so are those that are negative then. All others follow their
    /// expressions: one of them may be a switch that is off at rest.
    ///
    /// From there the expressions take over, all at once if that works, and step by step if
    /// not. A step after which a resistor is negative does not count.
    #[allow(clippy::too_many_arguments)]
    fn search_held(
        &mut self,
        core: &mut Core,
        drive: &[f64],
        guess: &[(Unknown, f64)],
        hold: &[(Unknown, f64)],
        x: &mut Vec<f64>,
        warm: bool,
        held: &mut Vec<usize>,
    ) -> Result<(), Error> {
        let start = x.clone();
        let mut more = self.negative.clone();
        while !more.is_empty() {
            held.extend(more.iter().map(|r| r.0));
            core.eq.hold_resistors(held, 0.0);
            x.copy_from_slice(&start);
            self.search(core, drive, guess, hold, x, warm)?;
            more = core.eq.negative(x);
        }
        let real = Problem { drive, scale: 1.0, shunt: 0.0, anchor: None, hold, draw: &[] };
        let (mut done, mut step) = (0.0f64, 1.0);
        let mut good = x.clone();
        while done < 1.0 {
            let next = (done + step).min(1.0);
            core.eq.hold_resistors(held, next);
            let found = self.newton(core, real, x, false, core.opt.itl2);
            if found.is_ok() && core.eq.negative(x).is_empty() {
                done = next;
                good.copy_from_slice(x);
                step *= 2.0;
            } else {
                step *= 0.25;
                if step < LEAST_PART {
                    return Err(self.not_converged(core, x));
                }
                x.copy_from_slice(&good);
            }
        }
        Ok(())
    }

    /// What to say about negative resistors in the solution found last.
    pub fn remark(&self, eq: &Equations) -> Option<Remark> {
        let names = self.negative.iter().map(|r| eq.resistor(r.0).to_string()).collect();
        let levels = self.negative.iter().map(|r| r.1).collect();
        (!self.negative.is_empty()).then(|| Remark { topic: Topic::Negative, names, levels, devices: Vec::new() })
    }

    /// Try one way after the other to a solution of the equations.
    fn search(
        &mut self,
        core: &mut Core,
        drive: &[f64],
        guess: &[(Unknown, f64)],
        hold: &[(Unknown, f64)],
        x: &mut Vec<f64>,
        warm: bool,
    ) -> Result<(), Error> {
        let real = Problem { drive, scale: 1.0, shunt: 0.0, anchor: None, hold, draw: &[] };
        if let Some(laws) = &mut self.laws {
            laws.remember_empty(&core.eq, core.opt.gmin, &mut core.pool);
            self.held = hold.to_vec();
        }
        let start = x.clone();
        let (mut first, mut astray) = (None, None);
        let mut attempt = |r: Result<(), Error>, x: &mut Vec<f64>| match r {
            Ok(()) => true,
            Err(e) => {
                if matches!(e, Error::NoConvergence { .. }) && astray.is_none() {
                    astray = Some(e.clone());
                }
                first.get_or_insert(e);
                x.copy_from_slice(&start);
                false
            }
        };

        if !guess.is_empty() {
            let both: Vec<_> = hold.iter().chain(guess).copied().collect();
            // Success is not required: this only improves the starting point.
            if self.newton(core, Problem { hold: &both, ..real }, x, !warm, core.opt.itl1).is_err() {
                x.copy_from_slice(&start);
            }
            let r = self.newton(core, real, x, false, core.opt.itl1);
            if attempt(r, x) {
                return Ok(());
            }
        }
        let r = self.newton(core, real, x, !warm, core.opt.itl1);
        if attempt(r, x) {
            return Ok(());
        }
        let r = self.step_shunt(core, real, x);
        if attempt(r, x) {
            return Ok(());
        }
        let r = self.pseudo_transient(core, real, x);
        if attempt(r, x) {
            return Ok(());
        }
        let r = self.step_sources(core, real, x);
        if attempt(r, x) {
            return Ok(());
        }
        if matches!(first, Some(Error::NoConvergence { .. })) && self.settle_for_rounding(core, real, x, !warm) {
            return Ok(());
        }
        // Not what went wrong before the request.
        core.cancel.check()?;
        x.copy_from_slice(&start);
        // Where a device runs away from the range of its model, an attempt may run on to voltages
        // of 1e97 V. That no number comes out there, or that nothing else counts beside such
        // currents, is not what is wrong.
        let beyond = matches!(first, Some(Error::NotFinite { .. } | Error::Singular { .. }));
        let runs_away = beyond && !core.held.is_empty();
        Err(astray.filter(|_| runs_away).or(first).unwrap())
    }

    /// Where strong conductances meet at a high voltage, the sum of the currents is rounded
    /// by more than `abstol`: 1 mOhm at 48 V makes 4e-12 A. Then the current of a coil or
    /// source nearby changes by as much from one iteration to the next, and never settles.
    ///
    /// So if nothing else has helped, take a solution in which the voltages have settled and
    /// nothing but rounding is left over anywhere. Returns whether there is one.
    fn settle_for_rounding(&mut self, core: &mut Core, real: Problem<'_>, x: &mut [f64], cold: bool) -> bool {
        let mut settled = self.newton(core, real, x, cold, core.opt.itl1).is_ok();
        // Rounding may just have moved a voltage. It does not do so every time.
        for _ in 0..8 {
            settled = settled
                || self.only_rounding_is_left(core, real, x) && self.determined(core, x).is_ok()
                || self.newton(core, real, x, false, 1).is_ok();
        }
        settled
    }

    /// Whether the voltages have settled at `x`, and no equation has more left over than
    /// rounding explains.
    fn only_rounding_is_left(&mut self, core: &mut Core, real: Problem<'_>, x: &[f64]) -> bool {
        let (eq, opt) = (&core.eq, &core.opt);
        if !x.iter().all(|v| v.is_finite()) || !self.voltages_settled(eq, opt, x) {
            return false;
        }
        let (charges, limiting) = (self.laws.is_some(), Limiting::Adopt);
        let mode = Mode { time: 0.0, charges, way: Way::FromZero, derivatives: true, sums: true, limiting, hold: Hold::None, gmin: opt.gmin };
        self.scaled.copy_from_slice(real.drive);
        let flags = eq.eval(x, &self.scaled, mode, &mut self.values, &mut core.pool);
        core.stats.evaluations += 1;
        // A device that is held at the end of its range is not at `x`.
        if flags.limited {
            return false;
        }
        self.residual.copy_from_slice(&self.values.current);
        let broken = self.laws.as_ref().map_or(Vec::new(), |l| l.broken(real.hold));
        self.balanced(eq, &Options { reltol: 0.0, ..opt.clone() }, real, &broken, x, true)
    }

    /// Whether the last update was too small to matter to any voltage.
    fn voltages_settled(&self, eq: &Equations, opt: &Options, x: &[f64]) -> bool {
        let is_voltage = |u: &usize| eq.sys.kind(*u as Unknown) == UnknownKind::Voltage;
        (1..x.len()).filter(is_voltage).all(|u| self.dx[u].abs() <= tolerance(eq, opt, u, x[u].abs()))
    }

    /// Start with every node tied to ground through a large conductance and
    /// remove it gradually.
    fn step_shunt(&mut self, core: &mut Core, real: Problem<'_>, x: &mut Vec<f64>) -> Result<(), Error> {
        let mut shunt = 1e-2;
        let mut factor = 0.1f64;
        x.fill(0.0);
        self.newton(core, Problem { shunt, ..real }, x, true, core.opt.itl1)?;
        let mut good = x.clone();
        let mut tries = 0;
        while shunt > 1e-13 {
            let next = shunt * factor;
            match self.newton(core, Problem { shunt: next, ..real }, x, false, core.opt.itl2) {
                Ok(()) => {
                    shunt = next;
                    good.copy_from_slice(x);
                    factor = (factor * factor.sqrt()).max(1e-3);
                }
                Err(e) => {
                    tries += 1;
                    if factor > 0.9 || tries > 60 {
                        return Err(e);
                    }
                    x.copy_from_slice(&good);
                    factor = factor.sqrt();
                }
            }
        }
        self.newton(core, real, x, false, core.opt.itl1)
    }

    /// Turn all sources up from zero.
    fn step_sources(&mut self, core: &mut Core, real: Problem<'_>, x: &mut Vec<f64>) -> Result<(), Error> {
        x.fill(0.0);
        self.newton(core, Problem { scale: 0.0, ..real }, x, true, core.opt.itl1)?;
        let (mut done, mut step) = (0.0f64, 0.01);
        let mut good = x.clone();
        while done < 1.0 {
            let next = (done + step).min(1.0);
            match self.newton(core, Problem { scale: next, ..real }, x, false, core.opt.itl2) {
                Ok(()) => {
                    done = next;
                    good.copy_from_slice(x);
                    step *= 2.0;
                }
                Err(e) => {
                    step *= 0.25;
                    if step < 1e-7 {
                        return Err(e);
                    }
                    x.copy_from_slice(&good);
                }
            }
        }
        Ok(())
    }

    /// Follow an artificial transient, as if every node had a capacitor, until
    /// nothing moves. This finds a stable state if there is one.
    fn pseudo_transient(&mut self, core: &mut Core, real: Problem<'_>, x: &mut Vec<f64>) -> Result<(), Error> {
        x.fill(0.0);
        let mut anchor = x.clone();
        let mut shunt = 1.0;
        let mut cold = true;
        for _ in 0..500 {
            let p = Problem { shunt, anchor: Some(&anchor), ..real };
            match self.newton(core, p, x, cold, core.opt.itl2) {
                Ok(()) => {
                    cold = false;
                    anchor.copy_from_slice(x);
                    shunt *= 0.3;
                    if shunt < 1e-12 {
                        return self.newton(core, real, x, false, core.opt.itl1);
                    }
                }
                Err(e) => {
                    x.copy_from_slice(&anchor);
                    shunt *= 8.0;
                    if shunt > 1e6 {
                        return Err(e);
                    }
                }
            }
        }
        Err(self.not_converged(core, x))
    }

    fn newton(
        &mut self,
        core: &mut Core,
        p: Problem<'_>,
        x: &mut [f64],
        cold: bool,
        max_iterations: usize,
    ) -> Result<(), Error> {
        self.iterate(core, p, x, cold, max_iterations)?;
        if p.is_real() { self.determined(core, x) } else { Ok(()) }
    }

    /// Whether the equations decide about the voltages in the solution `x`.
    ///
    /// The ohms of a resistor with an expression may grow so fast with the volts across it that
    /// it carries the less the more there are. Then Newton's method can run away: every volt
    /// more makes the currents balance better, until what ties the nodes out there to the rest
    /// is less than the rounding of what ties them to each other. All that the acceptance of a
    /// point asks for holds there, at 200 V or at 10^294.
    ///
    /// So where there is such a resistor, and more volts than the sources have together, the
    /// matrix is asked how far rounding at the nodes may move them. A switch that is open is
    /// nothing to worry about: what it leaves alone stays between the sources.
    fn determined(&mut self, core: &Core, x: &[f64]) -> Result<(), Error> {
        let eq = &core.eq;
        let of = |kind| (1..x.len()).filter(move |&u| eq.sys.kind(u as Unknown) == kind);
        let sources: f64 = of(UnknownKind::Current).map(|u| self.scaled[u].abs()).sum();
        let highest = of(UnknownKind::Voltage).map(|u| x[u].abs()).fold(0.0, f64::max);
        if highest <= sources + 1.0 || !eq.has_let_go(x) {
            return Ok(());
        }
        let mut moved = vec![0.0; x.len()];
        of(UnknownKind::Voltage).for_each(|u| moved[u] = eq.rounding(u, x, &self.scaled, &self.values, None, true));
        self.solver.solve_unchecked(&mut moved[1..]);
        let part = |u: usize| if highest < LARGEST { moved[u].abs() / x[u].abs().max(1.0) } else { x[u].abs() };
        let worst = of(UnknownKind::Voltage).max_by(|&a, &b| part(a).total_cmp(&part(b))).unwrap();
        // Also where it is not a number.
        if part(worst) < DETERMINED {
            return Ok(());
        }
        Err(Error::Singular { unknowns: vec![describe(&eq.sys, worst as Unknown)] })
    }

    fn iterate(
        &mut self,
        core: &mut Core,
        p: Problem<'_>,
        x: &mut [f64],
        cold: bool,
        max_iterations: usize,
    ) -> Result<(), Error> {
        for (s, d) in self.scaled.iter_mut().zip(p.drive) {
            *s = p.scale * d;
        }
        // A node that is held somewhere needs no law, and breaks the one it has.
        let broken = self.laws.as_ref().map_or(Vec::new(), |l| l.broken(p.hold));
        let charges = self.laws.is_some();
        // Whether derivatives taken at `x` may show that it is a solution.
        let mut doubtful = false;
        // An integral that is held is its start to the last bit. What is integrated may be the
        // 1e10 rad/s of an oscillator, and a conductance would leave something of it, which a
        // comparison with the integral would see.
        let stays = |h: &&(Unknown, f64)| self.integrals.binary_search(&h.0).is_ok() && !matches!(self.start, Start::Leaving(_));
        let exact: Vec<(usize, f64)> = p.hold.iter().filter(stays).map(|h| (h.0 as usize, h.1)).collect();
        exact.iter().for_each(|&(u, v)| x[u] = v);
        // Size of the last correction, and how those shrink.
        let (mut last, mut descent) = (f64::INFINITY, Descent::new());
        for k in 0..max_iterations {
            let (eq, opt) = (&core.eq, &core.opt);
            core.cancel.check()?;
            let limiting = match (k, cold) {
                (0, true) => Limiting::Start,
                (0, false) => Limiting::Adopt,
                _ => Limiting::On,
            };
            let mode = Mode { time: 0.0, charges, way: Way::FromZero, derivatives: true, sums: true, limiting, hold: Hold::None, gmin: opt.gmin };
            let flags = eq.eval(x, &self.scaled, mode, &mut self.values, &mut core.pool);
            core.stats.evaluations += 1;

            let r = &mut self.residual;
            r.copy_from_slice(&self.values.current);
            let a = if charges { &mut self.plain } else { &mut self.solver.a };
            a.copy_from_slice(&self.values.slopes.g);
            if p.shunt > 0.0 {
                for u in 1..eq.len() {
                    if eq.diagonal(u as Unknown).is_some() {
                        r[u] += p.shunt * (x[u] - p.anchor.map_or(0.0, |a| a[u]));
                    }
                }
                eq.add_shunt(p.shunt, a);
            }
            for &(u, v) in p.hold {
                let diagonal = eq.diagonal(u).expect("only nodes can be held");
                match self.integrals.binary_search(&u) {
                    // Its equation says that it is this value, and nothing else.
                    Ok(i) => match self.start {
                        Start::Alone => {
                            self.rows[i].iter().for_each(|&k| a[k] = 0.0);
                            a[diagonal] = 1.0;
                            r[u as usize] = x[u as usize] - v;
                        }
                        Start::Leaving(by) => {
                            a[diagonal] += by;
                            r[u as usize] += by * (x[u as usize] - v);
                        }
                        Start::Staying(by) => {
                            a[diagonal] += by;
                            r[u as usize] = 0.0;
                        }
                    },
                    Err(_) => {
                        r[u as usize] += HOLD * (x[u as usize] - v);
                        a[diagonal] += HOLD;
                    }
                }
            }
            for &(u, v, by) in p.draw {
                r[u as usize] += by * (x[u as usize] - v);
                a[eq.diagonal(u).expect("only nodes can be drawn")] += by;
            }
            if let Some(laws) = &self.laws {
                if p.shunt == 0.0 {
                    let at = Point { eq, drive: &self.scaled, x, v: &self.values, rests: false };
                    laws.load(&broken, &mut self.bearers, at, r);
                }
                laws.impose(&broken, x, &self.values, &self.plain, &mut self.solver.a, r);
            }

            let mut settled = !flags.limited;
            // Where the problem is only a stage on the way, the point just
            // evaluated is good enough to judge.
            let real = p.is_real();
            settled &= real || (k > 0 && self.balanced(eq, opt, p, &broken, x, true));
            let balanced = doubtful && settled && self.balanced(eq, opt, p, &broken, x, true);

            let pattern = self.laws.as_ref().map_or(&eq.pattern, |l| &l.pattern);
            let solved = self.solver.factor(pattern).and_then(|()| self.correct(eq, opt, x, &mut core.stats));
            solved.map_err(|e| match explain(&eq.sys, |k| k + 1, e) {
                e @ Error::NotFinite { .. } => eq.invalid(&self.values, false).unwrap_or(e),
                e => e,
            })?;
            let update = self.largest_update(eq, opt, x);
            let stalled = settled && descent.halts(update);
            let missed = |update: f64, last: f64| if last > 0.0 && last.is_finite() { update / last } else { 1.0 };
            let by = Basis { fresh: true, near: false, ahead: false, missed: missed(update, last), last, stalled };
            if balanced && self.is_solved(core, p, &broken, x, by) {
                return Ok(());
            }
            let (eq, opt) = (&core.eq, &core.opt);
            for u in 1..x.len() {
                let new = x[u] + self.dx[u];
                settled &= self.dx[u].abs() <= tolerance(eq, opt, u, x[u].abs().max(new.abs()));
                x[u] = new;
            }
            exact.iter().for_each(|&(u, v)| x[u] = v);
            last = if flags.limited { f64::INFINITY } else { update };
            if !settled {
                doubtful = false;
                continue;
            }
            if !real {
                return Ok(());
            }
            // A small update is no proof. The solution counts if the devices, evaluated once
            // more at this very point, balance there, and if what the point still asks for
            // is next to nothing.
            let near = eq.declared && eq.straight(&self.dx, SAME);
            let mode = Mode { derivatives: false, limiting: Limiting::On, ..mode };
            let flags = eq.eval(x, &self.scaled, mode, &mut self.values, &mut core.pool);
            core.stats.checks += 1;
            self.residual.copy_from_slice(&self.values.current);
            doubtful = !flags.limited;
            if flags.limited || !self.balanced(eq, opt, p, &broken, x, false) {
                continue;
            }
            for &(u, v) in p.hold {
                let by = match (self.integrals.binary_search(&u), self.start) {
                    (Ok(_), Start::Leaving(by)) => by,
                    (Ok(_), _) => {
                        self.residual[u as usize] = 0.0;
                        continue;
                    }
                    (Err(_), _) => HOLD,
                };
                self.residual[u as usize] += by * (x[u as usize] - v);
            }
            if let Some(laws) = &self.laws {
                let at = Point { eq, drive: &self.scaled, x, v: &self.values, rests: false };
                laws.load(&broken, &mut self.bearers, at, &mut self.residual);
                laws.replace(&broken, x, &self.values, &mut self.residual);
            }
            if self.correct(eq, opt, x, &mut core.stats).is_err() {
                continue;
            }
            let update = self.largest_update(eq, opt, x);
            let by = Basis { fresh: false, near, ahead: false, missed: missed(update, last), last, stalled };
            if self.is_solved(core, p, &broken, x, by) {
                return Ok(());
            }
        }
        Err(self.not_converged(core, x))
    }

    /// Whether `x` is a solution, once the currents balance there: the test that every point
    /// of a transient has to pass, see [`point`](crate::tran::point). `dx` is the
    /// correction that is left.
    ///
    /// A transient could try a shorter step instead. Here no other point is any better if
    /// what is left over is rounding, or if the corrections no longer shrink.
    fn is_solved(&mut self, core: &mut Core, p: Problem<'_>, broken: &[bool], x: &[f64], by: Basis) -> bool {
        // A node that is held takes a current from nowhere. And an equation that a law replaces,
        // or that bears the rest of its region, follows from the others and from the law.
        p.hold.iter().for_each(|h| self.residual[h.0 as usize] = 0.0);
        let laws = self.laws.as_ref();
        let exact = laws.is_none_or(|l| {
            l.leave_out(broken, &self.bearers, &mut self.residual);
            l.exactly_kept(broken, x, &self.values)
        });
        let Core { eq, opt, pool, .. } = core;
        let (dx, drive, values, residual) = (&self.dx[..], &self.scaled[..], &self.values, &self.residual[..]);
        let point = Candidate { x, dx, drive, values, residual, step: None };
        let part = opt.reltol.min(BEND);
        exact && point.is_rounding(eq, by.fresh) || {
            let small = by.stalled
                || self.largest_update(eq, opt, x) <= settled(opt)
                    && eq.straight(dx, part)
                    && eq.hardly_moved(x, values, dx, part, opt, pool)
                    && eq.currents_settled(x, dx, drive, values, opt.reltol, by.fresh);
            small && eq.straight(dx, BEND) && point.supported(eq, opt, pool, by)
        }
    }

    /// The largest correction, in tolerances.
    fn largest_update(&self, eq: &Equations, opt: &Options, x: &[f64]) -> f64 {
        self.counting.iter().map(|&u| self.dx[u].abs() / tolerance(eq, opt, u, x[u].abs())).fold(0.0, f64::max)
    }

    /// Whether the currents at every node add up to nothing, compared with the
    /// largest of them, and the laws hold. `fresh`: the derivatives were taken at `x`, too.
    fn balanced(&mut self, eq: &Equations, opt: &Options, p: Problem<'_>, broken: &[bool], x: &[f64], fresh: bool) -> bool {
        let held = |u: usize| p.hold.iter().any(|h| h.0 as usize == u);
        let replaced = |u: usize| self.laws.as_ref().is_some_and(|l| l.replaces(broken, u));
        // The equations that laws replace follow from the others, unless a shunt feeds them.
        let bears = |u: usize| p.shunt == 0.0 && self.laws.as_ref().is_some_and(|l| l.bears(false, broken, &self.bearers, u));
        let excepted = |u: usize| held(u) || replaced(u) || bears(u);
        let at = Point { eq, drive: &self.scaled, x, v: &self.values, rests: false };
        let follow = |l: &Laws| p.shunt > 0.0 || l.others_hold(broken, &self.bearers, at, fresh, opt.reltol);
        eq.balances(x, &self.scaled, &self.values, &self.residual, None, fresh, opt.reltol, excepted)
            && self.laws.as_ref().is_none_or(|l| l.kept(broken, x, &self.values, eq, opt.reltol) && follow(l))
    }

    fn not_converged(&self, core: &mut Core, x: &[f64]) -> Error {
        if let Some((device, end)) = core.eq.held(x, &self.values) {
            match core.held.iter_mut().find(|h| h.0 == device && h.1 == end) {
                Some(again) => again.2 += 1,
                None => core.held.push((device, end, 1)),
            }
        }
        let (eq, opt) = (&core.eq, &core.opt);
        let mut worst: Vec<(f64, usize)> =
            (1..x.len()).map(|u| (self.dx[u].abs() / tolerance(eq, opt, u, x[u].abs()), u)).collect();
        worst.sort_by(|a, b| b.0.total_cmp(&a.0));
        let unknowns = worst.iter().take(4).map(|&(_, u)| describe(&eq.sys, u as Unknown)).collect();
        Error::NoConvergence { analysis: "operating point", unknowns }
    }
}

/// The first of the nodes in `hold` that the solution `x` has somewhere else: a source is there, or
/// something else that is stronger than the conductance that holds it.
pub(crate) fn not_kept(hold: &[(Unknown, f64)], x: &[f64]) -> Option<(Unknown, f64)> {
    hold.iter().copied().find(|&(u, v)| (x[u as usize] - v).abs() > 1e-3 * v.abs() + 1e-5)
}

/// A solver that knows nothing yet of the circuit with these laws.
fn new_solver(eq: &Equations, laws: &Option<Laws>) -> Solver {
    laws.as_ref().map_or_else(|| Solver::new(&eq.pattern), Laws::solver)
}

/// Largest change of unknown `u` that counts as converged.
pub(crate) fn tolerance(eq: &Equations, opt: &Options, u: usize, size: f64) -> f64 {
    let floor = match eq.sys.kind(u as Unknown) {
        UnknownKind::Voltage => opt.vntol,
        UnknownKind::Current => opt.abstol,
    };
    opt.reltol * size + floor
}
