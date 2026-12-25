/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Random engines that do their worst within the rules, connected at random.
//!
//! Everything they do is written down. From that and the known waveforms of the
//! sources, the test computes on its own what every voltage and every digital
//! input should have been, and compares.

mod common;
use common::*;
use sumac_circuit::{Circuit, NodeId, GROUND};
use sumac_cosim::*;
use std::cell::{Cell, RefCell};
use std::f64::consts::TAU;
use std::rc::Rc;

const PS: Tick = 1_000;
const NS: Tick = 1_000_000;

/// What an engine saw and did: time, signal, value.
type Journal = Rc<RefCell<Vec<(Tick, u32, Value)>>>;

/// An engine that acts at random times and reacts to inputs at random.
struct Chaos {
    info: EngineInfo,
    seed: u64,
    rng: Rng,
    now: Tick,
    /// Own events: one that always plans the next, and single ones.
    pulse: Tick,
    extra: Vec<Tick>,
    /// Calls at the present time, to let answers without delay die out.
    rounds: u32,
    /// At the start, before the present moment, and now.
    initial: Vec<(u32, Value)>,
    earlier: Vec<(u32, Value)>,
    outputs: Vec<(u32, Value)>,
    /// Without lookahead: also run the slot at the limit.
    eager: bool,
    /// With lookahead: sometimes announce an event too early.
    cautious: bool,
    journal: Journal,
    /// The committed analog time, which only the test knows.
    committed: Rc<Cell<Tick>>,
}

impl Chaos {
    /// A time to wait: from a single unit up to 10 ns.
    fn gap(&mut self) -> Tick {
        let (u, r) = (self.info.precision, &mut self.rng);
        let g = match r.below(8) {
            0 => u,
            1 => u * (1 + r.below(10)),
            2 => 1 + r.below(100 * PS),
            3 | 4 => 1 + r.below(2 * NS),
            // Together with others.
            5 => (self.now + 1).next_multiple_of(NS) - self.now,
            6 => 10 * NS,
            _ => 1 + r.below(5 * NS),
        };
        g.next_multiple_of(u)
    }
    fn next(&self) -> Tick {
        self.extra.iter().fold(self.pulse, |a, &b| a.min(b))
    }

    /// Execute the slot at `t`.
    fn slot(&mut self, t: Tick, inputs: &[Change], out: &mut Vec<Change>) {
        assert!(t >= self.now && t.is_multiple_of(self.info.precision), "at {}, called for {t}", self.now);
        assert!(self.next() >= t, "an event before {t} has been skipped");
        assert!(t >= self.committed.get(), "at work in the analog past: {t} is before {}", self.committed.get());
        self.rounds = if t == self.now { self.rounds + 1 } else { 0 };
        if self.rounds == 0 {
            self.earlier = self.outputs.clone();
        }
        self.now = t;
        self.journal.borrow_mut().extend(inputs.iter().map(|c| (t, c.id, c.value)));

        let mut change = false;
        if self.pulse == t {
            self.pulse = t + self.gap();
            change |= self.rng.chance(0.6);
        }
        if self.extra.contains(&t) {
            self.extra.retain(|&e| e != t);
            change |= self.rng.chance(0.8);
        }
        // What arrives during the search for the initial state must not matter.
        if t > 0 && self.rounds < 3 {
            for _ in inputs {
                change |= self.rng.chance(0.3);
                // Not more than a few, or loops breed ever more events.
                if self.extra.len() < 4 && self.rng.chance(0.3) {
                    let later = t + self.gap();
                    self.extra.push(later);
                }
            }
        }
        if change && !self.outputs.is_empty() {
            for _ in 0..1 + self.rng.below(2) {
                let k = self.rng.below(self.outputs.len() as u64) as usize;
                let (id, old) = self.outputs[k];
                let back = self.earlier[k].1;
                let value = match old {
                    // Take back what has changed at this very moment.
                    _ if old != back && self.rng.chance(0.5) => back,
                    Value::Real(_) => Value::Real(self.rng.between(0.0, 1.0)),
                    Value::Logic(v) if v != Logic::X && self.rng.chance(0.1) => Value::Logic(Logic::X),
                    Value::Logic(v) => Value::Logic((v != Logic::L1).into()),
                };
                self.outputs[k].1 = value;
                out.push(Change { id, value });
                self.journal.borrow_mut().push((t, id, value));
            }
        }
    }

