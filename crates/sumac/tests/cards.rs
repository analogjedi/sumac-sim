/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The cards `.meas`, `.print` and `.four` of a deck. The values follow on paper: the sources are drawn
//! with straight lines, and the circuits are dividers.

use sumac::post::{line, Kind, Measured, Table, Values};
use sumac::{Control, Design, LoadOptions, Rules, Step};
use std::path::Path;

fn simulate(text: &str) -> (Step, Vec<String>) {
    let design = Design::parse(text, Path::new("deck.cir"), &LoadOptions::default()).unwrap();
    let outcome = design.simulate(&Rules::default(), &mut Control::default()).unwrap();
    assert_eq!(outcome.error().map(ToString::to_string), None);
    let [step] = <[Step; 1]>::try_from(outcome.steps).unwrap();
    (step, outcome.warnings)
}

/// Values and failures of the measurements in short.
fn lines(step: &Step) -> Vec<String> {
    step.measured.iter().map(line).collect()
}

fn value(step: &Step, name: &str) -> f64 {
    let found = step.measured.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("no measurement {name}"));
    found.value.unwrap_or_else(|| panic!("{name}: {:?}", found.why))
}

#[track_caller]
fn close(x: f64, expected: f64, part: f64) {
    assert!((x - expected).abs() <= part * expected.abs(), "{x} is not {expected}");
}

/// 0 V, 1 V, 0 V, 1 V, 0 V at 0 to 4 ms, over 1k.
const TRIANGLE: &str = "triangle
.param vdd=1.8 t0=1m
v1 a 0 pwl(0 0 1m 1 2m 0 3m 1 4m 0)
r1 a 0 1k
.tran 1m 4m
";

#[test]
fn measurements_of_a_transient_analysis() {
    let (step, warnings) = simulate(&format!(
        "{TRIANGLE}
.meas tran area INTEG v(a) from=0.55m to=1.25m
.measure tran mean avg v(a)
+ from=0.55m to=1.25m
.meas tran t1 when v(a)=0.3 fall=last
.meas tran gap trig v(a) val=0.3 rise=1 targ v(a) val='vdd/2' fall=2
.meas tran cur find i(v1) when v(a)=0.3
.meas tran res max i(r1)
.meas tran half find v(a) at='t0/2'
.meas tran pow max par('-v(a)*i(v1)')
.meas tran hot param='temper'
.end
"
    ));
    assert_eq!(warnings, ["deck.cir:13: the current for 'i(r1)' is that of the added source 'v_r1'"]);
    for (name, expected) in [
        ("area", 5.675e-4),
        ("mean", 5.675e-4 / 0.7e-3),
        ("t1", 3.7e-3),
        ("gap", 3.1e-3 - 0.3e-3),
        ("cur", -3e-4),
        ("res", 1e-3),
        ("half", 0.5),
        ("pow", 1e-3),
        ("hot", 27.0),
    ] {
        close(value(&step, name), expected, 1e-9);
    }
    // In the order of the deck.
    assert_eq!(step.measured.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), [
        "area", "mean", "t1", "gap", "cur", "res", "half", "pow", "hot"
    ]);
    assert_eq!(step.measured[3], Measured {
        name: "gap".into(),
        analysis: Kind::Tran,
        form: "trig-targ".into(),
        value: step.measured[3].value,
        at: None,
        from: None,
        to: None,
        trig: Some(0.3e-3),
        targ: Some(3.1e-3),
        why: None,
    });
}

#[test]
fn measurements_that_use_each_other() {
    let (step, warnings) = simulate(&format!(
        "{TRIANGLE}
.meas tran later param='twice*2'
.meas tran twice param='peak*2'
.meas tran peak max v(a)
.meas tran vdd max v(a)
.meas tran a1 param='vdd*2'
.meas tran a2 when par('2*v(a)')=vdd
.meas tran after find v(a) at='t9'
.meas tran t9 when v(a)=0.3
.meas tran bad when v(a)=5
.meas tran b1 param='bad+1'
.meas tran b2 param='b1+1'
.meas tran c1 param='c2+1'
.meas tran c2 param='c1+1'
.meas tran d param='nosuch+1'
.end
"
    ));
    assert_eq!(warnings, [""; 0]);
    for (name, expected) in [
        ("later", 4.0),
        ("twice", 2.0),
        // In `param=` the name means the result, elsewhere the parameter of 1.8, as in ngspice.
        ("a1", 2.0),
        ("a2", 0.9e-3),
        ("after", 0.3),
    ] {
        close(value(&step, name), expected, 1e-9);
    }
    assert_eq!(lines(&step)[8..], [
        "bad failed: v(a) never reaches 5 between 0 s and 4 ms",
        "b1 failed: it uses bad, which failed",
        "b2 failed: it uses b1, which failed",
        "c1 failed: it needs its own result, by way of c1, c2",
        "c2 failed: it needs its own result, by way of c1, c2",
        "d failed: there is no signal, parameter or constant 'nosuch'",
    ]);
}

