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

use crate::equations::{Equations, Hold, Mode, Values, Way};
use crate::joined::Joined;
use crate::solver::{finite, Signs, Solver};
use crate::{Core, Error, Stats};
use sumac_device::{Limiting, Unknown, UnknownKind};
use sumac_sparse::Error as LuError;

/// A step in `s` may be wrong by this part of the way so far, or by one tolerance.
const ACCURACY: f64 = 0.1;
/// No node counts as smaller than this part of the largest voltage, and no coil's current as
/// smaller than this part of what would make the flux that the coil gets from others.
const LOWEST: f64 = 0.01;
/// Longest step after another, and shortest.
const LONGER: f64 = 100.0;
const SHORTER: f64 = 8.0;
/// Where Newton's method has found nothing in a step, the next ones are shorter than that
/// one by this factor at least, which `EASIER` brings back to 1 and below step by step.
/// Without it a step that is much too long is tried after every one that succeeds: seven
/// oscillators of SKY130 transistors behind an ideal comparator cost 2 to 4.2 times as many
/// evaluations. With 1 and 0.8 they cost 1.6 to 3 times as many; with 4 and 0.8, and with
/// 2 and 0.5 or 0.9, the same to a quarter.
const HARDER: f64 = 2.0;
const EASIER: f64 = 0.8;
/// Rest is near when a step moves nothing by more than this part of the way.
const NEAR: f64 = 0.05;
/// Newton's iterations in one step in `s`. The start is near, or the step is too long.
const ITERATIONS: usize = 25;
/// So many of them limit junctions, and a diode that has to catch the current of a coil is found on
/// its exponential. But a well that a jump takes from forward to reverse bias is limited in every
/// iteration: in next to no time its charge decides and not its current. The others therefore
/// evaluate every device where Newton's method asks. Without that the start of a memory cell of
/// four transistors takes 42,000 evaluations instead of 1,000, and without any limiting 48 rows of
/// tests/families get worse. With 5 to 20 they come out the same, and so does the work. Where they
/// find nothing and a device was limited to the last, all are limited in a second search: diodes
/// in series begin to conduct one after the other, and four that are steep need 16.
const LIMITED: usize = 8;
/// Largest correction left, as a part of the movement in the step and in tolerances.
const EXACT: f64 = 1e-3;
const SMALLEST: f64 = 1e-12;
/// But a long way excuses no more than so many tolerances. A thousandth of the 960 V that a source
/// goes while it is turned would leave steep diodes in series with many times n Vt too much, and
/// from there the next step finds no solution. With 1 the random circuits come out the same.
const AT_MOST: f64 = 0.1;
/// The same where it has stopped shrinking, for what rounding leaves. What rounding does to the
/// current of a coil that is coupled to others may be more than that: see [`Follow::rounded`].
const NOISY: f64 = 1e-4;
/// What rounding moves an unknown by is this part of its unit at most, or the unit is too small.
const UNSURE: f64 = 0.1;
/// Steps in `s` before the circuit counts as restless. In tests/families it rests after 7
/// to 45, and after 260 where a state has only just ceased to exist and lets go slowly.
const STEPS: usize = 1000;
/// So many changes of state are taken on the way, each where it is due, and each takes up to twenty
/// steps. If there are more, the devices had better be held until the circuit rests, and then change
/// together. With 16 here a start of 256 comparators or of a thousand takes 770 to 860 evaluations
/// and with 4 it takes 300 to 350. With 64 `STEPS` is too few for one of 64.
const FLIPS: usize = 16;
/// The step that ends at such a change goes no further than this part of the way, or one tolerance.
/// What changes first may turn the others back, and they keep their order as far as their thresholds
/// lie further apart than that. Where the first of two comparators pulls their input down after a
/// fold, the second one flipped as well in 19 of 36 runs with 0.1 here, and in none with 0.01. A start
/// with 16 comparators takes 1,600 evaluations then instead of 700.
const BESIDE: f64 = 0.01;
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
/// A node counts as storing at least this part of its charge against ground. If the two ends of
/// a capacitor store nothing else, their charges tell only the difference of their voltages, and
/// the rest would be rounding.
const GROUNDED: f64 = 1e-9;
/// In this part of a time there is no conduction to speak of.
const NO_TIME: f64 = 1e-6;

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
#[derive(Clone, Copy)]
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
    coupled: Vec<Coupled>,
    solver: Solver,
    /// The matrix without the large capacitors, and what it takes to put them in, if there are any:
    /// see [`crate::joined`].
    joined: Option<Large>,
    residual: Vec<f64>,
    dx: Vec<f64>,
    unit: Vec<f64>,
    from: Vec<f64>,
    start: Vec<f64>,
    /// Where the last step leads with every device held, and the states that they ask for where
    /// it leads without that. See [`Follow::advance`].
    smooth: Vec<f64>,
    states: Vec<f64>,
    /// The last step, and what each unknown has covered.
    step: Vec<f64>,
    way: Vec<f64>,
    /// What the equations of sources lack yet.
    lack: Vec<f64>,
    /// The vanishing capacitance at each node, compared with that at a bare one.
    share: Vec<f64>,
    /// See [`Equations::charged_by_conduction`] and [`Equations::storing`].
    pub holding: Vec<(Unknown, u32)>,
    pub storing: Vec<(Unknown, u32)>,
    /// Those of them that store flux.
    pub coils: Vec<(Unknown, u32)>,
}

