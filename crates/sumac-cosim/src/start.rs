/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The state at time 0.
//!
//! Outputs of the engines set voltages, and voltages set their inputs. Neither
//! side can go first, so they take turns until nothing changes any more.
//!
//! To an engine every turn looks like signal edges, and a flip-flop may be
//! clocked by what is only a search. Therefore every engine that has seen one is
//! started afresh with the values found. If that changes its outputs, the search
//! goes on, until all have been given their final inputs from the start.

use crate::error::Error;
use crate::kernel::{next_corner, Cosim, Counters, Effect};
use crate::pace::Pace;
use crate::time::{seconds, show, tick_at, LATEST, NEVER};
use sumac_engine::TranSpec;
use sumac_num::math::usual_rounding;

/// Turns allowed beyond one per comparator. In a chain without feedback every
/// turn settles at least one more comparator, so only loops use these up. Loops
/// through real numbers approach their solution step by step and need more.
const EXTRA_TURNS: usize = 20;
const EXTRA_TURNS_REAL: usize = 100;

impl Cosim {
    /// Find a state at time 0 on which both sides agree, and prepare the
    /// transient analysis. With `spec.uic` the analog side starts from the given
    /// initial conditions, whatever the engines do, and an oscillator from a state
    /// that will not last.
    pub fn start(&mut self, spec: &TranSpec) -> Result<(), Error> {
        if !(spec.stop > 0.0 && spec.stop <= seconds(LATEST)) {
            let message = format!("a co-simulation can last up to {}, not {} s", show(LATEST), spec.stop);
            return Err(Error::Setup(message));
        }
        (self.tick, self.stop, self.ended_by) = (0, tick_at(spec.stop), None);
        self.effects.clear();
        self.out.clear();
        self.warnings.truncate(self.setup_warnings);
        for c in &mut self.comparators {
            (c.state, c.passed) = (c.initial, 0.0);
        }
        for d in &mut self.drivers {
            d.settled = None;
        }
        self.solved = false;
        let no_voltages = vec![0.0; self.sim.system().len()];
        for p in &mut self.partners {
            p.forget();
            p.resolve_probes(self.sim.circuit())?;
            p.refresh_probes(&no_voltages);
        }
        for i in 0..self.partners.len() {
            self.start_partner(i)?;
        }
        let agreed = self.agree(spec)?;
        self.start_afresh(spec, agreed)?;
        self.warnings.extend_from_slice(self.sim.warnings());
        // An oscillator that stays at rest looks like a result.
        self.warnings.extend_from_slice(self.sim.notes());
        // There is nobody here to read what is worth a note only.
        self.warnings.extend(self.sim.remarks().iter().filter(|r| r.is_warning()).map(|r| r.to_string()));
        // An engine may have ended the simulation because of a wrong first guess. Only
        // those that still do so count.
        (self.stop, self.ended_by) = (tick_at(spec.stop), None);
        for i in 0..self.partners.len() {
            self.after_call(i)?;
        }
        self.counters = Counters::default();
        self.bursts = vec![(0, 0); self.comparators.len()];
        self.pace = Pace::new(next_corner(self.sim.circuit(), &self.sources, 0.0));
        self.events.clear();
        // Differences the search has left over become ordinary edges at time 0.
        self.act()
    }

    /// Start all engines again that have seen the search, until none has. If there
    /// is nothing on which all agree, once must do.
    fn start_afresh(&mut self, spec: &TranSpec, mut agreed: bool) -> Result<(), Error> {
        // Where engines are wired to each other against the order in which they are
        // started, no turn puts more than one of them right.
        for _ in 0..self.turns() + self.partners.len() {
            let mut same = true;
            for i in 0..self.partners.len() {
                let p = &self.partners[i];
                if p.disturbed && p.resettable {
                    same &= self.start_partner(i)?;
                }
            }
            if same || !agreed {
                break;
            }
            agreed = self.agree(spec)?;
        }
        // What the search has done to the engines is undone, so its races do not count.
        self.warnings.truncate(self.setup_warnings);
        for p in self.partners.iter().filter(|p| p.disturbed) {
            let why = if p.resettable {
                "gives other outputs whenever it is started with the inputs these lead to"
            } else {
                "cannot be started again"
            };
            let what = "so it has seen the search for the state at time 0 as signal edges";
            self.warnings.push(format!("{} {why}, {what}", p.name));
        }
        Ok(())
    }

    /// Execute the slot at time 0 of one engine. Returns whether its outputs are
    /// what they were before.
    fn start_partner(&mut self, i: usize) -> Result<bool, Error> {
        let mut out = Vec::new();
        self.partners[i].start(&mut out)?;
        self.after_call(i)?;
        for &c in &out {
            self.route(i, c, 0)?;
        }
        Ok(out.is_empty())
    }

