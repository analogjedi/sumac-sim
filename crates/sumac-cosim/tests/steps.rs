/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Co-simulation ends analog steps where it has to. That must not spoil the
//! solution.
//!
//! The solver starts each step from a guess, and a diode takes a bad guess for a
//! solution more readily than anything linear. Hence the diodes.

mod common;
use common::*;
use sumac_circuit::{Circuit, Device, Kind, ModelCard, ModelKind, NodeId, Params, Source, GROUND};
use sumac_cosim::{
    seconds, tick_at, A2d, Cosim, D2a, Logic, Model, Native, Pins, Port, Rails, Setup, Tick, NEVER,
};
use sumac_engine::{Simulator, TranSpec};

const NS: Tick = 1_000_000;
const STOP: Tick = 1000 * NS;

/// Times, and all unknowns of the circuit then.
type Trace = Vec<(f64, Vec<f64>)>;

/// The analog engine alone.
fn analog(c: &Circuit, step: f64) -> Option<Trace> {
    let mut trace = Trace::new();
    let mut sim = Simulator::new(c.clone(), &sumac_models::builders()).unwrap();
    sim.run_transient(&spec(step, seconds(STOP)), |t, x| trace.push((t, x.to_vec()))).ok()?;
    Some(trace)
}

/// The same circuit with small steps and tight tolerances.
fn reference(c: &Circuit) -> Trace {
    let mut c = c.clone();
    c.options.reltol = 1e-6;
    analog(&c, 5e-11).expect("a reference")
}

fn together(sim: &mut Cosim, step: f64) -> Option<Trace> {
    let mut trace = Trace::new();
    sim.run(&spec(step, seconds(STOP)), |t, x| trace.push((t, x.to_vec()))).ok()?;
    Some(trace)
}

/// Greatest difference between two runs at any of these nodes.
fn deviation(a: &Trace, b: &Trace, nodes: &[NodeId]) -> f64 {
    let mut worst = 0.0f64;
    let mut k = 1;
    for (t, x) in a {
        while k + 1 < b.len() && b[k].0 < *t {
            k += 1;
        }
        let ((t0, x0), (t1, x1)) = (&b[k - 1], &b[k]);
        for n in nodes.iter().map(|&n| n as usize) {
            worst = worst.max((x[n] - x0[n] - (x1[n] - x0[n]) * (t - t0) / (t1 - t0)).abs());
        }
    }
    worst
}

fn diode(c: &mut Circuit, name: &str, nodes: [NodeId; 2], card: &[(&str, f64)]) {
    let mut params = Params::default();
    for &(name, value) in card {
        params.set(name, value);
    }
    let model = c.add_model(ModelCard { name: name.into(), kind: ModelKind::D, params });
    c.add(Device::new(name, Kind::Diode, &nodes).with_model(model)).unwrap();
}

/// A low-pass whose output a diode clamps at 0.6 V, driven by a sine from 0 to
/// 1 V.
fn clamp() -> (Circuit, NodeId) {
    let mut c = Circuit::new("");
    let (a, o) = (c.node("a"), c.node("o"));
    voltage(&mut c, "v", a, sine(0.5, 0.5, 20e6));
    resistor(&mut c, "r", a, o, 1e3);
    capacitor(&mut c, "c", o, 0, 1e-12);
    diode(&mut c, "d", [o, GROUND], &[("is", 1e-14), ("cjo", 2e-12), ("m", 0.5)]);
    (c, o)
}

/// Wakes up at given times, which must be more than one, and does nothing. In an
/// engine with a real input that is enough to end a step there.
#[derive(Clone)]
struct Sampler(Vec<Tick>);

impl Model for Sampler {
    fn ports(&self) -> Vec<Port> {
        vec![Port::real_input("v")]
    }
    fn act(&mut self, pins: &mut Pins) {
        let next = self.0.iter().find(|&&t| t > pins.now());
        pins.wake_at(next.copied().unwrap_or(NEVER));
    }
}

/// The clamp at reltol 1e-3.
const TOLERANCE: f64 = 1e-3;

