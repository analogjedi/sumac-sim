//! Branch-free `exp` and `ln`, written so that calling them in a loop over a
//! fixed-size array vectorises. Both are accurate to about one unit in the last
//! place; the tests measure this against the standard library.

// Documentation is made and its examples are compiled without the flags of a build.
#[cfg(all(target_arch = "x86_64", not(any(target_feature = "fma", sumac_software_fma)), not(doc), not(doctest)))]
compile_error!(
    "Sumac needs fused multiply-add: on x86-64, compile with `-C target-cpu=x86-64-v3`. The file \
     .cargo/config.toml of its repository says so to cargo, but the variable RUSTFLAGS overrides that file, and \
     another workspace does not read it: copy its lines to the .cargo/config.toml there, or add the flag to RUSTFLAGS. \
     For a processor that has no such instruction, see \"Processors\" in docs/manual.md."
);

/// `a * b + c`, rounded once, on every target. The sparse solver's proof that a
/// solution is good rests on that. Where the processor has no such instruction, a
/// library routine takes its place, which is right but slow. For x86-64 it has to
/// be there (see `.cargo/config.toml`), unless the build says `--cfg sumac_software_fma`:
/// then our own code computes the same bits without it.
#[inline(always)]
#[allow(clippy::disallowed_methods)] // The one place for it: see clippy.toml.
pub fn fma(a: f64, b: f64, c: f64) -> f64 {
    #[cfg(sumac_software_fma)]
    return crate::software_fma::fma(a, b, c);
    #[cfg(not(sumac_software_fma))]
    a.mul_add(b, c)
}

/// The reason not to compute, if this thread does not do it in the way in which every
/// program starts: to the nearest number, and with numbers below 2^-1022 too.
///
/// A processor can be told otherwise, for the thread or for those started from it, and a
/// library in the same process may have done that. What is built with `-ffast-math` by some
/// compilers does so when it is loaded, in Python as in any other program. Then nothing
/// that Sumac computes would have the bits it has elsewhere. It takes some nanoseconds to
/// see, so it is looked at before every time step.
pub fn usual_rounding() -> Result<(), &'static str> {
    let b = std::hint::black_box::<f64>;
    let (smallest, step) = (f64::MIN_POSITIVE, f64::EPSILON);
    // Such a number as a result, and then as an operand.
    let half = b(smallest) * b(0.5);
    let kept = half.to_bits() == 1 << 51 && b(half) + b(half) == smallest;
    // Three quarters of the way to the next number, and a quarter.
    if kept && b(1.0) + b(0.75 * step) == 1.0 + step && b(1.0) + b(0.25 * step) == 1.0 {
        return Ok(());
    }
    Err("something in this process has changed how this thread computes: it takes very small numbers for zero \
         or does not round to the nearest number. A library that was built with -ffast-math does that when it \
         is loaded. Results would not be the same as elsewhere, so nothing is computed")
}

/// What is not a number, in the form that Sumac writes to results. The sign of what a
/// processor makes of `0 / 0` differs between arm64 and x86-64, and no version of Rust
/// promises the bits of `f64::NAN`.
pub const NAN: f64 = f64::from_bits(0x7ff8 << 48);

/// The larger of two numbers, and the number if one of them is not a number.
///
/// Which of 0 and -0 is the larger one `f64::max` leaves open, and so do processors: those
/// for arm64 give 0, and those for x86-64 whichever comes second. The sign can be seen in a
/// result, or decide about one. Here 0 is larger than -0, as in IEEE 754-2019
/// (maximumNumber). To be used wherever both may be zero.
#[inline(always)]
pub fn max(a: f64, b: f64) -> f64 {
    if a > b || b.is_nan() {
        a
    } else if a == b {
        f64::from_bits(a.to_bits() & b.to_bits())
    } else {
        b
    }
}

/// The smaller of two numbers. See [`max`].
#[inline(always)]
pub fn min(a: f64, b: f64) -> f64 {
    if a < b || b.is_nan() {
        a
    } else if a == b {
        f64::from_bits(a.to_bits() | b.to_bits())
    } else {
        b
    }
}

const LN2_HI: f64 = 6.931_471_803_691_238_164_90e-01;
const LN2_LO: f64 = 1.908_214_929_270_587_700_02e-10;
const INV_LN2: f64 = std::f64::consts::LOG2_E;
/// 1.5 * 2^52: adding it leaves round(x) in the low mantissa bits.
const SHIFT: f64 = 6_755_399_441_055_744.0;

/// Largest argument for which [`exp`] returns a finite value.
pub const EXP_MAX: f64 = 709.0;
/// Below this [`exp`] returns exactly zero.
pub const EXP_MIN: f64 = -708.0;

