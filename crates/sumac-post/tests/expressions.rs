/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Expressions against values worked out on paper and against what ngspice 47 prints.

mod common;

use common::{Bench, Plot};
use sumac_post::{eval, number, parse, parse_list, scalar, signals, Function, Kind, Row, Values};

/// The vectors that the runs of ngspice behind these tests had: `vv` is 0 to 5, `c1` is 3 + 4j.
fn bench() -> Bench {
    let tran = Plot::new("tran1", Kind::Tran)
        .real("time", "s", &[0.0, 1.0, 2.0, 4.0, 5.0, 6.0])
        .real("v(a)", "V", &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0])
        .real("v(b)", "V", &[1.0, 1.0, 1.0, 2.0, 2.0, 2.0])
        .real("i(v1)", "A", &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0])
        .real("v(in+)", "V", &[7.0; 6])
        .real("v(3)", "V", &[8.0; 6])
        .real("v(data[3])", "V", &[9.0; 6])
        .real("v(vdd)", "V", &[10.0; 6])
        .real("@m1[id]", "A", &[1e-3; 6])
        .real("vv", "", &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0])
        .complex("c1", "", &[[3.0, 4.0]]);
    let ac = Plot::new("ac1", Kind::Ac)
        .complex("frequency", "Hz", &[[10.0, 0.0], [100.0, 0.0], [1000.0, 0.0]])
        .complex("v(out)", "V", &[[1.0, 0.0], [0.5, -0.5], [0.0, -0.1]]);
    Bench {
        plots: vec![tran, ac],
        parameters: vec![("vdd".to_string(), 1.8), ("gain".to_string(), 3.0)],
        functions: [("double", vec!["x"], "x*2"), ("across", vec!["p", "n"], "v(p)-v(n)"), ("again", vec!["x"], "again(x-1)")]
            .map(|(name, arguments, body)| Function {
                name: name.to_string(),
                arguments: arguments.into_iter().map(str::to_string).collect(),
                body: body.to_string(),
            })
            .to_vec(),
        degrees: false,
    }
}

/// The numbers of an expression as `print` writes them, elements parted by blanks.
fn show(text: &str, scope: &Bench) -> Result<String, String> {
    let expr = parse(text).map_err(|p| p.message)?;
    let vector = eval(&expr, scope).map_err(|p| p.message)?;
    Ok(match vector.values {
        Values::Real(v) => v.iter().map(|x| number(*x)).collect::<Vec<_>>().join(" "),
        Values::Complex(v) => v.iter().map(|z| format!("{},{}", number(z[0]), number(z[1]))).collect::<Vec<_>>().join(" "),
    })
}