struct Large {
    joined: Joined,
    /// The constant capacitances without them, and all others.
    c0: Vec<f64>,
    c: Vec<f64>,
    plain: Vec<f64>,
    /// What holds each unknown in the matrix, by its place there.
    held: Vec<f64>,
    /// What flows into each island where the last evaluation was: see [`crate::joined::Links::lifts`].
    lifts: Vec<f64>,
}

/// Two coupled coils, as one of them sees it.
#[derive(Clone, Copy)]
pub(crate) struct Coupled {
    pub coil: usize,
    pub other: usize,
    /// The current in the coil that makes as much flux there as an ampere in the other.
    pub worth: f64,
    /// The part of the flux that the two do not share.
    pub leaks: f64,
}

/// All pairs of them, each from both sides.
pub(crate) fn coupled(eq: &Equations) -> Vec<Coupled> {
    let flux = |row, col| eq.position(row, col).map_or(0.0, |k| eq.c0[k].abs());
    let is_coil = |u: Unknown| eq.sys.kind(u) == UnknownKind::Current && flux(u, u) > 0.0;
    let pairs = eq.sys.stamps.iter().filter(|s| s.c != 0.0 && s.row != s.col && is_coil(s.row) && is_coil(s.col));
    let seen = pairs.map(|s| {
        let (worth, back) = (flux(s.row, s.col) / flux(s.row, s.row), flux(s.col, s.row) / flux(s.col, s.col));
        Coupled { coil: s.row as usize, other: s.col as usize, worth, leaks: 1.0 - worth * back }
    });
    seen.collect()
}

/// How much time a circuit has to answer a push.
#[derive(Clone, Copy)]
pub(crate) struct Span {
    /// The nodes that have a name, and the coils.
    pub circuit: f64,
    /// The nodes inside devices.
    inside: f64,
}

impl Span {
    /// All of it has so long.
    pub fn all(length: f64) -> Span {
        Span { circuit: length, inside: length }
    }
    /// The same, but what counts is what remains. A node inside a device has a time constant of its
    /// own. It is at rest again soon, and lets go of the nodes that it has taken along, so it
    /// answers as if it were there already. If it kept what it has, a jump would seem to move the
    /// drain of a SKY130 transistor eight times as far as it does for good.
    pub fn settled(length: f64) -> Span {
        Span { circuit: length, inside: length / NO_TIME }
    }
    /// What remains if nothing conducts between the nodes that have a name.
    pub fn none(length: f64) -> Span {
        Span { circuit: NO_TIME * length, ..Span::settled(length) }
    }
}

