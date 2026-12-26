/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Connecting digital engines to a circuit.

use crate::drive::{D2a, Driver, StageBuilder};
use crate::engine::{CosimEngine, Dir, Kind, Logic, Value};
use crate::error::Error;
use crate::kernel::{Cosim, Counters, Reading, Sink};
use crate::pace::Pace;
use crate::partner::Partner;
use crate::sense::{A2d, Comparator, Rail, Sum};
use crate::time::{seconds, show, tick_at, Tick, LATEST};
use sumac_circuit::{Circuit, Device, NodeId};
use sumac_device::DeviceBuilder;
use sumac_engine::Simulator;
use sumac_num::math::usual_rounding;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EngineId(pub(crate) usize);

/// When an engine runs relative to the analog side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sync {
    /// After the analog side has solved a step and before it commits it. Events
    /// inside the engine cost the analog side nothing. If one changes an output,
    /// the step is solved again up to that moment.
    Speculative,
    /// The analog side stops at every event of the engine. Better for a clock
    /// generator, whose every event changes an output, and necessary for
    /// engines that read analog values.
    Breakpoint,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// How exactly the time of a threshold crossing is found, in seconds. An
    /// engine hears of a crossing at most this long after it, or one unit of its
    /// own time if that is longer. Usually it is about half as long. With the
    /// default of 10 fs it varies by about 1 fs, so it acts as a delay rather than
    /// as jitter; with 100 fs and more it can vary by half of this. Going from
    /// 100 fs to 10 fs costs at most one more solution of a step per crossing. The
    /// voltage itself is only as exact as the solver.
    pub tolerance: f64,
    /// Shortest edge of a digital output in seconds. Faster ones are slowed down
    /// to this, because the analog side must never see a jump.
    pub shortest_edge: f64,
    /// Engines that cannot look ahead have to be run to find out what they do.
    /// With two of them, one always runs too far. Setting this allows them to
    /// run ahead of each other by this many seconds: inputs may then arrive late
    /// by as much and one unit of time of the engine, which [`crate::Counters`]
    /// reports.
    pub quantum: Option<f64>,
    /// Keep a list of all digital events: see [`Cosim::events`].
    pub record: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { tolerance: 10e-15, shortest_edge: 1e-12, quantum: None, record: false }
    }
}

/// A circuit, digital engines, and what connects them.
///
/// Signals are named as in Verilog: `clk`, or `count[3]` for one signal of a
/// wider port. Every input needs exactly one source. Outputs may be left open, but
/// engines need not report those: see [`Setup::watch`].
pub struct Setup {
    circuit: Circuit,
    pub settings: Settings,
    partners: Vec<Partner>,
    syncs: Vec<Option<Sync>>,
    comparators: Vec<Comparator>,
    readings: Vec<Reading>,
    drivers: Vec<Driver>,
    /// For each engine and signal: where an output goes.
    routes: Vec<Vec<Vec<Sink>>>,
    warnings: Vec<String>,
}

impl Setup {
    pub fn new(circuit: Circuit) -> Setup {
        Setup {
            circuit,
            settings: Settings::default(),
            partners: Vec::new(),
            syncs: Vec::new(),
            comparators: Vec::new(),
            readings: Vec::new(),
            drivers: Vec::new(),
            routes: Vec::new(),
            warnings: Vec::new(),
        }
    }

    /// Add an engine. The name appears in messages and in the names of the
    /// devices that connect it.
    pub fn engine(&mut self, name: &str, engine: impl CosimEngine + 'static) -> Result<EngineId, Error> {
        self.boxed_engine(name, Box::new(engine))
    }
    pub fn boxed_engine(&mut self, name: &str, engine: Box<dyn CosimEngine>) -> Result<EngineId, Error> {
        if self.partners.iter().any(|p| p.name == name) {
            return Err(Error::Setup(format!("there are two engines called '{name}'")));
        }
        let partner = Partner::new(name.to_string(), engine)?;
        self.routes.push(vec![Vec::new(); partner.signals.len()]);
        self.partners.push(partner);
        self.syncs.push(None);
        Ok(EngineId(self.partners.len() - 1))
    }

