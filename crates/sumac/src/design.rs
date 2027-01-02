/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A circuit and everything that may differ between runs of it.

use crate::changes::Changes;
use crate::{Error, ErrorKind, Inputs};
use sumac_circuit::{Analysis, Circuit, Device, DeviceId, Integration, Kind, Numeric, Preset, Source, SweepTarget, Wave};
use sumac_netlist::{BinWidth, Deck, Dialect, Steps, Variant};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// More than any machine has to offer, and few enough to be started.
const MOST_THREADS: usize = 256;

/// How to read a netlist.
#[derive(Clone, Debug, Default)]
pub struct LoadOptions {
    pub bin_width: BinWidth,
    pub include_dirs: Vec<PathBuf>,
}

impl LoadOptions {
    fn dialect(&self) -> Dialect {
        Dialect { bin_width: self.bin_width, include_dirs: self.include_dirs.clone() }
    }
}

#[derive(Clone, Debug)]
enum Origin {
    /// Shared by the runs of a sweep: it is read once and never changed.
    Deck(Arc<Deck>),
    Built(Box<Circuit>),
}

/// A circuit, from a netlist or built by the program, and the settings chosen
/// for it. Nothing is evaluated until a circuit is asked for. A copy shares the
/// text of the netlist and has its own settings.
#[derive(Clone, Debug)]
pub struct Design {
    origin: Origin,
    inputs: Inputs,
    temp: Option<f64>,
    seed: Option<u64>,
    params: Vec<(String, f64)>,
    options: Vec<(String, f64)>,
    /// Sources to be controlled from outside, with their starting values.
    externals: Vec<(String, Option<f64>)>,
    /// Values put in the place of the netlist's: `r1`, `m1[w]`, `rm(tc1)`.
    pub(crate) changes: Changes,
    /// What to record instead of what the netlist says, in the words of `.save`.
    pub(crate) saves: Option<Vec<String>>,
}

impl Design {
    fn new(origin: Origin) -> Design {
        let inputs = match &origin {
            Origin::Deck(deck) => Inputs::new(deck.files()),
            Origin::Built(_) => Inputs::default(),
        };
        Design {
            origin,
            inputs,
            temp: None,
            seed: None,
            params: Vec::new(),
            options: Vec::new(),
            externals: Vec::new(),
            changes: Changes::default(),
            saves: None,
        }
    }

    /// Read a netlist file and everything it includes.
    pub fn load(path: &Path, how: &LoadOptions) -> Result<Design, Error> {
        Ok(Design::new(Origin::Deck(Arc::new(with_room(|| Deck::load(path, &how.dialect()))??))))
    }
    /// Read a netlist held in memory. `name` is used in messages, and relative
    /// includes are looked for in its directory.
    pub fn parse(text: &str, name: &Path, how: &LoadOptions) -> Result<Design, Error> {
        Ok(Design::new(Origin::Deck(Arc::new(with_room(|| Deck::parse(text, name, &how.dialect()))??))))
    }
    pub fn from_circuit(circuit: Circuit) -> Design {
        Design::new(Origin::Built(Box::new(circuit)))
    }

    /// Replace the circuit but keep the settings chosen so far.
    pub fn replace_circuit(&mut self, mut new: Design) {
        new.temp = self.temp;
        new.seed = self.seed;
        new.params = std::mem::take(&mut self.params);
        new.options = std::mem::take(&mut self.options);
        new.externals = std::mem::take(&mut self.externals);
        new.changes = std::mem::take(&mut self.changes);
        new.saves = self.saves.take();
        *self = new;
    }

    /// The netlist, if the circuit was read from one.
    pub(crate) fn deck(&self) -> Option<&Deck> {
        match &self.origin {
            Origin::Deck(deck) => Some(deck),
            Origin::Built(_) => None,
        }
    }

    pub fn title(&self) -> &str {
        match &self.origin {
            Origin::Deck(deck) => deck.title(),
            Origin::Built(c) => &c.title,
        }
    }

