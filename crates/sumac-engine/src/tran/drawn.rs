/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Steps that end with the currents that belong to their end.
//!
//! The trapezoidal rule finds good charges, and rates that are twice the slope of the charge
//! over the step less the rate before. Where a source holds a node, its current is such a
//! rate. An error in it comes back with the other sign in every step, and no voltage shows
//! it. But the state at a moment says by itself how fast its charges move: of
//! `F(x, t) + dQ(x)/dt = 0` it is the part `F`. So the solution of the rule is *drawn* onto
//! the state close by whose charges move as fast as smooth waves let them. With `G` and `C`,
//! the derivatives of `F` and `Q` at the end of the step, with `w`, the slopes there of what the
//! sources add, with `h`, the length of the step, and `A = G + 2 C / h`, its matrix:
//!
//! 1. The slopes `p` of all unknowns come from an implicit step over the second half through the
//!    equations differentiated, `A p = 2 D / h - w`. `D` is the slope of the charges in the
//!    middle, which is that over the whole step.
//! 2. With `r`, the rates of the rule, the state that has the rates `C p` is `z` away, where
//!    `A z = r - C p`. Where conduction is faster than the step that takes the error off, and
//!    where it is slow there is next to nothing to be moved.
//! 3. All of `z` is right for what settles within the step. A smooth wave needs two thirds of it,
//!    and what grows must not be moved so far that it turns round: a latch would fall to the
//!    wrong side. So `y` is taken back, where `A y = (2 C / h) (z / 3 + k u)`: it passes through
//!    the storage of the circuit once more, and what settles fast does not get there.
//! 4. `u = z + h^2 v / 4`, where `A v` is the second difference of the rates, is what `z` and the
//!    error of the rule disagree about. It is of the fourth order, and with the right `k`, see
//!    [`kept`], an oscillation neither gains nor loses in the fourth order.
//!
//! That costs four solutions with the matrix of the step, but no other matrix. The end is `z - y`
//! from the solution of the rule. It solves an equation of the same form as any step, `F(x) +
//! (2 / h) Q(x) + known = 0`, with `known` such that the rates are `C p + (2 C / h) y`, and it has
//! to pass the test that every point has to pass.
//!
//! The rule and its drawing are solved for in one go ([`Stepper::together`]). The devices are
//! evaluated where the drawn state is expected, on their straight lines there the solution of
//! the rule is found and drawn, and if that is only a last correction away, it is the end of
//! the step. The test that a point has to pass asks whether these lines hold for the currents.
//! The drawing takes the current into a capacitance from them, too. So where the last
//! evaluation shows that they do not hold for the charges ([`Stepper::close_in`]), new ones are
//! taken there and everything is found again.
//!
//! The first step after a corner has no rates from before. It is found with two stages and drawn
//! when it is done, without `u` ([`Stepper::draw_first`]).

use super::newton::{Of, Signed};
use super::point::{settled, Basis, BEND, REACH, SAME};
use super::{greater, loose, Attempt, Formula, Setting, Stepper, MISSED, REJECT};
use crate::equations::{Equations, Hold, Mode, Values, Way};
use crate::solver::{finite, Reference};
use crate::{Core, Error, ErrorTerm};
use sumac_device::Limiting;

/// Part of the distance between prediction and solution that counts as error. The error of
/// the step itself is known better here than without the drawing, so this is a last resort.
pub(super) const MISS: f64 = 0.1;
/// The error of the drawn step, this many times: `trtol` is meant for an estimate that is
/// about as much too large.
const CAUTION_DRAWN: f64 = 3.0;
/// Weight of the error of a source's current against that of a voltage.
const AMPS_DRAWN: f64 = 0.3;
/// The same after a corner, where the estimate compares with a method of first order.
const AMPS_FIRST: f64 = 0.5;
/// A state that has to be moved by this many tolerances is not that of a smooth wave.
const GUARD: f64 = 4.0;
/// More than this part of [`GUARD`] is far. What the drawing moves is found with the derivatives at
/// hand, and up to [`REJECT`] a step is still kept: there they have to hold as well as anywhere, and
/// are not tried beyond [`BEND`]. See [`REACH`] for what that was measured with.
const MOVED_FAR: f64 = 1.0;
/// Weight of what a break within the step does to the charge that a source delivers: see
/// [`Breaks`].
const BREAK: f64 = 1.5;
/// In a step without a past a current has broken if the drawing takes off more than this part of
/// how far it has moved. Two stages follow what settles closer than that.
const BROKEN: f64 = 0.3;
/// After a step that was not drawn, this part of what keeps an oscillation (see [`kept`]). In
/// full it would add to one.
const AFTER_UNDRAWN: f64 = 0.9;
/// Further from the solution than this many tolerances there is nothing to draw yet.
const NEAR: f64 = 10.0;
/// `C p` was found with the capacitances of the place where the derivatives were taken. They
/// are taken to hold at the end of the step if the devices are within [`REACH`] bend lengths of
/// that place, and if the last evaluations leave no more over for a source than this many
/// tolerances of its current. Where a capacitance has jumped on the way, that is hundreds of them.
const UNFORESEEN: f64 = 1.0;
/// The most by which a mode that grows as `exp(s t)` may grow in a step, as the part `s h / 2` of
/// what the rule would turn round, at a `reltol` of 1e-3. The logarithm of its growth is then
/// right to 0.3 %. That error goes with the fifth power: at 0.5 it is 7 %, and at 0.7 the
/// drawing makes a latch decide in half the time.
const FOLLOWED: f64 = 0.3;
/// The same at this `reltol`.
pub(crate) fn followed(reltol: f64) -> f64 {
    let loose = sumac_num::math::exp(0.2 * sumac_num::math::ln(reltol / 1e-3));
    (FOLLOWED * loose).min(0.5)
}
/// So many times a step is made four times shorter to find one that can follow. What grows
/// faster than that is left to the test at the end of the step.
const SHORTER: usize = 6;
/// Within [`BEND`] bend lengths the derivatives of a device change by 22 % at most, and what grows
/// by about as much.
const SPARE: f64 = 1.25;
/// So many evaluations with derivatives and, once the drawn state is known, without.
const LOOKS: usize = 5;
const PASSES: usize = 3;
/// The same for a step that is to end at an event, which is solved to rounding.
const PASSES_AIMED: usize = 12;
/// The slope in time of a device that contains the time is taken over twice this part of the
/// time over which the slopes of the unknowns are.
pub(super) const LOOK_BACK: f64 = 1.0 / 16.0;

