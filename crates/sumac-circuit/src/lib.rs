/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A flat, fully evaluated circuit.
//!
//! This is the meeting point of the kernel. Netlist front ends, the C API and
//! the Python package all produce a [`Circuit`]; the simulator consumes it.
//! By this stage subcircuits are expanded, parameters are numbers, model bins
//! are chosen, geometry scaling is applied and every quantity is in SI units
//! (temperatures in Celsius). Only behavioural sources still hold expressions.

#![forbid(unsafe_code)]

mod analysis;
mod chance;
pub mod constants;
mod names;
mod source;

pub use analysis::{longest_step, Analysis, Integration, Numeric, Options, Output, Preset, Sweep, SweepList, SweepScale, SweepTarget};
pub use chance::{Distribution, Noise, Random, JUMP, MOST_VALUES};
pub use names::{Name, Params};
pub use source::{Source, Wave};

use sumac_expr::Program;
use std::collections::{HashMap, HashSet};

/// Index of a node. Ground is always node 0.
pub type NodeId = u32;
pub const GROUND: NodeId = 0;
/// Position in [`Circuit::devices`].
pub type DeviceId = u32;
/// Position in [`Circuit::models`].
pub type ModelId = u32;

/// Kinds of device. The list after each kind gives the node order and the
/// parameter names (lower case) that the simulator reads from
/// [`Device::params`]. A device rejects any other name: a front end that wants
/// to tolerate foreign parameters drops them itself, with a warning.
///
/// `m` (parallel multiplier, default 1) and `temp` / `dtemp` (absolute
/// temperature / offset from the circuit temperature, Celsius) apply to all
/// physical devices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Kind {
    /// `[p, n]`: `r tc1 tc2 tce l w ac noisy`; model kind `R` optional. `ac` is
    /// the resistance for small signals; `noisy=0` turns thermal noise off.
    Resistor,
    /// `[p, n]`: `c tc1 tc2 l w ic`; model kind `C` optional.
    Capacitor,
    /// `[p, n]`: `l tc1 tc2 ic`
    Inductor,
    /// No nodes; `controls` lists the coupled inductors: `k`
    Mutual,
    /// `[p, n]`, `source` set. Current through the source flows from p to n
    /// inside it, as in SPICE.
    VSource,
    /// `[p, n]`, `source` set. Positive current leaves node p, runs through the
    /// source and enters node n.
    ISource,
    /// `[p, n, cp, cn]`: `gain`
    Vcvs,
    /// `[p, n, cp, cn]`: `gain` (siemens)
    Vccs,
    /// `[p, n]`, `controls = [voltage source]`: `gain`
    Cccs,
    /// `[p, n]`, `controls = [voltage source]`: `gain` (ohms)
    Ccvs,
    /// `[p, n]`, `behavior` set: voltage defined by an expression.
    BehavioralV,
    /// `[p, n]`, `behavior` set: current defined by an expression. If `behavior`
    /// has a resistance as well, it is the current of a resistor and has the noise
    /// of one: `noisy l w copies temp dtemp`; model kind `R` optional. Both
    /// expressions stand for all `copies` together.
    BehavioralI,
    /// `[p, n]`, `behavior` set: charge stored on p (and its opposite on n)
    /// defined by an expression. The current is its time derivative.
    BehavioralQ,
    /// `[a, k]`: `area pj perim l w lm wm lp wp off ic`; model kind `D`.
    Diode,
    /// `[c, b, e, s]`: `area areab areac off icvbe icvce`; model kind `Npn`/`Pnp`.
    Bjt,
    /// `[d, g, s, b]`: `l w ad as pd ps nrd nrs nf sa sb sd delvto mulu0 off
    /// icvds icvgs icvbs`; model kind `Nmos`/`Pmos`. Or `[d, g, s]`: `off icvds icvgs`; model
    /// kind `VdmosN`/`VdmosP`.
    Mosfet,
    /// `[p, n, cp, cn]`, or `[p, n]` with `controls = [voltage source]`:
    /// `on` (1 if initially closed); model kind `Sw`/`Csw`. With model kind
    /// `Vswitch`/`Iswitch` there is no `on`: such a switch has no state.
    Switch,
}

/// One device instance.
#[derive(Clone, Debug)]
pub struct Device {
    /// Full hierarchical name in lower case, e.g. `x1.xm3.m0`.
    pub name: String,
    pub kind: Kind,
    pub nodes: Vec<NodeId>,
    pub model: Option<ModelId>,
    pub params: Params,
    /// Devices whose branch current (or coupling) this device refers to.
    pub controls: Vec<DeviceId>,
    /// For independent sources.
    pub source: Option<Source>,
    /// For behavioural sources.
    pub behavior: Option<Behavior>,
}