    /// The files the circuit was read from.
    pub fn inputs(&self) -> &Inputs {
        &self.inputs
    }

    /// The circuit under construction, if it was not read from a netlist.
    pub fn built_mut(&mut self) -> Result<&mut Circuit, Error> {
        match &mut self.origin {
            Origin::Built(c) => Ok(c),
            Origin::Deck(_) => Err(Error::state("a circuit read from a netlist cannot be edited element by element")),
        }
    }

    /// Circuit temperature in Celsius, instead of the netlist's.
    pub fn set_temp(&mut self, celsius: f64) -> Result<(), Error> {
        if !(celsius > -273.15 && celsius.is_finite()) {
            return Err(Error::argument(format!("temperature {celsius} is not a temperature")));
        }
        self.temp = Some(celsius);
        Ok(())
    }
    /// Seed of the random functions.
    pub fn set_seed(&mut self, seed: u64) {
        self.seed = Some(seed);
    }
    /// Value of a top-level netlist parameter.
    pub fn set_param(&mut self, name: &str, value: f64) -> Result<(), Error> {
        if !value.is_finite() {
            return Err(Error::argument(format!("parameter '{name}' must be finite")));
        }
        self.params.retain(|p| !p.0.eq_ignore_ascii_case(name));
        self.params.push((name.to_ascii_lowercase(), value));
        Ok(())
    }

    /// Override one solver setting: `reltol vntol abstol chgtol gmin trtol tnom
    /// itl1 itl2 itl4 threads method` (0 trapezoidal, 1 Gear, 2 TR-BDF2), `numeric`
    /// (0 strict, 1 certified), `preset` (0 golden, 1 accurate, 2 fast) and `stability`
    /// (0, 1 or 2), or `temp` and `seed`.
    pub fn set_option(&mut self, name: &str, value: f64) -> Result<(), Error> {
        let name = name.to_ascii_lowercase();
        match name.as_str() {
            "temp" => return self.set_temp(value),
            "seed" => {
                self.set_seed(whole(&name, value)? as u64);
                return Ok(());
            }
            _ => {}
        }
        apply(&mut sumac_circuit::Options::default(), &name, value)?;
        self.options.retain(|o| o.0 != name);
        self.options.push((name, value));
        Ok(())
    }

    /// Let the program drive an independent source. It starts at `initial`, or
    /// at the source's DC value if it has one.
    pub fn set_external(&mut self, source: &str, initial: Option<f64>) {
        let source = source.to_ascii_lowercase();
        self.externals.retain(|e| e.0 != source);
        self.externals.push((source, initial));
    }

    /// The flat circuit, at `temp` if given (as a temperature sweep needs).
    pub fn circuit_at(&self, temp: Option<f64>) -> Result<Circuit, Error> {
        self.work_out(temp, None)
    }

    /// The circuit for one analysis, in the words of its card without the dot:
    /// `["tran", "1n", "10u"]`. It takes the place of the netlist's analyses, and sources that
    /// leave out times get them from it.
    pub fn circuit_for(&self, words: &[&str]) -> Result<Circuit, Error> {
        let read = |c: &Circuit| sumac_netlist::analysis(words, c).map_err(Error::argument);
        let mut timing = None;
        if words.first().is_some_and(|w| w.eq_ignore_ascii_case("tran")) {
            // It names nothing of the circuit.
            if let Analysis::Tran { step, stop, .. } = read(&Circuit::default())? {
                timing = Some((step, stop));
            }
        }
        let mut c = self.work_out(None, timing)?;
        c.analyses = vec![read(&c)?];
        c.warnings.extend(words.split_first().and_then(|(name, rest)| sumac_netlist::left_out(name, &rest.join(" "))));
        Ok(c)
    }

