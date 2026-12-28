/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Elimination that chooses its pivots by value.
//!
//! This is the left-looking method of Gilbert and Peierls (SIAM J. Sci. Stat.
//! Comput. 9, 1988). Column by column it first finds which entries can become
//! nonzero, by a search through the finished columns of L, and then computes
//! just those. The search is kept short by symmetric pruning (Eisenstat and
//! Liu, SIAM J. Matrix Anal. Appl. 13, 1992).

use crate::matching::NONE;
use crate::{reset, Pattern, Scalar};

/// How large entries may become while pivots are chosen, compared with the largest
/// entry that their column has in the matrix.
///
/// Rounding errors grow with the entries, so this limit leaves about ten correct
/// digits. Circuits usually stay below a thousand. Moderate multipliers can exceed
/// any limit, though, if there are many in a row: going through a chain of
/// amplifiers multiplies their gains.
pub const GROWTH: f64 = 1e6;

/// An order of the rows and columns that puts the intended pivots on the
/// diagonal.
#[derive(Clone, Default)]
pub struct Order {
    /// Original row and column at each place.
    pub row: Vec<u32>,
    pub col: Vec<u32>,
    /// Place of each original row.
    pub row_place: Vec<u32>,
}

impl Order {
    pub fn new(row: Vec<u32>, col: Vec<u32>) -> Self {
        let mut row_place = vec![0; row.len()];
        for (k, &r) in row.iter().enumerate() {
            row_place[r as usize] = k as u32;
        }
        Order { row, col, row_place }
    }
    /// Become a copy of `other`, using the memory that is already there.
    pub fn copy_from(&mut self, other: &Order) {
        self.row.clone_from(&other.row);
        self.col.clone_from(&other.col);
        self.row_place.clone_from(&other.row_place);
    }
}

/// A matrix arranged for elimination.
#[derive(Clone, Copy)]
pub struct Arranged<'a, T> {
    pub pattern: &'a Pattern,
    pub values: &'a [T],
    pub order: &'a Order,
    /// First place of each stage of the block triangular form, plus the end.
    /// Rows of earlier stages take no part in the elimination of later ones.
    pub stages: &'a [u32],
}

/// Factors by columns. Pivot `k` is in column place `k` and row place
/// `row_at[k]` of the [`Order`] they were computed with.
#[derive(Clone, Default)]
pub struct Columns<T> {
    /// L without its unit diagonal. Rows are places.
    pub l_ptr: Vec<u32>,
    pub l_row: Vec<u32>,
    pub l_val: Vec<T>,
    /// U without its diagonal. Rows are pivot numbers.
    pub u_ptr: Vec<u32>,
    pub u_row: Vec<u32>,
    pub u_val: Vec<T>,
    /// One over each pivot.
    pub inverse: Vec<T>,
    pub row_at: Vec<u32>,
    pub pivot_of: Vec<u32>,
    /// Multiplications, subtractions and divisions it took.
    pub operations: f64,
    /// How large entries became, compared with the largest entry that their column
    /// has in the matrix. An entry that was subtracted from others counts as many
    /// times as the largest multiplier it was subtracted with.
    pub growth: f64,
}

impl<T: Scalar> Columns<T> {
    /// Forget the contents and make room for `n` columns.
    pub fn clear(&mut self, n: usize) {
        reset(&mut self.l_ptr, n + 1, 0);
        reset(&mut self.u_ptr, n + 1, 0);
        reset(&mut self.inverse, n, T::ZERO);
        reset(&mut self.row_at, n, NONE);
        reset(&mut self.pivot_of, n, NONE);
        self.l_row.clear();
        self.l_val.clear();
        self.u_row.clear();
        self.u_val.clear();
        self.operations = 0.0;
        self.growth = 0.0;
    }
    /// Reserve twice the memory in use, because other pivots lead to other
    /// lengths.
    pub fn leave_room(&mut self) {
        self.l_row.reserve_exact(self.l_row.len());
        self.l_val.reserve_exact(self.l_val.len());
        self.u_row.reserve_exact(self.u_row.len());
        self.u_val.reserve_exact(self.u_val.len());
    }
    /// Forget the contents and reserve as much memory as `other` has.
    pub fn match_room(&mut self, other: &Columns<T>) {
        self.clear(other.inverse.len());
        self.l_row.reserve_exact(other.l_row.capacity());
        self.l_val.reserve_exact(other.l_val.capacity());
        self.u_row.reserve_exact(other.u_row.capacity());
        self.u_val.reserve_exact(other.u_val.capacity());
    }
    pub fn l_col(&self, k: usize) -> std::ops::Range<usize> {
        self.l_ptr[k] as usize..self.l_ptr[k + 1] as usize
    }
    pub fn u_col(&self, k: usize) -> std::ops::Range<usize> {
        self.u_ptr[k] as usize..self.u_ptr[k + 1] as usize
    }
}

