/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Runs every analysis a circuit asks for.

use crate::data::{Memory, Plot, PlotInfo, PlotKind, Signal, Sink, Unit};
use crate::signals::{check_transient, Record};
use crate::{builders, Control, Design, Error, ErrorKind, Inputs, Progress, TranSpec};
use sumac_circuit::{Analysis, Circuit, Sweep, SweepScale, SweepTarget};
use sumac_device::{System, Unknown, UnknownKind};
use sumac_engine::{Cancel, Simulator};
use std::collections::hash_map::Entry;
use std::collections::{HashMap, VecDeque};
use std::time::Instant;

/// What one analysis did.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// `op`, `dc`, `ac`, `tran` or `noise`.
    pub analysis: &'static str,
    pub seconds: f64,
    /// Points recorded.
    pub points: u64,
    pub work: sumac_engine::Stats,
    /// Why it failed. Its results, if any, are then incomplete.
    pub error: Option<Error>,
}

/// Size and cost of a run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub load_s: f64,
    pub elaborate_s: f64,
    pub devices: usize,
    /// Ground not counted.
    pub unknowns: usize,
    pub matrix_nonzeros: usize,
    pub analyses: Vec<Report>,
}

impl Stats {
    pub fn to_json(&self) -> String {
        let one = |r: &Report| {
            let error = r.error.as_ref().map_or(String::new(), |e| format!(",\"error\":{}", quote(&e.to_string())));
            format!(
                "{{\"type\":\"{}\",\"seconds\":{:.6},\"points\":{},\"accepted\":{},\"rejected\":{},\"diverged\":{},\"unstable\":{},\"evaluations\":{},\"checks\":{},\"jumps\":{},\"refined\":{},\"renewed\":{}{error}}}",
                r.analysis, r.seconds, r.points, r.work.accepted, r.work.rejected, r.work.diverged, r.work.unstable, r.work.evaluations, r.work.checks, r.work.jumps, r.work.refined, r.work.renewed
            )
        };
        format!(
            "{{\"load_s\":{:.6},\"elaborate_s\":{:.6},\"devices\":{},\"unknowns\":{},\"matrix_nonzeros\":{},\"analyses\":[{}]}}",
            self.load_s,
            self.elaborate_s,
            self.devices,
            self.unknowns,
            self.matrix_nonzeros,
            self.analyses.iter().map(one).collect::<Vec<_>>().join(",")
        )
    }
}

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Results of [`Design::run`].
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// One per analysis that got as far as its first point, two for noise.
    pub plots: Vec<Plot>,
    /// For each plot, the analysis in `stats.analyses` it came from.
    pub plot_analysis: Vec<usize>,
    pub stats: Stats,
    pub warnings: Vec<String>,
    /// The files the circuit was read from. Results must not go there.
    pub inputs: Inputs,
}

impl Run {
    /// The first failure, if any analysis failed.
    pub fn error(&self) -> Option<&Error> {
        self.stats.analyses.iter().find_map(|a| a.error.as_ref())
    }
    /// The error of the analysis that was cancelled, if the run was.
    pub fn cancelled(&self) -> Option<&Error> {
        self.stats.analyses.iter().filter_map(|a| a.error.as_ref()).find(|e| e.kind == ErrorKind::Cancelled)
    }
    /// Why plot `k` is incomplete, if it is.
    pub fn plot_error(&self, k: usize) -> Option<&Error> {
        self.plot_analysis.get(k).and_then(|&a| self.stats.analyses[a].error.as_ref())
    }
}

/// Counts what passes through to the caller's sink, and opens a plot there
/// with its first point: an analysis that fails or is stopped before it has a
/// result leaves no plot behind, whichever kind it is.
struct Counted<'a> {
    sink: &'a mut dyn Sink,
    points: u64,
    /// A plot that has begun and has no point yet.
    waiting: Option<PlotInfo>,
    open: bool,
    plots: usize,
}

