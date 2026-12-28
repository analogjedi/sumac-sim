/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use crate::pivoting::{self, Arranged, Columns, Halt, Limits, Order, Pivoting};
use crate::plan::{Plan, References};
use crate::scaling::{self, Scaling};
use crate::verify::Rows;
use crate::{Error, Pattern, Refactored, Scalar, Symbolic};
use std::sync::Arc;

/// When only some pivots are replaced, the operations may grow to this many times
/// the fewest that a choice of all pivots ever led to. Beyond that, all are chosen
/// anew.
///
/// Each replacement starts from the previous one and moves further away from the
/// arrangement that `analyze` made for little fill. Without a limit, devices that
/// keep switching can multiply the operations of some circuits by fifty.
const MORE_WORK: f64 = 1.5;

/// Entries may always grow this many times more than when the pivots were chosen, so
/// that a small change of the values does not call for new pivots again.
const MORE_GROWTH: f64 = 10.0;

/// A factorisation from scratch costs about as many operations as this many
/// refactorisations with the same pivots: 7.8 to 45 on 45 matrices of circuits, 31 in
/// the geometric mean.
const RETURN: f64 = 32.0;

/// Size of a set of factors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    /// Entries in L and U, the diagonal counted once, plus the entries outside
    /// the diagonal blocks, which are used as they are.
    pub entries: usize,
    /// Additions, multiplications and divisions in one refactorisation.
    pub operations: f64,
}

/// What it took to make solutions as accurate as promised, since the solver was
/// created. All of it is included in the time and the results.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Corrections {
    /// Solutions that had to be refined.
    pub refined: u64,
    /// Factorisations from scratch because refining a solution was not enough.
    pub renewed: u64,
}

/// What the solver has done since it was created, successful or not. The first five are
/// the factorisations from scratch, each under its cause. [`Stats`] has the size of the
/// present factors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    /// Factorisations from scratch that [`Lu::factor`] was called for, or
    /// [`Lu::refactor`] when there were no pivots yet.
    pub asked: u64,
    /// Those that `refactor` made because the values had outgrown their scaling.
    pub outgrown: u64,
    /// Those that it made because a pivot had become unsafe, and other pivots from there
    /// on did not help or took too many operations.
    pub worn: u64,
    /// Those that a solution called for that was not good, the same as
    /// [`Corrections::renewed`].
    pub poor: u64,
    /// Those that `refactor` made to return to the usual pivots, because the ones that a
    /// poor solution had called for had cost enough.
    pub returns: u64,
    /// How many of these returns have lasted so far: they led to pivots, and no solution
    /// has called for others than the usual ones since.
    pub returns_kept: u64,
    /// Refactorisations with all pivots kept.
    pub reused: u64,
    /// Refactorisations that chose other pivots from some column on.
    pub replaced: u64,
    /// Solutions that were checked, those that had to be refined, the same as
    /// [`Corrections::refined`], and those that were refused.
    pub solves: u64,
    pub refined: u64,
    pub refused: u64,
}

impl Work {
    /// All factorisations from scratch.
    pub fn from_scratch(&self) -> u64 {
        self.asked + self.outgrown + self.worn + self.poor + self.returns
    }
}

/// How much trouble to take over the choice of pivots, in the order in which it is
/// tried when a solution is not good.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Care {
    /// Prefer pivots that cause little fill.
    Usual,
    /// Scale by averages, then choose by size alone.
    ByAverages,
    /// Scale by matching, then choose by size alone.
    ByMatching,
}

impl Care {
    pub fn next(now: Option<Care>) -> Option<Care> {
        match now {
            None => Some(Care::Usual),
            Some(Care::Usual) => Some(Care::ByAverages),
            Some(Care::ByAverages) => Some(Care::ByMatching),
            Some(Care::ByMatching) => None,
        }
    }
}

