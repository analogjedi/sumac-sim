/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Netlist expressions.
//!
//! Text becomes an [`Expr`] over names. The netlist front end resolves
//! parameters to numbers; whatever still depends on the circuit's solution
//! (node voltages, currents, time) is compiled into a [`Program`], which the
//! simulator evaluates together with its exact partial derivatives.
//!
//! The same operators are evaluated in two ways, because the two uses need
//! opposite things at the edge of a function's domain:
//!
//! * [`Func::exact`] and [`BinOp::exact`] work on parameters. The square root
//!   of a negative number there is a mistake in the netlist, and is reported.
//! * A [`Program`] works on the simulator's trial solutions, which may be
//!   anything. It returns a finite number at every point; the table in
//!   [`functions`] says which. For the final solution, [`Program::exact`] tells
//!   whether that number can be trusted.

#![forbid(unsafe_code)]

mod ast;
mod bounds;
pub mod functions;
mod program;

pub use ast::{BinOp, Expr, Func};
pub use bounds::Bounds;
pub use program::Program;
