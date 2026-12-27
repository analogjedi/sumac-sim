/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What a user reads who has a VBIC transistor in his netlist: whole lines and exit statuses.

use sumac::{Design, LoadOptions};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Run a circuit with one transistor `q1` of the model `m1`. Returns the exit status and the
/// lines on standard error, without the place in the file that some begin with.
fn run(card: &str, device: &str, more: &str) -> (Option<i32>, Vec<String>, String) {
    let name = std::thread::current().name().unwrap().replace("::", "-");
    let deck = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-{name}.cir", std::process::id()));
    let text = format!("one transistor\n.model m1 npn {card}\nq1 c b {device}\nvc c 0 2\nvb b 0 dc 0.8 ac 1\n{more}\n.op\n.end\n");
    std::fs::write(&deck, text).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_sumac")).arg("run").arg(&deck).output().unwrap();
    std::fs::remove_file(&deck).unwrap();
    let place = format!("{}:", deck.display());
    let line = |l: &str| match l.split_once(&place) {
        Some((before, after)) => format!("{before}{}", after.split_once(": ").unwrap().1),
        None => l.to_string(),
    };
    let lines = String::from_utf8(o.stderr).unwrap().lines().map(line).collect();
    (o.status.code(), lines, String::from_utf8(o.stdout).unwrap())
}

/// C15: one circuit for each refusal.
#[test]
fn c15_refusals() {
    for (card, device, line) in [
        (
            "level=11",
            "0 m1",
            "error: q1: model 'm1' has level=11, which is not supported: that is VBIC 1.3 as Xyce numbers it; VBIC 1.2 is \
             level 4 or 9",
        ),
        ("level=2", "0 m1", "error: q1: model 'm1' has level=2, which is not supported"),
        ("level=4 abk=0", "0 m1", "error: q1: parameter 'abk' of model 'm1': VBIC 1.3 is not supported"),
        ("level=9 vers=1.3", "0 m1", "error: q1: parameter 'vers' of model 'm1': VBIC 1.3 is not supported"),
        (
            "level=4 selft=2",
            "0 m1",
            "error: q1: parameter 'selft' of model 'm1': a value other than 0 and 1 is not supported",
        ),
        (
            "level=9 bf=100",
            "0 m1",
            "error: q1: model 'm1' has an unknown parameter 'bf': it belongs to the Gummel-Poon model, level 1, and this \
             card has level=9",
        ),
        (
            "ibei=1e-18",
            "0 m1",
            "error: q1: model 'm1' has an unknown parameter 'ibei': it belongs to the VBIC model, which needs level=4",
        ),
        ("level=4 bogus=1", "0 m1", "error: q1: model 'm1' has an unknown parameter 'bogus'"),
        (
            "level=1",
            "0 0 dt m1",
            "error: q1: a fifth node, for temperature, needs a VBIC model, level 4 or 9; model 'm1' is not one",
        ),
        ("level=2 rth=3", "0 0 dt m1", "error: q1: model 'm1' has level=2, which is not supported"),
        ("level=4 re=-1", "0 m1", "error: q1: parameter 're' of model 'm1': a negative resistance is not supported"),
        ("level=4 is=0", "0 m1", "error: q1: is of model 'm1' is 0, but must be positive"),
        (
            "level=4 mc=1",
            "0 m1",
            "error: q1: parameter 'mc' of model 'm1': the value 1 is not supported, it must be between 0 and 1",
        ),
        (
            "level=4",
            "0 m1 icvbe=0.6",
            "error: q1: initial voltages are not supported here; set them on the nodes with .ic",
        ),
    ] {
        let (status, lines, _) = run(card, device, "");
        assert_eq!((status, lines), (Some(1), vec![line.to_string()]), "{card}, q1 c b {device}");
    }
}

