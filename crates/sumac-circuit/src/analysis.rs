/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use crate::{DeviceId, NodeId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Integration {
    Trapezoidal,
    /// Second-order backward differences: damps ringing, slightly less accurate.
    Gear2,
    /// Two stages in every step, the trapezoidal rule and then backward differences:
    /// damps ringing and is as accurate as the trapezoidal rule, for about twice the
    /// work per step.
    TrBdf2,
}

/// Which results have to have the same bits across platforms and thread counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Numeric {
    /// Identical bits on every supported platform, compiler and thread count.
    #[default]
    Strict = 0,
    /// Same-machine deterministic hardware arithmetic with binary64 point acceptance.
    Certified = 1,
}

impl Numeric {
    pub fn as_str(self) -> &'static str {
        match self {
            Numeric::Strict => "strict",
            Numeric::Certified => "certified",
        }
    }
}

/// How much work a transient step does for its end and for currents between its ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Preset {
    /// Four-solve drawn projection and sub-step charge-accounting rows.
    #[default]
    Golden = 0,
    /// Reserved for error-bounded shortcuts that keep drawn projection; runs `Golden` for now.
    Accurate = 1,
    /// Undrawn interior trapezoidal steps with binary64 point acceptance and source-charge bounds.
    Fast = 2,
}

impl Preset {
    pub fn as_str(self) -> &'static str {
        match self {
            Preset::Golden => "golden",
            Preset::Accurate => "accurate",
            Preset::Fast => "fast",
        }
    }
}

/// Solver settings. Defaults follow SPICE where users will expect them to.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// Circuit temperature, Celsius.
    pub temp: f64,
    /// Temperature at which model parameters were extracted, Celsius.
    pub tnom: f64,
    pub reltol: f64,
    /// Absolute tolerance for voltages.
    pub vntol: f64,
    /// Absolute tolerance for currents.
    pub abstol: f64,
    /// Absolute tolerance for charges, coulombs.
    pub chgtol: f64,
    pub gmin: f64,
    /// Local truncation error allowed, as a multiple of the Newton tolerance.
    pub trtol: f64,
    pub method: Integration,
    /// Iteration limits: operating point, DC sweep point, transient step.
    pub itl1: usize,
    pub itl2: usize,
    pub itl4: usize,
    /// Threads to use; 0 picks a number from the machine and the circuit size.
    pub threads: usize,
    /// Seed for Monte Carlo functions in the netlist.
    pub seed: u64,
    /// A resistance from every voltage unknown to ground, those inside devices
    /// included. It makes no noise.
    pub rshunt: Option<f64>,
    /// A capacitance from every node of the circuit to ground.
    pub cshunt: Option<f64>,
    /// Whether an operating point, a small-signal analysis and a transient one ask which
    /// natural frequencies grow: 0 not at all, 1 for a limited work, 2 for whatever it takes.
    pub stability: usize,
    pub numeric: Numeric,
    pub preset: Preset,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            temp: 27.0,
            tnom: 27.0,
            reltol: 1e-3,
            vntol: 1e-6,
            abstol: 1e-12,
            chgtol: 1e-14,
            gmin: 1e-12,
            trtol: 7.0,
            method: Integration::Trapezoidal,
            itl1: 100,
            itl2: 50,
            itl4: 10,
            threads: 0,
            seed: 1,
            rshunt: None,
            cshunt: None,
            stability: 1,
            numeric: Numeric::Strict,
            preset: Preset::Golden,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SweepScale {
    /// `points` spread evenly over the whole range.
    Linear,
    /// `points` in each factor of ten.
    Decade,
    /// `points` in each factor of two.
    Octave,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SweepTarget {
    /// DC value of an independent source.
    Source(DeviceId),
    /// Circuit temperature.
    Temperature,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sweep {
    pub target: SweepTarget,
    pub start: f64,
    pub stop: f64,
    pub step: f64,
}

/// A sweep whose values are listed: chosen ones, or so many for each factor of ten.
#[derive(Clone, Debug, PartialEq)]
pub struct SweepList {
    pub target: SweepTarget,
    pub values: Vec<f64>,
}

/// What a small-signal analysis looks at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    /// The voltage between two nodes.
    Voltage(NodeId, NodeId),
    /// The current through an independent voltage source.
    Current(DeviceId),
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Analysis {
    Op,
    /// The first sweep is the innermost loop.
    Dc { sweeps: Vec<Sweep> },
    /// The same over listed values.
    DcList { sweeps: Vec<SweepList> },
    Ac { scale: SweepScale, points: usize, start: f64, stop: f64 },
    /// Noise at the voltage `output.0 - output.1`, also referred to the
    /// independent source `input`.
    Noise { output: (NodeId, NodeId), input: DeviceId, scale: SweepScale, points: usize, start: f64, stop: f64 },
    /// How `output` follows the DC value of the independent source `input` around the operating
    /// point, and the resistances at both.
    Tf { output: Output, input: DeviceId },
    /// How `output` follows the value of every resistor and independent source at the operating
    /// point, or, over the frequencies of `ac`, the value of capacitors and inductors as well.
    Sens { output: Output, ac: Option<(SweepScale, usize, f64, f64)> },
    /// The poles and the zeros, if they are asked for, of the way from the voltage between two nodes
    /// (`volts`) or a current into the first of them to the voltage between two others.
    Pz { input: (NodeId, NodeId), output: (NodeId, NodeId), volts: bool, poles: bool, zeros: bool },
    Tran {
        /// The step at which results are to be printed; 0 if none was given.
        step: f64,
        stop: f64,
        /// Nothing is recorded before this time.
        start: f64,
        max_step: Option<f64>,
        /// Skip the operating point and start from the initial conditions.
        uic: bool,
    },
}

/// The longest step of a transient analysis if nothing shorter is asked for: SPICE takes at
/// least 50.
pub fn longest_step(start: f64, stop: f64) -> f64 {
    (stop - start) / 50.0
}
