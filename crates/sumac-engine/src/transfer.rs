/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What `.tf` asks for: how an output follows the DC value of a source, and the resistances that
//! both see.

use crate::ac::SmallSignal;
use crate::equations::Equations;
use crate::op::Laws;
use crate::open::Law;
use crate::solver::describe;
use crate::steady::Purpose;
use crate::{Core, Error, Simulator, Stats};
use sumac_circuit::{DeviceId, Kind, NodeId, Output};
use sumac_device::Unknown;
use sumac_num::C64;

/// A current that is a difference of others is nothing but their rounding if it is below this part
/// of them: a few units in the last place.
const ROUNDING: f64 = 8.0 * f64::EPSILON;
/// Conductance that holds an integral in the slopes. What is integrated flows through it, and that
/// may be the 1e10 rad/s of an oscillator: with 1e30 S less is left of it than rounding leaves.
const HOLD_INTEGRAL: f64 = 1e30;

/// What [`Simulator::transfer`] finds. A resistance is infinite where no current flows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transfer {
    /// Change of the output for each volt or ampere of the source.
    pub gain: f64,
    /// Change of the source's voltage for each ampere that it sends into the circuit, in ohms.
    pub input: f64,
    /// The same for a current between the two nodes of the output, or between those of the voltage
    /// source whose current is the output, with that source taken out.
    pub output: f64,
}

/// A voltage or a current as a sum of unknowns.
pub(crate) type Sum = Vec<(Unknown, f64)>;

fn value(of: &Sum, x: &[C64]) -> f64 {
    of.iter().map(|&(u, w)| w * x[u as usize].re).sum()
}

/// A source or the output, as something to drive and something to look at.
enum Port {
    /// Between two nodes, driven by a current into the first.
    Nodes(Unknown, Unknown),
    /// The current of a voltage source, driven by its voltage.
    Source(Unknown),
}

impl Port {
    fn seen(&self) -> Sum {
        match *self {
            Port::Nodes(a, b) => vec![(a, 1.0), (b, -1.0)],
            Port::Source(i) => vec![(i, 1.0)],
        }
    }
    /// Contributions to the equations of one ampere or one volt.
    fn driven(&self, n: usize) -> Vec<f64> {
        let mut b = vec![0.0; n];
        match *self {
            Port::Nodes(a, c) => {
                b[a as usize] -= 1.0;
                b[c as usize] += 1.0;
            }
            Port::Source(i) => b[i as usize] = -1.0,
        }
        b[0] = 0.0;
        b
    }
    /// The resistance here, from the answer `x` to what drives it.
    fn resistance(&self, s: &SmallSignal, eq: &Equations, x: &[C64]) -> f64 {
        match *self {
            Port::Nodes(..) => value(&self.seen(), x),
            Port::Source(i) => {
                // It leaves the source at its positive end.
                let current = -x[i as usize].re;
                if current.abs() <= ROUNDING * s.others(eq, i, x) { f64::INFINITY } else { 1.0 / current }
            }
        }
    }
}

impl Simulator {
    /// The sum of unknowns that an output is.
    pub(crate) fn output(&self, output: Output) -> Result<Sum, Error> {
        Ok(self.port(output)?.seen())
    }

    fn port(&self, output: Output) -> Result<Port, Error> {
        match output {
            Output::Voltage(a, b) => Ok(Port::Nodes(a, b)),
            Output::Current(dev) => match (self.circuit.devices[dev as usize].kind, self.branch(dev)) {
                (Kind::VSource, Some(i)) => Ok(Port::Source(i)),
                _ => Err(Error::Request(format!("'{}' is not an independent voltage source", self.circuit.devices[dev as usize].name))),
            },
        }
    }

    /// How `output` follows the DC value of the independent source `input` around the operating
    /// point, and the resistances at both. A resistance that is given for small signals only does
    /// not count here: this is the slope of a DC sweep.
    pub fn transfer(&mut self, output: Output, input: DeviceId) -> Result<Transfer, Error> {
        let device = &self.circuit.devices[input as usize];
        let (from, copies) = match (device.kind, self.core.drive.rows(input)) {
            (Kind::VSource, Some(&[(i, _)])) => (Port::Source(i), 1.0),
            // Current enters the circuit at its second node.
            (Kind::ISource, Some(&[(p, m), (n, _)])) => (Port::Nodes(n, p), m),
            _ => return Err(Error::Request(format!("'{}' is not an independent source", device.name))),
        };
        let to = self.port(output)?;
        self.solve_dc(Purpose::SmallSignals)?;
        self.accepts_noise_input(input)?;
        self.look_at_the_operating_point(true)?;
        self.look_at_held_integrals("tf");
        let n = self.core.eq.len();
        let mut s = at_rest(&mut self.core, &self.x, self.dc.laws.as_ref(), &self.kept)?;
        let (eq, stats) = (&self.core.eq, &mut self.core.stats);
        let mut y = vec![C64::ZERO; n];
        for port in [&to, &from] {
            s.reached_by(&port.seen(), &mut y, stats);
            if let Some(law) = s.level_counts(eq, &y) {
                return Err(open(eq, law));
            }
        }
        let mut x = vec![C64::ZERO; n];
        let mut answer = |s: &mut SmallSignal, port: &Port, stats: &mut Stats| match s.steady(eq, &port.driven(n), &mut x, stats)? {
            Some(law) => Err(open(eq, law)),
            None => Ok((value(&to.seen(), &x), port.resistance(s, eq, &x))),
        };
        let (gain, input) = answer(&mut s, &from, stats)?;
        let (_, output) = answer(&mut s, &to, stats)?;
        Ok(Transfer { gain: gain * copies, input, output })
    }
}

/// The slopes at the DC solution `x`, ready to be solved for direct currents. `kept` are
/// the integrals that the solution holds at zero.
pub(crate) fn at_rest<'a>(core: &mut Core, x: &[f64], laws: Option<&'a Laws>, kept: &[(NodeId, f64)]) -> Result<SmallSignal<'a>, Error> {
    let mut drive = vec![0.0; core.eq.len()];
    core.drive.dc(&mut drive);
    let mut s = SmallSignal::of_the_state(core, x, &drive, laws);
    kept.iter().for_each(|&(node, _)| s.hold(&core.eq, node, HOLD_INTEGRAL));
    s.set_frequency(&core.eq, 0.0)?;
    Ok(s)
}

fn open(eq: &Equations, law: &Law) -> Error {
    Error::Request(format!("'.tf': direct current leaves the level of {} open, so no transfer function is given", describe(&eq.sys, law.row)))
}
