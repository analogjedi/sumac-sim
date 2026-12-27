/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the DC equations leave open, found from the structure of the circuit.
//!
//! The equations of a circuit are `F(x) + d/dt Q(x) = 0`: the currents into every node,
//! and what stands across every branch that has a current of its own. An operating point
//! satisfies `F(x) = 0`, which says nothing about some circuits' state:
//!
//! * No direct current reaches an *island*: a node between two capacitors, a floating
//!   gate, or several nodes that resistors join with one another but not with the rest.
//!   Whatever its level is, its currents balance.
//! * Any current may flow round a *ring* of coils and voltage sources.
//!
//! The sum of the equations of all nodes of an island, or of all branches of a ring,
//! contains no unknown at DC. What is left of it is `d/dt w.Q = 0`: the charge of the
//! island, or the flux that the ring encloses, never changes. In a circuit whose sources
//! have all risen slowly from zero it is still what it was in the beginning, nothing.
//! This *law* takes the place of one of the equations of the island or ring, which says
//! only what the others say already.
//!
//! All this is a matter of structure: [`Paths`](sumac_device::Paths) says which
//! terminals of a device exchange current. Sources controlled by something else are the
//! one difficulty. One that feeds an island decides, perhaps, about its level, if there is
//! a way back, or leaves it open. [`exact`] tells which, and makes sure that with all laws
//! the circuit has one solution and no more.

mod exact;
mod expression;
mod field;
mod words;

use crate::Error;
use expression::slopes;
pub(crate) use field::Twin;
use sumac_circuit::{Circuit, Device, DeviceId, Kind, NodeId, Quantity};
use sumac_device::{Paths, Rule, SourceStamp, Stamp, System, Unknown, UnknownKind, GROUND_UNKNOWN};
use sumac_sparse::Scalar;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

pub(crate) use words::{Names, Rise};
pub(crate) use words::amount;
pub use words::{Remark, Topic};

/// Conductance that ties a node to ground if nothing else links it with ground. It never
/// carries a current.
const TIE: f64 = 1.0;

/// Unknowns that belong together. The number of a set is its smallest member, so that of
/// everything connected with ground is that of ground.
#[derive(Clone)]
struct Sets(Vec<u32>);

impl Sets {
    fn new(n: usize) -> Sets {
        Sets((0..n as u32).collect())
    }
    fn of(&mut self, mut a: u32) -> u32 {
        while self.0[a as usize] != a {
            let above = self.0[self.0[a as usize] as usize];
            self.0[a as usize] = above;
            a = above;
        }
        a
    }
    /// Returns whether they were apart.
    fn join(&mut self, a: u32, b: u32) -> bool {
        let (a, b) = (self.of(a), self.of(b));
        self.0[a.max(b) as usize] = a.min(b);
        a != b
    }
}

/// What decides about the voltage of a [`Branch`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Nature {
    /// Nothing in the circuit.
    Source,
    /// Other unknowns.
    Controlled,
    /// Its own current's change with time.
    Coil,
    /// Its own current, as in a resistance too small to be a conductance.
    Resistance,
}

/// An element with a current and an equation of its own: `v(ends[0]) - v(ends[1])` is
/// something. The current flows from the first end to the second.
#[derive(Clone, Debug)]
pub(crate) struct Branch {
    pub row: Unknown,
    pub ends: [Unknown; 2],
    pub nature: Nature,
    /// The rest of its equation: unknowns and factors.
    controls: Vec<(Unknown, f64)>,
}

/// What a linear element does, as its stamps tell. Charge comes on top of that.
enum Element {
    /// Only stores charge.
    Nothing,
    /// The current between its ends follows from the voltage between them.
    Conducts { to_ground: bool },
    /// The current follows from something else.
    Feeds,
    Branch(Branch),
    /// Lets the current of one coil add to the flux of another.
    Couples,
    /// Nothing that this knows.
    Foreign,
}

fn read(sys: &System, stamps: &[Stamp]) -> Element {
    let is_current = |u: Unknown| sys.kind(u) == UnknownKind::Current;
    // This says no more than what follows, but sooner: large circuits consist of resistors
    // and capacitors between two nodes.
    if let [a, b, c, d] = stamps {
        let [from, to] = [a.row, d.row];
        let between = [b, c].map(|s| (s.row, s.col)) == [(from, to), (to, from)] && (a.col, d.col) == (from, to);
        if between && from != to && [b.g, c.g, d.g] == [-a.g, -a.g, a.g] && !is_current(from) && !is_current(to) {
            return if a.g == 0.0 { Element::Nothing } else { Element::Conducts { to_ground: false } };
        }
    }
    let mut own = stamps.iter().map(|s| s.row).filter(|&r| is_current(r));
    let Some(row) = own.next() else {
        let part = || stamps.iter().filter(|s| s.g != 0.0);
        let Some(first) = part().next() else { return Element::Nothing };
        let to_ground = part().all(|s| (s.row, s.col) == (first.row, first.row));
        if to_ground && part().map(|s| s.g).sum::<f64>() == 0.0 {
            // Both its ends are at the same node.
            return Element::Nothing;
        }
        // Between two nodes, nothing changes if both voltages rise together.
        let together = |row: Unknown| part().filter(|s| s.row == row).map(|s| s.g).sum::<f64>();
        let between = balanced(stamps, |s| s.g) && part().all(|s| together(s.row) == 0.0 && part().any(|o| o.row == s.col));
        return if to_ground || between { Element::Conducts { to_ground } } else { Element::Feeds };
    };
    if own.any(|r| r != row) {
        let couples = stamps.iter().all(|s| s.g == 0.0 && is_current(s.row) && is_current(s.col));
        return if couples { Element::Couples } else { Element::Foreign };
    }
    // Kirchhoff's law at the ends tells which they are.
    let mut ends = [GROUND_UNKNOWN; 2];
    for s in stamps.iter().filter(|s| s.row != row) {
        match s.g {
            1.0 if s.col == row && s.c == 0.0 => ends[0] = s.row,
            -1.0 if s.col == row && s.c == 0.0 => ends[1] = s.row,
            _ => return Element::Foreign,
        }
    }
    let mut branch = Branch { row, ends, nature: Nature::Source, controls: Vec::new() };
    let mut missing = ends.map(|end| end != GROUND_UNKNOWN);
    for s in stamps.iter().filter(|s| s.row == row) {
        if let Some(k) = (0..2).find(|&k| missing[k] && s.col == ends[k] && s.g == [1.0, -1.0][k]) {
            missing[k] = false;
        } else if s.col == row && s.g != 0.0 {
            branch.nature = Nature::Resistance;
        } else if s.g != 0.0 {
            branch.controls.push((s.col, s.g));
        }
        if s.c != 0.0 && s.col != row {
            return Element::Foreign;
        }
    }
    let coil = stamps.iter().any(|s| s.c != 0.0);
    branch.nature = match (branch.nature, coil, branch.controls.is_empty()) {
        (Nature::Resistance, false, true) => Nature::Resistance,
        (Nature::Source, true, true) => Nature::Coil,
        (Nature::Source, false, false) => Nature::Controlled,
        (Nature::Source, false, true) => Nature::Source,
        _ => return Element::Foreign,
    };
    if missing != [false; 2] {
        return Element::Foreign;
    }
    Element::Branch(branch)
}

