/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Switches controlled by a voltage or by a current.
//!
//! A switch is one of two resistances. It closes when the control rises above
//! `threshold + hysteresis` and opens when it falls below `threshold -
//! hysteresis`; in between it stays as it is. With a negative hysteresis it is
//! the other way round: it changes as soon as the control enters the band
//! between the two and then stays that way inside it.
//!
//! During Newton's iterations the state tried last is kept as limiting state.
//! A switch is thrown by solutions only: the predicted voltages that begin a
//! time step leave it alone, and every change asks for another iteration, so
//! that no solution is accepted which would have thrown it differently.
//!
//! The switches of PSpice, `vswitch` and `iswitch`, have no state. Between the
//! two values of the control at which they are off and on, their resistance goes
//! smoothly from the one to the other: see [`Law`].

use crate::card::constants::{CELSIUS, K};
use crate::card::{multiplier, positive, Cards, Names};
use crate::{branch_current, error, only};
use sumac_circuit::{Circuit, DeviceId, Kind, ModelKind};
use sumac_device::{
    first_change, BuildError, DeviceBatch, DeviceBuilder, EvalCx, EvalFlags, EvalOut, Jumps, Limiting, NoiseSource,
    Paths, Rule, System, Topology, Unknown, Unnoticed, GROUND_UNKNOWN,
};
use sumac_num::real;
use std::ops::Range;

pub(crate) const BY_VOLTAGE: Names = Names {
    kinds: &[ModelKind::Sw],
    what: "voltage-controlled switch",
    known: &["vt", "vh", "ron", "roff"],
    aliases: &[],
    unsupported: &[],
    ignored: &[],
};

pub(crate) const BY_CURRENT: Names = Names {
    kinds: &[ModelKind::Csw],
    what: "current-controlled switch",
    known: &["it", "ih", "ron", "roff"],
    aliases: &[],
    unsupported: &[],
    ignored: &[],
};

pub(crate) const SMOOTH_BY_VOLTAGE: Names = Names {
    kinds: &[ModelKind::Vswitch],
    what: "voltage-controlled switch",
    known: &["von", "voff", "ron", "roff"],
    aliases: &[],
    unsupported: &[],
    ignored: &[],
};

pub(crate) const SMOOTH_BY_CURRENT: Names = Names {
    kinds: &[ModelKind::Iswitch],
    what: "current-controlled switch",
    known: &["ion", "ioff", "ron", "roff"],
    aliases: &[],
    unsupported: &[],
    ignored: &[],
};

/// Builder for all kinds of switches.
pub struct Switch;

impl DeviceBuilder for Switch {
    fn claims(&self, circuit: &Circuit, dev: DeviceId) -> bool {
        circuit.devices[dev as usize].kind == Kind::Switch
    }

    fn build(&self, circuit: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        let mut by_voltage = Cards::new(circuit, &BY_VOLTAGE);
        let mut by_current = Cards::new(circuit, &BY_CURRENT);
        let mut smooth = Smooth::new(circuit);
        let (mut devices, mut index, mut contacts) = (Vec::new(), Vec::new(), Vec::new());
        for &device in devs {
            let d = &circuit.devices[device as usize];
            if smooth.take(circuit, device, sys)? {
                continue;
            }
            only(d, &["on", "m"])?;
            let m = multiplier(d)?;
            let (card, control, threshold, hysteresis, overshoot) = match (d.nodes.len(), d.controls.as_slice()) {
                (4, []) => (by_voltage.of(d)?, [d.nodes[2], d.nodes[3]], "vt", "vh", 0.05),
                (2, &[source]) => {
                    let current = branch_current(circuit, d, source, sys)?;
                    (by_current.of(d)?, [current, GROUND_UNKNOWN], "it", "ih", 5e-5)
                }
                _ => return Err(error(d, "needs either 4 nodes or 2 nodes and a controlling source")),
            };
            if m == 0.0 {
                continue;
            }
            // Unless the card says otherwise, an open switch still conducts as
            // much as a junction does.
            let open = match card.get("roff") {
                Some(_) => 1.0 / positive(d, card, "roff", 0.0)?,
                None => circuit.options.gmin,
            };
            devices.push(device);
            index.extend([d.nodes[0], d.nodes[1], control[0], control[1]]);
            contacts.push(Contact {
                threshold: card.or(threshold, 0.0),
                hysteresis: card.or(hysteresis, 0.0),
                initially: d.params.get("on").map(|on| on != 0.0),
                closed: m / positive(d, card, "ron", 1.0)?,
                open: m * open,
                overshoot,
                four_kt: 4.0 * K * (circuit.options.temp + CELSIUS),
            });
        }
        smooth.finish(sys);
        if devices.is_empty() {
            return Ok(());
        }
        let topology = Topology {
            devices,
            n_local: 4,
            n_private: 0,
            index,
            jacobian: vec![(0, 0), (0, 1), (1, 0), (1, 1)],
            block: 1,
            n_limit: 1,
            n_memory: 1,
            cost_ns: 5.0,
        };
        sys.batches.push(Box::new(Switches { topology, contacts }));
        Ok(())
    }
}

