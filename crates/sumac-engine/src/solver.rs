/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The linear equations behind each Newton update.

use crate::{Error, Stats};
use sumac_device::{System, Unknown, UnknownKind};
use sumac_sparse::{Accuracy, Error as LuError, Lu, Pattern, Refactored, Scalar, Settings, Symbolic};
use std::sync::Arc;

pub(crate) struct Solver {
    /// Matrix values; the caller fills them before [`Solver::factor`].
    pub a: Vec<f64>,
    /// How to choose pivots.
    pub settings: Settings,
    lu: Option<Lu<f64>>,
    signs: Signs,
    /// What they were at the last [`Solver::mark`], if anything had been factored.
    there: Option<Signs>,
}

/// The signs of all pivots.
///
/// A mode of the circuit that grows as `exp(s t)` makes `G + a C` singular at
/// `a = s`. While the steps are short, `a` lies above every such `s`. When a
/// step is so long that `a` falls below one, a pivot has gone through zero on the
/// way, and changed its sign. Counting the signs together, as the determinant
/// does, would miss two modes at once, such as two equal latches on one clock.
///
/// Pivots also change their signs for no such reason: when a part of the circuit
/// that comes first in the elimination would grow without the rest, its last
/// pivot goes through zero, but the next one, which divides by it, goes through
/// infinity at the same moment. See [`Reference`] for how to tell.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct Signs {
    /// Changes when pivots are chosen anew. Signs of different pivots cannot be
    /// compared one by one, only their product.
    order: u64,
    odd: bool,
    negative: Vec<u64>,
}

impl Signs {
    /// Whether both belong to the same choice of pivots.
    pub fn comparable(&self, other: &Signs) -> bool {
        self.order == other.order
    }
    /// Whether they tell of a mode that one step passes over and the other does not, as far as
    /// the signs alone can.
    pub fn differ(&self, other: &Signs) -> bool {
        if self.comparable(other) { self != other } else { self.determinant_is_negative() != other.determinant_is_negative() }
    }
    pub fn determinant_is_negative(&self) -> bool {
        (self.negative.iter().map(|b| b.count_ones()).sum::<u32>() % 2 == 1) ^ self.odd
    }
    /// Pivots that have different signs in the two.
    pub fn differences<'a>(&'a self, other: &'a Signs) -> impl Iterator<Item = usize> + 'a {
        let words = self.negative.iter().zip(&other.negative).enumerate();
        words.flat_map(|(k, (a, b))| (0..64).filter(move |i| (a ^ b) >> i & 1 == 1).map(move |i| 64 * k + i))
    }
}

/// Which signs go with steps short enough for every growing mode.
#[derive(Clone)]
pub(crate) struct Reference {
    pub short: Signs,
    /// Others that have been found to be harmless.
    pub also: Option<Signs>,
}

impl Solver {
    /// What is factored from here on may belong to a proposal that is replaced.
    pub fn mark(&mut self) {
        if let Some(lu) = &mut self.lu {
            lu.mark();
        }
        self.there = self.lu.is_some().then(|| self.signs.clone());
    }
    /// It does. Go back to the pivots of the last [`Solver::mark`]. Returns whether the factors are
    /// those of that time as well.
    pub fn recall(&mut self) -> bool {
        self.signs = self.there.clone().unwrap_or_default();
        if self.there.is_none() {
            self.lu = None;
        }
        self.lu.as_mut().is_some_and(Lu::recall)
    }
    pub fn new(pattern: &Pattern) -> Solver {
        Solver { a: vec![0.0; pattern.nnz()], settings: Settings::default(), lu: None, signs: Signs::default(), there: None }
    }

    pub fn factor(&mut self, pattern: &Pattern) -> Result<(), LuError> {
        let new_order = match &mut self.lu {
            Some(lu) => lu.refactor(&self.a)? == Refactored::Repivoted,
            None => {
                let size: Vec<f64> = self.a.iter().map(|v| v.abs()).collect();
                if let Some(k) = size.iter().position(|v| !v.is_finite()) {
                    let col = (0..).find(|&c| pattern.col(c).contains(&k)).unwrap() as u32;
                    return Err(LuError::NotFinite { row: pattern.row_idx()[k], col });
                }
                // The order of elimination is chosen once, with these values as
                // an example, and kept from then on.
                let symbolic = Symbolic::analyze(pattern, Some(&size), &self.settings)?;
                let mut lu = Lu::new(Arc::new(symbolic));
                lu.factor(&self.a)?;
                self.lu = Some(lu);
                true
            }
        };
        self.read_signs(new_order);
        Ok(())
    }

