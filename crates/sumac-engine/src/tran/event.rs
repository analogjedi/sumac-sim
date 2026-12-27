/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The moment at which a device has to change its state.
//!
//! Nobody can follow a jump, so it is taken apart. A step is solved as if every device
//! stayed in its state, which is a smooth problem, until it ends an instant after the first
//! moment at which one has to change. All that have to change by then do so in one very
//! short step from there, and the waveforms start afresh. If that makes another device
//! change, another such step follows.
//!
//! The end of the step is an instant late and not at the moment itself, where rounding
//! would decide whether the device has to change. So close to it the point has to be solved
//! until only rounding is left of the correction as well: see [`Stepper::aimed`].
//!
//! A regulator without hysteresis would never get past its threshold like that: on either
//! side of it the device goes back to the state it has just left. Such a return may be late
//! by what the tolerance allows, and that is what makes the number of steps finite. Neither
//! may the waveforms have moved by more meanwhile, nor would they have if the change had been
//! in time. The latter does not count where the change takes away its own cause, as there: it
//! comes and goes, late each time, and one makes up for what the other has let go.

use super::jump::minus;
use super::{greater, largest, Course, Stepper};
use crate::equations::{Equations, Hold, Mode, Way};
use crate::follow::{Follow, Span};
use crate::Core;
use sumac_circuit::Options;
use sumac_device::{Limiting, Unknown, Unnoticed};

/// A change of state that moves nothing by more than this many tolerances is no event:
/// wherever in a step it falls, the step is no worse than it may be. With 0.1, 0.2 and 0.5 not
/// one row of tests/families is different, but a source that rounds its input to levels of a
/// quarter of a tolerance takes hundreds of times the work for nothing.
const NOTICED: f64 = 1.0;
/// A step has ended where it was asked to if it is late by this part of an instant, or
/// no longer than so many instants: room for the rounding of times.
pub(super) const EXACT: f64 = 1.0 / 256.0;
pub(super) const NOTHING_SHORTER: f64 = 1.0 + 1e-9;
/// Steps tried in search of one moment. One or two do for smooth waveforms. After so many a
/// step that ends before the moment is taken as it is, and the next one goes on looking.
const SEARCHES: u32 = 30;
/// A device that asks for the state it has just left, before anything that stores charge or
/// flux has moved by more than `RETURN` tolerances, is on its way back. Such a change may be
/// late by the time in which nothing moves by more than `LATE` tolerances, nor would after
/// the change, and the search aims at the part `AIM` of that. So may one that is still being
/// looked for after `TRIES` attempts. Half and twice as much of the first two changes no row
/// of tests/families.
const RETURN: f64 = 4.0;
const TRIES: u32 = 6;
const LATE: f64 = 1.0;
const AIM: f64 = 0.1;
/// A late change has been found all the same if nothing moves by more than this many
/// tolerances until it is taken.
pub(super) const FOUND: f64 = 0.1;

/// Search for the moment at which a device has to change its state.
#[derive(Default)]
pub(super) struct Search {
    /// Where the next attempt shall end, and where one ended too late.
    pub(super) aim: Option<f64>,
    beyond: Option<f64>,
    tries: u32,
    /// All attempts since the last committed point in which a device had to change, and
    /// whether one of them was found to be on its way back.
    looks: u32,
    back: bool,
    /// What the change leaves undone while it is late: see [`Stepper::lets_go`].
    lets_go: f64,
    /// The change is late by so many tolerances although no device is on its way back: each
    /// attempt has moved the moment that it is looked for at. Nothing below [`FOUND`].
    pub(super) not_located: Option<f64>,
}

impl Search {
    /// Forget where the moment was, as a shorter step comes that may not get there.
    pub(super) fn begin_again(&mut self) {
        (self.aim, self.beyond, self.tries) = (None, None, 0);
    }
}

/// What the devices remembered before their last change of state, and where the circuit was.
#[derive(Default)]
pub(super) struct Before {
    memory: Vec<f64>,
    x: Vec<f64>,
}

