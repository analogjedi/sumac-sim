/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `.tf`, `.sens` and `.pz` against closed forms and against what the other analyses say.

use sumac::{Control, Design, LoadOptions, Plot, Rules, Run, Unit};
use sumac_num::C64;
use std::path::Path;

fn design(lines: &str) -> Result<Design, sumac::Error> {
    Design::parse(&format!("title\n{lines}\n.end\n"), Path::new("deck.cir"), &LoadOptions::default())
}

/// Runs the lines after a title.
#[track_caller]
fn run(lines: &str) -> Run {
    let run = design(lines).and_then(|d| d.run()).unwrap_or_else(|e| panic!("{e}\n{lines}"));
    assert!(run.error().is_none(), "{:?}\n{lines}", run.error());
    run
}

/// What the first line of the message says, whether the deck is not read or the analysis fails.
#[track_caller]
fn refused(lines: &str) -> String {
    match design(lines).and_then(|d| d.run()) {
        Err(e) => e.to_string(),
        Ok(run) => run.error().unwrap_or_else(|| panic!("this should be refused:\n{lines}")).to_string(),
    }
}

/// The only value of a signal.
#[track_caller]
fn one(plot: &Plot, name: &str) -> f64 {
    match plot.signal(name) {
        Some(&[v]) => v,
        other => panic!("{name}: {other:?} in {:?}", plot.info.signals),
    }
}

#[track_caller]
fn close(found: f64, wanted: f64, part: f64) {
    assert!((found - wanted).abs() <= part * wanted.abs(), "{found:e} instead of {wanted:e}");
}

/// A stage with a bipolar transistor, a divider at its base and a resistor at its emitter.
const STAGE: &str = "v1 in 0 dc 5 ac 1\nr1 in b 100k\nr2 b 0 20k\nrc in c 2k\nq1 c b e qn\nre e 0 500\nce e 0 1u\n\
                     .model qn npn(bf=100 is=1e-15 vaf=50)";
/// A CMOS inverter whose input is where its output is.
const INVERTER: &str = "vd d 0 1.8\nvin in 0 0.8\nm1 out in 0 0 n l=1u w=2u\nm2 out in d d p l=1u w=6u\n\
                        .model n nmos level=8 version=3.2 vth0=0.5 k1=0.5 k2=0 u0=400 tox=4n\n\
                        .model p pmos level=8 version=3.2 vth0=-0.5 k1=0.5 k2=0 u0=130 tox=4n";

// ---- .tf

/// Rules 4.1 and 4.3: `v(node)`, `v(node, node)`, and the three values with their names and units.
#[test]
fn a_divider_has_its_gain_and_both_resistances() {
    let run = run("v1 in 0 3\nr1 in out 1k\nr2 out 0 2k\n.tf v(out) v1\n.tf v(in, out) v1");
    let plot = &run.plots[0];
    assert_eq!(plot.info.name, "Transfer Function");
    let names: Vec<(&str, Unit)> = plot.info.signals.iter().map(|s| (s.name.as_str(), s.unit)).collect();
    assert_eq!(names, [("transfer_function", Unit::None), ("output_impedance_at_v(out)", Unit::Ohm), ("v1#input_impedance", Unit::Ohm)]);
    close(one(plot, "transfer_function"), 2.0 / 3.0, 1e-9);
    close(one(plot, "output_impedance_at_v(out)"), 2000.0 / 3.0, 1e-9);
    close(one(plot, "v1#input_impedance"), 3000.0, 1e-9);
    close(one(&run.plots[1], "transfer_function"), 1.0 / 3.0, 1e-9);
    close(one(&run.plots[1], "output_impedance_at_v(in,out)"), 2000.0 / 3.0, 1e-9);
}

/// Rule 4.2: this is the slope of a DC sweep.
#[test]
fn a_transfer_function_is_the_slope_of_a_sweep() {
    let cases = [
        ("v1 in 0 5\nr1 in out 1k ac=7k\nr2 out 0 2k", "v1", 5.0, "v(out)"),
        (STAGE, "v1", 5.0, "v(c)"),
        (STAGE, "v1", 5.0, "i(v1)"),
        // Near its threshold, where the gain is largest.
        (INVERTER, "vin", 0.8, "v(out)"),
        (INVERTER, "vin", 0.83, "v(out)"),
    ];
    let tight = ".options reltol=1e-6 vntol=1e-9 abstol=1e-15";
    for (lines, source, at, output) in cases {
        let lines = lines.replace("vin in 0 0.8", &format!("vin in 0 {at}"));
        let run = run(&format!("{lines}\n{tight}\n.tf {output} {source}\n.dc {source} {} {} 1e-4", at - 1e-4, at + 1.0001e-4));
        let v = run.plots[1].signal(output).unwrap();
        assert_eq!(v.len(), 3);
        close(one(&run.plots[0], "transfer_function"), (v[2] - v[0]) / 2e-4, 1e-4);
    }
}