    fn read_signs(&mut self, new_order: bool) {
        let lu = self.lu.as_ref().unwrap();
        if new_order {
            self.signs.order += 1;
            self.signs.odd = lu.is_odd();
        }
        lu.negative_pivots(&mut self.signs.negative);
    }

    /// Entries of the factors found last.
    #[cfg(test)]
    pub fn entries(&self) -> usize {
        self.lu.as_ref().expect("nothing has been factored").stats().entries
    }

    /// Size of each pivot found last.
    pub fn pivot_sizes(&self) -> Vec<f64> {
        self.lu.as_ref().expect("nothing has been factored").inverse_pivots().map(|p| 1.0 / p.abs()).collect()
    }
    /// Signs of the pivots found last.
    pub fn signs(&self) -> &Signs {
        &self.signs
    }

    /// Solve `A x = b` in place for the matrix factored last. If the result does not
    /// satisfy the equations to rounding, whatever pivots are used, the matrix is as
    /// good as singular, and the error names the unknown whose equation is worst.
    pub fn solve(&mut self, b: &mut [f64], stats: &mut Stats) -> Result<(), LuError> {
        let lu = self.lu.as_mut().expect("nothing has been factored");
        let before = stats.renewed;
        let accuracy = counted(lu, stats, |lu| lu.solve(b));
        if stats.renewed != before {
            self.read_signs(true);
        }
        match accuracy {
            Accuracy::Good => Ok(()),
            Accuracy::Poor { row, error } if !error.is_nan() => Err(LuError::Singular { col: row }),
            _ => {
                let k = b.iter().position(|v| !v.is_finite()).unwrap_or(0) as u32;
                Err(LuError::NotFinite { row: k, col: k })
            }
        }
    }
}

impl Solver {
    /// Solve in place, and do not look at the result.
    pub fn solve_unchecked(&mut self, b: &mut [f64]) {
        self.lu.as_mut().expect("nothing has been factored").solve_unchecked(b);
    }

    /// Solve the transposed equations in place, as they are.
    pub fn solve_transposed(&mut self, b: &mut [f64], stats: &mut Stats) {
        counted(self.lu.as_mut().expect("nothing has been factored"), stats, |lu| lu.solve_transpose(b));
    }
}

/// Solve, and count what it took beyond a solve.
pub(crate) fn counted<T: Scalar>(lu: &mut Lu<T>, stats: &mut Stats, solve: impl FnOnce(&mut Lu<T>) -> Accuracy) -> Accuracy {
    let before = lu.corrections();
    let accuracy = solve(lu);
    let after = lu.corrections();
    stats.refined += after.refined - before.refined;
    stats.renewed += after.renewed - before.renewed;
    accuracy
}

/// Whether all of them are numbers. Written so that it takes many at a time.
pub(crate) fn finite(x: &[f64]) -> bool {
    // 0 times a number is 0, and 0 times anything else is none, which stays in a sum.
    let (eights, rest) = x.as_chunks::<8>();
    let mut sums = [0.0; 8];
    for eight in eights {
        for (sum, v) in sums.iter_mut().zip(eight) {
            *sum += 0.0 * v;
        }
    }
    sums == [0.0; 8] && rest.iter().all(|v| v.is_finite())
}

/// Say which unknowns are to blame. `unknown` maps a row or column to its
/// unknown.
pub(crate) fn explain(sys: &System, unknown: impl Fn(u32) -> Unknown, e: LuError) -> Error {
    let name = |k: &u32| describe(sys, unknown(*k));
    match e {
        LuError::StructurallySingular { cols, rows } => {
            let mut all: Vec<String> = cols.iter().chain(&rows).map(name).collect();
            all.sort();
            all.dedup();
            all.truncate(8);
            Error::Singular { unknowns: all }
        }
        LuError::Singular { col } => Error::Singular { unknowns: vec![name(&col)] },
        LuError::NotFinite { row, .. } => Error::NotFinite { unknown: name(&row), device: None },
    }
}

