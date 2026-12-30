/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Differential bit-for-bit parity and adversarial edge-case tests for
//! [`sumac_post::CycleAccumulator`] against [`sumac_post::Measure`].

mod common;

use common::{Bench, Plot};
use sumac_post::{
    parse_measure, CycleAccumulator, CycleEdge, CycleSignal, CycleSummary, CycleTrigger, Kind, Row,
};

fn build_bench(
    times: &[f64],
    marks: &[Row],
    signals: &[(&str, &str, &[f64])],
    params: &[(&str, f64)],
) -> Bench {
    let mut plot = Plot::new("tran1", Kind::Tran).real("time", "s", times);
    for &(name, unit, col) in signals {
        plot = plot.real(name, unit, col);
    }
    plot.rows = Some(marks.to_vec());
    Bench {
        plots: vec![plot],
        parameters: params.iter().map(|&(k, v)| (k.to_string(), v)).collect(),
        ..Bench::default()
    }
}

fn meas_val(words: &str, bench: &Bench) -> f64 {
    let m = parse_measure(words).unwrap().measure(bench);
    m.value.unwrap_or_else(|| panic!("{words} failed: {:?}", m.why))
}

fn batch_expected(
    times: &[f64],
    marks: &[Row],
    signals: &[(&str, &str, &[f64])],
    start: f64,
    end: f64,
    sig_name: &str,
) -> CycleSignal {
    let bench = build_bench(times, marks, signals, &[("ta", start), ("tb", end)]);
    CycleSignal {
        integ: meas_val(&format!("tran m integ {sig_name} from=ta to=tb"), &bench),
        avg: meas_val(&format!("tran m avg {sig_name} from=ta to=tb"), &bench),
        rms: meas_val(&format!("tran m rms {sig_name} from=ta to=tb"), &bench),
        min: meas_val(&format!("tran m min {sig_name} from=ta to=tb"), &bench),
        min_at: meas_val(&format!("tran m min_at {sig_name} from=ta to=tb"), &bench),
        max: meas_val(&format!("tran m max {sig_name} from=ta to=tb"), &bench),
        max_at: meas_val(&format!("tran m max_at {sig_name} from=ta to=tb"), &bench),
        pp: meas_val(&format!("tran m pp {sig_name} from=ta to=tb"), &bench),
        first: meas_val(&format!("tran m find {sig_name} at=ta"), &bench),
        last: meas_val(&format!("tran m find {sig_name} at=tb"), &bench),
    }
}

#[track_caller]
fn assert_bits_eq(actual: &CycleSignal, expected: &CycleSignal, ctx: &str) {
    let fields = [
        ("integ", actual.integ, expected.integ),
        ("avg", actual.avg, expected.avg),
        ("rms", actual.rms, expected.rms),
        ("min", actual.min, expected.min),
        ("min_at", actual.min_at, expected.min_at),
        ("max", actual.max, expected.max),
        ("max_at", actual.max_at, expected.max_at),
        ("pp", actual.pp, expected.pp),
        ("first", actual.first, expected.first),
        ("last", actual.last, expected.last),
    ];
    for (name, a, e) in fields {
        assert_eq!(
            a.to_bits(),
            e.to_bits(),
            "{ctx}: {name} differs: actual {a:?} ({:#018x}) != expected {e:?} ({:#018x})",
            a.to_bits(),
            e.to_bits()
        );
    }
}

fn run_stream(
    times: &[f64],
    marks: &[Row],
    cols: &[&[f64]],
    selected: &[usize],
    trigger: CycleTrigger,
) -> Vec<CycleSummary> {
    let width = 1 + cols.len();
    let mut acc = CycleAccumulator::new(width, selected, trigger).unwrap();
    let mut out = Vec::new();
    let mut row = vec![0.0; width];
    for i in 0..times.len() {
        row[0] = times[i];
        for (c, col) in cols.iter().enumerate() {
            row[1 + c] = col[i];
        }
        acc.push(times[i], &row, marks[i], &mut |v| {
            out.push(v.to_owned());
            true
        })
        .unwrap();
    }
    acc.finish(&mut |v| {
        out.push(v.to_owned());
        true
    })
    .unwrap();
    out
}

#[test]
fn one_step_spanning_ten_cycles_matches_meas_to_the_bit() {
    let times = [0.0, 1e-6];
    let marks = [Row::Point, Row::Point];
    let ramp = [0.0, 1.0];
    let down = [2.0, -3.0];
    let signals = [("v(1)", "V", &ramp[..]), ("i(v1)", "A", &down[..])];

    let cycles = run_stream(
        &times,
        &marks,
        &[&ramp, &down],
        &[1, 2],
        CycleTrigger::Period { origin: Some(0.0), period: 100e-9, periods: 1, until: None },
    );
    assert_eq!(cycles.len(), 10);
    for (k, c) in cycles.iter().enumerate() {
        assert_eq!(c.index, k as u64);
        assert!(c.complete);
        assert_eq!(c.points, u64::from(k == 9));
        for (j, &(name, _, _)) in signals.iter().enumerate() {
            let exp = batch_expected(&times, &marks, &signals, c.start, c.end, name);
            assert_bits_eq(&c.signals[j], &exp, &format!("cycle {k} {name}"));
        }
    }
}

