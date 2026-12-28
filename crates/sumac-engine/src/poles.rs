/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Poles and zeros of the way from an input to an output: what `.pz` asks for.
//!
//! A pole is an `s` at which `G + s C`, the equations with the input in place, is singular. A zero is
//! one at which these equations are singular with one more unknown, the input, and one more equation,
//! that the output does not move. Both come from dense matrices first, see [`pencil`], and then each
//! is looked for once more in the sparse ones, as the question what grows does it: see [`crate::rest`].

mod determined;
mod pencil;

use crate::ac::SmallSignal;
use crate::rest::Around;
use crate::steady::Purpose;
use crate::{Cancel, Error, Simulator};
use sumac_circuit::{Kind, NodeId};
use sumac_num::{real, C64};
use sumac_sparse::Pattern;
use determined::Unknown;
use pencil::{natural_frequencies, Dense, Trouble};

/// Dense matrices of this size are the largest: poles and zeros take 40 seconds, and the time grows
/// with the third power.
const MOST: usize = 1500;
/// Natural frequencies closer to each other than this part of their size are taken as they come from
/// the dense matrix. A search beside one of them could end at the other, and several in one place
/// have no direction of their own.
const CROWDED: f64 = 1e-4;
/// Any other is looked for within this part of the distance to the next one, or of this part of its
/// size if there is none so near.
const APART: f64 = 0.4;
const FAR: f64 = 0.25;
/// What is found solves the equations to this part of their terms. Rounding alone leaves 1e-8 in some
/// circuits, and a frequency that is wrong by a millionth is far better than none.
const CONFIRMED: f64 = 1e-6;
/// Equations that a solution without a drive satisfies so well at any frequency are singular.
const SINGULAR: f64 = 1e-10;
/// Up to this frequency in rad/s a charge that adds less than `UNFELT` of the conductances beside it may be
/// left out of the dense matrices. In 1e-20 s light goes 3e-12 m, a tenth of an atom, so no circuit has
/// anything as fast. But the quasi-saturation charge of a bipolar transistor in normal operation, which
/// falls exponentially, can come out as 1e-87 F: a frequency of 1e88 rad/s, beside which
/// nothing else keeps a digit. With VBIC transistors that was the rule and not the exception.
const FASTEST: f64 = 1e20;
const UNFELT: f64 = 1e-8;
/// The same for a conductance: it is left out if it is less than this part of the largest ones in its row and
/// in its column. Such a transistor has 1e-77 S beside 1e-2 S, and between two such numbers no scale
/// serves both. The smallest that a person writes, 1e-15 S beside a short of 1e6 S, is far above it.
const UNSEEN: f64 = 1e-30;
/// The determinant is compared at two places, by this factor below the slowest and above the fastest
/// and in this direction, where natural frequencies are rare. It has to agree to this part.
const BEYOND: f64 = 10.0;
const ASIDE: (f64, f64) = (0.6, 0.8);
const COMPLETE: f64 = 1e-3;
/// No frequency is listed that may be off by more than this part of its size. Rounding leaves 1e-8 of a
/// pair in one place, 1e-5 of three and a few 1e-4 of four, as it is the `m`-th root of rounding for `m`.
/// The manual states this number.
const DETERMINED: f64 = 1e-3;
/// Those that differ in size by less than this are of one size, and the real part orders them.
const EQUAL: f64 = 1e-9;

/// What [`Simulator::poles_and_zeros`] is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoleZero {
    pub input: (NodeId, NodeId),
    pub output: (NodeId, NodeId),
    /// The input is a voltage source between its nodes, not a current into the first.
    pub volts: bool,
}

/// Whether no natural frequency is missing among those `found`, and none is too many. The
/// determinant is the product of the distances to all of them, times a constant, so from one of
/// the `ends` to the other both have to grow alike.
fn is_complete(place: &mut Around, ends: [C64; 2], found: &[C64]) -> bool {
    let grown = |s: C64| found.iter().map(|p| real::ln((s - *p).abs())).sum::<f64>();
    let [a, b] = ends.map(|s| place.size(s));
    a.zip(b).is_some_and(|(a, b)| (b - a - grown(ends[1]) + grown(ends[0])).abs() < COMPLETE)
}

/// A number for a message.
fn short(x: f64) -> String {
    if x == 0.0 { "0".into() } else { format!("{x:.3e}") }
}

