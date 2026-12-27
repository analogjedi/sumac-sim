/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Laws in numbers: the DC equations with some of them replaced by what does not change
//! with time. [`crate::open`] says which and why.
//!
//! A law is a sum of equations, taken element by element: what cancels in it is not there
//! to begin with. So a charge of 1e-18 C is not lost beside the large currents inside an
//! island, as it would be in a sum of what the equations have added up already.

mod rounding;

pub(crate) use rounding::Point;

use super::{tolerance, Dc, HOLD};
use crate::equations::{Equations, Hold, Mode, Values, Way};
use crate::open::{source_slopes, Law, Terminal, Twin};
use crate::solver::Solver;
use crate::{Core, Error, Stats};
use sumac_circuit::{Circuit, Options};
use sumac_device::{Limiting, Paths, Rule, Unknown, GROUND_UNKNOWN};
use sumac_num::C64;
use sumac_sparse::{Error as LuError, Pattern, Settings};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Units in the last place that a sum of a few numbers may be off, relative to the sum of
/// their magnitudes.
const ROUNDING: f64 = 4.0 * f64::EPSILON;

/// A sum that keeps what rounding takes from it.
#[derive(Clone, Copy, Default)]
struct Total {
    sum: f64,
    lost: f64,
    /// The largest of the terms, and the sum of all magnitudes.
    largest: f64,
    size: f64,
}

impl Total {
    fn add(&mut self, x: f64) {
        let sum = self.sum + x;
        self.lost += if self.sum.abs() >= x.abs() { (self.sum - sum) + x } else { (x - sum) + self.sum };
        self.sum = sum;
        self.largest = self.largest.max(x.abs());
        self.size += x.abs();
    }
    fn value(&self) -> f64 {
        self.sum + self.lost
    }
    fn rounding(&self) -> f64 {
        ROUNDING * self.size
    }
    /// The value, or zero if that may be rounding.
    fn certain(&self) -> f64 {
        if self.value().abs() <= self.rounding() { 0.0 } else { self.value() }
    }
}

/// What a device terminal contributes.
struct Output {
    /// Its equation.
    row: Unknown,
    /// Among the currents or charges of all devices.
    place: usize,
    weight: f64,
    ends: [Unknown; 2],
    /// Places in the matrix and among the slopes of all devices, and the unknown.
    slopes: Vec<(usize, usize, Unknown)>,
}

/// An equation of the circuit that counts as it is, because a law replaces it: what is
/// left over there. All other equations are satisfied.
struct Direct {
    row: Unknown,
    weight: f64,
    /// Its entries in the matrix of the circuit.
    entries: Vec<(usize, Unknown)>,
    sources: Vec<(u32, f64)>,
}

/// One law, ready to be evaluated.
pub(crate) struct Balance {
    pub law: Law,
    /// The equation that it replaces, and that equation's entries in the matrix of the
    /// circuit.
    row: Unknown,
    own: Vec<(usize, Unknown)>,
    /// The equation that it replaces, if the structure does not tell what is in it, and
    /// those among the others that count which other laws replace.
    direct: Vec<Direct>,
    /// All equations that are added up, with their signs.
    members: Vec<(Unknown, f64)>,
    /// Unknown, place in the matrix, conductance, capacitance.
    linear: Vec<(Unknown, usize, f64, f64)>,
    flows: Vec<Output>,
    charges: Vec<Output>,
    /// Charges in other equations that count, and whether they do at present.
    rest: (Vec<(Unknown, usize, f64, f64)>, Vec<Output>),
    with_rest: bool,
    /// Independent sources that feed its regions, by their place in the system's list.
    pub sources: Vec<(u32, f64)>,
}

pub(crate) struct Laws {
    pub all: Vec<Balance>,
    /// That of the circuit and the entries of the laws.
    pub pattern: Pattern,
    /// Where the entries of the circuit's matrix are in this one.
    place: Vec<usize>,
    /// Whether one of the laws replaces each equation.
    replaced: Vec<bool>,
    /// Charges of all devices with every unknown at zero, once they have been needed.
    empty: Vec<f64>,
}

