/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! With `uic` the row at time 0 is the state just after it: what the circuit holds
//! the instant after sources and initial conditions are applied.
mod tools;

use sumac::{Cancel, Control, Design, LoadOptions, Memory, Run};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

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

/// The value of a signal at time `t`, on the straight line between two rows.
fn at(r: &Run, name: &str, t: f64) -> f64 {
    let (time, v) = (r.plots[0].signal("time").unwrap(), r.plots[0].signal(name).unwrap());
    let k = time.partition_point(|&s| s < t).clamp(1, time.len() - 1);
    v[k - 1] + (v[k] - v[k - 1]) * (t - time[k - 1]) / (time[k] - time[k - 1])
}

/// Of two coils on one core the first begins with a current. Rounding knows the current of the other one to a
/// part of that only: to 1e-10 A here, which is a hundred times what it is asked for while nothing flows
/// there, and no reason to find no start. Each winding alone has the time constant L / R. The
/// sum of both currents, seen from the first, falls with `1 + k` of it and the difference with `1 - k`.
#[test]
fn a_current_in_one_of_two_coupled_coils_is_a_start() {
    for (first, second) in [(1e-3f64, 1e-3f64), (1e-6, 1e-3), (1e-3, 1e-6)] {
        for (k, reltol) in [(0.99, 1e-6), (0.9999, 1e-3), (0.9999, 1e-6), (0.999999, 1e-4)] {
            let (sum, difference) = (first * (1.0 + k), first * (1.0 - k));
            let r = run(&format!(
                "windings\nl1 1 0 {first} ic=100\nr1 1 0 1\nl2 2 0 {second}\nr2 2 0 {}\nk1 l1 l2 {k}\n\
                 .options reltol={reltol}\n.tran {} {} uic\n.end\n",
                second / first,
                0.02 * sum,
                2.0 * sum
            ));
            for t in [0.3 * sum, sum, 1.9 * sum] {
                let (sum, difference) = (50.0 * (-t / sum).exp(), 50.0 * (-t / difference).exp());
                for (name, right) in [("i(l1)", sum + difference), ("i(l2)", (first / second).sqrt() * (sum - difference))] {
                    let off = (at(&r, name, t) / right - 1.0).abs();
                    assert!(off < 5.0 * reltol + 2e-4, "{first} and {second} H, k = {k}, reltol {reltol}: {name} is {off:e} off at {t:e} s");
                }
            }
        }
    }
}

/// The start takes the input of a comparator across its threshold, and its output flips. That is as much in
/// every shorter step, whatever the largest voltage may be: steps that only get closer to the
/// threshold never get past it.
#[test]
fn a_comparator_may_flip_on_the_way_to_the_first_point() {
    for volts in [0.5, 3.0, 9.0, 90.0] {
        for ohms in ["1k", "380k", "10meg"] {
            let r = run(&format!(
                "flip\nb1 o 0 v = v(p) > v(n) ? 0.7 : 0\nv1 q 0 0.4\nr1 p q {ohms}\nc1 n 0 30f\nc2 n h 0.03f\n\
                 v2 h 0 {volts}\n.tran 2n 400n uic\n.end\n"
            ));
            let work = r.stats.analyses[0].work;
            assert!((at(&r, "v(o)", 0.0) - 0.7).abs() < 1e-9 && work.evaluations < 600, "{volts} V, {ohms}ohm: {work:?}");
        }
    }
}

/// A diode holds the input of a comparator, and the output would hold it higher. The input only rises
/// from 0, so the comparator flips if its threshold is below what the input comes to with the
/// output low, and else it does not. Newton's method does not know the current of the diode at
/// first and looks far beyond the threshold, also where the input never gets there.
#[test]
fn a_comparator_flips_only_if_its_input_gets_to_the_threshold() {
    for (volts, back, top, far) in
        [(2, "r2 p o 1k", 0.9, 1), (2, "r2 p o 1k", 0.9, 500), (2, "g2 0 p o 0 30m", 0.9, 500), (50, "r2 p o 30", 5.0, 1)]
    {
        let begins = |threshold: f64| {
            let r = run(&format!(
                "hold\nv1 in 0 {volts}\nr1 in p 1k\n{back}\nb1 o 0 v = v(p) > {threshold:e} ? {top} : 0\n\
                 d1 p 0 dm\n.model dm d(is=1e-14)\nv2 f 0 {far}\nr3 f g 1k\nr4 g 0 1meg\nc1 g 0 1n\n\
                 .options reltol=1e-4\n.tran 10u 100u uic\n.end\n"
            ));
            (at(&r, "v(p)", 0.0), at(&r, "v(o)", 0.0) > 0.5 * top)
        };
        let ((low, _), (high, _)) = (begins(1e6), begins(-1e6));
        for (threshold, flips) in [(low + 0.1 * (high - low), false), (0.97 * low, true)] {
            let (input, flipped) = begins(threshold);
            assert!(
                flipped == flips,
                "{volts} V, {back}, {far} V beside it: {low} V or {high} V, the threshold is {threshold} V, and v(p) is {input} V"
            );
        }
    }
}

