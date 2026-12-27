/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Putting a solution back into its equations.

use crate::pivoting::{to_u32, Order};
use crate::{reset, Pattern, Scalar};
use sumac_num::math::fma;

/// Largest backward error that a solution may have. The unit is that of rounding,
/// 2^-53.
pub const LIMIT: f64 = 256.0 * (0.5 * f64::EPSILON);

/// Below this size, products and sums lose digits because they come near the smallest
/// number. Such an equation is lifted: its entries and unknowns are multiplied by
/// [`LIFT`] and its right-hand side by the square of that. Then every product is exact.
const SMALL: f64 = power(-960);
const LIFT: f64 = power(600);

/// The smallest number, as it is and in a lifted equation.
const QUANTUM: f64 = f64::from_bits(1);
const LIFTED_QUANTUM: f64 = power(1200 - 1074);

/// What may be missing from a lifted equation beyond the limit, for each unit of the sum
/// of the magnitudes of its entries: 128 times the smallest number, 2^-1074, lifted.
/// Unknowns cannot be finer than the smallest number, and a substitution that ends among
/// such numbers leaves a few of them. This goes by the entries and not by the size of
/// the equation, so an equation that has shrunk under a scaling gets no more of it.
const FLOOR: f64 = 128.0 * LIFTED_QUANTUM;
/// Entries count for the floor up to this sum, so that it cannot overflow.
const CAP: f64 = power(300);

/// A chain of operations ends after this many terms. The rounding errors of a chain
/// grow with its length, and a supply that a million devices are connected to would
/// seem to violate its equation just because of adding up its terms. Longer sums are
/// made of such pieces, and adding those up loses nothing.
const PIECE: usize = 32;

/// So often, the sum to twice the digits is brought back to a number and a small rest.
const RENORM: usize = 1024;

const fn power(exponent: i64) -> f64 {
    f64::from_bits(((1023 + exponent) as u64) << 52)
}

/// Equations with a list of terms each, all scaled and in the order of elimination.
///
/// The argument `extra` of the functions here is what a scaling that has taken digits
/// from entries may hide, as a multiple of the smallest number. It counts as missing
/// from every equation. Nearly always it is zero.
pub trait Equations {
    /// Place of the unknown and index of the matrix entry of each term of equation
    /// `i`.
    fn terms(&self, i: usize) -> impl ExactSizeIterator<Item = (u32, u32)> + Clone;

    /// Write `b - A x` to `missing`. Returns whether `x` is good: whether it satisfies
    /// every equation, as [`verdict`] has it.
    fn residual<T: Scalar>(&self, a: &[T], x: &[T], b: &[T], missing: &mut [T], extra: f64) -> bool {
        let mut good = true;
        for (i, missing) in missing.iter_mut().enumerate() {
            let (left, excess) = verdict(b[i], self.terms(i).map(|(k, e)| (a[e as usize], x[k as usize])), extra);
            *missing = left;
            good &= excess == 0.0;
        }
        good
    }

    /// Write `b - A x` to `missing` as if computed with twice as many digits. What is
    /// missing from a good solution is no more than the rounding errors of an ordinary
    /// sum, and only a better one can tell how to improve such a solution further.
    fn exact_residual<T: Scalar>(&self, a: &[T], x: &[T], b: &[T], missing: &mut [T]) {
        for (i, missing) in missing.iter_mut().enumerate() {
            let mut lost = T::ZERO;
            let add = |left: T, (k, e): (u32, u32)| left.sub_mul_noting(a[e as usize], x[k as usize], &mut lost);
            let left = self.terms(i).fold(b[i], add);
            *missing = left + lost;
        }
    }

    /// The equation that `x` satisfies worst, by place, and its excess: zero if `x` is
    /// good, otherwise a backward error above [`LIMIT`] or not a number.
    fn worst<T: Scalar>(&self, a: &[T], x: &[T], b: &[T], extra: f64) -> (usize, f64) {
        let errors = b.iter().enumerate().map(|(i, &b)| {
            (i, verdict(b, self.terms(i).map(|(k, e)| (a[e as usize], x[k as usize])), extra).1)
        });
        // What is not a number is worse than any other.
        errors.reduce(|a, b| if a.1.is_nan() || b.1 <= a.1 { a } else { b }).unwrap_or((0, 0.0))
    }