/// What is said instead of a list.
fn undetermined(what: &str, unknown: &Unknown) -> String {
    let Unknown { around, together, by } = unknown;
    let percent = if *by < 1.0 { format!("{:.2} %", 100.0 * by) } else { "100 % and more".into() };
    let how_many = if *together == 1 { "one lies there, and it".into() } else { format!("{together} lie there together, any of them") };
    format!(
        "'.pz': rounding hides where the {what} near ({}, {}) rad/s are: {how_many} may be off by {percent}, \
         and more than {} % is not listed. It is the circuit that does this, as a rule with five or more equal or nearly equal stages \
         one behind the other, each isolated from the next. Fewer stages at a time are listed",
        short(around.re), short(around.im), 100.0 * DETERMINED
    )
}

/// The equations as a list of entries `(row, column, g, c)`, unknowns counted from zero.
struct Equations {
    n: usize,
    entries: Vec<(u32, u32, f64, f64)>,
}

impl Equations {
    /// An entry that couples an unknown with ground is none.
    fn add(&mut self, row: Option<u32>, col: Option<u32>, g: f64) {
        if let (Some(row), Some(col)) = (row, col) {
            self.entries.push((row, col, g, 0.0));
        }
    }
    /// As sparse matrices on one pattern.
    fn sparse(&self) -> (Pattern, Vec<f64>, Vec<f64>) {
        let places: Vec<(u32, u32)> = self.entries.iter().map(|e| (e.0, e.1)).collect();
        let (pattern, at) = Pattern::from_entries(self.n, &places);
        let (mut g, mut c) = (vec![0.0; pattern.nnz()], vec![0.0; pattern.nnz()]);
        for (&k, e) in at.iter().zip(&self.entries) {
            g[k as usize] += e.2;
            c[k as usize] += e.3;
        }
        (pattern, g, c)
    }

    /// `g` and `c` without the entries that nothing could feel up to [`FASTEST`], beside the largest
    /// entries of `g` in the same row and in the same column.
    fn felt(&self, pattern: &Pattern, g: &[f64], c: &[f64]) -> [Vec<f64>; 2] {
        let (mut rows, mut columns) = (vec![0.0f64; self.n], vec![0.0f64; self.n]);
        let places = || (0..self.n).flat_map(|col| pattern.col(col).map(move |k| (pattern.row_idx()[k] as usize, col, k)));
        for (row, col, k) in places() {
            rows[row] = rows[row].max(g[k].abs());
            columns[col] = columns[col].max(g[k].abs());
        }
        let mut felt = [g.to_vec(), c.to_vec()];
        for (row, col, k) in places() {
            let beside = rows[row].min(columns[col]);
            if g[k].abs() < UNSEEN * beside {
                felt[0][k] = 0.0;
            }
            if FASTEST * c[k].abs() < UNFELT * beside {
                felt[1][k] = 0.0;
            }
        }
        felt
    }

