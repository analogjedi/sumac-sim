/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use crate::chance::{Noise, Random};
use sumac_num::{math, real, Lane};
use std::f64::consts::PI;

/// An independent source: a DC value, a small-signal value and a waveform.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    /// Value for DC analyses. When `None`, the waveform's value at time 0.
    pub dc: Option<f64>,
    pub ac_mag: f64,
    /// Degrees.
    pub ac_phase: f64,
    /// Value during transient analysis. When `None`, the DC value.
    pub wave: Option<Wave>,
}

impl Source {
    pub fn dc(v: f64) -> Self {
        Source { dc: Some(v), ac_mag: 0.0, ac_phase: 0.0, wave: None }
    }
    pub fn wave(w: Wave) -> Self {
        Source { dc: None, ac_mag: 0.0, ac_phase: 0.0, wave: Some(w) }
    }

    /// Value for operating points and DC sweeps, also those that precede an AC
    /// or noise analysis. A transient analysis starts from `value(0.0)` instead,
    /// even when a DC value is given.
    pub fn dc_value(&self) -> f64 {
        self.dc.unwrap_or_else(|| self.value(0.0))
    }
    /// Value at time `t` of a transient analysis.
    pub fn value(&self, t: f64) -> f64 {
        match &self.wave {
            Some(w) => w.value(t),
            None => self.dc.unwrap_or(0.0),
        }
    }
    /// The first corner of the waveform after `t`: see [`Wave::next_corner`].
    pub fn next_corner(&self, t: f64) -> f64 {
        self.wave.as_ref().map_or(f64::INFINITY, |w| w.next_corner(t))
    }
    /// Whether the numbers make sense. Says what is wrong if they do not.
    pub fn check(&self) -> Result<(), String> {
        let ac = self.ac_mag.is_finite() && self.ac_phase.is_finite();
        if !ac || self.dc.is_some_and(|v| !v.is_finite()) {
            return Err("the DC or AC value is not a finite number".into());
        }
        self.wave.as_ref().map_or(Ok(()), Wave::check)
    }
}

/// Waveforms, with every default already filled in by the front end. Formulas
/// and edge cases are those of ngspice.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Wave {
    /// `v1` until `delay`, then in each `period`: up to `v2` in `rise`, there
    /// for `width`, back in `fall`. A pulse longer than its period is cut off.
    /// Back at `v1` for good after `cycles` periods; 0 repeats for ever.
    Pulse { v1: f64, v2: f64, delay: f64, rise: f64, fall: f64, width: f64, period: f64, cycles: f64 },
    /// `offset + amplitude sin(2 pi freq s + phase) exp(-s damping)` with
    /// `s = t - delay`; before the delay as at `s = 0`. Phase in degrees.
    Sin { offset: f64, amplitude: f64, freq: f64, delay: f64, damping: f64, phase: f64 },
    /// `v1`, from `rise_delay` on approaching `v2`, from `fall_delay` on
    /// approaching `v1` again.
    Exp { v1: f64, v2: f64, rise_delay: f64, rise_tau: f64, fall_delay: f64, fall_tau: f64 },
    /// Straight lines through `points` (time, value); times increase strictly.
    /// Constant before the first and after the last point, unless `repeat_from`
    /// restarts the pattern at that time once it has ended. `delay` shifts
    /// everything.
    Pwl { points: Vec<(f64, f64)>, delay: f64, repeat_from: Option<f64> },
    /// Single-frequency FM. With `s = t - delay`:
    /// `offset + amplitude sin(2 pi carrier s + phase_c + index sin(2 pi signal s + phase_s))`.
    /// Exactly 0 up to the delay, whatever the offset. The index is limited to
    /// `0 ..= carrier / signal`. Phases in degrees.
    Sffm { offset: f64, amplitude: f64, carrier: f64, index: f64, signal: f64, delay: f64, phase_c: f64, phase_s: f64 },
    /// Amplitude modulation. With `s = t - delay`:
    /// `offset + (modulation_offset + amplitude sin(2 pi modulating s + phase_m)) sin(2 pi carrier s + phase_c)`.
    /// Exactly 0 up to the delay, whatever the offset. Phases in degrees.
    Am {
        offset: f64,
        modulation_offset: f64,
        amplitude: f64,
        modulating: f64,
        carrier: f64,
        delay: f64,
        phase_m: f64,
        phase_c: f64,
    },
    /// Driven from outside: a co-simulation agent or an API call sets the
    /// value, and the simulator ramps to it.
    External { initial: f64 },
    /// White noise, 1/f noise and random steps.
    Noise(Box<Noise>),
    /// A new random value after each step.
    Random(Random),
}

