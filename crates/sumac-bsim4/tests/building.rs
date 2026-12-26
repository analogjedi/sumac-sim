/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What is accepted, what is refused and why, and that grouping transistors into
//! blocks has no influence on the results.

mod support;
use sumac_bsim4::{Bsim4, Bsim4Lanes};
use sumac_circuit::{Circuit, Device, Kind, ModelCard, ModelKind, NodeId, Params};
use sumac_device::testing::eval_with_memory;
use sumac_device::{lower, BuildError, DeviceBuilder, EvalCx, Limiting, System, Unknown};
use support::*;

fn nfet() -> Table {
    read("sky130").into_iter().find(|t| t.kind == "dc" && t.card.name.starts_with("nfet_01v8__")).unwrap()
}

/// The message with which a transistor is refused.
fn refusal(circuit: &Circuit) -> String {
    match lower(circuit, &[&Bsim4]) {
        Err(BuildError { device, message }) => {
            assert_eq!(device, "m0", "the error names the wrong device: {message}");
            message
        }
        Ok(_) => String::from("accepted"),
    }
}

fn with_model(name: &str, value: f64) -> Circuit {
    let mut t = nfet();
    t.card.params.set(name, value);
    circuit(&t, 1)
}

fn with_instance(name: &str, value: f64) -> Circuit {
    let mut c = circuit(&nfet(), 1);
    c.devices[0].params.set(name, value);
    c
}

fn without(card: &ModelCard, name: &str) -> ModelCard {
    let mut params = Params::default();
    for (n, v) in card.params.iter().filter(|(n, _)| n.as_str() != name) {
        params.set(n.as_str(), v);
    }
    ModelCard { params, ..card.clone() }
}

/// Every message must contain these words.
fn expect(message: String, words: &[&str]) {
    for w in words {
        assert!(message.contains(w), "'{w}' is missing in: {message}");
    }
}

#[test]
fn unsupported_options_are_refused_by_name_and_value() {
    for (name, values) in [
        ("mobmod", &[2.0, -1.0, 0.5][..]),
        ("capmod", &[0.0, 1.0]),
        ("diomod", &[3.0, 0.5]),
        ("rdsmod", &[2.0]),
        ("rgatemod", &[1.0, 2.0, 4.0]),
        ("rbodymod", &[2.0]),
        ("permod", &[0.0]),
        ("geomod", &[11.0, -1.0, 2.5]),
        ("rgeomod", &[9.0, -1.0, 0.5]),
        ("fnoimod", &[0.0]),
        ("tnoimod", &[2.0, 0.5]),
        ("igcmod", &[1.0, 2.0]),
        ("igbmod", &[1.0]),
        ("acnqsmod", &[1.0]),
        ("trnqsmod", &[1.0]),
        ("tempmod", &[1.0, 2.0]),
        ("binunit", &[0.0, 3.0]),
        ("version", &[4.4, 4.7, 4.8]),
    ] {
        for &v in values {
            expect(refusal(&with_model(name, v)), &["model 'nfet_01v8__", &format!("{name} = {v}"), "not supported"]);
        }
    }
}

/// The comparison with ngspice has to cover whatever is accepted.
#[test]
fn every_supported_option_occurs_in_the_reference_tables() {
    let mut tables = read("sky130");
    tables.extend(read("options"));
    tables.extend(read("version46"));
    tables.extend(read("selectors"));
    let found = |kind: &str, name: &str, default: f64, value: f64| {
        tables.iter().filter(|t| t.kind == kind).any(|t| {
            let on_line = t.instance.iter().find(|(n, _)| n == name).map(|x| x.1);
            on_line.unwrap_or(t.card.params.get_or(name, default)) == value
        })
    };
    // ngspice's versions 4.5 and 4.6 know no more than 0 and 1 of rgeomod: the unit tests of
    // geometry.rs hold the others.
    for (name, default, supported) in [
        ("mobmod", 0.0, &[0.0, 1.0][..]),
        ("diomod", 1.0, &[0.0, 1.0, 2.0]),
        ("rdsmod", 0.0, &[0.0, 1.0]),
        ("rgatemod", 0.0, &[0.0, 3.0]),
        ("rbodymod", 0.0, &[0.0, 1.0]),
        ("rgeomod", 0.0, &[0.0, 1.0]),
        ("tnoimod", 0.0, &[0.0, 1.0]),
        ("wpemod", 0.0, &[0.0, 1.0]),
        ("binunit", 1.0, &[1.0, 2.0]),
        ("paramchk", 1.0, &[0.0, 1.0]),
        ("version", 0.0, &[4.5, 4.62]),
    ] {
        for &value in supported {
            for kind in ["dc", "ac", "noise"] {
                assert!(found(kind, name, default, value), "no {kind} table with {name} = {value}");
            }
        }
    }
    for geomod in 0..=10 {
        for kind in ["dc", "ac"] {
            assert!(found(kind, "geomod", 0.0, geomod as f64), "no {kind} table with geomod = {geomod}");
        }
    }
}

