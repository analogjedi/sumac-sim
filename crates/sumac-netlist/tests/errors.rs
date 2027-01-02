/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the user sees for netlists that are wrong. Each message was written to
//! say where, what, and if possible what would be right.

mod common;

use common::{check_errors, check_warnings, circuit, param};
use sumac_netlist::{Deck, Dialect, Variant};
use std::path::Path;

/// Checks messages for decks whose mistake is in the first line after the title.
fn check(cases: &[(&str, &str)]) {
    let cases: Vec<(&str, String)> = cases.iter().map(|(deck, message)| (*deck, format!("test.cir:2: {message}"))).collect();
    check_errors(&cases.iter().map(|(a, b)| (*a, b.as_str())).collect::<Vec<_>>());
}

#[test]
fn elements() {
    check(&[
        ("r1", "'r1' needs 2 nodes, but has 0"),
        ("r1 a", "'r1' needs 2 nodes, but has 1"),
        ("r1 a 0", "'r1' has no value"),
        ("r1 a 0 rr=1k", "'r1' has no parameter 'rr' (did you mean 'r'?)"),
        ("r1 a 0 1k 2k", "unexpected '2k' in the description of 'r1'"),
        ("r1 a 0 1k r=2k", "'r1' is given two values"),
        ("r1 a 0 1k tc1", "unexpected 'tc1' in the description of 'r1'"),
        ("r1 a 0 1k scale=2", "'scale' = 2 on 'r1' is not supported, only 1"),
        ("c1 a 0", "'c1' has no value"),
        ("c1 a 0 q='v(a)' ic=1", "'c1' depends on voltages, so 'ic' is not supported"),
        ("l1 a 0 ll=1", "'l1' has no parameter 'll' (did you mean 'l'?)"),
        ("k1 l1 0.5\nl1 a 0 1", "'k1' needs two inductors and a coupling factor"),
        ("k1 l1 r1 0.5\nl1 a 0 1\nr1 a 0 1", "'r1' is not an inductor"),
        ("k1 l1 l1 0.5\nl1 a 0 1", "'k1' couples 'l1' with itself"),
        ("s1 a 0 b 0", "'s1' has no model"),
        ("j1 a b c jm", "'j1': JFETs are not supported"),
        ("t1 a 0 b 0 z0=50", "'t1': transmission lines are not supported"),
        ("1r a 0 5", "'1r': no element starts with this character"),
        ("hello world", "'hello' needs 2 nodes, but has 1"),
        ("include \"models.lib\"", "'include' needs 2 nodes, but has 1 (is this '.include' without its dot?)"),
        ("param x=1", "'param': coupled transmission lines are not supported (is this '.param' without its dot?)"),
    ]);
    check_errors(&[("r1 a 0 1\nR1 b 0 1", "test.cir:3: 'r1' is defined twice")]);
}

/// Two values for one pair are a mistake. In another copy of the subcircuit it is another pair.
#[test]
fn a_pair_of_coils_is_coupled_once() {
    let coils = |k: &str| format!("l1 a 0 1\nl2 b 0 1\nl3 c 0 1\n{k}");
    check_errors(&[
        (
            &coils("k1 l1 l2 0.4\nk2 l2 l1 0.4"),
            "test.cir:6: 'k2' couples 'l2' and 'l1', which are coupled at test.cir:5 already",
        ),
        (
            &coils("k1 l1 l2 l3 0.4\nk2 l3 l2 0.5"),
            "test.cir:6: 'k2' couples 'l3' and 'l2', which are coupled at test.cir:5 already",
        ),
    ]);
    circuit(".subckt s a\nl1 a 0 1\nl2 b 0 1\nk1 l1 l2 0.5\n.ends\nx1 a s\nx2 a s");
}