// What a switch remembers. Zero, at the start of an analysis, is nothing.
const OPEN: f64 = 1.0;
const CLOSED: f64 = 2.0;
const OPEN_IN_BAND: f64 = 3.0;
const CLOSED_IN_BAND: f64 = 4.0;

fn is_closed(state: f64) -> bool {
    state == CLOSED || state == CLOSED_IN_BAND
}

struct Contact {
    threshold: f64,
    hysteresis: f64,
    /// Whether it is closed when an analysis starts inside the band, if the
    /// netlist says so.
    initially: Option<bool>,
    /// Conductances.
    closed: f64,
    open: f64,
    /// How far the control may go beyond a threshold in one time step.
    overshoot: f64,
    four_kt: f64,
}

impl Contact {
    /// Limits of the band.
    fn band(&self) -> (f64, f64) {
        (self.threshold - self.hysteresis.abs(), self.threshold + self.hysteresis.abs())
    }

    fn state(&self, before: f64, control: f64) -> f64 {
        let (low, high) = self.band();
        if control > high {
            return CLOSED;
        }
        if control < low {
            return OPEN;
        }
        let closed = if self.hysteresis > 0.0 {
            match before {
                OPEN | OPEN_IN_BAND => false,
                CLOSED | CLOSED_IN_BAND => true,
                _ => self.initially.unwrap_or(false),
            }
        } else {
            match before {
                OPEN | CLOSED_IN_BAND => true,
                CLOSED | OPEN_IN_BAND => false,
                // As if it had been open before.
                _ => self.initially.unwrap_or(true),
            }
        };
        if closed {
            CLOSED_IN_BAND
        } else {
            OPEN_IN_BAND
        }
    }

    fn conductance(&self, state: f64) -> f64 {
        if is_closed(state) {
            self.closed
        } else {
            self.open
        }
    }

    /// The value of the control at which the switch will change if the control
    /// keeps its direction.
    fn next_change(&self, state: f64, rising: bool) -> Option<f64> {
        let (low, high) = self.band();
        match (rising, state) {
            (true, OPEN) => Some(if self.hysteresis > 0.0 { high } else { low }),
            (true, OPEN_IN_BAND) => Some(high),
            (false, CLOSED) => Some(if self.hysteresis > 0.0 { low } else { high }),
            (false, CLOSED_IN_BAND) => Some(low),
            _ => None,
        }
    }
}

struct Switches {
    topology: Topology,
    contacts: Vec<Contact>,
}

impl Switches {
    /// Voltage across switch `i`, and its control.
    fn inputs(&self, x: &[f64], i: usize) -> (f64, f64) {
        let u: [f64; 4] = std::array::from_fn(|k| x[self.topology.index[4 * i + k] as usize]);
        (u[0] - u[1], u[2] - u[3])
    }

