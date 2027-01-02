/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Steps in which something changes in no time.
//!
//! What does not store charge or flux may jump, and what does stays what it was. A step
//! that crosses a jump has a length all the same, and in it currents go on flowing. How
//! long it is at first depends on the longest step that the user allows, which must not
//! decide where the circuit ends: a latch that is to be set by a pulse of no duration would
//! see one as long as the engine cares to make it, and a coil that is handed from one
//! switch to another would lose its current on the way. So a jump is crossed again and faster
//! if the voltage of a node that holds charge has moved in the meantime, or the current of a
//! coil in a state that does not last.
//!
//! Faster is not always better. A transistor needs some time to catch a node inside it, and
//! where time is resolved to so many digits only, a few instants are too few for a rate.
//! So the last crossing that had an end is taken where a faster one has none, and one from
//! which nothing leads on is taken back and made to last longer.
//!
//! Time goes on in a crossing as well, and with it the waves of sources. What they make
//! happen meanwhile has a moment of its own, so the crossing ends there.

use super::event::{EXACT, FOUND, NOTHING_SHORTER};
use super::newton::Of;
use super::rows::HeldRows;
use super::{greater, largest, Attempt, Setting, Stepper, CASCADE, STARTING};
use crate::equations::{Hold, Mode, Values, Way};
use crate::follow::{End, Follow, Held, Span, Units, JUMP};
use crate::solver::{describe, finite, Reference};
use crate::{Core, Error};
use sumac_device::{Limiting, Unknown};

/// Length of the step that crosses a jump, as a part of [`Stepper::long`]. No waveform moves
/// in it, and the currents of capacitors are right far beyond rounding. The junctions of a
/// transistor need some time to catch a node inside it: with 1e-18 s the charge of a SKY130
/// transistor's body has no solution, with 1e-15 s it has.
const ACROSS: f64 = 1e-6;
/// While a jump is crossed, conduction may move no node that holds charge and no current of
/// a coil by more than so many tolerances. With 1 no row of tests/families changes, with 4 one
/// of the family `pump` turns wrong.
const HELD: f64 = 2.0;
/// If one has moved further, the jump is crossed again in this part of the time. Half and twice
/// as much change nothing but rows of `pump` that a little of anything turns right or wrong.
const FASTER: f64 = 0.125;
/// But never in fewer instants than this: a rate over them would be rounding. With 4 two rows of
/// the family `floor` turn wrong, with 16 only one of `pump`, and another one right.
const INSTANTS: f64 = 8.0;
/// A node has jumped if it has moved by more than this many tolerances in no time. What is
/// less is within the error of any step. The jumps of tests/families that this counts are
/// the same to 2 % with half and with twice as much.
const COUNTED: f64 = 1.0;
/// Where nothing leads on from the end of a crossing, or where it has none, it is made
/// longer step by step, up to this many times what it was at first. Without that 7 of 100
/// random oscillators of SKY130 transistors behind an ideal comparator stop, with 8 one
/// does, with 64 none. The families do not need it.
const LONGEST: f64 = 64.0;

/// Sources count as moving along straight lines until they leave them by this part of their
/// size. The slope of a sine wave at time 0 is then right to 0.15 % of its largest.
const LINE: f64 = 1e-6;

/// The charges of the first point are right when they are off by this part of the tolerance.
/// They were given, and nothing excuses an error yet: a latch that begins a little to one
/// side of its threshold has to go to that side.
const CLOSE_BY: f64 = 1e-4;
/// They are found in rounds. Each leaves the part of the error that flows during a crossing.
/// If that is more than this, the crossing is too long for some charge. In tests/families it
/// is 0.04 at most where a start holds its charges, and 0.5 at least where one does not.
const FLOWS: f64 = 0.1;
const ROUNDS: usize = 5;
/// What conduction moves during a crossing becomes less as that becomes shorter, to an eighth
/// from one trial to the next. What the sources force is the same in all. A charge is forced
/// if no trial differs from the longest by more than this part, half way between the two.
const SAME: f64 = 0.5;
/// What the rounds leave has two parts. What flows becomes less as the crossing becomes shorter, and
/// rounding becomes more, as voltages in it rise. Once a shorter one leaves more than this part of what the
/// one before has left, flow is no longer what matters, and still shorter ones only add rounding.
const NEARER: f64 = 0.5;

/// How long the crossing of one jump is to take.
pub(super) struct Quickness {
    /// The time to try next.
    pub(super) next: f64,
    /// The time to begin with if nothing speaks for a shorter one.
    usual: f64,
    /// The first and the last that had an end, though some charge had moved too far.
    first: Option<f64>,
    last: Option<f64>,
    /// Some charge has moved too far in one of them.
    moved: bool,
    /// By how many tolerances the current of a coil has moved in the last one.
    coil: f64,
    /// Take it as it comes. There is no better one.
    as_it_is: bool,
    /// It begins before what it crosses: a source that contains the time is about to do
    /// something.
    pub(super) ahead: bool,
}

/// A crossing that has succeeded.
#[derive(Clone, Copy)]
pub(super) struct Crossing {
    /// How long it takes, and the first one that had an end.
    length: f64,
    first: f64,
    /// Some charge has moved too far, in this one or in a longer one.
    moved: bool,
    /// The node that jumps, if any does.
    pub(super) jumped: Option<Unknown>,
    /// A node whose charge was not held or a coil whose current was not, and by how many
    /// tolerances it has moved.
    pub(super) let_go: Option<(Unknown, f64)>,
    /// Time has made a device change its state meanwhile, and that comes late by so many
    /// tolerances: the crossing should have ended there, but a shorter one has no end.
    pub(super) late: Option<f64>,
}

/// What devices do while a jump is crossed.
struct Meanwhile {
    /// The jump makes one change its state at once.
    at_once: bool,
    /// Time makes one change its state, so the crossing shall last so long.
    until: Option<f64>,
    /// By how many tolerances the circuit moves after that.
    late: f64,
}