/// The comparator watches a clamp, and would turn its current off for good. It never has to,
/// however large the current is that flows from the first moment on.
#[test]
fn a_large_current_trips_no_comparator_while_its_clamp_holds() {
    for (amps, diodes) in [(100.0, 1), (1000.0, 6)] {
        let node = |k: usize| if k == 0 { "p".to_string() } else if k == diodes { "0".to_string() } else { format!("q{k}") };
        let clamp: String = (0..diodes).map(|k| format!("d{k} {} {} dm\n", node(k), node(k + 1))).collect();
        let volts = diodes as f64 * 0.01 * 0.025865 * f64::ln(amps / 1e-14);
        let r = run(&format!(
            "clamp\nb1 0 p i = v(o) > 0.5 ? 0 : {amps}\n{clamp}.model dm d(is=1e-14 n=0.01)\nr1 p 0 1meg\n\
             b2 o 0 v = (v(p) > {:e} || v(o) > 0.5) ? 1 : 0\nv1 s 0 1\nr2 s z 1k\nc2 z 0 1n\n.tran 1u 10u uic\n.end\n",
            1.2 * volts
        ));
        let (p, tripped) = (at(&r, "v(p)", 0.0), at(&r, "v(o)", 0.0) > 0.5);
        assert!(!tripped && (p - volts).abs() < 0.01 * volts, "{amps} A into {diodes} diodes: {p} V instead of {volts} V");
    }
}

/// The first of two comparators keeps itself on and pulls the input of both down, to 0.2 V. The
/// second one never sees its threshold.
#[test]
fn comparators_flip_in_the_order_in_which_their_thresholds_are_passed() {
    let direct = |out: &str, volts: f64| format!("b{out} {out} 0 v = (v(p) > {volts:e} || v({out}) > 0.5) ? 1 : 0");
    // Or the output is added to the input.
    let added = |out: &str, volts: f64| format!("b{out} {out} 0 v = v(x{out}) > {volts:e} ? 1 : 0\nbx{out} x{out} 0 v = v(p) + v({out})");
    for (threshold, ohm) in [(0.3, 1e3), (0.3, 1e5), (0.5, 10.0), (0.8, 10.0)] {
        for (first, second) in [
            (direct("a", threshold), direct("b", 1.1 * threshold)),
            (direct("b", 1.1 * threshold), direct("a", threshold)),
            (added("a", threshold), added("b", 1.1 * threshold)),
        ] {
            let r = run(&format!(
                "order\nv1 s 0 1\nr1 s p {ohm:e}\n{first}\n{second}\nbp p 0 i = v(a) > 0.5 ? (v(p) - 0.1)*8/{ohm:e} : 0\n\
                 r2 s z 1k\nc2 z 0 1u\n.options reltol=1e-4\n.tran 10u 100u uic\n.end\n"
            ));
            let [p, a, b] = ["v(p)", "v(a)", "v(b)"].map(|name| at(&r, name, 0.0));
            assert!((p - 0.2).abs() < 1e-3 && a > 0.5 && b < 0.5, "{ohm} ohm, {first}: v(p) = {p}, v(a) = {a}, v(b) = {b}");
        }
    }
}

/// Many comparators have no need for a moment of their own each. One by one a thousand of them would
/// not be done within the steps that a way may have, and the run would stop.
#[test]
fn a_thousand_comparators_flip_together_at_the_start() {
    let mut deck = "flash\nv1 r 0 1\nr1 r in 10k\n".to_string();
    for k in 0..1000 {
        deck += &format!("b{k} o{k} 0 v = v(in) > {} ? 1 : 0\nr{k}a o{k} q{k} 1k\nc{k} q{k} 0 1p\n", (k as f64 + 0.5) / 1000.0);
    }
    let r = run(&(deck + ".tran 1n 100n uic\n.end\n"));
    let work = r.stats.analyses[0].work;
    assert!((at(&r, "v(o999)", 0.0) - 1.0).abs() < 1e-9 && work.evaluations < 1_500, "{work:?}");
}

