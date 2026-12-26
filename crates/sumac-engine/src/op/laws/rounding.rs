/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Who bears what rounding leaves over.
//!
//! The equations of an island add up to what comes in from outside, whatever its voltages
//! are. That is why one of them can be left out for a law: it follows from the others. But
//! it follows with all that rounding has left over in them, and that is most where strong
//! conductances meet: 1e-10 A at a contact of 1 mOhm at 400 V. If the equation left out is
//! that of a node behind a diode or 1 TOhm, this current moves the node by volts.
//!
//! So laws take the place of the equations where the largest conductances meet. What the
//! netlist tells about them decides at first. Where devices turn out to conduct much more
//! than that, the laws are placed again.
//!
//! A law of several islands leaves out one equation all the same, and rounding may do more
//! in another island. So the equation in which it does most bears the whole rest. Then the
//! one that was left out holds like all others, and is checked like them.

use super::{Balance, Dc, Laws, Total, ROUNDING};
use crate::equations::{Equations, Values};
use crate::op::new_solver;
use crate::open::Law;
use crate::solver::describe;
use crate::{Core, Error};
use sumac_device::{Unknown, UnknownKind};
use sumac_num::C64;

/// The equation that bears the rest stays the same until rounding does so many times more in
/// another one. With each change currents change that have nothing to do with it.
const CLEARLY: f64 = 8.0;

/// Where everything has been evaluated.
#[derive(Clone, Copy)]
pub(crate) struct Point<'a> {
    pub eq: &'a Equations,
    /// What independent sources add to each equation.
    pub drive: &'a [f64],
    pub x: &'a [f64],
    pub v: &'a Values,
    /// Whether the circuit rests there, as far as is known: then nothing comes into any
    /// region, and all that is left over is rounding.
    pub rests: bool,
}

impl Point<'_> {
    fn rounding(&self, u: Unknown, fresh: bool) -> f64 {
        self.eq.rounding(u as usize, self.x, self.drive, self.v, None, fresh)
    }
    fn left(&self, u: Unknown) -> f64 {
        self.v.current[u as usize]
    }
}

impl Balance {
    /// What comes into the regions from outside.
    fn comes_in(&self, at: Point<'_>) -> Total {
        let mut total = Total::default();
        if !at.rests {
            self.members.iter().for_each(|&(u, w)| total.add(w * at.drive[u as usize]));
            self.add_flows(at.x, at.v, &mut total);
        }
        total
    }

    /// What errors of the unknowns outside do to that, if they do not matter to these. A
    /// current source that a current controls passes on 1 pA times its gain.
    fn unnoticed(&self, at: Point<'_>) -> f64 {
        let linear = self.linear.iter().map(|&(u, _, g, _)| g.abs() * at.eq.least[u as usize]);
        let slopes = self.flows.iter().flat_map(|i| i.slopes.iter().map(move |s| (i.weight * at.v.slopes.j[s.1], s.2)));
        linear.chain(slopes.map(|(g, u)| g.abs() * at.eq.least[u as usize])).sum()
    }

    /// Whether there is anything to tell about the equation that the law replaces. The
    /// structure of a circuit tells what comes in. Where the matrix alone shows a law, one
    /// has to know that nothing does. And if the region has no other equation, all that is
    /// left over there comes in.
    fn follows_others(&self, rests: bool) -> bool {
        rests || self.members.len() > 1 && !self.law.by_matrix()
    }

    /// The equation, with its weight, in which rounding does most, by `size`. One that
    /// another law replaces cannot bear anything.
    fn strongest(&self, usual: Unknown, replaced: &[bool], size: impl Fn(Unknown) -> f64) -> Option<(Unknown, f64)> {
        let mut best = self.members.iter().find(|m| m.0 == usual).map(|&(u, w)| (CLEARLY * w.abs() * size(u), u, w));
        for &(u, w) in self.members.iter().filter(|m| m.0 == self.row || !replaced[m.0 as usize]) {
            let size = w.abs() * size(u);
            if best.is_none_or(|b| size > b.0) {
                best = Some((size, u, w));
            }
        }
        best.map(|b| (b.1, b.2))
    }
}

impl Laws {
    /// Let one equation of each region bear what rounding leaves over in all of them.
    /// `bearers` remembers which.
    pub fn load(&self, broken: &[bool], bearers: &mut Vec<Unknown>, at: Point<'_>, residual: &mut [f64]) {
        bearers.resize(self.all.len(), 0);
        let laws = self.all.iter().zip(bearers).zip(broken);
        for ((b, bearer), _) in laws.filter(|((b, _), broken)| !**broken && b.follows_others(at.rests)) {
            let Some((strongest, weight)) = b.strongest(*bearer, &self.replaced, |u| at.rounding(u, true)) else { continue };
            *bearer = strongest;
            let mut rest = Total::default();
            b.members.iter().for_each(|&(u, w)| rest.add(w * at.left(u)));
            rest.add(-b.comes_in(at).value());
            if rest.value().is_finite() {
                residual[strongest as usize] -= rest.value() / weight;
            }
        }
    }