/// Numeric factors for one set of values.
#[derive(Clone)]
pub struct Lu<T> {
    pub(crate) sym: Arc<Symbolic>,
    /// The matrix factored last, scaled. All factors are those of this matrix.
    pub(crate) matrix: Vec<T>,
    pub(crate) scaling: Scaling,
    /// The matrix as it was given, if the scaling has taken digits from some of its
    /// entries. Otherwise empty, because `matrix` holds the same numbers.
    given: Vec<T>,
    /// Column factors to start every scaling with. Without a sample in the analysis,
    /// they come from the first matrix that has such factors. Rows scaled
    /// without them can make good pivots on the diagonal look small, which has
    /// multiplied the operations for one circuit by 25.
    col_scale: Option<Vec<f64>>,
    pub(crate) rows: Rows,
    /// Result of the last successful search for pivots. After a refactorisation
    /// its structure is still right but its values are out of date.
    columns: Columns<T>,
    /// Fewest operations after a choice of all pivots.
    fewest: f64,
    /// The same elimination laid out for speed, and the factors in that layout.
    pub(crate) plan: Plan,
    values: Vec<T>,
    references: References,
    /// Whether the plan can be used for new values, and whether the factors can
    /// be used to solve.
    planned: bool,
    ready: bool,
    /// How the present pivots were chosen, or nothing if that was for other values, at
    /// least in part.
    pub(crate) care: Option<Care>,
    /// The present pivots were chosen for their size alone, in a rescue: a
    /// factorisation from scratch that a poor solution has called for. They can make
    /// every refactorisation cost hundreds of times more than the usual ones, so they
    /// are given up when that has added up to the price of choosing those again.
    rescued: bool,
    /// Operations that refactorisations have cost beyond the fewest known, since the
    /// rescue or the last attempt to return.
    debt: f64,
    /// How long to wait before returning. It doubles whenever a return did not last, so
    /// that returns and rescues cannot alternate, and it never shrinks.
    wait: f64,
    /// The usual pivots have been tried since the last rescue.
    returned: bool,
    /// That was a return counted in [`Work::returns_kept`].
    lasting: bool,
    /// The next search for pivots and what it works with, kept apart so that the last
    /// good pivots survive if it fails.
    next: Columns<T>,
    next_scaling: Scaling,
    next_matrix: Vec<T>,
    order: Order,
    pivoting: Pivoting<T>,
    pub(crate) x: Vec<T>,
    /// For [`Lu::solve`], all scaled and in the order of elimination: the right-hand
    /// side, the best solution so far, and a solution to come back to.
    pub(crate) rhs: Vec<T>,
    pub(crate) best: Vec<T>,
    pub(crate) kept: Vec<T>,
    pub(crate) work: Work,
    /// The pivots and the values have been chosen together in the last factorisation: a
    /// refactorisation of the same matrix would round differently.
    anew: bool,
    /// Whether [`Lu::recall`] may come, and what it goes back to, once something has changed that a
    /// refactorisation does not restore.
    marked: bool,
    /// Nothing has been factored since.
    same: bool,
    before: Option<Box<Lu<T>>>,
}

/// Fit `scaling` to `values`, starting from the column factors that are known, or from
/// those of the matching with the largest product if none are.
///
/// Known factors come from the values that the analysis saw, or from the first ones
/// factored. If they leave some of these values too small to keep their digits, they
/// were made for another matrix, and factors made for this one take their place.
fn fit_as_usual<T: Scalar>(scaling: &mut Scaling, col_scale: &mut Option<Vec<f64>>, p: &Pattern, values: &[T]) {
    let known = col_scale.is_some();
    if !known {
        *col_scale = scaling::from_matching(p, values);
    }
    scaling.fit(p, values, col_scale.as_deref());
    if known && scaling.rounds() {
        *col_scale = scaling::from_matching(p, values);
        scaling.fit(p, values, col_scale.as_deref());
    }
}

impl<T: Scalar> Lu<T> {
    pub fn new(sym: Arc<Symbolic>) -> Self {
        let (n, nnz) = (sym.pattern().n(), sym.pattern().nnz());
        Lu {
            matrix: vec![T::ZERO; nnz],
            scaling: Scaling::new(sym.pattern()),
            given: Vec::with_capacity(nnz),
            col_scale: sym.col_scale().map(<[f64]>::to_vec),
            rows: Rows::default(),
            columns: Columns::default(),
            fewest: f64::INFINITY,
            plan: Plan::default(),
            values: Vec::new(),
            references: References::default(),
            planned: false,
            ready: false,
            care: None,
            rescued: false,
            debt: 0.0,
            wait: 1.0,
            returned: false,
            lasting: false,
            next: Columns::default(),
            next_scaling: Scaling::new(sym.pattern()),
            next_matrix: vec![T::ZERO; nnz],
            order: Order::default(),
            pivoting: Pivoting::default(),
            x: vec![T::ZERO; n],
            rhs: vec![T::ZERO; n],
            best: vec![T::ZERO; n],
            kept: vec![T::ZERO; n],
            work: Work::default(),
            anew: false,
            marked: false,
            same: false,
            before: None,
            sym,
        }
    }
    pub fn symbolic(&self) -> &Arc<Symbolic> {
        &self.sym
    }
    /// Size of the factors with the present pivots, all zero before the first
    /// successful factorisation.
    pub fn stats(&self) -> Stats {
        let f = &self.columns;
        Stats {
            entries: f.inverse.len() + f.l_row.len() + f.u_row.len() + self.plan.coupled(),
            operations: f.operations,
        }
    }
    /// How often solutions needed more than a solve. See [`Corrections`].
    pub fn corrections(&self) -> Corrections {
        Corrections { refined: self.work.refined, renewed: self.work.poor }
    }
    /// How often the solver has factored and solved, and why. See [`Work`].
    pub fn work(&self) -> Work {
        self.work
    }

    /// Factor from scratch, choosing pivots. `values` follows the pattern.
    pub fn factor(&mut self, values: &[T]) -> Result<(), Error> {
        self.start_over(values, |work| &mut work.asked)
    }