impl Laws {
    pub fn new(eq: &Equations, laws: Vec<Law>) -> Option<Laws> {
        if laws.is_empty() {
            return None;
        }
        let paths: Vec<Paths> = eq.sys.batches.iter().map(|b| b.paths()).collect();
        let cols = (0..eq.pattern.n()).flat_map(|c| eq.pattern.col(c).map(move |_| c as u32));
        let mut entries: Vec<(u32, u32)> = eq.pattern.row_idx().iter().copied().zip(cols).collect();
        let n_own = entries.len();
        let mut own: BTreeMap<Unknown, Vec<(usize, Unknown)>> = laws.iter().map(|l| (l.row, Vec::new())).collect();
        for (k, &(row, col)) in entries.iter().enumerate() {
            if let Some(own) = own.get_mut(&(row + 1)) {
                own.push((k, col + 1));
            }
        }
        let mut all: Vec<Balance> = laws.into_iter().map(|l| balance(eq, &paths, l, &mut entries)).collect();
        let (pattern, slot) = Pattern::from_entries(eq.pattern.n(), &entries);
        for b in &mut all {
            b.own = own[&b.row].clone();
            let itself = b.law.by_matrix().then_some((b.row, 1.0));
            let others = b.law.others.iter().copied().filter(|o| o.0 != b.row);
            let as_it_is = |(row, weight): (Unknown, f64)| {
                let entries = own.get(&row)?.clone();
                let sources = eq.sys.sources.iter().enumerate();
                let sources = sources.flat_map(|(k, s)| s.rows.iter().filter(|r| r.0 == row).map(move |r| (k as u32, r.1)));
                Some(Direct { row, weight, entries, sources: sources.collect() })
            };
            b.direct = itself.into_iter().chain(others).filter_map(as_it_is).collect();
            b.linear.iter_mut().chain(&mut b.rest.0).for_each(|l| l.1 = slot[l.1] as usize);
            let outputs = b.flows.iter_mut().chain(&mut b.charges).chain(&mut b.rest.1);
            outputs.flat_map(|o| &mut o.slopes).for_each(|s| s.0 = slot[s.0] as usize);
        }
        let place = slot[..n_own].iter().map(|&k| k as usize).collect();
        let mut replaced = vec![false; eq.len()];
        all.iter().for_each(|b| replaced[b.row as usize] = true);
        Some(Laws { all, pattern, place, replaced, empty: Vec::new() })
    }

    /// For the matrix with laws.
    pub fn solver(&self) -> Solver {
        let mut solver = Solver::new(&self.pattern);
        solver.settings = self.settings();
        solver
    }

    /// How to choose pivots. While the nodes of an island are eliminated, their charges add
    /// up in the equation of the law, in the end to all there is. Meanwhile the pivots become
    /// smaller: `n` resistors in a row conduct `n` times less than one. If either were a
    /// reason to use the law instead, which has an entry for each node, the factors would
    /// fill up, to 55 GB for a ladder of 100,000 nodes.
    pub fn settings(&self) -> Settings {
        let largest = self.all.iter().map(|b| b.members.len()).max().unwrap_or(0) as f64;
        let less = (1000.0 / (largest * largest)).clamp(1e-10, 1.0);
        let usual = Settings::default();
        Settings { pivot_tol: usual.pivot_tol * less, repivot_tol: usual.repivot_tol * less, ..usual }
    }

    /// Charges count from those of the empty circuit: a model may give a gate a charge at
    /// zero volts, and a formula for a charge a constant.
    pub fn remember_empty(&mut self, eq: &Equations, core_gmin: f64, pool: &mut crate::pool::Pool) {
        if !self.empty.is_empty() || self.all.iter().all(|b| b.charges.is_empty() && b.rest.1.is_empty()) {
            return;
        }
        let (zero, mut v) = (vec![0.0; eq.len()], eq.values());
        let mode = Mode {
            time: 0.0,
            charges: true,
            way: Way::FromZero,
            derivatives: false,
            sums: false,
            limiting: Limiting::Off,
            hold: Hold::None,
            gmin: core_gmin,
        };
        eq.eval(&zero, &zero, mode, &mut v, pool);
        self.empty = v.q;
    }

    /// Laws that a node held at a voltage breaks.
    pub fn broken(&self, hold: &[(Unknown, f64)]) -> Vec<bool> {
        let held: HashSet<Unknown> = hold.iter().map(|h| h.0).collect();
        let is_held = |b: &Balance| !held.is_empty() && b.members.iter().any(|m| held.contains(&m.0));
        self.all.iter().map(is_held).collect()
    }

    fn holding<'a>(&'a self, broken: &'a [bool]) -> impl Iterator<Item = &'a Balance> {
        self.all.iter().zip(broken).filter(|(_, b)| !**b).map(|(b, _)| b)
    }

    /// Turn the matrix `g` of the circuit into the one with laws, `a`, and the residuals
    /// of the equations that they replace into their own.
    pub fn impose(&self, broken: &[bool], x: &[f64], v: &Values, g: &[f64], a: &mut [f64], residual: &mut [f64]) {
        a.fill(0.0);
        self.place.iter().zip(g).for_each(|(&k, &g)| a[k] = g);
        for b in self.holding(broken) {
            b.own.iter().for_each(|&(k, _)| a[self.place[k]] = 0.0);
            b.capacitances().for_each(|&(_, k, _, c)| a[k] += c);
            for q in b.stores() {
                q.slopes.iter().for_each(|&(k, e, _)| a[k] += q.weight * v.slopes.jc[e]);
            }
        }
        self.replace(broken, x, v, residual);
    }

    /// Put what is left over in the laws where that of the equations is that they replace.
    pub fn replace(&self, broken: &[bool], x: &[f64], v: &Values, residual: &mut [f64]) {
        self.holding(broken).for_each(|b| residual[b.row as usize] = b.charge(x, v, &self.empty).value());
    }

    pub fn replaces(&self, broken: &[bool], u: usize) -> bool {
        self.holding(broken).any(|b| b.row as usize == u)
    }

