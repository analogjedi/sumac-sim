/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Between logic levels and voltages: levels, supplies, high impedance, delays.

mod common;
use common::*;
use sumac_circuit::{Circuit, NodeId, GROUND};
use sumac_cosim::*;
use Logic::{L0, L1, X, Z};

const PS: Tick = 1_000;
const NS: Tick = 1_000_000;

/// Voltage of a node at every committed time.
fn waveform(sim: &mut Cosim, node: NodeId, stop: f64) -> Vec<(f64, f64)> {
    let mut w = Vec::new();
    sim.run(&spec(1e-9, stop), |t, x| w.push((t, x[node as usize]))).unwrap();
    w
}
/// The last value before or at `t`.
fn at(w: &[(f64, f64)], t: f64) -> f64 {
    w.iter().rev().find(|p| p.0 <= t).unwrap().1
}

fn close(got: f64, want: f64, allowed: f64) {
    assert!((got - want).abs() <= allowed, "{got}, not {want}");
}

#[test]
fn a_released_output_lets_go_of_its_node() {
    let mut c = exact("");
    let (bus, vdd) = (c.node("bus"), c.node("vdd"));
    voltage(&mut c, "vdd", vdd, points(&[(0.0, 1.0)]));
    resistor(&mut c, "pull", vdd, bus, 1e4);
    let mut s = Setup::new(c);
    let steps = [(0, Z), (10 * NS, L0), (20 * NS, Z), (30 * NS, L1), (40 * NS, X), (50 * NS, Z)];
    let e = s.engine("dut", Native::new(Script::logic(&steps))).unwrap();
    s.output(e, "q", D2a::volts(bus, 0.0, 1.8).release(1e9)).unwrap();
    let w = waveform(&mut build(s).unwrap(), bus, 60e-9);
    // 10 kohm to 1 V against the output: 100 ohms when driven, 1 Gohm when not.
    // Released, it keeps its last level.
    let mix = |level: f64, g: f64| (1.0 * 1e-4 + level * g) / (1e-4 + g);
    let (on, off) = (1e-2, 1e-9);
    let want = [(9, 0.0, off), (19, 0.0, on), (29, 0.0, off), (39, 1.8, on), (49, 0.9, on), (59, 0.9, off)];
    for (ns, level, g) in want {
        close(at(&w, ns as f64 * 1e-9), mix(level, g), 1e-6);
    }
    // Taking hold of the node for a 1, it never pulls towards its old 0.
    let taking: Vec<_> = w.iter().filter(|p| p.0 >= 30e-9 && p.0 < 31e-9).collect();
    assert!(taking.len() > 3 && taking.iter().all(|p| p.1 > 1.0 - 1e-4), "{taking:?}");
}

#[test]
fn an_output_that_its_bridge_cannot_show_stops_the_simulation() {
    let run = |steps: Vec<(Tick, Value)>| {
        let mut c = Circuit::new("");
        let q = c.node("q");
        let mut s = Setup::new(c);
        let e = s.engine("dut", Native::new(Script(steps))).unwrap();
        s.output(e, "q", D2a::volts(q, 0.0, 1.0)).unwrap();
        build(s).unwrap().run(&spec(1e-9, 9e-9), |_, _| {}).unwrap_err().to_string()
    };
    let e = run(vec![(0, Value::Logic(L0)), (5 * NS, Value::Logic(Z))]);
    assert_eq!(e, "dut.q at 5 ns: the output is Z, but its bridge has no off resistance (r_off)");
    let e = run(vec![(0, Value::Logic(Z))]);
    assert_eq!(e, "dut.q at 0: the output is Z, but its bridge has no off resistance (r_off)");
    let e = run(vec![(0, Value::Real(0.0)), (5 * NS, Value::Real(f64::NAN))]);
    assert_eq!(e, "dut.q at 5 ns: the output is NaN");
}