/// Every line was printed so by ngspice 47.
#[test]
fn single_numbers_as_ngspice_prints_them() {
    let bench = bench();
    for (text, expected) in [
        ("2^3^2", "5.120000e+02"),
        ("-2^2", "-4.00000e+00"),
        ("2^-1", "5.000000e-01"),
        ("2*3%4", "2.000000e+00"),
        ("7%4*2", "6.000000e+00"),
        ("1-2-3", "-4.00000e+00"),
        ("12/2/3", "2.000000e+00"),
        ("1 lt 2 lt 3", "1.000000e+00"),
        ("3 gt 2 gt 1", "0.000000e+00"),
        ("1 = 3 gt 2", "0.000000e+00"),
        ("1 lt 2 = 0", "0.000000e+00"),
        ("2 = 2 = 1", "1.000000e+00"),
        ("not 1 = 0", "1.000000e+00"),
        ("not 2 = 1", "0.000000e+00"),
        ("not 1 + 1", "0.000000e+00"),
        ("not 0 * 5", "1.000000e+00"),
        ("not 2 and 0", "0.000000e+00"),
        ("2 + not 0", "3.000000e+00"),
        ("2 * not 0 + 1", "0.000000e+00"),
        ("1 or 0 and 0", "1.000000e+00"),
        ("0 and 0 or 1", "1.000000e+00"),
        ("1 = 1 and 0", "0.000000e+00"),
        ("1 ? 2 : 0 ? 3 : 4", "2.000000e+00"),
        ("0 ? 2 : 0 ? 3 : 4", "4.000000e+00"),
        ("1 ? 2 : 3 + 10", "2.000000e+00"),
        ("1 - -1", "2.000000e+00"),
        ("3--2", "5.000000e+00"),
        ("2*-3^2", "-1.80000e+01"),
        ("3 & 0", "0.000000e+00"),
        ("3 | 0", "1.000000e+00"),
        ("3 le 3", "1.000000e+00"),
        ("3 ne 3", "0.000000e+00"),
        ("log(100)", "4.605170e+00"),
        ("log10(100)", "2.000000e+00"),
        ("ln(100)", "4.605170e+00"),
        ("exp(1)", "2.718282e+00"),
        ("sqrt(-4)", "0.000000e+00,2.000000e+00"),
        ("0^0", "1.000000e+00"),
        ("(-2)^3", "-8.00000e+00"),
        ("sin(1)", "8.414710e-01"),
        ("atan(1)", "7.853982e-01"),
        ("atanh(0.5)", "5.493061e-01"),
        ("floor(-2.5)", "-3.00000e+00"),
        ("ceil(-2.5)", "-2.00000e+00"),
        ("nint(2.5)", "2.000000e+00"),
        ("nint(3.5)", "4.000000e+00"),
        ("min(1,2)", "1.000000e+00"),
        ("max(1,2)", "2.000000e+00"),
        ("min(3,1,2)", "1.000000e+00"),
        ("max(4)", "4.000000e+00"),
        ("j(1)", "0.000000e+00,1.000000e+00"),
        ("3mil", "7.620000e-05"),
        ("i*i", "-1.00000e+00,0.000000e+00"),
        ("pi", "3.141593e+00"),
        ("const.pi*2", "6.283185e+00"),
        ("kelvin", "-2.73150e+02"),
        ("echarge", "1.602177e-19"),
        ("5.7 % 3", "2.000000e+00"),
        ("-5 % 3", "2.000000e+00"),
        ("5.7 % 3.9", "2.000000e+00"),
        ("3 , 2 + 1", "3.000000e+00,3.000000e+00"),
        ("1 + 3 , 2", "4.000000e+00,2.000000e+00"),
        ("2 * 3 , 2", "6.000000e+00,2.000000e+00"),
        ("3 , 2 ne 3", "1.000000e+00"),
        ("(5,6)*2", "1.000000e+01,1.200000e+01"),
        ("c1^2", "-7.00000e+00,2.400000e+01"),
        ("c1^0.5", "2.000000e+00,1.000000e+00"),
        ("abs(c1)", "5.000000e+00"),
        ("ph(c1)", "9.272952e-01"),
        ("exp(c1)", "-1.31288e+01,-1.52008e+01"),
        ("ln(c1)", "1.609438e+00,9.272952e-01"),
        ("sin(c1)", "3.853738e+00,-2.70168e+01"),
        ("cos(c1)", "-2.70349e+01,-3.85115e+00"),
        ("tan(c1)", "-1.87346e-04,9.993560e-01"),
        ("sinh(c1)", "-6.54812e+00,-7.61923e+00"),
        ("cosh(c1)", "-6.58066e+00,-7.58155e+00"),
        ("tanh(c1)", "1.000710e+00,4.908258e-03"),
        ("floor((2.7,3.7))", "2.000000e+00,3.000000e+00"),
        ("norm(c1)", "6.000000e-01,8.000000e-01"),
        ("mag(c1) gt 4", "1.000000e+00"),
        ("ac1.frequency gt 10", "0.000000e+00 1.000000e+00 1.000000e+00"),
        ("c1 ne 3", "1.000000e+00"),
        ("c1 = 3", "0.000000e+00"),
        ("c1 = (3,4)", "1.000000e+00"),
        ("c1 = (3,5)", "0.000000e+00"),
        ("c1 / (1,1)", "3.500000e+00,5.000000e-01"),
        ("1/c1", "1.200000e-01,-1.60000e-01"),
        ("c1 , 5", "3.000000e+00,9.000000e+00"),
        ("j(c1)", "-4.00000e+00,3.000000e+00"),
        ("conj(c1)", "3.000000e+00,-4.00000e+00"),
        ("db(c1)", "1.397940e+01"),
        ("2 ^ c1", "-7.46150e+00,2.885493e+00"),
        ("c1 ^ c1", "-2.99799e+00,6.237846e-01"),
        ("(0,5) ? 1 : 2", "1.000000e+00"),
        ("vecmax((1,2))", "1.000000e+00,2.000000e+00"),
        ("length(c1)", "1.000000e+00"),
        ("double(3)", "6.000000e+00"),
        ("double (3)", "6.000000e+00"),
        ("double(double(2)+1)", "1.000000e+01"),
        ("vv[2.5]", "3.000000e+00"),
        ("vv[2.4]", "2.000000e+00"),
        ("vv[1,3][0]", "1.000000e+00"),
        ("vv[4,2][0]", "4.000000e+00"),
        ("length(vv[4,2])", "3.000000e+00"),
        ("vv[2]^2", "4.000000e+00"),
        ("-vv[2]", "-2.00000e+00"),
        ("2^vv[2]", "4.000000e+00"),
        ("(vv+1)[2]", "3.000000e+00"),
        ("length(vector(2.7))", "2.000000e+00"),
        ("length(vector(-3))", "3.000000e+00"),
        ("length(vector(0))", "1.000000e+00"),
        ("mean(vv)", "2.500000e+00"),
        ("avg(vv)[3]", "1.500000e+00"),
        ("stddev(vv)", "1.870829e+00"),
        ("norm(vv)[2]", "4.000000e-01"),
        ("norm(-vv)[5]", "-1.00000e+00"),
        ("sortorder(5-vv)[0]", "5.000000e+00"),
        ("vecd(vv*vv)[0]", "1.000000e+00"),
        ("vecd(vv*vv)[2]", "8.000000e+00"),
        ("vecd(vv*vv)[5]", "9.000000e+00"),
        ("m3avg(vv*vv)[1]", "1.500000e+00"),
        ("m3avg(vv*vv)[5]", "2.500000e+01"),
        ("length(1 ? vv : 0)", "6.000000e+00"),
        // The rows choose one by one; ngspice does that inside quotes and refuses it outside.
        ("vv gt 2 ? 7 : b", "1.000000e+00 1.000000e+00 1.000000e+00 7.000000e+00 7.000000e+00 7.000000e+00"),
        ("'v(a) > 2 ? v(a) : -v(b)'", "-1.00000e+00 -1.00000e+00 -1.00000e+00 3.000000e+00 4.000000e+00 5.000000e+00"),
        ("if(vv gt 4, c1, 0)", "0.000000e+00,0.000000e+00 0.000000e+00,0.000000e+00 0.000000e+00,0.000000e+00 0.000000e+00,0.000000e+00 0.000000e+00,0.000000e+00 3.000000e+00,4.000000e+00"),
        ("ternary_fcn(1, 2, 3)", "2.000000e+00"),
        // `pwr` of a signal is that of a source. The one of a `.param` is tried with a measurement.
        ("pwr(v(a)-3, 2)", "-9.00000e+00 -4.00000e+00 -1.00000e+00 0.000000e+00 1.000000e+00 4.000000e+00"),
        ("(vv + vector(3))[5]", "7.000000e+00"),
    ] {
        assert_eq!(show(text, &bench).as_deref(), Ok(expected), "{text}");
    }
}

