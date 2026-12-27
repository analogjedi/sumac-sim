/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Values that take the place of those in a deck. The judge is the deck with the number typed in
//! by hand: it has to give the same circuit.

mod common;

use common::*;
use sumac_circuit::Circuit;
use sumac_netlist::{Change, Target, Variant};

fn changes(list: &[(&str, f64)]) -> Variant {
    let change = |(target, value): &(&str, f64)| Change { target: target.parse().unwrap(), value: *value };
    Variant { changes: list.iter().map(change).collect(), ..Variant::default() }
}

/// All that a run can see of a circuit. The order of parameters is not a part of it.
fn seen(c: &Circuit) -> String {
    let sorted = |p: &sumac_circuit::Params| {
        let mut list: Vec<String> = p.iter().map(|(name, v)| format!("{}={v:?}", name.as_str())).collect();
        list.sort();
        list.join(" ")
    };
    let mut text = String::new();
    for d in &c.devices {
        let model = d.model.map(|m| &c.models[m as usize]);
        let model = model.map(|m| format!("{} {:?} {}", m.name, m.kind, sorted(&m.params)));
        let nodes: Vec<&str> = d.nodes.iter().map(|n| c.node_name(*n)).collect();
        text += &format!("{} {:?} {nodes:?} {} {model:?} {:?} {:?} {:?}\n", d.name, d.kind, sorted(&d.params), d.controls, d.source, d.behavior);
    }
    text + &format!("{:?} {:?}", c.saves, c.analyses)
}

/// `deck` with `list` replaced is `typed`.
fn same(deck: &str, list: &[(&str, f64)], typed: &str) {
    let changed = variant(deck, &changes(list)).unwrap_or_else(|e| panic!("{list:?}: {e}"));
    let typed = circuit(typed);
    assert_eq!(seen(&changed), seen(&typed), "\n{deck}\n{list:?}");
    assert_eq!(changed.warnings, typed.warnings, "\n{deck}\n{list:?}");
    assert_ne!(seen(&circuit(deck)), seen(&typed), "\n{deck}\n{list:?}: this row shows nothing");
}

