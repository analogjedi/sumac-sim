/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What is worked out from the results of a simulation: expressions over whole vectors,
//! measurements, printed tables and spectra. It runs no simulation and prints nothing.

#![forbid(unsafe_code)]

mod curve;
mod cycle;
mod eval;
mod expr;
mod format;
mod functions;
mod kind;
mod measure;
mod number;
mod spectrum;
mod table;
mod types;

pub use cycle::{CycleAccumulator, CycleEdge, CycleSignal, CycleSummary, CycleTrigger, CycleView};
pub use eval::{eval, scalar, CONSTANTS};
pub use expr::{calls, names, parse, parse_list, signals, Expr};
pub use format::{digits, engineering, figure, number, short};
pub use functions::built_in;
pub use measure::{lacks_analysis, line, parse_measure, places, Measure};
pub use spectrum::{causal_sum, fft, fourier, fourier_text, linearize, parse_fourier, Window, HARMONICS};
pub use table::{table, table_text};
pub use types::{Fourier, Function, Harmonic, Kind, Measured, Plotted, Problem, Row, Scope, Table, Values, Vector};
