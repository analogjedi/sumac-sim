/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A second opinion: random circuits and engines computed without a solver.
//!
//! All voltages are straight lines between corners, so the time of every crossing
//! is known in closed form. What the engines do then follows from the rules in
//! docs/spec/cosim.md alone. Nothing here is taken from the kernel, and every case
//! has to come out the same with all kinds of engines.

mod common;

use common::*;
use sumac_circuit::{Circuit, NodeId, GROUND};
use sumac_cosim::*;
use sumac_engine::TranSpec;
use std::collections::BTreeSet;

/// What happens within this many femtoseconds of something else, and would come out
/// differently the other way round, is not looked at.
const CLOSE: f64 = 300.0;

fn mix(a: u64, b: u64) -> u64 {
    Rng(a ^ b.rotate_left(17).wrapping_mul(0x9e37_79b9_7f4a_7c15)).next()
}

/// What an engine computes. How it talks to the kernel is another matter.
///
/// It answers to an input some time later, at a multiple of `grid`, so that a
/// crossing noticed femtoseconds late does not change what follows. Input 0 clocks
/// a flip-flop for input 1. The outputs are numbers that depend on everything the
/// block has seen: whatever arrives twice, too late or in the wrong order shows
/// from then on.
#[derive(Clone, Debug)]
struct Block {
    unit: Tick,
    grid: Tick,
    delay: Tick,
    /// First tick and period of a clock of its own.
    clock: Option<(Tick, Tick)>,
    /// Output 0 is the exclusive or of the inputs, at once.
    gate: bool,
    /// Sometimes acts again one unit later.
    burst: bool,
    /// Ends the whole simulation at this tick.
    ends: Option<Tick>,
    seed: u64,
    inputs: Vec<bool>,
    outputs: Vec<bool>,
    q: bool,
    state: u64,
    plan: BTreeSet<Tick>,
    ended: bool,
}

impl Block {
    fn answer(&self, t: Tick) -> Tick {
        ((t + self.delay) / self.grid + 1) * self.grid
    }
    fn next(&self) -> Tick {
        self.plan.first().copied().unwrap_or(NEVER)
    }
    fn set_gate(&mut self) {
        if self.gate {
            self.outputs[0] = self.inputs.iter().fold(false, |a, &b| a ^ b);
        }
    }
    fn start(&mut self, inputs: &[bool]) {
        self.inputs.copy_from_slice(inputs);
        self.state = mix(self.seed, 1);
        self.q = false;
        for (k, out) in self.outputs.iter_mut().enumerate() {
            *out = self.state >> k & 1 == 1;
        }
        self.plan = self.clock.iter().map(|c| c.0).chain(self.ends).collect();
        self.ended = false;
        self.set_gate();
    }
    /// Execute the slot at `t` with these inputs. Returns the outputs that change.
    fn slot(&mut self, t: Tick, changes: &[(usize, bool)]) -> Vec<(usize, bool)> {
        assert!(self.next() >= t, "the slot at {} was left out", self.next());
        let (before, clk) = (self.outputs.clone(), self.inputs[0]);
        for &(i, v) in changes {
            assert_ne!(self.inputs[i], v, "input {i} changes to what it is, at {t}");
            self.inputs[i] = v;
        }
        if !changes.is_empty() {
            self.plan.insert(self.answer(t));
            if self.inputs.len() > 1 && !clk && self.inputs[0] {
                self.q = self.inputs[1];
                self.state = mix(self.state, 2 + self.q as u64);
            }
        }
        if self.plan.remove(&t) {
            self.ended = self.ends == Some(t);
            let word = self.inputs.iter().fold(self.q as u64, |w, &b| w << 1 | b as u64);
            self.state = mix(self.state, word);
            if !self.state.is_multiple_of(4) {
                for (k, out) in self.outputs.iter_mut().enumerate() {
                    *out = self.state >> (k + 8) & 1 == 1;
                }
            }
            if self.burst && self.state.is_multiple_of(5) {
                self.plan.insert(t + self.unit);
            }
            let due = |&(first, period): &(Tick, Tick)| t >= first && (t - first).is_multiple_of(period);
            if let Some((_, period)) = self.clock.filter(due) {
                self.plan.insert(t + period);
            }
        }
        self.set_gate();
        (0..before.len()).filter(|&k| self.outputs[k] != before[k]).map(|k| (k, self.outputs[k])).collect()
    }
}

/// The ways to talk to the kernel.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Talk {
    /// Announces its next event,
    Ahead,
    /// or something before it, where nothing happens,
    Early,
    /// or stops the analog side at each.
    Stops,
    /// Cannot tell, and stops before the limit or within the slot there.
    Blind,
    Eager,
}