/// `v(out)` or `i(vdd)` style name of an unknown.
pub(crate) fn describe(sys: &System, u: Unknown) -> String {
    match sys.kind(u) {
        UnknownKind::Voltage => format!("v({})", sys.name(u)),
        UnknownKind::Current => format!("i({})", sys.name(u).trim_end_matches("#branch")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sumac_num::C64;

    type Stamps = [(u32, u32, f64)];

    /// The entries of the matrix come in the order of the pattern.
    fn assemble(n: usize, stamps: &Stamps) -> (Pattern, Vec<f64>) {
        let places: Vec<(u32, u32)> = stamps.iter().map(|&(row, col, _)| (row, col)).collect();
        let (pattern, at) = Pattern::from_entries(n, &places);
        let mut a = vec![0.0; pattern.nnz()];
        at.iter().zip(stamps).for_each(|(&k, s)| a[k as usize] += s.2);
        (pattern, a)
    }

    /// With one of its columns or rows as the right-hand side, every solution has one
    /// unknown of 1 and zeros elsewhere. The zeros can come out as rounding errors at
    /// first, which leaves an equation where they stand alone unsatisfied by all of its
    /// size. That happens to one of the columns and to one of the rows.
    const REFINE: &Stamps =
        &[(0, 0, 3.0), (0, 1, -1.0), (0, 2, 5.0), (1, 0, 3.0), (1, 1, 3.0), (1, 2, -6.0), (2, 0, 4.0), (2, 1, -1.0)];

    fn right_hand_side(k: u32, transpose: bool) -> [f64; 3] {
        let mut b = [0.0; 3];
        for &(i, j, v) in REFINE {
            let (row, col) = if transpose { (j, i) } else { (i, j) };
            if col == k {
                b[row as usize] = v;
            }
        }
        b
    }

    /// Two of the unknowns are too large to be represented, and one is their
    /// difference: no choice of pivots helps.
    const HOPELESS: &Stamps =
        &[(0, 0, 1e-300), (1, 0, -1e100), (2, 0, -1e100), (1, 1, 1.0), (3, 1, -1.0), (2, 2, 1.0), (3, 2, 1.0), (3, 3, 1.0)];

    #[test]
    fn a_refined_solution_is_counted() {
        let (pattern, a) = assemble(3, REFINE);
        let mut solver = Solver::new(&pattern);
        solver.a = a;
        solver.factor(&pattern).unwrap();
        let mut stats = Stats::default();
        for k in 0..3 {
            let mut x = right_hand_side(k, false);
            solver.solve(&mut x, &mut stats).unwrap();
            assert!((0..3).all(|i| (x[i as usize] - f64::from(i == k)).abs() < 1e-15), "{x:?}");
        }
        assert_eq!(stats, Stats { refined: 1, ..Stats::default() });
    }

    #[test]
    fn a_refused_solution_is_an_error_and_its_new_pivots_are_counted() {
        let (pattern, a) = assemble(4, HOPELESS);
        let mut solver = Solver::new(&pattern);
        solver.a = a;
        solver.factor(&pattern).unwrap();
        let order = solver.signs().clone();
        let mut stats = Stats::default();
        assert!(solver.solve(&mut [1.0; 4], &mut stats).is_err());
        assert!(stats.renewed > 0);
        assert!(!solver.signs().comparable(&order), "the signs are those of pivots that are gone");
    }

    /// The small-signal analyses count in the same way, for either form of the equations.
    #[test]
    fn complex_solutions_are_counted() {
        let (pattern, a) = assemble(3, REFINE);
        let sample: Vec<f64> = a.iter().map(|v| v.abs()).collect();
        let a: Vec<C64> = a.into_iter().map(C64::from).collect();
        for transpose in [false, true] {
            let mut lu = Lu::new(Arc::new(Symbolic::analyze(&pattern, Some(&sample), &Settings::default()).unwrap()));
            lu.factor(&a).unwrap();
            let mut stats = Stats::default();
            for k in 0..3 {
                let mut x = right_hand_side(k, transpose).map(C64::from);
                let accuracy = counted(&mut lu, &mut stats, |lu| if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) });
                assert_eq!(accuracy, Accuracy::Good, "transpose {transpose}, {k}");
            }
            assert_eq!(stats, Stats { refined: 1, ..Stats::default() }, "transpose {transpose}");
        }
    }
}
