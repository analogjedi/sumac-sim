/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Coils that start with a current for which their circuit has no way at once: the current of one
//! coil goes over to another through a diode, and windings with a coupling of 1 share one flux.
use sumac::{Design, LoadOptions, Plot};
use std::path::Path;

fn run(deck: &str) -> Plot {
    let mut run = Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    run.plots.remove(0)
}

/// The value of a signal at a time.
fn at(p: &Plot, signal: &str, time: f64) -> f64 {
    let (t, y) = (p.signal("time").unwrap(), p.signal(signal).unwrap());
    let k = t.partition_point(|&t| t < time).clamp(1, t.len() - 1);
    y[k - 1] + (y[k] - y[k - 1]) * (time - t[k - 1]) / (t[k] - t[k - 1])
}

#[test]
fn one_coil_hands_its_current_to_another_through_a_diode() {
    // The flux of both together stays: 15 uH * 8 A = (15 + 31) uH * i.
    let right = 15.0 * 8.0 / 46.0;
    for reltol in [1e-3, 1e-4, 1e-5] {
        let p = run(&format!(
            "handover\nl1 0 s 31u\nd1 s x fast\n.model fast d(is=1e-9 n=1.3 rs=8m cjo=300p tt=20n)\n\
             lo x out 15u ic=8\nrload out 0 1.2\n.options reltol={reltol}\n.tran 100n 1u uic\n.end\n"
        ));
        // It then falls with 46 uH / 1.2 ohm, and somewhat faster for the voltage of the diode.
        let got = at(&p, "i(lo)", 1e-9);
        assert!((got / right - 1.0).abs() < 1e-3, "at {reltol}: {got} A, not {right} A");
    }
}

#[test]
fn windings_that_share_one_flux_start() {
    // The start holds neither current, then a step of 1e-19 s after it feels the coils only.
    for reltol in [1e-3, 1e-4] {
        let p = run(&format!(
            "flyback with a coupling of 1\nvin in 0 48\nl1 in d 19.53u ic=0\nl2 0 s 1.22078u\nk1 l1 l2 1\n\
             vg g 0 pulse(0 10 0 20n 20n 1.288u 5u)\ns1 d 0 g 0 sw\n.model sw sw(vt=5 vh=1 ron=0.1 roff=10meg)\n\
             c1 d 0 50p\nd1 s out dm\n.model dm d(is=1e-9 n=1.5 rs=0 cjo=100p)\nc2 out 0 10u ic=4.165\n\
             r2 out 0 73.17\n.options reltol={reltol}\n.tran 50n 10u uic\n.end\n"
        ));
        let points = p.signal("time").unwrap().len();
        assert!(points < 5_000, "at {reltol}: {points} points");
        // From ngspice 47 at reltol 1e-5 with steps of at most 2 ns.
        for (time, right) in [(1e-6, 4.15925), (5e-6, 5.85794), (10e-6, 7.18591)] {
            let got = at(&p, "v(out)", time);
            assert!((got / right - 1.0).abs() < 1e-3, "at {reltol}, {time} s: {got} V, not {right} V");
        }
    }
}

/// What is written just after a corner follows from a matrix, and with a coupling of 1 that one is
/// singular but for rounding. Such a row said 1e15 V, and the lines on both sides of it 1e5 C more than
/// the supply has given.
#[test]
fn no_row_after_a_corner_is_made_of_rounding() {
    for reltol in [1e-3, 1e-4] {
        let mut deck = String::from(
            "push-pull with a coupling of 1\nvin in 0 325\nvg g 0 pulse(0 10 0 20n 20n 3.126u 10u)\ns1 d 0 g 0 sw\n\
             .model sw sw(vt=5 vh=1 ron=50m roff=1meg)\ncoss d 0 46.8p\nvg2 g2 0 pulse(0 10 5u 20n 20n 3.126u 10u)\n\
             s2 d2 0 g2 0 sw\ncoss2 d2 0 100p\nl1 in d 15.3u\nl2 d2 in 15.3u\nl3 a 0 15.3u\nl4 0 b 15.3u\n\
             .model sch d(is=1e-6 n=1.05 rs=5m cjo=200p tt=5n)\nd1 a m sch\nd2 b m sch\nlf m out 90u\n\
             cout out 0 100u\nrload out 0 1389\n",
        );
        for (a, b) in [(1, 2), (1, 3), (1, 4), (2, 3), (2, 4), (3, 4)] {
            deck += &format!("k{a}{b} l{a} l{b} 1\n");
        }
        let p = run(&format!("{deck}.options reltol={reltol}\n.tran 50n 90u\n.end\n"));
        for signal in ["v(d)", "v(d2)", "v(a)", "v(m)"] {
            let most = p.signal(signal).unwrap().iter().fold(0.0, |m: f64, v| m.max(v.abs()));
            // Nothing clamps the windings, so they ring up to 16 kV with 147 pF.
            assert!(most < 20_000.0, "{signal} reaches {most} V at {reltol}");
        }
    }
}

/// Half bridges of transistors as vendors write them, each with nanofarads between nodes inside that only
/// resistors tie to the rest, and a controlled source that holds one of these nodes. The start gave the charge
/// back to one end of a capacitor and not to the other. From 3e-4 on it stopped with `time step too small`.
#[test]
fn a_start_leaves_both_ends_of_a_capacitor_the_same_charge() {
    for reltol in [1e-3, 1e-4, 1e-5] {
        let p = run(&format!(
            "two halves\n.subckt part 2 1 3\nca 12 8 1.2n\ncin 6 8 1.5n\ndbody 7 5 body\nldrain 2 5 1n\nlsource 3 7 1n\n\
             rlgate 1 9 30\nrldrain 2 5 10\nrlsource 3 7 10\nrgate 9 20 2\nrsource 8 7 2m\nevthres 6 21 19 8 1\nrlin 20 6 0.1\n\
             .model body d(is=7e-12 rs=2.5m n=1.04 cjo=1.1n tt=30n m=0.55)\n.ends\nvd dd 0 30\nx1 dd gh sw part\n\
             x2 sw gl 0 part\nvl gli 0 10\nrl gli gl 5\nl1 sw out 10u ic=2\nc1 out 0 20u ic=12\n\
             .options reltol={reltol}\n.tran 5n 0.1u uic\n.end\n"
        ));
        assert_eq!((p.signal("i(l1)").unwrap()[0], p.signal("v(out)").unwrap()[0]), (2.0, 12.0));
        // The coil takes its current through the lower diode: 12 V and what falls there on 10 uH.
        let got = at(&p, "i(l1)", 0.1e-6);
        let falls = 0.1e-6 * (12.0 + 0.75) / 10e-6;
        assert!((2.0 - got - falls).abs() < 0.1 * falls, "at {reltol}: {got} A");
    }
}
