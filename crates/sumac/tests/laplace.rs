/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Sources with a transfer function against that function and against closed forms.

use sumac::{Design, LoadOptions, Plot, Run};
use sumac_num::C64;
use std::f64::consts::{PI, SQRT_2, TAU};
use std::path::Path;

fn design(lines: &str) -> Result<Design, sumac::Error> {
    Design::parse(&format!("title\n{lines}\n.end\n"), Path::new("deck.cir"), &LoadOptions::default())
}

/// Runs the lines after a title.
#[track_caller]
fn run(lines: &str) -> Run {
    let run = design(lines).and_then(|d| d.run()).unwrap_or_else(|e| panic!("{e}\n{lines}"));
    assert!(run.error().is_none(), "{:?}", run.error());
    run
}

fn refused(lines: &str) -> String {
    match design(lines).and_then(|d| d.run()) {
        Err(e) => e.to_string(),
        Ok(_) => panic!("this should be refused:\n{lines}"),
    }
}

/// The largest difference between a signal and what it should be, over all rows.
#[track_caller]
fn off(plot: &Plot, name: &str, wanted: impl Fn(f64) -> f64) -> f64 {
    let (t, v) = (plot.signal("time").unwrap(), plot.signal(name).unwrap());
    assert!(t.len() > 20);
    t.iter().zip(v).map(|(&t, &v)| (v - wanted(t)).abs()).fold(0.0, f64::max)
}

fn number(re: f64) -> C64 {
    C64::new(re, 0.0)
}

/// `1 + a s + b s^2`
fn factor(s: C64, a: f64, b: f64) -> C64 {
    number(1.0) + s * number(a) + s * s * number(b)
}

fn over(a: C64, b: C64) -> C64 {
    let size = b.re * b.re + b.im * b.im;
    a * C64::new(b.re / size, -b.im / size)
}

/// The factors `s/wc` of a Butterworth filter of an even degree.
fn butterworth(degree: usize) -> Vec<f64> {
    (0..degree / 2).map(|k| 2.0 * ((2 * k + 1) as f64 * PI / (2 * degree) as f64).sin()).collect()
}

/// The largest part by which what `.ac` finds differs from `wanted`, over 25 frequencies from a
/// hundredth to the hundredfold of `corner`.
#[track_caller]
fn response(function: &str, corner: f64, wanted: impl Fn(C64) -> C64) -> f64 {
    let deck = format!("v1 1 0 ac 1\ne1 a 0 laplace {{v(1)}} = {{{function}}}\n.ac dec 6 {} {}", corner / 100.0, corner * 100.0 * 1.0001);
    let run = run(&deck);
    let (f, v) = (run.plots[0].signal("frequency").unwrap(), run.plots[0].signal("a").unwrap());
    assert_eq!(v.len(), 50);
    let at = |k: usize| {
        let right = wanted(C64::new(0.0, TAU * f[2 * k]));
        over(C64::new(v[2 * k], v[2 * k + 1]) - right, right).abs()
    };
    (0..25).map(at).fold(0.0, f64::max)
}

#[test]
fn small_signals_are_the_function() {
    let t = 1.0 / TAU / 1e4;
    let one = number(1.0);
    assert!(response(&format!("1/(1+s*{t:e})"), 1e4, |s| over(one, factor(s, t, 0.0))) < 1e-12);
    let second = format!("(1-s*{t:e})/(1+0.4*s*{t:e}+(s*{t:e})^2)");
    assert!(response(&second, 1e4, |s| over(factor(s, -t, 0.0), factor(s, 0.4 * t, t * t))) < 1e-12);
    for degree in [4, 8, 10] {
        let a = butterworth(degree);
        let text: Vec<String> = a.iter().map(|a| format!("(1+{a:e}*s*{t:e}+(s*{t:e})**2)")).collect();
        let below = |s| a.iter().fold(one, |p, a| p * factor(s, a * t, t * t));
        let found = response(&format!("1/({})", text.join("*")), 1e4, |s| over(one, below(s)));
        assert!(found < 1e-9, "degree {degree}: {found:e}");
    }
    // Ten poles from 1 kHz to 1 THz.
    let poles: Vec<f64> = (0..10).map(|k| TAU * 1e3 * 10f64.powi(k)).collect();
    let text: Vec<String> = poles.iter().map(|p| format!("(1+s/{p:e})")).collect();
    let found = response(&format!("1/({})", text.join("*")), 1e6, |s| over(one, poles.iter().fold(one, |p, w| p * factor(s, 1.0 / w, 0.0))));
    assert!(found < 1e-9, "{found:e}");
}

