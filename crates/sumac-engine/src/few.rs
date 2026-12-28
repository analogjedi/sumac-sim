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
/// at once. Nine circuits with more than that took 2 to 30 % more instructions with the lists than with
/// the blocks, and 36 converters and pumps with fewer 14 to 27 % less.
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

/// Which number, times the value of which unknown, goes to the sum of which row.
type Term = (f64, Unknown, u32);

/// What stores a charge or carries a current, for all sums over equations. What does neither, such as
/// the capacitance of a resistor, is in no list: a product with 0 changes no sum of finite numbers,
/// or only the sign of a sum that is zero. Most equations of a converter have two or three terms, and
/// one loop for all of them takes less than half of what it takes to set up one for each.
#[derive(Default)]
pub(crate) struct Flat {
    /// Linear elements, row by row.
    carry: Vec<Term>,
    store: Vec<Term>,
    /// The place of a capacitance of a device, the unknown that it is multiplied by, and the terminal.
    slopes: Vec<(u32, Unknown, u32)>,
    /// Terminals of devices with a current and with a charge, and their rows.
    flowing: Vec<(u32, u32)>,
    stored: Vec<(u32, u32)>,
    /// Least lengths of the arrays.
    rows: usize,
    terminals: usize,
    entries: usize,
}

impl Flat {
    pub fn linear(&mut self, row: usize, col: Unknown, g: f64, c: f64) {
        let row = note(row, &mut self.rows);
        note(col as usize, &mut self.rows);
        if g != 0.0 {
            self.carry.push((g, col, row));
        }
        if c != 0.0 {
            self.store.push((c, col, row));
        }
    }
    /// The rows have to come in ascending order, and what is in one in the order of its sum.
    pub fn terminal(&mut self, row: usize, place: usize, stores: bool) {
        let (row, place) = (note(row, &mut self.rows), note(place, &mut self.terminals));
        self.flowing.push((place, row));
        if stores {
            self.stored.push((place, row));
        }
    }
    pub fn slope(&mut self, slope: usize, unknown: Unknown, to: usize) {
        note(unknown as usize, &mut self.rows);
        self.slopes.push((note(slope, &mut self.entries), unknown, note(to, &mut self.terminals)));
    }
    #[inline(always)]
    fn add(terms: &[Term], x: &[f64], out: &mut [f64]) {
        for &(c, u, to) in terms {
            // SAFETY: the callers have compared the lengths with the largest places, which `note` has noted.
            unsafe { *out.get_unchecked_mut(to as usize) += c * x.get_unchecked(u as usize) };
        }
    }
    #[inline(always)]
    fn gather(places: &[(u32, u32)], from: &[f64], out: &mut [f64]) {
        for &(k, to) in places {
            // SAFETY: as in `add`.
            unsafe { *out.get_unchecked_mut(to as usize) += from.get_unchecked(k as usize) };
        }
    }
    /// The currents of all elements on top of what is in `out`.
    pub fn currents(&self, x: &[f64], f: &[f64], out: &mut [f64]) {
        assert!(x.len() >= self.rows && out.len() >= self.rows && f.len() >= self.terminals);
        Flat::add(&self.carry, x, out);
        Flat::gather(&self.flowing, f, out);
    }
    /// The charges.
    pub fn charges(&self, x: &[f64], q: &[f64], out: &mut [f64]) {
        assert!(x.len() >= self.rows && out.len() >= self.rows && q.len() >= self.terminals);
        out.fill(0.0);
        Flat::add(&self.store, x, out);
        Flat::gather(&self.stored, q, out);
    }
    /// The same from the first to the second of each pair.
    pub fn charges_since(&self, x: (&[f64], &[f64]), q: (&[f64], &[f64]), out: &mut [f64]) {
        let enough = |(now, before): (&[f64], &[f64]), least: usize| now.len() >= least && before.len() >= least;
        assert!(enough(x, self.rows) && enough(q, self.terminals) && out.len() >= self.rows);
        out.fill(0.0);
        // SAFETY: as in `add`.
        unsafe {
            for &(c, u, to) in &self.store {
                *out.get_unchecked_mut(to as usize) += c * (x.0.get_unchecked(u as usize) - x.1.get_unchecked(u as usize));
            }
            for &(k, to) in &self.stored {
                *out.get_unchecked_mut(to as usize) += q.0.get_unchecked(k as usize) - q.1.get_unchecked(k as usize);
            }
        }
    }
    /// The product of capacitances and movements on top of what is in `out`. `moved` gets the part of
    /// each terminal.
    pub fn moved(&self, jc: &[f64], dx: &[f64], moved: &mut [f64], out: &mut [f64]) {
        assert!(jc.len() >= self.entries && dx.len() >= self.rows && moved.len() >= self.terminals && out.len() >= self.rows);
        Flat::add(&self.store, dx, out);
        for &(k, _) in &self.stored {
            // SAFETY: as in `add`.
            unsafe { *moved.get_unchecked_mut(k as usize) = 0.0 };
        }
        for &(e, u, to) in &self.slopes {
            // SAFETY: as in `add`.
            unsafe { *moved.get_unchecked_mut(to as usize) += jc.get_unchecked(e as usize) * dx.get_unchecked(u as usize) };
        }
        Flat::gather(&self.stored, moved, out);
    }
}

