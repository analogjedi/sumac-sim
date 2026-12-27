/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Which equations decide something, and whether all of them together decide everything.
//!
//! That is not obvious where controlled sources feed islands or rings. The current of such
//! a source may or may not depend on the level of the island, by way of the whole circuit.
//! If it does, as in an amplifier with feedback, the DC equations determine the level. If
//! it does not, as in an integrator without a way back, they leave it open, and the charge
//! decides. And a gain may just cancel what a resistor does, as in a buffer that drives
//! the other end of the resistor at its input. These are questions about the rank of a
//! matrix, so they are answered with exact numbers: those of linear elements as they are,
//! and for the slopes of devices, which are different at every point, random ones that
//! obey what is always true of them: see [`super::field`].
//!
//! Where a combination of the equations depends on no unknown at all, or only on what laws
//! have fixed already, the same combination of all charges and fluxes does not change with
//! time. That is a law. It contains the charge of an island, and besides, with the weights
//! that the matrix gives them, charges that change the current of the source while the
//! circuit comes to rest: what flows into a capacitor passes a current mirror, too.
//!
//! These weights are numbers where only linear elements are in the way. If they depend on
//! the operating point there is no such sum. Then the charge of the island alone counts:
//! nothing but the source ever feeds it, and it is taken as empty when that comes to rest.

use super::field::{Exact, Twin};
use super::{elements, read, Element, Fixed, Law, Nature, Region, Sets, Structure, Terminal};
use sumac_device::{Paths, Rule, System, Unknown, UnknownKind, GROUND_UNKNOWN};
use sumac_sparse::{Error as LuError, Lu, Pattern, Scalar, Settings, Symbolic};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

/// Why there are no laws.
pub(super) enum Refusal {
    /// Controlled sources feed all this, and nothing links it with ground.
    NoReturn(Region),
    /// Neither voltages nor fluxes decide about the current round these rings.
    Rings(Vec<Region>),
    /// What these regions have in common depends on the operating point.
    Mixed(Vec<Region>),
    /// The rest of the circuit leaves this unknown open.
    Singular(Unknown),
}

/// Random numbers for different purposes.
const CURRENT: u64 = 20;
const CHARGE: u64 = 21;
const LEVEL: u64 = 22;
const INPUT: u64 = 23;
const COIL: u64 = 24;
/// What stands for the conductance that holds a node.
const HOLD: f64 = 1e10;

/// A sum of unknowns with factors.
type Sum = Vec<(Unknown, Twin)>;
/// A sum of equations with factors.
type Weights = BTreeMap<Unknown, Twin>;

/// A combination of equations without any unknown, but for what earlier laws say.
struct Combination {
    weights: Weights,
    /// The laws found before whose charges it contains, by their numbers.
    follows: Weights,
}

impl Combination {
    /// Take away so much of another one, which has a one at `row`, that nothing is left there.
    fn without(&mut self, row: Unknown, other: &Combination) {
        if let Some(&factor) = self.weights.get(&row) {
            take(&mut self.weights, factor, &other.weights);
            take(&mut self.follows, factor, &other.follows);
        }
    }
    fn scale(&mut self, factor: Twin) {
        self.weights.values_mut().chain(self.follows.values_mut()).for_each(|w| *w = *w * factor);
    }
}

/// One with its law.
struct Found {
    /// The equation that the law replaces. The weights of later ones are zero there.
    row: Unknown,
    of: Combination,
    /// The charges and fluxes of which the law says that they add up to nothing.
    sum: Sum,
    law: Law,
}

