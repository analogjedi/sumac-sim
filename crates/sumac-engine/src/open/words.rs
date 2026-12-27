/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What to say about it. Who reads it knows circuits, not equations: name the nodes and
//! devices, say what is wrong with them and what to change in the netlist.

use super::exact::Refusal;
use super::{source_slopes, Branch, Law, Nature, Region, Tie};
use crate::solver::describe;
use crate::steady::Purpose;
use crate::Error;
use sumac_circuit::{Circuit, Device, DeviceId, Kind};
use sumac_device::{System, Unknown, UnknownKind};
use std::collections::{HashMap, HashSet};
use std::fmt;

/// Names of this many things are enough to find the place in the netlist.
const MOST: usize = 8;

/// `a`, `a and b`, `a, b, c and 5 more`.
fn list(names: &[String]) -> String {
    let (shown, hidden) = names.split_at(names.len().min(MOST));
    match (shown, hidden.len()) {
        ([], _) => String::new(),
        ([one], 0) => one.clone(),
        ([first @ .., last], 0) => format!("{} and {last}", first.join(", ")),
        (all, more) => format!("{} and {more} more", all.join(", ")),
    }
}

/// `1.5 mA`.
pub(crate) fn amount(x: f64, unit: &str) -> String {
    const PREFIXES: [(&str, f64); 13] = [
        ("E", 1e18),
        ("P", 1e15),
        ("T", 1e12),
        ("G", 1e9),
        ("M", 1e6),
        ("k", 1e3),
        ("", 1.0),
        ("m", 1e-3),
        ("u", 1e-6),
        ("n", 1e-9),
        ("p", 1e-12),
        ("f", 1e-15),
        ("a", 1e-18),
    ];
    let x = x.abs();
    if x == 0.0 {
        return format!("0 {unit}");
    }
    // What the digits below round up to 1000 is 1 of the next larger unit.
    match PREFIXES.iter().find(|p| x * (1.0 + 5e-8) >= p.1) {
        Some((prefix, size)) if x < 1e21 => {
            let digits = format!("{:.4}", x / size);
            format!("{} {prefix}{unit}", digits.trim_end_matches('0').trim_end_matches('.'))
        }
        _ => format!("{x:.3e} {unit}"),
    }
}

/// `-1.5 mA`.
fn signed(x: f64, unit: &str) -> String {
    format!("{}{}", if x < 0.0 { "-" } else { "" }, amount(x, unit))
}

/// What follows a verb whose subject are these things.
fn s(things: usize) -> &'static str {
    if things == 1 {
        "s"
    } else {
        ""
    }
}

/// The ending of a noun of which there are so many.
fn plural(things: usize) -> &'static str {
    if things == 1 {
        ""
    } else {
        "s"
    }
}

/// What a remark is about. There is one of each at most in a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Topic {
    /// Islands whose charge is zero.
    Islands,
    /// The same of islands to which nothing but gates or a single terminal is connected.
    /// Perhaps a connection is missing.
    Bare,
    /// Coils in rings whose flux is zero.
    Rings,
    /// Islands whose charge is zero although controlled sources feed them.
    FedIslands,
    /// The same for rings.
    FedRings,
    /// Nodes for which charges elsewhere count, too, because controlled sources pass them on.
    FedNodes,
    /// The same for coils and fluxes.
    FedCoils,
    /// Nodes that nothing links with ground.
    Loose,
    /// The same in a circuit of which no part is linked with ground. Perhaps it was forgotten.
    Groundless,
    /// The same where a device depends on their voltage. Perhaps a connection is missing.
    Floating,
    /// Nodes that charge alone holds, at gates whose charge depends on the way there: see
    /// [`sumac_device::DeviceBatch::counts_along`].
    Way,
    /// Resistors whose value is an expression that gives less than 0 ohms at the operating point,
    /// and more where all voltages and currents are 0. No operating point without that has been
    /// found.
    Negative,
    /// Integrals over time that are part of loops, with the values at which those rest.
    Settled,
    /// The same where no value was found at which the loop rests.
    Restless,
}

/// Something that the user may want to know, and that is no reason to worry in general.
#[derive(Clone, Debug, PartialEq)]
pub struct Remark {
    pub topic: Topic,
    /// Nodes or devices that it is about.
    pub names: Vec<String>,
    /// The lowest and the highest that came out for each of them, where charge or flux that
    /// controlled sources have passed on decides. Of a negative resistor its ohms and the volts
    /// across it, where it was found first.
    pub levels: Vec<[f64; 2]>,
    /// Devices that depend on them, or that have passed on the charge or flux.
    pub devices: Vec<String>,
}

impl Remark {
    /// Whether the results may well not be what the user wants.
    pub fn is_warning(&self) -> bool {
        matches!(
            self.topic,
            Topic::Bare | Topic::FedNodes | Topic::FedCoils | Topic::Groundless | Topic::Floating | Topic::Way | Topic::Negative | Topic::Restless
        )
    }

