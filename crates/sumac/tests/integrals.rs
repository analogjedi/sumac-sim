/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `idt()`, `sdt()` and `ddt()` in the expressions of sources, against closed forms.

use sumac::{Design, LoadOptions, Plot, Run};
use std::f64::consts::PI;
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

/// What is said about lines that must not run.
#[track_caller]
fn refused(lines: &str) -> String {
    match design(lines).and_then(|d| d.run()) {
        Err(e) => e.to_string(),
        Ok(run) => run.error().unwrap_or_else(|| panic!("this should be refused:\n{lines}")).to_string(),
    }
}

#[track_caller]
fn silent(run: &Run) {
    let said = (&run.warnings, &run.notes, &run.remarks);
    assert!(said.0.is_empty() && said.1.is_empty() && said.2.is_empty(), "{said:?}");
}

/// The largest difference between a signal and what it should be, over all rows.
#[track_caller]
fn off(plot: &Plot, name: &str, wanted: impl Fn(f64) -> f64) -> f64 {
    let (t, v) = (plot.signal("time").unwrap(), plot.signal(name).unwrap());
    assert!(t.len() > 20);
    t.iter().zip(v).map(|(&t, &v)| (v - wanted(t)).abs()).fold(0.0, f64::max)
}

/// A row of a small-signal analysis as magnitude and degrees.
fn polar(plot: &Plot, name: &str, row: usize) -> (f64, f64) {
    let v = &plot.signal(name).unwrap()[2 * row..][..2];
    (v[0].hypot(v[1]), v[1].atan2(v[0]).to_degrees())
}

const SINE: &str = "v1 1 0 dc 1 ac 1 sin(0 1 1k)\n";
const W: f64 = 2e3 * PI;

fn integral(t: f64) -> f64 {
    (1.0 - (W * t).cos()) / W
}

#[test]
fn the_integral_of_a_sine() {
    let run = run(&format!(
        "{SINE}.param half=0.5\nb1 a 0 v=idt(v(1))\nb2 b 0 v=idt(v(1),{{half}})\nb3 c 0 v=3-2*sdt(v(1))\n\
         e1 d 0 value={{idt(v(1),-half)}}\ng1 0 e value={{idt(v(1))}} m=2\nr1 e 0 1\n.tran 10u 2m"
    ));
    let (plot, peak) = (&run.plots[0], 2.0 / W);
    assert!(off(plot, "a", integral) < 1e-3 * peak);
    assert!(off(plot, "b", |t| 0.5 + integral(t)) < 1e-3 * peak);
    assert!(off(plot, "c", |t| 3.0 - 2.0 * integral(t)) < 2e-3 * peak);
    assert!(off(plot, "d", |t| integral(t) - 0.5) < 1e-3 * peak);
    assert!(off(plot, "e", |t| 2.0 * integral(t)) < 2e-3 * peak);
    // The integral itself, without its start.
    assert!(off(plot, "b2#idt1", integral) < 1e-3 * peak);
    silent(&run);
}

/// v(a) of `b1 a 0 v=sdt(v(1))` with this sine from Xyce 7.10 at reltol 1e-6.
const XYCE: [(f64, f64); 4] = [(0.00024, 1.491614910e-04), (0.0005, 3.183096240e-04), (0.0011, 3.039604860e-05), (0.0017, 2.083364771e-04)];

#[test]
fn xyce_finds_the_same() {
    let run = run(&format!("{SINE}b1 a 0 v=sdt(v(1))\n.tran 2u 2m"));
    let (t, v) = (run.plots[0].signal("time").unwrap(), run.plots[0].signal("a").unwrap());
    for (at, wanted) in XYCE {
        let k = t.partition_point(|&t| t < at);
        let part = (at - t[k - 1]) / (t[k] - t[k - 1]);
        let got = v[k - 1] + part * (v[k] - v[k - 1]);
        assert!((got - wanted).abs() < 1e-4 * wanted, "{got:e} at {at:e}, not {wanted:e}");
    }
}

/// Whatever flows into them there, and without a word about nodes that nobody has written.
#[test]
fn an_operating_point_has_the_start() {
    let deck = "v1 1 0 dc 1 ac 1\nb1 a 0 v=idt(v(1),0.25)\nb2 b 0 v=sin(idt(1e10*v(1)))\nb3 c 0 v=idt(1e6*(v(1)-v(c)),0)\n\
                b4 d 0 v=ddt(v(1))+2\nl1 1 x 1m\nr1 x 0 1k";
    let run = run(&format!("{deck}\n.op\n.dc v1 0 2 0.5"));
    for plot in &run.plots[..2] {
        for (name, wanted) in [("a", 0.25), ("b", 0.0), ("c", 0.0), ("d", 2.0)] {
            assert!(plot.signal(name).unwrap().iter().all(|v| (v - wanted).abs() < 1e-18), "{name}");
        }
    }
    silent(&run);
}

/// An integral in a loop goes to where nothing is integrated any more, at every point of a sweep and
/// at 0 V as well, where a transient analysis that starts at 0 ends. The slope is that of the closed loop.
#[test]
fn a_loop_rests_at_its_operating_point() {
    for loop_ in ["b1 a 0 v=idt(1e6*(v(1)-v(a)))", "e1 a 0 laplace {v(1)-v(a)} = {1meg*(1+s*1u)/(s*(1+s*10n))}"] {
        let run = run(&format!("v1 1 0 1 ac 1\n{loop_}\nr1 a 0 1k\n.op\n.dc v1 -1 2 0.5\n.tf v(a) v1\n.sens v(a)\n.tran 0.1u 50u uic"));
        assert!(run.warnings.is_empty(), "{:?}", run.warnings);
        assert!((run.plots[0].signal("a").unwrap()[0] - 1.0).abs() < 1e-9);
        let (at, a) = (run.plots[1].signal("v-sweep").unwrap(), run.plots[1].signal("a").unwrap());
        assert!(at.len() == 7 && at.iter().zip(a).all(|(v, a)| (v - a).abs() < 1e-9), "{a:?}");
        assert!((run.plots[2].signal("transfer_function").unwrap()[0] - 1.0).abs() < 1e-9);
        let end = &run.plots.last().unwrap();
        assert!((end.signal("a").unwrap().last().unwrap() - 1.0).abs() < 1e-3);
        // What rests at 0 V rests there as part of the loop.
        let zero = self::run(&format!("v1 1 0 0\n{loop_}\n.tf v(a) v1"));
        assert!((zero.plots[0].signal("transfer_function").unwrap()[0] - 1.0).abs() < 1e-9);
    }
}

/// Of two places of rest it is the one to which time leads: from 0 V up to the root above.
#[test]
fn a_loop_rests_where_time_leads() {
    let run = run("b1 a 0 v=idt(1e6*(v(a)-v(a)^3+0.1))\n.op\n.tran 0.1u 100u uic");
    let (op, end) = (run.plots[0].signal("a").unwrap()[0], *run.plots[1].signal("a").unwrap().last().unwrap());
    assert!((op - 1.046_680_53).abs() < 1e-6 && (end - op).abs() < 1e-3, "{op} {end}");
}

