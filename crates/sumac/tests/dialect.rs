/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Netlists that say something in the way ngspice understands. Every deck is
//! compared with a value worked out by hand, and with ngspice where it is found.

mod tools;

use sumac::{raw, Design, LoadOptions, Plot};
use std::path::{Path, PathBuf};
use std::process::Command;

fn ngspice(program: &Path, name: &str, deck: &str) -> Vec<Plot> {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-dialect-{name}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(".spiceinit"), "set ngbehavior=hsa\n").unwrap();
    std::fs::write(folder.join("deck.cir"), deck).unwrap();
    let out = folder.join("out.raw");
    let run = Command::new(program).args(["-b", "-r", "out.raw", "deck.cir"]).current_dir(&folder).output().unwrap();
    assert!(out.exists(), "ngspice failed: {deck}\n{}", String::from_utf8_lossy(&run.stderr));
    let plots = raw::read(&out).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    plots
}

/// Last value of a signal in the first plot that has it, as a pair if complex.
fn last(plots: &[Plot], signal: &str) -> Vec<f64> {
    let plot = plots.iter().find(|p| p.signal(signal).is_some()).unwrap_or_else(|| panic!("no signal '{signal}'"));
    let values = plot.signal(signal).unwrap();
    values[values.len() - plot.info.width()..].to_vec()
}

fn near(a: &[f64], b: &[f64], tolerance: f64) -> bool {
    let size = b.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() <= tolerance * size + 1e-15)
}

/// Runs each deck, given without its title, and compares one signal at its last
/// point with the value given by hand.
fn check(test: &str, rows: &[(&str, &str, &[f64])]) {
    let program = tools::ngspice(test);
    for (k, (deck, signal, by_hand)) in rows.iter().enumerate() {
        let deck = format!("title\n{deck}\n.end\n");
        let design = Design::parse(&deck, Path::new("test.cir"), &LoadOptions::default()).unwrap_or_else(|e| panic!("{deck}{e}"));
        let run = design.run().unwrap_or_else(|e| panic!("{deck}{e}"));
        assert!(run.error().is_none(), "{deck}{:?}", run.error());
        let ours = last(&run.plots, signal);
        assert!(near(&ours, by_hand, 1e-6), "{deck}{signal} = {ours:?}, by hand {by_hand:?}");
        if let Some(program) = &program {
            let theirs = last(&ngspice(program, &format!("{test}{k}"), &deck), signal);
            assert!(near(&ours, &theirs, 1e-5), "{deck}{signal} = {ours:?}, ngspice {theirs:?}");
        }
    }
}

/// A resistor drawn 2 long and 1 wide with 0.5 um lost on its width.
#[test]
fn the_scale_that_counts() {
    let deck = |cards: &str| format!("{cards}\nv1 a 0 1\nr1 a 0 rm l=20 w=10\n.model rm r rsh=100 narrow=0.5u\n.op");
    let current = |scale: f64| [-(10.0 * scale - 1e-6) / (100.0 * 20.0 * scale)];
    check(
        "the_scale_that_counts",
        &[
            (&deck(".option scale=1u\n.option scale=0.1u"), "i(v1)", &current(1e-6)),
            (&deck(".option scale=0.2u\n.options scale=1u"), "i(v1)", &current(2e-7)),
            (&deck(".option scale=1u scale=0.1u"), "i(v1)", &current(1e-6)),
            (&deck(".subckt s a\nr1 a 0 1meg\n.option scale=0.1u\n.ends\n.option scale=1u"), "i(v1)", &current(1e-6)),
        ],
    );
}

#[test]
fn a_net_without_a_device() {
    let deck = "v1 a 0 1\nr1 a 0 1k\nx1 a n half\nx2 a n half\n.subckt half p q\nr1 p 0 1k\n.ends\n.op";
    check("a_net_without_a_device", &[(deck, "i(v1)", &[-3e-3])]);
}

#[test]
fn a_source_that_says_dc_and_no_value() {
    let circuit = |source: &str| format!("{source}\nr1 a 0 1k\n.op\n.tran 1u 10u");
    check(
        "a_source_that_says_dc_and_no_value",
        &[
            (&circuit("v1 a 0 DC"), "a", &[0.0]),
            (&circuit("i1 0 a dc"), "a", &[0.0]),
            (&circuit("v1 a 0 dc pulse(1 2 0 1n 1n 1 2)"), "a", &[0.0]),
            ("v1 a 0 ac 1 dc\nr1 a 0 1k\n.ac lin 1 1k 1k", "i(v1)", &[-1e-3, 0.0]),
        ],
    );
}