/// Whether what one element adds to the equations in one column cancels in their sum.
/// What does not, flows to ground.
fn balanced(stamps: &[Stamp], part: impl Fn(&Stamp) -> f64) -> bool {
    let sum = |col: Unknown| stamps.iter().filter(|s| s.col == col).map(&part).sum::<f64>();
    stamps.iter().all(|s| part(s) == 0.0 || sum(s.col) == 0.0)
}

/// How a current given by an expression depends on the circuit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Given {
    /// Not at all: it depends on time, or only decides between constants.
    Freely,
    /// Only on the voltage between its own ends: a resistance of some kind.
    AtItsEnds,
    Elsewhere,
    /// The front end has made a capacitor out of it, whose charge nobody knows.
    Capacitance,
}

/// Terminals of a device whose current or charge crosses the border of an island, or the
/// equation of a source in a ring.
#[derive(Clone, Debug)]
pub(crate) struct Terminal {
    pub batch: u32,
    pub instance: u32,
    pub local: u8,
    pub weight: f64,
    /// In a ring, the ends of the source. Their voltages do not count: they cancel round
    /// the ring.
    pub ends: [Unknown; 2],
}

/// A sum of equations, without the elements that cancel in it. Its currents are the
/// *leftover* that no unknown of the island or ring can change unless the current of a
/// controlled source does.
#[derive(Clone, Debug, Default)]
pub(crate) struct Sum {
    /// Linear elements: unknown, conductance, capacitance. The unknown may occur again.
    pub linear: Vec<(Unknown, f64, f64)>,
    /// Where the currents of the conductances come into an island: node, unknown and
    /// conductance.
    pub entries: Vec<(Unknown, Unknown, f64)>,
    pub flows: Vec<Terminal>,
    pub charges: Vec<Terminal>,
    /// Independent sources, by their place in the system's list.
    pub sources: Vec<(u32, f64)>,
}

/// An island or a ring.
#[derive(Clone, Debug)]
pub(crate) struct Region {
    /// The branches of a ring; an island has none.
    pub ring: Vec<Branch>,
    /// The equations whose sum contains none of its unknowns, with their signs. Those of
    /// an island belong to its nodes, those of a ring to its branches; the first is the
    /// one that a law replaces.
    pub rows: Vec<(Unknown, f64)>,
    pub sum: Sum,
    /// Whether a controlled source feeds it.
    fed: bool,
    /// Capacitors at its border whose charge nobody knows.
    hidden: Vec<DeviceId>,
}

impl Region {
    fn empty() -> Region {
        Region { ring: Vec::new(), rows: Vec::new(), sum: Sum::default(), fed: false, hidden: Vec::new() }
    }

    pub fn is_ring(&self) -> bool {
        !self.ring.is_empty()
    }

    /// Let a law replace the equation of the node where the largest conductances meet. What
    /// it replaces follows from the others, and that is a small difference of large numbers
    /// if the node lies behind 1 GOhm: a wire of 1 mOhm in the same island takes its digits,
    /// and an amplifier makes volts of them.
    fn strongest_first(&mut self, conductances: &[f64]) {
        let size = |m: &(Unknown, f64)| conductances[m.0 as usize];
        let largest = self.rows.iter().map(size).fold(0.0, f64::max);
        let strongest = self.rows.iter().position(|m| size(m) == largest);
        self.rows.swap(0, strongest.unwrap_or(0));
    }

    /// Whether the node of the first equation has conductances so many times smaller than
    /// another one that this may matter. If not, rounding moves none by more than 1e-10 of
    /// the voltages.
    pub fn starts_weakly(&self, conductances: &[f64]) -> bool {
        let size = |m: &(Unknown, f64)| conductances[m.0 as usize];
        !self.is_ring() && self.rows.iter().any(|m| size(m) > 1e6 * size(&self.rows[0]))
    }
}

/// The sum of the conductances at each node, as far as they are numbers in the netlist.
pub(crate) fn linear_conductances(sys: &System) -> Vec<f64> {
    let is_voltage = |u| sys.kind(u) == UnknownKind::Voltage;
    let mut sums = vec![0.0; sys.len()];
    let between = sys.stamps.iter().filter(|s| is_voltage(s.row) && is_voltage(s.col));
    between.for_each(|s| sums[s.row as usize] += s.g.abs());
    sums
}

/// What does not change with time: a sum of charges and fluxes.
#[derive(Clone, Debug)]
pub(crate) struct Law {
    /// The equation it replaces.
    pub row: Unknown,
    /// Islands and rings of which it says something, with their weights. There are none if
    /// only the matrix shows the law and not the structure of the circuit: a gain cancels
    /// what another element does.
    pub regions: Vec<(Region, f64)>,
    /// The equations that it adds up if there are no regions.
    equations: Vec<(Unknown, f64)>,
    /// What the equations of the circuit add up to, if that is the same whatever the unknowns
    /// are.
    pub fixed: Option<Fixed>,
    /// Equations with a charge or flux that counts, besides those of the regions. A source
    /// that feeds the region has passed on what flowed there.
    pub others: Vec<(Unknown, f64)>,
    /// The charges and fluxes in them.
    pub rest: Sum,
    /// Whether the regions count alone although others feed them, in proportions that depend
    /// on the operating point.
    pub alone: bool,
    /// Laws, by the equations they replace, whose charges change what feeds this one: that
    /// is behind an integrator which follows another one. With them, how much a charge
    /// changes the sum of the currents, if that is a number.
    pub follows: Vec<(Unknown, Option<f64>)>,
}

/// What is left of a sum of equations where all unknowns cancel.
#[derive(Clone, Debug)]
pub(crate) struct Fixed {
    /// Independent sources, by their place in the system's list.
    pub sources: Vec<(u32, f64)>,
    /// Equations with a charge or flux that belongs to no region of the law. The regions get
    /// what this takes while it changes, times the factor.
    pub others: Vec<(Unknown, f64)>,
}

impl Law {
    fn of(row: Unknown, regions: Vec<(Region, f64)>) -> Law {
        let (equations, others, follows) = (Vec::new(), Vec::new(), Vec::new());
        Law { row, regions, equations, fixed: None, others, rest: Sum::default(), alone: false, follows }
    }

    /// Whether the matrix shows it and the structure does not.
    pub fn by_matrix(&self) -> bool {
        self.regions.is_empty()
    }

