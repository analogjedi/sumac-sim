/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Iterative refinement and the condition estimate, checked with extra precision.
mod support;

use sumac_num::C64;
use sumac_sparse::{Lu, Scalar, Settings, Symbolic};
use std::sync::Arc;
use support::{inverter_chain, random_circuit, Dense, Number, Rng, Stamp};

/// Call `check` for the factors of many random circuits that have a solution.
fn for_circuits<T: Number>(
    seed: u64,
    settings: &Settings,
    make: fn(&Stamp) -> T,
    mut check: impl FnMut(&mut Lu<T>, &[T], &Dense<T>, &mut Rng),
) {
    let mut r = Rng(seed);
    for _ in 0..1500 {
        let c = random_circuit(20, &mut r);
        let (p, slot) = c.pattern();
        let a = c.load(&p, &slot, make);
        let Some(dense) = Dense::invert(&p, &a) else { continue };
        let Ok(sym) = Symbolic::analyze(&p, None, settings) else { continue };
        let mut lu = Lu::new(Arc::new(sym));
        if p.n() > 0 && lu.factor(&a).is_ok() {
            check(&mut lu, &a, &dense, &mut r);
        }
    }
}

fn norm<T: Number>(lu: &Lu<T>, a: &[T]) -> f64 {
    let p = lu.symbolic().pattern();
    (0..p.n()).map(|c| a[p.col(c)].iter().map(|v| v.magnitude()).sum::<f64>()).fold(0.0, f64::max)
}

fn estimates_condition<T: Number>(make: fn(&Stamp) -> T) {
    let mut ratios = vec![];
    for_circuits(41, &Settings::default(), make, |lu, a, dense, _| {
        let n = lu.symbolic().pattern().n();
        let exact = norm(lu, a) * (0..n).map(|j| dense.column_sum(j)).fold(0.0, f64::max);
        // Beyond this the computed inverse itself is inaccurate.
        if exact < 1e12 {
            ratios.push(lu.condition(a) / exact);
        }
    });
    ratios.sort_by(f64::total_cmp);
    let n = ratios.len();
    assert!(n > 300, "only {n}");
    let (lowest, low, highest) = (ratios[0], ratios[n / 100], ratios[n - 1]);
    // Rounding errors make up to a ten-thousandth of difference at 1e12.
    assert!(lowest > 0.1 && low > 0.3 && highest < 1.001, "{lowest} {low} {highest}");
}

#[test]
fn condition_estimates_are_close() {
    estimates_condition::<f64>(|s| s.value);
    estimates_condition::<C64>(|s| C64::new(s.value, if s.element.is_some() { s.value } else { 0.0 }));
}

/// Numbers of the same size but any phase. The search for the worst right-hand
/// side has to take the phases into account to be any good here.
#[test]
fn condition_estimates_respect_phases() {
    let n = 15;
    let entries: Vec<(u32, u32)> = (0..n * n).map(|k| ((k % n) as u32, (k / n) as u32)).collect();
    let (p, _) = sumac_sparse::Pattern::from_entries(n, &entries);
    let sym = Arc::new(Symbolic::analyze(&p, None, &Settings::default()).unwrap());
    let mut r = Rng(43);
    let mut ratios: Vec<f64> = (0..200)
        .map(|_| {
            let phases = (0..n * n).map(|_| std::f64::consts::TAU * r.unit());
            let a: Vec<C64> = phases.map(|phase| C64::new(phase.cos(), phase.sin())).collect();
            let dense = Dense::invert(&p, &a).unwrap();
            let mut lu = Lu::new(sym.clone());
            lu.factor(&a).unwrap();
            lu.condition(&a) / (norm(&lu, &a) * (0..n).map(|j| dense.column_sum(j)).fold(0.0, f64::max))
        })
        .collect();
    ratios.sort_by(f64::total_cmp);
    let (lowest, low, highest) = (ratios[0], ratios[20], ratios[199]);
    assert!(lowest > 0.4 && low > 0.9 && highest < 1.0 + 1e-9, "{lowest} {low} {highest}");
}

