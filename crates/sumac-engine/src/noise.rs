/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Noise at one output, caused by every device in the circuit.
//!
//! Instead of following each noise current through the circuit, the transposed
//! equations are solved once per frequency. Their solution `y` tells how strongly
//! a current into any node moves the output, so each source costs one
//! multiplication.

use crate::ac::{all_finite, SmallSignal};
use crate::equations::Equations;
use crate::solver::describe;
use crate::{Core, Error, Stats};
use sumac_circuit::DeviceId;
use sumac_device::{EvalCx, Limiting, Unknown};
use sumac_num::{real, C64};

/// Where a contribution comes from: a device and one of its mechanisms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoiseOrigin {
    pub device: DeviceId,
    /// Such as `thermal` or `flicker`.
    pub mechanism: &'static str,
}

/// Noise at one frequency. Densities are per hertz and squared: V^2/Hz.
#[derive(Clone, Copy, Debug)]
pub struct NoisePoint<'a> {
    pub frequency: f64,
    pub output: f64,
    /// Magnitude of the gain from the input source to the output.
    pub gain: f64,
    /// Share of each origin in `output`, in the order of [`NoiseReport::origins`].
    pub parts: &'a [f64],
}

impl NoisePoint<'_> {
    /// Noise that a perfect circuit would need at its input to have the same at
    /// its output. Infinite where the input does not reach the output.
    pub fn input(&self) -> f64 {
        self.output / (self.gain * self.gain)
    }
}

/// Noise power collected over the whole frequency range, in V^2 (or A^2 at an
/// input that is a current source).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NoiseReport {
    pub origins: Vec<NoiseOrigin>,
    /// Share of each origin at the output.
    pub parts: Vec<f64>,
    pub output: f64,
    pub input: f64,
}

/// One noise current with density `white + flicker / f^exponent`.
struct Generator {
    origin: usize,
    from: Unknown,
    to: Unknown,
    white: f64,
    flicker: f64,
    exponent: f64,
}

pub(crate) struct Generators {
    all: Vec<Generator>,
    pub origins: Vec<NoiseOrigin>,
    /// What the user should know: which device makes less noise than expected.
    pub note: Option<String>,
}

impl Generators {
    /// All noise currents at the operating point `x`.
    pub fn new(core: &Core, x: &[f64]) -> Result<Generators, Error> {
        let mut g = Generators { all: Vec::new(), origins: Vec::new(), note: None };
        let sys = &core.eq.sys;
        let mut silent = Vec::new();
        for n in &sys.noise {
            silent.extend(n.no_noise().map(|why| (n.device, why)));
            let i = n.conductance * (x[n.from as usize] - x[n.to as usize]);
            let flicker = if n.flicker == 0.0 { 0.0 } else { n.flicker * real::pow(i.abs(), n.current_exponent) };
            let one = Generator { origin: 0, from: n.from, to: n.to, white: n.white, flicker, exponent: n.exponent };
            g.push(n.device, ["thermal", "flicker"], one);
        }
        let cx = EvalCx { x, from: x, time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin: core.opt.gmin };
        let mut found = Vec::new();
        for b in &sys.batches {
            let t = b.topology();
            for i in 0..t.n_inst() {
                silent.extend(b.no_noise(&cx, i).map(|why| (t.devices[i], why)));
                b.noise(&cx, i, &mut found);
                for n in found.drain(..) {
                    let node = |k: u8| t.index[i * t.n_local + k as usize];
                    let (white, flicker, exponent) = (n.white, n.flicker, n.exponent);
                    let one = Generator { origin: 0, from: node(n.from), to: node(n.to), white, flicker, exponent };
                    g.push(t.devices[i], [n.label; 2], one);
                }
            }
        }
        // One message, however many there are.
        g.note = silent.iter().min_by_key(|s| s.0).map(|&(device, why)| {
            let more = silent.len() - 1;
            let others = if more > 0 { format!(" (and {more} more like it)") } else { String::new() };
            format!("{} {why}{others}", core.eq.device_names[device as usize])
        });
        // An exponent that is not a number spoils the flicker noise.
        let valid = |g: &Generator| g.white.is_finite() && g.flicker.is_finite() && (g.flicker == 0.0 || g.exponent.is_finite());
        let name = |one: &Generator| &core.eq.device_names[g.origins[one.origin].device as usize];
        if let Some(one) = g.all.iter().find(|g| (g.white < 0.0 || g.flicker < 0.0) && valid(g)) {
            let device = name(one);
            return Err(Error::Request(format!("the noise density of {device} is negative")));
        }
        match g.all.iter().find(|g| !valid(g)) {
            Some(bad) => Err(Error::NotFinite {
                unknown: describe(sys, if bad.from != 0 { bad.from } else { bad.to }),
                device: Some(format!("the noise of {}", name(bad))),
            }),
            None => Ok(g),
        }
    }