    /// `done`: the slot at `tick` has been executed.
    fn outcome(&mut self, tick: Tick, done: bool) -> Outcome {
        let u = self.info.precision;
        let (first, mut next) = (tick + done as Tick * u, self.next());
        if self.cautious && next > first && self.rng.chance(0.2) {
            next = first + self.rng.below((next - first) / u) * u;
        }
        // Without lookahead nobody may look at this number.
        Outcome::at(tick, if self.info.lookahead { next } else { 7 })
    }
}

impl CosimEngine for Chaos {
    fn info(&self) -> &EngineInfo {
        &self.info
    }
    fn start(&mut self, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        out.extend(self.outputs.iter().map(|&(id, value)| Change { id, value }));
        let mut j = self.journal.borrow_mut();
        j.clear();
        j.extend(inputs.iter().chain(&*out).map(|c| (0, c.id, c.value)));
        drop(j);
        self.pulse = self.gap();
        Ok(self.outcome(0, true))
    }
    fn advance(&mut self, limit: Tick, out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        assert!(limit > self.now);
        loop {
            let t = self.next();
            if t > limit || (t == limit && !self.eager) {
                (self.now, self.rounds) = (limit, 0);
                return Ok(self.outcome(limit, false));
            }
            self.slot(t, &[], out);
            if !out.is_empty() {
                return Ok(self.outcome(t, true));
            }
        }
    }
    fn exchange(&mut self, t: Tick, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        self.slot(t, inputs, out);
        Ok(self.outcome(t, true))
    }
    fn reset(&mut self) -> Result<(), EngineError> {
        self.rng = Rng(self.seed);
        (self.now, self.rounds) = (0, 0);
        self.outputs = self.initial.clone();
        self.earlier = self.initial.clone();
        self.extra.clear();
        Ok(())
    }
}

/// A waveform of straight lines.
#[derive(Clone, Debug)]
struct Lines {
    /// Time and value of each corner.
    corners: Vec<(f64, f64)>,
    /// How much later than given here the edges may be.
    late: f64,
}

impl Lines {
    fn new(corners: Vec<(f64, f64)>) -> Lines {
        Lines { corners, late: 0.0 }
    }
    fn at(&self, t: f64) -> f64 {
        let k = self.corners.partition_point(|p| p.0 <= t);
        let (t0, v0) = self.corners[k - 1];
        match self.corners.get(k) {
            Some(&(t1, v1)) => v0 + (v1 - v0) * (t - t0) / (t1 - t0),
            None => v0,
        }
    }

    /// By how much a voltage may differ from this: while an edge is late, the
    /// voltage still follows the slope before it.
    fn doubt(&self) -> f64 {
        let slopes = self.corners.windows(2).map(|w| (w[1].1 - w[0].1) / (w[1].0 - w[0].0));
        let (low, high) = slopes.fold((0.0f64, 0.0f64), |(a, b), s| (a.min(s), b.max(s)));
        self.late * (high - low)
    }

    /// What a bridge makes of these output changes, the first of which is the
    /// state at time 0. `when` gives the first and last analog time of a tick.
    fn driven(changes: &[(Tick, Value)], b: &D2a, when: impl Fn(Tick) -> (f64, f64)) -> Lines {
        let level = |v: Value| match v {
            Value::Logic(Logic::X) => 0.5,
            Value::Logic(v) => (v == Logic::L1) as u32 as f64,
            Value::Real(v) => v,
        };
        let mut target = level(changes[0].1);
        let mut line = Lines::new(vec![(0.0, target)]);
        for (k, &(t, v)) in changes.iter().enumerate().skip(1) {
            // Of several changes at one moment the last one counts.
            if changes.get(k + 1).is_some_and(|c| c.0 == t) || level(v) == target {
                continue;
            }
            target = level(v);
            // The solver may take steps so short that several end within one tick.
            // An engine without lookahead may act on any of them.
            let (start, last) = when(t + tick_at(b.delay));
            line.late += last - start;
            let here = line.at(start);
            line.corners.retain(|p| p.0 < start);
            let edge = if target > here { b.rise } else { b.fall };
            let swing = if matches!(v, Value::Real(_)) { 1.0 } else { (target - here).abs() };
            line.corners.extend([(start, here), (start + (edge * swing).max(1e-12), target)]);
        }
        line
    }