#[test]
fn levels_and_thresholds_follow_the_supply() {
    let mut c = exact("");
    let (vdd, a, q) = (c.node("vdd"), c.node("a"), c.node("q"));
    // Power-up within 100 ns.
    voltage(&mut c, "vdd", vdd, points(&[(0.0, 0.0), (100e-9, 1.8)]));
    voltage(&mut c, "va", a, points(&[(0.0, 0.5)]));
    resistor(&mut c, "load", q, GROUND, 900.0);
    let rails = Rails::nodes(GROUND, vdd);
    let mut s = Setup::new(c);
    let inv = Inverter::default();
    let log = inv.log.clone();
    let e = s.engine("inv", Native::new(inv)).unwrap();
    s.input(e, "a", A2d::ratio(a, rails, 0.3, 0.7)).unwrap();
    s.output(e, "q", D2a::new(q, rails).resistance(100.0)).unwrap();
    let w = waveform(&mut build(s).unwrap(), q, 99e-9);
    // At first 0.5 V is above 70 % of the supply. It is down to 30 % when the
    // supply has reached 0.5 / 0.3 V.
    let falls = 100e-9 * 0.5 / 0.3 / 1.8;
    let log = log.borrow();
    assert_eq!(log.iter().map(|l| l.1).collect::<Vec<_>>(), [L1, L0]);
    let late = seconds(log[1].0) - falls;
    assert!((-0.6e-15..=11e-15).contains(&late), "{late:e}");
    // Then the output is 1: nine tenths of the present supply.
    for (t, v) in w {
        let one = t > falls + 200e-12;
        if one || t < falls {
            close(v, if one { 0.9 * 1.8 * t / 100e-9 } else { 0.0 }, 1e-6);
        }
    }
}

#[test]
fn an_unpowered_input_does_not_chatter() {
    // Without a supply both thresholds are at 0 V, and so is the input.
    let mut c = Circuit::new("");
    let (vdd, a) = (c.node("vdd"), c.node("a"));
    voltage(&mut c, "vdd", vdd, points(&[(0.0, 0.0), (50e-9, 0.0), (60e-9, 1.8), (90e-9, 1.8), (95e-9, 0.0)]));
    resistor(&mut c, "r", a, GROUND, 1e3);
    let mut s = Setup::new(c);
    let r = Recorder::default();
    let log = r.log.clone();
    let e = s.engine("dut", Native::new(r)).unwrap();
    s.input(e, "a", A2d::ratio(a, Rails::nodes(GROUND, vdd), 0.3, 0.7)).unwrap();
    let mut sim = build(s).unwrap();
    waveform(&mut sim, a, 100e-9);
    assert_eq!((*log.borrow()).clone(), [(0, L0)]);
    assert_eq!(sim.counters().cuts, 0);
}

#[test]
fn the_supply_delivers_what_the_output_does() {
    let mut c = exact("");
    let (vdd, q) = (c.node("vdd"), c.node("q"));
    let supply = voltage(&mut c, "vdd", vdd, points(&[(0.0, 1.8)]));
    resistor(&mut c, "load", q, GROUND, 1.7e3);
    let mut s = Setup::new(c);
    let e = s.engine("dut", Native::new(Script::logic(&[(0, L0), (10 * NS, L1)]))).unwrap();
    s.output(e, "q", D2a::new(q, Rails::nodes(GROUND, vdd)).resistance(100.0)).unwrap();
    let mut sim = build(s).unwrap();
    let branch = sim.simulator().branch(supply).unwrap();
    let mut seen = [0.0; 2];
    sim.run(&spec(1e-9, 20e-9), |t, x| {
        let (i, load) = (-x[branch as usize], x[q as usize] / 1.7e3);
        // During the edge both rails share the load.
        let edge = t > 10e-9 && t < 10.1e-9;
        close(i, if edge { load * x[q as usize] / 1.7 } else { load }, 1e-8);
        seen[(t > 10e-9) as usize] = i;
    })
    .unwrap();
    close(seen[0], 0.0, 1e-9);
    close(seen[1], 1e-3, 1e-8);
}

