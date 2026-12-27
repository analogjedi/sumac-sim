/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! 1/f noise for `trnoise`: white noise through the filter of N. J. Kasdin, "Discrete simulation of
//! colored noise and stochastic processes and 1/f^a power law noise generation", Proceedings of
//! the IEEE 83 (5), 1995, pages 802 to 827, as in `1-f-code.c` of ngspice 47.
//!
//! There the sum is a circular convolution over the whole run, which ties its beginning to its
//! end. Here it is the sum that the paper defines: a sample depends on the numbers up to its own.

use sumac_num::random::{normal, number_key};
use sumac_post::causal_sum;

/// So many samples are made at once at least. The value only matters for the time it takes.
const FIRST: usize = 1024;

/// `n` samples, the first of them 0, for `exponent` between 0 and 2 and white noise of the
/// standard deviation `rms`, of which the `k`th number belongs to `number_key(key, k)`.
pub(crate) fn samples(key: u64, exponent: f64, rms: f64, n: usize) -> Vec<f64> {
    if n == 0 {
        return Vec::new();
    }
    let whole = n.max(FIRST).next_power_of_two();
    let numbers: Vec<f64> = (0..whole as u64).map(|k| normal(number_key(key, k))).collect();
    let mut filter = Vec::with_capacity(whole);
    let mut h = 1.0;
    for k in 1..=whole {
        filter.push(h);
        h *= (0.5 * exponent + (k - 1) as f64) / k as f64;
    }
    // The transform rounds a sample by what else it transforms. In pieces whose sizes do not
    // depend on `n`, a longer run begins with the same bits as a shorter one.
    let mut out = causal_sum(&filter[..FIRST], &numbers[..FIRST]);
    while out.len() < n {
        let half = out.len();
        out.extend_from_slice(&causal_sum(&filter[..2 * half], &numbers[..2 * half])[half..]);
    }
    out.truncate(n);
    let first = out.first().copied().unwrap_or(0.0);
    out.iter_mut().for_each(|x| *x = rms * (*x - first));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use sumac_num::random::key;
    use sumac_post::{fft, Values, Vector, Window};

    #[test]
    fn samples_are_the_sum_that_the_paper_defines() {
        for exponent in [0.5, 1.0, 1.7] {
            let x = samples(5, exponent, 2.0, 3000);
            let u = |k: usize| normal(number_key(5, k as u64));
            for n in [0, 1, 2, 700, 1023, 1024, 2999] {
                let mut h = 1.0;
                let mut sum = 0.0;
                for k in 0..=n {
                    sum += h * u(n - k);
                    h *= (0.5 * exponent + k as f64) / (k + 1) as f64;
                }
                let wanted = 2.0 * (sum - u(0));
                assert!((x[n] - wanted).abs() < 1e-12, "sample {n}: {} instead of {wanted}", x[n]);
            }
        }
    }

    #[test]
    fn a_longer_run_begins_with_the_same_bits() {
        let long = samples(9, 1.0, 1e-3, 10_000);
        for n in [2, 1000, 1024, 1025, 4097] {
            assert_eq!(samples(9, 1.0, 1e-3, n), long[..n], "{n}");
        }
    }

    /// One-sided, in V^2/Hz: 16 periodograms of 4096 samples each with a Hann window, averaged.
    fn spectrum(x: &[f64], step: f64) -> Vec<f64> {
        const N: usize = 4096;
        let weight = |k: usize| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * k as f64 / N as f64).cos();
        let time = Vector::new("time", "s", Values::Real((0..N).map(|k| k as f64).collect()));
        let mut sum = vec![0.0; N / 2 + 1];
        for piece in x.chunks_exact(N) {
            let rows = piece.iter().enumerate().map(|(k, x)| x * weight(k)).collect();
            let out = fft(&time, &[&Vector::new("x", "V", Values::Real(rows))], Window::named("none", 0.0).unwrap()).unwrap();
            let Values::Complex(lines) = &out[1].values else { panic!("a spectrum is complex") };
            // A line has 2 |X| / N, and the density is 2 step |X|^2 / (sum of squares of the window).
            let scale = 2.0 * step * (N * N) as f64 / 4.0 / (0.375 * N as f64) / (x.len() / N) as f64;
            sum.iter_mut().zip(lines).for_each(|(s, z)| *s += scale * (z[0] * z[0] + z[1] * z[1]));
        }
        sum
    }

    #[test]
    fn the_spectrum_has_its_slope_and_its_level() {
        let (rms, step) = (1e-3, 1e-6);
        for exponent in [0.5, 1.0, 1.5] {
            let found = spectrum(&samples(key(1, "v1"), exponent, rms, 65_536), step);
            let law = |k: usize| {
                let half = std::f64::consts::PI * k as f64 / 4096.0;
                2.0 * rms * rms * step / (2.0 * half.sin()).powf(exponent)
            };
            // A straight line through the logarithms.
            let points: Vec<(f64, f64)> = (4..=400).map(|k| ((k as f64).ln(), found[k].ln())).collect();
            let mean = |f: &dyn Fn(&(f64, f64)) -> f64| points.iter().map(f).sum::<f64>() / points.len() as f64;
            let (x, y) = (mean(&|p| p.0), mean(&|p| p.1));
            let slope = mean(&|p| (p.0 - x) * (p.1 - y)) / mean(&|p| (p.0 - x).powi(2));
            assert!((slope + exponent).abs() < 0.05, "slope {slope} for {exponent}");
            let level = (30..=50).map(|k| found[k] / law(k)).sum::<f64>() / 21.0;
            assert!((level - 1.0).abs() < 0.15, "level {level} for {exponent}");
        }
    }
}