/// Where ngspice 47 has another value, and what is right.
#[test]
fn where_ngspice_is_wrong() {
    let bench = bench();
    for (text, ours, theirs) in [
        // The logarithm of a complex number in base 10: ngspice divides one part by ln(10).
        ("log10(c1)", "6.989700e-01,4.027192e-01", "6.989700e-01,9.272952e-01"),
        // ngspice drops the imaginary part of the argument.
        ("atan(c1)", "1.448307e+00,1.589972e-01", "1.249046e+00"),
        // The other root; the one with a positive real part is what a root means.
        ("sqrt((3,-4))", "2.000000e+00,-1.00000e+00", "-2.00000e+00,1.000000e+00"),
        // A real number has no imaginary part. ngspice gives the number itself.
        ("imag(3)", "0.000000e+00", "3.000000e+00"),
        ("vi(a)[3]", "0.000000e+00", "3.000000e+00"),
        // A negative number points the other way.
        ("ph(-2)", "3.141593e+00", "0.000000e+00"),
        // Any part that is not zero makes a number true, as before `?`.
        ("(0,5) or 0", "1.000000e+00", "0.000000e+00"),
    ] {
        assert_eq!(show(text, &bench).as_deref(), Ok(ours), "{text}");
        assert_ne!(ours, theirs);
    }
}

