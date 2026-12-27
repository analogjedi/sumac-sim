/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Spectra: the rows of a transient plot on an even grid, their Fourier transform, and the
//! harmonics of a periodic signal.

use crate::curve::Rows;
use crate::eval::eval;
use crate::expr::{brief, parse_list, parse_value, Expr};
use crate::format::engineering;
use crate::measure::Words;
use crate::table::{on_grid, vector};
use crate::types::{Fourier, Harmonic, Kind, Plotted, Problem, Scope, Values, Vector};
use sumac_num::{real, C64};
use std::f64::consts::{FRAC_PI_4, PI, TAU};

/// The mean and nine harmonics: what ngspice shows unless `nfreqs` is set.
pub const HARMONICS: usize = 10;

/// How far a row may lie beside its place on an even grid, in steps. The error this makes is
/// 110 dB below a signal at half the sampling rate, and the rounding of times is far smaller.
const UNEVEN: f64 = 1e-6;

/// Signals of a transient plot at start, start + step and so on up to stop, by the straight
/// lines through the solved rows. The first vector is time.
pub fn linearize(plot: &dyn Plotted, signals: &[usize], start: f64, step: f64, stop: f64) -> Result<Vec<Vector>, Problem> {
    let time = plot.scale().filter(|_| plot.kind() == Kind::Tran).ok_or_else(|| Problem::new("only a transient analysis can be put on an even grid"))?;
    if !(step > 0.0 && step.is_finite()) {
        return Err(Problem::new("the grid needs a step above zero"));
    }
    let columns: Vec<Vector> = [time].iter().chain(signals).filter_map(|&k| vector(plot, k)).collect();
    let rows = columns.first().map_or(0, |time| time.values.len());
    on_grid(plot, columns, rows, (start, step, stop))
}

/// What the rows are multiplied with before a transform, so that a signal which does not fit a
/// whole number of times into them does not run all over the spectrum.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Window {
    None,
    Bartlet,
    Blackman,
    BlackmanHarris,
    #[default]
    Hanning,
    Hamming,
    /// The number of standard deviations from the middle to either end.
    Gaussian(f64),
    Flattop,
}

impl Window {
    /// The window that `set specwindow` names; `order` belongs to a Gaussian one, and is 2
    /// where `specwindoworder` is not set.
    pub fn named(name: &str, order: f64) -> Option<Window> {
        Some(match name.to_ascii_lowercase().as_str() {
            "none" | "rectangular" => Window::None,
            "bartlet" | "bartlett" | "triangle" => Window::Bartlet,
            "blackman" => Window::Blackman,
            "blackmanharris" => Window::BlackmanHarris,
            "hanning" | "hann" | "cosine" => Window::Hanning,
            "hamming" => Window::Hamming,
            "gaussian" => Window::Gaussian(order),
            "flattop" => Window::Flattop,
            _ => return None,
        })
    }

    /// The weights of `n` rows; their mean is 1, so that a sine on a line of the spectrum keeps
    /// its amplitude. As in ngspice the first row is one step into the window and the last at
    /// its end: a shift changes no magnitude of a single sine, and this way both programs give
    /// the same numbers where several signals meet on a line.
    fn weights(self, n: usize) -> Vec<f64> {
        let cosines: &[f64] = match self {
            Window::None | Window::Bartlet | Window::Gaussian(_) => &[1.0],
            Window::Hanning => &[0.5, 0.5],
            Window::Hamming => &[0.54, 0.46],
            Window::Blackman => &[0.42, 0.5, 0.08],
            Window::BlackmanHarris => &[0.35875, 0.48829, 0.14128, 0.01168],
            Window::Flattop => &[1.0, 1.93, 1.29, 0.388, 0.032],
        };
        let weight = |row: usize| {
            let k = row + 1;
            match self {
                Window::Bartlet => 1.0 - (2.0 * k as f64 / n as f64 - 1.0).abs(),
                Window::Gaussian(order) => {
                    let deviations = order * (2.0 * row as f64 / (n - 1) as f64 - 1.0);
                    real::exp(-0.5 * deviations * deviations)
                }
                _ => {
                    let term = |(j, c): (usize, &f64)| if j % 2 == 0 { *c } else { -c } * turn((j * k) as u64, n as u64).re;
                    cosines.iter().enumerate().map(term).sum()
                }
            }
        };
        let weights: Vec<f64> = (0..n).map(weight).collect();
        let mean = weights.iter().sum::<f64>() / n as f64;
        weights.into_iter().map(|w| w / mean).collect()
    }
}