struct Engine {
    info: EngineInfo,
    fresh: Block,
    block: Block,
    talk: Talk,
    now: Tick,
    watched: Vec<u32>,
}

impl Engine {
    fn new(block: &Block, talk: Talk) -> Engine {
        let inputs = (0..block.inputs.len()).map(|k| Port::input(format!("i{k}"), 1));
        let ports = inputs.chain((0..block.outputs.len()).map(|k| Port::output(format!("o{k}"), 1))).collect();
        let lookahead = !matches!(talk, Talk::Blind | Talk::Eager);
        let info = EngineInfo { ports, precision: block.unit, lookahead, resettable: true, four_state: false };
        Engine { info, fresh: block.clone(), block: block.clone(), talk, now: 0, watched: vec![] }
    }
    fn answer(&mut self, t: Tick) -> Outcome {
        self.now = t;
        let mut next = self.block.next();
        if self.talk == Talk::Early && next != NEVER && next > t {
            next = t + self.block.unit * (1 + mix(next, t) % ((next - t) / self.block.unit));
        }
        let r = if self.info.lookahead { Outcome::at(t, next) } else { Outcome::blind(t) };
        Outcome { finished: self.block.ended, ..r }
    }
    fn id(&self, output: usize) -> u32 {
        (self.block.inputs.len() + output) as u32
    }
}

impl CosimEngine for Engine {
    fn info(&self) -> &EngineInfo {
        &self.info
    }
    fn start(&mut self, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        let values: Vec<bool> = inputs.iter().map(|c| high(c.value)).collect();
        self.block.start(&values);
        out.extend(self.block.outputs.iter().enumerate().map(|(k, &v)| Change::logic(self.id(k), v)));
        Ok(self.answer(0))
    }
    fn advance(&mut self, limit: Tick, out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        assert!(limit > self.now && limit.is_multiple_of(self.block.unit), "asked to run from {} to {limit}", self.now);
        let last = if self.talk == Talk::Eager { limit } else { limit - 1 };
        while self.block.next() <= last {
            let t = self.block.next();
            let changed = self.block.slot(t, &[]);
            let seen = changed.iter().map(|&(k, v)| Change::logic(self.id(k), v));
            out.extend(seen.filter(|c| self.watched.contains(&c.id)));
            if !out.is_empty() || self.block.ended {
                return Ok(self.answer(t));
            }
        }
        Ok(self.answer(limit))
    }
    fn exchange(&mut self, t: Tick, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        assert!(t >= self.now && t.is_multiple_of(self.block.unit), "asked for {t} at {}", self.now);
        let changes: Vec<_> = inputs.iter().map(|c| (c.id as usize, high(c.value))).collect();
        let changed = self.block.slot(t, &changes);
        out.extend(changed.into_iter().map(|(k, v)| Change::logic(self.id(k), v)));
        Ok(self.answer(t))
    }
    fn watch(&mut self, outputs: &[u32]) {
        self.watched = outputs.to_vec();
    }
    fn reset(&mut self) -> Result<(), EngineError> {
        self.block = self.fresh.clone();
        Ok(())
    }
}

fn high(v: Value) -> bool {
    v == Value::Logic(Logic::L1)
}

/// A weighted sum of the voltages of all sources and outputs, plus a constant.
#[derive(Clone, Debug)]
struct Sum(Vec<f64>, f64);

impl Sum {
    fn plus(mut self, other: &Sum, weight: f64) -> Sum {
        self.0.iter_mut().zip(&other.0).for_each(|(a, b)| *a += weight * b);
        self.1 += weight * other.1;
        self
    }
    fn of(&self, volts: &[f64]) -> f64 {
        self.0.iter().zip(volts).map(|(a, b)| a * b).sum::<f64>() + self.1
    }
}

/// A digital input that watches a voltage. Both sums are positive above the
/// respective threshold.
struct Comparator {
    engine: usize,
    input: usize,
    high: Sum,
    low: Sum,
    bridge: A2d,
}

impl Comparator {
    fn state(&self, volts: &[f64], before: bool) -> bool {
        match (self.high.of(volts) >= 0.0, self.low.of(volts) <= 0.0) {
            (true, false) => true,
            (false, true) => false,
            _ => before,
        }
    }
    /// When, on the way from `a` to `b`, the state is no longer `before`.
    fn changes(&self, before: bool, a: (f64, &[f64]), b: (f64, &[f64])) -> Option<f64> {
        let sign = if before { -1.0 } else { 1.0 };
        // Where a straight line is positive.
        let positive = |s: &Sum| {
            let (x, y) = (sign * s.of(a.1), sign * s.of(b.1));
            let zero = a.0 + (b.0 - a.0) * (x / (x - y));
            match (x >= 0.0, y >= 0.0) {
                (true, true) => Some((a.0, b.0)),
                (false, true) => Some((zero, b.0)),
                (true, false) => Some((a.0, zero)),
                (false, false) => None,
            }
        };
        let (p, q) = (positive(&self.high)?, positive(&self.low)?);
        let (from, to) = (p.0.max(q.0), p.1.min(q.1));
        (from <= to).then_some(from)
    }
}

