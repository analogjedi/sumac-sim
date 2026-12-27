/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Large capacitors between two nodes of which neither is ground.
//!
//! In a short step such a capacitor is an enormous conductance: 47 uF make 1e13 S in 5e-18 s. Added
//! up in the matrix it leaves 2e-3 S of rounding, and that is what the elimination finds between the
//! two nodes and the rest of the circuit. The secondary side of an isolated converter hangs on a
//! megohm, 1e-6 S. So its level would be whatever rounding makes of it.
//!
//! The way out is to solve for other unknowns: for the voltage across the capacitor in place of that
//! at one of its ends, `x_a = y_a + x_b`, and to add the equation of `a` to that of `b`. That is a
//! congruence `T' A T` with a unit triangular `T`: the solution, the determinant and the signs of
//! what grows stay what they were. In exact arithmetic the capacitor is then at one place only, the
//! diagonal of `a`, and here it is put nowhere else, so nothing has to cancel. Several capacitors make
//! trees. One that would close a ring stays where it is.

use crate::equations::Gather;
use sumac_device::{Stamp, System, Unknown, UnknownKind};
use sumac_num::math;
use sumac_sparse::Pattern;

/// The capacitors to treat like this.
#[derive(Default)]
pub(crate) struct Links {
    /// The node that is replaced, the other one, and all capacitance between them. The other one is
    /// replaced earlier in the list, if at all.
    pub links: Vec<(Unknown, Unknown, f64)>,
    /// Those that close a ring of the others, if they are treated apart as well.
    rings: Vec<(Unknown, Unknown, f64)>,
    /// The elements whose capacitance that is.
    elements: Vec<u32>,
    islands: Vec<Island>,
}

/// Nodes that only resistors tie to the others, with some of the capacitors among them. Whatever goes
/// on inside, the currents of these resistors add up to zero, and that alone says how high the island
/// lies. In a step of 1e-18 s even the charge of a diode, rounded, is a microampere, and across 1
/// megohm that is a volt.
struct Island {
    nodes: Vec<Unknown>,
    /// The one of them that stands for how high it lies: see [`Joined`].
    root: Unknown,
    /// Of each of the resistors its end inside, the one outside and its conductance.
    ties: Vec<(Unknown, Unknown, f64)>,
}

