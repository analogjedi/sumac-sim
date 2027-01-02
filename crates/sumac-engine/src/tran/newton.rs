/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The equations of one point, solved with Newton's method.

use super::point::{settled, Basis, Descent, BEND, REACHED, SAME};
use super::{Attempt, Stepper, REJECT};
use crate::equations::{Equations, Mode, Way};
use crate::reduced::Reduced;
use crate::solver::{explain, finite, Reference, Solver};
use crate::{Core, Error, FactorFor, SolveFor};
use sumac_device::Limiting;
use sumac_sparse::Error as LuError;

/// Derivatives are renewed when an iteration shrinks the error by less than this.
const SLOW: f64 = 0.2;
/// The same after a correction by this part of the voltage. The first one does
/// not count if its derivatives were new: then the next is much smaller.
const FAR: f64 = 0.1;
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
/// Derivatives of an earlier step are used if the second correction then shrank to
/// `r` times the first with `DRIFT * r` at most `STALE`, and if the third would be
/// within the tolerance. The benchmark does not care whether `DRIFT` is 2 or 10.
const DRIFT: f64 = 5.0;
const STALE: f64 = 0.1;
/// After a step that needed a third pass in spite of old derivatives, that many steps
/// begin with new ones. From 2 to 30 the work differs by 0.5 %, 0 costs 2 %.
const PATIENCE: u32 = 8;
/// Two steps are as long as each other if they differ by this part.
const AS_LONG: f64 = 1e-11;
/// Second passes bring derivatives as well if without them the correction after the
/// next would exceed this many tolerances. Never doing so costs 4 %.
const HURRY: f64 = 2.0;

/// How Newton's method did in the last steps of one stage: the first correction,
/// how much smaller the second was, and for how many steps to begin with new
/// derivatives.
#[derive(Clone, Copy, Default)]
pub(super) struct Pace {
    pub(super) first: f64,
    pub(super) ratio: f64,
    pub(super) wait: u32,
    pub(super) known: bool,
    /// Careful searches to leave out since the last one found nothing. While a
    /// comparator is about to flip, one step after the other ends beyond the last
    /// solution, and only a shorter one helps.
    pub(super) futile: u32,
}

/// The guess from the committed point: where straight lines in place of all devices
/// lead, plus what their curvature added in the steps before.
pub(super) struct Ahead {
    pub(super) straight: Vec<f64>,
    /// What it added in the last step, and in the one before. How long those steps were,
    /// or 0 if nothing is known.
    pub(super) curve: Vec<f64>,
    pub(super) curve_older: Vec<f64>,
    pub(super) length: f64,
    pub(super) length_older: f64,
    /// What the present proposal would leave for the next.
    pub(super) curve_next: Vec<f64>,
    pub(super) length_next: f64,
}

impl Stepper {
    /// Solve the equations at time `t`, starting from the guess in `x1`; `known`
    /// is set. Without `fresh`, the matrix factored last will do at first.
    ///
    /// With `part`, `x1` is the prediction of a whole step and that part of the
    /// distance to the solution is the step's error, which the first correction
    /// already tells roughly.
    pub(super) fn newton(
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
        // They are as good as new where every voltage is still close to where they were
        // taken. Those of the start are not used, whatever a discarded proposal has done
        // since.
        let same = whole && fresh && self.close_to_slopes(&core.eq);
        let old = same || whole && fresh && self.proven && self.pace.known && self.pace.wait == 0
            && DRIFT * self.pace.ratio <= STALE
            && sumac_num::Lane::sq(DRIFT * self.pace.ratio) * self.pace.first <= settled;
        self.proven = false;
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
        let mut descent = Descent::new();
        self.ahead.length_next = 0.0;
        let ahead = old && part.is_some_and(|p| p > 0.0);
        let mut moved = 0.0;
        if ahead {
            if !self.look_from_committed(core, t, alpha) {
                return Ok(Newton::Failed);
            }
            moved = self.largest_update(&core.eq, &core.opt);
        }
        // The look may have led away from where the derivatives were taken.
        let near = same && (!ahead || self.close_to_slopes(&core.eq));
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
            // How far the devices were from the straight lines, compared with how far
            // the unknowns have moved, tells about the derivatives as well.
            let first_look = ahead && k == 0;
            let turned = if first_look && !limited { self.largest_bend(eq, opt) / moved } else { 1.0 };
            let stalled = full && !limited && descent.halts(update);
            let by = Basis { fresh: full, near: near && k == 0, ahead: first_look, missed: ratio.min(turned), last, stalled };
            solved = !limited && self.accepts(core, alpha, update, by);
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
                let error = if part > 0.0 { self.miss(eq, opt, part) * part } else { 0.0 };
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
            full = limited || far || self.steep || (k > 0 && ratio > SLOW);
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
            self.remember_curve(t, linear);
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
        self.proven = true;
        match checked? {
            Signed::AsBefore => self.signs_next = None,
            Signed::Anew(signs) => self.signs_next = Some(signs),
            Signed::Wrong => return Ok(Newton::Unstable),
        }
        Ok(Newton::Solved)
    }