/// A digital output and the edges it makes. Times are in femtoseconds.
struct Driver {
    engine: usize,
    output: usize,
    low: f64,
    high: f64,
    rise: f64,
    fall: f64,
    delay: Tick,
}

/// An edge: from, to, start and duration.
#[derive(Clone, Copy)]
struct Edge(f64, f64, f64, f64);

impl Edge {
    fn at(&self, t: f64) -> f64 {
        let done = if t < self.2 + self.3 { ((t - self.2) / self.3).max(0.0) } else { 1.0 };
        self.0 + (self.1 - self.0) * done
    }
}

struct Case {
    /// Corners of the voltage sources. The first two are the supply.
    sources: Vec<Vec<(f64, f64)>>,
    drivers: Vec<Driver>,
    /// Nodes between resistors: conductances to all sources and outputs, and to
    /// ground.
    nodes: Vec<(Vec<f64>, f64)>,
    blocks: Vec<Block>,
    comparators: Vec<Comparator>,
    /// From (engine, output) to (engine, input).
    wires: Vec<((usize, usize), (usize, usize))>,
    stop: Tick,
    tolerance: f64,
    shortest_edge: f64,
}

impl Case {
    /// Outputs of an engine that are connected to something.
    fn used(&self, engine: usize) -> impl Iterator<Item = usize> + '_ {
        (0..self.blocks[engine].outputs.len()).filter(move |&k| {
            let drives = self.drivers.iter().any(|d| (d.engine, d.output) == (engine, k));
            drives || self.wires.iter().any(|w| w.0 == (engine, k))
        })
    }

    fn random(seed: u64) -> Case {
        let mut r = Rng(seed);
        let r = &mut r;
        let spread = |r: &mut Rng, a: f64, b: f64| r.between(a.ln(), b.ln()).exp();
        let stop = spread(r, 2e7, 4e8);
        let mut sources = Vec::new();
        for k in 0..3 + r.below(3) {
            let level = |r: &mut Rng| match k {
                0 => r.between(-0.1, 0.1),
                1 => r.between(0.5, 1.5),
                _ => r.between(-0.3, 1.6),
            };
            let (shortest, longest) = if k < 2 { (1e6, 1e8) } else { (1e3, 3e7) };
            let mut corners = vec![(0.0, level(r))];
            while corners[corners.len() - 1].0 < stop {
                let (t, v) = corners[corners.len() - 1];
                let next = t + spread(r, shortest, longest);
                corners.push((next, if r.chance(0.2) { v } else { level(r) }));
            }
            sources.push(corners);
        }
        let (mut blocks, mut drivers) = (Vec::new(), Vec::new());
        let coarse = r.chance(0.3);
        for engine in 0..1 + r.below(3) as usize {
            let unit: Tick = if coarse { r.pick(&[1, 7, 10, 1000, 50_000]) } else { 1 };
            let grid = r.pick(&[10_000, 100_000, 1_000_000]).max(10 * unit).next_multiple_of(unit);
            let clock = r.chance(0.6).then(|| {
                let first = if r.chance(0.2) { unit } else { grid * (1 + r.below(20)) };
                (first, grid * (1 + spread(r, 2e5, 2e7) as Tick / grid))
            });
            let outputs = vec![false; 1 + r.below(3) as usize];
            for output in 0..outputs.len() {
                if r.chance(0.7) {
                    let mut edge = || if r.chance(0.2) { 0.0 } else { spread(r, 1e3, 5e6) };
                    let (rise, fall) = (edge(), edge());
                    let delay = if r.chance(0.6) { 0 } else { spread(r, 1.0, 5e6) as Tick };
                    let (low, high) = (r.between(-0.2, 0.2), r.between(0.6, 1.4));
                    drivers.push(Driver { engine, output, low, high, rise, fall, delay });
                }
            }
            blocks.push(Block {
                unit,
                grid,
                delay: if r.chance(0.5) { 0 } else { r.below(3_000_000) },
                clock,
                gate: r.chance(0.2),
                burst: r.chance(0.3),
                ends: None,
                seed: r.next(),
                inputs: vec![false; 1 + r.below(3) as usize],
                outputs,
                q: false,
                state: 0,
                plan: BTreeSet::new(),
                ended: false,
            });
        }

        // Every node of the circuit as a sum of the sources and outputs.
        let n = sources.len() + drivers.len();
        let mut sums: Vec<Sum> = (0..n).map(|k| Sum((0..n).map(|j| (j == k) as u8 as f64).collect(), 0.0)).collect();
        let mut nodes = Vec::new();
        for _ in 0..1 + r.below(3) {
            let g: Vec<f64> = (0..n).map(|_| if r.chance(0.5) { r.between(1e-4, 1e-3) } else { 0.0 }).collect();
            let ground = r.between(1e-6, 3e-4);
            let all = g.iter().sum::<f64>() + ground;
            sums.push(Sum(g.iter().map(|g| g / all).collect(), 0.0));
            nodes.push((g, ground));
        }

        let (mut comparators, mut wires) = (Vec::new(), Vec::new());
        for (engine, input) in (0..blocks.len()).flat_map(|e| (0..blocks[e].inputs.len()).map(move |i| (e, i))) {
            if blocks.len() > 1 && r.chance(0.3) {
                let from = (engine + 1 + r.below(blocks.len() as u64 - 1) as usize) % blocks.len();
                wires.push(((from, r.below(blocks[from].outputs.len() as u64) as usize), (engine, input)));
                continue;
            }
            // Node 0 is ground.
            let node = |k: usize| k as NodeId + 1;
            let watched = r.below(sums.len() as u64) as usize;
            let against = Some(r.below(sums.len() as u64) as usize).filter(|&k| k != watched && r.chance(0.2));
            let supplied = r.chance(0.5);
            let (middle, half) = (r.between(0.2, 0.8), r.between(0.001, 0.1));
            let above = |level: f64| {
                let mut s = sums[watched].clone();
                if let Some(k) = against {
                    s = s.plus(&sums[k], -1.0);
                }
                if supplied {
                    return s.plus(&sums[0], level - 1.0).plus(&sums[1], -level);
                }
                s.1 -= level;
                s
            };
            let (low, high) = (middle - half, middle + half);
            let mut bridge = A2d::volts(node(watched), low, high);
            if supplied {
                bridge = A2d::ratio(node(watched), Rails::nodes(node(0), node(1)), low, high);
            }
            if let Some(k) = against {
                bridge = bridge.against(node(k));
            }
            comparators.push(Comparator { engine, input, high: above(high), low: above(low), bridge });
        }
        let tolerance = r.pick(&[1.0, 10.0, 100.0]);
        let shortest_edge = r.pick(&[1000.0, 100.0, 5000.0]);
        Case { sources, drivers, nodes, blocks, comparators, wires, stop: stop as Tick, tolerance, shortest_edge }
    }

    fn edge(&self, driver: usize, now: &Edge, to: bool, t: f64) -> Edge {
        let (d, from, to) = (&self.drivers[driver], now.at(t), to as u8 as f64);
        if now.1 == to {
            return *now;
        }
        let whole = if to > from { d.rise } else { d.fall };
        Edge(from, to, t, (whole * (to - from).abs()).max(self.shortest_edge))
    }
}

