/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Waveforms made of random numbers: `trnoise` and `trrandom`.
//!
//! What they mean was taken from ngspice 47: `vsrcload.c` and `vsrcacct.c` say when a value
//! changes, `1-f-code.c` and `1-f-code.h` what it is drawn from. The numbers are not those of
//! ngspice. Each belongs to the seed, the full name of the source, the part of the noise and the
//! place in the sequence, see [`sumac_num::random`], so nothing else in a circuit changes them.

use crate::source::{after, periods, rounding};
use sumac_num::random::{key, normal, number_key, symmetric, uniform};
use sumac_num::{math, real};
use std::sync::Arc;

/// No source of a circuit jumps: a new value is reached in this part of the time for which it
/// stays. Small enough not to matter, and long enough for the solver to see an edge.
pub const JUMP: f64 = 1e-3;

/// So many values are made ahead for one source, 2^21, which takes 16 MB.
pub const MOST_VALUES: usize = 1 << 21;

/// `trnoise`: white noise and 1/f noise on straight lines between samples, and random steps
/// between two levels.
#[derive(Clone, Debug, PartialEq)]
pub struct Noise {
    /// The DC value of the source, to which the noise is added.
    pub offset: f64,
    /// What the random numbers of this source belong to.
    pub key: u64,
    /// The rms value of the white noise at the samples.
    pub rms: f64,
    /// The time from one sample to the next. The first one, at time 0, is 0.
    pub step: f64,
    /// The power of 1/f in the spectrum of the other noise, and the rms value of the white noise
    /// that it is filtered from.
    pub exponent: f64,
    pub flicker_rms: f64,
    /// The samples of the 1/f noise, as many as [`Noise::samples`] says.
    pub flicker: Arc<[f64]>,
    /// How much higher the upper level is, and the mean times on the lower and the upper one.
    pub height: f64,
    pub capture: f64,
    pub emission: f64,
    /// When the level changes: up first, then down.
    changes: Arc<[f64]>,
    /// The time for which the samples and the changes were made.
    until: f64,
}

impl Noise {
    /// `numbers` are those of `trnoise`, in its order.
    pub fn new(numbers: [f64; 7], offset: f64, key: u64) -> Noise {
        let [rms, step, exponent, flicker_rms, height, capture, emission] = numbers;
        let (flicker, changes) = (Arc::default(), Arc::default());
        Noise { offset, key, rms, step, exponent, flicker_rms, flicker, height, capture, emission, changes, until: 0.0 }
    }

    /// Whether the numbers make sense. Says what is wrong if they do not.
    pub fn check(&self) -> Result<(), String> {
        let numbers = [
            (self.offset, "DC value"),
            (self.rms, "rms value"),
            (self.step, "step"),
            (self.exponent, "exponent of the 1/f part"),
            (self.flicker_rms, "rms of the 1/f part"),
            (self.height, "height of the steps"),
            (self.capture, "capture time"),
            (self.emission, "emission time"),
        ];
        if let Some((v, what)) = numbers.iter().find(|n| !n.0.is_finite()) {
            return Err(format!("'trnoise': the {what} is {v}"));
        }
        // The exponent, and the times of steps that have no height, have words of their own below.
        if let Some((_, what)) = [1, 2, 4, 5].map(|k| numbers[k]).iter().find(|n| n.0 < 0.0) {
            return Err(format!("'trnoise': the {what} must not be negative"));
        }
        if self.is_sampled() && self.step == 0.0 {
            return Err("'trnoise' has an amplitude but no time step: its second number must be above 0".into());
        }
        if self.flicker_rms > 0.0 && !(self.exponent > 0.0 && self.exponent < 2.0) {
            return Err(format!("'trnoise': the exponent of the 1/f part must be above 0 and below 2, and this one is {}", self.exponent));
        }
        if self.height > 0.0 && !(self.capture > 0.0 && self.emission > 0.0) {
            return Err("'trnoise' with steps needs a capture time and an emission time above 0".into());
        }
        Ok(())
    }