    /// Whether the derivatives at hand were taken so close to `x1` that they are as good as
    /// new.
    pub(super) fn close_to_slopes(&self, eq: &Equations) -> bool {
        self.slopes_id > 0 && eq.declared && self.within_bends(eq, SAME)
    }
    /// Whether no node is farther from where the derivatives were taken than by this many bend
    /// lengths of the devices there.
    pub(super) fn within_bends(&self, eq: &Equations, most: f64) -> bool {
        let near = |((x, at), bend): ((&f64, &f64), &f64)| (x - at).abs() <= most * bend;
        self.x1.iter().zip(&self.slopes_at).zip(&eq.bend).all(near)
    }

    /// Go back to the derivatives of the committed point.
    pub(super) fn recall_slopes(&mut self) {
        if std::mem::take(&mut self.written) {
            std::mem::swap(&mut self.values.slopes, &mut self.slopes_kept);
            std::mem::swap(&mut self.slopes_id, &mut self.kept_id);
            std::mem::swap(&mut self.slopes_at, &mut self.kept_at);
        }
    }

    /// What the curvature of the devices added to the guess for the solution at `t`. `there`:
    /// `x1` is the solution, and not a last correction short of it.
    pub(super) fn remember_curve(&mut self, t: f64, there: bool) {
        let from = self.history.newest();
        let rest = if there { 0.0 } else { 1.0 };
        let points = self.x1.iter().zip(&self.dx).zip(from).zip(&self.ahead.straight);
        for (c, (((x, dx), x0), d)) in self.ahead.curve_next.iter_mut().zip(points) {
            *c = x + rest * dx - x0 - d;
        }
        self.ahead.length_next = t - self.from();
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
    pub(super) fn look_from_committed(&mut self, core: &mut Core, t: f64, alpha: f64) -> bool {
        let n = self.x1.len();
        // Slices of one length spare a check at every access. In small circuits it shows.
        let (now, before) = (&self.drive[..n], &self.drive0[..n]);
        let (current, q, known) = (&self.current_there[..n], &self.charge_there[..n], &self.known[..n]);
        for (u, r) in self.residual[..n].iter_mut().enumerate() {
            *r = now[u] - before[u] + current[u] + (alpha * q[u] + known[u]);
        }
        self.residual[0] = 0.0;
        if !self.back(core, Of::Ahead) {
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
    pub(super) fn evaluate(&mut self, core: &mut Core, t: f64, alpha: f64, full: bool, limiting: Limiting) -> bool {
        self.evaluated_time = t;
        let Core { eq, opt, pool, stats, .. } = core;
        let mode = Mode { time: t, charges: true, way: Way::On, derivatives: full, sums: false, limiting, hold: self.hold, gmin: opt.gmin };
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
            // The rate of the charge first: it is the same at both ends of a capacitor, to the last digit.
            // Added up in the order of writing, the currents would be rounded as if they were as large
            // as `alpha q`, at each end in its own way, and what the two make together would be noise.
            *r = i + (alpha * q + known);
        }
        self.residual[0] = 0.0;
        flags.limited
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
        // Size of the correction before.
        let mut last = f64::INFINITY;
        let mut descent = Descent::new();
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
                let update = self.largest_update(&core.eq, &core.opt);
                let stalled = !limited && descent.halts(update);
                let by = Basis { fresh: true, near: false, ahead: false, missed: 1.0, last, stalled };
                if !limited && self.accepts(core, alpha, update, by) {
                    return Ok(true);
                }
                last = if limited { f64::INFINITY } else { update };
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
                        let update = self.largest_update(&core.eq, &core.opt);
                        // A part of a step tells nothing good: if the next correction is small,
                        // the derivatives were wrong about the part that was left out.
                        let missed = if length == 1.0 { now / size } else { 1.0 };
                        let by = Basis { fresh: false, near: false, ahead: false, missed, last, stalled: false };
                        size = now;
                        if self.accepts(core, alpha, update, by) {
                            return Ok(true);
                        }
                        last = update;
                    }
                    break;
                }
                if last <= settled && (self.aimed || core.eq.straight(&step, BEND)) {
                    // As close as rounding lets it. Look once more with new derivatives.
                    have = false;
                    break;
                }
                if ok && length == 1.0 && core.eq.straight(&step, BEND) && self.only_rounding(core, alpha) {
                    // Rounding is all that is left over, and the next correction is no smaller. A look with
                    // new derivatives tells whether rounding makes that one, too.
                    have = false;
                    break;
                }
                length *= if ok && now.is_finite() { 0.5 } else { 0.1 };
            }
        }
        Ok(false)
    }

    /// Compare the signs of the pivots with those for short steps.
    pub(super) fn check_signs(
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
            if !self.factor_for(core, top, FactorFor::Signs)? || !now.comparable(self.solver.signs()) {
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
            if !self.factor_for(core, middle, FactorFor::Signs)? || !now.comparable(self.solver.signs()) {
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
        if modes != 0 || !self.factor_for(core, alpha, FactorFor::Signs)? || self.solver.signs() != &now {
            return Ok(Signed::Wrong);
        }
        Ok(Signed::Anew(Reference { short, also: Some(now) }))
    }

    /// Factor the matrix with the derivatives at hand. Returns false if it is
    /// singular.
    pub(super) fn factor(&mut self, core: &mut Core, alpha: f64) -> Result<bool, Error> {
        let new = self.slopes_id > self.newest_factored;
        self.factor_for(core, alpha, if new { FactorFor::Derivatives } else { FactorFor::Length })
    }
    /// The same, counted under its reason.
    pub(super) fn factor_for(&mut self, core: &mut Core, alpha: f64, reason: FactorFor) -> Result<bool, Error> {
        // A step that is as long as the last one but for the rounding of its end takes the
        // matrix of that one, whatever a discarded proposal has factored since.
        let alpha = match self.factored_there {
            Some((id, there)) if id == self.slopes_id && (alpha - there).abs() <= AS_LONG * alpha => there,
            _ => alpha,
        };
        if self.factored == Some((self.slopes_id, alpha)) {
            return Ok(true);
        }
        self.factored = None;
        let Core { eq, pool, stats, .. } = core;
        if self.counted != Some((self.slopes_id, alpha)) {
            stats.factorizations += 1;
            stats.factorizations_for[reason as usize] += 1;
        }
        self.counted = None;
        self.newest_factored = self.newest_factored.max(self.slopes_id);
        if !self.reduced.matrix(eq, &self.values, alpha, &mut self.solver.a, pool) {
            return Ok(false);
        }
        let done = self.recalled.take() == Some((self.slopes_id, alpha));
        match if done { Ok(()) } else { self.solver.factor(&self.reduced.pattern) } {
            Ok(()) => {
                self.factored = Some((self.slopes_id, alpha));
                self.counted = self.factored;
                Ok(true)
            }
            // A shorter step makes the matrix better conditioned.
            Err(LuError::Singular { .. } | LuError::NotFinite { .. }) => Ok(false),
            Err(e) => Err(explain(&eq.sys, |k| self.reduced.unknown[k as usize], e)),
        }
    }

    /// The correction that `residual` asks for, with the last factors. Returns false if there
    /// is no finite result.
    pub(super) fn back(&mut self, core: &mut Core, of: Of) -> bool {
        let residual = std::mem::take(&mut self.residual);
        let (out, reason) = match of {
            Of::Ahead => (&mut self.dx, SolveFor::Ahead),
            Of::Residual => (&mut self.dx, SolveFor::Correction),
            Of::Estimate => (&mut self.estimate, SolveFor::Estimate),
        };
        let mut out = std::mem::take(out);
        let good = self.solve(core, &residual, &mut out, reason);
        out.iter_mut().for_each(|d| *d = -*d);
        self.residual = residual;
        match of {
            Of::Ahead | Of::Residual => self.dx = out,
            Of::Estimate => self.estimate = out,
        }
        good
    }
    /// Solve for any right-hand side with the last factors. Returns false if there is no
    /// finite result.
    pub(super) fn solve(&mut self, core: &mut Core, right: &[f64], out: &mut [f64], reason: SolveFor) -> bool {
        core.stats.solves_for[reason as usize] += 1;
        solve_with(core, &mut self.reduced, &mut self.solver, &mut self.rhs, right, out)
    }
    /// The charges that a movement of the unknowns brings, with the derivatives at hand.
    pub(super) fn store(&mut self, core: &mut Core, z: &[f64], out: &mut [f64]) {
        core.eq.store(&mut self.values, z, out, &mut core.pool);
    }

    /// Charges and their rates at the final solution. The currents balance there
    /// within the tolerance only. Moving the charges by what the last correction
    /// asks for, though not the voltages, makes up for the rest, so no charge is
    /// lost however many steps are taken. That holds for the correction as a whole. A
    /// limit at each node, however well meant, gives the plates of a capacitor
    /// different charges, and the next short step has to drive the difference
    /// through whatever is in series. The currents of sources go with the charges.
    pub(super) fn finish(&mut self, core: &mut Core, alpha: f64) {
        self.move_charges(core, alpha);
        if core.eq.sys.batches.is_empty() {
            // The solution of linear equations is exact, and `x1` is there already.
            self.left.fill(0.0);
            self.values.charge.copy_from_slice(&self.q1);
        } else {
            core.eq.correct_currents(&self.free, &self.values, &mut self.x1, &mut self.dx, &mut self.left);
            core.eq.absorb(&mut self.x1, &mut self.dx, &mut self.left);
        }
        for ((rate, q), known) in self.rate1.iter_mut().zip(&self.q1).zip(&self.known) {
            *rate = alpha * q + known;
        }
        core.eq.links.level(&mut self.x1);
    }

    /// Remember what the devices do at the point that is committed.
    pub(super) fn keep_point(&mut self) {
        for (current, (left, rate)) in self.current_there.iter_mut().zip(self.left.iter().zip(&self.rate1)) {
            *current = left - rate;
        }
        self.charge_there.copy_from_slice(&self.values.charge);
    }
}

/// Solve with the matrix that is factored in `solver`. Returns false if there is no finite
/// result. `rhs` is work space. The caller counts what it is for.
pub(super) fn solve_with(core: &mut Core, reduced: &mut Reduced, solver: &mut Solver, rhs: &mut [f64], right: &[f64], out: &mut [f64]) -> bool {
    let Core { eq, pool, stats, .. } = core;
    stats.solves += 1;
    reduced.reduce(eq, right, rhs, pool);
    if solver.solve(rhs, stats).is_err() {
        return false;
    }
    reduced.expand(eq, rhs, out, pool);
    // The right-hand sides are what is left over at the nodes, or rates of charges, or differences of
    // these: over an island each of them adds up to nothing.
    eq.links.level(out);
    finite(out)
}

/// What a solution of the linear equations is for.
pub(super) enum Of {
    /// The guess from the committed point, which becomes the correction.
    Ahead,
    Residual,
    Estimate,
}

/// Outcome of a look at the signs of the pivots.
pub(super) enum Signed {
    AsBefore,
    /// Compare with these from now on.
    Anew(Reference),
    /// Some mode grows so fast that this step would turn it round.
    Wrong,
}

pub(super) enum Newton {
    Solved,
    /// Not solved: the step is so wrong that this does not matter.
    Hopeless { error: f64 },
    Failed,
    Unstable,
}

impl Newton {
    /// What an attempt that needed the solution comes to without it.
    pub(super) fn failed(self) -> Option<Attempt> {
        match self {
            Newton::Solved => None,
            Newton::Hopeless { error } => Some(Attempt::Inaccurate { error }),
            Newton::Failed => Some(Attempt::Diverged),
            Newton::Unstable => Some(Attempt::Unstable),
        }
    }
}
