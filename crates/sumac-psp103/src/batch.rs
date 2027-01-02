//! Batched SIMD evaluation, Newton step limiting, Jacobian stamping, noise and
//! operating-point reporting for PSP 103.8.2 (`psp103va`).
//!
//! This file is part of the translation of PSP 103.8.2 and JUNCAP 200.6.2; see
//! `LICENSE-PSP103` for the copyright notice and terms of NXP Semiconductors,
//! Delft University of Technology, and CEA.

use crate::equations::{evaluate_mos, evaluate_noise_point, NOI_WHITE};
use crate::juncap::{eval_juncap, JuncapSide};
use crate::macros::*;
use crate::report;
use crate::scaling::{ScaledParams, Shape};
use sumac_bsim4::limiting;
use sumac_circuit::DeviceId;
use sumac_device::{
    DeviceBatch, EvalCx, EvalFlags, EvalOut, Limiting, NoiseSource, Paths, Rule, Topology, Unknown,
};
use sumac_num::{Dual, Lane, MaskOps};
use std::collections::BTreeSet;
use std::ops::Range;

/// Maximum number of local unknowns on one `psp103va` instance:
/// 4 external (`D, G, S, B`) + up to 7 collapsible parasitic nodes
/// (`GP, SI, DI, BI, BP, BS, BD`) + 1 optional correlated-noise node (`NOI`),
/// with the ground to which that one is tied.
pub const MAX_LOCAL: usize = 13;

/// Local node numbers of a [`Batch`]. Any collapsed internal node shares the
/// local index of the node it collapses onto.
#[derive(Clone, Copy, Debug)]
pub struct Nodes {
    pub d: usize,
    pub g: usize,
    pub s: usize,
    pub b: usize,
    pub gp: usize,
    pub si: usize,
    pub di: usize,
    pub bi: usize,
    pub bp: usize,
    pub bs: usize,
    pub bd: usize,
    pub noi: usize,
    /// Ground, behind the pins, where there is `noi`. The Verilog-A ties its noise nodes there,
    /// too: tied to the inner source, a large time constant of the noise would drown the
    /// conductances of that node.
    pub gnd: usize,
}

impl Nodes {
    pub fn new(shape: Shape) -> (Nodes, Vec<&'static str>) {
        let (d, g, s, b) = (0, 1, 2, 3);
        let (pins, gnd) = if shape.has_noi { (5, 4) } else { (4, s) };
        let mut names = Vec::new();
        let mut node = |exists: bool, name: &'static str, otherwise: usize| {
            if exists {
                names.push(name);
                pins + names.len() - 1
            } else {
                otherwise
            }
        };
        let gp = node(shape.has_rg, "gate", g);
        let si = node(shape.has_rse, "source", s);
        let di = node(shape.has_rde, "drain", d);
        let bi = node(shape.has_rwell, "well", b);
        let bp = node(shape.has_rbulk, "body", bi);
        let bs = node(shape.has_rjuns, "sbody", bi);
        let bd = node(shape.has_rjund, "dbody", bi);
        let noi = node(shape.has_noi, "noi", s);
        (
            Nodes { d, g, s, b, gp, si, di, bi, bp, bs, bd, noi, gnd },
            names,
        )
    }

    /// Intrinsic four-terminal pins `[gp, di, si, bp]`.
    #[inline(always)]
    pub fn pins(&self) -> [usize; 4] {
        [self.gp, self.di, self.si, self.bp]
    }

    /// Distinct local nodes whose voltages relative to `si` enter nonlinear
    /// equations and are tracked in `out.limit`.
    pub fn limited(&self) -> Vec<usize> {
        let mut list = vec![self.di, self.gp, self.bp];
        for cand in [self.bd, self.bs] {
            if cand != self.si && !list.contains(&cand) {
                list.push(cand);
            }
        }
        list
    }
}

const AMONG_PINS: usize = 16;

/// Sparsity pattern of one instance's local Jacobian.
pub struct Pattern {
    pub entries: Vec<(u8, u8)>,
    slots: [[u8; MAX_LOCAL]; MAX_LOCAL],
}

impl Pattern {
    pub fn new(shape: Shape, nodes: &Nodes) -> Self {
        let mut all = BTreeSet::new();
        let mut connect = |rows: &[usize], cols: &[usize]| {
            for &r in rows {
                for &c in cols {
                    all.insert((r as u8, c as u8));
                }
            }
        };

        let pairs = [
            (nodes.g, nodes.gp),
            (nodes.s, nodes.si),
            (nodes.d, nodes.di),
            (nodes.b, nodes.bi),
            (nodes.bp, nodes.bi),
            (nodes.bs, nodes.bi),
            (nodes.bd, nodes.bi),
            (nodes.bs, nodes.si),
            (nodes.bd, nodes.di),
        ];
        for (p, q) in pairs {
            if p != q {
                connect(&[p, q], &[p, q]);
            }
        }
        if shape.has_noi {
            connect(
                &[nodes.noi, nodes.gnd, nodes.gp, nodes.di, nodes.si],
                &[nodes.noi, nodes.gnd, nodes.gp, nodes.di, nodes.si, nodes.bp],
            );
        }

        let pins = nodes.pins();
        let mut entries: Vec<(u8, u8)> = pins
            .into_iter()
            .flat_map(|r| pins.map(|c| (r as u8, c as u8)))
            .collect();
        for e in all {
            if !entries.contains(&e) {
                entries.push(e);
            }
        }
        let mut slots = [[u8::MAX; MAX_LOCAL]; MAX_LOCAL];
        for (k, &(r, c)) in entries.iter().enumerate() {
            slots[r as usize][c as usize] = k as u8;
        }
        Pattern { entries, slots }
    }
}

