/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The matrix of a time step with the unknowns inside devices left out.
//!
//! A transistor brings several nodes that nothing else touches. Eliminating them
//! device by device, many at a time and on all threads, leaves a far smaller
//! matrix to the solver. This is ordinary Gaussian elimination in another order,
//! so the solutions are the same up to rounding.

use crate::equations::{members, pieces, with_lanes, Equations, Gather, Shared, Values};
use crate::pool::{Counter, Pool};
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
        for (b, p) in sys.batches.iter().zip(&plans) {
            let (t, w) = (b.topology(), b.topology().block);
            starts.push(end);
            for (i, local) in t.index.chunks_exact(t.n_local).enumerate() {
                let at = |start: usize, fields: usize, k: usize| (start + (i / w * fields + k) * w + i % w) as u32;
                for (e, &(r, c, _)) in p.left.iter().enumerate() {
                    if let (Some(r), Some(c)) = (place[local[r] as usize], place[local[c] as usize]) {
                        entries.push((r, c));
                        sources.push(at(end.a, p.left.len(), e));
                    }
                }
                for (k, &u) in local[..p.n_outer].iter().enumerate().filter(|_| !p.pivots.is_empty()) {
                    if let Some(r) = place[u as usize] {
                        row_pairs.push((r, at(end.r, p.n_outer, k)));
                    }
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
            c0[k as usize] += s.c;
        }
        let pairs: Vec<(u32, u32)> = slot[n_linear..].iter().copied().zip(sources).collect();
        let matrix = Gather::new(pattern.nnz(), &pairs);
        let entry_pieces = pieces(0..pattern.nnz(), |k| (1 + matrix.of(k).len()) as f64);
        Reduced {
            pattern,
            unknown,
            g0,
            c0,
            plans,
            starts,
            matrix,
            rows: Gather::new(n, &row_pairs),
            entry_pieces,
            a: vec![0.0; end.a],
            r: vec![0.0; end.r],
            factors: vec![0.0; end.factors],
            own: vec![0.0; end.own],
            whole: sys.batches.iter().all(|b| b.topology().n_private == 0),
        }
    }

    /// Form `G + alpha C` from the devices' derivatives in `v` and eliminate;
    /// `a` receives the matrix that is left. Returns false if the matrix is
    /// singular inside a device.
    pub fn matrix(&mut self, eq: &Equations, v: &Values, alpha: f64, a: &mut [f64], pool: &mut Pool) -> bool {
        let singular = AtomicBool::new(false);
        let (out_a, out_factors) = (Shared::new(&mut self.a), Shared::new(&mut self.factors));
        let work = Counter::new(eq.device_pieces.len());
        pool.run(&|| {
            let mut local = Vec::new();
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
                    if !with_lanes!(t.block, eliminate(p, live, j, jc, alpha, a, factors, &mut local)) {
                        singular.store(true, Relaxed);
                    }
                }
            }
        });
        if singular.into_inner() {
            return false;
        }
        let a = Shared::new(a);
        let entries = Counter::new(self.entry_pieces.len());
        pool.run(&|| {
            while let Some(k) = entries.take() {
                let piece = self.entry_pieces[k].clone();
                // SAFETY: as above.
                for (k, out) in piece.clone().zip(unsafe { a.part_mut(piece) }) {
                    let first = self.g0[k] + alpha * self.c0[k];
                    *out = self.matrix.of(k).iter().fold(first, |s, &e| s + self.a[e as usize]);
                }
            }
        });
        true
    }

    /// Turn a right-hand side for all unknowns into one for those that are left.
    pub fn reduce(&mut self, eq: &Equations, full: &[f64], out: &mut [f64], pool: &mut Pool) {
        if self.whole {
            for (out, &u) in out.iter_mut().zip(&self.unknown) {
                *out = full[u as usize];
            }
            return;
        }
        let (out_r, out_own) = (Shared::new(&mut self.r), Shared::new(&mut self.own));
        let work = Counter::new(eq.device_pieces.len());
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
                with_lanes!(t.block, forward(p, t, blocks.clone(), full, factors, r, own));
            }
        });
        for (k, (out, &u)) in out.iter_mut().zip(&self.unknown).enumerate() {
            *out = self.rows.of(k).iter().fold(full[u as usize], |s, &e| s + self.r[e as usize]);
        }
    }

    /// Spread the solution for the unknowns that are left over all unknowns.
    /// `reduce` must have prepared its right-hand side.
    pub fn expand(&self, eq: &Equations, left: &[f64], full: &mut [f64], pool: &mut Pool) {
        full[0] = 0.0;
        for (&u, &d) in self.unknown.iter().zip(left) {
            full[u as usize] = d;
        }
        if self.whole {
            return;
        }
        let full = Shared::new(full);
        let work = Counter::new(eq.device_pieces.len());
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
                // SAFETY: a private unknown belongs to one instance, and the
                // others are only read.
                unsafe { with_lanes!(t.block, backward(p, t, blocks.clone(), factors, own, &full)) }
            }
        });
    }
}

