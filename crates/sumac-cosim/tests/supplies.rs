/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Outputs and thresholds on supplies that move, and may even change their sign.
//!
//! A digital output drives a node against a resistor to another source, with 0, 1, X,
//! Z or real values that follow each other at any distance. Without a capacitor every
//! voltage is known in closed form from the rules in docs/spec/cosim.md, and so is every
//! crossing of a threshold that follows the supply.

mod common;

use common::*;
use sumac_circuit::Circuit;
use sumac_cosim::*;

/// Corners of a waveform. Times are in femtoseconds.
type Corners = Vec<(f64, f64)>;

fn at(corners: &Corners, t: f64) -> f64 {
    let k = corners.partition_point(|c| c.0 < t).clamp(1, corners.len() - 1);
    let ((t0, v0), (t1, v1)) = (corners[k - 1], corners[k]);
    v0 + (v1 - v0) * ((t - t0) / (t1 - t0)).clamp(0.0, 1.0)
}

/// An edge: from, to, start and duration.
#[derive(Clone, Copy)]
struct Edge(f64, f64, f64, f64);

impl Edge {
    fn at(&self, t: f64) -> f64 {
        let done = if t < self.2 + self.3 { ((t - self.2) / self.3).max(0.0) } else { 1.0 };
        self.0 + (self.1 - self.0) * done
    }
    /// The value of the last one that has begun.
    fn last(edges: &[Edge], t: f64) -> f64 {
        edges.iter().rfind(|e| e.2 <= t).unwrap_or(&edges[0]).at(t)
    }
}

/// An input that watches the node.
struct Watch {
    thresholds: (f64, f64),
    /// The thresholds are parts of the supply of the output instead of volts.
    supplied: bool,
    /// The voltage counts from the load instead of ground.
    against_load: bool,
    unit: Tick,
}

struct Case {
    /// Constant supplies have the same value at all corners.
    low: Corners,
    high: Corners,
    load: Corners,
    r_load: f64,
    r_on: f64,
    r_off: Option<f64>,
    rise: f64,
    fall: f64,
    delay: Tick,
    script: Vec<(Tick, Value)>,
    watches: Vec<Watch>,
    tolerance: f64,
    shortest_edge: f64,
    step: f64,
    stop: f64,
}

impl Case {
    fn random(seed: u64) -> Case {
        let mut r = Rng(seed);
        let r = &mut r;
        let spread = |r: &mut Rng, a: f64, b: f64| r.between(a.ln(), b.ln()).exp();
        let stop = spread(r, 1e7, 1e8);
        let wave = |r: &mut Rng, a: f64, b: f64| {
            let mut w = vec![(0.0, r.between(a, b))];
            while w[w.len() - 1].0 < stop {
                let (t, v) = w[w.len() - 1];
                w.push((t + spread(r, 1e5, 3e7), if r.chance(0.2) { v } else { r.between(a, b) }));
            }
            w
        };
        let constant = |v: f64| vec![(0.0, v), (stop, v)];
        let low = if r.chance(0.5) { constant(r.between(-0.3, 0.3)) } else { wave(r, -0.3, 0.3) };
        let bottom = if r.chance(0.5) { -0.5 } else { 0.6 };
        let high = if r.chance(0.3) { constant(r.between(0.6, 1.5)) } else { wave(r, bottom, 1.5) };
        let r_on = spread(r, 10.0, 1000.0);
        let r_off = r.chance(0.5).then(|| spread(r, 1e5, 1e9));
        let real = r.chance(0.2);
        let (mut script, mut t) = (Vec::new(), 0.0);
        while t < stop {
            use Logic::{L0, L1, X, Z};
            let v = if real {
                Value::Real(r.between(-0.3, 1.3))
            } else {
                Value::Logic(r.pick(&[L0, L1, L0, L1, X, Z][..if r_off.is_some() { 6 } else { 5 }]))
            };
            script.push((t as Tick, v));
            t += spread(r, 1e2, 2e7).ceil();
        }
        let watch = |r: &mut Rng| {
            let (middle, half) = (r.between(0.2, 0.8), r.between(0.001, 0.2));
            Watch {
                thresholds: (middle - half, middle + half),
                supplied: r.chance(0.5),
                against_load: r.chance(0.2),
                unit: if r.chance(0.7) { 1 } else { 1000 },
            }
        };
        let watches = (0..1 + r.below(3)).map(|_| watch(r)).collect();
        let edge = |r: &mut Rng| if r.chance(0.1) { 0.0 } else { spread(r, 1e3, 5e6) };
        let (rise, fall) = (edge(r), edge(r));
        Case {
            low,
            high,
            load: wave(r, -0.5, 1.5),
            r_load: spread(r, 300.0, 1e5),
            r_on,
            r_off,
            rise,
            fall,
            delay: if r.chance(0.7) { 0 } else { spread(r, 1.0, 1e7).round() as Tick },
            script,
            watches,
            tolerance: r.pick(&[1.0, 10.0, 100.0]),
            shortest_edge: r.pick(&[1000.0, 100.0, 5000.0]),
            step: r.pick(&[1e-10, 1e-9, 1e-8]),
            stop,
        }
    }
}

