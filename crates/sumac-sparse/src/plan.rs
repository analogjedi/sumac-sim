/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The elimination with all addresses worked out in advance.
//!
//! Once the pivots are chosen, every elimination with new values performs the
//! same steps on the same entries. A [`Plan`] records them so that the numeric
//! loops in `kernels` contain no searching and hardly any decisions:
//!
//! * Most pivots of a circuit have a tiny *shape*: a few entries below them and
//!   to their right. For those, a mispredicted branch costs more than the
//!   arithmetic. Pivots are therefore reordered, as far as their dependencies
//!   allow, into long runs of the same shape that go through one loop with
//!   constant trip counts.
//! * Larger pivots that follow one another and have the same rows and columns
//!   form a *front*, which is eliminated as one dense block.

mod kernels;
mod short;

use crate::matching::NONE;
use crate::pivoting::{larger, largest, to_u32, usable, Columns, Order};
use crate::{make_room, reset, Pattern, Scalar};

/// Widest front. Wider ones are split, which keeps the block being eliminated
/// in the first-level cache.
const MAX_WIDTH: u32 = 32;

/// Consecutive fronts with the same shape. Most fronts are a single pivot. Each
/// comes after all those that update it, some of which may be in the same group.
#[derive(Clone, Copy, Debug, Default)]
struct Group {
    /// Place of the first pivot.
    first: u32,
    /// Number of fronts.
    count: u32,
    /// How many of these, at the start, are single pivots whose row and column
    /// nothing is ever subtracted from.
    fresh: u32,
    /// Pivots in each front.
    width: u32,
    /// Rows below, and columns to the right of, the pivots of a front.
    below: u32,
    right: u32,
    /// Where the first front's parts start: its columns of L and rows of U in the
    /// value array, and its row, column and target lists in the [`Plan`].
    l: u32,
    u: u32,
    rows: u32,
    cols: u32,
    to: usize,
}

impl Group {
    /// Entries stored for each column of L.
    fn height(&self) -> usize {
        let inside = if self.width == 1 { 0 } else { self.width };
        (inside + self.below) as usize
    }
    /// Length of one front's part of L in the value array.
    fn l_len(&self) -> usize {
        self.height() * self.width as usize
    }
    /// Number of the front that contains a place, and the place within it.
    fn locate(&self, place: usize) -> (usize, usize) {
        let q = place - self.first as usize;
        (q / self.width as usize, q % self.width as usize)
    }
}

/// Rows with the same number of entries in later stages.
#[derive(Clone, Copy, Debug)]
struct Coupling {
    /// Range in `coupled_rows`.
    first: u32,
    count: u32,
    /// Entries per row, and the first of them in `coupled_cols`.
    len: u32,
    start: u32,
}

/// Ranges of groups and couplings that belong to one stage.
#[derive(Clone, Copy, Debug)]
struct Stage {
    groups: (u32, u32),
    couplings: (u32, u32),
}

/// The value array holds, in this order,
///
/// 1. one over each pivot,
/// 2. L: for a single pivot the entries below it; for a front of width `w` a
///    dense block of `w + below` rows, stored by columns, whose first `w` rows
///    also contain the front's part of U,
/// 3. U: `right` entries for each pivot, by rows,
/// 4. the entries that couple a stage to later ones, by rows.
///
/// The fields are private because the kernels trust them without checking.
#[derive(Clone, Default)]
pub struct Plan {
    /// Row and column of the original matrix at each place. Pivots are on the
    /// diagonal.
    order: Order,
    stages: Vec<Stage>,
    groups: Vec<Group>,
    couplings: Vec<Coupling>,
    /// Places of the rows below, and columns to the right of, each front.
    rows: Vec<u32>,
    cols: Vec<u32>,
    /// For each front, where to subtract the product of its L and U parts: for
    /// each of its columns in turn, one place in the value array per row.
    to: Vec<u32>,
    coupled_rows: Vec<u32>,
    coupled_cols: Vec<u32>,
    /// Start of the coupling entries in the value array.
    coupled_at: usize,
    /// Place in the value array of each matrix entry and of each entry of the
    /// [`Columns`] that the plan was made from.
    slot: Vec<u32>,
    l_slot: Vec<u32>,
    u_slot: Vec<u32>,
    /// Pivot number in those [`Columns`] of each place, and the reverse.
    rank: Vec<u32>,
    place: Vec<u32>,
    /// Length of the value array.
    len: usize,
    /// The substitution once more, if the matrix is small.
    short: short::Short,
    work: Work,
}

/// Matrix entries to compare others with, to see whether those have grown.
///
/// What counts is the largest entry that a column has in the matrix, but to find
/// it takes too long to do it for every set of values. These entries were the
/// largest in their columns some time ago. They cannot be larger than the largest,
/// so if they vouch for an entry, it is all right. If they do not,
/// [`Plan::first_unsafe`] looks at the whole column and [`Plan::renew`] remembers
/// what is the largest now.
#[derive(Clone, Default)]
pub struct References {
    /// Index in the matrix of the entry for each pivot's own column, by place, and
    /// for the columns to the right of each front, in the order of `Plan::cols`.
    own: Vec<u32>,
    right: Vec<u32>,
    /// Number of entries in the matrix. All indices are below it.
    len: usize,
}

/// Scratch lists, kept to avoid allocating again. Indexed by pivot number
/// except where noted.
#[derive(Clone, Default)]
struct Work {
    below: Vec<u32>,
    right: Vec<u32>,
    first_below: Vec<u32>,
    first_right: Vec<u32>,
    /// Previous pivot in the same front.
    chain: Vec<u32>,
    /// Last pivot of the front, and the front's width at that pivot.
    last: Vec<u32>,
    width: Vec<u32>,
    /// U by rows.
    u_ptr: Vec<u32>,
    u_col: Vec<u32>,
    next: Vec<u32>,
    /// By last pivot of a front: number of updates it still waits for, and the
    /// queue it joins after that.
    waiting: Vec<u32>,
    queue_of: Vec<u32>,
    queues: Vec<Queue>,
    fronts: Vec<u32>,
    /// By row place: where that row's entry of the present column is stored.
    at: Vec<u32>,
    /// By place: the pivot's group, and how many columns its front has listed.
    group: Vec<u32>,
    listed: Vec<u32>,
    /// By row place: number of coupling entries, then the next free place.
    coupled: Vec<u32>,
    first_coupled: Vec<u32>,
}

/// Fronts of one shape that are ready to be eliminated, as a range in
/// `Work::fronts`.
#[derive(Clone, Copy)]
struct Queue {
    next: u32,
    end: u32,
    /// End of those that never had to wait.
    fresh: u32,
}

