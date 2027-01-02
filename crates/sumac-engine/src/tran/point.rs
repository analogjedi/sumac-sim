/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! When a point is accepted.
//!
//! There is one test, [`Stepper::accepts`], and every point of a transient has to pass it,
//! whatever way led there. An operating point has to pass a stricter one, see `op.rs`. The
//! devices were evaluated at the point itself. With `d` the correction that Newton's method
//! still asks for:
//!
//! 1. `d` is a tenth of the tolerance at most, at every unknown ([`SETTLED`]), or it has stopped
//!    shrinking and rounding has made it ([`Stepper::rounding_made`]);
//! 2. `d` is an eighth of the bend length of the devices at most, at every node ([`BEND`]);
//! 3. there is evidence that the derivatives behind `d` hold around the point
//!    ([`Basis`]);
//! 4. the currents balance, to a tolerance that comes from the same evaluation;
//! 5. the currents that sources take up are right to their own tolerance, or as right as
//!    rounding lets them be ([`Descent`]).
//!
//! Neither 1 nor 4 is enough by itself. Where a large current passes a node, a clamp there
//! may be wrong by any factor and the currents still balance, and derivatives from far up
//! an exponential make every correction small.
//!
//! What it is good for: let `w` be the smaller of the two limits on `d` at each unknown.
//! If the equations are continuous, the derivatives in the box `x +- 2 w` differ by so
//! little from those in the matrix that the matrix maps the difference to half of `w` at
//! most, then Newton's map takes the box into itself, and Brouwer's theorem puts a
//! solution there: within a fifth of the tolerance. With derivatives of this very point
//! they differ by a factor of `e^(4 BEND)` at the edge of the box, 30 % on average on the
//! way there, for a device of any steepness that declares its bend length truly. That the
//! matrix does not amplify those 30 % is proven for one device at a node. A loop with gain
//! may; that is not looked at.

use super::newton::Of;
use super::{greater, largest, Stepper};
use crate::equations::{Equations, Mode, NoisyUndeclared, Step, UndeclaredRemainder, Values, Way};
use crate::pool::Pool;
use crate::solver::finite;
use crate::{Core, SolveFor};
use sumac_circuit::Options;
use sumac_device::Limiting;

