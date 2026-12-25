/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Random circuits, solved by the sparse and by a dense solver.
mod support;

use sumac_num::C64;
use sumac_sparse::{Accuracy, Error, Lu, Pattern, Refactored, Settings, Symbolic};
use std::sync::Arc;
use support::{backward_error, is_nearly_singular, largest, random_circuit, Dense, Number, Rng, Stamp};

/// How often each kind of result came up. A test that never meets the hard cases
/// proves little.
#[derive(Debug, Default)]
struct Seen {
    structurally_singular: usize,
    singular: usize,
    reused: usize,
    repivoted: usize,
    undecided: usize,
    refused: usize,
}

/// Size of a maximum matching of rows and columns, by trying augmenting paths.
fn structural_rank(p: &Pattern) -> usize {
    fn place(p: &Pattern, c: usize, owner: &mut [Option<usize>], tried: &mut [bool]) -> bool {
        p.col(c).any(|e| {
            let r = p.row_idx()[e] as usize;
            !std::mem::replace(&mut tried[r], true)
                && owner[r].is_none_or(|other| place(p, other, owner, tried))
                && owner[r].replace(c).is_none_or(|_| true)
        })
    }
    let mut owner = vec![None; p.n()];
    (0..p.n()).filter(|&c| place(p, c, &mut owner, &mut vec![false; p.n()])).count()
}

/// Largest backward error to tolerate, computed with extra precision. The solver
/// itself computes it in ordinary precision.
const LIMIT: f64 = 1.01 * Lu::<f64>::LIMIT;

/// Check both solves against the dense inverse. Returns the larger backward error. A
/// solution may be refused only if the matrix is singular but for rounding errors.
fn check_solutions<T: Number>(lu: &mut Lu<T>, p: &Pattern, a: &[T], dense: Option<&Dense<T>>, r: &mut Rng, refused: &mut usize) -> f64 {
    let n = p.n();
    let mut worst = 0.0;
    let b: Vec<T> = (0..n).map(|_| T::from_parts(r.unit() - 0.5, r.unit() - 0.5)).collect();
    for transpose in [false, true] {
        let mut x = b.clone();
        let accuracy = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) };
        if let Accuracy::Poor { row, error } = accuracy {
            assert!(x[row as usize].magnitude().is_nan() && !(error <= Lu::<T>::LIMIT));
            assert!(is_nearly_singular(p, a), "refused with an error of {error:e}, transpose: {transpose}");
            *refused += 1;
            continue;
        }
        let error = backward_error(p, a, &x, &b, transpose);
        assert!(error <= LIMIT, "backward error {error:e}, transpose: {transpose}");
        worst = f64::max(worst, error);
        let Some(dense) = dense else { continue };
        // No equation misses by more than `error` times the size of its terms.
        let mut size: Vec<f64> = b.iter().map(|b| b.magnitude()).collect();
        for c in 0..n {
            for e in p.col(c) {
                let r = p.row_idx()[e] as usize;
                let (i, j) = if transpose { (c, r) } else { (r, c) };
                size[i] += a[e].magnitude() * x[j].magnitude();
            }
        }
        for (i, x) in x.iter().enumerate() {
            let (exact, change) = dense.unknown(i, &b, transpose, error, |j| size[j]);
            let off = (*x - exact).magnitude();
            assert!(
                off <= 2.0 * change + 1e-15 * exact.magnitude(),
                "unknown {i} is off by {off:e}, the residual only explains {change:e}"
            );
        }
    }
    worst
}

/// Whether rounding errors could make the matrix singular.
fn nearly_singular<T: Number>(p: &Pattern, a: &[T], dense: Option<&Dense<T>>) -> bool {
    let Some(dense) = dense else { return true };
    let b = vec![T::ZERO; p.n()];
    (0..p.n()).any(|i| {
        dense.unknown(i, &b, false, largest(&a[p.col(i)]), |_| 1.0).1 > 1e9
    })
}

