/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Giving every column its own row, so that the reordered matrix has a diagonal
//! to pivot on.
//!
//! A voltage source contributes the equation `v(p) - v(n) = V`, which does not
//! contain the source's own unknown (its current). Its diagonal entry is
//! therefore zero, and rows must be exchanged before elimination can start.

use crate::Pattern;
use sumac_num::math;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

/// "No row", "no column", "not yet".
pub const NONE: u32 = u32::MAX;

/// A partial or complete assignment between rows and columns.
pub struct Matching {
    /// Row assigned to each column, or [`NONE`].
    pub row_of: Vec<u32>,
    /// Column assigned to each row, or [`NONE`].
    pub col_of: Vec<u32>,
}

impl Matching {
    fn empty(n: usize) -> Self {
        Matching { row_of: vec![NONE; n], col_of: vec![NONE; n] }
    }
    fn assign(&mut self, row: u32, col: u32) {
        self.row_of[col as usize] = row;
        self.col_of[row as usize] = col;
    }
    pub fn is_complete(&self) -> bool {
        self.row_of.iter().all(|&r| r != NONE)
    }
    /// Columns and rows without a partner.
    pub fn unmatched(&self) -> (Vec<u32>, Vec<u32>) {
        let free = |v: &[u32]| (0..v.len() as u32).filter(|&k| v[k as usize] == NONE).collect();
        (free(&self.row_of), free(&self.col_of))
    }
}

/// A largest possible matching that stays on the diagonal wherever it can.
///
/// Entries whose sample value is zero are used only if the matrix would be
/// singular without them. If the result is incomplete, the matrix is singular
/// whatever its values.
pub fn diagonal_first(p: &Pattern, sample: Option<&[f64]>) -> Matching {
    let n = p.n();
    let mut m = Matching::empty(n);
    let nonzero = |e: usize| sample.is_none_or(|s| s[e] != 0.0);
    for c in 0..n {
        for e in p.col(c) {
            if p.row_idx()[e] as usize == c && nonzero(e) {
                m.assign(c as u32, c as u32);
            }
        }
    }
    let mut search = Augment::new(n);
    search.improve(p, &mut m, nonzero);
    if sample.is_some() && !m.is_complete() {
        search.run(p, &mut m, |_| true);
    }
    m
}

/// Let unknowns without a diagonal entry change rows with a neighbour, as long as it
/// is clear with which one. Returns the number of entries looked at.
///
/// A voltage source and one of its nodes can take each other's row. Sources that do
/// not form a loop are joined to nodes and ground like the branches of a tree, and a
/// tree has ends: a source with one node left to choose, or a node with one source
/// left that wants it. Pairing those first is never wrong, and makes new ends, until
/// all sources are served (Karp and Sipser, FOCS 1981). Without this, a long chain of
/// sources in random order would keep [`Augment`] busy for hundreds of rounds.
fn pair_ends(p: &Pattern, m: &mut Matching, usable: impl Fn(usize) -> bool) -> usize {
    let n = p.n();
    let needy: Vec<bool> = m.row_of.iter().map(|&r| r == NONE).collect();
    let mut paired = vec![false; n];
    let mut looked_at = 0;
    // The unknowns that `i` could change rows with.
    let partners = |i: usize| {
        let (rows, usable, needy) = (p.row_idx(), &usable, &needy);
        p.col(i).filter(move |&e| usable(e)).map(move |e| rows[e] as usize).filter(move |&k| {
            let back = p.col(k);
            k != i && (needy[i] || needy[k]) && rows[back.clone()].binary_search(&(i as u32)).is_ok_and(|at| usable(back.start + at))
        })
    };
    let mut choices = vec![0u32; n];
    for i in (0..n).filter(|&i| needy[i]) {
        looked_at += p.col(i).len();
        for k in partners(i) {
            choices[i] += 1;
            // Needy ones count their own.
            choices[k] += !needy[k] as u32;
        }
    }
    let mut ends: Vec<usize> = (0..n).rev().filter(|&i| choices[i] == 1).collect();
    while let Some(i) = ends.pop() {
        if paired[i] || choices[i] != 1 {
            continue;
        }
        looked_at += p.col(i).len();
        let k = partners(i).find(|&k| !paired[k]).unwrap();
        (paired[i], paired[k]) = (true, true);
        m.assign(i as u32, k as u32);
        m.assign(k as u32, i as u32);
        looked_at += p.col(k).len();
        for other in partners(k).filter(|&other| !paired[other]) {
            choices[other] -= 1;
            if choices[other] == 1 {
                ends.push(other);
            }
        }
    }
    looked_at
}

