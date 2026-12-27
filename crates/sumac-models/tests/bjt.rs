/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Bipolar transistors.

mod common;

use common::{ac, assert_close, build, circuit, internals, noise_of_ngspice, operating_point, raw, read, scatter};
use common::{sums, system, unknown, voltages, Sums};
use sumac_circuit::{Circuit, ModelKind};
use sumac_device::testing::{check_batch, check_bend, check_limiting, eval_all, Checks};
use sumac_device::{lower, EvalCx, Limiting, System};
use std::f64::consts::{PI, TAU};

const DECK: &str = include_str!("ngspice/bjt.cir");
const GMIN: f64 = 1e-15;
const TEMPERATURES: [f64; 3] = [-40.0, 27.0, 125.0];

fn plots() -> Vec<raw::Plot> {
    let plots = raw::read(include_bytes!("ngspice/bjt.raw"));
    assert_eq!(plots.len(), 15);
    plots
}

/// ngspice has no unknown for the delayed transport current. When nothing
/// changes with time it is the undelayed one.
fn settle_delays(sys: &System, x: &mut [f64]) {
    let s = sums(sys, x, GMIN);
    for u in (1..sys.len()).filter(|&u| sys.name(u as u32).ends_with("#transport")) {
        x[u] -= s.f[u] / s.g[u][u];
    }
}

/// The voltages of row `k`. All terminals follow the same three voltages, with
/// the opposite sign in PNP transistors.
fn bias(sys: &System, plot: &raw::Plot, k: usize) -> Vec<f64> {
    let mut x = voltages(sys, plot, k);
    for d in 1..=8 {
        let sign = if [4, 5, 8].contains(&d) { -1.0 } else { 1.0 };
        for terminal in ["c", "b", "s"] {
            if (d, terminal) != (4, "s") && (d, terminal) != (8, "s") {
                x[unknown(sys, &format!("{terminal}{d}")) as usize] = sign * plot.real(&format!("v({terminal}0)"))[k];
            }
        }
    }
    settle_delays(sys, &mut x);
    x
}

/// Five SKY130 and three textbook transistors in forward, reverse, saturated
/// and blocked operation, at voltages that ngspice found.
#[test]
fn currents_and_charges_equal_ngspice() {
    let mut c = circuit(DECK);
    // Without `ibe` and `ibc`, ngspice multiplies the saturation current of the
    // collector junction by the area twice. q6 has twice the unit area, so its
    // results are those of a card with twice the current.
    let plain = c.models.iter_mut().find(|m| m.name == "plain").unwrap();
    plain.params.set("ibe", 1e-16);
    plain.params.set("ibc", 2e-16);

    for (plot, temp) in plots().iter().zip(TEMPERATURES) {
        c.options.temp = temp;
        let sys = build(&c);
        for k in 0..plot.len() {
            let x = bias(&sys, plot, k);
            let s = sums(&sys, &x, GMIN);
            let all = internals(&c, &sys, &x, GMIN);
            for d in 1..=8 {
                let name = format!("q{d}");
                let ours = &all[&name];
                let ngspice = |column: &str| plot.real(column)[k];
                let what = |q: &str| format!("{q} of {name} in row {k}, {temp} C");

                let currents = ours["ic"].abs() + ours["ib"].abs();
                let (mut ic, mut ib) = (ours["ic"], ours["ib"]);
                if d == 8 {
                    // In a lateral transistor the substrate current is part of
                    // the base current. ngspice subtracts instead of adding it.
                    ib += 2.0 * ours["is"];
                } else {
                    // In a vertical one it is part of the collector current.
                    // ngspice leaves it out.
                    ic += ours["is"];
                }
                assert_close(ic, ngspice(&format!("i(@{name}[ic])")), 1e-12, 1e-13 * currents, &what("ic"));
                assert_close(ib, ngspice(&format!("i(@{name}[ib])")), 1e-12, 1e-13 * currents, &what("ib"));

                for value in ["gm", "gpi", "gmu", "go", "cpi", "cmu", "cbx", "csub", "qbe", "qbc", "qbx", "qsub"] {
                    assert_close(ours[value], ngspice(&format!("@{name}[{value}]")), 1e-12, 0.0, &what(value));
                }
                // For small currents ngspice's base resistance is the
                // difference of almost equal numbers.
                assert_close(ours["gx"], ngspice(&format!("@{name}[gx]")), 2e-8, 0.0, &what("gx"));

                // Currents in the matrix are those that the terminals see.
                // ngspice prints a solution before the last correction, and
                // half a volt times a siemens has a rounding error of 1e-16 A.
                for (terminal, value) in [("c", "ic"), ("b", "ib"), ("s", "is")] {
                    if (d, terminal) == (4, "s") {
                        continue;
                    }
                    let u = unknown(&sys, &format!("{terminal}{d}")) as usize;
                    let error = 1e-15 * (1.0 + s.g[u][u]) + 1e-9 * currents;
                    assert_close(s.f[u], -ngspice(&format!("i(e{terminal}{d})")), 2e-8, error, &what(terminal));
                    assert_close(s.f[u], ours[value], 2e-8, error, &what(value));
                }
                // Kirchhoff's law inside, where ngspice saw it fulfilled.
                for inner in ["collector", "base", "emitter"] {
                    let node = format!("{name}#{inner}");
                    if let Some(u) = (1..sys.len()).find(|&u| sys.name(u as u32) == node) {
                        assert_close(s.f[u], 0.0, 0.0, 1e-15 * (1.0 + s.g[u][u]) + 2e-8 * currents, &what(inner));
                    }
                }
            }
        }
    }
}