    /// Gets ready for a transient analysis up to `stop`: draws the times at which the level
    /// changes. The samples of the 1/f noise are to be made after that.
    pub fn prepare(&mut self, stop: f64) -> Result<(), String> {
        self.until = stop;
        let samples = (stop / self.step).floor() + 2.0;
        if self.flicker_rms > 0.0 && samples > MOST_VALUES as f64 {
            return Err(format!(
                "'trnoise': the 1/f part would need {samples} values (stop time / step), and up to {MOST_VALUES} are made: \
                 use a longer step or leave the 1/f part out"
            ));
        }
        let mut changes = Vec::new();
        let mut time = 0.0;
        // One more than fits: how long the edge of a change takes follows from the next one.
        while self.height > 0.0 && time <= stop {
            if changes.len() == MOST_VALUES {
                return Err(format!(
                    "'trnoise': the steps would change the level more than {MOST_VALUES} times until the stop time: \
                     use longer capture and emission times"
                ));
            }
            let k = changes.len() as u64;
            let (mean, part) = if k.is_multiple_of(2) { (self.capture, "capture") } else { (self.emission, "emission") };
            time -= mean * math::ln(uniform(number_key(key(self.key, part), k / 2)));
            changes.push(time);
        }
        self.changes = changes.into();
        Ok(())
    }

    /// How many samples of 1/f noise the time takes for which this was prepared.
    pub fn samples(&self) -> usize {
        if self.flicker_rms > 0.0 { (self.until / self.step) as usize + 2 } else { 0 }
    }

    /// What the `k`th number of the white noise that the 1/f noise is filtered from belongs to.
    pub fn flicker_key(&self) -> u64 {
        key(self.key, "1/f")
    }

    /// What was made for a limited time only, if anything, and for how long.
    pub(crate) fn made_until(&self) -> Option<(&'static str, f64)> {
        if self.flicker_rms > 0.0 {
            Some(("1/f noise", self.until))
        } else {
            (self.height > 0.0).then_some(("step noise", self.until))
        }
    }

    /// Whether there is noise that has a new value after each `step`, not only one that changes levels.
    pub(crate) fn is_sampled(&self) -> bool {
        self.rms > 0.0 || self.flicker_rms > 0.0
    }

    fn sample(&self, n: u64) -> f64 {
        if n == 0 {
            return 0.0;
        }
        let white = if self.rms > 0.0 { self.rms * normal(number_key(key(self.key, "white"), n)) } else { 0.0 };
        // Behind the last one no analysis goes.
        white + self.flicker.get(n as usize).or(self.flicker.last()).unwrap_or(&0.0)
    }

    pub(crate) fn value(&self, t: f64) -> f64 {
        if t <= 0.0 {
            return self.offset;
        }
        let mut v = self.offset;
        if self.is_sampled() {
            let at = t / self.step;
            let nearest = at.round();
            v += if (t - nearest * self.step).abs() <= rounding(t, 0.0) {
                self.sample(nearest as u64)
            } else {
                let n = at.floor();
                let (a, b) = (self.sample(n as u64), self.sample(n as u64 + 1));
                a + (at - n) * (b - a)
            };
        }
        if let Some((k, start, edge)) = self.change_before(t) {
            let part = if t >= start + edge - rounding(t, 0.0) { 1.0 } else { (t - start) / edge };
            v += self.height * if k.is_multiple_of(2) { part } else { 1.0 - part };
        }
        v
    }

    /// The last change of the level before `t`: which one, when, and how long its edge takes.
    fn change_before(&self, t: f64) -> Option<(usize, f64, f64)> {
        let k = self.changes.partition_point(|&c| c < t).checked_sub(1)?;
        let start = self.changes[k];
        Some((k, start, JUMP * (self.changes.get(k + 1).unwrap_or(&start) - start)))
    }

    pub(crate) fn next_corner(&self, t: f64) -> f64 {
        let mut next = f64::INFINITY;
        if self.is_sampled() {
            next = periods(t, self.step).map(|s| after(t, 0.0, s)).into_iter().fold(next, f64::min);
        }
        let passed = self.changes.partition_point(|&c| after(t, 0.0, c) == f64::INFINITY);
        if let Some((_, start, edge)) = passed.checked_sub(1).and_then(|k| self.change_before(self.changes[k].next_up())) {
            next = next.min(after(t, 0.0, start + edge));
        }
        next.min(self.changes.get(passed).copied().unwrap_or(f64::INFINITY))
    }