#[test]
fn unsupported_defaults_are_refused_too() {
    let mut t = nfet();
    t.card = without(&t.card, "version");
    expect(refusal(&circuit(&t, 1)), &["'version' is not given", "4.5"]);
}

#[test]
fn unknown_parameters_are_refused() {
    for name in ["vto", "toxx", "l", "vth00", "lversion", "ltoxe"] {
        expect(refusal(&with_model(name, 1.0)), &["model 'nfet_01v8__", &format!("unknown parameter '{name}'")]);
    }
    // Among them are options the reference has per transistor.
    for name in ["trnqsmod", "rbodymod", "rgatemod", "rbdb", "area", "vth0"] {
        expect(refusal(&with_instance(name, 1.0)), &[&format!("unknown parameter '{name}'")]);
    }
}

/// What the device line says about the layout wins over the card, value by value.
#[test]
fn layout_on_the_device_line() {
    for (name, value, words) in [
        ("geomod", 11.0, "geomod = 11 must be a whole number from 0 to 10"),
        ("geomod", 0.5, "geomod = 0.5 must be a whole number"),
        ("rgeomod", 9.0, "rgeomod = 9 must be a whole number from 0 to 8"),
        ("min", 2.0, "min = 2 must be a whole number from 0 to 1"),
        ("min", 0.5, "min = 0.5 must be a whole number"),
        ("ngcon", 3.0, "ngcon = 3 must be 1 or 2"),
    ] {
        expect(refusal(&with_instance(name, value)), &[words]);
    }
    // The end that `geomod` leaves isolated has to have a contact, unless the squares are given.
    let mut t = nfet();
    t.card.params.set("rsh", 10.0);
    let squares: Vec<(String, f64)> = t.instance.iter().filter(|(n, _)| n == "nrs" || n == "nrd").cloned().collect();
    assert_eq!(squares.len(), 2);
    t.instance.retain(|(n, _)| n != "nrs" && n != "nrd");
    let mut c = circuit(&t, 1);
    c.devices[0].params.set("rgeomod", 5.0);
    expect(refusal(&c), &["model 'nfet_01v8__", "rgeomod = 5", "end of the drain is merged", "geomod = 0"]);
    for (n, v) in &squares {
        c.devices[0].params.set(n, *v);
    }
    assert_eq!(refusal(&c), "accepted");
    let mut c = circuit(&t, 1);
    c.devices[0].params.set("rgeomod", 5.0);
    c.devices[0].params.set("geomod", 4.0);
    assert_eq!(refusal(&c), "accepted");

    // The same said by the card and by the line gives the same transistor.
    let results = |on_card: &[(&str, f64)], on_line: &[(&str, f64)]| {
        let mut t = nfet();
        let names = ["as", "ad", "ps", "pd", "nrs", "nrd"];
        t.instance.retain(|(n, _)| !names.contains(&n.as_str()));
        for (n, v) in [("rsh", 40.0), ("dmcg", 2e-7), ("dmci", 1e-7), ("dmdg", 1.5e-7), ("rgatemod", 3.0), ("rshg", 5.0)] {
            t.card.params.set(n, v);
        }
        for (n, v) in on_card {
            t.card.params.set(n, *v);
        }
        let mut c = circuit(&t, 1);
        for (n, v) in on_line {
            c.devices[0].params.set(n, *v);
        }
        c.analyses.push(noise_analysis(&c));
        let voltage = |node: &str| if node.starts_with('d') || node.ends_with("drain") { 0.7 } else { 0.2 };
        everything(&c, &lower(&c, &[&Bsim4]).unwrap(), &voltage).concat()
    };
    let plain = results(&[], &[]);
    for (name, value) in [("geomod", 4.0), ("rgeomod", 4.0), ("xgw", 1e-6), ("ngcon", 2.0)] {
        let on_line = results(&[], &[(name, value)]);
        assert_eq!(on_line, results(&[(name, value)], &[]), "{name}");
        assert_ne!(on_line, plain, "{name}");
    }
    let two = [("nf", 2.0)];
    assert_ne!(results(&[], &two), results(&[], &[("nf", 2.0), ("min", 1.0)]));
}

