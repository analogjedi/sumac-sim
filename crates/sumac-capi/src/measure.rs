/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What a netlist measures and prints: the numbers of each step, and the whole as text and as
//! JSON.

use crate::circuit::CircuitBody;
use crate::handle::*;
use crate::outcome::{find, read, SumacOutcome};
use sumac::post::{Measured, Table, Values};
use sumac::{About, ErrorKind, Outcome, Step};
use std::ffi::{c_char, c_double, c_int, CString};
use std::ptr;
use std::sync::OnceLock;

/// As the header has it.
#[repr(C)]
pub struct SumacMeasure {
    name: *const c_char,
    analysis: *const c_char,
    form: *const c_char,
    /// Null if it did not fail.
    why: *const c_char,
    ok: c_int,
    /// A number that does not apply is NaN, and so are all if it failed.
    value: c_double,
    at: c_double,
    from: c_double,
    to: c_double,
    trig: c_double,
    targ: c_double,
}

/// What C is shown of the results of a step beside their numbers.
pub(crate) struct Words {
    /// Name, analysis, form.
    measures: Vec<([CString; 3], Option<CString>)>,
    tables: Vec<TableWords>,
}

struct TableWords {
    analysis: CString,
    /// Name and unit.
    columns: Vec<[CString; 2]>,
}

impl Words {
    fn of(step: &Step) -> Words {
        let measure = |m: &Measured| {
            let words = [text(m.name.as_str()), text(m.analysis.word()), text(m.form.as_str())];
            (words, m.why.as_deref().map(text))
        };
        let table = |t: &Table| {
            let columns = t.columns.iter().map(|c| [text(c.name.as_str()), text(c.unit.as_str())]);
            TableWords { analysis: text(t.analysis.word()), columns: columns.collect() }
        };
        Words { measures: step.measured.iter().map(measure).collect(), tables: step.tables.iter().map(table).collect() }
    }
}

/// The whole outcome in one string, made when it is asked for.
#[derive(Default)]
pub(crate) struct Whole {
    about: About,
    json: OnceLock<CString>,
    text: OnceLock<CString>,
}

impl Whole {
    /// What the command would say of this outcome, but nobody here has to be told how to get
    /// the waveforms.
    pub fn of(circuit: &CircuitBody, made: &Outcome) -> Whole {
        let mut errors = made.steps.iter().filter_map(|s| s.error.as_ref()).map(|e| e.kind);
        let exit = match errors.clone().next() {
            _ if errors.any(|kind| kind == ErrorKind::Cancelled) => 130,
            None if made.steps.iter().all(|s| s.quit.is_none_or(|code| code == 0)) => 0,
            _ => 1,
        };
        let about = About {
            deck: circuit.name.clone(),
            title: circuit.design.title().to_string(),
            program: concat!("sumac ", env!("CARGO_PKG_VERSION")).into(),
            raw: true,
            exit,
        };
        Whole { about, ..Whole::default() }
    }
}

impl SumacOutcome {
    fn words(&self, step: usize) -> Option<(&Step, &Words)> {
        let (step, strings) = self.step(step).ok()?;
        Some((step, strings.words.get_or_init(|| Words::of(step))))
    }

    fn measure(&self, step: usize, index: usize) -> Option<SumacMeasure> {
        let (step, words) = self.words(step)?;
        let (m, ([name, analysis, form], why)) = step.measured.get(index).zip(words.measures.get(index))?;
        let number = |x: Option<f64>| x.unwrap_or(f64::NAN);
        Some(SumacMeasure {
            name: name.as_ptr(),
            analysis: analysis.as_ptr(),
            form: form.as_ptr(),
            why: why.as_ref().map_or(ptr::null(), |w| w.as_ptr()),
            ok: m.value.is_some().into(),
            value: number(m.value),
            at: number(m.at),
            from: number(m.from),
            to: number(m.to),
            trig: number(m.trig),
            targ: number(m.targ),
        })
    }

    fn table(&self, step: usize, table: usize) -> Option<(&Table, &TableWords)> {
        let (step, words) = self.words(step)?;
        step.tables.get(table).zip(words.tables.get(table))
    }

