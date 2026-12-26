/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Stopping at every possible moment and going on. A request to stop that is
//! taken back must leave no trace, and neither must a step that was proposed
//! and given up for a shorter one: the analysis that goes on, or starts again,
//! returns exactly what an undisturbed one returns.

use sumac_circuit::{Circuit, Device, DeviceId, Kind, ModelCard, ModelKind, Params, Source, Sweep, SweepTarget, Wave};
use sumac_device::{BuildError, DeviceBatch, DeviceBuilder, EvalCx, EvalFlags, EvalOut, NoiseSource, System, Topology, Unknown};
use sumac_engine::{Cancel, Error, Mark, Row, Simulator, TranSpec};
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Arc;

/// A conductance of 1 uS to ground that counts how often it is evaluated and
/// asks for a stop at chosen counts.
#[derive(Clone)]
struct Tripwire {
    count: Arc<AtomicUsize>,
    at: Vec<usize>,
    cancel: Cancel,
}

struct Batch {
    topology: Topology,
    wire: Tripwire,
}

const G: f64 = 1e-6;

impl DeviceBuilder for Tripwire {
    fn claims(&self, c: &Circuit, dev: DeviceId) -> bool {
        c.devices[dev as usize].name == "trip"
    }
    fn build(&self, c: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        let topology = Topology {
            devices: devs.to_vec(),
            n_local: 1,
            n_private: 0,
            index: devs.iter().map(|&d| c.devices[d as usize].nodes[0]).collect(),
            jacobian: vec![(0, 0)],
            block: 1,
            n_limit: 0,
            n_memory: 0,
            cost_ns: 10.0,
        };
        sys.batches.push(Box::new(Batch { topology, wire: self.clone() }));
        Ok(())
    }
}

