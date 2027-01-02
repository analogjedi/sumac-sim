/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A `.control` block, carried out on a circuit. Voltages follow from 1 V over two resistors.

use sumac::{Cancel, Control, Design, Error, ErrorKind, Line, LoadOptions, Rules, Step};
use std::path::Path;

fn design(text: &str) -> Design {
    Design::parse(text, Path::new("deck.cir"), &LoadOptions::default()).unwrap()
}

/// 1 V over 1k and `r`, with a capacitor that is charged from the start.
const DIVIDER: &str = "a divider
.param r=1k
v1 in 0 dc 1 ac 1
r1 in out 1k
r2 out 0 {r}
c1 out 0 1n
";

fn with_cards(cards: &str, block: &str) -> Result<Step, Error> {
    let text = format!("{DIVIDER}{cards}\n.control\n{block}\n.endc\n.end\n");
    let mut outcome = design(&text).simulate(&Rules { loop_limit: 1000, ..Rules::default() }, &mut Control::default())?;
    assert_eq!(outcome.steps.len(), 1);
    let step = outcome.steps.remove(0);
    assert_eq!(outcome.warnings, step.run.as_ref().unwrap().warnings);
    Ok(step)
}

fn block(text: &str) -> Step {
    with_cards("", text).unwrap()
}

fn printed(step: &Step) -> String {
    let text = |error| step.output.iter().filter(|l| l.error == error).map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
    assert_eq!((text(true).as_str(), &step.error), ("", &None));
    text(false)
}

fn output(text: &str) -> String {
    printed(&block(text))
}

/// Name, signals and points of each plot.
fn plots(step: &Step) -> Vec<(&str, usize, usize)> {
    let run = step.run.as_ref().unwrap();
    assert_eq!((run.plots.len(), run.plot_analysis.len()), (step.names.len(), step.names.len()));
    step.names.iter().zip(&run.plots).map(|(n, p)| (n.as_str(), p.info.signals.len(), p.points())).collect()
}

fn analyses(step: &Step) -> Vec<&str> {
    step.run.as_ref().unwrap().stats.analyses.iter().map(|a| a.analysis).collect()
}

/// Three equal low-passes behind a gain of 8.1. The gain is 1 a little beyond the frequency at
/// which the phase leaves its range at -180 degrees.
#[test]
fn a_phase_margin_of_less_than_nothing() {
    let deck = "loop\nv1 in 0 ac 1\ne1 a 0 in 0 8.1\nr1 a b 1k\nc1 b 0 1n\ne2 c 0 b 0 1\nr2 c d 1k\nc2 d 0 1n\ne3 e 0 d 0 1\nr3 e out 1k\nc3 out 0 1n\n\
        .ac dec 100 1k 10meg\n.meas ac card find par('180+180/pi*vp(out)') when vdb(out)=0\n\
        .control\nrun\nlet phase = 180/pi*vp(out)\nmeas ac named find phase when vdb(out)=0\nmeas ac whole find 180/pi*cph(v(out)) when vdb(out)=0\n.endc\n";
    let outcome = design(deck).simulate(&Rules::default(), &mut Control::default()).unwrap();
    let x = (8.1f64.powf(2.0 / 3.0) - 1.0).sqrt();
    let phase = -3.0 * x.atan().to_degrees();
    let found: Vec<(&str, f64)> = outcome.steps[0].measured.iter().map(|m| (m.name.as_str(), m.value.unwrap())).collect();
    for ((name, value), (expected, turned)) in found.iter().zip([("card", phase + 180.0), ("named", phase), ("whole", phase)]) {
        assert_eq!(*name, expected);
        assert!((value - turned).abs() < 0.02, "{name}: {value} is not {turned}");
    }
    assert_eq!(found.len(), 3);
}

