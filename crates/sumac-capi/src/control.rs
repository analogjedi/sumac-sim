/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Watching and stopping a run.

use crate::circuit::SumacCircuit;
use crate::handle::*;
use crate::result::SumacResult;
use crate::sim::SumacSim;
use sumac::{Cancel, Control, Progress};
use std::ffi::{c_double, c_int, c_void};
use std::time::Duration;

/// Only ever used through shared references: every function here but `free` may
/// be called from several threads at once.
pub struct SumacCancel(Cancel);

pub type SumacProgress =
    Option<unsafe extern "C" fn(user: *mut c_void, analysis: usize, reached: c_double, end: c_double, steps: u64)>;

#[no_mangle]
pub unsafe extern "C" fn sumac_cancel_create(cancel: *mut *mut SumacCancel) -> c_int {
    match cancel.as_mut() {
        Some(slot) => {
            *slot = Box::into_raw(Box::new(SumacCancel(Cancel::new())));
            SUMAC_OK
        }
        None => SUMAC_ERR_ARGUMENT,
    }
}

#[no_mangle]
pub unsafe extern "C" fn sumac_cancel_free(cancel: *mut SumacCancel) {
    if !cancel.is_null() {
        drop(Box::from_raw(cancel));
    }
}

/// Called from signal handlers: nothing but the store to the flag.
#[no_mangle]
pub unsafe extern "C" fn sumac_cancel_request(cancel: *const SumacCancel) {
    if let Some(c) = cancel.as_ref() {
        c.0.request();
    }
}

#[no_mangle]
pub unsafe extern "C" fn sumac_cancel_reset(cancel: *const SumacCancel) {
    if let Some(c) = cancel.as_ref() {
        c.0.reset();
    }
}

#[no_mangle]
pub unsafe extern "C" fn sumac_cancel_requested(cancel: *const SumacCancel) -> c_int {
    cancel.as_ref().is_some_and(|c| c.0.is_requested()) as c_int
}

unsafe fn token(cancel: *const SumacCancel) -> Cancel {
    cancel.as_ref().map(|c| c.0.clone()).unwrap_or_default()
}

/// What a circuit's runs are watched and stopped by.
pub(crate) struct Watch {
    cancel: Cancel,
    progress: SumacProgress,
    user: *mut c_void,
    interval: Duration,
}

impl Default for Watch {
    fn default() -> Watch {
        Watch { cancel: Cancel::new(), progress: None, user: std::ptr::null_mut(), interval: Duration::ZERO }
    }
}

impl Watch {
    pub(crate) unsafe fn tell(&self) -> impl FnMut(&Progress) {
        let (progress, user) = (self.progress, self.user);
        move |p| {
            if let Some(f) = progress {
                f(user, p.analysis, p.reached, p.end, p.steps);
            }
        }
    }
    /// Stopped by `cancel`, or by the flag of the circuit if that is null.
    pub(crate) unsafe fn control<'a>(
        &self,
        cancel: *const SumacCancel,
        tell: &'a mut dyn FnMut(&Progress),
    ) -> Control<'a> {
        let control = Control::new(cancel.as_ref().map_or(&self.cancel, |c| &c.0).clone());
        if self.progress.is_some() { control.on_progress(self.interval, tell) } else { control }
    }
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_set_cancel(circuit: *mut SumacCircuit, cancel: *const SumacCancel) -> c_int {
    call(circuit, |c| {
        c.watch.cancel = token(cancel);
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_set_progress(
    circuit: *mut SumacCircuit,
    progress: SumacProgress,
    user: *mut c_void,
    interval: c_double,
) -> c_int {
    call(circuit, |c| {
        c.watch.interval = Duration::try_from_secs_f64(interval)
            .map_err(|_| argument(format!("interval: {interval} is not a possible number of seconds")))?;
        (c.watch.progress, c.watch.user) = (progress, user);
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_set_cancel(sim: *mut SumacSim, cancel: *const SumacCancel) -> c_int {
    call(sim, |s| {
        s.sim.set_cancel(token(cancel));
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_result_cancelled(result: *mut SumacResult, cancelled: *mut c_int) -> c_int {
    call(result, |r| {
        *out(cancelled, "cancelled")? = r.run.cancelled().is_some() as c_int;
        Ok(())
    })
}
