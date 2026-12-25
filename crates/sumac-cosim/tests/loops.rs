/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Loops through both worlds whose behaviour can be computed by hand.
//!
//! Two effects of finite accuracy are known exactly and allowed for. A crossing
//! is acted upon up to one tolerance late. And the solver starts every edge with
//! one backward Euler step over a tenth of it. That counts the change during this
//! step in full instead of half, so an edge of duration `T` and height `D` moves
//! `D T / 200` more than it should.

mod common;
use common::*;
use sumac_circuit::{Device, Kind, Source, GROUND};
use sumac_cosim::{seconds, A2d, Cosim, D2a, Logic, Model, Native, Pins, Port, Rails, Setup, Tick};
use sumac_engine::TranSpec;
use std::cell::RefCell;
use std::rc::Rc;

/// Times between successive changes of the input, without the first few.
fn intervals(log: &Log, skip: usize) -> Vec<f64> {
    let log = log.borrow();
    log[skip..].windows(2).map(|w| seconds(w[1].0 - w[0].0)).collect()
}
fn mean(v: impl IntoIterator<Item = f64>) -> f64 {
    let (n, sum) = v.into_iter().fold((0, 0.0), |(n, s), v| (n + 1, s + v));
    sum / n as f64
}

/// A capacitor charged and discharged by a constant current that an inverter
/// reverses at the two thresholds.
fn triangle(edge: f64, tolerance: f64) -> (Cosim, Log) {
    let mut c = exact("triangle oscillator");
    let (cap, dir) = (c.node("cap"), c.node("dir"));
    // 100 uA into 1 pF: 1 V in 10 ns.
    capacitor(&mut c, "c", cap, GROUND, 1e-12);
    c.add(Device::new("g", Kind::Vccs, &[GROUND, cap, dir, GROUND]).with("gain", 1e-4)).unwrap();
    c.ics.push((cap, 0.5));
    let mut s = Setup::new(c);
    s.settings.tolerance = tolerance;
    let inverter = Inverter::default();
    let log = inverter.log.clone();
    let e = s.engine("inv", Native::new(inverter)).unwrap();
    s.input(e, "a", A2d::volts(cap, 0.25, 0.75)).unwrap();
    s.output(e, "q", D2a::volts(dir, -1.0, 1.0).edges(edge, edge).resistance(0.0)).unwrap();
    (build(s).unwrap(), log)
}

#[test]
fn a_triangle_oscillator_has_the_period_its_values_give() {
    // During an edge the current passes from one direction to the other, so the
    // voltage returns to where it was: each edge simply adds its duration.
    for (edge, tolerance) in [(1e-12, 2e-15), (1e-12, 1e-12), (100e-12, 10e-15)] {
        let (mut sim, log) = triangle(edge, tolerance);
        sim.run(&spec(1e-9, 1e-6), |_, _| {}).unwrap();
        let t = intervals(&log, 2);
        assert!(t.len() > 190);
        let half = mean(t.iter().copied());
        let error = half - (edge + 0.5 * 10e-9);
        println!("edge {edge:e} s, tolerance {tolerance:e} s: half a period is wrong by {error:e} s");
        // The current changes by twice its value. A delay counts twice too, because
        // the voltage overshoots during it and has to come back.
        assert!(error > -0.011 * edge && error < 2.0 * tolerance + 1e-15);
        assert!(t.iter().all(|t| (t - half).abs() <= 2.0 * tolerance + 1e-15), "jitter: {t:?}");
        assert_eq!(sim.counters().late_events, 0);
    }
}

