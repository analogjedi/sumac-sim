//! Physical constants and branchless mathematical macros of PSP 103.8.2 and
//! JUNCAP 200.6.2.
//!
//! Translated from `Common103_macrodefs.include`, `PSP103_macrodefs.include`
//! and `JUNCAP200_macrodefs.include`; see `LICENSE-PSP103` for the copyright
//! notice and terms of NXP Semiconductors, Delft University of Technology, and
//! CEA.

use sumac_num::{math, real, Dual, Lane, LaneWith, MaskOps, SimdLane};

/// A SIMD lane that mixes with `Dual<Self, N>` for the derivative widths used
/// by PSP 103 (`0` for values alone, `1` for two-terminal junctions, and `3`
/// for the four-terminal intrinsic MOS core).
pub trait Real:
    SimdLane + LaneWith<Dual<Self, 0>> + LaneWith<Dual<Self, 1>> + LaneWith<Dual<Self, 3>>
{
}

impl<L> Real for L where
    L: SimdLane + LaneWith<Dual<L, 0>> + LaneWith<Dual<L, 1>> + LaneWith<Dual<L, 3>>
{
}

/// A [`Real`] lane paired with `Dual<Self, N>` mixed arithmetic (`L op Dual<L, N>`).
pub trait DualLane<const N: usize>: Real + LaneWith<Dual<Self, N>> {}

impl<L, const N: usize> DualLane<N> for L where L: Real + LaneWith<Dual<L, N>> {}

// ---- Physical and mathematical constants (`Common103_macrodefs.include`) ----

pub const SQRTPI: f64 = 1.77245385090551603;

pub const KELVINCONVERSION: f64 = 273.15;
pub const KBOL: f64 = 1.3806505e-23;
pub const QELE: f64 = 1.6021918e-19;
pub const HBAR: f64 = 1.05457168e-34;
pub const MELE: f64 = 9.1093826e-31;
pub const EPSO: f64 = 8.8541878176e-12;
pub const EPSRSI: f64 = 11.8;
pub const EPSSI: f64 = EPSO * EPSRSI;

pub const ONE_THIRD: f64 = 3.3333333333333333e-01;
pub const TWO_THIRDS: f64 = 6.6666666666666667e-01;

pub const SE: f64 = 4.6051701859880916e+02;
pub const SE05: f64 = 2.3025850929940458e+02;
pub const KE: f64 = 1.0e-200;
pub const KE05: f64 = 1.0e-100;
pub const KE05INV: f64 = 1.0e100;

// ---- PSP constants (`PSP103_macrodefs.include`) ----

pub const QMN: f64 = 5.951993;
pub const QMP: f64 = 7.448711;
pub const INV_SQRT2: f64 = 7.0710678118654746e-01;
pub const ONE_SIXTH: f64 = 1.6666666666666667e-01;
pub const LEN: f64 = 1.0e-6;
pub const WEN: f64 = 1.0e-6;

// ---- JUNCAP 200 constants (`JUNCAP200_macrodefs.include`) ----

pub const MINTEMP: f64 = -2.5e2;
pub const VBILOW: f64 = 5.0e-2;
pub const JUNCAP_A: f64 = 2.0;
pub const EPSCH: f64 = 0.1;
pub const DVBI: f64 = 5.0e-2;
pub const EPSAV: f64 = 1.0e-6;
pub const VBRMAX: f64 = 1.0e3;
pub const VMAXLARGE: f64 = 1.0e8;
pub const AERFC: f64 = 0.29214664;
pub const JUNCAP_TWOTHIRDS: f64 = 0.666666666666667;
pub const RELERR: f64 = 1.0e-3;

