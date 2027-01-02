/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What a run hands out as its result.
//!
//! A row holds all unknowns at one moment. Whoever reads the rows draws straight lines
//! between them, and what a source delivers is the area under these lines. So the rows have to
//! say two things: what there is at every committed point, and what has flowed on the way, which
//! the method knows better than a straight line does. Each row says which of the two it is for,
//! see [`Mark`].
//!
//! - Where something jumps at a corner, a second row follows one rounding of the time later,
//!   with what is there just after the corner ([`Stepper::just_after`]). That is known when
//!   the step after it has been found, so the row of a point waits until that one is committed.
//!   Those of a jump wait longer: if no step leads on from its end, it is taken back.
//! - Where a current settles or jumps within a step that nothing smooth leads through, the line
//!   from one row to the next misses the charge that has flowed. One more row between them says
//!   when that was over, and with it the lines hold the charge ([`Stepper::turn`]).
//! - A jump takes a step of its own, and so does its settling. The current in such a step is its
//!   charge over its length, all the way. One more row right after the beginning says so, and the
//!   lines hold the charge whatever flowed before and flows then ([`Stepper::level`]).
//! - Where a device has turned in the middle of a step, the currents at its end are those of
//!   nothing. The row takes them from what follows, like a second one.
//! - In any other step the line misses what lies between it and the curve. The mean of a
//!   source's current over the step is known ([`Stepper::means`]), and so is what the lines have
//!   missed so far. Where that comes to more than a tolerance of what has flowed lately, one more
//!   row within the step holds what this step would add ([`Account`], [`Stepper::smooth`]).
//!
//! With Gear's formula and with TR-BDF2 the rows are the points.
//!
//! The steps know nothing of all that, and nobody pays for it who does not want the rows. Only
//! the unknowns that are written down ask for rows of their own.

use super::drawn::{add_slopes, look_aside, LOOK_BACK};
use super::newton::solve_with;
use super::{greater, Course, Proposal, Stepper, GAMMA, ROUNDED_CHARGE};
use crate::equations::Values;
use crate::reduced::Reduced;
use crate::solver::Solver;
use crate::{Core, FactorFor, SolveFor};
use sumac_device::Unknown;

// No result hangs on the exact value of what follows. The settings of tests/families come out the
// same with SOON 1e-2, ROOM 1, LAYER_ENDS 0.12, BEHIND_IT 4, JUMPED 0.25, UNEVEN 10 and
// SMOOTHLY 10 at once, and with SOON 1e-4, ROOM 4000, LAYER_ENDS 0.02, JUMPED 0.8, UNEVEN 5 and
// SMOOTHLY 1.5. Where one has a limit nearby, its own comment says so.

/// The state just after a corner is that after this part of the first step, as an implicit
/// step finds it. What settles faster than that has settled at once.
const SOON: f64 = 1e-3;
/// Two rows at one corner need a step of so many times their distance.
const ROOM: f64 = 64.0;
/// A current settles or jumps within a step if its mean is off that of a straight line by more
/// than this part of the change: in a first step, where `exp(-t)` is off by that much if the step
/// is longer than 2, and in one of the trapezoidal rule.
const LAYER: f64 = 0.15;
const LAYER_ENDS: f64 = 0.05;
/// See [`Stepper::is_sampled`]. It is 0.13 for an `exp(-t)` that has settled in a step of 2, 0.25
/// in one of 3 and 0.46 in one of 5.
const SAMPLED: f64 = 0.25;
/// The places where currents turn are no more than so many times `reltol` of the way to the nearer
/// end of the step apart: see [`on_grid`]. So currents that turn at about the same time share a row without
/// knowing of each other, and the value on it is off by no more than that part of the change. With
/// 0.03 at any `reltol` one of `capjump` in tests/families is 0.35 % of its peak off at such a row at 1e-4.
/// With every place by itself 300 branches that settle at nearly the same time have six times the rows.
const TOGETHER: f64 = 4.0;
/// The lines hold what has flowed in about so many steps. That gives a buck converter 16 % more
/// rows than it has without; with every step by itself it had 112 % more, and the charge was no
/// better.
const LATELY: f64 = 64.0;
/// What the lines miss of a source's current is what they miss of the charge at the nodes, through
/// the devices between them. A mean that is off the line by more than so many times that belongs
/// to no charge. With 1 the lines lose the charge of a fast switch.
const BEHIND_IT: f64 = 2.0;
/// A current that is less steep at both ends of a step than this part of the line between them
/// has jumped within the step.
const JUMPED: f64 = 0.5;
/// A curve that bends one way at one end of a step and more than so many times as much at the
/// other, or the other way, is no smooth one. With 2 a load that settles counts as such.
const UNEVEN: f64 = 3.0;
/// Where a current is smooth, its last three points and the drawing say the same of what the line
/// misses, up to this factor. With 1.5 a bridge that commutates within the step passes for smooth,
/// and a row stands 14 % of the peak beyond what flows.
const SAME: f64 = 1.25;
/// The line misses no more of a smooth current than so many times what its last three points say.
const SMOOTHLY: f64 = 3.0;

/// No row says what is there just after a corner if rounding is so many times what was asked for. It was
/// 1e5 to 1e9 times that where the row was wrong, at most 0.6 times in such converters where it was
/// right, and below 1e-6 in circuits with couplings below 1.
const DROWNED: f64 = 1e3;

/// What a row is. The C interface hands out the byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Mark {
    /// The end of a step, or the start of the run: the equations were solved here.
    Point,
    /// What is there just after a corner, one rounding of the time later.
    After,
    /// Within a step, where nothing was solved. With this row the lines hold what the sources have
    /// delivered. It does not say what flows at this moment.
    Within,
}

/// All unknowns at one moment of a run, as they are to be written down.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub time: f64,
    pub x: Vec<f64>,
    pub mark: Mark,
}

/// What the lines have made of the current of a source lately.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Account {
    /// The charge that has flowed, whichever way.
    flowed: f64,
    /// By how much more than the lines hold.
    behind: f64,
}

impl Account {
    /// This much has flowed in a step.
    fn flows(&mut self, charge: f64) {
        self.flowed -= self.flowed / LATELY;
        self.behind -= self.behind / LATELY;
        self.flowed += charge.abs();
    }
    /// The lines miss this much of it. Whether that has to be told. If not it stays on the account:
    /// what they miss in one step and count too much in the next is of no concern.
    fn misses(&mut self, charge: f64, reltol: f64) -> bool {
        let tell = (self.behind + charge).abs() > reltol * self.flowed;
        if !tell {
            self.behind += charge;
        }
        tell
    }
}