    /// Whether what is left over may depend on the rest of the circuit.
    pub fn is_fed(&self) -> bool {
        self.by_matrix() || self.regions.iter().any(|(r, _)| r.fed)
    }

    /// All equations of its regions, with their weights. A branch of two rings may cancel.
    pub fn members(&self) -> Vec<(Unknown, f64)> {
        if self.by_matrix() {
            return self.equations.clone();
        }
        let all = self.regions.iter().flat_map(|(r, sign)| r.rows.iter().map(move |&(u, w)| (u, sign * w)));
        if let [(region, sign)] = &self.regions[..] {
            return region.rows.iter().map(|&(u, w)| (u, sign * w)).collect();
        }
        added(all.collect(), |m| m.0, |a, b| a.1 += b.1).into_iter().filter(|m| m.1 != 0.0).collect()
    }
}

/// Nodes that nothing at all links with ground, neither a conductor nor a charge. Their
/// level means nothing, so the first of them is ground from now on.
#[derive(Clone, Debug)]
pub(crate) struct Tie {
    pub node: Unknown,
    /// Independent sources that would drive a current into them, but are zero.
    pub sources: Vec<u32>,
    /// A device that notices when all their voltages rise together.
    pub noticed_by: Option<DeviceId>,
    /// Whether nothing in the whole circuit is linked with ground.
    pub everywhere: bool,
}

/// What was found when the circuit was built.
#[derive(Default)]
pub(crate) struct Open {
    found: bool,
    pub ties: Vec<Tie>,
    /// Why no analysis is possible.
    pub refused: Option<Error>,
    /// Why there is no operating point, unless `.ic` holds some node.
    pub unsolved: Option<Error>,
}

impl Open {
    /// Look for what is open, and tie to ground what nothing else links with it.
    pub fn close(sys: &mut System, circuit: &Circuit) -> Open {
        let mut s = Structure::new(sys, circuit, &[]);
        if !s.leaves_something_open() {
            // A gain can do what the structure does not show.
            return Open { found: s.may_cancel(), ..Open::default() };
        }
        let (ties, refused) = s.isolated();
        // No resistance limits the current, and no coil says how fast it may change.
        let short = |r: &Region| r.is_ring() && !r.fed && r.ring.iter().all(|b| b.nature != Nature::Coil);
        let ring = s.regions().into_iter().find(short).map(|r| Names::new(sys, circuit).short_ring(&r));
        for t in &ties {
            sys.next_element();
            sys.stamp(t.node, t.node, TIE, 0.0);
        }
        Open { found: true, ties, refused: ring.or(refused), unsolved: None }
    }

    /// The laws of the circuit when no node is held but those that are integrals.
    pub fn usual_laws(&mut self, sys: &System, circuit: &Circuit) -> Vec<Law> {
        if self.refused.is_some() {
            return Vec::new();
        }
        self.laws(sys, circuit, &circuit.integrals, &linear_conductances(sys)).unwrap_or_else(|e| {
            self.unsolved = Some(e);
            Vec::new()
        })
    }

    /// Whether there may be laws at all.
    pub fn found(&self) -> bool {
        self.found
    }

    /// The laws of the circuit while these nodes are held at a voltage. `conductances` has
    /// the sum of their sizes for each node.
    pub fn laws(&self, sys: &System, circuit: &Circuit, held: &[Unknown], conductances: &[f64]) -> Result<Vec<Law>, Error> {
        if !self.found {
            return Ok(Vec::new());
        }
        let mut s = Structure::new(sys, circuit, held);
        let mut regions = s.regions();
        let names = Names::new(sys, circuit);
        if regions.is_empty() && !s.may_cancel() {
            return Ok(Vec::new());
        }
        regions.iter_mut().filter(|r| !r.is_ring()).for_each(|r| r.strongest_first(conductances));
        // A charge that nobody knows is missed only where a law counts it: the currents that feed
        // an island may decide about its level. If the search fails, that may be for want of it.
        let hidden: Vec<Region> = regions.iter().filter(|r| !r.hidden.is_empty()).cloned().collect();
        let missed = |r: &Region| names.hidden_charge(r);
        let mut laws = exact::laws(&s, regions, conductances)
            .map_err(|e| hidden.first().map_or_else(|| names.refusal(e), missed))?;
        let counts = |r: &&Region| laws.iter().any(|law| law.members().iter().any(|m| r.rows.iter().any(|row| row.0 == m.0)));
        if let Some(r) = hidden.iter().find(counts) {
            return Err(missed(r));
        }
        s.add_rest(&mut laws);
        Ok(laws)
    }
}

/// The circuit as a net of conductors.
struct Structure<'a> {
    sys: &'a System,
    circuit: &'a Circuit,
    held: &'a [Unknown],
    /// Unknowns that exchange direct currents.
    nodes: Sets,
    /// All but the resistances among them.
    branches: Vec<Branch>,
    paths: Vec<Paths>,
    /// Whether there is a linear element that may take away exactly what another one does:
    /// a controlled source or a negative resistance.
    gains: bool,
}