#[test]
fn a_value_on_a_line_of_its_own() {
    let rest = "v1 a 0 1\nv2 c 0 1\nl1 a d 1u\nl2 c d 4u\nrd d 0 1\nrb b 0 1\n\
        .model rm r(rsh=10 tc1=1m)\n.model cm c(cj=1m)\n.model dm d(is=1f)\n.model qm npn(bf=100)\n\
        .param x=3\n.temp 77\n";
    let rows = [
        ("r1 a b 1k", "r1", 2000.0, "r1 a b 2000"),
        ("r1 a b 1k", "R1[Resistance]", 1e-3, "r1 a b 1e-3"),
        ("r1 a b r='x*1k' tc=1m,2u", "r1", -5.0, "r1 a b r=-5 tc=1m,2u"),
        ("r1 a b 1k tc=1m 2u", "r1", 2e3, "r1 a b 2k tc=1m 2u"),
        ("r1 a b 1k tc=1m 2u", "r1[tc1]", 3e-3, "r1 a b 1k tc1=3m tc2=2u"),
        ("r1 a b 1k tc=1m 2u", "r1[tc]", 3e-3, "r1 a b 1k tc1=3m tc2=2u"),
        ("r1 a b 1k tc=1m 2u", "r1[tc2]", 3e-6, "r1 a b 1k tc=1m,3u"),
        ("r1 a b 1k", "r1[tc1]", 3e-3, "r1 a b 1k tc1=3m"),
        ("r1 a b 1k m=2", "r1[m]", 3.0, "r1 a b 1k m=3"),
        ("r1 a b rm l=10u w=1u", "r1[l]", 2e-5, "r1 a b rm l=20u w=1u"),
        ("r1 a b rm l=10u w=1u", "r1", 500.0, "r1 a b rm 500 l=10u w=1u"),
        ("r1 a b 700 rm l=10u w=1u", "r1", 500.0, "r1 a b rm 500 l=10u w=1u"),
        ("r1 a b rm l=10u w=1u", "rm(tc1)", 2e-3, "r1 a b rm l=10u w=1u\n.model rn r"),
        // It depended on a voltage, and does no longer.
        ("r1 a b r={1k*(1+v(a))} tc1=1m", "r1", 2e3, "r1 a b 2k tc1=1m"),
        ("r1 a b r={1k*(1+v(a))} tc1=1m", "r1[tc1]", 2e-3, "r1 a b r={1k*(1+v(a))} tc1=2m"),
        ("c1 a b 1n ic=0.5", "c1", 2e-9, "c1 a b 2n ic=0.5"),
        ("c1 a b 1n ic=0.5", "c1[ic]", 1.0, "c1 a b 1n ic=1"),
        ("c1 a b c={1n*(1+v(a))}", "c1[cap]", 2e-9, "c1 a b 2n"),
        ("c1 a b cm l=1u w=1u", "c1[w]", 2e-6, "c1 a b cm l=1u w=2u"),
        ("l3 a b 1u ic=1m", "l3", 2e-6, "l3 a b 2u ic=1m"),
        ("l3 a b l=1u ic=1m", "l3[ic]", 2e-3, "l3 a b 1u ic=2m"),
        ("k1 l1 l2 0.9", "k1[k]", 0.5, "k1 l1 l2 0.5"),
        ("k1 l1 l2 k=0.9", "k1", 0.5, "k1 l1 l2 0.5"),
        ("v3 b 0 dc 1 ac 2 90 pulse(0 1 0 1n 1n 1u 2u)", "v3", 5.0, "v3 b 0 dc 5 ac 2 90 pulse(0 1 0 1n 1n 1u 2u)"),
        ("v3 b 0 dc 1 ac 2 90 pulse(0 1 0 1n 1n 1u 2u)", "v3[ac]", 3.0, "v3 b 0 dc 1 ac 3 90 pulse(0 1 0 1n 1n 1u 2u)"),
        ("v3 b 0 pulse(0 1 0 1n 1n 1u 2u)", "v3[dc]", 5.0, "v3 b 0 dc 5 pulse(0 1 0 1n 1n 1u 2u)"),
        ("v3 b 0 1", "v3[acmag]", 5.0, "v3 b 0 1 ac 5"),
        ("v3 b 0 1 ac 2 90", "v3[acphase]", 45.0, "v3 b 0 1 ac 2 45"),
        ("v3 b 0 1", "v3[acphase]", 45.0, "v3 b 0 1 ac 1 45"),
        ("i3 b 0 1m m=2", "i3", 2e-3, "i3 b 0 2m m=2"),
        ("i3 b 0 1m m=2", "i3[m]", 3.0, "i3 b 0 1m m=3"),
        ("e1 b 0 a 0 10", "e1[gain]", 20.0, "e1 b 0 a 0 20"),
        ("g1 b 0 vccs a 0 10 m=2", "g1[gain]", 20.0, "g1 b 0 a 0 20 m=2"),
        ("f1 b 0 v1 10", "f1[gain]", 20.0, "f1 b 0 v1 20"),
        ("h1 b 0 v1 gain=10", "h1[gain]", 20.0, "h1 b 0 v1 20"),
        ("b1 b 0 i={v(a)} tc1=1m", "b1[tc1]", 2e-3, "b1 b 0 i={v(a)} tc1=2m"),
        ("d1 a b dm 2 off", "d1[area]", 3.0, "d1 a b dm 3 off"),
        ("d1 a b dm off", "d1[area]", 3.0, "d1 a b dm off 3"),
        ("d1 a b dm pj=1u", "d1[perim]", 3e-6, "d1 a b dm pj=3u"),
        ("d1 a b dm", "dm(is)", 1e-14, "d1 a b dm\n.model dn d"),
        ("d1 a b dm", "D dm(rs)", 5.0, "d1 a b dm\n.model dn d"),
        ("q1 a b 0 qm 2 ic=0.7,5", "q1[area]", 4.0, "q1 a b 0 qm 4 ic=0.7,5"),
        ("q1 a b 0 qm 2 ic=0.7,5", "q1[icvce]", 4.0, "q1 a b 0 qm 2 ic=0.7,4"),
    ];
    for (line, target, value, typed) in rows {
        let deck = format!("{rest}{line}");
        let list = [(target, value)];
        if target.contains('(') {
            // The value stands on the card.
            let (from, to) = match target {
                "rm(tc1)" => ("tc1=1m", "tc1=2m"),
                "dm(is)" => ("is=1f", "is=1e-14"),
                _ => ("is=1f", "is=1f rs=5"),
            };
            same(&deck, &list, &deck.replace(from, to));
        } else {
            same(&deck, &list, &format!("{rest}{typed}"));
        }
    }
}

