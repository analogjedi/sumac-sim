/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! One digital engine as the kernel sees it: what is on its way to it, how far
//! it has run, and whether it keeps to the rules.

use crate::engine::{Change, CosimEngine, Dir, EngineError, Kind, Logic, Outcome, Probes, Value};
use crate::error::Error;
use crate::time::{show, tick_at, Tick, NEVER};
use sumac_circuit::{Circuit, NodeId};
use std::rc::Rc;

/// An engine that reports changes this often without its time moving on will not
/// do so any more.
const MAX_STILL: u32 = 1000;

/// What one engine has cost.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EngineCounters {
    /// Requests to run on, and to take inputs or execute one slot.
    pub advances: u64,
    pub exchanges: u64,
    /// Output changes reported.
    pub changes: u64,
    /// Analog solutions thrown away because this engine changed an output
    /// before their end.
    pub discarded: u64,
    /// Inputs that reached the engine after they had happened, because it had
    /// already run past that time.
    pub late: u64,
}

/// One signal of a port.
#[derive(Clone, Debug)]
pub(crate) struct Signal {
    pub name: String,
    pub dir: Dir,
    pub kind: Kind,
    phase: u32,
    /// Something sets this input.
    pub fed: bool,
    /// Something listens to this output.
    pub used: bool,
}

/// Why an input changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cause {
    /// A voltage has crossed a threshold.
    Crossing,
    /// The present value of a voltage. That is no event: it is up to date for
    /// whatever else happens.
    Reading,
    /// Another engine has changed an output.
    Engine,
}

/// An input on its way to the engine.
#[derive(Clone, Copy, Debug)]
struct Arrival {
    /// When it is to be handed over, and when it happened.
    due: Tick,
    at: Tick,
    cause: Cause,
    change: Change,
}

impl Arrival {
    /// What engines do at `t` waits until all has been done that is no answer to it.
    /// `first`: some of that is still to be done.
    fn waits(&self, t: Tick, first: bool) -> bool {
        first && self.cause == Cause::Engine && self.at == t
    }
}

pub(crate) struct Partner {
    pub name: String,
    engine: Box<dyn CosimEngine>,
    pub signals: Vec<Signal>,
    pub unit: Tick,
    pub lookahead: bool,
    pub resettable: bool,
    pub four_state: bool,
    /// The engine reads analog values, so the analog solution must have reached
    /// an event before the engine executes it.
    pub needs_analog: bool,
    /// It is connected to other engines directly.
    pub linked: bool,
    /// When to hand over analog values: the first time and the interval in
    /// seconds, how often it has been done, and the next time.
    pub samples: Option<(f64, f64)>,
    sampled: u64,
    next_sample: Tick,
    /// The engine has run up to here. It accepts nothing earlier.
    pub now: Tick,
    /// It has executed the slot at `now` too.
    done: bool,
    /// Its next own event, if it can tell.
    next: Tick,
    inbox: Vec<Arrival>,
    /// What is being handed over at present, and where each part of it ends.
    given: Vec<Change>,
    ends: Vec<usize>,
    /// Inputs that arrive together are numbered as one batch. For each signal, the
    /// last one in which it was.
    batch: u64,
    seen: Vec<u64>,
    /// Room for the inputs being put in order and for what the engine returns. Kept,
    /// because asking for memory takes longer than all the rest.
    arrivals: Vec<Arrival>,
    raw: Vec<Change>,
    /// Inputs as last posted, and what they are before anything is known.
    pub inputs: Vec<Value>,
    pub initial: Vec<Value>,
    /// Outputs as last reported.
    pub outputs: Vec<Option<Value>>,
    /// Analog voltages the engine looks up by itself, and the nodes behind them.
    pub probes: Option<Rc<Probes>>,
    probed: Vec<NodeId>,
    /// Something has changed since the engine was started.
    pub disturbed: bool,
    /// The engine has executed the slot at time 0; it is well and still to be told
    /// of the end.
    started: bool,
    running: bool,
    pub finished: Option<Tick>,
    /// Successive changes without its time moving on.
    still: u32,
    pub counters: EngineCounters,
}