    /// Whether the laws hold at `x`, but for a part `reltol` of the largest charge and for
    /// what an error does that does not matter to the unknowns.
    pub fn kept(&self, broken: &[bool], x: &[f64], v: &Values, eq: &Equations, reltol: f64) -> bool {
        self.holding(broken).all(|b| {
            let total = b.charge(x, v, &self.empty);
            let linear = b.capacitances().map(|&(u, _, _, c)| c.abs() * eq.least[u as usize]);
            let devices = b.stores().flat_map(|q| q.slopes.iter().map(|s| (q.weight * v.slopes.jc[s.1]).abs() * eq.least[s.2 as usize]));
            total.value().abs() <= reltol * total.largest + linear.chain(devices).sum::<f64>()
        })
    }

    /// Whether nothing but rounding is left over in them.
    pub fn exactly_kept(&self, broken: &[bool], x: &[f64], v: &Values) -> bool {
        self.holding(broken).all(|b| b.charge(x, v, &self.empty).certain() == 0.0)
    }

    /// The matrix for small signals at the angular frequency `omega`: `g` and `c` are the
    /// slopes of the circuit, those of the devices are in `v`. At zero frequency only the
    /// charge is left of a law.
    pub fn small_signals(&self, v: &Values, omega: f64, a: &mut [C64]) {
        let (g, c) = (&v.slopes.g, &v.slopes.c);
        a.fill(C64::ZERO);
        self.place.iter().zip(g).zip(c).for_each(|((&k, &g), &c)| a[k] = C64::new(g, omega * c));
        for b in self.all.iter().filter(|b| b.speaks_at(omega)) {
            b.own.iter().for_each(|&(k, _)| a[self.place[k]] = C64::ZERO);
            b.small_entries(v, omega, |k, _, value| a[k] = a[k] + value);
        }
    }

    /// What drives the laws in a small-signal analysis, instead of what drives the
    /// equations that they replace. `source` is the signal of each independent source.
    pub fn drive(&self, omega: f64, source: impl Fn(u32) -> C64, out: &mut [C64]) {
        for b in self.all.iter().filter(|b| b.speaks_at(omega)) {
            let sum = b.sources.iter().fold(C64::ZERO, |sum, &(k, w)| sum + source(k) * w);
            out[b.row as usize] = if omega == 0.0 { C64::ZERO } else { sum };
        }
    }

    /// Whether a signal of zero frequency finds an answer: a constant current into an
    /// island makes its voltage rise for ever. Returns the first law of which that is so. `into`
    /// is what is added to each equation beside the sources; empty for nothing.
    pub fn runs_away(&self, v: &Values, x: &[C64], source: impl Fn(u32) -> C64, into: &[f64]) -> Option<&Law> {
        let moves = |b: &&Balance| {
            let added = b.members.iter().filter(|_| !into.is_empty()).map(|&(u, sign)| C64::from(into[u as usize] * sign));
            let sources = b.sources.iter().map(|&(k, w)| source(k) * w).chain(added);
            let linear = b.linear.iter().map(|&(u, _, g, _)| x[u as usize] * g);
            let slopes = b.flows.iter().flat_map(|i| i.slopes.iter().map(|&(_, e, u)| x[u as usize] * (i.weight * v.slopes.j[e])));
            let direct = b.direct.iter().flat_map(|d| {
                let entries = d.entries.iter().map(|&(k, u)| x[u as usize] * (d.weight * v.slopes.g[k]));
                entries.chain(d.sources.iter().map(|&(k, w)| source(k) * (d.weight * w)))
            });
            let terms: Vec<C64> = sources.chain(linear).chain(slopes).chain(direct).collect();
            let sum = terms.iter().fold(C64::ZERO, |sum, &t| sum + t);
            sum.abs() > 1e-9 * terms.iter().map(|t| t.abs()).sum::<f64>()
        };
        self.all.iter().find(moves).map(|b| &b.law)
    }

    pub fn rows(&self) -> impl Iterator<Item = &Law> {
        self.all.iter().map(|b| &b.law)
    }

    /// The transposed equations have been solved with laws in them: `y` tells what an
    /// addition to each present equation does. Take the shares of the laws out of `y` and
    /// put into `common` what they add to it for each original equation. The two belong
    /// apart: between nodes of one island the common part cancels, and it is large.
    pub fn share(&self, omega: f64, y: &mut [C64], common: &mut [C64]) {
        common.fill(C64::ZERO);
        for b in self.all.iter().filter(|b| b.speaks_at(omega)) {
            let of_law = std::mem::replace(&mut y[b.row as usize], C64::ZERO);
            b.members.iter().for_each(|&(u, sign)| common[u as usize] = common[u as usize] + of_law * sign);
        }
    }
}