impl Links {
    /// All linear capacitors of at least `least` farads between two nodes, the largest first. Trees with
    /// a node that a resistor ties to ground stay where they are, if that conducts at least `firm` times
    /// the largest capacitance in them.
    pub fn new(sys: &System, least: f64, firm: f64) -> Links {
        Links::find(sys, least, firm, false)
    }
    /// The same without looking at what ties a tree to ground, and with those that close a ring.
    pub fn all(sys: &System, least: f64) -> Links {
        Links::find(sys, least, f64::INFINITY, true)
    }
    fn find(sys: &System, least: f64, firm: f64, with_rings: bool) -> Links {
        let node = |u: Unknown| u != 0 && sys.kind(u) == UnknownKind::Voltage;
        // One end of a capacitor takes from the other what it stores: `-C` between them, `C` at both.
        let mut found: Vec<(Unknown, Unknown, f64, u32)> = Vec::new();
        for of in sys.stamps.chunk_by(|a, b| a.element == b.element) {
            let Some(s) = of.iter().find(|s| s.row < s.col && s.c < 0.0 && node(s.row) && node(s.col)) else { continue };
            let is = |row, col, c: f64| of.iter().filter(|t| t.row == row && t.col == col).map(|t| t.c).sum::<f64>() == c;
            if of.len() == 4 && is(s.row, s.row, -s.c) && is(s.col, s.col, -s.c) && is(s.col, s.row, s.c) {
                found.push((s.row, s.col, -s.c, s.element));
            }
        }
        // Those side by side are one.
        found.sort_by_key(|f| (f.0, f.1, f.3));
        let mut sums: Vec<(Unknown, Unknown, f64, Vec<u32>)> = Vec::new();
        for (a, b, c, element) in found {
            match sums.last_mut() {
                Some(l) if (l.0, l.1) == (a, b) => {
                    l.2 += c;
                    l.3.push(element);
                }
                _ => sums.push((a, b, c, vec![element])),
            }
        }
        sums.retain(|l| l.2 >= least);
        sums.sort_by(|a, b| b.2.total_cmp(&a.2).then((a.0, a.1).cmp(&(b.0, b.1))));
        // Trees: a link within one is left out.
        let mut part: Vec<Unknown> = (0..sys.len() as Unknown).collect();
        let mut closing = Vec::new();
        sums.retain(|l| {
            let (a, b) = (part[l.0 as usize], part[l.1 as usize]);
            if a == b {
                if with_rings {
                    closing.push(l.clone());
                }
                return false;
            }
            part.iter_mut().filter(|p| **p == b).for_each(|p| *p = a);
            true
        });
        let mut tied = vec![0.0; sys.len()];
        for of in sys.stamps.chunk_by(|a, b| a.element == b.element) {
            if let [s] = of {
                if s.row == s.col && s.c == 0.0 && node(s.row) {
                    let tied = &mut tied[part[s.row as usize] as usize];
                    *tied = math::max(*tied, s.g);
                }
            }
        }
        // The first of a tree is its largest.
        let mut largest = vec![0.0; sys.len()];
        sums.iter().rev().for_each(|l| largest[part[l.0 as usize] as usize] = l.2);
        sums.retain(|l| {
            let tree = part[l.0 as usize] as usize;
            tied[tree] < firm * largest[tree]
        });
        let mut elements: Vec<u32> = sums.iter().chain(&closing).flat_map(|l| l.3.iter().copied()).collect();
        elements.sort_unstable();
        // From the root of each tree, a node with a name in `part`, outwards.
        let mut placed: Vec<bool> = part.iter().enumerate().map(|(u, &p)| u == p as usize).collect();
        let mut links = Vec::new();
        while links.len() < sums.len() {
            for &(a, b, c, _) in &sums {
                let ends = (placed[a as usize], placed[b as usize]);
                if ends == (true, false) || ends == (false, true) {
                    let (new, old) = if ends.0 { (b, a) } else { (a, b) };
                    placed[new as usize] = true;
                    links.push((new, old, c));
                }
            }
        }
        let islands = if links.is_empty() { Vec::new() } else { islands(sys, &links) };
        let rings = closing.into_iter().map(|l| (l.0, l.1, l.2)).collect();
        Links { links, rings, elements, islands }
    }
    /// Lift each island in `x` to where the currents of its resistors add up to zero. That moves nothing
    /// inside it, and nothing at all but for rounding: the equations of its nodes add up to the same.
    pub fn level(&self, x: &mut [f64]) {
        for island in &self.islands {
            let (mut current, mut conductance) = (0.0, 0.0);
            for &(a, b, g) in &island.ties {
                current += g * (x[a as usize] - x[b as usize]);
                conductance += g;
            }
            let lift = current / conductance;
            island.nodes.iter().for_each(|&u| x[u as usize] -= lift);
        }
    }
    /// Whatever goes on inside an island, its charges `q` add up to as much as those that it was `given`, as
    /// only resistors tie it to the rest. Where some of its nodes got back what they were given and others
    /// did not, one end of a capacitor has a charge that is missing at the other. The equation that says
    /// how high the island lies has no place for that, and no point would pass. So the one of the others
    /// that has moved farthest makes up for it.
    pub fn even_out(&self, q: &mut [f64], given: &[f64], got_back: impl Fn(Unknown) -> bool) {
        for island in &self.islands {
            let moved = |q: &[f64], u: Unknown| q[u as usize] - given[u as usize];
            let others = island.nodes.iter().copied().filter(|&u| !got_back(u));
            let farthest = others.max_by(|&a, &b| moved(q, a).abs().total_cmp(&moved(q, b).abs()));
            if let Some(u) = farthest {
                q[u as usize] -= island.nodes.iter().fold(0.0, |sum, &u| sum + moved(q, u));
            }
        }
    }
    /// What flows into each island at `x`: through its ties, and from what holds each unknown by the
    /// conductance `hold` where it was at `from`.
    pub fn lifts(&self, x: &[f64], hold: impl Fn(Unknown) -> f64, from: &[f64]) -> Vec<f64> {
        let flows = |island: &Island| {
            let ties = island.ties.iter().fold(0.0, |i, &(a, b, g)| i - g * (x[a as usize] - x[b as usize]));
            island.nodes.iter().fold(ties, |i, &u| i - hold(u) * (x[u as usize] - from[u as usize]))
        };
        self.islands.iter().map(flows).collect()
    }
    /// The nodes of the island whose level this one stands for, itself among them. None if it stands
    /// for none.
    pub fn stood_for(&self, u: Unknown) -> &[Unknown] {
        self.islands.iter().find(|island| island.root == u).map_or(&[], |island| &island.nodes)
    }
    pub fn is_empty(&self) -> bool {
        self.links.is_empty()
    }
    /// Whether the capacitance of this element is in the links, and so not in the matrix.
    pub fn holds(&self, element: u32) -> bool {
        self.elements.binary_search(&element).is_ok()
    }
}

