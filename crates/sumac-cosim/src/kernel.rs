/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The step algorithm.
//!
//! The analog side can try a step and take it back; the engines cannot. Each
//! step therefore goes like this:
//!
//! 1. The analog engine proposes a step. If a comparator changes within it, the
//!    step is shortened until it ends at the crossing.
//! 2. The engines run up to the end of that step, never further. If one of them
//!    changes an output on the way, the step is solved again up to that moment.
//! 3. Only then is the step committed.
//! 4. At the committed time comparators hand their changes to the engines, the
//!    engines settle, and changed outputs start their edges.
//!
//! No engine is ever ahead of the step about to be committed, so whatever it
//! does next lies at or after the committed time, never in the analog past.
//!
//! A *tick* is a digital time. An analog time counts as the same moment as the
//! nearest tick, which is wrong by half a femtosecond at most.

use crate::drive::{Driver, Move};
use crate::engine::{Change, Logic, Value};
use crate::error::Error;
use crate::pace::Pace;
use crate::partner::{Cause, EngineCounters, Partner};
use crate::sense::{Comparator, Search, Sum};
use crate::setup::{EngineId, Settings};
use crate::time::{seconds, show, tick_at, Tick, NEVER};
use sumac_circuit::{Circuit, DeviceId};
use sumac_engine::{Simulator, TranSpec};
use sumac_num::math::usual_rounding;

/// Rounds in which engines may answer each other within one tick, on top of one for
/// each wire between them. Without a loop a change takes no more than that to
/// arrive everywhere.
const MAX_DELTA: usize = 1000;
/// So many changes of a comparator in a row, too close to each other to be a
/// signal, mean that it is caught in a loop without delay.
const MAX_BURST: u32 = 100;

/// What a co-simulation has cost, and how exact it was.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    /// Analog steps committed.
    pub steps: u64,
    /// Solutions repeated to make a step end at a crossing.
    pub cuts: u64,
    /// Solutions thrown away because an engine changed an output before their
    /// end.
    pub discarded: u64,
    /// Changes of comparators, and edges started by digital outputs.
    pub crossings: u64,
    pub edges: u64,
    /// Inputs that reached their engine later than they happened because it had
    /// already run past that time, and the longest such delay.
    pub late_events: u64,
    pub max_lateness: Tick,
    /// Moments at which inputs of one engine with different phases changed
    /// together, so that the result depends on the order of the phases.
    pub races: u64,
}

/// A digital event: an output that changed, or an input that was handed over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    pub tick: Tick,
    pub engine: EngineId,
    pub input: bool,
    pub change: Change,
}

/// Where a digital output goes.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Sink {
    Driver(usize),
    /// An input of an engine. `unknown` replaces `X` and `Z`.
    Input { partner: usize, id: u32, unknown: Option<Logic> },
}

/// A real input and the voltage it follows.
pub(crate) struct Reading {
    pub partner: usize,
    pub id: u32,
    pub voltage: Sum,
}

/// A new value on its way to a driver.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Effect {
    pub tick: Tick,
    pub driver: usize,
    pub value: Value,
}

/// A circuit and digital engines that run in step. Made by [`crate::Setup`].
pub struct Cosim {
    pub(crate) sim: Simulator,
    pub(crate) partners: Vec<Partner>,
    pub(crate) comparators: Vec<Comparator>,
    pub(crate) readings: Vec<Reading>,
    pub(crate) drivers: Vec<Driver>,
    /// Destinations of every output of every engine, and how many of them are
    /// engines.
    pub(crate) routes: Vec<Vec<Vec<Sink>>>,
    pub(crate) wires: usize,
    pub(crate) settings: Settings,
    /// How far engines without lookahead may run ahead of each other, if there
    /// is more than one.
    pub(crate) quantum: Option<Tick>,
    /// There is an analog solution, at least at time 0.
    pub(crate) solved: bool,
    /// The committed time.
    pub(crate) tick: Tick,
    pub(crate) stop: Tick,
    pub(crate) pace: Pace,
    /// Analog sources with a waveform.
    pub(crate) sources: Vec<DeviceId>,
    /// The engine that ended the simulation before its time.
    pub(crate) ended_by: Option<usize>,
    pub(crate) effects: Vec<Effect>,
    /// For each comparator, how often it has changed since when.
    pub(crate) bursts: Vec<(u32, Tick)>,
    pub(crate) counters: Counters,
    /// The first ones concern the setup and hold for every run.
    pub(crate) warnings: Vec<String>,
    pub(crate) setup_warnings: usize,
    pub(crate) events: Vec<Event>,
    /// Outputs that have changed and are still to be passed on: of one engine, and
    /// of all in one round. Kept only for their memory.
    pub(crate) out: Vec<Change>,
    pub(crate) changes: Vec<(usize, Change)>,
}