/// What an attempt says about devices that jump.
pub(super) enum Change {
    None,
    /// One has to change its state at the end of the step.
    Here,
    /// One changed its state on the way. Try again, with all of them held, or ending
    /// closer to the change.
    Again,
}

impl Stepper {
    /// Look for devices that would have to leave the state they are in within the step
    /// just solved.
    pub(super) fn change(&mut self, core: &mut Core, course: Course, jump: bool, search: &mut Search) -> Change {
        if self.values.new_memory == self.values.memory && search.beyond.is_none() {
            return Change::None;
        }
        let t1 = course.end;
        let from = self.from();
        let at = |u: Unknown, t: f64| self.within(u as usize, course, t);
        let first = core.eq.first_jump(&at, from, t1, &self.values.memory, self.unnoticed(&core.eq, &core.opt));
        if jump {
            return if first.is_some() { Change::Here } else { Change::None };
        }
        search.looks += 1;
        search.back |= first.is_some_and(|t| self.returns(&core.eq, &core.opt, |u| at(u, t)));
        let late = search.back || search.looks > TRIES;
        if let (true, Some(t)) = (late, first) {
            search.lets_go = self.lets_go(core, t, t1);
        }
        let (eq, opt) = (&core.eq, &core.opt);
        let at = |u: Unknown, t: f64| self.within(u as usize, course, t);
        let certain = self.hold == Hold::All || !eq.may_jump();
        let instant = self.instant(t1);
        // Unknowns move by this many tolerances between two times.
        let moved = |from: f64, to: f64| {
            largest(self.x1.len(), |u| {
                let (a, b) = (at(u as Unknown, from), at(u as Unknown, to));
                self.tolerances(eq, opt, u, b, b - a)
            })
        };
        // How far beyond the moment to aim. On the way back the ripple may be as large as
        // the tolerance lets it.
        let margin = |factor: f64| {
            if !late {
                return instant;
            }
            let aim = if self.history.len() < 3 { 0.5 * LATE } else { AIM };
            let rate = greater(moved(from, t1) / (t1 - from), search.lets_go);
            (factor * aim / rate).min(0.05 * (t1 - from)).max(2.0 * instant)
        };
        match (first, search.beyond) {
            (None, None) => Change::None,
            (Some(_), _) if !certain => {
                self.hold = Hold::All;
                Change::Again
            }
            (Some(t), _) => {
                let late_by = if late { greater(moved(t, t1), search.lets_go * (t1 - t)) } else { 0.0 };
                // No step ends within the last instant before a corner. If the moment is less than
                // two before it, an attempt to end closer to the moment has ended there again.
                let nearest = search.beyond == Some(t1) && t1 - t <= (2.0 + EXACT) * instant;
                let here = if late {
                    t1 - t <= instant || late_by <= LATE
                } else {
                    t1 - t <= (1.0 + EXACT) * instant || t1 - from <= NOTHING_SHORTER * instant
                };
                if here || nearest {
                    let found = search.back || nearest || t1 - t <= instant || late_by <= FOUND;
                    search.not_located = (!found).then_some(late_by);
                    return Change::Here;
                }
                search.tries += 1;
                search.beyond = Some(t1);
                let aim = t + margin(1.0);
                search.aim = Some(if late { aim.min(0.5 * (t + t1)) } else { aim });
                Change::Again
            }
            (None, Some(beyond)) if t1 >= beyond || search.tries >= SEARCHES => Change::None,
            (None, Some(beyond)) => {
                // Not quite there. Follow the curve beyond the end of the step.
                search.tries += 1;
                let middle = 0.5 * (t1 + beyond);
                let next = eq.first_jump(&at, t1, beyond, &self.values.memory, None);
                let far = margin(sumac_num::real::powi(4.0, search.tries as i32));
                search.aim = Some(next.map_or(middle, |t| (t + far).min(middle)).max(t1 + instant));
                Change::Again
            }
        }
    }

