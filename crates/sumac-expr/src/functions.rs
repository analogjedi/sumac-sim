/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What every operator and function means, at every point.
//!
//! A simulator evaluates expressions at points the designer never had in mind.
//! A Newton iterate may well put a negative voltage under a square root, or a
//! zero under a fraction, on its way to a perfectly good solution, and a single
//! "not a number" would then spread through all of it. So inside a
//! [`Program`](crate::Program) everything is defined for every finite argument,
//! and gives a finite result:
//!
//! | Where | Value | Slope |
//! |---|---|---|
//! | outside the domain: `sqrt(-1)`, `asin(2)`, `ln(-1)` | at the nearest point of the domain (for `ln`, the smallest normal number) | 0 |
//! | division by zero | as if the divisor were 1e-12 | likewise |
//! | slope infinite at the edge of the domain: `sqrt` at 0, `asin` at 1 | exact | that found 1e-12 inside |
//! | corner: `abs(0)`, `max(x, x)`, a breakpoint of a table | exact | mean of the slopes on both sides |
//! | jump: `sgn`, `floor`, comparisons | exact | that of the pieces between the jumps |
//! | exponentials beyond 1e99 | continue along the tangent | that of the tangent |
//! | any other overflow | the largest finite number | likewise |
//!
//! Powers need more words:
//!
//! | | x > 0 | x < 0 | x = 0 |
//! |---|---|---|---|
//! | `x ^ y` ([`BinOp::Pow`]) | x^y | x^n, n being y rounded to a whole number | 0, even for y = 0 |
//! | `pwr` ([`Func::Pwr`]) | x^y | \|x\|^y | 0 for y > 0, 1 for y = 0, else (1e-12)^y |
//! | `pwrs` ([`Func::Pwrs`]) | x^y | -\|x\|^y | 0, but 1 for y = 0 |
//!
//! `x % y` has the sign of x. As in ngspice it is what the quotient x/y leaves,
//! after that has been rounded to a double: `1.5 % 0.1` is 0 up to rounding,
//! although the double nearest to 0.1 fits only 14 times into 1.5.
//!
//! An argument that is not a number still gives a result that is not a number,
//! so that a failure elsewhere is not hidden.

use crate::ast::{BinOp, Func};
use sumac_num::{math, real};

/// How far to step away from a point where the value or the slope is infinite.
/// Large enough that a Newton step computed there stays within reason, small
/// enough that it never shows in a result.
const ASIDE: f64 = 1e-12;

/// Exponentials continue as straight lines beyond this point, where e^x = 1e99.
const EXP_LINEAR: f64 = 227.955_924_206_410_52;
const EXP_AT_LINEAR: f64 = 1e99;

/// The largest double below 1, the edge of the domain of `atanh`.
const BELOW_ONE: f64 = 1.0 - f64::EPSILON / 2.0;

/// Replaces an overflow by the largest finite number. Keeps NaN.
#[inline(always)]
pub(crate) fn finite(x: f64) -> f64 {
    x.clamp(-f64::MAX, f64::MAX)
}

fn truth(b: bool) -> f64 {
    if b {
        1.0
    } else {
        0.0
    }
}

fn exp(x: f64) -> f64 {
    if x > EXP_LINEAR {
        EXP_AT_LINEAR * (1.0 + (x - EXP_LINEAR))
    } else {
        math::exp(x)
    }
}

