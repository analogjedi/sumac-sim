/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Resistors whose expression gives less than 0 ohms, far from the voltages that it was made
//! for. The equations of a circuit with such resistors have solutions that the circuit does
//! not have, and a search for the operating point must not end there.

use sumac::{Design, LoadOptions, Run, TranSpec};
use std::path::Path;

fn design(cards: &[&str]) -> Design {
    let deck = format!("second solution\n{}\n.end\n", cards.join("\n"));
    Design::parse(&deck, Path::new("test.cir"), &LoadOptions::default()).unwrap()
}

fn run(cards: &[&str]) -> Run {
    let run = design(cards).run().unwrap();
    assert!(run.error().is_none(), "{cards:?}: {:?}", run.error());
    run
}

fn signal<'a>(run: &'a Run, plot: usize, name: &str) -> &'a [f64] {
    run.plots[plot].signal(name).unwrap_or_else(|| panic!("no {name}"))
}

#[track_caller]
fn close(got: f64, wanted: f64, tolerance: f64, what: &str) {
    assert!((got - wanted).abs() <= tolerance * wanted.abs(), "{what}: {got:e} instead of {wanted:e}");
}

/// What is said about negative resistors.
fn said(warnings: &[String]) -> Vec<&str> {
    warnings.iter().map(String::as_str).filter(|w| w.contains("negative at the operating point")).collect()
}

/// Factors on the resistance at rest with `V` across it. It is 0 at `ZERO`. The first is that of
/// `sky130_fd_pr__res_xhigh_po`.
const KIT: &str = "1.1228-0.1228*sqrt(1+(9.0885*V/ZERO)**2)";
const SQUARE: &str = "1-(V/ZERO)**2";
const LINEAR: &str = "1-abs(V)/ZERO";

