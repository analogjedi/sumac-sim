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
/// An equation of up to six terms of which never more than this is left has a finite size.
const LARGE: f64 = power(1019);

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

    /// Whether `x` is good: whether it satisfies every equation, as [`verdict`] has it.
    fn hold<T: Scalar>(&self, a: &[T], x: &[T], b: &[T], extra: f64) -> bool {
        b.iter().enumerate().all(|(i, &b)| verdict(b, self.terms(i).map(|(k, e)| (a[e as usize], x[k as usize])), extra).1 == 0.0)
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
#[derive(Clone, Default)]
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

    /// The same as [`Equations::hold`], for the way every solve ends that is not transposed. Of all
    /// equations of up to six terms it first asks something that takes less than the sum of the
    /// magnitudes: see [`hold`].
    pub fn check<T: Scalar>(&self, a: &[T], x: &[T], b: &[T], extra: f64) -> bool {
        let n = self.ranges.len();
        assert!(x.len() == n && b.len() == n && a.len() == self.terms.len());
        if extra != 0.0 {
            return self.hold(a, x, b, extra);
        }
        // SAFETY: `arrange` lists only places below `n` and entries below the number of
        // terms, and all lengths have just been compared with these.
        let factors = |(k, e)| unsafe { (*a.get_unchecked(e as usize), *x.get_unchecked(k as usize)) };
        // SAFETY: all places are below `n`.
        let right = |i: u32| unsafe { *b.get_unchecked(i as usize) };
        let (mut places, mut terms) = (&self.places[..], &self.terms[..]);
        self.alike.iter().all(|alike| {
            let (here, later) = places.split_at(alike.rows as usize);
            let (these, others) = terms.split_at(here.len() * alike.terms as usize);
            (places, terms) = (later, others);
            match alike.terms {
                1 => hold::<1, T>(here, these, right, factors),
                2 => hold::<2, T>(here, these, right, factors),
                3 => hold::<3, T>(here, these, right, factors),
                4 => hold::<4, T>(here, these, right, factors),
                5 => hold::<5, T>(here, these, right, factors),
                6 => hold::<6, T>(here, these, right, factors),
                terms => here.iter().enumerate().all(|(k, &i)| {
                    let row = &these[k * terms as usize..][..terms as usize];
                    verdict(right(i), row.iter().copied().map(factors), 0.0).1 == 0.0
                }),
            }
        })
    }
}

/// Whether equations with `N` terms each hold.
///
/// What is left after some of the terms is at most the sum of the magnitudes of these and of the
/// right-hand side. So the largest of what is left on the way is a lower bound of the size, and
/// what is little beside it is little beside the size: a pass here is a proof. (The rounding of
/// at most six terms makes the bound larger by a part in 2^49 at most, and [`Scalar::FAST`] is a
/// seventh below what may be missing.) It takes no multiplication of magnitudes. Most
/// equations pass, for nearly all of them are a difference of two large terms. The others get the
/// whole test.
#[inline(always)]
fn hold<const N: usize, T: Scalar>(
    places: &[u32],
    terms: &[(u32, u32)],
    right: impl Fn(u32) -> T,
    factors: impl Fn((u32, u32)) -> (T, T),
) -> bool {
    const { assert!(N <= PIECE) };
    for (&i, row) in places.iter().zip(terms.as_chunks::<N>().0) {
        let b = right(i);
        let (mut left, mut least) = (b, b.magnitude());
        for (k, &term) in row.iter().enumerate() {
            if k > 0 {
                least = f64::max(least, left.magnitude());
            }
            let (a, x) = factors(term);
            left = left.sub_mul(a, x);
        }
        // Each term is the difference of what is left before and after it, so the size is at most
        // 13 times this bound, and finite.
        if quick(left, least) && least < LARGE {
            continue;
        }
        // Where nothing flows and nothing is asked for. A test of the unknowns alone takes less than
        // that of `nothing`.
        if b == T::ZERO && left == T::ZERO && row.iter().all(|&term| factors(term).1 == T::ZERO) {
            continue;
        }
        if verdict(b, row.iter().copied().map(&factors), 0.0).1 != 0.0 {
            return false;
        }
    }
    true
}

