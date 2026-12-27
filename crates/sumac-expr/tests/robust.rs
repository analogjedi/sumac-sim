/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What a program returns at the points where the textbook function gives up,
//! and on randomly made expressions.

use sumac_expr::{BinOp, Expr, Func, Program};

type E = Expr<usize>;

fn eval1(f: impl Fn(E) -> E, x: f64) -> (f64, f64) {
    let p = Program::new(f(Expr::Var(0)), 1);
    let mut d = [f64::NAN];
    (p.eval(&[x], &mut d), d[0])
}
fn func(f: Func) -> impl Fn(E) -> E {
    move |x| Expr::Call(f, vec![x])
}

#[test]
fn outside_the_domain_the_nearest_point_counts() {
    let smallest = f64::MIN_POSITIVE;
    assert_eq!(eval1(func(Func::Sqrt), -4.0), (0.0, 0.0));
    assert_eq!(eval1(func(Func::Ln), -4.0), (smallest.ln(), 0.0));
    assert_eq!(eval1(func(Func::Ln), 0.0), (smallest.ln(), 1e12));
    assert_eq!(eval1(func(Func::Asin), 3.0), (std::f64::consts::FRAC_PI_2, 0.0));
    assert_eq!(eval1(func(Func::Acos), 3.0), (0.0, 0.0));
    assert_eq!(eval1(func(Func::Acosh), -3.0), (0.0, 0.0));
    let (y, d) = eval1(func(Func::Atanh), 1.0);
    assert!(y > 18.0 && y.is_finite() && d == 0.0);
}

#[test]
fn infinite_slopes_are_taken_a_little_inside() {
    let near = |x: f64, y: f64| (x / y - 1.0).abs() < 1e-9;
    assert!(near(eval1(func(Func::Sqrt), 0.0).1, 5e5));
    assert!(near(eval1(func(Func::Asin), 1.0).1, 1.0 / 2e-12f64.sqrt()));
    assert!(near(eval1(func(Func::Acos), -1.0).1, -1.0 / 2e-12f64.sqrt()));
    assert!(near(eval1(func(Func::Acosh), 1.0).1, 1.0 / 2e-12f64.sqrt()));
    let root = eval1(|x| Expr::bin(BinOp::Pow, x, Expr::Num(0.5)), 0.0);
    assert!(root.0 == 0.0 && near(root.1, 5e5));
    let inverse = eval1(|x| Expr::bin(BinOp::Div, Expr::Num(3.0), x), 0.0);
    assert!(near(inverse.0, 3e12) && near(inverse.1, -3e24));
}

#[test]
fn corners_give_the_mean_of_both_slopes() {
    let zero = || Expr::Num(0.0);
    assert_eq!(eval1(func(Func::Abs), 0.0), (0.0, 0.0));
    assert_eq!(eval1(func(Func::Ramp), 0.0), (0.0, 0.5));
    assert_eq!(eval1(|x| Expr::Call(Func::Max, vec![x, zero()]), 0.0), (0.0, 0.5));
    assert_eq!(eval1(|x| Expr::Call(Func::Min, vec![zero(), x]), 0.0), (0.0, 0.5));
    let table = |x| Expr::Table(Box::new(x), vec![(0.0, 1.0), (1.0, 3.0), (2.0, 9.0)]);
    assert_eq!(eval1(table, -5.0), (1.0, 0.0));
    assert_eq!(eval1(table, 0.0), (1.0, 1.0));
    assert_eq!(eval1(table, 0.25), (1.5, 2.0));
    assert_eq!(eval1(table, 1.0), (3.0, 4.0));
    assert_eq!(eval1(table, 2.0), (9.0, 3.0));
    assert_eq!(eval1(table, 7.0), (9.0, 0.0));
    let step = |x| Expr::Table(Box::new(x), vec![(0.0, 1.0), (1.0, 1.0), (1.0, 5.0), (2.0, 5.0)]);
    assert_eq!((eval1(step, 0.99).0, eval1(step, 1.0).0), (1.0, 5.0));
}