/// Rough time in processor cycles to eliminate a front. Only the ratios matter:
/// they decide when to join pivots at the price of storing some zeros.
fn cost(width: u32, below: u32, right: u32) -> f64 {
    let (w, a, b) = (width as f64, below as f64, right as f64);
    if width == 1 {
        6.0 + 1.2 * a * b
    } else {
        50.0 + 8.0 * w + 0.4 * w * w * (a + b + 0.7 * w) + a * b * (1.4 + 0.18 * w)
    }
}

impl Plan {
    /// Plan the elimination that produced `f`. `order` and `stages` are the
    /// arrangement that `f` was computed with.
    pub fn build<T: Scalar>(&mut self, p: &Pattern, order: &Order, stages: &[u32], f: &Columns<T>) {
        self.build_with(cost, p, order, stages, f);
    }

    fn build_with<T: Scalar>(
        &mut self,
        cost: fn(u32, u32, u32) -> f64,
        p: &Pattern,
        order: &Order,
        stages: &[u32],
        f: &Columns<T>,
    ) {
        self.find_fronts(f, cost);
        self.schedule(f, stages);
        self.relabel(order, f);
        self.couple(p, stages);
        self.address(p, f, stages);
        self.check();
        let mut short = std::mem::take(&mut self.short);
        short.build(self);
        self.short = short;
    }

    /// Row and column of the original matrix at each place.
    pub fn order(&self) -> &Order {
        &self.order
    }
    /// Number of entries that couple the stages.
    pub fn coupled(&self) -> usize {
        self.coupled_cols.len()
    }

    /// Make sure that every place the kernels will visit exists. They rely on
    /// it, and it costs little compared to finding the places.
    fn check(&self) {
        let n = self.order.row.len();
        let below = |list: &[u32], limit: usize| list.iter().all(|&i| (i as usize) < limit);
        let fits = |start: usize, count: u32, each: usize, len: usize| start + count as usize * each <= len;
        assert!(below(&self.order.row, n) && self.order.col.len() == n && below(&self.order.col, n));
        assert!(below(&self.rows, n) && below(&self.cols, n));
        assert!(below(&self.coupled_rows, n) && below(&self.coupled_cols, n));
        assert!(below(&self.slot, self.len) && below(&self.to, self.len));
        assert!(n <= self.len && self.coupled_at + self.coupled_cols.len() == self.len);
        for g in &self.groups {
            let (width, below, right) = (g.width as usize, g.below as usize, g.right as usize);
            assert!(width > 0 && g.fresh <= if width == 1 { g.count } else { 0 });
            assert!(fits(g.first as usize, g.count, width, n));
            assert!(fits(g.l as usize, g.count, g.l_len(), self.len));
            assert!(fits(g.u as usize, g.count, width * right, self.len));
            assert!(fits(g.rows as usize, g.count, below, self.rows.len()));
            assert!(fits(g.cols as usize, g.count, right, self.cols.len()));
            assert!(fits(g.to, g.count, below * right, self.to.len()));
        }
        for c in &self.couplings {
            assert!(fits(c.first as usize, c.count, 1, self.coupled_rows.len()));
            assert!(fits(c.start as usize, c.count, c.len as usize, self.coupled_cols.len()));
        }
    }

    /// Find the largest entry of every column in the matrix values `a`.
    pub fn refer<T: Scalar>(&self, to: &mut References, p: &Pattern, a: &[T]) {
        assert_eq!(a.len(), p.nnz());
        reset(&mut to.own, p.n(), 0);
        make_room(&mut to.right, self.cols.capacity());
        reset(&mut to.right, self.cols.len(), 0);
        to.len = a.len();
        for (entry, &col) in to.own.iter_mut().zip(&self.order.col) {
            *entry = largest_entry(p, col, a);
        }
        for (entry, &place) in to.right.iter_mut().zip(&self.cols) {
            *entry = to.own[place as usize];
        }
    }

    /// Find it again in the columns that a group has entries in.
    pub fn renew<T: Scalar>(&self, references: &mut References, group: usize, p: &Pattern, a: &[T]) {
        assert_eq!(a.len(), references.len);
        let g = &self.groups[group];
        let own = g.first as usize..(g.first + g.count * g.width) as usize;
        let right = g.cols as usize..(g.cols + g.count * g.right) as usize;
        for (entry, &col) in references.own[own.clone()].iter_mut().zip(&self.order.col[own]) {
            *entry = largest_entry(p, col, a);
        }
        for (entry, &place) in references.right[right.clone()].iter_mut().zip(&self.cols[right]) {
            *entry = largest_entry(p, self.order.col[place as usize], a);
        }
    }

    /// The first pivot of an eliminated group that must not be used with the values
    /// in `v`, because it has no inverse or because it makes entries grow by more
    /// than `limit` (see [`Columns::growth`]). `a` are the values of the matrix.
    pub fn first_unsafe<T: Scalar>(
        &self,
        group: usize,
        v: &[T],
        limit: f64,
        p: &Pattern,
        a: &[T],
    ) -> Option<usize> {
        let g = &self.groups[group];
        let (width, height, right) = (g.width as usize, g.height(), g.right as usize);
        let places = g.first as usize..(g.first + g.count * g.width) as usize;
        places.into_iter().find(|&place| {
            let (member, k) = g.locate(place);
            let l = &v[g.l as usize + member * g.l_len()..][..g.l_len()];
            let below_pivot = if width == 1 { 0 } else { k + 1 };
            let multipliers = &l[k * height..][below_pivot..height];
            if !usable(v[place]) {
                return true;
            }
            // Dividing first avoids overflow. None of the conditions below is true for
            // what is not a number.
            let share = multipliers.iter().map(|m| m.magnitude()).fold(1.0, larger) / limit;
            let top = |place: usize| largest(&a[p.col(self.order.col[place] as usize)]);
            let harmless = |u: T, place: usize| share * u.magnitude() <= top(place);
            let u = &v[g.u as usize + (member * width + k) * right..][..right];
            let cols = &self.cols[g.cols as usize + member * right..][..right];
            let first = place - k;
            let itself = share <= top(place) * v[place].magnitude();
            let inside = (k + 1..width).all(|j| harmless(l[j * height + k], first + j));
            let outside = u.iter().zip(cols).all(|(&u, &c)| harmless(u, c as usize));
            !(itself && inside && outside)
        })
    }