/// Search for alternating paths: an unmatched column takes a row from another
/// column, which takes one from a third, until some column finds a free row.
///
/// The method is that of Hopcroft and Karp (SIAM J. Comput. 2, 1973). Each round
/// first finds how far every column is from an unmatched one, and then follows
/// only steps that lead further away, up to where the nearest free rows are. So
/// it looks at every entry a fixed number of times per round, and the number of
/// rounds is at most about twice the square root of `n`. After [`pair_ends`] it is a
/// handful in circuits.
///
/// Searching from one unmatched column after another, without the distances, can
/// walk along a chain of voltage sources from each source anew, which takes time
/// with the square of the length.
struct Augment {
    /// Steps from the nearest unmatched column, or [`NONE`] if there is no way
    /// or it has turned out to be a dead end.
    level: Vec<u32>,
    /// Next entry of each column to look at in this round.
    cursor: Vec<u32>,
    queue: Vec<u32>,
    /// Columns on the current path, each with the row it wants to take over.
    path: Vec<(u32, u32)>,
    /// Entries looked at so far. The time depends on it, and unlike the time it can be
    /// tested.
    looked_at: usize,
}

impl Augment {
    fn new(n: usize) -> Self {
        Augment { level: vec![NONE; n], cursor: vec![0; n], queue: Vec::with_capacity(n), path: Vec::new(), looked_at: 0 }
    }

    /// Start with the easy part, then make the matching as large as it can be.
    fn improve(&mut self, p: &Pattern, m: &mut Matching, usable: impl Fn(usize) -> bool) {
        if !m.is_complete() {
            self.looked_at += pair_ends(p, m, &usable);
        }
        self.run(p, m, usable);
    }

    fn run(&mut self, p: &Pattern, m: &mut Matching, usable: impl Fn(usize) -> bool) {
        while self.measure(p, m, &usable) {
            self.cursor.copy_from_slice(&p.col_ptr()[..p.n()]);
            for c in 0..p.n() as u32 {
                if m.row_of[c as usize] == NONE {
                    self.search(p, m, c, &usable);
                }
            }
        }
    }

    /// Find the distances. Returns whether any free row can be reached.
    fn measure(&mut self, p: &Pattern, m: &Matching, usable: &impl Fn(usize) -> bool) -> bool {
        self.level.fill(NONE);
        self.queue.clear();
        self.queue.extend((0..p.n() as u32).filter(|&c| m.row_of[c as usize] == NONE));
        self.queue.iter().for_each(|&c| self.level[c as usize] = 0);
        // Distance of the columns that are next to a free row.
        let mut last = NONE;
        let mut head = 0;
        while let Some(&c) = self.queue.get(head) {
            head += 1;
            let level = self.level[c as usize];
            if level > last {
                break;
            }
            self.looked_at += p.col(c as usize).len();
            for e in p.col(c as usize).filter(|&e| usable(e)) {
                let owner = m.col_of[p.row_idx()[e] as usize];
                if owner == NONE {
                    last = level;
                } else if self.level[owner as usize] == NONE {
                    self.level[owner as usize] = level + 1;
                    self.queue.push(owner);
                }
            }
        }
        last != NONE
    }

    fn search(&mut self, p: &Pattern, m: &mut Matching, start: u32, usable: &impl Fn(usize) -> bool) {
        self.path.clear();
        self.path.push((start, NONE));
        while let Some(&(c, _)) = self.path.last() {
            let c = c as usize;
            if self.cursor[c] == p.col_ptr()[c + 1] {
                self.level[c] = NONE;
                self.path.pop();
                continue;
            }
            let e = self.cursor[c] as usize;
            self.cursor[c] += 1;
            self.looked_at += 1;
            if !usable(e) {
                continue;
            }
            let row = p.row_idx()[e];
            let owner = m.col_of[row as usize];
            if owner == NONE {
                self.path.last_mut().unwrap().1 = row;
                for &(col, row) in &self.path {
                    m.assign(row, col);
                }
                return;
            }
            if self.level[owner as usize] == self.level[c] + 1 {
                self.path.last_mut().unwrap().1 = row;
                self.path.push((owner, NONE));
            }
        }
    }
}