/// The first corner after `t` in the waveform of any of these sources.
pub(crate) fn next_corner(circuit: &Circuit, sources: &[DeviceId], t: f64) -> f64 {
    let waveforms = sources.iter().filter_map(|&s| circuit.devices[s as usize].source.as_ref());
    waveforms.map(|s| s.next_corner(t)).fold(f64::INFINITY, f64::min)
}

impl Cosim {
    /// Run a whole transient analysis. `each` receives every committed time,
    /// starting with 0, and all unknowns of the circuit.
    pub fn run(&mut self, spec: &TranSpec, mut each: impl FnMut(f64, &[f64])) -> Result<(), Error> {
        let result = self.run_to_the_end(spec, &mut each);
        // Also after a failure: engines may have waveforms to write that show why.
        let finished = self.finish();
        result.and(finished)
    }
    fn run_to_the_end(&mut self, spec: &TranSpec, each: &mut impl FnMut(f64, &[f64])) -> Result<(), Error> {
        self.start(spec)?;
        each(0.0, self.sim.committed());
        while self.step(&mut *each)? {}
        Ok(())
    }

    /// Commit one analog step and let the engines act on it. `each` receives the
    /// new time and all unknowns before any engine learns of them. Returns false
    /// when the end has been reached.
    pub fn step(&mut self, mut each: impl FnMut(f64, &[f64])) -> Result<bool, Error> {
        loop {
            if self.tick >= self.stop {
                return Ok(false);
            }
            self.try_step()?;
            let end = tick_at(self.land()?);
            let reached = self.run_digital(end)?;
            if reached == end {
                break;
            }
            self.counters.discarded += 1;
            if let Some(e) = self.effects.iter().find(|e| e.tick == reached) {
                self.partners[self.drivers[e.driver].partner].counters.discarded += 1;
            }
            // An engine without lookahead shows only now what it does at the
            // committed time itself.
            self.act()?;
        }
        let (start, end) = (self.sim.time(), self.sim.proposed().expect("a step is proposed").0);
        let (circuit, sources) = (self.sim.circuit(), &self.sources);
        // The solver overlooks some corners. It has to start afresh wherever the
        // pace counts on it.
        let corner = self.pace.committed(start, end, |t| next_corner(circuit, sources, t));
        let known = (self.sim.warnings().len(), self.sim.notes().len());
        self.sim.commit(corner);
        self.warnings.extend_from_slice(&self.sim.warnings()[known.0..]);
        self.warnings.extend_from_slice(&self.sim.notes()[known.1..]);
        if self.sim.starts_afresh() {
            self.pace.forget();
        }
        self.tick = tick_at(self.sim.time());
        self.counters.steps += 1;
        each(self.sim.time(), self.sim.committed());
        self.refresh_probes();
        self.sense()?;
        self.act()?;
        Ok(true)
    }

    /// Tell all engines that the simulation is over. Returns the first error, but
    /// tells all of them.
    pub fn finish(&mut self) -> Result<(), Error> {
        self.partners.iter_mut().map(Partner::finish).fold(Ok(()), Result::and)
    }

    /// Everything the digital side does at the committed time.
    pub(crate) fn act(&mut self) -> Result<(), Error> {
        self.settle(self.tick, true)?;
        self.start_edges()
    }

    // ------- analog side

    /// Propose a step that ends where the solver likes, but not after the next
    /// event.
    fn try_step(&mut self) -> Result<(), Error> {
        let (start, event, corner) = (self.sim.time(), self.next_analog_event(), self.pace.next_corner());
        let mut limit = seconds(event);
        // A corner less than half a femtosecond later is the same moment. A step
        // from one to the other would be too short for the solver.
        let same = event < self.stop && corner > limit && tick_at(corner) == event;
        // The solver ends its steps at corners, but overlooks those that follow
        // each other too closely compared to its longest step.
        let overlooked = corner < limit && tick_at(corner) > self.tick;
        if same || overlooked {
            limit = corner;
        }
        if self.pace.must_start_afresh(limit - start) {
            self.move_sources(&[])?;
        }
        let limit = limit.min(start + self.pace.most());
        let end = self.propose(limit)?;
        self.pace.proposed(start, end, limit);
        Ok(())
    }