/// Largest correction still asked for at a point that is accepted, in units of the
/// tolerance, and as a part of the value itself. The point stays where the devices
/// were evaluated, so this is noise that the next predictions see. A comparator with
/// a gain of 10^4 bears 1e-4: with 2e-4 it ends in ever shorter steps
/// (tests/families, `relax`). Ten times as much would save 1 % of the work.
const SETTLED: f64 = 0.1;
const NOISE: f64 = 1e-4;
/// The same in bend lengths of the devices at a node: see
/// [`DeviceBatch::bend`](sumac_device::DeviceBatch::bend). Over twice the correction, at
/// both ends of a device, a derivative then changes by a factor of e^(1/2) at most, and by
/// 0.297 of itself on average along the way. Half and twice as much change no row of
/// tests/families and no work of the benchmark.
pub(crate) const BEND: f64 = 0.125;
/// While the end of a step is closed in on ([`Stepper::close_in`]), the derivatives at hand are
/// tried as far as this many bend lengths from where they were taken, before new ones are. That
/// accepts nothing: a point found so has to pass [`Stepper::accepts`] like any other. But the test
/// asks whether the point solves the equations of the drawing, not whether the drawing is right,
/// and that was made with the same derivatives. So the first step after a corner, and one whose
/// drawing has moved the state far, keep to [`BEND`]. The value is measured, not derived. Of 180
/// voltage doublers at a `reltol` of 1e-3 (`doublers_hold_their_currents_between_the_edges`), 18
/// have a current between the edges that is off by more than it may be with an eighth everywhere,
/// 26 with a half everywhere, 5 with these two exceptions, and 28 with these and a whole one. In
/// place of an eighth, 0.5 saves a ring of 31 stages 12 % of its work at 1e-3.
pub(crate) const REACH: f64 = 0.5;
/// A step that ends where a device is to change its state is solved until only rounding is
/// left of the correction: this part of what is asked elsewhere, or a correction that no
/// longer halves. What is left would be made up for in the next step, which crosses the
/// change in no time, and move the control back across its threshold: a tenth of a
/// tolerance is much more than a waveform moves in an instant. A comparator that switches a
/// coil then went back and forth a thousand times at one moment.
const EXACTLY: f64 = 1e-10;
/// Leftover currents in a step may be this many times `reltol` of the largest
/// current at the node, but at most 5 %. By then the voltages are right to `SETTLED`
/// tolerances, and what is left over goes into the charge and is not lost. On the
/// transient benchmark 1 takes 6 % more work for the same errors, 10 gains nothing.
const LEFTOVER: f64 = 7.0;
/// Derivatives count as good if they have just foretold a move to this part of it. What they
/// miss grows with the distance, so with 0.2 a solution lies within two and a half times
/// the next correction. 0.1 costs the benchmark 5 %, 0.4 nothing.
const PREDICTED: f64 = 0.2;
/// They are as good as new where nothing has moved further, in bend lengths: that adds a
/// factor of e^(2 SAME) to the 30 % above and makes it 41 %; at 0.072 it would be the half
/// that the proof allows. The benchmark takes the same work with 0.02 and 0.08.
pub(crate) const SAME: f64 = 0.04;
/// However much the derivatives are in doubt, the currents of sources are not asked to be
/// better than this part of their tolerance.
const STRICTEST: f64 = 0.01;
/// So many corrections in a row, found with derivatives of their own points, may fail to be
/// half of the one before. Within a tenth of the tolerance and an eighth of a bend length
/// each should be a fifth of it or less, so rounding makes them, and no other point is
/// better. 1 fF at a rate of 10^13 per second and the noise of its charge are 10^-15 A.
const STALLS: u32 = 2;
/// Maximum extra Newton iterations taken when an undrawn step's undeclared Taylor
/// remainder exceeds [`Stepper::undeclared_floor`] and keeps making monotonic headway.
const UNDECLARED_LOOKS: usize = 64;
/// Minimum distance from `x_entry`, in tolerances, for a refined solution to replace
/// `x_entry`. A refinement that settles closer than half of [`SETTLED`] proves `x_entry`
/// was already within Newton accuracy and not stuck on a false wall; restoring `x_entry`
/// avoids injecting sub-tolerance step-to-step jitter into [`History::predict`](crate::history::History::predict).
const ESCAPE_TOL: f64 = 0.5 * SETTLED;
const REARM_TOL: f64 = 2.0;
const MAX_PIN_VOLTS: f64 = 1e100;
/// Second-correction threshold at `x1 + 2 dx`, in units of `|dx|`, and minimum growth
/// over the correction at `x1 + dx`, used to expose a kink crossed near the end of `dx`.
/// Any smooth curve or exponential that passed [`PREDICTED`] at `x1 + dx` has
/// `d2(2 dx) / d2(dx) <= 4.55`, whereas a kink crossed in `[x1 + 0.8 dx, x1 + dx)` grows
/// by `(2 - theta) / (1 - theta) >= 6.0`.
const KINK_RATIO: f64 = 0.95;
const KINK_GROWTH: f64 = 5.5;
const KINK_FLOOR_MULT: f64 = 64.0;
/// Newton's tolerance refers to the value itself or to this part of the largest one
/// the unknown has reached, whichever is more; the error limit of a step refers to the
/// latter in full. With nothing in place of 0.1 the benchmark takes 12 % more work and
/// is no more accurate: a node that passes through 0 V would have to be right to a
/// microvolt there. All of it would save 2 % and leave no margin.
pub(super) const REACHED: f64 = 0.1;

/// What speaks for the derivatives that a correction was found with.
#[derive(Clone, Copy)]
pub(crate) struct Basis {
    /// They were taken at this very point.
    pub(crate) fresh: bool,
    /// Or so close to it that they are as good as new: see [`SAME`].
    pub(crate) near: bool,
    /// The point was found by a look from the committed one, see
    /// [`Stepper::look_from_committed`], and the correction is what was wrong about that.
    pub(crate) ahead: bool,
    /// The part of the last move that they did not foretell, 1 if there was none.
    pub(crate) missed: f64,
    /// Size of the correction before, infinite if there was none.
    pub(crate) last: f64,
    /// Rounding is all that is left of the corrections: see [`Descent`].
    pub(crate) stalled: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UndeclaredScan {
    Clear,
    Limited,
    Suspects,
}

struct StaleEntrySnapshot {
    dx: Vec<f64>,
    j: Vec<f64>,
    jc: Vec<f64>,
    slopes_id: u64,
    slopes_at: Vec<f64>,
    written: bool,
    kept_j: Vec<f64>,
    kept_jc: Vec<f64>,
    kept_id: u64,
    kept_at: Vec<f64>,
}

/// A point that may be a solution, and what was found there.
pub(crate) struct Candidate<'a> {
    pub(crate) x: &'a [f64],
    /// The correction that is left.
    pub(crate) dx: &'a [f64],
    pub(crate) drive: &'a [f64],
    pub(crate) values: &'a Values,
    pub(crate) residual: &'a [f64],
    pub(crate) step: Option<Step<'a>>,
}

