/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Junction diodes.

mod common;

use common::{ac, assert_close, circuit, driven_system, noise_of_ngspice, operating_point, raw, scatter, sums, system};
use common::{unknown, voltages};
use sumac_circuit::Circuit;
use sumac_device::testing::{check_batch, check_bend, check_limiting, eval_all, Checks};
use sumac_device::{lower, EvalCx, Limiting, System};

const DECK: &str = include_str!("ngspice/diode.cir");
const GMIN: f64 = 1e-15;
const TEMPERATURES: [f64; 3] = [-40.0, 27.0, 125.0];

fn plots() -> Vec<raw::Plot> {
    let plots = raw::read(include_bytes!("ngspice/diode.raw"));
    assert_eq!(plots.len(), 16);
    plots
}

/// Unknown on the anode side of the junction of diode `d`.
fn inside(sys: &System, d: usize) -> usize {
    let name = format!("d{d}#internal");
    (1..sys.len()).find(|&u| sys.name(u as u32) == name).unwrap_or(unknown(sys, "a") as usize)
}

/// Current, conductance, charge and capacitance of ten diodes, among them
/// SKY130's, from deep breakdown to strong conduction.
#[test]
fn currents_and_charges_equal_ngspice() {
    for (two, temp) in plots()[..6].chunks(2).zip(TEMPERATURES) {
        let sys = system(DECK, temp);
        for d in 1..=10 {
            let cathode = unknown(&sys, &format!("k{d}")) as usize;
            let anode = inside(&sys, d);
            let mut offset = 0.0;
            for plot in two {
                for k in 0..plot.len() {
                    let x = voltages(&sys, plot, k);
                    let s = sums(&sys, &x, GMIN);
                    let get = |what: &str| plot.real(&format!("@d{d}[{what}]"))[k];
                    let what = |q: &str| format!("{q} of d{d} at {} V, {temp} C", x[anode]);

                    // Where a sidewall shares the bottom's characteristic,
                    // ngspice forgets it in breakdown: see the test below.
                    if d <= 3 && x[anode] < -10.5 {
                        continue;
                    }
                    let i = plot.real(&format!("i(v{d})"))[k];
                    assert_close(-s.f[cathode], i, 1e-11, 1e-15 * get("gd"), &what("current"));

                    // ngspice's derivative of the recombination current is wrong.
                    if d != 8 {
                        assert_close(-s.g[cathode][anode], get("gd"), 1e-12, 0.0, &what("conductance"));
                        assert_close(-s.c[cathode][anode], get("cd"), 1e-12, 0.0, &what("capacitance"));
                    }

                    // Beyond fcs*php ngspice adds a constant to the charge of
                    // the sidewall, which is the bottom's by mistake.
                    let (q, want) = (-s.q[cathode], get("charge"));
                    let rounding = 1e-15 * get("cd");
                    if offset == 0.0 && (q - want).abs() > 1e-11 * q.abs() + rounding {
                        assert!(x[anode] > 0.09, "{}", what("charge"));
                        offset = q - want;
                    }
                    assert_close(q, want + offset, 1e-11, rounding, &what("charge"));
                }
            }
            assert_eq!(offset != 0.0, [1, 2, 3, 8, 9, 10].contains(&d), "diode {d} has a sidewall capacitance");
        }
    }
}

/// The breakdown voltage is derived from the total saturation current. ngspice
/// then multiplies only the bottom's share by the exponential, so its current
/// is too small. At the cards' reference temperature the shares are known.
#[test]
fn sidewall_breaks_down_with_the_bottom() {
    let plot = &plots()[6];
    let sys = system(DECK, 30.0);
    let shares =
        [(2.75e-15 * 2.0, 6e-16 * 6.0), (2.1483e-17 * 0.5, 8.04e-16 * 3.0), (3.75e-16 * 100.0, 5.84e-17 * 40.0)];
    let mut compared = 0;
    for k in 0..plot.len() {
        let x = voltages(&sys, plot, k);
        let s = sums(&sys, &x, 0.0);
        for (d, (bottom, side)) in (1..).zip(shares) {
            let i = plot.real(&format!("i(v{d})"))[k] - GMIN * x[inside(&sys, d)];
            if i < -1e-12 {
                let cathode = unknown(&sys, &format!("k{d}")) as usize;
                assert_close(-s.f[cathode], i * (1.0 + side / bottom), 1e-9, 0.0, &format!("d{d}, row {k}"));
                compared += 1;
            }
        }
    }
    assert!(compared > 3);
}