impl<'a> Structure<'a> {
    fn new(sys: &'a System, circuit: &'a Circuit, held: &'a [Unknown]) -> Structure<'a> {
        let paths = sys.batches.iter().map(|b| b.paths()).collect();
        let nodes = Sets::new(sys.len());
        let mut s = Structure { sys, circuit, held, nodes, branches: Vec::new(), paths, gains: false };
        for stamps in elements(sys) {
            match read(sys, stamps) {
                Element::Conducts { to_ground } => {
                    let mut rows = stamps.iter().filter(|s| s.g != 0.0).map(|s| s.row);
                    let first = if to_ground { GROUND_UNKNOWN } else { rows.next().unwrap() };
                    rows.for_each(|r| _ = s.nodes.join(first, r));
                    s.gains |= stamps.iter().any(|s| s.row == s.col && s.g < 0.0);
                }
                Element::Branch(b) => {
                    s.nodes.join(b.ends[0], b.ends[1]);
                    s.gains |= b.nature == Nature::Controlled;
                    if b.nature != Nature::Resistance {
                        s.branches.push(b);
                    }
                }
                Element::Foreign => {
                    let all = stamps.iter().flat_map(|s| [s.row, s.col]);
                    all.for_each(|u| _ = s.nodes.join(GROUND_UNKNOWN, u));
                }
                Element::Feeds => s.gains = true,
                Element::Nothing | Element::Couples => {}
            }
        }
        for batch in 0..sys.batches.len() {
            s.join_terminals(batch);
        }
        for &u in held {
            s.nodes.join(GROUND_UNKNOWN, u);
        }
        // With both ends at ground, a source has nothing but a value.
        let known: HashSet<Unknown> = s.branches.iter().map(|b| b.row).collect();
        for &(row, _) in sys.sources.iter().flat_map(|s| &s.rows) {
            if sys.kind(row) == UnknownKind::Current && !known.contains(&row) {
                s.branches.push(Branch { row, ends: [GROUND_UNKNOWN; 2], nature: Nature::Source, controls: Vec::new() });
            }
        }
        s
    }

    fn join_terminals(&mut self, batch: usize) {
        let (t, rule) = (self.sys.batches[batch].topology(), self.paths[batch].rule);
        // Pairs of local unknowns that exchange currents.
        let group = &self.paths[batch].current;
        let mut pairs = Vec::new();
        for (k, &g) in group.iter().enumerate().filter(|(_, &g)| g != Paths::OWN) {
            if g == Paths::ANYWHERE {
                pairs.push((k, None));
            } else if let Some(first) = (0..k).find(|&i| group[i] == g) {
                pairs.push((k, Some(first)));
            }
        }
        for (i, local) in t.index.chunks_exact(t.n_local).enumerate() {
            match rule {
                Rule::Contact => {
                    let other = |p: Option<usize>| p.map_or(GROUND_UNKNOWN, |p| local[p]);
                    pairs.iter().for_each(|&(k, p)| _ = self.nodes.join(local[k], other(p)));
                }
                Rule::Current if self.given(batch, i) == Given::AtItsEnds => _ = self.nodes.join(local[0], local[1]),
                Rule::Current | Rule::Charge => {}
                Rule::Voltage => {
                    self.nodes.join(local[0], local[1]);
                    let depends = self.given(batch, i) != Given::Freely;
                    let nature = if depends { Nature::Controlled } else { Nature::Source };
                    self.branches.push(Branch { row: local[2], ends: [local[0], local[1]], nature, controls: Vec::new() });
                }
            }
        }
    }

    fn slopes(&self, batch: usize, instance: usize) -> Option<Vec<Twin>> {
        source_slopes(self.sys, self.circuit, batch, instance)
    }

    fn given(&self, batch: usize, instance: usize) -> Given {
        let t = self.sys.batches[batch].topology();
        let first = if self.paths[batch].rule == Rule::Voltage { 3 } else { 2 };
        let local = &t.index[instance * t.n_local..][..t.n_local];
        if self.is_capacitor(t.devices[instance]) {
            return Given::Capacitance;
        }
        let Some(slopes) = self.slopes(batch, instance) else { return Given::Elsewhere };
        let deciding = || local[first..].iter().zip(&slopes).filter(|(&u, s)| u != GROUND_UNKNOWN && !s.is_zero());
        if deciding().next().is_none() {
            return Given::Freely;
        }
        let at_its_ends = first == 2 && deciding().all(|(u, _)| local[..2].contains(u));
        // Between two nodes, nothing changes if both voltages rise together.
        let together = deciding().fold(Twin::ZERO, |sum, (_, &s)| sum + s);
        if at_its_ends && (local[..2].contains(&GROUND_UNKNOWN) || together.is_zero()) {
            Given::AtItsEnds
        } else {
            Given::Elsewhere
        }
    }

    fn is_capacitor(&self, device: DeviceId) -> bool {
        let d = &self.circuit.devices[device as usize];
        d.behavior.as_ref().is_some_and(|b| b.inputs.iter().any(|q| is_own_charge(self.circuit, d, q)))
    }

    fn voltages(&self) -> impl Iterator<Item = Unknown> + 'a {
        let sys = self.sys;
        (1..sys.len() as Unknown).filter(move |&u| sys.kind(u) == UnknownKind::Voltage)
    }

    fn leaves_something_open(&mut self) -> bool {
        if self.voltages().any(|u| self.nodes.of(u) != GROUND_UNKNOWN) {
            return true;
        }
        let mut joined = Sets::new(self.sys.len());
        !self.branches.iter().all(|b| joined.join(b.ends[0], b.ends[1]))
    }

    /// Whether something in the circuit may take away exactly what another element does: a
    /// controlled source with a slope that is a number, or a negative resistance.
    fn may_cancel(&self) -> bool {
        let mut sources = (0..).zip(&self.paths).filter(|(_, p)| matches!(p.rule, Rule::Current | Rule::Voltage));
        self.gains || sources.any(|(batch, _): (usize, _)| {
            (0..self.sys.batches[batch].topology().devices.len()).any(|i| {
                let slopes = self.slopes(batch, i).unwrap_or_default();
                slopes.iter().any(|v| !v.is_zero() && v.known().is_some())
            })
        })
    }

    /// Everything that charges link, too.
    fn linked(&self) -> Sets {
        let mut all = self.nodes.clone();
        for stamps in elements(self.sys) {
            let mut rows = stamps.iter().filter(|s| s.c != 0.0 && self.sys.kind(s.row) == UnknownKind::Voltage);
            let Some(first) = rows.next().map(|s| s.row) else { continue };
            rows.for_each(|s| _ = all.join(first, s.row));
            if !balanced(stamps, |s| s.c) {
                all.join(GROUND_UNKNOWN, first);
            }
        }
        for (batch, paths) in self.sys.batches.iter().zip(&self.paths) {
            let t = batch.topology();
            for (i, local) in t.index.chunks_exact(t.n_local).enumerate() {
                for (k, &g) in paths.charge.iter().enumerate().filter(|(_, &g)| g != Paths::OWN) {
                    let other = if g == Paths::ANYWHERE { None } else { (0..k).find(|&i| paths.charge[i] == g) };
                    if let Some(other) = other.map(|i| local[i]).or((g == Paths::ANYWHERE).then_some(GROUND_UNKNOWN)) {
                        all.join(local[k], other);
                    }
                }
                if paths.rule == Rule::Current && self.is_capacitor(t.devices[i]) {
                    all.join(local[0], local[1]);
                }
            }
        }
        all
    }

    /// All nodes that hang together with the first one of these that neither conductors nor
    /// charges link with ground.
    fn part_without_ground(&self, mut unknowns: impl Iterator<Item = Unknown>) -> Option<Region> {
        let mut linked = self.linked();
        let floats = |&u: &Unknown| self.sys.kind(u) == UnknownKind::Voltage && linked.of(u) != GROUND_UNKNOWN;
        let node = unknowns.find(floats)?;
        let part = linked.of(node);
        let rows = self.voltages().filter(|&u| linked.of(u) == part).map(|u| (u, 1.0)).collect();
        Some(Region { rows, ..Region::empty() })
    }

