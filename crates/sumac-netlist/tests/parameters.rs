/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Parameters: values, scopes, defaults, functions and conditions.
//! Expected numbers were obtained from ngspice 47 in HSPICE mode, unless a test
//! says why Sumac differs.

mod common;

use common::*;
use sumac_netlist::{Deck, Dialect, Variant};

#[test]
fn numbers_and_units() {
    let cards = ".param a=1.5k b=2meg c=3m d=6.255e-015 e=.5 f=1. g=4.148E-09 h=1e3k i=5volts j=10uF k=-2.5e-3k";
    let c = circuit(&format!("{cards}\nr1 x 0 r={{a}}\nr2 x 0 r={{b}}\nr3 x 0 r={{c}}\nr4 x 0 r={{1e15*d}}\nr5 x 0 r={{e}}\nr6 x 0 r={{f}}\nr7 x 0 r={{1e9*g}}\nr8 x 0 r={{h}}\nr9 x 0 r={{i}}\nr10 x 0 r={{j}}\nr11 x 0 r={{-k}}"));
    let expected = [1.5e3, 2e6, 3e-3, 6.255, 0.5, 1.0, 4.148, 1e6, 5.0, 1e-5, 2.5];
    for (k, expected) in expected.into_iter().enumerate() {
        close!(param(&c, &format!("r{}", k + 1), "r"), expected);
    }
    // Thousandths of an inch only exist on element lines. In expressions, ngspice
    // takes `mil` for `m`, which cannot be what anybody means.
    close!(param(&circuit("r1 a 0 1mil"), "r1", "r"), 25.4e-6);
    check_errors(&[(
        "r1 a 0 r={1mil}",
        "test.cir:2: '1mil' is not a number inside an expression: write 25.4u for a thousandth of an inch, 1m for a thousandth",
    )]);
}

#[test]
fn operators_and_precedence() {
    assert_eq!(
        values("", ["2^3^2", "-2^2", "2**-1", "2--1", "7 \\ 2", "-7 \\ 2", "(-7) \\ 2", "-3%2", "1?2:0?3:4", "10 - - 3"]),
        [64.0, -4.0, 0.5, 3.0, 3.0, -3.0, 3.0, -1.0, 2.0, 13.0]
    );
    // Where a sign follows an operator, ngspice gives 8, 4 and 26.2222.
    assert_eq!(values(".param a=2 b=3", ["2*-2**2", "a*-b+2", "a*-b^2+26"]), [-8.0, -4.0, 8.0]);
    assert_eq!(values(".param a=2 b=3", ["a*-b", "a*(-b)", "!a", "!0", "a==2 && b!=2", "a>b || a>=2", "a<b", "a<=1"]), [-6.0, -6.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0]);
}

/// The value of a behavioural source that reads at most node `a`, held at 0 V.
fn behaviour_value(expression: &str) -> f64 {
    let c = circuit(&format!("r1 a 0 1\nb1 n 0 v={expression}"));
    let program = &device(&c, "b1").behavior.as_ref().unwrap().program;
    program.value(&vec![0.0; device(&c, "b1").behavior.as_ref().unwrap().inputs.len()])
}

// ngspice's numparam ranks `==` with `<` and works from left to right, while
// its behavioural sources rank `==` below `<`, as C does.
#[test]
fn comparisons_rank_alike_in_parameters_but_not_in_behavioural_sources() {
    assert_eq!(values("", ["2 == 1 < 3", "-4 == 2 < 1.19", "2 != 1 < 1"]), [1.0, 1.0, 0.0]);
    // A behavioural source that is constant still has C's ranking.
    assert_eq!(behaviour_value("2 == 1 < 3"), 0.0);
    assert_eq!(behaviour_value("{2 == 1 < 3} + 0*v(a)"), 0.0);
}

#[test]
fn powers_of_numbers_below_and_at_zero_follow_hspice() {
    assert_eq!(
        values(".param n=-2 z=0", ["n^3", "n^2", "z^0", "pow(z,0)", "pow(n,3)", "pwr(n,3)", "pwr(n,2)"]),
        [-8.0, 4.0, 0.0, 1.0, -8.0, 8.0, 4.0]
    );
    // HSPICE rounds the exponent of a negative number, and has 0 for 1/0^1. That
    // is never wanted in a parameter.
    check_errors(&[
        ("r1 a 0 r={(-2)^0.5}", "test.cir:2: negative number to a fractional power in '{(-2)^0.5}'"),
        ("r1 a 0 r={0^-1}", "test.cir:2: zero to a negative power in '{0^-1}'"),
    ]);
}

