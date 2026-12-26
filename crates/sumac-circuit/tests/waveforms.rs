/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Source waveforms: values against ngspice, and corners against the shape of
//! the waveforms themselves.

#[path = "common/raw.rs"]
mod raw;

use sumac_circuit::{Source, Wave};

/// The sources of `ngspice/waves.cir`, by the node they drive.
fn deck() -> Vec<(String, Source)> {
    let lines = include_str!("ngspice/waves.cir").lines().filter(|l| l.starts_with('v'));
    lines.map(|l| (l.split(' ').nth(1).unwrap().to_string(), source(l))).collect()
}

fn source(line: &str) -> Source {
    let numbers = |s: &str| -> Vec<f64> { s.split(' ').map(|n| n.parse().unwrap()).collect() };
    let after = |key: &str| line.split_once(key).map(|(_, rest)| rest.split(' ').next().unwrap().parse().unwrap());
    let (head, rest) = line.split_once('(').unwrap();
    let mut a = numbers(rest.split_once(')').unwrap().0);
    let given = a.len();
    a.resize(given.max(8), 0.0);
    let wave = match head.rsplit(' ').next().unwrap() {
        "pulse" => Wave::Pulse {
            v1: a[0],
            v2: a[1],
            delay: a[2],
            rise: a[3],
            fall: a[4],
            width: a[5],
            period: a[6],
            cycles: a[7],
        },
        "sin" => Wave::Sin { offset: a[0], amplitude: a[1], freq: a[2], delay: a[3], damping: a[4], phase: a[5] },
        "exp" => Wave::Exp { v1: a[0], v2: a[1], rise_delay: a[2], rise_tau: a[3], fall_delay: a[4], fall_tau: a[5] },
        "pwl" => Wave::Pwl {
            points: a[..given].as_chunks::<2>().0.iter().map(|p| (p[0], p[1])).collect(),
            delay: after("td=").unwrap_or(0.0),
            repeat_from: after("r="),
        },
        "sffm" => Wave::Sffm {
            offset: a[0],
            amplitude: a[1],
            carrier: a[2],
            index: a[3],
            signal: a[4],
            delay: a[5],
            phase_s: a[6],
            phase_c: a[7],
        },
        "am" => Wave::Am {
            offset: a[0],
            modulation_offset: a[1],
            amplitude: a[2],
            modulating: a[3],
            carrier: a[4],
            delay: a[5],
            phase_m: a[6],
            phase_c: a[7],
        },
        other => panic!("{other}"),
    };
    let s = Source { dc: after("dc "), ..Source::wave(wave) };
    s.check().unwrap();
    s
}

/// All corners in `0..stop`, found the way an engine does.
fn corners(s: &Source, stop: f64) -> Vec<f64> {
    let mut found = Vec::new();
    let mut t = 0.0;
    loop {
        t = s.next_corner(t);
        if t >= stop {
            return found;
        }
        found.push(t);
        assert!(found.len() < 1_000_000);
    }
}

#[test]
fn values_equal_ngspice() {
    let plots = raw::read(include_bytes!("ngspice/waves.raw"));
    let (op, tran) = (&plots[0], &plots[1]);
    let time = tran.real("time");
    assert!(time.len() > 1000);
    for (node, s) in deck() {
        let column = format!("v({node})");
        let dc = op.real(&column)[0];
        assert!((s.dc_value() - dc).abs() < 1e-15, "{node}: DC value {} instead of {dc}", s.dc_value());
        let near = |a: f64, b: f64| (a - b).abs() < 2e-13;
        for (&t, want) in time.iter().zip(tran.real(&column)) {
            let got = s.value(t);
            // Exactly at a jump, rounding decides which side ngspice returns.
            let after = s.value(t + 1e-22);
            let jump = !near(got, after) && near(want, after);
            assert!(near(got, want) || jump, "{node} at {t:e}: {got} instead of {want}");
        }
    }
}

