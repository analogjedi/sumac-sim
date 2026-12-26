/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Functions of a single number that give the same bits on every platform.
//!
//! IEEE 754 fixes the results of `+`, `-`, `*`, `/`, the square root and the fused
//! multiply-add, and of nothing else that Sumac computes with. What the standard library
//! gives for a sine or a power is up to the library of the system, and for constants to
//! that of the machine on which the compiler was built: it may differ in the last bit from
//! one system, compiler or compiler version to another. The functions here consist of
//! those operations alone. So their results are the same wherever Sumac runs.
//!
//! They compute with pairs of numbers, which is good for about 100 bits, and round once at
//! the end. The result is therefore the nearest number to the true one, except that where
//! the true one lies halfway between two numbers to within some 2^-35 of their distance it
//! may be either. In particular a result that can be written exactly is exact. Zeros,
//! infinities and arguments outside a domain are treated as annex F of the C standard
//! says, and what is not a number is always [`NAN`](crate::math::NAN).
//!
//! That takes several times as long as the functions of a system do. Model equations use
//! [`exp`](crate::math::exp) and [`ln`](crate::math::ln) of [`Lane`](crate::Lane)s, which
//! are as reproducible, good to about one unit in the last place, and fast.
//!
//! `tests/real.py` judges all of them in exact arithmetic, and `tests/same_bits.rs` pins
//! their results. `constants.py` in the folder of this module computes the constants.

mod constants;
mod pair;

use crate::math::{self, fma, NAN};
use constants::*;
use pair::{power, Pair};

/// All functions of one argument, for tests.
#[doc(hidden)]
#[allow(clippy::type_complexity)]
pub const ONE_ARGUMENT: [(&str, fn(f64) -> f64); 19] = [
    ("sin", sin),
    ("cos", cos),
    ("tan", tan),
    ("asin", asin),
    ("acos", acos),
    ("atan", atan),
    ("sinh", sinh),
    ("cosh", cosh),
    ("tanh", tanh),
    ("asinh", asinh),
    ("acosh", acosh),
    ("atanh", atanh),
    ("exp", exp),
    ("exp_m1", exp_m1),
    ("ln", ln),
    ("ln_1p", ln_1p),
    ("log10", log10),
    ("log2", log2),
    ("cbrt", cbrt),
];

/// All functions of two arguments, for tests.
#[doc(hidden)]
#[allow(clippy::type_complexity)]
pub const TWO_ARGUMENTS: [(&str, fn(f64, f64) -> f64); 3] = [("atan2", atan2), ("pow", pow), ("hypot", hypot)];

/// Below this, `x` is the nearest number to its own sine, tangent and hyperbolic sine and
/// tangent, and to the inverses of these: they differ by at most `x^3 / 2`.
const TINY: f64 = 1.0 / (1u64 << 32) as f64;

/// The sum of `c(k) t^k` for `k` below `N`. From `few` on the terms are so small that single
/// numbers will do.
#[inline(always)]
fn series<const N: usize>(t: Pair, few: usize, c: impl Fn(usize) -> Pair, single: impl Fn(usize) -> f64) -> Pair {
    let rest = (few..N).rev().fold(0.0, |sum, k| fma(sum, t.hi, single(k)));
    (0..few).rev().fold(Pair::from(rest), |sum, k| sum * t + c(k))
}

/// `sin(r) / r` for `t = -r^2`, and `sinh(r) / r` for `t = r^2`, up to `|r| = pi / 4`.
fn odd_part(t: Pair) -> Pair {
    series::<14>(t, 8, |k| PER_FACTORIAL[2 * k + 1], |k| PER_FACTORIAL_1[2 * k + 1])
}

/// `cos(r)` for `t = -r^2`, and `cosh(r)` for `t = r^2`, up to `|r| = pi / 4`.
fn even_part(t: Pair) -> Pair {
    series::<15>(t, 8, |k| PER_FACTORIAL[2 * k], |k| PER_FACTORIAL_1[2 * k])
}

/// `artanh(s) / s` for `t = s^2` up to 2^-15.
fn artanh_part(t: Pair) -> Pair {
    series::<8>(t, 4, |k| PER_ODD[k], |k| PER_ODD_1[k])
}

/// `m` and `k` such that `m 2^k` is e^x, with `m` from 1 to 2 or just outside. For `|x|`
/// up to 1000.
fn exp_pair(x: Pair) -> (Pair, i32) {
    // x = n ln(2)/32 + r with |r| below 0.011
    let n = (x.hi * STEPS_PER_UNIT).round_ties_even();
    let [a, b, c] = STEP_PARTS;
    let r = Pair::sum(x.hi, -n * a) + Pair::sum(-n * b, x.lo) + Pair::product(-n, c);
    let grown = series::<13>(r, 7, |k| PER_FACTORIAL[k], |k| PER_FACTORIAL_1[k]);
    let n = n as i32;
    (ROOTS[(n & 31) as usize] * grown, n >> 5)
}