#[test]
fn numbers_and_expressions() {
    check(&[
        ("r1 a 0 4k7", "'4k7' is not a number: digits cannot follow the unit"),
        ("r1 a 0 {1+}", "expected a value before '}' in '{1+}'"),
        ("r1 a 0 {1+2", "'{' is never closed"),
        ("r1 a 0 '1+2", "''' is never closed"),
        ("r1 a 0 {(1+2}", "expected ')' before '}' in '{(1+2}'"),
        ("r1 a 0 {1+2)}", "expected '}' before ')' in '{1+2)}'"),
        ("r1 a 0 {1 2}", "expected '}' before '2' in '{1 2}'"),
        ("r1 a 0 {}", "expected a value before '}' in '{}'"),
        ("r1 a 0 {1k#2}", "expected '}' before '#2' in '{1k#2}'"),
        ("r1 a 0 {1k&}", "expected a value before '}' in '{1k&}'"),
        ("r1 a 0 {~}", "expected a value before '}' in '{~}'"),
        ("r1 a 0 {5?1}", "expected ':' before '}' in '{5?1}'"),
        ("r1 a 0 {foo(1)}", "unknown function 'foo'"),
        ("r1 a 0 {tahn(4)}", "unknown function 'tahn' (did you mean 'tanh'?)"),
        ("r1 a 0 {sqrt(1,2)}", "function 'sqrt' takes one argument, not 2"),
        ("r1 a 0 {1/0}", "division by zero in '{1/0}'"),
        ("r1 a 0 {sqrt(-1)}", "square root of a negative number in '{sqrt(-1)}'"),
        ("r1 a 0 {log(0)}", "logarithm of a number that is not positive in '{log(0)}'"),
        ("r1 a 0 {1e200*1e200}", "result is too large in '{1e200*1e200}'"),
        ("r1 a 0 {1e999}", "'1e999' is not a number: it is too large"),
        ("r1 a 0 r={vlow}\n.param vlov=1", "unknown parameter 'vlow' (did you mean 'vlov'?)"),
        ("r1 a 0 1k tc1=", "expected a value after 'tc1='"),
        ("r1 a 0 1k =5", "expected a name before '=', not '1k'"),
        ("=5", "expected a name before '='"),
        ("r1 (a 0 1k", "'(' is never closed"),
    ]);
}

#[test]
fn controlled_and_behavioural_sources() {
    check(&[
        ("e1 a 0 b 0", "'e1' needs two nodes, two controlling nodes and a gain"),
        ("e1 a 0 poly(2) b 0 1 2", "poly(2) needs 4 names and at least one coefficient"),
        ("e1 a 0 poly(x) b 0 1 2", "expected the number of inputs after 'poly', as in poly(2)"),
        ("e1 a 0 table {v(a)} = (1,2) (1,3)", "the first coordinates of a table must increase, but 1 follows 1"),
        ("e1 a 0 table {v(a)} = (1,2) (3)", "a table needs pairs of numbers, as in (0, 0) (1, 5)"),
        ("f1 a 0 v1 2\nv2 a 0 1", "there is no element 'v1' (did you mean 'v2'?)"),
        ("f1 a 0 v1\nv1 a 0 1", "'f1' needs two nodes, a voltage source and a gain"),
        ("b1 a 0", "'b1' needs either v=... or i=..."),
        ("b1 a 0 v=1 i=2", "'b1' needs either v=... or i=..."),
        ("b1 a 0 v=v(a,b,c)", "expected ')' before ',' in 'v(a,b,c)'"),
        ("b1 a 0 v=v()", "expected a node name before ')' in 'v()'"),
        ("b1 a 0 v=v(nope)", "nothing is connected to a node 'nope'"),
        ("b1 out 0 v=v(outt)", "nothing is connected to a node 'outt' (did you mean 'out'?)"),
        ("b1 a 0 v=idt()", "idt() takes what is integrated and, if wanted, the value at the start: idt(x) or idt(x, ic)"),
        ("b1 a 0 v=idt(time,0,1)", "idt() takes what is integrated and, if wanted, the value at the start: idt(x) or idt(x, ic)"),
        ("b1 a 0 v=idt(time,v(a))", "the start value of idt() must not depend on voltages, currents or time"),
        ("b1 a 0 v=idt(time,time)", "the start value of idt() must not depend on voltages, currents or time"),
        ("b1 a 0 v=idtmod(time,0,1)", "function 'idtmod' is not supported"),
        ("b1 a 0 v=laplace(v(a),1)", "function 'laplace' is not supported"),
        ("b1 a 0 v=hertz", "expressions that depend on frequency ('hertz') are not supported"),
        ("r1 a 0 1 tc1={v(a)}", "node voltages change during the simulation and cannot be used in '{v(a)}'"),
    ]);
}

