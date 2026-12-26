/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Spectra of signals whose lines are known on paper.

mod common;

use common::{Bench, Plot};
use sumac_post::{eval, fft, fourier, fourier_text, linearize, parse, parse_fourier, Fourier, Kind, Problem, Row, Values, Vector, Window};
use std::f64::consts::{PI, TAU};

const WINDOWS: [Window; 9] = [
    Window::None,
    Window::Bartlet,
    Window::Blackman,
    Window::BlackmanHarris,
    Window::Hanning,
    Window::Hamming,
    Window::Gaussian(2.0),
    Window::Gaussian(4.0),
    Window::Flattop,
];

fn close(a: f64, b: f64, within: f64) {
    assert!((a - b).abs() <= within, "{a} is not {b}");
}

fn vector(name: &str, unit: &str, v: Vec<f64>) -> Vector {
    Vector::new(name, unit, Values::Real(v))
}

fn grid(n: usize, step: f64) -> Vector {
    vector("time", "s", (0..n).map(|k| k as f64 * step).collect())
}

/// The lines of one signal on `n` rows.
fn spectrum(n: usize, window: Window, signal: impl Fn(f64) -> f64) -> Vec<[f64; 2]> {
    let x = vector("v(a)", "V", (0..n).map(|k| signal(k as f64)).collect());
    let mut found = fft(&grid(n, 1e-6), &[&x], window).unwrap();
    assert_eq!((found[1].name.as_str(), found[1].unit.as_str()), ("v(a)", "V"));
    match found.remove(1).values {
        Values::Complex(v) => v,
        Values::Real(_) => panic!("a spectrum is complex"),
    }
}

/// Any number of rows will do: powers of two, products, primes.
#[test]
fn a_sine_shows_its_amplitude_on_its_line() {
    for n in [16, 60, 64, 45, 401, 1000, 4096, 17] {
        let lines = spectrum(n, Window::None, |k| 0.25 + 2.0 * (TAU * 3.0 * k / n as f64 + PI / 6.0).sin());
        assert_eq!(lines.len(), n / 2 + 1);
        for (k, [re, im]) in lines.into_iter().enumerate() {
            // sin(x + 30 degrees) is cos(x - 60 degrees).
            let expected = match k {
                0 => [0.25, 0.0],
                3 => [1.0, -(3f64.sqrt())],
                _ => [0.0, 0.0],
            };
            close(re, expected[0], 2e-14);
            close(im, expected[1], 2e-14);
        }
    }
    // The line at half the sampling rate stands for itself alone.
    let lines = spectrum(12, Window::None, |k| if k % 2.0 == 0.0 { 1.0 } else { -1.0 });
    close(lines[6][0], 1.0, 1e-15);
    let found = fft(&grid(401, 1e-6), &[], Window::None).unwrap();
    let Values::Real(frequency) = &found[0].values else { panic!("a frequency is real") };
    assert_eq!((found[0].name.as_str(), found[0].unit.as_str(), frequency.len()), ("frequency", "Hz", 201));
    close(frequency[1], 1e6 / 401.0, 1e-9);
    close(frequency[200], 200.0 * 1e6 / 401.0, 1e-6);
}

/// The sum itself, on rows without any order in them.
#[test]
fn the_fast_transform_is_the_sum() {
    let mut state = 1u64;
    let mut random = move || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (state >> 40) as f64 / (1u64 << 24) as f64 - 0.5
    };
    for n in 2..50 {
        let x: Vec<f64> = (0..n).map(|_| random()).collect();
        let lines = spectrum(n, Window::None, |k| x[k as usize]);
        for (k, line) in lines.iter().enumerate() {
            let angle = |m: usize| TAU * ((k * m) % n) as f64 / n as f64;
            let share = if k == 0 || 2 * k == n { 1.0 } else { 2.0 } / n as f64;
            close(line[0], share * (0..n).map(|m| x[m] * angle(m).cos()).sum::<f64>(), 1e-14);
            close(line[1], -share * (0..n).map(|m| x[m] * angle(m).sin()).sum::<f64>(), 1e-14);
        }
    }
}