#[test]
fn boundaries_before_at_and_after_many_within_rows_match_meas_to_the_bit() {
    // One solved step [0, 100 ns] containing 6 WITHIN rows, plus a second step [100 ns, 200 ns]
    // containing 300 WITHIN rows (exceeding any fixed small buffer).
    let mut times = vec![0.0, 12e-9, 25e-9, 40e-9, 50e-9, 63e-9, 88e-9, 100e-9];
    let mut marks = vec![
        Row::Point,
        Row::Within,
        Row::Within,
        Row::Within,
        Row::Within,
        Row::Within,
        Row::Within,
        Row::Point,
    ];
    let mut cur = vec![0.0, 5.0, -2.0, 10.0, 4.0, -1.0, 3.0, 0.5];
    for k in 1..=300 {
        times.push(100e-9 + (k as f64) * 0.25e-9);
        marks.push(Row::Within);
        cur.push(((k % 17) as f64 - 8.0) * 0.75);
    }
    times.push(200e-9);
    marks.push(Row::Point);
    cur.push(-0.25);

    let signals = [("i(v1)", "A", &cur[..])];
    // Test period = 20 ns (lands at 20n before WITHIN 25n, at 40n ON WITHIN 40n, at 60n after WITHIN 50n)
    // and period = 50 ns (lands ON WITHIN 50n and ON POINT 100n).
    for period in [20e-9, 25e-9, 50e-9, 33e-9] {
        let cycles = run_stream(
            &times,
            &marks,
            &[&cur],
            &[1],
            CycleTrigger::Period { origin: Some(0.0), period, periods: 1, until: None },
        );
        assert!(!cycles.is_empty());
        for c in &cycles {
            let exp = batch_expected(&times, &marks, &signals, c.start, c.end, "i(v1)");
            assert_bits_eq(&c.signals[0], &exp, &format!("period={period:e} cycle {}", c.index));
        }
    }
}

#[test]
fn threshold_crossing_synchronizes_all_row_and_solved_streams_independently() {
    // Regression case: solved trigger crosses 0 rising at 0.5 and 4.5, while WITHIN rows hold
    // charge that solved extrema and `find` must ignore.
    let times = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
    let marks = [
        Row::Point,
        Row::Within,
        Row::Point,
        Row::Within,
        Row::Point,
        Row::Within,
        Row::Point,
    ];
    let trig = [-1.0, 0.0, 3.0, 0.0, -1.0, 0.0, 3.0];
    let meas = [0.0, 8.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    let signals = [("v(c)", "V", &trig[..]), ("i(vdd)", "A", &meas[..])];

    let cycles = run_stream(
        &times,
        &marks,
        &[&trig, &meas],
        &[2],
        CycleTrigger::Crossing {
            signal: 1,
            level: 0.0,
            edge: CycleEdge::Rise,
            origin: None,
            holdoff: 0.0,
            periods: 1,
            floor: 0.0,
            peak: Some(3.0),
        },
    );
    // Cycle 0 is [0.5, 4.5] (complete), Cycle 1 is [4.5, 6.0] (trailing partial).
    assert_eq!(cycles.len(), 2);
    let c0 = &cycles[0];
    assert!(c0.complete);
    assert_eq!((c0.start, c0.end), (0.5, 4.5));
    let s0 = c0.signals[0];
    assert_eq!(s0.integ, 7.0);
    assert_eq!(s0.avg, 1.75);
    assert!((s0.rms - 10.0_f64.sqrt()).abs() <= 1e-15);
    assert_eq!((s0.min, s0.max, s0.pp, s0.first, s0.last), (0.0, 0.0, 0.0, 0.0, 0.0));
    assert_eq!((s0.min_at, s0.max_at), (0.5, 0.5));

    let exp0 = batch_expected(&times, &marks, &signals, c0.start, c0.end, "i(vdd)");
    assert_bits_eq(&s0, &exp0, "triggered cycle 0");

    let c1 = &cycles[1];
    assert!(!c1.complete);
    assert_eq!((c1.start, c1.end), (4.5, 6.0));
    let exp1 = batch_expected(&times, &marks, &signals, c1.start, c1.end, "i(vdd)");
    assert_bits_eq(&c1.signals[0], &exp1, "trailing partial cycle 1");
}

#[test]
fn equal_timestamps_and_zero_width_after_rows_match_meas_boundary_ownership() {
    // Interior jump at t = 1: [0, 1] owns (1, 4) and (1, 2); [1, 2] starts at (1, 2).
    let times = [0.0, 1.0, 1.0, 2.0];
    let marks = [Row::Point, Row::Point, Row::After, Row::Point];
    let vals = [0.0, 4.0, 2.0, 3.0];
    let signals = [("v(1)", "V", &vals[..])];

    let cycles = run_stream(
        &times,
        &marks,
        &[&vals],
        &[1],
        CycleTrigger::Period { origin: Some(0.0), period: 1.0, periods: 1, until: None },
    );
    assert_eq!(cycles.len(), 2);
    assert_eq!(
        (cycles[0].signals[0].integ, cycles[0].signals[0].min, cycles[0].signals[0].max, cycles[0].signals[0].first, cycles[0].signals[0].last),
        (2.0, 0.0, 4.0, 0.0, 2.0)
    );
    assert_eq!(
        (cycles[1].signals[0].integ, cycles[1].signals[0].min, cycles[1].signals[0].max, cycles[1].signals[0].first, cycles[1].signals[0].last),
        (2.5, 2.0, 3.0, 2.0, 3.0)
    );
    for c in &cycles {
        let exp = batch_expected(&times, &marks, &signals, c.start, c.end, "v(1)");
        assert_bits_eq(&c.signals[0], &exp, &format!("interior jump cycle {}", c.index));
    }

    // Jump at t = 0 (`uic` style): [0, 1] starts at the post-jump value 2.0, matching `Curve::between(0, 1)`.
    let times0 = [0.0, 0.0, 1.0];
    let marks0 = [Row::Point, Row::After, Row::Point];
    let vals0 = [5.0, 2.0, 3.0];
    let signals0 = [("v(1)", "V", &vals0[..])];
    let cycles0 = run_stream(
        &times0,
        &marks0,
        &[&vals0],
        &[1],
        CycleTrigger::Period { origin: Some(0.0), period: 1.0, periods: 1, until: None },
    );
    assert_eq!(cycles0.len(), 1);
    assert!(cycles0[0].complete);
    let exp0 = batch_expected(&times0, &marks0, &signals0, 0.0, 1.0, "v(1)");
    assert_bits_eq(&cycles0[0].signals[0], &exp0, "initial jump at t=0");
}

#[test]
fn asymmetric_same_extrema_and_crossing_plateaus_match_meas_to_the_bit() {
    // Near-equal peaks within SAME = 1e-12 keep the first place and value.
    let times = [0.0, 0.25, 0.75, 1.0, 1.25, 1.75, 2.0];
    let marks = [Row::Point; 7];
    let vals = [0.0, 1.0 - f64::EPSILON, 1.0, 0.0, -1.0, -1.0 - 1e-15, 0.0];
    let signals = [("v(1)", "V", &vals[..])];
    let cycles = run_stream(
        &times,
        &marks,
        &[&vals],
        &[1],
        CycleTrigger::Period { origin: Some(0.0), period: 1.0, periods: 1, until: None },
    );
    assert_eq!(cycles.len(), 2);
    assert_eq!(cycles[0].signals[0].max_at, 0.25);
    assert_eq!(cycles[0].signals[0].max.to_bits(), (1.0 - f64::EPSILON).to_bits());
    assert_eq!(cycles[1].signals[0].min_at, 1.25);
    for c in &cycles {
        let exp = batch_expected(&times, &marks, &signals, c.start, c.end, "v(1)");
        assert_bits_eq(&c.signals[0], &exp, &format!("SAME cycle {}", c.index));
    }

    // Crossing plateau: -1 -> 0 -> +1 -> 0 -> -1 -> 0 -> +1 -> 0 -> -1 -> 0 -> +1.
    // Rise occurs at the FIRST zero of each upward plateau (t = 1, 5, 9).
    let pt: Vec<f64> = (0..=10).map(|k| k as f64).collect();
    let pm = vec![Row::Point; pt.len()];
    let pv = [-1.0, 0.0, 1.0, 0.0, -1.0, 0.0, 1.0, 0.0, -1.0, 0.0, 1.0];
    let psig = [("v(c)", "V", &pv[..])];
    let pcycles = run_stream(
        &pt,
        &pm,
        &[&pv],
        &[1],
        CycleTrigger::Crossing {
            signal: 1,
            level: 0.0,
            edge: CycleEdge::Rise,
            origin: None,
            holdoff: 0.0,
            periods: 1,
            floor: 0.0,
            peak: Some(1.0),
        },
    );
    assert_eq!(pcycles.len(), 3);
    assert_eq!((pcycles[0].start, pcycles[0].end, pcycles[0].complete), (1.0, 5.0, true));
    assert_eq!((pcycles[1].start, pcycles[1].end, pcycles[1].complete), (5.0, 9.0, true));
    assert_eq!((pcycles[2].start, pcycles[2].end, pcycles[2].complete), (9.0, 10.0, false));
    for c in &pcycles {
        let exp = batch_expected(&pt, &pm, &psig, c.start, c.end, "v(c)");
        assert_bits_eq(&c.signals[0], &exp, &format!("plateau cycle {}", c.index));
    }

    // Same-side touch: +1 -> 0 -> +1 -> 0 -> +1 triggers Rise on departure from 0 (t = 1 and t = 3).
    let tt = [0.0, 1.0, 2.0, 3.0, 4.0];
    let tm = [Row::Point; 5];
    let tv = [1.0, 0.0, 1.0, 0.0, 1.0];
    let tsig = [("v(c)", "V", &tv[..])];
    let tcycles = run_stream(
        &tt,
        &tm,
        &[&tv],
        &[1],
        CycleTrigger::Crossing {
            signal: 1,
            level: 0.0,
            edge: CycleEdge::Rise,
            origin: None,
            holdoff: 0.0,
            periods: 1,
            floor: 0.0,
            peak: Some(1.0),
        },
    );
    assert_eq!(tcycles.len(), 2);
    assert_eq!((tcycles[0].start, tcycles[0].end, tcycles[0].complete), (1.0, 3.0, true));
    assert_eq!((tcycles[1].start, tcycles[1].end, tcycles[1].complete), (3.0, 4.0, false));
    for c in &tcycles {
        let exp = batch_expected(&tt, &tm, &tsig, c.start, c.end, "v(c)");
        assert_bits_eq(&c.signals[0], &exp, &format!("touch cycle {}", c.index));
    }
}

/// Deterministic xorshift64 PRNG for randomized differential & partition-invariance testing.
struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn f64_unit(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }
    fn f64_signed(&mut self) -> f64 {
        2.0 * self.f64_unit() - 1.0
    }
}