/// What the drawing needs besides the arrays of the step. Kept from step to step to spare the
/// allocation.
pub(super) struct Drawing {
    /// `known` of the trapezoidal rule.
    rule: Vec<f64>,
    /// Slopes of what the sources add, just before the end of the step.
    waves: Vec<f64>,
    /// From where the devices were evaluated to the solution of the rule, and what was left
    /// over there.
    step: Vec<f64>,
    left: Vec<f64>,
    right: Vec<f64>,
    /// `v`: `h^2 / 6` times that is the error of the rule.
    third: Vec<f64>,
    /// `C p` and `z`.
    rate: Vec<f64>,
    pub(super) moved: Vec<f64>,
    /// `u`: how far two results of third order are apart, times 1.5.
    apart: Vec<f64>,
    /// `y`, and the current that goes with it.
    pub(super) over: Vec<f64>,
    over_charge: Vec<f64>,
    /// Slopes of all unknowns at the end of the step.
    pub(super) slope: Vec<f64>,
    /// The solution of a step without a past, with Newton's last correction.
    end: Vec<f64>,
    /// The end of the step before it was drawn, with all that belongs to it.
    before: Undrawn,
    /// The terms of the error of the state drawn last, in the order of [`ErrorTerm`].
    terms: [f64; ErrorTerm::NAMES.len()],
}

#[derive(Default)]
struct Undrawn {
    x: Vec<f64>,
    estimate: Vec<f64>,
    q: Vec<f64>,
    rate: Vec<f64>,
    left: Vec<f64>,
    dx: Vec<f64>,
    known: Vec<f64>,
    current: Vec<f64>,
    charge: Vec<f64>,
    memory: Vec<f64>,
    /// See [`Equations::keep_along`].
    along: Vec<f64>,
}

impl Drawing {
    pub(super) fn new(n: usize) -> Drawing {
        let zero = || vec![0.0; n];
        Drawing {
            rule: zero(),
            waves: zero(),
            step: zero(),
            left: zero(),
            right: zero(),
            third: zero(),
            rate: zero(),
            moved: zero(),
            apart: zero(),
            over: zero(),
            over_charge: zero(),
            slope: zero(),
            end: zero(),
            before: Undrawn::default(),
            terms: [0.0; ErrorTerm::NAMES.len()],
        }
    }
    /// One more part of the error counts under this name.
    fn count(&mut self, term: ErrorTerm, error: f64) {
        let known = &mut self.terms[term as usize];
        *known = greater(*known, error);
    }
}

impl Undrawn {
    fn keep(&mut self, eq: &Equations, s: &Stepper) {
        self.x.clone_from(&s.x1);
        self.estimate.clone_from(&s.estimate);
        self.q.clone_from(&s.q1);
        self.rate.clone_from(&s.rate1);
        self.left.clone_from(&s.left);
        self.dx.clone_from(&s.dx);
        self.known.clone_from(&s.known);
        self.current.clone_from(&s.values.current);
        self.charge.clone_from(&s.values.charge);
        self.memory.clone_from(&s.values.new_memory);
        eq.keep_along(&s.values.q, &mut self.along);
    }
    fn give_back(&self, eq: &Equations, s: &mut Stepper) {
        s.x1.copy_from_slice(&self.x);
        s.q1.copy_from_slice(&self.q);
        s.rate1.copy_from_slice(&self.rate);
        s.left.copy_from_slice(&self.left);
        s.dx.copy_from_slice(&self.dx);
        s.known.copy_from_slice(&self.known);
        s.values.current.copy_from_slice(&self.current);
        s.values.charge.copy_from_slice(&self.charge);
        s.values.new_memory.copy_from_slice(&self.memory);
        eq.give_back_along(&self.along, &mut s.values.q);
        // The charges in `q1` are those of the solution already.
        s.moved = true;
    }
}

/// Where a current breaks, no two results agree about the charge it delivers in the step, and
/// that does not shrink with the step as other errors do: half the length is half the error.
/// So it counts in full in a step as long as the last smooth stretch, and in one shorter than
/// that in proportion.
#[derive(Default)]
pub(super) struct Breaks {
    /// What is left of that stretch.
    pub(super) reach: f64,
    /// How far the currents were apart in the last step and in the present attempt, and how
    /// many short steps have left that unchanged. A difference that no shorter step makes
    /// smaller is no break.
    last: f64,
    now: f64,
    same: u32,
}

