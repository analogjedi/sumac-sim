/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What a source delivers, at every recorded moment and between them, where the answer is
//! known in closed form. The trapezoidal rule alone finds good charges and rates that carry
//! the error of every step into the next one: see `sumac-engine/src/tran/drawn.rs`.

use sumac::{Design, LoadOptions, Mark, Plot, Run};
use std::path::Path;

fn try_run(deck: &str) -> Run {
    let run = Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    run
}
fn run(deck: &str) -> Plot {
    try_run(deck).plots.into_iter().next().unwrap()
}

/// `(time, value, what the row is)` of a signal: the lines between them hold what has flowed.
fn rows(p: &Plot, name: &str) -> Vec<(f64, f64, Mark)> {
    let (t, y) = (p.signal("time").unwrap(), p.signal(name).unwrap());
    (0..t.len()).map(|k| (t[k], y[k], p.marks[k])).collect()
}
/// `(time, value)` at the moments at which the circuit was solved: what the signal was then.
fn points(p: &Plot, name: &str) -> Vec<(f64, f64)> {
    rows(p, name).into_iter().filter(|r| r.2 == Mark::Point).map(|r| (r.0, r.1)).collect()
}

/// The area under the lines from row to row.
fn charge(rows: &[(f64, f64, Mark)], from: f64, to: f64) -> f64 {
    let within: Vec<_> = rows.iter().filter(|p| p.0 >= from && p.0 <= to).collect();
    within.windows(2).map(|w| 0.5 * (w[0].1 + w[1].1) * (w[1].0 - w[0].0)).sum()
}

const EDGE: f64 = 1e-9;
const SLOPE: f64 = 1.8 / EDGE;
const DIRECT: f64 = 1e-15;
const BRANCHES: [(f64, f64); 3] = [(10.0, 4e-15), (1e3, 10e-15), (100.0, 3e-15)];
/// Where the slope of the pulse changes, and by how much.
const CORNERS: [(f64, f64); 4] = [(20e-9, SLOPE), (21e-9, -SLOPE), (221e-9, -SLOPE), (222e-9, SLOPE)];

/// The source that drives the gate, and the same as an expression.
const SOURCE: &str = "v1 a 0 pulse(0 1.8 20n 1n 1n 200n 500n)";
const EXPRESSION: &str = "v2 in 0 pulse(0 1.8 20n 1n 1n 200n 500n)\nb1 a 0 v=v(in)";

/// A pulse into the gate of a transistor as the simplest model has it: a capacitance across the
/// source and three behind resistances, with time constants of 0.04 fs, 0.3 ps and 10 ps.
fn gate(reltol: f64, source: &str) -> Vec<(f64, f64, Mark)> {
    let mut deck = format!("gate\n{source}\nc0 a 0 {DIRECT}\n");
    for (k, (r, c)) in BRANCHES.iter().enumerate() {
        deck += &format!("r{k} a b{k} {r}\nc{k}x b{k} 0 {c}\n");
    }
    let into = if source == SOURCE { "i(v1)" } else { "i(b1)" };
    rows(&run(&format!("{deck}.options reltol={reltol}\n.tran 2n 400n\n.end\n")), into)
}
fn into_the_gate(t: f64) -> f64 {
    let step = |s: f64| DIRECT + BRANCHES.iter().map(|(r, c)| -c * (-s / (r * c)).exp_m1()).sum::<f64>();
    CORNERS.iter().filter(|c| t > c.0 * (1.0 + 1e-13)).map(|c| -c.1 * step(t - c.0)).sum()
}

#[test]
fn every_current_belongs_to_its_moment() {
    let all = SLOPE * (DIRECT + BRANCHES.iter().map(|b| b.1).sum::<f64>());
    // Behind an expression, an iteration ends when what is left over is small enough.
    for (source, most) in [(SOURCE, 1.0), (EXPRESSION, 3.0)] {
        for reltol in [1e-4, 1e-5, 1e-6] {
            for (t, i, _) in gate(reltol, source).into_iter().filter(|r| r.2 == Mark::Point) {
                let off = (i - into_the_gate(t)).abs() / (reltol * all);
                assert!(off < most, "{source}, reltol {reltol}: {i:e} A at {t:e} s, {off} tolerances off");
            }
        }
    }
}

