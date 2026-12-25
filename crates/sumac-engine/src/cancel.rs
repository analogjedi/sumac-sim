/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Stopping an analysis from outside.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

/// Asks analyses to stop. Copies share one flag.
///
/// [`Cancel::request`] is a single store to an atomic variable, so it may be
/// called from any thread and from a signal handler. The analysis ends with
/// [`Error::Cancelled`] before its next Newton iteration, step or frequency.
/// The request stands until [`Cancel::reset`] takes it back.
///
/// [`Error::Cancelled`]: crate::Error::Cancelled
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Cancel {
        Cancel::default()
    }
    pub fn request(&self) {
        self.0.store(true, Relaxed);
    }
    pub fn reset(&self) {
        self.0.store(false, Relaxed);
    }
    pub fn is_requested(&self) -> bool {
        self.0.load(Relaxed)
    }
    pub(crate) fn check(&self) -> Result<(), crate::Error> {
        if self.is_requested() {
            return Err(crate::Error::Cancelled);
        }
        Ok(())
    }
}