/// Those that hold one of the links, each with all that hangs on ground by the same resistor. So it is
/// a whole secondary side that is one island, not each of its parts between two resistors.
fn islands(sys: &System, links: &[(Unknown, Unknown, f64)]) -> Vec<Island> {
    let node = |u: Unknown| u != 0 && sys.kind(u) == UnknownKind::Voltage;
    let mut parts = Parts((0..sys.len() as Unknown).collect());
    let mut resistors = Vec::new();
    for of in sys.stamps.chunk_by(|a, b| a.element == b.element) {
        if let Some(r) = resistor(of, node) {
            resistors.push(r);
            continue;
        }
        // An equation must not change when nodes are lifted, so those it reads belong together. What
        // leaves one node has to arrive at others, so those that an unknown drives do as well. Where a
        // sum is left over, ground is one of them.
        let by_row = |s: &Stamp| (s.row, s.col);
        let by_col = |s: &Stamp| (s.col, s.row);
        for at in [by_row as fn(&Stamp) -> (Unknown, Unknown), by_col] {
            for s in of {
                let same = || of.iter().filter(|t| at(t).0 == at(s).0 && node(at(t).1));
                let mut nodes: Vec<Unknown> = same().map(|t| at(t).1).collect();
                if same().fold(0.0, |sum, t| sum + t.g) != 0.0 || same().fold(0.0, |sum, t| sum + t.c) != 0.0 {
                    nodes.push(0);
                }
                parts.unite(&nodes);
            }
        }
    }
    for s in &sys.sources {
        let mut nodes: Vec<Unknown> = s.rows.iter().map(|r| r.0).filter(|&u| node(u)).collect();
        if s.rows.iter().filter(|r| node(r.0)).fold(0.0, |sum, r| sum + r.1) != 0.0 {
            nodes.push(0);
        }
        parts.unite(&nodes);
    }
    for batch in &sys.batches {
        let topology = batch.topology();
        // What controls a switch only tells which state it is in, and no current follows it. So a switch
        // that is driven from ground does not tie to ground what it switches. A source without any
        // derivative, such as one that follows the time, carries current all the same.
        let counts = |k: usize| topology.jacobian.is_empty() || topology.jacobian.iter().any(|&(r, c)| k == r as usize || k == c as usize);
        for of in topology.index.chunks(topology.n_local) {
            let nodes: Vec<Unknown> = of.iter().enumerate().filter(|&(k, &u)| counts(k) && (u == 0 || node(u))).map(|(_, &u)| u).collect();
            parts.unite(&nodes);
        }
    }
    // The best conductors first, until one leads to ground.
    resistors.sort_by(|a, b| b.2.total_cmp(&a.2).then((a.0, a.1).cmp(&(b.0, b.1))));
    let mut found = Vec::new();
    for &(a, b, _) in &resistors {
        let (one, other, ground) = (parts.of(a), parts.of(b), parts.of(0));
        let root = if one == ground { other } else { one };
        if one != other && (one == ground || other == ground) && links.iter().any(|l| parts.of(l.0) == root) {
            let inside = |u: Unknown| parts.of(u) == root;
            let ties = resistors.iter().filter(|r| inside(r.0) != inside(r.1));
            let ties: Vec<_> = ties.map(|&(a, b, g)| if inside(a) { (a, b, g) } else { (b, a, g) }).collect();
            // Something that gives current is left to the equations.
            if ties.iter().all(|t| t.2 > 0.0) {
                let nodes: Vec<Unknown> = (1..sys.len() as Unknown).filter(|&u| node(u) && inside(u)).collect();
                // Its largest capacitor hangs on one that lies still while others go to 1e10 V in a jump.
                let link = links.iter().find(|l| inside(l.1)).expect("every island has one");
                let above = |u: &Unknown| links.iter().find(|l| l.0 == *u).map(|l| l.1);
                let root = std::iter::successors(Some(link.1), above).last().expect("at least itself");
                found.push(Island { nodes, root, ties });
            }
        }
        parts.unite(&[a, b]);
    }
    found
}

