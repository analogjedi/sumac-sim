/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The machinery that all compact semiconductor models share.
//!
//! A [`Model`] is seen as a small network: a few *controlling voltages*, each
//! between two local unknowns, determine the current and charge of a few
//! *branches*, each from one local unknown to another. Series resistances are
//! kept apart because they are linear. From the [`Shape`] of that network,
//! [`Batch`] works out the matrix pattern and does everything that is not
//! physics: collecting voltages into SIMD lanes, limiting, adding up.

use sumac_circuit::DeviceId;
use sumac_device::{DeviceBatch, EvalCx, EvalFlags, EvalOut, Limiting, NoiseSource, Paths, Rule, Topology, Unknown};
use sumac_num::{Dual, F64s, Lane, LaneWith, SimdLane};
use std::ops::Range;

/// Numbers are processed in lanes of this many instances. Two NEON registers
/// keep an Apple core's four floating-point units busy; one would not.
pub(crate) type Lanes = F64s<4>;
const W: usize = <Lanes as SimdLane>::W;

/// Parameters that can be packed into lanes, one instance per lane.
pub(crate) trait Pack<L>: Copy + Send + Sync {
    /// The parameters of a single instance.
    type One: Copy;
    fn pack(each: impl Fn(usize) -> Self::One) -> Self;
}
impl<L: SimdLane> Pack<L> for L {
    type One = f64;
    fn pack(each: impl Fn(usize) -> f64) -> L {
        L::from_fn(each)
    }
}