pub const AB_CLIPLOW: f64 = 0.0;
pub const LS_CLIPLOW: f64 = 0.0;
pub const LG_CLIPLOW: f64 = 0.0;
pub const IMAX_CLIPLOW: f64 = 1.0e-12;
pub const FREV_CLIPLOW: f64 = 1.0e1;
pub const FREV_CLIPHIGH: f64 = 1.0e10;
pub const CJORBOT_CLIPLOW: f64 = 1.0e-12;
pub const CJORSTI_CLIPLOW: f64 = 1.0e-18;
pub const CJORGAT_CLIPLOW: f64 = 1.0e-18;
pub const VBIR_CLIPLOW: f64 = VBILOW;
pub const P_CLIPLOW: f64 = 5.0e-2;
pub const P_CLIPHIGH: f64 = 0.95;
pub const XJUN_CLIPLOW: f64 = 1.0e-9;
pub const MEFFTAT_CLIPLOW: f64 = 1.0e-2;
pub const VBR_CLIPLOW: f64 = 0.1;
pub const PBR_CLIPLOW: f64 = 0.1;
pub const VJUNREF_CLIPLOW: f64 = 0.5;

// ---- Scalar setup helpers (deterministic across platforms) ----

#[inline(always)]
pub fn clip_low_f64(val: f64, min: f64) -> f64 {
    if val > min { val } else { min }
}

#[inline(always)]
pub fn clip_both_f64(val: f64, min: f64, max: f64) -> f64 {
    if val > min {
        if val < max { val } else { max }
    } else {
        min
    }
}

#[inline(always)]
pub fn max_f64(x: f64, y: f64) -> f64 {
    math::max(x, y)
}

#[inline(always)]
pub fn min_f64(x: f64, y: f64) -> f64 {
    math::min(x, y)
}

#[inline(always)]
pub fn mina_f64(x: f64, y: f64, a: f64) -> f64 {
    0.5 * (x + y - ((x - y) * (x - y) + a).sqrt())
}

#[inline(always)]
pub fn p3_f64(u: f64) -> f64 {
    1.0 + u * (1.0 + 0.5 * (u * (1.0 + u * ONE_THIRD)))
}

#[inline(always)]
pub fn expl_f64(x: f64) -> f64 {
    if x.abs() < SE05 {
        real::exp(x)
    } else if x < 0.0 {
        KE05 / p3_f64(-SE05 - x)
    } else {
        KE05INV * p3_f64(x - SE05)
    }
}

#[inline(always)]
pub fn expl_low_f64(x: f64) -> f64 {
    if x > -SE05 {
        real::exp(x)
    } else {
        KE05 / p3_f64(-SE05 - x)
    }
}

#[inline(always)]
pub fn hypfunction2_f64(x: f64, x0: f64, eps: f64) -> f64 {
    0.5 * (x + x0 - ((x - x0) * (x - x0) + 4.0 * eps * eps).sqrt())
}

#[inline(always)]
pub fn hypfunction5_f64(x: f64, x0: f64, eps: f64) -> f64 {
    let h1 = 4.0 * eps * eps;
    let h2 = eps / x0;
    let h2d = x + eps * h2;
    let h3 = x0 + h2d;
    let h4 = x0 - h2d;
    let h5 = (h4 * h4 + h1).sqrt();
    2.0 * (x * x0 / (h3 + h5))
}

#[inline(always)]
pub fn calcerfcexpmtat_f64(y: f64, m: f64, perfc: f64, berfc: f64, cerfc: f64) -> f64 {
    let ysq = y * y;
    let terfc = if y > 0.0 { 1.0 / (1.0 + perfc * y) } else { 1.0 / (1.0 - perfc * y) };
    let tmp = expl_low_f64(-ysq + m);
    let erfcpos = (AERFC * terfc + berfc * (terfc * terfc) + cerfc * (terfc * terfc * terfc)) * tmp;
    if y > 0.0 {
        erfcpos
    } else {
        let tmp_m = expl_low_f64(m);
        2.0 * tmp_m - erfcpos
    }
}

// ---- Branchless Dual<L, N> bias-evaluation helpers ----

#[inline(always)]
pub fn c<L: Lane, const N: usize>(v: L) -> Dual<L, N> {
    Dual::constant(v)
}

#[inline(always)]
pub fn cf<L: Lane, const N: usize>(v: f64) -> Dual<L, N> {
    Dual::constant(L::splat(v))
}