/// N1t with the whole program: without any voltage the noise at the output is `4kT` times the
/// real part of the impedance there, which the same netlist finds with a current of 1 A.
#[test]
fn n1_without_a_voltage_the_noise_is_that_of_the_impedance() {
    let deck = "noise at rest\n.model n npn level=4 is=1e-6 ibei=1e-6 wbe=0.6 ibci=1e-6 isp=1e-6 ibeip=1e-6 ibcip=1e-6 rcx=3k \
                rci=4k rbx=2k rbi=5k re=2k rs=3k rbp=4k cje=1p cjc=2p cjep=1p cjcp=3p kfn=1e-10 afn=1.3\n\
                q1 c b e s n area=2 m=2\nr1 c 0 20k\nr2 b in 30k\nr3 e 0 25k\nr4 s 0 40k\nvin in 0 0\ni1 0 c dc 0 ac 1\n\
                .options gmin=1e-18\n.temp 60\n.ac dec 1 1 1g\n.noise v(c) vin dec 1 1 1g\n.end\n";
    let run = Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    let column = |name: &str| run.plots.iter().find_map(|p| p.signal(name)).unwrap().to_vec();
    let (impedance, density) = (column("v(c)"), column("onoise_spectrum"));
    assert_eq!((impedance.len(), density.len()), (20, 10));
    for (z, seen) in impedance.chunks(2).zip(density) {
        let want = 4.0 * 1.38064852e-23 * 333.15 * z[0];
        assert!((seen * seen / want - 1.0).abs() < 1e-6, "{:e} instead of {want:e} V^2/Hz", seen * seen);
    }
}

/// C21, W1: one warning, status 0, and the currents of a cold transistor.
#[test]
fn c21_a_thermal_resistance_without_a_thermal_node() {
    let (status, lines, hot) = run("level=4 rth=300", "0 m1", "q2 c b 0 m1");
    let words = "warning: model 'm1' has rth = 300 K/W, but 2 of its transistors have no fifth node (the first is q1): they \
                 do not heat themselves, as in ngspice 47. A fifth node, on which nothing else need hang, lets them";
    assert_eq!((status, lines), (Some(0), vec![words.to_string()]));
    let (status, lines, cold) = run("level=4 rth=0", "0 m1", "q2 c b 0 m1");
    assert_eq!((status, lines), (Some(0), vec![]));
    assert_eq!(hot, cold);
}

/// C1: three nodes mean that the substrate is at ground.
#[test]
fn c1_three_nodes() {
    let card = "level=4 isp=1e-17 ibcip=1e-18 rs=20 cjcp=1e-14";
    let ((_, _, three), (_, _, four)) = (run(card, "0 m1", ""), run(card, "0 0 m1", ""));
    assert!(three.contains("i(vc)"), "{three}");
    assert_eq!(three, four);
}

/// C5 where the layer of the collector has eaten the whole base: a ten-thousandth of its width is
/// left, and the current is 10,000 times that of a base without a layer. The currents are those
/// of ngspice 47 at the same tolerances.
#[test]
fn c5_a_base_punched_through() {
    let rows = Rows::of(
        "punched through\n.model x npn level=4 is=1e-16 ibei=1e-19 vef=2 mc=0.1 cjc=1e-14\nvc c 0 0\nvb b 0 0.4\nq1 c b 0 0 x\n\
         .options reltol=1e-9 abstol=1e-18 vntol=1e-12 gmin=1e-15\n.dc vc 4 6 2\n.end\n",
    );
    for (ours, theirs) in rows.get("i(vc)").iter().zip([-5.20375547e-6, -5.20387768e-6]) {
        assert!((ours / theirs - 1.0).abs() < 1e-7, "{ours:e} and {theirs:e} A");
    }
    assert_eq!(rows.get("i(vc)").len(), 2);
}

