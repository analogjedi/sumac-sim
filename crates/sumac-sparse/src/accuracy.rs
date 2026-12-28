/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use crate::lu::Care;
use crate::pivoting::Order;
use crate::verify::{Equations, Transposed};
use crate::{Lu, Scalar};

/// Most corrections to one solution. Each one that is worth its time at least
/// halves the error, and most of them divide it by many powers of ten.
const MOST_STEPS: usize = 10;

/// Whether a solution is as accurate as promised.
///
/// This is not marked as something that must be used, because a poor solution
/// contains something that is not a number and so cannot pass for a good one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Accuracy {
    /// The backward error of every equation is within [`Lu::LIMIT`], and every unknown
    /// is finite.
    Good,
    /// Nothing brought the error within the limit. `row` is the original number of
    /// the equation that is satisfied worst and `error` its backward error, which is
    /// not a number if the solution, or the size of an equation, is not finite.
    Poor { row: u32, error: f64 },
}

impl<T: Scalar> Lu<T> {
    /// Largest backward error of a good solution: 256 times the unit of rounding,
    /// 2^-53.
    pub const LIMIT: f64 = crate::verify::LIMIT;

    /// Solve `A x = b` in place, for the matrix factored last.
    ///
    /// The solution is put back into the equations. If one of them misses by more
    /// than [`Lu::LIMIT`] times the sum of the magnitudes of its terms, the solution
    /// is refined, and what rounding has left of unknowns that are zero is set to zero;
    /// if that is not enough, the matrix is factored from scratch, first
    /// as [`Lu::factor`] would and then, with two other ways to scale it, choosing the
    /// largest pivots whatever they cost. The new factors stay. [`Lu::corrections`]
    /// counts all this.
    ///
    /// If the result is still not good, the answer says which equation is to blame, and
    /// `b` gets something that is not a number in its place, unless it contains such a
    /// thing already. A right-hand side that is not a number is refused without
    /// factoring anything, and so is a solution with an unknown beyond the largest
    /// number.
    pub fn solve(&mut self, b: &mut [T]) -> Accuracy {
        self.solve_well(b, false)
    }

    /// Solve `transpose(A) x = b` in place (no complex conjugate), with the same
    /// promise as [`Lu::solve`]. Noise and sensitivity analyses need this.
    pub fn solve_transpose(&mut self, b: &mut [T]) -> Accuracy {
        self.solve_well(b, true)
    }

    /// Just run `b` through the factors, without looking at the result. This is for
    /// callers that check it themselves.
    pub fn solve_unchecked(&mut self, b: &mut [T]) {
        self.bare_solve(b, false);
    }
    /// [`Lu::solve_unchecked`] for `transpose(A) x = b`.
    pub fn solve_transpose_unchecked(&mut self, b: &mut [T]) {
        self.bare_solve(b, true);
    }

    fn bare_solve(&mut self, b: &mut [T], transpose: bool) {
        self.assert_ready(b);
        self.take_in(b, transpose);
        self.substitute(transpose);
        self.give_out(b, transpose);
    }