/// What slows the circuit down in a step in `s`: the conductance between each node and
/// where it was, and the part of `lack` that is still allowed.
#[derive(Clone, Copy)]
struct Slow {
    hold: f64,
    lack: f64,
}

/// What a step in `s` has come to.
struct Advance {
    /// There is a solution, in `x`.
    found: bool,
    /// Devices ask for another state where the step leads without it, to `smooth`.
    due: bool,
    /// The last evaluation was at `x`.
    here: bool,
}

impl Follow {
    pub fn new(eq: &Equations) -> Follow {
        let zero = || vec![0.0; eq.len()];
        let (storing, values) = (eq.storing(), eq.values());
        let joined = (!eq.links.is_empty()).then(|| {
            let zero = || vec![0.0; eq.pattern.nnz()];
            let joined = Joined::new(&eq.pattern, &eq.links, |u| Some(u as usize - 1), true);
            Large { joined, c0: eq.unlinked(&eq.links), c: zero(), plain: zero(), held: vec![0.0; eq.len() - 1], lifts: Vec::new() }
        });
        Follow {
            coupled: coupled(eq),
            smooth: zero(),
            states: values.memory.clone(),
            values,
            solver: Solver::new(joined.as_ref().map_or(&eq.pattern, |l| &l.joined.pattern)),
            joined,
            residual: zero(),
            dx: zero(),
            unit: zero(),
            from: zero(),
            start: zero(),
            step: zero(),
            way: zero(),
            lack: zero(),
            share: zero(),
            holding: eq.charged_by_conduction(),
            coils: storing.iter().copied().filter(|(u, _)| eq.sys.kind(*u) == UnknownKind::Current).collect(),
            storing,
        }
    }

    pub fn solver(&mut self) -> &mut Solver {
        &mut self.solver
    }
    /// Follow the circuit from `x` to where it rests. `values.memory` holds the states
    /// of the devices.
    pub fn run(&mut self, core: &mut Core, held: Held<'_>, units: Units<'_>, x: &mut [f64]) -> Result<End, Error> {
        self.way.fill(0.0);
        let mut steps = 0;
        for _ in 0..=FLIPS {
            if let Some(end) = self.follow(core, held, units, &mut steps, x)? {
                return Ok(end);
            }
        }
        Ok(End::Lost)
    }

