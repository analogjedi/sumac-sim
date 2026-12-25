/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The promise about the accuracy of solutions, on matrices made to break it.
//!
//! Every solution either has a backward error within [`Lu::LIMIT`], measured here
//! with twice the usual number of digits, or is refused with the number of the
//! equation it violates most. That must hold however rows and columns are scaled, and
//! after `refactor` as after `factor`.

mod support;

use sumac_num::C64;
use sumac_sparse::{Accuracy, Error, Lu, Pattern, Refactored, Settings, Symbolic, Work};
use std::sync::Arc;
use support::{backward_error, Number, Rng};

/// The checker computes the error with more digits than the solver.
const LIMIT: f64 = 1.01 * Lu::<f64>::LIMIT;

fn assemble<T: Number>(n: usize, stamps: &[(usize, usize, f64)]) -> (Pattern, Vec<T>) {
    let at: Vec<(u32, u32)> = stamps.iter().map(|&(i, j, _)| (i as u32, j as u32)).collect();
    let (p, slot) = Pattern::from_entries(n, &at);
    let mut a = vec![T::ZERO; p.nnz()];
    slot.iter().zip(stamps).for_each(|(&s, &(_, _, v))| a[s as usize] = a[s as usize] + T::from_real(v));
    (p, a)
}

fn conductance(stamps: &mut Vec<(usize, usize, f64)>, i: usize, j: usize, g: f64) {
    stamps.extend([(i, i, g), (j, j, g), (i, j, -g), (j, i, -g)]);
}

/// Resistors between the nodes of a grid, some transconductances, and a few voltage
/// sources to ground. All conductances are of similar size.
fn grid(side: usize, r: &mut Rng) -> Vec<(usize, usize, f64)> {
    let nodes = side * side;
    let mut stamps = vec![];
    for i in 0..nodes {
        stamps.push((i, i, 0.1));
        if i % side + 1 < side {
            conductance(&mut stamps, i, i + 1, r.decades(-0.5, 0.5));
        }
        if i + side < nodes {
            conductance(&mut stamps, i, i + side, r.decades(-0.5, 0.5));
        }
        if i % 5 == 0 {
            stamps.push((i, (i * 7 + 3) % nodes, 0.05));
        }
    }
    for k in 0..side {
        let node = k * side + k;
        stamps.extend([(node, nodes + k, 1.0), (nodes + k, node, 1.0)]);
    }
    stamps
}

fn lu_for<T: Number>(p: &Pattern, sample: Option<&[T]>) -> Lu<T> {
    let sample: Option<Vec<f64>> = sample.map(|a| a.iter().map(|a| a.magnitude()).collect());
    Lu::new(Arc::new(Symbolic::analyze(p, sample.as_deref(), &Settings::default()).unwrap()))
}

fn product<T: Number>(p: &Pattern, a: &[T], x: &[T], transpose: bool) -> Vec<T> {
    let mut b = vec![T::ZERO; p.n()];
    for c in 0..p.n() {
        for e in p.col(c) {
            let r = p.row_idx()[e] as usize;
            let (i, j) = if transpose { (c, r) } else { (r, c) };
            b[i] = b[i] + a[e] * x[j];
        }
    }
    b
}

/// Rows, columns or both multiplied by factors between 1e-30 and 1e30. The solution
/// is known, and every unknown must come out right by itself, however small.
fn graded<T: Number>(unit: T) {
    let mut r = Rng(0x9aded);
    for trial in 0..60 {
        let (p, plain) = assemble::<T>(15 * 15 + 15, &grid(15, &mut r));
        let n = p.n();
        let plain: Vec<T> = plain.iter().map(|&a| a * unit).collect();
        for (rows, cols) in [(true, false), (false, true), (true, true)] {
            let factors = |on: bool, r: &mut Rng| -> Vec<f64> { (0..n).map(|_| if on { r.decades(-30.0, 30.0) } else { 1.0 }).collect() };
            let mut lu: Option<Lu<T>> = None;
            // With and without a refactorisation from a differently scaled matrix.
            for pass in 0..3 {
                let (row, col) = (factors(rows, &mut r), factors(cols, &mut r));
                let mut a = plain.clone();
                for c in 0..n {
                    p.col(c).for_each(|e| a[e] = a[e].times(row[p.row_idx()[e] as usize]).times(col[c]));
                }
                let lu = lu.get_or_insert_with(|| lu_for(&p, (trial % 2 == 0).then_some(&a[..])));
                lu.refactor(&a).unwrap();
                for transpose in [false, true] {
                    let scale = if transpose { &row } else { &col };
                    let exact: Vec<T> = (0..n).map(|i| T::from_real((1.0 + r.unit()) / scale[i])).collect();
                    let b = product(&p, &a, &exact, transpose);
                    let mut x = b.clone();
                    let accuracy = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) };
                    let what = format!("trial {trial}, pass {pass}, rows {rows}, columns {cols}, transpose {transpose}");
                    assert_eq!(accuracy, Accuracy::Good, "{what}");
                    let error = backward_error(&p, &a, &x, &b, transpose);
                    assert!(error <= LIMIT, "{what}: {error:e}");
                    for i in 0..n {
                        let off = (x[i] - exact[i]).magnitude() / exact[i].magnitude();
                        assert!(off < 1e-9, "{what}: unknown {i} is off by {off:e}");
                    }
                }
            }
        }
    }
}

#[test]
fn graded_rows_and_columns() {
    graded(1.0);
}

#[test]
fn complex_graded_rows_and_columns() {
    graded(C64::new(0.6, 0.8));
}

/// Two nodes joined by a large conductance, which hardly anything holds to the rest
/// of a harmless circuit. The equations of these two nodes lose nearly all digits of
/// what does.
#[test]
fn a_nearly_singular_block_in_a_harmless_circuit() {
    let mut r = Rng(0xb10c);
    for leak in [1e-3, 1e-6, 1e-9, 1e-12, 1e-15, 1e-18] {
        for trial in 0..20 {
            let mut stamps = grid(12, &mut r);
            let n = 12 * 12 + 12;
            conductance(&mut stamps, n, n + 1, 1.0);
            conductance(&mut stamps, n + 1, 5, leak);
            let (p, a) = assemble::<f64>(n + 2, &stamps);
            let mut lu = lu_for(&p, Some(&a));
            if let Err(e) = lu.factor(&a) {
                // What is left of the leak has been lost to rounding when the entries
                // were added up.
                assert!(leak < 1e-14 && matches!(e, Error::Singular { col } if col as usize >= n), "leak {leak:e}: {e:?}");
                continue;
            }
            let b: Vec<f64> = (0..n + 2).map(|_| r.unit() - 0.5).collect();
            let mut x = b.clone();
            match lu.solve(&mut x) {
                Accuracy::Good => assert!(backward_error(&p, &a, &x, &b, false) <= LIMIT),
                Accuracy::Poor { row, error } => panic!("leak {leak:e}, trial {trial}: row {row}, {error:e}"),
            }
        }
    }
}