impl Equations for Rows {
    #[inline(always)]
    fn terms(&self, i: usize) -> impl ExactSizeIterator<Item = (u32, u32)> + Clone {
        let (first, end) = self.ranges[i];
        self.terms[first as usize..end as usize].iter().copied()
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

    /// The quick test goes through the equations by their number of terms. It must find a bad one
    /// wherever it stands, like the one-by-one test.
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
                assert_eq!(rows.check(&a, &x, &b, 0.0), bad.is_none());
                assert_eq!(rows.hold(&a, &x, &b, 0.0), bad.is_none());
            }
        }
        assert!((1..=8).all(|n| lengths.contains(&n)) && lengths.iter().any(|n| *n > PIECE), "{lengths:?}");
    }

    /// What a scaling may hide counts as missing from every equation, also from one that the first test
    /// would let pass without it.
    #[test]
    fn what_a_scaling_may_hide_counts_in_every_equation() {
        let n = 5;
        let entries: Vec<(u32, u32)> = (0..n as u32).flat_map(|i| (0..=i).map(move |j| (i, j))).collect();
        let (pattern, slot) = Pattern::from_entries(n, &entries);
        let mut a = vec![0.0; pattern.nnz()];
        slot.iter().zip(1..).for_each(|(&s, k)| a[s as usize] = f64::from(k) * power(-200));
        let x = vec![1.0; n];
        let mut b = vec![0.0; n];
        entries.iter().zip(&slot).for_each(|(&(i, _), &s)| b[i as usize] += a[s as usize]);
        let order = Order { row_place: (0..n as u32).collect(), row: (0..n as u32).collect(), col: (0..n as u32).collect() };
        let mut rows = Rows::default();
        rows.arrange(&pattern, &order);
        // The least equation has a size of 2^-199, so this is its limit, in units of the smallest number.
        let limit = LIMIT * power(-199) * power(1000) * power(74);
        for (extra, expected) in [(0.0, true), (0.9 * limit, true), (1.1 * limit, false)] {
            assert_eq!(rows.check(&a, &x, &b, extra), expected, "{extra:e}");
            assert_eq!(rows.hold(&a, &x, &b, extra), expected, "{extra:e}");
        }
    }

    fn good<T: Scalar + std::fmt::Debug>(b: T, terms: &[(T, T)]) -> bool {
        let good = verdict(b, terms.iter().copied(), 0.0).1 == 0.0;
        assert!(first(b, terms).is_none_or(|first| first == good), "{b:?} {terms:?}");
        good
    }
    /// What [`Rows::check`] says to an equation of up to six terms.
    fn first<T: Scalar>(b: T, terms: &[(T, T)]) -> Option<bool> {
        let places: Vec<(u32, u32)> = (0..terms.len() as u32).map(|k| (k, k)).collect();
        let (right, factors) = (|_| b, |(k, _): (u32, u32)| terms[k as usize]);
        Some(match terms.len() {
            1 => hold::<1, T>(&[0], &places, right, factors),
            2 => hold::<2, T>(&[0], &places, right, factors),
            3 => hold::<3, T>(&[0], &places, right, factors),
            4 => hold::<4, T>(&[0], &places, right, factors),
            5 => hold::<5, T>(&[0], &places, right, factors),
            6 => hold::<6, T>(&[0], &places, right, factors),
            _ => return None,
        })
    }

    /// Equations with numbers of all sizes, zeros among them, terms that cancel, and an error from
    /// far below the limit to far above it: the test that takes less says the same as the other.
    #[test]
    fn the_first_test_decides_like_the_whole_one() {
        let mut r = Rng::new(11);
        let mut said = [0; 2];
        for _ in 0..200_000 {
            let range = [0.0, 3.0, 40.0, 300.0][r.below(4)];
            let mut number = || if r.below(8) == 0 { 0.0 } else { (r.unit() - 0.5) * 2f64.powi(((r.unit() - 0.5) * range * 3.0) as i32) };
            let mut terms: Vec<(f64, f64)> = (0..6).map(|_| (number(), number())).collect();
            terms.truncate(1 + r.below(6));
            if terms.len() > 2 && r.below(3) == 0 {
                terms[1] = (terms[0].0, -terms[0].1);
            }
            let (sum, size) = compare(0.0, terms.iter().copied());
            // Around the limits of 220 and 253 units of rounding.
            let error = [0.0, 0.8, 0.9, 1.0, 1.1, 30.0][r.below(6)] * 256.0 * 0.5 * f64::EPSILON * size;
            let b = if r.below(9) == 0 { 0.0 } else { -sum + error };
            said[good(b, &terms) as usize] += 1;
        }
        assert!(said.iter().all(|n| *n > 20_000), "{said:?}");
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
        for b in [f64::INFINITY, f64::NAN, -f64::INFINITY, 1.0] {
            let terms = [(1.0, 1.0), (1e200, 1e200), (1.0, 2.0), (3.0, 1.0)];
            assert_eq!([first(b, &terms[..1]), first(b, &terms), first(b, &terms[1..])], [Some(b == 1.0), Some(false), Some(false)]);
        }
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