/// A change of a signal: tick, engine, whether it is an input, its number, the value.
type Seen = (Tick, usize, bool, usize, bool);

/// The state at time 0: the voltages, and the outputs of each engine that matter.
#[derive(Clone, Debug)]
struct First {
    volts: Vec<f64>,
    outputs: Vec<Vec<bool>>,
}

impl First {
    /// Where feedback allows several states at time 0, each is as good as another.
    fn is_like(&self, other: &First) -> bool {
        let volts = self.volts.iter().zip(&other.volts).all(|(a, b)| (a - b).abs() < 1e-6);
        volts && self.outputs == other.outputs
    }
}

/// The state at time 0 and everything that happens, or why the outcome hangs on
/// femtoseconds.
fn expected(case: &Case) -> Result<(First, Vec<Seen>), &'static str> {
    let mut blocks = case.blocks.clone();
    let mut edges = vec![Edge(0.0, 0.0, 0.0, 0.0); case.drivers.len()];
    let volts = |t: f64, edges: &[Edge]| -> Vec<f64> {
        let source = |corners: &Vec<(f64, f64)>| {
            let k = corners.partition_point(|c| c.0 < t).clamp(1, corners.len() - 1);
            let ((t0, v0), (t1, v1)) = (corners[k - 1], corners[k]);
            v0 + (v1 - v0) * (t - t0) / (t1 - t0)
        };
        let outputs = edges.iter().zip(&case.drivers).map(|(e, d)| d.low + e.at(t) * (d.high - d.low));
        case.sources.iter().map(source).chain(outputs).collect()
    };

    let gates = blocks.iter().any(|b| b.gate);
    let mut state = vec![false; case.comparators.len()];
    let mut known: Vec<Vec<bool>> = blocks.iter().map(|b| b.inputs.clone()).collect();
    let mut turns = 0;
    loop {
        blocks.iter_mut().zip(&known).for_each(|(b, inputs)| b.start(inputs));
        for (e, d) in edges.iter_mut().zip(&case.drivers) {
            let v = blocks[d.engine].outputs[d.output] as u8 as f64;
            *e = Edge(v, v, 0.0, 0.0);
        }
        let x = volts(0.0, &edges);
        let mut inputs = known.clone();
        for (s, c) in state.iter_mut().zip(&case.comparators) {
            if turns > 0 && gates && c.high.of(&x) < 0.0 && c.low.of(&x) > 0.0 {
                return Err("between thresholds at time 0, so it depends on what has been tried before");
            }
            *s = c.state(&x, *s);
            inputs[c.engine][c.input] = *s;
        }
        for &((e, o), (to, i)) in &case.wires {
            inputs[to][i] = blocks[e].outputs[o];
        }
        if inputs == known {
            break;
        }
        known = inputs;
        turns += 1;
        if turns > 50 {
            return Err("no state at time 0");
        }
    }
    let outputs = (0..blocks.len()).map(|e| case.used(e).map(|k| blocks[e].outputs[k]).collect()).collect();
    let first = First { volts: volts(0.0, &edges), outputs };

    let mut seen: Vec<Seen> = Vec::new();
    // For each engine: when an input is due, when it has changed, which, and to what.
    let mut waiting: Vec<Vec<(Tick, f64, usize, bool)>> = vec![vec![]; blocks.len()];
    let mut effects: Vec<(Tick, usize, bool)> = Vec::new();
    // For each input: until when its last change may come to light.
    let mut last: Vec<Vec<f64>> = blocks.iter().map(|b| vec![f64::NEG_INFINITY; b.inputs.len()]).collect();
    let mut gone = vec![false; blocks.len()];
    let (mut t, mut stop, mut at_once) = (0.0f64, case.stop, 0);
    while seen.len() < 20_000 {
        let digital = (0..blocks.len()).filter(|&e| !gone[e]);
        let digital = digital.flat_map(|e| waiting[e].iter().map(|w| w.0).chain([blocks[e].next()]));
        let now = digital.chain(effects.iter().map(|e| e.0)).fold(stop, Tick::min);
        let corners = case.sources.iter().flatten().map(|c| c.0).chain(edges.iter().map(|e| e.2 + e.3));
        let until = corners.filter(|&c| c > t).fold(now as f64, f64::min);

        // Up to there all voltages are straight lines.
        let (x0, x1) = (volts(t, &edges), volts(until, &edges));
        let crossing = |k: usize| case.comparators[k].changes(state[k], (t, &x0), (until, &x1));
        let crossings: Vec<_> = (0..state.len()).filter(|_| until > t).map(crossing).collect();
        if let Some(first) = crossings.iter().flatten().copied().reduce(f64::min) {
            t = first;
            for k in (0..state.len()).filter(|&k| crossings[k].is_some_and(|c| c - first < 1e-3)) {
                let c = &case.comparators[k];
                let b = &blocks[c.engine];
                state[k] = !state[k];
                let due = |t: f64| (t.ceil() as Tick).next_multiple_of(b.unit);
                let (soon, late) = (due(t - 1.0), due(t + CLOSE));
                if b.answer(soon) != b.answer(late) || b.next() <= late {
                    return Err("a crossing next to an event");
                }
                if c.input < 2 && b.inputs.len() > 1 && t - last[c.engine][1 - c.input] < CLOSE {
                    return Err("clock and data together");
                }
                // Each time round such a loop adds the delay of a crossing.
                at_once += b.gate as u32;
                if at_once as f64 * case.tolerance > 0.3 * CLOSE {
                    return Err("too many answers at once");
                }
                last[c.engine][c.input] = t + CLOSE;
                waiting[c.engine].push((due(t), t, c.input, state[k]));
            }
            continue;
        }
        t = until;
        if t < now as f64 {
            continue;
        }

        // The slot at `now`, in rounds. What the engines have planned and what the
        // circuit has done comes first. What they tell each other is for the next one.
        // A crossing may come to light a little later, and so may the answers to it.
        let mut late = false;
        for round in 0.. {
            if round > 100 {
                return Err("a loop without delay");
            }
            let mut changes = Vec::new();
            let mut quiet = true;
            for (e, b) in blocks.iter_mut().enumerate() {
                let mut mine: Vec<_> = waiting[e].iter().copied().filter(|w| w.0 == now).collect();
                waiting[e].retain(|w| w.0 != now);
                if gone[e] || (mine.is_empty() && b.next() != now) {
                    continue;
                }
                quiet = false;
                late |= mine.iter().any(|w| w.1 != now as f64);
                // One after the other, as they have happened, even within one unit.
                mine.sort_by(|a, b| a.1.total_cmp(&b.1));
                let mut calls: Vec<(f64, Vec<(usize, bool)>)> = Vec::new();
                for (_, at, i, v) in mine {
                    seen.push((now, e, true, i, v));
                    match calls.last_mut().filter(|c| c.0 == at && c.1.iter().all(|c| c.0 != i)) {
                        Some(c) => c.1.push((i, v)),
                        None => calls.push((at, vec![(i, v)])),
                    }
                }
                if calls.is_empty() {
                    calls.push((t, vec![]));
                }
                for (_, inputs) in calls {
                    changes.extend(b.slot(now, &inputs).into_iter().map(|(k, v)| (e, k, v)));
                }
                if b.ended {
                    (gone[e], stop) = (true, now);
                }
            }
            if quiet {
                break;
            }
            for (e, k, v) in changes {
                seen.push((now, e, false, k, v));
                let driven = (0..).zip(&case.drivers).filter(|(_, d)| (d.engine, d.output) == (e, k));
                effects.extend(driven.map(|(i, d)| (now + d.delay, i, v)));
                for &(_, (to, i)) in case.wires.iter().filter(|w| w.0 == (e, k)) {
                    let due = now.next_multiple_of(blocks[to].unit);
                    if due != now && blocks[to].next() == due {
                        return Err("a change and an event within one unit");
                    }
                    if late && blocks[to].next() as f64 <= now as f64 + CLOSE {
                        return Err("an answer to a crossing next to an event");
                    }
                    if i < 2 && blocks[to].inputs.len() > 1 && last[to][1 - i] >= t {
                        return Err("clock and data together");
                    }
                    last[to][i] = if late { t + CLOSE } else { t };
                    waiting[to].push((due, t, i, v));
                }
            }
        }
        // Of several changes at one tick the last counts.
        for (k, edge) in edges.iter_mut().enumerate() {
            if let Some(e) = effects.iter().rfind(|e| (e.0, e.1) == (now, k)) {
                let new = case.edge(k, edge, e.2, t);
                // The level at which an edge is taken back is known to a femtosecond.
                if new.2 > edge.2 && t < edge.2 + edge.3 && new.3 / edge.3 > 0.1 * CLOSE {
                    return Err("a slow edge that takes back a fast one");
                }
                *edge = new;
            }
        }
        effects.retain(|e| e.0 != now);
        if now >= stop {
            // Half a femtosecond later is still the same moment.
            let (x0, x1) = (volts(t, &edges), volts(t + 0.5, &edges));
            let crossing = |k: usize| case.comparators[k].changes(state[k], (t, &x0), (t + 0.5, &x1));
            if (0..state.len()).any(|k| crossing(k).is_some()) {
                return Err("a crossing on the edge of the end");
            }
            return Ok((first, seen));
        }
    }
    Err("too many events")
}

