/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Everything a netlist asks for: one step for each set of values it is to be run with.

use crate::circuit::{noticed, CircuitBody, SumacCircuit};
use crate::control::SumacCancel;
use crate::handle::*;
use crate::measure::{Whole, Words};
use crate::result::{raw_format, SumacResult, Held, ResultBody};
use sumac::{Error, ErrorKind, Outcome, Step};
use std::ffi::{c_char, c_double, c_int, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::ptr;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// It does not change once it is made, so that any number of threads may read it: every function
/// here goes through a shared reference, and a result lets in one call at a time.
pub struct SumacOutcome {
    pub(crate) outcome: Arc<Outcome>,
    steps: Vec<Strings>,
    /// Of the last call that failed.
    message: Mutex<CString>,
    pub(crate) whole: Whole,
}

/// What C is shown of a step beside its numbers.
pub(crate) struct Strings {
    values: Vec<CString>,
    plots: Vec<CString>,
    error: Option<CString>,
    /// Made when it is asked for: the names of all signals would be made for each step.
    result: OnceLock<SumacResult>,
    /// Those of its measurements and tables, made when they are asked for.
    pub(crate) words: OnceLock<Words>,
    /// The lines of its block, made when they are asked for.
    pub(crate) output: OnceLock<Vec<CString>>,
}

impl SumacOutcome {
    fn make(circuit: &CircuitBody, outcome: Outcome) -> *mut SumacOutcome {
        let strings = |step: &Step| Strings {
            values: step.values.iter().map(|(name, _)| text(name.as_str())).collect(),
            plots: step.names.iter().map(|name| text(name.as_str())).collect(),
            error: step.error.as_ref().map(|e| text(e.to_string())),
            result: OnceLock::new(),
            words: OnceLock::new(),
            output: OnceLock::new(),
        };
        let steps = outcome.steps.iter().map(strings).collect();
        let whole = Whole::of(circuit, &outcome);
        Box::into_raw(Box::new(SumacOutcome { outcome: Arc::new(outcome), steps, message: Mutex::default(), whole }))
    }

    pub(crate) fn step(&self, k: usize) -> Result<(&Step, &Strings), Error> {
        self.outcome.steps.get(k).zip(self.steps.get(k)).ok_or_else(|| argument(format!("there is no step number {k}")))
    }
}

/// A call that returns a status and leaves a message when it fails.
pub(crate) unsafe fn read(outcome: *const SumacOutcome, body: impl FnOnce(&SumacOutcome) -> Result<(), Error>) -> c_int {
    let Some(o) = outcome.as_ref() else { return SUMAC_ERR_ARGUMENT };
    let (code, message) = match catch_unwind(AssertUnwindSafe(|| body(o))) {
        Ok(Ok(())) => return SUMAC_OK,
        Ok(Err(e)) => (status(e.kind), e.to_string()),
        Err(p) => (SUMAC_ERR_INTERNAL, panic_message(p)),
    };
    *o.message.lock().unwrap_or_else(PoisonError::into_inner) = text(message);
    code
}

/// A call that returns what it finds, or `none` if there is no such thing.
pub(crate) unsafe fn find<T>(outcome: *const SumacOutcome, none: T, body: impl FnOnce(&SumacOutcome) -> Option<T>) -> T {
    let found = outcome.as_ref().and_then(|o| catch_unwind(AssertUnwindSafe(|| body(o))).ok().flatten());
    found.unwrap_or(none)
}

/// Put a number in the place of what the netlist says, until it is given again.
#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_alter(
    circuit: *mut SumacCircuit,
    target: *const c_char,
    value: c_double,
) -> c_int {
    call(circuit, |c| c.design.alter(string(target, "target")?, value))
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_write_outside(circuit: *mut SumacCircuit, allow: c_int) -> c_int {
    call(circuit, |c| {
        c.rules.write_outside = allow != 0;
        Ok(())
    })
}

/// The steps with their values and nothing else.
#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_steps(circuit: *mut SumacCircuit, outcome: *mut *mut SumacOutcome) -> c_int {
    if let Some(o) = outcome.as_mut() {
        *o = ptr::null_mut();
    }
    call(circuit, |c| {
        let slot = out(outcome, "outcome")?;
        c.warnings.clear();
        let values = c.design.steps().map_err(|e| noticed(&mut c.warnings, e))?;
        let steps = values.into_iter().enumerate().map(|(index, values)| {
            let mut step = Step::default();
            (step.index, step.values) = (index, values);
            step
        });
        *slot = SumacOutcome::make(c, Outcome { steps: steps.collect(), ..Outcome::default() });
        Ok(())
    })
}

