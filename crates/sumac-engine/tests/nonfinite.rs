/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Numbers that are not numbers. Whatever a device or a source hands over, the
//! simulator must neither abort nor return such a number: a step is repeated
//! with another length, or the analysis ends with an error that names the
//! place.

use sumac_circuit::{Circuit, Device, DeviceId, Kind, Source, Sweep, SweepScale, SweepTarget, Wave};
use sumac_device::{
    BuildError, DeviceBatch, DeviceBuilder, EvalCx, EvalFlags, EvalOut, NoiseSource, System, Topology, UnknownKind,
};
use sumac_engine::{Cancel, Error, Simulator, TranSpec};
use std::ops::Range;
use std::thread;
use std::time::Duration;

/// Which of a device's results goes wrong.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Output {
    Current,
    Charge,
    Conductance,
    Capacitance,
    Noise,
}
use Output::*;

/// When it does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum When {
    Always,
    /// From this time on.
    After(f64),
    /// Above this voltage.
    Above(f64),
}

/// 1 mS and 1 nF from its node to ground through an inner node, until it breaks.
#[derive(Clone, Copy, Debug)]
struct Faulty {
    output: Output,
    when: When,
    bad: f64,
    /// Whether it is the inner node that goes wrong.
    inside: bool,
}

struct Batch {
    topology: Topology,
    fault: Faulty,
}

const G: f64 = 1e-3;
const C: f64 = 1e-9;

impl DeviceBuilder for Faulty {
    fn claims(&self, c: &Circuit, dev: DeviceId) -> bool {
        c.devices[dev as usize].kind == Kind::Diode
    }
    fn build(&self, c: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        let mut index = Vec::new();
        for &dev in devs {
            let d = &c.devices[dev as usize];
            index.extend(&d.nodes);
            index.push(sys.add_unknown(format!("{}#inner", d.name), UnknownKind::Voltage));
        }
        let topology = Topology {
            devices: devs.to_vec(),
            n_local: 3,
            n_private: 1,
            index,
            jacobian: vec![(0, 0), (0, 2), (2, 0), (2, 2)],
            block: 1,
            n_limit: 0,
            n_memory: 0,
            cost_ns: 10.0,
        };
        sys.batches.push(Box::new(Batch { topology, fault: *self }));
        Ok(())
    }
}

impl Batch {
    fn broken(&self, v: f64, time: f64) -> bool {
        match self.fault.when {
            When::Always => true,
            When::After(t) => time > t,
            When::Above(limit) => v > limit,
        }
    }
}

impl DeviceBatch for Batch {
    fn topology(&self) -> &Topology {
        &self.topology
    }
    fn eval(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        for (slot, i) in blocks.enumerate() {
            let at = |k: usize| cx.x[self.topology.index[3 * i + k] as usize];
            let (v, inner) = (at(0), at(2));
            let row = if self.fault.inside { 2 } else { 0 };
            // The last instance is the faulty one.
            let broken = self.broken(v, cx.time) && i + 1 == self.topology.n_inst();
            let spoil = |output: Output, slice: &mut [f64], k: usize| {
                if broken && self.fault.output == output {
                    slice[k] = self.fault.bad;
                }
            };
            let i1 = 2.0 * G * (v - inner);
            let f = &mut out.f[3 * slot..][..3];
            f.copy_from_slice(&[i1, 0.0, 2.0 * G * inner - i1]);
            spoil(Current, f, row);
            if cx.derivatives {
                let j = &mut out.j[4 * slot..][..4];
                j.copy_from_slice(&[2.0 * G, -2.0 * G, -2.0 * G, 4.0 * G]);
                spoil(Conductance, j, if self.fault.inside { 3 } else { 0 });
            }
            if cx.charges {
                let q = &mut out.q[3 * slot..][..3];
                q.copy_from_slice(&[C * v, 0.0, 0.0]);
                spoil(Charge, q, row);
                if cx.derivatives {
                    let jc = &mut out.jc[4 * slot..][..4];
                    jc.copy_from_slice(&[C, 0.0, 0.0, 0.0]);
                    spoil(Capacitance, jc, if self.fault.inside { 3 } else { 0 });
                }
            }
        }
        EvalFlags::default()
    }
    fn noise(&self, cx: &EvalCx<'_>, i: usize, out: &mut Vec<NoiseSource>) {
        let v = cx.x[self.topology.index[3 * i] as usize];
        let bad = self.fault.output == Noise && self.broken(v, 0.0) && i + 1 == self.topology.n_inst();
        let white = if bad { self.fault.bad } else { 1e-23 };
        out.push(NoiseSource { from: 0, to: 1, white, flicker: 0.0, exponent: 1.0, label: "thermal" });
    }
}