fn radians(degrees: f64) -> f64 {
    degrees * PI / 180.0
}
fn sin_cos(angle: f64) -> (f64, f64) {
    (real::sin(angle), real::cos(angle))
}

/// How far apart two times may be and still mean the same one. A corner is
/// computed in a few operations, and whoever steps through time may have
/// reached it by adding up steps, so both can be off by a few units in the last
/// place of the largest number involved.
pub(crate) fn rounding(t: f64, delay: f64) -> f64 {
    8.0 * f64::EPSILON * (t.abs() + delay.abs())
}

impl Wave {
    /// Value at time `t`. Where the waveform jumps this is the value before the
    /// jump, also if `t` misses the exact place by rounding: a time step that
    /// ends there must not see what comes after.
    pub fn value(&self, t: f64) -> f64 {
        match *self {
            Wave::Pulse { v1, v2, delay, rise, fall, width, period, cycles } => {
                let slack = rounding(t, delay);
                let mut s = t - delay;
                if s <= slack || (cycles > 0.0 && s > cycles * period + slack) {
                    return v1;
                }
                if s > period + slack {
                    s -= period * ((s - slack) / period).floor();
                }
                let top = rise + width;
                if s < rise {
                    v1 + (v2 - v1) * s / rise
                } else if s <= top {
                    v2
                } else if s < top + fall {
                    v2 + (v1 - v2) * (s - top) / fall
                } else if s <= top + slack {
                    v2 // only reached if the edge is vertical
                } else {
                    v1
                }
            }
            Wave::Sin { offset, amplitude, freq, delay, damping, phase } => {
                let s = math::max(t - delay, 0.0);
                offset + amplitude * real::sin(freq * s * 2.0 * PI + radians(phase)) * real::exp(-s * damping)
            }
            Wave::Exp { v1, v2, rise_delay, rise_tau, fall_delay, fall_tau } => {
                let approach = |since: f64, tau: f64| 1.0 - real::exp(-(t - since) / tau);
                let mut v = v1;
                if t > rise_delay + rounding(t, 0.0) {
                    v += (v2 - v1) * approach(rise_delay, rise_tau);
                    if t > fall_delay {
                        v += (v1 - v2) * approach(fall_delay, fall_tau);
                    }
                }
                v
            }
            Wave::Pwl { ref points, delay, repeat_from } => {
                let (first, last) = (points[0], points[points.len() - 1]);
                let mut s = t - delay;
                if s <= first.0 {
                    return first.1;
                }
                let slack = rounding(t, delay);
                if s > last.0 + slack {
                    match repeat_from {
                        Some(from) => s -= (last.0 - from) * ((s - slack - from) / (last.0 - from)).floor(),
                        None => return last.1,
                    }
                }
                let k = points.partition_point(|p| p.0 < s).clamp(1, points.len() - 1);
                let ((t0, v0), (t1, v1)) = (points[k - 1], points[k]);
                // A repetition may start before the first point.
                v0 + ((s - t0) / (t1 - t0)).clamp(0.0, 1.0) * (v1 - v0)
            }
            Wave::Sffm { offset, amplitude, carrier, index, signal, delay, phase_c, phase_s } => {
                let s = t - delay;
                if s <= rounding(t, delay) {
                    return 0.0;
                }
                let index = math::max(index.min(carrier / signal), 0.0);
                let swing = index * real::sin(2.0 * PI * signal * s + radians(phase_s));
                offset + amplitude * real::sin(2.0 * PI * carrier * s + radians(phase_c) + swing)
            }
            Wave::Am { offset, modulation_offset, amplitude, modulating, carrier, delay, phase_m, phase_c } => {
                let s = t - delay;
                if s <= rounding(t, delay) {
                    return 0.0;
                }
                let envelope = modulation_offset + amplitude * real::sin(2.0 * PI * modulating * s + radians(phase_m));
                offset + envelope * real::sin(2.0 * PI * carrier * s + radians(phase_c))
            }
            Wave::External { initial } => initial,
            Wave::Noise(ref n) => n.value(t),
            Wave::Random(ref r) => r.value(t),
        }
    }