/// The edges of the output: its position between the supplies, and how firmly it holds
/// the node, from 0 for released to 1 for driven.
struct Exact<'a> {
    case: &'a Case,
    level: Vec<Edge>,
    grip: Vec<Edge>,
}

impl Exact<'_> {
    /// `start` says when an edge begins that is due at a tick.
    fn new(case: &Case, start: impl Fn(Tick) -> f64) -> Exact<'_> {
        let target = |v: Value, level: f64| match v {
            Value::Logic(Logic::L0) => (0.0, 1.0),
            Value::Logic(Logic::L1) => (1.0, 1.0),
            Value::Logic(Logic::X) => (0.5, 1.0),
            Value::Logic(Logic::Z) => (level, 0.0),
            Value::Real(v) => (v, 1.0),
        };
        let always = |v: f64| vec![Edge(v, v, f64::MIN, 0.0)];
        let (l, g) = target(case.script[0].1, 0.0);
        let (mut level, mut grip) = (always(l), always(g));
        for &(tick, v) in &case.script[1..] {
            let t = start(tick + case.delay);
            let (old_level, old_grip) = (level[level.len() - 1], grip[grip.len() - 1]);
            let (l, g) = target(v, old_level.1);
            if l != old_level.1 {
                let now = old_level.at(t);
                let swing = if l > now { case.rise } else { case.fall };
                let duration = match v {
                    // Nobody sees the level of an output that does not hold the node.
                    _ if old_grip.at(t) == 0.0 => 0.0,
                    Value::Real(_) => swing,
                    Value::Logic(_) => swing * (l - now).abs(),
                };
                level.push(Edge(now, l, t, duration.max(case.shortest_edge)));
            }
            if g != old_grip.1 {
                let now = old_grip.at(t);
                let duration = case.rise.max(case.fall) * (g - now).abs();
                grip.push(Edge(now, g, t, duration.max(case.shortest_edge)));
            }
        }
        Exact { case, level, grip }
    }
    /// Voltage of the node: a divider between the output and the load.
    fn volts(&self, t: f64) -> f64 {
        let c = self.case;
        let (low, high) = (at(&c.low, t), at(&c.high, t));
        let range = c.r_off.map_or(0.0, |off| (off / c.r_on).ln());
        let g = ((Edge::last(&self.grip, t) - 1.0) * range).exp() / c.r_on;
        let output = low + Edge::last(&self.level, t) * (high - low);
        (g * output + at(&c.load, t) / c.r_load) / (g + 1.0 / c.r_load)
    }
    /// What an input becomes if its thresholds are higher by `margin`.
    fn state(&self, w: &Watch, margin: f64, t: f64, before: bool) -> bool {
        let c = self.case;
        let v = self.volts(t) - if w.against_load { at(&c.load, t) } else { 0.0 };
        let (low, high) = if w.supplied { (at(&c.low, t), at(&c.high, t)) } else { (0.0, 1.0) };
        let over = |threshold: f64| v - margin - (low + threshold * (high - low));
        match (over(w.thresholds.0), over(w.thresholds.1)) {
            (lower, upper) if upper >= 0.0 && lower > 0.0 => true,
            (lower, upper) if upper < 0.0 && lower <= 0.0 => false,
            _ => before,
        }
    }
    /// All changes of an input, looked for between these times.
    fn changes(&self, w: &Watch, margin: f64, times: &[f64]) -> Vec<(f64, bool)> {
        const PARTS: usize = 16;
        let mut found = vec![(0.0, self.state(w, margin, 0.0, false))];
        for step in times.windows(2) {
            let part = |k: usize| step[0] + (step[1] - step[0]) * k as f64 / PARTS as f64;
            for k in 0..PARTS {
                let before = found[found.len() - 1].1;
                let (mut a, mut b) = (part(k), part(k + 1));
                if self.state(w, margin, b, before) == before {
                    continue;
                }
                while b - a > 1e-3 {
                    let m = 0.5 * (a + b);
                    *if self.state(w, margin, m, before) == before { &mut a } else { &mut b } = m;
                }
                found.push((b, !before));
            }
        }
        found
    }
}