impl Device {
    pub fn new(name: impl Into<String>, kind: Kind, nodes: &[NodeId]) -> Self {
        Device {
            name: name.into(),
            kind,
            nodes: nodes.to_vec(),
            model: None,
            params: Params::default(),
            controls: Vec::new(),
            source: None,
            behavior: None,
        }
    }
    pub fn with(mut self, name: &str, value: f64) -> Self {
        self.params.set(name, value);
        self
    }
    pub fn with_model(mut self, model: ModelId) -> Self {
        self.model = Some(model);
        self
    }
    pub fn with_source(mut self, source: Source) -> Self {
        self.source = Some(source);
        self
    }
    pub fn with_controls(mut self, controls: &[DeviceId]) -> Self {
        self.controls = controls.to_vec();
        self
    }
}

/// What an expression input stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Quantity {
    /// Voltage of a node with respect to ground.
    Voltage(NodeId),
    /// Current through a device that has a branch current (voltage sources,
    /// inductors, `Vcvs`, `Ccvs`, `BehavioralV`), from its first node to its second.
    Current(DeviceId),
    /// Simulated time in seconds; 0 outside transient analysis.
    Time,
    /// Circuit temperature in Celsius.
    Temperature,
}

/// A behavioural expression and the meaning of each of its inputs.
#[derive(Clone, Debug)]
pub struct Behavior {
    pub program: Program,
    pub inputs: Vec<Quantity>,
    /// Of a resistor whose value is an expression: that value in ohms, from the same
    /// inputs. `program` is the voltage across it divided by this, which also gives its noise.
    pub resistance: Option<Program>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ModelKind {
    R,
    C,
    D,
    Npn,
    Pnp,
    Nmos,
    Pmos,
    Sw,
    Csw,
    /// The switches of PSpice, whose resistance goes smoothly from `roff` to `ron`.
    Vswitch,
    Iswitch,
    /// ngspice's power MOSFET.
    VdmosN,
    VdmosP,
    /// Quasi-static PSP 103 MOSFET (`psp103va`).
    Psp103va,
}

/// A model card with its parameters evaluated. Devices whose evaluated cards
/// are identical share one entry, whatever subcircuit they came from.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelCard {
    pub name: String,
    pub kind: ModelKind,
    /// Includes `level` and `version` when given.
    pub params: Params,
}

/// Something to record.
#[derive(Clone, Debug, PartialEq)]
pub enum Save {
    AllNodes,
    Voltage(NodeId),
    Current(DeviceId),
    /// An internal value of a device, such as `gm` or `vth`.
    Internal(DeviceId, String),
}

/// A card that wants something made of the results, such as `.meas`. It is kept as text for
/// whoever runs the circuit.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    /// With its dot.
    pub word: String,
    /// Everything after the word, in one line and in lower case.
    pub text: String,
    /// Where it stands.
    pub file: String,
    pub line: usize,
    /// Signals it names that the circuit cannot give, each with the reason.
    pub missing: Vec<(String, String)>,
}

/// `.func name(a, b) body`, for the cards that call it.
#[derive(Clone, Debug, PartialEq)]
pub struct CardFunction {
    pub name: String,
    pub arguments: Vec<String>,
    /// As written, within quotes or braces.
    pub body: String,
}

#[derive(Clone, Debug, Default)]
pub struct Circuit {
    pub title: String,
    node_names: Vec<String>,
    node_index: HashMap<String, NodeId>,
    pub devices: Vec<Device>,
    device_index: HashMap<String, DeviceId>,
    helpers: HashSet<NodeId>,
    pub models: Vec<ModelCard>,
    pub options: Options,
    /// `.ic`: held during the operating point, then released.
    pub ics: Vec<(NodeId, f64)>,
    /// `.nodeset`: a starting guess only.
    pub nodesets: Vec<(NodeId, f64)>,
    /// Nodes whose voltage is an integral over time. In a DC solution one that is part of a loop
    /// is where nothing flows into it any more, if there is such a place. The others are at 0 V,
    /// whatever flows into them there. A transient analysis starts from such a solution, in which
    /// `ics` says where those are that do not rest.
    pub integrals: Vec<NodeId>,
    /// Those of `integrals` for which the netlist gives a start: 0 V in every DC solution.
    pub given_integrals: Vec<NodeId>,
    /// Those of `integrals` that the netlist names in an `.ic` card: they start there in a
    /// transient analysis, and do not go to where a loop rests.
    pub started_integrals: Vec<NodeId>,
    /// Nodes whose voltage is a derivative over time: the current of a charge.
    pub derivatives: Vec<NodeId>,
    pub analyses: Vec<Analysis>,
    pub saves: Vec<Save>,
    /// The cards `.meas`, `.print` and `.four`, in the order of the deck.
    pub after: Vec<Card>,
    /// The parameters of the top level that these cards name, and what they are worth.
    pub params: Vec<(String, f64)>,
    /// The functions of the top level that they call.
    pub functions: Vec<CardFunction>,
    /// `.csparam`: numbers for a `.control` block.
    pub csparams: Vec<(String, f64)>,
    /// Things the front end accepted but the user should know about.
    pub warnings: Vec<String>,
}