/// The operating point of a loop is where a transient analysis from 0 ends: with an amplifier that limits,
/// a transistor, a diode, two integrals in one loop and a loop within a loop.
#[test]
fn a_loop_rests_where_a_transient_analysis_ends() {
    let models = ".model qn npn(bf=100 is=1e-15)\n.model dd d(is=1e-14)";
    for parts in [
        "b1 g 0 v=idt(1e5*(v(r)-v(o)))\nb2 x 0 v=3*tanh(v(g))\nr1 x o 1k\nc1 o 0 10p",
        "b1 g 0 v=idt(1e5*(v(o)-v(r)))\nrd in o 5k\nq1 o x 0 qn\nrb g x 10k",
        "e1 g 0 laplace {v(r)-v(o)} = {1e5*(1+s*3u)/(s*(1+s*0.1u))}\nb2 x 0 v=v(g)+0.2*v(g)^3\nr1 x o 1k\nd1 o 0 dd",
        "e1 g 0 laplace {v(r)-v(o)} = {1e10*(1+s*20u)/s^2}\nb2 o 0 v=v(g)+0.1*v(g)^3",
        "b1 g 0 v=idt(1e5*(v(r)-v(o)))\nb2 o 0 v=idt(1e6*(v(g)-0.3*v(o)))",
    ] {
        let run = run(&format!("vin in 0 5\nvr r 0 0.5\n{parts}\n{models}\n.op\n.tran 1u 500u uic"));
        assert!(run.warnings.is_empty(), "{:?}", run.warnings);
        for name in ["g", "o"] {
            let (op, end) = (run.plots[0].signal(name).unwrap()[0], *run.plots[1].signal(name).unwrap().last().unwrap());
            assert!((op - end).abs() < 2e-3 * op.abs().max(0.1), "{name} of\n{parts}\n{op} {end}");
        }
        assert!((run.plots[0].signal("o").unwrap()[0] - 0.5).abs() < 1e-6, "{parts}");
    }
}

/// Where no rest is found the operating point says so, once, and keeps the start. Rounding makes
/// no rest: `1-tanh(v)` is 0 from 19 V on. One that never rests does not keep others from it.
#[test]
fn a_loop_without_rest_is_named() {
    let words = "an integral over time in a loop, is held at the start: what it integrates is not 0 there, and no value was found at which it is";
    for of in ["1+v(a)^2", "1-tanh(v(a))", "1meg*(2+sin(v(a)))"] {
        let run = run(&format!("v1 1 0 1\nb1 a 0 v=idt({of})\nr1 a 0 1k\n.op\n.dc v1 0 1 0.25\n.dc temp 0 50 50"));
        assert!(run.plots.iter().all(|p| p.signal("a").unwrap().iter().all(|v| v.abs() < 1e-12)), "{of}");
        assert!(run.warnings.len() == 1 && run.warnings[0].starts_with(&format!("v(b1#idt1), {words}")), "{of}: {:?}", run.warnings);
        let swept = self::run(&format!("v1 1 0 1\nb1 a 0 v=idt({of})\nr1 a 0 1k\n.dc temp 0 50 50"));
        assert!(swept.warnings == run.warnings, "{of}: {:?}", swept.warnings);
    }
    // Below 0 V the transistor is off, and only gmin would close the loop, at -5 GV.
    let run = regulator("vm m 0 -1\nb1 g 0 v=idt(1meg*(v(m)-v(fb)))", ".op");
    assert!(run.warnings.len() == 1 && run.warnings[0].contains(&format!("v(b1#idt1), {words}")), "{:?}", run.warnings);
    assert!(run.plots[0].signal("g").unwrap()[0].abs() < 1e-12);
    // The phase of an oscillator that loads the output of the regulator.
    let run = self::run("v1 1 0 1\nb1 a 0 v=idt(1meg*(v(1)-v(b)))\nr1 a b 1k\nb2 b 0 i=1u*sin(idt(1meg*(3+v(b))))\n.op");
    assert!((run.plots[0].signal("b").unwrap()[0] - 1.0).abs() < 1e-6);
    assert!(run.warnings.len() == 1 && run.warnings[0].contains(&format!("v(b2#idt1), {words}")), "{:?}", run.warnings);
}

/// A switch with hysteresis keeps its memory along a sweep, also beside an integral.
#[test]
fn a_sweep_beside_an_integral_remembers() {
    let deck = |more: &str| {
        run(&format!("vc c 0 0\nv1 1 0 1\ns1 1 b c 0 m\nr1 b 0 1k\n.model m sw(vt=1 vh=0.5 ron=1 roff=1g)\n{more}\n.dc vc 0 2 0.25"))
    };
    let (with, without) = (deck("b1 q 0 v=idt(v(c),3)"), deck(""));
    assert_eq!(with.plots[0].signal("b"), without.plots[0].signal("b"));
    assert!(with.plots[0].signal("q").unwrap().iter().all(|v| *v == 3.0));
}

#[test]
fn small_signals() {
    let run = run(&format!(
        "{SINE}b1 a 0 v=idt(v(1))\nb2 b 0 v=ddt(v(1))\nb3 0 c i=2*ddt(v(1))*v(1)\nr3 c 0 1\n.ac dec 1 1 1k"
    ));
    for row in 0..4 {
        let w = 2.0 * PI * 10f64.powi(row as i32);
        for (name, size, degrees) in [("a", 1.0 / w, -90.0), ("b", w, 90.0), ("c", 2.0 * w, 90.0)] {
            let (got, angle) = polar(&run.plots[0], name, row);
            assert!((got / size - 1.0).abs() < 1e-9 && (angle - degrees).abs() < 1e-7, "{name}: {got:e} at {angle}");
        }
    }
    let said = refused(&format!("{SINE}b1 a 0 v=idt(v(1))\n.ac lin 2 0 10"));
    assert_eq!(said, "no steady state: at 0 Hz the integral over time at v(b1#idt1) is infinite. Start the sweep above 0 Hz");
}

/// ngspice 47 is 5 % low here: it takes the difference over the step before.
#[test]
fn the_derivative_of_a_sine() {
    let run = run(&format!(
        "{SINE}.param c0=2 c1=1\nb1 a 0 v=ddt(v(1))\nb2 0 b i=ddt(v(1))*(c0+c1*tanh(v(1)))\nr2 b 0 1\n\
         b3 c 0 v=ddt(idt(v(1)))\nb4 d 0 v=ddt(ddt(v(1)))\nb5 0 e i=ddt(ddt(v(1)))\nr5 e 0 1\n.tran 10u 2m"
    ));
    // The first row is the operating point, where nothing changes yet.
    let (plot, rate) = (&run.plots[0], |t: f64| if t > 0.0 { W * (W * t).cos() } else { f64::NAN });
    assert!(off(plot, "a", rate) < 1e-3 * W);
    assert!(off(plot, "b1#ddt1", rate) < 1e-3 * W);
    assert!(off(plot, "b", |t| rate(t) * (2.0 + (W * t).sin().tanh())) < 2e-3 * W);
    assert!(off(plot, "c", |t| (W * t).sin()) < 1e-3);
    // The second derivative jumps at the start, where the first one does.
    let second = |t: f64| if t > 20e-6 { -W * W * (W * t).sin() } else { f64::NAN };
    assert!(off(plot, "d", second) < 1e-2 * W * W, "{:e}", off(plot, "d", second) / W / W);
    assert!(off(plot, "e", second) < 1e-2 * W * W, "{:e}", off(plot, "e", second) / W / W);
}