    /// Factor from scratch and count it under its cause.
    fn start_over(&mut self, values: &[T], cause: fn(&mut Work) -> &mut u64) -> Result<(), Error> {
        self.keep_before();
        (self.anew, self.same) = (true, false);
        self.ready = false;
        self.sym.pattern().check_finite(values)?;
        *cause(&mut self.work) += 1;
        fit_as_usual(&mut self.next_scaling, &mut self.col_scale, self.sym.pattern(), values);
        self.next_scaling.apply(values, &mut self.next_matrix);
        self.choose_all_pivots(self.sym.settings().pivot_tol)?;
        self.care = Some(Care::Usual);
        self.rescued = false;
        self.keep_if_rounded(values);
        Ok(())
    }

    fn keep_if_rounded(&mut self, values: &[T]) {
        self.given.clear();
        if self.scaling.rounds() {
            self.given.extend_from_slice(values);
        }
    }

    /// Factor new values, keeping the pivots of the last success where they are
    /// still safe. Without a previous success this is `factor`, and so it is once pivots
    /// that a poor solution has called for, whatever they cost, have cost enough.
    pub fn refactor(&mut self, values: &[T]) -> Result<Refactored, Error> {
        if !self.planned {
            return self.factor(values).map(|()| Refactored::Repivoted);
        }
        if self.anew || self.rescued {
            self.keep_before();
        }
        self.same = false;
        if self.rescued && self.return_is_due() {
            if self.start_over(values, |work| &mut work.returns).is_ok() {
                (self.returned, self.lasting) = (true, true);
                self.work.returns_kept += 1;
                return Ok(Refactored::Repivoted);
            }
            // There are no usual pivots for these values. Those of the rescue are intact.
            self.wait *= 2.0;
            self.debt = 0.0;
        }
        self.ready = false;
        if !self.scaling.apply(values, &mut self.matrix) {
            // If it is not the values, they have outgrown the scaling, or shrunk away
            // from under it.
            return self.start_over(values, |work| &mut work.outgrown).map(|()| Refactored::Repivoted);
        }
        self.keep_if_rounded(values);
        self.plan.load(&self.matrix, &mut self.values);
        let p = self.sym.pattern();
        let limit = f64::max(1.0 / self.sym.settings().repivot_tol, MORE_GROWTH * self.columns.growth);
        let mut from = 0;
        while let Some(group) = self.plan.eliminate(&mut self.values, from, limit, &self.references, &self.matrix) {
            if let Some(place) = self.plan.first_unsafe(group, &self.values, limit, p, &self.matrix) {
                self.keep_before();
                if self.replace_pivots(place) {
                    self.anew = true;
                    self.care = None;
                    self.rescued = false;
                    self.work.replaced += 1;
                } else {
                    self.start_over(values, |work| &mut work.worn)?;
                }
                return Ok(Refactored::Repivoted);
            }
            self.plan.renew(&mut self.references, group, p, &self.matrix);
            from = group + 1;
        }
        self.care = None;
        self.ready = true;
        self.anew = false;
        self.work.reused += 1;
        Ok(Refactored::Reused)
    }

    /// What is factored from here on may turn out to be for nothing: see [`Lu::recall`].
    pub fn mark(&mut self) {
        (self.marked, self.same, self.before) = (true, true, None);
    }
    /// Go back to the pivots of the last [`Lu::mark`], so that what is factored next comes out as if
    /// nothing had been factored since. Returns whether the factors are those of that time, too.
    /// If not, a refactorisation of the matrix of that time has them, to the last bit.
    pub fn recall(&mut self) -> bool {
        let Some(before) = self.before.take() else { return false };
        let work = self.work;
        *self = *before;
        (self.marked, self.same, self.work) = (true, true, work);
        self.ready
    }
    /// Pivots are chosen anew so rarely that a copy of everything is no matter.
    fn keep_before(&mut self) {
        if self.marked && self.before.is_none() {
            let mut before = Box::new(self.clone());
            before.ready &= self.same;
            self.before = Some(before);
        }
    }

    /// Count one more refactorisation with the pivots of a rescue. Returns whether they
    /// have cost enough to try the usual ones again.
    fn return_is_due(&mut self) -> bool {
        let operations = self.columns.operations;
        self.debt += operations - self.fewest;
        // Pivots that have cost nothing are not given up. Where an elimination takes no
        // operations at all, they would otherwise be given up at every call, whatever
        // the wait.
        self.debt > 0.0 && self.debt >= RETURN * (self.fewest + (self.wait - 1.0) * operations)
    }

