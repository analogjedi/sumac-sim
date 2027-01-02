/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Names of signals, and which unknowns a circuit asks to record.

use crate::{Error, Signal, Unit};
use sumac_circuit::{Circuit, DeviceId, Kind, Save};
use sumac_device::{System, Unknown, UnknownKind};
use sumac_engine::{Internals, Simulator};
use sumac_netlist::takes_a_meter;

/// The name ngspice gives a device: inside a subcircuit it starts with the
/// element letter, `v.x1.v1`.
fn device_name(device: &str) -> String {
    match device.rsplit_once('.') {
        Some((_, leaf)) if !leaf.is_empty() => {
            format!("{}.{device}", &leaf[..leaf.chars().next().map_or(0, char::len_utf8)])
        }
        _ => device.into(),
    }
}

pub(crate) fn current_name(device: &str) -> String {
    format!("i({})", device_name(device))
}

/// Signal for an internal value, named as in a raw file of ngspice:
/// `i(@m.x1.m1[id])`, `v(@m.x1.m1[vth])`, `@m.x1.m1[gm]`.
pub(crate) fn internal_signal(device: &str, what: &str) -> Signal {
    let name = format!("@{}[{what}]", device_name(device));
    match what.as_bytes().first() {
        Some(b'i') => Signal::new(format!("i({name})"), Unit::Ampere),
        Some(b'v') => Signal::new(format!("v({name})"), Unit::Volt),
        _ => Signal::new(name, Unit::None),
    }
}

/// Signal for one unknown of the equations.
pub(crate) fn signal(sys: &System, u: Unknown) -> Signal {
    match sys.kind(u) {
        UnknownKind::Voltage => Signal::new(format!("v({})", sys.name(u)), Unit::Volt),
        UnknownKind::Current => Signal::new(current_name(sys.name(u).trim_end_matches("#branch")), Unit::Ampere),
    }
}

/// Find a name the way a user would type it.
pub(crate) fn find<'a>(names: impl Iterator<Item = &'a str> + Clone, wanted: &str) -> Option<usize> {
    let wanted = wanted.to_ascii_lowercase();
    let exact = |w: &str| names.clone().position(|n| n.eq_ignore_ascii_case(w));
    if let Some(k) = exact(&wanted) {
        return Some(k);
    }
    if let Some(device) = wanted.strip_prefix("i(").and_then(|w| w.strip_suffix(')')) {
        return exact(&current_name(device));
    }
    if wanted.starts_with('@') {
        return exact(&format!("i({wanted})")).or_else(|| exact(&format!("v({wanted})")));
    }
    exact(&format!("v({wanted})"))
}

/// How a recorded signal maps to a source current for `source_charges` in `--stats`.
#[derive(Clone, Copy, Debug)]
pub(crate) enum RecordedSource {
    /// Voltage-imposing source branch unknown (`V`, `E`, `H` or behavioural voltage source).
    Branch(Unknown),
    /// Directly recorded behavioural current source (`@b[i]`, where `F = I` and `r = 0`).
    CurrentDevice(DeviceId),
}

/// What a circuit asks to record.
pub(crate) struct Record {
    pub signals: Vec<Signal>,
    unknowns: Vec<Unknown>,
    /// These follow the unknowns.
    internals: Internals,
    internal_devices: Vec<(DeviceId, String)>,
}

impl Record {
    /// What `.save` lists, or else all node voltages and all branch currents.
    pub fn new(sim: &Simulator) -> Result<Record, Error> {
        let (circuit, sys) = (sim.circuit(), sim.system());
        let unknowns = saved(circuit, sys)?;
        let mut signals: Vec<Signal> = unknowns.iter().map(|&u| signal(sys, u)).collect();
        let mut internals = Vec::new();
        let mut internal_devices = Vec::new();
        for save in &circuit.saves {
            let Save::Internal(dev, what) = save else { continue };
            let name = circuit.devices.get(*dev as usize).map_or("?", |d| d.name.as_str());
            internals.push(sim.internal(*dev, what).ok_or_else(|| {
                // `@name[i]` is an unknown or is measured, so the device may not list it itself.
                let mut names = sim.internal_names(*dev).to_vec();
                let kind = circuit.devices.get(*dev as usize).map(|d| d.kind);
                let has_current = sys.branch.contains_key(dev) || kind.is_some_and(|k| takes_a_meter(k, "i"));
                if has_current && what != "i" && !names.contains(&"i") {
                    names.push("i");
                }
                let known = match &names[..] {
                    [] => "it has no internal values".into(),
                    names => format!("it has no value of that name, but {}", names.join(", ")),
                };
                Error::unsupported(format!("cannot save '{what}' of '{name}': {known}"))
            })?);
            internal_devices.push((*dev, what.clone()));
            signals.push(internal_signal(name, what));
        }
        Ok(Record { signals, unknowns, internals: internals.into_iter().collect(), internal_devices })
    }

    /// Append the values at the solution `x` to `row`.
    pub fn read(&self, sim: &Simulator, x: &[f64], time: f64, row: &mut Vec<f64>) {
        row.extend(self.unknowns.iter().map(|&u| x[u as usize]));
        sim.internals(&self.internals, x, time, |v| row.push(v));
    }

