/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Times the analysis of long chains of voltage sources.
//!
//! ```text
//! cargo run --release -p sumac-sparse --example chains -- 1000 10000 100000
//! ```
//!
//! Matching is where the time could grow with the square of the length: every
//! source needs a row that belongs to a node, and giving it one can move the
//! rows of all sources between it and ground. Each line is one way to number and
//! ground the chain. The last figure of each length is the time per source.

use sumac_sparse::{Pattern, Settings, Symbolic};
use std::time::Instant;

fn main() {
    let lengths: Vec<usize> = std::env::args().skip(1).map(|a| a.parse().expect("a number of sources")).collect();
    for grounded in ["first", "middle", "last"] {
        for numbering in ["nodes first", "alternating", "backwards", "shuffled"] {
            for loaded in [false, true] {
                for known in [false, true] {
                    let load = if loaded { "loaded" } else { "bare" };
                    let sample = if known { "with values" } else { "pattern only" };
                    print!("ground {grounded:<6} {numbering:<11} {load:<6} {sample:<12}");
                    for &n in &lengths {
                        let (p, a) = chain(n, grounded, numbering, loaded);
                        let start = Instant::now();
                        Symbolic::analyze(&p, known.then_some(&a[..]), &Settings::default()).expect("a chain has a solution");
                        let t = start.elapsed().as_secs_f64();
                        print!("  {n:>7}: {:>9.3} ms {:>7.0} ns", 1e3 * t, 1e9 * t / n as f64);
                    }
                    println!();
                }
            }
        }
    }
}

/// `n` nodes and `n` sources, one from each node to the next and one to ground.
fn chain(n: usize, grounded: &str, numbering: &str, loaded: bool) -> (Pattern, Vec<f64>) {
    let mut number: Vec<u32> = match numbering {
        "alternating" => (0..n).map(|k| 2 * k).chain((0..n).map(|k| 2 * k + 1)).map(|k| k as u32).collect(),
        "backwards" => (0..n).rev().chain((n..2 * n).rev()).map(|k| k as u32).collect(),
        _ => (0..2 * n as u32).collect(),
    };
    if numbering == "shuffled" {
        let mut x = 88172645463325252u64;
        for i in (1..number.len()).rev() {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            number.swap(i, (x % (i as u64 + 1)) as usize);
        }
    }
    let ground = match grounded {
        "first" => 0,
        "middle" => n / 2,
        _ => n - 1,
    };
    let mut entries = vec![];
    let mut values = vec![];
    let mut stamp = |i: usize, j: usize, v: f64| {
        entries.push((number[i], number[j]));
        values.push(v);
    };
    for k in 0..n {
        // Source k joins nodes k - 1 and k, source 0 the grounded node and ground.
        let ends = if k == 0 { vec![(ground, 1.0)] } else { vec![(k - 1, 1.0), (k, -1.0)] };
        for (node, sign) in ends {
            stamp(node, n + k, sign);
            stamp(n + k, node, sign);
        }
        if loaded {
            stamp(k, k, 1e-3);
        }
    }
    let (p, slot) = Pattern::from_entries(2 * n, &entries);
    let mut a = vec![0.0; p.nnz()];
    slot.iter().zip(values).for_each(|(&s, v)| a[s as usize] = v);
    (p, a)
}