impl Partner {
    pub fn new(name: String, engine: Box<dyn CosimEngine>) -> Result<Partner, Error> {
        let info = engine.info();
        let refuse = |why: String| Err(Error::Setup(format!("{name}: {why}")));
        if info.precision == 0 {
            return refuse("its unit of time is 0".into());
        }
        let mut signals: Vec<Signal> = Vec::new();
        for p in &info.ports {
            if p.width == 0 {
                return refuse(format!("port '{}' has no signals", p.name));
            }
            if info.ports.iter().filter(|q| q.name == p.name).count() > 1 {
                return refuse(format!("port '{}' exists twice", p.name));
            }
            for bit in (0..p.width).rev() {
                let name = if p.width == 1 { p.name.clone() } else { format!("{}[{bit}]", p.name) };
                signals.push(Signal { name, dir: p.dir, kind: p.kind, phase: p.phase, fed: false, used: false });
            }
        }
        let rest = |s: &Signal| match s.kind {
            Kind::Logic => Value::Logic(Logic::L0),
            Kind::Real => Value::Real(0.0),
        };
        Ok(Partner {
            unit: info.precision,
            lookahead: info.lookahead,
            resettable: info.resettable,
            four_state: info.four_state,
            needs_analog: false,
            linked: false,
            samples: None,
            sampled: 0,
            next_sample: NEVER,
            now: 0,
            done: false,
            next: NEVER,
            inbox: Vec::new(),
            given: Vec::new(),
            ends: Vec::new(),
            batch: 0,
            seen: vec![0; signals.len()],
            arrivals: Vec::new(),
            raw: Vec::new(),
            inputs: signals.iter().map(rest).collect(),
            initial: signals.iter().map(rest).collect(),
            outputs: vec![None; signals.len()],
            probes: engine.probes(),
            probed: Vec::new(),
            disturbed: false,
            started: false,
            running: false,
            finished: None,
            still: 0,
            counters: EngineCounters::default(),
            name,
            engine,
            signals,
        })
    }

    /// Name of a signal for messages: `dut.q[3]`.
    pub fn signal(&self, id: u32) -> String {
        format!("{}.{}", self.name, self.signals[id as usize].name)
    }
    /// The signal with this name.
    pub fn find(&self, name: &str) -> Result<u32, Error> {
        if let Some(k) = self.signals.iter().position(|s| s.name == name) {
            return Ok(k as u32);
        }
        let ports = &self.engine.info().ports;
        Err(Error::Setup(match ports.iter().find(|p| p.name == name) {
            Some(p) => format!("{}.{name} has {} signals; name one of them, like {name}[0]", self.name, p.width),
            None => {
                let names: Vec<&str> = ports.iter().map(|p| p.name.as_str()).collect();
                format!("{} has no signal '{name}'; its ports are {}", self.name, names.join(", "))
            }
        }))
    }
    /// Tell the engine which of its outputs matter.
    pub fn watch(&mut self) {
        let used: Vec<u32> = (0..).zip(&self.signals).filter(|(_, s)| s.used).map(|(id, _)| id).collect();
        self.engine.watch(&used);
    }