#[test]
fn functions() {
    assert_eq!(
        values("", ["sqrt(16)", "abs(-3)", "min(3,2)", "max(3,2)", "exp(0)", "ln(exp(2))", "log(exp(2))", "log10(1000)", "floor(-1.5)", "ceil(-1.5)", "int(-1.5)", "nint(2.5)"]),
        [4.0, 3.0, 2.0, 3.0, 1.0, 2.0, 2.0, 3.0, -2.0, -1.0, -1.0, 2.0]
    );
    assert_eq!(
        values("", ["sgn(-3)", "sgn(0)", "10*sin(0.5)", "10*cos(0.5)", "10*tan(0.5)", "10*tanh(0.5)", "10*sinh(0.5)", "10*cosh(0.5)", "10*asin(0.5)", "10*acos(0.5)", "10*atan(0.5)", "ternary_fcn(1,2,3)"]),
        [-1.0, 0.0, 4.7943, 8.7758, 5.4630, 4.6212, 5.2110, 11.2763, 5.2360, 10.4720, 4.6365, 2.0]
    );
}

#[test]
fn quotes_braces_and_blanks_around_equal_signs() {
    let cards = ".param a = 3  b= {a*2} c ='a * 2' d={\"a*2\"} e = {1+{a}} f=a g = (a + 1) h = a + 1";
    assert_eq!(values(cards, ["b", "c", "d", "e", "f", "g", "h"]), [6.0, 6.0, 6.0, 4.0, 3.0, 4.0, 4.0]);
    // Without quotes ngspice stops at the first blank.
    let c = circuit(".param a=3 h = a + 1");
    assert_eq!(c.warnings, ["test.cir:2: ngspice reads only 'a' of the value of 'h', because it has blanks but no quotes"]);
    assert!(circuit(".param h = 3 + 1").warnings.is_empty());
}

#[test]
fn letter_case_does_not_matter() {
    assert_eq!(values(".PARAM Alpha=2\n.Param BETA='ALPHA*3'", ["beta", "SQRT(aLPha*2)"]), [6.0, 2.0]);
}

#[test]
fn order_does_not_matter_and_the_last_value_wins() {
    assert_eq!(values(".param a={b*2} b={c+1}\n.param c=3", ["a"]), [8.0]);
    assert_eq!(values(".param a=1\n.param b={a} a=2\n.param a=5", ["b"]), [5.0]);
    // Even after the end, as ngspice reads on.
    assert_eq!(values(".param a=1\n.end\n.param a=2", ["a"]), [2.0]);
}

#[test]
fn long_chains_of_parameters() {
    let mut cards = String::from(".param p0=1\n");
    for k in 1..20_000 {
        cards += &format!(".param p{k}={{p{}+1}}\n", k - 1);
    }
    let started = std::thread::Builder::new().stack_size(2 << 20);
    let run = move || values(&cards, ["p19999"]);
    assert_eq!(started.spawn(run).unwrap().join().unwrap(), [20_000.0]);
}

const CELL: &str = "
.subckt cell a b w=1 l={w/2} \n.param area={w*l} scaled='2*area'
r1 a b r={w}\nr2 a b r={l}\nr3 a b r={area}\nr4 a b r={scaled}\n.ends\n";

fn cell(call: &str) -> [f64; 4] {
    let c = circuit(&format!("{CELL}{call}"));
    ["x1.r1", "x1.r2", "x1.r3", "x1.r4"].map(|r| param(&c, r, "r"))
}

#[test]
fn subcircuit_defaults_and_overrides() {
    assert_eq!(cell("x1 a 0 cell"), [1.0, 0.5, 0.5, 1.0]);
    assert_eq!(cell("x1 a 0 cell w=4"), [4.0, 2.0, 8.0, 16.0]);
    assert_eq!(cell("x1 a 0 cell w=4 l=1"), [4.0, 1.0, 4.0, 8.0]);
    // A caller can set what is computed inside as well.
    assert_eq!(cell("x1 a 0 cell w=4 area=7"), [4.0, 2.0, 7.0, 14.0]);
    assert_eq!(cell("x1 a 0 cell params: w = 4  l = '1+1'"), [4.0, 2.0, 8.0, 16.0]);
    // The arguments are seen by the other arguments.
    assert_eq!(cell("x1 a 0 cell l=0.5 w={l*2}"), [1.0, 0.5, 0.5, 1.0]);
}

#[test]
fn arguments_mean_the_callers_parameter_of_the_same_name() {
    let c = circuit(".param w=9\n.subckt cell a b w=1\nr1 a b r={w}\n.ends\nx1 a 0 cell w=w\nx2 a 0 cell w={w*2}");
    assert_eq!((param(&c, "x1.r1", "r"), param(&c, "x2.r1", "r")), (9.0, 18.0));
}