#[test]
fn measurements_of_the_other_analyses() {
    // Divider by two, a low-pass of 1k and 159.155 nF (1 kHz) for the AC analysis, and the noise
    // of 1k with 1k beside it, which is that of 500 ohms.
    let (step, warnings) = simulate(
        "all kinds
v1 in 0 dc 1 ac 1
r1 in out 1k
r2 out 0 1k
r3 in f 1k
c3 f 0 159.1549431n
.dc v1 0 4 0.5
.ac lin 3 1k 3k
.noise v(out) v1 lin 11 1k 11k
.meas dc x1 when v(out)=1.2
.meas dc x2 find v(out) at=0.75
.meas ac low find vm(f) at=1k
.meas ac db find vdb(f) at=1k
.meas ac angle find vp(f) at=1k
.meas ac real find v(f) at=1k
.meas ac mid find vm(f) at=2.5k
.meas noise total integ onoise_spectrum
.meas noise dens avg onoise_spectrum
.meas noise sum param='onoise_total'
.meas noise per param='total/dens'
.end
",
    );
    close(value(&step, "x1"), 2.4, 1e-9);
    close(value(&step, "x2"), 0.375, 1e-9);
    let at = |ratio: f64| 1.0 / (1.0 + ratio * ratio).sqrt();
    close(value(&step, "low"), at(1.0), 1e-6);
    close(value(&step, "db"), -3.0103, 1e-5);
    close(value(&step, "angle"), -std::f64::consts::FRAC_PI_4, 1e-6);
    close(value(&step, "real"), 0.5, 1e-6);
    // By a straight line between the points at 2 kHz and 3 kHz.
    close(value(&step, "mid"), (at(2.0) + at(3.0)) / 2.0, 1e-6);
    // sqrt(4 k T R) at 27 degrees.
    let density = (4.0 * 1.380649e-23 * 300.15 * 500.0f64).sqrt();
    close(value(&step, "dens"), density, 1e-4);
    close(value(&step, "total"), density * 100.0, 1e-4);
    close(value(&step, "sum"), density * 100.0, 1e-4);
    close(value(&step, "per"), 100.0, 1e-9);
    assert_eq!(warnings, [
        "deck.cir:15: measurement 'real': 'v(f)' is complex and its real part was measured; vm(), vdb() and vp() give magnitude, decibels and phase"
    ]);
}

/// Every analysis of the kind is measured, and what it does not have is said.
#[test]
fn two_analyses_and_none() {
    let (step, warnings) = simulate(
        "two sweeps
v1 a 0 1
v2 b 0 1
r1 a b 1k
.dc v1 0 2 1
.dc v2 0 3 1
.meas dc top max v(b)
.meas dc twice param='top*2'
.meas dc twice2 param='twice*2'
.meas ac gain max vm(b)
.meas tran_cont x max v(b)
.meas dc y max v(c)
.meas dc z duty v(b)
.meas dcc vmax max v(b)
.meas dc w max v(b) goal=1
.end
",
    );
    assert_eq!(lines(&step), [
        "top = 1.000000e+00  at 0.000000e+00",
        "twice = 2.000000e+00",
        "twice2 = 4.000000e+00",
        "y failed: there is no node 'c'",
        "z failed: the form 'duty' is not known",
        "w = 1.000000e+00  at 0.000000e+00",
        "top = 3.000000e+00  at 3.000000e+00",
        "twice = 6.000000e+00",
        "twice2 = 1.200000e+01",
        "y failed: there is no node 'c'",
        "z failed: the form 'duty' is not known",
        "w = 3.000000e+00  at 3.000000e+00",
        "gain failed: the deck runs no AC analysis",
        "x failed: measurements on 'tran_cont' are not built; there are tran, ac, dc and noise",
    ]);
    assert_eq!(warnings, [
        "deck.cir:14: '.meas': name the analysis first, tran, ac, dc or noise, not 'dcc'",
        "deck.cir:15: measurement 'w': GOAL has no effect: nothing is optimised here",
    ]);
}

