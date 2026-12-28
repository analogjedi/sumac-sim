//! Transistors that share their options and internal nodes, evaluated together.
//!
//! This file is part of the translation of the BSIM4 code of the UC Berkeley
//! BSIM Research Group; see `LICENSE-BSIM4` for the copyright notice and terms.

use crate::equations::{
    self, breakdown_current, charges, external_conductance, gate_induced_leakage, junction_charge, junction_current,
    overlap_charge, poly_depletion, Bias, Charges, Core, Gdb, Real,
};
use crate::limiting;
use crate::report::{self, NoiseParameters};
use crate::setup::{Channel, Edges};
use crate::{values_batch, values_stamp};
use crate::stamp::{self, Pattern, Place, Sums};
use sumac_device::{DeviceBatch, EvalCx, EvalFlags, EvalOut, Limiting, NoiseSource, Paths, Rule, Topology, Unknown};
use sumac_num::{Dual, Lane, MaskOps};
use std::ops::Range;
use std::sync::Arc;

/// What a group of transistors has in common.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Shape {
    pub mobility_1: bool,
    /// Bias-dependent resistors outside the channel. Implies inner nodes.
    pub external_rds: bool,
    pub gate_network: bool,
    pub body_network: bool,
    pub inner_drain: bool,
    pub inner_source: bool,
    /// Junctions that break down.
    pub breakdown: bool,
}

/// Most unknowns one transistor can have.
pub(crate) const MAX_LOCAL: usize = 11;

/// Local numbers of the nodes. A node that does not exist has the number of the
/// one it coincides with.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Nodes {
    pub d: usize,
    pub g: usize,
    pub s: usize,
    pub b: usize,
    /// Ends of the channel, behind the diffusion resistances.
    pub di: usize,
    pub si: usize,
    /// Gate behind the resistance of gate and channel, and the middle of the
    /// gate, where the overlap capacitances connect.
    pub gi: usize,
    pub gm: usize,
    /// Body at the drain junction, below the channel and at the source junction.
    pub db: usize,
    pub bi: usize,
    pub sb: usize,
}

impl Nodes {
    /// Also returns the names of the nodes beyond the four terminals.
    pub fn new(shape: Shape) -> (Nodes, Vec<&'static str>) {
        let (d, g, s, b) = (0, 1, 2, 3);
        let mut names = Vec::new();
        let mut node = |exists: bool, name: &'static str, otherwise: usize| {
            if exists {
                names.push(name);
                names.len() + 3
            } else {
                otherwise
            }
        };
        let nodes = Nodes {
            d,
            g,
            s,
            b,
            di: node(shape.inner_drain, "drain", d),
            si: node(shape.inner_source, "source", s),
            gi: node(shape.gate_network, "gate", g),
            gm: node(shape.gate_network, "midgate", g),
            db: node(shape.body_network, "dbody", b),
            bi: node(shape.body_network, "body", b),
            sb: node(shape.body_network, "sbody", b),
        };
        (nodes, names)
    }

    /// Pins of the channel: gate, drain, source, body.
    #[inline(always)]
    pub fn pins(&self) -> [usize; 4] {
        [self.gi, self.di, self.si, self.bi]
    }

    /// Nodes whose voltages the nonlinear equations see, and which are therefore
    /// limited. The first three are always drain, gate and body.
    fn limited(&self, shape: Shape) -> Vec<usize> {
        let mut nodes = vec![self.di, self.gi, self.bi];
        if shape.body_network {
            nodes.extend([self.db, self.sb]);
        }
        if shape.gate_network {
            nodes.push(self.gm);
        }
        if shape.external_rds {
            nodes.extend([self.d, self.s]);
        }
        nodes
    }
}

/// One transistor to be placed in a batch.
pub(crate) struct Member {
    pub device: sumac_circuit::DeviceId,
    /// Which sets of constants it uses.
    pub channel: u32,
    pub edges: u32,
    pub multiplier: f64,
    /// Global unknown of each local one.
    pub unknowns: Vec<Unknown>,
    /// Drain, gate and body voltage to start from, as for an NMOS.
    pub start: [f64; 3],
}

/// What a block of transistors needs besides shared constants.
pub(crate) struct Block<L> {
    pub channel: u32,
    pub edges: u32,
    pub multiplier: L,
    start: [L; 3],
}

