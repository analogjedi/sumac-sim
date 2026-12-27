/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Noise analysis against exact results and against injecting each noise
//! current by hand.
mod toy;

use sumac_circuit::{Circuit, Device, DeviceId, Kind, Source, SweepScale, GROUND};
use sumac_device::{BuildError, DeviceBuilder, LinearNoise, System};
use sumac_engine::Simulator;
use toy::{models, ToyFet};

const FOUR_KT: f64 = 4.0 * 1.380649e-23 * 300.15;

/// Resistors with thermal noise, and flicker noise when they have a `kf`.
struct NoisyResistor;
impl DeviceBuilder for NoisyResistor {
    fn claims(&self, c: &Circuit, dev: DeviceId) -> bool {
        c.devices[dev as usize].kind == Kind::Resistor
    }
    fn build(&self, c: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        for &device in devs {
            let d = &c.devices[device as usize];
            let (a, b, g) = (d.nodes[0], d.nodes[1], 1.0 / d.params.get("r").unwrap());
            for (r, k, s) in [(a, a, 1.0), (a, b, -1.0), (b, a, -1.0), (b, b, 1.0)] {
                sys.stamp(r, k, s * g, 0.0);
            }
            sys.noise.push(LinearNoise {
                device,
                from: a,
                to: b,
                white: FOUR_KT * g,
                cold: false,
                flicker: d.params.get_or("kf", 0.0),
                current_exponent: 2.0,
                exponent: 1.0,
                conductance: g,
            });
        }
        Ok(())
    }
}

fn sim(c: Circuit) -> Simulator {
    let mut b = sumac_models::builders();
    b.insert(0, &ToyFet);
    b.insert(0, &NoisyResistor);
    Simulator::new(c, &b).unwrap()
}
fn close(a: f64, b: f64, tol: f64) {
    assert!((a / b - 1.0).abs() < tol, "{a:e} instead of {b:e}");
}

#[test]
fn a_capacitor_collects_kt_over_c() {
    let (r, c) = (10e3, 1e-12);
    let mut k = Circuit::new("");
    let (a, b) = (k.node("in"), k.node("out"));
    let v = k.add(Device::new("v1", Kind::VSource, &[a, GROUND]).with_source(Source::dc(0.0))).unwrap();
    k.add(Device::new("r1", Kind::Resistor, &[a, b]).with("r", r)).unwrap();
    k.add(Device::new("c1", Kind::Capacitor, &[b, GROUND]).with("c", c)).unwrap();
    let mut points = 0;
    let report = sim(k)
        .noise((b, GROUND), v, SweepScale::Decade, 20, 1.0, 1e14, |p| {
            let w = std::f64::consts::TAU * p.frequency * r * c;
            close(p.output, FOUR_KT * r / (1.0 + w * w), 1e-9);
            // The filter hits signal and noise alike.
            close(p.input(), FOUR_KT * r, 1e-9);
            points += 1;
        })
        .unwrap();
    assert_eq!(points, 281);
    close(report.output, FOUR_KT / 4.0 / c, 2e-3);
    close(report.input, FOUR_KT * r * 1e14, 1e-9);
}

#[test]
fn flicker_noise_follows_the_current_and_integrates_to_a_logarithm() {
    let mut k = Circuit::new("");
    let (a, b) = (k.node("in"), k.node("out"));
    let v = k.add(Device::new("v1", Kind::VSource, &[a, GROUND]).with_source(Source::dc(2.0))).unwrap();
    k.add(Device::new("r1", Kind::Resistor, &[a, b]).with("r", 1e3).with("kf", 1e-10)).unwrap();
    k.add(Device::new("r2", Kind::Resistor, &[b, GROUND]).with("r", 1e3)).unwrap();
    let report = sim(k).noise((b, GROUND), v, SweepScale::Decade, 3, 0.1, 1e5, |p| close(p.gain, 0.5, 1e-12)).unwrap();
    let names: Vec<_> = report.origins.iter().map(|o| (o.device, o.mechanism)).collect();
    assert_eq!(names, [(1, "thermal"), (1, "flicker"), (2, "thermal")]);
    // 1 mA flows; 500 ohms turn the current into a voltage.
    close(report.parts[1], 1e-10 * 1e-6 * 500.0 * 500.0 * (1e6f64).ln(), 1e-9);
    close(report.parts[0], FOUR_KT / 1e3 * 500.0 * 500.0 * (1e5 - 0.1), 1e-9);
    close(report.input, report.output * 4.0, 1e-9);
}

/// A common-source stage. With `inject`, a current source of 1 A for
/// small-signal analysis sits where the channel noise is.
fn amplifier(inject: bool) -> (Circuit, u32, DeviceId) {
    let mut c = Circuit::new("");
    models(&mut c);
    let (vdd, g, d, s) = (c.node("vdd"), c.node("g"), c.node("d"), c.node("s"));
    let vin = c.add(Device::new("vin", Kind::VSource, &[g, GROUND]).with_source(Source::dc(0.8))).unwrap();
    c.add(Device::new("vdd", Kind::VSource, &[vdd, GROUND]).with_source(Source::dc(1.8))).unwrap();
    c.add(Device::new("rl", Kind::Resistor, &[vdd, d]).with("r", 5e3)).unwrap();
    c.add(Device::new("rs", Kind::Resistor, &[s, GROUND]).with("r", 200.0)).unwrap();
    c.add(Device::new("cl", Kind::Capacitor, &[d, GROUND]).with("c", 1e-13)).unwrap();
    c.add(Device::new("m1", Kind::Mosfet, &[d, g, s, GROUND]).with_model(0).with("w", 2e-6).with("l", 1.5e-7)).unwrap();
    if inject {
        let unit = Source { ac_mag: 1.0, ..Source::dc(0.0) };
        c.add(Device::new("i1", Kind::ISource, &[d, s]).with_source(unit)).unwrap();
    }
    (c, d, vin)
}

#[test]
fn transistor_noise_reaches_the_output_like_an_injected_current() {
    let (c, d, vin) = amplifier(false);
    let mut densities = Vec::new();
    let mut s = sim(c);
    let report = s
        .noise((d, GROUND), vin, SweepScale::Decade, 2, 1e3, 1e11, |p| {
            assert!((p.parts.iter().sum::<f64>() / p.output - 1.0).abs() < 1e-14);
            densities.push(p.parts.to_vec());
        })
        .unwrap();
    let at = |what: &str| report.origins.iter().position(|o| o.device == 5 && o.mechanism == what).unwrap();
    let (channel, flicker) = (at("channel"), at("flicker"));
    assert!(at("body") > 0);

    let mut k = 0;
    let size = 2.0 * 1.3 * 3e-4 * (2e-6 / 1.5e-7) * 0.02585 * 0.02585;
    sim(amplifier(true).0)
        .ac(SweepScale::Decade, 2, 1e3, 1e11, |f, x| {
            let path = x[d as usize].norm_sq();
            close(densities[k][channel], 1e-13 * size * path, 1e-9);
            close(densities[k][flicker], 1e-7 * size / f.powf(0.9) * path, 1e-9);
            k += 1;
        })
        .unwrap();
    assert_eq!(k, densities.len());
}

#[test]
fn impossible_requests_are_refused() {
    let (c, d, vin) = amplifier(false);
    let mut s = sim(c);
    let mut run = |input, start| s.noise((d, GROUND), input, SweepScale::Linear, 3, start, 1e3, |_| ()).unwrap_err().to_string();
    assert!(run(2, 1.0).contains("rl"), "a resistor is not an input");
    assert!(run(vin, 0.0).contains("0 Hz"));
}
