/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A processor can be told to round otherwise or to take very small numbers for zero, and
//! a library in the same process may have done so. Sumac says so then instead of
//! computing other numbers than everywhere else.

#![cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]

#[path = "../../sumac-num/tests/common/register.rs"]
mod register;

use sumac::{Design, Error, ErrorKind, LoadOptions, TranSpec};
use register::{Changed, CHANGES};
use std::path::Path;

const DECK: &str = "* a filter\nv1 a 0 sin(0 1 1k)\nr1 a b 1k\nc1 b 0 100n\n.tran 10u 1m\n.end\n";

fn under<T>(change: u64, what: impl FnOnce() -> Result<T, Error>) {
    let other = Changed::by(change);
    let answer = what();
    drop(other);
    let error = answer.err().unwrap_or_else(|| panic!("computed with {change:#x}"));
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert!(error.to_string().contains("has changed how this thread computes"), "{error}");
}

#[test]
fn another_rounding_is_refused() {
    let design = Design::parse(DECK, Path::new("filter.cir"), &LoadOptions::default()).unwrap();
    for &change in CHANGES {
        under(change, || design.run());
        under(change, || design.simulation());
    }
    assert!(design.run().is_ok());
}

/// The caller of a simulation may load another library between two steps.
#[test]
fn a_simulation_refuses_it_at_any_step() {
    let design = Design::parse(DECK, Path::new("filter.cir"), &LoadOptions::default()).unwrap();
    let spec = TranSpec { step: 1e-5, stop: 1e-3, max_step: None, uic: false };
    let steps = |disturb: bool| {
        let mut sim = design.simulation().unwrap();
        for &change in CHANGES.iter().filter(|_| disturb) {
            under(change, || sim.op().map(|_| ()));
            under(change, || sim.start(&spec));
        }
        sim.start(&spec).unwrap();
        let mut bits = Vec::new();
        while sim.time().unwrap() < spec.stop {
            for &change in CHANGES.iter().filter(|_| disturb) {
                under(change, || sim.propose(spec.stop));
            }
            sim.propose(spec.stop).unwrap();
            for &change in CHANGES.iter().filter(|_| disturb) {
                under(change, || sim.commit(false));
            }
            sim.commit(false).unwrap();
            bits.extend(sim.values().unwrap().iter().map(|v| v.to_bits()));
        }
        bits
    };
    // What was refused left no trace.
    assert_eq!(steps(true), steps(false));
}