impl Candidate<'_> {
    /// Whether the derivatives hold around the point. They have just foretold a move, or
    /// they were taken here, or next to here, and the devices say how fast they change. For
    /// a device that does not say, its derivatives themselves have to do. Or nothing is
    /// left to improve: the correction changes no number, or what is left over is rounding.
    pub(crate) fn supported(&self, eq: &Equations, opt: &Options, pool: &mut Pool, by: Basis) -> bool {
        by.missed <= PREDICTED
            || by.near
            || by.fresh && eq.hardly_moved(self.x, self.values, self.dx, BEND, opt, pool)
            || by.fresh && self.x.iter().zip(self.dx).all(|(x, dx)| x + dx == *x)
            || self.is_rounding(eq, by.fresh)
    }
    /// Whether what is left over is no more than rounding.
    pub(crate) fn is_rounding(&self, eq: &Equations, fresh: bool) -> bool {
        eq.within_rounding(self.x, self.drive, self.values, self.residual, self.step, fresh)
    }
}

/// How the corrections shrink that were found with derivatives of their own points.
pub(crate) struct Descent {
    last: f64,
    stalls: u32,
}

impl Descent {
    pub(crate) fn new() -> Descent {
        Descent { last: f64::INFINITY, stalls: 0 }
    }
    /// Take note of the size of the next one. Returns whether they have come to a halt.
    pub(crate) fn halts(&mut self, update: f64) -> bool {
        self.stalls = if update > 0.5 * self.last { self.stalls + 1 } else { 0 };
        self.last = update;
        self.stalls >= STALLS
    }
}

/// Largest correction still asked for where a solution is accepted.
pub(crate) fn settled(opt: &Options) -> f64 {
    SETTLED.min(NOISE / opt.reltol)
}

impl Stepper {
    /// Whether `x1` is a solution. The devices have just been evaluated there, not at
    /// limited voltages; `dx` is the correction that is left and `update` its size.
    pub(super) fn accepts(&mut self, core: &mut Core, alpha: f64, update: f64, by: Basis) -> bool {
        let passed = self.passes(core, alpha, update, by);
        core.stats.tested += 1;
        core.stats.passed += u64::from(passed);
        passed
    }
    fn passes(&mut self, core: &mut Core, alpha: f64, update: f64, by: Basis) -> bool {
        if !self.passes_local(core, alpha, update, by) {
            return false;
        }
        if self.draws || self.drawing.is_none() || core.eq.declared || self.x1.iter().any(|&x| x.abs() > MAX_PIN_VOLTS) {
            return true;
        }
        let trivial = {
            let cand = self.candidate(alpha);
            by.near
                || (by.fresh && cand.x.iter().zip(cand.dx).all(|(x, dx)| x + dx == *x))
                || cand.is_rounding(&core.eq, by.fresh)
        };
        if trivial {
            return true;
        }
        let pinned = self.undeclared_pinned_node(core, alpha, by.fresh);
        if (!by.fresh || by.missed <= PREDICTED) && pinned.is_none() {
            return true;
        }
        self.refine_undeclared(core, alpha, by.fresh, pinned)
    }

    fn passes_local(&mut self, core: &mut Core, alpha: f64, update: f64, by: Basis) -> bool {
        let settled = settled(&core.opt);
        (update <= settled || by.fresh && by.stalled && self.rounding_made(core, alpha))
            && (!self.aimed || update <= EXACTLY * settled || update > 0.5 * by.last)
            && core.eq.straight(&self.dx, BEND)
            && self.candidate(alpha).supported(&core.eq, &core.opt, &mut core.pool, by)
            && self.balances(core, alpha, by.fresh || by.stalled)
            && (by.stalled || core.eq.absorbs_nothing() || {
                // A source's current has no such margin as the voltages: derivatives that
                // are not quite right leave less room for the correction they ask for.
                let doubt = match by {
                    Basis { fresh: true, .. } => 0.0,
                    Basis { ahead: true, .. } => self.doubt(&core.eq, &core.opt, update),
                    _ => by.missed,
                };
                self.sources_settled(core, alpha, greater(1.0 - doubt, STRICTEST))
            })
    }

    /// Returns a counted voltage node whose current KCL residual, after accounting for
    /// pending `free` voltage-source branch currents, would move that node by more than
    /// [`ESCAPE_TOL`] tolerances if supported only by linear conductances and capacitances.
    /// When `!by_fresh`, also requires at least one undeclared nonlinear input with a
    /// nonzero stored slope to have moved since `self.slopes_at`.
    fn undeclared_pinned_node(&mut self, core: &Core, alpha: f64, by_fresh: bool) -> Option<usize> {
        if !by_fresh
            && !core.eq.undeclared_moved_since(
                &self.x1,
                &self.dx,
                &self.slopes_at,
                &self.values,
                alpha,
                &self.noisy_undeclared,
            )
        {
            return None;
        }
        core.eq.residual_after_free(&self.free, &self.values, &self.dx, &self.residual, &mut self.scratch);
        let step = Some(Step { alpha, known: &self.known, leftover: 0.0 });
        for u in 1..self.x1.len() {
            if !(self.counts[u] > 0.0)
                || !(self.volts[u] > 0.0)
                || self.x1[u].abs() > MAX_PIN_VOLTS
                || core.eq.holds(u)
                || self.noisy_undeclared[u].is_some_and(NoisyUndeclared::is_noisy)
            {
                continue;
            }
            let res = self.scratch[u].abs();
            if res == 0.0 {
                continue;
            }
            let size = greater(self.x1[u].abs(), REACHED * self.size[u]);
            let tol = core.opt.reltol * size + core.eq.least[u];
            let g_lin = core.eq.linear_diagonal_stiffness(u, alpha, core.opt.gmin);
            if res > 0.5 * tol * g_lin
                && res > 4.0 * g_lin * self.dx[u].abs()
                && res > core.eq.rounding(u, &self.x1, &self.drive, &self.values, step, by_fresh)
            {
                return Some(u);
            }
        }
        None
    }

