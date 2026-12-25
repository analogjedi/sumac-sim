/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Independent sources: what they add to the equations, and when.

use crate::Error;
use sumac_circuit::{Circuit, DeviceId, Wave};
use sumac_device::{SourceStamp, System};

/// A value set from outside, reached along a straight line so that the circuit
/// never sees a jump.
#[derive(Clone, Copy, Debug)]
struct Ramp {
    from: f64,
    to: f64,
    start: f64,
    duration: f64,
}

impl Ramp {
    fn at(&self, t: f64) -> f64 {
        if t >= self.start + self.duration {
            self.to
        } else {
            self.from + (self.to - self.from) * ((t - self.start) / self.duration).clamp(0.0, 1.0)
        }
    }
}

struct Input {
    stamp: SourceStamp,
    /// Present for sources controlled from outside.
    ramp: Option<Ramp>,
    /// Replaces the DC value during a sweep.
    swept: Option<f64>,
}

pub(crate) struct Drive {
    inputs: Vec<Input>,
}

impl Drive {
    pub fn new(sys: &System) -> Drive {
        let input = |s: &SourceStamp| Input {
            stamp: s.clone(),
            ramp: match s.source.wave {
                Some(Wave::External { initial }) => Some(Ramp { from: initial, to: initial, start: 0.0, duration: 0.0 }),
                _ => None,
            },
            swept: None,
        };
        Drive { inputs: sys.sources.iter().map(input).collect() }
    }

    /// Contributions with every source at its DC value. For a source controlled
    /// from outside that is the value it was last told to take.
    pub fn dc(&self, out: &mut [f64]) {
        self.sum(out, |i| i.swept.or(i.ramp.map(|r| r.to)).unwrap_or_else(|| i.stamp.source.dc_value()));
    }
    /// Contributions at time `t` of a transient analysis.
    pub fn at(&self, t: f64, out: &mut [f64]) {
        self.sum(out, |i| i.ramp.map_or_else(|| i.stamp.source.value(t), |r| r.at(t)));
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

    /// Earliest corner of any waveform more than `gap` after `t`.
    pub fn next_corner(&self, t: f64, gap: f64) -> f64 {
        let next = |i: &Input| match i.ramp {
            Some(r) => [r.start, r.start + r.duration].into_iter().find(|&c| c > t + gap).unwrap_or(f64::INFINITY),
            None => i.stamp.source.next_corner(t + gap),
        };
        self.inputs.iter().map(next).fold(f64::INFINITY, f64::min)
    }

    /// Controlled sources have arrived where they were going, and stay there.
    pub fn settle(&mut self) {
        for r in self.inputs.iter_mut().filter_map(|i| i.ramp.as_mut()) {
            *r = Ramp { from: r.to, to: r.to, start: 0.0, duration: 0.0 };
        }
    }

    /// Let an external source move to `value`, starting at time `t`.
    pub fn set(&mut self, circuit: &Circuit, dev: DeviceId, value: f64, t: f64, duration: f64) -> Result<(), Error> {
        let name = || circuit.devices[dev as usize].name.clone();
        if !(duration > 0.0) || !value.is_finite() {
            return Err(Error::Request(format!("'{}' needs a finite value and a positive ramp time", name())));
        }
        match self.inputs.iter_mut().find(|i| i.stamp.device == dev) {
            Some(Input { ramp: Some(r), .. }) => {
                *r = Ramp { from: r.at(t), to: value, start: t, duration };
                Ok(())
            }
            _ => Err(Error::Request(format!("'{}' is not an external source", name()))),
        }
    }

    /// Give an external source a value as if it had always had it.
    pub fn preset(&mut self, circuit: &Circuit, dev: DeviceId, value: f64) -> Result<(), Error> {
        self.set(circuit, dev, value, 0.0, 1.0)?;
        for i in self.inputs.iter_mut().filter(|i| i.stamp.device == dev) {
            i.ramp = Some(Ramp { from: value, to: value, start: 0.0, duration: 0.0 });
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
            let angle = s.ac_phase.to_radians();
            for &(row, weight) in &i.stamp.rows {
                re[row as usize] += weight * s.ac_mag * angle.cos();
                im[row as usize] += weight * s.ac_mag * angle.sin();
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