    fn column(&self, step: usize, table: usize, column: usize) -> Option<(&Values, &[CString; 2])> {
        let (table, words) = self.table(step, table)?;
        Some((&table.columns.get(column)?.values, words.columns.get(column)?))
    }
}

#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_measure_count(outcome: *const SumacOutcome, step: usize) -> usize {
    find(outcome, 0, |o| Some(o.step(step).ok()?.0.measured.len()))
}

#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_measure(
    outcome: *const SumacOutcome,
    step: usize,
    index: usize,
    measure: *mut SumacMeasure,
) -> c_int {
    read(outcome, |o| {
        o.step(step)?;
        *out(measure, "measure")? =
            o.measure(step, index).ok_or_else(|| argument(format!("there is no measurement number {index}")))?;
        Ok(())
    })
}

/// By name. A second plot of one analysis gives the same names again: the last one counts.
#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_measure_find(
    outcome: *const SumacOutcome,
    step: usize,
    name: *const c_char,
    measure: *mut SumacMeasure,
) -> c_int {
    read(outcome, |o| {
        let name = string(name, "name")?;
        let index = o.step(step)?.0.measured.iter().rposition(|m| m.name.eq_ignore_ascii_case(name));
        *out(measure, "measure")? =
            index.and_then(|k| o.measure(step, k)).ok_or_else(|| argument(format!("there is no measurement '{name}'")))?;
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_table_count(outcome: *const SumacOutcome, step: usize) -> usize {
    find(outcome, 0, |o| Some(o.step(step).ok()?.0.tables.len()))
}

#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_table_shape(
    outcome: *const SumacOutcome,
    step: usize,
    table: usize,
    rows: *mut usize,
    columns: *mut usize,
) -> c_int {
    read(outcome, |o| {
        o.step(step)?;
        let (found, _) = o.table(step, table).ok_or_else(|| argument(format!("there is no table number {table}")))?;
        let (rows, columns) = (out(rows, "rows")?, out(columns, "columns")?);
        (*rows, *columns) = (found.columns.first().map_or(0, |c| c.values.len()), found.columns.len());
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_table_analysis(
    outcome: *const SumacOutcome,
    step: usize,
    table: usize,
) -> *const c_char {
    find(outcome, ptr::null(), |o| Some(o.table(step, table)?.1.analysis.as_ptr()))
}

/// The name of a column.
#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_table_column(
    outcome: *const SumacOutcome,
    step: usize,
    table: usize,
    column: usize,
) -> *const c_char {
    find(outcome, ptr::null(), |o| Some(o.column(step, table, column)?.1[0].as_ptr()))
}

#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_table_unit(
    outcome: *const SumacOutcome,
    step: usize,
    table: usize,
    column: usize,
) -> *const c_char {
    find(outcome, ptr::null(), |o| Some(o.column(step, table, column)?.1[1].as_ptr()))
}

#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_table_complex(
    outcome: *const SumacOutcome,
    step: usize,
    table: usize,
    column: usize,
) -> c_int {
    find(outcome, 0, |o| Some(matches!(o.column(step, table, column)?.0, Values::Complex(_)).into()))
}

/// One number for each row, two if the column is complex.
#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_table_data(
    outcome: *const SumacOutcome,
    step: usize,
    table: usize,
    column: usize,
) -> *const c_double {
    find(outcome, ptr::null(), |o| {
        Some(match o.column(step, table, column)?.0 {
            Values::Real(v) => v.as_ptr(),
            Values::Complex(v) => v.as_ptr().cast(),
        })
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_json(outcome: *const SumacOutcome) -> *const c_char {
    find(outcome, ptr::null(), |o| Some(o.whole.json.get_or_init(|| text(o.outcome.json(&o.whole.about))).as_ptr()))
}

#[no_mangle]
pub unsafe extern "C" fn sumac_outcome_text(outcome: *const SumacOutcome) -> *const c_char {
    find(outcome, ptr::null(), |o| Some(o.whole.text.get_or_init(|| text(o.outcome.text(&o.whole.about))).as_ptr()))
}
