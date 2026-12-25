/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The [`Lane`] trait and its SIMD implementation.

use crate::math;
use core::ops::{Add, AddAssign, Div, Mul, MulAssign, Neg, Sub, SubAssign};

/// Logic on comparison results.
pub trait MaskOps: Copy + 'static {
    fn and(self, o: Self) -> Self;
    fn or(self, o: Self) -> Self;
    fn not(self) -> Self;
}

/// A number the model equations are written in: one value per instance in the
/// lane. See the crate documentation for the rules model code must follow.
pub trait Lane:
    Copy
    + 'static
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
    + Add<f64, Output = Self>
    + Sub<f64, Output = Self>
    + Mul<f64, Output = Self>
    + Div<f64, Output = Self>
    + AddAssign
    + SubAssign
    + MulAssign
{
    type Mask: MaskOps;

    fn splat(x: f64) -> Self;

    fn is_lt(self, o: Self) -> Self::Mask;
    fn is_le(self, o: Self) -> Self::Mask;
    #[inline(always)]
    fn is_gt(self, o: Self) -> Self::Mask {
        o.is_lt(self)
    }
    #[inline(always)]
    fn is_ge(self, o: Self) -> Self::Mask {
        o.is_le(self)
    }

    /// `t` where the mask is set, `e` elsewhere. Both are already computed.
    fn select(m: Self::Mask, t: Self, e: Self) -> Self;

    /// An `if`/`else` on lane values. Runs only the side that is needed when
    /// all lanes agree, and blends both sides when they do not, so neither
    /// closure may have side effects. A side may produce NaN or infinity for
    /// lanes that did not choose it.
    fn cond<R: Blend<Self>>(m: Self::Mask, t: impl FnOnce() -> R, e: impl FnOnce() -> R) -> R;

    fn sqrt(self) -> Self;
    fn exp(self) -> Self;
    fn ln(self) -> Self;
    fn abs(self) -> Self;
    /// `self * a + b`
    fn mul_add(self, a: Self, b: Self) -> Self;

    /// `self` to the power `y`, for positive `self`.
    #[inline(always)]
    fn powf(self, y: Self) -> Self {
        (self.ln() * y).exp()
    }
    #[inline(always)]
    fn min(self, o: Self) -> Self {
        Self::select(self.is_lt(o), self, o)
    }
    #[inline(always)]
    fn max(self, o: Self) -> Self {
        Self::select(self.is_gt(o), self, o)
    }
    #[inline(always)]
    fn sq(self) -> Self {
        self * self
    }
    #[inline(always)]
    fn recip(self) -> Self {
        Self::splat(1.0) / self
    }
}

/// Lane-by-lane choice between two results, for anything [`Lane::cond`] can
/// return: a lane, a [`crate::Dual`], or tuples and arrays of them.
pub trait Blend<L: Lane>: Sized {
    fn blend(m: L::Mask, t: Self, e: Self) -> Self;
}

impl<L: Lane> Blend<L> for L {
    #[inline(always)]
    fn blend(m: L::Mask, t: Self, e: Self) -> Self {
        L::select(m, t, e)
    }
}

impl<L: Lane, B: Blend<L> + Copy, const N: usize> Blend<L> for [B; N] {
    #[inline(always)]
    fn blend(m: L::Mask, t: Self, e: Self) -> Self {
        core::array::from_fn(|i| B::blend(m, t[i], e[i]))
    }
}

macro_rules! blend_tuple {
    ($($n:tt $t:ident),+) => {
        impl<L: Lane, $($t: Blend<L>),+> Blend<L> for ($($t,)+) {
            #[inline(always)]
            fn blend(m: L::Mask, t: Self, e: Self) -> Self {
                ($($t::blend(m, t.$n, e.$n),)+)
            }
        }
    };
}
blend_tuple!(0 A, 1 B);
blend_tuple!(0 A, 1 B, 2 C);
blend_tuple!(0 A, 1 B, 2 C, 3 D);
blend_tuple!(0 A, 1 B, 2 C, 3 D, 4 E);
blend_tuple!(0 A, 1 B, 2 C, 3 D, 4 E, 5 F);
blend_tuple!(0 A, 1 B, 2 C, 3 D, 4 E, 5 F, 6 G);
blend_tuple!(0 A, 1 B, 2 C, 3 D, 4 E, 5 F, 6 G, 7 H);

/// A lane that also mixes with some other type `D` on its right-hand side, so
/// model code can write `param * dual` as well as `dual * param`.
pub trait LaneWith<D>:
    Lane + Add<D, Output = D> + Sub<D, Output = D> + Mul<D, Output = D> + Div<D, Output = D>
{
}
impl<L, D> LaneWith<D> for L where
    L: Lane + Add<D, Output = D> + Sub<D, Output = D> + Mul<D, Output = D> + Div<D, Output = D>
{
}

