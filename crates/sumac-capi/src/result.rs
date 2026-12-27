/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Results of a run, read in place.

use crate::handle::*;
use sumac::{raw, Error, Outcome, Plot, Run};
use std::ffi::{c_char, c_int, CString};
use std::ops::Deref;
use std::path::Path;
use std::sync::Arc;

pub const SUMAC_RAW_BINARY: c_int = 0;
pub const SUMAC_RAW_ASCII: c_int = 1;

pub(crate) fn raw_format(f: c_int) -> Result<raw::Format, Error> {
    match f {
        SUMAC_RAW_BINARY => Ok(raw::Format::Binary),
        SUMAC_RAW_ASCII => Ok(raw::Format::Ascii),
        _ => Err(argument(format!("unknown raw file format {f}"))),
    }
}

/// C strings for one plot.
struct Names {
    plot: CString,
    error: CString,
    signals: Vec<(CString, CString)>,
}

pub type SumacResult = Handle<ResultBody>;

pub struct ResultBody {
    pub(crate) run: Held,
    names: Vec<Names>,
    stats: CString,
}

/// The run that a result shows: its own, or that of a step of an outcome, which is not copied.
pub(crate) enum Held {
    Own(Box<Run>),
    Step(Arc<Outcome>, usize),
}

impl Deref for Held {
    type Target = Run;
    fn deref(&self) -> &Run {
        match self {
            Held::Own(run) => run,
            Held::Step(outcome, k) => outcome.steps[*k].run.as_ref().expect("only steps with a run have a result"),
        }
    }
}

impl ResultBody {
    pub(crate) fn new(run: Run) -> ResultBody {
        ResultBody::of(Held::Own(Box::new(run)))
    }
    pub(crate) fn of(run: Held) -> ResultBody {
        let names = run
            .plots
            .iter()
            .enumerate()
            .map(|(k, p)| Names {
                plot: text(p.info.name.as_str()),
                error: text(run.plot_error(k).map(|e| e.to_string()).unwrap_or_default()),
                signals: p.info.signals.iter().map(|s| (text(s.name.as_str()), text(s.unit.symbol()))).collect(),
            })
            .collect();
        let stats = text(run.stats.to_json());
        ResultBody { run, names, stats }
    }

    fn plot(&self, k: usize) -> Result<(&Plot, &Names), Error> {
        self.run.plots.get(k).zip(self.names.get(k)).ok_or_else(|| argument(format!("there is no plot number {k}")))
    }
}

fn check_signal(plot: &Plot, k: usize) -> Result<(), Error> {
    if k < plot.info.signals.len() {
        Ok(())
    } else {
        Err(argument(format!("there is no signal number {k}")))
    }
}

#[no_mangle]
pub unsafe extern "C" fn sumac_result_free(result: *mut SumacResult) {
    free(result)
}

#[no_mangle]
pub unsafe extern "C" fn sumac_result_error(result: *const SumacResult) -> *const c_char {
    message(result)
}

#[no_mangle]
pub unsafe extern "C" fn sumac_result_plot_count(result: *mut SumacResult, count: *mut usize) -> c_int {
    call(result, |r| {
        *out(count, "count")? = r.run.plots.len();
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_result_plot_name(
    result: *mut SumacResult,
    plot: usize,
    name: *mut *const c_char,
) -> c_int {
    call(result, |r| {
        *out(name, "name")? = r.plot(plot)?.1.plot.as_ptr();
        Ok(())
    })
}

/// Empty if the plot is complete.
#[no_mangle]
pub unsafe extern "C" fn sumac_result_plot_error(
    result: *mut SumacResult,
    plot: usize,
    error: *mut *const c_char,
) -> c_int {
    call(result, |r| {
        *out(error, "error")? = r.plot(plot)?.1.error.as_ptr();
        Ok(())
    })
}

/// The position of the plot's analysis in the circuit's list.
#[no_mangle]
pub unsafe extern "C" fn sumac_result_plot_analysis(
    result: *mut SumacResult,
    plot: usize,
    analysis: *mut usize,
) -> c_int {
    call(result, |r| {
        r.plot(plot)?;
        *out(analysis, "analysis")? = r.run.plot_analysis[plot];
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_result_plot_shape(
    result: *mut SumacResult,
    plot: usize,
    signals: *mut usize,
    points: *mut usize,
    is_complex: *mut c_int,
) -> c_int {
    call(result, |r| {
        let (p, _) = r.plot(plot)?;
        let (signals, points) = (out(signals, "signals")?, out(points, "points")?);
        let is_complex = out(is_complex, "is_complex")?;
        (*signals, *points, *is_complex) = (p.info.signals.len(), p.points(), p.info.complex as c_int);
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_result_signal(
    result: *mut SumacResult,
    plot: usize,
    signal: usize,
    name: *mut *const c_char,
    unit: *mut *const c_char,
) -> c_int {
    call(result, |r| {
        let (p, names) = r.plot(plot)?;
        check_signal(p, signal)?;
        let (name, unit) = (out(name, "name")?, out(unit, "unit")?);
        (*name, *unit) = (names.signals[signal].0.as_ptr(), names.signals[signal].1.as_ptr());
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_result_find(
    result: *mut SumacResult,
    plot: usize,
    name: *const c_char,
    signal: *mut usize,
) -> c_int {
    call(result, |r| {
        let (p, _) = r.plot(plot)?;
        let name = string(name, "name")?;
        *out(signal, "signal")? = p.find(name).ok_or_else(|| argument(format!("there is no signal '{name}'")))?;
        Ok(())
    })
}

/// No copy: the pointer is into the result and lives as long as it does.
#[no_mangle]
pub unsafe extern "C" fn sumac_result_data(
    result: *mut SumacResult,
    plot: usize,
    signal: usize,
    data: *mut *const f64,
) -> c_int {
    call(result, |r| {
        let (p, _) = r.plot(plot)?;
        check_signal(p, signal)?;
        *out(data, "data")? = p.columns[signal].as_ptr();
        Ok(())
    })
}

/// What each row is, one `SUMAC_ROW_` for each. No copy either.
#[no_mangle]
pub unsafe extern "C" fn sumac_result_marks(result: *mut SumacResult, plot: usize, marks: *mut *const u8) -> c_int {
    call(result, |r| {
        // `transient.rs` checks that a mark is the byte that the header promises.
        *out(marks, "marks")? = r.plot(plot)?.0.marks.as_ptr().cast();
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_result_stats_json(result: *mut SumacResult, json: *mut *const c_char) -> c_int {
    call(result, |r| {
        *out(json, "json")? = r.stats.as_ptr();
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_result_write_raw(
    result: *mut SumacResult,
    path: *const c_char,
    format: c_int,
) -> c_int {
    call(result, |r| raw::write_run(Path::new(string(path, "path")?), &r.run, raw_format(format)?))
}
