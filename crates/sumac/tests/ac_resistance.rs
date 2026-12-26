/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Resistors with another value for small signals, `ac=`.
//!
//! What ngspice 47 does was found by experiment. The gain of an AC analysis and
//! the way of the noise to the output go through the `ac=` value. So does the
//! thermal noise itself here, `4 k T / ac`. In ngspice it is that of the DC
//! resistance: 1 kohm with `ac=1meg` leaves 2 mV on 1 pF there, not the 64 uV of
//! `sqrt(kT/C)`, and a resistor that opens a loop for small signals drowns it.

use sumac::{Design, LoadOptions, Run};
use std::path::Path;

/// With the Boltzmann constant of ngspice, which is older and also the simulator's.
const FOUR_KT: f64 = 4.0 * 1.38064852e-23 * 300.15;

fn run(deck: &str) -> Run {
    let run = Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    run
}

fn close(got: f64, wanted: f64, tol: f64, what: &str) {
    assert!((got - wanted).abs() <= tol * wanted.abs(), "{what}: {got:e} instead of {wanted:e}");
}

/// Real part of the first value of a signal.
fn first(run: &Run, plot: usize, signal: &str) -> f64 {
    run.plots[plot].signal(signal).unwrap()[0]
}

#[test]
fn dividers_see_the_small_signal_value_in_ac_only() {
    let run = run("ac resistor\nv1 in 0 dc 2 ac 1\n\
        r1 in a 1k ac=10k\nr2 a 0 2k\n\
        x1 in b sub\nr3 b 0 2k\n\
        r4 in c 1k ac=10k m=2\nr5 c 0 2k\n\
        x2 in d sub m=2\nr6 d 0 2k\n\
        .subckt sub p n\nr1 p n 1k ac=10k\n.ends\n\
        .op\n.ac lin 1 1k 1k\n.end\n");
    for (node, dc, ac) in [("a", 4.0 / 3.0, 1.0 / 6.0), ("b", 4.0 / 3.0, 1.0 / 6.0), ("c", 1.6, 2.0 / 7.0), ("d", 1.6, 2.0 / 7.0)]
    {
        close(first(&run, 0, node), dc, 1e-12, &format!("dc at {node}"));
        close(first(&run, 1, node), ac, 1e-12, &format!("ac at {node}"));
    }
}

/// `ac=` far above and far below the DC value, as used to open or close a loop
/// for small signals only.
#[test]
fn extreme_ratios_lose_nothing() {
    for (dc, ac) in [
        (1.0, 1e15),
        (1e-3, 1e12),
        (1e-6, 1e9),
        (1e12, 1.0),
        (1e9, 1e-6),
        (1e15, 1e-9),
        (100.0, 1e-6),
        (1.0, 1e9),
        (1.0, 1e6),
        (1e3, 3e6),
        (1e3, 1e5),
        (1e6, 1.0),
    ] {
        let run = run(&format!(
            "loop\nv1 in 0 dc 1 ac 1\nr1 in a {dc:e} ac={ac:e}\nr2 a 0 {ac:e}\n.op\n.ac lin 1 1k 1k\n.end\n"
        ));
        close(first(&run, 0, "a"), ac / (dc + ac), 1e-12, &format!("dc, {dc:e} ohm"));
        close(first(&run, 1, "a"), 0.5, 1e-12, &format!("ac, {dc:e} ohm, ac={ac:e}"));
    }
}

