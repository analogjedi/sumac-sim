/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use crate::engine::EngineError;
use crate::time::{seconds, show, Tick};
use std::fmt;

/// Why a co-simulation could not be set up or had to stop.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Error {
    /// The connections make no sense. The text says which.
    Setup(String),
    /// Something in this process, a model's library perhaps, has told the processor to
    /// round in another way.
    Rounding(&'static str),
    /// The analog engine gave up. The digital engines have already run to
    /// `reached` and cannot go back.
    Analog { reached: Tick, source: sumac_engine::Error },
    /// A digital engine or its model failed when it was asked to go on from
    /// `time`.
    Engine { engine: String, time: Tick, source: EngineError },
    /// An engine broke the rules of [`crate::CosimEngine`], so no result can be
    /// trusted any more.
    Protocol { engine: String, time: Tick, message: String },
    /// A signal took a value its connection cannot pass on.
    Value { signal: String, time: Tick, message: String },
    /// The operating point and the digital side keep changing each other.
    NoInitialState { turns: usize, signals: Vec<String> },
    /// Engines connected to each other directly never settle.
    DeltaLimit { time: Tick, signals: Vec<String> },
    /// A comparator changes over and over without time to speak of in between.
    Chatter { time: Tick, signal: String },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Setup(m) => f.write_str(m),
            Error::Rounding(m) => f.write_str(m),
            Error::Analog { reached, source } => {
                source.fmt(f)?;
                match source.cause() {
                    // Mentions the analog time itself; say how it relates to the rest.
                    sumac_engine::Error::StepTooSmall { time, .. } if seconds(*reached) > *time => {
                        write!(f, "; the digital side has already run to {} and cannot go back", show(*reached))
                    }
                    _ => Ok(()),
                }
            }
            Error::Engine { engine, time, source } => write!(f, "{engine} failed after {}: {source}", show(*time)),
            Error::Protocol { engine, time, message } => {
                write!(f, "{engine} broke the co-simulation protocol at {}: {message}", show(*time))
            }
            Error::Value { signal, time, message } => write!(f, "{signal} at {}: {message}", show(*time)),
            Error::NoInitialState { turns, signals } => write!(
                f,
                "no consistent state at time 0: after {turns} turns between the operating point and the digital side, \
                 these still change: {}. A ring of inverters, for example, has no such state; start it from given \
                 initial conditions (uic) instead",
                signals.join(", ")
            ),
            Error::DeltaLimit { time, signals } => write!(
                f,
                "engines connected without delay never settle at {}; still changing: {}",
                show(*time),
                signals.join(", ")
            ),
            Error::Chatter { time, signal } => write!(
                f,
                "{signal} changes over and over at {}: the loop around it has next to no delay. Add hysteresis, a \
                 delay or a capacitance",
                show(*time)
            ),
        }
    }
}
impl std::error::Error for Error {}