/// The second row of a corner has what flows just after it. A first step of the whole edge does not
/// ask for more than what is there after a thousandth of it.
#[test]
fn both_sides_of_a_corner_are_recorded() {
    for reltol in [1e-3, 1e-4, 1e-5, 1e-6] {
        let rows = gate(reltol, SOURCE);
        for (corner, slope) in CORNERS {
            let k = rows.iter().position(|p| p.2 == Mark::After && (p.0 - corner).abs() < 1e-13 * corner);
            let k = k.unwrap_or_else(|| panic!("reltol {reltol}: no second row at {corner:e} s"));
            let jump = -(rows[k].1 - rows[k - 1].1) / slope;
            let soon = if reltol > 1e-4 { 1e-3 * EDGE } else { 0.0 };
            let most = DIRECT + BRANCHES.iter().map(|(r, c)| -c * (-soon / (r * c)).exp_m1()).sum::<f64>();
            assert!(jump > 0.99 * DIRECT && jump < 1.01 * most, "reltol {reltol}: {jump:e} F at {corner:e} s, not {DIRECT:e} to {most:e} F");
        }
    }
}

/// However few rows an edge has, the lines between them hold what the source has delivered.
#[test]
fn the_lines_hold_the_charge_of_an_edge() {
    let all = 1.8 * (DIRECT + BRANCHES.iter().map(|b| b.1).sum::<f64>());
    for reltol in [1e-2, 1e-3, 1e-4, 1e-5] {
        let rows = gate(reltol, SOURCE);
        for (from, to, right) in [(19e-9, 220e-9, -all), (220e-9, 400e-9, all)] {
            let off = (charge(&rows, from, to) / right - 1.0).abs();
            assert!(off < 3.0 * reltol, "reltol {reltol}: off by {} reltol", off / reltol);
        }
    }
}

/// 1 uH and 1 nF, which ring with 5.03 MHz and lose nothing.
#[test]
fn a_ring_without_a_loss_goes_on() {
    let (l, c, periods) = (1e-6f64, 1e-9f64, 200.0);
    let w = 1.0 / (l * c).sqrt();
    let stop = periods * std::f64::consts::TAU / w;
    let p = run(&format!("tank\nl1 a 0 {l}\nc1 a 0 {c} ic=1\n.options reltol=1e-4\n.tran 10n {stop} uic\n.end\n"));
    let (v, i) = (points(&p, "v(a)"), points(&p, "i(l1)"));
    let (last, now) = (v.last().unwrap(), i.last().unwrap());
    let size = last.1.hypot(now.1 * (l / c).sqrt());
    assert!((size - 1.0).abs() < 1e-3, "{size} V are left of 1 V");
    // The current of the coil is 0 at the end, too. What is left of it is the error of the phase.
    let phase = (now.1 * (l / c).sqrt() / size).asin();
    assert!(phase.abs() < 1e-3 * periods, "ahead by {phase} rad");
}

/// A current that grows by 1 A/s charges 1 nF. At 400 V a steep diode opens, and a source takes
/// what comes: never more than that, and nothing ever flows out of it.
#[test]
fn a_clamp_takes_what_comes() {
    let stop = (8.0 * 1e-9 * 400.0f64).sqrt();
    for reltol in [1e-2, 1e-3, 1e-4, 1e-5] {
        let p = run(&format!(
            "clamp\ni1 0 a pwl(0 0 1 1)\nc1 a 0 1n\nr1 a 0 100meg\nd1 a b dm\n.model dm d is=1e-9 n=0.01\n\
             v1 b 0 400\n.options reltol={reltol}\n.tran {} {stop}\n.end\n",
            0.005 * stop
        ));
        for (t, i, _) in rows(&p, "i(v1)") {
            let off = (-i).max(i - t) / (reltol * stop);
            assert!(off < 1.0, "reltol {reltol}: {i:e} A at {t:e} s, {off} tolerances off");
        }
    }
}

/// 9 V charge 8.7 nF through a steep diode, from nothing. What flows is as large as the time is
/// short, `C n Vt / t`, and the largest it has ever been is no measure of what flows later.
#[test]
fn the_rush_at_the_start_hides_nothing() {
    let (is, c) = (8.4e-13, 8.7e-9);
    let settles = c * 0.1 * 0.025865 / is;
    for (reltol, most) in [(1e-3, 0.2), (1e-4, 0.05), (1e-5, 0.01)] {
        let p = run(&format!(
            "start\nv1 a 0 9\nd1 a b dm\n.model dm d is={is} n=0.1\nc1 b 0 {c}\n\
             .options reltol={reltol}\n.tran 19u 10m uic\n.end\n"
        ));
        for (t, i) in points(&p, "i(v1)").into_iter().filter(|p| p.0 > 1e-9) {
            let known = -is / (t / settles).exp_m1();
            let off = (i / known - 1.0).abs();
            assert!(off < most, "reltol {reltol}: {i:e} A at {t:e} s for {known:e} A");
        }
    }
}