/// A transistor with fingers makes as much noise as so many transistors with one, with the
/// resistance that its current includes. In version 4.5 of ngspice, not in 4.6, that is the
/// resistance of one finger for all of them, so that four fingers of a short transistor have
/// a quarter less noise than four transistors.
#[test]
fn fingers_make_as_much_noise_as_so_many_transistors() {
    let noise = |version: f64, fingers: f64, copies: f64| {
        let mut t = read("selectors").into_iter().find(|t| t.card.name == "charge_noise_n").unwrap();
        for (n, v) in [("version", version), ("rdsw", 300.0), ("ntnoi", 0.8)] {
            t.card.params.set(n, v);
        }
        let w = 2e-6;
        t.instance = [("l", 3e-7), ("w", w * fingers), ("nf", fingers), ("m", copies)].map(|(n, v)| (n.into(), v)).into();
        let mut c = circuit(&t, 1);
        c.analyses.push(noise_analysis(&c));
        let system = lower(&c, &[&Bsim4]).unwrap();
        let b = &system.batches[0];
        assert_eq!(b.topology().n_local, 4, "no inner nodes are needed to tell the noise of this resistance");
        let volts = |name: &str| match name.as_bytes()[0] {
            b'd' => 1.2,
            b'g' => 1.0,
            _ => 0.0,
        };
        let x: Vec<f64> =
            (0..system.len()).map(|u| if u == 0 { 0.0 } else { volts(system.name(u as Unknown)) }).collect();
        let mut sources = Vec::new();
        b.noise(&at(&x), 0, &mut sources);
        sources.iter().find(|s| s.label == "id").unwrap().white
    };
    for version in [4.5, 4.62] {
        let one = noise(version, 1.0, 1.0);
        for n in [2.0, 3.0, 4.0] {
            for (fingers, copies) in [(n, 1.0), (1.0, n)] {
                let ratio = noise(version, fingers, copies) / one;
                assert!((ratio / n - 1.0).abs() < 1e-12, "{version}: {fingers} fingers, {copies} copies: {ratio}");
            }
        }
    }
}

#[test]
fn parameters_with_two_names() {
    let vth = |c: &Circuit| {
        let r = Rebuilt::with(c, &Bsim4);
        let mut values = vec![0.0; r.batch().internal_names().len()];
        r.batch().internals(&at(&vec![0.0; r.system.len()]), 0, &mut values);
        values[r.batch().internal_names().iter().position(|n| *n == "vth").unwrap()]
    };
    let plain = vth(&circuit(&nfet(), 1));
    let shifted = vth(&with_instance("delvto", 0.1));
    assert!((shifted - plain - 0.1).abs() < 0.02, "delvto moves the threshold from {plain} to {shifted}");
    assert_eq!(vth(&with_instance("delvt0", 0.1)), shifted);

    let mut t = nfet();
    let vth0 = t.card.params.get("vth0").unwrap() + 0.1;
    t.card = without(&t.card, "vth0");
    t.card.params.set("vtho", vth0);
    assert_eq!(vth(&circuit(&t, 1)), vth(&with_model("vth0", vth0)));
}

#[test]
fn impossible_numbers_are_refused() {
    for (name, value, words) in [
        ("l", 0.0, "l = 0 must be positive"),
        ("w", -1e-6, "w = -0.000001 must be positive"),
        ("m", 0.0, "m = 0 must be positive"),
        ("nf", 0.0, "nf = 0"),
        ("nf", 1.5, "nf = 1.5"),
        ("ad", f64::NAN, "ad is NaN"),
        ("temp", -300.0, "temperature"),
        ("l", 1e-9, "length"),
        ("w", 1e-9, "width"),
    ] {
        expect(refusal(&with_instance(name, value)), &[words]);
    }
    for (name, value, words) in [
        ("vth0", f64::INFINITY, "vth0 is inf"),
        ("toxe", 0.0, "toxe = 0 must be positive"),
        ("ndep", 0.0, "ndep = 0 must be positive"),
        ("dvt1", -1.0, "dvt1 = -1 must not be negative"),
        ("vsat", 0.0, "vsat"),
        ("u0", 0.0, "u0"),
        ("njs", 0.0, "njs = 0 must be positive"),
        ("ngcon", 0.0, "ngcon = 0 must be 1 or 2"),
        ("ngcon", 3.0, "ngcon = 3 must be 1 or 2"),
    ] {
        expect(refusal(&with_model(name, value)), &["model 'nfet_01v8__", words]);
    }
    let mut c = circuit(&nfet(), 1);
    c.devices[0].nodes.pop();
    expect(refusal(&c), &["needs 4 nodes, has 3"]);
}

