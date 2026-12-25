/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Transient analysis, one step at a time.
//!
//! A step is first *proposed*: solved to the required accuracy but not yet part
//! of the result. The caller may look at it, ask for a shorter one instead, or
//! *commit* it. External simulators, which cannot go back in time, are only ever
//! told about committed time.
//!
//! A solution counts only if all devices were evaluated at it and the currents
//! balanced there, to a tolerance that comes from the same evaluation. The point is
//! then left where it is: the last correction, though small, is not added, as an
//! exponential may be steep enough to make any correction a large one. The first
//! evaluation, at the predicted point, usually brings the derivatives; the others
//! need values only. docs/architecture.md has the rules.

use crate::drive::Drive;
use crate::equations::{Equations, Hold, Mode, Slopes, Step, Values};
use crate::follow::{jumped, End, Follow, Held, Units, JUMP};
use crate::history::History;
use crate::op::tolerance;
use crate::reduced::Reduced;
use crate::solver::{describe, explain, finite, Reference, Solver};
use crate::time::instant;
use crate::{Core, Error};
use sumac_circuit::{Integration, Options};
use sumac_device::{Limiting, Unknown, UnknownKind, Unnoticed};
use sumac_sparse::Error as LuError;

/// How fast a step may grow over the one before it. Second-order Gear is stable
/// only up to 2.41.
const MAX_GROWTH: f64 = 2.5;
const MAX_GROWTH_GEAR: f64 = 2.0;
/// Steps aim at this fraction of the longest one the error limit allows.
const SAFETY: f64 = 0.8;
/// Redoing a step costs more than a slightly larger error is worth. Beyond this
/// many times the limit it is redone.
const REJECT: f64 = 1.5;
/// Derivatives are renewed when an iteration shrinks the error by less than this.
const SLOW: f64 = 0.2;
/// The same after a correction by this part of the voltage. The first one does
/// not count if its derivatives were new: then the next is much smaller.
const FAR: f64 = 0.1;
/// Largest correction still asked for at a point that is accepted, in units of the
/// tolerance, and as a part of the value itself. The point stays where the devices
/// were evaluated, so this is noise that the next predictions see. A comparator with
/// a gain of 10^4 bears 1e-4: with 2e-4 it ends in ever shorter steps
/// (tests/families, `relax`). Ten times as much would save 1 % of the work.
const SETTLED: f64 = 0.1;
const NOISE: f64 = 1e-4;
/// Leftover currents in a step may be this many times `reltol` of the largest
/// current at the node, but at most 5 %. By then the voltages are right to `SETTLED`
/// tolerances, and what is left over goes into the charge and is not lost. On the
/// transient benchmark 1 takes 6 % more work for the same errors, 10 gains nothing.
const LEFTOVER: f64 = 7.0;
/// Derivatives of another point count as good if they have just predicted a
/// correction, or the change since the committed point, to this part of it. From 0.2 to
/// 2.0 the benchmark does not care.
const PREDICTED: f64 = 0.5;
/// A predicted point evaluated without derivatives has no such record. It is
/// accepted only if it balances to this part of the tolerance: circuits at rest.
const AT_REST: f64 = 0.01;
/// A first correction this many times as large as the values themselves shows a
/// prediction far up an exponential. From 1 to 100 the clamps in tests/families
/// all come out right; 1 costs the benchmark 2 %.
const WILD: f64 = 10.0;
/// Evaluations and shortest part of a correction before a careful search gives up.
/// An e-fold of 1 uV on a node at 400 V needs parts of 1e-9.
const MOST_CAREFUL: usize = 200;
const SHORTEST: f64 = 1e-10;
/// It also gives up when a correction is this many times the smallest one before and
/// less than a fifth of the last one could be taken: a comparator is about to flip,
/// and this far ahead there is no solution near by. The families need the same work
/// with 100 as without, `relax` a fifth less; with 10 one of its cases stops.
const RECEDING: f64 = 100.0;
/// After a search that found nothing, this many times a step that fails is made shorter
/// at once. In `relax` that saves 14 % of the work, 30 not much more; the other families
/// never notice.
const FUTILE: u32 = 8;
/// Newton's tolerance refers to the value itself or to this part of the largest one
/// the unknown has reached, whichever is more; the error limit of a step refers to the
/// latter in full. With nothing in place of 0.1 the benchmark takes 12 % more work and
/// is no more accurate: a node that passes through 0 V would have to be right to a
/// microvolt there. All of it would save 2 % and leave no margin.
const REACHED: f64 = 0.1;
/// Derivatives of an earlier step are used if the second correction then shrank to
/// `r` times the first with `DRIFT * r` at most `STALE`, and if the third would be
/// within the tolerance. The benchmark does not care whether `DRIFT` is 2 or 10.
const DRIFT: f64 = 5.0;
const STALE: f64 = 0.1;
/// They are as good as new where no voltage has moved further, in volts: a small part
/// of the thermal voltage. Clamps with an e-fold of 1 mV and less take a third more
/// work without this.
const SAME: f64 = 1e-3;
/// After a step that needed a third pass in spite of old derivatives, that many steps
/// begin with new ones. From 2 to 30 the work differs by 0.5 %, 0 costs 2 %.
const PATIENCE: u32 = 8;
/// Second passes bring derivatives as well if without them the correction after the
/// next would exceed this many tolerances. Never doing so costs 4 %.
const HURRY: f64 = 2.0;
/// Part of the distance between prediction and solution that counts as error, a check
/// on the estimate from the charges. At 0.2 a rectifier charged its capacitor above the
/// peak of the source by more than the tolerance in 13 of 160 settings, at 0.3 in none;
/// the benchmark takes the same work. 0.6 costs it 4 %.
const MISSED: f64 = 0.3;
/// The estimate of a step's error, this many times: `trtol` is meant for an estimate
/// that is about as much too large. 3 and 12 are worse by 2 % and equal.
const CAUTION: f64 = 6.0;
/// The same for the first step after a corner, whose estimate compares with a method of
/// first order. 1 saves the benchmark 1 % and costs steps at every jump.
const CAUTION_FIRST: f64 = 2.0;
/// However loose the tolerance, no value may be further from its prediction than this
/// part of the largest one it has had. A source without memory has no charge that would
/// tell of its bends, and at a `reltol` of 1e-2 a line between two points missed a switch
/// from 1.5 V to 0 V by 0.2 V. With 0.05 the benchmark has 0.87 times the error for 2 %
/// more work, with 0.1 0.93 times for 1 %. At 1e-3 and below nothing changes.
const STRAIGHT: f64 = 0.05;
/// Weight of the error of a source's current against that of a voltage. It is made of
/// rates, each an order less accurate than the charges. The families `current`,
/// `flyback` and `halfbridge` come out right from 0.02 to 0.1; at 0 a clamp of `flyback`
/// does not. It costs the benchmark 9 %, 0.05 costs 13 %.
const AMPS: f64 = 0.03;
/// The same for the line from the current in a jump to that at the end of the next step.
/// The bridge of the family `halfbridge` takes no false charge from its supply with 0.14,
/// 0.35 and 1; with 0.05 it does.
const AMPS_AFTER_JUMP: f64 = 0.3;
/// Where a capacitance jumps, so does its current, and no step is short enough for that. The
/// moment is found to this part of the first step that went too far, and then crossed. The
/// families come out right with 0.1 and with 0.5; 0.1 costs the benchmark 2 % more. With
/// nothing 39 of its 330 runs end in ever shorter steps.
const LEAP: f64 = 0.5;
/// A rate rings if its last three changes have alternating signs and each is more than
/// this many times `reltol` of the largest current at the node. From 1 to 30 the
/// families come out right and the benchmark takes the same work. Without the cure 11 of 27
/// clamps show 3 to 65 % too much or too little current, and some runs of the benchmark
/// take minutes for a second.
const RINGS: f64 = 1.0;
/// A first step begins with the shortest of this many that were right after the last
/// corners. Forgetting them costs 4 %, 1 costs 1 %, and 4 are no better.
const RECALL: usize = 2;
/// A device that jumps does so at the end of a step. The step may end late by the time
/// in which no unknown moves by more than its tolerance, and aims at this part of it.
const LATE: f64 = 1.0;
const AIM: f64 = 0.1;
/// Steps tried in search of the moment. One or two do for smooth waveforms.
const SEARCHES: u32 = 30;
/// Changes of state one after the other at one moment, as in a chain of comparators.
/// More than that go round in a circle.
const CASCADE: u32 = 1000;
/// Length of the step that crosses a jump, as a part of the longest one. No waveform moves
/// in it, and the currents of capacitors are right far beyond rounding. The junctions of a
/// transistor need some time to catch a node inside it: with 1e-18 s the charge of a SKY130
/// transistor's body has no solution, with 1e-15 s it has.
const ACROSS: f64 = 1e-6;
/// Two points closer together than this part of the step before say more about
/// rounding than about the waveform.
const CLOSE: f64 = 0.02;
/// Up to this part of the run an instant is as long as at this part of it.
const EARLY: f64 = 1e-2;
/// See `Stepper::floor`: this part of the largest voltage in the circuit.
const STARTING: f64 = 1e-2;
/// An error of this part of the limit has no say in the length of the next step. Where the
/// error control sets the pace the largest is a tenth of the limit and more, rarely less than
/// a thousandth. Where Newton's method does, a creeping clamp left 1e-5.
const NOTHING: f64 = 1e-3;
/// Inner point of the two-stage methods: both stages then share one matrix.
const GAMMA: f64 = 2.0 - std::f64::consts::SQRT_2;

/// Largest correction still asked for where a solution is accepted.
fn settled(opt: &Options) -> f64 {
    SETTLED.min(NOISE / opt.reltol)
}

/// `dQ/dt` at the end of a step as `alpha * Q1 + (known)`.
#[derive(Clone, Copy)]
struct Formula {
    order: usize,
    alpha: f64,
    q0: f64,
    q_before: f64,
    rate0: f64,
    /// Error of the charge per third derivative.
    own: f64,
}