#[test]
fn ngspice_stops_at_the_same_corners() {
    let time = raw::read(include_bytes!("ngspice/waves.raw"))[1].real("time");
    let mut checked = 0;
    for (node, s) in deck() {
        // ngspice looks for corners of these two only.
        if matches!(s.wave, Some(Wave::Pulse { .. } | Wave::Pwl { .. })) {
            for c in corners(&s, 30e-9) {
                let nearest = time.iter().map(|t| (t - c).abs()).fold(f64::INFINITY, f64::min);
                assert!(nearest < 1e-20, "{node}: no time point at {c:e}, nearest is {nearest:e} away");
                checked += 1;
            }
        }
    }
    assert!(checked > 90, "{checked}");
}

/// Repeatable random numbers in `0..1`.
struct Random(u64);
impl Random {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn within(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next()
    }
    /// Move `t` by up to four units in the last place.
    fn nudge(&mut self, t: f64) -> f64 {
        t * (1.0 + (self.within(-4.0, 4.0).round()) * f64::EPSILON)
    }
}

fn random_wave(r: &mut Random) -> Wave {
    let delay = if r.next() < 0.3 { 0.0 } else { r.within(-3e-9, 6e-9) };
    if r.next() < 0.5 {
        let (rise, fall) = (r.within(0.01e-9, 1e-9), r.within(0.01e-9, 1e-9));
        let width = if r.next() < 0.2 { 0.0 } else { r.within(0.1e-9, 4e-9) };
        // Often too short for the pulse.
        let period = r.within(0.7, 2.0) * (rise + width + fall);
        let cycles = [0.0, 1.0, 3.0, 4.0, 2.3, 0.4][(r.next() * 6.0) as usize];
        Wave::Pulse { v1: r.within(-1.0, 1.0), v2: r.within(2.0, 3.0), delay, rise, fall, width, period, cycles }
    } else {
        let mut t = r.within(-1e-9, 1e-9);
        let mut points = Vec::new();
        for _ in 0..2 + (r.next() * 6.0) as usize {
            points.push((t, r.within(-1.0, 1.0)));
            t += r.within(0.05e-9, 2e-9);
        }
        let start = points[(r.next() * (points.len() - 1) as f64) as usize].0;
        Wave::Pwl { points, delay, repeat_from: (r.next() < 0.6).then_some(start) }
    }
}

/// These waveforms are straight between corners. If one were missing, some
/// stretch between two reported ones would be bent.
#[test]
fn no_corner_is_missed() {
    let mut r = Random(0x1234_5678_9abc_def1);
    for n in 0..3000 {
        let w = random_wave(&mut r);
        w.check().unwrap();
        let mut from = 0.0;
        for _ in 0..40 {
            let to = w.next_corner(from).min(from + 20e-9);
            let v = |part: f64| w.value(from + (to - from) * part);
            let (a, b) = (v(1e-4), v(1.0 - 1e-4));
            for _ in 0..30 {
                let part = r.within(1e-4, 1.0 - 1e-4);
                let line = a + (b - a) * (part - 1e-4) / (1.0 - 2e-4);
                assert!((v(part) - line).abs() < 1e-9, "wave {n} bends between {from:e} and {to:e}: {w:?}");
            }
            from = to;
        }
    }
}

/// Every reported corner must be a real one: the lines to its two sides differ.
#[test]
fn no_corner_is_invented() {
    let mut r = Random(0x0fed_cba9_8765_4321);
    for _ in 0..1000 {
        let w = random_wave(&mut r);
        if matches!(w, Wave::Pulse { width: 0.0, .. }) {
            continue; // its two top corners coincide
        }
        for c in corners(&Source::wave(w.clone()), 40e-9) {
            let h = 1e-14;
            let (a, b, d, e) = (w.value(c - 2.0 * h), w.value(c - h), w.value(c + h), w.value(c + 2.0 * h));
            let bent = ((b - a) - (e - d)).abs() > 1e-10 || (d - b - (b - a) * 2.0).abs() > 1e-10;
            assert!(bent, "nothing happens at {c:e}: {w:?}");
        }
    }
}

