/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the solver reports when there is no solution, and that it recovers.
mod support;

use sumac_num::C64;
use sumac_sparse::{Error, Lu, Pattern, Settings, Symbolic};
use std::sync::Arc;
use support::{backward_error, inverter_chain, random_circuit, Rng};

fn analyze(p: &Pattern) -> Result<Symbolic, Error> {
    Symbolic::analyze(p, None, &Settings::default())
}

fn assert_solves(lu: &mut Lu<f64>, a: &[f64]) {
    let p = lu.symbolic().pattern().clone();
    let b: Vec<f64> = (0..p.n()).map(|i| i as f64 - 2.0).collect();
    let mut x = b.clone();
    lu.solve(&mut x);
    let error = backward_error(&p, a, &x, &b, false);
    assert!(error < 1e-12, "backward error {error:e}");
}

/// The pattern without some columns and rows.
fn without(p: &Pattern, cols: &[u32], rows: &[u32]) -> Pattern {
    let kept = |gone: &[u32]| {
        let mut number = 0;
        (0..p.n() as u32).map(|i| (!gone.contains(&i)).then(|| (number, number += 1).0)).collect::<Vec<_>>()
    };
    let (col, row) = (kept(cols), kept(rows));
    let entries: Vec<(u32, u32)> = (0..p.n())
        .flat_map(|c| p.col(c).map(move |e| (e, c)))
        .filter_map(|(e, c)| Some((row[p.row_idx()[e] as usize]?, col[c]?)))
        .collect();
    Pattern::from_entries(p.n() - cols.len(), &entries).0
}

#[test]
fn an_unconnected_unknown_and_an_empty_equation_are_named() {
    // Equation 1 has no entries and unknown 3 is in no equation.
    let entries = [(0, 0), (2, 1), (2, 2), (3, 2), (4, 4), (0, 4), (4, 0)];
    let (p, _) = Pattern::from_entries(5, &entries);
    let expected = Error::StructurallySingular { cols: vec![3], rows: vec![1] };
    assert_eq!(analyze(&p).err(), Some(expected.clone()));
    let sample = vec![1.0; p.nnz()];
    assert_eq!(Symbolic::analyze(&p, Some(&sample), &Settings::default()).err(), Some(expected));
}

#[test]
fn parallel_voltage_sources_are_named() {
    // Node 0 is held by two sources at once, whose currents are unknowns 2 and 4.
    let entries = [(0, 0), (0, 2), (2, 0), (0, 4), (4, 0), (1, 1), (0, 1), (1, 0), (3, 3), (1, 3), (3, 1)];
    let (p, _) = Pattern::from_entries(5, &entries);
    let Err(Error::StructurallySingular { cols, rows }) = analyze(&p) else { panic!("should be singular") };
    assert!(cols == [2] || cols == [4], "{cols:?}");
    assert!(rows == [2] || rows == [4], "{rows:?}");
}

/// Whatever is reported as unmatched, the rest must have a complete matching.
#[test]
fn the_rest_of_a_structurally_singular_matrix_is_regular() {
    let mut r = Rng(31);
    let mut found = 0;
    for _ in 0..3000 {
        let (p, _) = random_circuit(25, &mut r).pattern();
        if let Err(Error::StructurallySingular { cols, rows }) = analyze(&p) {
            found += 1;
            assert_eq!(cols.len(), rows.len());
            assert!(cols.is_sorted() && rows.is_sorted());
            assert!(analyze(&without(&p, &cols, &rows)).is_ok());
        }
    }
    assert!(found > 100, "only {found}");
}

