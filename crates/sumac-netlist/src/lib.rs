/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Reads SPICE netlists and process design kits.
//!
//! Work is split in two so that corners, Monte Carlo runs and temperature
//! sweeps do not repeat the slow part:
//!
//! 1. [`Deck::load`] reads the text, once. Libraries run to millions of lines,
//!    nearly all of it model cards that a given circuit never uses, so nothing
//!    is evaluated here.
//! 2. [`Deck::elaborate`] expands subcircuits and evaluates only what the
//!    circuit uses, giving a [`Circuit`] for one [`Variant`].
//!
//! The dialect is described in `docs/spec/sky130-dialect.md`.
//!
//! # Names in the circuit
//!
//! Everything is lower case. What is inside instance `x1` has `x1.` in front:
//! node `x1.net`, transistor `x1.m0`. ngspice calls the latter `m.x1.m0`, which
//! is understood in a deck as well.
//!
//! Some elements need helpers. Those have a `#` in their name, such as `b1#q`
//! for the charge in `i=...+ddt(...)`, and `b1#idt1`, `b1#ddt1` and `e1#s1` for the
//! nodes of an integral, a derivative and the first state of a transfer function. The current through a device that is not
//! a source is measured by a source of 0 V in series, `x1.v_r1` for `x1.r1`.
//!
//! # Where the result differs from ngspice
//!
//! A deck means what it means to ngspice in its `hsa` mode, with these
//! exceptions. Most of them give a warning or an error where they matter.
//!
//! - The multiplier `m` of an instance counts for everything inside. ngspice
//!   loses it for current-controlled and behavioural sources, and for more if
//!   parameters are listed in an unlucky order.
//! - The width of one finger chooses the model bin, unless the deck says
//!   `.option wnflag=0` or [`Dialect::bin_width`] is [`BinWidth::Total`].
//! - A subcircuit's port called `gnd`, or like a `.global` node, is connected
//!   to what the caller says. ngspice ignores the caller.
//! - `.param a=1 + b c=2` is read as it looks. ngspice cuts the value of `a` at
//!   the first blank.
//! - `a*-b^2` is `-(a*b^2)`. ngspice applies the sign first.
//! - A power without a real result, such as `(-2)^0.5` or `0^-1`, is an error
//!   in a parameter, and so are `4k7` (ngspice: 4000) and `1mil` in expressions.
//! - A factor that is 0 for the whole run, such as a kit's switch for mismatch,
//!   makes its product 0. Whether the rest, say `1/sqrt(w*l)`, can be computed
//!   in each instance is not checked. ngspice does so.
//! - A resistor that has both a model and a value that depends on voltages
//!   keeps the temperature coefficients of the model.
//! - `tc1` and `tc2` of behavioural elements count from `tnom`, not always from
//!   27 degrees.
//! - A `TABLE` consists of straight lines. ngspice rounds the corners.
//! - Numbers in behavioural expressions count with all their digits. ngspice
//!   rounds them to 11, and takes `0.5` for 0.49999999999999994.
//! - `POLY(1)` with a single coefficient takes it for the gain, as SPICE2 did.
//! - A delay of 0 in `EXP` is 0. ngspice takes it for one that is left out, which
//!   is one print step: such a source begins that much later there. A second delay
//!   of 0 after a first one is left out here, too: nothing falls before it rises.
//! - Two `K` lines for the same pair of coils are an error, and so are couplings
//!   that no coils can have together, such as 0.99, 0.99 and 0.1. ngspice adds
//!   the values of the lines, and runs both with a warning.
//! - `sa`, `sb`, `sd` and `sc` are scaled like all other lengths, whatever the
//!   version of the BSIM4 model.
//! - Models of type `vswitch` and `iswitch`, `&`, `|`, `~`, `temp`, `vt` and `gmin`
//!   in expressions, and `t_abs` on the card of a resistor, all of PSpice, are
//!   understood without a mode. ngspice has them with `ngbehavior=psa`.
//! - `idt`, `sdt` and `laplace` exist without XSPICE, and `ddt` is a derivative in every
//!   analysis and at every place. In ngspice it is the slope of the step before.
//! - `pwl` takes its points from a file: ngspice has no such thing.
//! - `trnoise` and `trrandom` draw the same numbers in every run of a deck, and an
//!   amplitude without a time step is an error. ngspice leaves the noise out.
//! - A call with a parameter that the subcircuit does not have is an error,
//!   except for sizes, which give a warning. ngspice ignores it in silence, or
//!   stops if the subcircuit has no parameters at all.
//! - `.ends a` inside subcircuit `b` of subcircuit `a` is an error: the `.ends`
//!   of `b` is missing. ngspice counts `.ends` cards and does not read their
//!   names, so it closes `b` and goes on inside `a`.
//! - An option inside `.if` counts only if its branch does, and `scale`, `seed`,
//!   `wnflag` and `cshunt` may be given by an expression.
//! - `.temp` inside a subcircuit that is called is an error. ngspice reads it
//!   in the place of each call, for the whole circuit.
//! - A temperature is a number like any other: `.temp 50c`, `.temp 0.05k` and
//!   `.temp p` with a parameter `p` are read. ngspice cannot read them, says so
//!   and runs at 27 degrees.