/// Waves that are no straight lines, and the size of each up to a given time.
fn random_curve(r: &mut Random) -> (Wave, impl Fn(f64) -> f64) {
    let delay = if r.next() < 0.3 { 0.0 } else { r.within(-3e-9, 6e-9) };
    let phase = r.within(-180.0, 180.0);
    let (a, b) = (r.within(-1.0, 1.0), r.within(-1.0, 1.0));
    let freq = 10f64.powf(r.within(7.0, 9.5));
    let mut grows = 0.0;
    let wave = match (r.next() * 4.0) as usize {
        0 => {
            let damping = [0.0, r.within(0.0, 3e8), r.within(-3e8, 0.0)][(r.next() * 3.0) as usize];
            grows = (-damping).max(0.0);
            Wave::Sin { offset: a, amplitude: b, freq, delay, damping, phase }
        }
        1 => {
            let (rise_delay, fall_delay) = (delay, delay + r.within(-1e-9, 5e-9));
            let (rise_tau, fall_tau) = (r.within(0.1e-9, 3e-9), r.within(0.1e-9, 3e-9));
            Wave::Exp { v1: a, v2: b, rise_delay, rise_tau, fall_delay, fall_tau }
        }
        2 => {
            let (index, signal) = (r.within(0.0, 8.0), freq * r.within(0.01, 1.0));
            Wave::Sffm { offset: a, amplitude: b, carrier: freq, index, signal, delay, phase_c: phase, phase_s: 20.0 }
        }
        _ => {
            let modulating = freq * r.within(0.01, 1.0);
            Wave::Am { offset: 0.1, modulation_offset: a, amplitude: b, modulating, carrier: freq, delay, phase_m: phase, phase_c: 75.0 }
        }
    };
    let size = match wave {
        Wave::Exp { .. } => (b - a).abs(),
        Wave::Am { .. } => a.abs() + b.abs(),
        _ => b.abs(),
    };
    (wave, move |t: f64| size * (grows * (t - delay).max(0.0)).exp())
}

/// Between two points a wave stays as close to the straight line between them as its
/// curvature says, and that says not much more than is true.
#[test]
fn no_wave_turns_more_sharply_than_it_says() {
    let mut r = Random(0x9e37_79b9_7f4a_7c15);
    let mut closest = 0.0f64;
    for n in 0..4000 {
        let (w, size) = random_curve(&mut r);
        w.check().unwrap();
        let from = if r.next() < 0.3 { w.next_corner(0.0).min(1e-7) } else { r.within(0.0, 20e-9) };
        let sharp = w.curvature(from);
        let most = w.next_corner(from) - from;
        // Up to a period or two, and short enough to be nearly a parabola.
        for h in [1.0, 0.1].map(|part| (part * r.within(0.0, 10.0) / sharp.sqrt()).min(most)) {
            if !h.is_finite() {
                continue; // nothing moves any more, or not yet
            }
            let v = |s: f64| w.value(from + h * s);
            // Just after a jump: values belong to what comes before.
            let (a, b) = (v(1e-9), v(1.0));
            let farthest = (1..400).map(|k| k as f64 / 400.0).map(|s| (v(s) - (a + (b - a) * s)).abs()).fold(0.0, f64::max);
            let bound = h * h / 8.0 * sharp * size(from + h);
            assert!(farthest <= bound * (1.0 + 1e-6) + 1e-7 * size(from + h), "wave {n}: {farthest} V, not {bound} V: {w:?}");
            if h * h * sharp > 1e-3 {
                closest = closest.max(farthest / bound);
            }
        }
    }
    assert!(closest > 0.95, "the bound is {closest} times too wide at best");
}

