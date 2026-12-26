/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Threshold crossings of voltages that are known exactly.

mod common;
use common::*;
use sumac_circuit::{Circuit, NodeId, Source, Wave, GROUND};
use sumac_cosim::{seconds, tick_at, A2d, Counters, D2a, Logic, Model, Native, Pins, Port, Rails, Settings, Setup, Tick};
use sumac_engine::TranSpec;
use sumac_expr::{BinOp, Expr, Func, Program};
use std::cell::RefCell;
use std::f64::consts::TAU;
use std::rc::Rc;

struct Run {
    /// Times at which the digital input changes, and to what.
    changes: Vec<(Tick, Logic)>,
    /// Greatest difference between the simulated and the exact voltage.
    error: f64,
    counters: Counters,
}

fn run(c: &Circuit, node: NodeId, v: (f64, f64), tolerance: f64, spec: &TranSpec, exact: impl Fn(f64) -> f64) -> Run {
    let mut s = Setup::new(c.clone());
    s.settings = Settings { tolerance, ..s.settings };
    let r = Recorder::default();
    let log = r.log.clone();
    let e = s.engine("dut", Native::new(r)).unwrap();
    s.input(e, "a", A2d::volts(node, v.0, v.1)).unwrap();
    let mut sim = build(s).unwrap();
    let mut error = 0.0f64;
    sim.run(spec, |t, x| error = error.max((x[node as usize] - exact(t)).abs())).unwrap();
    let changes = log.borrow()[1..].to_vec(); // without the state at time 0
    Run { changes, error, counters: sim.counters() }
}

/// All crossings of `v` with hysteresis, found on a fine grid and refined.
fn crossings_of(v: &impl Fn(f64) -> f64, (v_il, v_ih): (f64, f64), stop: f64) -> Vec<(f64, Logic)> {
    let mut found = Vec::new();
    let mut state = if v(0.0) >= v_ih { Logic::L1 } else { Logic::L0 };
    let n = 100_000;
    for k in 0..n {
        let (t0, t1) = (stop * k as f64 / n as f64, stop * (k + 1) as f64 / n as f64);
        if state == Logic::L0 && v(t1) >= v_ih {
            state = Logic::L1;
            found.push((zero_of(|t| v(t) - v_ih, t0, t1), state));
        } else if state == Logic::L1 && v(t1) <= v_il {
            state = Logic::L0;
            found.push((zero_of(|t| v_il - v(t), t0, t1), state));
        }
    }
    found
}

/// Every crossing must be found, none invented, none reported early, and none
/// late by more than the tolerance. Rounding to a whole tick and what the
/// solver's own error does to the crossing are allowed on top.
fn compare(r: &Run, exact: &[(f64, Logic)], v: &impl Fn(f64) -> f64, tolerance: f64) {
    assert_eq!(r.changes.len(), exact.len(), "number of crossings");
    for (k, (&(t, to), &(want, exact_to))) in r.changes.iter().zip(exact).enumerate() {
        assert_eq!(to, exact_to, "crossing {k}");
        let slope = (v(want + 1e-13) - v(want - 1e-13)).abs() / 2e-13;
        let uncertain = r.error / slope;
        let late = seconds(t) - want;
        assert!(
            late >= -0.51e-15 - uncertain && late <= tolerance + 0.51e-15 + uncertain,
            "crossing {k} at {want:e} s is late by {late:e} s; the solver accounts for {uncertain:e} s"
        );
    }
}

#[test]
fn a_sine_wave() {
    let (offset, amplitude, f) = (0.9, 0.8, 97.13e6);
    let v = |t: f64| offset + amplitude * (TAU * f * t).sin();
    let thresholds = (0.6, 1.2);
    let mut c = Circuit::new("");
    let a = c.node("a");
    voltage(&mut c, "v", a, sine(offset, amplitude, f));
    let up = ((thresholds.1 - offset) / amplitude).asin() / TAU;
    let down = 0.5 - ((thresholds.0 - offset) / amplitude).asin() / TAU;
    let edges = |k: usize| [((k as f64 + up) / f, Logic::L1), ((k as f64 + down) / f, Logic::L0)];
    let exact: Vec<_> = (0..97).flat_map(edges).collect();
    for tolerance in [1e-15, 10e-15, 1e-12, 10e-12] {
        let r = run(&c, a, thresholds, tolerance, &spec(1e-9, 97.0 / f), v);
        assert!(r.error < 1e-12, "a source should be exact but for rounding, not off by {} V", r.error);
        compare(&r, &exact, &v, tolerance);
        // One solution to see the crossing, and three more to end at it.
        assert!(r.counters.cuts <= 7 * r.counters.crossings / 2, "{:?}", r.counters);
    }
}

