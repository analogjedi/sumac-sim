/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The transistor that SPICE's MOSFET levels 1 to 3 have in common around their channels: four terminals,
//! resistances at all of them, two junctions, overlaps, and the capacitances of Meyer at the gate. A level adds the
//! law of its channel, see [`Level`]: `mos1.rs`, `mos2.rs`, `mos3.rs`.
//!
//! Like all of these levels it follows ngspice 47 (`src/spicelib/devices/mos1`, `mos2`, `mos3`: copyright 1990 Regents of the
//! University of California, author 1985 Thomas L. Quarles, modified 2000 AlansFixes; the noise: author 1987 Gary W. Ng),
//! restated with exact slopes. In a few places the code there does something else than the models as they are documented; here
//! the models count:
//!
//! * The junctions follow the ideal law at every voltage. There, the current of level 1 has a jump at -3 kT/q.
//! * `rd = 0` or `rs = 0` on a card with `rsh` means no resistance. There, it cuts the transistor off.
//! * The channel is as noisy as its conductance also where it is a closed switch, and the junctions
//!   have shot noise.
//! * What PSpice adds to these cards counts: resistances in series with the gate (`rg`) and the body (`rb`) and along
//!   the channel (`rds`), and of the junctions the slope `n`, the transit time `tt`, and the current `jssw` and the
//!   potential `pbsw` of their side walls. There, they are passed over.
//! * What the capacitances of the gate take up is counted along the way, see [`crate::meyer`].

use crate::card::constants::CELSIUS;
use crate::card::{multiplier, temperature, Card, Cards, Names};
use crate::compact::{parameters, Batch, BranchNoise, Flow, Instance, Lanes, Model, Pack, SeriesResistor, Shape};
use crate::meyer;
use crate::mos_parts::{self as parts, acting, Heat, Junction, Noise, Prepared, Size, VBS, VDS, VGS};
use crate::{error, only};
use sumac_circuit::{Circuit, Device, DeviceId, Kind, ModelKind};
use sumac_device::{BuildError, System, UnknownKind};
use sumac_num::{Dual, Lane, LaneWith, MaskOps};
use std::collections::{BTreeMap, HashSet};
use std::marker::PhantomData;

/// One of the levels: what its cards may say, and the law of its channel. Voltages are those of an NMOS.
pub(crate) trait Level: Send + Sync + Sized + 'static {
    const NUMBER: u8;
    const NAMES: Names;
    /// See [`Model::COST`].
    const COST: f64;
    /// One transistor at its size and temperature, with all its copies.
    type Params<L: Lane>: Copy;

    /// Whether the card can be one, and what of it is to no purpose. Asked once for each card.
    fn check(d: &Device, card: &Card, tnom: f64) -> Result<Vec<String>, BuildError>;
    fn parameters(site: &Site, warnings: &mut Vec<String>) -> Result<Self::Params<f64>, BuildError>;

    fn around<L: Lane>(p: &Self::Params<L>) -> &Around<L>;
    /// How far the channel is turned on, seen from the side that acts as source: `vds` is not negative.
    fn gate<L: Lane, const V: usize>(p: &Self::Params<L>, v: [Dual<L, V>; 3]) -> Gate<L, V>;
    /// The current of the channel, and the same as [`Level::gate`].
    fn channel<L: Lane, const V: usize>(p: &Self::Params<L>, v: [Dual<L, V>; 3]) -> (Dual<L, V>, Gate<L, V>);
    /// See [`sumac_device::DeviceBatch::bend`]: the channel's part in it.
    fn bend(_: &Self::Params<f64>) -> f64 {
        f64::INFINITY
    }
}

/// How far the gate has turned the channel on.
pub(crate) struct Gate<L, const V: usize> {
    /// The gate voltage at which it turns on.
    pub von: Dual<L, V>,
    /// How far the gate is above it.
    pub vgst: Dual<L, V>,
    /// From this drain voltage on the channel is saturated. What is below 0 V means 0.
    pub vdsat: Dual<L, V>,
}

/// A transistor on its way to its parameters.
pub(crate) struct Site<'a> {
    pub d: &'a Device,
    pub card: &'a Card,
    pub size: Size,
    pub m: f64,
    /// -1 for a PMOS.
    pub sign: f64,
    pub t: Heat,
}

