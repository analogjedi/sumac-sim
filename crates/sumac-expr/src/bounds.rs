/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What an expression can do while one of its inputs runs through an interval.
//!
//! Interval arithmetic: every operation returns limits that no value of its
//! arguments can escape. Unlike samples, limits cannot overlook a narrow pulse.
//! They may be too wide, but become exact as the interval shrinks.

use crate::ast::{BinOp, Func};
use crate::functions::{operator, unary, unary_slope};
use sumac_num::math::{ln, max, min};
use sumac_num::real::{cos, pow, sin};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// Limits of a value and of its slope by the input that runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub low: f64,
    pub high: f64,
    /// Infinite where the value may jump.
    pub slope: [f64; 2],
}

const JUMP: [f64; 2] = [f64::NEG_INFINITY, f64::INFINITY];
const FLAT: [f64; 2] = [0.0, 0.0];

fn add(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] + b[0], a[1] + b[1]]
}
fn mul(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    // Zero times infinity: no slope at all, however steep the other factor.
    let p = |x: f64, y: f64| if x == 0.0 || y == 0.0 { 0.0 } else { x * y };
    let all = [p(a[0], b[0]), p(a[0], b[1]), p(a[1], b[0]), p(a[1], b[1])];
    [all.iter().copied().fold(f64::INFINITY, min), all.iter().copied().fold(f64::NEG_INFINITY, max)]
}
fn hull(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [min(a[0], b[0]), max(a[1], b[1])]
}
/// Limits of |x|.
fn sizes(a: [f64; 2]) -> [f64; 2] {
    let (l, h) = (a[0].abs(), a[1].abs());
    [if a[0] <= 0.0 && a[1] >= 0.0 { 0.0 } else { min(l, h) }, max(l, h)]
}

impl Bounds {
    pub fn constant(x: f64) -> Bounds {
        Bounds { low: x, high: x, slope: FLAT }
    }
    /// The input that runs from `low` to `high`.
    pub fn running(low: f64, high: f64) -> Bounds {
        Bounds { low, high, slope: [1.0, 1.0] }
    }
    fn new(v: [f64; 2], slope: [f64; 2]) -> Bounds {
        Bounds { low: v[0], high: v[1], slope }
    }
    fn v(self) -> [f64; 2] {
        [self.low, self.high]
    }
    fn is_constant(self) -> bool {
        self.low == self.high
    }
    /// One of 0 and 1, if it is certain which.
    fn truth(certainly: bool, possibly: bool) -> Bounds {
        match (certainly, possibly) {
            (true, _) => Bounds::constant(1.0),
            (_, false) => Bounds::constant(0.0),
            _ => Bounds { low: 0.0, high: 1.0, slope: JUMP },
        }
    }
    fn is_true(self) -> bool {
        self.low > 0.0 || self.high < 0.0
    }
    fn is_false(self) -> bool {
        self.low == 0.0 && self.high == 0.0
    }
    pub(crate) fn neg(self) -> Bounds {
        Bounds::new([-self.high, -self.low], [-self.slope[1], -self.slope[0]])
    }
    pub(crate) fn not(self) -> Bounds {
        Bounds::truth(self.is_false(), !self.is_true())
    }
    pub(crate) fn square(self) -> Bounds {
        let s = sizes(self.v());
        Bounds::new([s[0] * s[0], s[1] * s[1]], mul([2.0 * self.low, 2.0 * self.high], self.slope))
    }
    fn times(self, b: Bounds) -> Bounds {
        Bounds::new(mul(self.v(), b.v()), add(mul(self.v(), b.slope), mul(b.v(), self.slope)))
    }
    /// `c ? self : b`
    pub(crate) fn choose(c: Bounds, a: Bounds, b: Bounds) -> Bounds {
        if c.is_true() {
            a
        } else if c.is_false() {
            b
        } else {
            Bounds::new(hull(a.v(), b.v()), JUMP)
        }
    }
    /// Straight lines through `points`, level outside.
    pub(crate) fn table(self, points: &[(f64, f64)], value: impl Fn(f64) -> f64) -> Bounds {
        let mut v = hull([value(self.low); 2], [value(self.high); 2]);
        let mut slope = if self.low < points[0].0 || self.high > points[points.len() - 1].0 { FLAT } else { [f64::INFINITY, f64::NEG_INFINITY] };
        for (a, b) in points.iter().zip(&points[1..]).filter(|(a, b)| b.0 >= self.low && a.0 <= self.high) {
            let s = if b.0 > a.0 { [(b.1 - a.1) / (b.0 - a.0); 2] } else { JUMP };
            slope = hull(slope, s);
            if b.0 <= self.high {
                // Where the line ends, which may be one bit beside the next point.
                v = hull(v, [a.1 + (b.1 - a.1); 2]);
            }
        }
        for p in points.iter().filter(|p| p.0 >= self.low && p.0 <= self.high) {
            v = hull(v, [p.1; 2]);
        }
        if slope[0] > slope[1] {
            slope = FLAT;
        }
        Bounds::new(v, mul(slope, self.slope))
    }