/// With a tolerance as coarse as the steps, most of them could end where they are. The
/// time of a crossing within them is only an estimate, though, and has to leave room
/// for its own error.
#[test]
fn a_coarse_tolerance_is_kept_too() {
    let mut c = Circuit::new("");
    let a = c.node("a");
    voltage(&mut c, "v", a, sine(0.0, 1.0, 97.13e6));
    let v = |t: f64| (TAU * 97.13e6 * t).sin();
    for thresholds in [(-0.3, 0.5), (0.2, 0.7), (-0.8, 0.1)] {
        let exact = crossings_of(&v, thresholds, 5e-6);
        assert!(exact.len() > 900);
        for tolerance in [0.05e-9, 0.1e-9, 0.2e-9, 0.3e-9, 0.4e-9] {
            let r = run(&c, a, thresholds, tolerance, &spec(1e-9, 5e-6), v);
            compare(&r, &exact, &v, tolerance);
        }
    }
}

/// The tips of a sine wave are beyond a threshold for a shorter time than one step
/// takes, so often neither end of a step shows anything.
#[test]
fn a_peak_within_a_step_is_not_overlooked() {
    let mut c = Circuit::new("");
    let a = c.node("a");
    voltage(&mut c, "v", a, sine(0.0, 1.0, 97.13e6));
    let v = |t: f64| (TAU * 97.13e6 * t).sin();
    for (thresholds, step) in [((0.9, 0.975), 1e-9), ((0.99, 0.998), 0.33e-9), ((-0.998, -0.99), 0.33e-9)] {
        let exact = crossings_of(&v, thresholds, 1e-6);
        assert!(exact.len() >= 194);
        let r = run(&c, a, thresholds, 10e-15, &spec(step, 1e-6), v);
        compare(&r, &exact, &v, 10e-15);
    }
}

/// The thresholds follow a supply that rises from -0.5 V to 1 V within 10 ns. The input
/// rises with it and lies between them before and after, but at the moment at which the
/// supply is zero, both thresholds meet at 0 V, and the input is clearly above or below.
/// It has to notice, however long the analog steps are.
#[test]
fn a_supply_that_changes_sign_within_a_step() {
    for (offset, before, after) in [(2e-3, Logic::L0, Logic::L1), (-2e-3, Logic::L1, Logic::L0)] {
        for step in [10e-9, 3e-9, 1e-9, 0.1e-9] {
            let mut c = Circuit::new("");
            let (a, vdd) = (c.node("a"), c.node("vdd"));
            let ramp = |from: f64, to: f64| points(&[(0.0, from), (100e-9, from), (110e-9, to)]);
            voltage(&mut c, "vdd", vdd, ramp(-0.5, 1.0));
            voltage(&mut c, "va", a, ramp(-0.25 + offset, 0.5 + offset));
            let mut s = Setup::new(c);
            let r = Recorder::default();
            let log = r.log.clone();
            let e = s.engine("dut", Native::new(r)).unwrap();
            s.input(e, "a", A2d::ratio(a, Rails::nodes(GROUND, vdd), 0.3, 0.7).initial(before)).unwrap();
            build(s).unwrap().run(&spec(step, 500e-9), |_, _| {}).unwrap();
            // For a 1 the voltage has to pass 30 % of the negative supply, for a 0 it is 70 %.
            let meets = 100e-9 + 10e-9 * (0.1 - offset.abs()) / 0.3;
            let log = log.borrow();
            assert_eq!(log.iter().map(|l| l.1).collect::<Vec<_>>(), [before, after], "steps of {step:e} s");
            let late = seconds(log[1].0) - meets;
            assert!((-0.6e-15..=10.6e-15).contains(&late), "{late:e} s late with steps of {step:e} s");
        }
    }
}

