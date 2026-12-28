/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Everything a deck gives, when nothing in it is swept.

use sumac::outcome::Extent;
use sumac::raw::{read, Format};
use sumac::{Control, Design, ErrorKind, LoadOptions, Outcome, Rules};
use std::path::Path;

fn design(text: &str) -> Design {
    Design::parse(text, Path::new("deck.cir"), &LoadOptions::default()).unwrap()
}

fn simulate(text: &str) -> Outcome {
    design(text).simulate(&Rules::default(), &mut Control::default()).unwrap()
}

/// 1 V over 1k and 1k; 1 V over 1k and 1 uF.
const DECK: &str = "a divider and a filter
v1 in 0 dc 1 ac 1 pulse(0 1 0 1u 1u 1 2)
r1 in out 1k
r2 out 0 1k
r3 in f 1k
c3 f 0 1u
.op
.op
.dc v1 0 2 1
.ac dec 10 1 1k
.tran 10u 1m
.noise v(f) v1 dec 10 1 1k
.end
";

#[test]
fn it_is_one_step_with_the_plots_of_a_run() {
    let run = design(DECK).run().unwrap();
    let outcome = simulate(DECK);
    let [step] = &outcome.steps[..] else { panic!("{} steps", outcome.steps.len()) };
    assert_eq!((step.index, &step.values[..], step.label().as_str()), (0, &[][..], ""));
    assert_eq!(step.run.as_ref().unwrap().plots, run.plots);
    assert!(step.error.is_none() && step.quit.is_none() && step.output.is_empty());
    // One number for all kinds, which goes up when a name is taken.
    assert_eq!(step.names, ["op1", "op2", "dc2", "ac2", "tran2", "noise2", "noise3"]);
    assert_eq!(step.extent(0), Some(Extent { rows: 1, first: 1.0, last: 1.0 }));
    assert_eq!(step.extent(2), Some(Extent { rows: 3, first: 0.0, last: 2.0 }));
    assert_eq!(step.extent(3), Some(Extent { rows: 31, first: 1.0, last: 1e3 }));
    assert_eq!(step.extent(4).map(|e| (e.first, e.last)), Some((0.0, 1e-3)));
    assert_eq!(step.extent(7), None);
}