    /// The slope at time `t`, which is no corner.
    pub(crate) fn slope(&self, t: f64) -> f64 {
        if t <= 0.0 {
            return 0.0;
        }
        let mut slope = 0.0;
        if self.is_sampled() {
            let n = (t / self.step).floor() as u64;
            slope = (self.sample(n + 1) - self.sample(n)) / self.step;
        }
        match self.change_before(t) {
            Some((k, start, edge)) if t < start + edge => {
                slope + if k.is_multiple_of(2) { self.height } else { -self.height } / edge
            }
            _ => slope,
        }
    }
}

/// What `trrandom` draws from, with its two parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Distribution {
    /// Between `-a` and `a`, plus `b`.
    Uniform,
    /// With the standard deviation `a` and the mean `b`.
    Normal,
    /// With the mean `a`, plus `b`.
    Exponential,
    /// Whole numbers with the mean `a`, plus `b`.
    Poisson,
}

/// Beyond this mean `exp(-mean)` leaves the numbers of a double.
const MOST_POISSON: f64 = 500.0;

/// `trrandom`: a new random value after each `step`.
#[derive(Clone, Debug, PartialEq)]
pub struct Random {
    /// The DC value of the source, to which the numbers are added.
    pub offset: f64,
    /// What the random numbers of this source belong to.
    pub key: u64,
    pub law: Distribution,
    /// How long a value stays.
    pub step: f64,
    /// When the first one comes. Until then the value is `b`.
    pub delay: f64,
    /// The parameters of the law.
    pub a: f64,
    pub b: f64,
    /// How long it takes to get from one value to the next, a part of `step`.
    pub edge: f64,
}

impl Random {
    /// Whether the numbers make sense. Says what is wrong if they do not.
    pub fn check(&self) -> Result<(), String> {
        for (v, what) in [(self.offset, "DC value"), (self.delay, "delay"), (self.a, "first parameter"), (self.b, "second parameter")] {
            if !v.is_finite() {
                return Err(format!("'trrandom': the {what} is {v}"));
            }
        }
        if !(self.step > 0.0 && self.step.is_finite()) {
            return Err("'trrandom' needs a time step above 0".into());
        }
        if self.delay < 0.0 {
            return Err("'trrandom': the delay must not be negative".into());
        }
        if !(self.edge > 0.0 && self.edge < self.step) {
            return Err("'trrandom': the time from one value to the next must be a part of its step".into());
        }
        match self.law {
            Distribution::Exponential if self.a <= 0.0 => Err("'trrandom' of type 3 needs a mean above 0".into()),
            Distribution::Poisson if !(self.a > 0.0 && self.a <= MOST_POISSON) => {
                Err(format!("'trrandom' of type 4 needs a mean above 0 and up to {MOST_POISSON}, and this one has {}", self.a))
            }
            _ => Ok(()),
        }
    }

    /// The `k`th value; before the first one the source is at `b`.
    fn drawn(&self, k: i64) -> f64 {
        if k < 0 {
            return self.b;
        }
        let key = number_key(key(self.key, "random"), k as u64);
        self.b
            + match self.law {
                Distribution::Uniform => self.a * symmetric(key, 0),
                Distribution::Normal => self.a * normal(key),
                Distribution::Exponential => -self.a * math::ln(uniform(key)),
                Distribution::Poisson => poisson(self.a, uniform(key)),
            }
    }

    /// Which value belongs to `t`, and how much later than its beginning that is. At or next to
    /// the beginning of a value it is still the one before that counts.
    fn place(&self, t: f64) -> (i64, f64) {
        let s = t - self.delay;
        let slack = rounding(t, self.delay);
        if s <= slack {
            return (-1, self.step);
        }
        let k = ((s - slack) / self.step).floor();
        (k as i64, s - k * self.step)
    }

    pub(crate) fn value(&self, t: f64) -> f64 {
        let (k, since) = self.place(t);
        let to = self.drawn(k);
        if since >= self.edge - rounding(t, self.delay) {
            return self.offset + to;
        }
        let from = self.drawn(k - 1);
        self.offset + (from + since / self.edge * (to - from))
    }

