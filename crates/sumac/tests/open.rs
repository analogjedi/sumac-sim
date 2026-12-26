/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Circuits whose DC equations leave something open: nodes that only capacitance links with
//! the rest, and coils in a ring without resistance. What a slow rise of all sources from
//! zero would lead to decides: see 'Operating point' in `docs/architecture.md`.
//!
//! The larger judges are in `tests/open`: random linear circuits against exact fractions and
//! against what their sources feed, and random circuits with transistors against slow rises.

use sumac::{Design, LoadOptions, Run};
use std::f64::consts::PI;
use std::path::Path;

fn design(cards: &[&str]) -> Design {
    let deck = format!("open circuit\n{}\n.end\n", cards.join("\n"));
    Design::parse(&deck, Path::new("test.cir"), &LoadOptions::default()).unwrap()
}

fn run(cards: &[&str]) -> Run {
    let run = design(cards).run().unwrap();
    assert!(run.error().is_none(), "{cards:?}: {:?}", run.error());
    run
}

/// Why a circuit is refused.
fn refusal(cards: &[&str]) -> String {
    let run = design(cards).run().unwrap();
    run.error().unwrap_or_else(|| panic!("{cards:?} runs")).to_string()
}

fn notes(run: &Run) -> Vec<String> {
    run.remarks.iter().map(|r| r.to_string()).collect()
}

fn signal<'a>(run: &'a Run, plot: usize, name: &str) -> &'a [f64] {
    run.plots[plot].signal(name).unwrap_or_else(|| panic!("no {name}"))
}

/// The value of a signal at the first point of the first analysis.
fn first(run: &Run, name: &str) -> f64 {
    signal(run, 0, name)[0]
}

fn last(run: &Run, plot: usize, name: &str) -> f64 {
    *signal(run, plot, name).last().unwrap()
}

#[track_caller]
fn close(got: f64, wanted: f64, tolerance: f64, what: &str) {
    let largest = tolerance * wanted.abs().max(1e-30);
    assert!((got - wanted).abs() <= largest, "{what}: {got:e} instead of {wanted:e}");
}

/// Real and imaginary part of a signal of an AC analysis.
fn complex(run: &Run, plot: usize, name: &str) -> Vec<(f64, f64)> {
    signal(run, plot, name).chunks_exact(2).map(|c| (c[0], c[1])).collect()
}

// What the DC equations leave open.

/// ngspice says 0 V, and a quarter of the input one analysis later.
#[test]
fn a_capacitive_divider_is_one_at_dc_too() {
    let divider = ["v1 a 0 2 ac 1", "c1 a b 1p", "c2 b 0 3p"];
    let run = run(&[&divider[..], &[".op", ".dc v1 -1 3 0.5", ".ac dec 1 1u 1g", ".tran 1n 10n"]].concat());
    assert_eq!(first(&run, "b"), 0.5);
    for (a, b) in signal(&run, 1, "a").iter().zip(signal(&run, 1, "b")) {
        close(*b, a / 4.0, 1e-15, "sweep");
    }
    for (re, im) in complex(&run, 2, "b") {
        close(re, 0.25, 1e-15, "small signal");
        assert_eq!(im, 0.0);
    }
    for b in signal(&run, 3, "b") {
        close(*b, 0.5, 1e-15, "at rest");
    }
}

/// `1p (2 - f)` flows in and `1p (f + f²)` is stored, also if the formula for the charge
/// has a constant in it.
#[test]
fn the_charge_need_not_be_proportional_to_the_voltage() {
    for constant in ["", "+3p", "-1n"] {
        let store = format!("c2 f 0 q='1p*(v(f)+v(f)**2){constant}'");
        let run = run(&["v1 a 0 1.25", "c1 a f 1p", &store, ".op"]);
        close(first(&run, "f"), 0.5, 1e-9, constant);
    }
}

#[test]
fn an_island_can_have_currents_inside() {
    // A battery drives a current round, and the charge decides about the level.
    let run = run(&[
        "v1 a 0 1", "c1 a b 2p", "c2 c 0 1p", "c3 d 0 5p",
        "v2 b d 1.1", "r1 b c 3k", "r2 c d 7k",
        ".op",
    ]);
    let (b, c, d) = (first(&run, "b"), first(&run, "c"), first(&run, "d"));
    close(b - d, 1.1, 1e-12, "battery");
    close(b - c, 0.33, 1e-12, "divider");
    close(2.0 * (b - 1.0) + c + 5.0 * d, 0.0 + 1e-300, 1e285, "charge");
    close(first(&run, "i(v2)"), -1.1 / 10e3, 1e-12, "current");
}

/// The charge of an island must not drown beside the currents in it.
#[test]
fn large_conductances_do_not_hide_a_small_charge() {
    for ohms in ["1u", "1m", "1", "1k", "1meg", "1t"] {
        let (r1, r2) = (format!("r1 b c {ohms}"), format!("r2 c d {ohms}"));
        let run = run(&["v1 a 0 1", "c1 a b 1a", "c2 c 0 1a", "c3 d 0 2a", &r1, &r2, ".op"]);
        for node in ["b", "c", "d"] {
            close(first(&run, node), 0.25, 1e-13, &format!("{ohms} at {node}"));
        }
    }
}

#[test]
fn the_flux_tells_how_coils_share_a_current() {
    let apart = run(&["i1 0 a 3", "l1 a 0 1u", "l2 a 0 2u", ".op"]);
    close(first(&apart, "i(l1)"), 2.0, 1e-14, "l1");
    close(first(&apart, "i(l2)"), 1.0, 1e-14, "l2");
    // With M = 1 uH: (1.5 - 1) uH × i1 = (4 - 1) uH × i2.
    let m = 1.0 / 6f64.sqrt();
    let k = format!("k1 l1 l2 {m:.17}");
    let coupled = run(&["i1 0 a 7", "l1 a 0 1.5u", "l2 a 0 4u", &k, ".op"]);
    close(first(&coupled, "i(l1)"), 6.0, 1e-12, "coupled l1");
    close(first(&coupled, "i(l2)"), 1.0, 1e-12, "coupled l2");
}

#[test]
fn a_transformer_can_hang_on_a_source() {
    let run = run(&["v1 a 0 sin(0 1 1meg)", "l1 a 0 1u", "l2 b 0 4u", "k1 l1 l2 0.9", "r1 b 0 50", ".op"]);
    for current in ["i(v1)", "i(l1)", "i(l2)"] {
        assert_eq!(first(&run, current), 0.0, "{current}");
    }
    assert_eq!(notes(&run).len(), 1);
    assert!(notes(&run)[0].starts_with("no resistance limits the direct current through l1, so the flux decides"));
}

/// Extracted netlists are full of them.
#[test]
fn what_has_both_ends_at_one_node_does_not_count() {
    let divider = ["v1 a 0 1", "c1 a b 1p", "c2 b 0 1p", ".model d d is=1f"];
    for dummy in ["r1 b b 1k", "c3 b b 1p", "d1 b b d", "g1 b b b 0 1m", "g1 b b a 0 1m", "b1 b b i='v(b)'"] {
        let run = run(&[&divider[..], &[dummy, ".op"]].concat());
        assert_eq!(first(&run, "b"), 0.5, "{dummy}");
        assert!(notes(&run)[0].starts_with("no direct current reaches v(b)"), "{dummy}: {:?}", notes(&run));
    }
}

/// A slow rise charges capacitors, and what flows into them passes controlled sources, too.
#[test]
fn what_controlled_sources_bring_counts() {
    let f = 1e-12;
    let circuits: [(&str, &[&str], &str, f64); 5] = [
        ("a mirror copies half the charge of c1", &["vs in a 0", "c1 a 0 2p", "f1 0 x vs 0.5", "c2 x 0 1p"], "x", 1.0),
        (
            "a mirror makes a capacitor of 1 pF one of 6 pF",
            &["c1 in x 3p", "c2 x s 1p", "vs s 0 0", "f1 x 0 vs 5"],
            "x",
            3.0 * f / (3.0 * f + 6.0 * f),
        ),
        (
            "a buffer drives the other end of a resistor",
            &["c1 in x 1p", "c2 x 0 3p", "e1 b 0 x 0 1", "r1 b x 1k"],
            "x",
            0.25,
        ),
        (
            "an integrator between two filters",
            &["r1 in a 1k", "c1 a 0 1n", "r2 in b 1k", "c2 b 0 3n", "g1 0 x a b 1m", "c3 x 0 1n"],
            "x",
            2.0,
        ),
        (
            // The first one has 4 nF to charge.
            "an integrator behind another one",
            &[
                "r1 in a 1k", "c1 a 0 1n", "r2 in b 1k", "c2 b 0 3n", "g1 0 y a b 1m", "c3 y 0 1n",
                "r3 y c 1k", "c4 c 0 1n", "r4 y d 1k", "c5 d 0 2n", "g2 0 x c d 1m", "c6 x 0 1n",
            ],
            "x",
            0.5,
        ),
    ];
    for (what, cards, node, wanted) in circuits {
        let at_rest = run(&[cards, &["v1 in 0 1 ac 1", ".op", ".ac lin 1 0.01 0.01"]].concat());
        close(first(&at_rest, node), wanted, 1e-12, what);
        // That is the limit of small signals at low frequencies, too.
        close(complex(&at_rest, 1, node)[0].0, wanted, 1e-6, what);
        let rise = run(&[cards, &["v1 in 0 pwl(0 0 10m 1)", ".option reltol=1e-6", ".tran 0.1m 11m uic"]].concat());
        close(last(&rise, 0, node), wanted, 1e-6, what);
    }
}

