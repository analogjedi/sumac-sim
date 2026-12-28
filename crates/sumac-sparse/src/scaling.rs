/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Factors for rows and columns that make entries comparable.
//!
//! Elimination picks its pivots by size, and size means nothing between a row in
//! amperes and one in volts. Multiplying rows and columns by powers of two
//! changes no digit of any number, so the only effect of a scaling is on which
//! pivots are chosen and on what counts as having grown.

use crate::{matching, reset, Pattern, Scalar};
use sumac_num::real;

/// Largest exponent of a factor. The product of two still is an ordinary number.
const LARGEST: i64 = 500;

/// Exponent of a number, rounded down. The smallest ones all count as 2^-1023. For
/// zero there is none.
fn exponent(x: f64) -> Option<i64> {
    (x != 0.0).then(|| (x.to_bits() >> 52 & 0x7ff) as i64 - 1023)
}

fn power(exponent: i64) -> f64 {
    f64::from_bits(((exponent.clamp(-LARGEST, LARGEST) + 1023) as u64) << 52)
}

#[derive(Clone)]
pub struct Scaling {
    pub row: Vec<f64>,
    pub col: Vec<f64>,
    /// Product of the two for each entry of the matrix.
    entry: Vec<f64>,
    /// How many entries of the very matrix that these factors were fitted to they make
    /// too small to keep their digits. Fitting them again cannot help those.
    lost: usize,
}

/// Whether a magnitude is finite and not below the smallest number that has all its
/// digits. The bits of numbers that are not negative are in the order of the numbers,
/// so one comparison of the bits does for the two of the numbers. It is made for every
/// entry of every matrix.
#[inline(always)]
fn is_ordinary(size: f64) -> bool {
    let (smallest, infinite) = (f64::MIN_POSITIVE.to_bits(), f64::INFINITY.to_bits());
    size.to_bits().wrapping_sub(smallest) < infinite - smallest
}

/// Whether multiplying `value` by `scale` has taken digits from it, or all of it.
fn is_lost<T: Scalar>(value: T, scale: f64) -> bool {
    scale < 1.0 && value != T::ZERO && value.times(scale).magnitude() < f64::MIN_POSITIVE
}

impl Scaling {
    /// No scaling, but with the memory for one.
    pub fn new(p: &Pattern) -> Self {
        Scaling { row: vec![1.0; p.n()], col: vec![1.0; p.n()], entry: vec![1.0; p.nnz()], lost: 0 }
    }

    /// Bring the largest entry of each row, then of each column, to between 1 and
    /// 2. `col` is what to multiply the columns with before looking at the rows, if
    /// anything.
    pub fn fit<T: Scalar>(&mut self, p: &Pattern, values: &[T], col: Option<&[f64]>) {
        assert_eq!(values.len(), p.nnz());
        reset(&mut self.row, p.n(), f64::NEG_INFINITY);
        reset(&mut self.col, p.n(), 1.0);
        if let Some(col) = col {
            self.col.copy_from_slice(col);
        }
        // All of this is done with exponents, since products could be too large or small.
        // Until its factor is known, `row` holds the largest exponent in the row.
        let known = |e: usize| exponent(values[e].magnitude());
        for (c, scale) in self.col.iter().enumerate() {
            let scale = exponent(*scale).unwrap();
            for e in p.col(c) {
                if let Some(size) = known(e) {
                    let top = &mut self.row[p.row_idx()[e] as usize];
                    *top = f64::max(*top, (size + scale) as f64);
                }
            }
        }
        // There is nothing to scale where all entries are zero.
        self.row.iter_mut().for_each(|top| *top = if top.is_finite() { power(-*top as i64) } else { 1.0 });
        reset(&mut self.entry, p.nnz(), 0.0);
        self.lost = 0;
        for (c, scale) in self.col.iter_mut().enumerate() {
            let row = |e: usize| self.row[p.row_idx()[e] as usize];
            let top = p.col(c).filter_map(|e| Some(known(e)? + exponent(row(e)).unwrap())).max();
            *scale = top.map_or(*scale, |top| power(-top));
            for e in p.col(c) {
                self.entry[e] = row(e) * *scale;
                self.lost += is_lost(values[e], self.entry[e]) as usize;
            }
        }
    }