    pub(crate) fn next_corner(&self, t: f64) -> f64 {
        let starts = periods(t - self.delay, self.step).into_iter();
        starts.flat_map(|s| [after(t, self.delay, s), after(t, self.delay, s + self.edge)]).fold(f64::INFINITY, f64::min)
    }

    /// The slope at time `t`, which is no corner.
    pub(crate) fn slope(&self, t: f64) -> f64 {
        let (k, since) = self.place(t);
        if since < self.edge { (self.drawn(k) - self.drawn(k - 1)) / self.edge } else { 0.0 }
    }
}

/// The smallest number whose cumulative probability exceeds `u`, for a mean up to [`MOST_POISSON`].
fn poisson(mean: f64, u: f64) -> f64 {
    let mut k = 0.0;
    let mut share = real::exp(-mean);
    let mut sum = share;
    // The sum of all shares may stay just below the largest `u`: then the shares have ended.
    while sum <= u && (k < mean || sum + share > sum) {
        k += 1.0;
        share *= mean / k;
        sum += share;
    }
    k
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Source, Wave};

    fn mean_and_deviation(x: &[f64]) -> (f64, f64) {
        let mean = x.iter().sum::<f64>() / x.len() as f64;
        (mean, (x.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / x.len() as f64).sqrt())
    }

    fn noise(numbers: [f64; 7], stop: f64) -> Noise {
        let mut n = Noise::new(numbers, 1.0, 77);
        n.check().unwrap();
        n.prepare(stop).unwrap();
        // Something for the 1/f noise, which is made elsewhere.
        n.flicker = (0..n.samples()).map(|k| 1e-3 * ((k * k) % 7) as f64).collect();
        n
    }

    fn random(law: Distribution, a: f64, b: f64) -> Random {
        Random { offset: 1.0, key: 3, law, step: 1e-5, delay: 2.5e-5, a, b, edge: 1e-8 }
    }

    #[test]
    fn white_samples_are_normal() {
        let n = noise([2.0, 1e-6, 0.0, 0.0, 0.0, 0.0, 0.0], 1.0);
        let x: Vec<f64> = (1..=100_000).map(|k| n.value(k as f64 * 1e-6) - 1.0).collect();
        let (mean, rms) = mean_and_deviation(&x);
        assert!(mean.abs() < 0.03 && (rms - 2.0).abs() < 0.03, "{mean} {rms}");
        let beyond = x.iter().filter(|v| v.abs() > 4.0).count();
        assert!((4250..4850).contains(&beyond), "{beyond}");
    }

    #[test]
    fn a_value_between_two_samples_lies_on_the_line() {
        let n = noise([2.0, 1e-6, 1.0, 1.0, 0.0, 0.0, 0.0], 1e-3);
        assert_eq!((n.value(0.0), n.samples()), (1.0, 1002));
        for k in 0..900 {
            let at = |s: f64| n.value((k as f64 + s) * 1e-6);
            assert!((at(0.5) - 0.5 * (at(0.0) + at(1.0))).abs() < 1e-12);
        }
    }

    #[test]
    fn steps_stay_as_long_as_they_should() {
        let n = noise([0.0, 0.0, 0.0, 0.0, 0.01, 2e-5, 4e-5], 0.1);
        let stays = |from: usize| {
            let times: Vec<f64> = std::iter::once(&0.0).chain(n.changes.iter()).copied().collect();
            times.windows(2).skip(from).step_by(2).map(|w| w[1] - w[0]).collect::<Vec<_>>()
        };
        let ((down, _), (up, _)) = (mean_and_deviation(&stays(0)), mean_and_deviation(&stays(1)));
        assert!((down - 2e-5).abs() < 2e-6 && (up - 4e-5).abs() < 4e-6, "{down} {up}");
        // Between the edges it is one level or the other, to the last bit.
        for (k, w) in n.changes.windows(2).enumerate() {
            let level = if k % 2 == 0 { 1.01 } else { 1.0 };
            for part in [0.0011, 0.5, 0.999] {
                assert_eq!(n.value(w[0] + part * (w[1] - w[0])), level, "change {k}");
            }
        }
        assert_eq!(n.value(0.5 * n.changes[0]), 1.0);
    }

    #[test]
    fn random_values_have_their_distributions() {
        for (law, a, b, mean, deviation) in [
            (Distribution::Uniform, 2.0, 3.0, 3.0, 2.0 / 3f64.sqrt()),
            (Distribution::Normal, 2.0, 3.0, 3.0, 2.0),
            (Distribution::Exponential, 2.0, 3.0, 5.0, 2.0),
            (Distribution::Poisson, 2.0, 3.0, 5.0, 2f64.sqrt()),
            (Distribution::Poisson, 500.0, 0.0, 500.0, 500f64.sqrt()),
        ] {
            let r = random(law, a, b);
            let x: Vec<f64> = (0..100_000).map(|k| r.value(2.5e-5 + (k as f64 + 0.5) * 1e-5) - 1.0).collect();
            let (m, d) = mean_and_deviation(&x);
            assert!((m - mean).abs() < 0.015 * a && (d - deviation).abs() < 0.015 * a, "{law:?}: {m} {d}");
            match law {
                Distribution::Uniform => assert!(x.iter().all(|v| (v - b).abs() < a)),
                Distribution::Exponential => assert!(x.iter().all(|&v| v > b)),
                Distribution::Poisson => assert!(x.iter().all(|v| v.fract() == 0.0 && *v >= b)),
                Distribution::Normal => {}
            }
        }
    }

    #[test]
    fn the_most_unlikely_numbers_are_numbers() {
        for u in [0.5f64.powi(53), 1.0 - 0.5f64.powi(53)] {
            for mean in [1e-9, 1.0, 500.0] {
                let k = poisson(mean, u);
                assert!(k >= 0.0 && k < mean + 10.0 * mean.sqrt() + 30.0, "{mean} {u}: {k}");
            }
        }
        assert_eq!((poisson(1.0, 0.36), poisson(1.0, 0.37), poisson(1.0, 0.74)), (0.0, 1.0, 2.0));
    }

    /// From one corner to the next the wave is a straight line with the slope that it says, and
    /// where a new value begins it is still at the old one.
    #[test]
    fn between_corners_there_are_straight_lines() {
        let waves = [
            Wave::Noise(Box::new(noise([1e-3, 1e-6, 1.0, 1e-3, 0.0, 0.0, 0.0], 2e-4))),
            Wave::Noise(Box::new(noise([1e-3, 1e-6, 0.0, 0.0, 0.01, 2e-6, 5e-6], 2e-4))),
            Wave::Noise(Box::new(noise([0.0, 0.0, 0.0, 0.0, 0.01, 2e-6, 5e-6], 2e-4))),
            Wave::Random(random(Distribution::Normal, 0.1, 3.0)),
        ];
        for w in waves {
            let mut t = 0.0;
            let mut corners = 0;
            while t < 1.9e-4 {
                let next = w.next_corner(t);
                assert!(next > t && next < 2.5e-4, "{t} {next}");
                let h = next - t;
                let (from, slope) = (w.value(t + 0.1 * h), w.slope(t, 0.1 * h, true));
                for part in [0.3, 0.7, 1.0] {
                    let line = from + slope * (part - 0.1) * h;
                    let v = w.value(t + part * h);
                    assert!((v - line).abs() < 1e-9, "{w:?}\n{v} instead of {line} at {t} + {part} of {h}");
                }
                (t, corners) = (next, corners + 1);
            }
            assert!(corners >= 34, "{corners}");
        }
        let still = Wave::Noise(Box::new(noise([0.0; 7], 1.0)));
        assert_eq!((still.next_corner(0.0), still.value(0.3)), (f64::INFINITY, 1.0));
        let r = random(Distribution::Normal, 0.1, 3.0);
        assert_eq!((r.value(0.0), r.value(2.5e-5)), (4.0, 4.0));
        assert_eq!(r.value(4e-5), r.value(4.5e-5 - 1e-9));
        assert_eq!(r.value(4e-5), r.value(4.5e-5));
        let s = Source { dc: Some(1.0), ac_mag: 0.0, ac_phase: 0.0, wave: Some(Wave::Random(r)) };
        assert_eq!((s.dc_value(), s.value(0.0)), (1.0, 4.0));
    }
}