/// C9: with `td` the forward part of the collector current goes through
/// `1 / (1 + s td + (s td)^2 / 3)`, a filter that is known without any simulator.
#[test]
fn c9_the_delay_is_the_filter_it_should_be() {
    let current = |card: &str| {
        let deck = format!(
            "delay\n.model n npn level=4 {card}\nq1 c b 0 n\nvc c 0 2\nvb b 0 dc 0.7 ac 1\n\
             .options reltol=1e-9 gmin=1e-15\n.ac dec 4 1g 1000g\n.end\n"
        );
        let run = Design::parse(&deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
        assert!(run.error().is_none(), "{:?}", run.error());
        let plot = &run.plots[0];
        let frequencies: Vec<f64> = plot.columns[0].iter().step_by(2).copied().collect();
        (frequencies, plot.signal("i(vc)").unwrap().to_vec())
    };
    let (frequencies, plain) = current("");
    let (_, delayed) = current("td=2e-12");
    assert_eq!(frequencies.len(), 13);
    for (k, f) in frequencies.iter().enumerate() {
        let x = 2.0 * std::f64::consts::PI * f * 2e-12;
        // The denominator of the filter, times what came out, is what went in.
        let (re, im) = (1.0 - x * x / 3.0, x);
        let (a, b) = (delayed[2 * k], delayed[2 * k + 1]);
        let back = [a * re - b * im, a * im + b * re];
        for part in 0..2 {
            let off = (back[part] - plain[2 * k + part]).abs() / plain[2 * k].abs();
            assert!(off < 1e-6, "{f:e} Hz: {back:?} instead of {:?}", &plain[2 * k..2 * k + 2]);
        }
    }
}

/// The deck of the tests of the model, whose cards are used here.
const DECK: &str = include_str!("../../sumac-models/tests/ngspice/vbic.cir");

/// The card `steady` of that deck, with a thermal resistance and what is given.
fn hot(more: &str) -> String {
    let text = DECK.replace("\n+", " ");
    let line = text.lines().find(|l| l.starts_with(".model steady ")).unwrap();
    let own = ["rth=", "cth=", "selft=", "dtemp="];
    let words = line.split_whitespace().skip(3).filter(|w| !own.iter().any(|o| w.starts_with(o)));
    format!("{} {more}", words.collect::<Vec<_>>().join(" "))
}

/// The columns of the first plot, and why the run ended early.
struct Rows {
    plot: sumac::Plot,
    error: Option<String>,
}

/// Why an operating point is not found, which leaves no plot behind.
fn refused(text: &str) -> String {
    let run = Design::parse(text, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    run.error().unwrap().to_string()
}

impl Rows {
    fn of(text: &str) -> Rows {
        let mut run = Design::parse(text, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
        let error = run.error().map(|e| e.to_string());
        Rows { plot: run.plots.remove(0), error }
    }
    fn get(&self, name: &str) -> &[f64] {
        self.plot.signal(name).unwrap_or_else(|| panic!("no {name}"))
    }
    /// H11: at every row the rise is `rth` times the power that the terminals take in.
    fn balanced(&self, rth: f64, within: f64) {
        let of = |v: &str| self.get(&format!("v({v})")).iter().zip(self.get(&format!("i(v{v})"))).map(|(v, i)| -v * i);
        let power: Vec<f64> = of("c").zip(of("b")).map(|(c, b)| c + b).collect();
        for (k, (rise, power)) in self.get("v(dt)").iter().zip(power).enumerate() {
            assert!((rise - rth * power).abs() <= within * rise.abs() + 1e-12, "row {k}: {rise} K at {power} W");
        }
    }
}

/// A transistor with sources at the collector and the base.
fn stage(card: &str, kind: &str, temp: f64, more: &str) -> String {
    let sign = if kind == "pnp" { "-" } else { "" };
    format!(
        "warm\n.model x {kind} {card}\nvc c 0 {sign}3\nvb b 0 {sign}0.85\n.temp {temp}\n\
         .options reltol=1e-9 vntol=1e-11 abstol=1e-16 gmin=1e-15\n{more}\n.end\n"
    )
}

/// H10, H11, H12: the printed rise is `rth` times the printed power, and the currents are those
/// of a transistor without self-heating that is as warm.
#[test]
fn h11_h12_the_rise_is_the_power_and_the_temperature() {
    for temp in [-40.0, 27.0, 125.0] {
        for kind in ["npn", "pnp"] {
            let sweep = if kind == "npn" { ".dc vb 0.6 1.0 0.1" } else { ".dc vb -0.6 -1.0 -0.1" };
            let rows = Rows::of(&stage(&hot("rth=300 cth=1e-11"), kind, temp, &format!("q1 c b 0 0 dt x\n{sweep}")));
            assert_eq!(rows.error, None);
            assert_eq!(rows.get("v(dt)").len(), 5);
            rows.balanced(300.0, 1e-7);
            assert!(rows.get("v(dt)")[4] > 9.0, "{:?}", rows.get("v(dt)"));
            for k in 0..5 {
                let more = format!("q1 c b 0 0 x dtemp={:e}\n{sweep}", rows.get("v(dt)")[k]);
                let cold = Rows::of(&stage(&hot(""), kind, temp, &more));
                for name in ["i(vc)", "i(vb)"] {
                    let (a, b) = (rows.get(name)[k], cold.get(name)[k]);
                    assert!((a - b).abs() < 1e-6 * b.abs(), "{name} at {temp} C: {a:e} and {b:e}");
                }
            }
        }
    }
}

/// H10, H13: a transistor that does not heat itself leaves its fifth node to 1 W/K, so that a
/// node with nothing else on it is no error, and 1 uA into it make 1 uV.
#[test]
fn h13_a_node_without_heat() {
    for (more, rise) in [("", 0.0), ("i1 0 dt 1u", 1e-6)] {
        for card in ["level=4 rth=0", "level=4 rth=300 selft=0"] {
            let of = |node: &str, more: &str| {
                Rows::of(&stage(card, "npn", 27.0, &format!("q1 c b 0 0 {node} x area=2 m=3\n{more}\n.op")))
            };
            let (five, four) = (of("dt", more), of("", ""));
            assert_eq!(five.get("v(dt)"), [rise]);
            assert_eq!(five.get("i(vc)"), four.get("i(vc)"));
        }
    }
}

/// H13: a source on the node gives the rise, takes the power that the thermal resistance does
/// not, and the transistor is as warm as the source says.
#[test]
fn h13_a_source_gives_the_rise() {
    let hot_one = Rows::of(&stage(&hot("rth=300"), "npn", 27.0, "q1 c b 0 0 dt x\nvt dt 0 20\n.op"));
    let cold = Rows::of(&stage(&hot(""), "npn", 27.0, "q1 c b 0 0 x dtemp=20\n.op"));
    let [c, b, t] = ["i(vc)", "i(vb)", "i(vt)"].map(|n| hot_one.get(n)[0]);
    let near = |a: f64, b: f64, within: f64| assert!((a - b).abs() <= within * b.abs(), "{a:e} and {b:e}");
    near(c, cold.get("i(vc)")[0], 1e-9);
    near(b, cold.get("i(vb)")[0], 1e-9);
    near(t, -3.0 * c - 0.85 * b - 20.0 / 300.0, 1e-9);
    // And a resistor beside the thermal resistance halves it.
    let beside = Rows::of(&stage(&hot("rth=300"), "npn", 27.0, "q1 c b 0 0 dt x\nrt dt 0 300\n.op"));
    beside.balanced(150.0, 1e-7);
}

/// H14: after a step of the collector voltage the rise follows with the time constant
/// `rth * cth`, or `rth` times 1e-12 J/K if the card has no `cth`. At so little power the
/// temperature does not act back.
#[test]
fn h14_the_thermal_time_constant() {
    for (cth, tau) in [("cth=1e-11", 3e-9), ("", 3e-10)] {
        let card = hot(&format!("rth=300 {cth}"));
        let deck = stage(&card, "npn", 27.0, &format!("q1 c b 0 0 dt x\n.tran {:e} {:e}", tau / 100.0, 13.0 * tau))
            .replace("vc c 0 3", &format!("vc c 0 pwl(0 3 {tau:e} 3 {:e} 3.5)", 1.001 * tau))
            .replace("vb b 0 0.85", "vb b 0 0.65")
            .replace("reltol=1e-9 vntol=1e-11", "reltol=1e-6 vntol=1e-10");
        let rows = Rows::of(&deck);
        assert_eq!(rows.error, None);
        let (time, rise) = (&rows.plot.columns[0], rows.get("v(dt)"));
        // The edge itself heats the transistor too, because it charges its capacitances.
        let last = rise[rise.len() - 1];
        let first = time.iter().position(|t| *t > 1.1 * tau).unwrap();
        let far = |k: usize| (rise[k] - last).abs() / (rise[first] - last).abs();
        let reaches = |part: f64| {
            let k = (first..rise.len()).find(|k| far(*k) < part).unwrap();
            time[k - 1] + (time[k] - time[k - 1]) * (far(k - 1) - part) / (far(k - 1) - far(k))
        };
        for parts in 1..=3 {
            let constant = (reaches((-parts as f64).exp()) - time[first]) / parts as f64;
            assert!((constant / tau - 1.0).abs() < 0.01, "{constant:e} s instead of {tau:e} s");
        }
    }
}

/// H14: far below `1 / (rth * cth)` the output conductance is the slope of the currents that
/// a sweep finds, with the temperature following; far above it is that of a transistor that
/// stays as warm as it is.
#[test]
fn h14_the_output_conductance() {
    let body = "q1 c b 0 0 dt x\n";
    let card = hot("rth=300 cth=1e-7");
    let ac = stage(&card, "npn", 27.0, &format!("{body}.ac lin 1 1 1")).replace("vc c 0 3", "vc c 0 dc 3 ac 1");
    let slow = Rows::of(&ac).get("i(vc)")[0];
    let sweep = Rows::of(&stage(&card, "npn", 27.0, &format!("{body}.dc vc 2.999 3.0015 0.001")));
    let i = sweep.get("i(vc)");
    let slope = (i[2] - i[0]) / 0.002;
    assert!((slow / slope - 1.0).abs() < 1e-5, "{slow:e} and {slope:e} S");
    let rise = sweep.get("v(dt)")[1];
    let still = |text: &str| Rows::of(&text.replace("lin 1 1 1", "lin 1 1e6 1e6")).get("i(vc)")[0];
    let cold = stage(&hot(""), "npn", 27.0, &format!("q1 c b 0 0 x dtemp={rise:e}\n.ac lin 1 1 1"));
    let (fast, cold) = (still(&ac), still(&cold.replace("vc c 0 3", "vc c 0 dc 3 ac 1")));
    assert!((fast / cold - 1.0).abs() < 1e-3 && (slow / fast - 1.0).abs() > 0.1, "{slow:e}, {fast:e} and {cold:e} S");
}

/// H15: with 300, 1,000 and 3,000 K/W every point is found from 0.5 V to 1.0 V, at which the
/// transistor is up to 445 K warmer, with a voltage or a current at the base, and for a pnp.
/// The long form in `tests/vbic` counts the solutions at other temperatures as well.
#[test]
fn h15_finds_every_point_inside_the_range() {
    for rth in [300.0, 1000.0, 3000.0] {
        for (kind, sign) in [("npn", ""), ("pnp", "-")] {
            let card = hot(&format!("rth={rth}"));
            let sweep = format!("q1 c b 0 0 dt x\n.dc vb {sign}0.5 {sign}1.0 {sign}0.01");
            let rows = Rows::of(&stage(&card, kind, 27.0, &sweep));
            assert_eq!((rows.error.clone(), rows.get("v(dt)").len()), (None, 51), "{rth} K/W");
            rows.balanced(rth, 1e-7);
            assert!(rows.get("v(dt)").iter().all(|t| (0.0..473.0).contains(t)));
            let driven = stage(&card, kind, 27.0, &format!("q1 c b 0 0 dt x\n.dc ib {sign}1u {sign}21u {sign}1u"))
                .replace(&format!("vb b 0 {sign}0.85"), "ib 0 a 0\nvb a b 0");
            let rows = Rows::of(&driven);
            assert_eq!((rows.error.clone(), rows.get("v(dt)").len()), (None, 21), "{rth} K/W");
            for (k, rise) in rows.get("v(dt)").iter().enumerate() {
                let power = -rows.get("v(c)")[k] * rows.get("i(vc)")[k] + rows.get("v(b)")[k] * rows.get("i(vb)")[k];
                assert!((rise - rth * power).abs() < 1e-7 * rise, "{rise} K at {power} W");
            }
        }
    }
}

const HELD: &str = "is held at 500 \u{b0}C, the end of the range of its model (-100 \u{b0}C to 500 \u{b0}C): the transistor \
                    runs away thermally, or its thermal resistance or the source on its thermal node asks for more";

/// H16: where there is no solution the run stops, and says at which transistor. What it has
/// written until then balances.
#[test]
fn h16_a_thermal_runaway_stops_and_says_so() {
    for (rth, reaches) in [(10_000.0, 20), (30_000.0, 15), (100_000.0, 10)] {
        let card = hot(&format!("rth={rth}"));
        let rows = Rows::of(&stage(&card, "npn", 27.0, "q1 c b 0 0 dt x\n.dc vb 0.5 1.0 0.01"));
        assert!((reaches..50).contains(&rows.get("v(dt)").len()), "{} rows", rows.get("v(dt)").len());
        rows.balanced(rth, 1e-6);
        let error = rows.error.unwrap();
        assert!(error.contains("operating point did not converge") && error.ends_with(&format!(". q1 {HELD}")), "{error}");
    }
    // At 125 C and with 3,400 K/W the solution at 0.96 V would be 376 K warmer, beyond the
    // range. With 5,000 K/W there is none at 0.73 V, and the search for one overflows.
    for (rth, most) in [(3400.0, 46), (5000.0, 23)] {
        let rows = Rows::of(&stage(&hot(&format!("rth={rth}")), "npn", 125.0, "q1 c b 0 0 dt x\n.dc vb 0.5 1.0 0.01"));
        let (rise, error) = (rows.get("v(dt)"), rows.error.as_ref().unwrap());
        assert!(rise.len() == most && rise.iter().all(|t| *t <= 375.0), "{} rows to {:?}", rise.len(), rise.last());
        assert!(error.ends_with(&format!(". q1 {HELD}")), "{error}");
        rows.balanced(rth, 1e-6);
    }
    // At a high voltage the attempts end in a matrix without a solution or in no number at all.
    // Neither is what is wrong, and a resistor somewhere, as the first would advise, is no cure.
    for (temp, volts, rth, base) in [(27.0, 100, 3000.0, 0.85), (125.0, 100, 10_000.0, 0.75)] {
        let text = stage(&hot(&format!("rth={rth}")), "npn", temp, "q1 c b 0 0 dt x\n.op");
        let text = text.replace("vc c 0 3\nvb b 0 0.85", &format!("vc c 0 {volts}\nvb b 0 {base}"));
        let error = refused(&text);
        assert!(error.contains("did not converge") && error.ends_with(&format!(". q1 {HELD}")), "{error}");
    }
    // Half of the attempts go astray to the cold end here, but heat never made anything cold.
    let card = "level=4 is=5e-17 ibei=5e-19 ibci=8e-18 rcx=30 rci=20 rbx=10 rbi=20 rbp=150 rs=40 isp=2e-16 wsp=0.4 nfp=1.02 \
                ikp=5e-5 ibeip=3e-18 ibenp=2e-17 ibcip=4e-18 ibcnp=5e-16 isrr=0.8 ikr=2e-3 rth=3000";
    for kind in ["npn", "pnp"] {
        let sign = if kind == "npn" { "" } else { "-" };
        let text = format!("runaway\n.model x {kind} {card}\nvc c 0 {sign}5\nvb b 0 {sign}1\nq1 c b 0 0 dt x\n.temp -40\n.op\n.end\n");
        let error = refused(&text);
        assert!(error.ends_with(&format!(". q1 {HELD}")), "{error}");
    }
    // A circuit that has no unique solution for a reason of its own still says so.
    let error = refused(&stage(&hot("rth=300"), "npn", 27.0, "q1 c b 0 0 dt x\nv2 c 0 3\n.op"));
    assert!(error.contains("vc and v2 are in parallel"), "{error}");
    // The transistor grows warm until it leaves the range.
    let card = hot("rth=100000 cth=1e-11");
    let into = stage(&card, "npn", 27.0, "q1 c b 0 0 dt x\n.tran 10n 100u").replace("vb b 0 0.85", "vb b 0 pwl(0 0.5 1n 0.85)");
    let rows = Rows::of(&into);
    let error = rows.error.as_ref().unwrap();
    assert!(error.contains("time step too small") && error.ends_with(&format!(". q1 {HELD}")), "{error}");
    let rise = rows.get("v(dt)");
    assert!(rise[rise.len() - 1] > 400.0 && rise.iter().all(|t| *t <= 473.0), "{:?}", rise.last());
}

/// H16, R11 as a user reads them: the lines on standard error and the exit status.
#[test]
fn h16_the_words_of_a_stop() {
    let (status, lines, _) = run("level=4 is=1e-17 rth=300", "0 0 dt m1", "vt dt 0 600");
    let what = "error: op: operating point did not converge; still changing:";
    assert_eq!((status, lines.len()), (Some(1), 1), "{lines:?}");
    assert!(lines[0].starts_with(what) && lines[0].ends_with(&format!(". q1 {HELD}")), "{lines:?}");
    let (status, lines, _) = run("level=4 is=1e-17 rth=300", "0 0 dt m1", "vt dt 0 -200");
    let cold = HELD.replace("held at 500", "held at -100");
    assert_eq!(status, Some(1));
    assert!(lines[0].ends_with(&format!(". q1 {cold}")), "{lines:?}");
    // Not every failure is a matter of heat.
    let (status, lines, _) = run("level=4 is=1e-17 rth=300", "0 0 dt m1", "b1 n 0 v=v(n)+1");
    assert_eq!(status, Some(1));
    assert!(!lines[0].contains("is held at"), "{lines:?}");
}