    /// On undrawn steps with undeclared devices, checks a point accepted by
    /// [`Self::passes_local`] in unknown/voltage space via the undeclared Taylor remainder
    /// at `x1 + dx` (preserving `self.hold` so event bisection stays consistent, while
    /// taking a polishing step if `x1 + dx` flips `new_memory`). It never refuses a step:
    /// instead, it iterates `x1 := x1 + dx` with fresh values and derivatives while suspect
    /// unknowns make headway. A stuck clamp walks off its wall and lets go; sub-tolerance
    /// refinements and expression rounding restore `x_entry` and accumulate toward a hard
    /// per-stretch [`NoisyUndeclared`] budget.
    fn refine_undeclared(&mut self, core: &mut Core, alpha: f64, by_fresh: bool, pinned: Option<usize>) -> bool {
        let mut trial = self.beside.take().unwrap_or_else(|| Box::new(core.eq.values()));
        let mut suspects = Vec::new();
        let t = self.evaluated_time;
        let x_entry = self.x1.clone();
        let limit_entry = self.values.limit.clone();
        let new_memory_entry = self.values.new_memory.clone();
        let mut at_entry = true;

        let mut stale_entry: Option<StaleEntrySnapshot> = None;
        match self.collect_undeclared_suspects(core, alpha, true, pinned, &mut trial, &mut suspects) {
            UndeclaredScan::Limited => {
                self.beside = Some(trial);
                return true;
            }
            UndeclaredScan::Suspects => {}
            UndeclaredScan::Clear => {
                let squashed_stale = !by_fresh
                    && pinned.is_some_and(|u| {
                        let ulps = 64.0 * f64::EPSILON * self.x1[u].abs().max(core.opt.vntol);
                        self.dx[u].abs() <= ulps && (self.x1[u] - self.slopes_at[u]).abs() > ulps
                    });
                if !squashed_stale {
                    self.beside = Some(trial);
                    return true;
                }
                let Some(u_pin) = pinned else {
                    self.beside = Some(trial);
                    return true;
                };
                stale_entry = Some(self.snapshot_stale_entry());
                at_entry = false;
                let limited = self.evaluate(core, t, alpha, true, Limiting::On);
                if limited || !self.factor(core, alpha).unwrap_or(false) || !self.back(core, Of::Residual) {
                    self.beside = Some(trial);
                    return self.restore_entry_state(core, t, alpha, &x_entry, &limit_entry, stale_entry.as_ref());
                }
                let update = self.largest_update(&core.eq, &core.opt);
                let by_now = Basis { fresh: true, near: false, ahead: false, missed: 1.0, last: f64::INFINITY, stalled: false };
                let ok_local = self.passes_local(core, alpha, update, by_now);
                if ok_local
                    && !matches!(
                        self.collect_undeclared_suspects(core, alpha, true, pinned, &mut trial, &mut suspects),
                        UndeclaredScan::Suspects
                    )
                {
                    self.beside = Some(trial);
                    return true;
                }
                if suspects.is_empty() {
                    suspects.push((u_pin, self.dx[u_pin], 0, 0));
                }
            }
        }
        if !by_fresh && stale_entry.is_none() {
            stale_entry = Some(self.snapshot_stale_entry());
        }

        let mut best_escaped: Option<(Vec<f64>, Vec<f64>)> = None;
        let mut best_is_current = false;
        let mut aborted = false;
        let mut settle_steps = 0u8;
        let mut prev_update = self.largest_update(&core.eq, &core.opt);
        let mut descent = Descent::new();
        descent.halts(prev_update);
        let mut next_suspects = Vec::with_capacity(suspects.len());
        let mut now_suspects = Vec::new();

        for _ in 0..UNDECLARED_LOOKS {
            for (x, &dx) in self.x1.iter_mut().zip(&self.dx) {
                *x += dx;
            }
            at_entry = false;
            best_is_current = false;
            let scale_cap = 1e6 * self.largest_node.max(1.0);
            if !finite(&self.x1)
                || self.x1.iter().zip(&x_entry).any(|(&x, &xe)| x.abs() > 1e6 * xe.abs().max(1.0) && x.abs() > scale_cap)
            {
                aborted = true;
                break;
            }
            let limited = self.evaluate(core, t, alpha, true, Limiting::On);
            if limited || !self.factor(core, alpha).unwrap_or(false) || !self.back(core, Of::Residual) {
                aborted = true;
                break;
            }
            let update = self.largest_update(&core.eq, &core.opt);
            let stalled = descent.halts(update);
            let by_now = Basis { fresh: true, near: false, ahead: false, missed: 1.0, last: prev_update, stalled };
            let ok_local = self.passes_local(core, alpha, update, by_now);
            let moved_dist = self.moved_from_entry(core, &x_entry);
            let mem_changed = self.values.new_memory != new_memory_entry;
            let escaped_entry = moved_dist > ESCAPE_TOL || mem_changed;

            now_suspects.clear();
            if ok_local {
                if mem_changed || moved_dist > 1.0 || (pinned.is_some() && escaped_entry) {
                    best_escaped = Some((self.x1.clone(), self.values.limit.clone()));
                    best_is_current = true;
                }
                let active_pin = if escaped_entry { None } else { pinned };
                for &(u, prev_dx, _, _) in &suspects {
                    let floor = self.undeclared_floor_with_pin(core, alpha, u, active_pin);
                    if self.dx[u].abs() > floor {
                        let anchor = if escaped_entry { self.x1[u] } else { x_entry[u] };
                        self.note_undeclared_step(core, u, anchor, prev_dx, self.dx[u]);
                    }
                }
                let has_suspects = matches!(
                    self.collect_undeclared_suspects(
                        core,
                        alpha,
                        false,
                        active_pin,
                        &mut trial,
                        &mut now_suspects,
                    ),
                    UndeclaredScan::Suspects
                );
                if !has_suspects {
                    if update <= PREDICTED * prev_update || self.only_rounding(core, alpha) {
                        if escaped_entry {
                            self.beside = Some(trial);
                            return true;
                        }
                        break;
                    }
                    if suspects.is_empty() {
                        if settle_steps < 4 {
                            settle_steps += 1;
                            prev_update = update;
                            continue;
                        }
                        if escaped_entry {
                            self.beside = Some(trial);
                            return true;
                        }
                        break;
                    }
                }
            }

            let active_pin = if escaped_entry { None } else { pinned };
            next_suspects.clear();
            for &(u, prev_dx, streak, halvings) in &suspects {
                let now_dx = self.dx[u];
                let floor = self.undeclared_floor_with_pin(core, alpha, u, active_pin);
                let same_sign = now_dx * prev_dx > 0.0;
                let nontrivial = now_dx.abs() > floor;
                let comparable_flip = !same_sign
                    && 0.5 * prev_dx.abs() < now_dx.abs()
                    && now_dx.abs() <= 2.0 * prev_dx.abs();
                if ok_local {
                    if now_suspects.is_empty() {
                        let noisy = self.noisy_undeclared[u].is_some_and(NoisyUndeclared::is_noisy);
                        if nontrivial && !noisy && halvings < 2 {
                            next_suspects.push((u, now_dx, streak, halvings + 1));
                        } else if escaped_entry {
                            self.beside = Some(trial);
                            return true;
                        }
                        continue;
                    }
                    let in_now = now_suspects.iter().any(|&(nu, _, _, _)| nu == u);
                    let noisy = self.noisy_undeclared[u].is_some_and(NoisyUndeclared::is_noisy);
                    if same_sign && nontrivial && now_dx.abs() > 0.5 * prev_dx.abs() {
                        let next_streak = if now_dx.abs() >= 0.8 * prev_dx.abs() { streak + 1 } else { streak };
                        next_suspects.push((u, now_dx, next_streak, halvings));
                    } else if same_sign && nontrivial && in_now && halvings < 2 {
                        next_suspects.push((u, now_dx, streak, halvings + 1));
                    } else if !same_sign && nontrivial && in_now && !noisy {
                        if comparable_flip {
                            next_suspects.push((u, now_dx, 0, halvings));
                        } else if now_dx.abs() <= 0.5 * prev_dx.abs() && halvings < 2 {
                            next_suspects.push((u, now_dx, 0, halvings + 1));
                        }
                    }
                } else {
                    let next_streak = if same_sign && now_dx.abs() >= 0.8 * prev_dx.abs() {
                        streak + 1
                    } else if same_sign {
                        streak
                    } else {
                        0
                    };
                    let noisy = if nontrivial && !escaped_entry {
                        self.note_undeclared_step(core, u, x_entry[u], prev_dx, now_dx)
                    } else {
                        false
                    };
                    if same_sign && nontrivial {
                        next_suspects.push((u, now_dx, next_streak, halvings));
                    } else if !same_sign && nontrivial && !noisy && (comparable_flip || update < prev_update) {
                        next_suspects.push((u, now_dx, 0, halvings));
                    }
                }
            }
            prev_update = update;
            if next_suspects.is_empty() {
                if !ok_local && escaped_entry && settle_steps < 6 {
                    settle_steps += 1;
                    suspects.clear();
                    continue;
                }
                break;
            }
            std::mem::swap(&mut suspects, &mut next_suspects);
        }

        self.beside = Some(trial);
        if let Some((xb, lb)) = best_escaped.filter(|_| !aborted) {
            if best_is_current || self.restore_undeclared_state(core, t, alpha, &xb, &lb) {
                return true;
            }
        }
        if !at_entry {
            self.restore_entry_state(core, t, alpha, &x_entry, &limit_entry, stale_entry.as_ref())
        } else {
            true
        }
    }

