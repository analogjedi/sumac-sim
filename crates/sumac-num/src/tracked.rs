/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A lane that carries its slopes along.

use crate::dual::Dual;
use crate::lane::{Blend, Lane};
use core::marker::PhantomData;
use core::ops::{Add, AddAssign, Div, Mul, MulAssign, Neg, Sub, SubAssign};

/// A lane that knows how it depends on `N` further quantities, such as the temperature.
///
/// Equations written for any [`Lane`] can be run with it unchanged. A `Dual<Tracked<L, 1>, V>`
/// has the slopes with respect to `V` voltages, and its value has the slope with respect to the
/// temperature: the slopes of the slopes come along, and the compiler drops them where nobody
/// reads them. The values are those that `L` itself gives, to the last bit.
#[derive(Clone, Copy, Debug)]
pub struct Tracked<L, const N: usize>(pub Dual<L, N>);

impl<L: Lane, const N: usize> Tracked<L, N> {
    /// A value that depends on none of these quantities.
    #[inline(always)]
    pub fn constant(v: L) -> Self {
        Tracked(Dual::constant(v))
    }
    #[inline(always)]
    fn with(v: L, slope: impl Fn(usize) -> L) -> Self {
        Tracked(Dual { v, d: core::array::from_fn(slope) })
    }
}

impl<L: Lane, const N: usize> Neg for Tracked<L, N> {
    type Output = Self;
    #[inline(always)]
    fn neg(self) -> Self {
        Tracked(-self.0)
    }
}
impl<L: Lane, const N: usize> Add for Tracked<L, N> {
    type Output = Self;
    #[inline(always)]
    fn add(self, o: Self) -> Self {
        Tracked(self.0 + o.0)
    }
}
impl<L: Lane, const N: usize> Sub for Tracked<L, N> {
    type Output = Self;
    #[inline(always)]
    fn sub(self, o: Self) -> Self {
        Tracked(self.0 - o.0)
    }
}
impl<L: Lane, const N: usize> Mul for Tracked<L, N> {
    type Output = Self;
    #[inline(always)]
    fn mul(self, o: Self) -> Self {
        Tracked(self.0 * o.0)
    }
}
impl<L: Lane, const N: usize> Div for Tracked<L, N> {
    type Output = Self;
    #[inline(always)]
    fn div(self, o: Self) -> Self {
        // Not the quotient of two `Dual`, which multiplies with the inverse and may round
        // otherwise than `L` does.
        let (v, inv) = (self.0.v / o.0.v, o.0.v.recip());
        Self::with(v, |i| (-v).mul_add(o.0.d[i], self.0.d[i]) * inv)
    }
}
impl<L: Lane, const N: usize> Add<f64> for Tracked<L, N> {
    type Output = Self;
    #[inline(always)]
    fn add(self, o: f64) -> Self {
        Self::with(self.0.v + o, |i| self.0.d[i])
    }
}
impl<L: Lane, const N: usize> Sub<f64> for Tracked<L, N> {
    type Output = Self;
    #[inline(always)]
    fn sub(self, o: f64) -> Self {
        Self::with(self.0.v - o, |i| self.0.d[i])
    }
}
impl<L: Lane, const N: usize> Mul<f64> for Tracked<L, N> {
    type Output = Self;
    #[inline(always)]
    fn mul(self, o: f64) -> Self {
        Self::with(self.0.v * o, |i| self.0.d[i] * o)
    }
}
impl<L: Lane, const N: usize> Div<f64> for Tracked<L, N> {
    type Output = Self;
    #[inline(always)]
    fn div(self, o: f64) -> Self {
        Self::with(self.0.v / o, |i| self.0.d[i] / o)
    }
}
impl<L: Lane, const N: usize> AddAssign for Tracked<L, N> {
    #[inline(always)]
    fn add_assign(&mut self, o: Self) {
        *self = *self + o;
    }
}
impl<L: Lane, const N: usize> SubAssign for Tracked<L, N> {
    #[inline(always)]
    fn sub_assign(&mut self, o: Self) {
        *self = *self - o;
    }
}
impl<L: Lane, const N: usize> MulAssign for Tracked<L, N> {
    #[inline(always)]
    fn mul_assign(&mut self, o: Self) {
        *self = *self * o;
    }
}

/// Lets the mask of `L` choose between two results `R` of an equation in `T`.
struct Chosen<R, T>(R, PhantomData<T>);
impl<L: Lane, const N: usize, R: Blend<Tracked<L, N>>> Blend<L> for Chosen<R, Tracked<L, N>> {
    #[inline(always)]
    fn blend(m: L::Mask, t: Self, e: Self) -> Self {
        Chosen(R::blend(m, t.0, e.0), PhantomData)
    }
}

