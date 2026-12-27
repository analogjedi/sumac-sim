/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Values inside a device, such as the transconductance of a transistor.
//!
//! They are not unknowns of the equations: the device computes them from a
//! solution when asked.

use crate::Simulator;
use sumac_circuit::DeviceId;
use sumac_device::{EvalCx, Limiting};

/// Where to find one internal value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Internal {
    batch: usize,
    instance: usize,
    column: usize,
}

impl Simulator {
    /// Look up an internal value of a device. `None` if the device has none of
    /// that name.
    pub fn internal(&self, device: DeviceId, what: &str) -> Option<Internal> {
        self.system().batches.iter().enumerate().find_map(|(batch, b)| {
            let instance = b.topology().devices.iter().position(|&d| d == device)?;
            let column = b.internal_names().iter().position(|n| *n == what)?;
            Some(Internal { batch, instance, column })
        })
    }

    /// The values of `wanted` at the solution `x`, handed to `each` in order.
    /// Values of one device that stand next to each other cost one evaluation.
    pub fn internals(&self, wanted: &[Internal], x: &[f64], time: f64, mut each: impl FnMut(f64)) {
        let gmin = self.core.opt.gmin;
        let cx = EvalCx { x, from: x, time, charges: true, derivatives: true, limiting: Limiting::Off, gmin };
        let mut values = Vec::new();
        let mut held = None;
        for w in wanted {
            if held != Some((w.batch, w.instance)) {
                let b = &self.system().batches[w.batch];
                values.clear();
                values.resize(b.internal_names().len(), 0.0);
                b.internals(&cx, w.instance, &mut values);
                held = Some((w.batch, w.instance));
            }
            each(values[w.column]);
        }
    }
}
