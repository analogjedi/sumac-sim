/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use crate::batch::DeviceBatch;
use crate::shunt;
use sumac_circuit::{Circuit, Device, DeviceId, Kind, NodeId, Source};
use sumac_num::real;
use std::collections::HashMap;
use std::fmt;

/// Index into the solution vector.
pub type Unknown = u32;
pub const GROUND_UNKNOWN: Unknown = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnknownKind {
    /// Convergence is judged against `vntol`.
    Voltage,
    /// Convergence is judged against `abstol`.
    Current,
}

/// Constant contributions of a linear element to one matrix position:
/// `F[row] += g * x[col]` and `Q[row] += c * x[col]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stamp {
    pub row: Unknown,
    pub col: Unknown,
    pub g: f64,
    pub c: f64,
    /// Which element it belongs to. What the stamps of one element add to one
    /// equation is that element's terminal current.
    pub element: u32,
}

/// An independent source: `F[row] += weight * value(t)` for each row listed.
#[derive(Clone, Debug)]
pub struct SourceStamp {
    pub device: DeviceId,
    pub source: Source,
    pub rows: Vec<(Unknown, f64)>,
}

/// Noise of a linear element, which belongs to no batch: a noise current between
/// two unknowns with power spectral density
/// `white + flicker |i|^current_exponent / f^exponent` in A^2/Hz, where `i` is
/// the current `conductance (x[from] - x[to])` at the operating point. `white` is
/// 0 for a resistance below 0, of whose thermal noise nothing is known.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinearNoise {
    pub device: DeviceId,
    pub from: Unknown,
    pub to: Unknown,
    pub white: f64,
    /// Whether the netlist puts the resistor at absolute zero. Then nobody misses its thermal
    /// noise.
    pub cold: bool,
    pub flicker: f64,
    pub current_exponent: f64,
    pub exponent: f64,
    pub conductance: f64,
}

/// Of a resistance of 0 or below, see [`crate::DeviceBatch::no_noise`].
pub const NO_THERMAL_NOISE: &str = "has a resistance of 0 or below at the operating point and makes no thermal noise";

impl LinearNoise {
    /// Like [`crate::DeviceBatch::no_noise`].
    pub fn no_noise(&self) -> Option<&'static str> {
        (self.white == 0.0 && !self.cold).then_some(NO_THERMAL_NOISE)
    }
    /// Power spectral density in A^2/Hz at frequency `f` for the operating
    /// point `x`.
    pub fn density(&self, x: &[f64], f: f64) -> f64 {
        if self.flicker == 0.0 {
            return self.white;
        }
        let i = self.conductance * (x[self.from as usize] - x[self.to as usize]);
        self.white + self.flicker * real::pow(i.abs(), self.current_exponent) / real::pow(f, self.exponent)
    }
}

/// A circuit turned into equations, ready for the engine.
pub struct System {
    names: Vec<String>,
    kinds: Vec<UnknownKind>,
    n_nodes: usize,
    pub stamps: Vec<Stamp>,
    /// Number of the element that is adding stamps now.
    element: u32,
    /// To be added on top of `stamps` in small-signal analyses only, for
    /// elements that have another value there. Their positions also occur in
    /// `stamps`.
    pub ac_stamps: Vec<Stamp>,
    pub noise: Vec<LinearNoise>,
    pub sources: Vec<SourceStamp>,
    pub batches: Vec<Box<dyn DeviceBatch>>,
    /// Branch-current unknown of each device that has one.
    pub branch: HashMap<DeviceId, Unknown>,
    /// Initial voltages given on capacitors, as (p, n, voltage, capacitance).
    /// Used only when the analysis starts from initial conditions.
    pub capacitor_ics: Vec<(Unknown, Unknown, f64, f64)>,
    /// Initial currents given on inductors.
    pub inductor_ics: Vec<(Unknown, f64)>,
    /// What the user should know about devices that were built nevertheless.
    pub warnings: Vec<String>,
}