    /// The same, but only to where a device changes its state that is not held, if that moves
    /// anything at once. There is no end yet then: the circuit has to set out anew from `x`.
    fn follow(&mut self, core: &mut Core, held: Held<'_>, units: Units<'_>, steps: &mut usize, x: &mut [f64]) -> Result<Option<End>, Error> {
        let n = x.len();
        let highest = (1..core.eq.sys.n_nodes()).fold(0.0f64, |m, u| m.max(units.size[u]).max(x[u].abs()));
        self.measure(core, units, LOWEST * highest, x);
        self.lack.fill(0.0);
        let free = Slow { hold: 0.0, lack: 0.0 };
        self.evaluate(core, held, free, x, Limiting::Adopt);
        if !finite(&self.residual) || !finite(&self.solver.a) {
            return Ok(Some(End::Lost));
        }
        // What a device that is not held asks for here, it gets here.
        core.eq.flip(held.hold, &mut self.values);
        let largest = self.shares(&core.eq, held.alpha);
        for u in (1..n).filter(|&u| units.counts[u] == 0.0) {
            self.lack[u] = self.residual[u];
        }
        let sudden = (1..n).any(|u| self.lack[u].abs() > core.opt.reltol * highest + core.opt.vntol);
        self.from.copy_from_slice(x);
        self.start.copy_from_slice(x);
        self.step.fill(0.0);
        // Sources find their currents first: until then the balance of a node tells nothing.
        // Those that turn begin to, as the current that this takes may be read by something.
        // No device changes its state in this step, or Newton's method might do it on its way.
        let mut still = STILL * largest;
        // Finite, or a search for something harder still would have no end.
        let most = (SHORTEST * still).min(f64::MAX);
        let turning = |hold: f64| if sudden { hold / (hold + largest) } else { 0.0 };
        let all = Held { hold: Hold::All, ..held };
        let mut lack = turning(still);
        let enough = self.enough(&core.eq).min(most);
        while !self.solve(core, all, Slow { hold: still, lack }, f64::INFINITY, x)? {
            // Where a large current flows from the beginning the step is not short yet. Where it
            // is, a shorter one only finds that less moves in it.
            if still >= enough {
                return Ok(Some(End::Lost));
            }
            still *= LONGER;
            lack = turning(still);
            x.copy_from_slice(&self.from);
        }
        // Where every step is short enough, the matrix has this sign. It changes when
        // a step is longer than the time in which something grows: such a step goes
        // back to the point that the circuit is leaving.
        let sign = self.solver.signs().determinant_is_negative();
        self.start.copy_from_slice(x);
        // What holds a node still flows through the ammeter beside it, and a source that reads this
        // current is a long way off now.
        self.measure(core, units, LOWEST * highest, x);
        self.evaluate(core, held, free, x, Limiting::Adopt);
        core.eq.flip(held.hold, &mut self.values);
        // The first step moves nothing by more than a tolerance.
        let mut hold = if sudden { still } else { self.enough(&core.eq).clamp(NOTHING, still) };
        let mut before = f64::INFINITY;
        // Conductance at which to look for rest again.
        let mut look = f64::INFINITY;
        // Often nothing has to move.
        let mut near = !sudden;
        // The steps have to be shorter than this for a while.
        let mut least = 0.0;
        while *steps < STEPS {
            core.cancel.check()?;
            self.from.copy_from_slice(x);
            if near && hold < look || hold <= NOTHING {
                // Without anything to slow it down: is this where it rests?
                let most = 2.0 * NEAR * self.reach(x).max(1.0) + 1.0;
                let end = self.advance(core, held, free, most, sign, x)?;
                if end.found && (end.here || self.solve(core, held, free, most, x)?) {
                    return Ok(Some(End::Rest));
                }
                x.copy_from_slice(&self.from);
                if hold <= NOTHING {
                    return Ok(Some(End::Lost));
                }
                look = hold / LONGER;
                near = false;
            }
            let slow = Slow { hold, lack: lack * turning(hold) };
            let step = self.advance(core, held, slow, f64::INFINITY, sign, x)?;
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
            let jumps = step.due && (!step.found || wrong > allowed);
            if jumps && self.largest(|u| self.smooth[u] - self.from[u]) <= (BESIDE * self.reach(&self.smooth)).max(1.0) {
                // What the change moves at once is as much in a shorter step. It is taken here,
                // where the way up to it is short.
                x.copy_from_slice(&self.smooth);
                *steps += 1;
                return Ok(None);
            }
            if !step.found {
                x.copy_from_slice(&self.from);
                least = HARDER * hold;
                // As long as the last one that succeeded, if that was not much shorter.
                hold = if before > hold { (SHORTER * hold).min(before.max(least)) } else { SHORTER * hold };
                if hold > most {
                    return Ok(Some(End::Lost));
                }
                continue;
            }
            let change = (0.7 * allowed / wrong.max(1e-9 * allowed)).sqrt();
            if wrong > allowed {
                x.copy_from_slice(&self.from);
                hold *= (1.0 / change).clamp(2.0, SHORTER);
                if hold > most {
                    return Ok(Some(End::Lost));
                }
                continue;
            }
            *steps += 1;
            for u in 1..n {
                self.step[u] = x[u] - self.from[u];
                self.way[u] += self.step[u].abs() * self.unit[u];
            }
            core.eq.flip(held.hold, &mut self.values);
            near = self.largest(|u| self.step[u]) <= NEAR * self.reach(x);
            (before, lack) = (hold, slow.lack);
            hold = (hold / change.min(LONGER)).max(least).max(NOTHING);
            least *= EASIER;
        }
        let nodes = 1..core.eq.sys.n_nodes();
        let far = nodes.max_by(|&a, &b| self.way[a].total_cmp(&self.way[b])).unwrap_or(0);
        Ok(Some(End::Restless(far as Unknown)))
    }