    /// Nodes that neither conductors nor charges link with ground, and not the current of a
    /// controlled source either.
    fn isolated(&mut self) -> (Vec<Tie>, Option<Error>) {
        let mut linked = self.linked();
        for stamps in elements(self.sys).filter(|s| matches!(read(self.sys, s), Element::Feeds)) {
            let mut rows = stamps.iter().filter(|s| s.g != 0.0).map(|s| s.row);
            let first = if balanced(stamps, |s| s.g) { rows.next().unwrap() } else { GROUND_UNKNOWN };
            rows.for_each(|r| _ = linked.join(first, r));
        }
        // Sources that depend on nothing but time.
        let mut free: Vec<(DeviceId, [Unknown; 2])> = Vec::new();
        for (batch, _) in self.paths.iter().enumerate().filter(|(_, p)| p.rule == Rule::Current) {
            let t = self.sys.batches[batch].topology();
            for (i, local) in t.index.chunks_exact(t.n_local).enumerate() {
                if self.given(batch, i) == Given::Freely {
                    free.push((t.devices[i], [local[0], local[1]]));
                } else {
                    linked.join(local[0], local[1]);
                }
            }
        }
        let mut group: Vec<Unknown> = (0..self.sys.len() as Unknown).map(|u| linked.of(u)).collect();
        // Currents have no level.
        (1..group.len()).filter(|&u| self.sys.kind(u as Unknown) == UnknownKind::Current).for_each(|u| group[u] = 0);
        if group.iter().all(|&g| g == GROUND_UNKNOWN) {
            return (Vec::new(), None);
        }
        // Who drives a current across the border of a group.
        let mut driven = Vec::new();
        for (device, ends) in free {
            let [from, to] = ends.map(|end| group[end as usize]);
            driven.extend([from, to].into_iter().filter(|&g| g != 0 && from != to).map(|g| (g, device, None)));
        }
        for (k, s) in self.sys.sources.iter().enumerate() {
            let crossing = net(s, |row| Some(group[row as usize]).filter(|&g| g != 0));
            driven.extend(crossing.into_iter().map(|(g, _)| (g, s.device, Some(k))));
        }

        let names = Names::new(self.sys, self.circuit);
        let noticed = self.noticed(&group);
        let nodes: Vec<Unknown> = self.voltages().filter(|&u| linked.of(u) != 0).collect();
        let everywhere = nodes.len() == self.voltages().count();
        let mut ties: Vec<Tie> = Vec::new();
        let mut seen = HashSet::new();
        for g in nodes.iter().map(|&u| group[u as usize]) {
            if !seen.insert(g) {
                continue;
            }
            let members = || nodes.iter().copied().filter(|&u| group[u as usize] == g);
            let into = || driven.iter().filter(|d| d.0 == g);
            let silent = |k: usize| {
                let s = &self.sys.sources[k].source;
                s.wave.is_none() && s.dc_value() == 0.0 && s.ac_mag == 0.0
            };
            if into().any(|d| !d.2.is_some_and(silent)) {
                return (ties, Some(names.current_without_return(into().map(|d| d.1).collect(), members())));
            }
            let is_named = |&u: &Unknown| (u as usize) < self.sys.n_nodes() && !self.circuit.is_helper(u);
            let node = members().find(is_named).unwrap_or(g);
            let sources = into().filter_map(|d| d.2.map(|k| k as u32)).collect();
            ties.push(Tie { node, sources, noticed_by: noticed.get(&g).copied(), everywhere });
        }
        (ties, None)
    }

    /// The first device that notices when all voltages of a group rise together, for each
    /// group of which there is one. Whatever has a current or a charge at some of its
    /// terminals belongs to one group with all of them, so these are inputs.
    fn noticed(&self, group: &[Unknown]) -> HashMap<Unknown, DeviceId> {
        let mut first: HashMap<Unknown, DeviceId> = HashMap::new();
        let mut note = |g: Unknown, d: DeviceId| {
            let known = first.entry(g).or_insert(d);
            *known = d.min(*known);
        };
        for (k, d) in self.circuit.devices.iter().enumerate() {
            let inputs = match d.kind {
                Kind::Vcvs | Kind::Vccs | Kind::Switch if d.nodes.len() >= 4 => [d.nodes[2], d.nodes[3]],
                _ => continue,
            };
            let [a, b] = inputs.map(|n| group[n as usize]);
            if a != b {
                note(a, k as DeviceId);
                note(b, k as DeviceId);
            }
        }
        for (batch, paths) in self.paths.iter().enumerate().filter(|(_, p)| p.rule != Rule::Contact) {
            let t = self.sys.batches[batch].topology();
            let inputs = if paths.rule == Rule::Voltage { 3 } else { 2 };
            for (i, local) in t.index.chunks_exact(t.n_local).enumerate() {
                let slopes = self.slopes(batch, i);
                let slope = |k: usize| slopes.as_ref().map_or(Twin::unknown(12, k as u64, 0, 1.0), |s| s[k - inputs]);
                let all = (inputs..t.n_local).map(|k| (group[local[k] as usize], slope(k))).collect();
                let all = added(all, |a| a.0, |a, b| a.1 = a.1 + b.1);
                all.iter().filter(|a| a.0 != 0 && !a.1.is_zero()).for_each(|a| note(a.0, t.devices[i]));
            }
        }
        first
    }

    /// All islands and rings with what crosses their borders.
    fn regions(&mut self) -> Vec<Region> {
        let n = self.sys.len();
        let mut regions: Vec<Region> = Vec::new();
        // The regions that each equation takes part in.
        let mut at: Vec<Vec<(u32, f64)>> = vec![Vec::new(); n];
        let mut number = vec![u32::MAX; n];
        for u in self.voltages() {
            let island = self.nodes.of(u) as usize;
            if island == 0 {
                continue;
            }
            if number[island] == u32::MAX {
                number[island] = regions.len() as u32;
                regions.push(Region::empty());
            }
            regions[number[island] as usize].rows.push((u, 1.0));
            at[u as usize].push((number[island], 1.0));
        }
        for ring in rings(n, &self.branches) {
            let rows: Vec<(Unknown, f64)> = ring.iter().map(|&(k, sign)| (self.branches[k].row, sign)).collect();
            rows.iter().for_each(|&(row, sign)| at[row as usize].push((regions.len() as u32, sign)));
            let ring = ring.iter().map(|&(k, _)| self.branches[k].clone()).collect();
            regions.push(Region { ring, rows, ..Region::empty() });
        }
        self.sum_elements(&at, &mut regions);
        self.sum_devices(&at, &mut regions);
        for (k, s) in self.sys.sources.iter().enumerate() {
            let mut all: Vec<(u32, f64)> = Vec::new();
            for &(row, weight) in &s.rows {
                all.extend(at[row as usize].iter().map(|&(r, sign)| (r, sign * weight)));
            }
            for (r, weight) in added(all, |x| x.0, |a, b| a.1 += b.1) {
                if weight != 0.0 {
                    regions[r as usize].sum.sources.push((k as u32, weight));
                }
            }
        }
        regions
    }

