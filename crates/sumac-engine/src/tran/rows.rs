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
use crate::Core;
use sumac_device::Unknown;

// No result hangs on the exact value of what follows. The settings of tests/families come out the
// same with SOON 1e-2, ROOM 1, LAYER_ENDS 0.12, ALIKE 0.1, BEHIND_IT 4, JUMPED 0.25, UNEVEN 10 and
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
/// Currents that turn at places closer together than this part of the way there share a row. With
/// 0.002 one of `capjump` in tests/families is 0.4 % of its peak off at such a row.
const ALIKE: f64 = 0.02;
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

/// What a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

/// A step from a row that has been handed out to the one that waits.
struct Open {
    from: Row,
    mean: Vec<Mean>,
}

/// What is there at both ends of a step.
struct Ends {
    row: Row,
    /// The second row of a corner where the step begins.
    second: Option<Row>,
    end: Row,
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
    /// become the last value, or where it ceases to be the first one.
    fn between(first: f64, last: f64, mean: f64) -> Turn {
        // 0 if the last value holds all the way, 1 if the first one does.
        let share = (mean - last) / (first - last);
        let place = if !(-0.25..=1.25).contains(&share) {
            0.5
        } else if share < 0.5 {
            greater(2.0 * share, 0.0)
        } else if share <= 1.0 {
            2.0 * share - 1.0
        } else {
            // More than the first value all the way is an error of the mean. What it says too much
            // would stand right before the end, where the current of a diode that is about to
            // open would have the wrong sign.
            return Turn { place: 1.0, value: first };
        };
        Turn { place, value: 2.0 * mean - last - place * (first - last) }
    }
    /// The mean of a current that goes from `first` to `last` and turns like this.
    fn mean(self, first: f64, last: f64) -> f64 {
        0.5 * (self.place * first + self.value + (1.0 - self.place) * last)
    }
    /// One at this `place`. Where that would lead beyond both values and the mean lies between
    /// them, the current has settled or jumped on the way and turns elsewhere.
    fn at(place: f64, first: f64, last: f64, mean: f64) -> Turn {
        let value = 2.0 * mean - place * first - (1.0 - place) * last;
        let within = |x: f64| first.min(last) <= x && x <= first.max(last);
        if within(value) || !within(mean) { Turn { place, value } } else { Turn::between(first, last, mean) }
    }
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
        if let Some(rows) = &mut self.rows {
            (rows.waiting, rows.jump) = (None, None);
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
            Some(row) if self.draws => self.complete(core, p, row, turns, &mut rows),
            // The rows of a run that is not drawn are its points.
            row => rows.ready.extend(row),
        }
        rows.waiting = Some(Row { time: p.time, x: self.x1.clone(), mark: Mark::Point });
        self.rows = Some(rows);
    }

    /// Hand out the row where the step `p` begins, and what is to be said of the way to its end.
    fn complete(&mut self, core: &mut Core, p: &Proposal, row: Row, turns: bool, rows: &mut Rows) {
        let turned = rows.turned.take();
        let t = row.time;
        let first = self.history.len() < 2 && p.two_stages;
        let after = if first { self.just_after(core, p, rows) } else { None };
        let mut mean = self.means(core, p);
        rows.accounts.iter_mut().zip(&mean).for_each(|(account, mean)| account.flows(mean.value * (p.time - t)));
        let end = Row { time: p.time, x: self.x1.clone(), mark: Mark::Point };
        let mut ends = Ends { row, second: None, end };
        // The second row of the corner, if there is anything to be said by one.
        let gap = self.gap(t);
        match after {
            Some(x) if turned.is_some() => ends.row.x = x,
            Some(x) if ROOM * gap < p.time - t => ends.second = Some(Row { time: t + gap, x, mark: Mark::After }),
            _ => {}
        }
        let mut between = Vec::new();
        if !turns && p.drawn && p.points > 1 {
            between = self.smooth(core, p, &ends, &mean, rows);
        } else if !turns {
            between = self.abrupt(core, p, &mut ends, &mut mean, rows);
        }
        let Ends { row, second, end: _ } = ends;
        if let Some(open) = turned {
            rows.ready.extend(self.close(core, &open, &row, &rows.wanted));
        }
        rows.turned = turns.then(|| Open { from: second.clone().unwrap_or_else(|| row.clone()), mean });
        rows.ready.push(row);
        rows.ready.extend(second);
        rows.ready.extend(between);
    }

    /// The rows within a step in which something may have settled or jumped, as after a corner.
    /// If that has a second row the step begins there, and the `mean` currents become those from
    /// there on.
    fn abrupt(&self, core: &Core, p: &Proposal, ends: &mut Ends, mean: &mut [Mean], rows: &mut Rows) -> Vec<Row> {
        let Ends { row, second, end } = ends;
        let from = second.as_ref().map_or(row.time, |s| s.time);
        let (used, left) = (from - row.time, p.time - from);
        let rate = rows.beyond.as_ref().filter(|_| second.is_some()).map_or(&self.rate0, |b| &b.rate);
        let most = self.missed(core, p, rate);
        // Where no other place is known, the row stands where the first stage has ended.
        let place = if p.two_stages { (self.inner.time - from) / left } else { 0.5 };
        let mut way = Vec::with_capacity(mean.len());
        for (k, mean) in mean.iter_mut().enumerate() {
            let u = self.sources[k].0 as usize;
            if !rows.wanted[u] {
                way.push(None);
                continue;
            }
            let (first, last) = (second.as_ref().map_or(row.x[u], |s| s.x[u]), end.x[u]);
            let (low, high) = self.seen(core, p, u, first);
            mean.value = (mean.value + (mean.value - first) * used / left).clamp(low, high);
            let sampled = p.two_stages && self.is_sampled(core, p, u);
            let turn = if sampled {
                self.turns_early(core, p, k, first, from).map(|early| {
                    // Charge behind what the lines would miss with it says when it was over.
                    let miss = mean.value - early.mean(first, last);
                    if self.is_missed(core, k, miss, BEHIND_IT * most, left) { Turn::between(first, last, mean.value) } else { early }
                })
            } else {
                let layer = if p.two_stages { LAYER } else { LAYER_ENDS };
                self.turn(core, k, layer, first, last, mean.value)
            };
            way.push(match (&mut *second, turn) {
                // What settles so fast has settled at once. And the derivatives at a corner
                // say little if a device has its own one there.
                (Some(second), Some(turn)) if sampled || turn.place * left <= SOON * (p.time - row.time) => {
                    second.x[u] = 2.0 * mean.value - last;
                    None
                }
                (_, None) => {
                    let miss = mean.value - 0.5 * (first + last);
                    let tell = self.is_missed(core, k, miss, BEHIND_IT * most, left) && rows.accounts[k].misses(miss * left, core.opt.reltol);
                    tell.then(|| Turn::at(place, first, last, mean.value))
                }
                (_, turn) => turn,
            });
        }
        let start = second.as_ref().unwrap_or(row);
        let gap = self.gap(start.time);
        self.between(start, end, &way, |u, t| {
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
    fn smooth(&self, core: &Core, p: &Proposal, ends: &Ends, mean: &[Mean], rows: &mut Rows) -> Vec<Row> {
        let Ends { row, end, .. } = ends;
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
            Some(if jumps { Turn::between(first, last, mean) } else { Turn::at(0.5, first, last, mean) })
        };
        let way: Vec<Option<Turn>> = mean.iter().zip(&mut rows.accounts).enumerate().map(turn).collect();
        let course = Course { points: p.points, two_stages: p.two_stages, drawn: p.drawn, end: p.time };
        self.between(row, end, &way, |u, t| Some(self.midway(u, course, t)))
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
    /// after the beginning holds it, for all sources. What flows in a jump is no measure for what
    /// flows after it, so it is on no account. A jump that is crossed once more has no `row` left
    /// to hand out where it begins.
    fn level(&self, core: &Core, p: &Proposal, row: Option<Row>, rows: &mut Rows) {
        let again = row.is_none();
        let row = row.unwrap_or_else(|| Row { time: self.from(), x: self.history.newest().to_vec(), mark: Mark::Point });
        // The row may repeat a point a little later, and the lines hold what flows until then.
        let (h, late) = (p.time - row.time, row.time - self.from());
        let place = self.gap(row.time) / h;
        let mut misses = false;
        let turn = |(k, mean): (usize, &Mean)| {
            let u = self.sources[k].0 as usize;
            let (first, last) = (row.x[u], self.x1[u]);
            let mean = mean.value + (mean.value - first) * late / h;
            misses |= self.draws && rows.wanted[u] && self.is_missed(core, k, mean - 0.5 * (first + last), f64::INFINITY, h);
            Some(Turn { place, value: 2.0 * mean - place * first - (1.0 - place) * last })
        };
        let way: Vec<Option<Turn>> = self.means(core, p).iter().enumerate().map(turn).collect();
        let mut level = Vec::new();
        if misses {
            level = self.between(&row, &Row { time: p.time, x: self.x1.clone(), mark: Mark::Point }, &way, |u, _| Some(row.x[u]));
        }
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
    /// The turn of such a current between its `start` at the time `from` and the first of the two
    /// moments. Nobody knows more of it than that it was over then.
    fn turns_early(&self, core: &Core, p: &Proposal, k: usize, start: f64, from: f64) -> Option<Turn> {
        let u = self.sources[k].0 as usize;
        let (value, end) = (self.inner.x[u], self.x1[u]);
        let way = (end - start).abs();
        let turns = (end - value).abs() <= LAYER * way && self.matters(core, k, way, greater(start.abs(), end.abs()));
        turns.then(|| Turn { place: (self.inner.time - from) / (p.time - from), value })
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
        (off > layer * (last - first).abs() && self.matters(core, k, off, size)).then(|| Turn::between(first, last, mean))
    }

    /// The rows of a step in which a device has turned, now that its end is known. The method has
    /// led something smooth through it, so its mean says when the device has turned, and that
    /// only as far as it lies between the currents before and after.
    fn close(&self, core: &Core, open: &Open, end: &Row, wanted: &[bool]) -> Vec<Row> {
        let turn = |(k, mean): (usize, &Mean)| {
            let u = self.sources[k].0 as usize;
            let (first, last) = (open.from.x[u], end.x[u]);
            let mean = mean.value.clamp(first.min(last), first.max(last));
            if wanted[u] { self.turn(core, k, LAYER_ENDS, first, last, mean) } else { None }
        };
        let way: Vec<Option<Turn>> = open.mean.iter().enumerate().map(turn).collect();
        self.between(&open.from, end, &way, |_, _| None)
    }

    /// The rows between `a` and `b` where currents turn on this way. All else is what `known` has
    /// for it at that time, or goes straight.
    fn between(&self, a: &Row, b: &Row, way: &[Option<Turn>], known: impl Fn(usize, f64) -> Option<f64>) -> Vec<Row> {
        let mut places: Vec<f64> = way.iter().flatten().map(|turn| turn.place).collect();
        places.sort_by(f64::total_cmp);
        places.dedup_by(|b, a| *b - *a <= ALIKE * a.min(1.0 - *a));
        let (length, gap) = (b.time - a.time, self.gap(a.time));
        let rows = places.iter().map(|place| {
            let time = (a.time + place * length).max(a.time + gap).min(b.time - gap);
            let s = (time - a.time) / length;
            let line = |u: usize| a.x[u] + s * (b.x[u] - a.x[u]);
            let mut x: Vec<f64> = (0..a.x.len()).map(|u| known(u, time).unwrap_or_else(|| line(u))).collect();
            for ((u, _), turn) in self.sources.iter().zip(way) {
                let u = *u as usize;
                // Twice the area between the way of the current and the straight line is what
                // it is away from the line where it turns.
                let away = turn.map_or(0.0, |Turn { place, value }| {
                    let part = if (s - place).abs() <= ALIKE * place.min(1.0 - place) {
                        1.0
                    } else if s < place {
                        s / place
                    } else {
                        (1.0 - s) / (1.0 - place)
                    };
                    part * (value - a.x[u] - place * (b.x[u] - a.x[u]))
                });
                x[u] = line(u) + away;
            }
            Row { time, x, mark: Mark::Within }
        });
        rows.filter(|row| a.time < row.time && row.time < b.time).collect()
    }

    /// All unknowns just after the corner at the last committed point, now that the first step
    /// `p` from there, of two stages, has been found. Nothing if none of those that are wanted
    /// is another than it was.
    fn just_after(&mut self, core: &mut Core, p: &Proposal, rows: &mut Rows) -> Option<Vec<f64>> {
        let first = self.look_beyond(core, p.time - self.from(), &mut rows.beyond)?;
        let mut x = self.history.newest().to_vec();
        let mut jumps = false;
        for u in (1..x.len()).filter(|&u| self.counts[u] > 0.0) {
            let within = core.opt.reltol * greater(self.size[u], self.x1[u].abs()) + core.eq.least[u];
            if (first[u] - x[u]).abs() > within {
                x[u] = first[u];
                jumps |= rows.wanted[u];
            }
        }
        for (u, nodes) in &self.sources {
            let u = *u as usize;
            let own = greater(greater(x[u].abs(), first[u].abs()), self.x1[u].abs());
            let within = core.opt.reltol * greater(own, self.through(core, nodes)) + core.eq.least[u];
            jumps |= rows.wanted[u] && (first[u] - x[u]).abs() > within;
            x[u] = first[u];
        }
        jumps.then_some(x)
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
        let Beyond { reduced, solver, rhs, waves, right, slope, moved, rate: after } = self;
        if !reduced.matrix(&core.eq, values, 1.0 / length, &mut solver.a, &mut core.pool) || solver.factor(&reduced.pattern).is_err() {
            return false;
        }
        for (right, (rate, wave)) in right.iter_mut().zip(rate.iter().zip(waves.iter())) {
            *right = rate / length - wave;
        }
        if !solve_with(core, reduced, solver, rhs, right, slope) {
            return false;
        }
        core.eq.store(values, slope, right, &mut core.pool);
        for (right, rate) in right.iter_mut().zip(rate) {
            *right = rate - *right;
        }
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
    use super::Turn;

    /// The lines from the first value by way of the turn to the last one have the mean, and as
    /// long as the mean is between the two, one of them holds up to the turn or from there on.
    #[test]
    fn a_turn_says_what_has_flowed() {
        for (first, last) in [(0.0, 1.0), (3.0, -2.0)] {
            for share in [-3.0, -0.2, 0.0, 0.1, 0.4, 0.5, 0.7, 1.0, 2.0] {
                let mean = last + share * (first - last);
                let Turn { place, value } = Turn::between(first, last, mean);
                let area = 0.5 * place * (first + value) + 0.5 * (1.0 - place) * (value + last);
                assert!((area - mean).abs() < 1e-12, "{share}: {area} is not {mean}");
                let near = (value - first).abs().min((value - last).abs());
                assert!(near < 1e-12 || !(0.0..=1.0).contains(&share), "{share}: {value} at {place}");
            }
        }
    }

    /// A diode that opens at the end of a step has nothing before, whatever the mean says.
    #[test]
    fn nothing_flows_the_wrong_way_before_the_end() {
        let turn = Turn::between(0.0, 1.0, -0.1);
        assert_eq!((turn.place, turn.value), (1.0, 0.0));
    }
}