/// Returns what came up and all backward errors, in increasing order.
fn compare<T: Number>(seed: u64, trials: usize, size: usize, make: impl Fn(&Stamp) -> T) -> (Seen, Vec<f64>) {
    let mut r = Rng(seed);
    let (mut seen, mut errors) = (Seen::default(), vec![]);
    for trial in 0..trials {
        let mut circuit = random_circuit(size, &mut r);
        let (p, slot) = circuit.pattern();
        let mut a = circuit.load(&p, &slot, &make);
        let sample: Vec<f64> = a.iter().map(|v| v.magnitude()).collect();
        let symbolic = Symbolic::analyze(&p, r.chance(0.7).then_some(&sample[..]), &Settings::default());
        let rank = structural_rank(&p);
        let symbolic = match symbolic {
            Ok(s) => Arc::new(s),
            Err(Error::StructurallySingular { cols, rows }) => {
                assert!(rank < p.n(), "trial {trial}: this circuit has a solution");
                assert_eq!((cols.len(), rows.len()), (p.n() - rank, p.n() - rank));
                seen.structurally_singular += 1;
                continue;
            }
            Err(e) => panic!("trial {trial}: {e}"),
        };
        assert_eq!(rank, p.n());
        let mut lu = Lu::<T>::new(symbolic);
        for pass in 0..5 {
            if pass > 0 {
                // Small changes, as from one iteration to the next, or devices
                // that switch.
                let wild = r.chance(0.4);
                circuit.scale(|| if wild && r.chance(0.3) { r.decades(-8.0, 8.0) } else { 0.9 + 0.2 * r.unit() });
                a = circuit.load(&p, &slot, &make);
            }
            let dense = Dense::invert(&p, &a);
            let result = if pass == 0 { lu.factor(&a).map(|()| Refactored::Repivoted) } else { lu.refactor(&a) };
            match result {
                Ok(what) => {
                    errors.push(check_solutions(&mut lu, &p, &a, dense.as_ref(), &mut r, &mut seen.refused));
                    if what == Refactored::Reused {
                        seen.reused += 1;
                    } else {
                        seen.repivoted += (pass > 0) as usize;
                        // New pivots must be good enough for the values they were
                        // chosen for, or they would be replaced at every step.
                        // The one excuse is a pivot that consists of rounding
                        // errors, which may come out as zero the next time.
                        if lu.refactor(&a) == Ok(Refactored::Reused) {
                            errors.push(check_solutions(&mut lu, &p, &a, dense.as_ref(), &mut r, &mut seen.refused));
                        } else {
                            assert!(nearly_singular(&p, &a, dense.as_ref()), "trial {trial}, pass {pass}: rejected");
                            seen.undecided += 1;
                        }
                    }
                }
                Err(Error::Singular { .. }) => {
                    assert!(nearly_singular(&p, &a, dense.as_ref()), "trial {trial}, pass {pass}: not singular");
                    seen.singular += 1;
                }
                Err(e) => panic!("trial {trial}, pass {pass}: {e}"),
            }
        }
    }
    errors.sort_by(f64::total_cmp);
    (seen, errors)
}

#[test]
fn real_circuits() {
    let (seen, errors) = compare(0x5eed, 8000, 30, |s| s.value);
    assert!(seen.structurally_singular > 500 && seen.singular > 100, "{seen:?}");
    assert!(seen.reused > 10_000 && seen.repivoted > 1000 && seen.undecided < 10 && seen.refused < 10, "{seen:?}");
    assert!(errors[errors.len() / 2] < 1e-15 && errors[errors.len() * 99 / 100] < 1e-12);
}

/// Admittances with capacitive or inductive parts between a millionth and a
/// million times the conductance.
#[test]
fn complex_circuits() {
    let (seen, errors) = compare(0xac, 2500, 20, |s| {
        let part = s.element.map_or(0.0, |e| {
            let mut r = Rng(0x9e3779b97f4a7c15 ^ (e as u64).wrapping_mul(0x2545f4914f6cdd1d));
            (0..4).for_each(|_| _ = r.next());
            r.decades(-6.0, 6.0) * if r.chance(0.5) { 1.0 } else { -1.0 }
        });
        C64::new(s.value, s.value * part)
    });
    assert!(seen.reused > 3000 && seen.repivoted > 200 && seen.refused < 10, "{seen:?}");
    assert!(errors[errors.len() / 2] < 1e-15 && errors[errors.len() * 99 / 100] < 1e-12);
}

/// The circuits above really contain what makes sparse solvers fail.
#[test]
fn random_circuits_are_awkward() {
    let mut r = Rng(0x5eed);
    let mut count = [0; 8];
    for _ in 0..2000 {
        let (p, _) = random_circuit(30, &mut r).pattern();
        let n = p.n();
        let mut row_len = vec![0; n];
        p.row_idx().iter().for_each(|&i| row_len[i as usize] += 1);
        let has_diagonal = |c: usize| p.row_idx()[p.col(c)].contains(&(c as u32));
        // Parts without a connection: give all connected unknowns one label.
        let mut label: Vec<usize> = (0..n).collect();
        for _ in 0..n {
            for c in 0..n {
                for e in p.col(c) {
                    let i = p.row_idx()[e] as usize;
                    label[i] = label[i].min(label[c]);
                    label[c] = label[i];
                }
            }
        }
        let parts = (0..n).filter(|&i| label[i] == i).count();
        let found = [
            n == 0,
            n == 1,
            (0..n).any(|c| !has_diagonal(c)),
            n > 9 && row_len.iter().any(|&len| 2 * len > n),
            n > 9 && (0..n).any(|c| 2 * p.col(c).len() > n),
            (0..n).any(|c| p.col(c).len() == 1 && row_len[c] == 1),
            parts > 1,
            (0..n).any(|c| p.col(c).is_empty()),
        ];
        count.iter_mut().zip(found).for_each(|(count, found)| *count += found as usize);
    }
    let what = ["empty", "single", "zero diagonal", "dense row", "dense column", "lone", "parts", "no equation"];
    for (what, count) in what.iter().zip(count) {
        assert!(count >= 10, "{what}: {count} in 2000");
    }
}
