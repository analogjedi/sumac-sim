/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What co-simulation costs: time per digital event, per edge, per crossing and
//! per analog step. Run it with `--release` on an otherwise idle machine.

use sumac_circuit::{Circuit, Device, Kind as Part, NodeId, Source, Wave, GROUND};
use sumac_cosim::*;
use sumac_engine::TranSpec;
use std::time::Instant;

const NS: Tick = 1_000_000;

/// Changes its output every `period`, in between acts `silent` times.
#[derive(Clone)]
struct Clock {
    period: Tick,
    silent: u32,
    count: u32,
}

impl Clock {
    fn new(period: Tick, silent: u32) -> Clock {
        Clock { period, silent, count: 0 }
    }
}

impl Model for Clock {
    fn ports(&self) -> Vec<Port> {
        vec![Port::output("q", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        pins.set(0, self.count / (self.silent + 1) % 2 == 1);
        self.count += 1;
        let next = pins.now() + self.period / (self.silent as Tick + 1);
        pins.wake_at(next);
    }
}

/// Counts edges.
#[derive(Clone)]
struct Counter {
    inputs: u32,
    count: u64,
}

impl Model for Counter {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("a", self.inputs)]
    }
    fn act(&mut self, pins: &mut Pins) {
        self.count += (0..self.inputs).filter(|&k| pins.rose(k)).count() as u64;
    }
}

/// An engine without lookahead that never does anything.
struct Idle(EngineInfo);

impl CosimEngine for Idle {
    fn info(&self) -> &EngineInfo {
        &self.0
    }
    fn start(&mut self, _: &[Change], _: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        Ok(Outcome::blind(0))
    }
    fn advance(&mut self, limit: Tick, _: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        Ok(Outcome::blind(limit))
    }
    fn exchange(&mut self, t: Tick, _: &[Change], _: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        Ok(Outcome::blind(t))
    }
    fn reset(&mut self) -> Result<(), EngineError> {
        Ok(())
    }
}

fn spec(step: f64, stop: f64) -> TranSpec {
    TranSpec { step, stop, max_step: None, uic: false }
}

fn part(c: &mut Circuit, kind: Part, name: &str, nodes: [NodeId; 2], param: &str, value: f64) {
    c.add(Device::new(name, kind, &nodes).with(param, value)).unwrap();
}

/// A source behind an RC low-pass; returns the output.
fn low_pass(c: &mut Circuit, wave: Option<Wave>) -> (NodeId, NodeId) {
    let (a, b) = (c.node("a"), c.node("b"));
    if let Some(wave) = wave {
        c.add(Device::new("v", Part::VSource, &[a, GROUND]).with_source(Source::wave(wave))).unwrap();
    }
    part(c, Part::Resistor, "r", [a, b], "r", 1e3);
    part(c, Part::Capacitor, "c", [b, GROUND], "c", 1e-12);
    (a, b)
}

fn sine(freq: f64) -> Wave {
    Wave::Sin { offset: 0.5, amplitude: 0.5, freq, delay: 0.0, damping: 0.0, phase: 0.0 }
}

fn constant() -> Wave {
    Wave::Pwl { points: vec![(0.0, 1.0)], delay: 0.0, repeat_from: None }
}

/// Shortest and median time of several runs in seconds, and the counters.
fn measure(what: impl Fn() -> (Setup, TranSpec)) -> (f64, f64, Counters) {
    let (setup, spec) = what();
    let mut sim = setup.build(&sumac_models::builders()).unwrap();
    let mut times: Vec<f64> = (0..9)
        .map(|_| {
            let start = Instant::now();
            sim.run(&spec, |_, _| {}).unwrap();
            start.elapsed().as_secs_f64()
        })
        .collect();
    times.sort_by(f64::total_cmp);
    (times[0], times[4], sim.counters())
}

fn load() -> [f64; 3] {
    extern "C" {
        fn getloadavg(loads: *mut f64, n: i32) -> i32;
    }
    let mut l = [0.0; 3];
    // Safety: there is room for three numbers.
    unsafe { getloadavg(l.as_mut_ptr(), 3) };
    l
}