#[test]
fn a_delay_keeps_every_pulse_and_spares_the_solver() {
    let mut c = exact("");
    let (q, r) = (c.node("q"), c.node("r"));
    let mut s = Setup::new(c);
    // A pulse of 1 ns through a delay of 3 ns.
    let e = s.engine("dut", Native::new(Script::logic(&[(0, L0), (10 * NS, L1), (11 * NS, L0)]))).unwrap();
    s.output(e, "q", D2a::volts(q, 0.0, 1.0).delay(3e-9)).unwrap();
    // The same output, elsewhere: another level, slower edges, no delay.
    s.output(e, "q", D2a::volts(r, 0.0, 3.3).edges(400e-12, 200e-12)).unwrap();
    let (at_q, at_r) = (Recorder::default(), Recorder::default());
    let logs = [at_q.log.clone(), at_r.log.clone()];
    for (name, model, node, half) in [("at_q", at_q, q, 0.5), ("at_r", at_r, r, 1.65)] {
        let e = s.engine(name, Native::new(model)).unwrap();
        s.input(e, "a", A2d::volts(node, half, half)).unwrap();
    }
    let mut sim = build(s).unwrap();
    waveform(&mut sim, q, 20e-9);
    // Half of an edge after its start, late by no more than the tolerance.
    let want = [[13 * NS + 50 * PS, 14 * NS + 50 * PS], [10 * NS + 200 * PS, 11 * NS + 100 * PS]];
    for (log, want) in logs.iter().zip(want) {
        let log = log.borrow();
        assert_eq!(log.iter().map(|l| l.1).collect::<Vec<_>>(), [L0, L1, L0]);
        for (l, want) in log[1..].iter().zip(want) {
            assert!((want..=want + 10).contains(&l.0), "{} instead of {want}", l.0);
        }
    }
    assert!(sim.warnings().iter().any(|w| w.contains("at_q.a has no hysteresis")), "{:?}", sim.warnings());

    // With the delayed connection alone, nothing had to be solved again: the
    // solver knew of each edge long before it got there.
    let mut c = exact("");
    let q = c.node("q");
    let mut s = Setup::new(c);
    let e = s.engine("dut", Native::new(Script::logic(&[(0, L0), (10 * NS, L1), (11 * NS, L0)]))).unwrap();
    s.output(e, "q", D2a::volts(q, 0.0, 1.0).delay(3e-9)).unwrap();
    let mut sim = build(s).unwrap();
    waveform(&mut sim, q, 20e-9);
    let n = sim.counters();
    assert_eq!((n.edges, n.discarded), (2, 0));
}

/// A pin that drives a 1 while `oe` is 1, and reports what it reads.
#[derive(Clone, Default)]
struct Pin;

impl Model for Pin {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("oe", 1), Port::new("pad", Dir::InOut, Kind::Logic, 1), Port::output("seen", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        let drive = if pins.high(0) { L1 } else { Z };
        pins.set(1, drive);
        let seen = pins.logic(1);
        pins.set(2, seen);
    }
}

#[test]
fn a_bidirectional_pin_reads_what_others_drive() {
    let mut c = Circuit::new("");
    let [oe, pad, seen, other] = ["oe", "pad", "seen", "other"].map(|n| c.node(n));
    voltage(&mut c, "voe", oe, points(&[(0.0, 0.0), (10e-9, 0.0), (10.1e-9, 1.0), (20e-9, 1.0), (20.1e-9, 0.0)]));
    // Someone else drives the same wire later, through 1 kohm.
    voltage(&mut c, "vo", other, points(&[(0.0, 0.0), (30e-9, 0.0), (30.1e-9, 1.0)]));
    resistor(&mut c, "r", other, pad, 1e3);
    let mut s = Setup::new(c);
    let e = s.engine("pin", Native::new(Pin)).unwrap();
    s.input(e, "oe", A2d::volts(oe, 0.3, 0.7)).unwrap();
    s.output(e, "pad", D2a::volts(pad, 0.0, 1.0).resistance(50.0).release(1e9)).unwrap();
    s.input(e, "pad", A2d::volts(pad, 0.3, 0.7)).unwrap();
    s.output(e, "seen", D2a::volts(seen, 0.0, 1.0)).unwrap();
    let mut sim = build(s).unwrap();
    let mut w = Vec::new();
    sim.run(&spec(1e-9, 40e-9), |t, x| w.push((t, [x[pad as usize], x[seen as usize]]))).unwrap();
    let value = |t: f64| w.iter().rev().find(|p| p.0 <= t).unwrap().1;
    for (t, want) in [(9e-9, [0.0, 0.0]), (19e-9, [1.0 / 1.05, 1.0]), (29e-9, [0.0, 0.0]), (39e-9, [1.0, 1.0])] {
        for (got, want) in value(t).into_iter().zip(want) {
            close(got, want, 1e-5);
        }
    }
}