/// A wave without a size does not turn, nor does one that has died away or not begun.
#[test]
fn a_wave_that_is_not_there_does_not_turn() {
    let sine = |amplitude, delay, damping| Wave::Sin { offset: 1.0, amplitude, freq: 1e8, delay, damping, phase: 0.0 };
    assert_eq!(sine(0.0, 0.0, 0.0).curvature(1e-3), 0.0);
    assert_eq!(sine(1.0, 2e-3, 0.0).curvature(1e-3), 0.0);
    // Times that differ by rounding are the same.
    assert_eq!(sine(1.0, 1e-3, 0.0).curvature(1e-3 * (1.0 - f64::EPSILON)), (1e8 * std::f64::consts::TAU).powi(2));
    assert!(sine(1.0, 0.0, 1e6).curvature(1e-3) < 1e-300);
    let exp = |v2, rise_delay| Wave::Exp { v1: 0.0, v2, rise_delay, rise_tau: 1e-9, fall_delay: 0.0, fall_tau: 1e-9 };
    assert_eq!((exp(0.0, 0.0).curvature(0.0), exp(1.0, 1e-9).curvature(0.0)), (0.0, 0.0));
    assert!(exp(1.0, 0.0).curvature(1e-6) < 1e-300);
    let fm = Wave::Sffm { offset: 0.0, amplitude: 0.0, carrier: 1e8, index: 1.0, signal: 1e6, delay: 0.0, phase_c: 0.0, phase_s: 0.0 };
    let am = |modulation_offset| Wave::Am { offset: 1.0, modulation_offset, amplitude: 0.0, modulating: 1e6, carrier: 1e8, delay: 0.0, phase_m: 0.0, phase_c: 0.0 };
    assert_eq!((fm.curvature(1e-3), am(0.0).curvature(1e-3)), (0.0, 0.0));
    assert!(am(0.5).curvature(1e-3) > 0.0);
}

/// Between two corners the slope is that of the values, and at each of them that of the side
/// that is asked for.
#[test]
fn slopes_are_those_of_the_values() {
    let mut r = Random(0xd1b5_4a32_d192_ed03);
    let mut checked = 0;
    for n in 0..4000 {
        let w = if n % 2 == 0 { random_curve(&mut r).0 } else { random_wave(&mut r) };
        w.check().unwrap();
        let start = r.within(0.0, 10e-9);
        let from = Some(w.next_corner(start)).filter(|t| t.is_finite()).unwrap_or(start);
        let to = w.next_corner(from).min(from + 5e-9);
        // Shorter ones say more about rounding.
        if to - from < 1e-12 {
            continue;
        }
        let sharp = w.curvature(from);
        let d = 1e-3 * (to - from).min(1.0 / sharp.sqrt());
        let quotient = |t: f64| (w.value(t + 0.5 * d) - w.value(t - 0.5 * d)) / d;
        let largest = (0..=20).map(|k| quotient(from + d + (to - from - 2.0 * d) * k as f64 / 20.0).abs()).fold(0.0, f64::max);
        let same = |slope: f64, quotient: f64, what: &str| {
            assert!((slope - quotient).abs() <= 0.03 * largest + 1.0, "wave {n}, {what}: {slope:e} V/s, not {quotient:e} V/s: {w:?}");
        };
        let gap = 4.0 * f64::EPSILON * to;
        let middle = r.within(from + 2.0 * d, to - 2.0 * d);
        same(w.slope(middle, gap, true), quotient(middle), "in between");
        assert_eq!(w.slope(middle, gap, true), w.slope(middle, gap, false));
        same(w.slope(from, gap, true), quotient(from + d), "after a corner");
        same(w.slope(to, gap, false), quotient(to - d), "before a corner");
        checked += 1;
    }
    assert!(checked > 3000, "only {checked}");
}

/// No two values are further apart, and those of a wave that turns are nearly as far.
#[test]
fn a_wave_swings_as_far_as_it_says() {
    let mut r = Random(0x94d0_49bb_1331_11eb);
    for n in 0..1000 {
        let (w, _) = random_curve(&mut r);
        let swing = w.swing();
        let values: Vec<f64> = (0..2000).map(|k| w.value(1e-6 + 1e-10 * k as f64)).collect();
        let far = values.iter().fold(f64::MIN, |a, &b| a.max(b)) - values.iter().fold(f64::MAX, |a, &b| a.min(b));
        assert!(far <= swing * (1.0 + 1e-9), "wave {n}: {far} V, more than {swing} V: {w:?}");
    }
    let sine = |damping| Wave::Sin { offset: 1.0, amplitude: -0.5, freq: 1e8, delay: 0.0, damping, phase: 0.0 };
    assert_eq!((sine(0.0).swing(), sine(1e3).swing(), sine(-1e3).swing()), (1.0, 1.0, f64::INFINITY));
}

