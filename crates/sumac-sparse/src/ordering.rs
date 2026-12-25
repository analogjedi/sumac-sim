/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Elimination order that keeps the factors sparse.
//!
//! Eliminating an unknown connects all its neighbours to each other. Taking the
//! unknown with the fewest neighbours first is a simple rule that works very
//! well for circuits. This is the approximate minimum degree method of
//! Amestoy, Davis and Duff (SIAM J. Matrix Anal. Appl. 17, 1996): the connected
//! groups are stored once each instead of as individual edges, and the number
//! of neighbours is replaced by an upper bound that is cheap to maintain.

use crate::matching::NONE;

/// Order the nodes of an undirected graph. `ptr` and `adj` list the neighbours
/// of each node; every edge appears in both directions and no node is its own
/// neighbour.
pub fn minimum_degree(ptr: &[u32], adj: &[u32]) -> Vec<u32> {
    let mut g = Quotient::new(ptr, adj);
    let mut pivots = Vec::new();
    while g.eliminated < g.total {
        let p = g.pop_smallest();
        g.eliminate(p);
        pivots.push(p);
    }
    let mut order = Vec::with_capacity(g.size.len());
    for p in pivots {
        let mut v = p;
        while v != NONE {
            order.push(v);
            v = g.same_next[v as usize];
        }
    }
    order.extend_from_slice(&g.dense);
    order
}

/// The graph during elimination. Nodes not eliminated yet are *variables*. An
/// eliminated node is a *group*: the set of variables it connected to each other.
struct Quotient {
    /// Neighbours of each variable, in the space of its original neighbours:
    /// groups from `start` on, variables from `vars` to `end`, a gap between.
    lists: Vec<u32>,
    start: Vec<u32>,
    groups: Vec<u32>,
    vars: Vec<u32>,
    end: Vec<u32>,

    /// Members of all groups, one after the other.
    members: Vec<u32>,
    group_start: Vec<u32>,
    group_end: Vec<u32>,
    /// Number of original nodes in each group; zero once merged into another.
    group_weight: Vec<u32>,

    /// Variables with the same neighbours are merged and counted together. Zero
    /// marks a variable that was merged into another or eliminated.
    size: Vec<u32>,
    same_next: Vec<u32>,
    same_last: Vec<u32>,

    /// Upper bound on each variable's number of neighbours, and lists of the
    /// variables with equal bounds.
    degree: Vec<u32>,
    head: Vec<u32>,
    next: Vec<u32>,
    prev: Vec<u32>,
    lowest: usize,

    /// Pivot whose group a variable joined last.
    joined: Vec<u32>,
    /// Weight of each group outside the present pivot's group, and the pivot
    /// for which it was computed.
    outside: Vec<u32>,
    outside_for: Vec<u32>,
    /// Members of the present group by a hash of their neighbours.
    bucket: Vec<u32>,
    bucket_of: Vec<u32>,
    bucket_next: Vec<u32>,
    mark: Vec<u32>,
    mark_now: u32,

    /// Nodes with very many neighbours. They would only slow the search down
    /// and end up last anyway.
    dense: Vec<u32>,
    total: u32,
    eliminated: u32,
}

impl Quotient {
    fn new(ptr: &[u32], adj: &[u32]) -> Self {
        let n = ptr.len() - 1;
        let limit = (10.0 * (n as f64).sqrt()).max(16.0) as u32;
        let count = |v: usize| ptr[v + 1] - ptr[v];
        let is_dense = |v: usize| count(v) > limit;
        let mut dense: Vec<u32> = (0..n as u32).filter(|&v| is_dense(v as usize)).collect();
        dense.sort_by_key(|&v| count(v as usize));
        let mut g = Quotient {
            lists: adj.to_vec(),
            start: ptr[..n].to_vec(),
            groups: vec![0; n],
            vars: ptr[..n].to_vec(),
            end: ptr[1..].to_vec(),
            members: Vec::with_capacity(adj.len()),
            group_start: vec![0; n],
            group_end: vec![0; n],
            group_weight: vec![0; n],
            size: (0..n).map(|v| !is_dense(v) as u32).collect(),
            same_next: vec![NONE; n],
            same_last: (0..n as u32).collect(),
            degree: vec![0; n],
            head: vec![NONE; n + 1],
            next: vec![NONE; n],
            prev: vec![NONE; n],
            lowest: 0,
            joined: vec![NONE; n],
            outside: vec![0; n],
            outside_for: vec![NONE; n],
            bucket: vec![NONE; n],
            bucket_of: vec![0; n],
            bucket_next: vec![NONE; n],
            mark: vec![0; n],
            mark_now: 0,
            total: (n - dense.len()) as u32,
            dense,
            eliminated: 0,
        };
        for v in (0..n).rev().filter(|&v| !is_dense(v)) {
            let d = if g.dense.is_empty() {
                count(v)
            } else {
                adj[ptr[v] as usize..ptr[v + 1] as usize].iter().filter(|&&w| !is_dense(w as usize)).count() as u32
            };
            g.degree[v] = d;
            g.link(v as u32);
        }
        g
    }

