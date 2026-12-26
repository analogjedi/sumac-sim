/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Every form of a measurement on curves drawn with straight lines, whose values follow on
//! paper.

mod common;

use common::{Bench, Column, Plot};
use sumac_post::{lacks_analysis, line, parse_measure, Kind, Measured, Row};
use std::f64::consts::PI;

/// 0 V, up to 1 V at 1 ms, down, up again and down to 0 V at 4 ms; a row at each corner only.
fn triangle() -> Bench {
    let plot = Plot::new("tran1", Kind::Tran)
        .real("time", "s", &[0.0, 1e-3, 2e-3, 3e-3, 4e-3])
        .real("v(1)", "V", &[0.0, 1.0, 0.0, 1.0, 0.0])
        .real("i(v1)", "A", &[0.0, -1e-3, 0.0, -1e-3, 0.0])
        .real("v(half)", "V", &[0.5; 5])
        .real("v(vdd)", "V", &[3.0; 5]);
    let parameters = [("vdd", 1.8), ("t0", 1e-3)].map(|(n, v)| (n.to_string(), v)).to_vec();
    Bench { plots: vec![plot], parameters, ..Bench::default() }
}

fn measure(words: &str, bench: &Bench) -> Measured {
    parse_measure(words).unwrap().measure(bench)
}

fn value(words: &str, bench: &Bench) -> f64 {
    let m = measure(words, bench);
    m.value.unwrap_or_else(|| panic!("{words}: {}", m.why.unwrap()))
}

fn why(words: &str, bench: &Bench) -> String {
    let m = measure(words, bench);
    assert_eq!((m.value, m.at, m.from, m.to, m.trig, m.targ), (None, None, None, None, None, None), "{words}");
    m.why.unwrap()
}

#[track_caller]
fn close(x: f64, expected: f64) {
    assert!((x - expected).abs() <= 1e-12 * expected.abs().max(1e-3), "{x} is not {expected}");
}

/// The window 0.55 ms to 1.25 ms is two lines: 0.55 to 1 V in 0.45 ms and 1 to 0.75 V in
/// 0.25 ms.
#[test]
fn a_window_is_cut_where_it_says() {
    let bench = triangle();
    let (h1, h2) = (0.45e-3, 0.25e-3);
    let area = h1 * (0.55 + 1.0) / 2.0 + h2 * (1.0 + 0.75) / 2.0;
    let square = h1 * (0.55 * 0.55 + 0.55 + 1.0) / 3.0 + h2 * (1.0 + 0.75 + 0.75 * 0.75) / 3.0;
    let window = "v(1) from=0.55m to=1.25m";
    for (form, expected) in [
        ("integ", area),
        ("integral", area),
        ("avg", area / 0.7e-3),
        ("rms", (square / 0.7e-3f64).sqrt()),
        ("min", 0.55),
        ("max", 1.0),
        ("pp", 0.45),
        ("min_at", 0.55e-3),
        ("max_at", 1e-3),
    ] {
        close(value(&format!("tran x {form} {window}"), &bench), expected);
    }
    // For whoever lays this beside another simulator.
    close(area, 5.675e-4);
    assert_eq!(line(&measure(&format!("tran avg avg {window}"), &bench)), "avg = 8.107143e-01  from 5.500000e-04 to 1.250000e-03");
    assert_eq!(line(&measure(&format!("tran rms rms {window}"), &bench)), "rms = 8.199158e-01  from 5.500000e-04 to 1.250000e-03");
    // TD and FROM: the larger counts. A window that reaches beyond the data ends with it.
    assert_eq!(measure("tran x avg v(1) td=1m from=0.5m to=2m", &bench).from, Some(1e-3));
    assert_eq!(measure("tran x avg v(1) from=3m to=6m", &bench).to, Some(4e-3));
    close(value("tran x avg v(1)", &bench), 0.5);
    close(value("tran x rms v(1)", &bench), (1f64 / 3.0).sqrt());
    // The first place at which the largest value is reached.
    let m = measure("tran x max v(1)", &bench);
    assert_eq!((m.value, m.at, m.from, m.to), (Some(1.0), Some(1e-3), Some(0.0), Some(4e-3)));
    for (words, reason) in [
        ("tran x avg v(1) from=5m to=6m", "the window from 5 ms to 6 ms lies outside the data, 0 s to 4 ms"),
        ("tran x avg v(1) from=2m to=1m", "the window from 2 ms to 1 ms is empty"),
        ("tran x avg v(1) from=2m to=2m", "the window from 2 ms to 2 ms is empty"),
    ] {
        assert_eq!(why(words, &bench), reason);
    }
}