struct Bench {
    circuit: Circuit,
    input: DeviceId,
    out: u32,
}

/// `source` feeds two of the devices through 1 kohm each; the second, `d2`, is
/// the faulty one.
fn bench(source: Source, threads: usize) -> Bench {
    let mut c = Circuit::new("faulty");
    c.options.threads = threads;
    let [a, good, out] = ["a", "good", "out"].map(|n| c.node(n));
    let input = c.add(Device::new("v1", Kind::VSource, &[a, 0]).with_source(source)).unwrap();
    c.add(Device::new("r1", Kind::Resistor, &[a, good]).with("r", 1e3)).unwrap();
    c.add(Device::new("r2", Kind::Resistor, &[a, out]).with("r", 1e3)).unwrap();
    c.add(Device::new("d1", Kind::Diode, &[good, 0])).unwrap();
    c.add(Device::new("d2", Kind::Diode, &[out, 0])).unwrap();
    Bench { circuit: c, input, out }
}

fn try_sim(b: &Bench, fault: Faulty) -> Result<Simulator, Error> {
    let mut builders = sumac_models::builders();
    builders.insert(0, Box::leak(Box::new(fault)));
    Simulator::new(b.circuit.clone(), &builders)
}
fn sim(b: &Bench, fault: Faulty) -> Simulator {
    try_sim(b, fault).unwrap()
}

fn rising() -> Source {
    let wave = Wave::Pwl { points: vec![(0.0, 0.0), (1e-5, 2.0)], delay: 0.0, repeat_from: None };
    Source { ac_mag: 1.0, ..Source::wave(wave) }
}

const SPEC: TranSpec = TranSpec { step: 1e-7, stop: 1e-5, max_step: Some(1e-6), uic: false };

fn finite(x: &[f64]) {
    assert!(x.iter().all(|v| v.is_finite()), "returned {x:?}");
}

/// Every analysis with every fault. What is broken for good must be reported,
/// with the name of the device or of a node next to it.
#[test]
fn a_device_that_returns_a_non_number_is_named() {
    for output in [Current, Charge, Conductance, Capacitance, Noise] {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for (inside, threads) in [(false, 1), (true, 1), (false, 3), (true, 3)] {
                let fault = Faulty { output, when: When::Always, bad, inside };
                let b = bench(Source { ac_mag: 1.0, ..Source::dc(1.0) }, threads);
                let sweep = Sweep { target: SweepTarget::Source(b.input), start: 0.0, stop: 1.0, step: 0.5 };
                let results = [
                    ("op", sim(&b, fault).op().map(finite), output == Current || output == Conductance),
                    ("dc", sim(&b, fault).dc_sweep(&[sweep], |_, x| finite(x)), output == Current || output == Conductance),
                    (
                        "ac",
                        sim(&b, fault).ac(SweepScale::Decade, 1, 1e3, 1e6, |_, x| {
                            x.iter().for_each(|v| finite(&[v.re, v.im]));
                        }),
                        // The charge itself does not matter to small signals.
                        output != Charge && output != Noise,
                    ),
                    (
                        "noise",
                        sim(&b, fault)
                            .noise((b.out, 0), b.input, SweepScale::Decade, 1, 1e3, 1e6, |p| finite(&[p.output, p.gain]))
                            .map(|r| finite(&[r.output, r.input])),
                        output != Charge,
                    ),
                    ("tran", sim(&b, fault).run_transient(&SPEC, |_, x| finite(x)), output != Noise),
                ];
                for (analysis, result, fails) in results {
                    match result {
                        Ok(()) => assert!(!fails, "{analysis} accepted {fault:?}"),
                        Err(e) => {
                            assert!(fails, "{analysis}, {fault:?}: {e}");
                            assert!(e.to_string().contains("invalid number"), "{analysis}, {fault:?}: {e}");
                            assert!(e.to_string().contains("d2"), "{analysis}, {fault:?}: {e}");
                        }
                    }
                }
            }
        }
    }
}

