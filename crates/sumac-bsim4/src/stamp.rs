//! Distributes what a transistor does over its nodes.
//!
//! This file is part of the translation of the BSIM4 code of the UC Berkeley
//! BSIM Research Group; see `LICENSE-BSIM4` for the copyright notice and terms.

use crate::batch::{Nodes, Shape, State, MAX_LOCAL};
use crate::equations::{gate_conductance, Gdb, Real};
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

/// The matrix entries that a transistor writes to.
pub(crate) struct Pattern {
    /// (row, column) of each entry.
    pub entries: Vec<(u8, u8)>,
    /// Entry of each (row, column).
    slots: [[u8; MAX_LOCAL]; MAX_LOCAL],
}

impl Pattern {
    pub fn new(shape: Shape, nodes: &Nodes) -> Pattern {
        let Nodes { d, g, s, b, di, si, gi, gm, db, bi, sb } = *nodes;
        let mut all = BTreeSet::new();
        let mut connect = |rows: &[usize], columns: &[usize]| {
            for &r in rows {
                all.extend(columns.iter().map(|&c| (r as u8, c as u8)));
            }
        };
        let mut pairs = vec![(d, di), (s, si), (g, gm)];
        if shape.external_rds {
            connect(&[d, di], &[gi, bi]);
            connect(&[s, si], &[gi, bi]);
        }
        if shape.gate_network {
            connect(&[gm, gi], &[gm, gi, di, si, bi]);
            pairs.extend([(gm, di), (gm, si), (gm, bi)]);
        }
        if shape.body_network {
            pairs.extend([(db, di), (sb, si), (db, bi), (db, b), (bi, b), (sb, bi), (sb, b)]);
        }
        for (p, n) in pairs {
            if p != n {
                connect(&[p, n], &[p, n]);
            }
        }

        let pins = nodes.pins();
        let mut entries: Vec<(u8, u8)> =
            pins.into_iter().flat_map(|r| pins.map(|c| (r as u8, c as u8))).collect();
        entries.extend(all.iter().filter(|e| !entries.contains(e)).copied().collect::<Vec<_>>());
        let mut slots = [[u8::MAX; MAX_LOCAL]; MAX_LOCAL];
        for (k, &(r, c)) in entries.iter().enumerate() {
            slots[r as usize][c as usize] = k as u8;
        }
        Pattern { entries, slots }
    }
}

/// Where the contributions of a block of transistors go.
#[derive(Clone, Copy)]
pub(crate) struct Place<'a, L> {
    pub shape: Shape,
    pub nodes: &'a Nodes,
    pub pattern: &'a Pattern,
    /// Equal transistors in parallel.
    pub multiplier: L,
}

/// Currents or charges flowing into the device at the pins of the channel, with
/// their derivatives by the voltages there.
struct Pins<L> {
    into: [L; 4],
    by: [[L; 4]; 4],
}

impl<L: Real> Pins<L> {
    /// From the flows at gate, acting drain, acting source and body.
    #[inline(always)]
    fn new(forward: L::Mask, rows: [Gdb<L>; 4]) -> Self {
        const SWAPPED: [usize; 4] = [GATE, SOURCE, DRAIN, BODY];
        // Only differences between voltages count.
        let by = rows.map(|x| {
            let [g, d, b] = x.d;
            [g, d, -(g + d + b), b]
        });
        Pins {
            into: std::array::from_fn(|r| L::select(forward, rows[r].v, rows[SWAPPED[r]].v)),
            by: std::array::from_fn(|r| {
                std::array::from_fn(|c| L::select(forward, by[r][c], by[SWAPPED[r]][SWAPPED[c]]))
            }),
        }
    }

    /// Add an element between two pins, given what flows into it at `p`.
    #[inline(always)]
    fn add_between(&mut self, p: usize, n: usize, x: Dual<L, 1>) {
        let [g] = x.d;
        self.into[p] += x.v;
        self.into[n] -= x.v;
        self.by[p][p] += g;
        self.by[p][n] -= g;
        self.by[n][p] -= g;
        self.by[n][n] += g;
    }
}