    pub(crate) fn propose(&mut self, limit: f64) -> Result<f64, Error> {
        // The engines may have loaded a library since the last step.
        usual_rounding().map_err(Error::Rounding)?;
        self.sim.propose(limit).map_err(|source| {
            let reached = self.partners.iter().map(|p| p.now).max().unwrap_or(0);
            Error::Analog { reached, source }
        })
    }

    /// The next moment at which an analog step has to end.
    fn next_analog_event(&self) -> Tick {
        let effects = self.effects.iter().map(|e| e.tick);
        let events = self.partners.iter().filter(|p| p.needs_analog).map(|p| p.wake());
        effects.chain(events).fold(self.stop, Tick::min)
    }

    /// Shorten the proposed step until it ends at the first crossing, late by no
    /// more than the tolerance. Returns its end.
    fn land(&mut self) -> Result<f64, Error> {
        let mut end = self.sim.proposed().expect("a step is proposed").0;
        let floor = self.sim.circuit().options.vntol;
        let mut search = Search::new(self.sim.time(), self.settings.tolerance, floor, &mut self.comparators);
        while let Some(next) = search.next(&self.sim, &mut self.comparators) {
            self.counters.cuts += 1;
            end = self.propose(next)?;
        }
        Ok(end)
    }

    /// Let the comparators look at the committed solution, and tell the engines
    /// what has changed.
    pub(crate) fn sense(&mut self) -> Result<(), Error> {
        let changed = self.crossed();
        self.tell(changed)
    }

    /// Comparators that have to change at the committed time, and when they passed
    /// their threshold.
    pub(crate) fn crossed(&self) -> Vec<(f64, usize)> {
        let x = self.voltages();
        let all = self.comparators.iter().enumerate();
        all.filter(|(_, c)| c.decide(|u| x[u as usize]) != c.state).map(|(k, c)| (c.passed, k)).collect()
    }

    /// Change these comparators, and tell the engines.
    pub(crate) fn tell(&mut self, mut changed: Vec<(f64, usize)>) -> Result<(), Error> {
        if changed.is_empty() {
            return Ok(());
        }
        // Such a loop turns round as fast as crossings are told apart. No signal is
        // that fast, nor ten times faster than the fastest edges in the circuit.
        let close = (2.0 * self.settings.tolerance).max(0.1 * self.settings.shortest_edge);
        let window = tick_at(MAX_BURST as f64 * close);
        let x = self.sim.committed();
        for &(_, k) in &changed {
            self.comparators[k].state = self.comparators[k].decide(|u| x[u as usize]);
        }
        // For an engine with a coarse unit of time the step may have ended well after
        // the crossings, but it must hear of them in the right order. Closer to each
        // other than the tolerance they count as one moment.
        changed.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut moment = f64::NEG_INFINITY;
        for (passed, k) in changed {
            if passed - moment > self.settings.tolerance {
                moment = passed;
            }
            let c = &self.comparators[k];
            let (partner, id, state) = (c.partner, c.id, c.state);
            self.counters.crossings += 1;
            let (count, since) = &mut self.bursts[k];
            if self.tick - *since > window {
                (*count, *since) = (0, self.tick);
            }
            *count += 1;
            if *count > MAX_BURST {
                return Err(Error::Chatter { time: self.tick, signal: self.partners[partner].signal(id) });
            }
            self.post(partner, Change { id, value: Value::Logic(state) }, Cause::Crossing, self.tick, tick_at(moment));
        }
        Ok(())
    }

    /// Give an engine the present values of its real inputs, where they differ
    /// from what it knows by more than `slack` times what the solver may be
    /// wrong by.
    pub(crate) fn read(&mut self, partner: usize, slack: f64) {
        if !self.solved {
            return;
        }
        for k in 0..self.readings.len() {
            if self.readings[k].partner != partner {
                continue;
            }
            let (x, id) = (self.voltages(), self.readings[k].id);
            let v = Value::Real(self.readings[k].voltage.of(|u| x[u as usize]));
            if self.differ(self.partners[partner].inputs[id as usize], v, slack) {
                self.post(partner, Change { id, value: v }, Cause::Reading, self.tick, self.tick);
            }
        }
    }