impl Sink for Counted<'_> {
    fn begin(&mut self, info: &PlotInfo) -> Result<(), Error> {
        self.waiting = Some(info.clone());
        Ok(())
    }
    fn point(&mut self, row: &[f64]) -> Result<(), Error> {
        if let Some(info) = self.waiting.take() {
            self.sink.begin(&info)?;
            self.open = true;
            self.plots += 1;
        }
        // Totals that follow a spectrum are not more points of the analysis.
        if self.plots == 1 {
            self.points += 1;
        }
        self.sink.point(row)
    }
    fn incomplete(&mut self, why: &Error) {
        self.sink.incomplete(why);
    }
    fn end(&mut self) -> Result<(), Error> {
        self.waiting = None;
        if !std::mem::replace(&mut self.open, false) {
            return Ok(());
        }
        self.sink.end()
    }
}

impl Design {
    /// Run every analysis and keep the results. A failed analysis does not stop
    /// the others: look at [`Run::error`].
    pub fn run(&self) -> Result<Run, Error> {
        let mut memory = Memory::default();
        let mut run = self.run_into(&mut memory)?;
        run.plots = memory.plots;
        Ok(run)
    }

    /// Run every analysis, handing the results to `sink` as they come.
    /// `plots` of the returned value stays empty.
    pub fn run_into(&self, sink: &mut dyn Sink) -> Result<Run, Error> {
        self.run_controlled(sink, &mut Control::default())
    }

    /// The same under the control of the caller. A cancelled run keeps what it
    /// has: the plot of the analysis that was cancelled ends at its last point,
    /// and those that had not begun are reported as cancelled too.
    pub fn run_controlled(&self, sink: &mut dyn Sink, control: &mut Control<'_>) -> Result<Run, Error> {
        let started = Instant::now();
        let circuit = self.circuit()?;
        let first = prepared(&circuit)?;
        let mut run = Run {
            stats: Stats {
                elaborate_s: started.elapsed().as_secs_f64(),
                devices: circuit.devices.len(),
                unknowns: first.system().len() - 1,
                matrix_nonzeros: matrix_nonzeros(first.system()),
                ..Stats::default()
            },
            warnings: [&circuit.warnings[..], &first.system().warnings].concat(),
            inputs: self.inputs().clone(),
            ..Run::default()
        };
        let mut first = Some(first);
        for (index, analysis) in circuit.analyses.iter().enumerate() {
            let started = Instant::now();
            let mut out = Counted { sink: &mut *sink, points: 0, waiting: None, open: false, plots: 0 };
            let mut work = sumac_engine::Stats::default();
            // Each analysis starts afresh, as in SPICE: where an earlier one
            // ended must not choose between several solutions of this one.
            let sim = match first.take() {
                _ if control.cancel().is_requested() => Err(sumac_engine::Error::Cancelled.into()),
                Some(sim) => Ok(sim),
                None => Simulator::new(circuit.clone(), &builders()).map_err(Error::from),
            };
            let mut result = sim.and_then(|mut sim| {
                sim.set_cancel(control.cancel().clone());
                let result = self.analyse(&circuit, &mut sim, (index, analysis), &mut out, &mut work, control);
                // A temperature sweep has counted the work of its own circuits.
                if work == sumac_engine::Stats::default() {
                    work = sim.stats();
                }
                for w in sim.warnings() {
                    run.warnings.push(format!("{}: {w}", short_name(analysis)));
                }
                result
            });
            if out.open {
                if let Err(e) = &result {
                    out.incomplete(e);
                }
                result = result.and(out.end());
            }
            run.plot_analysis.extend(std::iter::repeat_n(run.stats.analyses.len(), out.plots));
            run.stats.analyses.push(Report {
                analysis: short_name(analysis),
                seconds: started.elapsed().as_secs_f64(),
                points: out.points,
                work,
                error: result.err(),
            });
        }
        Ok(run)
    }

