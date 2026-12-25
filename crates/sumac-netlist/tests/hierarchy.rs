/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Subcircuits: names, copies, nodes and global nodes.

mod common;

use common::*;
use sumac_circuit::{Circuit, Kind};

/// The same cell once with `m=4` and as four instances: each inner node must
/// have the same voltage, and the supply the same current.
#[test]
fn m_is_the_same_as_that_many_copies_for_every_element() {
    let elements = [
        "r1 a b 1k",
        "r1 a b 1k m=2",
        "r1 a n 1k\nr2 n b r='1k*(1+0.1*v(n,b))'",
        "i1 a b 1m\nr1 a b 1k",
        "i1 a b 1m m=3\nr1 a b 1k",
        "vs a n 0.1\nr1 n b 1k",
        "r1 a n 1k\nr2 n b 1k\ng1 a b n b 1m",
        "r1 a n 1k\nr2 n b 1k\ng1 a b n b 1m m=2",
        "r1 a n 1k\nr2 n b 1k\ne1 o b n b 0.7\nr3 a o 5k",
        "vs a n 0\nr1 n b 1k\nf1 a b vs 0.5",
        "vs a n 0\nr1 n b 1k\nf1 a b vs 0.5 m=2",
        "vs a n 0\nr1 n b 1k\nh1 o b vs 300\nr2 a o 6k",
        "l1 a n 1u\nr1 n b 1k\nh1 o b l1 300\nr2 a o 6k",
        "r1 a n 1k\nr2 n b 1k\nb1 a b i=1m*v(n,b)**2",
        "r1 a n 1k\nr2 n b 1k\nb1 a b i=1m*v(n,b)**2 m=2",
        "vs a n 0\nr1 n b 1k\nb2 o b v=100*i(vs)+v(n,b)\nr2 a o 7k",
        "vs a n 0\nr1 n b 1k\nb2 o b v=1e5*i(vs)*i(vs)\nr2 a o 7k",
        "vs a n 0\nr1 n b 1k\nb2 a b i=1e3*i(vs)*i(vs)",
        "e1 n b value={0.5*v(a,b)}\nr1 n a 1k\nb1 a b i=2*i(e1)",
        "vs a n 0\nr1 n b 1k\nf1 a b poly(1) vs 0 0.5 1",
        "vs a n 0\nr1 n b 1k\nh1 o b poly(1) vs 0 100 1e4\nr2 a o 7k",
        "r1 a n 1k\nr2 n b 1k\ng1 a b poly(1) n b 0 1m 1m",
        "r1 a n 1k\nr2 n b 1k\ne1 o b poly(2) n b a n 0 1 2 3\nr3 a o 5k",
        "xi a b inner\n.subckt inner c d\nr1 c n 1k\nvs n o 0\nr2 o d 1k\nf1 c d vs 3\n.ends",
        "xi a b inner m=2\n.subckt inner c d\nr1 c n 1k\nvs n o 0\nr2 o d 1k\nf1 c d vs 3\nh1 p d vs 100\nr3 p c 1k\n.ends",
    ];
    for cell in elements {
        let cell = format!(".subckt cell a b\n{cell}\n.ends\nrs s a 100\nv1 s 0 1.5\n");
        let one = circuit(&format!("{cell}x1 a 0 cell m=4"));
        let four = circuit(&format!("{cell}x1 a 0 cell\nx2 a 0 cell\nx3 a 0 cell\nx4 a 0 cell"));
        let (one_op, four_op) = (solve(&one), solve(&four));
        let same = |name: &str, a: f64, b: f64| {
            assert!((a - b).abs() < 1e-9 * (a.abs() + b.abs() + 1e-3), "{cell}{name}: {a} instead of {b}");
        };
        same("i(v1)", one_op.i("v1"), four_op.i("v1"));
        for n in 1..one.node_count() {
            let name = one.node_name(n as u32);
            // Helper nodes have a `#`, and are allowed to differ.
            if !name.contains('#') {
                same(name, one_op.v(name), four_op.v(name));
            }
        }
        assert!(one.warnings.is_empty(), "{:?}", one.warnings);
    }
}

#[test]
fn m_is_multiplied_through_all_levels() {
    // In ngspice, the order of definitions and calls decides whether this works.
    let deck = "
.subckt leaf a b w=1\nr1 a b 1k m=2\nm1 a a b b n l=1 w=1\nc1 a b 1p\nd1 a b dm\nq1 a a b qm\nl1 a b 1n\n.ends
.subckt mid a b\nx1 a b leaf m=3\nx2 a b leaf\n.ends
.model n nmos level=54\n.model dm d\n.model qm npn
x1 a 0 mid m=5\nx2 a 0 mid";
    let c = circuit(deck);
    let m = |name: &str| device(&c, name).params.get_or("m", 1.0);
    assert_eq!(["x1.x1.r1", "x1.x2.r1", "x2.x1.r1", "x2.x2.r1"].map(m), [30.0, 10.0, 6.0, 2.0]);
    for part in ["m1", "c1", "d1", "q1", "l1"] {
        assert_eq!(["x1.x1", "x1.x2", "x2.x1", "x2.x2"].map(|x| m(&format!("{x}.{part}"))), [15.0, 5.0, 3.0, 1.0], "{part}");
    }
}

