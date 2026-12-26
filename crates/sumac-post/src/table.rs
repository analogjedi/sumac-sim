/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Tables: what `.print` and `print` show.

use crate::curve::Rows;
use crate::eval::eval;
use crate::expr::{brief, Expr};
use crate::format::number;
use crate::types::{Kind, Plotted, Problem, Row, Scope, Table, Values, Vector};
use sumac_num::math;

/// More rows are a mistake in the step, and would only fill the memory. A gigabyte holds a
/// table of this length with a dozen columns.
const MOST_ROWS: f64 = 1e7;

/// How far beyond the last row a step of the grid may lie and still count, in steps. A thousand
/// steps of 1 us end one rounding beyond 1 ms.
const SLIP: f64 = 1e-6;

/// Columns for `.print` and `print`: the scale first if the plot has one, unless the items have
/// nothing to do with it. `grid` = (start, step, stop) puts a transient table on the print step,
/// by the straight lines through the solved rows; without it the rows are those of the plot, but
/// for the ones at which nothing was solved.
pub fn table(title: &str, items: &[Expr], scope: &dyn Scope, grid: Option<(f64, f64, f64)>) -> Result<Table, Problem> {
    let plot = scope.current().ok_or_else(|| Problem::new("there are no results to print"))?;
    let mut columns = Vec::new();
    for item in items {
        match item.wildcard() {
            Some(which) => columns.extend(all(plot, which)),
            None => {
                let vector = eval(item, scope)?;
                columns.push(Vector { name: item.name().to_string(), ..vector });
            }
        }
    }
    if let Some(empty) = columns.iter().find(|c| c.values.is_empty()) {
        return Err(Problem::new(format!("'{}' has no values", brief(&empty.name))));
    }
    let scale = plot.scale().and_then(|k| vector(plot, k)).map(|v| Vector { values: Values::Real(v.values.real_parts().into()), ..v });
    let fits = |c: &Vector, rows: usize| c.values.len() == rows || c.values.len() == 1;
    let mut table = Table { title: title.to_string(), analysis: plot.kind(), columns: Vec::new() };
    if let Some(scale) = scale.filter(|s| !s.values.is_empty() && columns.iter().all(|c| fits(c, s.values.len()))) {
        let rows = scale.values.len();
        // The scale is there already.
        columns.retain(|c| !c.name.eq_ignore_ascii_case(&scale.name));
        columns.insert(0, scale);
        if let Some(grid) = grid.filter(|_| plot.kind() == Kind::Tran) {
            table.columns = on_grid(plot, columns, rows, grid)?;
            return Ok(table);
        }
        if let Some(marks) = plot.rows() {
            // They hold what has flowed. A table is read as what the signals were.
            let solved = || (0..rows).filter(|&k| marks.get(k) != Some(&Row::Within));
            let short = |c: Vector| if c.values.len() == rows { Vector { values: pick(&c.values, solved()), ..c } } else { c };
            columns = columns.into_iter().map(short).collect();
        }
    }
    let rows = columns.iter().map(|c| c.values.len()).max().unwrap_or(0);
    // A vector goes on with its last value.
    let longer = |c: Vector| if c.values.len() == rows { c } else { Vector { values: pick(&c.values, 0..rows), ..c } };
    table.columns = columns.into_iter().map(longer).collect();
    Ok(table)
}

/// What `all`, `allv` and `alli` stand for.
fn all(plot: &dyn Plotted, which: &str) -> Vec<Vector> {
    let unit = match which {
        "allv" => Some("V"),
        "alli" => Some("A"),
        _ => None,
    };
    let wanted = |k: &usize| Some(*k) != plot.scale() && unit.is_none_or(|u| plot.unit(*k) == u);
    (0..plot.count()).filter(wanted).filter_map(|k| vector(plot, k)).collect()
}

