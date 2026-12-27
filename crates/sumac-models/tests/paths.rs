/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Every model behaves as it says it does: which terminals exchange direct current, and
//! which exchange charge.

mod common;

use common::{read, scatter};
use sumac_circuit::{Behavior, Circuit, Device, Kind, Quantity, Source};
use sumac_device::{check_paths, lower, Paths, Rule, System};
use sumac_expr::{BinOp, Expr, Program};

/// Check all batches at many voltages, among them zero, and return what they say.
fn checked(sys: &System) -> Vec<Paths> {
    let mut seed = 5;
    for round in 0..200 {
        let size = [0.0, 0.01, 0.6, 2.0, 5.0][round % 5];
        let mut x: Vec<f64> = (0..sys.len()).map(|_| scatter(&mut seed, -size, size)).collect();
        x[0] = 0.0;
        for b in &sys.batches {
            check_paths(b.as_ref(), &x).unwrap_or_else(|e| panic!("round {round}: {e}"));
        }
    }
    sys.batches.iter().map(|b| b.paths()).collect()
}

fn of_deck(deck: &str, sources: bool) -> Vec<Paths> {
    let mut all = Vec::new();
    for temp in [-40.0, 27.0, 125.0] {
        let mut c = read(deck, sources);
        c.options.temp = temp;
        all.extend(checked(&lower(&c, &sumac_models::builders()).unwrap()));
    }
    all
}

fn joined(group: &[u8], a: usize, b: usize) -> bool {
    group[a] == group[b]
}

#[test]
fn compact_models_and_switches() {
    // Terminals: drain, gate, source, body.
    for p in of_deck(include_str!("ngspice/bsim3.cir"), false) {
        assert!(joined(&p.current, 0, 2) && joined(&p.current, 0, 3) && !joined(&p.current, 0, 1), "{p:?}");
        // A series resistance keeps the terminals of drain and source from it.
        let gate = p.charge.iter().filter(|g| **g == p.charge[1]).count();
        assert!(joined(&p.charge, 1, 3) && gate == 4, "{p:?}");
    }
    // Collector, base, emitter and substrate.
    let own: Vec<usize> = of_deck(include_str!("ngspice/bjt.cir"), false)
        .into_iter()
        .map(|p| {
            assert!([1, 2, 3].iter().all(|&k| joined(&p.current, 0, k)), "{p:?}");
            p.current.iter().filter(|g| **g == Paths::OWN).count()
        })
        .collect();
    assert!(own.contains(&0) && own.contains(&2), "transistors with and without a delay: {own:?}");
    for p in of_deck(include_str!("ngspice/diode.cir"), false) {
        assert!(joined(&p.current, 0, 1), "{p:?}");
        assert_eq!(p.charge.iter().filter(|g| **g == p.charge[1]).count(), 2, "{p:?}");
    }
    // The contacts and the control.
    for p in of_deck(include_str!("ngspice/switch.cir"), true) {
        assert_eq!((&p.current[..], &p.charge[..]), (&[1, 1, 3, 4][..], &[1, 2, 3, 4][..]));
    }
}

#[test]
fn sources_given_by_expressions() {
    use Quantity::{Current, Time, Voltage};
    let mut c = Circuit::new("");
    let [p, n, a] = ["p", "n", "a"].map(|name| c.node(name));
    let sense = c.add(Device::new("vs", Kind::VSource, &[a, 0]).with_source(Source::dc(0.25))).unwrap();
    // v(a) i(vs) + time^2
    let product = |x, y| Expr::bin(BinOp::Mul, Expr::Var(x), Expr::Var(y));
    let program = Program::new(Expr::bin(BinOp::Add, product(0, 1), product(2, 2)), 3);
    for (name, kind) in [("bv", Kind::BehavioralV), ("bi", Kind::BehavioralI), ("bq", Kind::BehavioralQ)] {
        let mut d = Device::new(name, kind, &[p, n]);
        let inputs = vec![Voltage(a), Current(sense), Time];
        d.behavior = Some(Behavior { program: program.clone(), inputs, resistance: None });
        c.add(d).unwrap();
    }
    let all = checked(&lower(&c, &sumac_models::builders()).unwrap());
    let is = |rule: Rule| all.iter().filter(move |p| p.rule == rule);
    let voltage = is(Rule::Voltage).next().unwrap();
    assert!(joined(&voltage.current, 0, 1) && voltage.current[2] == Paths::OWN && !joined(&voltage.charge, 0, 1));
    let current = is(Rule::Current).next().unwrap();
    assert!(joined(&current.current, 0, 1) && !joined(&current.current, 0, 2) && !joined(&current.charge, 0, 1));
    let charge = is(Rule::Charge).next().unwrap();
    assert!(!joined(&charge.current, 0, 1) && joined(&charge.charge, 0, 1));
    assert_eq!(all.len(), 3);
}

/// Every node inside a transistor is held by the one resistor that leads to it from outside. That along the channel, and
/// those that lead to no node of the transistor's own, hold none.
#[test]
fn what_holds_the_nodes_inside_a_mosfet() {
    let ties = |card: &str| {
        let sys = lower(&read(&format!("t\nm1 d g s b n\n.model n nmos {card}\n.control\n"), false), &sumac_models::builders()).unwrap();
        let mut all = Vec::new();
        for b in &sys.batches {
            b.ties(&mut |inner, outer, g| all.push(format!("{} {} {:.3}", sys.name(inner), sys.name(outer), 1.0 / g)));
        }
        all.sort();
        all
    };
    let four = ["m1#body b 4.000", "m1#drain d 1.000", "m1#gate g 3.000", "m1#source s 2.000"];
    assert_eq!(ties("rd=1 rs=2 rg=3 rb=4 rds=5"), four);
    assert_eq!(ties("rd=1 rds=5"), ["m1#drain d 1.000"]);
    assert_eq!(ties("rs=2 rds=5"), ["m1#source s 2.000"]);
    assert!(ties("rds=5").is_empty());
}