/// The laws of all regions that need one, and of whatever else is open. `conductances` has
/// the sum of their sizes for each node.
pub(super) fn laws(s: &Structure<'_>, regions: Vec<Region>, conductances: &[f64]) -> Result<Vec<Law>, Refusal> {
    let rows = Rows { s, coils: Coils::new(s.sys) };
    let (fed, free): (Vec<Region>, Vec<Region>) = regions.into_iter().partition(|r| r.fed);

    // Those that nothing feeds have a law in any case.
    let size = s.sys.len();
    let mut replaced = vec![false; size];
    free.iter().for_each(|r| replaced[r.rows[0].0 as usize] = true);
    let all: Vec<Law> = free.iter().map(|r| Law::of(r.rows[0].0, vec![(r.clone(), 1.0)])).collect();
    let equations = rows.matrix(&replaced, &free);
    let Err(open) = equations.factor::<Exact>() else { return Ok(all) };

    let Some((mut lu, n)) = equations.closed(&fed) else { return Err(Refusal::Singular(open)) };
    // The equations whose sum is this sum of unknowns, and the levels that it takes for
    // that. Beyond the unknowns, `sum` may ask for some of the added currents.
    let mut solve = |sum: &Sum| -> (Weights, Weights) {
        let mut y = vec![Twin::ZERO; size + n];
        sum.iter().for_each(|&(u, v)| y[u as usize] = y[u as usize] + v);
        lu.solve_transpose_unchecked(&mut y[1..]);
        let part = |y: &[Twin]| (0..).zip(y).filter(|(_, v)| !v.is_zero()).map(|(k, &v)| (k, v)).collect();
        (part(&y[..size]), part(&y[size..]))
    };
    let search = Search::new(&rows, &fed, replaced, conductances);

    // Where a combination takes no levels, the circuit itself has it. Each is a sum of
    // added currents and of laws found before.
    let mut levels = Independent::default();
    let added = |k: Unknown| (size as Unknown + k, Twin::ONE);
    let mut fresh: Vec<Weights> = (0..n as Unknown).filter_map(|k| levels.add(solve(&vec![added(k)]).1)).collect();
    let mut found: Vec<Found> = Vec::new();
    let mut charges = Independent::default();
    while !fresh.is_empty() {
        let mut new: Vec<(Unknown, Combination)> = Vec::new();
        for d in fresh {
            let number = |k: Unknown| (k as usize).checked_sub(n);
            let part = |(&k, &f): (&Unknown, &Twin)| match number(k) {
                None => vec![(size as Unknown + k, f)],
                Some(law) => found[law].sum.iter().map(|&(u, v)| (u, v * f)).collect(),
            };
            let (weights, _) = solve(&d.iter().flat_map(part).collect());
            let follows = d.iter().filter_map(|(&k, &f)| Some((number(k)? as Unknown, f))).collect();
            let mut one = Combination { weights, follows };
            found.iter().for_each(|l| one.without(l.row, &l.of));
            new.iter().for_each(|(row, other)| one.without(*row, other));
            let Some(row) = search.choose(&one.weights) else { return Err(search.void(&[&one.weights], &free, open)) };
            one.scale(Twin::ONE / one.weights[&row]);
            new.iter_mut().for_each(|(_, other)| other.without(row, &one));
            new.push((row, one));
        }
        let alone = search.alone(&new);
        let counted = new.iter().zip(&alone).filter(|(_, alone)| **alone);
        let empty: BTreeSet<usize> = counted.filter_map(|((_, of), _)| search.only_part(&of.weights)).collect();
        fresh = Vec::new();
        for ((row, of), alone) in new.into_iter().zip(alone) {
            let (mut law, sum) = search.law(row, &of.weights, alone, &empty)?;
            if let Some(others) = charges.add(total(&sum)) {
                let others = others.keys().filter_map(|&k| found.get(k as usize));
                let all: Vec<&Weights> = others.map(|l| &l.of.weights).chain([&of.weights]).collect();
                return Err(search.void(&all, &free, open));
            }
            // The laws of regions that nothing feeds stand among the equations.
            let first = of.weights.iter().filter(|(&u, _)| search.replaced[u as usize]).map(|(&u, &w)| (u, -w));
            let later = of.follows.iter().map(|(&k, &f)| (found[k as usize].row, f));
            law.follows = first.chain(later).map(|(row, f)| (row, f.known())).collect();
            fresh.extend(levels.add(solve(&sum).1));
            found.push(Found { row, of, sum, law });
        }
    }
    Ok(all.into_iter().chain(found.into_iter().map(|l| l.law)).collect())
}

/// Sums of which none is a combination of the others.
#[derive(Default)]
struct Independent {
    /// Each has a one at a place where all later ones have nothing. Which of the sums that
    /// were added there are in it, and how often.
    rows: Vec<(Unknown, Weights, Weights)>,
    /// Where this place is.
    at: HashMap<Unknown, usize>,
    added: u32,
}

impl Independent {
    /// Add one. If it is a combination of others, returns one that is zero: of the sums in
    /// the order in which they were added.
    fn add(&mut self, mut sum: Weights) -> Option<Weights> {
        let mut made = Weights::from([(self.added, Twin::ONE)]);
        self.added += 1;
        let known = |s: &Weights, at: &HashMap<Unknown, usize>| s.keys().filter_map(|u| at.get(u).copied()).collect();
        let mut next: BTreeSet<usize> = known(&sum, &self.at);
        while let Some(k) = next.pop_first() {
            let (place, other, of) = &self.rows[k];
            let Some(&factor) = sum.get(place) else { continue };
            take(&mut sum, factor, other);
            take(&mut made, factor, of);
            next.extend(known(other, &self.at).into_iter().filter(|&j| j > k));
        }
        let largest = sum.iter().max_by(|a, b| a.1.magnitude().total_cmp(&b.1.magnitude()));
        let Some((&place, &largest)) = largest else { return Some(made) };
        let factor = Twin::ONE / largest;
        sum.values_mut().chain(made.values_mut()).for_each(|v| *v = *v * factor);
        self.at.insert(place, self.rows.len());
        self.rows.push((place, sum, made));
        None
    }
}