/// The compensator of a loop, with a pole at 0 Hz.
#[test]
fn a_compensator_of_type_two() {
    let deck = "v1 1 0 dc 2m ac 1\n.param k=1e4 wz=1e4 wp=1e6\ne1 a 0 laplace {v(1)} = {k*(1+s/wz)/(s*(1+s/wp))}\n.op\n.ac dec 1 100 1meg";
    let run = run(deck);
    let (f, v) = (run.plots[1].signal("frequency").unwrap(), run.plots[1].signal("a").unwrap());
    assert_eq!(f.len(), 10);
    for k in 0..5 {
        let s = C64::new(0.0, TAU * f[2 * k]);
        let wanted = over(factor(s, 1e-4, 0.0) * number(1e4), s * factor(s, 1e-6, 0.0));
        assert!(over(C64::new(v[2 * k], v[2 * k + 1]) - wanted, wanted).abs() < 1e-9);
    }
    // The integral is 0 there, and the rest goes through at k/wz.
    assert!((run.plots[0].signal("a").unwrap()[0] - 2e-3).abs() < 1e-12);
    assert!(run.warnings.is_empty() && run.notes.is_empty() && run.remarks.is_empty());
}

/// Both ways to write it, and `E` and `G`, give the same bits.
#[test]
fn both_forms_are_one() {
    let deck = |a: &str| run(&format!("v1 1 0 dc 1 ac 1 sin(1 1 1k)\nr1 2 0 1\nv2 2 0 0.1\n{a}\n.op\n.ac dec 3 1 10k\n.tran 10u 2m"));
    let one = deck("e1 a 0 laplace {v(1,2)} = {1/(1+s*0.1m)}");
    for other in [
        "e1 a 0 1 2 laplace=1/(1+s*0.1m)",
        "e1 (a,0) (1,2) laplace = {1/(1+s*0.1m)}",
        "e1 a 0 LAPLACE {v(1,2)} {1/(1+s*0.1m)}",
        "e1 a 0 laplace = 'v(1,2)' '1/(1+s*0.1m)'",
        "e1 a 0 laplace (v(1,2)) = (1/(1+s*0.1m)) m=1",
    ] {
        let other = deck(other);
        for (a, b) in one.plots.iter().zip(&other.plots) {
            assert_eq!(a.columns, b.columns);
        }
    }
    let current = deck("g1 0 a laplace {v(1,2)} = {1/(1+s*0.1m)} m=2\nr2 a 0 0.5");
    let (a, b) = (one.plots[2].signal("a").unwrap(), current.plots[2].signal("a").unwrap());
    assert!(a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9));
}

