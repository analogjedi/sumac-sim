/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The loops that the linear-algebra time of a simulation is spent in.
//!
//! All of them walk through a [`Plan`] with raw pointers. This is sound because
//! the lists in a plan are private, never change after `Plan::build` has
//! checked them, and the safe functions in this file compare the lengths of the
//! arrays they are given with those that the plan was made for.

// Most loops here step through several arrays at once.
#![allow(clippy::needless_range_loop)]

use super::{Group, Plan, References, MAX_WIDTH};
use crate::Scalar;
use sumac_num::math::fma;
#[cfg(all(target_arch = "aarch64", target_feature = "neon", not(sumac_software_fma)))]
use sumac_num::C64;
#[cfg(any(
    all(target_arch = "aarch64", target_feature = "neon", not(sumac_software_fma)),
    all(target_arch = "x86_64", target_feature = "avx2", target_feature = "fma", not(sumac_software_fma))
))]
use std::any::TypeId;

/// Where the parts of a front are.
#[derive(Clone, Copy)]
struct Parts<T> {
    values: *mut T,
    /// The pivots, which are replaced by their inverses.
    pivots: *mut T,
    l: *mut T,
    u: *mut T,
    to: *const u32,
    /// The matrix, and where to find a large entry of the pivots' own columns and of
    /// those to the right.
    matrix: *const T,
    own: *const u32,
    others: *const u32,
}

/// Start of the sum of a pivot's multipliers, which is meant to be at least 1.
/// It is not a number if the inverse of the pivot is infinite, so that a single
/// comparison can tell whether pivot and multipliers are all right.
#[inline(always)]
fn start_of_sum<T: Scalar>(inverse: T) -> f64 {
    fma(0.0, inverse.magnitude(), 1.0)
}

impl<T: Scalar> Parts<T> {
    /// Go on to the parts that are `count` fronts of the group further on.
    ///
    /// # Safety
    /// The group must have as many.
    unsafe fn skip(self, g: &Group, count: usize) -> Self {
        let (width, right) = (g.width as usize, g.right as usize);
        Parts {
            values: self.values,
            pivots: self.pivots.add(count * width),
            l: self.l.add(count * g.l_len()),
            u: self.u.add(count * width * right),
            to: self.to.add(count * g.below as usize * right),
            matrix: self.matrix,
            own: self.own.add(count * width),
            others: self.others.add(count * right),
        }
    }
}

/// Eliminate `count` single pivots with `A` entries below each and `right` to
/// its right. Returns whether all went well: every pivot had an inverse, and no
/// product of a multiplier and an entry to the right, or the pivot itself, was
/// above `limit` times the reference for its column.
///
/// The sum of a pivot's multipliers stands in for the largest of them. It is at
/// least as large, and unlike a maximum it cannot hide a number that is not one.
/// `FRESH` entries come straight from the matrix. They are finite and cannot be
/// larger than the largest there, so looking at the multipliers is enough.
///
/// # Safety
/// `at` must describe that many pivots of this shape in the value array and the
/// lists of a checked plan, and fitting references.
#[inline(always)]
unsafe fn single<T: Scalar, const A: usize, const FRESH: bool>(
    at: Parts<T>,
    count: usize,
    right: usize,
    limit: f64,
) -> bool {
    let Parts { values, pivots, mut l, mut u, mut to, matrix, own, mut others } = at;
    let reference = |e: u32| (*matrix.add(e as usize)).magnitude();
    let share = 1.0 / limit;
    let mut good = true;
    for k in 0..count {
        let inverse = T::ONE / *pivots.add(k);
        *pivots.add(k) = inverse;
        let mut m = [T::ZERO; A];
        let mut sum = start_of_sum(inverse);
        for i in 0..A {
            m[i] = *l.add(i) * inverse;
            sum += m[i].magnitude();
            *l.add(i) = m[i];
        }
        sum *= share;
        good &= sum <= if FRESH { 1.0 } else { reference(*own.add(k)) * inverse.magnitude() };
        for j in 0..right {
            let y = *u.add(j);
            if !FRESH {
                good &= sum * y.magnitude() <= reference(*others.add(j));
            }
            for i in 0..A {
                let x = values.add(*to.add(i) as usize);
                *x = (*x).sub_mul(m[i], y);
            }
            to = to.add(A);
        }
        l = l.add(A);
        u = u.add(right);
        others = others.add(right);
    }
    good
}

