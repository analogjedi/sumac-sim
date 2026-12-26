/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! BSIM3 transistors.

mod common;

use common::{assert_close, build, circuit, noise, operating_point, raw, read, scatter, sums, unknown};
use sumac_circuit::Circuit;
use sumac_device::lower;
use sumac_device::testing::{check_batch, check_bend, check_limiting, Checks};

const DECK: &str = include_str!("ngspice/bsim3.cir");
const GMIN: f64 = 1e-12;
const TEMPERATURES: [f64; 3] = [-40.0, 27.0, 125.0];
const TRANSISTORS: usize = 8;
const OUTPUTS: [&str; 5] = ["o11", "o12", "o13", "o14", "o15"];

fn plots() -> Vec<raw::Plot> {
    let plots = raw::read(include_bytes!("ngspice/bsim3.raw"));
    assert_eq!(plots.len(), 3 * (2 + OUTPUTS.len()));
    plots
}

/// What the deck multiplies the common voltages with for transistor `d`.
fn scale(d: usize) -> f64 {
    [1.0, 1.0, -1.0, -1.0, 2.5, 2.5, 2.5, -2.5][d - 1]
}

/// The memory cells' transistors of SKY130, and two cards that switch on the
/// equations those do not use, in all regions of operation.
#[test]
fn currents_and_charges_equal_ngspice() {
    let mut c = circuit(DECK);
    for (plot, temp) in plots().iter().step_by(2 + OUTPUTS.len()).zip(TEMPERATURES) {
        c.options.temp = temp;
        let sys = build(&c);
        assert_eq!(plot.len(), 60);
        for k in 0..plot.len() {
            let mut x = vec![0.0; sys.len()];
            for d in 1..=TRANSISTORS {
                for t in ["d", "g", "s", "b"] {
                    x[unknown(&sys, &format!("{t}{d}")) as usize] = scale(d) * plot.real(&format!("v({t}0)"))[k];
                }
            }
            let s = sums(&sys, &x, GMIN);
            for d in 1..=TRANSISTORS {
                let sign = scale(d).signum();
                let at = |t: &str| unknown(&sys, &format!("{t}{d}")) as usize;
                let seen = |column: String| plot.real(&column)[k];
                let current = |t: &str| -seen(format!("i(e{t}{d})"));
                let largest = ["d", "s", "b"].iter().fold(0.0, |m: f64, t| m.max(current(t).abs()));
                for t in ["d", "s", "b"] {
                    let what = format!("current of {t}{d} in row {k}, {temp} C");
                    assert_close(s.f[at(t)], current(t), 1e-9, 1e-13 * largest + 1e-15, &what);
                }
                let charge = |t: &str| sign * seen(format!("@m{d}[q{t}]"));
                let largest = ["d", "g", "b"].iter().fold(0.0, |m: f64, t| m.max(charge(t).abs()));
                for t in ["d", "g", "b"] {
                    let what = format!("charge of {t}{d} in row {k}, {temp} C");
                    assert_close(s.q[at(t)], charge(t), 2e-9, 1e-13 * largest, &what);
                }
            }
        }
    }
}

#[test]
fn operating_points_and_noise_equal_ngspice() {
    for (plots, temp) in plots().chunks(2 + OUTPUTS.len()).zip(TEMPERATURES) {
        let mut c = read(DECK, true);
        c.devices.retain(|d| !(d.name.starts_with('m') && d.name.len() == 2));
        c.options.temp = temp;
        let sys = build(&c);
        let (x, iterations) = operating_point(&sys, GMIN);
        assert!(iterations <= 25, "{iterations} iterations at {temp} C");
        for out in OUTPUTS {
            let seen = plots[1].real(&format!("v({out})"))[0];
            assert_close(x[unknown(&sys, out) as usize], seen, 1e-9, 1e-9, &format!("{out} at {temp} C"));
        }
        let s = sums(&sys, &x, GMIN);
        for (out, plot) in OUTPUTS.iter().zip(&plots[2..]) {
            for (f, seen) in plot.real("frequency").into_iter().zip(plot.real("onoise_spectrum")) {
                let v = noise(&sys, &s, &x, GMIN, f, unknown(&sys, out));
                assert_close(v, seen, 1e-6, 0.0, &format!("noise of {out} at {f} Hz, {temp} C"));
            }
        }
    }
}