/// However the ratio is written.
#[test]
fn the_function_is_worked_out() {
    let deck = |h: &str| {
        let run = run(&format!(
            ".param t1=1u t2=3u t3=0.2u s=7 g=2\n.func lag(t) {{1/(1+s*t)}}\n.func par(s) {{s*2}}\nv1 1 0 ac 1\ne1 a 0 laplace {{v(1)}} = {{{h}}}\n.ac dec 3 10 100meg"
        ));
        run.plots[0].signal("a").unwrap().to_vec()
    };
    let same = |a: &str, b: &str| {
        let (one, two) = (deck(a), deck(b));
        let apart = one.chunks(2).zip(two.chunks(2)).map(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]) / a[0].hypot(a[1])).fold(0.0, f64::max);
        assert!(apart < 1e-12, "{a} and {b}: {apart:e}");
    };
    same("(1+s*t1)/((1+s*t2)*(1+s*t3))", "(1+s*t1)/(1+s*(t2+t3)+s*s*t2*t3)");
    same("lag(t1)", "1/(1+s*t1)");
    same("lag(t1)+lag(t2)", "(2+s*(t1+t2))/((1+s*t1)*(1+s*t2))");
    same("lag(t1)-3*lag(t1)", "-2/(1+s*t1)");
    same("s*t1/(s*(1+s*t1))", "t1/(1+s*t1)");
    same("1/(1+pow(s*t1,2)+s*t1*sqrt(g))", "1/(1+(s*t1)^2+s*t1*1.4142135623730951)");
    same("(s*t1)^0/(1+s*t1)", "1/(1+s*t1)");
    same("1/(1/s+t1)", "s/(1+s*t1)");
    // A power that takes itself away, but for rounding, leaves no root behind.
    same("1/(1+s*t1+(s*0.3u+s*0.1u)^2-s*s*0.16p)", "1/(1+s*t1)");
    // An argument may have the name of the variable.
    same("par(3)*lag(t1)", "6/(1+s*t1)");
    // No state at all.
    same("g*3", "6");
    same("(s-s+1)^1e15/(1+s*t1)", "1/(1+s*t1)");
    let nothing = deck("0/(1+s)");
    assert!(nothing.iter().all(|v| *v == 0.0));
}

#[test]
fn the_operating_point_is_the_response_at_rest() {
    let run = run("v1 1 0 2\ne1 a 0 laplace {v(1)} = {3/(1+s*1m)}\ne2 b 0 laplace {v(1)} = {s/(1+s*1m)}\ne3 c 0 laplace {v(1)} = {1/s}\n\
                   e4 d 0 laplace {v(1)-v(d)} = {1e3/(1+s*1m)}\ne5 e 0 laplace {v(1)} = {1/(s*s*(1+s*1u))}\n.op");
    for (name, wanted) in [("a", 6.0), ("b", 0.0), ("c", 0.0), ("d", 2e3 / 1001.0), ("e", 0.0)] {
        let got = run.plots[0].signal(name).unwrap()[0];
        assert!((got - wanted).abs() < 1e-12, "{name}: {got:e}");
    }
    assert!(run.warnings.is_empty() && run.notes.is_empty() && run.remarks.is_empty(), "{:?}", run.remarks);
}

#[test]
fn step_responses() {
    let run = run("v1 1 0 pwl(0 0 1n 1)\ne1 a 0 laplace {v(1)} = {1/(1+s*1u)}\n\
         .param w0=1e6 z=0.2\ne2 b 0 laplace {v(1)} = {w0^2/(s^2+2*z*w0*s+w0^2)}\n\
         l1 1 x 1m\nr1 x y 400\nc1 y 0 1n\n\
         e3 c 0 laplace {v(1)} = {1/(1+sqrt(2)*s/w0+(s/w0)^2)}\n.tran 20n 20u");
    let plot = &run.plots[0];
    // The step takes 1 ns, so it comes half of that later.
    let after = |t: f64| (t - 0.5e-9).max(0.0);
    assert!(off(plot, "a", |t| 1.0 - (-1e6 * after(t)).exp()) < 2e-3);
    let ringing = |z: f64, t: f64| {
        let (t, wd) = (1e6 * after(t), (1.0 - z * z).sqrt());
        1.0 - (-z * t).exp() * ((wd * t).cos() + z / wd * (wd * t).sin())
    };
    assert!(off(plot, "b", |t| ringing(0.2, t)) < 2e-3);
    assert!(off(plot, "c", |t| ringing(SQRT_2 / 2.0, t)) < 2e-3);
    let highest = plot.signal("b").unwrap().iter().copied().fold(0.0, f64::max);
    assert!((highest - 1.5266).abs() < 2e-3, "{highest}");
    let apart = plot.signal("b").unwrap().iter().zip(plot.signal("y").unwrap()).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
    assert!(apart < 1e-3, "{apart:e} from the filter of R, L and C");
}