/// So many steps, all shorter than half the reach, and a change by less than this part.
const UNCHANGED: u32 = 8;
const ALIKE: f64 = 0.1;

impl Breaks {
    /// The error that a break has left in a step of length `h`, where the results differ by
    /// `whole`.
    fn error(&mut self, whole: f64, h: f64) -> f64 {
        self.now = whole;
        if self.same >= UNCHANGED && self.alike() { 0.0 } else { whole * h / greater(h, self.reach) }
    }
    fn alike(&self) -> bool {
        (self.now / self.last - 1.0).abs() < ALIKE
    }
    /// A step of length `h` has been accepted.
    pub(super) fn commit(&mut self, h: f64) {
        if self.now <= REJECT || !self.alike() {
            self.same = 0;
        } else if h < 0.5 * self.reach {
            self.same += 1;
        }
        self.last = std::mem::take(&mut self.now);
        self.reach = greater(h, self.reach - h);
    }
}

/// What is known about modes that grow: see [`Stepper::tamed`].
#[derive(Default)]
pub(super) struct Growth {
    /// Up to this length a step has none that grows too fast. That was asked with these
    /// derivatives, which were taken here, with the devices in this state.
    clear: f64,
    id: u64,
    at: Vec<f64>,
    memory: Vec<f64>,
    /// Whether it was asked for so much more that it holds near that place as well.
    spare: bool,
    /// The length to ask for next, if it is longer than the step.
    next: f64,
    /// Signs of the pivots of such long steps that were found to be harmless.
    harmless: Option<Reference>,
}

/// Where the search for the end of a step begins.
#[derive(Clone, Copy, PartialEq)]
enum Guess {
    /// Where the committed point leads.
    Ahead,
    /// The solution of the rule is in `x1`.
    Solution,
}

/// The end of a step has to be found with other means, or the outcome of the attempt is clear.
enum Drawn {
    No,
    Yes(Attempt),
}

/// Whether the drawn state was found with the derivatives at hand.
#[derive(Clone, Copy, PartialEq)]
enum Found {
    No,
    Yes,
    /// It is in `x1`, but was drawn with the capacitances of another place.
    Elsewhere,
}

impl Stepper {
    /// One step of the trapezoidal rule, drawn.
    pub(super) fn drawn(&mut self, core: &mut Core, t1: f64, m: Formula, s: Setting) -> Result<Attempt, Error> {
        let mut d = self.drawing.take().expect("in place between the steps");
        let done = self.drawn_with(core, t1, m, s, &mut d);
        self.drawing = Some(d);
        done
    }
    fn drawn_with(&mut self, core: &mut Core, t1: f64, m: Formula, s: Setting, d: &mut Drawing) -> Result<Attempt, Error> {
        if let Drawn::Yes(attempt) = self.together(core, t1, s, Guess::Ahead, d)? {
            return Ok(attempt);
        }
        // First the rule by itself, with all that Newton's method can do.
        let attempt = self.one_stage(core, t1, m, s)?;
        let Attempt::Done { error, .. } = attempt else { return Ok(attempt) };
        let undrawn = greater(error, self.worst(&core.eq, &core.opt, |u| self.estimate[u]));
        d.before.keep(&core.eq, self);
        if let Drawn::Yes(attempt) = self.together(core, t1, s, Guess::Solution, d)? {
            return Ok(attempt);
        }
        d.before.give_back(&core.eq, self);
        self.is_drawn = false;
        Ok(Attempt::Done { error: undrawn, volts: undrawn })
    }