    /// Write down what switch `i`, in this state, does at `v` volts.
    fn output(&self, cx: &EvalCx<'_>, i: usize, slot: usize, state: f64, v: f64, out: &mut EvalOut<'_>) {
        let g = self.contacts[i].conductance(state);
        out.f[4 * slot..][..4].copy_from_slice(&[g * v, -g * v, 0.0, 0.0]);
        if cx.derivatives {
            out.j[4 * slot..][..4].copy_from_slice(&[g, -g, -g, g]);
        }
        if cx.charges {
            out.q[4 * slot..][..4].fill(0.0);
            if cx.derivatives {
                out.jc[4 * slot..][..4].fill(0.0);
            }
        }
    }
}

impl DeviceBatch for Switches {
    fn topology(&self) -> &Topology {
        &self.topology
    }

    fn stores_anything(&self) -> bool {
        false
    }

    fn eval(&self, cx: &EvalCx<'_>, blocks: Range<usize>, mut out: EvalOut<'_>) -> EvalFlags {
        let mut limited = false;
        for (slot, i) in blocks.enumerate() {
            let (v, control) = self.inputs(cx.x, i);
            let contact = &self.contacts[i];
            let (accepted, tried) = (out.memory[slot], out.limit[slot]);
            let state = match cx.limiting {
                // These voltages are a prediction. Whatever a solution says is
                // found out in the next iteration.
                Limiting::Adopt if accepted != 0.0 => {
                    limited = true;
                    accepted
                }
                Limiting::On => {
                    // Once thrown, stay thrown inside the band. A switch whose
                    // own change moves its control back would flip for ever.
                    let latched = accepted != 0.0 && contact.hysteresis > 0.0;
                    let state = contact.state(if latched { tried } else { accepted }, control);
                    limited |= is_closed(state) != is_closed(tried);
                    state
                }
                _ => contact.state(accepted, control),
            };
            if cx.limiting != Limiting::Off {
                out.limit[slot] = state;
            }
            out.new_memory[slot] = state;
            self.output(cx, i, slot, state, v, &mut out);
        }
        EvalFlags { limited }
    }

    fn never_stores(&self, _: usize) -> bool {
        true
    }

    fn jumps(&self) -> Jumps {
        Jumps::Always
    }

    /// Open or closed, it is a resistor.
    fn bend(&self, _: usize) -> f64 {
        f64::INFINITY
    }

    fn eval_held(&self, cx: &EvalCx<'_>, blocks: Range<usize>, mut out: EvalOut<'_>) -> EvalFlags {
        for (slot, i) in blocks.enumerate() {
            let (v, control) = self.inputs(cx.x, i);
            let held = out.memory[slot];
            let asked = self.contacts[i].state(held, control);
            out.new_memory[slot] = asked;
            self.output(cx, i, slot, if held == 0.0 { asked } else { held }, v, &mut out);
        }
        EvalFlags::default()
    }

    fn first_jump(
        &self,
        at: &dyn Fn(Unknown, f64) -> f64,
        from: f64,
        to: f64,
        memory: &[f64],
        _size: Option<Unnoticed<'_>>,
    ) -> Option<f64> {
        let mut first = None;
        for ((contact, &held), nodes) in self.contacts.iter().zip(memory).zip(self.topology.index.chunks_exact(4)) {
            let thrown = |t: f64| is_closed(contact.state(held, at(nodes[2], t) - at(nodes[3], t))) != is_closed(held);
            first = first_change(from, first.unwrap_or(to), thrown).or(first);
        }
        first
    }

    /// ngspice's rule: cover three quarters of the way to the next threshold in
    /// a step, or go beyond it by little.
    fn step_limit(&self, x: &[f64], x_before: &[f64], dt: f64, memory: &[f64]) -> f64 {
        let mut limit = f64::INFINITY;
        for (i, contact) in self.contacts.iter().enumerate() {
            let (now, before) = (self.inputs(x, i).1, self.inputs(x_before, i).1);
            let change = now - before;
            if let Some(threshold) = contact.next_change(memory[i], change > 0.0) {
                let distance = (threshold - now) * change.signum();
                if distance >= 0.0 && change != 0.0 {
                    limit = limit.min((0.75 * distance + contact.overshoot) / change.abs() * dt);
                }
            }
        }
        limit
    }

