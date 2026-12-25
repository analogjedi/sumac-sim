/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Analyses, options, initial conditions, what to save, and cards that are left
//! out with a warning.

mod common;

use common::*;
use sumac_circuit::{Analysis, Integration, Save, SweepScale, SweepTarget};
use sumac_netlist::Variant;

const RC: &str = "v1 a 0 dc 1 ac 1\nr1 a b 1k\nc1 b 0 1p\n";

fn analysis(card: &str) -> Analysis {
    let c = circuit(&format!("{RC}{card}"));
    assert_eq!(c.warnings, [""; 0], "{card}");
    assert_eq!(c.analyses.len(), 1, "{card}");
    c.analyses.into_iter().next().unwrap()
}

#[test]
fn analyses_are_kept_in_order() {
    let c = circuit(&format!("{RC}.op\n.ac dec 10 1 1g\n.tran 1p 1n\n.dc v1 0 1 0.1\n.op"));
    let names: Vec<String> = c.analyses.iter().map(|a| format!("{a:?}").split([' ', '{']).next().unwrap().to_string()).collect();
    assert_eq!(names, ["Op", "Ac", "Tran", "Dc", "Op"]);
}

#[test]
fn transient() {
    let tran = |card: &str| match analysis(card) {
        Analysis::Tran { step, stop, start, max_step, uic } => (step, stop, start, max_step, uic),
        other => panic!("{other:?}"),
    };
    assert_eq!(tran(".tran 1n 1u"), (1e-9, 1e-6, 0.0, None, false));
    assert_eq!(tran(".tran 1n 1u uic"), (1e-9, 1e-6, 0.0, None, true));
    assert_eq!(tran(".tran 1n 1u 10n"), (1e-9, 1e-6, 10e-9, None, false));
    assert_eq!(tran(".tran 1ns '1u' 0 {2*5p} UIC\n.param x=1"), (1e-9, 1e-6, 0.0, Some(10e-12), true));
}