/// `entries` receives the places of the law in the matrix; until the pattern is known,
/// they are referred to by their numbers in this list.
fn balance(eq: &Equations, paths: &[Paths], law: Law, entries: &mut Vec<(u32, u32)>) -> Balance {
    let row = law.row;
    let mut place = |u: Unknown| {
        entries.push((row - 1, u - 1));
        entries.len() - 1
    };
    // What flows from one region into another one cancels, but for rounding.
    let mut linear: BTreeMap<Unknown, [Total; 2]> = BTreeMap::new();
    let mut sources: BTreeMap<u32, Total> = BTreeMap::new();
    let members = law.members();
    let (mut flows, mut charges) = (Vec::new(), Vec::new());
    for (region, sign) in &law.regions {
        for &(u, g, c) in &region.sum.linear {
            linear.entry(u).or_default().iter_mut().zip([g, c]).for_each(|(sum, x)| sum.add(sign * x));
        }
        for &(k, w) in &region.sum.sources {
            sources.entry(k).or_default().add(sign * w);
        }
        let signed = |t: &Terminal| Terminal { weight: sign * t.weight, ..t.clone() };
        flows.extend(region.sum.flows.iter().map(signed));
        charges.extend(region.sum.charges.iter().map(signed));
    }
    linear.remove(&GROUND_UNKNOWN);
    // Where a device lies between two islands of one law, nothing of it crosses the border.
    let group = |t: &Terminal| {
        let group = &paths[t.batch as usize].charge;
        (t.batch, t.instance, group[t.local as usize])
    };
    let mut present: BTreeMap<_, Vec<f64>> = BTreeMap::new();
    charges.iter().for_each(|t| present.entry(group(t)).or_default().push(t.weight));
    charges.retain(|t| {
        let g = group(t);
        let size = paths[t.batch as usize].charge.iter().filter(|&&k| k == g.2).count();
        present[&g].len() < size || present[&g].iter().any(|&w| w != t.weight)
    });

    let linear = linear.into_iter().map(|(u, sums)| (u, sums.map(|s| s.certain()))).filter(|l| l.1 != [0.0; 2]);
    let linear = linear.map(|(u, [g, c])| (u, place(u), g, c)).collect();
    let rest = law.rest.linear.iter().filter(|l| l.0 != GROUND_UNKNOWN).map(|&(u, g, c)| (u, place(u), g, c)).collect();
    let mut output = |t: Terminal| {
        let (b, at) = (eq.sys.batches[t.batch as usize].topology(), eq.places[t.batch as usize]);
        let i = t.instance as usize;
        let local = &b.index[i * b.n_local..][..b.n_local];
        // The voltages at the ends of a source cancel round the ring.
        let first = if paths[t.batch as usize].rule == Rule::Voltage { 3 } else { 0 };
        let own = b.jacobian.iter().enumerate().filter(|(_, e)| e.0 == t.local && e.1 >= first);
        let slopes = own.map(|(e, &(_, c))| (local[c as usize], at.jacobian + b.jacobian_layout().at(i, e)));
        let slopes = slopes.filter(|s| s.0 != GROUND_UNKNOWN).map(|(u, e)| (place(u), e, u)).collect();
        let place = at.residual + b.residual_layout().at(i, t.local as usize);
        Output { row: local[t.local as usize], place, weight: t.weight, ends: t.ends, slopes }
    };
    let flows = flows.into_iter().map(&mut output).collect();
    let charges = charges.into_iter().map(&mut output).collect();
    let rest = (rest, law.rest.charges.iter().cloned().map(&mut output).collect());
    let sources = sources.into_iter().map(|(k, w)| (k, w.certain())).filter(|s| s.1 != 0.0).collect();
    let (own, direct) = (Vec::new(), Vec::new());
    Balance { law, row, own, direct, members, linear, flows, charges, rest, with_rest: true, sources }
}

impl Balance {
    /// Whether the law takes the place of an equation for small signals, too. The structure
    /// tells what cancels in the sum of the currents into an island. Where only the matrix
    /// does, the equations are left as they are, and the law is needed at rest only.
    fn speaks_at(&self, omega: f64) -> bool {
        omega == 0.0 || !self.law.by_matrix()
    }

    /// What counts in the law, as linear elements and as terminals of devices.
    fn capacitances(&self) -> impl Iterator<Item = &(Unknown, usize, f64, f64)> {
        self.linear.iter().chain(self.rest.0.iter().filter(|_| self.with_rest))
    }
    fn stores(&self) -> impl Iterator<Item = &Output> {
        self.charges.iter().chain(self.rest.1.iter().filter(|_| self.with_rest))
    }

    /// The entries of the law for small signals: place in the matrix, unknown and value.
    fn small_entries(&self, v: &Values, omega: f64, mut each: impl FnMut(usize, Unknown, C64)) {
        let part = |g: f64, c: f64| if omega == 0.0 { C64::from(c) } else { C64::new(g, omega * c) };
        self.linear.iter().for_each(|&(u, k, g, c)| each(k, u, part(g, c)));
        for i in &self.flows {
            i.slopes.iter().for_each(|&(k, e, u)| each(k, u, part(i.weight * v.slopes.j[e], 0.0)));
        }
        for q in &self.charges {
            q.slopes.iter().for_each(|&(k, e, u)| each(k, u, part(0.0, q.weight * v.slopes.jc[e])));
        }
        if omega == 0.0 {
            self.rest.0.iter().for_each(|&(u, k, _, c)| each(k, u, C64::from(c)));
            for q in &self.rest.1 {
                q.slopes.iter().for_each(|&(k, e, u)| each(k, u, C64::from(q.weight * v.slopes.jc[e])));
            }
        }
    }