    /// Fill in the charges of other equations that take part in a law.
    fn add_rest(&self, laws: &mut [Law]) {
        let mut laws: Vec<&mut Law> = laws.iter_mut().filter(|l| !l.others.is_empty()).collect();
        if laws.is_empty() {
            return;
        }
        let mut at: Vec<Vec<(u32, f64)>> = vec![Vec::new(); self.sys.len()];
        for (k, law) in laws.iter().enumerate() {
            law.others.iter().for_each(|&(u, weight)| at[u as usize].push((k as u32, weight)));
        }
        let mut sums: Vec<Region> = vec![Region::empty(); laws.len()];
        self.sum_elements(&at, &mut sums);
        self.sum_devices(&at, &mut sums);
        for (law, Region { mut sum, .. }) in laws.iter_mut().zip(sums) {
            sum.linear.retain_mut(|l| {
                l.1 = 0.0;
                l.2 != 0.0
            });
            law.rest = Sum { linear: sum.linear, charges: sum.charges, ..Sum::default() };
        }
    }

    fn sum_elements(&self, at: &[Vec<(u32, f64)>], regions: &mut [Region]) {
        for stamps in elements(self.sys).filter(|s| s.iter().any(|s| !at[s.row as usize].is_empty())) {
            let element = read(self.sys, stamps);
            let mut parts: Vec<((u32, Unknown), f64, f64)> = Vec::new();
            for s in stamps {
                // Conductors never cross a border. The ends of a branch cancel in a ring,
                // and its current does in an island.
                let g = if matches!(element, Element::Feeds) { s.g } else { 0.0 };
                parts.extend(at[s.row as usize].iter().map(|&(r, sign)| ((r, s.col), sign * g, sign * s.c)));
            }
            if let Element::Branch(b) = &element {
                for &(col, g) in &b.controls {
                    parts.extend(at[b.row as usize].iter().map(|&(r, sign)| ((r, col), sign * g, 0.0)));
                }
            }
            for ((r, col), g, c) in added(parts, |p| p.0, |a, b| (a.1, a.2) = (a.1 + b.1, a.2 + b.2)) {
                if g == 0.0 && c == 0.0 {
                    continue;
                }
                let region = &mut regions[r as usize];
                region.sum.linear.push((col, g, c));
                region.fed |= g != 0.0;
                if g != 0.0 && !region.is_ring() {
                    let here = |s: &&Stamp| s.col == col && s.g != 0.0 && at[s.row as usize].iter().any(|a| a.0 == r);
                    region.sum.entries.extend(stamps.iter().filter(here).map(|s| (s.row, col, s.g)));
                }
            }
        }
    }

    fn sum_devices(&self, at: &[Vec<(u32, f64)>], regions: &mut [Region]) {
        for (batch, paths) in self.paths.iter().enumerate() {
            let t = self.sys.batches[batch].topology();
            let members = |g: u8| (0..t.n_local).filter(move |&k| paths.charge[k] == g);
            let groups: Vec<Vec<usize>> = (0..t.n_local)
                .filter(|&k| ![Paths::OWN, Paths::ANYWHERE].contains(&paths.charge[k]))
                .filter(|&k| members(paths.charge[k]).next() == Some(k))
                .map(|k| members(paths.charge[k]).collect::<Vec<_>>())
                .filter(|m| m.len() > 1)
                .collect();
            for (i, local) in t.index.chunks_exact(t.n_local).enumerate() {
                let terminal = |k: usize, weight: f64, ends| Terminal {
                    batch: batch as u32,
                    instance: i as u32,
                    local: k as u8,
                    weight,
                    ends,
                };
                for group in &groups {
                    // What one group stores adds up to nothing.
                    let weight = |k: usize, r: u32| at[local[k] as usize].iter().find(|a| a.0 == r).map_or(0.0, |a| a.1);
                    let all: Vec<u32> = group.iter().flat_map(|&k| &at[local[k] as usize]).map(|a| a.0).collect();
                    for r in added(all, |&r| r, |_, _| {}) {
                        if group.iter().any(|&k| weight(k, r) != weight(group[0], r)) {
                            let inside = group.iter().map(|&k| (k, weight(k, r))).filter(|w| w.1 != 0.0);
                            regions[r as usize].sum.charges.extend(inside.map(|(k, w)| terminal(k, w, [0; 2])));
                        }
                    }
                }
                match paths.rule {
                    Rule::Current => {
                        let [from, to] = [0, 1].map(|k| at[local[k] as usize].first().map(|r| r.0));
                        if from == to {
                            continue;
                        }
                        let given = self.given(batch, i);
                        for (k, r) in [from, to].into_iter().enumerate().filter_map(|(k, r)| Some((k, r?))) {
                            let region = &mut regions[r as usize];
                            if given == Given::Capacitance {
                                region.hidden.push(t.devices[i]);
                                continue;
                            }
                            region.sum.flows.push(terminal(k, 1.0, [0; 2]));
                            region.fed |= given != Given::Freely;
                        }
                    }
                    Rule::Voltage => {
                        let given = || self.given(batch, i);
                        for &(r, sign) in &at[local[2] as usize] {
                            regions[r as usize].sum.flows.push(terminal(2, sign, [local[0], local[1]]));
                            regions[r as usize].fed |= given() != Given::Freely;
                        }
                    }
                    Rule::Contact | Rule::Charge => {}
                }
            }
        }
    }
}

/// The stamps of each linear element.
fn elements(sys: &System) -> impl Iterator<Item = &[Stamp]> {
    sys.stamps.chunk_by(|a, b| a.element == b.element)
}

/// The front end turns a capacitance given by an expression into a current, which it finds from
/// the one through a capacitor that it adds: see `sumac-netlist`. A source of the same name with
/// `#i` at its end senses that. No direct current flows there.
fn is_own_charge(circuit: &Circuit, d: &Device, q: &Quantity) -> bool {
    let sensed = |s: DeviceId| circuit.devices[s as usize].name.strip_suffix("#i") == Some(&d.name);
    d.kind == Kind::BehavioralI && matches!(q, Quantity::Current(s) if sensed(*s))
}

/// Derivatives of what a behavioural source gives with respect to its inputs, at a point of
/// which nothing is known. Nothing at all is known of one that has no expression.
pub(crate) fn source_slopes(sys: &System, circuit: &Circuit, batch: usize, instance: usize) -> Option<Vec<Twin>> {
    let t = sys.batches[batch].topology();
    let device = &circuit.devices[t.devices[instance] as usize];
    let behavior = device.behavior.as_ref()?;
    let local = &t.index[instance * t.n_local..][..t.n_local];
    let inputs = behavior.inputs.iter().zip(&local[t.n_local - behavior.inputs.len()..]);
    let value = |(q, &u): (&Quantity, &Unknown)| match q {
        Quantity::Voltage(0) => Twin::ZERO,
        Quantity::Current(_) if is_own_charge(circuit, device, q) => Twin::ZERO,
        Quantity::Voltage(_) | Quantity::Current(_) => Twin::unknown(10, u as u64, 0, 1.0),
        Quantity::Time => Twin::unknown(11, 0, 0, 1.0),
        Quantity::Temperature => Twin::from(circuit.options.temp),
    };
    let inputs: Vec<Twin> = inputs.map(value).collect();
    let factor = Twin::from(if device.kind == Kind::BehavioralV { 1.0 } else { device.params.get_or("m", 1.0) });
    Some(slopes(behavior.program.expr(), &inputs).into_iter().map(|s| s * factor).collect())
}