/// Add up what there is of each unknown.
fn total(sum: &Sum) -> Weights {
    let mut all = Weights::new();
    for &(u, v) in sum {
        let total = all.entry(u).or_insert(Twin::ZERO);
        *total = *total + v;
    }
    all.retain(|_, v| !v.is_zero());
    all
}

fn take(from: &mut Weights, factor: Twin, other: &Weights) {
    for (&u, &w) in other {
        let rest = from.entry(u).or_insert(Twin::ZERO);
        *rest = *rest - factor * w;
        if rest.is_zero() {
            from.remove(&u);
        }
    }
}

/// What turns a combination of equations into a law.
struct Search<'a> {
    rows: &'a Rows<'a>,
    fed: &'a [Region],
    /// Equations in whose place there is the law of a region that nothing feeds.
    replaced: Vec<bool>,
    /// Slopes of the charge or flux in each equation.
    stored: Vec<Sum>,
    /// The fed island of each node, and the fed ring that a coil has to itself.
    region: HashMap<Unknown, usize>,
    /// Independent sources in each equation.
    sources: HashMap<Unknown, Vec<(u32, f64)>>,
    /// The equations that expressions add something to, and from which one they take it. For
    /// the voltage of a source that is ground, as it is for the current that holds a node.
    given: HashMap<Unknown, Vec<Unknown>>,
    conductances: &'a [f64],
}

