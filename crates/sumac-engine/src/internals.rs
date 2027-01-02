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

/// Internal values to read together. They are sorted by device once, and not at each point.
#[derive(Clone, Debug, Default)]
pub struct Internals {
    /// Each batch with the instances and columns wanted of it.
    batches: Vec<(usize, Vec<(usize, usize)>)>,
    /// Where each value is among those of all `batches`, in the order they were asked for.
    places: Vec<usize>,
}

impl Internals {
    pub fn len(&self) -> usize {
        self.places.len()
    }

    pub fn is_empty(&self) -> bool {
        self.places.is_empty()
    }
}

impl FromIterator<Internal> for Internals {
    fn from_iter<I: IntoIterator<Item = Internal>>(wanted: I) -> Self {
        let mut sorted: Vec<_> = wanted.into_iter().enumerate().collect();
        sorted.sort_by_key(|(_, w)| (w.batch, w.instance));
        let mut places = vec![0; sorted.len()];
        sorted.iter().enumerate().for_each(|(place, (asked, _))| places[*asked] = place);
        let of_batch = |of: &[(usize, Internal)]| (of[0].1.batch, of.iter().map(|(_, w)| (w.instance, w.column)).collect());
        Internals { batches: sorted.chunk_by(|a, b| a.1.batch == b.1.batch).map(of_batch).collect(), places }
    }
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

    /// The names of all internal values of a device.
    pub fn internal_names(&self, device: DeviceId) -> &[&'static str] {
        let of = |b: &&Box<dyn sumac_device::DeviceBatch>| b.topology().devices.contains(&device);
        self.system().batches.iter().filter(of).map(|b| b.internal_names()).find(|names| !names.is_empty()).unwrap_or(&[])
    }

    /// The values of `wanted` at the solution `x`, handed to `each` in the order they were
    /// asked for. Values of one device cost one evaluation, wherever they stand.
    pub fn internals(&self, wanted: &Internals, x: &[f64], time: f64, each: impl FnMut(f64)) {
        let gmin = self.core.opt.gmin;
        let cx = EvalCx { x, from: x, time, charges: true, derivatives: true, limiting: Limiting::Off, gmin };
        let mut values = Vec::with_capacity(wanted.places.len());
        for (batch, of_batch) in &wanted.batches {
            self.system().batches[*batch].some_internals(&cx, of_batch, &mut values);
        }
        wanted.places.iter().map(|&place| values[place]).for_each(each);
    }
}
