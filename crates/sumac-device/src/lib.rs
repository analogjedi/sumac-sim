/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! How devices describe themselves to the engine.
//!
//! # The equations
//!
//! The circuit is the system of equations
//!
//! ```text
//! F(x, t) + d/dt Q(x) = 0
//! ```
//!
//! with one equation per *unknown*. The unknowns `x` are the node voltages,
//! then the devices' internal voltages, and the currents of those devices that
//! need one (voltage sources, inductors). For a voltage unknown the equation is
//! Kirchhoff's current law: `F` sums the currents *leaving the node into the
//! devices* and `Q` the matching charges. For a current unknown it is the
//! device's own branch equation. Unknown 0 is ground: its value is always 0
//! and whatever is added to its equation is ignored.
//!
//! Resistive and charge parts stay separate, so the same device code serves DC,
//! transient, AC and, later, periodic steady state.
//!
//! # Three kinds of contribution
//!
//! 1. **Linear** elements hand over constant matrix entries once
//!    ([`Stamp`]) and are never evaluated again.
//! 2. **Independent sources** add time-dependent terms ([`SourceStamp`]).
//! 3. **Everything else** is evaluated in batches ([`DeviceBatch`]), many
//!    instances of one model at a time, on many threads or one day a GPU.
//!
//! # Determinism
//!
//! A batch writes each instance's results to fixed positions, and the engine
//! adds them up in a fixed order. Results are therefore bit-identical for any
//! number of threads. Nothing in a device may depend on evaluation order,
//! on thread identity or on earlier calls, except through its limiting state.

#![forbid(unsafe_code)]

mod batch;
mod paths;
mod shunt;
mod system;
pub mod testing;

pub use batch::{
    first_change, junction_noise, AtEnd, DeviceBatch, EvalCx, EvalFlags, EvalOut, Jumps, Layout, Limiting, NoiseSource,
    Topology, Unnoticed,
};
pub use paths::{check_paths, Paths, Rule};
pub use system::{
    lower, Adjustable, BuildError, DeviceBuilder, LinearNoise, Quantity, SourceStamp, Stamp, System, Unknown, UnknownKind,
    GROUND_UNKNOWN, NO_THERMAL_NOISE,
};