/// A switch closes: one entry on the diagonal goes from 1e-12 to 1e6 and back. The
/// old pivots are tried, and solutions must be as good as with new ones.
#[test]
fn switches_between_refactorisations() {
    let mut r = Rng(0x5817c4);
    let mut reused = 0;
    for trial in 0..40 {
        let n = 12 * 12 + 12;
        let mut stamps = grid(12, &mut r);
        // Each switch is a node of its own, fed through a source of current that some
        // other node controls.
        for k in 0..4 {
            let at = n + k;
            stamps.extend([(at, at, 0.0), (at, 9 * k + 1, 1.0), (9 * k + 2, at, 1.0), (at, 9 * k + 2, 0.5)]);
        }
        let (p, base) = assemble::<f64>(n + 4, &stamps);
        let switch = |k: usize| p.col(n + k).find(|&e| p.row_idx()[e] as usize == n + k).unwrap();
        let mut a = base.clone();
        (0..4).for_each(|k| a[switch(k)] = 1e-12);
        let mut lu = lu_for(&p, (trial % 2 == 0).then_some(&a[..]));
        lu.factor(&a).unwrap();
        for step in 0..50 {
            let k = (r.unit() * 4.0) as usize;
            a[switch(k)] = if a[switch(k)] < 1.0 { 1e6 } else { 1e-12 };
            reused += (lu.refactor(&a).unwrap() == Refactored::Reused) as usize;
            let b: Vec<f64> = (0..n + 4).map(|_| r.unit() - 0.5).collect();
            for transpose in [false, true] {
                let mut x = b.clone();
                let accuracy = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) };
                assert_eq!(accuracy, Accuracy::Good, "trial {trial}, step {step}");
                assert!(backward_error(&p, &a, &x, &b, transpose) <= LIMIT);
            }
        }
    }
    assert!(reused > 500, "the old pivots were kept only {reused} times");
}

/// Rows and columns shrink from one refactorisation to the next, by up to sixty
/// orders of magnitude each time and never the same for two of them. The factors that
/// scaled the first matrix turn some entries of a later one into numbers too small to
/// keep their digits, or into nothing, while its other entries and its pivots look
/// sound. Solutions must still be good in the numbers that were given.
#[test]
fn rows_and_columns_shrink_between_refactorisations() {
    let mut r = Rng(0x5ca1e);
    let mut reused = 0;
    for trial in 0..30 {
        let (p, plain) = assemble::<f64>(6 * 6 + 6, &grid(6, &mut r));
        let n = p.n();
        let mut row: Vec<f64> = (0..n).map(|_| r.decades(140.0, 150.0)).collect();
        let mut col: Vec<f64> = (0..n).map(|_| r.decades(140.0, 150.0)).collect();
        let mut lu = lu_for::<f64>(&p, None);
        for pass in 0..5 {
            let mut a = plain.clone();
            for c in 0..n {
                p.col(c).for_each(|e| a[e] = a[e] * row[p.row_idx()[e] as usize] * col[c]);
            }
            reused += (lu.refactor(&a).unwrap() == Refactored::Reused) as usize;
            for transpose in [false, true] {
                let scale = if transpose { &row } else { &col };
                let exact: Vec<f64> = (0..n).map(|i| (1.0 + r.unit()) / scale[i]).collect();
                let b = product(&p, &a, &exact, transpose);
                let mut x = b.clone();
                let accuracy = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) };
                let what = format!("trial {trial}, pass {pass}, transpose {transpose}");
                assert_eq!(accuracy, Accuracy::Good, "{what}");
                let error = backward_error(&p, &a, &x, &b, transpose);
                assert!(error <= LIMIT, "{what}: {error:e}");
                for i in 0..n {
                    let off = (x[i] - exact[i]).abs() / exact[i].abs();
                    assert!(off < 1e-9, "{what}: unknown {i} is off by {off:e}");
                }
            }
            row.iter_mut().chain(&mut col).for_each(|f| *f *= r.decades(-60.0, 0.0));
        }
    }
    // Where nothing is lost, the old factors for rows and columns and the old pivots
    // are still used.
    assert!(reused > 5, "the old pivots were kept only {reused} times");
}

/// The column factors come from the matrix that the analysis saw, or the first one
/// factored. Here the next matrix has quite different units: fitted with the old
/// column factors, the entry that joins its first two unknowns would be scaled to
/// nothing, and the first unknown would be wrong by a fifth without a word.
#[test]
fn column_factors_of_another_matrix_do_not_lose_entries() {
    let at = [(0, 2), (1, 0), (1, 1), (2, 1)];
    let stamps = |values: [f64; 4]| -> Vec<(usize, usize, f64)> { at.iter().zip(values).map(|(&(i, j), v)| (i, j, v)).collect() };
    let (p, first) = assemble::<f64>(3, &stamps([1.890e-24, 3.713e-119, 1.204e-79, -2.170e148]));
    let [a02, a10, a11, a21] = [5.627e52, 1.616e-75, 2.339e-189, -1.926e37];
    let (_, a) = assemble::<f64>(3, &stamps([a02, a10, a11, a21]));
    let b = [-5.288e63, -2.614e-124, -5.560e101];
    // Each equation has one unknown that the others do not determine.
    let (x2, x1) = (b[0] / a02, b[2] / a21);
    let exact = [(b[1] - a11 * x1) / a10, x1, x2];
    for sample in [None, Some(&first[..])] {
        let mut lu = lu_for(&p, sample);
        lu.factor(&first).unwrap();
        for fresh in [true, false] {
            if fresh {
                lu.factor(&a).unwrap();
            } else {
                assert_eq!(lu.refactor(&a), Ok(Refactored::Reused));
            }
            let mut x = b;
            assert_eq!(lu.solve(&mut x), Accuracy::Good);
            assert!(backward_error(&p, &a, &x, &b, false) <= LIMIT, "{x:?}");
            assert!((0..3).all(|i| (x[i] - exact[i]).abs() < 1e-12 * exact[i].abs()), "{x:?} instead of {exact:?}");
        }
    }
}

/// The first two unknowns are zero, and the last equation holds no others. Computed,
/// they are rounding errors of some 1e-19, which no correction makes fit that equation
/// to 14 digits of themselves. That is no reason to refuse a system as healthy as
/// this.
#[test]
fn an_equation_of_unknowns_that_are_zero() {
    let stamps = [(0, 0, -7.0), (0, 1, -8.0), (0, 2, 9.0), (1, 0, -2.0), (1, 1, 5.0), (1, 2, -7.0), (2, 0, 1.0), (2, 1, 4.0)];
    let (p, a) = assemble::<f64>(3, &stamps);
    let exact = [0.0, 0.0, 1.0];
    for sample in [None, Some(&a[..])] {
        for transpose in [false, true] {
            let mut lu = lu_for(&p, sample);
            lu.factor(&a).unwrap();
            let b = product(&p, &a, &exact, transpose);
            assert_eq!(b[2], 0.0);
            let mut x = b.clone();
            let accuracy = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) };
            assert_eq!(accuracy, Accuracy::Good, "transpose {transpose}: {x:?}");
            assert!(backward_error(&p, &a, &x, &b, transpose) <= LIMIT, "{x:?}");
            assert!((0..3).all(|i| (x[i] - exact[i]).abs() < 1e-15), "{x:?}");
            assert_eq!(lu.corrections().renewed, 0);
        }
    }
}