/// Binning and temperature can turn parameters negative that divide something
/// or stand in an exponent. The current then has no finite value at some
/// voltages, so the transistor is refused with the name of the parameter.
#[test]
fn parameters_that_give_poles_are_refused() {
    let with = |params: &[(&str, f64)], instance: &[(&str, f64)]| {
        let mut t = nfet();
        for (n, v) in params {
            t.card.params.set(n, *v);
        }
        let mut c = circuit(&t, 1);
        for (n, v) in instance {
            c.devices[0].params.set(n, *v);
        }
        c
    };
    let unchecked = ("paramchk", 0.0);
    let cold = [("temp", -40.0)];
    let refused: [(&[(&str, f64)], &[(&str, f64)], &str); 8] = [
        (&[unchecked, ("a2", 0.1), ("la2", -1e-6)], &[], "a2 = -"),
        (&[unchecked, ("a2", 0.0)], &[], "a2 = 0 "),
        (&[("lambda", 1e-6), ("llambda", -1e-9)], &[], "lambda = -"),
        (&[("pscbe1", 1e8), ("lpscbe1", -1e3)], &[], "pscbe1 = -"),
        (&[("version", 4.62), ("lambda", 1e-6), ("llambda", -1e-9)], &[], "lambda = -"),
        (&[unchecked, ("rdswmin", 10.0), ("rdsw", 1000.0), ("prt", 1000.0)], &cold, "rdswmin = -"),
        (&[unchecked, ("rdsw", 10.0), ("prt", 1000.0)], &cold, "rdsw = -"),
        (&[unchecked, ("rdswmin", -1.0)], &[], "rdswmin = -1 "),
    ];
    for (params, instance, words) in refused {
        expect(refusal(&with(params, instance)), &["model 'nfet_01v8__", words]);
    }
    // What the check of parameters repairs is accepted, and so is what version
    // 4.6 defines as no effect.
    let accepted: [(&[(&str, f64)], &[(&str, f64)]); 5] = [
        (&[("a2", 0.1), ("la2", -1e-6)], &[]),
        (&[("rdswmin", 10.0), ("rdsw", 10.0), ("prt", 1000.0)], &cold),
        (&[("version", 4.62), ("pscbe1", -1e8)], &[]),
        (&[("pscbe1", -1e8), ("pscbe2", 0.0)], &[]),
        (&[unchecked, ("rdsmod", 1.0), ("rdswmin", -1.0)], &[]),
    ];
    for (params, instance) in accepted {
        assert_eq!(refusal(&with(params, instance)), "accepted", "{params:?}");
    }
}

/// One of SKY130's transistors, nfet_20v0_reverse_iso, has a card like this. Its
/// currents differ by up to a half with and without the repair.
#[test]
fn repairs_of_parameters_are_reported() {
    let warnings = |params: &[(&str, f64)], copies: usize| {
        let mut t = nfet();
        for (n, v) in params {
            t.card.params.set(n, *v);
        }
        lower(&circuit(&t, copies), &[&Bsim4]).unwrap().warnings
    };
    assert_eq!(warnings(&[], 1), [""; 0]);
    let found = warnings(&[("prwg", -0.26), ("lprwg", 0.0), ("wprwg", 0.0), ("pprwg", 0.0), ("rdswmin", -3.0)], 3);
    assert_eq!(found.len(), 2, "{found:?}");
    for (found, words) in found.iter().zip(["prwg = -0.26 is out of range", "rdswmin = -3 is out of range"]) {
        assert!(found.starts_with("m0: model 'nfet_01v8__") && found.contains(words), "{found}");
        assert!(found.contains("0 is used instead"), "{found}");
    }
}

