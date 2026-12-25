/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Digital behaviour written in Rust, for small blocks that do not deserve a
//! simulator of their own, and for tests.

use crate::engine::{Change, CosimEngine, Dir, EngineError, EngineInfo, Kind, Logic, Outcome, Port, Value};
use crate::time::{Tick, NEVER};

/// A block that acts at certain moments and does nothing in between. A clone of
/// it is kept for starting again.
pub trait Model: Clone {
    fn ports(&self) -> Vec<Port>;
    /// Called at time 0, whenever inputs change, and when the time given to
    /// [`Pins::wake_at`] has come.
    fn act(&mut self, pins: &mut Pins);
}

/// The signals of a [`Model`] during one call, numbered as in [`Change::id`].
#[derive(Clone, Debug)]
pub struct Pins {
    now: Tick,
    first: bool,
    dirs: Vec<Dir>,
    /// What arrives at the inputs, and what did before the present call.
    arriving: Vec<Value>,
    before: Vec<Value>,
    /// What the model drives. For a bidirectional signal this is not what
    /// arrives there.
    driven: Vec<Value>,
    wake: Tick,
    finished: bool,
}

impl Pins {
    fn new(ports: &[Port]) -> Pins {
        let signals = ports.iter().flat_map(|p| std::iter::repeat_n((p.dir, p.kind), p.width as usize));
        let (dirs, kinds): (Vec<Dir>, Vec<Kind>) = signals.unzip();
        let rest = |dir: &Dir, kind: &Kind| match (kind, dir) {
            (Kind::Real, _) => Value::Real(0.0),
            (Kind::Logic, Dir::InOut) => Value::Logic(Logic::Z),
            (Kind::Logic, _) => Value::Logic(Logic::L0),
        };
        let driven: Vec<Value> = dirs.iter().zip(&kinds).map(|(d, k)| rest(d, k)).collect();
        let (arriving, before) = (driven.clone(), driven.clone());
        Pins { now: 0, first: true, dirs, arriving, before, driven, wake: NEVER, finished: false }
    }

    pub fn now(&self) -> Tick {
        self.now
    }
    /// Whether this is the call at time 0, when nothing has changed yet.
    pub fn first(&self) -> bool {
        self.first
    }
    /// The value arriving at an input, or driven on an output.
    pub fn get(&self, id: u32) -> Value {
        match self.dirs[id as usize] {
            Dir::Out => self.driven[id as usize],
            _ => self.arriving[id as usize],
        }
    }
    pub fn logic(&self, id: u32) -> Logic {
        match self.get(id) {
            Value::Logic(v) => v,
            Value::Real(_) => panic!("signal {id} is not digital"),
        }
    }
    /// Whether the signal is 1.
    pub fn high(&self, id: u32) -> bool {
        self.logic(id) == Logic::L1
    }
    pub fn real(&self, id: u32) -> f64 {
        match self.get(id) {
            Value::Real(v) => v,
            Value::Logic(_) => panic!("signal {id} is not a real number"),
        }
    }
    /// Whether an input has changed just now.
    pub fn changed(&self, id: u32) -> bool {
        self.arriving[id as usize] != self.before[id as usize]
    }
    pub fn rose(&self, id: u32) -> bool {
        self.changed(id) && self.high(id)
    }
    pub fn fell(&self, id: u32) -> bool {
        self.changed(id) && self.logic(id) == Logic::L0
    }
    pub fn set(&mut self, id: u32, v: impl Into<Logic>) {
        self.driven[id as usize] = Value::Logic(v.into());
    }
    pub fn set_real(&mut self, id: u32, v: f64) {
        self.driven[id as usize] = Value::Real(v);
    }
    /// Read the `width` signals from `msb` on as a binary number.
    pub fn word(&self, msb: u32, width: u32) -> u64 {
        (0..width).fold(0, |n, k| n << 1 | self.high(msb + k) as u64)
    }
    pub fn set_word(&mut self, msb: u32, width: u32, n: u64) {
        for k in 0..width {
            self.set(msb + k, n >> (width - 1 - k) & 1 == 1);
        }
    }
    /// Call the model at this time even if no input changes. Replaces the last
    /// such wish.
    pub fn wake_at(&mut self, t: Tick) {
        assert!(t > self.now, "the model wants to act at {t}, but it is already {}", self.now);
        self.wake = t;
    }
    /// End the whole simulation at this moment, as `$finish` does.
    pub fn finish(&mut self) {
        self.finished = true;
    }
}

/// Runs a [`Model`] as an engine that looks ahead.
pub struct Native<M> {
    fresh: M,
    model: M,
    info: EngineInfo,
    pins: Pins,
    /// Outputs as last reported.
    reported: Vec<Value>,
}

impl<M: Model> Native<M> {
    pub fn new(model: M) -> Native<M> {
        Native::with_precision(model, 1)
    }
    /// A model whose time unit is `precision` ticks.
    pub fn with_precision(model: M, precision: Tick) -> Native<M> {
        let ports = model.ports();
        let pins = Pins::new(&ports);
        Native {
            fresh: model.clone(),
            model,
            info: EngineInfo { ports, precision, lookahead: true, resettable: true, four_state: true },
            reported: pins.driven.clone(),
            pins,
        }
    }

    fn act(&mut self, t: Tick, inputs: &[Change], out: &mut Vec<Change>) -> Outcome {
        let p = &mut self.pins;
        p.now = t;
        p.before.copy_from_slice(&p.arriving);
        for c in inputs {
            p.arriving[c.id as usize] = c.value;
        }
        if p.first {
            // Initial values have been there all along.
            p.before.copy_from_slice(&p.arriving);
        }
        if p.wake <= t {
            p.wake = NEVER;
        }
        self.model.act(&mut self.pins);
        for (id, &v) in self.pins.driven.iter().enumerate() {
            if self.pins.dirs[id] != Dir::In && (self.pins.first || v != self.reported[id]) {
                self.reported[id] = v;
                out.push(Change { id: id as u32, value: v });
            }
        }
        self.pins.first = false;
        Outcome { tick: t, next_event: self.pins.wake, finished: self.pins.finished }
    }
}

impl<M: Model> CosimEngine for Native<M> {
    fn info(&self) -> &EngineInfo {
        &self.info
    }
    fn start(&mut self, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        Ok(self.act(0, inputs, out))
    }
    fn advance(&mut self, limit: Tick, out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        let before = out.len();
        while self.pins.wake < limit {
            let r = self.act(self.pins.wake, &[], out);
            if out.len() > before || r.finished {
                return Ok(r);
            }
        }
        Ok(Outcome::at(limit, self.pins.wake))
    }
    fn exchange(&mut self, t: Tick, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        if inputs.is_empty() && self.pins.wake > t {
            return Ok(Outcome::at(t, self.pins.wake)); // no reason to call the model
        }
        Ok(self.act(t, inputs, out))
    }
    fn reset(&mut self) -> Result<(), EngineError> {
        self.model = self.fresh.clone();
        self.pins = Pins::new(&self.info.ports);
        self.reported.clone_from(&self.pins.driven);
        Ok(())
    }
}
