/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Integration tests for streaming per-cycle summaries (`Design::run_cycles`)
//! across `tstart > 0`, `uic` jumps at `0 s`, repeating sources, free-running
//! oscillators, multiple thread counts, and `.meas` parity.

use sumac::post::{CycleEdge, CycleSignal, CycleSummary};
use sumac::{Cancel, Control, CycleSpec, Design, ErrorKind, LoadOptions, Rules};
use std::path::Path;

fn parse_deck(text: &str) -> Design {
    Design::parse(text, Path::new("cycles.cir"), &LoadOptions::default()).unwrap()
}

/// Runs `.meas` cards over `[start, end]` on `base_deck` and checks parity with `actual`.
#[track_caller]
fn verify_against_meas(base_deck: &str, sig: &str, start: f64, end: f64, actual: &CycleSignal) {
    let body = base_deck.trim_end().strip_suffix(".end").unwrap_or(base_deck);
    let deck = format!(
        "{body}\n\
         .param c_ta={start:?} c_tb={end:?}\n\
         .meas tran m_integ integ {sig} from=c_ta to=c_tb\n\
         .meas tran m_avg avg {sig} from=c_ta to=c_tb\n\
         .meas tran m_rms rms {sig} from=c_ta to=c_tb\n\
         .meas tran m_min min {sig} from=c_ta to=c_tb\n\
         .meas tran m_min_at min_at {sig} from=c_ta to=c_tb\n\
         .meas tran m_max max {sig} from=c_ta to=c_tb\n\
         .meas tran m_max_at max_at {sig} from=c_ta to=c_tb\n\
         .meas tran m_pp pp {sig} from=c_ta to=c_tb\n\
         .meas tran m_first find {sig} at=c_ta\n\
         .meas tran m_last find {sig} at=c_tb\n\
         .end\n"
    );
    let outcome = parse_deck(&deck).simulate(&Rules::default(), &mut Control::default()).unwrap();
    let step = &outcome.steps[0];
    assert!(step.error.is_none(), "simulate error: {:?}", step.error);
    let get = |name: &str| {
        step.measured
            .iter()
            .find(|m| m.name == name)
            .and_then(|m| m.value)
            .unwrap_or_else(|| panic!("missing measurement {name}"))
    };
    let pairs = [
        ("integ", actual.integ, get("m_integ")),
        ("avg", actual.avg, get("m_avg")),
        ("rms", actual.rms, get("m_rms")),
        ("min", actual.min, get("m_min")),
        ("min_at", actual.min_at, get("m_min_at")),
        ("max", actual.max, get("m_max")),
        ("max_at", actual.max_at, get("m_max_at")),
        ("pp", actual.pp, get("m_pp")),
        ("first", actual.first, get("m_first")),
        ("last", actual.last, get("m_last")),
    ];
    for (name, a, e) in pairs {
        assert_eq!(
            a.to_bits(),
            e.to_bits(),
            "{sig} [{start:e}, {end:e}] {name}: cycle {a:?} != .meas {e:?}"
        );
    }
}