#[test]
fn names_are_looked_up_through_the_callers() {
    let deck = ".param g=1 h=1
.subckt inner a b\nr1 a b r={g}\nr2 a b r={h}\n.ends
.subckt outer a b g=5\nx1 a b inner\n.ends
x1 a 0 inner\nx2 a 0 outer\nx3 a 0 outer g=7";
    let c = circuit(deck);
    let r = |name: &str| param(&c, name, "r");
    assert_eq!([r("x1.r1"), r("x2.x1.r1"), r("x3.x1.r1")], [1.0, 5.0, 7.0]);
    assert_eq!([r("x1.r2"), r("x2.x1.r2"), r("x3.x1.r2")], [1.0; 3]);
}

#[test]
fn an_unknown_argument_is_an_error() {
    // Like an unknown parameter of a device. ngspice only refuses it if the
    // subcircuit has no parameters at all, and says nothing otherwise.
    let cell = ".subckt cell a b wide=1\n.param half={wide/2}\nr1 a b r={wide}\n.ends\n.param frob=1";
    let plain = ".subckt plain a b\nr1 a b 1k\n.ends";
    check_errors(&[
        (&format!("{cell}\nx1 a 0 cell wide=2 wode=3"), "test.cir:7: subcircuit 'cell' has no parameter 'wode' (did you mean 'wide'?) (in x1)"),
        (&format!("{cell}\nx1 a 0 cell frob=3"), "test.cir:7: subcircuit 'cell' has no parameter 'frob' (in x1)"),
        (&format!("{plain}\nx1 a 0 plain frob=3"), "test.cir:5: subcircuit 'plain' has no parameter 'frob' (in x1)"),
        (&format!("{plain}\nx1 a 0 plain w=3"), "test.cir:5: subcircuit 'plain' has no parameter 'w' (in x1)"),
    ]);
    // One that the subcircuit sets for itself can be given.
    assert_eq!(circuit(&format!("{cell}\nx1 a 0 cell half=2")).warnings, [""; 0]);
}

/// Symbols of the SKY130 kit give a length to transistors with a fixed one, and
/// write the number of capacitors twice.
#[test]
fn arguments_that_kits_give_to_every_device() {
    let deck = |args: &str| format!(".subckt cap a b area=1\nc1 a b {{1p*area}}\n.ends\n.param n=3\nx1 a 0 cap {args}");
    let ignored = |name: &str| format!("test.cir:6: subcircuit 'cap' has no parameter '{name}': ignored, as in ngspice");
    for args in ["l=2", "mf=1", "mult=1", "mf=1 m=4", "area=2 mf=4 m=4", "m=4 mult=4.0", "mf={n} m={n}", "b=0"] {
        let name = ["l", "mult", "mf", "b"].into_iter().find(|n| args.contains(&format!("{n}="))).unwrap();
        check_warnings(&[(&deck(args), &ignored(name))]);
    }
    for args in ["mf=4", "mf=4 m=1", "mf={n}", "mf={n} m={n+1}"] {
        check_errors(&[(&deck(args), "test.cir:6: subcircuit 'cap' has no parameter 'mf' (in x1)")]);
    }
    check_errors(&[(&deck("b=2"), "test.cir:6: subcircuit 'cap' has no parameter 'b' (in x1)")]);
}

#[test]
fn a_parameter_may_be_called_as_or_temp_and_so_on() {
    assert_eq!(values(".param as=2 is=3 v=4 i=5 l=6", ["as", "is", "v+i", "l"]), [2.0, 3.0, 9.0, 6.0]);
}

#[test]
fn what_is_not_used_need_not_make_sense() {
    // Libraries have cells for which parameters are missing.
    circuit(".subckt unused a b\nr1 a b r={missing}\n.model m nmos level=99 vto={nothing}\n.ends\n.param x={gone}\nr1 a 0 1");
}

#[test]
fn functions_defined_in_the_netlist() {
    let cards = ".func twice(x) {2*x}\n.func f(a,b) = 'a*twice(b)+k'\n.param k=1 g(x)='x*x' h() = '7'";
    assert_eq!(values(cards, ["twice(4)", "f(2,3)", "g(3)", "h()", "g(g(2))"]), [8.0, 13.0, 9.0, 7.0, 16.0]);
    // Arguments hide parameters.
    assert_eq!(values(".param x=100\n.func f(x) {x+1}", ["f(1)", "x"]), [2.0, 100.0]);
    // One defined in a subcircuit is unknown elsewhere.
    let c = circuit(".func f(x) {x}\n.subckt s a b\n.func f(x) {10*x}\nr1 a b r={f(2)}\n.ends\nx1 a 0 s\nr1 a 0 r={f(2)}");
    assert_eq!((param(&c, "x1.r1", "r"), param(&c, "r1", "r")), (20.0, 2.0));
}

