/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A matrix that only a solver that scales the rows can solve.
//!
//! Its entries span 22 orders of magnitude and its solution 21, but the solution
//! is well determined: changing every entry by one part in 1e13 changes it by a
//! few parts in 1e13. Factors that are accurate relative to each column, but not to
//! each row, give a solution that is wrong by a factor of more than a hundred.

use sumac_sparse::{Accuracy, Corrections, Lu, Pattern, Settings, Symbolic};
use std::sync::Arc;

const ENTRIES: [(u32, u32, f64); 19] = [
    (0, 0, 1e-12), (6, 0, -100.0), (2, 1, 1e-13), (4, 1, -10.0), (1, 2, 1e-16),
    (6, 2, 1000.0), (1, 3, -10000.0), (3, 3, -1e-18), (2, 4, 1e-16), (5, 4, -1e-13),
    (4, 5, 1e-17), (7, 5, 0.01), (4, 6, 1.0), (6, 6, -1e-9), (8, 6, -1e-6),
    (8, 7, 1e-14), (0, 8, -10000.0), (5, 8, -1e-15), (7, 8, 0.01),
];

const B: [f64; 9] = [
    0.44876611768979424, 0.23638632560130957, 0.11730109440146419,
    -0.27973054714424617, -0.453386807677015, 0.46936441274362883,
    -0.02792045689691014, 0.4097748765951812, 0.057659540917720964,
];

/// Computed with exact fractions.
const X: [f64; 9] = [
    2.7973054714424616e38, 2.7973172484883427e17, 2.7973054714424617e37,
    2.7973054714424614e17, -2.7973055183789028e20, -2.7973054714424616e22,
    2.7973172484886226e18, 2.79731724848868e26, 2.7973054714424616e22,
];

fn factored() -> (Lu<f64>, Vec<f64>) {
    let positions: Vec<(u32, u32)> = ENTRIES.iter().map(|e| (e.0, e.1)).collect();
    let (pattern, slot) = Pattern::from_entries(9, &positions);
    let mut a = vec![0.0; pattern.nnz()];
    ENTRIES.iter().zip(slot).for_each(|(e, s)| a[s as usize] = e.2);
    let sample: Vec<f64> = a.iter().map(|v| v.abs()).collect();
    let sym = Symbolic::analyze(&pattern, Some(&sample), &Settings::default()).unwrap();
    let mut lu = Lu::new(Arc::new(sym));
    lu.factor(&a).unwrap();
    (lu, a)
}

/// Largest error of an unknown, relative to that unknown. Relative to the largest one,
/// three small unknowns that are wrong by all of their size are off by 1e-12.
fn error(x: &[f64]) -> f64 {
    let errors = x.iter().zip(&X).map(|(x, want)| ((x - want) / want).abs());
    errors.fold(0.0, |worst: f64, error| if worst.is_nan() || error <= worst { worst } else { error })
}

/// Unknowns 1, 6 and 7 are 1e11 to 1e21 times smaller than the largest. This is how they
/// were lost without scaling the rows.
#[test]
fn the_measure_sees_a_wrong_small_unknown() {
    let mut x = X;
    for small in [1, 6, 7] {
        x[small] = 0.0;
        assert_eq!(error(&x), 1.0);
        x[small] = X[small];
    }
    assert_eq!(error(&x), 0.0);
}

#[test]
fn refine_notices_a_wrong_solution_and_repairs_it() {
    let (mut lu, a) = factored();
    let mut x = B.to_vec();
    lu.solve(&mut x);
    x.iter_mut().step_by(2).for_each(|x| *x *= 300.0);
    let reported = lu.refine(&a, &B, &mut x.clone(), 0);
    assert!(error(&x) > 1.0 && reported > 1e-6, "error {:e}, reported {reported:e}", error(&x));
    lu.refine(&a, &B, &mut x, 10);
    assert!(error(&x) < 1e-12, "{:e}", error(&x));
}

#[test]
fn factor_and_solve_alone_are_accurate() {
    let (mut lu, _) = factored();
    let (mut x, mut unchecked) = (B.to_vec(), B.to_vec());
    assert_eq!(lu.solve(&mut x), Accuracy::Good);
    assert!(error(&x) < 1e-12, "{:e}", error(&x));
    // That is due to the pivots, not to repairs.
    assert_eq!(lu.corrections(), Corrections::default());
    lu.solve_unchecked(&mut unchecked);
    assert!(error(&unchecked) < 1e-12, "{:e}", error(&unchecked));
}
