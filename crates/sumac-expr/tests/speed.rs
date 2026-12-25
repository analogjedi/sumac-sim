/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Prints how long one evaluation takes. Run with
//! `cargo test --release -p sumac-expr --test speed -- --ignored --nocapture`.

use sumac_expr::{BinOp, Expr, Func, Program};
use std::hint::black_box;
use std::time::Instant;

#[test]
#[ignore = "measures time"]
fn evaluation_time() {
    // The body resistor of a SKY130 high-value poly resistor, in shape:
    // v(a,b) / (r * (1 + t*(tc1 + t*tc2)) * (1 - k*(tanh(abs(v)/v0) + max(v(a), v(b)))))
    let v = || Expr::bin(BinOp::Sub, Expr::Var(0), Expr::Var(1));
    let num = |x| Expr::Num(x);
    let mul = |a, b| Expr::bin(BinOp::Mul, a, b);
    let t = || Expr::bin(BinOp::Sub, Expr::Var(2), num(27.0));
    let tc = Expr::bin(
        BinOp::Add,
        num(1.0),
        mul(t(), Expr::bin(BinOp::Add, num(-1.4e-3), mul(t(), num(2.7e-6)))),
    );
    let field = Expr::Call(
        Func::Tanh,
        vec![Expr::bin(BinOp::Div, Expr::Call(Func::Abs, vec![v()]), num(3.1))],
    );
    let bias = Expr::Call(Func::Max, vec![Expr::Var(0), Expr::Var(1)]);
    let drop = Expr::bin(BinOp::Sub, num(1.0), mul(num(0.02), Expr::bin(BinOp::Add, field, bias)));
    let r = mul(mul(num(2000.0), tc), drop);
    let p = Program::new(Expr::bin(BinOp::Div, v(), r), 3);

    let mut times: Vec<f64> = (0..9)
        .map(|_| {
            const N: usize = 1_000_000;
            let mut d = [0.0; 3];
            let start = Instant::now();
            for i in 0..N {
                black_box(p.eval(black_box(&[1.0 + i as f64 * 1e-7, 0.2, 27.0]), &mut d));
            }
            start.elapsed().as_secs_f64() / N as f64 * 1e9
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!("{} operations: {:.0} ns for the value and 3 slopes (median of 9)", p.len(), times[4]);
}