/// One elaborated `psp103va` transistor ready to be grouped into a [`Batch`].
pub struct Member {
    pub device: DeviceId,
    pub param_idx: u32,
    pub unknowns: Vec<Unknown>,
    /// Starting `[vds, vgs, vbs]` in NMOS polarity.
    pub start: [f64; 3],
}

struct Block<L> {
    param_set: u32,
    start: [L; 3],
}

/// What a source or drain junction gives at 0 V: current, conductance, charge and capacitance.
///
/// Where the source of a transistor is tied to its body, as in most digital circuits, the
/// junction between the two stays at 0 V all the time. The full JUNCAP is a third of the work
/// of a transistor, and so its answer there is worked out once for each set of parameters.
pub(crate) struct AtZero<L> {
    i: L,
    g: L,
    q: L,
    c: L,
}

impl<L: Real> AtZero<L> {
    fn new(side: &JuncapSide<L>) -> Self {
        let (i, q) = eval_juncap(side, Dual::<L, 1>::input(L::splat(0.0), 0), true);
        Self { i: i.v, g: i.d[0], q: q.v, c: q.d[0] }
    }
}

/// [`eval_juncap`], or its answer at 0 V if all lanes are there.
#[inline(always)]
pub(crate) fn junction<L: Real + DualLane<N>, const N: usize>(
    side: &JuncapSide<L>,
    at_zero: &AtZero<L>,
    v: Dual<L, N>,
    with_charges: bool,
) -> (Dual<L, N>, Dual<L, N>) {
    let zero = L::splat(0.0);
    if L::all(v.v.is_le(zero).and(v.v.is_ge(zero))) {
        let at = |value: L, slope: L| Dual { v: value, d: v.d.map(|d| d * slope) };
        let charge = if with_charges { at(at_zero.q, at_zero.c) } else { cf(0.0) };
        return (at(at_zero.i, at_zero.g), charge);
    }
    eval_juncap(side, v, with_charges)
}

pub struct Batch<L: Real> {
    pub topology: Topology,
    pub shape: Shape,
    pub nodes: Nodes,
    limited: Vec<usize>,
    bend: Vec<f64>,
    pattern: Pattern,
    gather: Vec<Unknown>,
    params: Vec<ScaledParams<L>>,
    /// The junctions of source and drain at 0 V, for each of `params`.
    at_zero: Vec<[AtZero<L>; 2]>,
    blocks: Vec<Block<L>>,
    scalar_params: Vec<ScaledParams<f64>>,
    param_of: Vec<u32>,
}

/// Time to evaluate one transistor of the SG13G2 kit with slopes in nanoseconds, from
/// `examples/speed.rs` on an Apple M3 Max.
const COST_NS: f64 = 1100.0;

struct Shared {
    uniform: Vec<Option<u32>>,
}

impl Shared {
    fn new(n: usize) -> Self {
        Self { uniform: vec![None; n] }
    }

    fn find<T>(
        &mut self,
        lanes: impl Iterator<Item = u32>,
        sets: &mut Vec<T>,
        make: impl FnOnce() -> T,
    ) -> u32 {
        let lanes: Vec<u32> = lanes.collect();
        let is_uniform = lanes.iter().all(|&l| l == lanes[0]);
        if is_uniform {
            if let Some(known) = self.uniform[lanes[0] as usize] {
                return known;
            }
        }
        let new = sets.len() as u32;
        sets.push(make());
        if is_uniform {
            self.uniform[lanes[0] as usize] = Some(new);
        }
        new
    }
}

