/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Number types used by every device model in Sumac.
//!
//! Model equations are written once, generic over [`Lane`], and then run as:
//!
//! * plain `f64` (one instance at a time),
//! * [`F64s<W>`] (`W` instances at a time, SIMD),
//! * a tracing type that records the equations so a GPU kernel can be generated
//!   from the very same source.
//!
//! Wrapping a lane in [`Dual`] adds exact first derivatives, so nobody writes
//! derivative code by hand.
//!
//! Two rules keep model code usable by all three:
//!
//! 1. Never branch on a value with a Rust `if`. Use [`Lane::cond`] or
//!    [`Lane::select`].
//! 2. Never pull a number out of a lane inside an equation. Only the batch
//!    drivers, which use [`SimdLane`], may do that.
//!
//! The functions in [`math`], for lanes of any width, and in [`real`], for a single
//! number, are our own rather than the platform's, so a result does not depend on
//! the lane width, the operating system's libm or the compiler.

pub mod complex;
pub mod dual;
pub mod eigen;
pub mod lane;
pub mod math;
pub mod processor;
pub mod random;
pub mod real;
pub mod tracked;
// What a processor with the instruction does not use is tested there all the same.
#[cfg(any(sumac_software_fma, test))]
mod software_fma;

pub use complex::C64;
pub use dual::Dual;
pub use lane::{Blend, F64s, Lane, LaneWith, MaskOps, SimdLane};
pub use tracked::Tracked;