/// The same two unknowns, and a chain of unknowns that each copy the one before:
/// all of them are zero, and all are computed as rounding errors that fit each other
/// except in one equation. Setting them to zero must not take a round for every link
/// of the chain, or a new factorisation when the chain is long.
#[test]
fn unknowns_that_are_zero_and_feed_a_chain() {
    for length in [3, 12, 40, 500] {
        let mut stamps = vec![(0, 0, -7.0), (0, 1, -8.0), (0, 2, 9.0), (1, 0, -2.0), (1, 1, 5.0), (1, 2, -7.0), (2, 0, 1.0), (2, 1, 4.0)];
        let mut r = Rng(length as u64);
        let mut before = 0;
        for link in r.shuffled(length) {
            let link = 3 + link as usize;
            stamps.extend([(link, link, 1.0), (link, before, -1.0)]);
            before = link;
        }
        let (p, a) = assemble::<f64>(3 + length, &stamps);
        let mut exact = vec![0.0; p.n()];
        exact[2] = 1.0;
        for transpose in [false, true] {
            let mut lu = lu_for::<f64>(&p, None);
            lu.factor(&a).unwrap();
            let b = product(&p, &a, &exact, transpose);
            let mut x = b.clone();
            let accuracy = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) };
            assert_eq!(accuracy, Accuracy::Good, "{length} links, transpose {transpose}");
            assert!(backward_error(&p, &a, &x, &b, transpose) <= LIMIT);
            assert!(x.iter().zip(&exact).all(|(x, exact)| (x - exact).abs() < 1e-15));
            assert_eq!(lu.corrections().renewed, 0, "{length} links, transpose {transpose}");
        }
    }
}

/// A right-hand side multiplied by a power of two has the solution multiplied by it,
/// bit for bit, with the same verdict and the same corrections: the check goes by
/// the size of what is missing from an equation relative to its terms, not by how
/// large the numbers are. That ends only where the numbers do, as the contract says:
/// below 2^-960 after scaling, where the smallest numbers are allowed for, and
/// beyond the largest number. The factors here stay far from both, for systems that
/// need a correction and for systems that do not.
#[test]
fn the_size_of_the_right_hand_side_does_not_matter() {
    let zeros = vec![(0, 0, -7.0), (0, 1, -8.0), (0, 2, 9.0), (1, 0, -2.0), (1, 1, 5.0), (1, 2, -7.0), (2, 0, 1.0), (2, 1, 4.0)];
    let mut systems = vec![(3, zeros, vec![9.0, -7.0, 0.0])];
    let mut r = Rng(0x51de);
    for _ in 0..20 {
        let n = 4 * 4 + 4;
        let (row, col): (Vec<f64>, Vec<f64>) = (0..n).map(|_| (r.decades(-30.0, 30.0), r.decades(-30.0, 30.0))).unzip();
        let mut stamps = grid(4, &mut r);
        stamps.iter_mut().for_each(|(i, j, g)| *g *= row[*i] * col[*j]);
        systems.push((n, stamps, row.iter().map(|row| (r.unit() - 0.5) * row).collect()));
    }
    let mut corrected = 0;
    for (number, (n, stamps, b)) in systems.iter().enumerate() {
        let (p, a) = assemble::<f64>(*n, stamps);
        for transpose in [false, true] {
            let solve = |b: &[f64]| {
                let mut lu = lu_for::<f64>(&p, None);
                lu.factor(&a).unwrap();
                let mut x = b.to_vec();
                let accuracy = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) };
                (accuracy, lu.corrections(), x)
            };
            let (accuracy, corrections, plain) = solve(b);
            assert_eq!(accuracy, Accuracy::Good, "system {number}, transpose {transpose}");
            assert!(backward_error(&p, &a, &plain, b, transpose) <= LIMIT);
            corrected += corrections.refined;
            for power in [-600, -150, 150, 600] {
                let factor = 2f64.powi(power);
                let scaled: Vec<f64> = b.iter().map(|b| b * factor).collect();
                let what = format!("system {number}, transpose {transpose}, right-hand side times 2^{power}");
                let (other, others, x) = solve(&scaled);
                assert_eq!((other, others), (accuracy, corrections), "{what}");
                assert!(x.iter().zip(&plain).all(|(x, plain)| *x == plain * factor), "{what}");
            }
        }
    }
    assert!(corrected > 0);
}

/// Matrices of small whole numbers with solutions of whole numbers, most of them
/// zero, as in a circuit of which only a part is excited. All diagonal entries are
/// there, as in the matrices of the engine.
fn solutions_with_zeros<T: Number>(seed: u64, whole: impl Fn(&mut Rng) -> T) {
    let mut r = Rng(seed);
    let (mut solved, mut settled) = (0, 0);
    for trial in 0..400 {
        let n = 3 + r.below(8);
        let mut stamps: Vec<(usize, usize, f64)> = (0..n).map(|i| (i, i, 0.0)).collect();
        for i in 0..n {
            for _ in 0..1 + r.below(3) {
                stamps.push((i, r.below(n), 0.0));
            }
        }
        let (p, _) = assemble::<T>(n, &stamps);
        let a: Vec<T> = (0..p.nnz()).map(|_| whole(&mut r)).collect();
        let mut lu = lu_for(&p, r.chance(0.5).then_some(&a[..]));
        if lu.factor(&a).is_err() || support::is_nearly_singular(&p, &a) {
            continue;
        }
        for transpose in [false, true] {
            let mut exact: Vec<T> = (0..n).map(|_| if r.chance(0.6) { T::ZERO } else { whole(&mut r) }).collect();
            exact[r.below(n)] = T::from_real(1.0);
            let b = product(&p, &a, &exact, transpose);
            let mut x = b.clone();
            let before = lu.corrections();
            let accuracy = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) };
            assert_eq!(accuracy, Accuracy::Good, "trial {trial}, transpose {transpose}, {n} unknowns");
            assert!(backward_error(&p, &a, &x, &b, transpose) <= LIMIT, "trial {trial}");
            // Nothing of this takes a new factorisation.
            assert_eq!(lu.corrections().renewed, before.renewed, "trial {trial}");
            solved += 1;
            settled += (lu.corrections().refined - before.refined) as usize;
        }
    }
    assert!(solved > 500, "only {solved} systems were solved");
    assert!(settled > 0, "no solution needed any help");
}

#[test]
fn solutions_that_are_mostly_zero() {
    let digit = |r: &mut Rng| (1 + r.below(9)) as f64 * if r.chance(0.5) { -1.0 } else { 1.0 };
    solutions_with_zeros::<f64>(0x2e80, digit);
    solutions_with_zeros::<C64>(0x2e81, |r| C64::new(digit(r), digit(r)));
}