#[test]
fn m_multiplies_the_current_of_a_behavioural_source() {
    // ngspice loses the source's own m if the subcircuit is called with one.
    let deck = "v1 a 0 2\n.subckt s a b\nb1 a b i=v(a,b)*1m m=3\ng1 a b value={v(a,b)*1m} m=2\n.ends\n\
                b2 a 0 i=v(a)*1m m=4\nx1 a 0 s m=5\n";
    // 2 V * 1 mS * (4 + (3 + 2) * 5)
    close!(solve(&circuit(deck)).i("v1"), -58e-3);
}

#[test]
fn a_subcircuit_that_declares_m_decides_what_it_means() {
    let c = circuit(".subckt own a b m=1\nr1 a b r={1k/m}\n.ends\nx1 a 0 own m=4");
    assert_eq!((param(&c, "x1.r1", "r"), device(&c, "x1.r1").params.get("m")), (250.0, None));
    let c = circuit(".subckt own a b m=1\nr1 a b 1k m=m\n.ends\nx1 a 0 own m=4");
    assert_eq!(param(&c, "x1.r1", "m"), 4.0);
}

#[test]
fn zero_and_fractional_copies() {
    let deck = |m: &str| format!(".subckt s a b\nr1 a b 1k\nr2 a b r='1k+v(a,b)'\nm1 a a b b n w=1 l=1\n.model n nmos level=54\n.ends\nx1 a 0 s m={m}\nr0 a 0 1k\ni1 0 a 1m");
    let c = circuit(&deck("0.5"));
    assert_eq!((param(&c, "x1.r1", "m"), param(&c, "x1.m1", "m")), (0.5, 0.5));
    let c = circuit(&deck("0"));
    assert!(c.find_device("x1.m1").is_none());
    close!(solve(&c).v("a"), 1.0);
    check_errors(&[(&deck("-1"), "test.cir:8: the multiplier m is -1 (in x1)")]);
}

#[test]
fn names_of_nested_items() {
    let deck = ".subckt in p\nr1 p net 1\nr2 net 0 1\n.ends\n.subckt out p\nx1 p in\nxb q in\nr1 p q 1\n.ends\nx1 a out\nv1 a 0 1";
    let c = circuit(deck);
    let devices: Vec<&str> = c.devices.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(devices, ["x1.x1.r1", "x1.x1.r2", "x1.xb.r1", "x1.xb.r2", "x1.r1", "v1"]);
    assert_eq!(nodes(&c, "x1.xb.r1"), ["x1.q", "x1.xb.net"]);
    assert_eq!(nodes(&c, "x1.x1.r2"), ["x1.x1.net", "0"]);
}

#[test]
fn ground_is_everywhere_and_has_two_names() {
    let c = circuit(".subckt s a\nr1 a gnd 1\nr2 a 0 1\n.ends\nx1 a s\nr1 a GND 1");
    for name in ["x1.r1", "x1.r2", "r1"] {
        assert_eq!(nodes(&c, name), ["a", "0"]);
    }
}

#[test]
fn global_nodes_are_not_local_to_a_subcircuit() {
    let c = circuit(".global vdd vss\n.subckt s a\nr1 a vdd 1\nr2 vss other 1\n.ends\nx1 a s\nv1 vdd 0 1\nr0 vss a 1");
    assert_eq!(nodes(&c, "x1.r1"), ["a", "vdd"]);
    assert_eq!(nodes(&c, "x1.r2"), ["vss", "x1.other"]);
}

#[test]
fn a_port_with_the_name_of_a_global_node_is_a_port() {
    let c = circuit(".global vdd\n.subckt s vdd\nr1 vdd 0 1\n.ends\nx1 other s\nv1 vdd 0 1\nv2 other 0 2");
    assert_eq!(nodes(&c, "x1.r1"), ["other", "0"]);
    let warning = "test.cir:3 (in x1): port 'vdd' of 's' is connected to 'other' here; ngspice would use the global node of that name instead";
    assert_eq!(c.warnings, [warning]);

    // The same goes for `gnd`, but `0` is always ground.
    let deck = |port: &str, to: &str| format!(".subckt s a {port}\nr1 a {port} 1\n.ends\nx1 a {to} s");
    let c = circuit(&deck("gnd", "vss"));
    assert_eq!(nodes(&c, "x1.r1"), ["a", "vss"]);
    assert_eq!(c.warnings, ["test.cir:2 (in x1): port 'gnd' of 's' is connected to 'vss' here; ngspice would use ground instead"]);
    for port in ["0", "gnd"] {
        let c = circuit(&deck(port, "0"));
        assert_eq!((nodes(&c, "x1.r1")[1].as_str(), c.warnings.len()), ("0", 0));
    }
    check_errors(&[(&deck("0", "vss"), "test.cir:2: port '0' of 's' is ground and cannot be connected to 'vss' (in x1)")]);
}