/// No circuit has a gain or a conductance of 1e300, but a netlist may say so. Then there may be no
/// way to a first point, and the search for one has to end all the same: what it tries next is ten or
/// a hundred times larger, and infinity is not.
#[test]
fn a_start_with_a_number_beyond_all_sense_ends() {
    let cards = [
        "e1 c 0 b 0 1e300\nr2 c 0 1k\nr3 c b 1k",
        "g1 b 0 b 0 -1e300",
        "b1 b 0 i = v(b)*-1e303",
        "d1 b 0 dx\n.model dx d(is=1e306)",
        "s1 b 0 a 0 sx\n.model sx sw(vt=0.5 ron=1e-306 roff=1e9)",
    ];
    for card in cards {
        let deck = format!("nonsense\nv1 a 0 1\nr1 a b 1k\nc1 b 0 1p\n{card}\n.tran 1n 10n uic\n.end\n");
        let design = Design::parse(&deck, Path::new("first.cir"), &LoadOptions::default()).unwrap();
        let cancel = Cancel::new();
        let (done, waits) = mpsc::channel();
        let (patience, late) = (Duration::from_secs(20), cancel.clone());
        let watch = std::thread::spawn(move || waits.recv_timeout(patience).unwrap_or_else(|_| late.request()));
        let run = design.run_controlled(&mut Memory::default(), &mut Control::new(cancel)).unwrap();
        done.send(()).ok();
        watch.join().unwrap();
        assert!(run.cancelled().is_none(), "{card}: no end within {patience:?}");
    }
}

/// A pulse of 0.1 A for 0.2 ns puts 2.0495e-11 C into 4.3 pF that hold 1 V. All of that
/// comes after time 0, however long the steps are that the user allows. The same with the
/// voltage of a source and the flux of a coil.
#[test]
fn what_a_source_delivers_comes_after_the_first_point() {
    let pulse = "pwl(0 0 1e-13 0.1 2e-10 0.1 2.1e-10 0)";
    let capacitor = format!("i1 0 a {pulse}\nc1 a 0 4.3e-12 ic=1");
    let coil = format!("v1 a 0 {pulse}\nl1 a 0 4.3e-12 ic=1");
    let after = 1.0 + 2.0495e-11 / 4.3e-12;
    for (circuit, name) in [(capacitor, "v(a)"), (coil, "i(l1)")] {
        for step in ["1e-4", "1e-5", "1e-6", "1e-9"] {
            let r = run(&format!("t\n{circuit}\n.tran {step} 1e-3 0 1e-4 uic\n.end\n"));
            assert!(r.warnings.is_empty(), "{:?}", r.warnings);
            let (first, last) = (at(&r, name, 0.0), at(&r, name, 1e-3));
            assert!((first - 1.0).abs() < 1e-12, "a print step of {step}: {name} begins at {first}, not at 1");
            assert!((last - after).abs() < 1e-3, "a print step of {step}: {name} ends at {last}, not at {after}");
        }
    }
}

/// A node that is given 1 V keeps it at time 0 even if it loses it within a picosecond and
/// a jump, by the length of the steps that are allowed, may take a hundred. To a hundredth
/// of the tolerance. So does a coil keep the 1 mA that it is given.
#[test]
fn a_fast_node_begins_at_the_voltage_it_is_given() {
    let node = ("v1 s 0 0\nr1 s a 1k\nc1 a 0 1f ic=1", [("v(a)", 1.0), ("i(v1)", 1e-3)]);
    let coil = ("l1 a 0 1n ic=1m\nr1 a 0 1k", [("i(l1)", 1e-3), ("v(a)", -1.0)]);
    for (circuit, given) in [node, coil] {
        for step in ["100u", "1u", "10n", "0.1n"] {
            let r = run(&format!("t\n{circuit}\n.tran {step} 1m uic\n.end\n"));
            assert!(!r.warnings.iter().any(|w| w.contains("contradict")), "{:?}", r.warnings);
            for (name, right) in given {
                let first = r.plots[0].signal(name).unwrap()[0];
                assert!((first / right - 1.0).abs() < 1.1e-5, "a print step of {step}: {name} begins at {first}, not at {right}");
            }
        }
    }
}