/// A value for small signals that is tiny, or zero, in front of a load. The
/// load decides what flows. As a conductance of up to 1e12 S next to it, the
/// short would leave nothing of the current in the rounding of the voltages.
#[test]
fn a_short_for_small_signals_carries_the_current_of_its_load() {
    for (dc, ac, load) in [
        (1e9, 1e-6, 1e9),
        (1e9, 1e-12, 1e3),
        (1e3, 1e-12, 1e6),
        (1e3, 0.0, 1e6),
        (1e3, 1e-9, 1e6),
        (100.0, 1e-6, 1e-6),
        (1.0, 1e-4, 50.0),
        (1e-6, 1e3, 1e3),
    ] {
        let run = run(&format!(
            "short\nv1 in 0 dc 1 ac 1\nr1 in a {dc:e} ac={ac:e}\nr2 a 0 {load:e}\n.op\n.ac lin 1 1k 1k\n.end\n"
        ));
        // Like a resistance of zero, never less than a picoohm.
        let all = f64::max(ac, 1e-12) + load;
        let what = format!("{dc:e} ohm, ac={ac:e}, in front of {load:e} ohm");
        close(first(&run, 0, "a"), load / (dc + load), 1e-12, &format!("dc voltage, {what}"));
        close(first(&run, 0, "i(v1)"), -1.0 / (dc + load), 1e-12, &format!("dc current, {what}"));
        close(first(&run, 1, "a"), load / all, 1e-12, &format!("ac voltage, {what}"));
        close(first(&run, 1, "i(v1)"), -1.0 / all, 1e-12, &format!("ac current, {what}"));
    }
}

/// The capacitor sees the small-signal value.
#[test]
fn a_filter_has_its_corner_where_the_small_signal_value_puts_it() {
    let (r, c, f) = (10e3, 1e-9, 20e3);
    let run = run("filter\nv1 in 0 ac 1\nr1 in out 1k ac=10k\nc1 out 0 1n\n.ac lin 1 20k 20k\n.end\n");
    let w = std::f64::consts::TAU * f * r * c;
    let out = run.plots[0].signal("out").unwrap();
    close(out[0], 1.0 / (1.0 + w * w), 1e-12, "real part");
    close(out[1], -w / (1.0 + w * w), 1e-12, "imaginary part");
}

/// ngspice 47 has 8.31 and 9.20 nV here, for 1 kohm instead of 10 kohm.
#[test]
fn noise_is_that_of_the_small_signal_value() {
    for m in [1.0, 2.0] {
        let run = run(&format!(
            "noise\nv1 in 0 dc 2 ac 1\nr1 in a 1k ac=10k m={m}\nr2 a 0 2k\n.noise v(a) v1 lin 2 1k 2k\n.end\n"
        ));
        let resistance = 1.0 / (m / 10e3 + 1.0 / 2e3);
        let exact = (FOUR_KT * resistance).sqrt();
        close(first(&run, 0, "onoise_spectrum"), exact, 1e-10, "output");
        close(first(&run, 0, "inoise_spectrum"), exact / (resistance * m / 10e3), 1e-10, "input");
    }
}

/// Whatever the resistance, `sqrt(kT/C)` stays on a capacitor, 64.4 uV on 1 pF.
#[test]
fn a_capacitor_gets_no_more_noise_than_it_can_have() {
    for (dc, ac, corner) in [(1e3, 1e6, 1.6e5), (1e6, 1e3, 1.6e8), (1e-3, 1e4, 1.6e7)] {
        let run = run(&format!(
            "filter\nv1 in 0 ac 1\nr1 in out {dc:e} ac={ac:e}\nc1 out 0 1p\n.noise v(out) v1 dec 50 1 {:e}\n.end\n",
            1e4 * corner
        ));
        close(first(&run, 1, "v(onoise_total)"), (0.25 * FOUR_KT / 1e-12f64).sqrt(), 2e-3, &format!("{dc:e} ohm, ac={ac:e}"));
    }
}

/// The usual reason for `ac=`: a loop that is closed for the operating point and open for
/// small signals. What is seen at its open end is the divider alone, 5 kohm.
#[test]
fn a_resistor_that_opens_a_loop_is_not_heard() {
    let run = run("loop\nv1 inp 0 dc 0.6 ac 1\ne1 out 0 inp inn 1000\nrf out fb 10k\nrg fb 0 10k\n\
        r1 fb inn 1m ac=1e9\nc1 inn 0 1\n.noise v(fb) v1 lin 1 1k 1k\n.end\n");
    close(first(&run, 0, "onoise_spectrum"), (FOUR_KT * 5e3).sqrt(), 1e-5, "at the divider");
}