/// Over a run much shorter than its time constant a state is small, some nanovolts here, and still
/// followed, because it is counted in parts of the run. What goes in swings ten times, and nothing
/// else shows that. Counted in the time constant it ends 2 % off.
#[test]
fn a_run_much_shorter_than_the_time_constant() {
    let deck = "v1 1 0 pulse(0 1 0 1p 1p 1 2)\nr1 1 a 1k\nc1 a 0 1p\ne1 b 0 laplace {sin(20*pi*v(a))} = {1/(s+1k)}\n.tran 0.1n 10n";
    let end = |more: &str| *run(&format!("{deck}{more}")).plots[0].signal("b").unwrap().last().unwrap();
    let (rough, fine) = (end(""), end("\n.options reltol=1e-7"));
    assert!((rough / fine - 1.0).abs() < 1e-3, "{rough:e} {fine:e}");
}

/// `1/s` is `idt()`, over a second as over a nanosecond.
#[test]
fn one_over_s_is_the_integral() {
    for (run_of, gain) in [("10u 2m", "1"), ("1n 200n", "1e7")] {
        let f = if gain == "1" { "1k" } else { "10meg" };
        let run = run(&format!(
            "v1 1 0 sin(0.5 1 {f})\ne1 a 0 laplace {{v(1)}} = {{{gain}/s}}\nb1 b 0 v={gain}*idt(v(1))\ne2 c 0 laplace {{v(1)}} = {{1/s}}\nb2 d 0 v=idt(v(1))\n.tran {run_of}"
        ));
        let plot = &run.plots[0];
        for (one, two) in [("a", "b"), ("c", "d")] {
            let (one, two) = (plot.signal(one).unwrap(), plot.signal(two).unwrap());
            let peak = two.iter().fold(0.0, |m: f64, v| m.max(v.abs()));
            assert!(one.iter().zip(two).all(|(a, b)| (a - b).abs() < 1e-6 * peak), "{run_of}");
        }
    }
}

/// The input may be anything that a `B` source takes, an integral too.
#[test]
fn inputs_with_functions() {
    let run = run("v1 1 0 sin(0 1 1k)\ne1 a 0 laplace {idt(6283.185307179586*v(1))-1} = {(1+s*1u)/(1+s*1u)}\n.tran 10u 2m");
    assert!(off(&run.plots[0], "a", |t| -(TAU * 1e3 * t).cos()) < 1e-3);
}

#[test]
fn no_noise_and_no_load() {
    let deck = "v1 1 0 ac 1\nr1 1 a 1meg\nc1 a 0 1p\n";
    let noise = |more: &str, node: &str| {
        let run = run(&format!("{deck}{more}\n.noise v({node}) v1 dec 5 1k 10meg"));
        run.plots[0].signal("onoise_spectrum").unwrap().to_vec()
    };
    let without = noise("", "a");
    for node in ["a", "b"] {
        let with = noise("e1 b 0 laplace {v(a)} = {(1+s*1u)/(1+s*1u)}", node);
        assert!(with.iter().zip(&without).all(|(a, b)| (a / b - 1.0).abs() < 1e-12), "{node}");
    }
}

/// A voltage-controlled oscillator that locks to a reference which jumps by 400 kHz.
#[test]
fn a_loop_locks() {
    let run = run(
        ".param f0=10meg kv=1meg\nbr ref 0 v=cos(idt(2*pi*(f0+(time>20u ? 0.4meg : 0))))\nbd pd 0 v=v(ref)*v(vco)\n\
         e1 ctl 0 laplace {v(pd)} = {0.4*(1+s/300k)/((s/300k)*(1+s/12meg))}\n\
         bv vco 0 v=-sin(idt(2*pi*(f0+kv*v(ctl))))\nbm mean 0 v=idt(v(ctl))\n.tran 5n 60u",
    );
    let (t, v) = (run.plots[0].signal("time").unwrap(), run.plots[0].signal("mean").unwrap());
    let at = |x: f64| v[t.partition_point(|&t| t < x)];
    let (before, after) = ((at(19e-6) - at(10e-6)) / 9e-6, (at(59.9e-6) - at(50e-6)) / 9.9e-6);
    assert!(before.abs() < 4e-3 && (after - 0.4).abs() < 4e-3, "{before} V, then {after} V");
}