/// Value of a function of one argument.
#[inline]
pub(crate) fn unary(f: Func, x: f64) -> f64 {
    match f {
        // `max` would turn NaN into 0.
        Func::Sqrt => (if x < 0.0 { 0.0 } else { x }).sqrt(),
        Func::Exp => exp(x),
        Func::Ln => math::ln(if x < f64::MIN_POSITIVE { f64::MIN_POSITIVE } else { x }),
        Func::Log10 => real::log10(if x < f64::MIN_POSITIVE { f64::MIN_POSITIVE } else { x }),
        Func::Abs => x.abs(),
        Func::Sgn => {
            if x > 0.0 {
                1.0
            } else if x < 0.0 {
                -1.0
            } else {
                x
            }
        }
        Func::Sin => real::sin(x),
        Func::Cos => real::cos(x),
        Func::Tan => real::tan(x),
        Func::Asin => real::asin(x.clamp(-1.0, 1.0)),
        Func::Acos => real::acos(x.clamp(-1.0, 1.0)),
        Func::Atan => real::atan(x),
        Func::Sinh => {
            if x.abs() > EXP_LINEAR {
                0.5 * exp(x.abs()).copysign(x)
            } else {
                real::sinh(x)
            }
        }
        Func::Cosh => {
            if x.abs() > EXP_LINEAR {
                0.5 * exp(x.abs())
            } else {
                real::cosh(x)
            }
        }
        Func::Tanh => real::tanh(x),
        Func::Asinh => real::asinh(x),
        Func::Acosh => real::acosh(if x < 1.0 { 1.0 } else { x }),
        Func::Atanh => real::atanh(x.clamp(-BELOW_ONE, BELOW_ONE)),
        Func::Floor => x.floor(),
        Func::Ceil => x.ceil(),
        Func::Nint => x.round_ties_even(),
        Func::Int => x.trunc(),
        Func::Step => {
            if x.is_nan() {
                x
            } else {
                truth(x > 0.0)
            }
        }
        Func::Ramp => {
            if x < 0.0 {
                0.0
            } else {
                x
            }
        }
        Func::Atan2 | Func::Min | Func::Max | Func::Pwr | Func::Pwrs | Func::Limit => {
            unreachable!("{f:?} takes several arguments")
        }
    }
}

/// What is wrong with the value of [`unary`], if anything.
pub(crate) fn unary_fault(f: Func, x: f64) -> Option<&'static str> {
    let continued = match f {
        Func::Exp => x > EXP_LINEAR,
        Func::Sinh | Func::Cosh => x.abs() > EXP_LINEAR,
        _ => false,
    };
    if continued {
        Some("exponential above 1e99")
    } else {
        f.exact(&[x]).err()
    }
}

/// Slope of a function of one argument; `y` is its value at `x`.
#[inline]
pub(crate) fn unary_slope(f: Func, x: f64, y: f64) -> f64 {
    match f {
        Func::Sqrt => {
            if x > 0.0 {
                0.5 / y
            } else if x == 0.0 {
                0.5 / ASIDE.sqrt()
            } else {
                0.0
            }
        }
        Func::Exp => {
            if x > EXP_LINEAR {
                EXP_AT_LINEAR
            } else {
                y
            }
        }
        Func::Ln => log_slope(x),
        Func::Log10 => std::f64::consts::LOG10_E * log_slope(x),
        Func::Abs => unary(Func::Sgn, x),
        Func::Sin => real::cos(x),
        Func::Cos => -real::sin(x),
        Func::Tan => 1.0 + y * y,
        Func::Asin => arc_slope(x),
        Func::Acos => -arc_slope(x),
        Func::Atan => 1.0 / (1.0 + x * x),
        Func::Sinh => unary(Func::Cosh, x.clamp(-EXP_LINEAR, EXP_LINEAR)),
        Func::Cosh => unary(Func::Sinh, x.clamp(-EXP_LINEAR, EXP_LINEAR)),
        Func::Tanh => {
            // 1 - y^2 would lose all its digits where tanh is nearly flat.
            let c = real::cosh(x);
            1.0 / (c * c)
        }
        Func::Asinh => 1.0 / real::hypot(x, 1.0),
        Func::Acosh => {
            if x < 1.0 {
                0.0
            } else {
                let above = if x == 1.0 { ASIDE } else { x - 1.0 };
                1.0 / (above.sqrt() * (x + 1.0).sqrt())
            }
        }
        Func::Atanh => {
            if x.abs() > BELOW_ONE {
                0.0
            } else {
                1.0 / ((1.0 - x) * (1.0 + x))
            }
        }
        Func::Ramp => {
            if x > 0.0 {
                1.0
            } else if x == 0.0 {
                0.5
            } else {
                0.0
            }
        }
        Func::Sgn | Func::Floor | Func::Ceil | Func::Nint | Func::Int | Func::Step => 0.0,
        Func::Atan2 | Func::Min | Func::Max | Func::Pwr | Func::Pwrs | Func::Limit => {
            unreachable!("{f:?} takes several arguments")
        }
    }
}

fn log_slope(x: f64) -> f64 {
    if x >= f64::MIN_POSITIVE {
        1.0 / x
    } else if x < 0.0 {
        0.0
    } else {
        1.0 / ASIDE
    }
}

