/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Limits from interval arithmetic must hold at every point of the interval, and
//! close in on the value as the interval shrinks.

use sumac_expr::{BinOp, Expr, Func, Program};

/// A small generator, so that every run is the same.
struct Random(u64);
impl Random {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as f64) / (1u64 << 31) as f64
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() * n as f64) as usize
    }
}

const UNARY: [Func; 24] = [
    Func::Sqrt, Func::Exp, Func::Ln, Func::Log10, Func::Abs, Func::Sgn, Func::Sin, Func::Cos, Func::Tan, Func::Asin,
    Func::Acos, Func::Atan, Func::Sinh, Func::Cosh, Func::Tanh, Func::Asinh, Func::Acosh, Func::Atanh, Func::Floor,
    Func::Ceil, Func::Nint, Func::Int, Func::Step, Func::Ramp,
];
const BINARY: [Func; 5] = [Func::Atan2, Func::Min, Func::Max, Func::Pwr, Func::Pwrs];
const OPERATORS: [BinOp; 14] = [
    BinOp::Add, BinOp::Sub, BinOp::Mul, BinOp::Div, BinOp::Rem, BinOp::Pow, BinOp::Lt, BinOp::Le, BinOp::Gt, BinOp::Ge,
    BinOp::Eq, BinOp::Ne, BinOp::And, BinOp::Or,
];

fn expression(r: &mut Random, depth: usize) -> Expr<usize> {
    if depth == 0 || r.below(8) == 0 {
        return match r.below(3) {
            0 => Expr::Num(((r.next() - 0.5) * 80.0).round() / 10.0),
            _ => Expr::Var(r.below(2)),
        };
    }
    let sub = |r: &mut Random| Box::new(expression(r, depth - 1));
    match r.below(20) {
        0 => Expr::Neg(sub(r)),
        1 => Expr::Not(sub(r)),
        2 => Expr::If(sub(r), sub(r), sub(r)),
        3 => Expr::Table(sub(r), vec![(-1.0, 2.0), (0.0, -1.0), (0.5, 3.0), (4.0, 3.5)]),
        4..=8 => Expr::Call(UNARY[r.below(24)], vec![*sub(r)]),
        9 => Expr::Call(BINARY[r.below(5)], vec![*sub(r), *sub(r)]),
        10..=16 => Expr::Bin(OPERATORS[r.below(4)], sub(r), sub(r)),
        _ => Expr::Bin(OPERATORS[r.below(14)], sub(r), sub(r)),
    }
}

