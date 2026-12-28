/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Capacitances that are the derivative of no charge: what flows into them is counted along the
//! way, from one accepted point to the next. See `DeviceBatch::counts_along`.

use sumac_circuit::{Circuit, Device, DeviceId, Kind, ModelCard, ModelKind, Source, SweepScale, Wave, GROUND};
use sumac_device::testing::{check_batch_from, Checks};
use sumac_device::{
    BuildError, DeviceBatch, DeviceBuilder, EvalCx, EvalFlags, EvalOut, Paths, Rule, System, Topology,
};
use sumac_engine::{Simulator, TranSpec};
use std::ops::Range;

/// `C(v) = C0 (1 + A v + B v^2 + w)`: 1 pF at 0 V. `v` is the voltage across it and `w` that of a third
/// node, which nothing flows into. With such a node there is no charge.
const C0: f64 = 1e-12;
const A: f64 = 0.3;
const B: f64 = 0.1;

fn capacitance(v: f64) -> f64 {
    C0 * (1.0 + A * v + B * v * v)
}
fn charge(v: f64) -> f64 {
    C0 * v * (1.0 + A * v / 2.0 + B * v * v / 3.0)
}

/// Capacitors between two nodes, controlled by a third one or by ground, taken for the diodes of a circuit. With `along` they know their
/// capacitance only.
struct Capacitors {
    along: bool,
    topology: Topology,
}
struct Builder {
    along: bool,
}

impl DeviceBuilder for Builder {
    fn claims(&self, c: &Circuit, dev: DeviceId) -> bool {
        let d = &c.devices[dev as usize];
        d.kind == Kind::Diode && (d.name == "along") <= self.along
    }
    fn build(&self, c: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        let topology = Topology {
            devices: devs.to_vec(),
            n_local: 3,
            n_private: 0,
            index: devs.iter().flat_map(|&d| (0..3).map(move |k| c.devices[d as usize].nodes.get(k).copied().unwrap_or(GROUND))).collect(),
            jacobian: vec![(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2)],
            block: 1,
            n_limit: 0,
            n_memory: 0,
            cost_ns: 1e4,
        };
        sys.batches.push(Box::new(Capacitors { along: self.along, topology }));
        Ok(())
    }
}

impl DeviceBatch for Capacitors {
    fn topology(&self) -> &Topology {
        &self.topology
    }
    fn counts_along(&self) -> bool {
        self.along
    }
    fn bend(&self, _: usize) -> f64 {
        1.0
    }
    fn paths(&self) -> Paths {
        Paths::joined(Rule::Contact, 3, [], [(0, 1)])
    }
    fn eval(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        for (slot, i) in blocks.enumerate() {
            let volts = |x: &[f64]| {
                let at = |k: usize| x[self.topology.index[3 * i + k] as usize];
                (at(0) - at(1), at(2))
            };
            let (v, w) = volts(cx.x);
            let (q, c, by_third) = if self.along {
                // Simpson's rule on the straight line from the place, and its derivative.
                let (v0, w0) = volts(cx.from);
                let (vm, wm) = (0.5 * (v0 + v), 0.5 * (w0 + w));
                let here = capacitance(v) + C0 * w;
                let there = capacitance(v0) + C0 * w0;
                let middle = capacitance(vm) + C0 * wm;
                let mean = here + (there - here) / 6.0 + 4.0 * (middle - here) / 6.0;
                let slope = |v: f64| C0 * (A + 2.0 * B * v);
                (mean * (v - v0), mean + (slope(v) / 6.0 + 2.0 * slope(vm) / 6.0) * (v - v0), 0.5 * C0 * (v - v0))
            } else {
                (charge(v), capacitance(v), 0.0)
            };
            out.f[3 * slot..][..3].fill(0.0);
            if cx.charges {
                out.q[3 * slot..][..3].copy_from_slice(&[q, -q, 0.0]);
            }
            if cx.derivatives {
                out.j[6 * slot..][..6].fill(0.0);
                if cx.charges {
                    out.jc[6 * slot..][..6].copy_from_slice(&[c, -c, by_third, -c, c, -by_third]);
                }
            }
        }
        EvalFlags::default()
    }
}