#[test]
fn conditions_choose_cards() {
    let deck = |k: i32| format!(".param k={k}\n.if (k==1)\nr1 a 0 1\n.param q=10\n.elseif (k==2)\nr1 a 0 2\n.param q=20\n.if (k<0)\nr3 a 0 1\n.endif\n.else\nr1 a 0 3\n.param q=30\n.endif\nr2 a 0 r={{q}}");
    for k in 1..4 {
        let c = circuit(&deck(k));
        assert_eq!((param(&c, "r1", "r"), param(&c, "r2", "r")), (k as f64, 10.0 * k as f64));
        assert_eq!(c.devices.len(), 2);
    }
}

#[test]
fn conditions_in_a_subcircuit_depend_on_its_arguments() {
    let c = circuit(".subckt s a b big=0\n.if (big)\nr1 a b 1meg\n.else\nr1 a b 1\n.endif\n.ends\nx1 a 0 s\nx2 a 0 s big=1");
    assert_eq!((param(&c, "x1.r1", "r"), param(&c, "x2.r1", "r")), (1.0, 1e6));
}

#[test]
fn models_and_subcircuits_can_be_chosen_by_conditions() {
    let deck = |k: i32| {
        format!(".param k={k}\n.if (k)\n.model rm r rsh=10\n.subckt s a b\nr1 a b 5\n.ends\n.else\n.model rm r rsh=20\n.subckt s a b\nr1 a b 6\n.ends\n.endif\nr1 a 0 rm l=1 w=1\nx1 a 0 s")
    };
    for (k, sheet, inside) in [(1, 10.0, 5.0), (0, 20.0, 6.0)] {
        let c = circuit(&deck(k));
        assert_eq!(c.models[0].params.get("rsh"), Some(sheet));
        assert_eq!(param(&c, "x1.r1", "r"), inside);
    }
}

#[test]
fn a_run_can_replace_parameters() {
    let deck = ".param a=1 b={a*2}\nr1 a 0 r={b}\n.subckt s a b a=5\nr1 a b r={a}\n.ends\nx1 a 0 s";
    let v = Variant { params: vec![("A".into(), 10.0)], ..Variant::default() };
    let c = variant(deck, &v).unwrap();
    assert_eq!((param(&c, "r1", "r"), param(&c, "x1.r1", "r")), (20.0, 5.0));
    let v = Variant { params: vec![("aa".into(), 10.0)], ..Variant::default() };
    assert_eq!(variant(".param ab=1", &v).unwrap_err().to_string(), "test.cir:0: the netlist has no global parameter 'aa' (did you mean 'ab'?)");
}

#[test]
fn temperature_in_expressions() {
    let deck = ".param k={temper+1}\nr1 a 0 r={k}\n.model rm r rsh={temper}\nr2 a 0 rm l=1 w=1";
    let at = |temp| {
        let c = variant(deck, &Variant { temp, ..Variant::default() }).unwrap();
        (c.options.temp, param(&c, "r1", "r"), c.models[0].params.get("rsh").unwrap())
    };
    assert_eq!(at(None), (27.0, 28.0, 27.0));
    assert_eq!(at(Some(85.0)), (85.0, 86.0, 85.0));
    let c = circuit(&format!("{deck}\n.temp 50\n.option temp=60"));
    assert_eq!((c.options.temp, param(&c, "r1", "r")), (50.0, 51.0));
    let c = circuit(&format!("{deck}\n.option temp=60"));
    assert_eq!((c.options.temp, param(&c, "r1", "r")), (60.0, 61.0));
}

#[test]
fn random_expressions_agree_with_ngspice() {
    let golden = golden_expressions(include_str!("data/expressions.golden"));
    let resistors: String = golden.iter().enumerate().map(|(k, (_, e))| format!("r{k} a 0 r={{{e}}}\n")).collect();
    let c = circuit(&format!(".param a=1.5 b=-2.25 c=3.0 d=0.125 e1=-0.5 f=7.0 g=0.001 k9=42.0\n{resistors}"));
    compare_expressions(&golden, |k| {
        let r = param(&c, &format!("r{k}"), "r");
        // The last bit of a tangent is not the same in every mathematics library:
        // of 42 it is 0.63 of a unit off on macOS, where the file was made, and
        // 0.37 to the other side with glibc. As an exponent it weighs more: a^t
        // is exp(t ln a), so the terms of this one are larger than its value by
        // t ln a.
        let exponent = if golden[k].1 == "k9^tan(k9)+min(b,b/g/a)" { 42f64.tan() * 42f64.ln() } else { 0.0 };
        (r, r.abs() * (1.0 + exponent))
    });
}

