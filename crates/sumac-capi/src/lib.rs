/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The C interface. `include/sumac.h` documents it and is the contract: a test
//! checks that the two agree.

// Every function here takes raw pointers from C. The contract they must meet is
// written once, in the header.
#![allow(clippy::missing_safety_doc)]

mod block;
mod circuit;
mod control;
mod deck;
mod handle;
mod measure;
mod outcome;
mod result;
mod sim;
mod transient;

pub use block::*;
pub use circuit::*;
pub use control::*;
pub use deck::*;
pub use handle::*;
pub use measure::*;
pub use outcome::*;
pub use result::*;
pub use sim::*;
pub use transient::*;