    /// Nothing if the operation has no rule here.
    pub(crate) fn binary(op: BinOp, a: Bounds, b: Bounds) -> Option<Bounds> {
        Some(match op {
            BinOp::Add => Bounds::new(add(a.v(), b.v()), add(a.slope, b.slope)),
            BinOp::Sub => Bounds::binary(BinOp::Add, a, b.neg())?,
            BinOp::Mul => a.times(b),
            BinOp::Div => {
                if b.low <= 0.0 && b.high >= 0.0 {
                    if !b.is_constant() {
                        return None;
                    }
                    return Some(Bounds::new([a.low / 1e-12, a.high / 1e-12], mul(a.slope, [1e12; 2])));
                }
                let inverse = [1.0 / b.high, 1.0 / b.low];
                let all = [a.low / b.low, a.low / b.high, a.high / b.low, a.high / b.high];
                let y = all.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |m, &x| hull(m, [x; 2]));
                let slope = mul(add(a.slope, Bounds::new(mul(y, b.slope), FLAT).neg().v()), inverse);
                Bounds::new(y, slope)
            }
            BinOp::Pow => {
                if a.low > 0.0 {
                    // Monotonic in each argument by itself.
                    return power(a, b);
                }
                if !b.is_constant() {
                    return None;
                }
                let n = b.low.round();
                if n < 1.0 || n > 1e6 {
                    return None;
                }
                if a.high > 0.0 && n != b.low {
                    return None;
                }
                let at = |x: f64, n: f64| pow(x, n);
                let limits = |n: f64| {
                    if n == 0.0 {
                        [1.0, 1.0]
                    } else if n % 2.0 == 0.0 {
                        let s = sizes(a.v());
                        [at(s[0], n), at(s[1], n)]
                    } else {
                        [at(a.low, n), at(a.high, n)]
                    }
                };
                Bounds::new(limits(n), mul(mul([n, n], limits(n - 1.0)), a.slope))
            }
            BinOp::Lt => Bounds::truth(a.high < b.low, a.low < b.high),
            BinOp::Le => Bounds::truth(a.high <= b.low, a.low <= b.high),
            BinOp::Gt => Bounds::truth(a.low > b.high, a.high > b.low),
            BinOp::Ge => Bounds::truth(a.low >= b.high, a.high >= b.low),
            BinOp::Eq | BinOp::Ne => {
                let same = a.is_constant() && b.is_constant() && a.low == b.low;
                let maybe = a.low <= b.high && b.low <= a.high;
                let equal = Bounds::truth(same, maybe);
                if op == BinOp::Eq { equal } else { equal.not() }
            }
            BinOp::And => Bounds::truth(a.is_true() && b.is_true(), !a.is_false() && !b.is_false()),
            BinOp::Or => Bounds::truth(a.is_true() || b.is_true(), !a.is_false() || !b.is_false()),
            BinOp::Rem => {
                if !b.is_constant() || b.low == 0.0 {
                    return None;
                }
                let m = b.low.abs();
                if (a.low / m).trunc() == (a.high / m).trunc() {
                    return Some(Bounds::new([operator(op, a.low, m), operator(op, a.high, m)], a.slope));
                }
                // A quotient that is rounded up to a whole number leaves a little less than nothing.
                let less = |x: f64| x.abs() * f64::EPSILON;
                let low = if a.low < 0.0 { -m } else { -less(a.high) };
                Bounds::new([low, if a.high > 0.0 { m } else { less(a.low) }], JUMP)
            }
        })
    }

    pub(crate) fn unary(self, f: Func) -> Option<Bounds> {
        let x = self;
        let rising = |slope: [f64; 2]| Bounds::new([unary(f, x.low), unary(f, x.high)], mul(slope, x.slope));
        let at = |x: f64| unary_slope(f, x, unary(f, x));
        // Slopes that grow or fall with the size of the argument.
        let by_size = || {
            let s = sizes(x.v());
            let (a, b) = (at(s[0]), at(s[1]));
            [min(a, b), max(a, b)]
        };
        let by_order = || {
            let (a, b) = (at(x.low), at(x.high));
            [min(a, b), max(a, b)]
        };
        Some(match f {
            Func::Exp => rising(by_order()),
            Func::Ln | Func::Log10 | Func::Sqrt | Func::Acosh => {
                let edge = if f == Func::Acosh { 1.0 } else { 0.0 };
                rising(if x.low > edge { by_order() } else { [0.0, f64::INFINITY] })
            }
            Func::Tanh | Func::Atan | Func::Asinh | Func::Sinh => rising(by_size()),
            Func::Asin | Func::Atanh => {
                rising(if x.low > -1.0 && x.high < 1.0 { by_size() } else { [0.0, f64::INFINITY] })
            }
            Func::Acos => Bounds::new([unary(f, x.high), unary(f, x.low)], x.unary(Func::Asin)?.neg().slope),
            Func::Cosh => {
                let s = sizes(x.v());
                Bounds::new([unary(f, s[0]), unary(f, s[1])], mul(by_order(), x.slope))
            }
            Func::Abs => {
                let sign = if x.low >= 0.0 { [1.0; 2] } else if x.high <= 0.0 { [-1.0; 2] } else { [-1.0, 1.0] };
                Bounds::new(sizes(x.v()), mul(sign, x.slope))
            }
            Func::Ramp => {
                let on = if x.low >= 0.0 { [1.0; 2] } else if x.high <= 0.0 { FLAT } else { [0.0, 1.0] };
                rising(on)
            }
            Func::Sin => Bounds::new(wave(sin, FRAC_PI_2, x), mul(wave(cos, 0.0, x), x.slope)),
            Func::Cos => Bounds::new(wave(cos, 0.0, x), mul(wave(|x| -sin(x), -FRAC_PI_2, x), x.slope)),
            Func::Tan => {
                let y = rising(FLAT);
                // In less than half a turn it falls across a pole and nowhere else.
                if !(x.high - x.low < 3.0) || y.low > y.high {
                    return None;
                }
                let s = sizes(y.v());
                Bounds::new(y.v(), mul([1.0 + s[0] * s[0], 1.0 + s[1] * s[1]], x.slope))
            }
            Func::Sgn | Func::Step | Func::Floor | Func::Ceil | Func::Nint | Func::Int => {
                let y = rising(FLAT);
                if y.is_constant() { y } else { Bounds::new(y.v(), JUMP) }
            }
            _ => return None,
        })
    }

    pub(crate) fn binary_func(f: Func, a: Bounds, b: Bounds) -> Option<Bounds> {
        Some(match f {
            Func::Min => {
                let v = [min(a.low, b.low), min(a.high, b.high)];
                let slope = if a.high < b.low { a.slope } else if b.high < a.low { b.slope } else { hull(a.slope, b.slope) };
                Bounds::new(v, slope)
            }
            Func::Max => Bounds::binary_func(Func::Min, a.neg(), b.neg())?.neg(),
            Func::Pwr | Func::Pwrs if a.low > 0.0 => return power(a, b),
            Func::Pwr | Func::Pwrs => {
                if !b.is_constant() || b.low < 1.0 {
                    return None;
                }
                let n = b.low;
                let s = sizes(a.v());
                let size = [pow(s[0], n), pow(s[1], n)];
                let steep = [n * pow(s[0], n - 1.0), n * pow(s[1], n - 1.0)];
                if f == Func::Pwrs {
                    let at = |x: f64| pow(x.abs(), n).copysign(x);
                    Bounds::new([at(a.low), at(a.high)], mul(steep, a.slope))
                } else {
                    let sign = if a.high <= 0.0 { [-1.0; 2] } else { [-1.0, 1.0] };
                    Bounds::new(size, mul(mul(steep, sign), a.slope))
                }
            }
            _ => return None,
        })
    }

    /// Nothing larger than a double can hold comes out of an operation.
    pub(crate) fn finite(self) -> Bounds {
        let c = |x: f64| x.clamp(-f64::MAX, f64::MAX);
        let clipped = self.low.is_infinite() || self.high.is_infinite();
        Bounds { low: c(self.low), high: c(self.high), slope: if clipped { hull(self.slope, FLAT) } else { self.slope } }
    }
}

