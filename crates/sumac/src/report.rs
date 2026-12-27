/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What a person or another program is shown of an outcome: text and JSON.
//!
//! The command shows each step as soon as it has ended and does not keep its plots, so the text
//! of an outcome is made of a head, one part for each step, and a tail.

use crate::after::kind;
use crate::outcome::{Outcome, Step};
use crate::Plot;
use sumac_netlist::show;
use sumac_post::{engineering, figure, fourier_text, places, table_text, Fourier, Kind, Measured, Table, Values};
use std::fmt::Write;
use std::path::Path;

/// What the command knows and an outcome does not.
#[derive(Clone, Debug, Default)]
pub struct About {
    /// The deck, as the user named it.
    pub deck: String,
    /// Title of the circuit.
    pub title: String,
    /// Name and version of the program, `sumac 0.0.3`.
    pub program: String,
    /// The waveforms go to a raw file, so nobody has to be told how to get them.
    pub raw: bool,
    /// The exit code of the command.
    pub exit: i32,
}

impl About {
    /// What stands before the first step.
    pub fn head(&self) -> String {
        if self.title.trim().is_empty() { String::new() } else { format!("{}\n", self.title.trim()) }
    }

    /// What stands after the last step: for a swept deck all measurements in one table, and how
    /// to get the waveforms. The steps need no plots, only what [`Step::extent`] says of them.
    pub fn tail(&self, steps: &[Step]) -> String {
        let mut out = if steps.len() > 1 { all_measurements(steps) } else { String::new() };
        let waveforms = steps.iter().any(|s| (0..s.names.len()).any(|k| s.extent(k).is_some_and(|e| e.rows > 1)));
        if waveforms && !self.raw {
            let stem = Path::new(&self.deck).file_stem().map_or("out".into(), |s| s.to_string_lossy());
            let quote = if stem.contains(char::is_whitespace) { "'" } else { "" };
            let _ = writeln!(
                out,
                "waveforms: add --raw {quote}{stem}.raw{quote} and open it in a viewer; --json gives all the rest as data"
            );
        }
        out
    }

    /// The whole outcome as one object, from what [`Step::json`] made of each step.
    pub fn json(&self, steps: &[String], warnings: &[String]) -> String {
        let head = object(&[
            ("format", FORMAT.to_string()),
            ("program", string(&self.program)),
            ("deck", string(&self.deck)),
            ("title", string(&self.title)),
            ("exit", self.exit.to_string()),
            ("warnings", list(warnings.iter().map(|w| string(w)))),
        ]);
        format!("{},\n \"steps\": [\n{}\n]}}", head.trim_end_matches('}'), steps.join(",\n"))
    }
}

/// Goes up when a field of the JSON changes its meaning, not when one is added.
const FORMAT: u32 = 1;

impl Step {
    /// One step as text: what its block printed, its plots, measurements and tables. `of` is the
    /// number of steps; with more than one the text begins with the values of this one. The rows
    /// of a plot may be missing: see [`Step::extent`].
    pub fn text(&self, of: usize) -> String {
        let said: String = self.output.iter().filter(|l| !l.error).map(|l| format!("{}\n", l.text)).collect();
        self.heading(of) + &said + &self.rest()
    }

    fn heading(&self, of: usize) -> String {
        if of > 1 { format!("step {} of {of}: {}\n", self.index + 1, self.label()) } else { String::new() }
    }

    /// The same without what a block printed, for a caller who has shown it as it came
    /// ([`crate::Control::on_line`]).
    pub fn rest(&self) -> String {
        let mut out = String::new();
        // A block shows what it wants to have seen.
        if self.output.is_empty() {
            for (k, plot) in self.run.iter().flat_map(|r| &r.plots).enumerate() {
                out += &self.plot_text(k, plot);
            }
        }
        // Nor is said again what it has shown.
        out.extend(self.tables[self.shown.tables..].iter().map(table_text));
        out.extend(self.fourier[self.shown.fourier..].iter().map(fourier_text));
        let plots: Vec<_> = self.run.iter().flat_map(|r| &r.plots).map(|p| kind(&p.info)).zip(&self.names).skip(self.shown.plots).collect();
        out + &measurements(&self.measured[self.shown.measured..], &plots)
    }