/// The committed point and what belongs to it, before a proposal went back to where the crossing
/// that ended there had begun. A proposal that is replaced gives it back.
pub(super) struct TakenBack {
    time: f64,
    x: Vec<f64>,
    points: usize,
    q0: Vec<f64>,
    memory: Vec<f64>,
    jumps: bool,
    slopes_known: bool,
    fast_burst: bool,
    burst_drawn: u32,
    last_step_drawn: bool,
    undrawn_recorded_steps: u64,
    just_switched: bool,
    departure: Option<Departure>,
    gone_back: bool,
    rows: HeldRows,
    source_tracker: crate::source_charges::SourceTrackerSnapshot,
}

/// Where a jump began, and how it was crossed.
#[derive(Clone)]
pub(super) struct Departure {
    time: f64,
    x: Vec<f64>,
    pub(super) q0: Vec<f64>,
    memory: Vec<f64>,
    jumps: bool,
    fast_burst: bool,
    burst_drawn: u32,
    undrawn_recorded_steps: u64,
    just_switched: bool,
    pub(super) hold: Hold,
    /// The last crossing took so long, and none may take longer than this.
    length: f64,
    longest: f64,
    /// It was made short to hold some charge.
    moved: bool,
    /// Where the last one has ended, once it has been taken back.
    pub(super) landing: Vec<f64>,
}

/// Some of the nodes that store charge and of the coils: their places in the matrix.
type Those = fn(&Follow) -> &[(Unknown, u32)];

/// Whether the circuit, and nothing else, has no solution there.
fn no_way(e: &Error) -> bool {
    matches!(e, Error::StepTooSmall { .. } | Error::NoRest { .. } | Error::Restless { .. })
}

/// By how much there is more in `a` than in `b`.
pub(super) fn minus(a: &[f64], b: &[f64]) -> Vec<f64> {
    a.iter().zip(b).map(|(a, b)| a - b).collect()
}

/// A start that need not be a state of the circuit.
struct Given {
    x: Vec<f64>,
    q0: Vec<f64>,
    memory: Vec<f64>,
    /// How long the first step is to be.
    h: f64,
    /// How long each trial has taken so far, and by how much it has changed the charges.
    trials: Vec<(f64, Vec<f64>)>,
    /// The part of these changes that the sources force, if they force any: see [`Given::force`].
    forced: Option<Vec<f64>>,
}

impl Given {
    /// Find the nodes whose charge changes by as much however fast the start is crossed, and return whether
    /// one of those is among them that conduction alone can discharge, which are `holding` theirs. A
    /// controlled source across capacitors may ask for charge that gets there through a resistor
    /// only. It then does so in no time, and the shorter the crossing, the higher the voltage
    /// that drives it: no crossing holds that charge.
    fn force(&mut self, nodes: usize, holding: &[(Unknown, u32)]) -> bool {
        let by_length = |a: &&(f64, Vec<f64>), b: &&(f64, Vec<f64>)| a.0.total_cmp(&b.0);
        let (Some(longest), Some(shortest)) = (self.trials.iter().max_by(by_length), self.trials.iter().min_by(by_length)) else {
            return false;
        };
        // Conduction would not make enough of a difference between these.
        if shortest.0 >= SAME * longest.0 {
            return false;
        }
        let mut forced = vec![0.0; self.q0.len()];
        for (u, (forced, &change)) in forced.iter_mut().zip(&longest.1).enumerate().take(nodes) {
            if self.trials.iter().all(|t| (t.1[u] - change).abs() <= SAME * change.abs()) {
                *forced = change;
            }
        }
        let any = holding.iter().any(|h| forced[h.0 as usize] != 0.0);
        self.forced = any.then_some(forced);
        any
    }

    /// How the charges `q` differ from those given, but for what the sources force.
    fn change(&self, q: &[f64]) -> Vec<f64> {
        let mut change = minus(q, &self.q0);
        if let Some(forced) = &self.forced {
            change.iter_mut().zip(forced).for_each(|(change, forced)| *change -= forced);
        }
        change
    }
}

/// What came of it.
struct Start {
    /// What has moved in no time, see [`Stepper::begin`].
    moved: Vec<f64>,
    /// Some charge or flux that only conduction can change is not what was given, and whether that
    /// has to be told.
    too_far: bool,
    let_go: Option<(Unknown, f64)>,
    /// By how many tolerances the charges have moved during the crossing, and by how many those of the
    /// first point are still off after the rounds. Infinite if it never came to these.
    off: f64,
    left: f64,
}

impl Start {
    /// Whether this one, from a shorter crossing than the `other` one, is not worth to be taken in its place:
    /// that one is within the tolerance that every jump has, and this one is not much nearer.
    fn no_nearer_than(&self, other: &Start) -> bool {
        self.too_far && other.off <= HELD && other.left <= HELD && self.left > NEARER * other.left
    }
}

impl Stepper {
    /// How long the crossing of a jump is to take at first.
    pub(super) fn quickness(&self, shortest: f64) -> Quickness {
        let usual = self.usual_length(shortest);
        let next = match &self.departure {
            Some(d) if self.gone_back => d.length,
            // It goes on from where the last one has ended, and what has moved too far in more
            // time than that one took would most often do so again.
            Some(d) if d.moved => usual.min(d.length / FASTER),
            _ => usual,
        };
        // One that had to be taken back was too short.
        Quickness { next, usual, first: None, last: None, moved: false, coil: f64::INFINITY, as_it_is: self.gone_back, ahead: false }
    }
    /// No crossing takes longer than this.
    pub(super) fn longest_crossing(&self) -> f64 {
        LONGEST * self.usual_length(self.instant(self.from()))
    }
    fn usual_length(&self, shortest: f64) -> f64 {
        greater(ACROSS * self.long, shortest)
    }