/// How long the start takes is found by trying, and no trial leaves anything behind for the next
/// one. Here a coil pushes its 2 uA through 40 megohm. Once the 80 V that this takes counted as the
/// size of that node, the next trial found no end.
#[test]
fn a_start_that_is_tried_again_begins_afresh() {
    for step in ["1u", "100u"] {
        let r = run(&format!(
            "coils\nv1 s 0 1\nr1 s a 200\nl1 b a 2n ic=0\nc1 b 0 1f ic=-0.5\nl2 b c 900n ic=2u\nr2 c 0 40meg\n\
             d1 a c dm\n.model dm d is=1e-14\n.options reltol=1e-2\n.tran {step} 1m uic\n.end\n"
        ));
        for (name, right) in [("v(b)", -0.5), ("i(l2)", 2e-6), ("v(c)", 80.0)] {
            let first = r.plots[0].signal(name).unwrap()[0];
            assert!((first / right - 1.0).abs() < 1e-4, "a print step of {step}: {name} begins at {first}, not at {right}");
        }
    }
}

/// Behind 1 milliohm the same node loses its charge within 1e-18 s, and the first point of a run
/// of 1 ms comes 7e-17 s after time 0 at the earliest: the run says that the charge was not held.
#[test]
fn a_charge_that_is_gone_before_the_first_point_is_reported() {
    for (ohms, held) in [("1m", false), ("1k", true)] {
        let r = run(&format!("t\nv1 s 0 0\nr1 s a {ohms}\nc1 a 0 1f ic=1\n.tran 1u 1m uic\n.end\n"));
        let told = r.warnings.iter().filter(|w| w.contains("v(a) moves by") && w.contains("t = 0e0 s")).count();
        // What is left of the charge at time 0 goes in one more jump.
        let unheld = r.stats.analyses[0].work.unheld;
        assert!((unheld == 0, told) == (held, !held as usize), "{ohms}: {unheld}, {:?}", r.warnings);
    }
    // So is a current that is gone as soon. The coil then begins at rest.
    let r = run("t\nl1 a 0 1f ic=1m\nr1 a 0 1k\n.tran 1u 1m uic\n.end\n");
    let v = r.plots[0].signal("v(a)").unwrap()[0];
    assert!(r.warnings.iter().any(|w| w.contains("not kept: l1 with 0.001 A")) && v.abs() < 1e-9, "{v} V, {:?}", r.warnings);
}

/// A comparator with positive feedback, given `side` volts away from its threshold of 2.5 V.
fn latch(width: &str, side: f64, reltol: f64, tran: &str) -> Run {
    run(&format!(
        "latch\nb1 c 0 v = 2.5 + 2.5*tanh((v(p)-v(n))/{width})\nv1 r 0 2.5\nr1 c p 10k\nr2 p r 10k\nc1 p 0 1p\n\
         r3 c n 100k\nc2 n 0 1n\n.ic v(n)=2.5 v(p)={:e}\n.options reltol={reltol}\n.tran {tran} uic\n.end\n",
        2.5 + side
    ))
}

/// Such a latch doubles its distance from the threshold in 0.17 ps, or in 6 fs, and the first
/// jump of a run of 20 us takes 0.4 ps if that will do. Over so long a time every start leads to
/// either side, or to none.
#[test]
fn a_latch_begins_where_it_is_given() {
    for (width, side) in [("30u", -1e-5), ("30u", 1e-5), ("1u", 1e-5), ("1u", 1e-4)] {
        for reltol in [1e-2, 1e-3, 1e-4] {
            let r = latch(width, side, reltol, "2u 20u");
            let p = r.plots[0].signal("v(p)").unwrap()[0] - 2.5;
            assert!((p - side).abs() < 1e-7, "width {width}, reltol {reltol}: given {side} V, begins at {p} V");
        }
    }
}

/// The four transistors of a memory cell, given 10 uV beside its balance. The supply jumps, and
/// takes the wells along.
fn cell(tran: &str, reltol: f64) -> Run {
    let model = "level=14 version=4.5 tnoimod=1 rbodymod=1";
    run(&format!(
        "cell\n.model n nmos {model}\n.model p pmos {model}\nv1 vdd 0 1.8\nmp1 q qb vdd vdd p l=0.15u w=2u\n\
         mn1 q qb 0 0 n l=0.15u w=1u\nmp2 qb q vdd vdd p l=0.15u w=2u\nmn2 qb q 0 0 n l=0.15u w=1u\nc1 q 0 1f\n\
         c2 qb 0 1f\n.ic v(q)=0.80001 v(qb)=0.8\n.options reltol={reltol}\n.tran {tran} uic\n.end\n"
    ))
}