impl<L: Real> Batch<L> {
    pub fn new(shape: Shape, members: &[Member], all_params: &[ScaledParams<f64>]) -> Self {
        let (nodes, own) = Nodes::new(shape);
        let n_local = 4 + usize::from(shape.has_noi) + own.len();
        let limited = nodes.limited();
        let pattern = Pattern::new(shape, &nodes);

        // Compact the distinct scalar parameter sets actually used by this batch.
        let mut remap = vec![u32::MAX; all_params.len()];
        let mut scalar_params = Vec::new();
        let mut param_of = Vec::with_capacity(members.len());
        for m in members {
            let old = m.param_idx as usize;
            let idx = if remap[old] != u32::MAX {
                remap[old]
            } else {
                let k = scalar_params.len() as u32;
                scalar_params.push(all_params[old]);
                remap[old] = k;
                k
            };
            param_of.push(idx);
        }

        let bend: Vec<f64> = param_of
            .iter()
            .map(|&idx| scalar_params[idx as usize].bend())
            .collect();

        let mut batch = Batch {
            topology: Topology {
                devices: members.iter().map(|m| m.device).collect(),
                n_local,
                n_private: own.len(),
                index: members.iter().flat_map(|m| m.unknowns.iter().copied()).collect(),
                jacobian: pattern.entries.clone(),
                block: L::W,
                n_limit: 1 + limited.len(),
                n_memory: 0,
                cost_ns: COST_NS,
            },
            shape,
            nodes,
            limited,
            bend,
            pattern,
            gather: Vec::new(),
            params: Vec::new(),
            at_zero: Vec::new(),
            blocks: Vec::new(),
            scalar_params,
            param_of,
        };

        let mut shared = Shared::new(batch.scalar_params.len());
        for (chunk_idx, chunk) in members.chunks(L::W).enumerate() {
            let base = chunk_idx * L::W;
            let lane_member = |k: usize| &chunk[k.min(chunk.len() - 1)];
            let lane_pidx = |k: usize| batch.param_of[base + k.min(chunk.len() - 1)];
            let sp_ref = &batch.scalar_params;
            let param_set = shared.find(
                (0..L::W).map(lane_pidx),
                &mut batch.params,
                || ScaledParams::gather(shape.swjunexp, |k| sp_ref[lane_pidx(k) as usize]),
            );
            batch.blocks.push(Block {
                param_set,
                start: std::array::from_fn(|i| L::from_fn(|k| lane_member(k).start[i])),
            });
            for local in 0..n_local {
                batch
                    .gather
                    .extend((0..L::W).map(|k| lane_member(k).unknowns[local]));
            }
        }
        batch.at_zero = batch.params.iter().map(|p| [&p.juncap_s, &p.juncap_d].map(AtZero::new)).collect();
        batch
    }

    #[inline(always)]
    fn voltages(&self, x: &[f64], block: usize, sign: L) -> [L; MAX_LOCAL] {
        let n = self.topology.n_local;
        let from = &self.gather[block * n * L::W..][..n * L::W];
        let mut v = [L::splat(0.0); MAX_LOCAL];
        for (v, from) in v.iter_mut().zip(from.chunks_exact(L::W)) {
            *v = L::from_fn(|k| x[from[k] as usize]) * sign;
        }
        v
    }

    fn start(&self, v: &mut [L; MAX_LOCAL], start: &[L; 3]) {
        let n = &self.nodes;
        let [vds, vgs, vbs] = *start;
        v[n.di] = vds;
        v[n.gp] = vgs;
        v[n.bp] = vbs;
        if n.bd != n.bp && n.bd != n.si {
            v[n.bd] = vbs;
        }
        if n.bs != n.bp && n.bs != n.bd && n.bs != n.si {
            v[n.bs] = vbs;
        }
    }

    #[inline(always)]
    fn restrict(
        &self,
        new: &[L; MAX_LOCAL],
        old: &[L; MAX_LOCAL],
        vth: L,
        v: &mut [L; MAX_LOCAL],
    ) {
        let n = &self.nodes;
        let zero = L::splat(0.0);
        let (vds, vds0) = (new[n.di], old[n.di]);

        let forward = vds0.is_ge(zero);
        let vg = L::select(forward, new[n.gp], new[n.gp] - vds);
        let vg0 = L::select(forward, old[n.gp], old[n.gp] - vds0);
        let vg1 = limiting::gate(vg, vg0, vth);
        let moved = L::select(forward, vg1 - (new[n.gp] - vds), new[n.gp] - vg1);
        let vds1 = L::select(differ(vg1, vg), moved, vds);
        let vds1 = L::select(
            forward,
            limiting::drain(vds1, vds0),
            limiting::drain_reversed(vds1, vds0),
        );
        v[n.di] = vds1;

        let gate = |nw: L, ol: L| limiting::gate(nw, ol, vth);
        let side = Side { forward, vds, vds0, vds1 };
        v[n.gp] = side.restrict(new[n.gp], old[n.gp], gate);

        let vcrit = limiting::vcrit();
        let junction = |nw: L, ol: L| limiting::junction(nw, ol, limiting::VT, vcrit);
        let side_j = Side { forward: vds1.is_ge(zero), ..side };
        v[n.bp] = side_j.restrict(new[n.bp], old[n.bp], junction);
        if n.bd != n.bp && n.bd != n.si {
            v[n.bd] = side_j.restrict(new[n.bd], old[n.bd], junction);
        }
        if n.bs != n.bp && n.bs != n.bd && n.bs != n.si {
            v[n.bs] = Side { vds: vds1, ..side_j }.restrict(new[n.bs], old[n.bs], junction);
        }
    }

