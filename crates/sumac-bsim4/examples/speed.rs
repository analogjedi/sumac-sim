/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Time to evaluate one transistor in a transient analysis: currents, charges
//! and both Jacobians with limiting on, one thread.
//!
//! ```text
//! cargo run --release -p sumac-bsim4 --example speed
//! ```

#[path = "../tests/support/mod.rs"]
mod support;

use sumac_bsim4::Bsim4Lanes;
use sumac_circuit::Circuit;
use sumac_device::testing::eval_all;
use sumac_device::{DeviceBuilder, EvalCx, EvalOut, Limiting};
use std::hint::black_box;
use std::time::Instant;
use support::*;

const TRANSISTORS: usize = 2048;
const RUNS: usize = 41;

fn main() {
    let tables = read("sky130");
    println!("nanoseconds per transistor, median (fastest) of {RUNS} runs over {TRANSISTORS} transistors");
    println!("{:34}{:>14}{:>14}{:>14}{:>14}", "lanes", 1, 2, 4, 8);
    for (what, card) in [
        ("1.8 V NMOS", "nfet_01v8__model."),
        ("1.8 V PMOS", "pfet_01v8__model."),
        ("5 V NMOS", "nfet_g5v0d10v5__model."),
        ("resistors outside the channel", "pfet_g5v0d16v0"),
        ("RF, with gate network", "rf_nfet_01v8"),
    ] {
        // A few sizes, as in a real circuit.
        let suits = |t: &&Table| t.kind == "dc" && t.temp == 27.0 && t.card.name.starts_with(card);
        let sizes: Vec<&Table> = tables.iter().filter(suits).take(4).collect();
        assert!(!sizes.is_empty(), "no card starts with {card}");
        let times = [
            measure(&sizes, &Bsim4Lanes::<1>),
            measure(&sizes, &Bsim4Lanes::<2>),
            measure(&sizes, &Bsim4Lanes::<4>),
            measure(&sizes, &Bsim4Lanes::<8>),
        ];
        print!("{what:34}");
        for (median, fastest) in times {
            print!("{:>14}", format!("{median:.0} ({fastest:.0})"));
        }
        println!();
    }
}

/// Median and minimum time per transistor.
fn measure(sizes: &[&Table], builder: &dyn DeviceBuilder) -> (f64, f64) {
    let mut circuit = Circuit::new("speed");
    circuit.options.temp = 27.0;
    let models: Vec<_> = sizes.iter().map(|t| circuit.add_model(t.card.clone())).collect();
    for k in 0..TRANSISTORS {
        let size = k % sizes.len();
        let nodes = ["d", "g", "s", "b"].map(|n| circuit.node(&format!("{n}{k}")));
        let mut device =
            sumac_circuit::Device::new(format!("m{k}"), sumac_circuit::Kind::Mosfet, &nodes).with_model(models[size]);
        for (n, v) in &sizes[size].instance {
            device = device.with(n, *v);
        }
        circuit.add(device).unwrap();
    }
    let r = Rebuilt::with(&circuit, builder);
    let (b, t) = (r.batch(), r.batch().topology());

    // Bias points all over the operating range, body mostly at the source.
    let mut seed = 1u64;
    let mut random = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 40) as f64 / (1u64 << 24) as f64
    };
    let supply = sizes[0].rows.iter().map(|r| r[1].abs()).fold(0.0, f64::max) / 1.1;
    let sign = if sizes[0].card.kind == sumac_circuit::ModelKind::Nmos { supply } else { -supply };
    let terminal = terminals(&r);
    let mut x = vec![0.0; r.system.len()];
    for unknowns in t.index.chunks(t.n_local) {
        let body = if random() < 0.3 { -0.3 * random() } else { 0.0 };
        let v = [random() * sign, random() * sign, 0.0, body * sign];
        for (&u, &k) in unknowns.iter().zip(&terminal) {
            x[u as usize] = v[k];
        }
    }
    // The next iteration: every voltage moves a little.
    let nothing = vec![0.0; t.limit_layout().len(t.n_blocks())];
    let before = eval_all(b, &EvalCx { limiting: Limiting::Adopt, ..at(&x) }, &nothing, 1);
    for v in &mut x[1..] {
        *v += 0.01 * (random() - 0.5);
    }

    let mut r = before.clone();
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_| {
            r.limit.copy_from_slice(&before.limit);
            let start = Instant::now();
            let cx = EvalCx { limiting: Limiting::On, ..at(black_box(&x)) };
            let out = EvalOut {
                f: &mut r.f,
                q: &mut r.q,
                j: &mut r.j,
                jc: &mut r.jc,
                limit: &mut r.limit,
                memory: &[],
                new_memory: &mut [],
            };
            black_box(b.eval(&cx, 0..t.n_blocks(), out));
            start.elapsed().as_secs_f64() * 1e9 / TRANSISTORS as f64
        })
        .collect();
    times.sort_by(f64::total_cmp);
    (times[RUNS / 2], times[0])
}