    /// Add to a list in which each topic occurs once.
    pub fn join(self, all: &mut Vec<Remark>) {
        let Some(same) = all.iter_mut().find(|r| r.topic == self.topic) else { return all.push(self) };
        let first_counts = self.topic == Topic::Negative;
        let wider = |a: &mut [f64; 2], b: [f64; 2]| {
            if !first_counts {
                *a = [a[0].min(b[0]), a[1].max(b[1])];
            }
        };
        if same.names == self.names {
            same.levels.iter_mut().zip(self.levels).for_each(|(a, b)| wider(a, b));
        } else {
            let mut known: HashMap<String, usize> = same.names.iter().cloned().zip(0..).collect();
            for (k, name) in self.names.into_iter().enumerate() {
                let level = self.levels.get(k).copied();
                if let Some(&at) = known.get(&name) {
                    same.levels.get_mut(at).zip(level).into_iter().for_each(|(a, b)| wider(a, b));
                } else {
                    known.insert(name.clone(), same.names.len());
                    same.names.push(name);
                    same.levels.extend(level);
                }
            }
        }
        if same.devices != self.devices {
            same.devices.extend(self.devices);
            once(&mut same.devices);
        }
    }

    /// `v(a) = 1 V and v(b) = -2 V to 3 V`.
    fn with_levels(&self, unit: &str) -> String {
        let one = |(name, [low, high]): (&String, &[f64; 2])| match (signed(*low, unit), signed(*high, unit)) {
            (low, high) if low == high => format!("{name} = {low}"),
            (low, high) => format!("{name} = {low} to {high}"),
        };
        list(&self.names.iter().zip(&self.levels).map(one).collect::<Vec<_>>())
    }
    /// Who has passed on the charge or flux.
    fn passed_by(&self) -> String {
        if self.devices.is_empty() {
            "controlled sources".into()
        } else {
            list(&self.devices)
        }
    }
}

/// Leave each name where it stands first.
fn once(names: &mut Vec<String>) {
    let mut seen = HashSet::new();
    names.retain(|n| seen.insert(n.clone()));
}