/// Two voltage sources in parallel are refused, unless one of them follows something else.
/// What has passed the source is 99.9 GOhm times the charge at `d`, and only that resistor
/// tells: it conducts 1e-14 times what the other one does at the same node.
#[test]
fn large_and_small_resistors_in_one_island_count_as_written() {
    let island = ["v1 s 0 1", "r1 b d 1m", "r2 d e 99.9g", "c1 d s 1p"];
    let more: [&[&str]; 2] = [
        &["c2 e 0 1", "g1 out e b e 1", "c3 out 0 1"],
        &["g1 out e b e 1", "c2 f 0 1", "c3 out a 1", "c4 a s 1", "r3 f e 1"],
    ];
    for more in more {
        let run = run(&[&island[..], more, &[".op"]].concat());
        close(first(&run, "e"), 0.0999 / 1.0999, 1e-10, "island");
    }
}

#[test]
fn sources_in_parallel_can_decide_about_a_coil_elsewhere() {
    // They hold v(b) at zero, whatever flows there, and so the flux of l1.
    let run = run(&["v1 a 0 0", "e1 a 0 b 0 1", "f1 b 0 v1 1", "i1 0 b 1m", "r1 b 0 1k", "l1 b 0 1m", ".op"]);
    assert_eq!((first(&run, "i(l1)"), first(&run, "i(v1)")), (0.0, 1e-3));
    let start = "no direct voltage fixes the current i(l1) = 0 A. It follows from the flux that e1 would pass on in a slow rise";
    assert!(run.warnings.len() == 1 && run.warnings[0].starts_with(start), "{:?}", run.warnings);
}

const TRANSISTORS: [&str; 4] = [
    ".model n4 nmos level=54 version=4.5 tnoimod=1 toxe=2n vth0=0.4 cgso=2e-10 cgdo=2e-10",
    ".model p4 pmos level=54 version=4.5 tnoimod=1 toxe=2n vth0=-0.4 cgso=2e-10 cgdo=2e-10",
    ".model n3 nmos level=49 version=3.2 tox=4n vth0=0.45 k1=0.5 k2=0 capmod=3 cgso=2e-10 cgdo=2e-10",
    ".model p3 pmos level=49 version=3.2 tox=4n vth0=-0.45 k1=0.5 k2=0 capmod=3 cgso=2e-10 cgdo=2e-10",
];

/// Two floating gates, one of them in two parts, in amplifiers.
const FLOATING_GATES: [&str; 12] = [
    "r1 vdd d 20k",
    "m1 d f 0 0 n4 w=2u l=0.2u",
    "c1 in f 5f",
    "c2 f 0 1f",
    "c3 d f 0.5f",
    "m2 e g vdd vdd p3 w=4u l=0.5u",
    "r2 e 0 50k",
    "r3 g h 1meg",
    "m3 e h 0 0 n3 w=1u l=0.5u",
    "c4 in g 2f",
    "c5 h d 3f",
    "c6 h 0 q='2f*tanh(v(h))'",
];

#[test]
fn a_floating_gate_rests_where_a_slow_rise_leads() {
    let same = [&FLOATING_GATES[..], &TRANSISTORS].concat();
    let rest = run(&[&same[..], &["v1 vdd 0 1.8", "v2 in 0 1.2", ".option reltol=1e-6", ".op"]].concat());
    let rise = ["v1 vdd 0 pwl(0 0 1m 1.8)", "v2 in 0 pwl(0 0 1m 1.2)", ".option reltol=1e-6", ".tran 5u 1.1m uic"];
    let rise = run(&[&same[..], &rise].concat());
    for node in ["d", "e", "f", "g", "h"] {
        let got = first(&rest, node);
        assert!(got > 0.05 && got < 1.79, "{node} is at {got} V, which shows nothing");
        close(got, last(&rise, 0, node), 1e-6, node);
    }
}

// No steady state.

#[test]
fn a_current_into_a_capacitor_has_no_steady_state() {
    let circuit = ["i1 0 a dc 1m ac 1", "c1 a 0 1u"];
    for analysis in [".op", ".dc i1 1m 2m 1m"] {
        let why = refusal(&[&circuit[..], &[analysis]].concat());
        let wanted = "no steady state: i1 drives 1 mA into v(a), where only capacitance takes it up: the voltage would \
                      rise for ever. Give the current a way to ground, a resistor for example, or run .tran instead";
        assert!(why.contains(wanted), "{why}");
    }
    // A picoampere is a current, too, and this one flows the other way.
    let why = refusal(&["i1 a 0 1p", "c1 a 0 1f", ".op"]);
    assert!(why.contains("i1 draws 1 pA out of v(a)") && why.contains("would fall for ever"), "{why}");

    // A transient analysis starts with an empty capacitor, and small signals are the same
    // at every moment.
    let run = run(&[&circuit[..], &[".tran 10u 3m", ".ac dec 1 1 1k", ".noise v(a) i1 dec 1 1 1k"]].concat());
    for (t, a) in signal(&run, 0, "time").iter().zip(signal(&run, 0, "a")) {
        assert!((a - t / 1e-3).abs() < 1e-12, "{a} V after {t} s");
    }
    close(complex(&run, 1, "a")[0].1, -1.0 / (2.0 * PI * 1e-6), 1e-12, "impedance");
    assert_eq!(run.warnings.len(), 3, "{:?}", run.warnings);
    assert!(run.warnings[0].starts_with(
        "tran: no steady state: i1 drives 1 mA into v(a), where only capacitance takes it up: the voltage rises for ever. \
         The analysis starts without charge or flux there, as if this were switched on at time 0"
    ));
    for (k, analysis) in [(1, "ac"), (2, "noise")] {
        assert!(run.warnings[k].starts_with(&format!("{analysis}: no steady state: i1 drives")), "{}", run.warnings[k]);
        assert!(run.warnings[k].ends_with("Small signals are the same at every moment, so the analysis runs"));
    }
}

/// What is said about the charge at the start is true.
#[test]
fn a_start_with_charge_is_not_called_empty() {
    // `c` rests at 1 V. The source that holds it there has taken its charge out of `a`.
    let run_1 = run(&["i1 0 c 1u", "g1 a c c 0 -1u", "c1 a 0 1n", "c2 c 0 1n", ".tran 1u 10u"]);
    close(signal(&run_1, 0, "c")[0], 1.0, 1e-9, "the part that rests");
    close(signal(&run_1, 0, "a")[0], -1.0, 1e-9, "the part that rises");
    let said = &run_1.warnings[0];
    assert!(said.contains("g1 drives 1 uA into v(a)") && !said.contains("without charge"), "{said}");
    // Without a second part, `a` is empty at first, whoever feeds it.
    let run_2 = run(&["i1 0 c 1u", "r1 c 0 1meg", "g1 a 0 c 0 -1u", "c1 a 0 1n", ".tran 1u 10u"]);
    assert_eq!(signal(&run_2, 0, "a")[0], 0.0);
    assert!(run_2.warnings[0].contains("starts without charge or flux there"), "{:?}", run_2.warnings);
}

/// Voltages and currents that belong to the movement are there from its first moment.
#[test]
fn everything_moves_from_the_beginning() {
    // While one coil's current grows, another has the voltage of a transformer.
    let run_1 = run(&["v1 a 0 2", "l1 a 0 5m", "i1 0 b 5", "l2 b 0 7m", "k1 l1 l2 -0.5", ".tran 0.2u 10u"]);
    let mutual = -0.5 * f64::sqrt(5e-3 * 7e-3);
    let grown = signal(&run_1, 0, "i(l1)");
    for ((t, i), b) in signal(&run_1, 0, "time").iter().zip(grown).zip(signal(&run_1, 0, "b")) {
        close(*i, (2.0 * t - mutual * 5.0) / 5e-3, 1e-12, "current without flux at first");
        close(*b, mutual * 2.0 / 5e-3, 1e-6, "voltage at the open coil");
    }
    // Only a coil can take up what passes the capacitor, so it does at once.
    let run_2 = run(&["i1 0 a 1", "c1 a b 1u", "l1 b 0 1m", ".tran 1u 100u"]);
    for ((t, a), i) in signal(&run_2, 0, "time").iter().zip(signal(&run_2, 0, "a")).zip(signal(&run_2, 0, "i(l1)")) {
        assert!((a - t / 1e-6).abs() < 1e-5, "{a} V after {t} s");
        close(*i, 1.0, 1e-9, "current through the coil");
    }
}

/// One law may be about several things, of which only some rise.
#[test]
fn what_rises_is_named_where_it_does() {
    // The voltage at x settles where g1 takes all of i1, and g2 goes on for ever.
    let mirror = ["i1 0 x 1m", "e1 u 0 x 0 1", "g1 x 0 u 0 1m", "c1 x 0 1p", "g2 y 0 u 0 2m", "c2 y 0 3p", ".op"];
    let why = refusal(&mirror);
    assert!(why.contains("g2 draws 2 mA out of v(y)") && why.contains("would fall for ever. "), "{why}");
    // Nothing but the numbers says that g1 takes back what r1 gives.
    let why = refusal(&["i1 0 a 1u", "r1 a 0 1k", "g1 0 a a 0 1m", "c1 a 0 1p", ".op"]);
    assert!(why.contains("whatever the voltages are, 1 uA are left over at v(a): a voltage would rise for ever. Give"), "{why}");
    let why = refusal(&["v1 a 0 1", "l1 a b 1u", "v2 b c 0", "r1 c d 1k", "h1 d 0 v2 -1k", ".op"]);
    assert!(why.contains("whatever the current is, 1 V are left over across l1: the current would rise for ever. Put"), "{why}");
    // The voltage across l2 is e1's, which follows how fast the current in l1 changes, and
    // that is a matter of 14 V and microhenries.
    let ring = ["c1 f d 3", "r1 c g 0.5", "r2 c 0 2", "r3 e a 0.25", "v1 e b 5", "v2 0 f 2", "l1 c 0 2.38418579101562e-07",
        "l2 b g 2.38418579101562e-07", "l3 c d 3.814697265625e-06", "k1 l1 l2 -0.5", "e1 g b f a 2", ".op"];
    let why = refusal(&ring);
    assert!(why.contains("e1 holds 939.5241 MV across l2, where no resistance limits the current"), "{why}");
}

