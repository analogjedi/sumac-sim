/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Values and partial derivatives of every operator and function, checked
//! against numerical differentiation of the value itself.

use sumac_expr::{BinOp, Expr, Func, Program};

type E = Expr<usize>;

fn x() -> E {
    Expr::Var(0)
}
fn y() -> E {
    Expr::Var(1)
}
fn call(f: Func, args: &[E]) -> E {
    Expr::Call(f, args.to_vec())
}

/// Derivative of `f` at `x` by Ridders' method: central differences with
/// shrinking steps, extrapolated to a step of zero.
fn slope(f: impl Fn(f64) -> f64, x: f64, step: f64) -> f64 {
    const N: usize = 12;
    const SHRINK: f64 = 1.6;
    let mut table = [[0.0; N]; N];
    let mut h = step;
    let central = |h: f64| (f(x + h) - f(x - h)) / (2.0 * h);
    table[0][0] = central(h);
    let (mut best, mut error) = (table[0][0], f64::MAX);
    for i in 1..N {
        h /= SHRINK;
        table[0][i] = central(h);
        let mut factor = SHRINK * SHRINK;
        for j in 1..=i {
            table[j][i] = (table[j - 1][i] * factor - table[j - 1][i - 1]) / (factor - 1.0);
            factor *= SHRINK * SHRINK;
            let e = (table[j][i] - table[j - 1][i]).abs().max((table[j][i] - table[j - 1][i - 1]).abs());
            if e <= error {
                error = e;
                best = table[j][i];
            }
        }
        if (table[i][i] - table[i - 1][i - 1]).abs() > 2.0 * error {
            break;
        }
    }
    best
}

/// Compares both partial derivatives at `(a, b)`, and returns the larger error
/// relative to the size of the slope.
fn error_at(p: &Program, a: f64, b: f64) -> f64 {
    let mut d = [f64::NAN; 2];
    let v = p.eval(&[a, b], &mut d);
    assert_eq!(v, p.value(&[a, b]));
    let da = slope(|t| p.value(&[t, b]), a, 1e-2 * a.abs().max(0.1));
    let db = slope(|t| p.value(&[a, t]), b, 1e-2 * b.abs().max(0.1));
    let scale = |n: f64| n.abs().max(1e-3 * v.abs()).max(1e-6);
    ((d[0] - da).abs() / scale(da)).max((d[1] - db).abs() / scale(db))
}

fn check(name: &str, e: E, points: &[(f64, f64)]) {
    let p = Program::new(e, 2);
    for &(a, b) in points {
        let err = error_at(&p, a, b);
        assert!(err < 1e-8, "{name} at ({a}, {b}): relative error of slope {err:e}");
    }
}

/// Points with |x| in the given range, both signs if `signed`.
fn spread(lo: f64, hi: f64, signed: bool) -> Vec<(f64, f64)> {
    let mut v = Vec::new();
    for i in 0..=20 {
        let a = lo + (hi - lo) * i as f64 / 20.0;
        for b in [-2.3, -0.7, 0.4, 1.9] {
            v.push((a, b));
            if signed {
                v.push((-a, b));
            }
        }
    }
    v
}

#[test]
fn slopes_of_functions_of_one_argument() {
    let everywhere = spread(0.05, 6.0, true);
    for f in [
        Func::Exp,
        Func::Abs,
        Func::Sgn,
        Func::Sin,
        Func::Cos,
        Func::Atan,
        Func::Sinh,
        Func::Cosh,
        Func::Tanh,
        Func::Asinh,
        Func::Step,
        Func::Ramp,
    ] {
        check(&format!("{f:?}"), call(f, &[x()]), &everywhere);
    }
    let positive = spread(0.05, 30.0, false);
    for f in [Func::Sqrt, Func::Ln, Func::Log10] {
        check(&format!("{f:?}"), call(f, &[x()]), &positive);
    }
    check("tan", call(Func::Tan, &[x()]), &spread(0.0, 1.4, true));
    let inside = spread(0.0, 0.95, true);
    for f in [Func::Asin, Func::Acos, Func::Atanh] {
        check(&format!("{f:?}"), call(f, &[x()]), &inside);
    }
    check("acosh", call(Func::Acosh, &[x()]), &spread(1.05, 50.0, false));
    // Between the jumps.
    let between: Vec<_> = (-5..5).map(|n| (n as f64 + 0.3, 1.0)).collect();
    for f in [Func::Floor, Func::Ceil, Func::Nint, Func::Int] {
        check(&format!("{f:?}"), call(f, &[x()]), &between);
    }
}

#[test]
fn slopes_of_functions_of_several_arguments() {
    let both = spread(0.05, 6.0, true);
    for f in [Func::Atan2, Func::Min, Func::Max, Func::Pwr, Func::Pwrs] {
        check(&format!("{f:?}"), call(f, &[x(), y()]), &both);
        check(&format!("{f:?} exchanged"), call(f, &[y(), x()]), &both);
    }
    let limited = |a, b, c| call(Func::Limit, &[a, b, c]);
    check("limit x", limited(x(), Expr::Num(-1.03), Expr::Num(2.04)), &both);
    check("limit lo", limited(Expr::Num(0.31), x(), y()), &both);
    let table = Expr::Table(Box::new(x()), vec![(-1.03, 2.0), (0.52, -1.0), (0.77, 5.0), (3.06, 5.5)]);
    check("table", table, &both);
}