pub(crate) struct Batch<L: Real> {
    pub topology: Topology,
    pub shape: Shape,
    pub nodes: Nodes,
    limited: Vec<usize>,
    /// See [`DeviceBatch::bend`].
    bend: Vec<f64>,
    pattern: Pattern,
    /// Unknowns in the order in which lanes are filled, padding included.
    gather: Vec<Unknown>,
    pub channels: Vec<Channel<L>>,
    pub edges: Vec<Edges<L>>,
    pub blocks: Vec<Block<L>>,
    /// Noise parameters by distinct channel, and the channel of each instance.
    pub noise: Arc<[NoiseParameters]>,
    pub channel_of: Vec<u32>,
}

/// Time to evaluate one transistor in nanoseconds, from `examples/speed.rs` on an
/// Apple M3 Max.
const COST_NS: f64 = 240.0;

impl<L: Real> Batch<L> {
    /// `members` must be sorted so that equal constants are adjacent; blocks of
    /// equal transistors then share one copy of them.
    pub fn new(
        shape: Shape,
        members: &[Member],
        channels: &[Channel<f64>],
        edges: &[Edges<f64>],
        noise: Arc<[NoiseParameters]>,
    ) -> Batch<L> {
        let (nodes, own) = Nodes::new(shape);
        let n_local = 4 + own.len();
        let limited = nodes.limited(shape);
        let pattern = Pattern::new(shape, &nodes);
        // Below the threshold the current of the channel is an exponential of all four
        // voltages whose exponents add up to those of a junction with an emission
        // coefficient of 1. Products of such exponentials bend up to 1.4 times as fast at
        // the points of the reference tables.
        let bend = |m: &Member| {
            let edges = &edges[m.edges as usize];
            let junctions = [&edges.source, &edges.drain].into_iter().filter(|j| j.is > 0.0);
            junctions.fold(0.5 * channels[m.channel as usize].vtm, |bend, j| bend.min(j.nvt))
        };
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
            bend: members.iter().map(bend).collect(),
            pattern,
            gather: Vec::new(),
            channels: Vec::new(),
            edges: Vec::new(),
            blocks: Vec::new(),
            noise,
            channel_of: members.iter().map(|m| m.channel).collect(),
        };
        let mut channel_of = Shared::new(channels.len());
        let mut edges_of = Shared::new(edges.len());
        for block in members.chunks(L::W) {
            // Lanes past the end repeat the last transistor.
            let lane = |k: usize| &block[k.min(block.len() - 1)];
            let channel = channel_of.find((0..L::W).map(|k| lane(k).channel), &mut batch.channels, || {
                Channel::gather(|k| &channels[lane(k).channel as usize])
            });
            let edge = edges_of.find((0..L::W).map(|k| lane(k).edges), &mut batch.edges, || {
                Edges::gather(|k| &edges[lane(k).edges as usize])
            });
            batch.blocks.push(Block {
                channel,
                edges: edge,
                multiplier: L::from_fn(|k| lane(k).multiplier),
                start: std::array::from_fn(|i| L::from_fn(|k| lane(k).start[i])),
            });
            for local in 0..n_local {
                batch.gather.extend((0..L::W).map(|k| lane(k).unknowns[local]));
            }
        }
        batch
    }

    /// Node voltages of a block with the polarity of an NMOS.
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

    /// Replace the voltages by those that the first iteration starts from.
    fn start(&self, v: &mut [L; MAX_LOCAL], start: &[L; 3]) {
        let (n, k) = (&self.nodes, L::splat);
        let [vds, vgs, vbs] = *start;
        if self.shape.external_rds {
            // A little voltage across the resistors, in the direction of flow.
            let forward = vds.is_gt(k(0.0));
            let reverse = vds.is_lt(k(0.0));
            let drop = L::select(forward, k(0.01), L::select(reverse, k(-0.01), k(0.0)));
            v[n.d] = vds + drop;
            v[n.s] = -drop;
        }
        if self.shape.gate_network {
            v[n.gm] = vgs;
        }
        if self.shape.body_network {
            (v[n.db], v[n.sb]) = (vbs, vbs);
        }
        (v[n.di], v[n.gi], v[n.bi]) = (vds, vgs, vbs);
    }

    /// Restrict the change from `old` to `new` and put the result into `v`.
    /// Voltages that need no restriction are passed on bit for bit.
    #[inline(always)]
    fn restrict(&self, new: &[L; MAX_LOCAL], old: &[L; MAX_LOCAL], vth: L, v: &mut [L; MAX_LOCAL]) {
        let n = &self.nodes;
        let zero = L::splat(0.0);
        let (vds, vds0) = (new[n.di], old[n.di]);

        // Gate voltage counts from the side that acted as source.
        let forward = vds0.is_ge(zero);
        let vg = L::select(forward, new[n.gi], new[n.gi] - vds);
        let vg0 = L::select(forward, old[n.gi], old[n.gi] - vds0);
        let vg1 = limiting::gate(vg, vg0, vth);
        // Moving the gate moves the drain too: the other gate voltage stays.
        let moved = L::select(forward, vg1 - (new[n.gi] - vds), new[n.gi] - vg1);
        let vds1 = L::select(differ(vg1, vg), moved, vds);
        let vds1 = L::select(forward, limiting::drain(vds1, vds0), limiting::drain_reversed(vds1, vds0));
        v[n.di] = vds1;

        let gate = |new: L, old: L| limiting::gate(new, old, vth);
        let side = Side { forward, vds, vds0, vds1 };
        v[n.gi] = side.restrict(new[n.gi], old[n.gi], gate);
        if self.shape.gate_network {
            v[n.gm] = side.restrict(new[n.gm], old[n.gm], gate);
        }
        let vcrit = limiting::vcrit();
        let junction = |new: L, old: L| limiting::junction(new, old, limiting::VT, vcrit);
        let side = Side { forward: vds1.is_ge(zero), ..side };
        v[n.bi] = side.restrict(new[n.bi], old[n.bi], junction);
        if self.shape.body_network {
            v[n.db] = side.restrict(new[n.db], old[n.db], junction);
            // Unlike the others, the body at the source does not follow when the
            // drain voltage is limited.
            v[n.sb] = Side { vds: vds1, ..side }.restrict(new[n.sb], old[n.sb], junction);
        }
    }

    /// The same for drain and source terminal, if the resistors between them and
    /// the channel are to be limited too.
    #[inline(always)]
    fn restrict_terminals(&self, new: &[L; MAX_LOCAL], old: &[L; MAX_LOCAL], v: &mut [L; MAX_LOCAL]) {
        let n = &self.nodes;
        let forward = old[n.di].is_ge(L::splat(0.0));
        let along = |k: usize| limiting::drain(new[k], old[k]);
        let against = |k: usize| limiting::drain_reversed(new[k], old[k]);
        v[n.d] = L::select(forward, along(n.d), against(n.d));
        v[n.s] = L::select(forward, against(n.s), along(n.s));
    }

    /// Evaluate one block into its part of the output arrays. Returns whether
    /// any voltage was limited.
    #[inline(always)]
    fn eval_block(&self, cx: &EvalCx<'_>, index: usize, out: EvalOut<'_>) -> bool {
        let block = &self.blocks[index];
        let c = &self.channels[block.channel as usize];
        let e = &self.edges[block.edges as usize];
        let zero = L::splat(0.0);

        let nodes = self.voltages(cx.x, index, c.sign);
        let mut wanted = nodes;
        for v in &mut wanted[..self.topology.n_local] {
            *v -= nodes[self.nodes.si];
        }
        let mut used = wanted;
        match cx.limiting {
            Limiting::Off | Limiting::Adopt => {}
            Limiting::Start => self.start(&mut used, &block.start),
            Limiting::On => {
                let vth = L::load(out.limit);
                let mut old = [zero; MAX_LOCAL];
                for (&node, state) in self.limited.iter().zip(out.limit[L::W..].chunks_exact(L::W)) {
                    old[node] = L::load(state);
                }
                // The voltage between two nodes changes at most twice as much.
                let small = L::splat(0.5 * limiting::SMALL_STEP);
                if !self.limited.iter().all(|&k| L::all((wanted[k] - old[k]).abs().is_lt(small))) {
                    self.restrict(&wanted, &old, vth, &mut used);
                }
                if self.shape.external_rds {
                    self.restrict_terminals(&wanted, &old, &mut used);
                }
            }
        }
        let limited = match cx.limiting {
            Limiting::Off | Limiting::Adopt => false,
            Limiting::Start => true,
            Limiting::On => {
                self.limited.iter().any(|&k| L::any(used[k].is_lt(wanted[k]).or(used[k].is_gt(wanted[k]))))
            }
        };

        let step = |k: usize| wanted[k] - used[k];
        // Not `used[p] - used[q]`: with the source far away, both are rounded, and
        // a wide transistor turns the last digit of 16 V into picoamperes.
        let between = |p: usize, q: usize| (nodes[p] - nodes[q]) - (step(p) - step(q));
        let state = evaluate(c, e, self.shape, &self.nodes, &used, between, cx.charges);
        if cx.limiting != Limiting::Off {
            state.core.vth.store(&mut out.limit[..L::W]);
            for (&node, state) in self.limited.iter().zip(out.limit[L::W..].chunks_exact_mut(L::W)) {
                used[node].store(state);
            }
        }

        let place =
            Place { shape: self.shape, nodes: &self.nodes, pattern: &self.pattern, multiplier: block.multiplier };
        let mut i = Sums::new(place, out.j);
        stamp::currents(&mut i, place, c, &state, between, L::splat(cx.gmin));
        if limited {
            i.extrapolate(step);
        }
        stamp::resistors(&mut i, place, e, &nodes);
        i.finish(c.sign, out.f);
        if cx.charges {
            let mut q = Sums::new(place, out.jc);
            stamp::charges(&mut q, place, c, &state, &used);
            if limited {
                q.extrapolate(step);
            }
            q.finish(c.sign, out.q);
        }
        limited
    }
}