/// Forms that other simulators have are refused by name.
#[test]
fn forms_of_controlled_sources() {
    let (s, e) = ("a transfer function", "write r1 a b r={expression}");
    let lists = "'laplace' with lists of coefficients is not supported: write laplace {v(in)} = {(1+s*t1)/(1+s*t2)}";
    let table = "(a piecewise linear function) is not supported: write table {v(a)} = (0, 0) (1, 5)";
    let cases = [
        ("e1 a 0 laplace b 0 1 / 1 1u", format!("'e1': {lists}")),
        ("g1 a 0 LAPLACE b 0 1 / 1 1u", format!("'g1': {lists}")),
        ("f1 a 0 laplace v1 1 / 1", format!("'f1': 'laplace' ({s}) is not supported")),
        ("e1 a 0 pole b 0 1 / 1", format!("'e1': 'pole' ({s} given by its poles and zeros) is not supported")),
        ("e1 a 0 foster b 0 1 1", format!("'e1': 'foster' ({s} given by poles and residues) is not supported")),
        ("e1 a 0 freq {v(b)} = (0,0,0)", format!("'e1': 'freq' ({s} given by a table over frequency) is not supported")),
        ("e1 a 0 chebyshev {v(b)} = lp 800", "'e1': 'chebyshev' (a filter) is not supported".into()),
        ("e1 a 0 delay b 0 td=1n", "'e1': 'delay' (a delay) is not supported".into()),
        ("e1 a 0 transformer b 0 2", "'e1': 'transformer' (an ideal transformer) is not supported".into()),
        ("e1 a 0 opamp b 0 max=1", "'e1': 'opamp' (an ideal amplifier) is not supported".into()),
        ("g1 a 0 vcr b 0 1k", format!("'g1': 'vcr' (a resistor that depends on a voltage) is not supported: {e}")),
        ("g1 a 0 vccap b 0 1p", "'g1': 'vccap' (a capacitor that depends on a voltage) is not supported: write c1 a b c={expression}".into()),
        ("e1 a 0 pwl(1) b 0 0,0 1,5", format!("'e1': 'pwl' {table}")),
        ("g1 a 0 npwl(1) b 0 0,0 1,5", format!("'g1': 'npwl' {table}")),
        ("g1 a 0 vccs ppwl(1) b 0 0,0 1,5", format!("'g1': 'ppwl' {table}")),
        ("e1 a 0 and(2) b 0 c 0 (0,0) (1,5)", "'e1': 'and' (a gate with several inputs) is not supported".into()),
        ("e1 a 0 nor(2) b 0 c 0 (0,0) (1,5)", "'e1': 'nor' (a gate with several inputs) is not supported".into()),
        ("e1 a 0 cur={v(b)}", "'e1' has no form 'cur': the expression for its voltage follows 'value=' or 'vol='".into()),
        ("g1 a 0 vol='v(b)'", "'g1' has no form 'vol': the expression for its current follows 'value=' or 'cur='".into()),
        ("f1 a 0 value={i(v1)}", "'f1' has no form 'value': it takes a voltage source and a gain, and a 'b' source takes expressions".into()),
        ("h1 a 0 table {i(v1)} = (0,0) (1,5)", "'h1' has no form 'table': it takes a voltage source and a gain, and a 'b' source takes expressions".into()),
        ("e1 a 0 b 0 2 max=1", "'e1' has no parameter 'max'".into()),
        ("e1 a 0 b 0 table (0,0) (1,5) x=1", "'e1' has no parameter 'x'".into()),
        ("e1 a 0 b 0 table", "a table needs pairs of numbers, as in (0, 0) (1, 5)".into()),
        ("e1 a 0 table {v(b)}", "a table needs pairs of numbers, as in (0, 0) (1, 5)".into()),
        ("g1 a 0 b 0 table (0,0) (1,5) m=", "expected a value after 'm='".into()),
        ("e1 a 0 table", "expected an expression after 'table', as in table {v(a)} = (0, 0) (1, 5)".into()),
        ("e1 a 0 b 0 table (0,0) (1)", "a table needs pairs of numbers, as in (0, 0) (1, 5)".into()),
        ("e1 a 0 table {v(a)} (0,0) (1,5) m=2", "'e1' gives a voltage, which is the same for any number of copies: remove 'm=2'".into()),
    ];
    check(&cases.iter().map(|(a, b)| (*a, b.as_str())).collect::<Vec<_>>());
    // They can be names of nodes.
    let c = circuit("e1 a 0 delay 0 2\nr1 delay 0 1\nr2 a 0 1\ne2 pwl 0 (delay, 0) 2\nr3 pwl 0 1");
    assert_eq!(common::nodes(&c, "e1"), ["a", "0", "delay", "0"]);
}