#[test]
fn small_signals_and_noise_equal_ngspice() {
    for (three, temp) in plots()[7..].chunks(3).zip(TEMPERATURES) {
        let [op, small, noisy] = three else { unreachable!() };
        let sys = driven_system(DECK, temp);
        let x = voltages(&sys, op, 0);
        let s = sums(&sys, &x, GMIN);
        let out = unknown(&sys, "out");
        for (k, f) in small.real("frequency").into_iter().enumerate() {
            let (re, im) = (small.real("v(out)")[k], small.imaginary("v(out)")[k]);
            let v = ac(&sys, &s, f)[out as usize];
            let size = re.hypot(im);
            assert_close(v.re, re, 1e-10, 1e-10 * size, &format!("real part at {f} Hz, {temp} C"));
            assert_close(v.im, im, 1e-10, 1e-10 * size, &format!("imaginary part at {f} Hz, {temp} C"));
        }
        for (f, seen) in noisy.real("frequency").into_iter().zip(noisy.real("onoise_spectrum")) {
            let current = |label: &str, internal: &dyn Fn(&str) -> f64| (label == "id").then(|| internal("id"));
            let v = noise_of_ngspice(&sys, &s, &x, GMIN, f, out, current);
            assert_close(v, seen, 1e-10, 0.0, &format!("noise at {f} Hz, {temp} C"));
        }
    }
}

/// Derivatives, conservation, limiting and independence of how work is split,
/// at voltages far beyond any that make sense.
#[test]
fn passes_the_checks_every_model_must_pass() {
    let mut seed = 1;
    for temp in TEMPERATURES {
        let sys = system(DECK, temp);
        for _ in 0..200 {
            let mut x = vec![0.0; sys.len()];
            x[unknown(&sys, "a") as usize] = scatter(&mut seed, -14.0, 2.0);
            let anode = x[unknown(&sys, "a") as usize];
            for (u, x) in x.iter_mut().enumerate().skip(1) {
                if sys.name(u as u32).ends_with("#internal") {
                    *x = anode + scatter(&mut seed, -0.8, 0.8);
                } else if sys.name(u as u32).starts_with('k') {
                    *x = scatter(&mut seed, -0.2, 0.2);
                }
            }
            for b in &sys.batches {
                check_batch(b.as_ref(), &x, 1e-12, &Checks::default()).unwrap_or_else(|e| panic!("{temp} C: {e}"));
                let t = b.topology();
                let state: Vec<f64> =
                    (0..t.limit_layout().len(t.n_blocks())).map(|_| scatter(&mut seed, -14.0, 1.0)).collect();
                let mut x2 = x.clone();
                x2[unknown(&sys, "a") as usize] += 0.3;
                check_limiting(b.as_ref(), &state, &x, &x2, 1e-12).unwrap_or_else(|e| panic!("{temp} C: {e}"));
            }
        }
    }
}

/// None of the exponentials of any diode is steeper than it declares. At the voltage where
/// breakdown begins, and at three e-folds in reverse, two formulas meet.
#[test]
fn bend_no_faster_than_they_declare() {
    let mut seed = 1;
    for temp in TEMPERATURES {
        let sys = system(DECK, temp);
        for k in 0..400 {
            // From reverse to strong conduction, all junctions at one voltage.
            let volts = [scatter(&mut seed, -4.0, -0.4), scatter(&mut seed, 0.0, 1.2)][k % 2];
            let junction = |u: usize| if sys.name(u as u32).ends_with("#internal") { volts + scatter(&mut seed, -0.02, 0.02) } else { 0.0 };
            let mut x: Vec<f64> = (0..sys.len()).map(junction).collect();
            x[0] = 0.0;
            x[unknown(&sys, "a") as usize] = volts;
            for b in &sys.batches {
                check_bend(b.as_ref(), &x, 1e-12).unwrap_or_else(|e| panic!("{volts} V, {temp} C: {e}"));
            }
        }
    }
}