impl<L: Lane, const N: usize> Lane for Tracked<L, N> {
    type Mask = L::Mask;
    #[inline(always)]
    fn splat(x: f64) -> Self {
        Self::constant(L::splat(x))
    }
    #[inline(always)]
    fn is_lt(self, o: Self) -> L::Mask {
        self.0.v.is_lt(o.0.v)
    }
    #[inline(always)]
    fn is_le(self, o: Self) -> L::Mask {
        self.0.v.is_le(o.0.v)
    }
    #[inline(always)]
    fn select(m: L::Mask, t: Self, e: Self) -> Self {
        Tracked(Dual::select(m, t.0, e.0))
    }
    #[inline(always)]
    fn cond<R: Blend<Self>>(m: L::Mask, t: impl FnOnce() -> R, e: impl FnOnce() -> R) -> R {
        L::cond::<Chosen<R, Self>>(m, || Chosen(t(), PhantomData), || Chosen(e(), PhantomData)).0
    }
    #[inline(always)]
    fn sqrt(self) -> Self {
        Tracked(self.0.sqrt())
    }
    #[inline(always)]
    fn exp(self) -> Self {
        Tracked(self.0.exp())
    }
    #[inline(always)]
    fn ln(self) -> Self {
        Tracked(self.0.ln())
    }
    #[inline(always)]
    fn abs(self) -> Self {
        let sign = L::select(self.0.v.is_lt(L::splat(0.0)), L::splat(-1.0), L::splat(1.0));
        Self::with(self.0.v.abs(), |i| self.0.d[i] * sign)
    }
    #[inline(always)]
    fn mul_add(self, a: Self, b: Self) -> Self {
        let v = self.0.v.mul_add(a.0.v, b.0.v);
        Self::with(v, |i| self.0.d[i].mul_add(a.0.v, self.0.v.mul_add(a.0.d[i], b.0.d[i])))
    }
    /// The exponent has to be a constant: its slopes are not looked at, because the logarithm
    /// that belongs to them has no value where `self` is 0. An exponent that does depend on
    /// something needs `(x.ln() * y).exp()`.
    #[inline(always)]
    fn powf(self, y: Self) -> Self {
        Tracked(self.0.powf(y.0.v))
    }
}

#[cfg(test)]
mod tests {
    use super::Tracked;
    use crate::{Blend, Dual, F64s, LaneWith, MaskOps};

    /// Something with every operation of a lane, the choice between two sides included.
    fn equation<L: LaneWith<Dual<L, 1>>>(p: L, v: Dual<L, 1>) -> Dual<L, 1>
    where
        Dual<L, 1>: Blend<L>,
    {
        let scale = (p.ln() * 1.7).exp() / (p.sqrt() + 0.3) - (-p).abs() / 7.0;
        let scale = scale.mul_add(p, p.powf(L::splat(-0.4))) * 2.0 - 0.1;
        let mut more = p.recip();
        more += p.sq();
        more -= L::splat(0.25);
        more *= p.min(L::splat(2.0)).max(L::splat(0.5));
        let small = p.is_lt(L::splat(1.0)).and(p.is_le(L::splat(0.1)).not());
        L::cond(small, || (v * scale).exp() / more, || scale * (v.sq() + more).sqrt() + p / (v.sq() + L::splat(1.0)))
    }

    /// The values are those of the lane inside, to the last bit, and the slopes those of finite
    /// differences, the slopes of the slopes included.
    #[test]
    fn values_stay_and_slopes_are_right() {
        type L = F64s<4>;
        let p = F64s([0.05, 0.7, 1.3, 9.0]);
        let v = Dual::<L, 1>::input(F64s([0.3, -0.8, 1.1, 0.2]), 0);
        let plain = equation(p, v);
        let lifted = Dual::<Tracked<L, 1>, 1>::input(Tracked::constant(v.v), 0);
        let tracked = equation(Tracked(Dual::input(p, 0)), lifted);
        assert_eq!(tracked.v.0.v, plain.v);
        assert_eq!(tracked.d[0].0.v, plain.d[0]);
        let h = 1e-6;
        let (up, down) = (equation(p + h, v), equation(p - h, v));
        for w in 0..4 {
            for (slope, up, down) in
                [(tracked.v.0.d[0], up.v, down.v), (tracked.d[0].0.d[0], up.d[0], down.d[0])]
            {
                let want = (up.0[w] - down.0[w]) / (2.0 * h);
                assert!((slope.0[w] - want).abs() < 1e-7 * (1.0 + want.abs()), "{} instead of {want}", slope.0[w]);
            }
        }
    }
}