/// What a source adds to each of several sums of equations; `sum_of` says which a row
/// belongs to.
fn net(s: &SourceStamp, sum_of: impl Fn(Unknown) -> Option<u32>) -> Vec<(u32, f64)> {
    let rows = s.rows.iter().filter_map(|&(row, weight)| Some((sum_of(row)?, weight)));
    added(rows.collect(), |x| x.0, |a, b| a.1 += b.1).into_iter().filter(|x| x.1 != 0.0).collect()
}

/// Sort, and add up what has the same key.
fn added<T, K: Ord>(mut all: Vec<T>, key: impl Fn(&T) -> K, add: impl Fn(&mut T, &T)) -> Vec<T> {
    all.sort_by_key(&key);
    all.dedup_by(|b, a| {
        let same = key(a) == key(b);
        if same {
            add(a, b);
        }
        same
    });
    all
}

/// Closed rings of branches, each as places in the list with a sign: +1 where it is
/// passed from its first end to its second. All others are sums of these. The first branch
/// of each is in no other one, but perhaps in those without controlled sources.
///
/// Sources come first and controlled ones last, so that a ring contains a coil only if it
/// needs one, and a controlled source only if it needs one. Coils are joined breadth
/// first, which keeps rings short.
fn rings(n: usize, branches: &[Branch]) -> Vec<Vec<(usize, f64)>> {
    let mut joined = Sets::new(n);
    let mut tree: Vec<Vec<u32>> = vec![Vec::new(); n];
    let mut closing = Vec::new();
    let join = |joined: &mut Sets, tree: &mut Vec<Vec<u32>>, closing: &mut Vec<usize>, nature: Nature| {
        for (k, b) in branches.iter().enumerate().filter(|(_, b)| b.nature == nature) {
            if joined.join(b.ends[0], b.ends[1]) {
                b.ends.iter().for_each(|&end| tree[end as usize].push(k as u32));
            } else {
                closing.push(k);
            }
        }
    };
    join(&mut joined, &mut tree, &mut closing, Nature::Source);
    let mut coils: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (k, b) in branches.iter().enumerate().filter(|(_, b)| b.nature == Nature::Coil) {
        b.ends.iter().for_each(|&end| coils[joined.of(end) as usize].push(k));
    }
    let (mut reached, mut done) = (vec![false; n], vec![false; branches.len()]);
    for start in 0..n {
        if coils[start].is_empty() || reached[start] {
            continue;
        }
        reached[start] = true;
        let mut next = VecDeque::from([start]);
        while let Some(here) = next.pop_front() {
            for &k in &coils[here] {
                if std::mem::replace(&mut done[k], true) {
                    continue;
                }
                let ends = branches[k].ends;
                let other = ends.map(|end| joined.of(end) as usize).into_iter().find(|&o| !reached[o]);
                if let Some(other) = other {
                    reached[other] = true;
                    next.push_back(other);
                    ends.iter().for_each(|&end| tree[end as usize].push(k as u32));
                } else {
                    closing.push(k);
                }
            }
        }
    }
    branches.iter().filter(|b| b.nature == Nature::Coil).for_each(|b| _ = joined.join(b.ends[0], b.ends[1]));
    join(&mut joined, &mut tree, &mut closing, Nature::Controlled);
    if closing.is_empty() {
        return Vec::new();
    }

    // The way up from each node, over which branch, and how far it is.
    let mut up: Vec<Option<(Unknown, u32)>> = vec![None; n];
    let mut depth = vec![u32::MAX; n];
    for start in 0..n {
        if depth[start] != u32::MAX || tree[start].is_empty() {
            continue;
        }
        depth[start] = 0;
        let mut next = VecDeque::from([start]);
        while let Some(here) = next.pop_front() {
            for &k in &tree[here] {
                let ends = branches[k as usize].ends;
                let other = ends[(ends[0] as usize == here) as usize] as usize;
                if depth[other] == u32::MAX {
                    depth[other] = depth[here] + 1;
                    up[other] = Some((here as Unknown, k));
                    next.push_back(other);
                }
            }
        }
    }
    let ring = |k: usize| {
        let mut ring = vec![(k, 1.0)];
        // From the second end of the closing branch back to its first.
        let [mut to, mut from] = branches[k].ends;
        let mut back = Vec::new();
        while from != to {
            let climb = |at: &mut Unknown, sign: f64| {
                let (above, k) = up[*at as usize].expect("both ends are in one tree");
                let forward = branches[k as usize].ends[0] == *at;
                *at = above;
                (k as usize, if forward { sign } else { -sign })
            };
            if depth[from as usize] >= depth[to as usize] {
                ring.push(climb(&mut from, 1.0));
            } else {
                back.push(climb(&mut to, -1.0));
            }
        }
        ring.extend(back.into_iter().rev());
        ring
    };
    closing.sort_unstable();
    let is_controlled = |&k: &usize| branches[k].nature == Nature::Controlled;
    let (controlled, given): (Vec<usize>, Vec<usize>) = closing.into_iter().partition(is_controlled);
    let mut rings: Vec<Vec<(usize, f64)>> = given.into_iter().map(ring).collect();
    rings.extend(own_coils(controlled.into_iter().map(ring).collect(), branches));
    rings
}

/// Combine rings so that each has a coil that is in no other one, and put that first.
/// A ring without coils stays as it is.
fn own_coils(rings: Vec<Vec<(usize, f64)>>, branches: &[Branch]) -> Vec<Vec<(usize, f64)>> {
    let mut first: Vec<usize> = rings.iter().map(|r| r[0].0).collect();
    let mut rings: Vec<BTreeMap<usize, f64>> = rings.into_iter().map(|r| r.into_iter().collect()).collect();
    for j in 0..rings.len() {
        let coil = rings[j].iter().find(|(&k, _)| branches[k].nature == Nature::Coil).map(|(&k, &sign)| (k, sign));
        let Some((coil, sign)) = coil else { continue };
        rings[j].values_mut().for_each(|s| *s *= sign);
        let own = rings[j].clone();
        for (_, other) in rings.iter_mut().enumerate().filter(|(i, r)| *i != j && r.contains_key(&coil)) {
            let factor = other[&coil];
            for (&k, &sign) in &own {
                *other.entry(k).or_insert(0.0) -= factor * sign;
            }
            other.retain(|_, sign| *sign != 0.0);
        }
        first[j] = coil;
    }
    let start_with = |(ring, first): (BTreeMap<usize, f64>, usize)| {
        let mut ring: Vec<(usize, f64)> = ring.into_iter().collect();
        ring.sort_by_key(|&(k, _)| k != first);
        ring
    };
    rings.into_iter().zip(first).map(start_with).collect()
}

