/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Keeps digital simulators, and other programs that cannot go back in time, in
//! step with the analog engine.
//!
//! [`Setup`] connects a circuit to one or more engines, each of which implements
//! [`CosimEngine`]: a shared library with the C interface in
//! `include/sumac_cosim.h`, or a [`Model`] written in Rust. [`Cosim`] then runs
//! them together. The directory `cosim` makes such libraries from Verilog, Python
//! and SystemC. The only analysis so far is the transient one.
//!
//! What to expect of the result:
//!
//! * A threshold crossing reaches its engine within [`Settings::tolerance`] of
//!   the time at which the analog solution crosses, or within one unit of time of
//!   the engine if that is longer.
//! * An output change acts on the circuit from its exact time on, as a ramp.
//! * Nothing digital ever takes effect in the analog past, and an input that
//!   arrives late for any reason is counted in [`Counters::late_events`].
//! * The same run gives the same result, bit for bit.
//!
//! `docs/spec/cosim.md` describes the protocol and why these hold.

mod drive;
mod engine;
mod error;
mod kernel;
mod library;
mod model;
mod pace;
mod partner;
mod sense;
mod setup;
mod start;
mod time;

pub use drive::D2a;
pub use engine::{
    Change, CosimEngine, Dir, EngineError, EngineInfo, Kind, Logic, Outcome, Port, Probes, Value,
};
pub use error::Error;
pub use kernel::{Cosim, Counters, Event};
pub use library::{ffi, Library, LibraryOptions, LogSink, Severity};
pub use model::{Model, Native, Pins};
pub use partner::EngineCounters;
pub use sense::{A2d, Rail, Rails};
pub use setup::{EngineId, Settings, Setup, Sync};
pub use time::{seconds, show, tick_at, Tick, LATEST, NEVER};