    /// Set to zero the unknowns of magnitude up to `floor` in the equations that `x`
    /// does not satisfy. Returns whether there were any.
    fn clear<T: Scalar>(&self, a: &[T], x: &mut [T], b: &[T], floor: f64, extra: f64) -> bool {
        let mut cleared = false;
        for (i, &b) in b.iter().enumerate() {
            let (_, excess) = verdict(b, self.terms(i).map(|(k, e)| (a[e as usize], x[k as usize])), extra);
            if excess != 0.0 {
                for (k, _) in self.terms(i) {
                    let x = &mut x[k as usize];
                    if *x != T::ZERO && x.magnitude() <= floor {
                        *x = T::ZERO;
                        cleared = true;
                    }
                }
            }
        }
        cleared
    }
}

/// What rounding has taken from `sum`, the computed sum of `a` and `b`, exactly
/// (Knuth, The Art of Computer Programming, volume 2, section 4.2.2).
#[inline(always)]
fn two_sum_error<T: Scalar>(a: T, b: T, sum: T) -> T {
    let b_as_added = sum - a;
    (a - (sum - b_as_added)) + (b - b_as_added)
}

/// `b` minus the sum of the products, and the sum of the magnitudes of all terms. The
/// first is wrong by at most 33 units of rounding of the second, or 65 for complex
/// numbers, however many terms there are.
#[inline(always)]
fn compare<T: Scalar>(b: T, mut products: impl ExactSizeIterator<Item = (T, T)>) -> (T, f64) {
    let add = |(left, size): (T, f64), (a, x): (T, T)| (left.sub_mul(a, x), size + a.magnitude() * x.magnitude());
    let start = (b, b.magnitude());
    if products.len() <= PIECE {
        return products.fold(start, add);
    }
    let (mut left, mut size) = products.by_ref().take(PIECE).fold(start, add);
    let mut carry = T::ZERO;
    while products.len() > 0 {
        let piece = products.by_ref().take(PIECE).fold((T::ZERO, 0.0), add);
        let sum = left + piece.0;
        carry = carry + two_sum_error(left, piece.0, sum);
        left = sum;
        size += piece.1;
    }
    (left + carry, size)
}

/// Whether the result of [`compare`] is proof enough. Always true for an infinite size,
/// which the caller has to exclude, and never for one below [`SMALL`].
#[inline(always)]
fn quick<T: Scalar>(left: T, size: f64) -> bool {
    left.magnitude() <= fma(T::FAST, size, -(T::FAST * SMALL))
}

/// Whether the equation says that nothing is nothing, which holds.
#[inline(always)]
fn nothing<T: Scalar>(b: T, left: T, mut products: impl Iterator<Item = (T, T)>, extra: f64) -> bool {
    extra == 0.0 && b == T::ZERO && left == T::ZERO && products.all(|(a, x)| a == T::ZERO || x == T::ZERO)
}

/// The excess of an equation that [`quick`] leaves in doubt, from a residual to twice
/// the digits. `left` and `size` are what [`compare`] has made of it.
#[cold]
#[inline(never)]
fn judge<T: Scalar>(b: T, products: impl Iterator<Item = (T, T)> + Clone, left: T, size: f64, extra: f64) -> f64 {
    if !(left.magnitude() < f64::INFINITY && size < f64::INFINITY) {
        return f64::NAN;
    }
    let lifted = size < SMALL;
    let lift = if lifted { LIFT } else { 1.0 };
    let start = b.times(lift).times(lift);
    let (mut sum, mut lost, mut size) = (start, T::ZERO, start.magnitude());
    let mut count = 0usize;
    for (a, x) in products.clone() {
        // Beside a zero there may be a number too large to be lifted.
        if lifted && (a == T::ZERO || x == T::ZERO) {
            continue;
        }
        let (a, x) = (a.times(lift), x.times(lift));
        sum = sum.sub_mul_noting(a, x, &mut lost);
        size += a.magnitude() * x.magnitude();
        count += 1;
        if count % RENORM == 0 {
            let whole = sum + lost;
            lost = two_sum_error(sum, lost, whole);
            sum = whole;
        }
    }
    let missing = (sum + lost).magnitude() + extra * if lifted { LIFTED_QUANTUM } else { QUANTUM };
    // Summed in one chain, the size can leave the range where it did not in pieces.
    if !(missing < f64::INFINITY && size < f64::INFINITY) {
        return f64::NAN;
    }
    if missing <= T::SLOW * size {
        return 0.0;
    }
    if lifted {
        let entries = products.fold(0.0, |sum: f64, (a, _)| sum + a.magnitude());
        if missing <= T::SLOW * size + FLOOR * f64::min(entries, CAP) {
            return 0.0;
        }
    }
    if size == 0.0 { f64::INFINITY } else { LIMIT / T::SLOW * (missing / size) }
}

