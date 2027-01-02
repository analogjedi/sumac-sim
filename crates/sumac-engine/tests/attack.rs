/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Circuits chosen to break the solver: hard switches, sharp diodes, scales far
//! apart, and callers who change their minds. What is right is known exactly or
//! follows from physics, as in "no node rises above the supply".

mod toy;

use formula::{flow, largest, tanh, zero, Bench, Trace, D, VT};
use sumac_circuit::{Integration, Source, Sweep, SweepScale, SweepTarget, Wave};
use sumac_engine::{Cancel, Error, SetBy, Simulator, TranSpec};
use sumac_num::C64;
use std::f64::consts::TAU;

fn pulse(v1: f64, v2: f64, delay: f64, edge: f64, width: f64, period: f64) -> Source {
    Source::wave(Wave::Pulse { v1, v2, delay, rise: edge, fall: edge, width, period, cycles: 0.0 })
}
fn sine(amplitude: f64, freq: f64) -> Source {
    Source::wave(Wave::Sin { offset: 0.0, amplitude, freq, delay: 0.0, damping: 0.0, phase: 0.0 })
}
fn external() -> Source {
    Source::wave(Wave::External { initial: 0.0 })
}
/// Steps of at most `max` up to `stop`, from the operating point.
fn spec(max: f64, stop: f64) -> TranSpec {
    TranSpec { step: max, stop, max_step: Some(max), uic: false }
}
/// The same, from the initial conditions.
fn from_ics(max: f64, stop: f64) -> TranSpec {
    TranSpec { uic: true, ..spec(max, stop) }
}
/// Step on until `t`.
fn advance(s: &mut Simulator, t: f64) {
    while s.time() < t {
        s.propose(t).unwrap();
        s.commit(false);
    }
}
/// Where a rising function crosses zero.
fn root(mut lo: f64, mut hi: f64, f: impl Fn(f64) -> f64) -> f64 {
    for _ in 0..200 {
        let middle = 0.5 * (lo + hi);
        if f(middle) > 0.0 {
            hi = middle;
        } else {
            lo = middle;
        }
    }
    lo
}
/// What a source that rises by 1 V within `edge` leaves on a low-pass of time
/// constant `tau`, `t` after the start of the edge.
fn filtered_edge(t: f64, edge: f64, tau: f64) -> f64 {
    let ramp = |t: f64| if t <= 0.0 { 0.0 } else { t + tau * (-t / tau).exp_m1() };
    (ramp(t) - ramp(t - edge)) / edge
}

/// Halving the step must divide the error by four. The steps of the trapezoidal rule are drawn,
/// which takes off what the rule leaves out, and their error is divided by eight.
#[test]
fn both_methods_are_of_second_order() {
    for method in [Integration::Trapezoidal, Integration::Gear2, Integration::TrBdf2] {
        let worst = |steps_per_period: f64| {
            let mut b = Bench::new();
            // The step limit alone decides.
            (b.c.options.reltol, b.c.options.vntol, b.c.options.method) = (0.5, 1.0, method);
            let (a, o) = (b.node("a"), b.node("o"));
            b.v(a, 0, sine(1.0, 1e6));
            b.r(a, o, 1e3);
            b.cap(o, 0, 1e-10);
            let k = TAU * 0.1;
            let exact = |t: f64| {
                let w = TAU * 1e6 * t;
                (w.sin() - k * w.cos() + k * (-t / 1e-7).exp()) / (1.0 + k * k)
            };
            let run = b.run(&spec(1e-6 / steps_per_period, 5e-6)).complete();
            run.error_after(4e-6, o, exact)
        };
        let errors = [50.0, 100.0, 200.0].map(worst);
        for pair in errors.windows(2) {
            let ratio = pair[0] / pair[1];
            let right = if method == Integration::Trapezoidal { 7.0..11.0 } else { 3.8..4.2 };
            assert!(right.contains(&ratio), "{method:?}: errors {errors:?}");
        }
    }
}

/// Corners restart the integration with a damping step. A tank that has nothing
/// to do with the clock must not pay for it.
#[test]
fn a_tank_keeps_its_energy_next_to_a_clock() {
    let mut b = Bench::new();
    let (a, clock) = (b.node("a"), b.node("clock"));
    let (l, c) = (1.0 / TAU / 1e6, 1.0 / TAU / 1e6);
    let coil = b.l(a, 0, l);
    b.cap(a, 0, c);
    b.c.ics.push((a, 1.0));
    b.v(clock, 0, pulse(0.0, 1.0, 0.0, 1e-10, 9.99e-8, 2e-7));
    b.r(clock, 0, 1e3);
    let mut s = b.sim();
    let i = s.branch(coil).unwrap() as usize;
    let run = Trace::of(&mut s, &from_ics(2e-8, 1e-4)).complete();
    let energy = |x: &[f64]| x[a as usize].powi(2) + x[i].powi(2);
    let kept = energy(run.x.last().unwrap());
    assert!((kept - 1.0).abs() < 1e-3, "{kept} of the energy left after 100 periods and 1000 edges");
}

/// Edges that differ only by rounding must count as one.
#[test]
fn clocks_whose_edges_nearly_coincide_need_no_tiny_steps() {
    let mut b = Bench::new();
    let (x, y, m) = (b.node("x"), b.node("y"), b.node("m"));
    b.v(x, 0, pulse(0.0, 1.0, 0.0, 3.5e-11, 3.15e-10, 0.7e-9));
    b.v(y, 0, pulse(0.0, 1.0, 0.0, 3.5e-11, 9.45e-10, 2.1e-9));
    b.r(x, m, 1e3);
    b.r(y, m, 1e3);
    b.cap(m, 0, 7e-14);
    let run = b.run(&spec(1e-10, 2.1e-6)).complete();
    let shortest = run.t.windows(2).map(|w| w[1] - w[0]).fold(f64::MAX, f64::min);
    assert!(shortest > 1e-14, "a step of {shortest:e}");
    // 3000 periods of the fast clock with four corners each.
    assert!(run.t.len() < 3000 * 60, "{} points", run.t.len());
}

/// The body network of a transistor settles in femtoseconds, a billion times
/// faster than the circuit around it.
#[test]
fn a_femtosecond_node_stays_quiet_next_to_a_microsecond_one() {
    for method in [Integration::Trapezoidal, Integration::Gear2, Integration::TrBdf2] {
        let mut b = Bench::new();
        b.c.options.method = method;
        let (a, o, body) = (b.node("a"), b.node("o"), b.node("body"));
        b.v(a, 0, pulse(0.0, 1.0, 1e-6, 1e-9, 5e-6, 1e-5));
        b.r(a, o, 1e3);
        b.cap(o, 0, 1e-9);
        b.r(body, 0, 1.0);
        b.cap(a, body, 1e-15);
        let run = b.run(&spec(1e-6, 3e-5)).complete();
        // 1 uV while the source moves, every 5 us, and nothing in between.
        let since_edge = |t: f64| (t - 1e-6).rem_euclid(5e-6);
        let rest = run.each().filter(|p| (1e-7..4.9e-6).contains(&since_edge(p.0)));
        let noise = largest(rest.map(|(_, x)| x[body as usize].abs()));
        assert!(noise < 1e-9, "{method:?}: {noise:e} V long after an edge");
    }
}

/// Charge control: a diode that carried `i` blocks again only after
/// `tt * ln(1 + i / i_reverse)`.
#[test]
fn a_diode_stores_the_right_charge() {
    let mut b = Bench::new();
    b.c.options.reltol = 1e-4;
    let a = b.node("a");
    b.i(0, a, pulse(1e-2, -1e-2, 1e-6, 1e-9, 1.0, 2.0));
    b.diode(a, 0, &[("is", 1e-14), ("tt", 1e-6), ("cjo", 1e-12)]);
    let run = b.run(&spec(1e-7, 1.75e-6)).complete();
    let end = run.crossings(a, 0.0, false)[0] - 1.0005e-6;
    let want = 1e-6 * 2f64.ln();
    assert!((end / want - 1.0).abs() < 0.01, "stored for {end:e} s instead of {want:e} s");
}

/// Corners at the very start and the very end of a run.
#[test]
fn corners_at_either_end_of_a_run_are_handled() {
    let stop: f64 = 5e-6;
    let just_before = f64::from_bits(stop.to_bits() - 1);
    for delay in [1e-25, 1e-18, stop - 1e-8, stop - 1e-16, stop - 1e-20, just_before, stop] {
        let mut b = Bench::new();
        let (a, o) = (b.node("a"), b.node("o"));
        b.v(a, 0, pulse(0.0, 1.0, delay, 1e-8, 1.0, 2.0));
        b.r(a, o, 1e3);
        b.cap(o, 0, 1e-10);
        let run = b.run(&spec(1e-7, stop)).complete();
        assert_eq!(*run.t.last().unwrap(), stop);
        let error = run.error_after(0.0, o, |t| filtered_edge(t - delay, 1e-8, 1e-7));
        assert!(error < 5e-3, "edge at {delay:e}: off by {error} V");
        assert!(run.t.len() < 100, "edge at {delay:e}: {} points", run.t.len());
    }
}

#[test]
fn a_fast_edge_after_a_long_rest_is_resolved() {
    let mut b = Bench::new();
    let (a, o) = (b.node("a"), b.node("o"));
    b.v(a, 0, pulse(0.0, 1.0, 1.0, 1e-9, 1.0, 1e9));
    b.r(a, o, 1e3);
    b.cap(o, 0, 1e-9);
    let run = b.run(&spec(0.1, 1.00002)).complete();
    let error = run.error_after(0.0, o, |t| filtered_edge(t - 1.0, 1e-9, 1e-6));
    assert!(error < 5e-3, "off by {error} V");
    assert!(run.t.len() < 100, "{} points", run.t.len());
}