#[test]
fn randomized_streams_match_meas_values_and_crossing_times_bit_for_bit() {
    let mut rng = Rng(0x5eed_c7c1_e500_2026);
    for case in 0..300 {
        let n_steps = 8 + (rng.next_u64() as usize % 35);
        let mut times = Vec::new();
        let mut marks = Vec::new();
        let mut s1 = Vec::new();
        let mut s2 = Vec::new();
        let mut t = (rng.next_u64() % 3) as f64 * 0.25e-6;
        times.push(t);
        marks.push(Row::Point);
        s1.push(rng.f64_signed() * 5.0);
        s2.push(rng.f64_signed() * 0.1);

        for _ in 0..n_steps {
            let zero_jump = (rng.next_u64() % 7) == 0;
            if zero_jump {
                times.push(t);
                marks.push(Row::After);
                s1.push(rng.f64_signed() * 5.0);
                s2.push(rng.f64_signed() * 0.1);
                continue;
            }
            let dt = (0.05 + rng.f64_unit() * 1.8) * 1e-6;
            let n_within = (rng.next_u64() % 5) as usize;
            for w in 1..=n_within {
                let frac = (w as f64) / ((n_within + 1) as f64);
                times.push(t + dt * frac);
                marks.push(Row::Within);
                s1.push(rng.f64_signed() * 12.0);
                s2.push(rng.f64_signed() * 0.5);
            }
            t += dt;
            times.push(t);
            marks.push(if rng.next_u64() % 6 == 0 { Row::After } else { Row::Point });
            s1.push(rng.f64_signed() * 5.0);
            s2.push(rng.f64_signed() * 0.1);
        }

        let signals = [("v(a)", "V", &s1[..]), ("i(v1)", "A", &s2[..])];
        let mut crossing_check: Option<(f64, &'static str)> = None;
        let trigger = if case % 2 == 0 {
            let period = (0.15 + rng.f64_unit() * 1.1) * 1e-6;
            let origin = if case % 4 == 0 { None } else { Some((rng.next_u64() % 3) as f64 * 0.3e-6) };
            CycleTrigger::Period { origin, period, periods: 1 + (rng.next_u64() % 2), until: None }
        } else {
            let max_s1 = s1.iter().zip(&marks).filter(|(_, &m)| m != Row::Within).fold(0.0_f64, |m, (v, _)| m.max(v.abs()));
            let (edge, word) = match case % 3 {
                0 => (CycleEdge::Rise, "rise"),
                1 => (CycleEdge::Fall, "fall"),
                _ => (CycleEdge::Cross, "cross"),
            };
            let level = 0.25 * rng.f64_signed();
            crossing_check = Some((level, word));
            CycleTrigger::Crossing {
                signal: 1,
                level,
                edge,
                origin: None,
                holdoff: 0.0,
                periods: 1,
                floor: 0.0,
                peak: Some(max_s1),
            }
        };

        let baseline = run_stream(&times, &marks, &[&s1, &s2], &[1, 2], trigger);

        if let Some((level, word)) = crossing_check {
            let bench = build_bench(&times, &marks, &signals, &[("lvl", level)]);
            let mut meas_edges = Vec::new();
            for k in 1..=(baseline.len() + 8) {
                let m = parse_measure(&format!("tran m when v(a)=lvl {word}={k}")).unwrap().measure(&bench);
                let Some(at) = m.value else { break };
                if meas_edges.last().is_none_or(|&prev| at > prev) {
                    meas_edges.push(at);
                }
            }
            let cycle_starts: Vec<f64> = baseline.iter().map(|c| c.start).collect();
            // A boundary on the final timestamp opens no positive-width cycle.
            let expected_starts: Vec<f64> = meas_edges.iter().copied().filter(|&at| at < t).collect();
            assert_eq!(cycle_starts.len(), expected_starts.len(), "case {case} crossing count");
            for (k, (a, e)) in cycle_starts.iter().zip(&expected_starts).enumerate() {
                assert_eq!(a.to_bits(), e.to_bits(), "case {case} crossing {k}: {a:?} != {e:?}");
            }
            for (k, c) in baseline.iter().enumerate() {
                if c.complete {
                    assert_eq!(c.end.to_bits(), meas_edges[k + 1].to_bits(), "case {case} cycle {k} end");
                }
            }
        }

        for c in &baseline {
            let exp1 = batch_expected(&times, &marks, &signals, c.start, c.end, "v(a)");
            let exp2 = batch_expected(&times, &marks, &signals, c.start, c.end, "i(v1)");
            assert_bits_eq(&c.signals[0], &exp1, &format!("fuzz case {case} cycle {} v(a)", c.index));
            assert_bits_eq(&c.signals[1], &exp2, &format!("fuzz case {case} cycle {} i(v1)", c.index));
        }
    }
}

#[test]
fn trigger_floor_ignores_quiet_start_noise_and_until_stops_finite_bursts() {
    // Quiet-start noise within +/-1e-17 V around 0 with floor = 1e-6 V, followed by 1 V oscillation.
    let times = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0];
    let marks = [Row::Point; 10];
    let vals = [1e-17, -1e-17, 1e-17, -1e-18, 0.9, -0.8, 0.8, -0.8, 0.8, 0.2];
    let signals = [("v(a)", "V", &vals[..])];
    let cycles = run_stream(
        &times,
        &marks,
        &[&vals],
        &[1],
        CycleTrigger::Crossing {
            signal: 1,
            level: 0.0,
            edge: CycleEdge::Rise,
            origin: None,
            holdoff: 0.0,
            periods: 1,
            floor: 1e-6,
            peak: None,
        },
    );
    // Crossings during 0..4 are sub-floor noise; leaving -1e-18 -> +0.9 at t=3..4 is leaving rest;
    // first true rise is -0.8 -> +0.8 at t = 5.5, second is at t = 7.5, plus trailing [7.5, 9.0].
    assert_eq!(cycles.len(), 2);
    assert_eq!((cycles[0].start, cycles[0].end, cycles[0].complete), (5.5, 7.5, true));
    assert_eq!((cycles[1].start, cycles[1].end, cycles[1].complete), (7.5, 9.0, false));
    for c in &cycles {
        let exp = batch_expected(&times, &marks, &signals, c.start, c.end, "v(a)");
        assert_bits_eq(&c.signals[0], &exp, "quiet-start floor");
    }

    // Finite-count burst (`until = Some(3.0)` on a 7 s run) emits 3 complete cycles and stops.
    let bt = [0.0, 1.0, 2.0, 3.0, 5.0, 7.0];
    let bm = [Row::Point; 6];
    let bv = [1.0, 2.0, 1.0, 0.0, 0.0, 0.0];
    let bcycles = run_stream(
        &bt,
        &bm,
        &[&bv],
        &[1],
        CycleTrigger::Period { origin: Some(0.0), period: 1.0, periods: 1, until: Some(3.0) },
    );
    assert_eq!(bcycles.len(), 3);
    assert!(bcycles.iter().all(|c| c.complete));
    assert_eq!((bcycles[0].start, bcycles[2].end), (0.0, 3.0));
}

