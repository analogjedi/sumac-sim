/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! One transient analysis whose rows are kept within a limit, or lent to the caller in blocks
//! and not kept at all. Both get the rows of `sumac_circuit_run`, those that are no points included.

use crate::circuit::{noticed, CircuitBody, SumacCircuit};
use crate::handle::*;
use crate::result::{SumacResult, ResultBody};
use sumac::post::{CycleEdge, CycleView};
use sumac::{CycleSink, CycleSpec, Error, ErrorKind, Mark, Memory, PlotInfo, Run, Sink};
use std::ffi::{c_char, c_double, c_int, c_void};
use std::ptr;

pub const SUMAC_ROW_POINT: u8 = 0;
pub const SUMAC_ROW_AFTER: u8 = 1;
pub const SUMAC_ROW_WITHIN: u8 = 2;

pub const SUMAC_EDGE_CROSS: c_int = 0;
pub const SUMAC_EDGE_RISE: c_int = 1;
pub const SUMAC_EDGE_FALL: c_int = 2;

pub const SUMAC_CYCLE_INTEG: usize = 0;
pub const SUMAC_CYCLE_AVG: usize = 1;
pub const SUMAC_CYCLE_RMS: usize = 2;
pub const SUMAC_CYCLE_MIN: usize = 3;
pub const SUMAC_CYCLE_MIN_AT: usize = 4;
pub const SUMAC_CYCLE_MAX: usize = 5;
pub const SUMAC_CYCLE_MAX_AT: usize = 6;
pub const SUMAC_CYCLE_PP: usize = 7;
pub const SUMAC_CYCLE_FIRST: usize = 8;
pub const SUMAC_CYCLE_LAST: usize = 9;

// A mark is handed to C where it stands, as one byte.
const _: () = assert!(
    size_of::<Mark>() == 1
        && Mark::Point as u8 == SUMAC_ROW_POINT
        && Mark::After as u8 == SUMAC_ROW_AFTER
        && Mark::Within as u8 == SUMAC_ROW_WITHIN
);

/// No block has more rows than this, however many bytes the caller allows: the block is reserved
/// before the run. With a single column it is 590 kB. The header names the number.
const MOST_ROWS: usize = 65_536;
/// A plot with a limit begins with room for so many rows, and doubles it from there. Any small number
/// will do: the first block of a plot with 100 signals is 200 kB.
const FIRST_ROWS: usize = 256;

pub type SumacChunk = Option<
    unsafe extern "C" fn(
        user: *mut c_void,
        rows: usize,
        columns: usize,
        values: *const c_double,
        marks: *const u8,
    ) -> c_int,
>;

pub type SumacCycleFn = Option<
    unsafe extern "C" fn(
        user: *mut c_void,
        index: u64,
        start: c_double,
        end: c_double,
        points: u64,
        complete: c_int,
        count: usize,
        values: *const c_double,
    ) -> c_int,
>;

/// The run as `sumac_circuit_run` does it, for a netlist that asks for one transient analysis and
/// nothing else. If the analysis fails, the error is in what comes back.
unsafe fn run(c: &mut CircuitBody, sink: &mut dyn Sink) -> Result<Run, Error> {
    let mut tell = c.watch.tell();
    let mut control = c.watch.control(ptr::null(), &mut tell);
    let run = c.design.run_transient_into(sink, &mut control).map_err(|e| noticed(&mut c.warnings, e))?;
    c.warnings = run.warnings.iter().chain(&run.notes).map(|w| text(w.as_str())).collect();
    Ok(run)
}

/// What a row takes: its numbers and its mark.
fn row_bytes(columns: usize) -> Result<usize, Error> {
    let bytes = columns.checked_mul(size_of::<f64>()).and_then(|n| n.checked_add(size_of::<Mark>()));
    bytes.ok_or_else(|| argument(format!("{columns} columns are not possible")))
}

/// Room for `more` items and not for one more than that, or an error where `Vec` would end the process.
fn reserve<T>(v: &mut Vec<T>, more: usize) -> Result<(), Error> {
    v.try_reserve_exact(more).map_err(|_| {
        let bytes = more.saturating_mul(size_of::<T>());
        Error::new(ErrorKind::Solve, format!("no memory for {bytes} bytes more of the waveform"))
    })
}

/// The error of a run with one row more than it may have, at `t`.
fn full(rows: usize, t: f64) -> Error {
    Error::new(
        ErrorKind::Solve,
        format!("the limit of {rows} rows is reached and the analysis goes on: the next one is at t = {t:e} s"),
    )
}