/// Square root that returns 0 with zero slope for non-positive inputs without
/// creating `0.0 / 0.0` in masked-off SIMD lanes.
#[inline(always)]
pub fn safe_sqrt<L: Lane, const N: usize>(x: Dual<L, N>) -> Dual<L, N> {
    let zero = L::splat(0.0);
    let pos = x.v.is_gt(zero);
    let safe = L::select(pos, x.v, L::splat(1.0));
    let s = safe.sqrt();
    x.chain(L::select(pos, s, zero), L::select(pos, L::splat(0.5) / s, zero))
}

/// `x^y` for `x >= 0` and bias-independent `y >= 0`, avoiding `0.0 * Inf = NaN`
/// in derivatives at `x == 0` (such as `Vds == 0` or `MUE_T == 0`).
#[inline(always)]
pub fn pow_nonneg<L: Lane, const N: usize>(x: Dual<L, N>, y: L) -> Dual<L, N> {
    let zero = L::splat(0.0);
    let one = L::splat(1.0);
    let y_zero = y.is_le(zero).and(y.is_ge(zero));
    let pos = x.v.is_gt(zero);
    let safe_x = L::select(pos, x.v, one);
    let p_pos = safe_x.powf(y);
    let val = L::select(y_zero, one, L::select(pos, p_pos, zero));
    let eq1 = y.is_le(one).and(y.is_ge(one));
    let slope_zero = L::select(eq1, one, zero);
    let slope = L::select(y_zero, zero, L::select(pos, y * p_pos / safe_x, slope_zero));
    x.chain(val, slope)
}

/// `x^y` for strictly positive `x > 0` and bias-independent `y` (positive or
/// negative), guarding masked-off SIMD lanes where `x <= 0`.
#[inline(always)]
pub fn pow_pos<L: Lane, const N: usize>(x: Dual<L, N>, y: L) -> Dual<L, N> {
    let zero = L::splat(0.0);
    let one = L::splat(1.0);
    let pos = x.v.is_gt(zero);
    let safe_x = L::select(pos, x.v, one);
    let p = safe_x.powf(y);
    x.chain(L::select(pos, p, zero), L::select(pos, y * p / safe_x, zero))
}

/// `x^y` where both `x > 0` and `y` may depend on bias (as in `qi_edge`).
#[inline(always)]
pub fn pow_dual<L: Lane, const N: usize>(x: Dual<L, N>, y: Dual<L, N>) -> Dual<L, N> {
    let pos = x.v.is_gt(L::splat(0.0));
    let safe_x = Dual::select(pos, x, cf(1.0));
    let p = (safe_x.ln() * y).exp();
    Dual::select(pos, p, cf(0.0))
}

/// Safe `ln(x)` that guards non-positive values in unused SIMD lanes.
#[inline(always)]
pub fn safe_ln<L: Lane, const N: usize>(x: Dual<L, N>) -> Dual<L, N> {
    let pos = x.v.is_gt(L::splat(0.0));
    let safe = L::select(pos, x.v, L::splat(1.0));
    x.chain(safe.ln(), L::select(pos, safe.recip(), L::splat(0.0)))
}

#[inline(always)]
pub fn clip_low<L: Real + DualLane<N>, const N: usize>(val: Dual<L, N>, min: L) -> Dual<L, N> {
    Dual::select(val.v.is_gt(min), val, c(min))
}

#[inline(always)]
pub fn clip_both<L: Real + DualLane<N>, const N: usize>(val: Dual<L, N>, min: L, max: L) -> Dual<L, N> {
    let lo = Dual::select(val.v.is_gt(min), val, c(min));
    Dual::select(lo.v.is_lt(max), lo, c(max))
}

/// `P3(u)`: 3rd-order polynomial expansion of `exp(u)`.
#[inline(always)]
pub fn p3<L: Real + DualLane<N>, const N: usize>(u: Dual<L, N>) -> Dual<L, N> {
    let one = L::splat(1.0);
    let half = L::splat(0.5);
    let third = L::splat(ONE_THIRD);
    one + u * (one + half * (u * (one + u * third)))
}

// The far ends of these three are polynomials with a division. They are left out where no lane
// needs them, which is nearly always. Not a number is in no range, and so takes the long way.