parameters! {
    /// All of a transistor but its channel.
    Around {
        /// How many there are.
        copies: L,
        phi: L,
        /// Capacitance of the oxide, and of the overlaps with source, drain and body.
        cox: L,
        cgso: L,
        cgdo: L,
        cgbo: L,
        drain: Junction<L>,
        source: Junction<L>,
        /// In series with drain, source, gate and body, and along the channel.
        conductance_d: L,
        conductance_s: L,
        conductance_g: L,
        conductance_b: L,
        conductance_ds: L,
        noise: Noise<L>,
        // Where Newton's method starts.
        start_vgs: L,
        start_vds: L,
        start_vbs: L,
    }
}

impl Site<'_> {
    pub fn fault(&self, what: String) -> BuildError {
        error(self.d, format!("model '{}': {what}", self.card.name))
    }

    /// An edge of the channel, given how it is computed.
    pub fn edge(&self, name: &str, formula: &str, v: f64) -> Result<f64, BuildError> {
        if v > 0.0 {
            return Ok(v);
        }
        Err(error(self.d, format!("the channel {name} {formula} is {} m; it must be positive", parts::show(v))))
    }

    /// For a channel `l` long and `w` wide. `side` is the default of `mjsw`, and `noisy` the size that counts for the
    /// flicker noise.
    pub fn around(
        &self,
        [l, w]: [f64; 2],
        noisy: [f64; 2],
        p: &Prepared,
        side: f64,
        warnings: &mut Vec<String>,
    ) -> Result<Around<f64>, BuildError> {
        let Site { d, card, size, m, sign, t } = self;
        let [drain, source] = size.junctions(card, side, *m, *t, warnings).map_err(|e| self.fault(e))?;
        let [conductance_d, conductance_s, conductance_g, conductance_b, conductance_ds] = size.series(card, *m);
        // What the line says, if it says anything. Else a transistor just turned on, as in ngspice.
        let given = ["icvgs", "icvds", "icvbs"].map(|name| sign * d.params.get_or(name, 0.0));
        let start = if d.params.get_or("off", 0.0) != 0.0 {
            [0.0; 3]
        } else if given.iter().any(|v| *v != 0.0) {
            given
        } else {
            [p.vto, 0.0, -1.0]
        };
        Ok(Around {
            copies: *m,
            phi: p.phi,
            cox: p.oxide * l * w * m,
            cgso: card.or("cgso", 0.0) * m * w,
            cgdo: card.or("cgdo", 0.0) * m * w,
            cgbo: card.or("cgbo", 0.0) * m * l,
            drain,
            source,
            conductance_d,
            conductance_s,
            conductance_g,
            conductance_b,
            conductance_ds,
            noise: Noise::new(card, *t, noisy, p.oxide, *m),
            start_vgs: start[0],
            start_vds: start[1],
            start_vbs: start[2],
        })
    }
}

/// Whether this device is a MOSFET with a card of its own kind for which `level` holds.
pub(crate) fn claims(circuit: &Circuit, dev: DeviceId, level: impl Fn(&sumac_circuit::Params) -> bool) -> bool {
    let d = &circuit.devices[dev as usize];
    let card = d.model.map(|m| &circuit.models[m as usize]);
    d.kind == Kind::Mosfet && card.is_some_and(|c| KINDS.contains(&c.kind) && level(&c.params))
}

pub(crate) const KINDS: &[ModelKind] = &[ModelKind::Nmos, ModelKind::Pmos];