/// The complete matching with the largest product of entries (Duff and Koster
/// 2001), or `None` if every complete matching needs a zero entry.
///
/// Taking logarithms turns this into an assignment problem with the costs
/// `ln(largest in column) - ln(entry)`. Columns are matched one by one along
/// shortest augmenting paths; the prices `u` and `v` keep all reduced costs
/// `cost - u[row] - v[col]` nonnegative so that Dijkstra's method applies.
///
/// The prices come with it, as the logarithm of a factor for each column. If each
/// column is multiplied by its factor, and each row then divided by its largest
/// entry, all matched entries become 1 and no other is larger.
pub fn largest_product(p: &Pattern, sample: &[f64]) -> Option<(Matching, Vec<f64>)> {
    let n = p.n();
    let rows = p.row_idx();
    let mut cost = vec![f64::INFINITY; p.nnz()];
    let mut tops = vec![0.0; n];
    for c in 0..n {
        let top = math::ln(p.col(c).map(|e| sample[e]).fold(0.0, f64::max));
        tops[c] = top;
        for e in p.col(c).filter(|&e| sample[e] > 0.0) {
            cost[e] = top - math::ln(sample[e]);
        }
    }
    let entries = |c: usize| p.col(c).map(|e| (rows[e] as usize, e)).filter(|&(_, e)| cost[e] < f64::INFINITY);

    let mut u = vec![f64::INFINITY; n];
    for c in 0..n {
        for (r, e) in entries(c) {
            u[r] = u[r].min(cost[e]);
        }
    }
    let mut v: Vec<f64> = (0..n).map(|c| entries(c).map(|(r, e)| cost[e] - u[r]).fold(f64::INFINITY, f64::min)).collect();

    // Most columns can be matched at once with an entry that costs nothing.
    let mut m = Matching::empty(n);
    for (c, &price) in v.iter().enumerate() {
        let free = |&(r, e): &(usize, usize)| m.col_of[r] == NONE && cost[e] - u[r] - price <= 1e-12;
        let pick = entries(c).filter(free).min_by_key(|&(r, _)| r != c);
        if let Some((r, _)) = pick {
            m.assign(r as u32, c as u32);
        }
    }

    let mut dist = vec![f64::INFINITY; n];
    let mut via = vec![NONE; n];
    let mut done = vec![false; n];
    let (mut touched, mut settled) = (Vec::new(), Vec::new());
    let mut heap = BinaryHeap::new();
    for start in 0..n {
        if m.row_of[start] != NONE {
            continue;
        }
        let (mut c, mut length) = (start, 0.0);
        let (mut best, mut end) = (f64::INFINITY, NONE);
        loop {
            for (r, e) in entries(c).filter(|&(r, _)| !done[r]) {
                // Rounding may leave a reduced cost slightly negative.
                let d = length + math::max(cost[e] - u[r] - v[c], 0.0);
                if d < dist[r] && d < best {
                    if dist[r] == f64::INFINITY {
                        touched.push(r);
                    }
                    dist[r] = d;
                    via[r] = c as u32;
                    if m.col_of[r] == NONE {
                        (best, end) = (d, r as u32);
                    } else {
                        heap.push(Nearest { dist: d, row: r as u32 });
                    }
                }
            }
            let next = loop {
                match heap.pop() {
                    Some(h) if done[h.row as usize] || h.dist > dist[h.row as usize] => continue,
                    other => break other,
                }
            };
            match next {
                Some(h) if h.dist < best => {
                    let r = h.row as usize;
                    done[r] = true;
                    settled.push(r);
                    (c, length) = (m.col_of[r] as usize, h.dist);
                }
                _ => break,
            }
        }
        if end == NONE {
            return None;
        }
        for &r in &settled {
            u[r] += dist[r] - best;
        }
        let mut r = end;
        loop {
            let c = via[r as usize];
            let given_up = m.row_of[c as usize];
            m.assign(r, c);
            if c as usize == start {
                break;
            }
            r = given_up;
        }
        for &r in settled.iter().chain([&(end as usize)]) {
            let c = m.col_of[r] as usize;
            let (_, e) = entries(c).find(|&(row, _)| row == r).unwrap();
            v[c] = cost[e] - u[r];
        }
        for r in touched.drain(..) {
            (dist[r], done[r]) = (f64::INFINITY, false);
        }
        settled.clear();
        heap.clear();
    }
    let factors = v.iter().zip(&tops).map(|(price, top)| price - top).collect();
    Some((m, factors))
}

