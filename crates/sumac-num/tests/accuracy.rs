/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use sumac_num::{math, Dual, F64s, LaneWith, SimdLane};

/// Distance in units in the last place.
fn ulps(a: f64, b: f64) -> u64 {
    if a == b || (a.is_nan() && b.is_nan()) {
        return 0;
    }
    if !a.is_finite() || !b.is_finite() || a.is_sign_negative() != b.is_sign_negative() {
        return u64::MAX;
    }
    a.to_bits().abs_diff(b.to_bits())
}

/// Small deterministic generator so failures reproduce.
struct Rng(u64);
impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.unit()
    }
}

#[test]
fn exp_matches_std() {
    let mut r = Rng(1);
    let mut worst = 0;
    for i in 0..2_000_000 {
        let x = match i % 3 {
            0 => r.range(-707.9, 708.9),
            1 => r.range(-40.0, 40.0),
            _ => r.range(-1.0, 1.0),
        };
        worst = worst.max(ulps(math::exp(x), x.exp()));
    }
    assert!(worst <= 2, "worst exp error {worst} ulp");
    assert_eq!(math::exp(0.0), 1.0);
    assert_eq!(math::exp(-0.0), 1.0);
    assert_eq!(math::exp(-1e4), 0.0);
    assert_eq!(math::exp(f64::NEG_INFINITY), 0.0);
    assert_eq!(math::exp(1e4), f64::INFINITY);
    assert_eq!(math::exp(f64::INFINITY), f64::INFINITY);
    assert!(math::exp(f64::NAN).is_nan());
}

#[test]
fn ln_matches_std() {
    let mut r = Rng(2);
    let mut worst = 0;
    for i in 0..2_000_000 {
        let x = match i % 3 {
            0 => r.range(-700.0, 700.0).exp(),
            1 => r.range(0.5, 2.0),
            _ => 1.0 + r.range(-1e-6, 1e-6),
        };
        worst = worst.max(ulps(math::ln(x), x.ln()));
    }
    assert!(worst <= 2, "worst ln error {worst} ulp");
    assert_eq!(math::ln(1.0), 0.0);
    assert_eq!(math::ln(0.0), f64::NEG_INFINITY);
    assert_eq!(math::ln(f64::INFINITY), f64::INFINITY);
    assert!(math::ln(-1.0).is_nan());
    assert!(math::ln(f64::NAN).is_nan());
    assert!(ulps(math::ln(5e-324), 5e-324f64.ln()) <= 2);
    assert!(ulps(math::ln(1e-310), 1e-310f64.ln()) <= 2);
}

/// A made-up function that uses every operation, with a data-dependent branch.
fn sample<L: LaneWith<Dual<L, 3>>>(x: Dual<L, 3>, y: Dual<L, 3>, z: Dual<L, 3>, p: L) -> Dual<L, 3> {
    let k = |c: f64| L::splat(c);
    let a = (x * y + p * z).sq() + k(1.0);
    let b = (a.sqrt() + (z / a).exp()).ln();
    let c = L::cond(
        x.v.is_gt(y.v),
        || (b.recip() - p) * (y * y + k(0.5)).powf(k(0.44)),
        || k(2.0) / (a + b) - x / k(3.0),
    );
    (p - c).max(b * k(0.1)) + (-c).abs().min(a)
}

#[test]
fn derivatives_match_finite_differences() {
    let mut r = Rng(3);
    let f = |x: f64, y: f64, z: f64, p: f64| {
        sample(Dual::input(x, 0), Dual::input(y, 1), Dual::input(z, 2), p)
    };
    for _ in 0..20_000 {
        let (x, y, z, p) = (r.range(-2.0, 2.0), r.range(-2.0, 2.0), r.range(-2.0, 2.0), r.range(0.1, 1.5));
        // Stay clear of the kinks, where a finite difference means nothing.
        if (x - y).abs() < 1e-3 {
            continue;
        }
        let g = f(x, y, z, p);
        let h = 1e-6;
        let fd = [
            (f(x + h, y, z, p).v - f(x - h, y, z, p).v) / (2.0 * h),
            (f(x, y + h, z, p).v - f(x, y - h, z, p).v) / (2.0 * h),
            (f(x, y, z + h, p).v - f(x, y, z - h, p).v) / (2.0 * h),
        ];
        let kink = (0..3).any(|k| {
            let mut a = [x, y, z];
            let mut b = [x, y, z];
            a[k] += h;
            b[k] -= h;
            let (ga, gb) = (f(a[0], a[1], a[2], p), f(b[0], b[1], b[2], p));
            (ga.d[k] - gb.d[k]).abs() > 1e-3 * (1.0 + g.d[k].abs())
        });
        if kink {
            continue;
        }
        for k in 0..3 {
            assert!(
                (g.d[k] - fd[k]).abs() < 1e-5 * (1.0 + g.d[k].abs()),
                "d{k} at {x} {y} {z} {p}: {} vs {}",
                g.d[k],
                fd[k]
            );
        }
    }
}

/// The lane width must never change a result, not even in the last bit.
#[test]
fn every_width_is_bit_identical() {
    fn check<const W: usize>() {
        let mut r = Rng(4);
        for _ in 0..20_000 {
            let col: Vec<Vec<f64>> = (0..4).map(|_| (0..W).map(|_| r.range(-3.0, 3.0)).collect()).collect();
            let l = |c: usize| F64s::<W>::load(&col[c]);
            let g = sample(Dual::input(l(0), 0), Dual::input(l(1), 1), Dual::input(l(2), 2), l(3));
            for i in 0..W {
                let s = sample(
                    Dual::input(col[0][i], 0),
                    Dual::input(col[1][i], 1),
                    Dual::input(col[2][i], 2),
                    col[3][i],
                );
                assert_eq!(s.v.to_bits(), g.v.get(i).to_bits());
                for k in 0..3 {
                    // The compiler may give a zero the other sign ("Determinism" in docs/architecture.md).
                    assert_eq!(s.d[k], g.d[k].get(i));
                }
            }
        }
    }
    check::<1>();
    check::<2>();
    check::<4>();
    check::<8>();
}