struct Run {
    first: First,
    seen: Vec<Seen>,
    /// Every step of the analog side, in femtoseconds, with the voltages of the
    /// sources and outputs.
    points: Vec<(f64, Vec<f64>)>,
    counters: Counters,
    end: Tick,
}

fn simulate(case: &Case, talk: &[Talk], step: f64) -> Result<Run, Error> {
    let mut c = Circuit::new("");
    (c.options.reltol, c.options.vntol, c.options.abstol) = (1e-9, 1e-12, 1e-15);
    let n = case.sources.len();
    let driven: Vec<NodeId> = (0..n + case.drivers.len()).map(|k| c.node(&format!("v{k}"))).collect();
    let nodes: Vec<NodeId> = (0..case.nodes.len()).map(|k| c.node(&format!("x{k}"))).collect();
    for (k, corners) in case.sources.iter().enumerate() {
        let corners: Vec<_> = corners.iter().map(|&(t, v)| (t / 1e15, v)).collect();
        voltage(&mut c, &format!("v{k}"), driven[k], points(&corners));
    }
    for (k, (g, ground)) in case.nodes.iter().enumerate() {
        for (j, g) in g.iter().enumerate().filter(|g| *g.1 > 0.0) {
            resistor(&mut c, &format!("r{k}_{j}"), driven[j], nodes[k], 1.0 / g);
        }
        resistor(&mut c, &format!("r{k}"), nodes[k], GROUND, 1.0 / ground);
    }
    let mut s = Setup::new(c);
    s.settings.tolerance = case.tolerance / 1e15;
    s.settings.shortest_edge = case.shortest_edge / 1e15;
    s.settings.record = true;
    let mut ids = Vec::new();
    for (k, b) in case.blocks.iter().enumerate() {
        ids.push(s.engine(&format!("e{k}"), Engine::new(b, talk[k]))?);
        if talk[k] == Talk::Stops {
            s.sync(ids[k], Sync::Breakpoint);
        }
    }
    for c in &case.comparators {
        s.input(ids[c.engine], &format!("i{}", c.input), c.bridge)?;
    }
    for &((e, o), (to, i)) in &case.wires {
        s.wire((ids[e], &format!("o{o}")), (ids[to], &format!("i{i}")), None)?;
    }
    for (k, d) in case.drivers.iter().enumerate() {
        let edges = D2a::volts(driven[n + k], d.low, d.high).edges(d.rise / 1e15, d.fall / 1e15);
        let edges = edges.resistance(0.0).delay(d.delay as f64 / 1e15);
        s.output(ids[d.engine], &format!("o{}", d.output), edges)?;
    }
    let mut sim = build(s)?;
    sim.start(&TranSpec { step, stop: seconds(case.stop), max_step: None, uic: false })?;
    let volts = |x: &[f64]| -> Vec<f64> { driven.iter().map(|&n| x[n as usize]).collect() };
    let output = |e: usize, k: usize| sim.value(ids[e], &format!("o{k}")).map(high);
    let outputs = (0..ids.len()).map(|e| case.used(e).map(|k| output(e, k)).collect());
    let first = First { volts: volts(sim.committed()), outputs: outputs.collect::<Result<_, _>>()? };
    let mut points = vec![(0.0, first.volts.clone())];
    while sim.step(|t, x| points.push((t * 1e15, volts(x))))? {}
    sim.finish()?;
    let seen = sim.events().iter().map(|e| {
        let engine = ids.iter().position(|&i| i == e.engine).unwrap();
        let signal = e.change.id as usize - if e.input { 0 } else { case.blocks[engine].inputs.len() };
        (e.tick, engine, e.input, signal, high(e.change.value))
    });
    let end = sim.ended_by().map_or(case.stop, |e| e.1);
    Ok(Run { first, seen: seen.collect(), points, counters: sim.counters(), end })
}