/// With the factors of a matrix that is three times too small, every step goes three
/// times too far and so doubles the error.
#[test]
fn refinement_never_makes_a_solution_worse() {
    let mut count = 0;
    for_circuits(44, &Settings::default(), |s| s.value, |lu, a, _, r| {
        if lu.condition(a) > 1e6 {
            return;
        }
        count += 1;
        let b: Vec<f64> = (0..lu.symbolic().pattern().n()).map(|_| r.unit() + 0.1).collect();
        let large: Vec<f64> = a.iter().map(|a| 3.0 * a).collect();
        let (mut x, mut y) = (b.clone(), b.clone());
        lu.solve(&mut x);
        lu.solve_transpose(&mut y);
        for x in x.iter_mut().chain(&mut y) {
            *x *= (1.0 + 1e-6 * r.unit()) / 3.0;
        }
        let first = (x.clone(), y.clone());
        let before = [lu.refine(&large, &b, &mut x, 0), lu.refine_transpose(&large, &b, &mut y, 0)];
        let after = [lu.refine(&large, &b, &mut x, 5), lu.refine_transpose(&large, &b, &mut y, 5)];
        assert!(before.iter().all(|&e| e > 1e-9));
        assert!(after == before && (x, y) == first);
    });
    assert!(count > 100, "{count}");
}

/// The backward error entry by entry, with extra precision.
fn exact_error<T: Number>(lu: &Lu<T>, a: &[T], x: &[T], b: &[T], transpose: bool) -> f64 {
    let p = lu.symbolic().pattern();
    (0..p.n())
        .map(|i| {
            let (mut row, mut size) = (vec![], b[i].magnitude());
            for c in 0..p.n() {
                for e in p.col(c) {
                    let r = p.row_idx()[e] as usize;
                    let (k, j) = if transpose { (c, r) } else { (r, c) };
                    if k == i {
                        row.push((a[e], x[j]));
                        size += a[e].magnitude() * x[j].magnitude();
                    }
                }
            }
            if size == 0.0 { 0.0 } else { support::residual(b[i], &row) / size }
        })
        .fold(0.0, support::worse)
}

fn refines<T: Number>(make: fn(&Stamp) -> T) {
    // Pivots this small ruin the first solution, and so give the refinement
    // something to do.
    let careless = Settings { pivot_tol: 1e-9, repivot_tol: 1e-12, threads: 1 };
    let (mut poor, mut total, mut left) = (0, 0, 0);
    for_circuits(42, &careless, make, |lu, a, _, r| {
        if lu.condition(a) > 1e13 {
            return;
        }
        let b: Vec<T> = (0..lu.symbolic().pattern().n()).map(|_| T::from_parts(r.unit(), r.unit())).collect();
        for transpose in [false, true] {
            let mut x = b.clone();
            let error = if transpose {
                lu.solve_transpose_unchecked(&mut x);
                poor += (lu.refine_transpose(a, &b, &mut x, 0) > 1e-13) as usize;
                lu.refine_transpose(a, &b, &mut x, 5)
            } else {
                lu.solve_unchecked(&mut x);
                poor += (lu.refine(a, &b, &mut x, 0) > 1e-13) as usize;
                lu.refine(a, &b, &mut x, 5)
            };
            total += 1;
            left += (error > 1e-14) as usize;
            let exact = exact_error(lu, a, &x, &b, transpose);
            assert!((error - exact).abs() < 0.1 * exact + 1e-15, "claims {error:e}, is {exact:e}");
        }
    });
    assert!(poor > 30, "only {poor} of {total} needed improvement");
    assert!(left * 100 <= total, "{left} of {total} still have a large error, {poor} at first");
}

#[test]
fn refinement_repairs_poor_solutions() {
    refines::<f64>(|s| s.value);
    refines::<C64>(|s| C64::new(s.value, if s.element.is_some() { 0.5 * s.value } else { 0.0 }));
}