    /// Cross a jump from the last point to `t1`, in a step of the given length. Nothing
    /// comes back if it has to be done again in the time that `quick` holds now, because
    /// some charge has moved too far meanwhile, or because there is no end so soon.
    pub(super) fn jump(
        &mut self,
        core: &mut Core,
        t1: f64,
        length: f64,
        shortest: f64,
        quick: &mut Quickness,
    ) -> Result<Option<(Attempt, Crossing)>, Error> {
        let alpha = 1.0 / length;
        let attempt = match self.cross(core, t1, alpha) {
            Err(Error::NoRest { .. }) if quick.last.is_some() || self.gone_back && self.may_last_longer() => Attempt::Diverged,
            done => done?,
        };
        if !matches!(attempt, Attempt::Done { .. }) {
            if let Some(last) = quick.last.take() {
                (quick.next, quick.as_it_is) = (last, true);
            } else if let Some(longer) = self.last_longer() {
                quick.next = longer;
            } else {
                return Ok(Some((attempt, Crossing { length, first: length, moved: false, jumped: None, let_go: None, late: None })));
            }
            core.stats.diverged += 1;
            return Ok(None);
        }
        // No step ends within the last instant before a corner. One that should have has ended
        // there again, and there is no better one.
        let nearest = quick.last.is_some_and(|last| length >= last);
        quick.as_it_is |= nearest;
        let shorter = length > INSTANTS * shortest;
        let change = minus(&self.values.charge, &self.q0);
        let too_far = self.moved(core, &change, length) > HELD;
        quick.moved |= too_far;
        let (mut coil, mut late) = (None, 0.0);
        let mut next = (too_far && shorter).then_some(FASTER * length);
        if next.is_none() || quick.as_it_is {
            let meanwhile = self.until_next(core, t1, alpha, quick.ahead)?;
            // A state that a device leaves at once has lasted for no time, and its voltages
            // have moved no coil. A current source in series with one takes it along when it
            // jumps, however fast, but a voltage moves it less in less time, and then going
            // faster helps.
            coil = if meanwhile.at_once { self.coil_moved(core, &change, length) } else { None };
            let before = std::mem::replace(&mut quick.coil, coil.map_or(0.0, |c| c.1));
            let helps = shorter && coil.is_some_and(|c| c.1 < 0.5 * before);
            next = meanwhile.until.or(helps.then_some(FASTER * length));
            late = meanwhile.late;
        }
        if let (false, Some(next)) = (quick.as_it_is, next) {
            core.stats.rejected += 1;
            quick.first.get_or_insert(length);
            (quick.last, quick.next) = (Some(length), next);
            return Ok(None);
        }
        let let_go = if too_far { self.let_go(core, &change, length, shorter) } else { None };
        let (first, jumped) = (quick.first.unwrap_or(length).max(quick.usual), self.jumped(core, &change, length));
        let (moved, let_go, late) = (quick.moved, let_go.or(coil), (late > FOUND && !nearest).then_some(late));
        Ok(Some((attempt, Crossing { length, first, moved, jumped, let_go, late })))
    }

    /// The circuit node that has jumped, if any has: the one that has moved farthest, apart from
    /// what conduction has moved while the crossing lasted.
    fn jumped(&mut self, core: &mut Core, change: &[f64], length: f64) -> Option<Unknown> {
        let flowed = self.response(core, change, Span::none(length));
        let (eq, reltol, from, to) = (&core.eq, core.opt.reltol, self.history.newest(), &self.x1);
        let moved = |u: usize| {
            let by = to[u] - from[u];
            // Conduction seems to move the node of a derivative as far as its voltage goes, because
            // the current of an even charge goes on through the crossing. But it is there already.
            let stays = if eq.derivatives { by.abs() } else { f64::INFINITY };
            stays.min((by - flowed[u]).abs()) / (reltol * greater(self.size[u], to[u].abs()) + eq.least[u])
        };
        let most = (1..eq.sys.n_nodes()).max_by(|&a, &b| moved(a).total_cmp(&moved(b)))?;
        (moved(most) > COUNTED).then_some(most as Unknown)
    }

    /// How long the crossing just solved, which ends at `t1`, shall last if time makes some
    /// device change its state meanwhile: until an instant after that. If the jump makes
    /// others change theirs at once, they come first, and it ends before that. A crossing that
    /// begins `ahead` of a change lasts until after it anyway, and is only made shorter if
    /// another one follows.
    fn until_next(&mut self, core: &mut Core, t1: f64, alpha: f64, ahead: bool) -> Result<Meanwhile, Error> {
        let (from, instant) = (self.from(), self.instant(t1));
        let start = from + instant;
        if self.values.new_memory == self.values.memory || t1 - start <= NOTHING_SHORTER * instant {
            return Ok(Meanwhile { at_once: false, until: None, late: 0.0 });
        }
        let mut follow = self.follow.take().expect("made by the crossing");
        let there = &mut follow.values;
        // What jumps does so at once. What time has done after that is taken back by one
        // solve, with the sources as they were at the start and all else as it is now.
        let end = self.x1.clone();
        self.look(core, &end, t1, there);
        self.residual.copy_from_slice(&there.current);
        self.look(core, &end, start, there);
        self.residual.iter_mut().zip(&there.current).for_each(|(change, then)| *change = then - *change);
        let (mut at_once, mut next, mut late) = (false, None, 0.0);
        if self.factor(core, alpha)? && self.back(core, Of::Residual) {
            let back = self.dx.clone();
            let at = |u: Unknown, t: f64| end[u as usize] + back[u as usize] * ((t1 - t) / (t1 - start));
            let all = |t: f64| -> Vec<f64> { (0..end.len()).map(|u| at(u as Unknown, t)).collect() };
            self.look(core, &all(start), start, there);
            let first = there.new_memory.clone();
            next = core.eq.first_jump(&at, start, t1, &first, self.unnoticed(&core.eq, &core.opt));
            next = next.filter(|next| t1 - next > (1.0 + EXACT) * instant);
            if let (true, Some(t)) = (ahead, next) {
                self.look(core, &all(t + instant), t + instant, there);
                next = next.filter(|_| there.new_memory != self.values.new_memory);
            }
            at_once = first != self.values.memory;
            late = next.map_or(0.0, |t| self.largest_of(&core.eq, &core.opt, |u| back[u] * ((t1 - t) / (t1 - start))));
            next = next.map(|t| if at_once { greater(0.5 * (t - from), instant) } else { t + instant - from });
        }
        self.follow = Some(follow);
        Ok(Meanwhile { at_once, until: next, late })
    }