    /// Whether two values are different, real ones by more than `slack` times
    /// what the solver may be wrong by.
    pub(crate) fn differ(&self, a: Value, b: Value, slack: f64) -> bool {
        match (a, b) {
            (Value::Real(a), Value::Real(b)) => {
                let o = &self.sim.circuit().options;
                (a - b).abs() > slack * (o.reltol * a.abs().max(b.abs()) + o.vntol)
            }
            _ => a != b,
        }
    }

    /// Start the edges that are due.
    fn start_edges(&mut self) -> Result<(), Error> {
        let mut moves = Vec::new();
        for (k, value) in self.take_effects(self.tick) {
            let before = moves.len();
            let d = &mut self.drivers[k];
            let done = d.go(value, self.sim.time(), self.settings.shortest_edge, &mut moves);
            done.map_err(|message| Error::Value { signal: d.name.clone(), time: self.tick, message })?;
            self.counters.edges += (moves.len() > before) as u64;
        }
        if !moves.is_empty() {
            self.pace.ramps(self.sim.time(), &moves);
            self.move_sources(&moves)?;
        }
        Ok(())
    }

    /// Start ramps of external sources, or none. Either way the solver starts
    /// afresh from here.
    fn move_sources(&mut self, moves: &[Move]) -> Result<(), Error> {
        self.sim.set_externals(moves).map_err(|source| Error::Analog { reached: self.tick, source })
    }

    /// Remove the effects up to time `t` and return the last value for each
    /// driver among them: several changes at one moment make one edge.
    pub(crate) fn take_effects(&mut self, t: Tick) -> Vec<(usize, Value)> {
        let mut touched = Vec::new();
        let drivers = &mut self.drivers;
        self.effects.retain(|e| {
            let due = e.tick <= t;
            if due && drivers[e.driver].wanted.replace(e.value).is_none() {
                touched.push(e.driver);
            }
            !due
        });
        touched.into_iter().map(|k| (k, self.drivers[k].wanted.take().expect("set above"))).collect()
    }

    // ------- digital side

    /// Let the engines run to `limit`, or to the first moment before it that
    /// concerns the analog side. Returns that moment. All engines have then
    /// executed every slot before it, and perhaps a part of the one there.
    fn run_digital(&mut self, limit: Tick) -> Result<Tick, Error> {
        loop {
            let target = limit.min(self.next_analog_event());
            let wakes = self.partners.iter().filter(|p| !p.needs_analog).map(|p| p.wake());
            let t = wakes.min().unwrap_or(NEVER);
            // An engine that cannot say what it will do has to go first: what it
            // changes may concern all others.
            if self.run_blind(target.min(t))? {
                continue;
            }
            if t >= target {
                return Ok(target);
            }
            self.run_events(t, target)?;
        }
    }

    /// Run the engines without lookahead up to `reach`, or to their next output
    /// change. Returns false if all had already got there.
    fn run_blind(&mut self, reach: Tick) -> Result<bool, Error> {
        let blind = |p: &Partner| !p.lookahead && p.finished.is_none();
        let last = self.partners.iter().filter(|p| blind(p)).map(|p| p.now).min();
        let Some(last) = last.filter(|&now| now < reach) else { return Ok(false) };
        let reach = self.quantum.map_or(reach, |q| reach.min(last + q));
        for i in 0..self.partners.len() {
            if blind(&self.partners[i]) && self.partners[i].now < reach && self.advance(i, reach)? {
                break;
            }
        }
        Ok(true)
    }

    /// Execute what the engines have to do at `t`, the first event before
    /// `target`.
    fn run_events(&mut self, t: Tick, target: Tick) -> Result<(), Error> {
        // An engine that is alone with its events may run on until another one has
        // something to do. If an engine without lookahead stands at `t`, that is
        // now: it may change something at `t`, and all others must still be able to
        // take it.
        let mut until = target;
        let mut runner = None;
        for (i, p) in self.partners.iter().enumerate().filter(|(_, p)| p.finished.is_none()) {
            if !p.lookahead {
                until = until.min(p.now);
            }
            if p.needs_analog {
                continue;
            }
            if p.wake() == t && runner.is_none() {
                runner = Some(i);
            } else {
                until = until.min(p.wake());
            }
        }
        match runner {
            Some(i) if until > t && self.partners[i].undisturbed(until) => self.advance(i, until).map(|_| ()),
            _ => self.settle(t, false),
        }
    }

