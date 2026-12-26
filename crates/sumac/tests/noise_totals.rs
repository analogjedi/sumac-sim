/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The totals of `.noise`: the noise from the start frequency to the stop frequency, whatever
//! the steps between them are. ngspice adds up the printed points only.

use sumac::{Design, LoadOptions, Run};
use std::path::Path;

const KT: f64 = 1.38064852e-23 * 300.15;

fn run(deck: &str) -> Run {
    let run = Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none() && run.warnings.is_empty(), "{:?} {:?} in\n{deck}", run.error(), run.warnings);
    run
}

/// Of the first `.noise` of a deck: how many points it has, and the totals at the output and at
/// the input.
fn totals(circuit: &str, sweep: &str) -> (usize, f64, f64) {
    let run = run(&format!("title\n{circuit}\n.noise v(out) vin {sweep}\n.end\n"));
    let total = |name: &str| run.plots[1].signal(name).unwrap()[0];
    (run.plots[0].signal("frequency").unwrap().len(), total("v(onoise_total)"), total("v(inoise_total)"))
}

fn close(got: f64, want: f64, part: f64, what: &str) {
    assert!((got / want - 1.0).abs() <= part, "{what}: {got:e} instead of {want:e}");
}

/// The last step of a decade or an octave seldom ends at the stop frequency. Where it does not,
/// the noise beyond the last point was missing: 11 % here in the first case, and all of it in
/// the second one, whose sweep has one point. The points of the sweep stay what they are.
#[test]
fn they_reach_the_stop_frequency() {
    let circuit = "vin in 0 ac 1\nr1 in out 1k\nr2 out 0 1k";
    for (sweep, points, band) in [
        ("dec 5 1 20k", 22, 20e3 - 1.0),
        ("dec 10 1k 1.2k", 1, 200.0),
        ("dec 1 1k 500k", 3, 499e3),
        ("oct 3 1k 5k", 7, 4e3),
        ("lin 1 1k 5k", 1, 4e3),
        ("lin 5 1k 5k", 5, 4e3),
        ("dec 10 1 1meg", 61, 1e6 - 1.0),
        ("lin 1 1k 1k", 1, 0.0),
    ] {
        let (seen, output, input) = totals(circuit, sweep);
        assert_eq!(seen, points, "{sweep}");
        let want = (4.0 * KT * 500.0 * band).sqrt();
        if band == 0.0 {
            assert_eq!((output, input), (0.0, 0.0), "{sweep}");
        } else {
            close(output, want, 1e-9, sweep);
            close(input, 2.0 * want, 1e-9, sweep);
        }
    }
}

/// A tank leaves `sqrt(kT/C)` on its capacitor like every other circuit, however narrow its
/// resonance is against the steps. At 10 points a decade and `Q = 100` the points alone give
/// twice as much, or half, according to where they fall.
#[test]
fn a_resonance_between_the_points_counts() {
    for (f0, c, q) in [(1e6, 1e-9, 100.0), (1.234e6, 1e-9, 1e3), (2.4e9, 1e-12, 20.0), (32768.0, 1e-12, 5e4)] {
        let w = std::f64::consts::TAU * f0;
        let l = 1.0 / (w * w * c);
        let circuit = format!("vin in 0 ac 1\nr1 in a {:e}\nl1 a out {l:e}\nc1 out 0 {c:e}", w * l / q);
        for sweep in ["dec 10 1 1t", "dec 1 1 1t", "dec 100 1 1t", "lin 100 1 1t"] {
            close(totals(&circuit, sweep).1, (KT / c).sqrt(), 2e-3, &format!("{f0:e} Hz, Q = {q}, {sweep}"));
        }
    }
}

/// A low-pass of one resistor needs no more than one point a decade for the same.
#[test]
fn a_coarse_sweep_is_enough_for_a_smooth_spectrum() {
    for sweep in ["dec 1 1 1t", "dec 3 1 1t", "dec 30 1 1t", "oct 1 1 1t", "lin 2 1 1t"] {
        let (_, output, _) = totals("vin in 0 ac 1\nr1 in out 10k\nc1 out 0 1p", sweep);
        close(output, (KT / 1e-12).sqrt(), 1e-3, sweep);
    }
}

/// Where only capacitors hold a node, or two inductors lie side by side, the equations leave
/// something open, and laws of conservation settle it: also at the frequencies that the sum asks
/// for between those of the sweep. The capacitors keep `sqrt(kT/C)`, and between two equal ones
/// is half of it.
#[test]
fn nodes_that_nothing_holds_have_their_part_of_the_noise() {
    let half = (KT / 1e-12).sqrt() / 2.0;
    let filter = "vin in 0 ac 1\nr1 in a 10k\nc1 a out 2p\nc2 out 0 2p";
    // 159 MHz, Q = 100: the points of a sweep pass it by.
    let tank = "vin in 0 ac 1\nr1 in a 10\nl1 a b 1u\nc1 b out 2p\nc2 out 0 2p";
    let side_by_side = "vin in 0 ac 1\nr1 in out 100k\nl1 out 0 2u\nl2 out 0 2u\nc1 out 0 1p";
    for sweep in ["dec 1 1 1t", "dec 10 1 1t", "lin 2 1 1t"] {
        close(totals(filter, sweep).1, half, 1e-3, &format!("filter, {sweep}"));
        close(totals(tank, sweep).1, half, 2e-3, &format!("tank, {sweep}"));
        close(totals(side_by_side, sweep).1, 2.0 * half, 2e-3, &format!("two inductors, {sweep}"));
    }
}

/// How a current into such a node moves the output, the laws alone tell. The noise of the
/// resistor is that of a voltage `e` in series with it, and `e` needs `s C e` at the input: it
/// grows with the frequency without end.
#[test]
fn the_input_noise_of_a_node_that_nothing_holds() {
    let (r, c, stop) = (10e3, 1e-12, 1e12f64);
    for sweep in ["dec 1 1 1t", "dec 10 1 1t"] {
        let run = run(&format!("title\niin 0 a ac 1\nc1 a 0 1p\nr1 a out 10k\nc2 out 0 1p\n.noise v(out) iin {sweep}\n.end\n"));
        let total = |name: &str| run.plots[1].signal(name).unwrap()[0];
        close(total("v(onoise_total)"), (KT / (2.0 * c)).sqrt(), 1e-3, sweep);
        let want = (4.0 * KT * r * (stop.powi(3) - 1.0) / 3.0).sqrt() * std::f64::consts::TAU * c;
        close(total("i(inoise_total)"), want, 1e-9, sweep);
    }
}

/// There is an end to the search for resonances, and the run says so. Here are 60 of them.
#[test]
fn more_resonances_than_can_be_followed_are_told() {
    let mut deck = String::from("ladder\nvin n0 0 ac 1\n");
    for k in 1..=60 {
        deck += &format!("l{k} n{} m{k} 1u\nr{k} m{k} n{k} 1u\nc{k} n{k} 0 1n\n", k - 1);
    }
    deck += ".noise v(n60) vin dec 10 1 1g\n.end\n";
    let run = Design::parse(&deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none());
    let message = "noise: more resonances than could be followed: the totals may be wrong, unless the sweep gets more points";
    assert_eq!(run.warnings, [message]);
}