    /// Join pivots that have the same rows and columns, or nearly so, wherever
    /// that lowers the cost.
    fn find_fronts<T: Scalar>(&mut self, f: &Columns<T>, cost: fn(u32, u32, u32) -> f64) {
        let n = f.inverse.len();
        let w = &mut self.work;
        reset(&mut w.below, n, 0);
        reset(&mut w.right, n, 0);
        reset(&mut w.first_below, n, NONE);
        reset(&mut w.first_right, n, NONE);
        for k in 0..n {
            w.below[k] = f.l_ptr[k + 1] - f.l_ptr[k];
            for &i in &f.l_row[f.l_col(k)] {
                w.first_below[k] = w.first_below[k].min(f.pivot_of[i as usize]);
            }
            for &t in &f.u_row[f.u_col(k)] {
                w.right[t as usize] += 1;
                w.first_right[t as usize] = w.first_right[t as usize].min(k as u32);
            }
        }
        reset(&mut w.chain, n, NONE);
        reset(&mut w.width, n, 1);
        for k in 0..n {
            // Let `next` be the first pivot that `k` influences. If it has
            // entries in both the row and the column of `k`, fill gives it all
            // other rows and columns of `k` too, and the two can share a front.
            // Among several candidates the one with the most in common wins.
            let next = w.first_below[k];
            if next == NONE || next != w.first_right[k] {
                continue;
            }
            let next = next as usize;
            let shape = |k: usize| (w.below[k], w.right[k]);
            let (a, b) = shape(next);
            let apart = cost(w.width[k], w.below[k], w.right[k]) + cost(1, a, b);
            let joined = cost(w.width[k] + 1, a, b);
            let rival = w.chain[next];
            let better = rival == NONE || {
                let (c, d) = (shape(k), shape(rival as usize));
                c.0 + c.1 > d.0 + d.1
            };
            if w.width[k] < MAX_WIDTH && joined < apart && better {
                w.chain[next] = k as u32;
                w.width[next] = w.width[k] + 1;
            }
        }
        reset(&mut w.last, n, NONE);
        for k in (0..n).rev() {
            if w.last[k] == NONE {
                w.last[k] = k as u32;
            }
            if w.chain[k] != NONE {
                w.last[w.chain[k] as usize] = w.last[k];
            }
        }
    }

    /// Choose the sequence of fronts and give every pivot its place.
    ///
    /// Any order will do in which each front comes after those that update it.
    /// This one keeps going with fronts of the same shape for as long as some
    /// are ready, so that the kernels switch loops as rarely as possible.
    fn schedule<T: Scalar>(&mut self, f: &Columns<T>, stages: &[u32]) {
        let n = f.inverse.len();
        let w = &mut self.work;
        reset(&mut w.u_ptr, n + 1, 0);
        for k in 0..n {
            w.u_ptr[k + 1] = w.u_ptr[k] + w.right[k];
        }
        reset(&mut w.u_col, f.u_row.len(), 0);
        reset(&mut w.next, n, 0);
        w.next.copy_from_slice(&w.u_ptr[..n]);
        for k in 0..n {
            for &t in &f.u_row[f.u_col(k)] {
                w.u_col[w.next[t as usize] as usize] = k as u32;
                w.next[t as usize] += 1;
            }
        }
        // The fronts that pivot `k` updates, named by their last pivot.
        let users = |k: usize| {
            let cols = w.u_col[w.u_ptr[k] as usize..w.u_ptr[k + 1] as usize].iter().copied();
            let rows = f.l_row[f.l_col(k)].iter().map(|&i| f.pivot_of[i as usize]);
            let own = w.last[k];
            cols.chain(rows).map(|t| w.last[t as usize]).filter(move |&user| user != own)
        };
        let waiting = &mut w.waiting;
        reset(waiting, n, 0);
        for k in 0..n {
            for user in users(k) {
                waiting[user as usize] += 1;
            }
        }

        reset(&mut self.rank, n, 0);
        reset(&mut self.place, n, 0);
        reset(&mut w.queue_of, n, 0);
        self.stages.clear();
        // There can be as many fronts, groups and queues as pivots. Usually there
        // are far fewer, and what is reserved for the rest is never touched.
        self.groups.clear();
        self.groups.reserve(n);
        w.fronts.clear();
        w.fronts.reserve(n);
        w.queues.clear();
        w.queues.reserve(n);
        let shape = |k: u32| (w.width[k as usize], w.below[k as usize], w.right[k as usize]);
        let mut end = Group { l: n as u32, ..Group::default() };
        for s in stages.windows(2) {
            let first_group = to_u32(self.groups.len());
            // Make one queue for each shape. Sorting the fronts by shape shows
            // how much room each queue needs.
            w.fronts.clear();
            w.fronts.extend((s[0]..s[1]).filter(|&k| w.last[k as usize] == k));
            w.fronts.sort_unstable_by_key(|&k| (shape(k), k));
            w.queues.clear();
            for (q, &k) in w.fronts.iter().enumerate() {
                let q = q as u32;
                if q == 0 || shape(k) != shape(w.fronts[q as usize - 1]) {
                    w.queues.push(Queue { next: q, end: q, fresh: q });
                }
                w.queue_of[k as usize] = w.queues.len() as u32 - 1;
            }
            let push = |queues: &mut [Queue], fronts: &mut [u32], k: u32| {
                let end = &mut queues[w.queue_of[k as usize] as usize].end;
                fronts[*end as usize] = k;
                *end += 1;
            };
            for k in (s[0]..s[1]).filter(|&k| w.last[k as usize] == k && waiting[k as usize] == 0) {
                push(&mut w.queues, &mut w.fronts, k);
            }
            w.queues.iter_mut().for_each(|q| q.fresh = q.end);
            // Always go on with the longest queue; among equals, the first.
            while let Some(q) = (0..w.queues.len()).rev().max_by_key(|&q| w.queues[q].end - w.queues[q].next) {
                let Queue { next, end: waiting_end, fresh } = w.queues[q];
                if next == waiting_end {
                    break;
                }
                let (width, below, right) = shape(w.fronts[next as usize]);
                let fresh = if width == 1 { fresh.saturating_sub(next) } else { 0 };
                let mut g = Group { width, below, right, fresh, ..end };
                // The queue may grow while it is being worked off.
                while w.queues[q].next < w.queues[q].end {
                    let mut t = w.fronts[w.queues[q].next as usize];
                    w.queues[q].next += 1;
                    for k in (0..width).rev() {
                        let place = g.first + g.count * width + k;
                        self.rank[place as usize] = t;
                        self.place[t as usize] = place;
                        for user in users(t as usize) {
                            waiting[user as usize] -= 1;
                            if waiting[user as usize] == 0 {
                                push(&mut w.queues, &mut w.fronts, user);
                            }
                        }
                        t = w.chain[t as usize];
                    }
                    g.count += 1;
                }
                let count = g.count as usize;
                end = Group {
                    first: g.first + g.count * width,
                    l: to_u32(g.l as usize + count * g.l_len()),
                    u: to_u32(g.u as usize + count * width as usize * right as usize),
                    rows: g.rows + g.count * below,
                    cols: g.cols + g.count * right,
                    to: g.to + count * below as usize * right as usize,
                    ..end
                };
                self.groups.push(g);
            }
            self.stages.push(Stage { groups: (first_group, to_u32(self.groups.len())), couplings: (0, 0) });
        }
        assert_eq!(end.first as usize, n, "the dependencies between pivots form a loop");
        // U follows L in the value array.
        for g in &mut self.groups {
            g.u = to_u32(g.u as usize + end.l as usize);
        }
        self.coupled_at = end.l as usize + end.u as usize;
        // How long these lists are depends on the fronts, but these are the limits.
        make_room(&mut self.rows, f.l_row.len());
        make_room(&mut self.cols, f.u_row.len());
        make_room(&mut self.to, (f.operations / 2.0) as usize);
        reset(&mut self.rows, end.rows as usize, 0);
        reset(&mut self.cols, end.cols as usize, 0);
        reset(&mut self.to, end.to, 0);
    }