/// 1 nF below 0.5 V and 2 nF above, straight across a sine through 0.5 V: the current jumps to
/// twice its value at a moment that nothing announces, and also where the run begins.
#[test]
fn a_capacitance_that_doubles_is_seen_by_its_source() {
    let w = std::f64::consts::TAU * 97e3;
    for reltol in [1e-2, 1e-3, 1e-4] {
        let p = run(&format!(
            "swing\nv1 a 0 sin(0.5 0.4 97k)\nb1 a 0 i=ddt(1n*v(a)+1n*max(v(a)-0.5,0))\n\
             .options reltol={reltol}\n.tran 0.2u 30u\n.end\n"
        ));
        let rows = rows(&p, "i(v1)");
        let size = 2e-9 * 0.4 * w;
        for &(t, i, mark) in rows.iter().skip(1).filter(|r| r.2 != Mark::Within) {
            let slope = 0.4 * w * (w * t).cos();
            // At the moment itself either side is right, and all between them.
            let near = (w * t).sin().abs() < 2.0 * reltol;
            let (low, high) = if near || mark == Mark::After { (1e-9, 2e-9) } else if (w * t).sin() > 0.0 { (2e-9, 2e-9) } else { (1e-9, 1e-9) };
            let (a, b) = (-low * slope, -high * slope);
            let off = (i - a.max(b)).max(a.min(b) - i) / (reltol * size);
            assert!(off < 3.0, "reltol {reltol}: {i:e} A at {t:e} s, {off} tolerances off");
        }
        let v = 0.5 + 0.4 * (w * 30e-6).sin();
        let right = -(1e-9 * (v - 0.5) + 1e-9 * (v - 0.5).max(0.0));
        let off = (charge(&rows, 0.0, 30e-6) - right).abs() / (reltol * 0.8e-9);
        assert!(off < 20.0, "reltol {reltol}: the charge is {off} tolerances off");
    }
}

/// Between 0.1 V and a diode that begins to conduct, a source and 1 pF of its own. Steps of a
/// few femtoseconds are too short for the rounding of 10 pF at 5 V to be nothing.
#[test]
fn rounding_is_not_taken_for_a_current() {
    for reltol in [1e-3, 1e-4] {
        let p = run(&format!(
            "edge\nv1 a 0 pulse(0 5 1n 10p 10p 5n 20n)\nr1 a b 1\nd1 b c dm\n.model dm d is=1e-14 n=0.1 cjo=10p\nc1 c 0 10p\nr2 c 0 1k\n\
             .options reltol={reltol}\n.tran 0.1n 12n\n.end\n"
        ));
        let rows = rows(&p, "i(v1)");
        assert!(rows.len() > 50 && rows.len() < 20000, "{} rows", rows.len());
    }
}

/// 320 V across 40 uF and a wave of 57 uV on the other side. The charge is known to 1e-17 C, and
/// in a step of 0.1 fs that is 0.1 A of the 2.4 A that flow. Once the steps were so short, this
/// kept them short.
#[test]
fn rounding_does_not_keep_the_steps_short() {
    let (c, height, middle, width) = (4e-5, 5.7e-5, 2.4e-8, 4.8e-10);
    let most = 0.5 * c * height / width;
    for (reltol, steps) in [(1e-4, 600), (1e-5, 1200), (1e-6, 2400)] {
        let p = run(&format!(
            "wave\nv1 a 0 320\nc1 a b {c}\nb1 b 0 v = {height}*(0.5 + 0.5*tanh((time - {middle})/{width}))\n\
             .options reltol={reltol}\n.tran 6.1n 61n\n.end\n"
        ));
        let points = points(&p, "i(v1)");
        assert!(points.len() < steps, "reltol {reltol}: {} points", points.len());
        for (t, i) in points {
            let off = (i - most / ((t - middle) / width).cosh().powi(2)).abs() / (reltol * most);
            assert!(off < 3.0, "reltol {reltol}: {i:e} A at {t:e} s, {off} tolerances off");
        }
    }
}

