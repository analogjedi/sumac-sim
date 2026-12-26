/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Parts of a circuit that hang on ground by a large resistance only, behind large capacitors:
//! the secondary side of an isolated converter, a rectifier on the mains. In the short steps of
//! a start or a jump, what rounding leaves of the charge of such a capacitor, and of its
//! conductance in the matrix, must not carry any current into that resistance.
use sumac::{Design, LoadOptions, Plot};
use std::path::Path;

fn run(deck: &str) -> Plot {
    let mut run = Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    run.plots.remove(0)
}

/// The mean of the difference of two voltages from a time on.
fn mean(p: &Plot, a: &str, b: &str, from: f64) -> f64 {
    let t = p.signal("time").unwrap();
    let of = |name: &str| if name == "v(0)" { vec![0.0; t.len()] } else { p.signal(name).unwrap().to_vec() };
    let (a, b) = (of(a), of(b));
    let mut area = 0.0;
    for k in 1..t.len() {
        let (one, two, h) = (a[k - 1] - b[k - 1], a[k] - b[k], t[k] - t[k - 1]);
        if t[k] > from {
            let part = (t[k] - from.max(t[k - 1])) / h;
            area += (two + 0.5 * part * (one - two)) * part * h;
        }
    }
    area / (t[t.len() - 1] - from)
}

/// 48 V to 12 V at 200 kHz with leakage and a clamp, from given charges.
fn flyback(between: &str, reltol: f64) -> Plot {
    run(&format!(
        "flyback\nvin in 0 48\nlp in d 60u ic=0.4\nls sg s 3.75u\nk1 lp ls 0.99\n\
         vg g 0 pulse(0 10 0 20n 20n 2u 5u)\ns1 d src g 0 ls\n.model ls sw(vt=5 vh=1 ron=150m roff=10meg)\n\
         rsense src 0 50m\ncoss d 0 120p\ndc d cl fast\nccl cl in 4.7n ic=60\nrcl cl in 15k\n\
         .model fast d(is=1e-9 n=1.6 rs=0.2 cjo=40p tt=20n)\nd2 s out sch\n\
         .model sch d(is=1e-6 n=1.05 rs=15m cjo=400p vj=0.5 m=0.45)\ncout out esr 47u ic=11.9\n\
         resr esr sg 8m\nrload out sg 9\nrg sg 0 {between}\n.options reltol={reltol}\n.tran 100n 25u uic\n.end\n"
    ))
}

#[test]
fn an_isolated_converter_does_not_feel_what_ties_it_to_ground() {
    for reltol in [1e-3, 1e-4] {
        let right = mean(&flyback("1", 1e-5), "v(out)", "v(sg)", 10e-6);
        for between in ["1k", "1meg", "100meg"] {
            let p = flyback(between, reltol);
            let got = mean(&p, "v(out)", "v(sg)", 10e-6);
            assert!((got / right - 1.0).abs() < reltol, "{between} at {reltol}: {got} V, not {right} V");
            // Nothing couples the two sides, so no current flows from one to the other.
            let points = p.signal("time").unwrap().len();
            assert!(points < 60_000, "{between} at {reltol}: {points} points");
            let most = p.signal("v(sg)").unwrap().iter().fold(0.0, |m: f64, v| m.max(v.abs()));
            assert!(most < 1e-6, "{between} at {reltol}: rounding lifts the other side to {most} V");
        }
    }
}

#[test]
fn a_rectifier_floats_on_a_megohm() {
    let rectifier = |between: &str, reltol: f64| {
        run(&format!(
            "rectifier\nvac l n sin(0 325 50)\nrs l a 2\nd1 a p dr\nd2 n p dr\nd3 m a dr\nd4 m n dr\n\
             .model dr d(is=1e-9 n=1.6 rs=50m cjo=30p tt=2u)\ncb p m 47u\nrl p m 1.2k\nrg m 0 {between}\n\
             .options reltol={reltol}\n.tran 100u 60m\n.end\n"
        ))
    };
    let right = mean(&rectifier("1k", 1e-5), "v(p)", "v(m)", 40e-3);
    for reltol in [1e-3, 1e-4, 1e-5] {
        let got = mean(&rectifier("1meg", reltol), "v(p)", "v(m)", 40e-3);
        assert!((got / right - 1.0).abs() < 2.0 * reltol, "at {reltol}: {got} V, not {right} V");
    }
}

