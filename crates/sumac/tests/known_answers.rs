/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Circuits whose answer follows from their equations, and which simulators have
//! got wrong without a word: a Newton iteration that stops at a point where the
//! currents do not balance, a long step that turns a growing mode round, and a
//! source that does something between two steps.

use sumac::{Design, LoadOptions, Plot};
use std::path::Path;

fn run(deck: &str) -> Plot {
    let run = Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    run.plots.into_iter().next().unwrap()
}

fn last(p: &Plot, name: &str) -> f64 {
    *p.signal(name).unwrap().last().unwrap()
}

/// A pin held near ground by 10 Mohm, and a clamp diode to a rail. Only the
/// leakage of the diode flows, whatever else hangs on the node without drawing
/// current. The wrong answer is a diode in conduction with 4800 A in the rail's
/// 10 mohm as the measure of balance.
#[test]
fn a_clamp_diode_leaks() {
    let idle = "Va a 0 1\nRa a b 1\nG1 x 0 a b";
    let none = String::new();
    let cases = [
        (48.0, none.clone(), 6.90711e-3),
        (4.8, none.clone(), 6.47512e-3),
        (480.0, none.clone(), 1.12270e-2),
        (5000.0, none, 5.64261e-2),
        (48.0, format!("{idle} 1"), 6.90711e-3),
        (48.0, format!("{idle} 1m"), 6.90711e-3),
    ];
    for reltol in [1e-2, 1e-3, 1e-6] {
        for (rail, extra, expected) in &cases {
            let p = run(&format!(
                "clamp\nVin in 0 {rail}\nR1 in rail 0.01\nR2 rail 0 1k\nR3 pin x 1\nD1 x rail d\nR4 pin 0 10meg\n{extra}\n\
                 .model d d(is=6.427187411113502e-10)\n.options reltol={reltol}\n.op\n.end\n"
            ));
            let v = last(&p, "v(pin)");
            assert!((v - expected).abs() < 1e-4 * expected, "{rail} V, reltol {reltol}, {extra}: {v} V, not {expected}");
        }
    }
}

/// Latches decide by the sign of a small imbalance. The trapezoidal rule turns a
/// growing mode round if the step is longer than twice its time constant, 11 ps
/// here. Several latches do it at once, which leaves the determinant's sign as it
/// was.
#[test]
fn latches_fall_the_right_way() {
    for farads in [&[10.0][..], &[10.0, 10.0], &[10.0, 12.0], &[10.0, 100.0], &[10.0; 3], &[10.0; 4], &[10.0; 8]] {
        for k in 0..40 {
            let half = 0.5e-11 * 10f64.powf(k as f64 / 10.0);
            let mut deck = "latches\nVclk clk 0 PULSE(0 1 1n 10p 10p 1 2)\n".to_string();
            for (n, c) in farads.iter().enumerate() {
                deck += &format!(
                    "B1{n} p{n} 0 I = tanh(v(n{n})/0.1)*v(clk)*100u\nB2{n} n{n} 0 I = tanh(v(p{n})/0.1)*v(clk)*100u\n\
                     R1{n} p{n} 0 10k\nR2{n} n{n} 0 10k\nC1{n} p{n} 0 {c}f\nC2{n} n{n} 0 {c}f\n\
                     I1{n} 0 p{n} {half:e}\nI2{n} n{n} 0 {half:e}\n"
                );
            }
            let p = run(&(deck + ".tran 0.1n 3n\n.end\n"));
            for n in 0..farads.len() {
                let v = last(&p, &format!("v(p{n})")) - last(&p, &format!("v(n{n})"));
                assert!(v > 0.5, "{farads:?}, latch {n}, {half:e} A: {v} V");
            }
        }
    }
}

/// A bell-shaped pulse far narrower than a step, written with `time`, into a
/// low-pass and an integrator that holds its area.
#[test]
fn a_pulse_between_two_steps_is_seen() {
    let cases = [
        (3e-10, 0.0, 200e-9, 0.03),
        (1e-10, 0.0, 200e-9, 0.03),
        (1e-11, 0.0, 200e-9, 0.03),
        // On 100 V the whole pulse is ten tolerances high.
        (3e-10, 100.0, 200e-9, 0.1),
        (3e-10, 0.0, 2e-6, 0.03),
    ];
    for (width, offset, stop, part) in cases {
        let p = run(&format!(
            "pulse\nB1 in 0 V = {offset} + exp(-((time-51.3n)/{width})*((time-51.3n)/{width}))\n\
             R1 in out 1k\nC1 out 0 1p\nR2 in q 1k\nC2 q 0 1u\n.tran {} {stop}\n.end\n",
            stop / 40.0
        ));
        let area = width * std::f64::consts::PI.sqrt();
        // The integrator starts at the offset; its time constant is 1 ms.
        let got = (last(&p, "v(q)") - offset) * 1e-3 * (1.0 + 0.5 * stop / 1e-3);
        assert!((got - area).abs() < part * area, "{width:e} s wide on {offset} V: area {got:e}, not {area:e}");
        let peak = p.signal("v(out)").unwrap().iter().fold(0.0f64, |m, v| m.max(v - offset));
        assert!(peak > 0.9 * area / 1.6e-9 * (1.0 - width / 1e-9), "{width:e} s wide on {offset} V: peak {peak} V");
    }
}

/// Looking ahead must not cost steps where nothing is hidden.
#[test]
fn a_source_that_fades_away_costs_no_steps() {
    let most = |source: &str, step: f64, limit: usize| {
        let p = run(&format!("fading\nB1 a 0 V = {source}\nR1 a b 1k\nC1 b 0 0.1p\n.tran {step} {}\n.end\n", 1000.0 * step)).only_points();
        assert!(p.points() < limit, "{source}: {} points", p.points());
    };
    // One step per print interval, and what the beginning needs.
    most("exp(-time/1n)", 1e-8, 1030);
    // The same as without looking: 14 points per period while it lasts.
    most("exp(-time/10n)*sin(6.283185307e9*time)", 1e-9, 2200);
}

/// A behavioural source whose expression names nothing has no derivatives at all. It does
/// the same as a source with that value, in every analysis.
#[test]
fn a_behavioural_source_without_inputs_is_a_constant() {
    let analyses = ".op\n.dc v1 0 1 0.5\n.ac dec 2 1k 10k\n.tran 10n 5u";
    let results = |source: &str| {
        let deck = format!("constant\nv1 2 0 1 ac 1\nr2 2 1 1k\nc1 1 0 1n\nr1 1 0 1k\nr3 3 1 1k\n{source}\n{analyses}\n.end\n");
        let run = Design::parse(&deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
        assert!(run.error().is_none() && run.plots.len() == 4, "{source}: {:?}", run.error());
        run.plots.iter().map(|p| p.signal("v(1)").unwrap().to_vec()).collect::<Vec<_>>()
    };
    for (law, same) in [
        ("b1 1 0 i = 0", "i1 1 0 0"),
        ("b1 1 0 i = 1m", "i1 1 0 1m"),
        ("b1 3 0 v = 0.5", "v3 3 0 0.5"),
        ("c2 1 0 q = 1p", "i1 1 0 0"),
    ] {
        let (law, same) = (results(law), results(same));
        for (a, b) in law.iter().zip(&same) {
            assert_eq!(a.len(), b.len());
            a.iter().zip(b).for_each(|(a, b)| assert!((a - b).abs() < 1e-6, "{a} V, not {b} V"));
        }
    }
}