#![forbid(unsafe_code)]

mod after;
mod alter;
mod analysis;
mod behavior;
mod block;
mod card;
mod controlled;
mod controls;
mod deck;
mod elaborate;
mod elements;
mod expr;
mod flicker;
mod functions;
mod laplace;
mod models;
mod number;
mod options;
mod random;
mod scope;
mod sources;
mod step;
mod suggest;
mod text;
mod warnings;

pub use alter::{no_such_device, Change, Target};
pub use analysis::{analysis, left_out, saves, takes_a_meter};
pub use block::BlockLine;
pub use number::{number, show};
pub use step::{Loop, Over, Steps};

use sumac_circuit::Circuit;
use std::fmt;
use std::path::{Path, PathBuf};

/// Which width chooses a transistor's model bin when it has several fingers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BinWidth {
    /// Width of one finger, as foundry kits expect.
    #[default]
    PerFinger,
    /// Total width, as ngspice does unless told otherwise.
    Total,
}

/// How to interpret the text.
#[derive(Clone, Debug, Default)]
pub struct Dialect {
    pub bin_width: BinWidth,
    /// Searched, in order, after the including file's own directory.
    pub include_dirs: Vec<PathBuf>,
}

/// Everything that may differ between runs of one deck.
#[derive(Clone, Debug, Default)]
pub struct Variant {
    /// Circuit temperature in Celsius, instead of the deck's.
    pub temp: Option<f64>,
    /// Values for top-level parameters, instead of the deck's.
    pub params: Vec<(String, f64)>,
    /// Seed for the random functions, instead of the deck's.
    pub seed: Option<u64>,
    /// The option `gmin`, instead of the deck's: expressions may contain it.
    pub gmin: Option<f64>,
    /// Values of devices and model cards, instead of the deck's. Of two for the same thing the
    /// last counts.
    pub changes: Vec<Change>,
    /// What to record, in the words of `.save` and in lower case, instead of what the `.save`
    /// cards say.
    pub saves: Option<Vec<String>>,
    /// Step and stop time that sources take the times from that they leave out, instead of
    /// those of the first `.tran` card. A step of 0 is none.
    pub timing: Option<(f64, f64)>,
}

/// A problem in the text, with the place it was found.
#[derive(Clone, Debug, PartialEq)]
pub struct Error {
    pub file: PathBuf,
    /// Counted from 1; 0 when the problem has no particular line.
    pub line: usize,
    pub message: String,
    /// What had been noticed until then. The cause is often there: a first line that was
    /// taken for the title, a card that was skipped.
    pub warnings: Vec<String>,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.file.display(), self.line, self.message)
    }
}
impl std::error::Error for Error {}

/// A netlist that has been read but not evaluated. Can be shared by threads.
#[derive(Debug)]
pub struct Deck {
    index: deck::Index,
    dialect: Dialect,
}

impl Deck {
    /// Read a netlist file and everything it includes.
    pub fn load(path: &Path, dialect: &Dialect) -> Result<Deck, Error> {
        let text = std::fs::read(path).map_err(|e| Error {
            file: path.to_path_buf(),
            line: 0,
            message: format!("cannot read the file: {e}"),
            warnings: Vec::new(),
        })?;
        Self::new(text, path, dialect)
    }
    /// Read a netlist held in memory. `path` names it in messages, and its
    /// directory is where relative includes are looked for.
    pub fn parse(text: &str, path: &Path, dialect: &Dialect) -> Result<Deck, Error> {
        Self::new(text.as_bytes().to_vec(), path, dialect)
    }
    fn new(text: Vec<u8>, path: &Path, dialect: &Dialect) -> Result<Deck, Error> {
        Ok(Deck { index: deck::Reader::read(text, path, dialect)?, dialect: dialect.clone() })
    }
    /// Every file that was read, the netlist first. A name given to
    /// [`Deck::parse`] is listed too.
    pub fn files(&self) -> impl Iterator<Item = &Path> {
        self.index.files.iter().map(|f| f.path.as_path())
    }
    pub fn title(&self) -> &str {
        &self.index.title
    }

    /// What the deck is to be run over: its `.step` cards, and `.temp` with several values. What
    /// `variant` gives a value for is not swept.
    pub fn steps(&self, variant: &Variant) -> Result<Steps, Error> {
        step::steps(&self.index, &self.dialect, variant)
    }

    /// Expand the circuit and evaluate everything it uses. This is a single run, so the variant
    /// must give a value to everything that the deck sweeps.
    pub fn elaborate(&self, variant: &Variant) -> Result<Circuit, Error> {
        elaborate::elaborate(&self.index, &self.dialect, variant)
    }
}