/// A constant factor of a derivative counts as written inside it, however it is written: the voltage of its
/// node is then in volts, as its tolerance is.
#[test]
fn a_factor_of_a_derivative_belongs_inside() {
    let bits = |v: &str| {
        let run = run(&format!("{SINE}.param k=0.25m\nr1 1 2 1k\nc2 2 0 .1u\nb1 a 0 v={v}\n.tran 10u 2m"));
        ["time", "a", "b1#ddt1"].map(|s| run.plots[0].signal(s).unwrap().iter().map(|v| v.to_bits()).collect::<Vec<_>>())
    };
    let inside = bits("ddt(k*v(2))");
    assert!(inside == bits("k*ddt(v(2))"));
    let both = bits("-ddt(k*v(2)*2/4)+ddt(k*v(1)*2/4)");
    assert!(both == bits("(-(k*ddt(v(2)))+k*ddt(v(1)))*2/4"));
    // What is no term of it stays as it is.
    assert!(bits("tanh(ddt(k*v(2)))+k*v(1)") == bits("tanh(k*ddt(v(2)))+k*v(1)"));
}

/// The collector of a transistor at its bias moves by nanovolts while the operating point settles, which
/// is hundreds of volts per second. This stopped after 3 fs with "time step too small" at every `reltol`.
#[test]
fn the_derivative_of_a_quiet_node_with_a_factor() {
    let deck = "vdd vdd 0 5\nr3 vdd n3 2k\nq3 n3 b3 0 0 nf\nrb3 n3 b3 100k\n\
        .model nf npn level=4 rcx=9 rci=35 vo=1.3 gamm=2e-12 hrcf=1 rbx=22 rbi=55 re=2.5 is=3e-17 nf=1.004 nr=1.01 fc=0.85\n\
        + cbeo=1e-15 cje=1.4e-14 pe=0.85 me=0.32 cbco=5e-16 cjc=7e-15 pc=0.65 mc=0.36 cjep=4e-15 cjcp=1e-14 ibei=3e-19\n\
        + iben=1e-16 nen=1.9 ibci=1e-18 vef=55 ver=4.5 ikf=7e-3 ikr=6e-4 tf=2.2e-12 qtf=0.05 xtf=7 vtf=1.6 itf=0.02 tr=3e-10\n\
        c4 n3 0 2p\nb4 n4 0 v=1n*ddt(v(n3))\n.tran 4n 1u";
    for reltol in ["1e-2", "1e-3", "1e-5"] {
        let run = run(&format!("{deck}\n.options reltol={reltol}"));
        let v = run.plots[0].signal("n4").unwrap();
        assert!(v.len() < 300 && v.iter().all(|v| v.abs() < 1e-5), "{reltol}: {} rows", v.len());
    }
}

/// A factor before a derivative of a derivative stays where it is written. With it inside both, the inner
/// node was nanovolts, and the error 3.7 % at a `reltol` of 1e-3 and still 0.7 % at 1e-5.
#[test]
fn a_scaled_second_derivative_follows_reltol() {
    const W6: f64 = 2e6 * PI;
    for (reltol, most) in [("1e-3", 1.6e-2), ("1e-4", 4.5e-3), ("1e-5", 1.4e-3)] {
        let run = run(&format!(
            "v1 x 0 sin(0 1 1meg)\nb1 y 0 v=2.533029591e-14*ddt(ddt(v(x)))\nb2 z 0 v=ddt(2.533029591e-14*ddt(v(x)))\n\
             .tran 0.1u 5u\n.options reltol={reltol}"
        ));
        let plot = &run.plots[0];
        for name in ["y", "z"] {
            let error = off(plot, name, |t| if t > 0.2e-6 { -(W6 * t).sin() } else { f64::NAN });
            assert!(error < most, "{name} at {reltol}: {error:e}");
        }
        // The inner node has what is written there, the bare first derivative.
        assert!(off(plot, "b1#ddt2", |t| if t > 0.0 { W6 * (W6 * t).cos() } else { f64::NAN }) < 2.0 * most * W6);
    }
}

/// A single derivative beside such a one still takes its factor. With the factor of the second one inside
/// as well this gave spikes of 69 kV at a `reltol` of 1e-5, without a word.
#[test]
fn a_second_derivative_beside_a_first_one_has_no_spikes() {
    let run = run("v1 x 0 sin(0 1 1meg)\nb1 y 0 v=2.533029591e-14*ddt(ddt(v(x)))+1.591549431e-07*ddt(v(x))+v(x)\nr1 y 0 1\n\
                   .tran 0.1u 5u\n.options reltol=1e-5");
    let plot = &run.plots[0];
    assert!(plot.signal("y").unwrap().len() < 100_000);
    // The first derivative has a step at 0, so the second is a peak there.
    let error = off(plot, "y", |t| if t > 20e-9 { (2e6 * PI * t).cos() } else { f64::NAN });
    assert!(error < 1e-3, "{error:e}");
}

/// A charge is derived once more by its element, so a derivative in it is the inner one of two and keeps
/// what is written. With the factor inside it this was 3.7 % off at a `reltol` of 1e-3, 1.5 % at 1e-4 and 0.7 % at 1e-5.
#[test]
fn a_derivative_in_a_charge_is_taken_as_written() {
    const W6: f64 = 2e6 * PI;
    for (reltol, most) in [("1e-3", 1.6e-2), ("1e-4", 4.5e-3), ("1e-5", 1.4e-3)] {
        let run = run(&format!(
            "v1 x 0 sin(0 1 1meg)\nc1 0 y q=2.533029591e-14*ddt(v(x))\nr1 y 0 1\n.tran 0.1u 5u\n.options reltol={reltol}"
        ));
        let error = off(&run.plots[0], "y", |t| if t > 0.2e-6 { -(W6 * t).sin() } else { f64::NAN });
        assert!(error < most, "at {reltol}: {error:e}");
    }
}

/// Beside a jump, the node that jumps is named, not the derivative of something that goes on evenly.
#[test]
fn a_derivative_does_not_jump_with_another_node() {
    let run = run(&format!("{SINE}b1 d 0 v=ddt(v(1))\nb2 j 0 v=time>0.5m ? 1 : 0\n.tran 10u 1m"));
    assert!(run.warnings.len() == 1 && run.warnings[0].starts_with("tran: v(j) jumps at t = 5.0000"), "{:?}", run.warnings);
}

/// An integral over nanoseconds is some nanovolts, far below `vntol`, and still followed: what is
/// integrated swings ten times while the capacitor charges, and nothing else shows it.
#[test]
fn a_small_integral_is_as_good_as_a_large_one() {
    let deck = "v1 1 0 pulse(0 1 0 1p 1p 1 2)\nr1 1 a 1k\nc1 a 0 1p\nb1 b 0 v=idt(sin(20*pi*v(a)))\n.tran 0.1n 10n";
    let rough = run(deck);
    let fine = run(&format!("{deck}\n.options reltol=1e-7"));
    let end = |r: &Run| *r.plots[0].signal("b").unwrap().last().unwrap();
    let peak = fine.plots[0].signal("b").unwrap().iter().fold(0.0, |m, v| v.abs().max(m));
    assert!((end(&rough) - end(&fine)).abs() < 1e-3 * peak, "{:e} {:e} {peak:e}", end(&rough), end(&fine));
}

#[test]
fn a_loop_is_closed_by_an_integral() {
    let run = run("v1 1 0 1\nb1 a 0 v=idt(1e6*(v(1)-v(a)))\nb2 b 0 v=idt(1e6*(v(1)-v(b)),3)\n.tran 10n 5u");
    assert!(off(&run.plots[0], "a", |_| 1.0) < 1e-9);
    assert!(off(&run.plots[0], "b", |t| 1.0 + 2.0 * (-1e6 * t).exp()) < 2e-3);
}

