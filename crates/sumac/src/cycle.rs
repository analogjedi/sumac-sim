/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Streaming per-cycle summaries of a transient analysis.

use crate::outcome::{Extent, Step};
use crate::pass::plot_names;
use crate::{session, Cancel, Control, Design, Error, ErrorKind, Mark, Plot, PlotInfo, Run, Sink, Unit};
use sumac_circuit::{Analysis, Circuit, DeviceId, Kind, Wave};
use sumac_num::math;
use sumac_post::{engineering, short, CycleAccumulator, CycleEdge, CycleTrigger, CycleView, Row};

/// Upper bound on expected fixed-period cycles so a mistyped femtosecond period is refused up front.
const MAX_EXPECTED_CYCLES: f64 = 1e9;

/// How cycles of a single transient analysis are marked.
#[derive(Clone, Debug, PartialEq)]
pub enum CycleSpec {
    /// Fixed period `period` (multiplied by `periods >= 1`), starting at `origin`
    /// or at the first recorded time of the transient analysis when `None`.
    Period {
        origin: Option<f64>,
        period: f64,
        periods: u64,
    },
    /// Repeating independent source (`PULSE`, undamped `SIN`, or `PWL` with
    /// `repeat_from`), taking `periods >= 1` source periods per cycle.
    Source {
        source: String,
        origin: Option<f64>,
        periods: u64,
    },
    /// Threshold crossings of a recorded signal on solved rows (`Point`, `After`).
    Crossing {
        signal: String,
        level: f64,
        edge: CycleEdge,
        origin: Option<f64>,
        holdoff: f64,
        periods: u64,
        peak: Option<f64>,
    },
}

#[derive(Clone, Debug)]
enum PreparedTrigger {
    Period {
        label: String,
        origin: Option<f64>,
        period: f64,
        periods: u64,
        until: Option<f64>,
    },
    Crossing {
        signal: String,
        level: f64,
        edge: CycleEdge,
        origin: Option<f64>,
        holdoff: f64,
        periods: u64,
        peak: Option<f64>,
    },
}

#[derive(Clone, Copy, Debug)]
struct TranBounds {
    start: f64,
    stop: f64,
    vntol: f64,
    abstol: f64,
}

/// Find a device by its flat name or ngspice's `v.x1.v1` spelling.
fn find_device(circuit: &Circuit, raw: &str) -> Option<DeviceId> {
    let lower = raw.strip_prefix('@').unwrap_or(raw).to_ascii_lowercase();
    circuit.find_device(&lower).or_else(|| {
        let (letter, path) = lower.split_once('.')?;
        let leaf = path.rsplit('.').next()?;
        if letter.len() == 1 && leaf.starts_with(letter) {
            circuit.find_device(path)
        } else {
            None
        }
    })
}

/// Extracts `(onset, period, until)` from a repeating independent source on `circuit`.
fn source_period(circuit: &Circuit, raw_name: &str) -> Result<(f64, f64, Option<f64>), Error> {
    let shown = raw_name.strip_prefix('@').unwrap_or(raw_name);
    if shown.is_empty() {
        return Err(Error::argument("cycle source name is empty"));
    }
    let id = find_device(circuit, shown)
        .ok_or_else(|| Error::argument(format!("there is no source '{shown}' in the circuit")))?;
    let dev = &circuit.devices[id as usize];
    if !matches!(dev.kind, Kind::VSource | Kind::ISource) {
        return Err(Error::argument(format!("'{shown}' is not an independent voltage or current source")));
    }
    let wave = dev.source.as_ref().and_then(|s| s.wave.as_ref()).ok_or_else(|| {
        Error::argument(format!("source '{shown}' has no repeating transient waveform"))
    })?;
    match *wave {
        Wave::Pulse { delay, period, cycles, .. } => {
            if !delay.is_finite() || !period.is_finite() || period <= 0.0 || !cycles.is_finite() {
                return Err(Error::argument(format!("source '{shown}' does not have a finite repeating period")));
            }
            let onset = math::max(delay, 0.0);
            let until = if cycles > 0.0 {
                let end = onset + cycles * period;
                end.is_finite().then_some(end)
            } else {
                None
            };
            Ok((onset, period, until))
        }
        Wave::Sin { freq, delay, damping, .. } => {
            if damping != 0.0 {
                return Err(Error::argument(format!(
                    "source '{shown}' is damped ({damping}/s) and is not periodic"
                )));
            }
            if !delay.is_finite() || !freq.is_finite() || freq <= 0.0 {
                return Err(Error::argument(format!("source '{shown}' does not have a positive frequency")));
            }
            let period = 1.0 / freq;
            if !period.is_finite() || period <= 0.0 {
                return Err(Error::argument(format!("source '{shown}' frequency overflows a period")));
            }
            Ok((math::max(delay, 0.0), period, None))
        }
        Wave::Pwl { ref points, delay, repeat_from: Some(from) } => {
            let Some(&(end, _)) = points.last() else {
                return Err(Error::argument(format!("source '{shown}' has no waveform points")));
            };
            let period = end - from;
            if !delay.is_finite() || !from.is_finite() || !period.is_finite() || period <= 0.0 {
                return Err(Error::argument(format!("source '{shown}' does not have a positive repeat period")));
            }
            Ok((math::max(delay + from, 0.0), period, None))
        }
        _ => Err(Error::argument(format!(
            "source '{shown}' has no repeating period; only PULSE, undamped SIN and repeating PWL sources do"
        ))),
    }
}