/// The amplifiers alone, without the transistors of the sweeps.
fn amplifiers(temp: f64) -> System {
    let mut c = read(DECK, true);
    c.devices.retain(|d| !(d.name.starts_with('q') && d.name.len() == 2));
    c.options.temp = temp;
    build(&c)
}

/// Their operating point as ngspice found it, and the circuit linearised there.
///
/// The base resistance depends on the base current. ngspice, like all SPICE
/// programs before it, treats it as constant for small signals. Take that
/// dependence out here, so that everything else can be compared.
fn amplifier(plot: &raw::Plot, temp: f64) -> (System, Vec<f64>, Sums) {
    let sys = amplifiers(temp);
    let mut x = voltages(&sys, plot, 0);
    settle_delays(&sys, &mut x);
    let mut s = sums(&sys, &x, GMIN);
    for (base, transistor) in [("b11", "q11"), ("b12", "q12"), ("b13", "q13"), ("b14", "q14")] {
        let at = |name: &str| unknown(&sys, name) as usize;
        let inner = |name: &str| (1..sys.len()).find(|&u| sys.name(u as u32) == format!("{transistor}#{name}"));
        let (b, b_inner) = (at(base), inner("base").unwrap());
        // q13 has neither of these resistances.
        let c_inner = inner("collector").unwrap_or_else(|| at("out"));
        let e_inner = inner("emitter").unwrap_or_else(|| at("vcc"));
        for other in [c_inner, e_inner] {
            // Nothing else connects these two.
            let slope = if other == at("out") { s.g[b][other] + 1e-5 } else { s.g[b][other] };
            s.g[b][other] -= slope;
            s.g[b][b_inner] += slope;
            s.g[b_inner][other] += slope;
            s.g[b_inner][b_inner] -= slope;
        }
    }
    (sys, x, s)
}

fn assert_same_response(sys: &System, s: &Sums, plot: &raw::Plot, k: usize, out: &str, tolerance: f64) {
    let f = plot.real("frequency")[k];
    let column = format!("v({out})");
    let (re, im) = (plot.real(&column)[k], plot.imaginary(&column)[k]);
    let v = ac(sys, s, f)[unknown(sys, out) as usize];
    let allowed = tolerance * re.hypot(im);
    assert_close(v.re, re, 0.0, allowed, &format!("real part of {out} at {f} Hz"));
    assert_close(v.im, im, 0.0, allowed, &format!("imaginary part of {out} at {f} Hz"));
}

