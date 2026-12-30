/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What a deck gives: for each step of its sweep the plots, what was worked out from them, and
//! what the deck printed.

use crate::data::PlotInfo;
use crate::raw::{Format, RawWriter};
use crate::run::quote;
use crate::{Error, Mark, Run, Sink};
use sumac_netlist::show;
use sumac_post::{Fourier, Measured, Table};
use sumac_script::Shown;
use std::path::{Path, PathBuf};

/// Everything a deck asked for. Nothing in here has been printed.
#[derive(Clone, Debug, Default)]
pub struct Outcome {
    /// One per step, in the order of the steps; exactly one when nothing is swept.
    pub steps: Vec<Step>,
    /// Each sentence once, however many steps said it.
    pub warnings: Vec<String>,
    /// The same of [`Run::notes`], about states that the circuit does not stay in.
    pub notes: Vec<String>,
}

/// One run of the deck with fixed values.
#[derive(Clone, Debug, Default)]
pub struct Step {
    pub index: usize,
    /// What it ran with, innermost loop first: `("rx", 2000.0)`, `("temp", 85.0)`,
    /// `("r1", 3000.0)`, `("rm(tc1)", 0.02)`.
    pub values: Vec<(String, f64)>,
    /// The plots in the order they were made. `None` if the circuit could not be built with
    /// these values.
    pub run: Option<Run>,
    /// A name for each plot of `run`, as ngspice gives it: `op1`, `tran1`, `noise1`, `noise2`.
    /// Single numbers that a block has put beside the waveforms of `tran1` are `tran1[1]`.
    pub names: Vec<String>,
    pub measured: Vec<Measured>,
    pub tables: Vec<Table>,
    pub fourier: Vec<Fourier>,
    /// What a block printed, in order.
    pub output: Vec<Line>,
    /// The number after `quit`, 0 without one; `None` if the deck did not quit.
    pub quit: Option<i32>,
    /// Why the step ended early. What was made until then is kept.
    pub error: Option<Error>,
    /// How far each plot goes, where its rows were not kept.
    pub(crate) extents: Vec<Extent>,
    /// How many of each kind of result, from the first, are of the block. The others come from
    /// the cards after it.
    pub(crate) shown: Shown,
    /// The files that a block began, not those it only added to.
    pub(crate) files: Vec<PathBuf>,
}

/// A line that a block printed.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// It says what went wrong.
    pub error: bool,
    pub text: String,
}

/// How far a plot goes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Extent {
    pub rows: usize,
    /// The first signal, which is the scale if the plot has one, in the first row and in the
    /// last.
    pub first: f64,
    pub last: f64,
}

impl Extent {
    /// One more row.
    pub(crate) fn add(&mut self, row: &[f64]) {
        let scale = row.first().copied().unwrap_or(0.0);
        (self.rows, self.last) = (self.rows + 1, scale);
        if self.rows == 1 {
            self.first = scale;
        }
    }
}

/// What a deck may do.
#[derive(Clone, Debug)]
pub struct Rules {
    /// Files may be written outside the working folder. Off unless the user says so.
    pub write_outside: bool,
    /// Passes of one loop of a block after which it is taken for endless.
    pub loop_limit: u64,
    /// Files that the caller writes when all has ended. The deck may not write there.
    pub outputs: Vec<PathBuf>,
}

/// A loop that does nothing but count gets there within seconds, and no loop that simulates
/// gets there at all.
const LOOP_LIMIT: u64 = 1_000_000;

impl Default for Rules {
    fn default() -> Rules {
        Rules { write_outside: false, loop_limit: LOOP_LIMIT, outputs: Vec::new() }
    }
}

impl Outcome {
    /// The first failure, if any step failed.
    pub fn error(&self) -> Option<&Error> {
        self.steps.iter().find_map(|s| s.error.as_ref())
    }
}

impl Step {
    /// Last recorded scale value of the first plot, if any row was emitted.
    pub fn reached_scale(&self) -> Option<f64> {
        self.extents.first().filter(|e| e.rows > 0).map(|e| e.last)
    }
}

impl Outcome {