#[test]
fn windows() {
    for window in WINDOWS {
        for n in [16, 100, 129] {
            close(spectrum(n, window, |_| 1.0)[0][0], 1.0, 1e-14);
        }
        // What a window leaves of the line at the negative frequency is small.
        let line = spectrum(1000, window, |k| 2.0 * (TAU * 0.25 * k).cos())[250];
        close(line[0], 2.0, 2e-3);
        close(line[1], 0.0, 2e-3);
    }
    // What ngspice 47 gives for a constant 1 on 16 rows: the lines 1, 2 and 3 of each window.
    for (window, lines) in [
        (Window::Bartlet, [-0.758566949, 0.0, -0.0387446503]),
        (Window::Blackman, [-1.09985659, 0.134687006, 0.0]),
        (Window::BlackmanHarris, [-1.25748052, 0.278467027, -0.0124592125]),
        (Window::Hanning, [-0.923879533, 0.0, 0.0]),
        (Window::Hamming, [-0.787008491, 0.0, 0.0]),
        (Window::Flattop, [-1.7830875, 0.912167748, -0.148481172]),
        // ngspice's own scale for these is not that of the others: line 0 shows 0.943656056
        // and 0.975219587.
        (Window::Gaussian(2.0), [-0.695363286, -0.00196732498, -0.0121300407].map(|x| x / 0.943656056)),
        (Window::Gaussian(4.0), [-1.45879694, 0.609295714, -0.141416681].map(|x| x / 0.975219587)),
    ] {
        let found = spectrum(16, window, |_| 1.0);
        for (k, line) in lines.into_iter().enumerate() {
            // Nine digits were printed.
            close(found[k + 1][0], line, 6e-9);
        }
    }
    assert_eq!(Window::default(), Window::Hanning);
    assert_eq!(Window::named("Hann", 2.0), Some(Window::Hanning));
    assert_eq!(Window::named("gaussian", 4.0), Some(Window::Gaussian(4.0)));
    assert_eq!(Window::named("kaiser", 2.0), None);
}

#[test]
fn what_cannot_be_transformed_is_said() {
    let uneven = vector("time", "s", vec![0.0, 1.0, 3.0]);
    let x = vector("v(a)", "V", vec![0.0, 1.0, 3.0]);
    let why = |r: Result<Vec<Vector>, Problem>| r.unwrap_err().message;
    assert_eq!(why(fft(&uneven, &[&x], Window::None)), "the rows are not evenly spaced in time: 'linearize' puts them on a grid first");
    assert_eq!(why(fft(&grid(4, 1.0), &[&x], Window::None)), "'v(a)' has 3 elements where time has 4");
    assert_eq!(why(fft(&grid(1, 1.0), &[], Window::None)), "a spectrum needs two rows at least");
    let z = Vector { values: Values::Complex(vec![[0.0, 1.0]; 3]), ..x };
    assert!(why(fft(&grid(3, 1.0), &[&z], Window::None)).starts_with("'v(a)' is complex"));
}

#[test]
fn a_grid_by_straight_lines() {
    let mut plot = Plot::new("tran1", Kind::Tran)
        .real("time", "s", &[0.0, 1.0, 1.5, 3.0, 4.0])
        .real("v(a)", "V", &[0.0, 2.0, 7.0, 6.0, 0.0])
        .real("i(v1)", "A", &[1.0; 5]);
    let numbers = |v: &Vector| match &v.values {
        Values::Real(v) => v.clone(),
        Values::Complex(_) => panic!("{} is complex", v.name),
    };
    let found = linearize(&plot, &[1], 0.0, 0.5, 4.0).unwrap();
    assert_eq!(found.iter().map(|v| (v.name.as_str(), v.unit.as_str())).collect::<Vec<_>>(), [("time", "s"), ("v(a)", "V")]);
    assert_eq!(numbers(&found[0]), [0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0]);
    let expected = [0.0, 1.0, 2.0, 7.0, 7.0 - 1.0 / 3.0, 7.0 - 2.0 / 3.0, 6.0, 3.0, 0.0];
    numbers(&found[1]).iter().zip(expected).for_each(|(a, b)| close(*a, b, 1e-15));
    // A row at which nothing was solved is no part of the curve.
    plot.rows = Some(vec![Row::Point, Row::Point, Row::Within, Row::Point, Row::Point]);
    let found = linearize(&plot, &[2, 1], 1.0, 1.0, 3.0).unwrap();
    assert_eq!(numbers(&found[2]), [2.0, 4.0, 6.0]);
    assert_eq!(numbers(&found[1]), [1.0; 3]);
    assert_eq!(linearize(&plot, &[1], 0.0, 0.0, 4.0).unwrap_err().message, "the grid needs a step above zero");
    let sweep = Plot::new("dc1", Kind::Dc).real("v(v-sweep)", "V", &[0.0, 1.0]);
    assert!(linearize(&sweep, &[0], 0.0, 1.0, 1.0).is_err());
}

