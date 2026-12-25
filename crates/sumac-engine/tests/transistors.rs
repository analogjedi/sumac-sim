/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Nonlinear circuits built from the toy transistor.
mod toy;

use sumac_circuit::{Circuit, Device, Kind, Source, Sweep, SweepTarget, GROUND};
use sumac_device::testing::{check_batch, Checks};
use sumac_device::{lower, DeviceBuilder};
use sumac_engine::{Simulator, TranSpec};
use toy::{inverter, models, rings, ToyFet};

fn builders() -> Vec<&'static dyn DeviceBuilder> {
    let mut b = sumac_models::builders();
    b.insert(0, &ToyFet);
    b
}
fn sim(c: Circuit) -> Simulator {
    Simulator::new(c, &builders()).unwrap()
}

#[test]
fn the_toy_transistor_is_a_valid_model() {
    let sys = lower(&rings(1, 3), &builders()).unwrap();
    let mut seed = 1u64;
    let mut random = |lo: f64, hi: f64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        lo + (hi - lo) * (seed >> 40) as f64 / (1u64 << 24) as f64
    };
    // Body nodes stay near their supply in a working circuit. Every fourth
    // point ignores that: Newton's method visits such places too.
    for round in 0..400 {
        let mut x = vec![0.0; sys.len()];
        for u in 1..sys.len() {
            x[u] = match sys.name(u as u32) {
                n if round % 4 == 0 || !n.contains('#') => random(-0.3, 2.1),
                n if n.contains(".n#") => random(-0.3, 0.3),
                _ => random(1.5, 2.1),
            };
        }
        for b in &sys.batches {
            check_batch(b.as_ref(), &x, 1e-12, &Checks::default()).unwrap_or_else(|e| panic!("point {round}: {e}"));
        }
    }
}

#[test]
fn an_inverter_inverts() {
    let mut c = Circuit::new("");
    models(&mut c);
    let (a, b, vdd) = (c.node("a"), c.node("b"), c.node("vdd"));
    c.add(Device::new("vdd", Kind::VSource, &[vdd, GROUND]).with_source(Source::dc(1.8))).unwrap();
    let va = c.add(Device::new("va", Kind::VSource, &[a, GROUND]).with_source(Source::dc(0.0))).unwrap();
    inverter(&mut c, "x1", a, b, vdd);
    let mut s = sim(c);
    let mut curve = Vec::new();
    let sweep = Sweep { target: SweepTarget::Source(va), start: 0.0, stop: 1.8, step: 0.01 };
    s.dc_sweep(&[sweep], |_, x| curve.push(x[b as usize])).unwrap();
    assert!(curve[0] > 1.799 && curve[180] < 0.001, "{} {}", curve[0], curve[180]);
    assert!(curve.windows(2).all(|w| w[1] <= w[0] + 1e-6), "must fall steadily");
    println!("{:?} for {} points", s.stats(), curve.len());
}

fn frequency(times: &[f64], v: &[f64], level: f64) -> f64 {
    let mut up = Vec::new();
    for k in 1..v.len() {
        if v[k - 1] < level && v[k] >= level {
            up.push(times[k - 1] + (level - v[k - 1]) / (v[k] - v[k - 1]) * (times[k] - times[k - 1]));
        }
    }
    let half = up.len() / 2;
    (up.len() - 1 - half) as f64 / (up[up.len() - 1] - up[half])
}

#[test]
fn a_ring_oscillates_at_a_frequency_that_settles_with_tolerance() {
    let mut found = Vec::new();
    for reltol in [1e-3, 1e-4, 1e-5] {
        let mut c = rings(1, 11);
        c.options.reltol = reltol;
        let mut s = sim(c);
        let (mut t, mut v) = (Vec::new(), Vec::new());
        let start = std::time::Instant::now();
        s.run_transient(&TranSpec { step: 1e-11, stop: 1e-8, max_step: Some(1e-9), uic: false }, |time, x| {
            t.push(time);
            v.push(x[2]);
        })
        .unwrap();
        let f = frequency(&t, &v, 0.9);
        println!("reltol {reltol:e}: {:.4} GHz, {:?}, {:?}", f / 1e9, s.stats(), start.elapsed());
        found.push(f);
    }
    assert!((found[0] / found[2] - 1.0).abs() < 0.01 && (found[1] / found[2] - 1.0).abs() < 0.002, "{found:?}");
}

#[test]
fn threads_do_not_change_a_single_bit() {
    let run = |threads| {
        let mut c = rings(20, 7);
        c.options.threads = threads;
        let mut s = sim(c);
        let mut all = Vec::new();
        s.run_transient(&TranSpec { step: 1e-11, stop: 3e-10, max_step: None, uic: false }, |t, x| {
            all.push(t.to_bits());
            all.extend(x.iter().map(|v| v.to_bits()));
        })
        .unwrap();
        (all, s.threads())
    };
    let (one, n1) = run(1);
    let (three, n3) = run(3);
    let (six, n6) = run(6);
    assert_eq!((n1, n3, n6), (1, 3, 6));
    assert!(one == three && one == six);
}
