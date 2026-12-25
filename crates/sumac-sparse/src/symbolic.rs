/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use crate::matching::{self, Matching, NONE};
use crate::ordering::minimum_degree;
use crate::pivoting::{Arranged, Columns, Order, Pivoting};
use crate::scaling::{from_logs, Scaling};
use crate::{blocks, Error, Pattern, Settings};

/// The part of a factorisation shared by all sets of values.
pub struct Symbolic {
    pattern: Pattern,
    settings: Settings,
    order: Order,
    stages: Vec<u32>,
    /// What to multiply the columns with before the rows are scaled, if there was a
    /// sample. See [`matching::largest_product`].
    col_scale: Option<Vec<f64>>,
}

impl Symbolic {
    /// `sample` holds the magnitudes of typical values, in pattern order (signs
    /// are ignored). With them the solver can prefer large pivots from the start.
    pub fn analyze(pattern: &Pattern, sample: Option<&[f64]>, settings: &Settings) -> Result<Symbolic, Error> {
        assert!(
            settings.pivot_tol > 0.0 && settings.pivot_tol <= 1.0,
            "pivot_tol must be above 0 and at most 1, not {}",
            settings.pivot_tol
        );
        assert!(
            settings.repivot_tol >= 0.0 && settings.repivot_tol <= settings.pivot_tol,
            "repivot_tol must be between 0 and pivot_tol, not {}",
            settings.repivot_tol
        );
        if let Some(s) = sample {
            pattern.check_finite(s)?;
        }
        let sample: Option<Vec<f64>> = sample.map(|s| s.iter().map(|v| v.abs()).collect());
        let sample = sample.as_deref();
        let diagonal = matching::diagonal_first(pattern, sample);
        if !diagonal.is_complete() {
            let (cols, rows) = diagonal.unmatched();
            return Err(Error::StructurallySingular { cols, rows });
        }
        let ((order, stages), col_scale) = match sample.and_then(|s| Some((s, matching::largest_product(pattern, s)?))) {
            None => (arrange(pattern, &diagonal), None),
            Some((s, (product, logs))) => {
                let col_scale = from_logs(&logs);
                let mut scaling = Scaling::new(pattern);
                scaling.fit(pattern, s, col_scale.as_deref());
                let mut scaled = vec![0.0; s.len()];
                scaling.apply(s, &mut scaled);
                (cheaper(pattern, &scaled, settings, &product, &diagonal), col_scale)
            }
        };
        Ok(Symbolic { pattern: pattern.clone(), settings: settings.clone(), order, stages, col_scale })
    }
    pub fn pattern(&self) -> &Pattern {
        &self.pattern
    }
    pub fn settings(&self) -> &Settings {
        &self.settings
    }
    /// The order in which a factorisation from scratch should look for pivots.
    pub(crate) fn order(&self) -> &Order {
        &self.order
    }
    /// First place of each stage of the block triangular form, plus the end.
    pub(crate) fn stages(&self) -> &[u32] {
        &self.stages
    }
    pub(crate) fn col_scale(&self) -> Option<&[f64]> {
        self.col_scale.as_deref()
    }
}

/// Arrange the matrix in both ways and keep the one that needs fewer operations.
///
/// Matching large entries (`product`) usually avoids most row exchanges later on,
/// but it destroys the symmetry of a circuit matrix, which can cost more than it
/// saves. Which effect wins is hard to tell in advance, so both are tried on a
/// matrix that behaves like the real one.
fn cheaper(p: &Pattern, sample: &[f64], settings: &Settings, product: &Matching, diagonal: &Matching) -> (Order, Vec<u32>) {
    let a = arrange(p, product);
    if product.row_of == diagonal.row_of {
        return a;
    }
    let b = arrange(p, diagonal);
    let mut trial = Pivoting::default();
    let mut f = Columns::default();
    let mut operations = |m: &Matching, (order, stages): &(Order, Vec<u32>), limit: f64| {
        let values = nodal_signs(p, sample, m);
        let matrix = Arranged { pattern: p, values: &values, order, stages };
        match trial.choose(matrix, settings.pivot_tol, limit, &mut f) {
            Ok(()) => f.operations,
            Err(_) => f64::INFINITY,
        }
    };
    let limit = operations(product, &a, f64::INFINITY);
    if operations(diagonal, &b, limit) < limit {
        b
    } else {
        a
    }
}

/// Only magnitudes are known, but signs matter: whether entries add up or cancel
/// decides which pivots are acceptable. In nodal analysis diagonal entries are
/// positive and nearly all others negative.
fn nodal_signs(p: &Pattern, sample: &[f64], m: &Matching) -> Vec<f64> {
    let mut v: Vec<f64> = sample.iter().map(|s| -s).collect();
    for (c, &row) in m.row_of.iter().enumerate() {
        for e in p.col(c).filter(|&e| p.row_idx()[e] == row) {
            v[e] = sample[e];
        }
    }
    v
}

/// Order the matrix block upper triangular, and each block for little fill,
/// keeping the matched entries on the diagonal. Returns the start of each stage
/// as well.
fn arrange(p: &Pattern, m: &Matching) -> (Order, Vec<u32>) {
    let mut b = blocks::split(p, &m.col_of);
    let mut local = vec![NONE; p.n()];
    for w in b.block_ptr.windows(2) {
        let cols = &mut b.cols[w[0] as usize..w[1] as usize];
        if cols.len() > 2 {
            let (ptr, adj) = neighbours(p, m, cols, &mut local);
            let before = cols.to_vec();
            for (c, k) in cols.iter_mut().zip(minimum_degree(&ptr, &adj)) {
                *c = before[k as usize];
            }
        }
    }
    let row = b.cols.iter().map(|&c| m.row_of[c as usize]).collect();
    (Order::new(row, b.cols), b.stage_ptr)
}

