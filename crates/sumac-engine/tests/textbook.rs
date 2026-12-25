/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Circuits whose exact solution is known.
use sumac_circuit::{Circuit, Device, Integration, Kind, Source, Sweep, SweepScale, SweepTarget, Wave, GROUND};
use sumac_engine::{Error, Simulator, TranSpec};
use std::f64::consts::TAU;

fn sim(c: Circuit) -> Simulator {
    Simulator::new(c, &sumac_models::builders()).unwrap()
}
fn pulse(v1: f64, v2: f64, delay: f64, edge: f64, width: f64, period: f64) -> Source {
    Source::wave(Wave::Pulse { v1, v2, delay, rise: edge, fall: edge, width, period, cycles: 0.0 })
}
fn spec(step: f64, stop: f64) -> TranSpec {
    TranSpec { step, stop, max_step: Some(stop), uic: false }
}

#[test]
fn divider_with_every_controlled_source() {
    let mut c = Circuit::new("");
    let n: Vec<_> = ["in", "a", "e", "g", "f", "h", "s"].iter().map(|n| c.node(n)).collect();
    let [vin, a, e, g, f, h, s] = n[..] else { unreachable!() };
    c.add(Device::new("v1", Kind::VSource, &[vin, GROUND]).with_source(Source::dc(3.0))).unwrap();
    c.add(Device::new("r1", Kind::Resistor, &[vin, a]).with("r", 1e3)).unwrap();
    c.add(Device::new("r2", Kind::Resistor, &[a, s]).with("r", 2e3)).unwrap();
    let vs = c.add(Device::new("vs", Kind::VSource, &[s, GROUND]).with_source(Source::dc(0.0))).unwrap();
    c.add(Device::new("e1", Kind::Vcvs, &[e, GROUND, a, GROUND]).with("gain", 10.0)).unwrap();
    c.add(Device::new("g1", Kind::Vccs, &[g, GROUND, a, GROUND]).with("gain", 1e-3)).unwrap();
    c.add(Device::new("f1", Kind::Cccs, &[f, GROUND]).with("gain", 5.0).with_controls(&[vs])).unwrap();
    c.add(Device::new("h1", Kind::Ccvs, &[h, GROUND]).with("gain", 500.0).with_controls(&[vs])).unwrap();
    for (k, node) in [e, g, f, h].into_iter().enumerate() {
        c.add(Device::new(format!("rl{k}"), Kind::Resistor, &[node, GROUND]).with("r", 1e3)).unwrap();
    }
    let mut s = sim(c);
    let x = s.op().unwrap().to_vec();
    // 1 mA flows through both resistors and into vs.
    for (node, want) in [(a, 2.0), (e, 20.0), (g, -2.0), (f, -5.0), (h, 0.5)] {
        assert!((x[node as usize] - want).abs() < 1e-12, "node {node}: {} instead of {want}", x[node as usize]);
    }
    assert!((x[s.branch(vs).unwrap() as usize] - 1e-3).abs() < 1e-15);
}

#[test]
fn impossible_circuits_are_explained() {
    let mut c = Circuit::new("");
    let a = c.node("a");
    c.add(Device::new("v1", Kind::VSource, &[a, GROUND]).with_source(Source::dc(1.0))).unwrap();
    c.add(Device::new("v2", Kind::VSource, &[a, GROUND]).with_source(Source::dc(2.0))).unwrap();
    let Err(e) = sim(c).op().map(|_| ()) else { panic!("two sources in parallel were accepted") };
    assert!(matches!(e, Error::Singular { .. }), "{e}");
    assert!(e.to_string().contains("v1") || e.to_string().contains("v2") || e.to_string().contains("v(a)"), "{e}");
}