/// Two points of the solution can hardly be closer to each other than this, and
/// a step of ordinary length follows. The error must stay below the tolerance. It
/// used to be 5 V, without any message.
#[test]
fn crossings_femtoseconds_apart_do_no_harm() {
    let (c, o) = clamp();
    let exact = reference(&c);
    let alone = deviation(&analog(&c, 2e-9).unwrap(), &exact, &[o]);
    for gap in [1e-12, 1e-13, 2e-14, 1.2e-14, 3e-15, 1.2e-15] {
        let mut s = Setup::new(c.clone());
        s.settings.tolerance = if gap > 1e-14 { 1e-14 } else { 1e-15 };
        for k in 0..4 {
            let e = s.engine(&format!("e{k}"), Native::new(Recorder::default())).unwrap();
            // The voltage passes 0.3 V at 40 V/us.
            let v = 0.3 + 4e7 * gap * k as f64;
            s.input(e, "a", A2d::volts(o, v, v + 0.1)).unwrap();
        }
        let mut sim = build(s).unwrap();
        let trace = together(&mut sim, 2e-9).unwrap();
        assert_eq!(sim.counters().crossings, 4 * 39);
        let shortest = trace.windows(2).map(|w| w[1].0 - w[0].0).fold(f64::MAX, f64::min);
        assert!(shortest < 1.01 * gap, "the crossings were to be {gap:e} s apart, not {shortest:e} s");
        let error = deviation(&trace, &exact, &[o]);
        assert!(error < TOLERANCE, "{error} V with crossings {gap:e} s apart, {alone} V without any");
    }
}

/// The same for bursts of ten samples, after which nothing happens for a while.
/// Half a period later comes the next one. It matters what the circuit is doing
/// then. Nor may a burst cost much more than its ten steps.
#[test]
fn bursts_of_samples_do_no_harm() {
    let (c, o) = clamp();
    let exact = reference(&c);
    let plain = analog(&c, 2e-9).unwrap();
    let alone = deviation(&plain, &exact, &[o]);
    for gap in [10, 100, 1000, 10_000] {
        for phase in (NS..25 * NS).step_by(2 * NS as usize) {
            let mut s = Setup::new(c.clone());
            let bursts = (0..40).flat_map(|k| (0..10).map(move |i| 25 * NS * k + phase + gap * i));
            let e = s.engine("adc", Native::new(Sampler(bursts.collect()))).unwrap();
            s.real_input(e, "v", o, GROUND).unwrap();
            let what = format!("samples {gap} fs apart from {phase} fs on");
            let trace = together(&mut build(s).unwrap(), 2e-9).unwrap_or_else(|| panic!("{what}: fails"));
            let error = deviation(&trace, &exact, &[o]);
            assert!(error < TOLERANCE, "{what}: {error} V, without any {alone} V");
            let more = (trace.len() - plain.len()) as f64 / 40.0;
            assert!(more < 14.0, "{what}: {more} more steps for each burst");
        }
    }
}

/// A single edge of 1 V behind a low-pass of 100 ps, if wanted with a diode at the
/// output, and an engine that samples the output.
struct Edge {
    /// The edge is the output of an engine.
    digital: bool,
    diode: bool,
    /// How long it takes, in seconds.
    length: f64,
}

impl Edge {
    const START: Tick = 10 * NS;
    const TAU: f64 = 1e-10;