/// How long the start may take depends on the print step at first. Whatever it takes, the cell begins
/// with the charges it is given.
#[test]
fn a_start_lasts_as_long_as_transistors_need() {
    for tran in ["1p 1n", "0.1n 10n", "1u 500u"] {
        let r = cell(tran, 1e-3);
        let (q, work) = (r.plots[0].signal("v(q)").unwrap()[0], r.stats.analyses[0].work);
        assert!((q - 1.6227).abs() < 1e-3, ".tran {tran}: v(q) begins at {q} V");
        // The wells that are taken from forward to reverse bias do not hold up the search.
        assert!(work.evaluations < 3000, ".tran {tran}: {} evaluations", work.evaluations);
        assert!(work.jumps == 0 && work.unheld == 0, ".tran {tran}: {work:?}, {:?}", r.warnings);
    }
    // In what follows from a print step of 10 ps the transistors of this amplifier find no rest. The
    // start then takes longer.
    let model = "level=14 version=4.5 tnoimod=1 rbodymod=1";
    let deck = format!(
        "amplifier\n.model n nmos {model}\n.model p pmos {model}\nv1 vdd 0 1.8\nm1 a in t 0 n l=0.5u w=0.7u\n\
         m2 b inb t 0 n l=0.5u w=14.2u\nm3 a a vdd vdd p l=0.5u w=4.1u\nm4 b a vdd vdd p l=0.5u w=3.7u\n\
         m5 t bias 0 0 n l=1u w=9.3u\nv2 bias 0 0.3\nv3 in 0 0.1\nv4 inb 0 0.5\n.ic v(a)=-0.1 v(b)=1.2\n\
         .tran 10p 10n uic\n.end\n"
    );
    let run = run(&deck);
    for (node, first, last) in [("v(a)", 1.1294, 1.6191), ("v(b)", 2.0575, 0.0007)] {
        let v = run.plots[0].signal(node).unwrap();
        let (a, b) = (v[0], *v.last().unwrap());
        assert!((a - first).abs() < 1e-3 && (b - last).abs() < 1e-3, "{node} goes from {a} V to {b} V");
    }
}

/// Where time is resolved to a femtosecond only, the wells are done sooner than any step can
/// follow. The cell then jumps from the row at time 0, and that row is what it was.
#[test]
fn a_run_that_has_to_jump_at_once_begins_where_any_other_does() {
    for (tran, reltol) in [("10u 5m", 1e-4), ("1m 500m", 1e-3)] {
        let r = cell(tran, reltol);
        let (q, work) = (r.plots[0].signal("v(q)").unwrap()[0], r.stats.analyses[0].work);
        assert!((q - 1.6227).abs() < 0.01, ".tran {tran}: v(q) begins at {q} V");
        assert!(work.unheld == 0, ".tran {tran}: {work:?}, {:?}", r.warnings);
    }
}

/// Diodes in series begin to conduct one after the other, however steep they are.
#[test]
fn a_chain_of_steep_diodes_begins() {
    for n in [3, 4, 8] {
        let mut deck = format!("chain\nv1 n0 0 42\nr1 n{n} 0 1meg\n.model d d(is=1e-14 n=0.01)\n");
        for i in 1..=n {
            deck += &format!("d{i} n{} n{i} d\nc{i} n{i} 0 {i}p\n", i - 1);
        }
        let end = *signal(&(deck + ".tran 10n 1u uic\n.end\n"), &format!("v(n{n})")).last().unwrap();
        // Each has 5.731 mV at 42 uA.
        let right = 42.0 - 5.731e-3 * n as f64;
        assert!((end - right).abs() < 1e-4, "{n} diodes: {end} V, not {right} V");
    }
}

/// Also beside a source that has a long way to go: a thousandth of 960 V is no measure for what may be
/// wrong with steep diodes in series.
#[test]
fn a_chain_of_diodes_begins_beside_a_high_source() {
    let deck = "chain\nv1 a 0 9\nd1 a b d\nd2 b e d\nv2 h 0 960\n.model d d(is=1e-12 n=0.03)\n.options reltol=1e-5\n.tran 1u 10u uic\n.end\n";
    let end = *signal(deck, "v(e)").last().unwrap();
    assert!((end - 9.0).abs() < 1e-4, "v(e) ends at {end} V");
}