/// Heap entry ordered so that the smallest distance comes out first.
struct Nearest {
    dist: f64,
    row: u32,
}
impl Ord for Nearest {
    fn cmp(&self, o: &Self) -> Ordering {
        o.dist.total_cmp(&self.dist).then(o.row.cmp(&self.row))
    }
}
impl PartialOrd for Nearest {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl PartialEq for Nearest {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for Nearest {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Rng;

    fn random(n: usize, density: f64, r: &mut Rng) -> (Pattern, Vec<f64>) {
        let e: Vec<(u32, u32)> = (0..n * n)
            .filter(|_| r.unit() < density)
            .map(|k| ((k % n) as u32, (k / n) as u32))
            .collect();
        let (p, _) = Pattern::from_entries(n, &e);
        let v = (0..p.nnz()).map(|_| if r.unit() < 0.1 { 0.0 } else { 10f64.powf(-6.0 * r.unit()) }).collect();
        (p, v)
    }

    /// Best product over all permutations, as a sum of logarithms, by trying
    /// them all. `None` if every permutation meets a zero.
    fn best_by_force(p: &Pattern, v: &[f64], c: usize, used: u32) -> Option<f64> {
        if c == p.n() {
            return Some(0.0);
        }
        let mut best: Option<f64> = None;
        for e in p.col(c) {
            let r = p.row_idx()[e];
            if used >> r & 1 == 0 && v[e] > 0.0 {
                if let Some(rest) = best_by_force(p, v, c + 1, used | 1 << r) {
                    let total = rest + v[e].ln();
                    best = Some(best.map_or(total, |b| b.max(total)));
                }
            }
        }
        best
    }

    fn value(p: &Pattern, v: &[f64], m: &Matching) -> f64 {
        (0..p.n())
            .map(|c| p.col(c).find(|&e| p.row_idx()[e] == m.row_of[c]).map(|e| v[e].ln()).unwrap())
            .sum()
    }

    fn check_consistent(m: &Matching) {
        for (c, &r) in m.row_of.iter().enumerate() {
            assert!(r == NONE || m.col_of[r as usize] == c as u32);
        }
        for (r, &c) in m.col_of.iter().enumerate() {
            assert!(c == NONE || m.row_of[c as usize] == r as u32);
        }
    }

    /// Every matched entry must be the largest of its scaled row.
    fn check_factors(p: &Pattern, v: &[f64], m: &Matching, factors: &[f64]) {
        let scaled = |c: usize, e: usize| v[e].ln() + factors[c];
        let mut own = vec![0.0; p.n()];
        for c in 0..p.n() {
            let e = p.col(c).find(|&e| p.row_idx()[e] == m.row_of[c]).unwrap();
            own[m.row_of[c] as usize] = scaled(c, e);
        }
        for c in 0..p.n() {
            assert!(p.col(c).all(|e| scaled(c, e) <= own[p.row_idx()[e] as usize] + 1e-9));
        }
    }

    #[test]
    fn finds_the_largest_product() {
        let mut r = Rng::new(1);
        let (mut solvable, mut not) = (0, 0);
        for trial in 0..600 {
            let n = 1 + trial % 7;
            let (p, v) = random(n, 0.45, &mut r);
            match (best_by_force(&p, &v, 0, 0), largest_product(&p, &v)) {
                (Some(want), Some((m, factors))) => {
                    check_factors(&p, &v, &m, &factors);
                    check_consistent(&m);
                    assert!((value(&p, &v, &m) - want).abs() < 1e-9, "trial {trial}");
                    solvable += 1;
                }
                (None, None) => not += 1,
                (want, got) => panic!("trial {trial}: {want:?}, matched: {}", got.is_some()),
            }
        }
        assert!(solvable > 100 && not > 100);
    }

    /// A matching is the best one if no group of columns can increase the product
    /// by passing on their rows in a circle. Such a circle would be a loop of
    /// negative length, which the method of Bellman and Ford finds.
    #[test]
    fn no_exchange_improves_the_product() {
        let mut r = Rng::new(4);
        let mut count = 0;
        for trial in 0..200 {
            let n = 10 + trial % 50;
            let (p, v) = random(n, 5.0 / n as f64, &mut r);
            let Some((m, factors)) = largest_product(&p, &v) else { continue };
            check_consistent(&m);
            check_factors(&p, &v, &m, &factors);
            count += 1;
            let own = |c: usize| p.col(c).find(|&e| p.row_idx()[e] == m.row_of[c]).unwrap();
            let mut gain = vec![0.0f64; n];
            for round in 0..=n {
                for c in 0..n {
                    for e in p.col(c).filter(|&e| v[e] > 0.0) {
                        let owner = m.col_of[p.row_idx()[e] as usize] as usize;
                        let next = gain[c] + v[e].ln() - v[own(c)].ln();
                        if next > gain[owner] + 1e-9 {
                            assert!(round < n, "trial {trial}: the product is not the largest");
                            gain[owner] = next;
                        }
                    }
                }
            }
        }
        assert!(count > 50, "only {count} matrices could be matched");
    }