/// A source, 1 kohm, one capacitor to ground, 5 kohm, another one to ground, and one between the two. And
/// one that is short-circuited and always counts along the way: no derivatives are kept beside such a
/// one, so the steps are the same whatever the others know.
fn network(source: Source, along: bool, threads: usize) -> Simulator {
    let mut c = Circuit::new("");
    let [s, a, b] = ["s", "a", "b"].map(|n| c.node(n));
    c.options.threads = threads;
    let model = c.add_model(ModelCard { name: "c".into(), kind: ModelKind::D, params: Default::default() });
    c.add(Device::new("v1", Kind::VSource, &[s, GROUND]).with_source(source)).unwrap();
    c.add(Device::new("r1", Kind::Resistor, &[s, a]).with("r", 1e3)).unwrap();
    c.add(Device::new("r2", Kind::Resistor, &[a, b]).with("r", 5e3)).unwrap();
    for (name, nodes) in [("d1", [a, GROUND]), ("d2", [b, GROUND]), ("d3", [a, b])] {
        c.add(Device::new(name, Kind::Diode, &nodes).with_model(model)).unwrap();
    }
    c.add(Device::new("along", Kind::Diode, &[s, s]).with_model(model)).unwrap();
    let (own, short) = (Builder { along }, Builder { along: true });
    let mut builders: Vec<&dyn DeviceBuilder> = vec![&own, &short];
    builders.extend(sumac_models::builders());
    Simulator::new(c, &builders).unwrap()
}

fn pulses() -> Source {
    Source::wave(Wave::Pulse { v1: -1.0, v2: 2.0, delay: 2e-9, rise: 1e-9, fall: 3e-9, width: 20e-9, period: 60e-9, cycles: 0.0 })
}

fn rows(mut s: Simulator) -> Vec<Vec<f64>> {
    let mut rows = Vec::new();
    let spec = TranSpec { step: 1e-9, stop: 2e-7, max_step: None, uic: false };
    s.run_transient(&spec, |t, x| rows.push(std::iter::once(t).chain(x[1..].iter().copied()).collect())).unwrap();
    rows
}

/// Simpson's rule is exact for a capacitance of the second degree. So every row is that of the
/// circuit whose capacitors know their charge: what is kept, commits and refused steps are right.
#[test]
fn along_matches_a_true_charge() {
    let (along, known) = (rows(network(pulses(), true, 1)), rows(network(pulses(), false, 1)));
    assert_eq!(along.len(), known.len());
    assert!(along.len() > 100, "{} rows", along.len());
    let mut worst = 0.0f64;
    let size = |k: usize| known.iter().fold(0.0f64, |m, r| m.max(r[k].abs()));
    for k in 0..known[0].len() {
        let size = size(k);
        worst = along.iter().zip(&known).fold(worst, |w, (a, b)| w.max((a[k] - b[k]).abs() / size));
    }
    println!("{} rows, worst difference {worst:e}", along.len());
    assert!(worst < 1e-12, "{worst:e}");
}

/// What small signals see is the capacitance of the point, not something that depends on 0 V or on the way.
#[test]
fn along_ac_is_the_capacitance_here() {
    for v in [-1.5, 0.4, 2.0] {
        let mut c = Circuit::new("");
        let [a, w] = ["a", "w"].map(|n| c.node(n));
        let model = c.add_model(ModelCard { name: "c".into(), kind: ModelKind::D, params: Default::default() });
        let source = c.add(Device::new("v1", Kind::VSource, &[a, GROUND]).with_source(Source { ac_mag: 1.0, ..Source::dc(v) })).unwrap();
        // Without this one, the integral from 0 V would have the right slope, too.
        c.add(Device::new("v2", Kind::VSource, &[w, GROUND]).with_source(Source::dc(0.5))).unwrap();
        c.add(Device::new("d1", Kind::Diode, &[a, GROUND, w]).with_model(model)).unwrap();
        let mut s = Simulator::new(c, &[&Builder { along: true }, &sumac_models::Linear]).unwrap();
        let mut found = Vec::new();
        s.ac(SweepScale::Linear, 1, 1e3, 1e3, |_, x| found.push(x.to_vec())).unwrap();
        let current = -found[0][s.branch(source).unwrap() as usize].im;
        let right = 2.0 * std::f64::consts::PI * 1e3 * (capacitance(v) + 0.5 * C0);
        assert!((current / right - 1.0).abs() < 1e-12, "{v} V: {current:e} A instead of {right:e} A");
    }
}

/// A node that nothing but such a capacitance holds, and that starts without a charge, charges through its
/// resistor as any other.
#[test]
fn along_row_stores() {
    let mut c = Circuit::new("");
    let [s, a] = ["s", "a"].map(|n| c.node(n));
    let step = Wave::Pulse { v1: 0.0, v2: 1.0, delay: 1e-9, rise: 1e-12, fall: 1e-12, width: 1.0, period: 2.0, cycles: 0.0 };
    let model = c.add_model(ModelCard { name: "c".into(), kind: ModelKind::D, params: Default::default() });
    c.add(Device::new("v1", Kind::VSource, &[s, GROUND]).with_source(Source::wave(step))).unwrap();
    c.add(Device::new("r1", Kind::Resistor, &[s, a]).with("r", 1e4)).unwrap();
    c.add(Device::new("d1", Kind::Diode, &[a, GROUND]).with_model(model)).unwrap();
    let mut sim = Simulator::new(c, &[&Builder { along: true }, &sumac_models::Linear]).unwrap();
    let mut rows = Vec::new();
    sim.run_transient(&TranSpec { step: 1e-10, stop: 5e-8, max_step: None, uic: false }, |t, x| rows.push((t, x[a as usize]))).unwrap();
    // From `C dv/dt = (1 - v) / R`: the time to `v` is `R` times the integral of `C / (1 - v)`.
    let until = |v: f64| {
        let n = 2000;
        let at = |k: usize| capacitance(v * k as f64 / n as f64) / (1.0 - v * k as f64 / n as f64);
        (0..n).map(|k| 0.5 * (at(k) + at(k + 1)) * v / n as f64).sum::<f64>() * 1e4
    };
    let middle = rows.iter().filter(|r| (0.1..0.9).contains(&r.1));
    let late: Vec<f64> = middle.map(|&(t, v)| (t - 1e-9) - until(v)).collect();
    assert!(late.len() > 10);
    assert!(late.iter().all(|d| d.abs() < 2e-11), "{late:?}");
    assert_eq!(sim.stats().jumps, 0);
}

