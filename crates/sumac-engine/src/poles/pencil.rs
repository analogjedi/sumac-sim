/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The natural frequencies of `G + s C` for dense matrices: every finite `s` at which it is singular.
//!
//! Most circuits have fewer of them than unknowns. An unknown without a derivative is eliminated, and
//! where a voltage source holds a node with a capacitance the one behind it goes with it. What is
//! left of `C` can then be inverted. The same with the two matrices in each other's place takes out
//! what does not move at all, `s = 0`.
//!
//! Whether something is left of a sum, or nothing but its rounding, decides about a natural frequency
//! here. So every number carries a bound on what it may be off, and one that is not larger than that is
//! zero. No tolerance is needed that would depend on the units of the circuit.

use sumac_num::math::fma;
use sumac_num::{eigen, C64};

/// A number is something if it is above so many times its bound. The bounds are for the worst case,
/// which does not happen.
const SURE: f64 = 4.0;
/// Bounds do not know that two numbers are off by the same, and may be far too wide after many steps.
/// So what is above this, where the largest entries are about one, is something in any case.
const NOTHING: f64 = 1e-12;
/// What an entry may be off, in units of itself.
const ROUNDING: f64 = 0.5 * f64::EPSILON;
/// Where the fastest and the slowest differ by more than this factor, the slow ones are taken from the
/// inverse matrix, where they are the large ones. Below it 1e-8 of each is lost, and
/// [`crate::rest::Around`] finds it again.
const WIDE: f64 = 1e8;

/// A number with twice the digits: a sum of two, the second below the last place of the first. In a
/// circuit 5 S beside 1e-7 S on one node are nothing unusual, and what the elimination takes from the
/// digits of the small one could not be found again.
#[derive(Clone, Copy, Default)]
struct Long(f64, f64);

impl Long {
    /// `self - f x`. The error of a sum and of a product as D. E. Knuth and T. J. Dekker have them.
    #[inline(always)]
    fn less(self, f: Long, x: Long) -> Long {
        let p = f.0 * x.0;
        let lost = fma(f.0, x.0, -p) + fma(f.0, x.1, f.1 * x.0);
        let sum = self.0 - p;
        let part = sum - self.0;
        let low = (self.0 - (sum - part)) - (p + part) + (self.1 - lost);
        let high = sum + low;
        Long(high, low - (high - sum))
    }
    fn over(self, x: Long) -> Long {
        let q = self.0 / x.0;
        let rest = self.less(Long(q, 0.0), x);
        let low = rest.0 / x.0;
        let high = q + low;
        Long(high, low - (high - q))
    }
}

/// A dense matrix, row by row, with a bound for each number on what it may be off. The entries come
/// with one, and the arithmetic adds nothing that would count.
#[derive(Clone)]
pub(super) struct Dense {
    n: usize,
    a: Vec<Long>,
    e: Vec<f64>,
}

