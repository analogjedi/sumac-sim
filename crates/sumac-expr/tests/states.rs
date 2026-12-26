/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Expressions that jump, held on one side of their jumps.

use sumac_expr::{BinOp, Expr, Func, Program};

fn x() -> Box<Expr<usize>> {
    Box::new(Expr::Var(0))
}
fn num(v: f64) -> Box<Expr<usize>> {
    Box::new(Expr::Num(v))
}

/// Value and slope at `at` in the states that belong to `home`.
fn seen_from(p: &Program, home: f64, at: f64) -> (f64, f64) {
    let (mut states, mut now, mut slope) = (vec![0.0; p.n_states()], vec![0.0; p.n_states()], [0.0]);
    let free = p.held(&[home], None, None, &mut states);
    assert_eq!(free, p.value(&[home]), "without held states nothing changes");
    let y = p.held(&[at], Some(&mut slope), Some(&states), &mut now);
    assert_eq!(y, p.held(&[at], None, Some(&states), &mut now), "values alone are the same");
    let mut asked = now.clone();
    p.held(&[at], None, None, &mut asked);
    assert_eq!(now, asked, "the states asked for do not depend on those held here");
    (y, slope[0])
}

#[test]
fn each_side_goes_on_as_if_there_were_no_jump() {
    let above = |a| Box::new(Expr::Bin(BinOp::Gt, x(), num(a)));
    // x > 1 ? 2 x : -x
    let p = Program::new(Expr::If(above(1.0), Box::new(Expr::Bin(BinOp::Mul, num(2.0), x())), Box::new(Expr::Neg(x()))), 1);
    assert_eq!(p.n_states(), 1);
    assert_eq!(seen_from(&p, 0.0, 3.0), (-3.0, -1.0));
    assert_eq!(seen_from(&p, 2.0, 0.5), (1.0, 2.0));
    assert_eq!(seen_from(&p, 2.0, 3.0), (6.0, 2.0));

    let p = Program::new(Expr::Bin(BinOp::Rem, x(), num(2.0)), 1);
    assert_eq!(seen_from(&p, 5.0, 7.5), (3.5, 1.0));
    let p = Program::new(Expr::Call(Func::Floor, vec![*x()]), 1);
    assert_eq!(seen_from(&p, 5.5, 9.0), (5.0, 0.0));

    // A table that jumps from 1 to 5 at 1.
    let p = Program::new(Expr::Table(x(), vec![(0.0, 0.0), (1.0, 1.0), (1.0, 5.0), (3.0, 9.0)]), 1);
    assert_eq!(p.n_states(), 1);
    assert_eq!(seen_from(&p, 0.5, 2.0), (1.0, 0.0));
    assert_eq!(seen_from(&p, 2.0, 0.5), (5.0, 0.0));
    assert_eq!(seen_from(&p, 2.0, 2.5), (8.0, 2.0));
}

/// What one comparison decides may be the level of another, as in a comparator with hysteresis. The
/// states asked for are those of the law as a whole, not of each of them with the other one held.
#[test]
fn comparisons_in_each_other_ask_for_states_that_go_together() {
    // x < (y > 2 ? 3 : 1) ? 5 : 0
    let y_above = Expr::Bin(BinOp::Gt, Box::new(Expr::Var(1)), num(2.0));
    let level = Expr::If(Box::new(y_above), num(3.0), num(1.0));
    let p = Program::new(Expr::If(Box::new(Expr::Bin(BinOp::Lt, x(), Box::new(level))), num(5.0), num(0.0)), 2);
    let free = |x: f64, y: f64| {
        let mut now = vec![0.0; p.n_states()];
        (p.held(&[x, y], None, None, &mut now), now)
    };
    // Held where the first is true and the second is not, although y has got to 5 by now.
    let ((_, from), (_, there)) = (free(0.0, 0.0), free(2.0, 5.0));
    let mut now = from.clone();
    assert_eq!(p.held(&[2.0, 5.0], None, Some(&from), &mut now), 5.0);
    assert!(from != there && now == there, "asks for {now:?} and not for {there:?}");
}

#[test]
fn only_what_jumps_has_a_state() {
    let f = |f, args| Program::new(Expr::Call(f, args), 1).n_states();
    assert_eq!(f(Func::Max, vec![*x(), *num(1.0)]), 0);
    assert_eq!(f(Func::Abs, vec![*x()]), 0);
    assert_eq!(f(Func::Step, vec![*x()]), 1);
    // A plain number as a condition jumps where it is 0.
    let p = Program::new(Expr::If(x(), num(1.0), num(2.0)), 1);
    assert_eq!(p.n_states(), 1);
    assert_eq!((p.value(&[0.0]), p.value(&[-0.1])), (2.0, 1.0));
    // A condition made of comparisons adds nothing to them.
    let gt = |a| Box::new(Expr::Bin(BinOp::Gt, x(), num(a)));
    let p = Program::new(Expr::If(Box::new(Expr::Bin(BinOp::And, gt(1.0), gt(2.0))), num(1.0), num(2.0)), 1);
    assert_eq!(p.n_states(), 2);
}