    fn charge(&self, x: &[f64], v: &Values, empty: &[f64]) -> Total {
        let mut total = Total::default();
        self.capacitances().for_each(|&(u, _, _, c)| total.add(c * x[u as usize]));
        self.stores().for_each(|q| total.add(q.weight * (v.q[q.place] - empty[q.place])));
        total
    }

    /// Add what conductances and controlled sources bring into the regions.
    fn add_flows(&self, x: &[f64], v: &Values, total: &mut Total) {
        self.linear.iter().for_each(|&(u, _, g, _)| total.add(g * x[u as usize]));
        for i in &self.flows {
            total.add(i.weight * v.f[i.place]);
            i.ends.iter().zip([-1.0, 1.0]).for_each(|(&end, sign)| total.add(sign * i.weight * x[end as usize]));
        }
    }

    /// What is left over of the currents, or voltages, at the solution `x`. `source` is the
    /// value of each independent source; `takes` has the currents that move charges in all
    /// equations while something rises, if any do.
    fn leftover(&self, x: &[f64], v: &Values, source: &[f64], takes: &[f64]) -> Total {
        let mut total = Total::default();
        self.sources.iter().for_each(|&(k, w)| total.add(w * source[k as usize]));
        self.add_flows(x, v, &mut total);
        if self.with_rest {
            self.direct.iter().for_each(|d| total.add(d.weight * v.current[d.row as usize]));
            if !takes.is_empty() {
                self.law.others.iter().for_each(|&(u, w)| total.add(-w * takes[u as usize]));
            }
        }
        total
    }

    /// The same if it does not depend on the unknowns, which are better left out of it: where
    /// 1 mOhm is at 1e14 V, rounding hides 10 A.
    fn left_anywhere(&self, source: &[f64], takes: &[f64]) -> Option<f64> {
        let fixed = self.law.fixed.as_ref()?;
        let mut total = Total::default();
        fixed.sources.iter().for_each(|&(k, w)| total.add(w * source[k as usize]));
        // Where only the regions count, they get what the other charges take besides.
        if !takes.is_empty() && (self.law.alone || !self.with_rest) {
            fixed.others.iter().for_each(|&(u, w)| total.add(w * takes[u as usize]));
        }
        Some(total.certain())
    }

    /// The same if nothing but these sources feeds the regions of this law.
    pub fn left_by_sources(&self, source: &[f64]) -> Option<f64> {
        let mut total = Total::default();
        self.sources.iter().for_each(|&(k, w)| total.add(w * source[k as usize]));
        (!self.law.is_fed() && self.flows.is_empty()).then(|| total.certain())
    }

    /// How the leftover depends on the unknowns.
    fn slopes(&self, v: &Values, out: &mut [f64]) {
        out.fill(0.0);
        for d in self.direct.iter().filter(|_| self.with_rest) {
            d.entries.iter().for_each(|&(k, u)| out[u as usize] += d.weight * v.slopes.g[k]);
        }
        self.linear.iter().for_each(|&(u, _, g, _)| out[u as usize] += g);
        for i in &self.flows {
            i.slopes.iter().for_each(|&(_, e, u)| out[u as usize] += i.weight * v.slopes.j[e]);
        }
    }

    /// The currents that come into the only island of this law, at the nodes where they do.
    /// `None` if it is about something else.
    fn entering(&self, eq: &Equations, x: &[f64], v: &Values, source: &[f64]) -> Option<Vec<(Unknown, f64)>> {
        let [(island, _)] = &self.law.regions[..] else { return None };
        if island.is_ring() {
            return None;
        }
        let inside: HashSet<Unknown> = self.members.iter().map(|m| m.0).collect();
        let sources = self.sources.iter().flat_map(|&(k, _)| {
            eq.sys.sources[k as usize].rows.iter().map(move |&(row, weight)| (row, weight * source[k as usize]))
        });
        let linear = island.sum.entries.iter().map(|&(row, col, g)| (row, g * x[col as usize]));
        let devices = self.flows.iter().map(|i| (i.row, v.f[i.place]));
        Some(sources.chain(linear).chain(devices).filter(|(row, _)| inside.contains(row)).collect())
    }
}

/// What a solution leaves over in the laws, one number for each. Zero means that nothing
/// is left but rounding.
pub(crate) type Leftovers = Vec<f64>;

impl Dc {
    /// Evaluate everything at `x` and factor the matrix with laws there. Nodes that are held
    /// stay so. If the circuit `rests`, all that is left over in any law is rounding.
    fn linearise(&mut self, core: &mut Core, drive: &[f64], x: &[f64], rests: bool) -> Result<(), Error> {
        let laws = self.laws.as_ref().expect("called only with laws");
        let eq = &core.eq;
        let mode = Mode {
            time: 0.0,
            charges: true,
            way: Way::FromZero,
            derivatives: true,
            sums: true,
            limiting: Limiting::Off,
            hold: Hold::None,
            gmin: core.opt.gmin,
        };
        eq.eval(x, drive, mode, &mut self.values, &mut core.pool);
        core.stats.evaluations += 1;
        self.residual.copy_from_slice(&self.values.current);
        let broken = vec![false; laws.all.len()];
        let at = Point { eq, drive, x, v: &self.values, rests };
        laws.load(&broken, &mut self.bearers, at, &mut self.residual);
        laws.impose(&broken, x, &self.values, &self.values.slopes.g, &mut self.solver.a, &mut self.residual);
        for &(u, v) in &self.held {
            self.residual[u as usize] += HOLD * (x[u as usize] - v);
            self.solver.a[laws.place[eq.diagonal(u).expect("only nodes can be held")]] += HOLD;
        }
        let factored = self.solver.factor(&laws.pattern);
        factored.map_err(|e| crate::solver::explain(&eq.sys, |k| k + 1, e))
    }