    /// Let one engine run on by itself. Returns whether it changed an output.
    fn advance(&mut self, i: usize, limit: Tick) -> Result<bool, Error> {
        let mut out = std::mem::take(&mut self.out);
        self.partners[i].advance(limit, &mut out)?;
        self.after_call(i)?;
        let t = self.partners[i].now;
        for &c in &out {
            self.route(i, c, t)?;
        }
        let changed = !out.is_empty();
        out.clear();
        self.out = out;
        Ok(changed)
    }

    /// Run all engines that have something to do at `t`, pass on what they
    /// change, and repeat until all is quiet: each round is a delta cycle.
    /// Without `analog` the solution at `t` is not known yet. Engines that need
    /// it wait, and as soon as the circuit needs to know of a change, all do.
    pub(crate) fn settle(&mut self, t: Tick, analog: bool) -> Result<(), Error> {
        let mut changes = std::mem::take(&mut self.changes);
        for _ in 0..MAX_DELTA + self.wires {
            let ready = |p: &Partner| analog || !p.needs_analog;
            // The last moment belongs to the simulation too. An engine without lookahead
            // stands before it and has to be asked.
            let end = t == self.stop;
            if !self.partners.iter().any(|p| ready(p) && (p.wake() <= t || (end && p.plans(t, end)))) {
                self.changes = changes;
                return Ok(());
            }
            // First comes all that is no answer to what engines do at `t`: what they have
            // planned for `t` themselves, crossings, readings, and what a coarse unit of
            // time has held up. Some of what others do at `t` may be known already, because
            // they were ahead of the analog side, but it has to wait.
            let first = self.partners.iter().any(|p| ready(p) && (p.plans(t, end) || p.expects(t, true)));
            changes.clear();
            for i in 0..self.partners.len() {
                let p = &self.partners[i];
                if !ready(p) || !(p.plans(t, end) || p.expects(t, first)) {
                    continue;
                }
                if p.needs_analog && p.wake() <= t {
                    self.read(i, 0.0);
                }
                let mut races = Vec::new();
                let parts = self.partners[i].collect(t, first, &mut races);
                self.note_races(t, races);
                for k in 0..parts {
                    if self.partners[i].finished.is_some() {
                        break;
                    }
                    if self.settings.record {
                        let event = |&change: &Change| Event { tick: t, engine: EngineId(i), input: true, change };
                        self.events.extend(self.partners[i].part(k).iter().map(event));
                    }
                    self.partners[i].exchange(t, k, &mut self.out)?;
                }
                self.after_call(i)?;
                changes.extend(self.out.drain(..).map(|c| (i, c)));
            }
            for &(i, c) in &changes {
                self.route(i, c, t)?;
            }
            // An analog step will end here now. If it brings a crossing, that comes before
            // any answer to these changes.
            if !analog && !changes.is_empty() && self.next_analog_event() <= t {
                self.changes = changes;
                return Ok(());
            }
        }
        let signals = changes.iter().map(|&(i, c)| self.partners[i].signal(c.id)).collect();
        Err(Error::DeltaLimit { time: t, signals })
    }

    /// An output changed at `t`: tell everyone it is connected to.
    pub(crate) fn route(&mut self, from: usize, change: Change, t: Tick) -> Result<(), Error> {
        if t < self.tick {
            // The checks in `Partner` should make this impossible. If they do not,
            // stop: the analog solution up to `tick` cannot be changed any more.
            let message = format!("'{}' changed in the analog past", self.partners[from].signal(change.id));
            return Err(Error::Protocol { engine: self.partners[from].name.clone(), time: t, message });
        }
        if t > self.stop {
            // An engine with a coarse unit of time may stand a little beyond the end.
            return Ok(());
        }
        if self.settings.record {
            self.events.push(Event { tick: t, engine: EngineId(from), input: false, change });
        }
        for k in 0..self.routes[from][change.id as usize].len() {
            match self.routes[from][change.id as usize][k] {
                Sink::Driver(driver) => {
                    let tick = t + self.drivers[driver].delay;
                    self.effects.push(Effect { tick, driver, value: change.value });
                }
                Sink::Input { partner, id, unknown } => {
                    let value = match (change.value, unknown) {
                        (Value::Logic(v), Some(u)) if !v.is_known() => Value::Logic(u),
                        (v, _) => v,
                    };
                    let to = &self.partners[partner];
                    if to.inputs[id as usize] == value {
                        continue;
                    }
                    if matches!(value, Value::Logic(v) if !v.is_known() && !to.four_state) {
                        // The sender had promised otherwise, or the connection would have been refused.
                        let message = format!(
                            "it is {value}, which {} does not know; say what {} should see instead",
                            to.name,
                            to.signal(id)
                        );
                        return Err(Error::Value { signal: self.partners[from].signal(change.id), time: t, message });
                    }
                    self.post(partner, Change { id, value }, Cause::Engine, t, t);
                }
            }
        }
        Ok(())
    }