impl<'a> Search<'a> {
    fn new(rows: &'a Rows<'a>, fed: &'a [Region], replaced: Vec<bool>, conductances: &'a [f64]) -> Search<'a> {
        let own = |r: &'a Region| if r.is_ring() { &r.rows[..1] } else { &r.rows[..] };
        let region = fed.iter().enumerate().flat_map(|(k, r)| own(r).iter().map(move |m| (m.0, k))).collect();
        let mut sources: HashMap<Unknown, Vec<(u32, f64)>> = HashMap::new();
        for (k, s) in (0..).zip(&rows.s.sys.sources) {
            s.rows.iter().for_each(|&(row, factor)| sources.entry(row).or_default().push((k, factor)));
        }
        let mut given: HashMap<Unknown, Vec<Unknown>> = HashMap::new();
        rows.s.held.iter().for_each(|&u| given.entry(u).or_default().push(GROUND_UNKNOWN));
        for (b, paths) in rows.s.sys.batches.iter().zip(&rows.s.paths) {
            let mut takes = |from: Unknown, to: Unknown| given.entry(from).or_default().push(to);
            for local in b.topology().index.chunks_exact(b.topology().n_local) {
                match paths.rule {
                    Rule::Current => {
                        takes(local[0], local[1]);
                        takes(local[1], local[0]);
                    }
                    Rule::Voltage => takes(local[2], GROUND_UNKNOWN),
                    Rule::Contact | Rule::Charge => {}
                }
            }
        }
        Search { rows, fed, replaced, stored: rows.stored(), region, sources, given, conductances }
    }

    /// Whether the charge in this equation counts.
    fn counts(&self, u: Unknown) -> bool {
        !self.replaced[u as usize] && !self.stored[u as usize].is_empty()
    }

    /// The regions that take part in a combination as a whole, with their weights: islands
    /// if all their nodes count alike, and rings as the coil does that is in no other one.
    fn parts(&self, weights: &Weights) -> BTreeMap<usize, Twin> {
        let weight = |u: Unknown| weights.get(&u).copied().unwrap_or(Twin::ZERO);
        let mut parts: BTreeMap<usize, Twin> = BTreeMap::new();
        let present: BTreeSet<usize> = weights.keys().filter_map(|u| self.region.get(u).copied()).collect();
        for r in present {
            let region = &self.fed[r];
            let (first, sign) = region.rows[0];
            let w = weight(first) * sign.into();
            if !w.is_zero() && (region.is_ring() || region.rows.iter().all(|m| weight(m.0) == w)) {
                parts.insert(r, w);
            }
        }
        parts
    }

    /// How little a voltage moves for what rounding leaves over in this equation.
    fn firmness(&self, u: Unknown) -> f64 {
        match self.rows.s.sys.kind(u) {
            UnknownKind::Voltage => self.conductances[u as usize].max(1e-12),
            UnknownKind::Current => 1.0,
        }
    }

    /// The equation that a law replaces: one of a region if possible, else of something that
    /// stores if possible. What rounding leaves over in all others ends there, so take the
    /// one where it does least.
    fn choose(&self, weights: &Weights) -> Option<Unknown> {
        let larger = |a: f64, b: f64| a > 1.01 * b;
        let mut best: Option<(f64, Unknown)> = None;
        for (r, w) in self.parts(weights) {
            let u = self.fed[r].rows[0].0;
            let size = w.magnitude() * self.firmness(u);
            if best.is_none_or(|b| larger(size, b.0)) {
                best = Some((size, u));
            }
        }
        if best.is_some() {
            return best.map(|b| b.1);
        }
        let mut best: Option<(bool, f64, Unknown)> = None;
        for (&u, w) in weights.iter().filter(|(&u, _)| !self.replaced[u as usize]) {
            let (counts, size) = (self.counts(u), w.magnitude() * self.firmness(u));
            if best.is_none_or(|b| counts && !b.0 || counts == b.0 && larger(size, b.1)) {
                best = Some((counts, size, u));
            }
        }
        best.map(|b| b.2)
    }

    /// Whether islands count alone in each of these laws: where the weight of something
    /// that stores depends on the operating point, for all laws that have a region in
    /// common.
    fn alone(&self, new: &[(Unknown, Combination)]) -> Vec<bool> {
        let mut together = Sets::new(new.len() + self.fed.len());
        for (k, (_, of)) in new.iter().enumerate() {
            let regions = of.weights.keys().filter_map(|u| self.region.get(u));
            regions.for_each(|&r| _ = together.join(k as u32, (new.len() + r) as u32));
        }
        let mut alone = vec![false; new.len() + self.fed.len()];
        for (k, (_, of)) in new.iter().enumerate() {
            alone[together.of(k as u32) as usize] |= of.weights.iter().any(|(&u, w)| self.counts(u) && w.known().is_none());
        }
        (0..new.len()).map(|k| alone[together.of(k as u32) as usize]).collect()
    }

    /// The region that takes part as a whole, if there is only one.
    fn only_part(&self, weights: &Weights) -> Option<usize> {
        let mut parts = self.parts(weights).into_keys();
        parts.next().filter(|_| parts.next().is_none())
    }

    /// Together, the charges and fluxes of these combinations say nothing, and `open` is one
    /// of the unknowns that nothing decides about.
    fn void(&self, combinations: &[&Weights], free: &[Region], open: Unknown) -> Refusal {
        let involved = combinations.iter().flat_map(|w| w.keys().copied());
        if let Some(part) = self.rows.s.part_without_ground([open].into_iter().chain(involved)) {
            return Refusal::NoReturn(part);
        }
        let fed: BTreeSet<usize> = combinations.iter().flat_map(|w| self.parts(w).into_keys()).collect();
        let has = |r: &&Region| combinations.iter().any(|w| w.contains_key(&r.rows[0].0));
        let regions: Vec<Region> = fed.iter().map(|&r| &self.fed[r]).chain(free.iter().filter(has)).cloned().collect();
        let only_regions = combinations.iter().all(|w| w.keys().all(|&u| self.replaced[u as usize]));
        if regions.iter().all(|r| r.is_ring()) && (only_regions || !fed.is_empty()) {
            Refusal::Rings(regions)
        } else {
            Refusal::Singular(open)
        }
    }

    /// What the equations of the circuit add up to with these weights, if that is the same
    /// whatever the unknowns are: the weights are numbers, no node in it is held, and there is no
    /// expression. One that only decides has no slope, but its value depends on the circuit.
    fn fixed(&self, weights: &Weights) -> Option<Vec<(u32, f64)>> {
        let mut sources: Sum = Vec::new();
        for (u, &w) in weights.iter().filter(|(&u, _)| !self.replaced[u as usize]) {
            w.known()?;
            let cancels = |other: &Unknown| !self.replaced[*other as usize] && weights.get(other) == Some(&w);
            if !self.given.get(u).into_iter().flatten().all(cancels) {
                return None;
            }
            let here = self.sources.get(u).into_iter().flatten();
            sources.extend(here.map(|&(k, factor)| (k, w * factor.into())));
        }
        Some(total(&sources).into_iter().map(|(k, w)| (k, w.value())).collect())
    }

    /// The law that replaces the equation `row`, and what it says is zero. Where islands count
    /// alone, some are `empty` by a law of their own.
    fn law(&self, row: Unknown, weights: &Weights, alone: bool, empty: &BTreeSet<usize>) -> Result<(Law, Sum), Refusal> {
        let mut parts = self.parts(weights);
        if !parts.keys().any(|&r| self.fed[r].rows[0].0 == row) {
            parts.clear();
        }
        // What counts besides.
        let mut rest: Weights = weights.iter().filter(|(&u, _)| self.counts(u)).map(|(&u, &w)| (u, w)).collect();
        for (&r, &w) in &parts {
            for &(u, sign) in self.fed[r].rows.iter().filter(|m| self.counts(m.0)) {
                let left = rest.entry(u).or_insert(Twin::ZERO);
                *left = *left - w * sign.into();
            }
        }
        rest.retain(|_, w| !w.is_zero());
        let others = || rest.iter().map(|(&u, w)| (u, w.value())).collect();
        let fixed = self.fixed(weights).map(|sources| Fixed { sources, others: others() });
        let mixed = || {
            let involved: BTreeSet<usize> = weights.keys().filter_map(|u| self.region.get(u).copied()).collect();
            if involved.is_empty() {
                Refusal::Singular(row)
            } else {
                Refusal::Mixed(involved.into_iter().map(|r| self.fed[r].clone()).collect())
            }
        };
        if alone {
            // An island that is empty by its own law adds nothing if all its charges count alike.
            // They are here at all if that law replaces the equation of a node without a charge.
            let present: BTreeSet<usize> = rest.keys().filter_map(|u| self.region.get(u).copied()).collect();
            for r in present.intersection(empty) {
                let stores = || self.fed[*r].rows.iter().map(|m| m.0).filter(|&u| self.counts(u));
                if stores().map(|u| rest.get(&u)).collect::<Vec<_>>().windows(2).all(|w| w[0] == w[1]) {
                    stores().for_each(|u| _ = rest.remove(&u));
                }
            }
            // The nodes of each island must count alike.
            let with_ring = parts.keys().any(|&r| self.fed[r].is_ring());
            if parts.is_empty() || with_ring || rest.keys().any(|u| self.region.contains_key(u)) {
                return Err(mixed());
            }
            rest.clear();
        }

        let mut law = Law { alone, fixed, ..Law::of(row, Vec::new()) };
        let mut sum: Sum = Vec::new();
        for (&r, &w) in &parts {
            let region = &self.fed[r];
            law.regions.push((region.clone(), w.known().ok_or_else(mixed)?));
            sum.extend(self.rows.charge(region).into_iter().map(|(u, v)| (u, v * w)));
        }
        if parts.is_empty() {
            let equations = weights.iter().filter(|(&u, _)| !self.replaced[u as usize]);
            law.equations = equations.map(|(&u, w)| (u, w.value())).collect();
        }
        for (&u, &w) in &rest {
            law.others.push((u, w.known().ok_or_else(mixed)?));
            sum.extend(self.stored[u as usize].iter().map(|&(col, v)| (col, v * w)));
        }
        Ok((law, sum))
    }
}