#[test]
fn parameters_and_functions() {
    check(&[
        (".param x", "expected 'name = value' at 'x'"),
        (".param x=", "expected a value after 'x='"),
        (".param 5=x", "'5' cannot be the name of a parameter"),
        (".param x=y y=x\nr1 a 0 r={x}", "parameter 'x' depends on itself"),
        (".param out={inn} in=1\nr1 a 0 r={out}", "unknown parameter 'inn' (did you mean 'in'?)"),
        (".func f(x)", "function 'f' has no body"),
        (".func f(x) {f(x)}\nr1 a 0 {f(1)}", "function 'f' calls itself"),
        (".func f(x,x) {x}", "argument 'x' appears twice"),
        (".func (x) {x}", "expected a function such as 'f(x, y) = x*y'"),
    ]);
    check_errors(&[(".func f(x) {x}\nr1 a 0 {f(1,2)}", "test.cir:3: function 'f' takes one argument, not 2")]);
}

#[test]
fn subcircuits_and_conditions() {
    let s = "\n.subckt sub a b\nr1 a b 1\n.ends";
    check(&[
        ("x1", "'x1' does not say which subcircuit it calls"),
        (&format!("x1 a 0 sup{s}"), "unknown subcircuit 'sup' (did you mean 'sub'?)"),
        (&format!("x1 a sub{s}"), "'x1' connects 1 nodes, but 'sub' has 2 ports (a b)"),
        (&format!("x1 a b c sub{s}"), "'x1' connects 3 nodes, but 'sub' has 2 ports (a b)"),
        (".subckt s a a\n.ends", "port 'a' appears twice"),
        (".subckt\n.ends", "this subcircuit has no name"),
        (".subckt s a", "this subcircuit is never closed: '.ends' is missing"),
        (".ends", "'.ends' without '.subckt'"),
        (".if (1)", "this condition is never closed: '.endif' is missing"),
        (".endif", "'.endif' without '.if'"),
        (".if (x)\n.endif", "unknown parameter 'x'"),
        (".if\n.endif", "expected an expression"),
        (".control\nrun", "'.control' without '.endc'"),
        (".endc", "'.endc' without '.control'"),
        (".global", "'.global' needs the names of nodes"),
        ("+ r1 a 0 1", "'+' continues a line, but there is no line before it"),
    ]);
    check_errors(&[
        // The `.ends` of the inner one was forgotten.
        (".subckt s a\n.subckt t a\nr1 a 0 1\n.ends s", "test.cir:5: '.ends s' stands inside subcircuit 't' (test.cir:3), whose own '.ends' is missing"),
        (".subckt r a\n.subckt s a\n.if (1)\n.subckt t a\nr1 a 0 1\n.ends r", "test.cir:7: '.ends r' stands inside subcircuit 't' (test.cir:5), whose own '.ends' is missing"),
        (".if (1)\n.else\n.elseif (1)\n.endif", "test.cir:4: '.elseif' after '.else'"),
        // There is no order in which this makes sense.
        (".param x=1\n.if (x==1)\n.param x=2\n.endif", "test.cir:3: this condition depends on a parameter that its own branch changes"),
    ]);
}