#[inline(always)]
fn differ<L: Lane>(a: L, b: L) -> L::Mask {
    a.is_lt(b).or(a.is_gt(b))
}

/// Which side of a transistor acts as source, and its drain voltage: requested,
/// before, and after limiting.
#[derive(Clone, Copy)]
struct Side<L: Lane> {
    forward: L::Mask,
    vds: L,
    vds0: L,
    vds1: L,
}

impl<L: Lane> Side<L> {
    /// Apply a limiting rule to a node voltage as seen from the acting source.
    #[inline(always)]
    fn restrict(self, new: L, old: L, rule: impl Fn(L, L) -> L) -> L {
        let seen = L::select(self.forward, new, new - self.vds);
        let seen0 = L::select(self.forward, old, old - self.vds0);
        let kept = rule(seen, seen0);
        let changed = differ(kept, seen).or(self.forward.not().and(differ(self.vds1, self.vds)));
        L::select(changed, L::select(self.forward, kept, kept + self.vds1), new)
    }
}

/// Finds an existing set of constants for a block, or adds one.
struct Shared {
    /// For each source set, the block set in which every lane uses it.
    uniform: Vec<Option<u32>>,
}

impl Shared {
    fn new(n: usize) -> Shared {
        Shared { uniform: vec![None; n] }
    }
    fn find<T>(&mut self, lanes: impl Iterator<Item = u32>, sets: &mut Vec<T>, make: impl FnOnce() -> T) -> u32 {
        let lanes: Vec<u32> = lanes.collect();
        let uniform = lanes.iter().all(|&l| l == lanes[0]);
        if uniform {
            if let Some(known) = self.uniform[lanes[0] as usize] {
                return known;
            }
        }
        let new = sets.len() as u32;
        sets.push(make());
        if uniform {
            self.uniform[lanes[0] as usize] = Some(new);
        }
        new
    }
}