struct Matrix {
    n: usize,
    places: Vec<(u32, u32)>,
    values: Vec<Twin>,
}

impl Matrix {
    fn new(n: usize) -> Matrix {
        Matrix { n, places: Vec::new(), values: Vec::new() }
    }
    fn add(&mut self, row: Unknown, col: Unknown, value: Twin) {
        if row != GROUND_UNKNOWN && col != GROUND_UNKNOWN {
            self.places.push((row - 1, col - 1));
            self.values.push(value);
        }
    }
    /// The same with more unknowns, each of them added to some equations, and as many more
    /// equations, in which there are the unknowns with the same numbers.
    fn with(&self, borders: &[Vec<Unknown>]) -> Matrix {
        let mut m = Matrix { n: self.n + borders.len(), places: self.places.clone(), values: self.values.clone() };
        for (k, border) in borders.iter().enumerate() {
            let new = (self.n + k) as Unknown;
            for &u in border {
                m.add(new, u, Twin::unknown(LEVEL, u as u64, k as u64, 1.0));
                m.add(u, new, Twin::unknown(INPUT, u as u64, k as u64, 1.0));
            }
        }
        m
    }
    /// The factors with more unknowns and equations that settle what is open, and how many.
    ///
    /// These are an unknown current into each fed region and an equation for its level, both at
    /// one of its nodes: spread over all of them, they fill the factors, to 26 GB for 30,000
    /// nodes in a row. If many regions are fed, few or none may be open, as in a circuit with a
    /// source for every transistor. Then a few currents that go to all of them come first.
    ///
    /// If that is not enough, some gain cancels something. Then currents into all nodes and
    /// levels of everything help.
    fn closed(&self, fed: &[Region]) -> Option<(Lu<Twin>, usize)> {
        let everywhere = |n: usize| vec![(1..self.n as Unknown).collect::<Vec<Unknown>>(); n];
        let own: Vec<Vec<Unknown>> = fed.iter().map(|r| r.rows.iter().map(|m| m.0).collect()).collect();
        let first: Vec<Unknown> = own.iter().map(|r| r[0]).collect();
        let few = [1, 2, 4, 8, 16].into_iter().filter(|n| 16 * n <= own.len()).map(|n| vec![first.clone(); n]);
        let each = first.iter().map(|&u| vec![u]).collect();
        let more = [0, 1, 3, 7, 15, 31, 63, 127, 255, 511].map(|n| (n, &own));
        let more = more.into_iter().map(|(n, own)| [&own[..], &everywhere(n)].concat());
        let mut trials = few.chain([each]).chain(more).filter(|b| !b.is_empty());
        trials.find_map(|borders| Some((self.with(&borders).factor::<Twin>().ok()?, borders.len())))
    }
    /// The factors, or an unknown that the equations leave open.
    fn factor<N: Scalar + From<Twin>>(&self) -> Result<Lu<N>, Unknown> {
        let (pattern, at) = Pattern::from_entries(self.n - 1, &self.places);
        let mut a = vec![N::ZERO; pattern.nnz()];
        at.iter().zip(&self.values).for_each(|(&k, &v)| a[k as usize] = a[k as usize] + v.into());
        let unknown = |e| match e {
            LuError::Singular { col } | LuError::NotFinite { col, .. } => col + 1,
            LuError::StructurallySingular { cols, .. } => cols.iter().min().map_or(1, |c| c + 1),
        };
        // These numbers have no size, so none is a better pivot than another one.
        let symbolic = Symbolic::analyze(&pattern, None, &Settings::default()).map_err(unknown)?;
        let mut lu = Lu::new(Arc::new(symbolic));
        lu.factor(&a).map_err(unknown)?;
        Ok(lu)
    }
}

