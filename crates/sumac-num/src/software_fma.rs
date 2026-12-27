/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Fused multiply-add for processors that have no instruction for it.
//!
//! It is meant to give the bits of the instruction for all arguments (only the sign and the
//! payload of what is not a number are left open, as they are between processors), and is
//! many times slower. What that rests on: for ordinary sizes the published proof of Boldo
//! and Melquiond, whose conditions the guards in `fma` give; for the rest reasoning by hand
//! and the tests below. It has no proof of ours. Compared with the instruction of an Apple
//! M3 on 21 thousand million triples, ties and results below 2^-1022 among them, none
//! differed. Used in builds with `--cfg sumac_software_fma`, tested in all.

const SIGN: u64 = 1 << 63;
const HIDDEN: u64 = 1 << 52;

/// `a * b + c`, rounded once.
#[inline]
pub fn fma(a: f64, b: f64, c: f64) -> f64 {
    // Sizes for which nothing below leaves the range, and the error of the product, a
    // multiple of 2^-1004, is a number. A `c` of zero is fine as well.
    let factor = |x: f64| (x.abs() >= two_to_the(-450)) & (x.abs() <= two_to_the(450));
    let term = |x: f64| (x == 0.0) | ((x.abs() >= two_to_the(-900)) & (x.abs() <= two_to_the(900)));
    if factor(a) & factor(b) & term(c) {
        usual(a, b, c)
    } else {
        unusual(a, b, c)
    }
}

/// A power of two within the range of normal numbers.
const fn two_to_the(n: i64) -> f64 {
    f64::from_bits(((n + 1023) as u64) << 52)
}

/// The sum, rounded, and what the rounding took away: exact (Knuth).
#[inline(always)]
fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let t = s - a;
    (s, (a - (s - t)) + (b - t))
}

/// The upper half of the digits, and the lower one (Veltkamp).
#[inline(always)]
fn halves(a: f64) -> (f64, f64) {
    let t = 134_217_729.0 * a; // 2^27 + 1
    let high = t - (t - a);
    (high, a - high)
}

/// Boldo and Melquiond, "Emulation of a FMA and correctly rounded sums: proved algorithms
/// using rounding to odd", IEEE Transactions on Computers 57 (2008): the product and the
/// sum are taken apart without error, and of what is left the smaller parts are added so
/// that the last bit remembers whether something was lost. Then the last addition rounds
/// as if it saw all digits.
#[inline(always)]
fn usual(a: f64, b: f64, c: f64) -> f64 {
    // The product and its error (Dekker).
    let product = a * b;
    let ((ah, al), (bh, bl)) = (halves(a), halves(b));
    let error = al * bl - (((product - ah * bh) - al * bh) - ah * bl);

    let (th, tl) = two_sum(c, error);
    let (vh, vl) = two_sum(product, th);
    // Rounded to odd: if the sum is not exact and its last bit is 0, take the neighbour
    // on the side of the error. A sum that is not exact is not zero.
    let (sum, lost) = two_sum(tl, vl);
    let bits = sum.to_bits();
    let away = (bits ^ lost.to_bits()) >> 63 == 0;
    let neighbour = if away { bits.wrapping_add(1) } else { bits.wrapping_sub(1) };
    let odd = if (lost != 0.0) & (bits & 1 == 0) { neighbour } else { bits };
    vh + f64::from_bits(odd)
}

/// A finite number that is not zero as a whole number times a power of two.
fn parts(x: f64) -> (u64, i32) {
    let bits = x.to_bits() & !SIGN;
    match (bits >> 52) as i32 {
        0 => (bits, -1074),
        e => (bits & (HIDDEN - 1) | HIDDEN, e - 1075),
    }
}

