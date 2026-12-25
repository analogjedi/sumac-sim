/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Circuits and small digital models shared by the tests.
#![allow(dead_code)]

use sumac_circuit::{Circuit, Device, DeviceId, Kind, NodeId, Source, Wave, GROUND};
use sumac_cosim::{
    Change, Cosim, CosimEngine, EngineError, EngineInfo, Error, Logic, Model, Outcome, Pins, Port, Setup, Tick, Value,
    NEVER,
};
use sumac_engine::TranSpec;
use std::cell::RefCell;
use std::rc::Rc;

pub fn spec(step: f64, stop: f64) -> TranSpec {
    TranSpec { step, stop, max_step: None, uic: false }
}

/// A circuit whose voltages are computed as exactly as the engine can.
pub fn exact(title: &str) -> Circuit {
    let mut c = Circuit::new(title);
    c.options.reltol = 1e-6;
    c.options.vntol = 1e-9;
    c.options.abstol = 1e-15;
    c
}

pub fn resistor(c: &mut Circuit, name: &str, p: NodeId, n: NodeId, r: f64) -> DeviceId {
    c.add(Device::new(name, Kind::Resistor, &[p, n]).with("r", r)).unwrap()
}
pub fn capacitor(c: &mut Circuit, name: &str, p: NodeId, n: NodeId, value: f64) -> DeviceId {
    c.add(Device::new(name, Kind::Capacitor, &[p, n]).with("c", value)).unwrap()
}
pub fn inductor(c: &mut Circuit, name: &str, p: NodeId, n: NodeId, value: f64) -> DeviceId {
    c.add(Device::new(name, Kind::Inductor, &[p, n]).with("l", value)).unwrap()
}
/// A voltage source between a node and ground.
pub fn voltage(c: &mut Circuit, name: &str, n: NodeId, source: Source) -> DeviceId {
    c.add(Device::new(name, Kind::VSource, &[n, GROUND]).with_source(source)).unwrap()
}
pub fn sine(offset: f64, amplitude: f64, freq: f64) -> Source {
    Source::wave(Wave::Sin { offset, amplitude, freq, delay: 0.0, damping: 0.0, phase: 0.0 })
}
pub fn points(p: &[(f64, f64)]) -> Source {
    Source::wave(Wave::Pwl { points: p.to_vec(), delay: 0.0, repeat_from: None })
}

/// Finish the setup with the basic devices.
pub fn build(s: Setup) -> Result<Cosim, Error> {
    s.build(&sumac_models::builders())
}

/// The zero of an increasing function in an interval, to the last bit.
pub fn zero_of(f: impl Fn(f64) -> f64, mut a: f64, mut b: f64) -> f64 {
    assert!(f(a) <= 0.0 && f(b) >= 0.0, "no sign change between {a} and {b}");
    loop {
        let m = 0.5 * (a + b);
        if m <= a || m >= b {
            return b;
        }
        if f(m) < 0.0 {
            a = m;
        } else {
            b = m;
        }
    }
}

/// Small, fast and the same everywhere.
#[derive(Clone)]
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    /// From `a` to `b`, evenly.
    pub fn between(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn chance(&mut self, p: f64) -> bool {
        self.between(0.0, 1.0) < p
    }
    pub fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len() as u64) as usize]
    }
}

pub type Log = Rc<RefCell<Vec<(Tick, Logic)>>>;

/// Notes when its input `a` changes, and what it was at the start.
#[derive(Clone, Default)]
pub struct Recorder {
    pub log: Log,
}

impl Model for Recorder {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("a", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        let mut log = self.log.borrow_mut();
        if pins.first() {
            log.clear();
        }
        if pins.first() || pins.changed(0) {
            log.push((pins.now(), pins.logic(0)));
        }
    }
}

/// `q = !a`, at once. Also notes its input.
#[derive(Clone, Default)]
pub struct Inverter {
    pub log: Log,
}

impl Model for Inverter {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("a", 1), Port::output("q", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        let mut log = self.log.borrow_mut();
        if pins.first() {
            log.clear();
        }
        log.push((pins.now(), pins.logic(0)));
        pins.set(1, !pins.high(0));
    }
}