/// The devices' own limiting must be enough for a circuit this simple.
#[test]
fn finds_an_operating_point_from_a_cold_start() {
    for (op, temp) in plots()[7..].iter().step_by(3).zip(TEMPERATURES) {
        let sys = driven_system(DECK, temp);
        let (x, iterations) = operating_point(&sys, GMIN);
        let out = unknown(&sys, "out") as usize;
        assert_close(x[out], op.real("v(out)")[0], 1e-9, 0.0, "operating point");
        assert!(iterations <= 15, "{iterations} iterations at {temp} C");
    }
}

fn build_error(edit: impl FnOnce(&mut Circuit)) -> String {
    let mut c = circuit("\n.model x d is=1e-15 bv=5\nd1 a k x\n.control\n");
    edit(&mut c);
    lower(&c, &sumac_models::builders()).err().expect("should be refused").to_string()
}

#[test]
fn problems_are_named() {
    let card = |name: &str, value: f64| build_error(|c| c.models[0].params.set(name, value));
    let device = |name: &str, value: f64| build_error(|c| c.devices[0].params.set(name, value));
    assert_eq!(card("bogus", 1.0), "d1: model 'x' has an unknown parameter 'bogus'");
    assert_eq!(
        card("rsw", 1.0),
        "d1: parameter 'rsw' of model 'x': a separate resistance of the sidewall is not supported"
    );
    assert!(card("level", 2.0).contains("level 2"));
    assert!(card("tlev", 3.0).contains("tlev=3"));
    assert!(card("tlevc", 2.0).contains("tlevc=2"));
    assert!(card("n", 0.0).contains("must be positive"));
    assert!(card("m", 1.0).contains("grading coefficient of 1"));
    assert!(card("is", f64::NAN).contains("is NaN"));
    assert!(card("rs", -1.0).contains("rs = -1"));
    assert!(card("xw", 1e-6).contains("level 3"));
    assert_eq!(device("wide", 1.0), "d1: unknown parameter 'wide'");
    assert!(device("w", 1e-6).contains("level 3"));
    assert!(device("ic", 0.6).contains("initial voltage"));
    assert!(device("area", -1.0).contains("must not be negative"));
    assert!(build_error(|c| {
        c.models[0].params.set("level", 3.0);
        c.devices[0].params.set("w", 1e-6);
    })
    .contains("both w and l"));
    assert!(build_error(|c| c.devices[0].model = None).contains("needs a model"));
    assert!(build_error(|c| c.models[0].kind = sumac_circuit::ModelKind::R).contains("not a diode model"));
}

/// The kit's transistors contain diodes whose area is zero by default. Not even
/// the solver's `gmin` may flow there: 16 pA at 16 V.
#[test]
fn a_diode_without_a_junction_is_not_there() {
    let deck = |size: &str| format!("\n.model x d is=1e-15 bv=5 cjo=1e-12 rs=10\nd1 a 0 x {size}\n.control\n");
    for size in ["area=0", "area=0 pj=0", "m=0"] {
        assert!(system(&deck(size), 27.0).batches.is_empty(), "{size}");
    }
    assert_eq!(system(&deck("area=1e-6"), 27.0).batches.len(), 1);
}