/// A floating node keeps its charge however long the run and however bent the
/// capacitors: here one that varies 3:1 with voltage.
#[test]
fn charge_is_neither_lost_nor_gained() {
    for method in [Integration::Trapezoidal, Integration::Gear2, Integration::TrBdf2] {
        let mut b = Bench::new();
        b.c.options.method = method;
        let (a, m) = (b.node("a"), b.node("m"));
        b.v(a, 0, sine(1.0, 1e6));
        b.cap(a, m, 1e-12);
        let stored = |v: f64| (v + (2.0 * (4.0 * v).cosh()).ln() / 8.0) * 1e-12;
        b.law(&[m, 0], |v, _| {
            let u = v[0] - v[1];
            let q = (u + ((u * 4.0).exp() + (u * -4.0).exp()).ln() / 8.0) * 1e-12;
            (flow(zero()), flow(q))
        });
        b.c.ics.push((m, 0.25));
        let run = b.run(&spec(1e-9, 1e-4)).complete();
        let charge = |x: &[f64]| (x[m as usize] - x[a as usize]) * 1e-12 + stored(x[m as usize]);
        let first = charge(&run.x[0]);
        // Each point is where the devices were evaluated, so its voltage is right to
        // the tolerance and no better. But that must not add up: every ten
        // periods must hold the same charge on average, once the way to the solution is
        // the same in every period: from the third on.
        let off: Vec<f64> = run.x.iter().map(|x| charge(x) / first - 1.0).collect();
        let worst = largest(off.iter().map(|d| d.abs()));
        assert!(off.len() > 100_000 && worst < 2e-4, "{method:?}: {worst:e} at one of {} points", off.len());
        let mean = |d: &[f64]| d.iter().sum::<f64>() / d.len() as f64;
        let parts: Vec<f64> = off[2000..].chunks_exact(10_000).map(mean).collect();
        let drift = largest(parts.iter().map(|m| (m - parts[0]).abs()));
        assert!(parts.len() >= 9 && drift < 1e-9, "{method:?}: {drift:e} after {} points", off.len());
    }
}

/// Loops of capacitors closed by a source leave no freedom: the solver must not
/// invent any.
#[test]
fn loops_of_capacitors_follow_their_source() {
    let mut b = Bench::new();
    let (a, m, n) = (b.node("a"), b.node("m"), b.node("n"));
    let source = b.v(a, 0, sine(1.0, 1e6));
    for (p, q) in [(a, m), (m, n), (n, 0), (n, a), (a, 0)] {
        b.cap(p, q, 1e-12);
    }
    b.c.ics.extend([(m, 0.0), (n, 0.0)]);
    let mut s = b.sim();
    let i = s.branch(source).unwrap() as usize;
    let run = Trace::of(&mut s, &spec(2e-8, 1e-5)).complete();
    let at = |t: f64| (TAU * 1e6 * t).sin();
    assert!(run.error_after(0.0, n, |t| 0.6 * at(t)) < 1e-12);
    assert!(run.error_after(0.0, m, |t| 0.8 * at(t)) < 1e-12);
    // The source feeds 1.6 pF in all.
    let peak = 1.6e-12 * TAU * 1e6;
    let error = run.error_after(1e-9, i as u32, |t| -peak * (TAU * 1e6 * t).cos()) / peak;
    assert!(error < 0.01, "source current off by {:.2} %", error * 100.0);
}

#[test]
fn circuits_without_a_solution_name_the_culprit() {
    let explain = |build: &dyn Fn(&mut Bench), names: &[&str]| {
        let mut b = Bench::new();
        build(&mut b);
        let e = b.sim().op().map(|x| x.to_vec()).expect_err("this circuit has no solution").to_string();
        assert!(names.iter().any(|n| e.contains(n)), "{e}");
    };
    // A source across two coils, and a current that has nowhere to go.
    explain(
        &|b| {
            let (a, m) = (b.node("a"), b.node("m"));
            b.v(a, 0, Source::dc(1.0));
            b.l(a, m, 1e-6);
            b.l(m, 0, 1e-6);
        },
        &["l1 and l2"],
    );
    explain(
        &|b| {
            let a = b.node("a");
            b.i(0, a, Source::dc(1e-3));
            b.cap(a, 0, 1e-12);
        },
        &["v(a)"],
    );
    // A node between two capacitors has one: no charge has ever reached it.
    let mut b = Bench::new();
    let (a, m) = (b.node("a"), b.node("m"));
    b.v(a, 0, Source::dc(1.0));
    b.cap(a, m, 1e-12);
    b.cap(m, 0, 3e-12);
    assert_eq!(b.sim().op().unwrap()[m as usize], 0.25);
}

/// A device may have no current exactly where the iteration ends. A sum of currents
/// that is not a number is no balance, so there is no operating point: the answer is an
/// error that names the node, not the voltages that were tried last.
#[test]
fn a_current_that_is_no_number_is_no_balance() {
    let mut b = Bench::new();
    let a = b.node("a");
    b.i(0, a, Source::dc(1e-3));
    // 1 mA at 1 V on a curve that bends, and nothing within 1 uV of 1 V. The iteration
    // comes from 1.000018 V, where the device is in order, and lands in the gap.
    b.law(&[a, 0], |v, _| {
        let i = (v[0] + v[0] * v[0] * v[0]) * 0.5e-3;
        let gap = (v[0].v - 1.0).abs() < 1e-6;
        (flow(if gap { i + D::constant(f64::NAN) } else { i }), flow(zero()))
    });
    let e = b.sim().op().map(|x| x.to_vec()).expect_err("a point where a device has no current is no solution").to_string();
    assert!(e.contains("v(a)"), "{e}");
}

/// Amplifier with output `out`, limited to 5 V, driving 1 kohm.
fn amplifier(b: &mut Bench, plus: u32, minus: u32, out: u32, gain: f64) {
    b.law(&[plus, minus, out], move |v, _| {
        let i = tanh((v[0] - v[1]) * (gain / 5.0)) * -5e-3;
        (vec![zero(), zero(), i], vec![zero(); 3])
    });
    b.r(out, 0, 1e3);
}

/// Enormous gain, currents from 1 fA to 1 kA, and circuits with several states.
#[test]
fn hard_operating_points_are_found() {
    let solve = |b: Bench| b.sim().op().unwrap().to_vec();
    let close = |got: f64, want: f64, what: &str| {
        assert!((got / want - 1.0).abs() < 2e-3, "{what}: {got} instead of {want}");
    };

    let mut b = Bench::new();
    let (top, first) = (b.node("top"), b.node("n0"));
    b.v(top, 0, Source::dc(5.0));
    b.r(top, first, 1e3);
    let mut at = first;
    for k in 1..=6 {
        let next = if k == 6 { 0 } else { b.node(&format!("n{k}")) };
        b.diode(at, next, &[("is", 1e-14)]);
        at = next;
    }
    let want = root(0.0, 5.0, |v| 1e-14 * (v / 6.0 / VT).exp_m1() - (5.0 - v) / 1e3);
    close(solve(b)[first as usize], want, "six diodes in series");

    let mut b = Bench::new();
    b.c.options.gmin = 0.0;
    let (big, small) = (b.node("big"), b.node("small"));
    b.i(0, big, Source::dc(1e3));
    b.diode(big, 0, &[("is", 1e-9)]);
    b.i(0, small, Source::dc(1e-15));
    b.diode(small, 0, &[("is", 1e-18)]);
    let x = solve(b);
    close(x[big as usize], VT * (1e12f64).ln(), "1 kA");
    close(x[small as usize], VT * (1e3f64 + 1.0).ln(), "1 fA");

    for gain in [1e4, 1e6, 1e9] {
        let mut b = Bench::new();
        let (i, o) = (b.node("in"), b.node("out"));
        b.v(i, 0, Source::dc(2.0));
        amplifier(&mut b, i, o, o, gain);
        close(solve(b)[o as usize], 2.0, "follower");
    }

    // A logarithmic amplifier: 1 nA through a diode in the feedback path.
    let mut b = Bench::new();
    let (i, m, o) = (b.node("in"), b.node("m"), b.node("out"));
    b.v(i, 0, Source::dc(1e-3));
    b.r(i, m, 1e6);
    b.diode(m, o, &[("is", 1e-14)]);
    amplifier(&mut b, 0, m, o, 1e6);
    close(solve(b)[o as usize], -VT * (1e5f64 + 1.0).ln(), "logarithmic amplifier");

    // The heart of a bandgap reference: both branches carry VT ln 8 / 1 kohm. A
    // start-up current rules out the state in which nothing flows. More voltage at the
    // output lifts `x2`, behind its resistor, more than `x1`, so `x2` has to be at the
    // inverting input. With the two exchanged there is a solution as well, at 1.177086 V, but
    // no circuit stays there.
    let mut b = Bench::new();
    let (x1, x2, y, o) = (b.node("x1"), b.node("x2"), b.node("y"), b.node("out"));
    b.r(o, x1, 1e4);
    b.r(o, x2, 1e4);
    b.diode(x1, 0, &[("is", 1e-15)]);
    b.r(x2, y, 1e3);
    b.diode(y, 0, &[("is", 8e-15)]);
    b.i(0, x1, Source::dc(1e-9));
    amplifier(&mut b, x1, x2, o, 1e5);
    let x = solve(b);
    close((x[o as usize] - x[x2 as usize]) / 1e4, VT * 8f64.ln() / 1e3, "bandgap core");
    // From ngspice 47.
    assert!((x[o as usize] - 1.176770).abs() < 1e-5, "bandgap core: {}", x[o as usize]);
}

/// A run without `uic` starts from the waveforms at time 0. A DC value given
/// beside a waveform is for DC analyses.
#[test]
fn a_run_starts_from_the_waveform() {
    let mut b = Bench::new();
    let (a, o) = (b.node("a"), b.node("o"));
    b.v(a, 0, Source { dc: Some(0.0), ..pulse(1.8, 0.0, 1e-6, 1e-9, 1.0, 2.0) });
    b.r(a, o, 1e3);
    b.cap(o, 0, 1e-9);
    let run = b.run(&spec(1e-8, 1e-6)).complete();
    assert!(run.error_after(0.0, o, |_| 1.8) < 1e-9);
}