/// These hold whatever `paramchk` says.
#[test]
fn limits_of_the_card_are_reported() {
    let warnings = |version: f64, params: &[(&str, f64)], instance: &[(&str, f64)]| {
        let mut t = nfet();
        t.card.params.set("version", version);
        t.card.params.set("paramchk", 0.0);
        for (n, v) in params {
            t.card.params.set(n, *v);
        }
        let mut c = circuit(&t, 2);
        for d in &mut c.devices {
            instance.iter().for_each(|(n, v)| d.params.set(n, *v));
        }
        lower(&c, &[&Bsim4]).unwrap().warnings
    };
    // What is not given for the drain is taken from the source, limits and all.
    let about = |name: &str, found: Vec<String>| -> Vec<String> {
        found.into_iter().filter(|w| w.contains(&format!(" {name} = "))).collect()
    };
    let below_zero = ["cgdo", "cgso", "cgbo", "tnoia", "tnoib", "rnoia", "rnoib", "lc", "wlod"].map(|n| (n, -1e-9, "0"));
    let grading = ["mjs", "mjsws", "mjswgs", "mjd", "mjswd", "mjswgd"].map(|n| (n, 1.25, "0.99"));
    let potential = ["pbs", "pbsws", "pbswgs", "pbd", "pbswd", "pbswgd"].map(|n| (n, 0.05, "0.1"));
    let others = [("ijthsfwd", 0.0, "0.1"), ("ijthdfwd", -1.0, "0.1"), ("kvsat", 1.5, "1"), ("kvsat", -2.0, "-1")];
    for (name, value, used) in below_zero.into_iter().chain(grading).chain(potential).chain(others) {
        let found = about(name, warnings(4.5, &[(name, value)], &[]));
        assert_eq!(found.len(), 1, "{name}: {found:?}");
        let words = format!("': {name} = {value} is out of range: {used} is used instead");
        assert!(found[0].starts_with("m0: model 'nfet_01v8__") && found[0].ends_with(&words), "{}", found[0]);
    }
    // These belong to one version.
    for name in ["cjsws", "cjswd", "jtweff"] {
        assert_eq!(about(name, warnings(4.6, &[(name, -1e-9)], &[])).len(), 1, "{name}");
    }
    assert_eq!(warnings(4.5, &[("cjsws", -1e-9)], &[]), [""; 0]);
    // The value at the size of the device counts.
    for name in ["ckappas", "ckappad"] {
        let terms = [format!("l{name}"), format!("w{name}"), format!("p{name}")];
        let card = [(name, 0.01), (terms[0].as_str(), 0.0), (terms[1].as_str(), 0.0), (terms[2].as_str(), 0.0)];
        let found = about(name, warnings(4.5, &card, &[]));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains(&format!("{name} = 0.01 is out of range at this size")), "{}", found[0]);
        assert!(found[0].ends_with("0.02 is used instead, as by ngspice without 'set ng_nomodcheck'"), "{}", found[0]);
    }
    // Distances to the well only count if the card asks for them.
    for name in ["sc", "sca", "scb", "scc"] {
        let found = warnings(4.5, &[("wpemod", 1.0)], &[(name, -1.0)]);
        assert_eq!(found, [format!("m0: {name} = -1 is out of range: 0 is used instead")]);
        assert_eq!(warnings(4.5, &[("wpemod", 0.0)], &[(name, -1.0)]), [""; 0]);
    }
    let scref = warnings(4.5, &[("wpemod", 1.0), ("scref", 0.0)], &[("sc", 1e-6)]);
    assert_eq!(scref.len(), 1, "{scref:?}");
    // At the limit nothing changes.
    let edge = [("cgdo", 0.0), ("mjs", 0.99), ("pbs", 0.1), ("kvsat", 1.0), ("rnoia", 0.0)];
    assert_eq!(warnings(4.5, &edge, &[]), [""; 0]);
}

/// A limit on a parameter of the device line changes that line. Each value is
/// reported, with the first device that has it, and not again for the others:
/// a subcircuit may be called a thousand times.
#[test]
fn limits_of_the_device_line_are_reported_for_each_value() {
    let mut t = nfet();
    t.card.params.set("paramchk", 0.0);
    t.card.params.set("wpemod", 1.0);
    let mut c = circuit(&t, 4);
    for (d, sca) in c.devices.iter_mut().zip([-1.0, -2.0, -1.0, 0.5]) {
        d.params.set("sca", sca);
    }
    let found = lower(&c, &[&Bsim4]).unwrap().warnings;
    assert_eq!(found, ["m0: sca = -1 is out of range: 0 is used instead", "m1: sca = -2 is out of range: 0 is used instead"]);
}

/// With `rdsmod = 1` the resistances outside the channel count, and what is
/// negative at the temperature of the run becomes zero, whatever `paramchk`
/// says. ngspice says so; its currents were the same for -100 and for 0.
#[test]
fn negative_resistances_outside_the_channel_are_reported() {
    let warnings = |params: &[(&str, f64)]| {
        let mut t = nfet();
        for (n, v) in [("paramchk", 0.0), ("rdsmod", 1.0)].iter().chain(params) {
            t.card.params.set(n, *v);
        }
        lower(&circuit(&t, 2), &[&Bsim4]).unwrap().warnings
    };
    assert_eq!(warnings(&[]), [""; 0]);
    for name in ["rsw", "rdw", "rswmin", "rdwmin"] {
        let terms = ["l", "w", "p"].map(|size| format!("{size}{name}"));
        let mut card = vec![(name, -100.0)];
        if !name.ends_with("min") {
            card.extend(terms.iter().map(|t| (t.as_str(), 0.0)));
        }
        let found = warnings(&card);
        assert_eq!(found.len(), 1, "{name}: {found:?}");
        // `set ng_nomodcheck` does not switch this limit off, so the message does not name it.
        let words = format!("': {name} = -100 is out of range at this size and temperature: 0 is used instead, as by ngspice");
        assert!(found[0].starts_with("m0: model 'nfet_01v8__") && found[0].ends_with(&words), "{}", found[0]);
        // They have no part in the other way to count the resistance.
        card.push(("rdsmod", 0.0));
        assert_eq!(warnings(&card), [""; 0], "{name}");
    }
    // The temperature coefficient can take a value below zero as well.
    let cold = warnings(&[("rdw", 10.0), ("lrdw", 0.0), ("wrdw", 0.0), ("prdw", 0.0), ("prt", 1000.0), ("tnom", 127.0)]);
    assert!(cold.iter().any(|w| w.contains(": rdw = -")), "{cold:?}");
    assert_eq!(warnings(&[("rdw", 0.0), ("rsw", 0.0), ("rdwmin", 0.0), ("rswmin", 0.0)]), [""; 0]);
}

