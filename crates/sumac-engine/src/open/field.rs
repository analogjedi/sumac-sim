/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Numbers without rounding: the integers modulo the prime 2^61 - 1.
//!
//! Whether equations have a unique solution is a question about a rank, and rounded
//! numbers do not answer it: what should be zero comes out as 1e-17. In a finite field
//! zero is zero. Every number of the netlist has an exact image there, as it was written:
//! 0.001 S takes back just what 1 kOhm gives, although no double is a thousandth. Numbers
//! that nobody knows yet, like the slopes of a transistor, are represented by random
//! ones. A result that is not zero then proves that it is not zero in general. One that
//! is zero is so by accident with a probability of about 1e-18 for each comparison.

use sumac_num::math::fma;
use sumac_sparse::Scalar;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::{Add, Div, Mul, Neg, Sub};

/// 2^61 - 1.
const P: u64 = (1 << 61) - 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Exact(u64);

impl Exact {
    fn reduced(x: u128) -> Exact {
        // 2^61 is 1.
        let x = (x & P as u128) + (x >> 61);
        let x = (x as u64 & P) + (x >> 61) as u64;
        Exact(if x >= P { x - P } else { x })
    }

    /// A number that depends on nothing but these three, and is not zero.
    pub fn random(a: u64, b: u64, c: u64) -> Exact {
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        for k in [a, b, c] {
            x = (x ^ k).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            x = (x ^ (x >> 30)).wrapping_mul(0x94d0_49bb_1331_11eb);
            x ^= x >> 31;
        }
        Exact(1 + x % (P - 1))
    }

    fn power(self, mut e: u64) -> Exact {
        let (mut result, mut square) = (Exact(1), self);
        while e > 0 {
            if e & 1 == 1 {
                result = result * square;
            }
            square = square * square;
            e >>= 1;
        }
        result
    }

    /// Zero has none; it gives zero.
    fn inverse(self) -> Exact {
        // Fermat.
        self.power(P - 2)
    }

    /// The double itself, to the last of its binary digits.
    pub fn binary(x: f64) -> Exact {
        let bits = x.to_bits();
        let (exponent, fraction) = (bits >> 52 & 0x7ff, bits & ((1 << 52) - 1));
        let (mantissa, power) = if exponent == 0 { (fraction, -1074) } else { (fraction | 1 << 52, exponent as i64 - 1075) };
        // Powers of two repeat after 61.
        let size = Exact(mantissa) * Exact(1 << power.rem_euclid(61));
        if x.is_sign_negative() {
            -size
        } else {
            size
        }
    }

    /// The decimal number of up to 12 digits that became this double, if there is one, and
    /// how many digits it has. A calculation may have changed the last bits.
    fn decimal(x: f64) -> Option<(u32, Exact)> {
        if !x.is_normal() {
            return None;
        }
        let size = x.abs();
        // With 12 digits in front of the point. The logarithm of the power of two below it
        // may be too small by one.
        let mut power = (((size.to_bits() >> 52) as i32 - 1023) * 30103).div_euclid(100_000) - 11;
        if times_ten_to(size, -power) >= 1e12 {
            power += 1;
        }
        let whole = times_ten_to(size, -power);
        let mut digits = whole.round() as u64;
        if !((whole - whole.round()).abs() < 0.005 && digits > 0) {
            return None;
        }
        while digits % 10 == 0 {
            digits /= 10;
            power += 1;
        }
        if (times_ten_to(digits as f64, power) / size - 1.0).abs() > 5e-16 {
            return None;
        }
        let ten = if power < 0 { TENTH } else { Exact(10) };
        let size = Exact(digits) * ten.power(power.unsigned_abs() as u64);
        Some((digits.ilog10() + 1, if x < 0.0 { -size } else { size }))
    }
}

/// The inverse of ten.
const TENTH: Exact = Exact(2075258708292324556);

/// `x 10^power`, correctly rounded if both are of a common size.
fn times_ten_to(mut x: f64, power: i32) -> f64 {
    // Up to the last of these, doubles are exact.
    const TENS: [f64; 23] = [
        1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18, 1e19, 1e20,
        1e21, 1e22,
    ];
    let mut left = power.unsigned_abs() as usize;
    while left > 0 {
        let step = left.min(22);
        x = if power < 0 { x / TENS[step] } else { x * TENS[step] };
        left -= step;
    }
    x
}