    /// The rule and its drawing in one iteration of Newton's method.
    fn together(&mut self, core: &mut Core, t1: f64, s: Setting, guess: Guess, d: &mut Drawing) -> Result<Drawn, Error> {
        let n = core.eq.len();
        let (h, h_before) = (t1 - self.from(), self.from() - self.history.time(1));
        let alpha = 2.0 / h;
        let linear = core.eq.sys.batches.is_empty();
        for u in 0..n {
            d.rule[u] = -alpha * self.q0[u] - self.rate0[u];
        }
        self.known.copy_from_slice(&d.rule);
        core.drive.at(t1, &mut self.drive);
        self.proven = false;
        self.is_drawn = false;
        if guess == Guess::Ahead {
            self.history.predict(s.points - 1, t1, &mut self.predicted);
            self.recall_slopes();
            self.ahead.length_next = 0.0;
            if self.slopes_id == 0 || !self.factor(core, alpha)? {
                return Ok(Drawn::No);
            }
            if linear {
                self.x1.copy_from_slice(&self.predicted);
            } else if !self.look_from_committed(core, t1, alpha) {
                return Ok(Drawn::No);
            }
        }
        let mut full = !linear;
        let mut last = f64::INFINITY;
        let mut drawn_before = false;
        for _ in 0..LOOKS {
            core.cancel.check()?;
            if !finite(&self.x1) || self.evaluate(core, t1, alpha, full, Limiting::On) {
                return Ok(Drawn::No);
            }
            if full && !self.factor(core, alpha)? || !self.back(core, Of::Residual) {
                return Ok(Drawn::No);
            }
            let update = self.largest_update(&core.eq, &core.opt);
            if !linear && update > NEAR && !drawn_before {
                if update > 0.5 * last {
                    return Ok(Drawn::No);
                }
                last = update;
                self.x1.iter_mut().zip(&self.dx).for_each(|(x, dx)| *x += dx);
                let error = self.miss(&core.eq, &core.opt, MISS) * MISS;
                if error > REJECT {
                    return Ok(Drawn::Yes(Attempt::Inaccurate { error }));
                }
                continue;
            }
            let error = match self.draw(core, t1, h, h_before, alpha, d)? {
                Some((error, _)) if error <= REJECT => error,
                Some((error, volts)) => return Ok(Drawn::Yes(Attempt::Done { error, volts })),
                None => return Ok(Drawn::No),
            };
            if guess == Guess::Solution {
                // Whether or not the drawn state is found, a break is one.
                let broken = self.broken(core, h, d);
                if broken > REJECT {
                    return Ok(Drawn::Yes(Attempt::Broken { error: broken }));
                }
            }
            let update = self.largest_update(&core.eq, &core.opt);
            let by = Basis { fresh: full, near: false, ahead: false, missed: 1.0, last, stalled: false };
            let found = if linear {
                // The solution of linear equations needs no second look.
                self.x1.iter_mut().zip(&self.dx).for_each(|(x, dx)| *x += dx);
                self.residual.fill(0.0);
                if finite(&self.x1) { Found::Yes } else { return Ok(Drawn::No) }
            } else if self.accepts(core, alpha, update, by) {
                Found::Yes
            } else {
                // Where the drawing had to move the state far, all hangs on its derivatives.
                let far = d.terms[ErrorTerm::Guard as usize] > MOVED_FAR;
                self.close_in(core, t1, alpha, update, if far { BEND } else { REACH })?
            };
            match found {
                Found::Yes => return self.arrived(core, t1, alpha, s, guess, error, d),
                Found::Elsewhere => {}
                Found::No => return Ok(Drawn::No),
            }
            (last, drawn_before) = (update, true);
            self.known.copy_from_slice(&d.rule);
            full = true;
        }
        Ok(Drawn::No)
    }

    /// On the straight lines of the devices around `x1`, where they were evaluated, find the
    /// solution of the rule, which is `dx` away, and draw it. Afterwards `dx`, `known` and
    /// `residual` are those of the drawn state. Returns the error of the step and that without the
    /// currents of sources, or nothing if there is no finite result.
    fn draw(&mut self, core: &mut Core, t1: f64, h: f64, h_before: f64, alpha: f64, d: &mut Drawing) -> Result<Option<(f64, f64)>, Error> {
        let n = core.eq.len();
        let miss = MISS * loose(&core.opt, MISS) * self.worst(&core.eq, &core.opt, |u| self.x1[u] + self.dx[u] - self.predicted[u]);
        if miss > REJECT {
            return Ok(Some((miss, miss)));
        }
        d.step.copy_from_slice(&self.dx);
        d.left.copy_from_slice(&self.residual);
        core.eq.charges_after(&mut self.values, &d.step, &mut self.q1, &mut core.pool);
        for u in 0..n {
            self.rate1[u] = alpha * self.q1[u] + d.rule[u];
        }
        if !self.pull(core, t1, h, d) {
            return Ok(None);
        }
        let amps = self.amps_over(core, h, &d.moved, AMPS_DRAWN);
        let guard = self.guard(core, t1, h, &d.moved);
        d.terms = [miss, guard, amps, 0.0, 0.0, 0.0, 0.0];
        let undrawn = greater(miss, guard);
        let error = greater(undrawn, amps);
        if error > REJECT {
            return Ok(Some((error, undrawn)));
        }
        // What the rule leaves out shows in the rates of the last three points.
        let scale = 2.0 / (h + h_before);
        for u in 1..n {
            d.right[u] = scale * ((self.rate1[u] - self.rate0[u]) / h - (self.rate0[u] - self.rate_before[u]) / h_before);
        }
        if !self.solve(core, &d.right, &mut d.third) {
            return Ok(None);
        }
        let part = self.kept(h_before / h);
        for u in 0..n {
            d.apart[u] = d.moved[u] + 0.25 * h * h * d.third[u];
            d.over[u] = d.moved[u] / 3.0 + part * d.apart[u];
        }
        if !self.pass_on(core, alpha, d) {
            return Ok(None);
        }
        // In a step of more than two time constants of a decay this is the error of the end, and
        // in a shorter one a third of `z`, but in between it passes through zero.
        let volts = CAUTION_DRAWN * self.worst(&core.eq, &core.opt, |u| d.over[u]);
        let amps = self.amps_over(core, h, &d.over, CAUTION_DRAWN * AMPS_DRAWN);
        d.count(ErrorTerm::VoltsOver, volts);
        d.count(ErrorTerm::CurrentsOver, amps);
        let volts = greater(undrawn, volts);
        let error = greater(error, greater(volts, amps));
        for u in 1..n {
            self.dx[u] = d.step[u] + d.moved[u] - d.over[u];
            self.known[u] = d.rate[u] + d.over_charge[u] - alpha * self.q1[u];
            self.residual[u] = d.left[u] - d.rule[u] + self.known[u];
        }
        // The charges at hand belong to the solution of the rule.
        self.moved = false;
        Ok(Some((error, volts)))
    }

    /// See [`kept`]; the step before was `r` times as long.
    fn kept(&self, r: f64) -> f64 {
        kept(r) * if self.slopes_known { 1.0 } else { AFTER_UNDRAWN }
    }

