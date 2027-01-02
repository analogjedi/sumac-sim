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

pub(crate) mod drawn;
mod event;
mod jump;
mod newton;
pub(crate) mod point;
mod rows;

use crate::drive::Drive;
use crate::equations::{Equations, Hold, Mode, NoisyUndeclared, Slopes, Values, Way};
use crate::follow::{coupled, Coupled, Follow};
use crate::history::{cubic, History};
use crate::joined::Links;
use crate::op::tolerance;
use crate::reduced::Reduced;
use crate::solver::{describe, finite, Reference, Solver};
use crate::time::{instant, RESOLUTION};
use crate::{Core, Error, ErrorTerm, Place, SetBy, SolveFor};
use drawn::{Breaks, Drawing, Growth};
use event::{Before, Change, Search};
use sumac_circuit::{Integration, Options, Preset};
use sumac_device::{Limiting, Unknown, UnknownKind};
use sumac_num::math;
use jump::{Crossing, Departure, TakenBack};
use newton::{Ahead, Of, Pace};
use point::{settled, REACHED};
pub use rows::{Mark, Row};
use rows::Rows;

/// How fast a step may grow over the one before it. Second-order Gear is stable
/// only up to 2.41.
const MAX_GROWTH: f64 = 2.5;
const MAX_GROWTH_GEAR: f64 = 2.0;
/// Steps aim at this fraction of the longest one the error limit allows.
const SAFETY: f64 = 0.8;
/// Redoing a step costs more than a slightly larger error is worth. Beyond this
/// many times the limit it is redone.
const REJECT: f64 = 1.5;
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
/// So many refusals for the current of a source, and none that long has passed since the first:
/// then what refuses may be rounding, and no more digits are asked for than a charge has. If that
/// were so from the first step on, three rows of tests/families would get worse (`pump`, `unseen`).
/// With 4 and with 64 none does, and the runs that need this take as many steps, to 3 %.
const REFUSALS: u32 = 16;
/// A rate rings if its last three changes have alternating signs and each is more than
/// this many times `reltol` of the largest current at the node. From 1 to 30 the
/// families come out right and the benchmark takes the same work. Without the cure 11 of 27
/// clamps show 3 to 65 % too much or too little current, and some runs of the benchmark
/// take minutes for a second.
const RINGS: f64 = 1.0;
/// A first step begins with the shortest of this many that were right after the last
/// corners. Forgetting them costs 4 %, 1 costs 1 %, and 4 are no better.
const RECALL: usize = 2;
/// But never with fewer instants than this, nor with so few that a rate over them, which is
/// the voltage of a coil, is known worse than to `KNOWN` times `reltol`. No solution would
/// pass then, nor in a shorter step. With `FEWEST` alone random circuits of coupled coils,
/// ideal switches and ideal diodes took 100,000 to 3 million steps at a `reltol` of 1e-6,
/// with both they take 800 to 19,000.
const FEWEST: f64 = 10.0;
const KNOWN: f64 = 0.1;
/// Changes of state one after the other at one moment, as in a chain of comparators.
/// More than that go round in a circle.
const CASCADE: u32 = 1000;
/// So many steps after a corner a step that cannot be drawn is taken for a kink.
const SMOOTH: u32 = 8;
/// Two points closer together than this part of the step before say more about
/// rounding than about the waveform.
const CLOSE: f64 = 0.02;
/// The charge of a node is a sum, rounded to this part of its terms. A rate over a step is no
/// better than that over the length of the step.
const ROUNDED_CHARGE: f64 = 16.0 * f64::EPSILON;
/// An error below this keeps no step of second order from growing as fast as any may.
const QUIET: f64 = 0.03;
/// Where a corner has bent the waveforms, the first step after it may be too long to show
/// what the corner has set in motion. That is so if one of the next `BLIND_FOR` steps has to
/// be shorter than that one by the factor `BLIND`. It is worth telling where a node was found
/// more than `BENT` tolerances from where it was expected, and in a step longer than the part
/// `SEEN` of the longest: what happens in less shows in no waveform. In tests/families such
/// steps take 5e-3 of the longest or more, and 1e-4 where a regulator is started with `uic`.
const BLIND_FOR: u32 = 3;
const BLIND: f64 = 16.0;
const BENT: f64 = 10.0;
const SEEN: f64 = 1e-3;
/// Under `preset=fast` something rings if the voltage of a coil turns round so many times in undrawn
/// steps, each time after at most `SWIFT` times the steps that a sine takes for it whose error sets
/// the pace. 2 and 4 turns make little difference to resonant converters, flybacks and rectifiers.
const TURNS: u32 = 3;
const SWIFT: f64 = 1.5;
/// Drawn steps damp what rings. They go on until a step is this many times as long as the last undrawn
/// one, or has no error to speak of.
const DAMPED: f64 = 8.0;
/// But what rings on by itself is only followed at a higher price. So the first trial ends after so
/// many steps if none has become longer by the factor `PAYS`, which is what a drawn step costs more.
/// Each trial that fails makes the next twice as long, up to `LONGEST_TRIAL`, and after `PAUSE` times
/// as many undrawn steps. A flyback with a leakage of 1.5 % needs 300.
const TRIAL: u32 = 32;
const LONGEST_TRIAL: u32 = 512;
const PAYS: f64 = 1.5;
const PAUSE: u32 = 4;
/// Up to this part of the run an instant is as long as at this part of it.
const EARLY: f64 = 1e-2;
/// See `Stepper::floor`: this part of the largest voltage in the circuit.
const STARTING: f64 = 1e-2;
/// How the currents of two coupled coils differ is told by the flux that leaks between them, which is
/// what is left of two fluxes that are almost the same. So rounding moves the current of one by this
/// part of what the other's makes there, divided by the part that leaks: beside 100 A, with a coupling
/// of 0.9999, by 1e-10 A. A coil in which nothing flows yet would be asked for a tenth of `abstol`. The
/// starts in crates/sumac/tests/coils.rs show 0.9 to 1.4 units in the last place.
const SHARED: f64 = 4.0 * f64::EPSILON;
/// But a coil has never to be larger than this part of what the other makes there, however little leaks.
const MOST_SHARED: f64 = 1e-2;
/// A capacitor of so many farads between two nodes is kept out of the sums in the matrix, see
/// [`crate::joined`], if in the shortest step these sums would lose this conductance: then a tenth of
/// what a megohm conducts would be rounding. Smaller ones than a nanofarad belong to chips, where
/// nothing hangs on so little, and the matrix of their circuits stays as it is.
const LARGE: f64 = 1e-9;
const LOST: f64 = 1e-7;
/// It stays in them where a resistor ties its plates to ground so well that what is lost moves them by
/// less than this part of `reltol`.
const UNMOVED: f64 = 0.1;
/// So many times the shortest step has room for two stages.
const STAGES: f64 = 1.0 / 0.29;
/// A first step that is tried because a shorter one was worse is so many times as long as the last,
/// and has to have less than this part of its error, or no longer one is tried: see [`Refused`]. What
/// has settled leaves an error that falls at least as the step grows, which would be a quarter.
const LONGER: f64 = 4.0;
const SETTLES: f64 = 0.5;
/// An error of this part of the limit has no say in the length of the next step. Where the
/// error control sets the pace the largest is a tenth of the limit and more, rarely less than
/// a thousandth. Where Newton's method does, a creeping clamp left 1e-5.
const NOTHING: f64 = 1e-3;
/// Inner point of the two-stage methods: both stages then share one matrix.
const GAMMA: f64 = 2.0 - std::f64::consts::SQRT_2;
/// Volts, amperes or kelvins beyond which nothing is computed. The size alone is tested: what grows without
/// bound gets there, and so does a circuit that is meant to be that large, which is stopped as well. Numbers end at
/// 1.8e308, and the products that a step adds up end before that. From 5e302 V on the rows of a network that
/// grows tenfold in 25 fs went up and down by chance and changed their sign, where 1e294 V had been right.
const RUNAWAY: f64 = 1e200;

/// The currents that do not count because they have no flux of their own, each with the nodes
/// that it flows into. A source with an expression has its wiring in a batch of devices: one
/// that seems to flow nowhere is held to no tolerance, see [`Stepper::through`].
fn free_currents(eq: &Equations, counts: &[f64]) -> Vec<(Unknown, Vec<Unknown>)> {
    let mut into: Vec<Vec<Unknown>> = vec![Vec::new(); eq.len()];
    let mut flows = |row: Unknown, col: Unknown| {
        let nodes = &mut into[col as usize];
        if counts[col as usize] == 0.0 && row != 0 && eq.sys.kind(row) == UnknownKind::Voltage && !nodes.contains(&row) {
            nodes.push(row);
        }
    };
    eq.sys.stamps.iter().filter(|s| s.g != 0.0).for_each(|s| flows(s.row, s.col));
    for t in eq.sys.batches.iter().map(|b| b.topology()) {
        for local in t.index.chunks_exact(t.n_local) {
            t.jacobian.iter().for_each(|&(r, c)| flows(local[r as usize], local[c as usize]));
        }
    }
    let each = into.into_iter().enumerate().skip(1).filter(|(u, _)| counts[*u] == 0.0);
    each.map(|(u, nodes)| (u as Unknown, nodes)).collect()
}

/// The voltages in `x`, but across capacitors those that they are `given`, if any are: the charges of a start are
/// counted from there. Of capacitors in a ring the last one gets what the others leave.
fn as_charged(eq: &Equations, x: &[f64], given: bool) -> Vec<f64> {
    let mut there = x.to_vec();
    if !given {
        return there;
    }
    // Nodes that hang together so far, by the name of one of them.
    let mut part: Vec<usize> = (0..there.len()).collect();
    for &(p, n, v, _) in &eq.sys.capacitor_ics {
        let (mut moves, mut stays, mut by) = (part[p as usize], part[n as usize], v - (there[p as usize] - there[n as usize]));
        if moves == stays {
            continue;
        }
        if moves == part[0] {
            (moves, stays, by) = (stays, moves, -by);
        }
        for u in (0..part.len()).filter(|&u| part[u] == moves).collect::<Vec<_>>() {
            part[u] = stays;
            there[u] += by;
        }
    }
    there
}