/// `uic` and `.ic` may give the integral another start; `.ic` names its node.
#[test]
fn initial_conditions() {
    let deck = "v1 1 0 2\nb1 a 0 v=idt(1e6*v(1),1)\nc1 c 0 1n\nr1 c 0 1k\n";
    for (card, start) in [(".tran 10n 1u uic", 1.0), (".tran 10n 1u\n.ic v(c)=1", 1.0), (".tran 10n 1u\n.ic v(b1#idt1)=5", 6.0)] {
        let run = run(&format!("{deck}{card}"));
        assert!(off(&run.plots[0], "a", |t| start + 2e6 * t) < 1e-3 * (start + 2.0), "{card}");
    }
}

/// In a subcircuit the nodes have its name in front, and copies share nothing but the current.
#[test]
fn in_a_subcircuit() {
    let run = run(&format!(
        "{SINE}.subckt s in out k=1\nb1 0 out i=k*idt(v(in),k)\nr1 out 0 1k\n.ends\nx1 1 a s k=2\nx2 1 b s k=3 m=4\n\
         .save v(a) v(b) v(x1.b1#idt1)\n.tran 10u 1m"
    ));
    let (plot, near) = (&run.plots[0], 1e-3 * 2.0 / W);
    assert!(off(plot, "x1.b1#idt1", integral) < near);
    assert!(off(plot, "a", |t| 1e3 * 2.0 * (2.0 + integral(t))) < 1e3 * 2.0 * near);
    // Four copies of the source, and four of the resistor.
    assert!(off(plot, "b", |t| 1e3 * 3.0 * (3.0 + integral(t))) < 1e3 * 3.0 * near);
}

/// The value of a resistor, a capacitor or a charge may have them as well.
#[test]
fn in_other_elements() {
    let run = run(&format!(
        "{SINE}i1 0 a 1m\nr1 a 0 r={{1k-1e8*idt(v(a))}}\ni2 0 b 1m\nc2 b 0 c={{1u*(1+1k*idt(v(1)))}}\n.ic v(b)=0\n\
         e3 c 0 table {{idt(v(1))}} = (0,0) (1m,1)\n.tran 10u 1m"
    ));
    let plot = &run.plots[0];
    assert!(off(plot, "a", |t| (-1e5 * t).exp()) < 1e-3);
    assert!(off(plot, "c", |t| 1e3 * integral(t)) < 1e-3);
    // dv/dt = 1 mA / c(t), by many small steps.
    let (mut v, n, stop) = (0.0, 100_000, 1e-3);
    for k in 0..n {
        v += 1e3 / (1.0 + 1e3 * integral((k as f64 + 0.5) * stop / n as f64)) * stop / n as f64;
    }
    let got = *plot.signal("b").unwrap().last().unwrap();
    assert!((got - v).abs() < 1e-3 * v, "{got} {v}");
}

/// Two names, `idt1` and `idt2`, in the order of the text; the same integral again is no new one.
#[test]
fn the_nodes_are_named_in_the_order_of_the_text() {
    let run = run(&format!("{SINE}b1 a 0 v=idt(2*v(1))*idt(idt(v(1)))+idt(2*v(1),1)+ddt(v(1))\n.op"));
    let names: Vec<&str> = run.plots[0].info.signals.iter().map(|s| s.name.as_str()).filter(|n| n.contains('#')).collect();
    assert_eq!(names, ["v(b1#idt1)", "v(b1#idt2)", "v(b1#idt3)", "v(b1#ddt1)"]);
    let run = self::run(&format!("{SINE}b1 a 0 v=idt(2*v(1))*idt(idt(v(1)))\n.tran 10u 1m"));
    assert!(off(&run.plots[0], "b1#idt1", |t| 2.0 * integral(t)) < 1e-6);
    assert!(off(&run.plots[0], "b1#idt3", integral) < 1e-6);
}

/// Helpers draw nothing from the circuit and add no noise.
#[test]
fn no_noise_and_no_load() {
    let deck = "v1 1 0 dc 1 ac 1\nr1 1 a 1k\nr2 a 0 1k\nc1 a 0 1n\n";
    let noise = |more: &str| {
        let run = run(&format!("{deck}{more}\n.noise v(a) v1 dec 5 1k 10meg"));
        run.plots[0].signal("onoise_spectrum").unwrap().to_vec()
    };
    let (with, without) = (noise("b1 b 0 v=idt(v(a))+ddt(v(a))*v(a)"), noise(""));
    assert!(with.iter().zip(&without).all(|(a, b)| (a / b - 1.0).abs() < 1e-12));
    // Behind a derivative alone there is no noise of the 1 ohm.
    let alone = run("v1 1 0 ac 1\nb1 b 0 v=ddt(v(1))\nr1 b 0 1k\n.noise v(b) v1 dec 1 1k 10k");
    assert!(alone.plots[0].signal("onoise_spectrum").unwrap().iter().all(|v| *v == 0.0));
}

#[test]
fn a_name_that_an_integral_needs_is_refused() {
    let said = refused("r1 b1#idt1 0 1k\nb1 a 0 v=idt(time)\n.op");
    assert_eq!(said, "deck.cir:3: the name 'b1#idt1' is needed for a node inside this element");
}

/// A regulator from 5 V: the integrator drives the base until half of the output is 2.5 V.
fn regulator(amplifier: &str, analyses: &str) -> Run {
    run(&format!(
        "vin in 0 5\nvref ref 0 dc 2.5 ac 1\n{amplifier}\nq1 in g out qn\nr1 out fb 1k\nr2 fb 0 1k\nrl out 0 100\n\
         c1 out 0 1u\n.model qn npn(bf=100 is=1e-15)\n{analyses}"
    ))
}

/// The loop of a regulator rests where its output is 5 V, and the small signals are those there.
#[test]
fn a_regulator_rests_at_its_operating_point() {
    let all = ".op\n.ac lin 1 100 100\n.noise v(out) vref lin 1 100 100\n.pz ref 0 out 0 vol pz\n.tf v(out) vref\n.dc vref 0.5 1.5 0.5";
    for (amplifier, name) in [("b1 g 0 v=idt(1meg*(v(ref)-v(fb)))", "b1#idt1"), ("e1 g 0 laplace {v(ref)-v(fb)} = {1meg*(1+s*1u)/s}", "e1#s1")] {
        let run = regulator(amplifier, all);
        assert!(run.warnings.is_empty(), "{:?}", run.warnings);
        assert!(run.remarks.len() == 1 && run.remarks[0].to_string().starts_with(&format!("the operating point is where v({name}) = ")));
        assert!((run.plots[0].signal("out").unwrap()[0] - 5.0).abs() < 1e-6);
        // As with 1/(s+1m), by another way.
        assert!((polar(&run.plots[1], "out", 0).0 - 1.984).abs() < 1e-3);
        let gain = run.plots.iter().find_map(|p| p.signal("transfer_function")).unwrap()[0];
        assert!((gain - 2.0).abs() < 1e-6, "{gain}");
        let swept = run.plots.last().unwrap().signal("out").unwrap();
        assert!(swept.iter().zip([1.0, 2.0, 3.0]).all(|(v, w)| (v - w).abs() < 1e-6), "{swept:?}");
    }
}

