/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Watching and stopping a run, and keeping its files from destroying its input.

use crate::outcome::Line;
use crate::Error;
use sumac_engine::Cancel;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How far a run has come. While a deck is swept these are the steps of the sweep that have ended:
/// `reached` of `end`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    /// Position of the analysis in the circuit's list.
    pub analysis: usize,
    /// The simulated time in seconds, or the number of points in an analysis
    /// that is not a transient.
    pub reached: f64,
    /// Where that ends.
    pub end: f64,
    /// Time steps taken so far, or points.
    pub steps: u64,
}

type Callback<'a> = dyn FnMut(&Progress) + 'a;
type Listener<'a> = dyn FnMut(&Line) + 'a;

/// What the caller of a run wants to know, and how to stop it.
#[derive(Default)]
pub struct Control<'a> {
    cancel: Cancel,
    progress: Option<(&'a mut Callback<'a>, Duration)>,
    last: Option<Instant>,
    /// Gets what a `.control` block prints.
    pub(crate) line: Option<&'a mut Listener<'a>>,
}

impl<'a> Control<'a> {
    pub fn new(cancel: Cancel) -> Control<'a> {
        Control { cancel, ..Control::default() }
    }
    /// Call `each` after a step or a point if `interval` has passed since the
    /// last call, and at the end of every analysis that succeeds. It runs on the
    /// thread of the run, which waits for it.
    pub fn on_progress(mut self, interval: Duration, each: &'a mut Callback<'a>) -> Control<'a> {
        self.progress = Some((each, interval));
        self
    }
    /// Call `each` with every line that a `.control` block prints, as it comes. All of them are
    /// in [`crate::Step::output`] as well.
    pub fn on_line(mut self, each: &'a mut Listener<'a>) -> Control<'a> {
        self.line = Some(each);
        self
    }
    pub(crate) fn cancel(&self) -> &Cancel {
        &self.cancel
    }
    pub(crate) fn report(&mut self, p: Progress) {
        let Some((each, interval)) = &mut self.progress else { return };
        let due = p.reached >= p.end || interval.is_zero() || self.last.is_none_or(|t| t.elapsed() >= *interval);
        if due {
            each(&p);
            self.last = Some(Instant::now());
        }
    }
}

/// The files a circuit was read from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inputs(Vec<PathBuf>);

impl Inputs {
    /// Remembers where the files really are, since the working directory may be
    /// another one when they are asked for.
    pub(crate) fn new<'p>(files: impl Iterator<Item = &'p Path>) -> Inputs {
        Inputs(files.filter_map(|f| f.canonicalize().ok()).collect())
    }

    /// Refuse to write to `path` if the circuit was read from that file, whatever
    /// it is called there.
    pub fn check_output(&self, path: &Path) -> Result<(), Error> {
        match self.0.iter().find(|input| same_file(input, path)) {
            Some(input) => Err(Error::argument(format!(
                "{}: not overwriting this file, it is the netlist or a file the netlist includes ({})",
                path.display(),
                input.display()
            ))),
            None => Ok(()),
        }
    }
}

/// Whether two paths lead to one file, which need not exist yet.
pub fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    if let (Ok(a), Ok(b)) = (a.metadata(), b.metadata()) {
        use std::os::unix::fs::MetadataExt;
        // Also true for hard links, and where the file system ignores case.
        return (a.dev(), a.ino()) == (b.dev(), b.ino());
    }
    let resolve = |p: &Path| {
        p.canonicalize().ok().or_else(|| {
            let folder = p.parent().filter(|f| !f.as_os_str().is_empty()).unwrap_or(Path::new("."));
            Some(folder.canonicalize().ok()?.join(p.file_name()?))
        })
    };
    a == b || matches!((resolve(a), resolve(b)), (Some(a), Some(b)) if a == b)
}
