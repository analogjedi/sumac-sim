/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The question whether a state can stand, put to a circuit.

use super::{ask, words, Answer, Factors, Linear, Mode, Question};
use crate::equations::{Equations, Hold, Mode as How, Values, Way};
use crate::joined::{Joined, Links};
use crate::pool::Pool;
use crate::solver::describe;
use crate::steady::Purpose;
use crate::{Error, Simulator};
use sumac_device::{Limiting, Unknown, UnknownKind};
use sumac_num::{math, C64};
use std::f64::consts::TAU;

/// Factorizations that a question may take. The most that any of 18,200 random networks took is
/// 249, and a crystal in the feedback path takes 120. A ladder of a hundred coils takes thousands.
const MOST: usize = 400;
/// The same for whoever wants to know at any price.
const MOST_ASKED: usize = 20_000;
/// A capacitor between two nodes is kept out of the sums from so many farads on. At the end of the
/// contour these would lose 2e-10 S, a fifth of what a gigohm conducts.
const LARGE: f64 = 1e-10;
/// So many nodes that swing are named.
const NAMES: usize = 3;
/// But none that swings by less than this part of the first.
const FAINT: f64 = 1e-6;

/// Whether a state can stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// No small deviation grows.
    Stable,
    /// One that grows has been found.
    Unstable,
    /// The question took more work than it may, its answer contradicts itself, or it leaves out what
    /// is fast: see [`Stability::up_to`].
    Undecided,
}

/// A small deviation that grows.
#[derive(Clone, Debug, PartialEq)]
pub struct Growing {
    /// In hertz, and 0 if it does not oscillate.
    pub frequency: f64,
    /// It grows by a factor of e in one over this, 1/s.
    pub rate: f64,
    /// The nodes that move most, first the one that moves farthest.
    pub nodes: Vec<String>,
}

/// What small deviations from a state do. See [`Simulator::stability`].
#[derive(Clone, Debug, PartialEq)]
pub struct Stability {
    pub verdict: Verdict,
    /// Natural frequencies that grow, a conjugate pair counted twice, if they could be counted.
    pub count: Option<usize>,
    /// Nothing is known of oscillations above this frequency, in hertz, because rounding beside a very
    /// large capacitance hides them.
    pub up_to: Option<f64>,
    /// Those that were found, the fastest first, a pair once. There may be more.
    pub modes: Vec<Growing>,
    /// Complex matrices factored to find out.
    pub factorizations: usize,
}

/// The derivatives of a circuit at one state.
///
/// Its large capacitors between two nodes are kept out of the sums, see [`crate::joined`]: the unknown
/// is the voltage across each of them in place of that of one end. The determinant is the same, so every
/// natural frequency is where it was. But 1000 F are 1e13 S at 1.6 GHz, and once these have been added
/// to what a transistor conducts at the same node, 2 mS of rounding are left of it.
pub(crate) struct Derivatives {
    values: Values,
    apart: Option<Apart>,
}

struct Apart {
    joined: Joined,
    /// Capacitances without the large ones: the constant part, and all of them.
    c0: Vec<f64>,
    plain: Vec<f64>,
    /// The matrices for these unknowns.
    g: Vec<f64>,
    c: Vec<f64>,
}

impl Derivatives {
    pub fn new(eq: &Equations) -> Derivatives {
        let links = Links::all(&eq.sys, LARGE);
        let apart = (!links.is_empty()).then(|| {
            let joined = Joined::new(&eq.pattern, &links, |u| Some(u as usize - 1), false);
            let zero = || vec![0.0; joined.pattern.nnz()];
            Apart { c0: eq.unlinked(&links), plain: vec![0.0; eq.pattern.nnz()], g: zero(), c: zero(), joined }
        });
        Derivatives { values: eq.values(), apart }
    }
    /// Evaluate the devices at `x`, in the state that they remember in `memory`. Nothing that
    /// an analysis reads changes. A resistance that is given for small signals only does not
    /// count: the circuit does not have it.
    pub fn take(&mut self, eq: &Equations, pool: &mut Pool, x: &[f64], drive: &[f64], memory: &[f64], time: f64, hold: Hold, gmin: f64) {
        self.values.memory.copy_from_slice(memory);
        let how = How { time, charges: true, way: Way::Here, derivatives: true, sums: true, limiting: Limiting::Off, hold, gmin };
        eq.eval(x, drive, how, &mut self.values, pool);
        if let Some(a) = &mut self.apart {
            eq.capacitances(&a.c0, &self.values, &mut a.plain);
            a.joined.both((&self.values.slopes.g, &a.plain), &mut a.g, &mut a.c);
        }
    }
    pub fn linear<'a>(&'a self, eq: &'a Equations) -> Linear<'a> {
        let slopes = &self.values.slopes;
        let summed = self.apart.as_ref().map_or(&slopes.c, |a| &a.plain);
        let is_node = |u: usize| eq.sys.kind(u as Unknown) == UnknownKind::Voltage;
        let row = |k: usize| eq.pattern.row_idx()[k] as usize + 1;
        let between = (1..eq.len()).filter(|&col| is_node(col)).flat_map(|col| eq.pattern.col(col - 1).filter(move |&k| row(k) != col));
        let largest = between.filter(|&k| is_node(row(k))).fold(0.0, |most, k| math::max(most, summed[k].abs()));
        match &self.apart {
            Some(a) => Linear { pattern: &a.joined.pattern, g: &a.g, c: &a.c, largest },
            None => Linear { pattern: &eq.pattern, g: &slopes.g, c: &slopes.c, largest },
        }
    }
    /// How the voltages of all nodes move in a mode, and the currents.
    fn motion(&self, m: &Mode) -> Vec<C64> {
        let mut v = m.v.clone();
        if let Some(a) = &self.apart {
            a.joined.back(&mut v);
        }
        v
    }
}