/// Two capacitors side by side, one with a resistance in series, are charged at the start and the diode
/// behind the winding is not. That start takes steps of 1e-17 s, in which the diode conducts 1e7 S inside
/// the island. The rounding of it carried charge off: the output came to 13.9 V, or the run stopped.
#[test]
fn the_smaller_capacitances_of_a_floating_part_do_not_move_it() {
    // A switch beside the diode that ground controls does not tie the island to ground.
    let synchronous = "vsync h 0 pulse(0 10 0.85u 20n 20n 0.9u 2u)\ns2 s out h 0 sw\n";
    let output = |more: &str, between: &str, reltol: f64| {
        let p = run(&format!(
            "flyback\nvin in 0 24\nvg g 0 pulse(0 10 0 20n 20n 0.736u 2u)\n.model sw sw(vt=5 vh=1 ron=50m roff=10meg)\n\
             s1 d 0 g 0 sw\ncoss d 0 17.6p\nlp in d 43.4u ic=0\ndcl d cl fast\nccl cl in 10n ic=24\nrcl cl in 4.04k\n\
             .model fast d(is=1e-9 n=1.6 rs=0.2 cjo=40p)\n.model sch d(is=1e-6 n=1.05 rs=5m cjo=100p vj=0.5 m=0.4)\n\
             ls sg s 10.9u\nd2 s out sch\nc1 out esr 1u ic=7\nresr esr sg 5m\nc2 out sg 100n ic=7\nrload out sg 35\n\
             rg sg 0 {between}\nk1 lp ls 0.98\n{more}.options reltol={reltol}\n.tran 50n 10u uic\n.end\n"
        ));
        mean(&p, "v(out)", "v(sg)", 2e-6)
    };
    for (more, reltol) in [("", 1e-3), ("", 1e-4), ("", 1e-5), ("", 1e-6), (synchronous, 1e-3), (synchronous, 1e-4)] {
        let right = output(more, "1", reltol);
        for between in ["10meg", "50meg", "100meg", "200meg", "400meg", "1g"] {
            let got = output(more, between, reltol);
            assert!((got / right - 1.0).abs() < 2.0 * reltol, "{between} at {reltol}: {got} V, not {right} V");
        }
    }
}

/// If a source ties the part to ground as well, nothing lifts it to its level. These two start all the
/// same, because the charges are counted from the last point: the last digit of 100 uC in 1e-17 s is
/// 1 mA. Not every such part does, see "Known limits" in the manual.
#[test]
fn a_floating_part_starts_beside_a_source() {
    for source in ["gx 0 a g 0 1u", "vm g gm 0\nrm gm 0 1k\nf1 0 s vm 1m"] {
        for reltol in [1e-3, 1e-4, 1e-6] {
            let p = run(&format!(
                "beside a source\nvg g 0 pulse(0 5 10u 10n 10n 20u 50u)\nc1 a s 10u ic=10\nc2 a x 1u ic=10\nrx x s 10m\n\
                 rl a s 1k\nd1 y a dm\nry y s 1k\ncy y s 100p\n.model dm d(is=1e-9 n=1.5 rs=20m cjo=100p)\nrg s 0 1meg\n\
                 {source}\n.options reltol={reltol}\n.tran 1u 1m uic\n.end\n"
            ));
            // 1 uA for each volt at the gate, which is at 5 V for 20.01 us of each 50 us, into 1 megohm.
            let (got, right) = (mean(&p, "v(s)", "v(0)", 0.5e-3), 5.0 * 20.01 / 50.0);
            assert!((got / right - 1.0).abs() < 2.0 * reltol, "{source} at {reltol}: {got} V, not {right} V");
        }
    }
}