impl Add for Exact {
    type Output = Exact;
    #[inline(always)]
    fn add(self, o: Exact) -> Exact {
        let s = self.0 + o.0;
        Exact(if s >= P { s - P } else { s })
    }
}
impl Sub for Exact {
    type Output = Exact;
    #[inline(always)]
    fn sub(self, o: Exact) -> Exact {
        Exact(if self.0 >= o.0 { self.0 - o.0 } else { self.0 + P - o.0 })
    }
}
impl Mul for Exact {
    type Output = Exact;
    #[inline(always)]
    fn mul(self, o: Exact) -> Exact {
        Exact::reduced(self.0 as u128 * o.0 as u128)
    }
}
impl Div for Exact {
    type Output = Exact;
    fn div(self, o: Exact) -> Exact {
        self * o.inverse()
    }
}
impl Neg for Exact {
    type Output = Exact;
    #[inline(always)]
    fn neg(self) -> Exact {
        Exact(0) - self
    }
}

impl From<f64> for Exact {
    /// The number that was written, or one divided by it, as for a resistor. What has more
    /// digits was computed, and its double is all that there is.
    fn from(x: f64) -> Exact {
        if x.abs() < 1e15 && x.fract() == 0.0 {
            return Exact::binary(x);
        }
        // A number may have few digits by chance, one in a thousand 12 of them.
        let written = Exact::decimal(x);
        if let Some((1..=6, x)) = written {
            return x;
        }
        let inverse = Exact::decimal(1.0 / x).map(|(digits, x)| (digits, x.inverse()));
        written.into_iter().chain(inverse).min_by_key(|w| w.0).map_or_else(|| Exact::binary(x), |w| w.1)
    }
}

/// With all sizes equal, pivots are chosen by the structure alone, and what is left over
/// in an equation is nothing or a defect.
impl Scalar for Exact {
    const ZERO: Exact = Exact(0);
    const ONE: Exact = Exact(1);
    fn from_real(x: f64) -> Exact {
        Exact::binary(x)
    }
    #[inline(always)]
    fn magnitude(self) -> f64 {
        if self.0 == 0 {
            0.0
        } else {
            1.0
        }
    }
    fn times(self, x: f64) -> Exact {
        self * Exact::binary(x)
    }
    #[inline(always)]
    fn sub_mul_noting(self, a: Exact, b: Exact, _: &mut Exact) -> Exact {
        self - a * b
    }
    const FAST: f64 = <f64 as Scalar>::FAST;
    const SLOW: f64 = <f64 as Scalar>::SLOW;
    const ALLOW: f64 = <f64 as Scalar>::ALLOW;
}

/// A double and what rounding took from it, which makes 32 digits. In the equations of an
/// island a conductance of 1 pS can stand beside 1 S and disappear again when both go into
/// a weight. With 16 digits few of its own were left.
#[derive(Clone, Copy, Debug, Default)]
struct Twice {
    all: f64,
    lost: f64,
}

impl Twice {
    fn sum(a: f64, b: f64) -> Twice {
        let all = a + b;
        let of_b = all - a;
        Twice { all, lost: (a - (all - of_b)) + (b - of_b) }
    }
    /// The same if `a` is the larger one.
    fn joined(a: f64, b: f64) -> Twice {
        let all = a + b;
        Twice { all, lost: b - (all - a) }
    }
    fn plus(self, o: Twice) -> Twice {
        let (large, small) = (Twice::sum(self.all, o.all), Twice::sum(self.lost, o.lost));
        let first = Twice::joined(large.all, large.lost + small.all);
        Twice::joined(first.all, first.lost + small.lost)
    }
    fn times(self, o: Twice) -> Twice {
        let all = self.all * o.all;
        Twice::joined(all, fma(self.all, o.all, -all) + (self.all * o.lost + self.lost * o.all))
    }
    fn over(self, o: Twice) -> Twice {
        let first = self.all / o.all;
        let left = self.plus(-o.times(first.into()));
        let second = left.all / o.all;
        let left = left.plus(-o.times(second.into()));
        Twice::joined(first, second).plus((left.all / o.all).into())
    }
}
impl From<f64> for Twice {
    fn from(x: f64) -> Twice {
        Twice { all: x, lost: 0.0 }
    }
}
impl Neg for Twice {
    type Output = Twice;
    fn neg(self) -> Twice {
        Twice { all: -self.all, lost: -self.lost }
    }
}

/// A number in two worlds that differ in everything that nobody knows yet, and as a
/// double. If it is the same in both, it depends on nothing of that kind, and the double
/// is what it really is but for rounding.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Twin {
    worlds: [Exact; 2],
    value: Twice,
}

impl Twin {
    /// A number that nobody knows, one for each `a`, `b` and `c`, of about this size.
    pub fn unknown(a: u64, b: u64, c: u64, size: f64) -> Twin {
        let worlds = [Exact::random(a, b, c), Exact::random(a, b, !c)];
        Twin { worlds, value: (size * (0.5 + worlds[0].0 as f64 / P as f64)).into() }
    }