#[test]
fn names_of_signals() {
    let bench = bench();
    for (text, expected) in [
        ("v(a)[2]", "2.000000e+00"),
        ("V(A)[2]", "2.000000e+00"),
        ("v ( a )[2]", "2.000000e+00"),
        ("a[2]", "2.000000e+00"),
        ("v(a,b)[4]", "2.000000e+00"),
        ("v(b , a)[4]", "-2.00000e+00"),
        ("v(a,0)[4]", "4.000000e+00"),
        ("v(0)", "0.000000e+00"),
        ("i(v1)[1]", "2.000000e+00"),
        ("v1#branch[1]", "2.000000e+00"),
        ("v(in+)[1]", "7.000000e+00"),
        ("v(3)[0]", "8.000000e+00"),
        ("v(data[3])[0]", "9.000000e+00"),
        ("data[3][0]", "9.000000e+00"),
        ("@m1[id][2]", "1.000000e-03"),
        ("tran1.a[3]", "3.000000e+00"),
        ("tran1.v(a)[3]", "3.000000e+00"),
        ("v(tran1.a)[3]", "3.000000e+00"),
        ("ac1.v(out)[1]", "5.000000e-01,-5.00000e-01"),
        ("vm(ac1.out)[2]", "1.000000e-01"),
        ("vdb(ac1.out)[2]", "-2.00000e+01"),
        ("vr(ac1.out)[1]", "5.000000e-01"),
        ("vi(ac1.out)[1]", "-5.00000e-01"),
        ("vm(a,b)[0]", "1.000000e+00"),
        ("im(v1)[2]", "3.000000e+00"),
        ("im(ac1.v(out))[1]", "-5.00000e-01"),
        ("a-b[2]", "-1.00000e+00 0.000000e+00 1.000000e+00 2.000000e+00 3.000000e+00 4.000000e+00"),
        // `define across(p, n) v(p)-v(n)`: the arguments are names of nodes.
        ("across(a, b)[4]", "2.000000e+00"),
        ("across(3, a)[4]", "4.000000e+00"),
    ] {
        assert_eq!(show(text, &bench).as_deref(), Ok(expected), "{text}");
    }
}

/// A node and a parameter are both called `vdd`. Outside quotes the signal is meant, inside
/// quotes the parameter, as `val='vdd/2'` is a level.
#[test]
fn quotes_mean_parameters() {
    let bench = bench();
    for (text, expected) in [
        ("vdd[0]", "1.000000e+01"),
        ("'vdd/2'", "9.000000e-01"),
        ("{vdd/2}", "9.000000e-01"),
        ("par('v(vdd)[0]*vdd')", "1.800000e+01"),
        ("gain*2", "6.000000e+00"),
        ("'2**3'", "8.000000e+00"),
        ("'2 == 2 && 1 != 2 || 0'", "1.000000e+00"),
        ("'!0 + 1'", "2.000000e+00"),
        ("'~0 + 1'", "2.000000e+00"),
        ("'~(1 & 0) & ~~3 | 0'", "1.000000e+00"),
        ("'5.5 % 3'", "2.500000e+00"),
        ("'-5 % 3'", "-2.00000e+00"),
        ("'pow(2,3)+sgn(-4)+int(2.7)'", "9.000000e+00"),
        ("'limit(7,1,5)'", "5.000000e+00"),
        ("'time[1] > 0 ? 3 : 4'", "3.000000e+00"),
    ] {
        assert_eq!(show(text, &bench).as_deref(), Ok(expected), "{text}");
    }
}