/// A card without an analysis holds for all that the deck runs, as in LTspice.
#[test]
fn cards_without_an_analysis() {
    let (step, warnings) = simulate(&format!(
        "{TRIANGLE}
r2 a b 1k
r3 b 0 1k
.dc v1 0 3 1
.meas top max v(b)
.meas twice param 2*top
.meas tran half avg v(b) trig v(b)=0.25 rise=1 targ v(b)=0.25 rise=2
.end
"
    ));
    assert_eq!(warnings, [""; 0]);
    assert_eq!(lines(&step), [
        "top = 5.000000e-01  at 1.000000e-03",
        "twice = 1.000000e+00",
        "half = 2.500000e-01  from 5.000000e-04 to 2.500000e-03",
        "top = 1.500000e+00  at 3.000000e+00",
        "twice = 3.000000e+00",
    ]);
    let (step, _) = simulate("t\nv1 a 0 1\nr1 a 0 1k\n.op\n.meas top max v(a)\n.end\n");
    assert_eq!(lines(&step), ["top failed: the deck runs no transient analysis"]);
}

/// The functions of the deck, with its parameters, in every place where an expression may stand.
#[test]
fn functions_of_the_deck() {
    let (step, warnings) = simulate(&format!(
        "{TRIANGLE}
.func half(x) = x/2
.func deep(x) {{half(half(x))*k}}
.func larger(p, q) {{p > q ? p : q && 1}}
.func both() {{v(a)+v(b)}}
.func again(x) {{again(x)+1}}
.param k=4 unused=7
r2 a b 1k
r3 b 0 1k
.save v(b)
.print tran {{half(v(a))}}
.four 1k 'half(v(a))'
.meas tran m1 max par('deep(v(b))')
.meas tran m2 param='larger(2,1)+larger(1,3)+max(half(6))'
.meas tran m3 max par('both()')
.meas tran m4 when v(a)='half(1)' cross='half(8)'
.meas tran m5 param='half(1,2)'
.meas tran m6 param='again(1)'
.end
"
    ));
    assert_eq!(warnings, [""; 0]);
    assert_eq!(lines(&step), [
        "m1 = 5.000000e-01  at 1.000000e-03",
        "m2 = 6.000000e+00",
        "m3 = 1.500000e+00  at 1.000000e-03",
        "m4 = 3.500000e-03",
        "m5 failed: the function half() takes 1 argument, not 2",
        "m6 failed: in the function again: the expression is nested too deep; does a function call itself?",
    ]);
    assert_eq!(columns(&step.tables[0])[1], ("{half(v(a))}", vec![0.0, 0.5, 0.0, 0.5, 0.0]));
    assert_eq!(step.fourier[0].signal, "'half(v(a))'");
}

/// What cards look at is recorded beside what `.save` says.
#[test]
fn what_cards_look_at_is_recorded() {
    let (step, _) = simulate(&format!("{TRIANGLE}r2 a b 1k\nr3 b 0 1k\n.save i(v1)\n.meas tran x max v(b)\n.end\n"));
    let names: Vec<_> = step.run.unwrap().plots[0].info.signals.iter().map(|s| s.name.clone()).collect();
    assert_eq!(names, ["time", "i(v1)", "v(b)"]);
    assert_eq!(step.measured[0].value, Some(0.5));
}

fn columns(table: &Table) -> Vec<(&str, Vec<f64>)> {
    let numbers = |v: &Values| match v {
        Values::Real(v) => v.clone(),
        Values::Complex(v) => v.iter().flatten().copied().collect(),
    };
    table.columns.iter().map(|c| (c.name.as_str(), numbers(&c.values))).collect()
}

