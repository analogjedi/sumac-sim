/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The operating point: the state the circuit settles into with constant
//! sources.

use crate::equations::{Equations, Hold, Mode, Values};
use crate::solver::{describe, explain, Solver};
use crate::{Core, Error};
use sumac_circuit::Options;
use sumac_device::{Limiting, Unknown, UnknownKind};

/// Conductance that holds a node at a given voltage.
const HOLD: f64 = 1e10;

/// A DC problem, possibly made easier than the real one.
#[derive(Clone, Copy)]
struct Problem<'a> {
    drive: &'a [f64],
    /// Factor on all independent sources.
    scale: f64,
    /// Extra conductance from every node to `anchor`, or to ground.
    shunt: f64,
    anchor: Option<&'a [f64]>,
    hold: &'a [(Unknown, f64)],
}

/// Reusable work space for DC solutions.
pub(crate) struct Dc {
    pub values: Values,
    pub solver: Solver,
    residual: Vec<f64>,
    dx: Vec<f64>,
    scaled: Vec<f64>,
}

impl Dc {
    pub fn new(eq: &Equations) -> Dc {
        let zero = || vec![0.0; eq.len()];
        Dc {
            values: eq.values(),
            solver: Solver::new(&eq.pattern),
            residual: zero(),
            dx: zero(),
            scaled: zero(),
        }
    }

    /// Find the operating point. `x` is the starting guess and receives the
    /// solution. With `warm`, `x` is the solution of a similar problem.
    ///
    /// `guess` holds nodes near a voltage at first only; `hold` keeps them there.
    pub fn solve(
        &mut self,
        core: &mut Core,
        drive: &[f64],
        guess: &[(Unknown, f64)],
        hold: &[(Unknown, f64)],
        x: &mut Vec<f64>,
        warm: bool,
    ) -> Result<(), Error> {
        let real = Problem { drive, scale: 1.0, shunt: 0.0, anchor: None, hold };
        let start = x.clone();
        let mut first = None;
        let mut attempt = |r: Result<(), Error>, x: &mut Vec<f64>| match r {
            Ok(()) => true,
            Err(e) => {
                first.get_or_insert(e);
                x.copy_from_slice(&start);
                false
            }
        };

        if !guess.is_empty() {
            let both: Vec<_> = hold.iter().chain(guess).copied().collect();
            // Success is not required: this only improves the starting point.
            if self.newton(core, Problem { hold: &both, ..real }, x, !warm, core.opt.itl1).is_err() {
                x.copy_from_slice(&start);
            }
            let r = self.newton(core, real, x, false, core.opt.itl1);
            if attempt(r, x) {
                return Ok(());
            }
        }
        let r = self.newton(core, real, x, !warm, core.opt.itl1);
        if attempt(r, x) {
            return Ok(());
        }
        let r = self.step_shunt(core, real, x);
        if attempt(r, x) {
            return Ok(());
        }
        let r = self.pseudo_transient(core, real, x);
        if attempt(r, x) {
            return Ok(());
        }
        let r = self.step_sources(core, real, x);
        if attempt(r, x) {
            return Ok(());
        }
        // Not what went wrong before the request.
        core.cancel.check()?;
        Err(first.unwrap())
    }

    /// Start with every node tied to ground through a large conductance and
    /// remove it gradually.
    fn step_shunt(&mut self, core: &mut Core, real: Problem<'_>, x: &mut Vec<f64>) -> Result<(), Error> {
        let mut shunt = 1e-2;
        let mut factor = 0.1f64;
        x.fill(0.0);
        self.newton(core, Problem { shunt, ..real }, x, true, core.opt.itl1)?;
        let mut good = x.clone();
        let mut tries = 0;
        while shunt > 1e-13 {
            let next = shunt * factor;
            match self.newton(core, Problem { shunt: next, ..real }, x, false, core.opt.itl2) {
                Ok(()) => {
                    shunt = next;
                    good.copy_from_slice(x);
                    factor = (factor * factor.sqrt()).max(1e-3);
                }
                Err(e) => {
                    tries += 1;
                    if factor > 0.9 || tries > 60 {
                        return Err(e);
                    }
                    x.copy_from_slice(&good);
                    factor = factor.sqrt();
                }
            }
        }
        self.newton(core, real, x, false, core.opt.itl1)
    }

    /// Turn all sources up from zero.
    fn step_sources(&mut self, core: &mut Core, real: Problem<'_>, x: &mut Vec<f64>) -> Result<(), Error> {
        x.fill(0.0);
        self.newton(core, Problem { scale: 0.0, ..real }, x, true, core.opt.itl1)?;
        let (mut done, mut step) = (0.0f64, 0.01);
        let mut good = x.clone();
        while done < 1.0 {
            let next = (done + step).min(1.0);
            match self.newton(core, Problem { scale: next, ..real }, x, false, core.opt.itl2) {
                Ok(()) => {
                    done = next;
                    good.copy_from_slice(x);
                    step *= 2.0;
                }
                Err(e) => {
                    step *= 0.25;
                    if step < 1e-7 {
                        return Err(e);
                    }
                    x.copy_from_slice(&good);
                }
            }
        }
        Ok(())
    }