    fn moved_from_entry(&self, core: &Core, x_entry: &[f64]) -> f64 {
        let n = self.x1.len();
        let (x1, size, counts, least) = (&self.x1[..n], &self.size[..n], &self.counts[..n], &core.eq.least[..n]);
        largest(n, |u| {
            let s = greater(greater(x1[u].abs(), x_entry[u].abs()), REACHED * size[u]);
            (x1[u] - x_entry[u]).abs() * counts[u] / (core.opt.reltol * s + least[u])
        })
    }

    fn note_undeclared_step(
        &mut self,
        core: &Core,
        u: usize,
        x_at: f64,
        prev_dx: f64,
        now_dx: f64,
    ) -> bool {
        let tol = core.opt.reltol * greater(self.size[u], x_at.abs()) + core.eq.least[u];
        let rearm = REARM_TOL * tol;
        let same_sign = now_dx * prev_dx > 0.0;
        let comparable = !same_sign
            && 0.5 * prev_dx.abs() < now_dx.abs()
            && now_dx.abs() <= 2.0 * prev_dx.abs();
        let now_time = self.time;
        let next = match self.noisy_undeclared[u] {
            Some(prev) if (x_at - prev.at).abs() <= rearm => {
                let flips = if comparable {
                    prev.flips.saturating_add(1)
                } else if same_sign {
                    0
                } else {
                    prev.flips
                };
                NoisyUndeclared {
                    at: prev.at,
                    last_rearm_time: prev.last_rearm_time.min(now_time),
                    flips,
                }
            }
            _ => NoisyUndeclared {
                at: x_at,
                last_rearm_time: now_time,
                flips: u8::from(comparable),
            },
        };
        self.noisy_undeclared[u] = Some(next);
        next.is_noisy()
    }