#[test]
fn analyses_run_from_the_words_of_a_command() {
    let step = block("op\nprint v(out) i(v1)\ndc v1 0 2 1\nprint out[2]\nac lin 1 1 1\nprint vm(out)\ntran 1u 5u\nprint out[0]\nnoise v(out) v1 lin 1 1 1\nset p = $curplot\ndc temp 0 50 25\nprint temp-sweep[1] out[1]\necho $p $plots");
    assert_eq!(
        printed(&step),
        "v(out) = 5.000000e-01\ni(v1) = -5.00000e-04\nout[2] = 1.000000e+00\nvm(out) = 5.000000e-01\nout[0] = 5.000000e-01\n\
         temp-sweep[1] = 2.500000e+01\nout[1] = 5.000000e-01\nnoise1 const op1 dc1 ac1 tran1 noise1 dc2"
    );
    assert_eq!(analyses(&step), ["op", "dc", "ac", "tran", "noise", "dc"]);
    // Over a single frequency nothing is added up: one plot for the noise.
    assert_eq!(step.run.as_ref().unwrap().plot_analysis, [0, 1, 2, 3, 4, 5]);
    assert_eq!(output("noise v(out) v1 lin 2 1 2\necho $curplot $plots"), "noise2 const noise1 noise2");
    let told = block("noise v(out) v1 lin 2 1 2 1\nnoise v(out) v1 lin 2 1 2 1").run.unwrap().warnings;
    assert!(told.len() == 1 && told[0].starts_with("'1' at the end of 'noise' has no effect: "), "{told:?}");
}

/// The same bits as the same analysis on a card, whatever ran before it.
#[test]
fn a_command_does_what_the_card_does() {
    for words in ["op", "dc v1 0 2 0.5", "ac dec 3 1k 1meg", "tran 1u 5u", "tran 1u 5u uic", "noise v(out) v1 dec 2 1 1k"] {
        let card = design(&format!("{DIVIDER}.{words}\n")).run().unwrap();
        let step = block(&format!("op\ndestroy all\n{words}"));
        assert_eq!(step.run.unwrap().plots, card.plots, "{words}");
    }
}

#[test]
fn plots_come_out_as_the_block_leaves_them() {
    let step = block("op\ndc v1 0 2 1\nlet most = vecmax(out)\nlet twice = out*2\nop\ndestroy op1\nset curplot = new\nlet n = 5");
    // What is not as long as the signals makes a plot of its own.
    assert_eq!(plots(&step), [("dc1", 5, 3), ("dc1[1]", 1, 1), ("op2", 3, 1), ("unknown2", 1, 1)]);
    let run = step.run.as_ref().unwrap();
    assert_eq!(run.plots[0].signal("twice"), Some(&[0.0, 1.0, 2.0][..]));
    assert_eq!(run.plots[1].signal("most"), Some(&[1.0][..]));
    assert_eq!((run.plots[0].info.title.as_str(), run.plots[0].info.name.as_str()), ("a divider", "DC transfer characteristic"));
}

#[test]
fn cards_run_when_the_block_has_ended() {
    let cards = ".op\n.dc v1 0 1 1";
    let run = |block: &str| {
        let step = with_cards(cards, block).unwrap();
        (step.names.join(" "), analyses(&step).join(" "))
    };
    let all = |names: &str, analyses: &str| (names.to_string(), analyses.to_string());
    assert_eq!(run("echo hello"), all("op1 dc1", "op dc"));
    // `run` has done it, and nothing is simulated twice.
    assert_eq!(run("run\nprint out"), all("op1 dc1", "op dc"));
    assert_eq!(run("op\nrun\nlet x = in"), all("op1 op2 dc2", "op op dc"));
    // Something has changed since, or its results are gone.
    assert_eq!(run("run\nset temp = 50"), all("op1 dc1 op2 dc2", "op dc op dc"));
    assert_eq!(run("run\nsave out"), all("op1 dc1 op2 dc2", "op dc op dc"));
    assert_eq!(run("run\ndestroy op1"), all("dc1 op1 dc2", "op dc op dc"));
    assert_eq!(run("op\nquit"), all("op1", "op"));
    let step = block("op\nrun");
    assert_eq!(step.output.last().map(|l| l.text.as_str()), Some("deck.cir:10: 'run' runs the analyses that stand as cards, and this deck has none"));
}