fn tran_bounds(circuit: &Circuit) -> Option<TranBounds> {
    match circuit.analyses[..] {
        [Analysis::Tran { start, stop, .. }] => Some(TranBounds {
            start,
            stop,
            vntol: circuit.options.vntol,
            abstol: circuit.options.abstol,
        }),
        _ => None,
    }
}

fn check_cycle_budget(bounds: Option<TranBounds>, origin: Option<f64>, until: Option<f64>, span: f64, warnings: &[String]) -> Result<(), Error> {
    let Some(b) = bounds else {
        return Ok(());
    };
    if !(b.stop > b.start && b.stop.is_finite() && b.start.is_finite()) {
        return Ok(());
    }
    let eff_start = origin.map_or(b.start, |o| math::max(o, b.start));
    let eff_stop = until.map_or(b.stop, |u| math::min(u, b.stop));
    let window = if eff_stop > eff_start { eff_stop - eff_start } else { b.stop - b.start };
    let count = window / span;
    let shown_span = if span < 1e-18 {
        format!("{span:e} s")
    } else {
        engineering(span, "s")
    };
    if !count.is_finite() || count > MAX_EXPECTED_CYCLES * (1.0 + 1e-9) {
        return Err(Error::argument(format!(
            "cycle length {shown_span} asks for more than 1e9 cycles between {} and {}",
            engineering(b.start, "s"),
            engineering(b.stop, "s"),
        ))
        .after(warnings));
    }
    Ok(())
}