/// A sine at 1 V through a switch into 1 pF. The current is 3 uA, and from one number to the next
/// are 2e-16 V there: 0.2 nA in 1 uOhm. No solution balances better than that. Once such a state
/// was not taken for one, so the step was not drawn: the current was up to 290 tolerances off, in
/// up to 4048 points.
#[test]
fn a_current_that_no_voltage_tells_is_right() {
    let (c, omega) = (1e-12, 2.0 * std::f64::consts::PI * 1e6);
    let peak = 0.5 * c * omega;
    for (ohm, reltol) in [(1e-5, 1e-4), (1e-5, 1e-5), (1e-6, 1e-4), (1e-6, 1e-5)] {
        let p = run(&format!(
            "switch\nv1 a 0 sin(1 0.5 1meg)\nvc on 0 1\ns1 a b on 0 sw\nc1 b 0 {c}\n.model sw sw(vt=0.5 vh=0.1 ron={ohm} roff=1g)\n\
             .options reltol={reltol}\n.tran 20n 3u\n.end\n"
        ));
        let points = points(&p, "i(v1)");
        assert!(points.len() < 700, "{ohm:e} Ohm, reltol {reltol}: {} points", points.len());
        let most = 1.0 + f64::EPSILON / ohm / (reltol * peak);
        // The first step is one of two stages.
        for (t, i) in points.into_iter().filter(|p| p.0 > 0.1e-6) {
            let off = (i + peak * (omega * t).cos()).abs() / (reltol * peak);
            assert!(off < most, "{ohm:e} Ohm, reltol {reltol}: {i:e} A at {t:e} s, {off} tolerances off");
        }
    }
}

/// Two switches of 10 uOhm, the second closed by what the first lets through. When both
/// capacitors are full the source has nothing to deliver. Once the first step after the jump was
/// not drawn, for the same reason, and what was left of its current refused the longer steps, 1679
/// of them in 1 us. Some such chains of 1 to 30 nOhm behind an ammeter had no end.
#[test]
fn nothing_is_left_of_a_jump_through_a_small_resistance() {
    let p = run("chain\nv1 s 0 1\nvc c 0 pwl(0 0 1u 1)\ns1 s a c 0 sw\nc1 a 0 1p\nr1 a 0 1t\ns2 s b a 0 sw\nc2 b 0 2p\nr2 b 0 1t\n\
                 .model sw sw(vt=0.5 vh=0 ron=10u roff=1g)\n.tran 2n 1u\n.end\n");
    let points = points(&p, "v(b)");
    assert!(points.len() < 600, "{} points", points.len());
    assert!((points.last().unwrap().1 - 1.0).abs() < 1e-9);
}

/// A latch in the moment of decision, made linear: a difference of 1 nV between two nodes that
/// grows with 10 ns and is far below every tolerance at first. The error of a step says nothing
/// about it, and only the longest step that the deck allows would limit the steps. Those of one
/// time constant and more are wrong by up to 40 % of the time that the latch takes.
#[test]
fn what_is_too_small_to_be_seen_is_followed_while_it_grows() {
    let (first, tau) = (1e-9, 10e-9);
    let stop = tau * ((0.1f64 / first).ln() + 3.0);
    for longest in [5e-9, 12e-9, 19e-9, 100e-9] {
        for reltol in [1e-3, 1e-4, 1e-5] {
            let p = run(&format!(
                "decision\nvc c 0 3\nra c a 10k\nrb c b 10k\ng1 a 0 b 0 0.2m\ng2 b 0 a 0 0.2m\nca a 0 1p\ncb b 0 1p\n\
                 .ic v(a)={:.16} v(b)={:.16}\n.options reltol={reltol}\n.tran 10n {stop} 0 {longest} uic\n.end\n",
                1.0 + 0.5 * first,
                1.0 - 0.5 * first
            ));
            let (a, b) = (points(&p, "v(a)"), points(&p, "v(b)"));
            let grown = a.last().unwrap().1 - b.last().unwrap().1;
            let off = (tau * (grown / first).ln() / stop - 1.0) / reltol;
            assert!(off.abs() < 5.0, "reltol {reltol}, steps up to {longest:e} s: the time is {off} tolerances off");
            assert!(a.len() < 300, "reltol {reltol}, steps up to {longest:e} s: {} points", a.len());
        }
    }
}

