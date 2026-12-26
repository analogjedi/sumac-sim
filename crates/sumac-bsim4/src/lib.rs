//! The BSIM4 MOSFET model, versions 4.5 and 4.6.
//!
//! The equations are translated from BSIM4.5.0 and BSIM4.6.5 by the UC Berkeley
//! BSIM Research Group; see `LICENSE-BSIM4` for the copyright notice and terms.
//! The `version` of a card decides, as in ngspice. Among the SKY130 cards only
//! that of `pfet_20v0` asks for 4.6.
//!
//! Only the options that supported processes use are implemented. A model card
//! that asks for anything else is rejected with an error that says so.
//!
//! Numbers of equations, tables and figures are those of the manual of BSIM4v4.7
//! (2011), unless another edition is named.
//!
//! # Parameters out of range
//!
//! `paramchk = 1`, the default, pulls a few parameters back into the range where
//! the equations make sense. `paramchk = 0` uses them as given, which is what
//! ngspice does after `set ng_nomodcheck`; the start file of open_pdks says so.
//! Among the devices of SKY130 only `nfet_20v0_reverse_iso` depends on it. Every
//! repair is reported among the warnings.
//!
//! Without that protection, or where it does not reach (`lambda`, `pscbe1`),
//! binning and temperature can make parameters negative with which the equations
//! have no finite value at some voltages. The reference then computes NaN; here
//! the transistor is refused with the name of the parameter.
//!
//! # Negative thresholds
//!
//! Version 4.5 divides by `Vgsteff + 2 Vth` in the mobility. A transistor with a
//! negative threshold therefore carries no current at one gate voltage, unless its
//! card says `ud = 0`; the default is 1e14. Version 4.6 repaired this. Among the
//! SKY130 cards only those of `rf_pfet_01v8` can get there, near 3 V and 150 C.
//!
//! # Thermal noise of the channel
//!
//! With `tnoimod = 0`, the default of the model and the choice of all cards of GF180MCU, it
//! follows from the charge of the channel, by (10.9) and (10.10); in the manual of BSIM4.3.0
//! these are 9.2.1 and 9.2.2.
//!
//! With `tnoimod = 1` it follows equations 9.2.3 to 9.2.6 of the manual of BSIM4.3.0, whatever
//! the version of the card. A part of it, set by `rnoib`, is a noise voltage in series with the
//! source. The code of version 4.5, which ngspice runs, takes that part from the channel, but
//! then divides the noise of the source resistance where the manual adds to it. In saturation
//! `(rnoib/rnoia)^2` of the power is missing, 7 to 41 % with the cards of SKY130, and in a
//! closed switch up to all of it. Version 4.6 has this right and keeps that part within limits,
//! which hold here for version 4.5, too.
//!
//! Three things are in neither version. They take `Ids/Vdseff` as at least 1 nS a finger, which
//! makes a weaker channel too quiet; here it is what it is. Below threshold the part in series
//! with the source goes away with the charge of the channel. It would grow without end as the
//! channel vanishes, and shake the overlap and the junction: with cards of version 4.6 a
//! transistor that is off is the loudest of all in ngspice. And outside saturation that part goes
//! away with the voltage along the channel, as `Vds/Vdsat`. A channel without current is a
//! resistor in equilibrium. By the equations of the model it has no loss in its gate, so that a
//! noise there would be out of nothing, and it would matter which end is called the source. In
//! ngspice with cards of version 4.6 a closed switch of 20 um, which must leave 60 uV on 1 pF,
//! leaves 764 uV, and 214 uV with drain and source exchanged. The noise of the drain current is
//! the same with and without this.
//!
//! # Shot noise of the junctions
//!
//! The model has none. Here each junction has that of both directions of its current, see
//! `sumac_device::junction_noise`.

#![forbid(unsafe_code)]

mod batch;
mod card;
mod equations;
mod geometry;
pub mod limiting;
mod report;
mod setup;
mod stamp;
mod values_batch;
mod values_equations;
mod values_stamp;