/// Everything a transistor does at one bias, seen as an NMOS. Pairs are drain
/// first, then source.
pub(crate) struct State<L: Real> {
    /// Whether the drain acts as the drain. If not, `core`, `charges` and
    /// `leakage` have the roles of drain and source exchanged.
    pub forward: L::Mask,
    pub core: Core<L>,
    pub charges: Charges<L>,
    /// Gate-induced leakage from the acting drain and source to the body.
    pub leakage: [Gdb<L>; 2],
    pub junction: [Dual<L, 1>; 2],
    pub junction_charge: [Dual<L, 1>; 2],
    pub overlap: [Dual<L, 1>; 2],
    /// Conductance of the bias-dependent diffusion resistances.
    pub external: [Dual<L, 2>; 2],
}

/// Evaluate at the node voltages `v`, which are relative to the inner source.
/// `between` gives the voltage between two nodes without that detour.
#[inline(always)]
pub(crate) fn evaluate<L: Real>(
    c: &Channel<L>,
    e: &Edges<L>,
    shape: Shape,
    n: &Nodes,
    v: &[L; MAX_LOCAL],
    between: impl Fn(usize, usize) -> L,
    with_charges: bool,
) -> State<L> {
    let zero = L::splat(0.0);
    let (vd, vg, vb) = (v[n.di], v[n.gi], v[n.bi]);
    let forward = vd.is_ge(zero);
    let bias = Bias {
        vgs: L::select(forward, vg, vg - vd),
        vds: L::select(forward, vd, -vd),
        vbs: L::select(forward, vb, vb - vd),
    };
    let core = equations::channel(c, bias, shape.mobility_1);
    let leaks = c.gidl.is_gt(zero).or(c.gisl.is_gt(zero));
    let leakage = L::cond(leaks, || leakage(c, forward, bias, core.vgs_eff), || [Dual::constant(zero); 2]);

    let sides = [(&e.drain, between(n.db, n.di)), (&e.source, between(n.sb, n.si))];
    let junction = sides.map(|(j, v)| {
        let i = junction_current(j, v);
        if shape.breakdown {
            i + breakdown_current(j, v)
        } else {
            i
        }
    });
    let none = Dual::constant(zero);
    let (charges, junction_charge, overlap) = if with_charges {
        (
            charges(c, &core, bias.vds),
            sides.map(|(j, v)| junction_charge(j, v)),
            [
                overlap_charge(v[n.gm] - v[n.di], c.cgdo, c.cgdl, c.ckappad),
                overlap_charge(v[n.gm] - v[n.si], c.cgso, c.cgsl, c.ckappas),
            ],
        )
    } else {
        let q = Dual::constant(zero);
        (Charges { gate: q, drain: q, source: q, body: q }, [none; 2], [none; 2])
    };
    let external = if shape.external_rds {
        [
            external_conductance(c, vg - vd, vb - vd, c.drain_r0, c.drain_rmin, e.resistors.drain),
            external_conductance(c, vg, vb, c.source_r0, c.source_rmin, e.resistors.source),
        ]
    } else {
        [Dual::constant(zero); 2]
    };
    State { forward, core, charges, leakage, junction, junction_charge, overlap, external }
}