/// Broken from some moment on: what came before is delivered, and it is right.
#[test]
fn a_transient_keeps_what_it_had_when_a_device_breaks() {
    for output in [Current, Charge, Conductance, Capacitance] {
        for when in [When::After(4e-6), When::Above(0.4)] {
            for bad in [f64::NAN, f64::INFINITY] {
                let b = bench(rising(), 1);
                let mut last = (0.0, 0.0);
                let fault = Faulty { output, when, bad, inside: false };
                let result = sim(&b, fault).run_transient(&SPEC, |t, x| {
                    finite(x);
                    last = (t, x[b.out as usize]);
                });
                let slope = output == Conductance || output == Capacitance;
                let e = match result {
                    // Derivatives are only asked for where the old ones no longer
                    // do. The solution is proved without them.
                    Ok(()) if slope => {
                        assert!((last.1 - 1.0).abs() < 0.2, "{fault:?}: {last:?}");
                        continue;
                    }
                    other => other.expect_err("accepted a device that is broken"),
                };
                assert!(matches!(e, Error::StepTooSmall { .. }) && e.to_string().contains("d2 returned"), "{fault:?}: {e}");
                match when {
                    _ if slope => {}
                    When::After(t) => assert!(last.0 <= t && last.0 > 0.99 * t, "{fault:?}: stopped at {last:?}"),
                    _ => assert!(last.1 <= 0.4 && last.1 > 0.39, "{fault:?}: stopped at {last:?}"),
                }
            }
        }
    }
}

/// A device that cannot be evaluated a little above the solution only makes some
/// steps shorter.
#[test]
fn a_step_that_leaves_the_range_of_a_device_is_repeated() {
    let corner = Wave::Pwl { points: vec![(0.0, 0.0), (5e-6, 1.0), (1e-5, 0.0)], delay: 0.0, repeat_from: None };
    let b = bench(Source::wave(corner), 1);
    let highest = |fault| {
        let mut top = 0.0f64;
        let mut s = sim(&b, fault);
        s.run_transient(&SPEC, |_, x| top = top.max(x[b.out as usize])).map(|()| top)
    };
    let fault = Faulty { output: Current, when: When::Always, bad: 0.0, inside: false };
    let top = highest(Faulty { when: When::Above(9.0), ..fault }).unwrap();
    assert!(highest(Faulty { when: When::Above(top * (1.0 + 1e-3)), bad: f64::NAN, ..fault }).is_ok());
}

