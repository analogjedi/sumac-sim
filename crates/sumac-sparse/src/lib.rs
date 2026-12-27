/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Sparse LU factorisation for circuit matrices.
//!
//! # Contract
//!
//! * [`Pattern`] is the fixed position of the nonzeros. Circuits keep one
//!   pattern for a whole analysis while the values change at every iteration.
//! * [`Symbolic::analyze`] does everything that is worth doing once per pattern:
//!   matching, block structure, ordering. It is immutable afterwards and shared
//!   (in an `Arc`) by any number of [`Lu`]s, so Monte Carlo runs and corners pay
//!   for it once. Sample values, when given, only guide its choices; the result
//!   stays valid for any other values.
//! * [`Lu::factor`] picks pivots by value. [`Lu::refactor`] repeats the same
//!   elimination with new values and the old pivots. It is several times
//!   cheaper and is what a transient analysis calls nearly always. It checks
//!   every pivot, and where one has become unsafe it chooses new pivots from
//!   that column on. If that made the factors much larger or less accurate, it
//!   chooses all pivots anew.
//! * [`Lu::solve`] and [`Lu::solve_transpose`] return a solution `x` that satisfies
//!   every equation up to rounding, or say that they cannot. Precisely, no residual
//!   `|b - A x|` of an equation is larger than [`Lu::LIMIT`], 256 times the unit of
//!   rounding 2^-53 or 2.8e-14, times the sum of the magnitudes of the terms in that
//!   equation, `|A| |x| + |b|`. That is the componentwise backward error of Oettli and
//!   Prager. It means that `x` solves exactly a system in which no number differs from
//!   the given ones by more than that fraction, and it does not depend on how
//!   rows and columns are scaled. The promise is the same after `factor` and after
//!   `refactor`. Otherwise the answer is [`Accuracy::Poor`] with the equation
//!   satisfied worst, and `x` contains something that is not a number.
//! * What it takes to keep that promise beyond a solve is counted in
//!   [`Lu::corrections`]: solutions refined, and factorisations from scratch.
//!   [`Lu::work`] counts everything that was done, with the reasons, and
//!   [`Lu::stats`] has the size of the present factors.
//! * A good solution is not always close to the exact one. If the matrix is nearly
//!   singular, small changes of its numbers change the solution a lot, and
//!   [`Lu::condition`] tells.
//! * For complex numbers the magnitudes in this promise are `|re| + |im|`. Measured
//!   with moduli, the limit is 512 times the unit of rounding.
//! * The promise is weaker only where the numbers end. An equation whose terms and
//!   right-hand side add up, after scaling, to less than 2^-960 (1e-289) may miss by
//!   a further 129 times the smallest number 2^-1074 (4.9e-324) for each unit of the
//!   sum of the magnitudes of its scaled entries, and by half the smallest number
//!   where the scaling has rounded its right-hand side. An unknown that is smaller
//!   than 2^-1022 (2.2e-308) once its scaling is taken back may be off by half the
//!   smallest number (the whole of it if complex), which every equation with it sees.
//!   There is no size below which an equation counts as satisfied.
//! * A good solution is finite. One with an unknown beyond the largest number is
//!   refused, and so is one of an equation whose terms, after scaling, add up to more
//!   than the largest number.
//! * `factor`, `refactor` and the solves do not allocate once a first `factor`
//!   has succeeded, unless new pivots create new fill.
//! * Results are deterministic: bit-identical for any number of threads.
//! * Tiny pivots are never silently replaced. Errors name the original row or
//!   column, so the engine can tell the user which circuit node is at fault.
//! * A matrix that is singular but for rounding errors may still be factored. Its
//!   solutions are then huge or arbitrary, or refused.
//!
//! # How it works
//!
//! `analyze` moves large entries to the diagonal, or keeps the diagonal of the
//! circuit where that is cheaper, splits the matrix into blocks that can be
//! solved one after the other, and orders each of them for little fill. `factor`
//! then eliminates column by column and is free to choose other pivots. Once they
//! are known, it lays the same elimination out a second time, as a list of simple
//! steps with fixed addresses. That list is all that `refactor` and the solves
//! have to run through.
//!
//! What decides about the accuracy is how much entries grow on the way, because
//! rounding errors grow with them. Both `factor` and `refactor` therefore compare
//! everything they subtract with the entries of the matrix in the same column.
//!
//! Such comparisons need numbers of similar size. `factor` therefore first multiplies
//! rows and columns by powers of two that make the largest entry of each about 1.
//! `refactor` keeps those factors while they leave every entry within the range of
//! numbers, and fits them anew otherwise. Neither is a guarantee, so every solution
//! is put back into the equations. If one of them is violated, there are more and more
//! expensive remedies: solving for what is missing, setting to zero what rounding has
//! left of unknowns that are zero, choosing all pivots anew, and scaling in two other
//! ways and always taking the largest pivot.

