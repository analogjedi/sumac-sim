// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A host steps the circuit itself. It may look at a step and take a shorter one in its place, and what
//! it has only looked at must leave nothing behind: co-simulation rests on that.

use sumac::circuit::Analysis;
use sumac::{Design, LoadOptions, Simulation, TranSpec};
use std::path::PathBuf;

/// The circuits in `tests` on which something of a replaced proposal once lived on, each with what it was.
const CIRCUITS: [(&str, usize); 6] = [
    // The point from which it had gone back to the beginning of a jump.
    ("power/decks/half-bridge.cir", 300),
    // Pivots chosen for a matrix of the proposal, for steps and for jumps.
    ("power/decks/flyback-k1-transit.cir", 250),
    ("power/decks/phase-shifted-bridge.cir", 120),
    // The work of a factorization that is done again, which had a say in when the watch asks.
    ("bits/decks/reservoir.cir", 250),
    // The inner point of a first step in two stages, where a careful search begins.
    ("fuzz/found/pump.cir", 250),
    // Lengths of steps that had been refused.
    ("fuzz/found/creep-noise.cir", 250),
];

fn started(name: &str) -> (Simulation, TranSpec) {
    let path = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests")).join(name);
    let design = Design::load(&path, &LoadOptions::default()).unwrap();
    let spec = |a: &Analysis| match *a {
        Analysis::Tran { step, stop, max_step, uic, .. } => Some(TranSpec { step, stop, max_step, uic }),
        _ => None,
    };
    let spec = design.circuit().unwrap().analyses.iter().find_map(spec).unwrap();
    let mut s = design.simulation().unwrap();
    s.start(&spec).unwrap();
    (s, spec)
}

/// Numbers from 0 to 1 that look random.
struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as f64 / (1u64 << 31) as f64
    }
}

/// Times and values of so many steps. With `dice`, each is only taken after it and up to two
/// others that end anywhere before it have been proposed.
fn steps(name: &str, count: usize, dice: Option<u64>) -> Vec<Vec<u64>> {
    let (mut s, spec) = started(name);
    let mut dice = dice.map(Dice);
    let mut all = Vec::new();
    while all.len() < count && s.time().unwrap() < spec.stop {
        if let Some(dice) = &mut dice {
            let from = s.time().unwrap();
            let to = s.propose(spec.stop).unwrap();
            for _ in 0..(3.0 * dice.roll()) as u32 {
                s.propose(from + (to - from) * (0.02 + 0.96 * dice.roll())).unwrap_or_else(|e| panic!("{name}: {e}"));
            }
        }
        s.propose(spec.stop).unwrap_or_else(|e| panic!("{name}, step {}: {e}", all.len()));
        s.commit(false).unwrap();
        all.push([s.time().unwrap()].iter().chain(s.values().unwrap()).map(|v| v.to_bits()).collect());
    }
    all
}

#[test]
fn a_proposal_that_is_replaced_leaves_nothing() {
    for (name, count) in CIRCUITS {
        let plain = steps(name, count, None);
        for seed in 1..=10 {
            let looked = steps(name, count, Some(seed));
            let first = plain.iter().zip(&looked).position(|(a, b)| a != b);
            assert!(first.is_none() && plain.len() == looked.len(), "{name}, seed {seed}: step {first:?} is another one");
        }
    }
}

/// A host whose limit falls into the femtosecond in which a jump is crossed gets no error: the circuit
/// waits there, and the jump begins that much later.
#[test]
fn a_limit_within_a_jump_is_no_reason_to_stop() {
    for name in ["power/decks/half-bridge.cir", "power/decks/boost-sync.cir"] {
        for seed in 1..=8 {
            let (mut s, spec) = started(name);
            let mut dice = Dice(seed);
            for step in 0..400 {
                if s.time().unwrap() >= spec.stop {
                    break;
                }
                let from = s.time().unwrap();
                let to = s.propose(spec.stop).unwrap_or_else(|e| panic!("{name}, seed {seed}, step {step}: {e}"));
                if dice.roll() < 0.4 {
                    let limit = from + (to - from) * (0.02 + 0.96 * dice.roll());
                    let end = s.propose(limit).unwrap_or_else(|e| panic!("{name}, seed {seed}, step {step} to {limit:e}: {e}"));
                    assert!(end > from && end <= limit);
                }
                s.commit(false).unwrap();
                assert!(s.time().unwrap() > from);
            }
        }
    }
}