/// Every signal has to change as expected, `late` femtoseconds later at most.
fn compare(case: &Case, want: &[Seen], run: &Run, late: f64) -> Result<(), String> {
    for (e, b) in case.blocks.iter().enumerate() {
        let gates = case.blocks.iter().any(|b| b.gate);
        let inputs = (0..b.inputs.len()).map(|k| (true, k));
        for (input, k) in inputs.chain(case.used(e).map(|k| (false, k))) {
            let of = |list: &[Seen]| -> Vec<(Tick, bool)> {
                list.iter().filter(|s| (s.1, s.2, s.3) == (e, input, k)).map(|s| (s.0, s.4)).collect()
            };
            let (want, got) = (of(want), of(&run.seen));
            // What the analog side does may be noticed late, and too late for this run.
            let analog = gates || input && case.comparators.iter().any(|c| (c.engine, c.input) == (e, k));
            for i in 0..want.len().max(got.len()) {
                let fits = match (want.get(i), got.get(i)) {
                    (Some(w), Some(g)) => {
                        let later = g.0 as f64 - w.0 as f64;
                        w.1 == g.1 && (-0.3 * late..=late).contains(&later)
                    }
                    (Some(w), None) => (analog || w.0 < run.end) && w.0 as f64 + late > run.end as f64,
                    _ => false,
                };
                if !fits {
                    let what = if input { "input" } else { "output" };
                    return Err(format!("{what} {k} of engine {e}, change {i}: {:?} but {:?}", want.get(i), got.get(i)));
                }
            }
        }
    }
    Ok(())
}