pub(crate) struct Stepper {
    pub time: f64,
    /// The last step, and the one to try next.
    last: f64,
    h: f64,
    max_step: f64,
    /// Before this time an instant is as long as at this time: see [`Stepper::instant`].
    early: f64,
    /// Next time at which a source has a corner.
    corner: f64,
    /// There is one in the instant of the last solution, but after it.
    passed: bool,
    history: History,
    /// Charges and their rates of change at the last committed point, and the
    /// charges at the two points before it.
    q0: Vec<f64>,
    rate0: Vec<f64>,
    q_before: Vec<f64>,
    q_older: Vec<f64>,
    rate_before: Vec<f64>,
    rate_older: Vec<f64>,
    /// Largest magnitude each unknown has reached: accuracy is judged by it.
    size: Vec<f64>,
    rate_oldest: Vec<f64>,
    /// Points in a row that the rates belong to.
    row: u32,
    /// Currents that follow at once from the rest, and the nodes they flow into.
    sources: Vec<(Unknown, Vec<Unknown>)>,
    /// The last step crossed a jump.
    across: bool,
    /// The longest step that a source's current has refused since one as long passed.
    leap: f64,
    /// See [`Stepper::move_charges`], and whether that has been done since the last look at
    /// the devices.
    left: Vec<f64>,
    moved: bool,
    /// Currents and charges of everything at the committed point itself. `q0` and `rate0`
    /// are those of the solution, a last correction away.
    current_there: Vec<f64>,
    charge_there: Vec<f64>,
    scratch: Vec<f64>,
    /// Largest of all circuit nodes.
    largest_node: f64,
    /// Nothing counts as smaller than this. Only in the first step after a corner:
    /// a node that has been at 0 so far would otherwise have to be accurate
    /// relative to what it reaches in that step, however short.
    floor: f64,
    /// 1 for unknowns that decide how long a step may be and when Newton's
    /// method has finished: all but the currents of voltage sources, which follow
    /// from the others. 0 for those.
    counts: Vec<f64>,
    /// 1 for voltages, 0 for currents.
    volts: Vec<f64>,
    values: Values,
    reduced: Reduced,
    solver: Solver,
    drive: Vec<f64>,
    residual: Vec<f64>,
    known: Vec<f64>,
    dx: Vec<f64>,
    predicted: Vec<f64>,
    estimate: Vec<f64>,
    /// Right-hand side of the reduced equations, then their solution.
    rhs: Vec<f64>,
    /// Pivot signs that go with short steps, for the committed point, and what the
    /// present proposal puts in their place, if anything.
    signs: Option<Reference>,
    signs_next: Option<Reference>,
    /// Range of what each source that contains the time has shown: committed,
    /// and as the present proposal leaves it.
    seen: Vec<Vec<[f64; 2]>>,
    seen_next: Vec<Vec<[f64; 2]>>,
    acts_by_itself: bool,
    /// Made when the first jump comes.
    follow: Option<Box<Follow>>,
    /// The present attempt crosses a point at which the equations have no solution
    /// that goes on from the last one.
    fold: bool,
    bend: Option<(f64, f64)>,
    /// How Newton's method has done lately.
    pace: Pace,
    pace_kept: Pace,
    /// Derivatives at the last committed step, once this proposal has written
    /// its own: a proposal that is discarded must leave no trace.
    slopes_kept: Slopes,
    written: bool,
    /// Whether the first of two stages is being solved, which starts from the
    /// committed point.
    first_stage: bool,
    /// Whether a longer step has failed from here.
    retry: bool,
    /// What the devices remembered of their last iteration at the last
    /// committed step, once a proposal has iterated, for the same reason: a
    /// switch that a discarded proposal threw would else count as thrown.
    limit_kept: Vec<f64>,
    tried: bool,
    /// Which derivatives `values` and `slopes_kept` hold, and which of them, with
    /// which factor of the charges, are in the matrix factored last.
    slopes_id: u64,
    kept_id: u64,
    last_id: u64,
    factored: Option<(u64, f64)>,
    /// Where those derivatives were taken.
    slopes_at: Vec<f64>,
    kept_at: Vec<f64>,
    /// Lengths that would have been right for the last first steps.
    starts: [f64; RECALL],
    /// Which devices stay in the state they are in during the present attempt.
    hold: Hold,
    /// Some device has to change its state at the committed point, and how often
    /// that has happened in a row.
    jumps: bool,
    cascade: u32,
    proposal: Option<Proposal>,
    x1: Vec<f64>,
    q1: Vec<f64>,
    rate1: Vec<f64>,
    /// Inner point of a step with two stages.
    inner: Inner,
    /// What sources added at the committed point.
    drive0: Vec<f64>,
    ahead: Ahead,
}

/// How Newton's method did in the last steps of one stage: the first correction,
/// how much smaller the second was, and for how many steps to begin with new
/// derivatives.
#[derive(Clone, Copy, Default)]
struct Pace {
    first: f64,
    ratio: f64,
    wait: u32,
    known: bool,
    /// Careful searches to leave out since the last one found nothing. While a
    /// comparator is about to flip, one step after the other ends beyond the last
    /// solution, and only a shorter one helps.
    futile: u32,
}

/// The guess from the committed point: where straight lines in place of all devices
/// lead, plus what their curvature added in the steps before.
struct Ahead {
    straight: Vec<f64>,
    /// What it added in the last step, and in the one before. How long those steps were,
    /// or 0 if nothing is known.
    curve: Vec<f64>,
    curve_older: Vec<f64>,
    length: f64,
    length_older: f64,
    /// What the present proposal would leave for the next.
    curve_next: Vec<f64>,
    length_next: f64,
}

struct Inner {
    time: f64,
    x: Vec<f64>,
    q: Vec<f64>,
    rate: Vec<f64>,
}

struct Proposal {
    time: f64,
    next_h: f64,
    /// How many points of the past still counted.
    points: usize,
    two_stages: bool,
    /// It ends in the instant in which it begins.
    still: bool,
    signs: Option<Reference>,
    /// Something jumped within the step.
    corner: bool,
    /// Some device has to change its state at the end.
    jumps: bool,
    /// For a first step, the length that would have been right.
    start: Option<f64>,
    /// The node that jumps in this step.
    jumped: Option<Unknown>,
}

enum Attempt {
    Done { error: f64 },
    /// Too inaccurate, noticed before Newton had finished.
    Inaccurate { error: f64 },
    Diverged,
    /// The step is longer than a growing mode of the circuit allows.
    Unstable,
}

/// Search for the moment at which a device has to change its state.
#[derive(Default)]
struct Search {
    /// Where the next attempt shall end, and where one ended too late.
    aim: Option<f64>,
    beyond: Option<f64>,
    tries: u32,
}

/// What an attempt says about devices that jump.
enum Change {
    None,
    /// One has to change its state at the end of the step.
    Here,
    /// One changed its state on the way. Try again, with all of them held, or ending
    /// closer to the change.
    Again,
}

/// What an attempt starts from.
#[derive(Clone, Copy)]
struct Setting {
    points: usize,
    /// Compare the signs of the pivots with those that go with short steps.
    compare: bool,
    /// How much a longer attempt was bent.
    bend: Option<(f64, f64)>,
}

impl Stepper {
    /// `x` solves the circuit at time 0, or [`Stepper::begin`] has to follow. `q_shift`
    /// corrects the initial charges for initial conditions given on devices.
    pub fn new(
        core: &mut Core,
        x: &[f64],
        q_shift: &[(Unknown, f64)],
        step: f64,
        stop: f64,
        max_step: f64,
    ) -> Result<Stepper, Error> {
        let Core { eq, opt, drive, pool, .. } = core;
        let zero = || vec![0.0; eq.len()];
        let mut values = eq.values();
        let mut b = zero();
        drive.at(0.0, &mut b);
        let mode =
            Mode { time: 0.0, charges: true, derivatives: true, sums: false, limiting: Limiting::Adopt, hold: Hold::None, gmin: opt.gmin };
        eq.eval(x, &b, mode, &mut values, pool);
        if let Some(e) = eq.invalid(&values, true) {
            return Err(e);
        }
        // Devices start out remembering the state they are in.
        values.memory.copy_from_slice(&values.new_memory);
        let mut q0 = values.charge.clone();
        for &(u, q) in q_shift {
            q0[u as usize] += q;
        }
        let mut history = History::new(eq.len());
        history.push(0.0, x);
        // Inductor currents have a flux of their own; other currents follow
        // instantly from the rest.
        let is_node = |u: usize| eq.sys.kind(u as Unknown) == UnknownKind::Voltage;
        let mut counts: Vec<f64> = (0..eq.len()).map(|u| if u > 0 && is_node(u) { 1.0 } else { 0.0 }).collect();
        for s in eq.sys.stamps.iter().filter(|s| s.row == s.col && s.c != 0.0) {
            counts[s.row as usize] = 1.0;
        }
        let carried = |u: usize| eq.sys.stamps.iter().filter(move |s| s.col as usize == u && s.g != 0.0).map(|s| s.row);
        let sources = (1..eq.len()).filter(|&u| counts[u] == 0.0);
        let sources = sources.map(|u| (u as Unknown, carried(u).filter(|&r| r != 0 && is_node(r as usize)).collect())).collect();
        let early = EARLY * stop;
        if instant(early) == 0.0 || max_step < instant(stop) {
            // No step could ever be too short in the first case, and one that fails
            // would be shortened without end. In the other all would be, in the end.
            let times = format!("a stop time of {stop:e} s with steps of at most {max_step:e} s");
            return Err(Error::Request(format!("{times} asks for steps too short to be told from zero")));
        }
        let corner = drive.next_corner(0.0, instant(early));
        let h = (0.1 * (stop / 100.0).min(step)).min(0.1 * corner).min(max_step);
        let nothing = [f64::INFINITY, f64::NEG_INFINITY];
        let seen: Vec<_> = eq.sys.batches.iter().map(|b| vec![nothing; b.topology().n_inst()]).collect();
        let mut reduced = Reduced::new(eq);
        let mut solver = Solver::new(&reduced.pattern);
        // The steps that follow must not turn any growing mode round, so begin
        // with what the pivots are for a very short one.
        let known = reduced.matrix(eq, &values, 100.0 / h, &mut solver.a, pool)
            && solver.factor(&reduced.pattern).is_ok();
        let mut s = Stepper {
            time: 0.0,
            last: 0.0,
            h,
            max_step,
            early,
            corner,
            passed: false,
            history,
            charge_there: q0.clone(),
            q0,
            rate0: zero(),
            q_before: zero(),
            q_older: zero(),
            rate_before: zero(),
            rate_older: zero(),
            size: zero(),
            sources,
            rate_oldest: zero(),
            row: 0,
            across: false,
            leap: 0.0,
            left: zero(),
            moved: false,
            current_there: zero(),
            scratch: zero(),
            largest_node: 0.0,
            floor: 0.0,
            volts: (0..eq.len()).map(|u| if u > 0 && is_node(u) { 1.0 } else { 0.0 }).collect(),
            counts,
            slopes_kept: values.slopes.clone(),
            written: false,
            first_stage: false,
            retry: false,
            limit_kept: values.limit.clone(),
            tried: false,
            slopes_id: 0,
            kept_id: 0,
            last_id: 0,
            factored: None,
            slopes_at: x.to_vec(),
            kept_at: x.to_vec(),
            starts: [f64::INFINITY; RECALL],
            values,
            signs: known.then(|| Reference { short: solver.signs().clone(), also: None }),
            signs_next: None,
            solver,
            rhs: vec![0.0; reduced.unknown.len()],
            reduced,
            drive: b,
            residual: zero(),
            known: zero(),
            dx: zero(),
            predicted: zero(),
            estimate: zero(),
            seen_next: seen.clone(),
            seen,
            follow: None,
            fold: false,
            bend: None,
            pace: Pace::default(),
            pace_kept: Pace::default(),
            acts_by_itself: eq.acts_by_itself(),
            hold: Hold::None,
            jumps: false,
            cascade: 0,
            proposal: None,
            x1: zero(),
            q1: zero(),
            rate1: zero(),
            inner: Inner { time: 0.0, x: zero(), q: zero(), rate: zero() },
            drive0: zero(),
            ahead: Ahead {
                straight: zero(),
                curve: zero(),
                curve_older: zero(),
                length: 0.0,
                length_older: 0.0,
                curve_next: zero(),
                length_next: 0.0,
            },
        };
        s.x1.copy_from_slice(x);
        s.measure(eq, false);
        Ok(s)
    }

