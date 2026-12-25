/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What a digital simulator, or any other program that runs alongside the
//! circuit, has to offer.
//!
//! The analog side can try a time step and take it back. A digital simulator
//! cannot: once it has run to a certain time, it stays there. So the kernel
//! never asks an engine to undo anything. It uses two requests only:
//!
//! * [`CosimEngine::advance`]: run on, but stop as soon as an output changes.
//! * [`CosimEngine::exchange`]: take new input values at a given time.
//!
//! An engine works through *slots*: the moments at which something happens in
//! it. Within a slot it settles completely, however many internal steps that
//! takes. Its time never decreases.

use crate::time::{Tick, NEVER};
use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

/// Value of a digital signal. The numbers are those of the Verilog programming
/// interface: the low bit is `aval`, the high bit `bval`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Logic {
    L0 = 0,
    L1 = 1,
    /// Not driven.
    Z = 2,
    /// Unknown.
    X = 3,
}

impl Logic {
    pub fn from_code(code: u32) -> Option<Logic> {
        [Logic::L0, Logic::L1, Logic::Z, Logic::X].into_iter().find(|&v| v as u32 == code)
    }
    /// Whether this is 0 or 1.
    pub fn is_known(self) -> bool {
        matches!(self, Logic::L0 | Logic::L1)
    }
}

impl From<bool> for Logic {
    fn from(b: bool) -> Logic {
        if b {
            Logic::L1
        } else {
            Logic::L0
        }
    }
}

/// What a signal carries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Logic(Logic),
    Real(f64),
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Logic(Logic::L0) => f.write_str("0"),
            Value::Logic(Logic::L1) => f.write_str("1"),
            Value::Logic(v) => write!(f, "{v:?}"),
            Value::Real(v) => write!(f, "{v}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    In,
    Out,
    InOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Logic,
    Real,
}

/// A port of the digital model. A port of width 1 has the signal `name`, a wider
/// one the signals `name[width-1]` down to `name[0]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub name: String,
    pub dir: Dir,
    pub kind: Kind,
    pub width: u32,
    /// Inputs that change at the same moment are applied in the order of their
    /// phases, lowest first. With data in phase 0 and the clock in phase 1, a
    /// flip-flop samples the new data; the other way round, the old.
    pub phase: u32,
}

impl Port {
    pub fn new(name: impl Into<String>, dir: Dir, kind: Kind, width: u32) -> Port {
        Port { name: name.into(), dir, kind, width, phase: 0 }
    }
    pub fn input(name: impl Into<String>, width: u32) -> Port {
        Port::new(name, Dir::In, Kind::Logic, width)
    }
    pub fn output(name: impl Into<String>, width: u32) -> Port {
        Port::new(name, Dir::Out, Kind::Logic, width)
    }
    pub fn real_input(name: impl Into<String>) -> Port {
        Port::new(name, Dir::In, Kind::Real, 1)
    }
    pub fn real_output(name: impl Into<String>) -> Port {
        Port::new(name, Dir::Out, Kind::Real, 1)
    }
    pub fn phase(mut self, phase: u32) -> Port {
        self.phase = phase;
        self
    }
}

/// A new value of one signal. `id` counts the signals of all ports, logic and
/// real together, in the order of [`EngineInfo::ports`] and starting with the
/// most significant bit of each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Change {
    pub id: u32,
    pub value: Value,
}

impl Change {
    pub fn logic(id: u32, value: impl Into<Logic>) -> Change {
        Change { id, value: Value::Logic(value.into()) }
    }
    pub fn real(id: u32, value: f64) -> Change {
        Change { id, value: Value::Real(value) }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineInfo {
    pub ports: Vec<Port>,
    /// The engine's own unit of time, in ticks. All times it is given and all it
    /// returns are multiples of this.
    pub precision: Tick,
    /// The engine can say when it will next do something by itself, see
    /// [`Outcome::next_event`]. Engines that cannot have to be run to find out,
    /// so only one of them can take part in an exact simulation.
    pub lookahead: bool,
    /// [`CosimEngine::reset`] works.
    pub resettable: bool,
    /// Inputs may be `X` or `Z`.
    pub four_state: bool,
}

/// Where a request left the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// Every slot before this has been executed, and none after it.
    pub tick: Tick,
    /// The next slot still to be executed if no input changes, or [`NEVER`]. An
    /// early estimate is allowed, a late one is not: no output may change before
    /// this time. Ignored for engines without lookahead.
    pub next_event: Tick,
    /// The model has ended the simulation, as `$finish` does.
    pub finished: bool,
}

impl Outcome {
    pub fn at(tick: Tick, next_event: Tick) -> Outcome {
        Outcome { tick, next_event, finished: false }
    }
    /// For engines that cannot look ahead.
    pub fn blind(tick: Tick) -> Outcome {
        Outcome::at(tick, NEVER)
    }
}

/// Why an engine could not do what it was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineError {
    /// The engine does not have this ability.
    Unsupported(&'static str),
    /// The model or its simulator failed; the text is theirs.
    Failed(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngineError::Unsupported(what) => write!(f, "{what} is not supported"),
            EngineError::Failed(why) => f.write_str(why),
        }
    }
}
impl std::error::Error for EngineError {}

