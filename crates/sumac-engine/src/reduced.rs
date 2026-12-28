/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The matrix of a time step with the unknowns inside devices left out.
//!
//! A transistor brings several nodes that nothing else touches. Eliminating them
//! device by device, many at a time and on all threads, leaves a far smaller
//! matrix to the solver. This is ordinary Gaussian elimination in another order,
//! so the solutions are the same up to rounding.

use crate::equations::{members, pieces, with_lanes, Equations, Gather, Lanes, Shared, Values, Workspace, SMALL};
use crate::few::{are_few, Inside};
use crate::fixed::{with_pattern, Fixed};
use crate::joined::Joined;
use crate::pool::Pool;
use sumac_device::{Topology, Unknown, UnknownKind};
use sumac_sparse::Pattern;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Elimination of the private unknown `k`. Positions are places in the local
/// matrix.
struct Pivot {
    k: usize,
    diagonal: usize,
    /// (row, position) in the pivot's column, (column, position) in its row.
    below: Vec<(usize, usize)>,
    right: Vec<(usize, usize)>,
    /// Positions that change, `right` varying fastest.
    target: Vec<usize>,
}

/// How to eliminate the private unknowns of the instances of one batch.
struct Plan {
    n: usize,
    n_outer: usize,
    /// Places in the local matrix, fill included.
    size: usize,
    /// Position of each Jacobian entry.
    entry: Vec<usize>,
    pivots: Vec<Pivot>,
    /// (row, column, position) of what is left between the outer unknowns.
    left: Vec<(usize, usize, usize)>,
    /// Numbers per instance that describe the elimination: for each pivot its
    /// inverse, the factors for the rows below and its own row.
    factors: usize,
}

impl Plan {
    fn new(t: &Topology, n_private: usize) -> Plan {
        let (n, n_outer) = (t.n_local, t.n_local - n_private);
        let mut at: Vec<Option<usize>> = vec![None; n * n];
        let mut size = 0;
        let mut place = |at: &mut Vec<Option<usize>>, r: usize, c: usize| {
            *at[r * n + c].get_or_insert_with(|| {
                size += 1;
                size - 1
            })
        };
        let entry = t.jacobian.iter().map(|&(r, c)| place(&mut at, r as usize, c as usize)).collect();
        let mut waiting: Vec<bool> = vec![true; n];
        let mut pivots = Vec::new();
        for _ in 0..n_private {
            let column = |at: &[Option<usize>], k: usize| -> Vec<(usize, usize)> {
                (0..n).filter(|&r| r != k && waiting[r]).filter_map(|r| Some((r, at[r * n + k]?))).collect()
            };
            let row = |at: &[Option<usize>], k: usize| -> Vec<(usize, usize)> {
                (0..n).filter(|&c| c != k && waiting[c]).filter_map(|c| Some((c, at[k * n + c]?))).collect()
            };
            // The one that causes the least work goes first.
            let candidates = (n_outer..n).filter(|&k| waiting[k]);
            let k = candidates.min_by_key(|&k| column(&at, k).len() * row(&at, k).len()).unwrap();
            let (below, right) = (column(&at, k), row(&at, k));
            let diagonal = place(&mut at, k, k);
            let mut target = Vec::new();
            for &(r, _) in &below {
                for &(c, _) in &right {
                    target.push(place(&mut at, r, c));
                }
            }
            waiting[k] = false;
            pivots.push(Pivot { k, diagonal, below, right, target });
        }
        let outer = (0..n_outer).flat_map(|r| (0..n_outer).map(move |c| (r, c)));
        let left = outer.filter_map(|(r, c)| Some((r, c, at[r * n + c]?))).collect();
        let factors = pivots.iter().map(|p| 1 + p.below.len() + p.right.len()).sum();
        Plan { n, n_outer, size, entry, pivots, left, factors }
    }
    /// Whether this is the plan that the compiler has made for a known pattern. The entries are the same
    /// ([`Fixed::of`]), so with the same order of the pivots all that follows from them is as well.
    fn is(&self, fixed: Fixed) -> bool {
        fixed.pattern().is_some_and(|p| {
            let size = (self.n, self.n_outer, self.factors) == (p.n, p.n - p.n_private, p.factors);
            size && self.pivots.iter().map(|v| v.k).eq(p.order()) && self.left.iter().map(|&(r, c, _)| (r, c)).eq(p.left())
        })
    }
}

/// Where one batch's numbers start.
#[derive(Clone, Copy, Default)]
struct Start {
    a: usize,
    r: usize,
    factors: usize,
    own: usize,
}