fn prepare_spec(design: &Design, spec: &CycleSpec) -> Result<(PreparedTrigger, TranBounds), Error> {
    let default_bounds = TranBounds { start: 0.0, stop: 0.0, vntol: 1e-6, abstol: 1e-12 };
    match spec {
        CycleSpec::Period { origin, period, periods } => {
            if let Some(o) = *origin {
                if !o.is_finite() || o < 0.0 {
                    return Err(Error::argument(format!("cycle origin {o} must be finite and not negative")));
                }
            }
            if !period.is_finite() || *period <= 0.0 {
                return Err(Error::argument(format!("cycle period {period} must be finite and positive")));
            }
            if *periods == 0 {
                return Err(Error::argument("periods per cycle must be at least 1"));
            }
            let span = *period * (*periods as f64);
            if !span.is_finite() || span <= 0.0 {
                return Err(Error::argument("cycle period overflows"));
            }
            let circuit_opt = design.circuit().ok();
            let bounds = circuit_opt.as_ref().and_then(tran_bounds);
            let warnings = circuit_opt.as_ref().map_or(&[][..], |c| &c.warnings[..]);
            check_cycle_budget(bounds, *origin, None, span, warnings)?;
            Ok((
                PreparedTrigger::Period {
                    label: format!("period {}", engineering(span, "s")),
                    origin: *origin,
                    period: *period,
                    periods: *periods,
                    until: None,
                },
                bounds.unwrap_or(default_bounds),
            ))
        }
        CycleSpec::Source { source, origin, periods } => {
            if let Some(o) = *origin {
                if !o.is_finite() || o < 0.0 {
                    return Err(Error::argument(format!("cycle origin {o} must be finite and not negative")));
                }
            }
            if *periods == 0 {
                return Err(Error::argument("periods per cycle must be at least 1"));
            }
            let circuit = design.circuit()?;
            if !matches!(circuit.analyses[..], [Analysis::Tran { .. }]) {
                return Err(Error::argument(
                    "cycle summaries require one transient analysis and nothing else",
                )
                .after(&circuit.warnings));
            }
            let bounds = tran_bounds(&circuit);
            let (onset, period, until) = source_period(&circuit, source).map_err(|e| e.after(&circuit.warnings))?;
            let span = period * (*periods as f64);
            if !span.is_finite() || span <= 0.0 {
                return Err(Error::argument("cycle period overflows").after(&circuit.warnings));
            }
            let resolved_origin = Some(origin.unwrap_or(onset));
            check_cycle_budget(bounds, resolved_origin, until, span, &circuit.warnings)?;
            let shown = source.strip_prefix('@').unwrap_or(source);
            Ok((
                PreparedTrigger::Period {
                    label: format!("source '{shown}' (period {})", engineering(span, "s")),
                    origin: resolved_origin,
                    period,
                    periods: *periods,
                    until,
                },
                bounds.unwrap_or(default_bounds),
            ))
        }
        CycleSpec::Crossing { signal, level, edge, origin, holdoff, periods, peak } => {
            if signal.is_empty() {
                return Err(Error::argument("trigger signal name is empty"));
            }
            if !level.is_finite() {
                return Err(Error::argument(format!("trigger level {level} must be finite")));
            }
            if let Some(o) = *origin {
                if !o.is_finite() || o < 0.0 {
                    return Err(Error::argument(format!("cycle origin {o} must be finite and not negative")));
                }
            }
            if !holdoff.is_finite() || *holdoff < 0.0 {
                return Err(Error::argument(format!("cycle holdoff {holdoff} must be finite and not negative")));
            }
            if *periods == 0 {
                return Err(Error::argument("crossings per cycle must be at least 1"));
            }
            if let Some(p) = *peak {
                if !p.is_finite() || p < 0.0 {
                    return Err(Error::argument(format!("trigger peak {p} must be finite and not negative")));
                }
            }
            let bounds = design.circuit().ok().and_then(|c| tran_bounds(&c)).unwrap_or(default_bounds);
            Ok((
                PreparedTrigger::Crossing {
                    signal: signal.clone(),
                    level: *level,
                    edge: *edge,
                    origin: *origin,
                    holdoff: *holdoff,
                    periods: *periods,
                    peak: *peak,
                },
                bounds,
            ))
        }
    }
}

/// A [`Sink`] that summarizes each cycle of one transient analysis in constant memory.
pub struct CycleSink<'a> {
    trigger: PreparedTrigger,
    bounds: TranBounds,
    requested: Vec<String>,
    allow_all_when_empty: bool,
    resolved_names: Vec<String>,
    max_rows: usize,
    total_rows: usize,
    first_time: Option<f64>,
    last_time: Option<f64>,
    cancel: Option<Cancel>,
    cancelled_at: Option<f64>,
    incomplete: bool,
    floor_info: Option<(&'static str, f64, &'static str)>,
    accumulator: Option<CycleAccumulator>,
    receive: &'a mut dyn FnMut(&[String], CycleView<'_>) -> bool,
}

