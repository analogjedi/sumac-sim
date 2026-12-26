/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Devices far steeper than a silicon junction, and things that jump. A Newton
//! correction on an exponential is about one e-fold however wrong the current
//! still is, so a small one proves nothing here. The wrong answers these circuits
//! have had were not small: -308 V in a circuit with 5 V, without a message.
//!
//! `tests/families` runs many more circuits of these kinds and compares with
//! ngspice.

use sumac::{Design, LoadOptions, Plot};
use std::path::Path;

fn run(deck: &str, reltol: f64) -> Result<Plot, String> {
    let deck = deck.replace(".end\n", &format!(".options reltol={reltol}\n.end\n"));
    let run = Design::parse(&deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    match run.error() {
        Some(e) => Err(e.to_string()),
        None => Ok(run.plots.into_iter().next().unwrap()),
    }
}

fn range(p: &Plot, name: &str) -> (f64, f64) {
    let y = p.signal(name).unwrap();
    (y.iter().copied().fold(f64::MAX, f64::min), y.iter().copied().fold(f64::MIN, f64::max))
}

/// A ramp of current charges 1 nF up to a clamp on a rail. `volts` is the voltage
/// that multiplies the current of the clamp by e.
fn ramp_into(clamp: &str, volts: f64, rail: f64, reltol: f64) {
    let end = 2.0 * (2.0 * 1e-9 * rail).sqrt();
    let deck = format!(
        "clamp\nI1 0 x pwl(0 0 {end:e} {end:e})\nC1 x 0 1n\nR1 x 0 100meg\n{clamp}\nVr r 0 {rail}\n.tran {:e} {end:e}\n.end\n",
        end / 200.0
    );
    let what = format!("{clamp}, {rail} V, reltol {reltol}");
    let p = run(&deck, reltol).unwrap_or_else(|e| panic!("{what}: {e}"));
    let (low, high) = range(&p, "v(x)");
    let top = rail + volts * (end / 1e-9f64).ln();
    assert!(low > -1e-3 && high < top + (2.0 * reltol * rail).min(0.3), "{what}: {low} V to {high} V, clamp at {top} V");
    let last = *p.signal("v(x)").unwrap().last().unwrap();
    assert!((last - top).abs() < 0.05, "{what}: ends at {last} V, not {top} V");
}

/// The usual ideal diode of power electronics: a small emission coefficient.
#[test]
fn an_ideal_diode_clamps() {
    for rail in [5.0, 48.0, 400.0] {
        for n in [0.1, 0.01, 0.001] {
            for reltol in [1e-2, 1e-3, 1e-4, 1e-5] {
                ramp_into(&format!("D1 x r di\n.model di d(is=1e-9 n={n})"), n * 0.025865, rail, reltol);
            }
        }
    }
}

/// Junctions limit Newton's steps by their own steepness, not by that of silicon.
#[test]
fn a_steep_transistor_clamps() {
    for rail in [5.0, 48.0] {
        for n in [0.1, 0.02] {
            for reltol in [1e-2, 1e-3, 1e-4] {
                let clamp = format!("Q1 x x r q\n.model q npn(is=1e-9 bf=100 nf={n} nr={n})");
                ramp_into(&clamp, n * 0.025865, rail, reltol);
            }
        }
    }
}

/// A junction charges a large capacitor through a resistor for 30 periods. What is left
/// over at its node in each step is small and always has the same sign.
#[test]
fn what_passes_a_junction_arrives() {
    let deck = "peak\nV1 in 0 sin(0 3 10meg)\nR0 in y 1k\nQ1 y y x 0 q\nD2 0 y d\nRx x out 1k\nCx x 0 20f\n\
        Co out e 20p\nRe e 0 10m\n.model q npn is=1e-16 bf=100 vaf=50 cje=20f cjc=10f tf=20p\n\
        .model d d is=1e-15 cjo=10f tt=100p\n.tran 1n 3u 0 0.5n\n.end\n";
    let end = |reltol| *run(deck, reltol).unwrap().signal("v(out)").unwrap().last().unwrap();
    let right = end(1e-6);
    for reltol in [1e-2, 1e-3] {
        let off = end(reltol) - right;
        assert!(off.abs() < 1.5e-4, "reltol {reltol}: {off:e} V missing of {right} V");
    }
}

/// The current of a source that holds a node is what the devices draw at that very
/// point, not at one close by.
#[test]
fn a_source_carries_what_the_devices_draw() {
    let deck = "source\nV1 a 0 sin(0 0.7 1k)\nD1 a 0 d\n.model d d(is=1e-14)\n.tran 10u 2m\n.end\n";
    let p = run(deck, 1e-2).unwrap().only_points();
    let (v, i) = (p.signal("v(a)").unwrap(), p.signal("i(v1)").unwrap());
    let vt = 1.380649e-23 * 300.15 / 1.602176634e-19;
    for (v, i) in v.iter().zip(i).filter(|p| *p.0 > 0.4) {
        let want = 1e-14 * ((v / vt).exp() - 1.0);
        assert!((i / -want - 1.0).abs() < 1e-3, "{i} A at {v} V instead of {} A", -want);
    }
}

/// A ramp of 100 kV/s across 1 nF and 10 kilohm: its source carries 0.1 mA and what the
/// resistor takes, whatever happens beside it. The step across a jump is 1e-14 s long,
/// and the node may be 1 nV behind its source there. That is nothing as a voltage, and
/// the whole current if the charge is counted at that voltage instead of as it is kept.
#[test]
fn a_source_carries_what_the_charges_take() {
    let deck = "ramp\nV1 a 0 pwl(0 0 20u 2)\nC1 a 0 1n\nR1 a 0 10k\nB1 z 0 V = time > 4.9u ? 1 : 0\nRz z 0 1k\n\
        .tran 10n 10u\n.end\n";
    let p = run(deck, 1e-3).unwrap();
    let (t, i) = (p.signal("time").unwrap(), p.signal("i(v1)").unwrap());
    for (t, i) in t.iter().zip(i).filter(|p| *p.0 > 1e-7) {
        let want = -(1e-4 + 10.0 * t);
        assert!((i / want - 1.0).abs() < 1e-3, "{i} A at {t} s instead of {want} A");
    }
}

/// A triangle wave across 1 nF carries 4 mA at every time. The corner that ends its 20th
/// period is computed one rounding step before the end of the run. In a step from the
/// one to the other the wave does not move, which would make 0 A.
#[test]
fn a_corner_just_before_the_end_is_the_end() {
    let deck = "triangle\nV1 a 0 pulse(0 1 0 250n 250n 0 500n)\nC1 a 0 1n\n.tran 10n 10u\n.end\n";
    let p = run(deck, 1e-3).unwrap();
    let (t, i) = (p.signal("time").unwrap(), p.signal("i(v1)").unwrap());
    for (t, i) in t.iter().zip(i).filter(|p| *p.0 > 0.0) {
        assert!((i.abs() / 4e-3 - 1.0).abs() < 1e-3, "{i} A at {t} s");
    }
}

/// Nothing tells the engine how steep a behavioural source is.
#[test]
fn a_steep_behavioural_source_clamps() {
    for rail in [5.0, 48.0, 400.0] {
        for volts in [25e-3, 2e-3, 0.2e-3, 1e-6] {
            for reltol in [1e-2, 1e-3, 1e-4, 1e-5] {
                ramp_into(&format!("B1 x r I = 1e-9*(exp(min((v(x)-v(r))/{volts}, 60)) - 1)"), volts, rail, reltol);
            }
        }
    }
}

/// The same clamps at rest and swept, against the solution of their equation.
#[test]
fn steep_clamps_have_the_right_operating_points() {
    for rail in [5.0, 48.0, 400.0] {
        for volts in [2.5e-3, 25e-6, 1e-6] {
            let diode = format!("D1 x r di\n.model di d(is=1e-9 n={})", volts / 0.025865);
            let source = format!("B1 x r I = 1e-9*(exp(min((v(x)-v(r))/{volts}, 60)) - 1)");
            for clamp in [diode, source] {
                let deck = format!("clamp\nI1 0 x 1m\nR1 x 0 100meg\n{clamp}\nVr r 0 {rail}\n");
                for analysis in [".op".to_string(), ".dc I1 0 1m 0.1m".into(), format!(".dc Vr 0 {rail} {}", rail / 10.0)] {
                    let p = run(&format!("{deck}{analysis}\n.end\n"), 1e-3).unwrap_or_else(|e| panic!("{clamp}, {analysis}: {e}"));
                    let last = *p.signal("v(x)").unwrap().last().unwrap();
                    let want = rail + volts * ((1e-3 - rail / 1e8) / 1e-9f64).ln();
                    assert!((last - want).abs() < 0.01 * volts + 1e-9 * rail, "{clamp}, {rail} V, {analysis}: {last} V, not {want} V");
                }
            }
        }
    }
}

/// An operating point is asked for its derivatives as well. With 1 kiloampere passing through
/// the node, what the clamp carries does not show in the balance: a point half an e-fold up
/// its wall has passed for the solution, and its impedance was off by as much.
#[test]
fn a_clamp_has_the_impedance_of_its_operating_point() {
    let vt = 1.380649e-23 * 300.15 / 1.602176634e-19;
    for n in [1.0, 0.1, 0.01] {
        for (passing, rail, reltol) in [(0.0, 48.0, 1e-3), (1e3, 5.0, 1e-3), (1e3, 48.0, 1e-5), (10.0, 400.0, 1e-4)] {
            let deck = format!(
                "clamp\nvc c 0 1\ng1 0 1 c 0 {passing}\ng2 1 0 c 0 {passing}\ni1 0 1 dc 5m ac 1\nrl 1 0 1.6meg\nd1 0 1 dz\n\
                 .model dz d(is=1e-14 bv={rail} ibv=1m nbv={n})\n.options reltol={reltol}\n.ac lin 1 1 1\n.end\n"
            );
            let run = Design::parse(&deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
            assert!(run.error().is_none(), "{:?}", run.error());
            let v = run.plots.last().unwrap().signal("v(1)").unwrap();
            let carries = 5e-3 - rail / 1.6e6;
            let right = 1.0 / (carries / (n * vt) + 1.0 / 1.6e6);
            assert!(
                (v[0].hypot(v[1]) / right - 1.0).abs() < 2.0 * reltol,
                "n = {n}, {passing} A passing, {rail} V, reltol {reltol}: {} ohm, not {right}", v[0]
            );
        }
    }
}

/// A clamp at a node through which a large current passes from one source to another. Its
/// own current ends after 1 us, and with it the voltage: from then on only what the clamp
/// leaks flows through 1.6 megohm. `meter` looks on.
fn lets_go(clamp: &str, meter: &str, passing: f64, reltol: f64) -> Plot {
    let deck = format!(
        "lets go\nVc c 0 1\nG1 0 1 c 0 {passing}\nG2 1 0 c 0 {passing}\nI1 0 1 pwl(0 5m 1u 5m 1.001u 0)\nRL 1 0 1.6meg\n\
        {clamp}\nVr r 0 400\n{meter}\n.tran 10n 3u\n.end\n"
    );
    let what = format!("{clamp}, {meter}, {passing} A passing, reltol {reltol}");
    let p = run(&deck, reltol).unwrap_or_else(|e| panic!("{what}: {e}"));
    for (t, v) in p.columns[0].iter().zip(p.signal("v(1)").unwrap()) {
        let right = if *t < 1e-6 { (399.0..402.0).contains(v) } else { *t < 1.0011e-6 || v.abs() < 10e-3 };
        assert!(right, "{what}: {v} V at {t:e} s");
    }
    p
}

/// The currents at the node balance to 1 mA whatever the clamp does, and up its wall the
/// derivatives ask for one e-fold at a time: a small part of a tolerance at 400 V. Neither
/// makes 400 V the voltage of a node whose clamp has let go.
#[test]
fn a_clamp_with_a_passing_current_is_solved() {
    for n in [1.0, 0.1, 0.01] {
        for passing in [0.1, 1.0, 10.0] {
            for reltol in [1e-2, 1e-3, 1e-4] {
                lets_go(&format!("D1 1 r di\n.model di d(is=1e-9 n={n})"), "", passing, reltol);
                lets_go(&format!("DZ 0 1 dz\n.model dz d(bv=400 ibv=1m is=1e-14 n={n})"), "", passing, reltol);
            }
        }
    }
}

/// What is left over at the node may be little beside the current that passes and much
/// beside what the clamp carries. The rail behind the clamp is asked for its own current,
/// and also where Newton's method has to search for the solution step by step.
#[test]
fn a_rail_takes_what_its_clamp_carries() {
    for n in [1.0, 0.1, 0.01] {
        for passing in [0.1, 1.0, 10.0] {
            for reltol in [1e-2, 1e-3, 1e-4] {
                let p = lets_go(&format!("D1 1 r di\n.model di d(is=1e-9 n={n})"), "", passing, reltol);
                let rows = p.columns[0].iter().zip(p.signal("v(1)").unwrap()).zip(p.signal("i(vr)").unwrap());
                for ((t, v), i) in rows.filter(|((_, v), _)| **v > 400.0) {
                    // What feeds the clamp and what the resistor takes of that.
                    let want = 5e-3 * (1.0 - ((t - 1e-6) / 1e-9).clamp(0.0, 1.0)) - v / 1.6e6;
                    let what = format!("n = {n}, {passing} A passing, reltol {reltol}");
                    assert!((i - want).abs() < 5e-3 * reltol + 1e-9, "{what}: {i} A at {t:e} s, not {want} A");
                }
            }
        }
    }
}

/// A behavioural source cannot say how steep it is, but its current and its derivative can.
#[test]
fn a_behavioural_clamp_with_a_passing_current_is_solved() {
    for volts in [25.85e-3, 0.2585e-3] {
        for passing in [0.1, 1.0, 10.0] {
            for reltol in [1e-2, 1e-3, 1e-4] {
                lets_go(&format!("B1 1 r I = 1e-9*(exp(min((v(1)-v(r))/{volts}, 700)) - 1)"), "", passing, reltol);
            }
        }
    }
}

/// Where `left`, which falls with the voltage, goes through zero.
fn root(left: impl Fn(f64) -> f64, mut low: f64, mut high: f64) -> f64 {
    for _ in 0..100 {
        let middle = 0.5 * (low + high);
        *(if left(middle) > 0.0 { &mut low } else { &mut high }) = middle;
    }
    low
}

/// The same clamp under a sine, which takes the node up to 48 V and down to -144 V. Every row is
/// compared with the solution of the one equation there is. A correction that is small, and
/// leaves the currents balanced to a part of the 0.1 A that passes, is not enough: up the wall
/// it is small wherever the solution lies, as the change of the clamp's own current shows. The
/// node stayed at 48 V for the rest of the run.
#[test]
fn a_behavioural_clamp_lets_go_of_a_sine() {
    let deck = "sine\nVc c 0 1\nG1 0 1 c 0 0.1\nG2 1 0 c 0 0.1\nI1 0 1 sin(0 1.44m 1meg)\nRL 1 0 100k\n\
        B1 1 0 I = 1e-9*(exp(min((v(1)-48)/0.25852m, 700)) - 1)\n.tran 15n 3u\n.end\n";
    for reltol in [1e-2, 1e-3, 1e-4] {
        let p = run(deck, reltol).unwrap();
        let mut size = 0.0f64;
        for (t, v) in p.columns[0].iter().zip(p.signal("v(1)").unwrap()) {
            let i = 1.44e-3 * (std::f64::consts::TAU * 1e6 * t).sin();
            let right = root(|v| i - v / 1e5 - 1e-9 * (((v - 48.0) / 0.25852e-3).min(700.0).exp() - 1.0), -200.0, 49.0);
            size = size.max(right.abs());
            assert!((v - right).abs() < 2.0 * reltol * size + 1e-6, "reltol {reltol}: {v} V at {t:e} s, not {right} V");
        }
    }
}

/// Another device at the node that does not say how steep it is changes nothing about what
/// the clamp says.
#[test]
fn a_meter_does_not_hide_a_clamp() {
    for meter in ["B9 m 0 V = v(1)\nR9 m 0 1k", "B9 1 0 I = 1e-9*v(1)"] {
        for reltol in [1e-2, 1e-3, 1e-4] {
            lets_go("DZ 0 1 dz\n.model dz d(bv=400 ibv=1m is=1e-14 n=1)", meter, 1.0, reltol);
            lets_go("D1 1 r di\n.model di d(is=1e-9 n=1)\nI3 r 0 10", meter, 1.0, reltol);
        }
    }
}

/// An attempt that finds no solution may leave derivatives behind from far up a wall. With
/// these every correction is next to nothing, and the leftover is small against the current
/// that passes. There is no storage in these circuits, so every row can be compared with the
/// solution of one equation; single rows were 18 to 269 tolerances off.
#[test]
fn derivatives_of_a_failed_attempt_are_not_believed() {
    // Offset, amplitude and frequency of the current, load, voltage and emission coefficient
    // of the zener diode, the current that passes and `reltol`.
    for (offset, amplitude, f, load, zener, n, passing, reltol) in [
        (6.48e-3, 7.2e-3, 1e5, 1e4, 48.0, 0.1, 0.1, 1e-4),
        (2.86e-3, 5.72e-3, 1e6, 1e5, 48.0, 0.01, 1.0, 1e-4),
        (24e-3, 48e-3, 1e6, 1e5, 48.0, 0.1, 0.1, 1e-3),
        (0.3375e-3, 0.375e-3, 1e5, 1.6e6, 400.0, 0.1, 10.0, 1e-4),
        (2.25e-3, 2.5e-3, 1e6, 1.6e6, 400.0, 0.1, 0.1, 1e-4),
    ] {
        let deck = format!(
            "stale\nVc c 0 1\nG1 0 1 c 0 {passing}\nG2 1 0 c 0 {passing}\nI1 0 1 sin({offset} {amplitude} {f})\nRL 1 0 {load}\n\
             DZ 0 1 dz\n.model dz d(bv={zener} ibv=1m is=1e-14 n={n})\n.tran {:e} {:e}\n.end\n",
            0.015 / f,
            3.0 / f
        );
        let p = run(&deck, reltol).unwrap();
        let volts = n * 1.380649e-23 * 300.15 / 1.602176634e-19;
        for (t, v) in p.columns[0].iter().zip(p.signal("v(1)").unwrap()) {
            let i = offset + amplitude * (std::f64::consts::TAU * f * t).sin();
            // 1 mA at the voltage of the diode, and e times as much every `volts`; the other way 10 fA.
            let left = |v: f64| i - v / load - 1e-3 * ((v - zener) / volts).exp() + 1e-14 * (-v / volts).exp();
            let right = root(left, -1.0, zener + 1.0);
            let bound = reltol * right.abs().max(0.1 * zener) + 1e-6;
            assert!((v - right).abs() < bound, "{offset} A at {zener} V: {v} V at {t:e} s, not {right} V");
        }
    }
}

/// 10 pF at 1.8 V behind 5 milliohm at 0 V, in steps of a hundredth of a picosecond while
/// an edge is passing elsewhere: rounding moves the charge by 1e-27 C, which is 1e-13 A for
/// the source and more than it is asked for here. No other point is better, so none is
/// looked for, and the run comes to its end.
#[test]
fn a_current_is_not_asked_to_be_better_than_rounding() {
    for ohms in ["5m", "10m"] {
        for volts in [1.8, 2.5, 3.3, 5.0] {
            for (load, edge) in [("20k", "1p"), ("30k", "0.1p"), ("30k", "1p")] {
                let deck = format!(
                    "rounding\nv1 a 0 0\nr1 a b {ohms}\nvdd vdd 0 {volts}\nd1 b vdd d\nc1 b vdd 10p\n\
                     vs s 0 pulse(0 {volts} 0.1n {edge} {edge} 0.3n 1n)\nrs s x {load}\ncx x 0 1f\nd8 x b d\n\
                     .model d d(is=1e-16 cjo=10p)\n.options vntol=1e-9 abstol=1e-15\n.tran 1p 2n\n.end\n"
                );
                let what = format!("{ohms}ohm, {volts} V, {load}ohm, {edge}s");
                let p = run(&deck, 1e-6).unwrap_or_else(|e| panic!("{what}: {e}"));
                let (low, high) = range(&p, "v(b)");
                assert!(-1e-3 < low && high < 1e-3, "{what}: {low} V to {high} V");
            }
        }
    }
}

/// The charge of a junction near 0 V is the difference of two much larger numbers, and what
/// rounding leaves of a large one is a current as soon as time is short, here while a relay
/// closes elsewhere. No step is refused for that: without this run would never end.
#[test]
fn a_large_junction_at_rest_holds_up_no_step() {
    for (ohms, farads) in [("1g", "1m"), ("10g", "10n")] {
        let deck = format!(
            "rest\nv1 a 0 pulse(0 5 1u 1n 1n 1 2)\ns1 b 0 a 0 relay\nv2 c 0 10\nr2 c b 1k\nr3 b e {ohms}\nr4 e 0 1k\n\
             d1 0 e d\n.model relay sw(vt=2.5 vh=0 ron=0.1 roff=1e12)\n.model d d(is=1e-12 cjo={farads})\n.tran 0.1u 10u\n.end\n"
        );
        let run = Design::parse(&deck, Path::new("rest.cir"), &LoadOptions::default()).unwrap().run().unwrap();
        assert!(run.error().is_none(), "{ohms}ohm, {farads}F: {:?}", run.error());
        let work = run.stats.analyses[0].work;
        assert!(work.evaluations < 200, "{ohms}ohm, {farads}F: {work:?}");
    }
}

/// While neither switch nor diode conducts in this converter, both ends of its 10 uF hang on a megohm. In a step of
/// 0.1 ps the charge is a current of 1e9 A, and what rounding makes of it has to be the same at both
/// ends: the rest, 1e-7 A, would be 0.1 V across the megohm, and more in a shorter step, so that the
/// run gets on no more. The values are those of the circuit's own equations, integrated with steps
/// of 4 and 8 ns.
#[test]
fn a_large_capacitor_between_nodes_that_nothing_holds_is_no_obstacle() {
    for (coupling, right) in [(0.5, 10.8976), (0.9, 10.5813)] {
        for reltol in [1e-3, 1e-4, 1e-5] {
            let deck = format!(
                "sepic\nvin in 0 10\nl1 in d 20u\nl2 0 e 20u\nk1 l1 l2 {coupling}\ns1 d 0 g 0 sw\n\
                 vg g 0 pulse(0 5 0 10n 10n 5u 10u)\ncs d e 10u\nd1 e out dm\ncout out 0 20u\nrl out 0 10\n\
                 .model sw sw(vt=2.5 vh=0.1 ron=50m roff=1meg)\n.model dm d(is=1e-9 rs=10m)\n.options reltol={reltol}\n\
                 .tran 0.1u 259u\n.end\n"
            );
            let run = Design::parse(&deck, Path::new("sepic.cir"), &LoadOptions::default()).unwrap().run().unwrap();
            let (work, end) = (run.stats.analyses[0].work, *run.plots[0].signal("v(out)").unwrap().last().unwrap());
            let what = format!("coupling {coupling}, reltol {reltol}: {work:?}");
            assert!(run.error().is_none() && work.accepted < 8_000, "{what}");
            assert!((end / right - 1.0).abs() < 1e-3, "{end} V, {what}");
        }
    }
}

/// Closes at 70 V, opens at 50 V.
const SWITCH: &str = "relaxation oscillator\nV1 s 0 100\nR1 s x 1meg\nC1 x 0 1n\nS1 x y x 0 neon\nR2 y 0 1k\n\
    .model neon sw(vt=60 vh=10 ron=1 roff=1e12)\n.ic v(x)=0\n.tran 10u 6m uic\n.end\n";
const STEP: &str = "comparator\nV1 x 0 sin(0 1 1k)\nB1 y 0 V = 5*u(v(x) - 0.3)\nR1 y z 1k\nR2 z 0 1k\n.tran 10u 3m\n.end\n";
const FEEDBACK: &str = "comparator with positive feedback\nVr ref 0 2.5\nB1 c 0 V = 2.5 + 2.5*tanh(1e4*(v(p)-v(n)))\nRo c o 1k\n\
    Co o 0 10p\nR1 o p 10k\nR2 p ref 10k\nR3 o n 100k\nC3 n 0 1n\n.ic v(n)=0 v(o)=5 v(p)=3.75 v(c)=5\n.tran 2u 2m uic\n.end\n";

/// Mean time between rising crossings of `level`.
fn period(p: &Plot, name: &str, level: f64) -> f64 {
    let (t, y) = (&p.columns[0][..], p.signal(name).unwrap());
    let ups: Vec<f64> = (1..t.len())
        .filter(|&k| y[k - 1] < level && y[k] >= level)
        .map(|k| t[k - 1] + (t[k] - t[k - 1]) * (level - y[k - 1]) / (y[k] - y[k - 1]))
        .collect();
    (ups[ups.len() - 1] - ups[1]) / (ups.len() - 2) as f64
}

fn check_switch(p: &Plot) {
    let t = period(p, "v(x)", 60.0);
    assert!((t / 511.163e-6 - 1.0).abs() < 0.01, "period {t:e} s");
}
fn check_step(p: &Plot) {
    let (low, high) = range(p, "v(z)");
    assert!(low.abs() < 1e-3 && (high - 2.5).abs() < 1e-2, "{low} V to {high} V");
}
fn check_feedback(p: &Plot) {
    let t = period(p, "v(o)", 2.5);
    assert!((t / 220.539e-6 - 1.0).abs() < 1e-3, "period {t:e} s");
}

/// Nothing announces when a switch is thrown or a step function steps: the engine
/// has to find the moment, end a step there, and start afresh.
#[test]
fn a_switch_makes_an_oscillator() {
    for reltol in [1e-2, 1e-3, 1e-4, 1e-5] {
        let p = run(SWITCH, reltol).unwrap();
        check_switch(&p);
        assert!(p.points() < 1500, "{} points at reltol {reltol}", p.points());
    }
}
#[test]
fn a_step_function_makes_a_comparator() {
    for reltol in [1e-2, 1e-3, 1e-4, 1e-5] {
        let p = run(STEP, reltol).unwrap();
        check_step(&p);
        // Up at 0.3 V, down at 0.3 V, and nothing in between, to a tolerance.
        let (t, z) = (&p.columns[0], p.signal("v(z)").unwrap());
        for k in 1..t.len() {
            if (z[k] > 1.0) != (z[k - 1] > 1.0) {
                let x = (std::f64::consts::TAU * 1e3 * t[k]).sin();
                assert!((x - 0.3).abs() < reltol + 2e-6, "steps at {x} V, reltol {reltol}");
            }
        }
    }
}
/// These tolerances once took 586,711 steps and more: of a series of very short steps
/// each replaced the point before, so predictions rested on old ones.
#[test]
fn a_comparator_oscillator_needs_no_tiny_steps() {
    for reltol in [6.31e-7, 1e-6, 3.16e-6, 1e-5, 1e-4, 1e-3] {
        let p = run(FEEDBACK, reltol).unwrap();
        check_feedback(&p);
        let points = p.only_points().points();
        assert!(points < 9_000, "{points} points at reltol {reltol}");
    }
}

/// A step-down converter with an ideal switch and a diode: at every edge the node
/// between them jumps, and one change of state calls for the next.
#[test]
fn a_switched_converter_runs() {
    let deck = "buck\nVin in 0 12\nVg g 0 pulse(0 5 0 10n 10n 4u 10u)\nS1 in sw g 0 sm\nD1 0 sw dd\n.model dd d(is=1e-12 rs=10m)\n\
        .model sm sw(vt=2.5 vh=0.1 ron=10m roff=1e7)\nL1 sw o 22u\nC1 o 0 47u\nR1 o 0 2\n.tran 0.2u 1m\n.end\n";
    for reltol in [1e-2, 1e-3, 1e-4] {
        let p = run(deck, reltol).unwrap();
        let (t, o, sw) = (&p.columns[0], p.signal("v(o)").unwrap(), p.signal("v(sw)").unwrap());
        // The mean of the voltage before the choke is that of the output.
        let mean = |y: &[f64]| {
            let late = (1..t.len()).filter(|&k| t[k - 1] >= 0.9e-3);
            late.map(|k| 0.5 * (y[k] + y[k - 1]) * (t[k] - t[k - 1])).sum::<f64>() / 0.1e-3
        };
        assert!((mean(sw) - mean(o)).abs() < 0.03, "{} V before, {} V behind the choke", mean(sw), mean(o));
        assert!((4.0..4.8).contains(&mean(o)), "{} V", mean(o));
        assert!(range(&p, "v(sw)").0 > -2.0 && range(&p, "v(sw)").1 < 12.1);
    }
}

/// Four comparators, each of which waits for the one before.
#[test]
fn one_jump_may_cause_the_next() {
    let deck = "chain\nV1 x 0 pwl(0 0 1m 1)\nB1 a 0 V = v(x)>0.2 ? 1:0\nB2 b 0 V = v(a)>0.5 ? 2:0\nB3 c 0 V = u(v(b)-1)*3\n\
        B4 d 0 V = v(c)>1 && v(a)>0.5 ? 4 : 1\nR1 d 0 1k\n.tran 10u 1m\n.end\n";
    for reltol in [1e-2, 1e-3, 1e-5] {
        let p = run(deck, reltol).unwrap();
        for (t, d) in p.columns[0].iter().zip(p.signal("v(d)").unwrap()) {
            let want = if *t > 0.2e-3 { 4.0 } else { 1.0 };
            assert!((t - 0.2e-3).abs() < 2.0 * reltol * 1e-3 || (d - want).abs() < 1e-9, "{d} V at {t:e} s");
        }
    }
}

/// A regulator without hysteresis rides on its threshold.
#[test]
fn a_regulator_rides_on_its_threshold() {
    let deck = "regulator\nB1 y 0 V = v(c) < 5 ? 10 : 0\nR1 y c 1k\nC1 c 0 1u\nR2 c 0 10k\n.ic v(c)=0\n.tran 20u 5m uic\n.end\n";
    let p = run(deck, 1e-3).unwrap();
    for (t, c) in p.columns[0].iter().zip(p.signal("v(c)").unwrap()).filter(|p| *p.0 > 1e-3) {
        assert!((c - 5.0).abs() < 0.01, "{c} V at {t:e} s");
    }
}

/// Where no state fits, there is no solution, and the engine says so.
#[test]
fn a_contradiction_is_reported() {
    let deck = "contradiction\nV1 x 0 pwl(0 0 1m 1)\nB1 y 0 V = v(y)+v(x)>0.7 ? 0 : 0.5\nR1 y 0 1k\n.tran 10u 1m\n.end\n";
    let e = run(deck, 1e-3).map(|_| ()).unwrap_err();
    assert!(e.contains("back and forth at t = 2.0") && e.contains("v(y)"), "{e}");
}