/// `ln(1 + z)` for `|z|` below 0.011, relative to its own size.
fn ln_near_one(z: Pair) -> Pair {
    let s = z / (z + 2.0);
    s * artanh_part(s * s) * 2.0
}

/// `ln(x 2^k)` for an ordinary, positive `x`. If the whole is near 1 the error is still
/// relative to the logarithm.
fn ln_pair(x: Pair, k: i32) -> Pair {
    // x = 2^(n/32) (1 + z). With n = 0, z is exact.
    let n = (math::ln(x.hi) * STEPS_PER_UNIT).round_ties_even() as i32;
    let (whole, part) = (n >> 5, n & 31);
    let y = match part {
        0 => x.times_power(-whole),
        _ => x.times_power(-whole - 1) * ROOTS[32 - part as usize],
    };
    let z = Pair::sum(y.hi, -1.0) + y.lo;
    STEP * (n + 32 * k) as f64 + ln_near_one(z)
}

/// `ln(1 + u)` for `u` from 0 to 2^100.
fn ln_1p_pair(u: Pair) -> Pair {
    if u.hi < 0.01 {
        ln_near_one(u)
    } else {
        ln_pair(u + 1.0, 0)
    }
}

/// `x` as `m 2^k` with `m` from 1 to 2, for a positive and finite `x`.
fn split(x: f64) -> (f64, i32) {
    let (x, less) = if x < f64::MIN_POSITIVE { (x * power(54), 54) } else { (x, 0) };
    let bits = x.to_bits();
    (f64::from_bits(bits & ((1 << 52) - 1) | 1023 << 52), (bits >> 52) as i32 - 1023 - less)
}

/// The number of quarter turns nearest to `x`, of which only the last two bits count, and
/// the angle from there, at most `pi / 4`. For any finite `x` (Payne and Hanek, ACM SIGNUM
/// Newsletter 18, 1983).
fn quarter_turns(x: f64) -> (u32, Pair) {
    let size = x.abs();
    if size <= QUARTER_PI.hi {
        return (0, x.into());
    }
    // size = m 2^e with a whole m. Digits of 2/pi that make multiples of 4 of it are left
    // out, and from there on 320 bits are enough: no number comes closer to a multiple
    // of pi/2 than 2^-62.
    let bits = size.to_bits();
    let m = bits & ((1 << 52) - 1) | 1 << 52;
    let e = (bits >> 52) as i32 - 1075;
    let first = ((e - 2).div_euclid(64) + 1).max(0);
    let mut product = [0u64; 5];
    let mut carry = 0u64;
    for (k, word) in product.iter_mut().enumerate() {
        let sum = m as u128 * TWO_PER_PI[first as usize + 4 - k] as u128 + carry as u128;
        (*word, carry) = (sum as u64, (sum >> 64) as u64);
    }
    // Bring the point behind the two highest bits: they count the quarter turns.
    let up = (e - 64 * first + 62) as u32;
    let word = |k: usize, up: u32| {
        let below = if k > 0 { product[k - 1] } else { 0 };
        if up == 0 { product[k] } else { product[k] << up | below >> (64 - up) }
    };
    let top = word(4, up);
    // The part behind the point as a number from -1/2 to 1/2, lowest word first.
    let mut part = [0u64; 5];
    let mut lower = 0;
    for (k, p) in part.iter_mut().enumerate() {
        let w = word(k, up);
        *p = w << 2 | lower >> 62;
        lower = w;
    }
    let below = part[4] >> 63 == 1;
    if below {
        let mut carry = true;
        for p in &mut part {
            (*p, carry) = (!*p).overflowing_add(carry as u64);
        }
    }
    let turns = (top >> 62) as u32 + below as u32;
    // Its first 128 bits from the highest one on.
    let high = part.iter().rposition(|&p| p != 0).unwrap_or(0);
    let zeros = part[high].leading_zeros();
    let at = |k: usize| {
        let word = |k: usize| high.checked_sub(k).map_or(0, |k| part[k]);
        if zeros == 0 { word(k) } else { word(k) << zeros | word(k + 1) >> (64 - zeros) }
    };
    let (a, b) = (at(0), at(1));
    let unit = power(64 * (high as i32 - 5) - zeros as i32);
    let part = Pair::sum((a >> 11) as f64 * power(11) * unit, ((a & 0x7ff) << 53 | b >> 11) as f64 * power(-53) * unit);
    let angle = part * HALF_PI;
    if below != (x < 0.0) {
        (if x < 0.0 { turns.wrapping_neg() } else { turns }, -angle)
    } else {
        (if x < 0.0 { turns.wrapping_neg() } else { turns }, angle)
    }
}