    /// Solve one step in `s` from `from`, where `x` is as well. A device that is not held may
    /// change its state in it. But Newton's method passes thresholds that the circuit never
    /// reaches, and such a change may hold itself: so it counts only if the device asks for it at
    /// the end of the same step taken with all devices held.
    fn advance(&mut self, core: &mut Core, h: Held<'_>, slow: Slow, most: f64, sign: bool, x: &mut [f64]) -> Result<Advance, Error> {
        let found = self.solve(core, h, slow, most, x)? && self.solver.signs().determinant_is_negative() == sign;
        if !core.eq.flips(h.hold, &self.values) {
            return Ok(Advance { found, due: false, here: true });
        }
        self.smooth.copy_from_slice(x);
        self.states.copy_from_slice(&self.values.new_memory);
        x.copy_from_slice(&self.from);
        let all = Held { hold: Hold::All, ..h };
        let smooth = self.solve(core, all, slow, most, x)? && self.solver.signs().determinant_is_negative() == sign;
        if smooth && !core.eq.flips(h.hold, &self.values) {
            return Ok(Advance { found: true, due: false, here: true });
        }
        x.swap_with_slice(&mut self.smooth);
        self.values.new_memory.copy_from_slice(&self.states);
        // Where the step leads nowhere with all of them held, nothing speaks for the change.
        Ok(Advance { found: found && smooth, due: smooth, here: false })
    }

    /// The tolerance of every unknown at `x`. A node that has been at 0 so far need not be right
    /// relative to that, but to this many volts at `least`.
    fn measure(&mut self, core: &Core, units: Units<'_>, least: f64, x: &[f64]) {
        for (u, unit) in self.unit.iter_mut().enumerate().skip(1) {
            let least = if core.eq.sys.kind(u as Unknown) == UnknownKind::Voltage { least } else { 0.0 };
            let size = units.size[u].max(x[u].abs()).max(least);
            *unit = if units.counts[u] > 0.0 { 1.0 / (core.opt.reltol * size + core.eq.least[u]) } else { 0.0 };
        }
        // Coils with a coupling of 1 hold their common flux only, and share it out anew when the
        // sources find their currents.
        self.measure_coils(core, &units, x);
    }

    /// How far each unknown moves in this time if something comes on top of all else: a current
    /// into each node, a voltage along each branch. `push` is that at first, and then the answer.
    /// All that store charge or flux are asked at once: the two ends of a large capacitor that
    /// store next to nothing against anything else move together, and need next to no charge for
    /// it.
    pub fn respond(&mut self, eq: &Equations, push: &mut [f64], span: Span, stats: &mut Stats) {
        let time = |u: Unknown| if eq.inside(u) { span.inside } else { span.circuit };
        let (values, all, storing) = (&self.values, &self.values.slopes.c, &self.storing);
        if let Some(l) = &mut self.joined {
            l.held.fill(0.0);
            storing.iter().for_each(|(u, k)| l.held[*u as usize - 1] = GROUNDED * all[*k as usize] / time(*u));
        }
        matrix(eq, values, &mut self.joined, &mut self.solver, 1.0 / span.circuit, |a, c| {
            for (a, (row, (g, c))) in a.iter_mut().zip(eq.pattern.row_idx().iter().zip(values.slopes.g.iter().zip(c))) {
                *a = g + c / time(row + 1);
            }
            storing.iter().for_each(|(u, k)| a[*k as usize] += GROUNDED * all[*k as usize] / time(*u));
        });
        self.dx.copy_from_slice(push);
        let solved = self.factor(eq).and_then(|()| self.back(push, false, stats));
        if solved.is_err() || !finite(push) {
            // Each on its own, then.
            push.fill(0.0);
            let c = &self.values.slopes.c;
            for &(u, k) in self.storing.iter().filter(|(_, k)| c[*k as usize] != 0.0) {
                push[u as usize] = span.circuit * self.dx[u as usize] / c[k as usize];
            }
        }
    }