    #[test]
    fn transversal_is_as_large_as_possible_and_avoids_zeros() {
        let mut r = Rng::new(2);
        let mut incomplete = 0;
        for trial in 0..600 {
            let n = 1 + trial % 7;
            let (p, v) = random(n, 0.4, &mut r);
            let m = diagonal_first(&p, Some(&v));
            check_consistent(&m);
            let ones = vec![1.0; p.nnz()];
            assert_eq!(m.is_complete(), best_by_force(&p, &ones, 0, 0).is_some(), "trial {trial}");
            if best_by_force(&p, &v, 0, 0).is_some() {
                assert!(value(&p, &v, &m).is_finite(), "trial {trial} uses a zero needlessly");
            }
            let (cols, rows) = m.unmatched();
            assert_eq!(cols.len(), rows.len());
            incomplete += !cols.is_empty() as usize;
        }
        assert!(incomplete > 100);
    }

    #[test]
    fn keeps_a_good_diagonal() {
        let mut r = Rng::new(3);
        let (p, _) = random(40, 0.1, &mut r);
        let mut e: Vec<(u32, u32)> = (0..40).map(|k| (k, k)).collect();
        for c in 0..40 {
            e.extend(p.col(c).map(|k| (p.row_idx()[k], c as u32)));
        }
        let (p, _) = Pattern::from_entries(40, &e);
        assert_eq!(diagonal_first(&p, None).row_of, (0..40).collect::<Vec<u32>>());
    }

    /// Voltage sources in series, each with a node at its end, numbered and grounded in
    /// every awkward way. The work must not grow faster than the length.
    #[test]
    fn long_chains_of_sources_take_time_in_proportion() {
        let mut r = Rng::new(5);
        for length in [10usize, 100, 1000, 10_000, 100_000] {
            for grounded in [0, length / 2, length - 1] {
                for (loaded, order) in (0..8).map(|k| (k % 2 == 0, k / 2)) {
                    let mut number: Vec<u32> = (0..2 * length as u32).collect();
                    match order {
                        0 => {}
                        1 => number.reverse(),
                        2 => (0..length).for_each(|k| (number[k], number[length + k]) = (2 * k as u32, 2 * k as u32 + 1)),
                        _ => (1..2 * length).rev().for_each(|k| number.swap(k, (r.unit() * (k + 1) as f64) as usize)),
                    }
                    let mut e = vec![];
                    let mut join = |node: usize, source: usize| {
                        let (node, source) = (number[node], number[length + source]);
                        e.extend([(node, source), (source, node)]);
                    };
                    join(grounded, 0);
                    (1..length).for_each(|k| [k - 1, k].into_iter().for_each(|node| join(node, k)));
                    if loaded {
                        e.extend((0..length).map(|k| (number[k], number[k])));
                    }
                    let (p, _) = Pattern::from_entries(2 * length, &e);
                    let mut m = Matching::empty(p.n());
                    if loaded {
                        (0..length).for_each(|k| m.assign(number[k], number[k]));
                    }
                    let mut search = Augment::new(p.n());
                    search.improve(&p, &mut m, |_| true);
                    assert!(m.is_complete());
                    check_consistent(&m);
                    assert!(search.looked_at <= 4 * p.nnz(), "{length} sources: {} of {}", search.looked_at, p.nnz());
                }
            }
        }
    }

    /// A ladder in which matching the last column moves every other one.
    #[test]
    fn long_paths_do_not_overflow_the_stack() {
        let n = 100_000u32;
        let mut e: Vec<(u32, u32)> = (0..n - 1).flat_map(|k| [(k, k), (k + 1, k)]).collect();
        e.push((0, n - 1));
        let (p, _) = Pattern::from_entries(n as usize, &e);
        let m = diagonal_first(&p, None);
        assert!(m.is_complete());
        check_consistent(&m);
        let (w, _) = largest_product(&p, &vec![1.0; p.nnz()]).unwrap();
        assert!(w.is_complete());
    }
}