/// The same with a latch that a clock wakes and that comes to rest: 1 mS and 10 fF, 11 ps, and a
/// push of 0.05 fA. The two sides mirror each other, so one equation tells when they are 0.5 V
/// apart: 315 ps after the clock.
#[test]
fn a_latch_decides_when_its_equation_says() {
    let (gain, limit, r, c, push) = (1e-3, 0.1, 1e4, 1e-14, 5e-17);
    let clock = |t: f64| ((t - 1e-9) / 10e-12).clamp(0.0, 1.0);
    let slope = |t: f64, x: f64| (gain * limit * clock(t) * (x / limit).tanh() - x / r + push) / c;
    let (mut t, mut x, h) = (1e-9, push * r, 1e-14);
    while x < 0.25 {
        let a = slope(t, x);
        let b = slope(t + 0.5 * h, x + 0.5 * h * a);
        let c = slope(t + 0.5 * h, x + 0.5 * h * b);
        let d = slope(t + h, x + h * c);
        (t, x) = (t + h, x + h / 6.0 * (a + 2.0 * b + 2.0 * c + d));
    }
    for print in ["11p", "20p", "100p"] {
        let p = run(&format!(
            "latch\nvclk clk 0 pulse(0 1 1n 10p 10p 1 2)\nb1 p 0 i=tanh(v(n)/{limit})*v(clk)*{0}\nb2 n 0 i=tanh(v(p)/{limit})*v(clk)*{0}\n\
             r1 p 0 {r}\nr2 n 0 {r}\nc1 p 0 {c}\nc2 n 0 {c}\ni1 0 p {push}\ni2 n 0 {push}\n.tran {print} 3n\n.end\n",
            gain * limit
        ));
        let (high, low) = (points(&p, "v(p)"), points(&p, "v(n)"));
        let apart: Vec<f64> = high.iter().zip(&low).map(|(p, n)| 0.5 * (p.1 - n.1)).collect();
        let k = apart.iter().position(|&x| x >= 0.25).expect("it falls to the side that is pushed");
        let part = (0.25 / apart[k - 1]).ln() / (apart[k] / apart[k - 1]).ln();
        let decided = high[k - 1].0 + part * (high[k].0 - high[k - 1].0);
        assert!((decided - t).abs() < 1e-12, "print step {print}: {:e} s after the clock and not {:e} s", decided - 1e-9, t - 1e-9);
    }
}

/// 1 V charges 1 nF, half of which comes and goes with 1 MHz. The slopes of such a charge are not
/// only those of the voltages, so no step is drawn, and what the trapezoidal rule says is said.
#[test]
fn a_charge_that_contains_the_time_is_not_drawn() {
    let w = std::f64::consts::TAU * 1e6;
    let c = |t: f64| 1e-9 * (1.0 + 0.5 * (w * t).sin());
    for (r, most) in [(1e3, 12.0), (1.0, 1.5)] {
        for reltol in [1e-3, 1e-4] {
            let run = try_run(&format!(
                "pump\nv1 in 0 1\nr1 in a {r}\nc1 a 0 q=1n*(1+0.5*sin({w}*time))*v(a)\n.options reltol={reltol}\n.tran 0.1u 6u\n.end\n"
            ));
            let work = run.stats.analyses[0].work;
            assert_eq!(work.drawn, 0, "{r} ohm, reltol {reltol}");
            assert!(work.accepted < 300, "{r} ohm, reltol {reltol}: {} steps", work.accepted);
            // The charge by itself: what is missing at the capacitance flows through the resistance.
            let slope = |t: f64, q: f64| (1.0 - q / c(t)) / r;
            let (mut t, mut q) = (0.0, c(0.0));
            let mut worst = 0.0f64;
            for (at, v) in points(&run.plots[0], "v(a)") {
                let n = ((at - t) / (0.1 * r * 1e-9).min(1e-9)).ceil().max(1.0);
                let h = (at - t) / n;
                for _ in 0..n as usize {
                    let k1 = slope(t, q);
                    let k2 = slope(t + 0.5 * h, q + 0.5 * h * k1);
                    let k3 = slope(t + 0.5 * h, q + 0.5 * h * k2);
                    let k4 = slope(t + h, q + h * k3);
                    (t, q) = (t + h, q + h / 6.0 * (k1 + 2.0 * k2 + 2.0 * k3 + k4));
                }
                worst = worst.max((v - q / c(t)).abs() / reltol);
            }
            assert!(worst < most, "{r} ohm, reltol {reltol}: {worst} tolerances off");
        }
    }
}

