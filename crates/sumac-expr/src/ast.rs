/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

/// Binary operators. Comparisons and logic give 1.0 or 0.0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    /// Integer-style remainder, sign of the left operand.
    Rem,
    /// The `^` of HSPICE: a negative base takes the power rounded to a whole
    /// number, and zero to any power is zero.
    Pow,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    And,
    Or,
}

/// Built-in functions of real arguments. Functions with a random or a
/// file-based meaning are resolved by the netlist front end, not here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Func {
    Sqrt,
    Exp,
    Ln,
    Log10,
    Abs,
    /// -1, 0 or 1.
    Sgn,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    /// `atan2(y, x)`
    Atan2,
    Sinh,
    Cosh,
    Tanh,
    Asinh,
    Acosh,
    Atanh,
    Min,
    Max,
    Floor,
    Ceil,
    /// Round to nearest; a half goes to the even neighbour.
    Nint,
    /// Truncate towards zero.
    Int,
    /// `|x|^y`
    Pwr,
    /// `sgn(x) |x|^y`
    Pwrs,
    /// Unit step: 1 for positive x, else 0.
    Step,
    /// Ramp: x for positive x, else 0.
    Ramp,
    /// `limit(x, lo, hi)`. If `lo` exceeds `hi`, the result is `hi`.
    Limit,
}

impl Func {
    /// Number of arguments.
    pub fn arity(self) -> usize {
        match self {
            Func::Atan2 | Func::Min | Func::Max | Func::Pwr | Func::Pwrs => 2,
            Func::Limit => 3,
            _ => 1,
        }
    }
}

/// An expression whose variables are of type `V`: names after parsing, input
/// numbers once compiled.
///
/// Everything that walks an expression, dropping it included, uses stack space
/// in proportion to how deeply it is nested. Whoever builds one from text has
/// to limit the depth; the netlist parser does.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr<V> {
    Num(f64),
    Var(V),
    Neg(Box<Expr<V>>),
    Not(Box<Expr<V>>),
    Bin(BinOp, Box<Expr<V>>, Box<Expr<V>>),
    /// `condition ? a : b`; any nonzero condition is true.
    If(Box<Expr<V>>, Box<Expr<V>>, Box<Expr<V>>),
    Call(Func, Vec<Expr<V>>),
    /// Straight-line interpolation through `points` (increasing in x), held
    /// constant beyond both ends.
    Table(Box<Expr<V>>, Vec<(f64, f64)>),
}

impl<V> Expr<V> {
    pub fn bin(op: BinOp, a: Expr<V>, b: Expr<V>) -> Self {
        Expr::Bin(op, Box::new(a), Box::new(b))
    }
    pub fn call1(f: Func, a: Expr<V>) -> Self {
        Expr::Call(f, vec![a])
    }
}
