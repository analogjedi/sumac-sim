/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Analyses, options, initial conditions, what to save, and cards that are left
//! out with a warning.

mod common;

use common::*;
use sumac_circuit::{Analysis, Integration, Save, SweepScale, SweepTarget, Wave};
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
    // As LTspice writes it: the stop time alone, or a step of 0, which is none.
    assert_eq!(tran(".tran 5m"), (0.0, 5e-3, 0.0, None, false));
    assert_eq!(tran(".tran {2*t} uic\n.param t=1u"), (0.0, 2e-6, 0.0, None, true));
    assert_eq!(tran(".tran 0 5m"), (0.0, 5e-3, 0.0, None, false));
    assert_eq!(tran(".tran 0 5m 1m 10u uic"), (0.0, 5e-3, 1e-3, Some(1e-5), true));
}

/// Sources take the times they leave out from the step of `.tran`. Where it gives none, the edges
/// of a pulse are a tenth of the pulse or of the pause after it, and nothing else is made up.
#[test]
fn sources_without_a_step_to_go_by() {
    let edges = |wave: &str, tran: &str| {
        let c = circuit(&format!("v1 a 0 {wave}\nr1 a 0 1k\n{tran}"));
        match device(&c, "v1").source.as_ref().unwrap().wave.as_ref().unwrap() {
            Wave::Pulse { rise, fall, .. } => (*rise, *fall, c.warnings.clone()),
            other => panic!("{other:?}"),
        }
    };
    let told = |s: &str| {
        format!(
            "test.cir:2: the rise or fall time of this 'pulse' is 0 or left out, and '.tran' gives no step to take it from: \
             {s} s are used, a tenth of the pulse or of the pause after it, as in LTspice"
        )
    };
    // 1 ms on, 3 ms off; then 3 ms on, 1 ms off.
    assert_eq!(edges("pulse(0 5 0 0 0 1m 4m)", ".tran 8m"), (1e-4, 1e-4, vec![told("0.0001")]));
    assert_eq!(edges("pulse(0 5 0 0 2u 3m 4m)", ".tran 0 8m"), (1e-4, 2e-6, vec![told("0.0001")]));
    assert_eq!(edges("pulse(0 5 0 1u 2u 3m 4m)", ".tran 8m"), (1e-6, 2e-6, vec![]));
    // A pulse that never ends has no fall that matters.
    assert_eq!(edges("pulse(0 5 1u 1n)", ".tran 8m"), (1e-9, 1e-9, vec![]));
    assert_eq!(edges("pulse(0 5 0 0 0 1m 4m)", ".tran 1u 8m"), (1e-6, 1e-6, vec![]));

    let missing = |name: &str| format!("test.cir:2: this '{name}' leaves out times that follow from the step of '.tran', which gives none: write them");
    let cases = [
        ("v1 a 0 pulse(0 5)\n.tran 8m", missing("pulse")),
        ("v1 a 0 pulse(0 5 0 0 0 4m 4m)\n.tran 8m", missing("pulse")),
        ("v1 a 0 pulse(0 5 0 1u 0)\n.tran 8m", missing("pulse")),
        ("v1 a 0 exp(0 5 0 1m)\n.tran 8m", missing("exp")),
    ];
    check_errors(&cases.iter().map(|(a, b)| (*a, b.as_str())).collect::<Vec<_>>());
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
    assert_eq!(sweeps(".dc lin v1 0 1.8 0.1"), [(SweepTarget::Source(0), 0.0, 1.8, 0.1)]);
}

