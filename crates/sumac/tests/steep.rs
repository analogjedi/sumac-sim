/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Devices far steeper than a silicon junction, and things that jump. A Newton
//! correction on an exponential is about one e-fold however wrong the current
//! still is, so a small one proves nothing here. The wrong answers these circuits
//! have had were not small: -308 V in a circuit with 5 V, without a message.
//!
//! `tests/families` runs many more circuits of these kinds and compares with
//! ngspice.

use sumac::{Design, LoadOptions, Plot};
use std::path::Path;

fn run(deck: &str, reltol: f64) -> Result<Plot, String> {
    let deck = deck.replace(".end\n", &format!(".options reltol={reltol}\n.end\n"));
    let run = Design::parse(&deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    match run.error() {
        Some(e) => Err(e.to_string()),
        None => Ok(run.plots.into_iter().next().unwrap()),
    }
}

fn range(p: &Plot, name: &str) -> (f64, f64) {
    let y = p.signal(name).unwrap();
    (y.iter().copied().fold(f64::MAX, f64::min), y.iter().copied().fold(f64::MIN, f64::max))
}

/// A ramp of current charges 1 nF up to a clamp on a rail. `volts` is the voltage
/// that multiplies the current of the clamp by e.
fn ramp_into(clamp: &str, volts: f64, rail: f64, reltol: f64) {
    let end = 2.0 * (2.0 * 1e-9 * rail).sqrt();
    let deck = format!(
        "clamp\nI1 0 x pwl(0 0 {end:e} {end:e})\nC1 x 0 1n\nR1 x 0 100meg\n{clamp}\nVr r 0 {rail}\n.tran {:e} {end:e}\n.end\n",
        end / 200.0
    );
    let what = format!("{clamp}, {rail} V, reltol {reltol}");
    let p = run(&deck, reltol).unwrap_or_else(|e| panic!("{what}: {e}"));
    let (low, high) = range(&p, "v(x)");
    let top = rail + volts * (end / 1e-9f64).ln();
    assert!(low > -1e-3 && high < top + (2.0 * reltol * rail).min(0.3), "{what}: {low} V to {high} V, clamp at {top} V");
    let last = *p.signal("v(x)").unwrap().last().unwrap();
    assert!((last - top).abs() < 0.05, "{what}: ends at {last} V, not {top} V");
}

/// The usual ideal diode of power electronics: a small emission coefficient.
#[test]
fn an_ideal_diode_clamps() {
    for rail in [5.0, 48.0, 400.0] {
        for n in [0.1, 0.01, 0.001] {
            for reltol in [1e-2, 1e-3, 1e-4, 1e-5] {
                ramp_into(&format!("D1 x r di\n.model di d(is=1e-9 n={n})"), n * 0.025865, rail, reltol);
            }
        }
    }
}

/// Junctions limit Newton's steps by their own steepness, not by that of silicon.
#[test]
fn a_steep_transistor_clamps() {
    for rail in [5.0, 48.0] {
        for n in [0.1, 0.02] {
            for reltol in [1e-2, 1e-3, 1e-4] {
                let clamp = format!("Q1 x x r q\n.model q npn(is=1e-9 bf=100 nf={n} nr={n})");
                ramp_into(&clamp, n * 0.025865, rail, reltol);
            }
        }
    }
}

/// A junction charges a large capacitor through a resistor for 30 periods. What is left
/// over at its node in each step is small and always has the same sign.
#[test]
fn what_passes_a_junction_arrives() {
    let deck = "peak\nV1 in 0 sin(0 3 10meg)\nR0 in y 1k\nQ1 y y x 0 q\nD2 0 y d\nRx x out 1k\nCx x 0 20f\n\
        Co out e 20p\nRe e 0 10m\n.model q npn is=1e-16 bf=100 vaf=50 cje=20f cjc=10f tf=20p\n\
        .model d d is=1e-15 cjo=10f tt=100p\n.tran 1n 3u 0 0.5n\n.end\n";
    let end = |reltol| *run(deck, reltol).unwrap().signal("v(out)").unwrap().last().unwrap();
    let right = end(1e-6);
    for reltol in [1e-2, 1e-3] {
        let off = end(reltol) - right;
        assert!(off.abs() < 1.5e-4, "reltol {reltol}: {off:e} V missing of {right} V");
    }
}

/// The current of a source that holds a node is what the devices draw at that very
/// point, not at one close by.
#[test]
fn a_source_carries_what_the_devices_draw() {
    let deck = "source\nV1 a 0 sin(0 0.7 1k)\nD1 a 0 d\n.model d d(is=1e-14)\n.tran 10u 2m\n.end\n";
    let p = run(deck, 1e-2).unwrap();
    let (v, i) = (p.signal("v(a)").unwrap(), p.signal("i(v1)").unwrap());
    let vt = 1.380649e-23 * 300.15 / 1.602176634e-19;
    for (v, i) in v.iter().zip(i).filter(|p| *p.0 > 0.4) {
        let want = 1e-14 * ((v / vt).exp() - 1.0);
        assert!((i / -want - 1.0).abs() < 1e-3, "{i} A at {v} V instead of {} A", -want);
    }
}

/// A ramp of 100 kV/s across 1 nF and 10 kilohm: its source carries 0.1 mA and what the
/// resistor takes, whatever happens beside it. The step across a jump is 1e-14 s long,
/// and the node may be 1 nV behind its source there. That is nothing as a voltage, and
/// the whole current if the charge is counted at that voltage instead of as it is kept.
#[test]
fn a_source_carries_what_the_charges_take() {
    let deck = "ramp\nV1 a 0 pwl(0 0 20u 2)\nC1 a 0 1n\nR1 a 0 10k\nB1 z 0 V = time > 4.9u ? 1 : 0\nRz z 0 1k\n\
        .tran 10n 10u\n.end\n";
    let p = run(deck, 1e-3).unwrap();
    let (t, i) = (p.signal("time").unwrap(), p.signal("i(v1)").unwrap());
    for (t, i) in t.iter().zip(i).filter(|p| *p.0 > 1e-7) {
        let want = -(1e-4 + 10.0 * t);
        assert!((i / want - 1.0).abs() < 1e-3, "{i} A at {t} s instead of {want} A");
    }
}

/// A triangle wave across 1 nF carries 4 mA at every time. The corner that ends its 20th
/// period is computed one rounding step before the end of the run. In a step from the
/// one to the other the wave does not move, which would make 0 A.
#[test]
fn a_corner_just_before_the_end_is_the_end() {
    let deck = "triangle\nV1 a 0 pulse(0 1 0 250n 250n 0 500n)\nC1 a 0 1n\n.tran 10n 10u\n.end\n";
    let p = run(deck, 1e-3).unwrap();
    let (t, i) = (p.signal("time").unwrap(), p.signal("i(v1)").unwrap());
    for (t, i) in t.iter().zip(i).filter(|p| *p.0 > 0.0) {
        assert!((i.abs() / 4e-3 - 1.0).abs() < 1e-3, "{i} A at {t} s");
    }
}

/// Nothing tells the engine how steep a behavioural source is.
#[test]
fn a_steep_behavioural_source_clamps() {
    for rail in [5.0, 48.0, 400.0] {
        for volts in [25e-3, 2e-3, 0.2e-3, 1e-6] {
            for reltol in [1e-2, 1e-3, 1e-4, 1e-5] {
                ramp_into(&format!("B1 x r I = 1e-9*(exp(min((v(x)-v(r))/{volts}, 60)) - 1)"), volts, rail, reltol);
            }
        }
    }
}

/// The same clamps at rest and swept, against the solution of their equation.
#[test]
fn steep_clamps_have_the_right_operating_points() {
    for rail in [5.0, 48.0, 400.0] {
        for volts in [2.5e-3, 25e-6, 1e-6] {
            let diode = format!("D1 x r di\n.model di d(is=1e-9 n={})", volts / 0.025865);
            let source = format!("B1 x r I = 1e-9*(exp(min((v(x)-v(r))/{volts}, 60)) - 1)");
            for clamp in [diode, source] {
                let deck = format!("clamp\nI1 0 x 1m\nR1 x 0 100meg\n{clamp}\nVr r 0 {rail}\n");
                for analysis in [".op".to_string(), ".dc I1 0 1m 0.1m".into(), format!(".dc Vr 0 {rail} {}", rail / 10.0)] {
                    let p = run(&format!("{deck}{analysis}\n.end\n"), 1e-3).unwrap_or_else(|e| panic!("{clamp}, {analysis}: {e}"));
                    let last = *p.signal("v(x)").unwrap().last().unwrap();
                    let want = rail + volts * ((1e-3 - rail / 1e8) / 1e-9f64).ln();
                    assert!((last - want).abs() < 0.01 * volts + 1e-9 * rail, "{clamp}, {rail} V, {analysis}: {last} V, not {want} V");
                }
            }
        }
    }
}

/// Closes at 70 V, opens at 50 V.
const SWITCH: &str = "relaxation oscillator\nV1 s 0 100\nR1 s x 1meg\nC1 x 0 1n\nS1 x y x 0 neon\nR2 y 0 1k\n\
    .model neon sw(vt=60 vh=10 ron=1 roff=1e12)\n.ic v(x)=0\n.tran 10u 6m uic\n.end\n";
const STEP: &str = "comparator\nV1 x 0 sin(0 1 1k)\nB1 y 0 V = 5*u(v(x) - 0.3)\nR1 y z 1k\nR2 z 0 1k\n.tran 10u 3m\n.end\n";
const FEEDBACK: &str = "comparator with positive feedback\nVr ref 0 2.5\nB1 c 0 V = 2.5 + 2.5*tanh(1e4*(v(p)-v(n)))\nRo c o 1k\n\
    Co o 0 10p\nR1 o p 10k\nR2 p ref 10k\nR3 o n 100k\nC3 n 0 1n\n.ic v(n)=0 v(o)=5 v(p)=3.75 v(c)=5\n.tran 2u 2m uic\n.end\n";

/// Mean time between rising crossings of `level`.
fn period(p: &Plot, name: &str, level: f64) -> f64 {
    let (t, y) = (&p.columns[0][..], p.signal(name).unwrap());
    let ups: Vec<f64> = (1..t.len())
        .filter(|&k| y[k - 1] < level && y[k] >= level)
        .map(|k| t[k - 1] + (t[k] - t[k - 1]) * (level - y[k - 1]) / (y[k] - y[k - 1]))
        .collect();
    (ups[ups.len() - 1] - ups[1]) / (ups.len() - 2) as f64
}

fn check_switch(p: &Plot) {
    let t = period(p, "v(x)", 60.0);
    assert!((t / 511.163e-6 - 1.0).abs() < 0.01, "period {t:e} s");
}
fn check_step(p: &Plot) {
    let (low, high) = range(p, "v(z)");
    assert!(low.abs() < 1e-3 && (high - 2.5).abs() < 1e-2, "{low} V to {high} V");
}
fn check_feedback(p: &Plot) {
    let t = period(p, "v(o)", 2.5);
    assert!((t / 220.539e-6 - 1.0).abs() < 1e-3, "period {t:e} s");
}

/// Nothing announces when a switch is thrown or a step function steps: the engine
/// has to find the moment, end a step there, and start afresh.
#[test]
fn a_switch_makes_an_oscillator() {
    for reltol in [1e-2, 1e-3, 1e-4, 1e-5] {
        let p = run(SWITCH, reltol).unwrap();
        check_switch(&p);
        assert!(p.points() < 1500, "{} points at reltol {reltol}", p.points());
    }
}
#[test]
fn a_step_function_makes_a_comparator() {
    for reltol in [1e-2, 1e-3, 1e-4, 1e-5] {
        let p = run(STEP, reltol).unwrap();
        check_step(&p);
        // Up at 0.3 V, down at 0.3 V, and nothing in between, to a tolerance.
        let (t, z) = (&p.columns[0], p.signal("v(z)").unwrap());
        for k in 1..t.len() {
            if (z[k] > 1.0) != (z[k - 1] > 1.0) {
                let x = (std::f64::consts::TAU * 1e3 * t[k]).sin();
                assert!((x - 0.3).abs() < reltol + 2e-6, "steps at {x} V, reltol {reltol}");
            }
        }
    }
}
/// These tolerances once took 586,711 steps and more: of a series of very short steps
/// each replaced the point before, so predictions rested on old ones.
#[test]
fn a_comparator_oscillator_needs_no_tiny_steps() {
    for reltol in [6.31e-7, 1e-6, 3.16e-6, 1e-5, 1e-4, 1e-3] {
        let p = run(FEEDBACK, reltol).unwrap();
        check_feedback(&p);
        assert!(p.points() < 9_000, "{} points at reltol {reltol}", p.points());
    }
}

/// A step-down converter with an ideal switch and a diode: at every edge the node
/// between them jumps, and one change of state calls for the next.
#[test]
fn a_switched_converter_runs() {
    let deck = "buck\nVin in 0 12\nVg g 0 pulse(0 5 0 10n 10n 4u 10u)\nS1 in sw g 0 sm\nD1 0 sw dd\n.model dd d(is=1e-12 rs=10m)\n\
        .model sm sw(vt=2.5 vh=0.1 ron=10m roff=1e7)\nL1 sw o 22u\nC1 o 0 47u\nR1 o 0 2\n.tran 0.2u 1m\n.end\n";
    for reltol in [1e-2, 1e-3, 1e-4] {
        let p = run(deck, reltol).unwrap();
        let (t, o, sw) = (&p.columns[0], p.signal("v(o)").unwrap(), p.signal("v(sw)").unwrap());
        // The mean of the voltage before the choke is that of the output.
        let mean = |y: &[f64]| {
            let late = (1..t.len()).filter(|&k| t[k - 1] >= 0.9e-3);
            late.map(|k| 0.5 * (y[k] + y[k - 1]) * (t[k] - t[k - 1])).sum::<f64>() / 0.1e-3
        };
        assert!((mean(sw) - mean(o)).abs() < 0.03, "{} V before, {} V behind the choke", mean(sw), mean(o));
        assert!((4.0..4.8).contains(&mean(o)), "{} V", mean(o));
        assert!(range(&p, "v(sw)").0 > -2.0 && range(&p, "v(sw)").1 < 12.1);
    }
}

/// Four comparators, each of which waits for the one before.
#[test]
fn one_jump_may_cause_the_next() {
    let deck = "chain\nV1 x 0 pwl(0 0 1m 1)\nB1 a 0 V = v(x)>0.2 ? 1:0\nB2 b 0 V = v(a)>0.5 ? 2:0\nB3 c 0 V = u(v(b)-1)*3\n\
        B4 d 0 V = v(c)>1 && v(a)>0.5 ? 4 : 1\nR1 d 0 1k\n.tran 10u 1m\n.end\n";
    for reltol in [1e-2, 1e-3, 1e-5] {
        let p = run(deck, reltol).unwrap();
        for (t, d) in p.columns[0].iter().zip(p.signal("v(d)").unwrap()) {
            let want = if *t > 0.2e-3 { 4.0 } else { 1.0 };
            assert!((t - 0.2e-3).abs() < 2.0 * reltol * 1e-3 || (d - want).abs() < 1e-9, "{d} V at {t:e} s");
        }
    }
}

/// A regulator without hysteresis rides on its threshold.
#[test]
fn a_regulator_rides_on_its_threshold() {
    let deck = "regulator\nB1 y 0 V = v(c) < 5 ? 10 : 0\nR1 y c 1k\nC1 c 0 1u\nR2 c 0 10k\n.ic v(c)=0\n.tran 20u 5m uic\n.end\n";
    let p = run(deck, 1e-3).unwrap();
    for (t, c) in p.columns[0].iter().zip(p.signal("v(c)").unwrap()).filter(|p| *p.0 > 1e-3) {
        assert!((c - 5.0).abs() < 0.01, "{c} V at {t:e} s");
    }
}

/// Where no state fits, there is no solution, and the engine says so.
#[test]
fn a_contradiction_is_reported() {
    let deck = "contradiction\nV1 x 0 pwl(0 0 1m 1)\nB1 y 0 V = v(y)+v(x)>0.7 ? 0 : 0.5\nR1 y 0 1k\n.tran 10u 1m\n.end\n";
    let e = run(deck, 1e-3).map(|_| ()).unwrap_err();
    assert!(e.contains("back and forth at t = 2.0") && e.contains("v(y)"), "{e}");
}