    fn eval_block_slopes(&self, cx: &EvalCx<'_>, index: usize, out: EvalOut<'_>) -> bool {
        let block = &self.blocks[index];
        let p = &self.params[block.param_set as usize];
        let [at_zero_s, at_zero_d] = &self.at_zero[block.param_set as usize];
        let n = &self.nodes;
        let zero = L::splat(0.0);

        let nodes = self.voltages(cx.x, index, p.chnl_type);
        let mut wanted = nodes;
        for v in &mut wanted[..self.topology.n_local] {
            *v -= nodes[n.si];
        }
        let mut used = wanted;
        match cx.limiting {
            Limiting::Off | Limiting::Adopt => {}
            Limiting::Start => self.start(&mut used, &block.start),
            Limiting::On => {
                let vth = L::load(out.limit);
                let mut old = [zero; MAX_LOCAL];
                for (&node, state) in self.limited.iter().zip(out.limit[L::W..].chunks_exact(L::W))
                {
                    old[node] = L::load(state);
                }
                let small = L::splat(0.5 * limiting::SMALL_STEP);
                if !self
                    .limited
                    .iter()
                    .all(|&k| L::all((wanted[k] - old[k]).abs().is_lt(small)))
                {
                    self.restrict(&wanted, &old, vth, &mut used);
                }
            }
        }
        let limited = match cx.limiting {
            Limiting::Off | Limiting::Adopt => false,
            Limiting::Start => true,
            Limiting::On => self
                .limited
                .iter()
                .any(|&k| L::any(differ(used[k], wanted[k]))),
        };

        let step = |k: usize| wanted[k] - used[k];
        let between = |a: usize, b: usize| (nodes[a] - nodes[b]) - (step(a) - step(b));

        let v_gp_si = Dual::<L, 3>::input(between(n.gp, n.si), 0);
        let v_di_si = Dual::<L, 3>::input(between(n.di, n.si), 1);
        let v_bp_si = Dual::<L, 3>::input(between(n.bp, n.si), 2);

        let mos = evaluate_mos(p, self.shape, v_gp_si, v_di_si, v_bp_si, cx.charges);

        let (ijun_s, qjun_s) = if self.shape.swjuncap {
            let vjun_s = Dual::<L, 1>::input(between(n.bs, n.si), 0);
            junction(&p.juncap_s, at_zero_s, vjun_s, cx.charges)
        } else {
            (cf(0.0), cf(0.0))
        };
        let (ijun_d, qjun_d) = if self.shape.swjuncap {
            let vjun_d = Dual::<L, 1>::input(between(n.bd, n.di), 0);
            junction(&p.juncap_d, at_zero_d, vjun_d, cx.charges)
        } else {
            (cf(0.0), cf(0.0))
        };

        if cx.limiting != Limiting::Off {
            mos.vth.store(&mut out.limit[..L::W]);
            for (&node, state) in self
                .limited
                .iter()
                .zip(out.limit[L::W..].chunks_exact_mut(L::W))
            {
                used[node].store(state);
            }
        }

        let u_noi = if self.shape.has_noi { between(n.noi, n.gnd) } else { zero };
        let gmin = L::splat(cx.gmin) * p.m_factor;

        // ---- Stamp static currents & conductances ----
        let mut fi = Sums::new(&self.pattern, out.j);
        fi.begin_pins(n, p.scale_i, [mos.i_gp, mos.i_di, mos.i_si, mos.i_bp]);
        if self.shape.swjuncap {
            fi.add_between(n.bs, n.si, ijun_s * p.scale_i);
            fi.add_between(n.bd, n.di, ijun_d * p.scale_i);
        }
        let v_di_bp = between(n.di, n.bp);
        fi.add_between(n.di, n.bp, Dual { v: gmin * v_di_bp, d: [gmin] });
        let v_si_bp = between(n.si, n.bp);
        fi.add_between(n.si, n.bp, Dual { v: gmin * v_si_bp, d: [gmin] });
        if self.shape.has_noi {
            let one = L::splat(1.0);
            fi.add_between(n.noi, n.gnd, Dual { v: u_noi, d: [one] });
            fi.add_noi_controlled(n, n.di, n.si, mos.noi_kd, u_noi);
        }
        if limited {
            fi.extrapolate(step);
        }
        stamp_resistors(&mut fi, self.shape, n, p, &nodes);
        fi.finish(p.chnl_type, self.topology.n_local, out.f);

        // ---- Stamp dynamic charges & capacitances ----
        if cx.charges {
            let mut fq = Sums::new(&self.pattern, out.jc);
            fq.begin_pins(n, p.scale_i, [mos.q_gp, mos.q_di, mos.q_si, mos.q_bp]);
            if self.shape.swjuncap {
                fq.add_between(n.bs, n.si, qjun_s * p.scale_i);
                fq.add_between(n.bd, n.di, qjun_d * p.scale_i);
            }
            if self.shape.has_noi {
                fq.add_noi_controlled(n, n.noi, n.gnd, mos.noi_tau, u_noi);
                let half_kg = mos.noi_kg * L::splat(-0.5);
                fq.add_noi_controlled(n, n.gp, n.si, half_kg, u_noi);
                fq.add_noi_controlled(n, n.gp, n.di, half_kg, u_noi);
                fq.add_noi_controlled(n, n.di, n.si, mos.noi_kd * mos.noi_tau, u_noi);
            }
            if limited {
                fq.extrapolate(step);
            }
            fq.finish(p.chnl_type, self.topology.n_local, out.q);
        }

        limited
    }