    /// Evaluate the devices at `x` and at time `t`, in the states that the last crossing has
    /// held them in.
    fn look(&mut self, core: &mut Core, x: &[f64], t: f64, there: &mut Values) {
        let Core { eq, opt, drive, pool, stats, .. } = core;
        drive.at(t, &mut self.scratch);
        let mode =
            Mode { time: t, charges: true, way: Way::On, derivatives: false, sums: false, limiting: Limiting::Off, hold: self.hold, gmin: opt.gmin };
        eq.eval(x, &self.scratch, mode, there, pool);
        stats.checks += 1;
    }

    /// How far the nodes have moved that nothing but conduction can move, by how a crossing of
    /// the given length has changed their charges: the largest number of tolerances.
    fn moved(&mut self, core: &mut Core, change: &[f64], length: f64) -> f64 {
        self.by_conduction(core, |f| &f.holding, change, Span::none(length)).iter().fold(0.0, |most, m| greater(most, m.1))
    }

    /// How far a start that has taken about `length` is from what was given, in tolerances. The
    /// currents of coils count as well, but for one that is gone in less time than any crossing
    /// takes: a shorter one would only make its voltage higher.
    fn off(&mut self, core: &mut Core, change: &[f64], length: f64) -> f64 {
        let nodes = self.moved(core, change, length);
        let moved = self.by_conduction(core, |f| &f.coils, change, Span::none(length));
        if moved.iter().all(|m| m.1 <= nodes) {
            return nodes;
        }
        // Of a current with the time constant `t` this leaves the part `t / (t + length)`.
        let left = self.by_conduction(core, |f| &f.coils, change, Span::settled(length));
        let shortest = INSTANTS * self.instant(0.0);
        let lasts = |moved: f64, left: f64| (moved / left - 1.0) * shortest < length;
        moved.iter().zip(&left).filter(|(m, left)| lasts(m.1, left.1)).fold(nodes, |most, (m, _)| greater(most, m.1))
    }

    /// The nodes and coils that such a start has moved a little, and by conduction alone. A coil in
    /// series with another one, or with a source of current, may have to change its flux in no
    /// time. Then its current does not account for that change.
    fn all_but_kept(&mut self, core: &mut Core, change: &[f64], length: f64) -> Vec<usize> {
        let index = |of: &[(Unknown, u32)]| -> Vec<usize> { of.iter().map(|s| s.0 as usize).collect() };
        if self.moved(core, change, length) > HELD {
            return Vec::new();
        }
        let mut those = index(&self.follow.as_ref().expect("made by the crossing").holding);
        if self.off(core, change, length) <= HELD {
            let currents = self.response(core, change, Span::settled(length));
            let follow = self.follow.as_mut().expect("made by the crossing");
            let mut there = vec![0.0; currents.len()];
            core.eq.charges_after(&mut follow.values, &currents, &mut there, &mut core.pool);
            let rest = |u: usize| change[u] - (there[u] - follow.values.charge[u]);
            those.extend(index(&follow.coils).into_iter().filter(|&u| rest(u).abs() <= 0.5 * change[u].abs()));
        }
        those
    }