/// Everything the netlist asks for. The status is that of the first step that failed.
#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_simulate(
    circuit: *mut SumacCircuit,
    cancel: *const SumacCancel,
    outcome: *mut *mut SumacOutcome,
) -> c_int {
    if let Some(o) = outcome.as_mut() {
        *o = ptr::null_mut();
    }
    call(circuit, |c| {
        let slot = out(outcome, "outcome")?;
        c.warnings.clear();
        let mut tell = c.watch.tell();
        let mut control = c.watch.control(cancel, &mut tell);
        let made = c.design.simulate(&c.rules, &mut control).map_err(|e| noticed(&mut c.warnings, e))?;
        // A state that does not last changes what the results mean.
        c.warnings = made.warnings.iter().chain(&made.notes).map(|w| text(w.as_str())).collect();
        let failed = first_failure(&made);
        *slot = SumacOutcome::make(c, made);
        failed.map_or(Ok(()), Err)
    })
}

/// It says in which step of a sweep it happened. That the sweep was cancelled matters more than
/// what failed before.
fn first_failure(made: &Outcome) -> Option<Error> {
    let failed = || made.steps.iter().filter_map(|s| Some((s, s.error.as_ref()?)));
    let (step, e) = failed().find(|(_, e)| e.kind == ErrorKind::Cancelled).or_else(|| failed().next())?;
    Some(match step.values.is_empty() {
        true => e.clone(),
        false => {
            Error::new(e.kind, format!("step {} of {} ({}): {e}", step.index + 1, made.steps.len(), step.label()))
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_free(outcome: *mut SumacOutcome) {
    if !outcome.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(Box::from_raw(outcome))));
    }
}

/// Message of the last call that returned an error status.
#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_message(outcome: *const SumacOutcome) -> *const c_char {
    match outcome.as_ref() {
        Some(o) => o.message.lock().unwrap_or_else(PoisonError::into_inner).as_ptr(),
        None => c"null handle".as_ptr(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_step_count(outcome: *const SumacOutcome) -> usize {
    find(outcome, 0, |o| Some(o.steps.len()))
}

#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_value_count(outcome: *const SumacOutcome, step: usize) -> usize {
    find(outcome, 0, |o| Some(o.steps.get(step)?.values.len()))
}

#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_value(
    outcome: *const SumacOutcome,
    step: usize,
    index: usize,
    name: *mut *const c_char,
    value: *mut c_double,
) -> c_int {
    read(outcome, |o| {
        let (step, strings) = o.step(step)?;
        let found = strings.values.get(index).zip(step.values.get(index));
        let (text, (_, x)) = found.ok_or_else(|| argument(format!("there is no value number {index}")))?;
        let (name, value) = (out(name, "name")?, out(value, "value")?);
        (*name, *value) = (text.as_ptr(), *x);
        Ok(())
    })
}

/// Null if the circuit could not be built with the values of this step.
#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_result(outcome: *const SumacOutcome, step: usize) -> *mut SumacResult {
    find(outcome, ptr::null_mut(), |o| {
        o.outcome.steps.get(step)?.run.as_ref()?;
        let result = || Handle::part(ResultBody::of(Held::Step(o.outcome.clone(), step)));
        Some(ptr::from_ref(o.steps[step].result.get_or_init(result)).cast_mut())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_plot_name(
    outcome: *const SumacOutcome,
    step: usize,
    plot: usize,
) -> *const c_char {
    find(outcome, ptr::null(), |o| Some(o.steps.get(step)?.plots.get(plot)?.as_ptr()))
}

/// Null if the step ended well.
#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_error(outcome: *const SumacOutcome, step: usize) -> *const c_char {
    find(outcome, ptr::null(), |o| Some(o.steps.get(step)?.error.as_ref()?.as_ptr()))
}

/// One file with the plots of all steps, step after step.
#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_write_raw(
    outcome: *const SumacOutcome,
    path: *const c_char,
    format: c_int,
) -> c_int {
    read(outcome, |o| o.outcome.write_raw(Path::new(string(path, "path")?), raw_format(format)?))
}