#[test]
fn printed_tables() {
    let deck = "tables
.param k=10
v1 a 0 dc 2 ac 2 pwl(0 0 1m 1 2m 0)
r1 a b 1k
r2 b 0 1k
.op
.dc v1 0 2 1
.tran 0.75m 2m
.ac lin 2 1 2
.print op v(b) i(v1)
.print dc v(a,b)
.print tran v(a) half=par('v(a)/2') k
.print tran v(b) v(nosuch) other
.print ac v(b) vdb(b)
.print noise onoise_spectrum
.print v(a)
.end
";
    let (step, warnings) = simulate(deck);
    let tables: Vec<_> = step.tables.iter().map(|t| (t.title.as_str(), t.analysis)).collect();
    assert_eq!(tables, [Kind::Op, Kind::Dc, Kind::Tran, Kind::Tran, Kind::Ac].map(|k| ("tables", k)));
    assert_eq!(columns(&step.tables[0]), [("v(b)", vec![1.0]), ("i(v1)", vec![-1e-3])]);
    assert_eq!(columns(&step.tables[1]), [("v(v-sweep)", vec![0.0, 1.0, 2.0]), ("v(a,b)", vec![0.0, 0.5, 1.0])]);
    // On the print step.
    let on_step = columns(&step.tables[2]);
    assert_eq!(on_step.iter().map(|c| c.0).collect::<Vec<_>>(), ["time", "v(a)", "half", "k"]);
    for (column, expected) in on_step.iter().zip([[0.0, 0.75e-3, 1.5e-3], [0.0, 0.75, 0.5], [0.0, 0.375, 0.25], [10.0; 3]]) {
        assert_eq!(column.1.len(), 3);
        column.1.iter().zip(expected).for_each(|(x, e)| close(*x, e, 1e-12));
    }
    assert_eq!(columns(&step.tables[3]).iter().map(|c| c.0).collect::<Vec<_>>(), ["time", "v(b)"]);
    assert_eq!(columns(&step.tables[4])[1], ("v(b)", vec![1.0, 0.0, 1.0, 0.0]));
    assert_eq!(warnings, [
        "deck.cir:13: cannot record 'v(nosuch)': there is no node 'nosuch'",
        "deck.cir:13: '.print': other is left out: there is no signal, parameter or constant 'other'",
        "deck.cir:15: '.print': the deck runs no noise analysis",
        "deck.cir:16: '.print': it prints nothing, because 'v(a)' is not an analysis: op, dc, ac, tran, noise, tf, sens or pz comes first",
    ]);
}

/// A step is a wish for the table. Without one the rows are those of the analysis.
#[test]
fn tables_of_noise_and_without_a_step() {
    let (step, warnings) = simulate(
        "noise
v1 a 0 dc 1 ac 1
r1 a b 1k
r2 b 0 1k
.noise v(b) v1 lin 2 1 2
.tran 1m
.print noise onoise_spectrum onoise_total v(inoise_total)
.print tran v(b)
.end
",
    );
    assert_eq!(warnings, [""; 0]);
    let [spectrum, total, tran] = &step.tables[..] else { panic!("{} tables", step.tables.len()) };
    assert_eq!((spectrum.analysis, columns(spectrum).len()), (Kind::Noise, 2));
    assert_eq!(total.analysis, Kind::NoiseTotal);
    assert_eq!(columns(total).iter().map(|c| c.0).collect::<Vec<_>>(), ["onoise_total", "v(inoise_total)"]);
    let rows = step.run.as_ref().unwrap().plots[2].points();
    assert_eq!(columns(tran)[0].1.len(), rows);
}

/// The triangle has 0.5 V in the middle and 4 / (n pi)^2 at each odd multiple of 500 Hz.
#[test]
fn harmonics() {
    let (step, warnings) = simulate(&format!(
        "{TRIANGLE}.param f0=500
.four f0 v(a) 2*i(v1) v(nowhere) 10
.four 100 v(a)
.four 1k
.end
"
    ));
    assert_eq!(
        warnings,
        [
            "deck.cir:7: '.four': v(nowhere) is left out: there is no node 'nowhere'",
            "deck.cir:7: '.four': 10 is left out: it is a number, and no signal",
            "deck.cir:8: '.four': v(a) is left out: the analysis lasts 4 ms, which is less than the 10 ms it takes",
            "deck.cir:9: '.four': no signal follows the frequency '1k'",
        ]
    );
    assert_eq!(step.fourier.iter().map(|f| f.signal.as_str()).collect::<Vec<_>>(), ["v(a)", "2*i(v1)"]);
    let [voltage, current] = &step.fourier[..] else { panic!("two signals") };
    close(voltage.harmonics[0].magnitude, 0.5, 1e-12);
    for (v, i) in voltage.harmonics.iter().zip(&current.harmonics).skip(1) {
        let n = v.number as f64;
        close(v.frequency, 500.0 * n, 1e-12);
        if v.number % 2 == 1 {
            // It starts at its lowest point, a quarter before it rises through its middle.
            let expected = 4.0 / (n * std::f64::consts::PI).powi(2);
            close(v.magnitude, expected, 1e-9);
            close(v.phase, -90.0, 1e-9);
            close(i.magnitude, expected * 2e-3, 1e-9);
            close(i.phase, 90.0, 1e-9);
        } else {
            assert!(v.magnitude < 1e-12, "{v:?}");
        }
    }
    let (step, warnings) = simulate("t\nv1 a 0 1\n.op\n.four 1k v(a)\n");
    assert_eq!((step.fourier.len(), warnings), (0, vec!["deck.cir:4: '.four': the deck runs no transient analysis".to_string()]));
}
