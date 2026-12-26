/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What a program that steps a simulation has to know from the netlist: which
//! sources are left to it, and which transient analyses are asked for.

use crate::handle::*;
use crate::sim::SumacSim;
use sumac::circuit::{longest_step, Analysis, Wave};
use sumac::Simulation;
use std::ffi::{c_char, c_double, c_int, CString};

pub(crate) struct Asked {
    /// Sources driven from outside, with their first values.
    externals: Vec<(CString, f64)>,
    transients: Vec<Transient>,
    warnings: Vec<CString>,
}

#[derive(Clone, Copy)]
struct Transient {
    step: f64,
    stop: f64,
    start: f64,
    max_step: f64,
    uic: bool,
}

impl Asked {
    pub fn new(sim: &Simulation) -> Asked {
        let circuit = sim.circuit();
        let externals = circuit.devices.iter().filter_map(|d| match d.source.as_ref()?.wave {
            Some(Wave::External { initial }) => Some((text(d.name.as_str()), initial)),
            _ => None,
        });
        let transients = circuit.analyses.iter().filter_map(|a| match *a {
            Analysis::Tran { step, stop, start, max_step, uic } => {
                // A card without a step: what a run of it goes by.
                let step = if step == 0.0 { longest_step(start, stop) } else { step };
                Some(Transient { step, stop, start, max_step: max_step.unwrap_or(0.0), uic })
            }
            _ => None,
        });
        Asked {
            externals: externals.collect(),
            transients: transients.collect(),
            warnings: sim.warnings().iter().map(|w| text(w.as_str())).collect(),
        }
    }

    /// Take what is said now. The numbers in a warning change from one operating point to the
    /// next, so a list of all that was ever said would grow in a loop. The warnings about the
    /// netlist come first and never change: their strings stay where they are.
    fn look_again(&mut self, sim: &Simulation) {
        let now: Vec<_> = sim.warnings().iter().chain(sim.notes()).map(|w| text(w.as_str())).collect();
        let same = self.warnings.iter().zip(&now).take_while(|(a, b)| a == b).count();
        self.warnings.truncate(same);
        self.warnings.extend(now.into_iter().skip(same));
    }
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_external_count(sim: *mut SumacSim, count: *mut usize) -> c_int {
    call(sim, |s| {
        *out(count, "count")? = s.asked.externals.len();
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_external(
    sim: *mut SumacSim,
    index: usize,
    name: *mut *const c_char,
    initial: *mut c_double,
) -> c_int {
    call(sim, |s| {
        let (name, initial) = (out(name, "name")?, out(initial, "initial")?);
        let found = s.asked.externals.get(index);
        let found = found.ok_or_else(|| argument(format!("there is no external source number {index}")))?;
        (*name, *initial) = (found.0.as_ptr(), found.1);
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_tran_count(sim: *mut SumacSim, count: *mut usize) -> c_int {
    call(sim, |s| {
        *out(count, "count")? = s.asked.transients.len();
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_tran(
    sim: *mut SumacSim,
    index: usize,
    step: *mut c_double,
    stop: *mut c_double,
    start: *mut c_double,
    max_step: *mut c_double,
    uic: *mut c_int,
) -> c_int {
    call(sim, |s| {
        let (step, stop, start) = (out(step, "step")?, out(stop, "stop")?, out(start, "start")?);
        let (max_step, uic) = (out(max_step, "max_step")?, out(uic, "uic")?);
        let found = s.asked.transients.get(index);
        let t = found.ok_or_else(|| argument(format!("the netlist has no transient analysis number {index}")))?;
        (*step, *stop, *start, *max_step, *uic) = (t.step, t.stop, t.start, t.max_step, t.uic as c_int);
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_sim_warning_count(sim: *mut SumacSim, count: *mut usize) -> c_int {
    call(sim, |s| {
        s.asked.look_again(&s.sim);
        *out(count, "count")? = s.asked.warnings.len();
        Ok(())
    })
}

/// The string lives as long as the simulation if it is about the netlist, and else until
/// [`sumac_sim_warning_count`] is called again.
#[no_mangle]
pub unsafe extern "C" fn sumac_sim_warning(
    sim: *mut SumacSim,
    index: usize,
    warning: *mut *const c_char,
) -> c_int {
    call(sim, |s| {
        let warning = out(warning, "warning")?;
        let found = s.asked.warnings.get(index);
        *warning = found.ok_or_else(|| argument(format!("there is no warning number {index}")))?.as_ptr();
        Ok(())
    })
}

/// Several sources that move at the same moment.
#[no_mangle]
pub unsafe extern "C" fn sumac_sim_set_sources(
    sim: *mut SumacSim,
    n: usize,
    sources: *const *const c_char,
    values: *const c_double,
    ramps: *const c_double,
) -> c_int {
    call(sim, |s| {
        let names = array(sources, n, "sources")?;
        let (values, ramps) = (array(values, n, "values")?, array(ramps, n, "ramps")?);
        let mut changes = Vec::with_capacity(n);
        for ((&name, &value), &ramp) in names.iter().zip(values).zip(ramps) {
            changes.push((string(name, "source")?, value, ramp));
        }
        s.sim.set_all(&changes)
    })
}