/// Pairs of coupled coils, and the size that the first has at least for each ampere in the second:
/// so much that a correction by what rounding does is small enough. See [`SHARED`].
fn shared_sizes(eq: &Equations, opt: &Options) -> Vec<(usize, usize, f64)> {
    let asked = opt.reltol * REACHED * settled(opt);
    let size = |c: &Coupled| c.worth * (SHARED / (math::max(c.leaks, 0.0) * asked)).min(MOST_SHARED);
    coupled(eq).iter().map(|c| (c.coil, c.other, size(c))).collect()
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

/// How far a wave may leave the straight line between the ends of a step, as a part of its
/// size: 10 %, 2.4 % and 0.52 % with `reltol` at 1e-2, 1e-3 and 1e-4.
///
/// The trapezoidal rule puts that line between the ends. A sine wave whose steps just meet
/// the error limit, `h^3 w^3 / 12 = trtol reltol`, leaves it by `h^2 w^2 / 8`. The same is
/// allowed to the waves of sources, so what the error control follows anyway is not
/// affected.
fn unseen(opt: &Options) -> f64 {
    let error = 12.0 * opt.trtol * opt.reltol;
    (sumac_num::math::exp(sumac_num::math::ln(error) * (2.0 / 3.0)) / 8.0).min(0.1)
}

/// See [`SWIFT`]. A sine wave whose steps just meet the error limit, `h^3 w^3 / 12 = trtol reltol`,
/// takes `pi / (w h)` of them to turn round: 3, 7 and 15 with `reltol` at 1e-2, 1e-3 and 1e-4.
fn half_wave(opt: &Options) -> u32 {
    let part = sumac_num::math::exp(sumac_num::math::ln(12.0 * opt.trtol * opt.reltol) / 3.0);
    (SWIFT * std::f64::consts::PI / part).ceil().min(1e3) as u32
}

pub(crate) struct Stepper {
    pub time: f64,
    /// Steps end with the currents that belong to their end: see [`drawn`].
    draws: bool,
    /// Under `preset=fast` with `method=trap` and time-free charges, steps can be drawn.
    can_fast_draw: bool,
    /// Under `preset=fast`, draw smooth interior steps while `Watch` tracks a high-Q oscillation.
    fast_draws: bool,
    /// Under `preset=fast`, draw steps after a corner, jump, switch or reflection until settled.
    fast_burst: bool,
    burst_drawn: u32,
    /// See [`Stepper::ringing`]: the coils, and what their voltages have done in undrawn steps.
    turns: Vec<(usize, Turns)>,
    damping: Damping,
    /// The most steps between two turns of what rings: see [`SWIFT`].
    half_wave: u32,
    /// Whether the present attempt in `try_steps` uses the drawn path.
    drawing_now: bool,
    /// Whether the last committed step was drawn (or a jump/settling level step).
    last_step_drawn: bool,
    /// Whether `source_charges` coulomb accounting is active (`preset=fast` with `method=trap`).
    tracks_sources: bool,
    /// Whether the last step ended at a jump, under `preset=fast` with `method=trap`.
    just_switched: bool,
    record_start: f64,
    undrawn_recorded_steps: u64,
    /// Its work space, in place between the steps.
    drawing: Option<Box<Drawing>>,
    /// Whether the end of the present attempt is drawn.
    is_drawn: bool,
    /// The error of the last first step that was drawn, by its voltages alone.
    first_volts: f64,
    /// The present attempt is a first step, and none shorter has room for two stages.
    shortest_first: bool,
    /// Over how short a step the rates were found that the present attempt begins with, those of the
    /// last point and, where it looks at them, of the one before. Infinite if it needs none.
    rates_from: f64,
    /// Length of the step that ended at the point before the last one.
    last_but_one: f64,
    breaks: Breaks,
    /// For looks at devices that contain the time beside the present one.
    beside: Option<Box<Values>>,
    /// Timestamp at which `values` was most recently evaluated.
    evaluated_time: f64,
    /// Sign-reversal and fruitless-search tracker for unknowns whose undeclared
    /// remainder oscillates or stays within tolerance around an operating value.
    noisy_undeclared: Vec<Option<NoisyUndeclared>>,
    /// The same at the committed point: a proposal that is given up leaves no mark.
    noisy_kept: Vec<Option<NoisyUndeclared>>,
    /// See [`Proposal::quiet`]: the same for the step that led to the committed point.
    quiet: bool,
    /// Slopes of all unknowns at the committed point, if the last step was drawn.
    slope0: Vec<f64>,
    slopes_known: bool,
    /// See [`Proposal::may_ring`]: the same for the step that led to the committed point.
    may_ring: bool,
    /// What the run hands out, if somebody wants it.
    rows: Option<Rows>,
    /// Steps since the last corner, whatever made it one.
    since: u32,
    /// The rates at the committed point are those that follow from it, though no point before it
    /// tells anything: what has jumped there has settled.
    settled: bool,
    /// The last step, and the one to try next.
    last: f64,
    h: f64,
    max_step: f64,
    /// And no step is longer than this, for the sake of an oscillation that no error shows.
    held: f64,
    /// Whether that has made the proposed step shorter.
    is_held: bool,
    /// The same for a first step whose currents settle in it: see [`Refused`].
    max_first: f64,
    /// What counts as a long time: the longest step, or a fiftieth of the run if that is less.
    /// A user who does not want to limit the steps may allow a step longer than the run.
    long: f64,
    /// See [`unseen`].
    unseen: f64,
    /// So many instants a first step has at least, see [`FEWEST`].
    fewest: f64,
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
    /// See [`shared_sizes`].
    coupled: Vec<(usize, usize, f64)>,
    rate_oldest: Vec<f64>,
    /// Points in a row that the rates belong to.
    row: u32,
    /// Currents that follow at once from the rest, and the nodes they flow into.
    sources: Vec<(Unknown, Vec<Unknown>)>,
    /// Those of them that take up nothing: see [`Equations::correct_currents`].
    free: Vec<Unknown>,
    /// What each of these currents was at the end of longer steps without a past from the same
    /// point, if their voltages were right. One that grows from nothing is off by a part of
    /// itself however short the first step is, so its size is what it soon reaches.
    reached: Vec<f64>,
    /// What rounding makes of each unknown: see [`Stepper::amps_over`].
    noise: Vec<f64>,
    /// The last step crossed a jump.
    across: bool,
    /// The longest step that a source's current has refused since one as long passed, and how
    /// many it has refused since then.
    leap: f64,
    refusals: u32,
    /// The same at the last committed point.
    leap_kept: (f64, u32),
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
    /// Nothing counts as smaller than this. Only in the first step after a corner, and
    /// in what is told about a start: a node that has been at 0 so far would otherwise have
    /// to be accurate relative to what it reaches in that step, however short.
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
    /// What is known about modes that grow, what the present proposal puts in its place, and
    /// whether it has.
    growth: Growth,
    growth_next: Growth,
    asked: bool,
    /// Range of what each source that contains the time has shown: committed,
    /// and as the present proposal leaves it.
    seen: Vec<Vec<[f64; 2]>>,
    seen_next: Vec<Vec<[f64; 2]>>,
    acts_by_itself: bool,
    /// Made when the first jump comes. It may have come in this proposal.
    follow: Option<Box<Follow>>,
    followed: bool,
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
    /// The solve that took the derivatives in `values` found its solution. One that finds
    /// none may leave some behind from far up an exponential, with which every correction
    /// is next to nothing, wherever the point is.
    proven: bool,
    /// The present attempt ends where the search for an event aims.
    aimed: bool,
    /// The last change of state, if there has been one.
    before: Option<Before>,
    /// Where the last step began, if it crossed a jump, and whether the next step begins there
    /// again, as nothing led on from where it had ended.
    departure: Option<Departure>,
    gone_back: bool,
    /// What the present proposal has taken back of the result, if it has: see [`Stepper::go_back`].
    taken_back: Option<Box<TakenBack>>,
    /// Whether the first of two stages is being solved, which starts from the
    /// committed point.
    first_stage: bool,
    /// Whether a longer step has failed from here.
    retry: bool,
    /// Every pass of Newton's method takes new derivatives.
    steep: bool,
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
    /// The same, had no proposal been replaced. The work of a factorization that is done once more only
    /// because of that does not count, or it would have a say in when the watch asks.
    counted: Option<(u64, f64)>,
    /// The factors, though not the rest of what is made for a matrix, are again those of this one.
    recalled: Option<(u64, f64)>,
    /// The newest derivatives that have been in one, for the counts.
    newest_factored: u64,
    /// The same at the last commit.
    factored_there: Option<(u64, f64)>,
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
    /// The node at which the present attempt is bent more than its length explains.
    bent: Option<Unknown>,
    blind: Option<Blind>,
    proposal: Option<Proposal>,
    x1: Vec<f64>,
    q1: Vec<f64>,
    rate1: Vec<f64>,
    /// Inner point of a step with two stages.
    inner: Inner,
    /// What sources added at the committed point.
    drive0: Vec<f64>,
    ahead: Ahead,
    /// What `h` comes from.
    set_by: SetBy,
    pub(crate) source_tracker: crate::source_charges::SourceTracker,
}

struct Inner {
    time: f64,
    x: Vec<f64>,
    /// What `x` was at the last committed step, once this proposal has `written` its own. A careful
    /// search that follows on a jump begins there.
    x_kept: Vec<f64>,
    written: bool,
    /// The last correction, which is not in `x`.
    rest: Vec<f64>,
    q: Vec<f64>,
    rate: Vec<f64>,
}

/// A first step after a corner that may have been too long: see [`BLIND`].
struct Blind {
    from: f64,
    length: f64,
    node: Unknown,
    /// Steps still to look at.
    left: u32,
}

struct Proposal {
    time: f64,
    next_h: f64,
    /// How many points of the past still counted.
    points: usize,
    two_stages: bool,
    /// Its end is drawn, so the slopes there are known.
    drawn: bool,
    /// Under `preset=fast`, this step belongs to a drawn transient burst.
    fast_burst: bool,
    reset_burst: bool,
    fast_settled: bool,
    /// Its rates are twice the change of the charges per time less those that it began with, and no
    /// drawing has replaced them. An error in those is in them as well, with the other sign, and however
    /// short the step is. A second step like it would hand it on. Any circuit can come to this, wherever
    /// two refusals have set its past aside and the end of the step that follows cannot be drawn.
    may_ring: bool,
    /// It has a past, its end is drawn with an error below [`QUIET`], and no device has changed its
    /// state in it. So no error has a say in the length of the next step, and the next may begin with
    /// the same derivatives: see `Stepper::may_keep_slopes`.
    quiet: bool,
    /// Where what has jumped settles.
    settles: bool,
    /// It ends in the instant in which it begins.
    still: bool,
    signs: Option<Reference>,
    /// Something jumped within the step.
    crossing: Option<Crossing>,
    /// Some device has to change its state at the end, and by how many tolerances that is
    /// late if the moment was not found: see [`Search`].
    jumps: bool,
    not_located: Option<f64>,
    /// For a first step, the length that would have been right.
    start: Option<f64>,
    /// See [`Stepper::bent`], and whether longer steps had an error of more than currents.
    bent: Option<Unknown>,
    refused: bool,
    /// What set its length, what sets that of the next, and the largest term of its error.
    set_by: SetBy,
    next_by: SetBy,
    error_term: ErrorTerm,
}

/// How the voltage of a coil goes up and down in undrawn steps: see [`Stepper::ringing`].
#[derive(Clone, Copy, Default)]
struct Turns {
    /// The largest there ever was, and where it is furthest since it has turned last.
    largest: f64,
    furthest: f64,
    up: bool,
    /// Steps since then, and turns that came soon one after the other.
    steps: u32,
    count: u32,
}

/// A burst of drawn steps that damps what rings: see [`TRIAL`].
struct Damping {
    /// Length of the undrawn step before it, or 0 if there is none, and its steps so far.
    from: f64,
    steps: u32,
    trial: u32,
    /// Undrawn steps before the next trial.
    pause: u32,
}

/// What there is to know of the way through a step.
#[derive(Clone, Copy)]
struct Course {
    points: usize,
    two_stages: bool,
    drawn: bool,
    end: f64,
}

impl Proposal {
    /// Whether a device has turned somewhere in this step. Then nothing smooth leads through
    /// it, so its end could not be drawn, and what follows starts afresh as after a corner. But
    /// soon after a corner the past is all there is to go by, and a drawing may fail for other
    /// reasons.
    fn is_kink(&self, since: u32) -> bool {
        !self.drawn && self.points > 1 && !self.two_stages && since >= SMOOTH && self.crossing.is_none() && !self.jumps
    }
    /// Whether it is one step of backward Euler across a jump, or as long after one. All rates are
    /// the same from its beginning to its end.
    fn is_level(&self) -> bool {
        self.crossing.is_some() || self.settles
    }
}

enum Attempt {
    /// Solved. `volts` is the error without that of the currents of sources.
    Done { error: f64, volts: f64 },
    /// Too inaccurate, noticed before Newton had finished.
    Inaccurate { error: f64 },
    /// The current of a source breaks somewhere within the step. What that costs falls as the
    /// step does, no faster.
    Broken { error: f64 },
    Diverged,
    /// The step is longer than a growing mode of the circuit allows.
    Unstable,
}

impl Attempt {
    /// The voltages are off by this much, whatever else has been found.
    fn at_least(self, off: f64) -> Attempt {
        match self {
            Attempt::Done { error, volts } => Attempt::Done { error: error.max(off), volts: volts.max(off) },
            other => other,
        }
    }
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

/// First steps after a corner that were refused for the current of a source alone.
///
/// Such a current may settle within femtoseconds, as in the resistances of a transistor's body. A
/// step much longer than that ends when all is over, and its error falls the longer it is. In
/// shorter ones the error rises until they are short enough to follow what happens, and where the
/// model of the transistor swings there, that has no end: one transistor took 3.9 million steps for
/// 4 ns. So if a shorter step is worse, longer ones are tried, as long as each is much better than
/// the one before. They have to pass the same test as any other step. If none does, the search goes on
/// where it was.
#[derive(Default)]
struct Refused {
    /// The first and longest of them with its error, and the error of the last.
    length: f64,
    error: f64,
    last: f64,
    /// While longer ones are tried: the length to go on with if they fail.
    back: Option<f64>,
    done: bool,
}

impl Refused {
    /// The length of the next attempt after one of length `dt`, which is `shorter` as a rule. `error` is
    /// that of the currents, if nothing else was wrong. No step may be longer than `most`.
    fn next(&mut self, dt: f64, error: Option<f64>, shorter: f64, most: f64) -> f64 {
        if let Some(back) = self.back {
            let longer = (LONGER * dt).min(most);
            match error {
                Some(e) if e < SETTLES * self.error && longer > dt => {
                    self.error = e;
                    return longer;
                }
                _ => {
                    self.back = None;
                    return back;
                }
            }
        }
        let Some(error) = error.filter(|_| !self.done) else { return shorter };
        let worse = self.length > dt && error > self.last;
        self.last = error;
        let longer = (LONGER * self.length).min(most);
        if self.length == 0.0 {
            (self.length, self.error) = (dt, error);
        } else if worse && longer > self.length {
            (self.back, self.done) = (Some(shorter), true);
            return longer;
        }
        shorter
    }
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
        // What the sums lose of each farad.
        let lost = f64::EPSILON / instant(EARLY * stop);
        eq.links = Links::new(&eq.sys, math::max(LARGE, LOST / lost), lost / (UNMOVED * opt.reltol));
        eq.count_from_points(!eq.links.is_empty() || eq.counts_along());
        let n = eq.len();
        let zero = || vec![0.0; n];
        let mut values = eq.values();
        let mut b = zero();
        drive.at(0.0, &mut b);
        let mode =
            Mode { time: 0.0, charges: true, way: Way::On, derivatives: true, sums: false, limiting: Limiting::Adopt, hold: Hold::None, gmin: opt.gmin };
        eq.eval(x, &b, mode, &mut values, pool);
        if let Some(e) = eq.invalid(&values, true) {
            return Err(e);
        }
        // Devices start out remembering the state they are in.
        values.memory.copy_from_slice(&values.new_memory);
        let mut q0 = zero();
        if !eq.counts_from_points() {
            q0.copy_from_slice(&values.charge);
        }
        for &(u, q) in q_shift {
            q0[u as usize] += q;
        }
        if eq.counts_from_points() {
            // The charges of devices come last: beside that of a large capacitor they would lose digits.
            eq.count_from(x, x, &mut values.q, &mut [&mut values.charge]);
            eq.count_from(&as_charged(eq, x, !q_shift.is_empty()), x, &mut values.q, &mut [&mut q0]);
            q0.iter_mut().zip(&values.charge).for_each(|(q0, q)| *q0 += q);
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
        let sources = free_currents(eq, &counts);
        let takes_up: Vec<usize> = eq.absorbed_currents().collect();
        let free = sources.iter().map(|s| s.0).filter(|u| !takes_up.contains(&(*u as usize))).collect();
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
        // The slopes of a charge that contains the time are not only those of the unknowns.
        let draws = opt.preset != Preset::Fast
            && opt.method == Integration::Trapezoidal
            && !eq.moves_charge_by_itself();
        let tracks_sources = opt.preset == Preset::Fast && opt.method == Integration::Trapezoidal;
        // Where nothing stores anything, no step has a past to get wrong.
        // That spares such circuits an error, but does not mend it: with an RC anywhere in the circuit the
        // first row after a clamp without storage has let go is 43 V off (`offset` in tests/families).
        let can_fast_draw = tracks_sources && !eq.moves_charge_by_itself() && eq.stores_anything();
        let source_tracker = if tracks_sources {
            crate::source_charges::SourceTracker::new(&values.current)
        } else {
            crate::source_charges::SourceTracker::default()
        };
        let mut s = Stepper {
            time: 0.0,
            draws,
            can_fast_draw,
            fast_draws: false,
            fast_burst: can_fast_draw,
            burst_drawn: 0,
            turns: (1..n).filter(|&u| can_fast_draw && counts[u] > 0.0 && !is_node(u)).map(|u| (u, Turns::default())).collect(),
            half_wave: half_wave(opt),
            damping: Damping { from: 0.0, steps: 0, trial: TRIAL, pause: 0 },
            drawing_now: false,
            last_step_drawn: false,
            tracks_sources,
            just_switched: false,
            record_start: 0.0,
            undrawn_recorded_steps: 0,
            drawing: Some(Box::new(Drawing::new(eq.len()))),
            is_drawn: false,
            first_volts: 0.0,
            shortest_first: false,
            rates_from: f64::INFINITY,
            last_but_one: f64::INFINITY,
            breaks: Breaks::default(),
            beside: None,
            evaluated_time: 0.0,
            noisy_undeclared: vec![None; n],
            noisy_kept: vec![None; n],
            quiet: false,
            slope0: zero(),
            slopes_known: false,
            may_ring: false,
            rows: None,
            since: 0,
            settled: false,
            last: 0.0,
            h,
            max_step,
            held: f64::INFINITY,
            is_held: false,
            max_first: max_step,
            long: max_step.min(stop / 50.0),
            unseen: unseen(opt),
            fewest: greater(FEWEST, f64::EPSILON / (RESOLUTION * KNOWN * opt.reltol)),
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
            reached: vec![0.0; sources.len()],
            noise: zero(),
            sources,
            free,
            coupled: shared_sizes(eq, opt),
            rate_oldest: zero(),
            row: 0,
            across: false,
            leap: 0.0,
            refusals: 0,
            leap_kept: (0.0, 0),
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
            proven: false,
            aimed: false,
            before: None,
            departure: None,
            gone_back: false,
            taken_back: None,
            first_stage: false,
            retry: false,
            steep: false,
            limit_kept: values.limit.clone(),
            tried: false,
            slopes_id: 0,
            kept_id: 0,
            last_id: 0,
            factored: None,
            counted: None,
            recalled: None,
            newest_factored: 0,
            factored_there: None,
            slopes_at: x.to_vec(),
            kept_at: x.to_vec(),
            starts: [f64::INFINITY; RECALL],
            values,
            signs: known.then(|| Reference { short: solver.signs().clone(), also: None }),
            signs_next: None,
            growth: Growth::default(),
            growth_next: Growth::default(),
            asked: false,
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
            followed: false,
            fold: false,
            bend: None,
            pace: Pace::default(),
            pace_kept: Pace::default(),
            acts_by_itself: eq.acts_by_itself(),
            hold: Hold::None,
            jumps: false,
            cascade: 0,
            bent: None,
            blind: None,
            proposal: None,
            x1: zero(),
            q1: zero(),
            rate1: zero(),
            inner: Inner { time: 0.0, x: zero(), x_kept: zero(), written: false, rest: zero(), q: zero(), rate: zero() },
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
            set_by: SetBy::Restart,
            source_tracker,
        };
        s.x1.copy_from_slice(x);
        s.measure(eq, false);
        Ok(s)
    }

    /// The circuit does not rest at time 0: its charges change at these rates.
    pub fn moves_already(&mut self, rates: &[f64]) {
        self.rate0.copy_from_slice(rates);
    }

    pub fn committed(&self) -> &[f64] {
        match &self.departure {
            Some(d) if self.gone_back => &d.landing,
            _ => self.history.newest(),
        }
    }
    pub(crate) fn draws(&self) -> bool {
        self.draws || self.fast_draws
    }
    pub(crate) fn fast_draws_active(&self) -> bool {
        self.fast_draws
    }
    pub(crate) fn set_fast_draws(&mut self, draws: bool, _eq: &Equations) {
        self.fast_draws = draws && self.can_fast_draw;
    }
    pub(crate) fn last_step_drawn(&self) -> bool {
        self.last_step_drawn
    }
    pub(crate) fn in_fast_burst(&self) -> bool {
        self.fast_burst
    }
    pub(crate) fn take_just_switched(&mut self) -> bool {
        std::mem::replace(&mut self.just_switched, false)
    }
    pub(crate) fn reset_recorded_steps(&mut self, record_start: f64) {
        self.record_start = record_start;
        self.undrawn_recorded_steps = 0;
    }
    pub(crate) fn undrawn_recorded_steps(&self) -> u64 {
        self.undrawn_recorded_steps
    }
    pub(crate) fn current_at_committed(&self) -> Option<&[f64]> {
        (self.time > 0.0).then_some(&self.current_there)
    }
    /// What the devices remember at the committed point.
    pub fn memory(&self) -> &[f64] {
        &self.values.memory
    }
    /// Two times closer together than this are one instant at time `t`, and no step
    /// is shorter. Near the start, where the time itself is next to nothing, the
    /// voltages are not, and their rounding is what counts.
    pub fn instant(&self, t: f64) -> f64 {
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
        if self.gone_back {
            // To everyone else the step begins where the last one has ended.
            let (from, to) = (self.committed()[u], self.x1[u]);
            return from + (to - from) * ((t - self.time) / (p.time - self.time));
        }
        self.within(u, Course { points: p.points, two_stages: p.two_stages, drawn: p.drawn, end: p.time }, t)
    }
    /// The same within the step just solved. Where the slopes at both ends are known, the values
    /// between them follow the cubic that has them too.
    fn within(&self, u: usize, step: Course, t: f64) -> f64 {
        let end = (step.end, self.x1[u]);
        if step.drawn && step.points > 1 && self.slopes_known && self.history.len() > 1 {
            let slope = &self.drawing.as_ref().expect("in place between the steps").slope;
            return cubic((self.from(), self.history.newest()[u], self.slope0[u]), (end.0, end.1, slope[u]), t);
        }
        let inner = (self.inner.time, self.inner.x[u]);
        self.history.interpolate(u, step.points, step.two_stages.then_some(inner), end, t)
    }

    /// Take no step longer than this from now on, and tell whether that is a limit.
    pub fn hold(&mut self, longest: f64) -> bool {
        self.held = longest;
        longest < self.max_step
    }

    /// Whether the last step would have been longer without that.
    pub fn is_held(&self) -> bool {
        self.is_held
    }

    /// Solve one step that ends at `limit` or before, accurately enough to be
    /// committed. Replaces any earlier proposal, of which nothing remains: see
    /// [`Stepper::discard`].
    /// Returns the end of the step.
    pub fn propose(&mut self, core: &mut Core, limit: f64) -> Result<f64, Error> {
        self.discard();
        if !self.tried {
            self.solver.mark();
            self.followed = self.follow.is_some();
            self.follow.iter_mut().for_each(|f| f.solver().mark());
        }
        loop {
            match self.try_steps(core, limit) {
                Err(Error::StepTooSmall { .. } | Error::NoRest { .. }) if self.go_back() => {}
                done => return done,
            }
        }
    }

    /// Propose to stay at the committed point until `limit`. The next step begins at that point all the same.
    fn stand_still(&mut self, limit: f64) {
        self.x1.copy_from_slice(self.history.newest());
        self.proposal = Some(Proposal {
            time: limit,
            next_h: self.h,
            points: self.history.len(),
            two_stages: false,
            drawn: false,
            fast_burst: self.fast_burst,
            reset_burst: false,
            fast_settled: false,
            may_ring: false,
            quiet: false,
            settles: false,
            still: true,
            signs: None,
            crossing: None,
            jumps: self.jumps,
            not_located: None,
            start: None,
            bent: None,
            refused: false,
            set_by: SetBy::End,
            next_by: self.set_by,
            error_term: ErrorTerm::NotDrawn,
        });
    }

    /// No step that ends at `limit` leads on from the committed point. If the limit has come before the time
    /// in which a jump may be crossed was over, propose to stay there until then: how long a crossing takes
    /// decides nothing, so it may begin a little later. Returns whether that is so.
    pub fn wait(&mut self, limit: f64) -> bool {
        self.discard();
        let may = limit - self.from() < self.longest_crossing();
        if may {
            self.stand_still(limit);
        }
        may
    }

    fn try_steps(&mut self, core: &mut Core, limit: f64) -> Result<f64, Error> {
        self.proposal = None;
        self.retry = false;
        self.asked = false;
        self.pace = self.pace_kept;
        self.proven = true;
        self.recall_slopes();
        if std::mem::replace(&mut self.tried, true) {
            self.values.limit.copy_from_slice(&self.limit_kept);
        } else {
            self.limit_kept.copy_from_slice(&self.values.limit);
        }
        if self.cascade > CASCADE {
            return Err(self.restless(core));
        }
        let from = self.from();
        let newest = self.history.newest();
        if newest.iter().fold(0.0, |most, x| greater(most, x.abs())) > RUNAWAY {
            let u = (1..newest.len()).find(|&u| newest[u].abs() > RUNAWAY).expect("one is as large as the largest");
            return Err(Error::RunsAway { time: from, unknown: describe(&core.eq.sys, u as Unknown), value: newest[u] });
        }
        // Far from its end, an attempt tells times apart that would be one there.
        let (mut shortest, last) = (self.instant(from), self.instant(limit.min(self.corner)));
        if limit - from < last {
            // Nothing happens within an instant.
            self.stand_still(limit);
            return Ok(limit);
        }
        // The step has to go beyond a time until which the circuit has waited: see [`Stepper::wait`].
        let waited = self.time - from;
        if waited > shortest {
            shortest += waited;
        }
        // A corner in the same instant as the limit is at the limit, as two corners
        // that close are one: in a step from the one to the other no wave moves.
        let end = if limit - self.corner <= last { limit } else { self.corner };
        // Only the first step after a ramp corner needs this bound. Respect
        // the same rounding floor as at every other restart.
        let ramp = if self.starts_afresh() {
            core.drive.ramp_step(self.time, shortest, &core.opt).max(self.fewest * shortest)
        } else {
            f64::INFINITY
        };
        let own = self.h.min(self.max_step).min(ramp);
        let mut h = own.min(self.held);
        self.is_held = h < own;
        let mut points = self.history.len();
        let mut compare = self.signs.is_some();
        let (mut refused, mut flips) = (0, 0);
        let mut tamed = !self.draws && !(core.opt.preset == Preset::Fast && core.opt.method == Integration::Trapezoidal);
        let mut refused_by_volts = false;
        let mut as_long = false;
        let mut by_amps = Refused::default();
        self.bend = None;
        self.fold = self.gone_back;
        self.hold = match &self.departure {
            Some(d) if self.gone_back => d.hold,
            _ if self.jumps => Hold::All,
            _ => Hold::Switches,
        };
        self.reached.fill(0.0);
        let mut search = Search::default();
        let mut broken = None;
        // A jump cannot be resolved, only crossed.
        let mut quick = self.quickness(shortest);
        // In a jump charge moves in no time, and the rates are its impulse. As long a step again
        // finds those that are left when it is over.
        let settles_jumps = self.draws || (core.opt.preset == Preset::Fast && core.opt.method == Integration::Trapezoidal);
        let mut settling = settles_jumps && self.across && !self.gone_back && self.last > waited;
        let mut burst = self.fast_burst;
        let mut reset_burst = false;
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
            // Whatever shortens the step from here on takes the place of the reason before it.
            let mut set_by = if self.retry {
                SetBy::Refused
            } else if self.is_held {
                SetBy::Held
            } else if h >= ramp {
                // The first step after a corner, as one that `restart` has shortened.
                SetBy::Restart
            } else if h >= self.max_step {
                SetBy::Longest
            } else {
                self.set_by
            };
            let (mut t1, mut dt) = if let Some(t) = search.aim.filter(|&t| t < end - last) {
                set_by = SetBy::Event;
                (t, t - from)
            } else if h >= left * (1.0 - 1e-9) || left < 2.0 * last {
                set_by = SetBy::End;
                (end, left)
            } else if 2.0 * h > left {
                set_by = SetBy::Half;
                (from + 0.5 * left, 0.5 * left)
            } else {
                (from + h, h)
            };
            let mut jump = self.jumps || self.fold;
            settling &= !jump && self.last < left - last;
            if settling {
                (t1, dt) = (from + self.last, self.last);
                set_by = SetBy::Settling;
            }
            self.aimed = !jump && !settling && search.aim.is_some_and(|t| t < end - last);
            if jump {
                set_by = SetBy::Jump;
                (t1, dt) = if quick.next < left - last { (from + quick.next, quick.next) } else { (end, left) };
            } else if self.acts_by_itself && search.aim.is_none() && !settling {
                let clear = self.look_ahead(core, dt);
                let least = quick.next.min(dt);
                jump = clear < least;
                quick.ahead = jump;
                if jump {
                    self.hold = Hold::All;
                }
                if clear < dt {
                    set_by = SetBy::LookAhead;
                    dt = clear.max(least);
                    t1 = if dt < left { from + dt } else { end };
                }
            }
            if !jump {
                // Whoever chose the length, no wave of a source is passed over. That of a
                // step that meets the error limit is close to its line anyway.
                let clear = core.drive.straight(from, shortest, dt, self.unseen, &core.opt);
                if clear < dt {
                    set_by = SetBy::Wave;
                    dt = greater(clear, shortest);
                    t1 = if dt < left { from + dt } else { end };
                }
            }
            if !jump && !settling && compare && !std::mem::replace(&mut tamed, true) {
                let clear = self.tamed(core, dt)?;
                if clear < dt {
                    set_by = SetBy::Growing;
                    dt = greater(clear, shortest);
                    t1 = if dt < left { from + dt } else { end };
                }
            }
            if t1 <= self.time {
                (t1, dt) = if shortest < left - last { (from + shortest, shortest) } else { (end, left) };
            }
            // The length that was asked for tells whether a shorter one exists. The step is as
            // long as its times are apart, or the rates would be those of another one.
            let asked = dt;
            if self.draws || (core.opt.preset == Preset::Fast && core.opt.method == Integration::Trapezoidal) {
                dt = t1 - from;
            }
            let points_now = if jump || settling { 1 } else { points };
            let formula = self.formula(core.opt.method, dt, points_now);
            let draws_now = self.draws || self.fast_draws || burst;
            self.drawing_now = draws_now;
            // Where the past was only set aside, after refusals, the rates still are what they were.
            let from_rates = draws_now
                && (self.draws || self.slopes_known)
                && points_now < 2
                && !jump
                && !settling
                && self.history.len() > 1
                && !self.may_ring;
            // The stages are shorter than the step, and are steps as well.
            let room = dt >= STAGES * shortest;
            let two_stages = room && !jump && !settling && !from_rates && (core.opt.method == Integration::TrBdf2 || points_now < 2);
            let first = two_stages && points_now < 2;
            self.shortest_first = first && dt < 1.01 * STAGES * shortest;
            self.rates_from = match points_now {
                _ if two_stages => f64::INFINITY,
                1 => self.last,
                _ => self.last.min(self.last_but_one),
            };
            let order = if two_stages { 2 } else { formula.order };
            // Another state is another circuit, with other signs.
            let setting = Setting { points: points_now, compare: compare && !self.jumps, bend: self.bend };
            let mut crossing = None;
            self.bent = None;
            self.is_drawn = false;
            let attempt = if jump {
                let Some((attempt, done)) = self.jump(core, t1, dt, shortest, &mut quick)? else {
                    h = quick.next;
                    continue;
                };
                crossing = Some(done);
                attempt
            } else if settling {
                // The devices stay as the jump has left them. If that is not for long, there is
                // nothing that settles: a regulator rides on its threshold, say.
                let usual = std::mem::replace(&mut self.hold, Hold::All);
                if !self.calm_down(core, t1, dt, setting)? || self.values.new_memory != self.values.memory {
                    core.stats.rejected += 1;
                    (settling, self.hold) = (false, usual);
                    continue;
                }
                Attempt::Done { error: 0.0, volts: 0.0 }
            } else if from_rates {
                self.from_rates(core, t1, dt, setting)?
            } else if two_stages {
                let attempt = self.two_stages(core, t1, dt, setting)?;
                if draws_now { self.draw_first(core, t1, dt, setting, 2.0 / (GAMMA * dt), attempt)? } else { attempt }
            } else if draws_now && points_now > 1 {
                self.drawn(core, t1, formula, setting)?
            } else {
                self.is_drawn = false;
                let attempt = self.one_stage(core, t1, formula, setting)?;
                if self.can_fast_draw
                    && points_now > 1
                    && matches!(attempt, Attempt::Done { .. })
                    && self.rate_reflected(core, dt)
                {
                    burst = true;
                    reset_burst = true;
                    self.drawing_now = true;
                    self.drawn(core, t1, formula, setting)?
                } else {
                    attempt
                }
            };
            // The shortest one is tried before giving up. Close to the end it is all
            // that is left.
            let shortest_yet = asked <= shortest * (1.0 + 1e-9) || left < last + greater(last, shortest);
            if let Attempt::Diverged = attempt {
                // Shorter ones may fail short of where a device has no value.
                broken = self.no_value(core, jump).or(broken);
            }
            let mut shorter = match attempt {
                Attempt::Done { error, .. } if error <= REJECT || jump => {
                    let course = Course { points: points_now, two_stages, drawn: self.is_drawn && !jump, end: t1 };
                    let change = self.change(core, course, jump || settling, &mut search);
                    if let Change::Again = change {
                        core.stats.rejected += 1;
                        continue;
                    }
                    let jumps = matches!(change, Change::Here);
                    let most = match core.opt.method {
                        Integration::Gear2 => MAX_GROWTH_GEAR,
                        _ => MAX_GROWTH,
                    };
                    let grow = growth(error, order).min(most);
                    // A step that others have cut short may be followed by a longer
                    // one. But not at a corner: what was right before it means
                    // nothing now.
                    let started = two_stages && points_now < 2;
                    let base = if started || t1 < end || dt >= 0.9 * h { dt } else { h.max(dt) };
                    let next_h = if jump || jumps || settling { self.h } else { (base * grow).min(self.max_step) };
                    let next_by = match () {
                        _ if jump || jumps || settling => self.set_by,
                        _ if next_h >= self.max_step => SetBy::Longest,
                        _ if grow >= most => SetBy::Growth,
                        _ => SetBy::Error,
                    };
                    let drawn_step = self.is_drawn && !jump;
                    let error_term = if drawn_step { self.largest_term(error) } else { ErrorTerm::NotDrawn };
                    let quiet = drawn_step
                        && !settling
                        && points_now > 1
                        && error < QUIET
                        && self.values.new_memory == self.values.memory;
                    // Only a burst asks: looking for spikes costs the default 1 to 2 % of its work.
                    let fast_settled = quiet
                        || (burst
                            && drawn_step
                            && !settling
                            && points_now > 1
                            && refused == 0
                            && self.values.new_memory == self.values.memory
                            && !self.fast_spike_active(core));
                    self.proposal = Some(Proposal {
                        time: t1,
                        next_h,
                        points: points_now,
                        two_stages,
                        drawn: drawn_step,
                        fast_burst: burst,
                        reset_burst,
                        fast_settled,
                        may_ring: from_rates && !self.is_drawn,
                        quiet,
                        settles: settling,
                        still: false,
                        signs: self.signs_next.take(),
                        crossing,
                        jumps,
                        not_located: search.not_located.filter(|_| jumps),
                        bent: self.bent.take(),
                        refused: refused_by_volts,
                        set_by,
                        next_by,
                        error_term,
                        start: started.then(|| {
                            // One that was cut short for another reason tells nothing. The
                            // currents are such a reason: what settles within femtoseconds
                            // after one corner has long settled in the first step after most.
                            let g = growth(if self.is_drawn { self.first_volts } else { error }, order);
                            if g < MAX_GROWTH { dt * g } else { f64::INFINITY }
                        }),
                    });
                    return Ok(t1);
                }
                // Perhaps only because something jumped.
                Attempt::Done { .. } | Attempt::Inaccurate { .. } | Attempt::Broken { .. }
                    if self.hold != Hold::All && core.eq.may_jump() && self.values.new_memory != self.values.memory =>
                {
                    core.stats.rejected += 1;
                    self.hold = Hold::All;
                    continue;
                }
                Attempt::Done { error, .. } | Attempt::Inaccurate { error } | Attempt::Broken { error } => {
                    core.stats.rejected += 1;
                    refused += 1;
                    refused_by_volts |= match attempt {
                        Attempt::Done { volts, .. } => volts > REJECT,
                        Attempt::Broken { .. } => false,
                        _ => true,
                    };
                    search.begin_again();
                    if refused == 2 {
                        // Something abrupt happened that nobody announced. The
                        // past says nothing about it, and compared with a long
                        // step before, a short one would pass with any error.
                        points = 1;
                        burst = self.can_fast_draw;
                        reset_burst = true;
                    }
                    let order = if let Attempt::Broken { .. } = attempt { 0 } else { order };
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
                    search.begin_again();
                    quick.next = greater(0.125 * dt, shortest);
                    dt / 8.0
                }
            };
            self.retry = true;
            if first {
                let error = match attempt {
                    Attempt::Done { error, volts } if volts <= REJECT => Some(error),
                    _ => None,
                };
                // But none longer than what an oscillation that grows allows.
                let most = left.min(self.max_first).min(self.held).min(ramp);
                let next = by_amps.next(dt, error, shorter, most);
                if by_amps.back.is_some() {
                    // What grows is asked about anew.
                    (h, tamed) = (next, !(self.draws || self.tracks_sources));
                    continue;
                }
                shorter = next;
            }
            if shortest_yet && !jump && self.settled && !std::mem::replace(&mut as_long, true) {
                // It has just settled after a jump, in a step longer than all of these. Shorter ones may
                // drown in rounding: with a coupling of 1 the currents of two coils follow from nothing
                // but capacitances, which a step of 1e-19 s does not feel beside the coils. So one as
                // long as that comes before the next jump.
                h = self.last;
                continue;
            }
            if shortest_yet && !jump {
                // No step however short leads on from here. The circuit jumps.
                self.fold = true;
                self.hold = Hold::Switches;
                quick = self.quickness(shortest);
                continue;
            }
            if shortest_yet {
                return Err(self.stuck(&core.eq, &core.opt, broken));
            }
            // Two stages are judged by their error, and a first step without them by how far anything
            // moves in it. So they are tried as long as there is room.
            h = if first && !self.shortest_first { greater(shorter, 1.001 * STAGES * shortest) } else { shorter };
        }
    }

    /// How far the next step may go before a source that contains the time does
    /// something that the ends of the step do not show.
    fn look_ahead(&mut self, core: &Core, dt: f64) -> f64 {
        core.eq.look_ahead(self.history.newest(), self.from(), dt, self.unseen, &mut self.seen_next)
    }

    /// Make the proposed step part of the result. With `corner`, waveforms may
    /// change direction here for a reason this module does not know about.
    pub fn commit(&mut self, core: &mut Core, corner: bool) {
        let p = self.proposal.take().expect("no step is proposed");
        self.drawing_now = false;
        self.taken_back = None;
        self.leap_kept = (self.leap, self.refusals);
        self.is_held &= !p.still;
        self.quiet = p.quiet;
        core.stats.limited_steps += u64::from(self.is_held);
        core.stats.set_by[p.set_by as usize] += 1;
        core.stats.error_term[p.error_term as usize] += 1;
        let dt = p.time - self.from();
        let kink = (self.draws || self.fast_draws || p.fast_burst) && !p.still && p.is_kink(self.since);
        self.since += 1;
        if p.still {
            self.repeat_row(core, p.time);
        } else {
            self.next_row(core, &p, kink);
        }
        self.history.keep(p.points);
        self.pace_kept = self.pace;
        self.factored_there = self.counted;
        (self.written, self.inner.written) = (false, false);
        self.tried = false;
        if p.still {
            self.noisy_kept.copy_from_slice(&self.noisy_undeclared);
            // The next step begins where the solution is from, and crosses what
            // happens here.
            self.time = p.time;
            core.stats.accepted += 1;
            if corner || self.at_corner() {
                self.restart_at(&core.drive, true);
                self.passed = true;
            }
            return;
        }
        if p.signs.is_some() {
            self.signs = p.signs;
        }
        if std::mem::take(&mut self.asked) {
            std::mem::swap(&mut self.growth, &mut self.growth_next);
        }
        if let Some(u) = p.crossing.and_then(|c| c.jumped) {
            core.stats.jumps += 1;
            if core.stats.jumps == 1 {
                let (node, t) = (describe(&core.eq.sys, u), p.time);
                core.warnings.push(format!(
                    "{node} jumps at t = {t:e} s: no capacitance there is large enough to slow it down (further jumps are counted, not reported)"
                ));
            }
        }
        core.tell_let_go(p.crossing.and_then(|c| c.let_go), p.time);
        if let Some(by) = p.not_located.or(p.crossing.and_then(|c| c.late)) {
            core.stats.events_not_located += 1;
            if core.stats.events_not_located == 1 {
                let (device, t) = (core.eq.changing(&self.values).unwrap_or("a device"), p.time);
                core.warnings.push(format!(
                    "the moment at which {device} changes, t = {t:e} s, was found to {by:.2} tolerances only (further ones are counted, not reported)"
                ));
            }
        }
        self.look_back(core, p.bent, p.refused, dt);
        if let Some(h) = p.start {
            self.starts.rotate_right(1);
            self.starts[0] = h;
        }
        if self.acts_by_itself {
            std::mem::swap(&mut self.seen, &mut self.seen_next);
        }
        self.keep_point();
        if !p.settles {
            self.remember_departure(p.crossing);
        }
        let t0 = self.from();
        let step_drawn = p.drawn || (self.can_fast_draw && (p.crossing.is_some() || p.settles));
        self.last_step_drawn = step_drawn;
        if self.tracks_sources && p.time > t0 && t0 >= self.record_start && !step_drawn {
            self.undrawn_recorded_steps += 1;
        }
        if self.source_tracker.is_active() {
            self.source_tracker.on_commit(
                t0,
                p.time,
                step_drawn,
                self.history.newest(),
                &self.x1,
                &self.q0,
                &self.q1,
                &self.current_there,
            );
        }
        self.slopes_known = p.drawn;
        self.may_ring = p.may_ring;
        if p.drawn {
            core.stats.drawn += 1;
            let d = self.drawing.as_mut().expect("in place between the steps");
            std::mem::swap(&mut self.slope0, &mut d.slope);
        }
        self.breaks.commit(dt);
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
        self.remember_change();
        let state_changed = self.values.new_memory != self.values.memory;
        if self.tracks_sources && p.crossing.is_some() {
            self.just_switched = true;
        }
        std::mem::swap(&mut self.values.memory, &mut self.values.new_memory);
        if state_changed || p.reset_burst || !p.drawn {
            self.burst_drawn = 0;
        } else if p.fast_burst && p.points > 1 {
            self.burst_drawn = self.burst_drawn.saturating_add(1);
        }
        let damps = self.can_fast_draw && {
            let (by_error, afresh) = (p.next_by == SetBy::Error, p.reset_burst || state_changed);
            self.damps(core, dt, step_drawn, by_error, p.quiet, afresh)
        };
        self.fast_burst = if state_changed || damps {
            self.can_fast_draw
        } else if p.fast_burst
            && !kink
            && ((p.quiet && self.since >= 2) || (p.fast_settled && self.burst_drawn >= 2))
        {
            self.burst_drawn = 0;
            false
        } else {
            p.fast_burst
        };
        let crossed = p.crossing.is_some();
        self.measure(&core.eq, crossed || p.settles);
        for u in 1..self.x1.len() {
            if let Some(mark) = self.noisy_undeclared[u] {
                let tol = core.opt.reltol * self.size[u] + core.eq.least[u];
                if (self.x1[u] - mark.at).abs() > 2.0 * tol {
                    self.noisy_undeclared[u] = None;
                }
            }
        }
        self.noisy_kept.copy_from_slice(&self.noisy_undeclared);
        let limit = core.eq.step_limit(&self.x1, self.history.newest(), dt, &self.values.memory);
        core.tell_division(&self.x1, Place::Time(p.time));
        // Compared with the last step, not with the last point kept: of a series of
        // short steps only the first counts for nothing.
        if p.settles {
            self.history.replace(p.time, &self.x1);
        } else if self.history.len() > 1 && dt < CLOSE * self.last {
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
            if p.points == 1 && !p.two_stages && !p.drawn {
                // Backward Euler has one rate for all of the step. The one before
                // it is from the other side of a corner.
                self.rate_before.copy_from_slice(&self.rate0);
            }
        }
        // The inner point of two stages has rates as well.
        self.last_but_one = if p.two_stages { GAMMA * dt } else { self.last };
        self.count_from_here(core);
        self.last = dt;
        self.across = crossed;
        self.settled = p.settles;
        if self.row >= 4 && self.history.len() == 3 && !(self.draws || step_drawn) && self.rings(core) {
            self.calm_rates();
            self.row = 1;
        }
        self.cascade = if p.jumps && self.jumps { self.cascade + 1 } else { 0 };
        self.jumps = p.jumps;
        self.time = p.time;
        self.h = p.next_h.min(limit.max(self.instant(p.time)));
        self.set_by = if self.h < p.next_h { SetBy::Device } else { p.next_by };
        core.stats.accepted += 1;
        let passed = std::mem::take(&mut self.passed);
        let source_corner = corner || passed || self.at_corner();
        if source_corner || crossed || p.jumps {
            // One a little later in the same instant is still to be crossed.
            self.passed = self.at_corner() && self.corner > self.time;
            self.restart_at(&core.drive, source_corner);
        } else if kink {
            core.stats.kinks += 1;
            let (h, set_by) = (self.h, self.set_by);
            self.restart_at(&core.drive, false);
            self.h = h.min(self.corner - self.time);
            self.set_by = set_by;
        }
    }

    /// The next step counts charges from the point just committed: see [`Equations::count_from`].
    fn count_from_here(&mut self, core: &mut Core) {
        let mut kept = vec![&mut self.q0[..], &mut self.q_before, &mut self.q_older, &mut self.charge_there];
        kept.extend(self.departure.as_mut().map(|d| &mut d.q0[..]));
        core.eq.count_from(&self.x1, &self.x1, &mut self.values.q, &mut kept);
    }

    /// Whether the first step after a corner was too long to show what the corner has set in
    /// motion: the waveforms were bent, which the corner itself explains, but one of the
    /// next steps has to be much shorter.
    fn look_back(&mut self, core: &mut Core, bent: Option<Unknown>, refused: bool, dt: f64) {
        if let Some(node) = bent {
            self.blind = Some(Blind { from: self.from(), length: dt, node, left: BLIND_FOR });
            return;
        }
        let Some(blind) = &mut self.blind else { return };
        blind.left -= 1;
        if refused && BLIND * dt < blind.length {
            core.stats.blind_first_steps += 1;
            if core.stats.blind_first_steps == 1 {
                let (node, t, h) = (describe(&core.eq.sys, blind.node), blind.from, blind.length);
                core.warnings.push(format!(
                    "after the corner at t = {t:e} s the first step of {h:e} s may have passed over something faster at {node} (further ones are counted, not reported)"
                ));
            }
            self.blind = None;
        } else if blind.left == 0 {
            self.blind = None;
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
    /// Whether a drawn multi-point step is still resolving a fast post-corner or post-switch
    /// boundary-layer spike (`|taken_off| > 0.3 * |x1 - x0|` above tolerance on a source or counted
    /// unknown).
    fn fast_spike_active(&self, core: &Core) -> bool {
        let d = self.drawing.as_ref().expect("in place between the steps");
        let from = self.history.newest();
        let spike = |u: usize| {
            let taken_off = d.moved[u] - d.over[u];
            let way = (self.x1[u] - from[u]).abs();
            if taken_off.abs() > 0.3 * way { taken_off } else { 0.0 }
        };
        0.3 * self.amps(core, None, spike) >= 0.2 || self.worst(&core.eq, &core.opt, spike) >= 0.05
    }
    /// Whether the next step has to be drawn to damp what rings. A step of length `dt` has just been
    /// taken, and its error sets the length of the next or is nothing at all, `quiet`. Whatever starts
    /// a burst `afresh` ends this one.
    fn damps(&mut self, core: &Core, dt: f64, drawn: bool, by_error: bool, quiet: bool, afresh: bool) -> bool {
        let rings = self.ringing(core, drawn) && by_error;
        let d = &mut self.damping;
        if d.from == 0.0 {
            if rings {
                (d.from, d.steps) = (dt, 0);
            }
            return rings;
        }
        d.steps += 1;
        if afresh || dt > DAMPED * d.from || quiet {
            d.from = 0.0;
        } else if d.steps >= d.trial && dt < PAYS * d.from {
            (d.from, d.pause, d.trial) = (0.0, PAUSE * d.trial, LONGEST_TRIAL.min(2 * d.trial));
        }
        d.from > 0.0
    }
    /// Whether the voltage of some coil turns round again and again, each time after a few undrawn steps.
    /// The trapezoidal rule damps nothing. So what a switch or a diode has set ringing between a leakage
    /// and a capacitance goes on for as long as its losses let it, and the error control follows it, where
    /// drawn steps soon pass over it: `llc` of tests/power took 12 times the steps.
    ///
    /// Drawn steps in between are not counted, but the turns before them are kept. Ringing refuses two
    /// steps in a row now and then, and each time a few are drawn. Where those began the count anew, a
    /// rectifier behind a choke never got to three turns and took 160 times the steps.
    fn ringing(&mut self, core: &Core, drawn: bool) -> bool {
        if drawn {
            return false;
        }
        if self.damping.pause > 0 {
            self.damping.pause -= 1;
            return false;
        }
        let mut rings = false;
        for (u, t) in &mut self.turns {
            // The step has been committed.
            let (from, to) = (self.rate_before[*u], self.rate0[*u]);
            if t.steps == 0 && t.count == 0 {
                (t.furthest, t.up) = (from, to > from);
            }
            t.steps += 1;
            t.largest = greater(t.largest, to.abs());
            if (to > t.furthest) == t.up {
                t.furthest = to;
            } else if (to - t.furthest).abs() > 2.0 * core.opt.reltol * t.largest {
                t.count = if t.steps <= self.half_wave { t.count + 1 } else { 1 };
                (t.furthest, t.up, t.steps) = (to, !t.up, 0);
                rings |= t.count >= TURNS;
            }
        }
        rings
    }
    /// Whether an undrawn trapezoidal attempt has just reflected the flux rate (terminal voltage)
    /// of a coil (`rate1 * rate0 < 0` with `(q1 - q0) * rate1 <= 0` and a kink in `dr/dt`), as when
    /// a coil runs out into an open diode or switch (`L / roff << h`). The step before may have
    /// ended while the diode let go: then the kink is there.
    fn rate_reflected(&self, core: &Core, h: f64) -> bool {
        let n = self.x1.len();
        let part = RINGS * core.opt.reltol;
        let h1 = (self.row >= 2 && self.history.len() >= 2)
            .then(|| self.from() - self.history.time(1))
            .filter(|&d| d > 0.0);
        let h2 = (self.row >= 3 && self.history.len() >= 3)
            .then(|| self.history.time(1) - self.history.time(2))
            .filter(|&d| d > 0.0);
        let bends = |now: f64, before: f64| (now - before).abs() > 0.5 * now.abs().max(before.abs());
        (1..n).any(|u| {
            if self.counts[u] == 0.0
                || self.volts[u] != 0.0
                || self.rate1[u] * self.rate0[u] >= 0.0
                || (self.q1[u] - self.q0[u]) * self.rate1[u] > 0.0
                || self.rate1[u].abs() <= 0.2 * self.rate0[u].abs()
            {
                return false;
            }
            let jump = (self.rate1[u] - self.rate0[u]).abs();
            if jump <= part * self.rate1[u].abs().max(self.rate0[u].abs()) + core.eq.least_current[u] {
                return false;
            }
            match h1 {
                Some(h1) => {
                    let s_now = (self.rate1[u] - self.rate0[u]) / h;
                    let s_prev = (self.rate0[u] - self.rate_before[u]) / h1;
                    bends(s_now, s_prev)
                        || h2.is_some_and(|h2| bends(s_prev, (self.rate_before[u] - self.rate_older[u]) / h2))
                }
                None => true,
            }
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
        self.measure_coils(None);
    }
    /// The least size of the current of a coil that is coupled to others: see [`SHARED`]. `given`: what
    /// flows, if that has no size yet.
    fn measure_coils(&mut self, given: Option<&[f64]>) {
        for &(u, other, part) in &self.coupled {
            let there = given.map_or(self.size[other], |x| x[other].abs());
            self.size[u] = greater(self.size[u], part * there);
        }
    }

    /// The next corner of the sources.
    pub fn corner(&self) -> f64 {
        self.corner
    }
    /// See [`Drive::resting`].
    pub fn resting<'a>(&self, drive: &'a Drive, stop: f64) -> impl Iterator<Item = bool> + 'a {
        drive.resting(self.time, self.instant(self.time), stop)
    }

    fn at_corner(&self) -> bool {
        self.corner - self.time <= self.instant(self.time)
    }

    /// Waveforms may have a corner at the present time: start afresh from here.
    pub fn restart(&mut self, drive: &Drive) {
        self.restart_at(drive, true);
    }

    fn restart_at(&mut self, drive: &Drive, source_corner: bool) {
        self.discard();
        // Several calls at one time are one corner.
        let again = self.history.len() < 2;
        (self.row, self.since, self.settled) = (0, 0, false);
        (self.fast_burst, self.burst_drawn) = (self.can_fast_draw, 0);
        self.damping.from = 0.0;
        let instant = self.instant(self.time);
        if source_corner {
            let min_elapsed = 4.0 * instant;
            for slot in &mut self.noisy_undeclared {
                if slot.is_some_and(|m| self.time - m.last_rearm_time >= min_elapsed) {
                    *slot = None;
                }
            }
            self.noisy_kept.copy_from_slice(&self.noisy_undeclared);
        }
        self.history.keep(1);
        self.corner = drive.next_corner(self.time, instant);
        self.breaks.reach = self.h.min(self.corner - self.time);
        let part = if again { 0.3 } else { 1.0 };
        let usual = self.starts.iter().fold(f64::INFINITY, |a, &b| a.min(b));
        let before = self.h;
        self.h = self.h.min(usual).min(part * (self.corner - self.time)).max(self.fewest * instant);
        if self.h != before {
            self.set_by = SetBy::Restart;
        }
    }

    /// The longest step was not given but follows from the interval between points: it is for the eye,
    /// and a first step may be longer where a shorter one is wrong.
    pub fn may_be_longer(&mut self) {
        self.max_first = f64::INFINITY;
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
        let part = self.part_missed();
        let r = self.newton(core, t1, m.alpha, true, Some(if s.points > 1 { part } else { 0.0 }), s.compare)?;
        if let Some(failed) = r.failed() {
            return Ok(failed);
        }
        self.finish(core, m.alpha);
        if s.points > 1 {
            // What the formula leaves out, as a current, passed through the
            // circuit: a charge that follows q'' ' is off by `own` times that.
            let miss = self.miss(&core.eq, &core.opt, part) * part;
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
            if self.draws || self.drawing_now {
                // Judged when it is drawn.
                return Ok(if self.back(core, Of::Estimate) { Attempt::Done { error: miss, volts: miss } } else { Attempt::Diverged });
            }
            return Ok(self.judge_estimate(core, h, false)?.at_least(miss));
        }
        // A first step with no room for two stages is a few instants long. A node that
        // is somewhere else after it has jumped, and without a charge there nothing below
        // would tell. Where a jump ends is not for Newton's method to say: `cross` does.
        let bend = self.miss(&core.eq, &core.opt, MISSED) * MISSED;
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
        if !std::mem::replace(&mut self.inner.written, true) {
            std::mem::swap(&mut self.inner.x, &mut self.inner.x_kept);
        }
        self.inner.x.copy_from_slice(&self.x1);
        self.inner.rest.copy_from_slice(&self.dx);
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
        if let (true, Attempt::Done { error, .. }) = (start, &judged) {
            if !(self.draws || self.drawing_now)
                && core.opt.preset == Preset::Fast
                && core.opt.method == Integration::Trapezoidal
                && self.history.len() >= 2
            {
                let reflected = (1..n).any(|u| {
                    (self.inner.q[u] - self.q0[u]) * (self.q1[u] - self.inner.q[u]) > 0.0
                        && self.rate1[u] * self.inner.rate[u] < 0.0
                        && self.rate1[u].abs() > 0.25 * self.inner.rate[u].abs()
                });
                if reflected {
                    let h2 = (1.0 - 0.5 * g) * h;
                    for u in 1..n {
                        self.rate1[u] = (self.q1[u] - self.inner.q[u]) / h2;
                    }
                }
            }
            // Voltages that just follow the sources have no error, whatever the
            // step. But others look at what happens between its ends.
            // Unless they jumped at the start: that bend does not go away with a
            // shorter step. Nor does one within an instant, for lack of a shorter step.
            let shorter = h >= 2.0 * self.instant(t1);
            self.floor = floor;
            let bend = self.miss(&core.eq, &core.opt, MISSED) * (1.0 - 0.5 * g) / (2.0 - 0.5 * g);
            // After a jump the current is its average over the jump. A line no longer
            // than that one tells no more wrong about the charge than it did.
            let amps = if self.across && shorter && h > self.last && !(self.draws || self.drawing_now) {
                AMPS_AFTER_JUMP * self.amps(core, None, |u| self.x1[u] - self.predicted[u]) * (1.0 - 0.5 * g) / (2.0 - 0.5 * g)
            } else {
                0.0
            };
            self.floor = 0.0;
            // Where the past was only set aside, after refusals, nothing jumps at the start, and
            // what has jumped and settled does not do it again.
            let corner = self.history.len() < 2 && !self.settled;
            let jumped = corner && s.bend.is_some_and(|(longer, more)| bend > more * (h / longer).sqrt());
            self.bend = Some((h, bend));
            let volts = *error * CAUTION_FIRST;
            let judged = Attempt::Done { error: volts.max(amps), volts };
            if !jumped && shorter {
                return Ok(judged.at_least(bend));
            }
            if jumped && bend > REJECT && h > SEEN * self.long {
                let (node, by) = self.least_expected(core, core.eq.sys.n_nodes());
                self.bent = (by > BENT).then_some(node);
            }
            return Ok(judged);
        }
        // The estimate knows nothing of a source without memory.
        self.history.predict(s.points - 1, t1, &mut self.predicted);
        let miss = self.miss(&core.eq, &core.opt, MISSED) * MISSED;
        Ok(judged.at_least(miss))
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
    /// flows into: what is left of amperes that cancel there is no better than they are. With
    /// the length of a step `after` which charges are compared it need not be better than their
    /// rounding either.
    fn amps(&self, core: &Core, after: Option<f64>, error: impl Fn(usize) -> f64) -> f64 {
        let (eq, opt) = (&core.eq, &core.opt);
        let mut worst = 0.0;
        for ((u, nodes), reached) in self.sources.iter().zip(&self.reached) {
            let u = *u as usize;
            let error = error(u).abs();
            let within = |scale: f64, noise: f64| error / (opt.reltol * scale + eq.least[u] + noise);
            let own = greater(greater(self.size[u], self.x1[u].abs()), *reached);
            // Rarely needed.
            if within(own, 0.0) > worst {
                let noise = after.map_or(0.0, |h| {
                    let of = |r: &Unknown| eq.rounding_of(*r as usize, &self.x1, &self.drive, &self.values, 1.0 / h, 0.0, false);
                    nodes.iter().map(of).fold(0.0, f64::max)
                });
                worst = greater(within(own.max(self.through(core, nodes)), noise), worst);
            }
        }
        worst / opt.trtol
    }
    /// The largest single current at the quietest of these nodes at the end of the present
    /// attempt.
    fn through(&self, core: &Core, nodes: &[Unknown]) -> f64 {
        let at = |r: &Unknown| core.eq.largest_current(*r as usize, &self.x1, &self.drive, &self.values).max(self.rate1[*r as usize].abs());
        nodes.iter().map(at).fold(f64::INFINITY, f64::min)
    }
    /// The same, `weight` times, for errors `off` that come from charges at the ends of a step
    /// of length `h`. No current is better than rounding lets these charges be known: 10 pF at
    /// 1.8 V to 1e-26 C, which is 10 pA in 1 fs. The matrix factored last says how much of that
    /// reaches a source, through whatever is in between. The rates that the step begins with are as
    /// rough as the steps before were short.
    ///
    /// What is left counts for steps that pass, too. The shorter a step, the more rounding
    /// there is in its currents, so a length that rounding keeps from growing stays for good.
    fn amps_over(&mut self, core: &mut Core, h: f64, off: &[f64], weight: f64) -> f64 {
        let error = weight * self.amps(core, None, |u| off[u]);
        if error <= QUIET {
            return error;
        }
        let mut rounded = std::mem::take(&mut self.scratch);
        let mut noise = std::mem::take(&mut self.noise);
        core.eq.gross_charges(&self.x1, &self.values, &mut rounded);
        let rough = ROUNDED_CHARGE / h.min(self.rates_from);
        rounded.iter_mut().for_each(|q| *q *= rough);
        // No solution is needed where even all of it would not matter.
        let all: f64 = rounded.iter().sum();
        if weight * self.amps(core, None, |u| off[u].abs() - greater(all, 0.0).min(off[u].abs())) > 0.9 * error {
            (self.scratch, self.noise) = (rounded, noise);
            return error;
        }
        if !self.solve(core, &rounded, &mut noise, SolveFor::Rounding) {
            noise.fill(0.0);
        }
        // Between two charges the noise of both may cancel in the sum, but not in the circuit.
        for (u, nodes) in &self.sources {
            let u = *u as usize;
            noise[u] = nodes.iter().fold(noise[u].abs(), |n, r| greater(n, rounded[*r as usize]));
        }
        let error = weight * self.amps(core, None, |u| off[u].abs() - greater(noise[u], 0.0).min(off[u].abs()));
        (self.scratch, self.noise) = (rounded, noise);
        error
    }
    /// The part of the distance between solution and prediction that counts as error.
    fn part_missed(&self) -> f64 {
        if self.draws || self.drawing_now { drawn::MISS } else { MISSED }
    }
    /// Distance between solution and prediction, of which `part` is to count as error.
    fn miss(&self, eq: &Equations, opt: &Options, part: f64) -> f64 {
        let (x1, predicted) = (&self.x1[..], &self.predicted[..self.x1.len()]);
        loose(opt, part) * self.worst(eq, opt, |u| x1[u] - predicted[u])
    }
    /// The error of a step of length `h` whose cause, as a current, is in `residual`. In a
    /// `first` step the currents of sources do not count: one that grows from nothing is
    /// off by a part of itself that does not shrink with the step.
    fn judge_estimate(&mut self, core: &mut Core, h: f64, first: bool) -> Result<Attempt, Error> {
        if !self.back(core, Of::Estimate) {
            return Ok(Attempt::Diverged);
        }
        let volts = self.worst(&core.eq, &core.opt, |u| self.estimate[u]);
        let mut amps = if first { 0.0 } else { AMPS * self.amps(core, None, |u| self.estimate[u]) };
        if amps > REJECT && h <= LEAP * self.leap {
            return Ok(Attempt::Done { error: volts, volts });
        }
        if amps > REJECT {
            (self.leap, self.refusals) = (greater(self.leap, h), self.refusals + 1);
            if self.refusals > REFUSALS {
                amps = AMPS * self.amps(core, Some(h), |u| self.estimate[u]);
            }
        } else if h >= self.leap {
            (self.leap, self.refusals) = (0.0, 0);
        }
        Ok(Attempt::Done { error: greater(volts, amps), volts })
    }

    /// The error that names the device that had no value where the last attempt has failed, if
    /// one had none. A `jump` evaluates the devices on its own on its way.
    fn no_value(&self, core: &Core, jump: bool) -> Option<Error> {
        let way = self.follow.as_ref().filter(|_| jump).and_then(|f| core.eq.invalid(&f.values, true));
        way.or_else(|| core.eq.invalid(&self.values, true)).filter(|_| finite(&self.x1))
    }

    /// The unknown with the largest error in the last step, for its size: the error control
    /// keeps the steps short because of it. `None` if that error is next to nothing. Then
    /// something else keeps them short, and only rounding would pick the name.
    pub fn hardest(&self, eq: &Equations, opt: &Options) -> Option<Unknown> {
        let error = |u: usize| {
            let error = greater(self.estimate[u].abs(), self.part_missed() * (self.x1[u] - self.predicted[u]).abs());
            let size = greater(self.size[u], self.x1[u].abs());
            error * self.counts[u] / (opt.reltol * size + eq.least[u]) / opt.trtol
        };
        let worst = (1..eq.len()).max_by(|&a, &b| error(a).total_cmp(&error(b)))?;
        (error(worst) > NOTHING).then_some(worst as Unknown)
    }

    /// `e`, which ended the analysis, and which device could not follow if one was held.
    pub fn explained(&self, core: &mut Core, e: Error) -> Error {
        core.held = core.eq.held(&self.x1, &self.values).map(|(device, end)| (device, end, 1)).into_iter().collect();
        // Where a model ends the circuit finds no rest either, and no capacitor would help.
        let e = match e {
            Error::NoRest { time, unknown } if !core.held.is_empty() => Error::StepTooSmall { time, unknown },
            other => other,
        };
        core.explained(e)
    }

    /// Devices go on changing their states at one moment.
    fn restless(&self, core: &Core) -> Error {
        let moved = |u: usize| (self.x1[u] - self.predicted[u]).abs() * self.volts[u];
        let most = (1..core.eq.len()).max_by(|&a, &b| moved(a).total_cmp(&moved(b))).unwrap_or(0);
        Error::Restless { time: self.time, unknown: describe(&core.eq.sys, most as Unknown) }
    }
    /// The one of the first `among` unknowns that the last step has found farthest from where
    /// it was expected, and by how many tolerances.
    fn least_expected(&self, core: &Core, among: usize) -> (Unknown, f64) {
        let off = |u: usize| self.in_tolerances(&core.eq, &core.opt, u, self.x1[u] - self.predicted[u]);
        let each = (1..among).map(|u| (u as Unknown, off(u)));
        each.max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0, 0.0))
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

/// `part` of the distance between solution and prediction counts as error, and this many times
/// that: nothing passes with more than `STRAIGHT`, whatever `reltol` is.
fn loose(opt: &Options, part: f64) -> f64 {
    greater(1.0, opt.reltol * opt.trtol / (part * STRAIGHT))
}

/// Factor on the step that would just meet the error limit.
fn growth(error: f64, order: usize) -> f64 {
    // The same without the power, which most steps of a quiet circuit do not need.
    if error < QUIET && order <= 2 {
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

#[cfg(test)]
mod tests {
    use super::point::Basis;
    use super::Refused;
    use crate::equations::{Mode, Step, Way};
    use crate::{Simulator, TranSpec};
    use sumac_circuit::{Circuit, Device, Kind, ModelCard, ModelKind, Source, Wave, GROUND};
    use sumac_device::{Limiting, UnknownKind};

    /// The lengths that are tried, each tenth as long as the last unless `Refused` knows better.
    fn tried(most: f64, error: impl Fn(f64) -> Option<f64>) -> Vec<f64> {
        let (mut refused, mut h, mut all) = (Refused::default(), 1.0, vec![1.0]);
        while all.len() < 7 && error(h) != Some(0.0) {
            h = refused.next(h, error(h), 0.1 * h, most);
            all.push(h);
        }
        all
    }

    #[test]
    fn longer_first_steps_are_tried_only_where_shorter_ones_are_worse() {
        // An error of the step itself falls with its length.
        assert_eq!(tried(1e9, |h| Some(if h < 1e-3 { 0.0 } else { h })), [1.0, 0.1, 0.1 * 0.1, 0.1 * (0.1 * 0.1), 0.1 * (0.1 * (0.1 * 0.1))]);
        // What has settled falls the longer the step.
        assert_eq!(tried(1e9, |h| Some(if h > 50.0 { 0.0 } else { 10.0 / h })), [1.0, 0.1, 4.0, 16.0, 64.0]);
        // No step is longer than it may be. Then the search goes on where it was, once and for all.
        assert_eq!(tried(6.0, |h| Some(10.0 / h))[..5], [1.0, 0.1, 4.0, 6.0, 0.1 * 0.1]);
        assert_eq!(tried(1.0, |h| Some(10.0 / h))[..3], [1.0, 0.1, 0.1 * 0.1]);
        // A longer one is wrong for another reason, or hardly better.
        assert_eq!(tried(1e9, |h| (h < 2.0).then_some(10.0 / h))[..5], [1.0, 0.1, 4.0, 0.1 * 0.1, 0.1 * (0.1 * 0.1)]);
        assert_eq!(tried(1e9, |h| Some(if h > 2.0 { 9.0 } else { 10.0 / h }))[..4], [1.0, 0.1, 4.0, 0.1 * 0.1]);
    }

    /// 10 V on 1 mF are 10 mC, and rounding leaves 2e-18 C of that open. In a step of 1 fs those are
    /// 2 mA, which are no error of the step. In one of 1 us they are.
    #[test]
    fn the_tolerance_of_a_current_has_a_rounding_floor() {
        let mut c = Circuit::new("");
        let a = c.node("a");
        c.add(Device::new("v1", Kind::VSource, &[a, GROUND]).with_source(Source::dc(10.0))).unwrap();
        c.add(Device::new("r1", Kind::Resistor, &[a, GROUND]).with("r", 1e3)).unwrap();
        c.add(Device::new("c1", Kind::Capacitor, &[a, GROUND]).with("c", 1e-3)).unwrap();
        let mut sim = Simulator::new(c, &sumac_models::builders()).unwrap();
        sim.start_transient(&TranSpec { step: 1e-6, stop: 1e-3, max_step: None, uic: false }).unwrap();
        sim.propose(1e-3).unwrap();
        let s = sim.stepper.as_ref().unwrap();
        let (source, noise) = (s.sources[0].0 as usize, f64::EPSILON * 1e-2 / 1e-15);
        let off = |h: f64| s.amps(&sim.core, Some(h), |u| if u == source { noise } else { 0.0 });
        assert!(off(1e-15) < 0.1 && off(1e-6) > 10.0, "{} in 1 fs, {} in 1 us", off(1e-15), off(1e-6));
    }

    /// A coil of 1 nH hangs on a node at 29 V with 2 milliohm at it. One last digit there is 1.8e-12 A, and a
    /// correction of its current by a few of these has to pass: but only if it was found at this very
    /// point, no longer shrinks, and nothing more than rounding is left over anywhere. No voltage may be off.
    #[test]
    fn a_correction_that_rounding_has_made_is_accepted_and_no_other() {
        let mut c = Circuit::new("");
        let [p, b, q, load] = ["p", "b", "q", "load"].map(|name| c.node(name));
        c.add(Device::new("v1", Kind::VSource, &[p, GROUND]).with_source(Source::dc(30.0))).unwrap();
        for (name, nodes, r) in [("r1", [p, b], 1.0), ("r2", [b, load], 2e-3), ("r3", [load, GROUND], 30.0)] {
            c.add(Device::new(name, Kind::Resistor, &nodes).with("r", r)).unwrap();
        }
        let l1 = c.add(Device::new("l1", Kind::Inductor, &[b, q]).with("l", 1e-9)).unwrap();
        // The current of the coil controls a source at a node where a thousand times as much rounds.
        let [high, far] = ["high", "far"].map(|name| c.node(name));
        c.add(Device::new("v2", Kind::VSource, &[high, GROUND]).with_source(Source::dc(3e4))).unwrap();
        c.add(Device::new("f1", Kind::Cccs, &[far, GROUND]).with("gain", 1.0).with_controls(&[l1])).unwrap();
        for (name, nodes, r) in [("r4", [high, far], 2e-3), ("r5", [far, GROUND], 1e6)] {
            c.add(Device::new(name, Kind::Resistor, &nodes).with("r", r)).unwrap();
        }
        let card = [("is", 1e-14), ("cjo", 1e-12)].into_iter().collect();
        let diode = c.add_model(ModelCard { name: "dm".into(), kind: ModelKind::D, params: card });
        c.add(Device::new("d1", Kind::Diode, &[GROUND, q]).with_model(diode)).unwrap();
        let mut sim = Simulator::new(c, &sumac_models::builders()).unwrap();
        sim.start_transient(&TranSpec { step: 1e-9, stop: 1e-6, max_step: None, uic: false }).unwrap();
        sim.propose(1e-9).unwrap();
        let (core, s) = (&mut sim.core, sim.stepper.as_mut().unwrap());
        let coil = (1..core.eq.len()).find(|&u| core.eq.sys.kind(u as u32) == UnknownKind::Current && !core.eq.absorbed_currents().any(|a| a == u)).unwrap();
        let alpha = 2e9;
        // As if everything were exact here.
        s.known.iter_mut().zip(&s.values.charge).for_each(|(known, q)| *known = -alpha * q);
        let step = Step { alpha, known: &s.known, leftover: 0.0 };
        let sum = core.eq.rounding(b as usize, &s.x1, &s.drive, &s.values, Some(step), true);
        assert!(sum > 5e-11 && sum < 5e-10, "{sum:e} A");
        assert_eq!(core.eq.rounding_of_flow(coil, &s.x1, &s.drive, &s.values, step), sum);
        assert_eq!(core.eq.rounding_of_flow(b as usize, &s.x1, &s.drive, &s.values, step), 0.0, "a voltage has none");
        let there = core.eq.rounding(far as usize, &s.x1, &s.drive, &s.values, Some(step), true);
        assert!(there > 100.0 * sum, "{there:e} A, and yet the coil may not be off by that");

        let rounded = Basis { fresh: true, near: false, ahead: false, missed: 1.0, last: 1.0, stalled: true };
        let mut accepts = |(u, d): (usize, f64), left: f64, by: Basis| {
            s.dx.fill(0.0);
            s.residual.fill(0.0);
            (s.dx[u], s.residual[b as usize], s.moved) = (d, left, false);
            let update = s.largest_update(&core.eq, &core.opt);
            assert!(update > 1.0 || d == 0.0, "{update} tolerances");
            s.accepts(core, alpha, update, by)
        };
        let off = (coil, 8e-12);
        assert!(accepts(off, 0.0, rounded) && accepts(off, 0.9 * sum, rounded));
        assert!(!accepts(off, 2.0 * sum, rounded), "one leftover of twice its rounding");
        assert!(accepts((coil, 0.0), 2.0 * sum, rounded), "which is no matter where the correction is small");
        assert!(!accepts(off, 0.0, Basis { stalled: false, ..rounded }), "the next one may be smaller");
        assert!(!accepts(off, 0.0, Basis { fresh: false, near: true, ..rounded }), "with derivatives from elsewhere");
        assert!(!accepts((coil, 1.1 * sum), 0.0, rounded), "more than the sum at its node rounds by");
        assert!(!accepts((load as usize, 0.1), 0.0, rounded), "a voltage, though no device bends there");
    }
    /// Where no drawing of a step is found, its solution stands as it was before, though the devices were
    /// last evaluated somewhere else. The charge of a gate that counts along the way has to be that of the
    /// solution all the same: the next step counts from there. In a run of this pump, 10 us long, 31
    /// steps lost up to 11 fC each, where the largest charge of a gate was 146 fC.
    #[test]
    fn a_gate_has_the_charge_of_the_point_that_is_committed() {
        let mut c = Circuit::new("");
        let nodes: Vec<_> = ["vin", "n1", "n2", "n3", "n4", "out"].map(|name| c.node(name)).to_vec();
        let clocks = ["p1", "p2"].map(|name| c.node(name));
        c.add(Device::new("vdd", Kind::VSource, &[nodes[0], GROUND]).with_source(Source::dc(5.0))).unwrap();
        for (k, (v1, v2)) in [(0.0, 5.0), (5.0, 0.0)].into_iter().enumerate() {
            let wave = Wave::Pulse { v1, v2, delay: 0.0, rise: 1e-9, fall: 1e-9, width: 49e-9, period: 100e-9, cycles: 0.0 };
            c.add(Device::new(format!("v{k}"), Kind::VSource, &[clocks[k], GROUND]).with_source(Source::wave(wave))).unwrap();
        }
        let card = [
            ("level", 1.0), ("vto", 0.7), ("kp", 1e-4), ("gamma", 0.45), ("phi", 0.65), ("lambda", 0.02), ("tox", 2e-8), ("cgso", 2e-10),
            ("cgdo", 2e-10), ("cj", 1e-4), ("mj", 0.5), ("cjsw", 2e-10), ("mjsw", 0.33), ("pb", 0.8),
        ];
        let model = c.add_model(ModelCard { name: "n".into(), kind: ModelKind::Nmos, params: card.into_iter().collect() });
        for k in 0..5 {
            let m = Device::new(format!("m{k}"), Kind::Mosfet, &[nodes[k], nodes[k], nodes[k + 1], GROUND]).with_model(model);
            let sizes = [("w", 50e-6), ("l", 1e-6), ("ad", 1e-10), ("as", 1e-10), ("pd", 54e-6), ("ps", 54e-6)];
            c.add(sizes.into_iter().fold(m, |m, (name, value)| m.with(name, value))).unwrap();
        }
        for k in 0..4 {
            c.add(Device::new(format!("c{k}"), Kind::Capacitor, &[clocks[k % 2], nodes[k + 1]]).with("c", 1e-11)).unwrap();
        }
        c.add(Device::new("co", Kind::Capacitor, &[nodes[5], GROUND]).with("c", 2e-11)).unwrap();
        c.add(Device::new("rl", Kind::Resistor, &[nodes[5], GROUND]).with("r", 1e6)).unwrap();

        let mut sim = Simulator::new(c, &sumac_models::builders()).unwrap();
        let stop = 1e-5;
        sim.start_transient(&TranSpec { step: 1e-9, stop, max_step: None, uic: false }).unwrap();
        let (mut now, mut there) = (0.0, sim.core.eq.values());
        while now < stop {
            now = sim.propose(stop).unwrap();
            let (core, s) = (&mut sim.core, sim.stepper.as_ref().unwrap());
            let mode = Mode {
                time: now, charges: true, way: Way::On, derivatives: false, sums: false, limiting: Limiting::Off, hold: s.hold, gmin: core.opt.gmin,
            };
            core.eq.eval(&s.x1, &s.drive, mode, &mut there, &mut core.pool);
            let [mut has, mut should] = [Vec::new(), Vec::new()];
            core.eq.keep_along(&s.values.q, &mut has);
            core.eq.keep_along(&there.q, &mut should);
            assert!(has == should && !has.is_empty(), "at {now:e} s: {has:?} C for {should:?} C");
            sim.commit(false);
        }
        assert!(sim.committed()[nodes[5] as usize] > 8.0, "it pumps");
    }
}
