/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! How an expression depends on its inputs, whatever their values.

use super::field::Twin;
use sumac_expr::{BinOp, Expr, Func, Program};
use sumac_sparse::Scalar;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Value and derivatives at a point of which nothing is known. Sums and products are
/// exact, so `v(a) - v(b)` never depends on what both have in common. What other
/// functions make of their argument is a random number, the same one for the same
/// argument.
#[derive(Clone)]
struct Unknown {
    value: Twin,
    slopes: Vec<Twin>,
}

/// The derivative with respect to each input. `inputs` are their values.
///
/// It is zero where the expression does not depend on an input, and also where the
/// input only decides between constants, as in a comparator: whatever its value is, a
/// small change changes nothing.
pub(crate) fn slopes(expr: &Expr<usize>, inputs: &[Twin]) -> Vec<Twin> {
    of(expr, inputs).slopes
}

fn of(expr: &Expr<usize>, inputs: &[Twin]) -> Unknown {
    let constant = |value| Unknown { value, slopes: vec![Twin::ZERO; inputs.len()] };
    let zip = |a: &Unknown, b: &Unknown, f: &dyn Fn(Twin, Twin) -> Twin| -> Vec<Twin> {
        a.slopes.iter().zip(&b.slopes).map(|(&a, &b)| f(a, b)).collect()
    };
    // What an operation gives for the doubles, if that is a number.
    let given = |x: Result<f64, &'static str>| x.unwrap_or(1.0);
    match expr {
        Expr::Num(x) => constant(Twin::from(*x)),
        Expr::Var(k) => {
            let mut x = constant(inputs[*k]);
            x.slopes[*k] = Twin::ONE;
            x
        }
        Expr::Neg(a) => {
            let a = of(a, inputs);
            Unknown { value: -a.value, slopes: a.slopes.iter().map(|&s| -s).collect() }
        }
        Expr::Not(a) => {
            let a = of(a, inputs).value;
            constant(Twin::made(1, &[a], (a.value() == 0.0) as u64 as f64))
        }
        Expr::Bin(op, a, b) => {
            let (a, b) = (of(a, inputs), of(b, inputs));
            let result = || given(op.exact(a.value.value(), b.value.value()));
            let made = |k: u64, value: f64| Twin::made(100 + 10 * *op as u64 + k, &[a.value, b.value], value);
            match op {
                BinOp::Add => Unknown { value: a.value + b.value, slopes: zip(&a, &b, &|a, b| a + b) },
                BinOp::Sub => Unknown { value: a.value - b.value, slopes: zip(&a, &b, &|a, b| a - b) },
                BinOp::Mul => {
                    Unknown { value: a.value * b.value, slopes: zip(&a, &b, &|da, db| da * b.value + a.value * db) }
                }
                BinOp::Div if !b.value.is_zero() => {
                    let value = a.value / b.value;
                    Unknown { value, slopes: zip(&a, &b, &|da, db| (da - value * db) / b.value) }
                }
                BinOp::Div | BinOp::Rem | BinOp::Pow => {
                    let (da, db) = (made(1, 1.0), made(2, 1.0));
                    Unknown { value: made(0, result()), slopes: zip(&a, &b, &|a, b| da * a + db * b) }
                }
                BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::Eq | BinOp::Ne | BinOp::And | BinOp::Or => {
                    constant(made(0, result()))
                }
            }
        }
        Expr::If(c, a, b) => {
            let (c, a, b) = (of(c, inputs).value, of(a, inputs), of(b, inputs));
            if let Some(c) = c.known() {
                return if c != 0.0 { a } else { b };
            }
            // Either of the two.
            let part = Twin::made(2, &[c], 0.5);
            let mix = |a: Twin, b: Twin| part * a + (Twin::ONE - part) * b;
            Unknown { value: mix(a.value, b.value), slopes: zip(&a, &b, &mix) }
        }
        Expr::Call(f, args) => {
            let args: Vec<Unknown> = args.iter().map(|a| of(a, inputs)).collect();
            let (values, doubles): (Vec<Twin>, Vec<f64>) = args.iter().map(|a| (a.value, a.value.value())).unzip();
            let own = |k: u64, value: f64| Twin::made(1000 + 10 * *f as u64 + k, &values, value);
            let value = own(0, given(f.exact(&doubles)));
            if matches!(f, Func::Sgn | Func::Floor | Func::Ceil | Func::Nint | Func::Int | Func::Step) {
                return constant(value);
            }
            let mut result = constant(value);
            for (k, a) in args.iter().enumerate() {
                let slope = own(k as u64 + 1, 1.0);
                result.slopes.iter_mut().zip(&a.slopes).for_each(|(s, &a)| *s = *s + slope * a);
            }
            result
        }
        Expr::Table(a, points) => {
            let a = of(a, inputs);
            let flat = points.windows(2).all(|p| p[0].1 == p[1].1 || p[0].0 == p[1].0);
            let mut hash = DefaultHasher::new();
            points.iter().for_each(|p| [p.0, p.1].map(f64::to_bits).hash(&mut hash));
            let table = 4 + 2 * (hash.finish() >> 1);
            let slope = if flat { Twin::ZERO } else { Twin::made(table, &[a.value], 1.0) };
            let known = |x: f64| Program::new(Expr::Table(Box::new(Expr::Num(x)), points.clone()), 0).value(&[]);
            let value = Twin::made(table + 1, &[a.value], a.value.known().map_or(1.0, known));
            Unknown { value, slopes: a.slopes.iter().map(|&s| slope * s).collect() }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type E = Expr<usize>;
    fn var(k: usize) -> E {
        Expr::Var(k)
    }
    fn bin(op: BinOp, a: E, b: E) -> E {
        Expr::bin(op, a, b)
    }
    fn at_random(e: &E) -> [Twin; 3] {
        let inputs = [1, 2, 3].map(|k| Twin::unknown(k, 0, 0, 1.0));
        slopes(e, &inputs).try_into().unwrap()
    }

    #[test]
    fn what_cancels_is_zero_and_what_only_decides_does_not_count() {
        let zero = Twin::ZERO;
        let difference = || bin(BinOp::Sub, var(0), var(1));
        // tanh(x0 - x1) x2 / 3
        let product = bin(BinOp::Mul, Expr::call1(Func::Tanh, difference()), var(2));
        let [a, b, c] = at_random(&bin(BinOp::Div, product, Expr::Num(3.0)));
        assert!(a != zero && c != zero && a + b == zero);
        // The same thing twice, taken away from itself.
        let same = || Expr::call1(Func::Exp, difference());
        assert_eq!(at_random(&bin(BinOp::Sub, same(), same())), [zero; 3]);
        // A comparator, and one that decides between two inputs.
        let above = || Box::new(bin(BinOp::Gt, var(0), Expr::Num(0.5)));
        let comparator = Expr::If(above(), Box::new(Expr::Num(1.0)), Box::new(Expr::Num(-1.0)));
        assert_eq!(at_random(&comparator), [zero; 3]);
        let [a, b, c] = at_random(&Expr::If(above(), Box::new(var(1)), Box::new(var(2))));
        assert!(a == zero && b != zero && c != zero);
        for f in [Func::Sgn, Func::Floor, Func::Ceil, Func::Nint, Func::Int, Func::Step] {
            assert_eq!(at_random(&Expr::call1(f, var(0))), [zero; 3], "{f:?}");
        }
        // Nothing times an input is nothing.
        assert_eq!(at_random(&bin(BinOp::Mul, Expr::Num(0.0), var(1))), [zero; 3]);
        let flat = Expr::Table(Box::new(var(0)), vec![(0.0, 2.0), (1.0, 2.0)]);
        assert_eq!(at_random(&flat), [zero; 3]);
        assert_ne!(at_random(&Expr::Call(Func::Max, vec![var(0), var(2)]))[2], zero);
        let ramp = |top: f64| Expr::Table(Box::new(var(0)), vec![(0.0, 0.0), (1.0, top)]);
        assert_ne!(at_random(&bin(BinOp::Sub, ramp(1.0), ramp(2.0)))[0], zero);
        assert_eq!(at_random(&bin(BinOp::Sub, ramp(2.0), ramp(2.0)))[0], zero);
    }

    #[test]
    fn a_slope_that_is_the_same_everywhere_has_a_value() {
        // 2 sqrt(4) x0 + x1^2 + (1 > 2 ? x0 : table(0.5) x2)
        let root = bin(BinOp::Mul, Expr::Num(2.0), Expr::call1(Func::Sqrt, Expr::Num(4.0)));
        let square = bin(BinOp::Mul, var(1), var(1));
        let never = Box::new(bin(BinOp::Gt, Expr::Num(1.0), Expr::Num(2.0)));
        let table = Expr::Table(Box::new(Expr::Num(0.5)), vec![(0.0, 1.0), (1.0, 4.0)]);
        let other = Expr::If(never, Box::new(var(0)), Box::new(bin(BinOp::Mul, table, var(2))));
        let sum = bin(BinOp::Add, bin(BinOp::Mul, root, var(0)), bin(BinOp::Add, square, other));
        assert_eq!(at_random(&sum).map(Twin::known), [Some(4.0), None, Some(2.5)]);
    }
}