/// The spectra of signals over the rows of `time`, which must be evenly spaced. The first
/// vector is the frequency, from 0 to half the sampling rate; the others are complex. A sine of
/// amplitude A on a line shows A there, its phase is that of a cosine which starts with the
/// first row, and line 0 is the mean. The signals are transformed over exactly these rows,
/// however many there are.
pub fn fft(time: &Vector, signals: &[&Vector], window: Window) -> Result<Vec<Vector>, Problem> {
    let time = time.values.real_parts();
    let step = grid_step(&time)?;
    let n = time.len();
    let weights = window.weights(n);
    let frequency = (0..=n / 2).map(|k| k as f64 / (n as f64 * step)).collect();
    let mut out = vec![Vector::new("frequency", "Hz", Values::Real(frequency))];
    for signal in signals {
        if signal.values.len() != n {
            return Err(Problem::new(format!("'{}' has {} elements where time has {n}", brief(&signal.name), signal.values.len())));
        }
        let rows: Vec<f64> = real(signal)?.iter().zip(&weights).map(|(x, w)| x * w).collect();
        out.push(Vector::new(&signal.name, &signal.unit, Values::Complex(to_lines(&rows))));
    }
    Ok(out)
}

fn real(signal: &Vector) -> Result<&[f64], Problem> {
    match &signal.values {
        Values::Real(v) if v.iter().all(|x| x.is_finite()) => Ok(v),
        Values::Real(_) => Err(Problem::new(format!("'{}' is not a number everywhere", brief(&signal.name)))),
        Values::Complex(_) => Err(Problem::new(format!("'{}' is complex, and a transform here is one of real numbers", brief(&signal.name)))),
    }
}

/// The step of an even grid.
pub(crate) fn grid_step(time: &[f64]) -> Result<f64, Problem> {
    let n = time.len();
    if n < 2 {
        return Err(Problem::new("a spectrum needs two rows at least"));
    }
    let step = (time[n - 1] - time[0]) / (n - 1) as f64;
    let even = |(k, t): (usize, &f64)| (t - (time[0] + k as f64 * step)).abs() <= UNEVEN * step;
    if step > 0.0 && time.iter().enumerate().all(even) {
        Ok(step)
    } else {
        Err(Problem::new("the rows are not evenly spaced in time: 'linearize' puts them on a grid first"))
    }
}

/// The spectrum of real rows: the lines from 0 to half their number, scaled as in [`fft`].
pub(crate) fn to_lines(rows: &[f64]) -> Vec<[f64; 2]> {
    let n = rows.len();
    let all = transform(rows.iter().map(|&x| C64::from(x)).collect());
    // A line stands for the one at the negative frequency too, unless that is itself.
    let share = |k: usize| if k == 0 || 2 * k == n { 1.0 } else { 2.0 } / n as f64;
    all[..=n / 2].iter().enumerate().map(|(k, z)| [z.re * share(k), z.im * share(k)]).collect()
}

/// The rows, an even number, whose spectrum has these lines.
pub(crate) fn to_rows(lines: &[[f64; 2]]) -> Vec<f64> {
    let half = lines.len() - 1;
    let mut all = vec![C64::ZERO; 2 * half];
    for (k, &[re, im]) in lines.iter().enumerate() {
        if k == 0 || k == half {
            all[k] = C64::from(re);
        } else {
            // The conjugate of the spectrum: transformed again it gives the rows.
            all[k] = C64::new(re, -im) * 0.5;
            all[2 * half - k] = C64::new(re, im) * 0.5;
        }
    }
    transform(all).iter().map(|z| z.re).collect()
}

/// `e^(-2 pi i k / n)`, by way of the first eighth of the circle, so that its quarters are
/// exact.
fn turn(k: u64, n: u64) -> C64 {
    let (eighth, rest) = (8 * (k % n) / n, 8 * (k % n) % n);
    let part = if eighth.is_multiple_of(2) { rest } else { n - rest };
    let angle = FRAC_PI_4 * part as f64 / n as f64;
    let (s, c) = (real::sin(angle), real::cos(angle));
    let (cos, sin) = match eighth {
        0 => (c, s),
        1 => (s, c),
        2 => (-s, c),
        3 => (-c, s),
        4 => (-c, -s),
        5 => (-s, -c),
        6 => (s, -c),
        _ => (c, -s),
    };
    C64::new(cos, -sin)
}