#[test]
fn jumps_belong_to_what_follows() {
    let mut r = Random(0x2545_f491_4f6c_dd1d);
    let waves = [
        // Cut off by the next pulse, then by the end of the last one.
        Wave::Pulse {
            v1: 0.0,
            v2: 1.0,
            delay: 0.7e-9,
            rise: 1e-10,
            fall: 1e-10,
            width: 1e-9,
            period: 3e-10,
            cycles: 0.0,
        },
        Wave::Pulse {
            v1: 0.0,
            v2: 1.0,
            delay: 0.7e-9,
            rise: 1e-10,
            fall: 1e-10,
            width: 1e-9,
            period: 9e-10,
            cycles: 0.5,
        },
        Wave::Pulse {
            v1: 1.0,
            v2: 0.0,
            delay: 0.1e-9,
            rise: 0.0,
            fall: 0.0,
            width: 1.1e-9,
            period: 3.3e-9,
            cycles: 0.0,
        },
        Wave::Pwl { points: vec![(0.0, 0.0), (0.3e-9, 1.0)], delay: 0.1e-9, repeat_from: Some(0.0) },
        Wave::Sffm {
            offset: 1.0,
            amplitude: 0.0,
            carrier: 1e9,
            index: 0.0,
            signal: 1e8,
            delay: 0.7e-9,
            phase_c: 0.0,
            phase_s: 0.0,
        },
        Wave::Exp { v1: 0.0, v2: 1.0, rise_delay: 0.7e-9, rise_tau: 1e-9, fall_delay: 0.1e-9, fall_tau: 1e-9 },
    ];
    for w in waves {
        let mut jumps = 0;
        let mut t = r.nudge(w.next_corner(0.0));
        for _ in 0..1000 {
            let before = w.value(t - 1e-6 * t);
            let slope = if matches!(w, Wave::Pwl { .. }) { 4e9 } else { 1.1e10 };
            assert!((w.value(t) - before).abs() < 1e-6 * t * slope, "{t:e}: {w:?}");
            jumps += ((w.value(t + 1e-6 * t) - before).abs() > 0.05) as u32;
            t = r.nudge(w.next_corner(t));
            if t == f64::INFINITY {
                break;
            }
        }
        assert!(jumps > 0, "{w:?}");
    }
}

/// An engine reaches corners only up to rounding. It must still see each one
/// exactly once, also after very many periods.
#[test]
fn rounding_neither_repeats_nor_skips_a_corner() {
    let mut r = Random(0x9e37_79b9_7f4a_7c15);
    for _ in 0..300 {
        let w = random_wave(&mut r);
        let mut t = if r.next() < 0.5 { 0.0 } else { r.within(0.0, 1e-3) };
        let mut exact = t;
        for _ in 0..300 {
            let (next, want) = (w.next_corner(t), w.next_corner(exact));
            assert!(next == want || (next - want).abs() <= 4.0 * f64::EPSILON * want, "{next:e} {want:e} {w:?}");
            if next == f64::INFINITY {
                break;
            }
            assert!(next > exact, "stuck at {exact:e}: {w:?}");
            exact = next;
            t = r.nudge(next);
        }
    }
}