    /// By how much more than `mean` the unknown `u` has been on average over the present step of
    /// length `h`, as far as the drawing has a part in it. `mean` belongs to the solution before it
    /// was drawn, which ended at `end`.
    ///
    /// The charges at both ends of a step are known, and so is what has flowed in it: with the
    /// devices on straight lines the mean of all unknowns is the `m` with `G m + b = -(Q1 - Q0) / h`,
    /// where `b` is the mean of what the sources add. The mean of the rule is that of its own end.
    /// The drawing moves the charges on by `C (z - y)`, for which `G more = -C (z - y) / h` has to
    /// flow. The equations of the drawing solve that: every vector in it is there already.
    pub(super) fn drawn_more(&self, u: usize, past: bool, h: f64, mean: f64, end: f64) -> f64 {
        let d = self.drawing.as_ref().expect("in place between the steps");
        let ahead = 0.5 * h * d.slope[u] - d.moved[u];
        let more = if past {
            let part = self.kept((self.from() - self.history.time(1)) / h);
            0.125 * part * h * h * (self.bend(u, h, end) - d.third[u]) - 0.5 * (2.0 / 3.0 - part) * (ahead - 0.5 * (end - self.history.newest()[u]))
        } else {
            (end - mean - ahead) / 3.0
        };
        more - 0.5 * d.over[u]
    }
    /// By how much the slope of an unknown falls per time, as the last two points and the `end` of a
    /// step of length `h` say.
    pub(super) fn bend(&self, u: usize, h: f64, end: f64) -> f64 {
        let before = self.from() - self.history.time(1);
        let (now, older) = (self.history.newest()[u], self.history.older()[u]);
        2.0 / (h + before) * ((now - older) / before - (end - now) / h)
    }
    /// The charge that the drawing has moved at the nodes, all of it over the length of the step.
    pub(super) fn drawn_charge(&self, eq: &Equations) -> f64 {
        let d = self.drawing.as_ref().expect("in place between the steps");
        // `2 / h` times the charge of the solution of the rule is what `known` leaves of these rates.
        eq.nodes().map(|u| 0.5 * (self.rate1[u] - d.rate[u] - d.over_charge[u]).abs()).sum()
    }

    /// Which term the `error` of the step just drawn is; of equal ones the first.
    pub(super) fn largest_term(&self, error: f64) -> ErrorTerm {
        use ErrorTerm::*;
        let terms = &self.drawing.as_ref().expect("in place between the steps").terms;
        let largest = [Miss, Guard, CurrentsMoved, VoltsOver, CurrentsOver, Break, NotDrawn]
            .into_iter()
            .reduce(|a, b| if terms[b as usize] > terms[a as usize] { b } else { a })
            .expect("there are terms");
        debug_assert_eq!(terms[largest as usize], error, "a term of the error is not counted");
        largest
    }

    /// What is in `over` passes through the circuit once more: that is how far the state has
    /// moved too much. Returns false if there is no finite result.
    fn pass_on(&mut self, core: &mut Core, alpha: f64, d: &mut Drawing) -> bool {
        self.store(core, &d.over, &mut d.over_charge);
        d.over_charge.iter_mut().for_each(|c| *c *= alpha);
        self.solve(core, &d.over_charge, &mut d.over)
    }

    /// The error of a step of length `h`, just drawn, if a source's current breaks within it.
    fn broken(&mut self, core: &mut Core, h: f64, d: &Drawing) -> f64 {
        if h < 2.0 * self.instant(self.from()) {
            return 0.0;
        }
        let whole = self.amps_over(core, h, &d.apart, BREAK);
        self.breaks.error(whole, h)
    }

    /// Both steps of the drawing: from the charges `q1` and the rates `rate1` of a solution at
    /// `t1`, a time `h` after the committed point, the slopes there, their rates, and by how much
    /// the state moves that has them. Returns false if there is no finite result.
    fn pull(&mut self, core: &mut Core, t1: f64, h: f64, d: &mut Drawing) -> bool {
        self.slopes_in_time(core, t1, 0.5 * h, &mut d.waves);
        for u in 1..self.x1.len() {
            d.right[u] = 2.0 * (self.q1[u] - self.q0[u]) / (h * h) - d.waves[u];
        }
        if !self.solve(core, &d.right, &mut d.slope) {
            return false;
        }
        self.store(core, &d.slope, &mut d.rate);
        for u in 1..self.x1.len() {
            d.right[u] = self.rate1[u] - d.rate[u];
        }
        self.solve(core, &d.right, &mut d.moved)
    }

    /// `x1` is the end of the step. What is left to be asked is whether anything breaks in it.
    #[allow(clippy::too_many_arguments)]
    fn arrived(&mut self, core: &mut Core, t1: f64, alpha: f64, s: Setting, guess: Guess, error: f64, d: &mut Drawing) -> Result<Drawn, Error> {
        let broken = self.broken(core, t1 - self.from(), d);
        if broken > REJECT {
            return Ok(Drawn::Yes(Attempt::Broken { error: broken }));
        }
        let error = greater(error, broken);
        d.count(ErrorTerm::Break, broken);
        if guess == Guess::Ahead && !core.eq.sys.batches.is_empty() {
            self.remember_curve(t1, false);
        }
        if self.turns(core, alpha, s)? {
            return Ok(Drawn::Yes(Attempt::Unstable));
        }
        self.finish(core, alpha);
        (self.proven, self.is_drawn) = (true, true);
        Ok(Drawn::Yes(Attempt::Done { error, volts: error }))
    }