/// `expl(x)` (`Common103_macrodefs.include:80`).
#[inline(always)]
pub fn expl<L: Real + DualLane<N>, const N: usize>(x: Dual<L, N>) -> Dual<L, N> {
    let se05 = L::splat(SE05);
    let in_range = x.v.abs().is_lt(se05);
    let clamped = clip_both(x, L::splat(-SE05), se05);
    let mid = clamped.exp();
    if L::all(in_range) {
        return mid;
    }
    let neg = x.v.is_lt(L::splat(0.0));
    let low = L::splat(KE05) / p3(c(L::splat(-SE05)) - x);
    let high = p3(x - se05) * L::splat(KE05INV);
    Dual::select(in_range, mid, Dual::select(neg, low, high))
}

/// `expl_low(x)` (`Common103_macrodefs.include:91`): `exp(x)` above `-se05`, however
/// large it is. Callers in PSP and JUNCAP bound `x` where they need to.
#[inline(always)]
pub fn expl_low<L: Real + DualLane<N>, const N: usize>(x: Dual<L, N>) -> Dual<L, N> {
    let neg_se05 = L::splat(-SE05);
    let above = x.v.is_gt(neg_se05);
    let hi = clip_low(x, neg_se05).exp();
    if L::all(above) {
        return hi;
    }
    let lo = L::splat(KE05) / p3(c(neg_se05) - x);
    Dual::select(above, hi, lo)
}

/// `expl_high(x)` (`Common103_macrodefs.include:98`).
#[inline(always)]
pub fn expl_high<L: Real + DualLane<N>, const N: usize>(x: Dual<L, N>) -> Dual<L, N> {
    let se05 = L::splat(SE05);
    let below = x.v.is_lt(se05);
    let clamped = Dual::select(below, x, c(se05));
    let lo = clamped.exp();
    if L::all(below) {
        return lo;
    }
    let hi = p3(x - se05) * L::splat(KE05INV);
    Dual::select(below, lo, hi)
}

/// `expll(x, xlow, expxlow, xhigh, expxhigh)` (`JUNCAP200_macrodefs.include:381`).
#[inline(always)]
pub fn expll<L: Real + DualLane<N>, const N: usize>(
    x: Dual<L, N>,
    xlow: L,
    expxlow: L,
    xhigh: L,
    expxhigh: L,
) -> Dual<L, N> {
    let one = L::splat(1.0);
    let is_low = x.v.is_lt(xlow);
    let is_high = x.v.is_gt(xhigh);
    let mid_x = clip_both(x, xlow, xhigh);
    let mid = mid_x.exp();
    let lo = expxlow / ((xlow - x) + one);
    let hi = expxhigh * ((x - xhigh) + one);
    Dual::select(is_low, lo, Dual::select(is_high, hi, mid))
}

/// `MINA(x, y, a)` (`PSP103_macrodefs.include:37`).
#[inline(always)]
pub fn mina<L: Real + DualLane<N>, const N: usize>(x: Dual<L, N>, y: Dual<L, N>, a: L) -> Dual<L, N> {
    let d = x - y;
    (x + y - safe_sqrt(d * d + a)) * L::splat(0.5)
}

/// `MAXA(x, y, a)` (`PSP103_macrodefs.include:38`).
#[inline(always)]
pub fn maxa<L: Real + DualLane<N>, const N: usize>(x: Dual<L, N>, y: Dual<L, N>, a: L) -> Dual<L, N> {
    let d = x - y;
    (x + y + safe_sqrt(d * d + a)) * L::splat(0.5)
}

/// `MNE(x, y, a)` (`PSP103_macrodefs.include:40`).
#[inline(always)]
pub fn mne<L: Real + DualLane<N>, const N: usize>(x: Dual<L, N>, y: Dual<L, N>, a: f64) -> Dual<L, N> {
    let tme1 = 4.0 - a;
    let tme2 = x + y;
    (tme2 - safe_sqrt(tme2 * tme2 - (x * y) * L::splat(tme1))) * L::splat(2.0 / tme1)
}