#[test]
fn in_an_expression() {
    let step = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
    let v = [1.0, 2.0, 0.0, -1.0, 3.0, 4.0];
    let plot = Plot::new("tran1", Kind::Tran).real("time", "s", &step).real("v(a)", "V", &v);
    let uneven = Plot::new("tran2", Kind::Tran).real("time", "s", &[0.0, 1.0, 2.5]).real("v(a)", "V", &[1.0; 3]);
    let bench = Bench { plots: vec![plot, uneven], ..Bench::default() };
    let work = |text: &str| eval(&parse(text).unwrap(), &bench);
    let Values::Complex(lines) = work("fft(v(a))").unwrap().values else { panic!("a spectrum is complex") };
    assert_eq!(lines.len(), 4);
    close(lines[0][0], 1.5, 1e-15);
    let Values::Real(back) = work("ifft(fft(v(a)))").unwrap().values else { panic!("rows are real") };
    back.iter().zip(v).for_each(|(a, b)| close(*a, b, 1e-15));
    assert!(work("fft(tran2.v(a))").unwrap_err().message.contains("not evenly spaced"));
    // Numbers that are no signal are taken as they stand.
    assert_eq!(work("length(fft(vector(5)))").unwrap().values, Values::Real(vec![3.0]));
}

/// The harmonics of a signal over its last period.
fn harmonics(plot: Plot, signal: &str, frequency: f64, periods: usize) -> Result<Fourier, Problem> {
    let bench = Bench { plots: vec![plot], ..Bench::default() };
    fourier(&bench.plots[0], &parse(signal).unwrap(), &bench, frequency, 10, periods)
}

/// Phase as the difference to a whole turn.
fn angle(a: f64, b: f64) {
    let d = (a - b).rem_euclid(360.0);
    assert!(d.min(360.0 - d) < 1e-9, "{a} degrees are not {b}");
}

/// A triangle of +-1 has 8 / (n pi)^2 for odd n, and its lines are the curve itself.
#[test]
fn harmonics_of_a_triangle() {
    let time: Vec<f64> = (0..=12).map(|k| k as f64 * 0.25e-3).collect();
    let level: Vec<f64> = (0..=12).map(|k| 0.5 + [0.0, 1.0, 0.0, -1.0][k % 4]).collect();
    let plot = || Plot::new("tran1", Kind::Tran).real("time", "s", &time).real("v(a)", "V", &level);
    for periods in [1, 2, 3] {
        let found = harmonics(plot(), "v(a)", 1e3, periods).unwrap();
        assert_eq!((found.signal.as_str(), found.fundamental, found.harmonics.len()), ("v(a)", 1e3, 10));
        close(found.harmonics[0].magnitude, 0.5, 1e-15);
        let first = 8.0 / (PI * PI);
        for h in &found.harmonics[1..] {
            let n = h.number as f64;
            close(h.frequency, n * 1e3, 1e-9);
            let magnitude = if h.number % 2 == 1 { first / (n * n) } else { 0.0 };
            close(h.magnitude, magnitude, 1e-14);
            close(h.relative_magnitude, magnitude / first, 1e-14);
            if h.number % 2 == 1 {
                angle(h.phase, if h.number % 4 == 1 { 0.0 } else { 180.0 });
                angle(h.relative_phase, h.phase);
            }
        }
        let others: f64 = [3.0f64, 5.0, 7.0, 9.0].iter().map(|n| n.powi(-4)).sum();
        close(found.thd, 100.0 * others.sqrt(), 1e-11);
    }
    assert_eq!(
        harmonics(plot(), "v(a)", 100.0, 1).unwrap_err().message,
        "the analysis lasts 3 ms, which is less than the 10 ms it takes"
    );
    assert_eq!(harmonics(plot(), "v(a)", 0.0, 1).unwrap_err().message, "the frequency has to be above zero");
    assert!(harmonics(plot(), "v(b)", 1e3, 1).unwrap_err().message.contains("v(b) is not among the results"));
}