    /// Every finite `s` at which the equations are singular, in the order in which they are listed.
    /// `what` they are called in a message.
    fn singular(&self, what: &str, cancel: &Cancel) -> Result<Result<Vec<C64>, Trouble>, Error> {
        let (pattern, g, c) = self.sparse();
        let dense = |of: &[f64]| {
            let mut a = Dense::zero(self.n);
            for col in 0..self.n {
                pattern.col(col).for_each(|k| a.set(pattern.row_idx()[k] as usize, col, of[k]));
            }
            a
        };
        let [felt_g, felt_c] = self.felt(&pattern, &g, &c);
        let (near, doubtful) = match natural_frequencies(dense(&felt_g), dense(&felt_c)) {
            Ok(near) => near,
            Err(trouble) => return Ok(Err(trouble)),
        };
        // With every entry: what was left out is no longer left out when a frequency is confirmed.
        let mut place = Around::new(&pattern, &g, &c);
        // Away from all of them, on both sides.
        let sizes = near.iter().map(|s| s.abs()).filter(|s| *s > 0.0);
        let ends = [sizes.clone().fold(f64::INFINITY, f64::min) / BEYOND, sizes.fold(0.0, f64::max) * BEYOND];
        let ends = if ends[1] > 0.0 { ends } else { [1.0, BEYOND] };
        let ends = ends.map(|r| C64::new(ASIDE.0 * r, ASIDE.1 * r));
        if doubtful && ends.iter().all(|s| place.confirm(*s, 0.0, SINGULAR).is_some()) {
            return Ok(Err(Trouble::Singular));
        }
        let mut found = Vec::with_capacity(near.len());
        for (k, &s) in near.iter().enumerate() {
            cancel.check()?;
            // One of a pair stands for both. What does not move at all is known exactly.
            if s == C64::ZERO {
                found.push(s);
            }
            if s == C64::ZERO || s.im < 0.0 {
                continue;
            }
            // How far away the next one is. Within less than half of that two searches cannot end at the
            // same place, so all that are found are different ones, and none is missing.
            let next = near.iter().enumerate().filter(|o| o.0 != k).map(|(_, o)| (*o - s).abs()).fold(FAR * s.abs(), f64::min);
            let reach = if next < CROWDED * s.abs() { 0.0 } else { APART * next };
            let Some(s) = place.confirm(s, reach, CONFIRMED) else {
                return Err(Error::Request(format!("'.pz': the natural frequency near ({}, {}) rad/s could not be confirmed", short(s.re), short(s.im))));
            };
            found.push(s);
            if s.im != 0.0 {
                found.push(s.conj());
            }
        }
        if !is_complete(&mut place, ends, &found) {
            return Err(Error::Request("'.pz': rounding hides some of the natural frequencies".into()));
        }
        if let Some(unknown) = determined::worst(&mut place, &found, ends[1], DETERMINED, cancel)? {
            return Err(Error::Request(undetermined(what, &unknown)));
        }
        found.sort_by(|a, b| a.abs().total_cmp(&b.abs()));
        let mut rest = &mut found[..];
        while let Some(first) = rest.first() {
            let size = first.abs();
            let same = rest.iter().take_while(|s| s.abs() <= size * (1.0 + EQUAL)).count();
            let (one, others) = rest.split_at_mut(same);
            one.sort_by(|a, b| a.re.total_cmp(&b.re).then(b.im.total_cmp(&a.im)));
            rest = others;
        }
        Ok(Ok(found))
    }
}

impl Simulator {
    /// The poles, if they are wanted, and the zeros, if they are: in rad/s, the slowest first and a
    /// conjugate pair side by side. They are those of the small-signal equations at the operating
    /// point, which [`Simulator::ac`] solves.
    pub fn poles_and_zeros(&mut self, of: PoleZero, poles: bool, zeros: bool) -> Result<(Vec<C64>, Vec<C64>), Error> {
        let found = self.look_for_both(of, poles, zeros)?;
        for (name, wanted, places) in [("poles", poles, &found.0), ("zeros", zeros, &found.1)] {
            if wanted && places.is_empty() {
                self.core.notes.push(format!("pz: there are no {name}"));
            }
        }
        Ok(found)
    }