/// What the temperature makes of the junctions has limits of its own, which
/// ngspice applies with a message whatever `paramchk` says: a potential of at
/// least 0.01 V and no negative capacitance. It is silent about a negative
/// saturation current, which it takes for none.
#[test]
fn junction_values_out_of_range_at_a_temperature_are_reported() {
    let warnings = |params: &[(&str, f64)]| {
        let mut t = nfet();
        t.temp = 127.0;
        t.card.params.set("paramchk", 0.0);
        for (n, v) in params {
            t.card.params.set(n, *v);
        }
        lower(&circuit(&t, 2), &[&Bsim4]).unwrap().warnings
    };
    assert_eq!(warnings(&[]), [""; 0]);
    let rows: [(&[(&str, f64)], [&str; 2], &str); 9] = [
        (&[("tpb", 0.05)], ["pbs", "pbd"], "0.01"),
        (&[("tpbsw", 0.05)], ["pbsws", "pbswd"], "0.01"),
        (&[("tpbswg", 0.05)], ["pbswgs", "pbswgd"], "0.01"),
        (&[("cjs", 1e-3), ("cjd", 1e-3), ("tcj", -0.05)], ["cjs", "cjd"], "0"),
        (&[("cjsws", 1e-10), ("cjswd", 1e-10), ("tcjsw", -0.05)], ["cjsws", "cjswd"], "0"),
        (&[("cjswgs", 1e-10), ("cjswgd", 1e-10), ("tcjswg", -0.05)], ["cjswgs", "cjswgd"], "0"),
        (&[("jss", -1e-4), ("jsd", -1e-4)], ["jss", "jsd"], "0"),
        (&[("jsws", -1e-10), ("jswd", -1e-10)], ["jsws", "jswd"], "0"),
        (&[("jswgs", -1e-10), ("jswgd", -1e-10)], ["jswgs", "jswgd"], "0"),
    ];
    for (card, names, used) in rows {
        let found = warnings(card);
        assert_eq!(found.len(), 2, "{card:?}: {found:?}");
        for (found, name) in found.iter().zip(names) {
            let words = format!("at this size and temperature: {used} is used instead, as by ngspice");
            assert!(found.starts_with("m0: model 'nfet_01v8__") && found.contains(&format!("': {name} = -")), "{found}");
            assert!(found.ends_with(&words), "{found}");
        }
    }
    // A capacitance that was none before is none after.
    assert_eq!(warnings(&[("cjs", 0.0), ("cjd", 0.0), ("tcj", -0.05)]), [""; 0]);
}

/// A transistor for each perimeter of drain and source. The card has side walls with a
/// capacitance and both kinds of current, or none of these if `amount` is 0.
fn with_side_walls(version: f64, amount: f64, perimeters: &[f64]) -> Circuit {
    let mut t = nfet();
    t.card.params.set("version", version);
    for (name, value) in [("cjsw", 3e-10), ("jsw", 1e-6), ("jtssw", 1e-6)] {
        t.card.params.set(&format!("{name}s"), amount * value);
        t.card.params.set(&format!("{name}d"), amount * value);
    }
    let mut c = circuit(&t, perimeters.len());
    for (d, p) in c.devices.iter_mut().zip(perimeters) {
        for (name, value) in [("ad", 1e-12), ("as", 1e-12), ("pd", *p), ("ps", *p)] {
            d.params.set(name, value);
        }
    }
    c
}