/// Its output `q` takes given values at given times, the first of which is 0.
#[derive(Clone)]
pub struct Script(pub Vec<(Tick, Value)>);

impl Script {
    pub fn logic(steps: &[(Tick, Logic)]) -> Script {
        Script(steps.iter().map(|&(t, v)| (t, Value::Logic(v))).collect())
    }
}

impl Model for Script {
    fn ports(&self) -> Vec<Port> {
        vec![match self.0[0].1 {
            Value::Logic(_) => Port::output("q", 1),
            Value::Real(_) => Port::real_output("q"),
        }]
    }
    fn act(&mut self, pins: &mut Pins) {
        let (_, v) = self.0.remove(0);
        match v {
            Value::Logic(v) => pins.set(0, v),
            Value::Real(v) => pins.set_real(0, v),
        }
        pins.wake_at(self.0.first().map_or(NEVER, |s| s.0));
    }
}

/// An engine that claims other abilities than it has.
pub struct Claiming<E> {
    pub engine: E,
    pub info: EngineInfo,
}

impl<E: CosimEngine> Claiming<E> {
    pub fn new(engine: E, change: impl FnOnce(&mut EngineInfo)) -> Claiming<E> {
        let mut info = engine.info().clone();
        change(&mut info);
        Claiming { engine, info }
    }
}

impl<E: CosimEngine> CosimEngine for Claiming<E> {
    fn info(&self) -> &EngineInfo {
        &self.info
    }
    fn start(&mut self, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        self.engine.start(inputs, out)
    }
    fn advance(&mut self, limit: Tick, out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        self.engine.advance(limit, out)
    }
    fn exchange(&mut self, t: Tick, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        self.engine.exchange(t, inputs, out)
    }
    fn reset(&mut self) -> Result<(), EngineError> {
        assert!(self.info.resettable, "asked for what it cannot do");
        self.engine.reset()
    }
}

/// An engine that reports only the outputs it has been asked for, as those that
/// run a digital simulator do.
pub struct Terse<E> {
    engine: E,
    asked: Vec<u32>,
}

impl<E> Terse<E> {
    pub fn new(engine: E) -> Terse<E> {
        Terse { engine, asked: Vec::new() }
    }
}

impl<E: CosimEngine> CosimEngine for Terse<E> {
    fn info(&self) -> &EngineInfo {
        self.engine.info()
    }
    fn start(&mut self, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        self.engine.start(inputs, out)
    }
    fn advance(&mut self, limit: Tick, out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        loop {
            let r = self.engine.advance(limit, out)?;
            out.retain(|c| self.asked.contains(&c.id));
            if !out.is_empty() || r.finished || r.tick == limit {
                return Ok(r);
            }
        }
    }
    fn exchange(&mut self, t: Tick, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        let mut all = Vec::new();
        let r = self.engine.exchange(t, inputs, &mut all)?;
        out.extend(all.into_iter().filter(|c| self.asked.contains(&c.id)));
        Ok(r)
    }
    fn watch(&mut self, outputs: &[u32]) {
        self.asked = outputs.to_vec();
    }
    fn reset(&mut self) -> Result<(), EngineError> {
        self.engine.reset()
    }
}

/// An engine without lookahead that stops within the slot at the limit instead of
/// before it, as a module in a Verilog simulator does: it gets its turn when time
/// has already moved.
pub struct Eager<E>(pub E);

impl<E: CosimEngine> CosimEngine for Eager<E> {
    fn info(&self) -> &EngineInfo {
        self.0.info()
    }
    fn start(&mut self, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        self.0.start(inputs, out)
    }
    fn advance(&mut self, limit: Tick, out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        let before = out.len();
        let r = self.0.advance(limit, out)?;
        if out.len() > before || r.finished || r.tick < limit {
            return Ok(r);
        }
        self.0.exchange(limit, &[], out)
    }
    fn exchange(&mut self, t: Tick, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        self.0.exchange(t, inputs, out)
    }
    fn reset(&mut self) -> Result<(), EngineError> {
        self.0.reset()
    }
}