/// Why the elimination stopped early.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Halt {
    /// The column at this place has no usable pivot.
    NoPivot(u32),
    /// The entry in this row and column place became infinite.
    Overflow(u32, u32),
    /// It takes more operations than allowed.
    TooExpensive,
    /// Entries became larger than allowed.
    Grown,
}

/// What a choice of pivots may lead to at most.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub operations: f64,
    /// See [`Columns::growth`].
    pub growth: f64,
}

/// Working storage for choosing pivots.
#[derive(Clone, Default)]
pub struct Pivoting<T> {
    x: Vec<T>,
    /// Column for which each row was last reached.
    mark: Vec<u32>,
    /// End of the part of each column of L that the search has to follow.
    follow: Vec<u32>,
    pruned: Vec<bool>,
    path: Vec<u32>,
    cursor: Vec<u32>,
    /// Finished columns that update the present one, last one first, and rows
    /// that do not have a pivot yet.
    updates: Vec<u32>,
    below: Vec<u32>,
    /// Upper bound for the entries of each row, each entry measured against the
    /// largest that its column has in the matrix.
    row_size: Vec<f64>,
    /// Number of entries that each row has in the matrix.
    row_len: Vec<u32>,
    /// Largest entry that each column has in the matrix.
    col_top: Vec<f64>,
    /// Largest multiplier of each finished column, or 1 if all are smaller.
    most: Vec<f64>,
}

impl<T: Scalar> Pivoting<T> {
    /// Choose all pivots, starting with the tolerance `tol`. If entries grow too
    /// much, start over with a higher one until, in the end, every pivot is one
    /// of the best rated candidates in its column (see [`Pivoting::run`]: entries
    /// in small rows count for more than their size).
    ///
    /// The steps are small because each can cost a lot of fill.
    pub fn choose(&mut self, m: Arranged<T>, tol: f64, operations: f64, f: &mut Columns<T>) -> Result<(), Halt> {
        let mut tol = tol;
        loop {
            f.clear(m.pattern.n());
            // Nothing stricter is left to try after the last round.
            let growth = if tol < 1.0 { GROWTH } else { f64::INFINITY };
            match self.run(m, tol, 0, Limits { operations, growth }, f) {
                Err(Halt::Grown) => tol = f64::min(3.0 * tol, 1.0),
                result => return result,
            }
        }
    }

    /// Continue the factorisation in `f` from column place `start`. The first
    /// `start` columns must be finished, with pivots on the diagonal.
    ///
    /// Column `k` keeps the pivot in row place `k` if that is safe. An entry is
    /// safe if it is at least `tol` times the largest candidate in its column.
    /// A smaller one is still safe if its whole row is small: the multipliers
    /// are then large, but what they add to the other rows is not, in each
    /// column at most 1 / `tol` times the largest entry. (Rows like that are
    /// normal: a node with hardly any conductance between two others with a lot
    /// is one.)
    pub fn run(
        &mut self,
        m: Arranged<T>,
        tol: f64,
        start: usize,
        limits: Limits,
        f: &mut Columns<T>,
    ) -> Result<(), Halt> {
        let n = m.pattern.n();
        reset(&mut self.x, n, T::ZERO);
        reset(&mut self.mark, n, NONE);
        reset(&mut self.follow, n, 0);
        reset(&mut self.pruned, n, false);
        reset(&mut self.cursor, n, 0);
        for list in [&mut self.path, &mut self.updates, &mut self.below] {
            list.clear();
            list.reserve(n);
        }
        self.follow[..start].copy_from_slice(&f.l_ptr[1..start + 1]);
        self.measure(m);
        for k in 0..start {
            self.take_note(k, k, f);
            let grown = f64::max(self.grown(k, f), self.most[k] / f.inverse[k].magnitude());
            self.limit_growth(k, grown, limits, f)?;
        }
        for s in m.stages.windows(2) {
            for k in s[0].max(start as u32)..s[1] {
                self.column(m, s[0], k, tol, limits, f)?;
                if f.operations > limits.operations {
                    return Err(Halt::TooExpensive);
                }
            }
        }
        Ok(())
    }