    fn solve_well(&mut self, b: &mut [T], transpose: bool) -> Accuracy {
        self.assert_ready(b);
        let mut refined = false;
        let accuracy = loop {
            self.take_in(b, transpose);
            self.substitute(transpose);
            if self.is_good(transpose) {
                break Accuracy::Good;
            }
            refined = true;
            let (place, error) = self.improve(transpose);
            if error <= Self::LIMIT || self.settle(transpose) {
                break Accuracy::Good;
            }
            // No pivots make a solution of a right-hand side that is not a number.
            let hopeless = !b.iter().all(|b| b.magnitude() < f64::INFINITY);
            if !hopeless && self.correct_once_more(transpose) {
                break Accuracy::Good;
            }
            let Order { row, col, .. } = self.plan.order();
            let row = if transpose { col[place] } else { row[place] };
            let mut care = if hopeless { None } else { Care::next(self.care) };
            while let Some(more) = care {
                if self.renew(more).is_ok() {
                    break;
                }
                care = Care::next(care);
            }
            if care.is_none() {
                break Accuracy::Poor { row, error };
            }
        };
        self.work.solves += 1;
        self.work.refined += refined as u64;
        let finite = self.give_out(b, transpose);
        let accuracy = if accuracy == Accuracy::Good && !finite {
            // The scaled solution is good, and no other pivots bring an unknown back into
            // the range of numbers.
            let Order { row, col, .. } = self.plan.order();
            let (at, equation) = if transpose { (row, col) } else { (col, row) };
            let is_finite = |&i: &u32| b[i as usize].magnitude() < f64::INFINITY;
            let place = at.iter().position(|i| !is_finite(i)).expect("some unknown is not finite");
            Accuracy::Poor { row: equation[place], error: f64::NAN }
        } else {
            accuracy
        };
        if let Accuracy::Poor { row, .. } = accuracy {
            self.work.refused += 1;
            // Callers look at the parts of a complex number, which can both be finite
            // while their sum is not. Half of it has a finite magnitude exactly if they are.
            if b.iter().all(|x| x.times(0.5).magnitude().is_finite()) {
                b[row as usize] = T::from_real(f64::NAN);
            }
        }
        accuracy
    }

    /// Scale a right-hand side and put it in the order of elimination, where the solution starts from it.
    fn take_in(&mut self, b: &[T], transpose: bool) {
        let Order { row, col, .. } = self.plan.order();
        let (at, scale) = if transpose { (col, &self.scaling.col) } else { (row, &self.scaling.row) };
        let n = b.len();
        assert!(at.len() == n && scale.len() == n && self.rhs.len() == n && self.x.len() == n);
        for ((y, x), &i) in self.rhs.iter_mut().zip(&mut self.x).zip(at) {
            // SAFETY: `Plan::check` has made sure that all rows and columns are below `n`.
            *y = unsafe { b.get_unchecked(i as usize).times(*scale.get_unchecked(i as usize)) };
            *x = *y;
        }
    }

    /// The reverse for a solution. Returns whether every unknown is finite.
    fn give_out(&self, b: &mut [T], transpose: bool) -> bool {
        let Order { row, col, .. } = self.plan.order();
        let (at, scale) = if transpose { (row, &self.scaling.row) } else { (col, &self.scaling.col) };
        let n = b.len();
        assert!(at.len() == n && scale.len() == n && self.x.len() == n);
        let mut finite = true;
        for (&x, &i) in self.x.iter().zip(at) {
            // SAFETY: as in `take_in`.
            unsafe {
                let unknown = x.times(*scale.get_unchecked(i as usize));
                finite &= unknown.magnitude() < f64::INFINITY;
                *b.get_unchecked_mut(i as usize) = unknown;
            }
        }
        finite
    }

    /// Whether every unknown is still finite when its scaling is taken back.
    fn is_in_range(&self, transpose: bool) -> bool {
        let Order { row, col, .. } = self.plan.order();
        let (at, scale) = if transpose { (row, &self.scaling.row) } else { (col, &self.scaling.col) };
        self.x.iter().zip(at).all(|(x, &i)| x.times(scale[i as usize]).magnitude() < f64::INFINITY)
    }

    /// What the scaled equations cannot show about the given ones, as a multiple of the
    /// smallest number: entries that the scaling has made too small to keep their digits
    /// are off by about that number, and an unknown multiplies what they are off by.
    fn allowance(&self) -> f64 {
        if !self.scaling.rounds() {
            return 0.0;
        }
        let largest = self.x.iter().fold(0.0, |top, x| f64::max(top, x.magnitude()));
        self.scaling.lost() as f64 * T::ALLOW * largest
    }

    /// Whether what is missing from each equation is little enough.
    fn is_good(&self, transpose: bool) -> bool {
        let extra = self.allowance();
        if transpose {
            let rows = Transposed { pattern: self.sym.pattern(), order: self.plan.order() };
            rows.hold(&self.matrix, &self.x, &self.rhs, extra)
        } else {
            self.rows.check(&self.matrix, &self.x, &self.rhs, extra)
        }
    }