#[test]
fn subcircuits_can_be_defined_inside_others() {
    let deck = ".subckt out a\n.subckt in b\nr1 b 0 5\n.ends in\nx1 a in\n.ends out\n.subckt in b\nr1 b 0 6\n.ends\nx1 a out\nx2 a in";
    let c = circuit(deck);
    assert_eq!((param(&c, "x1.x1.r1", "r"), param(&c, "x2.r1", "r")), (5.0, 6.0));
}

#[test]
fn a_subcircuit_that_contains_itself() {
    check_errors(&[(
        ".subckt a p\nxb p b\n.ends\n.subckt b p\nxa p a\n.ends\nx1 n a",
        "test.cir:6: subcircuit 'a' contains itself (in x1.xb)",
    )]);
}

#[test]
fn deep_hierarchies() {
    let deep = |levels: usize| {
        let mut deck = String::from(".subckt s0 a\nr1 a 0 1\n.ends\n");
        for k in 1..=levels {
            deck += &format!(".subckt s{k} a\nx a s{}\n.ends\n", k - 1);
        }
        deck + &format!("x1 a s{levels}")
    };
    let run = move || circuit(&deep(150)).devices.len();
    assert_eq!(std::thread::Builder::new().stack_size(2 << 20).spawn(run).unwrap().join().unwrap(), 1);
}

fn kinds(c: &Circuit) -> Vec<Kind> {
    c.devices.iter().map(|d| d.kind).collect()
}

#[test]
fn coupled_inductors() {
    let c = circuit("l1 a 0 1u\nl2 b 0 1u\nk1 l1 l2 0.9\n.subckt s a\nl1 a 0 1n\nl2 b 0 1n\nr1 b 0 1\nk1 l1 l2 0.5\n.ends\nx1 a s");
    let pair = |name: &str| device(&c, name).controls.iter().map(|d| c.devices[*d as usize].name.clone()).collect::<Vec<_>>();
    assert_eq!((pair("k1"), pair("x1.k1")), (vec!["l1".into(), "l2".into()], vec!["x1.l1".into(), "x1.l2".into()]));
    assert_eq!((param(&c, "k1", "k"), param(&c, "x1.k1", "k")), (0.9, 0.5));

    // More than two are coupled in pairs.
    let c = circuit("l1 a 0 1u\nl2 b 0 1u\nl3 c 0 1u\nk1 l1 l2 l3 0.9");
    assert_eq!(kinds(&c)[3..], [Kind::Mutual; 3]);
    let pairs: Vec<_> = c.devices[3..].iter().map(|d| (d.name.as_str(), d.controls.clone())).collect();
    assert_eq!(pairs, [("k1#1#2", vec![0, 1]), ("k1#1#3", vec![0, 2]), ("k1#2#3", vec![1, 2])]);
}

/// A net that only passes from one port to the next is no node. ngspice makes
/// none either; one without any equation has no voltage.
#[test]
fn a_net_without_a_device_is_no_node() {
    let half = ".subckt half p q\nr1 p 0 1k\n.ends";
    let c = circuit(&format!("v1 a 0 1\nr1 a 0 1k\nx1 a n half\nx2 a n half\n{half}"));
    assert_eq!((c.node_count(), c.find_node("n")), (2, None));
    close!(solve(&c).i("v1"), -3e-3);
    // The nodes behind it keep their names and what refers to them.
    let c = circuit(&format!(
        ".global g\nx1 a n half\nx2 g n half\nv1 b 0 1\nr1 b c 1k\nr2 c g 1k\nr3 a 0 1\nb1 d 0 v=2*v(c)\nr4 d 0 1k\n.ic v(c)=0.25 v(g)=1\n{half}"
    ));
    assert_eq!(nodes(&c, "r1"), ["b", "c"]);
    assert_eq!(nodes(&c, "r2"), ["c", "g"]);
    assert_eq!(c.ics, [(node(&c, "c"), 0.25), (node(&c, "g"), 1.0)]);
    close!(solve(&c).v("d"), 2.0 * solve(&c).v("c"));
    // One that an expression reads is a node, although nothing sets its voltage.
    let c = circuit(&format!("x1 a n half\nv1 a 0 1\nb1 b 0 v=v(n)\nr1 b 0 1\n{half}"));
    assert!(c.find_node("n").is_some());
    let deck = format!("v1 a 0 1\nx1 a n half\n{half}\n");
    check_errors(&[(&format!("{deck}.ic v(n)=1"), "test.cir:7: nothing is connected to a node 'n'")]);
    check_warnings(&[(&format!("{deck}.save v(n)"), "test.cir:7: cannot record 'v(n)': there is no node 'n'")]);
}