/// Networks of resistors over twelve decades, every other one with transconductances,
/// and right-hand sides for which one unknown is 1 and all others are zero. What a
/// first solution leaves of those is too large to be taken for zero, and what a
/// correction leaves is small enough. But the correction makes the equations that
/// hold nothing else look worse, so it used to be undone: 28 of these 400 solutions
/// were refused, and 68 factorisations from scratch were made that could not help.
#[test]
fn a_correction_that_looks_worse_is_not_thrown_away() {
    let mut r = Rng(0x5e771e);
    let n = 60;
    for trial in 0..100 {
        let mut stamps = vec![(0, 0, r.decades(-6.0, 6.0))];
        for i in 1..n {
            conductance(&mut stamps, i, r.below(i), r.decades(-6.0, 6.0));
            if r.below(4) == 0 {
                stamps.push((i, i, r.decades(-6.0, 6.0)));
            }
        }
        for _ in 0..n / 2 {
            let (i, j) = (r.below(n), r.below(n));
            if i != j {
                conductance(&mut stamps, i, j, r.decades(-6.0, 6.0));
            }
        }
        if trial % 2 == 1 {
            for _ in 0..n / 4 {
                stamps.push((r.below(n), r.below(n), r.decades(-6.0, 6.0)));
            }
        }
        let (p, a) = assemble::<f64>(n, &stamps);
        let mut lu = lu_for::<f64>(&p, None);
        lu.factor(&a).unwrap();
        for k in 0..4 {
            let transpose = k % 2 == 1;
            let mut exact = vec![0.0; n];
            exact[r.below(n)] = 1.0;
            let b = product(&p, &a, &exact, transpose);
            let mut x = b.clone();
            let accuracy = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) };
            assert_eq!(accuracy, Accuracy::Good, "trial {trial}, transpose {transpose}");
            assert!(backward_error(&p, &a, &x, &b, transpose) <= LIMIT, "trial {trial}, transpose {transpose}");
        }
        assert_eq!(lu.work().poor, 0, "trial {trial}");
    }
}

/// Factors of rows and columns up to 2^500 each. With the first pivots one more
/// correction makes the scaled solution good, but some unknowns are infinite once the
/// scaling is taken back. Other pivots give finite ones, and must still be tried.
#[test]
fn a_correction_that_leaves_the_range_does_not_stop_the_search() {
    let stamps = [
        (0, 0, 1e11),
        (1, 1, -2e-145),
        (1, 4, 4.9e-296),
        (2, 1, 6.769e-277),
        (2, 2, 1.14e-267),
        (3, 0, -4e155),
        (3, 1, 110446.88),
        (3, 2, -0.016),
        (4, 1, 0.5),
        (4, 3, -40960.0),
        (5, 4, 1.9675844708239892e-7),
        (5, 5, -4.715241207685386e141),
    ];
    let b = [0.0, 2.4e-7, 1e-267, -0.03, 0.0006447772410623098, -1.545184088366728e145];
    let (p, a) = assemble::<f64>(6, &stamps);
    let mut lu = lu_for::<f64>(&p, None);
    lu.factor(&a).unwrap();
    let mut x = b.to_vec();
    assert_eq!(lu.solve_transpose(&mut x), Accuracy::Good);
    assert!(x.iter().all(|x| x.is_finite()), "{x:?}");
    assert!(backward_error(&p, &a, &x, &b, true) <= LIMIT);
    assert_eq!((lu.work().poor, lu.work().refused), (1, 0));
}

/// With the check of the pivots turned off, only the look at the solution can notice
/// that they are useless. It must, and must choose others and count that.
#[test]
fn useless_old_pivots_are_noticed_and_counted() {
    let mut r = Rng(0x01d);
    let n = 8;
    let at: Vec<(u32, u32)> = (0..n * n).map(|k| ((k % n) as u32, (k / n) as u32)).collect();
    let (p, _) = Pattern::from_entries(n, &at);
    let settings = Settings { repivot_tol: 0.0, ..Settings::default() };
    let symbolic = Arc::new(Symbolic::analyze(&p, None, &settings).unwrap());
    let (mut wrong, mut renewed) = (0, 0);
    for trial in 0..200 {
        let with_diagonal = |d: f64, r: &mut Rng| -> Vec<f64> { at.iter().map(|&(i, j)| if i == j { d } else { r.unit() }).collect() };
        let mut lu = Lu::new(symbolic.clone());
        lu.factor(&with_diagonal(10.0, &mut r)).unwrap();
        // The pivots, all on the diagonal, nearly vanish.
        let a = with_diagonal(r.decades(-17.0, -8.0), &mut r);
        if lu.refactor(&a).unwrap() == Refactored::Repivoted {
            continue;
        }
        let b: Vec<f64> = (0..n).map(|_| r.unit() - 0.5).collect();
        let mut unchecked = b.clone();
        lu.solve_unchecked(&mut unchecked);
        wrong += (backward_error(&p, &a, &unchecked, &b, false) > 1e-3) as usize;
        for again in [false, true] {
            let before = lu.corrections();
            let mut x = b.clone();
            assert_eq!(lu.solve(&mut x), Accuracy::Good, "trial {trial}");
            assert!(backward_error(&p, &a, &x, &b, false) <= LIMIT, "trial {trial}");
            let more = lu.corrections().renewed - before.renewed;
            // The new factors stay.
            assert!(more <= !again as u64, "trial {trial}: {more}");
            renewed += more;
        }
    }
    assert!(wrong > 30 && renewed > 30, "{wrong} were wrong, {renewed} factored anew");
}

/// Without a solution, the answer is an error or a refusal, never numbers. Each of the
/// three ways to be singular has its own answer.
#[test]
fn matrices_without_a_solution() {
    // No assignment of rows to columns.
    let (p, _) = Pattern::from_entries(3, &[(0, 0), (1, 0), (2, 0), (0, 1), (0, 2)]);
    assert!(matches!(Symbolic::analyze(&p, None, &Settings::default()), Err(Error::StructurallySingular { .. })));
    // Two nodes joined to each other but not to ground, exactly.
    let mut stamps = vec![(0, 0, 1.0)];
    conductance(&mut stamps, 1, 2, 0.25);
    let (p, a) = assemble::<f64>(3, &stamps);
    let mut lu = lu_for(&p, Some(&a));
    assert!(matches!(lu.factor(&a), Err(Error::Singular { col: 1 | 2 })));
    // The next number above singular has a solution, and it is found.
    let mut nearly = a.clone();
    let corner = p.nnz() - 1;
    nearly[corner] = f64::from_bits(a[corner].to_bits() + 1);
    lu.factor(&nearly).unwrap();
    let mut x = [1.0, 1.0, 0.0];
    assert_eq!(lu.solve(&mut x), Accuracy::Good);
    assert!(backward_error(&p, &nearly, &x, &[1.0, 1.0, 0.0], false) <= LIMIT && x[1] > 1e15);
}