    fn eval_values(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        let n = &self.nodes;
        let n_local = self.topology.n_local;
        let nf = n_local * L::W;
        let zero = L::splat(0.0);

        for (k, index) in blocks.enumerate() {
            let block = &self.blocks[index];
            let p = &self.params[block.param_set as usize];
            let [at_zero_s, at_zero_d] = &self.at_zero[block.param_set as usize];
            let nodes = self.voltages(cx.x, index, p.chnl_type);
            #[allow(clippy::eq_op)]
            let between = |a: usize, b: usize| (nodes[a] - nodes[b]) - (zero - zero);

            let v_gp_si = Dual::<L, 0>::constant(between(n.gp, n.si));
            let v_di_si = Dual::<L, 0>::constant(between(n.di, n.si));
            let v_bp_si = Dual::<L, 0>::constant(between(n.bp, n.si));

            let mos = evaluate_mos(p, self.shape, v_gp_si, v_di_si, v_bp_si, cx.charges);

            let (ijun_s, qjun_s) = if self.shape.swjuncap {
                let vjun_s = Dual::<L, 0>::constant(between(n.bs, n.si));
                junction(&p.juncap_s, at_zero_s, vjun_s, cx.charges)
            } else {
                (cf(0.0), cf(0.0))
            };
            let (ijun_d, qjun_d) = if self.shape.swjuncap {
                let vjun_d = Dual::<L, 0>::constant(between(n.bd, n.di));
                junction(&p.juncap_d, at_zero_d, vjun_d, cx.charges)
            } else {
                (cf(0.0), cf(0.0))
            };

            let u_noi = if self.shape.has_noi { between(n.noi, n.gnd) } else { zero };
            let gmin = L::splat(cx.gmin) * p.m_factor;

            let mut fi = [zero; MAX_LOCAL];
            fi[n.gp] = mos.i_gp.v * p.scale_i;
            fi[n.di] = mos.i_di.v * p.scale_i;
            fi[n.si] = mos.i_si.v * p.scale_i;
            fi[n.bp] = mos.i_bp.v * p.scale_i;
            let add_val = |arr: &mut [L; MAX_LOCAL], a: usize, b: usize, flow: L| {
                arr[a] += flow;
                arr[b] -= flow;
            };
            if self.shape.swjuncap {
                add_val(&mut fi, n.bs, n.si, ijun_s.v * p.scale_i);
                add_val(&mut fi, n.bd, n.di, ijun_d.v * p.scale_i);
            }
            add_val(&mut fi, n.di, n.bp, gmin * between(n.di, n.bp));
            add_val(&mut fi, n.si, n.bp, gmin * between(n.si, n.bp));
            if self.shape.has_noi {
                add_val(&mut fi, n.noi, n.gnd, u_noi);
                add_val(&mut fi, n.di, n.si, mos.noi_kd.v * u_noi);
            }
            stamp_resistors_val(&mut fi, self.shape, n, p, &nodes);
            let out_f = &mut out.f[k * nf..][..nf];
            for (val, dst) in fi[..n_local].iter().zip(out_f.chunks_exact_mut(L::W)) {
                (*val * p.chnl_type).store(dst);
            }

            if cx.charges {
                let mut fq = [zero; MAX_LOCAL];
                fq[n.gp] = mos.q_gp.v * p.scale_i;
                fq[n.di] = mos.q_di.v * p.scale_i;
                fq[n.si] = mos.q_si.v * p.scale_i;
                fq[n.bp] = mos.q_bp.v * p.scale_i;
                if self.shape.swjuncap {
                    add_val(&mut fq, n.bs, n.si, qjun_s.v * p.scale_i);
                    add_val(&mut fq, n.bd, n.di, qjun_d.v * p.scale_i);
                }
                if self.shape.has_noi {
                    add_val(&mut fq, n.noi, n.gnd, mos.noi_tau.v * u_noi);
                    let half_kg = mos.noi_kg.v * L::splat(-0.5);
                    add_val(&mut fq, n.gp, n.si, half_kg * u_noi);
                    add_val(&mut fq, n.gp, n.di, half_kg * u_noi);
                    add_val(&mut fq, n.di, n.si, (mos.noi_kd.v * mos.noi_tau.v) * u_noi);
                }
                let out_q = &mut out.q[k * nf..][..nf];
                for (val, dst) in fq[..n_local].iter().zip(out_q.chunks_exact_mut(L::W)) {
                    (*val * p.chnl_type).store(dst);
                }
            }
        }
        EvalFlags::default()
    }
}

#[inline(always)]
fn differ<L: Lane>(a: L, b: L) -> L::Mask {
    a.is_lt(b).or(a.is_gt(b))
}

#[derive(Clone, Copy)]
struct Side<L: Lane> {
    forward: L::Mask,
    vds: L,
    vds0: L,
    vds1: L,
}