    /// Noise analysis starts from an operating point of its own, where there is
    /// nothing to remember.
    fn noise(&self, cx: &EvalCx<'_>, instance: usize, out: &mut Vec<NoiseSource>) {
        let contact = &self.contacts[instance];
        let g = contact.conductance(contact.state(0.0, self.inputs(cx.x, instance).1));
        out.push(NoiseSource {
            from: 0,
            to: 1,
            white: contact.four_kt * g,
            flicker: 0.0,
            exponent: 1.0,
            label: "thermal",
        });
    }

    /// The control carries nothing.
    fn paths(&self) -> Paths {
        Paths::joined(Rule::Contact, 4, [(0, 1)], [])
    }
}

/// How the resistance of a `vswitch` or an `iswitch` follows its control `c`:
///
/// ```text
/// x = (c - (on + off) / 2) / (on - off), at least -1/2 and at most 1/2
/// ln R = ln sqrt(ron roff) + ln(ron / roff) (3 x / 2 - 2 x^3)
/// ```
///
/// That is the law of the PSpice reference, for both kinds. ngspice 47 has it in its code
/// model `pswitch`, for voltages; see `THIRD-PARTY.md`. The slope is 0 at both ends, so the
/// resistance has no kink there, and it does not matter whether `on` is above `off`.
#[derive(Clone, Copy)]
struct Law {
    /// Half-way between the two values of the control, and one over their distance.
    middle: f64,
    per: f64,
    /// `ln sqrt(ron roff)` and `ln(ron / roff)`.
    ln_mean: f64,
    ln_ratio: f64,
    copies: f64,
}

impl Law {
    /// The conductance of all copies and how it changes with the control.
    fn at(&self, control: f64) -> (f64, f64) {
        let x = ((control - self.middle) * self.per).clamp(-0.5, 0.5);
        let g = self.copies * real::exp(-(self.ln_mean + self.ln_ratio * (x * (1.5 - 2.0 * x * x))));
        (g, -g * self.ln_ratio * (1.5 - 6.0 * x * x) * self.per)
    }
}

/// Reads the switches with a smooth law among the devices, and then becomes their batch.
struct Smooth<'a> {
    by_voltage: Cards<'a>,
    by_current: Cards<'a>,
    devices: Vec<DeviceId>,
    index: Vec<Unknown>,
    laws: Vec<Law>,
    four_kt: f64,
}