    fn post(&mut self, partner: usize, change: Change, cause: Cause, t: Tick, at: Tick) {
        let to = &mut self.partners[partner];
        let late = to.post(change, cause, t, at);
        if late == 0 {
            return;
        }
        if self.counters.late_events == 0 && self.quantum.is_none() {
            self.warnings.push(format!(
                "{} changed at {}, but {} hears of it only at {}: only when a step was repeated did it show, and \
                 {} had run on already. A shorter time step helps. Further cases are only counted",
                to.signal(change.id),
                show(at),
                to.name,
                show(to.now),
                to.name
            ));
        }
        self.counters.late_events += 1;
        self.counters.max_lateness = self.counters.max_lateness.max(late);
    }

    fn note_races(&mut self, t: Tick, races: Vec<String>) {
        for signals in races {
            if self.counters.races == 0 {
                self.warnings.push(format!(
                    "{signals} change together at {}; they are applied in this order because of their phases. Further \
                     cases are only counted",
                    show(t)
                ));
            }
            self.counters.races += 1;
        }
    }

    /// Consequences of an engine having run that are not signals.
    pub(crate) fn after_call(&mut self, i: usize) -> Result<(), Error> {
        if let Some(t) = self.partners[i].finished.filter(|&t| t < self.stop) {
            self.stop = t;
            self.ended_by = Some(i);
            self.events.retain(|e| e.tick <= t);
        }
        self.partners[i].resolve_probes(self.sim.circuit())
    }

    pub(crate) fn refresh_probes(&self) {
        for p in &self.partners {
            p.refresh_probes(self.voltages());
        }
    }
    /// All unknowns at the committed time as the digital side sees them.
    fn voltages(&self) -> &[f64] {
        self.sim.committed()
    }

    // ------- looking in from outside

    /// The analog engine, for names and present values.
    pub fn simulator(&self) -> &Simulator {
        &self.sim
    }
    /// Committed time in seconds.
    pub fn time(&self) -> f64 {
        self.sim.time()
    }
    /// All unknowns of the circuit at the committed time.
    pub fn committed(&self) -> &[f64] {
        self.sim.committed()
    }
    /// Present value of a digital signal: what the engine drives, or for an
    /// input, what it has been told or is about to be told.
    pub fn value(&self, engine: EngineId, signal: &str) -> Result<Value, Error> {
        let p = &self.partners[engine.0];
        let id = p.find(signal)?;
        let (s, name) = (&p.signals[id as usize], p.signal(id));
        match p.outputs[id as usize].filter(|_| s.used) {
            Some(v) => Ok(v),
            None if s.fed => Ok(p.inputs[id as usize]),
            None if s.used => Err(Error::Setup(format!("{name} has no value before the start"))),
            None => Err(Error::Setup(format!(
                "{name} is not connected, so {} does not report it; ask for it with Setup::watch",
                p.name
            ))),
        }
    }
    /// The engine that ended the simulation before the time asked for, and when.
    pub fn ended_by(&self) -> Option<(&str, Tick)> {
        self.ended_by.map(|i| (self.partners[i].name.as_str(), self.stop))
    }
    pub fn counters(&self) -> Counters {
        self.counters
    }
    pub fn engine_counters(&self, engine: EngineId) -> EngineCounters {
        self.partners[engine.0].counters
    }
    /// Things that are not wrong but worth knowing.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
    /// All digital events after time 0, if [`Settings::record`] is set. Outputs that
    /// are neither connected nor watched may be missing.
    pub fn events(&self) -> &[Event] {
        &self.events
    }
}