/// What is missing from an equation, and its excess: zero if the equation counts as
/// satisfied, otherwise its backward error, which is above [`LIMIT`], or not a number
/// if anything in the equation is not finite.
///
/// The limits that decide are lower than [`LIMIT`] by what the rounding errors of the
/// check itself can hide, so that zero is a proof.
#[inline(always)]
fn verdict<T: Scalar>(b: T, products: impl ExactSizeIterator<Item = (T, T)> + Clone, extra: f64) -> (T, f64) {
    let (left, size) = compare(b, products.clone());
    if (extra == 0.0 && quick(left, size) && size < f64::INFINITY) || nothing(b, left, products.clone(), extra) {
        (left, 0.0)
    } else {
        (left, judge(b, products, left, size, extra))
    }
}

/// The equations of the matrix, made of its rows.
///
/// Those with as many terms as each other stand together: a loop over terms whose number changes
/// from row to row costs a small matrix more than the terms themselves.
#[derive(Default)]
pub struct Rows {
    /// First and last term of each row, by place.
    ranges: Vec<(u32, u32)>,
    terms: Vec<(u32, u32)>,
    /// Places of the rows in the order of their terms, and how many of them have the same number.
    places: Vec<u32>,
    alike: Vec<Alike>,
}

/// So many rows with so many terms each.
#[derive(Clone, Copy)]
struct Alike {
    rows: u32,
    terms: u32,
}

impl Rows {
    pub fn arrange(&mut self, p: &Pattern, order: &Order) {
        let n = p.n();
        // First the number of terms of each row, then where the next one of it goes.
        reset(&mut self.ranges, n, (0, 0));
        reset(&mut self.terms, p.nnz(), (0, 0));
        for &r in p.row_idx() {
            self.ranges[order.row_place[r as usize] as usize].1 += 1;
        }
        self.places.clear();
        self.places.extend(0..to_u32(n));
        self.places.sort_unstable_by_key(|&i| (self.ranges[i as usize].1, i));
        self.alike.clear();
        let mut next = 0;
        for &i in &self.places {
            let range = &mut self.ranges[i as usize];
            let terms = range.1;
            *range = (next, next);
            next += terms;
            match self.alike.last_mut() {
                Some(last) if last.terms == terms => last.rows += 1,
                _ => self.alike.push(Alike { rows: 1, terms }),
            }
        }
        for (k, &c) in order.col.iter().enumerate() {
            for e in p.col(c as usize) {
                let next = &mut self.ranges[order.row_place[p.row_idx()[e] as usize] as usize].1;
                self.terms[*next as usize] = (k as u32, to_u32(e));
                *next += 1;
            }
        }
    }

