/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Many sets of values in a row, as in a transient analysis.
mod support;

use sumac_num::C64;
use sumac_sparse::{Accuracy, Lu, Refactored, Settings, Symbolic};
use std::sync::Arc;
use support::{amplifier_ring, backward_error, inverter_chain, is_nearly_singular, random_circuit, worse, Circuit, Number, Rng};

fn right_hand_side<T: Number>(n: usize, r: &mut Rng) -> Vec<T> {
    (0..n).map(|_| T::from_parts(r.unit() - 0.5, r.unit() - 0.5)).collect()
}

/// Solve both ways and return the larger backward error. It is not a number if one
/// of the solutions is refused.
fn error_of<T: Number>(lu: &mut Lu<T>, a: &[T], r: &mut Rng) -> f64 {
    let p = lu.symbolic().pattern().clone();
    let b = right_hand_side(p.n(), r);
    let (mut x, mut y) = (b.clone(), b.clone());
    if lu.solve(&mut x) != Accuracy::Good || lu.solve_transpose(&mut y) != Accuracy::Good {
        return f64::NAN;
    }
    worse(backward_error(&p, a, &x, &b, false), backward_error(&p, a, &y, &b, true))
}

/// An edge runs through a chain of inverters while the step size changes by
/// several decades. The matrix is analysed only once, before the edge arrives.
#[test]
fn an_edge_runs_through_a_chain_of_inverters() {
    let mut r = Rng(3);
    for (stages, steps) in [(12, 1500), (150, 600), (1500, 60)] {
        let first = inverter_chain(stages, 1e-12, -5.0);
        let (p, slot) = first.pattern();
        let load = |step: f64, front: f64| inverter_chain(stages, step, front).load(&p, &slot, |s| s.value);
        let sample = load(1e-12, -5.0).iter().map(|v| v.abs()).collect::<Vec<_>>();
        let sym = Arc::new(Symbolic::analyze(&p, Some(&sample), &Settings::default()).unwrap());
        let mut lu = Lu::new(sym);
        let mut repivoted = 0;
        let mut step = 1e-12;
        for k in 0..steps {
            step = f64::clamp(step * r.decades(-0.3, 0.3), 1e-15, 1e-8);
            if k % 50 == 49 {
                step = r.decades(-15.0, -8.0);
            }
            let front = -5.0 + (stages + 10) as f64 * k as f64 / steps as f64;
            let a = load(step, front);
            repivoted += (lu.refactor(&a).unwrap() == Refactored::Repivoted) as usize;
            let error = error_of(&mut lu, &a, &mut r);
            assert!(error < 1e-13, "{stages} stages, step {k}: backward error {error:e}");
        }
        // The first one does not count.
        assert!(repivoted <= 1 + steps / 10, "{stages} stages: {repivoted} of {steps} needed new pivots");
    }
}

/// Every element wanders over many decades, and now and then some of them jump.
fn drift<T: Number>(seed: u64, circuits: usize, size: usize, steps: usize, make: fn(f64) -> T) {
    let mut r = Rng(seed);
    let (mut reused, mut repivoted) = (0, 0);
    let mut errors = vec![];
    while errors.len() < circuits * steps {
        let mut c = random_circuit(size, &mut r);
        let (p, slot) = c.pattern();
        let Ok(sym) = Symbolic::analyze(&p, None, &Settings::default()) else { continue };
        let mut lu = Lu::new(Arc::new(sym));
        for step in 0..steps {
            let jump = step % 40 == 39;
            c.scale(|| if jump && r.chance(0.1) { r.decades(-6.0, 6.0) } else { r.decades(-0.1, 0.1) });
            let a = c.load(&p, &slot, |s| make(s.value));
            match lu.refactor(&a) {
                Ok(Refactored::Reused) => reused += 1,
                Ok(Refactored::Repivoted) => repivoted += 1,
                // Some random circuits have no solution. Try another.
                Err(_) => break,
            }
            let error = error_of(&mut lu, &a, &mut r);
            if error.is_nan() {
                // Conductances that wander apart far enough leave some nodes floating.
                assert!(is_nearly_singular(&p, &a), "{} unknowns, step {step}: refused", p.n());
                break;
            }
            assert!(error < 1e-13, "{} unknowns, step {step}: backward error {error:e}", p.n());
            errors.push(error);
        }
    }
    errors.sort_by(f64::total_cmp);
    assert!(errors[errors.len() * 99 / 100] < 2.0 * Lu::<T>::LIMIT);
    assert!(repivoted > circuits && reused > 10 * repivoted, "{reused} reused, {repivoted} repivoted");
}

