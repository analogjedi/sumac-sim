/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use sumac_num::{math::fma, C64};
use std::ops::{Add, Div, Mul, Neg, Sub};

/// A matrix entry: real for DC and transient, complex for AC and noise.
pub trait Scalar:
    Copy
    + Default
    + Send
    + Sync
    + PartialEq
    + 'static
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
{
    const ZERO: Self;
    const ONE: Self;
    fn from_real(x: f64) -> Self;
    /// Size used to compare pivots. For complex numbers any norm equivalent to
    /// the modulus will do.
    fn magnitude(self) -> f64;
    /// Complex conjugate; a real number is its own.
    #[inline(always)]
    fn conj(self) -> Self {
        self
    }
    /// `self * x` for a real number `x`.
    fn times(self, x: f64) -> Self;
    /// `self - a * b`, the step that elimination consists of.
    #[inline(always)]
    fn sub_mul(self, a: Self, b: Self) -> Self {
        self - a * b
    }
    /// The same, adding what rounding has taken away to `lost`. A long sum plus what
    /// it has lost is as good as one in twice the precision (Ogita, Rump and Oishi,
    /// SIAM J. Sci. Comput. 26, 2005).
    fn sub_mul_noting(self, a: Self, b: Self, lost: &mut Self) -> Self;

    /// What may be missing from an equation, relative to the sum of the magnitudes of
    /// its terms, for the quick test of a solution and for the one with twice the
    /// digits. The promise is [`Lu::LIMIT`](crate::Lu::LIMIT), 256 units of rounding.
    /// These are lower by what each test cannot see: the first by 33 units for real
    /// numbers, whose products take one operation, and by 65 for complex ones. The rest
    /// is what a scaling may have done to entries near the smallest number.
    #[doc(hidden)]
    const FAST: f64;
    #[doc(hidden)]
    const SLOW: f64;
    /// How many of the smallest numbers a scaled entry may be off where the scaling has
    /// taken digits from it, and a good measure more.
    #[doc(hidden)]
    const ALLOW: f64;
}

/// Unit of rounding, 2^-53.
const UNIT: f64 = 0.5 * f64::EPSILON;

impl Scalar for f64 {
    const ZERO: f64 = 0.0;
    const ONE: f64 = 1.0;
    const FAST: f64 = 220.0 * UNIT;
    const SLOW: f64 = 253.0 * UNIT;
    const ALLOW: f64 = 1.0;
    #[inline(always)]
    fn from_real(x: f64) -> f64 {
        x
    }
    #[inline(always)]
    fn magnitude(self) -> f64 {
        self.abs()
    }
    #[inline(always)]
    fn times(self, x: f64) -> f64 {
        self * x
    }
    #[inline(always)]
    fn sub_mul(self, a: f64, b: f64) -> f64 {
        fma(-a, b, self)
    }
    #[inline(always)]
    fn sub_mul_noting(self, a: f64, b: f64, lost: &mut f64) -> f64 {
        let product = -a * b;
        let sum = self + product;
        let added = sum - self;
        *lost += ((self - (sum - added)) + (product - added)) + fma(-a, b, -product);
        sum
    }
}

impl Scalar for C64 {
    const ZERO: C64 = C64::ZERO;
    const ONE: C64 = C64::ONE;
    const FAST: f64 = 180.0 * UNIT;
    const SLOW: f64 = 246.0 * UNIT;
    const ALLOW: f64 = 8.0;
    #[inline(always)]
    fn from_real(x: f64) -> C64 {
        C64::from(x)
    }
    #[inline(always)]
    fn magnitude(self) -> f64 {
        self.re.abs() + self.im.abs()
    }
    #[inline(always)]
    fn conj(self) -> C64 {
        C64::conj(self)
    }
    #[inline(always)]
    fn times(self, x: f64) -> C64 {
        C64 { re: self.re * x, im: self.im * x }
    }
    #[inline(always)]
    fn sub_mul(self, a: C64, b: C64) -> C64 {
        C64 {
            re: fma(a.im, b.im, fma(-a.re, b.re, self.re)),
            im: fma(-a.im, b.re, fma(-a.re, b.im, self.im)),
        }
    }
    #[inline(always)]
    fn sub_mul_noting(self, a: C64, b: C64, lost: &mut C64) -> C64 {
        C64 {
            re: self.re.sub_mul_noting(a.re, b.re, &mut lost.re).sub_mul_noting(-a.im, b.im, &mut lost.re),
            im: self.im.sub_mul_noting(a.re, b.im, &mut lost.im).sub_mul_noting(a.im, b.re, &mut lost.im),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The large terms cancel, and an ordinary sum loses the small ones.
    #[test]
    fn a_sum_and_what_it_has_lost_are_accurate() {
        let terms = [(1e17, 3.0), (0.1, 0.1), (-1e17, 3.0), (1.0 / 3.0, 3.0)];
        let exact = -0.01;
        let (mut sum, mut lost) = (1.0, 0.0);
        let (mut complex, mut complex_lost) = (C64::new(0.0, 1.0), C64::ZERO);
        for (a, b) in terms {
            sum = sum.sub_mul_noting(a, b, &mut lost);
            complex = complex.sub_mul_noting(C64::new(0.0, a), C64::from(b), &mut complex_lost);
        }
        assert!((sum + lost - exact).abs() < 1e-14, "{}", sum + lost);
        assert!((complex + complex_lost - C64::new(0.0, exact)).abs() < 1e-14);
        assert!((terms.iter().fold(1.0, |s: f64, &(a, b)| s.sub_mul(a, b)) - exact).abs() > 1e-3);
    }

    /// The square of 1 + 2^-30 needs 61 digits. The last of them is all that is left
    /// here, and it is there only if the product and its rounding error are computed
    /// with an operation that rounds once.
    #[test]
    fn the_rounding_error_of_a_product_is_exact() {
        let a = 1.0 + 2f64.powi(-30);
        let missing = -2f64.powi(-60);
        let mut lost = 0.0;
        assert_eq!((a * a).sub_mul_noting(a, a, &mut lost) + lost, missing);
        let (one, i) = (C64::from(a), C64::new(0.0, a));
        let (re, im) = (C64::new(missing, 0.0), C64::new(0.0, missing));
        for (x, y, missing) in [(one, one, re), (one, i, im), (i, one, im), (i, i, -re)] {
            let mut lost = C64::ZERO;
            assert_eq!((x * y).sub_mul_noting(x, y, &mut lost) + lost, missing);
        }
    }
}
