/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Resistors, capacitors and the other linear elements.

mod common;

use common::{assert_close, build, raw, sums, system, unknown};
use sumac_circuit::{Circuit, Device, Kind, ModelCard, ModelKind, Source, Wave};
use sumac_device::lower;
use std::f64::consts::TAU;

const DECK: &str = include_str!("ngspice/passive.cir");

#[test]
fn values_noise_and_ac_equal_ngspice() {
    let plots = raw::read(include_bytes!("ngspice/passive.raw"));
    assert_eq!(plots.len(), 9);
    for (three, temp) in plots.chunks(3).zip([-40.0, 27.0, 125.0]) {
        let [op, ac, noise] = three else { unreachable!() };
        let sys = system(DECK, temp);
        let mut x = vec![1.0; sys.len()];
        x[0] = 0.0;
        let s = sums(&sys, &x, 0.0);
        let mut small = s.g.clone();
        for e in &sys.ac_stamps {
            small[e.row as usize][e.col as usize] += e.g;
        }
        for k in 1..=17 {
            let what = format!("element at n{k}, {temp} C");
            let u = unknown(&sys, &format!("n{k}")) as usize;
            let current = -op.real(&format!("i(v{k})"))[0];
            assert_close(s.f[u], current, 1e-12, 1e-24, &what);
            let g = -ac.real(&format!("i(v{k})"))[0];
            assert_close(small[u][u], g, 1e-12, 1e-24, &what);
            let c = -ac.imaginary(&format!("i(v{k})"))[0] / (TAU * 1e6);
            assert_close(s.c[u][u], c, 1e-12, 1e-30, &what);
        }

        // r11 loaded with a quiet 1 kohm resistor.
        let n21 = unknown(&sys, "n21") as usize;
        x[n21] = op.real("v(n21)")[0];
        let source = sys.noise.iter().find(|s| s.from as usize == n21).unwrap();
        for (f, seen) in noise.real("frequency").into_iter().zip(noise.real("onoise_spectrum")) {
            let voltage = source.density(&x, f).sqrt() / small[n21][n21];
            assert_close(voltage, seen, 1e-12, 0.0, &format!("noise at {f} Hz, {temp} C"));
        }
    }
}

fn resistor(name: &str, c: &mut Circuit, ohms: f64) -> Device {
    let nodes = [c.node("a"), c.node("b")];
    Device::new(name, Kind::Resistor, &nodes).with("r", ohms)
}

/// Nothing is lost next to a very small resistance, not even at zero ohms.
#[test]
fn shorts_have_a_current_of_their_own() {
    for ohms in [0.0, 1e-9, 1e-4] {
        let mut c = Circuit::new("");
        let r = resistor("r1", &mut c, ohms).with("m", 2.0);
        c.add(r).unwrap();
        let sys = build(&c);
        let i = unknown(&sys, "r1#branch") as usize;
        let mut x = vec![0.0; sys.len()];
        (x[1], x[2], x[i]) = (0.3, 0.1, 4e-6);
        let s = sums(&sys, &x, 0.0);
        assert_eq!((s.f[1], s.f[2]), (4e-6, -4e-6));
        assert_close(s.f[i], 0.2 - 4e-6 * ohms / 2.0, 1e-15, 0.0, "branch equation");
        // Never exactly zero: otherwise a loop of shorts could not be solved.
        assert!(s.g[i][i] < 0.0 && s.g[i][i] >= -1.0001 * (ohms / 2.0).max(1e-12));
    }
    // A small-signal value may be stiff when the other is not.
    let mut c = Circuit::new("");
    let r = resistor("r1", &mut c, 100.0).with("ac", 1e-6);
    c.add(r).unwrap();
    let sys = build(&c);
    let i = unknown(&sys, "r1#branch");
    // Added in their order to the other value, the changes for small signals
    // leave the small one exactly. One change of 100 - 1e-6 would not: that
    // difference has the digits of 100 only.
    let at = |e: &&sumac_device::Stamp| (e.row, e.col) == (i, i);
    assert!(sys.ac_stamps.iter().all(|e| at(&e)));
    let dc: f64 = sys.stamps.iter().filter(at).map(|e| e.g).sum();
    assert_eq!(dc, -100.0);
    assert_eq!(sys.ac_stamps.iter().fold(dc, |sum, e| sum + e.g), -1e-6);
}

#[test]
fn zero_copies_are_no_element() {
    let mut c = Circuit::new("");
    let r = resistor("r1", &mut c, 100.0).with("m", 0.0);
    c.add(r).unwrap();
    let sys = build(&c);
    assert!(sys.stamps.is_empty() && sys.noise.is_empty());
}

#[test]
fn quiet_resistors_make_no_noise() {
    let mut c = Circuit::new("");
    let r = resistor("r1", &mut c, 100.0).with("noisy", 0.0);
    c.add(r).unwrap();
    assert!(build(&c).noise.is_empty());
}

