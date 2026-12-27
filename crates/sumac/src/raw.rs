/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! SPICE3 raw files, binary and ascii, as ngspice reads and writes them.

use crate::data::{Plot, PlotInfo, Signal, Sink, Unit};
use crate::{Error, ErrorKind, Mark, Run};
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Binary,
    Ascii,
}

/// Stands behind the date until a plot is complete, and is then blanked out.
/// The date is the one line of a header that is free text and that no reader
/// uses. A killed run leaves the mark as well.
const INCOMPLETE: &str = "INCOMPLETE: stopped before the end of the analysis";
/// Room for the number of points, which is filled in as a plot grows.
const COUNT_WIDTH: usize = 12;
/// How much data, or how long, before it goes to disk together with its count.
const BLOCK_BYTES: usize = 4 << 20;
const BLOCK_INTERVAL: Duration = Duration::from_secs(1);

/// Writes plots to a file as they are computed, so that a long transient does
/// not have to fit in memory.
///
/// Readers, ngspice among them, reject a whole file whose point count does not
/// match its data. Points are therefore collected and written in blocks, each
/// followed at once by the new count: a run that is killed almost always leaves
/// a file that loads, short of at most the last second.
///
/// The first plot makes the file, or replaces an older one. Without a plot there
/// is none at the end: see [`RawWriter::finish`].
pub struct RawWriter {
    /// As the caller gave it, for messages.
    name: PathBuf,
    /// The same place if the working directory changes.
    path: PathBuf,
    /// Not open until there is a plot.
    out: Option<File>,
    format: Format,
    /// Length of the file as far as it is complete and consistent.
    end: u64,
    /// Where the current plot's point count goes.
    count_at: u64,
    /// Where its mark is, until it is known to be complete.
    mark_at: Option<u64>,
    /// Points of the current plot, and how many of them are on disk.
    points: u64,
    on_disk: u64,
    width: usize,
    signals: usize,
    /// What is not yet on disk.
    pending: Vec<u8>,
    written_at: Instant,
}

impl RawWriter {
    /// A path that cannot be written fails here, before any work is done. The
    /// attempt leaves no trace: a run that cannot start neither destroys the
    /// results of an earlier one nor leaves an empty file.
    pub fn create(path: &Path, format: Format) -> Result<RawWriter, Error> {
        let fail = |e| Error::io(path.display(), e);
        let full = std::path::absolute(path).map_err(fail)?;
        try_to_write(&full).map_err(fail)?;
        Ok(RawWriter {
            name: path.into(),
            path: full,
            out: None,
            format,
            end: 0,
            count_at: 0,
            mark_at: None,
            points: 0,
            on_disk: 0,
            width: 1,
            signals: 0,
            pending: Vec::new(),
            written_at: Instant::now(),
        })
    }

    fn fail(&self, e: std::io::Error) -> Error {
        Error::io(self.name.display(), e)
    }

    /// Whether there has been no plot, and so there is no file of this run.
    pub fn is_empty(&self) -> bool {
        self.out.is_none()
    }

    /// Make sure everything is written and report what went wrong if not. If
    /// there was nothing to write, a file from an earlier run goes: its results
    /// must not stay and look new. A run that is refused before it starts leaves
    /// that file alone by not coming here.
    pub fn finish(mut self) -> Result<(), Error> {
        if self.is_empty() {
            return remove_file(&self.path).map_err(|e| self.fail(e));
        }
        self.flush().map_err(|e| self.fail(e))
    }

