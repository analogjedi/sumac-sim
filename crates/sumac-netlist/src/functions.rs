/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The functions an expression may use.

use crate::random::Law;
use sumac_expr::{BinOp, Func};

/// What a function name stands for. Where ngspice gives a function two
/// meanings, one for parameters and one for behavioural sources, both exist here
/// too.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Meaning {
    Plain(Func),
    /// `min` and `max` take any number of arguments.
    Many(Func),
    Square,
    /// `pow(x, y)`: as in C, unlike `^`.
    Pow,
    /// `pwr(x, y)`: `|x|^y`, in behavioural sources with the sign of `x`.
    Pwr,
    /// `if(c, a, b)`
    If,
    /// `limit(nominal, abs)` is random; `limit(x, low, high)` clamps.
    Limit,
    Random(Law),
    /// Unit step, with 1/2 at zero.
    Step,
    /// Ramp from 0 to 1 while the argument does the same.
    Ramp01,
    /// Compares the argument with zero.
    Compare(BinOp),
    /// `pwl(x, x1, y1, ...)`: goes on in a straight line beyond its ends.
    /// `table` stays constant there.
    Table { extend: bool },
    /// Time derivative.
    Ddt,
    /// Integral over time: `idt(x)` or `idt(x, start)`.
    Idt,
    /// The same without a start, as Xyce has it.
    Sdt,
    /// Exists elsewhere, but not here.
    Unsupported,
}

pub(crate) const FUNCTIONS: &[(&str, Meaning)] = {
    use Meaning::*;
    &[
        ("sqrt", Plain(Func::Sqrt)),
        ("exp", Plain(Func::Exp)),
        ("ln", Plain(Func::Ln)),
        ("log", Plain(Func::Ln)),
        ("log10", Plain(Func::Log10)),
        ("abs", Plain(Func::Abs)),
        ("sgn", Plain(Func::Sgn)),
        ("sin", Plain(Func::Sin)),
        ("cos", Plain(Func::Cos)),
        ("tan", Plain(Func::Tan)),
        ("asin", Plain(Func::Asin)),
        ("acos", Plain(Func::Acos)),
        ("atan", Plain(Func::Atan)),
        ("arctan", Plain(Func::Atan)),
        ("atan2", Plain(Func::Atan2)),
        ("sinh", Plain(Func::Sinh)),
        ("cosh", Plain(Func::Cosh)),
        ("tanh", Plain(Func::Tanh)),
        ("asinh", Plain(Func::Asinh)),
        ("acosh", Plain(Func::Acosh)),
        ("atanh", Plain(Func::Atanh)),
        ("floor", Plain(Func::Floor)),
        ("ceil", Plain(Func::Ceil)),
        ("nint", Plain(Func::Nint)),
        ("int", Plain(Func::Int)),
        ("pwrs", Plain(Func::Pwrs)),
        ("uramp", Plain(Func::Ramp)),
        ("min", Many(Func::Min)),
        ("max", Many(Func::Max)),
        ("sqr", Square),
        ("pow", Pow),
        ("pwr", Pwr),
        ("ternary_fcn", If),
        ("if", If),
        ("limit", Limit),
        ("agauss", Random(Law::Agauss)),
        ("gauss", Random(Law::Gauss)),
        ("aunif", Random(Law::Aunif)),
        ("unif", Random(Law::Unif)),
        ("u", Step),
        ("u2", Ramp01),
        ("eq0", Compare(BinOp::Eq)),
        ("ne0", Compare(BinOp::Ne)),
        ("gt0", Compare(BinOp::Gt)),
        ("lt0", Compare(BinOp::Lt)),
        ("ge0", Compare(BinOp::Ge)),
        ("le0", Compare(BinOp::Le)),
        ("pwl", Table { extend: true }),
        ("table", Table { extend: false }),
        ("ddt", Ddt),
        ("vec", Unsupported),
        ("var", Unsupported),
        ("idt", Idt),
        ("sdt", Sdt),
        ("idtmod", Unsupported),
        ("laplace", Unsupported),
        ("delay", Unsupported),
    ]
};

pub(crate) fn built_in(name: &str) -> Option<Meaning> {
    FUNCTIONS.iter().find(|f| f.0 == name).map(|f| f.1)
}