/// Keeps rows as [`Memory`] does, and never reserves room for more than the limit.
struct Bounded {
    memory: Memory,
    max_rows: usize,
    max_bytes: usize,
    /// Rows there is room for.
    room: usize,
}

impl Sink for Bounded {
    fn announce(&mut self, info: &PlotInfo) -> Result<(), Error> {
        let row = row_bytes(info.signals.len())?;
        if self.max_bytes != 0 {
            self.max_rows = self.max_rows.min(self.max_bytes / row);
        }
        if self.max_rows == 0 {
            return Err(argument(format!("max_bytes: one row takes {row} bytes, {} are allowed", self.max_bytes)));
        }
        Ok(())
    }
    fn begin(&mut self, info: &PlotInfo) -> Result<(), Error> {
        self.memory.begin(info)
    }
    fn point(&mut self, row: &[f64]) -> Result<(), Error> {
        self.row(row, Mark::Point)
    }
    fn row(&mut self, row: &[f64], mark: Mark) -> Result<(), Error> {
        let plot = self.memory.plots.last_mut().expect("row before begin");
        if plot.points() == self.room {
            if self.room == self.max_rows {
                return Err(full(self.max_rows, row[0]));
            }
            let more = self.room.max(FIRST_ROWS).min(self.max_rows - self.room);
            reserve(&mut plot.marks, more)?;
            for column in &mut plot.columns {
                reserve(column, more)?;
            }
            self.room += more;
        }
        self.memory.row(row, mark)
    }
    fn end(&mut self) -> Result<(), Error> {
        self.memory.end()
    }
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_tran_bounded(
    circuit: *mut SumacCircuit,
    max_rows: usize,
    max_bytes: usize,
    result: *mut *mut SumacResult,
) -> c_int {
    if let Some(r) = result.as_mut() {
        *r = ptr::null_mut();
    }
    call(circuit, |c| {
        c.warnings.clear();
        let result = out(result, "result")?;
        if max_rows == 0 && max_bytes == 0 {
            return Err(argument("max_rows and max_bytes are both 0: give a limit, or use sumac_circuit_run"));
        }
        let max_rows = if max_rows == 0 { usize::MAX } else { max_rows };
        let mut sink = Bounded { memory: Memory::default(), max_rows, max_bytes, room: 0 };
        let mut run = run(c, &mut sink)?;
        run.plots = sink.memory.plots;
        let failed = run.error().cloned();
        *result = Handle::make(ResultBody::new(run));
        failed.map_or(Ok(()), Err)
    })
}

/// Collects the wanted columns of so many rows, and lends them to `send`.
struct Chunks<'a> {
    names: Vec<&'a str>,
    /// Where each column stands in a row of the run, time first.
    columns: Vec<usize>,
    values: Vec<f64>,
    marks: Vec<Mark>,
    /// Rows of a full block.
    rows: usize,
    total: usize,
    max_rows: usize,
    /// The caller wants no more.
    stopped: bool,
    /// Says whether to go on.
    send: &'a mut dyn FnMut(&[f64], &[Mark]) -> bool,
}

impl Chunks<'_> {
    fn flush(&mut self) -> Result<(), Error> {
        if self.marks.is_empty() || self.stopped {
            return Ok(());
        }
        self.stopped = !(self.send)(&self.values, &self.marks);
        self.values.clear();
        self.marks.clear();
        if self.stopped { Err(Error::new(ErrorKind::Cancelled, "stopped by the function that receives the rows")) } else { Ok(()) }
    }
}