/// Eliminate a group of single pivots with `A` entries below each. Returns the
/// same as [`single`].
///
/// # Safety
/// `at` must describe the parts of `g` in a checked plan, and fitting references.
#[inline(always)]
unsafe fn singles<T: Scalar, const A: usize>(at: Parts<T>, g: &Group, limit: f64) -> bool {
    let (fresh, right) = (g.fresh as usize, g.right as usize);
    let good = single::<T, A, true>(at, fresh, right, limit);
    good & single::<T, A, false>(at.skip(g, fresh), g.count as usize - fresh, right, limit)
}

/// Eliminate all fronts of a group, whatever their shape. Returns the same as
/// [`single`].
///
/// # Safety
/// As for [`singles`].
unsafe fn any<T: Scalar>(mut at: Parts<T>, g: &Group, limit: f64) -> bool {
    let (width, below, right) = (g.width as usize, g.below as usize, g.right as usize);
    let height = g.height();
    let matrix = at.matrix;
    let reference = |e: u32| (*matrix.add(e as usize)).magnitude();
    let mut good = true;
    for _ in 0..g.count {
        let mut sums = [0.0; MAX_WIDTH as usize];
        for k in 0..width {
            let col = at.l.add(k * height);
            // The pivot of a single pivot is not part of its column of L.
            let (pivot, multipliers, len) =
                if width == 1 { (at.pivots, col, below) } else { (col.add(k), col.add(k + 1), height - k - 1) };
            let inverse = T::ONE / *pivot;
            *at.pivots.add(k) = inverse;
            let sum = (start_of_sum(inverse) + scale(len, multipliers, inverse)) / limit;
            sums[k] = sum;
            good &= sum <= reference(*at.own.add(k)) * inverse.magnitude();
            for j in k + 1..width {
                let other = at.l.add(j * height);
                good &= sum * (*other.add(k)).magnitude() <= reference(*at.own.add(j));
                subtract(len, *other.add(k), multipliers, other.add(k + 1));
            }
            for i in k + 1..width {
                subtract(right, *col.add(i), at.u.add(k * right), at.u.add(i * right));
            }
        }
        good &= vouched_for(&sums[..width], at.u, right, at.others, matrix);
        let l = at.l.add(height - below);
        update(width, (l, height), (at.u, right), at.values, at.to, below, right);
        at = at.skip(g, 1);
    }
    good
}

/// Whether the entries of U in a front, each row multiplied by the sum for its
/// pivot, are not larger than the references for their columns.
///
/// # Safety
/// `u` must be valid for `right` entries for each sum, `others` for `right`
/// indices, and these must be valid for `matrix`.
unsafe fn vouched_for<T: Scalar>(
    sums: &[f64],
    u: *const T,
    right: usize,
    others: *const u32,
    matrix: *const T,
) -> bool {
    const PIECE: usize = 32;
    let mut references = [0.0; PIECE];
    let mut good = true;
    for from in (0..right).step_by(PIECE) {
        let len = usize::min(PIECE, right - from);
        for j in 0..len {
            references[j] = (*matrix.add(*others.add(from + j) as usize)).magnitude();
        }
        for (k, sum) in sums.iter().enumerate() {
            let row = std::slice::from_raw_parts(u.add(k * right + from), len);
            for (x, reference) in row.iter().zip(&references) {
                good &= sum * x.magnitude() <= *reference;
            }
        }
    }
    good
}

/// Multiply `n` values by `inverse`. Returns the sum of their magnitudes.
///
/// # Safety
/// `x` must be valid for `n` values.
#[inline(always)]
unsafe fn scale<T: Scalar>(n: usize, x: *mut T, inverse: T) -> f64 {
    let (fours, rest) = std::slice::from_raw_parts_mut(x, n).as_chunks_mut::<4>();
    let mut sum = [0.0; 4];
    for x in fours {
        for q in 0..4 {
            x[q] = x[q] * inverse;
            sum[q] += x[q].magnitude();
        }
    }
    for (x, sum) in rest.iter_mut().zip(&mut sum) {
        *x = *x * inverse;
        *sum += x.magnitude();
    }
    (sum[0] + sum[1]) + (sum[2] + sum[3])
}