/// ngspice multiplies the conductance of the series resistance by the area. A
/// junction with a perimeter and no area then lies behind an open circuit and
/// carries nothing: ngspice 47 has 0 A at 0.8 V and at -16 V. Without the
/// series resistance the perimeter carries 2.7083 mA and 16.0001 pA there.
#[test]
fn without_area_a_series_resistance_cuts_the_junction_off() {
    let deck = |card: &str, size: &str| format!("\n.model x d is=1e-14 jsw=1e-10 {card}\nd1 a 0 x {size}\n.control\n");
    for (card, size) in
        [("rs=10", "area=0 pj=1e-6"), ("level=3 rs=10", "w=0 l=1e-6"), ("level=3 rs=10", "area=0 lm=1e-6 wm=1e-6")]
    {
        let sys = system(&deck(card, size), 27.0);
        assert!(sys.batches.is_empty(), "{card}, {size}");
        assert_eq!(sys.warnings.len(), 1, "{card}, {size}: {:?}", sys.warnings);
        let said = &sys.warnings[0];
        assert!(said.starts_with("d1: the area is 0") && said.contains("model 'x'") && said.ends_with("as in ngspice"));
    }
    // Nothing is lost if there is no perimeter either, so nothing is said.
    let sys = system(&deck("rs=10", "area=0"), 27.0);
    assert!(sys.batches.is_empty() && sys.warnings.is_empty());

    let sys = system(&deck("", "area=0 pj=1e-6"), 27.0);
    assert!(sys.batches.len() == 1 && sys.warnings.is_empty());
    for (v, of_ngspice) in [(-16.0, -1.60001e-11), (0.8, 2.708299613e-3)] {
        assert_close(sums(&sys, &[0.0, v], 1e-12).f[1], of_ngspice, 1e-9, 0.0, &format!("current at {v} V"));
    }
}

/// A limited junction reports the tangent in place of its current, and has to say so
/// however small the step it was kept from: with 0.26 uV per e-fold, a third of a
/// microvolt is a factor of four.
#[test]
fn a_junction_limited_by_less_than_a_microvolt_says_so() {
    let sys = system("\n.model x d is=1e-9 n=1e-5\nd1 a 0 x\n.control\n", 27.0);
    let b = &sys.batches[0];
    let at = |v: f64, limiting: Limiting, state: &[f64]| {
        let cx = EvalCx { x: &[0.0, v], from: &[], time: 0.0, charges: true, derivatives: true, limiting, gmin: 0.0 };
        eval_all(&**b, &cx, state, 1)
    };
    let volts = 1e-5 * 0.025865;
    let from = 14.0 * volts;
    let start = at(from, Limiting::Adopt, &vec![0.0; b.topology().limit_layout().len(b.topology().n_blocks())]);
    let mut small = 0;
    for k in 1..60 {
        let v = from + 0.1 * k as f64 * volts;
        let (got, right) = (at(v, Limiting::On, &start.limit), at(v, Limiting::Off, &start.limit));
        let off = (got.f[0] / right.f[0] - 1.0).abs();
        assert!(got.flags.limited || off < 1e-9, "{v:e} V: off by {off:.1e} of the current, and nobody knows");
        small += (got.flags.limited && off > 0.1 && v - from < 1e-6) as i32;
    }
    assert!(small > 0, "no step was limited by less than a microvolt");
}

/// `m` devices in parallel are one device with `m` times everything. (With `w`
/// and `l`, ngspice multiplies by `m` twice.)
#[test]
fn multiplier_means_parallel_devices() {
    let deck = |devices: &str| {
        format!(
            "\n.model x d level=3 js=1e-6 jsw=1e-12 cj=1e-3 cjsw=1e-9 rs=1e-9 bv=8 kf=1e-15 af=1.3\n{devices}\n.control\n"
        )
    };
    let one = system(&deck("d1 a k x w=2e-6 l=3e-6 m=3"), 50.0);
    let three = system(&deck("d1 a k x w=2e-6 l=3e-6\nd2 a k x w=2e-6 l=3e-6\nd3 a k x w=2e-6 l=3e-6"), 50.0);
    let none = system(&deck("d1 a k x w=2e-6 l=3e-6 m=0"), 50.0);
    assert!(none.batches.is_empty() && none.len() == 3);
    for v in [-9.0, -3.0, 0.4, 0.7] {
        let a = sums(&one, &[0.0, v, 0.0, v - 0.01], 0.0);
        let b = sums(&three, &[0.0, v, 0.0, v - 0.01, v - 0.01, v - 0.01], 0.0);
        assert_close(a.f[2], b.f[2], 1e-13, 0.0, "current");
        assert_close(a.q[2], b.q[2], 1e-13, 0.0, "charge");
    }
}
