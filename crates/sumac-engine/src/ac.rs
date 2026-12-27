/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Small-signal analysis around an operating point.

use crate::equations::{Equations, Hold, Mode, Values, Way};
use crate::op::Laws;
use crate::open::Law;
use crate::solver::{counted, describe};
use crate::{Core, Error, Stats};
use sumac_circuit::SweepScale;
use sumac_device::{Limiting, Unknown};
use sumac_num::{math, real, C64};
use sumac_sparse::{Lu, Settings, Symbolic};
use std::f64::consts::TAU;
use std::sync::Arc;

/// What counts for less than this part of the rest is rounding.
const NOTHING: f64 = 1e-9;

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
        let mut s = SmallSignal::of_the_state(core, x, drive, laws);
        for stamp in &core.eq.sys.ac_stamps {
            let k = core.eq.position(stamp.row, stamp.col).expect("an element has the same matrix entries in every analysis");
            s.values.slopes.g[k] += stamp.g;
            s.values.slopes.c[k] += stamp.c;
        }
        s
    }

    /// The same without what counts for small signals only, such as the `ac=` of a resistor. These
    /// are the slopes that a DC sweep has.
    pub fn of_the_state(core: &mut Core, x: &[f64], drive: &[f64], laws: Option<&'a Laws>) -> SmallSignal<'a> {
        let eq = &core.eq;
        let mut values = eq.values();
        let mode = Mode { time: 0.0, charges: true, way: Way::Here, derivatives: true, sums: true, limiting: Limiting::Off, hold: Hold::None, gmin: core.opt.gmin };
        eq.eval(x, drive, mode, &mut values, &mut core.pool);
        let size = laws.map_or(&eq.pattern, |l| &l.pattern).nnz();
        SmallSignal { values, laws, omega: 0.0, a: vec![C64::ZERO; size], lu: None, common: Vec::new() }
    }

    /// `G` and `C`, on the pattern of the equations.
    pub fn slopes(&self) -> (&[f64], &[f64]) {
        (&self.values.slopes.g, &self.values.slopes.c)
    }

    /// Let this conductance hold a node.
    pub fn hold(&mut self, eq: &Equations, node: Unknown, by: f64) {
        self.values.slopes.g[eq.position(node, node).expect("every node has a diagonal entry")] += by;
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
        self.solve(eq, signal, x, stats);
        if let Some(law) = self.runs_away(x, |k| -signal(k), &[]) {
            return Err(Error::NoSteadyState(format!(
                "at 0 Hz the signal at {} is infinite, as nothing but capacitance or inductance limits it. Start the sweep \
                 above 0 Hz",
                describe(&eq.sys, law.row)
            )));
        }
        all_finite(eq, x)
    }

    /// The law that has no answer to a signal of zero frequency, if this is one: see
    /// [`Laws::runs_away`].
    fn runs_away(&self, x: &[C64], source: impl Fn(u32) -> C64, into: &[f64]) -> Option<&'a Law> {
        self.laws.filter(|_| self.omega == 0.0).and_then(|l| l.runs_away(&self.values, x, source, into))
    }

    /// Response at zero frequency to these contributions to the equations. They must not be those
    /// of a source that feeds a law. Returns the law that has no answer to them, if one has none.
    pub fn steady(&mut self, eq: &Equations, b: &[f64], x: &mut [C64], stats: &mut Stats) -> Result<Option<&'a Law>, Error> {
        debug_assert_eq!(self.omega, 0.0);
        x.iter_mut().zip(b).for_each(|(x, b)| *x = C64::from(-b));
        x[0] = C64::ZERO;
        self.solve(eq, |_| C64::ZERO, x, stats);
        if let Some(law) = self.runs_away(x, |_| C64::ZERO, b) {
            return Ok(Some(law));
        }
        all_finite(eq, x).map(|()| None)
    }

    /// `x` comes with the right-hand side of the circuit's equations and leaves with the solution.
    fn solve(&mut self, eq: &Equations, signal: impl Fn(u32) -> C64, x: &mut [C64], stats: &mut Stats) {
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
    }

    /// Influence of each equation on a sum of unknowns, laws in place of some of them.
    pub fn reached_by(&mut self, sum: &[(Unknown, f64)], y: &mut [C64], stats: &mut Stats) {
        y.fill(C64::ZERO);
        sum.iter().for_each(|&(u, w)| y[u as usize] += C64::from(w));
        y[0] = C64::ZERO;
        self.solve_transposed(&mut y[1..], stats);
    }

    /// A law that counts in `y`, as [`SmallSignal::reached_by`] leaves it: what it says about is a
    /// level that no direct current sets.
    pub fn level_counts(&self, eq: &Equations, y: &[C64]) -> Option<&'a Law> {
        let laws = self.laws?;
        let pattern = &laws.pattern;
        let mut largest = vec![0.0; eq.len()];
        for (k, &row) in pattern.row_idx().iter().enumerate() {
            let most: &mut f64 = &mut largest[row as usize + 1];
            *most = math::max(*most, self.a[k].abs());
        }
        let influence = |u: usize| y[u].abs() * largest[u];
        let most = (1..eq.len()).map(influence).fold(0.0, f64::max);
        laws.rows().find(|law| influence(law.row as usize) > NOTHING * most)
    }

    /// The larger of the currents that nodes on both sides of a voltage source, whose current is the
    /// unknown `i`, exchange with all else: the smaller sum of magnitudes of the two.
    pub fn others(&self, eq: &Equations, i: Unknown, x: &[C64]) -> f64 {
        let mut sums = vec![0.0; eq.len()];
        let mut ends = vec![false; eq.len()];
        for col in 1..eq.len() {
            for k in eq.pattern.col(col - 1) {
                let row = eq.pattern.row_idx()[k] as usize + 1;
                if col == i as usize {
                    ends[row] |= self.values.slopes.g[k] != 0.0;
                } else {
                    sums[row] += (self.values.slopes.g[k] * x[col].re).abs();
                }
            }
        }
        (1..eq.len()).filter(|&u| ends[u]).map(|u| sums[u]).fold(f64::INFINITY, f64::min)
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

