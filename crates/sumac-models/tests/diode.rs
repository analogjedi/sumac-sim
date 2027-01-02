/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Junction diodes.

mod common;

use common::{ac, assert_close, circuit, driven_system, noise_of_ngspice, operating_point, raw, scatter, sums, system};
use common::{unknown, voltages};
use sumac_circuit::Circuit;
use sumac_device::testing::{check_batch, check_bend, check_limiting, eval_all, Checks};
use sumac_device::{check_paths, lower, EvalCx, Limiting, System};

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
    assert!(card("rsw", -1.0).contains("rsw = -1"));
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

/// Separate sidewall series resistance `rsw`: DC, small-signal AC, charges,
/// thermal/shot/flicker noise, batch invariants, bend lengths and cold-start
/// convergence across temperatures, verified against ngspice 47.
#[test]
fn sidewall_series_resistance_rsw_matches_ngspice_and_passes_all_checks() {
    let split_deck = "\n\
        .model df d level=3 tlev=2 tlevc=0 eg=1.11 is=2e-15 jsw=5e-15 n=1.05 ns=1.18 \
          ikf=2e-3 ikr=3e-3 ikp=4e-3 isr=3e-14 nr=2.0 jtun=2e-13 jtunsw=4e-13 ntun=25 \
          cjo=1.5e-12 vj=0.8 m=0.4 cjp=2.5e-12 php=0.7 mjsw=0.33 fc=0.5 fcs=0.5 tt=2e-9 ttt1=1e-3 \
          rs=120 rsw=250 trs=2e-3 trs2=1e-5 kf=1e-12 af=1.4\n\
        .model db d level=3 tlev=2 tlevc=0 eg=1.11 is=2e-15 jsw=0 n=1.05 \
          ikf=2e-3 ikr=3e-3 isr=3e-14 nr=2.0 jtun=2e-13 ntun=25 \
          cjo=1.5e-12 vj=0.8 m=0.4 fc=0.5 tt=2e-9 ttt1=1e-3 \
          rs=120 trs=2e-3 trs2=1e-5 kf=1e-12 af=1.4\n\
        .model ds d level=3 tlev=2 tlevc=0 eg=1.11 is=5e-15 jsw=0 n=1.18 \
          ikf=4e-3 jtun=4e-13 ntun=25 \
          cjo=2.5e-12 vj=0.7 mjsw=0.33 m=0.33 fc=0.5 \
          rs=250 trs=2e-3 trs2=1e-5 kf=1e-12 af=1.4\n\
        .model dsw_only d level=3 is=1e-15 jsw=4e-15 n=1.02 ns=1.15 cjo=1e-12 cjp=2e-12 bv=9 ibv=1e-4 nbv=1.1 rs=0 rsw=180\n\
        vf a 0 dc 0.75 ac 1\n\
        df a k1 df area=2 pj=4 m=3\n\
        vk1 k1 0 dc 0\n\
        db a k2 db area=2 pj=0 m=3\n\
        ds a k2 ds area=4 pj=0 m=3\n\
        vk2 k2 0 dc 0\n\
        donly a k3 dsw_only area=2 pj=4\n\
        vk3 k3 0 dc 0\n\
        dp0 a k4 df area=2 pj=0\n\
        vk4 k4 0 dc 0\n\
        .control\n";

    let mut seed = 17;
    for temp in TEMPERATURES {
        let driven = driven_system(split_deck, temp);
        let (x, iterations) = operating_point(&driven, 1e-12);
        assert!(iterations <= 25, "{iterations} iterations at {temp} C");
        let s = sums(&driven, &x, 1e-12);
        let (i1, i2) = (x[unknown(&driven, "vk1#branch") as usize], x[unknown(&driven, "vk2#branch") as usize]);
        assert_close(i1, i2, 1e-12, 0.0, &format!("DC current at {temp} C"));
        let (k1, k2) = (unknown(&driven, "k1") as usize, unknown(&driven, "k2") as usize);
        assert_close(s.q[k1], s.q[k2], 1e-12, 0.0, &format!("charge at {temp} C"));
        let y = ac(&driven, &s, 1e6);
        let (ac1, ac2) = (y[unknown(&driven, "vk1#branch") as usize], y[unknown(&driven, "vk2#branch") as usize]);
        assert_close(ac1.re, ac2.re, 1e-11, 0.0, &format!("AC real at {temp} C"));
        assert_close(ac1.im, ac2.im, 1e-11, 0.0, &format!("AC imag at {temp} C"));

        // Batch, paths, limiting and bend checks over random operating points.
        let sys = system(split_deck, temp);
        for j in 0..80 {
            let volts = [scatter(&mut seed, -12.0, -0.5), scatter(&mut seed, 0.0, 1.1)][j % 2];
            let mut xr = vec![0.0; sys.len()];
            xr[unknown(&sys, "a") as usize] = volts;
            for u in 1..sys.len() {
                let name = sys.name(u as u32);
                if name.ends_with("#internal") || name.ends_with("#sidewall") {
                    xr[u] = volts + scatter(&mut seed, -0.02, 0.02);
                }
            }
            for b in &sys.batches {
                check_paths(b.as_ref(), &xr).unwrap_or_else(|e| panic!("{temp} C: {e}"));
                check_batch(b.as_ref(), &xr, GMIN, &Checks::default()).unwrap_or_else(|e| panic!("{temp} C: {e}"));
                check_bend(b.as_ref(), &xr, GMIN).unwrap_or_else(|e| panic!("{volts} V, {temp} C: {e}"));
                let t = b.topology();
                let state: Vec<f64> =
                    (0..t.limit_layout().len(t.n_blocks())).map(|_| scatter(&mut seed, -12.0, 1.0)).collect();
                let mut xr2 = xr.clone();
                xr2[unknown(&sys, "a") as usize] += 0.25;
                check_limiting(b.as_ref(), &state, &xr, &xr2, GMIN).unwrap_or_else(|e| panic!("{temp} C: {e}"));
            }
        }
    }

    // Exact thermal, shot and flicker noise match against ngspice 47 (1 Hz and 1 GHz at 27 C).
    let noise_deck = "\n\
        .model df d level=3 is=2e-15 jsw=5e-15 n=1.05 ns=1.18 rs=120 rsw=250 kf=1e-12 af=1.4\n\
        vn in 0 dc 0.75 ac 1\n\
        rn in out 1e3\n\
        df out 0 df area=2 pj=4 m=3\n\
        .control\n";
    let sys = driven_system(noise_deck, 27.0);
    let (x, _) = operating_point(&sys, 1e-12);
    let s = sums(&sys, &x, 1e-12);
    let out = unknown(&sys, "out");
    let current = |_: &str, _: &dyn Fn(&str) -> f64| None;
    for (f, ngspice_v) in [(1.0, 2.390780e-7), (1e9, 1.411510e-9)] {
        let v = noise_of_ngspice(&sys, &s, &x, 1e-12, f, out, current);
        assert_close(v, ngspice_v, 2e-6, 0.0, &format!("rsw noise at {f} Hz"));
    }
}

