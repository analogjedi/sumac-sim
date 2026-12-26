/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Coils that share flux. Where next to nothing flows in one winding and amperes in
//! another, rounding of the flux used to end the run at the first jump.

use sumac::{Design, LoadOptions, Plot};
use std::path::Path;

fn run(deck: &str) -> Plot {
    let run = Design::parse(deck, Path::new("coils.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none(), "{:?} in\n{deck}", run.error());
    run.plots.into_iter().next().unwrap()
}

fn at(p: &Plot, name: &str, time: f64) -> f64 {
    let (t, v) = (p.signal("time").unwrap(), p.signal(name).unwrap());
    let k = t.partition_point(|t| *t < time).clamp(1, t.len() - 1);
    v[k - 1] + (v[k] - v[k - 1]) * (time - t[k - 1]) / (t[k] - t[k - 1])
}

/// Two windings, each across a resistor that gives it the time constant `T` on its own, and
/// a current in the first. Seen from the first, the sum of both currents decays with
/// `T (1 + k)` and the difference with `T (1 - k)`. A diode that never conducts makes the
/// simulator look at every solution once more.
#[test]
fn a_current_in_one_winding_at_the_start() {
    let sizes = [(1e-3f64, 1e-3f64), (1e-6, 1e-3), (1e-3, 1e-6)];
    let mut cases = Vec::new();
    for (first, second) in sizes {
        for k in [0.5, 0.95, 0.999, 0.99999] {
            for amps in [1.0, 100.0] {
                cases.extend(["", "d1 2 0 dm\n.model dm d is=1e-14\n"].map(|diode| (first, second, k, amps, diode)));
            }
        }
    }
    for (first, second, k, amps, diode) in cases {
        let (long, short) = (first * (1.0 + k), first * (1.0 - k));
        let deck = format!(
            "two windings\nl1 1 0 {first} ic={amps}\nr1 1 0 1\nl2 2 0 {second}\nr2 2 0 {}\nk1 l1 l2 {k}\n{diode}\
             .options reltol=1e-4\n.tran {} {} uic\n.end\n",
            second / first,
            0.02 * long,
            2.0 * long
        );
        let p = run(&deck);
        let turns = (first / second).sqrt();
        for t in [0.3 * long, long, 1.9 * long] {
            let (sum, difference) = (amps * (-t / long).exp(), amps * (-t / short).exp());
            for (name, want) in [("i(l1)", 0.5 * (sum + difference)), ("i(l2)", 0.5 * turns * (sum - difference))] {
                let got = at(&p, name, t);
                assert!((got - want).abs() < 5e-4 * want, "{name} is {got}, not {want}, after {t:e} s in\n{deck}");
            }
        }
    }
}

/// An ideal transformer has one flux, and its currents change with a switch in no time.
#[test]
fn an_ideal_transformer_and_a_switch() {
    let p = run("ideal transformer\nvin 1 0 10\nra 1 a 1\ns1 a 2 g 0 sw\nl1 2 0 1m\nl2 3 0 1m\nk1 l1 l2 1\n\
                 r3 3 0 100\nrs 2 0 10k\nvg g 0 pulse(0 5 1u 10n 10n 5u 1)\n\
                 .model sw sw(vt=2.5 vh=0.1 ron=1 roff=100meg)\n.tran 0.1u 5.5u\n.end\n");
    // The switch closes at 2.6 V. Both windings see the source through 2 Ohm.
    let load = 1.0 / (1.0 / 100.0 + 1.0 / 10e3);
    let (volts, ohms) = (10.0 * load / (2.0 + load), 2.0 * load / (2.0 + load));
    for t in [1.1e-6f64, 3e-6, 5e-6] {
        let want = volts * (-(t - 1.0052e-6) * ohms / 1e-3).exp();
        let got = at(&p, "v(3)", t);
        assert!((got - want).abs() < 1e-3 * want, "{got} V after {t:e} s, not {want}");
    }
}

/// The second winding of a flyback converter takes over when the switch opens. Its current
/// from the two equations of the coils, integrated with steps of 0.1 ns.
#[test]
fn the_second_winding_takes_over() {
    let p = run("flyback\nvin 1 0 20\nlp 1 2 40u\nls 0 3 10u\nk1 lp ls 0.99\ns1 2 0 g 0 sw\nr1 2 0 1k\n\
                 vg g 0 pulse(0 5 1u 10n 10n 5u 1)\nd1 3 4 dm\nrl 4 0 10\n\
                 .model sw sw(vt=2.5 vh=0.1 ron=1m roff=100meg)\n.model dm d(is=1e-9)\n.tran 0.1u 10u\n.end\n");
    for (t, want) in [(6.5e-6, 2.9728), (8e-6, 0.6608)] {
        let got = at(&p, "i(ls)", t);
        assert!((got - want).abs() < 2e-3 * want, "{got} A after {t:e} s, not {want}");
    }
}

/// Converters with ideal switches from zero to 200 us: the mean of the output over the last
/// tenth. The values are those of ngspice 47 with a reltol of 1e-5 and 1e-6.
#[test]
fn converters_run_whatever_the_coupling() {
    let flyback = "vin in 0 20\nlp in d 40u\nls 0 s 10u\nk1 lp ls K\ns1 d 0 g 0 sw\nvg g 0 pulse(0 5 0 10n 10n 5u 10u)\n\
                   d1 s out dm\nrl out 0 10\nrsn d sn 100\ncsn sn in 1n\n";
    let forward = "vin in 0 24\nlp in d 200u\nlr rr in 200u\nls s 0 50u\nk1 lp lr K\nk2 lp ls K\nk3 lr ls K\ns1 d 0 g 0 sw\n\
                   vg g 0 pulse(0 5 0 10n 10n 4u 10u)\ndr 0 rr dm\nd1 s x dm\nd2 0 x dm\nlo x out 20u\nrl out 0 2\n\
                   rsn d sn 100\ncsn sn in 1n\n";
    let push_pull = "vin in 0 12\nla a in 50u\nlb in b 50u\nls1 s1 0 50u\nls2 0 s2 50u\nk1 la lb K\nk2 la ls1 K\nk3 la ls2 K\n\
                     k4 lb ls1 K\nk5 lb ls2 K\nk6 ls1 ls2 K\nsa a 0 ga 0 sw\nsb b 0 gb 0 sw\n\
                     va ga 0 pulse(0 5 0 10n 10n 4u 10u)\nvb gb 0 pulse(0 5 5u 10n 10n 4u 10u)\nd1 s1 x dm\nd2 s2 x dm\n\
                     lo x out 20u\nrl out 0 5\nra a ar 100\nca ar in 1n\nrb b br 100\ncb br in 1n\n";
    let cases = [
        ("flyback", flyback, [9.9746, 11.104, 11.398, 11.414]),
        ("forward", forward, [2.3091, 3.6517, 4.1642, 4.1941]),
        ("push-pull", push_pull, [6.4726, 8.2128, 8.5797, 8.5928]),
    ];
    for (name, circuit, volts) in cases {
        for (k, want) in ["0.9", "0.98", "0.999", "1"].into_iter().zip(volts) {
            let p = run(&format!(
                "{name}\n{}cout out 0 10u\n.model sw sw(vt=2.5 vh=0.1 ron=50m roff=1meg)\n.model dm d(is=1e-9 rs=10m)\n\
                 .tran 0.1u 200u\n.end\n",
                circuit.replace('K', k)
            ));
            let (t, v) = (p.signal("time").unwrap(), p.signal("v(out)").unwrap());
            let from = t.partition_point(|t| *t < 180e-6);
            let area: f64 = (from + 1..t.len()).map(|k| 0.5 * (t[k] - t[k - 1]) * (v[k] + v[k - 1])).sum();
            let mean = area / (t[t.len() - 1] - t[from]);
            assert!((mean - want).abs() < 2e-3 * want, "{name}, k = {k}: {mean} V, not {want}");
        }
    }
}