impl<L: Lane> Side<L> {
    #[inline(always)]
    fn restrict(self, new: L, old: L, rule: impl Fn(L, L) -> L) -> L {
        let seen = L::select(self.forward, new, new - self.vds);
        let seen0 = L::select(self.forward, old, old - self.vds0);
        let kept = rule(seen, seen0);
        let changed = differ(kept, seen).or(self.forward.not().and(differ(self.vds1, self.vds)));
        L::select(changed, L::select(self.forward, kept, kept + self.vds1), new)
    }
}

struct Sums<'a, L> {
    into: [L; MAX_LOCAL],
    by: &'a mut [f64],
    pattern: &'a Pattern,
}

impl<'a, L: Real> Sums<'a, L> {
    #[inline(always)]
    fn new(pattern: &'a Pattern, by: &'a mut [f64]) -> Self {
        Self { into: [L::splat(0.0); MAX_LOCAL], by, pattern }
    }

    #[inline(always)]
    fn begin_pins(&mut self, nodes: &Nodes, scale: L, rows: [Dual<L, 3>; 4]) {
        let pins = nodes.pins();
        let (among, rest) = self.by.split_at_mut(AMONG_PINS * L::W);
        for (r, row) in rows.into_iter().enumerate() {
            self.into[pins[r]] = row.v * scale;
            let [by_gp, by_di, by_bp] = row.d;
            let cols = [by_gp, by_di, -(by_gp + by_di + by_bp), by_bp];
            for (c, slope) in cols.into_iter().enumerate() {
                (slope * scale).store(&mut among[(r * 4 + c) * L::W..][..L::W]);
            }
        }
        rest.fill(0.0);
    }

    #[inline(always)]
    fn add_slope(&mut self, row: usize, col: usize, slope: L) {
        let slot = self.pattern.slots[row][col] as usize;
        let at = &mut self.by[slot * L::W..][..L::W];
        (L::load(at) + slope).store(at);
    }

    #[inline(always)]
    fn add_between(&mut self, p: usize, q: usize, flow: Dual<L, 1>) {
        let [g] = flow.d;
        self.into[p] += flow.v;
        self.into[q] -= flow.v;
        self.add_slope(p, p, g);
        self.add_slope(p, q, -g);
        self.add_slope(q, p, -g);
        self.add_slope(q, q, g);
    }

    /// Stamps `coeff(v_gp_si, v_di_si, v_bp_si) * v_noi` leaving `p` and entering `q`.
    #[inline(always)]
    fn add_noi_controlled(&mut self, n: &Nodes, p: usize, q: usize, coeff: Dual<L, 3>, u: L) {
        let val = coeff.v * u;
        self.into[p] += val;
        self.into[q] -= val;
        let [d0, d1, d2] = coeff.d;
        let d_gp = d0 * u;
        let d_di = d1 * u;
        let d_bp = d2 * u;
        let d_noi = coeff.v;
        let d_si = -(d_gp + d_di + d_bp);
        for (col, s) in [
            (n.noi, d_noi),
            (n.gnd, -d_noi),
            (n.gp, d_gp),
            (n.di, d_di),
            (n.bp, d_bp),
            (n.si, d_si),
        ] {
            self.add_slope(p, col, s);
            self.add_slope(q, col, -s);
        }
    }

    fn extrapolate(&mut self, step: impl Fn(usize) -> L) {
        for (slope, &(row, col)) in self.by.chunks_exact(L::W).zip(&self.pattern.entries) {
            self.into[row as usize] += L::load(slope) * step(col as usize);
        }
    }

    #[inline(always)]
    fn finish(&self, sign: L, n_local: usize, out: &mut [f64]) {
        for (val, dst) in self.into[..n_local].iter().zip(out.chunks_exact_mut(L::W)) {
            (*val * sign).store(dst);
        }
    }
}

#[inline(always)]
fn stamp_resistors<L: Real>(
    sums: &mut Sums<'_, L>,
    shape: Shape,
    n: &Nodes,
    p: &ScaledParams<L>,
    x: &[L; MAX_LOCAL],
) {
    let mut add = |a: usize, b: usize, g: L| {
        let gs = g * p.scale_i;
        sums.add_between(a, b, Dual { v: gs * (x[a] - x[b]), d: [gs] });
    };
    if shape.has_rg {
        add(n.g, n.gp, p.ggate);
    }
    if shape.has_rse {
        add(n.s, n.si, p.gsource);
    }
    if shape.has_rde {
        add(n.d, n.di, p.gdrain);
    }
    if shape.has_rbulk {
        add(n.bp, n.bi, p.gbulk);
    }
    if shape.has_rjuns {
        add(n.bs, n.bi, p.gjuns);
    }
    if shape.has_rjund {
        add(n.bd, n.bi, p.gjund);
    }
    if shape.has_rwell {
        add(n.b, n.bi, p.gwell);
    }
}