/// Points far from the corners of the tables, which ngspice rounds.
#[test]
fn forms_of_controlled_sources() {
    let deck = |form: &str| format!("v1 a 0 0.5\nr1 a s 1k\nvs s 0 0\n{form}\nr2 b 0 1k\n.op");
    check(
        "forms_of_controlled_sources",
        &[
            (&deck("e1 b 0 a 0 1 2 3"), "b", &[2.75]),
            (&deck("g1 0 b a 0 1m 2m"), "b", &[2.0]),
            (&deck("f1 0 b vs 1m 2"), "b", &[2.0]),
            (&deck("h1 b 0 vs 1 2k"), "b", &[2.0]),
            (&deck("e1 b 0 table = {v(a)} (0,0) (1,5)"), "b", &[2.5]),
            (&deck("e1 b 0 a 0 table = (0,0, 1,5)"), "b", &[2.5]),
            (&deck("e1 b 0 a 0 table {(0,0) (1,5)}"), "b", &[2.5]),
            (&deck("g1 0 b table {v(a)} = (0,0) (1,5m) m=2"), "b", &[5.0]),
        ],
    );
}

#[test]
fn a_resistance_from_every_node_to_ground() {
    let low = "v1 a 0 dc 1 ac 1\nr1 a b 1k\nc1 b 0 1n\n.option rshunt=2k";
    // The two resistances and the capacitor at 1 MHz.
    let wc = 2e6 * std::f64::consts::PI * 1e-9;
    let (g, d) = (1.5e-3, 1.5e-3f64.powi(2) + wc * wc);
    // Only r1 makes noise.
    let kt = 1.380649e-23 * 300.15;
    check(
        "a_resistance_from_every_node_to_ground",
        &[
            ("i1 0 a 1n\nc1 a 0 1p\n.option rshunt=1e9\n.op", "a", &[1.0]),
            (&format!("{low}\n.op"), "b", &[2.0 / 3.0]),
            (&format!("{low}\n.op"), "i(v1)", &[-0.5e-3 - 1e-3 / 3.0]),
            (&format!("{low}\n.dc v1 0 3 1"), "b", &[2.0]),
            (&format!("{low}\n.ac lin 1 1meg 1meg"), "b", &[1e-3 * g / d, -1e-3 * wc / d]),
            (&format!("{low}\n.tran 1n 100n"), "b", &[2.0 / 3.0]),
            // A value that is not above zero is ignored, and so is a second one on
            // the card.
            (&format!("{low}\n.option rshunt=-1\n.op"), "b", &[2.0 / 3.0]),
            (&format!("{low} rshunt=1k\n.op"), "b", &[2.0 / 3.0]),
        ],
    );
    let noise = format!("title\n{low}\n.noise v(b) v1 lin 1 1 1\n.end\n");
    let run = Design::parse(&noise, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    let ours = last(&run.plots, "onoise_spectrum");
    assert!(near(&ours, &[(4.0f64 * kt * 1e3).sqrt() * 2.0 / 3.0], 1e-5), "{ours:?}");
}

/// The nodes inside devices get the resistance too, but not the capacitance.
#[test]
fn shunts_and_the_nodes_inside_devices() {
    // The junction conducts nothing, so only the shunts are left: one at the
    // anode and one behind rs.
    let off = "v1 a 0 1\nd1 a c dm\nv2 c 0 5\n.model dm d is=1e-30 rs=1k\n.option gmin=1e-20";
    let r = 1e3f64;
    let in_series = 1.0 / (r + 2e3);
    check(
        "shunts_and_the_nodes_inside_devices",
        &[
            (&format!("{off} rshunt=2k\n.op"), "i(v1)", &[-(1.0 / 2e3 + in_series)]),
            ("v1 a 0 ac 1\nr1 a 0 1k\nd1 0 a dm\n.model dm d is=1e-30 rs=1k\n.option gmin=1e-20 cshunt=1n\n.ac lin 1 1k 1k", "i(v1)", &[
                -1e-3,
                -2e3 * std::f64::consts::PI * 1e-9,
            ]),
        ],
    );
}

#[test]
fn a_capacitance_from_every_node_to_ground() {
    let deck = "v1 a 0 dc 1 ac 1\nr1 a b 1k\n.option cshunt=1n";
    let w = 2e6 * std::f64::consts::PI * 1e-6;
    let b = [1.0 / (1.0 + w * w), -w / (1.0 + w * w)];
    check(
        "a_capacitance_from_every_node_to_ground",
        &[
            (&format!("{deck}\n.op"), "b", &[1.0]),
            (&format!("{deck}\n.ac lin 1 1meg 1meg"), "b", &b),
            (&format!("{deck} cshunt=2n\n.ac lin 1 1meg 1meg"), "b", &b),
            (&format!("{deck}\n.option cshunt=2n\n.ac lin 1 1meg 1meg"), "b", &b),
        ],
    );
}

/// Measuring a current adds a node, which must not get a shunt of its own.
#[test]
fn shunts_do_not_change_what_is_measured() {
    let deck = "title\nv1 a 0 1\nr1 a b 1k\nr2 b 0 1k\nb1 c 0 v=i(r2)*1k\nr3 c 0 1k\n.option rshunt=1k cshunt=1n\n\
                .save all i(r2)\n.op\n.end\n";
    let run = Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    for (signal, by_hand) in [("b", 1.0 / 3.0), ("c", 1.0 / 3.0), ("i(v_r2)", 1e-3 / 3.0)] {
        assert!(near(&last(&run.plots, signal), &[by_hand], 1e-9), "{signal}: {:?}", last(&run.plots, signal));
    }
}

#[test]
fn resistors_without_noise() {
    let four_kt = 4.0 * 1.380649e-23 * 300.15;
    // r1 as given and 1 kOhm to ground, seen from between them.
    let deck = |r1: &str| format!("v1 a 0 dc 1 ac 1\nr1 a b {r1}\nr2 b 0 1k\n.noise v(b) v1 lin 1 1k 1k");
    let v = |g1: f64, density: f64| [density.sqrt() / (g1 + 1e-3)];
    let quiet = |g1: f64| v(g1, four_kt * 1e-3);
    let loud = |g1: f64| v(g1, four_kt * (1e-3 + g1));
    check(
        "resistors_without_noise",
        &[
            (&deck("1k noise=0"), "onoise_spectrum", &quiet(1e-3)),
            (&deck("1k noisy=0"), "onoise_spectrum", &quiet(1e-3)),
            (&deck("1k noise=1"), "onoise_spectrum", &loud(1e-3)),
            (&deck("1k noisy=1"), "onoise_spectrum", &loud(1e-3)),
            (&deck("1k noisy=1 noise=0"), "onoise_spectrum", &quiet(1e-3)),
            (&deck("1k noise=0.4"), "onoise_spectrum", &quiet(1e-3)),
            // ngspice rounds a half upwards, also below zero.
            (&deck("1k noise=0.5"), "onoise_spectrum", &loud(1e-3)),
            (&deck("1k noise=-0.5"), "onoise_spectrum", &quiet(1e-3)),
            (&deck("1k noise=-0.6"), "onoise_spectrum", &loud(1e-3)),
            (&deck("1k"), "onoise_spectrum", &loud(1e-3)),
            (&deck("1k m=3 noise=0"), "onoise_spectrum", &quiet(3e-3)),
            (&deck("1k noise=0 tc1=0.01 temp=127"), "onoise_spectrum", &quiet(0.5e-3)),
            (&deck("1k noise=0 tc=0.01 0 dtemp=100 m=2"), "onoise_spectrum", &quiet(1e-3)),
            // At 1 kHz the value for small signals decides what of the noise of r2 arrives.
            (&deck("1k ac=4k noise=0"), "onoise_spectrum", &quiet(0.25e-3)),
            (&deck("1k ac=4k noise=0 m=2"), "onoise_spectrum", &quiet(0.5e-3)),
            ("v1 a 0 1\nr1 a b 1k noise=0\nr2 b 0 1k\n.op", "b", &[0.5]),
        ],
    );
}

/// The levels that exist are named with the one that does not.
#[test]
fn mosfets_of_other_levels_are_refused() {
    let known = "There are: level 8 or 49 with version 3.2 (BSIM3); level 14 or 54 with version 4.5 or 4.6 (BSIM4)";
    for (card, level) in [
        ("level=1 vto=1", "level 1"),
        ("vto=1", "level 1 (the default)"),
        ("version=4.5", "level 1 (the default) with version 4.5"),
        ("level=3 theta=0.1", "level 3"),
        ("level=8", "level 8"),
        ("level=49 version=3.3", "level 49 with version 3.3"),
        ("level=72 version=110", "level 72 with version 110"),
    ] {
        let deck = format!("title\nvd d 0 5\nm1 d d 0 0 nm w=10u l=1u\n.model nm nmos {card}\n.op\n.end\n");
        let design = Design::parse(&deck, Path::new("test.cir"), &LoadOptions::default()).unwrap();
        let found = design.run().err().unwrap().to_string();
        let expected = format!("m1: model 'nm': no support for MOSFETs of {level}. {known}");
        assert!(found.ends_with(&expected), "{card}: {found}");
    }
}