/// Derivatives, conservation, limiting and independence of how work is split,
/// at voltages far beyond any that make sense.
#[test]
fn passes_the_checks_every_model_must_pass() {
    let mut seed = 1;
    let mut c = circuit(DECK);
    // Without a knee the junctions of one card would carry 1e26 A here, and the
    // rounding of that hides everything else.
    c.models.iter_mut().find(|m| m.name == "other").unwrap().params.set("ijth", 0.1);
    for temp in TEMPERATURES {
        c.options.temp = temp;
        let sys = build(&c);
        for _ in 0..100 {
            let mut x: Vec<f64> = (0..sys.len()).map(|_| scatter(&mut seed, -3.0, 3.0)).collect();
            x[0] = 0.0;
            for b in &sys.batches {
                let t = b.topology();
                let checks = Checks { f_floor: 1e-12, ..Checks::default() };
                check_batch(b.as_ref(), &x, GMIN, &checks).unwrap_or_else(|e| panic!("{temp} C: {e}"));
                // At 0 V drain and source exchange their roles, and the slopes of the charges jump.
                if t.index.chunks(t.n_local).all(|at| (x[at[0] as usize] - x[at[2] as usize]).abs() > 0.02) {
                    check_bend(b.as_ref(), &x, GMIN).unwrap_or_else(|e| panic!("{temp} C: {e}"));
                }
                let state: Vec<f64> =
                    (0..t.limit_layout().len(t.n_blocks())).map(|_| scatter(&mut seed, -4.0, 4.0)).collect();
                let x2: Vec<f64> = x.iter().enumerate().map(|(k, x)| x + 0.1 * (k as f64).sin()).collect();
                check_limiting(b.as_ref(), &state, &x, &x2, GMIN).unwrap_or_else(|e| panic!("{temp} C: {e}"));
            }
        }
    }
}

/// A card with `paramchk = 1` asks for the repairs of the model as published.
/// ngspice 47 makes them unless its start file says `set ng_nomodcheck`; these
/// are its numbers at Vd = 1.8 V, Vg = 1.5 V, Vb = -0.5 V and 27 C: the drain
/// current in amperes, then the charges of gate, drain and body in coulombs.
#[test]
fn a_card_that_asks_for_the_check_is_repaired() {
    let evaluate = |card: &str| {
        let model = format!(".model x nmos level=49 version=3.2 k1=0.5 k2=0 {card}");
        let deck = format!("\n{model}\nm1 d g s b x l=1e-6 w=1e-6\n.control\n");
        let sys = build(&circuit(&deck));
        let mut x = vec![0.0; sys.len()];
        for (node, v) in [("d", 1.8), ("g", 1.5), ("b", -0.5)] {
            x[unknown(&sys, node) as usize] = v;
        }
        let s = sums(&sys, &x, GMIN);
        let at = |t: &str| unknown(&sys, t) as usize;
        ([s.f[at("d")], s.q[at("g")], s.q[at("d")], s.q[at("b")]], sys.warnings.clone())
    };
    let same = |got: [f64; 4], want: [f64; 4], what: &str| {
        let names = ["drain current", "gate charge", "drain charge", "body charge"];
        for ((got, want), name) in got.into_iter().zip(want).zip(names) {
            assert_close(got, want, 2e-9, 0.0, &format!("{name} with {what}"));
        }
    };
    const PLAIN: [f64; 4] = [2.74736908582e-05, 2.767360080648e-15, -3.32860555345e-16, -1.38908796243e-15];
    // What the card says, the same card repaired by hand, the numbers of ngspice
    // with its check, and what the warnings must say.
    let cases: [(&str, &str, [f64; 4], &[&str]); 8] = [
        (
            "a2=0.005",
            "a2=0.01",
            [1.52185355153e-06, PLAIN[1], PLAIN[2], PLAIN[3]],
            &["a2 = 0.005 is out of range: 0.01 is used"],
        ),
        (
            "a2=1.2 a1=0.05",
            "a2=1 a1=0",
            PLAIN,
            &["a2 = 1.2 is out of range: 1 is used", "a1 = 0.05 is out of range: 0 is used"],
        ),
        (
            "cgso=-1e-10",
            "cgso=0",
            [PLAIN[0], 2.456578110648e-15, PLAIN[2], PLAIN[3]],
            &["cgso = -0.0000000001 is out of range: 0 is used"],
        ),
        (
            "cgdo=-1e-10",
            "cgdo=0",
            [PLAIN[0], 2.829516474648e-15, -3.95016949345e-16, PLAIN[3]],
            &["cgdo = -0.0000000001 is out of range: 0 is used"],
        ),
        ("cgbo=-1e-11", "cgbo=0", PLAIN, &["cgbo = -0.00000000001 is out of range: 0 is used"]),
        ("rdsw=-10 prt=5", "rdsw=0 prt=0", PLAIN, &["rdsw = -10 is out of range: 0 is used"]),
        ("rdsw=1e-4", "rdsw=0", PLAIN, &["the channel's resistance = 0.0001 is out of range: 0 is used"]),
        // An overlap capacitance that the card leaves to the formula can be negative too.
        (
            "dlc=1e-8 cgdl=1e-9",
            "dlc=1e-8 cgdl=1e-9 cgdo=0",
            [PLAIN[0], 2.302846405473e-15, -1.84013146337e-16, -1.36217531584e-15],
            &["cgdo = -0.0000000009"],
        ),
    ];
    for (says, repaired, ngspice, words) in cases {
        let (got, warnings) = evaluate(&format!("paramchk=1 {says}"));
        same(got, ngspice, says);
        let (by_hand, none) = evaluate(&format!("paramchk=0 {repaired}"));
        assert_eq!((got, none.len()), (by_hand, 0), "{says}");
        assert_eq!(warnings.len(), words.len(), "{says}: {warnings:?}");
        for (warning, words) in warnings.iter().zip(words) {
            assert!(warning.starts_with("m1: model 'x': ") && warning.contains(words), "{says}: {warning}");
            let why = "as paramchk = 1 asks and ngspice does without 'set ng_nomodcheck'";
            assert!(warning.ends_with(why), "{warning}");
        }
    }
    // Without the request the card is taken as it is, which is what ngspice
    // finds after `set ng_nomodcheck`.
    for (says, ngspice) in [
        ("a2=0.005", [7.69598933846e-07, PLAIN[1], PLAIN[2], PLAIN[3]]),
        ("cgso=-1e-10", [PLAIN[0], 2.306578110648e-15, PLAIN[2], PLAIN[3]]),
        ("cgbo=-1e-11", [PLAIN[0], 2.747360080648e-15, PLAIN[2], -1.36908796243e-15]),
        ("rdsw=1e-4", [2.74736907939e-05, PLAIN[1], PLAIN[2], PLAIN[3]]),
    ] {
        for check in ["", "paramchk=0 "] {
            let (got, warnings) = evaluate(&format!("{check}{says}"));
            same(got, ngspice, &format!("{check}{says}"));
            assert_eq!(warnings.len(), 0, "{says}: {warnings:?}");
        }
    }
    // One message for a model, however many transistors use it.
    let deck = "\n.model x nmos level=49 version=3.2 k1=0.5 k2=0 paramchk=1 a2=0.005\n\
                m1 d g s b x l=1e-6 w=1e-6\nm2 d g s b x l=2e-6 w=1e-6\n.control\n";
    assert_eq!(build(&circuit(deck)).warnings.len(), 1);
}