    fn analyse(
        &self,
        circuit: &Circuit,
        sim: &mut Simulator,
        (index, analysis): (usize, &Analysis),
        out: &mut dyn Sink,
        work: &mut sumac_engine::Stats,
        control: &mut Control<'_>,
    ) -> Result<(), Error> {
        let mut done = 0;
        let mut count = |control: &mut Control<'_>, total: usize| {
            done += 1;
            control.report(Progress { analysis: index, reached: done as f64, end: total as f64, steps: done });
        };
        let record = Record::new(sim)?;
        let info = |kind: PlotKind, scale: Option<Signal>| PlotInfo {
            title: circuit.title.clone(),
            name: kind.title().into(),
            complex: kind == PlotKind::Ac,
            signals: scale.into_iter().chain(record.signals.iter().cloned()).collect(),
        };
        let mut row = Vec::new();
        let cancel = control.cancel().clone();
        match analysis {
            Analysis::Op => {
                sim.op()?;
                record.read(sim, sim.solution(), 0.0, &mut row);
                out.begin(&info(PlotKind::OperatingPoint, None))?;
                out.point(&row)?;
                count(control, 1);
                Ok(())
            }
            Analysis::Dc { sweeps } => {
                let header = info(PlotKind::DcSweep, Some(sweep_signal(circuit, sweeps)?));
                out.begin(&header)?;
                if sweeps.iter().any(|s| s.target == SweepTarget::Temperature) {
                    return self.temperature_sweep(&header, sweeps, out, work, &mut |total| count(control, total), &cancel);
                }
                let total = sweeps.iter().map(sweep_points).product::<Result<usize, _>>()?;
                let mut failed = Ok(());
                let solved = sim.dc_sweep_with(sweeps, |sim, at| {
                    if failed.is_ok() {
                        row.clear();
                        row.push(at[0]);
                        record.read(sim, sim.solution(), 0.0, &mut row);
                        failed = out.point(&row);
                        count(control, total);
                    }
                });
                solved.map_err(Error::from).and(failed)
            }
            &Analysis::Ac { scale, points, start, stop } => {
                // Check the request before writing anything.
                check_frequency_count(scale, points, start, stop)?;
                let total = sumac_engine::frequencies(scale, points, start, stop)?.len();
                // Internal values belong to the operating point, as in ngspice: the
                // same at every frequency.
                let inside = if record.has_internals() {
                    sim.op()?;
                    record.internals_at(sim, sim.solution())
                } else {
                    Vec::new()
                };
                out.begin(&info(PlotKind::Ac, Some(Signal::new("frequency", Unit::Hertz))))?;
                let mut failed = Ok(());
                let solved = sim.ac(scale, points, start, stop, |f, x| {
                    if failed.is_ok() {
                        row.clear();
                        row.extend([f, 0.0]);
                        row.extend(record.unknowns().iter().flat_map(|&u| [x[u as usize].re, x[u as usize].im]));
                        row.extend(inside.iter().flat_map(|&v| [v, 0.0]));
                        failed = out.point(&row);
                        count(control, total);
                    }
                });
                solved.map_err(Error::from).and(failed)
            }
            &Analysis::Tran { step, stop, start, max_step, uic } => {
                // It would stay where it starts, and nobody would notice.
                if let Some(d) = self.undriven(circuit) {
                    return Err(Error::state(format!(
                        "'{}' is an external source: a program has to step the transient analysis and drive it",
                        d.name
                    )));
                }
                if !(start >= 0.0 && start < stop) {
                    return Err(Error::argument(format!("transient analysis cannot record from {start} to {stop}")));
                }
                let max_step = max_step.unwrap_or_else(|| step.min((stop - start) / 50.0));
                sim.start_transient(&TranSpec { step, stop, max_step: Some(max_step), uic })?;
                out.begin(&info(PlotKind::Transient, Some(Signal::new("time", Unit::Second))))?;
                transient(sim, &record, (start, stop, max_step), out, &mut |reached, steps| {
                    control.report(Progress { analysis: index, reached, end: stop, steps })
                })
            }
            &Analysis::Noise { output, input, scale, points, start, stop } => {
                let kind = circuit.devices[input as usize].kind;
                let (density, total) = match kind {
                    sumac_circuit::Kind::ISource => {
                        (Unit::AmperePerRootHertz, Signal::new("i(inoise_total)", Unit::Ampere))
                    }
                    _ => (Unit::VoltPerRootHertz, Signal::new("v(inoise_total)", Unit::Volt)),
                };
                let mut header = info(PlotKind::NoiseSpectrum, None);
                header.signals = vec![
                    Signal::new("frequency", Unit::Hertz),
                    Signal::new("onoise_spectrum", Unit::VoltPerRootHertz),
                    Signal::new("inoise_spectrum", density),
                ];
                // Open the plot with the first point, so that a request that
                // is refused leaves nothing behind.
                check_frequency_count(scale, points, start, stop)?;
                let frequencies = sumac_engine::frequencies(scale, points, start, stop)?.len();
                let mut failed = Ok(());
                let mut began = false;
                let report = sim.noise(output, input, scale, points, start, stop, |p| {
                    if failed.is_ok() {
                        if !std::mem::replace(&mut began, true) {
                            failed = out.begin(&header);
                        }
                        failed = std::mem::replace(&mut failed, Ok(()))
                            .and_then(|()| out.point(&[p.frequency, p.output.sqrt(), p.input().sqrt()]));
                        count(control, frequencies);
                    }
                });
                failed?;
                let report = report?;
                out.end()?;
                header.name = PlotKind::NoiseTotal.title().into();
                header.signals = vec![Signal::new("v(onoise_total)", Unit::Volt), total];
                out.begin(&header)?;
                out.point(&[report.output.sqrt(), report.input.sqrt()])
            }
            other => Err(Error::unsupported(format!("analysis {other:?} is not supported"))),
        }
    }

    /// Elaborate the circuit once for each temperature, and go from point to
    /// point as in any other sweep: solutions and the state of switches carry
    /// over, and each run of the first sweep starts afresh.
    fn temperature_sweep(
        &self,
        header: &PlotInfo,
        sweeps: &[Sweep],
        out: &mut dyn Sink,
        work: &mut sumac_engine::Stats,
        count: &mut dyn FnMut(usize),
        cancel: &Cancel,
    ) -> Result<(), Error> {
        let counts = sweeps.iter().map(sweep_points).collect::<Result<Vec<_>, _>>()?;
        let total = counts.iter().product();
        let mut sims: HashMap<u64, (Simulator, Record)> = HashMap::new();
        let mut last = None;
        let mut at = vec![0.0; sweeps.len()];
        let mut row = Vec::new();
        let mut result = Ok(());
        for k in 0..total {
            let mut rest = k;
            let mut temp = None;
            let mut sources = Vec::new();
            for ((v, s), &n) in at.iter_mut().zip(sweeps).zip(&counts) {
                *v = s.start + (rest % n) as f64 * s.step;
                rest /= n;
                match s.target {
                    SweepTarget::Temperature => temp = Some(*v),
                    SweepTarget::Source(dev) => sources.push((dev, *v)),
                }
            }
            let t = temp.expect("a temperature sweep");
            if let Entry::Vacant(slot) = sims.entry(t.to_bits()) {
                let mut sim = Simulator::new(self.circuit_at(Some(t))?, &builders())?;
                sim.set_cancel(cancel.clone());
                let record = Record::new(&sim)?;
                if record.signals != header.signals[1..] {
                    return Err(Error::unsupported(format!(
                        "temperature sweep: the circuit has different signals at {t} degrees"
                    )));
                }
                slot.insert((sim, record));
            }
            let (sim, record) = sims.get_mut(&t.to_bits()).expect("inserted above");
            if k % counts[0] == 0 {
                last = None;
            }
            let solved = sim.dc_point(&sources, last.as_ref()).map(|(_, state)| state);
            result = solved.map_err(Error::from).and_then(|state| {
                last = Some(state);
                row.clear();
                row.push(at[0]);
                record.read(sim, sim.solution(), 0.0, &mut row);
                out.point(&row)
            });
            if result.is_err() {
                break;
            }
            count(total);
        }
        for (sim, _) in sims.values() {
            work.evaluations += sim.stats().evaluations;
            work.checks += sim.stats().checks;
            work.refined += sim.stats().refined;
            work.renewed += sim.stats().renewed;
        }
        result
    }
}