#[test]
fn tstart_inside_the_run_matches_meas_to_the_bit() {
    // `.tran` with tstart = 1.25 us > 0: tests both default origin (`tstart`) and explicit `origin = 0`.
    let deck = "\
pulsed load with tstart
vdd supply 0 1.8
rfeed supply out 1k
cout out 0 100p
iload out 0 pulse(10u 110u 100n 20n 20n 380n 1u)
.options method=trap reltol=1e-5
.save v(out) i(vdd)
.tran 10n 4.25u 1.25u
.end
";
    let design = parse_deck(deck);
    let mut from_tstart: Vec<CycleSummary> = Vec::new();
    let run = design
        .run_cycles(
            &CycleSpec::Period { origin: None, period: 1e-6, periods: 1 },
            &["v(out)", "i(vdd)"],
            &mut Control::default(),
            &mut |v| {
                from_tstart.push(v.to_owned());
                true
            },
        )
        .unwrap();
    assert!(run.error().is_none());
    assert_eq!(from_tstart.len(), 3);
    assert_eq!(
        from_tstart.iter().map(|c| (c.start, c.end, c.complete)).collect::<Vec<_>>(),
        vec![
            (1.25e-6, 1.25e-6 + 1e-6, true),
            (1.25e-6 + 1e-6, 1.25e-6 + 2.0 * 1e-6, true),
            (1.25e-6 + 2.0 * 1e-6, 1.25e-6 + 3.0 * 1e-6, true),
        ]
    );
    for c in &from_tstart {
        verify_against_meas(deck, "v(out)", c.start, c.end, &c.signals[0]);
        verify_against_meas(deck, "i(vdd)", c.start, c.end, &c.signals[1]);
    }

    // Explicit origin = 0 aligns to [2u, 3u], [3u, 4u], plus trailing partial [4u, 4.25u].
    let mut aligned: Vec<CycleSummary> = Vec::new();
    design
        .run_cycles(
            &CycleSpec::Period { origin: Some(0.0), period: 1e-6, periods: 1 },
            &["v(out)", "i(vdd)"],
            &mut Control::default(),
            &mut |v| {
                aligned.push(v.to_owned());
                true
            },
        )
        .unwrap();
    assert_eq!(aligned.len(), 3);
    assert_eq!((aligned[0].start, aligned[0].end, aligned[0].complete), (2e-6, 3e-6, true));
    assert_eq!((aligned[1].start, aligned[1].end, aligned[1].complete), (3e-6, 4e-6, true));
    assert_eq!((aligned[2].start, aligned[2].end, aligned[2].complete), (4e-6, 4.25e-6, false));
    for c in &aligned {
        verify_against_meas(deck, "v(out)", c.start, c.end, &c.signals[0]);
        verify_against_meas(deck, "i(vdd)", c.start, c.end, &c.signals[1]);
    }
}

#[test]
fn uic_start_with_jump_at_zero_matches_meas_to_the_bit() {
    // Contradictory `.ic` + ideal switch jump at 0 s under `uic`.
    let deck = "\
buck start with uic
vin in 0 5
vg g 0 pulse(0 1 0 5n 5n 245n 500n)
s1 in sw g 0 sw_hi
s2 sw 0 g 0 sw_lo
.model sw_hi sw vt=0.5 vh=0 ron=50m roff=1meg
.model sw_lo sw vt=0.5 vh=0 ron=1meg roff=50m
l1 sw out 2u ic=0.4
c1 out 0 1u ic=2.5
rload out 0 2
.save v(sw) v(out) i(vin) i(l1)
.tran 10n 1.75u uic
.end
";
    let design = parse_deck(deck);
    let mut cycles: Vec<CycleSummary> = Vec::new();
    let run = design
        .run_cycles(
            &CycleSpec::Source { source: "vg".into(), origin: None, periods: 1 },
            &["v(sw)", "v(out)", "i(vin)", "i(l1)"],
            &mut Control::default(),
            &mut |v| {
                cycles.push(v.to_owned());
                true
            },
        )
        .unwrap();
    assert!(run.error().is_none(), "run error: {:?}", run.error());
    assert_eq!(cycles.len(), 4);
    assert!(cycles[0].complete && cycles[1].complete && cycles[2].complete && !cycles[3].complete);
    for c in &cycles {
        for (j, sig) in ["v(sw)", "v(out)", "i(vin)", "i(l1)"].iter().enumerate() {
            verify_against_meas(deck, sig, c.start, c.end, &c.signals[j]);
        }
    }
}