/// The derivatives are those of the values also where the place is another point.
#[test]
fn along_slopes() {
    let s = network(Source::dc(0.0), true, 1);
    let b = s.system().batches.iter().find(|b| b.counts_along()).expect("the capacitors");
    for k in 0..40 {
        let at = |u: usize, k: usize| if u == 0 { 0.0 } else { 3.0 * (0.7 * k as f64 + 1.3 * u as f64).sin() };
        let x: Vec<f64> = (0..s.system().len()).map(|u| at(u, k)).collect();
        let from: Vec<f64> = (0..x.len()).map(|u| if u == 0 { 0.0 } else { x[u] + 0.3 * (1.9 * (u + k) as f64).cos() }).collect();
        check_batch_from(&**b, &x, &from, 0.0, &Checks::default()).unwrap();
    }
}

#[test]
fn along_same_bytes() {
    let bits = |threads: usize| -> Vec<u64> { rows(network(pulses(), true, threads)).iter().flatten().map(|v| v.to_bits()).collect() };
    let one = bits(1);
    assert!([1, 4, 16].into_iter().all(|threads| bits(threads) == one));
}

/// A capacitance that another node controls is the derivative of no charge. Its top goes up and down again by
/// 1 V while the other node is at 0 V and at 1 V in turn: so much more flows back than has come.
/// What the rows hold is that, and what leaves the one plate comes to the other.
#[test]
fn along_rows_hold_what_flowed() {
    for reltol in [1e-3, 1e-5] {
        let mut c = Circuit::new("");
        c.options.reltol = reltol;
        let [top, control, bottom, up, down] = ["top", "control", "bottom", "up", "down"].map(|n| c.node(n));
        let pulse = |v2: f64, delay: f64| {
            Source::wave(Wave::Pulse { v1: 0.0, v2, delay, rise: 1e-7, fall: 1e-7, width: 4e-7, period: 1e-6, cycles: 0.0 })
        };
        let model = c.add_model(ModelCard { name: "c".into(), kind: ModelKind::D, params: Default::default() });
        let source = |c: &mut Circuit, name: &str, node, s| c.add(Device::new(name, Kind::VSource, &[node, GROUND]).with_source(s)).unwrap();
        let first = source(&mut c, "v1", top, pulse(1.0, 1e-7));
        source(&mut c, "v2", control, pulse(1.0, 3e-7));
        let second = source(&mut c, "v3", bottom, Source::dc(0.0));
        c.add(Device::new("d1", Kind::Diode, &[top, bottom, control]).with_model(model)).unwrap();
        // 1 uF take up the currents of both sources: 1 uV for 1 pC.
        for (name, node, of) in [("f1", up, first), ("f2", down, second)] {
            c.add(Device::new(name, Kind::Cccs, &[node, GROUND]).with("gain", 1.0).with_controls(&[of])).unwrap();
            c.add(Device::new(format!("c{name}"), Kind::Capacitor, &[node, GROUND]).with("c", 1e-6)).unwrap();
            c.add(Device::new(format!("r{name}"), Kind::Resistor, &[node, GROUND]).with("r", 1e15)).unwrap();
        }
        let mut s = Simulator::new(c, &[&Builder { along: true }, &sumac_models::Linear]).unwrap();
        let mut last = [0.0; 2];
        let spec = TranSpec { step: 1e-8, stop: 1e-5, max_step: None, uic: false };
        s.run_transient(&spec, |_, x| last = [x[up as usize] * 1e-6, x[down as usize] * 1e-6]).unwrap();
        // The sources deliver what flows out of their nodes: ten times C0 less than comes back.
        println!("{reltol:e}: {last:?}");
        assert!((last[0].abs() / (10.0 * C0) - 1.0).abs() < 1e-3, "{last:?}");
        assert!((last[0] + last[1]).abs() < 1e-9 * last[0].abs(), "{last:?}");
    }
}