impl<'a> CycleSink<'a> {
    /// Prepares a streaming cycle sink for `design`.
    ///
    /// When `allow_all_when_empty` is `true` and `signals` is empty, every recorded
    /// signal of the transient plot except `time` is summarized; otherwise an empty
    /// `signals` list is refused with [`ErrorKind::Argument`].
    pub fn new(
        design: &Design,
        spec: &CycleSpec,
        signals: &[&str],
        allow_all_when_empty: bool,
        max_rows: usize,
        receive: &'a mut dyn FnMut(&[String], CycleView<'_>) -> bool,
    ) -> Result<Self, Error> {
        if signals.is_empty() && !allow_all_when_empty {
            return Err(Error::argument("at least one signal must be asked for"));
        }
        let (trigger, bounds) = prepare_spec(design, spec)?;
        Ok(CycleSink {
            trigger,
            bounds,
            requested: signals.iter().map(|&s| s.to_string()).collect(),
            allow_all_when_empty,
            resolved_names: Vec::new(),
            max_rows: if max_rows == 0 { usize::MAX } else { max_rows },
            total_rows: 0,
            first_time: None,
            last_time: None,
            cancel: None,
            cancelled_at: None,
            incomplete: false,
            floor_info: None,
            accumulator: None,
            receive,
        })
    }

    /// Attaches `cancel` so multi-cycle steps check it before every cycle hand-over.
    pub fn with_cancel(mut self, cancel: Cancel) -> Self {
        self.cancel = Some(cancel);
        self
    }

    /// Canonical signal names in the order their [`sumac_post::CycleSignal`] entries appear.
    pub fn signal_names(&self) -> &[String] {
        &self.resolved_names
    }

    /// Last timestamp delivered to this sink, if any.
    pub fn last_time(&self) -> Option<f64> {
        self.last_time
    }

    /// End-of-run warnings reporting crossings left out by the noise floor or why no cycles were recorded.
    pub fn end_warnings(&self) -> Vec<String> {
        let Some(acc) = self.accumulator.as_ref() else {
            return Vec::new();
        };
        if self.incomplete || acc.is_stopped() {
            return Vec::new();
        }
        let first = self.first_time.unwrap_or(self.bounds.start);
        let high = self.last_time.unwrap_or(self.bounds.stop);
        let full_range = format!("between {} and {}", engineering(first, "s"), engineering(high, "s"));
        match &self.trigger {
            PreparedTrigger::Period { label, origin, until, .. } => {
                if acc.emitted_count() > 0 {
                    return Vec::new();
                }
                if let Some(o) = origin.filter(|&o| o >= high) {
                    return vec![format!(
                        "cycle origin {} for {label} is not before the end of the transient analysis ({full_range}); no cycles were recorded",
                        engineering(o, "s")
                    )];
                }
                let low = origin.map_or(first, |o| math::max(o, first));
                let range = format!("between {} and {}", engineering(low, "s"), engineering(high, "s"));
                if let Some(u) = until.filter(|&u| u <= low) {
                    return vec![format!(
                        "{label} ends at {}, before the searched window ({range}); no cycles were recorded",
                        engineering(u, "s")
                    )];
                }
                vec![format!("no cycle of {label} fell {range}; no cycles were recorded")]
            }
            PreparedTrigger::Crossing { signal, level, edge, origin, .. } => {
                if let Some(o) = origin.filter(|&o| o >= high) {
                    return if acc.emitted_count() == 0 {
                        vec![format!(
                            "cycle origin {} for '{signal}' is not before the end of the transient analysis ({full_range}); no cycles were recorded",
                            engineering(o, "s")
                        )]
                    } else {
                        Vec::new()
                    };
                }
                let low = origin.map_or(first, |o| math::max(o, first));
                let range = format!("between {} and {}", engineering(low, "s"), engineering(high, "s"));
                let dropped = acc.dropped_by_floor();
                if dropped > 0 {
                    let kind_word = match edge {
                        CycleEdge::Rise => "rising ",
                        CycleEdge::Fall => "falling ",
                        CycleEdge::Cross => "",
                    };
                    let noun = if dropped == 1 { "crossing" } else { "crossings" };
                    let was_were = if dropped == 1 { "was" } else { "were" };
                    let lvl = short(*level);
                    let tail = if acc.emitted_count() == 0 { "; no cycles were recorded" } else { "" };
                    let msg = if let Some((opt, val, unit)) = self.floor_info {
                        let shown_floor = engineering(val, unit);
                        format!(
                            "{dropped} {kind_word}{noun} of {signal} across {lvl} {range} {was_were} left out because the swing did not exceed {opt} = {shown_floor}; lower {opt} to count smaller swings{tail}"
                        )
                    } else {
                        format!(
                            "{dropped} {kind_word}{noun} of {signal} across {lvl} {range} {was_were} left out by the trigger floor{tail}"
                        )
                    };
                    return vec![msg];
                }
                if acc.emitted_count() > 0 {
                    return Vec::new();
                }
                if acc.counted_edges() > 0 {
                    let verb = match edge {
                        CycleEdge::Rise => format!("rose across {}", short(*level)),
                        CycleEdge::Fall => format!("fell across {}", short(*level)),
                        CycleEdge::Cross => format!("crossed {}", short(*level)),
                    };
                    return vec![format!(
                        "{signal} {verb} {range} only at the end of the window; no cycles were recorded"
                    )];
                }
                let verb = match edge {
                    CycleEdge::Rise => format!("rises across {}", short(*level)),
                    CycleEdge::Fall => format!("falls across {}", short(*level)),
                    CycleEdge::Cross => format!("crosses {}", short(*level)),
                };
                vec![format!("{signal} never {verb} {range}; no cycles were recorded")]
            }
        }
    }

    fn cancelled_error(&self, fallback_t: f64) -> Error {
        if let Some(at) = self.cancelled_at {
            return Error::new(
                ErrorKind::Cancelled,
                format!("cancelled at t = {:e} s of {:e} s", at, self.bounds.stop),
            );
        }
        if self.cancel.as_ref().is_some_and(Cancel::is_requested) {
            return Error::new(
                ErrorKind::Cancelled,
                format!("cancelled at t = {:e} s of {:e} s", fallback_t, self.bounds.stop),
            );
        }
        Error::new(ErrorKind::Cancelled, "stopped by the function that receives the cycles")
    }
}

