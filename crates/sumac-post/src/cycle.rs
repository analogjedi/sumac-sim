/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Per-cycle summaries of a transient waveform in constant memory.
//!
//! [`CycleAccumulator`] consumes marked rows in time order, buffering only the
//! `Row::Within` turns of the single solved step under way, and emits one
//! [`CycleView`] as soon as each cycle's end is passed. On every window
//! `[start, end]`, `integ`, `avg` and `rms` integrate the straight lines through
//! all rows (`Point`, `After`, `Within`), whereas `min`, `min_at`, `max`,
//! `max_at`, `pp`, `first` and `last` read the solved rows (`Point`, `After`)
//! alone, matching `.meas` (`measure.rs`).

use crate::curve::ROUNDING;
use crate::format::short;
use crate::types::{Problem, Row};
use sumac_num::math;

/// Two values within this relative margin of the reference count as the same
/// extremum, so rounding noise does not shift `min_at` or `max_at` to a later place.
const SAME: f64 = 1e-12;

fn more(a: f64, b: f64) -> bool {
    a - b > SAME * b.abs()
}

/// Canonical float without `-0.0` or non-canonical NaN payloads.
fn clean(v: f64) -> f64 {
    if v.is_nan() { math::NAN } else { v + 0.0 }
}

/// Exact straight-line interpolation matching `Curve::at` (`curve.rs`), without FMA.
fn interp(t0: f64, y0: f64, t1: f64, y1: f64, t: f64) -> f64 {
    if t <= t0 || t1 <= t0 {
        return y0;
    }
    if t >= t1 {
        return y1;
    }
    let denom = t1 - t0;
    let part = if denom.is_finite() { (t - t0) / denom } else { (0.5 * t - 0.5 * t0) / (0.5 * t1 - 0.5 * t0) };
    y0 + (y1 - y0) * part
}

/// Adds one straight-line segment `(t0, y0) -> (t1, y1)` to `area` and `square`.
/// Zero-width segments (`t1 == t0`) add nothing and divide by nothing.
fn add_segment(area: &mut f64, square: &mut f64, t0: f64, y0: f64, t1: f64, y1: f64) {
    if t1 == t0 {
        return;
    }
    let dt = t1 - t0;
    *area += dt * (y0 + y1) * 0.5;
    *square += dt * (y0 * y0 + y0 * y1 + y1 * y1) / 3.0;
}

/// Which threshold crossings mark a cycle boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CycleEdge {
    Cross,
    Rise,
    Fall,
}

impl CycleEdge {
    fn accepts(self, rising: bool) -> bool {
        match self {
            CycleEdge::Cross => true,
            CycleEdge::Rise => rising,
            CycleEdge::Fall => !rising,
        }
    }
}

/// What marks the boundaries between successive cycles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CycleTrigger {
    /// Fixed period `period * periods`, aligned to `origin` (or to the first
    /// solved row when `origin` is `None`), optionally ending at `until`.
    Period {
        origin: Option<f64>,
        period: f64,
        periods: u64,
        until: Option<f64>,
    },
    /// Threshold crossings of column `signal` through `level` on solved rows.
    Crossing {
        signal: usize,
        level: f64,
        edge: CycleEdge,
        origin: Option<f64>,
        holdoff: f64,
        periods: u64,
        /// Minimum excursion (`|y - level| > floor`, e.g. `vntol` or `abstol`)
        /// required before a crossing counts, suppressing quiet-start noise.
        floor: f64,
        /// Optional full-window `max |y|` of the trigger signal for batch `.meas`
        /// rounding-band parity on waveforms whose amplitude grows much later.
        peak: Option<f64>,
    },
}

/// The ten measurements of one signal over one cycle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CycleSignal {
    /// Integral over `[start, end]` along all rows (`Point`, `After`, `Within`).
    pub integ: f64,
    /// Mean `integ / (end - start)` along all rows.
    pub avg: f64,
    /// Root-mean-square along the straight lines through all rows.
    pub rms: f64,
    /// Minimum along solved rows (`Point`, `After`).
    pub min: f64,
    /// Earliest time in `[start, end]` where `min` is reached on solved rows.
    pub min_at: f64,
    /// Maximum along solved rows (`Point`, `After`).
    pub max: f64,
    /// Earliest time in `[start, end]` where `max` is reached on solved rows.
    pub max_at: f64,
    /// Peak-to-peak `max - min` on solved rows.
    pub pp: f64,
    /// Solved value at `start` (`find ... at=start`).
    pub first: f64,
    /// Solved value at `end` (`find ... at=end`).
    pub last: f64,
}

impl CycleSignal {
    /// The ten values in the order of `SUMAC_CYCLE_*` in `sumac.h`.
    pub fn as_array(&self) -> [f64; 10] {
        [
            self.integ,
            self.avg,
            self.rms,
            self.min,
            self.min_at,
            self.max,
            self.max_at,
            self.pp,
            self.first,
            self.last,
        ]
    }
}

/// Borrowed view of one completed or trailing partial cycle handed to a callback.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CycleView<'a> {
    pub index: u64,
    pub start: f64,
    pub end: f64,
    /// Solved rows (`Point` and `After`) falling in `(start, end]`.
    pub points: u64,
    /// `true` for a full cycle ending on its boundary; `false` for an open cycle
    /// flushed when the run ends before the next boundary.
    pub complete: bool,
    pub signals: &'a [CycleSignal],
}

impl CycleView<'_> {
    pub fn to_owned(&self) -> CycleSummary {
        CycleSummary {
            index: self.index,
            start: self.start,
            end: self.end,
            points: self.points,
            complete: self.complete,
            signals: self.signals.to_vec(),
        }
    }
}

/// Owned summary of one cycle.
#[derive(Clone, Debug, PartialEq)]
pub struct CycleSummary {
    pub index: u64,
    pub start: f64,
    pub end: f64,
    pub points: u64,
    pub complete: bool,
    pub signals: Vec<CycleSignal>,
}

#[derive(Clone, Copy, Debug)]
struct SignalAcc {
    area: f64,
    square: f64,
    least: Option<(f64, f64)>,
    most: Option<(f64, f64)>,
    first: f64,
    last: f64,
}

impl SignalAcc {
    fn seeded(t: f64, y_solved: f64) -> Self {
        let t = clean(t);
        let y = clean(y_solved);
        SignalAcc {
            area: -0.0,
            square: -0.0,
            least: Some((t, y)),
            most: Some((t, y)),
            first: y,
            last: y,
        }
    }