#[inline(always)]
fn stamp_resistors_val<L: Real>(
    into: &mut [L; MAX_LOCAL],
    shape: Shape,
    n: &Nodes,
    p: &ScaledParams<L>,
    x: &[L; MAX_LOCAL],
) {
    let mut add = |a: usize, b: usize, g: L| {
        let flow = (g * p.scale_i) * (x[a] - x[b]);
        into[a] += flow;
        into[b] -= flow;
    };
    if shape.has_rg {
        add(n.g, n.gp, p.ggate);
    }
    if shape.has_rse {
        add(n.s, n.si, p.gsource);
    }
    if shape.has_rde {
        add(n.d, n.di, p.gdrain);
    }
    if shape.has_rbulk {
        add(n.bp, n.bi, p.gbulk);
    }
    if shape.has_rjuns {
        add(n.bs, n.bi, p.gjuns);
    }
    if shape.has_rjund {
        add(n.bd, n.bi, p.gjund);
    }
    if shape.has_rwell {
        add(n.b, n.bi, p.gwell);
    }
}

impl<L: Real> DeviceBatch for Batch<L> {
    fn topology(&self) -> &Topology {
        &self.topology
    }

    fn eval(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        if !cx.derivatives {
            return self.eval_values(cx, blocks, out);
        }
        let t = &self.topology;
        let (nf, nj, nl) = (t.n_local * L::W, t.jacobian.len() * L::W, t.n_limit * L::W);
        let part = |k: usize, len: usize| k * len..(k + 1) * len;
        let mut limited = false;
        for (k, index) in blocks.enumerate() {
            limited |= self.eval_block_slopes(
                cx,
                index,
                EvalOut {
                    f: &mut out.f[part(k, nf)],
                    q: &mut out.q[part(k, nf)],
                    j: &mut out.j[part(k, nj)],
                    jc: &mut out.jc[part(k, nj)],
                    limit: &mut out.limit[part(k, nl)],
                    memory: &[],
                    new_memory: &mut [],
                },
            );
        }
        EvalFlags { limited }
    }

    fn depends_on_x_only(&self) -> bool {
        true
    }

    fn never_stores(&self, entry: usize) -> bool {
        let n = &self.nodes;
        let (r, c) = self.topology.jacobian[entry];
        let (r, c) = (r as usize, c as usize);
        let both = |set: &[usize]| set.contains(&r) && set.contains(&c);
        let on_pins = both(&n.pins());
        let on_juncap = self.shape.swjuncap && (both(&[n.bs, n.si]) || both(&[n.bd, n.di]));
        let on_noi = self.shape.has_noi
            && [n.noi, n.gnd, n.gp, n.di, n.si].contains(&r)
            && [n.noi, n.gnd, n.gp, n.di, n.si, n.bp].contains(&c);
        !(on_pins || on_juncap || on_noi)
    }

    fn bend(&self, instance: usize) -> f64 {
        self.bend[instance]
    }

    fn ties(&self, tie: &mut dyn FnMut(Unknown, Unknown, f64)) {
        let (n, t) = (&self.nodes, &self.topology);
        for (i, unknowns) in t.index.chunks_exact(t.n_local).enumerate() {
            let p = &self.scalar_params[self.param_of[i] as usize];
            let scale = p.scale_i;
            if self.shape.has_rg {
                tie(unknowns[n.gp], unknowns[n.g], scale * p.ggate);
            }
            if self.shape.has_rse {
                tie(unknowns[n.si], unknowns[n.s], scale * p.gsource);
            }
            if self.shape.has_rde {
                tie(unknowns[n.di], unknowns[n.d], scale * p.gdrain);
            }
            if self.shape.has_rwell {
                tie(unknowns[n.bi], unknowns[n.b], scale * p.gwell);
            }
            if self.shape.has_rbulk {
                tie(unknowns[n.bp], unknowns[n.bi], scale * p.gbulk);
            }
            if self.shape.has_rjuns {
                tie(unknowns[n.bs], unknowns[n.bi], scale * p.gjuns);
            }
            if self.shape.has_rjund {
                tie(unknowns[n.bd], unknowns[n.bi], scale * p.gjund);
            }
            if self.shape.has_noi {
                tie(unknowns[n.noi], unknowns[n.gnd], 1.0);
            }
        }
    }

    fn paths(&self) -> Paths {
        let n = &self.nodes;
        let gate = [(n.g, n.gp)];
        let mut channel = vec![
            (n.d, n.s),
            (n.d, n.b),
            (n.d, n.di),
            (n.d, n.si),
            (n.d, n.bi),
            (n.d, n.bp),
            (n.d, n.bs),
            (n.d, n.bd),
        ];
        if self.shape.has_noi {
            channel.push((n.gnd, n.noi));
        }
        let mut current: Vec<(usize, usize)> = gate.into_iter().chain(channel.iter().copied()).collect();
        if self.shape.swigate != 0 {
            current.push((n.g, n.d));
        }
        let charge = [(n.g, n.d)]
            .into_iter()
            .chain(gate)
            .chain(channel);
        Paths::joined(Rule::Contact, self.topology.n_local, current, charge)
    }

