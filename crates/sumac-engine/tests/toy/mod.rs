/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A small transistor model with the structure of a real one: smooth from
//! subthreshold to saturation, charges on all terminals, junction diodes, and a
//! resistive body network of three nodes that belong to the device alone.
//! It lets the engine be tested without any foundry model.
#![allow(dead_code)]

use sumac_circuit::{Circuit, Device, DeviceId, Kind, ModelCard, ModelKind, Source, Wave, GROUND};
use sumac_device::{
    BuildError, DeviceBatch, DeviceBuilder, EvalCx, EvalFlags, EvalOut, Limiting, NoiseSource, System, Topology, UnknownKind,
};
use sumac_num::{Dual, F64s, Lane, LaneWith, SimdLane};
use std::ops::Range;

const W: usize = 8;
const VT: f64 = 0.02585;
const R_BODY: f64 = 1.0 / 50.0;

pub struct ToyFet;

pub struct Fets {
    topo: Topology,
    /// Per instance: polarity, current scale, threshold, gate and junction
    /// capacitance.
    params: Vec<[f64; 5]>,
}

impl DeviceBuilder for ToyFet {
    fn claims(&self, c: &Circuit, dev: DeviceId) -> bool {
        c.devices[dev as usize].kind == Kind::Mosfet
    }
    fn build(&self, c: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        let (mut index, mut params) = (Vec::new(), Vec::new());
        for &id in devs {
            let d = &c.devices[id as usize];
            let p = if c.models[d.model.unwrap() as usize].kind == ModelKind::Nmos { 1.0 } else { -1.0 };
            let (w, l) = (d.params.get("w").unwrap(), d.params.get("l").unwrap());
            index.extend(&d.nodes);
            for n in ["db", "bp", "sb"] {
                index.push(sys.add_unknown(format!("{}#{n}", d.name), UnknownKind::Voltage));
            }
            let beta = if p > 0.0 { 3e-4 } else { 1e-4 } * w / l;
            params.push([p, 2.0 * 1.3 * beta * VT * VT, 0.45, 8e-3 * w * l + 3e-10 * w, 1e-9 * w]);
        }
        // Local order: d g s b, then db bp sb.
        let mut jacobian = Vec::new();
        for r in [0, 1, 2, 5] {
            jacobian.extend([0, 1, 2, 5].map(|c| (r, c)));
        }
        jacobian.extend([(0, 4), (4, 0), (4, 4), (2, 6), (6, 2), (6, 6)]);
        jacobian.extend([(3, 3), (3, 5), (5, 3), (4, 5), (5, 4), (6, 5), (5, 6), (3, 4), (4, 3), (3, 6), (6, 3)]);
        let topo = Topology {
            devices: devs.to_vec(),
            n_local: 7,
            n_private: 3,
            index,
            jacobian,
            block: W,
            n_limit: 2,
            n_memory: 0,
            cost_ns: 100.0,
        };
        sys.batches.push(Box::new(Fets { topo, params }));
        Ok(())
    }
}

/// ln(1 + e^u)
fn softplus<L: LaneWith<Dual<L, N>>, const N: usize>(u: Dual<L, N>) -> Dual<L, N> {
    L::cond(u.v.is_gt(L::splat(35.0)), || u, || (u.min(Dual::constant(L::splat(35.0))).exp() + L::splat(1.0)).ln())
}