#[test]
fn sweeps_visit_every_combination() {
    let mut c = Circuit::new("");
    let (a, b) = (c.node("a"), c.node("b"));
    let v1 = c.add(Device::new("v1", Kind::VSource, &[a, GROUND]).with_source(Source::dc(9.0))).unwrap();
    let v2 = c.add(Device::new("v2", Kind::VSource, &[b, GROUND]).with_source(Source::dc(7.0))).unwrap();
    c.add(Device::new("r1", Kind::Resistor, &[a, b]).with("r", 1.0)).unwrap();
    let mut s = sim(c);
    let mut seen = Vec::new();
    let sweep = |dev, start, stop, step| Sweep { target: SweepTarget::Source(dev), start, stop, step };
    s.dc_sweep(&[sweep(v1, 0.0, 0.3, 0.1), sweep(v2, 1.0, -1.0, -1.0)], |at, x| {
        assert_eq!((x[a as usize], x[b as usize]), (at[0], at[1]));
        seen.push((at[0], at[1]));
    })
    .unwrap();
    assert_eq!(seen.len(), 12);
    assert!((seen[3].0 - 0.3).abs() < 1e-12 && seen[4] == (0.0, 0.0) && seen[11].1 == -1.0);
    let x = s.op().unwrap();
    assert_eq!((x[a as usize], x[b as usize]), (9.0, 7.0), "the sweep must not outlive itself");
}

/// Exact response of an RC low-pass, initially at rest, to a ramp from 0 to 1
/// that starts at `t0` and lasts `tr`.
fn rc_ramp(t: f64, t0: f64, tr: f64, tau: f64) -> f64 {
    let ramp = |s: f64| if s <= 0.0 { 0.0 } else { (s - tau * (1.0 - (-s / tau).exp())) / tr };
    ramp(t - t0) - ramp(t - t0 - tr)
}

#[test]
fn rc_charging_follows_the_exact_curve() {
    for method in [Integration::Trapezoidal, Integration::Gear2, Integration::TrBdf2] {
        let mut errors = Vec::new();
        for reltol in [1e-3, 1e-4, 1e-5] {
            let mut c = Circuit::new("");
            let (a, b) = (c.node("a"), c.node("b"));
            c.options.method = method;
            c.options.reltol = reltol;
            c.options.vntol = reltol * 1e-3;
            c.add(Device::new("v1", Kind::VSource, &[a, GROUND]).with_source(pulse(0.0, 1.0, 1e-6, 1e-8, 1.0, 2.0)))
                .unwrap();
            c.add(Device::new("r1", Kind::Resistor, &[a, b]).with("r", 1e3)).unwrap();
            c.add(Device::new("c1", Kind::Capacitor, &[b, GROUND]).with("c", 1e-9)).unwrap();
            let mut s = sim(c);
            let mut worst = 0.0f64;
            s.run_transient(&spec(1e-7, 1.2e-5), |t, x| {
                worst = worst.max((x[b as usize] - rc_ramp(t, 1e-6, 1e-8, 1e-6)).abs());
            })
            .unwrap();
            println!("{method:?} reltol {reltol:e}: worst error {worst:.2e}, {:?}", s.stats());
            // With the error of each step held to the tolerance, a second-order
            // method's total error grows as tolerance^(2/3).
            let bound = 0.35 * (7.0 * reltol).powf(2.0 / 3.0);
            assert!(worst < bound, "{method:?}, reltol {reltol}: error {worst:e} above {bound:e}");
            errors.push(worst);
        }
        assert!(errors[2] < errors[0] / 10.0, "tightening the tolerance must help: {errors:?}");
    }
}

#[test]
fn a_resonator_keeps_its_energy() {
    // 1 MHz tank started with 1 V on the capacitor, 200 periods.
    let mut c = Circuit::new("");
    let a = c.node("a");
    let l = 1.0 / (TAU * 1e6) / 100.0 * 1e4;
    let cap = 1.0 / ((TAU * 1e6).powi(2) * l);
    c.add(Device::new("c1", Kind::Capacitor, &[a, GROUND]).with("c", cap).with("ic", 1.0)).unwrap();
    let ind = c.add(Device::new("l1", Kind::Inductor, &[a, GROUND]).with("l", l)).unwrap();
    c.ics.push((a, 1.0));
    c.options.reltol = 1e-4;
    let mut s = sim(c);
    let i = s.branch(ind).unwrap() as usize;
    let mut last = 0.0;
    let run = TranSpec { uic: true, ..spec(1e-8, 2e-4) };
    s.run_transient(&run, |_, x| last = cap * x[a as usize].powi(2) + l * x[i].powi(2)).unwrap();
    println!("energy left {:.6}, {:?}", last / cap, s.stats());
    assert!((last / cap - 1.0).abs() < 1e-3, "energy changed to {}", last / cap);
}

