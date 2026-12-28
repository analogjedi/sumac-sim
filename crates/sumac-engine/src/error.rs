/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use sumac_device::BuildError;
use std::fmt;

/// Why an analysis stopped. Messages name circuit nodes and devices.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Error {
    Build(BuildError),
    /// The equations have no unique solution at some point, and only the numbers show it: a
    /// gain cancels something, or a slope is zero there.
    Singular { unknowns: Vec<String> },
    /// The equations have no unique solution at any point, and the structure of the circuit
    /// tells the reason: a ring of voltage sources, or a current into something that nothing
    /// links with ground. In words.
    Undetermined(String),
    /// A current charges a part of the circuit from which no direct current returns, or a
    /// voltage stands across a coil without resistance: something rises for ever. In words.
    NoSteadyState(String),
    /// Newton's method failed with every strategy. Lists the unknowns that were
    /// still moving most.
    NoConvergence { analysis: &'static str, unknowns: Vec<String> },
    /// The same for the operating point from which a transient analysis starts. The
    /// circuit may have none, as many loops with a clock.
    NoStart { unknowns: Vec<String> },
    /// The time step became too small to make progress.
    StepTooSmall { time: f64, unknown: String },
    /// Devices keep changing their state without any time passing, like a switch
    /// whose own change moves its control back.
    Restless { time: f64, unknown: String },
    /// Where the equations have no continuous solution, the circuit oscillates without any
    /// time passing: nothing in the loop stores charge.
    NoRest { time: f64, unknown: String },
    /// An unknown is larger than anything is computed with. Whether something grows without bound or the
    /// circuit has such numbers in it is not known.
    RunsAway { time: f64, unknown: String, value: f64 },
    /// Infinity or not-a-number in the equation of this unknown, and the device
    /// that returned it, if it was one.
    NotFinite { unknown: String, device: Option<String> },
    /// What comes first is why the analysis failed, and this device could not follow because it
    /// is held at the end of the range of its model: the end of a sentence says how.
    Held { error: Box<Error>, device: String, how: String },
    /// Someone asked for it: see [`Cancel`](crate::Cancel).
    Cancelled,
    /// The request itself makes no sense.
    Request(String),
}

impl Error {
    /// The error itself, without what is known about a device that is held.
    pub fn cause(&self) -> &Error {
        match self {
            Error::Held { error, .. } => error.cause(),
            other => other,
        }
    }

    /// Whether the circuit, and nothing else, has no solution that could be found.
    pub(crate) fn no_solution(&self) -> bool {
        matches!(
            self,
            Error::NoConvergence { .. }
                | Error::NoStart { .. }
                | Error::StepTooSmall { .. }
                | Error::Restless { .. }
                | Error::NoRest { .. }
        )
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Build(e) => e.fmt(f),
            Error::Singular { unknowns } => write!(
                f,
                "no unique solution at {}: whatever would decide about it cancels, as where a controlled source or a negative \
                 resistance takes back just what a resistor gives, or does not react, as a behavioral source at its limit. A \
                 resistor to ground, or one in series with a coil or voltage source, would decide",
                unknowns.join(", ")
            ),
            Error::Undetermined(what) => write!(f, "no unique solution: {what}"),
            Error::NoSteadyState(what) => write!(f, "no steady state: {what}"),
            Error::NoConvergence { analysis, unknowns } => {
                write!(f, "{analysis} did not converge; still changing: {}", unknowns.join(", "))
            }
            Error::NoStart { unknowns } => write!(
                f,
                "no operating point found to start from; still changing: {}. If the circuit has none, start from given values: \
                 .ic for the outputs and uic in .tran",
                unknowns.join(", ")
            ),
            Error::StepTooSmall { time, unknown } => {
                write!(f, "time step too small at t = {time:e} s; hardest to follow: {unknown}")
            }
            Error::Restless { time, unknown } => {
                write!(f, "devices keep switching back and forth at t = {time:e} s; moving most: {unknown}")
            }
            Error::NoRest { time, unknown } => write!(
                f,
                "the circuit finds no rest at t = {time:e} s and oscillates without any time passing; moving most: {unknown}. \
                 Nothing that stores charge gives it a frequency: a small capacitor there would"
            ),
            Error::RunsAway { time, unknown, value } => write!(
                f,
                "{unknown} has reached {value:.1e} at t = {time:e} s, and beyond 1e200 nothing is computed. If nothing in the \
                 circuit is meant to be that large, a loop has too much gain, or a resistance or a capacitance is negative \
                 in all"
            ),
            Error::NotFinite { unknown, device: Some(d) } => write!(f, "{d} returned an invalid number at {unknown}"),
            Error::NotFinite { unknown, device: None } => write!(f, "a number at {unknown} is too large or undefined"),
            Error::Held { error, device, how } => write!(f, "{error}. {device} {how}"),
            Error::Cancelled => f.write_str("cancelled"),
            Error::Request(m) => f.write_str(m),
        }
    }
}
impl std::error::Error for Error {}

impl From<BuildError> for Error {
    fn from(e: BuildError) -> Self {
        Error::Build(e)
    }
}