/// The first steps after a start are so short that the last digits of a charge are more current than
/// `abstol`. That is no error that a shorter step would mend, and yet such runs went on in steps of
/// 1e-23 s. The charges are worse than they look: a transistor finds that of one terminal from those
/// of the others, a junction at 0 V has the difference of two numbers close to 1, a source that
/// begins with 1 V less 1 V knows it to the last digit of 1 V, and the rates of the steps before are
/// as rough as those were short.
#[test]
fn the_last_digits_of_a_charge_keep_no_step_short() {
    let transistors = |w: u32| {
        format!(
            ".model n nmos level=14 version=4.5 tnoimod=1 toxe=8e-09 vth0=0.6 rsh=7 voffcv=0.1 k1=0.6 noff=2 dlc=2e-8 vfb=-0.9
+ cjs=0 cjd=0 cjsws=0 cjswd=0 cjswgs=0 cjswgd=0
v0 d 0 sin(1.65 1.65 1e9 0 0 90)
v1 g 0 sin(1.65 1.65 1e9 0 0 -90)
v3 b 0 sin(-0.25 0.25 1e9 0 0 90)
va0 d d0 0
vb0 b b0 0
m0 d0 g 0 b0 n w=20.14u l=0.533u nrd=0.05 nrs=0.05
va1 d d1 0
vg1 g g1 0
vs1 0 s1 0
m1 d1 g1 s1 b n w={w}u l=0.289u"
        )
    };
    // Resistors on a chip, each with half of what lies below it at both ends.
    let resistor = |below: &str| {
        format!(
            "v1 a 0 sin(1 1 1e9 0 0 -90)
va a b 0
vc c 0 0
r1 b m 3
b1 m n v=i(b1)*20
r2 n c 3
{below}
.model d d(is=1e-15 cjo=1e-3 m=0.3 vj=0.7)"
        )
    };
    let junctions = resistor("d1 0 b d 7.5e-9\nd2 0 c d 7.5e-9");
    let oxide = resistor("c1 b 0 0.4p\nc2 c 0 0.4p");
    // Here only the rates of the steps before are rough, ...
    let rates = ".model n nmos level=14 version=4.5 toxe=3e-09 vth0=0.4 rsh=7 cgso=0 cgdo=0 cf=0 cjs=0 cjd=0 cjsws=0 cjswd=0 cjswgs=0 cjswgd=0 noff=2 u0=0.04
v0 r0 0 sin(1.65 1.65 1e9 0 0 90)
v1 r1 0 sin(1.65 1.65 1e9 0 0 -90)
v2 r2 0 0
v3 r3 0 sin(-0.25 0.25 1e9 0 0 90)
va0_0 r0 n0_0 0
va0_2 r2 n0_2 0
va0_3 r3 n0_3 0
m0 n0_0 r1 n0_2 n0_3 n w=5.6u l=0.38u ad=1.8p as=1.8p pd=20u ps=20u
va1_0 r0 n1_0 0
m1 n1_0 r1 r2 r3 n w=11.93u l=0.297u ad=1.8p as=1.8p pd=20u ps=20u
va2_0 r0 n2_0 0
m2 n2_0 r1 r2 r3 n w=32.73u l=0.503u nrd=0.05 nrs=0.05 ad=1.8p as=1.8p pd=20u ps=20u";
    // ... and here only what one terminal has from the others.
    let others = ".model n nmos level=14 version=4.5 toxe=8e-09 vth0=0.8 rsh=7 voffcv=0.1 cgsl=1e-10 k1=0.6
v0 r0 0 sin(1.65 1.65 1e9 0 0 90)
v1 r1 0 sin(1.65 1.65 1e9 0 0 -90)
v2 r2 0 0
v3 r3 0 sin(-0.25 0.25 1e9 0 0 90)
va0_0 r0 n0_0 0
va0_1 r1 n0_1 0
va0_2 r2 n0_2 0
m0 n0_0 n0_1 n0_2 r3 n w=32.04u l=0.413u nrd=0.018 nrs=0.018";
    for circuit in [transistors(1), transistors(3), transistors(10), junctions, oxide, others.into()] {
        for reltol in [1e-4, 1e-5] {
            let options = format!(".options reltol={reltol} abstol=1e-13 vntol=1e-8");
            let run = try_run(&format!("ideal sources\n{options}\n{circuit}\n.tran 0.25p 4p 0 0.25p\n.end\n"));
            let work = run.stats.analyses[0].work;
            assert!(work.accepted < 200, "reltol {reltol}: {} steps for\n{circuit}", work.accepted);
        }
    }
    let run = try_run(&format!("ideal sources\n.options reltol=1e-4 abstol=1e-14 vntol=1e-8\n{rates}\n.tran 0.25p 20p 0 0.25p\n.end\n"));
    assert!(run.stats.analyses[0].work.accepted < 200, "{:?}", run.stats.analyses[0].work);
}