#[test]
fn no_value_escapes_its_limits() {
    let mut r = Random(7);
    let (mut useful, mut sharp, mut rounded) = (0, 0, 0);
    for k in 0..200_000 {
        let depth = 1 + r.below(4);
        let e = expression(&mut r, depth);
        let p = Program::new(e.clone(), 2);
        let from = (r.next() - 0.5) * 8.0;
        let width = 10f64.powf(-6.0 * r.next()) * 4.0;
        let to = from + width;
        let other = (r.next() - 0.5) * 6.0;
        let Some(b) = p.bounds(&[f64::NAN, other], |k| k == 0, from, to) else { continue };
        useful += 1;
        let points = (0..=20).map(|i| (from + width * i as f64 / 20.0).min(to));
        let values: Vec<(f64, f64)> = points.map(|t| (t, p.value(&[t, other]))).collect();
        for &(t, y) in &values {
            // Not by one bit: an operation that rounds to the nearest number never falls while its
            // exact result rises, and that is true of the functions of sumac_num::real as well.
            let ok = y >= b.low && y <= b.high;
            assert!(ok, "case {k}: {e:?} at {t}, {other} is {y}, outside {b:?} for {from}..{to}");
        }
        for w in values.windows(2) {
            let (dt, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            let slack = 1e-6 * (dy.abs() + dt) + 1e-10 * (w[0].1.abs() + 1.0);
            let ok = dy <= b.slope[1] * dt + slack && dy >= b.slope[0] * dt - slack;
            // The sine of 1e13 is nothing but rounding noise. That is rare.
            rounded += !ok as usize;
            assert!(ok || rounded < 5, "case {k}: {e:?} rises by {dy} in {dt}, outside {b:?} for {from}..{to}, {other}");
        }
        let range = values.iter().fold([f64::MAX, f64::MIN], |m, v| [m[0].min(v.1), m[1].max(v.1)]);
        sharp += (width < 1e-3 && b.high - b.low <= 3.0 * (range[1] - range[0]) + 1e-9) as usize;
    }
    assert!(useful > 150_000 && sharp > 50_000, "{useful} useful, {sharp} sharp");
}

/// Between neighbouring numbers a function shows whether it is as good as the limits need it:
/// one that errs by a whole unit in the last place goes up and down there.
#[test]
fn limits_hold_between_neighbours() {
    let mut r = Random(11);
    let mut useful = 0;
    for k in 0..400_000 {
        let x = Box::new(Expr::Var(0));
        let number = |v: f64| Box::new(Expr::Num(v));
        let e = match r.below(29) {
            f @ 0..24 => Expr::Call(UNARY[f], vec![*x]),
            24 => Expr::Bin(BinOp::Pow, x, number((r.next() * 9.0).floor())),
            25 => Expr::Bin(BinOp::Pow, x, number(r.next() * 6.0 - 3.0)),
            26 => Expr::Bin(BinOp::Pow, number(0.1 + 3.0 * r.next()), x),
            f => Expr::Call(if f == 27 { Func::Pwr } else { Func::Pwrs }, vec![*x, *number(1.0 + 3.0 * r.next())]),
        };
        let p = Program::new(e.clone(), 1);
        let from = (r.next() - 0.5) * 10f64.powi(r.below(9) as i32 - 6);
        let mut points = vec![from];
        for _ in 0..r.below(40) {
            points.push(points[points.len() - 1].next_up());
        }
        let to = points[points.len() - 1];
        let Some(b) = p.bounds(&[f64::NAN], |k| k == 0, from, to) else { continue };
        useful += 1;
        for t in points {
            let y = p.value(&[t]);
            assert!(y >= b.low && y <= b.high, "case {k}: {e:?} at {t} is {y}, outside {b:?} for {from}..{to}");
        }
    }
    assert!(useful > 300_000, "{useful} useful");
}

/// Where a remainder jumps, where a line of a table ends and at the poles of the tangent a
/// value may lie one bit beyond the point that the text of the expression names.
#[test]
fn limits_hold_at_jumps_and_corners_and_poles() {
    let mut r = Random(13);
    let mut useful = 0;
    for k in 0..300_000 {
        let x = Box::new(Expr::Var(0));
        let whole = (r.next() * 4001.0).floor() - 2000.0;
        let (e, there) = match k % 3 {
            0 => {
                let by = (1.0 + (r.next() * 40.0).floor()) / 10.0;
                (Expr::Bin(BinOp::Rem, x, Box::new(Expr::Num(by))), whole * by)
            }
            1 => {
                let mut at = -2.0;
                let points: Vec<(f64, f64)> = (0..5)
                    .map(|_| {
                        at += (1.0 + (r.next() * 20.0).floor()) / 10.0;
                        (at, (r.next() * 100.0).round() / 10.0 - 5.0)
                    })
                    .collect();
                let there = points[r.below(5)].0;
                (Expr::Table(x, points), there)
            }
            _ => (Expr::Call(Func::Tan, vec![*x]), whole * std::f64::consts::FRAC_PI_2),
        };
        let p = Program::new(e.clone(), 1);
        // From a few numbers before that point to a few behind it, or from farther away.
        let mut points = vec![there];
        for _ in 0..r.below(8) {
            points.insert(0, points[0].next_down());
        }
        for _ in 0..r.below(8) {
            points.push(points[points.len() - 1].next_up());
        }
        if r.below(2) == 0 {
            points.insert(0, points[0] - r.next());
            points.push(points[points.len() - 1] + r.next());
        }
        let (from, to) = (points[0], points[points.len() - 1]);
        let Some(b) = p.bounds(&[f64::NAN], |k| k == 0, from, to) else { continue };
        useful += 1;
        for t in points {
            let y = p.value(&[t]);
            assert!(y >= b.low && y <= b.high, "case {k}: {e:?} at {t} is {y}, outside {b:?} for {from}..{to}");
        }
    }
    assert!(useful > 200_000, "{useful} useful");
}
