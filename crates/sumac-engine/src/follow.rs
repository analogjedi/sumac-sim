/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Where a circuit goes when its equations have no continuous solution.
//!
//! A comparator with hysteresis that nothing slows down, a relay, a coil whose path is
//! opened: some unknowns have to change in no time, while every charge and flux stays
//! what it was. Of the states that the equations allow then, a real circuit goes to the
//! one that its stray capacitances lead to. So give every node a capacitance to ground,
//! let all of them vanish together, and follow
//!
//! ```text
//! dv/ds = -(sum of the currents that leave the node)
//! ```
//!
//! in a time `s` of its own until nothing moves. The charges of real capacitances are held
//! meanwhile, but for what the currents carry in one short step of true time. It is backward
//! Euler's, so that is counted, and nothing else.
//!
//! A real capacitance is much larger than a vanishing one, so its node goes at once where
//! the charges want it. And a source that jumps takes its node along whatever the
//! capacitance: it is turned from the old value to the new one gradually, and faster than
//! anything moves that only the vanishing ones hold. Both matter where transistors are: their
//! charge is no straight line and may be the same at more than one voltage.
//!
//! The way is followed, not only its end sought: Newton's method from the old point may
//! land on any solution, also on one that no capacitance would ever rest at.

use crate::equations::{Equations, Hold, Mode, Values};
use crate::solver::{finite, Solver};
use crate::{Core, Error};
use sumac_circuit::Options;
use sumac_device::{Limiting, Unknown, UnknownKind};

/// A step in `s` may be wrong by this part of the way so far, or by one tolerance.
const ACCURACY: f64 = 0.1;
/// No node counts as smaller than this part of the largest voltage.
const LOWEST: f64 = 0.01;
/// Longest step after another, and shortest.
const LONGER: f64 = 100.0;
const SHORTER: f64 = 8.0;
/// Rest is near when a step moves nothing by more than this part of the way.
const NEAR: f64 = 0.05;
/// Newton's iterations in one step in `s`. The start is near, or the step is too long.
const ITERATIONS: usize = 25;
/// Largest correction left, as a part of the movement in the step and in tolerances.
const EXACT: f64 = 1e-3;
const SMALLEST: f64 = 1e-12;
/// The same where it has stopped shrinking, for what rounding leaves.
const NOISY: f64 = 1e-4;
/// Steps in `s` before the circuit counts as restless. In tests/families it rests after 7
/// to 45, and after 260 where a state has only just ceased to exist and lets go slowly.
const STEPS: usize = 1000;
/// The conductance that holds a node still, compared with the largest there is.
const STILL: f64 = 1e3;
/// A node with a real capacitance goes this much faster where its charge wants it than any
/// conductance moves another node. What is below `LEAST` farads is a vanishing capacitance.
const FASTER: f64 = 1e3;
const LEAST: f64 = 1e-20;
/// How much harder than that a step in `s` may hold them. The first one is right only if
/// nothing moves by more than two tolerances. With 1e3 a third of the decks with ideal
/// switches in tests/families get no first step.
const SHORTEST: f64 = 1e10;
/// A conductance next to nothing: no leakage is smaller.
const NOTHING: f64 = 1e-16;

/// The equations of one short step of the length `1 / alpha` in true time that starts with
/// `charge`.
#[derive(Clone, Copy)]
pub(crate) struct Held<'a> {
    pub time: f64,
    pub alpha: f64,
    pub charge: &'a [f64],
    pub drive: &'a [f64],
    pub hold: Hold,
}

/// Units in which a movement is measured: `reltol` of the largest value that the
/// unknown has had, or of the present one. 0 for currents that follow from the rest.
pub(crate) struct Units<'a> {
    pub size: &'a [f64],
    pub counts: &'a [f64],
}

pub(crate) enum End {
    Rest,
    /// It goes on for ever. This node has gone the longest way.
    Restless(Unknown),
    /// No step in `s` was short enough to be solved.
    Lost,
}

pub(crate) struct Follow {
    pub values: Values,
    solver: Solver,
    residual: Vec<f64>,
    dx: Vec<f64>,
    unit: Vec<f64>,
    from: Vec<f64>,
    start: Vec<f64>,
    /// The last step, and what each unknown has covered.
    step: Vec<f64>,
    way: Vec<f64>,
    /// What the equations of sources lack yet.
    lack: Vec<f64>,
    /// The vanishing capacitance at each node, compared with that at a bare one.
    share: Vec<f64>,
}

/// What slows the circuit down in a step in `s`: the conductance between each node and
/// where it was, and the part of `lack` that is still allowed.
#[derive(Clone, Copy)]
struct Slow {
    hold: f64,
    lack: f64,
}

impl Follow {
    pub fn new(eq: &Equations) -> Follow {
        let zero = || vec![0.0; eq.len()];
        Follow {
            values: eq.values(),
            solver: Solver::new(&eq.pattern),
            residual: zero(),
            dx: zero(),
            unit: zero(),
            from: zero(),
            start: zero(),
            step: zero(),
            way: zero(),
            lack: zero(),
            share: zero(),
        }
    }