/// `MXE(x, y, a)` (`PSP103_macrodefs.include:45`).
#[inline(always)]
pub fn mxe<L: Real + DualLane<N>, const N: usize>(x: Dual<L, N>, y: Dual<L, N>, a: f64) -> Dual<L, N> {
    let tme1 = 4.0 - a;
    let tme2 = x + y;
    (tme2 + safe_sqrt(tme2 * tme2 - (x * y) * L::splat(tme1))) * L::splat(2.0 / tme1)
}

/// `sigma(a, c, tau, eta)` (`PSP103_macrodefs.include:83`).
#[inline(always)]
pub fn sigma<L: Real + DualLane<N>, const N: usize>(
    a: Dual<L, N>,
    cc: Dual<L, N>,
    tau: Dual<L, N>,
    eta: Dual<L, N>,
) -> Dual<L, N> {
    let nu = a + cc;
    let mutau = nu * nu + tau * (cc * cc * L::splat(0.5) - a);
    let denom = mutau + (nu / mutau) * tau * tau * cc * (cc * cc * L::splat(ONE_THIRD) - a);
    eta + a * nu * tau / denom
}

/// `sigma2(a, b, c, tau, eta)` (`PSP103_macrodefs.include:90`).
#[inline(always)]
pub fn sigma2<L: Real + DualLane<N>, const N: usize>(
    a: Dual<L, N>,
    b: Dual<L, N>,
    cc: Dual<L, N>,
    tau: Dual<L, N>,
    eta: Dual<L, N>,
) -> Dual<L, N> {
    let nu = a + cc;
    let ab = a * b;
    let mutau = nu * nu + tau * (cc * cc * L::splat(0.5) - ab);
    let denom = mutau + (nu / mutau) * tau * tau * cc * (cc * cc * L::splat(ONE_THIRD) - ab);
    eta + a * nu * tau / denom
}

/// `hypfunction2(x, x0, eps)` (`JUNCAP200_macrodefs.include:231`).
#[inline(always)]
pub fn hypfunction2<L: Real + DualLane<N>, const N: usize>(
    x: Dual<L, N>,
    x0: Dual<L, N>,
    eps: L,
) -> Dual<L, N> {
    let d = x - x0;
    let four_eps2 = L::splat(4.0) * eps * eps;
    (x + x0 - safe_sqrt(d * d + four_eps2)) * L::splat(0.5)
}

/// `hypfunction5(x, x0, eps)` (`JUNCAP200_macrodefs.include:234`).
#[inline(always)]
pub fn hypfunction5<L: Real + DualLane<N>, const N: usize>(x: Dual<L, N>, x0: L, eps: L) -> Dual<L, N> {
    let h1 = L::splat(4.0) * eps * eps;
    let h2 = eps / x0;
    let h2d = x + eps * h2;
    let h3 = x0 + h2d;
    let h4 = x0 - h2d;
    let h5 = safe_sqrt(h4 * h4 + h1);
    (x * x0 / (h3 + h5)) * L::splat(2.0)
}

/// `calcerfcexpmtat(y, m)` (`JUNCAP200_macrodefs.include:247`).
#[inline(always)]
pub fn calcerfcexpmtat<L: Real + DualLane<N>, const N: usize>(
    y: Dual<L, N>,
    m: Dual<L, N>,
    perfc: L,
    berfc: L,
    cerfc: L,
) -> Dual<L, N> {
    let one = L::splat(1.0);
    let pos = y.v.is_gt(L::splat(0.0));
    let ysq = y * y;
    let terfc_pos = one / ((y * perfc) + one);
    let terfc_neg = one / (one - (y * perfc));
    let terfc = Dual::select(pos, terfc_pos, terfc_neg);
    let tmp = expl_low(m - ysq);
    let terfc2 = terfc * terfc;
    let erfcpos =
        (terfc * L::splat(AERFC) + terfc2 * berfc + (terfc2 * terfc) * cerfc) * tmp;
    let tmp_m = expl_low(m);
    let neg_res = tmp_m * L::splat(2.0) - erfcpos;
    Dual::select(pos, erfcpos, neg_res)
}