/// Row and column `k` of the matrix belong to `unknown[k]`.
pub(crate) struct Reduced {
    pub pattern: Pattern,
    pub unknown: Vec<Unknown>,
    g0: Vec<f64>,
    c0: Vec<f64>,
    plans: Vec<Plan>,
    /// The known pattern of each batch whose plan is the one that the compiler has made.
    fixed: Vec<Fixed>,
    starts: Vec<Start>,
    matrix: Gather,
    rows: Gather,
    entry_pieces: Vec<Range<usize>>,
    /// What each instance contributes after elimination, how its private
    /// unknowns were eliminated, and what was then left of their equations.
    a: Vec<f64>,
    r: Vec<f64>,
    factors: Vec<f64>,
    own: Vec<f64>,
    /// No device has private unknowns: there is nothing to eliminate.
    whole: bool,
    /// The same elimination for a circuit of a few devices.
    few: Option<Inside>,
    /// What the private unknowns of these add to a right-hand side goes there without a sum in `r`.
    direct: bool,
    /// The local matrices of these.
    local: Vec<f64>,
    /// The large capacitors, if there are any, and the matrix without them. `pattern` is then that
    /// of the matrix with them.
    joined: Option<(Joined, Vec<f64>)>,
}

impl Reduced {
    pub fn new(eq: &Equations) -> Reduced {
        let sys = &eq.sys;
        let mut inside = vec![false; sys.len()];
        for t in sys.batches.iter().map(|b| b.topology()) {
            for local in t.index.chunks_exact(t.n_local) {
                local[t.n_local - t.n_private..].iter().for_each(|&u| inside[u as usize] = true);
            }
        }
        let rows_of_sources = sys.sources.iter().flat_map(|s| &s.rows).map(|r| r.0);
        let touched = sys.stamps.iter().flat_map(|s| [s.row, s.col]).chain(rows_of_sources);
        touched.for_each(|u| assert!(!inside[u as usize], "something reaches inside a device: {}", sys.name(u)));

        let unknown: Vec<Unknown> = (1..sys.len() as Unknown).filter(|&u| !inside[u as usize]).collect();
        let mut place = vec![None; sys.len()];
        unknown.iter().enumerate().for_each(|(k, &u)| place[u as usize] = Some(k as u32));
        let n = unknown.len();

        let is_voltage = |k: &u32| sys.kind(unknown[*k as usize]) == UnknownKind::Voltage;
        let mut entries: Vec<(u32, u32)> = (0..n as u32).filter(is_voltage).map(|k| (k, k)).collect();
        let n_diagonal = entries.len();
        entries.extend(sys.stamps.iter().map(|s| (place[s.row as usize].unwrap(), place[s.col as usize].unwrap())));
        let n_linear = entries.len();
        let plans: Vec<Plan> = sys.batches.iter().map(|b| Plan::new(b.topology(), b.topology().n_private)).collect();
        let (mut starts, mut end) = (Vec::new(), Start::default());
        let (mut sources, mut row_pairs) = (Vec::new(), Vec::new());
        let mut few = are_few(sys).then(Inside::default);
        // Where the entries that are left are in the local matrices of a few devices.
        let mut left = Vec::new();
        // Where a device has one private unknown, each of its equations outside gets one number of it,
        // and it is the same whether that is first subtracted from zero.
        let direct = plans.iter().all(|p| p.pivots.len() <= 1);
        for (b, p) in sys.batches.iter().zip(&plans) {
            let (t, w) = (b.topology(), b.topology().block);
            starts.push(end);
            for (i, local) in t.index.chunks_exact(t.n_local).enumerate() {
                let at = |start: usize, fields: usize, k: usize| (start + (i / w * fields + k) * w + i % w) as u32;
                let first = few.as_mut().map_or(0, |few| few.room(p.size));
                for (e, &(r, c, here)) in p.left.iter().enumerate() {
                    if let (Some(r), Some(c)) = (place[local[r] as usize], place[local[c] as usize]) {
                        entries.push((r, c));
                        sources.push(at(end.a, p.left.len(), e));
                        left.push(first + here);
                    }
                }
                for (k, &u) in local[..p.n_outer].iter().enumerate().filter(|_| !p.pivots.is_empty()) {
                    if let Some(r) = place[u as usize] {
                        row_pairs.push((r, at(end.r, p.n_outer, k)));
                    }
                }
                let Some(few) = &mut few else { continue };
                let jl = t.jacobian_layout();
                for (e, &to) in p.entry.iter().enumerate() {
                    few.entry(eq.places[starts.len() - 1].jacobian + jl.at(i, e), first + to, !b.never_stores(e));
                }
                (0..p.size).filter(|at| !p.entry.contains(at)).for_each(|at| few.filled(first + at));
                for (k, v) in p.pivots.iter().enumerate() {
                    let own = |k: usize| at(end.own, p.pivots.len(), k) as usize;
                    let below = || v.below.iter().map(|&(row, at)| (first + at, row));
                    let to = |row: usize| match direct {
                        true => place[local[row] as usize].map(|r| r as usize),
                        false => Some(at(end.r, p.n_outer, row) as usize),
                    };
                    let outer = below().filter(|b| b.1 < p.n_outer).filter_map(|(f, row)| Some((f, to(row)?)));
                    // Nobody asks what an equation of ground gets.
                    let counts = |row: usize| row >= p.n_outer || to(row).is_some();
                    let targets = v.below.iter().zip(v.target.chunks(v.right.len().max(1))).filter(|(b, _)| counts(b.0));
                    let targets = targets.flat_map(|(_, targets)| targets.iter().map(|t| first + t));
                    let pivot = |row: usize| p.pivots.iter().position(|v| v.k == row).expect("it is eliminated later");
                    let inner = below().filter(|b| b.1 >= p.n_outer).map(|(f, row)| (f, own(pivot(row))));
                    let right = v.right.iter().map(|&(col, at)| (first + at, local[col] as usize));
                    few.add((local[v.k], own(k), first + v.diagonal), outer, inner, right, targets);
                }
            }
            let blocks = t.n_blocks() * w;
            end.a += blocks * p.left.len();
            end.r += blocks * p.n_outer;
            end.factors += blocks * p.factors;
            end.own += blocks * p.pivots.len();
        }
        let (pattern, slot) = Pattern::from_entries(n, &entries);
        let (mut g0, mut c0) = (vec![0.0; pattern.nnz()], vec![0.0; pattern.nnz()]);
        for (s, &k) in sys.stamps.iter().zip(&slot[n_diagonal..n_linear]) {
            g0[k as usize] += s.g;
            c0[k as usize] += if eq.links.holds(s.element) { 0.0 } else { s.c };
        }
        let pairs: Vec<(u32, u32)> = slot[n_linear..].iter().copied().zip(sources).collect();
        let matrix = Gather::new(pattern.nnz(), &pairs);
        let entry_pieces = pieces(0..pattern.nnz(), |k| (1 + matrix.of(k).len()) as f64);
        if let Some(few) = &mut few {
            left.iter().zip(&slot[n_linear..]).for_each(|(&from, &to)| few.left(from, to as usize));
        }
        let joined = (!eq.links.is_empty()).then(|| {
            let joined = Joined::new(&pattern, &eq.links, |u| place[u as usize].map(|p| p as usize), false);
            (joined, vec![0.0; pattern.nnz()])
        });
        let pattern = joined.as_ref().map_or(pattern, |j| j.0.pattern.clone());
        Reduced {
            joined,
            pattern,
            unknown,
            g0,
            c0,
            fixed: eq.compiled.iter().zip(&plans).map(|(c, p)| if p.is(c.fixed) { c.fixed } else { Fixed::No }).collect(),
            plans,
            starts,
            matrix,
            rows: Gather::new(n, &row_pairs),
            entry_pieces,
            a: vec![0.0; end.a],
            r: vec![0.0; end.r],
            factors: vec![0.0; end.factors],
            own: vec![0.0; end.own],
            local: vec![0.0; few.as_ref().map_or(0, Inside::places)],
            whole: sys.batches.iter().all(|b| b.topology().n_private == 0),
            few,
            direct,
        }
    }