/// The sine of `x` and `ahead` quarter turns.
fn wave(x: f64, ahead: u32) -> f64 {
    let (turns, r) = quarter_turns(x);
    let turns = turns.wrapping_add(ahead);
    let t = -(r * r);
    let y = if turns & 1 == 0 { r * odd_part(t) } else { even_part(t) };
    if turns & 2 == 0 { y.hi } else { -y.hi }
}

/// Sine.
pub fn sin(x: f64) -> f64 {
    if x.abs() < TINY {
        x
    } else if !x.is_finite() {
        NAN
    } else {
        wave(x, 0)
    }
}

/// Cosine.
pub fn cos(x: f64) -> f64 {
    if !x.is_finite() {
        NAN
    } else {
        wave(x, 1)
    }
}

/// Tangent.
pub fn tan(x: f64) -> f64 {
    if x.abs() < TINY {
        x
    } else if !x.is_finite() {
        NAN
    } else {
        let (turns, r) = quarter_turns(x);
        let t = -(r * r);
        let (s, c) = (r * odd_part(t), even_part(t));
        (if turns & 1 == 0 { s / c } else { -c / s }).hi
    }
}

/// The angle from 0 to `pi / 2` at which the point `(x, y)` lies. Neither may be negative,
/// and the larger one is to be about 1.
fn angle(y: Pair, x: Pair) -> Pair {
    // Whichever is less over the other one is close to j / 16.
    let (a, b) = if y.hi <= x.hi { (y, x) } else { (x, y) };
    let j = (16.0 * a.hi / b.hi).round_ties_even();
    let c = j / 16.0;
    let t = (a - b * c) / (b + a * c);
    let rest = t * series::<11>(-(t * t), 5, |k| PER_ODD[k], |k| PER_ODD_1[k]);
    let small = ARCTAN[j as usize] + rest;
    if y.hi <= x.hi {
        small
    } else {
        HALF_PI - small
    }
}

/// The angle of the point `(x, y)`, from `-pi` to `pi`.
pub fn atan2(y: f64, x: f64) -> f64 {
    if x.is_nan() || y.is_nan() {
        return NAN;
    }
    let left = x.is_sign_negative();
    let (a, b) = (y.abs(), x.abs());
    let size = if a == 0.0 || (b.is_infinite() && a.is_finite()) {
        if left { PI.hi } else { 0.0 }
    } else if b == 0.0 || (a.is_infinite() && b.is_finite()) {
        HALF_PI.hi
    } else if a.is_infinite() {
        if left { THREE_QUARTERS_PI.hi } else { QUARTER_PI.hi }
    } else {
        let ((m, k), (n, l)) = (split(a), split(b));
        if k - l < -60 && !left {
            // The angle is its tangent, which may be subnormal.
            a / b
        } else {
            // Beyond 2^-200 the smaller one makes no difference.
            let top = k.max(l);
            let at = |m: f64, k: i32| Pair::from(m * power((k - top).max(-200)));
            let first = angle(at(m, k), at(n, l));
            (if left { PI - first } else { first }).hi
        }
    };
    size.copysign(y)
}

/// Arc tangent.
pub fn atan(x: f64) -> f64 {
    if x.abs() < TINY {
        x
    } else {
        atan2(x, 1.0)
    }
}

/// The sine or cosine that belongs to the other one, `x`.
fn other_side(x: f64) -> Pair {
    (Pair::sum(1.0, -x) * Pair::sum(1.0, x)).sqrt()
}

/// Arc sine. Not a number outside -1 to 1.
pub fn asin(x: f64) -> f64 {
    if x.abs() < TINY {
        x
    } else if !(x.abs() <= 1.0) {
        NAN
    } else {
        angle(x.abs().into(), other_side(x)).hi.copysign(x)
    }
}

/// Arc cosine. Not a number outside -1 to 1.
pub fn acos(x: f64) -> f64 {
    if !(x.abs() <= 1.0) {
        return NAN;
    }
    let first = angle(other_side(x), x.abs().into());
    (if x < 0.0 { PI - first } else { first }).hi
}