#[test]
fn an_rc_oscillator_closed_through_an_inverter() {
    let (tau, edge) = (10e-9, 100e-12);
    let mut c = exact("rc oscillator");
    let cap = c.node("cap");
    capacitor(&mut c, "c", cap, GROUND, 1e-12);
    c.ics.push((cap, 0.5));
    let mut s = Setup::new(c);
    let inverter = Inverter::default();
    let log = inverter.log.clone();
    let e = s.engine("inv", Native::new(inverter)).unwrap();
    s.input(e, "a", A2d::volts(cap, 1.0 / 3.0, 2.0 / 3.0)).unwrap();
    // The resistor is that of the output.
    s.output(e, "q", D2a::volts(cap, 0.0, 1.0).edges(edge, edge).resistance(10e3)).unwrap();
    let mut sim = build(s).unwrap();
    sim.run(&spec(1e-9, 1e-6), |_, _| {}).unwrap();
    // Falling from 2/3 V, first behind the edge of the output, then freely.
    let k = -1.0 / edge;
    let after_edge = 1.0 + k * (edge - tau) + (2.0 / 3.0 - 1.0 + k * tau) * (-edge / tau).exp();
    let exact = edge + tau * (3.0 * after_edge).ln();
    let t = intervals(&log, 4);
    let error = mean(t.iter().copied()) - exact;
    println!("half a period of {exact:e} s is wrong by {error:e} s");
    assert!(t.len() > 100);
    // At the threshold the voltage moves at a third of its fastest rate.
    assert!(error.abs() < 3.0 * 0.0055 * edge, "{error:e}");
    assert!((exact - tau * 2f64.ln()).abs() > 40e-12, "the edge makes a visible difference");
}

#[test]
fn a_hysteretic_buck_converter() {
    let (vin, vout, l) = (3.3, 1.2, 1e-6);
    let (low, high, edge) = (0.9, 1.1, 1e-9);
    let mut c = exact("buck");
    let (sw, x, out, sense) = (c.node("sw"), c.node("x"), c.node("out"), c.node("sense"));
    c.add(Device::new("l", Kind::Inductor, &[sw, x]).with("l", l).with("ic", 1.0)).unwrap();
    let ammeter = c.add(Device::new("vs", Kind::VSource, &[x, out]).with_source(Source::dc(0.0))).unwrap();
    voltage(&mut c, "vout", out, Source::dc(vout));
    c.add(Device::new("h", Kind::Ccvs, &[sense, GROUND]).with("gain", 1.0).with_controls(&[ammeter])).unwrap();
    let mut s = Setup::new(c);
    let inverter = Inverter::default();
    let log = inverter.log.clone();
    let e = s.engine("ctl", Native::new(inverter)).unwrap();
    s.input(e, "a", A2d::volts(sense, low, high)).unwrap();
    s.output(e, "q", D2a::volts(sw, 0.0, vin).edges(edge, edge).resistance(0.0)).unwrap();
    let mut sim = build(s).unwrap();
    let mut range = (f64::INFINITY, 0.0f64);
    let mut each = |t: f64, x: &[f64]| {
        if t > 1e-6 {
            range = (range.0.min(x[sense as usize]), range.1.max(x[sense as usize]));
        }
    };
    // The inductor current is given, so there is no operating point to find.
    sim.run(&TranSpec { uic: true, ..spec(10e-9, 20e-6) }, &mut each).unwrap();
    // The current at the end of an edge, and what is left to go from there.
    let during = edge * (0.5 * vin - vout) / l;
    let off = edge + (high + during - low) * l / vout;
    let on = edge + (high - (low + during)) * l / (vin - vout);
    let log = log.borrow();
    let spans = |to: Logic| {
        let pairs = log[4..].windows(2).filter(move |w| w[1].1 == to);
        mean(pairs.map(|w| seconds(w[1].0 - w[0].0)))
    };
    let (off_error, on_error) = (spans(Logic::L0) - off, spans(Logic::L1) - on);
    println!("off for {off:e} s, wrong by {off_error:e} s; on for {on:e} s, wrong by {on_error:e} s");
    assert!(log.len() > 140);
    let (off_limit, on_limit) = (0.0055 * edge * vin / vout, 0.0055 * edge * vin / (vin - vout));
    assert!(off_error.abs() < off_limit && on_error.abs() < on_limit);
    // The furthest the current gets: a parabola until the switch node passes the output.
    let over = 0.5 * edge * (vin - vout) * (vin - vout) / vin / l;
    let under = 0.5 * edge * vout * vout / vin / l;
    assert!((range.1 - high - over).abs() < 50e-6 && (low - under - range.0).abs() < 50e-6, "{range:?}");
}