/// A perimeter includes the edge along the gate. One that is shorter leaves no side wall,
/// whatever the version: nothing tells the transistor from one whose card has none. What is
/// left was negative, and counted in forward bias.
#[test]
fn a_perimeter_shorter_than_the_gate_edge_leaves_no_side_wall() {
    let forward = |node: &str| if node.starts_with('b') || node.ends_with("body") { 0.6 } else { 0.1 };
    let all = |c: &Circuit| -> Vec<u64> {
        everything(c, &lower(c, &[&Bsim4]).unwrap(), &forward).concat().iter().map(|v| v.to_bits()).collect()
    };
    for version in [4.5, 4.62] {
        for (perimeter, same) in [(0.0, true), (0.1e-6, true), (20e-6, false)] {
            let (with, without) = (with_side_walls(version, 1.0, &[perimeter]), with_side_walls(version, 0.0, &[perimeter]));
            assert_eq!(all(&with) == all(&without), same, "version {version}, {perimeter} m");
        }
    }
}

/// A subcircuit may be called a thousand times: one message names the first transistor and
/// says how many there are. Without an area, too, there is no junction, and that is no
/// mistake: the subcircuits of SKY130 write it where the junction is another device, and
/// netlists from a layout where a neighbour counts it.
#[test]
fn perimeters_shorter_than_the_gate_edge_are_reported_once() {
    let warnings = |c: Circuit| lower(&c, &[&Bsim4]).unwrap().warnings;
    let words = "ps or pd is shorter than the edge along the gate, which is part of it: the side wall of that junction counts as 0";
    for version in [4.5, 4.62] {
        assert_eq!(warnings(with_side_walls(version, 1.0, &[20e-6])), [""; 0]);
        let one = warnings(with_side_walls(version, 1.0, &[0.0]));
        assert!(one.len() == 1 && one[0].starts_with(&format!("m0: {words}. ngspice")), "{one:?}");
        let mut c = with_side_walls(version, 1.0, &[20e-6, 0.0, 0.1e-6, 0.0, 0.0]);
        for area in ["as", "ad"] {
            c.devices[3].params.set(area, 0.0);
        }
        let some = warnings(c);
        assert!(some.len() == 1 && some[0].starts_with(&format!("m1: {words} (3 such transistors in all).")), "{some:?}");
        // The perimeter does not matter to a card without side walls.
        assert_eq!(warnings(with_side_walls(version, 0.0, &[0.0])), [""; 0]);
    }
}

#[test]
fn parameters_of_version_46_need_that_version() {
    for name in ["agisl", "lbgisl", "njtsd", "jtweff", "mtrlmod"] {
        let v = if name == "mtrlmod" { 0.0 } else { 1.0 };
        expect(refusal(&with_model(name, v)), &["model 'nfet_01v8__", &format!("'{name}' belongs to version 4.6")]);
        let mut t = nfet();
        t.card.params.set("version", 4.62);
        t.card.params.set(name, v);
        assert_eq!(refusal(&circuit(&t, 1)), "accepted");
    }
    for (name, v) in [("mtrlmod", 1.0), ("cvchargemod", 1.0), ("ados", 2.0), ("mobmod", 3.0), ("tempmod", 3.0)] {
        let mut t = nfet();
        t.card.params.set("version", 4.62);
        t.card.params.set(name, v);
        expect(refusal(&circuit(&t, 1)), &["model 'nfet_01v8__", &format!("{name} = {v}"), "not supported"]);
    }
}

#[test]
fn only_bsim4_cards_are_claimed() {
    let claimed = |level: Option<f64>, kind: ModelKind| {
        let mut t = nfet();
        t.card = without(&t.card, "level");
        t.card.kind = kind;
        if let Some(level) = level {
            t.card.params.set("level", level);
        }
        Bsim4.claims(&circuit(&t, 1), 0)
    };
    assert!(claimed(Some(54.0), ModelKind::Nmos) && claimed(Some(14.0), ModelKind::Pmos));
    assert!(!claimed(Some(1.0), ModelKind::Nmos) && !claimed(None, ModelKind::Nmos));
    assert!(!claimed(Some(54.0), ModelKind::D));
    let mut resistor = circuit(&nfet(), 1);
    resistor.devices[0].kind = Kind::Resistor;
    assert!(!Bsim4.claims(&resistor, 0));
}

/// Transistors of all cards, sizes and polarities in the tables, in no
/// particular order, some of them alike.
fn mixture(random: &mut Random) -> Circuit {
    let mut tables: Vec<Table> = read("sky130");
    tables.extend(read("options"));
    tables.extend(read("version46"));
    tables.extend(read("selectors"));
    let mut c = Circuit::new("mixture");
    let nodes: Vec<NodeId> = (0..60).map(|k| c.node(&format!("n{k}"))).collect();
    for k in 0..700 {
        let t = &tables[random.between(0.0, tables.len() as f64) as usize];
        let model = c.models.iter().position(|m| m.name == t.card.name).map(|m| m as u32);
        let model = model.unwrap_or_else(|| c.add_model(t.card.clone()));
        let pins: Vec<NodeId> = (0..4).map(|_| nodes[random.between(0.0, 60.0) as usize]).collect();
        let mut dev = Device::new(format!("m{k}"), Kind::Mosfet, &pins).with_model(model);
        for (n, v) in &t.instance {
            dev = dev.with(n, *v);
        }
        if random.between(0.0, 1.0) < 0.3 {
            dev = dev.with("m", random.between(1.0, 9.0).floor());
        }
        if random.between(0.0, 1.0) < 0.2 {
            dev = dev.with("temp", random.between(-40.0, 125.0).floor()).with("delvto", 0.01);
        }
        c.add(dev).unwrap();
    }
    c
}