/// The simulator of the first analysis, if the run can begin. If it cannot, the error comes
/// with what had been noticed until then.
fn prepared(circuit: &Circuit) -> Result<Simulator, Error> {
    let mut warnings = circuit.warnings.clone();
    let mut prepare = || {
        if circuit.analyses.is_empty() {
            return Err(Error::argument("no analysis was asked for"));
        }
        let first = Simulator::new(circuit.clone(), &builders())?;
        warnings.extend_from_slice(&first.system().warnings);
        // A mistake in what to save should stop the run before any long analysis.
        Record::new(&first)?;
        if circuit.analyses.iter().any(|a| matches!(a, Analysis::Tran { .. })) {
            check_transient(circuit)?;
        }
        Ok(first)
    };
    prepare().map_err(|e| e.after(&warnings))
}

/// A transient analysis is looked at now and then: will it ever end? From one look to the next
/// it makes so many points, ...
const WINDOW: u64 = 200_000;
/// ... or records so many numbers, 40 MB, whichever comes first.
const NUMBERS: u64 = 5_000_000;
/// A look goes back over so many of these windows: 5 million points, or 1 GB. A clock that runs
/// for its first 10,000 periods in a run of a second, or an oscillator that is awake for 10 us,
/// looks as if it had no end for as long as it lasts.
const WINDOWS: usize = 25;
/// It will not end if a step covers, in the mean, less than this part of the longest one, ...
/// A diode without capacitance that rings against the winding of a converter makes steps of
/// 10 ps, in a run whose steps may be 10 us long: 1e-6. With 50 ns it is 2e-4.
const SLOW: f64 = 1e-3;
/// ... if the rest of the run would take more points than this ...
const MANY: f64 = 1e8;
/// ... and more numbers than this, 8 GB, ...
const LARGE: f64 = 1e9;
/// ... unless the longest step asks for as many steps as this. That is the way to run it all
/// the same, and no pace of the circuit can undo it.
const ASKED: f64 = 1e7;