    /// Form `G + alpha C` from the devices' derivatives in `v` and eliminate;
    /// `a` receives the matrix that is left. Returns false if the matrix is
    /// singular inside a device.
    pub fn matrix(&mut self, eq: &Equations, v: &Values, alpha: f64, a: &mut [f64], pool: &mut Pool) -> bool {
        if let Some(few) = &self.few {
            let plain = self.joined.as_mut().map(|j| &mut j.1);
            let into = plain.map_or(&mut *a, |plain| &mut plain[..]);
            for (out, (g, c)) in into.iter_mut().zip(self.g0.iter().zip(&self.c0)) {
                *out = g + alpha * c;
            }
            if !few.eliminate(&v.slopes.j, &v.slopes.jc, alpha, &mut self.local, into) {
                return false;
            }
            if let Some((joined, plain)) = &self.joined {
                joined.matrix(plain, alpha, None, a);
            }
            return true;
        }
        let singular = AtomicBool::new(false);
        let (out_a, out_factors) = (Shared::new(&mut self.a), Shared::new(&mut self.factors));
        let work = pool.counter(eq.device_pieces.len());
        pool.run(&|| {
            while let Some(k) = work.take() {
                let (batch, ref blocks) = eq.device_pieces[k];
                let (t, at) = (eq.sys.batches[batch].topology(), eq.places[batch]);
                let (p, start) = (&self.plans[batch], self.starts[batch]);
                for b in blocks.clone() {
                    let part = |start: usize, fields: usize| start + b * fields * t.block..start + (b + 1) * fields * t.block;
                    let from = part(at.jacobian, p.entry.len());
                    // SAFETY: pieces never overlap, and each is taken once.
                    let (a, factors) = unsafe {
                        (out_a.part_mut(part(start.a, p.left.len())), out_factors.part_mut(part(start.factors, p.factors)))
                    };
                    let live = members(t, b).len();
                    let (j, jc) = (&v.slopes.j[from.clone()], &v.slopes.jc[from]);
                    let good = with_pattern!(self.fixed[batch], fixed::eliminate(live, j, jc, alpha, a, factors), {
                        with_lanes!(t.block, eliminate(p, live, j, jc, alpha, a, factors))
                    });
                    if !good {
                        singular.store(true, Relaxed);
                    }
                }
            }
        });
        if singular.into_inner() {
            return false;
        }
        let plain = self.joined.as_mut().map(|j| std::mem::take(&mut j.1));
        if let Some(mut plain) = plain {
            self.sum(alpha, &mut plain, pool);
            let joined = self.joined.as_mut().expect("it has just been there");
            joined.0.matrix(&plain, alpha, None, a);
            joined.1 = plain;
        } else {
            self.sum(alpha, a, pool);
        }
        true
    }