    /// The equation satisfied worst, by place, and its backward error.
    fn worst(&self, transpose: bool) -> (usize, f64) {
        let extra = self.allowance();
        if transpose {
            let rows = Transposed { pattern: self.sym.pattern(), order: self.plan.order() };
            rows.worst(&self.matrix, &self.x, &self.rhs, extra)
        } else {
            self.rows.worst(&self.matrix, &self.x, &self.rhs, extra)
        }
    }

    /// Solve for what is missing and add the result, until the solution is good or
    /// that stops helping. Returns the same as [`Lu::worst`], with place 0 if it is good.
    fn improve(&mut self, transpose: bool) -> (usize, f64) {
        // Nearly always the first correction makes it good, and nobody asks how bad it was.
        let mut worst = None;
        for _ in 0..MOST_STEPS {
            // `x` becomes the correction, and `best` keeps the solution so far.
            std::mem::swap(&mut self.x, &mut self.best);
            if transpose {
                let rows = Transposed { pattern: self.sym.pattern(), order: self.plan.order() };
                rows.exact_residual(&self.matrix, &self.best, &self.rhs, &mut self.x);
            } else {
                self.rows.exact_residual(&self.matrix, &self.best, &self.rhs, &mut self.x);
            }
            self.substitute(transpose);
            self.x.iter_mut().zip(&self.best).for_each(|(d, &x)| *d = x + *d);
            // Whatever was wrong before, this is a proof.
            if self.is_good(transpose) {
                return (0, 0.0);
            }
            let next = self.worst(transpose);
            let before = worst.unwrap_or_else(|| {
                std::mem::swap(&mut self.x, &mut self.best);
                let before = self.worst(transpose);
                std::mem::swap(&mut self.x, &mut self.best);
                before
            });
            // False if either is not a number.
            if !(next.1 < before.1) {
                std::mem::swap(&mut self.x, &mut self.best);
                worst = Some(before);
                break;
            }
            worst = Some(next);
            if next.1 > 0.5 * before.1 {
                break;
            }
        }
        worst.expect("at least one correction was tried")
    }

    /// One more correction when [`Lu::improve`] and [`Lu::settle`] have not made the
    /// solution good, before any pivots are given up. Returns whether the solution is
    /// good now; if not, it stays as it was.
    ///
    /// A correction can be right and still make the equation satisfied worst look
    /// worse. It makes what is left of unknowns that are zero in the exact solution
    /// smaller, and an equation that holds nothing else is then missed by as large a
    /// part of its smaller terms as before, or a larger one. `improve` undoes such a
    /// correction, and `settle` then finds leftovers that are too large to be taken for
    /// zero. Here the correction is made again and kept if its result passes the check,
    /// as it is or with the smaller leftovers set to zero. That costs far less than
    /// the factorisation from scratch that would follow, and other pivots need not
    /// make those leftovers any smaller.
    fn correct_once_more(&mut self, transpose: bool) -> bool {
        self.kept.copy_from_slice(&self.x);
        std::mem::swap(&mut self.x, &mut self.best);
        if transpose {
            let rows = Transposed { pattern: self.sym.pattern(), order: self.plan.order() };
            rows.exact_residual(&self.matrix, &self.best, &self.rhs, &mut self.x);
        } else {
            self.rows.exact_residual(&self.matrix, &self.best, &self.rhs, &mut self.x);
        }
        self.substitute(transpose);
        self.x.iter_mut().zip(&self.best).for_each(|(d, &x)| *d = x + *d);
        // Both are false for a solution with something that is not a number. Where taking
        // back the scaling makes it infinite, other pivots may still do better.
        if (self.is_good(transpose) || self.settle(transpose)) && self.is_in_range(transpose) {
            return true;
        }
        self.x.copy_from_slice(&self.kept);
        false
    }

