/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Values inside devices, asked for with `.save @device[quantity]`.

use sumac::{Design, ErrorKind, LoadOptions, Plot, Unit};
use std::path::Path;

fn design(deck: &str) -> Design {
    Design::parse(deck, Path::new("internals.cir"), &LoadOptions::default()).unwrap()
}

fn run(deck: &str) -> Vec<Plot> {
    let run = design(deck).run().unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    assert_eq!(run.warnings, [] as [&str; 0]);
    run.plots
}

fn close(a: f64, b: f64, part: f64) {
    assert!((a - b).abs() <= part * b.abs(), "{a:e} is not {b:e}");
}

/// A transistor whose drain current a voltage source measures, inside a
/// subcircuit, so that its name has to be translated.
const TRANSISTOR: &str = "transistor
.subckt cell d g
mn d g 0 0 n w=2u l=0.5u m=3
.ends
.model n nmos level=54 version=4.5 tnoimod=1 fnoimod=1
vg g 0 1.0 ac 1
vd d 0 1.2
x1 d g cell
.option reltol=1e-6
.save i(vd) @m.x1.mn[id] @m.x1.mn[gm] @m.x1.mn[vth]
";

#[test]
fn transistor_values_agree_with_what_flows_outside() {
    let plots = run(&format!("{TRANSISTOR}.op\n.dc vg 0.99 1.01 0.01\n.ac dec 1 1 10\n.tran 1n 5n\n.end\n"));
    let names: Vec<&str> = plots[0].info.signals.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["i(vd)", "i(@m.x1.mn[id])", "@m.x1.mn[gm]", "v(@m.x1.mn[vth])"]);
    let units: Vec<Unit> = plots[0].info.signals.iter().map(|s| s.unit).collect();
    assert_eq!(units, [Unit::Ampere, Unit::Ampere, Unit::None, Unit::Volt]);

    let [op, dc, ac, tran] = &plots[..] else { panic!("{} plots", plots.len()) };
    let of = |p: &Plot, name: &str| p.signal(name).unwrap().to_vec();
    let id = of(op, "@m.x1.mn[id]")[0];
    // The drain junction adds some 1e-12 A.
    close(id, -of(op, "i(vd)")[0], 1e-6);
    assert!(id > 1e-5);

    // The transconductance is the slope of the current, also through the points
    // of a sweep.
    let (current, gm) = (of(dc, "@m.x1.mn[id]"), of(dc, "@m.x1.mn[gm]"));
    close(gm[1], (current[2] - current[0]) / 0.02, 1e-3);
    assert!(gm[0] != gm[2]);
    close(current[1], id, 1e-9);

    // Small-signal analysis: the values of the operating point, at every
    // frequency.
    let gm_ac = of(ac, "@m.x1.mn[gm]");
    assert_eq!(gm_ac, [gm_ac[0], 0.0, gm_ac[0], 0.0]);
    close(gm_ac[0], gm[1], 1e-9);
    close(of(ac, "i(vd)")[0], -gm_ac[0], 1e-6);

    assert!(tran.points() > 1);
    assert!(of(tran, "@m.x1.mn[id]").iter().all(|&i| (i / id - 1.0).abs() < 1e-9));
}

/// The values of a device are worked out together wherever they stand in the list. Each
/// must still come out under its own name.
#[test]
fn the_order_of_the_names_does_not_matter() {
    let deck = |save: &str| {
        format!(
            "order
.model n nmos level=54 version=4.5
.model p nmos level=1 vto=0.5
.model d d(is=1e-14)
vg g 0 1.0
vd d 0 1.2
m1 d g 0 0 n w=2u l=0.5u
m2 d g 0 0 n w=3u l=0.5u
m3 d g 0 0 p w=3u l=0.5u
i1 0 a 1m
d1 a 0 d
.save {save}
.tran 1n 5n
.end
"
        )
    };
    let names = ["@m1[gm]", "@m2[gm]", "@m3[gm]", "@d1[gd]", "@m1[vth]", "@m2[id]", "@m3[id]", "@m1[id]", "@m2[vth]"];
    let mixed = run(&deck(&names.join(" ")));
    for name in names {
        let alone = run(&deck(name));
        let values = alone[0].signal(name).unwrap();
        assert!(values[0] != 0.0);
        assert_eq!(mixed[0].signal(name).unwrap(), values, "{name}");
    }
}

#[test]
fn a_diode_in_a_temperature_sweep() {
    let deck = "diode\n.option reltol=1e-9\n.model d d(is=1e-14)\ni1 0 a 1m\nd1 a 0 d\n.save v(a) @d1[id]\n.dc temp 0 100 50\n.end\n";
    let plots = run(deck);
    let (v, id) = (plots[0].signal("v(a)").unwrap(), plots[0].signal("@d1[id]").unwrap());
    assert_eq!(id.len(), 3);
    assert!(v[0] > v[2] + 0.1);
    for &i in id {
        close(i, 1e-3, 1e-6);
    }
}