/// Runs a case. Returns how many crossings have been compared.
fn check(case: &Case) -> Result<usize, String> {
    let mut c = Circuit::new("");
    (c.options.reltol, c.options.vntol, c.options.abstol) = (1e-9, 1e-12, 1e-15);
    let source = |corners: &Corners| points(&corners.iter().map(|&(t, v)| (t / 1e15, v)).collect::<Vec<_>>());
    let (q, load) = (c.node("q"), c.node("load"));
    voltage(&mut c, "vload", load, source(&case.load));
    resistor(&mut c, "rload", load, q, case.r_load);
    let mut rail = |name: &str, corners: &Corners| {
        if corners.iter().all(|c| c.1 == corners[0].1) {
            return Rail::Volts(corners[0].1);
        }
        let node = c.node(name);
        voltage(&mut c, name, node, source(corners));
        Rail::Node(node)
    };
    let rails = Rails { low: rail("low", &case.low), high: rail("high", &case.high) };

    let mut s = Setup::new(c);
    s.settings.tolerance = case.tolerance / 1e15;
    s.settings.shortest_edge = case.shortest_edge / 1e15;
    let e = s.engine("dut", Native::new(Script(case.script.clone()))).unwrap();
    let d = D2a::new(q, rails).edges(case.rise / 1e15, case.fall / 1e15).resistance(case.r_on);
    s.output(e, "q", D2a { r_off: case.r_off, ..d }.delay(seconds(case.delay))).unwrap();
    let mut logs = Vec::new();
    for (k, w) in case.watches.iter().enumerate() {
        let r = Recorder::default();
        logs.push(r.log.clone());
        let e = s.engine(&format!("watch{k}"), Native::with_precision(r, w.unit)).unwrap();
        let rails = if w.supplied { rails } else { Rails::volts(0.0, 1.0) };
        let a = A2d::ratio(q, rails, w.thresholds.0, w.thresholds.1);
        s.input(e, "a", if w.against_load { a.against(load) } else { a }).unwrap();
    }
    let mut sim = build(s).map_err(|e| e.to_string())?;
    let (mut times, mut ticks, mut volts) = (Vec::new(), Vec::new(), Vec::new());
    let result = sim.run(&spec(case.step, case.stop / 1e15), |t, x| {
        times.push(t * 1e15);
        ticks.push(tick_at(t));
        volts.push(x[q as usize]);
    });
    result.map_err(|e| e.to_string())?;

    // An edge begins at the first step that ends within its tick.
    let start = |due: Tick| ticks.iter().position(|&t| t == due).map_or(due as f64, |k| times[k]);
    let exact = Exact::new(case, start);
    for (&t, &v) in times.iter().zip(&volts) {
        if (v - exact.volts(t)).abs() > 1e-7 {
            return Err(format!("{v} V at {t} fs, not {}", exact.volts(t)));
        }
    }

    let mut compared = 0;
    for (w, log) in case.watches.iter().zip(&logs) {
        let log = log.borrow();
        // Within a tolerance or unit two changes may come to light together or not at all.
        let slack = case.tolerance.max(w.unit as f64);
        let [early, late] = [-3e-7, 3e-7].map(|margin| exact.changes(w, margin, &times));
        let close = late.windows(2).any(|c| c[1].0 - c[0].0 < slack + 2.0);
        if close || early.len() != late.len() {
            continue;
        }
        for k in 0..late.len().max(log.len()) {
            let Some((a, b)) = early.get(k).zip(late.get(k)) else {
                return Err(format!("the input changes at {}, but should not", log[k].0));
            };
            let (from, to) = (a.0.min(b.0) - 0.51, a.0.max(b.0) + slack + w.unit as f64);
            match log.get(k) {
                Some(&(t, v)) if (v == Logic::L1) == b.1 && (from..=to).contains(&(t as f64)) => compared += 1,
                None if to >= case.stop => {}
                other => return Err(format!("change {k} should be to {} at {}, not {other:?}", b.1, b.0)),
            }
        }
    }
    Ok(compared)
}

#[test]
fn outputs_and_thresholds_follow_supplies_of_any_kind() {
    // The last ones have a supply that changes its sign, one of them just before the end
    // of a step.
    let seeds = (0..100).chain([175, 249, 5639]);
    let compared: usize = seeds.map(|s| check(&Case::random(s)).unwrap_or_else(|e| panic!("seed {s}: {e}"))).sum();
    assert!(compared > 1000, "{compared} crossings");
}