    /// Follow the circuit from `x` to where it rests. `values.memory` holds the states
    /// of the devices.
    pub fn run(&mut self, core: &mut Core, held: Held<'_>, units: Units<'_>, x: &mut [f64]) -> Result<End, Error> {
        let n = x.len();
        let is_node = |eq: &Equations, u: usize| eq.sys.kind(u as Unknown) == UnknownKind::Voltage;
        let highest = (1..core.eq.sys.n_nodes()).fold(0.0f64, |m, u| m.max(units.size[u]).max(x[u].abs()));
        for u in 1..n {
            // A node that has been at 0 so far need not be right relative to that.
            let least = if is_node(&core.eq, u) { LOWEST * highest } else { 0.0 };
            let size = units.size[u].max(x[u].abs()).max(least);
            self.unit[u] = if units.counts[u] > 0.0 { 1.0 / (core.opt.reltol * size + core.eq.least[u]) } else { 0.0 };
        }
        self.lack.fill(0.0);
        let free = Slow { hold: 0.0, lack: 0.0 };
        self.evaluate(core, held, free, x, Limiting::Adopt);
        if !finite(&self.residual) || !finite(&self.solver.a) {
            return Ok(End::Lost);
        }
        let largest = self.shares(&core.eq, held.alpha);
        for u in (1..n).filter(|&u| units.counts[u] == 0.0) {
            self.lack[u] = self.residual[u];
        }
        let sudden = (1..n).any(|u| self.lack[u].abs() > core.opt.reltol * highest + core.opt.vntol);
        self.from.copy_from_slice(x);
        self.start.copy_from_slice(x);
        self.way.fill(0.0);
        self.step.fill(0.0);
        // Sources find their currents first: until then the balance of a node tells nothing.
        // Those that turn begin to, as the current that this takes may be read by something.
        let still = STILL * largest;
        let turning = |hold: f64| if sudden { hold / (hold + largest) } else { 0.0 };
        let mut lack = turning(still);
        if !self.solve(core, held, Slow { hold: still, lack }, f64::INFINITY, x)? {
            return Ok(End::Lost);
        }
        // Where every step is short enough, the matrix has this sign. It changes when
        // a step is longer than the time in which something grows: such a step goes
        // back to the point that the circuit is leaving.
        let sign = self.solver.signs().determinant_is_negative();
        self.start.copy_from_slice(x);
        self.evaluate(core, held, free, x, Limiting::Adopt);
        // The first step moves nothing by more than a tolerance.
        let rate = (1..n).filter(|&u| is_node(&core.eq, u)).fold(0.0f64, |m, u| m.max(self.residual[u].abs() * self.unit[u] / self.share[u]));
        let mut hold = if sudden { still } else { rate.clamp(NOTHING, still) };
        let most = SHORTEST * still;
        let mut before = f64::INFINITY;
        // Conductance at which to look for rest again.
        let mut look = f64::INFINITY;
        // Often nothing has to move.
        let mut near = !sudden;
        for _ in 0..STEPS {
            core.cancel.check()?;
            self.from.copy_from_slice(x);
            if near && hold < look || hold <= NOTHING {
                // Without anything to slow it down: is this where it rests?
                let most = 2.0 * NEAR * self.reach(x).max(1.0) + 1.0;
                let there = self.solve(core, held, free, most, x)? && self.solver.signs().determinant_is_negative() == sign;
                if there {
                    return Ok(End::Rest);
                }
                x.copy_from_slice(&self.from);
                if hold <= NOTHING {
                    return Ok(End::Lost);
                }
                look = hold / LONGER;
                near = false;
            }
            let slow = Slow { hold, lack: lack * turning(hold) };
            let solved = self.solve(core, held, slow, f64::INFINITY, x)? && self.solver.signs().determinant_is_negative() == sign;
            if !solved {
                x.copy_from_slice(&self.from);
                hold *= SHORTER;
                if hold > most {
                    return Ok(End::Lost);
                }
                continue;
            }
            // Half of what the speed has changed by in this step. The first one compares
            // with rest. But a source that turns moves from the start, and the first step
            // then is as short as `still` makes it.
            let ratio = if before.is_finite() { before / hold } else { 0.0 };
            let wrong = if sudden && before.is_infinite() {
                0.0
            } else {
                0.5 * self.largest(|u| x[u] - self.from[u] - ratio * self.step[u])
            };
            let allowed = (ACCURACY * self.reach(x)).max(1.0);
            let change = (0.7 * allowed / wrong.max(1e-9 * allowed)).sqrt();
            if wrong > allowed {
                x.copy_from_slice(&self.from);
                hold *= (1.0 / change).clamp(2.0, SHORTER);
                if hold > most {
                    return Ok(End::Lost);
                }
                continue;
            }
            for u in 1..n {
                self.step[u] = x[u] - self.from[u];
                self.way[u] += self.step[u].abs() * self.unit[u];
            }
            near = self.largest(|u| self.step[u]) <= NEAR * self.reach(x);
            (before, lack) = (hold, slow.lack);
            hold = (hold / change.min(LONGER)).max(NOTHING);
        }
        let nodes = 1..core.eq.sys.n_nodes();
        let far = nodes.max_by(|&a, &b| self.way[a].total_cmp(&self.way[b])).unwrap_or(0);
        Ok(End::Restless(far as Unknown))
    }

