/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Independent sources: what they add to the equations, and when.

use crate::Error;
use sumac_circuit::{Circuit, DeviceId, Options, Wave};
use sumac_device::{SourceStamp, System, UnknownKind};
use sumac_num::real;

/// A value set from outside, reached along a straight line so that the circuit
/// never sees a jump.
#[derive(Clone, Copy, Debug)]
struct Ramp {
    from: f64,
    to: f64,
    start: f64,
    duration: f64,
    /// Slope and swing of the ramp that this one has cut short or follows without a pause, or 0.
    before: (f64, f64),
}

impl Ramp {
    fn fixed(value: f64) -> Ramp {
        Ramp { from: value, to: value, start: 0.0, duration: 0.0, before: (0.0, 0.0) }
    }
    fn end(&self) -> f64 {
        self.start + self.duration
    }
    /// Its slope and its swing.
    fn course(&self) -> (f64, f64) {
        let swing = self.to - self.from;
        (if swing == 0.0 { 0.0 } else { swing / self.duration }, swing.abs())
    }
    /// The time in which the source leaves the line that it was on by one tolerance of the
    /// larger swing, at a corner between these two courses. What moves by less than `least`,
    /// as an unchanged bit of a bus, sets no bound.
    fn departs((slope, swing): (f64, f64), (before, swung): (f64, f64), least: f64, reltol: f64) -> f64 {
        let (bend, swing) = ((slope - before).abs(), swing.max(swung));
        if swing > least && bend > 0.0 { (reltol * swing + least) / bend } else { f64::INFINITY }
    }

    fn at(&self, t: f64) -> f64 {
        if t >= self.end() {
            self.to
        } else {
            self.from + (self.to - self.from) * ((t - self.start) / self.duration).clamp(0.0, 1.0)
        }
    }
    fn slope(&self, t: f64) -> f64 {
        if t > self.start && t < self.start + self.duration { (self.to - self.from) / self.duration } else { 0.0 }
    }
}

struct Input {
    stamp: SourceStamp,
    /// It sets a voltage, not a current.
    volts: bool,
    /// Present for sources controlled from outside.
    ramp: Option<Ramp>,
    /// Replaces the DC value during a sweep.
    swept: Option<f64>,
}

impl Input {
    fn dc(&self) -> f64 {
        self.swept.or(self.ramp.map(|r| r.to)).unwrap_or_else(|| self.stamp.source.dc_value())
    }
    fn at(&self, t: f64) -> f64 {
        self.ramp.map_or_else(|| self.stamp.source.value(t), |r| r.at(t))
    }
}

pub(crate) struct Drive {
    inputs: Vec<Input>,
}

impl Drive {
    pub fn new(sys: &System) -> Drive {
        let input = |s: &SourceStamp| Input {
            stamp: s.clone(),
            volts: s.rows.iter().any(|r| sys.kind(r.0) != UnknownKind::Voltage),
            ramp: match s.source.wave {
                Some(Wave::External { initial }) => Some(Ramp::fixed(initial)),
                _ => None,
            },
            swept: None,
        };
        Drive { inputs: sys.sources.iter().map(input).collect() }
    }

    /// Contributions with every source at its DC value. For a source controlled
    /// from outside that is the value it was last told to take.
    pub fn dc(&self, out: &mut [f64]) {
        self.sum(out, Input::dc);
    }
    /// Contributions at time `t` of a transient analysis.
    pub fn at(&self, t: f64, out: &mut [f64]) {
        self.sum(out, |i| i.at(t));
    }
    /// The value of each source, in the order of the system's: at time `t`, or else for DC
    /// analyses.
    pub fn values(&self, t: Option<f64>) -> Vec<f64> {
        self.inputs.iter().map(|i| t.map_or_else(|| i.dc(), |t| i.at(t))).collect()
    }
    fn sum(&self, out: &mut [f64], value: impl Fn(&Input) -> f64) {
        out.fill(0.0);
        for i in &self.inputs {
            let v = value(i);
            for &(row, weight) in &i.stamp.rows {
                out[row as usize] += weight * v;
            }
        }
        out[0] = 0.0;
    }

    /// How fast the contributions change at time `t`, just after it or just before it. See
    /// [`Wave::slope`].
    pub fn slopes(&self, t: f64, gap: f64, after: bool, out: &mut [f64]) {
        self.sum(out, |i| match (i.ramp, &i.stamp.source.wave) {
            (Some(r), _) => r.slope(if after { t + gap } else { t - gap }),
            (None, Some(w)) => w.slope(t, gap, after),
            (None, None) => 0.0,
        });
    }