    fn look_for_both(&mut self, of: PoleZero, poles: bool, zeros: bool) -> Result<(Vec<C64>, Vec<C64>), Error> {
        let n = self.core.eq.len() - 1;
        if n > MOST {
            return Err(Error::Request(format!("'.pz': the circuit has {n} unknowns, and poles and zeros are found for up to {MOST}")));
        }
        self.solve_dc(Purpose::SmallSignals)?;
        self.look_at_the_operating_point(true)?;
        let mut drive = vec![0.0; n + 1];
        self.core.drive.dc(&mut drive);
        let s = SmallSignal::new(&mut self.core, &self.x, &drive, self.dc.laws.as_ref());
        let (pattern, (g, c)) = (&self.core.eq.pattern, s.slopes());
        let mut eq = Equations { n, entries: Vec::with_capacity(pattern.nnz() + 6) };
        for col in 0..n {
            eq.entries.extend(pattern.col(col).map(|k| (pattern.row_idx()[k], col as u32, g[k], c[k])));
        }
        let place = |node: NodeId| node.checked_sub(1);
        let (a, b) = (place(of.input.0), place(of.input.1));
        // What one unit of the input adds to the equations.
        let input = if of.volts {
            // A source that is there already is the input. Otherwise there is one more.
            let ends = [of.input.0, of.input.1];
            let there = |d: &sumac_circuit::Device| d.kind == Kind::VSource && (d.nodes[..] == ends || d.nodes[..] == [ends[1], ends[0]]);
            let source = self.circuit.devices.iter().position(there).and_then(|d| self.branch(d as u32));
            let row = source.map_or(n as u32, |i| i - 1);
            if source.is_none() {
                eq.n += 1;
                for (node, sign) in [(a, 1.0), (b, -1.0)] {
                    eq.add(node, Some(row), sign);
                    eq.add(Some(row), node, sign);
                }
            }
            [(Some(row), 1.0), (None, 0.0)]
        } else {
            [(a, 1.0), (b, -1.0)]
        };
        let none = |eq: &Simulator, trouble: Trouble| match trouble {
            Trouble::Singular => Error::Request(format!(
                "'.pz': the circuit has no unique solution at any frequency with the input as a {} source",
                if of.volts { "voltage" } else { "current" }
            )),
            Trouble::Endless => Error::Request(format!("'.pz': the eigenvalues of {} unknowns could not be found", eq.core.eq.len() - 1)),
        };
        self.core.cancel.check()?;
        let found = if poles { eq.singular("poles", &self.core.cancel)?.map_err(|t| none(self, t))? } else { Vec::new() };
        self.core.cancel.check()?;
        if !zeros {
            return Ok((found, Vec::new()));
        }
        let more = Some(eq.n as u32);
        let mut all = Equations { n: eq.n + 1, entries: eq.entries.clone() };
        input.iter().for_each(|&(row, sign)| all.add(row, more, sign));
        [(place(of.output.0), 1.0), (place(of.output.1), -1.0)].iter().for_each(|&(col, sign)| all.add(more, col, sign));
        match all.singular("zeros", &self.core.cancel)? {
            Ok(zeros) => Ok((found, zeros)),
            // Unless the circuit itself is to blame.
            Err(Trouble::Singular) if poles || !matches!(eq.singular("poles", &self.core.cancel)?, Err(Trouble::Singular)) => {
                let name = |node: NodeId| self.circuit.node_name(node);
                let what = if of.output.1 == 0 { name(of.output.0).to_string() } else { format!("{},{}", name(of.output.0), name(of.output.1)) };
                Err(Error::Request(format!("'.pz': v({what}) does not depend on the input")))
            }
            Err(trouble) => Err(none(self, trouble)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two RC stages, 5e7 and 2e12 rad/s, between them a node that nothing but 1e-87 F holds, and 1e-91 F
    /// across it: as a VBIC transistor has them. Without a bound on what is felt there was no answer.
    #[test]
    fn a_charge_that_nothing_could_feel_hides_no_frequency() {
        let (g, tiny) = (1e-2, 1e-91);
        let entries = vec![
            (0, 0, 5e-4, 1e-11), (0, 1, 1e-77, 0.0), (1, 0, g, -tiny), (1, 1, 10.0, 1e-87), (1, 2, 0.0, -tiny),
            (2, 0, 0.0, -tiny), (2, 1, -1e-3, 0.0), (2, 2, g, 5e-15 + tiny),
        ];
        let found = Equations { n: 3, entries }.singular("poles", &Cancel::new()).unwrap().unwrap();
        assert!(found.len() == 2, "{found:?}");
        for (found, wanted) in found.iter().zip([-5e7, -2e12]) {
            assert!((*found - C64::new(wanted, 0.0)).abs() < 1e-9 * -wanted, "{found:?}");
        }
    }

    /// Three RC stages that do not see each other: the frequencies are known, and one of them left
    /// out, or listed twice, shows in the determinant, also if it is far from the others.
    #[test]
    fn a_missing_frequency_shows() {
        let slow = [1.0, 30.0, 1e9];
        let entries = slow.iter().zip(0..).map(|(&g, k)| (k, k, g, 1.0)).collect();
        let equations = Equations { n: 3, entries };
        let all: Vec<C64> = slow.iter().map(|g| C64::new(-g, 0.0)).collect();
        assert!(matches!(equations.singular("poles", &Cancel::new()), Ok(Ok(found)) if found.len() == 3));
        let (pattern, g, c) = equations.sparse();
        let mut place = Around::new(&pattern, &g, &c);
        let ends = [0.1, 1e10].map(|r| C64::new(ASIDE.0 * r, ASIDE.1 * r));
        assert!(is_complete(&mut place, ends, &all));
        for k in 0..3 {
            let mut fewer = all.clone();
            let one = fewer.remove(k);
            assert!(!is_complete(&mut place, ends, &fewer), "without {one:?}");
            assert!(!is_complete(&mut place, ends, &[&all[..], &[one]].concat()), "{one:?} twice");
        }
    }
}