    fn observe_segment(&mut self, t0: f64, y0: f64, t1: f64, y1: f64) {
        add_segment(&mut self.area, &mut self.square, t0, y0, t1, y1);
    }

    fn observe_solved(&mut self, t: f64, y_solved: f64) {
        let t = clean(t);
        let y = clean(y_solved);
        if self.least.is_none_or(|(_, old)| more(old, y)) {
            self.least = Some((t, y));
        }
        if self.most.is_none_or(|(_, old)| more(y, old)) {
            self.most = Some((t, y));
        }
        self.last = y;
    }

    fn finish(&self, duration: f64) -> Result<CycleSignal, Problem> {
        let (Some(least), Some(most)) = (self.least, self.most) else {
            return Err(Problem::new("the cycle has no solved rows"));
        };
        let integ = clean(self.area * 1.0 + 0.0);
        let avg = clean(self.area / duration);
        let mean_sq = self.square / duration;
        let rms = clean(if mean_sq < 0.0 { 0.0 } else { mean_sq.sqrt() });
        let pp = clean(most.1 - least.1);
        let out = CycleSignal {
            integ,
            avg,
            rms,
            min: clean(least.1),
            min_at: clean(least.0),
            max: clean(most.1),
            max_at: clean(most.0),
            pp,
            first: clean(self.first),
            last: clean(self.last),
        };
        let all_finite = out.integ.is_finite()
            && out.avg.is_finite()
            && out.rms.is_finite()
            && out.min.is_finite()
            && out.max.is_finite()
            && out.pp.is_finite()
            && out.first.is_finite()
            && out.last.is_finite();
        if !all_finite {
            return Err(Problem::new("a cycle measurement overflowed"));
        }
        Ok(out)
    }
}

#[derive(Clone, Copy, Debug)]
struct PendingTouch {
    at: f64,
    rising: bool,
    accepted_edge_time: Option<f64>,
    next_edge_in_cycle: u64,
    is_boundary: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum CrossingStep {
    None,
    Boundary { at: f64, cancel_staged: bool },
    StageAtLeft,
    ConfirmStaged,
    CancelStaged,
}

struct StagedCycle {
    closed: Option<(f64, f64, u64, Vec<CycleSignal>)>,
    open_start: f64,
    open_points: u64,
    open_acc: Vec<SignalAcc>,
}

fn passes_holdoff(last_edge_time: Option<f64>, holdoff: f64, at: f64) -> bool {
    last_edge_time.is_none_or(|prev| at > prev && at >= prev + holdoff)
}

enum TriggerMode {
    Period {
        origin: Option<f64>,
        resolved_origin: f64,
        span: f64,
        until: Option<f64>,
        until_done: bool,
        next_k: u64,
    },
    Crossing {
        signal: usize,
        level: f64,
        edge: CycleEdge,
        origin: Option<f64>,
        resolved_origin: f64,
        holdoff: f64,
        periods: u64,
        floor: f64,
        fixed_peak: Option<f64>,
        running_peak: f64,
        started: bool,
        prev_d: f64,
        came_from: Option<bool>,
        far_side: Option<bool>,
        at_level_from: Option<bool>,
        pending_touch: Option<PendingTouch>,
        last_edge_time: Option<f64>,
        edge_in_cycle: u64,
        counted_edges: u64,
        dropped_by_floor: u64,
        last_raw_drop: Option<f64>,
    },
}

impl TriggerMode {
    fn init_first_solved(&mut self, t_first: f64) -> Result<(), Problem> {
        match self {
            TriggerMode::Period { origin, resolved_origin, span, until, until_done, next_k } => {
                let o = clean(origin.unwrap_or(t_first));
                *resolved_origin = o;
                if until.is_some_and(|u| u <= t_first || u <= o) {
                    *until_done = true;
                    *next_k = 0;
                    return Ok(());
                }
                if o >= t_first {
                    *next_k = 0;
                } else {
                    let approx = math::max(((t_first - o) / *span).floor(), 0.0);
                    if approx >= (u64::MAX as f64) {
                        return Err(Problem::new("the cycle count overflows"));
                    }
                    let mut k = approx as u64;
                    while o + (k as f64) * *span < t_first {
                        let before = o + (k as f64) * *span;
                        k = k.checked_add(1).ok_or_else(|| Problem::new("the cycle count overflows"))?;
                        let after = o + (k as f64) * *span;
                        if after <= before {
                            return Err(Problem::new("the cycle period is shorter than rounding of the time"));
                        }
                    }
                    *next_k = k;
                }
                let b0 = o + (*next_k as f64) * *span;
                let b1 = o + ((*next_k).saturating_add(1) as f64) * *span;
                if *next_k == u64::MAX || b1 <= b0 {
                    return Err(Problem::new("the cycle period is shorter than rounding of the time"));
                }
                Ok(())
            }
            TriggerMode::Crossing { origin, resolved_origin, .. } => {
                *resolved_origin = clean(origin.map_or(t_first, |o| math::max(o, t_first)));
                Ok(())
            }
        }
    }

    fn period_boundary(resolved_origin: f64, span: f64, k: u64) -> f64 {
        clean(resolved_origin + (k as f64) * span)
    }

    fn cancel_unconfirmed_touch(&mut self) {
        if let TriggerMode::Crossing { pending_touch, dropped_by_floor, last_raw_drop, .. } = self {
            if let Some(touch) = pending_touch.take() {
                if touch.accepted_edge_time.is_some() && last_raw_drop.is_none_or(|t| touch.at > t) {
                    *dropped_by_floor += 1;
                    *last_raw_drop = Some(touch.at);
                }
            }
        }
    }