/// If only one column of a regular matrix becomes zero, all others still have a
/// pivot, so the error can name no other column.
#[test]
fn a_column_of_zeros_is_named_by_its_original_number() {
    let c = inverter_chain(12, 1e-12, 6.0);
    let mut r = Rng(5);
    for _ in 0..4 {
        let mut c = c.clone();
        let (row, col) = (r.shuffled(c.n), r.shuffled(c.n));
        c.renumber(&row, &col);
        let (p, slot) = c.pattern();
        let good = c.load(&p, &slot, |s| s.value);
        let mut lu = Lu::new(Arc::new(analyze(&p).unwrap()));
        lu.factor(&good).unwrap();
        for k in 0..p.n() {
            let mut a = good.clone();
            a[p.col(k)].fill(0.0);
            let expected = Error::Singular { col: k as u32 };
            assert_eq!(lu.refactor(&a), Err(expected.clone()));
            assert_eq!(lu.factor(&a), Err(expected));
            // The solver recovers once the values make sense again, one way or
            // the other.
            if k % 2 == 0 {
                lu.refactor(&good).unwrap();
            } else {
                lu.factor(&good).unwrap();
            }
            assert_solves(&mut lu, &good);
        }
    }
}

/// A loop of voltage sources has a perfectly good pattern but no solution. Only
/// ones and zeros occur in its equations, so the elimination is exact.
#[test]
fn a_loop_of_voltage_sources_is_singular() {
    let mut r = Rng(8);
    for _ in 0..20 {
        let mut c = support::Circuit { n: 3, ..Default::default() };
        let branches = [c.voltage_source(0, Some(1)), c.voltage_source(1, Some(2)), c.voltage_source(2, Some(0))];
        c.conductance(0, None, 1.0);
        let order = r.shuffled(c.n);
        c.renumber(&order, &order);
        let (p, slot) = c.pattern();
        let mut lu = Lu::<f64>::new(Arc::new(analyze(&p).unwrap()));
        let Err(Error::Singular { col }) = lu.factor(&c.load(&p, &slot, |s| s.value)) else { panic!("not singular") };
        assert!(branches.iter().any(|&b| order[b] == col), "column {col} is not in the loop");
    }
}

#[test]
fn numbers_that_are_not_finite_are_located() {
    let mut r = Rng(17);
    let c = inverter_chain(10, 1e-12, 5.0);
    let (p, slot) = c.pattern();
    let good = c.load(&p, &slot, |s| s.value);
    let complex: Vec<C64> = good.iter().map(|&v| C64::new(v, v)).collect();
    let sym = Arc::new(analyze(&p).unwrap());
    let (mut lu, mut complex_lu) = (Lu::new(sym.clone()), Lu::new(sym));
    lu.factor(&good).unwrap();
    complex_lu.factor(&complex).unwrap();
    for col in 0..p.n() {
        let e = p.col(col).start + r.below(p.col(col).len());
        let expected = Error::NotFinite { row: p.row_idx()[e], col: col as u32 };
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut a = good.clone();
            a[e] = bad;
            assert_eq!(lu.refactor(&a), Err(expected.clone()));
            assert_eq!(lu.factor(&a), Err(expected.clone()));
            let mut a = complex.clone();
            a[e].im = bad;
            assert_eq!(complex_lu.refactor(&a), Err(expected.clone()));
            let sample = [&good[..e], &[bad], &good[e + 1..]].concat();
            assert_eq!(Symbolic::analyze(&p, Some(&sample), &Settings::default()).err(), Some(expected.clone()));
        }
        lu.refactor(&good).unwrap();
        assert_solves(&mut lu, &good);
    }
}

#[test]
#[should_panic(expected = "without a successful factorisation")]
fn factors_that_do_not_exist_cannot_be_used() {
    let (p, _) = Pattern::from_entries(1, &[(0, 0)]);
    let mut lu = Lu::new(Arc::new(analyze(&p).unwrap()));
    lu.factor(&[2.0]).unwrap();
    assert!(lu.refactor(&[0.0]).is_err());
    lu.solve(&mut [1.0]);
}

#[test]
#[should_panic]
fn too_few_values_are_refused() {
    let (p, _) = Pattern::from_entries(2, &[(0, 0), (1, 1)]);
    let _ = Lu::new(Arc::new(analyze(&p).unwrap())).factor(&[1.0]);
}
