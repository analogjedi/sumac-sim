/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Splitting a matrix into the smallest blocks that must be solved together.
//!
//! In most circuits a good part of the unknowns can be found one at a time: the
//! voltage of a node tied to a source, the current through that source, the
//! output of a chain of controlled sources. Ordering the matrix block upper
//! triangular exposes this, and only the diagonal blocks need elimination.

use crate::matching::NONE;
use crate::Pattern;

/// Columns grouped into irreducible blocks, and blocks grouped into stages.
///
/// Read in order, the columns (each with its matched row) make the matrix block
/// upper triangular. Within a stage only blocks of a single unknown refer to
/// other blocks. Eliminating such an unknown changes nothing else, so a whole
/// stage can be factored as if it were one block, without any extra fill.
pub struct Blocks {
    pub cols: Vec<u32>,
    /// Start of each block in `cols`, plus the end.
    pub block_ptr: Vec<u32>,
    /// Start of each stage in `cols`, plus the end.
    pub stage_ptr: Vec<u32>,
}

/// `row_of` and `col_of` must describe a complete matching.
pub fn split(p: &Pattern, col_of: &[u32]) -> Blocks {
    let (order, starts) = components(p, col_of);
    let n = p.n();
    let count = starts.len() - 1;
    let mut block_of = vec![0u32; n];
    for b in 0..count {
        for &c in &order[starts[b] as usize..starts[b + 1] as usize] {
            block_of[c as usize] = b as u32;
        }
    }
    // Back substitution starts at the last block. A larger block has to wait for
    // the stages of all blocks its rows refer to, which come later in the order.
    let size = |b: usize| starts[b + 1] - starts[b];
    let mut wait = vec![0u32; count];
    for b in (0..count).rev() {
        for &c in &order[starts[b] as usize..starts[b + 1] as usize] {
            for e in p.col(c as usize) {
                let user = block_of[col_of[p.row_idx()[e] as usize] as usize] as usize;
                if user != b {
                    wait[user] = wait[user].max(wait[b] + (size(user) > 1) as u32);
                }
            }
        }
    }
    let mut by_wait: Vec<u32> = (0..count as u32).collect();
    by_wait.sort_by_key(|&b| std::cmp::Reverse(wait[b as usize]));

    let mut out = Blocks { cols: Vec::with_capacity(n), block_ptr: vec![0], stage_ptr: vec![0] };
    for (k, &b) in by_wait.iter().enumerate() {
        let b = b as usize;
        if k > 0 && wait[by_wait[k - 1] as usize] != wait[b] {
            out.stage_ptr.push(out.cols.len() as u32);
        }
        out.cols.extend_from_slice(&order[starts[b] as usize..starts[b + 1] as usize]);
        out.block_ptr.push(out.cols.len() as u32);
    }
    if n > 0 {
        out.stage_ptr.push(n as u32);
    }
    out
}