    /// The same as [`Equations::residual`], for the way every solve ends that is not
    /// transposed. It first runs the quick test on all equations without a branch and
    /// without testing each index, noting in `doubt` which of them do not pass.
    pub fn check<T: Scalar>(&self, a: &[T], x: &[T], b: &[T], missing: &mut [T], doubt: &mut [u32], extra: f64) -> bool {
        let n = self.ranges.len();
        assert!(x.len() == n && b.len() == n && missing.len() == n && doubt.len() >= n && a.len() == self.terms.len());
        // SAFETY: `arrange` lists only places below `n` and entries below the number of
        // terms, and all lengths have just been compared with these.
        let factors = |(k, e)| unsafe { (*a.get_unchecked(e as usize), *x.get_unchecked(k as usize)) };
        let mut look = Look { b, missing: &mut *missing, doubt: &mut *doubt, count: 0, total: 0.0 };
        let (mut places, mut terms) = (&self.places[..], &self.terms[..]);
        for alike in &self.alike {
            let (here, later) = places.split_at(alike.rows as usize);
            let (these, others) = terms.split_at(here.len() * alike.terms as usize);
            (places, terms) = (later, others);
            // SAFETY: `arrange` lists each place once, and all are below `n`.
            unsafe {
                match alike.terms {
                    1 => look.at_all::<1>(here, these, factors),
                    2 => look.at_all::<2>(here, these, factors),
                    3 => look.at_all::<3>(here, these, factors),
                    4 => look.at_all::<4>(here, these, factors),
                    5 => look.at_all::<5>(here, these, factors),
                    6 => look.at_all::<6>(here, these, factors),
                    terms => {
                        for (k, &i) in here.iter().enumerate() {
                            let row = &these[k * terms as usize..][..terms as usize];
                            look.take(i, compare(*b.get_unchecked(i as usize), row.iter().copied().map(factors)));
                        }
                    }
                }
            }
        }
        let Look { mut count, total, .. } = look;
        // Some size may be infinite, and the quick test does not see that, nor `extra`.
        if !(total < f64::INFINITY) || extra != 0.0 {
            doubt.iter_mut().take(n).enumerate().for_each(|(i, d)| *d = i as u32);
            count = n;
        }
        let mut good = true;
        for &i in &doubt[..count] {
            let i = i as usize;
            if !nothing(b[i], missing[i], self.terms(i).map(factors), extra) {
                let (left, size) = compare(b[i], self.terms(i).map(factors));
                good &= judge(b[i], self.terms(i).map(factors), left, size, extra) == 0.0;
            }
        }
        good
    }
}

impl Equations for Rows {
    #[inline(always)]
    fn terms(&self, i: usize) -> impl ExactSizeIterator<Item = (u32, u32)> + Clone {
        let (first, end) = self.ranges[i];
        self.terms[first as usize..end as usize].iter().copied()
    }
}

/// The quick test of [`Rows::check`].
struct Look<'a, T> {
    b: &'a [T],
    missing: &'a mut [T],
    /// The first `count` of these are places of equations that do not pass.
    doubt: &'a mut [u32],
    count: usize,
    total: f64,
}

impl<T: Scalar> Look<'_, T> {
    /// Note what [`compare`] has made of equation `i`.
    ///
    /// # Safety
    /// `i` must be a place, and none may be noted twice.
    #[inline(always)]
    unsafe fn take(&mut self, i: u32, (left, size): (T, f64)) {
        *self.missing.get_unchecked_mut(i as usize) = left;
        self.total += size;
        // `count` is at most the number of equations seen before this one.
        *self.doubt.get_unchecked_mut(self.count) = i;
        self.count += !quick(left, size) as usize;
    }
    /// Look at equations with `N` terms each.
    ///
    /// # Safety
    /// As for `take`, for all `places`.
    #[inline(always)]
    unsafe fn at_all<const N: usize>(&mut self, places: &[u32], terms: &[(u32, u32)], factors: impl Fn((u32, u32)) -> (T, T)) {
        const { assert!(N <= PIECE) };
        for (&i, row) in places.iter().zip(terms.as_chunks::<N>().0) {
            let b = *self.b.get_unchecked(i as usize);
            let (mut left, mut size) = (b, b.magnitude());
            for &term in row {
                let (a, x) = factors(term);
                left = left.sub_mul(a, x);
                size += a.magnitude() * x.magnitude();
            }
            self.take(i, (left, size));
        }
    }
}

/// The equations of the transposed matrix, made of its columns.
pub struct Transposed<'a> {
    pub pattern: &'a Pattern,
    pub order: &'a Order,
}