/// An amplifier that holds its input voltage at the top of two equal resistors in series: the
/// factor on their resistance, their ohms at rest and `ZERO`; volts at the input and uA of bias
/// current; widths of the tail, of the mirror and of the pair in um; length and width of the
/// output transistor in um; a `.nodeset` for the middle and the top of the resistors, near the
/// second solution; and the volts at the top as ngspice 47 finds them at `reltol=1e-7`.
type Amplifier = (&'static str, f64, f64, f64, f64, [u32; 3], [f64; 2], Option<[f64; 2]>, f64);

/// Supply in V, temperature in Celsius, whether the output transistors reach their resistors
/// through switches, and the amplifiers. Of 6000 random circuits 463 once ended there, up to
/// 1e167 V away. These are the seven of them without a `.nodeset`, and five in which the search
/// took long.
#[rustfmt::skip]
const CIRCUITS: [(f64, i32, bool, &[Amplifier]); 12] = [
    (2.95, 99, false, &[(KIT, 30.5e3, 217.0, 1.76, 0.241, [6, 5, 10], [0.5, 24.4], None, 1.75657)]),
    (3.65, 11, false, &[(KIT, 620e3, 841.0, 2.52, 3.93, [24, 10, 20], [0.5, 2.05], None, 2.52281)]),
    (1.84, -13, false, &[
        (KIT, 648e3, 26.3, 1.29, 1.79, [3, 10, 20], [0.5, 0.93], None, 1.27716),
        (KIT, 772e3, 33.4, 0.879, 1.08, [12, 1, 10], [2.0, 0.5], None, 0.87245),
    ]),
    (3.61, 120, false, &[
        (KIT, 10.5e3, 34.6, 1.53, 0.109, [24, 10, 20], [2.0, 55.2], None, 1.52421),
        (KIT, 12.8e3, 142.0, 2.04, 0.248, [24, 2, 10], [0.5, 20.6], None, 2.04158),
    ]),
    (3.96, -28, false, &[
        (KIT, 485e3, 45.0, 2.27, 1.8, [24, 10, 10], [0.5, 1.94], None, 2.27028),
        (KIT, 53.7e3, 21.7, 1.16, 1.25, [3, 1, 10], [2.0, 11.7], None, 1.16196),
        (KIT, 955e3, 72.4, 2.69, 0.335, [24, 2, 10], [2.0, 1.59], None, 2.69490),
    ]),
    (3.08, -9, true, &[(KIT, 151e3, 43.0, 1.34, 7.57, [24, 1, 20], [0.5, 6.17], None, 1.38694)]),
    (4.9, 6, true, &[
        (KIT, 6e3, 302.0, 1.45, 2.13, [3, 10, 4], [0.5, 66.1], None, 1.44704),
        (KIT, 1.65e6, 26.3, 1.91, 5.69, [24, 2, 10], [2.0, 0.808], None, 1.92758),
        (KIT, 330e3, 172.0, 2.72, 0.531, [3, 5, 4], [2.0, 5.52], None, 2.71671),
    ]),
    (3.55, -20, false, &[(KIT, 262e3, 85.3, 1.43, 1.55, [12, 1, 20], [0.5, 3.39], Some([83.5, 3.98]), 1.43878)]),
    (4.96, 24, false, &[(KIT, 1.06e6, 31.9, 3.69, 0.553, [24, 2, 20], [0.5, 2.75], Some([-33.1, 5.98]), 3.69875)]),
    (4.26, 13, true, &[
        (SQUARE, 1.58e6, 23.0, 1.69, 0.372, [12, 10, 20], [0.5, 0.662], Some([-24.1, 5.37]), 1.68549),
        (LINEAR, 3.89e3, 536.0, 1.27, 7.25, [6, 2, 1], [0.5, 101.0], Some([502.0, 6.03]), 1.27423),
    ]),
    (3.12, 10, true, &[
        (KIT, 28.8e3, 612.0, 2.18, 0.197, [24, 10, 10], [2.0, 60.0], None, 2.18129),
        (KIT, 1.52e6, 22.5, 1.9, 7.39, [12, 1, 20], [0.5, 0.5], Some([23.4, 4.56]), 1.92217),
    ]),
    (4.12, -29, true, &[
        (LINEAR, 146e3, 85.2, 2.58, 0.914, [6, 5, 1], [0.5, 12.4], Some([-87.3, 4.43]), 2.58075),
        (LINEAR, 111e3, 218.0, 2.72, 2.39, [24, 1, 10], [0.5, 10.5], None, 2.74934),
        (KIT, 548e3, 21.3, 3.02, 5.36, [24, 10, 4], [1.0, 2.83], None, 3.02852),
    ]),
];

#[test]
fn an_amplifier_does_not_end_hundreds_of_volts_away() {
    for (supply, celsius, switched, amplifiers) in CIRCUITS {
        let mut cards = vec![
            format!(".option temp={celsius} reltol=1e-5 abstol=1e-13 vntol=1e-7"),
            format!("vdd vdd 0 {supply}"),
            ".model n nmos level=54 version=4.5 tnoimod=1 toxe=11.6n vth0=0.7".into(),
            ".model p pmos level=54 version=4.5 tnoimod=1 toxe=11.6n vth0=-0.8 u0=0.015".into(),
        ];
        if switched {
            cards.extend(["ve no 0 0", "mn on no 0 0 n l=0.5u w=2u", "mp on no vdd vdd p l=0.5u w=4u"].map(String::from));
        }
        for (k, (law, ohms, zero, input, bias, [tail, mirror, pair], [length, width], start, _)) in amplifiers.iter().enumerate() {
            let resistor = |name: &str, a: String, b: String| {
                let factor = law.replace("ZERO", &zero.to_string()).replace('V', &format!("v({a},{b})"));
                format!("{name}{k} {a} {b} r={{{ohms}*({factor})}}")
            };
            cards.extend([
                format!("vi{k} in{k} 0 {input}"),
                format!("ib{k} vdd bias{k} {bias}u"),
                format!("mb{k} bias{k} bias{k} 0 0 n l=1u w=3u"),
                format!("m1{k} tail{k} bias{k} 0 0 n l=1u w={tail}u"),
                format!("m2{k} gate{k} x{k} vdd vdd p l=0.5u w={mirror}u"),
                format!("m3{k} x{k} x{k} vdd vdd p l=0.5u w={mirror}u"),
                format!("m4{k} x{k} top{k} tail{k} 0 n l=0.5u w={pair}u"),
                format!("m5{k} gate{k} in{k} tail{k} 0 n l=0.5u w={pair}u"),
                format!("m6{k} {}{k} gate{k} vdd vdd p l={length}u w={width}u", if switched { "out" } else { "top" }),
                resistor("r1", format!("mid{k}"), "0".into()),
                resistor("r2", format!("top{k}"), format!("mid{k}")),
            ]);
            if switched {
                cards.push(format!("rs{k} out{k} top{k} r={{v(on) > {} ? 100 : 1e8}}", 0.5 * supply));
            }
            if let Some([middle, top]) = start {
                cards.push(format!(".nodeset v(mid{k})={middle} v(top{k})={top} v(gate{k})={}", supply - 0.01));
            }
        }
        cards.push(".op".into());
        let run = run(&cards.iter().map(String::as_str).collect::<Vec<_>>());
        for (s, column) in run.plots[0].info.signals.iter().zip(&run.plots[0].columns).filter(|(s, _)| s.name.starts_with("v(")) {
            assert!((-1e-3..=supply + 1e-3).contains(&column[0]), "{} = {:e} at {supply} V and {celsius} C", s.name, column[0]);
        }
        for (k, a) in amplifiers.iter().enumerate() {
            close(signal(&run, 0, &format!("top{k}"))[0], a.8, 1e-4, &format!("top{k} at {supply} V"));
        }
        assert_eq!(run.warnings, [""; 0]);
    }
}

/// `v / (1 - v / 3) = 10 - v` has two solutions, and beyond 3 V the resistance is negative.
/// Newton's method ends there from 0 V, and also from the solution at the resistance at rest.
#[test]
fn every_analysis_starts_from_the_solution_without_a_negative_resistor() {
    let v = 8.0 - 34f64.sqrt();
    // The conductance for small signals in units of that of r1.
    let slope = 1.0 / (1.0 - v / 3.0f64).powi(2);
    let circuit = ["v1 a 0 10 ac 1", "r1 a b 1k", "r2 b 0 r={1k*(1-v(b)/3)} noise=0"];
    let analyses = [".op", ".dc v1 10 9 -1", ".ac lin 1 1k 1k", ".noise v(b) v1 lin 1 1k 1k", ".tran 1n 5n", ".dc temp 0 50 25"];
    let all = run(&[&circuit[..], &analyses].concat());
    for (plot, what) in [(0, "op"), (1, "dc"), (5, "tran"), (6, "temperature")] {
        close(signal(&all, plot, "b")[0], v, 1e-6, what);
    }
    close(signal(&all, 2, "b")[0], 1.0 / (1.0 + slope), 1e-6, "ac");
    let noise = (4.0 * 1.380649e-23 * 300.15 * 1e3f64).sqrt();
    close(signal(&all, 3, "onoise_spectrum")[0], noise / (1.0 + slope), 1e-3, "noise");
    assert_eq!(said(&all.warnings), [""; 0]);

    // The same in parts: two in parallel, one of which is asked for its current.
    let half = [".subckt half p n", "r1 p n r={2k*(1-v(p,n)/3)}", ".ends", ".subckt both p n", "x1 p n half", "r2 p n r={4k*(1-v(p,n)/3)} m=2",
        "b1 i 0 i={-i(r2)}", "r3 i 0 1k", ".ends"];
    let parts = run(&[&circuit[..2], &half, &["x2 b 0 both", ".op"]].concat());
    close(signal(&parts, 0, "b")[0], v, 1e-6, "parts");
    close(signal(&parts, 0, "x2.i")[0], 0.5 * (10.0 - v), 1e-6, "current of r2");
}

/// Where another voltage makes a resistance negative there is no other solution. The result is
/// that of the equations, and the warning comes once.
#[test]
fn without_another_solution_the_first_one_stays() {
    let circuit = ["v1 a 0 10 ac 1", "vc c 0 3", "r1 a b 1k", "r2 b 0 r={1k*(1-v(c))}"];
    let analyses = [".op", ".dc v1 10 12 1", ".ac lin 1 1k 1k", ".noise v(b) v1 lin 1 1k 1k", ".tran 1n 5n", ".dc temp 0 50 25"];
    let warning = "the resistance of r2 (-2 kOhm with 20 V across it) is negative at the operating point: its expression is \
        not meant for the voltages there. No operating point without that was found. If there should be one, a .nodeset may \
        lead to it";
    let all = run(&[&circuit[..], &analyses].concat());
    for plot in [0, 1, 5, 6] {
        close(signal(&all, plot, "b")[0], 20.0, 1e-9, "b");
    }
    close(signal(&all, 1, "b")[2], 24.0, 1e-9, "b");
    close(signal(&all, 2, "b")[0], 2.0, 1e-9, "gain");
    assert_eq!(said(&all.warnings), [warning]);
    // Whichever analysis it is, and whoever steps through it.
    for analysis in analyses {
        assert_eq!(said(&run(&[&circuit[..], &[analysis]].concat()).warnings), [warning], "{analysis}");
    }
    let mut simulation = design(&circuit).simulation().unwrap();
    simulation.op().unwrap();
    assert_eq!(said(&simulation.warnings()), [warning]);
    simulation.start(&TranSpec { step: 1e-10, stop: 1e-9, max_step: None, uic: false }).unwrap();
    assert_eq!(said(&simulation.warnings()), [warning]);
}

/// A sweep asks at every point, up and down. What a switch with hysteresis remembers stays as
/// it was, whether another solution is found or not.
#[test]
fn a_sweep_takes_the_other_solution_wherever_there_is_one() {
    let circuit = [
        "v1 a 0 0", "r1 a b 1k", "r2 b 0 r={v(b) > 3 ? -5k : 1k}", "r3 a d 1k", "r4 d 0 r={v(d) > 4 ? -5k : 1k}",
        "s1 e 0 a 0 sw", "r5 a e 1k", ".model sw sw vt=5 vh=2 ron=1 roff=1g",
        ".dc v1 0.25 10.25 0.5", ".dc v1 10.25 0.25 -0.5",
    ];
    let run = run(&circuit);
    for plot in [0, 1] {
        let [a, b, d, e] = ["a", "b", "d", "e"].map(|name| signal(&run, plot, name));
        assert_eq!(a.len(), 21);
        // A circuit counts as a whole: r4 could be positive below 8 V, but from there down to 6 V
        // it stays as it is, as r2 has no other solution.
        let (r4, s1) = if plot == 0 { (8.0, 7.0) } else { (6.0, 3.0) };
        for (k, &a) in a.iter().enumerate() {
            // Where the resistor is positive it takes half, and else 5/4.
            close(b[k], if a < 6.0 { 0.5 * a } else { 1.25 * a }, 1e-9, &format!("b at {a} V"));
            close(d[k], if a < r4 { 0.5 * a } else { 1.25 * a }, 1e-9, &format!("d at {a} V"));
            let on = a > s1;
            assert_eq!(e[k] < 0.01 * a, on, "e at {a} V");
        }
    }
    let [warning] = said(&run.warnings)[..] else { panic!("{:?}", run.warnings) };
    let list = "the resistances of r2 (-5 kOhm with 7.8125 V across it) and r4 (-5 kOhm with 10.3125 V across it) are negative";
    assert!(warning.starts_with(list), "{warning}");
}

/// A switch written as a resistor may have 0 ohms when it is closed. It delivers nothing, so it
/// is no reason to warn, nor to leave another resistor at its second solution.
#[test]
fn a_closed_switch_of_0_ohms_is_sound() {
    let run = run(&[
        "v1 a 0 10", "ve on 0 1", "r1 a b r={v(on) > 0.5 ? 0 : 1g}", "r2 b c 1k", "r3 c 0 r={1k*(1-v(c)/3)}",
        "r4 b d 1k", "r5 d 0 r={v(on) > 0.5 ? 0 : 1g}", ".op", ".dc ve 0 1 0.25",
    ]);
    close(signal(&run, 0, "b")[0], 10.0, 1e-9, "b");
    close(signal(&run, 0, "c")[0], 8.0 - 34f64.sqrt(), 1e-6, "c");
    assert!(signal(&run, 0, "d")[0].abs() < 1e-9);
    close(signal(&run, 1, "c")[4], 8.0 - 34f64.sqrt(), 1e-6, "c in the sweep");
    assert_eq!(run.warnings, [""; 0]);
}

/// Nobody asks a number, a resistance that is negative at rest, or a source.
#[test]
fn what_is_meant_to_deliver_power_does() {
    let run = run(&[
        "v1 a 0 1", "r1 a b 1k", "r2 b 0 -3k", "r3 a c 1k", "r4 c 0 r={-2k-1k*v(a)}", "r5 a d 1k", "b1 d 0 i={-v(d)/3k}", ".op",
    ]);
    for node in ["b", "c", "d"] {
        close(signal(&run, 0, node)[0], 1.5, 1e-9, node);
    }
    assert_eq!(run.warnings, [""; 0]);
}

/// Resistors in series that carry the less the more volts they have, with wires of some ohms
/// between them. From these starts Newton's method once ran away, to 300 V or to 1e292 V, where
/// the cube of a voltage is no number any more, and ended there with exit code 0: only rounding
/// was left over. The six are out of some ten thousand.
#[test]
fn a_search_does_not_run_away_along_resistors_that_let_go() {
    for (law, ohms, wire, start, reltol) in [
        ("1+3e-3*abs(V)**3", 100.0, 1.0, 8.44, 1e-3),
        ("1+3e-3*abs(V)**3", 1e6, 30.0, 9.38, 1e-3),
        ("1+9e-3*V*V", 100.0, 100.0, 7.88, 1e-5),
        ("1+1e-6*abs(V)**5", 1e5, 5.0, -351.0, 1e-3),
        ("exp(abs(V)/5)", 100.0, 5.0, 300.0, 1e-5),
        ("exp(abs(V)/20)", 1e3, 100.0, -10.0, 1e-3),
    ] {
        let r = |name: &str, a: &str, b: &str| {
            format!("{name} {a} {b} r={{{ohms}*({})}}", law.replace('V', &format!("v({a},{b})")))
        };
        let (r1, r3, r5) = (r("r1", "vdd", "b"), r("r3", "c", "d"), r("r5", "e", "0"));
        let (r2, r4) = (format!("r2 b c {wire}"), format!("r4 d e {wire}"));
        let option = format!(".option reltol={reltol}");
        let nodeset = format!(".nodeset v(b)={start} v(c)={start} v(d)={start} v(e)={start}");
        let noise = ".noise v(c) vdd dec 1 1k 1k";
        let run = run(&[&option, "vdd vdd 0 4", &r1, &r2, &r3, &r4, &r5, &nodeset, ".op", noise]);
        let v: Vec<f64> = ["b", "c", "d", "e"].iter().map(|n| signal(&run, 0, &format!("v({n})"))[0]).collect();
        // All carry the same current: the three have the same volts, and so have the wires.
        let (each, wires) = (v[3], v[0] - v[1]);
        close(3.0 * each + 2.0 * wires, 4.0, 1e-4, law);
        close(v[1] - v[2], each, 1e-4, law);
        let factor = match law.split('*').next().unwrap() {
            "1+3e-3" => 1.0 + 3e-3 * each.powi(3),
            "1+9e-3" => 1.0 + 9e-3 * each * each,
            "1+1e-6" => 1.0 + 1e-6 * each.powi(5),
            _ => (each / if law.ends_with("/5)") { 5.0 } else { 20.0 }).exp(),
        };
        close(each / (ohms * factor), wires / wire, 1e-3, law);
        assert!(run.warnings.is_empty(), "{:?}", run.warnings);
    }
}

/// 1 mA is more than it carries at any voltage, and so there is no operating point. 1e305 V is
/// none.
#[test]
fn a_current_that_a_resistor_cannot_carry_is_an_error() {
    let ends = |amps: &str| design(&[&format!("i1 0 a {amps}"), "r1 a 0 r={1k*(1+v(a)**2)}", ".op"]).run();
    close(signal(&ends("1n").unwrap(), 0, "v(a)")[0], 1e-6, 1e-6, "1 nA");
    let none = ends("1m").unwrap();
    assert!(none.error().is_some(), "{:?}", none.plots.first().map(|p| p.columns.clone()));
}

/// An open switch may have no end of ohms, and what it leaves alone keeps its voltage.
#[test]
fn an_open_switch_is_no_reason_to_search_again() {
    for law in ["1/(1-v(en))", "v(en)>0.5 ? 1e12 : 1", "v(en)>0.5 ? 1e15 : 1"] {
        let switch = format!("r1 a b r={{{law}}}");
        let run = run(&["va a 0 10", "ve en 0 1", &switch, "r2 b c 1m", "r3 c 0 1meg", ".op"]);
        assert!(signal(&run, 0, "v(c)")[0].abs() < 1.1e-5, "{law}");
        assert!(run.warnings.is_empty(), "{:?}", run.warnings);
    }
}