/// Factors of slightly different values still lead to the right solution.
#[test]
fn refinement_works_with_old_factors() {
    let c = inverter_chain(50, 1e-12, 20.0);
    let (p, slot) = c.pattern();
    let old = c.load(&p, &slot, |s| s.value);
    let new = c.load(&p, &slot, |s| s.value * if s.element.is_some() { 1.001 } else { 1.0 });
    let mut lu = Lu::new(Arc::new(Symbolic::analyze(&p, None, &Settings::default()).unwrap()));
    lu.factor(&old).unwrap();
    let b = vec![1e-3; p.n()];
    let mut x = b.clone();
    lu.solve(&mut x);
    let before = lu.refine(&new, &b, &mut x, 0);
    let after = lu.refine(&new, &b, &mut x, 10);
    assert!(before > 1e-6 && after < 1e-15, "{before:e} before, {after:e} after");
    // Nothing is done where nothing is needed.
    let copy = x.clone();
    assert_eq!(lu.refine(&new, &b, &mut x, 10), after);
    assert_eq!(x, copy);
}

/// Wherever the damage is, it must show in the result.
#[test]
fn a_solution_that_is_not_finite_is_never_good() {
    let entries: Vec<(u32, u32)> = (0..5).flat_map(|k| [(k, k), (k, 2)]).collect();
    let (p, _) = sumac_sparse::Pattern::from_entries(5, &entries);
    let mut lu = Lu::new(Arc::new(Symbolic::analyze(&p, None, &Settings::default()).unwrap()));
    let a: Vec<f64> = (1..=p.nnz()).map(|k| k as f64).collect();
    lu.factor(&a).unwrap();
    let b = [1.0; 5];
    for place in 0..5 {
        for bad in [f64::NAN, f64::INFINITY] {
            for steps in [0, 3] {
                let mut x = b;
                lu.solve(&mut x);
                x[place] = bad;
                assert!(lu.refine(&a, &b, &mut x, steps).is_nan(), "place {place}, {bad}, {steps} steps");
                x = b;
                lu.solve_transpose(&mut x);
                x[place] = bad;
                assert!(lu.refine_transpose(&a, &b, &mut x, steps).is_nan(), "place {place}, {bad}, {steps} steps");
            }
        }
    }
}

/// Unknowns 1 and 2 are too large to be represented, and unknown 3 is their
/// difference.
#[test]
fn a_hopeless_matrix_has_an_infinite_condition_number() {
    let (p, _) = sumac_sparse::Pattern::from_entries(4, &[(0, 0), (1, 0), (2, 0), (1, 1), (3, 1), (2, 2), (3, 2), (3, 3)]);
    let a = [1e-300, -1e100, -1e100, 1.0, -1.0, 1.0, 1.0, 1.0];
    for sample in [None, Some(&a.map(f64::abs)[..])] {
        let mut lu = Lu::new(Arc::new(Symbolic::analyze(&p, sample, &Settings::default()).unwrap()));
        lu.factor(&a).unwrap();
        let mut x = [1.0; 4];
        assert!(matches!(lu.solve(&mut x), sumac_sparse::Accuracy::Poor { .. }));
        assert!(x[3].is_nan(), "{x:?}");
        assert_eq!(lu.condition(&a), f64::INFINITY);
    }
}

#[test]
fn an_empty_matrix_is_no_trouble() {
    let (p, _) = sumac_sparse::Pattern::from_entries(0, &[]);
    let mut lu = Lu::<f64>::new(Arc::new(Symbolic::analyze(&p, Some(&[]), &Settings::default()).unwrap()));
    lu.factor(&[]).unwrap();
    lu.refactor(&[]).unwrap();
    lu.solve(&mut []);
    lu.solve_transpose(&mut []);
    assert_eq!(lu.refine(&[], &[], &mut [], 3), 0.0);
    assert_eq!(lu.condition(&[]), 0.0);
    assert_eq!(f64::ZERO, 0.0);
}