/// Defines a struct generic over the lane `L` it is made of, and how to pack
/// the values of several instances into one.
macro_rules! parameters {
    ($(#[$doc:meta])* $name:ident { $($(#[$field_doc:meta])* $field:ident: $type:ty),* $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug)]
        pub(crate) struct $name<L> { $($(#[$field_doc])* pub $field: $type),* }
        impl<L: sumac_num::SimdLane> $crate::compact::Pack<L> for $name<L> {
            type One = $name<f64>;
            fn pack(each: impl Fn(usize) -> $name<f64>) -> Self {
                $name { $($field: <$type as $crate::compact::Pack<L>>::pack(|w| each(w).$field)),* }
            }
        }
    };
}
pub(crate) use parameters;

/// What flows through a branch, with derivatives with respect to the
/// controlling voltages.
#[derive(Clone, Copy)]
pub(crate) struct Flow<L, const V: usize> {
    pub i: Dual<L, V>,
    pub q: Dual<L, V>,
}

/// Noise of one branch: `white + flicker / f^exponent` in A^2/Hz.
pub(crate) struct BranchNoise<L> {
    pub branch: usize,
    pub white: L,
    pub flicker: L,
    pub exponent: L,
    pub label: &'static str,
}

/// The physics of a device: `V` controlling voltages, `B` branches and up to
/// `R` series resistances.
pub(crate) trait Model<const V: usize, const B: usize, const R: usize>: Send + Sync {
    type Params<L: Lane>: Copy;

    /// The first so many controlling voltages are limited.
    const LIMITED: usize;
    /// Rough evaluation time of one instance in nanoseconds.
    const COST: f64;
    const INTERNALS: &'static [&'static str];
    /// Branches that never carry a direct current.
    const CHARGE_ONLY: &'static [usize] = &[];

    /// See [`DeviceBatch::bend`].
    fn bend(&self, p: &Self::Params<f64>) -> f64;

    /// Currents and charges. `charges` tells whether the latter are needed.
    fn flows<L: LaneWith<Dual<L, V>>>(
        &self,
        p: &Self::Params<L>,
        v: [Dual<L, V>; V],
        gmin: f64,
        charges: bool,
    ) -> [Flow<L, V>; B];

    /// Controlling voltages for the very first iteration.
    fn start<L: Lane>(&self, p: &Self::Params<L>) -> [L; V];

    /// Restrict a step from `old` to `v`.
    fn limit<L: Lane>(&self, p: &Self::Params<L>, v: [L; V], old: [L; V]) -> [L; V];

    /// Conductances of the series resistances.
    fn conductances<L: Lane>(&self, p: &Self::Params<L>) -> [L; R];

    /// Four times the thermal energy kT, which sets the noise of resistances.
    fn four_kt<L: Lane>(&self, p: &Self::Params<L>) -> L;

    /// `v` are the controlling voltages and `flows` what they drive, without `gmin`.
    fn noise<L: LaneWith<Dual<L, V>>>(
        &self,
        p: &Self::Params<L>,
        v: &[L; V],
        flows: &[Flow<L, V>; B],
    ) -> Vec<BranchNoise<L>>;

    /// Values for the names in `INTERNALS`.
    fn internals<L: LaneWith<Dual<L, V>>>(
        &self,
        p: &Self::Params<L>,
        v: &[L; V],
        flows: &[Flow<L, V>; B],
    ) -> Vec<L>;
}

/// Stands for ground, or for "nowhere", in a pair of local unknowns.
pub(crate) const NOWHERE: u8 = u8::MAX;

/// How a model's network connects to its local unknowns. All pairs are
/// (plus, minus): voltages are measured and currents flow from the first to
/// the second.
#[derive(Clone, Debug)]
pub(crate) struct Shape {
    /// Local unknowns, terminals first. The last `n_private` belong to the
    /// instance alone.
    pub n_local: usize,
    pub n_private: usize,
    pub inputs: Vec<(u8, u8)>,
    /// Each branch, and the inputs it depends on.
    pub branches: Vec<((u8, u8), Vec<usize>)>,
    pub resistors: Vec<SeriesResistor>,
    /// -1 turns all voltages and currents round, as in a PNP transistor.
    pub polarity: f64,
}

/// A series resistance that is present in this shape.
#[derive(Clone, Debug)]
pub(crate) struct SeriesResistor {
    /// Which of [`Model::conductances`] it is.
    pub which: usize,
    pub ends: (u8, u8),
    /// Name of its noise.
    pub label: &'static str,
}

/// One instance to be put into a batch: its unknowns and its parameters.
pub(crate) struct Instance<P> {
    pub device: DeviceId,
    pub unknowns: Vec<Unknown>,
    pub params: P,
}

/// `sign` times what flows through `branch` leaves local unknown `local`.
struct End {
    local: usize,
    branch: usize,
    sign: f64,
}

/// `sign` times the derivative of `branch` with respect to `input` belongs to
/// matrix entry `entry`.
struct Term {
    entry: usize,
    branch: usize,
    input: usize,
    sign: f64,
}

struct Resistor {
    which: usize,
    ends: [usize; 2],
    /// Matrix entries ++, +-, -+, --.
    entries: [usize; 4],
}

const MAX_LOCAL: usize = 10;

pub(crate) struct Batch<M: Model<V, B, R>, const V: usize, const B: usize, const R: usize> {
    model: M,
    shape: Shape,
    topology: Topology,
    /// See [`DeviceBatch::bend`].
    bend: Vec<f64>,
    /// One per block. Lanes past the last instance repeat it.
    params: Vec<M::Params<Lanes>>,
    /// Global unknowns by block, local unknown and lane, padded likewise.
    unknowns: Vec<[Unknown; W]>,
    ends: Vec<End>,
    terms: Vec<Term>,
    resistors: Vec<Resistor>,
}

impl<M, const V: usize, const B: usize, const R: usize> Batch<M, V, B, R>
where
    M: Model<V, B, R>,
    M::Params<Lanes>: Pack<Lanes, One = M::Params<f64>>,
{
    pub fn new(model: M, shape: Shape, instances: &[Instance<M::Params<f64>>]) -> Self {
        assert!(shape.inputs.len() == V && shape.branches.len() == B && shape.resistors.len() <= R);
        assert!(shape.n_local < MAX_LOCAL);
        let mut jacobian: Vec<(u8, u8)> = Vec::new();
        let mut entry = |row: u8, col: u8| {
            jacobian.iter().position(|e| *e == (row, col)).unwrap_or_else(|| {
                jacobian.push((row, col));
                jacobian.len() - 1
            })
        };
        let (mut ends, mut terms) = (Vec::new(), Vec::new());
        for (branch, ((p, n), inputs)) in shape.branches.iter().enumerate() {
            for (row, sign) in [(*p, 1.0), (*n, -1.0)] {
                if row == NOWHERE {
                    continue;
                }
                ends.push(End { local: row as usize, branch, sign });
                for &input in inputs {
                    let (a, b) = shape.inputs[input];
                    for (col, sign) in [(a, sign), (b, -sign)] {
                        if col != NOWHERE {
                            terms.push(Term { entry: entry(row, col), branch, input, sign });
                        }
                    }
                }
            }
        }
        let resistor = |r: &SeriesResistor| {
            let (p, n) = r.ends;
            let entries = [entry(p, p), entry(p, n), entry(n, p), entry(n, n)];
            Resistor { which: r.which, ends: [p as usize, n as usize], entries }
        };
        let resistors = shape.resistors.iter().map(resistor).collect();

        let n = instances.len();
        let n_blocks = n.div_ceil(W);
        let padded = |block: usize, w: usize| &instances[(block * W + w).min(n - 1)];
        let mut unknowns = Vec::with_capacity(n_blocks * shape.n_local);
        for b in 0..n_blocks {
            unknowns.extend((0..shape.n_local).map(|k| std::array::from_fn(|w| padded(b, w).unknowns[k])));
        }
        let topology = Topology {
            devices: instances.iter().map(|i| i.device).collect(),
            n_local: shape.n_local,
            n_private: shape.n_private,
            index: instances.iter().flat_map(|i| i.unknowns.iter().copied()).collect(),
            jacobian,
            block: W,
            n_limit: M::LIMITED,
            n_memory: 0,
            cost_ns: M::COST,
        };
        assert_eq!(topology.index.len(), n * shape.n_local);
        let bend = instances.iter().map(|i| model.bend(&i.params)).collect();
        let params = (0..n_blocks).map(|b| Pack::pack(|w| padded(b, w).params)).collect();
        Batch { model, shape, topology, bend, params, unknowns, ends, terms, resistors }
    }
}

impl<M: Model<V, B, R>, const V: usize, const B: usize, const R: usize> Batch<M, V, B, R> {
    /// Values of a block's local unknowns, followed by zeros for ground.
    #[inline(always)]
    fn gather(&self, x: &[f64], block: usize) -> [Lanes; MAX_LOCAL] {
        let n = self.shape.n_local;
        let mut local = [Lanes::default(); MAX_LOCAL];
        for (v, u) in local.iter_mut().zip(&self.unknowns[block * n..][..n]) {
            *v = Lanes::from_fn(|w| x[u[w] as usize]);
        }
        local
    }

    #[inline(always)]
    fn controls(&self, x: &[Lanes; MAX_LOCAL]) -> [Lanes; V] {
        // `NOWHERE` ends up at the zero after the last unknown.
        let at = |local: u8| x[(local as usize).min(self.shape.n_local)];
        std::array::from_fn(|k| (at(self.shape.inputs[k].0) - at(self.shape.inputs[k].1)) * self.shape.polarity)
    }

    /// Evaluate the block of one instance exactly at `cx.x`.
    fn inspect(&self, cx: &EvalCx<'_>, instance: usize) -> (&M::Params<Lanes>, [Lanes; V], [Flow<Lanes, V>; B]) {
        let block = instance / W;
        let p = &self.params[block];
        let v = self.controls(&self.gather(cx.x, block));
        (p, v, self.model.flows(p, inputs(v), cx.gmin, true))
    }
}

#[inline(always)]
fn inputs<const V: usize>(v: [Lanes; V]) -> [Dual<Lanes, V>; V] {
    std::array::from_fn(|k| Dual::input(v[k], k))
}

/// Add to field `at` of a block's results.
#[inline(always)]
fn add(block: &mut [f64], at: usize, v: Lanes) {
    let field = &mut block[at * W..][..W];
    (Lanes::load(field) + v).store(field);
}

impl<M: Model<V, B, R>, const V: usize, const B: usize, const R: usize> Batch<M, V, B, R> {
    /// Without `SLOPES` nothing reads the derivatives, so the compiler drops
    /// their computation, and the values stay the same to the last bit.
    #[inline(always)]
    fn run<const SLOPES: bool>(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        // Limited voltages call for the tangent, which needs the slopes.
        let limiting = if SLOPES { cx.limiting } else { Limiting::Off };
        let t = &self.topology;
        let (rl, jl, ll) = (t.residual_layout(), t.jacobian_layout(), t.limit_layout());
        let mut limited = false;
        for (slot, block) in blocks.enumerate() {
            let p = &self.params[block];
            let x = self.gather(cx.x, block);
            let v = self.controls(&x);

            let state = &mut out.limit[ll.len(slot)..ll.len(slot + 1)];
            let used = match limiting {
                Limiting::Off | Limiting::Adopt => v,
                Limiting::Start => self.model.start(p),
                Limiting::On => {
                    let old = |k: usize| if k < M::LIMITED { Lanes::load(&state[k * W..]) } else { v[k] };
                    self.model.limit(p, v, std::array::from_fn(old))
                }
            };
            if limiting != Limiting::Off {
                for (used, state) in used[..M::LIMITED].iter().zip(state.chunks_mut(W)) {
                    used.store(state);
                }
            }
            let moved: [Lanes; V] = std::array::from_fn(|k| v[k] - used[k]);
            for m in moved.into_iter().filter(|_| SLOPES) {
                limited |= Lanes::any(m.abs().is_gt(Lanes::splat(0.0)));
            }

            let flows = self.model.flows(p, inputs(used), cx.gmin, cx.charges);
            // The value at the voltages asked for, on the tangent at those used.
            let value = |y: &Dual<Lanes, V>, branch: usize| {
                if !SLOPES {
                    return y.v * self.shape.polarity;
                }
                let inputs = &self.shape.branches[branch].1;
                inputs.iter().fold(y.v, |v, &k| v + y.d[k] * moved[k]) * self.shape.polarity
            };

            let f = &mut out.f[rl.len(slot)..rl.len(slot + 1)];
            let j = &mut out.j[jl.len(slot)..jl.len(slot + 1)];
            f.fill(0.0);
            if SLOPES {
                j.fill(0.0);
            }
            let i: [Lanes; B] = std::array::from_fn(|b| value(&flows[b].i, b));
            for e in &self.ends {
                add(f, e.local, i[e.branch] * e.sign);
            }
            for t in self.terms.iter().filter(|_| SLOPES) {
                add(j, t.entry, flows[t.branch].i.d[t.input] * t.sign);
            }
            let conductances = self.model.conductances(p);
            for r in &self.resistors {
                let g = conductances[r.which];
                let i = (x[r.ends[0]] - x[r.ends[1]]) * g;
                add(f, r.ends[0], i);
                add(f, r.ends[1], -i);
                for (entry, g) in r.entries.iter().zip([g, -g, -g, g]).filter(|_| SLOPES) {
                    add(j, *entry, g);
                }
            }
            if cx.charges {
                let q = &mut out.q[rl.len(slot)..rl.len(slot + 1)];
                let jc = &mut out.jc[jl.len(slot)..jl.len(slot + 1)];
                q.fill(0.0);
                if SLOPES {
                    jc.fill(0.0);
                }
                let charge: [Lanes; B] = std::array::from_fn(|b| value(&flows[b].q, b));
                for e in &self.ends {
                    add(q, e.local, charge[e.branch] * e.sign);
                }
                for t in self.terms.iter().filter(|_| SLOPES) {
                    add(jc, t.entry, flows[t.branch].q.d[t.input] * t.sign);
                }
            }
        }
        EvalFlags { limited }
    }
}

impl<M, const V: usize, const B: usize, const R: usize> DeviceBatch for Batch<M, V, B, R>
where
    M: Model<V, B, R>,
    M::Params<Lanes>: Pack<Lanes, One = M::Params<f64>>,
{
    fn topology(&self) -> &Topology {
        &self.topology
    }

    fn eval(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        if cx.derivatives {
            self.run::<true>(cx, blocks, out)
        } else {
            self.run::<false>(cx, blocks, out)
        }
    }

    fn depends_on_x_only(&self) -> bool {
        true
    }

    fn bend(&self, instance: usize) -> f64 {
        self.bend[instance]
    }

    fn ties(&self, tie: &mut dyn FnMut(Unknown, Unknown, f64)) {
        let t = &self.topology;
        for (i, unknowns) in t.index.chunks_exact(t.n_local).enumerate() {
            let conductances = self.model.conductances(&self.params[i / W]);
            for r in &self.shape.resistors {
                let (outer, inner) = r.ends;
                tie(unknowns[inner as usize], unknowns[outer as usize], conductances[r.which].get(i % W));
            }
        }
    }

    /// `gmin` is there for the solver and no part of the device, so it makes no noise.
    fn noise(&self, cx: &EvalCx<'_>, instance: usize, out: &mut Vec<NoiseSource>) {
        let (p, v, flows) = self.inspect(&EvalCx { gmin: 0.0, ..*cx }, instance);
        let lane = instance % W;
        let mut add = |(from, to): (u8, u8), white: f64, flicker: f64, exponent: f64, label| {
            if white != 0.0 || flicker != 0.0 {
                out.push(NoiseSource { from, to, white, flicker, exponent, label });
            }
        };
        let four_kt = self.model.four_kt(p);
        let conductances = self.model.conductances(p);
        for r in &self.shape.resistors {
            add(r.ends, (conductances[r.which] * four_kt).get(lane), 0.0, 1.0, r.label);
        }
        for n in self.model.noise(p, &v, &flows) {
            add(self.shape.branches[n.branch].0, n.white.get(lane), n.flicker.get(lane), n.exponent.get(lane), n.label);
        }
    }

    fn internal_names(&self) -> &[&'static str] {
        M::INTERNALS
    }

    fn internals(&self, cx: &EvalCx<'_>, instance: usize, out: &mut [f64]) {
        let (p, v, flows) = self.inspect(cx, instance);
        for (out, value) in out.iter_mut().zip(self.model.internals(p, &v, &flows)) {
            *out = value.get(instance % W);
        }
    }

    fn paths(&self) -> Paths {
        let pair = |(p, n): (u8, u8)| (p != NOWHERE && n != NOWHERE).then_some((p as usize, n as usize));
        let branches = self.shape.branches.iter().map(|b| b.0).enumerate();
        let steady = branches.clone().filter(|(k, _)| !M::CHARGE_ONLY.contains(k)).map(|(_, ends)| ends);
        let current = steady.chain(self.shape.resistors.iter().map(|r| r.ends)).filter_map(pair);
        let charge = branches.clone().filter_map(|(_, ends)| pair(ends));
        let own = branches.filter(|(_, ends)| ends.0 != NOWHERE && ends.1 == NOWHERE);
        let paths = Paths::joined(Rule::Contact, self.shape.n_local, current, charge);
        own.fold(paths, |paths, (_, ends)| paths.with_own(ends.0 as usize))
    }
}