    fn largest(&self, d: impl Fn(usize) -> f64) -> f64 {
        (1..self.unit.len()).fold(0.0, |m, u| {
            let d = d(u).abs() * self.unit[u];
            if d > m || d.is_nan() { d } else { m }
        })
    }
    /// How far the farthest unknown is from where it began.
    fn reach(&self, x: &[f64]) -> f64 {
        self.largest(|u| x[u] - self.start[u])
    }

    /// Find the vanishing capacitance at each node, and return the largest slope there is.
    fn shares(&mut self, eq: &Equations, alpha: f64) -> f64 {
        let v = &self.values.slopes;
        let at = |of: &[f64], u: usize| eq.diagonal(u as Unknown).map_or(0.0, |k| of[k].abs());
        // Gains count as well: they make conductances out of others.
        let largest = v.g.iter().fold(1.0f64, |m, g| m.max(g.abs()));
        for (u, share) in self.share.iter_mut().enumerate().skip(1) {
            let c = at(&v.c, u);
*share = if c > LEAST { (alpha * c / largest).max(1.0) / FASTER } else { 1.0 };
        }
        largest
    }

    fn evaluate(&mut self, core: &mut Core, h: Held<'_>, slow: Slow, x: &[f64], limiting: Limiting) -> bool {
        let Core { eq, opt, pool, stats, .. } = core;
        let mode = Mode { time: h.time, charges: true, derivatives: true, sums: true, limiting, hold: h.hold, gmin: opt.gmin };
        let flags = eq.eval(x, h.drive, mode, &mut self.values, pool);
        stats.evaluations += 1;
        let v = &self.values;
        for (r, ((i, q), q0)) in self.residual.iter_mut().zip(v.current.iter().zip(&v.charge).zip(h.charge)) {
            *r = i + h.alpha * (q - q0);
        }
        for (r, lack) in self.residual.iter_mut().zip(&self.lack) {
            *r -= slow.lack * lack;
        }
        self.residual[0] = 0.0;
        for (a, (g, c)) in self.solver.a.iter_mut().zip(v.slopes.g.iter().zip(&v.slopes.c)) {
            *a = g + h.alpha * c;
        }
        if slow.hold > 0.0 {
            for u in 1..x.len() {
                if let Some(k) = eq.diagonal(u as Unknown) {
                    let hold = slow.hold * self.share[u];
                    self.solver.a[k] += hold;
                    self.residual[u] += hold * (x[u] - self.from[u]);
                }
            }
        }
        flags.limited
    }

    /// Newton's method for one step in `s`. Returns whether it found the solution without
    /// going further than `most` tolerances.
    fn solve(&mut self, core: &mut Core, h: Held<'_>, slow: Slow, most: f64, x: &mut [f64]) -> Result<bool, Error> {
        let mut last = f64::INFINITY;
        let mut worse = 0;
        for k in 0..ITERATIONS {
            core.cancel.check()?;
            let limited = self.evaluate(core, h, slow, x, if k == 0 { Limiting::Adopt } else { Limiting::On });
            for (d, r) in self.dx.iter_mut().zip(&self.residual) {
                *d = -r;
            }
            self.dx[0] = 0.0;
            if self.solver.factor(&core.eq.pattern).and_then(|()| self.solver.solve(&mut self.dx[1..], &mut core.stats)).is_err() {
                return Ok(false);
            }
            for (x, d) in x.iter_mut().zip(&self.dx) {
                *x += d;
            }
            if !finite(x) {
                return Ok(false);
            }
            let update = self.largest(|u| self.dx[u]);
            // Where a state has just ceased to exist, the circuit creeps away from it by
            // much less than a tolerance in a step, and that movement has to be right.
            let moved = self.largest(|u| x[u] - self.from[u]);
            if moved > most {
                return Ok(false);
            }
            if !limited && (update <= EXACT * moved + SMALLEST || update <= NOISY && update >= 0.5 * last) {
                return Ok(true);
            }
            worse += u32::from(!limited && update > last);
            if worse > 2 {
                return Ok(false);
            }
            last = update;
        }
        Ok(false)
    }
}

/// Largest correction and movement that go unnoticed, for messages: a node has jumped if
/// it has moved by more than this many tolerances in no time.
pub(crate) const JUMP: f64 = 10.0;

/// The circuit node that has moved most between two points, if any has jumped.
pub(crate) fn jumped(eq: &Equations, opt: &Options, size: &[f64], from: &[f64], to: &[f64]) -> Option<Unknown> {
    let moved = |u: usize| (to[u] - from[u]).abs() / (opt.reltol * size[u].max(to[u].abs()) + eq.least[u]);
    let most = (1..eq.sys.n_nodes()).max_by(|&a, &b| moved(a).total_cmp(&moved(b)))?;
    (moved(most) > JUMP).then_some(most as Unknown)
}
