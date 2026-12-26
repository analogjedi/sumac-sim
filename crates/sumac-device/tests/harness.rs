/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The model checks are themselves checked: a correct diode must pass, and each
//! way of getting it wrong must be caught.
use sumac_device::testing::{check_batch, check_bend, check_limiting, Checks};
use sumac_device::{DeviceBatch, EvalCx, EvalFlags, EvalOut, Limiting, Topology};
use sumac_num::{Dual, F64s, Lane, LaneWith, SimdLane};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Bug {
    None,
    WrongSlope,
    WrongChargeSlope,
    MissingEntry,
    LeaksCurrent,
    UsesPosition,
    CurrentDependsOnCharges,
    ForgetsToAdopt,
    LimitsWithoutTangent,
    ClaimsToBeStraighter,
}

/// Junction with exponential current and square-root charge, two per lane.
struct Diodes {
    topo: Topology,
    is: Vec<f64>,
    bug: Bug,
}

impl Diodes {
    fn new(index: Vec<u32>, bug: Bug) -> Self {
        let n = index.len() / 2;
        let mut jacobian = vec![(0, 0), (0, 1), (1, 0), (1, 1)];
        if bug == Bug::MissingEntry {
            jacobian.pop();
        }
        Diodes {
            topo: Topology {
                devices: (0..n as u32).collect(),
                n_local: 2,
                n_private: 0,
                index,
                jacobian,
                block: 2,
                n_limit: 1,
                n_memory: 0,
                cost_ns: 10.0,
            },
            is: (0..n).map(|i| 1e-14 * (1.0 + i as f64)).collect(),
            bug,
        }
    }
}

fn junction<L: LaneWith<Dual<L, 1>>>(v: Dual<L, 1>, is: L) -> (Dual<L, 1>, Dual<L, 1>) {
    let k = |x: f64| L::splat(x);
    let i = ((v / k(0.02585)).exp() - k(1.0)) * is;
    let q = L::cond(
        v.v.is_lt(k(0.4)),
        || (k(1.0) - (k(1.0) - v / k(0.8)).sqrt()) * k(1.6e-12),
        || (v - k(0.4)) * k(1.4142135623730951e-12) + k((1.0 - 0.5f64.sqrt()) * 1.6e-12),
    );
    (i, q)
}

impl DeviceBatch for Diodes {
    fn topology(&self) -> &Topology {
        &self.topo
    }
    fn bend(&self, _: usize) -> f64 {
        0.02585 * if self.bug == Bug::ClaimsToBeStraighter { 1.1 } else { 1.0 }
    }
    fn eval(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        type L = F64s<2>;
        let t = &self.topo;
        let (rl, jl, ll) = (t.residual_layout(), t.jacobian_layout(), t.limit_layout());
        let mut flags = EvalFlags::default();
        for (slot, b) in blocks.clone().enumerate() {
            let inst = |w: usize| (b * 2 + w).min(t.n_inst() - 1);
            let v = L::from_fn(|w| {
                let at = inst(w) * 2;
                cx.x[t.index[at] as usize] - cx.x[t.index[at + 1] as usize]
            });
            let state = &mut out.limit[ll.len(slot)..ll.len(slot + 1)];
            let used = match cx.limiting {
                Limiting::Off | Limiting::Adopt => v,
                Limiting::Start => L::splat(0.6),
                Limiting::On => v.min(L::load(state) + 0.1),
            };
            let stores = match cx.limiting {
                Limiting::Off => false,
                Limiting::Adopt => self.bug != Bug::ForgetsToAdopt,
                _ => true,
            };
            if stores {
                used.store(state);
                flags.limited |= (0..2).any(|w| (used.get(w) - v.get(w)).abs() > 1e-6);
            }
            let mut is = L::from_fn(|w| self.is[inst(w)]);
            if self.bug == Bug::UsesPosition {
                is = is * (1.0 + slot as f64 * 1e-15);
            }
            let (mut i, mut q) = junction(Dual::<L, 1>::input(used, 0), is);
            if self.bug != Bug::LimitsWithoutTangent {
                i.v = i.v + i.d[0] * (v - used);
                q.v = q.v + q.d[0] * (v - used);
            }
            match self.bug {
                Bug::WrongSlope => i.d[0] = i.d[0] * 1.01,
                Bug::WrongChargeSlope => q.d[0] = q.d[0] * 1.01,
                Bug::CurrentDependsOnCharges if cx.charges => i.v = i.v * 1.0001,
                _ => {}
            }
            let f = &mut out.f[rl.len(slot)..rl.len(slot + 1)];
            i.v.store(&mut f[0..]);
            let back = if self.bug == Bug::LeaksCurrent { i.v * -0.999 } else { -i.v };
            back.store(&mut f[2..]);
            if cx.charges {
                let o = &mut out.q[rl.len(slot)..rl.len(slot + 1)];
                q.v.store(&mut o[0..]);
                (-q.v).store(&mut o[2..]);
            }
            for (e, &(r, c)) in t.jacobian.iter().enumerate().filter(|_| cx.derivatives) {
                let sign = if r == c { 1.0 } else { -1.0 };
                let at = jl.len(slot) + e * 2;
                (i.d[0] * sign).store(&mut out.j[at..]);
                if cx.charges {
                    (q.d[0] * sign).store(&mut out.jc[at..]);
                }
            }
        }
        flags
    }
}

/// Five diodes (an odd number, so the last lane is padding) in a chain with one
/// grounded end and one device shorted onto a single node.
fn index() -> Vec<u32> {
    vec![1, 2, 2, 3, 3, 0, 1, 0, 2, 2]
}
const X: [f64; 4] = [0.0, 0.62, 0.05, -0.55];

#[test]
fn a_correct_model_passes() {
    let d = Diodes::new(index(), Bug::None);
    for scale in [1.0, 0.5, -0.7] {
        let x = X.map(|v| v * scale);
        check_batch(&d, &x, 1e-12, &Checks::default()).unwrap();
        check_bend(&d, &x, 1e-12).unwrap();
    }
    // Both requests are far above the state, so both limit to the same point.
    let state = vec![0.3; 6];
    check_limiting(&d, &state, &[0.0, 2.0, 0.0, 0.0], &[0.0, 2.5, 0.0, 0.0], 1e-12).unwrap();
}

#[test]
fn every_kind_of_mistake_is_caught() {
    for (bug, clue) in [
        (Bug::WrongSlope, "dF/dx"),
        (Bug::WrongChargeSlope, "dQ/dx"),
        (Bug::MissingEntry, "dF/dx"),
        (Bug::LeaksCurrent, "not conserved"),
        (Bug::UsesPosition, "how the work is split"),
        (Bug::CurrentDependsOnCharges, "when charges are not requested"),
        (Bug::ForgetsToAdopt, "adopted"),
    ] {
        let e = check_batch(&Diodes::new(index(), bug), &X, 1e-12, &Checks::default())
            .expect_err(&format!("{bug:?} went unnoticed"));
        assert!(e.contains(clue), "{bug:?} reported as: {e}");
    }
    let d = Diodes::new(index(), Bug::LimitsWithoutTangent);
    let e = check_limiting(&d, &[0.3; 6], &[0.0, 2.0, 0.0, 0.0], &[0.0, 2.5, 0.0, 0.0], 1e-12);
    assert!(e.expect_err("went unnoticed").contains("tangent"));
    let e = check_bend(&Diodes::new(index(), Bug::ClaimsToBeStraighter), &X, 1e-12);
    assert!(e.expect_err("went unnoticed").contains("bend length"));
}