#[test]
fn a_real_output_moves_in_its_transition_time() {
    let mut c = exact("");
    let y = c.node("y");
    let mut s = Setup::new(c);
    let steps = vec![(0, Value::Real(0.2)), (5 * NS, Value::Real(0.7)), (10 * NS, Value::Real(-0.3))];
    let e = s.engine("dut", Native::new(Script(steps))).unwrap();
    // Between 1 V and 3 V: a value of v gives 1 + 2 v.
    s.output(e, "q", D2a::volts(y, 1.0, 3.0).edges(2e-9, 1e-9).resistance(0.0)).unwrap();
    let w = waveform(&mut build(s).unwrap(), y, 15e-9);
    for (t, v) in w {
        let up = ((t - 5e-9) / 2e-9).clamp(0.0, 1.0);
        let down = ((t - 10e-9) / 1e-9).clamp(0.0, 1.0);
        close(v, 1.4 + 1.0 * up - 2.0 * down, 1e-9);
    }
}

/// Takes `y` from 1 to 0 at 10 ns. At 10.5 ns it goes to 0.7, but takes that back
/// at once when `a` changes.
#[derive(Clone)]
struct Hesitant;

impl Model for Hesitant {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("a", 1), Port::real_output("y")]
    }
    fn act(&mut self, pins: &mut Pins) {
        if pins.first() {
            pins.set_real(1, 1.0);
            pins.wake_at(10 * NS);
        } else if pins.changed(0) {
            pins.set_real(1, 0.0);
        } else if pins.now() == 10 * NS {
            pins.set_real(1, 0.0);
            pins.wake_at(10 * NS + NS / 2);
        } else {
            pins.set_real(1, 0.7);
            pins.wake_at(NEVER);
        }
    }
}

/// An engine without lookahead shows only after a step what it does at the end of
/// it. By then other outputs may have started their edges. If they change back
/// at the same moment, an edge that was under way goes on as if nothing had been.
#[test]
fn a_glitch_of_no_width_leaves_no_trace() {
    let mut c = exact("");
    let y = c.node("y");
    let mut s = Setup::new(c);
    s.settings.record = true;
    let blind = Script::logic(&[(0, L0), (10 * NS + NS / 2, L1)]);
    let blind = s.engine("blind", Claiming::new(Native::new(blind), |i| i.lookahead = false)).unwrap();
    let e = s.engine("dut", Native::new(Hesitant)).unwrap();
    s.wire((blind, "q"), (e, "a"), None).unwrap();
    s.output(e, "y", D2a::volts(y, 0.0, 1.0).edges(1e-9, 1e-9)).unwrap();
    let mut sim = build(s).unwrap();
    let w = waveform(&mut sim, y, 13e-9);
    let changes: Vec<_> = sim.events().iter().filter(|e| !e.input && e.change.id == 1).collect();
    let changes: Vec<_> = changes.iter().map(|e| (e.tick, e.change.value)).collect();
    let middle = 10 * NS + NS / 2;
    assert_eq!(changes, [(10 * NS, 0.0), (middle, 0.7), (middle, 0.0)].map(|(t, v)| (t, Value::Real(v))));
    for (t, v) in w {
        close(v, (1.0 - (t - 10e-9) / 1e-9).clamp(0.0, 1.0), 1e-9);
    }
}