/// The rows that are not complete before the next step.
#[derive(Default)]
pub(super) struct HeldRows {
    waiting: Option<Row>,
    jump: Option<Vec<Row>>,
}

#[derive(Default)]
pub(super) struct Rows {
    /// Whether an unknown is written down.
    wanted: Vec<bool>,
    /// One for each source.
    accounts: Vec<Account>,
    ready: Vec<Row>,
    /// The last committed point.
    waiting: Option<Row>,
    /// A device has turned in the step that ended there. Its charge can be drawn when its row
    /// is known.
    turned: Option<Open>,
    /// The last step has crossed a jump, or let one settle. These are the rows since the jump began.
    /// If no step leads on from there, they are taken back, and it is crossed once more.
    jump: Option<Vec<Row>>,
    beyond: Option<Box<Beyond>>,
}

/// The mean current of a source over a step.
#[derive(Clone, Copy)]
struct Mean {
    value: f64,
    /// So much of it the line between the ends may miss although no charge at the nodes says so.
    smooth: f64,
}

/// What is there just after a corner.
struct After {
    time: f64,
    x: Vec<f64>,
    /// Whether an unknown is another one there than at the corner. One that is not goes on from
    /// the corner, and the second row is only a place on its way, asked for by others.
    jumps: Vec<bool>,
}

/// Where the lines over a step begin: at the row of a point, or at the second row of a corner.
struct Start {
    row: Row,
    second: Option<After>,
}

impl Start {
    /// The time and the value from which the line of an unknown starts.
    fn of(&self, u: usize) -> (f64, f64) {
        match &self.second {
            Some(after) if after.jumps[u] => (after.time, after.x[u]),
            _ => (self.row.time, self.row.x[u]),
        }
    }
}

/// A step from a row that has been handed out to the one that waits. If it begins with a second
/// row of a corner that one has not been handed out.
struct Open {
    start: Start,
    mean: Vec<Mean>,
}

/// The current of a source goes straight to a `value` at this `place` on the way from one row to
/// the next, as a part of it, and straight from there.
#[derive(Clone, Copy)]
struct Turn {
    place: f64,
    value: f64,
}

impl Turn {
    /// The turn of a current that goes from `first` to `last` and has this `mean`: where it has
    /// become the last value, or where it ceases to be the first one. The place is the next one
    /// [`on_grid`] on the side where the value stays between the two.
    fn between(first: f64, last: f64, mean: f64, reltol: f64) -> Turn {
        // 0 if the last value holds all the way, 1 if the first one does.
        let share = (mean - last) / (first - last);
        let place = if !(-0.25..=1.25).contains(&share) {
            0.5
        } else if share < 0.5 {
            on_grid(greater(2.0 * share, 0.0), false, reltol)
        } else if share <= 1.0 {
            on_grid(2.0 * share - 1.0, true, reltol)
        } else {
            // More than the first value all the way is an error of the mean. What it says too much
            // would stand right before the end, where the current of a diode that is about to
            // open would have the wrong sign.
            return Turn { place: 1.0, value: first };
        };
        let value = 2.0 * mean - last - place * (first - last);
        // Between the two but for rounding.
        Turn { place, value: if (0.0..=1.0).contains(&share) { between(value, first, last) } else { value } }
    }
    /// The mean of a current that goes from `first` to `last` and turns like this.
    fn mean(self, first: f64, last: f64) -> f64 {
        0.5 * (self.place * first + self.value + (1.0 - self.place) * last)
    }
    /// One at this `place`. Where that would lead beyond both values and the mean lies between
    /// them, the current has settled or jumped on the way and turns elsewhere.
    fn at(place: f64, first: f64, last: f64, mean: f64, reltol: f64) -> Turn {
        let value = 2.0 * mean - place * first - (1.0 - place) * last;
        let within = |x: f64| first.min(last) <= x && x <= first.max(last);
        if within(value) || !within(mean) { Turn { place, value } } else { Turn::between(first, last, mean, reltol) }
    }
    /// The value of the same current with its turn at this `place`, where its row really is: the area is
    /// that of the turn it was. A value between the first and the last one stays there. That takes at most
    /// the charge of the change in one rounding of the time, the shortest that two rows can be apart.
    fn moved(self, place: f64, first: f64, last: f64) -> f64 {
        let value = self.value + (self.place - place) * (first - last);
        let kept = between(self.value, first, last) == self.value;
        if kept { between(value, first, last) } else { value }
    }
}

/// `x`, but neither less nor more than both `a` and `b`.
fn between(x: f64, a: f64, b: f64) -> f64 {
    x.clamp(a.min(b), a.max(b))
}

/// The next `place` on a way from 0 to 1, further `on` or back, among those that are [`TOGETHER`] times
/// `reltol` or less of the way to the nearer end apart. They are the same for all currents and in all steps.
fn on_grid(place: f64, on: bool, reltol: f64) -> f64 {
    // The largest power of two that is no more than `x`.
    let power = |x: f64| f64::from_bits(x.to_bits() & f64::INFINITY.to_bits());
    let next = |x: f64, more: bool| {
        let unit = power(x) * power(TOGETHER * reltol);
        if unit == 0.0 {
            return x;
        }
        unit * if more { (x / unit).ceil() } else { (x / unit).floor() }
    };
    if place <= 0.5 { next(place, on) } else { 1.0 - next(1.0 - place, !on) }
}

/// What the rows say of one current over a step: straight from the start to its turn, and straight from
/// there to the end. Nothing in it comes from any other current.
struct Way {
    unknown: usize,
    start: (f64, f64),
    turn: Option<(f64, f64)>,
    end: (f64, f64),
}

impl Way {
    /// That of the unknown `u` with this `turn`, at a time where a row can be: two are at least the `gap`
    /// at their time apart.
    fn new(start: &Start, end: &Row, u: usize, turn: Option<Turn>, gap: impl Fn(f64) -> f64) -> Way {
        let ((from, first), (to, last)) = (start.of(u), (end.time, end.x[u]));
        let turn = turn.and_then(|turn| {
            // The same place is the same time for all, also for those that begin with a second row.
            let time = greater(start.row.time + turn.place * (to - start.row.time), from + gap(from)).min(to - gap(to));
            (from < time).then(|| (time, turn.moved((time - from) / (to - from), first, last)))
        });
        Way { unknown: u, start: (from, first), turn, end: (to, last) }
    }
    fn at(&self, t: f64) -> f64 {
        let (a, b) = match self.turn {
            Some(turn) if t == turn.0 => return turn.1,
            Some(turn) if t < turn.0 => (self.start, turn),
            Some(turn) => (turn, self.end),
            None => (self.start, self.end),
        };
        between(a.1 + (t - a.0) / (b.0 - a.0) * (b.1 - a.1), a.1, b.1)
    }
}