    /// Find the correction `dx` that takes the residual away, with the factors found last.
    ///
    /// At a solution the residual is nothing but rounding, and then the correction is, too.
    /// It need not pass for a good solution of its own: where parts of very different size
    /// share a matrix, some equations hold only rounding errors that do not cancel. Laws
    /// make sizes differ. A correction that no unknown notices is good enough, and whoever
    /// asked for it looks at what the devices say after it.
    pub(super) fn correct(&mut self, eq: &Equations, opt: &Options, x: &[f64], stats: &mut Stats) -> Result<(), LuError> {
        let start = |dx: &mut [f64], residual: &[f64]| {
            dx.iter_mut().zip(residual).for_each(|(d, r)| *d = -r);
            dx[0] = 0.0;
        };
        start(&mut self.dx, &self.residual);
        let solved = self.solver.solve(&mut self.dx[1..], stats);
        if solved.is_err() && self.laws.is_some() {
            start(&mut self.dx, &self.residual);
            self.solver.solve_unchecked(&mut self.dx[1..]);
            if (1..x.len()).all(|u| self.dx[u].abs() <= tolerance(eq, opt, u, x[u].abs())) {
                return Ok(());
            }
        }
        solved
    }

    /// What the solution `x` leaves over in each law. `source` has the value of each
    /// independent source, and `takes` what moves charges: `drive` contains both. A current
    /// that is zero but for rounding counts as zero.
    pub fn leftovers(
        &mut self,
        core: &mut Core,
        drive: &[f64],
        source: &[f64],
        takes: &[f64],
        x: &mut [f64],
    ) -> Result<Leftovers, Error> {
        let Some(laws) = &self.laws else { return Ok(Vec::new()) };
        if !self.is_fed() {
            return Ok(laws.all.iter().map(|b| b.leftover(x, &self.values, source, takes).certain()).collect());
        }
        // The current of a controlled source is as exact as what controls it. So make that
        // as exact as it can be, and find out what rounding may still have done to it.
        for _ in 0..3 {
            self.linearise(core, drive, x, false)?;
            let solved = self.correct(&core.eq, &core.opt, x, &mut core.stats);
            solved.map_err(|e| crate::solver::explain(&core.eq.sys, |k| k + 1, e))?;
            x.iter_mut().zip(&self.dx).for_each(|(x, d)| *x += d);
        }
        self.linearise(core, drive, x, false)?;
        let (eq, laws) = (&core.eq, self.laws.as_ref().unwrap());
        // What rounding leaves over in each of the equations that have been solved.
        let own = |r: usize| eq.rounding(r, x, drive, &self.values, None, true);
        let mut error: Vec<f64> = vec![0.0; eq.len()];
        for (r, e) in error.iter_mut().enumerate().skip(1) {
            *e = own(r).max(self.residual[r].abs());
        }
        for b in &laws.all {
            let total = b.charge(x, &self.values, &laws.empty);
            error[b.row as usize] = total.rounding().max(self.residual[b.row as usize].abs());
        }
        let mut left = Vec::with_capacity(laws.all.len());
        let mut y = vec![0.0; eq.len()];
        for b in &laws.all {
            if let Some(known) = b.left_anywhere(source, takes) {
                left.push(known);
                continue;
            }
            let total = b.leftover(x, &self.values, source, takes);
            let rounding = total.rounding() + b.direct.iter().map(|d| (d.weight * own(d.row as usize)).abs()).sum::<f64>();
            b.slopes(&self.values, &mut y);
            self.solver.solve_transposed(&mut y[1..], &mut core.stats);
            let passed_on: f64 = y.iter().zip(&error).map(|(y, e)| (y * e).abs()).sum();
            left.push(if total.value().abs() <= 4.0 * (rounding + passed_on) { 0.0 } else { total.value() });
        }
        if takes.is_empty() && left.iter().all(|l| *l == 0.0) {
            self.rests(core, drive, x)?;
        }
        Ok(left)
    }

    /// Whether what is left over depends on the state of the circuit.
    pub fn is_fed(&self) -> bool {
        self.laws.as_ref().is_some_and(|l| l.all.iter().any(|b| b.law.is_fed()))
    }

