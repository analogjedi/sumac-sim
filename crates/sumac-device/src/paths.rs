/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Which terminals of a device exchange direct current and which exchange charge.
//!
//! These are facts of a model, not of one evaluation: they hold at every voltage. The
//! engine reads from them, before it has computed a number, which parts of a circuit no
//! direct current can reach.

use crate::batch::{DeviceBatch, EvalCx, EvalOut, Layout, Limiting};

/// What decides about the current between the members of a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// The voltages between the members, as in a resistor or a junction, and perhaps
    /// those to other local unknowns, as in a transistor. Only differences of voltages
    /// count: nothing changes if all of them rise together.
    Contact,
    /// A source: the local unknowns from 2 on give the current from local unknown 0 to 1.
    Current,
    /// A source: the local unknowns from 3 on give the voltage between 0 and 1. Local
    /// unknown 2 is the current from 0 to 1.
    Voltage,
    /// A source: the local unknowns from 2 on give the charge that 0 holds, and 1 its
    /// opposite.
    Charge,
}

/// The paths through each device of a batch. A number for each local unknown says which
/// group it belongs to; what flows in at one member of a group flows out at the others.
/// One that is alone in its group exchanges nothing with anybody.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    pub rule: Rule,
    pub current: Vec<u8>,
    pub charge: Vec<u8>,
}

impl Paths {
    /// The group of those that may have a connection to ground, or to anything. Beside others
    /// that are in groups, such an unknown is a level of its own, as the temperature of a
    /// transistor: where only differences count, it does not rise together with the voltages.
    pub const ANYWHERE: u8 = 0;
    /// Belongs to an unknown whose equation is not a balance of currents.
    pub const OWN: u8 = u8::MAX;

    /// Of a device that does not say anything about itself.
    pub fn unknown(n_local: usize) -> Paths {
        Paths { rule: Rule::Contact, current: vec![Paths::ANYWHERE; n_local], charge: vec![Paths::ANYWHERE; n_local] }
    }

    /// Groups made of the given pairs of local unknowns; everybody else is alone.
    pub fn joined(
        rule: Rule,
        n_local: usize,
        current: impl IntoIterator<Item = (usize, usize)>,
        charge: impl IntoIterator<Item = (usize, usize)>,
    ) -> Paths {
        Paths { rule, current: groups(n_local, current), charge: groups(n_local, charge) }
    }

    /// What flows in at this local unknown leaves to ground, and so does its charge.
    pub fn with_ground(mut self, local: usize) -> Paths {
        self.current[local] = Paths::ANYWHERE;
        self.charge[local] = Paths::ANYWHERE;
        self
    }

    /// The equation of this local unknown is one of the device's own.
    pub fn with_own(mut self, local: usize) -> Paths {
        self.current[local] = Paths::OWN;
        self.charge[local] = Paths::OWN;
        self
    }
}

fn groups(n_local: usize, pairs: impl IntoIterator<Item = (usize, usize)>) -> Vec<u8> {
    assert!(n_local < Paths::OWN as usize, "{n_local} local unknowns are too many to number their groups");
    let mut group: Vec<u8> = (1..=n_local as u8).collect();
    for (a, b) in pairs {
        let (old, new) = (group[a].max(group[b]), group[a].min(group[b]));
        group.iter_mut().filter(|g| **g == old).for_each(|g| *g = new);
    }
    group
}

/// Whether a batch behaves at `x` as its [`Paths`] say: for tests of device models.
pub fn check_paths(b: &dyn DeviceBatch, x: &[f64]) -> Result<(), String> {
    let (t, paths) = (b.topology(), b.paths());
    let (rl, jl) = (t.residual_layout(), t.jacobian_layout());
    let zeros = |l: Layout| vec![0.0; l.len(t.n_blocks())];
    let (mut f, mut q, mut j, mut jc) = (zeros(rl), zeros(rl), zeros(jl), zeros(jl));
    let (mut limit, memory) = (zeros(t.limit_layout()), zeros(t.memory_layout()));
    let mut new_memory = memory.clone();
    let place = vec![0.0; x.len()];
    let cx = EvalCx { x, from: &place, time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin: 1e-12 };
    let out = EvalOut {
        f: &mut f,
        q: &mut q,
        j: &mut j,
        jc: &mut jc,
        limit: &mut limit,
        memory: &memory,
        new_memory: &mut new_memory,
    };
    b.eval(&cx, 0..t.n_blocks(), out);
    if (paths.current.len(), paths.charge.len()) != (t.n_local, t.n_local) {
        return Err(format!("{paths:?} for {} local unknowns", t.n_local));
    }
    for i in 0..t.n_inst() {
        for (what, group, values, slopes) in [("current", &paths.current, &f, &j), ("charge", &paths.charge, &q, &jc)] {
            let value = |local: usize| values[rl.at(i, local)];
            let slope = |row: usize, col: usize| {
                let entry = t.jacobian.iter().position(|&(r, c)| (r as usize, c as usize) == (row, col));
                entry.map_or(0.0, |e| slopes[jl.at(i, e)])
            };
            // Zero, compared with the numbers it is the sum of. Those may themselves be
            // differences of larger ones, such as another of the instance's.
            let entries = (0..t.jacobian.len()).map(|e| slopes[jl.at(i, e)]);
            let largest = (0..t.n_local).map(value).chain(entries).fold(0.0, |m, v| f64::max(m, v.abs()));
            let nothing = |terms: &[f64]| {
                let (sum, size) = terms.iter().fold((0.0, 0.0), |(s, a), v| (s + v, a + f64::abs(*v)));
                f64::abs(sum) <= 1e-9 * size + 1e-14 * largest && (terms.len() > 1 || size == 0.0)
            };
            let wrong = |how: String| Err(format!("instance {i}: the {what} {how}"));
            for (local, &g) in group.iter().enumerate().filter(|(_, g)| ![Paths::ANYWHERE, Paths::OWN].contains(g)) {
                let members: Vec<usize> = (0..t.n_local).filter(|&k| group[k] == g).collect();
                let flows: Vec<f64> = members.iter().map(|&k| value(k)).collect();
                if !nothing(&flows) {
                    return wrong(format!("into {members:?} does not add up to zero: {flows:?}"));
                }
                for col in 0..t.n_local {
                    let column: Vec<f64> = members.iter().map(|&row| slope(row, col)).collect();
                    if !nothing(&column) {
                        return wrong(format!("into {members:?} changes with {col}: {column:?}"));
                    }
                }
                let voltages = (0..t.n_local).filter(|&k| ![Paths::OWN, Paths::ANYWHERE].contains(&group[k]));
                let row: Vec<f64> = voltages.map(|col| slope(local, col)).collect();
                if paths.rule == Rule::Contact && what == "current" && !nothing(&row) {
                    return wrong(format!("into {local} changes if all voltages rise together: {row:?}"));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_grow_together() {
        let p = Paths::joined(Rule::Contact, 6, [(4, 1), (2, 3), (3, 4)], []).with_own(5);
        assert_eq!(p.current, [1, 2, 2, 2, 2, Paths::OWN]);
        assert_eq!(p.charge, [1, 2, 3, 4, 5, Paths::OWN]);
        assert_eq!(Paths::unknown(2).current, [Paths::ANYWHERE; 2]);
    }
}