/// Build the transistors of one level.
pub(crate) fn build<C: Level>(circuit: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError>
where
    C::Params<Lanes>: Pack<Lanes, One = C::Params<f64>>,
{
    let mut cards = Cards::new(circuit, &const { C::NAMES });
    let mut groups: BTreeMap<Structure, Vec<Instance<C::Params<f64>>>> = BTreeMap::new();
    // The cards that were read, and what was taken from them for which every transistor would
    // say the same.
    let mut told = HashSet::new();
    for &device in devs {
        let d = &circuit.devices[device as usize];
        only(
            d,
            &["l", "w", "ad", "as", "pd", "ps", "nrd", "nrs", "m", "temp", "dtemp", "off", "icvds", "icvgs", "icvbs"],
        )?;
        if d.nodes.len() != 4 {
            return Err(error(d, format!("needs 4 nodes (drain, gate, source, body), has {}", d.nodes.len())));
        }
        let m = multiplier(d)?;
        if m == 0.0 {
            continue;
        }
        let card = cards.of(d)?;
        let of_circuit = &circuit.models[d.model.expect("it has a card") as usize];
        let nominal = card.get("tnom").unwrap_or(circuit.options.tnom) + CELSIUS;
        if told.insert((d.model, "")) {
            let more = C::check(d, card, nominal)?;
            sys.warnings.extend(parts::idle_parameters(card, &of_circuit.params, &C::NAMES, C::NUMBER));
            sys.warnings.extend(more);
        }
        let size = Size::read(d, card, |name, note| {
            if told.insert((d.model, name)) {
                sys.warnings.push(note);
            }
        })?;
        let pmos = of_circuit.kind == ModelKind::Pmos;
        let t = Heat { now: temperature(circuit, d)?, nominal };
        let site = Site { d, card, size, m, sign: if pmos { -1.0 } else { 1.0 }, t };
        if nominal <= 0.0 {
            return Err(site.fault(format!("tnom is {} Celsius", parts::show(nominal - CELSIUS))));
        }
        let params = C::parameters(&site, &mut sys.warnings)?;
        let around = C::around(&params);
        let structure = Structure {
            pmos,
            meyer: around.cox > 0.0,
            rd: around.conductance_d > 0.0,
            rs: around.conductance_s > 0.0,
            rg: around.conductance_g > 0.0,
            rb: around.conductance_b > 0.0,
            rds: around.conductance_ds > 0.0,
        };
        let mut unknowns = d.nodes.clone();
        let inner = [(structure.rd, "drain"), (structure.rs, "source"), (structure.rg, "gate"), (structure.rb, "body")];
        for (present, name) in inner {
            if present {
                unknowns.push(sys.add_unknown(format!("{}#{name}", d.name), UnknownKind::Voltage));
            }
        }
        groups.entry(structure).or_default().push(Instance { device, unknowns, params });
    }
    for (structure, instances) in groups {
        let model = Transistor::<C> { polarity: structure.polarity(), meyer: structure.meyer, level: PhantomData };
        sys.batches.push(Box::new(Batch::<_, 3, 6, 5>::new(model, structure.shape(), &instances)));
    }
    Ok(())
}

/// Transistors that agree in all of this share a batch.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Structure {
    pmos: bool,
    /// Whether the gate has Meyer's capacitances.
    meyer: bool,
    rd: bool,
    rs: bool,
    rg: bool,
    rb: bool,
    rds: bool,
}

// Branches. Those of the gate carry charge alone.
const GATE_SOURCE: usize = 0;
const GATE_DRAIN: usize = 1;
const GATE_BODY: usize = 2;
const CHANNEL: usize = 3;
const BODY_SOURCE: usize = 4;
const BODY_DRAIN: usize = 5;

impl Structure {
    fn polarity(self) -> f64 {
        if self.pmos {
            -1.0
        } else {
            1.0
        }
    }

    fn shape(self) -> Shape {
        let [drain, gate, source, body] = [0, 1, 2, 3];
        let mut n_local = 4;
        let mut resistors = Vec::new();
        let mut inner = |which: usize, present: bool, outer: u8, label| {
            if !present {
                return outer;
            }
            n_local += 1;
            resistors.push(SeriesResistor { which, ends: (outer, n_local - 1), label });
            n_local - 1
        };
        let (d, s) = (inner(0, self.rd, drain, "rd"), inner(1, self.rs, source, "rs"));
        let (gate, body) = (inner(2, self.rg, gate, "rg"), inner(3, self.rb, body, "rb"));
        if self.rds {
            // The inner end first: it leads nowhere into the device, and holds nothing there.
            resistors.push(SeriesResistor { which: 4, ends: (d.max(s), d.min(s)), label: "rds" });
        }
        let all = vec![VGS, VDS, VBS];
        // Without Meyer's capacitances only the overlaps are left, each a function of its own voltage.
        let gate_to = |own: &[usize]| if self.meyer { all.clone() } else { own.to_vec() };
        Shape {
            n_local: n_local as usize,
            n_private: n_local as usize - 4,
            inputs: vec![(gate, s), (d, s), (body, s)],
            branches: vec![
                ((gate, s), gate_to(&[VGS])),
                ((gate, d), gate_to(&[VGS, VDS])),
                ((gate, body), gate_to(&[VGS, VBS])),
                ((d, s), all.clone()),
                ((body, s), vec![VBS]),
                ((body, d), vec![VDS, VBS]),
            ],
            resistors,
            capacitors: vec![],
            polarity: self.polarity(),
        }
    }
}