#[test]
fn functions_over_the_scale() {
    let mut bench = bench();
    // Trapezoids over 0, 1, 2, 4, 5, 6 s of 0 to 5: 0.5, 2, 7, 10.5, 15.
    assert_eq!(show("integ(a)", &bench).unwrap(), "0.000000e+00 5.000000e-01 2.000000e+00 7.000000e+00 1.050000e+01 1.500000e+01");
    // The parabola through three points gives the slope of t^2 exactly, on uneven steps too.
    assert_eq!(show("deriv(time^2)", &bench).unwrap(), "0.000000e+00 2.000000e+00 4.000000e+00 8.000000e+00 1.000000e+01 1.200000e+01");
    // Two rows at 2 s: a jump, with a line of its own on each side.
    bench.plots[0].vectors[0].2 = common::Column::Real(vec![0.0, 1.0, 2.0, 2.0, 3.0, 4.0]);
    bench.plots[0].vectors[1].2 = common::Column::Real(vec![0.0, 1.0, 2.0, 7.0, 6.0, 5.0]);
    assert_eq!(show("deriv(a)", &bench).unwrap(), "1.000000e+00 1.000000e+00 1.000000e+00 -1.00000e+00 -1.00000e+00 -1.00000e+00");
    // The group delay of a pure delay is the delay: phase -2*pi*f*1ms.
    bench.plots[1] = Plot::new("ac1", Kind::Ac).complex("frequency", "Hz", &[[0.0, 0.0], [400.0, 0.0], [800.0, 0.0], [1100.0, 0.0]]);
    let phase = |f: f64| [(-std::f64::consts::TAU * f * 1e-3).cos(), (-std::f64::consts::TAU * f * 1e-3).sin()];
    bench.plots[1] = std::mem::replace(&mut bench.plots[1], Plot::new("", Kind::Op)).complex("v(out)", "V", &[0.0, 400.0, 800.0, 1100.0].map(phase));
    assert_eq!(show("vg(ac1.out)", &bench).unwrap(), "1.000000e-03 1.000000e-03 1.000000e-03 1.000000e-03");
    assert_eq!(show("interpolate(ac1.v(out))", &bench).unwrap().split(' ').count(), 6);
}

#[test]
fn degrees_only_when_asked_for() {
    let mut bench = bench();
    bench.degrees = true;
    // As ngspice prints them after `set units=degrees`.
    for (text, expected) in [
        ("sin(90)", "1.000000e+00"),
        ("cos(180)", "-1.00000e+00"),
        ("tan(45)", "1.000000e+00"),
        ("atan(1)", "4.500000e+01"),
        ("ph((1,1))", "4.500000e+01"),
        ("exp(j(90))", "-4.48074e-01,8.939967e-01"),
    ] {
        assert_eq!(show(text, &bench).as_deref(), Ok(expected), "{text}");
    }
}

#[test]
fn elements_without_a_value_are_seen_and_the_others_stay() {
    let bench = bench();
    assert_eq!(show("1/vv", &bench).unwrap(), "inf 1.000000e+00 5.000000e-01 3.333333e-01 2.500000e-01 2.000000e-01");
    assert_eq!(show("vv/vv", &bench).unwrap().split(' ').next(), Some("nan"));
    // Whether an unknown number is larger than 0 is unknown.
    assert_eq!(show("(vv/vv) gt 0", &bench).unwrap().split(' ').next(), Some("nan"));
    assert_eq!(show("vecmax(vv/vv)", &bench), Err("vecmax() has no value here".to_string()));
    for text in ["1/0", "0/0", "5 % 0", "ln(-1)", "ln(0)", "db(0)", "0^-1", "(-8)^(1/3)", "asin(2)", "norm(0*vv)", "(0/0) ? 1 : 2"] {
        assert!(show(text, &bench).is_err(), "{text}");
    }
}