/// e^x. Overflows to infinity above [`EXP_MAX`], is zero below [`EXP_MIN`].
#[inline(always)]
pub fn exp(x: f64) -> f64 {
    let hi = if x > EXP_MAX { EXP_MAX } else { x };
    let xc = if hi < EXP_MIN { EXP_MIN } else { hi };

    // x = k ln2 + r, |r| <= ln2 / 2
    let kd = fma(xc, INV_LN2, SHIFT);
    let k = kd - SHIFT;
    let r = fma(-k, LN2_LO, fma(-k, LN2_HI, xc));

    // Taylor series to degree 13, evaluated pairwise (Estrin) for short
    // dependency chains. The truncation error is below 5e-18 on this range.
    let r2 = r * r;
    let r4 = r2 * r2;
    let r8 = r4 * r4;
    let a = fma(r, 1.0 / 6.0, 1.0 / 2.0);
    let b = fma(r, 1.0 / 120.0, 1.0 / 24.0);
    let c = fma(r, 1.0 / 5_040.0, 1.0 / 720.0);
    let d = fma(r, 1.0 / 362_880.0, 1.0 / 40_320.0);
    let e = fma(r, 1.0 / 39_916_800.0, 1.0 / 3_628_800.0);
    let f = fma(r, 1.0 / 6_227_020_800.0, 1.0 / 479_001_600.0);
    let ab = fma(r2, b, a);
    let cd = fma(r2, d, c);
    let ef = fma(r2, f, e);
    let q = fma(r8, ef, fma(r4, cd, ab));
    let p = fma(r2, q, r) + 1.0;

    let scale = f64::from_bits(kd.to_bits().wrapping_add(1023) << 52);
    let y = p * scale;
    let y = if x > EXP_MAX { f64::INFINITY } else { y };
    if x < EXP_MIN {
        0.0
    } else {
        y
    }
}

/// Natural logarithm. NaN for negative arguments, -infinity at zero.
#[inline(always)]
pub fn ln(x: f64) -> f64 {
    // Lift subnormals into the normal range.
    let tiny = x < f64::MIN_POSITIVE;
    let xs = if tiny { x * 18_014_398_509_481_984.0 } else { x };
    let kadj = if tiny { -54.0 } else { 0.0 };

    // x = 2^k m with sqrt(1/2) <= m < sqrt(2)
    let ix = xs.to_bits();
    let t = ix.wrapping_sub(0x3fe6_a09e_667f_3bcd);
    let m = f64::from_bits(ix.wrapping_sub(t & 0xfff0_0000_0000_0000));
    // Signed exponent to f64 without an integer conversion, which some SIMD
    // instruction sets lack.
    let biased = (t >> 52).wrapping_add(2048) & 0xfff;
    let k = f64::from_bits(0x4330_0000_0000_0000 | biased) - 4_503_599_627_372_544.0 + kadj;

    // From here to `y`, and LN2_HI and LN2_LO above: the constants and the
    // grouping of the terms are those of __ieee754_log in FDLIBM (e_log.c),
    // which carries this notice. It is also in the file NOTICE of this crate.
    //
    //  * ====================================================
    //  * Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.
    //  *
    //  * Developed at SunSoft, a Sun Microsystems, Inc. business.
    //  * Permission to use, copy, modify, and distribute this
    //  * software is freely granted, provided that this notice
    //  * is preserved.
    //  * ====================================================
    let f = m - 1.0;
    let s = f / (2.0 + f);
    let z = s * s;
    let w = z * z;
    let t1 = w * fma(w, fma(w, 1.531_383_769_920_937_332e-01, 2.222_219_843_214_978_396e-01), 3.999_999_999_940_941_908e-01);
    let t2 = z * fma(
        w,
        fma(w, fma(w, 1.479_819_860_511_658_591e-01, 1.818_357_216_161_805_012e-01), 2.857_142_874_366_239_149e-01),
        6.666_666_666_666_735_130e-01,
    );
    let hfsq = 0.5 * f * f;
    let r = s * (hfsq + t2 + t1);
    let y = k * LN2_HI - ((hfsq - (r + k * LN2_LO)) - f);

    // Infinity and NaN are their own logarithm. The order of these choices
    // matters for speed: LLVM turns the obvious one into a classification of
    // `x` that it cannot do for several numbers at a time.
    let y = if x < f64::INFINITY { y } else { x };
    let not_positive = if x < 0.0 { f64::NAN } else { f64::NEG_INFINITY };
    if x <= 0.0 {
        not_positive
    } else {
        y
    }
}

#[cfg(test)]
mod tests {
    use super::{fma, max, min};

    #[test]
    fn zeros_have_an_order() {
        let bits = |x: f64| x.to_bits();
        for (a, b) in [(0.0, -0.0), (-0.0, 0.0)] {
            assert_eq!([max(a, b), min(a, b)].map(bits), [0.0, -0.0].map(bits));
        }
        for (a, b) in [(1.0, 2.0), (-1.0, 0.0), (-0.0, 3.0), (f64::NEG_INFINITY, -f64::MAX), (5.0, 5.0), (-0.0, -0.0)] {
            for (a, b, low, high) in [(a, b, a, b), (b, a, a, b)] {
                assert_eq!([max(a, b), min(a, b)].map(bits), [high, low].map(bits), "{a} {b}");
            }
        }
        for x in [0.0, -0.0, -2.0, f64::INFINITY] {
            for y in [max(x, f64::NAN), max(f64::NAN, x), min(x, f64::NAN), min(f64::NAN, x)] {
                assert_eq!(bits(y), bits(x));
            }
        }
        assert!(max(f64::NAN, f64::NAN).is_nan() && min(f64::NAN, f64::NAN).is_nan());
    }

    /// (1 + 2^-30)^2 is 1 + 2^-29 + 2^-60, and the last term does not fit.
    #[test]
    fn fma_rounds_once() {
        let a = 1.0 + 2f64.powi(-30);
        assert_eq!(std::hint::black_box(a) * a, 1.0 + 2f64.powi(-29));
        assert_eq!(fma(std::hint::black_box(a), a, -(1.0 + 2f64.powi(-29))), 2f64.powi(-60));
    }
}