/// The rows between the point where a step begins and its `end`: the second one of a corner, and one
/// wherever a current turns. On each of them every current is on its own way, so its area is the
/// charge that it was found to have moved, and its line is the same whatever else is written down. All
/// else is what `known` has for it at that time, or goes straight.
fn lay(start: &Start, end: &Row, ways: &[Way], known: impl Fn(usize, f64) -> Option<f64>) -> Vec<Row> {
    let second = start.second.as_ref();
    let mut times: Vec<f64> = ways.iter().filter_map(|way| way.turn).map(|turn| turn.0).chain(second.map(|s| s.time)).collect();
    times.sort_by(f64::total_cmp);
    times.dedup();
    let row = |time: f64| {
        let after = second.filter(|s| s.time == time);
        let mut x = match after {
            Some(after) => after.x.clone(),
            None => {
                let line = |u: usize| Way { unknown: u, start: start.of(u), turn: None, end: (end.time, end.x[u]) }.at(time);
                (0..end.x.len()).map(|u| known(u, time).unwrap_or_else(|| line(u))).collect()
            }
        };
        for way in ways.iter().filter(|way| way.start.0 < time) {
            x[way.unknown] = way.at(time);
        }
        Row { time, x, mark: if after.is_some() { Mark::After } else { Mark::Within } }
    };
    times.into_iter().map(row).collect()
}

/// A look at what follows a corner, with a matrix of its own.
struct Beyond {
    reduced: Reduced,
    solver: Solver,
    rhs: Vec<f64>,
    waves: Vec<f64>,
    right: Vec<f64>,
    slope: Vec<f64>,
    moved: Vec<f64>,
    /// The rates just after the corner.
    rate: Vec<f64>,
}

impl Stepper {
    /// Keep the rows of the run from here on. These unknowns are `wanted`: the others ask for no
    /// rows of their own.
    pub fn keep_rows(&mut self, wanted: &[Unknown]) {
        let mut rows = Rows { wanted: vec![false; self.x1.len()], accounts: vec![Account::default(); self.sources.len()], ..Rows::default() };
        wanted.iter().for_each(|&u| rows.wanted[u as usize] = true);
        rows.waiting = Some(Row { time: self.time, x: self.committed().to_vec(), mark: Mark::Point });
        self.rows = Some(rows);
    }
    /// The rows that are complete and have not been handed out yet.
    pub fn take_rows(&mut self) -> Vec<Row> {
        self.rows.as_mut().map(|rows| std::mem::take(&mut rows.ready)).unwrap_or_default()
    }
    /// What there is to be written down after those, if the run ends here.
    pub fn last_rows(&self, core: &Core) -> Vec<Row> {
        let Some(Rows { waiting: Some(row), turned, jump, wanted, .. }) = &self.rows else { return Vec::new() };
        let mut last = jump.clone().unwrap_or_default();
        last.extend(turned.iter().flat_map(|open| self.close(core, open, row, wanted)));
        last.push(row.clone());
        last
    }
    /// The last committed point is taken back. A jump ended there or has settled there, and is to
    /// be crossed once more. The row where it begins has been handed out.
    pub(super) fn drop_row(&mut self) {
        self.source_tracker.rollback_checkpoint();
        if let Some(rows) = &mut self.rows {
            (rows.waiting, rows.jump) = (None, None);
        }
    }
    /// What [`Stepper::drop_row`] drops, to be given to [`Stepper::hold_rows`] if that was for nothing.
    pub(super) fn held_rows(&self) -> HeldRows {
        self.rows.as_ref().map_or_else(HeldRows::default, |rows| HeldRows { waiting: rows.waiting.clone(), jump: rows.jump.clone() })
    }
    pub(super) fn hold_rows(&mut self, held: HeldRows) {
        if let Some(rows) = &mut self.rows {
            (rows.waiting, rows.jump) = (held.waiting, held.jump);
        }
    }
    /// The same point again, at a later time of the same instant.
    pub(super) fn repeat_row(&mut self, core: &Core, time: f64) {
        let last = self.last_rows(core);
        if let Some(rows) = &mut self.rows {
            rows.turned = None;
            match &mut rows.jump {
                Some(jump) => *jump = last,
                None => rows.ready.extend(last),
            }
            rows.waiting = Some(Row { time, x: self.history.newest().to_vec(), mark: Mark::Point });
        }
    }

    /// The step `p` is about to be committed. That completes the row of the point where it
    /// begins, and its end becomes the row that waits. `turns`: a device has turned within it.
    pub(super) fn next_row(&mut self, core: &mut Core, p: &Proposal, turns: bool) {
        let Some(mut rows) = self.rows.take() else { return };
        if !p.settles {
            rows.ready.extend(rows.jump.take().into_iter().flatten());
        }
        match rows.waiting.take() {
            row if p.is_level() => self.level(core, p, row, &mut rows),
            Some(row)
                if self.draws
                    || self.fast_draws
                    || p.fast_burst
                    || p.drawn
                    || turns
                    || rows.turned.is_some() =>
            {
                rows.waiting = Some(self.complete(core, p, row, turns, &mut rows));
                self.rows = Some(rows);
                return;
            }
            // The rows of a run that is not drawn are its points.
            row => rows.ready.extend(row),
        }
        rows.waiting = Some(Row { time: p.time, x: self.x1.clone(), mark: Mark::Point });
        self.rows = Some(rows);
    }

    /// Hand out the row where the step `p` begins, and what is to be said of the way to its end.
    /// Returns the row of that end.
    fn complete(&mut self, core: &mut Core, p: &Proposal, row: Row, turns: bool, rows: &mut Rows) -> Row {
        let turned = rows.turned.take();
        let t = row.time;
        let first = self.history.len() < 2 && p.two_stages;
        let after = if first { self.just_after(core, p, rows) } else { None };
        let mean = self.means(core, p);
        rows.accounts.iter_mut().zip(&mean).for_each(|(account, mean)| account.flows(mean.value * (p.time - t)));
        let end = Row { time: p.time, x: self.x1.clone(), mark: Mark::Point };
        let mut start = Start { row, second: None };
        // The second row of the corner, if there is anything to be said by one.
        let gap = self.gap(t);
        match after {
            Some((x, _)) if turned.is_some() => start.row.x = x,
            Some((x, jumps)) if ROOM * gap < p.time - t => start.second = Some(After { time: t + gap, x, jumps }),
            _ => {}
        }
        let mut within = Vec::new();
        if !turns && p.drawn && p.points > 1 {
            within = self.smooth(core, p, &start, &end, &mean, rows);
        } else if !turns {
            within = self.abrupt(core, p, &mut start, &end, &mean, rows);
        }
        if let Some(open) = turned {
            rows.ready.extend(self.close(core, &open, &start.row, &rows.wanted));
        }
        rows.ready.push(start.row.clone());
        rows.ready.extend(within);
        rows.turned = turns.then_some(Open { start, mean });
        end
    }

