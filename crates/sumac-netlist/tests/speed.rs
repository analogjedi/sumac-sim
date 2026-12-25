/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Timing, not run by default:
//! `cargo test --release -p sumac-netlist --test speed -- --ignored --nocapture`

mod common;

use sumac_netlist::{Deck, Dialect, Variant};
use std::path::Path;
use std::time::Instant;

fn median(what: &str, mut once: impl FnMut()) {
    let mut times: Vec<f64> = (0..9)
        .map(|_| {
            let t = Instant::now();
            once();
            t.elapsed().as_secs_f64()
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!("{what}: {:.2} ms (median of 9, {:.2} to {:.2})", times[4] * 1e3, times[0] * 1e3, times[8] * 1e3);
}

/// Inverters of several sizes, with everything a layout extractor would write.
fn inverters(lib: &Path, section: &str, n: usize) -> String {
    let mut text = format!(
        "inverters\n.lib '{}' {section}\n.option wnflag=1\nvdd vdd 0 1.8\nvin n0 0 0.9\n\
         .subckt inv a y vdd vss wn=1 wp=2 l=0.15\n\
         xn y a vss vss sky130_fd_pr__nfet_01v8 w='wn' l=l nf=1 ad='wn*0.29' as='wn*0.29' pd='2*(wn+0.29)' ps='2*(wn+0.29)' m=1\n\
         xp y a vdd vdd sky130_fd_pr__pfet_01v8 w='wp' l=l nf=1 ad='wp*0.29' as='wp*0.29' pd='2*(wp+0.29)' ps='2*(wp+0.29)' m=1\n\
         .ends\n",
        lib.display()
    );
    for k in 0..n / 2 {
        let (wn, wp) = ([0.65, 1.0, 2.0, 3.0][k % 4], [1.0, 2.0, 3.0, 5.0][k % 4]);
        text += &format!("x{k} n{k} n{} vdd 0 inv wn={wn} wp={wp}\n", k + 1);
    }
    text + ".tran 1p 1n\n"
}

#[test]
#[ignore]
fn load_and_elaborate() {
    let Some(lib) = common::sky130() else { return };
    for (section, n) in [("tt", 100), ("tt", 10_000), ("tt_mm", 100), ("tt_mm", 1000)] {
        let text = inverters(&lib, section, n);
        let path = Path::new("t.cir");
        let load = || Deck::parse(&text, path, &Dialect::default()).unwrap();
        median(&format!("{section}, load"), || drop(load()));
        let deck = load();
        let run = || deck.elaborate(&Variant::default()).unwrap_or_else(|e| panic!("{e}"));
        median(&format!("{section}, elaborate {n} transistors"), || drop(run()));
        median(&format!("{section}, both"), || drop(load().elaborate(&Variant::default())));
        let c = run();
        println!("{} devices, {} nodes, {} model cards, {} warnings", c.devices.len(), c.node_count(), c.models.len(), c.warnings.len());
        for w in &c.warnings {
            println!("  {w}");
        }
    }
}