#[test]
fn a_value_the_device_does_not_have_is_refused() {
    let deck = "t\nv1 a 0 1\nr1 a 0 1k\n.model d d\nd1 a 0 d\n.save @d1[gm]\n.op\n.end\n";
    let e = design(deck).run().unwrap_err();
    assert_eq!(e.kind, ErrorKind::Unsupported);
    assert!(e.to_string().contains("d1") && e.to_string().contains("gm"), "{e}");
}

/// Elements whose current can be saved do not claim to have nothing.
#[test]
fn the_refusal_names_the_current_of_an_element_that_has_one() {
    let deck = "t
v1 a 0 1
r1 a b 1k
c1 b 0 1p
l1 b 0 1n
i1 0 b 1m
e1 e 0 a 0 2
b1 k 0 v=v(a)*2
b2 0 b i=v(a)*1u
s1 b 0 a 0 sw
.model sw sw(vt=2)
";
    let run = |save: &str| design(&format!("{deck}.save {save}\n.op\n.end\n")).run();
    for device in ["v1", "r1", "c1", "l1", "i1", "e1", "b1", "b2"] {
        assert!(run(&format!("@{device}[i]")).is_ok(), "{device}");
        let known = if device == "b1" { "v, i" } else { "i" };
        let expected = format!("cannot save 'p' of '{device}': it has no value of that name, but {known}");
        assert!(run(&format!("@{device}[p]")).unwrap_err().to_string().ends_with(&expected), "{device}");
    }
    assert!(run("@s1[i]").unwrap_err().to_string().ends_with("it has no internal values"));
}

/// A diode that stores charge, behind a resistor. The 0 V source measures what
/// flows through it.
const JUNCTION: &str = "junction
.model d d(is=2e-14 n=1.1 rs=3 cjo=2p tt=5n)
v1 in 0 sin(0.8 0.1 20meg)
r1 in a 100
vm a b 0
d1 b 0 d area=2
";

/// While a junction charges, part of its current goes into the charge. The
/// device reports the conduction part alone, which is not what flows, so the
/// current is refused in a transient analysis.
#[test]
fn the_current_of_a_junction_that_charges_is_refused_in_a_transient_analysis() {
    // The conduction current, from the voltage across the junction, is far from
    // the current that flows.
    let saves = "i(vm) @d1[vd] @d1[gd] @d1[cd] @d1[charge]";
    let plots = run(&format!("{JUNCTION}.save {saves}\n.tran 0.1n 100n\n.end\n"));
    let (flows, vd) = (plots[0].signal("i(vm)").unwrap(), plots[0].signal("@d1[vd]").unwrap());
    let thermal = 1.380649e-23 * 300.15 / 1.602176634e-19;
    let conduction = |v: f64| 2.0 * 2e-14 * ((v / (1.1 * thermal)).exp() - 1.0);
    let apart = flows.iter().zip(vd).map(|(&i, &v)| (conduction(v) - i).abs() / i.abs()).fold(0.0, f64::max);
    assert!(apart > 0.5, "{apart}");

    let e = design(&format!("{JUNCTION}.save i(vm) @d1[id]\n.tran 0.1n 100n\n.end\n")).run().unwrap_err();
    assert_eq!(e.kind, ErrorKind::Unsupported);
    let text = e.to_string();
    assert!(text.contains("'d1'") && text.contains("'id'") && text.contains("transient"), "{text}");

    // Nothing charges at an operating point: there it is the whole current.
    let plots = run(&format!("{JUNCTION}.save i(vm) @d1[id]\n.op\n.end\n"));
    close(plots[0].signal("@d1[id]").unwrap()[0], plots[0].signal("i(vm)").unwrap()[0], 1e-9);
}

#[test]
fn the_currents_of_a_bipolar_transistor_are_refused_in_a_transient_analysis() {
    let deck = |saves: &str| {
        format!(
            "transistor\n.model q npn(is=1e-15 bf=100 cje=1p cjc=0.5p tf=0.3n)\nvc c 0 2\n\
             vb in 0 pulse(0.6 0.7 1n 1n 1n 5n 20n)\nrb in b 1k\nq1 c b 0 q\n\
             .save v(b) {saves}\n.tran 0.1n 20n\n.end\n"
        )
    };
    for what in ["ic", "ib", "ie", "is"] {
        let e = design(&deck(&format!("@q1[{what}]"))).run().unwrap_err();
        assert_eq!(e.kind, ErrorKind::Unsupported);
        let text = e.to_string();
        assert!(text.contains("'q1'") && text.contains(&format!("'{what}'")) && text.contains("transient"), "{text}");
    }
    // What does not depend on the charging is still to be had.
    let plots = run(&deck("@q1[vbe] @q1[gm] @q1[qbe]"));
    assert_eq!(plots[0].info.signals.len(), 5);
}
