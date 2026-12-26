/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What a deck is run over: `.step` cards and lists of temperatures.

mod common;

use common::*;
use sumac_netlist::{Change, Loop, Over, Steps, Variant};

const RC: &str = ".param rx=1k n=4\nv1 a 0 dc 1 ac 1\nr1 a b {rx}\nc1 b 0 1p\nd1 b 0 dio\n.model dio d(is=1f)\n.op\n";

fn steps(cards: &str) -> Steps {
    try_steps(cards, &Variant::default()).unwrap_or_else(|e| panic!("{e}\n{cards}"))
}

fn try_steps(cards: &str, variant: &Variant) -> Result<Steps, sumac_netlist::Error> {
    parse(&format!("title\n{RC}{cards}\n")).unwrap_or_else(|e| panic!("{e}\n{cards}")).steps(variant)
}

/// The loops as text, `rx: 1 2 3`.
fn loops(steps: &Steps) -> Vec<String> {
    let one = |l: &Loop| format!("{}: {}", l.over, l.values.iter().map(|v| sumac_netlist::show(*v)).collect::<Vec<_>>().join(" "));
    steps.loops.iter().map(one).collect()
}

#[test]
fn every_form_and_its_values() {
    // LTspice may run the stop value even so. Whoever expects that has to be told.
    let unmet = [(".step v1 1 20 5", "16", "20"), (".step oct v1 1 20 1", "16", "20"), (".step v1 0 1 0.4", "0.8", "1")];
    for (card, last, stop) in unmet {
        let why = format!("test.cir:9: the last value is {last}: the steps do not meet {stop}, which is not run");
        assert_eq!(steps(card).warnings, [why], "{card}");
    }
    for (card, expected) in [
        // As in the help of LTspice.
        (".step v1 1 20 5", "v1: 1 6 11 16"),
        (".step oct v1 1 20 1", "v1: 1 2 4 8 16"),
        (".step param rx list 5 10 15", "rx: 5 10 15"),
        (".step d dio(is) 50 100 25", "dio(is): 50 75 100"),
        (".step temp -55 125 90", "temp: -55 35 125"),
        // The word for even steps, and lists of the other things.
        (".step lin param rx 1 2 0.5", "rx: 1 1.5 2"),
        (".step temp list -40 27 125", "temp: -40 27 125"),
        (".step v1 list 1, 2 , 5", "v1: 1 2 5"),
        (".step dio(is) list 1f 2f", "dio(is): 1e-15 2e-15"),
        (".step d dio (is) list 1f", "dio(is): 1e-15"),
        (".step dio (is) list 1f", "dio(is): 1e-15"),
        (".step dec param rx 1 1k 1", "rx: 1 10 100 1000"),
        (".step dec c1 1p 1u 1", "c1: 1e-12 1e-11 1e-10 1e-9 1e-8 1e-7 1e-6"),
        (".step r1 1k 3k 1k", "r1: 1000 2000 3000"),
        (".step r1[tc1] list 0 1m", "r1[tc1]: 0 0.001"),
        (".step @d1[area] list 1 2", "d1[area]: 1 2"),
        // Other names of the same thing.
        (".STEP PARAM RX LIST 1K 2MEG", "rx: 1000 2000000"),
        (".step r1[resistance] list 1", "r1: 1"),
        // Numbers may be expressions of the deck's parameters, and the swept one has its own value.
        (".step param rx {n} {n+2} 1", "rx: 4 5 6"),
        (".step param rx list {0.9*rx} {rx} '1.1*rx'", "rx: 900 1000 1100"),
        // Downwards, and a single value.
        (".step v1 3 1 -1", "v1: 3 2 1"),
        (".step v1 1 1 0", "v1: 1"),
        // A stop that the steps do not meet is not run.
        (".step v1 0 1 0.4", "v1: 0 0.4 0.8"),
        // As one works it out by hand: 0.1u + 2 * 0.1u in the arithmetic of the machine is not 0.3u.
        (".step param c 0.1u 0.3u 0.1u", "c: 1e-7 2e-7 3e-7"),
        (".step v1 -0.3 0.3 0.1", "v1: -0.3 -0.2 -0.1 0 0.1 0.2 0.3"),
        (".step param volt 100 100.001 .1m", "volt: 100 100.0001 100.0002 100.0003 100.0004 100.0005 100.0006 100.0007 100.0008 100.0009 100.001"),
        // `.temp` with several values.
        (".temp -40 27 125", "temp: -40 27 125"),
        (".temp 27, {n*10}", "temp: 27 40"),
    ] {
        let found = steps(card);
        assert_eq!(loops(&found), [expected], "{card}");
        assert_eq!(found.warnings.len(), unmet.iter().filter(|u| u.0 == card).count(), "{card}: {:?}", found.warnings);
    }
    let three = steps(".step dec param rx 1 10 3").loops.remove(0).values;
    assert_eq!(three, [1.0, 10f64.powf(1.0 / 3.0), 10f64.powf(2.0 / 3.0), 10.0]);
    // Nothing swept: one run.
    for card in ["", ".temp 85", ".option temp=85"] {
        assert_eq!((steps(card).loops, steps(card).count()), (vec![], 1), "{card}");
    }
}