const BINS: &str = ".model n.1 nmos(level=54 lmin=0.1u lmax=1u wmin=0.5u wmax=2u vth0=0.4 u0=0.03)\n\
    .model n.2 nmos(level=54 lmin=0.1u lmax=1u wmin=2u wmax=9u vth0=0.5 u0=0.04)\n";

/// A transistor's width in the units of its line, which chooses the card anew.
#[test]
fn sizes_of_a_transistor() {
    let deck = |line: &str| format!("v1 d 0 1\n{BINS}.option scale=1u\n{line}");
    same(&deck("m1 d d 0 0 n l=0.15 w=1 ad=2 delvto=1m"), &[("m1[w]", 4.0)], &deck("m1 d d 0 0 n l=0.15 w=4 ad=2 delvto=1m"));
    same(&deck("m1 d d 0 0 n l=0.15 w=1 delvto=1m"), &[("@m1[delvt0]", 2e-3)], &deck("m1 d d 0 0 n l=0.15 w=1 delvto=2m"));
    same(&deck("m1 d d 0 0 n l=0.15 w=1"), &[("m1[m]", 4.0), ("m1[nf]", 2.0)], &deck("m1 d d 0 0 n l=0.15 w=1 m=4 nf=2"));
    // Of all cards of the model, or of one.
    let two = deck("m1 d d 0 0 n l=0.15 w=1\nm2 d d 0 0 n l=0.15 w=4");
    same(&two, &[("n(vth0)", 0.6)], &two.replace("vth0=0.4", "vth0=0.6").replace("vth0=0.5", "vth0=0.6"));
    same(&two, &[("nmos n.2(vth0)", 0.6)], &two.replace("vth0=0.5", "vth0=0.6"));
    same(&two, &[("n(vsat)", 1e5)], &two.replace("u0=", "vsat=1e5 u0="));
}

/// Only the instance that is named, also where several share a subcircuit, and not what random
/// numbers the others get.
#[test]
fn inside_a_subcircuit() {
    let cell = "v1 a 0 1\n.subckt cell p\nr1 p q {agauss(1k, 100, 3)}\nr2 q 0 1k tc1={agauss(0, 1m, 3)}\n.model rm r(tc1=1m)\nr3 q 0 rm 1k\n.ends\n";
    let deck = format!("{cell}x1 a cell\nx2 a cell m=2");
    let changed = variant(&deck, &changes(&[("x2.r2", 3e3)])).unwrap();
    let plain = circuit(&deck);
    for name in ["x1.r1", "x1.r2", "x2.r1"] {
        assert_eq!(param(&changed, name, "r"), param(&plain, name, "r"));
    }
    assert_eq!((param(&changed, "x2.r2", "r"), param(&changed, "x2.r2", "m")), (3e3, 2.0));
    assert_eq!(param(&changed, "x2.r2", "tc1"), param(&plain, "x2.r2", "tc1"));
    // As ngspice calls it.
    assert_eq!(seen(&variant(&deck, &changes(&[("r.x2.r2", 3e3)])).unwrap()), seen(&changed));
    // The model of the subcircuit is one card for all.
    same(&deck, &[("rm(tc1)", 2e-3)], &deck.replace("tc1=1m", "tc1=2m"));
    // A device may really be called that.
    same("v1 a 0 1\nr.x1.r1 a 0 1k", &[("r.x1.r1", 2e3)], "v1 a 0 1\nr.x1.r1 a 0 2k");
}