/// e^x, over the whole range of results.
pub fn exp(x: f64) -> f64 {
    if x.is_nan() {
        NAN
    } else if x.abs() > 1000.0 {
        if x > 0.0 { f64::INFINITY } else { 0.0 }
    } else {
        let (m, k) = exp_pair(x.into());
        m.scaled(k)
    }
}

/// `e^x - 1`, with all digits also for small `x`.
pub fn exp_m1(x: f64) -> f64 {
    if x.abs() < 1e-18 {
        x
    } else if x.is_nan() {
        NAN
    } else if x.abs() <= HALF_PI.hi {
        // 2 sinh(h) (sinh(h) + cosh(h)) with half of x
        let h = Pair::from(0.5 * x);
        let t = h * h;
        let s = h * odd_part(t);
        (s * (s + even_part(t)) * 2.0).hi
    } else if x < -40.0 {
        -1.0
    } else if x > 1000.0 {
        f64::INFINITY
    } else {
        let (m, k) = exp_pair(x.into());
        if k > 200 { m.scaled(k) } else { (m.times_power(k) + -1.0).hi }
    }
}

/// Hyperbolic sine.
pub fn sinh(x: f64) -> f64 {
    let size = x.abs();
    if size < TINY || size.is_infinite() {
        x
    } else if x.is_nan() {
        NAN
    } else if size <= QUARTER_PI.hi {
        (Pair::from(x) * odd_part(Pair::product(x, x))).hi
    } else {
        let (m, k) = exp_pair(size.min(1000.0).into());
        let twice = if size > 40.0 { m } else { m - (Pair::ONE / m).times_power(-2 * k) };
        twice.scaled(k - 1).copysign(x)
    }
}

/// Hyperbolic cosine.
pub fn cosh(x: f64) -> f64 {
    if x.is_nan() {
        return NAN;
    }
    let size = x.abs();
    let (m, k) = exp_pair(size.min(1000.0).into());
    let twice = if size > 40.0 { m } else { m + (Pair::ONE / m).times_power(-2 * k) };
    twice.scaled(k - 1)
}

/// Hyperbolic tangent.
pub fn tanh(x: f64) -> f64 {
    let size = x.abs();
    if size < TINY {
        x
    } else if x.is_nan() {
        NAN
    } else if size <= QUARTER_PI.hi {
        let t = Pair::product(x, x);
        (Pair::from(x) * odd_part(t) / even_part(t)).hi
    } else if size > 20.0 {
        1f64.copysign(x)
    } else {
        // 1 - 2 / (e^(2 x) + 1)
        let (m, k) = exp_pair((2.0 * size).into());
        (Pair::ONE - Pair::from(2.0) / (m.times_power(k) + 1.0)).hi.copysign(x)
    }
}

/// The logarithm of a positive and finite number.
fn ln_of(x: f64) -> Pair {
    let (m, k) = split(x);
    // Numbers just below 1 are to be near 1 here as well.
    if k == -1 { ln_pair(x.into(), 0) } else { ln_pair(m.into(), k) }
}

/// A logarithm where it is not an ordinary number.
fn ln_at_the_edge(x: f64) -> Option<f64> {
    if x > 0.0 && x < f64::INFINITY {
        None
    } else if x == 0.0 {
        Some(f64::NEG_INFINITY)
    } else if x == f64::INFINITY {
        Some(x)
    } else {
        Some(NAN)
    }
}

/// Natural logarithm. Minus infinity at zero, not a number below.
pub fn ln(x: f64) -> f64 {
    ln_at_the_edge(x).unwrap_or_else(|| ln_of(x).hi)
}

/// Logarithm to the base 10. Exact for powers of 10.
pub fn log10(x: f64) -> f64 {
    ln_at_the_edge(x).unwrap_or_else(|| (ln_of(x) * PER_LN_10).hi)
}

/// Logarithm to the base 2. Exact for powers of 2.
pub fn log2(x: f64) -> f64 {
    ln_at_the_edge(x).unwrap_or_else(|| (ln_of(x) * PER_LN_2).hi)
}

/// `ln(1 + x)`, with all digits also for small `x`.
pub fn ln_1p(x: f64) -> f64 {
    if x.abs() < 1e-18 {
        x
    } else {
        ln_at_the_edge(1.0 + x).unwrap_or_else(|| {
            if x.abs() < 0.01 { ln_near_one(x.into()).hi } else { ln_pair(Pair::sum(1.0, x), 0).hi }
        })
    }
}