#[test]
fn values_drift_and_jump() {
    drift::<f64>(11, 60, 60, 500, |g| g);
    drift::<f64>(12, 6, 600, 200, |g| g);
}

#[test]
fn complex_values_drift_and_jump() {
    drift::<C64>(13, 40, 40, 300, |g| C64::new(g, g * g.abs().log10().sin()));
}

/// A square of conductances. Every node also carries the currents of two
/// transistors, each controlled by a neighbour. `gain` gives their strength.
fn grid(side: usize, mut gain: impl FnMut() -> f64) -> Circuit {
    let mut c = Circuit { n: side * side, ..Default::default() };
    for k in 0..c.n {
        c.conductance(k, None, 0.01);
        let neighbours = [(k % side + 1 < side).then_some(k + 1), (k + side < side * side).then_some(k + side)];
        for other in neighbours.into_iter().flatten() {
            c.conductance(k, Some(other), 1.0);
            c.transconductance(k, None, other, None, gain());
        }
    }
    c
}

/// Strong transistors that keep switching on and off force new pivots again and
/// again. That must not make the factors much larger than they would be with all
/// pivots chosen anew.
#[test]
fn replaced_pivots_do_not_make_the_factors_grow() {
    let mut r = Rng(31);
    let (p, slot) = grid(20, || 1.0).pattern();
    let sample = grid(20, || 10.0).load(&p, &slot, |s| s.value.abs());
    let sym = Arc::new(Symbolic::analyze(&p, Some(&sample), &Settings::default()).unwrap());
    let (mut lu, mut fresh) = (Lu::<f64>::new(sym.clone()), Lu::new(sym));
    let (mut repivoted, mut first, mut total, mut fresh_total) = (0, None, 0.0, 0.0);
    for _ in 0..200 {
        let a = grid(20, || if r.chance(0.05) { 1e5 } else { 10.0 }).load(&p, &slot, |s| s.value);
        fresh.factor(&a).unwrap();
        let result = lu.refactor(&a).unwrap();
        assert!(error_of(&mut lu, &a, &mut r) < 1e-13);
        let (now, best) = (lu.stats().operations, fresh.stats().operations);
        if result == Refactored::Repivoted {
            repivoted += 1;
            let first = *first.get_or_insert(now);
            assert!(now <= f64::max(1.5 * first, best), "{now} operations, {first} at first, {best} from scratch");
        }
        total += now;
        fresh_total += best;
    }
    assert!(repivoted > 100, "only {repivoted} times new pivots");
    assert!(total < 1.5 * fresh_total, "{} times the operations on average", total / fresh_total);
}

/// Multipliers that would be harmless on their own can multiply each other all the
/// way round a ring of amplifiers. No pivot looks suspicious until it is too late.
#[test]
fn gains_do_not_add_up_to_a_wrong_solution() {
    let mut r = Rng(41);
    let mut repivoted = 0;
    for stages in [4, 9, 31, 150, 1000] {
        for gain in [2.0, 12.0, 150.0, 900.0] {
            for first_gain in [gain, 1e-6, 1e-15] {
                let ring = |gain, first_gain| amplifier_ring(stages, gain, first_gain);
                let (p, slot) = ring(1.0, 1.0).pattern();
                let load = |gain, first_gain| ring(gain, first_gain).load(&p, &slot, |s| s.value);
                let quiet = [load(0.1, 0.1), load(0.105, 0.105)];
                let busy = [load(gain, first_gain), load(1.05 * gain, first_gain)];
                // The solver may know nothing, the wrong gains or the right ones.
                for sample in [None, Some(&quiet[0]), Some(&busy[0])] {
                    let sample: Option<Vec<f64>> = sample.map(|a| a.iter().map(|a| a.abs()).collect());
                    let sym = Arc::new(Symbolic::analyze(&p, sample.as_deref(), &Settings::default()).unwrap());
                    for (from, to) in [(&quiet, &busy), (&busy, &quiet)] {
                        let mut lu = Lu::new(sym.clone());
                        lu.factor(&from[0]).unwrap();
                        let fresh = error_of(&mut lu, &from[0], &mut r);
                        repivoted += (lu.refactor(&to[0]).unwrap() == Refactored::Repivoted) as usize;
                        let error = error_of(&mut lu, &to[0], &mut r);
                        let case = format!("{stages} stages, gain {gain}, {first_gain}");
                        assert!(fresh < 1e-13 && error < 1e-13, "{case}: {fresh:e} at first, then {error:e}");
                        // Pivots must survive a small change.
                        assert_eq!(lu.refactor(&to[1]), Ok(Refactored::Reused), "{case}");
                    }
                }
            }
        }
    }
    assert!(repivoted > 50, "only {repivoted} times new pivots");
}