/// `y -= a * x` for `n` consecutive values.
///
/// # Safety
/// `x` and `y` must be valid for `n` values and must not overlap.
#[inline(always)]
unsafe fn subtract<T: Scalar>(n: usize, a: T, x: *const T, y: *mut T) {
    let x = std::slice::from_raw_parts(x, n);
    let y = std::slice::from_raw_parts_mut(y, n);
    for (y, x) in y.iter_mut().zip(x) {
        *y = y.sub_mul(a, *x);
    }
}

/// Subtract the product of a `below` by `width` block of L and a `width` by
/// `right` block of U from the places listed in `to`, column by column. `l`
/// comes with the distance between its columns and `u` with that between its rows.
///
/// # Safety
/// The blocks and the list must be as large as stated, and the listed places
/// valid for `values`.
#[inline(always)]
unsafe fn update<T: Scalar>(
    width: usize,
    l: (*const T, usize),
    u: (*const T, usize),
    values: *mut T,
    to: *const u32,
    below: usize,
    right: usize,
) {
    let mut j = 0;
    let u = |j| (u.0.add(j), u.1);
    while j + 4 <= right {
        strip::<T, 4>(width, l, u(j), values, to.add(j * below), below);
        j += 4;
    }
    if j + 2 <= right {
        strip::<T, 2>(width, l, u(j), values, to.add(j * below), below);
        j += 2;
    }
    if j < right {
        strip::<T, 1>(width, l, u(j), values, to.add(j * below), below);
    }
}

/// `C` columns of [`update`].
///
/// # Safety
/// As for [`update`].
#[inline(always)]
unsafe fn strip<T: Scalar, const C: usize>(
    width: usize,
    l: (*const T, usize),
    u: (*const T, usize),
    values: *mut T,
    to: *const u32,
    below: usize,
) {
    let mut i = 0;
    let l = |i| (l.0.add(i), l.1);
    while i + 8 <= below {
        tile::<T, 8, C>(width, l(i), u, values, to.add(i), below);
        i += 8;
    }
    if i + 4 <= below {
        tile::<T, 4, C>(width, l(i), u, values, to.add(i), below);
        i += 4;
    }
    if i + 2 <= below {
        tile::<T, 2, C>(width, l(i), u, values, to.add(i), below);
        i += 2;
    }
    if i < below {
        tile::<T, 1, C>(width, l(i), u, values, to.add(i), below);
    }
}

/// `R` rows and `C` columns of [`update`].
///
/// # Safety
/// As for [`update`].
#[inline(always)]
unsafe fn tile<T: Scalar, const R: usize, const C: usize>(
    width: usize,
    l: (*const T, usize),
    u: (*const T, usize),
    values: *mut T,
    to: *const u32,
    below: usize,
) {
    let sum = products::<T, R, C>(width, l, u);
    for j in 0..C {
        for i in 0..R {
            let x = values.add(*to.add(j * below + i) as usize);
            *x = *x + sum[j][i];
        }
    }
}

