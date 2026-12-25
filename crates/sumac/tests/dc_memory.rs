/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! DC sweeps of switches with hysteresis: their state goes along from point to
//! point, and every run of the innermost sweep starts afresh, like an operating
//! point.
//!
//! For voltage-controlled switches with a positive hysteresis this is what
//! ngspice 47 does. Its current-controlled switches, and all its switches with
//! a hysteresis that is not positive, begin a curve inside their band with the
//! end of the curve before as their past, and its current-controlled switch
//! with a positive hysteresis is open at the first point of all even if the
//! netlist says `on` (docs/spec/ngspice-numerics.md, 9.8). Here one rule holds
//! for every switch.

use sumac::{Design, LoadOptions, Plot};
use std::path::Path;

/// Switches `s1` (0.3 V and 0.7 V) and `s2` (0.12 V and 0.66 V) follow v(c), and
/// `w1` (0.31 A and 0.73 A) follows the current of vj, which is v(i). A closed
/// switch pulls its node to ground.
const CIRCUIT: &str = "hysteresis\n\
    vs s 0 1\nvx x 0 0\nvc c0 0 0\nvi i0 0 0\n\
    b1 c 0 v=v(c0)+1-abs(v(x))\nb2 i 0 v=v(i0)+1-abs(v(x))\nri i j 1\nvj j 0 0\n\
    r1 s o1 1k\ns1 o1 0 c 0 one\n\
    r2 s o2 1k\ns2 o2 0 c 0 two\n\
    r3 s o3 1k\nw1 o3 0 vj cur\n\
    .model one sw vt=0.5 vh=0.2 ron=1 roff=1meg\n\
    .model two sw vt=0.39 vh=0.27 ron=1 roff=1meg\n\
    .model cur csw it=0.52 ih=0.21 ron=1 roff=1meg\n";
const BANDS: [(f64, f64); 3] = [(0.3, 0.7), (0.12, 0.66), (0.31, 0.73)];

fn sweep(more: &str) -> Plot {
    let deck = format!("{CIRCUIT}{more}\n.end\n");
    let mut run = Design::parse(&deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none(), "{more}: {:?}", run.error());
    run.plots.remove(0)
}

fn closed(plot: &Plot, k: usize) -> Vec<bool> {
    plot.signal(&format!("o{k}")).unwrap().iter().map(|v| *v < 0.5).collect()
}

/// What a switch does along a series of controls, starting open.
fn expected(controls: impl IntoIterator<Item = f64>, (low, high): (f64, f64)) -> Vec<bool> {
    let mut state = false;
    let follow = |c: f64| {
        state = c > high || (c >= low && state);
        state
    };
    controls.into_iter().map(follow).collect()
}

/// Both controls rise from -0.05 to 1 and fall again within one sweep.
#[test]
fn a_sweep_up_and_down_traces_every_loop() {
    let plot = sweep(".dc vx -1.05 1.05 0.05");
    for (k, band) in (1..).zip(BANDS) {
        let controls: Vec<f64> = plot.signal("c").unwrap().to_vec();
        let states = closed(&plot, k);
        assert_eq!(states, expected(controls.iter().copied(), band), "switch {k}");
        // The way down is not the way up.
        let back: Vec<bool> = states.iter().rev().copied().collect();
        assert_ne!(states, back, "switch {k}");
    }
}