impl Sink for Chunks<'_> {
    fn announce(&mut self, info: &PlotInfo) -> Result<(), Error> {
        self.columns.push(0);
        for name in &self.names {
            let k = info.find(name).ok_or_else(|| argument(format!("there is no signal '{name}' among those that are recorded")))?;
            if self.columns.contains(&k) {
                return Err(argument(format!("'{name}' is asked for twice; time is always the first column")));
            }
            self.columns.push(k);
        }
        reserve(&mut self.values, self.rows * self.columns.len())?;
        reserve(&mut self.marks, self.rows)
    }
    fn begin(&mut self, _: &PlotInfo) -> Result<(), Error> {
        Ok(())
    }
    fn point(&mut self, row: &[f64]) -> Result<(), Error> {
        self.row(row, Mark::Point)
    }
    fn row(&mut self, row: &[f64], mark: Mark) -> Result<(), Error> {
        if self.total == self.max_rows {
            return Err(full(self.total, row[0]));
        }
        self.values.extend(self.columns.iter().map(|&k| row[k]));
        self.marks.push(mark);
        self.total += 1;
        if self.marks.len() == self.rows { self.flush() } else { Ok(()) }
    }
    /// Also comes after a failure: what was found until then is handed out, as a result would hold it.
    fn end(&mut self) -> Result<(), Error> {
        self.flush()
    }
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_tran_stream(
    circuit: *mut SumacCircuit,
    max_rows: usize,
    chunk_bytes: usize,
    count: usize,
    signals: *const *const c_char,
    receive: SumacChunk,
    user: *mut c_void,
) -> c_int {
    call(circuit, |c| {
        c.warnings.clear();
        let receive = receive.ok_or_else(|| argument("receive is a null pointer"))?;
        let names = array(signals, count, "signals")?.iter().map(|&s| string(s, "signal")).collect::<Result<Vec<_>, _>>()?;
        let columns = names.len() + 1;
        let row = row_bytes(columns)?;
        let max_rows = if max_rows == 0 { usize::MAX } else { max_rows };
        let rows = (chunk_bytes / row).min(max_rows).min(MOST_ROWS);
        if rows == 0 {
            return Err(argument(format!("chunk_bytes: one row takes {row} bytes, {chunk_bytes} are allowed")));
        }
        let mut send = |values: &[f64], marks: &[Mark]| {
            receive(user, marks.len(), columns, values.as_ptr(), marks.as_ptr().cast()) == 0
        };
        let mut sink = Chunks {
            names,
            columns: Vec::new(),
            values: Vec::new(),
            marks: Vec::new(),
            rows,
            total: 0,
            max_rows,
            stopped: false,
            send: &mut send,
        };
        run(c, &mut sink)?.error().cloned().map_or(Ok(()), Err)
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_tran_cycles(
    circuit: *mut SumacCircuit,
    max_rows: usize,
    count: usize,
    signals: *const *const c_char,
    origin: c_double,
    period: c_double,
    periods: u64,
    trigger: *const c_char,
    level: c_double,
    edge: c_int,
    holdoff: c_double,
    receive: SumacCycleFn,
    user: *mut c_void,
) -> c_int {
    call(circuit, |c| {
        c.warnings.clear();
        let receive = receive.ok_or_else(|| argument("receive is a null pointer"))?;
        if count == 0 {
            return Err(argument("count is 0: ask for at least one signal"));
        }
        let names = array(signals, count, "signals")?
            .iter()
            .map(|&s| string(s, "signal"))
            .collect::<Result<Vec<_>, _>>()?;
        let origin_opt = if origin.is_nan() { None } else { Some(origin) };
        let spec = if trigger.is_null() {
            CycleSpec::Period { origin: origin_opt, period, periods }
        } else {
            let trig = string(trigger, "trigger")?;
            if trig.starts_with('@') && !trig.contains('[') {
                CycleSpec::Source { source: trig.to_string(), origin: origin_opt, periods }
            } else {
                let dir = match edge {
                    SUMAC_EDGE_CROSS => CycleEdge::Cross,
                    SUMAC_EDGE_RISE => CycleEdge::Rise,
                    SUMAC_EDGE_FALL => CycleEdge::Fall,
                    _ => {
                        return Err(argument(format!(
                            "edge: {edge} is not SUMAC_EDGE_CROSS, SUMAC_EDGE_RISE or SUMAC_EDGE_FALL"
                        )))
                    }
                };
                CycleSpec::Crossing {
                    signal: trig.to_string(),
                    level,
                    edge: dir,
                    origin: origin_opt,
                    holdoff,
                    periods,
                    peak: None,
                }
            }
        };
        let numbers = count.checked_mul(10).ok_or_else(|| argument(format!("{count} signals are not possible")))?;
        let mut flat = Vec::new();
        reserve(&mut flat, numbers)?;
        let mut send = |_: &[String], view: CycleView<'_>| {
            flat.clear();
            for sig in view.signals {
                flat.extend_from_slice(&sig.as_array());
            }
            receive(
                user,
                view.index,
                view.start,
                view.end,
                view.points,
                c_int::from(view.complete),
                count,
                flat.as_ptr(),
            ) == 0
        };
        let mut sink = CycleSink::new(&c.design, &spec, &names, false, max_rows, &mut send)?;
        let mut tell = c.watch.tell();
        let mut control = c.watch.control(ptr::null(), &mut tell);
        sink = sink.with_cancel(control.cancel().clone());
        let mut run = c
            .design
            .run_transient_into(&mut sink, &mut control)
            .map_err(|e| noticed(&mut c.warnings, e))?;
        if run.error().is_none() && run.cancelled().is_none() {
            run.warnings.extend(sink.end_warnings());
        }
        c.warnings = run.warnings.iter().chain(&run.notes).map(|w| text(w.as_str())).collect();
        run.error().cloned().map_or(Ok(()), Err)
    })
}