/// The sums that a tile adds to its targets, by columns: zero minus the `width`
/// products for each entry, one fused operation after another. The largest tile has
/// a form of its own where the compiler does not find a good one. It performs the
/// same operations on each entry in the same order, so no result depends on it. A build
/// with `--cfg sumac_software_fma` has none of these forms, whatever its processor can do.
///
/// # Safety
/// The blocks must have `width` columns of `R` rows and `width` rows of `C` columns.
#[inline(always)]
unsafe fn products<T: Scalar, const R: usize, const C: usize>(
    width: usize,
    l: (*const T, usize),
    u: (*const T, usize),
) -> [[T; R]; C] {
    #[cfg(all(target_arch = "aarch64", target_feature = "neon", not(sumac_software_fma)))]
    if R == 8 && C == 4 && TypeId::of::<T>() == TypeId::of::<f64>() {
        let sum = neon::products_8_by_4(width, (l.0.cast(), l.1), (u.0.cast(), u.1));
        // SAFETY: with this `T`, `R` and `C` both sides are the same type.
        return std::mem::transmute_copy::<[[f64; 8]; 4], [[T; R]; C]>(&sum);
    }
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2", target_feature = "fma", not(sumac_software_fma)))]
    if R == 8 && C == 4 && TypeId::of::<T>() == TypeId::of::<f64>() {
        let sum = avx2::products_8_by_4(width, (l.0.cast(), l.1), (u.0.cast(), u.1));
        // SAFETY: with this `T`, `R` and `C` both sides are the same type.
        return std::mem::transmute_copy::<[[f64; 8]; 4], [[T; R]; C]>(&sum);
    }
    #[cfg(all(target_arch = "aarch64", target_feature = "neon", not(sumac_software_fma)))]
    if (R == 8 || R == 4) && C == 4 && TypeId::of::<T>() == TypeId::of::<C64>() {
        let mut sum = [[C64::ZERO; R]; C];
        for i in (0..R).step_by(4) {
            let four = neon::complex_products_4_by_4(width, (l.0.add(i).cast(), l.1), (u.0.cast(), u.1));
            for j in 0..C {
                sum[j][i..i + 4].copy_from_slice(&four[j]);
            }
        }
        // SAFETY: with this `T` both sides are the same type.
        return std::mem::transmute_copy::<[[C64; R]; C], [[T; R]; C]>(&sum);
    }
    let mut sum = [[T::ZERO; R]; C];
    for k in 0..width {
        let l = l.0.add(k * l.1).cast::<[T; R]>().read();
        let u = u.0.add(k * u.1).cast::<[T; C]>().read();
        for j in 0..C {
            for i in 0..R {
                sum[j][i] = sum[j][i].sub_mul(l[i], u[j]);
            }
        }
    }
    sum
}

#[cfg(all(target_arch = "aarch64", target_feature = "neon", not(sumac_software_fma)))]
mod neon {
    use sumac_num::C64;
    use std::arch::aarch64::*;

    /// [`products`](super::products) for 8 rows and 4 columns of real numbers.
    ///
    /// The 32 sums do not fit into 32 registers next to the 12 factors. In pairs
    /// they take 16, and all of them stay there until they are complete. Smaller
    /// tiles fit as they are, and pairs do not make them faster: they wait for the
    /// previous operation on the same sum, not for a free unit.
    ///
    /// # Safety
    /// As for [`products`](super::products). The processor must have the vector
    /// instructions, which the condition on this module makes sure of.
    #[inline(always)]
    pub unsafe fn products_8_by_4(width: usize, l: (*const f64, usize), u: (*const f64, usize)) -> [[f64; 8]; 4] {
        let mut sum = [[vdupq_n_f64(0.0); 4]; 4];
        for k in 0..width {
            let l = l.0.add(k * l.1);
            let l = [vld1q_f64(l), vld1q_f64(l.add(2)), vld1q_f64(l.add(4)), vld1q_f64(l.add(6))];
            let u = u.0.add(k * u.1).cast::<[f64; 4]>().read();
            for j in 0..4 {
                for i in 0..4 {
                    // sum - l * u, rounded once, like `sub_mul`.
                    sum[j][i] = vfmsq_n_f64(sum[j][i], l[i], u[j]);
                }
            }
        }
        let mut out = [[0.0; 8]; 4];
        for j in 0..4 {
            for i in 0..4 {
                vst1q_f64(out[j].as_mut_ptr().add(2 * i), sum[j][i]);
            }
        }
        out
    }