    /// The first corner after `t`, or infinity if there is none. A corner is
    /// where the value or its slope jumps, so a time step should end there.
    ///
    /// Times that differ only by rounding count as the same: at or next to a
    /// corner, this returns the one after it.
    pub fn next_corner(&self, t: f64) -> f64 {
        match *self {
            Wave::Pulse { delay, rise, fall, width, period, cycles, .. } => {
                let end = rise + width + fall;
                let stop = if cycles > 0.0 { cycles * period } else { f64::INFINITY };
                // The last period may cut the pulse off, or end just as the
                // pulse does. All others are followed by a new pulse, whose
                // beginning is a corner anyway.
                let last_period = period * (cycles - cycles.ceil() + 1.0);
                let mut next = if last_period <= end * (1.0 + 1e-12) { after(t, delay, stop) } else { f64::INFINITY };
                for start in periods(t - delay, period) {
                    for edge in [0.0, rise, rise + width, end] {
                        if edge < period && start + edge < stop {
                            next = next.min(after(t, delay, start + edge));
                        }
                    }
                }
                next
            }
            Wave::Pwl { ref points, delay, repeat_from } => {
                let next_in = |points: &[(f64, f64)], start: f64| {
                    let passed = points.partition_point(|p| after(t, delay, start + p.0) == f64::INFINITY);
                    points.get(passed).map_or(f64::INFINITY, |p| delay + (start + p.0))
                };
                let next = next_in(points, 0.0);
                match repeat_from {
                    Some(from) if next == f64::INFINITY => {
                        let repeated = &points[points.partition_point(|p| p.0 <= from)..];
                        let period = points[points.len() - 1].0 - from;
                        let starts = periods(t - delay - from, period);
                        starts.map(|start| next_in(repeated, start)).into_iter().fold(f64::INFINITY, f64::min)
                    }
                    _ => next,
                }
            }
            // The fall has no effect before the rise has begun.
            Wave::Exp { rise_delay, fall_delay, .. } => {
                after(t, rise_delay, 0.0).min(after(t, fall_delay.max(rise_delay), 0.0))
            }
            Wave::Sin { delay, .. } | Wave::Sffm { delay, .. } | Wave::Am { delay, .. } => after(t, delay, 0.0),
            Wave::External { .. } => f64::INFINITY,
            Wave::Noise(ref n) => n.next_corner(t),
            Wave::Random(ref r) => r.next_corner(t),
        }
    }

    /// Whether the wave begins to do again before `stop` what it has done, as a clock does. A new random
    /// value brings nothing new, either.
    pub fn repeats(&self, stop: f64) -> bool {
        match *self {
            Wave::Pulse { delay, period, cycles, .. } => cycles != 1.0 && delay + period < stop,
            Wave::Pwl { ref points, delay, repeat_from } => repeat_from.is_some() && delay + points[points.len() - 1].0 < stop,
            Wave::Noise(ref n) => n.is_sampled() && n.step < stop,
            Wave::Random(ref r) => r.delay + r.step < stop,
            _ => false,
        }
    }

    /// Whether the wave has the same value at `t` and ever after, whatever corners it still names: straight
    /// lines may end with a point that only repeats the value before it.
    pub fn stays(&self, t: f64) -> bool {
        match *self {
            Wave::Pwl { ref points, delay, repeat_from: None } => {
                let from = points.partition_point(|p| after(t, delay, p.0) == f64::INFINITY).saturating_sub(1);
                points[from..].iter().all(|p| p.1 == points[from].1)
            }
            _ => false,
        }
    }