/// A ring of three stages at this `reltol`: evaluations with derivatives per step.
fn evaluations_per_step(reltol: f64) -> f64 {
    let inverter = |k: usize, from: &str, to: &str| {
        format!("mn{k} {to} {from} 0 0 n w=2u l=0.2u\nmp{k} {to} {from} s s p w=5u l=0.2u\nc{k} {to} 0 20f\n")
    };
    let model = "level=14 version=4.5 tnoimod=1";
    let run = try_run(&format!(
        "ring\n.model n nmos {model} vth0=0.45\n.model p pmos {model} vth0=-0.45\nvdd s 0 1.8\n{}{}{}.ic v(a)=0\n.options reltol={reltol}\n.tran 1n 3n\n.end\n",
        inverter(1, "a", "b"),
        inverter(2, "b", "c"),
        inverter(3, "c", "a")
    ));
    let work = run.stats.analyses[0].work;
    assert!(work.accepted > 150, "{} steps", work.accepted);
    work.evaluations as f64 / work.accepted as f64
}

/// Where the devices of a ring have hardly moved since their derivatives were taken, values are
/// enough to find the end of a step. With new derivatives after every larger correction it took
/// two evaluations of that kind a step.
#[test]
fn derivatives_serve_while_the_devices_stay_close() {
    let each = evaluations_per_step(1e-4);
    assert!(each < 1.7, "{each} evaluations with derivatives a step");
}

/// They are tried further out than they are sure to hold: whether they do shows at the point
/// they lead to. With new ones beyond an eighth of a bend length it took 2.25 evaluations of that
/// kind a step.
#[test]
fn derivatives_are_tried_before_new_ones_are_taken() {
    let each = evaluations_per_step(1e-3);
    assert!(each < 1.8, "{each} evaluations with derivatives a step");
}

/// A damped tank with a diode as clamp, driven by a pulse of 100 kHz: between the edges nothing but the
/// longest step holds its steps, and no device moves. There the derivatives of the step before draw
/// the next one. With new ones for each step it takes 1.02 evaluations with derivatives and 1.79
/// factorizations a step.
#[test]
fn a_quiet_circuit_keeps_its_derivatives() {
    // With new derivatives for each step it takes as many.
    const STEPS: u64 = 10_741;
    let run = try_run(
        "seven parts: a pulse into a damped tank with a clamp
v1 in 0 pulse(0 5 0 10n 10n 5u 10u)
r1 in a 50
l1 a b 10u
c1 b 0 1n
r2 b 0 2k
d1 0 b dx
c2 a 0 10p
.model dx d(is=1e-12 n=1.2 rs=0.05 cjo=20p)
.tran 20n 200u
.end
",
    );
    let work = run.stats.analyses[0].work;
    let each = |count: u64| count as f64 / work.accepted as f64;
    assert!(work.accepted.abs_diff(STEPS) <= STEPS / 100, "{work:?}");
    assert!(each(work.evaluations) < 0.6 && each(work.factorizations) < 1.4, "{work:?}");
}