    /// The longest step from the committed point, at most `h`, in which nothing grows by more than
    /// the drawing can follow. While a mode is smaller than the tolerances, no error shows it, but
    /// its growth is what decides when a latch falls.
    pub(super) fn tamed(&mut self, core: &mut Core, h: f64) -> Result<f64, Error> {
        self.recall_slopes();
        if self.slopes_id == 0 || h <= self.growth.clear && self.as_when_asked(&core.eq) {
            return Ok(h);
        }
        let mut g = std::mem::take(&mut self.growth_next);
        g.id = self.slopes_id;
        g.at.clone_from(&self.slopes_at);
        g.memory.clone_from(&self.values.memory);
        g.harmless.clone_from(&self.growth.harmless);
        // Where nothing grows, as in most circuits, one answer does for many steps.
        let long = greater(self.growth.next, h).min(self.max_step);
        g.spare = self.grows_slowly(core, SPARE * long, &mut g.harmless)?;
        let mut length = h;
        if g.spare {
            (g.clear, g.next) = (long, 4.0 * long);
        } else {
            length = self.slow_length(core, h, &mut g.harmless)?;
            (g.clear, g.next) = (length, 0.0);
        }
        self.growth_next = g;
        self.asked = true;
        Ok(length)
    }

    /// The same by shorter and shorter steps. What grows faster than any of them can follow is
    /// left to the test at the end of the step.
    fn slow_length(&mut self, core: &mut Core, h: f64, harmless: &mut Option<Reference>) -> Result<f64, Error> {
        let mut length = h;
        for _ in 0..=SHORTER {
            if self.grows_slowly(core, length, harmless)? {
                let twice = length < h && self.grows_slowly(core, 2.0 * length, harmless)?;
                return Ok(if twice { 2.0 * length } else { length });
            }
            length *= 0.25;
        }
        Ok(h)
    }

    /// Whether the derivatives of the committed point are those with which [`Stepper::tamed`] has
    /// last asked, or so close that the answer holds.
    fn as_when_asked(&self, eq: &Equations) -> bool {
        let g = &self.growth;
        let near = |((x, at), bend): ((&f64, &f64), &f64)| (x - at).abs() <= BEND * bend;
        g.id == self.slopes_id
            || g.spare
                && eq.declared
                && !self.acts_by_itself
                && g.memory == self.values.memory
                && self.slopes_at.iter().zip(&g.at).zip(&eq.bend).all(near)
    }

    /// Whether a step of length `h` can follow everything that grows with the derivatives at
    /// hand. A mode that grows faster changes the signs of the pivots between such a matrix and
    /// that of a short step.
    fn grows_slowly(&mut self, core: &mut Core, h: f64, harmless: &mut Option<Reference>) -> Result<bool, Error> {
        let Some(signs) = self.signs.take() else { return Ok(true) };
        let alpha = followed(core.opt.reltol) * 2.0 / h;
        let known = harmless.as_ref().filter(|known| known.short == signs.short).unwrap_or(&signs);
        let checked = match self.factor(core, alpha)? {
            true => self.check_signs(core, alpha, Some(known))?,
            // Something grows at just this rate.
            false => Signed::Wrong,
        };
        let slowly = !matches!(checked, Signed::Wrong);
        if let Signed::Anew(Reference { also: Some(also), .. }) = checked {
            *harmless = Some(Reference { short: signs.short.clone(), also: Some(also) });
        }
        self.signs = Some(signs);
        Ok(slowly)
    }

    /// Whether something grows so fast that the matrix factored last turns it round.
    fn turns(&mut self, core: &mut Core, alpha: f64, s: Setting) -> Result<bool, Error> {
        let reference = if s.compare { self.signs.take() } else { None };
        let checked = self.check_signs(core, alpha, reference.as_ref());
        if s.compare {
            self.signs = reference;
        }
        Ok(match checked? {
            Signed::AsBefore => {
                self.signs_next = None;
                false
            }
            Signed::Anew(signs) => {
                self.signs_next = Some(signs);
                false
            }
            Signed::Wrong => true,
        })
    }

    /// Newton's method with the derivatives at hand, towards the state that `known` stands for.
    /// `dx` is the first correction, of size `last`. Where those derivatives do not lead there,
    /// or do not hold there, `x1` is the place to take new ones. They are tried as far as `reach`
    /// bend lengths from where they were taken: see [`REACH`].
    fn close_in(&mut self, core: &mut Core, t1: f64, alpha: f64, mut last: f64, reach: f64) -> Result<Found, Error> {
        let mut foreseen = true;
        for _ in 0..if self.aimed { PASSES_AIMED } else { PASSES } {
            self.x1.iter_mut().zip(&self.dx).for_each(|(x, dx)| *x += dx);
            if !finite(&self.x1) {
                return Ok(Found::No);
            }
            if !self.within_bends(&core.eq, reach) {
                return Ok(Found::Elsewhere);
            }
            if self.evaluate(core, t1, alpha, false, Limiting::On) || !self.back(core, Of::Residual) {
                return Ok(Found::No);
            }
            let dx = std::mem::take(&mut self.dx);
            let most = UNFORESEEN / core.opt.trtol;
            foreseen &= self.amps_over(core, 2.0 / alpha, &dx, 1.0) <= most;
            self.dx = dx;
            let update = self.largest_update(&core.eq, &core.opt);
            // Next to where they were taken the derivatives are as good as new.
            let near = self.close_to_slopes(&core.eq);
            let most = if near { 2.0 * SAME } else { 1.0 };
            let missed = if last.is_finite() { (update / last).min(most) } else { most };
            // Then only rounding keeps a small correction from getting smaller, as in `newton`. In
            // 10 uOhm at 1 V it makes 10 pA.
            let stalled = near && last <= settled(&core.opt) && update > 0.5 * last;
            let by = Basis { fresh: false, near: false, ahead: false, missed, last, stalled };
            if self.accepts(core, alpha, update, by) {
                return Ok(if foreseen { Found::Yes } else { Found::Elsewhere });
            }
            if update > 0.5 * last {
                break;
            }
            last = update;
        }
        Ok(Found::Elsewhere)
    }