    fn circuit(&self, analog: bool) -> (Circuit, NodeId, NodeId) {
        let mut c = Circuit::new("");
        let (a, o) = (c.node("a"), c.node("o"));
        resistor(&mut c, "r", a, o, 1e3);
        capacitor(&mut c, "c", o, 0, Edge::TAU / 1e3);
        if self.diode {
            diode(&mut c, "d", [o, GROUND], &[("is", 1e-14), ("cjo", 1e-13), ("m", 0.5)]);
        }
        if analog {
            let start = seconds(Edge::START);
            voltage(&mut c, "v", a, points(&[(0.0, 0.0), (start, 0.0), (start + self.length, 1.0)]));
        }
        (c, a, o)
    }
    /// The output, with samples at these times after the beginning of the edge.
    fn with_samples(&self, samples: &[Tick]) -> Option<Vec<(f64, f64)>> {
        let (c, a, o) = self.circuit(!self.digital);
        let mut s = Setup::new(c);
        if self.digital {
            let script = [(0, Logic::L0), (Edge::START, Logic::L1)];
            let e = s.engine("source", Native::new(Script::logic(&script))).unwrap();
            let output = D2a::volts(a, 0.0, 1.0).edges(self.length, self.length).resistance(0.0);
            s.output(e, "q", output).unwrap();
        }
        let times = [0].iter().chain(samples).map(|t| Edge::START + t).collect();
        let e = s.engine("adc", Native::new(Sampler(times))).unwrap();
        s.real_input(e, "v", o, GROUND).unwrap();
        let trace = together(&mut build(s).unwrap(), 5e-9)?;
        Some(trace.iter().map(|(t, x)| (*t, x[o as usize])).collect())
    }
    /// The output as it should be, without a diode.
    fn exact(&self, t: f64) -> f64 {
        let ramp = |t: f64| if t > 0.0 { t + Edge::TAU * (-t / Edge::TAU).exp_m1() } else { 0.0 };
        let t = t - seconds(Edge::START);
        (ramp(t) - ramp(t - self.length)) / self.length
    }
    fn error(&self, samples: &[Tick]) -> f64 {
        let trace = self.with_samples(samples).unwrap();
        trace.iter().map(|&(t, v)| (v - self.exact(t)).abs()).fold(0.0, f64::max)
    }
}

/// Samples every `interval` up to and including `last`.
fn every(interval: Tick, last: Tick) -> Vec<Tick> {
    (1..=last / interval).map(|k| interval * k).collect()
}

/// Nobody controls the error of the first step after a corner, or after points
/// that were too close to each other. Samples before it must not make the solver
/// think that it may be a long one. It used to be a tenth of the longest step
/// allowed.
#[test]
fn samples_around_an_edge_do_no_harm() {
    let cases = [
        ("two during the edge", every(5000, 10_000)),
        ("some during the edge", every(5000, 50_000)),
        ("until just before its end", every(5000, 95_000)),
        ("until its end", every(5000, 100_000)),
        ("too dense for the solver to choose anything", every(1000, 100_000)),
        ("until 1 fs before its end", [every(1000, 99_000), vec![99_999]].concat()),
        ("only 2 fs before its end", vec![99_998]),
        ("beyond it, the last two 1 fs apart", [every(5000, 150_000), vec![150_001]].concat()),
    ];
    // The end of the edge need not be a whole number of femtoseconds.
    for (digital, length) in [(true, 1e-10), (false, 1e-10), (true, 0.999997e-10), (false, 1.000004e-10)] {
        let edge = Edge { digital, diode: false, length };
        let alone = edge.error(&[]);
        assert!(alone < 5e-3, "{alone} V even without samples");
        for (what, samples) in &cases {
            let error = edge.error(samples);
            assert!(
                error < 1.5 * alone,
                "{error} V with samples {what}, {alone} V without; digital: {digital}, length {length:e}"
            );
        }
    }
}

/// With a diode, a step much longer than the one before it goes wrong in another
/// way: the solver follows the slope and takes what it finds there for the
/// solution. That used to give up to 8 V, or none at all. The solver alone is
/// wrong by 17 mV here.
#[test]
fn samples_during_an_edge_do_not_harm_a_diode() {
    for digital in [true, false] {
        let edge = Edge { digital, diode: true, length: 1e-10 };
        let (c, _, o) = edge.circuit(true);
        let exact: Vec<_> = reference(&c).iter().map(|(t, x)| (*t, vec![x[o as usize]])).collect();
        for interval in [200, 1000, 2500, 5000, 10_000, 25_000] {
            for last in [30_000, 50_000, 80_000, 95_000, 100_000, 120_000, 150_000] {
                for close in [None, Some(1), Some(10), Some(100)] {
                    let mut samples = every(interval, last - 200);
                    samples.extend(close.map(|gap| last - gap));
                    samples.push(last);
                    let what = format!("samples every {interval} fs until {last} fs, {close:?} before, {digital}");
                    let trace = edge.with_samples(&samples).unwrap_or_else(|| panic!("{what}: fails"));
                    let trace: Vec<_> = trace.iter().map(|&(t, v)| (t, vec![v])).collect();
                    let error = deviation(&trace, &exact, &[0]);
                    assert!(error < 0.05, "{what}: {error} V");
                }
            }
        }
    }
}

