/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the devices of a small circuit add to a solution, one number at a time.
//!
//! Devices of a kind are worked on in blocks, some of them at once, and to set up the loops over
//! blocks, instances and unknowns takes longer than all the numbers of one diode. A circuit of a few
//! devices has the places of these numbers in one list for each task. The numbers are the same to the
//! last bit, since each comes from the same operations in the same order.

use sumac_device::{System, Unknown};

/// Devices with so many entries in the matrix, all together, are few: 18 diodes with a series
/// resistance or 8 transistors. The lists take one number after the other and the blocks four or eight
/// at once. A comparator of more transistors than that took 14 % longer with the lists than with the
/// blocks, and converters of one to eight devices 3 to 10 % less.
const FEW: usize = 128;

/// Whether the circuit is one for these lists.
pub(crate) fn are_few(sys: &System) -> bool {
    sys.batches.iter().map(|b| b.topology()).map(|t| t.n_inst() * t.jacobian.len()).sum::<usize>() <= FEW
}

/// A place in one of several arrays, and the least length that array has to have.
fn note(place: usize, least: &mut usize) -> u32 {
    *least = (*least).max(place + 1);
    u32::try_from(place).expect("a small circuit has few numbers")
}

/// The product of capacitances and movements at the terminals of devices.
#[derive(Default)]
pub(crate) struct Moves {
    /// Which capacitance times the movement of which unknown goes where.
    terms: Vec<(u32, Unknown, u32)>,
    /// Least lengths of the arrays, as for [`Inside`].
    slopes: usize,
    unknowns: usize,
}

impl Moves {
    pub fn add(&mut self, slope: usize, unknown: Unknown, to: usize) {
        let slope = note(slope, &mut self.slopes);
        note(unknown as usize, &mut self.unknowns);
        self.terms.push((slope, unknown, to as u32));
    }
    pub fn find(&self, jc: &[f64], dx: &[f64], moved: &mut [f64]) {
        assert!(jc.len() >= self.slopes && dx.len() >= self.unknowns);
        moved.fill(0.0);
        for &(e, u, to) in &self.terms {
            // SAFETY: `add` has noted the largest place in each, and no array is shorter.
            moved[to as usize] += unsafe { jc.get_unchecked(e as usize) * dx.get_unchecked(u as usize) };
        }
    }
}

/// The elimination of one private unknown.
struct Step {
    unknown: Unknown,
    /// Where what is left of its equation is kept, and the inverse of its pivot.
    own: u32,
    inverse: u32,
    /// Ends of its terms in the list: those for equations outside the device, those for the private
    /// ones that are still to come, and those of its own row.
    outer: u32,
    inner: u32,
    row: u32,
}

/// The private unknowns of all devices, in the order of their elimination.
#[derive(Default)]
pub(crate) struct Inside {
    steps: Vec<Step>,
    /// Which factor belongs to which place: in `r` for equations outside, in `own` for private ones,
    /// and in the solution for those of the row.
    terms: Vec<(u32, u32)>,
    r: usize,
    own: usize,
    factors: usize,
    unknowns: usize,
}

impl Inside {
    /// The next one, with its lists of pairs of a factor and a place as [`Inside`] has them.
    pub fn add(
        &mut self,
        (unknown, own, inverse): (Unknown, usize, usize),
        outer: impl Iterator<Item = (usize, usize)>,
        inner: impl Iterator<Item = (usize, usize)>,
        row: impl Iterator<Item = (usize, usize)>,
    ) {
        note(unknown as usize, &mut self.unknowns);
        let (own, inverse) = (note(own, &mut self.own), note(inverse, &mut self.factors));
        let mut list = |terms: &mut dyn Iterator<Item = (usize, usize)>, least: &mut usize| {
            for (factor, place) in terms {
                self.terms.push((note(factor, &mut self.factors), note(place, least)));
            }
            self.terms.len() as u32
        };
        let outer = list(&mut { outer }, &mut self.r);
        let inner = list(&mut { inner }, &mut self.own);
        let row = list(&mut { row }, &mut self.unknowns);
        self.steps.push(Step { unknown, own, inverse, outer, inner, row });
    }

    /// What the private equations add to those outside goes to `r`, and what is left of them to `own`.
    pub fn forward(&self, full: &[f64], factors: &[f64], r: &mut [f64], own: &mut [f64]) {
        assert!(full.len() >= self.unknowns && factors.len() >= self.factors && r.len() >= self.r && own.len() >= self.own);
        r.fill(0.0);
        let mut next = 0;
        // SAFETY: `add` has noted the largest place in each array, and none is shorter. The ends of the
        // terms never fall, and the last is their number.
        unsafe {
            for s in &self.steps {
                *own.get_unchecked_mut(s.own as usize) = *full.get_unchecked(s.unknown as usize);
            }
            for s in &self.steps {
                let left = *own.get_unchecked(s.own as usize);
                for &(factor, to) in self.terms.get_unchecked(next..s.outer as usize) {
                    *r.get_unchecked_mut(to as usize) -= factors.get_unchecked(factor as usize) * left;
                }
                for &(factor, to) in self.terms.get_unchecked(s.outer as usize..s.inner as usize) {
                    *own.get_unchecked_mut(to as usize) -= factors.get_unchecked(factor as usize) * left;
                }
                next = s.row as usize;
            }
        }
    }

    /// The private unknowns from the others, which are in `full`.
    pub fn backward(&self, factors: &[f64], own: &[f64], full: &mut [f64]) {
        assert!(full.len() >= self.unknowns && factors.len() >= self.factors && own.len() >= self.own);
        // SAFETY: as in `forward`.
        unsafe {
            for s in self.steps.iter().rev() {
                let mut sum = *own.get_unchecked(s.own as usize);
                for &(factor, u) in self.terms.get_unchecked(s.inner as usize..s.row as usize) {
                    sum -= factors.get_unchecked(factor as usize) * full.get_unchecked(u as usize);
                }
                *full.get_unchecked_mut(s.unknown as usize) = factors.get_unchecked(s.inverse as usize) * sum;
            }
        }
    }
}