    /// Size up the rows and columns of the matrix.
    fn measure(&mut self, m: Arranged<T>) {
        let p = m.pattern;
        reset(&mut self.row_len, p.n(), 0);
        for &row in p.row_idx() {
            self.row_len[m.order.row_place[row as usize] as usize] += 1;
        }
        reset(&mut self.row_size, p.n(), f64::MIN_POSITIVE);
        reset(&mut self.col_top, p.n(), 0.0);
        reset(&mut self.most, p.n(), 1.0);
        for (k, &c) in m.order.col.iter().enumerate() {
            let top = largest(&m.values[p.col(c as usize)]);
            self.col_top[k] = top;
            if top > 0.0 {
                for e in p.col(c as usize) {
                    let size = &mut self.row_size[m.order.row_place[p.row_idx()[e] as usize] as usize];
                    *size = size.max(m.values[e].magnitude() / top);
                }
            }
        }
    }

    /// Account for subtracting multiples of pivot `k`, which is in row place
    /// `row`, from the rows below.
    fn take_note(&mut self, k: usize, row: usize, f: &Columns<T>) {
        let size = self.row_size[row];
        for q in f.l_col(k) {
            let multiplier = f.l_val[q].magnitude();
            self.row_size[f.l_row[q] as usize] += multiplier * size;
            self.most[k] = f64::max(self.most[k], multiplier);
        }
    }

    /// Largest amount that entries of U in column `k` were responsible for. Not a
    /// number if there is anything that is not.
    fn grown(&self, k: usize, f: &Columns<T>) -> f64 {
        f.u_col(k).map(|e| self.most[f.u_row[e] as usize] * f.u_val[e].magnitude()).fold(0.0, larger)
    }

    fn limit_growth(&self, k: usize, grown: f64, limits: Limits, f: &mut Columns<T>) -> Result<(), Halt> {
        let top = self.col_top[k];
        // Dividing cannot overflow, unlike multiplying the other side.
        if !grown.is_finite() || grown / limits.growth > top {
            return Err(Halt::Grown);
        }
        // This ignores columns of zeros, which have nothing to grow.
        f.growth = f64::max(f.growth, grown / top);
        Ok(())
    }

    fn column(
        &mut self,
        m: Arranged<T>,
        stage: u32,
        k: u32,
        tol: f64,
        limits: Limits,
        f: &mut Columns<T>,
    ) -> Result<(), Halt> {
        let here = k as usize;
        self.updates.clear();
        self.below.clear();
        let p = m.pattern;
        let entries = || {
            p.col(m.order.col[here] as usize)
                .map(|e| (m.order.row_place[p.row_idx()[e] as usize], e))
                .filter(|&(i, _)| i >= stage)
        };
        for (i, _) in entries() {
            if self.mark[i as usize] != k {
                self.search(i, k, f);
            }
        }
        for (i, e) in entries() {
            self.x[i as usize] = m.values[e];
        }

        // A finished column can be subtracted once its own entry in this column
        // is final. The reverse of the order in which a depth-first search
        // finishes its nodes guarantees that.
        for &t in self.updates.iter().rev() {
            let u = std::mem::replace(&mut self.x[f.row_at[t as usize] as usize], T::ZERO);
            f.u_row.push(t);
            f.u_val.push(u);
            let l = f.l_col(t as usize);
            f.operations += 2.0 * l.len() as f64;
            for (&i, &m) in f.l_row[l.clone()].iter().zip(&f.l_val[l]) {
                let x = &mut self.x[i as usize];
                *x = x.sub_mul(m, u);
            }
        }
        f.u_ptr[here + 1] = to_u32(f.u_row.len());

        let size = |i: u32| self.x[i as usize].magnitude();
        let grown = self.below.iter().map(|&i| size(i)).fold(self.grown(here, f), larger);
        if limits.growth == f64::INFINITY && !grown.is_finite() {
            let above = f.u_col(here).find(|&e| !f.u_val[e].magnitude().is_finite());
            let above = above.map(|e| f.row_at[f.u_row[e] as usize]);
            let row = above.or(self.below.iter().copied().find(|&i| !size(i).is_finite()));
            return Err(Halt::Overflow(row.unwrap_or(k), k));
        }
        self.limit_growth(here, grown, limits, f)?;
        let row = self.choose_pivot(k, tol, f).ok_or(Halt::NoPivot(k))?;
        let inverse = T::ONE / self.x[row as usize];
        f.inverse[here] = inverse;
        f.row_at[here] = row;
        f.pivot_of[row as usize] = k;
        for &i in &self.below {
            let x = std::mem::replace(&mut self.x[i as usize], T::ZERO);
            if i != row {
                f.l_row.push(i);
                f.l_val.push(x * inverse);
            }
        }
        f.operations += (self.below.len() - 1) as f64;
        f.l_ptr[here + 1] = to_u32(f.l_row.len());
        self.follow[here] = f.l_ptr[here + 1];
        self.take_note(here, row as usize, f);
        self.prune(row, k, f);
        Ok(())
    }