#[test]
fn what_goes_wrong_is_counted_and_the_block_goes_on() {
    let step = block("op\nprint nosuch\ntran 1u -5\ndc v2 0 1 1\necho end");
    let lines: Vec<(bool, &str)> = step.output.iter().map(|l| (l.error, l.text.as_str())).collect();
    assert_eq!(
        lines,
        [
            (true, "deck.cir:10: there is no signal, parameter or constant 'nosuch'"),
            (true, "deck.cir:11: the stop time of 'tran' cannot be -5"),
            (true, "deck.cir:12: there is no element 'v2' (did you mean 'v1'?)"),
            (false, "end"),
        ]
    );
    assert_eq!(step.error.unwrap().to_string(), "3 commands of the block failed (the first: deck.cir:10)");
    assert_eq!(step.quit, None);
    assert_eq!(block("print nosuch").error.unwrap().to_string(), "1 command of the block failed (deck.cir:9)");
    let step = block("quit 3\necho never");
    assert_eq!((step.quit, step.error, step.output.len()), (Some(3), None, 0));
    let step = block("echo a\nwhile 1\nend\necho never");
    assert_eq!(step.error.unwrap().to_string(), "deck.cir:10: gone round 1000 times and taken for endless. 'set looplimit = N' in the block allows more");
    assert_eq!(step.output.len(), 1);
}

#[test]
fn a_block_that_cannot_begin() {
    let e = with_cards("", "if 1\necho a").unwrap_err();
    assert_eq!((e.kind, e.to_string().as_str()), (ErrorKind::Netlist, "deck.cir:9: this 'if' has no 'end'"));
    // One message, not one for each command, when the circuit is at fault.
    let step = with_cards("d1 out 0 nosuch\n.op", "echo a\nop\nprint out\nrun").unwrap();
    assert_eq!(step.output.len(), 1);
    assert!(step.error.unwrap().to_string().contains("nosuch"));
    // Also when the first command that needs the circuit runs nothing, and with the kind and the
    // warnings that the error has without a block.
    for (cards, block) in [(".csparam x={2}", "echo $&x\nop"), ("", "alter r1 = 2k\nop"), ("", "print @r1[r]\nop")] {
        let step = with_cards(&format!(".print op v(nowhere)\nd1 out 0 nosuch\n{cards}"), block);
        let e = step.unwrap().error.unwrap();
        assert_eq!((e.kind, e.to_string().contains("unknown model 'nosuch'")), (ErrorKind::Netlist, true), "{block}: {e}");
    }
    // A deck may be a block and nothing else.
    let alone = design("language\n.control\nprint nosuch\nlet x = 3\nprint x\n.endc\n").simulate(&Rules::default(), &mut Control::default());
    let step = alone.unwrap().steps.remove(0);
    assert_eq!((step.output.len(), step.error.unwrap().to_string()), (2, "1 command of the block failed (deck.cir:3)".into()));
    // `pre_osdi` and `.osdi` warn and succeed when the instantiated devices use built-in models,
    // and still fail with model and subcircuit diagnostics when an unsupported device is used.
    let ok = with_cards(".osdi psp103.osdi", "pre_osdi r3_cmc.osdi\nop").unwrap();
    assert!(ok.error.is_none(), "{:?}", ok.error);
    let warnings = &ok.run.as_ref().unwrap().warnings;
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(warnings.iter().all(|w| w.contains("compiled Verilog-A models are not loaded")), "{warnings:?}");
    let ok_psp = with_cards(
        ".subckt sg13_lv_nmos d g s b\nn1 d g s b psp_mod\n.ends\n.model psp_mod psp103va\nxm1 out 0 0 0 sg13_lv_nmos",
        "pre_osdi psp103.osdi\nop",
    )
    .unwrap();
    assert!(ok_psp.error.is_none(), "{:?}", ok_psp.error);
    let bad = with_cards(
        ".subckt sg13_lv_nmos d g s b\nn1 d g s b nqs_mod\n.ends\n.model nqs_mod pspnqs103va\nxm1 out 0 0 0 sg13_lv_nmos",
        "pre_osdi psp103_nqs.osdi\nop",
    )
    .unwrap();
    let err = bad.error.unwrap();
    assert!(err.to_string().contains("pspnqs103va") && err.to_string().contains("sg13_lv_nmos"), "{err}");
}