    /// White and flicker noise of one generator are listed separately unless
    /// they carry the same name.
    fn push(&mut self, device: DeviceId, names: [&'static str; 2], g: Generator) {
        let Generator { from, to, white, flicker, exponent, .. } = g;
        if from == to {
            return;
        }
        let mut add = |mechanism, white, flicker| {
            self.all.push(Generator { origin: self.origins.len(), from, to, white, flicker, exponent });
            self.origins.push(NoiseOrigin { device, mechanism });
        };
        if names[0] == names[1] {
            if white != 0.0 || flicker != 0.0 {
                add(names[0], white, flicker);
            }
        } else {
            if white != 0.0 {
                add(names[0], white, 0.0);
            }
            if flicker != 0.0 {
                add(names[1], 0.0, flicker);
            }
        }
    }

    /// Density at the output due to each origin. `y` is the solution of the
    /// transposed equations; `common`, if there is any, comes on top of it.
    pub fn parts(&self, y: &[C64], common: &[C64], f: f64, parts: &mut [f64]) {
        parts.fill(0.0);
        for g in &self.all {
            let density = if g.flicker == 0.0 { g.white } else { g.white + g.flicker / real::pow(f, g.exponent) };
            let mut path = y[g.from as usize] - y[g.to as usize];
            if !common.is_empty() {
                path = path + (common[g.from as usize] - common[g.to as usize]);
            }
            parts[g.origin] += density * path.norm_sq();
        }
    }
}

/// Integral of a density given at two frequencies, taken as a power law between
/// them, which is what noise usually is.
fn area(f0: f64, s0: f64, f1: f64, s1: f64) -> f64 {
    if !(s0 > 0.0 && s1 > 0.0 && f0 > 0.0) || !(s0 + s1).is_finite() {
        return 0.5 * (s0 + s1) * (f1 - f0);
    }
    // With u = ln f the integrand is s0 f0 exp(k (u - u0)).
    let width = real::ln(f1 / f0);
    let k = real::ln(s1 / s0) + width;
    let mean = if k.abs() < 1e-4 { 1.0 + k * (0.5 + k / 6.0) } else { real::exp_m1(k) / k };
    s0 * f0 * width * mean
}

/// Noise at one frequency, wanted or on the way to a sum.
pub(crate) struct Density {
    pub f: f64,
    /// Of each origin at the output.
    pub parts: Vec<f64>,
    /// All of them together.
    pub output: f64,
    /// See [`NoisePoint::gain`].
    pub gain: f64,
}

/// Adds up the noise between frequencies.
pub(crate) struct Sum<'a> {
    pub report: NoiseReport,
    /// The noise at any frequency.
    pub ask: &'a mut dyn FnMut(f64) -> Result<Density, Error>,
    /// How many frequencies may still be asked for between those of the sweep.
    pub spare: usize,
    /// Whether more would have been needed.
    pub short: bool,
}

impl Sum<'_> {
    /// The noise from the first of five frequencies to the last. Where they do not follow a
    /// power law, or lie more than a decade apart, each half is done in the same way, with more
    /// frequencies, until they do. So a resonance that is far narrower than the steps of a sweep
    /// gives itself away by its flanks. What is added is right to 0.4 %.
    ///
    /// Three points are too few to tell. A power law can go through the top of a resonance and
    /// two points of its flank, and what is between them is then wrong by up to 7 %.
    pub fn collect(&mut self, points: [&Density; 5]) -> Result<(), Error> {
        let between = |a: &Density, b: &Density| area(a.f, a.output, b.f, b.output);
        let straight = |a: &Density, middle: &Density, b: &Density, allowed: f64| {
            let halves = between(a, middle) + between(middle, b);
            // Below that density there are rounding errors only, and no end of them.
            (between(a, b) - halves).abs() <= allowed * halves || halves <= 1e-44 * (b.f - a.f)
        };
        let [a, b, c, d, e] = points;
        let near = e.f <= 10.0 * a.f * (1.0 + 1e-9);
        let done = near && straight(a, c, e, 0.04) && straight(a, b, c, 0.01) && straight(c, d, e, 0.01)
            || e.f <= a.f * (1.0 + 1e-12);
        if done || self.spare < 4 {
            self.short |= !done;
            points.windows(2).for_each(|two| self.add(two[0], two[1]));
            return Ok(());
        }
        self.spare -= 4;
        for [a, c, e] in [[a, b, c], [c, d, e]] {
            let (b, d) = (self.halfway(a, c)?, self.halfway(c, e)?);
            self.collect([a, &b, c, &d, e])?;
        }
        Ok(())
    }

    /// The same for two frequencies with nothing known between them.
    pub fn collect_between(&mut self, a: &Density, e: &Density) -> Result<(), Error> {
        let c = self.halfway(a, e)?;
        let (b, d) = (self.halfway(a, &c)?, self.halfway(&c, e)?);
        self.collect([a, &b, &c, &d, e])
    }

    fn halfway(&mut self, a: &Density, b: &Density) -> Result<Density, Error> {
        (self.ask)((a.f * b.f).sqrt())
    }

    fn add(&mut self, a: &Density, b: &Density) {
        let [up0, up] = [a, b].map(|d| 1.0 / (d.gain * d.gain));
        for ((sum, &s0), &s1) in self.report.parts.iter_mut().zip(&a.parts).zip(&b.parts) {
            *sum += area(a.f, s0, b.f, s1);
            // What makes no noise has no equivalent at the input, even if nothing gets from
            // there to the output.
            if s0 + s1 > 0.0 {
                self.report.input += area(a.f, s0 * up0, b.f, s1 * up);
            }
        }
    }
}

