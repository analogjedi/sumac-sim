/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Switches controlled by voltages and currents.

mod common;

use common::{assert_close, build, noise, raw, read, sums, sums_after, unknown, voltages, Sums};
use sumac_circuit::{Circuit, Device, Kind, ModelCard, ModelKind, Params};
use sumac_device::testing::{check_batch, check_bend, Checks};
use sumac_device::{lower, System};

const DECK: &str = include_str!("ngspice/switch.cir");
const GMIN: f64 = 1e-12;

fn waveform() -> raw::Plot {
    raw::read(include_bytes!("ngspice/switch.raw")).remove(0)
}

/// Ten switches along ngspice's own time steps: at each one, every switch must
/// be where ngspice has it, or the currents would not add up.
#[test]
fn remembers_like_ngspice() {
    let plot = waveform();
    let sys = build(&read(DECK, true));
    let mut before: Option<Sums> = None;
    // ngspice ignores `on` of current-controlled switches (9), and `off` if the
    // hysteresis is negative (6). Here they decide where the switch is at first,
    // if it starts inside the band, until the control has left the band once.
    let mut left_band = false;
    let mut changes = [0; 11];
    for k in 0..plot.len() {
        let x = voltages(&sys, &plot, k);
        let s = match &before {
            Some(before) => sums_after(&sys, &x, GMIN, before),
            None => sums(&sys, &x, GMIN),
        };
        left_band |= !(0.3..=0.7).contains(&x[unknown(&sys, "c") as usize]);
        for (n, changes) in changes.iter_mut().enumerate().skip(1) {
            let u = unknown(&sys, &format!("o{n}")) as usize;
            let closed = s.g[u][u] > 1e-2;
            if left_band || (n != 6 && n != 9) {
                assert_close(s.f[u], 0.0, 0.0, 1e-9, &format!("current at o{n} in row {k}"));
                assert_eq!(closed, x[u] > 0.5);
            } else {
                assert_eq!(closed, n == 9);
            }
            if let Some(before) = &before {
                *changes += (before.g[u][u] != s.g[u][u]) as i32;
            }
        }
        before = Some(s);
    }
    assert!(left_band && changes[1..].iter().all(|n| *n >= 9), "{changes:?}");
}

/// ngspice chooses its next step by the same rule where it has one. The first
/// switch has no hysteresis, so there it always has.
#[test]
fn steps_towards_a_threshold_like_ngspice() {
    let plot = waveform();
    let mut c = read(DECK, true);
    c.devices.retain(|d| d.name == "s1" || d.name.starts_with('v'));
    let sys = build(&c);
    let time = plot.real("time");
    let (mut limited, mut before) = (0, sums(&sys, &voltages(&sys, &plot, 0), GMIN));
    for k in 1..plot.len() - 1 {
        let (x, x_before) = (voltages(&sys, &plot, k), voltages(&sys, &plot, k - 1));
        let s = sums_after(&sys, &x, GMIN, &before);
        let dt = time[k] - time[k - 1];
        let limit = sys.batches[0].step_limit(&x, &x_before, dt, &s.batches[0].memory);
        let next = time[k + 1] - time[k];
        assert!(next <= limit * (1.0 + 1e-9), "row {k}: {next} exceeds {limit}");
        limited += (next > limit * (1.0 - 1e-9)) as i32;
        before = s;
    }
    assert!(limited >= 10, "{limited}");
}

/// A switch between `a` and ground, controlled by `c`, with a hysteresis.
fn single(vh: f64, on: Option<f64>) -> System {
    let mut c = Circuit::new("");
    let params: Params = [("vt", 0.5), ("vh", vh), ("ron", 2.0)].into_iter().collect();
    let model = c.add_model(ModelCard { name: "x".into(), kind: ModelKind::Sw, params });
    let nodes = [c.node("a"), 0, c.node("c"), 0];
    let mut d = Device::new("s1", Kind::Switch, &nodes).with_model(model);
    if let Some(on) = on {
        d.params.set("on", on);
    }
    c.add(d).unwrap();
    c.options.gmin = 1e-9;
    build(&c)
}

/// Conductance at the end of a sequence of accepted values of the control.
fn after(sys: &System, controls: &[f64]) -> f64 {
    let mut s = sums(sys, &[0.0, 1.0, controls[0]], GMIN);
    for c in &controls[1..] {
        s = sums_after(sys, &[0.0, 1.0, *c], GMIN, &s);
    }
    s.f[1]
}