/// Nodes of `.ic` cards, for [`Open::laws`].
pub(crate) fn held(ics: &[(NodeId, f64)]) -> Vec<Unknown> {
    ics.iter().map(|&(node, _)| node).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Simulator;
    use sumac_circuit::{Source, GROUND};

    /// What was found in a circuit of these elements: whether the matrix was searched, the
    /// laws, and the nodes tied to ground. Nodes are a, b, c and d; the last one is ground.
    fn found(devices: &[(&str, Kind, &str, f64)]) -> (bool, Vec<Law>, usize) {
        let mut c = Circuit::new("");
        let nodes: Vec<_> = ["a", "b", "c", "d"].iter().map(|n| c.node(n)).chain([GROUND]).collect();
        for &(name, kind, ends, value) in devices {
            let ends: Vec<_> = ends.chars().map(|e| nodes["abcd0".find(e).unwrap()]).collect();
            let source = matches!(kind, Kind::VSource | Kind::ISource);
            let d = Device::new(name, kind, &ends);
            let named = |d: Device| match kind {
                Kind::Resistor => d.with("r", value),
                Kind::Capacitor => d.with("c", value),
                Kind::Inductor => d.with("l", value),
                Kind::Vcvs | Kind::Vccs => d.with("gain", value),
                _ => d,
            };
            c.add(if source { d.with_source(Source::dc(value)) } else { named(d) }).unwrap();
        }
        let sim = Simulator::new(c.clone(), &sumac_models::builders()).unwrap();
        assert!(sim.open.refused.is_none() && sim.open.unsolved.is_none());
        let laws = sim.open.laws(&sim.core.eq.sys, &c, &[], &linear_conductances(&sim.core.eq.sys)).unwrap();
        (sim.open.found(), laws, sim.open.ties.len())
    }

    /// Then the search costs one look at each element, and everything else is as it would
    /// be without it.
    #[test]
    fn where_nothing_is_open_nothing_is_done() {
        let ladder = [
            ("v1", Kind::VSource, "a0", 1.0), ("r1", Kind::Resistor, "ab", 1e3), ("c1", Kind::Capacitor, "b0", 1e-12),
            ("l1", Kind::Inductor, "bc", 1e-6), ("r2", Kind::Resistor, "c0", 1e3), ("c2", Kind::Capacitor, "bd", 1e-12),
            ("r3", Kind::Resistor, "d0", 1e12),
        ];
        let (searched, laws, ties) = found(&ladder);
        assert!(!searched && laws.is_empty() && ties == 0);
        // The exact matrix of a circuit with a gain is searched, but this one holds.
        let amplifier = [
            ("v1", Kind::VSource, "a0", 1.0), ("r1", Kind::Resistor, "ab", 1e3), ("e1", Kind::Vcvs, "c00b", 1e5),
            ("c1", Kind::Capacitor, "bc", 1e-12), ("r2", Kind::Resistor, "d0", 1e3), ("c2", Kind::Capacitor, "d0", 1e-12),
        ];
        let (searched, laws, ties) = found(&amplifier);
        assert!(searched && laws.is_empty() && ties == 0);
    }

    /// Entries of the factors for a floating net: resistors in a row, every third node with
    /// another one to the node `back` before it, and 1 fF at each node.
    fn entries_of_a_net(n: usize, back: usize, ohms: impl Fn(usize) -> f64) -> usize {
        let mut c = Circuit::new("");
        let nodes: Vec<_> = (0..n).map(|k| c.node(&format!("n{k}"))).collect();
        let source = c.node("in");
        c.add(Device::new("v1", Kind::VSource, &[source, GROUND]).with_source(Source::dc(1.0))).unwrap();
        let mut two = |kind, letter: &str, a, b, value: f64| {
            let name = format!("{letter}{}", c.devices.len());
            c.add(Device::new(&name, kind, &[a, b]).with(letter, value)).unwrap();
        };
        two(Kind::Capacitor, "c", source, nodes[0], 1e-15);
        for k in 0..n {
            two(Kind::Capacitor, "c", nodes[k], GROUND, 1e-15);
            for back in [1, back].into_iter().filter(|&b| 0 < b && b <= k && (b == 1 || k % 3 == 0)) {
                two(Kind::Resistor, "r", nodes[k - back], nodes[k], ohms(k));
            }
        }
        let mut sim = Simulator::new(c, &sumac_models::builders()).unwrap();
        let x = sim.op().unwrap();
        let charge: f64 = nodes.iter().map(|&n| x[n as usize]).sum();
        assert!((charge * (n + 1) as f64 / n as f64 - 1.0).abs() < 1e-12, "{charge}");
        sim.dc.solver.entries()
    }

    /// The equation of the law has an entry for every node. The factors must not.
    #[test]
    fn a_large_island_does_not_fill_the_matrix() {
        let n = 10_000;
        // Without care for this, it is 8.6 million.
        let entries = entries_of_a_net(n, 7, |k| 1.0 + (k % 7) as f64);
        assert!(entries < 10 * n, "{entries}");
        // Resistors in a row conduct the less, the more there are. With care for the many
        // charges alone it is 12 million, and a ladder of 100,000 nodes took 55 GB.
        let n = 5_000;
        let entries = entries_of_a_net(n, 0, |k| if k % 97 == 0 { 1e3 } else { 1.0 });
        assert!(entries < 10 * n, "{entries}");
    }

    #[test]
    fn each_open_part_has_its_law() {
        let open = [
            ("v1", Kind::VSource, "a0", 1.0), ("c1", Kind::Capacitor, "ab", 1e-12), ("c2", Kind::Capacitor, "b0", 1e-12),
            ("l1", Kind::Inductor, "a0", 1e-6), ("r1", Kind::Resistor, "cd", 1e3), ("c3", Kind::Capacitor, "c0", 1e-12),
        ];
        let (_, laws, ties) = found(&open);
        let members: Vec<Vec<(Unknown, f64)>> = laws.iter().map(|l| l.members()).collect();
        // Node b, then c and d, then the ring of v1 and l1, whose currents are 5 and 6. The
        // law stands in the place of the coil's equation.
        assert_eq!(members[..2], [vec![(2, 1.0)], vec![(3, 1.0), (4, 1.0)]]);
        assert_eq!((members.len(), ties), (3, 0));
        let ring: Vec<(Unknown, f64)> = members[2].iter().map(|&(u, w)| (u, w.abs())).collect();
        assert_eq!((ring, laws[2].row), (vec![(6, 1.0), (5, 1.0)], 6));
        assert_eq!(members[2].iter().map(|m| m.1).sum::<f64>(), 0.0);
    }
}