/// An edge that is taken back halfway does not end where it would have. The solver
/// does not start afresh there, so its steps have to be watched as anywhere else.
/// Two samples 1 fs apart at that moment used to give 10 V.
#[test]
fn an_edge_that_is_taken_back_leaves_no_corner() {
    let (c, o) = clamp();
    let exact = reference(&c);
    let alone = deviation(&analog(&c, 2e-9).unwrap(), &exact, &[o]);
    let samples_at = |old_end: Tick, script: &[(Tick, Logic)]| {
        // The output has a node of its own and nothing to do with the diode.
        let mut c = c.clone();
        let elsewhere = c.node("elsewhere");
        let mut s = Setup::new(c);
        let e = s.engine("source", Native::new(Script::logic(script))).unwrap();
        s.output(e, "q", D2a::volts(elsewhere, 0.0, 1.0).edges(1e-8, 1e-8)).unwrap();
        let e = s.engine("adc", Native::new(Sampler(vec![old_end - 1, old_end]))).unwrap();
        s.real_input(e, "v", o, GROUND).unwrap();
        together(&mut build(s).unwrap(), 2e-9).map_or(f64::INFINITY, |trace| deviation(&trace, &exact, &[o]))
    };
    for start in (20 * NS..70 * NS).step_by(NS as usize / 2) {
        let taken_back = [(0, Logic::L0), (start, Logic::L1), (start + NS, Logic::L0)];
        let error = samples_at(start + 10 * NS, &taken_back);
        assert!(error < 2.0 * TOLERANCE, "{error} V with an edge from {start} fs on, {alone} V without samples");
    }
}

/// Late in a run of seconds a picosecond is hardly more than one instant. If an event
/// ended a step on the way up the edge, the solver met the second corner unprepared and
/// gave up: "time step too small". Two samples in one instant see one state.
#[test]
fn an_edge_of_a_picosecond_works_in_a_run_of_seconds() {
    const EDGE: Tick = 1000;
    let start = tick_at(0.8);
    let rounds: [&[Tick]; 7] =
        [&[], &[1], &[EDGE / 2], &[EDGE - 1], &[EDGE - 1, EDGE], &[EDGE - 100, EDGE], &[EDGE, EDGE + 1]];
    for samples in rounds {
        let mut c = Circuit::new("");
        let (a, o) = (c.node("a"), c.node("o"));
        resistor(&mut c, "r", a, o, 1e3);
        capacitor(&mut c, "c", o, 0, 1e-3);
        let mut s = Setup::new(c);
        let e = s.engine("source", Native::new(Script::logic(&[(0, Logic::L0), (start, Logic::L1)]))).unwrap();
        s.output(e, "q", D2a::volts(a, 0.0, 1.0).edges(0.0, 0.0).resistance(0.0)).unwrap();
        let times = [0].iter().chain(samples).map(|t| start + t).collect();
        let e = s.engine("adc", Native::new(Sampler(times))).unwrap();
        s.real_input(e, "v", o, GROUND).unwrap();
        let mut worst = 0.0f64;
        let done = build(s).unwrap().run(&spec(0.16, 8.0), |t, x| {
            let since = t - seconds(start);
            assert!(t < seconds(start + EDGE) + sumac_engine::instant(t) || x[a as usize] == 1.0, "samples {samples:?}: {} V", x[a as usize]);
            worst = worst.max((x[o as usize] - if since > 0.0 { -(-since).exp_m1() } else { 0.0 }).abs());
        });
        done.unwrap_or_else(|e| panic!("samples {samples:?}: {e}"));
        assert!(worst < 0.01, "samples {samples:?}: {worst} V");
    }
}