/// The two ends and the conductance of an element that is a resistor and nothing else.
fn resistor(of: &[Stamp], node: impl Fn(Unknown) -> bool) -> Option<(Unknown, Unknown, f64)> {
    if of.iter().any(|s| s.c != 0.0 || !node(s.row) || !node(s.col)) {
        return None;
    }
    let at = |row, col| of.iter().filter(|s| s.row == row && s.col == col).fold(0.0, |sum, s| sum + s.g);
    match of {
        [s] if s.row == s.col => Some((s.row, 0, s.g)),
        [_, _, _, _] => {
            let s = of.iter().find(|s| s.row != s.col)?;
            let (a, b, g) = (s.row, s.col, -s.g);
            (at(a, a) == g && at(b, b) == g && at(b, a) == -g).then_some((a, b, g))
        }
        _ => None,
    }
}

/// Which nodes belong together: each points to another of its part, the last one to itself.
struct Parts(Vec<Unknown>);

impl Parts {
    fn of(&self, mut u: Unknown) -> Unknown {
        while self.0[u as usize] != u {
            u = self.0[u as usize];
        }
        u
    }
    fn unite(&mut self, nodes: &[Unknown]) {
        for pair in nodes.windows(2) {
            let (a, b) = (self.of(pair[0]), self.of(pair[1]));
            self.0[a.max(b) as usize] = a.min(b);
        }
    }
}

/// The matrix for the other unknowns, made from the one for the voltages.
///
/// An island asks for the same once more. Its smaller capacitors and its diodes conduct 1e7 S between
/// its nodes in a step of 1e-17 s, and a gigohm that ties it to the rest would drown in their rounding.
/// So one node of it stands for how high it lies, and the voltages of the others are counted from
/// there. The equation of that node is the sum over the island. What flows inside has no part in it, so
/// only the ties are put there, and what holds the nodes while a jump is followed.
pub(crate) struct Joined {
    pub pattern: Pattern,
    /// Of each entry, those of the other matrix that it is the sum of.
    from: Gather,
    /// Where the capacitors are.
    own: Vec<(usize, f64)>,
    /// What the ties of the islands add in the rows and columns that stand for these.
    tied: Vec<(usize, f64)>,
    /// Where a node that is held adds that there.
    held: Vec<(usize, u32)>,
    /// The replaced unknown and the one that it is counted from, which is replaced earlier, if at all.
    above: Vec<(usize, usize)>,
    /// That one again, by the place of the replaced one.
    other: Vec<Option<usize>>,
    /// What stands for the islands.
    roots: Vec<usize>,
}