    fn header(&mut self, info: &PlotInfo) -> std::io::Result<()> {
        let line = |s: &str| s.replace(['\n', '\r'], " ");
        let out = &mut self.pending;
        writeln!(out, "Title: {}", line(&info.title))?;
        write!(out, "Date: {}  ", date())?;
        self.mark_at = Some(self.end + out.len() as u64);
        writeln!(out, "{INCOMPLETE}")?;
        writeln!(out, "Plotname: {}", line(&info.name))?;
        writeln!(out, "Flags: {}", if info.complex { "complex" } else { "real" })?;
        writeln!(out, "No. Variables: {}", info.signals.len())?;
        write!(out, "No. Points: ")?;
        self.count_at = self.end + out.len() as u64;
        writeln!(out, "{:<COUNT_WIDTH$}", 0)?;
        writeln!(out, "Variables:")?;
        for (k, s) in info.signals.iter().enumerate() {
            let kind = match s.unit {
                Unit::Volt => "voltage",
                Unit::Ampere => "current",
                Unit::Second => "time",
                Unit::Hertz => "frequency",
                Unit::Celsius => "temp-sweep",
                Unit::VoltPerRootHertz => "voltage-density",
                Unit::AmperePerRootHertz => "current-density",
                Unit::Ohm => "impedance",
                Unit::Siemens => "admittance",
                Unit::None | Unit::RadPerSecond => "notype",
            };
            writeln!(out, "\t{k}\t{}\t{kind}", line(&s.name).replace('\t', " "))?;
        }
        writeln!(out, "{}", if self.format == Format::Binary { "Binary:" } else { "Values:" })
    }

    fn numbers(&mut self, row: &[f64]) -> std::io::Result<()> {
        let out = &mut self.pending;
        match self.format {
            Format::Binary => out.extend(row.iter().flat_map(|v| v.to_le_bytes())),
            Format::Ascii => {
                write!(out, "{}", self.points)?;
                for value in row.chunks_exact(self.width) {
                    match value {
                        [re, im] => writeln!(out, "\t{re:.16e},{im:.16e}")?,
                        _ => writeln!(out, "\t{:.16e}", value[0])?,
                    }
                }
                writeln!(out)?;
            }
        }
        Ok(())
    }

    /// Take the mark away.
    fn complete(&mut self) -> std::io::Result<()> {
        if let (Some(at), Some(out)) = (self.mark_at.take(), &mut self.out) {
            out.seek(SeekFrom::Start(at))?;
            write!(out, "{:1$}", "", INCOMPLETE.len())?;
            out.seek(SeekFrom::Start(self.end))?;
        }
        Ok(())
    }

    /// Put the pending block and the count that includes it on disk. If that
    /// fails, as on a full disk, cut the file back to what was consistent.
    fn flush(&mut self) -> std::io::Result<()> {
        self.written_at = Instant::now();
        let Some(out) = self.out.as_mut().filter(|_| !self.pending.is_empty()) else { return Ok(()) };
        let end = self.end + self.pending.len() as u64;
        let written = out.write_all(&self.pending).and_then(|()| {
            // The header itself goes out with a count of 0 already in place.
            if self.points > 0 {
                out.seek(SeekFrom::Start(self.count_at))?;
                write!(out, "{:<COUNT_WIDTH$}", self.points)?;
                out.seek(SeekFrom::Start(end))?;
            }
            Ok(())
        });
        if written.is_ok() {
            (self.end, self.on_disk) = (end, self.points);
        } else {
            self.points = self.on_disk;
            // Best effort: the failure to report is the first one.
            let _ = out.set_len(self.end);
            let _ = out.seek(SeekFrom::Start(self.end));
        }
        self.pending.clear();
        written
    }
}

/// Remove the file that `path` leads to, if there is one. A link stays, and so
/// does what is not a file, such as /dev/null.
pub fn remove_file(path: &Path) -> std::io::Result<()> {
    if path.is_file() { std::fs::remove_file(path.canonicalize()?) } else { Ok(()) }
}

/// Fails if `path` cannot be written, and leaves everything as it was.
fn try_to_write(path: &Path) -> std::io::Result<()> {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(_) => std::fs::remove_file(path),
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => Err(e),
        Err(_) => {
            // A link may lead to a file that does not exist yet.
            let there = path.exists();
            OpenOptions::new().write(true).create(true).truncate(false).open(path)?;
            if there { Ok(()) } else { remove_file(path) }
        }
    }
}