    /// When a comparator with these thresholds changes, and to what.
    fn crossings(&self, (v_il, v_ih): (f64, f64)) -> Vec<(f64, Logic)> {
        let mut state = self.corners[0].1 >= v_ih;
        let mut found = Vec::new();
        for w in self.corners.windows(2) {
            let ((t0, a), (t1, b)) = (w[0], w[1]);
            let threshold = if state { v_il } else { v_ih };
            if (state && b <= threshold) || (!state && b >= threshold) {
                state = !state;
                found.push((t0 + (threshold - a) / (b - a) * (t1 - t0), state.into()));
            }
        }
        found
    }
}

/// A voltage of which the test knows what it should be.
#[derive(Clone)]
enum Known {
    Lines(Lines),
    Sine { offset: f64, amplitude: f64, f: f64 },
    /// Driven by this output of this engine.
    Output { engine: usize, id: u32, bridge: D2a },
}

impl Known {
    fn doubt(&self) -> f64 {
        if let Known::Lines(l) = self { l.doubt() } else { 0.0 }
    }
    fn at(&self, t: f64) -> f64 {
        match self {
            Known::Lines(l) => l.at(t),
            Known::Sine { offset, amplitude, f } => offset + amplitude * (TAU * f * t).sin(),
            Known::Output { .. } => panic!("first find out what the output did"),
        }
    }
}

/// Where an input comes from.
#[derive(Clone, Copy)]
enum Feed {
    Voltage { node: usize, thresholds: (f64, f64) },
    Real { node: usize },
    Wire { engine: usize, id: u32, unknown: Option<Logic> },
}

struct World {
    sim: Cosim,
    committed: Rc<Cell<Tick>>,
    journals: Vec<Journal>,
    units: Vec<Tick>,
    nodes: Vec<(NodeId, Known)>,
    /// Engine, input, and what it is connected to.
    feeds: Vec<(usize, u32, Feed)>,
    stop: f64,
    /// Zero if the simulation should be exact.
    quantum: Tick,
    tolerance: Tick,
}