/// The nodes that outputs drive follow the edges that belong to the events listed.
fn check_edges(case: &Case, run: &Run) -> Result<(), String> {
    for (k, d) in case.drivers.iter().enumerate() {
        let node = case.sources.len() + k;
        let level = |x: &[f64]| (x[node] - d.low) / (d.high - d.low);
        let mine = run.seen.iter().filter(|s| (s.1, s.2, s.3) == (d.engine, false, d.output));
        let mut changes: Vec<(f64, bool)> = Vec::new();
        for (at, v) in mine.map(|s| ((s.0 + d.delay) as f64, s.4)) {
            changes.retain(|c| c.0 != at);
            changes.push((at, v));
        }
        let first = level(&run.points[0].1).round();
        let mut edge = Edge(first, first, 0.0, 0.0);
        let mut next = changes.into_iter().peekable();
        for (t, x) in &run.points {
            while let Some((at, v)) = next.next_if(|c| c.0 < t - 0.25) {
                edge = case.edge(k, &edge, v, at);
            }
            // An edge begins within its tick, not always exactly on it.
            let off = (level(x) - edge.at(*t)).abs();
            if off > 1e-8 + 1.02 / case.shortest_edge {
                return Err(format!("output {k} is off by {off:e} of its swing at {t} fs"));
            }
        }
    }
    Ok(())
}