/// A right-hand side that is not a number has no solution, whatever the pivots. It is
/// refused without factoring anything anew, and the factors are the same afterwards.
#[test]
fn a_right_hand_side_that_is_not_a_number_costs_no_factorisation() {
    let mut r = Rng(0xbad);
    let (p, a) = assemble::<f64>(8 * 8 + 8, &grid(8, &mut r));
    let n = p.n();
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for transpose in [false, true] {
            let mut lu = lu_for(&p, Some(&a));
            lu.factor(&a).unwrap();
            let before = (lu.corrections().renewed, lu.stats().operations);
            let mut x = vec![1.0; n];
            x[n / 2] = bad;
            let accuracy = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) };
            assert!(matches!(accuracy, Accuracy::Poor { .. }), "{bad}: {accuracy:?}");
            assert!(x.iter().any(|x| !x.is_finite()));
            assert_eq!((lu.corrections().renewed, lu.stats().operations), before, "{bad}, transpose {transpose}");
            let b = vec![1.0; n];
            x.copy_from_slice(&b);
            let accuracy = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) };
            assert_eq!(accuracy, Accuracy::Good);
            assert!(backward_error(&p, &a, &x, &b, transpose) <= LIMIT);
        }
    }
}

/// A solution that cannot be represented is refused, and cannot be mistaken for one.
#[test]
fn a_refused_solution_is_not_a_number() {
    let (p, _) = Pattern::from_entries(2, &[(0, 0), (1, 1)]);
    let mut lu = lu_for::<f64>(&p, None);
    lu.factor(&[1.0, 1e-200]).unwrap();
    let mut x = [1.0, 1e200];
    let accuracy = lu.solve(&mut x);
    assert!(x.iter().any(|x| !x.is_finite()), "{accuracy:?}, {x:?}");
}

/// The same for complex numbers, whose magnitude |re| + |im| can be beyond the largest
/// number while both parts are finite. Callers look at the parts, and the small-signal
/// analyses do not ask for the verdict: a refusal that left them finite would pass for a
/// solution. The last system has no solution at all, and what comes back for its first
/// three unknowns is arbitrary.
#[test]
fn a_refused_complex_solution_is_not_a_number() {
    let real = |v: f64| C64::new(v, 0.0);
    let large = C64::new(1e108, 1e108);
    let (one, _) = Pattern::from_entries(1, &[(0, 0)]);
    // Three equations that are singular but for the last digits of one entry, and a
    // fourth that has nothing to do with them.
    let block = [[0.0, 0.0, 3.0], [-1.0, 2.0, -1.0], [-2.0, 4.0, 1.0 + 4.0 * f64::EPSILON]];
    let mut at: Vec<(u32, u32)> = (0..9).map(|k| (k / 3, k % 3)).collect();
    at.push((3, 3));
    let (four, slot) = Pattern::from_entries(4, &at);
    let mut a = vec![C64::ZERO; four.nnz()];
    slot.iter().zip(block.iter().flatten().chain(&[1e-200])).for_each(|(&s, &v)| a[s as usize] = real(v));
    let cases: [(&Pattern, Vec<C64>, Vec<C64>); 3] = [
        // The unknown is 1e308 + 1e308 i.
        (&one, vec![real(1e-200)], vec![large]),
        // So is the right-hand side.
        (&one, vec![real(1.0)], vec![C64::new(1e308, 1e308)]),
        (&four, a, vec![real(1.0), real(-1.0), real(0.0), large]),
    ];
    for (case, (p, a, b)) in cases.iter().enumerate() {
        for transpose in [false, true] {
            let mut lu = lu_for::<C64>(p, None);
            lu.factor(a).unwrap();
            let mut x = b.clone();
            let accuracy = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) };
            assert!(matches!(accuracy, Accuracy::Poor { .. }), "case {case}, transpose {transpose}: {accuracy:?}, {x:?}");
            assert!(x.iter().any(|x| !(x.re.is_finite() && x.im.is_finite())), "case {case}, transpose {transpose}: {accuracy:?}, {x:?}");
        }
    }
}

/// An unknown beyond the largest number is not a solution, wherever it leaves the
/// range: here when the scaling of the solution is taken back.
#[test]
fn an_unknown_beyond_the_range_is_not_good() {
    let (p, a) = assemble::<f64>(2, &[(0, 0, 1.0), (1, 1, 1e-200)]);
    for large in [1e150, 1e200] {
        for transpose in [false, true] {
            let mut lu = lu_for::<f64>(&p, None);
            lu.factor(&a).unwrap();
            let mut x = [1.0, large];
            let accuracy = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) };
            assert!(matches!(accuracy, Accuracy::Poor { row: 1, error } if error.is_nan()), "{large:e}, transpose {transpose}: {accuracy:?}");
            assert!(!x[1].is_finite());
            assert_eq!(lu.corrections().renewed, 0);
        }
    }
}

/// The same for a matrix so small that its inverse is out of range, in whatever way the
/// solver tries to scale it.
#[test]
fn a_solution_out_of_range_is_refused_whole() {
    let tiny = f64::from_bits(1);
    let (p, a) = assemble::<f64>(2, &[(0, 0, 3.0 * tiny), (0, 1, tiny), (1, 0, 2.0 * tiny), (1, 1, 5.0 * tiny)]);
    for transpose in [false, true] {
        let mut lu = lu_for::<f64>(&p, None);
        lu.factor(&a).unwrap();
        let mut x = [1.0, 1.0];
        let accuracy = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) };
        assert!(matches!(accuracy, Accuracy::Poor { .. }), "transpose {transpose}: {accuracy:?}, {x:?}");
        assert!(x.iter().any(|x| !x.is_finite()));
    }
}

/// The terms of an equation can add up to more than the largest number although its
/// unknowns are within the range: here the second right-hand side and its unknown are
/// 1.5e308 each. Such an equation cannot be measured and is refused. The quick test of
/// all equations takes an infinite size for proof, so this must be seen before it.
#[test]
fn an_equation_beyond_the_range_is_not_good() {
    fn refused<T: Number>() {
        let (p, a) = assemble::<T>(2, &[(0, 0, 1.0), (1, 1, 1.0)]);
        for transpose in [false, true] {
            let mut lu = lu_for::<T>(&p, None);
            lu.factor(&a).unwrap();
            let mut x = [T::ONE, T::from_real(1.5e308)];
            let accuracy = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) };
            assert!(matches!(accuracy, Accuracy::Poor { row: 1, error } if error.is_nan()), "transpose {transpose}: {accuracy:?}");
            assert!(x[0] == T::ONE && !x[1].magnitude().is_finite());
            // A little less, and the equation can be measured.
            x = [T::ONE, T::from_real(0.5e308)];
            let accuracy = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) };
            assert_eq!(accuracy, Accuracy::Good, "transpose {transpose}");
            assert!(x == [T::ONE, T::from_real(0.5e308)]);
        }
    }
    refused::<f64>();
    refused::<C64>();
}

