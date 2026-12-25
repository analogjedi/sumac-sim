/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Evaluation must not allocate: it runs millions of times per simulation.

use sumac_expr::{BinOp, Expr, Func, Program};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local!(static COUNT: Cell<usize> = const { Cell::new(0) });

struct Counting;
// SAFETY: passes every request on to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        COUNT.set(COUNT.get() + 1);
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn evaluation_does_not_allocate() {
    // A sum of 300 terms, far beyond any realistic behavioural source.
    let mut e = Expr::Var(0);
    for i in 0..300 {
        let term = Expr::Call(Func::Tanh, vec![Expr::bin(BinOp::Mul, Expr::Num(i as f64), Expr::Var(1))]);
        e = Expr::bin(BinOp::Add, e, term);
    }
    let p = Program::new(e, 2);
    let mut d = [0.0; 2];
    p.eval(&[1.0, 0.1], &mut d); // sizes the scratch space of this thread
    let before = COUNT.get();
    let mut sum = 0.0;
    for i in 0..1000 {
        let x = [1.0, i as f64 * 1e-3];
        sum += p.eval(&x, &mut d) + p.exact(&x).unwrap();
    }
    assert_eq!(COUNT.get() - before, 0);
    assert!(sum.is_finite());
}