    /// How fast the nodes that store charge and the currents of coils would part from the way
    /// they go now if the devices changed their states at `x1`, the point at `t1`: the largest
    /// number of tolerances in a second. Nodes inside devices are left out. Nothing if the
    /// devices would long have changed back by now, had they changed at their moment `t`.
    fn lets_go(&mut self, core: &mut Core, t: f64, t1: f64) -> f64 {
        let instant = self.instant(t1);
        if t1 - t <= instant {
            return 0.0;
        }
        let Core { eq, opt, pool, stats, .. } = core;
        let mut follow = self.follow.take().unwrap_or_else(|| Box::new(Follow::new(eq)));
        follow.values.memory.copy_from_slice(&self.values.new_memory);
        let mode =
            Mode { time: t1, charges: true, way: Way::On, derivatives: true, sums: true, limiting: Limiting::Off, hold: Hold::All, gmin: opt.gmin };
        eq.eval(&self.x1, &self.drive, mode, &mut follow.values, pool);
        stats.evaluations += 1;
        let push = minus(&self.values.current, &follow.values.current);
        // Where the circuit would be, and what the devices would ask for there.
        let mut there = push.clone();
        follow.respond(eq, &mut there, Span::all(t1 - t), stats);
        there.iter_mut().zip(&self.x1).for_each(|(there, x)| *there += x);
        eq.eval(&there, &self.drive, Mode { derivatives: false, sums: false, ..mode }, &mut follow.values, pool);
        stats.checks += 1;
        let states = self.values.memory.iter().zip(&self.values.new_memory).zip(&follow.values.new_memory);
        let comes_and_goes = states.filter(|((now, next), _)| now != next).all(|((now, _), asked)| now == asked);
        let mut rate = 0.0;
        if !comes_and_goes {
            let moment = Span::none(t1 - t);
            let mut far = push;
            follow.respond(eq, &mut far, moment, stats);
            let c = &follow.values.slopes.c;
            let storing = follow.storing.iter().filter(|(u, k)| c[*k as usize] != 0.0 && !eq.inside(*u));
            let far = |u: Unknown| self.in_tolerances(eq, opt, u as usize, far[u as usize]);
            rate = storing.fold(0.0, |most, (u, _)| greater(most, far(*u))) / moment.circuit;
        }
        self.follow = Some(follow);
        rate
    }

    /// As long as a device may as well follow a curve as jump, what it does unnoticed is no
    /// jump.
    pub(super) fn unnoticed(&self, eq: &Equations, opt: &Options) -> Option<Unnoticed<'_>> {
        let certain = self.hold == Hold::All || !eq.may_jump();
        (!certain).then_some(Unnoticed {
            part: NOTICED * opt.reltol,
            largest: &self.size,
            voltage: opt.vntol,
            current: opt.abstol,
            charge: opt.chgtol,
        })
    }

    /// Whether the devices ask for the state they have just left, at a point `x` where
    /// nothing that stores charge or flux has moved far since. What does not store jumps
    /// with the state itself.
    fn returns(&self, eq: &Equations, opt: &Options, x: impl Fn(Unknown) -> f64) -> bool {
        self.before.as_ref().is_some_and(|before| {
            self.values.new_memory == before.memory
                && largest(self.x1.len(), |u| {
                    if !eq.stores(u, &self.values, self.q0[u]) {
                        return 0.0;
                    }
                    let x = x(u as Unknown);
                    self.tolerances(eq, opt, u, x, x - before.x[u])
                }) <= RETURN
        })
    }

    /// `d` in units of the tolerance of unknown `u`, which is at `x` now.
    #[inline(always)]
    fn tolerances(&self, eq: &Equations, opt: &Options, u: usize, x: f64, d: f64) -> f64 {
        d.abs() / (opt.reltol * greater(self.size[u], x.abs()) + eq.least[u])
    }

    /// Remember what the devices leave at the point in `x1`, if one of them changes its
    /// state there.
    pub(super) fn remember_change(&mut self) {
        if self.values.memory != self.values.new_memory {
            let before = self.before.get_or_insert_default();
            before.memory.clone_from(&self.values.memory);
            before.x.clone_from(&self.x1);
        }
    }
}