/// The two currents whose shot noise ngspice gives a transistor, see [`noise_of_ngspice`]: that
/// of the collector and that of the base, without what flows to the substrate. In the amplifier
/// that comes from the collector of the NPN transistors and from the base of the PNP ones.
fn shots(label: &str, internal: &dyn Fn(&str) -> f64) -> Option<f64> {
    let [ic, ib, is] = ["ic", "ib", "is"].map(internal);
    let (from_collector, from_base) = if ic > 0.0 { (is, 0.0) } else { (0.0, is) };
    match label {
        "ic" => Some(ic + from_collector),
        "ib" => Some(ib + from_base),
        "ibc" | "is" => Some(0.0),
        _ => None,
    }
}

#[test]
fn small_signals_and_noise_equal_ngspice() {
    for (four, temp) in plots()[3..].chunks(4).zip(TEMPERATURES) {
        let [op, small, noisy, _] = four else { unreachable!() };
        let (sys, x, s) = amplifier(op, temp);
        for k in 0..small.len() {
            assert_same_response(&sys, &s, small, k, "out", 1e-8);
        }
        for (f, seen) in noisy.real("frequency").into_iter().zip(noisy.real("onoise_spectrum")) {
            let v = noise_of_ngspice(&sys, &s, &x, GMIN, f, unknown(&sys, "out"), shots);
            assert_close(v, seen, 1e-8, 0.0, &format!("noise at {f} Hz, {temp} C"));
        }
    }
}

/// For excess phase ngspice delays the forward current exactly in AC analysis,
/// but by a second-order filter in transient analysis. Here it is always the
/// filter. Everything else must agree, so put the exact delay in its place.
#[test]
fn excess_phase_is_that_of_ngspice() {
    let td = 20.0 * PI / 180.0 * 9.24041e-11;
    for (four, temp) in plots()[3..].chunks(4).zip(TEMPERATURES) {
        let [op, small, _, noisy] = four else { unreachable!() };
        let (sys, x, filtered) = amplifier(op, temp);
        let at = |name: &str| unknown(&sys, &format!("q14#{name}")) as usize;
        let (i, rate) = (at("transport"), at("transport_rate"));
        let (c, b, e) = (at("collector"), at("base"), at("emitter"));

        // The filter: i + 3 w + td dw/dt = undelayed current, w = td/3 di/dt.
        let scale = filtered.g[i][i];
        assert_close(filtered.g[i][rate], 3.0 * scale, 1e-15, 0.0, "3 w");
        assert_close(filtered.c[i][rate], td * scale, 1e-14, 0.0, "td dw/dt");
        assert_close(filtered.g[rate][rate], -scale, 1e-15, 0.0, "w");
        assert_close(filtered.c[rate][i], td / 3.0 * scale, 1e-14, 0.0, "td/3 di/dt");

        let delayed = |f: f64| {
            let (_, _, mut s) = amplifier(op, temp);
            let (forward, early, phase) = (s.g[i][e], s.g[i][c], TAU * f * td);
            s.g[i][e] = forward * phase.cos();
            s.c[i][e] = -forward * phase.sin() / (TAU * f);
            s.g[i][b] = -(s.g[i][e] + early);
            s.c[i][b] = -s.c[i][e];
            (s.g[i][rate], s.c[i][rate]) = (0.0, 0.0);
            s
        };
        for k in 0..small.len() {
            let f = small.real("frequency")[k];
            assert_same_response(&sys, &delayed(f), small, k, "out2", 1e-8);
            // The filter's response is smaller than the delay's by (w td)^2 / 6.
            // It also acts on the output conductance, here a hundredth of the
            // load, which ngspice delays in transient analysis only.
            let w = TAU * f * td;
            assert_same_response(&sys, &filtered, small, k, "out2", 1e-8 + 0.01 * w + w * w / 4.0);
        }
        for (f, seen) in noisy.real("frequency").into_iter().zip(noisy.real("onoise_spectrum")) {
            let v = noise_of_ngspice(&sys, &delayed(f), &x, GMIN, f, unknown(&sys, "out2"), shots);
            assert_close(v, seen, 1e-8, 0.0, &format!("noise at {f} Hz, {temp} C"));
        }
    }
}