/// No double is a thousandth, but the netlist is about numbers as they are written.
#[test]
fn gains_cancel_as_they_are_written() {
    // Four times 1/3000 is 1/3000 + 1/1000, but not for doubles.
    let thirds = ["r1 x y 3k", "v2 y 0 0", "f1 0 x v2 4", "r2 x 0 1k", "c1 x 0 1p", "c2 in x 3p", "v1 in 0 1", ".op"];
    let run_1 = run(&thirds);
    close(first(&run_1, "x"), 0.75, 1e-12, "the charge decides");
    let start = "no direct current fixes the level v(x) = 750 mV. It follows from the charge that f1 would pass on";
    assert!(run_1.warnings[0].starts_with(start), "{:?}", run_1.warnings);
    // Here they do not cancel, and v(x) is 1 uA over the difference of the conductances.
    let almost = run(&["i1 0 x 1u", "r1 x 0 3k", "g1 0 x x 0 0.000333", "c1 x 0 1p", ".op"]);
    close(first(&almost, "x"), 3.0, 1e-9, "1/3000 - 0.000333 is 1/3000000");
}

/// Then a source that only switches may end it.
#[test]
fn a_source_that_switches_may_end_a_rise() {
    let circuit = ["v1 in 0 1", "b1 0 x i='v(x)<v(in) ? 1u : 0'", "c1 x 0 1p"];
    let why = refusal(&[&circuit[..], &[".op"]].concat());
    assert!(why.contains("b1 drives 1 uA into v(x)") && why.contains("would rise for ever, or until b1 changes. "), "{why}");
    let run = run(&[&circuit[..], &[".tran 1n 5u"]].concat());
    close(last(&run, 0, "x"), 1.0, 2e-3, "it does");
}

/// Where a capacitance changes while its voltage rises, small signals do, too.
#[test]
fn small_signals_of_a_circuit_that_changes_for_ever_are_refused() {
    let circuit = ["i1 0 a dc 1m ac 1", "c1 a 0 q='1u*(v(a)+v(a)**3)'"];
    for analysis in [".ac dec 1 1 1k", ".noise v(a) i1 dec 1 1 1k"] {
        let why = refusal(&[&circuit[..], &[analysis]].concat());
        assert!(why.contains("no steady state: i1 drives 1 mA into v(a)"), "{why}");
    }
    let rising = run(&[&circuit[..], &[".tran 1u 2m"]].concat());
    close(last(&rising, 0, "a"), 1.0, 1e-3, "2 uC make 1 V");
    // Elsewhere it may be as it likes, if it does not notice.
    let apart = ["r1 b 0 1k", "d1 b 0 d", "i2 0 b 1m", ".model d d is=1f"];
    let beside = run(&[&["i1 0 a dc 1m ac 1", "c1 a 0 1u"], &apart[..], &[".ac dec 1 1 1k"]].concat());
    assert_eq!(beside.warnings.len(), 1, "{:?}", beside.warnings);

    // Behind two integrators in a row, nothing moves at first.
    let chain = ["i1 0 a 1m", "c1 a 0 1u", "g1 0 b a 0 1u", "i2 0 b 0 ac 1", ".ac lin 1 1 1"];
    let why = refusal(&[&chain[..], &["c2 b 0 q='1u*(v(b)+v(b)**3)'"]].concat());
    assert!(why.contains("no steady state: i1 drives 1 mA into v(a)"), "{why}");
    let linear = run(&[&chain[..], &["c2 b 0 q='1u*v(b)'"]].concat());
    close(complex(&linear, 0, "b")[0].1, -1.0 / (2.0 * PI * 1e-6), 1e-12, "impedance");
}

/// Ammeters and inputs for small signals are zero.
#[test]
fn sources_that_are_zero_drive_nothing() {
    let why = refusal(&["i1 0 a 1m", "i2 0 a 0 ac 1", "c1 a 0 1u", ".op"]);
    assert!(why.contains("no steady state: i1 drives 1 mA into v(a)"), "{why}");
    let why = refusal(&["v1 a 0 1", "v2 a b 0", "l1 b 0 1m", ".op"]);
    assert!(why.contains("no steady state: v1 holds 1 V across l1"), "{why}");
}

/// Then nobody looks for one, however hard that is.
#[test]
fn sources_alone_can_tell_that_there_is_no_steady_state() {
    let hopeless = ["r1 b 0 1k", "b1 0 b i='1m*(1+v(b)**2)'"];
    let why = refusal(&[&hopeless[..], &[".op"]].concat());
    assert!(why.contains("did not converge"), "{why}");
    let why = refusal(&[&hopeless[..], &["i1 0 a 1m", "c1 a 0 1u", ".op"]].concat());
    assert!(why.contains("no steady state: i1 drives 1 mA into v(a)"), "{why}");
}

#[test]
fn a_voltage_across_a_coil_has_no_steady_state() {
    let circuit = ["v1 a 0 dc 1 ac 1", "l1 a b 1m", "l2 b 0 2m"];
    let why = refusal(&[&circuit[..], &[".op"]].concat());
    let wanted = "no steady state: v1 holds 1 V across l1 and l2, where no resistance limits the current: the current \
                  would rise for ever. Put the resistance of the winding in series with the coil, or run .tran instead";
    assert!(why.contains(wanted), "{why}");
    let run = run(&[&circuit[..], &[".tran 10u 3m", ".ac dec 1 1 1k"]].concat());
    close(last(&run, 0, "i(l1)"), 1.0, 1e-4, "current after 3 ms");
    close(complex(&run, 1, "i(l1)")[0].1, -1.0 / (2.0 * PI * 3e-3), 1e-12, "admittance");
    assert_eq!(run.warnings.len(), 2, "{:?}", run.warnings);
}

#[test]
fn rounding_is_no_current() {
    // In binary, 0.1 + 0.2 - 0.3 is not zero.
    let run_3 = run(&["i1 0 a 0.1", "i2 0 a 0.2", "i3 a 0 0.3", "c1 a b 1p", "c2 a 0 1p", "v1 b 0 1", ".op"]);
    close(first(&run_3, "a"), 0.5, 1e-12, "three currents");
    // Neither is what is left of 1 A that goes round through the island.
    let bridge = ["i1 0 a 1", "r1 a b 0.1", "r2 b c 0.7", "i2 c 0 1", "c1 b 0 1p", "c2 b in 1p", "v1 in 0 1", ".op"];
    close(first(&run(&bridge), "b"), 0.5, 1e-9, "a current that passes");
    // Or of what g1 takes from one island and brings to another.
    let gains = ["c1 0 f 0.25f", "c2 a e 5f", "c3 f a 4f", "r1 f e 1k", "r2 b a 5k", "v1 c b -1", "v2 c d 0",
        "g1 b g g f 5m", "g2 b f g d 0.5m", ".op"];
    let run_4 = run(&gains);
    for (n, v) in [("a", 1.0), ("b", 1.0), ("d", 0.0), ("f", 0.0), ("g", 0.0)] {
        close(first(&run_4, n) + 1.0, v + 1.0, 1e-12, n);
    }
    let why = refusal(&["i1 0 a 1", "i2 a 0 0.999999999", "c1 a 0 1p", ".op"]);
    assert!(why.contains("i1 and i2 drive 1 nA into v(a)"), "{why}");
}

/// What feeds an island for ever does not depend on where its charge would be zero. That can
/// be at 5e14 V, where rounding makes more than 10 A out of a conductance of 1000 S.
#[test]
fn a_high_voltage_does_not_hide_what_feeds_an_island() {
    let high = ["v1 s 0 1", "c1 a s 1", "c2 a 0 1", "g1 b0 b1 a s 1", "r1 b1 b0 1m", "g3 0 b1 b1 b0 1",
        "f1 b1 0 v1 1", "c3 b0 0 1f", ".op"];
    let small = ["v2 a2 a1 1e-4", "r1 a1 a0 2.2e12", "r2 a3 a2 2.2e-2", "g2 a0 c1 a2 a0 4.7e-5", "c1 a0 0 1p",
        "c2 c1 0 1p", ".op"];
    // How much b1 passes on depends on the operating point, so the islands count alone.
    let alone = ["v1 h 0 1e14", "c1 b0 h 1p", "i1 b0 b1 1m", "r1 b1 b0 1", "r2 b0 b2 1m", "g1 0 a b1 b0 1m",
        "c2 a 0 1p", "b1 0 b0 i='1m*tanh(v(m))'", "r3 m 0 1k", "c3 m 0 1p", ".op"];
    for (circuit, current) in [(&high[..], " 500.5005 uA "), (&small, " 4.7 nA "), (&alone, " 1 uA ")] {
        for cards in orders(circuit) {
            let why = refusal(&cards);
            assert!(why.contains("no steady state: ") && why.contains(current), "{why}");
        }
    }
}