    /// Add up what linear elements and devices contribute.
    fn sum(&self, alpha: f64, a: &mut [f64], pool: &mut Pool) {
        let a = Shared::new(a);
        let sums = self.matrix.with(&self.a);
        let entries = pool.counter(self.entry_pieces.len());
        pool.run(&|| {
            while let Some(k) = entries.take() {
                let piece = self.entry_pieces[k].clone();
                // SAFETY: as above.
                for (k, out) in piece.clone().zip(unsafe { a.part_mut(piece) }) {
                    let first = self.g0[k] + alpha * self.c0[k];
                    *out = sums.onto(k, first);
                }
            }
        });
    }

    /// Turn a right-hand side for all unknowns into one for those that are left.
    pub fn reduce(&mut self, eq: &Equations, full: &[f64], out: &mut [f64], pool: &mut Pool) {
        self.gather(eq, full, out, pool);
        if let Some((joined, _)) = &self.joined {
            joined.right(out, None);
        }
    }
    fn gather(&mut self, eq: &Equations, full: &[f64], out: &mut [f64], pool: &mut Pool) {
        assert!(full.len() == eq.len());
        if self.whole {
            for (out, &u) in out.iter_mut().zip(&self.unknown) {
                *out = full[u as usize];
            }
            return;
        }
        if let Some(few) = &self.few {
            if self.direct {
                for (out, &u) in out.iter_mut().zip(&self.unknown) {
                    *out = full[u as usize];
                }
                return few.forward(full, &self.local, out, &mut self.own);
            }
            self.r.fill(0.0);
            few.forward(full, &self.local, &mut self.r, &mut self.own);
        } else {
            self.gather_blocks(eq, full, pool);
        }
        let sums = self.rows.with(&self.r);
        for (k, (out, &u)) in out.iter_mut().zip(&self.unknown).enumerate() {
            *out = sums.onto(k, full[u as usize]);
        }
    }
    fn gather_blocks(&mut self, eq: &Equations, full: &[f64], pool: &mut Pool) {
        let (out_r, out_own) = (Shared::new(&mut self.r), Shared::new(&mut self.own));
        let work = pool.counter(eq.device_pieces.len());
        pool.run(&|| {
            while let Some(k) = work.take() {
                let (batch, ref blocks) = eq.device_pieces[k];
                let (t, p, start) = (eq.sys.batches[batch].topology(), &self.plans[batch], self.starts[batch]);
                if p.pivots.is_empty() {
                    continue;
                }
                let part = |start: usize, fields: usize| start + blocks.start * fields * t.block..start + blocks.end * fields * t.block;
                let factors = &self.factors[part(start.factors, p.factors)];
                // SAFETY: pieces never overlap, and each is taken once.
                let (r, own) = unsafe { (out_r.part_mut(part(start.r, p.n_outer)), out_own.part_mut(part(start.own, p.pivots.len()))) };
                if self.fixed[batch] == Fixed::No {
                    with_lanes!(t.block, forward(p, t, blocks.clone(), full, factors, r, own));
                    continue;
                }
                let (nf, nr, no) = (p.factors * t.block, p.n_outer * t.block, p.pivots.len() * t.block);
                for (k, block) in blocks.clone().enumerate() {
                    let index = eq.compiled[batch].index(block);
                    let (r, own) = (&mut r[k * nr..][..nr], &mut own[k * no..][..no]);
                    // SAFETY: `Equations::new` has checked that the unknowns are below the length of `full`,
                    // which `gather` has.
                    unsafe { with_pattern!(self.fixed[batch], fixed::forward(index, full, &factors[k * nf..][..nf], r, own), unreachable!()) };
                }
            }
        });
    }

    /// The unknown that the matrix has in this column, if the voltages are `full`. `u` is what stands there
    /// without large capacitors.
    pub fn counted(&self, full: &[f64], col: usize, u: Unknown) -> f64 {
        let above = self.joined.as_ref().and_then(|j| j.0.above(col));
        full[u as usize] - above.map_or(0.0, |other| full[self.unknown[other] as usize])
    }