/// Values read between the ends of a proposed step are good to the tolerance, too. They
/// follow the cubic with the slopes at both ends.
#[test]
fn values_inside_a_step_are_accurate() {
    let mut b = Bench::new();
    let (a, o) = (b.node("a"), b.node("o"));
    b.v(a, 0, sine(1.0, 1e6));
    b.r(a, o, 1e3);
    b.cap(o, 0, 1e-10);
    let k = TAU * 0.1;
    let exact = |t: f64| {
        let w = TAU * 1e6 * t;
        (w.sin() - k * w.cos() + k * (-t / 1e-7).exp()) / (1.0 + k * k)
    };
    let mut s = b.sim();
    s.start_transient(&spec(2.5e-7, 1e-5)).unwrap();
    let (mut ends, mut inside) = (0.0f64, 0.0f64);
    while s.time() < 1e-5 {
        let t0 = s.time();
        let t1 = s.propose(1e-5).unwrap();
        for part in 1..10 {
            let t = t0 + (t1 - t0) * part as f64 / 10.0;
            inside = inside.max((s.interpolate(o, t) - exact(t)).abs());
        }
        ends = ends.max((s.interpolate(o, t1) - exact(t1)).abs());
        s.commit(false);
    }
    let tolerance = 1e-3;
    assert!(ends < 0.1 * tolerance && inside < tolerance, "{ends} V at the ends, {inside} V inside");
}

/// A tank with a quality factor of a million at and around its resonance, and a
/// diode with series resistance and charge, blocking and conducting.
#[test]
fn small_signals_match_the_formula() {
    let mut b = Bench::new();
    let [i, m, o] = ["i", "m", "o"].map(|n| b.node(n));
    let (r, l, c) = (1e-6 * 1e3f64.sqrt(), 1e-6, 1e-9);
    b.v(i, 0, Source { ac_mag: 1.0, ac_phase: 90.0, ..Source::dc(0.0) });
    b.r(i, m, r);
    b.l(m, o, l);
    b.cap(o, 0, c);
    let mut s = b.sim();
    let peak = 1.0 / TAU / (l * c).sqrt();
    for f in [1.0, 0.999 * peak, peak, (1.0 + 1e-6) * peak, 1e9] {
        let w = TAU * f;
        let want = C64::new(0.0, 1.0) / C64::new(1.0 - w * w * l * c, w * r * c);
        let check = |_: f64, x: &[C64]| {
            let got = x[o as usize];
            assert!((got - want).abs() < 1e-8 * want.abs(), "tank at {f:e} Hz: {got:?} instead of {want:?}");
        };
        s.ac(SweepScale::Linear, 1, f, f, check).unwrap();
    }

    for bias in [5.0, 0.0, -5.0] {
        let mut b = Bench::new();
        let (i, o) = (b.node("i"), b.node("o"));
        b.v(i, 0, Source { ac_mag: 1.0, ..Source::dc(bias) });
        b.r(i, o, 1e3);
        b.diode(o, 0, &[("is", 1e-14), ("rs", 10.0), ("tt", 1e-9), ("cjo", 1e-12), ("m", 0.0)]);
        let gmin = b.c.options.gmin;
        let junction = root(-5.0, 1.0, |v| 1e-14 * (v / VT).exp_m1() + gmin * v - (bias - v) / 1010.0);
        let g = 1e-14 * (junction / VT).exp() / VT;
        let check = |f: f64, x: &[C64]| {
            let y = C64::new(g + gmin, TAU * f * (1e-9 * g + 1e-12));
            let z = C64::from(10.0) + C64::from(1.0) / y;
            let (got, want) = (x[o as usize], z / (z + C64::from(1e3)));
            assert!((got - want).abs() < 1e-5 * want.abs(), "{bias} V, {f:e} Hz: {got:?} instead of {want:?}");
        };
        b.sim().ac(SweepScale::Decade, 3, 1.0, 1e12, check).unwrap();
    }
}

/// Somebody may look at the operating point or the frequency response while a
/// run is under way.
#[test]
fn other_analyses_do_not_disturb_a_run() {
    let run = |curious: bool| {
        let mut b = Bench::new();
        let (a, o) = (b.node("a"), b.node("o"));
        let source = b.v(a, 0, sine(1.0, 1e6));
        b.r(a, o, 1e3);
        b.cap(o, 0, 1e-10);
        b.law(&[o, 0], |v, _| (flow(v[0] * v[0] * v[0] * 1e-3), flow(v[0] * v[0] * 2e-11)));
        let mut s = b.sim();
        s.start_transient(&spec(1e-7, 1e-5)).unwrap();
        let mut points = Vec::new();
        while s.time() < 1e-5 {
            s.propose(1e-5).unwrap();
            if curious {
                s.op().unwrap();
                s.ac(SweepScale::Decade, 1, 1e3, 1e6, |_, _| ()).unwrap();
                s.noise((o, 0), source, SweepScale::Decade, 1, 1e3, 1e6, |_| ()).unwrap();
                let sweep = Sweep { target: SweepTarget::Source(source), start: 0.0, stop: 1.0, step: 0.5 };
                s.dc_sweep(&[sweep], |_, _| ()).unwrap();
            }
            s.commit(false);
            points.push((s.time(), s.committed().to_vec()));
        }
        points
    };
    assert!(run(false) == run(true));
}

/// When no step succeeds, what has been committed stays valid. The derivative of
/// an invalid current may look perfectly good, as with the logarithm of a
/// negative number.
#[test]
fn a_failed_proposal_changes_nothing() {
    let mut b = Bench::new();
    let o = b.node("o");
    b.law(&[o, 0], |v, now| {
        let i = v[0] * 1e-3;
        (flow(if now.time > 1e-6 { D { v: f64::NAN, ..i } } else { i }), flow(zero()))
    });
    b.i(0, o, Source::dc(1e-3));
    b.cap(o, 0, 1e-12);
    let mut s = b.sim();
    s.start_transient(&spec(1e-7, 2e-6)).unwrap();
    let error = loop {
        match s.propose(2e-6) {
            Ok(_) => s.commit(false),
            Err(e) => break e,
        }
    };
    assert!(matches!(error, Error::StepTooSmall { .. }), "{error}");
    assert!(s.time() <= 1e-6 && s.proposed().is_none());
    assert!((s.committed()[o as usize] - 1.0).abs() < 1e-6);
    let t = s.time();
    assert!(s.propose(2e-6).is_err() && s.time() == t);
}

/// A request made while the devices are evaluated is seen before they are
/// evaluated for another iteration or step.
#[test]
fn a_request_to_stop_is_seen_at_every_iteration() {
    let cancel = Cancel::new();
    let mut b = Bench::new();
    let o = b.node("o");
    let request = cancel.clone();
    b.law(&[o, 0], move |v, now| {
        if now.time > 1e-6 {
            request.request();
        }
        (flow(v[0] * v[0] * 1e-3), flow(zero()))
    });
    b.i(0, o, Source::dc(1e-3));
    b.cap(o, 0, 1e-12);
    let mut s = b.sim();
    s.set_cancel(cancel.clone());
    s.start_transient(&spec(1e-7, 2e-6)).unwrap();
    let error = loop {
        match s.propose(2e-6) {
            Ok(_) => s.commit(false),
            Err(e) => break e,
        }
        // The iteration that asked may have been the last of its step.
        assert!(s.time() < 1.2e-6);
    };
    assert_eq!(error, Error::Cancelled);
    let (t, x, work) = (s.time(), s.committed().to_vec(), s.stats());
    assert_eq!(s.propose(2e-6), Err(Error::Cancelled));
    assert!(s.time() == t && s.committed() == x && s.proposed().is_none());
    assert_eq!(s.op().unwrap_err(), Error::Cancelled);
    assert_eq!(s.stats().evaluations, work.evaluations, "evaluated after the request");
}