/// And it goes to the side where it begins, however long the first step might be: one that passes
/// over the growth would end in the balance between the two, and so would all that follow.
#[test]
fn a_latch_goes_to_the_side_where_it_begins() {
    for (width, side) in [("30u", -1e-5), ("30u", 1e-5), ("1u", 1e-5)] {
        for tran in ["2n 100n", "20n 1u", "2u 20u"] {
            for reltol in [1e-2, 1e-3, 1e-4] {
                let r = latch(width, side, reltol, tran);
                let (c, right) = (*r.plots[0].signal("v(c)").unwrap().last().unwrap(), if side > 0.0 { 5.0 } else { 0.0 });
                assert!((c - right).abs() < 1e-3, "width {width}, {side} V, .tran {tran}, reltol {reltol}: v(c) ends at {c} V");
            }
        }
    }
    // So does one of transistors.
    let q = *cell("1u 500u", 1e-3).plots[0].signal("v(q)").unwrap().last().unwrap();
    assert!((q - 1.8).abs() < 1e-3, "v(q) ends at {q} V");
}

/// The first step begins with the charge that is there at time 0. What a source delivers
/// while that is found, a millivolt here, is no part of it.
#[test]
fn the_first_step_begins_with_the_charge_of_the_first_point() {
    let r = run("t\ni1 0 a 1m\nc1 a 0 1p ic=1\n.tran 1u 100u uic\n.end\n");
    let plot = &r.plots[0];
    for (t, v) in plot.signal("time").unwrap().iter().zip(plot.signal("v(a)").unwrap()) {
        let right = 1.0 + 1e9 * t;
        assert!((v / right - 1.0).abs() < 1e-9, "{v} V at {t} s, not {right} V");
    }
}

/// The current that a ramp drives into a capacitor is there from time 0, whether the ramp
/// lasts for a tenth of a picosecond or for a microsecond, and so is the voltage that a
/// ramp of current makes in a coil. Two capacitors in a row take what they take together.
#[test]
fn the_slope_of_a_source_shows_in_the_first_point() {
    for rise in [1e-13_f64, 1e-12, 1e-9, 1e-6] {
        let ramp = |to: &str| format!("pwl(0 0 {rise:e} {to})");
        let r = run(&format!(
            "t\nv1 p 0 {}\nc1 p 0 1n\nv2 q 0 {}\nc2 q m 1n\nc3 m 0 3n\nr3 m 0 1k\n\
             i4 0 x {}\nl4 x 0 1u\nb5 y 0 v = 2*time/{rise:e}\nc5 y 0 1n\n.tran 1u {:e} uic\n.end\n",
            ramp("2"),
            ramp("2"),
            ramp("2m"),
            rise.max(1e-9)
        ));
        for (name, right) in [("i(v1)", -2e-9), ("i(v2)", -1.5e-9), ("v(x)", 2e-9), ("i(b5)", -2e-9)] {
            let (first, right) = (r.plots[0].signal(name).unwrap()[0], right / rise);
            assert!((first / right - 1.0).abs() < 1e-6, "a rise in {rise:e} s: {name} begins at {first}, not at {right}");
        }
    }
}

/// An amplifier of transistors, switched on with nothing charged. Within a picosecond its output
/// moves by more than a volt, and nodes inside it are done in femtoseconds. The row at time 0
/// is from before all that, whatever the print step and `reltol`, and the first steps are short
/// enough to follow it, so nothing has to jump.
#[test]
fn an_amplifier_begins_with_the_charges_it_is_given() {
    let Some(library) = tools::sky130("an_amplifier_begins_with_the_charges_it_is_given") else { return };
    let fet = |name: &str, nodes: &str, width: f64| {
        let kind = if nodes.ends_with("vdd") { "pfet" } else { "nfet" };
        format!("x{name} {nodes} sky130_fd_pr__{kind}_01v8 l=0.5 w={width}\n")
    };
    let transistors: String = [
        ("1", "n1 vm n3 vss", 0.75),
        ("2", "n2 0 n3 vss", 0.75),
        ("3", "n3 ib vss vss", 0.75),
        ("4", "ib ib vss vss", 0.75),
        ("5", "out ib vss vss", 6.5),
        ("6", "n1 n1 vdd vdd", 0.75),
        ("7", "n2 n1 vdd vdd", 0.75),
        ("8", "out n2 vdd vdd", 17.0),
    ]
    .map(|(name, nodes, width)| fet(name, nodes, width))
    .concat();
    for step in ["10n 100u", "1u 100u", "10u 1m"] {
        for reltol in [1e-2, 1e-3, 1e-4] {
            let r = run(&format!(
                "amplifier\n.lib \"{}\" tt\nv1 vdd 0 1.8\nv2 vss 0 -1.8\ni1 vdd ib 30u\n{transistors}\
                 c1 n4 out 2.7p\nr1 n2 n4 50\nr2 vm out 1k\nr3 vm 0 1k\n.options reltol={reltol}\n.tran {step} uic\n.end\n",
                library.display()
            ));
            let v = r.plots[0].signal("v(out)").unwrap()[0];
            assert!((v + 0.3600).abs() < reltol + 5e-4, ".tran {step}, reltol {reltol}: v(out) begins at {v} V");
            let work = r.stats.analyses[0].work;
            assert!(work.jumps == 0 && work.unheld == 0, ".tran {step}, reltol {reltol}: {work:?}, {:?}", r.warnings);
        }
    }
}