    /// [`products`](super::products) for 4 rows and 4 columns of complex numbers.
    ///
    /// Real and imaginary parts are kept apart, those of two rows in a register: 16
    /// registers for the sums, 4 for the rows of L and 4 for the entries of U.
    ///
    /// # Safety
    /// As for [`products_8_by_4`].
    #[inline(always)]
    pub unsafe fn complex_products_4_by_4(
        width: usize,
        l: (*const C64, usize),
        u: (*const C64, usize),
    ) -> [[C64; 4]; 4] {
        let zero = vdupq_n_f64(0.0);
        let mut re = [[zero; 2]; 4];
        let mut im = [[zero; 2]; 4];
        for k in 0..width {
            let l = l.0.add(k * l.1).cast::<f64>();
            let l = [vld2q_f64(l), vld2q_f64(l.add(4))];
            let u = u.0.add(k * u.1).cast::<f64>();
            let u = [vld1q_f64(u), vld1q_f64(u.add(2)), vld1q_f64(u.add(4)), vld1q_f64(u.add(6))];
            for j in 0..4 {
                for i in 0..2 {
                    // The two steps of `sub_mul` for each part, in its order.
                    re[j][i] = vfmsq_laneq_f64::<0>(re[j][i], l[i].0, u[j]);
                    im[j][i] = vfmsq_laneq_f64::<1>(im[j][i], l[i].0, u[j]);
                    re[j][i] = vfmaq_laneq_f64::<1>(re[j][i], l[i].1, u[j]);
                    im[j][i] = vfmsq_laneq_f64::<0>(im[j][i], l[i].1, u[j]);
                }
            }
        }
        let mut out = [[C64::ZERO; 4]; 4];
        for j in 0..4 {
            for i in 0..2 {
                vst2q_f64(out[j].as_mut_ptr().add(2 * i).cast(), float64x2x2_t(re[j][i], im[j][i]));
            }
        }
        out
    }
}

#[cfg(all(target_arch = "x86_64", target_feature = "avx2", target_feature = "fma", not(sumac_software_fma)))]
mod avx2 {
    use std::arch::x86_64::{_mm256_fnmadd_pd, _mm256_loadu_pd, _mm256_set1_pd, _mm256_setzero_pd, _mm256_storeu_pd};

    /// [`products`](super::products) for 8 rows and 4 columns of real numbers, with
    /// four sums to a register: 8 of the 16 registers for the sums, 2 for the rows of
    /// L and one for an entry of U.
    ///
    /// # Safety
    /// As for [`products`](super::products). The processor must have AVX2 and fused
    /// multiply-add, which the condition on this module makes sure of.
    #[inline(always)]
    pub unsafe fn products_8_by_4(width: usize, l: (*const f64, usize), u: (*const f64, usize)) -> [[f64; 8]; 4] {
        let mut sum = [[_mm256_setzero_pd(); 2]; 4];
        for k in 0..width {
            let l = l.0.add(k * l.1);
            let l = [_mm256_loadu_pd(l), _mm256_loadu_pd(l.add(4))];
            let u = u.0.add(k * u.1).cast::<[f64; 4]>().read();
            for j in 0..4 {
                let u = _mm256_set1_pd(u[j]);
                for i in 0..2 {
                    // sum - l * u, rounded once, like `sub_mul`.
                    sum[j][i] = _mm256_fnmadd_pd(l[i], u, sum[j][i]);
                }
            }
        }
        let mut out = [[0.0; 8]; 4];
        for j in 0..4 {
            for i in 0..2 {
                _mm256_storeu_pd(out[j].as_mut_ptr().add(4 * i), sum[j][i]);
            }
        }
        out
    }
}

/// Subtract multiples of `count` finished unknowns, the first being number
/// `first`, from `A` others each.
///
/// # Safety
/// `m` and `at` must hold `A` entries per unknown, and all places must lie in `x`.
#[inline(always)]
unsafe fn spread<T: Scalar, const A: usize>(x: *mut T, first: usize, count: usize, mut m: *const T, mut at: *const u32) {
    for k in first..first + count {
        let y = *x.add(k);
        for i in 0..A {
            let z = x.add(*at.add(i) as usize);
            *z = (*z).sub_mul(*m.add(i), y);
        }
        m = m.add(A);
        at = at.add(A);
    }
}