    /// Row place of the pivot for column `k`, or `None` if all candidates are
    /// zero (or so close to it that they have no inverse).
    fn choose_pivot(&self, k: u32, tol: f64, f: &Columns<T>) -> Option<u32> {
        // Small rows make small entries as good as large ones. Zero means that the
        // entry cannot be used at all.
        let rating = |i: u32| {
            let x = self.x[i as usize];
            if usable(T::ONE / x) { x.magnitude() / self.row_size[i as usize].min(1.0) } else { 0.0 }
        };
        let (mut top, mut best) = (0.0, 0.0);
        for &i in &self.below {
            top = f64::max(top, self.x[i as usize].magnitude());
            best = f64::max(best, rating(i));
        }
        if best == 0.0 {
            return None;
        }
        if self.mark[k as usize] == k && f.pivot_of[k as usize] == NONE {
            let diagonal = rating(k);
            if diagonal > 0.0 && diagonal >= tol * top {
                return Some(k);
            }
        }
        // Rows of similar rating are equally safe, but not equally cheap. A short
        // one is likely to cause less fill.
        let similar = f64::max(0.1, tol) * best;
        let good = self.below.iter().map(|&i| (i, rating(i))).filter(|&(_, rating)| rating >= similar);
        let len = |i: u32| self.row_len[i as usize];
        good.min_by(|a, b| len(a.0).cmp(&len(b.0)).then(b.1.total_cmp(&a.1))).map(|(i, _)| i)
    }

    /// Find everything that an entry in row place `from` leads to.
    fn search(&mut self, from: u32, k: u32, f: &Columns<T>) {
        self.mark[from as usize] = k;
        let t = f.pivot_of[from as usize];
        if t == NONE {
            self.below.push(from);
            return;
        }
        self.path.push(t);
        self.cursor[t as usize] = f.l_ptr[t as usize];
        while let Some(&t) = self.path.last() {
            let t = t as usize;
            let mut deeper = false;
            while self.cursor[t] < self.follow[t] && !deeper {
                let i = f.l_row[self.cursor[t] as usize] as usize;
                self.cursor[t] += 1;
                if self.mark[i] != k {
                    self.mark[i] = k;
                    let next = f.pivot_of[i];
                    if next == NONE {
                        self.below.push(i as u32);
                    } else {
                        self.path.push(next);
                        self.cursor[next as usize] = f.l_ptr[next as usize];
                        deeper = true;
                    }
                }
            }
            if !deeper {
                self.path.pop();
                self.updates.push(t as u32);
            }
        }
    }

    /// Let `t` be a column that updates column `k` and also contains the row
    /// that just became pivot `k`. Its rows without a pivot are now in column
    /// `k` as well, so later searches find them there and need not look at them
    /// in `t`.
    fn prune(&mut self, row: u32, k: u32, f: &mut Columns<T>) {
        for q in f.u_col(k as usize) {
            let t = f.u_row[q] as usize;
            let l = f.l_col(t);
            if self.pruned[t] || !f.l_row[l.clone()].contains(&row) {
                continue;
            }
            let mut to = l.start;
            for q in l {
                if f.pivot_of[f.l_row[q] as usize] != NONE {
                    f.l_row.swap(to, q);
                    f.l_val.swap(to, q);
                    to += 1;
                }
            }
            self.follow[t] = to as u32;
            self.pruned[t] = true;
        }
    }
}

/// The larger of two numbers. Unlike `f64::max` this keeps what is not a number.
pub fn larger(a: f64, b: f64) -> f64 {
    if a.is_nan() || b <= a { a } else { b }
}

/// Largest magnitude in a list, zero if it is empty.
pub fn largest<T: Scalar>(values: &[T]) -> f64 {
    values.iter().fold(0.0, |m, v| f64::max(m, v.magnitude()))
}