    /// Follow an artificial transient, as if every node had a capacitor, until
    /// nothing moves. This finds a stable state if there is one.
    fn pseudo_transient(&mut self, core: &mut Core, real: Problem<'_>, x: &mut Vec<f64>) -> Result<(), Error> {
        x.fill(0.0);
        let mut anchor = x.clone();
        let mut shunt = 1.0;
        let mut cold = true;
        for _ in 0..500 {
            let p = Problem { shunt, anchor: Some(&anchor), ..real };
            match self.newton(core, p, x, cold, core.opt.itl2) {
                Ok(()) => {
                    cold = false;
                    anchor.copy_from_slice(x);
                    shunt *= 0.3;
                    if shunt < 1e-12 {
                        return self.newton(core, real, x, false, core.opt.itl1);
                    }
                }
                Err(e) => {
                    x.copy_from_slice(&anchor);
                    shunt *= 8.0;
                    if shunt > 1e6 {
                        return Err(e);
                    }
                }
            }
        }
        Err(self.not_converged(&core.eq, &core.opt, x))
    }

    fn newton(
        &mut self,
        core: &mut Core,
        p: Problem<'_>,
        x: &mut [f64],
        cold: bool,
        max_iterations: usize,
    ) -> Result<(), Error> {
        let (eq, opt) = (&core.eq, &core.opt);
        for (s, d) in self.scaled.iter_mut().zip(p.drive) {
            *s = p.scale * d;
        }
        // Whether `x` is a solution but for a leftover that may be rounding.
        let mut doubtful = false;
        for k in 0..max_iterations {
            core.cancel.check()?;
            let limiting = match (k, cold) {
                (0, true) => Limiting::Start,
                (0, false) => Limiting::Adopt,
                _ => Limiting::On,
            };
            let mode = Mode { time: 0.0, charges: false, derivatives: true, sums: true, limiting, hold: Hold::None, gmin: opt.gmin };
            let flags = eq.eval(x, &self.scaled, mode, &mut self.values, &mut core.pool);
            core.stats.evaluations += 1;

            let r = &mut self.residual;
            r.copy_from_slice(&self.values.current);
            self.solver.a.copy_from_slice(&self.values.slopes.g);
            if p.shunt > 0.0 {
                for u in 1..eq.len() {
                    if eq.diagonal(u as Unknown).is_some() {
                        r[u] += p.shunt * (x[u] - p.anchor.map_or(0.0, |a| a[u]));
                    }
                }
                eq.add_shunt(p.shunt, &mut self.solver.a);
            }
            for &(u, v) in p.hold {
                r[u as usize] += HOLD * (x[u as usize] - v);
                self.solver.a[eq.diagonal(u).expect("only nodes can be held")] += HOLD;
            }

            let mut settled = !flags.limited;
            // Where the problem is only a stage on the way, the point just
            // evaluated is good enough to judge.
            let real = p.shunt == 0.0 && p.scale == 1.0;
            settled &= real || (k > 0 && self.balanced(eq, opt, p, x, true));
            if doubtful && settled && self.balanced(eq, opt, p, x, true) {
                return Ok(());
            }

            for (d, r) in self.dx.iter_mut().zip(&self.residual) {
                *d = -r;
            }
            self.dx[0] = 0.0;
            let solved = self.solver.factor(&eq.pattern).and_then(|()| self.solver.solve(&mut self.dx[1..], &mut core.stats));
            solved.map_err(|e| match explain(&eq.sys, |k| k + 1, e) {
                e @ Error::NotFinite { .. } => eq.invalid(&self.values, false).unwrap_or(e),
                e => e,
            })?;
            for u in 1..x.len() {
                let new = x[u] + self.dx[u];
                settled &= self.dx[u].abs() <= tolerance(eq, opt, u, x[u].abs().max(new.abs()));
                x[u] = new;
            }
            if !settled {
                doubtful = false;
                continue;
            }
            if !real {
                return Ok(());
            }
            // A small update is no proof. The solution counts if the devices,
            // evaluated once more at this very point, balance there.
            let mode = Mode { derivatives: false, limiting: Limiting::On, ..mode };
            let flags = eq.eval(x, &self.scaled, mode, &mut self.values, &mut core.pool);
            core.stats.checks += 1;
            self.residual.copy_from_slice(&self.values.current);
            if !flags.limited && self.balanced(eq, opt, p, x, false) {
                return Ok(());
            }
            doubtful = !flags.limited;
        }
        Err(self.not_converged(eq, opt, x))
    }

    /// Whether the currents at every node add up to nothing, compared with the
    /// largest of them. `fresh`: the derivatives were taken at `x`, too.
    fn balanced(&mut self, eq: &Equations, opt: &Options, p: Problem<'_>, x: &[f64], fresh: bool) -> bool {
        let held = |u: usize| p.hold.iter().any(|h| h.0 as usize == u);
        eq.balances(x, &self.scaled, &self.values, &self.residual, None, fresh, opt.reltol, held)
    }

    fn not_converged(&self, eq: &Equations, opt: &Options, x: &[f64]) -> Error {
        let mut worst: Vec<(f64, usize)> =
            (1..x.len()).map(|u| (self.dx[u].abs() / tolerance(eq, opt, u, x[u].abs()), u)).collect();
        worst.sort_by(|a, b| b.0.total_cmp(&a.0));
        let unknowns = worst.iter().take(4).map(|&(_, u)| describe(&eq.sys, u as Unknown)).collect();
        Error::NoConvergence { analysis: "operating point", unknowns }
    }
}

/// Largest change of unknown `u` that counts as converged.
pub(crate) fn tolerance(eq: &Equations, opt: &Options, u: usize, size: f64) -> f64 {
    let floor = match eq.sys.kind(u as Unknown) {
        UnknownKind::Voltage => opt.vntol,
        UnknownKind::Current => opt.abstol,
    };
    opt.reltol * size + floor
}