    /// Spread the solution for the unknowns that are left over all unknowns.
    /// `reduce` must have prepared its right-hand side.
    pub fn expand(&self, eq: &Equations, left: &mut [f64], full: &mut [f64], pool: &mut Pool) {
        if let Some((joined, _)) = &self.joined {
            joined.back(left);
        }
        full[0] = 0.0;
        for (&u, &d) in self.unknown.iter().zip(&*left) {
            full[u as usize] = d;
        }
        if self.whole {
            return;
        }
        if let Some(few) = &self.few {
            return few.backward(&self.local, &self.own, full);
        }
        self.expand_blocks(eq, full, pool);
    }
    fn expand_blocks(&self, eq: &Equations, full: &mut [f64], pool: &mut Pool) {
        assert!(full.len() == eq.len());
        let full = Shared::new(full);
        let work = pool.counter(eq.device_pieces.len());
        pool.run(&|| {
            while let Some(k) = work.take() {
                let (batch, ref blocks) = eq.device_pieces[k];
                let (t, p, start) = (eq.sys.batches[batch].topology(), &self.plans[batch], self.starts[batch]);
                if p.pivots.is_empty() {
                    continue;
                }
                let part = |start: usize, fields: usize| start + blocks.start * fields * t.block..start + blocks.end * fields * t.block;
                let factors = &self.factors[part(start.factors, p.factors)];
                let own = &self.own[part(start.own, p.pivots.len())];
                if self.fixed[batch] == Fixed::No {
                    // SAFETY: a private unknown belongs to one instance, and the
                    // others are only read.
                    unsafe { with_lanes!(t.block, backward(p, t, blocks.clone(), factors, own, &full)) }
                    continue;
                }
                let (nf, no) = (p.factors * t.block, p.pivots.len() * t.block);
                for (k, block) in blocks.clone().enumerate() {
                    let index = eq.compiled[batch].index(block);
                    // SAFETY: as above, and `Equations::new` has checked that the unknowns are below the
                    // length of `full`.
                    unsafe { with_pattern!(self.fixed[batch], fixed::backward(index, &factors[k * nf..][..nf], &own[k * no..][..no], full.first()), unreachable!()) };
                }
            }
        });
    }
}

/// A local matrix with no more places than this needs no memory from the heap: that of a transistor
/// with four unknowns outside and two of its own.
const PLACES: usize = 36;

/// Form the local matrix `j + alpha jc` of each instance in one block and
/// eliminate its private unknowns. Returns false if one of the first `live`
/// instances has no pivot.
fn eliminate<const W: usize>(
    p: &Plan,
    live: usize,
    j: &[f64],
    jc: &[f64],
    alpha: f64,
    a: &mut [f64],
    factors: &mut [f64],
) -> bool {
    let mut room = Workspace::<W, PLACES>::new();
    let m = room.zeros(p.size);
    for ((&at, g), c) in p.entry.iter().zip(j.as_chunks::<W>().0).zip(jc.as_chunks::<W>().0) {
        m[at] = std::array::from_fn(|l| g[l] + alpha * c[l]);
    }
    let (keep, a) = (factors.as_chunks_mut::<W>().0, a.as_chunks_mut::<W>().0);
    assert!(keep.len() == p.factors && a.len() == p.left.len());
    let mut k = 0;
    let mut ok = true;
    // SAFETY: `Plan::new` gives every place in the local matrix out itself, counts them in `size`,
    // and counts in `factors` what is kept here.
    unsafe {
        for v in &p.pivots {
            let pivot = m.get_unchecked(v.diagonal);
            let inverse: [f64; W] = std::array::from_fn(|l| 1.0 / pivot[l]);
            ok &= inverse[..live].iter().all(|i| i.is_finite());
            *keep.get_unchecked_mut(k) = inverse;
            k += 1;
            let width = v.right.len();
            for (i, &(_, at)) in v.below.iter().enumerate() {
                let from = m.get_unchecked(at);
                let factor: [f64; W] = std::array::from_fn(|l| from[l] * inverse[l]);
                for (c, &(_, up)) in v.right.iter().enumerate() {
                    let up = *m.get_unchecked(up);
                    let target = m.get_unchecked_mut(*v.target.get_unchecked(i * width + c));
                    for l in 0..W {
                        target[l] -= factor[l] * up[l];
                    }
                }
                *keep.get_unchecked_mut(k) = factor;
                k += 1;
            }
            for &(_, up) in &v.right {
                *keep.get_unchecked_mut(k) = *m.get_unchecked(up);
                k += 1;
            }
        }
        for (out, &(_, _, at)) in a.iter_mut().zip(&p.left) {
            *out = *m.get_unchecked(at);
        }
    }
    ok
}

/// Do the same to a right-hand side. `out` receives what the private equations
/// add to the outer ones, `own` what is left of them, in the order of the pivots.
fn forward<const W: usize>(
    p: &Plan,
    t: &Topology,
    blocks: Range<usize>,
    full: &[f64],
    factors: &[f64],
    out: &mut [f64],
    own: &mut [f64],
) {
    let (no, np) = (p.n_outer, p.pivots.len());
    let (out, own) = (out.as_chunks_mut::<W>().0, own.as_chunks_mut::<W>().0);
    let factors = factors.as_chunks::<W>().0;
    assert!(p.n == t.n_local && factors.len() == blocks.len() * p.factors);
    assert!(out.len() == blocks.len() * no && own.len() == blocks.len() * np);
    let lanes = Lanes::<W>::new(t, &blocks);
    let mut room = Workspace::<W, SMALL>::new();
    let r = room.zeros(p.n);
    out.as_flattened_mut().fill(0.0);
    let mut f = 0;
    for (b, block) in blocks.enumerate() {
        let out = &mut out[b * no..(b + 1) * no];
        // SAFETY: the lengths have just been checked. `Equations::new` has checked that the unknowns
        // are below the length of `full`, and the plan's rows and columns are local numbers.
        unsafe {
            lanes.each(block, no..p.n, |lane, k, u| r.get_unchecked_mut(k)[lane] = *full.get_unchecked(u));
            for (i, v) in p.pivots.iter().enumerate() {
                let rk = *r.get_unchecked(v.k);
                *own.get_unchecked_mut(b * np + i) = rk;
                for (e, &(row, _)) in v.below.iter().enumerate() {
                    let factor = factors.get_unchecked(f + 1 + e);
                    let r = if row < no { out.get_unchecked_mut(row) } else { r.get_unchecked_mut(row) };
                    for l in 0..W {
                        r[l] -= factor[l] * rk[l];
                    }
                }
                f += 1 + v.below.len() + v.right.len();
            }
        }
    }
}

