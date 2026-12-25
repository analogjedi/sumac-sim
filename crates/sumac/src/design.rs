/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A circuit and everything that may differ between runs of it.

use crate::{Error, ErrorKind, Inputs};
use sumac_circuit::{Analysis, Circuit, Device, DeviceId, Integration, Kind, Source, Sweep, SweepTarget, Wave};
use sumac_netlist::{BinWidth, Deck, Dialect, Variant};
use std::path::{Path, PathBuf};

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

#[derive(Debug)]
enum Origin {
    Deck(Box<Deck>),
    Built(Box<Circuit>),
}

/// A circuit, from a netlist or built by the program, and the settings chosen
/// for it. Nothing is evaluated until a circuit is asked for.
#[derive(Debug)]
pub struct Design {
    origin: Origin,
    inputs: Inputs,
    temp: Option<f64>,
    seed: Option<u64>,
    params: Vec<(String, f64)>,
    options: Vec<(String, f64)>,
    /// Sources to be controlled from outside, with their starting values.
    externals: Vec<(String, Option<f64>)>,
}

impl Design {
    fn new(origin: Origin) -> Design {
        let inputs = match &origin {
            Origin::Deck(deck) => Inputs::new(deck.files()),
            Origin::Built(_) => Inputs::default(),
        };
        Design { origin, inputs, temp: None, seed: None, params: Vec::new(), options: Vec::new(), externals: Vec::new() }
    }

    /// Read a netlist file and everything it includes.
    pub fn load(path: &Path, how: &LoadOptions) -> Result<Design, Error> {
        Ok(Design::new(Origin::Deck(Box::new(with_room(|| Deck::load(path, &how.dialect()))??))))
    }
    /// Read a netlist held in memory. `name` is used in messages, and relative
    /// includes are looked for in its directory.
    pub fn parse(text: &str, name: &Path, how: &LoadOptions) -> Result<Design, Error> {
        Ok(Design::new(Origin::Deck(Box::new(with_room(|| Deck::parse(text, name, &how.dialect()))??))))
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
        *self = new;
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
    /// itl1 itl2 itl4 threads method` (0 trapezoidal, 1 Gear), or `temp` and
    /// `seed`.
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
        let temp = temp.or(self.temp);
        let mut c = match &self.origin {
            Origin::Deck(deck) => {
                let variant = Variant { temp, params: self.params.clone(), seed: self.seed };
                with_room(|| deck.elaborate(&variant))??
            }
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

/// Run a part of the netlist reader on a thread of its own. It recurses as
/// deeply as the netlist is nested, and a stack overflow on a caller's small
/// thread would end the whole process.
fn with_room<T: Send>(work: impl FnOnce() -> T + Send) -> Result<T, Error> {
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().stack_size(32 << 20).spawn_scoped(scope, work);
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
        "method" if v == 0.0 => o.method = Integration::Trapezoidal,
        "method" if v == 1.0 => o.method = Integration::Gear2,
        "method" if v == 2.0 => o.method = Integration::TrBdf2,
        "method" => return Err(Error::argument("option 'method' is 0 (trapezoidal) or 1 (Gear)")),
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
    for analysis in &c.analyses {
        let (nodes, devices): (Vec<u32>, Vec<u32>) = match analysis {
            Analysis::Noise { output, input, .. } => (vec![output.0, output.1], vec![*input]),
            Analysis::Dc { sweeps } => {
                let source = |s: &Sweep| match s.target {
                    SweepTarget::Source(d) => Some(d),
                    SweepTarget::Temperature => None,
                };
                (Vec::new(), sweeps.iter().filter_map(source).collect())
            }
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