/// Several at once, and the last of two for the same thing.
#[test]
fn several_changes() {
    let deck = "v1 a 0 1\nr1 a b 1k\nr2 b 0 rm 1k\n.model rm r(tc1=1m)";
    let typed = "v1 a 0 7\nr1 a b 2k tc1=5\nr2 b 0 rm 1k\n.model rm r(tc1=3m)";
    same(deck, &[("r1", 2e3), ("rm(tc1)", 2e-3), ("v1", 7.0), ("r1[tc1]", 5.0), ("rm(tc1)", 3e-3)], typed);
}

/// The word `pchan` makes a power transistor another kind, which is still of type `vdmos`, and the notes for
/// people on its card are none of its parameters.
#[test]
fn the_card_of_a_power_transistor() {
    let deck = "v1 a 0 1\nm1 a a 0 px\n.model px vdmos(pchan vto=-3 kp=5 mfg=acme vds=-60 ron=20m qg=30n)";
    let typed = "v1 a 0 1\nm1 a a 0 px\n.model px vdmos(pchan vto=-2 kp=5)";
    for target in ["px(vto)", "vdmos px(vto)", "vdmosp px(vto)"] {
        same(deck, &[(target, -2.0)], typed);
        same(deck, &[(target, -2.0)], &typed.replace("vdmos(pchan", "vdmosp("));
    }
    let wrong = variant(deck, &changes(&[("vdmosn px(vto)", 1.0)])).unwrap_err().to_string();
    assert_eq!(wrong, "test.cir:4: model 'px' is of type 'vdmos', not 'vdmosn'");
    same(&deck.replace("0 px", "0 px off ic=1,2"), &[("m1[icvgs]", 3.0)], &typed.replace("0 px", "0 px off ic=1,3").replace("vto=-2", "vto=-3"));
}

/// The last of two names for one parameter counts, so another value under any of them does.
#[test]
fn a_change_comes_last_on_a_card() {
    let deck = "v1 a 0 1\nd1 a 0 dm\n.model dm d(cj0=1p cjo=2p is=1f)";
    let c = variant(deck, &changes(&[("dm(cj0)", 3e-12)])).unwrap();
    let names: Vec<String> = c.models[0].params.iter().map(|(name, v)| format!("{}={v:?}", name.as_str())).collect();
    assert_eq!(names, ["cjo=2e-12", "is=1e-15", "cj0=3e-12"]);
}

#[test]
fn mistakes() {
    let deck = "v1 a 0 1\nr1 a b 1k\nr2 b 0 rm 1k\nb1 b 0 i={v(a)}\nc1 b 0 q={v(b)}\nm1 a a 0 0 n l=1u w=1u\n.model rm r(tc1=1m)\n.model rn r(tc1=1m)\n.option scale=1\n";
    let deck = format!("{deck}{BINS}");
    let wrong = |target: &str, value: f64| variant(&deck, &changes(&[(target, value)])).unwrap_err().to_string();
    assert_eq!(wrong("r9", 1.0), "test.cir:0: there is no element 'r9' (did you mean 'r1'?)");
    assert_eq!(wrong("x1.r1", 1.0), "test.cir:0: there is no element 'x1.r1'");
    assert_eq!(wrong("r1[tc3]", 1.0), "test.cir:3: 'r1' has no parameter 'tc3' (did you mean 'tc1'?)");
    assert_eq!(wrong("b1[gain]", 1.0), "test.cir:5: 'b1' has no parameter 'gain'");
    assert_eq!(wrong("c1", 1.0), "test.cir:6: 'c1' is not given by a value that could be replaced");
    assert_eq!(wrong("r1[scale]", 2.0), "test.cir:3: 'scale' = 2 on 'r1' is not supported, only 1");
    assert_eq!(wrong("rx(tc1)", 1.0), "test.cir:0: there is no model 'rx' (did you mean 'rm'?)");
    assert_eq!(wrong("npn rm(tc1)", 1.0), "test.cir:8: model 'rm' is of type 'r', not 'npn'");
    assert!(wrong("m1[w]", 1e-3).starts_with("test.cir:7: model 'n' has no card for l = 1 um, w = 1000 um"));

    let c = variant(&deck, &changes(&[("rn(tc1)", 1.0)])).unwrap();
    assert_eq!(c.warnings, ["no device uses model 'rn': another value for its 'tc1' changes nothing"]);
    let twice = "v1 a 0 1\n.subckt one p\n.model rm r(tc1=1m)\nr1 p 0 rm 1k\n.ends\n.subckt two p\n.model rm r(tc1=2m)\nr1 p 0 rm 1k\n.ends\nx1 a one\nx2 a two\nx3 a two";
    let c = variant(twice, &changes(&[("rm(tc1)", 5.0)])).unwrap();
    assert_eq!(c.warnings, ["model 'rm' is defined in 2 places: 'tc1' is replaced in all of them"]);
    assert!(c.models.iter().all(|m| m.params.get("tc1") == Some(5.0)));
}

