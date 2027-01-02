/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Time to evaluate one transistor of the SG13G2 kit, one thread: currents, charges and both
//! Jacobians with limiting on, and currents and charges alone.
//!
//! ```text
//! cargo run --release -p sumac-psp103 --example speed [folder with cornerMOSlv.lib]
//! ```
//!
//! Without an argument it takes the folder that `SUMAC_IHP_HBT` names.

use sumac_circuit::Circuit;
use sumac_device::testing::eval_all;
use sumac_device::{lower, DeviceBuilder, EvalCx, EvalOut, Limiting};
use sumac_netlist::{Deck, Dialect, Variant};
use sumac_psp103::Psp103Lanes;
use std::hint::black_box;
use std::path::Path;
use std::time::Instant;

const TRANSISTORS: usize = 1024;
const RUNS: usize = 31;

fn main() {
    let folder = std::env::args().nth(1).or_else(|| std::env::var("SUMAC_IHP_HBT").ok());
    let folder = folder.expect("name the folder with cornerMOSlv.lib");
    println!("nanoseconds per transistor, median (fastest) of {RUNS} runs over {TRANSISTORS} transistors");
    println!("{:44}{:>14}{:>14}{:>14}{:>14}", "lanes", 1, 2, 4, 8);
    for (voltage, device, supply) in [
        ("lv", "sg13_lv_nmos", 1.2),
        ("lv", "sg13_lv_pmos", -1.2),
        ("hv", "sg13_hv_nmos", 3.3),
        ("hv", "sg13_hv_pmos", -3.3),
    ] {
        let sizes = if voltage == "lv" { ["0.13u", "0.5u"] } else { ["0.45u", "1u"] };
        let mut text = format!(".lib '{folder}/cornerMOS{voltage}.lib' mos_tt\n");
        for k in 0..TRANSISTORS {
            text += &format!("x{k} d{k} g{k} s{k} b{k} {device} w=1u l={}\n", sizes[k % 2]);
        }
        let deck = Deck::parse(&text, Path::new("speed.cir"), &Dialect::default()).expect("the kit reads");
        let circuit = deck.elaborate(&Variant::default()).expect("the kit elaborates");
        for (tied, where_) in [(true, "body at the source"), (false, "body apart")] {
            for (slopes, what) in [(true, "with slopes"), (false, "values")] {
                print!("{:44}", format!("{device}, {where_}, {what}"));
                for builder in [&Psp103Lanes::<1> as &dyn DeviceBuilder, &Psp103Lanes::<2>, &Psp103Lanes::<4>, &Psp103Lanes::<8>] {
                    let (median, fastest) = measure(&circuit, builder, supply, tied, slopes);
                    print!("{:>14}", format!("{median:.0} ({fastest:.0})"));
                }
                println!();
            }
        }
    }
}

/// Median and minimum time per transistor.
fn measure(circuit: &Circuit, builder: &dyn DeviceBuilder, supply: f64, tied: bool, slopes: bool) -> (f64, f64) {
    let system = lower(circuit, &[builder]).expect("the transistors build");
    assert_eq!(system.batches.len(), 1, "one kind of transistor makes one batch");
    let b = &*system.batches[0];
    let t = b.topology();

    // Bias points all over the operating range. A node inside is where its pin is.
    let mut seed = 1u64;
    let mut random = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 40) as f64 / (1u64 << 24) as f64
    };
    let mut x = vec![0.0; system.len()];
    for unknowns in t.index.chunks(t.n_local) {
        let body = if tied { 0.0 } else { -0.3 * random() };
        let v = [random() * supply, random() * supply, 0.0, body * supply];
        for &u in unknowns {
            let name = system.name(u);
            let pin = match name.rsplit_once('#') {
                Some((_, "gate")) => 1,
                Some((_, "source")) => 2,
                Some((_, "drain")) => 0,
                Some(_) => 3,
                None => ["d", "g", "s", "b"].iter().position(|p| name.trim_start_matches("v(").starts_with(p)).unwrap(),
            };
            x[u as usize] = v[pin];
        }
    }
    let nothing = vec![0.0; t.limit_layout().len(t.n_blocks())];
    let cx = EvalCx {
        x: &x,
        from: &[],
        time: 0.0,
        charges: true,
        derivatives: true,
        limiting: Limiting::Adopt,
        gmin: 1e-12,
    };
    let mut r = eval_all(b, &cx, &nothing, 1);
    let before = r.limit.clone();
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_| {
            r.limit.copy_from_slice(&before);
            let start = Instant::now();
            let cx = EvalCx { x: black_box(&x), derivatives: slopes, limiting: Limiting::On, ..cx };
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