    /// An operating point with its values, any other plot in one line.
    fn plot_text(&self, k: usize, plot: &Plot) -> String {
        let kind = kind(&plot.info);
        let Some(extent) = self.extent(k) else { return format!("{}: no rows\n", kind.heading()) };
        let signals = &plot.info.signals;
        if extent.rows == 1 && matches!(kind, Kind::Op | Kind::NoiseTotal | Kind::Tf | Kind::Sens | Kind::Pz) {
            let width = signals.iter().map(|s| s.name.chars().count()).max().unwrap_or(0);
            let mut out = format!("{}\n", kind.heading());
            for (signal, column) in signals.iter().zip(&plot.columns) {
                let value = match column[..] {
                    [re, im] => format!("{:>13}, {:>13}", figure(re), figure(im)),
                    _ => format!("{:>13}", figure(column[0])),
                };
                let line = format!("  {:<width$}    {value} {}", signal.name, signal.unit.symbol());
                out += line.trim_end();
                out += "\n";
            }
            return out;
        }
        let unit = signals.first().map_or("", |s| s.unit.symbol());
        let range = match extent.rows {
            1 => engineering(extent.first, unit),
            _ => format!("{} to {}", engineering(extent.first, unit), engineering(extent.last, unit)),
        };
        let broken = if self.run.as_ref().is_some_and(|r| r.plot_error(k).is_some()) { ", incomplete" } else { "" };
        format!("{}: {range}, {}{broken}\n", kind.heading(), count(extent.rows, "row"))
    }

    /// One step as a JSON object.
    pub fn json(&self) -> String {
        let plots = self.run.iter().flat_map(|r| &r.plots).enumerate();
        object(&[
            ("index", self.index.to_string()),
            ("values", object(&self.values.iter().map(|(name, x)| (name.as_str(), number(*x))).collect::<Vec<_>>())),
            ("error", self.error.as_ref().map_or(null(), |e| string(&e.to_string()))),
            ("quit", self.quit.map_or(null(), |code| code.to_string())),
            ("plots", list(plots.map(|(k, plot)| self.plot_json(k, plot)))),
            ("measures", list(self.measured.iter().map(measure_json))),
            ("tables", list(self.tables.iter().map(table_json))),
            ("fourier", list(self.fourier.iter().map(fourier_json))),
            ("output", list(self.output.iter().map(|l| object(&[("error", l.error.to_string()), ("text", string(&l.text))])))),
        ])
    }

    fn plot_json(&self, k: usize, plot: &Plot) -> String {
        let rows = self.extent(k).map_or(0, |e| e.rows);
        let signal = |(j, signal): (usize, &crate::Signal)| {
            let mut fields = vec![("name", string(&signal.name)), ("unit", string(signal.unit.symbol()))];
            if rows == 1 {
                let value = match plot.columns[j][..] {
                    [x] => number(x),
                    [re, im] => complex([re, im]),
                    _ => null(),
                };
                fields.push(("value", value));
            }
            object(&fields)
        };
        let complete = self.run.as_ref().is_some_and(|r| r.plot_error(k).is_none());
        object(&[
            ("name", string(self.names.get(k).map_or("", String::as_str))),
            ("kind", string(kind(&plot.info).word())),
            ("rows", rows.to_string()),
            ("complete", complete.to_string()),
            ("signals", list(plot.info.signals.iter().enumerate().map(signal))),
        ])
    }
}

impl Outcome {
    pub fn text(&self, about: &About) -> String {
        let of = self.steps.len();
        let steps: String = self.steps.iter().map(|s| s.text(of)).collect();
        about.head() + &steps + &about.tail(&self.steps)
    }

    pub fn json(&self, about: &About) -> String {
        about.json(&self.steps.iter().map(Step::json).collect::<Vec<_>>(), &self.warnings)
    }
}

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// The measurements of one step, those of each plot under a heading of their own.
fn measurements(all: &[Measured], plots: &[(Kind, &String)]) -> String {
    let mut out = String::new();
    let mut rest = all;
    let mut shown: Vec<&String> = Vec::new();
    while let Some(first) = rest.first() {
        let kind = first.analysis;
        // Every card measures on each plot of its analysis.
        let same: Vec<&String> = plots.iter().filter(|p| p.0 == kind).map(|p| p.1).collect();
        let count = all.iter().filter(|m| m.analysis == kind).count();
        let each = if same.len() > 1 && count % same.len() == 0 { count / same.len() } else { count };
        let end = rest.iter().take(each).take_while(|m| m.analysis == kind).count();
        let (group, others) = rest.split_at(end);
        rest = others;
        out += "measurements";
        if kind != Kind::Other {
            out += &format!(", {}", kind.heading());
        }
        if each < count {
            if let Some(name) = same.into_iter().find(|name| !shown.contains(name)) {
                out += &format!(" {name}");
                shown.push(name);
            }
        }
        out += "\n";
        let width = group.iter().map(|m| m.name.chars().count()).max().unwrap_or(0);
        for m in group {
            let _ = match m.value {
                Some(x) => writeln!(out, "  {:<width$} = {:>13}{}", m.name, figure(x), places(m, "   ")),
                None => writeln!(out, "  {:<width$}    failed: {}", m.name, m.why.as_deref().unwrap_or("no reason is known")),
            };
        }
    }
    out
}