#[test]
fn callback_stop_and_invalid_inputs_are_handled_cleanly() {
    let times = [0.0, 1.0, 2.0, 3.0, 4.0];
    let vals = [0.0, 1.0, 0.0, 1.0, 0.0];
    let mut acc = CycleAccumulator::new(
        2,
        &[1],
        CycleTrigger::Period { origin: Some(0.0), period: 1.0, periods: 1, until: None },
    )
    .unwrap();
    let mut seen = Vec::new();
    for (&t, &v) in times.iter().zip(&vals) {
        let cont = acc
            .push(t, &[t, v], Row::Point, &mut |view| {
                seen.push(view.index);
                view.index < 1
            })
            .unwrap();
        if !cont {
            break;
        }
    }
    assert!(!acc.finish(&mut |_| panic!("must not emit after callback returned false")).unwrap());
    assert_eq!(seen, vec![0, 1]);

    // Invalid configurations and rows are refused with clear Problem messages.
    assert!(CycleAccumulator::new(2, &[], CycleTrigger::Period { origin: None, period: 1.0, periods: 1, until: None }).is_err());
    assert!(CycleAccumulator::new(2, &[1, 1], CycleTrigger::Period { origin: None, period: 1.0, periods: 1, until: None }).is_err());
    assert!(CycleAccumulator::new(2, &[1], CycleTrigger::Period { origin: None, period: 0.0, periods: 1, until: None }).is_err());
    assert!(CycleAccumulator::new(2, &[1], CycleTrigger::Period { origin: Some(-1.0), period: 1.0, periods: 1, until: None }).is_err());

    let mut bad = CycleAccumulator::new(
        2,
        &[1],
        CycleTrigger::Period { origin: None, period: 1.0, periods: 1, until: None },
    )
    .unwrap();
    assert!(bad.push(0.0, &[0.0, 1.0], Row::Within, &mut |_| true).is_err());
    bad.push(1.0, &[1.0, 1.0], Row::Point, &mut |_| true).unwrap();
    assert!(bad.push(0.5, &[0.5, 1.0], Row::Point, &mut |_| true).is_err());
    assert!(bad.push(2.0, &[2.0, f64::NAN], Row::Point, &mut |_| true).is_err());

    // A complete stream ending on `Row::Within` is rejected, whereas an interrupted stream
    // (`finish_with(false, ...)`) drops the unbracketed `Within` tail and flushes up to the
    // last solved point with `complete == false`.
    let mut cut = CycleAccumulator::new(
        2,
        &[1],
        CycleTrigger::Period { origin: Some(0.0), period: 1.0, periods: 1, until: None },
    )
    .unwrap();
    cut.push(0.0, &[0.0, 0.0], Row::Point, &mut |_| true).unwrap();
    cut.push(0.4, &[0.4, 2.0], Row::Point, &mut |_| true).unwrap();
    cut.push(0.7, &[0.7, 9.0], Row::Within, &mut |_| true).unwrap();
    assert!(cut.finish_with(true, &mut |_| true).is_err());
    let mut partial = Vec::new();
    assert!(cut
        .finish_with(false, &mut |v| {
            partial.push(v.to_owned());
            true
        })
        .unwrap());
    assert_eq!(partial.len(), 1);
    assert!(!partial[0].complete);
    assert_eq!((partial[0].start, partial[0].end), (0.0, 0.4));

    // Early `origin < t_first` with duplicated first timestamp `[t_first, t_first]` collapses
    // the jump at `t_first`, matching `Rows::window` and `Curve::between`.
    let dup_t = [1.0, 1.0, 2.0, 3.0];
    let dup_m = [Row::Point, Row::After, Row::Point, Row::Point];
    let dup_y = [0.0, 2.0, 0.0, 2.0];
    let dup_sig = [("v(1)", "V", &dup_y[..])];
    let dup_cycles = run_stream(
        &dup_t,
        &dup_m,
        &[&dup_y],
        &[1],
        CycleTrigger::Crossing {
            signal: 1,
            level: 1.0,
            edge: CycleEdge::Rise,
            origin: Some(0.0),
            holdoff: 0.0,
            periods: 1,
            floor: 0.0,
            peak: Some(2.0),
        },
    );
    // Only the rising crossing at t = 2.5 triggers; [1.0, 1.0] at the start is collapsed.
    assert_eq!(dup_cycles.len(), 1);
    assert_eq!((dup_cycles[0].start, dup_cycles[0].end, dup_cycles[0].complete), (2.5, 3.0, false));
    let dup_exp = batch_expected(&dup_t, &dup_m, &dup_sig, 2.5, 3.0, "v(1)");
    assert_bits_eq(&dup_cycles[0].signals[0], &dup_exp, "early origin duplicate first");

    // Opposing huge values whose squares overflow (`+inf + -inf = NaN`) must return an overflow
    // error rather than a false zero RMS.
    let mut ovf = CycleAccumulator::new(
        2,
        &[1],
        CycleTrigger::Period { origin: Some(0.0), period: 1.0, periods: 1, until: None },
    )
    .unwrap();
    ovf.push(0.0, &[0.0, 1e200], Row::Point, &mut |_| true).unwrap();
    ovf.push(1.0, &[1.0, -1e200], Row::Point, &mut |_| true).unwrap();
    assert!(ovf.finish(&mut |_| true).is_err());

    // Trigger distance overflows return clean `Problem` errors instead of `NaN`, while finite
    // extreme spans (`[-1e308, 1e308]`) cross cleanly without `inf * 0 = NaN`.
    for (ts, trigs, level) in [
        (&[0.0, 1.0][..], &[1e308, -1.5e308][..], -1e308),
        (&[0.0, 1.0, 2.0, 3.0][..], &[0.0, 0.0, 1e308, 0.0][..], -1e308),
    ] {
        let mut t_acc = CycleAccumulator::new(
            2,
            &[1],
            CycleTrigger::Crossing {
                signal: 1,
                level,
                edge: CycleEdge::Cross,
                origin: None,
                holdoff: 0.0,
                periods: 1,
                floor: 0.0,
                peak: None,
            },
        )
        .unwrap();
        let mut failed = false;
        for (&t, &y) in ts.iter().zip(trigs) {
            if t_acc.push(t, &[t, y], Row::Point, &mut |_| true).is_err() {
                failed = true;
                break;
            }
        }
        assert!(failed, "expected trigger overflow error for {ts:?}");
    }

    let wide = run_stream(
        &[-1e308, 1e308],
        &[Row::Point, Row::Point],
        &[&[0.0, 0.0], &[1e308, -1e308]],
        &[1],
        CycleTrigger::Crossing {
            signal: 2,
            level: 0.0,
            edge: CycleEdge::Cross,
            origin: None,
            holdoff: 0.0,
            periods: 1,
            floor: 0.0,
            peak: None,
        },
    );
    assert_eq!(wide.len(), 1);
    assert_eq!((wide[0].start, wide[0].end, wide[0].complete), (0.0, 1e308, false));

    // Decimal multiples whose binary64 product misses `stop` by 1 ULP (`400 * 500n` vs `200u`,
    // and `3 * 0.1` vs `0.3`) emit exact complete cycles with no 1-ULP ghost tail.
    let buck_t = [0.0, 200e-6];
    let buck_m = [Row::Point, Row::Point];
    let buck_y = [1.8, 1.8];
    let buck_cycles = run_stream(
        &buck_t,
        &buck_m,
        &[&buck_y],
        &[1],
        CycleTrigger::Period { origin: Some(0.0), period: 500e-9, periods: 1, until: None },
    );
    assert_eq!(buck_cycles.len(), 400);
    assert!(buck_cycles.iter().all(|c| c.complete));

    let dec_t = [0.0, 0.1, 0.2, 0.3];
    let dec_m = [Row::Point; 4];
    let dec_y = [1.0, 2.0, 3.0, 4.0];
    let dec_cycles = run_stream(
        &dec_t,
        &dec_m,
        &[&dec_y],
        &[1],
        CycleTrigger::Period { origin: Some(0.0), period: 0.1, periods: 1, until: None },
    );
    assert_eq!(dec_cycles.len(), 3);
    assert!(dec_cycles.iter().all(|c| c.complete));
}