/// Between the edges of its clock a charge pump draws microamperes through diodes with a large storage
/// time, and amperes in the edges. A tolerance of the latter hides any error of the former. With the
/// capacitances of the step before, a few hundredths of a bend length away, every second step had a
/// current that was 4 % too small. How far a point is from the line between its neighbours shows it.
#[test]
fn kept_derivatives_do_not_shake_a_small_current() {
    let p = run("pump
vdd d 0 2.364
vck k 0 pulse(0 2.364 5.2959e-08 1.478e-12 1.478e-12 5.29578e-08 1.05919e-07)
vn kn 0 pulse(2.364 0 5.2959e-08 1.478e-12 1.478e-12 5.29578e-08 1.05919e-07)
.model dm d(is=6.18e-16 n=2 tt=5.56e-08)
d0 d x0 dm
c0 k x0 2.035e-12
d1 x0 x1 dm
c1 kn x1 2.035e-12
do x1 out dm
co out 0 5.341e-12
ro out 0 6.826e+06
.tran 2.11837e-09 1.27102e-06
.end
");
    for name in ["i(vdd)", "i(vck)"] {
        // Well within the half period that begins at 318 ns.
        let near: Vec<_> = points(&p, name).into_iter().filter(|p| p.0 > 3.2e-7 && p.0 < 3.6e-7).collect();
        let off = |w: &[(f64, f64)]| {
            let part = (w[1].0 - w[0].0) / (w[2].0 - w[0].0);
            (w[1].1 / (w[0].1 + part * (w[2].1 - w[0].1)) - 1.0).abs()
        };
        let worst = near.windows(3).map(off).fold(0.0, f64::max);
        assert!(near.len() > 15 && worst < 1e-3, "{name}: {worst} off the line, {} points", near.len());
    }
}

/// The largest error of a current between the edges of a clock, in units of what it may be: 20 `reltol`
/// of 1 mA and a quarter of the current itself. The circuit is a voltage doubler as in the family
/// `pump` of tests/families: a clock of 5 V and 100 kHz behind 1 nF, a diode from 5 V to `top` and one
/// from there to `out`, where `c2` hangs. While a diode takes the charge of an edge from one capacitor
/// to another nothing else moves, so `C dv/dt = -Is (exp(v / Vt) - 1)` has a closed form.
fn doubler_is_off_by(c2: f64, edge: f64, step: &str) -> f64 {
    const C1: f64 = 1e-9;
    const IS: f64 = 1e-9;
    const HALF: f64 = 5e-6;
    let (reltol, vt) = (1e-3, 8.617333262e-5 * 300.15);
    let run = try_run(&format!(
        "doubler\nvdd vdd 0 5\nvm ck clk 0\nc1 clk top 1n\nd1 vdd top di\nd2 top out di\nc2 out 0 {c2}\n.model di d(is=1e-9)\n\
         vck ck 0 pulse(0 5 5u {edge} {edge} {} 10u)\n.temp 27\n.options reltol={reltol}\n.tran {step} 85u\n.end\n",
        HALF - edge
    ));
    // What is left of `v` across a diode that has discharged `c` for `s` seconds.
    let left = |v: f64, c: f64, s: f64| -vt * (1.0 - (1.0 - (-v / vt).exp()) * (-IS * s / (c * vt)).exp()).ln();
    // Both nodes `s` seconds after an edge, from what they were before it.
    let after = |(top, out): (f64, f64), high: bool, s: f64| {
        if !high {
            return (5.0 - left(10.0 - top, C1, s), out);
        }
        let v = left(top + 5.0 - out, C1 * c2 / (C1 + c2), s);
        let new = (c2 * out + C1 * (top + 5.0 - v)) / (C1 + c2);
        (new + v, new)
    };
    let mut before = vec![(5.0, 5.0)];
    for k in 1..17 {
        before.push(after(before[k - 1], k % 2 == 1, HALF));
    }
    let p = &run.plots[0];
    let signal = |name: &str| p.signal(name).unwrap();
    let (t, supply, clock) = (signal("time"), signal("i(vdd)"), signal("i(vm)"));
    let mut off = 0.0f64;
    for row in 0..t.len() {
        let k = ((t[row] / HALF) as usize).min(16);
        let since = t[row] - k as f64 * HALF;
        if k == 0 || since < 0.1e-6 {
            continue;
        }
        let high = k % 2 == 1;
        let (top, out) = after(before[k - 1], high, since - edge);
        let i = IS * ((if high { top - out } else { 5.0 - top }) / vt).exp_m1();
        let (by_supply, by_clock) = if high { (0.0, i) } else { (-i, -i) };
        let worst = (supply[row] - by_supply).abs().max((clock[row] - by_clock).abs());
        off = off.max(worst / (20.0 * reltol * C1 * 5.0 / HALF + 0.25 * i));
    }
    off
}

/// A drawing is made with the derivatives at hand, and no test of the point asks whether they were
/// good enough for it. A single doubler says little: any change of the engine deals anew where its
/// steps end. Of these 180, 18 were off with derivatives that serve up to an eighth of a bend length,
/// 26 with a half and 5 with a half but for first steps and far moves.
#[test]
fn doublers_hold_their_currents_between_the_edges() {
    let (mut wrong, mut sum) = (0, 0.0);
    for k in 0..30 {
        for edge in [3e-9, 10e-9, 50e-9] {
            for step in ["0.1u", "1u"] {
                let off = doubler_is_off_by((50 + 4 * k) as f64 * 1e-11, edge, step);
                wrong += usize::from(off > 1.0);
                sum += off;
            }
        }
    }
    println!("{wrong} of 180, {:.3} in the mean", sum / 180.0);
    assert!(wrong <= 10 && sum / 180.0 < 0.5, "{wrong} of 180 are off by too much, {:.3} of what they may be in the mean", sum / 180.0);
}