mod accuracy;
mod blocks;
mod lu;
mod matching;
mod ordering;
mod pivoting;
mod plan;
mod scalar;
mod scaling;
mod symbolic;
mod verify;
#[cfg(test)]
mod testing;

pub use accuracy::Accuracy;
pub use lu::{Corrections, Lu, Stats, Work};
pub use scalar::Scalar;
pub use symbolic::Symbolic;
use std::fmt;

/// Compressed-column positions of the nonzeros of an `n` by `n` matrix. Row
/// indices are strictly increasing within each column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pattern {
    n: usize,
    col_ptr: Vec<u32>,
    row_idx: Vec<u32>,
}

impl Pattern {
    /// The unknowns in groups that can only be found together, each after those that it depends
    /// on, and each unknown as `(row, column)` with an equation that can decide about it. An
    /// unknown that is a group by itself has only one such equation. `None` if the matrix is
    /// singular whatever its values are.
    pub fn groups(&self) -> Option<Vec<Vec<(u32, u32)>>> {
        let m = matching::diagonal_first(self, None);
        m.is_complete().then(|| {
            let b = blocks::split(self, &m.col_of);
            let pair = |&c: &u32| (m.row_of[c as usize], c);
            b.block_ptr.windows(2).rev().map(|w| b.cols[w[0] as usize..w[1] as usize].iter().map(pair).collect()).collect()
        })
    }

    /// Build from `(row, column)` positions in any order; repeats collapse to
    /// one entry. Returns the pattern and, for each input position, the index
    /// of its value.
    pub fn from_entries(n: usize, entries: &[(u32, u32)]) -> (Pattern, Vec<u32>) {
        let mut count = vec![0u32; n + 1];
        for &(r, c) in entries {
            assert!((r as usize) < n && (c as usize) < n, "entry ({r}, {c}) outside a {n} x {n} matrix");
            count[c as usize + 1] += 1;
        }
        for c in 0..n {
            count[c + 1] += count[c];
        }
        let mut next = count.clone();
        let mut order = vec![0u32; entries.len()];
        for (k, &(_, c)) in entries.iter().enumerate() {
            order[next[c as usize] as usize] = k as u32;
            next[c as usize] += 1;
        }
        let mut slot = vec![0u32; entries.len()];
        let mut col_ptr = vec![0u32; n + 1];
        let mut row_idx: Vec<u32> = Vec::with_capacity(entries.len());
        for c in 0..n {
            let col = &mut order[count[c] as usize..count[c + 1] as usize];
            col.sort_unstable_by_key(|&k| (entries[k as usize].0, k));
            let start = row_idx.len();
            for &k in col.iter() {
                let r = entries[k as usize].0;
                if row_idx.len() == start || *row_idx.last().unwrap() != r {
                    row_idx.push(r);
                }
                slot[k as usize] = row_idx.len() as u32 - 1;
            }
            col_ptr[c + 1] = row_idx.len() as u32;
        }
        (Pattern { n, col_ptr, row_idx }, slot)
    }