#[test]
fn exact_level_touches_with_positive_floor_never_extrapolate_and_match_meas_to_the_bit() {
    let floor = 1e-6;

    // 1. Slow sub-floor departure after an exact touch (`late.cir` pattern):
    //    `v(a)` reaches `level = 1` at 1u, stays at 1 until 2u, drifts to 0.9999995 (`0.5 uV < floor`)
    //    at 8u over many steps, and drops to 0 at 9u; `Fall` must open at 2u with `max <= 1` and exact `.meas` bits!
    let mut late_t = vec![0.0, 1e-6, 2e-6];
    let mut late_y = vec![0.0, 1.0, 1.0];
    for k in 1..=24 {
        let t = 2e-6 + (k as f64) * 0.25e-6;
        let y = 1.0 - 0.5e-6 * ((k as f64) / 24.0);
        late_t.push(t);
        late_y.push(y);
    }
    for &(t, y) in &[(8.05e-6, 0.95), (9e-6, 0.0), (10e-6, 1.0), (11e-6, 1.0), (17e-6, 0.9999995), (18e-6, 0.0), (20e-6, 0.0)] {
        late_t.push(t);
        late_y.push(y);
    }
    let late_b: Vec<f64> = late_t.iter().map(|&t| (t * 7e5).sin()).collect();
    let late_m = vec![Row::Point; late_t.len()];
    let late_sigs = [("v(a)", "V", &late_y[..]), ("v(b)", "V", &late_b[..])];

    for edge in [CycleEdge::Fall, CycleEdge::Cross, CycleEdge::Rise] {
        for periods in [1, 2] {
            let cycles = run_stream(
                &late_t,
                &late_m,
                &[&late_y, &late_b],
                &[1, 2],
                CycleTrigger::Crossing {
                    signal: 1,
                    level: 1.0,
                    edge,
                    origin: None,
                    holdoff: 0.0,
                    periods,
                    floor,
                    peak: None,
                },
            );
            assert!(!cycles.is_empty(), "edge={edge:?} periods={periods}");
            for c in &cycles {
                let exp_a = batch_expected(&late_t, &late_m, &late_sigs, c.start, c.end, "v(a)");
                let exp_b = batch_expected(&late_t, &late_sigs.iter().map(|_| Row::Point).collect::<Vec<_>>(), &late_sigs, c.start, c.end, "v(b)");
                assert_bits_eq(&c.signals[0], &exp_a, &format!("late {edge:?} p={periods} c={} v(a)", c.index));
                assert_bits_eq(&c.signals[1], &exp_b, &format!("late {edge:?} p={periods} c={} v(b)", c.index));
            }
        }
    }

    // 2. Sub-floor departure that returns to `level` without passing `floor` is cancelled cleanly
    //    and counted in `dropped_by_floor`.
    let wob_t = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0];
    let wob_m = [Row::Point; 8];
    let wob_y = [0.0, 1.0, 1.0 - 4e-7, 1.0, 0.0, 1.0, 1.0 - 4e-7, 0.0];
    let wob_sigs = [("v(a)", "V", &wob_y[..])];
    let mut wob_acc = CycleAccumulator::new(
        2,
        &[1],
        CycleTrigger::Crossing {
            signal: 1,
            level: 1.0,
            edge: CycleEdge::Fall,
            origin: None,
            holdoff: 0.0,
            periods: 1,
            floor,
            peak: None,
        },
    )
    .unwrap();
    let mut wob_cycles = Vec::new();
    for i in 0..wob_t.len() {
        wob_acc
            .push(wob_t[i], &[wob_t[i], wob_y[i]], wob_m[i], &mut |v| {
                wob_cycles.push(v.to_owned());
                true
            })
            .unwrap();
    }
    wob_acc
        .finish(&mut |v| {
            wob_cycles.push(v.to_owned());
            true
        })
        .unwrap();
    // Sub-floor dip at t = 1..3 was cancelled; real falls are at t = 3 and t = 5!
    assert_eq!(wob_acc.dropped_by_floor(), 1);
    assert_eq!(wob_cycles.len(), 2);
    assert_eq!((wob_cycles[0].start, wob_cycles[0].end, wob_cycles[0].complete), (3.0, 5.0, true));
    assert_eq!((wob_cycles[1].start, wob_cycles[1].end, wob_cycles[1].complete), (5.0, 7.0, false));
    for c in &wob_cycles {
        let exp = batch_expected(&wob_t, &wob_m, &wob_sigs, c.start, c.end, "v(a)");
        assert_bits_eq(&c.signals[0], &exp, "cancelled sub-floor wobble");
    }

    // 3. Randomized exact-touch streams (`L`, `L +/- 4e-7`, `L +/- 9e-7`, `L +/- 5e-6`, `L +/- 1`)
    //    with `Within` rows, `After` zero-width jumps, `floor = 1e-6`, `holdoff`, and `periods`.
    let mut rng = Rng(0x70c4_f100_2026_1230);
    for case in 0..160 {
        let level = match case % 3 {
            0 => 0.0,
            1 => 1.0,
            _ => -0.3,
        };
        let choices = [
            level,
            level,
            level + 4e-7,
            level - 4e-7,
            level + 9e-7,
            level - 9e-7,
            level + 5e-6,
            level - 5e-6,
            level + 1.0,
            level - 1.0,
            level + 0.3,
            level - 0.3,
        ];
        let n_steps = 10 + (rng.next_u64() as usize % 25);
        let mut times = vec![0.0];
        let mut marks = vec![Row::Point];
        let mut s1 = vec![choices[(rng.next_u64() as usize) % choices.len()]];
        let mut s2 = vec![rng.f64_signed()];
        let mut t = 0.0;
        for _ in 0..n_steps {
            if (rng.next_u64() % 8) == 0 {
                times.push(t);
                marks.push(Row::After);
                s1.push(choices[(rng.next_u64() as usize) % choices.len()]);
                s2.push(rng.f64_signed());
                continue;
            }
            let dt = (0.05 + rng.f64_unit() * 1.5) * 1e-6;
            let n_within = (rng.next_u64() % 3) as usize;
            for w in 1..=n_within {
                let frac = (w as f64) / ((n_within + 1) as f64);
                times.push(t + dt * frac);
                marks.push(Row::Within);
                s1.push(level + rng.f64_signed() * 2.0);
                s2.push(rng.f64_signed() * 3.0);
            }
            t += dt;
            times.push(t);
            marks.push(if rng.next_u64() % 6 == 0 { Row::After } else { Row::Point });
            s1.push(choices[(rng.next_u64() as usize) % choices.len()]);
            s2.push(rng.f64_signed());
        }
        let edge = match case % 3 {
            0 => CycleEdge::Rise,
            1 => CycleEdge::Fall,
            _ => CycleEdge::Cross,
        };
        let holdoff = if case % 4 == 0 { 0.3e-6 } else { 0.0 };
        let origin = if case % 5 == 0 { Some(1.0e-6) } else { None };
        let periods = 1 + ((case as u64 / 3) % 2);
        let cycles = run_stream(
            &times,
            &marks,
            &[&s1, &s2],
            &[1, 2],
            CycleTrigger::Crossing {
                signal: 1,
                level,
                edge,
                origin,
                holdoff,
                periods,
                floor,
                peak: None,
            },
        );
        let sigs = [("v(a)", "V", &s1[..]), ("i(v1)", "A", &s2[..])];
        for c in &cycles {
            let exp1 = batch_expected(&times, &marks, &sigs, c.start, c.end, "v(a)");
            let exp2 = batch_expected(&times, &marks, &sigs, c.start, c.end, "i(v1)");
            assert_bits_eq(&c.signals[0], &exp1, &format!("exact-touch fuzz {case} cycle {} v(a)", c.index));
            assert_bits_eq(&c.signals[1], &exp2, &format!("exact-touch fuzz {case} cycle {} i(v1)", c.index));
        }
    }
}