/// Whether a transient analysis would not end at the pace of its last `points`, which have
/// covered the time `covered` until `now`. From `start` on, each point has `columns` numbers.
///
/// No condition is enough by itself. Many points may be what was asked for: who limits the
/// steps to 1 ns in a run of a second wants a billion of them. Steps far below the longest one
/// are nothing unusual, at an edge or in a short burst. And an oscillator of 2.5 GHz that is
/// watched for a millisecond makes 200 million points, which is 5 GB with two signals and no
/// reason to stop. Counts and simulated time decide, never a clock: a busy machine stops a run
/// where an idle one does.
fn runaway(covered: f64, points: u64, now: f64, (start, stop, max_step): (f64, f64, f64), columns: u64) -> bool {
    let pace = covered / points as f64;
    let (rest, recorded) = (stop - now, stop - now.max(start));
    // What is not recorded takes time, but no room. It counts like a point with a single signal.
    let numbers = (recorded * columns as f64 + (rest - recorded) * 2.0) / pace;
    pace < SLOW * max_step && rest / pace > MANY && numbers > LARGE && stop / max_step < ASKED
}

/// The error of a run that would not end: its last `points` have covered only the time `covered`.
fn endless(sim: &Simulator, points: u64, covered: f64, (start, stop): (f64, f64), columns: u64) -> Error {
    let (now, pace) = (sim.time(), covered / points as f64);
    let gigabytes = (stop - now.max(start)) / pace * columns as f64 * 8e-9;
    let size = if gigabytes >= 1.0 { format!(", {gigabytes:.0} GB") } else { String::new() };
    let fast = sim.hardest_to_follow().map_or(String::new(), |u| {
        format!("; something there moves far faster than the rest of the circuit, hardest to follow: {u}")
    });
    // The longest step makes 20 million points at least, which are 160 MB for each signal.
    let fewer = if columns * WINDOW > NUMBERS { "keep fewer signals (.save) and " } else { "" };
    Error::new(
        ErrorKind::Solve,
        format!(
            "too many points at t = {now:e} s: the last {:.0e} cover only {covered:.1e} s, and at this pace the rest \
             would take about {:.0e} more{size}{fast}. To run it all the same, {fewer}give .tran a longest step (its \
             fourth number) of at most {:.0e}",
            points as f64,
            (stop - now) / pace,
            // Half of what would do, because it is rounded.
            stop / ASKED / 2.0
        ),
    )
}