/// 1 / sqrt(1 - x^2)
fn arc_slope(x: f64) -> f64 {
    let x = x.abs();
    if x > 1.0 {
        0.0
    } else {
        let inside = if x == 1.0 { ASIDE } else { 1.0 - x };
        1.0 / (inside * (1.0 + x)).sqrt()
    }
}

/// `a^b`. For IEEE 754 `NaN^0` and `1^NaN` are 1. Here that would hide a failure elsewhere,
/// and with a sign that depends on the processor if it is taken from that `NaN`.
fn power(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        a + b
    } else {
        real::pow(a, b)
    }
}

/// Value of a function of two arguments.
#[inline]
pub(crate) fn binary_func(f: Func, a: f64, b: f64) -> f64 {
    match f {
        // Adding 0 turns -0 into 0. The sign of a zero is an accident of how it
        // was computed and must not decide between pi and -pi.
        Func::Atan2 => real::atan2(a + 0.0, b + 0.0),
        // Written so that a NaN on either side survives.
        Func::Min => {
            if a < b || a.is_nan() {
                a
            } else {
                b
            }
        }
        Func::Max => {
            if a > b || a.is_nan() {
                a
            } else {
                b
            }
        }
        Func::Pwr => {
            if a == 0.0 && b < 0.0 {
                real::pow(ASIDE, b)
            } else {
                power(a.abs(), b)
            }
        }
        Func::Pwrs => {
            if a == 0.0 {
                if b == 0.0 {
                    1.0
                } else if b.is_nan() {
                    b
                } else {
                    0.0
                }
            } else {
                power(a.abs(), b).copysign(a)
            }
        }
        _ => unreachable!("{f:?} does not take two arguments"),
    }
}

/// Slopes of a function of two arguments; `y` is its value at `(a, b)`.
#[inline]
pub(crate) fn binary_func_slopes(f: Func, a: f64, b: f64, y: f64) -> (f64, f64) {
    match f {
        Func::Atan2 => {
            let r2 = a * a + b * b;
            if r2 == 0.0 {
                (0.0, 0.0)
            } else {
                (b / r2, -a / r2)
            }
        }
        Func::Min => pick(a < b, a == b),
        Func::Max => pick(a > b, a == b),
        Func::Pwr => {
            if a == 0.0 {
                (0.0, 0.0)
            } else {
                (b * y / a, y * math::ln(a.abs()))
            }
        }
        Func::Pwrs => {
            if a == 0.0 {
                (power_slope_at_zero(b), 0.0)
            } else {
                (b * y / a, y * math::ln(a.abs()))
            }
        }
        _ => unreachable!("{f:?} does not take two arguments"),
    }
}

fn pick(first: bool, tie: bool) -> (f64, f64) {
    if tie {
        (0.5, 0.5)
    } else if first {
        (1.0, 0.0)
    } else {
        (0.0, 1.0)
    }
}

/// Slope of x^p at x = 0, approached from above.
fn power_slope_at_zero(p: f64) -> f64 {
    if p == 1.0 {
        1.0
    } else if p > 0.0 && p < 1.0 {
        p * real::pow(ASIDE, p - 1.0)
    } else {
        0.0
    }
}

/// How often `b` fits into `a`: the state in which `a % b` is. The remainder of a
/// quotient so large that it has no fraction does not count as jumping.
pub(crate) fn whole_quotient(a: f64, b: f64) -> f64 {
    if b == 0.0 {
        0.0
    } else {
        finite(a / b).trunc()
    }
}

fn remainder(a: f64, b: f64) -> f64 {
    const HAS_NO_FRACTION: f64 = 4_503_599_627_370_496.0;
    let quotient = a / b;
    if quotient.abs() < HAS_NO_FRACTION {
        math::fma(-b, quotient.trunc(), a)
    } else {
        a % b
    }
}

fn divisor(b: f64) -> f64 {
    if b == 0.0 {
        ASIDE
    } else {
        b
    }
}

