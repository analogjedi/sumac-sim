/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Milliohms at tens of volts next to package inductances, as in the subcircuits that vendors write for
//! power transistors. One last digit of 30 V is 1.8e-12 A in 2 milliohm, more than `abstol`, and no
//! arithmetic gets the current of the inductance beside it to a tenth of that. Such runs crawled with steps of a
//! picosecond while nothing happened.

use sumac::{Design, LoadOptions, Run};
use std::path::Path;

fn run(deck: &str, reltol: f64) -> Run {
    let deck = deck.replace("\n.tran", &format!("\n.options reltol={reltol:e}\n.tran"));
    let run = Design::parse(&deck, Path::new("milliohm.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    run
}

/// The named signal at time `t`, on a straight line between two rows.
fn at(run: &Run, name: &str, t: f64) -> f64 {
    let (time, v) = (run.plots[0].signal("time").unwrap(), run.plots[0].signal(name).unwrap());
    let k = time.partition_point(|s| *s < t).clamp(1, time.len() - 1);
    v[k - 1] + (v[k] - v[k - 1]) * (t - time[k - 1]) / (time[k] - time[k - 1])
}

/// With 7,555 to 58,305 rows before, and up to 24,254 points that no search found.
#[test]
fn a_transistor_in_its_package_does_not_crawl() {
    for (what, deck) in [("transistors", include_str!("milliohm/gate-charge.cir")), ("diodes", include_str!("milliohm/diodes.cir"))] {
        // A coarser `abstol` has always let these runs pass.
        let fine = run(&deck.replace("\n.tran", "\n.options abstol=1e-10\n.tran"), 1e-5);
        for reltol in [1e-3, 1e-4] {
            let r = run(deck, reltol);
            let (rows, work) = (r.plots[0].signal("time").unwrap().len(), &r.stats.analyses[0].work);
            assert!(work.diverged == 0 && rows < 2000, "{what} at {reltol:e}: {rows} rows, {} diverged", work.diverged);
            for name in ["v(d)", "v(g)", "v(x1.12)", "v(x1.5)"] {
                for k in 1..50 {
                    let t = 0.5e-6 * k as f64 + 0.13e-6;
                    let (v, right) = (at(&r, name, t), at(&fine, name, t));
                    assert!((v - right).abs() < 3.0 * reltol * 30.0, "{what} at {reltol:e}: {name} is {v} V at {t} s, not {right} V");
                }
            }
        }
    }
}

/// 87,275 rows before. What sets the steps now is the error of the steps themselves.
#[test]
fn a_half_bridge_in_its_packages_does_not_crawl() {
    let r = run(include_str!("milliohm/half-bridge.cir"), 1e-4);
    let (rows, work) = (r.plots[0].signal("time").unwrap().len(), &r.stats.analyses[0].work);
    assert!(work.diverged < 100 && rows < 25_000, "{rows} rows, {} diverged", work.diverged);
}