    /// What a run of the netlist gets from this design.
    fn variant(&self, temp: Option<f64>, timing: Option<(f64, f64)>) -> Variant {
        let (params, changes, saves) = (self.params.clone(), self.changes.list.clone(), self.saves.clone());
        let gmin = self.options.iter().find(|o| o.0 == "gmin").map(|o| o.1);
        Variant { temp, params, seed: self.seed, gmin, changes, saves, timing }
    }

    /// What the netlist is to be run over, without what this design has a value for.
    pub(crate) fn loops(&self) -> Result<Steps, Error> {
        match &self.origin {
            Origin::Deck(deck) => Ok(with_room(|| deck.steps(&self.variant(self.temp, None)))??),
            Origin::Built(_) => Ok(Steps::default()),
        }
    }

    /// The option `threads`, if it was set for this design.
    pub(crate) fn threads(&self) -> Option<usize> {
        self.options.iter().find(|o| o.0 == "threads").map(|o| o.1 as usize)
    }

    fn work_out(&self, temp: Option<f64>, timing: Option<(f64, f64)>) -> Result<Circuit, Error> {
        sumac_num::math::usual_rounding().map_err(Error::unsupported)?;
        let temp = temp.or(self.temp);
        let mut c = match &self.origin {
            Origin::Deck(deck) => with_room(|| deck.elaborate(&self.variant(temp, timing)))??,
            Origin::Built(c) => {
                if let Some((name, _)) = self.params.first() {
                    return Err(Error::state(format!(
                        "parameter '{name}': only a circuit read from a netlist has parameters"
                    )));
                }
                (**c).clone()
            }
        };
        self.settle(&mut c, temp).map_err(|e| e.after(&c.warnings))?;
        Ok(c)
    }
    /// Give the circuit what was chosen for this design, and check it.
    fn settle(&self, c: &mut Circuit, temp: Option<f64>) -> Result<(), Error> {
        if let Some(t) = temp {
            c.options.temp = t;
        }
        if let Some(s) = self.seed {
            c.options.seed = s;
        }
        for (name, value) in &self.options {
            apply(&mut c.options, name, *value)?;
        }
        for (name, initial) in &self.externals {
            make_external(c, name, *initial)?;
        }
        check(c)?;
        if c.options.threads > MOST_THREADS {
            return Err(Error::argument(format!(
                "option 'threads': at most {MOST_THREADS}, not {}",
                c.options.threads
            )));
        }
        if c.options.numeric == Numeric::Certified {
            let msg = "numeric=certified runs the strict path in this version".to_string();
            if !c.warnings.contains(&msg) {
                c.warnings.push(msg);
            }
        }
        if c.options.preset == Preset::Accurate {
            let msg = "preset=accurate runs the golden path in this version".to_string();
            if !c.warnings.contains(&msg) {
                c.warnings.push(msg);
            }
        }
        Ok(())
    }
    /// The first source that the netlist leaves to the program (`external`) and
    /// that the program has not given a value.
    pub(crate) fn undriven<'c>(&self, circuit: &'c Circuit) -> Option<&'c Device> {
        circuit.devices.iter().find(|d| {
            let external = matches!(d.source, Some(Source { wave: Some(Wave::External { .. }), .. }));
            external && matches!(self.origin, Origin::Deck(_)) && !self.externals.iter().any(|e| e.0 == d.name)
        })
    }
    pub fn circuit(&self) -> Result<Circuit, Error> {
        self.circuit_at(None)
    }
}

/// The stack of a thread that reads a netlist, in bytes. It recurses as deeply as the netlist is
/// nested.
pub(crate) const STACK: usize = 32 << 20;

thread_local! {
    static ROOM: Cell<bool> = const { Cell::new(false) };
}

/// Say that this thread has been started with a stack of [`STACK`].
pub(crate) fn has_room() {
    ROOM.set(true);
}