/// Rules 4.1 and 4.3 for a source of current, `m` of them side by side, and rule 4.4: what a voltage
/// source sees that measures a current.
#[test]
fn currents_have_a_transfer_function_too() {
    let run = run("v1 in 0 5\nr1 in a 1k\nr2 a 0 3k\nvm a b 0\nr3 b 0 6k\n.tf i(vm) v1\n\
                   i1 0 x 1m m=2\nr4 x 0 1k\n.tf v(x) i1\n.tf i(vm) vm");
    let plot = &run.plots[0];
    assert_eq!(plot.info.signals[0].unit, Unit::Siemens);
    // Behind 1 kOhm the two others side by side, and 3/9 of the current through the source.
    close(one(plot, "transfer_function"), 1.0 / 3000.0 / 3.0, 1e-9);
    close(one(plot, "v1#input_impedance"), 3000.0, 1e-9);
    close(one(plot, "vm#output_impedance"), 6750.0, 1e-9);
    let plot = &run.plots[1];
    assert_eq!(plot.info.signals[0].unit, Unit::Ohm);
    close(one(plot, "transfer_function"), 2000.0, 1e-9);
    close(one(plot, "i1#input_impedance"), 1000.0, 1e-9);
    close(one(plot, "output_impedance_at_v(x)"), 1000.0, 1e-9);
    // Its own current: it flows into the source at its positive end.
    close(one(&run.plots[2], "transfer_function"), -1.0 / 6750.0, 1e-9);
}

/// Rule 4.5: no current means a resistance without end, not a large number.
#[test]
fn what_draws_no_current_has_an_infinite_resistance() {
    // Two currents into the source that add up to nothing but their rounding.
    let dust = run("v1 a 0 1\nr1 a b 3\nr2 a c 13.1\nr3 b c 11.3\nr4 b d 1234.5\nr5 c d 0.1\nr6 a d 7.7\n.tf v(b) v1");
    assert_eq!(one(&dust.plots[0], "v1#input_impedance"), f64::INFINITY);
    let run = run(&format!("{INVERTER}\nv3 g 0 1\nrg g h 1k\nm3 out h 0 0 n l=1u w=1u\n.tf v(out) vin\n.tf v(out) v3"));
    assert_eq!(one(&run.plots[0], "vin#input_impedance"), f64::INFINITY);
    assert_eq!(one(&run.plots[1], "v3#input_impedance"), f64::INFINITY);
    assert!(one(&run.plots[0], "output_impedance_at_v(out)").is_finite());
}

/// Coefficients that take each other away, but for rounding, leave no pole.
#[test]
fn rounding_in_a_transfer_function_makes_no_pole() {
    let run = run("v1 a 0 1\nr1 a 0 1\ne1 b 0 laplace {v(a)}={1/(1+s*0.1+s*0.2-s*0.3)}\n.pz a 0 b 0 vol pol");
    assert!(run.notes.iter().any(|n| n.contains("there are no poles")), "{:?}", run.notes);
}

/// A sweep holds an integral over time at zero, and so does its slope.
#[test]
fn an_integral_does_not_move_with_a_direct_voltage() {
    let run = run("v1 a 0 1\nr1 a b 1k\nb1 x 0 v=3*v(b)+idt(v(b))\nr2 x b 1k\n.tf v(x) v1\n.dc v1 0 2 1");
    let v = run.plots[1].signal("x").unwrap();
    close(one(&run.plots[0], "transfer_function"), v[2] - v[1], 1e-6);
}

/// Rule 4.6: where only charges decide, there is no answer for direct current; for the rest of the
/// circuit there is.
#[test]
fn a_level_that_is_open_has_no_transfer_function() {
    let deck = "v1 in 0 1\nr1 in out 1k\nr2 out 0 1k\nc1 out x 1p\nc2 x 0 1p\ni1 x y 0\nr3 x y 1k";
    let e = refused(&format!("{deck}\n.tf v(x) v1"));
    assert!(e.contains("'.tf': direct current leaves the level of v("), "{e}");
    assert!(e.contains("open, so no transfer function is given"), "{e}");
    // Within the island, and beside it.
    let run = run(&format!("{deck}\n.tf v(x,y) i1\n.tf v(out) v1"));
    close(one(&run.plots[0], "transfer_function"), -1000.0, 1e-9);
    close(one(&run.plots[1], "transfer_function"), 0.5, 1e-9);
    // Its source feeds the island.
    let e = refused("i1 0 x 0\nc2 x 0 1p\nv1 in 0 1\nr1 in 0 1k\n.tf v(in) i1");
    assert!(e.contains("v(x)"), "{e}");
}

/// Rule 4.7: `.print tf`, and expressions with these names.
#[test]
fn a_transfer_function_is_printed() {
    let design = design("v1 in 0 3\nr1 in out 1k\nr2 out 0 2k\n.tf v(in, out) v1\n.print tf all\n\
                         .print tf output_impedance_at_v(in, out) v1#input_impedance*2");
    let outcome = design.unwrap().simulate(&Rules::default(), &mut Control::default()).unwrap();
    let step = &outcome.steps[0];
    assert!(step.run.as_ref().unwrap().warnings.is_empty(), "{:?}", step.run.as_ref().unwrap().warnings);
    let columns = |k: usize| step.tables[k].columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>();
    assert_eq!(columns(0), ["transfer_function", "output_impedance_at_v(in,out)", "v1#input_impedance"]);
    assert_eq!(step.tables[1].columns.len(), 2);
    close(step.tables[1].columns[1].values.at(0)[0], 6000.0, 1e-9);
    assert_eq!(step.names, ["tf1"]);
}

#[test]
fn a_transfer_function_that_makes_no_sense_is_refused() {
    let deck = "v1 a 0 1\nr1 a 0 1k";
    for (card, why) in [
        (".tf v(a)", "'.tf' needs an output and a source, as in '.tf v(out) vin'"),
        (".tf v(a) v1 v1", "'.tf' needs an output and a source, as in '.tf v(out) vin'"),
        (".tf vdb(a) v1", "'.tf': the output must be v(node), v(node,node) or i(voltage source)"),
        (".tf i(r1) v1", "'.tf': the output must be v(node), v(node,node) or i(voltage source)"),
        (".tf v(a) r1", "'.tf': 'r1' is not an independent source"),
        (".tf v(b) v1", "nothing is connected to a node 'b'"),
        (".tf v(a) v2", "there is no element 'v2'"),
    ] {
        let e = refused(&format!("{deck}\n{card}"));
        assert!(e.contains(why), "{card}: {e}");
    }
}