impl fmt::Display for Remark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = list(&self.names);
        match (self.topic, self.names.len()) {
            (Topic::Islands, n) => write!(
                f,
                "no direct current reaches {names}, so the charge decides about the voltage{}. It is taken to be zero, as \
                 after a slow rise of all sources from zero. To choose otherwise, start .tran from .ic, or connect {} \
                 node with ground through a resistor",
                plural(n),
                if n == 1 { "the" } else { "each" }
            ),
            (Topic::Bare, n) => write!(
                f,
                "no direct current reaches {names}, and nothing but gates or a single terminal is connected there, so the \
                 charge decides about the voltage{}. It is taken to be zero, as after a slow rise of all sources from zero. \
                 If no connection is missing, start .tran from .ic, or connect {} node with ground through a resistor",
                plural(n),
                if n == 1 { "the" } else { "each" }
            ),
            (Topic::Rings, _) => write!(
                f,
                "no resistance limits the direct current through {names}, so the flux decides about it. It is taken to be \
                 zero, as after a slow rise of all sources from zero. To choose otherwise, put the resistance of the \
                 winding in series"
            ),
            (Topic::FedIslands, n) => write!(
                f,
                "the direct currents into {names} leave {} level{} open, so the charge there decides. It is taken to be zero. \
                 To choose otherwise, start .tran from .ic, or connect {} node with ground through a resistor",
                if n == 1 { "its" } else { "their" },
                plural(n),
                if n == 1 { "the" } else { "each" }
            ),
            (Topic::FedRings, n) => write!(
                f,
                "the direct voltages across {names} leave {} current{} open, so the flux decides. It is taken to be zero. To \
                 choose otherwise, put the resistance of the winding in series",
                if n == 1 { "its" } else { "their" },
                plural(n)
            ),
            (Topic::FedNodes, n) => write!(
                f,
                "no direct current fixes the level{} {}. {} the charge that {} would pass on in a slow rise of all sources \
                 from zero, and any other start gives {}. To choose, start .tran from .ic, or connect {} node with ground \
                 through a resistor",
                plural(n),
                self.with_levels("V"),
                if n == 1 { "It follows from" } else { "They follow from" },
                self.passed_by(),
                if n == 1 { "another" } else { "others" },
                if n == 1 { "the" } else { "each" }
            ),
            (Topic::FedCoils, n) => write!(
                f,
                "no direct voltage fixes the current{} {}. {} the flux that {} would pass on in a slow rise of all sources \
                 from zero, and any other start gives {}. To choose, put the resistance of the winding in series",
                plural(n),
                self.with_levels("A"),
                if n == 1 { "It follows from" } else { "They follow from" },
                self.passed_by(),
                if n == 1 { "another" } else { "others" }
            ),
            (Topic::Loose, 1) => write!(
                f,
                "nothing links {names} with ground, neither a conductor nor a capacitance, so its level means nothing. It \
                 is taken as 0 V. To choose otherwise, connect another node of the same part with ground"
            ),
            (Topic::Loose, _) => write!(
                f,
                "nothing links {names} with ground, neither conductors nor capacitances, so their level means nothing. Each \
                 is taken as 0 V. To choose otherwise, connect another node of the same part with ground"
            ),
            (Topic::Groundless, n) => write!(
                f,
                "{names} {} taken as 0 V, because nothing links this circuit with ground, neither a conductor nor a \
                 capacitance. Connect the node to which all voltages refer with ground",
                if n == 1 { "is" } else { "are" }
            ),
            (Topic::Floating, n) => write!(
                f,
                "nothing links {names} with ground, neither a conductor nor a capacitance, but {} depend{} on {} \
                 voltage{}. {} taken as 0 V. If no connection is missing, put a resistor to ground there",
                list(&self.devices),
                s(self.devices.len()),
                if n == 1 { "its" } else { "their" },
                plural(n),
                if n == 1 { "It is" } else { "Each is" }
            ),
            (Topic::Settled, n) => write!(
                f,
                "the operating point is where {}, {} over time in a loop: what {} is 0 there. A transient analysis without uic \
                 starts there as well. For a start of its own write idt(x, 0), or name the integral in .ic",
                self.with_levels("V"),
                if n == 1 { "an integral" } else { "integrals" },
                if n == 1 { "it integrates" } else { "they integrate" }
            ),
            (Topic::Restless, n) => write!(
                f,
                "{names}, {} over time in a loop, {} held at the start: what {} is not 0 there, and no value was found at \
                 which it is. The circuit does not rest at this operating point. If it should, let the integral leak, as \
                 1/(s+1m) does in place of 1/s",
                if n == 1 { "an integral" } else { "integrals" },
                if n == 1 { "is" } else { "are" },
                if n == 1 { "it integrates" } else { "they integrate" }
            ),
            (Topic::Way, n) => write!(
                f,
                "node{} {names} {} held by charge alone and touch{} the gate{} of {}: the charge of such a gate depends on the \
                 way it was reached; the level given here counts it from 0 V along a straight line",
                plural(n),
                if n == 1 { "is" } else { "are" },
                if n == 1 { "es" } else { "" },
                plural(self.devices.len()),
                list(&self.devices)
            ),
            (Topic::Negative, n) => {
                let one = |(name, at): (&String, &[f64; 2])| {
                    format!("{name} ({} with {} across it)", signed(at[0], "Ohm"), signed(at[1], "V"))
                };
                write!(
                    f,
                    "the resistance{} of {} {} negative at the operating point: {} not meant for the voltages there. No \
                     operating point without that was found. If there should be one, a .nodeset may lead to it",
                    plural(n),
                    list(&self.names.iter().zip(&self.levels).map(one).collect::<Vec<_>>()),
                    if n == 1 { "is" } else { "are" },
                    if n == 1 { "its expression is" } else { "their expressions are" }
                )
            }
        }
    }
}

/// The names of things in messages.
pub(crate) struct Names<'a> {
    sys: &'a System,
    circuit: &'a Circuit,
    device: HashMap<Unknown, DeviceId>,
    /// Sources that do nothing at the time in question.
    silent: HashSet<DeviceId>,
}