/// A given start is kept, and what the small signals around such a point are worth has to be said.
#[test]
fn small_signals_beside_a_loop_that_is_held() {
    let run = regulator("b1 g 0 v=idt(1meg*(v(ref)-v(fb)),0)", ".ac lin 1 1 1\n.noise v(out) vref lin 1 100 100\n.pz ref 0 out 0 vol pz\n.tf v(out) vref");
    let start = "v(b1#idt1), an integral over time, is held at its start, and what it integrates is not 0: the circuit does not rest";
    for analysis in ["ac", "noise", "pz", "tf"] {
        assert!(run.warnings.iter().any(|w| w.starts_with(&format!("{analysis}: {start}"))), "{analysis}: {:?}", run.warnings);
    }
    let open = "tf: v(b1#idt1), an integral over time, is held at its start, so a loop through it is open here, as in .dc";
    assert!(run.notes.iter().any(|n| n == open));
    // Where every slope is the same everywhere the operating point does not matter.
    silent(&regulator("b1 x 0 v=idt(v(ref))\nvg g 0 0", ".op"));
    silent(&self::run("v1 a 0 dc 1 ac 1\nb1 b 0 v=2*idt(v(a)/3)-v(a)\n.ac lin 1 1 1"));
}

/// A charge pump that limits feeds the filter of a phase-locked loop, which is written with its
/// phases. The oscillator has 50 MHz/V and a gain that bends.
const PUMP: &str = "b0 0 vc i=100u/6.2831853*limit(v(ref)-v(ph)/20,-1,1)\nr1 vc z 5k\nc1 z 0 100p\nc2 vc 0 5p";
const STEP: &str = "vref ref 0 dc 1 ac 1 pwl(0 1 10u 1 10.1u 1.05)";

/// A buck converter with hard switches and an integrating compensator.
const BUCK: &str = "vin in 0 10\nvr r 0 2.5 ac 1\nvt t 0 pulse(0 1 0 9.8u 0.1u 0.1u 10u)\nb1 c 0 v=idt(2k*(v(r)-v(o)/2))\n\
                    s1 in sw c t sm\nd1 0 sw dm\nl1 sw o 47u\nc1 o 0 100u\nrl o 0 5\n.model dm d(is=1n)\n\
                    .model sm sw(vt=0 vh=0 ron=10m roff=10meg)";

/// Only capacitors reach the pumped node, so nothing decides about it while the phase is held.
/// The pump has to give no current, and that says where the phase is.
#[test]
fn a_pump_decides_where_the_integral_is() {
    let run = run(&format!("{STEP}\n{PUMP}\nb1 ph 0 v=idt(6.2831853*50meg*tanh(v(vc)))\n.op\n.ac lin 1 10k 10k\n.pz ref 0 ph 0 vol pol"));
    assert!((run.plots[0].signal("ph").unwrap()[0] - 20.0).abs() < 1e-9);
    assert!(run.plots[0].signal("vc").unwrap()[0].abs() < 1e-9);
    assert!((polar(&run.plots[1], "ph", 0).0 - 20.03319).abs() < 1e-5);
    let poles = &run.plots[2];
    for (k, (re, im)) in [(-4.083555e7, 0.0), (-5.822275e5, 1.452535e6)].into_iter().enumerate() {
        let names: Vec<&str> = poles.info.signals.iter().map(|s| s.name.as_str()).collect();
        let near = |p: &str| poles.signal(p).is_some_and(|v| (v[0] - re).abs() < 1e-5 * f64::abs(re) && (v[1].abs() - im).abs() < 1e2);
        assert!(names.iter().any(|n| near(n)), "{k}: {names:?}");
    }
}

/// An integral that is held is its start and not what a conductance would leave of it: a comparison
/// sees the difference, whatever is integrated, and in whichever direction.
#[test]
fn a_held_integral_is_exactly_its_start() {
    for of in ["1meg*v(r)", "-1e10*v(r)"] {
        let run = run(&format!(
            "vr r 0 1\nb1 a 0 v=idt({of},0)\nb2 above 0 v=v(a)>0?1:0\nb3 below 0 v=v(a)<0?1:0\nb4 p 0 v=idt({of})\n.op\n.dc vr 1 2 1"
        ));
        for plot in &run.plots {
            for name in ["a", "above", "below", "p"] {
                assert!(plot.signal(name).unwrap().iter().all(|v| *v == 0.0), "{name} with {of}");
            }
        }
    }
}

/// The control and the saw of this converter both start at 0 V, and its switch asks which one is
/// higher. The answer must not hang on what is left of the voltage of an integral.
#[test]
fn a_switch_beside_a_held_integral() {
    let run = run(&format!("{BUCK}\n.op\n.ac lin 1 100 100\n.tran 1u 20m"));
    let op = |name: &str| run.plots[0].signal(name).unwrap()[0];
    assert!((op("o") - 9.98004).abs() < 1e-5 && op("c") == 0.0, "{} {:e}", op("o"), op("c"));
    let (t, v) = (run.plots[2].signal("time").unwrap(), run.plots[2].signal("o").unwrap());
    let late = t.windows(2).zip(v.windows(2)).filter(|(t, _)| t[0] >= 19e-3);
    let mean = late.map(|(t, v)| 0.5 * (v[0] + v[1]) * (t[1] - t[0])).sum::<f64>() / 1e-3;
    assert!((mean - 5.0745).abs() < 0.01, "{mean}");
}

/// The pump feeds nothing but a capacitor. Then every voltage follows from one equation at rest, one
/// after the other, and the integral is still part of a loop. So it is with two of them, and with
/// two integrators in a row.
#[test]
fn a_pump_into_one_capacitor_closes_a_loop() {
    let first = "b1 0 vc i=100u*limit(1-v(ph)/20,-1,1)\nc1 vc 0 5p\nb2 ph 0 v=idt(1meg*v(vc))";
    let second = "b3 0 vd i=100u*(1-v(p2))\nc3 vd 0 5p\nb4 x 0 v=idt(1meg*v(vd))\nb5 p2 0 v=idt(1meg*v(x))";
    for (deck, wanted) in [(first.to_string(), &[("ph", 20.0)][..]), (format!("{first}\n{second}"), &[("ph", 20.0), ("x", 0.0), ("p2", 1.0)])] {
        let run = run(&format!("{deck}\n.op\n.tran 1n 10n"));
        for plot in &run.plots {
            for (name, level) in wanted {
                assert!((plot.signal(name).unwrap()[0] - level).abs() < 1e-9, "{name}");
            }
        }
    }
}

/// Two pumps beside a loop that never rests: that one stays at its start, and the others are let go.
#[test]
fn pumps_beside_a_loop_without_rest() {
    let pump = |k: usize| format!("b{k} 0 c{k} i=10u*limit({k}-v(p{k}),-4,4)\nc{k} c{k} 0 5p\nbp{k} p{k} 0 v=idt(1meg*v(c{k}))\n");
    let run = run(&format!("{}b7 a 0 v=idt(1+v(a)^2)\n{}.op", pump(1), pump(2)));
    let op = |name: &str| run.plots[0].signal(name).unwrap()[0];
    assert!((op("p1") - 1.0).abs() < 1e-9 && (op("p2") - 2.0).abs() < 1e-9 && op("a") == 0.0);
    assert!(run.warnings.len() == 1 && run.warnings[0].starts_with("v(b7#idt1), an integral over time in a loop, is held"));
}