    /// Whether an engine can say when it will next do something.
    pub fn looks_ahead(&self, engine: EngineId) -> bool {
        self.partners[engine.0].lookahead
    }

    /// Choose when an engine runs. Without this it is `Breakpoint` for engines
    /// that read analog values and `Speculative` for all others.
    pub fn sync(&mut self, engine: EngineId, sync: Sync) {
        self.syncs[engine.0] = Some(sync);
    }

    /// Hand over the real inputs of an engine at these times, given in seconds.
    /// Engines that cannot look ahead need this, because nobody knows when they
    /// will use the values. Each time is rounded up to the engine's unit of time.
    pub fn sample(&mut self, engine: EngineId, first: f64, interval: f64) -> Result<(), Error> {
        let p = &mut self.partners[engine.0];
        let range = seconds(1)..seconds(LATEST);
        if !(first == 0.0 || range.contains(&first)) || !range.contains(&interval) {
            return Err(Error::Setup(format!("{}: cannot sample every {interval} s from {first} s on", p.name)));
        }
        if tick_at(interval) < p.unit {
            let why = format!("its unit of time is {}", show(p.unit));
            return Err(Error::Setup(format!("{}: cannot sample every {interval} s; {why}", p.name)));
        }
        p.samples = Some((first, interval));
        Ok(())
    }

    /// Let a node voltage control a digital input.
    pub fn input(&mut self, engine: EngineId, signal: &str, a: A2d) -> Result<(), Error> {
        let id = self.feed(engine, signal, Kind::Logic)?;
        let partner = &mut self.partners[engine.0];
        let name = partner.signal(id);
        if !(a.v_il.is_finite() && a.v_ih.is_finite() && a.v_il <= a.v_ih) {
            return Err(Error::Setup(format!("{name}: thresholds {} and {} are not in order", a.v_il, a.v_ih)));
        }
        if !a.initial.is_known() && !partner.four_state {
            return Err(Error::Setup(format!("{name}: {} knows no {:?}", partner.name, a.initial)));
        }
        if a.v_il == a.v_ih {
            self.warnings.push(format!("{name} has no hysteresis: a slow or noisy voltage may switch it many times"));
        }
        partner.initial[id as usize] = Value::Logic(a.initial);
        for node in [Rail::Node(a.node), Rail::Node(a.reference), a.rails.low, a.rails.high] {
            self.exists(node, &name)?;
        }
        let unit = self.partners[engine.0].unit;
        self.comparators.push(Comparator::new(&a, engine.0, id, unit));
        Ok(())
    }

    /// Give a real input the voltage `v(p) - v(n)`. It is updated whenever the
    /// engine runs.
    pub fn real_input(&mut self, engine: EngineId, signal: &str, p: NodeId, n: NodeId) -> Result<(), Error> {
        let id = self.feed(engine, signal, Kind::Real)?;
        let name = self.partners[engine.0].signal(id);
        for node in [p, n] {
            self.exists(Rail::Node(node), &name)?;
        }
        self.readings.push(Reading { partner: engine.0, id, voltage: Sum::difference(p, n) });
        Ok(())
    }

    /// Give an input a constant value.
    pub fn tie(&mut self, engine: EngineId, signal: &str, value: Value) -> Result<(), Error> {
        let kind = if matches!(value, Value::Real(_)) { Kind::Real } else { Kind::Logic };
        let id = self.feed(engine, signal, kind)?;
        let partner = &mut self.partners[engine.0];
        if matches!(value, Value::Logic(v) if !v.is_known() && !partner.four_state) {
            return Err(Error::Setup(format!("{}: {} knows no {value}", partner.signal(id), partner.name)));
        }
        partner.initial[id as usize] = value;
        Ok(())
    }