fn post_row(mark: Mark) -> Row {
    match mark {
        Mark::Point => Row::Point,
        Mark::After => Row::After,
        Mark::Within => Row::Within,
    }
}

impl Sink for CycleSink<'_> {
    fn announce(&mut self, info: &PlotInfo) -> Result<(), Error> {
        if info.complex {
            return Err(Error::argument("cycle summaries apply to real transient waveforms only"));
        }
        let mut cols = Vec::new();
        self.resolved_names.clear();
        if self.requested.is_empty() && self.allow_all_when_empty {
            if info.signals.len() <= 1 {
                return Err(Error::argument("no signals besides time are recorded"));
            }
            for (k, sig) in info.signals.iter().enumerate().skip(1) {
                cols.push(k);
                self.resolved_names.push(sig.name.clone());
            }
        } else {
            for name in &self.requested {
                let k = info.find(name).ok_or_else(|| {
                    Error::argument(format!("there is no signal '{name}' among those that are recorded"))
                })?;
                if k == 0 {
                    return Err(Error::argument("time is the scale of every cycle, not a measured signal"));
                }
                if cols.contains(&k) {
                    return Err(Error::argument(format!("'{name}' is asked for twice")));
                }
                cols.push(k);
                self.resolved_names.push(info.signals[k].name.clone());
            }
        }

        self.floor_info = None;
        let trigger = match &self.trigger {
            PreparedTrigger::Period { origin, period, periods, until, .. } => CycleTrigger::Period {
                origin: *origin,
                period: *period,
                periods: *periods,
                until: *until,
            },
            PreparedTrigger::Crossing { signal, level, edge, origin, holdoff, periods, peak } => {
                let k = info.find(signal).ok_or_else(|| {
                    Error::argument(format!(
                        "there is no trigger signal '{signal}' among those that are recorded (name it in .save)"
                    ))
                })?;
                if k == 0 {
                    return Err(Error::argument("time cannot be a crossing trigger; use a fixed period"));
                }
                let floor = match info.signals[k].unit {
                    Unit::Volt => {
                        self.floor_info = Some(("vntol", self.bounds.vntol, "V"));
                        self.bounds.vntol
                    }
                    Unit::Ampere => {
                        self.floor_info = Some(("abstol", self.bounds.abstol, "A"));
                        self.bounds.abstol
                    }
                    _ => 0.0,
                };
                CycleTrigger::Crossing {
                    signal: k,
                    level: *level,
                    edge: *edge,
                    origin: *origin,
                    holdoff: *holdoff,
                    periods: *periods,
                    floor,
                    peak: *peak,
                }
            }
        };

        let acc = CycleAccumulator::new(info.signals.len(), &cols, trigger)
            .map_err(|p| Error::argument(p.message))?;
        self.accumulator = Some(acc);
        self.total_rows = 0;
        self.first_time = None;
        self.last_time = None;
        self.cancelled_at = None;
        self.incomplete = false;
        Ok(())
    }

    fn begin(&mut self, _info: &PlotInfo) -> Result<(), Error> {
        Ok(())
    }

    fn point(&mut self, row: &[f64]) -> Result<(), Error> {
        self.row(row, Mark::Point)
    }

    fn row(&mut self, row: &[f64], mark: Mark) -> Result<(), Error> {
        if self.total_rows == self.max_rows {
            return Err(Error::new(
                ErrorKind::Solve,
                format!(
                    "the limit of {} rows is reached and the analysis goes on: the next one is at t = {:e} s",
                    self.total_rows, row[0]
                ),
            ));
        }
        self.total_rows += 1;
        if self.first_time.is_none() {
            self.first_time = Some(row[0]);
        }
        self.last_time = Some(row[0]);
        let acc = self.accumulator.as_mut().expect("row before announce");
        let names = &self.resolved_names;
        let receive = &mut self.receive;
        let cancel = &self.cancel;
        let cancelled_at = &mut self.cancelled_at;
        let keep_going = acc
            .push(row[0], row, post_row(mark), &mut |view| {
                if cancel.as_ref().is_some_and(Cancel::is_requested) {
                    *cancelled_at = Some(view.end);
                    return false;
                }
                let ok = receive(names, view);
                if !ok && cancel.as_ref().is_some_and(Cancel::is_requested) {
                    *cancelled_at = Some(view.end);
                }
                ok
            })
            .map_err(|p| Error::new(ErrorKind::Solve, p.message))?;
        if !keep_going {
            return Err(self.cancelled_error(row[0]));
        }
        Ok(())
    }

    fn points_only(&self) -> bool {
        false
    }

    fn incomplete(&mut self, _why: &Error) {
        self.incomplete = true;
    }

    fn end(&mut self) -> Result<(), Error> {
        let Some(acc) = self.accumulator.as_mut() else {
            return Ok(());
        };
        if acc.is_stopped() {
            return Ok(());
        }
        let names = &self.resolved_names;
        let receive = &mut self.receive;
        let cancel = &self.cancel;
        let cancelled_at = &mut self.cancelled_at;
        let keep_going = acc
            .finish_with(!self.incomplete, &mut |view| {
                if cancel.as_ref().is_some_and(Cancel::is_requested) {
                    *cancelled_at = Some(view.end);
                    return false;
                }
                let ok = receive(names, view);
                if !ok && cancel.as_ref().is_some_and(Cancel::is_requested) {
                    *cancelled_at = Some(view.end);
                }
                ok
            })
            .map_err(|p| Error::new(ErrorKind::Solve, p.message))?;
        if !keep_going {
            return Err(self.cancelled_error(self.last_time.unwrap_or(self.bounds.stop)));
        }
        Ok(())
    }
}