impl Dense {
    pub fn zero(n: usize) -> Dense {
        Dense { n, a: vec![Long::default(); n * n], e: vec![0.0; n * n] }
    }
    /// An entry that is itself a sum: it may be off by its last place.
    pub fn set(&mut self, row: usize, col: usize, value: f64) {
        let k = row * self.n + col;
        (self.a[k], self.e[k]) = (Long(value, 0.0), (ROUNDING * value) * (ROUNDING * value));
    }
    fn at(&self, row: usize, col: usize) -> f64 {
        self.a[row * self.n + col].0
    }
    fn long(&self, row: usize, col: usize) -> Long {
        self.a[row * self.n + col]
    }
    fn scale(&mut self, row: usize, col: usize, by: f64) {
        let k = row * self.n + col;
        self.a[k].0 *= by;
        self.a[k].1 *= by;
        self.e[k] *= by * by;
    }
    fn swap_rows(&mut self, i: usize, j: usize) {
        if i != j {
            for k in 0..self.n {
                self.a.swap(i * self.n + k, j * self.n + k);
                self.e.swap(i * self.n + k, j * self.n + k);
            }
        }
    }
    fn swap_columns(&mut self, i: usize, j: usize) {
        if i != j {
            for k in 0..self.n {
                self.a.swap(k * self.n + i, k * self.n + j);
                self.e.swap(k * self.n + i, k * self.n + j);
            }
        }
    }
    /// `row i -= f row k` in these columns, where `f` is off by at most `off`.
    fn subtract_row(&mut self, i: usize, k: usize, (f, off): (Long, f64), columns: std::ops::Range<usize>) {
        let n = self.n;
        let part = |r: usize| r * n + columns.start..r * n + columns.end;
        let (from, to) = (part(k), part(i));
        let (a, ak) = two(&mut self.a, to.clone(), from.clone());
        let (e, ek) = two(&mut self.e, to, from);
        for (((a, e), &b), &eb) in a.iter_mut().zip(e).zip(ak).zip(ek) {
            (*a, *e) = less((*a, *e), (f, off), (b, eb));
        }
    }
    /// The largest entry of a part, and whether it is certain to be something. One that is certain
    /// comes before a larger one that is not. Nothing if there is not even an uncertain one.
    fn pivot(&self, rows: std::ops::Range<usize>, columns: std::ops::Range<usize>) -> Option<(usize, usize, bool)> {
        let mut best = (0.0, None);
        let mut other = (0.0, None);
        for i in rows {
            for j in columns.clone() {
                let size = self.at(i, j).abs();
                if size > best.0 && size * size > SURE * SURE * self.e[i * self.n + j] {
                    best = (size, Some((i, j, true)));
                } else if size > other.0 {
                    other = (size, Some((i, j, false)));
                }
            }
        }
        best.1.or(other.1)
    }
    /// The quotient of two entries, and how far it may be off.
    fn quotient(&self, (i, j): (usize, usize), (k, l): (usize, usize)) -> (Long, f64) {
        let (x, y) = (i * self.n + j, k * self.n + l);
        let q = self.a[x].over(self.a[y]);
        (q, (self.e[x] + q.0 * q.0 * self.e[y]) / (self.a[y].0 * self.a[y].0))
    }
}

/// `a - f b`, each with its bound.
#[inline(always)]
fn less((a, e): (Long, f64), (f, off): (Long, f64), (b, eb): (Long, f64)) -> (Long, f64) {
    (a.less(f, b), fma(f.0 * f.0, eb, fma(off, b.0 * b.0, e)))
}

/// The part of `x` to change and the part to read, which do not overlap.
fn two<T>(x: &mut [T], change: std::ops::Range<usize>, read: std::ops::Range<usize>) -> (&mut [T], &[T]) {
    if change.start < read.start {
        let (a, b) = x.split_at_mut(read.start);
        (&mut a[change], &b[..read.end - read.start])
    } else {
        let (a, b) = x.split_at_mut(change.start);
        (&mut b[..change.end - change.start], &a[read])
    }
}

/// Why there is no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Trouble {
    /// `G + s C` is singular whatever `s` is.
    Singular,
    /// The iteration for the eigenvalues did not end.
    Endless,
}

/// The pair of matrices, of which only the leading `m` rows and columns are still there.
struct Pencil {
    g: Dense,
    c: Dense,
    m: usize,
    /// A row without derivatives had nothing that is certainly there.
    doubtful: bool,
}

/// A power of two near `x`.
fn power(x: f64) -> f64 {
    let e = (x.to_bits() >> 52) as i64 & 0x7ff;
    f64::from_bits(((e.clamp(1, 2046)) as u64) << 52)
}

