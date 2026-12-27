/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Integrals over time in a DC solution.
//!
//! No equation of the steady state contains the value of an integral, only that what it
//! integrates is 0. A regulator with an ideal integrator rests where that holds. The phase of
//! an oscillator never does. So every integral is held at its start first, and then each that
//! is part of a loop is let go: it moves as in time, while everything else follows at once,
//! until it stands still. Where it does not come to rest it stays at its start.

use super::{new_solver, not_kept, tolerance, Dc, Problem, Start, DETERMINED, HOLD, LARGEST};
use crate::equations::Equations;
use crate::solver::describe;
use crate::{Core, Error};
use sumac_circuit::{Circuit, NodeId};
use sumac_device::{Rule, Unknown, UnknownKind};
use sumac_sparse::Pattern;
use std::collections::HashSet;
use std::mem::replace;

/// How far an integral goes in the first step, in volts: less than half of what a junction needs
/// to change its current by a factor e, so that the way is that of the circuit.
const FIRST: f64 = 1e-2;
/// Each step in time is so many times as long as the one before, and so many times shorter after
/// one that did not succeed.
const LONGER: f64 = 3.0;
const SHORTER: f64 = 8.0;
/// So many steps are taken: from the first one, that is a factor of 1e47 in time.
const STEPS: usize = 100;
/// So many of them may fail.
const FAILURES: usize = 20;
/// If a group as a whole does not rest, each of its integrals is let go alone, until so many of
/// them have not rested either. It takes all the steps to find that out, and a circuit may have
/// hundreds of oscillators in one loop. No more than that are tried in turn behind charge pumps.
const ALONE: usize = 10;
/// Steps in seconds, for an integral that is a node of 1 F, see [`Dc::hold_softly`], in the order in
/// which they are tried. In the first one a phase at 1 GHz moves by 6 times `vntol`, and in the
/// third one by nothing that counts. The longer the step is, the more is left of it beside the
/// rounding of the conductances: an oscillator that gains 10 Hz for each volt needs the others.
const INSTANTS: [f64; 6] = [1e-15, 1e-18, 1e-21, 1e-12, 1e-9, 1e-6];
/// The rest is the one to which the way led if it is not further away than so many tolerances.
const NEAR: f64 = 10.0;
/// A node that `.ic` holds follows it to so many volts for each volt: what is there conducts a
/// millionth of what holds the node, 10 kS, at most.
const FOLLOWS: f64 = 1e-6;
/// Two voltages are the same if they differ by so many parts, some tens of units in the last place.
const ROUNDED: f64 = 64.0 * f64::EPSILON;

/// The integrals that depend on themselves, in groups that depend on each other. A group comes
/// after those that it depends on. One of `given` is none of them: its start is a number.
pub(crate) fn loops(eq: &Equations, circuit: &Circuit, given: &[NodeId]) -> Vec<Vec<Unknown>> {
    let integrals: HashSet<Unknown> = circuit.integrals.iter().copied().collect();
    let given: HashSet<Unknown> = given.iter().copied().collect();
    // Which unknown stands in which equation: for direct currents, or with all charges.
    let groups = |charges: bool| {
        let mut entries: Vec<(u32, u32)> = Vec::new();
        entries.extend(eq.sys.stamps.iter().filter(|s| charges || s.g != 0.0).map(|s| (s.row, s.col)));
        for b in eq.sys.batches.iter().filter(|b| charges || b.paths().rule != Rule::Charge) {
            let t = b.topology();
            // A switch follows its control, and a hard one has no slope that would say so.
            let contact = b.paths().rule == Rule::Contact;
            for local in t.index.chunks_exact(t.n_local) {
                entries.extend(t.jacobian.iter().map(|&(r, c)| (local[r as usize], local[c as usize])));
                if contact {
                    let rows = t.jacobian.iter().map(|&(r, _)| local[r as usize]);
                    entries.extend(rows.flat_map(|r| local.iter().map(move |&c| (r, c))));
                }
            }
        }
        entries.retain(|&(r, c)| r != 0 && c != 0 && !given.contains(&r));
        let by_itself: HashSet<Unknown> = entries.iter().filter(|(r, c)| r == c).map(|e| e.0).collect();
        // In time, an integral follows from its own equation. If another one has to decide about it
        // at rest, a charge pump closes the loop: its current is to be 0, and nothing decides about
        // the node that it feeds if the integral is held.
        entries.extend(integrals.iter().map(|&u| (u, u)));
        entries.iter_mut().for_each(|(r, c)| (*r, *c) = (*r - 1, *c - 1));
        let groups = Pattern::from_entries(eq.len() - 1, &entries).0.groups()?;
        let of_integrals = groups.into_iter().filter_map(|g| {
            let alone = g.len() == 1;
            let by_another = |r: u32, u: Unknown| !charges && (r + 1 != u || by_itself.contains(&u));
            let counts = |r: u32, u: Unknown| integrals.contains(&u) && !given.contains(&u) && (!alone || by_another(r, u));
            let mut g: Vec<Unknown> = g.into_iter().filter(|&(r, c)| counts(r, c + 1)).map(|(_, c)| c + 1).collect();
            g.sort_unstable();
            (!g.is_empty()).then_some(g)
        });
        Some(of_integrals.collect())
    };
    // Where direct currents leave the level of a node open, charges decide about it.
    groups(false).or_else(|| groups(true)).unwrap_or_default()
}