#[test]
fn lines_are_heard_as_they_come_and_a_cancel_ends_the_block() {
    let text = format!("{DIVIDER}.op\n.control\necho one\nprint nosuch\necho -n t\necho wo\nrepeat\necho again\nend\n.endc\n");
    let cancel = Cancel::new();
    let mut heard: Vec<Line> = Vec::new();
    let mut each = |line: &Line| {
        heard.push(line.clone());
        if heard.len() == 6 {
            cancel.request();
        }
    };
    let mut control = Control::new(cancel.clone()).on_line(&mut each);
    let step = design(&text).simulate(&Rules::default(), &mut control).unwrap().steps.remove(0);
    let texts: Vec<&str> = heard.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["one", "deck.cir:10: there is no signal, parameter or constant 'nosuch'", "two", "again", "again", "again"]);
    assert_eq!(step.output, heard);
    assert_eq!(step.error.unwrap().kind, ErrorKind::Cancelled);
    assert!(step.names.is_empty());
}

#[test]
fn what_holds_from_the_next_analysis_and_what_a_reset_drops() {
    // 1 V over 1k and 2k.
    assert_eq!(output("alterparam r = 2k\nop\nprint out\nreset\nop\nprint out\nreset\nop\nprint out"), "out = 5.000000e-01\nout = 6.666667e-01\nout = 6.666667e-01");
    let step = block("alterparam r = 2k\nop");
    assert_eq!(step.run.unwrap().warnings, ["'alterparam r' has no effect before a 'reset', as in ngspice"]);
    let e = block("alterparam nosuch = 1");
    assert_eq!(e.output.len(), 1);
    // The resistor grows by 1 percent for each degree.
    let hot = printed(&with_cards(".model m r (tc1=0.01)\nr3 out 0 m r=1k", "op\nprint 3*out\nset temp = 127\nop\nprint out\nreset\nop\nprint 3*out").unwrap());
    assert_eq!(hot, "3*out = 1.000000e+00\nout = 4.000000e-01\n3*out = 1.000000e+00");
    assert_eq!(output("save out\nop\ndisplay\nreset\nop\necho $#plots").lines().filter(|l| l.contains("voltage")).count(), 1);
    let both = with_cards(".save in", "save v(out)\nop").unwrap();
    assert_eq!(plots(&both), [("op1", 2, 1)]);
}

/// Every reset draws other random numbers, and every run of the deck the same.
#[test]
fn random_numbers_are_drawn_anew_after_a_reset() {
    let deck = "monte carlo\nv1 in 0 1\nr1 in out 1k\nr2 out 0 {gauss(1k, 0.1, 1)}\n.op\n";
    let first = design(deck).run().unwrap().plots[0].signal("out").unwrap()[0];
    let values = |block: &str| {
        let text = format!("{deck}.control\n{block}\n.endc\n");
        let step = design(&text).simulate(&Rules::default(), &mut Control::default()).unwrap().steps.remove(0);
        step.run.unwrap().plots.iter().map(|p| p.signal("out").unwrap()[0]).collect::<Vec<f64>>()
    };
    let drawn = values("repeat 4\nop\nreset\nend");
    assert_eq!(drawn[0], first);
    let mut distinct = drawn.clone();
    distinct.sort_by(f64::total_cmp);
    distinct.dedup();
    // The fifth comes from the cards after the last reset.
    assert_eq!((drawn.len(), distinct.len()), (5, 5));
    assert_eq!(drawn, values("repeat 4\nop\nreset\nend"));
    let chosen = |seed: u32| values(&format!("setseed {seed}\nop\nquit"));
    assert!(chosen(1) == chosen(1) && chosen(1) != chosen(2));
    // What the block draws itself follows the same seed, on the card or in the block.
    let own = "alter r2 = 1k + 100*sgauss(0)\nop\nquit";
    let card = |seed: u32| values(&format!("{own}\n.endc\n.option seed={seed}\n.control"));
    assert!(card(1) == card(1) && card(1) != card(2) && card(2) == values(&format!("setseed 2\n{own}")));
}