fn main() {
    println!("load average {:.1?}; shortest of 9 runs, median in brackets", load());
    // The difference of two runs, for each of `n` things.
    let show = |what: &str, a: (f64, f64, Counters), b: (f64, f64, Counters), n: u64| {
        let per = |a: f64, b: f64| (a - b) / n as f64 * 1e9;
        println!("{what:<58} {:>8.1} ns [{:.1}]", per(a.0, b.0), per(a.1, b.1));
    };

    // Two engines wired to each other next to a circuit in which nothing happens.
    let digital = |events: bool| {
        measure(|| {
            let mut c = Circuit::new("");
            low_pass(&mut c, Some(constant()));
            let mut s = Setup::new(c);
            if events {
                let a = s.engine("clock", Native::new(Clock::new(10 * NS, 0))).unwrap();
                let b = s.engine("counter", Native::new(Counter { inputs: 1, count: 0 })).unwrap();
                s.wire((a, "q"), (b, "a"), None).unwrap();
            }
            (s, spec(1e-5, 1e-3))
        })
    };
    show("change passed from one engine to another", digital(true), digital(false), 100_000);

    // Events within an engine that change no output.
    let silent = |n: u32| {
        measure(|| {
            let mut c = Circuit::new("");
            low_pass(&mut c, Some(constant()));
            let mut s = Setup::new(c);
            s.engine("clock", Native::new(Clock::new(100_000 * NS, n))).unwrap();
            (s, spec(1e-5, 1e-3))
        })
    };
    show("event inside an engine written in Rust", silent(99_999), silent(0), 1_000_000);

    // The same square wave from an engine and from a voltage source.
    let (edges, period) = (2000, 100e-9);
    let square = |engine: bool| {
        measure(|| {
            let mut c = Circuit::new("");
            let wave = (!engine).then_some(Wave::Pulse {
                v1: 0.0,
                v2: 1.0,
                delay: period,
                rise: 100e-12,
                fall: 100e-12,
                width: period - 100e-12,
                period: 2.0 * period,
                cycles: 0.0,
            });
            let (a, _) = low_pass(&mut c, wave);
            let mut s = Setup::new(c);
            if engine {
                let e = s.engine("clock", Native::new(Clock::new(100 * NS, 0))).unwrap();
                s.output(e, "q", D2a::volts(a, 0.0, 1.0).resistance(0.0)).unwrap();
            }
            (s, spec(1e-7, edges as f64 * period))
        })
    };
    let (by_engine, by_source) = (square(true), square(false));
    let steps = |n: Counters| n.steps as f64 / edges as f64;
    println!("a source needs {:.1} steps per edge, an engine {:.1}", steps(by_source.2), steps(by_engine.2));
    show("edge from an engine rather than a source", by_engine, by_source, edges);
    println!("{:<58} {:>8.1} ns", "  of the whole edge, with all its analog steps", by_engine.0 / edges as f64 * 1e9);

    // A sine through comparators whose thresholds it crosses, or never reaches.
    let sensed = |n: u32, low: f64, high: f64| {
        measure(|| {
            let mut c = Circuit::new("");
            let (_, b) = low_pass(&mut c, Some(sine(1.0137e6)));
            let mut s = Setup::new(c);
            if n > 0 {
                let e = s.engine("counter", Native::new(Counter { inputs: n, count: 0 })).unwrap();
                for k in 0..n {
                    let name = if n == 1 { "a".to_string() } else { format!("a[{k}]") };
                    s.input(e, &name, A2d::volts(b, low, high)).unwrap();
                }
            }
            (s, spec(1e-8, 1e-3))
        })
    };
    let none = sensed(0, 0.0, 1.0);
    let crossing = sensed(1, 0.4, 0.6);
    println!("{:.2} solutions repeated per crossing", crossing.2.cuts as f64 / crossing.2.crossings as f64);
    show("crossing, with the steps it adds", crossing, none, crossing.2.crossings);
    println!("{:<58} {:>8.1} ns", "analog step of this circuit alone", none.0 / none.2.steps as f64 * 1e9);
    let watching = sensed(100, 2.0, 3.0);
    show("one input that does not change, per analog step", watching, none, watching.2.steps * 100);

    // An engine that has to be asked at every step.
    let asked = measure(|| {
        let mut c = Circuit::new("");
        low_pass(&mut c, Some(sine(1.0137e6)));
        let mut s = Setup::new(c);
        let info = EngineInfo { ports: vec![], precision: 1, lookahead: false, resettable: true, four_state: true };
        s.engine("idle", Idle(info)).unwrap();
        (s, spec(1e-8, 1e-3))
    });
    show("engine without lookahead, per analog step", asked, none, asked.2.steps);
    println!("load average {:.1?}", load());
}