impl Sink for RawWriter {
    fn begin(&mut self, info: &PlotInfo) -> Result<(), Error> {
        (self.points, self.on_disk) = (0, 0);
        self.width = info.width();
        self.signals = info.signals.len();
        if self.out.is_none() {
            // Here the old contents of the file go.
            self.out = Some(File::create(&self.path).map_err(|e| self.fail(e))?);
        }
        self.header(info).and_then(|()| self.flush()).map_err(|e| self.fail(e))
    }
    fn point(&mut self, row: &[f64]) -> Result<(), Error> {
        debug_assert_eq!(row.len(), self.signals * self.width);
        self.numbers(row).map_err(|e| self.fail(e))?;
        self.points += 1;
        // Looking at the clock at every point would show in fast runs.
        let due = self.pending.len() >= BLOCK_BYTES
            || (self.points.is_multiple_of(64) && self.written_at.elapsed() >= BLOCK_INTERVAL);
        if due {
            self.flush().map_err(|e| self.fail(e))?;
        }
        Ok(())
    }
    fn incomplete(&mut self, _why: &Error) {
        self.mark_at = None;
    }
    fn end(&mut self) -> Result<(), Error> {
        self.flush().and_then(|()| self.complete()).map_err(|e| self.fail(e))
    }
}

/// Write finished plots. There has to be one: a file without any cannot be read.
pub fn write(path: &Path, plots: &[Plot], format: Format) -> Result<(), Error> {
    write_all(path, plots.iter().map(|p| (p, None)), format)
}

/// Write the plots of a run, those that stopped early marked as such, but not
/// over a file that the circuit was read from.
pub fn write_run(path: &Path, run: &Run, format: Format) -> Result<(), Error> {
    run.inputs.check_output(path)?;
    write_all(path, run.plots.iter().enumerate().map(|(k, p)| (p, run.plot_error(k))), format)
}

fn write_all<'p>(
    path: &Path,
    plots: impl Iterator<Item = (&'p Plot, Option<&'p Error>)>,
    format: Format,
) -> Result<(), Error> {
    let mut plots = plots.peekable();
    if plots.peek().is_none() {
        return Err(Error::state(format!("{}: not written, there are no results", path.display())));
    }
    let mut w = RawWriter::create(path, format)?;
    let mut row = Vec::new();
    for (plot, error) in plots {
        w.begin(&plot.info)?;
        let width = plot.info.width();
        for k in 0..plot.points() {
            row.clear();
            row.extend(plot.columns.iter().flat_map(|c| &c[k * width..(k + 1) * width]));
            w.point(&row)?;
        }
        if let Some(e) = error {
            w.incomplete(e);
        }
        w.end()?;
    }
    w.finish()
}

/// Read every plot of a raw file. Binary data must be little-endian.
pub fn read(path: &Path) -> Result<Vec<Plot>, Error> {
    Ok(read_marked(path)?.into_iter().map(|p| p.0).collect())
}

/// Read every plot, and whether Sumac has marked it as incomplete.
pub fn read_marked(path: &Path) -> Result<Vec<(Plot, bool)>, Error> {
    let bytes = std::fs::read(path).map_err(|e| Error::io(path.display(), e))?;
    parse(&bytes).map_err(|m| Error::new(ErrorKind::Io, format!("{}: {m}", path.display())))
}

struct Text<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Text<'a> {
    fn line(&mut self) -> Option<String> {
        if self.at >= self.bytes.len() {
            return None;
        }
        let rest = &self.bytes[self.at..];
        let n = rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
        self.at += n + 1;
        Some(String::from_utf8_lossy(&rest[..n]).trim_end_matches('\r').to_string())
    }
    /// The next token of ascii data, separated by white space.
    fn word(&mut self) -> Option<&'a str> {
        let blank = |b: &u8| b.is_ascii_whitespace();
        let rest = self.bytes.get(self.at..)?;
        let skip = rest.iter().position(|b| !blank(b))?;
        let rest = &rest[skip..];
        let n = rest.iter().position(blank).unwrap_or(rest.len());
        self.at += skip + n;
        std::str::from_utf8(&rest[..n]).ok()
    }
}