/// ngspice gives one number for a value of a device that nobody saved: that at the end.
#[test]
fn values_of_devices_and_models() {
    // 1 mA through 1k and a junction, whose 0.98266 V drive 0.98 nA through the 1 GOhm beside it.
    let deck = "values\ni1 0 a 1m\nr1 a b 1k\nd1 b 0 dm\nr2 b 0 1g\n.model dm d (is=1e-14 n=1.5)\n.option reltol=1e-9\n.control\n";
    let run = |block: &str| {
        let text = format!("{deck}{block}\n.endc\n");
        design(&text).simulate(&Rules::default(), &mut Control::default()).unwrap().steps.remove(0)
    };
    let step = run("print @r1[resistance] @r1[r] @dm[n] @i1[dc]\nop\nprint @r1[i] @d1[id]\ndc i1 1m 3m 1m\nprint @R1[I] length(@r1[i])\nsave @r1[i] all\ndc i1 1m 3m 1m\nprint length(@r1[i]) @r1[i][1]\ndisplay @r1[i]");
    assert_eq!(
        printed(&step),
        "@r1[resistance] = 1.000000e+03\n@r1[r] = 1.000000e+03\n@dm[n] = 1.500000e+00\n@i1[dc] = 1.000000e-03\n\
         @r1[i] = 1.000000e-03\n@d1[id] = 9.999990e-04\n\
         @r1[i] = 3.000000e-03\nlength(@r1[i]) = 1.000000e+00\n\
         length(@r1[i]) = 3.000000e+00\n@r1[i][1] = 2.000000e-03\n\
         Here are the vectors currently active:\n\nTitle: values\nName: dc2 (DC transfer characteristic)\n\n    \
         @r1[i]              : current, real, 3 long"
    );
    // It is no signal of the plot.
    assert_eq!(plots(&step).iter().map(|p| p.1).collect::<Vec<_>>(), [2, 3, 4]);
    // Saved under the name of its device, on a card or in the block, the current stays in the plot under that name.
    for own in ["save i(r1)", "save r1#branch @r1[i]", "op\n.endc\n.probe i(r1)\n.control"] {
        let step = run(&format!("{own}\ndc i1 1m 3m 1m\nprint i(r1)[1] r1#branch[2] @r1[i][length(@r1[i])-1]"));
        let text = step.output.iter().map(|l| l.text.rsplit(' ').next().unwrap()).collect::<Vec<_>>().join(" ");
        assert_eq!(text, "2.000000e-03 3.000000e-03 3.000000e-03", "{own}");
    }
    // The option keeps them all, on a card or in the block.
    let whole = "dc i1 1m 3m 1m\nprint length(@i1[current]) length(@r1[i]) length(@d1[id]) @i1[current][2] vecmax(abs(@i1[current]-@r1[i]))";
    let whole = [run(&format!("set savecurrents\n{whole}")), run(&format!("{whole}\n.endc\n.options savecurrents\n.control\n"))];
    for step in &whole {
        let text = step.output.iter().map(|l| l.text.rsplit(' ').next().unwrap()).collect::<Vec<_>>().join(" ");
        assert_eq!(text, "3.000000e+00 3.000000e+00 3.000000e+00 3.000000e-03 0.000000e+00");
    }
    let step = run("op\nprint @r9[i]\nprint @r1[nosuch]\nprint @dm[bv]");
    assert_eq!(step.error.unwrap().to_string(), "3 commands of the block failed (the first: deck.cir:10)");
}

/// The names of devices and of their values may come out of variables, so that a loop makes a
/// table of a circuit.
#[test]
fn values_of_devices_in_a_loop() {
    // 3 V over 1k and 2k give 1 mA, and 2 mA through half of each.
    let deck = "loop\n.subckt pair a b s=1\nr1 a m {1k*s}\nr2 m b {2k*s}\n.ends\nv1 in 0 3\nx1 in 0 pair\nx2 in 0 pair s=0.5\nr3 in 0 3k\n.control\n";
    let run = |block: &str| {
        let text = format!("{deck}{block}\n.endc\n");
        design(&text).simulate(&Rules::default(), &mut Control::default()).unwrap().steps.remove(0)
    };
    let step = run("op\nforeach x 1 2\n  foreach r r1 r2\n    echo $x $r $&@x1.r1[i]\n    print @r.x{$x}.{$r}[i]\n  end\nend");
    let currents = ["@r.x1.r1[i] = 1.000000e-03", "@r.x1.r2[i] = 1.000000e-03", "@r.x2.r1[i] = 2.000000e-03", "@r.x2.r2[i] = 2.000000e-03"];
    let heads = ["1 r1 0.001", "1 r2 0.001", "2 r1 0.001", "2 r2 0.001"];
    assert_eq!(printed(&step), heads.iter().zip(currents).map(|(h, c)| format!("{h}\n{c}")).collect::<Vec<_>>().join("\n"));
    // What measures them is no signal of the plot.
    assert_eq!(plots(&step), [("op1", 4, 1)]);
    // The value may come out of a variable as well, and a source tells its current by itself.
    let step = run("op\nset two = x2.r2\nset q = resistance\nprint @{$two}[i] @v1[i] @{$two}[$q]\nlet k = 2\nprint @x{$&k}.r{$&k}[{$q}]\ntran 1u 10u\nprint @x{$&op1.k}.r1[i]");
    let expected = ["@x2.r2[i] = 2.000000e-03", "@v1[i] = -4.00000e-03", "@x2.r2[resistance] = 1.000000e+03", "@x2.r2[resistance] = 1.000000e+03", "@x2.r1[i] = 2.000000e-03"];
    assert_eq!(printed(&step), expected.join("\n"));
}