#[test]
fn exponentials_continue_as_straight_lines() {
    let edge = 99.0 * std::f64::consts::LN_10;
    let (y0, d0) = eval1(func(Func::Exp), edge);
    let (y1, d1) = eval1(func(Func::Exp), edge + 100.0);
    assert!((y0 / 1e99 - 1.0).abs() < 1e-12 && (d0 / 1e99 - 1.0).abs() < 1e-12);
    assert!((y1 / 1.01e101 - 1.0).abs() < 1e-12 && d1 == 1e99);
    assert!((eval1(func(Func::Sinh), -edge - 1.0).0 / -1e99 - 1.0).abs() < 1e-12);
    assert!((eval1(func(Func::Cosh), -edge - 1.0).1 / -0.5e99 - 1.0).abs() < 1e-12);
}

#[test]
fn an_untaken_branch_leaves_no_trace() {
    // The branch for x <= 0 would have an infinite slope at 0.
    let e = |x: E| {
        Expr::If(
            Box::new(Expr::bin(BinOp::Gt, x.clone(), Expr::Num(0.0))),
            Box::new(Expr::bin(BinOp::Div, Expr::Num(1.0), x.clone())),
            Box::new(Expr::bin(BinOp::Mul, Expr::Num(7.0), x)),
        )
    };
    assert_eq!(eval1(e, 0.0), (0.0, 7.0));
    assert_eq!(eval1(e, 2.0), (0.5, -0.25));
}

#[test]
fn a_failure_elsewhere_is_not_hidden() {
    for f in ONE_ARGUMENT {
        let p = Program::new(Expr::Call(f, vec![Expr::Var(0)]), 1);
        assert!(p.value(&[f64::NAN]).is_nan(), "{f:?}");
    }
    for f in [Func::Min, Func::Max, Func::Atan2, Func::Pwr, Func::Pwrs] {
        let p = Program::new(Expr::Call(f, vec![Expr::Var(0), Expr::Var(1)]), 2);
        assert!(p.value(&[f64::NAN, 1.5]).is_nan(), "{f:?}");
        assert!(p.value(&[1.5, f64::NAN]).is_nan(), "{f:?}");
    }
    for op in [BinOp::Add, BinOp::Sub, BinOp::Mul, BinOp::Div, BinOp::Rem, BinOp::Pow] {
        let p = Program::new(Expr::bin(op, Expr::Var(0), Expr::Var(1)), 2);
        assert!(p.value(&[f64::NAN, 1.5]).is_nan() && p.value(&[1.5, f64::NAN]).is_nan(), "{op:?}");
    }
    // For IEEE 754 these powers are 1.
    let [x, y] = [0, 1].map(Expr::Var);
    let call = |f| Expr::Call(f, vec![x.clone(), y.clone()]);
    for e in [call(Func::Pwr), call(Func::Pwrs), Expr::bin(BinOp::Pow, x.clone(), y.clone())] {
        let p = Program::new(e.clone(), 2);
        assert!(p.value(&[f64::NAN, 0.0]).is_nan() && p.value(&[1.0, f64::NAN]).is_nan(), "{e:?}");
    }
}

#[test]
fn repeated_subexpressions_are_computed_once() {
    // sqrt(a*b) + 1/sqrt(b*a) + sqrt(a*b)^2
    let (a, b) = (|| Expr::Var(0), || Expr::Var(1));
    let root = |x, y| Expr::Call(Func::Sqrt, vec![Expr::bin(BinOp::Mul, x, y)]);
    let e = Expr::bin(
        BinOp::Add,
        Expr::bin(BinOp::Add, root(a(), b()), Expr::bin(BinOp::Div, Expr::Num(1.0), root(b(), a()))),
        Expr::bin(BinOp::Pow, root(a(), b()), Expr::Num(2.0)),
    );
    let p = Program::new(e, 2);
    // product, root, division, sum, square, sum
    assert_eq!(p.len(), 6);
    let mut d = [0.0; 2];
    assert_eq!(p.eval(&[2.0, 8.0], &mut d), 4.0 + 0.25 + 16.0);
    // d/ds (s + 1/s + s^2) = 1 - 1/16 + 8 with s = 4, times ds/da = 1 and ds/db = 1/4
    assert_eq!(d, [8.9375, 8.9375 / 4.0]);
}