#[test]
fn places_where_a_level_is_reached() {
    let bench = triangle();
    for (words, expected) in [
        // As ngspice 47 has them. The peak touches 1 V, and the start at 0 V does not count.
        ("tran x when v(1)=1 cross=1", 1e-3),
        ("tran x when v(1)=1", 1e-3),
        ("tran x when v(1)=0 cross=1", 2e-3),
        ("tran x when v(1)=0 rise=1", 2e-3),
        ("tran x when v(1)=0.3 cross=2", 1.7e-3),
        ("tran x when v(1)=0.3 rise=2", 2.3e-3),
        ("tran x when v(1)=0.3 fall=last", 3.7e-3),
        ("tran x when v(1)=0.3 td=1m cross=1", 1.7e-3),
        ("tran x when v(1)=0.3 from=1.2m to=3m cross=1", 1.7e-3),
        ("tran x find i(v1) when v(1)=0.3", -3.0e-4),
        ("tran x find v(1) at=0.55m", 0.55),
        ("tran x trig v(1) val=0.3 rise=1 targ v(1) val=0.7 fall=2", 3.0e-3),
        ("tran x trig v(1) val=0.3 rise=1 td=1m targ v(1) val=0.7 fall=1 td=1m", -1.0e-3),
        ("tran x trig at=1m targ v(1) val=0.5 fall=1", 0.5e-3),
        ("tran x trig at=1m targ at=3m", 2.0e-3),
        // Blanks around the sign, capitals, and the level written as LTspice does.
        ("TRAN x WHEN V(1) = 0.3 RISE = 2", 2.3e-3),
        ("tran x trig v(1)=0.3 rise=1 targ v(1)=0.7 fall=2", 3.0e-3),
        ("tran x targ v(1) val=0.7 fall=2 trig v(1) val=0.3 rise=1", 3.0e-3),
        // Two signals.
        ("tran x when v(1)=v(half) rise=2", 2.5e-3),
        // Which rows are high, 0 or 1 at each and lines between them.
        ("tran x avg par('v(1)>0.75 ? 1 : 0')", 0.5),
        ("tran x when par('if(v(1)>0.75,1,0)')=0.25 rise=2", 2.25e-3),
        // `pwr` keeps the sign of a signal and takes the size of a number, as a source and a
        // parameter do in ngspice.
        ("tran x find par('pwr(v(1)-1,3)') at=0", -1.0),
        ("tran x param='pwr(-2,3)'", 8.0),
        ("tran x when v(1)='pwr(-0.5,1)'", 0.5e-3),
        ("tran x when v(1)-v(half)=0 rise=2", 2.5e-3),
        ("tran x when par('v(1) - v(half)')=0 rise=2", 2.5e-3),
        // `vdd` is a parameter of 1.8 and a node at 3 V: as a level it is the parameter.
        ("tran x when v(1)='vdd/2' fall=1", 1.1e-3),
        ("tran x when v(1)={vdd/2} fall=1", 1.1e-3),
        ("tran x when par('2*v(1)')=vdd fall=1", 1.1e-3),
        ("tran x find v(1) at='t0/2'", 0.5),
        ("tran x max vdd", 3.0),
        ("tran x param='t0*2'", 2e-3),
        ("tran x param = t0 * 2 + 1", 1.002),
        ("tran x param='vdd > 1 ? 7 : 8'", 7.0),
    ] {
        close(value(words, &bench), expected);
    }
    let m = measure("tran x trig v(1) val=0.3 rise=1 targ v(1) val=0.7 fall=2", &bench);
    assert_eq!((m.form.as_str(), m.trig, m.targ), ("trig-targ", Some(0.3e-3), Some(3.3e-3)));
    let m = measure("tran x find i(v1) when v(1)=0.3", &bench);
    assert_eq!((m.form.as_str(), m.at), ("find-when", Some(0.3e-3)));
    for (words, reason) in [
        ("tran x when v(1)=5", "v(1) never reaches 5 between 0 s and 4 ms"),
        ("tran x when v(1)=5 rise=1", "v(1) never rises to 5 between 0 s and 4 ms"),
        ("tran x when v(1)=0.3 fall=3", "v(1) falls to 0.3 only 2 times between 0 s and 4 ms"),
        ("tran x when v(1)=0.3 fall=2 to=3m", "v(1) falls to 0.3 only once between 0 s and 3 ms"),
        ("tran x when v(1)=v(vdd)", "v(1) never meets v(vdd) between 0 s and 4 ms"),
        ("tran x find v(1) at=5m", "5 ms lies outside the data, 0 s to 4 ms"),
        ("tran x trig v(1) val=5 targ v(1) val=0.5", "trig: v(1) never reaches 5 between 0 s and 4 ms"),
        ("tran x when v(1)=0.3 rise=0", "RISE: count from 1, not 0"),
        ("tran x when v(1)=0.3 rise=1.5", "RISE: count from 1, not 1.5"),
        ("tran x find v(1) at=v(half)", "'v(half)' is a signal with 5 rows; a number is needed here"),
        ("tran x max v(7)", "v(7) is not among the results: no such node, or not saved"),
        ("tran x param='nosuch*2'", "there is no signal, parameter or constant 'nosuch'"),
        ("ac x max v(1)", "the plot is a transient analysis, not an AC analysis"),
    ] {
        assert_eq!(why(words, &bench), reason, "{words}");
    }
}