/// Up to three engines, up to three sources, and connections of all kinds.
fn random_world(seed: u64, several_blind: bool) -> World {
    let mut rng = Rng(seed);
    let r = &mut rng;
    let stop = r.between(30e-9, 100e-9);
    let mut c = Circuit::new("");
    let mut nodes = Vec::new();
    for k in 0..1 + r.below(3) {
        let n = c.node(&format!("s{k}"));
        let (source, what) = if r.chance(0.5) {
            let (offset, amplitude, f) = (r.between(0.4, 0.6), r.between(0.5, 1.0), r.between(20e6, 200e6));
            (sine(offset, amplitude, f), Known::Sine { offset, amplitude, f })
        } else {
            // Corners at whole nanoseconds, where engines like to act too.
            let mut p = vec![(0.0, r.between(0.0, 1.0))];
            for t in 0..100 {
                if r.chance(0.4) {
                    p.push(((t + 1) as f64 * 1e-9, r.between(-0.2, 1.2)));
                }
            }
            (points(&p), Known::Lines(Lines::new(p)))
        };
        voltage(&mut c, &format!("vs{k}"), n, source);
        nodes.push((n, what));
    }

    // The engines, and nodes for their outputs.
    let committed = Rc::new(Cell::new(0));
    let mut engines = Vec::new();
    for k in 0..if several_blind { 2 } else { 1 } + r.below(2) as usize {
        let lookahead = if several_blind { k == 2 } else { k > 0 || r.chance(0.6) };
        let precision = r.pick(&[1, 1, 1, 10, 1000, 10_000, 100_000]);
        let (logic_in, real_in) = (1 + r.below(3) as u32, r.chance(0.3));
        let (logic_out, real_out) = (1 + r.below(3) as u32, r.chance(0.3));
        let mut ports = vec![Port::input("a", logic_in).phase(r.below(2) as u32), Port::output("q", logic_out)];
        let mut outputs: Vec<(u32, Value)> =
            (0..logic_out).map(|k| (logic_in + k, Value::Logic(r.chance(0.5).into()))).collect();
        if real_out {
            ports.push(Port::real_output("y"));
            outputs.push((logic_in + logic_out, Value::Real(r.between(0.0, 1.0))));
        }
        if real_in {
            ports.push(Port::real_input("x"));
        }
        let seed = r.next();
        let engine = Chaos {
            info: EngineInfo { ports, precision, lookahead, resettable: true, four_state: true },
            seed,
            rng: Rng(seed),
            now: 0,
            pulse: NEVER,
            extra: Vec::new(),
            rounds: 0,
            initial: outputs.clone(),
            earlier: outputs.clone(),
            outputs,
            eager: r.chance(0.5),
            cautious: r.chance(0.5),
            journal: Journal::default(),
            committed: committed.clone(),
        };
        engines.push(engine);
    }
    let mut bridges = Vec::new();
    for (k, e) in engines.iter().enumerate() {
        for &(id, _) in &e.outputs {
            if r.chance(0.8) {
                let node = c.node(&format!("q{k}_{id}"));
                let mut bridge = D2a::volts(node, 0.0, 1.0).edges(r.between(5e-12, 1e-9), r.between(5e-12, 1e-9));
                bridge.r_on = r.pick(&[0.0, 50.0]);
                if r.chance(0.3) {
                    bridge.delay = r.between(0.0, 3e-9);
                }
                bridges.push((k, id, bridge));
                nodes.push((node, Known::Output { engine: k, id, bridge }));
            }
        }
    }
    // Something for the solver to do that does not disturb the known voltages.
    for (k, (node, what)) in nodes.iter().enumerate() {
        if r.chance(0.5) && !matches!(what, Known::Output { bridge, .. } if bridge.r_on > 0.0) {
            let load = c.node(&format!("load{k}"));
            resistor(&mut c, &format!("r{k}"), *node, load, 1e3);
            capacitor(&mut c, &format!("c{k}"), load, GROUND, r.between(1e-14, 1e-12));
        }
    }

    let mut s = Setup::new(c);
    let tolerance = r.pick(&[2, 10, 1000]);
    s.settings.tolerance = seconds(tolerance);
    let quantum = if several_blind { r.pick(&[PS, 100 * PS, NS]) } else { 0 };
    s.settings.quantum = several_blind.then(|| seconds(quantum));
    let (mut journals, mut units, mut ids, mut inputs, mut outputs) = (vec![], vec![], vec![], vec![], vec![]);
    for (k, e) in engines.into_iter().enumerate() {
        journals.push(e.journal.clone());
        units.push(e.info.precision);
        let signals = e.info.ports.iter().flat_map(|p| {
            (0..p.width).rev().map(move |b| {
                let name = if p.width == 1 { p.name.clone() } else { format!("{}[{b}]", p.name) };
                (name, p.kind, p.dir)
            })
        });
        for (id, (name, kind, dir)) in signals.enumerate() {
            let list = if dir == Dir::In { &mut inputs } else { &mut outputs };
            list.push((k, id as u32, name, kind));
        }
        ids.push((s.engine(&format!("e{k}"), e).unwrap(), units[k]));
    }
    for (k, id, bridge) in bridges {
        let name = &outputs.iter().find(|o| (o.0, o.1) == (k, id)).unwrap().2;
        s.output(ids[k].0, name, bridge).unwrap();
    }
    let mut feeds = Vec::new();
    let mut reads = vec![false; ids.len()];
    for (k, id, name, kind) in &inputs {
        let e = ids[*k].0;
        let node = r.below(nodes.len() as u64) as usize;
        let senders: Vec<_> = outputs.iter().filter(|o| o.3 == *kind).collect();
        let feed = if r.chance(0.4) && !senders.is_empty() {
            let sender = senders[r.below(senders.len() as u64) as usize];
            let unknown = if *kind == Kind::Logic { r.pick(&[None, Some(Logic::L0), Some(Logic::L1)]) } else { None };
            s.wire((ids[sender.0].0, &sender.2), (e, name), unknown).unwrap();
            Feed::Wire { engine: sender.0, id: sender.1, unknown }
        } else if *kind == Kind::Real {
            s.real_input(e, name, nodes[node].0, GROUND).unwrap();
            reads[*k] = true;
            Feed::Real { node }
        } else {
            let thresholds = (r.between(0.2, 0.45), r.between(0.55, 0.8));
            s.input(e, name, A2d::volts(nodes[node].0, thresholds.0, thresholds.1)).unwrap();
            Feed::Voltage { node, thresholds }
        };
        feeds.push((*k, *id, feed));
    }
    let blind = |k: usize| if several_blind { k < 2 } else { k == 0 };
    for (k, &(e, _)) in ids.iter().enumerate() {
        let lookahead = s.looks_ahead(e);
        assert!(lookahead || blind(k));
        if !lookahead && reads[k] {
            s.sample(e, r.pick(&[0.0, 1e-9]), r.between(0.5e-9, 5e-9)).unwrap();
        } else if lookahead && r.chance(0.3) {
            s.sync(e, Sync::Breakpoint);
        }
    }
    let sim = build(s).unwrap();
    World { sim, committed, journals, units, nodes, feeds, stop, quantum, tolerance }
}