/// With `area=0` and `rs > 0`, the bottom junction lies behind an open circuit,
/// while a sidewall with `pj > 0` and `rsw > 0` still conducts and matches `area=1e-9`.
#[test]
fn perimeter_only_diode_with_rs_and_rsw_matches_tiny_area_and_ngspice() {
    let card = ".model d d level=3 is=1e-16 jsw=3e-16 n=1.02 ns=1.3 cj0=1e-12 cjp=2e-12 \
                vj=0.7 php=0.6 m=0.4 mjsw=0.3 lm=2e-6 wm=2e-6 rs=10 rsw=40 kf=1e-13 af=1.2";
    let deck = format!(
        "\n{card}\n\
         .model d_norsw d is=1e-16 jsw=3e-16 ns=1.3 rs=10\n\
         v1 a 0 dc 1 ac 1\n\
         d0 a k0 d area=0 pj=4\n\
         vk0 k0 0 dc 0\n\
         dt a kt d area=1e-9 pj=4\n\
         vkt kt 0 dc 0\n\
         dn a kn d_norsw area=0 pj=4\n\
         vkn kn 0 dc 0\n\
         .control\n"
    );
    let sys = driven_system(&deck, 27.0);
    assert_eq!(sys.warnings.len(), 1, "expected warning only for d_norsw: {:?}", sys.warnings);
    assert!(sys.warnings[0].contains("dn:"), "unexpected warning: {}", sys.warnings[0]);

    let (x, _) = operating_point(&sys, 1e-12);
    let i0 = x[unknown(&sys, "vk0#branch") as usize];
    let it = x[unknown(&sys, "vkt#branch") as usize];
    let in_open = x[unknown(&sys, "vkn#branch") as usize];
    assert_eq!(in_open, 0.0);
    assert_close(i0, 3.4964699788e-3, 1e-7, 0.0, "ngspice 1 V forward current");
    assert_close(i0, it, 1e-8, 0.0, "area=0 vs area=1e-9 forward current");

    let s = sums(&sys, &x, 1e-12);
    let y = ac(&sys, &s, 1e7);
    let (y0, yt) = (y[unknown(&sys, "vk0#branch") as usize], y[unknown(&sys, "vkt#branch") as usize]);
    assert_close(y0.re, yt.re, 1e-8, 0.0, "area=0 vs area=1e-9 AC conductance");
    assert_close(y0.im, yt.im, 1e-8, 0.0, "area=0 vs area=1e-9 AC susceptance");

    // Reverse bias: bottom gmin behind rs/0 is disconnected, matching area=1e-9.
    let rev_deck = format!(
        "\n{card}\n\
         v1 a 0 dc -5 ac 1\n\
         d0 a k0 d area=0 pj=4\n\
         vk0 k0 0 dc 0\n\
         dt a kt d area=1e-9 pj=4\n\
         vkt kt 0 dc 0\n\
         .control\n"
    );
    let rsys = driven_system(&rev_deck, 27.0);
    let (rx, _) = operating_point(&rsys, 1e-18);
    let ri0 = rx[unknown(&rsys, "vk0#branch") as usize];
    let rit = rx[unknown(&rsys, "vkt#branch") as usize];
    assert_close(ri0, rit, 1e-2, 1e-17, "area=0 vs area=1e-9 reverse current");

    let plain = system(&rev_deck, 27.0);
    for b in &plain.batches {
        check_paths(b.as_ref(), &rx[..plain.len()]).unwrap();
        check_batch(b.as_ref(), &rx[..plain.len()], 1e-18, &Checks::default()).unwrap();
    }
}
