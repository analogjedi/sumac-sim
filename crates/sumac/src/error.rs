/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::fmt;

/// Broad class of a failure, for callers that react differently to each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A call was given a value that makes no sense.
    Argument,
    /// The netlist text could not be read.
    Netlist,
    /// The circuit cannot be turned into equations.
    Build,
    /// An analysis failed.
    Solve,
    /// A file could not be read or written.
    Io,
    /// The call is not allowed at this point.
    State,
    /// The caller asked for it to stop.
    Cancelled,
    /// A request for something the simulator does not do yet.
    Unsupported,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Error {
    pub kind: Kind,
    message: String,
    /// What had been noticed about the netlist until then. The cause is often there.
    pub warnings: Vec<String>,
}

impl Error {
    pub fn new(kind: Kind, message: impl Into<String>) -> Error {
        Error { kind, message: message.into(), warnings: Vec::new() }
    }
    /// The same error with what had been noticed before it.
    pub(crate) fn after(mut self, warnings: &[String]) -> Error {
        self.warnings = warnings.to_vec();
        self
    }
    pub(crate) fn argument(message: impl Into<String>) -> Error {
        Error::new(Kind::Argument, message)
    }
    pub(crate) fn state(message: impl Into<String>) -> Error {
        Error::new(Kind::State, message)
    }
    pub(crate) fn unsupported(message: impl Into<String>) -> Error {
        Error::new(Kind::Unsupported, message)
    }
    pub(crate) fn io(what: impl fmt::Display, e: std::io::Error) -> Error {
        Error::new(Kind::Io, format!("{what}: {e}"))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Error {}

impl From<sumac_netlist::Error> for Error {
    fn from(e: sumac_netlist::Error) -> Error {
        Error::new(Kind::Netlist, e.to_string()).after(&e.warnings)
    }
}

impl From<sumac_engine::Error> for Error {
    fn from(e: sumac_engine::Error) -> Error {
        let kind = match e {
            sumac_engine::Error::Build(_) => Kind::Build,
            sumac_engine::Error::Cancelled => Kind::Cancelled,
            sumac_engine::Error::Request(_) => Kind::Argument,
            _ => Kind::Solve,
        };
        Error::new(kind, e.to_string())
    }
}
