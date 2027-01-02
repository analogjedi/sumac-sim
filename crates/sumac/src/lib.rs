/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Load a netlist or build a circuit, simulate it, and keep the results.
//!
//! * [`Design`] is a circuit together with everything that may differ between
//!   runs of it: temperature, parameters, seed and solver settings.
//! * [`Design::run`] runs every analysis the circuit asks for and returns
//!   [`Plot`]s; [`Design::run_into`] streams them to a [`Sink`] instead, for
//!   example a [`raw::RawWriter`]. [`Design::run_controlled`] also reports
//!   progress and can be cancelled.
//! * [`Design::simulate`] does everything the netlist asks for: it runs the
//!   design once for each step of a sweep, and gives an [`Outcome`] with the
//!   plots, what was measured on them and what the netlist printed.
//! * [`Design::simulation`] gives a [`Simulation`] to step by hand, with
//!   sources controlled from outside.

#![forbid(unsafe_code)]

mod control;
mod cycle;
mod data;
mod design;
mod error;
pub mod raw;
mod run;
mod signals;
mod sim;

pub mod outcome;
mod pass;
mod sweep;
mod changes;
mod after;
mod session;
mod report;

pub use control::{same_file, Control, Inputs, Progress};
pub use cycle::{CycleSink, CycleSpec};
pub use data::{Memory, Plot, PlotInfo, PlotKind, Signal, Sink, Unit};
pub use design::{with_room, Design, LoadOptions};
pub use error::{Error, Kind as ErrorKind};
pub use run::{Report, Run, SourceCharge, Stats};
pub use sim::Simulation;

pub use sumac_post as post;
pub use outcome::{Line, Outcome, Rules, Step};
pub use report::About;

pub use sumac_circuit as circuit;
pub use sumac_engine::{Cancel, Growing, Mark, Remark, Stability, Topic, TranSpec, Verdict};
pub use sumac_netlist::{number, show, BinWidth};

use sumac_device::DeviceBuilder;

/// Every device model the simulator has.
pub fn builders() -> Vec<&'static dyn DeviceBuilder> {
    let mut all = sumac_models::builders();
    all.push(&sumac_bsim4::Bsim4);
    all.push(&sumac_psp103::Psp103);
    all
}

// Handles may be passed from one thread to another, as the C interface promises.
const _: () = {
    const fn movable<T: Send>() {}
    movable::<Design>();
    movable::<Simulation>();
    movable::<Run>();
};
