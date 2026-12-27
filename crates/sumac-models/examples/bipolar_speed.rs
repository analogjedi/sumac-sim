/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Time to evaluate one bipolar transistor in a transient analysis: currents, charges and both
//! Jacobians with limiting on, one thread. The cards are those of the tests.
//!
//! ```text
//! cargo run --release -p sumac-models --example bipolar_speed
//! ```

#[path = "../tests/common/mod.rs"]
mod common;

use common::{build, circuit, scatter};
use sumac_device::testing::eval_all;
use sumac_device::{EvalCx, EvalOut, Limiting};
use std::hint::black_box;
use std::time::Instant;

const TRANSISTORS: usize = 1024;
const RUNS: usize = 41;

fn main() {
    println!("nanoseconds per transistor, median (fastest) of {RUNS} runs over {TRANSISTORS} transistors");
    let vbic = include_str!("../tests/ngspice/vbic.cir");
    for (what, deck, card) in [
        ("Gummel-Poon", include_str!("../tests/ngspice/bjt.cir"), "npn_1x1"),
        ("VBIC, what Gummel-Poon has too", vbic, "plain"),
        ("VBIC, all parts but the delay", vbic, "steady"),
        ("VBIC, all parts", vbic, "full"),
        ("VBIC that heats itself, no delay", include_str!("../tests/ngspice/vbic_heat.cir"), "heat"),
    ] {
        let (median, fastest) = measure(deck, card);
        println!("{what:34}{:>14}", format!("{median:.0} ({fastest:.0})"));
    }
}

fn at(x: &[f64], limiting: Limiting) -> EvalCx<'_> {
    EvalCx { x, from: x, time: 0.0, charges: true, derivatives: true, limiting, gmin: 1e-12 }
}

/// Median and minimum time per transistor.
fn measure(deck: &str, card: &str) -> (f64, f64) {
    let cards = deck.lines().take_while(|l| !l.starts_with('q')).collect::<Vec<_>>().join("\n");
    let node = |k: usize| if card == "heat" { format!("t{k}") } else { String::new() };
    let transistors: String = (0..TRANSISTORS).map(|k| format!("q{k} c{k} b{k} 0 0 {} {card}\n", node(k))).collect();
    let sys = build(&circuit(&format!("{cards}\n{transistors}.control\n")));
    let b = &sys.batches[0];
    let t = b.topology();
    let mut seed = 1;
    let mut x: Vec<f64> = (0..sys.len())
        .map(|u| {
            let name = sys.name(u as u32);
            match name.split_once('#').map_or(&name[..1], |n| n.1) {
                "c" | "collector" | "collci" | "basebp" => scatter(&mut seed, 1.0, 1.1),
                "b" | "base" | "basebi" => scatter(&mut seed, 0.7, 0.9),
                "t" => scatter(&mut seed, 1.0, 20.0),
                _ => 0.0,
            }
        })
        .collect();
    // The next iteration: every voltage moves a little.
    let nothing = vec![0.0; t.limit_layout().len(t.n_blocks())];
    let before = eval_all(b.as_ref(), &at(&x, Limiting::Adopt), &nothing, 1);
    for v in &mut x[1..] {
        *v += scatter(&mut seed, -0.005, 0.005);
    }
    let mut r = before.clone();
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_| {
            r.limit.copy_from_slice(&before.limit);
            let start = Instant::now();
            let out = EvalOut {
                f: &mut r.f,
                q: &mut r.q,
                j: &mut r.j,
                jc: &mut r.jc,
                limit: &mut r.limit,
                memory: &[],
                new_memory: &mut [],
            };
            black_box(b.eval(&at(black_box(&x), Limiting::On), 0..t.n_blocks(), out));
            start.elapsed().as_secs_f64() * 1e9 / TRANSISTORS as f64
        })
        .collect();
    times.sort_by(f64::total_cmp);
    (times[RUNS / 2], times[0])
}
