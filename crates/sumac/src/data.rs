/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Result data: named signals with units, one column of numbers each.

use crate::Error;
use sumac_engine::Mark;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    None,
    Volt,
    Ampere,
    Second,
    Hertz,
    Celsius,
    /// Noise density, V per square root of a hertz.
    VoltPerRootHertz,
    AmperePerRootHertz,
    Ohm,
    Siemens,
    RadPerSecond,
}

impl Unit {
    pub fn symbol(self) -> &'static str {
        match self {
            Unit::None => "",
            Unit::Volt => "V",
            Unit::Ampere => "A",
            Unit::Second => "s",
            Unit::Hertz => "Hz",
            Unit::Celsius => "degC",
            Unit::VoltPerRootHertz => "V/sqrt(Hz)",
            Unit::AmperePerRootHertz => "A/sqrt(Hz)",
            Unit::Ohm => "Ohm",
            Unit::Siemens => "S",
            Unit::RadPerSecond => "rad/s",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Signal {
    /// As in a SPICE3 raw file: `v(out)`, `i(v1)`, `time`, `frequency`.
    pub name: String,
    pub unit: Unit,
}

impl Signal {
    pub fn new(name: impl Into<String>, unit: Unit) -> Signal {
        Signal { name: name.into(), unit }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlotKind {
    OperatingPoint,
    DcSweep,
    Ac,
    Transient,
    NoiseSpectrum,
    NoiseTotal,
    TransferFunction,
    Sensitivity,
    PoleZero,
}

impl PlotKind {
    /// The name ngspice gives the plot.
    pub fn title(self) -> &'static str {
        match self {
            PlotKind::OperatingPoint => "Operating Point",
            PlotKind::DcSweep => "DC transfer characteristic",
            PlotKind::Ac => "AC Analysis",
            PlotKind::Transient => "Transient Analysis",
            PlotKind::NoiseSpectrum => "Noise Spectral Density Curves",
            PlotKind::NoiseTotal => "Integrated Noise",
            PlotKind::TransferFunction => "Transfer Function",
            PlotKind::Sensitivity => "Sensitivity Analysis",
            PlotKind::PoleZero => "Pole-Zero Analysis",
        }
    }
}

/// What a plot contains, known before its first point.
#[derive(Clone, Debug, PartialEq)]
pub struct PlotInfo {
    /// Title of the circuit.
    pub title: String,
    /// Name of the plot, such as `Transient Analysis`.
    pub name: String,
    /// Each value is a pair, real and imaginary.
    pub complex: bool,
    /// Except for an operating point, integrated noise, a transfer function and what was found at
    /// an operating point, the first is the independent variable.
    pub signals: Vec<Signal>,
}

impl PlotInfo {
    /// Position of a signal: see [`Plot::find`].
    pub fn find(&self, name: &str) -> Option<usize> {
        crate::signals::find(self.signals.iter().map(|s| s.name.as_str()), name)
    }
    /// Numbers per value: 2 if complex, else 1.
    pub fn width(&self) -> usize {
        1 + self.complex as usize
    }
}

/// Receives results while an analysis runs.
pub trait Sink {
    /// What the plot of a transient analysis will be, before its first step. `begin` comes only with the
    /// first row, which may be the end of a long run: what cannot be done has to be refused here.
    fn announce(&mut self, _info: &PlotInfo) -> Result<(), Error> {
        Ok(())
    }
    fn begin(&mut self, info: &PlotInfo) -> Result<(), Error>;
    /// One value of every signal, `signals.len() * width()` numbers.
    fn point(&mut self, row: &[f64]) -> Result<(), Error>;
    /// The same for a row of a transient analysis, which may be there only so that the lines between
    /// the rows hold the charge that has flowed: see [`Mark`]. Who does not mind takes it for a
    /// point.
    fn row(&mut self, row: &[f64], _mark: Mark) -> Result<(), Error> {
        self.point(row)
    }
    /// Whether to leave out the rows that are no points. They are for whoever asks how much has
    /// flowed, and in the way of whoever asks what a signal was at some moment.
    fn points_only(&self) -> bool {
        false
    }
    /// The analysis stopped before its end, for this reason. Called just before
    /// `end`.
    fn incomplete(&mut self, _why: &Error) {}
    /// Called after the last point, also when the analysis failed half way.
    fn end(&mut self) -> Result<(), Error>;
}

/// One finished set of results, stored column by column.
#[derive(Clone, Debug, PartialEq)]
pub struct Plot {
    pub info: PlotInfo,
    /// One per signal; complex columns alternate real and imaginary parts.
    pub columns: Vec<Vec<f64>>,
    /// What each row is. In a transient analysis some are no points: see [`Mark`].
    pub marks: Vec<Mark>,
}

impl Plot {
    pub fn new(info: PlotInfo) -> Plot {
        let columns = vec![Vec::new(); info.signals.len()];
        Plot { info, columns, marks: Vec::new() }
    }
    /// Number of rows.
    pub fn points(&self) -> usize {
        self.marks.len()
    }
    pub(crate) fn push(&mut self, row: &[f64], mark: Mark) {
        for (column, value) in self.columns.iter_mut().zip(row.chunks_exact(self.info.width())) {
            column.extend_from_slice(value);
        }
        self.marks.push(mark);
    }
    /// The same without the rows at which nothing was solved: for whoever asks what a signal was, and
    /// not how much has flowed.
    pub fn only_points(mut self) -> Plot {
        let width = self.info.width();
        for column in &mut self.columns {
            let mut k = 0..;
            column.retain(|_| self.marks[k.next().unwrap() / width] == Mark::Point);
        }
        self.marks.retain(|m| *m == Mark::Point);
        self
    }
    /// Position of a signal. Case is ignored; `out` means `v(out)`, and a source
    /// inside a subcircuit may be named `i(x1.v1)` or, as ngspice writes it,
    /// `i(v.x1.v1)`.
    pub fn find(&self, name: &str) -> Option<usize> {
        self.info.find(name)
    }
    pub fn signal(&self, name: &str) -> Option<&[f64]> {
        self.find(name).map(|k| &self.columns[k][..])
    }
}

/// A sink that keeps everything.
#[derive(Default)]
pub struct Memory {
    pub plots: Vec<Plot>,
}

impl Sink for Memory {
    fn begin(&mut self, info: &PlotInfo) -> Result<(), Error> {
        self.plots.push(Plot::new(info.clone()));
        Ok(())
    }
    fn point(&mut self, row: &[f64]) -> Result<(), Error> {
        self.row(row, Mark::Point)
    }
    fn row(&mut self, row: &[f64], mark: Mark) -> Result<(), Error> {
        self.plots.last_mut().expect("point before begin").push(row, mark);
        Ok(())
    }
    fn end(&mut self) -> Result<(), Error> {
        Ok(())
    }
}