/// The exact image of the number looked at last. All stamps of an element have the same size.
#[derive(Default)]
struct Value(f64, Twin);

impl Value {
    fn of(&mut self, x: f64) -> Twin {
        if x.abs() != self.0 {
            *self = Value(x.abs(), x.abs().into());
        }
        if x < 0.0 {
            -self.1
        } else {
            self.1
        }
    }
}

/// The equations and the sums of some of them, in exact numbers.
struct Rows<'a> {
    s: &'a Structure<'a>,
    coils: Coils,
}

impl Rows<'_> {
    /// All DC equations but the replaced ones, and the laws of `free` regions.
    fn matrix(&self, replaced: &[bool], free: &[Region]) -> Matrix {
        let mut m = Matrix::new(self.s.sys.len());
        for r in free {
            self.charge(r).into_iter().for_each(|(col, v)| m.add(r.rows[0].0, col, v));
        }
        let mut add = |row: Unknown, col: Unknown, v: Twin| {
            if !replaced[row as usize] {
                m.add(row, col, v);
            }
        };
        let mut value = Value::default();
        self.s.sys.stamps.iter().filter(|s| s.g != 0.0).for_each(|s| add(s.row, s.col, value.of(s.g)));
        self.s.held.iter().for_each(|&u| add(u, u, HOLD.into()));
        for (batch, b) in self.s.sys.batches.iter().enumerate() {
            let t = b.topology();
            for (i, local) in t.index.chunks_exact(t.n_local).enumerate() {
                self.device(batch, i, false, &mut |r, c, v| add(local[r], local[c], v));
            }
        }
        m
    }

    /// Slopes of the charge or flux in each equation.
    fn stored(&self) -> Vec<Sum> {
        let sys = self.s.sys;
        let mut stored: Vec<Sum> = vec![Vec::new(); sys.len()];
        let mut value = Value::default();
        for s in sys.stamps.iter().filter(|s| s.c != 0.0 && s.col != GROUND_UNKNOWN && !self.coils.has(s.row)) {
            stored[s.row as usize].push((s.col, value.of(s.c)));
        }
        self.coils.own.keys().for_each(|&coil| stored[coil as usize] = self.coils.flux(coil));
        for (batch, b) in sys.batches.iter().enumerate() {
            let t = b.topology();
            for (i, local) in t.index.chunks_exact(t.n_local).enumerate() {
                self.device(batch, i, true, &mut |r, c, v| {
                    if local[c] != GROUND_UNKNOWN {
                        stored[local[r] as usize].push((local[c], v));
                    }
                });
            }
        }
        stored[GROUND_UNKNOWN as usize].clear();
        stored
    }

    /// Slopes of the currents of a device, or of its charges, by local unknowns.
    fn device(&self, batch: usize, instance: usize, charges: bool, each: &mut dyn FnMut(usize, usize, Twin)) {
        let paths = &self.s.paths[batch];
        let group = if charges { &paths.charge } else { &paths.current };
        let n = group.len();
        let (purpose, size) = if charges { (CHARGE, 1e-15) } else { (CURRENT, 1e-3) };
        let place = (batch as u64) << 32 | instance as u64;
        let random = |r: usize, c: usize| Twin::unknown(purpose, place, (r * n + c) as u64, size);
        let first = match paths.rule {
            Rule::Contact => {
                self.contact(group, random, each);
                return;
            }
            Rule::Voltage => 3,
            Rule::Current | Rule::Charge => 2,
        };
        if charges != (paths.rule == Rule::Charge) {
            return;
        }
        let slopes = self.s.slopes(batch, instance);
        let slopes = slopes.unwrap_or_else(|| (first..n).map(|k| random(0, k)).collect());
        if paths.rule == Rule::Voltage {
            for (r, c, v) in [(0, 2, 1.0), (1, 2, -1.0), (2, 0, 1.0), (2, 1, -1.0)] {
                each(r, c, v.into());
            }
        }
        for (k, v) in (first..n).zip(slopes) {
            if paths.rule == Rule::Voltage {
                each(2, k, -v);
            } else {
                each(0, k, v);
                each(1, k, -v);
            }
        }
    }

    /// Whatever flows in at one member of a group flows out at the others, and nothing
    /// changes if all voltages rise together. Beyond that nothing is known.
    fn contact(&self, group: &[u8], random: impl Fn(usize, usize) -> Twin, each: &mut dyn FnMut(usize, usize, Twin)) {
        // A level of its own does not rise with the others: see `Paths::ANYWHERE`.
        let apart = |k: &usize| [Paths::OWN, Paths::ANYWHERE].contains(&group[*k]);
        let voltages: Vec<usize> = (0..group.len()).filter(|k| !apart(k)).collect();
        let own: Vec<usize> = (0..group.len()).filter(apart).collect();
        let members = |g: u8| voltages.iter().copied().filter(move |&k| group[k] == g);
        for &r in voltages.iter().chain(&own) {
            let g = group[r];
            if g == Paths::ANYWHERE {
                (0..group.len()).for_each(|c| each(r, c, random(r, c)));
                continue;
            }
            // The last of a group gets what is left over from the others.
            let givers: Vec<(usize, bool)> = if g == Paths::OWN {
                vec![(r, false)]
            } else if members(g).last() != Some(r) {
                vec![(r, false)]
            } else {
                members(g).filter(|&k| k != r).map(|k| (k, true)).collect()
            };
            for (from, opposite) in givers {
                let mut put = |c: usize, v: Twin| each(r, c, if opposite { -v } else { v });
                own.iter().for_each(|&c| put(c, random(from, c)));
                let Some((&last, others)) = voltages.split_last() else { continue };
                let mut sum = Twin::ZERO;
                for &c in others {
                    sum = sum + random(from, c);
                    put(c, random(from, c));
                }
                put(last, -sum);
            }
        }
    }

    /// Slopes of the charge of an island or of the flux of a ring.
    fn charge(&self, r: &Region) -> Sum {
        if r.is_ring() {
            let flux = |&(row, sign): &(Unknown, f64)| {
                self.coils.flux(row).into_iter().map(move |(u, v)| (u, v * sign.into()))
            };
            return r.rows.iter().flat_map(flux).collect();
        }
        let linear = r.sum.linear.iter().filter(|l| l.2 != 0.0).map(|&(u, _, c)| (u, c.into()));
        linear.chain(self.terminals(&r.sum.charges)).collect()
    }

    /// Slopes of the charges at some terminals.
    fn terminals(&self, all: &[Terminal]) -> Sum {
        let mut found = Vec::new();
        for t in all {
            let topology = self.s.sys.batches[t.batch as usize].topology();
            let local = &topology.index[t.instance as usize * topology.n_local..][..topology.n_local];
            self.device(t.batch as usize, t.instance as usize, true, &mut |r, c, v| {
                if r == t.local as usize && local[c] != GROUND_UNKNOWN {
                    found.push((local[c], v * t.weight.into()));
                }
            });
        }
        found
    }
}