#[test]
fn mistakes_are_explained() {
    let bench = bench();
    for (text, message) in [
        ("2**3", "'**' in '2**3': write '^'"),
        ("a == 2", "'==' in 'a == 2': write '='"),
        ("a != 2", "'!=' in 'a != 2': write '<>'"),
        ("a && b", "'&&' in 'a && b': write 'and'"),
        ("a || b", "'||' in 'a || b': write 'or'"),
        ("!a", "'!' in '!a': write 'not'"),
        ("", "an expression is missing"),
        ("2 +", "something is missing at the end of '2 +'"),
        ("(2 + 3", "')' is missing at the end of '(2 + 3'"),
        ("2 3", "'3' is not expected in '2 3'"),
        ("nosuch(alsonot)", "there is no function 'nosuch'"),
        (
            "ic(q1)",
            "there is no function 'ic': i(device) is the current into its first node, and a source of 0 V in series measures any other",
        ),
        ("max(vv)", "max() compares its arguments; vecmax() is the extreme of one signal"),
        ("2 , 3 , 4", "a complex number has two parts, not three, in '2 , 3 , 4'"),
        ("c1 gt 1", "complex numbers have no order: compare vm() or vp(), mag(), real() or ph() of them"),
        ("1 le c1", "complex numbers have no order: compare vm() or vp(), mag(), real() or ph() of them"),
        ("nosuch", "there is no signal, parameter or constant 'nosuch'"),
        ("v(nosuch)", "v(nosuch) is not among the results: no such node, or not saved"),
        ("i(nosuch)", "i(nosuch) is not among the results: no such source, or not saved"),
        ("@m2[id]", "@m2[id] is not among the results; name it on a .save card to record it"),
        ("a[6]", "there is no element 6: the vector has 6, from 0 to 5"),
        ("a[-1]", "there is no element -1: the vector has 6, from 0 to 5"),
        ("foo(3)", "there is no function 'foo'"),
        ("sin(1,2)", "sin() takes 1 argument, not 2"),
        ("v(a,b,c)", "v() takes one node or two, not 3"),
        ("i()", "i() needs the name of a signal"),
        ("all + 1", "'all' stands for several signals and cannot be part of an expression"),
        ("again(3)", "in the function again: the expression is nested too deep; does a function call itself?"),
        ("vector(1e12)", "a vector of 1000000000000 elements is too long; 20000000 is the most"),
        ("1k5", "'1k5' is not a number: digits cannot follow the unit"),
        ("sunif(0)", "sunif() is for a '.control' block: a card has no random numbers here"),
        ("par(v(a))", "write par('expression'), with the quotes"),
    ] {
        assert_eq!(show(text, &bench).unwrap_err(), message, "{text}");
    }
    // Each of these functions calls the one before it twice, so the last would call 2^60.
    let define = |k: usize| Function {
        name: format!("f{k}"),
        arguments: vec!["x".to_string()],
        body: if k == 0 { "x+1".to_string() } else { format!("f{0}(x)+f{0}(x)", k - 1) },
    };
    let twice = Bench { functions: (0..60).map(define).collect(), ..common::Bench::default() };
    assert_eq!(show("f10(0)", &twice).unwrap(), "1.024000e+03");
    assert!(show("f59(0)", &twice).unwrap_err().ends_with("the expression calls more than 10000 functions, those within functions counted"));
    // Text that nests without end stops with a message, not with a stack that is full.
    for text in ["(".repeat(100_000), "-".repeat(100_000), "2^".repeat(100_000), "1?".repeat(100_000), "im(v(".repeat(100_000), "f(".repeat(100_000)] {
        assert!(parse(&text).is_err());
    }
    // A long sum is not deep.
    let sum = vec!["v(a)[1]"; 20_000].join("+");
    assert_eq!(show(&sum, &bench).unwrap(), "2.000000e+04");
    assert_eq!(show(&format!("{}1{}", "(".repeat(90), ")".repeat(90)), &bench).unwrap(), "1.000000e+00");
}

/// `print` and output cards take several expressions.
#[test]
fn lists() {
    for (text, items) in [
        ("v(a) v(b)", vec!["v(a)", "v(b)"]),
        ("a, b", vec!["a", "b"]),
        ("a,b", vec!["a", "b"]),
        ("5 , 6 7", vec!["5 , 6", "7"]),
        ("5 ,6", vec!["5 ,6"]),
        ("1 + 2 , 3 4,5", vec!["1 + 2 , 3", "4", "5"]),
        ("a[2] (b[2])", vec!["a[2]", "(b[2])"]),
        ("mean (a) b", vec!["mean (a)", "b"]),
        ("5 -3", vec!["5 -3"]),
        ("v(a) [3] all", vec!["v(a) [3]", "all"]),
        ("out=par('v(a) * 2') v(b)", vec!["out", "v(b)"]),
        ("out = par('v(a)*2'),x=par('1')", vec!["out", "x"]),
        ("a=2 b", vec!["a=2", "b"]),
        ("", vec![]),
    ] {
        let found = parse_list(text).unwrap();
        assert_eq!(found.iter().map(|e| e.name()).collect::<Vec<_>>(), items, "{text}");
    }
    assert_eq!(parse_list("all").unwrap()[0].wildcard(), Some("all"));
    assert_eq!(parse_list("a").unwrap()[0].wildcard(), None);
    assert!(parse_list("a ) b").is_err());
}