/// What moves in one place drives currents through capacitances, and controlled sources bring
/// them into other islands.
#[test]
fn what_moves_feeds_other_islands() {
    // b rises by 500 V/s. So c2 drives 0.5 uA through r2, and g1 as much into a.
    let rising = ["i1 0 b 1u", "c1 b 0 1n", "r1 d b 1", "c2 b n 1n", "r2 n 0 1meg", "g1 0 a n 0 1u",
        "g2 0 a d b 1m", "c3 a 0 1n", "b1 0 b i='1u*tanh(v(m))'", "r3 m 0 1k", "c4 m 0 1p", ".tran 1u 10u"];
    for cards in orders(&rising) {
        let warnings = run(&cards).warnings;
        assert!(warnings[0].contains(" 1 uA ") && warnings[0].contains(" 500 nA "), "{warnings:?}");
    }
    // g1 takes 1 uA from c. It lifts a and b, flows through c1 and v1, and f1 brings it back.
    let circle = ["v1 s 0 1", "i1 b a 1", "r1 b a 1", "c1 b s 1", "g1 c a a b 1u", "f1 0 c v1 1", "c2 c h 1",
        "r2 h 0 1", ".tran 1p 2p"];
    for cards in orders(&circle) {
        let run = run(&cards);
        assert!(["c", "h"].iter().all(|node| signal(&run, 0, node)[0].abs() < 1e-12), "nothing is left for c2");
    }
}

/// g1 brings 1 A into a for each ampere that goes from b to d, wherever b1 takes it from. So
/// the charge of a depends on the way there.
#[test]
fn charges_that_depend_on_the_way_there_are_refused() {
    let circuit = ["v1 x 0 1", "c1 b x 1p", "r1 b d 1k", "c2 d 0 1p", "g1 0 a d b 1m", "c3 a 0 1p",
        "b1 0 b i='1u*tanh(v(m))'", "r2 m 0 1k", "c4 m 0 1p", ".op"];
    for cards in orders(&circuit) {
        let why = refusal(&cards);
        assert!(why.contains("in proportions that change with the operating point"), "{why}");
        assert!(["v(a)", "v(b)", "v(d)"].iter().all(|v| why.contains(v)), "{why}");
    }
}

/// An expression that only decides has no slope. All the same it adds something that is not
/// among the sources.
#[test]
fn what_an_expression_decides_counts_too() {
    let island = ["v1 x 0 1", "b1 0 a i='v(x)>0.5 ? 1m : 0'", "r1 a b 1k", "g1 0 a b a 1m", "c1 a 0 1p", ".op"];
    let ring = ["v1 x 0 1", "b1 a 0 v='v(x)>0.5 ? 1 : 0'", "e1 b a x 0 0.5", "l1 b 0 1u", ".op"];
    for (circuit, amount) in [(&island[..], " 1 mA "), (&ring, " 1.5 V ")] {
        for cards in orders(circuit) {
            let why = refusal(&cards);
            assert!(why.contains("no steady state: ") && why.contains(amount), "{why}");
        }
    }
}

/// Nobody knows the charge of a capacitance given by an expression. That is no matter where a
/// current decides, and it does so also through a resistor given by an expression.
#[test]
fn an_unknown_charge_counts_only_where_a_charge_decides() {
    let capacitor = "c1 b 0 c='1p*(1+v(b))'";
    for feeds in ["r1 x b r='1k*(1+v(b)**2)'", "r1 x b r='v(x)>0.5 ? 100 : 1g'", "g1 0 b x b 1m"] {
        for cards in orders(&["v1 x 0 1", feeds, capacitor, "c2 x d 1p", "c3 d 0 3p", ".op"]) {
            let run = run(&cards);
            close(first(&run, "b"), 1.0, 1e-9, feeds);
            close(first(&run, "d"), 0.25, 1e-12, feeds);
        }
    }
    // This current does not depend on the voltage that it leads to.
    let why = refusal(&["v1 x 0 0", "g1 0 b x 0 1m", capacitor, ".op"]);
    assert!(why.contains("reaches v(b)") && why.contains("the capacitance of c1 does not tell the charge"), "{why}");
}

// Nothing decides.

#[test]
fn what_nothing_links_with_ground_is_at_zero() {
    let transformer = ["v1 a 0 ac 1 sin(0 1 1meg)", "r1 a p 10", "l1 p 0 1u", "l2 b c 1u", "k1 l1 l2 0.9", "r2 b c 100"];
    let analyses = [".op", ".tran 10n 2u", ".ac dec 1 1k 1meg"];
    let floating = run(&[&transformer[..], &analyses].concat());
    let note = "nothing links v(b) with ground, neither a conductor nor a capacitance, so its level means nothing. It is \
                taken as 0 V. To choose otherwise, connect another node of the same part with ground";
    assert_eq!(notes(&floating), [note]);
    assert!(floating.warnings.is_empty(), "{:?}", floating.warnings);
    // The secondary works as if it were connected there.
    let connected = run(&[&transformer[..], &["r3 b 0 1"], &analyses].concat());
    assert!(notes(&connected).is_empty());
    for (plot, tolerance) in [(1, 1e-9), (2, 1e-9)] {
        let (all, other) = (signal(&floating, plot, "c"), signal(&connected, plot, "c"));
        assert_eq!(all.len(), other.len());
        let most = other.iter().fold(0.0, |m: f64, v| m.max(v.abs()));
        assert!(most > 0.1);
        all.iter().zip(other).for_each(|(a, b)| assert!((a - b).abs() < tolerance * most, "{a} and {b}"));
        assert!(signal(&floating, plot, "b").iter().all(|v| v.abs() < 1e-12));
    }
    // The node that the netlist names first counts.
    let turned = run(&["r2 c b 100", "l2 b c 1u", "v1 a 0 1", "r1 a 0 1", ".op"]);
    assert!(notes(&turned)[0].starts_with("nothing links v(c) with ground"), "{:?}", notes(&turned));
}

/// Its author has forgotten ground, or a part of a circuit was taken for the whole. Only
/// warnings reach those who do not read notes, such as programs that use the library.
#[test]
fn a_circuit_without_ground_gives_a_warning() {
    let bridge = run(&["v1 a b 3", "r1 a c 1k", "r2 c b 2k", ".op", ".tran 1n 10n"]);
    let warning = "v(a) is taken as 0 V, because nothing links this circuit with ground, neither a conductor nor a \
                   capacitance. Connect the node to which all voltages refer with ground";
    assert_eq!((bridge.warnings.clone(), notes(&bridge).len()), (vec![warning.to_string()], 0));
    close(first(&bridge, "c"), -1.0, 1e-12, "c");
    let parts = run(&["v1 a b 3", "r1 a b 1k", "v2 c d 1", "r2 c d 1k", ".op"]);
    assert!(parts.warnings[0].starts_with("v(a) and v(c) are taken as 0 V, because"), "{:?}", parts.warnings);
    // Where one part has ground, another one need not.
    let isolated = run(&["v1 a b 3", "r1 a b 1k", "v2 c 0 1", "r2 c 0 1k", ".op"]);
    assert_eq!((isolated.warnings.len(), notes(&isolated).len()), (0, 1));
}

#[test]
fn a_current_that_cannot_return_is_an_error_in_every_analysis() {
    let circuit = ["i1 0 b dc 0 ac 1 pulse(0 1m 1u 1n 1n 1u 1)", "r1 b c 1k", "r2 c d 1k"];
    for analysis in [".op", ".dc i1 0 1m 1m", ".ac dec 1 1 1k", ".tran 1u 10u", ".tran 1u 10u uic", ".noise v(c,d) i1 dec 1 1 1k"] {
        let why = refusal(&[&circuit[..], &[analysis]].concat());
        let wanted = "i1 feeds v(b), v(c) and v(d), and nothing links them with ground, neither a conductor nor a \
                      capacitance: the current cannot return. Connect one of them with ground, through a resistor for example";
        assert!(why.contains(wanted), "{analysis}: {why}");
    }
    // One that is zero is no error, but a sweep may switch it on.
    let circuit = ["i1 0 b 0", "r1 b c 1k"];
    close(first(&run(&[&circuit[..], &["v1 a 0 0", ".dc v1 1 2 1"]].concat()), "c") + 1.0, 1.0, 1e-15, "at rest");
    let why = refusal(&[&circuit[..], &[".dc i1 0 1m 1m"]].concat());
    assert!(why.contains("i1 feeds v(b), and nothing links it with ground"), "{why}");
}

/// The message names all that floats and nothing else, and who feeds it.
#[test]
fn a_controlled_current_that_cannot_return_is_named_with_all_that_floats() {
    let floats = |cards: &[&str], beginning: &str| {
        let why = refusal(&[cards, &[".op"]].concat());
        assert!(why.contains(beginning) && why.contains("the current cannot return"), "{cards:?}: {why}");
    };
    floats(&["v1 a 0 1", "g1 0 b a 0 1m", "r1 b c 1k", "c1 c d 1p"], "g1 feeds v(b), v(c) and v(d), and nothing");
    floats(&["v1 a 0 1", "r1 a 0 1k", "c1 a c 1p", "c2 c 0 1p", "f1 0 b v1 1"], "f1 feeds v(b), and nothing");
    // The current inside is none that comes in.
    let inside = ["v1 a 0 1", "g1 b c a 0 1", "g2 0 b a 0 2", "c1 b c 1p"];
    floats(&inside, ": g2 feeds v(b) and v(c), and nothing");
    // This one comes from a node whose voltage a charge decides about.
    floats(&["g1 b a a 0 1", "c1 a 0 1"], "g1 feeds v(b), and nothing");
    // There are capacitances here, but they cancel.
    let why = refusal(&["g1 b a a 0 1", "c1 a 0 1p", "c2 b 0 1p", "c3 b 0 -1p", ".op"]);
    assert!(why.contains("v(b): whatever would decide about it cancels"), "{why}");
}