/// The end of an edge may lie a little after a sample, because of rounding or
/// because its length is no whole number of femtoseconds. That is the same moment
/// and takes one step, not two.
#[test]
fn an_edge_that_ends_next_to_a_sample_takes_one_step() {
    let start = seconds(Edge::START);
    // Rounded up by one bit; 0.4 fs later; 0.4 fs earlier.
    let one_bit = (1000..).find(|&t| start + seconds(t) > seconds(Edge::START + t)).unwrap();
    for (sample, length) in [(one_bit, seconds(one_bit)), (100_000, 1.000004e-10), (100_000, 0.999996e-10)] {
        for digital in [true, false] {
            let trace = Edge { digital, diode: false, length }.with_samples(&[sample]).unwrap();
            let there: Vec<f64> = trace.iter().map(|p| p.0).filter(|&t| tick_at(t) == Edge::START + sample).collect();
            assert_eq!(there, [start + length], "sample {sample} fs, edge {length:e} s, digital: {digital}");
        }
    }
}

/// Two edges that end almost together. If there is less than about 1e-11 of its
/// longest step between the ends, the solver sees only one, and a step to the
/// other would be too short for it anyway.
#[test]
fn edges_may_end_almost_together() {
    let error = |gap: f64, samples: Vec<Tick>| {
        let edges = [1e-10, 1e-10 + gap].map(|length| Edge { digital: true, diode: false, length });
        let mut c = Circuit::new("");
        let mut drivers = Vec::new();
        for (k, edge) in edges.iter().enumerate() {
            let (a, o) = (c.node(&format!("a{k}")), c.node(&format!("o{k}")));
            resistor(&mut c, &format!("r{k}"), a, o, 1e3);
            capacitor(&mut c, &format!("c{k}"), o, 0, Edge::TAU / 1e3);
            drivers.push((o, D2a::volts(a, 0.0, 1.0).edges(edge.length, edge.length).resistance(0.0)));
        }
        let mut s = Setup::new(c);
        for (k, (_, driver)) in drivers.iter().enumerate() {
            let script = [(0, Logic::L0), (Edge::START, Logic::L1)];
            let e = s.engine(&format!("source{k}"), Native::new(Script::logic(&script))).unwrap();
            s.output(e, "q", *driver).unwrap();
        }
        let times = [0].iter().chain(&samples).map(|t| Edge::START + t).collect();
        let e = s.engine("adc", Native::new(Sampler(times))).unwrap();
        s.real_input(e, "v", drivers[0].0, GROUND).unwrap();
        let trace = together(&mut build(s).unwrap(), 5e-9).unwrap_or_else(|| panic!("{gap:e} s apart: fails"));
        let each = edges.iter().zip(&drivers).flat_map(|(edge, (o, _))| {
            trace.iter().map(|(t, x)| (x[*o as usize] - edge.exact(*t)).abs())
        });
        each.fold(0.0, f64::max)
    };
    let alone = error(0.0, vec![]);
    for gap in [0.0, 2e-24, 1e-22, 3e-20, 1e-17, 2e-16, 7e-16, 3e-15, 2e-14, 3e-13] {
        for interval in [1000, 5000] {
            let error = error(gap, every(interval, 100_000));
            assert!(error < 1.5 * alone, "{error} V if the ends are {gap:e} s apart, {alone} V without samples");
        }
    }
}

/// A source that jumps between two levels at random times, followed by a chain
/// of low-passes and diodes.
struct Case {
    circuit: Circuit,
    nodes: Vec<NodeId>,
    levels: (f64, f64),
    edge: f64,
    script: Vec<(Tick, Logic)>,
    rng: Rng,
}