/// Whether the inverse of a pivot is an ordinary number. It is not if the pivot
/// is zero, almost zero, infinite or not a number.
#[inline(always)]
pub fn usable<T: Scalar>(inverse: T) -> bool {
    let m = inverse.magnitude();
    m > 0.0 && m < f64::INFINITY
}

/// Positions are stored in 32 bits to keep the index lists short.
pub fn to_u32(len: usize) -> u32 {
    u32::try_from(len).expect("the factors have more than 2^32 entries")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Eliminate a matrix given by rows and return the row of the first pivot.
    fn first_pivot(rows: &[[f64; 4]; 4]) -> Result<u32, Halt> {
        first_pivot_with(1e-3, rows)
    }

    fn first_pivot_with(tol: f64, rows: &[[f64; 4]; 4]) -> Result<u32, Halt> {
        let at = |i: u32, j: u32| rows[i as usize][j as usize];
        let entries: Vec<(u32, u32)> = (0..16).map(|k| (k / 4, k % 4)).filter(|&(i, j)| at(i, j) != 0.0).collect();
        let (pattern, slot) = Pattern::from_entries(4, &entries);
        let mut values = vec![0.0; pattern.nnz()];
        entries.iter().zip(slot).for_each(|(&(i, j), s)| values[s as usize] = at(i, j));
        let order = Order::new((0..4).collect(), (0..4).collect());
        let mut f = Columns::default();
        f.clear(4);
        let matrix = Arranged { pattern: &pattern, values: &values, order: &order, stages: &[0, 4] };
        Pivoting::default().choose(matrix, tol, f64::INFINITY, &mut f).map(|()| f.row_at[0])
    }

    #[test]
    fn the_diagonal_is_kept_if_it_is_large_enough() {
        let others = [[1.0, 5.0, 0.0, 0.0], [0.5, 0.0, 5.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let matrix = |diagonal| [[diagonal, 1.0, 1.0, 0.0], others[0], others[1], others[2]];
        assert_eq!(first_pivot(&matrix(1.1e-3)), Ok(0));
        assert_eq!(first_pivot(&matrix(-1.1e-3)), Ok(0));
        assert_eq!(first_pivot(&matrix(0.9e-4)), Ok(1));
        assert_eq!(first_pivot(&matrix(0.0)), Ok(1));
    }

    /// Row 0 is a hundredth of what is usual in its columns, so multiples of it
    /// that are a hundred times larger do no more harm than usual.
    #[test]
    fn a_small_diagonal_is_kept_if_its_row_is_small() {
        let others = [[1.0, 5.0, 0.0, 0.0], [0.5, 0.0, 5.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let matrix = |diagonal| [[diagonal, 0.05, 0.05, 0.0], others[0], others[1], others[2]];
        assert_eq!(first_pivot(&matrix(1.1e-5)), Ok(0));
        assert_eq!(first_pivot(&matrix(0.9e-5)), Ok(1));
    }

    #[test]
    fn a_short_row_is_preferred_among_similar_ones() {
        let matrix = |short| [[0.0, 1.0, 0.0, 0.0], [1.0, 5.0, 1.0, 1.0], [short, 0.0, 5.0, 0.0], [0.0, 1.0, 0.0, 1.0]];
        assert_eq!(first_pivot(&matrix(0.11)), Ok(2));
        assert_eq!(first_pivot(&matrix(0.09)), Ok(1));
        assert_eq!(first_pivot(&matrix(20.0)), Ok(2));
        // A strict tolerance holds for this choice as well.
        assert_eq!(first_pivot_with(0.5, &matrix(0.51)), Ok(2));
        assert_eq!(first_pivot_with(0.5, &matrix(0.49)), Ok(1));
        let mut equal = matrix(1.0);
        equal[1] = [2.0, 5.0, 0.0, 0.0];
        assert_eq!(first_pivot(&equal), Ok(1));
    }

    type Search<'a> = &'a dyn Fn(&mut Pivoting<f64>, Arranged<f64>, &mut Columns<f64>) -> Result<(), Halt>;

    /// Search a matrix, given entry by entry, in its natural order.
    fn search(n: usize, entries: &[(u32, u32, f64)], how: Search) -> (Result<(), Halt>, Columns<f64>) {
        let positions: Vec<(u32, u32)> = entries.iter().map(|&(i, j, _)| (i, j)).collect();
        let (pattern, slot) = Pattern::from_entries(n, &positions);
        let mut values = vec![0.0; pattern.nnz()];
        entries.iter().zip(slot).for_each(|(&(.., x), s)| values[s as usize] = x);
        let order = Order::new((0..n as u32).collect(), (0..n as u32).collect());
        let matrix = Arranged { pattern: &pattern, values: &values, order: &order, stages: &[0, n as u32] };
        let mut f = Columns::default();
        f.clear(n);
        let result = how(&mut Pivoting::default(), matrix, &mut f);
        (result, f)
    }

    /// Row 1 is small in the matrix. Whether it still is when its turn comes depends
    /// on what the first pivot adds to it.
    #[test]
    fn a_row_that_has_become_large_does_not_count_as_small() {
        let limits = Limits { operations: f64::INFINITY, growth: f64::INFINITY };
        let rows = |added| {
            let row_1 = [(1, 0, 1e-3), (1, 1, 1e-4)];
            let others = [(0, 0, 2e-3), (0, 2, added), (2, 0, 1.0), (2, 1, 1.0), (3, 2, 1.0), (3, 3, 1.0)];
            let entries: Vec<_> = row_1.into_iter().chain(others).collect();
            let (result, f) = search(4, &entries, &|p, m, f| p.run(m, 1e-3, 0, limits, f));
            assert_eq!(result, Ok(()));
            [f.row_at[0], f.row_at[1]]
        };
        assert_eq!(rows(1e-3), [0, 1]);
        assert_eq!(rows(1.0), [0, 2]);
    }

    /// Four amplifiers with a gain of 100 in a row, and the last output fed back to
    /// the first input.
    fn chain(feedback: f64) -> Vec<(u32, u32, f64)> {
        let mut entries = vec![(0, 4, feedback), (4, 4, 1.0)];
        entries.extend((0..4).flat_map(|k| [(k, k, 1.0), (k + 1, k, -100.0)]));
        entries
    }

    #[test]
    fn growth_is_limited() {
        let limits = |growth| Limits { operations: f64::INFINITY, growth };
        let run = |growth| search(5, &chain(1.0), &|p, m, f| p.run(m, 1e-3, 0, limits(growth), f));
        let (result, f) = run(f64::INFINITY);
        assert_eq!((result, f.growth, &f.row_at[..]), (Ok(()), 1.0 + 1e8, &[0, 1, 2, 3, 4][..]));
        assert_eq!(run(1.1e8).0, Ok(()));
        assert_eq!(run(0.9e8).0, Err(Halt::Grown));

        let (result, f) = search(5, &chain(1.0), &|p, m, f| p.choose(m, 1e-3, f64::INFINITY, f));
        assert_eq!(result, Ok(()));
        assert!(f.growth < 10.0 && f.row_at != [0, 1, 2, 3, 4], "{}", f.growth);
    }

    /// The same with numbers that grow beyond the range of `f64`.
    #[test]
    fn an_overflow_is_avoided_if_possible() {
        let limits = Limits { operations: f64::INFINITY, growth: f64::INFINITY };
        let (result, _) = search(5, &chain(1e305), &|p, m, f| p.run(m, 1e-3, 0, limits, f));
        assert_eq!(result, Err(Halt::Overflow(2, 4)));
        let (result, f) = search(5, &chain(1e305), &|p, m, f| p.choose(m, 1e-3, f64::INFINITY, f));
        assert_eq!(result, Ok(()));
        assert!(f.growth < 10.0, "{}", f.growth);
    }

    /// In this matrix by Wilkinson every pivot is the largest candidate anyway, but
    /// the last column doubles in every step.
    #[test]
    fn growth_that_nothing_helps_against_is_accepted() {
        let n = 41;
        let below = (0..n).flat_map(|j| (j + 1..n).map(move |i| (i, j, -1.0)));
        let entries: Vec<_> = (0..n - 1).map(|k| (k, k, 1.0)).chain((0..n).map(|k| (k, n - 1, 1.0))).chain(below).collect();
        let (result, f) = search(n as usize, &entries, &|p, m, f| p.choose(m, 1e-3, f64::INFINITY, f));
        assert_eq!((result, f.growth), (Ok(()), 2f64.powi(40)));
    }

    /// One over the smallest numbers is too large to be represented.
    #[test]
    fn a_column_without_a_usable_entry_stops_the_elimination() {
        let matrix = |x| [[1.0, 0.0, 0.0, 0.0], [0.0, x, x, 0.0], [0.0, x, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        assert_eq!(first_pivot(&matrix(1e-310)), Err(Halt::NoPivot(1)));
        assert_eq!(first_pivot(&matrix(1e-300)), Ok(0));
    }
}