struct Transistor<C> {
    polarity: f64,
    meyer: bool,
    level: PhantomData<C>,
}

/// Meyer's capacitances from the gate to source, drain and body.
#[inline(always)]
fn gate<C: Level, L: LaneWith<Dual<L, 3>>>(p: &C::Params<L>, v: [Dual<L, 3>; 3]) -> [Dual<L, 3>; 3] {
    let (seen, forward) = acting(v);
    let (on, around) = (C::gate(p, seen), C::around(p));
    let [near, far, body] = meyer::capacitances(on.vgst, seen[VDS], on.vdsat, around.phi, around.cox);
    [Dual::select(forward, near, far), Dual::select(forward, far, near), body]
}

/// The part of the characteristics in which Meyer's capacitances are there.
#[inline(always)]
fn region<C: Level, L: Lane>(p: &C::Params<L>, v: [L; 3]) -> L {
    let (seen, forward) = acting(v.map(Dual::<L, 0>::constant));
    let on = C::gate(p, seen);
    meyer::region(on.vgst.v, seen[VDS].v, on.vdsat.v, forward, C::around(p).phi)
}

/// The voltages of the three branches of the gate.
#[inline(always)]
fn from_gate<L: Lane, const V: usize>(v: [Dual<L, V>; 3]) -> [Dual<L, V>; 3] {
    [v[VGS], v[VGS] - v[VDS], v[VGS] - v[VBS]]
}

/// The charges that are functions of the voltages: of the overlaps and of the junctions.
#[inline(always)]
fn charges<L: LaneWith<Dual<L, 3>>>(p: &Around<L>, v: [Dual<L, 3>; 3]) -> [Dual<L, 3>; 6] {
    let [gs, gd, gb] = from_gate(v);
    let mut q = [Dual::constant(L::splat(0.0)); 6];
    q[GATE_SOURCE] = gs * p.cgso;
    q[GATE_DRAIN] = gd * p.cgdo;
    q[GATE_BODY] = gb * p.cgbo;
    q[BODY_SOURCE] = p.source.charge(v[VBS]);
    q[BODY_DRAIN] = p.drain.charge(v[VBS] - v[VDS]);
    q
}