/// Subtract multiples of `B` finished unknowns from each of `count` others and
/// multiply those by `inverse`. Goes backwards: `m` and `at` point behind the
/// last entry.
///
/// # Safety
/// As for [`spread`], and `inverse` must be valid for the same places as `x`.
#[inline(always)]
unsafe fn collect<T: Scalar, const B: usize>(
    x: *mut T,
    first: usize,
    count: usize,
    mut m: *const T,
    mut at: *const u32,
    inverse: *const T,
) {
    for k in (first..first + count).rev() {
        m = m.sub(B);
        at = at.sub(B);
        let mut y = *x.add(k);
        for j in 0..B {
            y = y.sub_mul(*m.add(j), *x.add(*at.add(j) as usize));
        }
        *x.add(k) = y * *inverse.add(k);
    }
}

/// Sum of products of `n` values with the unknowns in the listed places.
///
/// # Safety
/// `m` and `at` must be valid for `n` entries and all places must lie in `x`.
#[inline(always)]
unsafe fn dot<T: Scalar>(n: usize, m: *const T, at: *const u32, x: *const T) -> T {
    let term = |sum: T, j: usize| sum.sub_mul(*m.add(j), *x.add(*at.add(j) as usize));
    let mut sum = [T::ZERO; 4];
    let whole = n - n % 4;
    for j in (0..whole).step_by(4) {
        for q in 0..4 {
            sum[q] = term(sum[q], j + q);
        }
    }
    let sum = (sum[0] + sum[1]) + (sum[2] + sum[3]);
    -(whole..n).fold(sum, term)
}

/// Call `$f::<T, N>` with the number `$n` as a constant, or evaluate `$other` if
/// it is larger than the sizes worth a copy of the code.
macro_rules! by_size {
    ($n:expr, $f:ident::<$t:ty>($($arg:expr),*), $other:expr) => {
        match $n {
            0 => $f::<$t, 0>($($arg),*),
            1 => $f::<$t, 1>($($arg),*),
            2 => $f::<$t, 2>($($arg),*),
            3 => $f::<$t, 3>($($arg),*),
            4 => $f::<$t, 4>($($arg),*),
            5 => $f::<$t, 5>($($arg),*),
            6 => $f::<$t, 6>($($arg),*),
            7 => $f::<$t, 7>($($arg),*),
            8 => $f::<$t, 8>($($arg),*),
            _ => $other,
        }
    };
}

impl Plan {
    /// Put the matrix entries in their places and zeros everywhere else.
    /// Returns whether all entries are finite.
    pub fn load<T: Scalar>(&self, a: &[T], v: &mut [T]) -> bool {
        assert_eq!(a.len(), self.slot.len());
        assert_eq!(v.len(), self.len);
        v.fill(T::ZERO);
        let mut finite = true;
        for (&s, &x) in self.slot.iter().zip(a) {
            finite &= x.magnitude() < f64::INFINITY;
            // SAFETY: `check` made sure that all slots are below `len`.
            unsafe { *v.get_unchecked_mut(s as usize) = x };
        }
        finite
    }

    /// Eliminate from group `from` on, with the values in `v` that [`load`] has put
    /// there from the matrix `a`. Stops after the first group in which a pivot has no
    /// inverse or entries seem to grow by more than `limit`, and returns its number.
    /// This may be a false alarm. [`Plan::first_unsafe`] knows better.
    ///
    /// [`load`]: Plan::load
    pub fn eliminate<T: Scalar>(
        &self,
        v: &mut [T],
        from: usize,
        limit: f64,
        references: &References,
        a: &[T],
    ) -> Option<usize> {
        assert_eq!(v.len(), self.len);
        assert_eq!(references.own.len(), self.order.row.len());
        assert_eq!(references.right.len(), self.cols.len());
        assert_eq!(references.len, a.len());
        // With an infinite limit an infinite pivot could pass.
        let limit = f64::min(limit, f64::MAX);
        let values = v.as_mut_ptr();
        for (number, g) in self.groups.iter().enumerate().skip(from) {
            // SAFETY: `check` made sure that all parts of the group lie inside
            // the value array and the lists, and that all targets are places in the
            // value array. The references have the same layout as those lists, and
            // all of them are below the length of the matrix.
            let good = unsafe {
                let at = Parts {
                    values,
                    pivots: values.add(g.first as usize),
                    l: values.add(g.l as usize),
                    u: values.add(g.u as usize),
                    to: self.to.as_ptr().add(g.to),
                    matrix: a.as_ptr(),
                    own: references.own.as_ptr().add(g.first as usize),
                    others: references.right.as_ptr().add(g.cols as usize),
                };
                match g.width {
                    1 => by_size!(g.below, singles::<T>(at, g, limit), any(at, g, limit)),
                    _ => any(at, g, limit),
                }
            };
            if !good {
                return Some(number);
            }
        }
        None
    }