    /// Write the plots of all steps to one raw file, step after step. The title of each plot of a
    /// swept deck ends with the step, `rc lowpass [step 2 of 6: rx=2000 temp=85]`.
    pub fn write_raw(&self, path: &Path, format: Format) -> Result<(), Error> {
        for run in self.steps.iter().filter_map(|s| s.run.as_ref()) {
            run.inputs.check_output(path)?;
        }
        if self.steps.iter().filter_map(|s| s.run.as_ref()).all(|r| r.plots.is_empty()) {
            return Err(Error::state(format!("{}: not written, there are no results", path.display())));
        }
        let mut writer = RawWriter::create(path, format)?;
        for step in &self.steps {
            step.hand_over(self.steps.len(), &mut writer)?;
        }
        writer.finish()
    }
}

impl Step {
    /// What it ran with, `rx=2000 temp=85`. Each number is the shortest text that reads back as
    /// the same number, so that it can be given to a run of its own.
    pub fn label(&self) -> String {
        let one = |(name, value): &(String, f64)| format!("{name}={}", show(*value));
        self.values.iter().map(one).collect::<Vec<_>>().join(" ")
    }

    /// `[step 2 of 6: rx=2000 temp=85]`
    pub(crate) fn place(&self, of: usize) -> String {
        format!("[step {} of {of}: {}]", self.index + 1, self.label())
    }

    /// How far plot `k` of the run goes. Known even if its rows were not kept because nobody
    /// asked for them: then the plot has its signals and no numbers.
    pub fn extent(&self, k: usize) -> Option<Extent> {
        let known = self.extents.get(k).copied().or_else(|| {
            let plot = self.run.as_ref()?.plots.get(k)?;
            let (rows, width) = (plot.points(), plot.info.width());
            let scale = plot.columns.first().filter(|_| rows > 0)?;
            Some(Extent { rows, first: scale[0], last: scale[(rows - 1) * width] })
        });
        known.filter(|e| e.rows > 0)
    }

    /// Hand the plots to `sink` as if they were just being made. What [`Step::extent`] says is
    /// then how far they go there.
    pub(crate) fn replay(&mut self, of: usize, sink: &mut dyn Sink) -> Result<(), Error> {
        self.extents = self.hand_over(of, sink)?;
        Ok(())
    }

    /// The same. Gives how far each plot goes in `sink`, which may not want every row.
    fn hand_over(&self, of: usize, sink: &mut dyn Sink) -> Result<Vec<Extent>, Error> {
        let mut extents = Vec::new();
        let Some(run) = &self.run else { return Ok(extents) };
        let mut row = Vec::new();
        for (k, plot) in run.plots.iter().enumerate() {
            sink.begin(&self.titled(of, &plot.info))?;
            let width = plot.info.width();
            let mut extent = Extent::default();
            for (at, &mark) in plot.marks.iter().enumerate() {
                if mark != Mark::Point && sink.points_only() {
                    continue;
                }
                row.clear();
                row.extend(plot.columns.iter().flat_map(|c| &c[at * width..(at + 1) * width]));
                extent.add(&row);
                sink.row(&row, mark)?;
            }
            extents.push(extent);
            if let Some(e) = run.plot_error(k) {
                sink.incomplete(e);
            }
            sink.end()?;
        }
        Ok(extents)
    }

    /// What is kept of a step that has been shown, for a table over all of them: its values, what
    /// was measured, how it ended, and the names of its plots with [`Step::extent`] of each. So a
    /// long sweep takes no more memory for a large circuit than for a small one.
    pub fn summary(self) -> Step {
        let extents = (0..self.names.len()).map(|k| self.extent(k).unwrap_or_default()).collect();
        Step { extents, run: None, tables: Vec::new(), fourier: Vec::new(), output: Vec::new(), ..self }
    }

    /// Size and cost of the run, `{"step":2,"values":"rx=2000","stats":{...}}`.
    pub fn stats_json(&self) -> String {
        let stats = self.run.as_ref().map_or("null".into(), |r| r.stats.to_json());
        format!("{{\"step\":{},\"values\":{},\"stats\":{stats}}}", self.index + 1, quote(&self.label()))
    }

    /// The heading of a plot, with the step in its title if the deck is swept.
    pub(crate) fn titled(&self, of: usize, info: &PlotInfo) -> PlotInfo {
        let mut info = info.clone();
        if !self.values.is_empty() {
            info.title = format!("{} {}", info.title, self.place(of)).trim_start().to_string();
        }
        info
    }
}