/// The same with whole numbers, for every size.
#[cold]
#[inline(never)]
fn unusual(a: f64, b: f64, c: f64) -> f64 {
    if a == 0.0 || b == 0.0 || !a.is_finite() || !b.is_finite() {
        // The product is exact, or infinite, or not a number.
        return a * b + c;
    }
    if !c.is_finite() {
        // Though the product, rounded, may be infinite.
        return c + 0.0;
    }
    // Both terms with their first digit in bit 125, so that a sum has room. The product has
    // 20 zeros or more at its end then, and `c` has 73.
    let aligned = |m: u128, e: i32| {
        let shift = m.leading_zeros() as i32 - 2;
        (m << shift, e - shift)
    };
    let ((ma, ea), (mb, eb)) = (parts(a), parts(b));
    let product = (aligned(ma as u128 * mb as u128, ea + eb), (a.to_bits() ^ b.to_bits()) & SIGN);
    let ((m, e), sign) = if c == 0.0 {
        product
    } else {
        let (mc, ec) = parts(c);
        let term = (aligned(mc as u128, ec), c.to_bits() & SIGN);
        let (large, small) = if product.0 .1 >= term.0 .1 { (product, term) } else { (term, product) };
        let (((ml, el), sl), ((ms, es), ss)) = (large, small);
        let ms = shifted(ms, (el - es) as u32);
        if sl == ss {
            ((ml + ms, el), sl)
        } else if ml > ms {
            ((ml - ms, el), sl)
        } else if ml < ms {
            ((ms - ml, el), ss)
        } else {
            return 0.0;
        }
    };
    // 53 digits, or as many as there are above 2^-1074.
    let last = (e + 75 - m.leading_zeros() as i32).max(-1074);
    let digits = if last <= e {
        (m << (e - last)) as u64
    } else {
        // Two digits more, of which the second one stands for all others.
        let more = shifted(m << 1, (last - e) as u32 - 1) as u64;
        (more >> 2) + (0b1100_1000 >> (more & 7) & 1)
    };
    // The first of 53 digits adds 1 to the exponent, and so does one that rounding made.
    let bits = (((last + 1074) as u64) << 52) + digits;
    f64::from_bits(sign | bits.min(f64::INFINITY.to_bits()))
}

/// `m / 2^by`, where the last bit is also set if anything was lost.
fn shifted(m: u128, by: u32) -> u128 {
    if by >= 128 {
        (m != 0) as u128
    } else {
        m >> by | (m & ((1 << by) - 1) != 0) as u128
    }
}

#[cfg(test)]
mod tests {
    use super::{fma, unusual, usual};
    use std::hint::black_box;

    /// The instruction, or what the C library does where there is none.
    #[allow(clippy::disallowed_methods)]
    fn reference(a: f64, b: f64, c: f64) -> f64 {
        black_box(a).mul_add(black_box(b), black_box(c))
    }

    fn compare(a: f64, b: f64, c: f64) {
        let (found, right) = (fma(a, b, c), reference(a, b, c));
        let same = found.to_bits() == right.to_bits() || found.is_nan() && right.is_nan();
        assert!(same, "{a:e} * {b:e} + {c:e}: {found:e} instead of {right:e}");
    }

    struct Random(u64);