/// The measurements of a swept deck in one table, a row for each step.
fn all_measurements(steps: &[Step]) -> String {
    // A name counts once for each plot that gives it.
    let numbered = |s: &Step| -> Vec<(String, usize)> {
        let nth = |k: usize| s.measured[..k].iter().filter(|m| m.name == s.measured[k].name).count();
        (0..s.measured.len()).map(|k| (s.measured[k].name.clone(), nth(k))).collect()
    };
    let mut names: Vec<(String, usize)> = Vec::new();
    let mut swept: Vec<&str> = Vec::new();
    for step in steps {
        for name in numbered(step) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        for (name, _) in &step.values {
            if !swept.contains(&name.as_str()) {
                swept.push(name);
            }
        }
    }
    if names.is_empty() {
        return String::new();
    }
    let mut rows = vec![vec!["step".to_string()]];
    rows[0].extend(swept.iter().map(ToString::to_string).chain(names.iter().map(|n| n.0.clone())));
    for step in steps {
        let mut row = vec![(step.index + 1).to_string()];
        let value = |name: &&str| step.values.iter().find(|v| v.0 == **name).map_or("-".to_string(), |v| show(v.1));
        row.extend(swept.iter().map(value));
        let mine = numbered(step);
        row.extend(names.iter().map(|name| match mine.iter().position(|n| n == name).map(|k| step.measured[k].value) {
            Some(Some(x)) => figure(x),
            Some(None) => "failed".to_string(),
            None => "-".to_string(),
        }));
        rows.push(row);
    }
    let widths: Vec<usize> = (0..rows[0].len()).map(|c| rows.iter().map(|r| r[c].chars().count()).max().unwrap_or(0)).collect();
    let mut out = "measurements of all steps\n".to_string();
    for row in &rows {
        let cells = row.iter().zip(&widths).map(|(cell, width)| format!("  {cell:>width$}"));
        out += &cells.collect::<String>();
        out += "\n";
    }
    out
}

// ---- JSON

fn null() -> String {
    "null".to_string()
}

/// Reads back as the same number. JSON has none that is not finite.
fn number(x: f64) -> String {
    if x.is_finite() { format!("{x:?}") } else { null() }
}

fn optional(x: Option<f64>) -> String {
    x.map_or(null(), number)
}

fn complex([re, im]: [f64; 2]) -> String {
    format!("[{}, {}]", number(re), number(im))
}

fn string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn list(items: impl Iterator<Item = String>) -> String {
    format!("[{}]", items.collect::<Vec<_>>().join(", "))
}

fn object(fields: &[(&str, String)]) -> String {
    let fields = fields.iter().map(|(name, value)| format!("{}: {value}", string(name)));
    format!("{{{}}}", fields.collect::<Vec<_>>().join(", "))
}

fn measure_json(m: &Measured) -> String {
    object(&[
        ("name", string(&m.name)),
        ("analysis", string(m.analysis.word())),
        ("form", string(&m.form)),
        ("value", optional(m.value)),
        ("at", optional(m.at)),
        ("from", optional(m.from)),
        ("to", optional(m.to)),
        ("trig", optional(m.trig)),
        ("targ", optional(m.targ)),
        ("why", m.why.as_deref().map_or(null(), string)),
    ])
}

fn table_json(t: &Table) -> String {
    let data = |values: &Values| match values {
        Values::Real(v) => list(v.iter().map(|x| number(*x))),
        Values::Complex(v) => list(v.iter().map(|z| complex(*z))),
    };
    object(&[
        ("analysis", string(t.analysis.word())),
        ("columns", list(t.columns.iter().map(|c| string(&c.name)))),
        ("units", list(t.columns.iter().map(|c| string(&c.unit)))),
        ("data", list(t.columns.iter().map(|c| data(&c.values)))),
    ])
}

fn fourier_json(f: &Fourier) -> String {
    let harmonics = f.harmonics.iter().map(|h| {
        object(&[
            ("number", h.number.to_string()),
            ("frequency", number(h.frequency)),
            ("magnitude", number(h.magnitude)),
            ("phase", number(h.phase)),
            ("relative_magnitude", number(h.relative_magnitude)),
            ("relative_phase", number(h.relative_phase)),
        ])
    });
    object(&[
        ("signal", string(&f.signal)),
        ("fundamental", number(f.fundamental)),
        ("thd", number(f.thd)),
        ("harmonics", list(harmonics)),
    ])
}