    fn relabel<T: Scalar>(&mut self, order: &Order, f: &Columns<T>) {
        let n = f.inverse.len();
        reset(&mut self.order.row, n, 0);
        reset(&mut self.order.col, n, 0);
        reset(&mut self.order.row_place, n, 0);
        for (s, &k) in self.rank.iter().enumerate() {
            let row = order.row[f.row_at[k as usize] as usize];
            self.order.row[s] = row;
            self.order.col[s] = order.col[k as usize];
            self.order.row_place[row as usize] = s as u32;
        }
    }

    /// Collect the rows that refer to later stages, sorted by length.
    fn couple(&mut self, p: &Pattern, stages: &[u32]) {
        let (count, next) = (&mut self.work.coupled, &mut self.work.first_coupled);
        reset(count, p.n(), 0);
        reset(next, p.n(), 0);
        for s in stages.windows(2) {
            for k in s[0]..s[1] {
                for e in p.col(self.order.col[k as usize] as usize) {
                    let i = self.order.row_place[p.row_idx()[e] as usize];
                    count[i as usize] += (i < s[0]) as u32;
                }
            }
        }
        self.coupled_rows.clear();
        self.couplings.clear();
        let mut start = 0;
        for (stage, s) in self.stages.iter_mut().zip(stages.windows(2)) {
            let (first, first_row) = (self.couplings.len(), self.coupled_rows.len());
            self.coupled_rows.extend((s[0]..s[1]).filter(|&i| count[i as usize] > 0));
            self.coupled_rows[first_row..].sort_unstable_by_key(|&i| (count[i as usize], i));
            for q in first_row..self.coupled_rows.len() {
                let i = self.coupled_rows[q] as usize;
                let len = count[i];
                if self.couplings.len() == first || self.couplings.last().unwrap().len != len {
                    self.couplings.push(Coupling { first: q as u32, count: 0, len, start });
                }
                self.couplings.last_mut().unwrap().count += 1;
                next[i] = start;
                start += len;
            }
            stage.couplings = (first as u32, self.couplings.len() as u32);
        }
        std::mem::swap(count, next);
        reset(&mut self.coupled_cols, start as usize, 0);
        self.len = self.coupled_at + start as usize;
        to_u32(self.len);
    }

    /// Find where every entry is stored and, with that, the targets of all
    /// updates.
    fn address<T: Scalar>(&mut self, p: &Pattern, f: &Columns<T>, stages: &[u32]) {
        let n = f.inverse.len();
        reset(&mut self.slot, p.nnz(), 0);
        reset(&mut self.l_slot, f.l_row.len(), 0);
        reset(&mut self.u_slot, f.u_row.len(), 0);
        let w = &mut self.work;
        reset(&mut w.at, n, 0);
        reset(&mut w.listed, n, 0);
        w.group.clear();
        for (number, g) in self.groups.iter().enumerate() {
            w.group.resize((g.first + g.count * g.width) as usize, number as u32);
        }
        let place_of_row = |i: u32| self.place[f.pivot_of[i as usize] as usize] as usize;
        for stage in stages.windows(2) {
            for s in stage[0] as usize..stage[1] as usize {
                let g = &self.groups[w.group[s] as usize];
                let (member, k) = g.locate(s);
                let (width, below) = (g.width as usize, g.below as usize);
                let (first, last) = (s - k, s - k + width - 1);
                let rows = g.rows as usize + member * below..g.rows as usize + (member + 1) * below;
                if k == 0 {
                    for (row, &i) in self.rows[rows.clone()].iter_mut().zip(&f.l_row[f.l_col(self.rank[last] as usize)]) {
                        *row = place_of_row(i) as u32;
                    }
                }

                // Rows of the front itself, then those below it.
                let mut l = g.l as usize + member * g.l_len() + k * g.height();
                if width == 1 {
                    w.at[s] = s as u32;
                } else {
                    for at in &mut w.at[first..=last] {
                        *at = l as u32;
                        l += 1;
                    }
                }
                for &i in &self.rows[rows] {
                    w.at[i as usize] = l as u32;
                    l += 1;
                }

                // Rows above it, which belong to earlier fronts. Those have the
                // same columns as their last pivot, and this is the next one.
                let above = f.u_col(self.rank[s] as usize);
                let earlier = |t: u32| (self.place[t as usize] as usize) < first;
                for &t in &f.u_row[above.clone()] {
                    if w.last[t as usize] == t && earlier(t) {
                        let place = self.place[t as usize] as usize;
                        let user = &self.groups[w.group[place] as usize];
                        let list = user.cols as usize + user.locate(place).0 * user.right as usize;
                        self.cols[list + w.listed[place] as usize] = s as u32;
                        w.listed[place] += 1;
                    }
                }
                for &t in f.u_row[above.clone()].iter().filter(|&&t| earlier(t)) {
                    let place = self.place[t as usize];
                    let user = &self.groups[w.group[place as usize] as usize];
                    let index = w.listed[self.place[w.last[t as usize] as usize] as usize] - 1;
                    w.at[place as usize] = user.u + (place - user.first) * user.right + index;
                }

                // Every row of this column has its address now.
                for e in above.clone() {
                    self.u_slot[e] = w.at[self.place[f.u_row[e] as usize] as usize];
                }
                for e in f.l_col(self.rank[s] as usize) {
                    self.l_slot[e] = w.at[place_of_row(f.l_row[e])];
                }
                for &t in &f.u_row[above] {
                    if w.last[t as usize] == t && earlier(t) {
                        let place = self.place[t as usize] as usize;
                        let user = &self.groups[w.group[place] as usize];
                        let (member, len) = (user.locate(place).0, user.below as usize);
                        let rows = user.rows as usize + member * len;
                        let index = w.listed[place] as usize - 1;
                        let to = user.to + (member * user.right as usize + index) * len;
                        for (to, &i) in self.to[to..to + len].iter_mut().zip(&self.rows[rows..rows + len]) {
                            *to = w.at[i as usize];
                        }
                    }
                }
                for e in p.col(self.order.col[s] as usize) {
                    let i = self.order.row_place[p.row_idx()[e] as usize];
                    self.slot[e] = if i >= stage[0] {
                        w.at[i as usize]
                    } else {
                        let q = w.coupled[i as usize];
                        w.coupled[i as usize] += 1;
                        self.coupled_cols[q as usize] = s as u32;
                        (self.coupled_at + q as usize) as u32
                    };
                }
            }
        }
    }