#[test]
fn ring_oscillator_crossing_cycles_are_bit_identical_across_threads_and_match_meas() {
    let deck = include_str!("../../../examples/ring.cir");
    let spec = CycleSpec::Crossing {
        signal: "v(a)".into(),
        level: 0.9,
        edge: CycleEdge::Rise,
        origin: Some(0.5e-9),
        holdoff: 100e-12,
        periods: 1,
        peak: None,
    };
    let run_with_threads = |threads: usize| -> Vec<CycleSummary> {
        let mut d = parse_deck(deck);
        d.set_option("threads", threads as f64).unwrap();
        let mut out = Vec::new();
        let run = d
            .run_cycles(&spec, &["v(a)", "i(vdd)"], &mut Control::default(), &mut |v| {
                out.push(v.to_owned());
                true
            })
            .unwrap();
        assert!(run.error().is_none());
        out
    };

    let c1 = run_with_threads(1);
    assert!(c1.len() >= 10, "expected >= 10 ring periods, got {}", c1.len());
    for threads in [4, 16] {
        let cn = run_with_threads(threads);
        assert_eq!(cn.len(), c1.len());
        for (a, b) in cn.iter().zip(&c1) {
            assert_eq!(
                (a.index, a.start.to_bits(), a.end.to_bits(), a.points, a.complete),
                (b.index, b.start.to_bits(), b.end.to_bits(), b.points, b.complete)
            );
            for (sa, sb) in a.signals.iter().zip(&b.signals) {
                for (xa, xb) in sa.as_array().into_iter().zip(sb.as_array()) {
                    assert_eq!(xa.to_bits(), xb.to_bits(), "threads={threads}");
                }
            }
        }
    }

    // Check period (~399.4 ps) and exact `.meas` parity on first, middle, and trailing cycles.
    for &idx in &[0, c1.len() / 2, c1.len() - 1] {
        let c = &c1[idx];
        if c.complete {
            let period_ps = (c.end - c.start) * 1e12;
            assert!((period_ps - 399.4).abs() < 5.0, "unexpected ring period {period_ps} ps");
        }
        verify_against_meas(deck, "v(a)", c.start, c.end, &c.signals[0]);
        verify_against_meas(deck, "i(vdd)", c.start, c.end, &c.signals[1]);
    }
}