/// With a supply the wrong way round the thresholds have changed places. That must not
/// show, neither in the crossings nor in the work it takes to find them.
#[test]
fn a_reversed_supply_takes_no_more_work() {
    let mut c = Circuit::new("");
    let (a, b) = (c.node("a"), c.node("b"));
    voltage(&mut c, "v", a, sine(0.5, 0.5, 20.3e6));
    resistor(&mut c, "r", a, b, 1e3);
    capacitor(&mut c, "c", b, 0, 1e-12);
    let run = |low: f64, high: f64| {
        let mut s = Setup::new(c.clone());
        let r = Recorder::default();
        let log = r.log.clone();
        let e = s.engine("dut", Native::new(r)).unwrap();
        s.input(e, "a", A2d::ratio(b, Rails::volts(low, high), 0.25, 0.75)).unwrap();
        let mut sim = build(s).unwrap();
        sim.run(&spec(5e-9, 1e-6), |_, _| {}).unwrap();
        let log = log.borrow().clone();
        (log, sim.counters())
    };
    let (straight, reversed) = (run(0.0, 1.0), run(1.0, 0.0));
    assert!(straight.1.crossings >= 40);
    assert_eq!(straight, reversed);
}

#[test]
fn an_rc_low_pass_driven_by_a_ramp() {
    // 1 V in 100 ns into 10 ns.
    let (tau, slope) = (10e-9, 1e7);
    let v = |t: f64| slope * (t - tau * (1.0 - (-t / tau).exp()));
    let mut c = exact("");
    let (a, b) = (c.node("in"), c.node("out"));
    voltage(&mut c, "v", a, points(&[(0.0, 0.0), (100e-9, 1.0)]));
    resistor(&mut c, "r", a, b, 1e3);
    capacitor(&mut c, "c", b, 0, 10e-12);
    for threshold in [0.01, 0.1, 0.5, 0.8] {
        let r = run(&c, b, (0.0, threshold), 10e-15, &spec(1e-9, 100e-9), v);
        assert!(r.error < 10e-6, "solver error {} V", r.error);
        compare(&r, &[(zero_of(|t| v(t) - threshold, 0.0, 100e-9), Logic::L1)], &v, 10e-15);
    }
}

#[test]
fn an_rc_low_pass_driven_by_a_sine() {
    let (tau, f, stop) = (10e-9, 20e6, 1e-6);
    let w = TAU * f;
    let g = 1.0 / (1.0 + w * w * tau * tau);
    // Forced response, plus the transient from the operating point.
    let v = |t: f64| 0.5 + 0.5 * g * ((w * t).sin() - w * tau * (w * t).cos() + w * tau * (-t / tau).exp());
    let mut c = exact("");
    let (a, b) = (c.node("in"), c.node("out"));
    voltage(&mut c, "v", a, sine(0.5, 0.5, f));
    resistor(&mut c, "r", a, b, 1e3);
    capacitor(&mut c, "c", b, 0, 10e-12);
    let exact = crossings_of(&v, (0.4, 0.6), stop);
    assert_eq!(exact.len(), 40);
    let r = run(&c, b, (0.4, 0.6), 10e-15, &spec(1e-9, stop), v);
    assert!(r.error < 100e-6, "solver error {} V", r.error);
    compare(&r, &exact, &v, 10e-15);
}