    /// Solve with the factors in `v`. `x` holds the right-hand side by row
    /// place on entry and the solution by column place on return.
    pub fn solve<T: Scalar>(&self, v: &[T], x: &mut [T]) {
        assert_eq!(v.len(), self.len);
        assert_eq!(x.len(), self.order.row.len());
        // SAFETY: the lists were made for this plan, and the lengths are those that it demands.
        if !unsafe { self.short.solve(v.as_ptr(), x.as_mut_ptr()) } {
            self.solve_groups(v, x);
        }
    }

    /// [`Plan::solve`] with the kernels.
    pub(super) fn solve_groups<T: Scalar>(&self, v: &[T], x: &mut [T]) {
        assert_eq!(v.len(), self.len);
        assert_eq!(x.len(), self.order.row.len());
        let (v, x) = (v.as_ptr(), x.as_mut_ptr());
        for stage in self.stages.iter().rev() {
            let groups = &self.groups[stage.groups.0 as usize..stage.groups.1 as usize];
            let couplings = &self.couplings[stage.couplings.0 as usize..stage.couplings.1 as usize];
            // SAFETY: `check` made sure that all parts of the groups and
            // couplings lie inside the value array and the lists, and that the
            // lists contain only places in `x`.
            unsafe {
                for c in couplings {
                    let mut e = c.start as usize;
                    for &row in &self.coupled_rows[c.first as usize..(c.first + c.count) as usize] {
                        let mut y = *x.add(row as usize);
                        for _ in 0..c.len {
                            let col = *self.coupled_cols.as_ptr().add(e) as usize;
                            y = y.sub_mul(*v.add(self.coupled_at + e), *x.add(col));
                            e += 1;
                        }
                        *x.add(row as usize) = y;
                    }
                }
                for g in groups {
                    self.forward(g, v, x);
                }
                for g in groups.iter().rev() {
                    self.backward(g, v, x);
                }
            }
        }
    }

    /// Solve with the transposed factors. `x` holds the right-hand side by
    /// column place on entry and the solution by row place on return.
    pub fn solve_transpose<T: Scalar>(&self, v: &[T], x: &mut [T]) {
        assert_eq!(v.len(), self.len);
        assert_eq!(x.len(), self.order.row.len());
        let (v, x) = (v.as_ptr(), x.as_mut_ptr());
        for stage in &self.stages {
            let groups = &self.groups[stage.groups.0 as usize..stage.groups.1 as usize];
            let couplings = &self.couplings[stage.couplings.0 as usize..stage.couplings.1 as usize];
            // SAFETY: as in `solve`.
            unsafe {
                for g in groups {
                    self.forward_transpose(g, v, x);
                }
                for g in groups.iter().rev() {
                    self.backward_transpose(g, v, x);
                }
                for c in couplings {
                    let mut e = c.start as usize;
                    for &row in &self.coupled_rows[c.first as usize..(c.first + c.count) as usize] {
                        let y = *x.add(row as usize);
                        for _ in 0..c.len {
                            let z = x.add(*self.coupled_cols.as_ptr().add(e) as usize);
                            *z = (*z).sub_mul(*v.add(self.coupled_at + e), y);
                            e += 1;
                        }
                    }
                }
            }
        }
    }