    /// Evaluates one solved interval `(t0, trig0) -> (t1, trig1)` in crossing mode.
    /// Any returned `Boundary { at, .. }` lies in `[t0, t1]`; sub-floor departures from
    /// an exact touch stage a shadow accumulator at `t0` rather than returning a past time.
    fn step_crossing(&mut self, t0: f64, trig0: f64, t1: f64, trig1: f64) -> Result<CrossingStep, Problem> {
        let TriggerMode::Crossing {
            level,
            edge,
            resolved_origin,
            holdoff,
            periods,
            floor,
            fixed_peak,
            running_peak,
            started,
            prev_d,
            came_from,
            far_side,
            at_level_from,
            pending_touch,
            last_edge_time,
            edge_in_cycle,
            counted_edges,
            dropped_by_floor,
            last_raw_drop,
            ..
        } = self
        else {
            return Ok(CrossingStep::None);
        };

        if t1 < *resolved_origin {
            return Ok(CrossingStep::None);
        }

        let (s0, d0, s1, d1) = if !*started {
            if t1 == *resolved_origin {
                // Wait until a row strictly after `resolved_origin` arrives so all
                // equal-timestamp rows at `resolved_origin` collapse to the last one,
                // matching `Curve::between(resolved_origin, ...)`.
                return Ok(CrossingStep::None);
            }
            if t0 < *resolved_origin {
                // Interval straddles `resolved_origin`: clip left end and include `Curve::doubt`.
                let y_orig = interp(t0, trig0, t1, trig1, *resolved_origin);
                let mut d_a = y_orig - *level;
                let mut d_b = trig1 - *level;
                if !d_a.is_finite() || !d_b.is_finite() {
                    return Err(Problem::new("the trigger distance overflowed"));
                }
                let cut = ROUNDING * (trig1 - trig0).abs() * resolved_origin.abs() / (t1 - t0);
                *running_peak = running_peak.max(y_orig.abs()).max(trig1.abs());
                let peak = fixed_peak.unwrap_or(*running_peak);
                let everywhere = ROUNDING * (peak + level.abs());
                if d_a.abs() <= everywhere + cut {
                    d_a = 0.0;
                }
                if d_b.abs() <= everywhere {
                    d_b = 0.0;
                }
                *started = true;
                *came_from = None;
                *far_side = None;
                *at_level_from = None;
                *pending_touch = None;
                (*resolved_origin, d_a, t1, d_b)
            } else {
                // `t0 >= *resolved_origin` and `t1 > *resolved_origin`.
                let mut d_a = trig0 - *level;
                let mut d_b = trig1 - *level;
                if !d_a.is_finite() || !d_b.is_finite() {
                    return Err(Problem::new("the trigger distance overflowed"));
                }
                *running_peak = running_peak.max(trig0.abs()).max(trig1.abs());
                let peak = fixed_peak.unwrap_or(*running_peak);
                let everywhere = ROUNDING * (peak + level.abs());
                if d_a.abs() <= everywhere {
                    d_a = 0.0;
                }
                if d_b.abs() <= everywhere {
                    d_b = 0.0;
                }
                *started = true;
                *came_from = None;
                *far_side = None;
                *at_level_from = None;
                *pending_touch = None;
                (t0, d_a, t1, d_b)
            }
        } else {
            let d_a = *prev_d;
            let mut d_b = trig1 - *level;
            if !d_b.is_finite() {
                return Err(Problem::new("the trigger distance overflowed"));
            }
            *running_peak = running_peak.max(trig1.abs());
            let peak = fixed_peak.unwrap_or(*running_peak);
            let everywhere = ROUNDING * (peak + level.abs());
            if d_b.abs() <= everywhere {
                d_b = 0.0;
            }
            (t0, d_a, t1, d_b)
        };

        let mut cancel_staged = false;
        if d0.abs() > *floor {
            if let Some(touch) = pending_touch.take() {
                cancel_staged |= touch.is_boundary;
            }
            *far_side = Some(d0 > 0.0);
            *at_level_from = None;
        }
        if d0 != 0.0 {
            *came_from = Some(d0 > 0.0);
        }
        #[derive(Clone, Copy)]
        enum RawKind {
            Straddle,
            ReachZero,
            LeaveZero,
        }
        let raw_hit = if d0 * d1.signum() < 0.0 && d1 != 0.0 {
            let denom = d0 - d1;
            let part = if denom.is_finite() { d0 / denom } else { (0.5 * d0) / (0.5 * d0 - 0.5 * d1) };
            let span = s1 - s0;
            let raw = if span.is_finite() { s0 + span * part } else { s0 * (1.0 - part) + s1 * part };
            if !raw.is_finite() {
                return Err(Problem::new("the trigger crossing time overflowed"));
            }
            Some((clean(raw.clamp(s0, s1)), d1 > 0.0, RawKind::Straddle))
        } else if d0 != 0.0 && d1 == 0.0 {
            Some((clean(s1), d0 < 0.0, RawKind::ReachZero))
        } else if d0 == 0.0 && d1 != 0.0 && *came_from == Some(d1 > 0.0) {
            Some((clean(s0), d1 > 0.0, RawKind::LeaveZero))
        } else {
            None
        };
        *prev_d = d1;

        let hit = match raw_hit {
            Some((at, rising, RawKind::Straddle)) => {
                if let Some(touch) = pending_touch.take() {
                    if touch.accepted_edge_time.is_some() && last_raw_drop.is_none_or(|t| touch.at > t) {
                        *dropped_by_floor += 1;
                        *last_raw_drop = Some(touch.at);
                    }
                    cancel_staged |= touch.is_boundary;
                }
                if *far_side == Some(!rising) {
                    *far_side = if d1.abs() > *floor { Some(rising) } else { None };
                    *at_level_from = None;
                    Some((at, rising))
                } else {
                    if d1.abs() > *floor {
                        *far_side = Some(d1 > 0.0);
                        *at_level_from = None;
                    }
                    if edge.accepts(rising) && passes_holdoff(*last_edge_time, *holdoff, at) && last_raw_drop.is_none_or(|t| at > t) {
                        *dropped_by_floor += 1;
                        *last_raw_drop = Some(at);
                    }
                    None
                }
            }
            Some((at, rising, RawKind::ReachZero)) => {
                if let Some(touch) = pending_touch.take() {
                    if touch.accepted_edge_time.is_some() && last_raw_drop.is_none_or(|t| touch.at > t) {
                        *dropped_by_floor += 1;
                        *last_raw_drop = Some(touch.at);
                    }
                    cancel_staged |= touch.is_boundary;
                }
                if *far_side == Some(!rising) {
                    *far_side = None;
                    *at_level_from = Some(!rising);
                    Some((at, rising))
                } else {
                    if edge.accepts(rising) && passes_holdoff(*last_edge_time, *holdoff, at) && last_raw_drop.is_none_or(|t| at > t) {
                        *dropped_by_floor += 1;
                        *last_raw_drop = Some(at);
                    }
                    None
                }
            }
            Some((at, rising, RawKind::LeaveZero)) => {
                if let Some(touch) = pending_touch.take() {
                    if touch.accepted_edge_time.is_some() && last_raw_drop.is_none_or(|t| touch.at > t) {
                        *dropped_by_floor += 1;
                        *last_raw_drop = Some(touch.at);
                    }
                    cancel_staged |= touch.is_boundary;
                }
                if *at_level_from == Some(rising) {
                    if d1.abs() > *floor {
                        *at_level_from = None;
                        *far_side = Some(rising);
                        Some((at, rising))
                    } else {
                        let would_accept = edge.accepts(rising) && passes_holdoff(*last_edge_time, *holdoff, at);
                        let (accepted_edge_time, next_edge_in_cycle, is_boundary) = if would_accept {
                            match *last_edge_time {
                                None => (Some(at), 0, true),
                                Some(_) => {
                                    let next_e = *edge_in_cycle + 1;
                                    if next_e == *periods {
                                        (Some(at), 0, true)
                                    } else {
                                        (Some(at), next_e, false)
                                    }
                                }
                            }
                        } else {
                            (None, *edge_in_cycle, false)
                        };
                        *pending_touch = Some(PendingTouch {
                            at,
                            rising,
                            accepted_edge_time,
                            next_edge_in_cycle,
                            is_boundary,
                        });
                        return Ok(if is_boundary {
                            CrossingStep::StageAtLeft
                        } else if cancel_staged {
                            CrossingStep::CancelStaged
                        } else {
                            CrossingStep::None
                        });
                    }
                } else {
                    if d1.abs() > *floor {
                        *at_level_from = None;
                        *far_side = Some(d1 > 0.0);
                    }
                    if edge.accepts(rising) && passes_holdoff(*last_edge_time, *holdoff, at) && last_raw_drop.is_none_or(|t| at > t) {
                        *dropped_by_floor += 1;
                        *last_raw_drop = Some(at);
                    }
                    None
                }
            }
            None => {
                if let Some(touch) = *pending_touch {
                    if d1 == 0.0 || (d1 > 0.0) != touch.rising {
                        *pending_touch = None;
                        if touch.accepted_edge_time.is_some() && last_raw_drop.is_none_or(|t| touch.at > t) {
                            *dropped_by_floor += 1;
                            *last_raw_drop = Some(touch.at);
                        }
                        cancel_staged |= touch.is_boundary;
                        None
                    } else if d1.abs() > *floor {
                        *pending_touch = None;
                        *at_level_from = None;
                        *far_side = Some(touch.rising);
                        if let Some(accepted_at) = touch.accepted_edge_time {
                            *counted_edges += 1;
                            *last_edge_time = Some(accepted_at);
                            *edge_in_cycle = touch.next_edge_in_cycle;
                        }
                        return Ok(if touch.is_boundary {
                            CrossingStep::ConfirmStaged
                        } else {
                            CrossingStep::None
                        });
                    } else {
                        None
                    }
                } else {
                    if d1 != 0.0 && d1.abs() > *floor {
                        *at_level_from = None;
                        *far_side = Some(d1 > 0.0);
                    }
                    None
                }
            }
        };

        let Some((at, rising)) = hit else {
            return Ok(if cancel_staged { CrossingStep::CancelStaged } else { CrossingStep::None });
        };
        if !edge.accepts(rising) || !passes_holdoff(*last_edge_time, *holdoff, at) {
            return Ok(if cancel_staged { CrossingStep::CancelStaged } else { CrossingStep::None });
        }
        *counted_edges += 1;
        match *last_edge_time {
            None => {
                *last_edge_time = Some(at);
                *edge_in_cycle = 0;
                Ok(CrossingStep::Boundary { at, cancel_staged })
            }
            Some(_) => {
                *last_edge_time = Some(at);
                *edge_in_cycle += 1;
                if *edge_in_cycle == *periods {
                    *edge_in_cycle = 0;
                    Ok(CrossingStep::Boundary { at, cancel_staged })
                } else {
                    Ok(if cancel_staged { CrossingStep::CancelStaged } else { CrossingStep::None })
                }
            }
        }
    }
}

/// Streaming O(1)-memory per-cycle waveform summarizer.
pub struct CycleAccumulator {
    columns: usize,
    signals: Vec<usize>,
    mode: TriggerMode,
    last_row_time: Option<f64>,
    has_left: bool,
    left_time: f64,
    left_trig: f64,
    left_vals: Vec<f64>,
    right_vals: Vec<f64>,
    /// Intervening `Row::Within` timestamps in the current solved step.
    pending_times: Vec<f64>,
    /// Flattened `pending_times.len() * signals.len()` values for `Row::Within`.
    pending_vals: Vec<f64>,
    /// Reusable scratch vectors of length `signals.len()`.
    cur_all_vals: Vec<f64>,
    interp_all: Vec<f64>,
    interp_solved: Vec<f64>,
    emitted: Vec<CycleSignal>,
    /// Open cycle currently accumulating, if a first boundary has been reached.
    open_start: Option<f64>,
    open_points: u64,
    open_acc: Vec<SignalAcc>,
    /// Pending boundary kind at `left_time`: `Some((complete, open_new))` waiting
    /// until all equal-timestamp rows at `left_time` arrive.
    pending_boundary: Option<(bool, bool)>,
    /// Pending sub-floor exact-touch boundary at `left_time`, waiting until time advances.
    pending_stage: bool,
    /// Shadow cycle seeded at an exact touch until the signal moves past `floor` or returns.
    staged: Option<StagedCycle>,
    next_index: u64,
    stopped: bool,
}

impl CycleAccumulator {
    /// Creates a new streaming cycle accumulator for rows of width `columns`.
    pub fn new(columns: usize, signals: &[usize], trigger: CycleTrigger) -> Result<Self, Problem> {
        if columns == 0 {
            return Err(Problem::new("a row must have at least one column"));
        }
        if signals.is_empty() {
            return Err(Problem::new("at least one signal must be measured"));
        }
        for (i, &col) in signals.iter().enumerate() {
            if col >= columns {
                return Err(Problem::new(format!("signal column {col} is out of range for {columns} columns")));
            }
            if signals[..i].contains(&col) {
                return Err(Problem::new(format!("signal column {col} is listed twice")));
            }
        }
        let mode = match trigger {
            CycleTrigger::Period { origin, period, periods, until } => {
                if let Some(o) = origin {
                    if !o.is_finite() || o < 0.0 {
                        return Err(Problem::new("the cycle origin must be finite and not negative"));
                    }
                }
                if let Some(u) = until {
                    if !u.is_finite() || u < 0.0 {
                        return Err(Problem::new("the cycle end limit must be finite and not negative"));
                    }
                }
                if !period.is_finite() || period <= 0.0 {
                    return Err(Problem::new("the cycle period must be finite and positive"));
                }
                if periods == 0 {
                    return Err(Problem::new("periods per cycle must be at least 1"));
                }
                let span = period * (periods as f64);
                if !span.is_finite() || span <= 0.0 {
                    return Err(Problem::new("the cycle period overflows"));
                }
                TriggerMode::Period {
                    origin,
                    resolved_origin: 0.0,
                    span,
                    until: until.map(clean),
                    until_done: false,
                    next_k: 0,
                }
            }
            CycleTrigger::Crossing { signal, level, edge, origin, holdoff, periods, floor, peak } => {
                if signal >= columns {
                    return Err(Problem::new(format!(
                        "trigger column {signal} is out of range for {columns} columns"
                    )));
                }
                if !level.is_finite() {
                    return Err(Problem::new("the trigger level must be finite"));
                }
                if let Some(o) = origin {
                    if !o.is_finite() || o < 0.0 {
                        return Err(Problem::new("the cycle origin must be finite and not negative"));
                    }
                }
                if !holdoff.is_finite() || holdoff < 0.0 {
                    return Err(Problem::new("the cycle holdoff must be finite and not negative"));
                }
                if periods == 0 {
                    return Err(Problem::new("crossings per cycle must be at least 1"));
                }
                if !floor.is_finite() || floor < 0.0 {
                    return Err(Problem::new("the trigger floor must be finite and not negative"));
                }
                if let Some(p) = peak {
                    if !p.is_finite() || p < 0.0 {
                        return Err(Problem::new("the trigger peak must be finite and not negative"));
                    }
                }
                TriggerMode::Crossing {
                    signal,
                    level,
                    edge,
                    origin,
                    resolved_origin: 0.0,
                    holdoff,
                    periods,
                    floor,
                    fixed_peak: peak,
                    running_peak: level.abs(),
                    started: false,
                    prev_d: 0.0,
                    came_from: None,
                    far_side: None,
                    at_level_from: None,
                    pending_touch: None,
                    last_edge_time: None,
                    edge_in_cycle: 0,
                    counted_edges: 0,
                    dropped_by_floor: 0,
                    last_raw_drop: None,
                }
            }
        };
        let n = signals.len();
        let zero_sig = CycleSignal {
            integ: 0.0,
            avg: 0.0,
            rms: 0.0,
            min: 0.0,
            min_at: 0.0,
            max: 0.0,
            max_at: 0.0,
            pp: 0.0,
            first: 0.0,
            last: 0.0,
        };
        Ok(CycleAccumulator {
            columns,
            signals: signals.to_vec(),
            mode,
            last_row_time: None,
            has_left: false,
            left_time: 0.0,
            left_trig: 0.0,
            left_vals: vec![0.0; n],
            right_vals: vec![0.0; n],
            pending_times: Vec::new(),
            pending_vals: Vec::new(),
            cur_all_vals: vec![0.0; n],
            interp_all: vec![0.0; n],
            interp_solved: vec![0.0; n],
            emitted: vec![zero_sig; n],
            open_start: None,
            open_points: 0,
            open_acc: vec![SignalAcc::seeded(0.0, 0.0); n],
            pending_boundary: None,
            pending_stage: false,
            staged: None,
            next_index: 0,
            stopped: false,
        })
    }