    /// How sharply the wave can turn between `t` and its next corner: a bound on its second
    /// derivative, as a part of its size. Over a time `h` it leaves the straight line
    /// between its values at both ends by at most `h^2 / 8` times that part of its size.
    ///
    /// The size is the amplitude, for AM the sum of the two that make the envelope, for an
    /// exponential the difference of its two values, and for a sine that grows what it has
    /// grown to. Waves of straight lines do not turn, nor do those of no size, those that
    /// have died away, and those that have not begun. Times that differ only by rounding
    /// count as the same: at or next to its beginning a wave has begun.
    pub fn curvature(&self, t: f64) -> f64 {
        let since = |delay: f64| (after(t, delay, 0.0) == f64::INFINITY).then(|| math::max(t - delay, 0.0));
        let turns = |freq: f64| 2.0 * PI * freq.abs();
        match *self {
            Wave::Sin { amplitude, freq, delay, damping, .. } if amplitude != 0.0 => {
                let dies = |s: f64| real::exp(-s * math::max(damping, 0.0));
                since(delay).map_or(0.0, |s| (turns(freq).sq() + damping * damping) * dies(s))
            }
            Wave::Exp { v1, v2, rise_delay, rise_tau, fall_delay, fall_tau } if v1 != v2 => {
                let part = |delay: f64, tau: f64| since(delay).map_or(0.0, |s| real::exp(-s / tau) / (tau * tau));
                // The fall has no effect before the rise has begun.
                if since(rise_delay).is_some() { part(rise_delay, rise_tau) + part(fall_delay, fall_tau) } else { 0.0 }
            }
            Wave::Sffm { amplitude, carrier, index, signal, delay, .. } if amplitude != 0.0 => {
                let index = math::max(index.min(carrier / signal), 0.0);
                let fastest = turns(carrier) + index * turns(signal);
                since(delay).map_or(0.0, |_| fastest.sq() + index * turns(signal).sq())
            }
            Wave::Am { modulation_offset, amplitude, modulating, carrier, delay, .. }
                if amplitude != 0.0 || modulation_offset != 0.0 =>
            {
                since(delay).map_or(0.0, |_| (turns(carrier) + turns(modulating)).sq())
            }
            _ => 0.0,
        }
    }

    /// How far apart two values of the wave can be where it turns, or infinity for a sine that
    /// grows.
    pub fn swing(&self) -> f64 {
        match *self {
            Wave::Sin { damping, .. } if damping < 0.0 => f64::INFINITY,
            Wave::Sin { amplitude, .. } | Wave::Sffm { amplitude, .. } => 2.0 * amplitude.abs(),
            Wave::Am { modulation_offset, amplitude, .. } => 2.0 * (modulation_offset.abs() + amplitude.abs()),
            Wave::Exp { v1, v2, .. } => (v2 - v1).abs(),
            _ => 0.0,
        }
    }

    /// How large the numbers are that add up to a value which may be much smaller: 1 V less 1 V is
    /// known to the last digit of 1 V, and so is the sine of 180 degrees. 0 for waves that begin as
    /// good as they are small.
    pub fn terms(&self) -> f64 {
        match *self {
            Wave::Sin { offset, phase: 0.0, .. } => offset.abs(),
            Wave::Sin { offset, amplitude, .. } | Wave::Sffm { offset, amplitude, .. } => offset.abs() + amplitude.abs(),
            Wave::Am { offset, modulation_offset, amplitude, .. } => offset.abs() + modulation_offset.abs() + amplitude.abs(),
            Wave::Noise(ref n) => n.offset.abs(),
            Wave::Random(ref r) => r.offset.abs() + r.b.abs(),
            _ => 0.0,
        }
    }