#[test]
fn constants_are_folded_and_inputs_pass_through() {
    let constant = Expr::bin(BinOp::Mul, Expr::Num(3.0), Expr::Call(Func::Sqrt, vec![Expr::Num(16.0)]));
    let p = Program::new(constant, 2);
    let mut d = [1.0; 2];
    assert!(p.is_empty());
    assert_eq!((p.eval(&[5.0, 6.0], &mut d), d), (12.0, [0.0, 0.0]));
    let p = Program::new(Expr::Var(1), 2);
    assert_eq!((p.eval(&[5.0, 6.0], &mut d), d), (6.0, [0.0, 1.0]));
}

#[test]
#[should_panic(expected = "input 3")]
fn an_input_out_of_range_is_refused() {
    Program::new(Expr::Var(3), 3);
}

#[test]
fn parameters_are_checked_strictly() {
    for (f, x) in [
        (Func::Sqrt, -1.0),
        (Func::Ln, 0.0),
        (Func::Log10, -1.0),
        (Func::Asin, 1.1),
        (Func::Acosh, 0.9),
        (Func::Atanh, 1.0),
        (Func::Exp, 800.0),
    ] {
        assert!(f.exact(&[x]).is_err(), "{f:?}({x})");
    }
    assert_eq!(Func::Exp.exact(&[300.0]), Ok(sumac_num::math::exp(300.0)));
    assert_eq!(BinOp::Div.exact(1.0, 0.0), Err("division by zero"));
    assert!(BinOp::Pow.exact(-8.0, 1.0 / 3.0).is_err());
    assert_eq!(BinOp::Pow.exact(-2.0, 3.0), Ok(-8.0));
    assert!(BinOp::Pow.exact(0.0, -1.0).is_err());
    assert!(BinOp::Mul.exact(1e300, 1e300).is_err());
    assert_eq!(Func::Limit.exact(&[7.0, 0.0, 5.0]), Ok(5.0));
}

#[test]
fn a_solution_outside_the_domain_is_reported() {
    let (x, num) = (|| Expr::Var(0), Expr::Num);
    let ln = |e| Expr::call1(Func::Ln, e);
    let positive = || Expr::bin(BinOp::Gt, x(), num(0.0));
    let choice = |a, b| Expr::If(Box::new(positive()), Box::new(a), Box::new(b));
    let exact = |e: E, at: f64| Program::new(e, 1).exact(&[at]);

    const LOGARITHM: Result<f64, &str> = Err("logarithm of a number that is not positive");
    assert_eq!(exact(ln(x()), 1.0), Ok(0.0));
    assert_eq!(exact(ln(x()), -1.0), LOGARITHM);
    assert_eq!(exact(Expr::bin(BinOp::Div, num(1.0), x()), 0.0), Err("division by zero"));
    assert_eq!(exact(Expr::bin(BinOp::Pow, x(), num(0.5)), -4.0), Err("negative number to a fractional power"));
    assert_eq!(exact(Expr::call1(Func::Exp, x()), 200.0), Ok(sumac_num::math::exp(200.0)));
    assert_eq!(exact(Expr::call1(Func::Exp, x()), 230.0), Err("exponential above 1e99"));
    assert_eq!(exact(Expr::bin(BinOp::Mul, x(), x()), 1e200), Err("result is too large"));
    // The first mistake is the cause of those that follow.
    assert_eq!(exact(Expr::bin(BinOp::Div, num(1.0), Expr::call1(Func::Step, ln(x()))), -1.0), LOGARITHM);
    // A constant can be wrong as well.
    assert_eq!(exact(Expr::bin(BinOp::Add, x(), ln(num(0.0))), 5.0), LOGARITHM);

    // What does not count may be wrong.
    assert_eq!(exact(choice(ln(x()), num(7.0)), -1.0), Ok(7.0));
    assert_eq!(exact(choice(num(7.0), ln(x())), -1.0), LOGARITHM);
    let above = |e| Expr::bin(BinOp::Gt, e, num(-900.0));
    assert_eq!(exact(Expr::bin(BinOp::And, positive(), above(ln(x()))), -1.0), Ok(0.0));
    assert_eq!(exact(Expr::bin(BinOp::And, above(ln(x())), positive()), -1.0), LOGARITHM);
    assert_eq!(exact(Expr::bin(BinOp::Or, Expr::Not(Box::new(positive())), above(ln(x()))), -1.0), Ok(1.0));
}