/// A size counts for flicker noise only. ngspice 47 has no number for the noise here.
#[test]
fn a_size_of_zero_does_not_spoil_thermal_noise() {
    let mut c = Circuit::new("");
    let r = resistor("r1", &mut c, 100.0).with("l", 0.0).with("w", 0.0);
    c.add(r).unwrap();
    let noise = build(&c).noise;
    assert!(noise.len() == 1 && noise[0].white > 0.0 && noise[0].flicker == 0.0);
}

/// `noise` on a model card says whether its resistors have thermal and flicker
/// noise, unless one of them says otherwise. So it is in ngspice 47 for all six.
#[test]
fn the_model_says_whether_there_is_noise() {
    for (model, device, expected) in [
        (Some(1.0), None, true),
        (Some(0.0), None, false),
        (Some(0.0), Some(1.0), true),
        (Some(1.0), Some(0.0), false),
        (None, None, true),
        (None, Some(0.0), false),
    ] {
        for spelling in ["noise", "noisy"] {
            let mut c = Circuit::new("");
            let mut r = resistor("r1", &mut c, 100.0);
            let params: Vec<(&str, f64)> = [("kf", 1e-20)].into_iter().chain(model.map(|v| (spelling, v))).collect();
            let card = ModelCard { name: "x".into(), kind: ModelKind::R, params: params.into_iter().collect() };
            r = r.with_model(c.add_model(card));
            if let Some(v) = device {
                r = r.with("noisy", v);
            }
            c.add(r).unwrap();
            let noise = build(&c).noise;
            assert_eq!(!noise.is_empty(), expected, "model {spelling}={model:?}, device {device:?}");
            assert!(noise.iter().all(|n| n.white > 0.0 && n.flicker == 1e-20));
        }
    }
}

#[test]
fn mistakes_name_the_culprit() {
    let card =
        |kind, params: &[(&str, f64)]| ModelCard { name: "x".into(), kind, params: params.iter().copied().collect() };
    let on = |kind| Device::new("e1", kind, &[1, 0]);
    let of = |d: Device, model: Option<ModelCard>| {
        let mut c = Circuit::new("");
        c.node("a");
        let d = match model {
            Some(m) => {
                let m = c.add_model(m);
                d.with_model(m)
            }
            None => d,
        };
        c.add(d).unwrap();
        lower(&c, &sumac_models::builders()).err().map(|e| e.to_string())
    };
    use Kind::*;
    let r = |p: &[(&str, f64)]| Some(card(ModelKind::R, p));
    let k = |p: &[(&str, f64)]| Some(card(ModelKind::C, p));
    let pulse =
        |period| Wave::Pulse { v1: 0.0, v2: 1.0, delay: 0.0, rise: 1.0, fall: 1.0, width: 1.0, period, cycles: 0.0 };
    for (device, model, message) in [
        (on(Resistor), None, "e1: needs a value for 'r'"),
        (on(Resistor).with("r", f64::NAN), None, "e1: the resistance is NaN"),
        (on(Resistor).with("r", 1.0).with("x", 1.0), None, "e1: unknown parameter 'x'"),
        (on(Resistor).with("r", 1.0).with("m", -1.0), None, "e1: the multiplier m is -1"),
        (on(Resistor).with("r", 1.0).with("temp", -300.0), None, "e1: the temperature is -300 Celsius"),
        (on(Resistor), r(&[("tc1", 1.0)]), "e1: has no value, and model 'x' has neither 'rsh' nor 'r'"),
        (on(Resistor), r(&[("bogus", 1.0)]), "e1: model 'x' has an unknown parameter 'bogus'"),
        (on(Resistor), r(&[("sw_et", 1.0)]), "e1: parameter 'sw_et' of model 'x': self-heating is not supported"),
        (on(Resistor), r(&[("rsh", f64::INFINITY)]), "e1: parameter 'rsh' of model 'x' is inf"),
        (on(Resistor), r(&[("rsh", 1.0), ("noise", 0.5)]), "e1: 'noise' of model 'x' is 0.5, only 0 and 1 are supported"),
        (
            on(Resistor).with("w", 1e-6),
            r(&[("rsh", 1.0), ("dw", 0.5e-6)]),
            "e1: the effective length is 0.00001 and the effective width 0",
        ),
        (on(Capacitor), None, "e1: needs a value for 'c'"),
        (on(Capacitor).with("c", 1e-12).with("scale", f64::NAN), None, "e1: the scale factor is NaN"),
        (on(Capacitor), k(&[("tc1", 1.0)]), "e1: has no value, and model 'x' gives no capacitance"),
        (on(Capacitor), k(&[("cox", 1.0)]), "e1: needs a length 'l'"),
        (on(Inductor), None, "e1: needs a value for 'l'"),
        (on(Inductor).with("l", 1.0), k(&[]), "e1: this kind of element cannot have a model"),
        (on(Vcvs).with("gain", 1.0), None, "e1: needs 4 nodes, has 2"),
        (on(VSource), None, "e1: has no value"),
        (
            on(VSource).with_source(Source::wave(pulse(0.0))),
            None,
            "e1: the waveform's period is 0, but must be positive",
        ),
    ] {
        assert_eq!(of(device, model).as_deref(), Some(message));
    }
    assert_eq!(of(on(Resistor).with("l", 1e-6), r(&[("rsh", 1.0), ("dlr", 1e-7)])), None);
}