    pub fn n(&self) -> usize {
        self.n
    }
    pub fn nnz(&self) -> usize {
        self.row_idx.len()
    }
    pub fn col_ptr(&self) -> &[u32] {
        &self.col_ptr
    }
    pub fn row_idx(&self) -> &[u32] {
        &self.row_idx
    }
    /// Value indices of column `c`.
    pub fn col(&self, c: usize) -> std::ops::Range<usize> {
        self.col_ptr[c] as usize..self.col_ptr[c + 1] as usize
    }
    /// Report the first value that is infinite or not a number.
    fn check_finite<T: Scalar>(&self, values: &[T]) -> Result<(), Error> {
        assert_eq!(values.len(), self.nnz());
        match values.iter().position(|v| !v.magnitude().is_finite()) {
            None => Ok(()),
            Some(e) => {
                let col = self.col_ptr.partition_point(|&start| start as usize <= e) - 1;
                Err(Error::NotFinite { row: self.row_idx[e], col: col as u32 })
            }
        }
    }
}

/// Settings for [`Symbolic::analyze`].
#[derive(Clone, Debug)]
pub struct Settings {
    /// Keep the diagonal as pivot if it is at least this fraction of the
    /// largest candidate in its column. (It may be smaller if the rest of its row
    /// is small as well, because then it does no harm. It must be larger if entries
    /// would otherwise grow to more than a million times what their columns have in
    /// the matrix, as they can in a chain of amplifiers.)
    pub pivot_tol: f64,
    /// `refactor` chooses new pivots when an old one falls below this fraction of
    /// the largest entry in its column. Must be well below `pivot_tol`, or
    /// borderline pivots are replaced over and over. (More precisely, a pivot has to
    /// go if it makes entries grow by a factor of one over `repivot_tol`, and ten
    /// times more than when the pivots were chosen. Again, small rows and chains of
    /// amplifiers make the difference.) 0 turns this check off: `refactor` then
    /// keeps every pivot that has an inverse, and its results can be arbitrarily
    /// wrong.
    pub repivot_tol: f64,
    /// Threads for the numeric phase. 1 means none are started. At present all
    /// work is done by the calling thread, whatever the number.
    pub threads: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { pivot_tol: 1e-3, repivot_tol: 1e-5, threads: 1 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// No assignment of rows to columns avoids a zero pivot, whatever the
    /// values. Lists the original columns and rows left unmatched.
    StructurallySingular { cols: Vec<u32>, rows: Vec<u32> },
    /// Every candidate pivot for this original column was zero, or so close to
    /// zero that one over it is too large a number.
    Singular { col: u32 },
    /// The value at this original position is infinite or not a number, which
    /// points at a device model rather than at the circuit's structure. If the
    /// matrix itself is all right, its values are so large that the elimination
    /// overflowed there.
    NotFinite { row: u32, col: u32 },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::StructurallySingular { cols, .. } => {
                write!(f, "matrix is structurally singular ({} unmatched columns)", cols.len())
            }
            Error::Singular { col } => write!(f, "no usable pivot in column {col}"),
            Error::NotFinite { row, col } => write!(f, "invalid value at row {row}, column {col}"),
        }
    }
}
impl std::error::Error for Error {}

/// What [`Lu::refactor`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refactored {
    /// All old pivots were still good.
    Reused,
    /// New pivots were chosen from some column on, or for all columns.
    Repivoted,
}

/// Empty `v` and make sure that it has room for `len` elements. If its memory is
/// not enough, reserve twice as much as needed: with other pivots the lists have
/// other lengths, and those should fit without asking again. What is reserved
/// but not used costs address space, not memory.
fn make_room<T>(v: &mut Vec<T>, len: usize) {
    v.clear();
    if v.capacity() < len {
        v.reserve_exact(2 * len);
    }
}

/// Make `v` a list of `len` copies of `value`, keeping its memory if possible.
fn reset<T: Copy>(v: &mut Vec<T>, len: usize, value: T) {
    make_room(v, len);
    v.resize(len, value);
}