/// Form the local matrix `j + alpha jc` of each instance in one block and
/// eliminate its private unknowns. Returns false if one of the first `live`
/// instances has no pivot. `local` is work space.
#[allow(clippy::too_many_arguments)]
fn eliminate<const W: usize>(
    p: &Plan,
    live: usize,
    j: &[f64],
    jc: &[f64],
    alpha: f64,
    a: &mut [f64],
    factors: &mut [f64],
    local: &mut Vec<f64>,
) -> bool {
    local.clear();
    local.resize(p.size * W, 0.0);
    let m = local.as_chunks_mut::<W>().0;
    for ((&at, g), c) in p.entry.iter().zip(j.as_chunks::<W>().0).zip(jc.as_chunks::<W>().0) {
        m[at] = std::array::from_fn(|l| g[l] + alpha * c[l]);
    }
    let mut keep = factors.as_chunks_mut::<W>().0.iter_mut();
    let mut ok = true;
    for v in &p.pivots {
        let pivot = m[v.diagonal];
        let inverse: [f64; W] = std::array::from_fn(|l| 1.0 / pivot[l]);
        ok &= inverse[..live].iter().all(|i| i.is_finite());
        *keep.next().unwrap() = inverse;
        for (i, &(_, at)) in v.below.iter().enumerate() {
            let factor: [f64; W] = std::array::from_fn(|l| m[at][l] * inverse[l]);
            for (&(_, up), &target) in v.right.iter().zip(&v.target[i * v.right.len()..]) {
                let up = m[up];
                for l in 0..W {
                    m[target][l] -= factor[l] * up[l];
                }
            }
            *keep.next().unwrap() = factor;
        }
        for &(_, up) in &v.right {
            *keep.next().unwrap() = m[up];
        }
    }
    for (out, &(_, _, at)) in a.as_chunks_mut::<W>().0.iter_mut().zip(&p.left) {
        *out = m[at];
    }
    ok
}

/// Devices with no more unknowns than this need no memory from the heap.
const SMALL: usize = 24;

fn workspace<'a, const W: usize>(n: usize, near: &'a mut [[f64; W]; SMALL], far: &'a mut Vec<[f64; W]>) -> &'a mut [[f64; W]] {
    if n <= SMALL {
        return &mut near[..n];
    }
    far.resize(n, [0.0; W]);
    far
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
    let (out, own) = (out.as_chunks_mut::<W>().0, own.as_chunks_mut::<W>().0);
    let mut factors = factors.as_chunks::<W>().0;
    let (mut near, mut far) = ([[0.0f64; W]; SMALL], Vec::new());
    let r = workspace(p.n, &mut near, &mut far);
    for (b, block) in blocks.enumerate() {
        r[..p.n_outer].fill([0.0; W]);
        for (lane, index) in members(t, block).enumerate() {
            for k in p.n_outer..p.n {
                r[k][lane] = full[index[k] as usize];
            }
        }
        for (v, own) in p.pivots.iter().zip(&mut own[b * p.pivots.len()..]) {
            let rk = r[v.k];
            *own = rk;
            for (&(row, _), factor) in v.below.iter().zip(&factors[1..]) {
                for l in 0..W {
                    r[row][l] -= factor[l] * rk[l];
                }
            }
            factors = &factors[1 + v.below.len() + v.right.len()..];
        }
        out[b * p.n_outer..(b + 1) * p.n_outer].copy_from_slice(&r[..p.n_outer]);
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
    let (factors, own) = (factors.as_chunks::<W>().0, own.as_chunks::<W>().0);
    let (mut near, mut far) = ([[0.0f64; W]; SMALL], Vec::new());
    let d = workspace(p.n, &mut near, &mut far);
    for (b, block) in blocks.enumerate() {
        for (lane, index) in members(t, block).enumerate() {
            for k in 0..p.n_outer {
                d[k][lane] = full.get(index[k] as usize);
            }
        }
        let mut end = (b + 1) * p.factors;
        for (i, v) in p.pivots.iter().enumerate().rev() {
            let row = &factors[end - v.right.len()..end];
            end -= 1 + v.below.len() + v.right.len();
            let inverse = &factors[end];
            let mut sum = own[b * p.pivots.len() + i];
            for (&(column, _), up) in v.right.iter().zip(row) {
                for l in 0..W {
                    sum[l] -= up[l] * d[column][l];
                }
            }
            for l in 0..W {
                d[v.k][l] = inverse[l] * sum[l];
            }
        }
        for (lane, index) in members(t, block).enumerate() {
            for k in p.n_outer..p.n {
                full.set(index[k] as usize, d[k][lane]);
            }
        }
    }
}