/// One digital simulator with its model. The kernel calls it from one thread.
///
/// Results are appended to `out`. After [`CosimEngine::start`] that is the value
/// of every output, later only of those that changed.
pub trait CosimEngine {
    fn info(&self) -> &EngineInfo;

    /// Execute the slot at time 0 with these values on all inputs. They have
    /// been there all along: this is not a signal edge.
    fn start(&mut self, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError>;

    /// Execute slots before `limit`, in order. Stop after the first one in which
    /// an output changes and return its time; otherwise return `limit`.
    ///
    /// An engine that cannot look ahead may stop within the slot at `limit` and
    /// report changes there.
    fn advance(&mut self, limit: Tick, out: &mut Vec<Change>) -> Result<Outcome, EngineError>;

    /// Apply inputs at time `t` and execute the slot at `t` completely,
    /// including whatever the model itself had planned for it. There is no
    /// unexecuted slot before `t`. May be called again for the same `t`, and with
    /// no inputs, only to have the slot executed.
    fn exchange(&mut self, t: Tick, inputs: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError>;

    /// Only these outputs are connected to anything. The engine need not stop
    /// for the others, nor report them.
    fn watch(&mut self, _outputs: &[u32]) {}

    /// Go back to the state before `start`.
    fn reset(&mut self) -> Result<(), EngineError> {
        Err(EngineError::Unsupported("starting again"))
    }
    /// Write the complete state, for `restore`.
    fn save(&mut self, _to: &mut dyn std::io::Write) -> Result<(), EngineError> {
        Err(EngineError::Unsupported("saving the state"))
    }
    fn restore(&mut self, _from: &mut dyn std::io::Read) -> Result<(), EngineError> {
        Err(EngineError::Unsupported("restoring a saved state"))
    }
    /// The simulation is over, or something else in it has failed: run whatever the
    /// model does last.
    fn finish(&mut self) -> Result<(), EngineError> {
        Ok(())
    }

    /// Analog voltages the engine looks up by itself, if it does.
    fn probes(&self) -> Option<Rc<Probes>> {
        None
    }
}

/// Analog node voltages that an engine reads whenever it likes, without having
/// an input for them. Values are those at the committed analog time, so such an
/// engine only runs when the analog side has reached the time of its events.
#[derive(Debug, Default)]
pub struct Probes {
    nodes: RefCell<Vec<(String, Option<f64>)>>,
}

impl Probes {
    /// A number for this node. Open all nodes before the engine starts: one that
    /// is opened later has no value until the next analog step.
    pub fn open(&self, node: &str) -> usize {
        let mut nodes = self.nodes.borrow_mut();
        nodes.iter().position(|n| n.0 == node).unwrap_or_else(|| {
            nodes.push((node.to_string(), None));
            nodes.len() - 1
        })
    }
    /// The voltage of a node; 0 as long as there is no operating point. `None` if
    /// there is no such number, or no value yet.
    pub fn read(&self, probe: usize) -> Option<f64> {
        self.nodes.borrow().get(probe)?.1
    }
    pub(crate) fn len(&self) -> usize {
        self.nodes.borrow().len()
    }
    pub(crate) fn name(&self, probe: usize) -> String {
        self.nodes.borrow()[probe].0.clone()
    }
    pub(crate) fn set(&self, probe: usize, value: f64) {
        self.nodes.borrow_mut()[probe].1 = Some(value);
    }
}
