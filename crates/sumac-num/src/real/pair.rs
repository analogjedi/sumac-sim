/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A number as the sum of two: about 106 bits.
//!
//! The operations and the bounds of their errors, as multiples of u^2 = 2^-106 of the
//! result, are those of Joldes, Muller and Popescu, "Tight and rigorous error bounds for
//! basic building blocks of double-word arithmetic", ACM Trans. Math. Softw. 44, 2017; the
//! square root is from Lefevre et al., "Accurate calculation of Euclidean norms using
//! double-word arithmetic", ACM Trans. Math. Softw. 49, 2023.

use crate::math::fma;
use core::ops::{Add, Div, Mul, Neg, Sub};

/// `hi + lo`, where `hi` is that sum rounded to one number.
#[derive(Clone, Copy, Debug)]
pub struct Pair {
    pub hi: f64,
    pub lo: f64,
}

/// 2^k for the exponents of ordinary numbers.
pub fn power(k: i32) -> f64 {
    debug_assert!((-1022..=1023).contains(&k), "2^{k}");
    f64::from_bits(((1023 + k) as u64) << 52)
}

impl Pair {
    pub const ONE: Pair = Pair::new(1.0, 0.0);

    pub const fn new(hi: f64, lo: f64) -> Pair {
        Pair { hi, lo }
    }

    /// The sum of any two numbers, exactly.
    #[inline(always)]
    pub fn sum(a: f64, b: f64) -> Pair {
        let hi = a + b;
        let b_there = hi - a;
        let a_there = hi - b_there;
        Pair { hi, lo: (a - a_there) + (b - b_there) }
    }

    /// The same if `a` is the larger one, or zero.
    #[inline(always)]
    fn ordered(a: f64, b: f64) -> Pair {
        let hi = a + b;
        Pair { hi, lo: b - (hi - a) }
    }

    /// The product of two numbers, exactly unless it is near the smallest one.
    #[inline(always)]
    pub fn product(a: f64, b: f64) -> Pair {
        let hi = a * b;
        Pair { hi, lo: fma(a, b, -hi) }
    }

    /// Square root, zero included. Error below 3.2 u^2.
    pub fn sqrt(self) -> Pair {
        let hi = self.hi.sqrt();
        if hi == 0.0 {
            return Pair { hi, lo: 0.0 };
        }
        Pair::ordered(hi, (fma(-hi, hi, self.hi) + self.lo) / (2.0 * hi))
    }

    /// Times 2^k, for a result that is no smaller than 2^-900: exactly.
    pub fn times_power(self, k: i32) -> Pair {
        let (a, b) = (power(k / 2), power(k - k / 2));
        Pair { hi: self.hi * a * b, lo: self.lo * a * b }
    }

    /// Times 2^k as one number, rounded once, also where that is subnormal. The pair is
    /// to be between 2^-100 and 2^100.
    pub fn scaled(self, k: i32) -> f64 {
        let k = k.clamp(-2044, 2044);
        let times = |x: f64| x * power(k / 2) * power(k - k / 2);
        // The smallest ordinary number, in units before the scaling.
        let least = if k < -900 { power(-1022 - k).copysign(self.hi) } else { 0.0 };
        if self.hi.abs() >= least.abs() {
            return times(self.hi);
        }
        // From here to its double neighbours are as far apart as subnormal numbers. So
        // adding it rounds in the right place, and taking it away is exact.
        let sum = Pair::sum(least, self.hi);
        times((sum.hi + (sum.lo + self.lo)) - least)
    }
}

impl From<f64> for Pair {
    #[inline(always)]
    fn from(x: f64) -> Pair {
        Pair { hi: x, lo: 0.0 }
    }
}

impl Neg for Pair {
    type Output = Pair;
    #[inline(always)]
    fn neg(self) -> Pair {
        Pair { hi: -self.hi, lo: -self.lo }
    }
}

/// Error below 3 u^2.
impl Add for Pair {
    type Output = Pair;
    #[inline(always)]
    fn add(self, o: Pair) -> Pair {
        let s = Pair::sum(self.hi, o.hi);
        let t = Pair::sum(self.lo, o.lo);
        let v = Pair::ordered(s.hi, s.lo + t.hi);
        Pair::ordered(v.hi, t.lo + v.lo)
    }
}

impl Sub for Pair {
    type Output = Pair;
    #[inline(always)]
    fn sub(self, o: Pair) -> Pair {
        self + -o
    }
}

/// Error below 2 u^2.
impl Add<f64> for Pair {
    type Output = Pair;
    #[inline(always)]
    fn add(self, y: f64) -> Pair {
        let s = Pair::sum(self.hi, y);
        Pair::ordered(s.hi, self.lo + s.lo)
    }
}

/// Error below 4 u^2.
impl Mul for Pair {
    type Output = Pair;
    #[inline(always)]
    fn mul(self, o: Pair) -> Pair {
        let p = Pair::product(self.hi, o.hi);
        let across = fma(self.lo, o.hi, fma(self.hi, o.lo, self.lo * o.lo));
        Pair::ordered(p.hi, p.lo + across)
    }
}

/// Error below 2 u^2.
impl Mul<f64> for Pair {
    type Output = Pair;
    #[inline(always)]
    fn mul(self, y: f64) -> Pair {
        let p = Pair::product(self.hi, y);
        Pair::ordered(p.hi, fma(self.lo, y, p.lo))
    }
}

/// Error below 15 u^2.
impl Div for Pair {
    type Output = Pair;
    #[inline(always)]
    fn div(self, o: Pair) -> Pair {
        let hi = self.hi / o.hi;
        let r = o * hi;
        Pair::ordered(hi, ((self.hi - r.hi) + (self.lo - r.lo)) / o.hi)
    }
}