// ---- .sens

/// Rules 4.9 and 4.10: the names, the units, and what `_m` and `_scale` are.
#[test]
fn a_resistor_and_a_current_source_have_the_sensitivities_of_ohms_law() {
    let run = run("i1 0 a 42m\nr1 a 0 1k\n.sens v(a)");
    let plot = &run.plots[0];
    assert_eq!((plot.info.name.as_str(), plot.info.complex), ("Sensitivity Analysis", false));
    let names: Vec<&str> = plot.info.signals.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["i1", "i1_m", "r1", "r1_m", "r1_scale"]);
    for (name, wanted) in [("r1", 0.042), ("r1_m", -42.0), ("r1_scale", 42.0), ("i1", 1000.0), ("i1_m", 42.0)] {
        close(one(plot, name), wanted, 1e-12);
    }
}

/// Rule 4.11 in closed form, with several copies, one of no ohms, one that is not there and one with
/// a temperature coefficient.
#[test]
fn sensitivities_at_rest_are_exact() {
    let run = run(".options temp=77\nv1 in 0 6\nr1 in a 1k m=2 tc1=0.01\nr2 a b 3k\nr3 b 0 0\nr4 a 0 6k m=0\n.sens v(a)\n.sens i(v1)");
    // 750 Ohm at 77 degrees, then 3 kOhm: 4.8 V at 1.6 mA.
    let plot = &run.plots[0];
    close(one(plot, "v1"), 0.8, 1e-12);
    // d(6 * 3000 / (3000 + r)) / dr = -1.28e-3 for r, and three quarters of that for r1.
    close(one(plot, "r1"), -1.28e-3 * 0.75, 1e-12);
    close(one(plot, "r1_scale"), -0.96, 1e-12);
    close(one(plot, "r1_m"), 0.48, 1e-12);
    close(one(plot, "r2"), 3.2e-4, 1e-12);
    // It counts as much as the one in series with it, though it has no ohms.
    close(one(plot, "r3"), 3.2e-4, 1e-9);
    assert!(one(plot, "r3_scale").abs() < 1e-12);
    // A copy of what is not there would draw 0.8 mA through 600 Ohm.
    assert_eq!([one(plot, "r4"), one(plot, "r4_scale")], [0.0, 0.0]);
    close(one(plot, "r4_m"), -0.8e-3 * 600.0, 1e-12);
    // The current into the source at its positive end.
    close(one(&run.plots[1], "v1"), -1.0 / 3750.0, 1e-12);
    close(one(&run.plots[1], "r2"), 6.0 / 3750.0 / 3750.0, 1e-12);
}

/// Rule 4.11 around a transistor: the same as moving each value, and as `.tf` for the source.
#[test]
fn sensitivities_of_a_stage_are_those_of_its_operating_point() {
    let tight = ".options reltol=1e-6 vntol=1e-9 abstol=1e-15";
    let base = run(&format!("{STAGE}\n{tight}\n.sens v(c)\n.tf v(c) v1"));
    let plot = &base.plots[0];
    // What ngspice 47 finds.
    for (name, wanted) in [("r1", 1.816995e-5), ("r2", -8.60465e-5), ("rc", -2.38074e-4), ("re", 6.258485e-4), ("v1", 0.5646716)] {
        close(one(plot, name), wanted, 1e-4);
    }
    close(one(plot, "v1"), one(&base.plots[1], "transfer_function"), 1e-12);
    for (name, line, value) in [
        ("r1", "r1 in b 100k", 100e3),
        ("r2", "r2 b 0 20k", 20e3),
        ("rc", "rc in c 2k", 2e3),
        ("re", "re e 0 500", 500.0),
        ("v1", "v1 in 0 dc 5", 5.0),
    ] {
        let start = line.rsplit_once(' ').unwrap().0;
        let moved = |by: f64| {
            let deck = STAGE.replace(line, &format!("{start} {}", value * (1.0 + by)));
            assert_ne!(deck, STAGE);
            run(&format!("{deck}\n{tight}\n.op")).plots[0].signal("c").unwrap()[0]
        };
        close(one(plot, name), (moved(1e-4) - moved(-1e-4)) / (2e-4 * value), 1e-4);
    }
    // Rule 4.12.
    assert!(base.notes.contains(&"sens: no sensitivities are given for the parameters of 1 device and its model (q1)".to_string()), "{:?}", base.notes);
}

#[test]
fn only_some_of_many_devices_are_named() {
    let diodes: String = (1..18).map(|k| format!("d{k} a 0 dd\n")).collect();
    let run = run(&format!("v1 a 0 0.1\n{diodes}.model dd d\n.sens i(v1)"));
    assert_eq!(run.notes, ["sens: no sensitivities are given for the parameters of 17 devices and their models (d1, d2, d3, d4, d5 and 12 more)"]);
}