    /// Set to zero what is left of unknowns that are zero in the exact solution.
    /// Returns whether that makes the solution good; if not, it stays as it was.
    ///
    /// Computed, such unknowns are rounding errors. An equation that holds no others
    /// is then missed by about as much as its terms, however small they are, and
    /// correcting them leaves smaller rounding errors of the same kind. So the
    /// unknowns that are less than [`Lu::LIMIT`] of the largest unknown are set to
    /// zero: first all of them, which is right if they are nothing but rounding
    /// errors, however many of them depend on each other. If some of them are small
    /// numbers that an equation needs, only those in the equations that are not
    /// satisfied are set to zero, and then again in the equations that this has upset.
    ///
    /// Nothing is taken on trust here. A solution with unknowns set to zero has to pass
    /// the same check as any other, and it does not if one of them was needed.
    fn settle(&mut self, transpose: bool) -> bool {
        // False as well if one of them is not a number.
        if !self.x.iter().all(|x| x.magnitude() < f64::INFINITY) {
            return false;
        }
        let floor = Self::LIMIT * self.x.iter().fold(0.0, |top, x| f64::max(top, x.magnitude()));
        self.best.copy_from_slice(&self.x);
        self.x.iter_mut().filter(|x| x.magnitude() <= floor).for_each(|x| *x = T::ZERO);
        if self.is_good(transpose) {
            return true;
        }
        self.x.copy_from_slice(&self.best);
        for _ in 0..MOST_STEPS {
            let extra = self.allowance();
            let cleared = if transpose {
                let rows = Transposed { pattern: self.sym.pattern(), order: self.plan.order() };
                rows.clear(&self.matrix, &mut self.x, &self.rhs, floor, extra)
            } else {
                self.rows.clear(&self.matrix, &mut self.x, &self.rhs, floor, extra)
            };
            if !cleared {
                break;
            }
            if self.is_good(transpose) {
                return true;
            }
        }
        self.x.copy_from_slice(&self.best);
        false
    }
}

impl<T: Scalar> Lu<T> {
    /// Improve a solution `x` of `A x = b`: solve again for what is missing from
    /// `b` and add the result, as long as that helps and at most `steps` times.
    /// `values` are those of `A`, usually the ones factored last. (Factors that
    /// are slightly out of date will do, but take more steps.)
    ///
    /// Returns the backward error that remains: the largest residual of any
    /// equation, relative to the size of the terms in it. Close to 1e-16 it means
    /// that `x` is as good as the numbers in the equations. It is not a number if
    /// `x` contains anything that is not finite. With `steps` = 0 this just
    /// measures `x`.
    ///
    /// After [`Lu::solve`] with the same matrix there is nothing left to gain but the
    /// last digits. This is for solutions from elsewhere, such as from factors that are
    /// out of date.
    pub fn refine(&mut self, values: &[T], b: &[T], x: &mut [T], steps: usize) -> f64 {
        self.improve_given(values, b, x, steps, false)
    }

    /// [`refine`](Lu::refine) for `transpose(A) x = b`.
    pub fn refine_transpose(&mut self, values: &[T], b: &[T], x: &mut [T], steps: usize) -> f64 {
        self.improve_given(values, b, x, steps, true)
    }

    fn improve_given(&mut self, values: &[T], b: &[T], x: &mut [T], steps: usize, transpose: bool) -> f64 {
        let mut missing = vec![T::ZERO; x.len()];
        let mut size = vec![0.0; x.len()];
        let mut error = self.residual(values, b, x, transpose, &mut missing, &mut size);
        let mut old = Vec::new();
        for _ in 0..steps {
            if error <= 2.0 * f64::EPSILON {
                break;
            }
            self.bare_solve(&mut missing, transpose);
            old.clear();
            old.extend_from_slice(x);
            x.iter_mut().zip(&missing).for_each(|(x, &d)| *x = *x + d);
            let next = self.residual(values, b, x, transpose, &mut missing, &mut size);
            // This is false if the new solution is not a number.
            let better = next < error;
            if !better {
                x.copy_from_slice(&old);
                break;
            }
            let slow = next > 0.5 * error;
            error = next;
            if slow {
                break;
            }
        }
        error
    }