    fn noise(&self, cx: &EvalCx<'_>, instance: usize, out: &mut Vec<NoiseSource>) {
        let p = &self.scalar_params[self.param_of[instance] as usize];
        let n = &self.nodes;
        let t = &self.topology;
        let idx = &t.index[instance * t.n_local..][..t.n_local];
        let v_at = |local: usize| cx.x[idx[local] as usize] * p.chnl_type;

        let v_gp_si = v_at(n.gp) - v_at(n.si);
        let v_di_si = v_at(n.di) - v_at(n.si);
        let v_bp_si = v_at(n.bp) - v_at(n.si);

        let ijun_s = if self.shape.swjuncap {
            let vj = Dual::<f64, 0>::constant(v_at(n.bs) - v_at(n.si));
            eval_juncap(&p.juncap_s, vj, false).0.v
        } else {
            0.0
        };
        let ijun_d = if self.shape.swjuncap {
            let vj = Dual::<f64, 0>::constant(v_at(n.bd) - v_at(n.di));
            eval_juncap(&p.juncap_d, vj, false).0.v
        } else {
            0.0
        };

        let ne = evaluate_noise_point(p, self.shape, v_gp_si, v_di_si, v_bp_si, ijun_s, ijun_d);
        let mut add = |from: usize, to: usize, white: f64, flicker: f64, exponent: f64, label| {
            if from != to && (white > 0.0 || flicker > 0.0) {
                out.push(NoiseSource {
                    from: from as u8,
                    to: to as u8,
                    white,
                    flicker,
                    exponent,
                    label,
                });
            }
        };

        if self.shape.has_noi && ne.igig_active {
            add(n.noi, n.gnd, NOI_WHITE, 0.0, 1.0, "igig");
        }
        add(n.di, n.si, ne.idid_white, 0.0, 1.0, "idid");
        add(n.di, n.si, 0.0, ne.flicker, ne.ef, "flicker");
        add(n.gp, n.si, ne.shot_igs, 0.0, 1.0, "igs");
        add(n.gp, n.di, ne.shot_igd, 0.0, 1.0, "igd");
        add(n.bs, n.si, ne.jnoise_s, 0.0, 1.0, "ibs");
        add(n.bd, n.di, ne.jnoise_d, 0.0, 1.0, "ibd");
        add(n.di, n.si, 0.0, ne.flicker_edge, ne.ef_edge, "flickeredge");
        add(n.di, n.si, ne.idid_edge_white, 0.0, 1.0, "ididedge");

        if self.shape.has_rg {
            add(n.g, n.gp, ne.rgate_white, 0.0, 1.0, "rgate");
        }
        if self.shape.has_rse {
            add(n.s, n.si, ne.rsource_white, 0.0, 1.0, "rsource");
        }
        if self.shape.has_rde {
            add(n.d, n.di, ne.rdrain_white, 0.0, 1.0, "rdrain");
        }
        if self.shape.has_rbulk {
            add(n.bp, n.bi, ne.rbulk_white, 0.0, 1.0, "rbulk");
        }
        if self.shape.has_rjuns {
            add(n.bs, n.bi, ne.rjuns_white, 0.0, 1.0, "rjuns");
        }
        if self.shape.has_rjund {
            add(n.bd, n.bi, ne.rjund_white, 0.0, 1.0, "rjund");
        }
        if self.shape.has_rwell {
            add(n.b, n.bi, ne.rwell_white, 0.0, 1.0, "rwell");
        }
    }

    fn internal_names(&self) -> &[&'static str] {
        report::NAMES
    }

    fn internals(&self, cx: &EvalCx<'_>, instance: usize, out: &mut [f64]) {
        let all: Vec<_> = (0..out.len()).map(|column| (instance, column)).collect();
        let mut values = Vec::with_capacity(all.len());
        self.some_internals(cx, &all, &mut values);
        out.copy_from_slice(&values);
    }

    /// Whole blocks, as in [`DeviceBatch::eval`]: several transistors take little longer than one.
    fn some_internals(&self, cx: &EvalCx<'_>, wanted: &[(usize, usize)], out: &mut Vec<f64>) {
        let mut asked = [false; report::NAMES.len()];
        let mut values = [L::splat(0.0); report::NAMES.len()];
        for of_block in wanted.chunk_by(|a, b| a.0 / L::W == b.0 / L::W) {
            asked.fill(false);
            of_block.iter().for_each(|&(_, column)| asked[column] = true);
            let index = of_block[0].0 / L::W;
            let set = self.blocks[index].param_set as usize;
            let p = &self.params[set];
            // The lanes behind the last transistor repeat it.
            let single = |lane: usize| {
                let instance = (index * L::W + lane).min(self.param_of.len() - 1);
                &self.scalar_params[self.param_of[instance] as usize]
            };
            let v = self.voltages(cx.x, index, p.chnl_type);
            report::internals(p, &self.at_zero[set], single, self.shape, &self.nodes, &v, &asked, &mut values);
            out.extend(of_block.iter().map(|&(instance, column)| values[column].get(instance % L::W)));
        }
    }
}