    /// The number that belongs to the double `x` in everyone's eyes, but whose exact value
    /// is not that of the double: the square root of two, for example.
    pub fn named(a: u64, x: f64) -> Twin {
        Twin { worlds: [Exact::random(a, x.to_bits(), 0); 2], value: x.into() }
    }

    /// The double itself, to the last of its binary digits.
    pub fn binary(x: f64) -> Twin {
        Twin { worlds: [Exact::binary(x); 2], value: x.into() }
    }

    /// What a function makes of its arguments. `a` tells functions apart, and `value` is
    /// what it gives for the doubles.
    pub fn made(a: u64, of: &[Twin], value: f64) -> Twin {
        let worlds = [0, 1].map(|w| {
            let mut hash = DefaultHasher::new();
            of.iter().for_each(|x| x.worlds[w].hash(&mut hash));
            Exact::random(a, hash.finish(), 0)
        });
        Twin { worlds, value: if value.is_finite() { value } else { 1.0 }.into() }
    }

    pub fn is_zero(self) -> bool {
        self.worlds == [Exact::ZERO; 2]
    }

    /// The double, if it depends on nothing unknown. Small whole numbers are exact.
    pub fn known(self) -> Option<f64> {
        let whole = self.value().round();
        let is_whole = whole.abs() < 1e6 && self.worlds[0] == whole.into();
        let finite = self.value().is_finite();
        (self.worlds[0] == self.worlds[1] && finite).then_some(if is_whole { whole } else { self.value() })
    }

    /// The double, whatever it depends on.
    pub fn value(self) -> f64 {
        self.value.all
    }

    fn with(self, o: Twin, exact: impl Fn(Exact, Exact) -> Exact, value: Twice) -> Twin {
        let worlds = [0, 1].map(|w| exact(self.worlds[w], o.worlds[w]));
        // What is zero is not a rounding error.
        Twin { worlds, value: if worlds == [Exact::ZERO; 2] { 0.0.into() } else { value } }
    }
}

impl From<f64> for Twin {
    fn from(x: f64) -> Twin {
        Twin { worlds: [x.into(); 2], value: x.into() }
    }
}
/// One world is enough to see whether something is zero.
impl From<Twin> for Exact {
    fn from(x: Twin) -> Exact {
        x.worlds[0]
    }
}

impl PartialEq for Twin {
    fn eq(&self, o: &Twin) -> bool {
        self.worlds == o.worlds
    }
}
impl Add for Twin {
    type Output = Twin;
    fn add(self, o: Twin) -> Twin {
        self.with(o, |a, b| a + b, self.value.plus(o.value))
    }
}
impl Sub for Twin {
    type Output = Twin;
    fn sub(self, o: Twin) -> Twin {
        self.with(o, |a, b| a - b, self.value.plus(-o.value))
    }
}
/// Most factors in the search for laws are zero, and those cost next to nothing.
impl Mul for Twin {
    type Output = Twin;
    fn mul(self, o: Twin) -> Twin {
        if self.is_zero() || o.is_zero() {
            return Twin::ZERO;
        }
        self.with(o, |a, b| a * b, self.value.times(o.value))
    }
}
impl Div for Twin {
    type Output = Twin;
    fn div(self, o: Twin) -> Twin {
        self.with(o, |a, b| a / b, self.value.over(o.value))
    }
}
impl Neg for Twin {
    type Output = Twin;
    fn neg(self) -> Twin {
        Twin { worlds: self.worlds.map(|w| -w), value: -self.value }
    }
}

/// The exact numbers say what is zero, the double how large the rest is.
impl Scalar for Twin {
    const ZERO: Twin = Twin { worlds: [Exact::ZERO; 2], value: Twice { all: 0.0, lost: 0.0 } };
    const ONE: Twin = Twin { worlds: [Exact::ONE; 2], value: Twice { all: 1.0, lost: 0.0 } };
    fn from_real(x: f64) -> Twin {
        Twin::binary(x)
    }
    fn magnitude(self) -> f64 {
        if self.is_zero() {
            0.0
        } else {
            self.value().abs().max(f64::MIN_POSITIVE)
        }
    }
    fn times(self, x: f64) -> Twin {
        if self.is_zero() {
            self
        } else {
            self * Twin::binary(x)
        }
    }
    fn sub_mul_noting(self, a: Twin, b: Twin, _: &mut Twin) -> Twin {
        self - a * b
    }
    const FAST: f64 = <f64 as Scalar>::FAST;
    const SLOW: f64 = <f64 as Scalar>::SLOW;
    const ALLOW: f64 = <f64 as Scalar>::ALLOW;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubles_keep_their_sums_and_products() {
        let e = Exact::binary;
        assert_eq!(e(0.75) + e(-0.25), e(0.5));
        assert_eq!(e(1e-3) * e(8.0), e(8e-3));
        assert_eq!(e(3.0) / e(8.0), e(0.375));
        assert_eq!(e(5e-324) * e(2f64.powi(1000)), e(5e-324 * 2f64.powi(1000)));
        assert_eq!(e(f64::MAX) - e(f64::MAX), Exact::ZERO);
        assert_eq!(e(-0.0), Exact::ZERO);
        // Rounding errors are seen.
        assert_ne!(e(0.1) + e(0.2), e(0.3));
        assert_ne!(e(0.1) + e(0.2), e(0.1 + 0.2));
        for (a, b) in [(1.7e-19, 3.3e21), (5.5, -1e-300), (-2.25, 1e10)] {
            assert_eq!(e(a) * e(b) / e(b), e(a));
            assert_eq!((e(a) + e(b)) - e(b), e(a));
        }
    }