    /// How fast the value changes at time `t`: just after it, or just before it. The two
    /// differ at a corner. One that is closer to `t` than `gap` is at `t`. A jump has no
    /// slope; it lies between the two sides.
    pub fn slope(&self, t: f64, gap: f64, after: bool) -> f64 {
        let side = if after { t + gap } else { t - gap };
        let turns = |freq: f64| 2.0 * PI * freq;
        match *self {
            Wave::Pulse { v1, v2, delay, rise, fall, width, period, cycles } => {
                let mut s = side - delay;
                if s <= 0.0 || (cycles > 0.0 && s > cycles * period) {
                    return 0.0;
                }
                if s > period {
                    s -= period * (s / period).floor();
                }
                let top = rise + width;
                if s < rise {
                    (v2 - v1) / rise
                } else if s >= top && s < top + fall {
                    (v1 - v2) / fall
                } else {
                    0.0
                }
            }
            Wave::Pwl { ref points, delay, repeat_from } => {
                let (first, last) = (points[0], points[points.len() - 1]);
                let mut s = side - delay;
                if s > last.0 {
                    match repeat_from {
                        Some(from) => s -= (last.0 - from) * ((s - from) / (last.0 - from)).floor(),
                        None => return 0.0,
                    }
                }
                if s <= first.0 {
                    return 0.0;
                }
                let k = points.partition_point(|p| p.0 <= s).clamp(1, points.len() - 1);
                let ((t0, v0), (t1, v1)) = (points[k - 1], points[k]);
                (v1 - v0) / (t1 - t0)
            }
            Wave::Sin { amplitude, freq, delay, damping, phase, .. } => {
                if side <= delay {
                    return 0.0;
                }
                let s = math::max(t - delay, 0.0);
                let (sin, cos) = sin_cos(turns(freq) * s + radians(phase));
                amplitude * real::exp(-s * damping) * (turns(freq) * cos - damping * sin)
            }
            Wave::Exp { v1, v2, rise_delay, rise_tau, fall_delay, fall_tau } => {
                let part = |delay: f64, tau: f64| if side > delay { real::exp(-math::max(t - delay, 0.0) / tau) / tau } else { 0.0 };
                // The fall has no effect before the rise has begun.
                if side > rise_delay { (v2 - v1) * (part(rise_delay, rise_tau) - part(fall_delay, fall_tau)) } else { 0.0 }
            }
            Wave::Sffm { amplitude, carrier, index, signal, delay, phase_c, phase_s, .. } => {
                if side <= delay {
                    return 0.0;
                }
                let (s, index) = (math::max(t - delay, 0.0), math::max(index.min(carrier / signal), 0.0));
                let (sin, cos) = sin_cos(turns(signal) * s + radians(phase_s));
                let angle = turns(carrier) * s + radians(phase_c) + index * sin;
                amplitude * real::cos(angle) * (turns(carrier) + index * turns(signal) * cos)
            }
            Wave::Am { modulation_offset, amplitude, modulating, carrier, delay, phase_m, phase_c, .. } => {
                if side <= delay {
                    return 0.0;
                }
                let s = math::max(t - delay, 0.0);
                let (sin_m, cos_m) = sin_cos(turns(modulating) * s + radians(phase_m));
                let (sin_c, cos_c) = sin_cos(turns(carrier) * s + radians(phase_c));
                let envelope = modulation_offset + amplitude * sin_m;
                amplitude * turns(modulating) * cos_m * sin_c + envelope * turns(carrier) * cos_c
            }
            Wave::External { .. } => 0.0,
            Wave::Noise(ref n) => n.slope(side),
            Wave::Random(ref r) => r.slope(side),
        }
    }

    /// What of the wave was made for a limited time only, if anything, and for how long.
    pub fn made_until(&self) -> Option<(&'static str, f64)> {
        match self {
            Wave::Noise(n) => n.made_until(),
            _ => None,
        }
    }

    /// Whether the DC value of its source is part of the wave.
    pub fn adds_to_dc(&self) -> bool {
        matches!(self, Wave::External { .. } | Wave::Noise(_) | Wave::Random(_))
    }