    fn snapshot_stale_entry(&self) -> StaleEntrySnapshot {
        StaleEntrySnapshot {
            dx: self.dx.clone(),
            j: self.values.slopes.j.clone(),
            jc: self.values.slopes.jc.clone(),
            slopes_id: self.slopes_id,
            slopes_at: self.slopes_at.clone(),
            written: self.written,
            kept_j: self.slopes_kept.j.clone(),
            kept_jc: self.slopes_kept.jc.clone(),
            kept_id: self.kept_id,
            kept_at: self.kept_at.clone(),
        }
    }

    fn restore_entry_state(
        &mut self,
        core: &mut Core,
        t: f64,
        alpha: f64,
        x: &[f64],
        limit: &[f64],
        stale: Option<&StaleEntrySnapshot>,
    ) -> bool {
        if let Some(snap) = stale {
            self.x1.copy_from_slice(x);
            self.values.limit.copy_from_slice(limit);
            self.values.slopes.j.copy_from_slice(&snap.j);
            self.values.slopes.jc.copy_from_slice(&snap.jc);
            self.slopes_id = snap.slopes_id;
            self.slopes_at.copy_from_slice(&snap.slopes_at);
            self.written = snap.written;
            self.slopes_kept.j.copy_from_slice(&snap.kept_j);
            self.slopes_kept.jc.copy_from_slice(&snap.kept_jc);
            self.kept_id = snap.kept_id;
            self.kept_at.copy_from_slice(&snap.kept_at);
            let _ = self.evaluate(core, t, alpha, false, Limiting::On);
            if !self.factor(core, alpha).unwrap_or(false) {
                return false;
            }
            self.dx.copy_from_slice(&snap.dx);
            return true;
        }
        self.restore_undeclared_state(core, t, alpha, x, limit)
    }

    fn restore_undeclared_state(
        &mut self,
        core: &mut Core,
        t: f64,
        alpha: f64,
        x: &[f64],
        limit: &[f64],
    ) -> bool {
        self.x1.copy_from_slice(x);
        self.values.limit.copy_from_slice(limit);
        let limited = self.evaluate(core, t, alpha, true, Limiting::On);
        !limited && self.factor(core, alpha).unwrap_or(false) && self.back(core, Of::Residual)
    }