/// The integrals that would be part of a loop if they had no start of their own, in the order of
/// the netlist. Those in `loops` have none.
pub(crate) fn given_in_loops(eq: &Equations, circuit: &Circuit, loops: &[Vec<Unknown>]) -> Vec<Unknown> {
    if circuit.integrals.is_empty() {
        return Vec::new();
    }
    let all = self::loops(eq, circuit, &[]).concat();
    circuit.integrals.iter().copied().filter(|u| all.contains(u) && !loops.iter().flatten().any(|l| l == u)).collect()
}

/// What stays held when the integrals of `group` are let go.
fn without(hold: &[(Unknown, f64)], group: &[Unknown]) -> Vec<(Unknown, f64)> {
    hold.iter().copied().filter(|h| !group.contains(&h.0)).collect()
}

impl Dc {
    /// With the integrals at their start nothing decides about some node. A charge pump does that:
    /// it feeds a node that only capacitors reach, so it has to give no current, and that says
    /// where the integral behind it is. So let go of the integrals of one loop at once, or else of
    /// all loops, or of all but one: beside several pumps there may be a loop that never rests.
    /// They are where the equations put them then, as the charge of every capacitor is.
    /// Returns whether there is such a solution `x`, and `hold` keeps the others.
    pub fn let_go_at_once(
        &mut self,
        core: &mut Core,
        drive: &[f64],
        guess: &[(Unknown, f64)],
        loops: &[Vec<Unknown>],
        hold: &mut Vec<(Unknown, f64)>,
        x: &mut Vec<f64>,
    ) -> Result<bool, Error> {
        let (all, n) = (loops.concat(), loops.len());
        let but_one = (0..if n > 2 { n.min(ALONE) } else { 0 }).map(|k| [&loops[..k], &loops[k + 1..]].concat().concat());
        for group in loops.iter().cloned().chain((n > 1).then_some(all)).chain(but_one) {
            let others = without(hold, &group);
            // One that takes a node of `.ic` far away is refused by the name of that node.
            if self.solve_anew(core, drive, guess, &others, x)?.is_err() || self.left_open(core, drive, &others, Some(x)).is_some() {
                continue;
            }
            let there = not_kept(&others, x).is_some() || self.stands_by_itself(core, &others, None, x);
            let real = Problem { drive, scale: 1.0, shunt: 0.0, anchor: None, hold: &others, draw: &[] };
            if there && self.is_found(core, real, &group, &vec![0.0; group.len()], x) {
                *hold = others;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The names of nodes about which nothing decides with these nodes held, if there are any: at the
    /// solution `x` found last, or in the first step to one. Rounding hides most of them. A node
    /// that hangs on a resistor of 90047 ohms alone has 1e-21 S to ground then, and comes out at
    /// some gigavolts or at 0 V. So each equation gets as much current as rounding leaves in its
    /// conductances for each volt.
    pub fn left_open(&mut self, core: &mut Core, drive: &[f64], hold: &[(Unknown, f64)], x: Option<&[f64]>) -> Option<Vec<String>> {
        if x.is_none() {
            let real = Problem { drive, scale: 1.0, shunt: 0.0, anchor: None, hold, draw: &[] };
            match self.newton(core, real, &mut vec![0.0; drive.len()], false, 1) {
                Err(Error::Singular { unknowns }) => return Some(unknowns),
                Ok(()) | Err(Error::NoConvergence { .. }) => {}
                Err(_) => return None,
            }
        }
        let pattern = self.laws.as_ref().map_or(&core.eq.pattern, |l| &l.pattern);
        let mut moved = vec![0.0; drive.len()];
        pattern.row_idx().iter().zip(&self.solver.a).for_each(|(&r, a)| moved[r as usize + 1] += f64::EPSILON * a.abs());
        self.solver.solve_unchecked(&mut moved[1..]);
        let is_voltage = |u: &usize| core.eq.sys.kind(*u as Unknown) == UnknownKind::Voltage;
        let worst = (1..moved.len()).filter(is_voltage).max_by(|&a, &b| moved[a].abs().total_cmp(&moved[b].abs()))?;
        (moved[worst].abs() > DETERMINED).then(|| vec![describe(&core.eq.sys, worst as Unknown)])
    }

    /// See [`Dc::hold_softly`].
    pub fn hold_exactly(&mut self) {
        self.start = Start::Alone;
    }

    /// A start of its own behind a charge pump may be the very one at which the pump gives no
    /// current: both phases at 0, say. Nothing decides about the pumped node there, but a moment
    /// later the pump would notice where the integral goes. So the slopes are those of a step in
    /// time that is so short that every integral is still at its start: the voltage of the node is
    /// then the one with which the phase stays where the pump wants it. If that is not the start,
    /// there is no such solution. With the node there, everything is brought back to time 0: a
    /// comparison would see how far the phase has gone. Returns whether there is a solution `x`,
    /// and `hold` keeps what is held.
    pub fn hold_softly(
        &mut self,
        core: &mut Core,
        drive: &[f64],
        guess: &[(Unknown, f64)],
        loops: &[Vec<Unknown>],
        hold: &mut Vec<(Unknown, f64)>,
        x: &mut Vec<f64>,
    ) -> Result<bool, Error> {
        let all = loops.concat();
        let held = [hold.clone(), without(hold, &all)].into_iter().take(if all.is_empty() { 1 } else { 2 });
        for (others, step) in held.flat_map(|h| INSTANTS.map(|step| (h.clone(), step))) {
            self.start = Start::Leaving(1.0 / step);
            // The oscillator may be at its limit, and then the phase does not notice the node.
            if self.solve_anew(core, drive, guess, &others, x)?.is_err() || self.left_open(core, drive, &others, Some(x)).is_some() {
                continue;
            }
            self.start = Start::Staying(1.0 / step);
            let real = Problem { drive, scale: 1.0, shunt: 0.0, anchor: None, hold: &others, draw: &[] };
            if self.newton(core, real, x, false, core.opt.itl1).is_ok() && self.stands_by_itself(core, &others, None, x) {
                *hold = others;
                return Ok(true);
            }
        }
        self.start = Start::Alone;
        Ok(false)
    }

    /// There is no solution with the integrals held, and letting go of those in `loops` does not
    /// help. Which of `given`, the ones in loops that have a start of their own, is to blame, and
    /// about which nodes does nothing decide then? It is the first without which there is a
    /// solution. If there are several pumps, one alone does not help: then it is the first that
    /// cannot be held while all others are let go.
    pub fn undecided_by(
        &mut self,
        core: &mut Core,
        drive: &[f64],
        guess: &[(Unknown, f64)],
        given: &[Unknown],
        loops: &[Vec<Unknown>],
        hold: &[(Unknown, f64)],
    ) -> Result<Option<(Unknown, Vec<String>)>, Error> {
        let mut x = vec![0.0; drive.len()];
        // Whether there is a solution with these held, and about which nodes nothing decides.
        let mut solve = |held: &[(Unknown, f64)]| -> Result<(bool, Option<Vec<String>>), Error> {
            let found = self.solve_anew(core, drive, guess, held, &mut x)?.is_ok();
            let open = self.left_open(core, drive, held, found.then_some(&x[..]));
            Ok((found && open.is_none(), open))
        };
        // The loops without a start may stay where they are, or have pumps of their own.
        let held = [hold.to_vec(), without(hold, &loops.concat())];
        for &u in given.iter().take(ALONE) {
            for held in &held {
                if solve(&without(held, &[u]))?.0 {
                    if let Some(unknowns) = solve(held)?.1 {
                        return Ok(Some((u, unknowns)));
                    }
                }
            }
        }
        for held in held.iter().filter(|_| given.len() > 1) {
            if !solve(&without(held, given))?.0 {
                continue;
            }
            for &u in given.iter().take(ALONE) {
                let others: Vec<Unknown> = given.iter().copied().filter(|&o| o != u).collect();
                if let Some(unknowns) = solve(&without(held, &others))?.1 {
                    return Ok(Some((u, unknowns)));
                }
            }
        }
        Ok(None)
    }

    /// Solve with these nodes held, from nothing. The outer error is that of a request to stop.
    fn solve_anew(
        &mut self,
        core: &mut Core,
        drive: &[f64],
        guess: &[(Unknown, f64)],
        hold: &[(Unknown, f64)],
        x: &mut Vec<f64>,
    ) -> Result<Result<(), Error>, Error> {
        x.fill(0.0);
        let found = self.solve(core, drive, guess, hold, x, false);
        core.cancel.check()?;
        Ok(found)
    }

    /// `x` is a solution with these nodes held, among them the integrals. Let go of those in
    /// `loops` that come to rest. `hold` keeps the others.
    pub fn let_rest(
        &mut self,
        core: &mut Core,
        drive: &[f64],
        loops: &[Vec<Unknown>],
        hold: &mut Vec<(Unknown, f64)>,
        x: &mut Vec<f64>,
    ) -> Result<(), Error> {
        for group in loops {
            let group: Vec<Unknown> = group.iter().copied().filter(|u| hold.iter().any(|h| h.0 == *u)).collect();
            if group.is_empty() || self.let_go(core, drive, &group, hold, x)? || group.len() == 1 {
                continue;
            }
            // One that never rests must not keep the others from it.
            let mut restless = 0;
            for u in group {
                restless += usize::from(!self.let_go(core, drive, &[u], hold, x)?);
                if restless == ALONE {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Let go of these integrals together, if they come to rest. Returns whether they do.
    fn let_go(
        &mut self,
        core: &mut Core,
        drive: &[f64],
        group: &[Unknown],
        hold: &mut Vec<(Unknown, f64)>,
        x: &mut Vec<f64>,
    ) -> Result<bool, Error> {
        let others = without(hold, group);
        let speeds: Vec<f64> = group.iter().map(|&u| self.values.current[u as usize].abs()).collect();
        let (mut at, held) = (x.clone(), self.held.clone());
        // What belongs to the solution with all of them held waits.
        let new = (core.eq.values(), new_solver(&core.eq, &self.laws));
        let before = (replace(&mut self.values, new.0), replace(&mut self.solver, new.1), self.bearers.clone());
        self.values.memory.copy_from_slice(&before.0.memory);
        if self.laws.is_some() {
            self.held.clone_from(&others);
        }
        let found = self.follow(core, drive, group, &speeds, &others, &mut at);
        core.cancel.check()?;
        // A node that `.ic` holds has the say: a loop does not rest if it has to pull it away.
        let found = found && not_kept(&others, &at).is_none() && self.stands_by_itself(core, &others, Some(x), &at);
        if found && (!self.negative.is_empty() || core.eq.negative(&at).is_empty()) {
            *x = at;
            *hold = others;
            return Ok(true);
        }
        (self.values, self.solver, self.bearers) = before;
        self.held = held;
        Ok(false)
    }

    /// Whether the solution `x`, found last, is one of the circuit, and not of the conductances that
    /// hold the nodes of `.ic` in it. A loop that rests at 5.003 V drives a node that is held at 5 V
    /// with all it has: the node moves by 3 mV only, but the integral by 30 MV. `before` is the
    /// solution from which the loop was let go, if there is one.
    fn stands_by_itself(&mut self, core: &Core, hold: &[(Unknown, f64)], before: Option<&[f64]>, x: &[f64]) -> bool {
        let nodes: Vec<_> = hold.iter().filter(|h| self.integrals.binary_search(&h.0).is_err()).collect();
        if nodes.is_empty() {
            return true;
        }
        // Twice the conductances would have the voltages about so far away.
        let (mut moved, mut followed) = (vec![0.0; x.len()], vec![0.0; x.len()]);
        nodes.iter().for_each(|&&(u, v)| moved[u as usize] = HOLD * (x[u as usize] - v));
        self.solver.solve_unchecked(&mut moved[1..]);
        let is_voltage = |u: &usize| core.eq.sys.kind(*u as Unknown) == UnknownKind::Voltage;
        if !(1..x.len()).filter(is_voltage).all(|u| moved[u].abs() <= DETERMINED * x[u].abs().max(1.0)) {
            return false;
        }
        let Some(before) = before else { return true };
        // Behind a transistor that is little, whatever the current. But a node that a loop has taken
        // over no longer follows `.ic`. Each is asked to go somewhere else: a loop may hold two of
        // them together.
        let ask = |k: usize| 1.0 + k as f64 / nodes.len() as f64;
        nodes.iter().enumerate().for_each(|(k, h)| followed[h.0 as usize] = HOLD * ask(k));
        self.solver.solve_unchecked(&mut followed[1..]);
        let same = |a: f64, b: f64| (a - b).abs() <= ROUNDED * a.abs().max(1.0);
        nodes.iter().enumerate().all(|(k, &&(u, v))| {
            let u = u as usize;
            // One where the loop rests at just that voltage may stay, and so may the node of a source.
            (followed[u] - ask(k)).abs() <= FOLLOWS || same(x[u], v) || same(x[u], before[u])
        })
    }

    /// Follow these integrals from `x` until they rest, by steps of the backward Euler method in
    /// which nothing else takes time. `speeds` has the currents into them at `x`.
    fn follow(
        &mut self,
        core: &mut Core,
        drive: &[f64],
        group: &[Unknown],
        speeds: &[f64],
        hold: &[(Unknown, f64)],
        x: &mut Vec<f64>,
    ) -> bool {
        let real = Problem { drive, scale: 1.0, shunt: 0.0, anchor: None, hold, draw: &[] };
        let farads: Vec<f64> = group.iter().map(|&u| core.eq.farads(u)).collect();
        let first = |(c, i): (&f64, &f64)| c * FIRST / i;
        // With nothing to integrate they are at rest where they are.
        let mut step = farads.iter().zip(speeds).filter(|p| *p.1 > 0.0).map(first).fold(f64::INFINITY, f64::min);
        let mut failures = 0;
        let mut good = x.clone();
        for _ in 0..STEPS {
            let draw: Vec<_> = group.iter().zip(&farads).map(|(&u, c)| (u, good[u as usize], c / step)).collect();
            // The largest distance from the last good point, in tolerances.
            let away = |x: &[f64], good: &[f64], core: &Core| {
                let one = |&u: &Unknown| {
                    let (now, then) = (x[u as usize], good[u as usize]);
                    (now - then).abs() / tolerance(&core.eq, &core.opt, u as usize, now.abs().max(then.abs()))
                };
                group.iter().map(one).fold(0.0, f64::max)
            };
            let still = step == f64::INFINITY || match self.newton(core, Problem { draw: &draw, ..real }, x, false, core.opt.itl2) {
                Ok(()) if group.iter().all(|&u| x[u as usize].abs() < LARGEST) => {
                    let still = away(x, &good, core) <= 1.0;
                    good.copy_from_slice(x);
                    step *= LONGER;
                    still
                }
                Ok(()) | Err(Error::Cancelled) => return false,
                Err(_) => {
                    failures += 1;
                    if failures > FAILURES {
                        return false;
                    }
                    x.copy_from_slice(&good);
                    step /= SHORTER;
                    continue;
                }
            };
            if still {
                if self.newton(core, real, x, false, core.opt.itl1).is_ok() && away(x, &good, core) <= NEAR {
                    return self.is_found(core, real, group, speeds, x);
                }
                if step == f64::INFINITY {
                    return false;
                }
                x.copy_from_slice(&good);
            }
        }
        false
    }

    /// Whether the rest `x` is one of the circuit.
    ///
    /// Rounding may hide what is still integrated: `1 - tanh(v)` is 0 from 19 V on, and a loop
    /// through it goes on for ever. And where a transistor has long been off, `gmin` alone may close
    /// the loop, some gigavolts away: then twice the `gmin` has its rest somewhere else.
    fn is_found(&mut self, core: &mut Core, real: Problem<'_>, group: &[Unknown], speeds: &[f64], x: &mut [f64]) -> bool {
        let mut moved = vec![0.0; x.len()];
        group.iter().zip(speeds).for_each(|(&u, i)| moved[u as usize] = f64::EPSILON * i);
        self.solver.solve_unchecked(&mut moved[1..]);
        let sizes: Vec<f64> = x.iter().map(|v| v.abs().max(1.0)).collect();
        let near = |by: f64, u: Unknown| by.abs() <= DETERMINED * sizes[u as usize];
        if !group.iter().all(|&u| near(moved[u as usize], u)) {
            return false;
        }
        let gmin = core.opt.gmin;
        let mut other = x.to_vec();
        core.opt.gmin = 2.0 * gmin;
        let found = self.newton(core, real, &mut other, false, core.opt.itl1);
        core.opt.gmin = gmin;
        // What the solver and the devices remember is to be that of `x`.
        found.is_ok()
            && group.iter().all(|&u| near(other[u as usize] - x[u as usize], u))
            && self.newton(core, real, x, false, core.opt.itl1).is_ok()
    }
}
