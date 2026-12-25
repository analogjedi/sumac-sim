/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Breakpoints against a list made the slow way: every edge of every period.

use sumac_circuit::Wave;

/// Small reproducible random numbers.
struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (self.0 >> 33) % n
    }
}

fn pulse(delay: f64, rise: f64, fall: f64, width: f64, period: f64, cycles: f64) -> Wave {
    Wave::Pulse { v1: 0.0, v2: 1.0, delay, rise, fall, width, period, cycles }
}

/// Edges of the periods `first..last`, in order, those that coincide once.
fn edges(wave: &Wave, first: u64, last: u64) -> Vec<f64> {
    let Wave::Pulse { delay, rise, fall, width, period, cycles, .. } = *wave else { unreachable!("not a pulse") };
    let stop = if cycles > 0.0 { cycles * period } else { f64::INFINITY };
    let mut all = Vec::new();
    for k in first..last {
        for edge in [0.0, rise, rise + width, rise + width + fall] {
            let s = k as f64 * period + edge;
            if edge <= period && s < stop * (1.0 - 1e-12) {
                all.push(delay + s);
            }
        }
    }
    // The end of the train is a corner if the pulse is still under way there,
    // or ends just then.
    let last_period = (cycles - (cycles.ceil() - 1.0)) * period;
    if cycles > 0.0 && cycles <= last as f64 && last_period <= (rise + width + fall) * (1.0 + 1e-12) {
        all.push(delay + stop);
    }
    all.sort_by(f64::total_cmp);
    all.dedup_by(|a, b| (*a - *b).abs() <= 1e-12 * period + 1e-15 * b.abs());
    all
}

fn same(a: f64, b: f64, period: f64) -> bool {
    (a - b).abs() <= 1e-12 * period + 2e-15 * b.abs()
}

#[test]
fn pulse_corners_are_all_there_and_once() {
    let mut random = Random(1);
    for case in 0..4000 {
        // Times on a grid of eighths of the period, so that edges often coincide
        // with each other and with the period.
        let period = [1e-12, 3.3e-9, 1e-6, 0.7, 1e9][random.below(5) as usize];
        let mut eighths = |n: u64| random.below(n) as f64 * period / 8.0;
        let (rise, width, fall, delay) = (eighths(5), eighths(9), eighths(5), eighths(20));
        let cycles = [0.0, 1.0, 3.0, 2.25, 2.5, 7.0][random.below(6) as usize];
        let wave = pulse(delay, rise, fall, width, period, cycles);
        let expected = edges(&wave, 0, 10);
        let mut t = -period;
        let ahead: Vec<f64> = expected.iter().copied().filter(|&e| e > -period).collect();
        for e in ahead {
            let next = wave.next_corner(t);
            // A train without height changes nothing at coinciding edges.
            assert!(same(next, e, period), "case {case} {wave:?}: after {t:e} comes {e:e}, not {next:e}");
            t = next;
        }
        if cycles > 0.0 {
            assert_eq!(wave.next_corner(t), f64::INFINITY, "case {case} {wave:?}");
        }
    }
}

#[test]
fn corners_after_a_thousand_million_periods() {
    for (period, delay) in [(1e-12, 0.0), (1e-9, 3e-7), (0.3, 1.0), (1e6, 0.5)] {
        let (rise, width, fall) = (0.1 * period, 0.2 * period, 0.3 * period);
        let wave = pulse(delay, rise, fall, width, period, 0.0);
        let first = 1_000_000_000;
        let expected = edges(&wave, first, first + 50);
        let mut t = expected[0];
        for &e in &expected[1..] {
            let next = wave.next_corner(t);
            assert!(next > t && (next - e).abs() <= 1e-5 * period, "after {t:e} comes {e:e}, not {next:e}");
            t = next;
        }
    }
}

#[test]
fn a_full_pulse_train_has_a_corner_where_it_stops() {
    // The fall ends with the third period: the slope changes there.
    let wave = pulse(0.0, 1.0, 1.0, 2.0, 4.0, 3.0);
    assert_eq!(wave.next_corner(11.0), 12.0);
    // Without a fall time the value jumps there.
    let wave = pulse(0.0, 1.0, 0.0, 3.0, 4.0, 3.0);
    assert_eq!((wave.value(12.0), wave.value(12.5)), (1.0, 0.0));
    assert_eq!(wave.next_corner(9.0), 12.0);
    // The same times in units in which their sum is not exact.
    let wave = pulse(0.0, 0.1, 0.0, 0.2, 0.3, 3.0);
    assert!((wave.next_corner(0.7) - 0.9).abs() < 1e-12);
}

#[test]
fn a_repetition_from_before_the_first_point_waits_at_its_value() {
    let wave = Wave::Pwl { points: vec![(1.0, 0.0), (2.0, 1.0)], delay: 0.0, repeat_from: Some(0.0) };
    assert!(wave.check().is_ok());
    // One period after the time 0.5, which lies before the first point.
    assert_eq!(wave.value(2.5), 0.0);
    assert_eq!(wave.value(3.5), 0.5);
}

#[test]
fn repeated_pwl_corners_are_all_there_and_once() {
    let mut random = Random(2);
    for case in 0..2000 {
        let unit = [1e-12, 3.3e-10, 1e-3][random.below(3) as usize];
        let mut at = 0;
        let steps: Vec<u64> = (0..2 + random.below(5))
            .map(|_| {
                at += 1 + random.below(4);
                at
            })
            .collect();
        let points: Vec<(f64, f64)> = steps.iter().map(|&k| (k as f64 * unit, random.below(3) as f64)).collect();
        let from = random.below(at) as f64 * unit;
        let delay = random.below(10) as f64 * unit;
        let (last, length) = (points[points.len() - 1].0, points[points.len() - 1].0 - from);
        let wave = Wave::Pwl { points: points.clone(), delay, repeat_from: Some(from) };
        // Start far out every other time.
        let skip = if case % 2 == 0 { 0 } else { 1_000_000 };
        let mut expected: Vec<f64> = Vec::new();
        for k in skip..skip + 12 {
            for p in points.iter().filter(|p| k == 0 || p.0 > from) {
                expected.push(delay + k as f64 * length + p.0);
            }
        }
        expected.sort_by(f64::total_cmp);
        let mut t = expected[0];
        for &e in &expected[1..] {
            let next = wave.next_corner(t);
            assert!(
                (next - e).abs() <= 1e-6 * unit,
                "case {case} {wave:?} {last}: after {t:e} comes {e:e}, not {next:e}"
            );
            t = next;
        }
    }
}
