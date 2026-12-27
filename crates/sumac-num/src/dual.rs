/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Forward-mode automatic differentiation.

use crate::lane::{Blend, F64s, Lane};
use crate::tracked::Tracked;
use core::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

/// A value together with its derivatives with respect to `N` chosen inputs.
/// The derivatives are exact, not finite differences.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dual<L, const N: usize> {
    pub v: L,
    pub d: [L; N],
}

impl<L: Lane, const N: usize> Dual<L, N> {
    /// A value that does not depend on any input.
    #[inline(always)]
    pub fn constant(v: L) -> Self {
        Dual { v, d: [L::splat(0.0); N] }
    }
    /// Input number `k`: its derivative with respect to itself is one. Inputs
    /// from `N` on have no derivative, so code written for any `N` computes
    /// values alone when `N` is 0.
    #[inline(always)]
    pub fn input(v: L, k: usize) -> Self {
        Dual { v, d: core::array::from_fn(|i| L::splat(if i == k { 1.0 } else { 0.0 })) }
    }
    /// Apply a function given its value and slope at `self.v`.
    #[inline(always)]
    pub fn chain(self, value: L, slope: L) -> Self {
        Dual { v: value, d: self.d.map(|x| x * slope) }
    }
    #[inline(always)]
    pub fn sqrt(self) -> Self {
        let s = self.v.sqrt();
        self.chain(s, L::splat(0.5) / s)
    }
    #[inline(always)]
    pub fn exp(self) -> Self {
        let e = self.v.exp();
        self.chain(e, e)
    }
    #[inline(always)]
    pub fn ln(self) -> Self {
        self.chain(self.v.ln(), self.v.recip())
    }
    /// `self` to a power that does not depend on the inputs, for positive `self`.
    #[inline(always)]
    pub fn powf(self, y: L) -> Self {
        let p = self.v.powf(y);
        self.chain(p, y * p / self.v)
    }
    #[inline(always)]
    pub fn recip(self) -> Self {
        let i = self.v.recip();
        self.chain(i, -(i * i))
    }
    #[inline(always)]
    pub fn sq(self) -> Self {
        self.chain(self.v * self.v, self.v + self.v)
    }
    #[inline(always)]
    pub fn abs(self) -> Self {
        let neg = self.v.is_lt(L::splat(0.0));
        Self::select(neg, -self, self)
    }
    #[inline(always)]
    pub fn min(self, o: Self) -> Self {
        Self::select(self.v.is_lt(o.v), self, o)
    }
    #[inline(always)]
    pub fn max(self, o: Self) -> Self {
        Self::select(self.v.is_gt(o.v), self, o)
    }
    #[inline(always)]
    pub fn select(m: L::Mask, t: Self, e: Self) -> Self {
        Dual { v: L::select(m, t.v, e.v), d: core::array::from_fn(|i| L::select(m, t.d[i], e.d[i])) }
    }
}

impl<L: Lane, const N: usize> Blend<L> for Dual<L, N> {
    #[inline(always)]
    fn blend(m: L::Mask, t: Self, e: Self) -> Self {
        Self::select(m, t, e)
    }
}

impl<L: Lane, const N: usize> Neg for Dual<L, N> {
    type Output = Self;
    #[inline(always)]
    fn neg(self) -> Self {
        Dual { v: -self.v, d: self.d.map(|x| -x) }
    }
}
impl<L: Lane, const N: usize> Add for Dual<L, N> {
    type Output = Self;
    #[inline(always)]
    fn add(self, o: Self) -> Self {
        Dual { v: self.v + o.v, d: core::array::from_fn(|i| self.d[i] + o.d[i]) }
    }
}
impl<L: Lane, const N: usize> Sub for Dual<L, N> {
    type Output = Self;
    #[inline(always)]
    fn sub(self, o: Self) -> Self {
        Dual { v: self.v - o.v, d: core::array::from_fn(|i| self.d[i] - o.d[i]) }
    }
}
impl<L: Lane, const N: usize> Mul for Dual<L, N> {
    type Output = Self;
    #[inline(always)]
    fn mul(self, o: Self) -> Self {
        Dual {
            v: self.v * o.v,
            d: core::array::from_fn(|i| self.d[i].mul_add(o.v, self.v * o.d[i])),
        }
    }
}
impl<L: Lane, const N: usize> Div for Dual<L, N> {
    type Output = Self;
    #[inline(always)]
    fn div(self, o: Self) -> Self {
        let inv = o.v.recip();
        let q = self.v * inv;
        Dual { v: q, d: core::array::from_fn(|i| (-q).mul_add(o.d[i], self.d[i]) * inv) }
    }
}
impl<L: Lane, const N: usize> AddAssign for Dual<L, N> {
    #[inline(always)]
    fn add_assign(&mut self, o: Self) {
        *self = *self + o;
    }
}
impl<L: Lane, const N: usize> SubAssign for Dual<L, N> {
    #[inline(always)]
    fn sub_assign(&mut self, o: Self) {
        *self = *self - o;
    }
}

// dual (op) lane
impl<L: Lane, const N: usize> Add<L> for Dual<L, N> {
    type Output = Self;
    #[inline(always)]
    fn add(self, o: L) -> Self {
        Dual { v: self.v + o, d: self.d }
    }
}
impl<L: Lane, const N: usize> Sub<L> for Dual<L, N> {
    type Output = Self;
    #[inline(always)]
    fn sub(self, o: L) -> Self {
        Dual { v: self.v - o, d: self.d }
    }
}
impl<L: Lane, const N: usize> Mul<L> for Dual<L, N> {
    type Output = Self;
    #[inline(always)]
    fn mul(self, o: L) -> Self {
        self.chain(self.v * o, o)
    }
}
impl<L: Lane, const N: usize> Div<L> for Dual<L, N> {
    type Output = Self;
    #[inline(always)]
    fn div(self, o: L) -> Self {
        let inv = o.recip();
        self.chain(self.v * inv, inv)
    }
}

// lane (op) dual, for each concrete lane type
macro_rules! lane_dual {
    ([$($g:tt)*] $l:ty) => {
        impl<$($g)* const N: usize> Add<Dual<$l, N>> for $l {
            type Output = Dual<$l, N>;
            #[inline(always)]
            fn add(self, o: Dual<$l, N>) -> Dual<$l, N> {
                Dual { v: self + o.v, d: o.d }
            }
        }
        impl<$($g)* const N: usize> Sub<Dual<$l, N>> for $l {
            type Output = Dual<$l, N>;
            #[inline(always)]
            fn sub(self, o: Dual<$l, N>) -> Dual<$l, N> {
                Dual { v: self - o.v, d: o.d.map(|x| -x) }
            }
        }
        impl<$($g)* const N: usize> Mul<Dual<$l, N>> for $l {
            type Output = Dual<$l, N>;
            #[inline(always)]
            fn mul(self, o: Dual<$l, N>) -> Dual<$l, N> {
                o.chain(self * o.v, self)
            }
        }
        impl<$($g)* const N: usize> Div<Dual<$l, N>> for $l {
            type Output = Dual<$l, N>;
            #[inline(always)]
            fn div(self, o: Dual<$l, N>) -> Dual<$l, N> {
                let inv = <$l as Lane>::recip(o.v);
                let q = self * inv;
                o.chain(q, -(q * inv))
            }
        }
    };
}
lane_dual!([] f64);
lane_dual!([const W: usize,] F64s<W>);
lane_dual!([L: Lane, const K: usize,] Tracked<L, K>);