    /// The same, but first bring the average exponent of each row and column to
    /// zero, going back and forth between the two. Where that ends depends hardly at
    /// all on how the matrix was scaled before (Curtis and Reid, IMA J. Appl. Math.
    /// 10, 1972). It is not the first choice because entries that are nearly zero, and
    /// mean nothing, count as much as any other.
    pub fn fit_by_averages<T: Scalar>(&mut self, p: &Pattern, values: &[T]) {
        const ROUNDS: usize = 10;
        let log = |v: &T| real::log2(v.magnitude());
        let logs: Vec<f64> = values.iter().map(log).collect();
        let (mut row, mut col) = (vec![0.0; p.n()], vec![0.0; p.n()]);
        let mut sums = vec![(0.0, 0.0); p.n()];
        for round in 0..2 * ROUNDS {
            let by_row = round % 2 == 0;
            sums.fill((0.0, 0.0));
            for (c, col) in col.iter().enumerate() {
                for e in p.col(c).filter(|&e| logs[e].is_finite()) {
                    let r = p.row_idx()[e] as usize;
                    let (sum, count) = &mut sums[if by_row { r } else { c }];
                    *sum += logs[e] + row[r] + col;
                    *count += 1.0;
                }
            }
            let shifted = if by_row { &mut row } else { &mut col };
            for (x, (sum, count)) in shifted.iter_mut().zip(&sums) {
                *x -= sum / f64::max(*count, 1.0);
            }
        }
        self.fit(p, values, Some(&col.iter().map(|x| power(x.round() as i64)).collect::<Vec<_>>()));
    }

    /// The same, but start from the factors that make the matching with the largest
    /// product of these very values 1, instead of the matching known from the
    /// analysis. They too depend hardly at all on earlier scaling, but take longer to
    /// find.
    pub fn fit_by_matching<T: Scalar>(&mut self, p: &Pattern, values: &[T]) {
        self.fit(p, values, from_matching(p, values).as_deref());
    }

    /// Whether the matrix that these factors were fitted to has entries that they make
    /// too small to keep their digits.
    pub fn rounds(&self) -> bool {
        self.lost > 0
    }

    /// How many entries that is. `apply` accepts no matrix with more.
    pub fn lost(&self) -> usize {
        self.lost
    }

    /// Write the scaled matrix to `out`. Returns whether these factors still suit the
    /// values: whether all of the result is finite, and no more entries than in the
    /// matrix they were fitted to have become too small to keep their digits, or
    /// nothing at all.
    ///
    /// A scaled matrix that has lost entries is another matrix. Its solutions can
    /// satisfy it to the last digit and miss the given equations by any amount.
    pub fn apply<T: Scalar>(&self, values: &[T], out: &mut [T]) -> bool {
        assert!(values.len() == self.entry.len() && out.len() == self.entry.len());
        let mut ordinary = true;
        for ((out, &v), &scale) in out.iter_mut().zip(values).zip(&self.entry) {
            *out = v.times(scale);
            ordinary &= is_ordinary(out.magnitude()) | (v == T::ZERO);
        }
        // What exactly is wrong is left to the rare case that something is.
        ordinary || {
            let finite = out.iter().all(|x| x.magnitude() < f64::INFINITY);
            let lost = values.iter().zip(&self.entry).filter(|(&v, &scale)| is_lost(v, scale)).count();
            finite && lost <= self.lost
        }
    }
    pub fn apply_in_place<T: Scalar>(&self, values: &mut [T]) {
        assert_eq!(values.len(), self.entry.len());
        values.iter_mut().zip(&self.entry).for_each(|(v, &scale)| *v = v.times(scale));
    }
    /// Recover the matrix from what `apply` has made of it, to the last digit.
    /// (Except for entries so much smaller than the others that scaling has rounded
    /// them.)
    pub fn undo<T: Scalar>(&self, scaled: &[T], out: &mut [T]) {
        assert!(scaled.len() == self.entry.len() && out.len() == self.entry.len());
        for ((out, &v), &scale) in out.iter_mut().zip(scaled).zip(&self.entry) {
            *out = v.times(1.0 / scale);
        }
    }
}

/// The column factors that belong to the matching with the largest product, if there
/// is a complete one.
pub fn from_matching<T: Scalar>(p: &Pattern, values: &[T]) -> Option<Vec<f64>> {
    let sizes: Vec<f64> = values.iter().map(|v| v.magnitude()).collect();
    matching::largest_product(p, &sizes).and_then(|(_, logs)| from_logs(&logs))
}

/// Factors from their natural logarithms, rounded to powers of two. A common factor
/// of all columns does not matter, because the rows make up for it, so it is chosen to
/// put them around 1. Nothing if they are too far apart to be represented.
pub fn from_logs(logs: &[f64]) -> Option<Vec<f64>> {
    let exponent = |log: &f64| (log / std::f64::consts::LN_2).round() as i64;
    let low = logs.iter().map(exponent).min().unwrap_or(0);
    let high = logs.iter().map(exponent).max().unwrap_or(0);
    let middle = low + (high - low) / 2;
    (high - low < 2 * LARGEST).then(|| logs.iter().map(|log| power(exponent(log) - middle)).collect())
}