#[test]
fn a_division_by_zero_is_found_behind_other_mistakes() {
    let (x, num) = (|| Expr::Var(0), Expr::Num);
    let over = |a, b| Expr::bin(BinOp::Div, a, b);
    let root = || Expr::call1(Func::Sqrt, Expr::bin(BinOp::Sub, x(), num(1.0)));
    let asked = |e: E, at: f64| {
        let p = Program::new(e, 1);
        assert!(p.can_divide_by_zero());
        p.divides_by_zero(&[at])
    };
    assert!(asked(over(num(1.0), x()), 0.0) && !asked(over(num(1.0), x()), 1e-300));
    assert!(asked(over(num(1.0), x()), -0.0));
    assert!(asked(Expr::bin(BinOp::Rem, num(3.0), x()), 0.0));
    assert!(asked(Expr::bin(BinOp::Rem, x(), num(0.0)), 2.0), "a number can be wrong as well");
    assert!(asked(over(root(), x()), 0.0) && asked(Expr::call1(Func::Ln, over(num(-1.0), x())), 0.0));
    // The branch that is not taken, and the root alone.
    let choice = Expr::If(Box::new(Expr::bin(BinOp::Gt, x(), num(0.0))), Box::new(over(num(1.0), x())), Box::new(root()));
    assert!(!asked(choice, 0.0));
    for e in [over(x(), num(2.0)), Expr::bin(BinOp::Pow, x(), num(-2.0)), root(), Expr::bin(BinOp::Rem, x(), num(2.0))] {
        let p = Program::new(e, 1);
        assert!(!p.can_divide_by_zero() && !p.divides_by_zero(&[0.0]));
    }
}

const ONE_ARGUMENT: [Func; 24] = [
    Func::Sqrt,
    Func::Exp,
    Func::Ln,
    Func::Log10,
    Func::Abs,
    Func::Sgn,
    Func::Sin,
    Func::Cos,
    Func::Tan,
    Func::Asin,
    Func::Acos,
    Func::Atan,
    Func::Sinh,
    Func::Cosh,
    Func::Tanh,
    Func::Asinh,
    Func::Acosh,
    Func::Atanh,
    Func::Floor,
    Func::Ceil,
    Func::Nint,
    Func::Int,
    Func::Step,
    Func::Ramp,
];
const TWO_ARGUMENTS: [Func; 5] = [Func::Atan2, Func::Min, Func::Max, Func::Pwr, Func::Pwrs];
const OPERATORS: [BinOp; 14] = [
    BinOp::Add,
    BinOp::Sub,
    BinOp::Mul,
    BinOp::Div,
    BinOp::Rem,
    BinOp::Pow,
    BinOp::Lt,
    BinOp::Le,
    BinOp::Gt,
    BinOp::Ge,
    BinOp::Eq,
    BinOp::Ne,
    BinOp::And,
    BinOp::Or,
];

/// A small generator with a fixed sequence, so that a failure can be repeated.
struct Random(u64);
impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn unit(&mut self) -> f64 {
        self.next() as f64 / u64::MAX as f64
    }
}