/// Sources and linear elements reach the end of the number range by themselves.
#[test]
fn an_overflow_ends_in_an_error() {
    let growing = Wave::Sin { offset: 0.0, amplitude: 1.0, freq: 1e6, delay: 0.0, damping: -1e8, phase: 0.0 };
    let huge = Wave::Pulse { v1: -1.7e308, v2: 1.7e308, delay: 1e-6, rise: 1e-6, fall: 1e-6, width: 1.0, period: 2.0, cycles: 0.0 };
    for (what, source, ohms) in [
        ("a sine that grows for ever", Source::wave(growing), 1e3),
        ("the largest pulse", Source::wave(huge), 1.0),
        ("a current beyond all numbers", Source { ac_mag: 1e308, ..Source::dc(1e308) }, 1e-3),
    ] {
        for capacitor in [false, true] {
            let mut c = Circuit::new(what);
            let (a, o) = (c.node("a"), c.node("o"));
            let input = c.add(Device::new("v1", Kind::VSource, &[a, 0]).with_source(source.clone())).unwrap();
            c.add(Device::new("r1", Kind::Resistor, &[a, o]).with("r", ohms)).unwrap();
            c.add(Device::new("r2", Kind::Resistor, &[o, 0]).with("r", ohms)).unwrap();
            if capacitor {
                c.add(Device::new("c1", Kind::Capacitor, &[o, 0]).with("c", 1e-9)).unwrap();
            }
            let sim = || Simulator::new(c.clone(), &sumac_models::builders()).unwrap();
            let all = |x: &[f64]| finite(x);
            // Right results are welcome, and every failure is one that says why.
            let errors = [
                sim().op().map(all).err(),
                sim().run_transient(&SPEC, |_, x| all(x)).err(),
                sim().ac(SweepScale::Linear, 2, 1e3, 1e9, |_, x| x.iter().for_each(|v| all(&[v.re, v.im]))).err(),
                sim().noise((o, 0), input, SweepScale::Linear, 2, 1e3, 1e9, |p| all(&[p.output])).err(),
            ];
            assert!(errors.iter().any(|e| e.is_some()), "{what}: nothing went wrong");
            for e in errors.iter().flatten() {
                let e = e.to_string();
                assert!(["(a)", "(o)", "(v1)"].iter().any(|n| e.contains(n)), "{what}: {e}");
            }
        }
    }
}

/// Starting values that no caller should give.
#[test]
fn initial_conditions_must_be_numbers() {
    let fault = Faulty { output: Current, when: When::Above(1e9), bad: 0.0, inside: false };
    for (node, v) in [(1, f64::NAN), (2, f64::INFINITY), (0, 1.0), (0, f64::NAN), (99, 1.0)] {
        for guess in [false, true] {
            let mut b = bench(rising(), 1);
            *(if guess { &mut b.circuit.nodesets } else { &mut b.circuit.ics }) = vec![(node, v)];
            let e = try_sim(&b, fault).err().expect("accepted");
            assert!(matches!(e, Error::Request(_)), "node {node}, {v}: {e}");
        }
    }
    // The same on elements, which only a start from initial conditions uses.
    for (kind, value) in [(Kind::Capacitor, "c"), (Kind::Inductor, "l")] {
        let mut b = bench(rising(), 1);
        b.circuit.add(Device::new("z1", kind, &[b.out, 0]).with(value, 1e-9).with("ic", f64::NAN)).unwrap();
        let e = sim(&b, fault).run_transient(&TranSpec { uic: true, ..SPEC }, |_, x| finite(x)).unwrap_err();
        assert!(matches!(e, Error::Request(_)), "{e}");
    }
}

/// Two sources that disagree, in every analysis.
#[test]
fn a_singular_matrix_is_an_error_in_every_analysis() {
    let mut c = Circuit::new("singular");
    let (a, o) = (c.node("a"), c.node("o"));
    let input = c.add(Device::new("v1", Kind::VSource, &[a, 0]).with_source(Source::dc(1.0))).unwrap();
    c.add(Device::new("v2", Kind::VSource, &[a, 0]).with_source(Source::dc(2.0))).unwrap();
    c.add(Device::new("r1", Kind::Resistor, &[a, o]).with("r", 1e3)).unwrap();
    c.add(Device::new("c1", Kind::Capacitor, &[o, 0]).with("c", 1e-9)).unwrap();
    let sim = || Simulator::new(c.clone(), &sumac_models::builders()).unwrap();
    for e in [
        sim().op().map(|_| ()),
        sim().run_transient(&SPEC, |_, _| ()),
        sim().run_transient(&TranSpec { uic: true, ..SPEC }, |_, _| ()),
        sim().ac(SweepScale::Linear, 2, 1e3, 1e9, |_, _| ()),
        sim().noise((o, 0), input, SweepScale::Linear, 2, 1e3, 1e9, |_| ()).map(|_| ()),
    ] {
        let e = e.unwrap_err().to_string();
        assert!(e.contains("(v1)") || e.contains("(v2)") || e.contains("(a)"), "{e}");
    }
}