    /// Whether the consumer callback has asked to stop.
    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// Number of cycles emitted so far.
    pub fn emitted_count(&self) -> u64 {
        self.next_index
    }

    /// Number of raw crossings matching `edge` and `holdoff` that were left out by `floor`.
    pub fn dropped_by_floor(&self) -> u64 {
        match &self.mode {
            TriggerMode::Crossing { dropped_by_floor, .. } => *dropped_by_floor,
            TriggerMode::Period { .. } => 0,
        }
    }

    /// Number of crossings counted by a crossing trigger so far.
    pub fn counted_edges(&self) -> u64 {
        match &self.mode {
            TriggerMode::Crossing { counted_edges, .. } => *counted_edges,
            TriggerMode::Period { .. } => 0,
        }
    }

    fn begin_staged(&mut self, l_time: f64) -> Result<(), Problem> {
        let closed = if let Some(start) = self.open_start.filter(|&start| start < l_time) {
            let end = clean(l_time);
            let duration = end - start;
            if duration > 0.0 {
                let mut sigs = Vec::with_capacity(self.open_acc.len());
                for acc in &self.open_acc {
                    sigs.push(acc.finish(duration)?);
                }
                Some((start, end, self.open_points, sigs))
            } else {
                None
            }
        } else {
            None
        };
        let open_acc = self.left_vals.iter().map(|&y| SignalAcc::seeded(l_time, y)).collect();
        self.staged = Some(StagedCycle {
            closed,
            open_start: clean(l_time),
            open_points: 0,
            open_acc,
        });
        Ok(())
    }