/// Value of an operator.
#[inline]
pub(crate) fn operator(op: BinOp, a: f64, b: f64) -> f64 {
    match op {
        BinOp::Add => a + b,
        BinOp::Sub => a - b,
        BinOp::Mul => a * b,
        BinOp::Div => a / divisor(b),
        BinOp::Rem => {
            if b == 0.0 {
                0.0
            } else {
                remainder(a, b)
            }
        }
        BinOp::Pow => {
            if a > 0.0 {
                power(a, b)
            } else if a < 0.0 {
                power(a, b.round())
            } else if a == 0.0 {
                0.0
            } else {
                a
            }
        }
        BinOp::Lt => truth(a < b),
        BinOp::Le => truth(a <= b),
        BinOp::Gt => truth(a > b),
        BinOp::Ge => truth(a >= b),
        BinOp::Eq => truth(a == b),
        BinOp::Ne => truth(a != b),
        BinOp::And => truth(a != 0.0 && b != 0.0),
        BinOp::Or => truth(a != 0.0 || b != 0.0),
    }
}

/// Slopes of an operator; `y` is its value at `(a, b)`.
#[inline]
pub(crate) fn operator_slopes(op: BinOp, a: f64, b: f64, y: f64) -> (f64, f64) {
    match op {
        BinOp::Add => (1.0, 1.0),
        BinOp::Sub => (1.0, -1.0),
        BinOp::Mul => (b, a),
        BinOp::Div => {
            let b = divisor(b);
            (1.0 / b, -y / b)
        }
        BinOp::Rem => {
            if b == 0.0 {
                (0.0, 0.0)
            } else {
                (1.0, -finite(a / b).trunc())
            }
        }
        BinOp::Pow => {
            if a > 0.0 {
                (b * y / a, y * math::ln(a))
            } else if a < 0.0 {
                (b.round() * y / a, 0.0)
            } else {
                (power_slope_at_zero(b), 0.0)
            }
        }
        _ => (0.0, 0.0),
    }
}

impl BinOp {
    /// The value for a parameter, or what is wrong with the operands. Unlike a
    /// [`Program`](crate::Program), this never invents a value at a pole.
    pub fn exact(self, a: f64, b: f64) -> Result<f64, &'static str> {
        match self {
            BinOp::Div | BinOp::Rem if b == 0.0 => Err("division by zero"),
            BinOp::Pow if a == 0.0 && b < 0.0 => Err("zero to a negative power"),
            BinOp::Pow if a < 0.0 && b.fract() != 0.0 => Err("negative number to a fractional power"),
            _ => checked(operator(self, a, b)),
        }
    }
}

impl Func {
    /// The value for a parameter, or what is wrong with the arguments. Unlike a
    /// [`Program`](crate::Program), this never invents a value outside the
    /// function's domain.
    ///
    /// # Panics
    /// If the number of arguments is not [`Func::arity`].
    pub fn exact(self, args: &[f64]) -> Result<f64, &'static str> {
        assert_eq!(args.len(), self.arity(), "arguments of {self:?}");
        let x = args[0];
        match self {
            Func::Sqrt if x < 0.0 => Err("square root of a negative number"),
            Func::Ln | Func::Log10 if x <= 0.0 => Err("logarithm of a number that is not positive"),
            Func::Asin | Func::Acos if x.abs() > 1.0 => Err("inverse sine or cosine of a number beyond 1"),
            Func::Acosh if x < 1.0 => Err("acosh of a number below 1"),
            Func::Atanh if x.abs() >= 1.0 => Err("atanh of a number not between -1 and 1"),
            Func::Pwr | Func::Pwrs if x == 0.0 && args[1] < 0.0 => Err("zero to a negative power"),
            // The straight continuation is for trial solutions only.
            Func::Exp => checked(math::exp(x)),
            Func::Sinh => checked(real::sinh(x)),
            Func::Cosh => checked(real::cosh(x)),
            Func::Limit => checked(limit(x, args[1], args[2])),
            _ if self.arity() == 2 => checked(binary_func(self, x, args[1])),
            _ => checked(unary(self, x)),
        }
    }
}

fn limit(x: f64, lo: f64, hi: f64) -> f64 {
    binary_func(Func::Min, binary_func(Func::Max, x, lo), hi)
}

fn checked(y: f64) -> Result<f64, &'static str> {
    if y.is_finite() {
        Ok(y)
    } else if y.is_nan() {
        Err("result is not a number")
    } else {
        Err("result is too large")
    }
}