/// The first card is the innermost loop, and the temperatures of `.temp` are the outermost one.
#[test]
fn several_cards_nest() {
    let s = steps(".temp 27 85\n.step param rx list 1 2 3\n.step v1 list 5 6\n.option threads=3");
    assert_eq!(loops(&s), ["rx: 1 2 3", "v1: 5 6", "temp: 27 85"]);
    assert_eq!((s.count(), s.threads), (12, 3));
    let at = |k| s.at(k).iter().map(|(over, v)| format!("{over}={v}")).collect::<Vec<_>>().join(" ");
    let first: Vec<String> = (0..7).map(at).collect();
    assert_eq!(
        first,
        [
            "rx=1 v1=5 temp=27", "rx=2 v1=5 temp=27", "rx=3 v1=5 temp=27", "rx=1 v1=6 temp=27", "rx=2 v1=6 temp=27", "rx=3 v1=6 temp=27",
            "rx=1 v1=5 temp=85"
        ]
    );
    assert_eq!(at(11), "rx=3 v1=6 temp=85");
    // Four deep, where LTspice ends at three.
    let deep = steps(".step param rx 1 10 1\n.step v1 1 10 1\n.step c1 1 10 1\n.step temp 1 100 1");
    assert_eq!(deep.count(), 100_000);
}

/// A value from outside wins, and its loop is left out, which is told.
#[test]
fn values_from_outside() {
    let cards = ".step param rx list 1 2 3\n.step r1[tc1] list 0 1m\n.temp 27 85";
    let told = |line: usize, what: &str| format!("test.cir:{line}: this card is left out: '{what}' has a value from outside");
    let with = |v: Variant| {
        let s = try_steps(cards, &v).unwrap();
        (loops(&s), s.warnings)
    };
    let v = Variant { params: vec![("RX".into(), 7.0)], ..Variant::default() };
    assert_eq!(with(v), (vec!["r1[tc1]: 0 0.001".into(), "temp: 27 85".into()], vec![told(9, "rx")]));
    let v = Variant { temp: Some(50.0), ..Variant::default() };
    assert_eq!(with(v), (vec!["rx: 1 2 3".into(), "r1[tc1]: 0 0.001".into()], vec![told(11, "temp")]));
    let v = Variant { changes: vec![Change { target: "R1[TC]".parse().unwrap(), value: 0.0 }], ..Variant::default() };
    assert_eq!(with(v), (vec!["rx: 1 2 3".into(), "temp: 27 85".into()], vec![told(10, "r1[tc1]")]));
}