/// `a^b` for positive `a`.
fn power(a: Bounds, b: Bounds) -> Option<Bounds> {
    let corners = |b: [f64; 2]| {
        let all = [pow(a.low, b[0]), pow(a.low, b[1]), pow(a.high, b[0]), pow(a.high, b[1])];
        [all.iter().copied().fold(f64::INFINITY, min), all.iter().copied().fold(f64::NEG_INFINITY, max)]
    };
    let y = corners(b.v());
    let by_a = mul(b.v(), corners([b.low - 1.0, b.high - 1.0]));
    let by_b = if b.slope == FLAT { FLAT } else { mul(mul([ln(a.low), ln(a.high)], y), b.slope) };
    Some(Bounds::new(y, add(mul(by_a, a.slope), by_b)))
}

/// Limits of a sine wave `f` that has a crest at `crest`.
fn wave(f: impl Fn(f64) -> f64, crest: f64, x: Bounds) -> [f64; 2] {
    if !(x.high - x.low < TAU) {
        return [-1.0, 1.0];
    }
    let (a, b) = (f(x.low), f(x.high));
    // Whether `phase` plus whole turns lies between.
    let passes = |phase: f64| ((x.high - phase) / TAU).floor() >= ((x.low - phase) / TAU).ceil();
    [if passes(crest + PI) { -1.0 } else { min(a, b) }, if passes(crest) { 1.0 } else { max(a, b) }]
}