/// A delay-locked loop. In each cycle it compares the output of a delay line,
/// whose delay is proportional to the control voltage, with the next clock edge,
/// and lets a charge pump correct the voltage in proportion to the error.
#[derive(Clone)]
struct Dll {
    cycle: u64,
    /// Times at which `up` and `down` fall, and rise.
    plan: Vec<(Tick, u32, bool)>,
    errors: Rc<RefCell<Vec<f64>>>,
}

const PERIOD: Tick = 10_000_000; // 10 ns
const OVERLAP: Tick = 500_000;
const DELAY: f64 = 8e-9;
const SLOPE: f64 = 4e-9; // seconds per volt

impl Model for Dll {
    fn ports(&self) -> Vec<Port> {
        vec![Port::real_input("control"), Port::output("up", 1), Port::output("down", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        if pins.first() {
            self.errors.borrow_mut().clear();
        }
        let now = pins.now();
        self.plan.retain(|&(t, id, v)| {
            if t == now {
                pins.set(id, v);
            }
            t != now
        });
        let middle = self.cycle * PERIOD + PERIOD / 2;
        if now == middle {
            // The error of the next edge: how much too early it comes.
            let error = seconds(PERIOD) - (DELAY + SLOPE * pins.real(0));
            self.errors.borrow_mut().push(error);
            let clock = (self.cycle + 1) * PERIOD;
            let output = (clock as f64 - error * 1e15).round() as Tick;
            // Both are on for a while, so that short errors count as fully as long
            // ones.
            let end = clock.max(output) + OVERLAP;
            self.plan.extend([(output, 1, true), (clock, 2, true), (end, 1, false), (end, 2, false)]);
            self.cycle += 1;
        }
        let next = self.plan.iter().map(|p| p.0).min().unwrap_or(Tick::MAX);
        pins.wake_at(next.min(self.cycle * PERIOD + PERIOD / 2));
    }
}

#[test]
fn a_delay_locked_loop_settles_as_computed() {
    for edge in [1e-12, 10e-12, 100e-12] {
        let mut c = exact("dll");
        let (control, up, down) = (c.node("control"), c.node("up"), c.node("down"));
        let (current, capacitance) = (100e-6, 1.25e-12);
        capacitor(&mut c, "c", control, GROUND, capacitance);
        c.add(Device::new("gu", Kind::Vccs, &[GROUND, control, up, GROUND]).with("gain", current)).unwrap();
        c.add(Device::new("gd", Kind::Vccs, &[control, GROUND, down, GROUND]).with("gain", current)).unwrap();
        c.ics.push((control, 0.4));
        let mut s = Setup::new(c);
        let errors = Rc::new(RefCell::new(Vec::new()));
        let e = s.engine("dll", Native::new(Dll { cycle: 0, plan: Vec::new(), errors: errors.clone() })).unwrap();
        s.real_input(e, "control", control, GROUND).unwrap();
        s.output(e, "up", D2a::volts(up, 0.0, 1.0).edges(edge, edge).resistance(0.0)).unwrap();
        s.output(e, "down", D2a::volts(down, 0.0, 1.0).edges(edge, edge).resistance(0.0)).unwrap();
        let mut sim = build(s).unwrap();
        sim.run(&spec(1e-9, 300e-9), |_, _| {}).unwrap();
        let errors = errors.borrow();
        assert_eq!(errors.len(), 30);
        // 0.4 V is 0.1 V too little.
        assert!((errors[0] - 400e-12).abs() < 1e-18);
        // Each cycle removes the same part of the error.
        let gain = SLOPE * current / capacitance;
        assert!((gain - 0.32).abs() < 1e-12);
        let worst = errors.windows(2).map(|w| (w[1] - (1.0 - gain) * w[0]).abs()).fold(0.0, f64::max);
        println!("edges of {edge:e} s: a cycle is wrong by up to {worst:e} s, the last error is {:e} s", errors[29]);
        // The edges of both pulses come in pairs, and what the solver adds to one it
        // takes from the other; but not exactly if they overlap.
        let limit = gain * 0.0055 * edge + 1e-15;
        assert!(worst < limit && errors[29].abs() < 2.0 * limit / gain);
    }
}

/// Successive approximation: tries one bit per clock, most significant first.
#[derive(Clone)]
struct Sar {
    bits: u32,
    /// Bit being tried, counted from the most significant one.
    bit: u32,
    code: u64,
    codes: Rc<RefCell<Vec<u64>>>,
}

impl Model for Sar {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("above", 1), Port::output("dac", self.bits)]
    }
    fn act(&mut self, pins: &mut Pins) {
        const CLOCK: Tick = 2_000_000;
        if pins.first() {
            self.codes.borrow_mut().clear();
        } else if !pins.now().is_multiple_of(CLOCK) {
            return pins.wake_at(pins.now().next_multiple_of(CLOCK));
        } else {
            // The input is above the present trial: keep the bit.
            if !pins.high(0) {
                self.code &= !(1 << (self.bits - 1 - self.bit));
            }
            self.bit += 1;
            if self.bit == self.bits {
                self.codes.borrow_mut().push(self.code);
                (self.bit, self.code) = (0, 0);
            }
        }
        self.code |= 1 << (self.bits - 1 - self.bit);
        pins.set_word(1, self.bits, self.code);
        pins.wake_at(pins.now() + CLOCK);
    }
}