impl Pencil {
    /// Scales rows, columns and `s` by powers of two until the largest entries of all are about one:
    /// volts and amperes, farads and siemens can then be compared. Returns the unit of `s`.
    fn balance(&mut self) -> f64 {
        /// Sweeps over rows and columns. The numbers of a circuit settle in three or four.
        const SWEEPS: usize = 8;
        let m = self.m;
        let largest = |d: &Dense| (0..m).flat_map(|i| (0..m).map(move |j| (i, j))).fold(0.0, |s: f64, (i, j)| s.max(d.at(i, j).abs()));
        let (g, c) = (largest(&self.g), largest(&self.c));
        if g == 0.0 || c == 0.0 {
            return 1.0;
        }
        let unit = power(g / c);
        let entry = |p: &Pencil, i: usize, j: usize| p.g.at(i, j).abs().max(p.c.at(i, j).abs());
        for i in 0..m {
            (0..m).for_each(|j| self.c.scale(i, j, unit));
        }
        for _ in 0..SWEEPS {
            let mut still = true;
            for rows in [true, false] {
                for i in 0..m {
                    let place = |k: usize| if rows { (i, k) } else { (k, i) };
                    let of = |j: usize| entry(self, place(j).0, place(j).1);
                    let (most, least) = (0..m).map(of).filter(|v| *v > 0.0).fold((0.0_f64, f64::INFINITY), |(a, b), v| (a.max(v), b.min(v)));
                    if most == 0.0 {
                        continue;
                    }
                    // Halfway between the largest and the smallest.
                    let by = power(1.0 / (most.sqrt() * least.sqrt()));
                    if by != 1.0 {
                        still = false;
                        for j in 0..m {
                            let (r, c) = place(j);
                            self.g.scale(r, c, by);
                            self.c.scale(r, c, by);
                        }
                    }
                }
            }
            if still {
                break;
            }
        }
        unit
    }

    /// Eliminates until what is left of `C` has full rank. Returns how many unknowns went.
    fn compress(&mut self) -> Result<usize, Trouble> {
        let before = self.m;
        loop {
            let rank = self.triangle();
            if rank == self.m {
                return Ok(before - self.m);
            }
            self.eliminate(rank)?;
        }
    }

    /// Row operations, on both matrices, that leave `C` upper triangular with zeros below its rank,
    /// which is returned. Columns change places.
    fn triangle(&mut self) -> usize {
        let m = self.m;
        for k in 0..m {
            let is_something = |p: &(usize, usize, bool)| p.2 || self.c.at(p.0, p.1).abs() > NOTHING;
            let Some((row, col, _)) = self.c.pivot(k..m, k..m).filter(is_something) else {
                (k..m).for_each(|i| (k..m).for_each(|j| self.c.set(i, j, 0.0)));
                return k;
            };
            self.c.swap_rows(k, row);
            self.g.swap_rows(k, row);
            self.c.swap_columns(k, col);
            self.g.swap_columns(k, col);
            for i in k + 1..m {
                if self.c.at(i, k) != 0.0 {
                    let f = self.c.quotient((i, k), (k, k));
                    self.c.subtract_row(i, k, f, k + 1..m);
                    self.g.subtract_row(i, k, f, 0..m);
                }
                let zero = i * self.c.n + k;
                (self.c.a[zero], self.c.e[zero]) = (Long::default(), 0.0);
            }
        }
        m
    }

    /// The rows from `rank` on have no derivatives: each gives one unknown by the others, which is put
    /// into all other rows. Both the row and the unknown go.
    fn eliminate(&mut self, rank: usize) -> Result<(), Trouble> {
        for _ in rank..self.m {
            let last = self.m - 1;
            let Some((row, col, certain)) = self.g.pivot(rank..self.m, 0..self.m) else { return Err(Trouble::Singular) };
            self.doubtful |= !certain;
            for d in [&mut self.g, &mut self.c] {
                d.swap_rows(row, last);
                d.swap_columns(col, last);
            }
            // The unknown is taken out of every row by the row that gives it. That row has nothing in
            // `C`, but the unknown has: a column operation takes that out, and it needs no other
            // change of `G`, whose row has nothing left but the pivot.
            for i in 0..last {
                if self.g.at(i, last) != 0.0 {
                    let f = self.g.quotient((i, last), (last, last));
                    self.g.subtract_row(i, last, f, 0..last);
                }
            }
            for j in 0..last {
                if self.g.at(last, j) == 0.0 {
                    continue;
                }
                let f = self.g.quotient((last, j), (last, last));
                for i in 0..rank.min(last) {
                    let from = i * self.c.n + last;
                    if self.c.a[from].0 != 0.0 {
                        let (k, by) = (i * self.c.n + j, (self.c.a[from], self.c.e[from]));
                        (self.c.a[k], self.c.e[k]) = less((self.c.a[k], self.c.e[k]), f, by);
                    }
                }
            }
            self.m = last;
        }
        Ok(())
    }