/// `sdt(x)` is `idt(x, 0)`, as in PSpice and Xyce: a loop through it is open at the operating point.
#[test]
fn sdt_starts_at_zero() {
    let run = run("v1 1 0 1\nb1 a 0 v=sdt(1e6*(v(1)-v(a)))\nb2 b 0 v=idt(1e6*(v(1)-v(b)))\n.op\n.tran 10n 5u");
    let op = |name: &str| run.plots[0].signal(name).unwrap()[0];
    assert!(op("a") == 0.0 && (op("b") - 1.0).abs() < 1e-9, "{:e} {}", op("a"), op("b"));
    assert!(off(&run.plots[1], "a", |t| 1.0 - (-1e6 * t).exp()) < 1e-3);
}

/// The first row and the last one.
#[track_caller]
fn ends(plot: &Plot, name: &str) -> (f64, f64) {
    let v = plot.signal(name).unwrap();
    (v[0], *v.last().unwrap())
}

/// The first row of a transient analysis is the operating point. A loop that is locked and then
/// disturbed needs no `.ic`, nor does a regulator whose load steps.
#[test]
fn a_transient_analysis_starts_where_the_loop_rests() {
    let pump = "g1 0 vc cur={100u/6.2831853*(v(ref)-v(ph)/20)}\nr1 vc z 5k\nc1 z 0 100p\nc2 vc 0 5p";
    for phase in ["b1 ph 0 v=idt(6.2831853*50meg*v(vc))", "e1 ph 0 laplace {v(vc)} = {6.2831853*50meg/s}"] {
        let run = run(&format!("vref ref 0 1\n{pump}\n{phase}\n.tran 0.05u 60u"));
        let (first, last) = ends(&run.plots[0], "ph");
        assert!((first - 20.0).abs() < 1e-9 && (last - 20.0).abs() < 1e-6, "{first} {last}");
    }
    let run = run(&format!("{STEP}\n{PUMP}\nb1 ph 0 v=idt(6.2831853*50meg*tanh(v(vc)))\n.tran 0.05u 60u"));
    let (first, last) = ends(&run.plots[0], "ph");
    assert!((first - 20.0).abs() < 1e-9 && (last - 21.0).abs() < 1e-3, "{first} {last}");
    let run = self::run(
        "vin in 0 8\nvref ref 0 2.5\nb1 g 0 v=idt(1meg*(v(ref)-v(fb)))\nq1 in g out qn\nr1 out fb 1k\nr2 fb 0 1k\nrl out 0 100\n\
         il out 0 pwl(0 0 1m 0 1.001m 20m)\nc1 out 0 1u\n.model qn npn(bf=100 is=1e-15)\n.op\n.tran 10u 2m",
    );
    let (op, tran) = (&run.plots[0], &run.plots[1]);
    for name in ["out", "g", "b1#idt1"] {
        assert_eq!(op.signal(name).unwrap()[0], ends(tran, name).0, "{name}");
    }
    let low = tran.signal("out").unwrap().iter().fold(f64::INFINITY, |m, v| v.min(m));
    assert!((ends(tran, "out").0 - 5.0).abs() < 1e-6 && (ends(tran, "g").0 - 5.816863).abs() < 1e-5);
    assert!((low - 4.994292).abs() < 1e-4, "{low}");
}

/// Four ways to start elsewhere: `idt(x, ic)`, `sdt(x)`, `.ic` on the integral, and `uic`. What
/// `.ic` says is for the transient analysis alone.
#[test]
fn a_start_of_its_own_is_kept() {
    let near = |got: Vec<f64>, wanted: &[f64]| {
        assert!(got.len() == wanted.len() && got.iter().zip(wanted).all(|(v, w)| (v - w).abs() < 1e-9), "{got:?} {wanted:?}");
    };
    let deck = |integral: &str, more: &str| {
        let run = run(&format!("v1 ref 0 1\nb1 out 0 v={integral}\nrl out 0 1k\n{more}"));
        assert!((ends(run.plots.last().unwrap(), "out").1 - 1.0).abs() < 1e-3);
        run.plots.iter().map(|p| p.signal("out").unwrap()[0]).collect::<Vec<_>>()
    };
    let x = "1meg*(v(ref)-v(out))";
    near(deck(&format!("idt({x},0.2)"), ".op\n.tran 0.1u 10u"), &[0.2, 0.2]);
    near(deck(&format!("sdt({x})"), ".op\n.tran 0.1u 10u"), &[0.0, 0.0]);
    near(deck(&format!("idt({x})"), ".op\n.tran 0.1u 10u uic"), &[1.0, 0.0]);
    near(deck(&format!("idt({x})"), ".ic v(b1#idt1)=0.2\n.op\n.tran 0.1u 10u"), &[1.0, 0.2]);
}

/// The loop rests only with 0 V at the pumped node. Where `.ic` says something else it does not rest,
/// and the phase starts at 0. Where `.ic` says the same it does.
#[test]
fn a_node_that_is_held_has_the_say() {
    for (level, wanted) in [(0.1, 0.0), (0.0, 20.0)] {
        let pump = "g1 0 vc cur={100u/6.2831853*(v(ref)-v(ph)/20)}\nr1 vc z 5k\nc1 z 0 100p\nc2 vc 0 5p";
        let run = run(&format!("{STEP}\n{pump}\nb1 ph 0 v=idt(6.2831853*50meg*v(vc))\n.ic v(vc)={level}\n.tran 0.05u 9u"));
        let (phase, node) = (ends(&run.plots[0], "ph"), ends(&run.plots[0], "vc").0);
        assert!((phase.0 - wanted).abs() < 1e-6 && (phase.1 - 20.0).abs() < 0.1 && (node - level).abs() < 1e-6, "{phase:?} {node}");
        assert_eq!(run.notes.iter().any(|n| n.starts_with("the transient analysis starts with v(b1#idt1), an integral")), level != 0.0);
    }
    // The output of the source is no node that can be held: the pump fixes it.
    let said = refused(&format!("{STEP}\n{PUMP}\nb1 ph 0 v=idt(6.2831853*50meg*v(vc))\n.ic v(ph)=10\n.tran 0.05u 9u"));
    assert!(said.contains("cannot hold v(ph) at 10 V: the circuit fixes it at 20"), "{said}");
}

/// A loop does not take a node away from its `.ic` by a little either. What holds the node is a
/// conductance: 3 mV beside the rest an integral would go to 30 MV, and one behind a transistor to
/// a place where 300 kA flow. The names of a supply and of a node outside of the loop change nothing.
#[test]
fn an_ic_close_to_the_rest_is_no_rest() {
    let regulator = |drive: &str, ic: &str| {
        format!(
            "vin in 0 10\nvref ref 0 5.003\nb1 g 0 v=idt(100k*(v(ref)-v(o)))\n{drive}\nc1 o 0 1u\nrl o 0 10\nr2 o x 100\n\
             c2 x 0 1u\n.model qn npn(bf=100 is=1e-15)\n.ic {ic}\n.tran 0.1u 200u"
        )
    };
    for drive in ["r1 g o 1", "q1 in g o qn"] {
        for (ic, rests) in [("v(o)=5", false), ("v(o)=5.0029999", false), ("v(o)=5.003", true), ("v(x)=1 v(in)=10.001", true)] {
            let run = run(&regulator(drive, ic));
            let plot = &run.plots[0];
            let (start, top) = (ends(plot, "g").0, plot.signal("g").unwrap().iter().fold(0.0f64, |m, v| m.max(v.abs())));
            let said = run.notes.iter().any(|n| n.starts_with("the transient analysis starts with v(b1#idt1)"));
            assert!((start > 5.0) == rests && said != rests && top < 6.0, "{drive}, {ic}: {start} {top} {:?}", run.notes);
        }
    }
    // The oscillator of a phase-locked loop has its frequency at 0.4 V.
    let pump = "g1 0 vc cur={100u/6.2831853*(v(ref)-v(ph)/20)}\nr1 vc z 5k\nc1 z 0 100p\nc2 vc 0 5p";
    let run = run(&format!("{STEP}\n{pump}\nb1 ph 0 v=idt(6.2831853*(50meg*v(vc)-20meg))\n.ic v(vc)=0.4001\n.tran 0.05u 9u"));
    let phase = ends(&run.plots[0], "ph");
    assert!(phase.0.abs() < 1e-6 && (phase.1 - 20.0).abs() < 0.1, "{phase:?}");
}

