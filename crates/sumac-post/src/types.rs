/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The data that the parts of the simulator share about results. Nothing here computes.

use std::fmt;

/// The numbers of a vector.
#[derive(Clone, Debug, PartialEq)]
pub enum Values {
    Real(Vec<f64>),
    /// Real and imaginary part of each element.
    Complex(Vec<[f64; 2]>),
}

impl Values {
    pub fn len(&self) -> usize {
        match self {
            Values::Real(v) => v.len(),
            Values::Complex(v) => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Element `k` as real and imaginary part. The vector goes on with its last value.
    ///
    /// # Panics
    /// If the vector is empty.
    pub fn at(&self, k: usize) -> [f64; 2] {
        match self {
            Values::Real(v) => [v[k.min(v.len() - 1)], 0.0],
            Values::Complex(v) => v[k.min(v.len() - 1)],
        }
    }

    /// The real parts, without a copy where there is nothing else.
    pub fn real_parts(&self) -> std::borrow::Cow<'_, [f64]> {
        match self {
            Values::Real(v) => v.into(),
            Values::Complex(v) => v.iter().map(|z| z[0]).collect::<Vec<_>>().into(),
        }
    }
}

/// A row of numbers with a name: a signal of a plot, or what an expression made of signals.
#[derive(Clone, Debug, PartialEq)]
pub struct Vector {
    /// As a raw file writes it, `v(out)`, `i(v1)`, `time`; for a result, the text of its
    /// expression.
    pub name: String,
    /// Symbol of the unit, `V`, `A`, `s`, `Hz`; empty when there is none.
    pub unit: String,
    pub values: Values,
    /// Of a phase, by how much it jumps where it leaves the range that it is given in: 2 pi, 360
    /// in degrees, or that times a factor. `None` for all else.
    pub turn: Option<f64>,
}

impl Vector {
    pub fn new(name: impl Into<String>, unit: impl Into<String>, values: Values) -> Vector {
        Vector { name: name.into(), unit: unit.into(), values, turn: None }
    }
}

/// What a row of a plot is. Only a transient analysis has rows that are no points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// The circuit was solved here.
    Point,
    /// Solved just after a corner of a source, one rounding of time later.
    After,
    /// Nothing was solved here. The row is there so that the straight lines between the rows
    /// hold what has flowed; it is no measurement of that moment.
    Within,
}

/// Which analysis a plot or a measurement belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Op,
    Dc,
    Ac,
    Tran,
    /// Noise spectra over frequency.
    Noise,
    /// Noise summed over the band: one row.
    NoiseTotal,
    /// How an output follows a source at rest: one row.
    Tf,
    /// How an output follows the values of the elements: one row, or one for each frequency.
    Sens,
    /// Poles and zeros: one row.
    Pz,
    /// What `fft` made of a transient plot.
    Spectrum,
    Other,
}

/// One plot as an expression sees it. Its vectors may differ in length: what `let` adds to a
/// plot need not be as long as the signals.
pub trait Plotted {
    fn kind(&self) -> Kind;
    /// Number of vectors.
    fn count(&self) -> usize;
    fn name(&self, index: usize) -> &str;
    /// Symbol of the unit, empty when there is none.
    fn unit(&self, index: usize) -> &str;
    /// Position of a vector. Case is ignored, and every way a raw file or a user writes the
    /// name is found: `out` for `v(out)`, `v1#branch` for `i(v1)`, `i(x1.v1)` for `i(v.x1.v1)`.
    /// No function is applied: `vdb(out)` is not found here.
    fn find(&self, name: &str) -> Option<usize>;
    /// The numbers of a real vector; `None` if it is complex.
    fn real(&self, index: usize) -> Option<&[f64]>;
    /// The numbers of a complex vector, real and imaginary parts in turn; `None` if it is real.
    fn complex(&self, index: usize) -> Option<&[f64]>;
    /// The vector the others are drawn over: time, frequency, the swept value. `None` for an
    /// operating point, for summed noise and for a transfer function.
    fn scale(&self) -> Option<usize>;
    /// What each row of the signals is; `None` when every row is a point.
    fn rows(&self) -> Option<&[Row]>;
    /// See [`Vector::turn`].
    fn turn(&self, _index: usize) -> Option<f64> {
        None
    }
}

/// Everything an expression can name.
pub trait Scope {
    /// The plot a bare name is looked up in first.
    fn current(&self) -> Option<&dyn Plotted>;
    /// A plot by its name, `tran1`, `ac2`, `const`. Case is ignored.
    fn plot(&self, name: &str) -> Option<&dyn Plotted>;
    /// A function the user made with `define`, by name and number of arguments.
    fn function(&self, name: &str, arguments: usize) -> Option<&Function>;
    /// A number known by name that is no vector: a parameter of the circuit's top level, an
    /// earlier measurement. Only cards see these; inside a block there are none.
    fn parameter(&self, name: &str) -> Option<f64>;
    /// Whether a phase is given in degrees, not radians.
    fn degrees(&self) -> bool;
    /// The next of a row of random numbers, spread evenly between 0 and 1, both left out. Only a
    /// block draws numbers: a card gives the same result each time it is read.
    fn random(&self) -> Option<f64> {
        None
    }
}

/// A function made with `define name(a, b) body`.
#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    pub name: String,
    pub arguments: Vec<String>,
    /// The expression, as written.
    pub body: String,
}

/// The result of one measurement.
#[derive(Clone, Debug, PartialEq)]
pub struct Measured {
    pub name: String,
    pub analysis: Kind,
    /// The form of the measurement in lower case: `trig-targ`, `find-when`, `find-at`, `when`,
    /// `avg`, `rms`, `min`, `max`, `pp`, `integ`, `deriv-at`, `deriv-when`, `param`, `min_at`,
    /// `max_at`.
    pub form: String,
    /// `None` when the measurement failed; `why` then says why.
    pub value: Option<f64>,
    /// Where on the scale the value was found, for the forms that look for a place.
    pub at: Option<f64>,
    /// The ends of the window that was used, cut to the data, for the forms over a window.
    pub from: Option<f64>,
    pub to: Option<f64>,
    /// The two places whose distance `trig-targ` gives.
    pub trig: Option<f64>,
    pub targ: Option<f64>,
    pub why: Option<String>,
}

/// What a `.print` card or a `print` command asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    /// Title of the circuit.
    pub title: String,
    pub analysis: Kind,
    /// The first is the scale when the plot has one. All are equally long.
    pub columns: Vec<Vector>,
}

/// One line of a Fourier analysis.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Harmonic {
    /// 0 is the mean, 1 the fundamental.
    pub number: usize,
    pub frequency: f64,
    pub magnitude: f64,
    /// In degrees.
    pub phase: f64,
    /// Magnitude divided by that of the fundamental.
    pub relative_magnitude: f64,
    /// Phase less that of the fundamental, in degrees.
    pub relative_phase: f64,
}

/// What `.four` or `fourier` found in one signal.
#[derive(Clone, Debug, PartialEq)]
pub struct Fourier {
    pub signal: String,
    pub fundamental: f64,
    /// Total harmonic distortion in percent.
    pub thd: f64,
    pub harmonics: Vec<Harmonic>,
}

/// Why something could not be read or worked out, in words for the user.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub message: String,
}

impl Problem {
    pub fn new(message: impl Into<String>) -> Problem {
        Problem { message: message.into() }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Problem {}