    /// The `mean` of a current from the end of a corner on, where it is `first` after a part `used` of
    /// the step, if `left` is the rest.
    fn from_there(mean: f64, first: f64, used: f64, left: f64) -> f64 {
        mean + (mean - first) * used / left
    }

    /// The rows within a step in which something may have settled or jumped, as after a corner. For a
    /// current that has jumped there the step begins with the second row.
    fn abrupt(&self, core: &Core, p: &Proposal, start: &mut Start, end: &Row, mean: &[Mean], rows: &mut Rows) -> Vec<Row> {
        let t = start.row.time;
        // What the lines miss from the corner on, and from what is there just after it.
        let most = self.missed(core, p, &self.rate0);
        let after = start.second.is_some().then(|| rows.beyond.as_ref().map_or(most, |b| self.missed(core, p, &b.rate)));
        // Where no other place is known, the row stands where the first stage has ended.
        let place = if p.two_stages { (self.inner.time - t) / (p.time - t) } else { 0.5 };
        let mut turns = Vec::with_capacity(mean.len());
        for (k, mean) in mean.iter().enumerate() {
            let u = self.sources[k].0 as usize;
            if !rows.wanted[u] {
                turns.push(None);
                continue;
            }
            let ((from, first), last) = (start.of(u), end.x[u]);
            let (used, left) = (from - t, p.time - from);
            let mut second = start.second.as_mut().filter(|s| s.jumps[u]);
            let most = after.filter(|_| second.is_some()).unwrap_or(most);
            let (low, high) = self.seen(core, p, u, first);
            let mean = Stepper::from_there(mean.value, first, used, left).clamp(low, high);
            let sampled = p.two_stages && self.is_sampled(core, p, u);
            let turn = if sampled {
                self.turns_early(core, k, first, place).map(|early| {
                    // Charge behind what the lines would miss with it says when it was over.
                    let miss = mean - early.mean(first, last);
                    if self.is_missed(core, k, miss, BEHIND_IT * most, left) { Turn::between(first, last, mean, core.opt.reltol) } else { early }
                })
            } else {
                let layer = if p.two_stages { LAYER } else { LAYER_ENDS };
                self.turn(core, k, layer, first, last, mean)
            };
            turns.push(match (&mut second, turn) {
                // What settles so fast has settled at once. And the derivatives at a corner
                // say little if a device has its own one there.
                (Some(second), Some(turn)) if sampled || turn.place * left <= SOON * (p.time - t) => {
                    second.x[u] = 2.0 * mean - last;
                    None
                }
                (_, None) => {
                    let miss = mean - 0.5 * (first + last);
                    let tell = self.is_missed(core, k, miss, BEHIND_IT * most, left) && rows.accounts[k].misses(miss * left, core.opt.reltol);
                    tell.then(|| Turn::at(place, first, last, mean, core.opt.reltol))
                }
                (_, turn) => turn,
            });
        }
        let gap = self.gap(t);
        self.between(start, end, &turns, |u, t| {
            // The first of two stages has found all unknowns there.
            let known = p.two_stages && (t - self.inner.time).abs() <= 2.0 * gap;
            known.then(|| self.inner.x[u])
        })
    }

    /// The lowest and the highest value that a step without a past has met of an unknown, which was
    /// at `first` when it began. Where a device switches on the way, the mean that the charges
    /// lead to may lie beyond everything that has ever flowed.
    fn seen(&self, core: &Core, p: &Proposal, u: usize, first: f64) -> (f64, f64) {
        let last = self.x1[u];
        let undrawn = self.undrawn(core, p.drawn, u);
        let inner = if p.two_stages { self.inner.x[u] + self.uncorrected(core, self.inner.rest[u]) } else { undrawn };
        (first.min(last).min(undrawn).min(inner), first.max(last).max(undrawn).max(inner))
    }

    /// The rows within a step that goes on smoothly from what was before.
    fn smooth(&self, core: &Core, p: &Proposal, start: &Start, end: &Row, mean: &[Mean], rows: &mut Rows) -> Vec<Row> {
        let row = &start.row;
        let h = p.time - row.time;
        let most = self.missed(core, p, &self.rate0);
        let turn = |(k, (mean, account)): (usize, (&Mean, &mut Account))| {
            let u = self.sources[k].0 as usize;
            let (first, last, mean, most) = (row.x[u], end.x[u], mean.value, BEHIND_IT * greater(most, mean.smooth));
            let miss = mean - 0.5 * (first + last);
            if !(rows.wanted[u] && self.is_missed(core, k, miss, most, h) && account.misses(miss * h, core.opt.reltol)) {
                return None;
            }
            let jumps = first.min(last) <= mean && mean <= first.max(last) && self.jumps_within(u, p.time);
            Some(if jumps { Turn::between(first, last, mean, core.opt.reltol) } else { Turn::at(0.5, first, last, mean, core.opt.reltol) })
        };
        let turns: Vec<Option<Turn>> = mean.iter().zip(&mut rows.accounts).enumerate().map(turn).collect();
        let course = Course { points: p.points, two_stages: p.two_stages, drawn: p.drawn, end: p.time };
        self.between(start, end, &turns, |u, t| Some(self.midway(u, course, t)))
    }

    /// Whether what the lines miss of the current of the `k`th source over a time `h` is any charge.
    /// Something has to stand behind it: `most` of the current. And rounding moves none.
    fn is_missed(&self, core: &Core, k: usize, miss: f64, most: f64, h: f64) -> bool {
        let (u, nodes) = &self.sources[k];
        let rounded = |r: &Unknown| ROUNDED_CHARGE * core.eq.gross_charge(*r as usize, &self.x1, &self.values);
        let off = miss.abs();
        off <= most && off > core.eq.least[*u as usize] && off * h > nodes.iter().map(rounded).sum()
    }
    /// What the lines over the step `p` miss of the charge that has moved to the nodes, as a
    /// current. `rate` is how fast the charges move at its beginning.
    fn missed(&self, core: &Core, p: &Proposal, rate: &[f64]) -> f64 {
        let h = p.time - self.from();
        core.eq.nodes().map(|u| ((self.q1[u] - self.q0[u]) / h - 0.5 * (rate[u] + self.rate1[u])).abs()).sum()
    }