    fn undeclared_floor(&self, core: &Core, alpha: f64, u: usize) -> f64 {
        let ulps = 64.0 * f64::EPSILON * self.x1[u].abs();
        let size = greater(self.x1[u].abs(), REACHED * self.size[u]);
        let base = if self.volts[u] > 0.0 {
            1e-2 * core.opt.vntol + 1e-10 * size
        } else {
            let passive_part = SETTLED * settled(&core.opt);
            let tol = core.opt.reltol * size + core.eq.least[u];
            let step = Step { alpha, known: &self.known, leftover: 0.0 };
            passive_part * tol
                + core.eq.rounding_of_flow(u, &self.x1, &self.drive, &self.values, step)
        };
        greater(base, ulps)
    }

    fn undeclared_floor_with_pin(&self, core: &Core, alpha: f64, u: usize, pinned: Option<usize>) -> f64 {
        let ulps = 64.0 * f64::EPSILON * self.x1[u].abs().max(core.opt.vntol);
        if pinned == Some(u) {
            return ulps;
        }
        self.undeclared_floor(core, alpha, u)
    }

    /// Evaluates the undeclared Taylor remainder at `x1 + dx` and fills `out` with
    /// `(unknown, dx[unknown], 0, 0)` for every non-noisy counted unknown whose solved
    /// second correction exceeds both [`Self::undeclared_floor`] and `PREDICTED * |dx|`
    /// (or [`KINK_RATIO`] times `|dx|` at `x1 + 2 dx` when `check_kink` is set on entry).
    fn collect_undeclared_suspects(
        &mut self,
        core: &mut Core,
        alpha: f64,
        check_kink: bool,
        pinned: Option<usize>,
        trial: &mut Values,
        out: &mut Vec<(usize, f64, u32, u8)>,
    ) -> UndeclaredScan {
        out.clear();
        let mode = Mode {
            time: self.evaluated_time,
            charges: alpha > 0.0,
            way: Way::On,
            derivatives: false,
            sums: false,
            limiting: Limiting::On,
            hold: self.hold,
            gmin: core.opt.gmin,
        };
        let rem_state = core.eq.undeclared_remainder(
            &self.x1,
            &self.values,
            &self.dx,
            1.0,
            alpha,
            mode,
            &self.noisy_undeclared,
            trial,
            &mut self.scratch,
            &core.opt,
            &mut core.pool,
        );
        match rem_state {
            UndeclaredRemainder::Unmoved => UndeclaredScan::Clear,
            UndeclaredRemainder::Ready { any_nonzero: false, memory_changed: false } => {
                core.stats.checks += 1;
                UndeclaredScan::Clear
            }
            UndeclaredRemainder::Ready { any_nonzero: false, memory_changed: true } => {
                core.stats.checks += 1;
                core.eq.collect_memory_changed_inputs(
                    &self.x1,
                    &self.dx,
                    &self.counts,
                    &self.values,
                    trial,
                    &self.noisy_undeclared,
                    out,
                );
                if out.is_empty() { UndeclaredScan::Clear } else { UndeclaredScan::Suspects }
            }
            UndeclaredRemainder::Limited => {
                core.stats.checks += 1;
                UndeclaredScan::Limited
            }
            UndeclaredRemainder::Ready { any_nonzero: true, memory_changed } => {
                core.stats.checks += 1;
                if self.factored != Some((self.slopes_id, alpha)) && !self.factor(core, alpha).unwrap_or(false) {
                    return UndeclaredScan::Clear;
                }
                let rem = std::mem::take(&mut self.scratch);
                let solved = self.solve(core, &rem, &mut trial.charge, SolveFor::Correction);
                self.scratch = rem;
                if !solved {
                    return UndeclaredScan::Clear;
                }
                let mut kink_candidates: Vec<(usize, f64)> = Vec::new();
                for u in 1..self.x1.len() {
                    if !(self.counts[u] > 0.0) || self.noisy_undeclared[u].is_some_and(NoisyUndeclared::is_noisy) {
                        continue;
                    }
                    let d2 = trial.charge[u].abs();
                    let floor = self.undeclared_floor_with_pin(core, alpha, u, pinned);
                    if self.dx[u].abs() <= floor || d2 <= floor {
                        continue;
                    }
                    if d2 > PREDICTED * self.dx[u].abs() {
                        out.push((u, self.dx[u], 0, 0));
                    } else if check_kink && self.dx[u].abs() > KINK_FLOOR_MULT * floor {
                        kink_candidates.push((u, d2));
                    }
                }
                if out.is_empty() && !kink_candidates.is_empty() {
                    let kink_state = core.eq.undeclared_remainder(
                        &self.x1,
                        &self.values,
                        &self.dx,
                        2.0,
                        alpha,
                        mode,
                        &self.noisy_undeclared,
                        trial,
                        &mut self.scratch,
                        &core.opt,
                        &mut core.pool,
                    );
                    if let UndeclaredRemainder::Ready { any_nonzero: true, .. } = kink_state {
                        core.stats.checks += 1;
                        let rem = std::mem::take(&mut self.scratch);
                        let solved = self.solve(core, &rem, &mut trial.charge, SolveFor::Correction);
                        self.scratch = rem;
                        if solved {
                            for (u, d2_at_1) in kink_candidates {
                                let d2 = trial.charge[u].abs();
                                let floor = self.undeclared_floor_with_pin(core, alpha, u, pinned);
                                if d2 > KINK_FLOOR_MULT * floor
                                    && d2 > KINK_RATIO * self.dx[u].abs()
                                    && d2 > KINK_GROWTH * d2_at_1
                                {
                                    out.push((u, self.dx[u], 0, 0));
                                }
                            }
                        }
                    }
                }
                if out.is_empty() && memory_changed {
                    core.eq.collect_memory_changed_inputs(
                        &self.x1,
                        &self.dx,
                        &self.counts,
                        &self.values,
                        trial,
                        &self.noisy_undeclared,
                        out,
                    );
                }
                if out.is_empty() { UndeclaredScan::Clear } else { UndeclaredScan::Suspects }
            }
        }
    }