impl Case {
    fn new(seed: u64) -> Case {
        let mut rng = Rng(seed);
        let r = &mut rng;
        let mut log = |a: f64, b: f64| r.between(a.ln(), b.ln()).exp();
        let edge = log(1e-12, 1e-9);
        let (mut script, mut t) = (vec![(0, Logic::L0)], 0.0);
        loop {
            // No edge begins before the last one has ended.
            t += 1.5 * edge + log(1e-11, 1e-7);
            if tick_at(t) >= STOP {
                break;
            }
            script.push((tick_at(t), if script.len() % 2 == 1 { Logic::L1 } else { Logic::L0 }));
        }
        let mut c = Circuit::new("");
        c.options.reltol = 1e-4;
        let mut last = c.node("in");
        let mut nodes = Vec::new();
        for k in 0..3 {
            let o = c.node(&format!("o{k}"));
            resistor(&mut c, &format!("r{k}"), last, o, log(100.0, 1e4));
            capacitor(&mut c, &format!("c{k}"), o, 0, log(1e-13, 1e-11));
            let card = [("is", log(1e-16, 1e-12)), ("cjo", log(1e-13, 1e-11)), ("m", 0.5)];
            let up = log(1.0, 4.0) < 2.0;
            diode(&mut c, &format!("d{k}"), if up { [o, GROUND] } else { [GROUND, o] }, &card);
            nodes.push(o);
            last = o;
        }
        let levels = (r.between(-0.8, 0.0), r.between(0.5, 1.5));
        Case { circuit: c, nodes, levels, edge, script, rng }
    }

    /// With an analog source.
    fn analog(&self) -> Circuit {
        let level = |v: Logic| if v == Logic::L1 { self.levels.1 } else { self.levels.0 };
        let mut p = vec![(0.0, self.levels.0)];
        for w in self.script.windows(2) {
            let t = seconds(w[1].0);
            p.extend([(t, level(w[0].1)), (t + self.edge, level(w[1].1))]);
        }
        let mut c = self.circuit.clone();
        let input = c.node("in");
        voltage(&mut c, "v", input, points(&p));
        c
    }

    /// With the output of an engine as the source, and others that watch: up to
    /// four comparators, some of which switch almost together, and bursts of
    /// samples.
    fn mixed(mut self) -> Cosim {
        let mut s = Setup::new(self.circuit.clone());
        let e = s.engine("source", Native::new(Script::logic(&self.script))).unwrap();
        let rails = Rails::volts(self.levels.0, self.levels.1);
        let output = D2a::new(self.circuit.node("in"), rails).edges(self.edge, self.edge).resistance(0.0);
        s.output(e, "q", output).unwrap();
        let r = &mut self.rng;
        let (mut node, mut v) = (self.nodes[0], 0.3);
        for k in 0..r.below(5) {
            if r.chance(0.5) {
                (node, v) = (r.pick(&self.nodes), r.between(-0.5, 0.6));
            }
            v += r.between(-18.0, -7.0).exp();
            let e = s.engine(&format!("e{k}"), Native::new(Recorder::default())).unwrap();
            s.input(e, "a", A2d::volts(node, v - 0.02, v)).unwrap();
        }
        if r.chance(0.5) {
            let mut times = Vec::new();
            while times.last().is_none_or(|&t| t < STOP) {
                let gap = r.between(3.0, 14.0).exp() as Tick;
                let first = times.last().unwrap_or(&0) + NS + r.below(200 * NS);
                times.extend((0..1 + r.below(10)).map(|i| first + gap * i));
            }
            let e = s.engine("adc", Native::new(Sampler(times))).unwrap();
            s.real_input(e, "v", self.nodes[0], GROUND).unwrap();
        }
        build(s).unwrap()
    }
}

/// While nothing happens on the digital side, the analog engine takes the same
/// steps as alone, bit for bit, corners included.
#[test]
fn an_engine_that_sees_nothing_changes_nothing() {
    for seed in 0..30 {
        for uic in [false, true] {
            let spec = TranSpec { uic, ..spec(5e-9, seconds(STOP)) };
            let case = Case::new(seed);
            let c = case.analog();
            let mut alone = Trace::new();
            let mut sim = Simulator::new(c.clone(), &sumac_models::builders()).unwrap();
            sim.run_transient(&spec, |t, x| alone.push((t, x.to_vec()))).unwrap();
            let mut s = Setup::new(c);
            let e = s.engine("dut", Native::new(Recorder::default())).unwrap();
            s.input(e, "a", A2d::volts(case.nodes[2], 5.0, 6.0)).unwrap();
            let mut trace = Trace::new();
            build(s).unwrap().run(&spec, |t, x| trace.push((t, x.to_vec()))).unwrap();
            assert!(trace == alone, "case {seed}, uic: {uic}");
        }
    }
}