impl Fets {
    /// With `N` = 3 derivatives, or with none.
    fn run<const N: usize>(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        type L = F64s<W>;
        let t = &self.topo;
        let (rl, jl, ll) = (t.residual_layout(), t.jacobian_layout(), t.limit_layout());
        let k = |c: f64| L::splat(c);
        let mut flags = EvalFlags::default();
        for (slot, b) in blocks.enumerate() {
            let inst = |w: usize| (b * W + w).min(t.n_inst() - 1);
            let v: [L; 7] = std::array::from_fn(|n| L::from_fn(|w| cx.x[t.index[inst(w) * 7 + n] as usize]));
            let [p, is, vth, cg, cj] = std::array::from_fn(|n| L::from_fn(|w| self.params[inst(w)][n]));

            // Channel, with voltages measured from the inner body node.
            let from_body = |n: usize, i: usize| Dual::<L, N>::input((v[n] - v[5]) * p, i);
            let (vd, vg, vs) = (from_body(0, 0), from_body(1, 1), from_body(2, 2));
            let vp = (vg - vth) / k(1.3);
            let fwd = softplus((vp - vs) / k(2.0 * VT));
            let rev = softplus((vp - vd) / k(2.0 * VT));
            let id = (fwd * fwd - rev * rev) * is;
            // Inversion charge shared by drain and source, the rest linear.
            let qi = (fwd + rev) * (cg * k(VT));
            let qg = qi + (vg - vd * k(0.5) - vs * k(0.5)) * (cg * k(0.3));
            let qd = -(qi * k(0.5)) - (vg - vd) * (cg * k(0.15));
            let qs = -(qi * k(0.5)) - (vg - vs) * (cg * k(0.15));

            // Junctions from the body to drain and source.
            let state = &mut out.limit[ll.len(slot)..ll.len(slot + 1)];
            let mut junction = |n: usize, body: usize, s: usize| {
                let ask = (v[body] - v[n]) * p;
                let used = match cx.limiting {
                    Limiting::Off | Limiting::Adopt => ask,
                    Limiting::Start => k(0.0),
                    Limiting::On => {
                        let old = L::load(&state[s * W..]);
                        L::select(ask.is_gt(k(0.6)), ask.min(old.max(k(0.6)) + 0.05), ask)
                    }
                };
                if cx.limiting != Limiting::Off {
                    used.store(&mut state[s * W..]);
                    flags.limited |= (0..W).any(|w| (used.get(w) - ask.get(w)).abs() > 1e-6);
                }
                // Straight on beyond 1.5 V, or the exponential would overflow.
                let capped = used.min(k(1.5));
                let e = (capped / k(VT)).exp();
                let slope = e * k(1e-15 / VT);
                let g = slope + cx.gmin;
                let i = (e - k(1.0)) * k(1e-15) + slope * (used - capped) + used * cx.gmin + g * (ask - used);
                (i * p, g, cj * (v[body] - v[n]), cj)
            };
            let (i_d, g_d, q_d, c_d) = junction(0, 4, 0);
            let (i_s, g_s, q_s, c_s) = junction(2, 6, 1);

            let zero = k(0.0);
            let mut f = [zero; 7];
            let mut q = [zero; 7];
            let mut g = [[zero; 7]; 7];
            let mut c = [[zero; 7]; 7];
            // Terminals of the channel, and the derivatives of what enters them.
            let none = Dual::constant(zero);
            let terminals = [(0, id, qd), (1, none, qg), (2, -id, qs), (5, none, -(qg + qd + qs))];
            for (r, i, qt) in terminals {
                f[r] = f[r] + i.v * p;
                q[r] = q[r] + qt.v * p;
                for n in 0..N {
                    g[r][n] = g[r][n] + i.d[n];
                    c[r][n] = c[r][n] + qt.d[n];
                    g[r][5] = g[r][5] - i.d[n];
                    c[r][5] = c[r][5] - qt.d[n];
                }
            }
            let mut two = |a: usize, b: usize, i: L, gi: L, qi: L, ci: L| {
                f[a] = f[a] + i;
                f[b] = f[b] - i;
                q[a] = q[a] + qi;
                q[b] = q[b] - qi;
                for (r, col, s) in [(a, a, 1.0), (a, b, -1.0), (b, a, -1.0), (b, b, 1.0)] {
                    g[r][col] = g[r][col] + gi * s;
                    c[r][col] = c[r][col] + ci * s;
                }
            };
            two(4, 0, i_d, g_d, q_d, c_d);
            two(6, 2, i_s, g_s, q_s, c_s);
            for (a, b) in [(3, 5), (4, 5), (6, 5), (3, 4), (3, 6)] {
                two(a, b, (v[a] - v[b]) * R_BODY, k(R_BODY), zero, zero);
            }

            let (rb, jb) = (rl.len(slot), jl.len(slot));
            for n in 0..7 {
                f[n].store(&mut out.f[rb + n * W..]);
                if cx.charges {
                    q[n].store(&mut out.q[rb + n * W..]);
                }
            }
            for (e, &(r, col)) in t.jacobian.iter().enumerate().filter(|_| N > 0) {
                g[r as usize][col as usize].store(&mut out.j[jb + e * W..]);
                if cx.charges {
                    c[r as usize][col as usize].store(&mut out.jc[jb + e * W..]);
                }
            }
        }
        flags
    }
}