#[test]
fn an_error_inside_a_subcircuit_names_the_instance() {
    check_errors(&[(
        ".subckt in a w=1\nr1 a 0 r={1/w}\n.ends\n.subckt out a\nx1 a in\nx2 a in w=0\n.ends\nx1 n out",
        "test.cir:3: division by zero in '{1/w}' (in x1.x2)",
    )]);
}

#[test]
fn things_that_deserve_a_warning() {
    check_warnings(&[
        ("r1 a 0 r=1k r=2k", "test.cir:2: 'r' is given more than once for 'r1': the last value counts"),
        (".subckt s a\nr1 a 0 1\n.ends\n.subckt s a\nr1 a 0 2\n.ends\nx1 a s", "test.cir:5: subcircuit 's' is already defined at test.cir:2: this one is ignored"),
        (".subckt s a\nr1 a 0 1\n.ends t\nx1 a s", "test.cir:4: '.ends t' closes subcircuit 's' (test.cir:2), as in ngspice"),
        ("r1 a 0 1\n.end\nr2 a 0 1", "test.cir:4: text after '.end' (test.cir:3) is part of the circuit, as in ngspice"),
        (".param a=1 dev/gauss=0.1\nr1 a 0 1", "test.cir:2: 'dev/gauss' has no effect: statistics are described by functions such as agauss()"),
        (
            ".model x r rsh=100 sw_et=0 p2=300 q2=0.1 p3=0\nr1 a 0 x l=1u w=1u",
            "test.cir:2: model 'x': 'p2' and 'q2' are ignored, as in ngspice: the resistance does not depend on the voltage",
        ),
        (
            ".model x r rsh=100 isnoisy=0\nr1 a 0 x l=1u w=1u",
            "test.cir:2: model 'x': 'isnoisy = 0' is ignored, as in ngspice: the resistor has thermal noise",
        ),
        (
            ".osdi psp103.osdi\nr1 a 0 1k",
            "test.cir:2: '.osdi' has no effect: compiled Verilog-A models are not loaded",
        ),
    ]);
    // The same thing in many places is reported once.
    let c = circuit(".subckt s a r=1k\nr1 a 0 {r}\n.ends\nx1 a s w=1\nx2 a s w=1\nx3 a s w=1\nx4 a s w=1");
    assert_eq!(c.warnings.len(), 1, "{:?}", c.warnings);
}

#[test]
fn the_title_line_is_not_a_card() {
    let deck = common::parse(".option scale=1u\nr1 a 0 1\n").unwrap();
    let c = deck.elaborate(&Default::default()).unwrap();
    assert_eq!(c.warnings, ["test.cir:1: the first line is the title and was not read as a card: '.option scale=1u'"]);
    assert_eq!(c.devices.len(), 1);
}

/// The cause of an error is often a card that was left out before: here a model that stands
/// in the first line.
#[test]
fn an_error_comes_with_what_was_noticed_before_it() {
    let failure = |text: &str| common::parse(text).and_then(|d| d.elaborate(&Variant::default())).unwrap_err();
    let e = failure(".model dd d\nd1 a 0 dd\n");
    assert_eq!(e.to_string(), "test.cir:2: unknown model 'dd'");
    assert_eq!(e.warnings, ["test.cir:1: the first line is the title and was not read as a card: '.model dd d'"]);
    // Noticed while the text is read, and while the circuit is made from it.
    let e = failure("t\n.disto dec 10 1 1g\n.subckt s a\nr1 a 0 1\n");
    assert_eq!(e.warnings, ["test.cir:2: '.disto' is not supported: ignored"]);
    let e = failure("t\n.disto dec 10 1 1g\nr1 a 0 r=1k r=2k\nr2 a 0 4k7\n");
    assert_eq!(e.warnings.len(), 2, "{:?}", e.warnings);
    assert!(e.warnings[1].contains("'r' is given more than once"), "{:?}", e.warnings);
}