#[test]
fn signals_to_save() {
    for (text, expected) in [
        ("v(a,b) * i(v1)", vec!["v(a)", "v(b)", "i(v1)"]),
        ("vdb(out) + @m1[ID]", vec!["v(out)", "@m1[id]"]),
        ("mean(out) - pi", vec!["out", "pi"]),
        ("data[3]", vec!["data[3]", "data"]),
        ("v(a) > 1 ? v(b) : v(a)[2]", vec!["v(a)", "v(b)"]),
        ("v(0) + 3", vec![]),
        ("par('v(in)*vdd')", vec!["v(in)", "vdd"]),
    ] {
        assert_eq!(signals(&parse(text).unwrap()), expected, "{text}");
    }
}

#[test]
fn one_real_number() {
    let bench = bench();
    let mut dropped = false;
    assert_eq!(scalar(&parse("a").unwrap(), &bench, &mut dropped).unwrap(), 0.0);
    assert!(!dropped);
    assert_eq!(scalar(&parse("c1").unwrap(), &bench, &mut dropped).unwrap(), 3.0);
    assert!(dropped);
}

#[test]
fn units_of_results() {
    let bench = bench();
    for (text, unit) in [
        ("v(a)", "V"),
        ("-v(a)", "V"),
        ("v(a,b)", "V"),
        ("v(a)*2", "V"),
        ("3*i(v1)/2", "A"),
        ("v(a)*i(v1)", ""),
        ("v(a)+i(v1)", ""),
        ("vdb(a)", "dB"),
        ("vm(a)", "V"),
        ("vp(a)", ""),
        ("a[2]", "V"),
        ("mean(a)", "V"),
        ("a gt 1", ""),
    ] {
        assert_eq!(eval(&parse(text).unwrap(), &bench).unwrap().unit, unit, "{text}");
    }
}

/// The element at 1 s holds a charge. Sums over time take it; what the signal was does not.
#[test]
fn an_element_that_was_not_solved_is_no_value() {
    let mut plot = Plot::new("tran1", Kind::Tran)
        .real("time", "s", &[0.0, 1.0, 2.0, 4.0])
        .real("i(v1)", "A", &[0.0, 50.0, 2.0, 6.0])
        .real("short", "", &[1.0, 9.0]);
    plot.rows = Some(vec![Row::Point, Row::Within, Row::Point, Row::Point]);
    let bench = Bench { plots: vec![plot], ..Bench::default() };
    let values = |text: &str| match eval(&parse(text).unwrap(), &bench).unwrap().values {
        Values::Real(v) => v,
        Values::Complex(_) => panic!("{text} is complex"),
    };
    for (text, expected) in [
        ("vecmax(i(v1))", vec![6.0]),
        ("maximum(tran1.i(v1))", vec![6.0]),
        ("vecmin(-i(v1))", vec![-6.0]),
        ("mean(i(v1))", vec![8.0 / 3.0]),
        ("avg(i(v1))", vec![0.0, 0.0, 1.0, 8.0 / 3.0]),
        ("stddev(i(v1))", vec![(28.0f64 / 3.0).sqrt()]),
        ("norm(i(v1))[3]", vec![1.0]),
        // The slopes of the parabola through the solved ones: 1 A/s to 2 s and 2 A/s from there.
        ("deriv(i(v1))", vec![0.5, 1.0, 1.5, 2.5]),
        ("interpolate(i(v1))", vec![0.0, 1.0, 2.0, 6.0]),
        ("integ(i(v1))", vec![0.0, 25.0, 51.0, 59.0]),
        ("length(i(v1))", vec![4.0]),
        ("vecmax(short)", vec![9.0]),
    ] {
        let found = values(text);
        assert!(found.len() == expected.len() && found.iter().zip(&expected).all(|(a, b)| (a - b).abs() < 1e-12), "{text}: {found:?}");
    }
}