/// Rules 4.9 and 4.13: over frequency, complex, against moving each value in `.ac`. The coils are
/// coupled, and the factor stays when one of them changes.
#[test]
fn sensitivities_over_frequency_are_those_of_each_value() {
    let deck = "v1 in 0 ac 2 30\nr1 in a 50 m=2\nl1 a 0 1m m=2\nl2 b 0 4m tc1=0.001\nk1 l1 l2 0.7\nr2 b out 100 ac=300\nc1 out 0 1u m=3\n\
                e1 x 0 out 0 2\nr3 x y 1k\nl3 y 0 10m\ni1 0 out ac 3m\nf1 0 out v1 0.1\nr5 y z 0.5m\nr6 z 0 200\n.options temp=47";
    let sweep = "dec 4 100 1.0001e4";
    let base = run(&format!("{deck}\n.sens v(y, a) ac {sweep}"));
    let plot = &base.plots[0];
    assert!(plot.info.complex && plot.info.signals[0].name == "frequency" && plot.points() == 9);
    let y = |deck: &str| {
        let run = run(&format!("{deck}\n.ac {sweep}"));
        let part = |name: &str| run.plots[0].signal(name).unwrap().to_vec();
        part("y").iter().zip(&part("a")).map(|(y, a)| y - a).collect::<Vec<f64>>()
    };
    let cases = [
        ("r1", "50 m=2", 50.0, " m=2"),
        ("r1_m", "50 m=2", 2.0, "50 m="),
        ("l1", "1m m=2", 1e-3, " m=2"),
        ("l1_m", "1m m=2", 2.0, "1m m="),
        ("l2", "4m tc1", 4e-3, " tc1"),
        ("r2_ac", "100 ac=300", 300.0, "100 ac="),
        ("c1", "1u m=3", 1e-6, " m=3"),
        ("c1_m", "1u m=3", 3.0, "1u m="),
        ("r3", "x y 1k", 1e3, "x y "),
        ("l3", "y 0 10m", 1e-2, "y 0 "),
        ("r5", "y z 0.5m", 5e-4, "y z "),
        ("v1_acmag", "ac 2 30", 2.0, " 30"),
        ("i1_acmag", "ac 3m", 3e-3, "ac "),
    ];
    for (name, text, value, rest) in cases {
        let moved = |by: f64| {
            let value = value * (1.0 + by);
            let line = match (name, rest) {
                ("v1_acmag", _) => format!("ac {value} 30"),
                _ if rest.starts_with(' ') => format!("{value}{rest}"),
                _ => format!("{rest}{value}"),
            };
            assert!(deck.contains(text), "{text}");
            y(&deck.replacen(text, &line, 1))
        };
        // Half a milliohm in series with 1.2 kOhm: a small part of it is lost in rounding.
        let by = if name == "r5" { 0.9 } else { 1e-4 };
        let (up, down) = (moved(by), moved(-by));
        let found = plot.signal(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(found.len(), up.len());
        let largest = found.iter().fold(0.0, |m: f64, v| m.max(v.abs()));
        for ((f, up), down) in found.iter().zip(&up).zip(&down) {
            let wanted = (up - down) / (2.0 * by * value);
            assert!((f - wanted).abs() < 1e-6 * largest, "{name}: {f:e} instead of {wanted:e}");
        }
    }
    // The value for direct current moves no signal; the scale is that of the other.
    assert!(plot.signal("r2").unwrap().iter().all(|v| *v == 0.0));
    let [ac, scale] = ["r2_ac", "r2_scale"].map(|name| plot.signal(name).unwrap());
    ac.iter().zip(scale).for_each(|(a, s)| close(*s, 300.0 * a, 1e-12));
}

/// Rule 4.13.
#[test]
fn sensitivities_over_frequency_need_a_linear_circuit() {
    let e = refused(&format!("{STAGE}\nd1 c 0 dd\n.model dd d\n.sens v(c) ac dec 1 1 10"));
    assert_eq!(
        e,
        "'.sens' with 'ac': the circuit has devices whose operating point the elements move (q1, d1), and that part is not \
         built: 'ac' sensitivities are given for circuits of R, C, L, linear controlled sources and independent sources"
    );
}

/// Rule 4.8: Xyce's card of the same name asks for something else and is left out as before.
#[test]
fn the_card_of_xyce_is_left_out() {
    for card in [".sens param=r1:r", ".sens acobjfunc={v(a)}", ".sens objfunc={v(a)} param=r1:r", ".sens objvars = a param=r1"] {
        let run = run(&format!("v1 a 0 1\nr1 a 0 1k\n{card}\n.op"));
        assert_eq!(run.warnings, ["deck.cir:4: '.sens' is not supported: ignored"]);
        assert_eq!(run.plots.len(), 1);
    }
    // A node may have such a name.
    assert_eq!(run("v1 param 0 1\nr1 param 0 1k\n.sens v(param)").plots.len(), 1);
    let deck = "v1 a 0 1\nr1 a 0 1k";
    let form = "'.sens' needs an output, as in '.sens v(out)' or '.sens v(out) ac dec 10 1 1meg'";
    for (card, why) in [
        (".sens", form),
        (".sens v(a) v1", form),
        (".sens v(a) ac dec 10 1", form),
        (".sens v(a) ac dex 10 1 10", "expected 'dec', 'oct' or 'lin', not 'dex'"),
        (".sens r1", "'.sens': the output must be v(node), v(node,node) or i(voltage source)"),
    ] {
        let e = refused(&format!("{deck}\n{card}"));
        assert!(e.contains(why), "{card}: {e}");
    }
}

// ---- .pz

/// The poles or the zeros of a plot, in its order.
fn places(plot: &Plot, what: &str) -> Vec<C64> {
    assert!(plot.info.complex);
    let ours = |name: &str| name.strip_prefix(what).is_some_and(|rest| rest.starts_with('('));
    let all: Vec<(&str, C64)> = plot.info.signals.iter().zip(&plot.columns).filter(|(s, _)| ours(&s.name)).map(|(s, c)| (s.name.as_str(), C64::new(c[0], c[1]))).collect();
    for (k, (name, _)) in all.iter().enumerate() {
        assert_eq!(*name, format!("{what}({})", k + 1));
    }
    all.into_iter().map(|(_, s)| s).collect()
}

#[track_caller]
fn are(found: &[C64], wanted: &[(f64, f64)], part: f64) {
    assert_eq!(found.len(), wanted.len(), "{found:?}");
    for (s, &(re, im)) in found.iter().zip(wanted) {
        let w = C64::new(re, im);
        assert!((*s - w).abs() <= part * w.abs(), "{s:?} instead of {w:?}");
        // What does not oscillate is exactly real.
        assert_eq!(s.im == 0.0, im == 0.0, "{s:?}");
    }
}

/// Rules 4.14, 4.16, 4.20 and 4.23: poles in closed form, their names, unit and order.
#[test]
fn stages_that_do_not_load_each_other_keep_their_poles() {
    let stages = "v1 in 0 1\nr1 in a 1k\nc1 a 0 0.02p\ne1 b 0 a 0 2\nr2 b c 1k\nc2 c 0 10p\ne2 d 0 c 0 3\nr3 d out 1k\nc3 out 0 1.25p";
    let run = run(&format!("{stages}\n.pz in 0 out 0 vol pz\n.pz in 0 out 0 vol pol\n.pz in 0 out 0 vol zer"));
    let plot = &run.plots[0];
    assert_eq!((plot.info.name.as_str(), plot.info.signals[0].unit.symbol()), ("Pole-Zero Analysis", "rad/s"));
    are(&places(plot, "pole"), &[(-1e8, 0.0), (-8e8, 0.0), (-5e10, 0.0)], 1e-9);
    // There are no zeros, and with those alone there is nothing to list.
    assert_eq!((run.plots.len(), places(plot, "zero").len()), (2, 0));
    assert_eq!(places(&run.plots[1], "pole"), places(plot, "pole"));
    assert_eq!(run.notes, ["pz: there are no zeros"; 2]);
}

#[test]
fn a_tank_with_losses_has_the_roots_of_its_polynomial() {
    // 1e-9 s^2 + 1.0001e-3 s + 1.1 = 0
    let real = run("v1 in 0 0\nr1 in a 1k\nl1 a out 1m\nc1 out 0 1u\nr2 out 0 10k\n.pz in 0 out 0 vol pol");
    let half = 1.0001e-3 / 2e-9;
    let root = (half * half - 1.1e9_f64).sqrt();
    are(&places(&real.plots[0], "pole"), &[(-(1.1e9 / (half + root)), 0.0), (-(half + root), 0.0)], 1e-9);
    // Without the resistor in front, a pair with the positive imaginary part first.
    let pair = run("r1 in a 1\nl1 a out 1m\nc1 out 0 1u\n.pz in 0 out 0 vol pol");
    let rate: f64 = 1.0 / 2e-3;
    let im = (1e9 - rate * rate).sqrt();
    are(&places(&pair.plots[0], "pole"), &[(-rate, im), (-rate, -im)], 1e-9);
}

/// An ideal integrator with 1 GOhm across it, and a tank whose only loss is that resistor.
#[test]
fn slow_and_fast_poles_are_found_together() {
    let run = run("v1 in 0 0\ng1 0 x in 0 1m\nc1 x 0 1n\nl1 x y 1m\nc2 y 0 1n\nr9 y 0 1g\n.pz in 0 y 0 vol pz");
    let im = (2e12_f64).sqrt();
    are(&places(&run.plots[0], "pole"), &[(-0.5, 0.0), (-0.25, im), (-0.25, -im)], 1e-9);
}

/// Rule 4.16 for zeros, one of them at zero, and the input as a current.
#[test]
fn zeros_are_found_where_nothing_comes_through() {
    // s^2 C1 C2 R1 R2 + s (C1 + C2) R1 + 1 = 0 for a bridged T: a resistor in the shunt.
    let bridged = "r1 x 0 1k\nr2 in out 100k\nc1 in x 1n\nc2 x out 1n\nr3 out 0 1k";
    let volts = run(&format!("{bridged}\n.pz in 0 out 0 vol pz"));
    let (re, size) = (2e-9 * 1e3 / 2e-10, 1e10_f64);
    let im = (size - re * re).sqrt();
    are(&places(&volts.plots[0], "zero"), &[(-re, im), (-re, -im)], 1e-9);
    // Only a zero at zero is exactly there.
    let high = run("c1 in out 1n\nr1 out 0 1k\n.pz in 0 out 0 vol pz\n.pz in 0 out 0 cur pz");
    are(&places(&high.plots[0], "pole"), &[(-1e6, 0.0)], 1e-9);
    assert_eq!(places(&high.plots[0], "zero"), [C64::ZERO]);
    // A current charges the capacitor without end, and the output does not see it.
    assert_eq!([places(&high.plots[1], "pole"), places(&high.plots[1], "zero")], [[C64::ZERO], [C64::ZERO]]);
    let parallel = run("c1 in 0 1n\nr1 in 0 1k\n.pz in 0 in 0 cur pz\n.pz 0 in in 0 cur pz");
    are(&places(&parallel.plots[0], "pole"), &[(-1e6, 0.0)], 1e-9);
    assert_eq!(places(&parallel.plots[1], "pole"), places(&parallel.plots[0], "pole"));
}

/// Three poles in one place are only as sharp as the third root of the rounding.
#[test]
fn a_triple_pole_is_listed_three_times() {
    let run = run("v1 in 0 1\nr1 in a 1k\nc1 a 0 1n\ne1 b 0 a 0 1\nr2 b c 1k\nc2 c 0 1n\ne2 d 0 c 0 1\nr3 d out 1k\nc3 out 0 1n\n.pz in 0 out 0 vol pol");
    let found = places(&run.plots[0], "pole");
    assert_eq!(found.len(), 3);
    assert!(found.iter().all(|s| (*s - C64::from(-1e6)).abs() < 1e-4 * 1e6), "{found:?}");
}

/// Isolated stages one behind the other, each with a gain, a pole of its own at `-1e9 / c` rad/s, and with
/// `lead` a zero there instead, where the poles lie far apart.
fn chain(sizes: &[f64], gain: f64, lead: bool) -> String {
    let stage = |(k, c): (usize, &f64)| {
        let i = k + 1;
        if lead {
            format!("e{i} m{i} 0 n{k} 0 {gain}\nr{i} m{i} n{i} 1k\nc{i} m{i} n{i} {c}p\nrq{i} n{i} 0 {}\n", 1000.0 / (3 + 2 * k) as f64)
        } else {
            format!("g{i} n{i} 0 n{k} 0 {}\nr{i} n{i} 0 1k\nc{i} n{i} 0 {c}p\n", gain / 1e3)
        }
    };
    let what = if lead { "zer" } else { "pol" };
    format!("v1 n0 0 1\n{}.pz n0 0 n{} 0 vol {what}", sizes.iter().enumerate().map(stage).collect::<String>(), sizes.len())
}

/// `n` capacitors, each larger than the one before by this part of the first.
fn graded(n: usize, by: f64) -> Vec<f64> {
    (1..=n).map(|k| 1.0 + by * k as f64).collect()
}

/// What the manual promises for every list: right to a thousandth. In the wrong ones that were listed once,
/// equal and unequal stages were up to 28 % off.
#[test]
fn poles_and_zeros_that_are_listed_are_right() {
    for (sizes, part) in [
        (graded(2, 0.0), 1e-7), (graded(3, 0.0), 1e-4), (graded(4, 0.0), 1e-3), (graded(4, 1e-3), 1e-9), (graded(6, 0.01), 1e-9),
        (graded(12, 0.05), 1e-9), (graded(15, 0.1), 1e-9),
    ] {
        for (gain, lead) in [(1.0, false), (10.0, false), (100.0, false), (10.0, true)] {
            let deck = chain(&sizes, gain, lead);
            let found = places(&run(&deck).plots[0], if lead { "zero" } else { "pole" });
            assert_eq!(found.len(), sizes.len());
            for c in &sizes {
                let wanted = C64::from(-1e9 / c);
                assert!(found.iter().any(|s| (*s - wanted).abs() < part * 1e9), "{wanted:?} in {found:?}\n{deck}");
            }
            for s in &found {
                assert!(sizes.iter().any(|c| (*s - C64::from(-1e9 / c)).abs() < part * 1e9), "{s:?}\n{deck}");
            }
        }
    }
}

/// The other side: the equations do not say where they are, so there is no list.
#[test]
fn poles_and_zeros_that_rounding_hides_are_refused() {
    for sizes in [graded(8, 0.0), graded(12, 0.0), graded(20, 0.0), graded(25, 0.0), graded(8, 1e-3), graded(12, 0.01), graded(20, 0.05)] {
        for (gain, lead) in [(1.0, false), (10.0, false), (10.0, true)] {
            let e = refused(&chain(&sizes, gain, lead));
            let what = if lead { "zeros" } else { "poles" };
            assert!(e.contains(&format!("'.pz': rounding hides where the {what} near (-")) && e.contains("and more than 0.1 % is not listed"), "{sizes:?}: {e}");
        }
    }
    // One stage of five a little slower: listed once with 0.112 % at the farthest.
    let e = refused(&chain(&[1.0, 1.0, 1.001, 1.0, 1.0], 10.0, false));
    assert!(e.contains(": 5 lie there together"), "{e}");
    // The place, how many and how far: 22 % was the farthest from -1e9 rad/s.
    let e = refused(&chain(&graded(20, 0.0), 10.0, false));
    assert!(e.contains("near (-1.0") && e.contains(": 20 lie there together, any of them may be off by 3"), "{e}");
}

/// Many frequencies in one place that do not depend on each other are known as well as one alone.
#[test]
fn an_array_of_equal_cells_keeps_its_poles() {
    for by in [0.0, 5e-8, 1e-5] {
        let cells: String = (0..64).map(|k| format!("r{k} a b{k} 1k\nc{k} b{k} 0 {}p\n", 1.0 + by * k as f64)).collect();
        let run = run(&format!("v1 a 0 1\n{cells}.pz a 0 b3 0 vol pz"));
        let (poles, zeros) = (places(&run.plots[0], "pole"), places(&run.plots[0], "zero"));
        assert_eq!((poles.len(), zeros.len()), (64, 63));
        for (k, s) in poles.iter().rev().enumerate() {
            let wanted = -1e9 / (1.0 + by * k as f64);
            assert!((*s - C64::from(wanted)).abs() < 1e-9 * 1e9, "{s:?} instead of {wanted:e}");
        }
    }
}

/// Ten nodes that leak 1e-12 S behind 1e-2 S: what they discharge with is known to a millionth and no better,
/// and close to it a pivot is exactly zero. Still they are listed.
#[test]
fn slow_nodes_behind_small_resistors_are_listed() {
    let nodes: String = (0..10).map(|k| format!("ra{k} a{k} b{k} 100\nca{k} a{k} 0 10f\ncb{k} b{k} 0 10f\nrb{k} b{k} 0 1t\n")).collect();
    let run = run(&format!("v1 in 0 1\nr1 in out 1k\nc1 out 0 1p\n{nodes}.pz in 0 out 0 vol pol"));
    let poles = places(&run.plots[0], "pole");
    assert_eq!(poles.len(), 21);
    assert!(poles[..10].iter().all(|s| (*s - C64::from(-50.0)).abs() < 1e-3 * 50.0), "{poles:?}");
}

/// Rule 4.21: what the output does not see is a pole of the circuit all the same, and a zero.
#[test]
fn a_pole_that_the_output_does_not_see_is_listed_twice() {
    let run = run("v1 in 0 1\nr1 in a 1k\nc1 a 0 1n\nr2 in b 1k\nc2 b 0 3n\n.pz in 0 a 0 vol pz");
    are(&places(&run.plots[0], "pole"), &[(-1e6 / 3.0, 0.0), (-1e6, 0.0)], 1e-9);
    are(&places(&run.plots[0], "zero"), &[(-1e6 / 3.0, 0.0)], 1e-9);
}

/// Rule 4.17: the poles of a ladder of equal sections, in closed form.
#[test]
fn a_ladder_has_all_its_poles() {
    const N: usize = 200;
    let ladder: String = (1..=N).map(|k| format!("r{k} n{} n{k} 1k\nc{k} n{k} 0 1p\n", k - 1)).collect();
    let run = run(&format!("v1 n0 0 1\n{ladder}.pz n0 0 n{N} 0 vol pol"));
    let found = places(&run.plots[0], "pole");
    assert_eq!(found.len(), N);
    for (k, s) in found.iter().enumerate() {
        // (1 - cos x) without a difference of what is almost equal.
        let half = sumac_num::real::sin((2 * k + 1) as f64 * std::f64::consts::PI / (2 * (2 * N + 1)) as f64);
        let wanted = -4e9 * half * half;
        assert!(s.im == 0.0 && (s.re - wanted).abs() < 1e-8 * wanted.abs(), "{k}: {s:?} instead of {wanted:e}");
    }
}

/// Rule 4.18: the poles, the zeros and one value are the whole response.
#[track_caller]
fn rebuilds_its_response(lines: &str, input: &str, output: &str, from: f64) {
    let run = run(&format!("{lines}\n.pz {input} 0 {output} 0 vol pz\n.ac dec 5 {from:e} {:e}", from * 1.0001e6));
    let (poles, zeros) = (places(&run.plots[0], "pole"), places(&run.plots[0], "zero"));
    let ac = &run.plots[1];
    let (f, v) = (ac.signal("frequency").unwrap(), ac.signal(output).unwrap());
    let h: Vec<(C64, C64)> = f.chunks(2).zip(v.chunks(2)).map(|(f, v)| (C64::new(0.0, std::f64::consts::TAU * f[0]), C64::new(v[0], v[1]))).collect();
    assert_eq!(h.len(), 31);
    // Factor by factor, relative to the first frequency.
    for (s, h1) in &h {
        let part = |all: &[C64]| all.iter().fold(C64::ONE, |x, p| x * (*s - *p) / (h[0].0 - *p));
        let built = h[0].1 * part(&zeros) / part(&poles);
        assert!((built - *h1).abs() < 1e-6 * h1.abs(), "at {s:?}: {built:?} instead of {h1:?}");
    }
}

/// Two stages with a Miller capacitor and its resistor, at a gain of ten.
const OPAMP: &str = "vcc vcc 0 5\nvee vee 0 -5\nvin in 0 0.1 ac 1\nq1 c1 fb e qn\nq2 c2 in e qn\nq3 c1 c1 vcc qp\nq4 c2 c1 vcc qp\n\
                     it e vee 20u\nq5 out c2 vcc qp\nr5 out vee 20k\ncm c2 z 10p\nrz z out 500\nrf out fb 10k\nrg fb 0 1.1k\ncl out 0 50p\n\
                     .model qn npn(bf=150 is=1e-16 vaf=80 cje=0.5p cjc=0.3p tf=0.2n)\n.model qp pnp(bf=60 is=1e-16 vaf=50 cje=0.5p cjc=0.4p tf=2n)";

#[test]
fn poles_and_zeros_are_the_whole_response() {
    let stage = STAGE.replace("vaf=50)", "vaf=50 cje=1p cjc=0.5p tf=0.1n)") + "\ncl c 0 10p";
    rebuilds_its_response(&stage, "in", "c", 1e3);
    let run = run(&format!("{stage}\n.pz in 0 c 0 vol pz"));
    // What ngspice 47 finds.
    are(&places(&run.plots[0], "pole"), &[(-5.80185e3, 0.0), (-1.45891e7, 0.0), (-1.76417e8, 0.0)], 1e-4);
    are(&places(&run.plots[0], "zero"), &[(1.249265e4, 0.0), (1.380890e7, 0.0)], 1e-4);
    rebuilds_its_response("v1 in 0 ac 1\nr1 in a 1k\nl1 a out 1m\nc1 out 0 1u\nr2 out 0 10k", "in", "out", 1.0);
    rebuilds_its_response(OPAMP, "in", "out", 1e3);
}

/// Rule 4.15: the `ac=` of a resistor counts, as in `.ac`.
#[test]
fn poles_are_those_of_small_signals() {
    let run = run("v1 in 0 1\nr1 in out 1k ac=2k\nc1 out 0 1n\n.pz in 0 out 0 vol pol");
    are(&places(&run.plots[0], "pole"), &[(-5e5, 0.0)], 1e-12);
}

/// Rule 4.19: what grows is what the test of an operating point finds.
#[test]
fn an_oscillator_has_two_poles_that_grow() {
    let deck = "vcc vcc 0 5\nrb1 vcc b 22k\nrb2 b 0 10k\ncb b 0 10n\nq1 c b e qn\nlc vcc c 1u\nrl vcc c 5k\nc1 c e 300p\nc2 e 0 1.5n\nre e 0 1k\n\
                .model qn npn(is=1e-15 bf=150 vaf=100 cje=5p cjc=2p tf=0.3n)";
    let design = design(&format!("{deck}\n.pz vcc 0 c 0 vol pol")).unwrap();
    let modes = design.simulation().unwrap().stability().unwrap();
    let run = design.run().unwrap();
    let grow: Vec<C64> = places(&run.plots[0], "pole").into_iter().filter(|s| s.re > 0.0).collect();
    assert_eq!((modes.count, modes.modes.len(), grow.len()), (Some(2), 1, 2));
    let im = std::f64::consts::TAU * modes.modes[0].frequency;
    are(&grow, &[(modes.modes[0].rate, im), (modes.modes[0].rate, -im)], 1e-8);
}

/// Rule 4.23: `pole(1)` is the name of a vector, unless a plot has none and somebody has a function
/// of that name.
#[test]
fn poles_have_names_in_expressions() {
    let deck = "v1 in 0 1\nr1 in out 1k\nc1 out 0 1n\nc2 in out 1n";
    let said = |block: &str| -> Vec<String> {
        let design = design(&format!("{deck}\n.control\n{block}\n.endc")).unwrap();
        let outcome = design.simulate(&Rules::default(), &mut Control::default()).unwrap();
        outcome.steps[0].output.iter().map(|l| l.text.clone()).collect()
    };
    let block = "pz in 0 out 0 vol pz\necho $curplot\nlet x = abs(pole(1)/-5e5 - 1) < 1e-9\nprint x\nprint zero(1) + 1 pz1.pole(1)";
    let lines = said(block);
    assert_eq!(lines[..2], ["pz1", "x = 1.000000e+00"]);
    assert!(lines[2].starts_with("zero(1) + 1 = -9.99999e+05,") && lines[3].starts_with("pz1.pole(1) = -5.00000e+05,"), "{lines:?}");
    assert_eq!(said("define pole(n) 2*n\nprint pole(3)"), ["pole(3) = 6.000000e+00"]);
    let table = run(&format!("{deck}\n.pz in 0 out 0 vol pz\n.print pz all"));
    assert_eq!(table.plots.len(), 1);
}

#[test]
fn poles_that_make_no_sense_are_refused() {
    let deck = "v1 in 0 1\nr1 in out 1k\nc1 out 0 1n\nr9 far 0 1k\nc9 far 0 1n";
    let form = "'.pz' needs four nodes, 'cur' or 'vol', and 'pol', 'zer' or 'pz', as in '.pz in 0 out 0 vol pz'";
    for (card, why) in [
        (".pz in 0 out 0 vol", form),
        (".pz in 0 out 0 volt pz", form),
        (".pz in 0 out 0 vol all", form),
        (".pz in 0 nowhere 0 vol pz", "nothing is connected to a node 'nowhere'"),
        (".pz in in out 0 vol pz", "'.pz': both nodes of the input are the same"),
        (".pz in 0 out out vol pz", "'.pz': both nodes of the output are the same"),
        (".pz in 0 far 0 vol pz", "'.pz': v(far) does not depend on the input"),
    ] {
        let e = refused(&format!("{deck}\n{card}"));
        assert!(e.contains(why), "{card}: {e}");
    }
    // The dense matrix has a frequency that the equations do not have there.
    let deck = "v1 in 0 1\nr0 in n0 1k\nr1 n0 n1 27397.2\nl1 n1 0 0.0229575\nr2 n1 n2 126.869\nl2 n2 0 185.469\nr3 n2 n3 124.35\n\
                c3 n3 0 5.32607e-18\nr4 n3 n4 3.52655\nc4 n4 0 3.23667e-06";
    let e = refused(&format!("{deck}\n.pz in 0 n4 0 vol pol"));
    assert!(e.contains("could not be confirmed"), "{e}");
    let long: String = (1..=1500).map(|k| format!("r{k} n{} n{k} 1k\n", k - 1)).collect();
    let e = refused(&format!("v1 n0 0 1\n{long}r0 n1500 0 1\n.pz n0 0 n1 0 vol pol"));
    assert!(e.contains("'.pz': the circuit has 1502 unknowns, and poles and zeros are found for up to 1500"), "{e}");
}

/// The capacitor, the resistor and the source that `idt()` and `ddt()` are made of are no elements
/// of the netlist.
#[test]
fn sensitivities_leave_out_the_parts_of_an_element() {
    let run = run("v1 a 0 1\nr#1 a b 1k\nr2 b 0 1k\nb1 c 0 v=ddt(v(b))+idt(v(b),0.3)+2*v(b)\n.sens v(c)");
    let names: Vec<&str> = run.plots[0].info.signals.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["v1", "r#1", "r#1_m", "r#1_scale", "r2", "r2_m", "r2_scale"]);
    assert!(run.notes.contains(&"sens: no sensitivities are given for the parameters of 1 device and its model (b1)".to_string()), "{:?}", run.notes);
}