#[test]
fn hysteresis() {
    let (open, closed) = (1e-9, 0.5);
    let keeps = single(0.2, None);
    let toggles = single(-0.2, None);
    let plain = single(0.0, None);
    for (sys, controls, want) in [
        (&keeps, &[0.5][..], open),
        (&keeps, &[0.71], closed),
        (&keeps, &[0.71, 0.31], closed),
        (&keeps, &[0.71, 0.31, 0.29], open),
        (&keeps, &[0.71, 0.29, 0.69, 0.5], open),
        (&toggles, &[0.5], closed),
        (&toggles, &[0.2, 0.31], closed),
        (&toggles, &[0.2, 0.31, 0.69], closed),
        (&toggles, &[0.8, 0.69], open),
        (&toggles, &[0.8, 0.69, 0.31], open),
        (&toggles, &[0.8, 0.69, 0.71], closed),
        (&toggles, &[0.2, 0.31, 0.29], open),
        (&plain, &[0.5], closed),
        (&plain, &[0.49], open),
        (&plain, &[0.51, 0.5], open),
        (&single(0.2, Some(1.0)), &[0.5], closed),
        (&single(0.2, Some(1.0)), &[0.2, 0.5], open),
        (&single(-0.2, Some(1.0)), &[0.5], closed),
        (&single(-0.2, Some(0.0)), &[0.5], open),
    ] {
        assert_eq!(after(sys, controls), want, "{controls:?}");
    }
}

/// Longest step for a control that went from `controls[n-2]` to `controls[n-1]`
/// in a second.
fn limit(sys: &System, controls: &[f64]) -> f64 {
    let mut s = sums(sys, &[0.0, 1.0, controls[0]], GMIN);
    for c in &controls[1..] {
        s = sums_after(sys, &[0.0, 1.0, *c], GMIN, &s);
    }
    let [.., before, now] = *controls else { unreachable!() };
    sys.batches[0].step_limit(&[0.0, 1.0, now], &[0.0, 1.0, before], 1.0, &s.batches[0].memory)
}

/// Every threshold at which the switch is about to change limits the step, and
/// no other one does.
#[test]
fn step_limit_sees_every_threshold() {
    let keeps = single(0.2, None);
    let toggles = single(-0.2, None);
    let step = |distance: f64, rate: f64| (0.75 * distance + 0.05) / rate;
    for (sys, controls, want) in [
        (&keeps, &[0.0, 0.1][..], step(0.6, 0.1)),
        (&keeps, &[0.0, 0.5, 0.6], step(0.1, 0.1)),
        (&keeps, &[0.0, 0.5, 0.4], f64::INFINITY),
        (&keeps, &[1.0, 0.9], step(0.6, 0.1)),
        (&keeps, &[1.0, 0.5, 0.4], step(0.1, 0.1)),
        (&keeps, &[1.0, 0.5, 0.6], f64::INFINITY),
        (&toggles, &[0.0, 0.1], step(0.2, 0.1)),
        (&toggles, &[0.0, 0.4, 0.5], f64::INFINITY),
        (&toggles, &[0.0, 0.5, 0.4], step(0.1, 0.1)),
        (&toggles, &[1.0, 0.9], step(0.2, 0.1)),
        (&toggles, &[1.0, 0.5, 0.6], step(0.1, 0.1)),
        (&toggles, &[1.0, 0.6, 0.5], f64::INFINITY),
        (&toggles, &[0.1, 0.1], f64::INFINITY),
    ] {
        let got = limit(sys, controls);
        assert!(got == want || (got / want - 1.0).abs() < 1e-12, "{controls:?}: {got} instead of {want}");
    }
}

/// Steps chosen by the rule must not jump over a pulse of the control, however
/// long the engine would like them to be.
#[test]
fn does_not_step_over_a_pulse() {
    let sys = single(0.0, None);
    // Rises above the threshold for 2 % of the time.
    let control = |t: f64| 0.5 * (1.0 - (t - 1.0).abs()) + 0.01;
    let (mut t, mut dt, mut seen) = (0.0, 0.01, 0);
    let mut s = sums(&sys, &[0.0, 1.0, control(0.0)], GMIN);
    while t < 2.0 {
        let next = t + dt;
        s = sums_after(&sys, &[0.0, 1.0, control(next)], GMIN, &s);
        seen += (s.f[1] > 0.1) as i32;
        let x = |t: f64| [0.0, 1.0, control(t)];
        dt = (2.0 * dt).min(sys.batches[0].step_limit(&x(next), &x(t), dt, &s.batches[0].memory));
        t = next;
    }
    assert!(seen > 0);
}