/// Newton's method trusts what the transistors say about how fast they bend. In every
/// region, with up to 0.1 V across the resistances at the terminals.
#[test]
fn bend_no_faster_than_they_declare() {
    let mut seed = 1;
    for temp in TEMPERATURES {
        let sys = system(DECK, temp);
        for _ in 0..200 {
            let mut x: Vec<f64> = (0..sys.len()).map(|_| scatter(&mut seed, -1.0, 1.0)).collect();
            x[0] = 0.0;
            for b in &sys.batches {
                let t = b.topology();
                for at in t.index.chunks(t.n_local) {
                    for &u in at {
                        let near = |outer: usize, by: f64| x[at[outer] as usize] + by;
                        x[u as usize] = match sys.name(u).split_once('#').map(|name| name.1) {
                            None => continue,
                            Some("collector") => near(0, scatter(&mut seed, -0.1, 0.1)),
                            Some("base") => near(1, scatter(&mut seed, -0.1, 0.1)),
                            Some("emitter") => near(2, scatter(&mut seed, -0.1, 0.1)),
                            // The unknowns of the delay are currents.
                            Some(_) => scatter(&mut seed, -1e-3, 1e-3),
                        };
                    }
                }
                check_bend(b.as_ref(), &x, 1e-12).unwrap_or_else(|e| panic!("{temp} C: {e}"));
            }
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
        for _ in 0..100 {
            let mut x = vec![0.0; sys.len()];
            for (u, x) in x.iter_mut().enumerate().skip(1) {
                let name = sys.name(u as u32);
                *x = match name.split_once('#') {
                    None => scatter(&mut seed, -3.0, 3.0),
                    Some((_, "transport" | "transport_rate")) => scatter(&mut seed, -1e-3, 1e-3),
                    Some(_) => scatter(&mut seed, -1.0, 1.0),
                };
            }
            for b in &sys.batches {
                let t = b.topology();
                // The equations of the delay are not currents into the device.
                let delayed = (0..t.n_local).any(|k| sys.name(t.index[k]).ends_with("#transport"));
                let checks = Checks { conserves: !delayed, f_floor: 1e-12, ..Checks::default() };
                check_batch(b.as_ref(), &x, 1e-12, &checks).unwrap_or_else(|e| panic!("{temp} C: {e}"));
                if delayed {
                    let cx = EvalCx { x: &x, from: &[], time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin: 1e-12 };
                    let state = vec![0.0; t.limit_layout().len(t.n_blocks())];
                    let r = eval_all(b.as_ref(), &cx, &state, usize::MAX);
                    for v in [&r.f, &r.q] {
                        for i in 0..t.n_inst() {
                            let into = (0..t.n_local - 2).map(|k| v[t.residual_layout().at(i, k)]);
                            let (sum, size) = into.fold((0.0, 0.0), |(s, m), v| (s + v, f64::max(m, v.abs())));
                            assert_close(sum, 0.0, 0.0, 1e-12 * size, "sum of all terminals");
                        }
                    }
                }
                let state: Vec<f64> =
                    (0..t.limit_layout().len(t.n_blocks())).map(|_| scatter(&mut seed, -4.0, 0.9)).collect();
                let x2: Vec<f64> = x.iter().enumerate().map(|(k, x)| x + 0.1 * (k as f64).sin()).collect();
                check_limiting(b.as_ref(), &state, &x, &x2, 1e-12).unwrap_or_else(|e| panic!("{temp} C: {e}"));
            }
        }
    }
}

/// The devices' own limiting must be enough for amplifiers.
#[test]
fn finds_an_operating_point_from_a_cold_start() {
    for (op, temp) in plots()[3..].iter().step_by(4).zip(TEMPERATURES) {
        let sys = amplifiers(temp);
        let (x, iterations) = operating_point(&sys, GMIN);
        for node in ["c11", "c12", "out", "out2"] {
            assert_close(x[unknown(&sys, node) as usize], op.real(&format!("v({node})"))[0], 1e-9, 0.0, node);
        }
        assert!(iterations <= 18, "{iterations} iterations at {temp} C");
    }
}

/// One transistor of three times the area, `m=3`, and three in parallel are the
/// same thing, except for the peripheral flicker noise.
#[test]
fn area_and_multiplier_mean_parallel_devices() {
    let card = "x npn is=1e-16 bf=80 br=3 ise=1e-14 isc=1e-14 iss=1e-17 rb=100 rbm=20 irb=1e-4 rc=20 re=2 cje=1e-12 \
                cjc=1e-12 cjs=1e-12 mjs=0.4 xcjc=0.5 tf=1e-9 xtf=3 vtf=2 itf=1e-2 tr=1e-8 ikf=1e-2 ikr=1e-3 vaf=50 var=5";
    let one = |devices: &str| {
        let deck = format!("\n.model {card}\n{devices}\nvc c 0 dc 0.3\nvb b 0 dc 0.85\nvs s 0 dc -1\n.control\n");
        let mut c = read(&deck, true);
        c.options.temp = 80.0;
        let sys = build(&c);
        let (x, _) = operating_point(&sys, 0.0);
        let s = sums(&sys, &x, 0.0);
        ["c", "b", "s", "vc#branch", "vb#branch"].map(|u| {
            let u = unknown(&sys, u) as usize;
            [x[u], s.q[u]]
        })
    };
    let three = one("q1 c b 0 s x\nq2 c b 0 s x\nq3 c b 0 s x");
    for alternative in ["q1 c b 0 s x area=3", "q1 c b 0 s x m=3", "q1 c b 0 s x area=1.5 m=2"] {
        for (a, b) in one(alternative).iter().flatten().zip(three.iter().flatten()) {
            assert_close(*a, *b, 1e-9, 0.0, alternative);
        }
    }
    assert!(system(&format!("\n.model {card}\nq1 c b 0 s x m=0\n.control\n"), 27.0).batches.is_empty());
}

fn build_error(edit: impl FnOnce(&mut Circuit)) -> String {
    let mut c = circuit("\n.model x npn is=1e-15\nq1 c b e s x\n.control\n");
    edit(&mut c);
    lower(&c, &sumac_models::builders()).err().expect("should be refused").to_string()
}

#[test]
fn problems_are_named() {
    let card = |name: &str, value: f64| build_error(|c| c.models[0].params.set(name, value));
    let device = |name: &str, value: f64| build_error(|c| c.devices[0].params.set(name, value));
    assert_eq!(card("bogus", 1.0), "q1: model 'x' has an unknown parameter 'bogus'");
    assert_eq!(card("rco", 1.0), "q1: parameter 'rco' of model 'x': quasi-saturation is not supported");
    assert_eq!(card("level", 2.0), "q1: model 'x' has level=2, which is not supported");
    assert!(card("tlev", 2.0).contains("tlev=2"));
    assert!(card("tlevc", 3.0).contains("tlevc=3"));
    assert!(card("subs", 0.0).contains("subs=0"));
    assert!(card("nf", 0.0).contains("nf of model 'x' is 0, but must be positive"));
    assert!(card("bf", 0.0).contains("bf of model 'x' is 0"));
    let hot = build_error(|c| {
        c.options.temp = 127.0;
        c.models[0].params.set("tnf1", -0.05);
    });
    assert_eq!(hot, "q1: nf of model 'x' is -4 at 127.00 Celsius");
    assert!(card("rb", -5.0).contains("rb of model 'x' is -5"));
    assert!(card("xcjc", 2.0).contains("xcjc=2"));
    assert!(card("is", f64::NAN).contains("is NaN"));
    assert_eq!(device("wide", 1.0), "q1: unknown parameter 'wide'");
    assert!(device("icvbe", 0.6).contains("initial voltages"));
    assert!(device("area", 0.0).contains("area of 0"));
    assert!(build_error(|c| c.devices[0].model = None).contains("needs a model"));
    assert!(build_error(|c| c.models[0].kind = ModelKind::D).contains("not a bipolar transistor model"));
}