    /// The coil whose current has moved farthest, and by how many tolerances, if those are more
    /// than [`HELD`].
    fn coil_moved(&mut self, core: &mut Core, change: &[f64], length: f64) -> Option<(Unknown, f64)> {
        let moved = self.by_conduction(core, |f| &f.coils, change, Span::none(length));
        moved.into_iter().filter(|m| m.1 > HELD).max_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// The node that has moved farthest if that has to be told, and by how many tolerances.
    /// What has gone a small part of its way does so in any time: where a `shorter` crossing
    /// leads nowhere, that is what the tolerance allows. Where time has no better resolution, a
    /// node is held that has not got to where conduction leads it.
    fn let_go(&mut self, core: &mut Core, change: &[f64], length: f64, shorter: bool) -> Option<(Unknown, f64)> {
        let part = if shorter { HELD * core.opt.reltol } else { 1.0 };
        let moved = self.by_conduction(core, |f| &f.holding, change, Span::none(length));
        let left = self.by_conduction(core, |f| &f.holding, change, Span::settled(length));
        let gone = moved.iter().zip(&left).filter(|(moved, left)| moved.1 > HELD && moved.1 > (1.0 + part) * left.1);
        gone.map(|(moved, _)| *moved).max_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// How far each of those nodes, or coils, has moved. This is what is left of it after so much
    /// time: next to none leaves all of it.
    fn by_conduction(&mut self, core: &mut Core, those: Those, change: &[f64], after: Span) -> Vec<(Unknown, f64)> {
        let far = self.response(core, change, after);
        let follow = self.follow.as_ref().expect("made by the crossing");
        let storing = those(follow).iter().filter(|(_, k)| follow.values.slopes.c[*k as usize] != 0.0);
        storing.map(|&(u, _)| (u, self.in_tolerances(&core.eq, &core.opt, u as usize, far[u as usize]))).collect()
    }

    /// How far each unknown has moved because charges and fluxes have changed. All of them count:
    /// what a coil or a load takes from one end of a large capacitor shows at both, and only both
    /// together tell whether anything is lost. But nodes inside devices come to rest by themselves.
    fn response(&mut self, core: &mut Core, change: &[f64], after: Span) -> Vec<f64> {
        let follow = self.follow.as_mut().expect("made by the crossing");
        let push = |(u, change): (usize, &f64)| if core.eq.inside(u as Unknown) { 0.0 } else { change / after.circuit };
        let mut far: Vec<f64> = change.iter().enumerate().map(push).collect();
        follow.respond(&core.eq, &mut far, after, &mut core.stats);
        far
    }

    /// Remember where a crossing began, before it becomes part of the result. Any other step
    /// makes an end to the one before.
    pub(super) fn remember_departure(&mut self, crossing: Option<Crossing>) {
        let again = std::mem::take(&mut self.gone_back);
        match crossing {
            // One that lasts longer is still to be tried, should this one lead nowhere too.
            Some(_) if again => {}
            Some(c) => self.depart(c.length, LONGEST * c.first, c.moved),
            None => self.departure = None,
        }
    }

    /// The jump begins at the committed point.
    fn depart(&mut self, length: f64, longest: f64, moved: bool) {
        self.source_tracker.save_checkpoint();
        self.departure = Some(Departure {
            time: self.from(),
            x: self.history.newest().to_vec(),
            q0: self.q0.clone(),
            memory: self.values.memory.clone(),
            jumps: self.jumps,
            fast_burst: self.fast_burst,
            burst_drawn: self.burst_drawn,
            undrawn_recorded_steps: self.undrawn_recorded_steps,
            just_switched: self.just_switched,
            hold: self.hold,
            length,
            longest,
            moved,
            landing: Vec::new(),
        });
    }

    /// No step leads on from where the last crossing has ended, or it has no end. Go back to
    /// where it began, to cross the jump in the next longer time.
    pub(super) fn go_back(&mut self) -> bool {
        if !self.may_last_longer() && self.gone_back {
            return false;
        }
        if self.taken_back.is_none() {
            self.taken_back = Some(Box::new(TakenBack {
                time: self.from(),
                x: self.history.newest().to_vec(),
                points: self.history.len(),
                q0: self.q0.clone(),
                memory: self.values.memory.clone(),
                jumps: self.jumps,
                slopes_known: self.slopes_known,
                fast_burst: self.fast_burst,
                burst_drawn: self.burst_drawn,
                last_step_drawn: self.last_step_drawn,
                undrawn_recorded_steps: self.undrawn_recorded_steps,
                just_switched: self.just_switched,
                departure: self.departure.clone(),
                gone_back: self.gone_back,
                rows: self.held_rows(),
                source_tracker: self.source_tracker.snapshot(),
            }));
        }
        if !self.may_last_longer() {
            let usual = self.usual_length(self.instant(self.time));
            self.depart(usual, LONGEST * usual, false);
        }
        self.gone_back = true;
        self.last_longer();
        let d = self.departure.as_mut().expect("there is one");
        d.landing.clear();
        d.landing.extend_from_slice(self.history.newest());
        // A crossing that has failed outright landed nowhere, and the row that waits is the one where
        // it began.
        let landed = self.history.time(0) > d.time;
        self.history.replace(d.time, &d.x);
        self.history.keep(1);
        self.q0.copy_from_slice(&d.q0);
        self.values.memory.copy_from_slice(&d.memory);
        self.jumps = d.jumps;
        self.fast_burst = d.fast_burst;
        self.burst_drawn = d.burst_drawn;
        self.undrawn_recorded_steps = d.undrawn_recorded_steps;
        self.just_switched = d.just_switched;
        self.slopes_known = false;
        if landed {
            self.drop_row();
        }
        true
    }
    /// Forget the present proposal, if there is one. What it has taken back of the result is part of it
    /// again: the next proposal finds everything as this one did.
    pub fn discard(&mut self) {
        self.proposal = None;
        self.drawing_now = false;
        self.noisy_undeclared.copy_from_slice(&self.noisy_kept);
        (self.leap, self.refusals) = self.leap_kept;
        self.breaks.forget();
        if std::mem::take(&mut self.inner.written) {
            std::mem::swap(&mut self.inner.x, &mut self.inner.x_kept);
        }
        if self.tried {
            if self.solver.recall() {
                (self.factored, self.recalled) = (None, self.factored_there);
            } else if self.factored != self.factored_there {
                self.factored = None;
            }
            self.counted = self.factored_there;
            self.follow = self.follow.take().filter(|_| self.followed);
            self.follow.iter_mut().for_each(|f| _ = f.solver().recall());
        }
        let Some(was) = self.taken_back.take() else { return };
        self.history.replace(was.time, &was.x);
        self.history.restore(was.points);
        (self.q0, self.values.memory) = (was.q0, was.memory);
        (self.jumps, self.slopes_known) = (was.jumps, was.slopes_known);
        self.fast_burst = was.fast_burst;
        self.burst_drawn = was.burst_drawn;
        self.last_step_drawn = was.last_step_drawn;
        self.undrawn_recorded_steps = was.undrawn_recorded_steps;
        self.just_switched = was.just_switched;
        (self.departure, self.gone_back) = (was.departure, was.gone_back);
        self.hold_rows(was.rows);
        self.source_tracker.restore(was.source_tracker);
    }
    fn may_last_longer(&self) -> bool {
        self.departure.as_ref().is_some_and(|d| d.length < d.longest)
    }
    /// The length of the next crossing after the last one has led nowhere.
    fn last_longer(&mut self) -> Option<f64> {
        let d = self.departure.as_mut().filter(|d| self.gone_back && d.length < d.longest)?;
        d.length = (d.length / FASTER).min(d.longest);
        Some(d.length)
    }

    /// One very short step across a point where some unknowns change in no time. The
    /// circuit is followed to where it rests, see [`Follow`], and the solution there has to
    /// pass the test that every point has to pass. `alpha` is 1 through its length.
    fn cross(&mut self, core: &mut Core, t1: f64, alpha: f64) -> Result<Attempt, Error> {
        for (known, q0) in self.known.iter_mut().zip(&self.q0) {
            *known = -alpha * q0;
        }
        self.x1.copy_from_slice(self.history.newest());
        self.predicted.copy_from_slice(&self.x1);
        core.drive.at(t1, &mut self.drive);
        for again in [false, true] {
            let mut follow = self.follow.take().unwrap_or_else(|| Box::new(Follow::new(&core.eq)));
            follow.values.memory.copy_from_slice(&self.values.memory);
            let held = Held { time: t1, alpha, charge: &self.q0, drive: &self.drive, hold: self.hold };
            let units = Units { size: &self.size, counts: &self.counts };
            let end = follow.run(core, held, units, &mut self.x1);
            self.follow = Some(follow);
            match end? {
                End::Rest => {}
                End::Restless(u) => return Err(Error::NoRest { time: self.time, unknown: describe(&core.eq.sys, u) }),
                End::Lost => return Ok(Attempt::Diverged),
            }
            let rest = self.x1.clone();
            if let Some(failed) = self.newton(core, t1, alpha, true, None, false)?.failed() {
                return Ok(failed);
            }
            // The current of a coil follows from the voltages in so short a step. Where coils are coupled
            // it is known to rounding only, which may be many tolerances of a winding that carries nothing.
            let apart = |u: usize| self.in_tolerances(&core.eq, &core.opt, u, self.x1[u] - rest[u]);
            if largest(core.eq.sys.n_nodes(), apart) <= JUMP {
                break;
            }
            if again {
                return Ok(Attempt::Diverged);
            }
            // A rest is as exact as a small part of the way to it. Where one coil takes over the current
            // of another, that way is 1e10 V, and the rest at 2 V is found to kilovolts. From there it
            // is found once more: that way is short.
            self.x1.copy_from_slice(&rest);
        }
        self.finish(core, alpha);
        Ok(Attempt::Done { error: 0.0, volts: 0.0 })
    }

    /// Let as much time pass after a jump as it has taken, in one step to `t1` of the given length.
    /// Whatever moves in it belongs to the jump, so nobody asks how far. Returns whether there is a
    /// solution.
    pub(super) fn calm_down(&mut self, core: &mut Core, t1: f64, length: f64, s: Setting) -> Result<bool, Error> {
        let alpha = 1.0 / length;
        self.is_drawn = false;
        self.known.iter_mut().zip(&self.q0).for_each(|(known, q0)| *known = -alpha * q0);
        self.x1.copy_from_slice(self.history.newest());
        self.predicted.copy_from_slice(&self.x1);
        // The current of a steep device falls by orders of magnitude here. With derivatives of the
        // pass before, the corrections seem to grow, and a search may find another state.
        self.steep = true;
        let found = self.newton(core, t1, alpha, true, None, s.compare).map(|n| n.failed().is_none());
        self.steep = false;
        let found = found?;
        if found {
            self.finish(core, alpha);
        }
        Ok(found)
    }

    /// Find the state just after time 0, where the start was given and need not be one of
    /// the circuit. What the sources demand they get, and charge moves in no time where
    /// it must. After that the currents are those that flow with the charges held. If that is a
    /// state from which no step leads on, the circuit jumps from there, as at any other time.
    ///
    /// Returns what has moved in no time: the charge through each branch, and the flux
    /// (voltage times time) at each node.
    pub fn begin(&mut self, core: &mut Core) -> Result<Vec<f64>, Error> {
        let instant = self.instant(0.0);
        let (shortest, usual) = (INSTANTS * instant, greater(ACROSS * self.long, 2.0 * instant));
        let mut given = Given {
            x: self.history.newest().to_vec(),
            q0: self.q0.clone(),
            memory: self.values.memory.clone(),
            h: self.h,
            trials: Vec::new(),
            forced: None,
        };
        let mut start = self.search(core, &mut given, usual, shortest);
        if start.as_ref().map_or_else(no_way, |start| start.too_far) {
            // A charge that the sources force looks like one that flows too fast for every crossing. With
            // that known, the first crossing may do, or one that is short enough for all the others.
            let follow = self.follow.as_ref().expect("made by the crossing");
            if given.force(core.eq.sys.n_nodes(), &follow.holding) {
                start = self.search(core, &mut given, usual, shortest);
            }
        }
        let start = start?;
        core.tell_let_go(start.let_go, 0.0);
        Ok(start.moved)
    }

    /// Find out how long the start has to take, at first the `usual` time, and take it.
    fn search(&mut self, core: &mut Core, given: &mut Given, usual: f64, shortest: f64) -> Result<Start, Error> {
        let mut h = usual;
        let mut start = self.start(core, given, h, h > shortest);
        // Transistors may need longer than that, as at any jump.
        let (mut longest, mut too_far) = (usual, false);
        while !too_far && longest < LONGEST * usual && start.as_ref().is_err_and(no_way) {
            longest = (longest / FASTER).min(LONGEST * usual);
            match self.start(core, given, longest, true) {
                Err(e) if no_way(&e) => {}
                Ok(found) if found.too_far => too_far = true,
                found => (h, start) = (longest, found),
            }
        }
        // And what only conduction can change stays what it was.
        while h > shortest && start.as_ref().map_or_else(no_way, |start| start.too_far) {
            let shorter = greater(FASTER * h, shortest);
            let found = self.start(core, given, shorter, shorter > shortest);
            let back = match (&found, &start) {
                (Err(e), Ok(_)) => no_way(e),
                (Ok(new), Ok(old)) => new.no_nearer_than(old),
                _ => false,
            };
            if back {
                // Then not so short. The last one may have been at the edge of rounding already: where
                // a coil hands its current to another through a diode, the nodes are at 1e10 V, and
                // the picofarads between them feel the last digit of that.
                start = self.start(core, given, h, false);
                while h < usual && start.as_ref().is_err_and(no_way) {
                    h = (h / FASTER).min(usual);
                    start = self.start(core, given, h, false);
                }
                break;
            }
            h = shorter;
            if !(found.as_ref().is_err_and(no_way) && start.is_err()) {
                start = found;
            }
        }
        if too_far && start.as_ref().is_err_and(no_way) {
            // There is only the long one.
            start = self.start(core, given, longest, false);
        }
        start
    }

    /// Begin with what was given, let what has to jump do so within about `h`, and make ready
    /// for the first step. If this is only a `trial`, a shorter time is tried next should this
    /// one turn out to be too long.
    fn start(&mut self, core: &mut Core, given: &mut Given, h: f64, trial: bool) -> Result<Start, Error> {
        let across = self.settle(core, given, h)?;
        let mut change = given.change(&self.q0);
        if given.forced.is_none() {
            given.trials.push((h, change.clone()));
        }
        let mut off = if trial || given.forced.is_some() { self.off(core, &change, h) } else { 0.0 };
        if trial && off > HELD {
            return Ok(Start { moved: Vec::new(), too_far: true, let_go: None, off, left: f64::INFINITY });
        }
        let (moved, left) = self.set_out(core, given, h, &across, trial)?;
        if given.forced.is_none() {
            // Where some are forced, what the crossing has said stands. The voltage that drives them makes its
            // charges rough, and its tolerance is that of this voltage. By now the nodes are lower.
            change = given.change(&self.q0);
            off = self.off(core, &change, h);
        }
        let too_far = left > CLOSE_BY || off > HELD;
        let mut let_go = None;
        if too_far || given.forced.is_some() {
            // A node that has been at 0 so far has no size of its own yet, and what it loses in
            // microvolts is not worth a word.
            self.floor = STARTING * largest(core.eq.sys.n_nodes(), |u| self.x1[u].abs());
            if too_far {
                let_go = self.let_go(core, &change, h, h > INSTANTS * self.instant(0.0));
            }
            if let Some(forced) = &given.forced {
                // That is not held either.
                let moved = self.by_conduction(core, |f| &f.holding, forced, Span::none(h));
                let_go = moved.into_iter().filter(|m| m.1 > HELD).chain(let_go).max_by(|a, b| a.1.total_cmp(&b.1));
            }
            self.floor = 0.0;
        }
        Ok(Start { moved, too_far, let_go, off, left })
    }

    /// Find the solution with the charges in `q0`, just after what has jumped at time 0 has
    /// done so within about `h`, and make ready for the first step. `across` is a solution
    /// before that end. Returns what has moved, see [`Self::begin`], and by how many
    /// tolerances the charges are still off. A `trial` in which they do not get so is given up at once.
    fn set_out(
        &mut self,
        core: &mut Core,
        given: &Given,
        h: f64,
        across: &[f64],
        trial: bool,
    ) -> Result<(Vec<f64>, f64), Error> {
        let kept = if given.forced.is_some() {
            // The voltage that drives a charge through a resistor in so short a time has made all of them
            // rough. One more arrival finds them again without it, and two after that without the rest
            // of it. Time 0 is on the straight line through the last two, which are two crossings later and
            // three. What was given would contradict the sources.
            for _ in 0..2 {
                self.arrive(core, h)?;
                self.q0.copy_from_slice(&self.q1);
            }
            self.arrive(core, h)?;
            self.q0.iter_mut().zip(&self.q1).for_each(|(q0, later)| *q0 += 2.0 * (*q0 - later));
            Vec::new()
        } else {
            // Not only to a tolerance or two.
            self.all_but_kept(core, &given.change(&self.q0), h)
        };
        for &u in &kept {
            self.q0[u] = given.q0[u];
        }
        if !kept.is_empty() {
            core.eq.links.even_out(&mut self.q0, &given.q0, |u| kept.contains(&(u as usize)));
        }
        // From these charges on nothing jumps any more.
        self.arrive(core, h)?;
        let moved = across.iter().zip(&self.x1).map(|(across, x)| h * (across - x)).collect();
        // Begin with less by what flows meanwhile, to end with the charges of time 0 and
        // the currents that go with them.
        let wanted = self.q0.clone();
        let mut there = self.q1.clone();
        let mut far = self.off(core, &minus(&there, &wanted), h);
        if let Some(driven) = self.driven(core)? {
            self.q0.iter_mut().zip(&driven).for_each(|(q0, rate)| *q0 -= h * rate);
        }
        for _ in 0..ROUNDS {
            for (q0, (wanted, there)) in self.q0.iter_mut().zip(wanted.iter().zip(&there)) {
                *q0 += wanted - there;
            }
            self.arrive(core, h)?;
            let still = self.off(core, &minus(&self.q1, &wanted), h);
            let done = still <= CLOSE_BY || trial && still > FLOWS * far;
            far = still;
            if done {
                break;
            }
            there.copy_from_slice(&self.q1);
        }
        // The first step begins with the charges that are there, not with those less.
        self.q0.copy_from_slice(&self.q1);
        self.rate0.copy_from_slice(&self.rate1);
        self.keep_point();
        if !self.draws {
            self.source_tracker.set_initial_currents(&self.current_there);
            self.just_switched = false;
        }
        core.drive.at(0.0, &mut self.drive0);
        self.h = self.first_step(core, given.h);
        let known = self.reduced.matrix(&core.eq, &self.values, 100.0 / self.h, &mut self.solver.a, &mut core.pool)
            && self.solver.factor(&self.reduced.pattern).is_ok();
        self.signs = known.then(|| Reference { short: self.solver.signs().clone(), also: None });
        // As in any other run, the first step begins with derivatives of its own.
        (self.factored, self.factored_there, self.slopes_id, self.kept_id) = (None, None, 0, 0);
        self.written = false;
        self.settled = true;
        self.size.fill(0.0);
        self.largest_node = 0.0;
        // What flows into a capacitance at the start may be as large as the moment is short, as
        // in a jump. A current that stays is measured at the end of the first step.
        self.measure(&core.eq, true);
        Ok((moved, far))
    }

    /// The longest first step, up to `most`, that passes over no mode of the circuit that grows.
    /// A latch may be given in balance or close to it. A longer step would end in the balance, and
    /// so would all that follow.
    fn first_step(&mut self, core: &Core, most: f64) -> f64 {
        let instant = self.instant(0.0);
        let follow = self.follow.as_mut().expect("made by the crossing");
        let Some(short) = follow.signs_in(&core.eq, instant) else { return most };
        let mut h = most;
        while h > instant && follow.signs_in(&core.eq, h).is_none_or(|signs| signs.differ(&short)) {
            h = greater(0.25 * h, instant);
        }
        h
    }

    /// Let what has to jump do so within about `h`, from what was given. Leaves the charges
    /// just after time 0 in `q0` and returns a solution with which they were found.
    fn settle(&mut self, core: &mut Core, given: &Given, h: f64) -> Result<Vec<f64>, Error> {
        self.history.replace(0.0, &given.x);
        self.values.memory.copy_from_slice(&given.memory);
        self.q0.copy_from_slice(&given.q0);
        // Nothing has had a size yet, whatever has been tried before.
        self.size.fill(0.0);
        self.largest_node = 0.0;
        self.measure_coils(Some(&given.x));
        self.arrive(core, h)?;
        let (x, far) = (self.x1.clone(), self.q1.clone());
        // Twice as fast, what has jumped is the same, and half as much has flowed.
        self.arrive(core, 0.5 * h)?;
        for (q0, (near, far)) in self.q0.iter_mut().zip(self.q1.iter().zip(&far)) {
            *q0 = near + (near - far);
        }
        Ok(x)
    }

    /// The rates at which sources that move at time 0 drive charge into the capacitors that
    /// hang on them, and flux into the coils: what they add to the rates that go with
    /// their values. `x1` is the solution for time 0.
    fn driven(&mut self, core: &mut Core) -> Result<Option<Vec<f64>>, Error> {
        let instant = self.instant(0.0);
        // Until then every wave is as good as a straight line.
        let corner = core.drive.next_corner(0.0, instant).min(ACROSS * self.long);
        let mut time = greater(core.drive.straight(0.0, instant, corner, LINE, &core.opt), instant);
        if self.acts_by_itself {
            time = greater(self.look_ahead(core, time), instant);
        }
        let mut moves = self.currents_at(core, time);
        moves.iter_mut().zip(self.currents_at(core, 0.0)).for_each(|(there, here)| *there -= here);
        moves[0] = 0.0;
        if moves.iter().all(|m| *m == 0.0) {
            return Ok(None);
        }
        // Resistors have next to no part in what happens in an instant, and what part they
        // have is half as large in half the time.
        let mut rates = vec![0.0; moves.len()];
        for (length, weight) in [(instant, 2.0), (2.0 * instant, -1.0)] {
            self.residual.copy_from_slice(&moves);
            if !self.factor(core, 1.0 / length)? || !self.back(core, Of::Residual) {
                return Ok(None);
            }
            core.eq.charges_after(&mut self.values, &self.dx, &mut self.q1, &mut core.pool);
            for (rate, (q, there)) in rates.iter_mut().zip(self.q1.iter().zip(&self.values.charge)) {
                *rate += weight * (q - there) / time;
            }
        }
        Ok(Some(rates))
    }

    /// The currents at `x1` if the time were `t`.
    fn currents_at(&mut self, core: &mut Core, t: f64) -> Vec<f64> {
        let Core { eq, opt, drive, pool, stats, .. } = core;
        drive.at(t, &mut self.drive);
        let mode =
            Mode { time: t, charges: true, way: Way::On, derivatives: false, sums: false, limiting: Limiting::On, hold: self.hold, gmin: opt.gmin };
        eq.eval(&self.x1, &self.drive, mode, &mut self.values, pool);
        stats.checks += 1;
        self.values.current.clone()
    }

    /// Cross to time 0 in a step of the given length, and again if that makes devices
    /// change their states, until none does.
    fn arrive(&mut self, core: &mut Core, length: f64) -> Result<(), Error> {
        // A careful search that found nothing in one crossing says nothing about one of another length.
        self.pace.futile = 0;
        self.hold = Hold::Switches;
        for _ in 0..CASCADE {
            match self.cross(core, 0.0, 1.0 / length)? {
                Attempt::Done { .. } => {}
                _ if self.hold != Hold::All && core.eq.may_jump() => {
                    self.hold = Hold::All;
                    continue;
                }
                _ => {
                    let broken = core.eq.invalid(&self.values, true).filter(|_| finite(&self.x1));
                    return Err(self.stuck(&core.eq, &core.opt, broken));
                }
            }
            self.history.replace(0.0, &self.x1);
            if self.values.new_memory == self.values.memory {
                return Ok(());
            }
            std::mem::swap(&mut self.values.memory, &mut self.values.new_memory);
        }
        Err(self.restless(core))
    }
}

#[cfg(test)]
mod tests {
    use super::{Given, Start};

    /// What `trials` crossings, each an eighth as long as the last, say of one node that loses `change` in the
    /// longest and `ratio` times as much in each that follows.
    fn forced(trials: i32, change: f64, ratio: f64) -> Option<f64> {
        let trials = (0..trials).map(|k| (1e-15 * 0.125f64.powi(k), vec![0.0, change * ratio.powi(k)])).collect();
        let mut given = Given { x: vec![0.0; 2], q0: vec![0.0; 2], memory: Vec::new(), h: 1e-9, trials, forced: None };
        given.force(2, &[(1, 0)]).then(|| given.forced.expect("found")[1])
    }

    /// Conduction moves an eighth in an eighth of the time, and a source as much in any time. Half of the longest is the
    /// line between them, and one length alone tells nothing.
    #[test]
    fn a_charge_is_forced_if_it_is_the_same_in_every_crossing() {
        assert_eq!(forced(3, -2e-9, 1.0), Some(-2e-9));
        assert_eq!(forced(2, 2e-9, 0.55), Some(2e-9), "a leak beside it takes a part");
        assert_eq!(forced(2, 2e-9, 0.45), None);
        assert_eq!(forced(3, 2e-9, 0.6), None, "each is compared with the longest");
        assert_eq!(forced(2, 2e-9, 1.55), None, "rounding that grows");
        assert_eq!(forced(4, 2e-9, 0.125), None);
        assert_eq!(forced(1, 2e-9, 1.0), None);
        assert_eq!(forced(3, 0.0, 1.0), None);
    }

    /// The shorter crossing is given up only for one that is good enough itself, and only if it is not much nearer.
    #[test]
    fn a_shorter_crossing_is_given_up_only_for_a_good_one() {
        let start = |too_far, off, left| Start { moved: Vec::new(), too_far, let_go: None, off, left };
        let good = start(true, 0.5, 0.1);
        assert!(start(true, 0.1, 0.06).no_nearer_than(&good));
        assert!(!start(true, 0.1, 0.04).no_nearer_than(&good), "less than half is left");
        assert!(!start(false, 0.1, 0.06).no_nearer_than(&good), "it holds");
        assert!(!start(true, 3.0, 3.0).no_nearer_than(&start(true, 0.5, 2.1)), "the longer one is off after its rounds");
        assert!(!start(true, 3.0, 3.0).no_nearer_than(&start(true, 2.1, 0.5)), "charge has leaked in the longer one");
    }
}