    /// Whether this equation bears the rest of some region.
    pub fn bears(&self, rests: bool, broken: &[bool], bearers: &[Unknown], u: usize) -> bool {
        let mut laws = self.all.iter().zip(bearers).zip(broken);
        laws.any(|((b, &bearer), broken)| bearer as usize == u && !broken && b.follows_others(rests))
    }

    /// Take out of `residual` what follows from the other equations: what laws replace, and what
    /// bears the rest of a region.
    pub fn leave_out(&self, broken: &[bool], bearers: &[Unknown], residual: &mut [f64]) {
        for ((b, &bearer), _) in self.all.iter().zip(bearers).zip(broken).filter(|(_, broken)| !**broken) {
            residual[b.row as usize] = 0.0;
            if b.follows_others(false) {
                residual[bearer as usize] = 0.0;
            }
        }
    }

    /// Whether the equations hold that laws replace, but for what comes into their regions
    /// from outside, and those that bear the rest of the others, but for that. `fresh` is
    /// that of [`Equations::balances`].
    pub fn others_hold(&self, broken: &[bool], bearers: &[Unknown], at: Point<'_>, fresh: bool, reltol: f64) -> bool {
        let holds = |u: Unknown, left: f64, rounding: &dyn Fn() -> f64| {
            let largest = at.eq.largest_current(u as usize, at.x, at.drive, at.v);
            let most = reltol * largest + at.eq.least_current[u as usize];
            left.abs() <= most || left.abs() <= most + rounding()
        };
        let laws = self.all.iter().zip(bearers).zip(broken);
        laws.filter(|((b, _), broken)| !**broken && b.follows_others(at.rests)).all(|((b, &bearer), _)| {
            let weight = |u: Unknown| b.members.iter().find(|m| m.0 == u).map(|m| m.1);
            let comes_in = b.comes_in(at);
            let off = if at.rests { b.unnoticed(at) } else { comes_in.rounding() };
            let of_all = |w: f64| (b.members.iter().map(|&(u, w)| w.abs() * at.rounding(u, fresh)).sum::<f64>() + off) / w.abs();
            let replaced = weight(b.row).is_none_or(|w| {
                // What other laws leave over in the same region stays in the equations that
                // they replace, and is missing here.
                let elsewhere = b.members.iter().filter(|m| !at.rests && m.0 != b.row && self.replaced[m.0 as usize]);
                let elsewhere: f64 = elsewhere.map(|&(u, w)| w * at.left(u)).sum();
                let left = at.left(b.row) - (comes_in.value() - elsewhere) / w;
                holds(b.row, left, &|| if bearer == b.row { of_all(w) } else { at.rounding(b.row, fresh) + off / w.abs() })
            });
            let bears = || weight(bearer).is_none_or(|w| holds(bearer, at.left(bearer), &|| of_all(w)));
            replaced && (bearer == b.row || bears())
        })
    }

    /// What to take from the solution `x` for small signals: solved for, this is a small
    /// correction, after which the equations that laws replace hold, too. Nothing if they
    /// do so already, but for the rounding of their own sums. `plain` is the right-hand side
    /// of the circuit's equations, and `b` that with laws.
    pub fn small_rest(&self, eq: &Equations, v: &Values, omega: f64, plain: &[C64], b: &[C64], x: &[C64]) -> Option<Vec<C64>> {
        let mut rest: Vec<C64> = plain.iter().map(|&b| C64::ZERO - b).collect();
        let mut sizes: Vec<f64> = plain.iter().map(|&b| magnitude(b)).collect();
        for c in 0..eq.pattern.n() {
            for k in eq.pattern.col(c) {
                let row = eq.pattern.row_idx()[k] as usize + 1;
                let part = C64::new(v.slopes.g[k], omega * v.slopes.c[k]) * x[c + 1];
                rest[row] = rest[row] + part;
                sizes[row] += magnitude(part);
            }
        }
        rest[0] = C64::ZERO;
        let holds = |b: &Balance| magnitude(rest[b.row as usize]) <= ROUNDING * sizes[b.row as usize];
        if self.all.iter().filter(|b| b.speaks_at(omega) && b.follows_others(false)).all(holds) {
            return None;
        }
        let (mut replaced, mut borne) = (Vec::new(), Vec::new());
        for l in self.all.iter().filter(|b| b.speaks_at(omega)) {
            let mut of_law = C64::ZERO - b[l.row as usize];
            l.small_entries(v, omega, |_, u, value| of_law = of_law + value * x[u as usize]);
            replaced.push((l.row as usize, of_law));
            if let Some((strongest, weight)) = l.strongest(0, &self.replaced, |u| sizes[u as usize]).filter(|_| l.follows_others(false)) {
                // At zero frequency the law is about charge, and nothing comes in.
                let comes_in = if omega == 0.0 { C64::ZERO } else { of_law };
                let all = l.members.iter().fold(C64::ZERO - comes_in, |sum, &(u, w)| sum + rest[u as usize] * w);
                borne.push((strongest as usize, all * (1.0 / weight)));
            }
        }
        borne.into_iter().for_each(|(row, all)| rest[row] = rest[row] - all);
        replaced.into_iter().for_each(|(row, of_law)| rest[row] = of_law);
        Some(rest)
    }
}