    /// The slopes of an unknown at both ends of the drawn step that ends at the time `end`, and that
    /// of the line between them. Nothing if the step before was not drawn.
    fn slopes(&self, u: usize, end: f64) -> Option<[f64; 3]> {
        let line = (self.x1[u] - self.history.newest()[u]) / (end - self.from());
        let d = self.drawing.as_ref().filter(|_| self.slopes_known)?;
        Some([self.slope0[u], line, d.slope[u]])
    }
    /// Whether an unknown bends the same way at both ends of such a step and by about as much. One
    /// that settles does, one that jumps on the way bends first one way and then the other.
    fn bends_evenly(&self, u: usize, end: f64) -> bool {
        self.slopes(u, end).is_some_and(|[from, line, to]| {
            let (first, last) = (3.0 * line - 2.0 * from - to, from + 2.0 * to - 3.0 * line);
            first * last > 0.0 && greater(first.abs(), last.abs()) <= UNEVEN * first.abs().min(last.abs())
        })
    }
    /// What the line over a step with a past may miss of the current `u` of a source without any
    /// charge at the nodes, as where a transistor has gain, or a coil its flux. The current has to
    /// say so itself: it bends evenly, and its last three points up to the undrawn `end` say what
    /// the method does, `more`.
    fn smoothly(&self, u: usize, time: f64, end: f64, more: f64) -> f64 {
        let h = time - self.from();
        let miss = h * h / 12.0 * self.bend(u, h, end);
        let same = more * miss > 0.0 && greater(more.abs(), miss.abs()) <= SAME * more.abs().min(miss.abs());
        if same && self.bends_evenly(u, time) { SMOOTHLY * miss.abs() } else { 0.0 }
    }
    /// The `mean` of an unknown over such a step. If it goes one way all the time that lies between
    /// both ends. What the charges lead to does not where a device opens within the step.
    fn one_way(&self, u: usize, mean: f64) -> f64 {
        let (first, last) = (self.history.newest()[u], self.x1[u]);
        let back = |slope: f64| slope != 0.0 && slope * (last - first) <= 0.0;
        let from = if self.slopes_known { self.slope0[u] } else { 0.0 };
        let turns = back(from) || self.drawing.as_ref().is_some_and(|d| back(d.slope[u]));
        if turns { mean } else { mean.clamp(first.min(last), first.max(last)) }
    }
    /// Whether an unknown changes on the way through a smooth step by more than what it does at
    /// both ends of it leads to.
    fn jumps_within(&self, u: usize, end: f64) -> bool {
        self.slopes(u, end).is_some_and(|[from, line, to]| greater(from * line.signum(), to * line.signum()) < JUMPED * line.abs())
    }
    /// The value of an unknown at the time `t` within a smooth step. Where its slopes at both ends
    /// tell different stories, a device has turned, and nothing is claimed beyond the two ends.
    fn midway(&self, u: usize, step: Course, t: f64) -> f64 {
        let (a, b) = (self.history.newest()[u], self.x1[u]);
        let x = self.within(u, step, t);
        if self.bends_evenly(u, step.end) { x } else { x.clamp(a.min(b), a.max(b)) }
    }

    /// The same where the step `p` crosses a jump or lets it settle. Its currents are the same all the
    /// way. Where a line from what flowed before would miss some of the charge, one more row right
    /// after the beginning holds it. What flows in a jump is no measure for what
    /// flows after it, so it is on no account. A jump that is crossed once more has no `row` left
    /// to hand out where it begins.
    fn level(&self, core: &Core, p: &Proposal, row: Option<Row>, rows: &mut Rows) {
        let again = row.is_none();
        let row = row.unwrap_or_else(|| Row { time: self.from(), x: self.history.newest().to_vec(), mark: Mark::Point });
        // The row may repeat a point a little later, and the lines hold what flows until then.
        let (h, late) = (p.time - row.time, row.time - self.from());
        let place = self.gap(row.time) / h;
        let turn = |(k, mean): (usize, &Mean)| {
            let u = self.sources[k].0 as usize;
            let (first, last) = (row.x[u], self.x1[u]);
            let mean = mean.value + (mean.value - first) * late / h;
            let misses = (self.draws || self.can_fast_draw) && rows.wanted[u] && self.is_missed(core, k, mean - 0.5 * (first + last), f64::INFINITY, h);
            misses.then(|| Turn { place, value: 2.0 * mean - place * first - (1.0 - place) * last })
        };
        let turns: Vec<Option<Turn>> = self.means(core, p).iter().enumerate().map(turn).collect();
        let (start, end) = (Start { row, second: None }, Row { time: p.time, x: self.x1.clone(), mark: Mark::Point });
        let level = self.between(&start, &end, &turns, |u, _| Some(start.row.x[u]));
        let row = start.row;
        if let Some(open) = rows.turned.take() {
            rows.ready.extend(self.close(core, &open, &row, &rows.wanted));
        }
        let jump = rows.jump.get_or_insert_default();
        if p.settles {
            jump.push(row);
        } else if !again {
            rows.ready.push(row);
        }
        jump.extend(level);
    }

    /// The shortest time that two rows at `t` may be apart.
    fn gap(&self, t: f64) -> f64 {
        if t == 0.0 { self.instant(0.0) } else { (t + t.abs() * f64::EPSILON) - t }
    }

    /// The last correction, which is known and not in the solution. With it that is next to exact.
    /// The solution of linear equations has none left.
    fn uncorrected(&self, core: &Core, rest: f64) -> f64 {
        if core.eq.sys.batches.is_empty() { 0.0 } else { rest }
    }
    /// The solution that the present attempt had found before it was drawn.
    fn undrawn(&self, core: &Core, drawn: bool, u: usize) -> f64 {
        let d = self.drawing.as_ref().filter(|_| drawn);
        self.x1[u] + self.uncorrected(core, self.dx[u]) - d.map_or(0.0, |d| d.moved[u] - d.over[u])
    }

