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
use sumac_num::C64;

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
}

impl Generators {
    /// All noise currents at the operating point `x`.
    pub fn new(core: &Core, x: &[f64]) -> Result<Generators, Error> {
        let mut g = Generators { all: Vec::new(), origins: Vec::new() };
        let sys = &core.eq.sys;
        for n in &sys.noise {
            let i = n.conductance * (x[n.from as usize] - x[n.to as usize]);
            let flicker = if n.flicker == 0.0 { 0.0 } else { n.flicker * i.abs().powf(n.current_exponent) };
            let one = Generator { origin: 0, from: n.from, to: n.to, white: n.white, flicker, exponent: n.exponent };
            g.push(n.device, ["thermal", "flicker"], one);
        }
        let cx = EvalCx { x, time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin: core.opt.gmin };
        let mut found = Vec::new();
        for b in &sys.batches {
            let t = b.topology();
            for i in 0..t.n_inst() {
                b.noise(&cx, i, &mut found);
                for n in found.drain(..) {
                    let node = |k: u8| t.index[i * t.n_local + k as usize];
                    let (white, flicker, exponent) = (n.white, n.flicker, n.exponent);
                    let one = Generator { origin: 0, from: node(n.from), to: node(n.to), white, flicker, exponent };
                    g.push(t.devices[i], [n.label; 2], one);
                }
            }
        }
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
    /// transposed equations.
    pub fn parts(&self, y: &[C64], f: f64, parts: &mut [f64]) {
        parts.fill(0.0);
        for g in &self.all {
            let density = if g.flicker == 0.0 { g.white } else { g.white + g.flicker / f.powf(g.exponent) };
            let path = y[g.from as usize] - y[g.to as usize];
            parts[g.origin] += density * path.norm_sq();
        }
    }
}

/// Integral of a density given at two frequencies, taken as a power law between
/// them, which is what noise usually is.
pub(crate) fn area(f0: f64, s0: f64, f1: f64, s1: f64) -> f64 {
    if !(s0 > 0.0 && s1 > 0.0 && f0 > 0.0) || !(s0 + s1).is_finite() {
        return 0.5 * (s0 + s1) * (f1 - f0);
    }
    // With u = ln f the integrand is s0 f0 exp(k (u - u0)).
    let width = (f1 / f0).ln();
    let k = (s1 / s0).ln() + width;
    let mean = if k.abs() < 1e-4 { 1.0 + k * (0.5 + k / 6.0) } else { k.exp_m1() / k };
    s0 * f0 * width * mean
}

impl SmallSignal {
    /// Influence of a current into each node on `x[out.0] - x[out.1]`.
    pub fn influence(&mut self, eq: &Equations, out: (Unknown, Unknown), y: &mut [C64], stats: &mut Stats) -> Result<(), Error> {
        y.fill(C64::ZERO);
        y[out.0 as usize] += C64::from(1.0);
        y[out.1 as usize] -= C64::from(1.0);
        y[0] = C64::ZERO;
        self.solve_transposed(&mut y[1..], stats);
        all_finite(eq, y)
    }
}