    /// A matrix with the eigenvalues of `-C^-1 G`, for a `C` that [`Pencil::triangle`] has made
    /// triangular.
    ///
    /// It is `-G C^-1`. The other one has the inverse of the smallest pivot in every entry where two
    /// large capacitances share a node with a small one, and everything slow is a small difference
    /// there. Here that inverse stays in one column. The fastest comes first, as the iteration for the
    /// eigenvalues needs it to keep the digits of the slow ones.
    fn solved(&self) -> Vec<f64> {
        let (m, n) = (self.m, self.g.n);
        let mut a = vec![0.0; m * m];
        let mut row = vec![Long::default(); m];
        for i in 0..m {
            row.copy_from_slice(&self.g.a[i * n..i * n + m]);
            for j in 0..m {
                row[j] = row[j].over(self.c.long(j, j));
                let f = row[j];
                if f.0 != 0.0 {
                    let pivot = &self.c.a[j * n + j + 1..j * n + m];
                    row[j + 1..].iter_mut().zip(pivot).for_each(|(a, b)| *a = a.less(f, *b));
                }
            }
            let to = &mut a[(m - 1 - i) * m..(m - i) * m];
            to.iter_mut().rev().zip(&row).for_each(|(to, from)| *to = -from.0);
        }
        a
    }
}

/// All finite `s` at which `G + s C` is singular, each as often as it counts, the slowest first and
/// conjugate pairs side by side. They are good places to look for the exact ones. What does not move is
/// exactly zero. With them comes whether the matrices may be singular at any other `s` as well.
pub(super) fn natural_frequencies(g: Dense, c: Dense) -> Result<(Vec<C64>, bool), Trouble> {
    let n = g.n;
    let mut p = Pencil { g, c, m: n, doubtful: false };
    let unit = p.balance();
    p.compress()?;
    let rank = p.m;
    // In each other's place: what has no level goes, and with it what depends on nothing else.
    std::mem::swap(&mut p.g, &mut p.c);
    let still = p.compress()?;
    let m = p.m;
    debug_assert_eq!(rank, m + still);
    let mut found = vec![C64::ZERO; still];
    if m == 0 {
        return Ok((found, p.doubtful));
    }
    // The slow ones are the large ones of this matrix, which has their inverses.
    let sort = |all: &mut Vec<C64>| all.sort_by(|a, b| a.abs().total_cmp(&b.abs()));
    let mut slow = eigen::eigenvalues(&mut p.solved(), m).ok_or(Trouble::Endless)?;
    slow.iter_mut().for_each(|s| *s = C64::ONE / *s);
    sort(&mut slow);
    let (least, most) = (slow[0].abs(), slow[m - 1].abs());
    if !(most <= WIDE * least) {
        std::mem::swap(&mut p.g, &mut p.c);
        // Its rank is known; what the bounds may say after all these operations does not count.
        if p.triangle() == m {
            let mut fast = eigen::eigenvalues(&mut p.solved(), m).ok_or(Trouble::Endless)?;
            sort(&mut fast);
            let middle = least.sqrt() * fast[m - 1].abs().sqrt();
            let mut from = fast.iter().position(|s| s.abs() > middle).unwrap_or(m);
            // Both of a pair, from the same matrix.
            if from > 0 && from < m && slow[from - 1].im != 0.0 && slow[..from].iter().filter(|s| s.im != 0.0).count() % 2 == 1 {
                from -= 1;
            }
            slow.truncate(from);
            slow.extend_from_slice(&fast[from..]);
        }
    }
    found.extend(slow.into_iter().map(|s| s * unit));
    Ok((found, p.doubtful))
}