    fn link(&mut self, v: u32) {
        let d = self.degree[v as usize] as usize;
        let first = self.head[d];
        self.next[v as usize] = first;
        self.prev[v as usize] = NONE;
        if first != NONE {
            self.prev[first as usize] = v;
        }
        self.head[d] = v;
        self.lowest = self.lowest.min(d);
    }

    fn unlink(&mut self, v: u32) {
        let (before, after) = (self.prev[v as usize], self.next[v as usize]);
        if after != NONE {
            self.prev[after as usize] = before;
        }
        if before != NONE {
            self.next[before as usize] = after;
        } else {
            self.head[self.degree[v as usize] as usize] = after;
        }
    }

    fn pop_smallest(&mut self) -> u32 {
        while self.head[self.lowest] == NONE {
            self.lowest += 1;
        }
        let p = self.head[self.lowest];
        self.unlink(p);
        p
    }

    /// Append the chain of variables merged into `from` to that of `to`.
    fn absorb(&mut self, to: u32, from: u32) {
        self.size[from as usize] = 0;
        self.same_next[self.same_last[to as usize] as usize] = from;
        self.same_last[to as usize] = self.same_last[from as usize];
    }

    fn eliminate(&mut self, p: u32) {
        self.eliminated += self.size[p as usize];
        self.size[p as usize] = 0;
        let from = self.members.len();
        let mut weight = self.gather(p);
        self.measure_outside(p, from);

        // Update the neighbours of every member.
        for k in from..self.members.len() {
            let v = self.members[k];
            let (beyond, hash) = self.prune_lists(p, v);
            let size = self.size[v as usize];
            if beyond == 0 {
                // All its neighbours are in the new group, so eliminating it
                // next adds no connections.
                self.absorb(p, v);
                self.eliminated += size;
                weight -= size;
            } else {
                self.degree[v as usize] = self.degree[v as usize].min(beyond);
                let b = (hash % self.bucket.len() as u64) as usize;
                self.bucket_next[v as usize] = self.bucket[b];
                self.bucket[b] = v;
                self.bucket_of[v as usize] = b as u32;
            }
        }
        self.merge_equal(from);

        // What is left of the group, with new bounds on the degrees.
        let mut to = from;
        for k in from..self.members.len() {
            let v = self.members[k];
            let size = self.size[v as usize];
            if size > 0 {
                let others = weight - size;
                self.degree[v as usize] = (self.degree[v as usize] + others).min(self.total - self.eliminated - size);
                self.link(v);
                self.members[to] = v;
                to += 1;
            }
        }
        self.members.truncate(to);
        self.group_start[p as usize] = from as u32;
        self.group_end[p as usize] = to as u32;
        self.group_weight[p as usize] = weight;
    }

    /// Collect the neighbours of `p` as a new group at the end of `members`,
    /// merging the groups `p` belongs to. Returns the group's weight.
    fn gather(&mut self, p: u32) -> u32 {
        let mut weight = 0;
        let mut add = |g: &mut Self, v: u32| {
            if g.size[v as usize] > 0 && g.joined[v as usize] != p {
                g.joined[v as usize] = p;
                weight += g.size[v as usize];
                g.members.push(v);
                g.unlink(v);
            }
        };
        let first = self.start[p as usize];
        for k in first..first + self.groups[p as usize] {
            let e = self.lists[k as usize] as usize;
            for m in self.group_start[e]..self.group_end[e] {
                let v = self.members[m as usize];
                add(self, v);
            }
            self.group_weight[e] = 0;
        }
        for k in self.vars[p as usize]..self.end[p as usize] {
            let v = self.lists[k as usize];
            add(self, v);
        }
        weight
    }

    /// For every group that shares members with the new one, find how much of
    /// it lies outside.
    fn measure_outside(&mut self, p: u32, from: usize) {
        for k in from..self.members.len() {
            let v = self.members[k] as usize;
            for k in self.start[v]..self.start[v] + self.groups[v] {
                let e = self.lists[k as usize] as usize;
                if self.outside_for[e] != p {
                    self.outside_for[e] = p;
                    self.outside[e] = self.group_weight[e];
                }
                if self.group_weight[e] > 0 {
                    self.outside[e] -= self.size[v];
                }
            }
        }
    }

