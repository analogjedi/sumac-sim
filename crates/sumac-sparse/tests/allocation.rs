/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Factoring new values and solving must not touch the heap.
mod support;

use sumac_num::C64;
use sumac_sparse::{Lu, Refactored, Settings, Symbolic};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;
use support::{inverter_chain, random_circuit, Number, Rng};

/// The system allocator, counting the calls of each thread.
struct Counting;

thread_local! {
    static CALLS: Cell<usize> = const { Cell::new(0) };
}

fn count() {
    CALLS.with(|calls| calls.set(calls.get() + 1));
}

// SAFETY: everything is passed on to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        System.alloc(layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count();
        System.alloc_zeroed(layout)
    }
    unsafe fn realloc(&self, old: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count();
        System.realloc(old, layout, size)
    }
    unsafe fn dealloc(&self, old: *mut u8, layout: Layout) {
        System.dealloc(old, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Number of calls to the allocator that `f` makes, and its result.
fn calls<R>(f: impl FnOnce() -> R) -> (usize, R) {
    let before = CALLS.with(Cell::get);
    let result = f();
    (CALLS.with(Cell::get) - before, result)
}

#[test]
fn the_counter_counts() {
    assert_eq!(calls(|| vec![0u8; 100].len()), (1, 100));
    assert_eq!(calls(|| 2 + 2), (0, 4));
}

fn transient<T: Number>(stages: usize, steps: usize) {
    let c = inverter_chain(stages, 1e-12, -5.0);
    let (p, slot) = c.pattern();
    let load = |step: f64, front: f64| -> Vec<T> {
        inverter_chain(stages, step, front).load(&p, &slot, |s| T::from_parts(s.value, 0.1 * s.value))
    };
    let first = load(1e-12, -5.0);
    let sample: Vec<f64> = first.iter().map(|v| v.magnitude()).collect();
    let sym = Arc::new(Symbolic::analyze(&p, Some(&sample), &Settings::default()).unwrap());
    let mut lu = Lu::new(sym);
    lu.factor(&first).unwrap();
    let mut b = vec![T::ONE; p.n()];
    let (mut reused, mut repivoted) = (0, 0);
    for k in 0..steps {
        let a = load(1e-12 * (1 + k % 7) as f64, (stages + 10) as f64 * k as f64 / steps as f64 - 5.0);
        let entries = lu.stats().entries;
        let (n, result) = calls(|| lu.refactor(&a).unwrap());
        if result == Refactored::Reused {
            reused += 1;
            assert_eq!(n, 0, "refactor allocated at step {k}");
        } else {
            repivoted += 1;
            assert!(n == 0 || lu.stats().entries > entries, "new pivots without new fill allocated at step {k}");
        }
        b.fill(T::ONE);
        assert_eq!(calls(|| lu.solve(&mut b)).0, 0, "solve allocated at step {k}");
        assert_eq!(calls(|| lu.solve_transpose(&mut b)).0, 0, "solve_transpose allocated at step {k}");
        if k % 10 == 0 {
            let entries = lu.stats().entries;
            let (n, result) = calls(|| lu.factor(&a));
            result.unwrap();
            assert!(n == 0 || lu.stats().entries > entries, "factor allocated at step {k}");
        }
    }
    assert!(reused > repivoted, "{reused} reused, {repivoted} repivoted");
}

#[test]
fn a_transient_analysis_does_not_allocate() {
    transient::<f64>(30, 300);
    transient::<f64>(1000, 50);
    transient::<C64>(100, 100);
}

/// New pivots may only ask for memory if the factors get larger than ever before.
#[test]
fn new_pivots_that_fit_do_not_allocate() {
    let mut r = Rng(21);
    let (mut repivoted, mut grown) = (0, 0);
    for _ in 0..1000 {
        let mut c = random_circuit(100, &mut r);
        let (p, slot) = c.pattern();
        let Ok(sym) = Symbolic::analyze(&p, None, &Settings::default()) else { continue };
        let mut lu = Lu::<f64>::new(Arc::new(sym));
        if lu.factor(&c.load(&p, &slot, |s| s.value)).is_err() {
            continue;
        }
        let mut most = lu.stats().entries;
        for _ in 0..20 {
            c.scale(|| if r.chance(0.05) { r.decades(-6.0, 6.0) } else { 1.0 });
            let a = c.load(&p, &slot, |s| s.value);
            let (n, result) = calls(|| lu.refactor(&a));
            let entries = lu.stats().entries;
            assert!(n == 0 || entries > most, "{n} allocations, {entries} entries, {most} before");
            repivoted += (result == Ok(Refactored::Repivoted)) as usize;
            grown += (entries > most) as usize;
            most = most.max(entries);
        }
    }
    assert!(repivoted > 1000 && grown < repivoted, "{repivoted} new sets of pivots, {grown} grew");
}
