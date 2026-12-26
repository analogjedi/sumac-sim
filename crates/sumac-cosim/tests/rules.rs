/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What engines may rely on, what they must not do, and what is refused.

mod common;
use common::*;
use sumac_circuit::{Circuit, DeviceId, NodeId, GROUND};
use sumac_cosim::*;
use sumac_device::{
    BuildError, DeviceBatch, DeviceBuilder, EvalCx, EvalFlags, EvalOut, System, Topology,
};
use std::cell::{Cell, RefCell};
use std::f64::consts::TAU;
use std::ops::Range;
use std::rc::Rc;
use Logic::{L0, L1, X, Z};

const PS: Tick = 1_000;
const NS: Tick = 1_000_000;

/// A flip-flop with data and clock in given phases.
#[derive(Clone)]
struct Flop {
    phases: [u32; 2],
}

impl Model for Flop {
    fn ports(&self) -> Vec<Port> {
        let [d, clk] = self.phases;
        vec![Port::input("d", 1).phase(d), Port::input("clk", 1).phase(clk), Port::output("q", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        if pins.rose(1) {
            let d = pins.logic(0);
            pins.set(2, d);
        }
    }
}

#[test]
fn phases_decide_what_a_flip_flop_samples() {
    for (phases, q, races) in [([0, 1], L1, 1), ([1, 0], L0, 1), ([0, 0], L1, 0)] {
        let mut c = Circuit::new("");
        let n = c.node("n");
        voltage(&mut c, "v", n, points(&[(0.0, 0.0), (5e-9, 0.0), (6e-9, 1.0)]));
        let mut s = Setup::new(c);
        let e = s.engine("flop", Native::new(Flop { phases })).unwrap();
        for input in ["d", "clk"] {
            s.input(e, input, A2d::volts(n, 0.3, 0.7)).unwrap();
        }
        s.watch(e, "q").unwrap();
        let mut sim = build(s).unwrap();
        sim.run(&spec(1e-9, 10e-9), |_, _| {}).unwrap();
        assert_eq!(sim.value(e, "q").unwrap(), Value::Logic(q), "{phases:?}");
        assert_eq!(sim.counters().races, races, "{phases:?}");
        let order = if phases == [0, 1] { "flop.d, flop.clk" } else { "flop.clk, flop.d" };
        let warning = format!("{order} change together at 5.7");
        assert!(races == 0 || sim.warnings()[0].starts_with(&warning), "{:?}", sim.warnings());
    }
}

/// An engine that counts nanoseconds hears of everything at the next full one. Its
/// flip-flop must still see clock and data one after the other if that is how they
/// change. Both used to arrive together, so it sampled data that came 0.3 ns
/// after the clock.
#[test]
fn changes_within_one_unit_of_an_engine_keep_their_order() {
    for phases in [[0, 0], [0, 1], [1, 0]] {
        for (d, clk, q) in [(10.5e-9, 10.2e-9, L0), (10.2e-9, 10.5e-9, L1)] {
            // Steep edges end the analog steps in between. During slow ones both changes
            // come to light at the end of one step.
            for steep in [true, false] {
                let (got, counters) = sampled(phases, NS, |name| {
                    let t = if name == "d" { d } else { clk };
                    let begin = if steep { t - 5e-11 } else { 0.0 };
                    vec![(0.0, 0.0), (begin, 0.0), (2.0 * t - begin, 1.0)]
                });
                assert_eq!(got, Value::Logic(q), "data at {d:e} s, clock at {clk:e} s, {phases:?}, steep: {steep}");
                // The order is known, so nothing depends on phases.
                assert_eq!(counters.races, 0);
            }
        }
    }
}

/// What a flip-flop makes of clock and data that pass 0.5 V as given.
fn sampled(phases: [u32; 2], unit: Tick, wave: impl Fn(&str) -> Vec<(f64, f64)>) -> (Value, Counters) {
    let mut c = Circuit::new("");
    let nodes = ["d", "clk"].map(|name| {
        let n = c.node(name);
        let mut corners = wave(name);
        corners.dedup();
        voltage(&mut c, &format!("v{name}"), n, points(&corners));
        (name, n)
    });
    let mut s = Setup::new(c);
    let e = s.engine("flop", Native::with_precision(Flop { phases }, unit)).unwrap();
    for (name, n) in nodes {
        s.input(e, name, A2d::volts(n, 0.3, 0.5)).unwrap();
    }
    s.watch(e, "q").unwrap();
    let mut sim = build(s).unwrap();
    sim.run(&spec(1e-9, 20e-9), |_, _| {}).unwrap();
    (sim.value(e, "q").unwrap(), sim.counters())
}

/// Two crossings can only be told apart if there is more than the tolerance between
/// them. Otherwise clock and data change together, and the phases decide.
#[test]
fn crossings_closer_than_the_tolerance_are_one_moment() {
    for (phases, q) in [([0, 1], L1), ([1, 0], L0)] {
        for later in [-4e-15, 0.0, 4e-15] {
            let (got, counters) = sampled(phases, 1, |name| {
                let t = if name == "d" { 10e-9 + later } else { 10e-9 };
                vec![(0.0, 0.0), (2.0 * t, 1.0)]
            });
            assert_eq!((got, counters.races), (Value::Logic(q), 1), "data {later:e} s after the clock, {phases:?}");
        }
    }
}

/// Clock and data come from two engines that change them at the same moment. That
/// is a race, and phases decide it. If one of the two could not look ahead, its
/// change used to arrive before or after the other one, and nobody heard of a
/// race.
#[test]
fn changes_by_two_engines_at_one_moment_arrive_together() {
    let kinds = [(None, false), (Some("d"), false), (Some("d"), true), (Some("clk"), false), (Some("clk"), true)];
    for (blind, eager) in kinds {
        for (phases, q) in [([0, 1], L1), ([1, 0], L0)] {
            let mut s = Setup::new(Circuit::new(""));
            let flop = s.engine("flop", Native::new(Flop { phases })).unwrap();
            s.watch(flop, "q").unwrap();
            for name in ["d", "clk"] {
                let look = blind != Some(name);
                let script = Native::new(Script::logic(&[(0, L0), (10 * NS, L1)]));
                let e = Claiming::new(script, |info| info.lookahead = look);
                let e = if eager && !look { s.engine(name, Eager(e)) } else { s.engine(name, e) }.unwrap();
                s.wire((e, "q"), (flop, name), None).unwrap();
            }
            let mut sim = build(s).unwrap();
            sim.run(&spec(1e-9, 20e-9), |_, _| {}).unwrap();
            let what = format!("blind: {blind:?}, eager: {eager}, phases {phases:?}");
            assert_eq!(sim.value(flop, "q").unwrap(), Value::Logic(q), "{what}");
            assert_eq!(sim.counters().races, 1, "{what}");
        }
    }
}

/// Changes its output every 10 ns.
#[derive(Clone)]
struct Toggle;

impl Model for Toggle {
    fn ports(&self) -> Vec<Port> {
        vec![Port::output("q", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        pins.set(0, pins.now() / (10 * NS) % 2 == 1);
        pins.wake_at(pins.now() + 10 * NS);
    }
}

/// Notes every 10 ns what its input is, driven by a clock of its own.
#[derive(Clone, Default)]
struct Watcher {
    log: Log,
}

impl Model for Watcher {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("a", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        let t = pins.now();
        let mut log = self.log.borrow_mut();
        if t > 0 && t.is_multiple_of(10 * NS) && log.last().is_none_or(|l| l.0 < t) {
            log.push((t, pins.logic(0)));
        }
        pins.wake_at((t / (10 * NS) + 1) * 10 * NS);
    }
}

/// Two engines whose own clocks tick at the same moments. As with flip-flops on
/// one clock, the second has to sample what the first did before that moment. If
/// the first one could not look ahead, the second used to see the new value: a
/// shift register across the two lost a stage.
#[test]
fn an_engine_samples_what_others_were_before_the_same_moment() {
    for (blind, eager) in [(None, false), (Some("toggle"), false), (Some("watcher"), false), (Some("watcher"), true)] {
        let mut s = Setup::new(Circuit::new(""));
        let look = |name: &str| blind != Some(name);
        let first = Claiming::new(Native::new(Toggle), |info| info.lookahead = look("toggle"));
        let watcher = Watcher::default();
        let log = watcher.log.clone();
        let second = Claiming::new(Native::new(watcher), |info| info.lookahead = look("watcher"));
        let first = s.engine("toggle", first).unwrap();
        let second = if eager { s.engine("watcher", Eager(second)) } else { s.engine("watcher", second) }.unwrap();
        s.wire((first, "q"), (second, "a"), None).unwrap();
        build(s).unwrap().run(&spec(1e-9, 95e-9), |_, _| {}).unwrap();
        let seen: Vec<Logic> = log.borrow().iter().map(|l| l.1).collect();
        assert_eq!(seen, [L0, L1, L0, L1, L0, L1, L0, L1, L0], "blind: {blind:?}, eager: {eager}");
    }
}

/// The kinds of engine: whether it can look ahead, and if not, whether it stops within
/// the slot at the limit.
const KINDS: [(bool, bool); 3] = [(true, false), (false, false), (false, true)];

/// An engine of one of these kinds with an output that rises once.
fn rises(s: &mut Setup, name: &str, at: Tick, (look, eager): (bool, bool)) -> EngineId {
    let script = Native::new(Script::logic(&[(0, L0), (at, L1)]));
    let e = Claiming::new(script, |info| info.lookahead = look);
    if eager { s.engine(name, Eager(e)) } else { s.engine(name, e) }.unwrap()
}

/// The clock rises at the moment at which a voltage passes its threshold, and the data
/// follows the voltage through another engine. Both answer to what happens at that moment,
/// so they reach the flip-flop together, and the phases decide. The clock used to arrive
/// before the data, unless its engine ran in breakpoint mode. It must not matter either
/// whether an engine that has nothing to do with them is busy at that moment.
#[test]
fn data_from_a_crossing_and_a_clock_of_the_same_moment_arrive_together() {
    let modes = KINDS.map(|k| (k, Sync::Speculative)).into_iter().chain([(KINDS[0], Sync::Breakpoint)]);
    for ((kind, sync), company) in modes.flat_map(|m| [(m, false), (m, true)]) {
        for (phases, q) in [([0, 1], L1), ([1, 0], L0)] {
            for before in [0.2e-15, 4e-15] {
                let mut c = Circuit::new("");
                let (n, out) = (c.node("n"), c.node("out"));
                voltage(&mut c, "v", n, points(&[(0.0, 1.0), (20e-9, 0.0)]));
                resistor(&mut c, "r", out, GROUND, 1e3);
                let mut s = Setup::new(c);
                let flop = s.engine("flop", Native::new(Flop { phases })).unwrap();
                s.watch(flop, "q").unwrap();
                let clk = rises(&mut s, "clk", 10 * NS, kind);
                s.sync(clk, sync);
                s.wire((clk, "q"), (flop, "clk"), None).unwrap();
                // It drives the circuit too, so the analog step ends exactly there.
                s.output(clk, "q", D2a::volts(out, 0.0, 1.0)).unwrap();
                let inverter = s.engine("inverter", Native::new(Inverter::default())).unwrap();
                s.input(inverter, "a", A2d::volts(n, 0.5 + before / 20e-9, 0.9)).unwrap();
                s.wire((inverter, "q"), (flop, "d"), None).unwrap();
                if company {
                    rises(&mut s, "other", 10 * NS, KINDS[0]);
                }
                let mut sim = build(s).unwrap();
                sim.run(&spec(1e-9, 20e-9), |_, _| {}).unwrap();
                let what = format!("{kind:?}, {sync:?}, company: {company}, phases {phases:?}, {before:e} s before");
                assert_eq!(sim.value(flop, "q").unwrap(), Value::Logic(q), "{what}");
                assert_eq!(sim.counters().races, 1, "{what}");
            }
        }
    }
}

/// The same without anything analog: the data follows a change at 10.2 ns through an engine
/// that counts in nanoseconds. It hears of that at 11 ns, just when the clock rises.
#[test]
fn an_answer_that_was_held_up_and_a_clock_of_the_same_moment_arrive_together() {
    for kind in KINDS {
        for (phases, q) in [([0, 1], L1), ([1, 0], L0)] {
            let mut s = Setup::new(Circuit::new(""));
            let flop = s.engine("flop", Native::new(Flop { phases })).unwrap();
            s.watch(flop, "q").unwrap();
            let clk = rises(&mut s, "clk", 11 * NS, kind);
            s.wire((clk, "q"), (flop, "clk"), None).unwrap();
            let first = s.engine("first", Native::new(Script::logic(&[(0, L1), (10_200 * PS, L0)]))).unwrap();
            let inverter = s.engine("inverter", Native::with_precision(Inverter::default(), NS)).unwrap();
            s.wire((first, "q"), (inverter, "a"), None).unwrap();
            s.wire((inverter, "q"), (flop, "d"), None).unwrap();
            let mut sim = build(s).unwrap();
            sim.run(&spec(1e-9, 20e-9), |_, _| {}).unwrap();
            assert_eq!(sim.value(flop, "q").unwrap(), Value::Logic(q), "{kind:?}, phases {phases:?}");
            assert_eq!(sim.counters().races, 1, "{kind:?}, phases {phases:?}");
        }
    }
}

/// Notes what its input `en` is whenever it gets a new value of `v`.
#[derive(Clone, Default)]
struct Enabled {
    log: Log,
}

impl Model for Enabled {
    fn ports(&self) -> Vec<Port> {
        vec![Port::real_input("v"), Port::input("en", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        if pins.changed(0) {
            self.log.borrow_mut().push((pins.now(), pins.logic(1)));
        }
    }
}

/// A sample is an event like the tick of an own clock: the engine knows by then what others
/// were before that moment, but not what they change at it.
#[test]
fn a_sample_comes_before_what_others_change_at_the_same_moment() {
    for kind in KINDS {
        let mut c = Circuit::new("");
        let (n, out) = (c.node("n"), c.node("out"));
        voltage(&mut c, "v", n, points(&[(0.0, 0.0), (100e-9, 1.0)]));
        resistor(&mut c, "r", out, GROUND, 1e3);
        let mut s = Setup::new(c);
        let model = Enabled::default();
        let log = model.log.clone();
        let adc = s.engine("adc", Native::new(model)).unwrap();
        s.real_input(adc, "v", n, GROUND).unwrap();
        s.sample(adc, 5e-9, 5e-9).unwrap();
        let en = rises(&mut s, "enable", 10 * NS, kind);
        s.wire((en, "q"), (adc, "en"), None).unwrap();
        s.output(en, "q", D2a::volts(out, 0.0, 1.0)).unwrap();
        build(s).unwrap().run(&spec(1e-9, 17e-9), |_, _| {}).unwrap();
        assert_eq!(*log.borrow(), [(5 * NS, L0), (10 * NS, L0), (15 * NS, L1)], "{kind:?}");
    }
}

#[test]
fn engines_that_are_wired_together_settle_within_the_same_moment() {
    let mut c = Circuit::new("");
    let n = c.node("n");
    voltage(&mut c, "v", n, sine(0.5, 0.5, 50e6));
    let mut s = Setup::new(c);
    s.settings.record = true;
    let first = s.engine("i0", Native::new(Inverter::default())).unwrap();
    s.input(first, "a", A2d::volts(n, 0.3, 0.7)).unwrap();
    let mut last = first;
    for k in 1..6 {
        let e = s.engine(&format!("i{k}"), Native::new(Inverter::default())).unwrap();
        s.wire((last, "q"), (e, "a"), None).unwrap();
        last = e;
    }
    let mut sim = build(s).unwrap();
    sim.run(&spec(1e-9, 100e-9), |_, _| {}).unwrap();
    let changes = |e: EngineId, input: bool| {
        let events = sim.events().iter().filter(move |v| v.engine == e && v.input == input);
        events.map(|v| (v.tick, v.change.value)).collect::<Vec<_>>()
    };
    // Six inversions give back the input.
    assert_eq!(changes(first, true).len(), 10);
    assert_eq!(changes(first, true), changes(last, false));
}

#[test]
fn a_loop_without_any_delay_is_refused() {
    let mut s = Setup::new(Circuit::new(""));
    let e = s.engine("inv", Native::new(Inverter::default())).unwrap();
    s.wire((e, "q"), (e, "a"), None).unwrap();
    let e = build(s).unwrap().run(&spec(1e-9, 10e-9), |_, _| {}).unwrap_err();
    assert_eq!(e, Error::DeltaLimit { time: 0, signals: vec!["inv.q".into()] });
}

/// A signal needs one round for each engine it passes. That must not be mistaken
/// for a loop however many there are.
#[test]
fn a_long_way_through_many_engines_is_no_loop() {
    let mut s = Setup::new(Circuit::new(""));
    let mut last = s.engine("source", Native::new(Script::logic(&[(0, L0), (5 * NS, L1)]))).unwrap();
    for k in 0..1500 {
        let e = s.engine(&format!("inv{k}"), Native::new(Inverter::default())).unwrap();
        s.wire((last, "q"), (e, "a"), None).unwrap();
        last = e;
    }
    s.watch(last, "q").unwrap();
    let mut sim = build(s).unwrap();
    sim.run(&spec(1e-9, 10e-9), |_, _| {}).unwrap();
    assert_eq!(sim.value(last, "q").unwrap(), Value::Logic(L1));
}

/// `q = !(a & en)`
#[derive(Clone)]
struct Nand;

impl Model for Nand {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("a", 1), Port::input("en", 1), Port::output("q", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        let q = !(pins.high(0) && pins.high(1));
        pins.set(2, q);
    }
}

#[test]
fn a_loop_with_next_to_no_delay_is_not_followed_forever() {
    let cases = [(10e-15, 1e-12, 0.0), (1e-15, 1e-12, 1e-10), (1e-12, 1e-12, 1e-10), (1e-14, 1e-9, 0.0)];
    for (tolerance, shortest, edge) in cases {
        let mut c = Circuit::new("");
        let (n, en) = (c.node("n"), c.node("en"));
        voltage(&mut c, "v", en, points(&[(0.0, 0.0), (5e-9, 0.0), (6e-9, 1.0)]));
        let mut s = Setup::new(c);
        (s.settings.tolerance, s.settings.shortest_edge) = (tolerance, shortest);
        let e = s.engine("nand", Native::new(Nand)).unwrap();
        // One threshold, on a node that nothing slows down.
        s.input(e, "a", A2d::volts(n, 0.5, 0.5)).unwrap();
        s.input(e, "en", A2d::volts(en, 0.4, 0.6)).unwrap();
        s.output(e, "q", D2a::volts(n, 0.0, 1.0).edges(edge, edge)).unwrap();
        let e = build(s).unwrap().run(&spec(1e-9, 10e-9), |_, _| {}).unwrap_err();
        let Error::Chatter { time, signal } = &e else { panic!("{e}") };
        assert_eq!(signal, "nand.a");
        // The enable comes at 5.6 ns; the output is halfway down after half an edge.
        let since = *time - (5 * NS + 600 * PS) - tick_at(0.5 * f64::max(edge, shortest));
        assert!(since < tick_at(200.0 * tolerance.max(0.05 * shortest)), "tolerance {tolerance:e}: {since} fs");
    }
}

#[test]
fn a_fast_clock_is_not_mistaken_for_chatter() {
    // 1 GHz in a circuit whose digital outputs are as slow as its period.
    let mut c = Circuit::new("");
    let n = c.node("n");
    voltage(&mut c, "v", n, sine(0.5, 0.5, 1e9));
    let mut s = Setup::new(c);
    s.settings.shortest_edge = 1e-9;
    let r = Recorder::default();
    let log = r.log.clone();
    let e = s.engine("dut", Native::new(r)).unwrap();
    s.input(e, "a", A2d::volts(n, 0.5, 0.5)).unwrap();
    build(s).unwrap().run(&spec(1e-10, 500e-9), |_, _| {}).unwrap();
    assert!(log.borrow().len() >= 1000);
}

/// An engine that breaks one rule.
struct Bad {
    fault: Fault,
    info: EngineInfo,
    now: Tick,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    Mute,
    SlowStart,
    TooFar,
    Backwards,
    StopsForNothing,
    OtherSlot,
    PastEvent,
    UnknownSignal,
    DrivesInput,
    WrongKind,
    BetweenUnits,
    Endless,
    EventBetweenUnits,
    BeforeItsEvent,
}

impl Bad {
    fn new(fault: Fault) -> Bad {
        let ports = vec![Port::input("a", 1), Port::output("q", 1)];
        let lookahead = matches!(fault, Fault::PastEvent | Fault::EventBetweenUnits | Fault::BeforeItsEvent);
        Bad { fault, info: EngineInfo { ports, precision: 10, lookahead, resettable: true, four_state: true }, now: 0 }
    }
}

impl CosimEngine for Bad {
    fn info(&self) -> &EngineInfo {
        &self.info
    }
    fn start(&mut self, _: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        if self.fault != Fault::Mute {
            out.push(Change::logic(1, false));
        }
        self.now = 0;
        let next = match self.fault {
            Fault::EventBetweenUnits => 2 * NS + 5,
            Fault::BeforeItsEvent => 2 * NS,
            _ => NS,
        };
        Ok(Outcome::at(if self.fault == Fault::SlowStart { 10 } else { 0 }, next))
    }
    fn advance(&mut self, limit: Tick, out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        let from = std::mem::replace(&mut self.now, limit);
        let value = Value::Logic(L1);
        // The first 2 ns are fine, to see that the time is reported.
        if self.fault == Fault::BeforeItsEvent {
            // It did not say that something would happen that early.
            out.push(Change { id: 1, value });
            return Ok(Outcome::at(2 * NS - 10, 3 * NS));
        }
        if limit <= 2 * NS && self.fault != Fault::PastEvent {
            return Ok(Outcome::blind(limit));
        }
        Ok(Outcome::blind(match self.fault {
            Fault::TooFar => limit + 10,
            Fault::Backwards => from - 10,
            Fault::StopsForNothing => from + 10,
            Fault::PastEvent => {
                out.push(Change { id: 1, value });
                return Ok(Outcome::at(NS, NS));
            }
            Fault::UnknownSignal => {
                out.push(Change { id: 2, value });
                limit
            }
            Fault::DrivesInput => {
                out.push(Change { id: 0, value });
                limit
            }
            Fault::WrongKind => {
                out.push(Change::real(1, 0.5));
                limit
            }
            Fault::BetweenUnits => {
                out.push(Change { id: 1, value });
                from + 5
            }
            Fault::Endless => {
                self.now = from;
                out.push(Change { id: 1, value: Value::Logic(X) });
                from
            }
            _ => limit,
        }))
    }
    fn exchange(&mut self, t: Tick, _: &[Change], _: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        self.now = t;
        Ok(Outcome::blind(if self.fault == Fault::OtherSlot { t + 10 } else { t }))
    }
}

#[test]
fn engines_that_break_the_rules_are_caught() {
    let run = |fault: Fault| {
        let mut c = Circuit::new("");
        let (n, q) = (c.node("n"), c.node("q"));
        voltage(&mut c, "v", n, points(&[(0.0, 0.0), (3e-9, 0.0), (4e-9, 1.0)]));
        let mut s = Setup::new(c);
        let e = s.engine("bad", Bad::new(fault)).unwrap();
        s.input(e, "a", A2d::volts(n, 0.4, 0.6)).unwrap();
        s.output(e, "q", D2a::volts(q, 0.0, 1.0)).unwrap();
        build(s).unwrap().run(&spec(1e-9, 10e-9), |_, _| {}).expect_err(&format!("{fault:?} went unnoticed"))
    };
    let expected = [
        (Fault::Mute, "it did not say what 'q' is when it was started"),
        (Fault::SlowStart, "starting it took until 10 fs"),
        (Fault::TooFar, "asked to run from"),
        (Fault::Backwards, "asked to run from"),
        (Fault::StopsForNothing, "without an output change"),
        (Fault::OtherSlot, "asked for the slot at this time, it went to"),
        (Fault::PastEvent, "it announces an event at 1 ns, which is over"),
        (Fault::UnknownSignal, "it changed signal 2, which does not exist"),
        (Fault::DrivesInput, "it set 'a', which is an input, to 1"),
        (Fault::WrongKind, "it set 'q', which is of the other kind, to 0.5"),
        (Fault::BetweenUnits, "not a multiple of its unit of time, 10 fs"),
        (Fault::Endless, "changes in a row at this one time"),
        (Fault::EventBetweenUnits, "it announces an event at 2.000005 ns, which is not a multiple of its unit of time"),
        (Fault::BeforeItsEvent, "it had announced nothing before 2 ns"),
    ];
    for (fault, why) in expected {
        let e = run(fault);
        let Error::Protocol { engine, time, message } = &e else { panic!("{fault:?}: {e}") };
        assert_eq!(engine, "bad");
        assert!(message.contains(why), "{fault:?}: {message}");
        let early = matches!(fault, Fault::Mute | Fault::SlowStart | Fault::PastEvent | Fault::EventBetweenUnits);
        assert!((early && *time <= NS) || (!early && (NS..5 * NS).contains(time)), "{fault:?} at {time}");
    }
}

/// Changes its output with the first of two inputs, and fails at the second if it
/// is told to.
struct Breaking {
    info: EngineInfo,
    fail: Rc<Cell<bool>>,
}

impl CosimEngine for Breaking {
    fn info(&self) -> &EngineInfo {
        &self.info
    }
    fn start(&mut self, _: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        out.push(Change::logic(2, false));
        Ok(Outcome::at(0, NEVER))
    }
    fn advance(&mut self, limit: Tick, _: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        Ok(Outcome::at(limit, NEVER))
    }
    fn exchange(&mut self, t: Tick, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        if inputs[0].id == 1 && self.fail.get() {
            return Err(EngineError::Failed("it broke".into()));
        }
        out.push(Change::logic(2, inputs[0].id == 0));
        Ok(Outcome::at(t, NEVER))
    }
    fn reset(&mut self) -> Result<(), EngineError> {
        Ok(())
    }
}

#[test]
fn a_run_that_failed_leaves_nothing_to_the_next() {
    let mut s = Setup::new(Circuit::new(""));
    let source = |s: &mut Setup, name| s.engine(name, Native::new(Script::logic(&[(0, L0), (5 * NS, L1)]))).unwrap();
    let (a, b) = (source(&mut s, "a"), source(&mut s, "b"));
    let clock = s.engine("clock", Native::new(Script::logic(&[(0, L0), (NS, L1), (2 * NS, L0)]))).unwrap();
    let ports = vec![Port::input("a", 1), Port::input("b", 1).phase(1), Port::output("q", 1)];
    let info = EngineInfo { ports, precision: 1, lookahead: true, resettable: true, four_state: true };
    let fail = Rc::new(Cell::new(true));
    let e = s.engine("dut", Breaking { info, fail: fail.clone() }).unwrap();
    s.wire((a, "q"), (e, "a"), None).unwrap();
    s.wire((b, "q"), (e, "b"), None).unwrap();
    let recorder = Recorder::default();
    let log = recorder.log.clone();
    let r = s.engine("recorder", Native::new(recorder)).unwrap();
    s.wire((e, "q"), (r, "a"), None).unwrap();
    s.watch(clock, "q").unwrap();
    let mut sim = build(s).unwrap();
    let e = sim.run(&spec(1e-9, 10e-9), |_, _| {}).unwrap_err();
    assert_eq!(e.to_string(), "dut failed after 5 ns: it broke");
    fail.set(false);
    sim.run(&spec(1e-9, 10e-9), |_, _| {}).unwrap();
    // Told of `a` and then of `b`, it changes to 1 and back within the same moment.
    assert_eq!(*log.borrow(), [(0, L0), (5 * NS, L1), (5 * NS, L0)]);
}

/// Ends the simulation, and counts how often it is told of the end.
struct Ending {
    engine: Native<EndingModel>,
    told: Rc<RefCell<u32>>,
}
/// Ends the simulation at a given time.
#[derive(Clone)]
struct EndingModel(Tick);

impl Model for EndingModel {
    fn ports(&self) -> Vec<Port> {
        vec![Port::output("done", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        if pins.first() {
            pins.wake_at(self.0);
        } else {
            pins.set(0, true);
            pins.finish();
        }
    }
}
impl CosimEngine for Ending {
    fn info(&self) -> &EngineInfo {
        self.engine.info()
    }
    fn start(&mut self, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        self.engine.start(inputs, out)
    }
    fn advance(&mut self, limit: Tick, out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        self.engine.advance(limit, out)
    }
    fn exchange(&mut self, t: Tick, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        self.engine.exchange(t, inputs, out)
    }
    fn reset(&mut self) -> Result<(), EngineError> {
        self.engine.reset()
    }
    fn finish(&mut self) -> Result<(), EngineError> {
        *self.told.borrow_mut() += 1;
        Ok(())
    }
}

#[test]
fn an_engine_can_end_the_simulation() {
    let mut c = Circuit::new("");
    let n = c.node("n");
    let mut s = Setup::new(c);
    s.settings.record = true;
    let told = Rc::new(RefCell::new(0));
    let bench = Ending { engine: Native::new(EndingModel(12 * NS + 500 * PS)), told: told.clone() };
    s.engine("bench", bench).unwrap();
    // Changes every nanosecond, and exactly at the end and after it.
    let steps: Vec<_> = (0..13).map(|k| (k * NS, (k % 2 == 1).into())).collect();
    let end = [(12 * NS + 500 * PS, L1), (13 * NS, L0)];
    let e = s.engine("dut", Native::new(Script::logic(&[&steps[..], &end].concat()))).unwrap();
    s.output(e, "q", D2a::volts(n, 0.0, 1.0)).unwrap();
    let mut sim = build(s).unwrap();
    for run in 1..=2 {
        let mut last = 0.0;
        sim.run(&spec(1e-9, 100e-9), |t, _| last = t).unwrap();
        assert_eq!(last, 12.5e-9);
        assert_eq!(sim.ended_by(), Some(("bench", 12 * NS + 500 * PS)));
        assert_eq!(*told.borrow(), run, "each run ends once");
        let ticks: Vec<_> = sim.events().iter().filter(|v| v.engine == e).map(|v| v.tick / PS).collect();
        assert_eq!(ticks.len(), 13, "{ticks:?}");
        assert_eq!(ticks[12], 12_500, "what happens at the very end still counts");
    }
}

/// What happens at the very last moment counts, whatever kind of engine it happens
/// in. One that cannot look ahead was only run up to that moment, so the same
/// model lost its last event.
#[test]
fn the_last_moment_counts_for_all_kinds_of_engines() {
    let steps = [(0, L0), (10 * NS, L1), (20 * NS, L0), (30 * NS, L1), (40 * NS, L0)];
    // The end comes from the outside, or from another engine.
    for ended in [false, true] {
        for (look, eager) in [(true, false), (false, false), (false, true)] {
            for wired in [false, true] {
                let mut c = Circuit::new("");
                let n = c.node("n");
                let mut s = Setup::new(c);
                s.settings.record = true;
                let e = Claiming::new(Native::new(Script::logic(&steps)), |info| info.lookahead = look);
                let e = if eager { s.engine("dut", Eager(e)) } else { s.engine("dut", e) }.unwrap();
                s.output(e, "q", D2a::volts(n, 0.0, 1.0)).unwrap();
                let recorder = Recorder::default();
                let log = recorder.log.clone();
                if wired {
                    let r = s.engine("next", Native::new(recorder)).unwrap();
                    s.wire((e, "q"), (r, "a"), None).unwrap();
                }
                if ended {
                    s.engine("bench", Native::new(EndingModel(30 * NS))).unwrap();
                }
                let mut sim = build(s).unwrap();
                sim.run(&spec(1e-9, if ended { 1e-6 } else { 30e-9 }), |_, _| {}).unwrap();
                let what = format!("ended: {ended}, lookahead: {look}, eager: {eager}, wired: {wired}");
                let changes: Vec<Tick> =
                    sim.events().iter().filter(|v| v.engine == e).map(|v| v.tick / NS).collect();
                assert_eq!(changes, [10, 20, 30], "{what}");
                assert!(!wired || *log.borrow() == steps[..4], "{what}: {:?}", log.borrow());
            }
        }
    }
}

/// An engine with a coarse unit of time may stand a little beyond the end, and
/// have done something there. That is not part of the simulation any more.
#[test]
fn what_an_engine_does_beyond_the_end_is_not_listed() {
    for ended in [false, true] {
        let mut s = Setup::new(Circuit::new(""));
        s.settings.record = true;
        let steps = Script::logic(&[(0, L0), (10 * NS, L1), (20 * NS, L0)]);
        let blind = Claiming::new(Native::with_precision(steps, NS), |info| info.lookahead = false);
        let e = s.engine("dut", Eager(blind)).unwrap();
        let r = s.engine("next", Native::new(Recorder::default())).unwrap();
        s.wire((e, "q"), (r, "a"), None).unwrap();
        let end = 20 * NS - 1;
        if ended {
            s.engine("bench", Native::new(EndingModel(end))).unwrap();
        }
        let mut sim = build(s).unwrap();
        sim.run(&spec(1e-9, if ended { 1e-6 } else { seconds(end) }), |_, _| {}).unwrap();
        let ticks: Vec<_> = sim.events().iter().filter(|v| v.engine == e).map(|v| v.tick).collect();
        assert_eq!(ticks, [10 * NS], "ended: {ended}");
    }
}

/// An input that would reach its engine only after the end never does.
#[test]
fn events_that_never_reach_their_engine_are_not_listed() {
    let mut c = Circuit::new("");
    let n = c.node("n");
    voltage(&mut c, "v", n, points(&[(0.0, 0.0), (10e-9, 1.0), (30e-9, 1.0), (40e-9, 0.0)]));
    let mut s = Setup::new(c);
    s.settings.record = true;
    // Its unit of time is 10 ns, so it would hear of the second crossing at 40 ns.
    let recorder = Recorder::default();
    let log = recorder.log.clone();
    let e = s.engine("slow", Native::with_precision(recorder, 10 * NS)).unwrap();
    s.input(e, "a", A2d::volts(n, 0.5, 0.5)).unwrap();
    let mut sim = build(s).unwrap();
    sim.run(&spec(1e-9, 38e-9), |_, _| {}).unwrap();
    assert_eq!(sim.counters().crossings, 2);
    assert_eq!(*log.borrow(), [(0, L0), (10 * NS, L1)]);
    let events: Vec<_> = sim.events().iter().map(|v| (v.tick, v.change.value)).collect();
    assert_eq!(events, [(10 * NS, Value::Logic(L1))]);
}

#[test]
fn engines_are_told_of_the_end_when_another_one_fails() {
    let mut s = Setup::new(Circuit::new(""));
    let told = Rc::new(RefCell::new(0));
    s.engine("bench", Ending { engine: Native::new(EndingModel(12 * NS)), told: told.clone() }).unwrap();
    let mut bad = Bad::new(Fault::Endless);
    bad.info.ports.remove(0);
    let e = s.engine("bad", bad).unwrap();
    let r = s.engine("dut", Native::new(Recorder::default())).unwrap();
    // Without its first port its output is signal 0.
    s.wire((e, "q"), (r, "a"), None).unwrap();
    let e = build(s).unwrap().run(&spec(1e-9, 100e-9), |_, _| {}).unwrap_err();
    assert!(matches!(e, Error::Protocol { .. }), "{e}");
    assert_eq!(*told.borrow(), 1);
}

/// Divides a fast clock of its own: 16 silent events for each output change.
#[derive(Clone)]
struct Divider {
    count: u32,
}

impl Model for Divider {
    fn ports(&self) -> Vec<Port> {
        vec![Port::output("q", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        self.count += 1;
        pins.set(0, self.count & 16 != 0);
        let next = pins.now() + 625 * PS;
        pins.wake_at(next);
    }
}

#[test]
fn silent_events_cost_the_analog_side_nothing() {
    fn run(engine: impl CosimEngine + 'static, sync: Sync) -> (Counters, Vec<u64>) {
        let mut c = Circuit::new("");
        let (q, out) = (c.node("q"), c.node("out"));
        resistor(&mut c, "r", q, out, 1e4);
        capacitor(&mut c, "c", out, GROUND, 1e-12);
        let mut s = Setup::new(c);
        let e = s.engine("dut", engine).unwrap();
        s.sync(e, sync);
        s.output(e, "q", D2a::volts(q, 0.0, 1.0)).unwrap();
        let mut sim = build(s).unwrap();
        let mut points = Vec::new();
        sim.run(&spec(1e-8, 1e-6), |t, x| points.extend([t.to_bits(), x[out as usize].to_bits()])).unwrap();
        (sim.counters(), points)
    }
    let busy = || Native::new(Divider { count: 0 });
    // The same output without the 15 events between two changes.
    let changes: Vec<_> = (1..=100).map(|k| ((k * 16 - 1) * 625 * PS, (k % 2 == 1).into())).collect();
    let quiet = Native::new(Script::logic(&[&[(0, L0)], &changes[..]].concat()));

    let (n, points) = run(busy(), Sync::Speculative);
    assert_eq!(n.edges, 100);
    assert!(run(quiet, Sync::Speculative) == (n, points), "the analog side noticed");
    // Stopping at each event instead costs a step for each.
    let (m, _) = run(busy(), Sync::Breakpoint);
    assert!(m.steps > n.steps + 1000 && m.discarded == 0 && m.edges == n.edges, "{n:?} and {m:?}");
}

#[test]
fn times_stay_exact_in_long_simulations() {
    // One femtosecond after 3 s, where a double can still tell them apart.
    let t = 3_000_000_000_000_001;
    let mut c = Circuit::new("");
    let q = c.node("q");
    let mut s = Setup::new(c);
    s.settings.record = true;
    let e = s.engine("late", Native::new(Script::logic(&[(0, L0), (t, L1)]))).unwrap();
    s.output(e, "q", D2a::volts(q, 0.0, 1.0).edges(1e-9, 1e-9)).unwrap();
    let r = s.engine("dut", Native::new(Recorder::default())).unwrap();
    s.input(r, "a", A2d::volts(q, 0.4, 0.5)).unwrap();
    let mut sim = build(s).unwrap();
    sim.run(&spec(0.1, 4.0), |_, _| {}).unwrap();
    let events: Vec<_> = sim.events().iter().map(|e| e.tick).collect();
    assert_eq!(events[0], t);
    assert!((t + NS / 2..=t + NS / 2 + 10).contains(&events[1]), "{} after the edge", events[1] - t);
}

/// A device that works until a certain time.
struct Failing;
struct FailingBatch(Topology);

impl DeviceBuilder for Failing {
    fn claims(&self, circuit: &Circuit, dev: DeviceId) -> bool {
        circuit.devices[dev as usize].name == "bomb"
    }
    fn build(&self, circuit: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        sys.batches.push(Box::new(FailingBatch(Topology {
            devices: devs.to_vec(),
            n_local: 1,
            n_private: 0,
            index: vec![circuit.devices[devs[0] as usize].nodes[0]],
            jacobian: vec![(0, 0)],
            block: 1,
            n_limit: 0,
            n_memory: 0,
            cost_ns: 1.0,
        })));
        Ok(())
    }
}
impl DeviceBatch for FailingBatch {
    fn topology(&self) -> &Topology {
        &self.0
    }
    fn eval(&self, cx: &EvalCx<'_>, _: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        let v = cx.x[self.0.index[0] as usize];
        // A current that jumps with the voltage: no solution when it is pushed.
        let on = v > 0.5;
        out.f[0] = if on { 1.0 } else { 0.0 } + 1e-3 * v;
        out.j[0] = 1e-3;
        if cx.charges {
            out.q[0] = 0.0;
            out.jc[0] = 0.0;
        }
        EvalFlags::default()
    }
}

#[test]
fn when_the_circuit_fails_the_message_says_how_far_the_engines_are() {
    let mut c = Circuit::new("");
    let (a, b) = (c.node("a"), c.node("b"));
    voltage(&mut c, "v", a, points(&[(0.0, 0.0), (5e-9, 0.0), (10e-9, 1.0)]));
    resistor(&mut c, "r", a, b, 100.0);
    resistor(&mut c, "bomb", b, GROUND, 1.0);
    let mut s = Setup::new(c);
    // An engine without lookahead has always run to the end of the last attempt.
    let blind = Claiming::new(Native::new(Script::logic(&[(0, L0)])), |i| i.lookahead = false);
    s.engine("dut", blind).unwrap();
    let mut builders: Vec<&dyn DeviceBuilder> = vec![&Failing];
    builders.extend(sumac_models::builders());
    let e = s.build(&builders).unwrap().run(&spec(1e-9, 20e-9), |_, _| {}).unwrap_err();
    let Error::Analog { reached, source } = &e else { panic!("{e}") };
    assert!((5 * NS..9 * NS).contains(reached), "{reached}: {source}");
    // What it is called depends on where the last step ended, but not the moment.
    let (small, no_rest) = ("time step too small at t = 7.", "the circuit finds no rest at t = 7.");
    assert!(e.to_string().starts_with(small) || e.to_string().starts_with(no_rest), "{e}");
    // Usually the engines are not ahead. If they are, that is part of the story.
    let source = sumac_engine::Error::StepTooSmall { time: 7e-9, unknown: "v(b)".into() };
    let e = Error::Analog { reached: 8 * NS, source }.to_string();
    assert!(e.ends_with("; the digital side has already run to 8 ns and cannot go back"), "{e}");
}

#[test]
fn connections_that_make_no_sense_are_refused() {
    type Case = (&'static str, fn(&mut Setup, EngineId, NodeId) -> Result<(), Error>);
    let cases: [Case; 20] = [
        ("dut has no signal 'b'; its ports are a, x, q, w", |s, e, n| s.input(e, "b", A2d::volts(n, 0.3, 0.7))),
        ("dut.w has 4 signals; name one of them, like w[0]", |s, e, n| s.output(e, "w", D2a::volts(n, 0.0, 1.0))),
        ("dut has no signal 'w[4]'", |s, e, n| s.output(e, "w[4]", D2a::volts(n, 0.0, 1.0))),
        ("dut.q is an output", |s, e, n| s.input(e, "q", A2d::volts(n, 0.3, 0.7))),
        ("dut.a is an input", |s, e, n| s.output(e, "a", D2a::volts(n, 0.0, 1.0))),
        ("dut.x is Real, not Logic", |s, e, n| s.input(e, "x", A2d::volts(n, 0.3, 0.7))),
        ("dut.a is connected twice", |s, e, n| {
            s.tie(e, "a", Value::Logic(L0))?;
            s.input(e, "a", A2d::volts(n, 0.3, 0.7))
        }),
        ("dut.a: thresholds 0.7 and 0.3 are not in order", |s, e, n| s.input(e, "a", A2d::volts(n, 0.7, 0.3))),
        ("dut.a: thresholds NaN", |s, e, n| s.input(e, "a", A2d::volts(n, f64::NAN, 0.3))),
        ("dut.a: the circuit has no node number 99", |s, e, _| s.input(e, "a", A2d::volts(99, 0.3, 0.7))),
        ("dut.a: dut knows no X", |s, e, n| s.input(e, "a", A2d::volts(n, 0.3, 0.7).initial(X))),
        ("dut.a: dut knows no Z", |s, e, _| s.tie(e, "a", Value::Logic(Z))),
        ("dut.q: it would drive ground", |s, e, _| s.output(e, "q", D2a::volts(GROUND, 0.0, 1.0))),
        ("other.q may be X or Z, which dut does not know; say what dut.a should see instead", |s, e, _| {
            let other = s.engine("other", Native::new(Script::logic(&[(0, L0)])))?;
            s.wire((other, "q"), (e, "a"), None)
        }),
        ("there are two engines called 'dut'", |s, _, _| s.engine("dut", Native::new(Nand)).map(|_| ())),
        ("dut: cannot sample every 0 s", |s, e, _| s.sample(e, 0.0, 0.0)),
        ("dut.a is not connected", |_, _, _| Ok(())),
        ("dut: an engine with real inputs cannot run ahead of the analog side", |s, e, n| {
            s.tie(e, "a", Value::Logic(L0))?;
            s.real_input(e, "x", n, GROUND)?;
            s.sync(e, Sync::Speculative);
            Ok(())
        }),
        ("dut: there are no real inputs to sample", |s, e, _| {
            s.tie(e, "a", Value::Logic(L0))?;
            s.tie(e, "x", Value::Real(0.0))?;
            s.sample(e, 0.0, 1e-9)
        }),
        ("a crossing tolerance of 0 s is outside 1 fs to 8000 ms", |s, e, _| {
            s.tie(e, "a", Value::Logic(L0))?;
            s.tie(e, "x", Value::Real(0.0))?;
            s.settings.tolerance = 0.0;
            Ok(())
        }),
    ];
    for (why, connect) in cases {
        let mut c = Circuit::new("");
        let n = c.node("n");
        resistor(&mut c, "r", n, GROUND, 1e3);
        let mut s = Setup::new(c);
        let e = s.engine("dut", Claiming::new(Native::new(Ports), |i| i.four_state = false)).unwrap();
        let Err(e) = connect(&mut s, e, n).and_then(|_| build(s)) else { panic!("accepted: {why}") };
        assert!(e.to_string().starts_with(why), "{e}\ninstead of\n{why}");
    }
}

/// Has every kind of port and does nothing.
#[derive(Clone)]
struct Ports;

impl Model for Ports {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("a", 1), Port::real_input("x"), Port::output("q", 1), Port::output("w", 4)]
    }
    fn act(&mut self, _: &mut Pins) {}
}

#[test]
fn engines_without_lookahead_have_their_limits() {
    let blind = |ports: bool| Claiming::new(Native::new(Ports), move |i| i.lookahead = ports);
    let tied = |s: &mut Setup, e: EngineId, x: bool| {
        s.tie(e, "a", Value::Logic(L0)).unwrap();
        if x {
            s.tie(e, "x", Value::Real(0.0)).unwrap();
        }
    };
    let refused = |s: Setup, why: &str| {
        let Err(e) = build(s) else { panic!("accepted: {why}") };
        assert!(e.to_string().starts_with(why), "{e}");
    };
    let mut s = Setup::new(Circuit::new(""));
    for name in ["one", "two"] {
        let e = s.engine(name, blind(false)).unwrap();
        tied(&mut s, e, true);
    }
    refused(s, "one and two cannot say when they will next change something");

    let mut s = Setup::new(Circuit::new(""));
    let e = s.engine("dut", blind(false)).unwrap();
    tied(&mut s, e, true);
    s.sync(e, Sync::Breakpoint);
    refused(s, "dut: the analog side cannot stop at its events");

    let mut s = Setup::new(Circuit::new(""));
    let e = s.engine("dut", blind(false)).unwrap();
    tied(&mut s, e, false);
    s.real_input(e, "x", GROUND, GROUND).unwrap();
    refused(s, "dut: it does not announce when it reads its real inputs");
}

/// Notes the real input `x` at every call.
#[derive(Clone, Default)]
struct Sampler {
    seen: Rc<RefCell<Vec<(Tick, f64)>>>,
}

impl Model for Sampler {
    fn ports(&self) -> Vec<Port> {
        vec![Port::real_input("x")]
    }
    fn act(&mut self, pins: &mut Pins) {
        let mut seen = self.seen.borrow_mut();
        if pins.first() {
            seen.clear();
        }
        seen.push((pins.now(), pins.real(0)));
    }
}

#[test]
fn an_engine_without_lookahead_is_given_samples_at_the_times_asked_for() {
    let mut c = exact("");
    let n = c.node("n");
    voltage(&mut c, "v", n, sine(0.1, 1.0, 13e6));
    let mut s = Setup::new(c);
    let model = Sampler::default();
    let seen = model.seen.clone();
    let e = s.engine("adc", Claiming::new(Native::new(model), |i| i.lookahead = false)).unwrap();
    s.real_input(e, "x", n, GROUND).unwrap();
    s.sample(e, 0.3e-9, 7.7e-9).unwrap();
    build(s).unwrap().run(&spec(1e-9, 200e-9), |_, _| {}).unwrap();
    let seen = seen.borrow();
    assert_eq!(seen.len(), 27);
    for (k, &(t, v)) in seen[1..].iter().enumerate() {
        assert_eq!(t, 300 * PS + k as Tick * 7700 * PS);
        let want = 0.1 + (TAU * 13e6 * seconds(t)).sin();
        assert!((v - want).abs() < 1e-12, "{v} at {t}, not {want}");
    }
}

/// Sampling times are rounded to what the engine can tell apart, but the rate must
/// not be. An interval of 1.5 ns used to become 2 ns for an engine that counts
/// nanoseconds, and one of a third of a nanosecond lost a femtosecond every third
/// time.
#[test]
fn samples_keep_their_rate() {
    for (unit, first, interval, stop) in [(NS, 0.0, 1.5e-9, 100e-9), (NS, 0.25e-9, 1e-9, 50e-9), (1, 0.0, 1e-9 / 3.0, 3e-6)] {
        let mut c = Circuit::new("");
        let n = c.node("n");
        voltage(&mut c, "v", n, points(&[(0.0, 0.0), (1e-5, 1.0)]));
        let mut s = Setup::new(c);
        let model = Sampler::default();
        let seen = model.seen.clone();
        let engine = Claiming::new(Native::with_precision(model, unit), |i| i.lookahead = false);
        let e = s.engine("adc", engine).unwrap();
        s.real_input(e, "x", n, GROUND).unwrap();
        s.sample(e, first, interval).unwrap();
        build(s).unwrap().run(&spec(1e-7, stop), |_, _| {}).unwrap();
        let times: Vec<Tick> = seen.borrow().iter().map(|s| s.0).filter(|&t| t > 0).collect();
        let all = (0..).map(|k| tick_at(first + k as f64 * interval).next_multiple_of(unit));
        let want: Vec<Tick> = all.take_while(|&t| t <= tick_at(stop)).filter(|&t| t > 0).collect();
        assert!(times == want, "unit {unit}, every {interval:e} s: {:?} instead of {:?}", &times[..9], &want[..9]);
    }
    // Two samples at one moment make no sense.
    let mut s = Setup::new(Circuit::new(""));
    let e = s.engine("adc", Native::with_precision(Sampler::default(), NS)).unwrap();
    let e = s.sample(e, 0.0, 0.9e-9).unwrap_err().to_string();
    assert_eq!(e, "adc: cannot sample every 0.0000000009 s; its unit of time is 1 ns");
}

/// Engines report only the outputs somebody is interested in. The value of any
/// other used to be the one at time 0, without a word.
#[test]
fn open_outputs_have_to_be_asked_for() {
    for asked in [false, true] {
        let mut s = Setup::new(Circuit::new(""));
        s.settings.record = true;
        let e = s.engine("dut", Terse::new(Native::new(Script::logic(&[(0, L0), (10 * NS, L1)])))).unwrap();
        if asked {
            s.watch(e, "q").unwrap();
        }
        let mut sim = build(s).unwrap();
        assert!(sim.value(e, "q").is_err(), "nothing has run yet");
        sim.run(&spec(1e-9, 20e-9), |_, _| {}).unwrap();
        let q = sim.value(e, "q").map_err(|e| e.to_string());
        let why = "dut.q is not connected, so dut does not report it; ask for it with Setup::watch";
        assert_eq!(q, if asked { Ok(Value::Logic(L1)) } else { Err(why.into()) });
        assert_eq!(sim.events().len(), asked as usize);
    }
}

/// Whether an output may be X is checked when it is connected, but by what its
/// engine says of itself. If that is wrong, the receiver must not suffer.
#[test]
fn an_engine_that_knows_no_x_never_gets_one() {
    for (unknown, seen) in [(None, None), (Some(L1), Some(L1))] {
        let mut s = Setup::new(Circuit::new(""));
        let two_state = |info: &mut EngineInfo| info.four_state = false;
        let source = Claiming::new(Native::new(Script::logic(&[(0, L0), (10 * NS, X)])), two_state);
        let source = s.engine("source", source).unwrap();
        let recorder = Recorder::default();
        let log = recorder.log.clone();
        let e = s.engine("dut", Claiming::new(Native::new(recorder), two_state)).unwrap();
        s.wire((source, "q"), (e, "a"), unknown).unwrap();
        let done = build(s).unwrap().run(&spec(1e-9, 20e-9), |_, _| {}).map_err(|e| e.to_string());
        let why = "source.q at 10 ns: it is X, which dut does not know; say what dut.a should see instead";
        assert_eq!(done, if seen.is_some() { Ok(()) } else { Err(why.into()) });
        assert_eq!(log.borrow().get(1).map(|l| l.1), seen);
    }
}

/// Samples the real input `x` at rising edges of `clk`.
#[derive(Clone)]
struct SampleHold {
    phases: [u32; 2],
    seen: Rc<RefCell<Vec<(Tick, f64)>>>,
}

impl Model for SampleHold {
    fn ports(&self) -> Vec<Port> {
        let [x, clk] = self.phases;
        vec![Port::real_input("x").phase(x), Port::input("clk", 1).phase(clk)]
    }
    fn act(&mut self, pins: &mut Pins) {
        if pins.rose(1) {
            self.seen.borrow_mut().push((pins.now(), pins.real(0)));
        }
    }
}

/// A real input is up to date whenever something else happens. That it changes
/// together with the clock is no race, and its phase decides whether a flip-flop
/// sees the voltage of now or that of the last time it was asked.
#[test]
fn real_inputs_that_come_with_a_clock_are_no_race() {
    for (phases, now) in [([0, 0], true), ([0, 1], true), ([1, 0], false)] {
        let mut c = exact("");
        let (n, clk) = (c.node("n"), c.node("clk"));
        let v = |t: f64| 0.2 + 1e7 * t;
        voltage(&mut c, "v", n, points(&[(0.0, v(0.0)), (100e-9, v(100e-9))]));
        voltage(&mut c, "vclk", clk, sine(0.5, 0.5, 100e6));
        let mut s = Setup::new(c);
        let seen = Rc::new(RefCell::new(Vec::new()));
        let e = s.engine("adc", Native::new(SampleHold { phases, seen: seen.clone() })).unwrap();
        s.real_input(e, "x", n, GROUND).unwrap();
        s.input(e, "clk", A2d::volts(clk, 0.4, 0.6)).unwrap();
        let mut sim = build(s).unwrap();
        sim.run(&spec(1e-9, 100e-9), |_, _| {}).unwrap();
        assert_eq!((sim.counters().races, sim.warnings()), (0, &[][..]), "{phases:?}");
        let seen = seen.borrow();
        assert_eq!(seen.len(), 10);
        // The clock also falls: that is when `x` was last read.
        for &(t, x) in seen.iter().skip(1) {
            let off = x - v(seconds(t));
            assert!(if now { off.abs() < 1e-8 } else { off < -0.02 }, "{phases:?}: {x} V at {t}");
        }
    }
}

/// Each run of the same circuit starts with a clean slate.
#[test]
fn warnings_do_not_pile_up() {
    let mut c = Circuit::new("");
    let n = c.node("n");
    voltage(&mut c, "v", n, points(&[(0.0, 0.0), (5e-9, 0.0), (6e-9, 1.0)]));
    let mut s = Setup::new(c);
    let e = s.engine("flop", Native::new(Flop { phases: [0, 1] })).unwrap();
    for input in ["d", "clk"] {
        s.input(e, input, A2d::volts(n, 0.5, 0.5)).unwrap();
    }
    let mut sim = build(s).unwrap();
    for _ in 0..3 {
        sim.run(&spec(1e-9, 10e-9), |_, _| {}).unwrap();
        // Two missing hystereses and a race.
        assert_eq!(sim.warnings().len(), 3, "{:#?}", sim.warnings());
    }
}