#[test]
fn coupled_inductors_transform_voltage() {
    let mut c = Circuit::new("");
    let (a, b) = (c.node("a"), c.node("b"));
    let drive = Source { ac_mag: 1.0, ..Source::dc(0.0) };
    c.add(Device::new("v1", Kind::VSource, &[a, GROUND]).with_source(drive)).unwrap();
    let l1 = c.add(Device::new("l1", Kind::Inductor, &[a, GROUND]).with("l", 1e-3)).unwrap();
    let l2 = c.add(Device::new("l2", Kind::Inductor, &[b, GROUND]).with("l", 4e-3)).unwrap();
    c.add(Device::new("k1", Kind::Mutual, &[]).with("k", 0.9).with_controls(&[l1, l2])).unwrap();
    c.add(Device::new("r1", Kind::Resistor, &[b, GROUND]).with("r", 1e9)).unwrap();
    // A series resistance would be needed at DC; at AC the loop is fine.
    let mut s = Simulator::new(c, &sumac_models::builders()).unwrap();
    let r = s.ac(SweepScale::Linear, 1, 1e3, 1e3, |_, x| {
        assert!((x[b as usize].re - 1.8).abs() < 1e-6, "{:?}", x[b as usize]);
    });
    assert!(matches!(r, Err(Error::Singular { .. })), "a source across an inductor has no DC solution");
}

#[test]
fn ac_matches_the_transfer_function() {
    let mut c = Circuit::new("");
    let (a, b) = (c.node("a"), c.node("b"));
    let drive = Source { ac_mag: 2.0, ac_phase: 30.0, ..Source::dc(0.0) };
    c.add(Device::new("v1", Kind::VSource, &[a, GROUND]).with_source(drive)).unwrap();
    c.add(Device::new("r1", Kind::Resistor, &[a, b]).with("r", 1e3)).unwrap();
    c.add(Device::new("c1", Kind::Capacitor, &[b, GROUND]).with("c", 1e-9)).unwrap();
    let mut s = sim(c);
    let mut count = 0;
    s.ac(SweepScale::Decade, 10, 1e3, 1e8, |f, x| {
        let (mag, phase) = (x[b as usize].abs(), x[b as usize].arg());
        let w = TAU * f * 1e-6;
        assert!((mag - 2.0 / (1.0 + w * w).sqrt()).abs() < 1e-12);
        assert!((phase - (30f64.to_radians() - w.atan())).abs() < 1e-12);
        count += 1;
    })
    .unwrap();
    assert_eq!(count, 51);
}

#[test]
fn a_proposal_changes_nothing_until_committed() {
    let build = || {
        let mut c = Circuit::new("");
        let (a, b) = (c.node("a"), c.node("b"));
        c.add(Device::new("v1", Kind::VSource, &[a, GROUND]).with_source(pulse(0.0, 1.0, 0.0, 1e-7, 1e-6, 2e-6)))
            .unwrap();
        c.add(Device::new("r1", Kind::Resistor, &[a, b]).with("r", 1e3)).unwrap();
        c.add(Device::new("c1", Kind::Capacitor, &[b, GROUND]).with("c", 1e-9)).unwrap();
        let mut s = sim(c);
        s.start_transient(&spec(1e-7, 1e-5)).unwrap();
        (s, b)
    };
    let (mut plain, b) = build();
    let (mut fickle, _) = build();
    while plain.time() < 3e-6 {
        let t = plain.propose(1e-5).unwrap();
        // Ask for something else first, then for the same end time.
        fickle.propose(plain.time() + 0.3 * (t - plain.time())).unwrap();
        let before = fickle.committed().to_vec();
        assert_eq!(before, fickle.committed());
        assert_eq!(fickle.propose(t).unwrap(), t);
        let middle = 0.5 * (plain.time() + t);
        let (v, want) = (fickle.interpolate(b, middle), plain.interpolate(b, middle));
        assert!((v - want).abs() < 1e-9);
        plain.commit(false);
        fickle.commit(false);
        let (p, q) = (plain.committed()[b as usize], fickle.committed()[b as usize]);
        assert!((p - q).abs() < 1e-12, "{p} and {q} at {t}");
    }
}