/// Solutions of a whole sequence, bit by bit.
fn fingerprint(sym: &Arc<Symbolic>, seed: u64) -> Vec<u64> {
    let mut r = Rng(seed);
    let mut lu = Lu::new(sym.clone());
    let mut bits = vec![];
    for k in 0..60 {
        let c = inverter_chain(100, r.decades(-14.0, -9.0), k as f64 * 2.0 - 5.0);
        let (p, slot) = c.pattern();
        lu.refactor(&c.load(&p, &slot, |s| s.value)).unwrap();
        for transpose in [false, true] {
            let mut x: Vec<f64> = right_hand_side(p.n(), &mut r);
            if transpose {
                lu.solve_transpose(&mut x);
            } else {
                lu.solve(&mut x);
            }
            bits.extend(x.iter().map(|x| x.to_bits()));
        }
    }
    bits
}

#[test]
fn repeated_runs_agree_to_the_last_bit() {
    let c = inverter_chain(100, 1e-12, -5.0);
    let (p, slot) = c.pattern();
    let sample: Vec<f64> = c.load(&p, &slot, |s| s.value.abs());
    let analyze = |threads| {
        let settings = Settings { threads, ..Settings::default() };
        Arc::new(Symbolic::analyze(&p, Some(&sample), &settings).unwrap())
    };
    let shared = analyze(1);
    let expected = fingerprint(&shared, 5);
    // Several solvers at once share one analysis, others have their own.
    std::thread::scope(|scope| {
        let runs: Vec<_> = (0..4)
            .map(|k| {
                let sym = if k % 2 == 0 { shared.clone() } else { analyze(k) };
                scope.spawn(move || fingerprint(&sym, 5))
            })
            .collect();
        for run in runs {
            assert!(run.join().unwrap() == expected);
        }
    });
}

/// Matrices that are factored for nothing leave no trace once [`Lu::recall`] was called: what comes
/// after has the bits it would have had without them.
#[test]
fn what_is_recalled_leaves_no_trace() {
    let mut r = Rng(29);
    let mut recalled = 0;
    for _ in 0..40 {
        let circuit = random_circuit(40, &mut r);
        let (p, slot) = circuit.pattern();
        let mut values = circuit.load(&p, &slot, |s| s.value);
        let Ok(sym) = Symbolic::analyze(&p, Some(&values), &Settings::default()).map(Arc::new) else { continue };
        let (mut plain, mut looked) = (Lu::new(sym.clone()), Lu::new(sym));
        let b: Vec<f64> = right_hand_side(p.n(), &mut r);
        for step in 0..30 {
            for v in &mut values {
                *v *= r.decades(-0.4, 0.4);
            }
            looked.mark();
            for _ in 0..step % 4 {
                let other: Vec<f64> = values.iter().map(|v| v * r.decades(-6.0, 6.0)).collect();
                let _ = looked.refactor(&other);
            }
            recalled += usize::from(looked.recall());
            let done = [&mut plain, &mut looked].map(|lu| {
                let mut x = b.clone();
                lu.refactor(&values).ok()?;
                lu.solve(&mut x);
                Some(x.iter().map(|x| x.to_bits()).collect::<Vec<_>>())
            });
            assert_eq!(done[0], done[1], "step {step}");
        }
    }
    assert!(recalled > 0);
}