    /// The signs of the pivots in a step of this length, where the last run has ended.
    pub fn signs_in(&mut self, eq: &Equations, length: f64) -> Option<Signs> {
        let values = &self.values;
        self.joined.iter_mut().for_each(|l| l.held.fill(0.0));
        matrix(eq, values, &mut self.joined, &mut self.solver, 1.0 / length, |a, c| {
            for (a, (g, c)) in a.iter_mut().zip(values.slopes.g.iter().zip(c)) {
                *a = g + c / length;
            }
        });
        self.factor(eq).is_ok().then(|| self.solver.signs().clone())
    }

    fn factor(&mut self, eq: &Equations) -> Result<(), LuError> {
        self.solver.factor(self.joined.as_ref().map_or(&eq.pattern, |l| &l.joined.pattern))
    }
    /// Solve in place for the matrix factored last. If `b` is what is `left_over`, the islands get what
    /// flows into them.
    fn back(&mut self, b: &mut [f64], left_over: bool, stats: &mut Stats) -> Result<(), LuError> {
        self.joined.iter().for_each(|l| l.joined.right(&mut b[1..], left_over.then_some(&l.lifts)));
        self.solver.solve(&mut b[1..], stats)?;
        self.joined.iter().for_each(|l| l.joined.back(&mut b[1..]));
        Ok(())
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

    /// The unit of a coupled coil's current. Where next to nothing flows in one winding and
    /// amperes in another, the flux of the first is that of the other, and right to rounding
    /// only: the current that has to make up for that would never be right to a part of itself.
    /// Flux is the measure and not the ampere, as windings differ in size: an ampere in 1 uH
    /// makes as much of it as 32 mA in 1 mH.
    fn measure_coils(&mut self, core: &Core, units: &Units<'_>, x: &[f64]) {
        for &Coupled { coil: u, other, worth, .. } in &self.coupled {
            let size = x[u].abs().max(LOWEST * worth * units.size[other].max(x[other].abs()));
            self.unit[u] = self.unit[u].min(1.0 / (core.opt.reltol * size + core.eq.least[u]));
        }
    }

    /// The hold at which what flows where the last evaluation was moves no node by more than a
    /// tolerance in a step.
    fn enough(&self, eq: &Equations) -> f64 {
        let nodes = (1..self.unit.len()).filter(|&u| eq.sys.kind(u as Unknown) == UnknownKind::Voltage);
        nodes.fold(0.0, |m, u| m.max(self.residual[u].abs() * self.unit[u] / self.share[u]))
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
        let mode = Mode { time: h.time, charges: true, way: Way::On, derivatives: true, sums: true, limiting, hold: h.hold, gmin: opt.gmin };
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
        let (residual, share, from) = (&mut self.residual, &self.share, &self.from);
        if let Some(l) = &mut self.joined {
            let holds = |u: usize| if eq.diagonal(u as Unknown).is_some() { slow.hold * share[u] } else { 0.0 };
            l.held.iter_mut().enumerate().for_each(|(k, held)| *held = holds(k + 1));
            l.lifts = eq.links.lifts(x, |u| l.held[u as usize - 1], from);
        }
        matrix(eq, v, &mut self.joined, &mut self.solver, h.alpha, |a, c| {
            for (a, (g, c)) in a.iter_mut().zip(v.slopes.g.iter().zip(c)) {
                *a = g + h.alpha * c;
            }
            if slow.hold > 0.0 {
                for u in 1..x.len() {
                    if let Some(k) = eq.diagonal(u as Unknown) {
                        let hold = slow.hold * share[u];
                        a[k] += hold;
                        residual[u] += hold * (x[u] - from[u]);
                    }
                }
            }
        });
        flags.limited
    }

    /// Newton's method for one step in `s`. Returns whether it found the solution without
    /// going further than `most` tolerances.
    fn solve(&mut self, core: &mut Core, h: Held<'_>, slow: Slow, most: f64, x: &mut [f64]) -> Result<bool, Error> {
        match self.search(core, h, slow, most, LIMITED, x)? {
            Search::Found => Ok(true),
            Search::Nothing => Ok(false),
            Search::Limited => {
                x.copy_from_slice(&self.from);
                Ok(self.search(core, h, slow, most, ITERATIONS, x)? == Search::Found)
            }
        }
    }

    /// The same with junctions limited in the first `limits` iterations.
    fn search(&mut self, core: &mut Core, h: Held<'_>, slow: Slow, most: f64, limits: usize, x: &mut [f64]) -> Result<Search, Error> {
        let mut last = f64::INFINITY;
        let mut worse = 0;
        let mut failed = Search::Nothing;
        for k in 0..ITERATIONS {
            core.cancel.check()?;
            let limiting = if (1..=limits).contains(&k) { Limiting::On } else { Limiting::Adopt };
            let limited = self.evaluate(core, h, slow, x, limiting);
            if k == limits && limited {
                failed = Search::Limited;
            }
            for (d, r) in self.dx.iter_mut().zip(&self.residual) {
                *d = -r;
            }
            self.dx[0] = 0.0;
            let mut dx = std::mem::take(&mut self.dx);
            let solved = self.factor(&core.eq).and_then(|()| self.back(&mut dx, true, &mut core.stats));
            self.dx = dx;
            if solved.is_err() {
                return Ok(failed);
            }
            let update = self.largest(|u| self.dx[u]);
            let halts = !limited && update >= 0.5 * last;
            if halts && update > NOISY && self.rounded(&core.eq, h, slow, x) {
                // Nothing is known any better than that.
                self.unit.iter_mut().zip(&self.dx).for_each(|(unit, d)| *unit = unit.min(UNSURE / d.abs()));
                return Ok(Search::Found);
            }
            for (x, d) in x.iter_mut().zip(&self.dx) {
                *x += d;
            }
            if !finite(x) {
                return Ok(failed);
            }
            // Where a state has just ceased to exist, the circuit creeps away from it by
            // much less than a tolerance in a step, and that movement has to be right.
            let moved = self.largest(|u| x[u] - self.from[u]);
            if moved > most {
                return Ok(Search::Nothing);
            }
            if !limited && update <= (EXACT * moved).min(AT_MOST) + SMALLEST || halts && update <= NOISY {
                return Ok(Search::Found);
            }
            worse += u32::from(!limited && update > last);
            if worse > 2 {
                return Ok(failed);
            }
            last = update;
        }
        Ok(failed)
    }

    /// Whether no more is left over at `x`, where the last evaluation was, than rounding may have
    /// made of nothing. The correction that this asks for may be large. If one of two coils that
    /// are coupled by 0.99 carries 3 A, the current of the other is known to 0.3 pA only.
    fn rounded(&self, eq: &Equations, h: Held<'_>, slow: Slow, x: &[f64]) -> bool {
        (1..x.len()).all(|r| {
            let hold = eq.diagonal(r as Unknown).map_or(0.0, |_| slow.hold * self.share[r]);
            let known = h.alpha * h.charge[r].abs() + slow.lack * self.lack[r].abs() + hold * x[r].abs();
            self.residual[r].abs() <= eq.rounding_of(r, x, h.drive, &self.values, h.alpha, known, true)
        })
    }
}

/// Put together the matrix of a step in which charges count `alpha` times. `fill` writes it on the
/// pattern of the equations, with the capacitances that it is given.
fn matrix(eq: &Equations, v: &Values, large: &mut Option<Large>, solver: &mut Solver, alpha: f64, fill: impl FnOnce(&mut [f64], &[f64])) {
    let Some(l) = large else { return fill(&mut solver.a, &v.slopes.c) };
    eq.capacitances(&l.c0, v, &mut l.c);
    fill(&mut l.plain, &l.c);
    l.joined.matrix(&l.plain, alpha, Some(&l.held), &mut solver.a);
}

/// What a search with Newton's method has come to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Search {
    Found,
    Nothing,
    /// Nothing, but some device was still limited in the last iteration that limits any.
    Limited,
}

/// How far a solution may be, in tolerances, from where the circuit was followed to and
/// still be the same state.
pub(crate) const JUMP: f64 = 10.0;