#[test]
fn it_can_be_written_like_a_run() {
    let outcome = simulate(DECK);
    let file = std::env::temp_dir().join(format!("sumac-outcome-{}.raw", std::process::id()));
    outcome.write_raw(&file, Format::Binary).unwrap();
    let plots = read(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    assert_eq!(plots.iter().map(|p| &p.columns).collect::<Vec<_>>(), {
        let run = outcome.steps[0].run.as_ref().unwrap();
        run.plots.iter().map(|p| &p.columns).collect::<Vec<_>>()
    });
    assert_eq!(plots[0].info.title, "a divider and a filter");
    let nothing = Outcome::default().write_raw(&file, Format::Binary).unwrap_err();
    assert!(nothing.kind == ErrorKind::State && !file.exists(), "{nothing}");
}

#[test]
fn a_deck_that_cannot_be_run_is_refused() {
    let refused = |text| {
        let simulated = design(text).simulate(&Rules::default(), &mut Control::default()).unwrap_err();
        assert_eq!(simulated.to_string(), design(text).run().unwrap_err().to_string());
        simulated.to_string()
    };
    assert!(refused("t\nr1 a 0 {x}\n.op\n").contains("unknown parameter 'x'"));
    assert!(refused("t\nr1 a 0 1\n").contains("no analysis was asked for"));
    // An analysis that fails is a result: two sources in parallel.
    let outcome = simulate("t\nv1 a 0 1\nv2 a 0 2\nr1 a 0 1\n.op\n");
    assert_eq!(outcome.error(), outcome.steps[0].run.as_ref().unwrap().error());
    assert!(outcome.error().is_some());
}

/// A value that takes the place of the netlist's gives the run in which it was typed in, to the
/// last bit, whatever it belongs to.
#[test]
fn a_replaced_value_is_a_typed_one() {
    let deck = "a divider\nv1 a 0 dc 3 ac 1 pulse(0 3 0 1u 1u 1m 2m)\nr1 a b rm 1k\nr2 b 0 2k\nd1 b 0 dm 2\nc1 b 0 1u\n\
        .model rm r(tc1=1m)\n.model dm d(is=1e-14 cjo=1p cj0=2p)\n.temp 77\n.op\n.dc v1 0 3 0.5\n.ac dec 5 1 1k\n.tran 10u 3m\n.end\n";
    let changed = |list: &[(&str, f64)]| {
        let mut d = design(deck);
        list.iter().for_each(|(target, value)| d.alter(target, *value).unwrap());
        d.run().unwrap().plots
    };
    let typed = |from: &str, to: &str| {
        assert!(deck.contains(from));
        design(&deck.replace(from, to)).run().unwrap().plots
    };
    let plain = design(deck).run().unwrap().plots;
    for (list, from, to) in [
        (&[("r1", 1234.5)][..], "rm 1k", "rm 1234.5"),
        (&[("v1", 5.0)], "dc 3", "dc 5"),
        (&[("d1[area]", 0.3)], "dm 2", "dm 0.3"),
        (&[("rm(tc1)", 2e-3)], "tc1=1m", "tc1=2m"),
        (&[("c1", 1e-7), ("c1", 1e-5)], "1u\n.model", "10u\n.model"),
        // The other name of a parameter that is on the card: the one that was replaced counts.
        (&[("dm(cjo)", 5e-7)], "cjo=1p cj0=2p", "cjo=0.5u"),
    ] {
        let found = changed(list);
        assert_eq!(found, typed(from, to), "{list:?}");
        assert_ne!(found, plain, "{list:?}: this shows nothing");
    }
    let mut d = design(deck);
    d.alter("R.X1.R1", 1.0).unwrap();
    d.alter("r2[r]", 1.0).unwrap();
    d.alter("r2", 5.0).unwrap();
    assert_eq!(d.alterations(), [("x1.r1".to_string(), 1.0), ("r2".to_string(), 5.0)]);
    let e = d.run().unwrap_err();
    assert_eq!((e.kind, e.to_string().as_str()), (ErrorKind::Netlist, "deck.cir:0: there is no element 'x1.r1'"));
    d.clear_alterations();
    assert_eq!(d.run().unwrap().plots, plain);
    assert_eq!(d.alter("m1", 1.0).unwrap_err().kind, ErrorKind::Argument);
    assert_eq!(d.alter("r1", f64::NAN).unwrap_err().to_string(), "'r1' must be finite");
}

/// Which parameter to name helps only where the device exists.
#[test]
fn a_device_that_is_not_there_is_said_to_be_missing_with_or_without_a_value() {
    let deck = "names\nv1 a 0 1\nl1 a b 1u\nl2 b c 1u\nl3 c 0 1u\nk1 l1 l2 l3 0.1\nq1 a b 0 n\nq2 a b 0 n m=0\n\
                x1 a s\n.subckt s a\nm1 a a 0 0 p\n.ends\n.model n npn\n.model p nmos\n.op\n.end\n";
    let mut d = design(deck);
    let mut said = |target: &str| d.alter(target, 1.0).unwrap_err().to_string();
    assert_eq!(said("q9"), "there is no element 'q9' (did you mean 'q1'?)");
    assert_eq!(said("m1"), "there is no element 'm1'");
    assert_eq!(said("X1.M2"), "there is no element 'x1.m2' (did you mean 'x1.m1'?)");
    assert_eq!(said("m.x1.m2"), "there is no element 'x1.m2' (did you mean 'x1.m1'?)");
    for (target, often) in [("q1", "area"), ("q2", "area"), ("x1.m1", "w"), ("m.x1.m1", "w")] {
        let name = target.strip_prefix("m.").unwrap_or(target);
        assert_eq!(said(target), format!("'{name}' has no value of its own: name the parameter, as in '{name}[{often}]'"));
    }
    // A netlist that cannot be worked out has nothing to look in.
    let mut broken = design("broken\nr1 a 0 {nosuch}\n.op\n.end\n");
    assert!(broken.alter("q9", 1.0).unwrap_err().to_string().contains("no value of its own"));
}
