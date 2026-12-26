/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The currents of sources, and what lies between two recorded points. A run may have
//! every voltage right to a microvolt and be wrong in both: a source's current is the
//! rate of a charge, and a line between two right points may pass over an edge.
//!
//! The circuits are in `tests/corpus/repro`, each with what an engine once made of it.
//! `tests/families` runs many more of these kinds.
mod tools;

use sumac::{Design, LoadOptions, Plot};
use std::path::{Path, PathBuf};

fn deck(name: &str) -> String {
    let path = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/corpus/repro")).join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn run(deck: &str) -> Plot {
    let run = Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    run.plots.into_iter().next().unwrap()
}

/// `(time, value)` of a signal.
fn points<'a>(p: &'a Plot, name: &str) -> impl Iterator<Item = (f64, f64)> + 'a {
    p.signal("time").unwrap().iter().copied().zip(p.signal(name).unwrap().iter().copied())
}

fn integral(p: &Plot, name: &str, from: f64, to: f64) -> f64 {
    let all: Vec<_> = points(p, name).filter(|p| p.0 >= from && p.0 <= to).collect();
    all.windows(2).map(|w| 0.5 * (w[0].1 + w[1].1) * (w[1].0 - w[0].0)).sum()
}

#[test]
fn a_clamp_carries_the_current_of_the_ramp() {
    let p = run(&deck("clamp_current.cir"));
    for (t, i) in points(&p, "i(vr)").filter(|p| p.0 > 1.08e-3) {
        assert!((i.abs() / (t - 4e-6) - 1.0).abs() < 0.02, "{i} A at {t:e} s");
    }
}

#[test]
fn a_diode_lets_go_when_its_current_is_gone() {
    let p = run(&deck("flyback_release.cir"));
    let x: Vec<_> = points(&p, "v(x)").collect();
    let falls = x.windows(2).find(|w| w[0].0 > 101.5e-6 && w[0].1 >= 400.0 && w[1].1 < 400.0).unwrap();
    // L di/dt = 12 V - v(x) takes the coil from 1.19 A to 4 mA.
    let held = 1e-3 * (1.194 - 0.004) / (400.0 + 0.06 - 12.0);
    let took = falls[1].0 - 101.02e-6;
    assert!((took / held - 1.0).abs() < 0.015, "the clamp held for {took:e} s, not {held:e} s");
    // 388 V and 4 mA times the 3162 ohm of L and C, damped by 100 kilohm.
    let low = x.iter().filter(|p| p.0 > falls[1].0).fold(f64::MAX, |m, p| m.min(p.1));
    assert!((low - (12.0 - 0.9515 * 388.2)).abs() < 0.02 * 388.0, "the ring goes to {low} V");
}

#[test]
fn a_half_bridge_takes_from_its_supply_what_its_coil_gets() {
    let p = run(&deck("halfbridge_supply.cir"));
    // The coil's equation, integrated in 1500 parts of a period: see tests/families.
    let right = 3.873e-5;
    let taken = -integral(&p, "i(vdd)", 280.1e-6, 300.1e-6);
    assert!((taken / right - 1.0).abs() < 0.01, "{taken:e} C, not {right:e} C");
}

#[test]
fn a_jump_elsewhere_leaves_the_current_of_a_source_alone() {
    let p = run(&deck("source_current_at_jump.cir"));
    for (t, i) in points(&p, "i(v1)").filter(|p| p.0 > 1e-7) {
        assert!((i / -(1e-4 + 10.0 * t) - 1.0).abs() < 1e-3, "{i:e} A at {t:e} s");
    }
}

#[test]
fn two_corners_in_one_instant_drive_no_current() {
    let p = run(&deck("sliver_currents.cir"));
    for name in ["i(vdd)", "i(vclk)"] {
        for (t, i) in points(&p, name).filter(|p| (p.0 - 4.9e-6).abs() < 20e-9) {
            assert!(i.abs() < 1e-6, "{name} is {i:e} A at {t:e} s");
        }
    }
}

/// The last edge of a clock is computed a rounding step before the end of the run.
#[test]
fn the_last_point_obeys_kirchhoff() {
    let p = run(&deck("kcl_last_point.cir"));
    for name in ["i(vdd)", "i(vclk)"] {
        let i = *p.signal(name).unwrap().last().unwrap();
        assert!(i.abs() < 1e-6, "{name} ends with {i:e} A");
    }
    let p = run(&deck("last_point_triangle.cir"));
    for (t, i) in points(&p, "i(v1)").filter(|p| p.0 > 0.0) {
        assert!((i.abs() / 4e-3 - 1.0).abs() < 1e-3, "{i:e} A at {t:e} s");
    }
}