    /// Factor the present matrix from scratch, because its factors have turned out
    /// not to be good enough. If this fails, the old factors remain.
    pub(crate) fn renew(&mut self, care: Care) -> Result<(), Error> {
        self.keep_before();
        (self.anew, self.same) = (true, false);
        self.work.poor += 1;
        let (p, scaling, matrix) = (self.sym.pattern(), &mut self.next_scaling, &mut self.next_matrix);
        if self.given.is_empty() {
            self.scaling.undo(&self.matrix, matrix);
        } else {
            matrix.copy_from_slice(&self.given);
        }
        let tol = match care {
            Care::Usual => {
                fit_as_usual(scaling, &mut self.col_scale, p, matrix);
                self.sym.settings().pivot_tol
            }
            Care::ByAverages => {
                scaling.fit_by_averages(p, matrix);
                1.0
            }
            Care::ByMatching => {
                scaling.fit_by_matching(p, matrix);
                1.0
            }
        };
        if scaling.rounds() && self.given.is_empty() {
            self.given.extend_from_slice(matrix);
        }
        scaling.apply_in_place(matrix);
        self.choose_all_pivots(tol)?;
        self.care = Some(care);
        if care == Care::Usual {
            self.returned |= self.rescued;
            self.rescued = false;
        } else {
            if self.returned {
                self.wait *= 2.0;
                self.returned = false;
            }
            self.work.returns_kept -= self.lasting as u64;
            self.lasting = false;
            self.rescued = true;
            self.debt = 0.0;
        }
        Ok(())
    }

    /// Factor `next_matrix`. If that works, it becomes the present matrix.
    fn choose_all_pivots(&mut self, tol: f64) -> Result<(), Error> {
        self.order.copy_from(self.sym.order());
        let (pattern, order, stages) = (self.sym.pattern(), &self.order, self.sym.stages());
        let matrix = Arranged { pattern, values: &self.next_matrix, order, stages };
        self.pivoting.choose(matrix, tol, f64::INFINITY, &mut self.next).map_err(|halt| match halt {
            Halt::NoPivot(place) => Error::Singular { col: order.col[place as usize] },
            Halt::Overflow(i, k) => Error::NotFinite { row: order.row[i as usize], col: order.col[k as usize] },
            Halt::TooExpensive | Halt::Grown => unreachable!("there was no limit"),
        })?;
        std::mem::swap(&mut self.matrix, &mut self.next_matrix);
        std::mem::swap(&mut self.scaling, &mut self.next_scaling);
        self.adopt();
        self.fewest = self.fewest.min(self.columns.operations);
        Ok(())
    }

    /// Keep the pivots before `place` and choose others from there on. Returns
    /// whether that led to anything useful.
    ///
    /// It may not, even if the matrix is all right: rounding errors made with the old
    /// pivots can leave nothing to choose from. Only a choice of all pivots can tell
    /// that a matrix is singular.
    fn replace_pivots(&mut self, place: usize) -> bool {
        self.plan.recover(place, &self.columns, &self.values, &mut self.next);
        self.order.copy_from(self.plan.order());
        let (pattern, order, stages) = (self.sym.pattern(), &self.order, self.sym.stages());
        let matrix = Arranged { pattern, values: &self.matrix, order, stages };
        let tol = self.sym.settings().pivot_tol;
        let limits = Limits { operations: MORE_WORK * self.fewest, growth: pivoting::GROWTH };
        let done = self.pivoting.run(matrix, tol, place, limits, &mut self.next).is_ok();
        if done {
            self.adopt();
        }
        done
    }

    /// Make `next` the present factors and plan future refactorisations
    /// accordingly.
    fn adopt(&mut self) {
        let (pattern, order, stages) = (self.sym.pattern(), &self.order, self.sym.stages());
        if !self.planned {
            self.next.leave_room();
        }
        self.planned = false;
        std::mem::swap(&mut self.columns, &mut self.next);
        self.next.match_room(&self.columns);
        self.plan.build(pattern, order, stages, &self.columns);
        self.plan.store(&self.matrix, &self.columns, &mut self.values);
        self.plan.refer(&mut self.references, pattern, &self.matrix);
        self.rows.arrange(pattern, self.plan.order());
        self.planned = true;
        self.ready = true;
    }

    pub(crate) fn assert_ready(&self, b: &[T]) {
        assert!(self.ready, "solve called without a successful factorisation");
        assert_eq!(b.len(), self.sym.pattern().n());
    }

    /// Run `x`, a scaled right-hand side in the order of elimination, through the
    /// factors.
    pub(crate) fn substitute(&mut self, transpose: bool) {
        if transpose {
            self.plan.solve_transpose(&self.values, &mut self.x);
        } else {
            self.plan.solve(&self.values, &mut self.x);
        }
    }
}

impl<T: Scalar> Lu<T> {
    /// One over each pivot, in the order of elimination.
    pub fn inverse_pivots(&self) -> impl Iterator<Item = T> + '_ {
        let Order { row, col, .. } = self.plan.order();
        let scale = |(&r, &c): (&u32, &u32)| self.scaling.row[r as usize] * self.scaling.col[c as usize];
        self.scaled_inverse_pivots().iter().zip(row.iter().zip(col)).map(move |(p, at)| p.times(scale(at)))
    }
    /// The same for the scaled matrix. The signs are those of the matrix itself.
    fn scaled_inverse_pivots(&self) -> &[T] {
        assert!(self.ready, "nothing has been factored");
        &self.values[..self.sym.pattern().n()]
    }
}