impl<'a> Names<'a> {
    pub fn new(sys: &'a System, circuit: &'a Circuit) -> Names<'a> {
        Names { sys, circuit, device: sys.branch.iter().map(|(&d, &u)| (u, d)).collect(), silent: HashSet::new() }
    }
    /// Leave out independent sources that are zero, if these are the values of all.
    pub fn without(mut self, zero: &[f64]) -> Names<'a> {
        let silent = self.sys.sources.iter().zip(zero).filter(|(_, v)| **v == 0.0).map(|(s, _)| s.device);
        self.silent = silent.collect();
        self
    }

    fn device(&self, d: DeviceId) -> String {
        self.circuit.devices[d as usize].name.clone()
    }
    /// In the order of the netlist, each once.
    fn devices(&self, mut all: Vec<DeviceId>) -> Vec<String> {
        all.sort_unstable();
        all.dedup();
        all.into_iter().map(|d| self.device(d)).collect()
    }

    /// Whether this is a node of the netlist.
    fn is_own(&self, u: Unknown) -> bool {
        (u as usize) < self.sys.n_nodes() && !self.circuit.is_helper(u)
    }
    /// Nodes that stand in the netlist, or whatever there is.
    fn nodes(&self, all: impl Iterator<Item = Unknown> + Clone) -> Vec<String> {
        let known: Vec<String> = all.clone().filter(|u| self.is_own(*u)).map(|u| describe(self.sys, u)).collect();
        if known.is_empty() {
            all.map(|u| describe(self.sys, u)).collect()
        } else {
            known
        }
    }
    /// In the order of the netlist in each island.
    fn nodes_of(&self, regions: &[&Region]) -> Vec<String> {
        let nodes = |r: &&Region| {
            let mut all: Vec<Unknown> = r.rows.iter().map(|m| m.0).collect();
            all.sort_unstable();
            all
        };
        let all: Vec<Unknown> = regions.iter().filter(|r| !r.is_ring()).flat_map(nodes).collect();
        self.nodes(all.into_iter())
    }

    /// What a law decides about in which charges or fluxes elsewhere count: a node of each of its
    /// islands, and coils in its rings. If it has none it is about nodes or coils elsewhere.
    fn decides(&self, law: &Law) -> Vec<Unknown> {
        let left: HashSet<Unknown> = law.members().iter().map(|m| m.0).collect();
        let mut found: Vec<Unknown> = Vec::new();
        for (region, _) in &law.regions {
            if region.is_ring() {
                let coils = region.ring.iter().filter(|b| b.nature == Nature::Coil && left.contains(&b.row));
                found.extend(coils.map(|b| b.row));
            } else {
                let all = region.rows.iter().map(|m| m.0);
                found.extend(all.clone().filter(|u| self.is_own(*u)).min().or(all.min()));
            }
        }
        if found.is_empty() {
            let (nodes, coils): (Vec<Unknown>, Vec<Unknown>) =
                law.others.iter().map(|o| o.0).partition(|&u| self.sys.kind(u) == UnknownKind::Voltage);
            found = if nodes.is_empty() { coils } else { nodes };
        }
        found
    }

    /// Controlled sources through which these charges and fluxes come in: what they feed into the
    /// equations that a law adds up does not come out of them again.
    fn passing(&self, laws: &[&Law]) -> Vec<String> {
        let mut weights: HashMap<Unknown, Vec<(usize, f64)>> = HashMap::new();
        for (k, law) in laws.iter().enumerate() {
            law.members().into_iter().for_each(|(u, w)| weights.entry(u).or_default().push((k, w)));
        }
        let of = |u: Option<&Unknown>| u.and_then(|u| weights.get(u)).map_or(&[][..], |w| w);
        let passes = |(k, d): &(DeviceId, &Device)| match d.kind {
            Kind::Vccs | Kind::Cccs | Kind::BehavioralI => of(d.nodes.first()) != of(d.nodes.get(1)),
            Kind::Vcvs | Kind::Ccvs | Kind::BehavioralV => !of(self.sys.branch.get(k)).is_empty(),
            _ => false,
        };
        self.devices((0..).zip(&self.circuit.devices).filter(passes).map(|(k, _)| k).collect())
    }

    /// Branches of rings that are coils, or that are not.
    fn members(&self, regions: &[&Region], coils: bool) -> Vec<String> {
        self.branches(regions.iter().flat_map(|r| &r.ring), coils)
    }
    /// The same of a law, without those that cancel in it.
    fn members_of(&self, laws: &[&Law], coils: bool) -> Vec<String> {
        let left: HashSet<Unknown> = laws.iter().flat_map(|l| l.members()).map(|m| m.0).collect();
        let all = laws.iter().flat_map(|l| &l.regions).flat_map(|(r, _)| &r.ring);
        self.branches(all.filter(|b| left.contains(&b.row)), coils)
    }
    fn branches<'b>(&self, all: impl Iterator<Item = &'b Branch>, coils: bool) -> Vec<String> {
        let wanted = all.filter(|b| (b.nature == Nature::Coil) == coils).filter_map(|b| self.device.get(&b.row).copied());
        self.devices(wanted.filter(|d| !self.silent.contains(d)).collect())
    }

    /// Sources whose current goes into islands and does not come out of them again.
    fn feeders(&self, regions: &[&Region]) -> Vec<String> {
        let inside: HashSet<Unknown> = regions.iter().flat_map(|r| &r.rows).map(|&(u, _)| u).collect();
        let crosses = |d: &Device| {
            let feeds = matches!(d.kind, Kind::ISource | Kind::Vccs | Kind::Cccs | Kind::BehavioralI);
            feeds && d.nodes.len() >= 2 && inside.contains(&d.nodes[0]) != inside.contains(&d.nodes[1])
        };
        let all = (0..).zip(&self.circuit.devices).filter(|(k, d)| crosses(d) && !self.silent.contains(k));
        all.map(|(_, d)| d.name.clone()).collect()
    }

    /// Voltage sources alone in a ring.
    pub fn short_ring(&self, r: &Region) -> Error {
        let names = self.members(&[r], false);
        let remedy = "Put a resistance in series with one of them";
        Error::Undetermined(match names.len() {
            1 => format!("{} has both ends at the same node, so nothing says what current flows through it", names[0]),
            2 => format!("{} are in parallel, and nothing says how they share the current. {remedy}", list(&names)),
            _ => format!("{} form a ring, and nothing says what current flows round it. {remedy}", list(&names)),
        })
    }

    /// Currents into nodes that nothing links with ground.
    pub fn current_without_return(&self, from: Vec<DeviceId>, nodes: impl Iterator<Item = Unknown> + Clone) -> Error {
        self.no_return(&self.devices(from), &self.nodes(nodes))
    }

    fn no_return(&self, from: &[String], nodes: &[String]) -> Error {
        let (who, s) = (list(from), s(from.len()));
        let (it, the) = if nodes.len() == 1 { ("it", "it") } else { ("them", "one of them") };
        let so = if from.len() == 1 { "the current cannot return" } else { "nothing takes up the sum of their currents" };
        Error::Undetermined(format!(
            "{who} feed{s} {}, and nothing links {it} with ground, neither a conductor nor a capacitance: {so}. Connect \
             {the} with ground, through a resistor for example",
            list(nodes)
        ))
    }

    /// A capacitance given by an expression at the border of an island.
    pub fn hidden_charge(&self, r: &Region) -> Error {
        let nodes = self.nodes_of(&[r]);
        Error::Undetermined(format!(
            "no direct current reaches {}, so the charge decides about the voltage{}, and an expression for the capacitance \
             of {} does not tell the charge. Give the charge itself, Q='...', or connect the node with ground through a \
             resistor, or start .tran from .ic",
            list(&nodes),
            plural(nodes.len()),
            list(&self.devices(r.hidden.clone()))
        ))
    }

    pub(super) fn refusal(&self, why: Refusal) -> Error {
        match why {
            Refusal::Singular(u) => Error::Singular { unknowns: vec![describe(self.sys, u)] },
            Refusal::NoReturn(part) => self.no_return(&self.feeders(&[&part]), &self.nodes_of(&[&part])),
            Refusal::Rings(rings) => {
                let is_short = |r: &&Region| r.ring.iter().all(|b| b.nature != Nature::Coil);
                if let Some(ring) = rings.iter().find(is_short) {
                    return self.short_ring(ring);
                }
                Error::Undetermined(format!(
                    "nothing says how the current divides between {}, whose coupling is perfect. Put a resistance in \
                     series with one of them, or make the coupling less than 1",
                    list(&self.members(&rings.iter().collect::<Vec<_>>(), true))
                ))
            }
            Refusal::Mixed(regions) => {
                let regions: Vec<&Region> = regions.iter().collect();
                let (nodes, coils) = (self.nodes_of(&regions), self.members(&regions, true));
                let (what, remedy) = match (nodes.is_empty(), coils.is_empty()) {
                    (_, true) => ("charge", "Connect one of them with ground through a resistor, or start .tran from .ic"),
                    (true, _) => ("flux", "Put a resistance in series with one of them"),
                    _ => (
                        "charge or flux",
                        "Connect a node with ground through a resistor, or put a resistance in series with a coil",
                    ),
                };
                Error::Undetermined(format!(
                    "controlled sources feed {} together, in proportions that change with the operating point, so the \
                     {what} at the end depends on the way there, and nothing else decides. {remedy}",
                    list(&[nodes, coils].concat())
                ))
            }
        }
    }

    /// What has no steady state.
    fn unsteady(&self, rise: &Rise<'_>) -> Unsteady {
        const WIRE: &str = "Give the current a way to ground, a resistor for example";
        const WINDING: &str = "Put the resistance of the winding in series with the coil";
        let (place, left) = rise.place();
        let region = match place {
            Place::Region(region) => region,
            // The structure does not tell why, so there is no more to say.
            Place::Equations(all) => {
                let is_node = |u: &&Unknown| self.sys.kind(**u) == UnknownKind::Voltage;
                let (nodes, coils): (Vec<Unknown>, Vec<Unknown>) = all.iter().partition(is_node);
                return if nodes.is_empty() {
                    let coils = self.devices(coils.iter().filter_map(|u| self.device.get(u).copied()).collect());
                    Unsteady {
                        why: format!("whatever the current is, {} are left over across {}", amount(left, "V"), list(&coils)),
                        what: "the current",
                        rises: true,
                        remedy: WINDING,
                    }
                } else {
                    let nodes = list(&self.nodes(nodes.into_iter()));
                    Unsteady {
                        why: format!("whatever the voltages are, {} are left over at {nodes}", amount(left, "A")),
                        what: "a voltage",
                        rises: true,
                        remedy: WIRE,
                    }
                };
            }
        };
        if region.is_ring() {
            let (coils, others) = (self.members(&[region], true), self.members(&[region], false));
            if coils.is_empty() {
                return Unsteady {
                    why: format!("{} form a ring in which {} are left over", list(&others), amount(left, "V")),
                    what: "something",
                    rises: true,
                    remedy: "Put a resistance in series with one of them",
                };
            }
            return Unsteady {
                why: format!(
                    "{} hold{} {} across {}, where no resistance limits the current",
                    list(&others),
                    s(others.len()),
                    amount(left, "V"),
                    list(&coils)
                ),
                what: "the current",
                rises: true,
                remedy: WINDING,
            };
        }
        // The currents in the equations leave the nodes.
        let into = left < 0.0;
        let feeders = self.feeders(&[region]);
        let (does, way) = if into { ("drive", "into") } else { ("draw", "out of") };
        Unsteady {
            why: format!(
                "{} {does}{} {} {way} {}, where only capacitance takes it up",
                list(&feeders),
                s(feeders.len()),
                amount(left, "A"),
                list(&self.nodes_of(&[region]))
            ),
            what: "the voltage",
            rises: into,
            remedy: WIRE,
        }
    }

    /// Sources that only choose between constants, and do so by something that moves. They
    /// may end it.
    fn ends(&self, rise: &Rise<'_>) -> String {
        let moves = |u: Unknown| rise.motion.iter().any(|x| x[u as usize] != 0.0);
        let decide = rise.law.regions.iter().flat_map(|(r, _)| &r.sum.flows).filter_map(|t| {
            let topology = self.sys.batches[t.batch as usize].topology();
            let slopes = source_slopes(self.sys, self.circuit, t.batch as usize, t.instance as usize)?;
            let local = &topology.index[t.instance as usize * topology.n_local..][..topology.n_local];
            let mut inputs = local[local.len() - slopes.len()..].iter().zip(slopes);
            inputs.any(|(&u, slope)| moves(u) && slope.is_zero()).then(|| topology.devices[t.instance as usize])
        });
        let who = self.devices(decide.collect());
        if who.is_empty() {
            String::new()
        } else {
            format!(", or until {} change{}", list(&who), s(who.len()))
        }
    }

    /// Why there is no operating point.
    pub fn no_steady_state(&self, rise: &Rise<'_>) -> Error {
        let Unsteady { why, what, rises, remedy } = self.unsteady(rise);
        let (moves, end) = (if rises { "rise" } else { "fall" }, self.ends(rise));
        Error::NoSteadyState(format!("{why}: {what} would {moves} for ever{end}. {remedy}, or run .tran instead"))
    }

    /// The same for an analysis that runs all the same.
    pub fn starts_moving(&self, all: &[Rise<'_>], purpose: Purpose) -> String {
        let one = |rise: &Rise<'_>| {
            let Unsteady { why, what, rises, .. } = self.unsteady(rise);
            format!("{why}: {what} {} for ever{}", if rises { "rises" } else { "falls" }, self.ends(rise))
        };
        let mut parts: Vec<String> = all.iter().take(MOST).map(one).collect();
        if all.len() > MOST {
            parts.push(format!("and {} more of this kind", all.len() - MOST));
        }
        // Where a law counts several parts, or more than the structure shows, each may hold some.
        let alone = |rise: &Rise<'_>| rise.law.regions.len() == 1 && matches!(rise.place().0, Place::Region(_));
        let empty = all.iter().all(alone);
        let so = match purpose {
            Purpose::Transient if empty => {
                "The analysis starts without charge or flux there, as if this were switched on at time 0"
            }
            Purpose::Transient => {
                "The analysis starts as if this were switched on at time 0, with the rest of the circuit settled"
            }
            _ => "Small signals are the same at every moment, so the analysis runs",
        };
        format!("no steady state: {}. {so}", parts.join("; "))
    }

    /// Which nodes and coils the laws have fixed in the solution `x`, and which nodes are taken
    /// as ground.
    pub fn remarks(&self, laws: &[&Law], ties: &[Tie], x: &[f64]) -> Vec<Remark> {
        // Two voltage sources in parallel may decide about a coil elsewhere.
        let has_own = |l: &Law| !self.islands_of(&[l]).is_empty() || !self.members_of(&[l], true).is_empty();
        let (passed, own): (Vec<&Law>, Vec<&Law>) = laws.iter().partition(|l| !l.others.is_empty() || !has_own(l));
        let (fed, plain): (Vec<&Law>, Vec<&Law>) = own.into_iter().partition(|l| l.regions.iter().any(|(r, _)| r.fed));
        let bare = self.bare(&plain);
        let (bare, plain): (Vec<&Law>, Vec<&Law>) = plain.into_iter().partition(|l| bare.contains(&l.row));
        let (floating, loose): (Vec<&Tie>, Vec<&Tie>) = ties.iter().partition(|t| t.noticed_by.is_some());
        let (groundless, loose): (Vec<&Tie>, Vec<&Tie>) = loose.into_iter().partition(|t| t.everywhere);
        let nodes = |ties: &[&Tie]| ties.iter().map(|t| describe(self.sys, t.node)).collect();
        let remark = |topic, names| Remark { topic, names, levels: Vec::new(), devices: Vec::new() };
        let passed_on = |topic, kind| {
            let about = |l: &Law| self.decides(l).into_iter().filter(|&u| self.sys.kind(u) == kind).collect::<Vec<_>>();
            let laws: Vec<&Law> = passed.iter().copied().filter(|l| !about(l).is_empty()).collect();
            let mut all: Vec<Unknown> = laws.iter().flat_map(|l| about(l)).collect();
            all.sort_unstable();
            all.dedup();
            Remark {
                topic,
                names: all.iter().map(|&u| describe(self.sys, u)).collect(),
                levels: all.iter().map(|&u| [x[u as usize]; 2]).collect(),
                devices: self.passing(&laws),
            }
        };
        let mut all = vec![
            remark(Topic::Islands, self.islands_of(&plain)),
            remark(Topic::Bare, self.islands_of(&bare)),
            remark(Topic::Rings, self.members_of(&plain, true)),
            remark(Topic::FedIslands, self.islands_of(&fed)),
            remark(Topic::FedRings, self.members_of(&fed, true)),
            passed_on(Topic::FedNodes, UnknownKind::Voltage),
            passed_on(Topic::FedCoils, UnknownKind::Current),
            remark(Topic::Loose, nodes(&loose)),
            remark(Topic::Groundless, nodes(&groundless)),
            Remark {
                topic: Topic::Floating,
                names: nodes(&floating),
                levels: Vec::new(),
                devices: self.devices(floating.iter().filter_map(|t| t.noticed_by).collect()),
            },
            self.ways(laws),
        ];
        all.iter_mut().for_each(|r| once(&mut r.names));
        all.retain(|r| !r.names.is_empty());
        all
    }

    /// The nodes of these laws at gates whose charge depends on the way there.
    fn ways(&self, laws: &[&Law]) -> Remark {
        let islands = laws.iter().flat_map(|l| &l.regions).map(|(r, _)| r).filter(|r| !r.is_ring());
        let open: HashSet<Unknown> = islands.flat_map(|r| &r.rows).map(|m| m.0).collect();
        let (mut names, mut devices) = (Vec::new(), Vec::new());
        for b in self.sys.batches.iter().filter(|b| !open.is_empty() && b.counts_along()) {
            for &id in &b.topology().devices {
                let d = &self.circuit.devices[id as usize];
                let Some(gate) = d.nodes.get(1).filter(|n| d.kind == Kind::Mosfet && open.contains(n)) else { continue };
                let level = d.model.map_or(1.0, |m| self.circuit.models[m as usize].params.get_or("level", 1.0));
                names.push(format!("'{}'", self.sys.name(*gate)));
                devices.push(format!("'{}' (level {level})", d.name));
            }
        }
        Remark { topic: Topic::Way, names, levels: Vec::new(), devices }
    }

    /// Those of these laws, by their rows, whose island has nothing but gates or a single
    /// terminal at its nodes. That is what a mistyped name of a net leaves behind.
    fn bare(&self, laws: &[&Law]) -> HashSet<Unknown> {
        let mut island: HashMap<Unknown, usize> = HashMap::new();
        for (k, law) in laws.iter().enumerate() {
            let islands = law.regions.iter().map(|(r, _)| r).filter(|r| !r.is_ring());
            island.extend(islands.flat_map(|r| &r.rows).map(|m| (m.0, k)));
        }
        let mut found = vec![(0, 0); laws.len()];
        for d in &self.circuit.devices {
            for (k, node) in d.nodes.iter().enumerate() {
                if let Some(&at) = island.get(node) {
                    found[at].0 += 1;
                    found[at].1 += u32::from(d.kind == Kind::Mosfet && k == 1);
                }
            }
        }
        let bare = |&(_, (all, gates)): &(&&Law, (u32, u32))| all == 1 || all > 0 && all == gates;
        laws.iter().zip(found).filter(bare).map(|(l, _)| l.row).collect()
    }

    /// The islands of these laws, each by one of its nodes. One may take part in several.
    fn islands_of(&self, laws: &[&Law]) -> Vec<String> {
        let mut islands: Vec<&Region> = laws.iter().flat_map(|l| &l.regions).map(|(r, _)| r).filter(|r| !r.is_ring()).collect();
        islands.sort_by_key(|r| r.rows.iter().map(|m| m.0).min());
        islands.dedup_by_key(|r| r.rows[0].0);
        let name = |r: &Region| {
            let nodes = self.nodes_of(&[r]);
            match nodes.len() {
                1 => nodes[0].clone(),
                n => format!("{} (with {} more node{})", nodes[0], n - 1, plural(n - 1)),
            }
        };
        islands.into_iter().map(name).collect()
    }

    /// A source that would drive a current into what is tied to ground.
    pub fn feeds_tied(&self, source: u32, tie: &Tie) -> Error {
        self.current_without_return(vec![self.sys.sources[source as usize].device], std::iter::once(tie.node))
    }
}