/// With `.ic` for the phase of the oscillator the loop is open where a transient analysis starts.
/// The compensator, which is in the same loop, is no loop by itself then: nothing lets go of it,
/// not even here, where nothing flows into it at the start.
#[test]
fn a_loop_through_a_started_integral_is_none() {
    let run = run("br ref 0 v=cos(idt(2*pi*10meg))\nbd pd 0 v=v(ref)*v(vco)\n\
                   e1 ctl 0 laplace {v(pd)} = {0.4*(1+s/300k)/((s/300k)*(1+s/12meg))}\n\
                   bv vco 0 v=-sin(idt(2*pi*(10meg+1meg*v(ctl))))\n.ic v(bv#idt1)=0\n.tran 5n 1u");
    let plot = &run.plots[0];
    let (compensator, phase) = (ends(plot, "e1#s1").0, ends(plot, "bv#idt1").0);
    assert!(compensator.abs() < 1e-12 && phase.abs() < 1e-9, "{compensator:e} {phase}");
    assert!(run.remarks.is_empty(), "{:?}", run.remarks);
}

/// Whoever starts a transient analysis is told where: at the rest of the loop, or at the start of
/// the integral if there is none, as in a converter that switches.
#[test]
fn a_transient_analysis_says_where_it_starts() {
    let run = run(&format!("{STEP}\n{PUMP}\nb1 ph 0 v=idt(6.2831853*50meg*v(vc))\n.tran 0.05u 1u"));
    let words = "the operating point is where v(b1#idt1) = 20 V, an integral over time in a loop: what it integrates is 0 there. \
                 A transient analysis without uic starts there as well. For a start of its own write idt(x, 0), or name the \
                 integral in .ic";
    assert!(run.remarks.len() == 1 && run.remarks[0].to_string() == words, "{:?}", run.remarks);
    let more = |n: &str| {
        format!("the transient analysis starts with v(b1#idt1){n}, an integral over time in a loop, at 0 V: no place was found at which the loop rests")
    };
    let run = self::run(&format!("{BUCK}\n.tran 1u 100u"));
    assert_eq!(run.notes, [more("")]);
    assert!(run.warnings.is_empty() && run.remarks.is_empty(), "{:?} {:?}", run.warnings, run.remarks);
    let run = self::run("b1 a 0 v=idt(1+v(a)^2)\nb2 b 0 v=idt(1+v(b)^2)\n.tran 1m 0.1");
    assert_eq!(run.notes, [more(" (with 1 more)")]);
}

/// The loop rests at -1 uV and at 1 V, and does not stay at the one that is found. As with a latch
/// that is balanced, nothing disturbs it, and that is said where the analysis starts.
#[test]
fn a_rest_that_does_not_last_is_told_at_the_start() {
    let deck = |start: &str, more: &str| {
        run(&format!("r1 a 0 1k\nb1 a 0 v=idt(1meg*(v(a)*(1-v(a))+1u){start})\n{more}\n.tran 0.1u 60u"))
    };
    let told = |run: &Run| run.notes.iter().any(|n| n.starts_with("t = 0: the state is not stable: v("));
    let still = deck("", "");
    assert!(told(&still), "{:?}", still.notes);
    assert!((ends(&still.plots[0], "a").1 + 1e-6).abs() < 1e-11);
    // From 0 it goes to the other one, and nothing is at rest at the start.
    for run in [deck(",0", ""), deck("", ".ic v(b1#idt1)=0")] {
        assert!(!told(&run) && (ends(&run.plots[0], "a").1 - 1.0).abs() < 1e-3, "{:?}", run.notes);
    }
}

/// A hard switch has no slope towards its control, and a loop that closes through it is one all the
/// same. What is integrated has two values, and neither is 0 at the start.
#[test]
fn a_hard_switch_closes_a_loop() {
    let words = "v(b1#idt1), an integral over time in a loop, is held at the start: what it integrates is not 0 there";
    let by_voltage = "s1 o 0 a 0 sm\nb2 z 0 v=v(a)\n.model sm sw(vt=1 vh=0 ron=1u roff=1g)";
    let by_current = "vs a a1 0\nr2 a1 0 1k\nw1 o 0 vs wm\n.model wm csw(it=1m ih=0 ron=1u roff=1g)";
    for switch in [by_voltage, by_current] {
        for analysis in [".op", ".dc vr 1 2 1"] {
            let run = run(&format!("vr r 0 1\nb1 a 0 v=idt(1meg*v(o))\nr1 r o 1k\n{switch}\n{analysis}"));
            assert!(run.warnings.len() == 1 && run.warnings[0].starts_with(words), "{switch}: {:?}", run.warnings);
        }
    }
    // With a smooth one it rests, half on.
    let run = run("vr r 0 1\nb1 a 0 v=idt(1meg*(v(r)-v(o)))\ns1 vd o a 0 sm\nvd vd 0 3\nrl o 0 1k\n\
                   .model sm vswitch(von=1 voff=0 ron=1 roff=1meg)\n.op");
    assert!(run.warnings.is_empty() && (run.plots[0].signal("b1#idt1").unwrap()[0] - 0.466_502_1).abs() < 1e-6);
}

/// A start of its own may be the one at which the charge pump gives no current. Then the loop is in
/// lock from the first row on: the oscillator, which has 10 MHz at 0 V, has the frequency of the
/// reference, in PSpice's words as in ours, with and without other loops beside it.
#[test]
fn a_start_that_the_pump_agrees_with_is_in_lock() {
    let pll = |of: &str, start: &str, pump: &str| {
        format!(
            "b0 pr 0 v={of}(6.2831853*1meg{start})\ng1 0 vc cur={{100u/6.2831853*{pump}}}\nr1 vc z 5k\nc1 z 0 100p\n\
             c2 vc 0 5p\nb1 ph 0 v={of}(6.2831853*(50meg*v(vc)+10meg){start})"
        )
    };
    let free = "b9 9 0 v=idt(1meg*(1-v(9)))";
    let (line, bent) = ("(v(pr)-v(ph)/20)", "tanh(v(pr)-v(ph)/20)");
    let in_lock = |deck: &str| {
        let run = run(&format!("{deck}\n.tran 0.05u 9u"));
        let plot = &run.plots[0];
        assert!(plot.signal("vc").unwrap().iter().all(|v| (v - 0.2).abs() < 1e-6), "{deck}: {:?}", ends(plot, "vc"));
        assert!(ends(plot, "ph").0.abs() < 1e-9 && run.warnings.is_empty(), "{deck}: {:?}", run.warnings);
        run
    };
    for pump in [line, bent] {
        in_lock(&pll("sdt", "", pump));
        in_lock(&pll("idt", ",0", pump));
        in_lock(&format!("{}\n.ic v(b1#idt1)=0", pll("idt", "", pump)));
        let run = in_lock(&format!("{free}\n{}", pll("sdt", "", pump)));
        assert_eq!(ends(&run.plots[0], "9"), (1.0, 1.0));
    }
    // What the start would have a comparison say is what the rows say.
    let run = run(&format!("{}\nb5 5 0 v=v(ph)>0?1:0\nb6 6 0 v=v(pr)>0?1:0\n.op", pll("sdt", "", line)));
    let at = |name: &str| ends(&run.plots[0], name).0;
    assert!((at("ph"), at("pr"), at("5"), at("6")) == (0.0, 0.0, 0.0, 0.0) && (at("vc") - 0.2).abs() < 1e-6);
}