/// Compare a run with the exact solution of a linear network: `first` just after time 0 within 1e-6 of `size`, the
/// largest voltage of all, and `later` within 1 %. No row may show a voltage larger than that.
fn judge(what: &str, deck: &str, size: f64, first: &[(&str, f64)], later: &[(&str, [f64; 4])]) -> Run {
    let r = run(deck);
    for (name, right) in first {
        let v = r.plots[0].signal(name).unwrap()[0];
        assert!((v - right).abs() < 1e-6 * size, "{what}: {name} begins at {v} V, not at {right} V");
    }
    for (name, right) in later {
        for (t, right) in [1e-12, 1e-11, 1e-10, 1e-9].into_iter().zip(right) {
            let v = at(&r, name, t);
            assert!((v - right).abs() < 0.01 * size, "{what}: {name} is {v} V at {t} s, not {right} V");
        }
        let far = r.plots[0].signal(name).unwrap().iter().fold(0.0f64, |far, v| far.max(v.abs()));
        assert!(far < 1.001 * size, "{what}: {name} goes to {far} V");
    }
    r
}

/// A controlled source across capacitors asks for charge that can get there through a resistor only. It does
/// so in no time, and no crossing is short enough to hold what was there before. The search for one ended at 1e-20 s,
/// where 1.3 nC through 6.5 ohm take 1e12 V. That was the row at time 0 and then the size of
/// the node, so that no step after it was too long: the right values are from an exact solution.
#[test]
fn a_charge_that_the_sources_force_moves_before_the_first_point() {
    let deck = include_str!("start/one-mode.cir");
    let r = judge("one mode", deck, 920.2, &[("v(1)", -920.190364), ("v(3)", -919.709595), ("v(4)", -919.190364)], &[]);
    let told = r.warnings.iter().any(|w| w.contains("v(4) moves by") && w.contains("its charge is not held"));
    assert!(told && r.stats.analyses[0].work.unheld == 1, "{:?}", r.warnings);
    // Everything here moves with one time constant.
    let (begin, end) = (-919.190364, -462.031462);
    let tau = 1e-11 / f64::ln((begin - end) / (-703.408965 - end));
    for (t, v) in r.plots[0].signal("time").unwrap().iter().zip(r.plots[0].signal("v(4)").unwrap()) {
        let right = end + (begin - end) * (-t / tau).exp();
        assert!((v - right).abs() < 2e-3 * 920.2, "{v} V at {t} s, not {right} V");
    }
    judge(
        "network 74",
        include_str!("start/net-74.cir"),
        131.446,
        &[("v(1)", 124.936485), ("v(2)", 131.446194), ("v(3)", 129.429772), ("v(4)", 125.977991)],
        &[("v(2)", [122.381349, 62.7877349, -11.4750711, -15.6935853]), ("v(3)", [120.149979, 59.1648259, -16.1712494, -16.3743893])],
    );
    judge(
        "network 97",
        include_str!("start/net-97.cir"),
        28.7583,
        &[("v(2)", -8.18996343), ("v(3)", -12.8588861), ("v(4)", -10.1045661), ("v(5)", -14.2689029)],
        &[("v(4)", [-8.78659593, -5.78333118, -4.70955752, -0.751732183]), ("v(5)", [-12.0603771, -7.16755927, -7.04990898, -7.43370638])],
    );
}

/// It takes no more than a last digit. Where what is given misses what the source asks for by a tenth of a microvolt, the row at
/// time 0 said 360 kV, as every round of the start added one more pulse of current.
#[test]
fn a_start_that_all_but_agrees_with_the_sources_is_the_same_start() {
    let deck = include_str!("start/one-mode.cir");
    for off in [0.0, 1e-9, 3e-9, 1e-7, 1e-6] {
        let given = format!(".ic v(1)={:?} v(3)=-1.5 v(4)=-1\n.options", -2.0 - off);
        let (v1, v3, v4) = (-901.086268, -900.586268, -900.086268);
        let r = run(&deck.replace(".options", &given));
        for (name, right) in [("v(1)", v1), ("v(3)", v3), ("v(4)", v4)] {
            let v = r.plots[0].signal(name).unwrap()[0];
            assert!((v - right).abs() < 1e-4 * 901.1, "{off} V: {name} begins at {v} V, not at {right} V");
        }
        let told = r.warnings.iter().any(|w| w.contains("moves by"));
        // At 3e-9 V something moves by 1.4 tolerances.
        assert_eq!(told, off > 5e-9, "{off} V, and what is within two tolerances is not told: {:?}", r.warnings);
    }
    // Beside it a charge that needs the shortest crossing of all, where the pulses are highest.
    let leak = deck.replace(".options", "cl l 0 1f\nrl l 0 1m\n.ic v(l)=3\n.options");
    let v = run(&leak).plots[0].signal("v(4)").unwrap()[0];
    assert!((v / -919.190364 - 1.0).abs() < 2e-3, "beside a leak v(4) begins at {v} V");
}