#[test]
fn a_factor_of_zero_switches_the_rest_off() {
    // As in a kit when mismatch is off: the size of this instance would be a
    // mistake in the term that is not used.
    let cell = "x1 a s w=0\n.subckt s a w=1\nr1 a 0 {5+off*(1/w)}\n.ends\n";
    assert_eq!(param(&circuit(&format!("{cell}.param off=0")), "x1.r1", "r"), 5.0);
    check_errors(&[
        (&format!("{cell}.param off=1"), "test.cir:4: division by zero in '{5+off*(1/w)}' (in x1)"),
        // What is wrong for all instances is a mistake in any case.
        ("r1 a 0 {5+0*(1/0)}", "test.cir:2: division by zero in '{5+0*(1/0)}'"),
        ("r1 a 0 {5+0*x}\n.param x='sqrt(-1)'", "test.cir:3: square root of a negative number in 'sqrt(-1)'"),
    ]);
}

/// What ngspice 47 does: `agauss` and `gauss` with a spread or a count of 0 give the nominal value,
/// even if the other of the two divides by zero.
#[test]
fn a_random_value_without_spread_needs_no_other_argument() {
    let cell = |value: &str| format!("x1 a s z=0\n.subckt s a z=1\nr1 a 0 {{{value}}}\n.ends\n");
    for law in ["agauss", "gauss"] {
        for args in ["3,1/z,0", "3,1/z,z", "3,z/z,0", "3,z,1/z", "3,1/0,0", "3,1/sqrt(z),-1"] {
            assert_eq!(param(&circuit(&cell(&format!("{law}({args})"))), "x1.r1", "r"), 3.0, "{law}({args})");
        }
    }
    for value in ["agauss(3,1/z,1)", "gauss(3,1/z,1)", "agauss(3,1,1/z)", "agauss(1/z,1,0)", "aunif(3,1/z)", "unif(3,1/z)", "limit(3,1/z)", "3+1/z"] {
        check_errors(&[(&cell(value), &format!("test.cir:4: division by zero in '{{{value}}}' (in x1)"))]);
    }
}

#[test]
fn a_continuation_line_that_was_joined_to_the_one_before() {
    // As in parameters/invariant.spice of the combined SKY130 library.
    let c = circuit(".param a = 'b-1' + b = '0 - 2.5'\n+ c = 'a*2'\nr1 x 0 r={-a}\nr2 x 0 r={-b}\nr3 x 0 r={-c}");
    for (name, value) in [("r1", 3.5), ("r2", 2.5), ("r3", 7.0)] {
        close!(param(&c, name, "r"), value);
    }
    assert_eq!(c.warnings, ["test.cir:2: a '+' between two parameters is ignored: was a continuation line joined to the one before?"]);
    check_errors(&[
        (".param a = 1 +", "test.cir:2: expected 'name = value' at '+'"),
        (".param a = 1 * b = 2", "test.cir:2: expected 'name = value' at '*'"),
        (".param a = b = 2", "test.cir:2: expected a value after 'a='"),
    ]);
}

#[test]
fn threads_can_share_a_deck() {
    let text = "t\n.param k=agauss(1,0.1,1)\n.subckt cell a l=1\nr1 a 0 {agauss(100,10,1)*k}\nm1 a a 0 0 n l=1u w=1u\n\
                .model n nmos level=54 vth0={agauss(0.4,0.01,1)*(1+l)}\n.ends\n"
        .to_string()
        + &(0..50).map(|k| format!("x{k} n{k} cell\n")).collect::<String>();
    let deck = Deck::parse(&text, "test.cir".as_ref(), &Dialect::default()).unwrap();
    let run = |seed: u64| {
        let c = deck.elaborate(&Variant { seed: Some(seed), ..Variant::default() }).unwrap();
        let nodes: Vec<&str> = (0..c.node_count()).map(|n| c.node_name(n as u32)).collect();
        // Printed numbers identify every bit.
        format!("{nodes:?} {:?} {:?}", c.devices, c.models)
    };
    let alone: Vec<String> = (0..4).map(run).collect();
    let together: Vec<String> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..4).map(|k| s.spawn(move || run(k))).collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert!(alone == together);
    assert_ne!(alone[0], alone[1]);
}