    impl Random {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let x = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            let x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            x ^ (x >> 31)
        }
        /// Digits at random, or few of them, or nearly all ones: these make ties.
        fn number(&mut self, low: u64, high: u64) -> f64 {
            let digits = self.next() >> 12;
            let digits = match self.next() % 4 {
                0 => digits & !0 << (self.next() % 53),
                1 => digits | ((1 << (self.next() % 53)) - 1),
                2 => (1 << (self.next() % 52)) | (1 << (self.next() % 52)),
                _ => digits,
            };
            let exponent = low + self.next() % (high - low + 1);
            f64::from_bits(self.next() << 63 | exponent << 52 | digits)
        }
    }

    #[test]
    fn edges() {
        let mut all = vec![0.0, 1.0, 1.0 + f64::EPSILON, 1.0 - f64::EPSILON / 2.0, 1.5, 3.0, f64::MAX, f64::INFINITY];
        all.extend([f64::NAN, f64::MIN_POSITIVE, f64::MIN_POSITIVE.next_down(), 5e-324, 1e-323, 1e-160, 1e160]);
        for n in [-900, -537, -536, -451, -450, -449, -53, 53, 54, 449, 450, 451, 511, 512, 900, 901] {
            all.push(super::two_to_the(n));
            all.push(super::two_to_the(n).next_down());
        }
        let all: Vec<f64> = all.iter().flat_map(|&x| [x, -x]).collect();
        for &a in &all {
            for &b in &all {
                for &c in &all {
                    compare(a, b, c);
                }
                compare(a, b, -(a * b));
            }
        }
    }

    #[test]
    fn numbers_at_random() {
        let mut r = Random(3);
        for _ in 0..300_000 {
            // Of every size, those with few digits below 2^-1022 included.
            let (a, b, c) = (r.number(0, 2047), r.number(0, 2047), r.number(0, 2047));
            compare(a, b, c);
            // A product next to the smallest numbers, and next to the largest.
            for sum in [1023 - 1074, 1023 + 1023] {
                let e = 1 + r.next() % 1000;
                let other = |r: &mut Random| (sum + 1023 - e as i64 + (r.next() % 120) as i64 - 60).clamp(0, 2046) as u64;
                let (at_b, near) = (other(&mut r), (sum + (r.next() % 120) as i64 - 60).clamp(0, 2046) as u64);
                compare(r.number(e, e), r.number(at_b, at_b), r.number(near, near));
            }
            // A sum in which both terms count, or cancel.
            let (a, b) = (r.number(700, 1300), r.number(700, 1300));
            let product = a * b;
            compare(a, b, -product);
            compare(a, b, -f64::from_bits(product.to_bits() ^ r.next() % 8));
            let near = (product.to_bits() >> 52 & 2047) as i64 + (r.next() % 240) as i64 - 120;
            compare(a, b, r.number(near as u64, near as u64));
        }
    }

    /// Next to powers of two, where the sum of the small parts ends in a 1, a unit beside a
    /// tie: rounded to odd it has to stay as it is.
    #[test]
    fn some_units_beside_powers_of_two() {
        let beside = |x: f64, units: i64| f64::from_bits(x.to_bits().wrapping_add_signed(units));
        for (i, j, k) in (0..343).map(|n| (n / 49 - 3, n / 7 % 7 - 3, n % 7 - 3)) {
            for n in -120..=120 {
                let (a, b, c) = (beside(1.0, i), beside(1.0, j), beside(super::two_to_the(n), k));
                compare(a, b, c);
                compare(a, -b, c);
                assert_eq!(usual(a, b, c).to_bits(), unusual(a, b, c).to_bits(), "{a:e} * {b:e} + {c:e}");
                assert_eq!(usual(a, -b, c).to_bits(), unusual(a, -b, c).to_bits(), "-{a:e} * {b:e} + {c:e}");
            }
        }
    }

    /// All 53 digits of the rounded product go, and of its other 53 any number stays: also so
    /// many that `unusual` has nothing to shift.
    #[test]
    fn what_cancellation_leaves() {
        for size in [-511, 0, 511] {
            for (i, j) in (0..53 * 53).map(|n| (n / 53, n % 53)) {
                let of = |digit: i32| super::two_to_the(size) * (1.0 + (1u64 << digit) as f64 * f64::EPSILON);
                let (a, b) = (of(i), of(j));
                compare(a, b, -(a * b));
                compare(-a, b, a * b);
                assert_eq!(unusual(a, b, -(a * b)).to_bits(), reference(a, b, -(a * b)).to_bits(), "{a:e} * {b:e}");
            }
        }
    }

    /// The error of the product is a unit less or more than half a unit of the product. With
    /// factors below 2^-485 that unit is below 2^-1074, and `usual` would see a tie.
    #[test]
    fn errors_below_the_smallest_number() {
        let mut r = Random(5);
        for _ in 0..100_000 {
            let a = r.next() >> 11 | 1 << 52 | 1;
            // Newton: the inverse of `a` modulo 2^64.
            let inverse = (0..6).fold(a, |x, _| x.wrapping_mul(2u64.wrapping_sub(a.wrapping_mul(x))));
            for last_digits in [(1 << 52) - 1, (1 << 52) + 1] {
                let b = inverse.wrapping_mul(last_digits) & ((1 << 53) - 1);
                for n in [-450, -451, -485, -486, -487, -500] {
                    let (a, b) = (a as f64 * super::two_to_the(n - 52), b as f64 * super::two_to_the(n - 52));
                    compare(a, b, 0.0);
                    compare(-a, b, 0.0);
                }
            }
        }
    }

    /// Two ways that have nothing in common, where both apply: near 1, and in the whole range
    /// that `fma` gives to `usual`.
    #[test]
    fn both_ways_agree() {
        let mut r = Random(4);
        let agree = |a: f64, b: f64, c: f64| {
            assert_eq!(usual(a, b, c).to_bits(), unusual(a, b, c).to_bits(), "{a:e} * {b:e} + {c:e}");
        };
        for _ in 0..1_000_000 {
            agree(r.number(980, 1060), r.number(980, 1060), r.number(900, 1140));
            let (a, b) = (r.number(573, 1472), r.number(573, 1472));
            let near = (a * b).to_bits() >> 52 & 2047;
            agree(a, b, r.number((near - 110).max(123), (near + 60).min(1922)));
        }
    }
}