    /// The mean current of each source over the step `p`. This is where its charge comes from.
    ///
    /// The drawing has a part in it that is as good as the slopes are, and where next to no charge
    /// is involved these may be those of a device that has just turned. But no more can have flowed
    /// than the charge that was moved, if the current is not a smooth one.
    fn means(&self, core: &Core, p: &Proposal) -> Vec<Mean> {
        let past = p.points > 1;
        let ends = past || self.history.len() > 1 && !p.two_stages && !p.is_level();
        let h = p.time - self.from();
        let most = if p.drawn { self.drawn_charge(&core.eq) } else { 0.0 };
        let each = self.sources.iter().map(|(u, _)| {
            let u = *u as usize;
            let end = self.undrawn(core, p.drawn, u);
            let mean = if p.crossing.is_some() {
                self.x1[u]
            } else if ends {
                // The trapezoidal rule takes the mean of both ends.
                0.5 * (self.history.newest()[u] + end)
            } else if p.two_stages {
                let inner = self.inner.x[u] + self.uncorrected(core, self.inner.rest[u]);
                (1.0 - 0.5 * GAMMA) * inner + 0.5 * GAMMA * end
            } else {
                end
            };
            if !p.drawn {
                return Mean { value: mean, smooth: 0.0 };
            }
            let more = self.drawn_more(u, past, h, mean, end);
            let smooth = if past { self.smoothly(u, p.time, end, more) } else { 0.0 };
            let most = greater(most, smooth);
            let value = mean + more.clamp(-most, most);
            Mean { value: if past { self.one_way(u, value) } else { value }, smooth }
        });
        each.collect()
    }

    /// Whether the two stages have only met the current `u` of a source at two moments. Where it
    /// moves charge that settles, they have found the charge, and the current at their end is one
    /// of the other sign before it is drawn. One that no charge needs is what it is. That of a diode
    /// which lets go of a capacitor fades so slowly that it passes for one of these, too.
    fn is_sampled(&self, core: &Core, p: &Proposal, u: usize) -> bool {
        (self.undrawn(core, p.drawn, u) - self.x1[u]).abs() <= SAMPLED * (self.inner.x[u] - self.x1[u]).abs()
    }
    /// The turn of such a current between its `start` and the first of the two moments, at this `place`.
    /// Nobody knows more of it than that it was over then.
    fn turns_early(&self, core: &Core, k: usize, start: f64, place: f64) -> Option<Turn> {
        let u = self.sources[k].0 as usize;
        let (value, end) = (self.inner.x[u], self.x1[u]);
        let way = (end - start).abs();
        let turns = (end - value).abs() <= LAYER * way && self.matters(core, k, way, greater(start.abs(), end.abs()));
        turns.then_some(Turn { place, value })
    }

    /// Whether the current of the `k`th source, about as large as `size`, is off by more than its
    /// tolerance if it is off by this. One that has been a thousand times larger still moves its
    /// charge, so its size is what it is here.
    fn matters(&self, core: &Core, k: usize, off: f64, size: f64) -> bool {
        let (u, nodes) = &self.sources[k];
        let over = |size: f64| off > core.opt.reltol * size + core.eq.least[*u as usize];
        over(size) && over(self.through(core, nodes))
    }

    /// Where the current of the `k`th source turns that goes from `first` to `last`, if a line
    /// between them misses its `mean`, which stands for the charge that has flowed.
    fn turn(&self, core: &Core, k: usize, layer: f64, first: f64, last: f64, mean: f64) -> Option<Turn> {
        let off = (mean - 0.5 * (first + last)).abs();
        let size = greater(greater(first.abs(), last.abs()), mean.abs());
        (off > layer * (last - first).abs() && self.matters(core, k, off, size)).then(|| Turn::between(first, last, mean, core.opt.reltol))
    }

    /// The rows of a step in which a device has turned, now that its end is known. The method has
    /// led something smooth through it, so its mean says when the device has turned, and that
    /// only as far as it lies between the currents before and after.
    fn close(&self, core: &Core, open: &Open, end: &Row, wanted: &[bool]) -> Vec<Row> {
        let turn = |(k, mean): (usize, &Mean)| {
            let u = self.sources[k].0 as usize;
            let ((from, first), last) = (open.start.of(u), end.x[u]);
            let mean = Stepper::from_there(mean.value, first, from - open.start.row.time, end.time - from);
            if wanted[u] { self.turn(core, k, LAYER_ENDS, first, last, between(mean, first, last)) } else { None }
        };
        let turns: Vec<Option<Turn>> = open.mean.iter().enumerate().map(turn).collect();
        self.between(&open.start, end, &turns, |_, _| None)
    }

    /// The rows between the point where a step begins and its `end`. See [`lay`].
    fn between(&self, start: &Start, end: &Row, turns: &[Option<Turn>], known: impl Fn(usize, f64) -> Option<f64>) -> Vec<Row> {
        let ways: Vec<Way> = self.sources.iter().zip(turns).map(|((u, _), turn)| Way::new(start, end, *u as usize, *turn, |t| self.gap(t))).collect();
        lay(start, end, &ways, known)
    }

    /// All unknowns just after the corner at the last committed point, now that the first step
    /// `p` from there, of two stages, has been found. Nothing if none of those that are wanted
    /// is another than it was. With them, which unknowns are others than they were.
    fn just_after(&mut self, core: &mut Core, p: &Proposal, rows: &mut Rows) -> Option<(Vec<f64>, Vec<bool>)> {
        let first = self.look_beyond(core, p.time - self.from(), &mut rows.beyond)?;
        let mut x = self.history.newest().to_vec();
        let mut jumps = vec![false; x.len()];
        for u in (1..x.len()).filter(|&u| self.counts[u] > 0.0) {
            let within = core.opt.reltol * greater(self.size[u], self.x1[u].abs()) + core.eq.least[u];
            jumps[u] = (first[u] - x[u]).abs() > within;
        }
        for (u, nodes) in &self.sources {
            let u = *u as usize;
            let own = greater(greater(x[u].abs(), first[u].abs()), self.x1[u].abs());
            let within = core.opt.reltol * greater(own, self.through(core, nodes)) + core.eq.least[u];
            jumps[u] = (first[u] - x[u]).abs() > within;
        }
        for u in (0..x.len()).filter(|&u| jumps[u]) {
            x[u] = first[u];
        }
        let asked = jumps.iter().zip(&rows.wanted).any(|(jumps, wanted)| *jumps && *wanted);
        asked.then_some((x, jumps))
    }