#[test]
fn a_call_that_runs_the_cards_alone_says_so() {
    let design = design(&format!("{DIVIDER}.op\n.control\necho hello\n.endc\n"));
    let expected = ["deck.cir:9: the '.control' block is not carried out by this call: 'simulate' does that"];
    let run = design.run().unwrap();
    assert_eq!((run.warnings, run.plots.len()), (expected.map(String::from).to_vec(), 1));
    assert_eq!(design.simulation().unwrap().warnings(), expected);
}

#[test]
fn the_deck_and_the_program() {
    assert_eq!(output("listing").lines().take(5).collect::<Vec<_>>(), ["\ta divider", "", "     2 : .param r=1k", "     3 : v1 in 0 dc 1 ac 1", "     4 : r1 in out 1k"]);
    assert!(output("version").starts_with("sumac "));
    // Nothing is said about what needs nothing: the result does not depend on it.
    let step = block("set num_threads = 4\noption threads = 2");
    assert_eq!((printed(&step), step.run.unwrap().warnings.len()), (String::new(), 0));
}

#[test]
fn values_are_replaced_from_the_next_analysis_on() {
    // 1 V over 1k and r2: 0.5 V, 0.75 V with 3k, and with r1 = 9k besides 0.25 V.
    let step = block("op\nalter r2 = 3k\nprint out\nop\nprint out\nalter r1 9k\nop\nprint out\nalter @v1[dc] = 2\nop\nprint out\nreset\nop\nprint out");
    assert_eq!(
        printed(&step),
        "out = 5.000000e-01\nout = 7.500000e-01\nout = 2.500000e-01\nout = 5.000000e-01\nout = 5.000000e-01"
    );

    // A model by its name or by a device that uses it: 100 squares of 50 or 150 Ohm.
    let cards = ".model rm r (rsh=50)\nr3 out 0 rm l=100u w=1u\n";
    let step = with_cards(cards, "alter r2 = 1g\nop\nprint 1/out\naltermod rm rsh = 150\nop\nprint 1/out\naltermod r3 rsh = 50\nop\nprint 1/out");
    assert_eq!(printed(&step.unwrap()), "1/out = 1.200001e+00\n1/out = 1.066668e+00\n1/out = 1.200001e+00");

    // What cannot be done is said at the command, and what follows runs without it.
    let step = block("alter r9 = 1\nalter r1[nosuch] = 1\naltermod nomodel is = 1\nop\nprint out");
    let said: Vec<_> = step.output.iter().map(|l| (l.error, l.text.as_str())).collect();
    assert_eq!(said.len(), 4, "{said:?}");
    assert!(said[..3].iter().all(|l| l.0) && said[3] == (false, "out = 5.000000e-01"), "{said:?}");
    for (line, words) in said.iter().zip(["'r9'", "'nosuch'", "'nomodel'"]) {
        assert!(line.1.contains(words) && !line.1.contains(":0:"), "{line:?}");
    }
}