    /// Which sources have got to where they stay from just after `t` until `stop`, in the order of the
    /// system's. That is not said of a clock, which has been there before, nor of a source that is
    /// controlled from outside: it may be told to move at any time.
    pub fn resting(&self, t: f64, gap: f64, stop: f64) -> impl Iterator<Item = bool> + '_ {
        self.inputs.iter().map(move |i| match (i.ramp, &i.stamp.source.wave) {
            (Some(_), _) => false,
            (None, Some(w)) => {
                w.stays(t) || !w.repeats(stop) && w.next_corner(t + gap) >= stop && w.slope(t, gap, true) == 0.0 && w.curvature(t + gap) == 0.0
            }
            (None, None) => true,
        })
    }

    /// Earliest corner of any waveform more than `gap` after `t`.
    pub fn next_corner(&self, t: f64, gap: f64) -> f64 {
        let next = |i: &Input| match i.ramp {
            Some(r) => [r.start, r.start + r.duration].into_iter().find(|&c| c > t + gap).unwrap_or(f64::INFINITY),
            None => i.stamp.source.next_corner(t + gap),
        };
        self.inputs.iter().map(next).fold(f64::INFINITY, f64::min)
    }

    /// The longest step from `t`, but at most `dt`, in which no wave leaves the straight line
    /// between its values at the ends by more than `part` of its size. A wave that begins no
    /// more than `gap` after `t` has begun. See [`Wave::curvature`]. One that moves by less in all
    /// than what `opt` calls nothing is a straight line anyway.
    pub fn straight(&self, t: f64, gap: f64, dt: f64, part: f64, opt: &Options) -> f64 {
        let wave = |i: &'_ Input| -> Option<f64> {
            let wave = i.stamp.source.wave.as_ref().filter(|_| i.ramp.is_none())?;
            (wave.swing() > if i.volts { opt.vntol } else { opt.abstol }).then(|| wave.curvature(t + gap))
        };
        let sharpest = self.inputs.iter().filter_map(wave).fold(0.0, f64::max);
        if sharpest * dt * dt <= 8.0 * part {
            dt
        } else {
            (8.0 * part / sharpest).sqrt()
        }
    }

    /// The longest first step from `t` if an external ramp begins or ends there: that in which the
    /// source leaves its old course by one tolerance of its swing. Both stages of a longer one
    /// can land after a fast load has settled. Then they agree on an accurate end, and the line to
    /// it misses the whole bend. Times no more than `gap` apart are one.
    pub fn ramp_step(&self, t: f64, gap: f64, opt: &Options) -> f64 {
        let step = |i: &Input| {
            let r = i.ramp?;
            let least = if i.volts { opt.vntol } else { opt.abstol };
            let at = |corner: f64, now, before| {
                if (corner - t).abs() <= gap { Ramp::departs(now, before, least, opt.reltol) } else { f64::INFINITY }
            };
            Some(at(r.start, r.course(), r.before).min(at(r.end(), (0.0, 0.0), r.course())))
        };
        self.inputs.iter().filter_map(step).fold(f64::INFINITY, f64::min)
    }

    /// Controlled sources have arrived where they were going, and stay there.
    pub fn settle(&mut self) {
        for r in self.inputs.iter_mut().filter_map(|i| i.ramp.as_mut()) {
            *r = Ramp::fixed(r.to);
        }
    }

    /// Let an external source move to `value`, starting at time `t`. Times no more than `gap`
    /// apart are one.
    pub fn set(&mut self, circuit: &Circuit, dev: DeviceId, value: f64, t: f64, gap: f64, duration: f64) -> Result<(), Error> {
        let name = || circuit.devices[dev as usize].name.clone();
        if !(duration > 0.0) || !value.is_finite() {
            return Err(Error::Request(format!("'{}' needs a finite value and a positive ramp time", name())));
        }
        match self.inputs.iter_mut().find(|i| i.stamp.device == dev) {
            Some(Input { ramp: Some(r), .. }) => {
                let before = if t < r.end() && t - r.start <= gap {
                    // Another call in the same instant: the ramp it replaces has never run.
                    r.before
                } else if t - r.end() <= gap {
                    // Even an order to hold the present level makes a corner here. The caller may
                    // compute the end of the last ramp one rounding later than we do.
                    r.course()
                } else {
                    (0.0, 0.0)
                };
                *r = Ramp { from: r.at(t), to: value, start: t, duration, before };
                Ok(())
            }
            _ => Err(Error::Request(format!("'{}' is not an external source", name()))),
        }
    }

    /// Give an external source a value as if it had always had it.
    pub fn preset(&mut self, circuit: &Circuit, dev: DeviceId, value: f64) -> Result<(), Error> {
        self.set(circuit, dev, value, 0.0, 0.0, 1.0)?;
        for i in self.inputs.iter_mut().filter(|i| i.stamp.device == dev) {
            i.ramp = Some(Ramp::fixed(value));
        }
        Ok(())
    }

    /// Fix the DC value of a source, or release it with `None`.
    pub fn sweep(&mut self, circuit: &Circuit, dev: DeviceId, value: Option<f64>) -> Result<(), Error> {
        match self.inputs.iter_mut().find(|i| i.stamp.device == dev) {
            Some(i) => {
                i.swept = value;
                Ok(())
            }
            None => {
                let name = &circuit.devices[dev as usize].name;
                Err(Error::Request(format!("'{name}' is not an independent source")))
            }
        }
    }

    /// Real and imaginary small-signal contributions.
    pub fn ac(&self, re: &mut [f64], im: &mut [f64]) {
        re.fill(0.0);
        im.fill(0.0);
        for i in &self.inputs {
            let s = &i.stamp.source;
            let angle = s.ac_phase * (std::f64::consts::PI / 180.0);
            for &(row, weight) in &i.stamp.rows {
                re[row as usize] += weight * s.ac_mag * real::cos(angle);
                im[row as usize] += weight * s.ac_mag * real::sin(angle);
            }
        }
        re[0] = 0.0;
        im[0] = 0.0;
    }

    /// Equations a source of unit strength contributes to.
    pub fn rows(&self, dev: DeviceId) -> Option<&[(u32, f64)]> {
        self.inputs.iter().find(|i| i.stamp.device == dev).map(|i| &i.stamp.rows[..])
    }
}