fn transient(
    sim: &mut Simulator,
    wanted: &Record,
    (start, stop, max_step): (f64, f64, f64),
    out: &mut dyn Sink,
    progress: &mut dyn FnMut(f64, u64),
) -> Result<(), Error> {
    let mut row = Vec::with_capacity(wanted.signals.len() + 1);
    let mut record = |sim: &Simulator, out: &mut dyn Sink| {
        row.clear();
        row.push(sim.time());
        wanted.read(sim, sim.committed(), sim.time(), &mut row);
        out.point(&row)
    };
    if start == 0.0 {
        record(sim, out)?;
    }
    let columns = wanted.signals.len() as u64 + 1;
    // Points and time at the last looks, as far back as the next one goes, and the numbers since.
    let (mut points, mut looks, mut numbers) = (0, VecDeque::from([(0, sim.time())]), 0);
    while sim.time() < stop {
        // Land exactly on the first time to be recorded.
        let limit = if sim.time() < start { start } else { stop };
        sim.propose(limit).map_err(|e| match e {
            sumac_engine::Error::Cancelled => {
                Error::new(ErrorKind::Cancelled, format!("cancelled at t = {:e} s of {stop:e} s", sim.time()))
            }
            e => e.into(),
        })?;
        sim.commit(false);
        if sim.time() >= start {
            record(sim, out)?;
            numbers += columns;
        }
        progress(sim.time(), sim.stats().accepted);
        points += 1;
        if points - looks[looks.len() - 1].0 == WINDOW || numbers >= NUMBERS {
            if looks.len() == WINDOWS {
                let (before, since) = looks[0];
                let (last, covered) = (points - before, sim.time() - since);
                if runaway(covered, last, sim.time(), (start, stop, max_step), columns) {
                    return Err(endless(sim, last, covered, (start, stop), columns));
                }
                looks.pop_front();
            }
            looks.push_back((points, sim.time()));
            numbers = 0;
        }
    }
    Ok(())
}

/// The list of frequencies is made before the first is solved: one that does
/// not fit in memory would end the whole process.
fn check_frequency_count(scale: SweepScale, points: usize, start: f64, stop: f64) -> Result<(), Error> {
    const MOST: f64 = 1e7;
    // Differences of logarithms, so that the ratio cannot overflow.
    let count = match scale {
        SweepScale::Decade => points as f64 * (stop.log10() - start.log10()) + 1.0,
        SweepScale::Octave => points as f64 * (stop.log2() - start.log2()) + 1.0,
        _ => points as f64,
    };
    // Nonsense in the frequencies themselves is reported by the engine, so a
    // count that is not a number is let through to it.
    let logarithmic = matches!(scale, SweepScale::Decade | SweepScale::Octave);
    if (!logarithmic || (start > 0.0 && stop.is_finite())) && count > MOST {
        return Err(Error::argument(format!("{count:.0} frequency points asked for; at most {MOST:.0} are possible")));
    }
    Ok(())
}

fn sweep_points(s: &Sweep) -> Result<usize, Error> {
    let count = (s.stop - s.start) / s.step;
    if !(0.0..=1e8).contains(&count) {
        return Err(Error::argument(format!("cannot sweep from {} to {} in steps of {}", s.start, s.stop, s.step)));
    }
    Ok((count + 1e-6).floor() as usize + 1)
}

