/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Small-signal analysis around an operating point.

use crate::equations::{Equations, Hold, Mode, Values};
use crate::solver::{counted, describe};
use crate::{Core, Error, Stats};
use sumac_circuit::SweepScale;
use sumac_device::Limiting;
use sumac_num::C64;
use sumac_sparse::{Lu, Settings, Symbolic};
use std::f64::consts::TAU;
use std::sync::Arc;

/// The circuit linearised at one operating point.
pub(crate) struct SmallSignal {
    values: Values,
    a: Vec<C64>,
    lu: Option<Lu<C64>>,
}

impl SmallSignal {
    pub fn new(core: &mut Core, x: &[f64], drive: &[f64]) -> SmallSignal {
        let eq = &core.eq;
        let mut values = eq.values();
        let mode = Mode { time: 0.0, charges: true, derivatives: true, sums: true, limiting: Limiting::Off, hold: Hold::None, gmin: core.opt.gmin };
        eq.eval(x, drive, mode, &mut values, &mut core.pool);
        for s in &eq.sys.ac_stamps {
            let k = eq.position(s.row, s.col).expect("an element has the same matrix entries in every analysis");
            values.slopes.g[k] += s.g;
            values.slopes.c[k] += s.c;
        }
        SmallSignal { values, a: vec![C64::ZERO; eq.pattern.nnz()], lu: None }
    }

    /// Prepare for solving at frequency `f` in hertz.
    pub fn set_frequency(&mut self, eq: &Equations, f: f64) -> Result<(), Error> {
        for ((a, &g), &c) in self.a.iter_mut().zip(&self.values.slopes.g).zip(&self.values.slopes.c) {
            *a = C64::new(g, TAU * f * c);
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
                let sym = Symbolic::analyze(&eq.pattern, Some(&sample), &Settings::default()).map_err(singular)?;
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
        counted(self.lu.as_mut().expect("frequency not set"), stats, |lu| lu.solve(&mut x[1..]));
        all_finite(eq, x)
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
    let ratio = base.powf(1.0 / points as f64);
    // Tolerate rounding so that the last point is not lost.
    let count = ((stop / start).ln() / ratio.ln() + 1e-6).floor() as i32;
    Ok((0..=count).map(|k| start * base.powf(k as f64 / points as f64)).collect())
}