impl SmallSignal<'_> {
    /// Influence of a current into each node on `x[out.0] - x[out.1]`, without
    /// [`SmallSignal::common`].
    pub fn influence(&mut self, eq: &Equations, out: (Unknown, Unknown), y: &mut [C64], stats: &mut Stats) -> Result<(), Error> {
        y.fill(C64::ZERO);
        y[out.0 as usize] += C64::from(1.0);
        y[out.1 as usize] -= C64::from(1.0);
        y[0] = C64::ZERO;
        self.solve_transposed(&mut y[1..], stats);
        self.share(y);
        all_finite(eq, y)
    }

    /// Magnitude of the response of the output to a source that adds to these equations.
    pub fn gain(&self, rows: &[(Unknown, f64)], y: &[C64]) -> f64 {
        let along = |y: &[C64]| rows.iter().fold(C64::ZERO, |h, &(row, weight)| h + y[row as usize] * weight);
        if self.common().is_empty() {
            along(y).abs()
        } else {
            (along(y) + along(self.common())).abs()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sums a density over a sweep, with `spare` frequencies more at most. Returns the sum, how
    /// many were asked for in between, and whether that was enough.
    fn sum(density: impl Fn(f64) -> f64, sweep: &[f64], spare: usize) -> (f64, usize, bool) {
        let mut asked = 0;
        let at = |f: f64| Density { f, parts: vec![density(f)], output: density(f), gain: 1.0 };
        let mut ask = |f: f64| {
            asked += 1;
            Ok(at(f))
        };
        let report = NoiseReport { parts: vec![0.0], ..Default::default() };
        let mut sum = Sum { report, ask: &mut ask, spare, short: false };
        let known: Vec<Density> = sweep.iter().map(|&f| at(f)).collect();
        for two in known.windows(2) {
            sum.collect_between(&two[0], &two[1]).unwrap();
        }
        let (all, short) = (sum.report.parts[0], sum.short);
        assert_eq!(sum.report.input, all);
        (all, asked, !short)
    }

    /// The noise of a resistor in a tank at 1 MHz: `pi/2 q` times its density at low frequencies
    /// and its frequency, for any `q`. Two frequencies are enough of a sweep.
    #[test]
    fn a_resonance_is_found_however_narrow() {
        for q in [0.5, 3.0, 100.0, 5e4, 1e7] {
            for (start, stop) in [(1.0, 1e12), (3.0, 1e9), (0.9e3, 1.1e10)] {
                let tank = |f: f64| {
                    let x = f / 1e6;
                    1.0 / ((1.0 - x * x).powi(2) + (x / q).powi(2))
                };
                let (got, asked, enough) = sum(tank, &[start, stop], 10_000);
                let exact = std::f64::consts::FRAC_PI_2 * q * 1e6 - start;
                assert!((got / exact - 1.0).abs() < 4e-3 && enough, "q = {q}: {got:e} instead of {exact:e}");
                assert!(asked < 500, "q = {q}: {asked} frequencies");
            }
        }
    }

    /// Flat noise, and noise that falls with the frequency, need no more than four a decade.
    #[test]
    fn a_power_law_is_not_asked_for_twice() {
        for power in [0.0, -1.0, -2.0, 1.0] {
            let (got, asked, enough) = sum(|f| f.powf(power), &[1.0, 1e8], 10_000);
            let exact = if power == -1.0 { 1e8f64.ln() } else { (1e8f64.powf(power + 1.0) - 1.0) / (power + 1.0) };
            assert!((got / exact - 1.0).abs() < 1e-12 && enough, "{power}");
            assert_eq!(asked, 31);
        }
    }

    /// More resonances than anybody can follow end the search, and it is known.
    #[test]
    fn there_is_an_end_to_it() {
        let comb = |f: f64| 1.0 + 1e3 * (f / 1e3).sin().powi(100);
        let (_, asked, enough) = sum(comb, &[1.0, 1e9], 2_000);
        assert!(!enough && asked <= 2_003, "{asked}");
        // Silence is not a riddle.
        assert_eq!(sum(|_| 0.0, &[1.0, 1e9], 2_000), (0.0, 63, true));
    }
}