/// Gate-induced leakage at both ends of the channel.
#[inline(always)]
fn leakage<L: Real>(c: &Channel<L>, forward: L::Mask, at: Bias<L>, vgs: Dual<L, 1>) -> [Gdb<L>; 2] {
    let vgd = poly_depletion(c, at.vgs - at.vds);
    // Each is a function of the field between gate and diffusion and of the
    // junction bias; put them in terms of Vgs, Vds and Vbs.
    let drain = gate_induced_leakage(c, forward, at.vds - vgs.v, at.vbs - at.vds);
    let source = gate_induced_leakage(c, forward.not(), -at.vds - vgd.v, at.vbs);
    let [by_field, by_body] = drain.d;
    let drain = Dual { v: drain.v, d: [-(by_field * vgs.d[0]), by_field - by_body, by_body] };
    let [by_field, by_body] = source.d;
    let by_gate = by_field * vgd.d[0];
    let source = Dual { v: source.v, d: [-by_gate, by_gate - by_field, by_body] };
    [drain, source]
}

impl<L: Real> Batch<L> {
    /// Currents and charges alone, exactly at `cx.x`.
    fn values(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        let n = &self.nodes;
        let nf = self.topology.n_local * L::W;
        for (k, index) in blocks.enumerate() {
            let block = &self.blocks[index];
            let c = &self.channels[block.channel as usize];
            let e = &self.edges[block.edges as usize];
            let nodes = self.voltages(cx.x, index, c.sign);
            let mut v = nodes;
            for v in &mut v[..self.topology.n_local] {
                *v -= nodes[n.si];
            }
            let zero = L::splat(0.0);
            // As in `eval_block`, where nothing is limited.
            #[allow(clippy::eq_op)]
            let between = |p: usize, q: usize| (nodes[p] - nodes[q]) - (zero - zero);
            let state = values_batch::evaluate(c, e, self.shape, n, &v, between, cx.charges);
            let place = Place { shape: self.shape, nodes: n, pattern: &self.pattern, multiplier: block.multiplier };
            let mut i = values_stamp::Sums::<L>::new(place);
            values_stamp::currents(&mut i, place, c, &state, between, L::splat(cx.gmin));
            values_stamp::resistors(&mut i, place, e, &nodes);
            i.finish(c.sign, &mut out.f[k * nf..][..nf]);
            if cx.charges {
                let mut q = values_stamp::Sums::<L>::new(place);
                values_stamp::charges(&mut q, place, c, &state, &v);
                q.finish(c.sign, &mut out.q[k * nf..][..nf]);
            }
        }
        EvalFlags::default()
    }