    /// Whether rounding has made what is too large in the correction `dx`. What is left over at every
    /// node is no more than its rounding, and only currents of branches are off, none by more than the
    /// rounding of the sum at a node where it flows: 2 milliohm at 30 V make 1.8e-12 A of one last digit,
    /// where a tenth of `abstol` is asked for. A voltage has no such excuse: behind a gigohm, that rounding
    /// is volts.
    fn rounding_made(&self, core: &Core, alpha: f64) -> bool {
        let (eq, step) = (&core.eq, Step { alpha, known: &self.known, leftover: 0.0 });
        self.only_rounding(core, alpha) && {
            let made = |u: usize| self.dx[u].abs() <= eq.rounding_of_flow(u, &self.x1, &self.drive, &self.values, step);
            self.largest_of(eq, &core.opt, |u| if made(u) { 0.0 } else { self.dx[u] }) <= settled(&core.opt)
        }
    }

    /// See [`Candidate::is_rounding`]. Derivatives from another point do only to find out whether to look
    /// again.
    pub(super) fn only_rounding(&self, core: &Core, alpha: f64) -> bool {
        self.candidate(alpha).is_rounding(&core.eq, true)
    }

    fn candidate(&self, alpha: f64) -> Candidate<'_> {
        Candidate {
            x: &self.x1,
            dx: &self.dx,
            drive: &self.drive,
            values: &self.values,
            residual: &self.residual,
            step: Some(Step { alpha, known: &self.known, leftover: 0.0 }),
        }
    }

    /// Whether the currents balance at `x1`. `fresh`: the derivatives were taken there too.
    fn balances(&self, core: &Core, alpha: f64, fresh: bool) -> bool {
        let reltol = core.opt.reltol;
        let step = Step { alpha, known: &self.known, leftover: (LEFTOVER * reltol).min(0.05).max(reltol) };
        core.eq.balances(&self.x1, &self.drive, &self.values, &self.residual, Some(step), fresh, reltol, |_| false)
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
    pub(super) fn move_charges(&mut self, core: &mut Core, alpha: f64) {
        if std::mem::replace(&mut self.moved, true) {
            return;
        }
        core.eq.charges_after(&mut self.values, &self.dx, &mut self.q1, &mut core.pool);
        let terms = self.residual.iter().zip(&self.q1).zip(&self.values.charge);
        for (left, ((r, q), at)) in self.left.iter_mut().zip(terms) {
            *left = r + alpha * (q - at);
        }
    }

    /// Largest correction, in units of the tolerance.
    pub(super) fn largest_update(&self, eq: &Equations, opt: &Options) -> f64 {
        let dx = &self.dx[..self.x1.len()];
        self.largest_of(eq, opt, |u| dx[u])
    }

    /// The same for what the devices add to the way along the straight lines.
    pub(super) fn largest_bend(&self, eq: &Equations, opt: &Options) -> f64 {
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
    pub(super) fn largest_of(&self, eq: &Equations, opt: &Options, d: impl Fn(usize) -> f64) -> f64 {
        let n = self.x1.len();
        let (x1, size, counts, least) = (&self.x1[..n], &self.size[..n], &self.counts[..n], &eq.least[..n]);
        largest(n, |u| {
            let size = greater(x1[u].abs(), REACHED * size[u]);
            d(u).abs() * counts[u] / (opt.reltol * size + least[u])
        })
    }

    /// A movement of unknown `u` in the same units.
    pub(super) fn in_tolerances(&self, eq: &Equations, opt: &Options, u: usize, d: f64) -> f64 {
        let size = greater(self.x1[u].abs(), REACHED * self.size[u]);
        d.abs() * self.counts[u] / (opt.reltol * greater(size, self.floor) + eq.least[u])
    }
}