/// LTspice's lists, decades and octaves, alone and as one of several loops.
#[test]
fn dc_sweeps_over_a_list() {
    let sweeps = |card: &str| match analysis(card) {
        Analysis::DcList { sweeps } => sweeps.into_iter().map(|s| (s.target, s.values)).collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    let (v1, temp) = (SweepTarget::Source(0), SweepTarget::Temperature);
    assert_eq!(sweeps(".dc v1 list 1 {x*2} 5 -1\n.param x=1"), [(v1, vec![1.0, 2.0, 5.0, -1.0])]);
    assert_eq!(sweeps(".dc oct v1 1 9 1"), [(v1, vec![1.0, 2.0, 4.0, 8.0])]);
    let decades = &sweeps(".dc dec v1 0.1 10 2")[0].1;
    let root = 10f64.sqrt();
    assert_eq!(decades.len(), 5);
    for (found, expected) in decades.iter().zip([0.1, 0.1 * root, 1.0, root, 10.0]) {
        close!(*found, expected);
    }
    // A list ends where the next loop begins, and an even loop beside a list has the values that
    // it has alone.
    assert_eq!(sweeps(".dc v1 list 0 1 temp list -40 27 125"), [(v1, vec![0.0, 1.0]), (temp, vec![-40.0, 27.0, 125.0])]);
    assert_eq!(sweeps(".dc v1 0 0.3 0.1 temp list 27 85"), [(v1, vec![0.0, 0.1, 0.2, 3.0 * 0.1]), (temp, vec![27.0, 85.0])]);
    assert_eq!(sweeps(".dc v1 list 3 dec temp 1 10 1"), [(v1, vec![3.0]), (temp, vec![1.0, 10.0])]);
    assert_eq!(sweeps(".dc temp list 85 v1 2 2 0"), [(temp, vec![85.0]), (v1, vec![2.0])]);
}

/// A command of a `.control` block and a card mean the same with the same words.
#[test]
fn an_analysis_in_the_words_of_a_command() {
    let c = circuit(RC);
    for card in ["tran 1n 1u uic", "tran 5m", "dc v1 0 1 0.1", "dc v1 list 1 2 temp 0 100 50", "ac dec 10 1 1g", "op", "noise v(b, a) v1 lin 5 1 9"] {
        let words: Vec<&str> = card.split(' ').collect();
        assert_eq!(sumac_netlist::analysis(&words, &c), Ok(analysis(&format!(".{card}"))), "{card}");
    }
    assert_eq!(sumac_netlist::analysis(&["TRAN", "1N", "1U"], &c), Ok(analysis(".tran 1n 1u")));
    let wrong = |words: &[&str]| sumac_netlist::analysis(words, &c).unwrap_err();
    assert_eq!(wrong(&[]), "no analysis is named");
    assert_eq!(wrong(&["run"]), "'run' is not an analysis");
    assert_eq!(wrong(&["tran"]), "the form is 'tran step stop [start [max_step]] [uic]' or 'tran stop [uic]'");
    assert_eq!(wrong(&["tran", "1n", "x"]), "'x' is not a number");
    assert_eq!(wrong(&["dc", "v2", "0", "1", "1"]), "there is no element 'v2' (did you mean 'v1'?)");
    assert_eq!(wrong(&["dc", "r1", "0", "1", "1"]), "'r1' cannot be swept: only sources and 'temp' can");
    assert_eq!(wrong(&["op", "5"]), "unexpected '5' after 'op'");
}

#[test]
fn what_a_command_saves() {
    let c = circuit(&format!("{RC}.subckt s p\nr1 p q 1k\n.ends\nx1 b s"));
    let id = |name: &str| c.find_device(name).unwrap();
    let saves = |words: &[&str]| sumac_netlist::saves(words, &c);
    assert_eq!(saves(&["all"]), Ok(vec![Save::AllNodes]));
    let voltages = [node(&c, "a"), node(&c, "x1.q"), node(&c, "b")].map(Save::Voltage);
    assert_eq!(saves(&["V(a)", "x1.q", "v(b,", "0)"]), Ok(voltages.to_vec()));
    assert_eq!(saves(&["i(v1)", "v1#branch", "@v1[i]"]), Ok(vec![Save::Current(id("v1")); 3]));
    assert_eq!(saves(&["@r.x1.r1[p]"]), Ok(vec![Save::Internal(id("x1.r1"), "p".into())]));
    assert_eq!(saves(&["v(c)"]), Err("cannot record 'v(c)': there is no node 'c'".into()));
    assert_eq!(saves(&["@r1[i]"]), Err("cannot record '@r1[i]': 'r1' needs a source of 0 V in series that measures it".into()));
    assert_eq!(saves(&["i(r1)"]), Err("cannot record 'i(r1)': 'r1' needs a source of 0 V in series that measures it".into()));
}

/// What a block saves takes the place of what the deck saves, and a current gets its source in
/// series as it would there. `.print` still adds to it.
#[test]
fn a_variant_with_saves_and_times_of_its_own() {
    let deck = format!("{RC}.save v(a)\n.tran 1n 1u\nv2 c 0 pulse(0 1)");
    let saves = |c: &sumac_circuit::Circuit| c.saves.len();
    let plain = circuit(&deck);
    assert_eq!((saves(&plain), plain.devices.len()), (1, 4));
    let edge = |c: &sumac_circuit::Circuit| match device(c, "v2").source.as_ref().unwrap().wave {
        Some(Wave::Pulse { rise, width, .. }) => (rise, width),
        _ => panic!(),
    };
    assert_eq!(edge(&plain), (1e-9, 1e-6));
    let v = Variant { saves: Some(vec!["v(b)".into(), "i(r1)".into()]), timing: Some((2e-9, 3e-6)), ..Variant::default() };
    let c = variant(&deck, &v).unwrap();
    assert_eq!(edge(&c), (2e-9, 3e-6));
    assert_eq!(c.saves[0], Save::Voltage(node(&c, "b")));
    assert_eq!((saves(&c), c.devices.len()), (2, 5));
    assert_eq!(c.saves, circuit(&deck.replace("v(a)", "v(b) i(r1)")).saves);
    let none = Variant { saves: Some(Vec::new()), ..Variant::default() };
    assert_eq!(saves(&variant(&deck, &none).unwrap()), 0);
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
        assert!(c.warnings.is_empty(), "{cards}: {:?}", c.warnings);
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
    let c = circuit("v1 a 0 1\nr1 a 0 1\n.probe alli\n");
    assert!(c.warnings.len() == 1 && c.warnings[0].contains("name those of other devices, as i(r1)"), "{:?}", c.warnings);
    assert_eq!(saves(".print tran v(a) i(v1)"), "all i(v1)");
    assert_eq!(saves(".save v(a)\n.print tran v(b)"), "v(a) v(b)");
    assert_eq!(saves(".print ac vdb(b) vp(b)"), "all");
    // What a card looks at after the run is recorded as if `.save` had named it.
    assert_eq!(saves(".save v(a)\n.print tran par('v(b)*v(x1.q)') time"), "v(a) v(b) v(x1.q)");
    assert_eq!(saves(".save v(a)\n.meas tran x find v(b) when i(v1)='lim/2'\n.param lim=1"), "v(a) v(b) i(v1)");
    assert_eq!(saves(".meas tran x max @x1.m1[gm]\n.meas tran y param='x*2'"), "all x1.m1[gm]");
    assert_eq!(saves(".four 1k v(x1.q)\n.save i(v1)"), "v(x1.q) i(v1)");
    // A file holds signals: of an expression those that it needs.
    let c = circuit(&format!("{RC}.save v(a) d=par('gain*(v(a)-v(b))/i(v1)') par('v(q)')\n.param gain=2"));
    assert_eq!(c.saves.len(), 3);
    assert_eq!(
        c.warnings,
        [
            "test.cir:5: '.save' records signals and no expressions: for 'd=par('gain*(v(a)-v(b))/i(v1)')' it records v(a), v(b), i(v1), and '.print' or '.meas' works it out",
            "test.cir:5: cannot record 'par('v(q)')': there is no node 'q'",
        ]
    );
}

/// They are kept with their place, the parameters they name are worked out, and what the
/// circuit cannot give is noted for whoever works them out.
#[test]
fn cards_for_after_the_run() {
    let c = circuit(&format!(
        "{RC}.param lim=3 unused='1/0' other=2\n.MEAS TRAN Top when V(B)='lim/2'\n+ td=1n\n.measure ac y max v(q)\n.four 1k v(b)\n.csparam corner='lim*2' k=4\n.print dc v(b)"
    ));
    assert_eq!(c.warnings, [""; 0]);
    let cards: Vec<_> = c.after.iter().map(|c| (c.word.as_str(), c.text.as_str(), c.file.as_str(), c.line)).collect();
    assert_eq!(
        cards,
        [
            (".meas", "tran top when v(b)='lim/2' td=1n", "test.cir", 6),
            (".measure", "ac y max v(q)", "test.cir", 8),
            (".four", "1k v(b)", "test.cir", 9),
            (".print", "dc v(b)", "test.cir", 11),
        ]
    );
    let missing: Vec<_> = c.after.iter().map(|c| c.missing.clone()).collect();
    assert_eq!(missing, [vec![], vec![("v(q)".to_string(), "there is no node 'q'".to_string())], vec![], vec![]]);
    assert_eq!(c.params, [("lim".to_string(), 3.0)]);
    assert_eq!(c.csparams, [("corner".to_string(), 6.0), ("k".to_string(), 4.0)]);
    // A value given from outside counts, as everywhere.
    let v = Variant { params: vec![("lim".into(), 8.0)], ..Variant::default() };
    let c = variant(&format!("{RC}.param lim=3\n.meas tran x param='lim'\n.csparam corner='lim*2'"), &v).unwrap();
    assert_eq!((&c.params[..], &c.csparams[..]), (&[("lim".to_string(), 8.0)][..], &[("corner".to_string(), 16.0)][..]));
}

#[test]
fn cards_that_are_not_supported_are_reported() {
    let cases = [
        (".tf v(a) v1", "'.tf' is not supported: ignored"),
        (".pz a 0 b 0 vol pz", "'.pz' is not supported: ignored"),
        (".sens v(a)", "'.sens' is not supported: ignored"),
        (".disto dec 10 1 1g", "'.disto' is not supported: ignored"),
        (".option post=2", "option 'post' is not supported: ignored"),
        (".option unknown_thing", "option 'unknown_thing' is not supported: ignored"),
        (".option savecurrents", "of 'savecurrents' only the currents that a '.control' block names are recorded; name others on '.save', as in '.save all @m1[id]'"),
        (".width out=80", "'.width' is not supported: ignored"),
        (".protect", "'.protect' is not supported: ignored"),
        (".unprotect", "'.unprotect' is not supported: ignored"),
        (".pss 1 2", "'.pss' is not supported: ignored"),
        (".noise v(b) v1 dec 10 1 1g 1", "'1' at the end of '.noise' has no effect: the noise of each device on its own is not among the results, only the sum"),
        (".sp dec 1 1 1", "'.sp' is not supported: ignored"),
        (".save v(nowhere)", "cannot record 'v(nowhere)': there is no node 'nowhere'"),
        (".save i(r9)", "cannot record 'i(r9)': there is no element 'r9'"),
        (".print tran i(r9)", "cannot record 'i(r9)': there is no element 'r9'"),
        (".plot tran v(a) (0,5)", "'.plot' draws nothing here: its signals are in the results, and '--raw FILE' writes them"),
        (".print tran par('1/none')", "the parameter 'none' has no value here: unknown parameter 'nil'"),
    ];
    let cases = cases.map(|(card, message)| (format!("{RC}{card}\n.param none=nil"), format!("test.cir:5: {message}")));
    check_warnings(&cases.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>());
    check_warnings(&[(&format!("{RC}.temp 85\n.temp 27"), "test.cir:6: this '.temp' with 27 Celsius replaces the one with 85 at test.cir:5, as in ngspice")]);
}

/// `.print` and `.meas` are worked out. Nothing is seen of `.plot`, and that is told once.
#[test]
fn cards_that_show_something_say_what_to_use() {
    let cards = ".print tran v(a)\n.meas tran x avg v(a)\n.plot tran v(a)\n.print tran v(b)\n.meas tran y max v(a)\n\
                 .plot tran v(b)\n.measure tran z min v(a)";
    let told = "test.cir:7: '.plot' draws nothing here: its signals are in the results, and '--raw FILE' writes them (also at test.cir:10)";
    assert_eq!(circuit(&format!("{RC}{cards}")).warnings, [told]);
}

#[test]
fn mistakes_in_control_cards() {
    let cases = [
        (".tran", "the form is '.tran step stop [start [max_step]] [uic]' or '.tran stop [uic]'"),
        (".tran uic", "the form is '.tran step stop [start [max_step]] [uic]' or '.tran stop [uic]'"),
        (".tran 0", "the stop time of '.tran' cannot be 0"),
        (".tran 1n -1u", "the stop time of '.tran' cannot be -1e-6"),
        (".tran -1n 1u", "the step of '.tran' cannot be -1e-9"),
        (".tran 1n 1u 2u", "the start time of '.tran' cannot be 2e-6"),
        (".tran 1n 1u 0 0", "the largest step of '.tran' cannot be 0"),
        (".tran 1n 1u 0 1n 5", "the form is '.tran step stop [start [max_step]] [uic]' or '.tran stop [uic]'"),
        (".tran a b", "unknown parameter 'a'"),
        (".tran 5m startup", "'startup' on '.tran' is not supported"),
        (".tran 0 5m 0 1u steady", "'steady' on '.tran' is not supported"),
        (".tran 0 5m nodiscard uic", "'nodiscard' on '.tran' is not supported"),
        (".dc", "the form is '.dc source start stop step [source2 start2 stop2 step2]'"),
        (".dc v1 0 1", "the form is '.dc source start stop step [source2 start2 stop2 step2]'"),
        (".dc v1 0 1 0", "steps of 0 do not lead from 0 to 1"),
        (".dc v1 0 1 -0.1", "steps of -0.1 do not lead from 0 to 1"),
        (".dc v2 0 1 0.1", "there is no element 'v2' (did you mean 'v1'?)"),
        (".dc r1 0 1 0.1", "'r1' cannot be swept: only sources and 'temp' can; '.step r1' runs the deck once for each value of it"),
        (".dc rx 1k 3k 1k\n.param rx=1k", "there is no element 'rx': '.step param rx' runs the deck once for each value of the parameter"),
        (".dc v1 0 1 1 rx list 1k 2k\n.param rx=1k", "there is no element 'rx': '.step param rx' runs the deck once for each value of the parameter"),
        (".dc 5 0 1 1", "there is no element '5'"),
        (".dc v1 list", "expected values after 'list', as in '.dc v1 list 1 2 5'"),
        (".dc v1 list 1 2 v1 list 3", "'v1' is swept twice"),
        (".dc v1 list 1 2 r1 1 2", "the form is '.dc source start stop step [source2 start2 stop2 step2]'"),
        (".dc temp list 27 -300", "-300 is below absolute zero"),
        (".dc dec v1 0 10 5", "a sweep in decades starts above 0, not at 0"),
        (".dc oct v1 8 1 5", "a sweep in octaves goes up, not from 8 to 1"),
        (".dc dec v1 1 10 0.5", "the number of points cannot be 0.5"),
        (".dc dec v1 1 10 100meg", "more than 10000000 values from 1 to 10"),
        (".dc dec v1 1 10", "the form is '.dc dec source start stop points'"),
        (".dc v1 dec 5 1 10", "the form is '.dc dec source start stop points'"),
        (".dc v1 0 1 1n temp list 1 2", "more than 10000000 values in one loop"),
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
        (".temp 27 85", "this card asks for one run for each value of 'temp': simulate() does them, run() does a single one"),
        (".temp -274", "the circuit temperature cannot be -274 Celsius"),
        (".ic v(a)", "expected 'v(node) = value' after '.ic', not 'v(a)'"),
        (".ic a=1", "expected 'v(node) = value' after '.ic', not 'a=1'"),
        (".ic v(0)=1", "ground cannot be set to 1 V"),
        (".ic v(a)=x", "unknown parameter 'x'"),
        (".op 5", "unexpected '5' after '.op'"),
        (".trans 1n 1u", "unknown card '.trans' (did you mean '.tran'?)"),
        (".", "unknown card '.'"),
        // These change the circuit, so results without them would be wrong.
        (".step param x 1 2 1", "this card asks for one run for each value of 'x': simulate() does them, run() does a single one"),
        (".alter", "'.alter' is not supported"),
        (".data d", "'.data' is not supported"),
        (".hdl \"x.va\"", "'.hdl' is not supported"),
        (".alter", "'.alter' is not supported"),
        (".connect a b", "'.connect' is not supported"),
    ];
    let cases = cases.map(|(card, message)| (format!("{RC}{card}"), format!("test.cir:5: {message}")));
    check_errors(&cases.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>());
}