/// A square wave jumps at one moment. The phases count from the start of the last period, which
/// here lies a quarter into the wave.
#[test]
fn harmonics_of_a_square_wave() {
    let plot = Plot::new("tran1", Kind::Tran)
        .real("time", "s", &[0.0, 0.5, 0.5, 1.0, 1.0, 1.25])
        .real("v(a)", "V", &[1.0, 1.0, -1.0, -1.0, 1.0, 1.0]);
    let found = harmonics(plot, "2*v(a)", 1.0, 1).unwrap();
    assert_eq!(found.signal, "2*v(a)");
    for h in &found.harmonics[1..] {
        let n = h.number as f64;
        close(h.magnitude, if h.number % 2 == 1 { 8.0 / (n * PI) } else { 0.0 }, 1e-14);
        if h.number % 2 == 1 {
            angle(h.phase, 90.0 * n);
        }
    }
}

/// Lines so short that a wave hardly turns along them, and lines much longer than a wave.
#[test]
fn harmonics_of_a_fine_and_of_a_coarse_curve() {
    let n = 200_000;
    let time: Vec<f64> = (0..=n).map(|k| k as f64 / n as f64).collect();
    let sine: Vec<f64> = time.iter().map(|t| (TAU * t + PI / 6.0).sin()).collect();
    let found = harmonics(Plot::new("tran1", Kind::Tran).real("time", "s", &time).real("v(a)", "V", &sine), "v(a)", 1.0, 1).unwrap();
    // The lines cut the arcs: less by (2 pi / n)^2 / 12.
    close(found.harmonics[1].magnitude, 1.0 - (TAU / n as f64).powi(2) / 12.0, 1e-13);
    angle(found.harmonics[1].phase, 30.0);
    // A ramp over the whole period: 1 / (n pi), falling through its middle.
    let ramp = Plot::new("tran1", Kind::Tran).real("time", "s", &[0.0, 1.0]).real("v(a)", "V", &[0.0, 1.0]);
    let found = harmonics(ramp, "v(a)", 1.0, 1).unwrap();
    for h in &found.harmonics[1..] {
        close(h.magnitude, 1.0 / (h.number as f64 * PI), 1e-15);
        angle(h.phase, 180.0);
    }
}

#[test]
fn the_card_and_the_text() {
    let (frequency, signals) = parse_fourier("20meg v(2) {v(a)-v(b)} i(v1)").unwrap();
    assert_eq!(frequency.text(), "20meg");
    assert_eq!(signals.iter().map(|s| s.name()).collect::<Vec<_>>(), ["v(2)", "{v(a)-v(b)}", "i(v1)"]);
    assert_eq!(parse_fourier("1k").unwrap_err().message, "no signal follows the frequency '1k'");
    assert_eq!(parse_fourier(" ").unwrap_err().message, "the frequency is missing");
    let plot = Plot::new("tran1", Kind::Tran)
        .real("time", "s", &[0.0, 0.25e-3, 0.75e-3, 1e-3])
        .real("v(a)", "V", &[0.5, 1.5, -0.5, 0.5]);
    let mut found = harmonics(plot, "v(a)", 1e3, 1).unwrap();
    found.harmonics.truncate(4);
    // What is nothing but rounding is not compared.
    found.harmonics[2].magnitude = 0.0;
    found.harmonics[2].relative_magnitude = 0.0;
    found.harmonics[2].phase = 0.0;
    found.harmonics[2].relative_phase = 0.0;
    found.harmonics[1].phase = 0.0;
    found.harmonics[3].phase = -180.0;
    found.harmonics[3].relative_phase = -180.0;
    assert_eq!(
        fourier_text(&found),
        "Fourier analysis for v(a):
  No. Harmonics: 4, THD: 12.0477 %

Harmonic Frequency   Magnitude   Phase       Norm. Mag   Norm. Phase
-------- ---------   ---------   -----       ---------   -----------
 0       0           0.5         0           0           0
 1       1000        0.810569    0           1           0
 2       2000        0           0           0           0
 3       3000        0.0900633   -180        0.111111    -180

"
    );
}