    pub fn committed(&self) -> &[f64] {
        self.history.newest()
    }
    /// Two times closer together than this are one instant at time `t`, and no step
    /// is shorter. Near the start, where the time itself is next to nothing, the
    /// voltages are not, and their rounding is what counts.
    fn instant(&self, t: f64) -> f64 {
        instant(greater(t, self.early))
    }
    /// Where the next step begins: the time of the last solution, earlier than the
    /// present time if that is another of the same instant.
    fn from(&self) -> f64 {
        self.history.time(0)
    }
    pub fn starts_afresh(&self) -> bool {
        self.history.len() < 2
    }
    /// End of the proposed step and the solution there.
    pub fn proposed(&self) -> Option<(f64, &[f64])> {
        self.proposal.as_ref().map(|p| (p.time, &self.x1[..]))
    }
    /// Value of an unknown within the proposed step.
    pub fn interpolate(&self, u: Unknown, t: f64) -> f64 {
        let p = self.proposal.as_ref().expect("no step is proposed");
        let u = u as usize;
        let inner = (self.inner.time, self.inner.x[u]);
        self.history.interpolate(u, p.points, p.two_stages.then_some(inner), (p.time, self.x1[u]), t)
    }

    /// Solve one step that ends at `limit` or before, accurately enough to be
    /// committed. Replaces any earlier proposal, of which nothing remains.
    /// Returns the end of the step.
    pub fn propose(&mut self, core: &mut Core, limit: f64) -> Result<f64, Error> {
        self.proposal = None;
        self.retry = false;
        self.pace = self.pace_kept;
        if std::mem::take(&mut self.written) {
            std::mem::swap(&mut self.values.slopes, &mut self.slopes_kept);
            std::mem::swap(&mut self.slopes_id, &mut self.kept_id);
            std::mem::swap(&mut self.slopes_at, &mut self.kept_at);
        }
        if std::mem::replace(&mut self.tried, true) {
            self.values.limit.copy_from_slice(&self.limit_kept);
        } else {
            self.limit_kept.copy_from_slice(&self.values.limit);
        }
        if self.cascade > CASCADE {
            return Err(self.restless(core));
        }
        let shortest = self.instant(limit.min(self.corner));
        let from = self.from();
        if limit - from < shortest {
            // Nothing happens within an instant.
            self.x1.copy_from_slice(self.history.newest());
            self.proposal = Some(Proposal {
                time: limit,
                next_h: self.h,
                points: self.history.len(),
                two_stages: false,
                still: true,
                signs: None,
                corner: false,
                jumps: self.jumps,
                start: None,
                jumped: None,
            });
            return Ok(limit);
        }
        // A corner in the same instant as the limit is at the limit, as two corners
        // that close are one: in a step from the one to the other no wave moves.
        let end = if limit - self.corner <= shortest { limit } else { self.corner };
        let mut h = self.h.min(self.max_step);
        let mut points = self.history.len();
        let mut compare = self.signs.is_some();
        let (mut refused, mut flips) = (0, 0);
        self.bend = None;
        self.fold = false;
        self.hold = if self.jumps { Hold::All } else { Hold::Switches };
        let mut search = Search::default();
        let mut broken = None;
        // A jump cannot be resolved, only crossed.
        let across = greater(ACROSS * self.max_step, shortest);
        let mut least = across;
        if self.acts_by_itself {
            for (next, seen) in self.seen_next.iter_mut().zip(&self.seen) {
                next.copy_from_slice(seen);
            }
        }
        loop {
            core.cancel.check()?;
            let left = end - from;
            // Land exactly on the end, and avoid leaving a sliver before it.
            h = greater(h, shortest);
            let (mut t1, mut dt) = if let Some(t) = search.aim.filter(|&t| t < end - shortest) {
                (t, t - from)
            } else if h >= left * (1.0 - 1e-9) || left < 2.0 * shortest {
                (end, left)
            } else {
                let dt = if 2.0 * h > left { 0.5 * left } else { h };
                (from + dt, dt)
            };
            let mut jump = self.jumps || self.fold;
            if jump {
                (t1, dt) = if least < left - shortest { (from + least, least) } else { (end, left) };
            } else if self.acts_by_itself && search.aim.is_none() {
                let clear = self.look_ahead(core, dt);
                let least = least.min(dt);
                jump = clear < least;
                if jump {
                    self.hold = Hold::All;
                }
                if clear < dt {
                    dt = clear.max(least);
                    t1 = if dt < left { from + dt } else { end };
                }
            }
            let points_now = if jump { 1 } else { points };
            let formula = self.formula(core.opt.method, dt, points_now);
            // The stages are shorter than the step, and are steps as well.
            let room = 0.29 * dt >= shortest;
            let two_stages = room && !jump && (core.opt.method == Integration::TrBdf2 || points_now < 2);
            let order = if two_stages { 2 } else { formula.order };
            // Another state is another circuit, with other signs.
            let setting = Setting { points: points_now, compare: compare && !self.jumps, bend: self.bend };
            let attempt = if jump {
                self.cross(core, t1, formula)?
            } else if two_stages {
                self.two_stages(core, t1, dt, setting)?
            } else {
                self.one_stage(core, t1, formula, setting)?
            };
            // The shortest one is tried before giving up. Close to the end it is all
            // that is left.
            let shortest_yet = dt <= shortest * (1.0 + 1e-9) || left < 2.0 * shortest;
            if let Attempt::Diverged = attempt {
                // Shorter ones may fail short of where a device has no value.
                broken = core.eq.invalid(&self.values, true).filter(|_| finite(&self.x1)).or(broken);
            }
            let shorter = match attempt {
                Attempt::Done { error } if error <= REJECT || jump => {
                    let change = self.change(core, t1, points_now, two_stages, jump, &mut search);
                    if let Change::Again = change {
                        core.stats.rejected += 1;
                        continue;
                    }
                    let jumps = matches!(change, Change::Here);
                    let limit = match core.opt.method {
                        Integration::Gear2 => MAX_GROWTH_GEAR,
                        _ => MAX_GROWTH,
                    };
                    let grow = growth(error, order).min(limit);
                    // A step that others have cut short may be followed by a longer
                    // one. But not at a corner: what was right before it means
                    // nothing now.
                    let started = two_stages && points_now < 2;
                    let base = if started || t1 < end || dt >= 0.9 * h { dt } else { h.max(dt) };
                    self.proposal = Some(Proposal {
                        time: t1,
                        next_h: if jump || jumps { self.h } else { (base * grow).min(self.max_step) },
                        points: points_now,
                        two_stages,
                        still: false,
                        signs: self.signs_next.take(),
                        corner: jump,
                        jumps,
                        start: started.then(|| {
                            // One that was cut short for another reason tells nothing.
                            let g = growth(error, order);
                            if g < MAX_GROWTH { dt * g } else { f64::INFINITY }
                        }),
                        jumped: if jump { jumped(&core.eq, &core.opt, &self.size, self.history.newest(), &self.x1) } else { None },
                    });
                    return Ok(t1);
                }
                // Perhaps only because something jumped.
                Attempt::Done { .. } | Attempt::Inaccurate { .. }
                    if self.hold != Hold::All && core.eq.may_jump() && self.values.new_memory != self.values.memory =>
                {
                    core.stats.rejected += 1;
                    self.hold = Hold::All;
                    continue;
                }
                Attempt::Done { error } | Attempt::Inaccurate { error } => {
                    core.stats.rejected += 1;
                    refused += 1;
                    search = Search::default();
                    if refused == 2 {
                        // Something abrupt happened that nobody announced. The
                        // past says nothing about it, and compared with a long
                        // step before, a short one would pass with any error.
                        points = 1;
                    }
                    dt * growth(error, order).clamp(0.05, 0.7)
                }
                Attempt::Unstable => {
                    // If the signs differ from those of the last step even when
                    // the step is much shorter, they have another reason.
                    core.stats.unstable += 1;
                    flips += 1;
                    if flips > 3 {
                        compare = false;
                    }
                    0.25 * dt
                }
                Attempt::Diverged if self.hold != Hold::All && core.eq.may_jump() => {
                    core.stats.diverged += 1;
                    self.hold = Hold::All;
                    continue;
                }
                Attempt::Diverged => {
                    core.stats.diverged += 1;
                    search = Search::default();
                    least = 0.125 * dt;
                    dt / 8.0
                }
            };
            self.retry = true;
            if shortest_yet && !jump {
                // No step however short leads on from here. The circuit jumps.
                self.fold = true;
                self.hold = Hold::Switches;
                least = across;
                continue;
            }
            if shortest_yet {
                return Err(self.stuck(&core.eq, &core.opt, broken));
            }
            h = shorter;
        }
    }

    /// One very short step across a point where some unknowns change in no time. The
    /// circuit is followed to where it rests, see [`Follow`], and the solution there has to
    /// pass the test that every point has to pass.
    fn cross(&mut self, core: &mut Core, t1: f64, m: Formula) -> Result<Attempt, Error> {
        debug_assert!(m.q0 == -m.alpha);
        for (known, q0) in self.known.iter_mut().zip(&self.q0) {
            *known = m.q0 * q0;
        }
        self.x1.copy_from_slice(self.history.newest());
        self.predicted.copy_from_slice(&self.x1);
        core.drive.at(t1, &mut self.drive);
        let mut follow = self.follow.take().unwrap_or_else(|| Box::new(Follow::new(&core.eq)));
        follow.values.memory.copy_from_slice(&self.values.memory);
        let held = Held { time: t1, alpha: m.alpha, charge: &self.q0, drive: &self.drive, hold: self.hold };
        let units = Units { size: &self.size, counts: &self.counts };
        let end = follow.run(core, held, units, &mut self.x1);
        self.follow = Some(follow);
        match end? {
            End::Rest => {}
            End::Restless(u) => return Err(Error::NoRest { time: self.time, unknown: describe(&core.eq.sys, u) }),
            End::Lost => return Ok(Attempt::Diverged),
        }
        let rest = self.x1.clone();
        if let Some(failed) = self.newton(core, t1, m.alpha, true, None, false)?.failed() {
            return Ok(failed);
        }
        if self.largest_of(&core.eq, &core.opt, |u| self.x1[u] - rest[u]) > JUMP {
            return Ok(Attempt::Diverged);
        }
        self.finish(core, m.alpha);
        Ok(Attempt::Done { error: 0.0 })
    }