    /// Connect an output to an input without anything analog in between.
    /// `unknown` is what the input sees instead of `X` and `Z`; it is required
    /// if the receiving engine knows only 0 and 1 and the sending one may produce
    /// others.
    pub fn wire(
        &mut self,
        from: (EngineId, &str),
        to: (EngineId, &str),
        unknown: Option<Logic>,
    ) -> Result<(), Error> {
        let (id, kind) = self.source(from.0, from.1)?;
        let target = self.feed(to.0, to.1, kind)?;
        let (sender, receiver) = (&self.partners[from.0 .0], &self.partners[to.0 .0]);
        if kind == Kind::Logic && sender.four_state && !receiver.four_state && unknown.is_none() {
            return Err(Error::Setup(format!(
                "{} may be X or Z, which {} does not know; say what {} should see instead",
                sender.signal(id),
                receiver.name,
                receiver.signal(target)
            )));
        }
        self.routes[from.0 .0][id as usize].push(Sink::Input { partner: to.0 .0, id: target, unknown });
        for e in [from.0, to.0] {
            self.partners[e.0].linked = true;
        }
        Ok(())
    }

    /// Let a digital output drive a node.
    pub fn output(&mut self, engine: EngineId, signal: &str, d: D2a) -> Result<(), Error> {
        let (id, _) = self.source(engine, signal)?;
        let name = self.partners[engine.0].signal(id);
        for node in [Rail::Node(d.node), d.rails.low, d.rails.high] {
            self.exists(node, &name)?;
        }
        let sinks = &mut self.routes[engine.0][id as usize];
        // One output may drive several nodes, for example at different levels.
        let count = sinks.iter().filter(|s| matches!(s, Sink::Driver(_))).count();
        let label = if count == 0 { name.clone() } else { format!("{name}#{count}") };
        let driver = Driver::new(&d, name.clone(), &label, engine.0, &mut self.circuit);
        sinks.push(Sink::Driver(self.drivers.len()));
        self.drivers.push(driver.map_err(|e| Error::Setup(format!("{name}: {e}")))?);
        Ok(())
    }

    /// Follow an output that is connected to nothing, so that [`Cosim::value`] and
    /// [`Cosim::events`] know about it.
    pub fn watch(&mut self, engine: EngineId, signal: &str) -> Result<(), Error> {
        self.source(engine, signal).map(|_| ())
    }

    /// The input called `signal`, now marked as connected.
    fn feed(&mut self, engine: EngineId, signal: &str, kind: Kind) -> Result<u32, Error> {
        let p = &mut self.partners[engine.0];
        let id = p.find(signal)?;
        let name = p.signal(id);
        let s = &mut p.signals[id as usize];
        if s.dir == Dir::Out {
            return Err(Error::Setup(format!("{name} is an output")));
        }
        if s.kind != kind {
            return Err(Error::Setup(format!("{name} is {:?}, not {kind:?}", s.kind)));
        }
        if std::mem::replace(&mut s.fed, true) {
            return Err(Error::Setup(format!("{name} is connected twice")));
        }
        Ok(id)
    }
    /// The output called `signal`, now marked as used.
    fn source(&mut self, engine: EngineId, signal: &str) -> Result<(u32, Kind), Error> {
        let p = &mut self.partners[engine.0];
        let id = p.find(signal)?;
        let s = &mut p.signals[id as usize];
        if s.dir == Dir::In {
            return Err(Error::Setup(format!("{} is an input", p.signal(id))));
        }
        s.used = true;
        Ok((id, s.kind))
    }
    fn exists(&self, r: Rail, name: &str) -> Result<(), Error> {
        match r {
            Rail::Node(n) if n as usize >= self.circuit.node_count() => {
                Err(Error::Setup(format!("{name}: the circuit has no node number {n}")))
            }
            Rail::Volts(v) if !v.is_finite() => Err(Error::Setup(format!("{name}: a supply of {v} V"))),
            _ => Ok(()),
        }
    }