fn random_expr(r: &mut Random, depth: usize) -> E {
    if depth == 0 || r.below(8) == 0 {
        return match r.below(5) {
            0 => Expr::Num([0.0, 1.0, -1.0, 2.0, 0.5, 1e-15, 1e18][r.below(7)]),
            n => Expr::Var(n % 3),
        };
    }
    let sub = |r: &mut Random| random_expr(r, depth - 1);
    match r.below(12) {
        0..=5 => Expr::bin(OPERATORS[r.below(14)], sub(r), sub(r)),
        6 | 7 => Expr::Call(ONE_ARGUMENT[r.below(24)], vec![sub(r)]),
        8 => Expr::Call(TWO_ARGUMENTS[r.below(5)], vec![sub(r), sub(r)]),
        9 => Expr::If(Box::new(sub(r)), Box::new(sub(r)), Box::new(sub(r))),
        10 => Expr::Table(Box::new(sub(r)), vec![(-1.0, 3.0), (0.0, -2.0), (4.0, 1e6)]),
        _ => match r.below(3) {
            0 => Expr::Neg(Box::new(sub(r))),
            1 => Expr::Not(Box::new(sub(r))),
            _ => Expr::Call(Func::Limit, vec![sub(r), Expr::Num(-3.0), sub(r)]),
        },
    }
}

/// The same expression evaluated piece by piece through one-operation programs,
/// with derivatives carried forward: nothing here is shared, folded or reversed.
fn slowly(e: &E, x: &[f64; 3]) -> (f64, [f64; 3]) {
    let combine = |shape: &dyn Fn(Vec<E>) -> E, args: &[(f64, [f64; 3])]| {
        let vars = (0..args.len()).map(Expr::Var).collect();
        let p = Program::new(shape(vars), args.len());
        let at: Vec<f64> = args.iter().map(|a| a.0).collect();
        let mut d = vec![0.0; args.len()];
        let y = p.eval(&at, &mut d);
        let mut dy = [0.0; 3];
        for (a, d) in args.iter().zip(&d) {
            for (dy, da) in dy.iter_mut().zip(a.1) {
                *dy += d * da;
            }
        }
        (y, dy)
    };
    match e {
        Expr::Num(n) => (*n, [0.0; 3]),
        Expr::Var(i) => {
            let mut d = [0.0; 3];
            d[*i] = 1.0;
            (x[*i], d)
        }
        Expr::Neg(a) => combine(&|v| Expr::Neg(Box::new(v[0].clone())), &[slowly(a, x)]),
        Expr::Not(a) => combine(&|v| Expr::Not(Box::new(v[0].clone())), &[slowly(a, x)]),
        Expr::Bin(op, a, b) => {
            combine(&|v| Expr::bin(*op, v[0].clone(), v[1].clone()), &[slowly(a, x), slowly(b, x)])
        }
        Expr::If(c, a, b) => {
            if slowly(c, x).0 != 0.0 {
                slowly(a, x)
            } else {
                slowly(b, x)
            }
        }
        Expr::Call(f, args) => {
            let args: Vec<_> = args.iter().map(|a| slowly(a, x)).collect();
            combine(&|v| Expr::Call(*f, v), &args)
        }
        Expr::Table(a, points) => {
            combine(&|v| Expr::Table(Box::new(v[0].clone()), points.clone()), &[slowly(a, x)])
        }
    }
}

/// Whether the value of `e` can be trusted, found by looking at every part that
/// counts.
fn is_right(e: &E, x: &[f64; 3]) -> bool {
    let at = |e: &E| slowly(e, x).0;
    let right = |e: &E| is_right(e, x);
    match e {
        Expr::Num(_) | Expr::Var(_) => true,
        Expr::Neg(a) | Expr::Not(a) | Expr::Table(a, _) => right(a),
        Expr::Bin(BinOp::And, a, _) if at(a) == 0.0 => right(a),
        Expr::Bin(BinOp::Or, a, _) if at(a) != 0.0 => right(a),
        Expr::Bin(op, a, b) => right(a) && right(b) && op.exact(at(a), at(b)).is_ok(),
        Expr::If(c, a, b) => right(c) && right(if at(c) != 0.0 { a } else { b }),
        Expr::Call(f, args) => {
            let values: Vec<f64> = args.iter().map(at).collect();
            let grows = match f {
                Func::Exp => values[0],
                Func::Sinh | Func::Cosh => values[0].abs(),
                _ => 0.0,
            };
            args.iter().all(right) && f.exact(&values).is_ok() && grows < 99.0 * std::f64::consts::LN_10
        }
    }
}