/// A step is a run like any other: the circuit is that of a deck without the card and with the
/// value in its place. A deck that leaves something to sweep is not one run.
#[test]
fn the_circuit_of_a_step() {
    let deck = parse(&format!("title\n{RC}.step param rx list 1k 2k\n.step r1[tc1] list 0 1m\n.temp 27 85\n")).unwrap();
    let swept = deck.steps(&Variant::default()).unwrap();
    for k in 0..swept.count() {
        let mut v = Variant::default();
        let mut typed = RC.to_string();
        for (over, value) in swept.at(k) {
            match over {
                Over::Param(name) => {
                    v.params.push((name.clone(), value));
                    typed = typed.replace("rx=1k", &format!("rx={value}"));
                }
                Over::Temp => {
                    v.temp = Some(value);
                    typed += &format!(".temp {value}\n");
                }
                Over::Value(target) => {
                    v.changes.push(Change { target: target.clone(), value });
                    typed = typed.replace("b {rx}", &format!("b {{rx}} tc1={value}"));
                }
            }
        }
        let all = |c: sumac_circuit::Circuit| format!("{:?}", (c.devices, c.models, c.options, c.analyses, c.saves, c.warnings));
        assert_eq!(all(deck.elaborate(&v).unwrap()), all(circuit(&typed)), "step {k}");
    }
    let refused = |cards: &str, what: &str, line: usize| {
        let message = format!("test.cir:{line}: this card asks for one run for each value of '{what}': simulate() does them, run() does a single one");
        assert_eq!(error(&format!("{RC}{cards}")), message);
    };
    refused(".step param rx list 1 2", "rx", 9);
    refused(".step r1 1 2 1\n.step param rx list 1 2", "r1", 9);
    refused("\n.temp 1 2", "temp", 10);
}

/// As in LTspice the card alone makes a parameter. One that nothing uses changes nothing, and
/// that is told: it may be misspelt, or meant to ask for other random numbers each time.
#[test]
fn parameters_that_only_the_card_names() {
    let deck = "v1 a 0 1\nr1 a 0 {rl}\n.op\n.step param rl list 1k 2k";
    let r = |v: &Variant| device(&variant(deck, v).unwrap(), "r1").params.get("r");
    let given = |x: f64| Variant { params: vec![("rl".into(), x)], ..Variant::default() };
    assert_eq!((r(&given(1e3)), r(&given(2e3))), (Some(1e3), Some(2e3)));
    // Wherever a `.param` stands, it is the definition, and nothing is said about two of them.
    for both in [format!("{deck}\n.param rl=5"), format!(".param rl=5\n{deck}")] {
        assert_eq!(variant(&both, &given(1e3)).unwrap().warnings, [""; 0]);
    }

    let unused = |cards: &str, line: usize| {
        let c = variant(&format!("v1 a 0 1\nr1 a 0 {{rl}}\n.param rl=1\n{cards}"), &given(1.0));
        let mut v = given(1.0);
        v.params.push(("run".into(), 3.0));
        let c = c.or_else(|_| variant(&format!("v1 a 0 1\nr1 a 0 {{rl}}\n.param rl=1\n{cards}"), &v)).unwrap();
        let message = format!(
            "test.cir:{line}: nothing uses the parameter 'run', so it changes nothing; \
             for other random numbers in every step write '.option seed={{run}}'"
        );
        c.warnings.contains(&message)
    };
    assert!(unused(".step param run 1 10 1", 5));
    // A condition, an option and another parameter use it.
    assert!(!unused(".step param run 1 10 1\n.if (run==3)\nr2 a 0 1\n.endif", 5));
    assert!(!unused(".step param run 1 10 1\n.option seed={run}", 5));
    assert!(!unused(".step param run 1 10 1\n.param twice={2*run}\nr2 a 0 {twice}", 5));
    assert!(unused(".step param run 1 10 1\n.param twice={2*run}", 5));

    // With another seed in each step the random numbers differ.
    let deck = "v1 a 0 1\nr1 a 0 {agauss(1k, 100, 3)}\n.option seed={run}\n.step param run 1 100 1";
    let r = |run: f64| device(&variant(deck, &Variant { params: vec![("run".into(), run)], ..Variant::default() }).unwrap(), "r1").params.get("r").unwrap();
    assert_eq!(r(1.0), r(1.0));
    assert_ne!(r(1.0), r(2.0));
}