    fn with_slopes(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        let t = &self.topology;
        let (nf, nj, nl) = (t.n_local * L::W, t.jacobian.len() * L::W, t.n_limit * L::W);
        let part = |k: usize, n: usize| k * n..(k + 1) * n;
        let mut limited = false;
        for (k, index) in blocks.enumerate() {
            limited |= self.eval_block(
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
}

impl<L: Real> DeviceBatch for Batch<L> {
    fn topology(&self) -> &Topology {
        &self.topology
    }

    fn eval(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        if cx.derivatives {
            self.with_slopes(cx, blocks, out)
        } else {
            self.values(cx, blocks, out)
        }
    }

    fn depends_on_x_only(&self) -> bool {
        true
    }

    /// The charges are those of the channel, between its pins, of the junctions and of the overlaps: see
    /// [`stamp::charges`].
    fn never_stores(&self, entry: usize) -> bool {
        let n = &self.nodes;
        let (row, column) = self.topology.jacobian[entry];
        let both = |set: &[usize]| set.contains(&(row as usize)) && set.contains(&(column as usize));
        !(both(&n.pins()) || both(&[n.db, n.di]) || both(&[n.sb, n.si]) || both(&[n.gm, n.di]) || both(&[n.gm, n.si]) || both(&[n.gm, n.bi]))
    }

    fn bend(&self, instance: usize) -> f64 {
        self.bend[instance]
    }

    fn ties(&self, tie: &mut dyn FnMut(Unknown, Unknown, f64)) {
        let (n, t) = (&self.nodes, &self.topology);
        for (i, unknowns) in t.index.chunks_exact(t.n_local).enumerate() {
            let (block, lane) = (&self.blocks[i / L::W], i % L::W);
            let r = &self.edges[block.edges as usize].resistors;
            let mut add = |inner: usize, outer: usize, g: L| {
                tie(unknowns[inner], unknowns[outer], g.get(lane) * block.multiplier.get(lane));
            };
            if self.shape.body_network {
                add(n.bi, n.b, r.body_pb);
                add(n.db, n.b, r.body_db);
                add(n.sb, n.b, r.body_sb);
            }
            if self.shape.gate_network {
                add(n.gm, n.g, r.gate);
            }
            if self.shape.inner_drain && !self.shape.external_rds {
                add(n.di, n.d, r.drain);
            }
            if self.shape.inner_source && !self.shape.external_rds {
                add(n.si, n.s, r.source);
            }
        }
    }
    fn noise(&self, cx: &EvalCx<'_>, instance: usize, out: &mut Vec<NoiseSource>) {
        report::noise(self, cx, instance, out);
    }
    fn internal_names(&self) -> &[&'static str] {
        report::NAMES
    }
    fn internals(&self, cx: &EvalCx<'_>, instance: usize, out: &mut [f64]) {
        report::internals(self, cx, instance, out);
    }

    /// Nothing tunnels through the gate: the options for that are not supported.
    fn paths(&self) -> Paths {
        let n = &self.nodes;
        let gate = [(n.g, n.gm), (n.gm, n.gi)];
        let channel = [n.d, n.s, n.b, n.di, n.si, n.db, n.bi, n.sb].map(|k| (n.d, k));
        let everything = [(n.g, n.d)].into_iter().chain(gate).chain(channel);
        Paths::joined(Rule::Contact, self.topology.n_local, gate.into_iter().chain(channel), everything)
    }
}