/// What batch drivers need on top of [`Lane`]: moving numbers in and out.
pub trait SimdLane: Lane + Send + Sync + Default {
    /// Instances per lane.
    const W: usize;
    fn from_fn(f: impl FnMut(usize) -> f64) -> Self;
    fn get(self, i: usize) -> f64;
    /// Read the first `W` numbers of `s`.
    fn load(s: &[f64]) -> Self;
    /// Write to the first `W` numbers of `s`.
    fn store(self, s: &mut [f64]);
    fn any(m: Self::Mask) -> bool;
    fn all(m: Self::Mask) -> bool;
}

// ---------------------------------------------------------------- f64

impl MaskOps for bool {
    #[inline(always)]
    fn and(self, o: Self) -> Self {
        self & o
    }
    #[inline(always)]
    fn or(self, o: Self) -> Self {
        self | o
    }
    #[inline(always)]
    fn not(self) -> Self {
        !self
    }
}

impl Lane for f64 {
    type Mask = bool;
    #[inline(always)]
    fn splat(x: f64) -> Self {
        x
    }
    #[inline(always)]
    fn is_lt(self, o: Self) -> bool {
        self < o
    }
    #[inline(always)]
    fn is_le(self, o: Self) -> bool {
        self <= o
    }
    #[inline(always)]
    fn select(m: bool, t: Self, e: Self) -> Self {
        if m {
            t
        } else {
            e
        }
    }
    #[inline(always)]
    fn cond<R: Blend<Self>>(m: bool, t: impl FnOnce() -> R, e: impl FnOnce() -> R) -> R {
        if m {
            t()
        } else {
            e()
        }
    }
    #[inline(always)]
    fn sqrt(self) -> Self {
        f64::sqrt(self)
    }
    #[inline(always)]
    fn exp(self) -> Self {
        math::exp(self)
    }
    #[inline(always)]
    fn ln(self) -> Self {
        math::ln(self)
    }
    #[inline(always)]
    fn abs(self) -> Self {
        f64::abs(self)
    }
    #[inline(always)]
    fn mul_add(self, a: Self, b: Self) -> Self {
        math::fma(self, a, b)
    }
}

impl SimdLane for f64 {
    const W: usize = 1;
    #[inline(always)]
    fn from_fn(mut f: impl FnMut(usize) -> f64) -> Self {
        f(0)
    }
    #[inline(always)]
    fn get(self, _: usize) -> f64 {
        self
    }
    #[inline(always)]
    fn load(s: &[f64]) -> Self {
        s[0]
    }
    #[inline(always)]
    fn store(self, s: &mut [f64]) {
        s[0] = self;
    }
    #[inline(always)]
    fn any(m: bool) -> bool {
        m
    }
    #[inline(always)]
    fn all(m: bool) -> bool {
        m
    }
}

// ---------------------------------------------------------------- F64s

/// `W` numbers handled together. Written as fixed-size loops that the compiler
/// turns into SIMD instructions, so it needs no per-architecture code.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C, align(16))]
pub struct F64s<const W: usize>(pub [f64; W]);

/// Comparison result for [`F64s`]: all bits set or all clear per lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C, align(16))]
pub struct Mask64<const W: usize>(pub [u64; W]);

impl<const W: usize> Default for F64s<W> {
    #[inline(always)]
    fn default() -> Self {
        F64s([0.0; W])
    }
}

impl<const W: usize> F64s<W> {
    #[inline(always)]
    fn map(self, f: impl Fn(f64) -> f64) -> Self {
        let mut r = [0.0; W];
        for i in 0..W {
            r[i] = f(self.0[i]);
        }
        F64s(r)
    }
    #[inline(always)]
    fn zip(self, o: Self, f: impl Fn(f64, f64) -> f64) -> Self {
        let mut r = [0.0; W];
        for i in 0..W {
            r[i] = f(self.0[i], o.0[i]);
        }
        F64s(r)
    }
    #[inline(always)]
    fn cmp(self, o: Self, f: impl Fn(f64, f64) -> bool) -> Mask64<W> {
        let mut r = [0; W];
        for i in 0..W {
            r[i] = if f(self.0[i], o.0[i]) { u64::MAX } else { 0 };
        }
        Mask64(r)
    }
}

impl<const W: usize> MaskOps for Mask64<W> {
    #[inline(always)]
    fn and(self, o: Self) -> Self {
        Mask64(core::array::from_fn(|i| self.0[i] & o.0[i]))
    }
    #[inline(always)]
    fn or(self, o: Self) -> Self {
        Mask64(core::array::from_fn(|i| self.0[i] | o.0[i]))
    }
    #[inline(always)]
    fn not(self) -> Self {
        Mask64(core::array::from_fn(|i| !self.0[i]))
    }
}