#[test]
fn random_expressions_agree_with_a_plain_evaluation() {
    let mut r = Random(1);
    let mut compared = 0;
    // Mistakes in parts that cannot matter, as the condition in `c ? x : x`.
    let mut left_out = 0;
    let mut reported = 0;
    for _ in 0..20_000 {
        let e = random_expr(&mut r, 4);
        let p = Program::new(e.clone(), 3);
        let x = [4.0 * r.unit() - 2.0, 4.0 * r.unit() - 2.0, 4.0 * r.unit() - 2.0];
        let (y, d) = slowly(&e, &x);
        let mut q = [0.0; 3];
        let v = p.eval(&x, &mut q);
        // Exchanging the operands of max(a, b) may swap 0 and -0.
        assert!(v == y, "{e:?} at {x:?}: {v} instead of {y}");
        match (p.exact(&x), is_right(&e, &x)) {
            (Ok(exact), true) => assert_eq!(exact, v, "{e:?} at {x:?}"),
            (Ok(_), false) => left_out += 1,
            (Err(_), false) => reported += 1,
            (Err(message), true) => panic!("{e:?} at {x:?}: {message}"),
        }
        for i in 0..3 {
            // Beyond this the plain evaluation overflows on its way.
            if d[i].is_finite() && d[i].abs() < 1e100 {
                let scale = d[i].abs().max(1e-9 * d.iter().fold(0.0, |m: f64, d| m.max(d.abs())));
                let close = (q[i] - d[i]).abs() <= 1e-9 * scale;
                // Large terms that cancel leave only rounding errors to compare.
                if !close {
                    assert!(cancels(&e), "{e:?} at {x:?}: slope {i} is {}, not {}", q[i], d[i]);
                    continue;
                }
                compared += 1;
            }
        }
    }
    assert!(compared > 50_000, "only {compared} slopes compared");
    println!("{reported} mistakes reported, {left_out} left out");
    assert!(reported > 1000 && left_out < reported / 20, "{reported} mistakes reported, {left_out} left out");
}

/// Whether an expression contains the 1e18 that makes terms cancel.
fn cancels(e: &E) -> bool {
    match e {
        Expr::Num(n) => n.abs() > 1e3,
        Expr::Var(_) => false,
        Expr::Neg(a) | Expr::Not(a) => cancels(a),
        Expr::Bin(op, a, b) => matches!(op, BinOp::Pow | BinOp::Div) || cancels(a) || cancels(b),
        Expr::If(a, b, c) => cancels(a) || cancels(b) || cancels(c),
        Expr::Call(f, args) => matches!(f, Func::Exp | Func::Sinh | Func::Cosh | Func::Tan) || args.iter().any(cancels),
        Expr::Table(..) => true,
    }
}

#[test]
fn everything_is_finite_at_wild_points() {
    let wild = [0.0, -0.0, 1.0, -1.0, 1e-320, -1e-320, 1e-12, 1e12, 700.0, -700.0, 1e200, -1e200, f64::MAX, -f64::MAX];
    let mut r = Random(2);
    for _ in 0..40_000 {
        let e = random_expr(&mut r, 5);
        let p = Program::new(e.clone(), 3);
        let x = [wild[r.below(14)], wild[r.below(14)], wild[r.below(14)]];
        let mut d = [0.0; 3];
        let v = p.eval(&x, &mut d);
        assert!(v.is_finite() && d.iter().all(|d| d.is_finite()), "{e:?} at {x:?}: {v}, slopes {d:?}");
    }
}

#[test]
fn threads_share_a_program_and_agree() {
    let mut r = Random(3);
    let programs: Vec<Program> = (0..200).map(|_| Program::new(random_expr(&mut r, 6), 3)).collect();
    let run = || -> Vec<[u64; 4]> {
        programs
            .iter()
            .map(|p| {
                let mut d = [0.0; 3];
                let v = p.eval(&[0.3, -1.7, 2.9], &mut d);
                [v.to_bits(), d[0].to_bits(), d[1].to_bits(), d[2].to_bits()]
            })
            .collect()
    };
    let here = run();
    std::thread::scope(|s| {
        for t in (0..4).map(|_| s.spawn(run)).collect::<Vec<_>>() {
            assert_eq!(t.join().unwrap(), here);
        }
    });
}