/// Find the private unknowns from the outer ones.
///
/// # Safety
/// Nobody else may use the private unknowns of these instances in `full`, or
/// write to the outer ones.
unsafe fn backward<const W: usize>(
    p: &Plan,
    t: &Topology,
    blocks: Range<usize>,
    factors: &[f64],
    own: &[f64],
    full: &Shared,
) {
    let np = p.pivots.len();
    let (factors, own) = (factors.as_chunks::<W>().0, own.as_chunks::<W>().0);
    assert!(p.n == t.n_local && factors.len() == blocks.len() * p.factors && own.len() == blocks.len() * np);
    let lanes = Lanes::<W>::new(t, &blocks);
    let mut room = Workspace::<W, SMALL>::new();
    let d = room.zeros(p.n);
    for (b, block) in blocks.enumerate() {
        // As in `forward`. `full` checks its places itself.
        lanes.each(block, 0..p.n_outer, |lane, k, u| d.get_unchecked_mut(k)[lane] = full.get(u));
        let mut end = (b + 1) * p.factors;
        for (i, v) in p.pivots.iter().enumerate().rev() {
            let row = end - v.right.len();
            end = row - 1 - v.below.len();
            let inverse = factors.get_unchecked(end);
            let mut sum = *own.get_unchecked(b * np + i);
            for (c, &(column, _)) in v.right.iter().enumerate() {
                let (up, from) = (factors.get_unchecked(row + c), d.get_unchecked(column));
                for l in 0..W {
                    sum[l] -= up[l] * from[l];
                }
            }
            let to = d.get_unchecked_mut(v.k);
            for l in 0..W {
                to[l] = inverse[l] * sum[l];
            }
        }
        lanes.each(block, p.n_outer..p.n, |lane, k, u| full.set(u, d.get_unchecked(k)[lane]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::equations::{Hold, Mode, Way};
    use crate::solver::Solver;
    use sumac_circuit::{Circuit, Device, Kind, ModelCard, ModelKind, Params, GROUND};
    use sumac_device::{lower, Limiting};

    /// What is written out for a known pattern gives the same bits as the general way, whatever the
    /// numbers are, with entries of both zeros among them.
    #[test]
    fn known_patterns_change_no_bit() {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut random = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            match state % 11 {
                0 => 0.0,
                1 => -0.0,
                k => (state >> 11) as f64 / (1u64 << 53) as f64 * [1e-6, 1.0, 1e3][k as usize % 3] - 1e-7,
            }
        };
        let same = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan());
        for (fixed, live) in [Fixed::Five, Fixed::Two].into_iter().flat_map(|f| (1..=4).map(move |l| (f, l))).cycle().take(4000) {
            let p = fixed.pattern().unwrap();
            // Each transistor has unknowns of its own inside, and may share those outside.
            let n_outer = p.n - p.n_private;
            let local = |i: usize| (0..p.n).map(move |k| if k < n_outer { ((i * k) % 5) as u32 } else { (5 + i * p.n + k) as u32 });
            let index: Vec<u32> = (0..live).flat_map(local).collect();
            let t = Topology {
                devices: vec![0; live],
                n_local: p.n,
                n_private: p.n_private,
                index: index.clone(),
                jacobian: p.entries.to_vec(),
                block: 4,
                n_limit: 0,
                n_memory: 0,
                cost_ns: 1.0,
            };
            let plan = Plan::new(&t, p.n_private);
            assert!(plan.is(fixed));
            let mut full_index = index;
            (live..4).for_each(|_| full_index.extend_from_within((live - 1) * p.n..live * p.n));
            let ne = p.entries.len();
            let j: Vec<f64> = (0..ne * 4).map(|_| random()).collect();
            let jc: Vec<f64> = (0..ne * 4).map(|k| if p.stores(k / 4) { 1e-3 * random() } else { 0.0 }).collect();
            let zero = |n: usize| (vec![0.0; n * 4], vec![0.0; n * 4]);
            let (mut a, mut f) = (zero(plan.left.len()), zero(plan.factors));
            let good = eliminate::<4>(&plan, live, &j, &jc, 1e3, &mut a.0, &mut f.0);
            let also = with_pattern!(fixed, fixed::eliminate(live, &j, &jc, 1e3, &mut a.1, &mut f.1), unreachable!());
            assert!(good == also && same(&a.0, &a.1) && same(&f.0, &f.1));
            let full: Vec<f64> = (0..5 + 5 * p.n).map(|_| random()).collect();
            let (mut r, mut own) = (zero(n_outer), zero(p.n_private));
            forward::<4>(&plan, &t, 0..1, &full, &f.0, &mut r.0, &mut own.0);
            // SAFETY: the unknowns are below the length of `full`.
            unsafe { with_pattern!(fixed, fixed::forward(&full_index, &full, &f.0, &mut r.1, &mut own.1), unreachable!()) };
            // What belongs to no transistor is never read again.
            let alive = |v: &[f64]| -> Vec<f64> { v.chunks(4).flat_map(|c| c[..live].to_vec()).collect() };
            assert!(same(&alive(&r.0), &alive(&r.1)) && same(&alive(&own.0), &alive(&own.1)));
            let mut whole = (full.clone(), full.clone());
            // SAFETY: nobody else is here.
            unsafe {
                backward::<4>(&plan, &t, 0..1, &f.0, &own.0, &Shared::new(&mut whole.0));
                with_pattern!(fixed, fixed::backward(&full_index, &f.0, &own.1, whole.1.as_mut_ptr()), unreachable!());
            }
            assert!(same(&whole.0, &whole.1));
            let mut q = zero(p.n);
            crate::equations::move_charges::<4>(&t, 0..1, &jc, &full, &mut q.0);
            // SAFETY: as above.
            unsafe { with_pattern!(fixed, fixed::move_charges(&full_index, &jc, &full, &mut q.1), unreachable!()) };
            assert!(same(&alive(&q.0), &alive(&q.1)));
        }
    }

    /// What is left out and put back solves the whole equations, also where the last block of
    /// devices is not full. A few devices are worked on by lists and more of them by blocks, with the
    /// same bits.
    #[test]
    fn the_unknowns_left_out_solve_the_whole_equations() {
        // Diodes, Gummel-Poon transistors, VBIC transistors that stay cold and that heat themselves, MOSFETs of
        // levels 1 to 3, and VDMOS without and with quasi-saturation: so many unknowns inside each.
        const INSIDE: [usize; 9] = [1, 3, 9, 9, 4, 4, 4, 4, 4];
        let mut by_lists = [0; INSIDE.len()];
        let cases = (1..=9).chain([20]).flat_map(|n| (0..INSIDE.len()).flat_map(move |kind| [(n, 1, kind), (n, 4, kind)]));
        for (n, threads, kind) in cases {
            let mut c = Circuit::new("");
            let mut card = Params::default();
            [("is", 1e-14), ("cjo", 2e-12), ("tt", 1e-9), ("rs", 2.0)].iter().for_each(|(name, value)| card.set(name, *value));
            let diode = c.add_model(ModelCard { name: "dm".into(), kind: ModelKind::D, params: card });
            let mut card = Params::default();
            let numbers = [("is", 1e-16), ("cje", 1e-12), ("cjc", 5e-13), ("tf", 1e-10), ("rb", 100.0), ("rc", 20.0), ("re", 1.0)];
            numbers.iter().for_each(|(name, value)| card.set(name, *value));
            let transistor = c.add_model(ModelCard { name: "qm".into(), kind: ModelKind::Npn, params: card });
            let mut vbic = |name: &str, rth: f64| {
                let mut card = Params::default();
                let numbers = [
                    ("level", 4.0), ("rcx", 10.0), ("rci", 40.0), ("rbx", 15.0), ("rbi", 40.0), ("re", 1.0), ("rs", 30.0), ("cje", 4e-14),
                    ("cjc", 2e-14), ("cjep", 3e-14), ("cjcp", 5e-14), ("tf", 1e-11), ("td", 2e-12), ("rth", rth), ("cth", 1e-11),
                ];
                numbers.iter().for_each(|(name, value)| card.set(name, *value));
                c.add_model(ModelCard { name: name.into(), kind: ModelKind::Npn, params: card })
            };
            let (cold, warm) = (vbic("cold", 0.0), vbic("warm", 300.0));
            let classic = [1.0, 2.0, 3.0].map(|level| {
                let numbers = [("level", level), ("tox", 2e-8), ("nsub", 1e16), ("cgso", 1e-10), ("rd", 5.0), ("rs", 4.0), ("rg", 30.0), ("rb", 50.0)];
                let params = numbers.into_iter().collect();
                c.add_model(ModelCard { name: format!("m{level}"), kind: ModelKind::Nmos, params })
            });
            let power = [0.0, 0.5].map(|rq| {
                let numbers = [("vto", 0.3), ("kp", 2.0), ("rd", 0.1), ("rs", 0.05), ("rg", 3.0), ("rb", 0.02), ("cgs", 1e-10), ("cjo", 1e-10)];
                let quasi = [("rq", rq), ("vq", 2.0)].into_iter().filter(|_| rq > 0.0);
                c.add_model(ModelCard { name: format!("vd{rq}"), kind: ModelKind::VdmosN, params: numbers.into_iter().chain(quasi).collect() })
            });
            for k in 0..n {
                let (a, b) = (c.node(&format!("n{k}")), c.node(&format!("n{}", k + 1)));
                let device = match kind {
                    0 => Device::new(format!("d{k}"), Kind::Diode, &[a, b]).with_model(diode),
                    1 => Device::new(format!("q{k}"), Kind::Bjt, &[b, a, GROUND, GROUND]).with_model(transistor),
                    2 => Device::new(format!("q{k}"), Kind::Bjt, &[b, a, GROUND, GROUND]).with_model(cold),
                    4..=6 => {
                        let m = Device::new(format!("m{k}"), Kind::Mosfet, &[b, a, GROUND, GROUND]).with_model(classic[kind - 4]);
                        m.with("l", 1e-6).with("w", 1e-5)
                    }
                    7 | 8 => Device::new(format!("m{k}"), Kind::Mosfet, &[b, a, GROUND]).with_model(power[kind - 7]),
                    _ => {
                        let rise = c.node(&format!("t{k}"));
                        Device::new(format!("q{k}"), Kind::Bjt, &[b, a, GROUND, GROUND, rise]).with_model(warm)
                    }
                };
                c.add(device).unwrap();
                c.add(Device::new(format!("r{k}"), Kind::Resistor, &[b, GROUND]).with("r", 10.0 + k as f64)).unwrap();
            }
            let first = c.node("n0");
            c.add(Device::new("r", Kind::Resistor, &[first, GROUND]).with("r", 50.0)).unwrap();
            let eq = Equations::new(lower(&c, &sumac_models::builders()).unwrap(), Vec::new(), &c.options);
            let (mut v, mut pool) = (eq.values(), Pool::new(threads));
            let x: Vec<f64> = (0..eq.len()).map(|u| if u == 0 { 0.0 } else { 0.7 - 0.05 * u as f64 }).collect();
            let mode = Mode { time: 0.0, charges: true, way: Way::Here, derivatives: true, sums: false, limiting: Limiting::Off, hold: Hold::None, gmin: 0.0 };
            eq.eval(&x, &vec![0.0; eq.len()], mode, &mut v, &mut pool);

            let alpha = 1e9;
            let mut reduced = Reduced::new(&eq);
            assert_eq!(eq.len() - 1 - reduced.unknown.len(), n * INSIDE[kind], "each device has nodes of its own");
            let mut solver = Solver::new(&reduced.pattern);
            assert!(reduced.matrix(&eq, &v, alpha, &mut solver.a, &mut pool));
            solver.factor(&reduced.pattern).unwrap();
            let right: Vec<f64> = (0..eq.len()).map(|u| if u == 0 { 0.0 } else { 1e-3 * (1.0 + (u % 5) as f64) }).collect();
            let (mut rhs, mut found) = (vec![0.0; reduced.unknown.len()], vec![0.0; eq.len()]);
            reduced.reduce(&eq, &right, &mut rhs, &mut pool);
            solver.solve_unchecked(&mut rhs);
            let solution = rhs.clone();
            reduced.expand(&eq, &mut rhs, &mut found, &mut pool);
            if reduced.few.take().is_some() {
                by_lists[kind] += 1;
                let few = solver.a.clone();
                assert!(reduced.matrix(&eq, &v, alpha, &mut solver.a, &mut pool));
                assert_eq!(few, solver.a, "{n} devices");
                let (mut by_blocks, mut full) = (vec![0.0; rhs.len()], vec![0.0; eq.len()]);
                reduced.reduce(&eq, &right, &mut by_blocks, &mut pool);
                solver.solve_unchecked(&mut by_blocks);
                assert_eq!(by_blocks, solution, "{n} devices");
                reduced.expand(&eq, &mut by_blocks, &mut full, &mut pool);
                assert_eq!(full, found, "{n} devices");
            }

            // The whole matrix times that, device by device.
            let (mut sum, mut size) = (vec![0.0; eq.len()], vec![0.0f64; eq.len()]);
            let mut add = |row: Unknown, term: f64| {
                sum[row as usize] += term;
                size[row as usize] += term.abs();
            };
            eq.sys.stamps.iter().for_each(|s| add(s.row, (s.g + alpha * s.c) * found[s.col as usize]));
            for (b, at) in eq.sys.batches.iter().zip(&eq.places) {
                let (t, l) = (b.topology(), b.topology().jacobian_layout());
                for (i, local) in t.index.chunks_exact(t.n_local).enumerate() {
                    for (e, &(r, col)) in t.jacobian.iter().enumerate() {
                        let k = at.jacobian + l.at(i, e);
                        add(local[r as usize], (v.slopes.j[k] + alpha * v.slopes.jc[k]) * found[local[col as usize] as usize]);
                    }
                }
            }
            for u in 1..eq.len() {
                assert!((sum[u] - right[u]).abs() <= 1e-12 * size[u].max(right[u]), "{n} devices, unknown {u}: {:e} for {:e}", sum[u], right[u]);
            }
        }
        assert!(by_lists[0] > by_lists[1] && by_lists.iter().all(|&n| n > 0), "{by_lists:?}");
    }
}