/// Everything known about each transistor of a circuit, in the order of the
/// circuit: outputs by unknown and by matrix position, state, internal values.
fn everything(circuit: &Circuit, system: &System, voltage: &dyn Fn(&str) -> f64) -> Vec<Vec<f64>> {
    let unknowns = 0..system.len() as Unknown;
    let x: Vec<f64> = unknowns.clone().map(|u| if u == 0 { 0.0 } else { voltage(system.name(u)) }).collect();
    let before =
        |v: &dyn Fn(usize) -> f64| -> Vec<f64> { (0..x.len()).map(|u| if u == 0 { 0.0 } else { v(u) }).collect() };
    let far = before(&|u| x[u] * 0.6 + 0.1);
    // Most nodes hardly move, so that only some transistors of a block are limited.
    let close = before(&|u| x[u] + if x[u].abs() < 0.3 { 2.0 } else { 0.01 } * x[u]);
    let mut found = vec![Vec::new(); circuit.devices.len()];
    for b in &system.batches {
        let t = b.topology();
        let (rl, jl, ll) = (t.residual_layout(), t.jacobian_layout(), t.limit_layout());
        let nothing = vec![0.0; ll.len(t.n_blocks())];
        let adopt = |x: &[f64]| {
            eval_with_memory(&**b, &EvalCx { limiting: Limiting::Adopt, ..at(x) }, &nothing, &[], 3).limit
        };
        for (limiting, state) in [
            (Limiting::Off, &nothing),
            (Limiting::Start, &nothing),
            (Limiting::On, &adopt(&far)),
            (Limiting::On, &adopt(&close)),
        ] {
            let e = eval_with_memory(&**b, &EvalCx { limiting, ..at(&x) }, state, &[], 2);
            for (i, &d) in t.devices.iter().enumerate() {
                let out = &mut found[d as usize];
                for k in 0..t.n_local {
                    out.extend([e.f[rl.at(i, k)], e.q[rl.at(i, k)]]);
                }
                for k in 0..t.jacobian.len() {
                    out.extend([e.j[jl.at(i, k)], e.jc[jl.at(i, k)]]);
                }
                out.extend((0..t.n_limit).map(|k| e.limit[ll.at(i, k)]));
            }
        }
        for (i, &d) in t.devices.iter().enumerate() {
            let mut values = vec![0.0; b.internal_names().len()];
            b.internals(&at(&x), i, &mut values);
            found[d as usize].extend(values);
            let mut sources = Vec::new();
            b.noise(&at(&x), i, &mut sources);
            found[d as usize].extend(sources.iter().map(|s| s.white + s.flicker));
        }
    }
    found
}

#[test]
fn results_do_not_depend_on_the_neighbours_in_a_block() {
    let mut random = Random(0x2b99_5a1c_77f3_0d4b);
    let mut circuit = mixture(&mut random);
    circuit.analyses.push(noise_analysis(&circuit));
    let voltages: std::collections::HashMap<String, f64> = {
        let system = lower(&circuit, &[&Bsim4]).unwrap();
        (1..system.len()).map(|u| (system.name(u as u32).to_string(), random.between(-2.0, 2.0))).collect()
    };
    let with = |builder: &dyn DeviceBuilder| {
        let system = lower(&circuit, &[builder]).unwrap();
        assert!(system.batches.len() > 3, "the mixture has several shapes");
        everything(&circuit, &system, &|name| voltages[name])
    };
    let one_by_one = with(&Bsim4Lanes::<1>);
    assert!(one_by_one.iter().all(|v| v.len() > 100 && v.iter().all(|x| x.is_finite())));
    for (lanes, found) in
        [(2, with(&Bsim4Lanes::<2>)), (4, with(&Bsim4Lanes::<4>)), (8, with(&Bsim4Lanes::<8>)), (0, with(&Bsim4))]
    {
        for (d, (a, b)) in one_by_one.iter().zip(&found).enumerate() {
            let same = a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits());
            assert!(same, "{lanes} lanes change {} ({})", circuit.devices[d].name, d);
        }
    }
}