impl DeviceBatch for Fets {
    fn topology(&self) -> &Topology {
        &self.topo
    }
    fn eval(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        if cx.derivatives { self.run::<3>(cx, blocks, out) } else { self.run::<0>(cx, blocks, out) }
    }

    fn depends_on_x_only(&self) -> bool {
        true
    }

    /// Thermal noise of the channel and flicker noise, as constants per device
    /// size: enough to test where noise goes, not how much there is.
    fn noise(&self, _cx: &EvalCx<'_>, i: usize, out: &mut Vec<NoiseSource>) {
        let size = self.params[i][1];
        out.push(NoiseSource { from: 0, to: 2, white: 1e-13 * size, flicker: 0.0, exponent: 1.0, label: "channel" });
        out.push(NoiseSource { from: 0, to: 2, white: 0.0, flicker: 1e-7 * size, exponent: 0.9, label: "flicker" });
        out.push(NoiseSource { from: 4, to: 5, white: 4.0 * 4.14e-21 * R_BODY, flicker: 0.0, exponent: 1.0, label: "body" });
    }
}

/// Two models: 0 is an N-channel transistor, 1 a P-channel one.
pub fn models(c: &mut Circuit) {
    for kind in [ModelKind::Nmos, ModelKind::Pmos] {
        c.add_model(ModelCard { name: format!("{kind:?}"), kind, params: Default::default() });
    }
}

pub fn inverter(c: &mut Circuit, name: &str, input: u32, output: u32, vdd: u32) {
    let fet = |t: &str, nodes: &[u32], model, w| {
        Device::new(format!("{name}.{t}"), Kind::Mosfet, nodes).with_model(model).with("w", w).with("l", 0.15e-6)
    };
    c.add(fet("n", &[output, input, GROUND, GROUND], 0, 1e-6)).unwrap();
    c.add(fet("p", &[output, input, vdd, vdd], 1, 2e-6)).unwrap();
}

/// `rings` independent ring oscillators of `stages` inverters on one supply that
/// is switched on at the start.
pub fn rings(rings: usize, stages: usize) -> Circuit {
    let mut c = Circuit::new("rings");
    models(&mut c);
    let vdd = c.node("vdd");
    let on = Wave::Pulse { v1: 0.0, v2: 1.8, delay: 0.0, rise: 1e-10, fall: 1e-10, width: 1.0, period: 2.0, cycles: 0.0 };
    c.add(Device::new("vdd", Kind::VSource, &[vdd, GROUND]).with_source(Source::wave(on))).unwrap();
    for r in 0..rings {
        let nodes: Vec<u32> = (0..stages).map(|s| c.node(&format!("r{r}.{s}"))).collect();
        for s in 0..stages {
            inverter(&mut c, &format!("x{r}.{s}"), nodes[s], nodes[(s + 1) % stages], vdd);
        }
        // A little asymmetry, or a perfectly balanced ring would never start.
        c.add(Device::new(format!("c{r}"), Kind::Capacitor, &[nodes[0], GROUND]).with("c", 2e-15)).unwrap();
    }
    c
}