/// The sum over m of x[m] e^(-2 pi i k m / n), for any n in the time of a fast transform.
fn transform(mut x: Vec<C64>) -> Vec<C64> {
    let n = x.len();
    if n.is_power_of_two() {
        transform_two(&mut x);
        return x;
    }
    // Bluestein: with k m = (k^2 + m^2 - (k-m)^2) / 2 the sum is a convolution, and that can be
    // done with any larger number of rows.
    let chirp: Vec<C64> = (0..n as u64).map(|k| turn(k * k % (2 * n as u64), 2 * n as u64)).collect();
    let size = (2 * n - 1).next_power_of_two();
    let mut a: Vec<C64> = x.iter().zip(&chirp).map(|(&x, &c)| x * c).collect();
    a.resize(size, C64::ZERO);
    let mut b = vec![C64::ZERO; size];
    for (k, c) in chirp.iter().enumerate() {
        b[k] = c.conj();
        b[(size - k) % size] = c.conj();
    }
    transform_two(&mut a);
    transform_two(&mut b);
    // A transform of the conjugate goes back.
    a.iter_mut().zip(&b).for_each(|(a, &b)| *a = (*a * b).conj());
    transform_two(&mut a);
    a.iter().zip(&chirp).map(|(a, &c)| a.conj() * c * (1.0 / size as f64)).collect()
}

/// The sums over k <= n of a[k] b[n - k], for all n of two rows of one length.
pub fn causal_sum(a: &[f64], b: &[f64]) -> Vec<f64> {
    let n = a.len().min(b.len());
    // Long enough that nothing comes round to the beginning.
    let size = (2 * n).next_power_of_two();
    // Two real rows in one transform z: the product of their spectra at line k is
    // (z[k]^2 - conj(z[-k])^2) / 4i.
    let mut x: Vec<C64> = a.iter().zip(b).map(|(&a, &b)| C64::new(a, b)).collect();
    x.resize(size, C64::ZERO);
    transform_two(&mut x);
    // The conjugate, because a transform of that goes back.
    let product = |here: C64, there: C64| {
        let d = here * here - there.conj() * there.conj();
        C64::new(0.25 * d.im, 0.25 * d.re)
    };
    for k in 0..=size / 2 {
        let mirrored = (size - k) % size;
        (x[k], x[mirrored]) = (product(x[k], x[mirrored]), product(x[mirrored], x[k]));
    }
    transform_two(&mut x);
    x[..n].iter().map(|z| z.re / size as f64).collect()
}

/// The same in place, where the length is a power of two.
fn transform_two(x: &mut [C64]) {
    let n = x.len();
    if n < 2 {
        return;
    }
    let unused = usize::BITS - n.trailing_zeros();
    for k in 0..n {
        let mirrored = k.reverse_bits() >> unused;
        if mirrored > k {
            x.swap(k, mirrored);
        }
    }
    let roots: Vec<C64> = (0..n as u64 / 2).map(|k| turn(k, n as u64)).collect();
    let mut half = 1;
    while half < n {
        for block in x.chunks_exact_mut(2 * half) {
            let (first, second) = block.split_at_mut(half);
            for ((a, b), &root) in first.iter_mut().zip(second).zip(roots.iter().step_by(n / (2 * half))) {
                let turned = *b * root;
                (*a, *b) = (*a + turned, *a - turned);
            }
        }
        half *= 2;
    }
}

/// Reads what stands after `.four` or `fourier`: the frequency and the signals.
pub fn parse_fourier(words: &str) -> Result<(Expr, Vec<Expr>), Problem> {
    let mut words = Words::new(words);
    let frequency = parse_value(words.next().ok_or_else(|| Problem::new("the frequency is missing"))?)?;
    let signals = parse_list(words.rest())?;
    if signals.is_empty() {
        return Err(Problem::new(format!("no signal follows the frequency '{}'", brief(frequency.text()))));
    }
    Ok((frequency, signals))
}