#[test]
fn what_a_user_writes() {
    let read = |text: &str| text.parse::<Target>().map(|t| t.to_string());
    for (text, name) in [
        ("R1", "r1"),
        ("r.x1.r1", "x1.r1"),
        ("r1[r]", "r1"),
        ("l1[l]", "l1"),
        ("r1[l]", "r1[l]"),
        (" @M1[W] ", "m1[w]"),
        ("v1[dc]", "v1"),
        ("m.x1.xm2.m0[ delvt0 ]", "x1.xm2.m0[delvto]"),
        ("rm(tc1)", "rm(tc1)"),
        ("NPN 2N2222( VAF )", "2n2222(vaf)"),
        ("nch.3 (vth0)", "nch.3(vth0)"),
    ] {
        assert_eq!(read(text), Ok(name.to_string()), "{text}");
        assert_eq!(read(name), Ok(name.to_string()));
    }
    let odd = |text: &str| Err(format!("'{text}' names no value of a netlist: expected a device, 'm1[w]' or 'model(param)'"));
    for text in ["", "r1 r2", "r1[", "r1[]", "[w]", "@r1", "(x)", "rm()", "a b c(d)", "r1=2", "rm(a,b)"] {
        assert_eq!(read(text), odd(text), "{text}");
    }
    assert_eq!(read("m1"), Err("'m1' has no value of its own: name the parameter, as in 'm1[w]'".into()));
    assert_eq!(read("r1:r"), Err("a parameter of a device is written 'r1[r]', not 'r1:r'".into()));
    assert_eq!(read("x1[w]"), Err("'x1' is a subcircuit, and what it is called with cannot be replaced: use a '.param' for it".into()));
    assert_eq!(read("abc rm(tc1)"), Err("'abc' is not a type of model that is supported".into()));
    assert_eq!(read("n(lmin)"), Err("'lmin' says for which sizes a model card is made, and cannot be replaced".into()));
    assert_eq!(read("temp"), Err("'temp' is the temperature of the circuit, not a value in the netlist".into()));
    assert_eq!(read("param rx"), Err("'rx' is a parameter of the netlist, not a device or a model".into()));
}

/// A transient analysis takes no notice of the DC value of a source that has a waveform.
#[test]
fn a_waveform_is_not_replaced() {
    let told = |cards: &str, target: &str| {
        let deck = format!("v1 a 0 dc 1 pulse(0 1 0 1n 1n 1u 2u)\ni1 b 0 external\nv2 c 0 1\nr1 a b 1k\nr2 b c 1k\n.op\n{cards}");
        variant(&deck, &changes(&[(target, 5.0)])).unwrap().warnings
    };
    let why = "'v1' has a waveform, and '.tran' follows that: the new value counts in other analyses only";
    assert_eq!(told(".tran 1n 1u", "v1"), [why]);
    assert_eq!(told(".tran 1n 1u", "v1[dc]"), [why]);
    for (cards, target) in [("", "v1"), (".tran 1n 1u", "v1[ac]"), (".tran 1n 1u", "v2"), (".tran 1n 1u", "i1"), (".tran 1n 1u", "r1")] {
        assert_eq!(told(cards, target), [""; 0], "{cards} {target}");
    }
}