    /// One stage of the rule from the rates at the committed point, for where no point before it
    /// tells anything: after a jump, or where two longer steps have failed. The change of the
    /// rates counts as error in full, so that what settles after a jump is followed.
    pub(super) fn from_rates(&mut self, core: &mut Core, t1: f64, h: f64, s: Setting) -> Result<Attempt, Error> {
        self.is_drawn = false;
        let alpha = 2.0 / h;
        for u in 0..self.x1.len() {
            self.known[u] = -alpha * self.q0[u] - self.rate0[u];
        }
        self.predicted.copy_from_slice(self.history.newest());
        self.x1.copy_from_slice(&self.predicted);
        if let Some(failed) = self.newton(core, t1, alpha, true, None, s.compare)?.failed() {
            return Ok(failed);
        }
        self.finish(core, alpha);
        // Where a source takes a node is known.
        let off = |u: usize| if core.eq.holds(u) { 0.0 } else { self.x1[u] - self.predicted[u] };
        let error = MISSED * loose(&core.opt, MISSED) * self.worst(&core.eq, &core.opt, off);
        if error > REJECT {
            return Ok(Attempt::Inaccurate { error });
        }
        for u in 1..self.x1.len() {
            self.residual[u] = self.rate1[u] - self.rate0[u];
        }
        self.residual[0] = 0.0;
        if !self.back(core, Of::Estimate) {
            return Ok(Attempt::Diverged);
        }
        let error = self.worst(&core.eq, &core.opt, |u| 2.0 * self.estimate[u]);
        self.draw_first(core, t1, h, s, alpha, Attempt::Done { error, volts: error })
    }

    /// Draw the end of a step without a past, which was solved with `solved` for `alpha`. Where
    /// that fails the end stays as it is.
    pub(super) fn draw_first(&mut self, core: &mut Core, t1: f64, h: f64, s: Setting, solved: f64, attempt: Attempt) -> Result<Attempt, Error> {
        self.is_drawn = false;
        let Attempt::Done { error, volts } = attempt else { return Ok(attempt) };
        if error > REJECT {
            return Ok(attempt);
        }
        for (reached, (u, _)) in self.reached.iter_mut().zip(&self.sources) {
            *reached = greater(*reached, self.x1[*u as usize].abs());
        }
        let mut d = self.drawing.take().expect("in place between the steps");
        let done = self.draw_first_with(core, t1, h, s, solved, (error, volts), &mut d);
        self.drawing = Some(d);
        done
    }
    #[allow(clippy::too_many_arguments)]
    fn draw_first_with(&mut self, core: &mut Core, t1: f64, h: f64, s: Setting, solved: f64, found: (f64, f64), d: &mut Drawing) -> Result<Attempt, Error> {
        let alpha = 2.0 / h;
        let linear = core.eq.sys.batches.is_empty();
        d.before.keep(&core.eq, self);
        d.end.copy_from_slice(&self.x1);
        if !linear {
            d.end.iter_mut().zip(&self.dx).for_each(|(x, dx)| *x += dx);
        }
        let (mut error, mut volts) = found;
        d.terms.fill(0.0);
        d.count(ErrorTerm::NotDrawn, error);
        for look in 0..LOOKS {
            // The derivatives of the end itself. The next step begins with them.
            if !linear && self.evaluate(core, t1, solved, true, Limiting::Adopt) {
                break;
            }
            if look > 0 {
                // With other capacitances the equations have another solution.
                if !self.factor(core, solved)? || !self.back(core, Of::Residual) {
                    break;
                }
                core.eq.charges_after(&mut self.values, &self.dx, &mut self.q1, &mut core.pool);
                for u in 0..self.x1.len() {
                    self.rate1[u] = solved * self.q1[u] + self.known[u];
                    d.end[u] = self.x1[u] + self.dx[u];
                }
            }
            // What the derivatives of the committed point did not show, as when a clock has risen
            // in this step.
            if look == 0 && s.compare && h > 32.0 * self.instant(t1) {
                let mut harmless = self.growth.harmless.clone();
                if !self.grows_slowly(core, h, &mut harmless)? {
                    d.before.give_back(&core.eq, self);
                    return Ok(Attempt::Unstable);
                }
            }
            // The two stages have another matrix, which knows less of what grows fast.
            if !self.factor(core, alpha)? || self.turns(core, alpha, s)? {
                break;
            }
            let renewed = core.stats.renewed;
            if h >= 2.0 * self.instant(t1) {
                // What the error of the two stages does to the currents of sources, once it is
                // drawn. The current through any resistance into any capacitance is off by half
                // as much at most.
                self.store(core, &d.before.estimate, &mut d.right);
                d.right.iter_mut().for_each(|c| *c *= alpha);
                if !self.solve(core, &d.right, &mut d.over) {
                    break;
                }
                // Where no step is shorter it stands if the voltages are right. In its place a jump would
                // be crossed, and then nothing tells how large any error is.
                if !self.shortest_first {
                    let amps = self.amps_over(core, h, &d.over, AMPS_FIRST);
                    d.count(ErrorTerm::CurrentsOver, amps);
                    error = greater(error, amps);
                }
            }
            if error > REJECT || !self.pull(core, t1, h, d) {
                break;
            }
            let guard = self.guard(core, t1, h, &d.moved);
            d.count(ErrorTerm::Guard, guard);
            volts = greater(volts, guard);
            error = greater(error, volts);
            d.over.iter_mut().zip(&d.moved).for_each(|(over, z)| *over = z / 3.0);
            if error > REJECT || !self.pass_on(core, alpha, d) {
                break;
            }
            let from = self.history.newest();
            for u in 1..self.x1.len() {
                self.known[u] = d.rate[u] + d.over_charge[u] - alpha * self.q1[u];
                // From where the devices are to the solution, and on to the drawn state.
                let taken_off = d.moved[u] - d.over[u];
                self.dx[u] = d.end[u] - self.x1[u] + taken_off;
                let way = (d.end[u] + taken_off - from[u]).abs();
                d.apart[u] = if taken_off.abs() > BROKEN * way { taken_off } else { 0.0 };
            }
            let broken = if self.shortest_first { 0.0 } else { self.broken(core, h, d) };
            if broken > REJECT {
                d.before.give_back(&core.eq, self);
                return Ok(Attempt::Broken { error: broken });
            }
            let found = if linear {
                self.x1.iter_mut().zip(&self.dx).for_each(|(x, dx)| *x += dx);
                self.residual.fill(0.0);
                // The charges at hand are those of the solution.
                self.moved = false;
                Found::Yes
            } else {
                // Behind a corner nothing but its derivatives speaks for the drawing.
                self.close_in(core, t1, alpha, f64::INFINITY, BEND)?
            };
            match found {
                // A solution that needed other pivots has other signs as well.
                Found::Yes if core.stats.renewed != renewed && self.turns(core, alpha, s)? => break,
                Found::Yes => {
                    self.finish(core, alpha);
                    (self.is_drawn, self.first_volts) = (true, volts);
                    return Ok(Attempt::Done { error, volts });
                }
                Found::Elsewhere => self.known.copy_from_slice(&d.before.known),
                Found::No => break,
            }
        }
        d.before.give_back(&core.eq, self);
        Ok(Attempt::Done { error, volts })
    }