    /// Where something is left over, the circuit has no steady state: a current charges an
    /// island, or a voltage drives a growing current through a coil. Two states are worth
    /// looking at, both with the charges and fluxes that the laws say.
    ///
    /// * Just before the currents into the island are switched on, with `all_along` false.
    ///   Nothing has passed the sources that feed it, so only the charge of the island
    ///   itself counts.
    /// * While they flow and all but the level stays as it is: each capacitance takes its
    ///   share. In a diode in their way, a small signal finds them.
    ///
    /// A voltage in a ring is always divided between the coils: it stands there from the
    /// first moment, and the current has nothing to settle.
    ///
    /// `drive` receives what these states add to the equations, and `x` the solution.
    /// Returns how the unknowns move from there: see [`Dc::motion`].
    pub fn start_moving(
        &mut self,
        core: &mut Core,
        all_along: bool,
        drive: &mut [f64],
        source: &[f64],
        left: &mut Leftovers,
        x: &mut Vec<f64>,
    ) -> Result<Vec<Vec<f64>>, Error> {
        let laws = self.laws.as_mut().expect("something is left over in them");
        for (b, l) in laws.all.iter_mut().zip(&*left) {
            b.with_rest = all_along || *l == 0.0 || b.law.by_matrix();
        }
        let motion = self.find_movement(core, all_along, drive, source, left, x);
        self.laws.iter_mut().flat_map(|l| &mut l.all).for_each(|b| b.with_rest = true);
        motion
    }

    fn find_movement(
        &mut self,
        core: &mut Core,
        all_along: bool,
        drive: &mut [f64],
        source: &[f64],
        left: &mut Leftovers,
        x: &mut Vec<f64>,
    ) -> Result<Vec<Vec<f64>>, Error> {
        let at_rest = drive.to_vec();
        let mut before = vec![0.0; core.eq.len()];
        for round in 0..50 {
            self.linearise(core, drive, x, false)?;
            let motion = self.motion(core, left)?;
            let taken = motion.first().map_or(Vec::new(), |speed| self.taken(&core.eq, speed));
            let laws = self.laws.as_ref().expect("something is left over in them");
            let mut takes = vec![0.0; core.eq.len()];
            let mut members: HashSet<Unknown> = HashSet::new();
            let moving = || laws.all.iter().zip(&*left).filter(|(_, l)| **l != 0.0);
            let everything = all_along || moving().any(|(b, _)| b.law.by_matrix());
            for (b, _) in moving() {
                match b.entering(&core.eq, x, &self.values, source).filter(|_| !everything) {
                    Some(currents) => currents.into_iter().for_each(|(row, i)| takes[row as usize] -= i),
                    None => members.extend(b.members.iter().map(|m| m.0)),
                }
            }
            for (row, taken) in taken.into_iter().enumerate() {
                if everything || members.contains(&(row as Unknown)) {
                    takes[row] += taken;
                }
            }
            let change = takes.iter().zip(&before).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
            let size = takes.iter().fold(0.0, |m: f64, t| m.max(t.abs()));
            for (d, (rest, t)) in drive.iter_mut().zip(at_rest.iter().zip(&takes)) {
                *d = rest + t;
            }
            if round > 0 && change <= 1e-9 * size {
                return Ok(motion);
            }
            let held = self.held.clone();
            self.solve(core, drive, &[], &held, x, true)?;
            let now = self.leftovers(core, drive, source, &takes, x)?;
            let laws = self.laws.as_ref().expect("something is left over in them");
            for ((left, now), b) in left.iter_mut().zip(now).zip(&laws.all) {
                // Where the matrix gives the weights, all but the sources cancels while the
                // laws hold as a whole. Rounding could only hide what is left.
                if !all_along || b.law.alone {
                    *left = now;
                }
            }
            before = takes;
        }
        Err(self.not_converged(core, x))
    }

    /// How the unknowns move from the point looked at last, with `left` in the laws: the
    /// factors of the time, of its square, and so on.
    ///
    /// The charge in a law changes by what is left over there. If the law follows others,
    /// that changes as their charges do: behind two integrators in a row, a voltage rises
    /// faster and faster. Then currents change, too, as they charge what is on their way.
    fn motion(&mut self, core: &mut Core, left: &Leftovers) -> Result<Vec<Vec<f64>>, Error> {
        let mut all: Vec<(Vec<f64>, Vec<f64>)> = Vec::new();
        let mut changes: Vec<f64> = left.iter().map(|l| -l).collect();
        while changes.iter().any(|c| *c != 0.0) {
            let x = self.moved(core, vec![0.0; core.eq.len()], &changes)?;
            let power = (all.len() + 2) as f64;
            let next = self.followed(&changes, &x).into_iter().map(|f| -f / power).collect();
            all.push((x, std::mem::replace(&mut changes, next)));
        }
        for k in (1..all.len()).rev() {
            let taken = self.taken(&core.eq, &all[k].0);
            let taken = taken.into_iter().map(|t| -t * (k + 1) as f64).collect();
            all[k - 1].0 = self.moved(core, taken, &all[k - 1].1)?;
        }
        for (x, _) in &mut all {
            let noise = self.noise(core, x);
            x.iter_mut().zip(noise).filter(|(x, n)| x.abs() <= 1e3 * n).for_each(|(x, _)| *x = 0.0);
        }
        Ok(all.into_iter().map(|x| x.0).collect())
    }