    /// Check that everything is connected and turn the circuit into equations.
    /// `builders` provide its devices, as for [`Simulator::new`].
    pub fn build(mut self, builders: &[&dyn DeviceBuilder]) -> Result<Cosim, Error> {
        usual_rounding().map_err(Error::Rounding)?;
        let ticks = |what: &str, v: f64, least: Tick| {
            if !(v >= seconds(least) && v <= seconds(LATEST)) {
                return Err(Error::Setup(format!("a {what} of {v} s is outside {} to {}", show(least), show(LATEST))));
            }
            Ok(tick_at(v))
        };
        ticks("crossing tolerance", self.settings.tolerance, 1)?;
        ticks("shortest edge", self.settings.shortest_edge, 1)?;
        let quantum = self.settings.quantum.map(|q| ticks("quantum", q, 1)).transpose()?;

        for (k, p) in self.partners.iter_mut().enumerate() {
            if let Some(id) = p.signals.iter().position(|s| s.dir == Dir::In && !s.fed) {
                return Err(Error::Setup(format!("{} is not connected; tie it to a value", p.signal(id as u32))));
            }
            let reads = self.readings.iter().any(|r| r.partner == k);
            p.needs_analog = reads || p.probes.is_some() || self.syncs[k] == Some(Sync::Breakpoint);
            let refuse = |why: &str| Err(Error::Setup(format!("{}: {why}", p.name)));
            if reads && self.syncs[k] == Some(Sync::Speculative) {
                return refuse("an engine with real inputs cannot run ahead of the analog side");
            }
            if p.samples.is_some() && !reads {
                return refuse("there are no real inputs to sample");
            }
            if !p.lookahead {
                if self.syncs[k] == Some(Sync::Breakpoint) {
                    return refuse("the analog side cannot stop at its events, because it does not announce them");
                }
                if p.probes.is_some() {
                    return refuse("it reads node voltages by itself, but does not announce when");
                }
                if reads && p.samples.is_none() {
                    return refuse("it does not announce when it reads its real inputs; say when to sample them");
                }
            }
            if seconds(p.unit) > self.settings.tolerance {
                let (unit, tolerance) = (show(p.unit), show(tick_at(self.settings.tolerance)));
                self.warnings.push(format!(
                    "{} counts time in steps of {unit}, more than the crossing tolerance of {tolerance}: crossings are \
                     rounded up to its steps",
                    p.name
                ));
            }
            p.watch();
        }
        let blind: Vec<&str> = self.partners.iter().filter(|p| !p.lookahead).map(|p| p.name.as_str()).collect();
        if blind.len() > 1 && quantum.is_none() {
            return Err(Error::Setup(format!(
                "{} cannot say when they will next change something, so each would have to run before the others. \
                 Combine them in one engine, or accept a timing error by setting a quantum",
                blind.join(" and ")
            )));
        }
        let quantum = if blind.len() > 1 { quantum } else { None };

        let waves = |d: &Device| d.source.as_ref().is_some_and(|s| s.wave.is_some());
        let sources = (0..).zip(&self.circuit.devices).filter(|(_, d)| waves(d)).map(|(k, _)| k).collect();
        let mut all: Vec<&dyn DeviceBuilder> = vec![&StageBuilder];
        all.extend(builders);
        let sim = Simulator::new(self.circuit, &all).map_err(|source| Error::Analog { reached: 0, source })?;
        let wires = self.routes.iter().flatten().flatten().filter(|s| matches!(s, Sink::Input { .. })).count();
        Ok(Cosim {
            sim,
            partners: self.partners,
            bursts: vec![(0, 0); self.comparators.len()],
            comparators: self.comparators,
            readings: self.readings,
            drivers: self.drivers,
            routes: self.routes,
            wires,
            settings: self.settings,
            quantum,
            solved: false,
            tick: 0,
            stop: 0,
            pace: Pace::new(f64::INFINITY),
            sources,
            ended_by: None,
            effects: Vec::new(),
            counters: Counters::default(),
            setup_warnings: self.warnings.len(),
            warnings: self.warnings,
            events: Vec::new(),
            out: Vec::new(),
            changes: Vec::new(),
        })
    }
}