#[test]
fn what_is_no_ratio_is_refused() {
    let says = |h: &str, message: &str| {
        let said = refused(&format!("v1 1 0 1\ne1 a 0 laplace {{v(1)}} = {{{h}}}\n.op"));
        assert_eq!(said, format!("deck.cir:3: 'e1': {message}"), "{h}");
    };
    for (h, sign) in [("exp(-s*1n)", "exp"), ("1/(1+sqrt(s))", "sqrt"), ("s>1", ">"), ("max(1,s)/s", "max"), ("s ? 1 : 2", "?:"), ("!s", "!")] {
        says(h, &format!("the transfer function must be a ratio of polynomials in s; '{sign}' cannot be used there"));
    }
    for h in ["1/s^0.5", "(1+s)^-1", "2^s", "1/pow(s,1.5)"] {
        says(h, "a power of s needs a whole exponent that is not negative");
    }
    says("s*s/(1+s)", "the numerator of the transfer function has degree 2 and the denominator degree 1; the numerator must not be higher");
    says("s", "the numerator of the transfer function has degree 1 and the denominator degree 0; the numerator must not be higher");
    says("1/(1+s)^12", "a transfer function of degree 12 is not supported (up to 10)");
    says("1/(1+s)^1e9", "a transfer function of degree 1000000000 is not supported (up to 10)");
    says("1/(s-s)", "the denominator of the transfer function is 0");
    says("1/(1+s*1e-200)^2", "the coefficients of the transfer function are too large or too small for numbers");
    for (line, message) in [
        ("e1 a 0 laplace {v(1)} = {1/(1+q)}", "unknown parameter 'q'"),
        ("e1 a 0 laplace {v(1)} = {v(1)/(1+s)}", "node voltages change during the simulation and cannot be used in '{v(1)/(1+s)}'"),
        ("e1 a 0 laplace {v(1)}", "'e1': expected a transfer function, as in laplace {v(in)} = {1/(1+s*1m)}"),
        ("e1 a 0 laplace = v(1)", "'e1': expected an expression after 'laplace', as in laplace {v(in)} = {1/(1+s*1m)}"),
        ("e1 a 0 1 0 laplace={1/(1+s)} window=1", "'e1' has no parameter 'window'"),
        ("e1 a 0 1 0 laplace={1/(1+s)} 5", "unexpected '5' after the transfer function of 'e1'"),
        ("e1 a 0 1 0 laplace={1/(1+s)} m=2", "'e1' gives a voltage, which is the same for any number of copies: remove 'm=2'"),
        ("b1 a 0 v=s*v(1)", "unknown parameter 's'"),
        ("b1 a 0 v=laplace(v(1),1/(1+s))", "function 'laplace' is not supported"),
        ("b1 a 0 v=v(1) laplace={1/(1+s)}", "'b1' has no parameter 'laplace'"),
        ("f1 a 0 v1 laplace={1/(1+s)}", "'f1' needs two nodes, a voltage source and a gain"),
    ] {
        let said = refused(&format!("v1 1 0 1\n{line}\n.op"));
        assert_eq!(said, format!("deck.cir:3: {message}"), "{line}");
    }
}

/// `rshunt` and `cshunt` are for the nodes of the circuit. At a state of 1 nF they would be heard.
#[test]
fn shunts_leave_the_states_alone() {
    let deck = |options: &str| {
        let run = run(&format!(
            "v1 1 0 dc 1 ac 1 sin(0 1 10meg)\ne1 a 0 laplace {{v(1)}} = {{1/(1+s*1n)}}\nb1 b 0 v=idt(v(1))\nb2 c 0 v=1n*ddt(v(1))\n{options}\n.op\n.ac dec 2 1meg 1g"
        ));
        run.plots.iter().flat_map(|p| ["a", "b", "c"].map(|n| p.signal(n).unwrap().to_vec())).collect::<Vec<_>>()
    };
    let without = deck("");
    for options in [".options rshunt=1e3", ".options cshunt=1n"] {
        let with = deck(options);
        assert!(with.iter().flatten().zip(without.iter().flatten()).all(|(a, b)| (a - b).abs() <= 1e-12 * b.abs() + 1e-24), "{options}");
    }
}