/// The elimination of one private unknown.
struct Step {
    unknown: Unknown,
    /// Where what is left of its equation is kept, and its pivot in the local matrices.
    own: u32,
    pivot: u32,
    /// Ends of its terms in the list: those for equations outside the device, those for the private
    /// ones that are still to come, and those of its own row.
    outer: u32,
    inner: u32,
    row: u32,
}

/// The local matrices of all devices, with the private unknowns eliminated in the order of the steps.
///
/// Each number has its place in one array. The factors take the places of the entries that they come
/// from, and one over a pivot that of the pivot.
#[derive(Default)]
pub(crate) struct Inside {
    /// From which place in the Jacobian each entry comes: those that store a charge, and the others.
    storing: Vec<(u32, u32)>,
    others: Vec<(u32, u32)>,
    /// Places that are filled in by the elimination.
    fill: Vec<u32>,
    steps: Vec<Step>,
    /// Which factor belongs to which place: in `r` for equations outside, in `own` for private ones,
    /// and in the solution for those of the row.
    terms: Vec<(u32, u32)>,
    /// The places that change in the elimination, and how many the terms ask for.
    targets: Vec<u32>,
    changes: usize,
    /// What is left between the unknowns outside, and where it goes in the matrix.
    left: Vec<(u32, u32)>,
    jacobian: usize,
    r: usize,
    own: usize,
    places: usize,
    unknowns: usize,
    slots: usize,
}

impl Inside {
    /// Room for the matrix of one more device. Returns its first place.
    pub fn room(&mut self, size: usize) -> usize {
        self.places += size;
        self.places - size
    }
    pub fn entry(&mut self, from: usize, to: usize, stores: bool) {
        let pair = (note(from, &mut self.jacobian), note(to, &mut self.places));
        if stores { &mut self.storing } else { &mut self.others }.push(pair);
    }
    pub fn filled(&mut self, at: usize) {
        self.fill.push(note(at, &mut self.places));
    }
    /// In the order of the sums.
    pub fn left(&mut self, from: usize, slot: usize) {
        let pair = (note(from, &mut self.places), note(slot, &mut self.slots));
        self.left.push(pair);
    }
    /// The next unknown to eliminate, with its lists of pairs of a factor and a place as [`Inside`] has
    /// them. `targets` change by the products of the factors below, `outer` and `inner`, and of those of
    /// the row, which vary fastest.
    pub fn add(
        &mut self,
        (unknown, own, pivot): (Unknown, usize, usize),
        outer: impl Iterator<Item = (usize, usize)>,
        inner: impl Iterator<Item = (usize, usize)>,
        row: impl Iterator<Item = (usize, usize)>,
        targets: impl Iterator<Item = usize>,
    ) {
        note(unknown as usize, &mut self.unknowns);
        let (own, pivot) = (note(own, &mut self.own), note(pivot, &mut self.places));
        let mut list = |terms: &mut dyn Iterator<Item = (usize, usize)>, least: &mut usize| {
            for (factor, place) in terms {
                self.terms.push((note(factor, &mut self.places), note(place, least)));
            }
            self.terms.len() as u32
        };
        let outer = list(&mut { outer }, &mut self.r);
        let inner = list(&mut { inner }, &mut self.own);
        let row = list(&mut { row }, &mut self.unknowns);
        self.targets.extend(targets.map(|t| note(t, &mut self.places)));
        // Each factor below changes one place for each of the row.
        let below = inner - self.steps.last().map_or(0, |s| s.row);
        self.changes += (below * (row - inner)) as usize;
        assert!(self.targets.len() == self.changes);
        self.steps.push(Step { unknown, own, pivot, outer, inner, row });
    }
    /// So many places.
    pub fn places(&self) -> usize {
        self.places
    }