impl Joined {
    /// `plain` is the pattern of the matrix without the capacitors, `place` where the row and the
    /// column of an unknown are, if it has any. Whether nodes are going to be `held`: see
    /// [`Joined::matrix`].
    pub fn new(plain: &Pattern, links: &Links, place: impl Fn(Unknown) -> Option<usize>, held: bool) -> Joined {
        let n = plain.n();
        let node = |u: Unknown| place(u).expect("neither a capacitor nor a resistor reaches inside a device");
        let mut above: Vec<Option<usize>> = vec![None; n];
        let own_places: Vec<(usize, usize)> = links.links.iter().map(|l| (node(l.0), node(l.1))).collect();
        own_places.iter().for_each(|&(a, b)| above[a] = Some(b));
        let (mut roots, mut counted) = (Vec::new(), Vec::new());
        for island in &links.islands {
            let root = node(island.root);
            roots.push(root);
            for top in island.nodes.iter().filter_map(|&u| place(u)) {
                if top != root && above[top].is_none() {
                    above[top] = Some(root);
                    counted.push((top, root));
                }
            }
        }
        let mut is_root = vec![false; n];
        roots.iter().for_each(|&r| is_root[r] = true);
        let chain = |u: usize| std::iter::successors(Some(u), |&u| above[u]);
        let (mut entries, mut sources) = (Vec::new(), Vec::new());
        for col in 0..n {
            for k in plain.col(col) {
                for r in chain(plain.row_idx()[k] as usize).filter(|&r| !is_root[r]) {
                    for c in chain(col).filter(|&c| !is_root[c]) {
                        entries.push((r as u32, c as u32));
                        sources.push(k as u32);
                    }
                }
            }
        }
        let summed = entries.len();
        // Each tie once, though it may lead from one island to another.
        let mut tied = Vec::new();
        for (k, island) in links.islands.iter().enumerate() {
            let before = &links.islands[..k];
            for &(a, b, g) in island.ties.iter().filter(|t| !before.iter().any(|i| i.nodes.contains(&t.1))) {
                let ends = [(Some(a), 1.0), (Some(b).filter(|&b| b != 0), -1.0)];
                let ends: Vec<(usize, f64)> = ends.iter().flat_map(|&(u, sign)| u.into_iter().flat_map(move |u| chain(node(u)).map(move |p| (p, sign)))).collect();
                for &(r, one) in &ends {
                    for &(c, other) in ends.iter().filter(|c| is_root[r] || is_root[c.0]) {
                        entries.push((r as u32, c as u32));
                        tied.push(one * other * g);
                    }
                }
            }
        }
        let ties_end = entries.len();
        // A capacitor that closes a ring sees the difference of two chains. What both have in common is
        // left out before anything is added up.
        let mut closing = Vec::new();
        for &(a, b, c) in &links.rings {
            let (a, b): (Vec<usize>, Vec<usize>) = (chain(node(a)).collect(), chain(node(b)).collect());
            let one = a.iter().filter(|p| !b.contains(p)).map(|&p| (p, 1.0));
            let ends: Vec<(usize, f64)> = one.chain(b.iter().filter(|p| !a.contains(p)).map(|&p| (p, -1.0))).collect();
            for &(r, one) in &ends {
                for &(col, other) in &ends {
                    entries.push((r as u32, col as u32));
                    closing.push(one * other * c);
                }
            }
        }
        let closing_end = entries.len();
        let mut holding = Vec::new();
        for u in (0..n).filter(|_| held) {
            for r in chain(u) {
                for c in chain(u).filter(|&c| is_root[r] || is_root[c]) {
                    entries.push((r as u32, c as u32));
                    holding.push(u as u32);
                }
            }
        }
        let (pattern, slot) = Pattern::from_entries(n, &entries);
        let pairs: Vec<(u32, u32)> = slot[..summed].iter().copied().zip(sources).collect();
        let from = Gather::new(pattern.nnz(), &pairs);
        let diagonal = |u: usize| pattern.col(u).find(|&k| pattern.row_idx()[k] as usize == u).expect("nodes have one");
        let place_of = |slots: &[u32]| slots.iter().map(|&k| k as usize).collect::<Vec<_>>();
        let mut own: Vec<(usize, f64)> = own_places.iter().zip(&links.links).map(|(p, l)| (diagonal(p.0), l.2)).collect();
        own.extend(place_of(&slot[ties_end..closing_end]).into_iter().zip(closing));
        Joined {
            from,
            own,
            tied: place_of(&slot[summed..ties_end]).into_iter().zip(tied).collect(),
            held: place_of(&slot[closing_end..]).into_iter().zip(holding).collect(),
            above: counted.into_iter().chain(own_places).collect(),
            other: above,
            roots,
            pattern,
        }
    }
    /// Form the matrix from `plain`, for steps in which charges count `alpha` times. `held` is what holds
    /// each unknown, which is in `plain` as well, if anything does.
    pub fn matrix(&self, plain: &[f64], alpha: f64, held: Option<&[f64]>, a: &mut [f64]) {
        let sums = self.from.with(plain);
        for (k, a) in a.iter_mut().enumerate() {
            *a = sums.onto(k, 0.0);
        }
        self.own.iter().for_each(|&(k, c)| a[k] += alpha * c);
        self.tied.iter().for_each(|&(k, g)| a[k] += g);
        if let Some(held) = held {
            self.held.iter().for_each(|&(k, u)| a[k] += held[u as usize]);
        }
    }
    /// Conductances and capacitances each by itself, for any other factor than a real one.
    pub fn both(&self, plain: (&[f64], &[f64]), g: &mut [f64], c: &mut [f64]) {
        for (out, plain) in [(&mut *g, plain.0), (&mut *c, plain.1)] {
            for (k, out) in out.iter_mut().enumerate() {
                *out = self.from.of(k).iter().fold(0.0, |s, &e| s + plain[e as usize]);
            }
        }
        self.tied.iter().for_each(|&(k, tie)| g[k] += tie);
        self.own.iter().for_each(|&(k, own)| c[k] += own);
    }
    /// What the voltage of this column is counted from.
    pub fn above(&self, col: usize) -> Option<usize> {
        self.other[col]
    }
    /// The right-hand side that goes with it. That of an island is `lift`, in their order: what its
    /// nodes get together. Without it they get nothing, as they do wherever only charge moves.
    pub fn right(&self, b: &mut [f64], lift: Option<&[f64]>) {
        self.above.iter().rev().for_each(|&(of, to)| b[to] += b[of]);
        for (k, &r) in self.roots.iter().enumerate() {
            b[r] = lift.map_or(0.0, |lift| lift[k]);
        }
    }
    /// The voltages from its solution.
    pub fn back<T: Copy + std::ops::AddAssign>(&self, x: &mut [T]) {
        self.above.iter().for_each(|&(of, to)| {
            let to = x[to];
            x[of] += to;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sumac_circuit::{Circuit, Device, Kind, Source, GROUND};
    use sumac_device::lower;

    /// Nodes 1 to 4: 1 uF from 1 to 2, a resistor of 1 ohm from 2 to 3 and one of `tie` from 3 to ground.
    /// The capacitor from 4 to ground and `more` belong to the rest.
    fn system(tie: f64, more: impl IntoIterator<Item = (Kind, u32, u32, f64)>) -> System {
        let mut c = Circuit::new("");
        (1..=4).for_each(|k| assert_eq!(c.node(&k.to_string()), k));
        let parts = [(Kind::Capacitor, 1, 2, 1e-6), (Kind::Resistor, 2, 3, 1.0), (Kind::Resistor, 3, GROUND, tie), (Kind::Capacitor, 4, GROUND, 1e-6)];
        for (k, (kind, a, b, value)) in parts.into_iter().chain(more).enumerate() {
            let device = match kind {
                Kind::ISource => Device::new(format!("i{k}"), kind, &[a, b]).with_source(Source::dc(value)),
                Kind::Capacitor => Device::new(format!("c{k}"), kind, &[a, b]).with("c", value),
                _ => Device::new(format!("r{k}"), kind, &[a, b]).with("r", value),
            };
            c.add(device).unwrap();
        }
        lower(&c, &sumac_models::builders()).unwrap()
    }

    #[test]
    fn an_island_lies_where_its_resistors_carry_nothing() {
        let links = Links::new(&system(1e6, None), 1e-9, 1e5);
        assert_eq!(links.links.len(), 1, "a capacitor to ground is none");
        let mut x = [0.0, 13.0, 1.0, 1.0, 7.0];
        links.level(&mut x);
        assert_eq!(x, [0.0, 12.0, 0.0, 0.0, 7.0]);
    }

    #[test]
    fn an_island_holds_what_it_was_given() {
        let links = Links::new(&system(1e6, None), 1e-9, 1e5);
        let given = [0.0, 1.0, 2.0, 3.0, 4.0];
        // Nodes 1 to 3 are the island. The first two got back what they were given, and the third did not.
        let mut q = [0.0, 1.0, 2.0, 3.5, 5.0];
        links.even_out(&mut q, &given, |u| u < 3);
        assert_eq!(q, [0.0, 1.0, 2.0, 3.0, 5.0]);
        // Of several others it is the one that has moved farthest.
        let mut q = [0.0, 1.0, 1.75, 3.5, 5.0];
        links.even_out(&mut q, &given, |u| u == 1);
        assert_eq!(q, [0.0, 1.0, 1.75, 3.25, 5.0]);
    }

    #[test]
    fn what_flows_inside_an_island_has_no_part_in_its_level() {
        // Nodes 1 to 3 are the island of 1e6 ohm. Beside its large capacitor the matrix has 1e10 S from 1 to
        // 3, which rounds in another way in every sum, and the resistor of 1 ohm.
        let links = Links::new(&system(1e6, None), 1e-9, 1e5);
        let (g, tie, inside) = (1.0, 1e-6, 1e10 / 3.0);
        let entries = [(0, 0), (1, 1), (2, 2), (3, 3), (0, 2), (2, 0), (1, 2), (2, 1)];
        let (plain, slot) = Pattern::from_entries(4, &entries);
        let mut values = vec![0.0; plain.nnz()];
        for (k, v) in slot.iter().zip([inside, g, inside + g + tie, 1.0, -inside, -inside, -g, -g]) {
            values[*k as usize] = v;
        }
        let joined = Joined::new(&plain, &links, |u| Some(u as usize - 1), true);
        let mut a = vec![0.0; joined.pattern.nnz()];
        let mut sum = |held: [f64; 4]| {
            joined.matrix(&values, 1e13, Some(&held), &mut a);
            let root = joined.roots[0];
            let at = joined.pattern.col(root).find(|&k| joined.pattern.row_idx()[k] as usize == root).unwrap();
            a[at]
        };
        assert_eq!(sum([0.0; 4]), tie);
        assert_eq!(sum([0.5, 0.25, 0.0, 8.0]), tie + 0.75, "and what holds its nodes");
    }

    #[test]
    fn a_ring_of_capacitors_leaves_nothing_at_the_sum_of_its_nodes() {
        let ring = [(Kind::Capacitor, 2, 3, 0.3), (Kind::Capacitor, 3, 1, 0.7)];
        let links = Links::all(&system(1e6, ring), 1e-9);
        assert_eq!((links.links.len(), links.rings.len()), (2, 1));
        let plain = Pattern::from_entries(4, &[(0, 0), (1, 1), (2, 2), (3, 3)]).0;
        let joined = Joined::new(&plain, &links, |u| Some(u as usize - 1), false);
        let (mut g, mut c) = (vec![0.0; joined.pattern.nnz()], vec![0.0; joined.pattern.nnz()]);
        // A picofarad at each node to ground is all that the three together hold against it.
        joined.both((&[0.0; 4], &[1e-12; 4]), &mut g, &mut c);
        let root = (0..3).find(|&k| joined.above(k).is_none()).unwrap();
        for col in 0..3 {
            for k in joined.pattern.col(col).filter(|&k| joined.pattern.row_idx()[k] as usize == root) {
                assert!(c[k] <= 3.1e-12, "{} at {col}", c[k]);
            }
        }
        let all: f64 = c.iter().sum();
        assert!(all > 1.0, "but they are there: {all}");
    }

    #[test]
    fn what_stands_firmly_or_is_tied_by_more_is_left_alone() {
        let firmly = Some((Kind::Resistor, 2, GROUND, 1.0));
        assert!(Links::new(&system(1e6, firmly), 1e-9, 1e5).is_empty(), "1 S is more than 0.1 S");
        assert!(Links::new(&system(1e6, None), 1e-5, 1e5).is_empty(), "too small");
        // A capacitor to ground carries current, too.
        let links = Links::new(&system(1e6, Some((Kind::Capacitor, 1, GROUND, 1e-12))), 1e-9, 1e5);
        assert!(!links.is_empty() && links.islands.is_empty());
        // So does a source, unless both its ends are inside.
        let source = |a, b| Links::new(&system(1e6, Some((Kind::ISource, a, b, 1e-6))), 1e-9, 1e5).islands.len();
        assert_eq!((source(GROUND, 1), source(2, 1)), (0, 1));
    }
}