impl Equations for Transposed<'_> {
    #[inline(always)]
    fn terms(&self, i: usize) -> impl ExactSizeIterator<Item = (u32, u32)> + Clone {
        let entries = self.pattern.col(self.order.col[i] as usize);
        entries.map(|e| (self.order.row_place[self.pattern.row_idx()[e] as usize], e as u32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{random_matrix, Rng};
    use crate::{Settings, Symbolic};
    use sumac_num::C64;

    /// The quick test goes through the equations by their number of terms. What is missing from each
    /// and which of them are bad must be what the one-by-one test says.
    #[test]
    fn equations_of_every_length_are_looked_at_in_their_own_place() {
        let mut r = Rng::new(5);
        let mut lengths = std::collections::BTreeSet::new();
        for (seed, n) in [3, 12, 40, 150].into_iter().cycle().take(80).enumerate() {
            let (p, a) = random_matrix(n, seed % 3 == 0, &mut r, |re, _| re);
            let symbolic = Symbolic::analyze(&p, None, &Settings::default()).unwrap();
            let mut rows = Rows::default();
            rows.arrange(&p, symbolic.order());
            lengths.extend((0..n).map(|i| rows.terms(i).len()));
            // The row and the column of each term are those of its entry.
            let mut entries = vec![(0, 0); p.nnz()];
            for c in 0..n {
                p.col(c).for_each(|e| entries[e] = (p.row_idx()[e], c as u32));
            }
            for i in 0..n {
                for (k, e) in rows.terms(i) {
                    assert_eq!(entries[e as usize], (symbolic.order().row[i], symbolic.order().col[k as usize]));
                }
            }
            let x: Vec<f64> = (0..n).map(|_| r.unit() - 0.5).collect();
            let mut b: Vec<f64> = (0..n).map(|i| rows.terms(i).map(|(k, e)| a[e as usize] * x[k as usize]).sum()).collect();
            for bad in [None, Some(r.below(n))] {
                if let Some(bad) = bad {
                    b[bad] += 1e-9;
                }
                let (mut missing, mut one_by_one, mut doubt) = (vec![1.0; n], vec![2.0; n], vec![0; n]);
                assert_eq!(rows.check(&a, &x, &b, &mut missing, &mut doubt, 0.0), bad.is_none());
                assert_eq!(rows.residual(&a, &x, &b, &mut one_by_one, 0.0), bad.is_none());
                assert_eq!(missing, one_by_one);
            }
        }
        assert!((1..=8).all(|n| lengths.contains(&n)) && lengths.iter().any(|n| *n > PIECE), "{lengths:?}");
    }

    fn good<T: Scalar>(b: T, terms: &[(T, T)]) -> bool {
        verdict(b, terms.iter().copied(), 0.0).1 == 0.0
    }
    const TINY: f64 = f64::from_bits(1);

    /// Terms of 2^-49 that are missing from an equation of size 8192: 20 and 40
    /// units of rounding of the size for 40 and 80 times 256 of them, 1953 for 3906
    /// times 256. A sum in pieces of 256 terms loses every one of them.
    #[test]
    fn the_rounding_errors_of_a_long_sum_do_not_make_an_equation_good() {
        let small = (1.0 - 2f64.powi(-10)) * 2f64.powi(-49);
        let row = |pieces: usize| {
            let mut terms = vec![(-small, 1.0); pieces * 256];
            terms.push((4096.0, 1.0));
            terms
        };
        assert!(good(4096.0, &row(40)));
        assert!(good(4096.0, &row(80)));
        assert!(!good(4096.0, &row(3906)));
    }

    /// The limits are 253 units of rounding for real numbers and 246 for complex
    /// ones, whose size is the sum of the magnitudes of their parts.
    #[test]
    fn the_limit_is_below_the_promise_by_what_the_check_cannot_see() {
        let u = 0.5 * f64::EPSILON;
        // 1 + d = 1 * 1 misses by d of a size of 2 + d.
        assert!(good(1.0 + 500.0 * u, &[(1.0, 1.0)]));
        assert!(!good(1.0 + 512.0 * u, &[(1.0, 1.0)]));
        let one = C64::new(1.0, 0.0);
        assert!(good(C64::new(1.0 + 240.0 * u, 240.0 * u), &[(one, one)]));
        assert!(!good(C64::new(1.0 + 250.0 * u, 250.0 * u), &[(one, one)]));
    }

    /// Terms near the smallest numbers are checked like any other, in a domain
    /// where their products are exact.
    #[test]
    fn small_terms_are_checked_like_any_other() {
        // All of the right-hand side is missing.
        assert!(!good(2e-300, &[(1.0, 0.0), (1e-300, 0.0)]));
        // The product is too small to be a number, and the equation needs it.
        assert!(!good(0.0, &[(1e-200, 1e-200)]));
        // One part in 2^40 is missing from an equation that has shrunk by 2^-1000.
        let (a, x, b) = (2f64.powi(-990), 2f64.powi(-10) * (1.0 + 2f64.powi(-40)), 2f64.powi(-1000));
        assert!(!good(b, &[(a, x)]));
        assert!(good(b * (1.0 + 2f64.powi(-40)), &[(a, x)]));
    }

    /// What may be missing beyond the limit is 128 of the smallest numbers for
    /// each unit of the sum of the entries, and only where the size is below 2^-960.
    #[test]
    fn the_floor_is_128_of_the_smallest_numbers_per_unit_of_the_entries() {
        assert!(good(128.0 * TINY, &[(1.0, 0.0)]));
        assert!(!good(129.0 * TINY, &[(1.0, 0.0)]));
        assert!(!good(128.0 * TINY, &[(0.5, 0.0)]));
        assert!(good(64.0 * TINY, &[(0.5, 0.0)]));
        assert!(good(128.0 * TINY, &[(0.5, 0.0), (0.5, 0.0)]));
        // No floor from 2^-960 on: 2^-959 = 2^-959 * 1 with 300 units of rounding missing.
        let b = 2f64.powi(-959);
        assert!(!good(b * (1.0 + 300.0 * f64::EPSILON), &[(b, 1.0)]));
    }

    /// An equation with anything in it that is not finite is not good, and neither
    /// is one whose size is not finite.
    #[test]
    fn nothing_that_is_not_finite_is_good() {
        assert!(!good(0.0, &[(1e200, 1e200), (-1e200, 1e200)]));
        assert!(!good(f64::INFINITY, &[(1.0, f64::INFINITY)]));
        assert!(!good(0.0, &[(0.0, f64::INFINITY)]));
        assert!(!good(0.0, &[(f64::NAN, 0.0)]));
        assert!(!good(C64::ZERO, &[(C64::ZERO, C64::new(1.0, f64::NAN))]));
        // The size of this equation is the largest number if it is summed in pieces
        // and infinite if it is summed in one chain. A part in 2^23 of it is missing.
        let (top, last, b) = (2f64.powi(1019), 2f64.powi(971), -2f64.powi(1000));
        let mut terms: Vec<(f64, f64)> = (0..31).map(|j| (if j % 2 == 0 { 1.0 } else { -1.0 }, top)).collect();
        terms.extend([(-1.0, top - 5.0 * last + b), (1.0, 3.75 * last), (1.0, 0.5 * last)]);
        assert_eq!(compare(b, terms.iter().copied()).1, f64::MAX);
        assert!(!good(b, &terms));
    }

    /// An equation with nothing in it holds, whatever the unknowns beside its zeros.
    #[test]
    fn an_equation_with_nothing_in_it_is_good() {
        assert!(good(0.0, &[(0.0, 1e300), (5.0, 0.0)]));
        assert!(good(0.0, &[]));
        assert!(good(C64::ZERO, &[(C64::ZERO, C64::new(1.0, -2.0))]));
    }

    /// What rounded entries may hide counts as missing, in units of the smallest
    /// number, and no equation passes the quick test then.
    #[test]
    fn what_rounded_entries_may_hide_counts_as_missing() {
        let good = |b: f64, terms: &[(f64, f64)], extra: f64| verdict(b, terms.iter().copied(), extra).1 == 0.0;
        // 2^-900 = 2^-900 * 1 has a size of 2^-899, of which 253 units of rounding are
        // 253 * 2^122 of the smallest numbers.
        let b = 2f64.powi(-900);
        assert!(good(b, &[(b, 1.0)], 0.0));
        assert!(good(b, &[(b, 1.0)], 128.0 * 2f64.powi(122)));
        assert!(!good(b, &[(b, 1.0)], 256.0 * 2f64.powi(122)));
        assert!(!good(b, &[(b, 1.0)], f64::INFINITY));
        assert!(good(0.0, &[(1.0, 0.0)], 128.0));
        assert!(!good(0.0, &[(1.0, 0.0)], 129.0));
        assert!(!good(0.0, &[(0.0, 1.0)], 1.0));
    }
}