/// Sums of the currents or charges that flow into the device at its nodes, and
/// their derivatives by the node voltages.
pub(crate) struct Sums<'a, L> {
    into: [L; MAX_LOCAL],
    /// Derivatives in the order of the pattern.
    by: &'a mut [f64],
    pattern: &'a Pattern,
    multiplier: L,
}

impl<'a, L: Real> Sums<'a, L> {
    #[inline(always)]
    pub fn new(place: Place<'a, L>, by: &'a mut [f64]) -> Self {
        Sums { into: [L::splat(0.0); MAX_LOCAL], by, pattern: place.pattern, multiplier: place.multiplier }
    }

    /// The first contribution. Overwrites what was in the matrix entries.
    #[inline(always)]
    fn begin(&mut self, pins: &Pins<L>, nodes: &Nodes) {
        let (among_pins, others) = self.by.split_at_mut(AMONG_PINS * L::W);
        for (to, x) in among_pins.chunks_exact_mut(L::W).zip(pins.by.as_flattened()) {
            (*x * self.multiplier).store(to);
        }
        others.fill(0.0);
        for (node, x) in nodes.pins().into_iter().zip(pins.into) {
            self.into[node] = x * self.multiplier;
        }
    }

    #[inline(always)]
    fn add_slope(&mut self, row: usize, column: usize, slope: L) {
        let slot = self.pattern.slots[row][column] as usize;
        let at = &mut self.by[slot * L::W..][..L::W];
        slope.mul_add(self.multiplier, L::load(at)).store(at);
    }

    /// Add an element between two nodes, given what flows into it at `p`.
    #[inline(always)]
    fn add_between(&mut self, p: usize, n: usize, x: Dual<L, 1>) {
        let [g] = x.d;
        let flow = x.v * self.multiplier;
        self.into[p] += flow;
        self.into[n] -= flow;
        self.add_slope(p, p, g);
        self.add_slope(p, n, -g);
        self.add_slope(n, p, -g);
        self.add_slope(n, n, g);
    }

    /// The device was evaluated at other voltages than asked for: `step` is what
    /// each lacks. Continue linearly.
    pub fn extrapolate(&mut self, step: impl Fn(usize) -> L) {
        for (slope, &(row, column)) in self.by.chunks_exact(L::W).zip(&self.pattern.entries) {
            self.into[row as usize] += L::load(slope) * step(column as usize);
        }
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
        let i: Dual<L, 1> = state.junction[side];
        Dual { v: i.v + gmin * between(p, q), d: [i.d[0] + gmin] }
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
            let (by_gate, by_body) = (g.d[0] * drop, g.d[1] * drop);
            sums.add_between(outer, end, Dual { v: g.v * drop, d: [g.v] });
            for (row, sign) in [(outer, 1.0), (end, -1.0)] {
                sums.add_slope(row, n.gi, by_gate * sign);
                sums.add_slope(row, n.bi, by_body * sign);
                sums.add_slope(row, end, (by_gate + by_body) * -sign);
            }
        }
    }
    if shape.gate_network {
        // Channel resistance as seen by the gate.
        let drop = between(n.gm, n.gi);
        let g = gate_conductance(c, core) * c.nf;
        sums.add_between(n.gm, n.gi, Dual { v: g.v * drop, d: [g.v] });
        let slopes = Pins::new(state.forward, [g; 4]).by[GATE];
        for (node, slope) in n.pins().into_iter().zip(slopes) {
            sums.add_slope(n.gm, node, slope * drop);
            sums.add_slope(n.gi, node, slope * -drop);
        }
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
    let over_body = Dual { v: c.cgbo * (v[n.gm] - v[n.bi]), d: [c.cgbo] };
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
    let mut add = |p: usize, q: usize, g: L| sums.add_between(p, q, Dual { v: g * (x[p] - x[q]), d: [g] });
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