/// Do `work` on a thread with a stack that every netlist fits on, unless this thread is one. A
/// stack overflow on a caller's small thread would end the whole process.
///
/// Reading a netlist does this by itself, and working one out does it again. A program that does more
/// than that puts all of it in here: then the analysis stays on the core that has read the netlist.
/// Going back to a thread that waited can mean a core that is asleep, which took 3 to 7 ms on a PC,
/// as long as the run of a small circuit.
pub fn with_room<T: Send>(work: impl FnOnce() -> T + Send) -> Result<T, Error> {
    if ROOM.get() {
        return Ok(work());
    }
    std::thread::scope(|scope| {
        let work = || {
            has_room();
            work()
        };
        let thread = std::thread::Builder::new().stack_size(STACK).spawn_scoped(scope, work);
        let thread = thread.map_err(|e| Error::io("cannot start a thread to read the netlist", e))?;
        Ok(thread.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
    })
}

fn whole(name: &str, v: f64) -> Result<f64, Error> {
    if v >= 0.0 && v.fract() == 0.0 && v <= 9.0e15 {
        Ok(v)
    } else {
        Err(Error::argument(format!("option '{name}' needs a whole number, not {v}")))
    }
}

fn apply(o: &mut sumac_circuit::Options, name: &str, v: f64) -> Result<(), Error> {
    let positive = || {
        if v > 0.0 && v.is_finite() {
            Ok(v)
        } else {
            Err(Error::argument(format!("option '{name}' needs a positive number, not {v}")))
        }
    };
    let count = || whole(name, v).and_then(|_| positive()).map(|v| v as usize);
    match name {
        "reltol" => o.reltol = positive()?,
        "vntol" => o.vntol = positive()?,
        "abstol" => o.abstol = positive()?,
        "chgtol" => o.chgtol = positive()?,
        "trtol" => o.trtol = positive()?,
        "gmin" if v >= 0.0 && v.is_finite() => o.gmin = v,
        "tnom" if v > -273.15 && v.is_finite() => o.tnom = v,
        "gmin" | "tnom" => return Err(Error::argument(format!("option '{name}' cannot be {v}"))),
        "itl1" => o.itl1 = count()?,
        "itl2" => o.itl2 = count()?,
        "itl4" => o.itl4 = count()?,
        "threads" => o.threads = whole(name, v)? as usize,
        "stability" if v == 0.0 || v == 1.0 || v == 2.0 => o.stability = v as usize,
        "stability" => return Err(Error::argument("option 'stability' is 0 (never ask), 1 or 2 (whatever it takes)")),
        "method" if v == 0.0 => o.method = Integration::Trapezoidal,
        "method" if v == 1.0 => o.method = Integration::Gear2,
        "method" if v == 2.0 => o.method = Integration::TrBdf2,
        "method" => return Err(Error::argument("option 'method' is 0 (trapezoidal), 1 (Gear) or 2 (TR-BDF2)")),
        "numeric" if v == 0.0 => o.numeric = Numeric::Strict,
        "numeric" if v == 1.0 => o.numeric = Numeric::Certified,
        "numeric" => return Err(Error::argument("option 'numeric' is 0 (strict) or 1 (certified)")),
        "preset" if v == 0.0 => o.preset = Preset::Golden,
        "preset" if v == 1.0 => o.preset = Preset::Accurate,
        "preset" if v == 2.0 => o.preset = Preset::Fast,
        "preset" => return Err(Error::argument("option 'preset' is 0 (golden), 1 (accurate) or 2 (fast)")),
        _ => return Err(Error::argument(format!("unknown option '{name}'"))),
    }
    Ok(())
}

fn make_external(c: &mut Circuit, name: &str, initial: Option<f64>) -> Result<(), Error> {
    let id = c.find_device(name).ok_or_else(|| Error::argument(format!("there is no device '{name}'")))?;
    if !matches!(c.devices[id as usize].kind, Kind::VSource | Kind::ISource) {
        return Err(Error::argument(format!("'{name}' is not an independent source")));
    }
    control(c, id, initial)
}

/// Hand an independent source to the program. It starts at `initial`, or at the
/// value an operating point would use.
pub(crate) fn control(c: &mut Circuit, id: DeviceId, initial: Option<f64>) -> Result<(), Error> {
    let d = &mut c.devices[id as usize];
    let source = d.source.get_or_insert(Source::dc(0.0));
    let initial = initial.unwrap_or_else(|| source.dc_value());
    if !initial.is_finite() {
        return Err(Error::argument(format!("'{}' needs a finite starting value", d.name)));
    }
    source.dc = None;
    source.wave = Some(Wave::External { initial });
    Ok(())
}

/// Catch references that point nowhere before a model trips over them. A netlist
/// reader never makes these; a program building a circuit can.
fn check(c: &Circuit) -> Result<(), Error> {
    let bad = |d: &str, what: String| Err(Error::new(ErrorKind::Build, format!("{d}: {what}")));
    // Names become fields of a raw file, where white space separates fields.
    let nodes = (1..c.node_count()).map(|n| c.node_name(n as u32));
    let unusable = |n: &&str| n.is_empty() || n.chars().any(|ch| ch.is_whitespace() || ch.is_control());
    if let Some(name) = nodes.chain(c.devices.iter().map(|d| d.name.as_str())).find(unusable) {
        return Err(Error::new(
            ErrorKind::Build,
            format!("{name:?} cannot be a name: it is empty or has white space or control characters"),
        ));
    }
    for d in &c.devices {
        if let Some(n) = d.nodes.iter().find(|&&n| n as usize >= c.node_count()) {
            return bad(&d.name, format!("there is no node number {n}"));
        }
        if d.model.is_some_and(|m| m as usize >= c.models.len()) {
            return bad(&d.name, "refers to a model that does not exist".into());
        }
        for &other in &d.controls {
            let Some(o) = c.devices.get(other as usize) else {
                return bad(&d.name, format!("there is no device number {other}"));
            };
            let wanted = match d.kind {
                Kind::Cccs | Kind::Ccvs | Kind::Switch => Kind::VSource,
                Kind::Mutual => Kind::Inductor,
                _ => continue,
            };
            if o.kind != wanted {
                return bad(&d.name, format!("'{}' cannot control it: it must be a {wanted:?}", o.name));
            }
        }
    }
    let source = |target: SweepTarget| match target {
        SweepTarget::Source(d) => Some(d),
        SweepTarget::Temperature => None,
    };
    for analysis in &c.analyses {
        let (nodes, devices): (Vec<u32>, Vec<u32>) = match analysis {
            Analysis::Noise { output, input, .. } => (vec![output.0, output.1], vec![*input]),
            Analysis::Dc { sweeps } => (Vec::new(), sweeps.iter().filter_map(|s| source(s.target)).collect()),
            Analysis::DcList { sweeps } => (Vec::new(), sweeps.iter().filter_map(|s| source(s.target)).collect()),
            _ => continue,
        };
        if nodes.iter().any(|&n| n as usize >= c.node_count()) || devices.iter().any(|&d| d as usize >= c.devices.len())
        {
            return Err(Error::argument("an analysis names a node or a device that does not exist"));
        }
    }
    let nodes = c.ics.iter().chain(&c.nodesets);
    if nodes.map(|p| p.0).any(|n| n == 0 || n as usize >= c.node_count()) {
        return Err(Error::argument("an initial condition names ground or a node that does not exist"));
    }
    Ok(())
}

/// Position of a device that a user named.
pub(crate) fn device(c: &Circuit, name: &str) -> Result<DeviceId, Error> {
    c.find_device(&name.to_ascii_lowercase()).ok_or_else(|| Error::argument(format!("there is no device '{name}'")))
}

#[cfg(test)]
mod tests {
    use super::with_room;
    use std::thread::current;

    #[test]
    fn a_thread_that_has_room_is_not_left() {
        let here = current().id();
        let (outer, inner) = with_room(|| (current().id(), with_room(|| current().id()).unwrap())).unwrap();
        assert!(outer != here && inner == outer);
        assert!(with_room(|| current().id()).unwrap() != here, "the caller has no more room than before");
    }
}