    pub fn unknowns(&self) -> &[Unknown] {
        &self.unknowns
    }

    /// The internal values at the operating point `x`.
    pub fn internals_at(&self, sim: &Simulator, x: &[f64]) -> Vec<f64> {
        let mut values = Vec::with_capacity(self.internals.len());
        sim.internals(&self.internals, x, 0.0, |v| values.push(v));
        values
    }

    pub fn has_internals(&self) -> bool {
        !self.internals.is_empty()
    }

    /// Recorded source currents `(column_in_values, signal_name, kind)` in signal order.
    /// Column `0` in `values` is `time`, so signal `k` sits at `1 + k`.
    pub fn recorded_sources(&self, sim: &Simulator) -> Vec<(usize, String, RecordedSource)> {
        let mut out = Vec::new();
        let is_vsource = sim.vsource_branches();
        for (k, &u) in self.unknowns.iter().enumerate() {
            if is_vsource.get(u as usize) == Some(&true) {
                out.push((1 + k, self.signals[k].name.clone(), RecordedSource::Branch(u)));
            }
        }
        let circuit = sim.circuit();
        for (j, (dev, what)) in self.internal_devices.iter().enumerate() {
            if what == "i" && circuit.devices.get(*dev as usize).is_some_and(|d| d.kind == Kind::BehavioralI) {
                let col = self.unknowns.len() + j;
                out.push((1 + col, self.signals[col].name.clone(), RecordedSource::CurrentDevice(*dev)));
            }
        }
        out
    }
}

/// Refuse what a transient analysis cannot record. While a junction charges,
/// part of its current goes into the charge. A diode or a bipolar transistor
/// reports the conduction part alone, which is not the current that flows.
pub(crate) fn check_transient(circuit: &Circuit) -> Result<(), Error> {
    for save in &circuit.saves {
        let Save::Internal(dev, what) = save else { continue };
        let Some(device) = circuit.devices.get(*dev as usize) else { continue };
        let part = match device.kind {
            Kind::Diode => what == "id",
            Kind::Bjt => matches!(what.as_str(), "ic" | "ib" | "ie" | "is"),
            _ => false,
        };
        if part {
            return Err(Error::unsupported(format!(
                "cannot save '{what}' of '{}' in a transient analysis: the device reports only the part of the \
                 current that does not charge it (add a 0 V source in series and save its current)",
                device.name
            )));
        }
    }
    Ok(())
}

/// The unknowns to record: what `.save` lists, or else all node voltages and
/// all branch currents. Unknown 0 stands for ground, whose value is zero.
fn saved(circuit: &Circuit, sys: &System) -> Result<Vec<Unknown>, Error> {
    let everything = |out: &mut Vec<Unknown>| {
        out.extend(1..sys.n_nodes() as Unknown);
        let mut branches: Vec<(DeviceId, Unknown)> = sys.branch.iter().map(|(&d, &u)| (d, u)).collect();
        branches.sort_unstable();
        out.extend(branches.iter().map(|b| b.1));
    };
    let mut out = Vec::new();
    if circuit.saves.is_empty() {
        everything(&mut out);
    }
    for save in &circuit.saves {
        match save {
            Save::AllNodes => everything(&mut out),
            Save::Voltage(node) => {
                if *node as usize >= circuit.node_count() {
                    return Err(Error::argument(format!("cannot save node number {node}: there is no such node")));
                }
                out.push(*node);
            }
            Save::Current(dev) => {
                let name = circuit.devices.get(*dev as usize).map(|d| d.name.as_str()).ok_or_else(|| {
                    Error::argument(format!("cannot save device number {dev}: there is no such device"))
                })?;
                out.push(*sys.branch.get(dev).ok_or_else(|| {
                    Error::unsupported(format!(
                        "cannot save the current of '{name}': only voltage sources, inductors and other \
                         elements with a branch current have one (add a 0 V source in series)"
                    ))
                })?);
            }
            // Not an unknown: see `Record`.
            Save::Internal(..) => {}
        }
    }
    let mut seen = vec![false; sys.len()];
    out.retain(|&u| !std::mem::replace(&mut seen[u as usize], true));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_ngspice() {
        assert_eq!(current_name("v1"), "i(v1)");
        assert_eq!(current_name("x1.x2.v1"), "i(v.x1.x2.v1)");
        let names = ["time", "v(out)", "i(v.x1.v1)"];
        let at = |n| find(names.iter().copied(), n);
        assert_eq!(at("V(OUT)"), Some(1));
        assert_eq!(at("out"), Some(1));
        assert_eq!(at("i(x1.v1)"), Some(2));
        assert_eq!(at("i(v.x1.v1)"), Some(2));
        assert_eq!(at("nothing"), None);

        let inner = [("m1", "id"), ("x1.m1", "vth"), ("x1.m1", "gm")].map(|(d, what)| internal_signal(d, what).name);
        assert_eq!(inner, ["i(@m1[id])", "v(@m.x1.m1[vth])", "@m.x1.m1[gm]"]);
        let at = |n| find(inner.iter().map(String::as_str), n);
        assert_eq!([at("@m1[id]"), at("@M.X1.M1[VTH]"), at("@m.x1.m1[gm]"), at("@m1[gm]")], [Some(0), Some(1), Some(2), None]);
    }
}