    /// Put the values of `f`, and the coupling entries of the matrix, where the
    /// kernels expect them.
    pub fn store<T: Scalar>(&self, values: &[T], f: &Columns<T>, v: &mut Vec<T>) {
        reset(v, self.len, T::ZERO);
        for (&s, &x) in self.slot.iter().zip(values) {
            if s as usize >= self.coupled_at {
                v[s as usize] = x;
            }
        }
        for (s, &k) in self.rank.iter().enumerate() {
            v[s] = f.inverse[k as usize];
        }
        for (&s, &x) in self.l_slot.iter().zip(&f.l_val) {
            v[s as usize] = x;
        }
        for (&s, &x) in self.u_slot.iter().zip(&f.u_val) {
            v[s as usize] = x;
        }
    }

    /// Write the first `count` places back as finished columns, in the order of
    /// this plan. `f` is what the plan was made from; its structure is used, the
    /// values come from `v`.
    pub fn recover<T: Scalar>(&self, count: usize, f: &Columns<T>, v: &[T], out: &mut Columns<T>) {
        out.clear(f.inverse.len());
        for s in 0..count {
            let k = self.rank[s] as usize;
            for e in f.u_col(k) {
                out.u_row.push(self.place[f.u_row[e] as usize]);
                out.u_val.push(v[self.u_slot[e] as usize]);
                out.operations += 2.0 * f.l_col(f.u_row[e] as usize).len() as f64;
            }
            for e in f.l_col(k) {
                out.l_row.push(self.place[f.pivot_of[f.l_row[e] as usize] as usize]);
                out.l_val.push(v[self.l_slot[e] as usize]);
                out.operations += 1.0;
            }
            out.u_ptr[s + 1] = out.u_row.len() as u32;
            out.l_ptr[s + 1] = out.l_row.len() as u32;
            out.inverse[s] = v[s];
            out.row_at[s] = s as u32;
            out.pivot_of[s] = s as u32;
        }
    }
}