#[test]
fn equal_timestamp_rows_in_staged_cycle_and_initial_level_peak_match_meas() {
    let floor = 1e-6;

    // 1. Equal-timestamp rows while `StagedCycle` is genuinely active:
    //    Touching `level = 0.0` from `+1.0` at t = 2.0 and rebounding to `+0.4e-6` (`<= floor`)
    //    triggers `LeaveZero` -> `CrossingStep::StageAtLeft` (`StagedCycle` with `open_start = 2.0`,
    //    `closed = Some((0.5, 2.0))`). Then a second row arrives at the *exact same* timestamp:
    //    - Case A: second row at t = 3.0 stays sub-floor (`+0.7e-6`), then t = 4.0 confirms (`+1.0`).
    //    - Case B: second row at t = 3.0 confirms immediately (`+1.2`, `ConfirmStaged` on `r_time == l_time`).
    //    - Case C: second row at t = 3.0 drops to `-1.0` (`CancelStaged` on `r_time == l_time`, `dropped_by_floor = 1`),
    //      followed by a real rise at t = 3.5.
    //    - Case D: second row at t = 3.0 drops to `-1.0` (`CancelStaged`) and a third row at t = 3.0 jumps to `+1.0`
    //      (`Boundary` at t = 3.0).
    //    - Case E: exact touch at t = 2.0 (`0.0`), second row at t = 2.0 (`+0.4e-6` -> `pending_stage = true`),
    //      third row at t = 2.0 (`+1.0` -> `ConfirmStaged` while `pending_stage == true`).
    let cases: [(&str, &[f64], &[Row], &[f64], &[f64], u64, &[(f64, f64, bool)]); 5] = [
        (
            "stay-subfloor-at-equal-time-then-confirm",
            &[0.0, 1.0, 2.0, 3.0, 3.0, 4.0],
            &[Row::Point, Row::Point, Row::Point, Row::Point, Row::After, Row::Point],
            &[-1.0, 1.0, 0.0, 0.4e-6, 0.7e-6, 1.0],
            &[2.0, -1.0, 0.5, 1.25, 3.5, -2.0],
            0,
            &[(0.5, 2.0, true), (2.0, 4.0, false)],
        ),
        (
            "equal-time-confirm",
            &[0.0, 1.0, 2.0, 3.0, 3.0, 4.0],
            &[Row::Point, Row::Point, Row::Point, Row::Point, Row::After, Row::Point],
            &[-1.0, 1.0, 0.0, 0.4e-6, 1.2, 0.5],
            &[0.5, 1.5, -0.25, 0.75, 2.75, -1.5],
            0,
            &[(0.5, 2.0, true), (2.0, 4.0, false)],
        ),
        (
            "equal-time-cancel",
            &[0.0, 1.0, 2.0, 3.0, 3.0, 4.0],
            &[Row::Point, Row::Point, Row::Point, Row::Point, Row::After, Row::Point],
            &[-1.0, 1.0, 0.0, 0.4e-6, -1.0, 1.0],
            &[0.0, 1.0, 2.0, 3.0, -2.0, 1.5],
            1,
            &[(0.5, 3.5, true), (3.5, 4.0, false)],
        ),
        (
            "equal-time-cancel-then-same-timestamp-boundary",
            &[0.0, 1.0, 2.0, 3.0, 3.0, 3.0, 4.0],
            &[Row::Point, Row::Point, Row::Point, Row::Point, Row::After, Row::After, Row::Point],
            &[-1.0, 1.0, 0.0, 0.4e-6, -1.0, 1.0, 0.5],
            &[1.0, -2.0, 0.5, 1.5, -0.5, 2.5, -1.0],
            1,
            &[(0.5, 3.0, true), (3.0, 4.0, false)],
        ),
        (
            "pending-stage-and-confirm-at-one-timestamp",
            &[0.0, 1.0, 2.0, 2.0, 2.0, 3.0],
            &[Row::Point, Row::Point, Row::Point, Row::After, Row::After, Row::Point],
            &[-1.0, 1.0, 0.0, 0.4e-6, 1.0, 0.5],
            &[0.25, 1.0, 2.0, -0.5, 4.0, -1.0],
            0,
            &[(0.5, 2.0, true), (2.0, 3.0, false)],
        ),
    ];

    for (label, times, marks, trig_col, aux_col, expected_drops, expected_windows) in cases {
        let mut acc = CycleAccumulator::new(
            3,
            &[1, 2],
            CycleTrigger::Crossing {
                signal: 1,
                level: 0.0,
                edge: CycleEdge::Rise,
                origin: None,
                holdoff: 0.0,
                periods: 1,
                floor,
                peak: None,
            },
        )
        .unwrap();
        let mut cycles = Vec::new();
        for i in 0..times.len() {
            acc.push(times[i], &[times[i], trig_col[i], aux_col[i]], marks[i], &mut |v| {
                cycles.push(v.to_owned());
                true
            })
            .unwrap();
        }
        acc.finish(&mut |v| {
            cycles.push(v.to_owned());
            true
        })
        .unwrap();
        assert_eq!(acc.dropped_by_floor(), expected_drops, "{label} dropped_by_floor");
        assert_eq!(cycles.len(), expected_windows.len(), "{label}: got {cycles:?}");
        let sigs = [("v(a)", "V", trig_col), ("i(v1)", "A", aux_col)];
        for (c, &(es, ee, ec)) in cycles.iter().zip(expected_windows) {
            assert_eq!(c.complete, ec, "{label} cycle {}", c.index);
            assert!((c.start - es).abs() <= 1e-15 && (c.end - ee).abs() <= 1e-15, "{label}: ({}, {}) != ({es}, {ee})", c.start, c.end);
            let exp1 = batch_expected(times, marks, &sigs, c.start, c.end, "v(a)");
            let exp2 = batch_expected(times, marks, &sigs, c.start, c.end, "i(v1)");
            assert_bits_eq(&c.signals[0], &exp1, &format!("{label} cycle {} v(a)", c.index));
            assert_bits_eq(&c.signals[1], &exp2, &format!("{label} cycle {} i(v1)", c.index));
        }
    }

    // 2. Initial `running_peak = |level|` (`first_top.cir` cause): a pulse from 0 to 1 V with `level = 1.0`
    //    whose solved row just before the top lands at `1.0 - 8 * EPSILON = 1.0 - ROUNDING * (1 + 1)`,
    //    so `.meas` snaps that row to `1.0` using full-curve `peak = 1.0` (whereas `running_peak = 0`
    //    would compute `ROUNDING * (2 - 8 * EPSILON) < 8 * EPSILON` and miss that row!).
    let graze = 1.0 - 8.0 * f64::EPSILON;
    let pt = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
    let pm = [Row::Point; 7];
    let py = [0.0, graze, 1.0, 0.0, graze, 1.0, 0.0];
    let psigs = [("v(a)", "V", &py[..])];
    let bench = build_bench(&pt, &pm, &psigs, &[]);
    let w1 = meas_val("tran w1 when v(a)=1 rise=1", &bench);
    let w2 = meas_val("tran w2 when v(a)=1 rise=2", &bench);
    assert_eq!(w1, 1.0);
    assert_eq!(w2, 4.0);
    let p_cycles = run_stream(
        &pt,
        &pm,
        &[&py],
        &[1],
        CycleTrigger::Crossing {
            signal: 1,
            level: 1.0,
            edge: CycleEdge::Rise,
            origin: None,
            holdoff: 0.0,
            periods: 1,
            floor,
            peak: None,
        },
    );
    assert_eq!(p_cycles.len(), 2);
    assert_eq!(p_cycles[0].start.to_bits(), w1.to_bits());
    assert_eq!(p_cycles[0].end.to_bits(), w2.to_bits());
    for c in &p_cycles {
        assert_bits_eq(&c.signals[0], &batch_expected(&pt, &pm, &psigs, c.start, c.end, "v(a)"), "first_top v(a)");
    }
}