impl DeviceBatch for Batch {
    fn topology(&self) -> &Topology {
        &self.topology
    }
    fn eval(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        if self.wire.at.contains(&self.wire.count.fetch_add(1, Relaxed)) {
            self.wire.cancel.request();
        }
        for (slot, i) in blocks.enumerate() {
            out.f[slot] = G * cx.x[self.topology.index[i] as usize];
            if cx.derivatives {
                out.j[slot] = G;
            }
            if cx.charges {
                out.q[slot] = 0.0;
                if cx.derivatives {
                    out.jc[slot] = 0.0;
                }
            }
        }
        EvalFlags::default()
    }
    fn noise(&self, _: &EvalCx<'_>, _: usize, _: &mut Vec<NoiseSource>) {}
}

struct Bench {
    circuit: Circuit,
    input: DeviceId,
}

/// A rectifier that rings, with a switch that remembers: diodes, an inductor,
/// capacitors and a switch with hysteresis, fed by `source`.
fn bench(source: Source) -> Bench {
    let mut c = Circuit::new("resume");
    c.options.threads = 1;
    let [a, b, k, d, e] = ["a", "b", "k", "d", "e"].map(|n| c.node(n));
    let model = |c: &mut Circuit, name: &str, kind, card: &[(&str, f64)]| {
        let mut params = Params::default();
        for (name, value) in card {
            params.set(name, *value);
        }
        c.add_model(ModelCard { name: name.into(), kind, params })
    };
    let diode = model(&mut c, "dm", ModelKind::D, &[("is", 1e-14), ("cjo", 2e-12), ("tt", 1e-9), ("rs", 2.0)]);
    let switch = model(&mut c, "sm", ModelKind::Sw, &[("vt", 1.5), ("vh", 0.4), ("ron", 10.0), ("roff", 1e7)]);
    let input = c.add(Device::new("v1", Kind::VSource, &[a, 0]).with_source(source)).unwrap();
    c.add(Device::new("r1", Kind::Resistor, &[a, b]).with("r", 50.0)).unwrap();
    c.add(Device::new("d1", Kind::Diode, &[b, k]).with_model(diode)).unwrap();
    c.add(Device::new("d2", Kind::Diode, &[0, b]).with_model(diode)).unwrap();
    c.add(Device::new("c1", Kind::Capacitor, &[k, 0]).with("c", 2e-10)).unwrap();
    c.add(Device::new("r2", Kind::Resistor, &[k, 0]).with("r", 200.0)).unwrap();
    c.add(Device::new("l1", Kind::Inductor, &[k, d]).with("l", 1e-6)).unwrap();
    c.add(Device::new("c2", Kind::Capacitor, &[d, 0]).with("c", 1e-10)).unwrap();
    c.add(Device::new("r3", Kind::Resistor, &[d, 0]).with("r", 5e3)).unwrap();
    c.add(Device::new("s1", Kind::Switch, &[d, e, k, 0]).with_model(switch)).unwrap();
    c.add(Device::new("r4", Kind::Resistor, &[e, 0]).with("r", 300.0)).unwrap();
    c.add(Device::new("c3", Kind::Capacitor, &[e, 0]).with("c", 5e-11)).unwrap();
    c.add(Device::new("trip", Kind::Diode, &[b, 0])).unwrap();
    Bench { circuit: c, input }
}

fn pulses() -> Source {
    let (delay, rise, fall, width, period) = (2e-8, 5e-9, 5e-9, 6e-8, 1.5e-7);
    let wave = Wave::Pulse { v1: -1.0, v2: 4.0, delay, rise, fall, width, period, cycles: 0.0 };
    Source { dc: Some(0.5), ..Source::wave(wave) }
}

struct Run {
    sim: Simulator,
    count: Arc<AtomicUsize>,
    cancel: Cancel,
}

/// A simulator of the bench that is asked to stop when its devices are
/// evaluated for the `at`-th time, counted from 0.
fn simulator(b: &Bench, at: &[usize]) -> Run {
    let (count, cancel) = (Arc::new(AtomicUsize::new(0)), Cancel::new());
    let wire = Tripwire { count: count.clone(), at: at.to_vec(), cancel: cancel.clone() };
    let mut builders = sumac_models::builders();
    builders.insert(0, Box::leak(Box::new(wire)));
    let mut sim = Simulator::new(b.circuit.clone(), &builders).unwrap();
    sim.set_cancel(cancel.clone());
    Run { sim, count, cancel }
}

const SPEC: TranSpec = TranSpec { step: 1e-9, stop: 4e-7, max_step: None, uic: false };
/// The lines between the points of steps so long miss some of what flows, and with this `reltol`
/// that has to be told by rows within them.
const LONG: TranSpec = TranSpec { max_step: Some(4e-8), ..SPEC };
const FINE: f64 = 1e-4;

type Trace = Vec<(f64, Vec<f64>)>;

/// The whole transient analysis, step by step. Every request to stop is taken
/// back, and the call that it stopped is made again. Returns the points and
/// how many calls were stopped.
fn transient(r: &mut Run, spec: &TranSpec) -> (Trace, usize) {
    let mut stopped = 0;
    let mut again = |r: &mut Run, e: Error| {
        assert!(matches!(e, Error::Cancelled), "{e}");
        assert!(r.cancel.is_requested());
        r.cancel.reset();
        stopped += 1;
    };
    while let Err(e) = r.sim.start_transient(spec) {
        again(r, e);
    }
    let mut trace = vec![(0.0, r.sim.committed().to_vec())];
    while r.sim.time() < spec.stop {
        let before = (r.sim.time(), r.sim.committed().to_vec());
        let t = loop {
            match r.sim.propose(spec.stop) {
                Ok(t) => break t,
                Err(e) => {
                    again(r, e);
                    // What was committed stays, and nothing is proposed.
                    assert!(r.sim.proposed().is_none());
                    assert_eq!((r.sim.time(), r.sim.committed()), (before.0, &before.1[..]));
                }
            }
        };
        let x = r.sim.proposed().unwrap().1.to_vec();
        r.sim.commit(false);
        assert_eq!((r.sim.time(), r.sim.committed()), (t, &x[..]));
        trace.push((t, x));
    }
    (trace, stopped)
}

/// Equal to the last bit.
fn same(a: &Trace, b: &Trace, what: &str) {
    assert_eq!(a.len(), b.len(), "{what}: number of points");
    for (k, (p, q)) in a.iter().zip(b).enumerate() {
        assert!(p.0.to_bits() == q.0.to_bits(), "{what}: time of point {k}: {:e} and {:e}", p.0, q.0);
        for (u, (v, w)) in p.1.iter().zip(&q.1).enumerate() {
            assert!(v.to_bits() == w.to_bits(), "{what}: unknown {u} at point {k}, t = {:e}: {v:e} and {w:e}", p.0);
        }
    }
}

/// A transient analysis stopped at each evaluation of the devices in turn,
/// from the operating point to the last step, and continued.
#[test]
fn a_transient_goes_on_as_if_it_had_not_been_stopped() {
    for uic in [false, true] {
        let b = bench(pulses());
        let spec = TranSpec { uic, ..SPEC };
        let mut whole = simulator(&b, &[]);
        let (expected, stopped) = transient(&mut whole, &spec);
        let evaluations = whole.count.load(Relaxed);
        let points = expected.len();
        assert!(stopped == 0 && points > 100 && evaluations > 300, "{points} points, {evaluations} evaluations");
        // The switch is thrown both ways, so there is something to remember.
        let e = b.circuit.find_node("e").unwrap() as usize;
        let on = |p: &(f64, Vec<f64>)| p.1[e] > 0.2;
        assert!(expected.iter().any(on) && expected.windows(2).any(|w| on(&w[0]) && !on(&w[1])));
        let mut seen = 0;
        for at in 0..evaluations {
            let mut r = simulator(&b, &[at]);
            let (got, stopped) = transient(&mut r, &spec);
            same(&expected, &got, &format!("uic {uic}, stopped at evaluation {at}"));
            // The last evaluation of a step that is accepted stops the next call.
            assert!(stopped <= 1, "evaluation {at}: stopped {stopped} times");
            seen += stopped;
        }
        // Only a request during the last evaluation of the last step comes too late, or during the
        // one after it, for the question whether the state at the end lasts.
        assert!(seen + 2 >= evaluations, "uic {uic}: {seen} of {evaluations} requests were seen");
        // Twice in a row, and twice within one step.
        for at in (0..evaluations - 3).step_by(7) {
            for gap in [1, 2, 3] {
                let mut r = simulator(&b, &[at, at + gap]);
                let (got, _) = transient(&mut r, &spec);
                same(&expected, &got, &format!("uic {uic}, stopped at evaluations {at} and {}", at + gap));
            }
        }
    }
}

/// Every unknown.
fn all(r: &Run) -> Vec<Unknown> {
    (1..r.sim.committed().len() as Unknown).collect()
}
/// Whether two runs have written the same rows, to the last bit.
fn same_rows(a: &[Row], b: &[Row], what: &str) {
    let trace = |rows: &[Row]| -> Trace { rows.iter().map(|row| (row.time, row.x.clone())).collect() };
    same(&trace(a), &trace(b), what);
    assert!(a.iter().zip(b).all(|(a, b)| a.mark == b.mark), "{what}: a row is said to be another thing");
}

/// What a caller does that advances several simulators together: it asks how
/// far a step could go and then takes a shorter one. The lines between the rows go on holding
/// what they have held, so neither may a row know of it.
#[test]
fn a_proposal_that_is_given_up_leaves_nothing_behind() {
    let mut b = bench(pulses());
    b.circuit.options.reltol = FINE;
    let steps = |far: bool| {
        let mut r = simulator(&b, &[]);
        r.sim.start_transient(&SPEC).unwrap();
        r.sim.keep_rows(&all(&r));
        let (mut trace, mut rows, mut longer) = (Vec::new(), Vec::new(), 0);
        while r.sim.time() < SPEC.stop {
            let limit = (r.sim.time() + 3e-10).min(SPEC.stop);
            if far {
                longer += usize::from(r.sim.propose(SPEC.stop).unwrap() > limit);
            }
            let t = r.sim.propose(limit).unwrap();
            let x = r.sim.proposed().unwrap().1.to_vec();
            r.sim.commit(false);
            trace.push((t, x));
            rows.extend(r.sim.take_rows());
        }
        (trace, rows, longer)
    };
    let (expected, rows, _) = steps(false);
    let (got, again, longer) = steps(true);
    assert!(longer > 1000, "only {longer} of {} steps were cut short", got.len());
    same(&expected, &got, "with a longer proposal before every step");
    let within = rows.iter().filter(|row| row.mark == Mark::Within).count();
    assert!(within > 15, "only {within} of {} rows depend on what the lines have missed", rows.len());
    same_rows(&rows, &again, "rows with a longer proposal before every step");
}

/// A run as its rows are written down: those that are complete after every step, and what is
/// held back in the end. At every stop somebody has a look at what is held back.
fn written(r: &mut Run, spec: &TranSpec) -> (Vec<Row>, usize) {
    let mut stopped = 0;
    let mut again = |r: &mut Run, e: Error| {
        assert!(matches!(e, Error::Cancelled), "{e}");
        r.cancel.reset();
        stopped += 1;
    };
    while let Err(e) = r.sim.start_transient(spec) {
        again(r, e);
    }
    r.sim.keep_rows(&all(r));
    let mut rows = Vec::new();
    while r.sim.time() < spec.stop {
        while let Err(e) = r.sim.propose(spec.stop) {
            again(r, e);
            let last = r.sim.last_rows();
            assert_eq!(last.last().map(|row| (row.time, &row.x[..])), Some((r.sim.time(), r.sim.committed())));
            assert_eq!(last, r.sim.last_rows());
        }
        r.sim.commit(false);
        rows.extend(r.sim.take_rows());
    }
    rows.extend(r.sim.last_rows());
    (rows, stopped)
}

/// What a run that was stopped has written down is what it would have written, also where a row
/// depends on what the lines have missed before, and the rows are in order. Every committed point
/// is one of them.
#[test]
fn the_rows_of_a_stopped_run_go_on_too() {
    let mut b = bench(pulses());
    b.circuit.options.reltol = FINE;
    // Where the pulse has a corner the current of its source jumps.
    let a = b.circuit.node("a");
    b.circuit.add(Device::new("c4", Kind::Capacitor, &[a, 0]).with("c", 1e-11)).unwrap();
    let mut whole = simulator(&b, &[]);
    let (expected, _) = written(&mut whole, &LONG);
    assert!(expected.windows(2).all(|w| w[0].time < w[1].time), "two rows at one time");
    assert_eq!((expected[0].time, expected.last().unwrap().time), (0.0, SPEC.stop));
    let (points, _) = transient(&mut simulator(&b, &[]), &LONG);
    let solved: Vec<&Row> = expected.iter().filter(|row| row.mark == Mark::Point).collect();
    assert_eq!(solved.len(), points.len());
    for ((t, x), row) in points.iter().zip(solved) {
        // The currents just after a corner may be those of another row.
        let volts = |x: &[f64]| x[1..5].to_vec();
        assert_eq!((row.time, volts(&row.x)), (*t, volts(x)));
    }
    // Three pulses have twelve corners.
    let count = |mark: Mark| expected.iter().filter(|row| row.mark == mark).count();
    assert!(count(Mark::After) >= 12 && count(Mark::Within) > 20, "{} and {} rows more", count(Mark::After), count(Mark::Within));
    for at in (0..whole.count.load(Relaxed)).step_by(3) {
        let (got, _) = written(&mut simulator(&b, &[at]), &LONG);
        same_rows(&expected, &got, &format!("stopped at evaluation {at}"));
    }
}

/// Equal but for rounding. A simulator keeps the order in which it eliminates
/// unknowns from one solution to the next, also from one that was stopped, so
/// the last digits of a solution may depend on what was solved before.
fn close(a: &[f64], b: &[f64], what: &str) {
    assert_eq!(a.len(), b.len(), "{what}");
    for (u, (v, w)) in a.iter().zip(b).enumerate() {
        assert!((v - w).abs() <= 1e-10 * v.abs().max(w.abs()) + 1e-15, "{what}: unknown {u}: {v:e} and {w:e}");
    }
}

/// An operating point and a sweep that are stopped and then run again, and
/// analyses that follow one that was given up.
#[test]
fn a_stopped_operating_point_or_sweep_leaves_nothing_behind() {
    // Inside the band of the switch, where the answer depends on what the
    // switch remembers.
    let b = bench(Source::dc(2.5));
    let mut whole = simulator(&b, &[]);
    let op = whole.sim.op().unwrap().to_vec();
    let evaluations = whole.count.load(Relaxed);
    assert!(evaluations > 3, "{evaluations} evaluations");
    for at in 0..evaluations {
        let mut r = simulator(&b, &[at]);
        match r.sim.op().map(<[f64]>::to_vec) {
            Err(e) => assert!(matches!(e, Error::Cancelled), "{e}"),
            // The solution is looked at once more after the last iteration.
            Ok(x) => assert!(at + 2 >= evaluations && x == op, "evaluation {at} of {evaluations}"),
        }
        r.cancel.reset();
        close(r.sim.op().unwrap(), &op, &format!("after a stop at evaluation {at}"));
    }
    // Up and down through the band of the switch: every point depends on those
    // before it.
    let up = Sweep { target: SweepTarget::Source(b.input), start: 0.0, stop: 4.0, step: 0.25 };
    let down = Sweep { target: SweepTarget::Source(b.input), start: 4.0, stop: 0.0, step: -0.25 };
    let sweep = |r: &mut Run| {
        let mut points = Vec::new();
        for s in [up, down] {
            r.sim.dc_sweep(&[s], |at, x| points.push([at, x].concat()))?;
        }
        Ok::<_, Error>(points.concat())
    };
    let mut whole = simulator(&b, &[]);
    let expected = sweep(&mut whole).unwrap();
    let evaluations = whole.count.load(Relaxed);
    assert!(evaluations > 34, "{evaluations} evaluations");
    // The switch closes on the way up and opens on the way down, at other values.
    let e = b.circuit.find_node("e").unwrap() as usize;
    let closed: Vec<bool> = expected.chunks(1 + op.len()).map(|p| p[1 + e] > 0.2).collect();
    let count = |part: &[bool]| part.iter().filter(|c| **c).count();
    assert!(closed.len() == 34 && count(&closed[..17]) < count(&closed[17..]), "{closed:?}");
    for at in 0..evaluations {
        let mut r = simulator(&b, &[at]);
        match sweep(&mut r) {
            Err(e) => assert!(matches!(e, Error::Cancelled), "{e}"),
            Ok(points) => assert!(at + 2 >= evaluations && points == expected, "evaluation {at} of {evaluations}"),
        }
        r.cancel.reset();
        close(&sweep(&mut r).unwrap(), &expected, &format!("the sweep after a stop at evaluation {at}"));
        // And the operating point after it is that of a new simulator.
        close(r.sim.op().unwrap(), &op, &format!("the operating point after a sweep stopped at evaluation {at}"));
    }
    // A transient analysis that is given up while its switch is closed, then
    // an operating point inside the band and the transient analysis again. The
    // simulator starts each of them from the solution it has, so the steps
    // need not be the same as in a new one. What the switch does must be.
    let b = bench(Source { dc: Some(2.5), ..pulses() });
    let fresh_op = simulator(&b, &[]).sim.op().unwrap().to_vec();
    let (expected, _) = transient(&mut simulator(&b, &[]), &SPEC);
    let e = b.circuit.find_node("e").unwrap() as usize;
    assert!(fresh_op[e] < 0.01, "the switch is closed at the operating point");
    let closes = |trace: &Trace| trace.iter().find(|p| p.1[e] > 0.2).unwrap().0;
    for stop_at in [400, 401, 402, 500] {
        let mut r = simulator(&b, &[stop_at]);
        r.sim.start_transient(&SPEC).unwrap();
        let stopped = loop {
            match r.sim.propose(SPEC.stop) {
                Ok(_) => r.sim.commit(false),
                Err(e) => break e,
            }
        };
        assert!(matches!(stopped, Error::Cancelled), "{stopped}");
        assert!(r.sim.committed()[e] > 0.2, "the switch is open at {:e} s", r.sim.time());
        r.cancel.reset();
        let what = format!("after a transient given up at evaluation {stop_at}");
        let x = r.sim.op().unwrap();
        assert!(x.iter().zip(&fresh_op).all(|(v, w)| (v - w).abs() < 1e-6), "{what}: {x:?}");
        let again = transient(&mut r, &SPEC).0;
        assert!((closes(&again) - closes(&expected)).abs() < 1e-11, "{what}: closes at {:e} s", closes(&again));
        let (last, end) = (again.last().unwrap(), expected.last().unwrap());
        assert!(last.1.iter().zip(&end.1).all(|(v, w)| (v - w).abs() < 1e-4), "{what}: ends at {:?}", last.1);
    }
}

/// A circuit without anything that stores charge, in which a state ceases to exist: a
/// negative conductance of 1 mS between two diodes, driven by a sine wave of 1 mA. At
/// the fold a diode carries 1 mS times the thermal voltage. And a switch that remembers
/// on another node without capacitance, thrown by a slow wave.
fn folds() -> Bench {
    let mut c = Circuit::new("folds");
    c.options.threads = 1;
    let [p, k, e, s] = ["p", "k", "e", "s"].map(|n| c.node(n));
    let mut params = Params::default();
    params.set("is", 1e-14);
    let diode = c.add_model(ModelCard { name: "dm".into(), kind: ModelKind::D, params });
    let mut params = Params::default();
    for (name, value) in [("vt", 1.5), ("vh", 0.4), ("ron", 10.0), ("roff", 1e7)] {
        params.set(name, value);
    }
    let switch = c.add_model(ModelCard { name: "sm".into(), kind: ModelKind::Sw, params });
    let sine = |offset, amplitude, freq| Source::wave(Wave::Sin { offset, amplitude, freq, delay: 0.0, damping: 0.0, phase: 0.0 });
    let input = c.add(Device::new("i1", Kind::ISource, &[0, p]).with_source(sine(0.0, 1e-3, 1e7))).unwrap();
    c.add(Device::new("g1", Kind::Vccs, &[p, 0, p, 0]).with("gain", -1e-3)).unwrap();
    c.add(Device::new("d1", Kind::Diode, &[p, 0]).with_model(diode)).unwrap();
    c.add(Device::new("d2", Kind::Diode, &[0, p]).with_model(diode)).unwrap();
    c.add(Device::new("v1", Kind::VSource, &[k, 0]).with_source(sine(1.5, 1.5, 5e6))).unwrap();
    c.add(Device::new("v2", Kind::VSource, &[s, 0]).with_source(Source::dc(1.0))).unwrap();
    c.add(Device::new("s1", Kind::Switch, &[s, e, k, 0]).with_model(switch)).unwrap();
    c.add(Device::new("r4", Kind::Resistor, &[e, 0]).with("r", 1e3)).unwrap();
    c.add(Device::new("trip", Kind::Diode, &[p, 0])).unwrap();
    Bench { circuit: c, input }
}

/// A jump is a point like any other: a stop on the way through it, a longer proposal
/// before it, and many short steps up to it change nothing.
#[test]
fn a_jump_leaves_no_trace_of_what_was_given_up() {
    let b = folds();
    let node = |name: &str| b.circuit.find_node(name).unwrap() as usize;
    let (p, e, k) = (node("p"), node("e"), node("k"));
    let mut whole = simulator(&b, &[]);
    let (expected, _) = transient(&mut whole, &SPEC);
    let (evaluations, jumps) = (whole.count.load(Relaxed), whole.sim.stats().jumps);
    for at in (0..evaluations).step_by(1 + evaluations / 300) {
        let mut r = simulator(&b, &[at]);
        same(&expected, &transient(&mut r, &SPEC).0, &format!("stopped at evaluation {at}"));
        assert_eq!(r.sim.stats().jumps, jumps);
        assert_eq!(r.sim.warnings(), whole.sim.warnings());
    }
    let steps = |far: bool, near: f64| {
        let mut r = simulator(&b, &[]);
        r.sim.start_transient(&SPEC).unwrap();
        let mut trace = Vec::new();
        while r.sim.time() < SPEC.stop {
            if far {
                r.sim.propose(SPEC.stop).unwrap();
            }
            let t = r.sim.propose((r.sim.time() + near).min(SPEC.stop)).unwrap();
            let x = r.sim.proposed().unwrap().1.to_vec();
            r.sim.commit(false);
            trace.push((t, x));
        }
        trace
    };
    let mut all = vec![expected.clone()];
    for near in [3e-10, 1e-11] {
        let plain = steps(false, near);
        same(&plain, &steps(true, near), &format!("steps of {near:e} s, with a longer proposal before each"));
        all.push(plain);
    }
    // Where the sine wave passes the current of the fold, a node jumps from one diode to the other.
    let vt = 1.380649e-23 * 300.15 / 1.602176634e-19;
    let at_fold = 1e-3 * (vt * (1e-3 * vt / 1e-14f64).ln() - vt);
    let first = (std::f64::consts::PI + (at_fold / 1e-3).asin()) / (2.0 * std::f64::consts::PI * 1e7);
    for trace in &all {
        let jump = trace.windows(2).filter(|w| w[0].1[p] > 0.5 && w[1].1[p] < -0.5).map(|w| w[1].0).collect::<Vec<_>>();
        assert_eq!(jump.len(), 4, "{jump:?}");
        for (n, t) in jump.iter().enumerate() {
            let right = first + n as f64 * 1e-7;
            assert!((t - right).abs() < 2e-10, "jump {n} at {t:e} s, not {right:e} s");
        }
        // The switch closes at 1.9 V and opens at 1.1 V.
        let turns = trace.windows(2).filter(|w| (w[0].1[e] > 0.5) != (w[1].1[e] > 0.5)).map(|w| (w[1].1[e], w[1].1[k]));
        let turns: Vec<_> = turns.collect();
        assert_eq!(turns.len(), 4, "{turns:?}");
        for (e, k) in turns {
            let right = if e > 0.5 { 1.9 } else { 1.1 };
            assert!((k - right).abs() < 5e-3, "the switch turns at {k} V, not {right} V");
        }
    }
}