    #[test]
    fn numbers_are_what_was_written() {
        let e = Exact::from;
        assert_eq!(e(0.1) + e(0.2), e(0.3));
        assert_eq!(e(-1.1e-3) * e(1e3), e(-1.1));
        assert_eq!(e(4.7e-12) / e(4.7e15), e(1e-27));
        // Resistors are given, and their conductances are computed.
        // The third one has a decimal number of 12 digits beside it.
        for r in [1e3, 3e3, 1.23456789e12, -7.0, 47e-3, 0.1, 1e-12, 98765.4321] {
            assert_eq!(e(1.0 / r) * e(r), Exact(1), "{r}");
        }
        assert_eq!(e(1.0 / 3.0) + e(1.0 / 6.0), e(0.5));
        assert_eq!(TENTH * e(1e3), e(1e2));
        for power in -30i32..=30 {
            let ten = if power < 0 { TENTH } else { Exact(10) }.power(power.unsigned_abs() as u64);
            for digits in [1u64, 25, 100000000001, 999999999999] {
                let x: f64 = format!("{digits}e{power}").parse().unwrap();
                assert_eq!(Exact::decimal(x), Some((digits.ilog10() + 1, Exact(digits) * ten)), "{x}");
            }
        }
        // What was computed, or written with all digits, is what the double says.
        for x in [0.333333333333333, 1.000000000000001, std::f64::consts::PI, 1.0 / std::f64::consts::PI, 2f64.powi(-60)] {
            assert_eq!(e(x), Exact::binary(x), "{x}");
            assert_eq!(e(-x), -e(x), "{x}");
        }
        for x in [0.0, -0.0, 5e-324, f64::MIN_POSITIVE, f64::MAX, 1e308, 1e-307, 1e-320] {
            assert_eq!(e(x) + e(-x), Exact::ZERO, "{x}");
            assert_eq!(e(x) == Exact::ZERO, x == 0.0, "{x}");
        }
    }

    #[test]
    fn random_numbers_depend_on_all_that_they_are_made_from() {
        let r = Exact::random;
        assert_eq!(r(1, 2, 3), r(1, 2, 3));
        for other in [r(1, 2, 4), r(1, 3, 3), r(2, 2, 3), r(3, 2, 1), Exact::ZERO] {
            assert_ne!(other, r(1, 2, 3));
        }
    }

    #[test]
    fn what_depends_on_nothing_unknown_has_a_value() {
        let (gm, third): (Twin, Twin) = (Twin::unknown(1, 2, 3, 1e-3), Twin::from(1.0) / 3.0.into());
        assert!(gm.known().is_none() && (gm * third).known().is_none());
        assert!(gm.value() > 0.4e-3 && gm.value() < 1.6e-3);
        assert_eq!((gm * third / gm).known().map(|x| (x - 1.0 / 3.0).abs() < 1e-15), Some(true));
        assert_eq!((third * 3.0.into()).known(), Some(1.0));
        // A small one comes out whole from beside a large one, although neither is a double.
        let small: Twin = 1e-13.into();
        let same = |x: Twin| assert!((x / small).known().is_some_and(|r| (r - 1.0).abs() < 1e-15), "{x:?}");
        same((small + third) - third);
        same((small * gm / third + gm) / gm * third - third);
        // Zero is zero, and what is not may be too small for a double.
        let rounded = third - Twin::binary(1.0 / 3.0);
        assert!((third + gm - gm - third).is_zero() && (third + gm - gm - third).value() == 0.0);
        assert!(!rounded.is_zero() && rounded.magnitude() > 0.0);
        // A function of what is known is known.
        let [a, b] = [Twin::from(4.0), gm].map(|x| Twin::made(7, &[x], x.value().sqrt()));
        assert_eq!((a.known(), b.known()), (Some(2.0), None));
        assert_eq!(a, Twin::made(7, &[4.0.into()], 2.0));
        assert_ne!(a, Twin::made(8, &[4.0.into()], 2.0));
    }
}