/// The mean of a signal and its harmonics over the last `periods` periods of `frequency`, the
/// mean counted among the `harmonics`. The integrals are exact for the straight lines through the
/// rows. A phase is that of a sine which starts where these periods do, as in ngspice.
pub fn fourier(
    plot: &dyn Plotted,
    signal: &Expr,
    scope: &dyn Scope,
    frequency: f64,
    harmonics: usize,
    periods: usize,
) -> Result<Fourier, Problem> {
    if !(frequency > 0.0 && frequency.is_finite()) {
        return Err(Problem::new("the frequency has to be above zero"));
    }
    let time = plot.scale().filter(|_| plot.kind() == Kind::Tran).ok_or_else(|| Problem::new("only a transient analysis has a Fourier analysis"))?;
    let rows = Rows::new(plot, false)?;
    let values = eval(signal, scope)?.values;
    let curve = rows.curve(&values, vector(plot, time).map_or(0, |t| t.values.len()), &mut false)?;
    let (low, high) = rows.range();
    let length = periods.max(1) as f64 / frequency;
    let start = high - length;
    let Some(from) = rows.along(start) else {
        return Err(Problem::new(format!(
            "the analysis lasts {}, which is less than the {} it takes",
            engineering(high - low, "s"),
            engineering(length, "s")
        )));
    };
    let corners = curve.between(from, high);
    if corners.iter().any(|c| !c.1.is_finite()) {
        return Err(Problem::new("the signal is not a number everywhere"));
    }
    let mean = crate::curve::integral(&corners) / length;
    let mut found = vec![Harmonic { magnitude: mean, ..Harmonic::default() }];
    for number in 1..harmonics.max(2) {
        let w = TAU * number as f64 * frequency;
        let mut sum = C64::ZERO;
        for line in corners.windows(2) {
            let ((t0, y0), (t1, y1)) = (line[0], line[1]);
            let (h, middle) = (t1 - t0, 0.5 * (t0 + t1) - start);
            let (even, odd) = moments(0.5 * w * h);
            let about_middle = C64::new(0.5 * (y0 + y1) * even, -0.5 * (y1 - y0) * odd);
            sum += about_middle * C64::polar(h, -w * middle);
        }
        // The integral against cosine and, with the other sign, against sine.
        let (cosine, sine) = (sum.re * 2.0 / length, -sum.im * 2.0 / length);
        found.push(Harmonic {
            number,
            frequency: number as f64 * frequency,
            magnitude: real::hypot(cosine, sine),
            phase: real::atan2(cosine, sine) * 180.0 / PI,
            ..Harmonic::default()
        });
    }
    let first = found[1];
    for harmonic in &mut found[1..] {
        harmonic.relative_magnitude = harmonic.magnitude / first.magnitude;
        harmonic.relative_phase = harmonic.phase - first.phase;
    }
    let others: f64 = found[2..].iter().map(|h| h.magnitude * h.magnitude).sum();
    let thd = 100.0 * others.sqrt() / first.magnitude;
    Ok(Fourier { signal: signal.name().to_string(), fundamental: frequency, thd, harmonics: found })
}

/// The means of cos(xu) and of u sin(xu) for u from -1 to 1: what a wave leaves of a line that is
/// constant, and of one that rises through zero.
fn moments(x: f64) -> (f64, f64) {
    // Below this the difference of two nearly equal numbers loses more than the next term of the
    // series, about x^6 / 5040, is worth.
    if x < 0.01 {
        let q = x * x;
        return (1.0 - q / 6.0 * (1.0 - q / 20.0), x / 3.0 * (1.0 - q / 10.0 * (1.0 - q / 28.0)));
    }
    let (sin, cos) = (real::sin(x), real::cos(x));
    (sin / x, (sin / x - cos) / x)
}

/// The harmonics as ngspice prints them, without the words on its grid of 200 points: there is
/// none here.
pub fn fourier_text(f: &Fourier) -> String {
    let word = |x: f64| crate::format::short(x).to_lowercase();
    let mut text = format!("Fourier analysis for {}:\n", f.signal);
    text += &format!("  No. Harmonics: {}, THD: {} %\n\n", f.harmonics.len(), word(f.thd));
    text += "Harmonic Frequency   Magnitude   Phase       Norm. Mag   Norm. Phase\n";
    text += "-------- ---------   ---------   -----       ---------   -----------\n";
    for h in &f.harmonics {
        let line = format!(
            " {:<4}    {:<11} {:<11} {:<11} {:<11} {}",
            h.number,
            word(h.frequency),
            word(h.magnitude),
            word(h.phase),
            word(h.relative_magnitude),
            word(h.relative_phase)
        );
        text += line.trim_end();
        text.push('\n');
    }
    text.push('\n');
    text
}