fn after_cards_warning(circuit: &Circuit) -> Option<String> {
    let mut words: Vec<&str> = Vec::new();
    for card in &circuit.after {
        if !words.contains(&card.word.as_str()) {
            words.push(card.word.as_str());
        }
    }
    if words.is_empty() {
        return None;
    }
    let verb = if words.len() == 1 { "is" } else { "are" };
    Some(format!(
        "--cycle-summary keeps no waveform: {} {verb} not worked out",
        words.join(", ")
    ))
}

impl Design {
    /// Run the single transient analysis of this design and stream per-cycle
    /// summaries to `receive` without retaining the waveform.
    pub fn run_cycles(
        &self,
        spec: &CycleSpec,
        signals: &[&str],
        control: &mut Control<'_>,
        receive: &mut dyn FnMut(CycleView<'_>) -> bool,
    ) -> Result<Run, Error> {
        let mut forward = |_: &[String], view: CycleView<'_>| receive(view);
        let mut sink = CycleSink::new(self, spec, signals, false, 0, &mut forward)?
            .with_cancel(control.cancel().clone());
        let mut run = self.run_transient_into(&mut sink, control)?;
        if run.error().is_none() && run.cancelled().is_none() {
            run.warnings.extend(sink.end_warnings());
        }
        Ok(run)
    }

    /// Stream per-cycle summaries of a single transient run (optionally teeing
    /// rows to `also`, such as a [`crate::raw::RawWriter`]) and return a waveform-free
    /// [`Step`] summary for command-line reporting.
    pub fn run_cycles_step(
        &self,
        spec: &CycleSpec,
        signals: &[&str],
        allow_all_when_empty: bool,
        also: Option<&mut dyn Sink>,
        control: &mut Control<'_>,
        receive: &mut dyn FnMut(&[String], CycleView<'_>) -> bool,
    ) -> Result<Step, Error> {
        if session::wanted(self) {
            return Err(Error::argument("cycle summaries do not run a '.control' block"));
        }
        if self.step_count()? != 1 {
            return Err(Error::argument("cycle summaries run one transient analysis, not a sweep"));
        }
        let after_warn = self.circuit().ok().and_then(|c| after_cards_warning(&c));
        let cycle_sink = CycleSink::new(self, spec, signals, allow_all_when_empty, 0, receive)?
            .with_cancel(control.cancel().clone());
        struct Tee<'s, 'c> {
            cycles: CycleSink<'c>,
            also: Option<&'s mut dyn Sink>,
            plots: Vec<Plot>,
            extents: Vec<Extent>,
        }
        impl Sink for Tee<'_, '_> {
            fn announce(&mut self, info: &PlotInfo) -> Result<(), Error> {
                self.cycles.announce(info)?;
                self.also.as_mut().map_or(Ok(()), |s| s.announce(info))
            }
            fn begin(&mut self, info: &PlotInfo) -> Result<(), Error> {
                self.plots.push(Plot::new(info.clone()));
                self.extents.push(Extent::default());
                self.cycles.begin(info)?;
                self.also.as_mut().map_or(Ok(()), |s| s.begin(info))
            }
            fn point(&mut self, row: &[f64]) -> Result<(), Error> {
                self.row(row, Mark::Point)
            }
            fn row(&mut self, row: &[f64], mark: Mark) -> Result<(), Error> {
                self.cycles.row(row, mark)?;
                if let Some(also) = &mut self.also {
                    if !also.points_only() || mark == Mark::Point {
                        if let Some(e) = self.extents.last_mut() {
                            e.add(row);
                        }
                        return also.row(row, mark);
                    }
                    return Ok(());
                }
                if let Some(e) = self.extents.last_mut() {
                    e.add(row);
                }
                Ok(())
            }
            fn points_only(&self) -> bool {
                false
            }
            fn incomplete(&mut self, why: &Error) {
                self.cycles.incomplete(why);
                if let Some(s) = &mut self.also {
                    s.incomplete(why);
                }
            }
            fn end(&mut self) -> Result<(), Error> {
                let first = self.cycles.end();
                let second = self.also.as_mut().map_or(Ok(()), |s| s.end());
                first.and(second)
            }
        }
        let mut tee = Tee { cycles: cycle_sink, also, plots: Vec::new(), extents: Vec::new() };
        let mut run = self.run_transient_into(&mut tee, control)?;
        run.warnings.retain(|existing| !existing.ends_with("is not worked out by run(), only by simulate()"));
        if tee.extents.is_empty() {
            if let Some(e) = run.error().filter(|e| e.kind == ErrorKind::Argument) {
                return Err(e.clone().after(&run.warnings));
            }
        }
        if let Some(w) = after_warn {
            run.warnings.push(w);
        }
        if run.error().is_none() && run.cancelled().is_none() {
            run.warnings.extend(tee.cycles.end_warnings());
        }
        run.plots = tee.plots;
        Ok(Step {
            names: plot_names(&run),
            error: run.cancelled().or(run.error()).cloned(),
            extents: tee.extents,
            run: Some(run),
            ..Step::default()
        })
    }
}
