/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Substitution for small matrices.
//!
//! The kernels switch from one loop to another as rarely as they can, but in a matrix of ten rows
//! nearly every pivot has a loop to itself, and to get into and out of it takes several times as long
//! as the two or three products there. So a small plan of single pivots also has its substitution as
//! two lists. They hold the operations of [`Plan::solve`] in their order, so the bits are the same.

use super::Plan;
use crate::{make_room, Scalar};

/// Largest matrix with such lists. Converters of about ten unknowns need 2 to 5 % fewer instructions
/// in all. In large matrices nearly all work is in pivots that are solved together, and the lists
/// would only take memory.
const MOST_ROWS: usize = 64;
/// The kernels add up longer rows and columns in parts, in another order.
const LONGEST: u32 = 8;

/// `x[to] -= v[value] * x[from]`.
#[derive(Clone, Copy, Debug)]
struct Term {
    value: u32,
    to: u32,
    from: u32,
}

/// A row of U: its entries end here in the list of [`Short::upper`].
#[derive(Clone, Copy, Debug)]
struct Row {
    place: u32,
    end: u32,
}

#[derive(Clone, Default)]
pub(super) struct Short {
    /// Ends of what belongs to each stage, in the order in which they are solved: in `lower` and in `rows`.
    stages: Vec<(u32, u32)>,
    /// The coupling entries of a stage and then its part of L.
    lower: Vec<Term>,
    rows: Vec<Row>,
    /// Value and unknown of each entry of U.
    upper: Vec<(u32, u32)>,
    ready: bool,
}

impl Short {
    /// Make the lists for a plan that has been checked, or none if it is not one for them.
    pub(super) fn build(&mut self, plan: &Plan) {
        self.ready = false;
        if plan.order.row.len() > MOST_ROWS {
            return;
        }
        // Together the lists have an element for every entry outside the diagonal. New pivots change
        // the share of each, and whether there are lists at all. So each has room for all, and asks
        // for more only if the factors grow.
        let entries = plan.l_slot.len() + plan.u_slot.len() + plan.coupled_cols.len();
        make_room(&mut self.lower, entries);
        make_room(&mut self.upper, entries);
        make_room(&mut self.rows, plan.order.row.len());
        make_room(&mut self.stages, plan.stages.len());
        self.ready = plan.groups.iter().all(|g| g.width == 1 && g.below <= LONGEST && g.right <= LONGEST);
        if !self.ready {
            return;
        }
        for stage in plan.stages.iter().rev() {
            for c in &plan.couplings[stage.couplings.0 as usize..stage.couplings.1 as usize] {
                for k in 0..c.count {
                    let to = plan.coupled_rows[(c.first + k) as usize];
                    self.lower.extend((c.start + k * c.len..c.start + (k + 1) * c.len).map(|e| Term {
                        value: plan.coupled_at as u32 + e,
                        to,
                        from: plan.coupled_cols[e as usize],
                    }));
                }
            }
            let groups = &plan.groups[stage.groups.0 as usize..stage.groups.1 as usize];
            for g in groups {
                self.lower.extend((0..g.count * g.below).map(|e| Term {
                    value: g.l + e,
                    to: plan.rows[(g.rows + e) as usize],
                    from: g.first + e / g.below,
                }));
            }
            for g in groups.iter().rev() {
                for k in (0..g.count).rev() {
                    self.upper.extend((k * g.right..(k + 1) * g.right).map(|e| (g.u + e, plan.cols[(g.cols + e) as usize])));
                    self.rows.push(Row { place: g.first + k, end: self.upper.len() as u32 });
                }
            }
            self.stages.push((self.lower.len() as u32, self.rows.len() as u32));
        }
        // Everything in the lists is a place that `Plan::check` has looked at. This says it of the lists.
        let n = plan.order.row.len();
        let fits = |value: u32, row: u32| assert!((value as usize) < plan.len && (row as usize) < n);
        for t in &self.lower {
            fits(t.value, t.to);
            fits(t.value, t.from);
        }
        self.upper.iter().for_each(|&(value, col)| fits(value, col));
        self.rows.iter().for_each(|r| fits(r.place, r.place));
    }

    /// The same as [`Plan::solve`]. Returns false if there are no lists.
    ///
    /// # Safety
    /// `v` and `x` must be as long as the plan demands from which the lists were made.
    #[inline(always)]
    pub(super) unsafe fn solve<T: Scalar>(&self, v: *const T, x: *mut T) -> bool {
        if !self.ready {
            return false;
        }
        let (mut lower, mut row, mut entry) = (0, 0, 0);
        for &(lower_end, rows_end) in &self.stages {
            for t in self.lower.get_unchecked(lower..lower_end as usize) {
                let to = x.add(t.to as usize);
                *to = (*to).sub_mul(*v.add(t.value as usize), *x.add(t.from as usize));
            }
            for r in self.rows.get_unchecked(row..rows_end as usize) {
                let place = r.place as usize;
                let mut y = *x.add(place);
                while entry < r.end as usize {
                    let (value, col) = *self.upper.get_unchecked(entry);
                    y = y.sub_mul(*v.add(value as usize), *x.add(col as usize));
                    entry += 1;
                }
                *x.add(place) = y * *v.add(place);
            }
            (lower, row) = (lower_end as usize, rows_end as usize);
        }
        true
    }
}