    /// Whether the numbers make sense. Says what is wrong if they do not.
    pub fn check(&self) -> Result<(), String> {
        use Rule::*;
        let numbers = match *self {
            // Infinite times are fine: such a pulse never ends.
            Wave::Pulse { v1, v2, delay, rise, fall, width, period, cycles } => vec![
                ("first value", v1, Finite),
                ("second value", v2, Finite),
                ("delay", delay, Finite),
                ("rise time", rise, NotNegative),
                ("fall time", fall, NotNegative),
                ("width", width, NotNegative),
                ("period", period, Positive),
                ("number of cycles", cycles, NotNegative),
            ],
            Wave::Sin { offset, amplitude, freq, delay, damping, phase } => vec![
                ("offset", offset, Finite),
                ("amplitude", amplitude, Finite),
                ("frequency", freq, Finite),
                ("delay", delay, Finite),
                ("damping", damping, Finite),
                ("phase", phase, Finite),
            ],
            Wave::Exp { v1, v2, rise_delay, rise_tau, fall_delay, fall_tau } => vec![
                ("first value", v1, Finite),
                ("second value", v2, Finite),
                ("rise delay", rise_delay, Finite),
                ("rise time constant", rise_tau, Positive),
                ("fall delay", fall_delay, Finite),
                ("fall time constant", fall_tau, Positive),
            ],
            Wave::Pwl { ref points, delay, repeat_from } => {
                let Some(last) = points.last() else { return Err("the waveform has no points".into()) };
                if let Some(w) = points.windows(2).find(|w| w[1].0.is_nan() || w[1].0 <= w[0].0) {
                    return Err(format!("waveform time {} does not come after {}", w[1].0, w[0].0));
                }
                if repeat_from.is_some_and(|from| from.is_nan() || from >= last.0) {
                    return Err("the waveform must repeat from a time before its end".into());
                }
                let mut numbers = vec![("delay", delay, Finite), ("repeat time", repeat_from.unwrap_or(0.0), Finite)];
                numbers.extend(points.iter().flat_map(|p| [("time", p.0, Finite), ("value", p.1, Finite)]));
                numbers
            }
            Wave::Sffm { offset, amplitude, carrier, index, signal, delay, phase_c, phase_s } => vec![
                ("offset", offset, Finite),
                ("amplitude", amplitude, Finite),
                ("carrier frequency", carrier, Finite),
                ("modulation index", index, Finite),
                ("signal frequency", signal, Positive),
                ("delay", delay, Finite),
                ("carrier phase", phase_c, Finite),
                ("signal phase", phase_s, Finite),
            ],
            Wave::Am { offset, modulation_offset, amplitude, modulating, carrier, delay, phase_m, phase_c } => vec![
                ("offset", offset, Finite),
                ("modulation offset", modulation_offset, Finite),
                ("amplitude", amplitude, Finite),
                ("modulating frequency", modulating, Finite),
                ("carrier frequency", carrier, Finite),
                ("delay", delay, Finite),
                ("modulating phase", phase_m, Finite),
                ("carrier phase", phase_c, Finite),
            ],
            Wave::External { initial } => vec![("initial value", initial, Finite)],
            Wave::Noise(ref n) => return n.check(),
            Wave::Random(ref r) => return r.check(),
        };
        let bad = numbers.into_iter().find(|&(_, v, rule)| match rule {
            Finite => !v.is_finite(),
            NotNegative => v.is_nan() || v < 0.0,
            Positive => v.is_nan() || v <= 0.0,
        });
        match bad {
            Some((what, v, Finite)) => Err(format!("the waveform's {what} is {v}")),
            Some((what, v, NotNegative)) => Err(format!("the waveform's {what} is {v}, but must not be negative")),
            Some((what, v, Positive)) => Err(format!("the waveform's {what} is {v}, but must be positive")),
            None => Ok(()),
        }
    }
}

#[derive(Clone, Copy)]
enum Rule {
    Finite,
    NotNegative,
    Positive,
}

/// `delay + s` if that lies after `t` by more than rounding, else infinity.
pub(crate) fn after(t: f64, delay: f64, s: f64) -> f64 {
    let corner = delay + s;
    if corner > t + rounding(t, delay) {
        corner
    } else {
        f64::INFINITY
    }
}

/// Start times of the period that contains time `s` and of the next two. The
/// last is needed when `s` is just before a boundary, within rounding of it.
pub(crate) fn periods(s: f64, period: f64) -> [f64; 3] {
    let k = math::max((s / period).floor(), 0.0);
    // The first period starts at 0 even if it is infinitely long.
    [k, k + 1.0, k + 2.0].map(|k| if k > 0.0 { k * period } else { 0.0 })
}