/// Strongly connected components of the graph with an edge from column `c` to
/// the column matched to each row of `c` (Tarjan 1972). They come out in block
/// upper triangular order. Uses an explicit stack because a long RC line would
/// overflow a recursive version.
fn components(p: &Pattern, col_of: &[u32]) -> (Vec<u32>, Vec<u32>) {
    let n = p.n();
    let mut visit = vec![NONE; n];
    let mut low = vec![0u32; n];
    let mut open = vec![false; n];
    let mut pending: Vec<u32> = Vec::new();
    let mut work: Vec<(u32, u32)> = Vec::new();
    let mut order = Vec::with_capacity(n);
    let mut starts = vec![0u32];
    let mut clock = 0;
    for root in 0..n as u32 {
        if visit[root as usize] != NONE {
            continue;
        }
        work.push((root, p.col_ptr()[root as usize]));
        while let Some(top) = work.last_mut() {
            let c = top.0 as usize;
            if visit[c] == NONE {
                visit[c] = clock;
                low[c] = clock;
                clock += 1;
                open[c] = true;
                pending.push(c as u32);
            }
            let mut child = NONE;
            while top.1 < p.col_ptr()[c + 1] {
                let next = col_of[p.row_idx()[top.1 as usize] as usize];
                top.1 += 1;
                if visit[next as usize] == NONE {
                    child = next;
                    break;
                }
                if open[next as usize] {
                    low[c] = low[c].min(visit[next as usize]);
                }
            }
            if child != NONE {
                work.push((child, p.col_ptr()[child as usize]));
                continue;
            }
            work.pop();
            if let Some(&(parent, _)) = work.last() {
                low[parent as usize] = low[parent as usize].min(low[c]);
            }
            if low[c] == visit[c] {
                loop {
                    let w = pending.pop().unwrap();
                    open[w as usize] = false;
                    order.push(w);
                    if w as usize == c {
                        break;
                    }
                }
                starts.push(order.len() as u32);
            }
        }
    }
    (order, starts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::matching::diagonal_first;
    use crate::testing::Rng;

    fn reach(p: &Pattern, col_of: &[u32], from: usize) -> Vec<bool> {
        let mut seen = vec![false; p.n()];
        let mut stack = vec![from];
        while let Some(c) = stack.pop() {
            if !std::mem::replace(&mut seen[c], true) {
                stack.extend(p.col(c).map(|e| col_of[p.row_idx()[e] as usize] as usize));
            }
        }
        seen
    }

    #[test]
    fn blocks_are_irreducible_and_upper_triangular() {
        let mut r = Rng::new(5);
        let (mut many_blocks, mut many_stages) = (0, 0);
        for trial in 0..300 {
            let n = trial % 25;
            let mut e: Vec<(u32, u32)> = (0..n as u32).map(|k| (k, k)).collect();
            for _ in 0..n {
                e.push(((r.next() % n as u64) as u32, (r.next() % n as u64) as u32));
            }
            let (p, _) = Pattern::from_entries(n, &e);
            let m = diagonal_first(&p, None);
            let b = split(&p, &m.col_of);

            let mut sorted = b.cols.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, (0..n as u32).collect::<Vec<_>>());
            let mut place = vec![0; n];
            for (k, &c) in b.cols.iter().enumerate() {
                place[c as usize] = k as u32;
            }
            let group = |ptr: &[u32], k: u32| ptr.partition_point(|&s| s <= k) - 1;
            let reach: Vec<Vec<bool>> = (0..n).map(|c| reach(&p, &m.col_of, c)).collect();
            for c in 0..n {
                let (block, stage) = (group(&b.block_ptr, place[c]), group(&b.stage_ptr, place[c]));
                for e in p.col(c) {
                    let row_place = place[m.col_of[p.row_idx()[e] as usize] as usize];
                    let (rb, rs) = (group(&b.block_ptr, row_place), group(&b.stage_ptr, row_place));
                    let single = b.block_ptr[rb + 1] - b.block_ptr[rb] == 1;
                    assert!(rb <= block, "entry below the block diagonal");
                    assert!(rb == block || rs < stage || (rs == stage && single), "coupled blocks share a stage");
                }
                for d in 0..n {
                    let together = reach[c][d] && reach[d][c];
                    assert_eq!(together, group(&b.block_ptr, place[d]) == block);
                }
            }
            many_blocks += (b.block_ptr.len() > 3) as usize;
            many_stages += (b.stage_ptr.len() > 2) as usize;
        }
        assert!(many_blocks > 100 && many_stages > 50, "{many_blocks} {many_stages}");
    }

    #[test]
    fn long_chains_do_not_overflow_the_stack() {
        let n = 200_000u32;
        let mut e: Vec<(u32, u32)> = (0..n).map(|k| (k, k)).collect();
        e.extend((1..n).flat_map(|k| [(k, k - 1), (k - 1, k)]));
        let (p, _) = Pattern::from_entries(n as usize, &e);
        let b = split(&p, &diagonal_first(&p, None).col_of);
        assert_eq!(b.block_ptr, vec![0, n]);
        // Without the upper diagonal every unknown is a block of its own.
        let e: Vec<(u32, u32)> = (0..n).flat_map(|k| [(k, k), (k, k.saturating_sub(1))]).collect();
        let (p, _) = Pattern::from_entries(n as usize, &e);
        let b = split(&p, &diagonal_first(&p, None).col_of);
        assert_eq!(b.block_ptr.len(), n as usize + 1);
        assert_eq!(b.stage_ptr, vec![0, n]);
        assert_eq!(b.cols, (0..n).rev().collect::<Vec<_>>());
    }
}
