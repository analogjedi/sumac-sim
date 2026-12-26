/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the `.control` block of a netlist printed, and how it ended.

use crate::handle::*;
use crate::outcome::{find, read, SumacOutcome};
use sumac::{Error, ErrorKind};
use std::ffi::{c_char, c_int, CString};
use std::ptr;

#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_output_count(outcome: *const SumacOutcome, step: usize) -> usize {
    find(outcome, 0, |o| Some(o.step(step).ok()?.0.output.len()))
}

/// A line, and whether it says what went wrong. Null if there is no such line.
#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_output(
    outcome: *const SumacOutcome,
    step: usize,
    index: usize,
    is_error: *mut c_int,
) -> *const c_char {
    find(outcome, ptr::null(), |o| {
        let (step, strings) = o.step(step).ok()?;
        let line = step.output.get(index)?;
        if let Some(e) = is_error.as_mut() {
            *e = line.error.into();
        }
        let lines = strings.output.get_or_init(|| step.output.iter().map(|l| text(l.text.as_str())).collect::<Vec<CString>>());
        Some(lines[index].as_ptr())
    })
}

/// The number after `quit`.
#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_quit(outcome: *const SumacOutcome, step: usize, code: *mut c_int) -> c_int {
    read(outcome, |o| {
        let quit = o.step(step)?.0.quit;
        *out(code, "code")? = quit.ok_or_else(|| Error::new(ErrorKind::State, "no block ended with 'quit'"))?;
        Ok(())
    })
}