/// Perhaps a connection is missing there.
#[test]
fn a_device_that_depends_on_a_node_that_nothing_holds_gives_a_warning() {
    let run = run(&["v1 in 0 1", "r1 in out 1k", "r2 out 0 1k", "e1 x 0 g 0 10", "r3 x 0 1k", "r4 g h 1k", ".op"]);
    assert!(notes(&run).is_empty());
    assert_eq!(
        run.warnings,
        ["nothing links v(g) with ground, neither a conductor nor a capacitance, but e1 depends on its voltage. It is \
          taken as 0 V. If no connection is missing, put a resistor to ground there"]
    );
    // An amplifier that sees only a difference does not depend on the level.
    let difference = design(&["e1 x 0 g h 10", "r3 x 0 1k", "r4 g h 1k", ".op"]).run().unwrap();
    assert!(difference.warnings.is_empty() && notes(&difference).len() == 1);
}

#[test]
fn sources_that_contradict_one_another_are_named() {
    let ring = |cards: &[&str]| refusal(&[cards, &["r1 a 0 1", ".op"]].concat());
    let why = ring(&["v1 a 0 1", "v2 a 0 1"]);
    assert!(why.contains("v1 and v2 are in parallel, and nothing says how they share the current"), "{why}");
    let why = ring(&["v1 a 0 1", "v2 b a 1", "e1 b 0 a 0 2"]);
    assert!(why.contains("v1, v2 and e1 form a ring, and nothing says what current flows round it"), "{why}");
    assert!(why.ends_with("Put a resistance in series with one of them"), "{why}");
    let why = ring(&["v1 a 0 1", "v2 b b 0"]);
    assert!(why.contains("v2 has both ends at the same node"), "{why}");
    // Without an operating point it is no better.
    let why = refusal(&["v1 a 0 1", "v2 a 0 1", "r1 a 0 1", ".tran 1n 10n uic"]);
    assert!(why.contains("v1 and v2 are in parallel, and nothing says how they share the current"), "{why}");
    let why = refusal(&["i1 0 a 1m", "i2 a 0 1m", ".op"]);
    assert!(why.contains("i1 and i2 feed v(a), and nothing links it with ground"), "{why}");
}

// How to choose otherwise.

#[test]
fn an_initial_condition_replaces_the_law() {
    let circuit = ["v1 a 0 pwl(0 2 1u 2 2u 6)", "c1 a b 1p", "c2 b 0 3p"];
    let run_1 = run(&[&circuit[..], &[".ic v(b)=1", ".tran 0.1u 100u"]].concat());
    assert_eq!(first(&run_1, "b"), 1.0);
    // The charge that follows from it stays: 1 V and a quarter of 4 V more.
    close(last(&run_1, 0, "b"), 2.0, 1e-9, "after the step");
    // It holds for the start of a transient analysis only, and elsewhere the law does.
    let both = run(&[&circuit[..], &[".ic v(b)=1", ".op", ".tran 0.1u 100u"]].concat());
    close(first(&both, "b"), 0.5, 1e-15, "operating point");
}

/// Two messages recommend it: where nobody knows the charge, and where the way decides.
/// What a controlled source feeds is looked at once more after the solution has been found.
/// Meanwhile the nodes with initial conditions must stay where they are.
#[test]
fn an_initial_condition_holds_beside_an_island_that_a_source_feeds() {
    let discharge = ["r1 c 0 1k", "c1 c 0 1u", ".ic v(c)=1"];
    let integrator = |input: &str| [format!("v1 in 0 dc {input}"), "g1 x 0 in 0 -1m".into(), "c2 x 0 1n".into()];
    for (input, end) in [("0", 0.0), ("1m", 1.0)] {
        let own = integrator(input);
        let own: Vec<&str> = own.iter().map(|c| c.as_str()).collect();
        let run = run(&[&discharge[..], &own, &[".tran 10u 1m"]].concat());
        close(first(&run, "c"), 1.0, 1e-9, input);
        close(last(&run, 0, "c"), (-1f64).exp(), 1e-4, input);
        assert!((last(&run, 0, "x") - end).abs() < 1e-4, "{input}: {}", last(&run, 0, "x"));
    }
    // What holds the voltage of c flows on into a, and it is not among the sources.
    let fed = run(&[&discharge[..], &["g1 0 a c 0 1m", "c2 a 0 1u", ".tran 10u 1m"]].concat());
    assert!(fed.warnings[0].contains("g1 drives 1 mA into v(a)"), "{:?}", fed.warnings);
    assert!(first(&fed, "a").abs() < 1e-9, "{}", first(&fed, "a"));
    close(last(&fed, 0, "a"), 1.0 - (-1f64).exp(), 1e-4, "what c has lost");
    // One of two integrators starts from a given level, and the other one does not.
    let run = run(&[
        "v1 in 0 dc 1m", "g1 x 0 in 0 -1m", "c2 x 0 1n", "g2 y 0 x 0 -1u", "c3 y 0 1n",
        ".ic v(y)=2", ".tran 10u 1m",
    ]);
    assert!(first(&run, "x").abs() < 1e-9, "{}", first(&run, "x"));
    close(first(&run, "y"), 2.0, 1e-9, "given");
    close(last(&run, 0, "x"), 1.0, 1e-4, "first");
    close(last(&run, 0, "y"), 2.5, 1e-4, "second");
}

#[test]
fn an_initial_condition_helps_where_there_is_no_law() {
    let start = |circuit: &[&str], given: &str| {
        assert!(refusal(&[circuit, &[".op"]].concat()).contains("or start .tran from .ic"));
        run(&[circuit, &[given, ".tran 10n 5u"]].concat())
    };
    let run_1 = start(&["v1 a 0 pwl(0 1 1u 1 2u 2)", "c1 a b c='1p*(1+v(a,b)*v(a,b))'", "c2 b 0 1p"], ".ic v(b)=0.25");
    assert_eq!(first(&run_1, "b"), 0.25);
    // Volts and picocoulombs.
    let charge = |a: f64, b: f64| b - (a - b) - (a - b).powi(3) / 3.0;
    close(charge(2.0, last(&run_1, 0, "b")), charge(1.0, 0.25), 1e-4, "charge");
    let islands = ["c1 x 0 1p", "c2 y 0 2p", "c3 x y 1p", "b1 0 x i='1u*(v(x)-v(y)-1)**3'", "b2 0 y i='2u*tanh(v(x)-v(y)-1)'"];
    let run_2 = start(&islands, ".ic v(x)=0.5");
    for (node, level) in [("x", 0.5), ("y", -0.5)] {
        signal(&run_2, 0, node).iter().for_each(|v| close(*v, level, 1e-6, node));
    }
}

/// What a source has brought to a node that is held does not count: nobody knows where it
/// went.
#[test]
fn charge_that_came_to_a_given_level_does_not_count() {
    let circuit = ["v1 in 0 1", "c1 in p 1p", "r1 p q 1meg", "vs q 0 0", "f1 0 x vs 1", "c2 x 0 2p", ".tran 10n 1u"];
    close(first(&run(&circuit), "x"), 0.5, 1e-12, "after a slow rise");
    let given = run(&[&circuit[..], &[".ic v(p)=0"]].concat());
    signal(&given, 0, "x").iter().for_each(|v| assert!(v.abs() < 1e-12, "{v}"));
}

#[test]
fn a_guess_does_not_decide() {
    for guess in [".nodeset v(b)=1.7", ".nodeset v(b)=-1000", ".nodeset v(a)=3 v(b)=3"] {
        let run = run(&["v1 a 0 2", "c1 a b 1p", "c2 b 0 3p", guess, ".op"]);
        close(first(&run, "b"), 0.5, 1e-12, guess);
    }
}

#[test]
fn a_path_to_ground_for_every_node_leaves_nothing_open() {
    let run = run(&["v1 a 0 2", "c1 a b 1p", "c2 b 0 3p", ".option rshunt=1e12", ".op"]);
    close(first(&run, "b") + 1.0, 1.0, 1e-9, "discharged");
    assert!(notes(&run).is_empty());
}

#[test]
fn without_an_operating_point_there_is_nothing_to_decide() {
    let run = run(&["v1 a 0 2", "c1 a b 1p", "c2 b 0 3p", ".tran 1n 10n uic"]);
    assert!(notes(&run).is_empty() && run.warnings.is_empty(), "{:?}", run.warnings);
    close(last(&run, 0, "b"), 0.5, 1e-12, "the source rises in no time");
}

// What the user is told.

