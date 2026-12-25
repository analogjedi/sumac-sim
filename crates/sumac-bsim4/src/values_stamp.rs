// Generated from stamp.rs by make_values.py: the same without derivatives.
// Like that file, part of the translation of Berkeley BSIM4 code: see LICENSE-BSIM4.
#![allow(dead_code, unused, clippy::all)]

use crate::batch::{Nodes, Shape, MAX_LOCAL};
use crate::values_batch::State;
use crate::values_equations::{gate_conductance, Gdb, Real};
use crate::setup::{Channel, Edges};
use sumac_num::Dual;
use std::collections::BTreeSet;

/// Pins of the channel. Nearly everything connects to these four.
const GATE: usize = 0;
const DRAIN: usize = 1;
const SOURCE: usize = 2;
const BODY: usize = 3;

/// Matrix entries among the pins of the channel. They come first in the pattern,
/// row by row, so that they need no lookup.
const AMONG_PINS: usize = 16;

pub(crate) use crate::stamp::{Pattern, Place};

/// Currents or charges flowing into the device at the pins of the channel, with
/// their derivatives by the voltages there.
struct Pins<L> {
    into: [L; 4],
}

impl<L: Real> Pins<L> {
    /// From the flows at gate, acting drain, acting source and body.
    #[inline(always)]
    fn new(forward: L::Mask, rows: [Gdb<L>; 4]) -> Self {
        const SWAPPED: [usize; 4] = [GATE, SOURCE, DRAIN, BODY];
        Pins {
            into: std::array::from_fn(|r| L::select(forward, rows[r].v, rows[SWAPPED[r]].v)),
        }
    }

    /// Add an element between two pins, given what flows into it at `p`.
    #[inline(always)]
    fn add_between(&mut self, p: usize, n: usize, x: Dual<L, 0>) {
        self.into[p] += x.v;
        self.into[n] -= x.v;
    }
}

/// Sums of the currents or charges that flow into the device at its nodes, and
/// their derivatives by the node voltages.
pub(crate) struct Sums<'a, L> {
    into: [L; MAX_LOCAL],
    by: std::marker::PhantomData<&'a ()>,
    pattern: &'a Pattern,
    multiplier: L,
}

impl<'a, L: Real> Sums<'a, L> {
    #[inline(always)]
    pub fn new(place: Place<'a, L>) -> Self {
        Sums { into: [L::splat(0.0); MAX_LOCAL], by: std::marker::PhantomData, pattern: place.pattern, multiplier: place.multiplier }
    }

    /// The first contribution. Overwrites what was in the matrix entries.
    #[inline(always)]
    fn begin(&mut self, pins: &Pins<L>, nodes: &Nodes) {
        for (node, x) in nodes.pins().into_iter().zip(pins.into) {
            self.into[node] = x * self.multiplier;
        }
    }

    /// Add an element between two nodes, given what flows into it at `p`.
    #[inline(always)]
    fn add_between(&mut self, p: usize, n: usize, x: Dual<L, 0>) {
        let flow = x.v * self.multiplier;
        self.into[p] += flow;
        self.into[n] -= flow;
    }

    /// Write the sums, scaled by the polarity.
    #[inline(always)]
    pub fn finish(&self, sign: L, out: &mut [f64]) {
        for (x, to) in self.into.iter().zip(out.chunks_exact_mut(L::W)) {
            (*x * sign).store(to);
        }
    }
}