/// Inverse of the hyperbolic sine.
pub fn asinh(x: f64) -> f64 {
    let size = x.abs();
    if size < TINY || size.is_infinite() {
        return x;
    }
    if x.is_nan() {
        return NAN;
    }
    let y = if size > 1e30 {
        ln_of(size) + LN_2
    } else {
        // ln(x + sqrt(x^2 + 1)), so written that small numbers keep their digits
        let square = Pair::product(size, size);
        ln_1p_pair(square / ((square + 1.0).sqrt() + 1.0) + size)
    };
    y.hi.copysign(x)
}

/// Inverse of the hyperbolic cosine. Not a number below 1.
pub fn acosh(x: f64) -> f64 {
    if !(x >= 1.0) {
        NAN
    } else if x.is_infinite() {
        x
    } else if x > 1e30 {
        (ln_of(x) + LN_2).hi
    } else {
        // ln(x + sqrt(x^2 - 1)), so written that numbers near 1 keep their digits
        let more = Pair::sum(x, -1.0);
        ln_1p_pair((more * (more + 2.0)).sqrt() + more).hi
    }
}

/// Inverse of the hyperbolic tangent. Not a number outside -1 to 1.
pub fn atanh(x: f64) -> f64 {
    let size = x.abs();
    if size < TINY {
        x
    } else if size < 0.005 {
        (Pair::from(x) * artanh_part(Pair::product(x, x))).hi
    } else if size < 1.0 {
        (ln_pair(Pair::sum(1.0, size) / Pair::sum(1.0, -size), 0) * 0.5).hi.copysign(x)
    } else if size == 1.0 {
        f64::INFINITY.copysign(x)
    } else {
        NAN
    }
}

/// `x` to the power `y`. Not a number if `x` is negative and `y` not whole.
pub fn pow(x: f64, y: f64) -> f64 {
    if y == 0.0 || x == 1.0 {
        return 1.0;
    }
    let whole = y.trunc() == y;
    if x.is_nan() || y.is_nan() || (x < 0.0 && x.is_finite() && !whole) {
        return NAN;
    }
    let size = x.abs();
    // Beyond 2^53 all numbers are even.
    let odd = whole && y.abs() < power(53) && (0.5 * y).trunc() != 0.5 * y;
    let signed = |v: f64| if odd && x.is_sign_negative() { -v } else { v };
    let limit = if (size > 1.0) == (y > 0.0) { f64::INFINITY } else { 0.0 };
    if size == 1.0 {
        return signed(1.0);
    }
    // The logarithm of a number that is not 1 is at least 2^-53.
    if size == 0.0 || size.is_infinite() || y.abs() > power(64) {
        return signed(limit);
    }
    let (m, k) = split(size);
    if whole && y.abs() <= 64.0 {
        // Products are exact as long as there is room for their digits.
        let n = y.abs() as i32;
        let (mut result, mut square) = (Pair::ONE, Pair::from(m));
        let mut left = n;
        while left > 0 {
            if left & 1 == 1 {
                result = result * square;
            }
            left >>= 1;
            if left > 0 {
                square = square * square;
            }
        }
        return signed(if y > 0.0 { result.scaled(n * k) } else { (Pair::ONE / result).scaled(-n * k) });
    }
    let exponent = ln_of(size) * y;
    if exponent.hi.abs() > 1000.0 {
        return signed(limit);
    }
    let (m, k) = exp_pair(exponent);
    signed(m.scaled(k))
}

/// `x` to a whole power.
pub fn powi(x: f64, n: i32) -> f64 {
    pow(x, n as f64)
}

/// Cube root.
pub fn cbrt(x: f64) -> f64 {
    if x == 0.0 || x.is_infinite() {
        return x;
    }
    if x.is_nan() {
        return NAN;
    }
    let (m, k) = split(x.abs());
    let a = m * power(k.rem_euclid(3));
    // One step of Newton's method doubles the digits.
    let y = math::exp(math::ln(a) / 3.0);
    let off = Pair::product(y, y) * y + -a;
    Pair::sum(y, -off.hi / (3.0 * y * y)).scaled(k.div_euclid(3)).copysign(x)
}

/// The square root of `x^2 + y^2`.
pub fn hypot(x: f64, y: f64) -> f64 {
    let (x, y) = (x.abs(), y.abs());
    if x.is_infinite() || y.is_infinite() {
        return f64::INFINITY;
    }
    if x.is_nan() || y.is_nan() {
        return NAN;
    }
    let (a, b) = if x > y { (x, y) } else { (y, x) };
    if b == 0.0 {
        return a;
    }
    let ((m, k), (n, l)) = (split(a), split(b));
    if k - l > 60 {
        return a;
    }
    let n = n * power(l - k);
    (Pair::product(m, m) + Pair::product(n, n)).sqrt().scaled(k)
}