/// A step ends within the tolerance after a crossing, or in the same unit of the
/// engine. Judged by the voltages of the kernel itself, which are straight lines from
/// step to step, there is no excuse for more.
fn check_crossings(case: &Case, run: &Run) -> Result<(), String> {
    for (k, c) in case.comparators.iter().enumerate() {
        let mut state = c.state(&run.points[0].1, false);
        for w in run.points.windows(2) {
            let ((t0, x0), (t1, x1)) = (&w[0], &w[1]);
            if c.state(x1, state) == state {
                continue;
            }
            let at = c.changes(state, (*t0, x0), (*t1, x1)).unwrap_or(*t1);
            state = !state;
            let rounding = c.high.of(x0).abs().min(c.low.of(x0).abs()) < 1e-14;
            let unit = case.blocks[c.engine].unit as f64;
            let allowed = case.tolerance.max((at / unit).ceil() * unit - at) + 0.5 + 4.0 * f64::EPSILON * t1;
            if t1 - at > allowed && !rounding {
                return Err(format!("comparator {k} changes at {at} fs, and the step ends at {t1}"));
            }
        }
    }
    Ok(())
}

/// How many runs of these cases there were, and in how many the events were compared.
fn try_all(seeds: std::ops::Range<u64>, change: impl Fn(&mut Case, &[Seen], &mut Rng)) -> (u32, u32) {
    let (mut runs, mut compared) = (0, 0);
    for seed in seeds {
        let mut case = Case::random(seed);
        let mut r = Rng(!seed);
        let Ok((_, seen)) = expected(&case) else { continue };
        change(&mut case, &seen, &mut r);
        let Ok((first, want)) = expected(&case) else { continue };
        let slowest = case.blocks.iter().map(|b| b.unit).max().unwrap() as f64;
        let gates = case.blocks.iter().any(|b| b.gate);
        let loops = if gates { 20.0 * CLOSE } else { 0.3 * CLOSE };
        for kind in [Talk::Ahead, Talk::Early, Talk::Stops, Talk::Blind, Talk::Eager] {
            // Only one engine may be blind.
            let mut talk: Vec<Talk> = case.blocks.iter().map(|_| r.pick(&[Talk::Ahead, Talk::Early, Talk::Stops])).collect();
            let who = r.below(talk.len() as u64) as usize;
            talk[who] = kind;
            let step = r.pick(&[1e-10, 1e-9, 1e-8, 1e-7]);
            let check = || -> Result<bool, String> {
                let run = match simulate(&case, &talk, step) {
                    // Of several states of a latch the search takes one. What follows from
                    // it may have none.
                    Err(Error::NoInitialState { .. }) if gates => return Ok(false),
                    other => other.map_err(|e| e.to_string())?,
                };
                check_edges(&case, &run)?;
                check_crossings(&case, &run)?;
                if run.counters.late_events > 0 {
                    return Err("an input came too late".into());
                }
                let same = run.first.is_like(&first);
                if same {
                    compare(&case, &want, &run, loops + case.tolerance + slowest)?;
                }
                Ok(same)
            };
            let same = check().unwrap_or_else(|why| panic!("seed {seed}, {talk:?}, steps of {step} s: {why}"));
            runs += 1;
            compared += same as u32;
        }
    }
    println!("{runs} runs, {compared} compared event by event");
    (runs, compared)
}

#[test]
fn all_kinds_of_engines_do_what_follows_from_the_rules() {
    let (runs, compared) = try_all(0..400, |_, _, _| {});
    assert!(runs > 800 && compared > runs * 9 / 10);
}

#[test]
fn nothing_is_lost_at_the_end() {
    // The simulation ends together with an event, or a femtosecond before or after.
    let near = |seen: &[Seen], r: &mut Rng| {
        let event = seen.get(r.below(seen.len().max(1) as u64) as usize)?;
        Some((event.0 + r.below(3)).max(2) - 1)
    };
    let (runs, compared) = try_all(1000..1300, |case, seen, r| case.stop = near(seen, r).unwrap_or(case.stop));
    assert!(runs > 500 && compared > runs * 9 / 10);
    // The same if an engine ends it.
    let (runs, compared) = try_all(2000..2300, |case, seen, r| {
        let who = r.below(case.blocks.len() as u64) as usize;
        let unit = case.blocks[who].unit;
        case.blocks[who].ends = near(seen, r).map(|t| t.next_multiple_of(unit));
    });
    assert!(runs > 500 && compared > runs * 9 / 10);
}
