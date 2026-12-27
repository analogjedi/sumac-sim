/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! An expression that divides by 0 at a solution has a value that was made up. A warning names it,
//! once in each analysis.

use sumac::{Design, LoadOptions, Run};
use std::path::Path;

/// Runs the lines after a title.
#[track_caller]
fn run(lines: &str) -> Run {
    let design = Design::parse(&format!("title\n{lines}\n.end\n"), Path::new("deck.cir"), &LoadOptions::default());
    let run = design.and_then(|d| d.run()).unwrap_or_else(|e| panic!("{e}\n{lines}"));
    assert!(run.error().is_none(), "{:?}\n{lines}", run.error());
    run
}

/// What is said about divisions.
fn divisions(run: &Run) -> Vec<&str> {
    run.warnings.iter().map(String::as_str).filter(|w| w.contains("division")).collect()
}

fn words(analysis: &str, device: &str, place: &str) -> String {
    format!(
        "{analysis}: '{device}': division by zero {place}. The value there is the one a divisor of 1e-12 gives (further ones \
         are not reported)"
    )
}

/// Low until 1 us, then high.
const RISES: &str = "v1 x 0 pulse(0 1 1u 1n 1n 1u 2u)";
/// The second one has a condition for it, and the third leaves its domain in another way.
const SOURCES: &str = "b1 a 0 v=1/v(x)\nb2 b 0 v=v(x) > 0.5 ? 1/v(x) : 0\nb3 c 0 v=sqrt(v(x)-1)\nr1 a 0 1k\nr2 b 0 1k\nr3 c 0 1k";

#[test]
fn a_division_by_zero_is_named() {
    // Both rows of 0 V count, and the one at the start of the transient analysis is enough.
    for uic in ["", " uic"] {
        let run = run(&format!("{RISES}\n{SOURCES}\n.op\n.tran 10n 4u{uic}"));
        assert_eq!(divisions(&run), [words("op", "b1", "at the operating point"), words("tran", "b1", "at t = 0")]);
        assert_eq!(run.plots[0].signal("a").unwrap(), [1e12]);
    }
    // On the way, at the end of the edge.
    let falls = run(&format!("v1 x 0 pulse(1 0 1u 1n 1n 1u 2u)\n{SOURCES}\n.tran 10n 4u"));
    assert_eq!(divisions(&falls), [words("tran", "b1", "at t = 1.001e-6 s")]);
    // The remainder, also by a number, and a division behind another mistake.
    for law in ["3%v(x)", "v(x)%0", "sqrt(v(x)-1)/v(x)", "1/(v(x)*sqrt(v(x)-1))", "ln(1/v(x)-1e13)"] {
        let run = run(&format!("v1 x 0 0\nb1 a 0 v={law}\n.op"));
        assert_eq!(divisions(&run), [words("op", "b1", "at the operating point")], "{law}");
    }
    // With shunts at the nodes, in a subcircuit.
    let inside = run("v1 x 0 0\nx1 o x s\n.subckt s a b\nb1 a 0 i=1p/v(b)\nr1 a 0 1\n.ends\n.option rshunt=1e12\n.op");
    assert_eq!(divisions(&inside), [words("op", "x1.b1", "at the operating point")]);
}

/// A sweep is one analysis, also where every temperature is a circuit of its own.
#[test]
fn a_sweep_names_one_division() {
    let voltage = run("v1 x 0 1\nv2 y 0 1\nb1 a 0 v=1/v(x)\nb2 b 0 v=1/v(y)\n.dc v1 -1 1 0.5 v2 -1 1 1");
    assert_eq!(divisions(&voltage), [words("dc", "b1", "in the sweep")]);
    let temperature = run("v1 x 0 0\nb1 a 0 v=1/(temper-50)\nb2 b 0 v=1/(temper-75)\n.dc temp 0 100 25");
    assert_eq!(divisions(&temperature), [words("dc", "b1", "in the sweep")]);
    let beside = run("v1 x 0 1\nb1 a 0 v=1/v(x)\n.dc v1 0.3 1 0.5");
    assert!(divisions(&beside).is_empty(), "{:?}", beside.warnings);
}

/// Each small-signal analysis has an operating point of its own. One that writes down what is
/// inside a device solves it twice.
#[test]
fn small_signals_around_a_division_say_so() {
    let run = run("v1 x 0 dc 0 ac 1\nb1 a 0 v=2/v(x)\nr1 a 0 1k\n.save v(a) @b1[v]\n.ac lin 1 1k 1k\n.noise v(a) v1 lin 1 1k 1k\n.tf v(a) v1");
    let all = ["ac", "noise", "tf"].map(|a| words(a, "b1", "at the operating point"));
    assert_eq!(divisions(&run), all);
}

/// What has a value by rule, or has none but at a point that is not reached.
#[test]
fn what_is_no_division_by_zero_says_nothing() {
    let powers = run("v1 x 0 0\nv2 y 0 -2\nb1 a 0 v=pwr(v(x),v(y))\nb2 b 0 v=v(x)^v(y)\nb3 c 0 v=ln(v(x))\nb4 d 0 v=sqrt(v(x)-1)\n.op");
    assert!(powers.warnings.is_empty(), "{:?}", powers.warnings);
    assert_eq!([powers.plots[0].signal("a").unwrap()[0], powers.plots[0].signal("b").unwrap()[0]], [0.0; 2]);
    // The first iteration begins at 0 V.
    let passed = run("v1 x 0 1\nr1 x y 1k\nr2 y 0 1k\nb1 a 0 v=1/v(y)\n.op\n.tran 1n 10n");
    assert!(passed.warnings.is_empty(), "{:?}", passed.warnings);
    // Contacts, two closed ones and an open one.
    for (ohms, volts) in [("v(c) > 0.5 ? 1meg : 0", 1.0), ("v(c)/(1+v(c))", 1.0), ("1/v(c)", 1e-9)] {
        let contact = run(&format!("v1 x 0 1\nv2 c 0 0\nr1 x a r={{{ohms}}}\nr2 a 0 1k\n.op"));
        assert!(contact.warnings.is_empty(), "{ohms}: {:?}", contact.warnings);
        assert!((contact.plots[0].signal("a").unwrap()[0] - volts).abs() < 1e-6 * volts, "{ohms}");
    }
}