    /// Solve with the group's part of L.
    ///
    /// # Safety
    /// `g` must belong to this plan, which must have been checked, and `v` and
    /// `x` must be as long as it demands.
    unsafe fn forward<T: Scalar>(&self, g: &Group, v: *const T, x: *mut T) {
        let (first, count, width, below) = (g.first as usize, g.count as usize, g.width as usize, g.below as usize);
        let mut l = v.add(g.l as usize);
        let mut rows = self.rows.as_ptr().add(g.rows as usize);
        if width == 1 {
            by_size!(below, spread::<T>(x, first, count, l, rows), {
                for k in first..first + count {
                    update(1, (l, below), (x.add(k), 1), x, rows, below, 1);
                    l = l.add(below);
                    rows = rows.add(below);
                }
            });
            return;
        }
        let height = g.height();
        for m in 0..count {
            let y = x.add(first + m * width);
            for k in 0..width {
                subtract(width - k - 1, *y.add(k), l.add(k * height + k + 1), y.add(k + 1));
            }
            update(width, (l.add(width), height), (y, 1), x, rows, below, 1);
            l = l.add(g.l_len());
            rows = rows.add(below);
        }
    }

    /// Solve with the group's part of U.
    ///
    /// # Safety
    /// As for `forward`.
    unsafe fn backward<T: Scalar>(&self, g: &Group, v: *const T, x: *mut T) {
        let (first, count, width, right) = (g.first as usize, g.count as usize, g.width as usize, g.right as usize);
        let mut u = v.add(g.u as usize + count * width * right);
        let mut cols = self.cols.as_ptr().add(g.cols as usize + count * right);
        if width == 1 {
            by_size!(right, collect::<T>(x, first, count, u, cols, v), {
                for k in (first..first + count).rev() {
                    u = u.sub(right);
                    cols = cols.sub(right);
                    let y = *x.add(k) - dot(right, u, cols, x);
                    *x.add(k) = y * *v.add(k);
                }
            });
            return;
        }
        for m in (0..count).rev() {
            let first = first + m * width;
            let l = v.add(g.l as usize + m * g.l_len());
            u = u.sub(width * right);
            cols = cols.sub(right);
            for k in 0..width {
                let y = x.add(first + k);
                *y = *y - dot(right, u.add(k * right), cols, x);
            }
            for k in (0..width).rev() {
                let y = *x.add(first + k) * *v.add(first + k);
                *x.add(first + k) = y;
                subtract(k, y, l.add(k * g.height()), x.add(first));
            }
        }
    }

    /// Solve with the transpose of the group's part of U.
    ///
    /// # Safety
    /// As for `forward`.
    unsafe fn forward_transpose<T: Scalar>(&self, g: &Group, v: *const T, x: *mut T) {
        let (width, right) = (g.width as usize, g.right as usize);
        for m in 0..g.count as usize {
            let first = g.first as usize + m * width;
            let l = v.add(g.l as usize + m * g.l_len());
            for k in 0..width {
                let y = *x.add(first + k) * *v.add(first + k);
                *x.add(first + k) = y;
                for j in k + 1..width {
                    let z = x.add(first + j);
                    *z = (*z).sub_mul(*l.add(j * g.height() + k), y);
                }
            }
            // The rows of U are the columns of its transpose.
            let u = v.add(g.u as usize + m * width * right);
            let cols = self.cols.as_ptr().add(g.cols as usize + m * right);
            update(width, (u, right), (x.add(first), 1), x, cols, right, 1);
        }
    }

    /// Solve with the transpose of the group's part of L.
    ///
    /// # Safety
    /// As for `forward`.
    unsafe fn backward_transpose<T: Scalar>(&self, g: &Group, v: *const T, x: *mut T) {
        let (width, below, height) = (g.width as usize, g.below as usize, g.height());
        for m in (0..g.count as usize).rev() {
            let first = g.first as usize + m * width;
            let l = v.add(g.l as usize + m * g.l_len());
            let rows = self.rows.as_ptr().add(g.rows as usize + m * below);
            for k in (0..width).rev() {
                let col = l.add(k * height);
                let mut y = *x.add(first + k) - dot(below, col.add(height - below), rows, x);
                for i in k + 1..width {
                    y = y.sub_mul(*col.add(i), *x.add(first + i));
                }
                *x.add(first + k) = y;
            }
        }
    }
}

#[cfg(test)]
mod tests;