#[test]
fn there_is_one_note_of_each_kind_for_all_analyses() {
    let mut cards = vec!["v1 a 0 dc 2 ac 1".to_string(), "r1 a w 1".into(), "l1 w 0 1u".into(), "l2 w 0 1u".into()];
    for k in 1..=11 {
        cards.extend([format!("c{k} a b{k} 1p"), format!("d{k} b{k} 0 1p").replace('d', "cd")]);
    }
    cards.push("rb b10 b11 1k".into());
    cards.extend([".op", ".dc temp 0 80 40", ".ac dec 1 1k 1meg", ".tran 1n 10n", ".noise v(b1) v1 dec 1 1k 1meg"].map(String::from));
    let run = run(&cards.iter().map(String::as_str).collect::<Vec<_>>());
    let notes = notes(&run);
    assert_eq!(notes.len(), 2, "{notes:?}");
    let islands = "no direct current reaches v(b1), v(b2), v(b3), v(b4), v(b5), v(b6), v(b7), v(b8) and 2 more, so the \
                   charge decides about the voltages. It is taken to be zero, as after a slow rise of all sources from \
                   zero. To choose otherwise, start .tran from .ic, or connect each node with ground through a resistor";
    assert_eq!(notes[0], islands);
    assert!(notes[1].starts_with("no resistance limits the direct current through l1 and l2, so the flux decides"));
    assert!(run.warnings.is_empty(), "{:?}", run.warnings);
}

/// A mistyped name of a net leaves a gate alone, or one end of a capacitor. Those who read
/// no notes, as with `--quiet` or from Python, have to hear of it, too.
#[test]
fn a_connection_that_may_be_missing_is_a_warning() {
    let said = |more: &[&str]| {
        let stage = ["v1 vdd 0 1.8", "r1 vdd mid 10k", "r2 mid 0 10k", "r3 vdd out 10k", TRANSISTORS[0], ".op"];
        let run = run(&[&stage, more].concat());
        (notes(&run), run.warnings)
    };
    let nothing: Vec<String> = Vec::new();
    assert_eq!(said(&["m1 out mid 0 0 n4 w=1u l=1u", "c1 mid 0 1p"]), (nothing.clone(), nothing.clone()));
    for (cards, node) in [
        (&["m1 out mdi 0 0 n4 w=1u l=1u"][..], "v(mdi)"),
        (&["m1 out mdi 0 0 n4 w=1u l=1u", "m2 out mdi 0 0 n4 w=3u l=1u"], "v(mdi)"),
        (&["c1 mid gn 1p"], "v(gn)"),
        (&["c1 mid gn 1p", "m1 out mdi 0 0 n4 w=1u l=1u"], "v(gn) and v(mdi)"),
    ] {
        let (notes, warnings) = said(cards);
        assert_eq!((notes.len(), warnings.len()), (0, 1), "{notes:?} {warnings:?}");
        let start = format!("no direct current reaches {node}, and nothing but gates or a single terminal is connected there");
        assert!(warnings[0].starts_with(&start), "{}", warnings[0]);
    }
    // Who couples a gate with something means it to float.
    let (notes, warnings) = said(&["m1 out f 0 0 n4 w=1u l=1u", "c1 mid f 1f"]);
    assert_eq!((notes.len(), warnings), (1, nothing));
}

/// Nothing in this netlist fixes the output of the integrator. It rests at 5 MV because a source of 5 V, had
/// it risen slowly from zero, would have sent 5 uC through a coupling capacitor and `g1` would have
/// passed that on. Who reads no notes has to hear of it, too.
#[test]
fn a_level_that_rests_on_charge_passed_on_is_a_warning() {
    let input = ["v1 in 0 dc 5 ac 1", "cc in m 1u", "rm m 0 1meg"];
    let integrator = ["g1 0 out m 0 1m", "c1 out 0 1n"];
    let said = |more: &[&[&str]]| {
        let run = run(&[&input[..], &more.concat()].concat());
        assert!(notes(&run).is_empty(), "{:?}", notes(&run));
        run.warnings
    };
    let warning = "no direct current fixes the level v(out) = 5 MV. It follows from the charge that g1 would pass on in a \
                   slow rise of all sources from zero, and any other start gives another. To choose, start .tran from .ic, \
                   or connect the node with ground through a resistor";
    assert_eq!(said(&[&integrator, &[".op"]]), [warning]);
    // There is one for all analyses, which says from where to where a sweep has taken the level.
    let analyses = [".op", ".dc v1 -1 4 1", ".ac dec 1 1k 10k", ".tran 1u 10u"];
    assert_eq!(said(&[&integrator, &analyses]), [warning.replace("= 5 MV", "= -1 MV to 5 MV")]);
    // Two islands behind one another, and a coil at a voltage that follows the charge.
    let two = said(&[&integrator, &["g2 0 y m 0 2u", "c2 y 0 1n", "e1 e 0 m 0 1", "l1 e 0 1m", ".op"]]);
    assert_eq!(two.len(), 2, "{two:?}");
    let start = "no direct current fixes the levels v(out) = 5 MV and v(y) = 10 kV. They follow from the charge that g1 and g2 would";
    assert!(two[0].starts_with(start) && two[0].contains("connect each node with ground"), "{}", two[0]);
    let start = "no direct voltage fixes the current i(l1) = 5 kA. It follows from the flux that e1 would pass on";
    assert!(two[1].starts_with(start) && two[1].ends_with("To choose, put the resistance of the winding in series"), "{}", two[1]);
    // Both ways to choose end the matter.
    let none: [String; 0] = [];
    assert_eq!(said(&[&integrator, &[".ic v(out)=1", ".tran 1u 10u"]]), none);
    assert_eq!(said(&[&integrator, &["r1 out 0 1meg", ".op"]]), none);
}

/// Where the DC equations decide everything, there is nothing to tell.
#[test]
fn circuits_with_nothing_open_give_no_notes() {
    let circuits: [&[&str]; 5] = [
        &["v1 a 0 2", "r1 a b 1k", "c1 b 0 1p", "l1 b c 1u", "r2 c 0 1k"],
        // An amplifier holds the input of its feedback capacitor.
        &["v1 a 0 1", "r1 a m 1k", "e1 o 0 0 m 1e5", "c1 m o 1p", "r2 m o 1k"],
        &["v1 a 0 1", "r1 a m 1k", "e1 o 0 0 m 1e5", "c1 m o 1p"],
        &["v1 a 0 2", "c1 a b 1p", "d1 b 0 d", ".model d d is=1f cjo=1p"],
        &["v1 a 0 2", "c1 a b 1p", "s1 b 0 a 0 s", ".model s sw vt=1 ron=1 roff=1e12"],
    ];
    for circuit in circuits {
        let run = run(&[circuit, &[".op"]].concat());
        assert!(notes(&run).is_empty() && run.warnings.is_empty(), "{circuit:?}: {:?} {:?}", notes(&run), run.warnings);
    }
}

// What must not matter.

/// In one part of a circuit there may be nothing but rounding, next to what is large in
/// another.
#[test]
fn parts_of_different_size_do_not_disturb_one_another() {
    let first_deck = [
        "c1a n1a n2a 3e-15", "c2a n8a n6a 1e-15", "c3b n4b 0 2.5e-16", "r4a n6a n5a 5000", "c4b n6b n1b 1e-15",
        "r5b n2b n4b 5000", "r6b n7b n6b 1000", "v7b n4b n6b 0", "v8b n5b n6b 5", "r5a n4a n6a 1000",
        "r6a 0 n4a 3000", "r7a n5a n4a 250", "r8a n2a n3a 5000", "r9a n7a n1a 7000", "l10b 0 n7b 1e-9",
        "l11b n6b n1b 2.5e-10", "l12b n6b n3b 5e-10", "v10a n3a n8a 2", "r9c n1c n6c 7",
        "e13b n2b n3b n5b n1b 2", "g14b n4b 0 n7b n6b 0.003", "v11a n3a n5a 3", "f15b n3b n1b v7b 2",
        "v12a n7a n8a 0", "l12c 0 n6c 2", "l13c n1c n5c 7", "l14c 0 n6c 0.25", "l8d n1d 0 1e-6",
        "e9d n1d 0 n3d n1d 0.5",
    ];
    // Here it takes two steps to the solution.
    let second_deck = [
        "r5a n3a n1a 7", "c1b n4b 0 2e-15", "r6c n3c n8c 0.5", "r7c n8c n6c 0.25", "r9c n7c n1c 7", "i6a n1a n2a -1",
        "i6d n1d 0 0.0005", "r11c n2c 0 3", "i13c n2c 0 2", "l14c n2c n8c 4.76837158203125e-07",
        "l15c n1c n5c 2.38418579101562e-07", "l8a n3a n2a 6.67572021484375e-09", "l16c n5c n2c 3.814697265625e-06",
        "l7d n2d n1d 5e-09", "l9a n3a n2a 3.814697265625e-09", "l10a n1a 0 1.9073486328125e-09",
        "l17c n7c 0 2.86102294921875e-06", "k11a l10a l8a -0.5", "k12a l9a l8a 0.25", "l8d n2d n1d 5e-09",
        "g5b 0 n4b n1b 0 0.003", "l9d 0 n1d 2.5e-10",
    ];
    for cards in [&first_deck[..], &second_deck] {
        let together = run(&[cards, &[".op"]].concat());
        for part in ["a", "b", "c", "d"] {
            // The last letter of a name tells the part.
            let own = cards.iter().copied().filter(|c| c.split(' ').next().is_some_and(|name| name.ends_with(part)));
            let alone = run(&own.chain([".op"]).collect::<Vec<_>>());
            for signal in &alone.plots[0].info.signals {
                let (a, b) = (first(&together, &signal.name), first(&alone, &signal.name));
                assert!((a - b).abs() <= 1e-9 * b.abs() + 1e-12, "{}: {a:e} instead of {b:e}", signal.name);
            }
        }
    }
}

fn bits(run: &Run) -> Vec<u64> {
    run.plots.iter().flat_map(|p| p.columns.iter().flatten().map(|v| v.to_bits())).collect()
}

