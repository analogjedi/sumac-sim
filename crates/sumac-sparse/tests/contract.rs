/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What any implementation behind this crate's interface must satisfy.
use sumac_num::C64;
use sumac_sparse::{Error, Lu, Pattern, Scalar, Settings, Symbolic};
use std::sync::Arc;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A random matrix shaped like nodal analysis: conductances spread over many
/// decades, plus voltage-source rows with a zero diagonal.
fn circuit_like(n_nodes: usize, n_src: usize, r: &mut Rng) -> (usize, Vec<(u32, u32)>, Vec<f64>) {
    let n = n_nodes + n_src;
    let (mut e, mut v) = (vec![], vec![]);
    let mut add = |i: usize, j: usize, x: f64| {
        e.push((i as u32, j as u32));
        v.push(x);
    };
    for i in 0..n_nodes {
        add(i, i, 1e-9);
        for _ in 0..2 {
            let j = (r.next() % n_nodes as u64) as usize;
            let g = 10f64.powf(-9.0 + 9.0 * r.unit());
            add(i, i, g);
            if j != i {
                add(j, j, g);
                add(i, j, -g * (1.0 + r.unit()));
                add(j, i, -g);
            }
        }
    }
    for s in 0..n_src {
        // Each source drives its own node, so they cannot conflict.
        add(n_nodes + s, s, 1.0);
        add(s, n_nodes + s, 1.0);
    }
    (n, e, v)
}

fn accumulate<T: Scalar>(nnz: usize, slot: &[u32], v: &[T]) -> Vec<T> {
    let mut a = vec![T::ZERO; nnz];
    for (k, &s) in slot.iter().enumerate() {
        a[s as usize] = a[s as usize] + v[k];
    }
    a
}

/// Largest residual of an equation, each relative to the sum of the magnitudes of the
/// terms in that equation. Any other measure would let a small unknown be wrong.
fn backward_error<T: Scalar>(p: &Pattern, a: &[T], x: &[T], b: &[T], transpose: bool) -> f64 {
    let mut r: Vec<T> = b.to_vec();
    let mut size: Vec<f64> = b.iter().map(|b| b.magnitude()).collect();
    for c in 0..p.n() {
        for k in p.col(c) {
            let row = p.row_idx()[k] as usize;
            let (i, j) = if transpose { (c, row) } else { (row, c) };
            r[i] = r[i] - a[k] * x[j];
            size[i] += a[k].magnitude() * x[j].magnitude();
        }
    }
    let worse = |m: f64, x: f64| if m.is_nan() || x <= m { m } else { x };
    r.iter().zip(size).map(|(r, size)| r.magnitude() / size.max(f64::MIN_POSITIVE)).fold(0.0, worse)
}

fn run<T: Scalar>(make: impl Fn(f64, &mut Rng) -> T) {
    let mut r = Rng(0x9e3779b97f4a7c15);
    for trial in 0..60 {
        let (n, e, v) = circuit_like(3 + trial * 2, 1 + trial / 6, &mut r);
        let (p, slot) = Pattern::from_entries(n, &e);
        let v: Vec<T> = v.iter().map(|&x| make(x, &mut r)).collect();
        let a = accumulate(p.nnz(), &slot, &v);
        let sym = Arc::new(Symbolic::analyze(&p, None, &Settings::default()).unwrap());
        let mut lu = Lu::<T>::new(sym);
        lu.factor(&a).unwrap();
        for pass in 0..3 {
            // Later passes nudge the values and reuse the pivots.
            let a2: Vec<T> = if pass == 0 {
                a.clone()
            } else {
                a.iter().map(|&x| x * make(1.0 + 0.2 * r.unit(), &mut r)).collect()
            };
            if pass > 0 {
                lu.refactor(&a2).unwrap();
            }
            let b: Vec<T> = (0..n).map(|_| make(r.unit() - 0.5, &mut r)).collect();
            let mut x = b.clone();
            lu.solve(&mut x);
            let err = backward_error(&p, &a2, &x, &b, false);
            assert!(err < 1e-13, "trial {trial} pass {pass}: backward error {err:e}");
            let mut y = b.clone();
            lu.solve_transpose(&mut y);
            let err = backward_error(&p, &a2, &y, &b, true);
            assert!(err < 1e-13, "trial {trial} pass {pass}: transpose backward error {err:e}");
        }
    }
}