/// Something that rises for ever, because a law cannot hold.
pub(crate) struct Rise<'a> {
    pub law: &'a Law,
    /// What is left over in the sum of its equations.
    pub left: f64,
    /// What the charge or flux in each equation takes of it, and how the unknowns move, if
    /// that is known.
    pub taken: &'a [f64],
    pub motion: &'a [Vec<f64>],
}

enum Place<'a> {
    Region(&'a Region),
    /// Nodes and coils that only the matrix connects.
    Equations(Vec<Unknown>),
}

impl<'a> Rise<'a> {
    /// Where most is left over, and how much. This is an island or a ring if possible.
    fn place(&self) -> (Place<'a>, f64) {
        let law = self.law;
        let most = |shares: Vec<f64>| {
            let largest = shares.iter().map(|s| s.abs()).fold(1e-9 * self.left.abs(), f64::max);
            shares.iter().position(|s| s.abs() == largest)
        };
        if !self.taken.is_empty() {
            let share = |r: &Region| -r.rows.iter().map(|&(u, sign)| sign * self.taken[u as usize]).sum::<f64>();
            if let Some(k) = most(law.regions.iter().map(|(r, w)| w * share(r)).collect()) {
                return (Place::Region(&law.regions[k].0), share(&law.regions[k].0));
            }
            if let Some(k) = most(law.others.iter().map(|&(u, w)| w * self.taken[u as usize]).collect()) {
                let u = law.others[k].0;
                return (Place::Equations(vec![u]), -self.taken[u as usize]);
            }
        }
        match law.regions.first() {
            Some((region, w)) => (Place::Region(region), self.left / w),
            None => (Place::Equations(law.others.iter().map(|o| o.0).collect()), self.left),
        }
    }
}