/// An array of floating gates, large enough that several threads share the work.
fn array(threads: usize) -> Run {
    let mut cards: Vec<String> = TRANSISTORS.iter().map(|m| m.to_string()).collect();
    cards.extend(["v1 vdd 0 1.8", "v2 in 0 dc 1 ac 1 pulse(1 1.5 1n 1n 1n 5n 20n)"].map(String::from));
    cards.push(format!(".option threads={threads}"));
    for k in 0..300 {
        cards.push(format!("r{k} vdd d{k} {}k", 10 + k % 7));
        cards.push(format!("m{k} d{k} f{k} 0 0 n{} w={}u l=0.2u", 3 + k % 2, 1 + k % 5));
        cards.push(format!("c{k} in f{k} {}f", 2 + k % 3));
        cards.push(format!("cc{k} f{k} d{} 1f", (k + 1) % 300));
    }
    cards.extend([".op", ".ac dec 1 1k 1g", ".tran 0.1n 3n"].map(String::from));
    run(&cards.iter().map(String::as_str).collect::<Vec<_>>())
}

#[test]
fn threads_change_no_bit() {
    let one = array(1);
    let f = first(&one, "f7");
    assert!(f > 0.1 && f < 1.0, "{f}");
    assert_eq!(bits(&one), bits(&array(4)));
}

#[test]
fn the_order_of_the_cards_does_not_matter() {
    let cards = ["v1 in 0 1", "c1 in x 3p", "c2 x s 1p", "vs s 0 0", "f1 y 0 vs 5", "r1 x y 1k", "c3 y z 2p", "r2 z w 1meg",
        "c4 w 0 1p", "l1 in q 1u", "l2 q in 3u", "i1 q 0 4m", "k1 l1 l2 0.5"];
    let all = |order: &[&str]| run(&[order, &[".op"]].concat());
    let wanted = all(&cards);
    let values = |run: &Run| ["x", "y", "z", "w", "i(l1)", "i(l2)"].map(|s| first(run, s));
    let mut order = cards;
    for k in 0..40 {
        // Each card moves on by another distance.
        order.rotate_left(k % 5);
        order[..7 + k % 6].reverse();
        for (got, wanted) in values(&all(&order)).iter().zip(values(&wanted)) {
            close(*got, wanted, 1e-12, &format!("{order:?}"));
        }
    }
}

// A transient analysis goes on from there.

/// With all sources at rest, nothing moves, and after they have moved and come back,
/// everything is where it was.
#[test]
fn charges_and_fluxes_stay() {
    let circuits: [(&[&str], &[&str]); 4] = [
        (&["c1 in b 1p", "c2 b 0 3p", "r1 b c 1k", "c3 c 0 2p"], &["b", "c"]),
        (&["c1 in b 1p", "c2 b 0 q='3p*(v(b)+v(b)**3)'", "r1 b c 1k", "c3 c in 2p"], &["b", "c"]),
        (&["r1 in a 50", "l1 a 0 1u", "l2 a 0 3u", "k1 l1 l2 0.3"], &["a", "i(l1)", "i(l2)"]),
        (&["l1 a 0 1u", "v1 a 0 0", "l2 b c 4u", "k1 l1 l2 0.8", "r1 b c 75", "r2 in b 1k", "c1 c 0 1p"], &["b", "i(l1)"]),
    ];
    for (cards, signals) in circuits {
        let still = run(&[cards, &["vin in 0 1.5", ".tran 1n 1u"]].concat());
        for s in signals {
            let all = signal(&still, 0, s);
            assert!(all.len() > 50);
            // Where a charge is no straight line, Newton's method leaves more than rounding.
            let tolerance = if cards.iter().any(|c| c.contains("q=")) { 1e-9 } else { 1e-12 };
            // The last digit of 25 mA in 1 uH, lost in a step of 1 ns, is 3.5e-15 V.
            let most = tolerance * all[0].abs().max(1e-2);
            all.iter().for_each(|v| assert!((v - all[0]).abs() < most, "{cards:?}: {s} goes from {} to {v}", all[0]));
        }
        let swing = "vin in 0 pwl(0 1.5 10n 1.5 20n -1 25n 3 100n 0 130n 1.5)";
        let back = run(&[cards, &[swing, ".tran 0.1n 5u"]].concat());
        for s in signals {
            let (start, end) = (first(&back, s), last(&back, 0, s));
            assert!((end - start).abs() < 1e-9 * start.abs().max(1e-3), "{cards:?}: {s} goes from {start} to {end}");
        }
    }
}

/// The sums themselves at every point of a long run.
#[test]
fn charge_and_flux_do_not_drift() {
    let run = run(&[
        "vin in 0 sin(1 1 1meg)", "r1 in a 50", "l1 a 0 1u", "l2 a 0 3u", "k1 l1 l2 0.3",
        "c1 in b 1p", "c2 b 0 3p", "r2 b c 10k", "c3 c 0 2p",
        "c4 in d 1p", "c5 d 0 q='3p*(v(d)+v(d)**3)'", "r3 d e 10k", "c6 e 0 2p",
        ".tran 1n 100u",
    ]);
    let [a, b, c, d, e, i1, i2] = ["in", "b", "c", "d", "e", "i(l1)", "i(l2)"].map(|s| signal(&run, 0, s));
    let (points, m) = (a.len(), 0.3 * 3f64.sqrt());
    assert!(points > 100_000);
    let (mut start, mut end) = (0.0, 0.0);
    for k in 0..points {
        let charge = (b[k] - a[k]) + 3.0 * b[k] + 2.0 * c[k];
        assert!(charge.abs() < 1e-12, "{charge} pC of up to 2 pC at point {k}");
        let flux = (1.0 - m) * i1[k] - (3.0 - m) * i2[k];
        assert!(flux.abs() < 1e-12 * 0.04, "{flux} uWb of up to 0.04 uWb at point {k}");
        // Where the equations are not linear, each point is as exact as the tolerance
        // demands, but what is missing is not lost.
        let charge = (d[k] - a[k]) + 3.0 * (d[k] + d[k].powi(3)) + 2.0 * e[k];
        assert!(charge.abs() < 1e-5, "{charge} pC of up to 2 pC at point {k}");
        if k < points / 10 {
            start += charge;
        } else if k >= points - points / 10 {
            end += charge;
        }
    }
    let drift = (end - start) / (points / 10) as f64;
    assert!(drift.abs() < 1e-8, "{drift} pC after 100 periods");
}

// Small signals and noise, against formulas.

type Complex = (f64, f64);

fn times(a: Complex, b: Complex) -> Complex {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}
fn plus(a: Complex, b: Complex) -> Complex {
    (a.0 + b.0, a.1 + b.1)
}
fn over(a: Complex, b: Complex) -> Complex {
    let size = b.0 * b.0 + b.1 * b.1;
    ((a.0 * b.0 + a.1 * b.1) / size, (a.1 * b.0 - a.0 * b.1) / size)
}
fn square(a: Complex) -> f64 {
    a.0 * a.0 + a.1 * a.1
}

/// With the Boltzmann constant of ngspice, which is older than the present one.
const FOUR_KT: f64 = 4.0 * 1.38064852e-23 * 300.15;
/// From a period of 32 years to microwaves.
const SWEEP: &str = "dec 3 1n 10g";

/// The gain from `v1` to an output and the noise there, with `wanted` for s = jω.
#[track_caller]
fn small_signals(cards: &[&str], output: &str, wanted: impl Fn(Complex) -> (Complex, f64)) {
    let (ac, noise) = (format!(".ac {SWEEP}"), format!(".noise v({output}) v1 {SWEEP}"));
    let run = run(&[cards, &[&ac, &noise]].concat());
    let frequencies = signal(&run, 1, "frequency");
    let nodes: Vec<Vec<Complex>> = output.split(',').map(|n| complex(&run, 0, n)).collect();
    assert_eq!((frequencies.len(), nodes[0].len()), (58, 58));
    for (k, &f) in frequencies.iter().enumerate() {
        let (gain, noise) = wanted((0.0, 2.0 * PI * f));
        let got = nodes[1..].iter().fold(nodes[0][k], |v, n| plus(v, times((-1.0, 0.0), n[k])));
        let error = square(plus(got, times((-1.0, 0.0), gain))).sqrt();
        assert!(error < 1e-9 * square(gain).sqrt(), "{cards:?} at {f} Hz: {got:?} instead of {gain:?}");
        let got = signal(&run, 1, "onoise_spectrum")[k];
        close(got.powi(2), noise, 1e-8, &format!("noise of {cards:?} at {f} Hz"));
    }
}

#[test]
fn small_signals_of_a_capacitive_divider() {
    // The resistor inside the island is in series with c3.
    let cards = ["v1 a 0 ac 1", "c1 a b 1p", "c2 b 0 3p", "r1 b c 100k", "c3 c 0 4p"];
    small_signals(&cards, "b", |s| {
        let c = |farad: f64| times(s, (farad, 0.0));
        let branch = over(c(4e-12), plus((1.0, 0.0), times(c(4e-12), (1e5, 0.0))));
        let all = plus(c(1e-12), plus(c(3e-12), branch));
        // Its noise drives a current through c3 and through the others.
        let loop_impedance = plus((1e5, 0.0), plus(over((1.0, 0.0), c(4e-12)), over((1.0, 0.0), c(4e-12))));
        let part = over(over((1.0, 0.0), c(4e-12)), loop_impedance);
        (over(c(1e-12), all), FOUR_KT * 1e5 * square(part))
    });
}