#[test]
fn solves_real_circuit_like_systems() {
    run::<f64>(|x, _| x);
}

#[test]
fn solves_complex_circuit_like_systems() {
    run::<C64>(|x, r| C64::new(x, 0.3 * x * r.unit()));
}

#[test]
fn repeated_entries_share_a_slot() {
    let (p, slot) = Pattern::from_entries(2, &[(1, 0), (0, 0), (1, 0), (1, 1)]);
    assert_eq!(p.nnz(), 3);
    assert_eq!(slot, vec![1, 0, 1, 2]);
    assert_eq!(p.row_idx(), &[0, 1, 1]);
}

#[test]
fn a_singular_matrix_is_reported() {
    let (p, _) = Pattern::from_entries(2, &[(0, 0), (0, 1), (1, 0), (1, 1)]);
    let sym = Arc::new(Symbolic::analyze(&p, None, &Settings::default()).unwrap());
    let mut lu = Lu::<f64>::new(sym);
    assert!(matches!(lu.factor(&[1.0, 2.0, 2.0, 4.0]), Err(Error::Singular { .. })));
    // The solver recovers once the values make sense again.
    lu.factor(&[1.0, 2.0, 3.0, 4.0]).unwrap();
    let mut b = [5.0, 7.0];
    lu.solve(&mut b);
    assert!((b[0] - 0.5).abs() < 1e-14 && (b[1] - 1.5).abs() < 1e-14);
}

#[test]
fn values_that_are_not_numbers_are_located() {
    let (p, _) = Pattern::from_entries(2, &[(0, 0), (0, 1), (1, 0), (1, 1)]);
    let sym = Arc::new(Symbolic::analyze(&p, None, &Settings::default()).unwrap());
    let mut lu = Lu::<f64>::new(sym);
    lu.factor(&[1.0, 2.0, 3.0, 4.0]).unwrap();
    for bad in [f64::NAN, f64::INFINITY] {
        assert_eq!(lu.refactor(&[1.0, 2.0, bad, 4.0]), Err(Error::NotFinite { row: 0, col: 1 }));
        assert_eq!(lu.factor(&[1.0, 2.0, bad, 4.0]), Err(Error::NotFinite { row: 0, col: 1 }));
    }
}

/// Values that ruin the old pivots: the solver must notice and still be right.
#[test]
fn refactor_survives_pivots_that_vanish() {
    let mut r = Rng(77);
    for _ in 0..200 {
        let n = 6;
        let e: Vec<(u32, u32)> = (0..n * n).map(|k| ((k % n) as u32, (k / n) as u32)).collect();
        let (p, _) = Pattern::from_entries(n, &e);
        let fresh = |r: &mut Rng| -> Vec<f64> {
            (0..n * n).map(|_| 10f64.powf(-12.0 * (r.unit() < 0.5) as i32 as f64) * (r.unit() - 0.5)).collect()
        };
        let mut lu = Lu::<f64>::new(Arc::new(Symbolic::analyze(&p, None, &Settings::default()).unwrap()));
        let (a, a2) = (fresh(&mut r), fresh(&mut r));
        if lu.factor(&a).is_err() || lu.refactor(&a2).is_err() {
            continue;
        }
        let b: Vec<f64> = (0..n).map(|_| r.unit() - 0.5).collect();
        let mut x = b.clone();
        lu.solve(&mut x);
        let error = backward_error(&p, &a2, &x, &b, false);
        assert!(error < 1e-13, "backward error {error:e}");
    }
}