#[test]
fn numbers_of_the_netlist_for_the_block() {
    assert_eq!(output("echo $inputdir"), ".");
    let elsewhere = Design::parse(&format!("{DIVIDER}.control\necho $inputdir\n.endc\n"), Path::new("some/where/deck.cir"), &LoadOptions::default()).unwrap();
    assert_eq!(printed(&elsewhere.simulate(&Rules::default(), &mut Control::default()).unwrap().steps[0]), "some/where");
    let step = with_cards(".csparam half={r/2}\n.csparam gain=4", "print half const.gain\nalterparam r = 3k\nprint half\nreset\nprint half");
    assert_eq!(printed(&step.unwrap()), "half = 5.000000e+02\nconst.gain = 4.000000e+00\nhalf = 5.000000e+02\nhalf = 1.500000e+03");
}

#[test]
fn measurements_of_the_cards_and_of_the_block() {
    // The charge of c1 through 500 Ohm: tau is 500 ns, and half the final value comes at 0.693 tau.
    let cards = ".ic v(out)=0\n.tran 1n 5u uic\n.meas tran thalf when v(out)=0.25\n.print tran v(out)";
    let step = with_cards(cards, "run\necho $&thalf\nmeas tran tq when v(out)=0.125\nprint tq").unwrap();
    let names = |s: &Step| s.measured.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
    assert_eq!((names(&step), &step.error), (vec!["thalf".to_string(), "tq".into()], &None));
    let near = |x: Option<f64>, expected: f64| assert!((x.unwrap() / expected - 1.0).abs() < 1e-3, "{x:?} for {expected}");
    near(step.measured[0].value, 500e-9 * 2f64.ln());
    near(step.measured[1].value, 500e-9 * (4f64 / 3.0).ln());

    // What the block has shown is not shown again after it.
    let outcome = design(&format!("{DIVIDER}{cards}\n.control\nrun\n.endc\n")).simulate(&Rules::default(), &mut Control::default()).unwrap();
    let shown: String = outcome.steps[0].output.iter().map(|l| format!("{}\n", l.text)).collect();
    assert!(shown.contains("thalf"), "{shown}");
    let whole = outcome.text(&Default::default());
    assert_eq!(whole.matches("thalf").count(), shown.matches("thalf").count(), "{whole}");
    // A block without `run` leaves them to the cards, whose measurements then stand at the end.
    let outcome = design(&format!("{DIVIDER}{cards}\n.control\nop\n.endc\n")).simulate(&Rules::default(), &mut Control::default()).unwrap();
    assert!(outcome.steps[0].output.iter().all(|l| !l.text.contains("thalf")));
    assert_eq!(outcome.text(&Default::default()).matches("thalf").count(), 1);

    // They are of the plots of the cards, not of `tran1`, which the block has made.
    let headings = |cards: &str| {
        let more = format!("{DIVIDER}{cards}\n.meas tran top max v(out)\n.control\ntran 1n 1u\n.endc\n");
        let text = design(&more).simulate(&Rules::default(), &mut Control::default()).unwrap().text(&Default::default());
        text.lines().filter(|l| l.starts_with("measurements")).map(|l| l.to_string()).collect::<Vec<_>>()
    };
    assert_eq!(headings(cards), ["measurements, transient analysis"]);
    let two = ["measurements, transient analysis tran2", "measurements, transient analysis tran3"];
    assert_eq!(headings(&format!("{cards}\n.tran 1n 3u uic")), two);
}

#[test]
fn a_sweep_over_the_temperature_records_what_the_block_names() {
    let deck = |commands: &str| {
        let deck = format!("t\n.model d1 d(is=1e-14 rs=1)\nv1 in 0 0.7\nr1 in a 1k\nd1 a 0 d1\n.control\n{commands}\n.endc\n");
        let outcome = design(&deck).simulate(&Rules::default(), &mut Control::default()).unwrap();
        assert!(outcome.steps[0].error.is_none(), "{:?}", outcome.steps[0].error);
        printed(&outcome.steps[0])
    };
    // Before the sweep, after it, with a changed resistor and in a sweep within a sweep.
    let hot = deck("option temp=100\nop\nprint @d1[id]");
    assert_eq!(deck("op\nlet cold=@d1[id]\ndc temp 0 100 50\nprint @d1[id]"), hot);
    assert_eq!(deck("dc v1 0 0.7 0.35 temp 0 100 50\nprint @d1[id]"), hot);
    let hot = deck("option temp=100\nalter r1 2k\nop\nprint @d1[id]");
    assert_eq!(deck("alter r1 2k\ndc temp 0 100 50\nprint @d1[id]"), hot);
}