#[test]
fn mistakes() {
    let form = "the form is '.step [dec|oct] WHAT start stop step' or '.step WHAT list x1 x2 ...', where WHAT is 'param x', \
                'temp', a source, a resistor, 'm1[w]' or 'npn model(param)', and dec and oct take the number of points instead of a step";
    for (cards, expected) in [
        (".step", form),
        (".step param rx", form),
        (".step param rx list", form),
        (".step param rx 1 2", form),
        (".step param rx 1 2 3 4", form),
        (".step dec param rx list 1 2", form),
        (".step param rx 1 2 0", "steps of 0 do not lead from 1 to 2"),
        (".step param rx 1 2 -1", "steps of -1 do not lead from 1 to 2"),
        (".step param rx 1 1meg 1", "more than 100000 values from 1 to 1000000"),
        (".step dec param rx 0 10 1", "a sweep in decades starts above 0, not at 0"),
        (".step oct param rx 10 1 1", "a sweep in octaves goes up, not from 10 to 1"),
        (".step dec param rx 1 10 0", "the number of points cannot be 0"),
        (".step param rx list 1 warm", "unknown parameter 'warm'"),
        (".step temp list 27 -300", "-300 is below absolute zero"),
        // A bare name is a device.
        (".step rx 1 2 1", "there is no element 'rx': for the parameter write '.step param rx ...'"),
        (".step n 1 2 1", "there is no element 'n': for the parameter write '.step param n ...'"),
        (".step foo 1 2 1", "there is no element 'foo'"),
        (".step d1 1 2 1", "'d1' has no value of its own: name the parameter, as in 'd1[area]'"),
        // The words of other simulators.
        (".step r1:r 1 2 1", "a parameter of a device is written 'r1[r]', not 'r1:r'"),
        (".step data=corners", "'data=' on '.step' is not supported: write the values behind 'list'"),
        (".step param temp list 27 85", "there is no parameter 'temp': for the temperature write '.step temp ...'"),
        // Twice the same.
        (".step param rx 1 2 1\n.step param rx 3 4 1", "'rx' is swept twice, also at test.cir:9"),
        (".step r1 1 2 1\n.step r.r1[r] 3 4 1", "'r1' is swept twice, also at test.cir:9"),
        (".step temp 1 2 1\n.temp 3 4", "'temp' is swept twice, also at test.cir:9"),
        (".param r1=1\n.step param r1 1 2 1\n.step r1 1 2 1", "a parameter and something else are both called 'r1' and both swept: rename the parameter"),
        // Which value of rx?
        (".step param rx 1 2 1\n.step v1 list 1 {rx}", "the values for 'v1' depend on what another card sweeps: write them as numbers"),
        (".step v1 1 {n} 1\n.step param n 1 2 1", "the values for 'v1' depend on what another card sweeps: write them as numbers"),
        (".step param rx 1 1000 1\n.step v1 1 1000 1", "this makes more than 100000 runs: 1000 times 1000"),
    ] {
        let message = match try_steps(cards, &Variant::default()) {
            Ok(s) => format!("{s:?}"),
            Err(e) => e.to_string(),
        };
        let line = 8 + cards.lines().count();
        let places = [format!("test.cir:{line}: {expected}"), format!("test.cir:9: {expected}")];
        assert!(places.iter().any(|p| message.starts_with(p)), "{cards}\n  expected: {expected}\n  found:    {message}");
    }
    let inside = parse("title\n.subckt s a b\nr1 a b 1\n.step r1 1 2 1\n.ends\n").unwrap_err().to_string();
    assert_eq!(inside, "test.cir:4: '.step' inside a subcircuit is not supported: put the card outside");
    let name = parse("title\nr1 a b 1\n.step param 5x 1 2 1\n").unwrap_err().to_string();
    assert_eq!(name, "test.cir:3: '5x' cannot be the name of a parameter");
}

/// Which `.temp` counts, and what is told about the others.
#[test]
fn several_temperature_cards() {
    let place = "test.cir";
    let s = steps(".step temp 0 100 50\n.temp 85");
    assert_eq!(loops(&s), ["temp: 0 50 100"]);
    assert_eq!(s.warnings, [format!("{place}:10: this card has no effect: '.step temp' sweeps the temperature")]);
    // The last one counts, as in ngspice. The runs say so.
    assert_eq!(loops(&steps(".temp 85\n.temp 0 50")), ["temp: 0 50"]);
    assert_eq!(loops(&steps(".temp 0 50\n.temp 85")), [""; 0]);
    let c = variant(&format!("{RC}.temp 85\n.temp 0 50"), &Variant { temp: Some(0.0), ..Variant::default() }).unwrap();
    assert_eq!(c.warnings, [format!("{place}:10: this '.temp' with 0 50 Celsius replaces the one with 85 at {place}:9, as in ngspice")]);
}