#[test]
fn problems_are_named() {
    let refused = |edit: &dyn Fn(&mut Circuit)| {
        let mut c = circuit("\n.model x nmos level=49 version=3.2 k1=0.5 k2=0\nm1 d g s b x l=1e-6 w=1e-6\n.control\n");
        edit(&mut c);
        lower(&c, &sumac_models::builders()).err().map_or("nothing".into(), |e| e.to_string())
    };
    let card = |name: &str, value: f64| refused(&|c| c.models[0].params.set(name, value));
    let device = |name: &str, value: f64| refused(&|c| c.devices[0].params.set(name, value));
    assert_eq!(refused(&|_| ()), "nothing");
    assert_eq!(card("bogus", 1.0), "m1: model 'x' has an unknown parameter 'bogus'");
    assert_eq!(card("lvth0", 1e-8), "m1: model 'x' has an unknown parameter 'lvth0'");
    assert_eq!(card("mobmod", 3.0), "m1: model 'x': mobmod = 3 is not supported");
    assert_eq!(card("capmod", 2.0), "m1: model 'x': capmod = 2 is not supported");
    assert_eq!(card("xpart", 1.0), "m1: model 'x': xpart = 1 is not supported");
    assert_eq!(card("xpart", 0.5), "m1: model 'x': xpart = 0.5 is not supported");
    assert_eq!(card("elm", 3.0), "m1: model 'x': elm = 3 is not supported");
    // What is given is what the model does anyway.
    for (name, value) in [("xpart", 0.0), ("xpart", 0.4), ("elm", 0.0), ("elm", 5.0), ("nqsmod", 0.0)] {
        assert_eq!(card(name, value), "nothing", "{name} = {value}");
    }
    assert_eq!(card("noimod", 3.0), "m1: model 'x': noimod = 3 is not supported");
    assert_eq!(card("acm", 0.0), "nothing");
    let acm = "m1: parameter 'acm' of model 'x': the area calculation method ACM is not supported";
    assert_eq!(card("acm", 2.0), acm);
    assert_eq!(card("lint", 0.6e-6), "m1: model 'x': the effective channel length is -0.0000002");
    assert_eq!(card("a2", 0.0), "m1: model 'x': a2 is 0, but must be above 0 and at most 1");
    assert_eq!(card("rdsw", -10.0), "m1: model 'x': the channel's resistance rdsw is -10 at 27.00 Celsius");
    assert!(card("version", 3.3).contains("no support for"));
    assert_eq!(device("nf", 2.0), "m1: BSIM3 has no fingers: use m or nf = 1");
    assert_eq!(device("sa", 1e-6), "m1: unknown parameter 'sa'");
    for name in ["min", "geomod", "rgeomod"] {
        assert_eq!(device(name, 0.0), "nothing");
        assert_eq!(device(name, 1.0), format!("m1: {name} = 1 is a choice that BSIM3 does not have, only BSIM4"));
    }
    assert_eq!(device("w", 0.0), "m1: w = 0 must be positive");
}
