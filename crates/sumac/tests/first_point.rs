/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! With `uic` the row at time 0 is the state just after it: what the circuit holds
//! the instant after sources and initial conditions are applied.

use sumac::{Design, LoadOptions, Run};
use std::path::{Path, PathBuf};

fn run(netlist: &str) -> Run {
    let run = Design::parse(netlist, Path::new("first.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    run
}
/// The named signal of the first analysis of a netlist.
fn signal(netlist: &str, name: &str) -> Vec<f64> {
    run(netlist).plots[0].signal(name).unwrap().to_vec()
}

#[test]
fn the_first_point_has_the_initial_voltage_of_a_capacitor() {
    let v = signal("t\nr1 a 0 1k\nc1 a 0 1n ic=1\n.tran 10n 1u uic\n.end\n", "v(a)");
    assert!((v[0] - 1.0).abs() < 1e-6, "v(a) at time 0 is {} V, the capacitor holds 1 V", v[0]);
}

#[test]
fn the_first_point_follows_the_initial_current_of_an_inductor() {
    let v = signal("t\nr1 a 0 1k\nl1 a 0 1u ic=1m\n.tran 1n 5n uic\n.end\n", "v(a)");
    assert!((v[0] + 1.0).abs() < 1e-6, "v(a) at time 0 is {} V, 1 mA through 1 kOhm gives -1 V", v[0]);
}

#[test]
fn the_first_point_has_the_voltage_of_a_source() {
    let v = signal("t\nv1 in 0 1\nr1 in out 1k\nc1 out 0 1n\n.tran 10n 1u uic\n.end\n", "v(in)");
    assert!((v[0] - 1.0).abs() < 1e-6, "v(in) at time 0 is {} V, the source holds 1 V", v[0]);
}

#[test]
fn the_first_point_is_a_state_of_the_circuit() {
    let deck = "t\nv1 s 0 1.2\nr1 s a 1k\nc1 a 0 1n ic=0.3\n.save v(s) v(a) i(v1)\n.tran 10n 200n uic\n.end\n";
    let r = run(deck);
    let first = |name: &str| r.plots[0].signal(name).unwrap()[0];
    assert!((first("v(s)") - 1.2).abs() < 1e-9 && (first("v(a)") - 0.3).abs() < 1e-6);
    assert!((first("i(v1)") + 0.9e-3).abs() < 1e-8, "{} A", first("i(v1)"));
    // Nothing here contradicts anything, and nothing jumps.
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    let path = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/corpus/repro/uic_first_sample.cir"));
    let a = signal(&std::fs::read_to_string(path).unwrap(), "v(a)");
    assert!((a[0] - 1.8).abs() < 1e-9, "{} V", a[0]);
}

/// The current of a source at time 0 is what flows after the charges have moved, not
/// what moved them, and the current of a ramp into a capacitor is there from the start.
#[test]
fn the_first_point_has_the_currents_that_flow_then() {
    let deck = "t\nv1 s 0 1.2\nr1 s 0 1k\nc1 s 0 1n\nv2 p 0 pwl(0 0 1u 2)\nc2 p 0 1n\n.tran 10n 1u uic\n.end\n";
    let r = run(deck);
    let first = |name: &str| r.plots[0].signal(name).unwrap()[0];
    assert!((first("i(v1)") + 1.2e-3).abs() < 1e-8, "{} A", first("i(v1)"));
    assert!((first("i(v2)") + 2e-3).abs() < 2e-6, "{} A", first("i(v2)"));
}

#[test]
fn sources_win_over_initial_conditions_and_the_run_says_so() {
    // Through nothing: the capacitor has to follow.
    let r = run("t\nv1 s 0 1.2\nc1 s 0 1n ic=0.3\nc2 s 0 1n ic=1.2\nr1 s 0 1k\n.tran 10n 1u uic\n.end\n");
    assert!((r.plots[0].signal("v(s)").unwrap()[0] - 1.2).abs() < 1e-9);
    assert_eq!(r.warnings.len(), 1, "{:?}", r.warnings);
    let w = &r.warnings[0];
    assert!(w.contains("c1") && w.contains("v1") && !w.contains("c2"), "{w}");
    // Two capacitors in a row share the source's charge.
    let r = run("t\nv1 s 0 1\nc1 s m 1n ic=0\nc2 m 0 3n ic=0\nr1 m 0 1meg\n.tran 10n 1u uic\n.end\n");
    let m = r.plots[0].signal("v(m)").unwrap()[0];
    assert!((m - 0.25).abs() < 1e-6, "v(m) is {m} V");
    // A coil in series with a source of current.
    let r = run("t\ni1 0 a 2m\nl1 a b 1u ic=5m\nr1 b 0 1k\n.tran 1n 100n uic\n.end\n");
    let b = r.plots[0].signal("v(b)").unwrap()[0];
    assert!((b - 2.0).abs() < 1e-6, "v(b) is {b} V");
    assert!(r.warnings.len() == 1 && r.warnings[0].contains("l1") && r.warnings[0].contains("i1"), "{:?}", r.warnings);
}

/// What flows in the first moment is no contradiction.
#[test]
fn a_circuit_that_starts_moving_is_not_warned_about() {
    let r = run("t\nl1 x m 159u ic=0\nr1 m 0 5\nc1 x 0 159p ic=1\n.tran 20n 3u uic\n.end\n");
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    let first = |name: &str| r.plots[0].signal(name).unwrap()[0];
    assert!((first("v(x)") - 1.0).abs() < 1e-12 && first("i(l1)").abs() < 1e-12, "{} V, {} A", first("v(x)"), first("i(l1)"));
}