/// All committed points: the time, and the voltages of the known nodes.
type Record = Vec<(f64, Vec<f64>)>;

/// The first and the last committed time that belong to a tick. Past the end
/// nothing matters.
fn when(points: &Record, t: Tick) -> (f64, f64) {
    let first = points.partition_point(|p| tick_at(p.0) < t);
    let after = points.partition_point(|p| tick_at(p.0) <= t);
    if first < after { (points[first].0, points[after - 1].0) } else { (seconds(t), seconds(t)) }
}

impl World {
    fn run(&mut self) -> Result<Record, Error> {
        self.committed.set(0);
        let mut points = Record::new();
        let spec = spec(1e-9, self.stop);
        self.sim.run(&spec, |t, x| {
            self.committed.set(tick_at(t));
            points.push((t, self.nodes.iter().map(|n| x[n.0 as usize]).collect()));
        })?;
        Ok(points)
    }

    /// Everything that happened to one signal, starting with its state at time 0.
    fn history(&self, engine: usize, id: u32) -> Vec<(Tick, Value)> {
        let j = self.journals[engine].borrow();
        j.iter().filter(|e| e.1 == id).map(|e| (e.0, e.2)).collect()
    }

    fn voltage(&self, node: usize, points: &Record) -> Known {
        match &self.nodes[node].1 {
            Known::Output { engine, id, bridge } => {
                Known::Lines(Lines::driven(&self.history(*engine, *id), bridge, |t| when(points, t)))
            }
            other => other.clone(),
        }
    }

    /// Compare with what should have happened. Returns the number of inputs that
    /// could not be judged because a voltage just grazes a threshold.
    fn check(&self, points: &Record) -> usize {
        for node in 0..self.nodes.len() {
            let v = self.voltage(node, points);
            for (t, x) in points {
                let error = x[node] - v.at(*t);
                assert!(error.abs() <= 1e-9 + v.doubt(), "node {node} at {t:e}: {} is wrong by {error:e}", x[node]);
            }
        }

        let mut unclear = 0;
        for &(engine, id, feed) in &self.feeds {
            let got = self.history(engine, id);
            let unit = self.units[engine];
            // When the engine may hear of something that happens between two times.
            let window = |from: f64, to: f64| {
                let late = if self.quantum > 0 { self.quantum + unit } else { 0 };
                (tick_at(from.max(0.0)).next_multiple_of(unit), tick_at(to).next_multiple_of(unit) + late)
            };
            let (want, state) = match feed {
                Feed::Real { node } => {
                    let v = self.voltage(node, points);
                    for &(t, got) in &got {
                        let ((first, last), Value::Real(got)) = (when(points, t), got) else { unreachable!() };
                        let mut times = points.iter().map(|p| p.0).filter(|&t| t >= first && t <= last);
                        let right = times.any(|t| (got - v.at(t)).abs() <= 1e-9 + v.doubt());
                        assert!(right, "engine {engine} read {got} at {t}, not {}", v.at(first));
                    }
                    continue;
                }
                Feed::Wire { engine: from, id: output, unknown } => {
                    let mut sent = self.history(from, output);
                    for s in &mut sent {
                        if let (Value::Logic(v), Some(u)) = (s.1, unknown) {
                            s.1 = Value::Logic(if v.is_known() { v } else { u });
                        }
                    }
                    sent.dedup_by_key(|s| s.1);
                    let want: Vec<_> = sent[1..].iter().map(|&(t, v)| (window(seconds(t), seconds(t)), v)).collect();
                    (want, sent[0].1)
                }
                Feed::Voltage { node, thresholds: (v_il, v_ih) } => {
                    // How far rounding may move the crossing of a slow slope.
                    let mut doubt = 0.05e-15;
                    let (crossings, state) = match self.voltage(node, points) {
                        Known::Sine { offset, amplitude, f } => {
                            let phase = |v: f64| ((v - offset) / amplitude).asin() / TAU;
                            let edges = |k: usize| {
                                let k = k as f64;
                                [((k + phase(v_ih)) / f, true), ((k + 0.5 - phase(v_il)) / f, false)]
                            };
                            let mut state = offset >= v_ih;
                            let start = state;
                            let mut found = Vec::new();
                            for (t, to) in (0..1000).flat_map(edges) {
                                if t > 0.0 && to != state {
                                    state = to;
                                    found.push((t, Logic::from(to)));
                                }
                            }
                            (found, start)
                        }
                        Known::Lines(l) => {
                            doubt += l.late;
                            let found = l.crossings((v_il, v_ih));
                            let count = |d: f64| l.crossings((v_il + d, v_ih + d)).len();
                            // Excursions of a microvolt may go unnoticed.
                            if [-2e-6, 2e-6].iter().any(|&d| count(d) != found.len()) {
                                unclear += 1;
                                continue;
                            }
                            (found, l.at(0.0) >= v_ih)
                        }
                        Known::Output { .. } => unreachable!(),
                    };
                    let late = seconds(self.tolerance) + doubt;
                    let want = crossings.iter().map(|&(t, v)| (window(t - doubt, t + late), Value::Logic(v))).collect();
                    (want, Value::Logic(state.into()))
                }
            };
            assert_eq!(got[0], (0, state), "engine {engine}, input {id}: state at the start");
            // The last few may not have been delivered any more.
            let end = tick_at(self.stop);
            let due = want.iter().filter(|w: &&((Tick, Tick), Value)| w.0 .1 < end).count();
            let count = got.len() - 1;
            assert!(count >= due && count <= want.len(), "engine {engine}, input {id}: {got:?}, not {want:?}");
            for (g, w) in got[1..].iter().zip(&want) {
                let on_time = g.0 >= w.0 .0 && g.0 <= w.0 .1;
                assert!(on_time && g.1 == w.1, "engine {engine}, input {id}: got {g:?}, expected {w:?}");
            }
        }
        unclear
    }
}