/// A coil has no coupling with itself: its flux would be counted twice, and at DC it would be open.
#[test]
fn a_coil_is_not_coupled_with_itself() {
    let mut c = Circuit::new("");
    let node = c.node("a");
    let coil = c.add(Device::new("l1", Kind::Inductor, &[node, 0]).with("l", 1e-6)).unwrap();
    c.add(Device::new("k1", Kind::Mutual, &[]).with("k", 0.5).with_controls(&[coil, coil])).unwrap();
    let said = lower(&c, &sumac_models::builders()).err().map(|e| e.to_string());
    assert_eq!(said.as_deref(), Some("k1: couples 'l1' with itself"));
}

/// Each coupling is within -1 and 1, but the coils cannot have them all.
#[test]
fn coils_are_coupled_as_coils_can_be() {
    // What is said to coils of different size, with the coupling of each pair.
    let said = |n: usize, k: &dyn Fn(usize, usize) -> Option<f64>| {
        let mut c = Circuit::new("");
        let node = c.node("a");
        let coil = |i: usize| Device::new(format!("l{i}"), Kind::Inductor, &[node, 0]).with("l", 1e-6 * (i + 1) as f64);
        let coils: Vec<_> = (0..n).map(|i| c.add(coil(i)).unwrap()).collect();
        for (i, j) in (0..n).flat_map(|i| (i + 1..n).map(move |j| (i, j))) {
            if let Some(k) = k(i, j) {
                let pair = Device::new(format!("k{i}{j}"), Kind::Mutual, &[]).with("k", k);
                c.add(pair.with_controls(&[coils[i], coils[j]])).unwrap();
            }
        }
        lower(&c, &sumac_models::builders()).err().map(|e| e.to_string())
    };
    let three = |a: f64, b: f64, c: f64| said(3, &|i, j| Some([a, b, c][i + j - 1]).filter(|k| *k != 0.0));
    let no = "cannot be coupled like this: the energy of their field would be negative for some currents";
    let missing = " (a pair without a coupling counts as 0)";
    assert_eq!(three(0.99, 0.99, 0.1), Some(format!("k01: 'l0', 'l1', 'l2' {no}")));
    assert_eq!(three(0.8, 0.8, 0.0), Some(format!("k01: 'l0', 'l1', 'l2' {no}{missing}")));
    // The third is 2 0.9^2 - 1 at least, or at most the opposite if one of the two has another sign.
    assert_eq!(three(0.9, 0.9, 0.62), None);
    assert_eq!(three(0.9, -0.9, -0.62), None);
    assert!(three(0.9, 0.9, 0.62 - 1e-9).is_some() && three(0.9, -0.9, 0.62).is_some());
    // Exactly 1 is possible, but then the two are alike for the others.
    assert_eq!(three(1.0, 1.0, 1.0), None);
    assert_eq!(three(1.0, -0.3, -0.3), None);
    assert!(three(1.0, 0.3, 0.301).is_some());
    assert_eq!(said(40, &|i, j| Some(if (i + j) % 2 == 0 { 1.0 } else { -1.0 })), None);
    // Of many coils those are named that are too much for each other.
    let near = |i: usize, j: usize| (-0.1 * (j - i) as f64).exp();
    assert_eq!(said(40, &|i, j| Some(near(i, j))), None);
    let wrong = said(40, &|i, j| Some(if (i, j) == (7, 9) { 0.5 } else { near(i, j) }));
    assert_eq!(wrong, Some(format!("k78: 'l7', 'l8', 'l9' {no}")));
}

/// Capacitor `scale=` multiplies both explicit and model-computed capacitances,
/// together with `m`, temperature coefficients and `ic`, matching ngspice 47.
#[test]
fn capacitor_scale_multiplies_value_geometry_and_initial_charge() {
    let sys = system(
        "\n.model cm c cj=1e-3 cjsw=1e-9 tc1=2e-3\n\
         c1 a 0 c=2e-12 scale=1.5 m=3 tc1=1e-3 ic=4.0\n\
         c2 b 0 cm l=10e-6 w=10e-6 scale=1.25 m=2\n\
         .control\n",
        77.0,
    );
    let s = sums(&sys, &[0.0, 1.0, 1.0], 0.0);
    let (a, b) = (unknown(&sys, "a") as usize, unknown(&sys, "b") as usize);
    // 2 pF * 1.5 * 3 * (1 + 1e-3 * (77 - 27)) = 9.45 pF
    assert_close(s.c[a][a], 9.45e-12, 1e-15, 0.0, "scaled explicit capacitance");
    assert_eq!(sys.capacitor_ics.len(), 1);
    assert_close(sys.capacitor_ics[0].3, 9.45e-12, 1e-15, 0.0, "scaled ic capacitance");
    // (1e-3 * 1e-10 + 1e-9 * 4e-5) * 1.25 * 2 * (1 + 2e-3 * 50) = 3.85e-13 F
    assert_close(s.c[b][b], 3.85e-13, 1e-15, 0.0, "scaled model capacitance");
}