    /// Form the local matrices `j + alpha jc` in `m`, eliminate, and add what is left to `a`. Returns
    /// false if there is no pivot.
    pub fn eliminate(&self, j: &[f64], jc: &[f64], alpha: f64, m: &mut [f64], a: &mut [f64]) -> bool {
        assert!(j.len() >= self.jacobian && jc.len() >= self.jacobian && m.len() >= self.places && a.len() >= self.slots);
        let mut good = true;
        // SAFETY: `note` has noted the largest place in each array, and none is shorter. The ends of the
        // terms never fall, and the last is their number. `add` has counted that there is a target for
        // each pair of a factor below and one of the row.
        unsafe {
            for &(from, to) in &self.storing {
                *m.get_unchecked_mut(to as usize) = j.get_unchecked(from as usize) + alpha * jc.get_unchecked(from as usize);
            }
            for &(from, to) in &self.others {
                *m.get_unchecked_mut(to as usize) = *j.get_unchecked(from as usize);
            }
            for &at in &self.fill {
                *m.get_unchecked_mut(at as usize) = 0.0;
            }
            let (mut first, mut target) = (0, 0);
            for s in &self.steps {
                let inverse = 1.0 / m.get_unchecked(s.pivot as usize);
                good &= inverse.is_finite();
                *m.get_unchecked_mut(s.pivot as usize) = inverse;
                let row = self.terms.get_unchecked(s.inner as usize..s.row as usize);
                for &(at, _) in self.terms.get_unchecked(first..s.inner as usize) {
                    let factor = m.get_unchecked(at as usize) * inverse;
                    *m.get_unchecked_mut(at as usize) = factor;
                    for &(up, _) in row {
                        let up = *m.get_unchecked(up as usize);
                        *m.get_unchecked_mut(*self.targets.get_unchecked(target) as usize) -= factor * up;
                        target += 1;
                    }
                }
                first = s.row as usize;
            }
            for &(from, to) in &self.left {
                *a.get_unchecked_mut(to as usize) += m.get_unchecked(from as usize);
            }
        }
        good
    }

    /// What the private equations add to those outside is added to `r`, and what is left of them goes to
    /// `own`.
    pub fn forward(&self, full: &[f64], m: &[f64], r: &mut [f64], own: &mut [f64]) {
        assert!(full.len() >= self.unknowns && m.len() >= self.places && r.len() >= self.r && own.len() >= self.own);
        let mut next = 0;
        // SAFETY: as in `eliminate`.
        unsafe {
            for s in &self.steps {
                *own.get_unchecked_mut(s.own as usize) = *full.get_unchecked(s.unknown as usize);
            }
            for s in &self.steps {
                let left = *own.get_unchecked(s.own as usize);
                for &(factor, to) in self.terms.get_unchecked(next..s.outer as usize) {
                    *r.get_unchecked_mut(to as usize) -= m.get_unchecked(factor as usize) * left;
                }
                for &(factor, to) in self.terms.get_unchecked(s.outer as usize..s.inner as usize) {
                    *own.get_unchecked_mut(to as usize) -= m.get_unchecked(factor as usize) * left;
                }
                next = s.row as usize;
            }
        }
    }

    /// The private unknowns from the others, which are in `full`.
    pub fn backward(&self, m: &[f64], own: &[f64], full: &mut [f64]) {
        assert!(full.len() >= self.unknowns && m.len() >= self.places && own.len() >= self.own);
        // SAFETY: as in `eliminate`.
        unsafe {
            for s in self.steps.iter().rev() {
                let mut sum = *own.get_unchecked(s.own as usize);
                for &(factor, u) in self.terms.get_unchecked(s.inner as usize..s.row as usize) {
                    sum -= m.get_unchecked(factor as usize) * full.get_unchecked(u as usize);
                }
                *full.get_unchecked_mut(s.unknown as usize) = m.get_unchecked(s.pivot as usize) * sum;
            }
        }
    }
}