/// An equation with 256,000 terms that are each lost beside the largest, but add up to
/// 500 units of rounding of it. The substitution loses them, and so did a check that
/// added up the terms in pieces of 256.
#[test]
fn small_terms_of_a_long_equation_are_not_lost() {
    let n = 256_000;
    let small = (1.0 - 2f64.powi(-10)) * 2f64.powi(-49);
    let mut stamps: Vec<_> = (0..n).flat_map(|i| [(i, i, 1.0), (n, i, -small)]).collect();
    stamps.push((n, n, 4096.0));
    let turned: Vec<_> = stamps.iter().map(|&(i, j, a)| (j, i, a)).collect();
    let mut b = vec![1.0; n + 1];
    b[n] = 4096.0;
    for (stamps, transpose) in [(stamps, false), (turned, true)] {
        let (p, a) = assemble::<f64>(n + 1, &stamps);
        let mut lu = lu_for::<f64>(&p, None);
        lu.factor(&a).unwrap();
        let mut x = b.clone();
        let accuracy = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) };
        assert_eq!(accuracy, Accuracy::Good, "transpose {transpose}");
        let error = backward_error(&p, &a, &x, &b, transpose);
        assert!(error <= LIMIT, "transpose {transpose}: {error:e}");
    }
}

/// What is missing from an equation is measured against its terms, however small
/// they are. The exact solution of this system is (0, 0, 2^-960), and its third
/// equation holds only the unknowns that are zero. Unrefined, they come out as
/// rounding errors of about 1e-307, which miss that equation by all of its size; the
/// allowance of 1e-290 that the check had before let that pass as good.
#[test]
fn a_small_right_hand_side_is_checked_like_any_other() {
    let stamps = [(0, 0, -7.0), (0, 1, -8.0), (0, 2, 9.0), (1, 0, -2.0), (1, 1, 5.0), (1, 2, -7.0), (2, 0, 1.0), (2, 1, 4.0)];
    let (p, a) = assemble::<f64>(3, &stamps);
    let mut lu = lu_for::<f64>(&p, None);
    lu.factor(&a).unwrap();
    let small = 2f64.powi(-960);
    let mut x = [9.0 * small, -7.0 * small, 0.0];
    assert_eq!(lu.solve(&mut x), Accuracy::Good);
    assert_eq!(lu.corrections().refined, 1);
    assert_eq!(x[2], small);
    // A good solution may miss x0 + 4 x1 = 0 by 129 of the smallest numbers for each
    // unit of the scaled entries of that equation, which are a few units here. The
    // 2^14 smallest numbers allowed below are 2^-37 of what the unrefined solution misses.
    assert!((x[0] + 4.0 * x[1]).abs() <= 2f64.powi(-1060), "{:e}", x[0] + 4.0 * x[1]);
}

/// The second matrix is smaller than the one its scaling was made for, by up to seventy
/// orders of magnitude in its first equations. All they had to say was below 1e-290,
/// which used to count as nothing, and two unknowns were wrong by 11 % and 9 %.
#[test]
fn equations_that_have_shrunk_under_their_scaling_are_checked() {
    let at = [(0, 0), (0, 4), (1, 0), (1, 1), (1, 4), (2, 2), (3, 3), (4, 1), (4, 3)];
    let stamps = |values: [f64; 9]| -> Vec<(usize, usize, f64)> { at.iter().zip(values).map(|(&(i, j), v)| (i, j, v)).collect() };
    let (p, first) = assemble::<f64>(5, &stamps([8e-110, 8e-110, -2e92, -2e92, 2e91, 1e149, -2e-108, -2e-21, -6e-21]));
    let (_, a) = assemble::<f64>(5, &stamps([9e52, 7e52, -3e-143, -2e-143, 2e-144, 3e-48, -4e-135, -3e136, -7e136]));
    let b = [-2e52, -4e-144, 5e-48, -7e-135, -8e136];
    // Unknowns 2 and 3 have equations of their own, 1 follows from 3, and then two
    // equations are left for 0 and 4.
    let (x2, x3): (f64, f64) = (b[2] / 3e-48, b[3] / -4e-135);
    let x1 = (b[4] + 7e136 * x3) / -3e136;
    let (c0, c1) = (b[0] / 1e52, (b[1] + 2e-143 * x1) / 1e-143);
    let x4 = (c1 + 3.0 * c0 / 9.0) / (0.2 + 3.0 * 7.0 / 9.0);
    let exact = [(c0 - 7.0 * x4) / 9.0, x1, x2, x3, x4];
    for sample in [None, Some(&first[..])] {
        let mut lu = lu_for(&p, sample);
        lu.factor(&first).unwrap();
        lu.refactor(&a).unwrap();
        let mut x = b;
        assert_eq!(lu.solve(&mut x), Accuracy::Good);
        assert!(backward_error(&p, &a, &x, &b, false) <= LIMIT, "{x:?}");
        for i in 0..5 {
            assert!((x[i] - exact[i]).abs() < 1e-14 * exact[i].abs(), "{x:?} instead of {exact:?}");
        }
    }
}

/// Matrices as in `solutions_that_are_mostly_zero`, with right-hand sides that come
/// ever closer to the smallest number. Solutions are multiplied by a power of two
/// before they are measured, so that the measure loses nothing.
#[test]
fn solutions_near_the_smallest_number_are_as_good_as_others() {
    let mut r = Rng(0x71a7);
    let (mut solved, mut refined) = (0, 0);
    for trial in 0..400 {
        let n = 3 + r.below(8);
        let mut stamps: Vec<(usize, usize, f64)> = (0..n).map(|i| (i, i, 1.0 + r.below(9) as f64)).collect();
        for i in 0..n {
            for _ in 0..1 + r.below(3) {
                stamps.push((i, r.below(n), 1.0 + r.below(9) as f64));
            }
        }
        let (p, a) = assemble::<f64>(n, &stamps);
        let mut lu = lu_for::<f64>(&p, None);
        if lu.factor(&a).is_err() || support::is_nearly_singular(&p, &a) {
            continue;
        }
        for transpose in [false, true] {
            let exact: Vec<f64> = (0..n).map(|_| if r.chance(0.6) { 0.0 } else { r.unit() }).collect();
            let b = product(&p, &a, &exact, transpose);
            for power in [-900, -960, -1000] {
                let shrink = 2f64.powi(power);
                let what = format!("trial {trial}, transpose {transpose}, times 2^{power}");
                let mut x: Vec<f64> = b.iter().map(|b| b * shrink).collect();
                let small: Vec<f64> = x.iter().map(|b| b / shrink).collect();
                let accuracy = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) };
                assert_eq!(accuracy, Accuracy::Good, "{what}");
                x.iter_mut().for_each(|x| *x /= shrink);
                // The entries of a row add up to less than 2^10, so that no equation may
                // miss by more than this many of the smallest numbers.
                let floor = 130.0 * 1024.0 * f64::from_bits(1) / shrink;
                for i in 0..n {
                    let entry = |c: usize| p.col(c).map(move |e| (e, c));
                    let row = (0..n).flat_map(entry).filter_map(|(e, c)| {
                        let r = p.row_idx()[e] as usize;
                        let (at, of) = if transpose { (c, r) } else { (r, c) };
                        (at == i).then_some((a[e], x[of]))
                    });
                    let row: Vec<(f64, f64)> = row.collect();
                    let size = small[i].abs() + row.iter().map(|(a, x)| (a * x).abs()).sum::<f64>();
                    let missing = support::residual(small[i], &row);
                    assert!(missing <= LIMIT * size + floor, "{what}, equation {i}: {missing:e} of {size:e}");
                }
                solved += 1;
            }
        }
        refined += lu.corrections().refined;
    }
    assert!(solved > 1000 && refined > 10, "{solved} solved, {refined} refined");
}