impl<'a> Smooth<'a> {
    fn new(circuit: &'a Circuit) -> Smooth<'a> {
        Smooth {
            by_voltage: Cards::new(circuit, &SMOOTH_BY_VOLTAGE),
            by_current: Cards::new(circuit, &SMOOTH_BY_CURRENT),
            devices: Vec::new(),
            index: Vec::new(),
            laws: Vec::new(),
            four_kt: 4.0 * K * (circuit.options.temp + CELSIUS),
        }
    }

    /// `false` if the switch is one with a threshold.
    fn take(&mut self, circuit: &Circuit, device: DeviceId, sys: &mut System) -> Result<bool, BuildError> {
        let d = &circuit.devices[device as usize];
        let kind = d.model.and_then(|m| circuit.models.get(m as usize)).map(|card| card.kind);
        if !matches!(kind, Some(ModelKind::Vswitch | ModelKind::Iswitch)) {
            return Ok(false);
        }
        only(d, &["m"])?;
        let m = multiplier(d)?;
        // The defaults are those of the PSpice reference: 1 V and 0 V, 1 mA and 0 A.
        let (card, control, [on, off], default, words) = match (d.nodes.len(), d.controls.as_slice()) {
            (4, []) => (self.by_voltage.of(d)?, [d.nodes[2], d.nodes[3]], ["von", "voff"], 1.0, ("V", "vswitch", "sw", "vt")),
            (2, &[source]) => {
                let current = branch_current(circuit, d, source, sys)?;
                (self.by_current.of(d)?, [current, GROUND_UNKNOWN], ["ion", "ioff"], 1e-3, ("A", "iswitch", "csw", "it"))
            }
            _ => return Err(error(d, "needs either 4 nodes or 2 nodes and a controlling source")),
        };
        let (at_on, at_off) = (card.or(on, default), card.or(off, 0.0));
        // From PSpice's reference, too: 1 ohm and 1 megohm.
        let (closed, open) = (positive(d, card, "ron", 1.0)?, positive(d, card, "roff", 1e6)?);
        if at_on == at_off {
            let (unit, kind, other, threshold) = words;
            return Err(error(
                d,
                format!(
                    "model '{}': '{on}' and '{off}' are both {at_on} {unit}; a switch of type '{kind}' needs two \
                     different values (for a threshold use type '{other}' with '{threshold}')",
                    card.name
                ),
            ));
        }
        if m == 0.0 {
            return Ok(true);
        }
        let (ln_closed, ln_open) = (real::ln(closed), real::ln(open));
        self.devices.push(device);
        self.index.extend([d.nodes[0], d.nodes[1], control[0], control[1]]);
        self.laws.push(Law {
            middle: 0.5 * at_on + 0.5 * at_off,
            per: 1.0 / (at_on - at_off),
            ln_mean: 0.5 * (ln_closed + ln_open),
            ln_ratio: ln_closed - ln_open,
            copies: m,
        });
        Ok(true)
    }

    fn finish(self, sys: &mut System) {
        if self.devices.is_empty() {
            return;
        }
        let topology = Topology {
            devices: self.devices,
            n_local: 4,
            n_private: 0,
            index: self.index,
            jacobian: vec![(0, 0), (0, 1), (0, 2), (0, 3), (1, 0), (1, 1), (1, 2), (1, 3)],
            block: 1,
            n_limit: 0,
            n_memory: 0,
            cost_ns: 20.0,
        };
        sys.batches.push(Box::new(SmoothSwitches { topology, laws: self.laws, four_kt: self.four_kt }));
    }
}

/// Resistors whose value follows a voltage or a current. The control carries nothing.
///
/// They do not say how fast they bend: with a large voltage across them a small change of the
/// control can be the larger part of what they do, and that depends on the circuit. Newton's
/// method judges them by their derivatives, as it does an expression.
struct SmoothSwitches {
    topology: Topology,
    laws: Vec<Law>,
    four_kt: f64,
}

impl SmoothSwitches {
    fn inputs(&self, x: &[f64], i: usize) -> (f64, f64) {
        let u: [f64; 4] = std::array::from_fn(|k| x[self.topology.index[4 * i + k] as usize]);
        (u[0] - u[1], u[2] - u[3])
    }
}

impl DeviceBatch for SmoothSwitches {
    fn topology(&self) -> &Topology {
        &self.topology
    }

    fn stores_anything(&self) -> bool {
        false
    }

    fn eval(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        for (slot, i) in blocks.enumerate() {
            let (v, control) = self.inputs(cx.x, i);
            let (g, slope) = self.laws[i].at(control);
            out.f[4 * slot..][..4].copy_from_slice(&[g * v, -g * v, 0.0, 0.0]);
            if cx.derivatives {
                let s = slope * v;
                out.j[8 * slot..][..8].copy_from_slice(&[g, -g, s, -s, -g, g, -s, s]);
            }
            if cx.charges {
                out.q[4 * slot..][..4].fill(0.0);
                if cx.derivatives {
                    out.jc[8 * slot..][..8].fill(0.0);
                }
            }
        }
        EvalFlags::default()
    }

    fn depends_on_x_only(&self) -> bool {
        true
    }

    fn noise(&self, cx: &EvalCx<'_>, instance: usize, out: &mut Vec<NoiseSource>) {
        let (g, _) = self.laws[instance].at(self.inputs(cx.x, instance).1);
        out.push(NoiseSource { from: 0, to: 1, white: self.four_kt * g, flicker: 0.0, exponent: 1.0, label: "thermal" });
    }

    fn paths(&self) -> Paths {
        Paths::joined(Rule::Contact, 4, [(0, 1)], [])
    }
}
