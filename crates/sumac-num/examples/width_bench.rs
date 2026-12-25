/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! How much does evaluating several instances at once help? Uses a kernel with
//! the same mix of operations as a compact MOSFET model: exp, ln, sqrt,
//! divisions, branches, and three derivatives.
use sumac_num::{Dual, F64s, LaneWith, SimdLane};
use std::hint::black_box;
use std::time::Instant;

#[inline(always)]
fn stage<L: LaneWith<Dual<L, 3>>>(vg: Dual<L, 3>, vd: Dual<L, 3>, vb: Dual<L, 3>, p: &[L; 8]) -> Dual<L, 3> {
    let k = |c: f64| L::splat(c);
    let phis = (p[0] - vb).max(Dual::constant(k(0.05)));
    let sq = phis.sqrt();
    let xd = p[1] * sq;
    let vth = p[2] + p[3] * sq - vd * p[4] * (-xd * k(0.3)).exp();
    let n = k(1.0) + p[5] / xd;
    let vt = k(0.0259);
    let arg = (vg - vth) / (n * vt);
    let vgst = L::cond(
        arg.v.is_gt(k(34.0)),
        || vg - vth,
        || n * vt * (arg.exp() + k(1.0)).ln(),
    );
    let mu = p[6] / (k(1.0) + vgst * p[7] + (vgst * vgst) * k(0.05));
    let vsat = (vgst + k(2.0) * vt) / (k(1.0) + vgst * k(0.4));
    let t = vsat - vd - k(0.01);
    let vdse = vsat - (t + (t * t + vsat * k(0.04)).sqrt()) * k(0.5);
    mu * vgst * vdse * (k(1.0) - vdse / (vgst + k(0.0518)) * k(0.5)) * (k(1.0) + (vd - vdse) * k(0.1))
}

fn run<L: SimdLane + LaneWith<Dual<L, 3>>>(n: usize, reps: usize) -> f64 {
    let v: Vec<[L; 3]> = (0..n / L::W)
        .map(|b| {
            let f = |s: f64, o: f64| L::from_fn(|i| (((b * L::W + i) as f64 * s).sin() + 1.0) * o);
            [f(0.7, 0.9), f(1.3, 0.9), f(2.1, -0.3)]
        })
        .collect();
    let p = [0.9, 1.1, 0.35, 0.5, 0.05, 0.3, 3e-3, 0.6].map(|x| L::splat(x));
    let mut best = f64::MAX;
    for _ in 0..7 {
        let t = Instant::now();
        let mut acc = L::default();
        for _ in 0..reps {
            for [g, d, b] in black_box(&v) {
                let (mut g, d, b) = (Dual::input(*g, 0), Dual::input(*d, 1), Dual::input(*b, 2));
                // Several stages make the body as long as a real model.
                for _ in 0..8 {
                    let i = stage(g, d, b, black_box(&p));
                    g = g + i;
                    acc += i.v + i.d[0] + i.d[1] + i.d[2];
                }
            }
        }
        black_box(acc);
        best = best.min(t.elapsed().as_secs_f64());
    }
    best / (reps * n) as f64 * 1e9
}

fn main() {
    let (n, r) = (1024, 100);
    println!("ns per instance (8 stages with 3 derivatives)");
    let base = run::<f64>(n, r);
    println!("  f64        {base:7.1}   1.00x");
    for (name, t) in [
        ("F64s<2>", run::<F64s<2>>(n, r)),
        ("F64s<4>", run::<F64s<4>>(n, r)),
        ("F64s<8>", run::<F64s<8>>(n, r)),
    ] {
        println!("  {name}    {t:7.1}   {:.2}x", base / t);
    }
}