/// When which signal has become what.
type Notes = Rc<RefCell<Vec<(Tick, &'static str, Logic)>>>;

/// Its output becomes 1 at a given time. Notes that and its input.
#[derive(Clone)]
struct Once {
    at: Tick,
    log: Notes,
}

impl Model for Once {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("a", 1), Port::output("q", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        let (now, mut log) = (pins.now(), self.log.borrow_mut());
        if pins.first() {
            log.clear();
            pins.wake_at(self.at);
        }
        if pins.changed(0) {
            log.push((now, "a", pins.logic(0)));
        }
        if now == self.at && !pins.high(1) {
            pins.set(1, true);
            log.push((now, "q", Logic::L1));
        }
    }
}

/// Two sine waves in one, of 1 GHz and 2 GHz and beginning at 20 ns. After ten periods the
/// sum is zero, and it is at the only point in between at which the solver looks if it
/// takes them in one step.
struct Blind {
    second: f64,
    /// When it passes 0.5 V on its way up and 0.3 V on its way down, in ns after 20 ns.
    rises: f64,
    falls: f64,
}

impl Blind {
    fn new() -> Blind {
        let harmonic = |k: f64, t: f64| (k * TAU * t).sin();
        let blind_spot = 10.0 * (1.0 - 0.5f64.sqrt());
        let second = -harmonic(1.0, blind_spot) / harmonic(2.0, blind_spot);
        let value = |t: f64| harmonic(1.0, t) + second * harmonic(2.0, t);
        let rises = zero_of(|t| value(t) - 0.5, 0.05, 0.3);
        let falls = zero_of(|t| 0.3 - value(t), 0.4, 0.6);
        Blind { second, rises, falls }
    }

    /// Run a circuit that has this wave at `n` with an engine that watches it and changes its
    /// output 0.4 ns after the beginning.
    fn watch(&self, mut c: Circuit, n: NodeId, kind: usize) -> (Notes, Counters, Vec<String>) {
        let q = c.node("q");
        let mut s = Setup::new(c);
        let log = Notes::default();
        let engine = Native::new(Once { at: 20_400_000, log: log.clone() });
        let blind = |engine| Claiming::new(engine, |info| info.lookahead = false);
        let e = match kind {
            0 => s.engine("dut", engine),
            1 => s.engine("dut", blind(engine)),
            _ => s.engine("dut", Eager(blind(engine))),
        };
        let e = e.unwrap();
        s.input(e, "a", A2d::volts(n, 0.3, 0.5)).unwrap();
        s.output(e, "q", D2a::volts(q, 0.0, 1.0)).unwrap();
        let mut sim = build(s).unwrap();
        sim.run(&spec(10e-9, 1e-6), |_, _| {}).unwrap();
        (log, sim.counters(), sim.warnings().to_vec())
    }
}

/// No step is so long that the wave of a source passes a threshold in it unseen.
#[test]
fn a_wave_of_a_source_is_seen_when_it_crosses() {
    for kind in 0..3 {
        let mut c = exact("");
        let (n, m) = (c.node("n"), c.node("m"));
        let blind = Blind::new();
        let wave = |amplitude, freq| {
            Source::wave(Wave::Sin { offset: 0.0, amplitude, freq, delay: 20e-9, damping: 0.0, phase: 0.0 })
        };
        voltage(&mut c, "v1", m, wave(1.0, 1e9));
        let second = sumac_circuit::Device::new("v2", sumac_circuit::Kind::VSource, &[n, m]);
        c.add(second.with_source(wave(blind.second, 2e9))).unwrap();
        let (log, counters, warnings) = blind.watch(c, n, kind);
        assert_eq!((counters.late_events, warnings.len()), (0, 0), "{counters:?}, {warnings:?}");
        let log = log.borrow();
        let at = |t: f64| 20_000_000 + tick_at(t / 1e9);
        let mut seen = log.iter().filter(|l| l.1 == "a");
        for (t, to) in [(blind.rises, Logic::L1), (blind.falls, Logic::L0)] {
            let seen = seen.next().unwrap();
            assert!((at(t)..at(t) + 11).contains(&seen.0) && seen.2 == to, "{seen:?}, not {}", at(t));
        }
    }
}

/// Now and then a step has to be solved again because an engine has changed an
/// output within it, and only the shorter step shows a crossing: the engine has
/// already run past it. Here a behavioural source makes the wave out of a ramp, so
/// no one knows that it is one: the first step takes ten periods, and is exact where
/// the solver looks. The input must not be lost, nor go unnoticed.
#[test]
fn a_crossing_that_only_a_repeated_step_shows_is_late_but_not_lost() {
    for kind in 0..3 {
        let mut c = exact("");
        let (n, r) = (c.node("n"), c.node("r"));
        let blind = Blind::new();
        // One volt per nanosecond.
        voltage(&mut c, "vr", r, points(&[(0.0, 0.0), (20e-9, 0.0), (1e-6, 980.0)]));
        let harmonic = |k: f64| Expr::call1(Func::Sin, Expr::bin(BinOp::Mul, Expr::Num(k * TAU), Expr::Var(0)));
        let sum = Expr::bin(BinOp::Add, harmonic(1.0), Expr::bin(BinOp::Mul, Expr::Num(blind.second), harmonic(2.0)));
        let mut wave = sumac_circuit::Device::new("b1", sumac_circuit::Kind::BehavioralV, &[n, GROUND]);
        let inputs = vec![sumac_circuit::Quantity::Voltage(r)];
        wave.behavior = Some(sumac_circuit::Behavior { program: Program::new(sum, 1), inputs, resistance: None });
        c.add(wave).unwrap();
        let (log, counters, warnings) = blind.watch(c, n, kind);
        let late = 400_000 - (1e6 * blind.rises) as Tick;
        assert_eq!(counters.late_events, 1);
        assert!((late - 10..=late).contains(&counters.max_lateness), "{counters:?}, not {late}");
        let log = log.borrow();
        assert_eq!(log[..2], [(20_400_000, "q", Logic::L1), (20_400_000, "a", Logic::L1)]);
        let falls = 20_000_000 + tick_at(blind.falls / 1e9);
        assert!((falls..falls + 11).contains(&log[2].0) && log[2].2 == Logic::L0, "{:?}, not {falls}", log[2]);
        let why = format!("dut.a changed at {:.3}", 20.0 + blind.rises);
        assert!(warnings.len() == 1 && warnings[0].starts_with(&why) && warnings[0].contains("only at 20.4 ns"), "{warnings:?}");
    }
}

/// A node between two diodes with a negative conductance and nothing that stores charge
/// jumps from one to the other when the current into it passes what the diode can lose.
/// To the engine that is one edge, at that instant, whatever steps led there.
#[test]
fn a_node_that_jumps() {
    let mut c = Circuit::new("");
    let p = c.node("p");
    let mut params = sumac_circuit::Params::default();
    params.set("is", 1e-14);
    let card = sumac_circuit::ModelCard { name: "dm".into(), kind: sumac_circuit::ModelKind::D, params };
    let diode = c.add_model(card);
    let device = |name: &str, kind, nodes: &[NodeId]| sumac_circuit::Device::new(name, kind, nodes);
    use sumac_circuit::Kind::{Diode, ISource, Vccs};
    c.add(device("i1", ISource, &[0, p]).with_source(sine(0.0, 1e-3, 1e7))).unwrap();
    c.add(device("g1", Vccs, &[p, 0, p, 0]).with("gain", -1e-3)).unwrap();
    c.add(device("d1", Diode, &[p, 0]).with_model(diode)).unwrap();
    c.add(device("d2", Diode, &[0, p]).with_model(diode)).unwrap();
    let vt = 1.380649e-23 * 300.15 / 1.602176634e-19;
    let fold = vt * (1e-3 * vt / 1e-14f64).ln() - vt;
    for tolerance in [1e-12, 1e-10] {
        let r = run(&c, p, (-0.2, 0.2), tolerance, &spec(1e-9, 4e-7), |_| 0.0);
        // The first jump depends on the side on which the node starts.
        let edges: Vec<_> = r.changes.iter().filter(|e| e.0 > tick_at(4e-8)).collect();
        assert_eq!(edges.len(), 7, "{:?}", r.changes);
        for (n, (t, to)) in edges.iter().enumerate() {
            let half = n as f64 * 5e-8 + 5e-8;
            let right = half + fold.asin() / (TAU * 1e7);
            assert_eq!(*to, if n % 2 == 0 { Logic::L0 } else { Logic::L1 });
            assert!((seconds(*t) - right).abs() < tolerance.max(5e-11), "edge {n} at {:e} s, not {right:e} s", seconds(*t));
        }
    }
}