    /// Drop from the lists of `v` whatever the new group of `p` covers, and add
    /// that group. Returns a bound on the weight of the neighbours beyond the
    /// new group, and a hash of the lists.
    fn prune_lists(&mut self, p: u32, v: u32) -> (u32, u64) {
        let v = v as usize;
        let (mut beyond, mut hash) = (0, 0);
        let first = self.start[v];
        let mut to = first;
        for k in first..first + self.groups[v] {
            let e = self.lists[k as usize];
            if self.group_weight[e as usize] == 0 {
                continue;
            }
            if self.outside[e as usize] == 0 {
                self.group_weight[e as usize] = 0;
                continue;
            }
            beyond += self.outside[e as usize];
            hash += e as u64;
            self.lists[to as usize] = e;
            to += 1;
        }
        // Moving the remaining variables towards the end leaves room for `p`:
        // at least one entry, the one through which `p` reached `v`, is gone.
        let mut back = self.end[v];
        for k in (self.vars[v]..self.end[v]).rev() {
            let w = self.lists[k as usize];
            if self.size[w as usize] > 0 && self.joined[w as usize] != p {
                beyond += self.size[w as usize];
                hash += w as u64;
                back -= 1;
                self.lists[back as usize] = w;
            }
        }
        self.vars[v] = back;
        debug_assert!(to < back);
        self.lists[to as usize] = p;
        self.groups[v] = to + 1 - first;
        (beyond, hash)
    }

    /// Merge members of the new group whose lists agree. From now on they
    /// behave as one variable.
    fn merge_equal(&mut self, from: usize) {
        for k in from..self.members.len() {
            let v = self.members[k];
            if self.size[v as usize] == 0 {
                continue;
            }
            let b = self.bucket_of[v as usize] as usize;
            let mut a = std::mem::replace(&mut self.bucket[b], NONE);
            while a != NONE {
                let mut last = a;
                let mut c = self.bucket_next[a as usize];
                if c != NONE {
                    self.mark_lists(a);
                }
                while c != NONE {
                    let after = self.bucket_next[c as usize];
                    if self.lists_marked(a, c) {
                        self.size[a as usize] += self.size[c as usize];
                        self.absorb(a, c);
                        self.bucket_next[last as usize] = after;
                    } else {
                        last = c;
                    }
                    c = after;
                }
                a = self.bucket_next[a as usize];
            }
        }
    }

    fn mark_lists(&mut self, v: u32) {
        self.mark_now += 1;
        let v = v as usize;
        for k in (self.start[v]..self.start[v] + self.groups[v]).chain(self.vars[v]..self.end[v]) {
            self.mark[self.lists[k as usize] as usize] = self.mark_now;
        }
    }

    fn lists_marked(&self, a: u32, v: u32) -> bool {
        let (a, v) = (a as usize, v as usize);
        self.groups[a] == self.groups[v]
            && self.end[a] - self.vars[a] == self.end[v] - self.vars[v]
            && (self.start[v]..self.start[v] + self.groups[v])
                .chain(self.vars[v]..self.end[v])
                .all(|k| self.mark[self.lists[k as usize] as usize] == self.mark_now)
    }
}