    /// How long to look for a state on which all agree.
    fn turns(&self) -> usize {
        let numbers = !self.readings.is_empty() || self.partners.iter().any(|p| p.probes.is_some());
        self.comparators.len() + if numbers { EXTRA_TURNS_REAL } else { EXTRA_TURNS }
    }

    /// Alternate between the engines and the analog side until neither changes.
    /// Returns false if that never happens, but the simulation can start anyway.
    fn agree(&mut self, spec: &TranSpec) -> Result<bool, Error> {
        // In the second half of the turns only one comparator changes at a time.
        let together = self.turns();
        let turns = if self.comparators.len() > 1 { 2 * together } else { together };
        let mut moving = Vec::new();
        let (mut last, mut more) = (0, false);
        for turn in 0..turns {
            let unrest = self.settle_at_start()?;
            let changed = self.preset_drivers()?;
            if self.solved && changed.is_empty() && !more {
                return unrest.map_or(Ok(true), Err);
            }
            self.start_analog(spec)?;
            self.solved = true;
            self.refresh_probes();
            for p in self.partners.iter_mut().filter(|p| p.probes.is_some()) {
                // It has not been told, but what it reads by itself is different now.
                p.disturbed = true;
            }
            self.bursts = vec![(0, 0); self.comparators.len()];
            let mut crossed = self.crossed();
            if turn >= together {
                // The two halves of a latch that always change together never agree. One
                // after the other, the first decides for both.
                let next = crossed.iter().copied().find(|c| c.1 > last).or(crossed.first().copied());
                last = next.map_or(0, |c| c.1);
                more = crossed.len() > 1;
                crossed = next.into_iter().collect();
            }
            let before = self.waiting().count();
            self.tell(crossed)?;
            for i in 0..self.partners.len() {
                self.read(i, 1.0);
            }
            moving = self.waiting().collect();
            if moving.len() == before {
                return unrest.map_or(Ok(true), Err);
            }
            moving.extend(changed);
        }
        if spec.uic {
            return Ok(false);
        }
        Err(Error::NoInitialState { turns, signals: moving })
    }

    /// Let the engines agree among themselves. If they go round in a loop for ever, that
    /// need not be the end, because what they know of the analog side may still be wrong.
    /// Returns the error to report if nothing new comes from there.
    fn settle_at_start(&mut self) -> Result<Option<Error>, Error> {
        let unrest = match self.settle(0, true) {
            Err(e @ Error::DeltaLimit { .. }) => e,
            other => return other.map(|()| None),
        };
        // The two gates of a latch never agree if they always answer together. One after the
        // other, the first decides for both. Each is started afresh, as if its inputs had
        // always been what they are now.
        let n = self.partners.len();
        let mut idle = 0;
        for i in (0..n).cycle().take(n * (n + 2)) {
            let p = &self.partners[i];
            if p.waiting().next().is_none() {
                idle += 1;
                if idle == n {
                    return Ok(None);
                }
                continue;
            }
            if !p.resettable {
                break;
            }
            idle = 0;
            self.start_partner(i)?;
        }
        Ok(Some(unrest))
    }

    /// Names of the inputs that are on their way to an engine.
    fn waiting(&self) -> impl Iterator<Item = String> + '_ {
        self.partners.iter().flat_map(|p| p.waiting())
    }

    fn start_analog(&mut self, spec: &TranSpec) -> Result<(), Error> {
        usual_rounding().map_err(Error::Rounding)?;
        self.sim.start_transient(spec).map_err(|source| Error::Analog { reached: 0, source })
    }

    /// Give the external sources the values the engines ask for, as if they had
    /// always had them. Returns the names of those that are new.
    fn preset_drivers(&mut self) -> Result<Vec<String>, Error> {
        let mut changed = Vec::new();
        // Whatever an output is at time 0 it has always been, so delays do not count.
        for (driver, value) in self.take_effects(NEVER) {
            let d = &self.drivers[driver];
            if d.settled.is_some_and(|old| !self.differ(old, value, 1.0)) {
                // A difference the solver would not notice is not worth another turn.
                self.effects.push(Effect { tick: 0, driver, value });
                continue;
            }
            let d = &mut self.drivers[driver];
            let sources = d.settle(value);
            let sources = sources.map_err(|message| Error::Value { signal: d.name.clone(), time: 0, message })?;
            for (source, v) in sources {
                self.sim.preset_external(source, v).map_err(|source| Error::Analog { reached: 0, source })?;
            }
            changed.push(d.name.clone());
        }
        Ok(changed)
    }
}