#[test]
fn corners_are_where_they_should_be() {
    let near = |s: &Source, stop: f64, want: &[f64]| {
        let got = corners(s, stop);
        let same = got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-12);
        assert!(same, "{got:?} instead of {want:?}");
    };
    let pulse = |width, period, cycles| {
        Source::wave(Wave::Pulse { v1: 0.0, v2: 1.0, delay: 1.0, rise: 1.0, fall: 1.0, width, period, cycles })
    };
    near(&pulse(2.0, 10.0, 0.0), 14.5, &[1.0, 2.0, 4.0, 5.0, 11.0, 12.0, 14.0]);
    near(&pulse(2.0, 10.0, 1.0), 1e6, &[1.0, 2.0, 4.0, 5.0]);
    // Cut off by the next pulse, and by the end of the last one.
    near(&pulse(9.0, 5.0, 2.0), 1e6, &[1.0, 2.0, 6.0, 7.0, 11.0]);
    near(&pulse(2.0, 10.0, 1.2), 1e6, &[1.0, 2.0, 4.0, 5.0, 11.0, 12.0, 13.0]);
    near(&pulse(f64::INFINITY, f64::INFINITY, 0.0), 1e6, &[1.0, 2.0]);

    let pwl = |repeat_from| {
        Source::wave(Wave::Pwl { points: vec![(0.0, 0.0), (1.0, 1.0), (3.0, 0.0)], delay: 0.5, repeat_from })
    };
    near(&pwl(None), 1e6, &[0.5, 1.5, 3.5]);
    near(&pwl(Some(1.0)), 8.0, &[0.5, 1.5, 3.5, 5.5, 7.5]);
    near(&pwl(Some(0.0)), 8.0, &[0.5, 1.5, 3.5, 4.5, 6.5, 7.5]);
    // Between two points.
    near(&pwl(Some(0.5)), 9.0, &[0.5, 1.5, 3.5, 4.0, 6.0, 6.5, 8.5]);

    let exp = |rise_delay, fall_delay| {
        Source::wave(Wave::Exp { v1: 0.0, v2: 1.0, rise_delay, rise_tau: 1.0, fall_delay, fall_tau: 1.0 })
    };
    near(&exp(2.0, 5.0), 1e6, &[2.0, 5.0]);
    near(&exp(2.0, 1.0), 1e6, &[2.0]);
    let sin = Wave::Sin { offset: 0.0, amplitude: 1.0, freq: 1.0, delay: 0.25, damping: 0.0, phase: 0.0 };
    near(&Source::wave(sin), 1e6, &[0.25]);
    near(&Source::wave(Wave::External { initial: 3.0 }), 1e6, &[]);
    near(&Source::dc(1.0), 1e6, &[]);
}

#[test]
fn dc_value_and_waveform_complement_each_other() {
    let w = Wave::External { initial: 3.0 };
    assert_eq!(Source::dc(1.5).value(7.0), 1.5);
    assert_eq!(Source::wave(w.clone()).dc_value(), 3.0);
    let both = Source { dc: Some(1.0), ..Source::wave(w) };
    assert_eq!((both.dc_value(), both.value(0.0)), (1.0, 3.0));
    let neither = Source { dc: None, ..Source::dc(0.0) };
    assert_eq!((neither.dc_value(), neither.value(1.0)), (0.0, 0.0));
}

#[test]
fn nonsense_is_reported() {
    let pwl = |points: &[(f64, f64)], repeat_from| Wave::Pwl { points: points.to_vec(), delay: 0.0, repeat_from };
    let pulse =
        |rise, period| Wave::Pulse { v1: 0.0, v2: 1.0, delay: 0.0, rise, fall: 1.0, width: 1.0, period, cycles: 0.0 };
    for (w, message) in [
        (pwl(&[], None), "the waveform has no points"),
        (pwl(&[(0.0, 1.0), (0.0, 2.0)], None), "waveform time 0 does not come after 0"),
        (pwl(&[(0.0, 1.0), (1.0, 2.0)], Some(1.0)), "the waveform must repeat from a time before its end"),
        (pwl(&[(0.0, f64::NAN)], None), "the waveform's value is NaN"),
        (pulse(-1.0, 1.0), "the waveform's rise time is -1, but must not be negative"),
        (pulse(1.0, 0.0), "the waveform's period is 0, but must be positive"),
        (Wave::External { initial: f64::INFINITY }, "the waveform's initial value is inf"),
    ] {
        assert_eq!(Source::wave(w).check(), Err(message.to_string()));
    }
    assert!(Source::dc(f64::NAN).check().is_err());
}