#[test]
fn passes_the_checks_every_model_must_pass() {
    let mut c = read(DECK, true);
    for d in c.devices.iter_mut().filter(|d| d.kind == Kind::Switch) {
        d.params.set("m", 2.0);
    }
    let sys = build(&c);
    let mut seed = 1;
    for _ in 0..200 {
        let x: Vec<f64> =
            (0..sys.len()).map(|u| if u == 0 { 0.0 } else { common::scatter(&mut seed, -2.0, 2.0) }).collect();
        // The control must not cross a threshold within a difference quotient.
        let c = x[unknown(&sys, "c") as usize];
        if [0.3, 0.5, 0.7].iter().all(|t| (c - t).abs() > 1e-3) {
            for b in &sys.batches {
                check_batch(b.as_ref(), &x, 1e-12, &Checks::default()).unwrap();
                check_bend(b.as_ref(), &x, 1e-12).unwrap();
            }
        }
    }
}

#[test]
fn makes_the_noise_of_its_resistance() {
    let mut c =
        read("\n.model x sw vt=0.5 ron=1e3 roff=1e5\ns1 a 0 c 0 x m=2\nva a 0 dc 0\nvc c 0 dc 1\n.control\n", true);
    c.devices.retain(|d| d.name != "va");
    c.options.temp = 27.0;
    let sys = build(&c);
    let a = unknown(&sys, "a");
    for (control, resistance) in [(1.0, 500.0f64), (0.0, 5e4)] {
        let mut x = vec![0.0; sys.len()];
        x[unknown(&sys, "c") as usize] = control;
        let s = sums(&sys, &x, GMIN);
        let four_kt = 4.0 * 1.38064852e-23 * 300.15;
        assert_close(noise(&sys, &s, &x, GMIN, 1e3, a), (four_kt * resistance).sqrt(), 1e-12, 0.0, "noise");
    }
}

#[test]
fn problems_are_named() {
    let refused = |edit: &dyn Fn(&mut Circuit)| {
        let mut c = read(DECK, true);
        edit(&mut c);
        lower(&c, &sumac_models::builders()).err().expect("should be refused").to_string()
    };
    let named = |c: &mut Circuit, name: &str| c.find_device(name).unwrap() as usize;
    assert_eq!(refused(&|c| c.models[0].params.set("von", 1.0)), "s1: model 'plain' has an unknown parameter 'von'");
    assert!(refused(&|c| c.models[0].params.set("ron", 0.0)).contains("ron of model 'plain' is 0"));
    assert!(refused(&|c| c.models[0].params.set("roff", -1.0)).contains("roff of model 'plain' is -1"));
    assert!(refused(&|c| {
        let s = named(c, "s1");
        c.devices[s].model = Some(3);
    })
    .contains("not a voltage-controlled switch model"));
    assert!(refused(&|c| {
        let (w, r) = (named(c, "w7"), named(c, "r1"));
        c.devices[w].controls = vec![r as u32];
    })
    .contains("w7: depends on the current through 'r1', which is neither a voltage source nor an inductor"));
    assert!(refused(&|c| {
        let w = named(c, "w7");
        c.devices[w].controls.clear();
    })
    .contains("controlling source"));
    assert!(refused(&|c| {
        let s = named(c, "s1");
        c.devices[s].params.set("area", 1.0);
    })
    .contains("unknown parameter 'area'"));
}

/// The smooth switches, beside one with a threshold in the same circuit: what every device must
/// keep to, the derivatives above all, on both sides of the limits and between them.
#[test]
fn smooth_switches_meet_the_contract_of_a_device() {
    let sys = build(&read(
        "\n.model v vswitch von=0.6 voff=0.2 ron=20 roff=1e5\n.model w vswitch von=-0.3 voff=0.9 ron=1e3 roff=10\n\
         .model i iswitch ion=0.004 ioff=-0.002 ron=50 roff=1e6\n.model t sw vt=0.5 ron=1 roff=1e4\n\
         vc c 0 dc 0\ns1 a b c d v m=3\ns2 b 0 a c w\nw1 a d vc i m=0.5\ns3 b d c 0 t\n.control\n",
        true,
    ));
    let mut seed = 7u64;
    let mut random = || {
        seed = seed.wrapping_mul(0x5851f42d4c957f2d).wrapping_add(0x14057b7ef767814f);
        (seed >> 33) as f64 / (1u64 << 31) as f64 - 0.5
    };
    for _ in 0..200 {
        let mut x = vec![0.0; sys.len()];
        for name in ["a", "b", "c", "d"] {
            x[unknown(&sys, name) as usize] = 2.0 * random();
        }
        let current = (0..sys.len()).find(|&u| sys.kind(u as u32) == sumac_device::UnknownKind::Current).unwrap();
        x[current] = 0.02 * random();
        for b in &sys.batches {
            check_batch(b.as_ref(), &x, 1e-12, &Checks::default()).unwrap();
            check_bend(b.as_ref(), &x, 1e-12).unwrap();
        }
    }
}