/// The independent variable of a DC sweep, named as ngspice names it.
fn sweep_signal(circuit: &Circuit, sweeps: &[Sweep]) -> Result<Signal, Error> {
    let mut total = 1usize;
    for (k, s) in sweeps.iter().enumerate() {
        total = total
            .checked_mul(sweep_points(s)?)
            .filter(|&t| t <= 100_000_000)
            .ok_or_else(|| Error::argument("DC sweep has too many points"))?;
        // The inner value would be overwritten by the outer one, while the
        // results went on showing the inner one.
        if sweeps[..k].iter().any(|o| o.target == s.target) {
            let what = match s.target {
                SweepTarget::Temperature => "the temperature",
                SweepTarget::Source(d) => circuit.devices.get(d as usize).map_or("a source", |d| &d.name),
            };
            return Err(Error::argument(format!("DC sweep: {what} is swept twice")));
        }
    }
    let first = sweeps.first().ok_or_else(|| Error::argument("DC sweep without anything to sweep"))?;
    match first.target {
        SweepTarget::Temperature => Ok(Signal::new("temp-sweep", Unit::Celsius)),
        SweepTarget::Source(d) => match circuit.devices.get(d as usize).map(|d| d.kind) {
            Some(sumac_circuit::Kind::VSource) => Ok(Signal::new("v(v-sweep)", Unit::Volt)),
            Some(sumac_circuit::Kind::ISource) => Ok(Signal::new("i(i-sweep)", Unit::Ampere)),
            _ => Err(Error::new(ErrorKind::Argument, "DC sweep of something that is not an independent source")),
        },
    }
}

fn short_name(a: &Analysis) -> &'static str {
    match a {
        Analysis::Op => "op",
        Analysis::Dc { .. } => "dc",
        Analysis::Ac { .. } => "ac",
        Analysis::Tran { .. } => "tran",
        Analysis::Noise { .. } => "noise",
        _ => "unknown",
    }
}

/// Entries of the matrix that can be nonzero: the diagonal of every voltage
/// unknown, the linear elements and the device Jacobians.
fn matrix_nonzeros(sys: &System) -> usize {
    let voltages = (1..sys.len() as Unknown).filter(|&u| sys.kind(u) == UnknownKind::Voltage);
    let mut entries: Vec<(Unknown, Unknown)> = voltages.map(|u| (u, u)).collect();
    entries.extend(sys.stamps.iter().map(|s| (s.row, s.col)));
    for b in &sys.batches {
        let t = b.topology();
        for local in t.index.chunks_exact(t.n_local) {
            let pairs = t.jacobian.iter().map(|&(r, c)| (local[r as usize], local[c as usize]));
            entries.extend(pairs.filter(|&(r, c)| r != 0 && c != 0));
        }
    }
    entries.sort_unstable();
    entries.dedup();
    entries.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_without_end_is_told_from_a_long_one() {
        // 200,000 points with four signals in the middle of a run that is recorded from its start.
        let look = |covered, stop: f64, max_step| runaway(covered, WINDOW, 0.5 * stop, (0.0, stop, max_step), 5);
        // Something rings, in steps of 10 ps, in a run of 6.6 ms with one print step or another.
        for max_step in [1.3e-4, 1e-5, 2e-8] {
            assert!(look(2e-6, 6.6e-3, max_step));
        }
        // Whoever asks for ten million steps gets them, whatever the pace is.
        for pace in [1e-11, 1e-15, 1e-19] {
            assert!(!look(2e5 * pace, 6.6e-3, 6.5e-10));
        }
        // The ringing, if it is over soon: 190 million points, fewer than 8 GB. With 1,000 numbers
        // for each of them it is 90 million that are too few to stop.
        assert!(!look(2e-6, 3.8e-3, 1.3e-4) && look(2e-6, 4.2e-3, 1.3e-4));
        let wide = |start, stop: f64| runaway(2e-6, WINDOW, 0.5 * stop, (start, stop, 1.3e-4), 1000);
        assert!(!wide(0.0, 1.8e-3) && wide(0.0, 2.2e-3));
        // If only the last microsecond is recorded, it takes more than 400 million.
        assert!(!wide(7.9e-3, 7.901e-3) && wide(1.1e-2, 1.1001e-2));
        // One jump after another, each a millionth of the longest step long. Asked for were 5 million.
        assert!(look(2e5 * 1e-16, 5e-4, 1e-10));
        // An oscillator of 2.4 GHz, watched for 10 ms with a print step of 10 ns.
        assert!(!look(2.8e-6, 1e-2, 1e-8));
    }
}