    /// Find the state just after time 0, where the start was given and need not be one of
    /// the circuit. What the sources demand they get, and charge moves in no time where
    /// it must. After that the currents are those that flow with the charges held.
    ///
    /// Returns what has moved in no time: the charge through each branch, and the flux
    /// (voltage times time) at each node.
    pub fn begin(&mut self, core: &mut Core) -> Result<Vec<f64>, Error> {
        let h = greater(ACROSS * self.max_step, 2.0 * self.instant(0.0));
        let whole = self.formula(core.opt.method, h, 1);
        let given = self.q0.clone();
        self.arrive(core, 0.0, whole)?;
        let (mut moved, far) = (self.x1.clone(), self.q1.clone());
        // Twice as fast, what has jumped is the same, and half as much has flowed.
        self.q0.copy_from_slice(&given);
        let half = self.formula(core.opt.method, 0.5 * h, 1);
        self.arrive(core, 0.0, half)?;
        for (q0, (near, far)) in self.q0.iter_mut().zip(self.q1.iter().zip(&far)) {
            *q0 = near + (near - far);
        }
        self.arrive(core, h, whole)?;
        for (moved, x) in moved.iter_mut().zip(&self.x1) {
            *moved = h * (*moved - x);
        }
        // Begin with less by what has flowed meanwhile, to end with the charges of time 0
        // and the same currents.
        for (q0, q) in self.q0.iter_mut().zip(&self.q1) {
            *q0 += *q0 - q;
        }
        self.arrive(core, 0.0, whole)?;
        self.rate0.copy_from_slice(&self.rate1);
        self.keep_point();
        core.drive.at(0.0, &mut self.drive0);
        let known = self.reduced.matrix(&core.eq, &self.values, 100.0 / self.h, &mut self.solver.a, &mut core.pool)
            && self.solver.factor(&self.reduced.pattern).is_ok();
        self.signs = known.then(|| Reference { short: self.solver.signs().clone(), also: None });
        // As in any other run, the first step begins with derivatives of its own.
        (self.factored, self.slopes_id, self.kept_id) = (None, 0, 0);
        (self.written, self.tried) = (false, false);
        self.size.fill(0.0);
        self.largest_node = 0.0;
        self.measure(&core.eq, false);
        Ok(moved)
    }
    /// Cross to time `t`, and again if that makes devices change their states, until
    /// none does.
    fn arrive(&mut self, core: &mut Core, t: f64, m: Formula) -> Result<(), Error> {
        self.hold = Hold::Switches;
        for _ in 0..CASCADE {
            match self.cross(core, t, m)? {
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

    /// Look for devices that would have to leave the state they are in within the step
    /// just solved.
    ///
    /// Nobody can follow a jump, so it is taken apart. The step is solved as if every
    /// device stayed in its state, which is a smooth problem, until it ends just after
    /// the first moment at which one has to change. The change itself then takes one
    /// very short step from there, and the waveforms start afresh. If that makes
    /// another device change, another such step follows.
    fn change(&mut self, core: &Core, t1: f64, points: usize, two_stages: bool, jump: bool, search: &mut Search) -> Change {
        if self.values.new_memory == self.values.memory && search.beyond.is_none() {
            return Change::None;
        }
        let (eq, opt) = (&core.eq, &core.opt);
        let inner = |u: usize| two_stages.then_some((self.inner.time, self.inner.x[u]));
        let at = |u: Unknown, t: f64| {
            let u = u as usize;
            self.history.interpolate(u, points, inner(u), (t1, self.x1[u]), t)
        };
        let memory = &self.values.memory;
        let certain = self.hold == Hold::All || !eq.may_jump();
        // A step may be wrong by as much as a jump that does not count.
        let size = Unnoticed {
            part: opt.trtol * opt.reltol,
            largest: &self.size,
            voltage: opt.vntol,
            current: opt.abstol,
            charge: opt.chgtol,
        };
        let first = eq.first_jump(&at, self.from(), t1, memory, (!certain).then_some(size));
        // Unknowns move by this many tolerances between two times.
        let moved = |from: f64, to: f64| {
            largest(self.x1.len(), |u| {
                let (a, b) = (at(u as Unknown, from), at(u as Unknown, to));
                (b - a).abs() / (opt.reltol * greater(self.size[u], b.abs()) + eq.least[u])
            })
        };
        let instant = self.instant(t1);
        // Where one change calls for the next at once, as in a regulator without
        // hysteresis, the ripple may be as large as the tolerance lets it.
        let aim = if self.history.len() < 3 { 0.5 * LATE } else { AIM };
        let margin = |factor: f64| {
            let rate = moved(self.from(), t1) / (t1 - self.from());
            (factor * aim / rate).min(0.05 * (t1 - self.from())).max(2.0 * instant)
        };
        match (first, search.beyond) {
            (None, None) => Change::None,
            (Some(_), _) if jump => Change::Here,
            (Some(_), _) if !certain => {
                self.hold = Hold::All;
                Change::Again
            }
            (Some(t), _) => {
                if t1 - t <= instant || moved(t, t1) <= LATE {
                    return Change::Here;
                }
                search.tries += 1;
                search.beyond = Some(t1);
                search.aim = Some((t + margin(1.0)).min(0.5 * (t + t1)));
                Change::Again
            }
            (None, Some(beyond)) if t1 >= beyond || search.tries >= SEARCHES => Change::None,
            (None, Some(beyond)) => {
                // Not quite there. Follow the curve beyond the end of the step.
                search.tries += 1;
                let middle = 0.5 * (t1 + beyond);
                let next = eq.first_jump(&at, t1, beyond, memory, None);
                let far = margin(4f64.powi(search.tries as i32));
                search.aim = Some(next.map_or(middle, |t| (t + far).min(middle)).max(t1 + instant));
                Change::Again
            }
        }
    }

    /// How far the next step may go before a source that contains the time does
    /// something that the ends of the step do not show.
    ///
    /// The trapezoidal rule puts a straight line between the ends. A sine wave
    /// whose steps just meet the error limit, `h^3 w^3 / 12 = trtol reltol`,
    /// leaves that line by `h^2 w^2 / 8`. The same part of the range is allowed
    /// here, so waveforms that the error control follows anyway are not
    /// affected.
    fn look_ahead(&mut self, core: &Core, dt: f64) -> f64 {
        let part = sumac_num::math::exp(sumac_num::math::ln(12.0 * core.opt.trtol * core.opt.reltol) * (2.0 / 3.0)) / 8.0;
        core.eq.look_ahead(self.history.newest(), self.from(), dt, part.min(0.1), &mut self.seen_next)
    }

    /// Make the proposed step part of the result. With `corner`, waveforms may
    /// change direction here for a reason this module does not know about.
    pub fn commit(&mut self, core: &mut Core, corner: bool) {
        let p = self.proposal.take().expect("no step is proposed");
        let dt = p.time - self.from();
        self.history.keep(p.points);
        self.pace_kept = self.pace;
        self.written = false;
        self.tried = false;
        if p.still {
            // The next step begins where the solution is from, and crosses what
            // happens here.
            self.time = p.time;
            core.stats.accepted += 1;
            if corner || self.at_corner() {
                self.restart(&core.drive);
                self.passed = true;
            }
            return;
        }
        if p.signs.is_some() {
            self.signs = p.signs;
        }
        if let Some(u) = p.jumped {
            core.stats.jumps += 1;
            if core.stats.jumps == 1 {
                let (node, t) = (describe(&core.eq.sys, u), p.time);
                core.warnings.push(format!(
                    "{node} jumps at t = {t:e} s: no capacitance there is large enough to slow it down (further jumps are counted, not reported)"
                ));
            }
        }
        if let Some(h) = p.start {
            self.starts.rotate_right(1);
            self.starts[0] = h;
        }
        if self.acts_by_itself {
            std::mem::swap(&mut self.seen, &mut self.seen_next);
        }
        self.keep_point();
        // Of the three last charges, the oldest makes room.
        std::mem::swap(&mut self.q_older, &mut self.q_before);
        std::mem::swap(&mut self.q_before, &mut self.q0);
        let a = &mut self.ahead;
        std::mem::swap(&mut a.curve_older, &mut a.curve);
        std::mem::swap(&mut a.curve, &mut a.curve_next);
        (a.length_older, a.length) = (a.length, std::mem::take(&mut a.length_next));
        std::mem::swap(&mut self.drive0, &mut self.drive);
        std::mem::swap(&mut self.q0, &mut self.q1);
        std::mem::swap(&mut self.rate_oldest, &mut self.rate_older);
        std::mem::swap(&mut self.rate_older, &mut self.rate_before);
        std::mem::swap(&mut self.rate_before, &mut self.rate0);
        std::mem::swap(&mut self.rate0, &mut self.rate1);
        std::mem::swap(&mut self.values.memory, &mut self.values.new_memory);
        self.measure(&core.eq, p.corner);
        let limit = core.eq.step_limit(&self.x1, self.history.newest(), dt, &self.values.memory);
        // Compared with the last step, not with the last point kept: of a series of
        // short steps only the first counts for nothing.
        if self.history.len() > 1 && dt < CLOSE * self.last {
            self.history.replace(p.time, &self.x1);
            self.row = 0;
            std::mem::swap(&mut self.q_before, &mut self.q_older);
            std::mem::swap(&mut self.rate_before, &mut self.rate_older);
        } else {
            self.row += 1;
            if p.two_stages {
                self.row += 1;
                std::mem::swap(&mut self.rate_oldest, &mut self.rate_older);
                // Gear's formula goes back to the inner point.
                self.history.push(self.inner.time, &self.inner.x);
                std::mem::swap(&mut self.q_before, &mut self.q_older);
                std::mem::swap(&mut self.q_before, &mut self.inner.q);
                std::mem::swap(&mut self.rate_before, &mut self.rate_older);
                std::mem::swap(&mut self.rate_before, &mut self.inner.rate);
            }
            self.history.push(p.time, &self.x1);
            if p.points == 1 && !p.two_stages {
                // Backward Euler has one rate for all of the step. The one before
                // it is from the other side of a corner.
                self.rate_before.copy_from_slice(&self.rate0);
            }
        }
        self.last = dt;
        self.across = p.corner;
        if self.row >= 4 && self.history.len() == 3 && self.rings(core) {
            self.calm_rates();
            self.row = 1;
        }
        self.cascade = if p.jumps && self.jumps { self.cascade + 1 } else { 0 };
        self.jumps = p.jumps;
        self.time = p.time;
        self.h = p.next_h.min(limit.max(self.instant(p.time)));
        core.stats.accepted += 1;
        let passed = std::mem::take(&mut self.passed);
        if corner || passed || p.corner || p.jumps || self.at_corner() {
            // One a little later in the same instant is still to be crossed.
            self.passed = self.at_corner() && self.corner > self.time;
            self.restart(&core.drive);
        }
    }

    /// The trapezoidal rule finds a rate from twice the slope of the charge less the
    /// rate before. Where the slope is given, as at a node that a clamp has caught, an
    /// error of one rate comes back with the other sign in the next, for ever and
    /// without a trace in any voltage. The differences of four rates show it; two of a
    /// smooth wave have one sign.
    fn rings(&self, core: &Core) -> bool {
        let n = self.x1.len();
        let (a, b, c, d) = (&self.rate0[..n], &self.rate_before[..n], &self.rate_older[..n], &self.rate_oldest[..n]);
        let part = RINGS * core.opt.reltol;
        (1..n).any(|u| {
            let (x, y, z) = (a[u] - b[u], b[u] - c[u], c[u] - d[u]);
            if x * y >= 0.0 || y * z >= 0.0 {
                return false;
            }
            let least = x.abs().min(y.abs()).min(z.abs());
            least > part * a[u].abs().max(b[u].abs()) + core.eq.least_current[u]
                && least > part * core.eq.largest_current(u, &self.x1, &self.drive0, &self.values)
        })
    }
    /// Take the rates from the charges instead: the slopes of the parabola through the
    /// last three. The charges are right, and all plates of a capacitor stay so.
    fn calm_rates(&mut self) {
        let t = [self.history.time(0), self.history.time(1), self.history.time(2)];
        let (h0, h1) = (t[0] - t[1], t[1] - t[2]);
        for u in 1..self.x1.len() {
            let (s0, s1) = ((self.q0[u] - self.q_before[u]) / h0, (self.q_before[u] - self.q_older[u]) / h1);
            let bend = (s0 - s1) / (h0 + h1);
            self.rate0[u] = s0 + h0 * bend;
            self.rate_before[u] = s0 - h0 * bend;
            self.rate_older[u] = s1 - h1 * bend;
        }
    }

    /// Keep track of how large everything has been. Nodes inside devices matter
    /// through the currents they cause at the terminals, so they are measured
    /// like the voltages out there.
    fn measure(&mut self, eq: &Equations, jump: bool) {
        for ((s, x), counts) in self.size.iter_mut().zip(&self.x1).zip(&self.counts) {
            // What a source delivers in a jump is a charge. As a current it is as large
            // as the step is short, and would hide all that comes after.
            if *counts > 0.0 || !jump {
                *s = greater(x.abs(), *s);
            }
        }
        let n = eq.sys.n_nodes();
        let nodes = &self.size[..n];
        let largest_node = largest(n, |u| nodes[u]);
        if largest_node > self.largest_node {
            self.largest_node = largest_node;
            for u in (n..eq.len()).filter(|&u| eq.sys.kind(u as Unknown) == UnknownKind::Voltage) {
                self.size[u] = self.size[u].max(largest_node);
            }
        }
    }

    fn at_corner(&self) -> bool {
        self.corner - self.time <= self.instant(self.time)
    }

    /// Waveforms may have a corner at the present time: start afresh from here.
    pub fn restart(&mut self, drive: &Drive) {
        self.proposal = None;
        // Several calls at one time are one corner.
        let again = self.history.len() < 2;
        self.row = 0;
        self.history.keep(1);
        let instant = self.instant(self.time);
        self.corner = drive.next_corner(self.time, instant);
        let part = if again { 0.3 } else { 1.0 };
        let usual = self.starts.iter().fold(f64::INFINITY, |a, &b| a.min(b));
        self.h = self.h.min(usual).min(part * (self.corner - self.time)).max(10.0 * instant);
    }

    fn formula(&self, method: Integration, h: f64, points: usize) -> Formula {
        let since = |k: usize| self.from() - self.history.time(k);
        if points < 2 {
            // Backward Euler damps whatever the corner has excited.
            return Formula { order: 1, alpha: 1.0 / h, q0: -1.0 / h, q_before: 0.0, rate0: 0.0, own: 0.0 };
        }
        let h1 = since(1);
        match method {
            // Two stages need room between the ends of the step.
            Integration::Trapezoidal | Integration::TrBdf2 => {
                Formula { order: 2, alpha: 2.0 / h, q0: -2.0 / h, q_before: 0.0, rate0: -1.0, own: h * h * h / 12.0 }
            }
            Integration::Gear2 => {
                let w = h / h1;
                Formula {
                    order: 2,
                    alpha: (1.0 + 2.0 * w) / ((1.0 + w) * h),
                    q0: -(1.0 + w) / h,
                    q_before: w * w / ((1.0 + w) * h),
                    rate0: 0.0,
                    own: h * h * (h + h1) * (h + h1) / (6.0 * (2.0 * h + h1)),
                }
            }
        }
    }

    fn one_stage(&mut self, core: &mut Core, t1: f64, m: Formula, s: Setting) -> Result<Attempt, Error> {
        let n = core.eq.len();
        let (q0, q_before, rate0) = (&self.q0[..n], &self.q_before[..n], &self.rate0[..n]);
        for (u, known) in self.known[..n].iter_mut().enumerate() {
            *known = m.q0 * q0[u] + m.q_before * q_before[u] + m.rate0 * rate0[u];
        }
        self.history.predict(s.points - 1, t1, &mut self.predicted);
        self.x1.copy_from_slice(&self.predicted);
        let r = self.newton(core, t1, m.alpha, true, Some(if s.points > 1 { MISSED } else { 0.0 }), s.compare)?;
        if let Some(failed) = r.failed() {
            return Ok(failed);
        }
        self.finish(core, m.alpha);
        if s.points > 1 {
            // What the formula leaves out, as a current, passed through the
            // circuit: a charge that follows q'' ' is off by `own` times that.
            let miss = self.miss(&core.eq, &core.opt) * MISSED;
            if miss > REJECT {
                return Ok(Attempt::Inaccurate { error: miss });
            }
            let h = t1 - self.from();
            let h1 = self.from() - self.history.time(1);
            let scale = CAUTION * m.alpha * m.own * 2.0 / (h + h1);
            let (now, before, older) = (&self.rate1[..n], &self.rate0[..n], &self.rate_before[..n]);
            for (u, r) in self.residual[..n].iter_mut().enumerate() {
                *r = scale * ((now[u] - before[u]) / h - (before[u] - older[u]) / h1);
            }
            self.residual[0] = 0.0;
            return Ok(match self.judge_estimate(core, h, false)? {
                Attempt::Done { error } => Attempt::Done { error: error.max(miss) },
                other => other,
            });
        }
        // A first step with no room for two stages is a few instants long. A node that
        // is somewhere else after it has jumped, and without a charge there nothing below
        // would tell. Where a jump ends is not for Newton's method to say: `cross` does.
        let bend = self.miss(&core.eq, &core.opt) * MISSED;
        if bend > REJECT {
            return Ok(Attempt::Inaccurate { error: bend });
        }
        // The error of backward Euler is half the change of the rate, passed
        // through the circuit.
        for u in 1..core.eq.len() {
            self.residual[u] = 0.5 * (self.rate1[u] - self.rate0[u]);
        }
        self.judge_estimate(core, t1 - self.from(), true)
    }

    /// Two implicit stages with one matrix, second order and L-stable. With a
    /// past, the trapezoidal rule followed by backward differences; right after
    /// a corner, where the old rates mean nothing, a method that does not use
    /// them.
    fn two_stages(&mut self, core: &mut Core, t1: f64, h: f64, s: Setting) -> Result<Attempt, Error> {
        let start = s.points < 2;
        let g = GAMMA;
        let alpha = 2.0 / (g * h);
        let n = core.eq.len();
        let keep = if start { 0.0 } else { 1.0 };
        self.inner.time = self.from() + if start { 0.5 * g * h } else { g * h };
        for u in 1..n {
            self.known[u] = -alpha * self.q0[u] - keep * self.rate0[u];
        }
        self.history.predict(s.points - 1, self.inner.time, &mut self.predicted);
        self.x1.copy_from_slice(&self.predicted);
        if start {
            // The currents at the start are known, and so are the derivatives.
            core.drive.at(self.from(), &mut self.estimate);
            core.drive.at(self.inner.time, &mut self.drive);
            for u in 1..n {
                self.residual[u] = self.drive[u] - self.estimate[u] - self.rate0[u];
            }
            self.residual[0] = 0.0;
            if self.factor(core, alpha)? && self.back(core, Of::Residual) {
                for (x, dx) in self.x1.iter_mut().zip(&self.dx) {
                    *x += dx;
                }
            }
        }
        self.first_stage = true;
        let r = self.newton(core, self.inner.time, alpha, true, None, s.compare);
        self.first_stage = false;
        if let Some(failed) = r?.failed() {
            return Ok(failed);
        }
        self.finish(core, alpha);
        self.inner.x.copy_from_slice(&self.x1);
        std::mem::swap(&mut self.inner.q, &mut self.q1);
        std::mem::swap(&mut self.inner.rate, &mut self.rate1);

        let (rest, w) = ((1.0 - g) * h, (1.0 - g) / g);
        let share = (1.0 - 0.5 * g) / (0.5 * g);
        for u in 1..n {
            self.known[u] = if start {
                -alpha * self.q0[u] - share * self.inner.rate[u]
            } else {
                -(1.0 + w) / rest * self.inner.q[u] + w * w / ((1.0 + w) * rest) * self.q0[u]
            };
        }
        let order = s.points.min(2);
        self.history.predict_after((self.inner.time, &self.inner.x), order, t1, &mut self.predicted);
        self.x1.copy_from_slice(&self.predicted);
        // The same matrix as before, unless the devices have changed.
        if let Some(failed) = self.newton(core, t1, alpha, false, None, s.compare)?.failed() {
            return Ok(failed);
        }
        self.finish(core, alpha);
        let c = 2.0 * 0.040440114519881;
        for u in 1..n {
            self.residual[u] = if start {
                // Against the first-order result that uses the inner rate only.
                alpha * 0.5 * g * h * (self.rate1[u] - self.inner.rate[u])
            } else {
                let bend = self.rate0[u] / g - self.inner.rate[u] / (g * (1.0 - g)) + self.rate1[u] / (1.0 - g);
                alpha * c * h * bend
            };
        }
        if start {
            let now = largest(core.eq.sys.n_nodes(), |u| self.x1[u].abs());
            self.floor = STARTING * greater(now, self.largest_node);
        }
        let judged = self.judge_estimate(core, h, start);
        let floor = std::mem::take(&mut self.floor);
        let judged = judged?;
        if let (true, Attempt::Done { error }) = (start, &judged) {
            // Voltages that just follow the sources have no error, whatever the
            // step. But others look at what happens between its ends.
            // Unless they jumped at the start: that bend does not go away with a
            // shorter step. Nor does one within an instant, for lack of a shorter step.
            let shorter = h >= 2.0 * self.instant(t1);
            self.floor = floor;
            let bend = self.miss(&core.eq, &core.opt) * (1.0 - 0.5 * g) / (2.0 - 0.5 * g);
            // After a jump the current is its average over the jump. A line no longer
            // than that one tells no more wrong about the charge than it did.
            let amps = if self.across && shorter && h > self.last {
                AMPS_AFTER_JUMP * self.amps(core, |u| self.x1[u] - self.predicted[u]) * (1.0 - 0.5 * g) / (2.0 - 0.5 * g)
            } else {
                0.0
            };
            self.floor = 0.0;
            let jumped = s.bend.is_some_and(|(longer, more)| bend > more * (h / longer).sqrt());
            self.bend = Some((h, bend));
            let error = (*error * CAUTION_FIRST).max(amps);
            return Ok(Attempt::Done { error: if jumped || !shorter { error } else { error.max(bend) } });
        }
        // The estimate knows nothing of a source without memory.
        self.history.predict(s.points - 1, t1, &mut self.predicted);
        let miss = self.miss(&core.eq, &core.opt) * MISSED;
        Ok(match judged {
            Attempt::Done { error } => Attempt::Done { error: error.max(miss) },
            other => other,
        })
    }

    /// Solve the equations at time `t`, starting from the guess in `x1`; `known`
    /// is set. Without `fresh`, the matrix factored last will do at first.
    ///
    /// With `part`, `x1` is the prediction of a whole step and that part of the
    /// distance to the solution is the step's error, which the first correction
    /// already tells roughly.
    fn newton(
        &mut self,
        core: &mut Core,
        t: f64,
        alpha: f64,
        fresh: bool,
        part: Option<f64>,
        compare: bool,
    ) -> Result<Newton, Error> {
        // Extrapolation can leave the range of numbers.
        if !finite(&self.x1) {
            return Ok(Newton::Failed);
        }
        core.drive.at(t, &mut self.drive);
        let linear = core.eq.sys.batches.is_empty();
        let settled = settled(&core.opt);
        // Derivatives of the step before will do if they did well there.
        let whole = part.is_some();
        // Where every voltage is still within a small part of the thermal voltage
        // of where the derivatives were taken, they are as good as new. Those of
        // the start are not used, whatever a discarded proposal has done since.
        let n = self.x1.len();
        let (x1, at, volts) = (&self.x1[..n], &self.slopes_at[..n], &self.volts[..n]);
        let same = whole && fresh && self.slopes_id > 0 && largest(n, |u| (x1[u] - at[u]).abs() * volts[u]) <= SAME;
        let old = same || whole && fresh && self.pace.known && self.pace.wait == 0
            && DRIFT * self.pace.ratio <= STALE
            && (DRIFT * self.pace.ratio).powi(2) * self.pace.first <= settled;
        let fresh = fresh && !old;
        let before = self.pace;
        if whole {
            self.pace.wait = self.pace.wait.saturating_sub(1);
            self.pace.known = false;
        }
        let mut first = 0.0;
        if old && !self.factor(core, alpha)? {
            return Ok(Newton::Failed);
        }
        let mut full = fresh;
        let mut last = f64::INFINITY;
        self.ahead.length_next = 0.0;
        let ahead = old && part.is_some_and(|p| p > 0.0);
        let mut moved = 0.0;
        if ahead {
            if !self.look_from_committed(core, t, alpha) {
                return Ok(Newton::Failed);
            }
            moved = self.largest_update(&core.eq, &core.opt);
        }
        // A shorter step brings the solution closer to the guess, except where
        // everything has to find its place first.
        let most = core.opt.itl4.max(2) * if self.history.len() < 2 { 5 } else { 1 } + 4;
        // Error of a step that is given up unless a careful look finds a solution.
        let mut hopeless = None;
        let mut solved = false;
        for k in 0..most {
            core.cancel.check()?;
            let limiting = if k == 0 && full { Limiting::Adopt } else { Limiting::On };
            let limited = self.evaluate(core, t, alpha, full, limiting);
            if limited && !full {
                // A switch is thrown: these are not the values at `x1`.
                full = true;
                last = f64::INFINITY;
                continue;
            }
            if full && !self.factor(core, alpha)? || !self.back(core, Of::Residual) {
                break;
            }
            let Core { eq, opt, .. } = core;
            if linear {
                // The solution of linear equations needs no second look.
                for (x, dx) in self.x1.iter_mut().zip(&self.dx) {
                    *x += dx;
                }
                if !finite(&self.x1) {
                    return Ok(Newton::Failed);
                }
                self.residual.fill(0.0);
                solved = true;
                break;
            }
            let update = self.largest_update(eq, opt);
            // By how much the next correction will be smaller than this one.
            let ratio = if last.is_finite() { (update / last).min(1.0) } else { 1.0 };
            if k == 0 {
                first = update;
            } else if k == 1 && whole && last.is_finite() {
                self.pace = Pace { first, ratio, known: true, ..self.pace };
            }
            if old && !same && k == 2 {
                self.pace.wait = PATIENCE;
            }
            // The size of a correction means something only if the derivatives
            // behind it do: they are new, or have just predicted one well.
            // Where neither holds, only a leftover next to nothing will do.
            // How far the devices were from the straight lines, compared with how far
            // the unknowns have moved: that tells about the derivatives as well.
            let turned = if ahead && k == 0 && !limited { self.largest_bend(eq, opt) / moved } else { 1.0 };
            let strict = if full || ratio.min(turned) <= PREDICTED { 1.0 } else if k == 0 { AT_REST } else { 0.0 };
            solved = !limited && strict > 0.0 && update <= settled && self.balances(core, alpha, full, strict);
            if solved && !core.eq.absorbs_nothing() {
                // A source's current has no such margin as the voltages: derivatives that
                // are not quite right leave less room for the correction they ask for.
                let doubt = if full {
                    0.0
                } else if ahead && k == 0 {
                    self.doubt(&core.eq, &core.opt, update)
                } else {
                    ratio
                };
                solved = self.sources_settled(core, alpha, greater(1.0 - doubt, AT_REST));
            }
            if solved {
                if whole && k == 0 {
                    // What was seen last goes on being believed.
                    self.pace.known = before.known;
                    self.pace.ratio = before.ratio;
                    self.pace.first = update;
                }
                break;
            }
            let grows = !limited && update > last.max(settled);
            // Far up a wall, a correction may be any number. It tells nothing about
            // the step, only about the point the prediction happened to hit.
            let wild = whole && k == 0 && !limited && update * core.opt.reltol > WILD;
            if grows && !wild {
                break;
            }
            for (x, dx) in self.x1.iter_mut().zip(&self.dx) {
                *x += dx;
            }
            if !finite(&self.x1) {
                break;
            }
            let Core { eq, opt, .. } = core;
            if let (0, false, Some(part)) = (k, limited, part) {
                let error = self.miss(eq, opt) * part;
                if wild {
                    hopeless = (error > REJECT).then_some(error);
                    break;
                }
                if error > REJECT {
                    return Ok(Newton::Hopeless { error });
                }
            }
            // Old derivatives do not lead far.
            let far = (k > 0 || !fresh) && update * opt.reltol > FAR;
            full = limited || far || (k > 0 && ratio > SLOW);
            if k == 0 && whole && !full && !old && self.pace.first > 0.0 {
                let r = (self.pace.ratio * update / self.pace.first).min(1.0);
                full = r * update > HURRY * settled;
            }
            last = if limited { f64::INFINITY } else { update };
        }
        if !solved && !linear {
            if self.retry || self.pace.futile == 0 {
                solved = self.careful(core, t, alpha, whole || self.first_stage)?;
                self.pace.futile = if solved { 0 } else { FUTILE };
            } else {
                self.pace.futile -= 1;
            }
        }
        if solved && ahead {
            let from = self.history.newest();
            // Up to the solution, although `x1` stays a last correction short of it.
            let rest = if linear { 0.0 } else { 1.0 };
            let points = self.x1.iter().zip(&self.dx).zip(from).zip(&self.ahead.straight);
            for (c, (((x, dx), x0), d)) in self.ahead.curve_next.iter_mut().zip(points) {
                *c = x + rest * dx - x0 - d;
            }
            self.ahead.length_next = t - self.from();
        }
        if !solved {
            return Ok(hopeless.map_or(Newton::Failed, |error| Newton::Hopeless { error }));
        }
        // Judged where the solution is accepted: on the way there Newton's
        // method may pass through regions that have nothing to do with it.
        let reference = if compare { self.signs.take() } else { None };
        let checked = self.check_signs(core, alpha, reference.as_ref());
        if compare {
            self.signs = reference;
        }
        match checked? {
            Signed::AsBefore => self.signs_next = None,
            Signed::Anew(signs) => self.signs_next = Some(signs),
            Signed::Wrong => return Ok(Newton::Unstable),
        }
        Ok(Newton::Solved)
    }

    /// Guess the solution at `t` with the matrix factored last. The prediction from the
    /// waveforms has to be evaluated to be of any use. At the committed point the
    /// currents are known, so there Newton's first correction costs no evaluation. It
    /// ignores the curvature of the devices, but that changes little from step to step:
    /// what it did in the last one, in proportion to the square of the step, is added.
    /// Where devices bend smoothly, the first evaluation then finds the solution.
    ///
    /// The straight lines know nothing of a device that contains the time, whose own
    /// changes are much larger. There the trend of the last two steps is continued.
    /// Elsewhere that amplifies noise: 2 % more work for the benchmark.
    fn look_from_committed(&mut self, core: &mut Core, t: f64, alpha: f64) -> bool {
        let n = self.x1.len();
        // Slices of one length spare a check at every access. In small circuits it shows.
        let (now, before) = (&self.drive[..n], &self.drive0[..n]);
        let (current, q, known) = (&self.current_there[..n], &self.charge_there[..n], &self.known[..n]);
        for (u, r) in self.residual[..n].iter_mut().enumerate() {
            *r = now[u] - before[u] + current[u] + alpha * q[u] + known[u];
        }
        self.residual[0] = 0.0;
        if !self.back(core, Of::Residual) {
            return false;
        }
        let a = &mut self.ahead;
        a.straight.copy_from_slice(&self.dx);
        let h = t - self.history.time(0);
        let square = |length: f64| if length > 0.0 { (h / length) * (h / length) } else { 0.0 };
        let trend = if self.acts_by_itself && a.length > 0.0 && a.length_older > 0.0 {
            (h + a.length) / (a.length + a.length_older)
        } else {
            0.0
        };
        let (last, older) = ((1.0 + trend) * square(a.length), trend * square(a.length_older));
        let (from, curve, curve_older) = (&self.history.newest()[..n], &a.curve[..n], &a.curve_older[..n]);
        let (next, dx, x1) = (&mut a.curve_next[..n], &mut self.dx[..n], &mut self.x1[..n]);
        for u in 0..n {
            next[u] = last * curve[u] - older * curve_older[u];
            dx[u] += next[u];
            x1[u] = from[u] + dx[u];
        }
        true
    }

    /// Evaluate all devices at `x1`, with their derivatives if `full`, and sum up
    /// what is left over at each node. Returns whether the values belong to
    /// another point, because a device limited its voltages or was switched.
    fn evaluate(&mut self, core: &mut Core, t: f64, alpha: f64, full: bool, limiting: Limiting) -> bool {
        let Core { eq, opt, pool, stats, .. } = core;
        let mode = Mode { time: t, charges: true, derivatives: full, sums: false, limiting, hold: self.hold, gmin: opt.gmin };
        if full && !std::mem::replace(&mut self.written, true) {
            std::mem::swap(&mut self.values.slopes, &mut self.slopes_kept);
            std::mem::swap(&mut self.slopes_id, &mut self.kept_id);
            std::mem::swap(&mut self.slopes_at, &mut self.kept_at);
        }
        if full {
            self.last_id += 1;
            self.slopes_id = self.last_id;
            self.slopes_at.copy_from_slice(&self.x1);
        }
        self.moved = false;
        let flags = eq.eval(&self.x1, &self.drive, mode, &mut self.values, pool);
        if full {
            stats.evaluations += 1;
        } else {
            stats.checks += 1;
        }
        let v = &self.values;
        let terms = v.current.iter().zip(&v.charge).zip(&self.known);
        for (r, ((i, q), known)) in self.residual.iter_mut().zip(terms) {
            *r = i + alpha * q + known;
        }
        self.residual[0] = 0.0;
        flags.limited
    }

    /// Whether the devices balance at `x1`, where they have just been evaluated,
    /// to that part of the tolerance. `fresh`: with their derivatives.
    fn balances(&self, core: &Core, alpha: f64, fresh: bool, part: f64) -> bool {
        let reltol = core.opt.reltol;
        let step = Step { alpha, known: &self.known, leftover: part * (LEFTOVER * reltol).min(0.05).max(reltol) };
        core.eq.balances(&self.x1, &self.drive, &self.values, &self.residual, Some(step), fresh, part * reltol, |_| false)
    }
    /// The same for the currents of sources, which have no part in the size of a
    /// correction. See [`Equations::sources_settled`].
    fn sources_settled(&mut self, core: &mut Core, alpha: f64, part: f64) -> bool {
        self.move_charges(core, alpha);
        self.scratch.copy_from_slice(&self.left);
        let step = Step { alpha, known: &self.known, leftover: part * core.opt.reltol };
        core.eq.sources_settled(&self.x1, &self.dx, &self.drive, &self.values, &mut self.scratch, step)
    }
    /// The charges at the solution that the last correction leads to, and what is left over
    /// at each node with them. A source that holds a node takes that up: 1 nV that a node is
    /// behind its source is 0.1 mA into 1 nF in a step of 1e-14 s.
    fn move_charges(&mut self, core: &mut Core, alpha: f64) {
        if std::mem::replace(&mut self.moved, true) {
            return;
        }
        core.eq.charges_after(&mut self.values, &self.dx, &mut self.q1, &mut core.pool);
        let terms = self.residual.iter().zip(&self.q1).zip(&self.values.charge);
        for (left, ((r, q), at)) in self.left.iter_mut().zip(terms) {
            *left = r + alpha * (q - at);
        }
    }

    /// Newton's method from the last known point instead of the prediction, with
    /// steps short enough that each one helps.
    ///
    /// On a steep exponential a full step ends far up the wall, where the
    /// derivatives lead back by one e-fold at a time. What tells is the correction
    /// that the *same* derivatives ask for after the step: if it is not smaller
    /// than the one before, the step was too long (the natural monotonicity test,
    /// P. Deuflhard, Newton Methods for Nonlinear Problems, section 3.3). That
    /// needs values only, no scale for currents, and no knowledge of the devices.
    fn careful(&mut self, core: &mut Core, t: f64, alpha: f64, from_committed: bool) -> Result<bool, Error> {
        let settled = settled(&core.opt);
        if from_committed {
            self.x1.copy_from_slice(self.history.newest());
        } else {
            self.x1.copy_from_slice(&self.inner.x);
        }
        let n = self.x1.len();
        // The scale stays the same throughout, or progress could not be told.
        let scale: Vec<f64> = (0..n)
            .map(|u| self.counts[u] / (core.opt.reltol * self.x1[u].abs().max(REACHED * self.size[u]) + core.eq.least[u]))
            .collect();
        let norm = |d: &[f64]| d.iter().zip(&scale).map(|(d, s)| d.abs() * s).fold(0.0, |a, b| if b > a || b.is_nan() { b } else { a });
        let mut length = 1.0f64;
        let mut work = 0;
        let mut have = false;
        let mut start = vec![0.0; n];
        let mut step = vec![0.0; n];
        let mut size = 0.0;
        let mut best = f64::INFINITY;
        while work < MOST_CAREFUL {
            core.cancel.check()?;
            if !have {
                work += 1;
                let limited = self.evaluate(core, t, alpha, true, Limiting::Adopt);
                if !self.factor(core, alpha)? || !self.back(core, Of::Residual) {
                    return Ok(false);
                }
                size = norm(&self.dx);
                if length < 0.2 && size > RECEDING * best {
                    return Ok(false);
                }
                best = best.min(size);
                if !limited && self.largest_update(&core.eq, &core.opt) <= settled && self.balances(core, alpha, true, 1.0) {
                    return Ok(true);
                }
            }
            start.copy_from_slice(&self.x1);
            step.copy_from_slice(&self.dx);
            length = (4.0 * length).min(1.0);
            loop {
                for ((x, a), d) in self.x1.iter_mut().zip(&start).zip(&step) {
                    *x = a + length * d;
                }
                if length < SHORTEST || work >= MOST_CAREFUL {
                    return Ok(false);
                }
                core.cancel.check()?;
                work += 1;
                let limited = self.evaluate(core, t, alpha, false, Limiting::On);
                if limited {
                    // A switch is thrown: another circuit from here on.
                    have = false;
                    break;
                }
                let ok = self.back(core, Of::Residual);
                let now = norm(&self.dx);
                if ok && now <= (1.0 - 0.25 * length) * size {
                    // Good derivatives go on being used.
                    have = now <= SLOW * size;
                    if have {
                        size = now;
                        if self.largest_update(&core.eq, &core.opt) <= settled && self.balances(core, alpha, false, 1.0) {
                            return Ok(true);
                        }
                    }
                    break;
                }
                length *= if ok && now.is_finite() { 0.5 } else { 0.1 };
            }
        }
        Ok(false)
    }

    /// Compare the signs of the pivots with those for short steps.
    fn check_signs(
        &mut self,
        core: &mut Core,
        alpha: f64,
        reference: Option<&Reference>,
    ) -> Result<Signed, Error> {
        let now = self.solver.signs();
        if reference.is_some_and(|r| *now == r.short || r.also.as_ref() == Some(now)) {
            return Ok(Signed::AsBefore);
        }
        let now = now.clone();
        let Some(r) = reference else { return Ok(Signed::Anew(Reference { short: now, also: None })) };
        if now.determinant_is_negative() != r.short.determinant_is_negative() {
            return Ok(Signed::Wrong);
        }
        if !now.comparable(&r.short) {
            return Ok(Signed::Anew(Reference { short: now, also: None }));
        }
        // An even number of pivots have changed. Look at shorter and shorter steps
        // with the present derivatives until the signs are the old ones, or no
        // mode can possibly be so fast.
        let sizes = self.solver.pivot_sizes();
        let (mut top, mut short) = (alpha, now.clone());
        for _ in 0..4 {
            top *= 4.0;
            if !self.factor(core, top)? || !now.comparable(self.solver.signs()) {
                return Ok(Signed::Wrong);
            }
            short = self.solver.signs().clone();
            if short == r.short {
                break;
            }
        }
        // Then find where in between each pivot changed. A mode takes one through
        // zero. If another goes through infinity there, no mode is involved.
        let sizes: Vec<f64> = sizes.iter().zip(self.solver.pivot_sizes()).map(|(a, b)| a * b).collect();
        let mut modes = 0;
        let mut open = vec![((alpha, now.clone()), (top, short.clone()))];
        while let Some((low, high)) = open.pop() {
            if low.1 == high.1 {
                continue;
            }
            let middle = (low.0 * high.0).sqrt();
            if !self.factor(core, middle)? || !now.comparable(self.solver.signs()) {
                return Ok(Signed::Wrong);
            }
            if high.0 > 1.02 * low.0 {
                let middle = (middle, self.solver.signs().clone());
                open.extend([(low, middle.clone()), (middle, high)]);
                continue;
            }
            let here = self.solver.pivot_sizes();
            modes += low.1.differences(&high.1).map(|k| if here[k] * here[k] < sizes[k] { 1 } else { -1 }).sum::<i32>();
        }
        // The caller needs the factors for this step.
        if modes != 0 || !self.factor(core, alpha)? || self.solver.signs() != &now {
            return Ok(Signed::Wrong);
        }
        Ok(Signed::Anew(Reference { short, also: Some(now) }))
    }

    /// Factor the matrix with the derivatives at hand. Returns false if it is
    /// singular.
    fn factor(&mut self, core: &mut Core, alpha: f64) -> Result<bool, Error> {
        if self.factored == Some((self.slopes_id, alpha)) {
            return Ok(true);
        }
        self.factored = None;
        let Core { eq, pool, .. } = core;
        if !self.reduced.matrix(eq, &self.values, alpha, &mut self.solver.a, pool) {
            return Ok(false);
        }
        match self.solver.factor(&self.reduced.pattern) {
            Ok(()) => {
                self.factored = Some((self.slopes_id, alpha));
                Ok(true)
            }
            // A shorter step makes the matrix better conditioned.
            Err(LuError::Singular { .. } | LuError::NotFinite { .. }) => Ok(false),
            Err(e) => Err(explain(&eq.sys, |k| self.reduced.unknown[k as usize], e)),
        }
    }

    /// Solve with the last factors. Returns false if there is no finite result.
    fn back(&mut self, core: &mut Core, of: Of) -> bool {
        let Core { eq, pool, stats, .. } = core;
        self.reduced.reduce(eq, &self.residual, &mut self.rhs, pool);
        if self.solver.solve(&mut self.rhs, stats).is_err() {
            return false;
        }
        let out = match of {
            Of::Residual => &mut self.dx,
            Of::Estimate => &mut self.estimate,
        };
        self.reduced.expand(eq, &self.rhs, out, pool);
        out.iter_mut().for_each(|d| *d = -*d);
        finite(out)
    }

    /// Charges and their rates at the final solution. The currents balance there
    /// within the tolerance only. Moving the charges by what the last correction
    /// asks for, though not the voltages, makes up for the rest, so no charge is
    /// lost however many steps are taken. That holds for the correction as a whole. A
    /// limit at each node, however well meant, gives the plates of a capacitor
    /// different charges, and the next short step has to drive the difference
    /// through whatever is in series.
    fn finish(&mut self, core: &mut Core, alpha: f64) {
        self.move_charges(core, alpha);
        if core.eq.sys.batches.is_empty() {
            // The solution of linear equations is exact, and `x1` is there already.
            self.left.fill(0.0);
            self.values.charge.copy_from_slice(&self.q1);
        } else {
            core.eq.absorb(&mut self.x1, &mut self.left);
        }
        for ((rate, q), known) in self.rate1.iter_mut().zip(&self.q1).zip(&self.known) {
            *rate = alpha * q + known;
        }
    }

    /// Remember what the devices do at the point that is committed.
    fn keep_point(&mut self) {
        for (current, (left, rate)) in self.current_there.iter_mut().zip(self.left.iter().zip(&self.rate1)) {
            *current = left - rate;
        }
        self.charge_there.copy_from_slice(&self.values.charge);
    }

    /// Largest correction, in units of the tolerance.
    fn largest_update(&self, eq: &Equations, opt: &Options) -> f64 {
        let dx = &self.dx[..self.x1.len()];
        self.largest_of(eq, opt, |u| dx[u])
    }
    /// The same for what the devices add to the way along the straight lines.
    fn largest_bend(&self, eq: &Equations, opt: &Options) -> f64 {
        let (dx, curve) = (&self.dx[..self.x1.len()], &self.ahead.curve_next[..self.x1.len()]);
        self.largest_of(eq, opt, |u| curve[u] + dx[u])
    }
    /// Part of the first correction after a look from the committed point that may be wrong,
    /// where `update` is its size. Along the way a slope has changed by about twice as much as
    /// the straight line was wrong. Taken at each unknown by itself: one that has moved far
    /// tells nothing about the devices at another.
    fn doubt(&self, eq: &Equations, opt: &Options, update: f64) -> f64 {
        let (curve, straight) = (&self.ahead.curve_next, &self.ahead.straight);
        let wrong = self.largest_of(eq, opt, |u| {
            let (dx, bend) = (self.dx[u].abs(), 2.0 * (curve[u] + self.dx[u]).abs());
            if bend < straight[u].abs() { dx * bend / straight[u].abs() } else { dx }
        });
        if wrong > 0.0 { wrong / update } else { 0.0 }
    }
    #[inline(always)]
    fn largest_of(&self, eq: &Equations, opt: &Options, d: impl Fn(usize) -> f64) -> f64 {
        let n = self.x1.len();
        let (x1, size, counts, least) = (&self.x1[..n], &self.size[..n], &self.counts[..n], &eq.least[..n]);
        largest(n, |u| {
            let size = greater(x1[u].abs(), REACHED * size[u]);
            d(u).abs() * counts[u] / (opt.reltol * size + least[u])
        })
    }
    /// Largest of the given errors in units of what a step may be wrong by.
    /// Accuracy is judged by the largest value that an unknown has reached.
    fn worst(&self, eq: &Equations, opt: &Options, error: impl Fn(usize) -> f64) -> f64 {
        let n = self.x1.len();
        let (x1, size, counts, least) = (&self.x1[..n], &self.size[..n], &self.counts[..n], &eq.least[..n]);
        let worst = largest(n, |u| {
            let size = greater(greater(size[u], x1[u].abs()), self.floor);
            error(u).abs() * counts[u] / (opt.reltol * size + least[u])
        });
        worst / opt.trtol
    }
    /// The largest error of a source's current, in the units of [`Stepper::worst`]. Its
    /// size is the largest it has had, or the largest single current now at the node it
    /// flows into: what is left of amperes that cancel there is no better than they are.
    fn amps(&self, core: &Core, error: impl Fn(usize) -> f64) -> f64 {
        let (eq, opt) = (&core.eq, &core.opt);
        let mut worst = 0.0;
        for (u, nodes) in &self.sources {
            let u = *u as usize;
            let error = error(u).abs();
            let within = |scale: f64| error / (opt.reltol * scale + eq.least[u]);
            let own = greater(self.size[u], self.x1[u].abs());
            // Rarely needed.
            if within(own) > worst {
                let at = |r: &Unknown| eq.largest_current(*r as usize, &self.x1, &self.drive, &self.values).max(self.rate1[*r as usize].abs());
                worst = greater(within(own.max(nodes.iter().map(at).fold(f64::INFINITY, f64::min))), worst);
            }
        }
        worst / opt.trtol
    }
    /// Distance between solution and prediction.
    fn miss(&self, eq: &Equations, opt: &Options) -> f64 {
        let (x1, predicted) = (&self.x1[..], &self.predicted[..self.x1.len()]);
        // Nothing passes with more than `STRAIGHT`, whatever `reltol` is.
        let loose = greater(1.0, opt.reltol * opt.trtol / (MISSED * STRAIGHT));
        loose * self.worst(eq, opt, |u| x1[u] - predicted[u])
    }
    /// The error of a step of length `h` whose cause, as a current, is in `residual`. In a
    /// `first` step the currents of sources do not count: one that grows from nothing is
    /// off by a part of itself that does not shrink with the step.
    fn judge_estimate(&mut self, core: &mut Core, h: f64, first: bool) -> Result<Attempt, Error> {
        if !self.back(core, Of::Estimate) {
            return Ok(Attempt::Diverged);
        }
        let volts = self.worst(&core.eq, &core.opt, |u| self.estimate[u]);
        let amps = if first { 0.0 } else { AMPS * self.amps(core, |u| self.estimate[u]) };
        if amps > REJECT && h <= LEAP * self.leap {
            return Ok(Attempt::Done { error: volts });
        }
        if amps > REJECT {
            self.leap = greater(self.leap, h);
        } else if h >= self.leap {
            self.leap = 0.0;
        }
        Ok(Attempt::Done { error: greater(volts, amps) })
    }

    /// The unknown with the largest error in the last step, for its size: the error control
    /// keeps the steps short because of it. `None` if that error is next to nothing. Then
    /// something else keeps them short, and only rounding would pick the name.
    pub fn hardest(&self, eq: &Equations, opt: &Options) -> Option<Unknown> {
        let error = |u: usize| {
            let error = greater(self.estimate[u].abs(), MISSED * (self.x1[u] - self.predicted[u]).abs());
            let size = greater(self.size[u], self.x1[u].abs());
            error * self.counts[u] / (opt.reltol * size + eq.least[u]) / opt.trtol
        };
        let worst = (1..eq.len()).max_by(|&a, &b| error(a).total_cmp(&error(b)))?;
        (error(worst) > NOTHING).then_some(worst as Unknown)
    }

    /// Devices go on changing their states at one moment.
    fn restless(&self, core: &Core) -> Error {
        let moved = |u: usize| (self.x1[u] - self.predicted[u]).abs() * self.volts[u];
        let most = (1..core.eq.len()).max_by(|&a, &b| moved(a).total_cmp(&moved(b))).unwrap_or(0);
        Error::Restless { time: self.time, unknown: describe(&core.eq.sys, most as Unknown) }
    }
    /// No step leads on. `broken`: on the way, some device had no value.
    fn stuck(&self, eq: &Equations, opt: &Options, broken: Option<Error>) -> Error {
        if let Some(e) = broken {
            return Error::StepTooSmall { time: self.time, unknown: e.to_string() };
        }
        let bad = |u: usize| self.dx[u].abs() / tolerance(eq, opt, u, self.x1[u].abs());
        let worst = (1..eq.len()).max_by(|&a, &b| bad(a).total_cmp(&bad(b))).unwrap_or(0);
        Error::StepTooSmall { time: self.time, unknown: describe(&eq.sys, worst as Unknown) }
    }
}

/// What a solution of the linear equations is for.
enum Of {
    Residual,
    Estimate,
}

/// Outcome of a look at the signs of the pivots.
enum Signed {
    AsBefore,
    /// Compare with these from now on.
    Anew(Reference),
    /// Some mode grows so fast that this step would turn it round.
    Wrong,
}

enum Newton {
    Solved,
    /// Not solved: the step is so wrong that this does not matter.
    Hopeless { error: f64 },
    Failed,
    Unstable,
}

impl Newton {
    /// What an attempt that needed the solution comes to without it.
    fn failed(self) -> Option<Attempt> {
        match self {
            Newton::Solved => None,
            Newton::Hopeless { error } => Some(Attempt::Inaccurate { error }),
            Newton::Failed => Some(Attempt::Diverged),
            Newton::Unstable => Some(Attempt::Unstable),
        }
    }
}

/// Factor on the step that would just meet the error limit.
fn growth(error: f64, order: usize) -> f64 {
    // The same without the power, which most steps of a quiet circuit do not need.
    if error < 0.03 && order <= 2 {
        return MAX_GROWTH;
    }
    (SAFETY * sumac_num::math::exp(sumac_num::math::ln(error.max(1e-9)) * (-1.0 / (order as f64 + 1.0)))).min(MAX_GROWTH)
}

#[inline(always)]
fn greater(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// Largest of `n` numbers that are not negative.
#[inline(always)]
fn largest(n: usize, f: impl Fn(usize) -> f64) -> f64 {
    let mut most = [0.0; 4];
    let whole = n - n % 4;
    for k in (0..whole).step_by(4) {
        for (l, m) in most.iter_mut().enumerate() {
            *m = greater(f(k + l), *m);
        }
    }
    (whole..n).map(f).chain(most).fold(0.0, f64::max)
}