#[test]
fn a_circuit_at_rest_has_steady_currents() {
    let p = run(&deck("settled_current.cir"));
    for (t, i) in points(&p, "i(ven)").filter(|p| p.0 > 2e-7) {
        assert!(i.abs() < 2e-8, "{i:e} A at {t:e} s");
    }
}

/// How far a line between two points of v(lo) is from the source's formula, in volts.
fn off_the_line(p: &Plot) -> f64 {
    let (lo, ramp, cmd) = (p.signal("v(lo)").unwrap(), p.signal("v(ramp)").unwrap(), p.signal("v(cmd)").unwrap());
    let mut worst = 0.0f64;
    for k in 1..lo.len() {
        for part in (1..20).map(|j| j as f64 / 20.0) {
            let at = |y: &[f64]| y[k - 1] + part * (y[k] - y[k - 1]);
            let right = 0.75 * (1.0 + ((at(ramp) - at(cmd) - 0.009) / 0.007).tanh());
            worst = worst.max((at(lo) - right).abs());
        }
    }
    worst
}

#[test]
fn no_step_passes_over_a_source_without_memory() {
    for name in ["bend_trbdf2.cir", "damping_step_over_bend.cir"] {
        let off = off_the_line(&run(&deck(name)));
        assert!(off < 0.01, "{name}: {off} V");
    }
    // With all methods, and as far as the tolerance lets it. The rows of the trapezoidal
    // method are as far apart as they are right, so the line between two of them is longer.
    let circuit = deck("bend_trbdf2.cir");
    for method in ["trap", "gear", "trbdf2"] {
        for (reltol, most, of_trap) in [("1e-2", 0.15, 0.15), ("1e-3", 0.035, 0.05), ("1e-4", 0.01, 0.015)] {
            let options = format!("method={method} reltol={reltol}");
            let off = off_the_line(&run(&circuit.replace("method=trbdf2 reltol=1e-5", &options)));
            let most = if method == "trap" { of_trap } else { most };
            assert!(off < most, "{options}: {off} V");
        }
    }
}

#[test]
fn no_step_passes_over_an_edge_in_a_converter() {
    let Some(library) = tools::sky130("no_step_passes_over_an_edge_in_a_converter") else { return };
    let off = off_the_line(&run(&deck("step_over_bend.cir").replace("sky130.lib.spice", library.to_str().unwrap())));
    assert!(off < 0.01, "{off} V");
}

/// The source gives no more than 10 V, whatever the tolerance.
#[test]
fn a_rectifier_stays_below_its_source_at_loose_tolerance() {
    for reltol in [0.006, 0.0079, 0.01, 0.0118, 0.016, 0.02] {
        for step in ["20u", "50u", "80u", "135u", "300u"] {
            let p = run(&format!(
                "rect\nv1 a 0 sin(0 10 1k)\nd1 a o dd\n.model dd d is=1e-12\nc1 o 0 1u\nr1 o 0 10k\n\
                 .options reltol={reltol}\n.tran {step} 3m 0 {step}\n.end\n"
            ));
            let peak = p.signal("v(o)").unwrap().iter().copied().fold(0.0, f64::max);
            assert!(peak < 10.0, "reltol {reltol}, steps of {step}: v(o) reaches {peak} V");
        }
    }
}