/// A start from given values that numbers cannot settle: the state just after time 0 is
/// looked for before any step is proposed, and the search must end.
#[test]
fn a_start_that_never_settles_is_given_up() {
    let mut c = Circuit::new("huge");
    let (a, o) = (c.node("a"), c.node("o"));
    c.add(Device::new("v1", Kind::VSource, &[a, 0]).with_source(Source::dc(1.0))).unwrap();
    c.add(Device::new("r1", Kind::Resistor, &[a, o]).with("r", 1e3)).unwrap();
    c.add(Device::new("c1", Kind::Capacitor, &[o, 0]).with("c", 1e300)).unwrap();
    let mut s = Simulator::new(c, &sumac_models::builders()).unwrap();
    // A search that does not end fails this test instead of stopping all of them.
    let cancel = Cancel::new();
    s.set_cancel(cancel.clone());
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(20));
        cancel.request();
    });
    let e = s.start_transient(&TranSpec { step: 1e-9, stop: 1e-8, max_step: None, uic: true });
    assert!(matches!(e, Err(Error::StepTooSmall { .. })), "{e:?}");
}

/// A range of frequencies whose ends are further apart than numbers reach. The
/// count of its points must not come out as the largest count there is.
#[test]
fn a_frequency_range_beyond_all_numbers_is_refused() {
    for (scale, start, stop) in [
        (SweepScale::Decade, 1e-320, 1e6),
        (SweepScale::Octave, 1e-300, 1e9),
        (SweepScale::Decade, f64::MIN_POSITIVE, f64::MAX),
    ] {
        let e = sumac_engine::frequencies(scale, 2, start, stop);
        assert!(matches!(e, Err(Error::Request(_))), "{start:e} to {stop:e}: {:?}", e.map(|f| f.len()));
    }
    // The widest range that is left has all its points.
    let f = sumac_engine::frequencies(SweepScale::Decade, 2, 1e-300, 1e6).unwrap();
    assert_eq!(f.len(), 613);
    assert!(f[0] == 1e-300 && (f[612] / 1e6 - 1.0).abs() < 1e-12, "{:e} to {:e}", f[0], f[612]);
}

/// A stop time or a longest step so short that the shortest step, a small part
/// of them, is no number any more. Then no step could ever be too short.
#[test]
fn times_that_cannot_be_told_from_zero_are_refused() {
    for (step, stop, max_step) in
        [(1e-9, 1e-320, None), (1e-9, 2e-8, Some(1e-320)), (1e-320, 2e-8, None), (1e-9, 1e-311, None), (1e-9, 5e-324, None)]
    {
        let mut c = Circuit::new("short");
        let (a, o) = (c.node("a"), c.node("o"));
        c.add(Device::new("v1", Kind::VSource, &[a, 0]).with_source(rising())).unwrap();
        c.add(Device::new("r1", Kind::Resistor, &[a, o]).with("r", 1e3)).unwrap();
        c.add(Device::new("c1", Kind::Capacitor, &[o, 0]).with("c", 1e-12)).unwrap();
        let mut s = Simulator::new(c, &sumac_models::builders()).unwrap();
        // A search that does not end fails this test instead of stopping all of them.
        let cancel = Cancel::new();
        s.set_cancel(cancel.clone());
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(20));
            cancel.request();
        });
        let e = s.run_transient(&TranSpec { step, stop, max_step, uic: false }, |_, x| finite(x));
        assert!(matches!(e, Err(Error::Request(_))), "step {step:e}, stop {stop:e}, at most {max_step:?}: {e:?}");
    }
}
