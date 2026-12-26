/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! One run of a deck with fixed values: its analyses, then what its cards make of them; or its
//! `.control` block.

use crate::outcome::{Extent, Rules, Step};
use crate::{after, session, Control, Design, Error, Mark, Plot, PlotInfo, Run, Sink};
use std::time::Instant;

/// Run the deck once with the values that `design` has. The plots are kept.
pub(crate) fn pass(design: &Design, rules: &Rules, control: &mut Control<'_>) -> Step {
    pass_into(design, rules, control, None)
}

/// The same, with the plots going to `sink` while they are made. Then the step keeps the rows
/// of a plot only if a card of the deck has to see them: a long run can be larger than the
/// memory. It always knows how far each plot goes ([`Step::extent`]).
pub(crate) fn pass_into(design: &Design, rules: &Rules, control: &mut Control<'_>, sink: Option<&mut dyn Sink>) -> Step {
    if session::wanted(design) {
        let mut step = session::block(design, rules, control);
        // A block looks at whole plots, and may throw them away again. They are written when it
        // has ended.
        if let Some(Err(e)) = sink.map(|sink| step.replay(1, sink)) {
            step.error.get_or_insert(e);
        }
        return step;
    }
    let started = Instant::now();
    let failed = |e| Step { error: Some(e), ..Step::default() };
    let circuit = match design.circuit() {
        Ok(circuit) => circuit,
        Err(e) => return failed(e),
    };
    let mut keep = Keep { all: sink.is_none() || after::wanted(&circuit), plots: Vec::new(), extents: Vec::new(), sink };
    let mut run = match design.run_circuit(&circuit, started, &mut keep, control) {
        Ok(run) => run,
        Err(e) => return failed(e),
    };
    run.plots = keep.plots;
    let after = after::cards(&circuit, &run);
    run.warnings.extend(after.warnings);
    Step {
        names: plot_names(&run),
        measured: after.measured,
        tables: after.tables,
        fourier: after.fourier,
        // That it was cancelled matters more than what failed before.
        error: run.cancelled().or(run.error()).cloned(),
        extents: keep.extents,
        run: Some(run),
        ..Step::default()
    }
}

/// Keeps the plots of a pass and hands them on.
struct Keep<'a> {
    /// Every row, not only those of plots that have a single one.
    all: bool,
    plots: Vec<Plot>,
    extents: Vec<Extent>,
    sink: Option<&'a mut dyn Sink>,
}

impl Sink for Keep<'_> {
    fn begin(&mut self, info: &PlotInfo) -> Result<(), Error> {
        self.plots.push(Plot::new(info.clone()));
        self.extents.push(Extent::default());
        self.sink.as_mut().map_or(Ok(()), |s| s.begin(info))
    }
    fn point(&mut self, row: &[f64]) -> Result<(), Error> {
        self.row(row, Mark::Point)
    }
    fn row(&mut self, row: &[f64], mark: Mark) -> Result<(), Error> {
        let (Some(plot), Some(extent)) = (self.plots.last_mut(), self.extents.last_mut()) else {
            unreachable!("a plot begins before its first point")
        };
        if self.all {
            plot.push(row, mark);
        }
        // Some rows may be here for the cards alone.
        if mark != Mark::Point && self.sink.as_ref().is_some_and(|s| s.points_only()) {
            return Ok(());
        }
        extent.add(row);
        if !self.all && extent.rows == 1 {
            plot.push(row, mark);
        } else if !self.all && extent.rows == 2 {
            // It is no table of values, and half a plot would be worse than none.
            *plot = Plot::new(plot.info.clone());
        }
        self.sink.as_mut().map_or(Ok(()), |s| s.row(row, mark))
    }
    /// What the cards measure does not depend on which rows somebody wants in a file.
    fn points_only(&self) -> bool {
        !self.all && self.sink.as_ref().is_some_and(|s| s.points_only())
    }
    fn incomplete(&mut self, why: &Error) {
        if let Some(s) = &mut self.sink {
            s.incomplete(why);
        }
    }
    fn end(&mut self) -> Result<(), Error> {
        self.sink.as_mut().map_or(Ok(()), |s| s.end())
    }
}

/// The names ngspice gives to plots: the kind and a number. There is one number for all kinds,
/// and it goes up only when the name is taken: `op1`, `tran1`, `op2`, `ac2`.
pub(crate) fn plot_names(run: &Run) -> Vec<String> {
    let mut number = 1;
    let mut names: Vec<String> = Vec::new();
    for &analysis in &run.plot_analysis {
        let kind = run.stats.analyses[analysis].analysis;
        while names.contains(&format!("{kind}{number}")) {
            number += 1;
        }
        names.push(format!("{kind}{number}"));
    }
    names
}