    /// The next moment at which this engine has something to do: an own event,
    /// an input on its way, or a sample of its analog inputs.
    pub fn wake(&self) -> Tick {
        if self.finished.is_some() {
            return NEVER;
        }
        self.next.min(self.due()).min(self.next_sample)
    }
    /// When to hand over analog values next. Rounding the times rather than the
    /// interval keeps the rate exact.
    fn sample_time(&self) -> Tick {
        let time = |(first, interval)| tick_at(first + self.sampled as f64 * interval);
        self.samples.map_or(NEVER, |s| time(s).next_multiple_of(self.unit))
    }
    /// When the next input is to be handed over.
    fn due(&self) -> Tick {
        self.inbox.iter().map(|a| a.due).min().unwrap_or(NEVER)
    }
    /// Whether it may still have something planned for `t` itself. One that cannot
    /// look ahead always may. Finding out takes a call, which is only worth it if
    /// other engines depend on it, or if this is the `end` and there will be no
    /// other occasion.
    pub fn plans(&self, t: Tick, end: bool) -> bool {
        if self.lookahead || self.finished.is_some() {
            return self.finished.is_none() && self.next == t;
        }
        let executed = self.now > t || (self.now == t && self.done);
        (self.linked || end) && !executed && t.is_multiple_of(self.unit)
    }
    /// Whether anything is to be handed over at `t`, or, if `first`, anything that
    /// is no answer to what engines do at `t`.
    pub fn expects(&self, t: Tick, first: bool) -> bool {
        let running = self.finished.is_none();
        running && (self.next_sample <= t || self.inbox.iter().any(|a| a.due <= t && !a.waits(t, first)))
    }
    /// Whether it may run to `until` by itself, because nothing but its own
    /// events is going on before.
    pub fn undisturbed(&self, until: Tick) -> bool {
        self.lookahead && !self.needs_analog && self.due() >= until
    }
    /// Names of the inputs that are on their way to the engine.
    pub fn waiting(&self) -> impl Iterator<Item = String> + '_ {
        self.inbox.iter().map(|a| self.signal(a.change.id))
    }

    /// An input changes at `t`. The engine hears of it in its own time, rounded
    /// up, or as soon as possible if it has already run further. Returns how much
    /// of the delay is due to the latter. Among all inputs that arrive at that
    /// time, `at` decides about the order.
    pub fn post(&mut self, change: Change, cause: Cause, t: Tick, at: Tick) -> Tick {
        self.inputs[change.id as usize] = change.value;
        if self.finished.is_some() {
            // It does not listen any more. While the state at time 0 is being looked for
            // it is started again with this input.
            self.disturbed = true;
            return 0;
        }
        let wanted = t.next_multiple_of(self.unit);
        let due = wanted.max(self.now);
        self.inbox.push(Arrival { due, at, cause, change });
        self.counters.late += (due > wanted) as u64;
        due - wanted
    }

    /// Forget everything about earlier runs.
    pub fn forget(&mut self) {
        self.inputs.clone_from(&self.initial);
        self.outputs.fill(None);
        self.counters = EngineCounters::default();
    }

    /// Execute the slot at time 0 with the present inputs, after a reset if the
    /// engine has run before. `out` receives the outputs that are not what they
    /// were.
    pub fn start(&mut self, out: &mut Vec<Change>) -> Result<(), Error> {
        if self.started {
            self.engine.reset().map_err(|e| self.failed(0, e))?;
        }
        (self.started, self.running) = (true, true);
        (self.now, self.next, self.still) = (0, NEVER, 0);
        self.sampled = 0;
        self.next_sample = self.sample_time();
        (self.disturbed, self.finished) = (false, None);
        self.inbox.clear();
        let before = std::mem::replace(&mut self.outputs, vec![None; self.signals.len()]);
        let inputs = (0..).zip(&self.signals).zip(&self.inputs).filter(|((_, s), _)| s.fed);
        let inputs: Vec<Change> = inputs.map(|((id, _), &value)| Change { id, value }).collect();
        self.raw.clear();
        let r = self.engine.start(&inputs, &mut self.raw).map_err(|e| self.failed(0, e))?;
        if r.tick != 0 {
            return Err(self.broken(0, format!("starting it took until {}", show(r.tick))));
        }
        let mut all = Vec::new();
        self.accept(r, true, &mut all)?;
        let silent = self.signals.iter().zip(&self.outputs).position(|(s, v)| s.used && v.is_none());
        if let Some(id) = silent {
            let message = format!("it did not say what '{}' is when it was started", self.signals[id].name);
            return Err(self.broken(0, message));
        }
        out.extend(all.into_iter().filter(|c| before[c.id as usize] != Some(c.value)));
        Ok(())
    }

    /// Let the engine run on by itself to `limit` or to its next output change.
    pub fn advance(&mut self, limit: Tick, out: &mut Vec<Change>) -> Result<(), Error> {
        let limit = limit.next_multiple_of(self.unit);
        debug_assert!(limit > self.now && self.due() >= limit);
        self.counters.advances += 1;
        let from = self.now;
        let r = self.engine.advance(limit, &mut self.raw).map_err(|e| self.failed(from, e))?;
        let silent = self.raw.is_empty();
        if r.tick < from || r.tick > limit {
            let [from, limit, at] = [from, limit, r.tick].map(show);
            let message = format!("asked to run from {from} to {limit}, it stopped at {at}");
            return Err(self.broken(self.now, message));
        }
        if silent && !r.finished && r.tick != limit {
            let message = format!("it stopped at {} without an output change, before {}", show(r.tick), show(limit));
            return Err(self.broken(r.tick, message));
        }
        if self.lookahead && r.tick < self.next && (!silent || r.finished) {
            // Others may have relied on that and run on already.
            let message = format!("it had announced nothing before {}", show(self.next));
            return Err(self.broken(r.tick, message));
        }
        self.still = if r.tick == from { self.still + 1 } else { 0 };
        if self.still > MAX_STILL {
            return Err(self.broken(from, format!("it has reported {MAX_STILL} changes in a row at this one time")));
        }
        // Without a change it stands before the slot at `limit`.
        self.accept(r, !silent, out)
    }

    /// Take the inputs that are due at `t` out of the inbox and put them in order.
    /// Returns in how many parts the engine is to be told of them, one after the
    /// other. If there are none, that is one empty part. If `first`, what others do
    /// at `t` stays in the inbox. `races` receives the names of inputs that arrive
    /// together but in different phases.
    pub fn collect(&mut self, t: Tick, first: bool, races: &mut Vec<String>) -> usize {
        debug_assert!(self.now <= t && self.wake() >= t, "{}: called at the wrong time", self.name);
        while self.next_sample <= t {
            self.sampled += 1;
            self.next_sample = self.sample_time();
        }
        let mut arrivals = std::mem::take(&mut self.arrivals);
        self.inbox.retain(|a| {
            let later = a.due != t || a.waits(t, first);
            if !later {
                arrivals.push(*a);
            }
            later
        });
        self.disturbed |= !arrivals.is_empty();
        self.given.clear();
        self.ends.clear();
        if arrivals.len() < 2 {
            self.given.extend(arrivals.iter().map(|a| a.change));
            self.ends.push(self.given.len());
        } else {
            self.put_in_order(&mut arrivals, races);
        }
        arrivals.clear();
        self.arrivals = arrivals;
        self.ends.len()
    }

    fn put_in_order(&mut self, arrivals: &mut [Arrival], races: &mut Vec<String>) {
        // Several events may fall into one time unit of the engine. It is told of them
        // one after the other.
        let first = arrivals.iter().map(|a| a.at).min().unwrap_or(0);
        for a in arrivals.iter_mut().filter(|a| a.cause == Cause::Reading) {
            a.at = first;
        }
        arrivals.sort_by_key(|a| a.at);
        let mut rest = arrivals;
        while !rest.is_empty() {
            // An input that changes twice is handed over twice, so that the engine sees
            // both edges.
            self.batch += 1;
            let (at, batch, seen) = (rest[0].at, self.batch, &mut self.seen);
            let mut again = |a: &Arrival| std::mem::replace(&mut seen[a.change.id as usize], batch) == batch;
            let end = rest.iter().position(|a| a.at != at || again(a)).unwrap_or(rest.len());
            let (together, later) = rest.split_at_mut(end);
            let phase = |a: &Arrival| self.signals[a.change.id as usize].phase;
            together.sort_by_key(phase);
            let mut events = together.iter().filter(|a| a.cause != Cause::Reading);
            if events.next().is_some_and(|a| events.any(|b| phase(a) != phase(b))) {
                let names = together.iter().filter(|a| a.cause != Cause::Reading).map(|a| self.signal(a.change.id));
                races.push(names.collect::<Vec<_>>().join(", "));
            }
            for part in together.chunk_by(|a, b| phase(a) == phase(b)) {
                self.given.extend(part.iter().map(|a| a.change));
                self.ends.push(self.given.len());
            }
            rest = later;
        }
    }

    /// The inputs in one part of what was last collected.
    pub fn part(&self, k: usize) -> &[Change] {
        part_of(&self.given, &self.ends, k)
    }

    /// Hand over this part of the inputs collected and execute the slot at `t`.
    pub fn exchange(&mut self, t: Tick, part: usize, out: &mut Vec<Change>) -> Result<(), Error> {
        self.counters.exchanges += 1;
        let inputs = part_of(&self.given, &self.ends, part);
        let r = self.engine.exchange(t, inputs, &mut self.raw).map_err(|e| self.failed(t, e))?;
        if r.tick != t {
            return Err(self.broken(t, format!("asked for the slot at this time, it went to {}", show(r.tick))));
        }
        self.accept(r, true, out)
    }

    /// Check what the engine returned and take note of it. `done` says whether
    /// it has executed the slot at `r.tick`.
    fn accept(&mut self, r: Outcome, done: bool, out: &mut Vec<Change>) -> Result<(), Error> {
        if !r.tick.is_multiple_of(self.unit) {
            let message = format!("this is not a multiple of its unit of time, {}", show(self.unit));
            return Err(self.broken(r.tick, message));
        }
        for k in 0..self.raw.len() {
            let c = self.raw[k];
            let Some(s) = self.signals.get(c.id as usize) else {
                return Err(self.broken(r.tick, format!("it changed signal {}, which does not exist", c.id)));
            };
            let fits = matches!((s.kind, c.value), (Kind::Logic, Value::Logic(_)) | (Kind::Real, Value::Real(_)));
            if s.dir == Dir::In || !fits {
                let what = if fits { "is an input" } else { "is of the other kind" };
                return Err(self.broken(r.tick, format!("it set '{}', which {what}, to {}", s.name, c.value)));
            }
            let known = &mut self.outputs[c.id as usize];
            if *known != Some(c.value) {
                *known = Some(c.value);
                self.counters.changes += 1;
                out.push(c);
            }
        }
        self.raw.clear();
        (self.now, self.done) = (r.tick, done);
        self.next = NEVER;
        if r.finished {
            self.finished = Some(r.tick);
        } else if self.lookahead {
            if r.next_event < r.tick || (r.next_event == r.tick && done) {
                let message = format!("it announces an event at {}, which is over", show(r.next_event));
                return Err(self.broken(r.tick, message));
            }
            if r.next_event != NEVER && !r.next_event.is_multiple_of(self.unit) {
                let [event, unit] = [r.next_event, self.unit].map(show);
                let why = format!("which is not a multiple of its unit of time, {unit}");
                return Err(self.broken(r.tick, format!("it announces an event at {event}, {why}")));
            }
            self.next = r.next_event;
        }
        Ok(())
    }

    /// Tell the engine that the simulation is over.
    pub fn finish(&mut self) -> Result<(), Error> {
        if std::mem::replace(&mut self.running, false) {
            self.engine.finish().map_err(|e| self.failed(self.now, e))?;
        }
        Ok(())
    }

    /// Find the nodes behind probes opened since the last call.
    pub fn resolve_probes(&mut self, circuit: &Circuit) -> Result<(), Error> {
        let Some(probes) = &self.probes else { return Ok(()) };
        for k in self.probed.len()..probes.len() {
            let name = probes.name(k);
            let Some(node) = circuit.find_node(&name) else {
                let message = format!("{} asks for the voltage of '{name}', which is not a node", self.name);
                return Err(Error::Setup(message));
            };
            self.probed.push(node);
        }
        Ok(())
    }
    /// Give the probes the voltages `x`.
    pub fn refresh_probes(&self, x: &[f64]) {
        if let Some(probes) = &self.probes {
            for (k, &node) in self.probed.iter().enumerate() {
                probes.set(k, x[node as usize]);
            }
        }
    }

    // An engine that has gone wrong is left alone from then on.
    fn failed(&mut self, time: Tick, source: EngineError) -> Error {
        self.running = false;
        Error::Engine { engine: self.name.clone(), time, source }
    }
    fn broken(&mut self, time: Tick, message: String) -> Error {
        self.running = false;
        Error::Protocol { engine: self.name.clone(), time, message }
    }
}

/// Part `k` of `all`, given where each part ends.
fn part_of<'a>(all: &'a [Change], ends: &[usize], k: usize) -> &'a [Change] {
    &all[if k == 0 { 0 } else { ends[k - 1] }..ends[k]]
}