#[test]
fn a_sweep_may_start_inside_the_band() {
    // vx = 1 leaves v(c) = v(c0) and v(i) = v(i0).
    for (start, stop, step) in [(0.5, 1.05, 0.05), (0.5, -0.05, -0.05)] {
        let deck = CIRCUIT.replace("vx x 0 0", "vx x 0 1");
        for source in ["vc", "vi"] {
            for on in [false, true] {
                let deck = if on {
                    deck.replace("c 0 one", "c 0 one on").replace("c 0 two", "c 0 two on").replace("vj cur", "vj cur on")
                } else {
                    deck.clone()
                };
                let deck = format!("{deck}.dc {source} {start} {stop} {step}\n.end\n");
                let run = Design::parse(&deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
                assert!(run.error().is_none(), "{:?}", run.error());
                let plot = &run.plots[0];
                let swept = &plot.columns[0];
                let switches: &[usize] = if source == "vc" { &[1, 2] } else { &[3] };
                for &k in switches {
                    // A closed switch is one that comes from above the band.
                    let before = if on { 9.0 } else { -9.0 };
                    let all = expected(std::iter::once(before).chain(swept.iter().copied()), BANDS[k - 1]);
                    assert_eq!(closed(plot, k), all[1..], "switch {k}, from {start} to {stop}, on: {on}");
                }
            }
        }
    }
}

/// Curves of a family do not depend on one another, whatever the outer sweep is.
#[test]
fn every_curve_starts_afresh() {
    let deck = |more: &str| sweep(&format!("vz z 0 1\nrz z 0 1k\n{more}"));
    for (k, band) in (1..).zip(BANDS) {
        // From 1 V down, then from 0.5 V up: the second starts inside the band.
        for inner in [".dc vx 0 1.05 0.05", ".dc vx 0.5 -0.05 -0.05"] {
            let alone = closed(&deck(inner), k);
            for outer in ["vz 0 2 1", "temp 0 50 25"] {
                let plot = deck(&format!("{inner} {outer}"));
                let family = closed(&plot, k);
                assert_eq!(family.len(), 3 * alone.len());
                for (curve, controls) in family.chunks(alone.len()).zip(plot.signal("c").unwrap().chunks(alone.len())) {
                    assert_eq!(curve, alone, "switch {k}, {inner} {outer}");
                    assert_eq!(curve, expected(controls.iter().copied(), band), "switch {k}, {inner} {outer}");
                }
            }
        }
    }
}

/// The first point of every curve is the operating point at those values, also
/// for the kinds of switch that ngspice 47 takes from one curve to the next.
#[test]
fn a_curve_starts_like_an_operating_point_for_every_kind_of_switch() {
    let circuit = "kinds\nvs s 0 1\nvz z 0 0\nrz z 0 1k\nvx x 0 0.5\nri x j 1\nvj j 0 0\n\
        r1 s o1 1k\ns1 o1 0 x 0 plus\nr2 s o2 1k\ns2 o2 0 x 0 plus on\n\
        r3 s o3 1k\ns3 o3 0 x 0 minus\nr4 s o4 1k\ns4 o4 0 x 0 minus on\n\
        r5 s o5 1k\nw5 o5 0 vj cur\nr6 s o6 1k\nw6 o6 0 vj cur on\n\
        r7 s o7 1k\nw7 o7 0 vj curm\nr8 s o8 1k\nw8 o8 0 vj curm on\n\
        .model plus sw vt=0.5 vh=0.2 ron=1 roff=1meg\n.model minus sw vt=0.5 vh=-0.2 ron=1 roff=1meg\n\
        .model cur csw it=0.5 ih=0.2 ron=1 roff=1meg\n.model curm csw it=0.5 ih=-0.2 ron=1 roff=1meg\n";
    let plot = |analysis: &str| {
        let deck = format!("{circuit}{analysis}\n.end\n");
        let mut run = Design::parse(&deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
        assert!(run.error().is_none(), "{analysis}: {:?}", run.error());
        run.plots.remove(0)
    };
    // The control of 0.5 is inside every band.
    let op = plot(".op");
    let start: Vec<bool> = (1..=8).map(|k| closed(&op, k)[0]).collect();
    assert_eq!(start, [false, true, true, true, false, true, true, true]);
    // Out of the band at its upper end, and at its lower end, three times each.
    let families = [".dc vx 0.5 0.9 0.2 vz 0 2 1", ".dc vx 0.5 0.1 -0.2 vz 0 2 1"].map(plot);
    for k in 1..=8 {
        let mut thrown = false;
        for family in &families {
            let states = closed(family, k);
            assert_eq!(states.len(), 9);
            for curve in states.chunks(3) {
                assert_eq!(curve[0], start[k - 1], "switch {k}: {states:?}");
                assert_eq!(curve, &states[..3], "switch {k}: {states:?}");
            }
            thrown |= states[2] != states[0];
        }
        // Each of them ends a curve in another state than the next one begins in.
        assert!(thrown, "switch {k}");
    }
}

/// With the temperature as the inner sweep the switches see it only through
/// their controls. This control falls with it from 0.8 V to 0.2 V.
#[test]
fn a_sweep_of_the_temperature_carries_the_state_along() {
    let deck = "warm\nvs s 0 1\ni1 0 c 1m\nrc c 0 800 tc1=-7.5m\n\
        r1 s o1 1k\ns1 o1 0 c 0 one\n.model one sw vt=0.5 vh=0.2 ron=1 roff=1meg\n\
        .options tnom=0\n";
    for (sweep, wanted) in [
        (".dc temp 0 100 12.5", [true, true, true, true, true, true, true, false, false]),
        (".dc temp 100 0 -12.5", [false, false, false, false, false, false, false, true, true]),
    ] {
        let run = Design::parse(&format!("{deck}{sweep}\n.end\n"), Path::new("t.cir"), &LoadOptions::default()).unwrap().run();
        let run = run.unwrap();
        assert!(run.error().is_none(), "{:?}", run.error());
        let plot = &run.plots[0];
        assert_eq!(closed(plot, 1), wanted, "{sweep}: {:?}", plot.signal("c"));
    }
}

/// Small-signal analyses solve an operating point of their own. Inside the band
/// it is the one that `on` and `off` choose, for the conductance and for the
/// noise alike, whatever ran before.
#[test]
fn noise_and_ac_agree_with_the_operating_point_inside_the_band() {
    for (word, r) in [("on", 100.0), ("off", 10e3)] {
        let deck = format!(
            "band\nvs s 0 dc 1 ac 1\nvc c 0 0.5\nr1 s o 1k\ns1 o 0 c 0 one {word}\n\
             .model one sw vt=0.5 vh=0.2 ron=100 roff=10k\n\
             .dc vc 0 0.5 0.1\n.dc vc 1 0.5 -0.1\n.op\n.ac lin 1 1k 1k\n.noise v(o) vs lin 1 1k 1k\n.end\n"
        );
        let run = Design::parse(&deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
        assert!(run.error().is_none(), "{:?}", run.error());
        let gain = r / (r + 1e3);
        let last = |plot: usize| *run.plots[plot].signal("o").unwrap().last().unwrap();
        assert!((last(0) - 10.0 / 11.0).abs() < 1e-6 && (last(1) - 1.0 / 11.0).abs() < 1e-6, "the sweeps before");
        assert!((run.plots[2].signal("o").unwrap()[0] - gain).abs() < 1e-6, "{word}: operating point");
        assert!((run.plots[3].signal("o").unwrap()[0] - gain).abs() < 1e-6, "{word}: ac");
        let exact = (4.0 * 1.380649e-23 * 300.15 * (1e3 * r / (1e3 + r))).sqrt();
        let noise = run.plots[4].signal("onoise_spectrum").unwrap()[0];
        assert!((noise / exact - 1.0).abs() < 1e-5, "{word}: noise {noise:e} instead of {exact:e}");
    }
}