fn parse(bytes: &[u8]) -> Result<Vec<(Plot, bool)>, String> {
    let mut text = Text { bytes, at: 0 };
    let mut plots = Vec::new();
    let (mut title, mut name, mut complex) = (String::new(), String::new(), false);
    let mut incomplete = false;
    let (mut n_vars, mut n_points, mut signals) = (None, None, Vec::new());
    while let Some(line) = text.line() {
        if line.trim().is_empty() {
            continue;
        }
        let (key, value) = line.split_once(':').ok_or_else(|| format!("unexpected line '{line}'"))?;
        let value = value.trim();
        let number = || value.parse::<usize>().map_err(|_| format!("'{value}' is not a count"));
        match key.to_ascii_lowercase().as_str() {
            "title" => title = value.into(),
            "date" => incomplete = value.ends_with(INCOMPLETE),
            "plotname" => name = value.into(),
            "flags" => complex = value.split_whitespace().any(|w| w.eq_ignore_ascii_case("complex")),
            "no. variables" => n_vars = Some(number()?),
            "no. points" => n_points = Some(number()?),
            "variables" => {
                let n = n_vars.ok_or("'Variables:' before 'No. Variables:'")?;
                signals.clear();
                for k in 0..n {
                    let line = text.line().ok_or("file ends in the list of variables")?;
                    let mut words = line.split_whitespace();
                    let (Some(_), Some(signal), Some(kind)) = (words.next(), words.next(), words.next()) else {
                        return Err(format!("bad variable {k}: '{line}'"));
                    };
                    let unit = match kind {
                        "voltage" => Unit::Volt,
                        "current" => Unit::Ampere,
                        "time" => Unit::Second,
                        "frequency" => Unit::Hertz,
                        "temp-sweep" => Unit::Celsius,
                        "voltage-density" => Unit::VoltPerRootHertz,
                        "current-density" => Unit::AmperePerRootHertz,
                        _ => Unit::None,
                    };
                    signals.push(Signal::new(signal, unit));
                }
            }
            "binary" | "values" => {
                let points = n_points.take().ok_or("data without 'No. Points:'")?;
                let info = PlotInfo { title: title.clone(), name: name.clone(), complex, signals: signals.clone() };
                let width = info.width();
                let per_point = info.signals.len() * width;
                if per_point == 0 {
                    return Err("plot without variables".into());
                }
                let mut plot = Plot::new(info);
                let mut row = vec![0.0; per_point];
                if key.eq_ignore_ascii_case("binary") {
                    let need = points.checked_mul(per_point * 8).ok_or("impossible point count")?;
                    let data = text
                        .bytes
                        .get(text.at..)
                        .and_then(|d| d.get(..need))
                        .ok_or_else(|| format!("plot '{name}' is cut short"))?;
                    for record in data.chunks_exact(per_point * 8) {
                        for (v, &b) in row.iter_mut().zip(record.as_chunks::<8>().0) {
                            *v = f64::from_le_bytes(b);
                        }
                        plot.push(&row, Mark::Point);
                    }
                    text.at += need;
                } else {
                    for k in 0..points {
                        let short = || format!("plot '{name}' is cut short at point {k}");
                        if text.word().ok_or_else(short)?.parse::<usize>() != Ok(k) {
                            return Err(format!("plot '{name}': point {k} is missing"));
                        }
                        for value in row.chunks_exact_mut(width) {
                            let word = text.word().ok_or_else(short)?;
                            let mut parts = word.split(',');
                            for v in value.iter_mut() {
                                let part = parts.next();
                                *v = part
                                    .and_then(|p| p.parse().ok())
                                    .ok_or_else(|| format!("plot '{name}', point {k}: bad value '{word}'"))?;
                            }
                            if parts.next().is_some() {
                                return Err(format!("plot '{name}', point {k}: bad value '{word}'"));
                            }
                        }
                        plot.push(&row, Mark::Point);
                    }
                }
                plots.push((plot, incomplete));
            }
            // Command, Dimensions, Option and the like.
            _ => {}
        }
    }
    if plots.is_empty() {
        return Err("no data found".into());
    }
    Ok(plots)
}

/// Now, in UTC.
fn date() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (days, s) = ((secs / 86_400) as i64, secs % 86_400);
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + (month <= 2) as i64;
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC", s / 3600, s / 60 % 60, s % 60)
}