use batch::{Batch, Member, Nodes, Shape};
use card::{Card, Junctions, GEOMODS, RGEOMODS};
use equations::Real;
use sumac_circuit::{Circuit, Device, DeviceId, Kind, ModelId, ModelKind};
use sumac_device::{BuildError, DeviceBuilder, System, Unknown, UnknownKind};
use sumac_num::F64s;
use report::NoiseParameters;
use setup::{Channel, Drawn, Edges, Key};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// Builds MOSFETs whose model card says `level = 54` (or 14).
pub struct Bsim4;

/// [`Bsim4`] with a choice of how many transistors are evaluated at a time.
/// Results do not depend on it, only speed does.
pub struct Bsim4Lanes<const W: usize>;

fn error(dev: &Device, message: impl Into<String>) -> BuildError {
    BuildError { device: dev.name.clone(), message: message.into() }
}

const MODELS: &str = "level 14 or 54 with version 4.5 or 4.6 (BSIM4)";

fn claims(circuit: &Circuit, dev: DeviceId) -> bool {
    let d = &circuit.devices[dev as usize];
    let Some(m) = d.model.map(|m| &circuit.models[m as usize]) else { return false };
    d.kind == Kind::Mosfet
        && matches!(m.kind, ModelKind::Nmos | ModelKind::Pmos)
        && matches!(m.params.get("level"), Some(l) if l == 54.0 || l == 14.0)
}

impl DeviceBuilder for Bsim4 {
    fn claims(&self, circuit: &Circuit, dev: DeviceId) -> bool {
        claims(circuit, dev)
    }
    fn mosfet_models(&self) -> Option<&'static str> {
        Some(MODELS)
    }
    fn build(&self, circuit: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        build::<F64s<4>>(circuit, devs, sys)
    }
}

impl<const W: usize> DeviceBuilder for Bsim4Lanes<W> {
    fn claims(&self, circuit: &Circuit, dev: DeviceId) -> bool {
        claims(circuit, dev)
    }
    fn mosfet_models(&self) -> Option<&'static str> {
        Some(MODELS)
    }
    fn build(&self, circuit: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        build::<F64s<W>>(circuit, devs, sys)
    }
}

/// Parameters of the device line that have limits; all others are the card's.
const INSTANCE_LIMITS: &[&str] = &["sc", "sca", "scb", "scc"];

/// Limits at a size and temperature that ngspice applies in its check of the
/// parameters, which `set ng_nomodcheck` switches off. It applies the others
/// where it works out the values for a temperature, whatever is set.
const CHECKED_LIMITS: &[&str] = &["a1", "a2", "prwg", "rdsw", "rdswmin", "ckappas", "ckappad", "scref"];

/// These include the edge along the gate. Where one is shorter than that, no side wall is
/// left: see `junction` in `setup.rs`.
const PERIMETERS: &[&str] = &["ps", "pd"];

/// Parameters of one device line.
struct Instance {
    drawn: Drawn,
    multiplier: f64,
    off: bool,
    /// Starting voltages of drain, gate and body relative to the source.
    ic: [f64; 3],
}