    /// Compute `missing = b - A x` and the sum of the magnitudes of its terms,
    /// `size`. Returns the largest ratio of the two.
    fn residual(&self, a: &[T], b: &[T], x: &[T], transpose: bool, missing: &mut [T], size: &mut [f64]) -> f64 {
        let p = self.symbolic().pattern();
        assert!(a.len() == p.nnz() && b.len() == p.n() && x.len() == p.n());
        missing.copy_from_slice(b);
        size.iter_mut().zip(b).for_each(|(s, b)| *s = b.magnitude());
        for c in 0..p.n() {
            for e in p.col(c) {
                let r = p.row_idx()[e] as usize;
                let (i, j) = if transpose { (c, r) } else { (r, c) };
                missing[i] = missing[i].sub_mul(a[e], x[j]);
                size[i] += a[e].magnitude() * x[j].magnitude();
            }
        }
        // An equation whose terms are all zero is satisfied. A ratio that is not a
        // number is worse than any other, which `f64::max` would not respect.
        let ratios = missing.iter().zip(&*size).map(|(r, &s)| if s == 0.0 { 0.0 } else { r.magnitude() / s });
        ratios.fold(0.0, |worst: f64, ratio| if worst.is_nan() || ratio <= worst { worst } else { ratio })
    }

    /// Estimate the condition number of the matrix factored last, whose entries
    /// are `values`: how much a small relative change of the matrix can be
    /// magnified in the solution, measured in the 1-norm (for complex numbers with
    /// `|re| + |im|` as the size of each). Apart from rounding, the
    /// estimate is never too large, and it is rarely less than a third of the true
    /// number. It is infinite if a solution is too large to be represented.
    ///
    /// This takes a few solves (Hager, SIAM J. Sci. Stat. Comput. 5, 1984; Higham,
    /// ACM Trans. Math. Softw. 14, 1988).
    ///
    /// Matrices of ordinary circuits can have large condition numbers just
    /// because they mix units and very different conductances. Above about 1e16,
    /// though, the solution is likely to consist of rounding errors.
    pub fn condition(&mut self, values: &[T]) -> f64 {
        let p = self.symbolic().pattern();
        assert_eq!(values.len(), p.nnz());
        let n = p.n();
        // A solve gives something that is not a number only after an overflow.
        let sum = |v: &[T]| {
            let s = v.iter().map(|v| v.magnitude()).sum::<f64>();
            if s.is_nan() { f64::INFINITY } else { s }
        };
        let norm = (0..n).map(|c| sum(&values[p.col(c)])).fold(0.0, f64::max);

        // Look for the unit vector that the inverse makes largest, going uphill
        // from an even mixture of all.
        let mut x = vec![T::ONE; n];
        self.solve_unchecked(&mut x);
        let mut best = sum(&x) / n.max(1) as f64;
        let mut last = usize::MAX;
        for _ in 0..5 {
            // The gradient is the conjugate transpose of the inverse times the
            // signs of `x`.
            for x in &mut x {
                let m = x.magnitude();
                *x = if m == 0.0 { T::ONE } else { (*x / T::from_real(m)).conj() };
            }
            self.solve_transpose_unchecked(&mut x);
            let Some(steepest) = (0..n).max_by(|&i, &j| x[i].magnitude().total_cmp(&x[j].magnitude())) else { break };
            if steepest == last {
                break;
            }
            last = steepest;
            x.fill(T::ZERO);
            x[steepest] = T::ONE;
            self.solve_unchecked(&mut x);
            let next = sum(&x);
            if next <= best {
                break;
            }
            best = next;
        }
        // A second opinion from a vector that the search is likely to miss.
        for (i, x) in x.iter_mut().enumerate() {
            let m = 1.0 + i as f64 / (n - 1).max(1) as f64;
            *x = T::from_real(if i % 2 == 0 { m } else { -m });
        }
        self.solve_unchecked(&mut x);
        norm * f64::max(best, 2.0 * sum(&x) / (3.0 * n.max(1) as f64))
    }
}