impl<C: Level> Model<3, 6, 5> for Transistor<C> {
    type Params<L: Lane> = C::Params<L>;
    const LIMITED: usize = 3;
    const COST: f64 = C::COST;
    const INTERNALS: &'static [&'static str] = &[
        "id", "ibd", "ibs", "vgs", "vds", "vbs", "vbd", "von", "vth", "vdsat", "gm", "gds", "gmbs", "gmb", "gbd", "gbs",
        "cgs", "cgd", "cgb", "cbd", "cbs",
    ];
    const CHARGE_ONLY: &'static [usize] = &[GATE_SOURCE, GATE_DRAIN, GATE_BODY];

    fn bend(&self, p: &C::Params<f64>) -> f64 {
        let around = C::around(p);
        around.source.bend().min(around.drain.bend()).min(C::bend(p))
    }

    fn counts_along(&self) -> bool {
        self.meyer
    }

    #[inline(always)]
    fn flows<L: LaneWith<Dual<L, 3>>>(&self, p: &C::Params<L>, v: [Dual<L, 3>; 3], gmin: f64, with_charges: bool) -> [Flow<L, 3>; 6] {
        let nothing = Dual::constant(L::splat(0.0));
        let (seen, forward) = acting(v);
        let ids = C::channel(p, seen).0;
        let p = C::around(p);
        // One for each copy, as if each stood in the netlist.
        let gmin = p.copies * gmin;
        let mut i = [nothing; 6];
        i[CHANNEL] = Dual::select(forward, ids, -ids);
        i[BODY_SOURCE] = p.source.current(v[VBS], gmin);
        i[BODY_DRAIN] = p.drain.current(v[VBS] - v[VDS], gmin);
        let q = if with_charges { charges(p, v) } else { [nothing; 6] };
        std::array::from_fn(|k| Flow { i: i[k], q: q[k] })
    }

    #[inline(always)]
    fn count_from<L: LaneWith<Dual<L, 3>>>(&self, p: &C::Params<L>, v: [Dual<L, 3>; 3], from: [L; 3], flows: &mut [Flow<L, 3>; 6]) {
        for (flow, before) in flows.iter_mut().zip(charges(C::around(p), from.map(Dual::constant))) {
            flow.q = flow.q - before;
        }
        let (here, there) = (region::<C, L>(p, v.map(|v| v.v)), region::<C, L>(p, from));
        let bends = here.is_lt(there).or(here.is_gt(there));
        for (flow, more) in flows.iter_mut().zip(meyer::taken(v, from, |v| gate::<C, L>(p, v), from_gate, bends)) {
            flow.q = flow.q + more;
        }
    }

    fn start<L: Lane>(&self, p: &C::Params<L>) -> [L; 3] {
        let p = C::around(p);
        [p.start_vgs, p.start_vds, p.start_vbs]
    }

    #[inline(always)]
    fn limit<L: Lane>(&self, p: &C::Params<L>, v: [L; 3], old: [L; 3]) -> [L; 3] {
        let (seen, _) = acting(old.map(Dual::<L, 0>::constant));
        let around = C::around(p);
        parts::limit_with(v, old, C::gate(p, seen).von.v, [&around.source, &around.drain])
    }

    #[inline(always)]
    fn conductances<L: Lane>(&self, p: &C::Params<L>) -> [L; 5] {
        let p = C::around(p);
        [p.conductance_d, p.conductance_s, p.conductance_g, p.conductance_b, p.conductance_ds]
    }

    fn four_kt<L: Lane>(&self, p: &C::Params<L>) -> L {
        C::around(p).noise.four_kt
    }

    fn noise<L: LaneWith<Dual<L, 3>>>(&self, p: &C::Params<L>, v: &[L; 3], flows: &[Flow<L, 3>; 6]) -> Vec<BranchNoise<L>> {
        let (ids, on, vds) = seen::<C, L>(p, v);
        let [gm, gds, _] = ids.d;
        let p = C::around(p);
        vec![
            p.noise.channel(CHANNEL, [ids.v, gm, gds, vds, on.vdsat.v.max(L::splat(0.0))]),
            p.noise.junction(BODY_SOURCE, &flows[BODY_SOURCE], v[VBS], "ibs"),
            p.noise.junction(BODY_DRAIN, &flows[BODY_DRAIN], v[VBS] - v[VDS], "ibd"),
        ]
    }

    /// The values and signs of ngspice: voltages and currents are those of an NMOS, but `von`,
    /// `vth` and `vdsat` are the transistor's own.
    fn internals<L: LaneWith<Dual<L, 3>>>(&self, p: &C::Params<L>, v: &[L; 3], _: &[L; 5], flows: &[Flow<L, 3>; 6]) -> Vec<L> {
        let (ids, on, _) = seen::<C, L>(p, v);
        let [gm, gds, gmbs] = ids.d;
        let sign = self.polarity;
        let [gs, gd, gb] = gate::<C, L>(p, std::array::from_fn(|k| Dual::constant(v[k])));
        let p = C::around(p);
        let [source, drain] = [&flows[BODY_SOURCE], &flows[BODY_DRAIN]];
        vec![
            flows[CHANNEL].i.v - drain.i.v,
            drain.i.v,
            source.i.v,
            v[VGS],
            v[VDS],
            v[VBS],
            v[VBS] - v[VDS],
            on.von.v * sign,
            on.von.v * sign,
            on.vdsat.v.max(L::splat(0.0)) * sign,
            gm,
            gds,
            gmbs,
            gmbs,
            drain.i.d[VBS],
            source.i.d[VBS],
            gs.v + p.cgso,
            gd.v + p.cgdo,
            gb.v + p.cgbo,
            drain.q.d[VBS],
            source.q.d[VBS],
        ]
    }
}

/// The current of the channel with the slopes by the voltages as seen from the side that acts as source, how
/// far it is turned on, and the voltage along it.
fn seen<C: Level, L: LaneWith<Dual<L, 3>>>(p: &C::Params<L>, v: &[L; 3]) -> (Dual<L, 3>, Gate<L, 3>, L) {
    let (seen, _) = acting::<L, 3>(std::array::from_fn(|k| Dual::constant(v[k])));
    let (ids, on) = C::channel(p, std::array::from_fn(|k| Dual::input(seen[k].v, k)));
    (ids, on, seen[VDS].v)
}