macro_rules! lane_op {
    ($tr:ident, $f:ident, $op:tt) => {
        impl<const W: usize> $tr for F64s<W> {
            type Output = Self;
            #[inline(always)]
            fn $f(self, o: Self) -> Self {
                self.zip(o, |a, b| a $op b)
            }
        }
        impl<const W: usize> $tr<f64> for F64s<W> {
            type Output = Self;
            #[inline(always)]
            fn $f(self, o: f64) -> Self {
                self.map(|a| a $op o)
            }
        }
    };
}
lane_op!(Add, add, +);
lane_op!(Sub, sub, -);
lane_op!(Mul, mul, *);
lane_op!(Div, div, /);

impl<const W: usize> Neg for F64s<W> {
    type Output = Self;
    #[inline(always)]
    fn neg(self) -> Self {
        self.map(|a| -a)
    }
}
impl<const W: usize> AddAssign for F64s<W> {
    #[inline(always)]
    fn add_assign(&mut self, o: Self) {
        *self = *self + o;
    }
}
impl<const W: usize> SubAssign for F64s<W> {
    #[inline(always)]
    fn sub_assign(&mut self, o: Self) {
        *self = *self - o;
    }
}
impl<const W: usize> MulAssign for F64s<W> {
    #[inline(always)]
    fn mul_assign(&mut self, o: Self) {
        *self = *self * o;
    }
}

impl<const W: usize> Lane for F64s<W> {
    type Mask = Mask64<W>;
    #[inline(always)]
    fn splat(x: f64) -> Self {
        // `[x; W]` is a loop, which LLVM turns into a call to `memset_pattern16`
        // on macOS when `x` is a constant. Single assignments avoid that; the
        // conditions vanish at compile time.
        if W > 8 {
            return F64s([x; W]);
        }
        let mut r = [0.0; W];
        macro_rules! set {
            ($($i:literal)*) => { $(if $i < W { r[$i] = x; })* };
        }
        set!(0 1 2 3 4 5 6 7);
        F64s(r)
    }
    #[inline(always)]
    fn is_lt(self, o: Self) -> Self::Mask {
        self.cmp(o, |a, b| a < b)
    }
    #[inline(always)]
    fn is_le(self, o: Self) -> Self::Mask {
        self.cmp(o, |a, b| a <= b)
    }
    #[inline(always)]
    fn select(m: Self::Mask, t: Self, e: Self) -> Self {
        let mut r = [0.0; W];
        for i in 0..W {
            r[i] = f64::from_bits((t.0[i].to_bits() & m.0[i]) | (e.0[i].to_bits() & !m.0[i]));
        }
        F64s(r)
    }
    #[inline(always)]
    fn cond<R: Blend<Self>>(m: Self::Mask, t: impl FnOnce() -> R, e: impl FnOnce() -> R) -> R {
        // Each closure is called from one place only, so that the compiler
        // inlines it and keeps the numbers it captures in registers.
        let t = if Self::any(m) { Some(t()) } else { None };
        let e = if Self::all(m) { None } else { Some(e()) };
        match (t, e) {
            (Some(t), Some(e)) => R::blend(m, t, e),
            (Some(r), None) | (None, Some(r)) => r,
            (None, None) => unreachable!("a mask has all lanes set or some clear"),
        }
    }
    #[inline(always)]
    fn sqrt(self) -> Self {
        self.map(f64::sqrt)
    }
    #[inline(always)]
    fn exp(self) -> Self {
        self.map(math::exp)
    }
    #[inline(always)]
    fn ln(self) -> Self {
        self.map(math::ln)
    }
    #[inline(always)]
    fn abs(self) -> Self {
        self.map(f64::abs)
    }
    #[inline(always)]
    fn mul_add(self, a: Self, b: Self) -> Self {
        let mut r = [0.0; W];
        for i in 0..W {
            r[i] = math::fma(self.0[i], a.0[i], b.0[i]);
        }
        F64s(r)
    }
}

impl<const W: usize> SimdLane for F64s<W> {
    const W: usize = W;
    #[inline(always)]
    fn from_fn(f: impl FnMut(usize) -> f64) -> Self {
        F64s(core::array::from_fn(f))
    }
    #[inline(always)]
    fn get(self, i: usize) -> f64 {
        self.0[i]
    }
    #[inline(always)]
    fn load(s: &[f64]) -> Self {
        let mut r = [0.0; W];
        r.copy_from_slice(&s[..W]);
        F64s(r)
    }
    #[inline(always)]
    fn store(self, s: &mut [f64]) {
        s[..W].copy_from_slice(&self.0);
    }
    #[inline(always)]
    fn any(m: Self::Mask) -> bool {
        m.0.iter().fold(0, |a, b| a | b) != 0
    }
    #[inline(always)]
    fn all(m: Self::Mask) -> bool {
        m.0.iter().fold(u64::MAX, |a, b| a & b) == u64::MAX
    }
}
