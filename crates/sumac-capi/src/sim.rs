/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Stepping a simulation by hand.

use crate::circuit::{noticed, SumacCircuit};
use crate::deck::Asked;
use crate::handle::*;
use sumac::{Simulation, TranSpec};
use std::ffi::{c_char, c_double, c_int, CString};
use std::ptr;

pub type SumacSim = Handle<SimBody>;

pub struct SimBody {
    pub(crate) sim: Simulation,
    names: Vec<CString>,
    pub(crate) asked: Asked,
}

/// The simulation is independent of the circuit afterwards. Errors are reported
/// on the circuit.
#[no_mangle]
pub unsafe extern "C" fn sumac_sim_create(circuit: *mut SumacCircuit, sim: *mut *mut SumacSim) -> c_int {
    if let Some(s) = sim.as_mut() {
        *s = ptr::null_mut();
    }
    call(circuit, |c| {
        let slot = out(sim, "sim")?;
        let sim = c.design.simulation().map_err(|e| noticed(&mut c.warnings, e))?;
        let names = sim.signals().iter().map(|s| text(s.name.as_str())).collect();
        let asked = Asked::new(&sim);
        *slot = Handle::make(SimBody { sim, names, asked });
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_free(sim: *mut SumacSim) {
    free(sim)
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_error(sim: *const SumacSim) -> *const c_char {
    message(sim)
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_signal_count(sim: *mut SumacSim, count: *mut usize) -> c_int {
    call(sim, |s| {
        *out(count, "count")? = s.names.len();
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_signal_name(sim: *mut SumacSim, signal: usize, name: *mut *const c_char) -> c_int {
    call(sim, |s| {
        let name = out(name, "name")?;
        *name = s.names.get(signal).ok_or_else(|| argument(format!("there is no signal number {signal}")))?.as_ptr();
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_signal_index(
    sim: *mut SumacSim,
    name: *const c_char,
    signal: *mut usize,
) -> c_int {
    call(sim, |s| {
        let found = s.sim.signal_index(string(name, "name")?)?;
        *out(signal, "signal")? = found;
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_op(sim: *mut SumacSim) -> c_int {
    call(sim, |s| s.sim.op().map(|_| ()))
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_start(
    sim: *mut SumacSim,
    step: c_double,
    stop: c_double,
    max_step: c_double,
    uic: c_int,
) -> c_int {
    call(sim, |s| {
        let max_step = (max_step != 0.0).then_some(max_step);
        s.sim.start(&TranSpec { step, stop, max_step, uic: uic != 0 })
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_time(sim: *mut SumacSim, time: *mut c_double) -> c_int {
    call(sim, |s| {
        *out(time, "time")? = s.sim.time()?;
        Ok(())
    })
}

/// No copy: valid until the next call that changes the simulation.
#[no_mangle]
pub unsafe extern "C" fn sumac_sim_values(
    sim: *mut SumacSim,
    values: *mut *const c_double,
    count: *mut usize,
) -> c_int {
    call(sim, |s| {
        let (values, count) = (out(values, "values")?, out(count, "count")?);
        let x = s.sim.values()?;
        (*values, *count) = (x.as_ptr(), x.len());
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_value(sim: *mut SumacSim, signal: usize, value: *mut c_double) -> c_int {
    call(sim, |s| {
        *out(value, "value")? = s.sim.value(signal)?;
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_propose(sim: *mut SumacSim, limit: c_double, time: *mut c_double) -> c_int {
    call(sim, |s| {
        let time = out(time, "time")?;
        *time = s.sim.propose(limit)?;
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_proposed_values(
    sim: *mut SumacSim,
    time: *mut c_double,
    values: *mut *const c_double,
    count: *mut usize,
) -> c_int {
    call(sim, |s| {
        let (time, values, count) = (out(time, "time")?, out(values, "values")?, out(count, "count")?);
        let (t, x) = s.sim.proposed()?;
        (*time, *values, *count) = (t, x.as_ptr(), x.len());
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_interpolate(
    sim: *mut SumacSim,
    signal: usize,
    time: c_double,
    value: *mut c_double,
) -> c_int {
    call(sim, |s| {
        *out(value, "value")? = s.sim.interpolate(signal, time)?;
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_commit(sim: *mut SumacSim, corner: c_int) -> c_int {
    call(sim, |s| s.sim.commit(corner != 0))
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_control(sim: *mut SumacSim, source: *const c_char, initial: c_double) -> c_int {
    call(sim, |s| s.sim.control(string(source, "source")?, (!initial.is_nan()).then_some(initial)))
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_set_source(
    sim: *mut SumacSim,
    source: *const c_char,
    value: c_double,
    ramp: c_double,
) -> c_int {
    call(sim, |s| s.sim.set(string(source, "source")?, value, ramp))
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_counts(
    sim: *mut SumacSim,
    accepted: *mut u64,
    rejected: *mut u64,
    diverged: *mut u64,
    evaluations: *mut u64,
) -> c_int {
    call(sim, |s| {
        let work = s.sim.stats();
        let a = out(accepted, "accepted")?;
        let r = out(rejected, "rejected")?;
        let d = out(diverged, "diverged")?;
        let e = out(evaluations, "evaluations")?;
        (*a, *r, *d, *e) = (work.accepted, work.rejected, work.diverged, work.evaluations + work.checks);
        Ok(())
    })
}