/// Index of the largest entry in a column of the matrix.
fn largest_entry<T: Scalar>(p: &Pattern, col: u32, a: &[T]) -> u32 {
    let size = |e: usize| a[e].magnitude();
    let largest = p.col(col as usize).reduce(|best, e| if size(e) > size(best) { e } else { best });
    largest.expect("every column has a pivot") as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pivoting::{Arranged, Pivoting};
    use crate::testing::{backward_error, random_matrix, Rng};
    use crate::{Settings, Symbolic};
    use sumac_num::C64;
    use std::collections::BTreeSet;

    /// Shapes with the same path through the kernels: numbers up to 8 have loops
    /// of their own, larger ones are cut into pieces of 8, 4, 2 and 1.
    type Path = (bool, usize, usize);
    fn path(g: &Group) -> Path {
        let piece = |n: u32| if n <= 8 { n as usize } else { 8 + n as usize % 8 };
        (g.width > 1, piece(g.below), piece(g.right))
    }

    /// How to combine pivots into fronts: as usual, wherever possible, or never.
    const COSTS: [fn(u32, u32, u32) -> f64; 3] = [cost, |_, _, _| 1.0, |width, _, _| width as f64 - 1.0];

    /// A plan for a random matrix, and what the search for pivots found.
    fn random_plan<T: Scalar>(
        cost: fn(u32, u32, u32) -> f64,
        n: usize,
        seed: u64,
        r: &mut Rng,
        make: fn(f64, f64) -> T,
    ) -> (Pattern, Vec<T>, Columns<T>, Plan) {
        let (p, a) = random_matrix(n, seed.is_multiple_of(3), r, make);
        let sym = Symbolic::analyze(&p, None, &Settings::default()).unwrap();
        let mut f = Columns::default();
        f.clear(n);
        let matrix = Arranged { pattern: &p, values: &a, order: sym.order(), stages: sym.stages() };
        Pivoting::default().choose(matrix, 1e-3, f64::INFINITY, &mut f).unwrap();
        let mut plan = Plan::default();
        plan.build_with(cost, &p, sym.order(), sym.stages(), &f);
        (p, a, f, plan)
    }

    /// Eliminate with new values according to the plan, and compare with what the
    /// search for pivots found. Then solve.
    fn compare<T: Scalar>(
        cost: fn(u32, u32, u32) -> f64,
        n: usize,
        seed: u64,
        make: fn(f64, f64) -> T,
    ) -> BTreeSet<Path> {
        let mut r = Rng::new(seed);
        let (p, a, f, plan) = random_plan(cost, n, seed, &mut r, make);
        let (mut found, mut v) = (vec![], vec![T::ONE; plan.len]);
        plan.store(&a, &f, &mut found);
        let mut references = References::default();
        plan.refer(&mut references, &p, &a);
        assert!(plan.load(&a, &mut v));
        assert_eq!(plan.eliminate(&mut v, 0, f64::INFINITY, &references, &a), None);
        let factors = plan.l_slot.iter().chain(&plan.u_slot).copied();
        let used = (0..n as u32).chain(factors).chain(plan.coupled_at as u32..plan.len as u32);
        for s in used {
            let (x, y) = (v[s as usize], found[s as usize]);
            assert!((x - y).magnitude() < 1e-13 * n as f64, "{:?} and {:?}", x.magnitude(), y.magnitude());
        }

        let b: Vec<T> = (0..n).map(|_| make(r.unit() - 0.5, r.unit() - 0.5)).collect();
        let Order { row, col, .. } = &plan.order;
        for transpose in [false, true] {
            let (from, to) = if transpose { (col, row) } else { (row, col) };
            let mut y: Vec<T> = from.iter().map(|&i| b[i as usize]).collect();
            if transpose {
                plan.solve_transpose(&v, &mut y);
            } else {
                let mut by_groups = y.clone();
                plan.solve(&v, &mut y);
                plan.solve_groups(&v, &mut by_groups);
                assert!(y == by_groups, "n {n}, seed {seed}: a small matrix is solved with other operations");
            }
            let mut x = b.clone();
            to.iter().zip(&y).for_each(|(&i, &y)| x[i as usize] = y);
            let error = backward_error(&p, &a, &x, &b, transpose);
            assert!(error < 1e-13, "n {n}, seed {seed}, transpose {transpose}: {error:e}");
        }
        plan.groups.iter().map(path).collect()
    }

    #[test]
    fn all_kernels_agree_with_the_search_for_pivots() {
        let (mut fronts, mut single) = (BTreeSet::new(), BTreeSet::new());
        for seed in 0..300 {
            let n = [3, 20, 60, 200][seed as usize % 4];
            let [usual, eager, never] = COSTS;
            compare::<f64>(usual, n, seed, |re, _| re);
            compare::<C64>(usual, n, seed, C64::new);
            fronts.extend(compare::<f64>(eager, n, seed, |re, _| re));
            fronts.extend(compare::<C64>(eager, n, seed, C64::new));
            single.extend(compare::<f64>(never, n, seed, |re, _| re));
        }
        assert!(single.iter().all(|s| !s.0));
        fronts.retain(|s| s.0);
        // Every piece size must have come up, below the pivots and to the right.
        for size in 0..16 {
            for (kind, seen) in [("single", &single), ("fronts", &fronts)] {
                assert!(seen.iter().any(|s| s.1 == size) && seen.iter().any(|s| s.2 == size), "{kind}, {size}");
            }
        }
    }

    /// An infinite pivot makes all its multipliers zero, so nothing but the pivot
    /// itself can give it away. A multiplier that is not a number gets lost in most
    /// comparisons. The kernels do not look for either in fresh pivots. Those come
    /// straight from the matrix, where `load` has noticed it already.
    #[test]
    fn every_kernel_notices_what_is_infinite_or_not_a_number() {
        let (mut seen, mut nan) = (BTreeSet::new(), BTreeSet::new());
        for seed in 0..60 {
            let n = [3, 20, 60][seed as usize % 3];
            for cost in COSTS {
                let (p, a, _, plan) = random_plan::<f64>(cost, n, seed, &mut Rng::new(seed), |re, _| re);
                let mut references = References::default();
                plan.refer(&mut references, &p, &a);
                let mut v = vec![0.0; plan.len];
                for place in 0..n {
                    let (row, col) = (plan.order.row[place], plan.order.col[place] as usize);
                    let entry = p.col(col).find(|&e| p.row_idx()[e] == row).unwrap();
                    let slot = plan.slot[entry];
                    let last = plan.groups.partition_point(|g| g.first as usize <= place) - 1;
                    let g = &plan.groups[last];
                    if place < (g.first + g.fresh) as usize {
                        let mut spoiled = a.clone();
                        spoiled[entry] = f64::INFINITY;
                        assert!(!plan.load(&spoiled, &mut v) && !plan.to.contains(&slot));
                        continue;
                    }
                    let mut check = |slot: u32, value: f64| {
                        plan.load(&a, &mut v);
                        v[slot as usize] = value;
                        assert_eq!(plan.eliminate(&mut v, 0, f64::INFINITY, &references, &a), Some(last));
                        assert_eq!(plan.first_unsafe(last, &v, f64::INFINITY, &p, &a), Some(place));
                    };
                    check(slot, f64::INFINITY);
                    seen.insert((g.width > 1, g.below.min(9)));
                    let below = |&e: &usize| plan.order.row_place[p.row_idx()[e] as usize] as usize > place;
                    if let Some(e) = p.col(col).find(below) {
                        check(plan.slot[e], f64::NAN);
                        nan.insert((g.width > 1, g.below.min(9)));
                    }
                }
            }
        }
        // Single pivots have a loop of their own for each size up to 8.
        assert!((0..=9).all(|below| seen.contains(&(false, below))) && seen.iter().any(|s| s.0), "{seen:?}");
        assert!((1..=9).all(|below| nan.contains(&(false, below))) && nan.iter().any(|s| s.0), "{nan:?}");
    }

    /// What [`spoil`] has tried: widths of fronts, kinds of groups by the entries
    /// below their pivots, the most columns to the right of a front, and how many
    /// values in all.
    #[derive(Default)]
    struct Spoiled {
        inside: BTreeSet<usize>,
        outside: BTreeSet<(bool, u32)>,
        widest: usize,
        planted: usize,
    }

    /// Put each of `bad` into entries of the rows of U of all pivots that are not
    /// fresh, or of those at `only`, one at a time: the elimination must stop in the
    /// pivot's group and name the pivot.
    fn spoil<T: Scalar>(plan: &Plan, p: &Pattern, a: &[T], only: Option<&[usize]>, bad: &[T], seen: &mut Spoiled) {
        let mut references = References::default();
        plan.refer(&mut references, p, a);
        let mut v = vec![T::ZERO; plan.len];
        for (last, g) in plan.groups.iter().enumerate() {
            let (width, height, right) = (g.width as usize, g.height(), g.right as usize);
            // Nothing is subtracted from the row of a fresh pivot, and `load` has looked
            // at it.
            for place in (g.first + g.fresh) as usize..(g.first + g.count * g.width) as usize {
                if only.is_some_and(|places| !places.contains(&place)) {
                    continue;
                }
                let (member, k) = g.locate(place);
                let mut check = |slot: usize| {
                    for &value in bad {
                        assert!(plan.load(a, &mut v));
                        v[slot] = value;
                        assert_eq!(plan.eliminate(&mut v, 0, f64::INFINITY, &references, a), Some(last));
                        assert_eq!(plan.first_unsafe(last, &v, f64::INFINITY, p, a), Some(place));
                        seen.planted += 1;
                    }
                };
                // Inside a front the row of a pivot goes on in the columns of L of the
                // pivots after it.
                for j in [k + 1, width - 1] {
                    if k < j && j < width {
                        check(g.l as usize + member * g.l_len() + j * height + k);
                        seen.inside.insert(width.min(9));
                    }
                }
                // The first and the last entry to the right, and one in between.
                for j in [0, right / 2, right.saturating_sub(1)] {
                    if j < right {
                        check(g.u as usize + (member * width + k) * right + j);
                        seen.outside.insert((width > 1, g.below.min(9)));
                        seen.widest = seen.widest.max(if width > 1 { right } else { 0 });
                    }
                }
            }
        }
    }

    /// The update of a front can turn finite factors into something that is not a
    /// number: one product overflows, the next has the other sign. It lands in a
    /// later pivot, in a multiplier, or in an entry of U. The test above covers the
    /// first two, this one the third: an entry of a pivot's row that is infinite or
    /// not a number, inside its front or to the right of it, stops the elimination
    /// at that pivot. The bits of such a sum are not pinned (`kernels/tests.rs`), so
    /// it must never get into factors that are used.
    #[test]
    fn every_kernel_notices_an_entry_of_u_that_is_infinite_or_not_a_number() {
        let (inf, nan) = (f64::INFINITY, f64::NAN);
        let real = [nan, inf, -inf];
        let complex = [C64::new(nan, 1.0), C64::new(1.0, nan), C64::new(inf, 0.0), C64::new(0.0, -inf)];
        let (mut seen, mut seen_complex) = (Spoiled::default(), Spoiled::default());
        for seed in 0..60 {
            let n = [3, 20, 60][seed as usize % 3];
            for cost in COSTS {
                let (p, a, _, plan) = random_plan::<f64>(cost, n, seed, &mut Rng::new(seed), |re, _| re);
                spoil(&plan, &p, &a, None, &real, &mut seen);
                let (p, a, _, plan) = random_plan::<C64>(cost, n, seed, &mut Rng::new(seed), C64::new);
                spoil(&plan, &p, &a, None, &complex, &mut seen_complex);
            }
        }
        // Fronts with more columns to the right than are looked at in one piece.
        let n = 100;
        let entries: Vec<(u32, u32)> = (0..n * n).map(|k| (k % n, k / n)).collect();
        let (p, _) = Pattern::from_entries(n as usize, &entries);
        let a: Vec<f64> = entries.iter().map(|&(i, j)| if i == j { 200.0 } else { 1.0 / (1 + i + 2 * j) as f64 }).collect();
        let sym = Symbolic::analyze(&p, None, &Settings::default()).unwrap();
        let mut f = Columns::default();
        f.clear(n as usize);
        let matrix = Arranged { pattern: &p, values: &a, order: sym.order(), stages: sym.stages() };
        Pivoting::default().choose(matrix, 1e-3, f64::INFINITY, &mut f).unwrap();
        let mut plan = Plan::default();
        plan.build(&p, sym.order(), sym.stages(), &f);
        spoil(&plan, &p, &a, Some(&[0, 13, 31, 32, 50, 63, 64, 95]), &real, &mut seen);

        // Single pivots have a loop of their own for each size up to 8. Fronts look
        // at their rows of U 32 columns at a time.
        for (seen, wide) in [(&seen, 64), (&seen_complex, 0)] {
            assert!((0..=9).all(|below| seen.outside.contains(&(false, below))), "{:?}", seen.outside);
            assert!(seen.outside.iter().any(|s| s.0) && seen.widest > wide, "{:?}, {}", seen.outside, seen.widest);
            assert!(seen.inside.contains(&2) && seen.inside.contains(&9), "{:?}", seen.inside);
            assert!(seen.planted > 10_000, "{}", seen.planted);
        }
    }

    /// The kernels rely on this when they skip some checks.
    #[test]
    fn nothing_is_subtracted_from_a_fresh_pivot_or_its_row_and_column() {
        let mut fresh = 0;
        for seed in 0..60 {
            let n = [3, 20, 60][seed as usize % 3];
            for cost in COSTS {
                let (.., plan) = random_plan::<f64>(cost, n, seed, &mut Rng::new(seed), |re, _| re);
                let changed: BTreeSet<u32> = plan.to.iter().copied().collect();
                for g in &plan.groups {
                    let parts = [(g.first, 1), (g.l, g.below), (g.u, g.right)];
                    for (start, each) in parts {
                        assert!((start..start + g.fresh * each).all(|slot| !changed.contains(&slot)));
                    }
                    fresh += g.fresh;
                }
            }
        }
        assert!(fresh > 1000, "{fresh}");
    }

    /// One pivot of an elimination without any exchange.
    struct Step {
        pivot: f64,
        /// Sizes of the multipliers.
        multipliers: Vec<f64>,
        /// Entries to the right of the pivot, up to the end of the stage.
        right: Vec<f64>,
    }

    fn eliminate_dense(p: &Pattern, a: &[f64], plan: &Plan) -> Vec<Step> {
        let n = p.n();
        let mut m = vec![vec![0.0; n]; n];
        for (j, &col) in plan.order.col.iter().enumerate() {
            for e in p.col(col as usize) {
                m[plan.order.row_place[p.row_idx()[e] as usize] as usize][j] = a[e];
            }
        }
        let mut steps = vec![];
        for stage in &plan.stages {
            let last = &plan.groups[stage.groups.1 as usize - 1];
            let end = (last.first + last.count * last.width) as usize;
            for k in steps.len()..end {
                let pivot_row = m[k].clone();
                let mut multipliers = vec![];
                for row in &mut m[k + 1..end] {
                    let l = row[k] / pivot_row[k];
                    multipliers.push(l.abs());
                    row.iter_mut().zip(&pivot_row).for_each(|(x, y)| *x -= l * y);
                }
                steps.push(Step { pivot: pivot_row[k], multipliers, right: pivot_row[k + 1..end].to_vec() });
            }
        }
        steps
    }

    /// Compare every alarm of the kernels, and the verdict on it, with a plain dense
    /// elimination.
    #[test]
    fn entries_that_grow_are_found_wherever_they_are() {
        let mut count = [0; 8];
        for seed in 0..1000 {
            let n = [3, 20, 60, 100][seed as usize % 4];
            for cost in COSTS {
                let mut r = Rng::new(seed);
                let (p, mut a, _, plan) = random_plan::<f64>(cost, n, seed, &mut r, |re, _| re);
                // Entries of very different size and low limits make plenty of cases of
                // all kinds.
                a.iter_mut().for_each(|a| *a *= 10f64.powf(-3.0 * r.unit()));
                let limit = if seed % 3 == 0 { 10f64.powf(3.0 * r.unit()) } else { 1.0 + r.unit() };
                let steps = eliminate_dense(&p, &a, &plan);
                let top = |place: usize| largest(&a[p.col(plan.order.col[place] as usize)]);
                let most = |k: usize| steps[k].multipliers.iter().copied().fold(1.0, f64::max);
                let itself = |k: usize| most(k) * steps[k].pivot.abs() > limit * top(k);
                // Whether entries in some columns to the right have grown too much.
                let others = |k: usize, among: std::ops::Range<usize>| {
                    among.into_iter().any(|j| most(k) * steps[k].right[j - k - 1].abs() > limit * top(j))
                };
                let end = |k: usize| k + 1 + steps[k].right.len();
                let is_unsafe = |k: usize| itself(k) || others(k, k + 1..end(k));

                // As if these entries had been the largest ones some time ago.
                let mut references = References::default();
                plan.refer(&mut references, &p, &a);
                if seed % 2 == 0 {
                    for (own, &col) in references.own.iter_mut().zip(&plan.order.col) {
                        let entries = p.col(col as usize);
                        *own = (entries.start + (entries.len() as f64 * r.unit()) as usize) as u32;
                    }
                    for (right, &place) in references.right.iter_mut().zip(&plan.cols) {
                        *right = references.own[place as usize];
                    }
                }
                let alarming = |k: usize, fresh: bool, references: &References| {
                    let sum = 1.0 + steps[k].multipliers.iter().sum::<f64>();
                    let exceeds = |x: f64, j: usize| sum * x.abs() > limit * a[references.own[j] as usize].abs();
                    if fresh {
                        return sum > limit;
                    }
                    exceeds(steps[k].pivot, k) || (k + 1..end(k)).any(|j| exceeds(steps[k].right[j - k - 1], j))
                };

                let mut v = vec![0.0; plan.len];
                plan.load(&a, &mut v);
                let (mut from, mut found) = (0, None);
                while from < plan.groups.len() && found.is_none() {
                    let stopped = plan.eliminate(&mut v, from, limit, &references, &a);
                    let end = stopped.map_or(plan.groups.len(), |g| g + 1);
                    for (number, g) in plan.groups.iter().enumerate().take(end).skip(from) {
                        let places = g.first as usize..(g.first + g.count * g.width) as usize;
                        // Only the loops for a fixed size make use of this.
                        let fresh = g.first as usize..if g.below <= 8 { (g.first + g.fresh) as usize } else { 0 };
                        let alarm = places.clone().any(|k| alarming(k, fresh.contains(&k), &references));
                        assert_eq!(alarm, stopped == Some(number), "group {number}, seed {seed}");
                        let first = places.clone().find(|&k| is_unsafe(k));
                        assert!(alarm || first.is_none(), "group {number}, seed {seed}");
                        if !alarm {
                            continue;
                        }
                        found = plan.first_unsafe(number, &v, limit, &p, &a);
                        assert_eq!(found, first, "group {number}, seed {seed}");
                        let large = |e: u32, place: usize| a[e as usize].abs() == top(place);
                        let own = |references: &References| places.clone().all(|k| large(references.own[k], k));
                        if found.is_none() {
                            count[0] += own(&references) as usize;
                            count[1] += !own(&references) as usize;
                            plan.renew(&mut references, number, &p, &a);
                            let right = g.cols as usize..(g.cols + g.count * g.right) as usize;
                            assert!(own(&references));
                            assert!(right.into_iter().all(|q| large(references.right[q], plan.cols[q] as usize)));
                        }
                    }
                    from = end;
                }
                let Some(place) = found else { continue };
                let g = &plan.groups[from - 1];
                let k = g.locate(place).1;
                let front = place + 1..place - k + g.width as usize;
                count[2] += (g.width == 1) as usize;
                count[3] += (k > 0) as usize;
                count[4] += !others(place, place + 1..end(place)) as usize;
                let outside = front.end..end(place);
                count[5] += (others(place, front.clone()) && !itself(place) && !others(place, outside)) as usize;
                count[6] += (g.width > 1 && !others(place, front.clone()) && !itself(place)) as usize;
                count[7] += (most(place) < limit) as usize;
            }
        }
        let what = [
            "harmless with good references",
            "harmless, but the references were too small",
            "single pivot",
            "not the first pivot of a front",
            "only the pivot itself has grown",
            "only entries inside the front have grown",
            "only entries outside the front have grown",
            "no multiplier as large as the growth",
        ];
        for (what, count) in what.iter().zip(count) {
            assert!(count >= 20, "{what}: {count}");
        }
    }

    #[test]
    fn a_dense_matrix_is_cut_into_wide_fronts() {
        let n = 100;
        let entries: Vec<(u32, u32)> = (0..n * n).map(|k| (k % n, k / n)).collect();
        let (p, _) = Pattern::from_entries(n as usize, &entries);
        let a: Vec<f64> = entries.iter().map(|&(i, j)| if i == j { 200.0 } else { 1.0 / (1 + i + 2 * j) as f64 }).collect();
        let sym = Symbolic::analyze(&p, None, &Settings::default()).unwrap();
        let mut f = Columns::default();
        f.clear(n as usize);
        let matrix = Arranged { pattern: &p, values: &a, order: sym.order(), stages: sym.stages() };
        Pivoting::default().choose(matrix, 1e-3, f64::INFINITY, &mut f).unwrap();
        let mut plan = Plan::default();
        plan.build(&p, sym.order(), sym.stages(), &f);
        assert_eq!((plan.groups[0].width, plan.groups[0].right), (MAX_WIDTH, n - MAX_WIDTH));
        assert!(plan.groups.iter().filter(|g| g.width > 1).map(|g| g.width).sum::<u32>() > 80);

        // One multiplier of 5 does no harm where entries are small. In one column at a
        // time they are not.
        let at = |row: usize, col: usize| plan.order.col[col] as usize * n as usize + plan.order.row[row] as usize;
        let mut references = References::default();
        let mut v = vec![0.0; plan.len];
        for row in [0, 13, 31] {
            let mut changed = a.clone();
            changed[at(70, row)] = 1000.0;
            plan.refer(&mut references, &p, &changed);
            plan.load(&changed, &mut v);
            assert_eq!(plan.eliminate(&mut v, 0, 4.0, &references, &changed), None);
            for col in MAX_WIDTH as usize..n as usize {
                let mut changed = changed.clone();
                changed[at(row, col)] = 1000.0;
                plan.refer(&mut references, &p, &changed);
                plan.load(&changed, &mut v);
                assert_eq!(plan.eliminate(&mut v, 0, 4.0, &references, &changed), Some(0));
                assert_eq!(plan.first_unsafe(0, &v, 4.0, &p, &changed), Some(row));
            }
        }
    }
}