#[test]
fn words_after_a_complete_card_are_not_dropped() {
    check(&[
        (".include parts.inc extra", "unexpected 'extra' after '.include'"),
        (".lib parts.lib tt extra", "unexpected 'extra' after '.lib'"),
    ]);
    check_errors(&[
        (".if (1)\nr1 a 0 1\n.else (2)\n.endif", "test.cir:4: unexpected '(2)' after '.else'"),
        (".if (1)\nr1 a 0 1\n.endif x", "test.cir:4: unexpected 'x' after '.endif'"),
        (".subckt s a\nr1 a 0 1\n.ends s t\nx1 a s", "test.cir:4: unexpected 't' after '.ends'"),
        ("r1 a 0 1\n.end r2 a 0 1", "test.cir:3: unexpected 'r2 a 0 1' after '.end'"),
        (".lib tt\nr1 a 0 1\n.endl tt ff", "test.cir:4: unexpected 'ff' after '.endl'"),
    ]);
}

#[test]
fn a_multiplier_that_goes_nowhere_is_reported() {
    check_warnings(&[(
        ".subckt s a m=1\nr1 a 0 1k\n.ends\nx1 a s m=4",
        "test.cir:5 (in x1): subcircuit 's' declares 'm' and never uses it: 'm=4' has no effect",
    )]);
    for quiet in [
        ".subckt s a m=1\nr1 a 0 1k\n.ends\nx1 a s m=1",
        ".subckt s a m=1\nr1 a 0 1k m={m}\n.ends\nx1 a s m=4",
        ".subckt s a\nr1 a 0 1k\n.ends\nx1 a s m=4",
    ] {
        assert!(circuit(quiet).warnings.is_empty(), "{quiet}: {:?}", circuit(quiet).warnings);
    }
}

/// ngspice reads the files that the first line names before it sets the line
/// aside as the title: 1 V over the 1 kOhm of the deck and the 1 kOhm of the
/// file gave -2 mA there, and -1 mA with a blank before the card.
#[test]
fn a_first_line_that_names_a_file_is_read() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-first-line", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("k.inc"), "r2 a 0 1k\n").unwrap();
    std::fs::write(folder.join("k.lib"), ".lib tt\nr2 a 0 1k\n.endl\n.lib ff\nr2 a 0 500\n.endl\n").unwrap();
    let read = |first: &str| {
        let text = format!("{first}\nv1 a 0 1\nr1 a 0 1k\n.op\n.end\n");
        Deck::parse(&text, &folder.join("test.cir"), &Dialect::default()).and_then(|d| d.elaborate(&Variant::default()))
    };
    for (first, r2) in [
        (".include k.inc", 1e3),
        (".INCLUDE 'k.inc'", 1e3),
        (".inc k.inc", 1e3),
        ("\u{feff}.include k.inc", 1e3),
        (".lib k.lib tt", 1e3),
        (".LIB 'k.lib' ff", 500.0),
    ] {
        let c = read(first).unwrap_or_else(|e| panic!("{first}: {e}"));
        assert_eq!(c.warnings, [""; 0], "{first}");
        assert_eq!(param(&c, "r2", "r"), r2, "{first}");
    }
    // Not at the start of the line, or without a section: a title like any other.
    for first in [" .include k.inc", "\t.lib k.lib tt", ".lib k.lib"] {
        let c = read(first).unwrap_or_else(|e| panic!("{first}: {e}"));
        assert!(c.find_device("r2").is_none(), "{first}");
        assert_eq!(c.warnings.len(), 1, "{first}: {:?}", c.warnings);
        assert!(c.warnings[0].contains("the first line is the title and was not read as a card"), "{first}: {:?}", c.warnings);
    }
    // What it names must be there, as on any other line.
    let missing = read(".include none.inc").err().map(|e| e.to_string()).unwrap_or_default();
    assert!(missing.starts_with(&format!("{}:1: ", folder.join("test.cir").display())), "{missing}");
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_missing_m_is_explained() {
    check_errors(&[(
        ".subckt s a\nr1 a 0 {1k*m}\n.ends\nx1 a s m=4",
        "test.cir:3: unknown parameter 'm' (to use the multiplier in an expression, declare 'm=1' on the '.subckt' line) (in x1)",
    )]);
}