/// Multiplications, subtractions and divisions needed to factor a matrix with
/// this symmetric pattern in the given order, by explicit elimination. Slow;
/// meant as a reference for tests.
#[cfg(test)]
fn operations(ptr: &[u32], adj: &[u32], order: &[u32]) -> u64 {
    let n = order.len();
    let mut sets: Vec<std::collections::BTreeSet<u32>> =
        (0..n).map(|v| adj[ptr[v] as usize..ptr[v + 1] as usize].iter().copied().collect()).collect();
    let mut total = 0;
    for &p in order {
        let s = std::mem::take(&mut sets[p as usize]);
        total += 2 * (s.len() * s.len()) as u64 + s.len() as u64;
        for &v in &s {
            sets[v as usize].extend(s.iter().copied().filter(|&w| w != v));
            sets[v as usize].remove(&p);
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Rng;

    fn graph(n: usize, edges: &[(u32, u32)]) -> (Vec<u32>, Vec<u32>) {
        let mut sets = vec![std::collections::BTreeSet::new(); n];
        for &(a, b) in edges.iter().filter(|&&(a, b)| a != b) {
            sets[a as usize].insert(b);
            sets[b as usize].insert(a);
        }
        let mut ptr = vec![0];
        let mut adj = vec![];
        for s in sets {
            adj.extend(s);
            ptr.push(adj.len() as u32);
        }
        (ptr, adj)
    }

    /// Exact minimum degree, the method that the fast version approximates.
    fn exact(ptr: &[u32], adj: &[u32]) -> Vec<u32> {
        let n = ptr.len() - 1;
        let mut sets: Vec<std::collections::BTreeSet<u32>> =
            (0..n).map(|v| adj[ptr[v] as usize..ptr[v + 1] as usize].iter().copied().collect()).collect();
        let mut left: Vec<u32> = (0..n as u32).collect();
        let mut order = vec![];
        while !left.is_empty() {
            let k = (0..left.len()).min_by_key(|&k| sets[left[k] as usize].len()).unwrap();
            let p = left.swap_remove(k);
            order.push(p);
            let s = std::mem::take(&mut sets[p as usize]);
            for &v in &s {
                sets[v as usize].extend(s.iter().copied().filter(|&w| w != v));
                sets[v as usize].remove(&p);
            }
        }
        order
    }

    fn check_order(order: &[u32]) {
        let mut s = order.to_vec();
        s.sort_unstable();
        assert_eq!(s, (0..order.len() as u32).collect::<Vec<_>>());
    }

    #[test]
    fn trees_get_no_fill() {
        let mut r = Rng::new(11);
        for n in [1usize, 2, 3, 10, 500] {
            let edges: Vec<(u32, u32)> = (1..n as u32).map(|k| (k, (r.next() % k as u64) as u32)).collect();
            let (ptr, adj) = graph(n, &edges);
            let order = minimum_degree(&ptr, &adj);
            check_order(&order);
            // One multiplication and subtraction and one division per edge.
            assert_eq!(operations(&ptr, &adj, &order), 3 * (n as u64 - 1));
        }
    }

    #[test]
    fn close_to_exact_minimum_degree() {
        let mut r = Rng::new(12);
        let (mut fast, mut slow) = (0.0, 0.0);
        for trial in 0..60 {
            let n = 20 + 5 * trial;
            let mut edges = vec![];
            for k in 0..n as u32 {
                for _ in 0..2 {
                    // Mostly local wiring, now and then a long connection.
                    let far = r.unit() < 0.1;
                    let span = if far { n as u64 } else { 8 };
                    edges.push((k, ((k as u64 + r.next() % span) % n as u64) as u32));
                }
            }
            let (ptr, adj) = graph(n, &edges);
            let order = minimum_degree(&ptr, &adj);
            check_order(&order);
            fast += (operations(&ptr, &adj, &order) as f64).ln();
            slow += (operations(&ptr, &adj, &exact(&ptr, &adj)) as f64).ln();
        }
        let ratio = ((fast - slow) / 60.0f64).exp();
        assert!(ratio < 1.05, "needs {ratio:.3} times the operations of exact minimum degree");
    }

    #[test]
    fn grids_and_hubs() {
        let side = 40u32;
        let mut edges = vec![];
        for y in 0..side {
            for x in 0..side {
                let k = y * side + x;
                if x + 1 < side {
                    edges.push((k, k + 1));
                }
                if y + 1 < side {
                    edges.push((k, k + side));
                }
            }
        }
        let n = (side * side) as usize;
        let (ptr, adj) = graph(n, &edges);
        let order = minimum_degree(&ptr, &adj);
        check_order(&order);
        let natural: Vec<u32> = (0..n as u32).collect();
        assert!(operations(&ptr, &adj, &order) * 5 < operations(&ptr, &adj, &natural));

        // Two supply nodes wired to everything must come last.
        let hubs = [n as u32, n as u32 + 1];
        for k in 0..n as u32 {
            edges.extend(hubs.map(|h| (k, h)));
        }
        let (ptr, adj) = graph(n + 2, &edges);
        let order = minimum_degree(&ptr, &adj);
        check_order(&order);
        assert!(order[n..].iter().all(|v| hubs.contains(v)));
    }

    #[test]
    fn complete_and_empty_graphs() {
        assert_eq!(minimum_degree(&[0], &[]), Vec::<u32>::new());
        check_order(&minimum_degree(&[0, 0, 0, 0], &[]));
        let edges: Vec<(u32, u32)> = (0..30).flat_map(|a| (0..a).map(move |b| (a, b))).collect();
        let (ptr, adj) = graph(30, &edges);
        check_order(&minimum_degree(&ptr, &adj));
    }
}