impl System {
    /// Start with one voltage unknown per circuit node.
    pub fn new(circuit: &Circuit) -> System {
        let n = circuit.node_count();
        System {
            names: (0..n as NodeId).map(|i| circuit.node_name(i).to_string()).collect(),
            kinds: vec![UnknownKind::Voltage; n],
            n_nodes: n,
            stamps: Vec::new(),
            element: 0,
            ac_stamps: Vec::new(),
            sources: Vec::new(),
            batches: Vec::new(),
            noise: Vec::new(),
            branch: HashMap::new(),
            capacitor_ics: Vec::new(),
            inductor_ics: Vec::new(),
            warnings: Vec::new(),
        }
    }
    /// Number of unknowns, ground included.
    pub fn len(&self) -> usize {
        self.names.len()
    }
    pub fn is_empty(&self) -> bool {
        self.names.len() <= 1
    }
    /// Circuit nodes, ground included. They come first, so node `i` is unknown `i`.
    pub fn n_nodes(&self) -> usize {
        self.n_nodes
    }
    pub fn name(&self, u: Unknown) -> &str {
        &self.names[u as usize]
    }
    pub fn kind(&self, u: Unknown) -> UnknownKind {
        self.kinds[u as usize]
    }
    /// Add an internal unknown, named like `x1.m0#dbody`.
    pub fn add_unknown(&mut self, name: String, kind: UnknownKind) -> Unknown {
        self.names.push(name);
        self.kinds.push(kind);
        self.names.len() as Unknown - 1
    }
    /// The branch-current unknown of a device, created on first use so that
    /// devices may refer to one that has not been built yet.
    pub fn branch_unknown(&mut self, circuit: &Circuit, dev: DeviceId) -> Unknown {
        if let Some(&u) = self.branch.get(&dev) {
            return u;
        }
        let name = format!("{}#branch", circuit.devices[dev as usize].name);
        let u = self.add_unknown(name, UnknownKind::Current);
        self.branch.insert(dev, u);
        u
    }
    /// The stamps that follow belong to another element. The engine judges a
    /// leftover current by the largest one that a single element delivers, so a
    /// builder must say where one element ends and the next begins. Leaving it
    /// out lumps elements together, which can only make the engine stricter.
    pub fn next_element(&mut self) {
        self.element += 1;
    }
    /// The number that [`System::next_element`] counts.
    pub fn element(&self) -> u32 {
        self.element
    }
    /// Constant matrix entry; positions in row or column 0 are dropped.
    pub fn stamp(&mut self, row: Unknown, col: Unknown, g: f64, c: f64) {
        if row != GROUND_UNKNOWN && col != GROUND_UNKNOWN {
            self.stamps.push(Stamp { row, col, g, c, element: self.element });
        }
    }
}

/// A problem with a device's description, in terms the user can act on.
#[derive(Clone, Debug, PartialEq)]
pub struct BuildError {
    pub device: String,
    pub message: String,
}
impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.device, self.message)
    }
}
impl std::error::Error for BuildError {}

/// What the value of a linear element is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quantity {
    Resistance,
    Capacitance,
    Inductance,
}

/// The value of a linear element, taken apart: what a result may be derived by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Adjustable {
    pub what: Quantity,
    /// As the netlist or the model says it.
    pub value: f64,
    /// What the temperature makes of it.
    pub factor: f64,
    /// So many are side by side.
    pub copies: f64,
    /// Another resistance for small signals.
    pub ac: Option<f64>,
}

impl Adjustable {
    /// The value of all copies together at the circuit's temperature.
    pub fn actual(&self) -> f64 {
        match self.what {
            Quantity::Capacitance => self.copies * self.value * self.factor,
            _ => self.value * self.factor / self.copies,
        }
    }
}

/// Turns circuit devices of certain kinds into contributions to a [`System`].
/// New model families plug in by adding a builder.
pub trait DeviceBuilder {
    /// Whether this builder handles the device.
    fn claims(&self, circuit: &Circuit, dev: DeviceId) -> bool;
    /// Which transistor models it knows, for the message about one that no
    /// builder claims.
    fn mosfet_models(&self) -> Option<&'static str> {
        None
    }
    /// The value of a claimed device, if it is an element with one.
    fn adjustable(&self, _circuit: &Circuit, _dev: DeviceId) -> Result<Option<Adjustable>, BuildError> {
        Ok(None)
    }
    /// Build all claimed devices. Unknown parameters and unsupported model
    /// options must be reported as errors, never ignored: a silently wrong
    /// simulation is the worst outcome.
    fn build(&self, circuit: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError>;
}

/// Why nobody can build this device.
fn unclaimed(circuit: &Circuit, dev: &Device, builders: &[&dyn DeviceBuilder]) -> String {
    let Some(card) = dev.model.map(|m| &circuit.models[m as usize]) else {
        return format!("no support for {:?}", dev.kind);
    };
    if dev.kind != Kind::Mosfet {
        return format!("no support for {:?} with model '{}'", dev.kind, card.name);
    }
    let level = match card.params.get("level") {
        Some(level) => format!("level {level}"),
        None => "level 1 (the default)".into(),
    };
    let version = card.params.get("version").map_or(String::new(), |v| format!(" with version {v}"));
    let known: Vec<&str> = builders.iter().filter_map(|b| b.mosfet_models()).collect();
    let known = if known.is_empty() { "none".into() } else { known.join("; ") };
    let hint = match card.params.get("level") {
        Some(18.0) => ". Level 18 is Xyce's power MOSFET; ngspice's is '.model NAME vdmos'.",
        _ => "",
    };
    format!("model '{}': no support for MOSFETs of {level}{version}. There are: {known}{hint}", card.name)
}

/// Turn a circuit into equations. Each device goes to the first builder that
/// claims it.
pub fn lower(circuit: &Circuit, builders: &[&dyn DeviceBuilder]) -> Result<System, BuildError> {
    let mut sys = System::new(circuit);
    let mut claimed: Vec<Vec<DeviceId>> = vec![Vec::new(); builders.len()];
    for id in 0..circuit.devices.len() as DeviceId {
        match builders.iter().position(|b| b.claims(circuit, id)) {
            Some(k) => claimed[k].push(id),
            None => {
                let dev = &circuit.devices[id as usize];
                return Err(BuildError { device: dev.name.clone(), message: unclaimed(circuit, dev, builders) });
            }
        }
    }
    for (b, devs) in builders.iter().zip(&claimed) {
        if !devs.is_empty() {
            b.build(circuit, devs, &mut sys)?;
        }
    }
    shunt::add(circuit, &mut sys);
    Ok(sys)
}