/// The size of a complex number, up to a factor of 1.4.
fn magnitude(z: C64) -> f64 {
    z.re.abs() + z.im.abs()
}

impl Dc {
    /// Whether some law replaces a weak equation, as devices conduct much more than what the
    /// netlist tells in numbers. That may have spoiled what was `found`. If so, returns the
    /// sum of the conductances at each node, with which the laws are to be placed again.
    pub fn misplaced(&self, eq: &Equations, found: &Result<(), Error>) -> Option<Vec<f64>> {
        let laws = self.laws.as_ref()?;
        if !matches!(found, Ok(()) | Err(Error::NoConvergence { .. })) {
            return None;
        }
        let mut sums = vec![0.0; eq.len()];
        for c in (0..eq.pattern.n()).filter(|&c| eq.sys.kind(c as Unknown + 1) == UnknownKind::Voltage) {
            eq.pattern.col(c).for_each(|k| sums[eq.pattern.row_idx()[k] as usize + 1] += self.values.slopes.g[k].abs());
        }
        let weak = |b: &Balance| b.law.regions.iter().any(|(r, _)| r.rows[0].0 == b.row && r.starts_weakly(&sums));
        laws.all.iter().any(weak).then_some(sums)
    }

    /// Go on with the same laws in other places. What the devices remember stays.
    pub fn place(&mut self, eq: &Equations, laws: Vec<Law>) {
        self.laws = Laws::new(eq, laws);
        self.bearers.clear();
        self.solver = new_solver(eq, &self.laws);
    }

    /// Make sure that all equations hold in `x`, where nothing is said to be left over in any
    /// law: those that laws replace, too. What is left over at a node beside 1e12 A may have
    /// been taken for rounding, and then it is an error. The equations have been evaluated
    /// at `x`.
    pub(super) fn rests(&mut self, core: &mut Core, drive: &[f64], x: &mut [f64]) -> Result<(), Error> {
        for round in 0..4 {
            if self.all_hold(core, drive, x) {
                return Ok(());
            }
            if round < 3 {
                self.linearise(core, drive, x, true)?;
                // All that is wrong may be rounding, of which nobody can ask that it be
                // solved for to the last digit. What comes out is looked at.
                self.dx.iter_mut().zip(&self.residual).for_each(|(d, r)| *d = -r);
                self.dx[0] = 0.0;
                self.solver.solve_unchecked(&mut self.dx[1..]);
                x.iter_mut().zip(&self.dx).for_each(|(x, d)| *x += d);
                self.linearise(core, drive, x, true)?;
            }
        }
        let (eq, v) = (&core.eq, &self.values);
        let excess = |u: usize| v.current[u].abs() / (eq.rounding(u, x, drive, v, None, true) + eq.least_current[u]);
        let mut worst: Vec<(f64, usize)> = (1..eq.len()).map(|u| (excess(u), u)).collect();
        worst.sort_by(|a, b| b.0.total_cmp(&a.0));
        let worst = worst.iter().enumerate().take_while(|(k, w)| *k == 0 || *k < 4 && w.0 > 1.0);
        let unknowns = worst.map(|(_, w)| describe(&eq.sys, w.1 as Unknown)).collect();
        Err(Error::NoConvergence { analysis: "operating point", unknowns })
    }

    /// Whether all equations hold at `x`, where they have been evaluated.
    fn all_hold(&self, core: &Core, drive: &[f64], x: &[f64]) -> bool {
        let (eq, laws, v, tol) = (&core.eq, self.laws.as_ref().expect("asked only of laws"), &self.values, core.opt.reltol);
        let (broken, at) = (vec![false; laws.all.len()], Point { eq, drive, x, v, rests: true });
        let excepted = |u: usize| {
            let held = self.held.iter().any(|h| h.0 as usize == u);
            held || laws.replaced[u] || laws.bears(true, &broken, &self.bearers, u)
        };
        laws.others_hold(&broken, &self.bearers, at, true, tol)
            && eq.balances(x, drive, v, &v.current, None, true, tol, excepted)
    }
}