    fn confirm_staged(&mut self, emit: &mut dyn FnMut(CycleView<'_>) -> bool) -> Result<bool, Problem> {
        let Some(staged) = self.staged.take() else {
            return Ok(true);
        };
        if let Some((start, end, points, sigs)) = staged.closed {
            let index = self.next_index;
            self.next_index = self.next_index.checked_add(1).ok_or_else(|| Problem::new("the cycle index overflows"))?;
            let view = CycleView {
                index,
                start,
                end,
                points,
                complete: true,
                signals: &sigs,
            };
            if !emit(view) {
                self.stopped = true;
                return Ok(false);
            }
        }
        self.open_start = Some(staged.open_start);
        self.open_points = staged.open_points;
        self.open_acc = staged.open_acc;
        Ok(true)
    }

    fn seed_open(&mut self, t: f64, solved_vals: &[f64]) {
        self.open_start = Some(clean(t));
        self.open_points = 0;
        for (acc, &y) in self.open_acc.iter_mut().zip(solved_vals) {
            *acc = SignalAcc::seeded(t, y);
        }
    }

    fn emit_open(
        &mut self,
        end: f64,
        complete: bool,
        emit: &mut dyn FnMut(CycleView<'_>) -> bool,
    ) -> Result<bool, Problem> {
        let Some(start) = self.open_start.take() else {
            return Ok(true);
        };
        let end = clean(end);
        let duration = end - start;
        if duration <= 0.0 {
            return Ok(true);
        }
        for (dst, acc) in self.emitted.iter_mut().zip(&self.open_acc) {
            *dst = acc.finish(duration)?;
        }
        let index = self.next_index;
        self.next_index = self.next_index.checked_add(1).ok_or_else(|| Problem::new("the cycle index overflows"))?;
        let view = CycleView {
            index,
            start,
            end,
            points: self.open_points,
            complete,
            signals: &self.emitted,
        };
        if !emit(view) {
            self.stopped = true;
            return Ok(false);
        }
        Ok(true)
    }

    /// Feeds one row at `time` with its `Row` mark. Returns `Ok(false)` if `emit`
    /// asked to stop.
    pub fn push(
        &mut self,
        time: f64,
        row: &[f64],
        kind: Row,
        emit: &mut dyn FnMut(CycleView<'_>) -> bool,
    ) -> Result<bool, Problem> {
        if self.stopped {
            return Ok(false);
        }
        if row.len() != self.columns {
            return Err(Problem::new(format!(
                "row has {} columns where {} were expected",
                row.len(),
                self.columns
            )));
        }
        if !time.is_finite() {
            return Err(Problem::new("the scale is not a finite number everywhere"));
        }
        let time = clean(time);
        if let Some(prev) = self.last_row_time {
            if time < prev {
                return Err(Problem::new(format!("the scale turns back at {}", short(time))));
            }
        }
        self.last_row_time = Some(time);

        for (j, &col) in self.signals.iter().enumerate() {
            let v = row[col];
            if !v.is_finite() {
                return Err(Problem::new(format!("signal column {col} is not a number at {}", short(time))));
            }
            self.right_vals[j] = clean(v);
        }

        if kind == Row::Within {
            if !self.has_left {
                return Err(Problem::new("a row within a step has no solved point before it"));
            }
            self.pending_times.push(time);
            self.pending_vals.extend_from_slice(&self.right_vals);
            return Ok(true);
        }

        let right_trig = match &self.mode {
            TriggerMode::Period { .. } => 0.0,
            TriggerMode::Crossing { signal, .. } => {
                let v = row[*signal];
                if !v.is_finite() {
                    return Err(Problem::new(format!(
                        "trigger column {signal} is not a number at {}",
                        short(time)
                    )));
                }
                clean(v)
            }
        };

        if !self.has_left {
            self.left_time = time;
            self.left_trig = right_trig;
            std::mem::swap(&mut self.left_vals, &mut self.right_vals);
            self.has_left = true;
            self.mode.init_first_solved(time)?;
            return Ok(true);
        }

        let cont = self.process_interval(time, right_trig, emit)?;
        self.pending_times.clear();
        self.pending_vals.clear();
        if cont {
            self.left_time = time;
            self.left_trig = right_trig;
            std::mem::swap(&mut self.left_vals, &mut self.right_vals);
        }
        Ok(cont)
    }

    fn process_interval(
        &mut self,
        r_time: f64,
        r_trig: f64,
        emit: &mut dyn FnMut(CycleView<'_>) -> bool,
    ) -> Result<bool, Problem> {
        let l_time = self.left_time;
        let s_len = self.signals.len();
        let within_count = self.pending_times.len();

        // 1. If a previous boundary landed at `l_time` and time has now strictly
        //    moved past `l_time`, all equal-timestamp rows at `l_time` have been
        //    seen: close any cycle ending at `l_time` and open the new one there.
        if r_time > l_time {
            if let Some((complete, open_new)) = self.pending_boundary.take() {
                if self.open_start.is_some_and(|start| start < l_time) && !self.emit_open(l_time, complete, emit)? {
                    return Ok(false);
                }
                if open_new {
                    let seed = self.left_vals.clone();
                    self.seed_open(l_time, &seed);
                }
            }
            if self.pending_stage {
                self.pending_stage = false;
                self.begin_staged(l_time)?;
            }
        }

        // 2. Zero-width solved interval (`r_time == l_time`, e.g. `POINT` then `AFTER`
        //    at an identical binary64 timestamp).
        if r_time == l_time {
            let boundary_here = match &mut self.mode {
                TriggerMode::Period { resolved_origin, span, until, until_done, next_k, .. } => {
                    if *until_done {
                        None
                    } else {
                        let b = TriggerMode::period_boundary(*resolved_origin, *span, *next_k);
                        if let Some(u) = *until {
                            let slack = 8.0 * f64::EPSILON * (u.abs() + resolved_origin.abs() + *span);
                            if b > u + slack && u == r_time {
                                *until_done = true;
                                Some((false, false))
                            } else if b == r_time {
                                let open_new = b + slack < u;
                                if !open_new {
                                    *until_done = true;
                                } else {
                                    let next = next_k.checked_add(1).ok_or_else(|| Problem::new("the cycle count overflows"))?;
                                    let b_next = TriggerMode::period_boundary(*resolved_origin, *span, next);
                                    if b_next <= b {
                                        return Err(Problem::new("the cycle period is shorter than rounding of the time"));
                                    }
                                    *next_k = next;
                                }
                                Some((true, open_new))
                            } else {
                                None
                            }
                        } else if b == r_time {
                            let next = next_k.checked_add(1).ok_or_else(|| Problem::new("the cycle count overflows"))?;
                            let b_next = TriggerMode::period_boundary(*resolved_origin, *span, next);
                            if b_next <= b {
                                return Err(Problem::new("the cycle period is shorter than rounding of the time"));
                            }
                            *next_k = next;
                            Some((true, true))
                        } else {
                            None
                        }
                    }
                }
                TriggerMode::Crossing { .. } => {
                    match self.mode.step_crossing(l_time, self.left_trig, r_time, r_trig)? {
                        CrossingStep::None => None,
                        CrossingStep::StageAtLeft => {
                            self.pending_stage = true;
                            None
                        }
                        CrossingStep::ConfirmStaged => {
                            if self.pending_stage {
                                self.pending_stage = false;
                                Some((true, true))
                            } else {
                                if !self.confirm_staged(emit)? {
                                    return Ok(false);
                                }
                                None
                            }
                        }
                        CrossingStep::CancelStaged => {
                            self.pending_stage = false;
                            self.staged = None;
                            None
                        }
                        CrossingStep::Boundary { at, cancel_staged } => {
                            if cancel_staged {
                                self.pending_stage = false;
                                self.staged = None;
                            }
                            (at == r_time).then_some((true, true))
                        }
                    }
                }
            };
            // Any open cycle that began strictly before `r_time` owns all rows at `r_time`.
            if self.open_start.is_some_and(|start| start < r_time) {
                for j in 0..s_len {
                    self.open_acc[j].observe_solved(r_time, self.right_vals[j]);
                }
                self.open_points += 1;
            }
            if let Some(staged) = &mut self.staged {
                if staged.open_start < r_time {
                    for j in 0..s_len {
                        staged.open_acc[j].observe_solved(r_time, self.right_vals[j]);
                    }
                    staged.open_points += 1;
                }
            }
            if let Some(kind) = boundary_here {
                self.pending_boundary = Some(kind);
            }
            return Ok(true);
        }

        // 3. Positive-width solved interval `l_time < r_time`.
        //    Determine any crossing action on `[l_time, r_time]` up front (there is at most one).
        let crossing_boundary = match self.mode.step_crossing(l_time, self.left_trig, r_time, r_trig)? {
            CrossingStep::None => None,
            CrossingStep::StageAtLeft => {
                self.begin_staged(l_time)?;
                None
            }
            CrossingStep::ConfirmStaged => {
                if !self.confirm_staged(emit)? {
                    return Ok(false);
                }
                None
            }
            CrossingStep::CancelStaged => {
                self.pending_stage = false;
                self.staged = None;
                None
            }
            CrossingStep::Boundary { at, cancel_staged } => {
                if cancel_staged {
                    self.pending_stage = false;
                    self.staged = None;
                }
                Some(at)
            }
        };
        let mut crossing_used = false;

        let mut seg_idx: usize = 0;
        let mut cur_all_time = l_time;
        self.cur_all_vals.copy_from_slice(&self.left_vals);

        let mut boundary_at_r: Option<(bool, bool)> = None;

        loop {
            let next_b = match &mut self.mode {
                TriggerMode::Period { resolved_origin, span, until, until_done, next_k, .. } => {
                    if *until_done {
                        None
                    } else {
                        let b = TriggerMode::period_boundary(*resolved_origin, *span, *next_k);
                        if let Some(u) = *until {
                            let slack = 8.0 * f64::EPSILON * (u.abs() + resolved_origin.abs() + *span);
                            if b > u + slack {
                                if u <= r_time {
                                    *until_done = true;
                                    Some((u, false, false))
                                } else {
                                    None
                                }
                            } else if b <= r_time {
                                let open_new = b + slack < u;
                                if !open_new {
                                    *until_done = true;
                                } else {
                                    let next = next_k.checked_add(1).ok_or_else(|| Problem::new("the cycle count overflows"))?;
                                    let b_next = TriggerMode::period_boundary(*resolved_origin, *span, next);
                                    if b_next <= b {
                                        return Err(Problem::new("the cycle period is shorter than rounding of the time"));
                                    }
                                    *next_k = next;
                                }
                                Some((b, true, open_new))
                            } else {
                                None
                            }
                        } else if b <= r_time {
                            let next = next_k.checked_add(1).ok_or_else(|| Problem::new("the cycle count overflows"))?;
                            let b_next = TriggerMode::period_boundary(*resolved_origin, *span, next);
                            if b_next <= b {
                                return Err(Problem::new("the cycle period is shorter than rounding of the time"));
                            }
                            *next_k = next;
                            Some((b, true, true))
                        } else {
                            None
                        }
                    }
                }
                TriggerMode::Crossing { .. } => {
                    if !crossing_used {
                        crossing_used = true;
                        crossing_boundary.map(|b| (b, true, true))
                    } else {
                        None
                    }
                }
            };

            let Some((b, complete_here, open_new)) = next_b else {
                break;
            };
            if !b.is_finite() || b < l_time || b > r_time {
                return Err(Problem::new("cycle boundary lies outside the step interval"));
            }

            if b == r_time {
                boundary_at_r = Some((complete_here, open_new));
                break;
            }

            if b == l_time {
                if self.open_start.is_some_and(|start| start < l_time) && !self.emit_open(l_time, complete_here, emit)? {
                    return Ok(false);
                }
                if open_new {
                    let seed = self.left_vals.clone();
                    self.seed_open(l_time, &seed);
                }
                continue;
            }

            // Strictly interior boundary: `l_time < b < r_time`.
            // Advance through all-row segments whose right endpoint is `<= b`.
            while seg_idx <= within_count {
                let t_end = if seg_idx < within_count { self.pending_times[seg_idx] } else { r_time };
                if t_end > b {
                    break;
                }
                if self.open_start.is_some() {
                    for j in 0..s_len {
                        let y_end = if seg_idx < within_count {
                            self.pending_vals[seg_idx * s_len + j]
                        } else {
                            self.right_vals[j]
                        };
                        self.open_acc[j].observe_segment(
                            cur_all_time,
                            self.cur_all_vals[j],
                            t_end,
                            y_end,
                        );
                    }
                }
                cur_all_time = t_end;
                if seg_idx < within_count {
                    self.cur_all_vals.copy_from_slice(&self.pending_vals[seg_idx * s_len..(seg_idx + 1) * s_len]);
                } else {
                    self.cur_all_vals.copy_from_slice(&self.right_vals);
                }
                seg_idx += 1;
            }

            // Evaluate the all-row value at `b` against the ORIGINAL all-row segment endpoints.
            if cur_all_time == b {
                self.interp_all.copy_from_slice(&self.cur_all_vals);
            } else {
                let t_a = if seg_idx == 0 { l_time } else { self.pending_times[seg_idx - 1] };
                let t_b = if seg_idx < within_count { self.pending_times[seg_idx] } else { r_time };
                let dt_ab = t_b - t_a;
                let part = if dt_ab.is_finite() {
                    (b - t_a) / dt_ab
                } else {
                    (0.5 * b - 0.5 * t_a) / (0.5 * t_b - 0.5 * t_a)
                };
                for j in 0..s_len {
                    let y_a = if seg_idx == 0 {
                        self.left_vals[j]
                    } else {
                        self.pending_vals[(seg_idx - 1) * s_len + j]
                    };
                    let y_b = if seg_idx < within_count {
                        self.pending_vals[seg_idx * s_len + j]
                    } else {
                        self.right_vals[j]
                    };
                    self.interp_all[j] = clean(y_a + (y_b - y_a) * part);
                }
                if self.open_start.is_some() {
                    for j in 0..s_len {
                        self.open_acc[j].observe_segment(
                            cur_all_time,
                            self.cur_all_vals[j],
                            b,
                            self.interp_all[j],
                        );
                    }
                }
            }

            // Evaluate the solved-row value at `b` against the ORIGINAL solved endpoints `(L, R)`.
            let dt_lr = r_time - l_time;
            let part_s = if dt_lr.is_finite() {
                (b - l_time) / dt_lr
            } else {
                (0.5 * b - 0.5 * l_time) / (0.5 * r_time - 0.5 * l_time)
            };
            for j in 0..s_len {
                let y_a = self.left_vals[j];
                let y_b = self.right_vals[j];
                self.interp_solved[j] = clean(y_a + (y_b - y_a) * part_s);
            }

            if self.open_start.is_some() {
                for j in 0..s_len {
                    self.open_acc[j].observe_solved(b, self.interp_solved[j]);
                }
                if !self.emit_open(b, complete_here, emit)? {
                    return Ok(false);
                }
            }

            if open_new {
                self.open_start = Some(b);
                self.open_points = 0;
                for j in 0..s_len {
                    self.open_acc[j] = SignalAcc::seeded(b, self.interp_solved[j]);
                }
            }
            cur_all_time = b;
            self.cur_all_vals.copy_from_slice(&self.interp_all);
        }

        // Consume remaining all-row segments through `R`.
        while seg_idx <= within_count {
            let t_end = if seg_idx < within_count { self.pending_times[seg_idx] } else { r_time };
            if self.open_start.is_some() || self.staged.is_some() {
                for j in 0..s_len {
                    let y_end = if seg_idx < within_count {
                        self.pending_vals[seg_idx * s_len + j]
                    } else {
                        self.right_vals[j]
                    };
                    if self.open_start.is_some() {
                        self.open_acc[j].observe_segment(
                            cur_all_time,
                            self.cur_all_vals[j],
                            t_end,
                            y_end,
                        );
                    }
                    if let Some(staged) = &mut self.staged {
                        staged.open_acc[j].observe_segment(
                            cur_all_time,
                            self.cur_all_vals[j],
                            t_end,
                            y_end,
                        );
                    }
                }
            }
            cur_all_time = t_end;
            if seg_idx < within_count {
                self.cur_all_vals.copy_from_slice(&self.pending_vals[seg_idx * s_len..(seg_idx + 1) * s_len]);
            } else {
                self.cur_all_vals.copy_from_slice(&self.right_vals);
            }
            seg_idx += 1;
        }

        // Consume `R` as a solved corner.
        if self.open_start.is_some() {
            for j in 0..s_len {
                self.open_acc[j].observe_solved(r_time, self.right_vals[j]);
            }
            self.open_points += 1;
        }
        if let Some(staged) = &mut self.staged {
            for j in 0..s_len {
                staged.open_acc[j].observe_solved(r_time, self.right_vals[j]);
            }
            staged.open_points += 1;
        }

        if let Some(kind) = boundary_at_r {
            self.pending_boundary = Some(kind);
        }
        Ok(true)
    }

    /// Flushes any cycle completed on the final timestamp (`complete = true` when
    /// `run_complete` is `true`) or any open partial cycle with positive elapsed
    /// duration (`complete = false`).
    pub fn finish(&mut self, emit: &mut dyn FnMut(CycleView<'_>) -> bool) -> Result<bool, Problem> {
        self.finish_with(true, emit)
    }

    /// Same as [`CycleAccumulator::finish`], marking a boundary sitting on the last
    /// delivered timestamp as incomplete when `run_complete` is `false` (for example,
    /// when `max_rows`, cancellation or a failed step cut off subsequent rows there).
    pub fn finish_with(
        &mut self,
        run_complete: bool,
        emit: &mut dyn FnMut(CycleView<'_>) -> bool,
    ) -> Result<bool, Problem> {
        if self.stopped {
            return Ok(false);
        }
        self.staged = None;
        self.pending_stage = false;
        if run_complete {
            self.mode.cancel_unconfirmed_touch();
        }
        if !self.pending_times.is_empty() {
            if run_complete {
                return Err(Problem::new("a row within a step has no solved point after it"));
            }
            // A stream cut short by a row limit cannot extrapolate solved values past
            // the last solved point; summarize up to `left_time` as incomplete.
            self.pending_times.clear();
            self.pending_vals.clear();
        }
        if !self.has_left {
            return Ok(true);
        }
        let end = self.left_time;
        if let Some((complete_here, _)) = self.pending_boundary.take() {
            if self.open_start.is_some_and(|start| start < end) {
                return self.emit_open(end, run_complete && complete_here, emit);
            }
            self.open_start = None;
            return Ok(true);
        }
        if let Some(start) = self.open_start.filter(|&start| start < end) {
            if let TriggerMode::Period { resolved_origin, span, until, next_k, .. } = &self.mode {
                // Match `Wave::Pulse` (`8 * EPSILON`): when `stop` is an integer multiple of
                // `period` in decimal (such as `200u` and `400 * 500n`, or `0.3` and `3 * 0.1`),
                // binary64 rounding can leave `origin + k * span` a few ULPs before or after `end`.
                let slack = 8.0 * f64::EPSILON * (end.abs() + resolved_origin.abs() + *span);
                if end - start <= slack {
                    self.open_start = None;
                    return Ok(true);
                }
                let next_b = TriggerMode::period_boundary(*resolved_origin, *span, *next_k);
                let hits_period = next_b - end <= slack && until.is_none_or(|u| next_b <= u + slack);
                if hits_period {
                    return self.emit_open(end, run_complete, emit);
                }
            }
            return self.emit_open(end, false, emit);
        }
        self.open_start = None;
        Ok(true)
    }
}
