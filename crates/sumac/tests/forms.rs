/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The forms of `.tran` and `.dc` that LTspice has besides those of SPICE, and an analysis in the
//! words of a command.

use sumac::{Design, ErrorKind, LoadOptions, Plot, PlotKind};
use std::path::Path;

fn design(cards: &str) -> Design {
    Design::parse(&format!("forms\n{cards}\n.end\n"), Path::new("deck.cir"), &LoadOptions::default()).unwrap()
}

fn plot(cards: &str) -> Plot {
    let mut run = design(cards).run().unwrap();
    assert!(run.error().is_none(), "{cards}: {:?}", run.error());
    assert_eq!(run.plots.len(), 1, "{cards}");
    run.plots.remove(0)
}

/// 1 uF at 1 V over 1k: exp(-t / 1 ms).
const DECAY: &str = "r1 a 0 1k\nc1 a 0 1u ic=1\n";

#[test]
fn a_transient_analysis_without_a_step() {
    let alone = plot(&format!("{DECAY}.tran 5m uic"));
    let (time, v) = (alone.signal("time").unwrap(), alone.signal("a").unwrap());
    assert_eq!((time[0], time[time.len() - 1]), (0.0, 5e-3));
    for (t, v) in time.iter().zip(v) {
        let expected = (-t / 1e-3).exp();
        assert!((v - expected).abs() < 2e-3, "{v} instead of {expected} at {t}");
    }
    // A step of 0 is none. Then a fiftieth of the time shown is the longest, as it is for every
    // longer step.
    assert!(time.windows(2).all(|t| t[1] - t[0] <= 1e-4 * (1.0 + 1e-9)));
    assert_eq!(alone, plot(&format!("{DECAY}.tran 0 5m uic")));
    assert_eq!(alone, plot(&format!("{DECAY}.tran {{5m/50}} 5m uic")));
    let late = plot(&format!("{DECAY}.tran 0 5m 1m uic"));
    assert_eq!(late, plot(&format!("{DECAY}.tran {{(5m-1m)/50}} 5m 1m uic")));
    assert_eq!(late.signal("time").unwrap()[0], 1e-3);
    let fine = plot(&format!("{DECAY}.tran 0 5m 0 10u uic"));
    assert!(fine.points() >= 500);
}

/// 1 V to 1000 V over 1k and 3k.
#[test]
fn a_dc_sweep_over_a_list_and_in_decades() {
    let divider = "v1 a 0 7\nr1 a b 1k\nr2 b 0 3k\n";
    let list = plot(&format!("{divider}.dc v1 list 4 -8 0.4"));
    assert_eq!(list.info.name, PlotKind::DcSweep.title());
    assert_eq!(list.columns[0], [4.0, -8.0, 0.4]);
    for (v, expected) in list.signal("b").unwrap().iter().zip([3.0, -6.0, 0.3]) {
        assert!((v - expected).abs() < 1e-9);
    }
    let decades = plot(&format!("{divider}.dc dec v1 1 1k 1"));
    for (v, expected) in decades.signal("b").unwrap().iter().zip([0.75, 7.5, 75.0, 750.0]) {
        assert!((v / expected - 1.0).abs() < 1e-9);
    }
    assert_eq!(decades.points(), 4);
}

/// A list of the values that an even sweep has is that sweep, to the last bit: over sources and
/// over the temperature, inside and outside.
#[test]
fn a_list_walks_like_an_even_sweep() {
    let diode = "v1 a 0 0\nr1 a b 1k\nd1 b 0 junction\n.model junction d is=1e-14 rs=5 cjo=1p\nv2 c b 0.1\nr2 c 0 2k\n";
    let same = |even: &str, listed: &str| {
        let [even, listed] = [even, listed].map(|card| plot(&format!("{diode}{card}")));
        assert_eq!(even, listed);
        even.points()
    };
    let volts = "0 {0+1*0.1} {0+2*0.1} {0+3*0.1} {0+4*0.1} {0+5*0.1} {0+6*0.1} {0+7*0.1} {0+8*0.1}";
    assert_eq!(same(".dc v1 0 0.8 0.1", &format!(".dc v1 list {volts}")), 9);
    assert_eq!(same(".dc v1 0 0.8 0.1 v2 0 1 0.5", &format!(".dc v1 list {volts} v2 0 1 0.5")), 27);
    assert_eq!(same(".dc v1 0 0.8 0.1 temp 0 100 50", &format!(".dc v1 list {volts} temp list 0 50 100")), 27);
    assert_eq!(same(".dc temp 100 0 -50 v1 0 0.8 0.4", ".dc temp list 100 50 0 v1 list 0 0.4 0.8"), 9);
}

/// What a `.control` block does with `tran` and the like: another analysis than the netlist's,
/// and sources that take their times from it.
#[test]
fn a_circuit_for_one_analysis() {
    let deck = design("v1 a 0 pulse(0 1 0 0 0 1m 2m)\nr1 a b 1k\nc1 b 0 1u\n.tran 10u 4m\n.op");
    let run = |words: &[&str]| {
        let circuit = deck.circuit_for(words).unwrap();
        assert_eq!(circuit.analyses.len(), 1);
        Design::from_circuit(circuit).run().unwrap().plots.remove(0)
    };
    // The edges of the pulse are the step.
    let alone = |card: &str| plot(&format!("v1 a 0 pulse(0 1 0 0 0 1m 2m)\nr1 a b 1k\nc1 b 0 1u\n{card}"));
    assert_eq!(run(&["TRAN", "100u", "4m"]), alone(".tran 100u 4m"));
    assert_ne!(run(&["tran", "100u", "4m"]).columns, alone(".tran 10u 4m").columns);
    assert_eq!(run(&["tran", "10u", "4m"]), alone(".tran 10u 4m"));
    assert_eq!(run(&["ac", "dec", "10", "1", "1k"]).info.name, PlotKind::Ac.title());
    let wrong = |words: &[&str]| {
        let e = deck.circuit_for(words).unwrap_err();
        assert_eq!(e.kind, ErrorKind::Argument);
        e.to_string()
    };
    assert_eq!(wrong(&["tran"]), "the form is 'tran step stop [start [max_step]] [uic]' or 'tran stop [uic]'");
    assert_eq!(wrong(&["dc", "v3", "0", "1", "1"]), "there is no element 'v3' (did you mean 'v1'?)");
}