impl Lu<f64> {
    /// Which pivots are negative, one bit each in the order of elimination. For
    /// a symmetric matrix their number is that of its negative eigenvalues.
    pub fn negative_pivots(&self, out: &mut Vec<u64>) {
        out.clear();
        out.extend(self.scaled_inverse_pivots().chunks(64).map(|c| c.iter().rev().fold(0, |bits, p| bits << 1 | p.is_sign_negative() as u64)));
    }
    /// Whether the determinant has the opposite sign of the product of the
    /// pivots, because an odd number of rows or columns changed places. Differs
    /// from before only after `factor` or a `refactor` with new pivots.
    pub fn is_odd(&self) -> bool {
        let Order { row, col, .. } = self.plan.order();
        (swaps(row) + swaps(col)) % 2 == 1
    }
    /// Whether the determinant of the matrix factored last is negative.
    pub fn is_negative(&self) -> bool {
        let mut signs = Vec::new();
        self.negative_pivots(&mut signs);
        (signs.iter().map(|b| b.count_ones()).sum::<u32>() % 2 == 1) ^ self.is_odd()
    }
}

/// Exchanges that make up a permutation.
fn swaps(p: &[u32]) -> usize {
    let mut seen = vec![false; p.len()];
    let mut cycles = 0;
    for start in 0..p.len() {
        cycles += !seen[start] as usize;
        let mut k = start;
        while !std::mem::replace(&mut seen[k], true) {
            k = p[k] as usize;
        }
    }
    p.len() - cycles
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{backward_error, random_matrix, Rng};
    use crate::{Accuracy, Settings};
    use sumac_num::C64;
    use std::collections::BTreeSet;

    fn assert_solves<T: Scalar>(lu: &mut Lu<T>, p: &Pattern, a: &[T]) {
        let b = vec![T::ONE; p.n()];
        let (mut x, mut y) = (b.clone(), b.clone());
        assert_eq!((lu.solve(&mut x), lu.solve_transpose(&mut y)), (Accuracy::Good, Accuracy::Good));
        let errors = [backward_error(p, a, &x, &b, false), backward_error(p, a, &y, &b, true)];
        assert!(errors.iter().all(|&error| error < 1e-13), "{errors:?}");
    }

    /// A pivot of the matrix itself, not of the scaled one.
    fn pivot<T: Scalar>(lu: &Lu<T>, place: usize) -> T {
        let Order { row, col, .. } = lu.plan.order();
        let scale = lu.scaling.row[row[place] as usize] * lu.scaling.col[col[place] as usize];
        T::ONE / lu.values[place].times(scale)
    }
    /// What `refactor` makes of a matrix before it eliminates anything.
    fn scaled<T: Scalar>(lu: &Lu<T>, a: &[T]) -> Vec<T> {
        let mut scaled = a.to_vec();
        assert!(lu.scaling.apply(a, &mut scaled));
        scaled
    }

    /// One division per multiplier, and one multiplication and one subtraction
    /// for each pair of a multiplier and an entry to the right of its pivot.
    fn count_operations<T: Scalar>(f: &Columns<T>) -> f64 {
        let mut right = vec![0; f.inverse.len()];
        f.u_row.iter().for_each(|&t| right[t as usize] += 1);
        right.iter().enumerate().map(|(k, right)| f.l_col(k).len() * (1 + 2 * right)).sum::<usize>() as f64
    }

    /// What [`Columns::growth`] should be at least and at most. Both are the same for
    /// real numbers. For complex ones the size of a pivot does not follow exactly
    /// from the size of its inverse.
    fn bounds_of_growth<T: Scalar>(f: &Columns<T>, order: &Order, p: &Pattern, a: &[T]) -> [f64; 2] {
        let largest = |values: &[T], start: f64| values.iter().fold(start, |m, x| f64::max(m, x.magnitude()));
        let most: Vec<f64> = (0..p.n()).map(|k| largest(&f.l_val[f.l_col(k)], 1.0)).collect();
        let sizes: [fn(T) -> f64; 2] = [|inverse| 1.0 / inverse.magnitude(), |inverse| (T::ONE / inverse).magnitude()];
        sizes.map(|size_of_pivot| {
            let growth = |k: usize| {
                let candidate = most[k] * size_of_pivot(f.inverse[k]);
                let above = f.u_col(k).map(|e| most[f.u_row[e] as usize] * f.u_val[e].magnitude());
                above.fold(candidate, f64::max) / largest(&a[p.col(order.col[k] as usize)], 0.0)
            };
            (0..p.n()).map(growth).fold(0.0, f64::max)
        })
    }

    /// Take away what is left of each pivot in turn when its turn comes. The
    /// elimination must notice, keep all pivots before that one, and choose
    /// another one there. If there is no other, or if going on like that lets entries
    /// grow too much, it must do the same as a factorisation from scratch.
    ///
    /// Returns how often each of the two happened, and how many matrices turned out
    /// to be singular.
    fn spoil_each_pivot<T: Scalar>(n: usize, seed: u64, make: fn(f64, f64) -> T) -> [usize; 3] {
        let (p, a) = random_matrix(n, seed.is_multiple_of(3), &mut Rng::new(seed), make);
        let mut lu = Lu::new(Arc::new(Symbolic::analyze(&p, None, &Settings::default()).unwrap()));
        let (mut resumed, mut anew, mut singular) = (0, 0, 0);
        for place in 0..n {
            lu.factor(&a).unwrap();
            assert_eq!(lu.refactor(&a), Ok(Refactored::Reused));
            // Go on from the failing column whatever it costs.
            lu.fewest = 1e300;
            let (rows, cols) = (lu.plan.order().row.clone(), lu.plan.order().col.clone());
            let col = cols[place];
            let e = p.col(col as usize).find(|&e| p.row_idx()[e] == rows[place]).unwrap();
            let mut spoiled = a.clone();
            spoiled[e] = a[e] - pivot(&lu, place);
            let matrix = scaled(&lu, &spoiled);
            let mut finished = lu.values.clone();
            lu.plan.load(&matrix, &mut finished);
            let mut from = 0;
            while let Some(group) = lu.plan.eliminate(&mut finished, from, f64::INFINITY, &lu.references, &matrix) {
                from = group + 1;
            }
            lu.plan.recover(place, &lu.columns, &finished, &mut lu.next);
            let order = Order::new(rows.clone(), cols.clone());
            let arranged = Arranged { pattern: &p, values: &matrix, order: &order, stages: lu.sym.stages() };
            let limits = Limits { operations: f64::INFINITY, growth: pivoting::GROWTH };
            let can_resume = lu.pivoting.run(arranged, 1e-3, place, limits, &mut lu.next).is_ok();
            match lu.refactor(&spoiled) {
                // Nothing below the pivot, and rounding left some of it.
                Ok(Refactored::Reused) => {}
                Ok(Refactored::Repivoted) if can_resume => {
                    resumed += 1;
                    assert_eq!((&lu.order.row, &lu.order.col), (&rows, &cols));
                    assert!((0..place).all(|k| lu.columns.row_at[k] == k as u32), "pivots before {place} have changed");
                    // Computing them again would round differently here and there.
                    assert!(lu.columns.inverse[..place] == finished[..place], "pivots before {place} were computed again");
                    assert_ne!(lu.columns.row_at[place], place as u32);
                    assert_eq!(lu.stats().operations, count_operations(&lu.columns));
                    let [least, most] = bounds_of_growth(&lu.columns, &lu.order, &p, &matrix);
                    let growth = lu.columns.growth;
                    assert!(growth > 0.999999 * least && growth < 1.000001 * most, "{least} {growth} {most}");
                    assert_solves(&mut lu, &p, &spoiled);
                }
                result => {
                    anew += 1;
                    singular += result.is_err() as usize;
                    assert!(!can_resume);
                    let mut fresh = Lu::new(lu.sym.clone());
                    assert_eq!(result.map(|_| ()), fresh.factor(&spoiled));
                    assert!(lu.ready == fresh.ready && (!lu.ready || lu.values == fresh.values));
                }
            }
        }
        [resumed, anew, singular]
    }

    #[test]
    fn the_sign_of_the_determinant_is_known() {
        for seed in 0..60 {
            let n = 2 + seed as usize % 5;
            let (p, a) = random_matrix(n, false, &mut Rng::new(seed), |re, _| re);
            let mut m = vec![vec![0.0; n]; n];
            (0..n).for_each(|c| p.col(c).for_each(|k| m[p.row_idx()[k] as usize][c] = a[k]));
            fn det(m: &[Vec<f64>]) -> f64 {
                if m.is_empty() {
                    return 1.0;
                }
                let minor = |c: usize| -> Vec<Vec<f64>> {
                    m[1..].iter().map(|r| r.iter().enumerate().filter(|x| x.0 != c).map(|x| *x.1).collect()).collect()
                };
                (0..m.len()).map(|c| [1.0, -1.0][c % 2] * m[0][c] * det(&minor(c))).sum()
            }
            let mut lu = Lu::new(Arc::new(Symbolic::analyze(&p, None, &Settings::default()).unwrap()));
            lu.factor(&a).unwrap();
            assert_eq!(lu.is_negative(), det(&m) < 0.0, "seed {seed}");
            lu.refactor(&a).unwrap();
            assert_eq!(lu.is_negative(), det(&m) < 0.0, "seed {seed}");
        }
    }

    #[test]
    fn resumes_wherever_a_pivot_fails() {
        let mut count = [0; 3];
        for seed in 0..12 {
            for n in [2, 9, 40, 150] {
                for case in [spoil_each_pivot::<f64>(n, seed, |re, _| re), spoil_each_pivot::<C64>(n, seed, C64::new)] {
                    count.iter_mut().zip(case).for_each(|(sum, x)| *sum += x);
                }
            }
        }
        let [resumed, anew, singular] = count;
        assert!(resumed > 1000 && singular > 100, "{resumed} resumed, {anew} anew, {singular} singular");
    }

    /// With small whole numbers there are no rounding errors. In a dense matrix
    /// all pivots but the last have an alternative.
    #[test]
    fn resumes_at_the_first_middle_and_last_place() {
        for n in [3usize, 10, 33, 70] {
            let entries: Vec<(u32, u32)> = (0..n * n).map(|k| ((k % n) as u32, (k / n) as u32)).collect();
            let (p, _) = Pattern::from_entries(n, &entries);
            let a: Vec<f64> = entries.iter().map(|&(i, j)| if i == j { 2.0 } else { 1.0 }).collect();
            let mut lu = Lu::new(Arc::new(Symbolic::analyze(&p, None, &Settings::default()).unwrap()));
            for place in [0, n / 2, n - 2] {
                lu.factor(&a).unwrap();
                let (row, col) = (lu.plan.order().row[place], lu.plan.order().col[place]);
                let mut spoiled = a.clone();
                spoiled[col as usize * n + row as usize] -= pivot(&lu, place);
                assert_eq!(lu.refactor(&spoiled), Ok(Refactored::Repivoted), "n {n}, place {place}");
                assert!((0..place).all(|k| lu.columns.row_at[k] == k as u32));
                assert_ne!(lu.columns.row_at[place], place as u32);
                assert_solves(&mut lu, &p, &spoiled);
            }
            lu.factor(&a).unwrap();
            let last = lu.plan.order().col[n - 1];
            let mut spoiled = a.clone();
            spoiled[p.col(last as usize)].fill(0.0);
            assert_eq!(lu.refactor(&spoiled), Err(Error::Singular { col: last }));
        }
    }

    /// A refactorisation that cannot keep its pivots is counted by how it ended: with
    /// other pivots from some column on, or with a choice of all pivots, which may find
    /// that there are none.
    #[test]
    fn replaced_and_worn_pivots_are_counted() {
        let n = 10usize;
        let entries: Vec<(u32, u32)> = (0..n * n).map(|k| ((k % n) as u32, (k / n) as u32)).collect();
        let (p, _) = Pattern::from_entries(n, &entries);
        let a: Vec<f64> = entries.iter().map(|&(i, j)| if i == j { 2.0 } else { 1.0 }).collect();
        let mut lu = Lu::new(Arc::new(Symbolic::analyze(&p, None, &Settings::default()).unwrap()));
        lu.factor(&a).unwrap();
        assert_eq!(lu.refactor(&a), Ok(Refactored::Reused));
        assert_eq!(lu.work(), Work { asked: 1, reused: 1, ..Work::default() });
        // A pivot in the middle vanishes, and there are others below it.
        let place = n / 2;
        let (row, col) = (lu.plan.order().row[place], lu.plan.order().col[place]);
        let mut spoiled = a.clone();
        spoiled[col as usize * n + row as usize] -= pivot(&lu, place);
        assert_eq!(lu.refactor(&spoiled), Ok(Refactored::Repivoted));
        assert_eq!(lu.work(), Work { asked: 1, reused: 1, replaced: 1, ..Work::default() });
        // A column of zeros has none, which only a choice of all pivots can tell.
        let last = lu.plan.order().col[n - 1];
        spoiled = a.clone();
        spoiled[p.col(last as usize)].fill(0.0);
        assert_eq!(lu.refactor(&spoiled), Err(Error::Singular { col: last }));
        assert_eq!(lu.work(), Work { asked: 1, reused: 1, replaced: 1, worn: 1, ..Work::default() });
        assert_eq!(lu.work().from_scratch(), 2);
    }

    /// The first pivot is now small enough to drown the last entry, but not small
    /// enough to be unsafe. That leaves nothing for the last pivot, although other
    /// pivots solve this matrix without any rounding error.
    #[test]
    fn a_matrix_is_not_called_singular_because_of_old_pivots() {
        let entries: Vec<(u32, u32)> = (0..9).map(|k| (k % 3, k / 3)).collect();
        let (p, _) = Pattern::from_entries(3, &entries);
        let a: Vec<f64> = entries.iter().map(|&(i, j)| if i == j { 2.0 } else { 1.0 }).collect();
        let mut lu = Lu::new(Arc::new(Symbolic::analyze(&p, None, &Settings::default()).unwrap()));
        lu.factor(&a).unwrap();
        let Order { row, col, .. } = lu.plan.order();
        let set = |last: f64| {
            let by_place = [[1e-4, 1.0, 1.0], [1.0, 0.0, 0.0], [1.0, 0.0, last]];
            let mut values = vec![0.0; 9];
            for (i, line) in by_place.iter().enumerate() {
                line.iter().enumerate().for_each(|(j, &x)| values[(col[j] * 3 + row[i]) as usize] = x);
            }
            values
        };
        let (regular, singular, zero) = (set(1e-13), set(0.0), col[2]);
        // With the old pivots both look the same.
        let unusable = |values: &[f64]| {
            let mut v = lu.values.clone();
            lu.plan.load(values, &mut v);
            let (mut from, mut found) = (0, None);
            while let (None, Some(alarm)) = (found, lu.plan.eliminate(&mut v, from, 1e5, &lu.references, values)) {
                found = lu.plan.first_unsafe(alarm, &v, 1e5, &p, values);
                from = alarm + 1;
            }
            found
        };
        assert_eq!((unusable(&regular), unusable(&singular)), (Some(2), Some(2)));
        assert_eq!(lu.refactor(&singular), Err(Error::Singular { col: zero }));
        assert_eq!(lu.refactor(&regular), Ok(Refactored::Repivoted));
        assert_solves(&mut lu, &p, &regular);
    }

    /// Numbers near the end of the range of `f64`. Without scaling, the pivot at
    /// `place` would become infinite whatever the order of elimination.
    #[test]
    fn the_largest_numbers_do_not_overflow() {
        for n in [2usize, 12, 40] {
            let entries: Vec<(u32, u32)> = (0..n * n).map(|k| ((k % n) as u32, (k / n) as u32)).collect();
            let (p, _) = Pattern::from_entries(n, &entries);
            let a: Vec<f64> = entries.iter().map(|&(i, j)| if i == j { 2.0 } else { 1.0 }).collect();
            let mut lu = Lu::new(Arc::new(Symbolic::analyze(&p, None, &Settings::default()).unwrap()));
            for place in [1, n / 2, n - 1] {
                lu.factor(&a).unwrap();
                let Order { row, col, .. } = lu.plan.order();
                let (row, col) = ([row[0], row[place]], [col[0], col[place]]);
                let mut large = a.clone();
                large[(col[1] as usize) * n + row[0] as usize] = 1.7e308;
                large[(col[1] as usize) * n + row[1] as usize] = -1.7e308;
                large[(col[0] as usize) * n + row[1] as usize] = 2.0;
                for fresh in [false, true] {
                    if fresh {
                        lu.factor(&large).unwrap();
                    } else {
                        lu.refactor(&large).unwrap();
                    }
                    let mut x = vec![1.0; n];
                    assert_eq!(lu.solve(&mut x), Accuracy::Good, "n {n}, place {place}");
                    let error = backward_error(&p, &large, &x, &vec![1.0; n], false);
                    assert!(error < 1e-13, "n {n}, place {place}: {error:e}");
                }
            }
        }
    }

    /// The largest entry of a column nearly vanishes, and another one is the largest
    /// from now on. The pivots are still good, but `refactor` has to look at the
    /// whole column to know. Once must be enough.
    #[test]
    fn a_false_alarm_is_not_repeated() {
        let mut alarms = 0;
        for seed in 0..400 {
            let mut r = Rng::new(seed);
            let (p, a) = random_matrix(30, false, &mut r, |re, _| re);
            let mut lu = Lu::new(Arc::new(Symbolic::analyze(&p, None, &Settings::default()).unwrap()));
            lu.factor(&a).unwrap();
            let (order, col) = (lu.plan.order(), r.below(30));
            let place = order.col.iter().position(|&c| c as usize == col).unwrap();
            let above = |e: &usize| (order.row_place[p.row_idx()[*e] as usize] as usize) < place;
            let Some(e) = p.col(col).find(above) else { continue };
            let (mut large, mut small) = (a.clone(), a);
            large[e] *= 1e9;
            small[e] *= 1e-9;
            let pivots = |lu: &Lu<f64>| -> BTreeSet<(u32, u32)> {
                let Order { row, col, .. } = lu.plan.order();
                row.iter().copied().zip(col.iter().copied()).collect()
            };
            let before = pivots(&lu);
            lu.factor(&large).unwrap();
            if pivots(&lu) != before {
                continue;
            }
            let alarm = |lu: &Lu<f64>| {
                let mut v = lu.values.clone();
                let matrix = scaled(lu, &small);
                lu.plan.load(&matrix, &mut v);
                lu.plan.eliminate(&mut v, 0, 1e5, &lu.references, &matrix)
            };
            alarms += alarm(&lu).is_some() as usize;
            assert_eq!(lu.refactor(&small), Ok(Refactored::Reused), "seed {seed}");
            assert_solves(&mut lu, &p, &small);
            assert_eq!(alarm(&lu), None, "seed {seed}");
        }
        assert!(alarms > 50, "{alarms}");
    }

    #[test]
    fn counts_entries_and_operations() {
        let n = 50u32;
        let entries: Vec<(u32, u32)> = (0..n).map(|k| (k, k)).chain((1..n).flat_map(|k| [(k, k - 1), (k - 1, k)])).collect();
        let (p, slot) = Pattern::from_entries(n as usize, &entries);
        let mut a = vec![-1.0; p.nnz()];
        slot[..n as usize].iter().for_each(|&diagonal| a[diagonal as usize] = 3.0);
        let mut lu = Lu::new(Arc::new(Symbolic::analyze(&p, None, &Settings::default()).unwrap()));
        assert_eq!(lu.stats(), Stats { entries: 0, operations: 0.0 });
        lu.factor(&a).unwrap();
        // One division, one multiplication and one subtraction for each pivot but
        // the last.
        assert_eq!(lu.stats(), Stats { entries: 3 * 50 - 2, operations: 3.0 * 49.0 });
    }
}