fn read_instance(circuit: &Circuit, dev: &Device, card: &Card) -> Result<Instance, BuildError> {
    let mut drawn = Drawn {
        l: 5e-6,
        w: 5e-6,
        nf: 1.0,
        source_area: None,
        drain_area: None,
        source_perimeter: None,
        drain_perimeter: None,
        source_squares: None,
        drain_squares: None,
        geomod: card.options.geomod,
        rgeomod: card.options.rgeomod,
        min_source: false,
        xgw: card.p.xgw,
        ngcon: card.p.ngcon,
        sa: 0.0,
        sb: 0.0,
        sd: None,
        sc: None,
        sca: None,
        scb: None,
        scc: None,
        delvto: 0.0,
        mulu0: 1.0,
        temp: 0.0,
    };
    let (mut multiplier, mut off, mut ic) = (1.0, false, [0.0; 3]);
    let (mut temp, mut dtemp) = (None, 0.0);
    let one_of = |name: &str, v: f64, values: &[f64]| match values {
        _ if values.contains(&v) => Ok(v as u8),
        [first, .., last] => Err(error(dev, format!("{name} = {v} must be a whole number from {first} to {last}"))),
        _ => unreachable!("lists have several values"),
    };
    for (name, v) in dev.params.iter() {
        if !v.is_finite() {
            return Err(error(dev, format!("{name} is {v}")));
        }
        match name.as_str() {
            "l" => drawn.l = v,
            "w" => drawn.w = v,
            "nf" => drawn.nf = v,
            "as" => drawn.source_area = Some(v),
            "ad" => drawn.drain_area = Some(v),
            "ps" => drawn.source_perimeter = Some(v),
            "pd" => drawn.drain_perimeter = Some(v),
            "nrs" => drawn.source_squares = Some(v),
            "nrd" => drawn.drain_squares = Some(v),
            "geomod" => drawn.geomod = one_of("geomod", v, GEOMODS)?,
            "rgeomod" => drawn.rgeomod = one_of("rgeomod", v, RGEOMODS)?,
            "min" => drawn.min_source = one_of("min", v, &[0.0, 1.0])? == 1,
            "xgw" => drawn.xgw = v,
            "ngcon" => drawn.ngcon = v,
            "sa" => drawn.sa = v,
            "sb" => drawn.sb = v,
            "sd" => drawn.sd = Some(v),
            "sc" => drawn.sc = Some(v),
            "sca" => drawn.sca = Some(v),
            "scb" => drawn.scb = Some(v),
            "scc" => drawn.scc = Some(v),
            "delvto" | "delvt0" => drawn.delvto = v,
            "mulu0" => drawn.mulu0 = v,
            "m" => multiplier = v,
            "off" => off = v != 0.0,
            "icvds" => ic[0] = v,
            "icvgs" => ic[1] = v,
            "icvbs" => ic[2] = v,
            "temp" => temp = Some(v),
            "dtemp" => dtemp = v,
            _ => return Err(error(dev, format!("unknown parameter '{name}'"))),
        }
    }
    for (name, v) in [("l", drawn.l), ("w", drawn.w), ("m", multiplier)] {
        if v <= 0.0 {
            return Err(error(dev, format!("{name} = {v} must be positive")));
        }
    }
    if drawn.nf < 1.0 || drawn.nf.fract() != 0.0 {
        return Err(error(dev, format!("nf = {} must be a whole number of fingers", drawn.nf)));
    }
    drawn.temp = temp.unwrap_or(circuit.options.temp + dtemp) + setup::ZERO_CELSIUS;
    if drawn.temp <= 0.0 {
        return Err(error(dev, format!("temperature is {} K", drawn.temp)));
    }
    Ok(Instance { drawn, multiplier, off, ic })
}

/// Distinct sets of constants, each computed when first asked for.
struct Sets<T> {
    index: HashMap<(ModelId, [Key; 2]), u32>,
    sets: Vec<T>,
}

impl<T> Sets<T> {
    fn new() -> Self {
        Sets { index: HashMap::new(), sets: Vec::new() }
    }
    fn get(&mut self, key: (ModelId, [Key; 2]), make: impl FnOnce() -> Result<T, String>) -> Result<u32, String> {
        if let Some(&known) = self.index.get(&key) {
            return Ok(known);
        }
        self.sets.push(make()?);
        self.index.insert(key, self.sets.len() as u32 - 1);
        Ok(self.sets.len() as u32 - 1)
    }
}