/// Scaled as usual, the smallest entry of this matrix is rounded to nothing, and
/// the solution of what is left misses the first equation by a seventh of its size.
/// The exact solution is (0, 2^1000).
#[test]
fn an_entry_that_the_scaling_rounds_is_not_lost() {
    let tiny = f64::from_bits(1);
    let (p, a) = assemble::<f64>(2, &[(0, 0, 1.0), (0, 1, 3.0 * tiny), (1, 0, 2.0), (1, 1, 5.0)]);
    let mut lu = lu_for::<f64>(&p, None);
    lu.factor(&a).unwrap();
    let b = [3.0 * 2f64.powi(-74), 5.0 * 2f64.powi(1000)];
    let mut x = b;
    assert_eq!(lu.solve(&mut x), Accuracy::Good);
    assert_eq!(x[1], 2f64.powi(1000));
    // With that, what is missing from the first equation is -x0, and its size 2 b0 + |x0|.
    assert!(x[0].abs() <= LIMIT * (2.0 * b[0] + x[0].abs()), "{:e}", x[0]);
}

/// Pivots chosen for their size alone, in a factorisation from scratch that a poor
/// solution has called for, make every refactorisation cost more than the usual ones
/// would. They are kept until that has added up to 32 times the operations of a
/// refactorisation with the usual pivots, which is what choosing those again costs, and
/// not one refactorisation longer.
#[test]
fn pivots_of_a_rescue_are_given_up_once_they_have_cost_a_factorisation() {
    let mut r = Rng(0x91707);
    // A circuit, and beside it four unknowns of which two are too large to be
    // represented and one is their difference.
    let side = 8;
    let first = side * side + side;
    let mut stamps = grid(side, &mut r);
    let beside = [(0, 0), (1, 0), (2, 0), (1, 1), (3, 1), (2, 2), (3, 2), (3, 3)];
    let hopeless = [1e-300, -1e100, -1e100, 1.0, -1.0, 1.0, 1.0, 1.0];
    let healthy = [1.0, -1.0, -1.0, 1.0, -1.0, 1.0, 1.0, 1.0];
    let with = |stamps: &[(usize, usize, f64)], values: [f64; 8]| {
        let more = beside.iter().zip(values).map(|(&(i, j), v)| (first + i, first + j, v));
        assemble::<f64>(first + 4, &stamps.iter().copied().chain(more).collect::<Vec<_>>())
    };
    let (p, bad) = with(&stamps, hopeless);
    stamps.iter_mut().for_each(|s| s.2 *= 1.0 + 0.01 * r.unit());
    let (_, good) = with(&stamps, healthy);
    let usual = {
        let mut lu = lu_for(&p, Some(&good));
        lu.factor(&good).unwrap();
        lu.stats().operations
    };
    let mut lu = lu_for(&p, Some(&good));
    lu.factor(&bad).unwrap();
    let mut x = vec![1.0; p.n()];
    assert!(matches!(lu.solve(&mut x), Accuracy::Poor { .. }));
    assert!(lu.corrections().renewed > 0);
    assert!(lu.stats().operations > usual, "the pivots chosen for size cost no more");
    let dear = lu.stats().operations;
    // Each refactorisation with them costs `dear - usual` operations more than with the
    // usual pivots. Once that adds up to 32 times `usual`, the usual pivots are chosen again.
    let patience = (32.0 * usual / (dear - usual)).ceil() as usize;
    let mut took = 0;
    while lu.stats().operations != usual {
        assert_eq!(lu.stats().operations, dear);
        lu.refactor(&good).unwrap();
        took += 1;
        assert!(took <= patience, "still not the usual pivots after {took} refactorisations");
    }
    assert_eq!(took, patience);
    let b = vec![1.0; p.n()];
    x.copy_from_slice(&b);
    assert_eq!(lu.solve(&mut x), Accuracy::Good);
    assert!(backward_error(&p, &good, &x, &b, false) <= LIMIT);
}

/// Values that need a rescue come back again and again. Each time the usual pivots have
/// been tried in between, the pivots of the rescue are kept for longer: the number of
/// refactorisations until the next return more than doubles, so that the returns cannot
/// alternate with the rescues.
#[test]
fn returns_to_the_usual_pivots_come_ever_more_rarely() {
    let mut r = Rng(0x91707);
    let side = 8;
    let first = side * side + side;
    let mut stamps = grid(side, &mut r);
    let beside = [(0, 0), (1, 0), (2, 0), (1, 1), (3, 1), (2, 2), (3, 2), (3, 3)];
    let hopeless = [1e-300, -1e100, -1e100, 1.0, -1.0, 1.0, 1.0, 1.0];
    let healthy = [1.0, -1.0, -1.0, 1.0, -1.0, 1.0, 1.0, 1.0];
    let with = |stamps: &[(usize, usize, f64)], values: [f64; 8]| {
        let more = beside.iter().zip(values).map(|(&(i, j), v)| (first + i, first + j, v));
        assemble::<f64>(first + 4, &stamps.iter().copied().chain(more).collect::<Vec<_>>())
    };
    let (p, bad) = with(&stamps, hopeless);
    stamps.iter_mut().for_each(|s| s.2 *= 1.0 + 0.01 * r.unit());
    let (_, good) = with(&stamps, healthy);
    let usual = {
        let mut lu = lu_for(&p, Some(&good));
        lu.factor(&good).unwrap();
        lu.stats().operations
    };
    let mut lu = lu_for(&p, Some(&good));
    lu.factor(&bad).unwrap();
    let b = vec![1.0; p.n()];
    let mut x = b.clone();
    let mut wait = 1.0;
    let mut calls = 0;
    for round in 0..5 {
        x.copy_from_slice(&b);
        assert!(matches!(lu.solve(&mut x), Accuracy::Poor { .. }));
        let dear = lu.stats().operations;
        assert!(dear > usual);
        let patience = (32.0 * (usual + (wait - 1.0) * dear) / (dear - usual)).ceil() as usize;
        let mut took = 0;
        while lu.stats().operations != usual {
            assert_eq!(lu.stats().operations, dear);
            let how = lu.refactor(&good).unwrap();
            took += 1;
            assert!(took <= patience, "round {round}: still not the usual pivots after {took} refactorisations");
            assert_eq!(how == Refactored::Repivoted, lu.stats().operations == usual);
            x.copy_from_slice(&b);
            assert_eq!(lu.solve(&mut x), Accuracy::Good);
        }
        assert_eq!(took, patience);
        // Every return was needed, and the last one has lasted so far.
        calls += patience as u64;
        let work = lu.work();
        assert_eq!((work.returns, work.returns_kept, work.refused), (round + 1, 1, round + 1));
        assert_eq!((work.asked, work.poor), (1, lu.corrections().renewed));
        assert_eq!(work.reused + work.replaced + work.outgrown + work.worn + work.returns, calls);
        // The values that need a rescue again.
        lu.refactor(&bad).unwrap();
        calls += 1;
        wait *= 2.0;
    }
}