pub(crate) fn vector(plot: &dyn Plotted, k: usize) -> Option<Vector> {
    let values = match plot.real(k) {
        Some(v) => Values::Real(v.to_vec()),
        None => Values::Complex(plot.complex(k)?.as_chunks().0.to_vec()),
    };
    Some(Vector { turn: plot.turn(k), ..Vector::new(plot.name(k), plot.unit(k), values) })
}

pub(crate) fn pick(values: &Values, rows: impl Iterator<Item = usize>) -> Values {
    let rows = rows.map(|k| values.at(k));
    match values {
        Values::Real(_) => Values::Real(rows.map(|z| z[0]).collect()),
        Values::Complex(_) => Values::Complex(rows.collect()),
    }
}

/// The columns, of which the first is time, at start, start + step and so on, as far as the data
/// reaches.
pub(crate) fn on_grid(plot: &dyn Plotted, columns: Vec<Vector>, rows: usize, grid: (f64, f64, f64)) -> Result<Vec<Vector>, Problem> {
    let (start, step, stop) = grid;
    let solved = Rows::new(plot, true)?;
    let (low, high) = solved.range();
    let last = ((stop.min(high) - start) / step + SLIP).floor();
    let first = math::max(((low - start) / step - SLIP).ceil(), 0.0);
    let count = last - first + 1.0;
    if count.is_nan() || count > MOST_ROWS {
        return Err(Problem::new(format!("a table with {count:.0} rows: choose a larger step")));
    }
    let times: Vec<f64> = (0..math::max(count, 0.0) as usize).map(|k| start + (first + k as f64) * step).collect();
    let on_time = |values: Values| {
        let part = |k: usize| -> Result<Vec<f64>, Problem> {
            let part = Values::Real((0..values.len()).map(|row| values.at(row)[k]).collect());
            let curve = solved.curve(&part, rows, &mut false)?;
            // The last step may end one rounding beyond the data.
            Ok(times.iter().map(|&t| curve.at(t.clamp(low, high))).collect())
        };
        Ok(match values {
            Values::Real(_) => Values::Real(part(0)?),
            Values::Complex(_) => Values::Complex(part(0)?.into_iter().zip(part(1)?).map(|(re, im)| [re, im]).collect()),
        })
    };
    let mut out = Vec::with_capacity(columns.len());
    for (k, column) in columns.into_iter().enumerate() {
        let values = if k == 0 { Values::Real(times.clone()) } else { on_time(column.values)? };
        out.push(Vector { values, ..column });
    }
    Ok(out)
}

/// Width of the page that a heading is centred on, and of a column, as in ngspice.
const PAGE: usize = 80;
const COLUMN: usize = 16;

/// The table as ngspice prints it, without the date, so that two runs print the same, and
/// without page breaks: the columns are parted by tabs. A complex column becomes two, its real
/// and its imaginary part.
pub fn table_text(table: &Table) -> String {
    let mut names = Vec::new();
    let mut parts: Vec<(&Values, usize)> = Vec::new();
    for c in &table.columns {
        match &c.values {
            Values::Real(_) => names.push(c.name.clone()),
            Values::Complex(_) => names.extend([format!("re({})", c.name), format!("im({})", c.name)]),
        }
        parts.extend((0..names.len() - parts.len()).map(|k| (&c.values, k)));
    }
    let title = table.title.trim();
    let margin = " ".repeat(PAGE.saturating_sub(title.chars().count()) / 2);
    let line = "-".repeat(PAGE);
    let mut text = String::new();
    if !title.is_empty() {
        text += &format!("{margin}{title}\n");
    }
    text += &format!("{margin}{}\n{line}\nIndex   ", table.analysis.title());
    for name in &names {
        // Two names always have a blank between them.
        text += &format!("{name:<width$} ", width = COLUMN - 1);
    }
    text.truncate(text.trim_end().len());
    text += &format!("\n{line}\n");
    let rows = table.columns.first().map_or(0, |c| c.values.len());
    for row in 0..rows {
        text += &row.to_string();
        for (values, part) in &parts {
            text.push('\t');
            text += &number(values.at(row)[*part]);
        }
        text.push('\n');
    }
    text
}