    /// The slopes in time of the equations at the point in `x1`, where they have just been
    /// evaluated, on the side before `t`: those of the sources, and those of devices that
    /// contain the time, from two looks back over a part of `length`.
    fn slopes_in_time(&mut self, core: &mut Core, t: f64, length: f64, out: &mut [f64]) {
        core.drive.slopes(t, self.instant(t), false, out);
        if self.acts_by_itself {
            let mut beside = self.beside.take().unwrap_or_else(|| Box::new(core.eq.values()));
            beside.memory.copy_from_slice(&self.values.memory);
            add_slopes(core, &self.x1, &self.drive, &self.values.current, t, -LOOK_BACK * length, &mut beside, out);
            self.beside = Some(beside);
        }
    }

    /// The error of a state that had to be moved by `z`. Within an instant rounding moves it.
    fn guard(&self, core: &Core, t1: f64, h: f64, z: &[f64]) -> f64 {
        if h < 2.0 * self.instant(t1) {
            return 0.0;
        }
        self.worst(&core.eq, &core.opt, |u| z[u]) * core.opt.trtol / GUARD
    }
}

/// Add the slopes in time of what devices add to the equations at the point `x` at time `t`,
/// where that is `now`: those of the parabola through `now` and two more looks, one and two
/// times `away` from there.
#[allow(clippy::too_many_arguments)]
pub(super) fn add_slopes(core: &mut Core, x: &[f64], drive: &[f64], now: &[f64], t: f64, away: f64, beside: &mut Values, out: &mut [f64]) {
    for (looks, weight) in [(1.0, 4.0), (2.0, -1.0)] {
        look_aside(core, x, drive, t + looks * away, beside);
        for (out, (there, now)) in out.iter_mut().zip(beside.current.iter().zip(now)) {
            *out += weight * (there - now) / (2.0 * away);
        }
    }
    out[0] = 0.0;
}

/// Look at the currents that would flow at the time `t`, at the point `x` and with nothing else
/// changed.
pub(super) fn look_aside(core: &mut Core, x: &[f64], drive: &[f64], t: f64, beside: &mut Values) {
    let Core { eq, opt, pool, stats, .. } = core;
    let mode = Mode {
        time: t,
        charges: false,
        way: Way::On,
        derivatives: false,
        sums: false,
        limiting: Limiting::Off,
        hold: Hold::All,
        gmin: opt.gmin,
    };
    eq.eval(x, drive, mode, beside, pool);
    stats.checks += 1;
}

/// How much of the difference between two results of third order goes into the end of a step,
/// where the step before was `r` times as long: so much that an oscillation neither gains nor
/// loses in the fourth order of the step.
fn kept(r: f64) -> f64 {
    (1.0 + r) / (3.0 + 6.0 * r + 2.0 * r * r)
}