/// The simplest nonlinear circuit there is.
#[test]
fn a_diode_clips_a_sine() {
    let mut wrong = Vec::new();
    for method in [Integration::Trapezoidal, Integration::Gear2, Integration::TrBdf2] {
        for reltol in [1e-2, 1e-3, 1e-4] {
            let mut b = Bench::new();
            (b.c.options.method, b.c.options.reltol) = (method, reltol);
            let (a, o) = (b.node("a"), b.node("o"));
            b.v(a, 0, sine(5.0, 1e6));
            b.r(a, o, 1e3);
            b.diode(o, 0, &[("is", 1e-14), ("tt", 1e-9), ("cjo", 1e-12)]);
            let top = root(0.0, 5.0, |v| 1e-14 * (v / VT).exp_m1() - (5.0 - v) / 1e3);
            let run = b.run(&spec(1e-7, 1e-5));
            wrong.extend(run.outside(o, -5.1, top + 0.05).map(|e| format!("{method:?}, reltol {reltol:e}: {e}")));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// 1 mA charges 1 nF until a diode carries the current away.
#[test]
fn a_diode_catches_a_ramp() {
    let mut wrong = Vec::new();
    for supply in [1.0, 5.0, 48.0] {
        for reltol in [1e-2, 1e-3, 1e-4] {
            let mut b = Bench::new();
            b.c.options.reltol = reltol;
            let (a, rail) = (b.node("a"), b.node("rail"));
            b.i(0, a, Source::dc(1e-3));
            b.cap(a, 0, 1e-9);
            b.v(rail, 0, Source::dc(supply));
            b.diode(a, rail, &[("is", 1e-14)]);
            let top = supply + VT * (1e11f64 + 1.0).ln();
            let stop = (supply + 1.0) * 2e-6;
            let run = b.run(&from_ics(stop / 10.0, stop));
            let e = run.outside(a, 0.0, top + 0.02 + reltol * supply);
            wrong.extend(e.map(|e| format!("rail {supply} V, reltol {reltol:e}: {e}")));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Power electronics often uses a switch controlled by its own voltage as a
/// diode without a forward drop.
#[test]
fn a_switch_can_serve_as_an_ideal_diode() {
    let mut wrong = Vec::new();
    for reltol in [1e-2, 1e-3, 1e-4] {
        let mut b = Bench::new();
        b.c.options.reltol = reltol;
        let (a, rail) = (b.node("a"), b.node("rail"));
        b.i(0, a, Source::dc(1e-3));
        b.cap(a, 0, 1e-9);
        b.v(rail, 0, Source::dc(5.0));
        b.switch(a, rail, a, rail, &[("vt", 0.0), ("ron", 1.0), ("roff", 1e9)]);
        let e = b.run(&from_ics(1e-6, 1e-5)).outside(a, 0.0, 5.02 + 5.0 * reltol);
        wrong.extend(e.map(|e| format!("reltol {reltol:e}: {e}")));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_rectifier_charges_its_capacitor() {
    let mut wrong = Vec::new();
    for reltol in [1e-2, 1e-3, 1e-4] {
        let mut b = Bench::new();
        b.c.options.reltol = reltol;
        let (a, o) = (b.node("a"), b.node("o"));
        b.v(a, 0, sine(10.0, 1e3));
        b.diode(a, o, &[("is", 1e-12)]);
        b.cap(o, 0, 1e-6);
        b.r(o, 0, 1e4);
        let run = b.run(&spec(1.5e-4, 3e-3));
        let end = run.x.last().unwrap()[o as usize];
        let e = run.outside(o, -0.01, 10.01 + 10.0 * reltol);
        // Two other simulators agree on the end.
        let e = e.or((end - 8.775).abs().gt(&(0.02 + 50.0 * reltol)).then(|| format!("ends at {end} V")));
        wrong.extend(e.map(|e| format!("reltol {reltol:e}: {e}")));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// 12 V to 3.3 V at 500 kHz, starting close to its steady state.
#[test]
fn a_buck_converter_runs() {
    let mut wrong = Vec::new();
    for method in [Integration::Trapezoidal, Integration::Gear2, Integration::TrBdf2] {
        for reltol in [1e-2, 1e-3, 1e-4] {
            let mut b = Bench::new();
            (b.c.options.method, b.c.options.reltol) = (method, reltol);
            let [input, sw, o, gate] = ["in", "sw", "o", "gate"].map(|n| b.node(n));
            b.v(input, 0, Source::dc(12.0));
            b.v(gate, 0, pulse(0.0, 5.0, 1e-7, 1e-8, 6e-7, 2e-6));
            b.switch(input, sw, gate, 0, &[("vt", 2.5), ("ron", 0.05), ("roff", 1e9)]);
            b.diode(0, sw, &[("is", 1e-9), ("tt", 1e-9), ("cjo", 1e-10)]);
            b.cap(sw, 0, 2e-10);
            let coil = b.l(sw, o, 1e-5);
            b.c.devices[coil as usize].params.set("ic", 0.5);
            b.cap(o, 0, 2.2e-6);
            b.r(o, 0, 5.0);
            b.c.ics.extend([(input, 12.0), (o, 3.3), (sw, -0.6)]);
            let run = b.run(&from_ics(5e-7, 1e-5));
            let end = run.x.last().unwrap()[o as usize];
            let e = run.outside(sw, -1.0, 12.5).or(run.outside(o, 3.25, 3.45));
            // Another simulator agrees on the end.
            let e = e.or((end - 3.365).abs().gt(&0.03).then(|| format!("ends at {end} V")));
            wrong.extend(e.map(|e| format!("{method:?}, reltol {reltol:e}: {e}")));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Coupling from gate to drain may push an output 0.15 V beyond the supply, but
/// not more.
#[test]
fn inverters_stay_within_their_supply() {
    let mut wrong = Vec::new();
    for reltol in [1e-2, 1e-3] {
        for load in [2e-15, 1e-14, 5e-14] {
            for edge in [1e-11, 5e-11, 2e-10] {
                let mut b = Bench::new();
                b.c.options.reltol = reltol;
                toy::models(&mut b.c);
                let [vdd, a, m, o] = ["vdd", "a", "m", "o"].map(|n| b.node(n));
                b.v(vdd, 0, Source::dc(1.8));
                b.v(a, 0, pulse(0.0, 1.8, 1e-10, edge, 1e-9 - edge, 2e-9));
                toy::inverter(&mut b.c, "x1", a, m, vdd);
                toy::inverter(&mut b.c, "x2", m, o, vdd);
                b.cap(m, 0, load);
                b.cap(o, 0, load);
                let run = b.run(&spec(5e-10, 6e-9));
                let e = run.outside(m, -0.2, 2.0).or(run.outside(o, -0.2, 2.0));
                wrong.extend(e.map(|e| format!("reltol {reltol:e}, {load:e} F, {edge:e} s: {e}")));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Even a loose tolerance must give a ring that rings.
#[test]
fn a_ring_oscillator_runs_at_loose_tolerance() {
    let mut wrong = Vec::new();
    for reltol in [1e-2, 3e-3] {
        let mut b = Bench::new();
        b.c = toy::rings(1, 9);
        (b.c.options.threads, b.c.options.reltol) = (1, reltol);
        let o = b.node("r0.0");
        let run = b.run(&spec(1e-10, 5e-9));
        let up = run.crossings(o, 0.9, true);
        // Both methods agree on the period at reltol 1e-6.
        let period = (up[up.len() - 1] - up[2]) / (up.len() - 3) as f64;
        let fine = (period / 238.6e-12 - 1.0).abs() < 0.03;
        let e = run.outside(o, -0.2, 2.0).or((!fine).then(|| format!("period {period:e} s")));
        wrong.extend(e.map(|e| format!("reltol {reltol:e}: {e}")));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Inverting amplifier with a gain of 10, driven beyond its rails of +-1 V.
#[test]
fn an_overdriven_amplifier_stays_between_its_rails() {
    let mut wrong = Vec::new();
    for gain in [1e2, 1e4, 1e6] {
        for reltol in [1e-2, 1e-3] {
            let mut b = Bench::new();
            b.c.options.reltol = reltol;
            let (i, m, o) = (b.node("i"), b.node("m"), b.node("o"));
            b.v(i, 0, sine(0.2, 1e6));
            b.r(i, m, 1e3);
            b.r(m, o, 1e4);
            b.cap(m, 0, 1e-13);
            let gm = gain * 1e-3;
            b.law(&[o, m], move |v, _| {
                let beyond = if v[0].v.abs() > 1.0 { v[0] - v[0].v.signum() } else { zero() };
                let i = tanh(v[1] * 10.0) * (0.1 * gm) + v[0] * 1e-3 + beyond * (10.0 * gm);
                (vec![i, zero()], vec![zero(); 2])
            });
            // The closed loop settles with 10 ns.
            b.cap(o, 0, gm * 1e-8 / 11.0);
            let e = b.run(&spec(1.5e-7, 3e-6)).outside(o, -1.05, 1.05);
            wrong.extend(e.map(|e| format!("gain {gain:e}, reltol {reltol:e}: {e}")));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A comparator latch amplifies a tiny imbalance e-fold every 11 ps. Which way
/// it falls is the whole point of an analog-to-digital converter.
#[test]
fn a_latch_falls_the_right_way() {
    let mut wrong = Vec::new();
    for method in [Integration::Trapezoidal, Integration::Gear2, Integration::TrBdf2] {
        for (rise, max_step) in [(1e-11, 1e-10), (1e-10, 1e-10)] {
            let decide = |imbalance: f64| {
                let mut b = Bench::new();
                b.c.options.method = method;
                let (p, n, clock) = (b.node("p"), b.node("n"), b.node("clock"));
                b.v(clock, 0, pulse(0.0, 1.0, 1e-9, rise, 1.0, 2.0));
                b.law(&[p, n, clock], |v, _| {
                    let pull = |x: D| tanh(x / 0.1) * v[2] * 1e-4;
                    (vec![pull(v[1]), pull(v[0]), zero()], vec![zero(); 3])
                });
                for (node, sign) in [(p, 0.5), (n, -0.5)] {
                    b.r(node, 0, 1e4);
                    b.cap(node, 0, 1e-14);
                    b.i(0, node, Source::dc(sign * imbalance / 1e4));
                }
                let run = b.run(&spec(max_step, 3e-9)).complete();
                let end = run.x.last().unwrap();
                end[p as usize] - end[n as usize]
            };
            // Both outputs end near 1 V, one of them negative.
            let right = |k: &i32| decide(1e-7 * 10f64.powf(*k as f64 / 10.0)) > 1.5;
            let count = 40 - (0..40).filter(right).count();
            if count > 0 {
                wrong.push(format!("{method:?}, clock edge {rise:e} s: {count} of 40 decisions are wrong"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A relaxation oscillator (van der Pol, mu = 100) creeps along one branch,
/// jumps to the other in nanoseconds and creeps back.
#[test]
fn a_relaxation_oscillator_keeps_time() {
    let mut wrong = Vec::new();
    for method in [Integration::Trapezoidal, Integration::Gear2, Integration::TrBdf2] {
        for reltol in [1e-3, 1e-4] {
            let mut b = Bench::new();
            (b.c.options.method, b.c.options.reltol) = (method, reltol);
            let a = b.node("a");
            b.cap(a, 0, 1.0 / TAU / 1e6);
            b.l(a, 0, 1.0 / TAU / 1e6);
            b.law(&[a, 0], |v, _| (flow((v[0] * v[0] * v[0] / 3.0 - v[0]) * 100.0), flow(zero())));
            b.c.ics.push((a, 0.5));
            let run = b.run(&from_ics(3e-6, 3e-4)).complete();
            let up = run.crossings(a, 0.0, true);
            let period = (up[up.len() - 1] - up[1]) / (up.len() - 2) as f64;
            // Two other simulators agree on the period.
            let fine = (period / 25.92e-6 - 1.0).abs() <= 0.02;
            if !fine {
                wrong.push(format!("{method:?}, reltol {reltol:e}: period {period:e} s instead of 25.92e-6 s"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A switch of 1 ohm closes within nanoseconds and charges 1 pF, a time constant
/// of 1 ps, while everything else is slow.
#[test]
fn a_fast_switch_does_not_overshoot() {
    let mut wrong = Vec::new();
    for method in [Integration::Trapezoidal, Integration::Gear2, Integration::TrBdf2] {
        for steepness in [200.0, 2000.0] {
            let mut b = Bench::new();
            b.c.options.method = method;
            let (control, o, supply) = (b.node("control"), b.node("o"), b.node("supply"));
            b.v(control, 0, sine(1.0, 1e5));
            b.v(supply, 0, Source::dc(1.0));
            b.law(&[supply, o, control], move |v, _| {
                let i = (v[0] - v[1]) * (tanh((v[2] - 0.5) * steepness) * 0.5 + (0.5 + 1e-9));
                (vec![i, -i, zero()], vec![zero(); 3])
            });
            b.cap(o, 0, 1e-12);
            b.r(o, 0, 1e6);
            let e = b.run(&spec(1e-6, 3e-5)).outside(o, -0.01, 1.01);
            wrong.extend(e.map(|e| format!("{method:?}, steepness {steepness}: {e}")));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The first step after the start or a corner has no past to be compared with,
/// but it can be wrong all the same.
#[test]
fn the_first_step_is_accurate() {
    let mut wrong = Vec::new();
    for tau in [1e-8, 3e-8, 1e-7, 3e-7] {
        let mut b = Bench::new();
        let a = b.node("a");
        b.r(a, 0, 1e3);
        b.cap(a, 0, tau / 1e3);
        b.c.ics.push((a, 1.0));
        let error = b.run(&from_ics(1e-6, 1e-4)).complete().error_after(0.0, a, |t| (-t / tau).exp());
        if error > 0.01 {
            wrong.push(format!("time constant {tau:e} s: off by {error:.4} V"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A device may change abruptly without any source having announced a corner.
#[test]
fn a_jump_nobody_announced_is_followed() {
    let mut wrong = Vec::new();
    for tau in [1e-9, 1e-8, 1e-7] {
        let mut b = Bench::new();
        b.c.options.reltol = 1e-4;
        let o = b.node("o");
        let jump = 5.03217e-6;
        b.law(&[o, 0], move |_, now| (flow(D::constant(if now.time > jump { -1e-3 } else { 0.0 })), flow(zero())));
        b.r(o, 0, 1e3);
        b.cap(o, 0, tau / 1e3);
        let run = b.run(&spec(1e-6, 1e-5)).complete();
        let error = run.error_after(0.0, o, |t| if t > jump { -(-(t - jump) / tau).exp_m1() } else { 0.0 });
        if error > 0.01 {
            wrong.push(format!("time constant {tau:e} s: off by {error:.4} V"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Another simulator may ask for two points almost at the same time.
#[test]
fn points_very_close_together_do_no_harm() {
    // A low-pass with a nonlinear load, stopped every half period.
    let build = || {
        let mut b = Bench::new();
        let (a, o) = (b.node("a"), b.node("o"));
        let wave = Wave::Sin { offset: 1.0, amplitude: 0.5, freq: 1e6, delay: 0.0, damping: 0.0, phase: 0.0 };
        b.v(a, 0, Source::wave(wave));
        b.r(a, o, 1e3);
        b.cap(o, 0, 1e-10);
        b.law(&[o, 0], |v, _| (flow(v[0] * v[0] * v[0] * 1e-3), flow(v[0] * v[0] * 2e-11)));
        (b.sim(), o as usize)
    };
    let stops = || (1..20).map(|k| k as f64 * 5e-7);
    let (mut s, o) = build();
    s.start_transient(&spec(1e-9, 1e-5)).unwrap();
    let mut exact = Vec::new();
    for t in stops() {
        advance(&mut s, t);
        exact.push(s.committed()[o]);
    }

    let mut wrong = Vec::new();
    for gap in [1e-9, 1e-12, 1e-15, 1e-18] {
        let (mut s, o) = build();
        s.start_transient(&spec(1e-7, 1e-5)).unwrap();
        for (t, want) in stops().zip(&exact) {
            // At least one unit in the last place later.
            let again = (t + gap).max(f64::from_bits(t.to_bits() + 1));
            let result = [t, again].into_iter().try_for_each(|limit| {
                while s.time() < limit {
                    s.propose(limit)?;
                    s.commit(false);
                }
                Ok::<(), Error>(())
            });
            let got = s.committed()[o];
            let fine = result.is_ok() && (got - want).abs() <= 0.02;
            if !fine {
                let end = result.err().map_or(String::new(), |e| format!(", then {e}"));
                wrong.push(format!("points {gap:e} s apart: {got:e} V instead of {want:.4} V at {t:e} s{end}"));
                break;
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Steps cut short by the caller say nothing about how long a step may be.
#[test]
fn a_step_after_many_short_ones_is_accurate() {
    let mut b = Bench::new();
    let (a, o) = (b.node("a"), b.node("o"));
    let e = b.v(a, 0, external());
    b.r(a, o, 1e3);
    b.cap(o, 0, 1e-11);
    let mut s = b.sim();
    s.start_transient(&spec(1e-6, 1e-4)).unwrap();
    s.set_external(e, 1.0, 1e-9).unwrap();
    advance(&mut s, 1e-9);
    for _ in 0..20 {
        let t = s.time() + 1e-11;
        advance(&mut s, t);
    }
    let t = s.time() + 1e-11;
    s.propose(t).unwrap();
    s.commit(true);
    let (t0, v0) = (s.time(), s.committed()[o as usize]);
    let t1 = s.propose(1e-4).unwrap();
    let want = 1.0 - (1.0 - v0) * (-(t1 - t0) / 1e-8).exp();
    let got = s.proposed().unwrap().1[o as usize];
    assert!((got - want).abs() < 0.01, "{got} V instead of {want} V after a step of {:e} s", t1 - t0);
}

/// A limit within the present instant is reached as the circuit is. Many of them in a row
/// are more than an instant, and a ramp in the meantime is not forgotten: the source's
/// current is that of the ramp as soon as there is one to tell, and never another.
#[test]
fn limits_within_an_instant_neither_move_nor_stop_anything() {
    let mut b = Bench::new();
    let a = b.node("a");
    let e = b.v(a, 0, external());
    b.cap(a, 0, 1e-9);
    let mut s = b.sim();
    s.start_transient(&spec(1e-6, 1e-4)).unwrap();
    advance(&mut s, 5e-5);
    let (start, instant) = (s.time(), sumac_engine::instant(5e-5));
    let length = 8.0 * instant;
    s.set_external(e, 1.0, length).unwrap();
    let mut stood = 0;
    for k in 1..=40 {
        let t = start + 0.23 * instant * k as f64;
        let reached = s.propose(t).unwrap();
        let v = s.proposed().unwrap().1[a as usize];
        assert_eq!(reached, t);
        let right = ((t - start) / length).min(1.0);
        assert!(v <= right + 1e-9 && right - v <= 1.01 * instant / length, "{v} V in place of {right} V at limit {k}");
        stood += (v == s.committed()[a as usize]) as i32;
        s.commit(false);
    }
    assert!(stood >= 28, "{stood} of 40 stood still");
    advance(&mut s, 1e-4);
    assert_eq!(s.committed()[a as usize], 1.0);
}

/// A diode with series resistance hides a low-pass: 1 kohm and 1 nF here. Its
/// state decides the current just as a node of the circuit would.
#[test]
fn states_inside_devices_are_followed() {
    let mut b = Bench::new();
    let a = b.node("a");
    let source = b.v(a, 0, pulse(0.0, 1.0, 1e-6, 1e-8, 1.0, 2.0));
    b.diode(a, 0, &[("is", 1e-30), ("rs", 1e3), ("cjo", 1e-9), ("m", 0.0)]);
    let mut s = b.sim();
    let i = s.branch(source).unwrap();
    let run = Trace::of(&mut s, &spec(1e-5, 1e-4)).complete();
    let want = |t: f64| -(((t - 1e-6) / 1e-8).clamp(0.0, 1.0) - filtered_edge(t - 1e-6, 1e-8, 1e-6)) / 1e3;
    let error = run.error_after(0.0, i, want) / 1e-3;
    assert!(error < 0.005, "current off by {:.2} % of its peak", error * 100.0);
}

/// Small resistors at a high potential carry small currents. Conductance times
/// potential, 4800 A here, is not one of them.
#[test]
fn operating_points_obey_kirchhoffs_law() {
    let mut wrong = Vec::new();
    let mut check = |what: &str, got: f64, want: f64, allowed: f64| {
        let fine = (got - want).abs() <= allowed;
        if !fine {
            wrong.push(format!("{what}: {got} V instead of {want} V"));
        }
    };

    // An input pin with a clamp diode to a 48 V rail: only the leakage of the
    // diode flows, through 10 Mohm.
    let mut b = Bench::new();
    let [supply, rail, pin, x] = ["supply", "rail", "pin", "x"].map(|n| b.node(n));
    b.v(supply, 0, Source::dc(48.0));
    b.r(supply, rail, 0.01);
    b.r(rail, 0, 1e3);
    b.r(pin, x, 1.0);
    b.diode(x, rail, &[("is", 6.427187411113502e-10)]);
    b.r(pin, 0, 1e7);
    check("pin with a clamp diode", b.sim().op().unwrap()[pin as usize], 6.9e-3, 1e-3);

    for (supply, series, load, reltol) in [(48.0, 1.0, 1e6, 1e-3), (5.0, 1e-3, 1e4, 1e-2)] {
        let mut b = Bench::new();
        b.c.options.reltol = reltol;
        let [p, a, k, o] = ["p", "a", "k", "o"].map(|n| b.node(n));
        b.v(p, 0, Source::dc(supply));
        b.r(p, a, series);
        b.diode(a, k, &[("is", 1e-14)]);
        b.r(k, o, series);
        b.r(o, 0, load);
        let i = root(0.0, supply / load, |i| i * (2.0 * series + load) + VT * (i / 1e-14).ln_1p() - supply);
        let got = b.sim().op().unwrap()[o as usize];
        check(&format!("{supply} V through a diode"), got, i * load, 1e-3 * supply);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// An inductor is a short circuit at DC, so 1 V across it can only be an error
/// or a matter of `uic`.
#[test]
fn an_initial_voltage_across_an_inductor_is_refused() {
    let mut b = Bench::new();
    let a = b.node("a");
    let coil = b.l(a, 0, 1e-6);
    b.cap(a, 0, 1e-9);
    b.c.ics.push((a, 1.0));
    let mut s = b.sim();
    let i = s.branch(coil).unwrap() as usize;
    if s.start_transient(&spec(1e-9, 1e-6)).is_ok() {
        let x = s.committed();
        assert!(x[i].abs() < 1.0, "starts with v(a) = {} V and {:e} A in the coil", x[a as usize], x[i]);
    }
}

/// What a caller did during one run must not happen again in the next.
#[test]
fn a_second_run_starts_afresh() {
    let mut b = Bench::new();
    let a = b.node("a");
    let e = b.v(a, 0, external());
    b.r(a, 0, 1e3);
    let mut s = b.sim();
    s.start_transient(&spec(1e-8, 1e-6)).unwrap();
    advance(&mut s, 5e-7);
    s.set_external(e, 1.0, 1e-9).unwrap();
    advance(&mut s, 1e-6);
    s.start_transient(&spec(1e-8, 1e-6)).unwrap();
    let start = s.committed()[a as usize];
    advance(&mut s, 1e-6);
    let end = s.committed()[a as usize];
    assert_eq!(start, end, "nobody touched the source during the second run");
    assert_eq!(s.op().unwrap()[a as usize], end);
}

/// Outputs of digital blocks count for the operating point, too: a mixed-signal
/// run starts by solving both sides in turn until they agree.
#[test]
fn an_operating_point_follows_external_sources() {
    let mut b = Bench::new();
    let a = b.node("a");
    let e = b.v(a, 0, external());
    b.r(a, 0, 1e3);
    let mut s = b.sim();
    for value in [1.0, 2.0, 0.5] {
        s.set_external(e, value, 1e-9).unwrap();
        assert_eq!(s.op().unwrap()[a as usize], value);
    }
    s.start_transient(&spec(1e-8, 1e-6)).unwrap();
    assert_eq!(s.committed()[a as usize], 0.5);
}

/// A request that is refused must not change the circuit.
#[test]
fn a_refused_sweep_leaves_no_trace() {
    let mut b = Bench::new();
    let a = b.node("a");
    let source = b.v(a, 0, Source::dc(1.0));
    b.r(a, 0, 1e3);
    let mut s = b.sim();
    let sweep = |dev| Sweep { target: SweepTarget::Source(dev), start: 5.0, stop: 6.0, step: 1.0 };
    let resistor = source + 1;
    assert!(s.dc_sweep(&[sweep(source), sweep(resistor)], |_, _| ()).is_err());
    assert_eq!(s.op().unwrap()[a as usize], 1.0);
}

/// Noise that the input cannot cause is infinite when referred to it.
#[test]
fn noise_has_no_equivalent_at_an_input_without_effect() {
    let mut b = Bench::new();
    let (i, o) = (b.node("i"), b.node("o"));
    let source = b.v(i, 0, Source::dc(1.0));
    b.r(i, 0, 1e3);
    b.r(o, 0, 1e3);
    let report = b.sim().noise((o, 0), source, SweepScale::Decade, 3, 1.0, 1e6, |_| ()).unwrap();
    assert!(report.input.is_infinite(), "{}", report.input);
}

/// A digital simulator writes a whole bus at one moment, though perhaps only one
/// line changes. The circuit cannot tell, so the steps must be the same.
#[test]
fn many_sources_may_be_set_at_the_same_time() {
    let first_step = |calls: usize| {
        let mut b = Bench::new();
        let sum = b.node("sum");
        b.cap(sum, 0, 1e-12);
        let mut bus = Vec::new();
        for k in 0..16 {
            let line = b.node(&format!("line{k}"));
            bus.push(b.v(line, 0, external()));
            b.r(line, sum, 1.6e4);
        }
        let mut s = b.sim();
        s.start_transient(&spec(1e-8, 1e-6)).unwrap();
        advance(&mut s, 5e-7);
        for (k, &line) in bus[..calls].iter().enumerate() {
            let value = if k == 0 { 1.0 } else { 0.0 };
            s.set_external(line, value, 1e-10).unwrap();
        }
        s.propose(1e-6).unwrap() - s.time()
    };
    let (one, all) = (first_step(1), first_step(16));
    assert!(all > 0.5 * one, "first step {all:e} s after 16 calls, {one:e} s after one");
}

/// A load settles in 40 fs. One step could cross the whole 500 ps ramp, with
/// both stages already on the settled line. Then its ends were right to 1 nV
/// but the straight line between them missed 142 uV, at both ends of the ramp.
#[test]
fn the_lines_follow_both_corners_of_an_external_ramp() {
    let (edge, stop, tau) = (50e-9, 55e-9, 20.0 * 2e-15);
    let (slow, fast) = (500e-12, 1e-12);
    for bus in [vec![(0.0, slow)], vec![(1.8, slow)], vec![(0.0, fast)], vec![(1.8, fast)],
                vec![(0.0, slow), (1.8, fast)], vec![(1.8, fast), (0.0, slow)]] {
        let mut b = Bench::new();
        (b.c.options.reltol, b.c.options.vntol, b.c.options.abstol) = (1e-5, 1e-8, 1e-13);
        let allowance = 1.8 * b.c.options.reltol * b.c.options.trtol;
        let mut changes = Vec::new();
        let mut loads = Vec::new();
        for (k, &(initial, length)) in bus.iter().enumerate() {
            let a = b.node(&format!("bit{k}"));
            let o = b.node(&format!("load{k}"));
            let src = b.v(a, 0, Source::wave(Wave::External { initial }));
            b.r(a, o, 20.0);
            b.cap(o, 0, 2e-15);
            changes.push((src, 1.8 - initial, length));
            loads.push(o as usize);
        }
        let mut s = b.sim();
        s.start_transient(&spec(slow, stop)).unwrap();
        advance(&mut s, edge);
        // Changing a source must discard a proposal under the old drive.
        s.propose(stop).unwrap();
        if let [(id, value, ramp)] = changes[..] {
            s.set_external(id, value, ramp).unwrap();
        } else {
            s.set_externals(&changes).unwrap();
        }
        let mut longest = 0.0_f64;
        while s.time() < stop {
            let t = s.time();
            let next = s.propose(stop).unwrap();
            let x = s.committed();
            let y = s.proposed().unwrap().1;
            for (&o, &(initial, length)) in loads.iter().zip(&bus) {
                // The 1 ps slew excites a 72 mV bend. Check it to the transient
                // tolerance of the full swing and the original fixture to 1 uV.
                let limit = if length == slow { 1e-6 } else { allowance };
                for k in 1..=100 {
                    let part = k as f64 / 100.0;
                    let at = t - edge + (next - t) * part;
                    let want = initial + (1.8 - 2.0 * initial) * filtered_edge(at, length, tau);
                    let got = x[o] + part * (y[o] - x[o]);
                    assert!((got - want).abs() < limit, "{bus:?} load {o}, {at:e} s into edge: {got} V instead of {want} V");
                }
            }
            longest = longest.max(next - t);
            s.commit(false);
        }
        assert!(longest > 0.99 * slow, "the bound outlasted the edge");
        assert!(s.warnings().is_empty(), "{:?}", s.warnings());
    }
}

/// A host overwrites a proposed step halfway through a rise, then holds
/// the driver where it is. The load still has to catch up with that level.
#[test]
fn stopping_an_external_ramp_is_itself_a_corner() {
    let mut b = Bench::new();
    (b.c.options.reltol, b.c.options.vntol, b.c.options.abstol) = (1e-5, 1e-8, 1e-13);
    let (a, o) = (b.node("bit"), b.node("load"));
    let src = b.v(a, 0, external());
    b.r(a, o, 20.0);
    b.cap(o, 0, 2e-15);
    let mut s = b.sim();
    s.start_transient(&spec(500e-12, 51e-9)).unwrap();
    advance(&mut s, 50e-9);
    s.set_external(src, 1.8, 1e-9).unwrap();
    let cut = 50.5e-9;
    advance(&mut s, cut);
    let goal = s.committed()[a as usize];
    let lag = goal - s.committed()[o as usize];
    assert!((lag - 72e-6).abs() < 1e-9);
    s.propose(51e-9).unwrap();
    s.set_external(src, 0.0, 1e-9).unwrap();
    s.set_external(src, goal, 1e-9).unwrap();
    while s.time() < 51e-9 {
        let t = s.time();
        let next = s.propose(51e-9).unwrap();
        let mid = 0.5 * (s.committed()[o as usize] + s.proposed().unwrap().1[o as usize]);
        let want = goal - lag * (-((t - cut) + (next - cut)) / (2.0 * 40e-15)).exp();
        assert!((mid - want).abs() < 1e-6, "{mid} V instead of {want} V between {t:e} and {next:e}");
        s.commit(false);
    }
}

/// A host computes when a ramp ends, and may get there one rounding after the engine. An order to
/// hold the level is then still given at the end of the ramp, where the load has yet to catch up.
#[test]
fn a_ramp_may_be_held_one_rounding_after_its_end() {
    for late in 0..3 {
        let mut b = Bench::new();
        (b.c.options.reltol, b.c.options.vntol, b.c.options.abstol) = (1e-5, 1e-8, 1e-13);
        let (a, o) = (b.node("bit"), b.node("load"));
        let src = b.v(a, 0, external());
        b.r(a, o, 20.0);
        b.cap(o, 0, 2e-15);
        let mut s = b.sim();
        let (start, length, stop) = (50e-9, 500e-12, 51e-9);
        s.start_transient(&spec(length, stop)).unwrap();
        advance(&mut s, start);
        s.set_external(src, 1.8, length).unwrap();
        let end = f64::from_bits((start + length).to_bits() + late);
        advance(&mut s, end);
        s.set_external(src, 1.8, length).unwrap();
        let lag = 1.8 / length * 40e-15;
        while s.time() < stop {
            let (t, before) = (s.time(), s.committed()[o as usize]);
            let next = s.propose(stop).unwrap();
            let mid = 0.5 * (before + s.proposed().unwrap().1[o as usize]);
            let want = 1.8 - lag * (-((t - end) + (next - end)) / (2.0 * 40e-15)).exp();
            assert!((mid - want).abs() < 1e-6, "{late} roundings late: {mid} V instead of {want} V from {t:e} to {next:e}");
            s.commit(false);
        }
    }
}

/// The first step after the start of a ramp is short because of the ramp, also where the engine would
/// have gone on with the longest step allowed. It counts as one that begins anew.
#[test]
fn a_step_that_a_ramp_keeps_short_counts_as_one_after_a_corner() {
    let mut b = Bench::new();
    let (a, o) = (b.node("bit"), b.node("load"));
    let src = b.v(a, 0, external());
    b.r(a, o, 20.0);
    b.cap(o, 0, 2e-15);
    let mut s = b.sim();
    let (longest, start) = (500e-12, 50e-9);
    s.start_transient(&spec(longest, 60e-9)).unwrap();
    advance(&mut s, start);
    let before = s.stats();
    // Longer than the longest step, so that no corner is near.
    s.set_external(src, 1.8, 5e-9).unwrap();
    let step = s.propose(60e-9).unwrap() - start;
    s.commit(false);
    let after = s.stats();
    assert!(step < 0.1 * longest, "{step:e} s");
    let counted = |by: SetBy| after.set_by[by as usize] - before.set_by[by as usize];
    assert_eq!((counted(SetBy::Restart), counted(SetBy::Longest)), (1, 0));
    assert_eq!(after.set_by.iter().sum::<u64>(), after.accepted);
}

/// What counts at a write is how much the slope changes. A controller that follows a smooth curve
/// with one ramp after the other changes it little: that costs 5.4 steps for each write here, and
/// 8.0 if every ramp counts with all of its slope.
#[test]
fn ramps_that_follow_a_smooth_curve_cost_few_steps() {
    let mut b = Bench::new();
    let (a, o) = (b.node("in"), b.node("out"));
    let src = b.v(a, 0, external());
    b.r(a, o, 1e3);
    b.cap(o, 0, 10e-9);
    let mut s = b.sim();
    let (period, writes) = (1e-6, 300);
    s.start_transient(&spec(period, writes as f64 * period)).unwrap();
    for k in 0..writes {
        s.set_external(src, (0.02 * std::f64::consts::PI * k as f64).sin(), period).unwrap();
        advance(&mut s, (k + 1) as f64 * period);
    }
    let steps = s.stats().accepted;
    assert!(steps < 2000, "{steps} steps for {writes} writes");
}

/// Compare the lines on the union of two independent grids. Give the
/// tabulated source a short first step at each corner, the external one none.
#[test]
fn an_external_ramp_agrees_with_a_resolved_table() {
    let (start, length, stop) = (50e-9, 500e-12, 51e-9);
    let end = start + length;
    let sample = |table| {
        let mut b = Bench::new();
        (b.c.options.reltol, b.c.options.vntol, b.c.options.abstol) = (1e-5, 1e-8, 1e-13);
        let (a, o) = (b.node("bit"), b.node("load"));
        let src = if table {
            let points = vec![(0.0, 0.0), (start, 0.0), (end, 1.8)];
            Source::wave(Wave::Pwl { points, delay: 0.0, repeat_from: None })
        } else {
            external()
        };
        let driver = b.v(a, 0, src);
        b.r(a, o, 20.0);
        b.cap(o, 0, 2e-15);
        let mut s = b.sim();
        s.start_transient(&spec(length, stop)).unwrap();
        advance(&mut s, start);
        if !table {
            s.set_external(driver, 1.8, length).unwrap();
        }
        let mut rows = vec![(start, s.committed()[o as usize])];
        while s.time() < stop {
            let t = s.time();
            let limit = if table && (t == start || t == end) { t + 5e-15 } else { stop };
            let next = s.propose(limit).unwrap();
            s.commit(false);
            rows.push((next, s.committed()[o as usize]));
        }
        rows
    };
    let (host, table) = (sample(false), sample(true));
    for (points, other) in [(&host, &table), (&table, &host)] {
        for &(t, v) in &points[1..] {
            let k = other.partition_point(|p| p.0 < t);
            let ((a, x), (b, y)) = (other[k - 1], other[k]);
            let line = x + (y - x) * ((t - a) / (b - a));
            assert!((line - v).abs() < 1e-6, "{line} V and {v} V at {t:e} s");
        }
    }
}

/// A caller may try a step and discard it. Whoever looks only at committed
/// points must not be able to tell.
#[test]
fn discarded_proposals_leave_no_trace() {
    let run = |fickle: bool| {
        let mut b = Bench::new();
        let (a, o) = (b.node("a"), b.node("o"));
        b.v(a, 0, sine(1.0, 1e6));
        b.r(a, o, 1e3);
        b.cap(o, 0, 1e-10);
        b.law(&[o, 0], |v, _| (flow(v[0] * v[0] * v[0] * 1e-3), flow(v[0] * v[0] * 2e-11)));
        let mut s = b.sim();
        s.start_transient(&spec(1e-7, 1e-5)).unwrap();
        let mut points = Vec::new();
        while s.time() < 1e-5 {
            if fickle {
                let t = s.propose(1e-5).unwrap();
                s.propose(s.time() + 0.4 * (t - s.time())).unwrap();
            }
            s.propose(1e-5).unwrap();
            s.commit(false);
            points.push((s.time(), s.committed()[o as usize]));
        }
        points
    };
    let (plain, fickle) = (run(false), run(true));
    let same = plain.iter().zip(&fickle).take_while(|(p, q)| p == q).count();
    assert!(plain == fickle, "the same up to point {same} of {}; {} points with trials", plain.len(), fickle.len());
}

/// A switch with hysteresis stays closed on the way down until 0.4 V.
#[test]
fn a_sweep_carries_the_state_of_switches_along() {
    let mut b = Bench::new();
    let [control, up, o] = ["control", "up", "o"].map(|n| b.node(n));
    let source = b.v(control, 0, Source::dc(0.0));
    b.v(up, 0, Source::dc(1.0));
    b.r(up, o, 1e3);
    b.switch(o, 0, control, 0, &[("vt", 0.5), ("vh", 0.1), ("ron", 1.0), ("roff", 1e9)]);
    let mut s = b.sim();
    let mut closed = |start: f64, stop: f64, step: f64| {
        let mut at = Vec::new();
        let sweep = Sweep { target: SweepTarget::Source(source), start, stop, step };
        s.dc_sweep(&[sweep], |v, x| at.push((v[0], x[o as usize] < 0.5))).unwrap();
        at.iter().find(|(v, _)| (v - 0.5).abs() < 1e-6).unwrap().1
    };
    assert!(!closed(0.0, 1.0, 0.1), "closed at 0.5 V on the way up");
    assert!(closed(1.0, 0.0, -0.1), "open at 0.5 V on the way down");
}

/// However long the steps, a pulse in a source is never skipped.
#[test]
fn a_short_pulse_is_not_lost() {
    let mut b = Bench::new();
    let o = b.node("o");
    b.i(0, o, pulse(0.0, 1.0, 1.0, 1e-12, 4e-12, 100.0));
    b.cap(o, 0, 1e-9);
    b.r(o, 0, 1e12);
    let end = b.run(&spec(1.0, 2.0)).complete().x.last().unwrap()[o as usize];
    assert!((end / 5e-3 - 1.0).abs() < 0.01, "1 A for 5 ps into 1 nF gives {end} V instead of 5 mV");
}

/// A sampled voltage stays while nothing touches it, even as the steps grow a
/// million times longer. Gear's formula carries the last movement on for a few
/// steps, so it is only as good as the tolerance; the trapezoidal rule is exact.
#[test]
fn a_sampled_voltage_is_held() {
    for (method, allowed) in [(Integration::Trapezoidal, 1e-6), (Integration::Gear2, 5e-3)] {
        let mut b = Bench::new();
        b.c.options.method = method;
        let o = b.node("o");
        b.law(&[o, 0], |_, now| {
            let z = (now.time - 5e-9) / 1e-9;
            (flow(D::constant(-1e-3 * (-z * z).exp())), flow(zero()))
        });
        b.cap(o, 0, 1e-12);
        let run = b.run(&TranSpec { step: 1e-10, ..from_ics(1e-5, 1e-3) }).complete();
        let held = run.each().find(|p| p.0 > 1.2e-8).unwrap().1[o as usize];
        assert!((held - 1.772).abs() < 0.02, "{method:?}: sampled {held} V");
        let drift = run.x.last().unwrap()[o as usize] - held;
        assert!(drift.abs() < allowed * held, "{method:?}: {held} V drifts by {drift:e} V");
    }
}

/// The body of a transistor in a well at 1.8 V is at 1.8 V too, whether or not
/// anybody says so.
#[test]
fn a_run_may_start_from_initial_conditions_with_transistors() {
    let mut b = Bench::new();
    toy::models(&mut b.c);
    let vdd = b.node("vdd");
    b.v(vdd, 0, Source::dc(1.8));
    b.c.ics.push((vdd, 1.8));
    let ring = [0, 1, 2, 3, 4].map(|k| b.node(&format!("n{k}")));
    for k in 0..5 {
        toy::inverter(&mut b.c, &format!("x{k}"), ring[k], ring[(k + 1) % 5], vdd);
        b.cap(ring[k], 0, 1e-14);
        b.c.ics.push((ring[k], if k % 2 == 0 { 0.0 } else { 1.8 }));
    }
    let run = b.run(&from_ics(1e-9, 5e-9));
    assert!(run.outside(ring[0], -0.3, 2.1).is_none(), "{:?}", run.outside(ring[0], -0.3, 2.1));
}

/// Waking a thread takes longer than evaluating a handful of devices.
#[test]
fn small_circuits_are_solved_on_one_thread() {
    let mut b = Bench::new();
    b.c.options.threads = 0;
    let supply = b.node("supply");
    b.v(supply, 0, Source::dc(1.0));
    for k in 0..16 {
        let a = b.node(&format!("n{k}"));
        b.r(supply, a, 1e3);
        // Every one a batch of its own, like transistors of different sizes.
        b.law(&[a, 0], |v, _| (flow(v[0] * v[0] * 1e-3), flow(zero())));
    }
    let s = b.sim();
    assert_eq!(s.threads(), 1, "for {} unknowns", s.system().len());
}

/// Devices given by a formula, for what the shipped models do not cover, and
/// shorthand for building and running circuits.
mod formula {
    use super::toy::ToyFet;
    use sumac_circuit::{Circuit, Device, DeviceId, Kind, ModelCard, ModelKind, NodeId, Source};
    use sumac_device::{BuildError, DeviceBatch, DeviceBuilder, EvalCx, EvalFlags, EvalOut, System, Topology};
    use sumac_engine::{Simulator, TranSpec};
    use std::collections::HashMap;
    use std::ops::Range;
    use std::sync::Arc;

    /// A value with its derivatives by up to four terminal voltages.
    pub type D = sumac_num::Dual<f64, 4>;
    /// kT/q at 27 degrees Celsius.
    pub const VT: f64 = 1.380649e-23 / 1.602176634e-19 * 300.15;

    /// Current into each terminal, and charge on each, from their voltages.
    type Law = Arc<dyn Fn(&[D], &EvalCx<'_>) -> (Vec<D>, Vec<D>) + Send + Sync>;

    pub fn zero() -> D {
        D::constant(0.0)
    }
    /// The largest of some errors. An invalid number is worse than any other.
    pub fn largest(errors: impl Iterator<Item = f64>) -> f64 {
        errors.fold(0.0, |most, e| if e.is_nan() { f64::INFINITY } else { e.max(most) })
    }
    /// What enters at one terminal leaves at the other.
    pub fn flow(i: D) -> Vec<D> {
        vec![i, -i]
    }
    pub fn tanh(x: D) -> D {
        let t = x.v.tanh();
        x.chain(t, 1.0 - t * t)
    }

    /// Builds the devices that have a law. Each is a batch of its own.
    #[derive(Default)]
    struct Laws(HashMap<String, Law>);

    struct Single {
        topology: Topology,
        law: Law,
    }

    impl DeviceBuilder for Laws {
        fn claims(&self, circuit: &Circuit, dev: DeviceId) -> bool {
            self.0.contains_key(&circuit.devices[dev as usize].name)
        }
        fn build(&self, circuit: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
            for &id in devs {
                let d = &circuit.devices[id as usize];
                let n = d.nodes.len();
                let topology = Topology {
                    devices: vec![id],
                    n_local: n,
                    n_private: 0,
                    index: d.nodes.clone(),
                    jacobian: (0..n * n).map(|k| ((k / n) as u8, (k % n) as u8)).collect(),
                    block: 1,
                    n_limit: 0,
                    n_memory: 0,
                    cost_ns: 20.0,
                };
                sys.batches.push(Box::new(Single { topology, law: self.0[&d.name].clone() }));
            }
            Ok(())
        }
    }

    impl DeviceBatch for Single {
        fn topology(&self) -> &Topology {
            &self.topology
        }
        fn eval(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
            if !blocks.is_empty() {
                let n = self.topology.n_local;
                let voltages = self.topology.index.iter().enumerate().map(|(k, &u)| D::input(cx.x[u as usize], k));
                let (f, q) = (self.law)(&voltages.collect::<Vec<_>>(), cx);
                for r in 0..n {
                    out.f[r] = f[r].v;
                    if cx.derivatives {
                        out.j[r * n..][..n].copy_from_slice(&f[r].d[..n]);
                    }
                    if cx.charges {
                        out.q[r] = q[r].v;
                        if cx.derivatives {
                            out.jc[r * n..][..n].copy_from_slice(&q[r].d[..n]);
                        }
                    }
                }
            }
            EvalFlags::default()
        }
    }

    /// A circuit under construction.
    pub struct Bench {
        pub c: Circuit,
        laws: Laws,
    }

    impl Bench {
        pub fn new() -> Bench {
            let mut c = Circuit::new("");
            c.options.threads = 1;
            Bench { c, laws: Laws::default() }
        }
        pub fn node(&mut self, name: &str) -> NodeId {
            self.c.node(name)
        }
        fn add(&mut self, kind: Kind, letter: &str, nodes: &[NodeId], finish: impl Fn(Device) -> Device) -> DeviceId {
            let name = format!("{letter}{}", self.c.devices.len());
            self.c.add(finish(Device::new(name, kind, nodes))).unwrap()
        }
        pub fn r(&mut self, a: NodeId, b: NodeId, ohms: f64) {
            self.add(Kind::Resistor, "r", &[a, b], |d| d.with("r", ohms));
        }
        pub fn cap(&mut self, a: NodeId, b: NodeId, farads: f64) {
            self.add(Kind::Capacitor, "c", &[a, b], |d| d.with("c", farads));
        }
        pub fn l(&mut self, a: NodeId, b: NodeId, henries: f64) -> DeviceId {
            self.add(Kind::Inductor, "l", &[a, b], |d| d.with("l", henries))
        }
        pub fn v(&mut self, p: NodeId, n: NodeId, source: Source) -> DeviceId {
            self.add(Kind::VSource, "v", &[p, n], |d| d.with_source(source.clone()))
        }
        /// Drives its current out of node `n`, as in SPICE.
        pub fn i(&mut self, p: NodeId, n: NodeId, source: Source) -> DeviceId {
            self.add(Kind::ISource, "i", &[p, n], |d| d.with_source(source.clone()))
        }
        fn modelled(&mut self, kind: Kind, model: ModelKind, letter: &str, nodes: &[NodeId], card: &[(&str, f64)]) {
            let mut params = sumac_circuit::Params::default();
            for (name, value) in card {
                params.set(name, *value);
            }
            let name = format!("model{}", self.c.models.len());
            let model = self.c.add_model(ModelCard { name, kind: model, params });
            self.add(kind, letter, nodes, |d| d.with_model(model));
        }
        pub fn diode(&mut self, anode: NodeId, cathode: NodeId, card: &[(&str, f64)]) {
            self.modelled(Kind::Diode, ModelKind::D, "d", &[anode, cathode], card);
        }
        pub fn switch(&mut self, p: NodeId, n: NodeId, cp: NodeId, cn: NodeId, card: &[(&str, f64)]) {
            self.modelled(Kind::Switch, ModelKind::Sw, "s", &[p, n, cp, cn], card);
        }
        pub fn law(
            &mut self,
            nodes: &[NodeId],
            law: impl Fn(&[D], &EvalCx<'_>) -> (Vec<D>, Vec<D>) + Send + Sync + 'static,
        ) {
            let id = self.add(Kind::BehavioralI, "b", nodes, |d| d);
            self.laws.0.insert(self.c.devices[id as usize].name.clone(), Arc::new(law));
        }

        pub fn sim(self) -> Simulator {
            let mut builders: Vec<&dyn DeviceBuilder> = vec![&self.laws, &ToyFet];
            builders.extend(sumac_models::builders());
            Simulator::new(self.c, &builders).unwrap()
        }
        pub fn run(self, spec: &TranSpec) -> Trace {
            Trace::of(&mut self.sim(), spec)
        }
    }

    /// Every committed point of a run, and why it ended early if it did.
    pub struct Trace {
        pub t: Vec<f64>,
        pub x: Vec<Vec<f64>>,
        stopped: Option<String>,
    }

    impl Trace {
        pub fn of(s: &mut Simulator, spec: &TranSpec) -> Trace {
            let (mut t, mut x) = (Vec::new(), Vec::new());
            let result = s.run_transient(spec, |time, all| {
                t.push(time);
                x.push(all.to_vec());
            });
            Trace { t, x, stopped: result.err().map(|e| e.to_string()) }
        }
        #[track_caller]
        pub fn complete(self) -> Trace {
            assert!(self.stopped.is_none(), "{}", self.stopped.unwrap());
            self
        }
        pub fn each(&self) -> impl Iterator<Item = (f64, &Vec<f64>)> {
            self.t.iter().copied().zip(&self.x)
        }
        /// Largest difference from the exact solution at `t` and later.
        pub fn error_after(&self, t: f64, u: u32, exact: impl Fn(f64) -> f64) -> f64 {
            let late = self.each().filter(|p| p.0 >= t);
            largest(late.map(|(t, x)| (x[u as usize] - exact(t)).abs()))
        }
        /// What is wrong, if anything, when `u` must stay between two limits
        /// until the end.
        pub fn outside(&self, u: u32, low: f64, high: f64) -> Option<String> {
            let values = || self.x.iter().map(|x| x[u as usize]);
            let (min, max) = (values().fold(f64::MAX, f64::min), values().fold(f64::MIN, f64::max));
            let end = self.stopped.as_ref().map_or(String::new(), |e| format!(", then {e}"));
            let fine = self.stopped.is_none() && values().all(|v| (low..=high).contains(&v));
            (!fine).then(|| format!("{min:.4e} .. {max:.4e} V, allowed {low:.4} .. {high:.4} V{end}"))
        }
        /// Times at which `u` passes `level`, going up or going down.
        pub fn crossings(&self, u: u32, level: f64, up: bool) -> Vec<f64> {
            let v = |k: usize| self.x[k][u as usize] - level;
            let there = (1..self.t.len()).filter(|&k| (v(k - 1) < 0.0) != (v(k) < 0.0) && (v(k) >= 0.0) == up);
            there.map(|k| self.t[k - 1] + (self.t[k] - self.t[k - 1]) * v(k - 1) / (v(k - 1) - v(k))).collect()
        }
    }
}