/// The nodes of the circuit that move most in a mode. Those inside devices say little to
/// whoever has drawn the circuit, and are named only if nothing else moves.
fn nodes(eq: &Equations, at: &Derivatives, circuit_nodes: usize, m: &Mode) -> Vec<String> {
    let v = at.motion(m);
    let moving = |within: std::ops::Range<usize>| {
        let mut all: Vec<(f64, Unknown)> = within
            .filter(|&u| eq.sys.kind(u as Unknown) == UnknownKind::Voltage)
            .map(|u| (v[u - 1].abs(), u as Unknown))
            .filter(|a| a.0 > 0.0)
            .collect();
        all.sort_by(|a, b| b.0.total_cmp(&a.0));
        let most = all.first().map_or(0.0, |a| a.0);
        all.retain(|a| a.0 >= FAINT * most);
        all.truncate(NAMES);
        all.iter().map(|a| describe(&eq.sys, a.1)).collect::<Vec<_>>()
    };
    let named = moving(1..circuit_nodes);
    if named.is_empty() { moving(1..eq.len()) } else { named }
}

/// In the units and with the names that a user knows, the fastest first.
pub(crate) fn growing(eq: &Equations, at: &Derivatives, circuit_nodes: usize, modes: &[Mode]) -> Vec<Growing> {
    let one = |m: &Mode| Growing { frequency: m.s.im / TAU, rate: m.s.re, nodes: nodes(eq, at, circuit_nodes, m) };
    let mut all: Vec<Growing> = modes.iter().map(one).collect();
    all.sort_by(|a, b| b.rate.total_cmp(&a.rate));
    all
}

impl Verdict {
    pub(crate) fn of(answer: &Answer) -> Verdict {
        match answer.count {
            _ if !answer.growing.is_empty() => Verdict::Unstable,
            Some(0) if answer.up_to.is_none() => Verdict::Stable,
            _ => Verdict::Undecided,
        }
    }
}

/// Factorizations that a question may take with this setting of the option `stability`.
pub(crate) fn most(stability: usize) -> usize {
    if stability >= 2 { MOST_ASKED } else { MOST }
}

impl Simulator {
    /// Whether the state that was solved last can stand: the point that a transient analysis has
    /// reached, or else the operating point, which is solved if there is none. A state that cannot
    /// is a solution of all equations, but the circuit leaves it at the smallest deviation, as an
    /// oscillator does. Undecided is an answer, too: with the option `stability` at 2 the question
    /// may take fifty times the work.
    pub fn stability(&mut self) -> Result<Stability, Error> {
        if self.stepper.is_none() && !self.solved {
            self.solve_dc(Purpose::Rest)?;
        }
        self.question(self.stepper.is_some())
    }

    /// In a transient analysis, or at the last DC solution.
    fn question(&mut self, moving: bool) -> Result<Stability, Error> {
        self.core.stats.questions += 1;
        let eq = &self.core.eq;
        let mut at = Derivatives::new(eq);
        let mut drive = vec![0.0; eq.len()];
        let gmin = self.core.opt.gmin;
        match &self.stepper {
            Some(s) if moving => {
                self.core.drive.at(s.time, &mut drive);
                at.take(eq, &mut self.core.pool, s.committed(), &drive, s.memory(), s.time, Hold::Switches, gmin);
            }
            _ => {
                self.core.drive.dc(&mut drive);
                at.take(eq, &mut self.core.pool, &self.x, &drive, &self.dc.values.memory, 0.0, Hold::None, gmin);
            }
        }
        let mut f = Factors::default();
        let most = most(self.core.opt.stability);
        let q = Question { of: at.linear(eq), least: 0.0, most, beside: 0, cancel: &self.core.cancel };
        let answer = ask(q, &mut f);
        self.core.cancel.check()?;
        let modes = growing(eq, &at, self.circuit.node_count(), &answer.growing);
        let up_to = answer.up_to.map(|w| w / TAU);
        Ok(Stability { verdict: Verdict::of(&answer), count: answer.count, up_to, modes, factorizations: f.factorizations })
    }

    /// Say so if the circuit does not stay at the DC solution. A small-signal analysis describes
    /// something that is not there then, and that is a warning.
    pub(crate) fn look_at_the_operating_point(&mut self, small_signals: bool) -> Result<(), Error> {
        if small_signals {
            self.look_at_the_integrals();
        }
        if self.core.opt.stability == 0 {
            return Ok(());
        }
        let s = self.question(false)?;
        match s.verdict {
            Verdict::Unstable if small_signals => self.core.warnings.push(words::small_signals(&s.modes)),
            Verdict::Unstable => self.core.notes.push(words::operating_point(&s.modes)),
            Verdict::Undecided if self.core.opt.stability >= 2 => self.core.notes.push(words::open(s.up_to.filter(|_| s.count.is_some()))),
            _ => {}
        }
        Ok(())
    }
}