impl Circuit {
    pub fn new(title: impl Into<String>) -> Self {
        let mut c = Circuit { title: title.into(), ..Default::default() };
        c.node_names.push("0".into());
        c.node_index.insert("0".into(), GROUND);
        c
    }
    /// The node with this name, created if new. `0` and `gnd` are ground.
    pub fn node(&mut self, name: &str) -> NodeId {
        if let Some(id) = self.find_node(name) {
            return id;
        }
        let id = self.node_names.len() as NodeId;
        self.node_names.push(name.to_string());
        self.node_index.insert(name.to_string(), id);
        id
    }
    /// A node that is not part of the circuit but helps to measure or compute
    /// something, such as the one between a device and its ammeter. `rshunt` and
    /// `cshunt` leave it alone.
    pub fn helper_node(&mut self, name: &str) -> NodeId {
        let id = self.node(name);
        self.helpers.insert(id);
        id
    }
    pub fn is_helper(&self, id: NodeId) -> bool {
        self.helpers.contains(&id)
    }
    pub fn find_node(&self, name: &str) -> Option<NodeId> {
        if name.eq_ignore_ascii_case("gnd") {
            return Some(GROUND);
        }
        self.node_index.get(name).copied()
    }
    pub fn node_name(&self, id: NodeId) -> &str {
        &self.node_names[id as usize]
    }
    /// Number of nodes, ground included.
    pub fn node_count(&self) -> usize {
        self.node_names.len()
    }
    /// Removes the nodes that nothing refers to: they have no equation, so the
    /// circuit has no solution with them. Gives the new number of each node.
    pub fn drop_unconnected_nodes(&mut self) -> Vec<Option<NodeId>> {
        let mut used = vec![false; self.node_count()];
        used[GROUND as usize] = true;
        self.each_node(&mut |n| used[*n as usize] = true);
        let mut next = 0;
        let number = |used: &bool| {
            next += *used as NodeId;
            used.then(|| next - 1)
        };
        let new: Vec<Option<NodeId>> = used.iter().map(number).collect();
        if next as usize == new.len() {
            return new;
        }
        self.each_node(&mut |n| *n = new[*n as usize].expect("this node is in use"));
        self.helpers = self.helpers.iter().filter_map(|n| new[*n as usize]).collect();
        let mut old = new.iter();
        self.node_names.retain(|_| old.next().is_some_and(Option::is_some));
        self.node_index = self.node_names.iter().enumerate().map(|(i, n)| (n.clone(), i as NodeId)).collect();
        new
    }
    /// Every place where the circuit refers to a node.
    fn each_node(&mut self, f: &mut dyn FnMut(&mut NodeId)) {
        for d in &mut self.devices {
            d.nodes.iter_mut().for_each(&mut *f);
            for q in d.behavior.iter_mut().flat_map(|b| &mut b.inputs) {
                if let Quantity::Voltage(n) = q {
                    f(n);
                }
            }
        }
        self.ics.iter_mut().chain(&mut self.nodesets).for_each(|(n, _)| f(n));
        self.integrals.iter_mut().chain(&mut self.given_integrals).for_each(&mut *f);
        self.started_integrals.iter_mut().chain(&mut self.derivatives).for_each(&mut *f);
        for a in &mut self.analyses {
            match a {
                Analysis::Noise { output: (p, n), .. }
                | Analysis::Tf { output: Output::Voltage(p, n), .. }
                | Analysis::Sens { output: Output::Voltage(p, n), .. } => [p, n].into_iter().for_each(&mut *f),
                Analysis::Pz { input: (a, b), output: (p, n), .. } => [a, b, p, n].into_iter().for_each(&mut *f),
                _ => {}
            }
        }
        for s in &mut self.saves {
            if let Save::Voltage(n) = s {
                f(n);
            }
        }
    }
    /// Add a device. Fails if the name is taken.
    pub fn add(&mut self, dev: Device) -> Result<DeviceId, String> {
        let id = self.devices.len() as DeviceId;
        if self.device_index.contains_key(&dev.name) {
            return Err(format!("device '{}' is defined twice", dev.name));
        }
        self.device_index.insert(dev.name.clone(), id);
        self.devices.push(dev);
        Ok(id)
    }
    pub fn find_device(&self, name: &str) -> Option<DeviceId> {
        self.device_index.get(name).copied()
    }
    pub fn add_model(&mut self, card: ModelCard) -> ModelId {
        self.models.push(card);
        self.models.len() as ModelId - 1
    }
}
