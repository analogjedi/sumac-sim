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

use super::{greater, largest, Stepper};
use crate::equations::{Equations, Step, Values};
use crate::pool::Pool;
use crate::Core;
use sumac_circuit::Options;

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
        let settled = settled(&core.opt);
        (update <= settled || by.fresh && by.stalled && self.rounding_made(core, alpha))
            && (!self.aimed || update <= EXACTLY * settled || update > 0.5 * by.last)
            && core.eq.straight(&self.dx, BEND)
            && self.supported(core, alpha, by)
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

    /// See [`Candidate::supported`].
    fn supported(&self, core: &mut Core, alpha: f64, by: Basis) -> bool {
        self.candidate(alpha).supported(&core.eq, &core.opt, &mut core.pool, by)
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