struct Unsteady {
    why: String,
    what: &'static str,
    rises: bool,
    remedy: &'static str,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_and_lists_read_well() {
        assert_eq!(amount(-1e-3, "A"), "1 mA");
        assert_eq!((signed(-1e-3, "A"), signed(-0.0, "V")), ("-1 mA".into(), "0 V".into()));
        assert_eq!(amount(0.99999999999999989, "V"), "1 V");
        assert_eq!(amount(0.99999996e-9, "A"), "1 nA");
        assert_eq!(amount(0.9999999e-9, "A"), "999.9999 pA");
        assert_eq!(amount(2.5e4, "V"), "25 kV");
        assert_eq!(amount(1.23456789e-15, "A"), "1.2346 fA");
        assert_eq!(amount(1e-25, "A"), "1.000e-25 A");
        let names = |n: usize| (0..n).map(|k| format!("v{k}")).collect::<Vec<_>>();
        assert_eq!(list(&names(1)), "v0");
        assert_eq!(list(&names(3)), "v0, v1 and v2");
        assert_eq!(list(&names(12)), "v0, v1, v2, v3, v4, v5, v6, v7 and 4 more");
    }

    #[test]
    fn a_topic_occurs_once() {
        let remark = |topic, names: &[&str]| {
            let names = names.iter().map(|n| n.to_string()).collect();
            Remark { topic, names, levels: Vec::new(), devices: Vec::new() }
        };
        let about = |names: &[&str]| remark(Topic::Islands, names);
        let mut all = Vec::new();
        about(&["v(a)"]).join(&mut all);
        remark(Topic::Rings, &["l1"]).join(&mut all);
        about(&["v(b)", "v(a)"]).join(&mut all);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0], about(&["v(a)", "v(b)"]));
        let start = "no direct current reaches v(a) and v(b), so the charge decides about the voltages.";
        assert!(all[0].to_string().starts_with(start));
        assert!(about(&["v(a)"]).to_string().contains("about the voltage."));
    }

    #[test]
    fn levels_that_differ_become_a_range() {
        let remark = |levels: &[(&str, f64)], devices: &[&str]| Remark {
            topic: Topic::FedNodes,
            names: levels.iter().map(|l| l.0.to_string()).collect(),
            levels: levels.iter().map(|l| [l.1; 2]).collect(),
            devices: devices.iter().map(|d| d.to_string()).collect(),
        };
        let mut all = Vec::new();
        for (levels, by) in [
            (&[("v(a)", 1.0), ("v(b)", -2e-3)][..], &["g1"][..]),
            (&[("v(a)", 1.0), ("v(b)", 5e6)], &["g1"]),
            (&[("v(c)", 0.0), ("v(a)", 1.0 + 1e-12)], &["g2", "g1"]),
        ] {
            remark(levels, by).join(&mut all);
        }
        assert_eq!(all.len(), 1);
        let start = "no direct current fixes the levels v(a) = 1 V, v(b) = -2 mV to 5 MV and v(c) = 0 V. They follow from the \
                     charge that g1 and g2 would pass on";
        assert!(all[0].to_string().starts_with(start), "{}", all[0]);
        let one = remark(&[("v(a)", 1.0)], &[]).to_string();
        assert!(one.contains("the level v(a) = 1 V. It follows from the charge that controlled sources would"), "{one}");
    }
}