#[test]
fn dc_sweeps() {
    let sweeps = |card: &str| match analysis(card) {
        Analysis::Dc { sweeps } => sweeps.iter().map(|s| (s.target, s.start, s.stop, s.step)).collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    assert_eq!(sweeps(".dc v1 0 1.8 0.1"), [(SweepTarget::Source(0), 0.0, 1.8, 0.1)]);
    assert_eq!(sweeps(".dc temp -40 125 5"), [(SweepTarget::Temperature, -40.0, 125.0, 5.0)]);
    // The first is the inner loop.
    assert_eq!(sweeps(".dc v1 1 0 -0.1 temp 0 100 50"), [(SweepTarget::Source(0), 1.0, 0.0, -0.1), (SweepTarget::Temperature, 0.0, 100.0, 50.0)]);
}

#[test]
fn small_signal() {
    let ac = |card: &str| match analysis(card) {
        Analysis::Ac { scale, points, start, stop } => (scale, points, start, stop),
        other => panic!("{other:?}"),
    };
    assert_eq!(ac(".ac dec 10 1 1g"), (SweepScale::Decade, 10, 1.0, 1e9));
    assert_eq!(ac(".ac oct 5 1k 1meg"), (SweepScale::Octave, 5, 1e3, 1e6));
    assert_eq!(ac(".ac lin 11 0 10"), (SweepScale::Linear, 11, 0.0, 10.0));
}

#[test]
fn noise() {
    let noise = |card: &str| match analysis(card) {
        Analysis::Noise { output, input, scale, points, start, stop } => (output, input, scale, points, start, stop),
        other => panic!("{other:?}"),
    };
    let (a, b) = (1, 2);
    assert_eq!(noise(".noise v(b) v1 dec 10 1 1g"), ((b, 0), 0, SweepScale::Decade, 10, 1.0, 1e9));
    assert_eq!(noise(".noise v(b,a) v1 lin 5 1 9"), ((b, a), 0, SweepScale::Linear, 5, 1.0, 9.0));
}

#[test]
fn title() {
    assert_eq!((circuit(RC).title, circuit(&format!("{RC}.title An amplifier")).title), ("title".into(), "An amplifier".into()));
}

#[test]
fn options() {
    let o = circuit(&format!("{RC}.option reltol=1e-4 vntol=1u abstol = 1p\n.options chgtol=1e-15 gmin='1e-13' trtol=1 method=gear itl1=200 itl2=60 itl4=20 temp=50 tnom=25 num_threads=3 seed=7")).options;
    assert_eq!((o.reltol, o.vntol, o.abstol, o.chgtol, o.gmin, o.trtol), (1e-4, 1e-6, 1e-12, 1e-15, 1e-13, 1.0));
    assert_eq!((o.method, o.itl1, o.itl2, o.itl4), (Integration::Gear2, 200, 60, 20));
    assert_eq!((o.temp, o.tnom, o.threads, o.seed), (50.0, 25.0, 3, 7));
    let o = circuit(&format!("{RC}.option method=trap")).options;
    assert_eq!(o, circuit(RC).options);
    for card in [".options method=trbdf2", ".option method=TRBDF2 reltol=1e-3", ".option trbdf2"] {
        assert_eq!(circuit(&format!("{RC}{card}")).options.method, Integration::TrBdf2);
    }
}

#[test]
fn a_variant_wins_over_the_netlist() {
    let v = Variant { temp: Some(85.0), seed: Some(9), ..Variant::default() };
    let c = variant(&format!("{RC}.temp 50\n.option seed=3 temp=60"), &v).unwrap();
    assert_eq!((c.options.temp, c.options.seed), (85.0, 9));
}

#[test]
fn initial_conditions() {
    let deck = "v1 a 0 1\nr1 a b 1k\nc1 b 0 1p\n.subckt s p\nr1 p q 1k\nc1 q 0 1p\n.ic v(q)=0.25\n.ends\nx1 b s\n.ic v(b)=0.5 v(x1.q) = {1/4}\n.nodeset v(a)=1 V(B)=0.4";
    let c = circuit(&deck.replace(".ic v(q)=0.25\n", ""));
    assert_eq!(c.ics, [(node(&c, "b"), 0.5), (node(&c, "x1.q"), 0.25)]);
    assert_eq!(c.nodesets, [(node(&c, "a"), 1.0), (node(&c, "b"), 0.4)]);
    // One inside a subcircuit holds for each instance.
    let c = circuit(&deck.replace(" v(x1.q) = {1/4}", ""));
    assert!(c.ics.contains(&(node(&c, "x1.q"), 0.25)));
    check_errors(&[(&format!("{RC}.ic v(nowhere)=1"), "test.cir:5: nothing is connected to a node 'nowhere'")]);
}

#[test]
fn what_to_save() {
    let saves = |cards: &str| {
        let c = circuit(&format!("{RC}.subckt s p\nr1 p q 1k\nm1 p p 0 0 n l=1 w=1\n.ends\n.model n nmos level=54\nx1 b s\n{cards}"));
        assert_eq!(c.warnings, [""; 0], "{cards}");
        let name = |s: &Save| match s {
            Save::AllNodes => "all".to_string(),
            Save::Voltage(n) => format!("v({})", c.node_name(*n)),
            Save::Current(d) => format!("i({})", c.devices[*d as usize].name),
            Save::Internal(d, what) => format!("{}[{what}]", c.devices[*d as usize].name),
        };
        c.saves.iter().map(name).collect::<Vec<_>>().join(" ")
    };
    assert_eq!(saves(""), "");
    assert_eq!(saves(".save all"), "all");
    assert_eq!(saves(".save v(a) v(x1.q) i(v1)"), "v(a) v(x1.q) i(v1)");
    assert_eq!(saves(".save a b x1.q v1#branch"), "v(a) v(b) v(x1.q) i(v1)");
    assert_eq!(saves(".save @m.x1.m1[gm] @x1.m1[vth]"), "x1.m1[gm] x1.m1[vth]");
    assert_eq!(saves(".probe v(a)"), "v(a)");
    assert_eq!(saves(".print tran v(a) i(v1)"), "all i(v1)");
    assert_eq!(saves(".save v(a)\n.print tran v(b)"), "v(a) v(b)");
    assert_eq!(saves(".print ac vdb(b) vp(b)"), "all");
    assert_eq!(saves(".plot tran v(a)"), "all");
}

#[test]
fn cards_that_are_not_supported_are_reported() {
    let cases = [
        (".measure tran x avg v(a)", "'.measure' is not supported: ignored"),
        (".meas tran x avg v(a)", "'.meas' is not supported: ignored"),
        (".four 1meg v(a)", "'.four' is not supported: ignored"),
        (".tf v(a) v1", "'.tf' is not supported: ignored"),
        (".pz a 0 b 0 vol pz", "'.pz' is not supported: ignored"),
        (".sens v(a)", "'.sens' is not supported: ignored"),
        (".disto dec 10 1 1g", "'.disto' is not supported: ignored"),
        (".control\nrun\n.param this is not read\n.endc", "'.control' blocks are not supported: skipped"),
        (".option post=2", "option 'post' is not supported: ignored"),
        (".option unknown_thing", "option 'unknown_thing' is not supported: ignored"),
        (".width out=80", "'.width' is not supported: ignored"),
        (".csparam a=1", "'.csparam' is not supported: ignored"),
        (".protect", "'.protect' is not supported: ignored"),
        (".unprotect", "'.unprotect' is not supported: ignored"),
        (".pss 1 2", "'.pss' is not supported: ignored"),
        (".sp dec 1 1 1", "'.sp' is not supported: ignored"),
        (".save v(nowhere)", "cannot record 'v(nowhere)': there is no node 'nowhere'"),
        (".print tran i(r9)", "cannot record 'i(r9)': there is no element 'r9'"),
    ];
    let cases = cases.map(|(card, message)| (format!("{RC}{card}"), format!("test.cir:5: {message}")));
    check_warnings(&cases.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>());
    check_warnings(&[(&format!("{RC}.temp 85\n.temp 27"), "test.cir:6: this '.temp' with 27 Celsius replaces the one with 85 at test.cir:5, as in ngspice")]);
}

#[test]
fn mistakes_in_control_cards() {
    let cases = [
        (".tran 1n", "the form is '.tran step stop [start [max_step]] [uic]'"),
        (".tran 1n -1u", "the stop time of '.tran' cannot be -1e-6"),
        (".tran 0 1u", "the step of '.tran' cannot be 0"),
        (".tran 1n 1u 2u", "the start time of '.tran' cannot be 2e-6"),
        (".tran 1n 1u 0 0", "the largest step of '.tran' cannot be 0"),
        (".tran 1n 1u 0 1n 5", "the form is '.tran step stop [start [max_step]] [uic]'"),
        (".tran a b", "unknown parameter 'a'"),
        (".dc", "the form is '.dc source start stop step [source2 start2 stop2 step2]'"),
        (".dc v1 0 1", "the form is '.dc source start stop step [source2 start2 stop2 step2]'"),
        (".dc v1 0 1 0", "steps of 0 do not lead from 0 to 1"),
        (".dc v1 0 1 -0.1", "steps of -0.1 do not lead from 0 to 1"),
        (".dc v2 0 1 0.1", "there is no element 'v2' (did you mean 'v1'?)"),
        (".dc r1 0 1 0.1", "'r1' cannot be swept: only sources and 'temp' can"),
        (".dc v1 0 1 0.1 v1 0 1 0.1", "'v1' is swept twice"),
        (".dc temp -300 0 10", "-300 is below absolute zero"),
        (".ac", "the form is '.ac dec|oct|lin points start stop'"),
        (".ac dec 10 0 1g", "the first frequency cannot be 0"),
        (".ac dec 10 1g 1", "the last frequency, 1, is below the first"),
        (".ac dec 0 1 1g", "the number of points cannot be 0"),
        (".ac abc 10 1 1g", "expected 'dec', 'oct' or 'lin', not 'abc'"),
        (".noise v(b) v1 dec 10 1", "the form is '.noise v(out[, ref]) source dec|oct|lin points start stop'"),
        (".noise v(b) r1 dec 10 1 1g", "'r1' is not an independent source"),
        (".noise v(x) v1 dec 10 1 1g", "nothing is connected to a node 'x'"),
        (".option reltol=0", "option 'reltol' needs a positive number, not 0"),
        (".option reltol", "option 'reltol' needs a value"),
        (".option method=euler", "unknown integration method 'euler'"),
        (".option scale=0", "option 'scale' needs a positive number, not 0"),
        (".option temp=-300", "option 'temp' needs a temperature in Celsius, not -300"),
        (".option itl1=1.5", "option 'itl1' needs a positive whole number, not 1.5"),
        (".temp", "expected a temperature after '.temp'"),
        (".temp 27 85", "only one temperature is supported: sweep it with '.dc temp' instead"),
        (".temp -274", "the circuit temperature cannot be -274 Celsius"),
        (".ic v(a)", "expected 'v(node) = value' after '.ic', not 'v(a)'"),
        (".ic a=1", "expected 'v(node) = value' after '.ic', not 'a=1'"),
        (".ic v(0)=1", "ground cannot be set to 1 V"),
        (".ic v(a)=x", "unknown parameter 'x'"),
        (".op 5", "unexpected '5' after '.op'"),
        (".trans 1n 1u", "unknown card '.trans' (did you mean '.tran'?)"),
        (".", "unknown card '.'"),
        // These change the circuit, so results without them would be wrong.
        (".step param x 1 2 1", "'.step' is not supported"),
        (".data d", "'.data' is not supported"),
        (".hdl \"x.va\"", "'.hdl' is not supported"),
        (".alter", "'.alter' is not supported"),
        (".connect a b", "'.connect' is not supported"),
    ];
    let cases = cases.map(|(card, message)| (format!("{RC}{card}"), format!("test.cir:5: {message}")));
    check_errors(&cases.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>());
}