/// The same at 2.56 GHz, where the phase goes 16 microradians within 1e-15 s: more than the smallest
/// voltage that counts. The oscillator has 2.4 GHz at 0 V, and what it makes of the volts may have
/// limits: beyond them the phase does not notice the pumped node. And at 10 mHz for each volt.
#[test]
fn fast_and_slow_oscillators_start_in_lock() {
    let filter = |r1: &str, r3: &str| format!("r1 vc z {r1}\nc1 z 0 63p\nc2 vc 0 2.1p\nr3 vc y {r3}\nc3 y 0 0.9p");
    for (tuning, rest) in [
        ("100meg*v(vc)", 1.6),
        ("100meg*limit(v(vc),0,3)", 1.6),
        // 100 MHz v + 30 MHz v^2 = 160 MHz below 0 V. No voltage above gives as much.
        ("100meg*v(vc)-30meg*v(vc)*abs(v(vc))", -(10.0 + 292f64.sqrt()) / 6.0),
    ] {
        for filter in [filter("12.7k", "4.7k"), filter("5k", "1k")] {
            let deck = format!(
                "b0 pr 0 v=sdt(6.283185307179586*40meg)\ng1 0 vc cur={{100u/6.283185307179586*(v(pr)-v(ph)/64)}}\n{filter}\n\
                 b1 ph 0 v=sdt(6.283185307179586*(2.4g+{tuning}))\n.op"
            );
            let vc = ends(&run(&deck).plots[0], "vc").0;
            assert!((vc - rest).abs() < 3e-4, "{deck}: {vc}, not {rest}");
        }
    }
    for hz in ["1meg", "1k", "10", "0.01"] {
        let deck = format!(
            "b0 pr 0 v=sdt(6.2831853*{hz})\ng1 0 vc cur={{16u*(v(pr)-v(ph))}}\nr1 vc z 5k\nc1 z 0 100u\nc2 vc 0 5u\n\
             b1 ph 0 v=sdt(6.2831853*{hz}*v(vc)/2)\n.op"
        );
        let vc = ends(&run(&deck).plots[0], "vc").0;
        assert!((vc - 2.0).abs() < 3e-4, "{deck}: {vc}");
    }
}

/// That nothing decides about the pumped node shows whatever the resistor of the loop filter is. With
/// some, as with 90047 ohms, rounding leaves 1e-21 S there.
#[test]
fn rounding_does_not_hide_an_open_node() {
    let pump = "r1 vc z 90047\nc1 z 0 22.135p\nc2 vc 0 1.1068p";
    let free = format!("vref ref 0 0.3\ng1 0 vc cur={{3.52803u*(v(ref)-v(ph)/20)}}\n{pump}\nb1 ph 0 v=idt(6.2831853*20.1075meg*v(vc))");
    let run = run(&format!("{free}\n.op\n.tran 0.2u 20u"));
    for plot in &run.plots {
        assert!((ends(plot, "ph").0 - 6.0).abs() < 1e-6 && ends(plot, "vc").0.abs() < 1e-9, "{:?}", ends(plot, "ph"));
    }
    // With a start of its own at which the pump gives no current.
    for (ohms, pump) in [(1119.8, "tanh(v(pr)-v(ph))"), (90047.0, "(v(pr)-v(ph))")] {
        let run = self::run(&format!(
            "b0 pr 0 v=sdt(6.2831853*3meg)\ng1 0 vc cur={{10u*{pump}}}\nr1 vc z {ohms}\nc1 z 0 7n\nc2 vc 0 0.35n\n\
             b1 ph 0 v=sdt(6.2831853*6meg*v(vc))\n.op\n.tran 0.1u 20u"
        ));
        for plot in &run.plots {
            assert!(plot.signal("vc").unwrap().iter().all(|v| (v - 0.5).abs() < 1e-6), "{ohms}: {:?}", ends(plot, "vc"));
        }
    }
    // And with one that it contradicts, by the name of the node.
    let said = refused(&format!("{}\n.op", free.replace("*v(vc))", "*v(vc),0)")));
    assert!(said.contains("cannot hold v(b1#idt1), an integral over time, at 0 V: nothing decides about v("), "{said}");
}

/// Behind a charge pump a start of its own leaves the pumped node open. That is said by name, and of
/// several integrals it is the one that does it.
#[test]
fn a_start_behind_a_pump_is_refused_by_name() {
    let words = |integral: &str, at: f64, node: &str| {
        format!(
            "cannot hold v({integral}), an integral over time, at {at} V: nothing decides about v({node}) then. A transient \
             analysis can start with uic, or with that node in .ic as well. Without a start of its own the integral is where \
             its loop rests"
        )
    };
    let phase = |start: &str| format!("{STEP}\n{PUMP}\nb1 ph 0 v=idt(6.2831853*50meg*v(vc){start})");
    let given = phase(",0");
    for analysis in [".op", ".tran 0.05u 60u", ".ac lin 1 10k 10k", ".dc vref 1 2 1"] {
        let said = refused(&format!("{given}\n{analysis}"));
        assert!(said.ends_with(&words("b1#idt1", 0.0, "vc")), "{analysis}: {said}");
    }
    let said = refused(&format!("{}\n.ic v(b1#idt1)=19.99\n.tran 0.05u 60u", phase("")));
    assert!(said.ends_with(&words("b1#idt1", 19.99, "vc")), "{said}");
    // An oscillator, a loop with a start and one without are before it, and none of them is to blame.
    let before = "b7 7 0 v=idt(1meg,0)\nb8 8 0 v=idt(1meg*(1-v(8)),0)\nb9 9 0 v=idt(1meg*(1-v(9)))";
    let said = refused(&format!("{before}\n{given}\n.op"));
    assert!(said.ends_with(&words("b1#idt1", 0.0, "vc")), "{said}");
    // Two pumps: the first one is named, with its own node.
    let second = "b10 0 vc2 i=100u*limit(1-v(p2),-1,1)\nc10 vc2 0 5p\nb11 p2 0 v=idt(1meg*v(vc2),0)";
    for (deck, integral, node) in [(format!("{given}\n{second}"), "b1#idt1", "vc"), (format!("{second}\n{given}"), "b11#idt1", "vc2")] {
        let said = refused(&format!("{before}\n{deck}\n.op"));
        assert!(said.ends_with(&words(integral, 0.0, node)), "{said}");
    }
    // One of them without a start: the other one is named, and its node.
    let said = refused(&format!("{}\n{second}\n.op", phase("")));
    assert!(said.ends_with(&words("b11#idt1", 0.0, "vc2")), "{said}");
    // With the node in .ic as well the analysis starts from half way.
    let run = run(&format!("{}\n.ic v(b1#idt1)=10 v(vc)=0\n.tran 0.05u 9u", phase("")));
    let (first, last) = ends(&run.plots[0], "ph");
    assert!((first - 10.0).abs() < 1e-6 && (last - 20.0).abs() < 0.1, "{first} {last}");
}