/// A block's columns as an undirected graph: two are neighbours if either has
/// an entry in the other's matched row. `local` must be all `NONE` and is left
/// that way.
fn neighbours(p: &Pattern, m: &Matching, cols: &[u32], local: &mut [u32]) -> (Vec<u32>, Vec<u32>) {
    for (k, &c) in cols.iter().enumerate() {
        local[c as usize] = k as u32;
    }
    let local_col = |e: usize| local[m.col_of[p.row_idx()[e] as usize] as usize];
    let edges = |k: usize| p.col(cols[k] as usize).map(local_col).filter(move |&d| d != NONE && d != k as u32);
    // Each entry goes into both lists, so an edge may appear twice at first.
    let mut ptr = vec![0u32; cols.len() + 1];
    for k in 0..cols.len() {
        for d in edges(k) {
            ptr[k + 1] += 1;
            ptr[d as usize + 1] += 1;
        }
    }
    for k in 0..cols.len() {
        ptr[k + 1] += ptr[k];
    }
    let mut adj = vec![0u32; ptr[cols.len()] as usize];
    let mut next = ptr.clone();
    let mut push = |from: usize, to: u32| {
        adj[next[from] as usize] = to;
        next[from] += 1;
    };
    for k in 0..cols.len() {
        for d in edges(k) {
            push(k, d);
            push(d as usize, k as u32);
        }
    }
    let mut seen = vec![NONE; cols.len()];
    let mut to = 0;
    for k in 0..cols.len() {
        let list = ptr[k] as usize..ptr[k + 1] as usize;
        ptr[k] = to as u32;
        for q in list {
            let d = adj[q];
            if seen[d as usize] != k as u32 {
                seen[d as usize] = k as u32;
                adj[to] = d;
                to += 1;
            }
        }
    }
    ptr[cols.len()] = to as u32;
    adj.truncate(to);
    for &c in cols {
        local[c as usize] = NONE;
    }
    (ptr, adj)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Rng;

    /// A square grid of conductances. Most nodes also carry the current of a
    /// transistor, which is `gain` times stronger and controlled by a neighbour.
    fn grid(side: usize, gain: f64, r: &mut Rng) -> (Pattern, Vec<f64>) {
        let n = side * side;
        let mut entries = vec![];
        for k in 0..n {
            let g = 1.0 + r.unit();
            entries.push((k, k, 0.01 * g));
            let neighbours = [(k % side + 1 < side).then_some(k + 1), (k + side < n).then_some(k + side)];
            for other in neighbours.into_iter().flatten() {
                entries.extend([(k, k, g), (other, other, g), (k, other, -g), (other, k, -g)]);
                if r.unit() < 0.7 {
                    entries.push((k, other, gain * g));
                }
            }
        }
        let positions: Vec<(u32, u32)> = entries.iter().map(|&(i, j, _)| (i as u32, j as u32)).collect();
        let (p, slot) = Pattern::from_entries(n, &positions);
        let mut a = vec![0.0; p.nnz()];
        entries.iter().zip(slot).for_each(|(&(.., x), s)| a[s as usize] += x);
        (p, a)
    }

    fn operations(p: &Pattern, a: &[f64], order: &Order, stages: &[u32]) -> f64 {
        let mut f = Columns::default();
        f.clear(p.n());
        let matrix = Arranged { pattern: p, values: a, order, stages };
        Pivoting::default().choose(matrix, Settings::default().pivot_tol, f64::INFINITY, &mut f).unwrap();
        f.operations
    }

    /// Weak transistors leave the diagonal alone, strong ones force exchanges.
    /// Neither way to arrange the matrix is good for both.
    #[test]
    fn the_better_arrangement_is_chosen() {
        let mut r = Rng::new(6);
        let (mut chosen, mut best, mut product, mut diagonal) = (0.0, 0.0, 0.0, 0.0);
        for trial in 0..40 {
            let (p, a) = grid(12, if trial % 2 == 0 { 100.0 } else { 1e5 }, &mut r);
            let sample: Vec<f64> = a.iter().map(|a| a.abs()).collect();
            let [with_product, with_diagonal] =
                [matching::largest_product(&p, &sample).unwrap().0, matching::diagonal_first(&p, Some(&sample))].map(|m| {
                    let (order, stages) = arrange(&p, &m);
                    operations(&p, &a, &order, &stages)
                });
            let sym = Symbolic::analyze(&p, Some(&sample), &Settings::default()).unwrap();
            chosen += operations(&p, &a, sym.order(), sym.stages());
            best += f64::min(with_product, with_diagonal);
            product += with_product;
            diagonal += with_diagonal;
        }
        let [chosen, product, diagonal] = [chosen, product, diagonal].map(|sum| sum / best);
        assert!(chosen < 1.05, "{chosen:.2} times the best");
        assert!(product > 1.2 && diagonal > 1.2, "product {product:.2}, diagonal {diagonal:.2}");
    }

    #[test]
    fn signs_of_the_sample_are_ignored() {
        let mut r = Rng::new(7);
        for trial in 0..20 {
            let (p, a) = grid(6, if trial % 2 == 0 { 100.0 } else { 1e5 }, &mut r);
            let order_for = |change: fn(f64) -> f64| {
                let sample: Vec<f64> = a.iter().map(|&a| change(a)).collect();
                let sym = Symbolic::analyze(&p, Some(&sample), &Settings::default()).unwrap();
                (sym.order().row.clone(), sym.order().col.clone())
            };
            let expected = order_for(f64::abs);
            assert_eq!(order_for(|a| a), expected);
            assert_eq!(order_for(|a| -a.abs()), expected);
        }
    }
}
