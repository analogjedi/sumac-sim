/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Random matrices for the unit tests.
use crate::{Pattern, Scalar};

/// A small random number generator (xorshift).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9e3779b97f4a7c15) | 1)
    }
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    /// Uniform between 0 and 1.
    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    /// A whole number below `n`, which must not be zero.
    pub fn below(&mut self, n: usize) -> usize {
        ((self.next() >> 20) % n as u64) as usize
    }
}

/// A random matrix with a strong diagonal, which makes any order of elimination
/// accurate. It is a sum of dense patches, each with its own rows and columns, so
/// that the factors contain all kinds of shapes. `one_way` tells whether to leave
/// out everything below the diagonal in the last third of the unknowns, which
/// makes many small blocks.
pub fn random_matrix<T: Scalar>(n: usize, one_way: bool, r: &mut Rng, make: impl Fn(f64, f64) -> T) -> (Pattern, Vec<T>) {
    let mut entries: Vec<(u32, u32)> = (0..n as u32).map(|k| (k, k)).collect();
    for _ in 0..n / 4 {
        let most = if r.unit() < 0.1 { 30 } else { 5 };
        let place = r.below(n);
        let some = |r: &mut Rng| -> Vec<usize> {
            (0..1 + r.below(most)).map(|_| (place + r.below(3 * most)) % n).collect()
        };
        let (rows, cols) = (some(r), some(r));
        for &i in &rows {
            for &j in &cols {
                if !(one_way && i > j && i >= n * 2 / 3) {
                    entries.push((i as u32, j as u32));
                }
            }
        }
    }
    let (p, _) = Pattern::from_entries(n, &entries);
    let mut a: Vec<T> = (0..p.nnz()).map(|_| make(r.unit() - 0.5, r.unit() - 0.5)).collect();
    for c in 0..n {
        for e in p.col(c) {
            if p.row_idx()[e] == c as u32 {
                a[e] = make(p.col(c).len() as f64 * (0.5 + r.unit()), r.unit());
            }
        }
    }
    (p, a)
}

/// Largest residual of an equation of `a x = b`, or of the transposed system, each
/// relative to the sum of the magnitudes of the terms in that equation, so that a small
/// unknown counts as much as a large one. Not a number if `x` contains anything that is
/// not. Computed in ordinary precision, so it is wrong by about as many units of rounding
/// as an equation has terms.
pub fn backward_error<T: Scalar>(p: &Pattern, a: &[T], x: &[T], b: &[T], transpose: bool) -> f64 {
    let mut left = b.to_vec();
    let mut size: Vec<f64> = b.iter().map(|b| b.magnitude()).collect();
    for c in 0..p.n() {
        for e in p.col(c) {
            let r = p.row_idx()[e] as usize;
            let (i, j) = if transpose { (c, r) } else { (r, c) };
            left[i] = left[i].sub_mul(a[e], x[j]);
            size[i] += a[e].magnitude() * x[j].magnitude();
        }
    }
    let worse = |m: f64, x: f64| if m.is_nan() || x <= m { m } else { x };
    left.iter().zip(size).map(|(left, size)| if size == 0.0 { 0.0 } else { left.magnitude() / size }).fold(0.0, worse)
}