/// A return can fail at once, because the values of the moment have no pivots at all.
/// It is counted, the pivots of the rescue serve the next values, and the next attempt
/// waits twice as long, as after a return that did not last.
#[test]
fn a_return_that_fails_at_once_is_not_repeated_soon() {
    let mut r = Rng(0x91707);
    let side = 8;
    let first = side * side + side;
    let mut stamps = grid(side, &mut r);
    let beside = [(0, 0), (1, 0), (2, 0), (1, 1), (3, 1), (2, 2), (3, 2), (3, 3)];
    let hopeless = [1e-300, -1e100, -1e100, 1.0, -1.0, 1.0, 1.0, 1.0];
    let healthy = [1.0, -1.0, -1.0, 1.0, -1.0, 1.0, 1.0, 1.0];
    let with = |stamps: &[(usize, usize, f64)], values: [f64; 8]| {
        let more = beside.iter().zip(values).map(|(&(i, j), v)| (first + i, first + j, v));
        assemble::<f64>(first + 4, &stamps.iter().copied().chain(more).collect::<Vec<_>>())
    };
    let (p, bad) = with(&stamps, hopeless);
    stamps.iter_mut().for_each(|s| s.2 *= 1.0 + 0.01 * r.unit());
    let (_, good) = with(&stamps, healthy);
    let usual = {
        let mut lu = lu_for(&p, Some(&good));
        lu.factor(&good).unwrap();
        lu.stats().operations
    };
    let mut lu = lu_for(&p, Some(&good));
    lu.factor(&bad).unwrap();
    let b = vec![1.0; p.n()];
    let mut x = b.clone();
    assert!(matches!(lu.solve(&mut x), Accuracy::Poor { .. }));
    let dear = lu.stats().operations;
    assert!(dear > usual);
    // One refactorisation before the return is due.
    let patience = (32.0 * usual / (dear - usual)).ceil() as usize;
    for _ in 1..patience {
        assert_eq!(lu.refactor(&good).unwrap(), Refactored::Reused);
    }
    assert_eq!((lu.stats().operations, lu.work().returns), (dear, 0));
    // Now it is, and a matrix of zeros has no pivots, usual or other.
    assert!(matches!(lu.refactor(&vec![0.0; p.nnz()]), Err(Error::Singular { .. })));
    let work = lu.work();
    assert_eq!((work.returns, work.returns_kept, lu.stats().operations), (1, 0, dear));
    // The wait is twice what it was, counted from here.
    let patience = (32.0 * (usual + dear) / (dear - usual)).ceil() as usize;
    for call in 1..=patience {
        assert_eq!(lu.stats().operations, dear, "the usual pivots are back after {} refactorisations, not {patience}", call - 1);
        let how = lu.refactor(&good).unwrap();
        assert_eq!(how == Refactored::Repivoted, call == patience, "call {call} of {patience}");
        x.copy_from_slice(&b);
        assert_eq!(lu.solve(&mut x), Accuracy::Good);
    }
    let work = lu.work();
    assert_eq!((work.returns, work.returns_kept, lu.stats().operations), (2, 1, usual));
    assert!(backward_error(&p, &good, &x, &b, false) <= LIMIT);
}

/// A matrix whose elimination takes no operations costs the same with the pivots of a
/// rescue as with the usual ones: nothing. There is nothing to return for, and no wait
/// could keep such returns apart, because it is counted in operations.
#[test]
fn pivots_of_a_rescue_that_cost_nothing_are_kept() {
    let (p, a) = assemble::<f64>(3, &[(0, 0, 1.0), (1, 1, 1.0), (2, 2, 1.0)]);
    let mut lu = lu_for::<f64>(&p, None);
    lu.factor(&a).unwrap();
    assert_eq!(lu.stats().operations, 0.0);
    for round in 0..100 {
        // The terms of the first equation add up to more than the largest number, which
        // is refused after every way to factor the matrix has been tried.
        let mut x = [1.5e308, 1.0, 1.0];
        assert!(matches!(lu.solve(&mut x), Accuracy::Poor { row: 0, .. }), "round {round}");
        assert_eq!(lu.refactor(&a).unwrap(), Refactored::Reused, "round {round}");
        x = [1.0, 2.0, 3.0];
        assert_eq!(lu.solve(&mut x), Accuracy::Good, "round {round}");
        assert_eq!(x, [1.0, 2.0, 3.0]);
    }
    let work = lu.work();
    assert_eq!((work.returns, work.reused, work.refused), (0, 100, 100));
}

/// Every call is counted once, and every factorisation from scratch under its cause.
#[test]
fn the_work_is_counted() {
    let mut r = Rng(0xc0);
    let (p, a) = assemble::<f64>(8 * 8 + 8, &grid(8, &mut r));
    let b = vec![1.0; p.n()];
    let mut lu = lu_for(&p, Some(&a));
    assert_eq!(lu.work(), Work::default());
    // The first refactorisation has nothing to repeat.
    lu.refactor(&a).unwrap();
    lu.refactor(&a).unwrap();
    lu.factor(&a).unwrap();
    lu.solve(&mut b.clone());
    lu.solve_transpose(&mut b.clone());
    lu.solve_unchecked(&mut b.clone());
    assert_eq!(lu.work(), Work { asked: 2, reused: 1, solves: 2, ..Work::default() });
    // Values that are not numbers are not factored.
    assert!(lu.refactor(&vec![f64::NAN; p.nnz()]).is_err());
    assert_eq!(lu.work().from_scratch(), 2);
    // The old factors for rows and columns turn all of these into nothing.
    let small: Vec<f64> = a.iter().map(|a| a * 1e-300).collect();
    lu.refactor(&a.iter().map(|a| a * 1e8).collect::<Vec<_>>()).unwrap();
    lu.refactor(&small.iter().map(|a| a * 1e-8).collect::<Vec<_>>()).unwrap();
    assert_eq!(lu.work(), Work { asked: 2, reused: 2, outgrown: 1, solves: 2, ..Work::default() });
    // A right-hand side that is not a number.
    let mut x = b;
    x[3] = f64::INFINITY;
    lu.solve(&mut x);
    let work = lu.work();
    assert_eq!((work.solves, work.refused, work.poor), (3, 1, 0));
}