#[test]
fn small_signals_of_a_transformer() {
    let (l1, l2, k, load) = (1e-6, 4e-6, 0.9, 50.0);
    let m = k * f64::sqrt(l1 * l2);
    // The source holds the voltage of the primary: what remains is the leakage.
    let wanted = |s: Complex| {
        let leakage = times(s, (l2 * (1.0 - k * k), 0.0));
        let gain = over((m / l1 * load, 0.0), plus((load, 0.0), leakage));
        (gain, FOUR_KT / load * square(over(times(leakage, (load, 0.0)), plus((load, 0.0), leakage))))
    };
    let primary = ["v1 a 0 ac 1", "l1 a 0 1u", "k1 l1 l2 0.9"];
    small_signals(&[&primary[..], &["l2 b 0 4u", "r1 b 0 50"]].concat(), "b", wanted);
    // Nothing links this one with ground.
    small_signals(&[&primary[..], &["l2 b c 4u", "r1 b c 50"]].concat(), "b,c", wanted);
}

// Rounding.

/// All cards in every order that a rotation makes, and in reverse.
fn orders<'a>(cards: &[&'a str]) -> Vec<Vec<&'a str>> {
    let turned = (0..cards.len()).map(|k| [&cards[k..], &cards[..k]].concat());
    let all: Vec<Vec<&str>> = turned.collect();
    let back = all.iter().map(|c| c.iter().rev().copied().collect());
    back.collect::<Vec<_>>().into_iter().chain(all.iter().cloned()).collect()
}

/// A law takes the place of one equation of an island, which then follows from the others
/// and gets what rounding leaves over in all of them: at 1 mOhm and 400 V 1e-10 A. If that
/// was the equation of `a`, it moved `a` by 6 mV behind 1 GOhm, and by 0.6 V behind a diode.
#[test]
fn a_weak_node_does_not_get_the_rounding_of_a_strong_one() {
    let strong = ["v1 b c 400", "r2 b d 1m", "r3 d c 1k", "c1 c 0 1n", "c2 a 0 1p"];
    for weak in ["r1 a b 1g", "r1 a b 100g", "d1 a b dx", "d1 b a dx"] {
        for cards in orders(&[&[weak][..], &strong].concat()) {
            let run = run(&[&cards[..], &[".model dx d(is=1e-9)", ".options reltol=1e-6", ".op"]].concat());
            // Charge: 1n (400 - v) = 1p v.
            close(first(&run, "b"), 400.0 / 1.001, 1e-9, weak);
            close(first(&run, "a"), first(&run, "b"), 1e-7, &format!("{cards:?}"));
        }
    }
}

/// A source of 1 pS links an island at 10 kV with one at 0 V. At 10 kV, 1 Ohm rounds currents
/// to 1e-12 A, and that would be 1 V at the input of the source. So rounding has to stay in the
/// island where it arises, although the other one has the better contact.
#[test]
fn an_island_at_a_high_voltage_does_not_move_another() {
    let cards = [
        "v1 l 0 1m", "c1 a l 1p", "r1 a a2 1m", "c2 a2 0 1p", "g1 b a a 0 1p",
        "v2 h 0 40k", "c3 b h 1p", "r2 b b2 1", "r3 b2 b3 1", "c4 b3 0 3p",
    ];
    for cards in orders(&cards) {
        let run = run(&[&cards[..], &[".op"]].concat());
        // The source carries no current, and the two islands have no charge together.
        assert!(first(&run, "a").abs() < 1e-9, "{cards:?}: {}", first(&run, "a"));
        close(first(&run, "b"), (40e3 + 1e-3) / 4.0, 1e-13, &format!("{cards:?}"));
    }
}

/// An amplifier makes volts of a microvolt behind 1 GOhm, and sends them back into the island
/// through a capacitor. If the law had the place of the equation behind 1 GOhm, each step of
/// the iteration took away a small part of what rounding does there, and that passed for a
/// solution: 1 V came out as -1.1 V in one order of the cards out of seven.
#[test]
fn an_amplifier_in_an_island_does_not_see_rounding() {
    let models = [
        ".model dx d(is=1)",
        ".model mx nmos level=49 version=3.2 tox=4n vth0=0.45 k1=0.5 k2=0 capmod=3 cgso=2e-10 cgdo=2e-10",
        ".op",
    ];
    // What joins the two sides: a wire, or devices whose conductance the netlist does not
    // tell. And a source that feeds the island, so that its nodes do not count alike.
    let joints = [&["r2 a b 1m"][..], &["d2 a b dx"], &["m2 a g b b mx w=100m l=0.35u", "v3 g b 1.8"], &["r2 a b 1m", "g1 0 a m b 1n"]];
    for (joint, resistor, volts, gain) in joints.into_iter().flat_map(|j| [(j, "1g", 1e-6, 1e6), (j, "1t", 1e-3, 1e3), (j, "1t", 1e-3, 1e6)]) {
        let (r1, v2, e1) = (format!("r1 b m {resistor}"), format!("v2 p a {volts}"), format!("e1 out 0 p m {gain}"));
        let amplifier = [&r1[..], "v1 in 0 1", "c1 in a 1p", "c2 out b 1p", "c3 m 0 10f", &v2, &e1];
        for cards in orders(&[&amplifier[..], joint].concat()) {
            let run = run(&[&cards[..], &models].concat());
            close(first(&run, "out"), volts * gain, 1e-6, &format!("{cards:?}"));
        }
    }
}

/// Small signals behind 1 TOhm beside 1 mOhm: that made 9 % at 1 mHz.
#[test]
fn a_weak_node_does_not_get_the_rounding_of_small_signals() {
    let cards = ["r1 a b 1t", "c2 a 0 1p", "v1 b c dc 0 ac 1", "r2 b d 1m", "r3 d c 1k", "c1 c 0 1n"];
    for cards in orders(&cards) {
        let run = run(&[&cards[..], &[".ac dec 1 1m 1k"]].concat());
        let frequencies = signal(&run, 0, "frequency");
        for (k, (a, b)) in complex(&run, 0, "a").into_iter().zip(complex(&run, 0, "b")).enumerate() {
            let w = 2.0 * PI * frequencies[k * frequencies.len() / complex(&run, 0, "a").len()];
            // The current through 1 TOhm and 1 pF comes back through 1 nF.
            let through = plus((1.0, 0.0), (0.0, w));
            let (load, other) = (over((0.0, w * 1e-12), through), (0.0, w * 1e-9));
            let wanted_b = over(other, plus(other, load));
            let wanted_a = over(wanted_b, through);
            for (got, wanted) in [(a, wanted_a), (b, wanted_b)] {
                let off = square(plus(got, (-wanted.0, -wanted.1))).sqrt();
                assert!(off <= 1e-9 * square(wanted).sqrt(), "{cards:?} at {w}: {got:?} instead of {wanted:?}");
            }
        }
    }
}

/// No current can flow here, so all nodes follow `v1`. But `g1` and 10 GOhm make 10,000 times
/// what `d` lacks of that. Without a second look at the equation that the law replaces, 24 %
/// were missing at 100 MHz.
#[test]
fn an_amplifier_in_an_island_does_not_see_rounding_of_small_signals() {
    let cards = ["c1 b s 10n", "c2 a s 7u", "v1 s 0 dc 1 ac 1", "r1 d c 10k", "g1 a e s d 1u", "r2 b c 100meg", "r3 e b 10g"];
    for cards in orders(&cards) {
        let run = run(&[&cards[..], &[".ac dec 1 1meg 100meg"]].concat());
        for node in ["a", "b", "c", "d", "e"] {
            for (re, im) in complex(&run, 0, node) {
                assert!((re - 1.0).abs() + im.abs() < 1e-6, "{cards:?}: {node} is {re} + {im}j");
            }
        }
    }
}

/// `h1` holds 1158 V across a coil for ever. Beside the currents that would flow then, that
/// passed for rounding, and the operating point had 7e14 A.
#[test]
fn a_voltage_across_a_coil_is_not_rounding() {
    let cards = ["v2 a1 0 1k", "r2 a1 a0 1k", "h1 a0 b0 v2 1", "l3 b0 a0 250p", "g1 0 a1 b0 0 -7.31", "c2 b0 0 1"];
    for cards in orders(&cards) {
        let why = refusal(&[&cards[..], &[".op"]].concat());
        assert!(why.contains("no steady state") || why.contains("did not converge"), "{why}");
    }
}

/// At 48 V, 1 mOhm rounds currents to 4e-12 A, and so the one of a coil never settles to
/// 1e-12 A. That is nothing to refuse a circuit of eight resistors and sources for.
#[test]
fn rounding_in_the_current_of_a_coil_is_no_reason_to_give_up() {
    let cards = ["r5 c2 c0 1m", "l3 a0 c1 10m", "v1 a2 a1 dc 48", "r4 c1 c0 1", "r1 a1 a0 1m", "i1 a1 a0 dc 1"];
    for ground in ["v9 a2 0 0", "r9 a2 0 1", "c9 a2 0 1u"] {
        for cards in orders(&[&[ground][..], &cards].concat()) {
            let run = run(&[&cards[..], &[".op"]].concat());
            for (node, wanted) in [("a1", -48.0), ("a0", -47.999), ("c1", -47.999), ("c2", -47.999)] {
                close(first(&run, node), wanted, 1e-9, &format!("{node} in {cards:?}"));
            }
            assert!(first(&run, "i(l3)").abs() < 1e-10, "{cards:?}");
        }
    }
}