/// Inductances and what they have in common.
struct Coils {
    own: HashMap<Unknown, f64>,
    mutual: HashMap<Unknown, Vec<(Unknown, f64)>>,
}

impl Coils {
    fn new(sys: &System) -> Coils {
        let mut coils = Coils { own: HashMap::new(), mutual: HashMap::new() };
        for stamps in elements(sys).filter(|s| s.iter().any(|s| s.c != 0.0 && sys.kind(s.row) == UnknownKind::Current)) {
            match read(sys, stamps) {
                Element::Branch(b) if b.nature == Nature::Coil => {
                    let own = stamps.iter().filter(|s| s.row == b.row).map(|s| -s.c).sum();
                    coils.own.insert(b.row, own);
                }
                Element::Couples => {
                    for s in stamps {
                        coils.mutual.entry(s.row).or_default().push((s.col, -s.c));
                    }
                }
                _ => {}
            }
        }
        coils
    }

    fn has(&self, coil: Unknown) -> bool {
        self.own.contains_key(&coil)
    }

    fn inductance(&self, coil: Unknown) -> f64 {
        self.own.get(&coil).copied().unwrap_or(0.0)
    }

    /// The coupling factor. It was given with the two inductances, so a one is meant to
    /// be a one even where the mutual inductance has been rounded.
    fn coupling(&self, a: Unknown, b: Unknown, mutual: f64) -> f64 {
        let k = mutual / (self.inductance(a) * self.inductance(b)).sqrt();
        format!("{k:.11e}").parse().unwrap_or(k)
    }