#[test]
fn repeating_sin_and_pwl_sources_work_and_non_periodic_sources_are_refused() {
    let sin_deck = "s\nv1 a 0 sin(0 2 1meg 100n 0)\nr1 a 0 1k\n.tran 20n 2.1u\n.end\n";
    let mut sin_cycles = Vec::new();
    parse_deck(sin_deck)
        .run_cycles(
            &CycleSpec::Source { source: "v1".into(), origin: None, periods: 1 },
            &["v(a)", "i(v1)"],
            &mut Control::default(),
            &mut |v| {
                sin_cycles.push(v.to_owned());
                true
            },
        )
        .unwrap();
    assert_eq!(sin_cycles.len(), 2);
    assert!(sin_cycles.iter().all(|c| c.complete));
    assert!((sin_cycles[0].start - 100e-9).abs() < 1e-18 && (sin_cycles[0].end - 1.1e-6).abs() < 1e-18);

    // Repeating PWL with `r=` and `td=`: onset = td + r = 0.3u + 1u = 1.3u, period = 2u - 1u = 1u.
    let pwl_deck = "p\nv1 a 0 pwl(0 0 1u 1 1.5u 2 2u 1 r=1u td=0.3u)\nr1 a 0 1k\n.tran 20n 3.3u\n.end\n";
    let mut pwl_cycles = Vec::new();
    parse_deck(pwl_deck)
        .run_cycles(
            &CycleSpec::Source { source: "v1".into(), origin: None, periods: 1 },
            &["v(a)", "i(v1)"],
            &mut Control::default(),
            &mut |v| {
                pwl_cycles.push(v.to_owned());
                true
            },
        )
        .unwrap();
    assert_eq!(pwl_cycles.len(), 2);
    assert!(pwl_cycles.iter().all(|c| c.complete));
    assert!((pwl_cycles[0].start - 1.3e-6).abs() < 1e-18 && (pwl_cycles[1].end - 3.3e-6).abs() < 1e-18);
    for c in &pwl_cycles {
        verify_against_meas(pwl_deck, "v(a)", c.start, c.end, &c.signals[0]);
        verify_against_meas(pwl_deck, "i(v1)", c.start, c.end, &c.signals[1]);
    }

    // Finite-count PULSE (`N = 3` pulses of 1 us over a 7 us run) emits the 3 active pulses and stops.
    let burst_deck = "b\nv1 a 0 pulse(0 1 0 1n 1n 500n 1u 3)\nr1 a 0 1k\n.tran 20n 7u\n.end\n";
    let mut burst_cycles = Vec::new();
    parse_deck(burst_deck)
        .run_cycles(
            &CycleSpec::Source { source: "v1".into(), origin: None, periods: 1 },
            &["v(a)"],
            &mut Control::default(),
            &mut |v| {
                burst_cycles.push(v.to_owned());
                true
            },
        )
        .unwrap();
    assert_eq!(burst_cycles.len(), 3);
    assert!(burst_cycles.iter().all(|c| c.complete));
    assert!((burst_cycles[2].end - 3e-6).abs() < 1e-18);

    // Damped sine and DC source are refused before step 1.
    let damped = "s\nv1 a 0 sin(0 2 1meg 0 1e5)\nr1 a 0 1k\n.tran 20n 2u\n.end\n";
    let err = parse_deck(damped)
        .run_cycles(
            &CycleSpec::Source { source: "v1".into(), origin: None, periods: 1 },
            &["v(a)"],
            &mut Control::default(),
            &mut |_| true,
        )
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::Argument);

    let dc = "s\nv1 a 0 1.8\nr1 a 0 1k\n.tran 20n 2u\n.end\n";
    let err = parse_deck(dc)
        .run_cycles(
            &CycleSpec::Source { source: "v1".into(), origin: None, periods: 1 },
            &["v(a)"],
            &mut Control::default(),
            &mut |_| true,
        )
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::Argument);

    // Pre-cancelled run exits cleanly with Cancelled.
    let cancel = Cancel::new();
    cancel.request();
    let mut ctrl = Control::new(cancel);
    let run = parse_deck(sin_deck)
        .run_cycles(
            &CycleSpec::Period { origin: None, period: 1e-6, periods: 1 },
            &["v(a)"],
            &mut ctrl,
            &mut |_| true,
        )
        .unwrap();
    assert_eq!(run.error().unwrap().kind, ErrorKind::Cancelled);

    // `examples/buck.cir` (`500n` clock over `200u`, where `400 * 500e-9` is 1 ULP below `200e-6`)
    // emits 400 complete cycles with no trailing 1-ULP ghost sliver.
    let buck = include_str!("../../../examples/buck.cir");
    let mut buck_cycles = Vec::new();
    let buck_run = parse_deck(buck)
        .run_cycles(
            &CycleSpec::Source { source: "vg".into(), origin: None, periods: 1 },
            &["v(out)", "i(l1)"],
            &mut Control::default(),
            &mut |v| {
                buck_cycles.push(v.to_owned());
                true
            },
        )
        .unwrap();
    assert!(buck_run.error().is_none());
    assert_eq!(buck_cycles.len(), 400);
    assert!(buck_cycles.iter().all(|c| c.complete));
}