fn build<L: Real>(circuit: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
    let noise = circuit.analyses.iter().any(|a| matches!(a, sumac_circuit::Analysis::Noise { .. }));
    let mut cards: HashMap<ModelId, Card> = HashMap::new();
    let mut repaired = HashSet::new();
    let mut channels: Sets<Channel<f64>> = Sets::new();
    let mut noise_parameters = Vec::new();
    let mut edges: Sets<Edges<f64>> = Sets::new();
    let mut groups: BTreeMap<Shape, Vec<Member>> = BTreeMap::new();
    // Sets of edges with a perimeter that is too short, and the transistors that have one.
    let mut short = HashSet::new();
    let mut without_side_wall = Vec::new();

    for &id in devs {
        let dev = &circuit.devices[id as usize];
        let fail = |m: String| error(dev, m);
        if dev.nodes.len() != 4 {
            return Err(fail(format!("needs 4 nodes, has {}", dev.nodes.len())));
        }
        let Some(model) = dev.model else { return Err(fail("needs a model".into())) };
        if let std::collections::hash_map::Entry::Vacant(e) = cards.entry(model) {
            let card = Card::new(&circuit.models[model as usize], circuit.options.tnom).map_err(fail)?;
            for (parameter, value, used) in &card.repairs {
                let name = &circuit.models[model as usize].name;
                sys.warnings.push(format!(
                    "{}: model '{name}': {parameter} = {value} is out of range: {used} is used instead",
                    dev.name
                ));
            }
            e.insert(card);
        }
        let card = &cards[&model];
        let Instance { drawn, multiplier, off, ic } = read_instance(circuit, dev, card)?;
        let in_model = |m: String| fail(format!("model '{}': {m}", circuit.models[model as usize].name));
        let mut repairs = Vec::new();
        let channel = channels
            .get((model, drawn.channel_key()), || setup::prepare_channel(card, &drawn, &mut repairs))
            .map_err(in_model)?;
        let edge = edges.get((model, drawn.edges_key()), || setup::prepare_edges(card, &drawn, &mut repairs)).map_err(in_model)?;
        for (parameter, value, used) in repairs {
            if PERIMETERS.contains(&parameter) {
                short.insert(edge);
                continue;
            }
            let name = circuit.models[model as usize].name.as_str();
            // Every size and every copy of a subcircuit would repeat it. What a
            // device line says is another matter: each of its values is reported.
            let on_the_line = INSTANCE_LIMITS.contains(&parameter);
            if repaired.insert((name, parameter, on_the_line.then(|| value.to_bits()))) {
                if on_the_line {
                    sys.warnings.push(format!("{}: {parameter} = {value} is out of range: {used} is used instead", dev.name));
                    continue;
                }
                let check = if CHECKED_LIMITS.contains(&parameter) { " without 'set ng_nomodcheck'" } else { "" };
                sys.warnings.push(format!(
                    "{}: model '{name}': {parameter} = {value} is out of range at this size and temperature: \
                     {used} is used instead, as by ngspice{check}",
                    dev.name
                ));
            }
        }
        if short.contains(&edge) {
            without_side_wall.push(&dev.name);
        }
        if noise_parameters.len() < channels.sets.len() {
            noise_parameters.push(NoiseParameters::new(card, &drawn, &channels.sets[channel as usize]));
        }

        // Diffusion resistance in the channel equations needs no nodes of its
        // own, except for the part of the channel's noise that `tnoimod = 1` puts there.
        let split = card.options.external_rds || (noise && !card.options.charge_noise);
        let [source, drain] = setup::diffusion_resistances(card, &drawn).map_err(in_model)?;
        let shape = Shape {
            mobility_1: card.options.mobility_1,
            external_rds: card.options.external_rds,
            gate_network: card.options.gate_network,
            body_network: card.options.body_network,
            inner_drain: split || drain > 0.0,
            inner_source: split || source > 0.0,
            breakdown: card.options.junctions != Junctions::WithoutBreakdown,
        };
        let mut unknowns: Vec<Unknown> = dev.nodes.clone();
        for name in Nodes::new(shape).1 {
            unknowns.push(sys.add_unknown(format!("{}#{name}", dev.name), UnknownKind::Voltage));
        }
        let start = if off {
            [0.0; 3]
        } else if ic == [0.0; 3] {
            [0.1, channels.sets[channel as usize].start_vgs, 0.0]
        } else {
            ic.map(|v| v * card.sign)
        };
        groups.entry(shape).or_default().push(Member { device: id, channel, edges: edge, multiplier, unknowns, start });
    }
    if let Some(first) = without_side_wall.first() {
        let all = match without_side_wall.len() {
            1 => String::new(),
            n => format!(" ({n} such transistors in all)"),
        };
        sys.warnings.push(format!(
            "{first}: ps or pd is shorter than the edge along the gate, which is part of it: the side wall of that \
             junction counts as 0{all}. ngspice makes it negative before version 4.6 of the model"
        ));
    }
    let noise_parameters: Arc<[NoiseParameters]> = noise_parameters.into();
    for (shape, mut members) in groups {
        // Neighbours with equal constants let whole blocks share one copy.
        members.sort_by_key(|m| (m.channel, m.edges));
        let batch = Batch::<L>::new(shape, &members, &channels.sets, &edges.sets, noise_parameters.clone());
        sys.batches.push(Box::new(batch));
    }
    Ok(())
}
