/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Runs every analysis a circuit asks for.

use crate::data::{Memory, Plot, PlotInfo, PlotKind, Signal, Sink, Unit};
use crate::signals::{check_transient, Record, RecordedSource};
use crate::{builders, Control, Design, Error, ErrorKind, Inputs, Progress, TranSpec};
use sumac_circuit::{
    longest_step, Analysis, Circuit, DeviceId, Integration, NodeId, Numeric, Output, Preset, Sweep, SweepList,
    SweepScale, SweepTarget, GROUND,
};
use sumac_device::{System, Unknown, UnknownKind};
use sumac_engine::{
    By, Cancel, ErrorTerm, FactorFor, Mark, Remark, Sensitivity, SetBy, Simulator, SolveFor, SourceChargeSummary,
};
use sumac_num::{math, real};
use std::collections::hash_map::Entry;
use std::collections::{HashMap, VecDeque};
use std::time::Instant;

/// Coulomb summary of one recorded source current in a transient analysis (`docs/modes.md`).
#[derive(Clone, Debug, PartialEq)]
pub struct SourceCharge {
    pub name: String,
    pub charge_c: f64,
    pub q_mismatch_c: Option<f64>,
    pub undrawn_bound_c: Option<f64>,
}

/// What one analysis did.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// `op`, `dc`, `ac`, `tran`, `noise`, `tf`, `sens` or `pz`.
    pub analysis: &'static str,
    pub seconds: f64,
    /// Points recorded.
    pub points: u64,
    pub work: sumac_engine::Stats,
    /// The numeric mode that actually ran (`Strict` in this version).
    pub numeric: Numeric,
    /// What was asked for when it differs from `numeric`.
    pub numeric_asked: Option<Numeric>,
    /// The preset that actually ran (`Fast` only with trapezoidal integration; `Golden` otherwise).
    pub preset: Preset,
    /// What was asked for when it differs from `preset`.
    pub preset_asked: Option<Preset>,
    /// Accumulated plain-trapezoidal phase lag (in radians) of a watched oscillating mode under `preset=fast`.
    pub fast_oscillator_phase_rad: Option<f64>,
    pub undrawn_sources: bool,
    pub source_charges: Vec<SourceCharge>,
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
        let json_num = |v: f64| if v.is_finite() { format!("{v:?}") } else { "null".into() };
        let json_opt = |v: Option<f64>| v.filter(|x| x.is_finite()).map_or_else(|| "null".into(), |x| format!("{x:?}"));
        let one = |r: &Report| {
            // Only a transient analysis has steps.
            let (modes, steps) = if r.analysis == "tran" {
                let w = &r.work;
                let single = counts(
                    &["tested", "passed", "kept_slopes", "growth_asked", "rows_after", "rows_within", "question_factorizations", "question_solves"],
                    &[w.tested, w.passed, w.kept_slopes, w.growth_asked, w.rows_after, w.rows_within, w.question_factorizations, w.question_solves],
                );
                let (factored, solved) = (counts(&FactorFor::NAMES, &w.factorizations_for), counts(&SolveFor::NAMES, &w.solves_for));
                let (set_by, error_term) = (counts(&SetBy::NAMES, &w.set_by), counts(&ErrorTerm::NAMES, &w.error_term));
                let sources = if r.source_charges.is_empty() {
                    String::new()
                } else {
                    let entries: Vec<_> = r
                        .source_charges
                        .iter()
                        .map(|s| {
                            format!(
                                "{}:{{\"charge_c\":{},\"q_mismatch_c\":{},\"undrawn_bound_c\":{}}}",
                                quote(&s.name),
                                json_num(s.charge_c),
                                json_opt(s.q_mismatch_c),
                                json_opt(s.undrawn_bound_c),
                            )
                        })
                        .collect();
                    format!(",\"source_charges\":{{{}}}", entries.join(","))
                };
                let num_asked = r
                    .numeric_asked
                    .filter(|&a| a != r.numeric)
                    .map_or_else(String::new, |a| format!(",\"numeric_asked\":\"{}\"", a.as_str()));
                let pre_asked = r
                    .preset_asked
                    .filter(|&a| a != r.preset)
                    .map_or_else(String::new, |a| format!(",\"preset_asked\":\"{}\"", a.as_str()));
                let osc_phase = r
                    .fast_oscillator_phase_rad
                    .filter(|&x| x.is_finite() && x > 0.0)
                    .map_or_else(String::new, |x| format!(",\"fast_oscillator_phase_rad\":{}", json_num(x)));
                let modes = format!(
                    ",\"numeric\":\"{}\"{num_asked},\"preset\":\"{}\"{pre_asked}",
                    r.numeric.as_str(),
                    r.preset.as_str()
                );
                let steps = format!(
                    ",\"undrawn_sources\":{}{osc_phase},{single},\"factorizations_for\":{{{factored}}},\"solves_for\":{{{solved}}},\"set_by\":{{{set_by}}},\"error_term\":{{{error_term}}}{sources}",
                    r.undrawn_sources
                );
                (modes, steps)
            } else {
                (String::new(), String::new())
            };
            let error = r.error.as_ref().map_or(String::new(), |e| format!(",\"error\":{}", quote(&e.to_string())));
            format!(
                "{{\"type\":\"{}\"{modes},\"seconds\":{:.6},\"points\":{},\"accepted\":{},\"rejected\":{},\"diverged\":{},\"unstable\":{},\"evaluations\":{},\"checks\":{},\"factorizations\":{},\"solves\":{},\"drawn\":{},\"kinks\":{},\"jumps\":{},\"unheld\":{},\"events_not_located\":{},\"blind_first_steps\":{},\"refined\":{},\"renewed\":{},\"questions\":{},\"short_questions\":{},\"limited_steps\":{}{steps}{error}}}",
                r.analysis, r.seconds, r.points, r.work.accepted, r.work.rejected, r.work.diverged, r.work.unstable, r.work.evaluations, r.work.checks, r.work.factorizations, r.work.solves, r.work.drawn, r.work.kinks, r.work.jumps, r.work.unheld,
                r.work.events_not_located, r.work.blind_first_steps, r.work.refined, r.work.renewed, r.work.questions,
                r.work.short_questions,
                r.work.limited_steps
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

/// Numbers with their names, as the members of an object of JSON.
fn counts(names: &[&str], n: &[u64]) -> String {
    let all: Vec<_> = names.iter().zip(n).map(|(name, n)| format!("\"{name}\":{n}")).collect();
    all.join(",")
}

pub(crate) fn quote(s: &str) -> String {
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
    /// What may be good to know and is no reason to worry, such as a voltage that no
    /// direct current decides about. One for each topic, about all analyses together.
    pub remarks: Vec<Remark>,
    /// Operating points and other states that the circuit does not stay in, such as that of an
    /// oscillator at rest: see [`sumac_engine::Simulator::notes`].
    pub notes: Vec<String>,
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

/// A value as a result shows it. The sign of a zero, and of what is not a number, says
/// nothing about a circuit, but it is up to the processor and the compiler.
fn plain(v: f64) -> f64 {
    if v.is_nan() { math::NAN } else { v + 0.0 }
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
    /// The point that is passed on.
    row: Vec<f64>,
}

impl Sink for Counted<'_> {
    fn begin(&mut self, info: &PlotInfo) -> Result<(), Error> {
        self.waiting = Some(info.clone());
        Ok(())
    }
    fn point(&mut self, row: &[f64]) -> Result<(), Error> {
        self.row(row, Mark::Point)
    }
    fn row(&mut self, row: &[f64], mark: Mark) -> Result<(), Error> {
        if mark != Mark::Point && self.sink.points_only() {
            return Ok(());
        }
        if let Some(info) = self.waiting.take() {
            self.sink.begin(&info)?;
            self.open = true;
            self.plots += 1;
        }
        // Totals that follow a spectrum are not more points of the analysis.
        if self.plots == 1 {
            self.points += 1;
        }
        self.row.clear();
        self.row.extend(row.iter().map(|&v| plain(v)));
        self.sink.row(&self.row, mark)
    }
    fn announce(&mut self, info: &PlotInfo) -> Result<(), Error> {
        self.sink.announce(info)
    }
    fn points_only(&self) -> bool {
        self.sink.points_only()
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
        self.run_cards(sink, control, false)
    }

    /// The same for a sink that takes the rows of one transient analysis and nothing else: any other
    /// netlist is refused before the run.
    pub fn run_transient_into(&self, sink: &mut dyn Sink, control: &mut Control<'_>) -> Result<Run, Error> {
        self.run_cards(sink, control, true)
    }

    fn run_cards(&self, sink: &mut dyn Sink, control: &mut Control<'_>, one_transient: bool) -> Result<Run, Error> {
        let started = Instant::now();
        let mut circuit = self.circuit()?;
        if one_transient && !matches!(circuit.analyses[..], [Analysis::Tran { .. }]) {
            let found: Vec<_> = circuit.analyses.iter().map(short_name).collect();
            let found = if found.is_empty() { "none".into() } else { found.join(", ") };
            let what = format!("this call does one transient analysis and nothing else; the circuit asks for: {found}");
            return Err(Error::argument(what).after(&circuit.warnings));
        }
        crate::session::tell_not_run(self, &mut circuit.warnings);
        let mut run = self.run_circuit(&circuit, started, sink, control)?;
        // `.print` has always been a wish for what to record, and that is done.
        if let Some(card) = circuit.after.iter().find(|c| c.word != ".print") {
            run.warnings.push(format!("'{}' is not worked out by run(), only by simulate()", card.word));
        }
        Ok(run)
    }

    /// Run the analyses of a circuit that has been worked out from this design, for whoever has
    /// to see it as well. `started` is when that began.
    pub(crate) fn run_circuit(
        &self,
        circuit: &Circuit,
        started: Instant,
        sink: &mut dyn Sink,
        control: &mut Control<'_>,
    ) -> Result<Run, Error> {
        let first = prepared(circuit)?;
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
            let mut out = Counted { sink: &mut *sink, points: 0, waiting: None, open: false, plots: 0, row: Vec::new() };
            let mut work = sumac_engine::Stats::default();
            // Each analysis starts afresh, as in SPICE: where an earlier one
            // ended must not choose between several solutions of this one.
            let sim = match first.take() {
                _ if control.cancel().is_requested() => Err(sumac_engine::Error::Cancelled.into()),
                Some(sim) => Ok(sim),
                None => Simulator::new(circuit.clone(), &builders()).map_err(Error::from),
            };
            let mut tran_sources: (bool, Vec<SourceCharge>) = (false, Vec::new());
            let mut fast_osc_phase: Option<f64> = None;
            let mut result = sim.and_then(|mut sim| {
                sim.set_cancel(control.cancel().clone());
                let mut said = Vec::new();
                let result = self.analyse(
                    circuit,
                    &mut sim,
                    (index, analysis),
                    &mut out,
                    &mut work,
                    (&mut run.remarks, &mut said),
                    &mut tran_sources,
                    control,
                );
                // A temperature sweep has counted the work of its own circuits.
                if work == sumac_engine::Stats::default() {
                    work = sim.stats();
                }
                fast_osc_phase = sim.fast_oscillator_phase_rad();
                for w in said.iter().chain(sim.warnings()) {
                    run.warnings.push(format!("{}: {w}", short_name(analysis)));
                }
                sim.remarks().iter().for_each(|r| r.clone().join(&mut run.remarks));
                run.notes.extend_from_slice(sim.notes());
                result
            });
            if out.open {
                if let Err(e) = &result {
                    out.incomplete(e);
                }
                result = result.and(out.end());
            }
            let numeric_ran = Numeric::Strict;
            let numeric_asked = (circuit.options.numeric != numeric_ran).then_some(circuit.options.numeric);
            let preset_ran = if matches!(analysis, Analysis::Tran { .. })
                && circuit.options.preset == Preset::Fast
                && circuit.options.method == Integration::Trapezoidal
            {
                Preset::Fast
            } else {
                Preset::Golden
            };
            let preset_asked = (circuit.options.preset != preset_ran).then_some(circuit.options.preset);
            run.plot_analysis.extend(std::iter::repeat_n(run.stats.analyses.len(), out.plots));
            run.stats.analyses.push(Report {
                analysis: short_name(analysis),
                seconds: started.elapsed().as_secs_f64(),
                points: out.points,
                work,
                numeric: numeric_ran,
                numeric_asked,
                preset: preset_ran,
                preset_asked,
                fast_oscillator_phase_rad: fast_osc_phase,
                undrawn_sources: tran_sources.0,
                source_charges: tran_sources.1,
                error: result.err(),
            });
        }
        let (doubtful, remarks): (Vec<_>, Vec<_>) = run.remarks.into_iter().partition(Remark::is_warning);
        run.remarks = remarks;
        run.warnings.extend(doubtful.iter().map(Remark::to_string));
        Ok(run)
    }

    #[allow(clippy::too_many_arguments)]
    fn analyse(
        &self,
        circuit: &Circuit,
        sim: &mut Simulator,
        (index, analysis): (usize, &Analysis),
        out: &mut dyn Sink,
        work: &mut sumac_engine::Stats,
        (remarks, warnings): (&mut Vec<Remark>, &mut Vec<String>),
        tran_sources: &mut (bool, Vec<SourceCharge>),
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
            Analysis::Dc { .. } | Analysis::DcList { .. } => {
                let loops = loops(analysis);
                let header = info(PlotKind::DcSweep, Some(sweep_signal(circuit, &loops)?));
                out.begin(&header)?;
                if loops.iter().any(|l| l.target() == SweepTarget::Temperature) {
                    return self.temperature_sweep(circuit, &header, &loops, out, work, (remarks, warnings), &mut |total| count(control, total), &cancel);
                }
                let total = loops.iter().map(Loop::count).product::<Result<usize, _>>()?;
                let mut failed = Ok(());
                let each = |sim: &Simulator, at: &[f64]| {
                    if failed.is_ok() {
                        row.clear();
                        row.push(at[0]);
                        record.read(sim, sim.solution(), 0.0, &mut row);
                        failed = out.point(&row);
                        count(control, total);
                    }
                };
                let solved = match analysis {
                    Analysis::DcList { sweeps } => sim.dc_lists_with(sweeps, each),
                    Analysis::Dc { sweeps } => sim.dc_sweep_with(sweeps, each),
                    _ => unreachable!("matched above"),
                };
                solved.map_err(Error::from).and(failed)
            }
            &Analysis::Ac { scale, points, start, stop } => {
                // Check the request before writing anything.
                check_frequency_count(scale, points, start, stop)?;
                let total = sumac_engine::frequencies(scale, points, start, stop)?.len();
                // Internal values belong to the operating point, as in ngspice: the
                // same at every frequency.
                let inside = if record.has_internals() {
                    sim.small_signal_point()?;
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
                let longest = longest_step(start, stop);
                let step = if step == 0.0 { longest } else { step };
                let given = max_step;
                let max_step = given.unwrap_or_else(|| step.min(longest));
                // From the start on the engine finds the same length and knows that nobody asked for it.
                let limit = if start > 0.0 { Some(max_step) } else { given };
                sim.start_transient(&TranSpec { step, stop, max_step: limit, uic })?;
                let header = info(PlotKind::Transient, Some(Signal::new("time", Unit::Second)));
                out.announce(&header)?;
                out.begin(&header)?;
                transient(
                    sim,
                    &record,
                    (start, stop, max_step),
                    out,
                    tran_sources,
                    &mut |reached, steps| {
                        control.report(Progress { analysis: index, reached, end: stop, steps })
                    },
                )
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
            &Analysis::Tf { output, input } => {
                let found = sim.transfer(output, input)?;
                let mut header = info(PlotKind::TransferFunction, None);
                header.signals = transfer_signals(circuit, output, input);
                out.begin(&header)?;
                out.point(&[found.gain, found.output, found.input].map(plain))?;
                count(control, 1);
                Ok(())
            }
            &Analysis::Sens { output, ac } => {
                let mut total = 1;
                if let Some((scale, points, start, stop)) = ac {
                    check_frequency_count(scale, points, start, stop)?;
                    total = sumac_engine::frequencies(scale, points, start, stop)?.len();
                }
                let mut header = info(PlotKind::Sensitivity, ac.map(|_| Signal::new("frequency", Unit::Hertz)));
                header.complex = ac.is_some();
                header.signals.truncate(usize::from(ac.is_some()));
                let unit = if matches!(output, Output::Voltage(..)) { Unit::Volt } else { Unit::Ampere };
                let mut failed = Ok(());
                let mut began = false;
                let solved = sim.sensitivities(output, ac, &builders(), |f, list, values| {
                    if failed.is_err() {
                        return;
                    }
                    if !std::mem::replace(&mut began, true) {
                        header.signals.extend(list.iter().map(|s| sensitivity_signal(circuit, s, unit)));
                        failed = out.begin(&header);
                    }
                    row.clear();
                    match ac {
                        Some(_) => {
                            row.extend([f, 0.0]);
                            row.extend(values.iter().flat_map(|v| [plain(v.re), plain(v.im)]));
                        }
                        None => row.extend(values.iter().map(|v| plain(v.re))),
                    }
                    failed = std::mem::replace(&mut failed, Ok(())).and_then(|()| out.point(&row));
                    count(control, total);
                });
                solved.map_err(Error::from).and(failed)
            }
            &Analysis::Pz { input, output, volts, poles, zeros } => {
                let of = sumac_engine::PoleZero { input, output, volts };
                sim.poles_and_zeros(of, poles, zeros).map_err(Error::from).and_then(|found| {
                    let mut header = info(PlotKind::PoleZero, None);
                    header.complex = true;
                    header.signals.clear();
                    for (name, places) in [("pole", &found.0), ("zero", &found.1)] {
                        header.signals.extend((1..=places.len()).map(|k| Signal::new(format!("{name}({k})"), Unit::RadPerSecond)));
                        row.extend(places.iter().flat_map(|s| [plain(s.re), plain(s.im)]));
                    }
                    if row.is_empty() {
                        return Ok(());
                    }
                    out.begin(&header)?;
                    count(control, 1);
                    out.point(&row)
                })
            }
            other => Err(Error::unsupported(format!("analysis {other:?} is not supported"))),
        }
    }

    /// Elaborate the circuit once for each temperature, and go from point to
    /// point as in any other sweep: solutions and the state of switches carry
    /// over, and each run of the first sweep starts afresh.
    fn temperature_sweep(
        &self,
        circuit: &Circuit,
        header: &PlotInfo,
        loops: &[Loop<'_>],
        out: &mut dyn Sink,
        work: &mut sumac_engine::Stats,
        (remarks, warnings): (&mut Vec<Remark>, &mut Vec<String>),
        count: &mut dyn FnMut(usize),
        cancel: &Cancel,
    ) -> Result<(), Error> {
        let counts = loops.iter().map(Loop::count).collect::<Result<Vec<_>, _>>()?;
        let total = counts.iter().product();
        let mut sims: HashMap<u64, (Simulator, Record)> = HashMap::new();
        let mut last = None;
        let mut at = vec![0.0; loops.len()];
        let mut row = Vec::new();
        let mut result = Ok(());
        for k in 0..total {
            let mut rest = k;
            let mut temp = None;
            let mut sources = Vec::new();
            for ((v, l), &n) in at.iter_mut().zip(loops).zip(&counts) {
                *v = l.at(rest % n);
                rest /= n;
                match l.target() {
                    SweepTarget::Temperature => temp = Some(*v),
                    SweepTarget::Source(dev) => sources.push((dev, *v)),
                }
            }
            let t = temp.expect("a temperature sweep");
            if let Entry::Vacant(slot) = sims.entry(t.to_bits()) {
                let mut there = self.circuit_at(Some(t))?;
                // A block of commands records more than the netlist says. These go by number, so the
                // devices and nodes have to be the same.
                let names = |c: &Circuit| c.devices.iter().map(|d| d.name.clone()).collect::<Vec<_>>();
                let nodes = |c: &Circuit| (0..c.node_count() as NodeId).map(|n| c.node_name(n).to_string()).collect::<Vec<_>>();
                if there.saves != circuit.saves && names(&there) == names(circuit) && nodes(&there) == nodes(circuit) {
                    there.saves.clone_from(&circuit.saves);
                }
                let mut sim = Simulator::new(there, &builders())?;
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
            // Each temperature has a simulator of its own, and one that warns is enough.
            if warnings.is_empty() {
                warnings.extend_from_slice(sim.warnings());
            }
            if result.is_err() {
                break;
            }
            count(total);
        }
        let mut all: Vec<_> = sims.iter().collect();
        all.sort_by_key(|(&t, _)| t);
        for (_, (sim, _)) in all {
            sim.remarks().iter().for_each(|r| r.clone().join(remarks));
            work.evaluations += sim.stats().evaluations;
            work.checks += sim.stats().checks;
            work.refined += sim.stats().refined;
            work.renewed += sim.stats().renewed;
        }
        result
    }
}

/// The three values of a transfer function, named as in ngspice.
fn transfer_signals(circuit: &Circuit, output: Output, input: DeviceId) -> Vec<Signal> {
    let device = |id: DeviceId| &circuit.devices[id as usize].name;
    let (volts, at) = match output {
        Output::Voltage(a, GROUND) => (true, format!("output_impedance_at_v({})", circuit.node_name(a))),
        Output::Voltage(a, b) => (true, format!("output_impedance_at_v({},{})", circuit.node_name(a), circuit.node_name(b))),
        Output::Current(id) => (false, format!("{}#output_impedance", device(id))),
    };
    let unit = match (volts, circuit.devices[input as usize].kind == sumac_circuit::Kind::VSource) {
        (true, false) => Unit::Ohm,
        (false, true) => Unit::Siemens,
        _ => Unit::None,
    };
    vec![
        Signal::new("transfer_function", unit),
        Signal::new(at, Unit::Ohm),
        Signal::new(format!("{}#input_impedance", device(input)), Unit::Ohm),
    ]
}

/// The names that ngspice gives. `unit` is that of the output.
fn sensitivity_signal(circuit: &Circuit, of: &Sensitivity, unit: Unit) -> Signal {
    let (end, unit) = match of.by {
        By::Value => ("", Unit::None),
        By::AcValue => ("_ac", Unit::None),
        By::Copies => ("_m", unit),
        By::Logarithm => ("_scale", unit),
        By::AcMagnitude => ("_acmag", Unit::None),
    };
    Signal::new(format!("{}{end}", circuit.devices[of.device as usize].name), unit)
}

/// The simulator of the first analysis, if the run can begin. If it cannot, the error comes
/// with what had been noticed until then.
fn prepared(circuit: &Circuit) -> Result<Simulator, Error> {
    let mut warnings = circuit.warnings.clone();
    let mut prepare = || {
        if circuit.analyses.is_empty() {
            return Err(Error::argument("no analysis was asked for"));
        }
        // A drawing that was exported as a subcircuit, with nothing that calls it.
        if circuit.devices.is_empty() {
            return Err(Error::argument("the circuit has no elements; those of a subcircuit count only where an 'x' element calls it"));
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
/// covered the time `covered` until `now`. From `start` on, each point leaves `numbers` behind: one
/// for the time and one for each signal, and as many again for each more row that it has.
///
/// No condition is enough by itself. Many points may be what was asked for: who limits the
/// steps to 1 ns in a run of a second wants a billion of them. Steps far below the longest one
/// are nothing unusual, at an edge or in a short burst. And an oscillator of 2.5 GHz that is
/// watched for a millisecond makes 200 million points, which is 5 GB with two signals and no
/// reason to stop. Counts and simulated time decide, never a clock: a busy machine stops a run
/// where an idle one does.
fn runaway(covered: f64, points: u64, now: f64, (start, stop, max_step): (f64, f64, f64), numbers: f64) -> bool {
    let pace = covered / points as f64;
    let (rest, recorded) = (stop - now, stop - now.max(start));
    // What is not recorded takes time, but no room. It counts like a point with a single signal.
    let numbers = (recorded * numbers + (rest - recorded) * 2.0) / pace;
    pace < SLOW * max_step && rest / pace > MANY && numbers > LARGE && stop / max_step < ASKED
}

/// The error of a run that would not end: its last `points` have covered only the time `covered`.
fn endless(sim: &Simulator, points: u64, covered: f64, (start, stop): (f64, f64), numbers: f64) -> Error {
    let (now, pace) = (sim.time(), covered / points as f64);
    let gigabytes = (stop - now.max(start)) / pace * numbers * 8e-9;
    let size = if gigabytes >= 1.0 { format!(", {gigabytes:.0} GB") } else { String::new() };
    let fast = sim.hardest_to_follow().map_or(String::new(), |u| {
        format!("; something there moves far faster than the rest of the circuit, hardest to follow: {u}")
    });
    // The longest step makes 20 million points at least, which are 160 MB for each signal.
    let fewer = if numbers * WINDOW as f64 > NUMBERS as f64 { "keep fewer signals (.save) and " } else { "" };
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
    tran_sources: &mut (bool, Vec<SourceCharge>),
    progress: &mut dyn FnMut(f64, u64),
) -> Result<(), Error> {
    let recorded_sources = wanted.recorded_sources(sim);
    let tracks_sources = sim.tracks_undrawn_sources();
    // The charge of every recorded source, twice, and its current in the row before, at `last_time`.
    let mut charges: Vec<(usize, f64, f64)> = recorded_sources.iter().map(|s| (s.0, 0.0, 0.0)).collect();
    let mut last_time = f64::INFINITY;
    // What the undrawn steps add to the currents of devices that are recorded, which `fast` alone asks.
    let mut devices: Vec<DeviceCharge> = if tracks_sources { vec![DeviceCharge::default(); charges.len()] } else { Vec::new() };
    let mut values = Vec::with_capacity(wanted.signals.len() + 1);
    // Hands out the rows that are ready, and returns how many of them are kept.
    let mut record = |sim: &mut Simulator, out: &mut dyn Sink, all: bool| -> Result<u64, Error> {
        let mut rows = sim.take_rows();
        if all {
            rows.extend(sim.last_rows());
        }
        let mut kept = 0;
        for row in rows.iter().filter(|r| r.time >= start) {
            values.clear();
            values.push(row.time);
            wanted.read(sim, &row.x, row.time, &mut values);
            let emitted = row.mark == Mark::Point || !out.points_only();
            if emitted && !charges.is_empty() {
                let dt = math::max(row.time - last_time, 0.0);
                for (k, ((_, _, kind), device)) in recorded_sources.iter().zip(&mut devices).enumerate() {
                    if matches!(kind, RecordedSource::CurrentDevice(_)) {
                        let (col, _, before) = charges[k];
                        device.row(row.time, values[col], dt * (before + values[col]), row.mark);
                    }
                }
                for (col, twice, before) in &mut charges {
                    let current = values[*col];
                    *twice += dt * (*before + current);
                    *before = current;
                }
                last_time = row.time;
            }
            out.row(&values, row.mark)?;
            kept += u64::from(emitted);
        }
        Ok(kept)
    };
    let finalize_sources = |sim: &Simulator, charges: &[(usize, f64, f64)], devices: &[DeviceCharge], dst: &mut (bool, Vec<SourceCharge>)| {
        if recorded_sources.is_empty() {
            *dst = (false, Vec::new());
            return;
        }
        let charges: Vec<f64> = charges.iter().map(|c| 0.5 * c.1).collect();
        let mut branch_emitted = HashMap::new();
        for ((_, _, kind), charge) in recorded_sources.iter().zip(&charges) {
            if let RecordedSource::Branch(u) = kind {
                branch_emitted.insert(*u, *charge);
            }
        }
        let by_branch: HashMap<Unknown, SourceChargeSummary> = sim
            .source_charge_summaries(&branch_emitted)
            .into_iter()
            .map(|s| (s.unknown, s))
            .collect();
        let mut out_list = Vec::with_capacity(recorded_sources.len());
        let mut any_undrawn = false;
        for (k, ((_, name, kind), charge)) in recorded_sources.iter().zip(&charges).enumerate() {
            let (undrawn_steps, q_mismatch_c, undrawn_bound_c) = match kind {
                RecordedSource::Branch(u) => match by_branch.get(u) {
                    Some(s) => (s.undrawn_steps, s.q_mismatch_c.map(plain), s.undrawn_bound_c.map(plain)),
                    None => (0, None, None),
                },
                RecordedSource::CurrentDevice(dev) => {
                    let n_undrawn = if tracks_sources { sim.undrawn_recorded_steps() } else { 0 };
                    let s = {
                        let d = devices.get(k).copied().unwrap_or_default();
                        SourceChargeSummary::for_current_source(*dev, n_undrawn, d.varies, 0.5 * d.twice_known, *charge)
                    };
                    (s.undrawn_steps, s.q_mismatch_c.map(plain), s.undrawn_bound_c.map(plain))
                }
            };
            any_undrawn |= undrawn_steps > 0;
            out_list.push(SourceCharge {
                name: name.clone(),
                charge_c: plain(*charge),
                q_mismatch_c,
                undrawn_bound_c,
            });
        }
        *dst = (tracks_sources && any_undrawn, out_list);
    };
    sim.keep_rows_from(wanted.unknowns(), start);
    let columns = wanted.signals.len() as u64 + 1;
    // Points and time at the last looks, as far back as the next one goes, and the numbers since.
    let (mut points, mut looks, mut numbers) = (0, VecDeque::from([(0, sim.time())]), 0);
    // Points and rows in what is recorded: some points have more rows than one.
    let (mut recorded, mut rows) = (0, 0);
    while sim.time() < stop {
        // Land exactly on the first time to be recorded.
        let limit = if sim.time() < start { start } else { stop };
        if let Err(e) = sim.propose(limit) {
            // All that was found is handed out before the run ends.
            let r = record(sim, out, true);
            finalize_sources(sim, &charges, &devices, tran_sources);
            r?;
            return Err(match e {
                sumac_engine::Error::Cancelled => {
                    Error::new(ErrorKind::Cancelled, format!("cancelled at t = {:e} s of {stop:e} s", sim.time()))
                }
                e => e.into(),
            });
        }
        sim.commit(false);
        if let Err(e) = (|| -> Result<(), Error> {
            let written = record(sim, out, false)?;
            (recorded, rows) = (recorded + u64::from(sim.time() >= start), rows + written);
            numbers += written * columns;
            Ok(())
        })() {
            finalize_sources(sim, &charges, &devices, tran_sources);
            return Err(e);
        }
        progress(sim.time(), sim.stats().accepted);
        points += 1;
        if points - looks[looks.len() - 1].0 == WINDOW || numbers >= NUMBERS {
            if looks.len() == WINDOWS {
                let (before, since) = looks[0];
                let (last, covered) = (points - before, sim.time() - since);
                let each = columns as f64 * if recorded == 0 { 1.0 } else { rows as f64 / recorded as f64 };
                if runaway(covered, last, sim.time(), (start, stop, max_step), each) {
                    let r = record(sim, out, true);
                    finalize_sources(sim, &charges, &devices, tran_sources);
                    r?;
                    return Err(endless(sim, last, covered, (start, stop), each));
                }
                looks.pop_front();
            }
            looks.push_back((points, sim.time()));
            numbers = 0;
        }
    }
    let r = record(sim, out, true);
    finalize_sources(sim, &charges, &devices, tran_sources);
    r.map(|_| ())
}

/// The list of frequencies is made before the first is solved: one that does
/// not fit in memory would end the whole process.
fn check_frequency_count(scale: SweepScale, points: usize, start: f64, stop: f64) -> Result<(), Error> {
    const MOST: f64 = 1e7;
    // Differences of logarithms, so that the ratio cannot overflow.
    let count = match scale {
        SweepScale::Decade => points as f64 * (real::log10(stop) - real::log10(start)) + 1.0,
        SweepScale::Octave => points as f64 * (real::log2(stop) - real::log2(start)) + 1.0,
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

/// One loop of a DC analysis: what it moves, and its values.
enum Loop<'a> {
    Even(&'a Sweep),
    List(&'a SweepList),
}

impl Loop<'_> {
    fn target(&self) -> SweepTarget {
        match self {
            Loop::Even(s) => s.target,
            Loop::List(s) => s.target,
        }
    }
    fn count(&self) -> Result<usize, Error> {
        match self {
            Loop::Even(s) => sweep_points(s),
            Loop::List(s) if s.values.is_empty() => Err(Error::argument("DC sweep without anything to sweep")),
            Loop::List(s) => Ok(s.values.len()),
        }
    }
    fn at(&self, k: usize) -> f64 {
        match self {
            Loop::Even(s) => s.start + k as f64 * s.step,
            Loop::List(s) => s.values[k],
        }
    }
}

fn loops(analysis: &Analysis) -> Vec<Loop<'_>> {
    match analysis {
        Analysis::Dc { sweeps } => sweeps.iter().map(Loop::Even).collect(),
        Analysis::DcList { sweeps } => sweeps.iter().map(Loop::List).collect(),
        _ => Vec::new(),
    }
}

/// The independent variable of a DC sweep, named as ngspice names it.
fn sweep_signal(circuit: &Circuit, loops: &[Loop<'_>]) -> Result<Signal, Error> {
    let mut total = 1usize;
    for (k, l) in loops.iter().enumerate() {
        total = total
            .checked_mul(l.count()?)
            .filter(|&t| t <= 100_000_000)
            .ok_or_else(|| Error::argument("DC sweep has too many points"))?;
        // The inner value would be overwritten by the outer one, while the
        // results went on showing the inner one.
        if loops[..k].iter().any(|o| o.target() == l.target()) {
            let what = match l.target() {
                SweepTarget::Temperature => "the temperature",
                SweepTarget::Source(d) => circuit.devices.get(d as usize).map_or("a source", |d| &d.name),
            };
            return Err(Error::argument(format!("DC sweep: {what} is swept twice")));
        }
    }
    let first = loops.first().ok_or_else(|| Error::argument("DC sweep without anything to sweep"))?;
    match first.target() {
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
        Analysis::Dc { .. } | Analysis::DcList { .. } => "dc",
        Analysis::Ac { .. } => "ac",
        Analysis::Tran { .. } => "tran",
        Analysis::Noise { .. } => "noise",
        Analysis::Tf { .. } => "tf",
        Analysis::Sens { .. } => "sens",
        Analysis::Pz { .. } => "pz",
        _ => "unknown",
    }
}

/// What is known of the charge of a device whose current is recorded: see [`transient`].
#[derive(Clone, Copy, Default)]
struct DeviceCharge {
    /// The last solved point, with the current there.
    point: Option<(f64, f64)>,
    /// Twice the charge of the rows since then, if there are any.
    twice_within: Option<f64>,
    /// How much the current has varied over steps without such rows, as a charge.
    varies: f64,
    twice_known: f64,
}

impl DeviceCharge {
    /// A row with this `current`, after twice the charge `twice` since the row before.
    fn row(&mut self, time: f64, current: f64, twice: f64, mark: Mark) {
        if mark != Mark::Point {
            *self.twice_within.get_or_insert(0.0) += twice;
            return;
        }
        let within = self.twice_within.take();
        if let Some((t, before)) = self.point.replace((time, current)) {
            let dt = math::max(time - t, 0.0);
            if within.is_none() {
                self.varies += 0.5 * dt * (current - before).abs();
            }
            self.twice_known += within.map_or(dt * (before + current), |w| w + twice);
        }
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
        let look = |covered, stop: f64, max_step| runaway(covered, WINDOW, 0.5 * stop, (0.0, stop, max_step), 5.0);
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
        let wide = |start, stop: f64| runaway(2e-6, WINDOW, 0.5 * stop, (start, stop, 1.3e-4), 1000.0);
        assert!(!wide(0.0, 1.8e-3) && wide(0.0, 2.2e-3));
        // If only the last microsecond is recorded, it takes more than 400 million.
        assert!(!wide(7.9e-3, 7.901e-3) && wide(1.1e-2, 1.1001e-2));
        // One jump after another, each a millionth of the longest step long. Asked for were 5 million.
        assert!(look(2e5 * 1e-16, 5e-4, 1e-10));
        // An oscillator of 2.4 GHz, watched for 10 ms with a print step of 10 ns.
        assert!(!look(2.8e-6, 1e-2, 1e-8));
    }
}