/// A shorter crossing leaves less of what flows, and more of what rounding makes of voltages that rise as it gets
/// shorter. Where the rounds of the start did not end, the search went on to the shortest crossing, and the
/// row at time 0 was that rounding. In the half bridge nothing even jumps: a8 began at 38.37 V.
#[test]
fn a_start_is_not_shorter_than_it_has_to_be() {
    judge(
        "network 33",
        include_str!("start/net-33.cir"),
        22.8209,
        &[("v(2)", -5.72929559), ("v(3)", -7.23556511), ("v(4)", -6.78108047), ("v(5)", -11.3189565)],
        &[("v(3)", [-7.28404812, -7.70521254, -10.8105808, -18.5607037]), ("v(5)", [-11.2567087, -10.7272075, -7.57021217, -5.51237241])],
    );
    judge(
        "network 43",
        include_str!("start/net-43.cir"),
        18.8147,
        &[("v(1)", 8.43244176), ("v(2)", 5.64881396), ("v(3)", 3.55012742), ("v(4)", 5.64981105)],
        &[("v(2)", [5.64760142, 5.6367054, 5.52939694, 4.60567208]), ("v(3)", [3.54990228, 3.54787918, 3.52795489, 3.35644406])],
    );
    judge(
        "network 19",
        include_str!("start/net-19.cir"),
        10.2607,
        &[("v(1)", -10.1378875), ("v(2)", -3.06252679), ("v(3)", -10.2606706), ("v(4)", -7.12314509)],
        &[("v(2)", [-2.88535632, -2.19050095, -2.74768908, -2.75111396]), ("v(3)", [-9.56098479, -5.54772293, -2.57564031, -2.57453951])],
    );
    let r = judge(
        "half bridge",
        include_str!("start/half-bridge-linear.cir"),
        61.03,
        &[("v(a8)", 39.8060129), ("v(b8)", 15.3627722), ("v(b5)", 15.3674011), ("v(sw)", 33.819479)],
        &[("v(a8)", [39.6927985, 38.7460722, 33.82114, 29.2282523]), ("v(b8)", [15.2278262, 14.1236477, 9.2850693, 5.08775289])],
    );
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
}

/// A search that found nothing in the shortest crossing was not tried again in the longer ones, where it was needed:
/// 'time step too small at t = 0 s'. With a coarser `abstol` the same half bridge has always run.
#[test]
fn half_bridges_with_package_inductances_start() {
    for (what, deck) in [
        ("diodes", include_str!("start/half-bridge-diodes.cir")),
        ("load", include_str!("start/half-bridge-load.cir")),
        ("mosfets", include_str!("start/half-bridge-mosfets.cir")),
    ] {
        let (r, fine) = (run(deck), run(&deck.replace(".options reltol=1e-3", ".options reltol=1e-5").replace(".options", ".options abstol=1e-10")));
        assert!(*r.plots[0].signal("time").unwrap().last().unwrap() > 0.999e-7, "{what} does not end");
        for name in ["v(sw)", "v(gh)", "v(out)", "i(l1)"] {
            for t in [0.0, 1e-9, 1e-8, 5e-8, 1e-7] {
                let (v, right) = (at(&r, name, t), at(&fine, name, t));
                assert!((v - right).abs() < 0.2, "{what}: {name} is {v} at {t} s, not {right}");
            }
        }
    }
}

/// The rounding beside milliohms, which passes by now, ends most of these stops as well. With a tight tolerance
/// some are left that only the second search ends: 4 of 58 random half bridges at 1e-6.
#[test]
fn a_half_bridge_starts_with_a_tight_tolerance() {
    let r = run(include_str!("start/half-bridge-tight.cir"));
    assert!(*r.plots[0].signal("time").unwrap().last().unwrap() > 0.999e-7, "it does not end");
}