    /// What rounding may have done to a solution `x` of the equations factored last, about:
    /// their terms are off by a unit in the last place, up or down as chance has it.
    fn noise(&mut self, core: &Core, x: &[f64]) -> Vec<f64> {
        let pattern = &self.laws.as_ref().expect("something is left over in them").pattern;
        let mut off = vec![0.0; core.eq.len()];
        for c in 0..pattern.n() {
            for k in pattern.col(c) {
                off[pattern.row_idx()[k] as usize + 1] += (self.solver.a[k] * x[c + 1]).abs() * f64::EPSILON;
            }
        }
        let mut noise = vec![0.0; off.len()];
        let mut chance = 1u64;
        for _ in 0..3 {
            let mut e = off.clone();
            for e in &mut e {
                chance = chance.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                *e *= if chance >> 63 == 0 { 1.0 } else { -1.0 };
            }
            self.solver.solve_unchecked(&mut e[1..]);
            noise.iter_mut().zip(e).for_each(|(n, e): (&mut f64, f64)| *n = n.max(e.abs()));
        }
        noise
    }

    /// What the unknowns do if the charges in the laws make these changes, and the other
    /// equations say `b`.
    fn moved(&mut self, core: &mut Core, mut b: Vec<f64>, changes: &[f64]) -> Result<Vec<f64>, Error> {
        let laws = self.laws.as_ref().expect("something is left over in them");
        laws.all.iter().zip(changes).for_each(|(l, c)| b[l.row as usize] = *c);
        let solved = self.solver.solve(&mut b[1..], &mut core.stats);
        solved.map_err(|e| crate::solver::explain(&core.eq.sys, |k| k + 1, e))?;
        Ok(b)
    }

    /// How much more is left over in each law after its predecessors' charges have made
    /// these changes, and the unknowns the changes `x`.
    fn followed(&self, changes: &[f64], x: &[f64]) -> Vec<f64> {
        let laws = &self.laws.as_ref().expect("something is left over in them").all;
        let change: HashMap<Unknown, f64> = laws.iter().zip(changes).map(|(l, c)| (l.row, *c)).collect();
        let of = |row: &Unknown| change.get(row).copied().unwrap_or(0.0);
        let one = |l: &Balance| {
            if l.law.follows.iter().all(|(row, _)| of(row) == 0.0) {
                return 0.0;
            }
            let known: Option<f64> = l.law.follows.iter().map(|(row, f)| Some(of(row) * (*f)?)).sum();
            known.unwrap_or_else(|| {
                let mut slopes = vec![0.0; x.len()];
                l.slopes(&self.values, &mut slopes);
                slopes.iter().zip(x).map(|(s, x)| s * x).sum()
            })
        };
        laws.iter().map(one).collect()
    }

    /// What the charges and fluxes in each equation take when the unknowns move at these
    /// speeds, with the slopes found last.
    pub fn taken(&self, eq: &Equations, speed: &[f64]) -> Vec<f64> {
        let mut taken = vec![0.0; eq.len()];
        for c in 0..eq.pattern.n() {
            for k in eq.pattern.col(c) {
                taken[eq.pattern.row_idx()[k] as usize + 1] += self.values.slopes.c[k] * speed[c + 1];
            }
        }
        taken
    }

    /// Whether some device notices when the unknowns move at these speeds: then its small
    /// signals are different at every moment.
    pub fn notices(&self, eq: &Equations, circuit: &Circuit, speed: &[f64]) -> bool {
        let is = |kind| move |u: &usize| eq.sys.kind(*u as Unknown) == kind;
        let largest = |kind| (1..eq.len()).filter(is(kind)).fold(0.0, |m: f64, u| m.max(speed[u].abs()));
        let (volts, amperes) = (largest(sumac_device::UnknownKind::Voltage), largest(sumac_device::UnknownKind::Current));
        let still = |a: f64, b: f64, most: f64| (a - b).abs() <= 1e-6 * most;
        // An expression may be linear.
        let is_constant = |slopes: Vec<Twin>| slopes.iter().all(|s| s.known().is_some());
        eq.sys.batches.iter().enumerate().any(|(batch, b)| {
            let (t, paths) = (b.topology(), b.paths());
            let first = match paths.rule {
                Rule::Contact => 0,
                Rule::Voltage => 3,
                Rule::Current | Rule::Charge => 2,
            };
            t.index.chunks_exact(t.n_local).enumerate().any(|(i, local)| {
                let of = |k: usize| speed[local[k] as usize];
                // A level of its own beside others moves against ground: see `Paths::ANYWHERE`.
                let level = |k: usize| paths.current[k] == Paths::ANYWHERE && paths.current[0] != Paths::ANYWHERE;
                let reference = |k: usize| if paths.rule == Rule::Contact && !level(k) { of(0) } else { 0.0 };
                let counts = |&k: &usize| paths.current[k] != Paths::OWN || paths.rule != Rule::Contact;
                let moves = (first..t.n_local).filter(counts).any(|k| {
                    let is_voltage = eq.sys.kind(local[k]) == sumac_device::UnknownKind::Voltage;
                    !still(of(k), reference(k), if is_voltage { volts } else { amperes })
                });
                moves && !source_slopes(&eq.sys, circuit, batch, i).is_some_and(is_constant)
            })
        })
    }
}
