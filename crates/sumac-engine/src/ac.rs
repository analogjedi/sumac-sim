/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Small-signal analysis around an operating point.

use crate::equations::{Equations, Hold, Mode, Values};
use crate::op::Laws;
use crate::solver::{counted, describe};
use crate::{Core, Error, Stats};
use sumac_circuit::SweepScale;
use sumac_device::Limiting;
use sumac_num::{real, C64};
use sumac_sparse::{Lu, Settings, Symbolic};
use std::f64::consts::TAU;
use std::sync::Arc;

/// The circuit linearised at one operating point.
///
/// Where the DC equations leave something open, laws take the place of some equations here
/// as well. At low frequencies the charge of an island is a small difference of large
/// currents in its equations, and it is all that decides about its level.
pub(crate) struct SmallSignal<'a> {
    values: Values,
    laws: Option<&'a Laws>,
    omega: f64,
    a: Vec<C64>,
    lu: Option<Lu<C64>>,
    /// For noise: what the laws add to the influence of a current into each node.
    common: Vec<C64>,
}

impl<'a> SmallSignal<'a> {
    pub fn new(core: &mut Core, x: &[f64], drive: &[f64], laws: Option<&'a Laws>) -> SmallSignal<'a> {
        let eq = &core.eq;
        let mut values = eq.values();
        let mode = Mode { time: 0.0, charges: true, derivatives: true, sums: true, limiting: Limiting::Off, hold: Hold::None, gmin: core.opt.gmin };
        eq.eval(x, drive, mode, &mut values, &mut core.pool);
        for s in &eq.sys.ac_stamps {
            let k = eq.position(s.row, s.col).expect("an element has the same matrix entries in every analysis");
            values.slopes.g[k] += s.g;
            values.slopes.c[k] += s.c;
        }
        let size = laws.map_or(&eq.pattern, |l| &l.pattern).nnz();
        SmallSignal { values, laws, omega: 0.0, a: vec![C64::ZERO; size], lu: None, common: Vec::new() }
    }

    /// Prepare for solving at frequency `f` in hertz.
    pub fn set_frequency(&mut self, eq: &Equations, f: f64) -> Result<(), Error> {
        self.omega = TAU * f;
        if let Some(laws) = self.laws {
            laws.small_signals(&self.values, self.omega, &mut self.a);
        } else {
            for ((a, &g), &c) in self.a.iter_mut().zip(&self.values.slopes.g).zip(&self.values.slopes.c) {
                *a = C64::new(g, TAU * f * c);
            }
        }
        let singular = |e| match e {
            sumac_sparse::Error::Singular { col } => Error::Singular { unknowns: vec![describe(&eq.sys, col + 1)] },
            sumac_sparse::Error::NotFinite { row, .. } => {
                let unknown = Error::NotFinite { unknown: describe(&eq.sys, row + 1), device: None };
                eq.invalid(&self.values, true).unwrap_or(unknown)
            }
            sumac_sparse::Error::StructurallySingular { cols, .. } => {
                Error::Singular { unknowns: cols.iter().take(8).map(|c| describe(&eq.sys, c + 1)).collect() }
            }
        };
        match &mut self.lu {
            Some(lu) => lu.refactor(&self.a).map(|_| ()).map_err(singular),
            None => {
                let sample: Vec<f64> = self.a.iter().map(|v| v.abs()).collect();
                let pattern = self.laws.map_or(&eq.pattern, |l| &l.pattern);
                let settings = self.laws.map_or(Settings::default(), |l| l.settings());
                let sym = Symbolic::analyze(pattern, Some(&sample), &settings).map_err(singular)?;
                let mut lu = Lu::new(Arc::new(sym));
                lu.factor(&self.a).map_err(singular)?;
                self.lu = Some(lu);
                Ok(())
            }
        }
    }

    /// Response to the contributions `re + j im`, which include ground's place.
    pub fn respond(&mut self, eq: &Equations, re: &[f64], im: &[f64], x: &mut [C64], stats: &mut Stats) -> Result<(), Error> {
        for ((x, re), im) in x.iter_mut().zip(re).zip(im) {
            *x = C64::new(-re, -im);
        }
        x[0] = C64::ZERO;
        let signal = |k: u32| {
            let s = &eq.sys.sources[k as usize].source;
            let angle = s.ac_phase * (std::f64::consts::PI / 180.0);
            C64::new(-s.ac_mag * real::cos(angle), -s.ac_mag * real::sin(angle))
        };
        let mut before = None;
        if let Some(laws) = self.laws {
            let plain = x.to_vec();
            laws.drive(self.omega, signal, x);
            before = Some((laws, plain, x.to_vec()));
        }
        let lu = self.lu.as_mut().expect("frequency not set");
        counted(lu, stats, |lu| lu.solve(&mut x[1..]));
        if let Some((laws, plain, b)) = before {
            // Each round takes away all but a small part of what is wrong.
            for _ in 0..3 {
                let Some(mut wrong) = laws.small_rest(eq, &self.values, self.omega, &plain, &b, x) else { break };
                lu.solve_unchecked(&mut wrong[1..]);
                x.iter_mut().zip(&wrong).for_each(|(x, d)| *x = *x - *d);
            }
        }
        if let Some(law) = self.laws.filter(|_| self.omega == 0.0).and_then(|l| l.runs_away(&self.values, x, |k| -signal(k))) {
            return Err(Error::NoSteadyState(format!(
                "at 0 Hz the signal at {} is infinite, as nothing but capacitance or inductance limits it. Start the sweep \
                 above 0 Hz",
                describe(&eq.sys, law.row)
            )));
        }
        all_finite(eq, x)
    }

    /// What the laws add to the influence of each equation on the output, if there are any:
    /// see [`Laws::share`].
    pub fn common(&self) -> &[C64] {
        &self.common
    }
    /// Take the shares of the laws out of `y`, a solution of the transposed equations.
    pub fn share(&mut self, y: &mut [C64]) {
        if let Some(laws) = self.laws {
            self.common.resize(y.len(), C64::ZERO);
            laws.share(self.omega, y, &mut self.common);
        }
    }

    /// Solve the transposed equations in place, ground's place left out.
    pub fn solve_transposed(&mut self, b: &mut [C64], stats: &mut Stats) {
        counted(self.lu.as_mut().expect("frequency not set"), stats, |lu| lu.solve_transpose(b));
    }
}

/// A solution beyond the range of numbers is an error, not a result.
pub(crate) fn all_finite(eq: &Equations, x: &[C64]) -> Result<(), Error> {
    match x.iter().position(|v| !(v.re.is_finite() && v.im.is_finite())) {
        Some(u) => Err(Error::NotFinite { unknown: describe(&eq.sys, u as u32), device: None }),
        None => Ok(()),
    }
}

/// Frequencies of a sweep.
pub fn frequencies(scale: SweepScale, points: usize, start: f64, stop: f64) -> Result<Vec<f64>, Error> {
    let log = scale != SweepScale::Linear;
    // The points of a logarithmic sweep are counted by the ratio of its ends. Where
    // that is beyond all numbers, the count would be the largest there is.
    let apart = log && !(stop / start).is_finite();
    if points == 0 || !(start <= stop) || start < 0.0 || (log && start == 0.0) || !stop.is_finite() || apart {
        return Err(Error::Request(format!("cannot sweep frequency from {start} to {stop} with {points} points")));
    }
    if !log {
        let step = if points > 1 { (stop - start) / (points - 1) as f64 } else { 0.0 };
        return Ok((0..points).map(|k| start + k as f64 * step).collect());
    }
    let base: f64 = if scale == SweepScale::Decade { 10.0 } else { 2.0 };
    let ratio = real::pow(base, 1.0 / points as f64);
    // Tolerate rounding so that the last point is not lost.
    let count = (real::ln(stop / start) / real::ln(ratio) + 1e-6).floor() as i32;
    Ok((0..=count).map(|k| start * real::pow(base, k as f64 / points as f64)).collect())
}