/// Whether the source is an analog one or the output of an engine, and whether
/// anybody watches, must not matter to the circuit. The solver misjudges a step
/// now and then, with or without engines, but not often.
#[test]
fn random_circuits_do_not_mind_engines() {
    let mut off = Vec::new();
    for seed in 0..100 {
        let case = Case::new(seed);
        let c = case.analog();
        let exact = reference(&c);
        let nodes = case.nodes.clone();
        let alone = deviation(&analog(&c, 5e-9).unwrap(), &exact, &nodes);
        let trace = together(&mut case.mixed(), 5e-9).unwrap_or_else(|| panic!("case {seed} fails"));
        let error = deviation(&trace, &exact, &nodes);
        if error > 3.0 * alone {
            off.push(format!("case {seed}: {error} V, with an analog source {alone} V"));
        }
    }
    assert!(off.len() <= 3, "{off:#?}");
}

/// A switch that discharges a capacitor from 7 V to 3 V whenever it gets there. The
/// engine ends its steps where the switch is thrown; crossings and samples end others.
/// Neither may disturb the other, or get lost.
#[test]
fn a_switch_is_thrown_between_crossings_and_samples() {
    let mut c = Circuit::new("");
    let (a, o) = (c.node("a"), c.node("o"));
    voltage(&mut c, "v", a, Source::dc(10.0));
    resistor(&mut c, "r", a, o, 1e4);
    capacitor(&mut c, "c", o, 0, 1e-12);
    let mut params = Params::default();
    for (name, value) in [("vt", 5.0), ("vh", 2.0), ("ron", 100.0), ("roff", 1e12)] {
        params.set(name, value);
    }
    let model = c.add_model(ModelCard { name: "s".into(), kind: ModelKind::Sw, params });
    c.add(Device::new("s", Kind::Switch, &[o, GROUND, o, GROUND]).with_model(model)).unwrap();
    // Up towards 10 V and down towards 0.099 V.
    let (up, down) = (1e-8 * (7f64 / 3.0).ln(), 1e-8 / 101.0 * ((7f64 - 10.0 / 101.0) / (3.0 - 10.0 / 101.0)).ln());
    let first = 1e-8 * (10f64 / 3.0).ln();
    for samples in [vec![], (1..900).map(|k| k * NS + k * k).collect()] {
        let mut s = Setup::new(c.clone());
        let e = s.engine("comparator", Native::new(Recorder::default())).unwrap();
        s.input(e, "a", A2d::volts(o, 4.0, 6.0)).unwrap();
        let e = s.engine("adc", Native::new(Sampler([0].into_iter().chain(samples).collect()))).unwrap();
        s.real_input(e, "v", o, GROUND).unwrap();
        let mut sim = build(s).unwrap();
        // There is no operating point to start from.
        let mut trace = Trace::new();
        let spec = TranSpec { uic: true, ..spec(1e-9, seconds(STOP)) };
        sim.run(&spec, |t, x| trace.push((t, x.to_vec()))).unwrap();
        let falls: Vec<f64> = trace
            .windows(2)
            .filter(|w| w[0].1[o as usize] > 5.0 && w[1].1[o as usize] <= 5.0)
            .map(|w| w[0].0)
            .collect();
        assert_eq!(falls.len(), 1 + ((1e-6 - first) / (up + down)) as usize);
        for (k, t) in falls.iter().enumerate() {
            let late = t - first - k as f64 * (up + down);
            assert!(late.abs() < 1e-3 * t + 1e-10, "discharge {k} is {late:e} s late");
        }
        // High above 6 V, low below 4 V, once each time.
        assert!(sim.counters().crossings.abs_diff(2 * falls.len() as u64) <= 1, "{} crossings", sim.counters().crossings);
    }
}