    /// The same from an implicit step so short that no smooth wave moves in it, drawn like the
    /// end of any other: see [`super::drawn`]. `first` is the length of the first step.
    fn look_beyond(&mut self, core: &mut Core, first: f64, beyond: &mut Option<Box<Beyond>>) -> Option<Vec<f64>> {
        let t = self.from();
        let beyond = beyond.get_or_insert_with(|| Box::new(Beyond::new(core)));
        core.drive.slopes(t, self.instant(t), true, &mut beyond.waves);
        if self.acts_by_itself {
            let mut beside = self.beside.take().unwrap_or_else(|| Box::new(core.eq.values()));
            beside.memory.copy_from_slice(&self.values.memory);
            let (x, now) = (self.history.newest(), &mut beyond.right);
            // Where a run begins, nothing has been evaluated yet with what is there now.
            look_aside(core, x, &self.drive0, t, &mut beside);
            now.copy_from_slice(&beside.current);
            add_slopes(core, x, &self.drive0, now, t, LOOK_BACK * first, &mut beside, &mut beyond.waves);
            self.beside = Some(beside);
        }
        // The derivatives at the corner are still there.
        let written = self.written;
        if written {
            std::mem::swap(&mut self.values.slopes, &mut self.slopes_kept);
        }
        let length = 0.5 * GAMMA * first * SOON;
        let found = beyond.look(core, &mut self.values, length, &self.rate0);
        if written {
            std::mem::swap(&mut self.values.slopes, &mut self.slopes_kept);
        }
        found.then(|| self.history.newest().iter().zip(&beyond.moved).map(|(x, z)| x + z).collect())
    }
}

impl Beyond {
    fn new(core: &Core) -> Beyond {
        let zero = || vec![0.0; core.eq.len()];
        let reduced = Reduced::new(&core.eq);
        Beyond {
            solver: Solver::new(&reduced.pattern),
            rhs: vec![0.0; reduced.unknown.len()],
            reduced,
            waves: zero(),
            right: zero(),
            slope: zero(),
            moved: zero(),
            rate: zero(),
        }
    }
    /// Where the unknowns go at once from a point with the given rates. Returns whether there is
    /// a finite answer.
    fn look(&mut self, core: &mut Core, values: &mut Values, length: f64, rate: &[f64]) -> bool {
        core.stats.factorizations += 1;
        core.stats.factorizations_for[FactorFor::After as usize] += 1;
        let Beyond { reduced, solver, rhs, waves, right, slope, moved, rate: after } = self;
        if !reduced.matrix(&core.eq, values, 1.0 / length, &mut solver.a, &mut core.pool) || solver.factor(&reduced.pattern).is_err() {
            return false;
        }
        for (right, (rate, wave)) in right.iter_mut().zip(rate.iter().zip(waves.iter())) {
            *right = rate / length - wave;
        }
        core.stats.solves_for[SolveFor::After as usize] += 1;
        if !solve_with(core, reduced, solver, rhs, right, slope) {
            return false;
        }
        core.eq.store(values, slope, right, &mut core.pool);
        for (right, rate) in right.iter_mut().zip(rate) {
            *right = rate - *right;
        }
        core.stats.solves_for[SolveFor::After as usize] += 1;
        if !solve_with(core, reduced, solver, rhs, right, moved) || !is_known(core, reduced, solver, right, moved) {
            return false;
        }
        // The rates of the state there: those of the slopes, and what the movement has brought.
        core.eq.store(values, moved, after, &mut core.pool);
        for (after, (rate, right)) in after.iter_mut().zip(rate.iter().zip(right.iter())) {
            *after = *after / length + rate - right;
        }
        true
    }
}

/// Whether what `moved` answers is more than rounding. With a coupling of exactly 1 the matrix of so
/// short a step is singular but for what the coils drown, and the answer to nothing may be 1e15 V. Then
/// the terms of an equation cancel, and rounding leaves more of them than what has been asked.
fn is_known(core: &mut Core, reduced: &mut Reduced, solver: &Solver, right: &[f64], moved: &[f64]) -> bool {
    let (mut asked, mut terms) = (vec![0.0; reduced.unknown.len()], vec![0.0; reduced.unknown.len()]);
    reduced.reduce(&core.eq, right, &mut asked, &mut core.pool);
    for (col, &u) in reduced.unknown.iter().enumerate() {
        for k in reduced.pattern.col(col) {
            terms[reduced.pattern.row_idx()[k] as usize] += (solver.a[k] * reduced.counted(moved, col, u)).abs();
        }
    }
    let most = |of: &[f64]| of.iter().fold(0.0, |m, x| greater(x.abs(), m));
    f64::EPSILON * most(&terms) <= DROWNED * most(&asked)
}

#[cfg(test)]
mod tests {
    use super::{lay, After, Mark, Row, Start, Turn, Way};

    /// Numbers from 0 to 1 that are the same everywhere.
    struct Dice(u64);
    impl Dice {
        fn roll(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
        /// Often near one of the ends, down to 1e-18 from it, or on it.
        fn place(&mut self) -> f64 {
            let (near, kind) = (10f64.powf(-18.0 * self.roll()), self.roll());
            match kind {
                k if k < 0.35 => near,
                k if k < 0.7 => 1.0 - near,
                k if k < 0.75 => 0.0,
                k if k < 0.8 => 1.0,
                _ => self.roll(),
            }
        }
    }
    fn gap(t: f64) -> f64 {
        if t == 0.0 { 1e-21 } else { (t + t.abs() * f64::EPSILON) - t }
    }
    fn at(rows: &[(f64, f64)], t: f64) -> f64 {
        let k = rows.partition_point(|r| r.0 < t);
        if rows[k].0 == t {
            return rows[k].1;
        }
        let (a, b) = (rows[k - 1], rows[k]);
        a.1 + (t - a.0) / (b.0 - a.0) * (b.1 - a.1)
    }