#[test]
fn a_sar_converter_gives_the_right_codes() {
    const BITS: u32 = 8;
    let steps = 1u32 << BITS;
    // Staircase through all kinds of inputs, one per conversion of 16 ns: just
    // below and above some codes, and in between.
    let inputs: Vec<f64> = [0.0, 0.4, 0.999, 1.001, 77.3, 127.999, 128.001, 200.5, 254.999, 255.001, 255.9]
        .into_iter()
        .map(|v| v / steps as f64)
        .collect();
    let conversion = 16e-9;
    let stairs: Vec<(f64, f64)> = inputs
        .iter()
        .enumerate()
        .flat_map(|(k, &v)| [(k as f64 * conversion + 10e-12, v), ((k + 1) as f64 * conversion, v)])
        .collect();
    let mut c = exact("sar");
    let (vin, dac) = (c.node("vin"), c.node("dac"));
    voltage(&mut c, "vin", vin, points(&stairs));
    resistor(&mut c, "unit", dac, GROUND, 100e3);
    let mut s = Setup::new(c);
    let codes = Rc::new(RefCell::new(Vec::new()));
    let e = s.engine("sar", Native::new(Sar { bits: BITS, bit: 0, code: 0, codes: codes.clone() })).unwrap();
    // The output resistances of the bits form the converter: weights 128 to 1, and
    // one more unit to ground.
    for bit in 0..BITS {
        let r = 100e3 / (1 << bit) as f64;
        s.output(e, &format!("dac[{bit}]"), D2a::volts(dac, 0.0, 1.0).resistance(r)).unwrap();
    }
    s.input(e, "above", A2d::ratio(vin, Rails::volts(0.0, 1.0), 0.0, 0.0).against(dac)).unwrap();
    let mut sim = build(s).unwrap();
    sim.run(&spec(1e-9, inputs.len() as f64 * conversion + 1e-12), |_, _| {}).unwrap();
    let want: Vec<u64> = inputs.iter().map(|v| (v * steps as f64) as u64).collect();
    assert_eq!(*codes.borrow(), want);
}