/// Nothing here stores charge, so the right current follows from the voltage of the
/// moment. A source's current is held to `reltol` itself: the correction it still asks for
/// comes from derivatives that may be old, and counts for as much more as they may be wrong.
#[test]
fn the_current_of_a_source_is_right_to_the_tolerance() {
    // The diode's own scale of voltage, so that no temperature has a part in it.
    const VT: f64 = 0.0258;
    let diode = |v: f64| 1e-14 * ((v / VT).min(700.0).exp() - 1.0);
    for wave in ["sin(0 0.8 1k)", "sin(0 5 1k)", "pulse(0 1 0 0.2m 0.2m 0.1m 1m)"] {
        for r in [1e-3, 1.0, 1e3] {
            for (reltol, step) in [(1e-2, "1u"), (1e-2, "10u"), (1e-3, "1u"), (1e-3, "10u")] {
                let deck = format!(
                    "* source, resistor and diode\nv1 a 0 {wave}\nr1 a b {r}\nb1 b 0 i=1e-14*(exp(v(b)/{VT})-1)\n\
                     .options reltol={reltol}\n.tran {step} 1m 0 {step}\n.end\n"
                );
                let run = Design::parse(&deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
                assert!(run.error().is_none(), "{wave} {r} ohm: {:?}", run.error());
                let p = run.plots.into_iter().next().unwrap().only_points();
                for (v, i) in p.signal("v(a)").unwrap().iter().zip(p.signal("i(v1)").unwrap()) {
                    let (mut low, mut high) = (v.min(0.0), v.max(0.0));
                    for _ in 0..100 {
                        let middle = 0.5 * (low + high);
                        *(if (v - middle) / r > diode(middle) { &mut low } else { &mut high }) = middle;
                    }
                    let right = diode(low);
                    let off = (i + right).abs() / (reltol * right.abs() + 1e-9);
                    assert!(off < 1.25, "{wave} {r} ohm, reltol {reltol}, step {step}: {i} A for -{right} A, {off} tolerances");
                }
            }
        }
    }
}

/// The voltage of an expression may be right to a part of the tolerance while its current, the rate of
/// a charge over a short step, is any number. That of a wave smaller than the tolerance once came out
/// with the wrong sign, and that of a few millivolts was off by 100 tolerances.
#[test]
fn an_expression_carries_the_current_of_its_charge() {
    for reltol in [1e-3, 1e-4, 1e-5] {
        let options = format!(".options reltol={reltol}\n");
        let check = |what: &str, deck: String, right: &dyn Fn(f64) -> f64| {
            let p = run(&deck).only_points();
            let peak = points(&p, "i(b1)").fold(0.0f64, |top, (t, _)| top.max(right(t).abs()));
            // The first row is the state at rest, before anything moves.
            for (t, i) in points(&p, "i(b1)").skip(1) {
                let off = (i - right(t)).abs() / (reltol * peak);
                assert!(off < 5.0, "{what}, reltol {reltol}: {i} A at {t} s, {off} tolerances from {} A", right(t));
            }
        };
        let (size, time) = (19e-9, 730e-9);
        check(
            "19 nV into 170 nF on a node at 48 V",
            format!("wave\nv1 n1 0 48\nc1 n1 n2 170n\nb1 n2 0 v={size}*sin(time/{time})\n{options}.tran {time} 16u\n.end\n"),
            &|t| -170e-9 * size / time * (t / time).cos(),
        );
        for size in [1e-3, 1e-6] {
            check(
                &format!("the square of a decay, {size} times"),
                format!(
                    "square\nc1 x 0 1n\nr1 x 0 130\nb1 out 0 v={size}*v(x)*v(x)\ncl out 0 1.2p\nrl out 0 1meg\n\
                     .ic v(x)=2\n{options}.tran 7.8n 390n\n.end\n"
                ),
                &|t| -size * 4.0 * (-2.0 * t / 130e-9).exp() * (1.0 / 1e6 - 2.0 * 1.2e-12 / 130e-9),
            );
        }
    }
}

/// What flows out of a controlled source flows through the supply that its other end is tied to, as at
/// the output of an amplifier. The last correction of the one has to reach the other. Without it the
/// two differed by more in every step, now one way and now the other, up to five tolerances.
#[test]
fn a_supply_carries_what_a_controlled_source_gives_back_to_it() {
    for source in ["e1 out ee mid ee 1", "b1 out ee v=v(mid)-v(ee)"] {
        for reltol in [1e-3, 1e-4, 1e-5] {
            let p = run(&format!(
                "amplifier\nvee 0 ee 15\nvin in 0 pulse(0 5 50u 100n)\nc1 in a 10n\nr1 a out 22k\n{source}\nr2 mid ee 1meg\n\
                 d1 a 0 dd\n.model dd d\n.options reltol={reltol}\n.tran 0.2u 150u\n.end\n"
            ))
            .only_points();
            let given = points(&p, &format!("i({})", &source[..2])).map(|p| p.1);
            for ((t, i), given) in points(&p, "i(vee)").zip(given) {
                let off = (i + given).abs();
                assert!(off < 1e-6 * given.abs() + 1e-12, "{source}, reltol {reltol}: {i} A for -{given} A at {t} s");
            }
        }
    }
}