    /// Slopes of what a coil adds to its equation: minus its flux. The square root of the
    /// inductance of a coupled coil is a number of its own, so that a coupling of one makes
    /// two fluxes proportional and any other does not. That of four times the inductance is
    /// twice as large.
    fn flux(&self, coil: Unknown) -> Sum {
        let own = self.inductance(coil);
        let Some(coupled) = self.mutual.get(&coil) else { return vec![(coil, (-own).into())] };
        let root = |l: f64| {
            // The power of four below it.
            let exponent = (l.abs().to_bits() >> 52) as i64 - 1023;
            let twos = f64::from_bits(((exponent.div_euclid(2) + 1023) as u64) << 52);
            let rest = l.abs() / twos / twos;
            Twin::binary(twos) * if rest == 1.0 { Twin::ONE } else { Twin::named(COIL, rest.sqrt()) }
        };
        let mut flux = vec![(coil, root(own) * root(own) * Twin::from(-own.signum()))];
        for &(other, m) in coupled {
            let k = Twin::from(-self.coupling(coil, other, m));
            flux.push((other, k * root(own) * root(self.inductance(other))));
        }
        flux
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combinations_that_vanish_are_found_one_by_one() {
        let sum = |all: &[f64]| (0..).zip(all).filter(|v| *v.1 != 0.0).map(|(k, &v)| (k, v.into())).collect::<Weights>();
        let rows = [&[1.0, 2.0, 0.0][..], &[0.0, 0.0, 3.0], &[0.5, 1.0, 0.0], &[1.0, 1.0, 1.0], &[0.0, 1.0, 7.0], &[]].map(sum);
        let mut independent = Independent::default();
        let vanish: Vec<Option<Weights>> = rows.iter().map(|r| independent.add(r.clone())).collect();
        assert_eq!(vanish.iter().map(Option::is_some).collect::<Vec<_>>(), [false, false, true, false, true, true]);
        for combination in vanish.into_iter().flatten() {
            assert!(!combination.is_empty());
            let mut left = Weights::new();
            combination.iter().for_each(|(&k, &factor)| take(&mut left, factor, &rows[k as usize]));
            assert!(left.is_empty(), "{combination:?} leaves {left:?}");
        }
    }

    #[test]
    fn a_matrix_that_is_singular_but_for_rounding_is_singular() {
        // Conductances between three nodes that nothing connects with ground.
        let mut m = Matrix::new(4);
        for (a, b, g) in [(1, 2, 1.0 / 3.0), (2, 3, 1.0 / 7.0), (3, 1, 1.0 / 11.0)] {
            for (row, col, sign) in [(a, a, 1.0), (b, b, 1.0), (a, b, -1.0), (b, a, -1.0)] {
                m.add(row, col, Twin::from(sign * g));
            }
        }
        assert!(m.factor::<Exact>().is_err());
    }

    #[test]
    fn a_large_fed_island_does_not_fill_the_factors() {
        let n = 5_000;
        let mut m = Matrix::new(n + 1);
        for a in 1..n as Unknown {
            for (row, col, g) in [(a, a, 1.0), (a + 1, a + 1, 1.0), (a, a + 1, -1.0), (a + 1, a, -1.0)] {
                m.add(row, col, Twin::from(g));
            }
        }
        let island = Region { rows: (1..=n as Unknown).map(|u| (u, 1.0)).collect(), fed: true, ..Region::empty() };
        let (lu, added) = m.closed(&[island]).unwrap();
        // With a current into every node it is 12 million.
        assert!(added == 1 && lu.stats().entries < 10 * n, "{added}, {}", lu.stats().entries);
    }
}