#[test]
fn a_netlist_without_a_title_loses_its_first_line_with_a_warning() {
    for first in ["v1 in 0 1.8", "R1 a 0 1k", "XM1 d g 0 0 nch L=0.15 W=1"] {
        let c = common::parse(&format!("{first}\nr2 a 0 1\n")).unwrap().elaborate(&Default::default()).unwrap();
        assert_eq!(c.warnings, [format!("test.cir:1: the first line is the title and was not read, although it looks like an element: '{first}'")]);
    }
    // Any card, whether it is known, supported or misspelt. The two that name a
    // file are read by ngspice at the start of the line, and only there.
    for first in [
        " .lib 'k.lib' tt", "\t.include k.inc", ".lib tt", ".param w=1", ".option scale=1u", ".TEMP 50", ".global vdd", ".subckt s a", ".model n nmos",
        ".if (1)", ".control", ".func f(x) {x}", ".measure tran t when v(a)=1", ".step r1 1 2 1", ".parm w=1", "  .op",
    ] {
        let c = common::parse(&format!("{first}\nr2 a 0 1\n")).unwrap().elaborate(&Default::default()).unwrap();
        assert_eq!(c.warnings, [format!("test.cir:1: the first line is the title and was not read as a card: '{}'", first.trim())]);
    }
    for title in [".title RC", ".5 um process", "... and so on", "RC low pass 1k", "Version 2 of the amp", "** sch_path: /a/b.sch", "test2 of the bandgap at 27"] {
        let c = common::parse(&format!("{title}\nr2 a 0 1\n")).unwrap().elaborate(&Default::default()).unwrap();
        assert!(c.warnings.is_empty(), "{title}: {:?}", c.warnings);
    }
}

#[test]
fn a_parameter_that_is_replaced_is_reported() {
    check_warnings(&[
        (".param a=1\n.param a=2\nr1 a 0 {a}", "test.cir:3: 'a' is defined again: '2' replaces '1'"),
        (".subckt s a w=1 w=2\nr1 a 0 {w}\n.ends\nx1 a s", "test.cir:2: 'w' is defined again: '2' replaces '1'"),
    ]);
    let c = circuit(".param a=1\n.param a=1\nr1 a 0 {a}");
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
}

#[test]
fn a_multiplier_on_a_voltage_source_is_refused() {
    // ngspice stops at most of these; on a behavioural source it multiplies the
    // voltage, which is not what parallel copies do.
    let refused = |name: &str| format!("'{name}' gives a voltage, which is the same for any number of copies: remove 'm=3'");
    for (deck, name) in [
        ("v1 a 0 1 m=3", "v1"),
        ("v1 c 0 1\ne1 a 0 c 0 2 m=3", "e1"),
        ("v1 c 0 1\nh1 a 0 v1 2 m=3", "h1"),
        ("b1 a 0 v=1 m=3", "b1"),
        ("e1 a 0 value={1} m=3", "e1"),
    ] {
        let found = common::error(deck);
        assert!(found.ends_with(&refused(name)), "{deck}: {found}");
    }
    // One copy, and the copies of a subcircuit, are fine.
    circuit("v1 a 0 1 m=1\nr1 a 0 1\n.subckt s a\nv1 a 0 1\n.ends\nx1 b s m=3\nr2 b 0 1");
}