#[test]
fn quiet_start_crossing_matches_meas_and_edge_cases_warn_or_refuse() {
    // Decaying LC tank at 1e-17 V for 5 us, then driven at 1 V (`reader/d/osc.cir`).
    let osc = "\
decaying tank then drive
i1 0 a pulse(0 1m 5u 1n 1n 1u 2u)
l1 a 0 10u ic=1e-19
c1 a 0 1n
r1 a 0 1k
.tran 10n 12u uic
.end
";
    for (edge, word) in [(CycleEdge::Rise, "rise"), (CycleEdge::Fall, "fall"), (CycleEdge::Cross, "cross")] {
        let mut cycles = Vec::new();
        parse_deck(osc)
            .run_cycles(
                &CycleSpec::Crossing {
                    signal: "v(a)".into(),
                    level: 0.0,
                    edge,
                    origin: None,
                    holdoff: 0.0,
                    periods: 1,
                    peak: None,
                },
                &["v(a)"],
                &mut Control::default(),
                &mut |v| {
                    cycles.push(v.to_owned());
                    true
                },
            )
            .unwrap();
        let meas_cards: String = (1..=cycles.len() + 2)
            .map(|k| format!(".meas tran q{k} when v(a)=0 {word}={k}\n"))
            .collect();
        let m_deck = osc.replace(".end\n", &format!("{meas_cards}.end\n"));
        let outcome = parse_deck(&m_deck).simulate(&Rules::default(), &mut Control::default()).unwrap();
        let mut when_times = Vec::new();
        for m in &outcome.steps[0].measured {
            if let Some(v) = m.value {
                if when_times.last().is_none_or(|&prev| v > prev) {
                    when_times.push(v);
                }
            }
        }
        assert_eq!(cycles.len(), when_times.len(), "{word}");
        if edge == CycleEdge::Rise {
            assert_eq!(cycles.len(), 10);
            assert!((cycles[0].start - 5.6296e-6).abs() < 1e-9, "start={}", cycles[0].start);
        }
        for (k, (c, &w)) in cycles.iter().zip(&when_times).enumerate() {
            assert_eq!(c.start.to_bits(), w.to_bits(), "{word} cycle {k} start");
            verify_against_meas(osc, "v(a)", c.start, c.end, &c.signals[0]);
        }
    }

    // Excessive cycle count (> 1e9) is refused before step 1.
    let rc = "rc\nv1 in 0 1\nr1 in out 1k\nc1 out 0 1n\n.tran 10n 20u\n.end\n";
    let err = parse_deck(rc)
        .run_cycles(
            &CycleSpec::Period { origin: None, period: 1e-25, periods: 1 },
            &["v(out)"],
            &mut Control::default(),
            &mut |_| true,
        )
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::Argument);
    assert!(err.to_string().contains("1e9"), "{err}");

    // Trigger that never fires warns with signal name and time window.
    let run = parse_deck(rc)
        .run_cycles(
            &CycleSpec::Crossing {
                signal: "v(out)".into(),
                level: 5.0,
                edge: CycleEdge::Rise,
                origin: None,
                holdoff: 0.0,
                periods: 1,
                peak: None,
            },
            &["v(out)"],
            &mut Control::default(),
            &mut |_| true,
        )
        .unwrap();
    assert!(run.warnings.iter().any(|w| w.contains("v(out)") && w.contains("20 us")), "{:?}", run.warnings);
}