/// Everything a run produced, down to the last bit.
#[derive(PartialEq)]
struct Bits {
    points: Vec<u64>,
    journals: Vec<Vec<(Tick, u32, Value)>>,
    counters: Counters,
}

fn bits(w: &World, points: &Record) -> Bits {
    let numbers = points.iter().flat_map(|(t, x)| std::iter::once(t).chain(x)).map(|v| v.to_bits());
    let journals = w.journals.iter().map(|j| j.borrow().clone()).collect();
    Bits { points: numbers.collect(), journals, counters: w.sim.counters() }
}

/// Try 200 cases, or those given as `FUZZ=first..last`.
fn torture(first: u64, several_blind: bool) {
    let mut seeds = first..first + 200;
    if let Ok(range) = std::env::var("FUZZ") {
        let (a, b) = range.split_once("..").expect("FUZZ=first..last");
        seeds = a.parse().unwrap()..b.parse().unwrap();
    }
    let mut total = Counters::default();
    let (mut unclear, mut inputs) = (0, 0);
    for seed in seeds {
        let mut w = random_world(seed, several_blind);
        println!("seed {seed}");
        let points = w.run().unwrap_or_else(|e| panic!("{e}"));
        let n = w.sim.counters();
        unclear += w.check(&points);
        inputs += w.feeds.len();
        if several_blind {
            assert!(n.max_lateness <= w.quantum + w.units.iter().max().unwrap(), "{n:?}");
        } else {
            assert_eq!(n.late_events, 0, "{n:?}");
        }
        // The same again, with the same objects and with new ones.
        let once = bits(&w, &points);
        let mut fresh = random_world(seed, several_blind);
        for w in [&mut w, &mut fresh] {
            let points = w.run().unwrap();
            assert!(bits(w, &points) == once, "a repeated run differs");
        }
        total.steps += n.steps;
        total.crossings += n.crossings;
        total.edges += n.edges;
        total.discarded += n.discarded;
        total.cuts += n.cuts;
        total.late_events += n.late_events;
        total.max_lateness = total.max_lateness.max(n.max_lateness);
        total.races += n.races;
    }
    println!("{total:?}; {unclear} of {inputs} inputs unclear");
    assert!(total.crossings > 1000 && total.edges > 1000 && total.discarded > 1000 && total.races > 10);
    assert!(unclear * 10 < inputs, "too many cases left out");
}

#[test]
fn random_engines_and_the_circuit_agree_about_everything() {
    torture(0, false);
}

#[test]
fn several_engines_without_lookahead_stay_within_the_quantum() {
    torture(1000, true);
}