/// Add up the currents, except those through constant resistors. `between` gives
/// the voltage between two nodes.
#[inline(always)]
pub(crate) fn currents<L: Real>(
    sums: &mut Sums<'_, L>,
    place: Place<'_, L>,
    c: &Channel<L>,
    state: &State<L>,
    between: impl Fn(usize, usize) -> L,
    gmin: L,
) {
    let Place { shape, nodes: n, .. } = place;
    let core = &state.core;
    let [leak_d, leak_s] = state.leakage;
    let to_body = core.isub + leak_d;
    let rows = [Dual::constant(L::splat(0.0)), to_body + core.id, leak_s - core.id, -(to_body + leak_s)];
    let mut pins = Pins::new(state.forward, rows.map(|x| x * c.nf));
    let [at_drain, at_source] = [(n.db, n.di, 0), (n.sb, n.si, 1)].map(|(p, q, side)| {
        let i: Dual<L, 0> = state.junction[side];
        Dual { v: i.v + gmin * between(p, q), d: std::array::from_fn(|_| L::splat(0.0)) }
    });
    if !shape.body_network {
        pins.add_between(BODY, DRAIN, at_drain);
        pins.add_between(BODY, SOURCE, at_source);
    }

    sums.begin(&pins, n);
    if shape.body_network {
        sums.add_between(n.db, n.di, at_drain);
        sums.add_between(n.sb, n.si, at_source);
    }
    if shape.external_rds {
        // The conductance depends on gate and body voltage at that end.
        for (outer, end, g) in [(n.d, n.di, state.external[0]), (n.s, n.si, state.external[1])] {
            let drop = between(outer, end);
            sums.add_between(outer, end, Dual { v: g.v * drop, d: std::array::from_fn(|_| L::splat(0.0)) });
        }
    }
    if shape.gate_network {
        // Channel resistance as seen by the gate.
        let drop = between(n.gm, n.gi);
        let g = gate_conductance(c, core) * c.nf;
        sums.add_between(n.gm, n.gi, Dual { v: g.v * drop, d: std::array::from_fn(|_| L::splat(0.0)) });
    }
}

/// Add up the charges.
#[inline(always)]
pub(crate) fn charges<L: Real>(
    sums: &mut Sums<'_, L>,
    place: Place<'_, L>,
    c: &Channel<L>,
    state: &State<L>,
    v: &[L; MAX_LOCAL],
) {
    let Place { shape, nodes: n, .. } = place;
    let q = &state.charges;
    let mut pins = Pins::new(state.forward, [q.gate, q.drain, q.source, q.body]);
    let [over_drain, over_source] = state.overlap;
    let over_body = Dual { v: c.cgbo * (v[n.gm] - v[n.bi]), d: std::array::from_fn(|_| L::splat(0.0)) };
    let [at_drain, at_source] = state.junction_charge;
    if !shape.gate_network {
        pins.add_between(GATE, DRAIN, over_drain);
        pins.add_between(GATE, SOURCE, over_source);
        pins.add_between(GATE, BODY, over_body);
    }
    if !shape.body_network {
        pins.add_between(BODY, DRAIN, at_drain);
        pins.add_between(BODY, SOURCE, at_source);
    }

    sums.begin(&pins, n);
    if shape.gate_network {
        sums.add_between(n.gm, n.di, over_drain);
        sums.add_between(n.gm, n.si, over_source);
        sums.add_between(n.gm, n.bi, over_body);
    }
    if shape.body_network {
        sums.add_between(n.db, n.di, at_drain);
        sums.add_between(n.sb, n.si, at_source);
    }
}

/// Add the constant resistors. They need no limiting, so take the voltages `x` as
/// they are: the difference between two close voltages is then exact, and even
/// 1000 S between two nodes adds no rounding noise.
#[inline(always)]
pub(crate) fn resistors<L: Real>(sums: &mut Sums<'_, L>, place: Place<'_, L>, e: &Edges<L>, x: &[L; MAX_LOCAL]) {
    let Place { shape, nodes: n, .. } = place;
    let r = &e.resistors;
    let mut add = |p: usize, q: usize, g: L| sums.add_between(p, q, Dual { v: g * (x[p] - x[q]), d: std::array::from_fn(|_| L::splat(0.0)) });
    if shape.body_network {
        add(n.db, n.bi, r.body_pd);
        add(n.db, n.b, r.body_db);
        add(n.bi, n.b, r.body_pb);
        add(n.sb, n.bi, r.body_ps);
        add(n.sb, n.b, r.body_sb);
    }
    if shape.gate_network {
        add(n.g, n.gm, r.gate);
    }
    if shape.inner_drain && !shape.external_rds {
        add(n.d, n.di, r.drain);
    }
    if shape.inner_source && !shape.external_rds {
        add(n.s, n.si, r.source);
    }
}