    /// Steps with up to 40 currents that turn anywhere, many of them near one another and near the ends.
    /// The lines of each hold its own charge and stay between the values that it may have, and they are
    /// the same as if it were alone.
    #[test]
    fn a_current_has_the_same_line_and_charge_whatever_else_is_written_down() {
        let mut dice = Dice(1);
        let mut turned = 0;
        for n in 0..4000 {
            let count = 1 + (40.0 * dice.roll()) as usize;
            let t = [0.0, 1e-9, 0.9999999999999999, 3.0][n % 4];
            // Steps down to a few roundings of the time.
            let least = (if t == 0.0 { 1e-15 } else { t * 1e-14f64 }).log10();
            let h = 10f64.powf(least + (t.max(1e-9).log10() - least) * dice.roll());
            let values = |dice: &mut Dice| -> Vec<f64> { (0..count).map(|_| if dice.roll() < 0.1 { 0.0 } else { 2.0 * dice.roll() - 1.0 }).collect() };
            let point = |time: f64, x: Vec<f64>| Row { time, x, mark: Mark::Point };
            let (x, after, end) = (values(&mut dice), values(&mut dice), point(t + h, values(&mut dice)));
            let jumps: Vec<bool> = (0..count).map(|_| dice.roll() < 0.5).collect();
            let after: Vec<f64> = (0..count).map(|u| if jumps[u] { after[u] } else { x[u] }).collect();
            let second = (n % 3 == 0 && h > 64.0 * gap(t)).then(|| After { time: t + gap(t), x: after, jumps });
            let start = Start { row: point(t, x), second };
            let (shared, reltol) = (dice.place(), [1e-2, 1e-3, 1e-4, 1e-6][n / 4 % 4]);
            let turns: Vec<Option<Turn>> = (0..count)
                .map(|u| {
                    let (first, last) = (start.of(u).1, end.x[u]);
                    let near = (shared * (1.0 + 0.1 * (dice.roll() - 0.5))).min(1.0);
                    let share = if dice.roll() < 0.5 { near } else { dice.place() };
                    match dice.roll() {
                        k if k < 0.1 || first == last => None,
                        k if k < 0.8 => Some(Turn::between(first, last, last + share * (first - last), reltol)),
                        k if k < 0.9 => Some(Turn::at(0.5, first, last, last + 3.0 * (dice.roll() - 0.5) * (first - last), reltol)),
                        _ => Some(Turn { place: shared, value: 2.0 * dice.roll() - 1.0 }),
                    }
                })
                .collect();
            let way = |u: usize| Way::new(&start, &end, u, turns[u], gap);
            let ways: Vec<Way> = (0..count).map(way).collect();
            let all = lay(&start, &end, &ways, |_, _| None);
            let times: Vec<f64> = [t].into_iter().chain(all.iter().map(|r| r.time)).chain([t + h]).collect();
            assert!(times.windows(2).all(|w| w[0] < w[1]), "step {n}: {times:?}");
            for u in 0..count {
                let line = |rows: &[Row]| -> Vec<(f64, f64)> { [&start.row].into_iter().chain(rows).chain([&end]).map(|r| (r.time, r.x[u])).collect() };
                let (alone, with) = (line(&lay(&start, &end, &[way(u)], |_, _| None)), line(&all));
                let ((from, first), last) = (start.of(u), end.x[u]);
                let largest = with.iter().fold(0.0f64, |m, r| m.max(r.1.abs()));
                // Between any two rows the time is rounded, and so is the place of a value on a line.
                let rounded = 8.0 * f64::EPSILON * largest;
                for (k, r) in with.iter().enumerate() {
                    // On the line of another its value has the rounding of the time as an error.
                    let steep = if k == 0 { 0.0 } else { (r.1 - with[k - 1].1).abs() / (r.0 - with[k - 1].0) * gap(r.0) };
                    assert!((at(&alone, r.0) - r.1).abs() <= rounded + steep, "step {n}, current {u}: {} alone, {} with others", at(&alone, r.0), r.1);
                }
                let Some(turn) = turns[u] else { continue };
                turned += 1;
                let (low, high) = (first.min(last).min(turn.value), first.max(last).max(turn.value));
                let kept = (first.min(last)..=first.max(last)).contains(&turn.value);
                let beyond = if kept { 0.0 } else { 2.0 * gap(t).max(gap(t + h)) / (t + h - from) * (first - last).abs() };
                assert!(with.iter().filter(|r| r.0 >= from).all(|r| low - beyond - rounded <= r.1 && r.1 <= high + beyond + rounded), "step {n}, current {u} leaves {low} to {high}: {with:?}");
                let area: f64 = with.windows(2).filter(|w| w[0].0 >= from).map(|w| 0.5 * (w[1].0 - w[0].0) * (w[0].1 + w[1].1)).sum();
                let off = area - turn.mean(first, last) * (t + h - from);
                // No row can be nearer to an end than this. Only a value that has to stay between the ends pays for it.
                let near = if kept { gap(t).max(gap(t + h)) * (first - last).abs() } else { 0.0 };
                assert!(off.abs() <= near + 16.0 * f64::EPSILON * largest * h, "step {n}, current {u}: {off:e} of {area:e} are missing");
            }
        }
        assert!(turned > 50000, "{turned}");
    }

    /// Places that are close together are one, on the side where the current stays between its ends.
    #[test]
    fn a_place_is_on_the_grid_near_to_where_it_was() {
        let mut dice = Dice(2);
        for _ in 0..100000 {
            let place = dice.place();
            for (on, reltol) in [(false, 1e-2), (true, 1e-2), (false, 1e-4), (true, 1e-4)] {
                let grid = super::on_grid(place, on, reltol);
                assert!((0.0..=1.0).contains(&grid) && if on { grid >= place } else { grid <= place }, "{place} to {grid}");
                assert!((grid - place).abs() <= 4.0 * reltol * place.min(1.0 - place), "{place} to {grid}");
                assert_eq!(super::on_grid(grid, on, reltol), grid);
            }
        }
        assert_eq!(super::on_grid(0.500, false, 1e-2), super::on_grid(0.505, false, 1e-2));
    }

    /// The lines from the first value by way of the turn to the last one have the mean, and as
    /// long as the mean is between the two, one of them holds up to the turn or from there on, but
    /// for what the grid of the places takes.
    #[test]
    fn a_turn_says_what_has_flowed() {
        for (first, last) in [(0.0, 1.0), (3.0, -2.0)] {
            for share in [-3.0, -0.2, 0.0, 0.1, 0.4, 0.5, 0.7, 1.0, 2.0] {
                let mean = last + share * (first - last);
                let Turn { place, value } = Turn::between(first, last, mean, 1e-2);
                let area = 0.5 * place * (first + value) + 0.5 * (1.0 - place) * (value + last);
                assert!((area - mean).abs() < 1e-12, "{share}: {area} is not {mean}");
                let near = (value - first).abs().min((value - last).abs());
                let grid = 0.04 * place.min(1.0 - place) * (first - last).abs();
                assert!(near <= grid + 1e-12 || !(0.0..=1.0).contains(&share), "{share}: {value} at {place}");
                assert!((first.min(last)..=first.max(last)).contains(&value) || !(0.0..=1.0).contains(&share), "{share}: {value} at {place}");
            }
        }
    }

    /// A diode that opens at the end of a step has nothing before, whatever the mean says.
    #[test]
    fn nothing_flows_the_wrong_way_before_the_end() {
        let turn = Turn::between(0.0, 1.0, -0.1, 1e-3);
        assert_eq!((turn.place, turn.value), (1.0, 0.0));
    }
}
