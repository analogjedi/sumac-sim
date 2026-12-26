/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The language between `.control` and `.endc`, as ngspice has it.
//!
//! [`read`] turns the lines of a block into statements, [`run`] carries them out. What needs
//! a circuit or a file goes through a [`Host`]; nothing here simulates, prints or writes, and
//! nothing here or behind the host starts another program.
//!
//! The meaning of a line was taken from ngspice's manual and from what ngspice 47 does with
//! it. Where this departs, a comment says so.

#![forbid(unsafe_code)]

mod commands;
mod plots;
mod random;
mod read;
mod results;
mod run;
mod variables;
mod vectors;
mod words;

pub use plots::Plot;
pub use read::{read, Line, Script};
pub use run::run;
pub use variables::as_number;

use sumac_post::{Fourier, Kind, Measured, Problem, Row, Table, Vector};

/// What a block needs of the simulator.
pub trait Host {
    /// Title of the circuit.
    fn title(&self) -> String;
    /// The folder of the deck, as the user named it, `.` for the working folder.
    fn folder(&self) -> String;
    /// Numbers that `const` holds besides those of physics: the `.csparam` cards. An error if
    /// the circuit they come from cannot be worked out.
    fn constants(&self) -> Result<Vec<(String, f64)>, Problem>;
    /// Asked for when a command has failed: why no circuit comes of the deck, whatever the block
    /// does. That is worth telling then and nothing else, and the block ends.
    fn fault(&self) -> Option<Problem>;
    /// What the random numbers of the block depend on.
    fn seed(&self) -> u64;
    /// An analysis from the words of its command, with the present state.
    fn analysis(&mut self, words: &[&str]) -> Ran;
    /// `run`: the analyses that stand as cards, and their `.meas` cards.
    fn cards(&mut self) -> Ran;
    /// Asked for when the block has ended by itself: the same once more, unless the last `run`
    /// has done it, nothing has changed since and its plots are all there. `kept` holds the
    /// numbers of the plots that are still there, counted from 0 in the order in which they
    /// were handed over.
    fn rest(&mut self, kept: &[usize]) -> Ran;
    /// The value of `@m1[w]` or `@nmod[vto]` where no plot has it: what the last analysis left
    /// in a device, else what the circuit says.
    fn quantity(&self, name: &str) -> Option<f64>;
    /// `target` as `--alter` writes it: `r1`, `v1`, `m1[w]`.
    fn alter(&mut self, target: &str, value: f64) -> Result<(), Problem>;
    /// A parameter of a model card, or of the one that a device of this name uses.
    fn alter_model(&mut self, name: &str, parameter: &str, value: f64) -> Result<(), Problem>;
    fn alter_param(&mut self, name: &str, value: f64) -> Result<(), Problem>;
    /// `None` when the option stands alone, `option klu`. The result is false when there is no
    /// such option.
    fn option(&mut self, name: &str, value: Option<&str>) -> Result<bool, Problem>;
    fn save(&mut self, items: &[&str]) -> Result<(), Problem>;
    fn reset(&mut self) -> Result<(), Problem>;
    /// The deck as it was read.
    fn listing(&self) -> Vec<String>;
    /// Name and version of the program.
    fn version(&self) -> String;
    /// A file to write, after all checks of where it lies.
    fn create(&mut self, path: &str, append: bool) -> Result<Box<dyn std::io::Write>, Problem>;
    /// A raw file with these plots, after the same checks.
    fn raw(&mut self, path: &str, append: bool, ascii: bool, plots: &[Sheet]) -> Result<(), Problem>;
    /// Whether the user wants it to end.
    fn cancelled(&self) -> bool;
}

/// One plot for a raw file. All vectors are equally long, and the first is the scale if the
/// plot has one.
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    /// Title of the circuit, or what `set curplottitle` made of it.
    pub title: String,
    /// `Transient Analysis`
    pub name: String,
    pub vectors: Vec<Vector>,
    /// What each row is, as many as the vectors are long; `None` when every row is a point.
    pub rows: Option<Vec<Row>>,
}

/// What analyses made.
#[derive(Debug, Default)]
pub struct Ran {
    pub made: Vec<Made>,
    /// What `.meas` cards ask of an analysis that did not run: why there is no result.
    pub measured: Vec<Measured>,
    /// Why there is no more of it.
    pub failed: Option<Problem>,
}

/// One set of results.
#[derive(Clone, Debug)]
pub struct Made {
    pub kind: Kind,
    /// As ngspice calls it, `Transient Analysis`.
    pub title: String,
    pub vectors: Vec<Vector>,
    /// Position of the vector the others are drawn over.
    pub scale: Option<usize>,
    pub rows: Option<Vec<Row>>,
    /// What the `.meas` cards found in it.
    pub measured: Vec<Measured>,
    /// Start, step and stop of a transient analysis; a step of 0 when none was given.
    pub tran: Option<(f64, f64, f64)>,
}

/// What a block says while it runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Said<'a> {
    /// A line of its output.
    Output(&'a str),
    /// Something went wrong here; the block goes on.
    Error(&'a str),
}

/// A number of plots, measurements, tables and spectra.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shown {
    pub plots: usize,
    pub measured: usize,
    pub tables: usize,
    pub fourier: usize,
}

/// What is left when a block has ended.
#[derive(Debug, Default)]
pub struct Ended {
    /// The number after `quit`, 0 without one.
    pub quit: Option<i32>,
    /// How many commands failed.
    pub failed: usize,
    /// What went wrong with the cards after the block.
    pub rest: Option<Problem>,
    /// Why it ended before its last line, if not by `quit`.
    pub stopped: Option<String>,
    /// The plots that were not destroyed, in the order in which they were made.
    pub plots: Vec<Plot>,
    pub measured: Vec<Measured>,
    pub tables: Vec<Table>,
    pub fourier: Vec<Fourier>,
    /// How many of the four, from the first, are of the block, which has said of them what it
    /// wanted to. The others come from the cards after it.
    pub shown: Shown,
    /// What the block asks for and does not get, each sentence once.
    pub told: Vec<String>,
}