/// A curve that rests on the level: 0, 1, 2, 1, 0, 1, 1, 2, 1, 1, 0 V at 0 to 10 ms.
#[test]
fn a_curve_that_rests_on_the_level() {
    let y = [0.0, 1.0, 2.0, 1.0, 0.0, 1.0, 1.0, 2.0, 1.0, 1.0, 0.0];
    let time: Vec<f64> = (0..11).map(|k| k as f64 * 1e-3).collect();
    // A pulse that starts on its low level: 0 V until 1 ms, 1 V from 2 to 4 ms, 0 V until 7 ms.
    let pulse = [0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let plot = Plot::new("tran1", Kind::Tran).real("time", "s", &time).real("v(a)", "V", &y).real("v(p)", "V", &pulse);
    let bench = Bench { plots: vec![plot], ..Bench::default() };
    // Up through a row that lies on the level: one crossing. ngspice 47 finds the first three
    // and misses the fall at 8 ms.
    for (n, expected) in [1e-3, 3e-3, 5e-3, 8e-3].into_iter().enumerate() {
        close(value(&format!("tran x when v(a)=1 cross={}", n + 1), &bench), expected);
    }
    close(value("tran x when v(a)=1 rise=2", &bench), 5e-3);
    close(value("tran x when v(a)=1 fall=2", &bench), 8e-3);
    assert_eq!(why("tran x when v(a)=1 cross=5", &bench), "v(a) reaches 1 only 4 times between 0 s and 10 ms");
    // It touches 0 V at 4 ms: down to it, and up again.
    close(value("tran x when v(a)=0 fall=1", &bench), 4e-3);
    close(value("tran x when v(a)=0 rise=1", &bench), 4e-3);
    // The high level of the pulse is reached at the end of the edge and left at the end of the
    // rest.
    close(value("tran x when v(p)=1 rise=1", &bench), 2e-3);
    close(value("tran x when v(p)=1 fall=1", &bench), 4e-3);
    // The curve begins on the low level, so leaving it the first time is no crossing.
    close(value("tran x when v(p)=0 cross=1", &bench), 5e-3);
    close(value("tran x when v(p)=0 rise=1", &bench), 7e-3);
    close(value("tran x trig v(p) val=0.5 rise=1 targ v(p) val=0.5 fall=1", &bench), 3e-3);
}

#[test]
fn slopes() {
    let bench = triangle();
    for (words, expected) in [
        ("tran x deriv v(1) at=0.5m", 1000.0),
        ("tran x derivative v(1) at=1.5m", -1000.0),
        // At a corner the mean of both lines, at an end the one there is.
        ("tran x deriv v(1) at=1m", 0.0),
        ("tran x deriv v(1) at=0", 1000.0),
        ("tran x deriv v(1) at=4m", -1000.0),
        ("tran x deriv v(1) when v(1)=0.3 fall=1", -1000.0),
    ] {
        close(value(words, &bench), expected);
    }
    // t^2 with uneven steps: at a row the shorter line counts more, and the slope is 2 t.
    let t = [0.0, 1.0, 3.0, 4.0];
    let plot = Plot::new("tran1", Kind::Tran).real("time", "s", &t).real("v(1)", "V", &t.map(|t| t * t));
    let bench = Bench { plots: vec![plot], ..Bench::default() };
    close(value("tran x deriv v(1) at=1", &bench), 2.0);
    close(value("tran x deriv v(1) at=3", &bench), 6.0);
}

/// Two rows at one moment, and rows at which nothing was solved.
#[test]
fn jumps_and_rows_within_a_step() {
    // 0 V until 1 s, then 2 V, and at 2 s down to 1 V until 3 s.
    let plot = Plot::new("tran1", Kind::Tran)
        .real("time", "s", &[0.0, 1.0, 1.0, 2.0, 2.0, 3.0])
        .real("v(1)", "V", &[0.0, 0.0, 2.0, 2.0, 1.0, 1.0]);
    let bench = Bench { plots: vec![plot], ..Bench::default() };
    close(value("tran x integ v(1)", &bench), 3.0);
    close(value("tran x rms v(1)", &bench), (5f64 / 3.0).sqrt());
    close(value("tran x find v(1) at=1", &bench), 2.0);
    close(value("tran x when v(1)=1.5 rise=1", &bench), 1.0);
    close(value("tran x min v(1) from=1 to=2", &bench), 1.0);
    // The row at 1 s holds a charge: how much there was needs it, what the signal was does not.
    let mut plot = Plot::new("tran1", Kind::Tran)
        .real("time", "s", &[0.0, 1.0, 2.0])
        .real("i(v1)", "A", &[0.0, 5.0, 0.0]);
    plot.rows = Some(vec![Row::Point, Row::Within, Row::Point]);
    let bench = Bench { plots: vec![plot], ..Bench::default() };
    close(value("tran x integ i(v1)", &bench), 5.0);
    close(value("tran x avg i(v1)", &bench), 2.5);
    close(value("tran x max i(v1)", &bench), 0.0);
    close(value("tran x find i(v1) at=1", &bench), 0.0);
}

/// Whether a curve is on a level, and which of two equal peaks is the first, must not hang on
/// the last digit: a window often begins where another measurement has found the level.
#[test]
fn the_last_digit_decides_nothing() {
    let bench = triangle();
    // 0.3 V is reached at 0.3, 1.7, 2.3 and 3.7 ms. All but the first lie a rounding off here.
    for at in [0.3e-3, 0.3e-3 * (1.0 + 1e-15), 0.3e-3 * (1.0 - 1e-15)] {
        close(value(&format!("tran x when v(1)=0.3 td={at:e}"), &bench), 1.7e-3);
        close(value(&format!("tran x when v(1)=0.3 to={at:e} rise=last"), &bench), 0.3e-3);
    }
    let peak = 1.0 - f64::EPSILON;
    let plot = Plot::new("tran1", Kind::Tran)
        .real("time", "s", &[0.0, 1.0, 2.0, 3.0, 4.0])
        .real("v(1)", "V", &[0.0, peak, 0.0, 1.0, 0.0])
        .real("v(2)", "V", &[1.0, 1.0, 1.0, 1.0, 1.0]);
    let bench = Bench { plots: vec![plot], ..Bench::default() };
    assert_eq!(value("tran x max_at v(1)", &bench), 1.0);
    assert_eq!(value("tran x when v(1)=1", &bench), 1.0);
    assert_eq!(value("tran x when v(1)=v(2) rise=2", &bench), 3.0);
    // A real difference counts.
    assert_eq!(value("tran x max_at v(1)+1e-9*time", &bench), 3.0);
    assert_eq!(value("tran x when v(1)='1-1e-9' cross=2", &bench).floor(), 1.0);
}

/// LTspice names a range by what happens at its ends.
#[test]
fn a_range_from_one_event_to_another() {
    let mut bench = triangle();
    for (words, expected) in [
        ("avg v(1) trig v(1)=0.5 rise=1 targ v(1)=0.5 rise=2", 0.5),
        // From 0.5 ms to the end: all but the first eighth of the first triangle.
        ("integ v(1) trig v(1) val=0.5", 1.875e-3),
        ("max v(1) targ at=0.7m", 0.7),
        ("min v(1) targ v(1)=1 rise=2 trig v(1)=1 td=0.1m fall=1", 0.0),
        ("max_at v(1) trig at=1.2m", 3e-3),
    ] {
        close(value(&format!("tran x {words}"), &bench), expected);
    }
    let m = measure("tran x avg v(1) trig v(1)=0.5 rise=1 targ v(1)=0.5 rise=2", &bench);
    assert_eq!((m.form.as_str(), m.from, m.to, m.trig), ("avg", Some(0.5e-3), Some(2.5e-3), None));
    for (words, reason) in [
        ("avg v(1) trig at=1.2m targ v(1)=0.25", "TARG, at 250 us, does not come after TRIG, at 1.2 ms"),
        ("avg v(1) trig at=4m", "the end, at 4 ms, does not come after TRIG, at 4 ms"),
        ("avg v(1) trig v(1)=5", "trig: v(1) never reaches 5 between 0 s and 4 ms"),
        ("avg v(1) from=1m trig at=2m", "'trig' is not expected here"),
        ("avg v(1) trig at=2m trig at=3m", "'trig' is not expected here"),
        ("avg v(1) trig at=2m to=3m", "'to' is not expected here"),
    ] {
        assert_eq!(why(&format!("tran x {words}"), &bench), reason, "{words}");
    }
    let m = parse_measure("tran x avg v(1) trig out val='vdd/2' targ at='t1'").unwrap();
    assert_eq!((m.signals(), m.uses()), (vec!["v(1)".to_string(), "out".into(), "vdd".into()], vec!["t1".to_string(), "vdd".into()]));
    // Downward: from 3 V, which is reached after a quarter of the way, to the end at 0 V.
    bench.plots = vec![Plot::new("dc1", Kind::Dc).real("v(v-sweep)", "V", &[4.0, 2.0, 0.0]).real("v(1)", "V", &[4.0, 2.0, 0.0])];
    close(value("dc x avg v(1) trig v(1)=3", &bench), 1.5);
    close(value("dc x avg v(1) trig v(1)=3 targ at=1", &bench), 2.0);
    close(value("dc x avg v(1) targ v(1)=3", &bench), 3.5);
    assert_eq!(why("dc x avg v(1) trig at=1 targ at=3", &bench), "TARG, at 3 V, does not come after TRIG, at 1 V");
}

/// It also lets a card leave out its analysis.
#[test]
fn a_card_without_an_analysis() {
    for words in ["vmax max v(1)", "avg AVG v(1)", "x Trig v(1)=1 targ at=1", "half param='vmax/2'", "tr when v(1)=1"] {
        assert!(lacks_analysis(words), "{words}");
    }
    for words in ["tran vmax max v(1)", "tran max v(1)", "tra vmax max v(1)", "vmax maximum v(1)", "tran_cont max max v(1)", "vmax", ""] {
        assert!(!lacks_analysis(words), "{words}");
    }
}

#[test]
fn sweeps_and_frequencies() {
    let dc = Plot::new("dc1", Kind::Dc)
        .real("v(v-sweep)", "V", &[0.0, 0.5, 1.0, 1.5, 2.0])
        .real("v(out)", "V", &[0.0, 0.5, 1.0, 1.2, 1.4]);
    let mut bench = Bench { plots: vec![dc], ..Bench::default() };
    close(value("dc x find v(out) at=0.75", &bench), 0.75);
    close(value("dc x when v(out)=1.1", &bench), 1.25);
    close(value("dc x avg v(out) from=0 to=1", &bench), 0.5);
    assert_eq!(why("dc x when v(out)=3", &bench), "v(out) never reaches 3 between 0 V and 2 V");
    // One rounding beyond the last value is still the last value.
    close(value("dc x find v(out) at='2*(1+1e-15)'", &bench), 1.4);
    // Downward: "rise" is rising along the run, a window goes by value and may be written either
    // way, and an area has the other sign, as in ngspice.
    bench.plots[0].vectors[0].2 = Column::Real(vec![2.0, 1.5, 1.0, 0.5, 0.0]);
    close(value("dc x find v(out) at=1.75", &bench), 0.25);
    close(value("dc x when v(out)=0.25 rise=1", &bench), 1.75);
    close(value("dc x avg v(out) from=1 to=2", &bench), 0.5);
    close(value("dc x integ v(out) from=1 to=2", &bench), -0.5);
    close(value("dc x integ v(out) from=2 to=1", &bench), -0.5);
    close(value("dc x deriv v(out) at=1.75", &bench), -1.0);
    let m = measure("dc x max v(out) from=1 to=2", &bench);
    assert_eq!((m.at, m.from, m.to), (Some(1.0), Some(1.0), Some(2.0)));

    let ac = Plot::new("ac1", Kind::Ac)
        .complex("frequency", "Hz", &[[100.0, 0.0], [200.0, 0.0], [300.0, 0.0]])
        .complex("v(out)", "V", &[[1.0, 0.0], [0.6, -0.8], [0.0, -0.5]]);
    let bench = Bench { plots: vec![ac], ..Bench::default() };
    close(value("ac x find v(out) at=150", &bench), 0.8);
    close(value("ac x find vm(out) at=250", &bench), 0.75);
    close(value("ac x when vm(out)=0.75", &bench), 250.0);
    let mut notes = Vec::new();
    let real = parse_measure("ac x find v(out) at=150").unwrap().measure_noting(&bench, &mut notes);
    assert_eq!(real.value, Some(0.8));
    assert_eq!(notes, ["'v(out)' is complex and its real part was measured; vm(), vdb() and vp() give magnitude, decibels and phase"]);
    parse_measure("ac x find vm(out) at=150").unwrap().measure_noting(&bench, &mut notes);
    assert_eq!(notes.len(), 1);
}

/// Two sources of 0 to 4 V and of 0, 0.5 and 1 V, and half their sum: three curves. The extremes
/// are those of all, and what is counted is counted on from curve to curve.
#[test]
fn a_phase_that_leaves_its_range() {
    // -2.8, -3 and then 3 and 2.5 rad: from the second to the third row it falls by 2 pi - 6, and
    // does not rise by 6.
    let turned = [-2.8f64, -3.0, 3.0, 2.5].map(|p| [p.cos(), p.sin()]);
    let plot = Plot::new("ac1", Kind::Ac)
        .complex("frequency", "Hz", &[[1.0, 0.0], [2.0, 0.0], [3.0, 0.0], [4.0, 0.0]])
        .complex("v(out)", "V", &turned)
        .complex("v(b)", "V", &[[1.0, 0.0]; 4]);
    let mut bench = Bench { plots: vec![plot], ..Bench::default() };
    let step = 2.0 * PI - 6.0;
    close(value("ac x find vp(out) at=2.5", &bench), -PI);
    close(value("ac x find vp(out) at=3", &bench), 3.0);
    close(value("ac x deriv vp(out) at=2.5", &bench), -step);
    close(value("ac x find par('180+180/pi*vp(out)') at=2.25", &bench), 180.0 / PI * (PI - 3.0 - step / 4.0));
    close(value("ac x find vp(b)-vp(out) at=2.5", &bench), PI);
    // A level near an end of the range is found on its side of the jump.
    close(value("ac x when vp(out)=-3.1 fall=1", &bench), 2.0 + 0.1 / step);
    close(value("ac x when vp(out)=3.1 fall=last", &bench), 3.0 - 0.1 / step);
    close(value("ac x trig vp(out)=-2.9 targ vp(out)=2.75", &bench), 2.0);
    assert_eq!(why("ac x when vp(out)=0", &bench), "vp(out) never reaches 0 between 1 Hz and 4 Hz");
    assert_eq!(why("ac x when vp(out)=vp(b)", &bench), "vp(out) never meets vp(b) between 1 Hz and 4 Hz");
    assert_eq!(why("ac x when vp(out)=-3.1 cross=2", &bench), "vp(out) reaches -3.1 only once between 1 Hz and 4 Hz");
    bench.degrees = true;
    close(value("ac x find vp(out) at=2.5", &bench), -180.0);
    // What is no phase any more has the lines between its rows.
    close(value("ac x find abs(vp(out)) at=1.5", &bench), 180.0 / PI * 2.9);
    close(value("ac x find vp(out)*vp(out) at=2.5", &bench), (180.0 / PI * 3.0f64).powi(2));
}

#[test]
fn a_sweep_within_a_sweep() {
    let points = || [0.0, 0.5, 1.0].into_iter().flat_map(|second| (0..=8).map(move |k| (0.5 * f64::from(k), second)));
    let first: Vec<f64> = points().map(|p| p.0).collect();
    let half: Vec<f64> = points().map(|p| 0.5 * (p.0 + p.1)).collect();
    let mut bench = Bench { plots: vec![Plot::new("dc1", Kind::Dc).real("v(v-sweep)", "V", &first).real("v(b)", "V", &half)], ..Bench::default() };
    for (words, expected) in [
        ("max v(b)", 2.5),
        ("min v(b)", 0.0),
        ("pp v(b) from=1 to=2", 1.0),
        ("max_at v(b) from=1.25 to=2.25", 2.25),
        ("find v(b) at=2.25", 1.125),
        ("when v(b)=1.1", 2.2),
        ("when v(b)=1.1 rise=2", 1.7),
        ("when v(b)=1.1 cross=last", 1.2),
        ("when v(b)=0.4 rise=2", 0.3),
        ("find 2*v(b) when v(b)=2.1", 4.2),
        ("trig v(b) val=1.1 rise=1 targ v(b) val=2.4 rise=1", 3.8 - 2.2),
    ] {
        close(value(&format!("dc x {words}"), &bench), expected);
    }
    let reason = "the sweep has 3 curves, and a range from TRIG to TARG needs one";
    assert_eq!(why("dc x max v(b) trig v(b)=1", &bench), reason);
    assert_eq!(why("dc x when v(b)=1.1 fall=1", &bench), "v(b) never falls to 1.1 between 0 V and 4 V");
    assert_eq!(why("dc x when v(b)=1.1 rise=4", &bench), "v(b) rises to 1.1 only 3 times between 0 V and 4 V");
    assert_eq!(why("dc x find v(b) at=5", &bench), "5 V lies outside the data, 0 V to 4 V");
    // An area under several curves is nobody's area.
    assert_eq!(why("dc x integ v(b)", &bench), "the sweep has 3 curves, and this needs one");
    bench.plots[0].kind = Kind::Tran;
    assert_eq!(why("tran x max v(b)", &bench), "the scale turns back at 4 s");
}

/// White noise of 3 nV per root hertz over 100 Hz to 10.1 kHz: 3 nV times the root of 10 kHz.
#[test]
fn noise_adds_up_in_squares() {
    let plot = Plot::new("noise1", Kind::Noise)
        .real("frequency", "Hz", &[100.0, 5000.0, 10_100.0])
        .real("onoise_spectrum", "V/sqrt(Hz)", &[3e-9; 3]);
    let bench = Bench { plots: vec![plot], ..Bench::default() };
    for (form, expected) in [("integ", 3e-7), ("avg", 3e-9), ("rms", 3e-9), ("max", 3e-9)] {
        let x = value(&format!("noise x {form} onoise_spectrum"), &bench);
        assert!((x - expected).abs() < 1e-12 * expected, "{form}: {x}");
    }
}

#[test]
fn forms_that_cannot_be_read_fail_and_say_why() {
    let bench = triangle();
    for (words, form, reason) in [
        ("tran x duty v(1) on=1", "duty", "the form 'duty' is not known"),
        ("tran x avg v(1) default_val=0", "avg", "'default_val' is not expected here"),
        ("tran x trig v(1) val=1", "trig", "TARG is missing"),
        ("tran x trig at=1m td=2m targ at=3m", "trig", "'td' is not expected here"),
        ("tran x trig v(1) rise=1 targ v(1) val=1", "trig", "VAL is missing after TRIG"),
        ("tran x when v(1)", "when", "write V(1)=value"),
        ("tran x when v(1)=1 rise=1 fall=1", "when", "write only one of CROSS, RISE and FALL"),
        ("tran x find v(1)", "find", "FIND needs AT=x or WHEN signal=x"),
        ("tran x find v(1) at", "find", "write AT=value"),
        ("tran x max", "max", "the signal after MAX is missing"),
        ("tran x max v(1", "max", "')' is missing at the end of 'v(1'"),
        ("tran x", "", "it does not say what to measure"),
        ("tran x param=", "param", "a value is missing"),
        ("op x max v(1)", "max", "measurements on 'op' are not built; there are tran, ac, dc and noise"),
    ] {
        let m = measure(words, &bench);
        assert_eq!((m.form.as_str(), m.why.as_deref()), (form, Some(reason)), "{words}");
        assert_eq!(m.name, "x");
    }
    assert_eq!(parse_measure("vmax max v(1)").unwrap_err().message, "name the analysis first, tran, ac, dc or noise, not 'vmax'");
    assert_eq!(parse_measure("tran").unwrap_err().message, "the measurement has no name");
    // Words for an optimiser are read, and the user hears that they do nothing.
    let m = parse_measure("ac x max vm(1) goal=3 td=2").unwrap();
    assert_eq!(
        m.notes(),
        ["GOAL has no effect: nothing is optimised here", "TD is a delay in time and has no effect outside a transient analysis"]
    );
}

#[test]
fn what_it_needs() {
    let m = parse_measure("tran x trig v(a,b) val='vdd/2' rise=1 targ out val=lvl fall=n td='t1+1n'").unwrap();
    assert_eq!(m.signals(), ["v(a)", "v(b)", "vdd", "out", "lvl"]);
    assert_eq!(m.uses(), ["lvl", "n", "t1", "vdd"]);
    let m = parse_measure("tran x param='sqrt(a^2+b)*pi'").unwrap();
    assert_eq!((m.signals().len(), m.uses()), (0, vec!["a".to_string(), "b".to_string(), "pi".to_string()]));
    assert!(m.is_param());
    // A signal in PARAM is recorded, and its last value counts, as in LTspice.
    let m = parse_measure("tran x param='v(1)+i(v1)*1k+t0'").unwrap();
    assert_eq!((m.signals(), m.uses()), (vec!["v(1)".to_string(), "i(v1)".to_string()], vec!["t0".to_string()]));
    let mut notes = Vec::new();
    let mut bench = triangle();
    bench.plots[0].vectors[1].2 = Column::Real(vec![0.0, 1.0, 0.0, 1.0, 0.25]);
    close(m.measure_noting(&bench, &mut notes).value.unwrap(), 0.251);
    assert_eq!(notes, ["the signals in 'v(1)+i(v1)*1k+t0' are taken at the last row: PARAM is one number"]);
}

#[test]
fn lines_for_a_terminal() {
    let bench = triangle();
    for (words, expected) in [
        ("tran trise trig v(1) val=0.1 targ v(1) val=0.9", "trise = 8.000000e-04  trig 1.000000e-04  targ 9.000000e-04"),
        ("tran low min i(v1)", "low = -1.000000e-03  at 1.000000e-03"),
        ("tran t5 when v(1)=5", "t5 failed: v(1) never reaches 5 between 0 s and 4 ms"),
    ] {
        assert_eq!(line(&measure(words, &bench)), expected);
    }
}