#[test]
fn exact_touches_clipped_waves_and_random_pwls_with_floor_match_meas_to_the_bit() {
    // 1. Pulse whose top is `level` (`min_fall.cir`) and pulse whose bottom is `level`:
    //    compare ALL 10 values of every cycle bit-for-bit against `.meas`.
    let pulse_deck = "\
pulse top and bottom touches
v1 a 0 pulse(0 1 0 0.1m 0.1m 0.1m 4m)
r1 a 0 1k
.save v(a) i(v1)
.tran 10u 20m
.end
";
    for (edge, level) in [
        (CycleEdge::Fall, 1.0),
        (CycleEdge::Cross, 1.0),
        (CycleEdge::Rise, 0.0),
        (CycleEdge::Cross, 0.0),
    ] {
        let mut cycles = Vec::new();
        let run = parse_deck(pulse_deck)
            .run_cycles(
                &CycleSpec::Crossing {
                    signal: "v(a)".into(),
                    level,
                    edge,
                    origin: None,
                    holdoff: 0.0,
                    periods: 1,
                    peak: None,
                },
                &["v(a)", "i(v1)"],
                &mut Control::default(),
                &mut |v| {
                    cycles.push(v.to_owned());
                    true
                },
            )
            .unwrap();
        assert!(run.error().is_none());
        assert!(!cycles.is_empty(), "{edge:?} level={level}");
        for c in &cycles {
            assert!(c.signals[0].max <= 1.0 && c.signals[0].min >= 0.0, "out-of-range pulse value: {:?}", c.signals[0]);
            verify_against_meas(pulse_deck, "v(a)", c.start, c.end, &c.signals[0]);
            verify_against_meas(pulse_deck, "i(v1)", c.start, c.end, &c.signals[1]);
        }
    }

    // 2. Clipped sine wave touching its top (+0.8 V) and bottom (-0.8 V) clip levels exactly.
    let clipped_deck = "\
clipped wave
v1 raw 0 sin(0 1.2 1meg)
rraw raw 0 1k
bclip clip 0 v=min(0.8,max(-0.8,v(raw)))
rclip clip 0 1k
.save v(clip) v(raw)
.tran 10n 5.5u 0 10n
.end
";
    for (edge, level) in [
        (CycleEdge::Fall, 0.8),
        (CycleEdge::Rise, -0.8),
        (CycleEdge::Cross, 0.8),
    ] {
        let mut cycles = Vec::new();
        parse_deck(clipped_deck)
            .run_cycles(
                &CycleSpec::Crossing {
                    signal: "v(clip)".into(),
                    level,
                    edge,
                    origin: None,
                    holdoff: 0.0,
                    periods: 1,
                    peak: None,
                },
                &["v(clip)", "v(raw)"],
                &mut Control::default(),
                &mut |v| {
                    cycles.push(v.to_owned());
                    true
                },
            )
            .unwrap();
        assert!(!cycles.is_empty());
        for c in &cycles {
            verify_against_meas(clipped_deck, "v(clip)", c.start, c.end, &c.signals[0]);
            verify_against_meas(clipped_deck, "v(raw)", c.start, c.end, &c.signals[1]);
        }
    }

    // 3. Slow sub-floor departure (`late.cir` & `touch_cross.cir`): max never exceeds 1.0 V, matches `.meas` to the bit.
    let touch_cross = "\
touch_cross
v1 a 0 pwl(0 0 1u 1 2u 1 8u 0.9999995 9u 0 10u 1 11u 1 17u 0.9999995 18u 0 20u 0)
v2 b 0 sin(0 1 0.7meg)
r1 a 0 1k
r2 b 0 1k
.save v(a) v(b)
.tran 0.05u 20u 0 0.05u
.end
";
    for edge in [CycleEdge::Fall, CycleEdge::Cross] {
        let mut cycles = Vec::new();
        parse_deck(touch_cross)
            .run_cycles(
                &CycleSpec::Crossing {
                    signal: "v(a)".into(),
                    level: 1.0,
                    edge,
                    origin: None,
                    holdoff: 0.0,
                    periods: 1,
                    peak: None,
                },
                &["v(a)", "v(b)"],
                &mut Control::default(),
                &mut |v| {
                    cycles.push(v.to_owned());
                    true
                },
            )
            .unwrap();
        assert!(!cycles.is_empty());
        for c in &cycles {
            assert!(c.signals[0].max <= 1.0);
            verify_against_meas(touch_cross, "v(a)", c.start, c.end, &c.signals[0]);
            verify_against_meas(touch_cross, "v(b)", c.start, c.end, &c.signals[1]);
        }
    }

    // 4. Random PWL circuits containing exact touches (`L`, `L +/- 4e-7`, `L +/- 9e-7`, `L +/- 5e-6`, `L +/- 1`).
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = || -> u64 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for case in 0..45 {
        let level = [0.0, 1.0, -0.3][case % 3];
        let vals = [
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
        let n_pts = 8 + (next() as usize % 16);
        let mut t_us = 0.0;
        let mut pwl = Vec::new();
        for _ in 0..n_pts {
            let v = vals[(next() as usize) % vals.len()];
            pwl.push(format!("{t_us:.4}u {v:?}"));
            t_us += [0.05, 0.5, 1.0, 2.0][(next() as usize) % 4];
        }
        let deck = format!(
            "fz_{case}\nv1 a 0 pwl({})\nv2 b 0 sin(0 1 0.71meg)\nr1 a 0 1k\nr2 b 0 1k\n.save v(a) v(b)\n.tran 0.05u {t_us:.4}u\n.end\n",
            pwl.join(" ")
        );
        let edge = [CycleEdge::Rise, CycleEdge::Fall, CycleEdge::Cross][case % 3];
        let holdoff = if case % 4 == 0 { 0.4e-6 } else { 0.0 };
        let origin = if case % 5 == 0 { Some(1.0e-6) } else { None };
        let mut cycles = Vec::new();
        let run = parse_deck(&deck)
            .run_cycles(
                &CycleSpec::Crossing {
                    signal: "v(a)".into(),
                    level,
                    edge,
                    origin,
                    holdoff,
                    periods: 1,
                    peak: None,
                },
                &["v(a)", "v(b)"],
                &mut Control::default(),
                &mut |v| {
                    cycles.push(v.to_owned());
                    true
                },
            )
            .unwrap();
        assert!(run.error().is_none());
        for c in &cycles {
            verify_against_meas(&deck, "v(a)", c.start, c.end, &c.signals[0]);
            verify_against_meas(&deck, "v(b)", c.start, c.end, &c.signals[1]);
        }
    }
}

#[test]
fn floor_drop_warnings_current_floor_finite_pulse_periods_and_exact_1e9_budget_hold() {
    // 1. Sub-vntol voltage sine (100 nV, 9 rises) warns naming count, vntol = 1 uV, and remedy.
    let tiny_v = "tv\nv1 a 0 sin(0 1e-7 1meg)\nr1 a 0 1k\n.save v(a)\n.tran 20n 10u\n.end\n";
    let run_v = parse_deck(tiny_v)
        .run_cycles(
            &CycleSpec::Crossing {
                signal: "v(a)".into(),
                level: 0.0,
                edge: CycleEdge::Rise,
                origin: None,
                holdoff: 0.0,
                periods: 1,
                peak: None,
            },
            &["v(a)"],
            &mut Control::default(),
            &mut |_| true,
        )
        .unwrap();
    assert!(
        run_v.warnings.iter().any(|w| w.contains("9 rising crossings of v(a)")
            && w.contains("vntol = 1 uV")
            && w.contains("lower vntol")
            && w.contains("no cycles were recorded")),
        "{:?}",
        run_v.warnings
    );

    // 2. Current trigger uses `abstol`: 0.1 pA gives 0 cycles + abstol warning; lowering abstol=10f restores cycles.
    let tiny_i = "ti\ni1 0 a sin(0 0.1p 1meg)\nr1 a 0 1meg\nv1 a 0 0\n.save i(v1)\n.tran 20n 5u\n.end\n";
    let run_i = parse_deck(tiny_i)
        .run_cycles(
            &CycleSpec::Crossing {
                signal: "i(v1)".into(),
                level: 0.0,
                edge: CycleEdge::Rise,
                origin: None,
                holdoff: 0.0,
                periods: 1,
                peak: None,
            },
            &["i(v1)"],
            &mut Control::default(),
            &mut |_| true,
        )
        .unwrap();
    assert!(
        run_i.warnings.iter().any(|w| w.contains("abstol = 1 pA") && w.contains("lower abstol")),
        "{:?}",
        run_i.warnings
    );
    let mut d_low_i = parse_deck(tiny_i);
    d_low_i.set_option("abstol", 1e-14).unwrap();
    let mut cyc_i = Vec::new();
    let run_i2 = d_low_i
        .run_cycles(
            &CycleSpec::Crossing {
                signal: "i(v1)".into(),
                level: 0.0,
                edge: CycleEdge::Rise,
                origin: None,
                holdoff: 0.0,
                periods: 1,
                peak: None,
            },
            &["i(v1)"],
            &mut Control::default(),
            &mut |v| {
                cyc_i.push(v.to_owned());
                true
            },
        )
        .unwrap();
    assert!(!cyc_i.is_empty() && run_i2.warnings.is_empty());

    // 3. Decaying tank emits cycles while > vntol and ALSO warns with the count of tail crossings left out by vntol.
    let decay = "d\nl1 a 0 1u ic=0\nc1 a 0 1n ic=1\nr1 a 0 300\n.save v(a)\n.options reltol=1e-5\n.tran 2n 10u 0 2n uic\n.end\n";
    let mut decay_cyc = Vec::new();
    let run_d = parse_deck(decay)
        .run_cycles(
            &CycleSpec::Crossing {
                signal: "v(a)".into(),
                level: 0.0,
                edge: CycleEdge::Rise,
                origin: None,
                holdoff: 0.0,
                periods: 1,
                peak: None,
            },
            &["v(a)"],
            &mut Control::default(),
            &mut |v| {
                decay_cyc.push(v.to_owned());
                true
            },
        )
        .unwrap();
    assert!(decay_cyc.len() > 30);
    assert!(
        run_d.warnings.iter().any(|w| w.contains("crossings of v(a)")
            && w.contains("vntol = 1 uV")
            && !w.contains("no cycles were recorded")),
        "{:?}",
        run_d.warnings
    );

    // 4. `origin` inside the run reports the searched window `[max(origin, start), stop]`, not `[0 s, stop]`.
    let good = "g\nv1 a 0 sin(0 1 1meg)\nr1 a 0 1k\n.save v(a)\n.tran 10n 3.5u\n.end\n";
    let run_g = parse_deck(good)
        .run_cycles(
            &CycleSpec::Crossing {
                signal: "v(a)".into(),
                level: 0.5,
                edge: CycleEdge::Rise,
                origin: Some(3.2e-6),
                holdoff: 0.0,
                periods: 1,
                peak: None,
            },
            &["v(a)"],
            &mut Control::default(),
            &mut |_| true,
        )
        .unwrap();
    assert!(
        run_g.warnings.iter().any(|w| w.contains("between 3.2 us and 3.5 us")),
        "{:?}",
        run_g.warnings
    );

    // 5. Finite PULSE with `periods = 2` produces `complete = false` in the middle of the run after pulse 3,
    //    and `origin` inside a pulse starts there cleanly.
    let fp = "fp\nv1 a 0 pulse(0 1 100n 1n 1n 500n 1u 3)\nr1 a 0 1k\n.save v(a)\n.tran 20n 7u\n.end\n";
    let mut fp_cyc = Vec::new();
    parse_deck(fp)
        .run_cycles(
            &CycleSpec::Source { source: "v1".into(), origin: None, periods: 2 },
            &["v(a)"],
            &mut Control::default(),
            &mut |v| {
                fp_cyc.push(v.to_owned());
                true
            },
        )
        .unwrap();
    assert_eq!(fp_cyc.len(), 2);
    assert!(fp_cyc[0].complete && !fp_cyc[1].complete);
    assert!((fp_cyc[1].start - 2.1e-6).abs() < 1e-18 && (fp_cyc[1].end - 3.1e-6).abs() < 1e-18);

    let mut fp_orig = Vec::new();
    parse_deck(fp)
        .run_cycles(
            &CycleSpec::Source { source: "v1".into(), origin: Some(0.5e-6), periods: 1 },
            &["v(a)"],
            &mut Control::default(),
            &mut |v| {
                fp_orig.push(v.to_owned());
                true
            },
        )
        .unwrap();
    assert_eq!(fp_orig.len(), 3);
    assert!(fp_orig[0].complete && fp_orig[1].complete && !fp_orig[2].complete);
    assert!((fp_orig[0].start - 0.5e-6).abs() < 1e-18 && (fp_orig[2].end - 3.1e-6).abs() < 1e-18);

    // 6. Budget edge: `20 us / 20 fs = 1e9` is accepted; `1e-30 s` is refused with seconds rather than `as`.
    let rc20 = "rc\nv1 in 0 1\nr1 in out 1k\n.save v(out)\n.tran 10u 20u\n.end\n";
    let ok_1e9 = parse_deck(rc20)
        .run_cycles(
            &CycleSpec::Period { origin: Some(25e-6), period: 2e-14, periods: 1 },
            &["v(out)"],
            &mut Control::default(),
            &mut |_| true,
        )
        .unwrap();
    assert!(ok_1e9.warnings.iter().any(|w| w.contains("not before the end")), "{:?}", ok_1e9.warnings);

    let err_tiny = parse_deck(rc20)
        .run_cycles(
            &CycleSpec::Period { origin: None, period: 1e-30, periods: 1 },
            &["v(out)"],
            &mut Control::default(),
            &mut |_| true,
        )
        .unwrap_err();
    assert!(err_tiny.to_string().contains("1e-30 s"), "{err_tiny}");
}