#[test]
fn slopes_of_operators() {
    let both = spread(0.05, 6.0, true);
    for op in [BinOp::Add, BinOp::Sub, BinOp::Mul, BinOp::Div] {
        check(&format!("{op:?}"), Expr::bin(op, x(), y()), &both);
        check(&format!("{op:?} of itself"), Expr::bin(op, x(), x()), &both);
    }
    check("power", Expr::bin(BinOp::Pow, x(), y()), &spread(0.05, 6.0, false));
    // Below zero the exponent is rounded, so it is flat in y.
    check("power of a negative base", Expr::bin(BinOp::Pow, x(), y()), &spread(-6.0, -0.05, false));
    for n in [-2.0f64, -1.0, 0.0, 1.0, 2.0, 3.0, 0.5, 2.5] {
        let points = spread(0.05, 6.0, n.fract() == 0.0);
        check(&format!("power {n}"), Expr::bin(BinOp::Pow, x(), Expr::Num(n)), &points);
    }
    let off_the_jumps = [(5.3, 2.0), (-5.3, 2.0), (5.3, -2.0), (-5.3, -2.0), (0.4, 7.0)];
    check("remainder", Expr::bin(BinOp::Rem, x(), y()), &off_the_jumps);
    check("negation", Expr::Neg(Box::new(x())), &both);
    for op in [BinOp::Lt, BinOp::Le, BinOp::Gt, BinOp::Ge, BinOp::Eq, BinOp::Ne, BinOp::And, BinOp::Or] {
        check(&format!("{op:?}"), Expr::bin(op, x(), y()), &both);
    }
    check("not", Expr::Not(Box::new(x())), &both);
    let choice = Expr::If(
        Box::new(Expr::bin(BinOp::Gt, x(), y())),
        Box::new(Expr::bin(BinOp::Mul, x(), y())),
        Box::new(call(Func::Sin, &[x()])),
    );
    check("choice", choice, &both);
}

#[test]
fn values_of_operators_and_functions() {
    let bin = |op, a, b| Program::new(Expr::bin(op, x(), y()), 2).value(&[a, b]);
    assert_eq!(bin(BinOp::Rem, -7.0, 3.0), -1.0);
    assert_eq!(bin(BinOp::Rem, 7.0, -3.0), 1.0);
    // An exact remainder would be close to 0.1 and to 0.001.
    assert_eq!(bin(BinOp::Rem, 1.5, 0.1), -8.326672684688674e-17);
    assert_eq!(bin(BinOp::Rem, 1.5, 0.001), -3.122502256758253e-17);
    assert_eq!(bin(BinOp::Rem, 1e20, 3.0), 1.0);
    assert_eq!(bin(BinOp::Rem, 1e300, 1e-300), 1e300 % 1e-300);
    assert_eq!(bin(BinOp::Pow, 2.0, 10.0), 1024.0);
    assert_eq!(bin(BinOp::Pow, -2.0, 3.0), -8.0);
    assert_eq!(bin(BinOp::Pow, -2.0, 1.5), 4.0, "exponent rounded, halves away from zero");
    assert_eq!(bin(BinOp::Pow, 0.0, 0.0), 0.0);
    assert_eq!(bin(BinOp::And, 2.0, -1.0), 1.0);
    assert_eq!(bin(BinOp::And, 2.0, 0.0), 0.0);
    assert_eq!(bin(BinOp::Or, 0.0, 0.0), 0.0);
    assert_eq!(bin(BinOp::Or, 0.0, 5.0), 1.0);
    let two = |f, a, b| Program::new(call(f, &[x(), y()]), 2).value(&[a, b]);
    assert_eq!(two(Func::Pwr, -2.0, 3.0), 8.0);
    assert_eq!(two(Func::Pwrs, -2.0, 3.0), -8.0);
    assert_eq!(two(Func::Pwrs, -2.0, 2.0), -4.0);
    // ngspice has C's 0^0 = 1 here, unlike in `0 ^ 0`.
    assert_eq!(two(Func::Pwrs, 0.0, 0.0), 1.0);
    assert_eq!(two(Func::Pwrs, -0.0, 0.0), 1.0);
    assert_eq!(two(Func::Pwrs, 0.0, 2.0), 0.0);
    assert_eq!(two(Func::Atan2, 1.0, -1.0), 0.75 * std::f64::consts::PI);
    let one = |f, a| Program::new(call(f, &[Expr::Var(0)]), 1).value(&[a]);
    assert_eq!(one(Func::Nint, 2.5), 2.0);
    assert_eq!(one(Func::Nint, 3.5), 4.0);
    assert_eq!(one(Func::Int, -2.7), -2.0);
    assert_eq!(one(Func::Floor, -2.7), -3.0);
    assert_eq!(one(Func::Ceil, -2.7), -2.0);
    assert_eq!(one(Func::Step, 0.0), 0.0);
    assert_eq!(one(Func::Log10, 1000.0), 3.0);
    let limited = |a| call(Func::Limit, &[Expr::Num(a), Expr::Num(1.0), Expr::Num(3.0)]);
    assert_eq!([0.0, 2.0, 9.0].map(|a| Program::new(limited(a), 0).value(&[])), [1.0, 2.0, 3.0]);
}

#[test]
fn sums_with_constant_factors_are_linear() {
    let n = E::Num;
    let bin = |op, a, b| E::bin(op, a, b);
    let sum = bin(BinOp::Sub, bin(BinOp::Mul, bin(BinOp::Add, n(1.0), n(2.0)), x()), E::Neg(Box::new(bin(BinOp::Div, y(), n(3.0)))));
    for (e, linear) in [
        (n(2.0), true),
        (sum, true),
        (bin(BinOp::Mul, x(), y()), false),
        (bin(BinOp::Div, n(1.0), x()), false),
        (bin(BinOp::Pow, x(), n(2.0)), false),
        (bin(BinOp::Gt, x(), n(2.0)), false),
        (bin(BinOp::Add, x(), call(Func::Sin, &[y()])), false),
    ] {
        assert_eq!(Program::new(e.clone(), 2).is_linear(), linear, "{e:?}");
    }
}
