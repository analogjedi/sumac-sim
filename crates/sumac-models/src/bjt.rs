/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Bipolar transistor: which model a card means, and the Gummel-Poon model, SPICE level 1.
//! Levels 4 and 9 are VBIC, in `vbic.rs`.

use crate::card::constants::{CELSIUS, K, Q};
use crate::card::{multiplier, positive, temperature, Card, Cards, Names};
use crate::compact::{parameters, Batch, BranchNoise, Flow, Instance, Model, SeriesResistor, Shape, NOWHERE};
use crate::junction::{self, at_temperature, critical_voltage, hold, silicon_gap, thermal_voltage, Depletion};
use crate::{error, only, vbic};
use sumac_circuit::{Circuit, Device, DeviceId, Kind, ModelCard, ModelKind};
use sumac_device::{BuildError, DeviceBuilder, System, UnknownKind};
use sumac_num::{real, Dual, Lane, LaneWith, MaskOps};
use std::collections::BTreeMap;
use std::f64::consts::PI;

const QUASI_SATURATION: &str = "quasi-saturation";

pub(crate) const NAMES: Names = Names {
    kinds: &[ModelKind::Npn, ModelKind::Pnp],
    what: "bipolar transistor",
    known: &[
        "level", "subs", "tnom", "is", "ibe", "ibc", "iss", "bf", "nf", "vaf", "ikf", "ise", "ne", "br", "nr", "var",
        "ikr", "isc", "nc", "ns", "nkf", "rb", "irb", "rbm", "re", "rc", "cje", "vje", "mje", "cjc", "vjc", "mjc",
        "xcjc", "cjs", "vjs", "mjs", "fc", "tf", "xtf", "vtf", "itf", "ptf", "tr", "xtb", "eg", "xti", "kf", "af",
        "tlev", "tlevc", "tbf1", "tbf2", "tbr1", "tbr2", "tikf1", "tikf2", "tikr1", "tikr2", "tirb1", "tirb2", "tnc1",
        "tnc2", "tne1", "tne2", "tnf1", "tnf2", "tnr1", "tnr2", "tns1", "tns2", "trb1", "trb2", "trc1", "trc2", "tre1",
        "tre2", "trm1", "trm2", "tvaf1", "tvaf2", "tvar1", "tvar2", "titf1", "titf2", "ttf1", "ttf2", "ttr1", "ttr2",
        "tmje1", "tmje2", "tmjc1", "tmjc2", "tmjs1", "tmjs2", "tis1", "tis2", "tise1", "tise2", "tisc1", "tisc2",
        "tiss1", "tiss2", "cte", "ctc", "cts", "tvje", "tvjc", "tvjs", "vbe_max", "vbc_max", "vce_max", "pd_max",
        "ic_max", "ib_max", "te_max",
    ],
    aliases: &[
        ("tref", "tnom"),
        ("va", "vaf"),
        ("vb", "var"),
        ("ik", "ikf"),
        ("c2", "ise"),
        ("c4", "isc"),
        ("nk", "nkf"),
        ("pe", "vje"),
        ("me", "mje"),
        ("pc", "vjc"),
        ("mc", "mjc"),
        ("ps", "vjs"),
        ("ms", "mjs"),
        ("csub", "cjs"),
        ("ccs", "cjs"),
        ("trb", "trb1"),
        ("trc", "trc1"),
        ("tre", "tre1"),
    ],
    unsupported: &[
        ("rco", QUASI_SATURATION),
        ("vo", QUASI_SATURATION),
        ("gamma", QUASI_SATURATION),
        ("qco", QUASI_SATURATION),
        ("quasimod", QUASI_SATURATION),
        ("vg", QUASI_SATURATION),
        ("cn", QUASI_SATURATION),
        ("d", QUASI_SATURATION),
        ("rth0", "self-heating"),
    ],
    ignored: &["dcap", "gap1", "gap2"],
};

/// The levels of the VBIC model: ngspice reads both the same way.
const VBIC: [f64; 2] = [4.0, 9.0];

/// The names that the card of a bipolar transistor may contain, after its level. A name that
/// belongs to the other model says so, because the level is then what is wrong.
fn names(card: &ModelCard) -> Result<&'static Names, String> {
    if !NAMES.kinds.contains(&card.kind) {
        return Ok(&NAMES);
    }
    let level = card.params.get("level").unwrap_or(1.0);
    let (names, other, whose) = if level == 1.0 {
        (&NAMES, &vbic::NAMES, "the VBIC model, which needs level=4".to_string())
    } else if VBIC.contains(&level) {
        (&vbic::NAMES, &NAMES, format!("the Gummel-Poon model, level 1, and this card has level={level}"))
    } else {
        let xyce = if [10.0, 11.0, 12.0].contains(&level) {
            ": that is VBIC 1.3 as Xyce numbers it; VBIC 1.2 is level 4 or 9"
        } else {
            ""
        };
        return Err(format!("model '{}' has level={level}, which is not supported{xyce}", card.name));
    };
    if VBIC.contains(&level) {
        vbic::not_1_3(card)?;
    }
    let knows = |names: &Names, name: &str| names.all().any(|n| n == name);
    match card.params.iter().find(|(n, _)| !knows(names, n.as_str()) && knows(other, n.as_str())) {
        Some((n, _)) => Err(format!("model '{}' has an unknown parameter '{n}': it belongs to {whose}", card.name)),
        None => Ok(names),
    }
}

/// Builder for all bipolar transistors.
pub struct Bjt;

impl DeviceBuilder for Bjt {
    fn claims(&self, circuit: &Circuit, dev: DeviceId) -> bool {
        circuit.devices[dev as usize].kind == Kind::Bjt
    }

    fn build(&self, circuit: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        let mut cards = Cards::choosing(circuit, names);
        let mut vbic = vbic::Transistors::default();
        let mut groups: BTreeMap<Structure, Vec<Instance<Params<f64>>>> = BTreeMap::new();
        for &device in devs {
            let d = &circuit.devices[device as usize];
            let level = d.model.and_then(|m| circuit.models[m as usize].params.get("level"));
            let is_vbic = level.is_some_and(|l| VBIC.contains(&l));
            let known: &[&str] = &["area", "m", "temp", "dtemp", "off", "icvbe", "icvce", "areab", "areac"];
            only(d, if is_vbic { &known[..7] } else { known })?;
            let model = d.model.map(|m| &circuit.models[m as usize]);
            if let (5, false, Some(model)) = (d.nodes.len(), is_vbic, model) {
                // A level that does not exist is what is wrong in the first place.
                cards.of(d)?;
                let why = "a fifth node, for temperature, needs a VBIC model, level 4 or 9";
                return Err(error(d, format!("{why}; model '{}' is not one", model.name)));
            }
            if d.nodes.len() != 4 && !(is_vbic && d.nodes.len() == 5) {
                return Err(error(
                    d,
                    format!("needs 4 nodes (collector, base, emitter, substrate), has {}", d.nodes.len()),
                ));
            }
            if d.params.get("icvbe").or(d.params.get("icvce")).is_some() {
                return Err(error(d, "initial voltages are not supported here; set them on the nodes with .ic"));
            }
            let m = multiplier(d)?;
            if m == 0.0 {
                continue;
            }
            let pnp = d.model.is_some_and(|m| circuit.models[m as usize].kind == ModelKind::Pnp);
            if is_vbic {
                vbic.add(circuit, device, cards.of(d)?, m, pnp, sys)?;
                continue;
            }
            let (structure, params) = parameters(circuit, d, cards.of(d)?, m, pnp, &mut sys.warnings)?;
            let mut unknowns = d.nodes.clone();
            for (present, name, kind) in [
                (structure.rc, "collector", UnknownKind::Voltage),
                (structure.rb, "base", UnknownKind::Voltage),
                (structure.re, "emitter", UnknownKind::Voltage),
                (structure.delayed, "transport", UnknownKind::Current),
                (structure.delayed, "transport_rate", UnknownKind::Current),
            ] {
                if present {
                    unknowns.push(sys.add_unknown(format!("{}#{name}", d.name), kind));
                }
            }
            groups.entry(structure).or_default().push(Instance { device, unknowns, params });
        }
        for (structure, instances) in groups {
            let model = Transistor { polarity: structure.polarity(), vertical: structure.vertical };
            let shape = structure.shape();
            sys.batches.push(if structure.delayed {
                Box::new(Batch::<_, 6, 8, 2>::new(model, shape, &instances))
            } else {
                Box::new(Batch::<_, 4, 6, 2>::new(model, shape, &instances))
            });
        }
        vbic.build(circuit, sys);
        Ok(())
    }
}

/// Transistors that differ only in numbers share a batch; those that differ in
/// one of these do not.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Structure {
    pnp: bool,
    /// Whether the substrate junction is at the collector or, in a lateral
    /// transistor, at the base.
    vertical: bool,
    rc: bool,
    rb: bool,
    re: bool,
    /// Part of the base-collector capacitance is outside the base resistance.
    external: bool,
    /// The transport current is delayed.
    delayed: bool,
}

// Controlling voltages.
const VBE: usize = 0;
const VBC: usize = 1;
const VSUB: usize = 2;
/// Across the base resistance.
const VBB: usize = 3;
/// With excess phase, the delayed transport current from emitter to collector
/// and its change during a third of the delay are unknowns of their own.
const DELAYED: usize = 4;
const RATE: usize = 5;

// Branches.
const BASE_EMITTER: usize = 0;
const BASE_COLLECTOR: usize = 1;
const TRANSPORT: usize = 2;
const BASE: usize = 3;
const EXTERNAL: usize = 4;
const SUBSTRATE: usize = 5;
/// Not branches of the network but the equations of those two unknowns.
const DELAY_EQUATION: usize = 6;
const RATE_EQUATION: usize = 7;

/// Convergence of equations that belong to a current unknown is judged like that
/// of a voltage. The equations of the delay are currents, so state them in
/// microamperes to have them solved as well as Kirchhoff's law.
const DELAY_SCALE: f64 = 1e6;

impl Structure {
    fn polarity(self) -> f64 {
        if self.pnp {
            -1.0
        } else {
            1.0
        }
    }

    fn shape(self) -> Shape {
        let [collector, base, emitter, s] = [0, 1, 2, 3];
        let mut n_local = 4;
        let mut inner = |present: bool, otherwise: u8| {
            if present {
                n_local += 1;
                n_local - 1
            } else {
                otherwise
            }
        };
        let (c, b, e) = (inner(self.rc, collector), inner(self.rb, base), inner(self.re, emitter));
        let (delayed, rate) = (inner(self.delayed, NOWHERE), inner(self.delayed, NOWHERE));

        let only_if = |present: bool, pair| if present { pair } else { (NOWHERE, NOWHERE) };
        let substrate = if self.vertical { (s, c) } else { (b, s) };
        let mut inputs = vec![(b, e), (b, c), substrate, only_if(self.rb, (base, b))];
        let mut branches = vec![
            ((b, e), vec![VBE, VBC]),
            ((b, c), vec![VBC]),
            ((c, e), vec![VBE, VBC]),
            (only_if(self.rb, (base, b)), vec![VBE, VBC, VBB]),
            (only_if(self.external, (base, c)), vec![VBC, VBB]),
            (substrate, vec![VSUB]),
        ];
        if self.delayed {
            inputs.extend([(delayed, NOWHERE), (rate, NOWHERE)]);
            branches[TRANSPORT].1.push(DELAYED);
            branches.push(((delayed, NOWHERE), vec![VBE, VBC, DELAYED, RATE]));
            branches.push(((rate, NOWHERE), vec![DELAYED, RATE]));
        }
        let mut resistors = Vec::new();
        for (which, present, ends, label) in [(0, self.rc, (collector, c), "rc"), (1, self.re, (emitter, e), "re")] {
            if present {
                resistors.push(SeriesResistor { which, ends, label });
            }
        }
        let n_private = n_local as usize - 4;
        Shape {
            n_local: n_local as usize,
            n_private,
            inputs,
            branches,
            resistors,
            capacitors: vec![],
            polarity: self.polarity(),
        }
    }
}

parameters! {
    /// One transistor at its temperature, area and multiplier included.
    Params {
        /// Transport from emitter to collector and back: saturation currents
        /// and emission coefficients times kT/q.
        is_forward: L,
        vte_forward: L,
        is_reverse: L,
        vte_reverse: L,
        /// The ideal part of the base current relative to the transport current.
        inv_beta_forward: L,
        inv_beta_reverse: L,
        /// The other part of the base current: recombination in the junctions.
        is_leak_e: L,
        vte_leak_e: L,
        is_leak_c: L,
        vte_leak_c: L,
        is_substrate: L,
        vte_substrate: L,
        /// Base width modulation.
        inv_early_forward: L,
        inv_early_reverse: L,
        /// High injection, and the exponent of its effect.
        inv_knee_forward: L,
        inv_knee_reverse: L,
        rolloff: L,
        /// Base resistance: what always remains, what may vanish, and the base
        /// current at which half of that is gone (zero if it follows the base
        /// charge instead).
        rb_min: L,
        rb_rest: L,
        irb: L,
        transit_forward: L,
        transit_reverse: L,
        /// Growth of the forward transit time with bias.
        transit_growth: L,
        inv_transit_voltage: L,
        transit_current: L,
        /// Delay of the transport current, seconds.
        delay: L,
        be: Depletion<L>,
        bc: Depletion<L>,
        external: Depletion<L>,
        substrate: Depletion<L>,
        conductance_c: L,
        conductance_e: L,
        start: L,
        critical: L,
        critical_reverse: L,
        critical_substrate: L,
        multiplier: L,
        four_kt: L,
        /// Flicker noise is `flicker |ib|^flicker_exponent / f`.
        flicker: L,
        flicker_exponent: L,
    }
}

fn parameters(
    c: &Circuit,
    d: &Device,
    card: &Card,
    m: f64,
    pnp: bool,
    warnings: &mut Vec<String>,
) -> Result<(Structure, Params<f64>), BuildError> {
    let choice = |name: &str, default: f64, allowed: &[f64]| match card.or(name, default) {
        v if allowed.contains(&v) => Ok(v),
        v => Err(error(d, format!("model '{}' has {name}={v}, which is not supported", card.name))),
    };
    let tlev = choice("tlev", 0.0, &[0.0, 1.0, 3.0])?;
    let tlevc = choice("tlevc", 0.0, &[0.0, 1.0])?;
    let vertical = choice("subs", if pnp { -1.0 } else { 1.0 }, &[1.0, -1.0])? == 1.0;

    let area = d.params.get_or("area", 1.0);
    let (area_b, area_c) = (d.params.get_or("areab", area), d.params.get_or("areac", area));
    for a in [area, area_b, area_c] {
        if a.is_nan() || a <= 0.0 {
            return Err(error(d, format!("has an area of {a}")));
        }
    }
    // In a vertical transistor the collector junction lies under the base and
    // the substrate junction under the collector; in a lateral one it is the
    // other way round.
    let (area_bc, area_sub) = if vertical { (area_b, area_c) } else { (area_c, area_b) };
    let (area, area_bc, area_sub) = (area * m, area_bc * m, area_sub * m);

    let t = temperature(c, d)?;
    let tnom = card.get("tnom").unwrap_or(c.options.tnom) + CELSIUS;
    let (vt, dt) = (thermal_voltage(t), t - tnom);
    // Parameters with a linear and a quadratic coefficient, called like
    // tvaf1 and tvaf2. A result below zero means the card is used far outside
    // the temperatures it was made for.
    let polynomial = |coefficient: &str| {
        let term = |order: &str| card.or(&format!("{coefficient}{order}"), 0.0);
        1.0 + term("1") * dt + term("2") * dt * dt
    };
    let tempered = |name: &str, default: f64, coefficient: &str| {
        let value = card.or(name, default) * polynomial(coefficient);
        if value >= 0.0 {
            Ok(value)
        } else {
            Err(error(d, format!("{name} of model '{}' is {value} at {:.2} Celsius", card.name, t - CELSIUS)))
        }
    };
    let emission = |name: &str, default: f64, coefficient: &str| match tempered(name, default, coefficient)? {
        n if n > 0.0 => Ok(n * vt),
        _ => Err(error(d, format!("{name} of model '{}' must be positive", card.name))),
    };
    // Zero stands for infinity in these.
    let inverse = |name: &str, coefficient: &str, size: f64| {
        let value = tempered(name, 0.0, coefficient)?;
        Ok(if value > 0.0 { 1.0 / (value * size) } else { 0.0 })
    };

    // Saturation currents. The leakage ones may be given relative to `is`.
    let is = card.or("is", 1e-16);
    let leakage = |name: &str| match card.or(name, 0.0) {
        i if i > 1e-4 => i * is,
        i => i,
    };
    let growth = (t / tnom - 1.0) * card.or("eg", 1.11) / vt + card.or("xti", 3.0) * real::ln(t / tnom);
    let current = |i: f64, n: f64, coefficient: &str| match tlev {
        3.0 if i > 0.0 => real::pow(i, polynomial(coefficient)),
        3.0 => 0.0,
        _ => i * real::exp(growth / n),
    };
    let (nf, nr) = (positive(d, card, "nf", 1.0)?, positive(d, card, "nr", 1.0)?);
    let junctions = card.get("ibe").zip(card.get("ibc"));
    let (is_forward, is_reverse, is_substrate) = match junctions {
        Some((ibe, ibc)) => (
            area * current(ibe, nf, "tis"),
            area_bc * current(ibc, nr, "tis"),
            area_sub * current(card.or("iss", 0.0), nr, "tiss"),
        ),
        None => {
            let is = area * current(is, 1.0, "tis");
            (is, is, area * current(card.or("iss", 0.0), 1.0, "tiss"))
        }
    };
    let beta_growth = match tlev {
        0.0 => real::pow(t / tnom, card.or("xtb", 0.0)),
        1.0 => 1.0 + card.or("xtb", 0.0) * dt,
        _ => 1.0,
    };
    let leakage = |name: &str, n: &str, default: f64, coefficient: &str, size: f64| {
        let i = current(leakage(name), positive(d, card, n, default)?, coefficient);
        Ok(size * if tlev == 3.0 { i } else { i / beta_growth })
    };
    let beta = |name: &str, default: f64, coefficient: &str| {
        let own = ["1", "2"].iter().any(|order| card.get(&format!("{coefficient}{order}")).is_some());
        let beta = card.or(name, default) * if own { polynomial(coefficient) } else { beta_growth };
        if beta > 0.0 {
            Ok(beta)
        } else {
            Err(error(d, format!("{name} of model '{}' is {beta} at {:.2} Celsius", card.name, t - CELSIUS)))
        }
    };

    let fc = card.or("fc", 0.5).min(0.9999);
    let mut layer = |x: &str, default_m: f64, size: f64, fc: f64| {
        let get = |prefix: &str, default: f64| card.or(&format!("{prefix}{x}"), default);
        let m = (get("mj", default_m) * polynomial(&format!("tmj{x}"))).min(0.999);
        let (own, c) = (get("vj", 0.75), get("cj", 0.0) * size);
        let (potential, c) = if tlevc == 0.0 {
            at_temperature(t, tnom, silicon_gap, own, c, m)
        } else {
            (own - get("tvj", 0.0) * dt, c * (1.0 + get("ct", 0.0) * dt))
        };
        let name = format!("vj{x}");
        let potential = if c == 0.0 { potential } else { hold(potential, [&card.name, &name], own, t, warnings) };
        Depletion::new(c, potential, m, fc).map_err(|e| error(d, format!("{e} (model '{}', cj{x})", card.name)))
    };
    let be = layer("e", 0.33, area, fc)?;
    let bc = layer("c", 0.33, area_bc, fc)?;
    let inside = card.or("xcjc", 1.0);
    if !(0.0..=1.0).contains(&inside) {
        return Err(error(d, format!("model '{}' has xcjc={inside}, not a fraction", card.name)));
    }

    let rb = tempered("rb", 0.0, "trb")? / area;
    let rb_min = if card.get("rbm").is_some() {
        tempered("rbm", 0.0, "trm")? / area
    } else {
        card.or("rb", 0.0) * polynomial("trm") / area
    };
    let (rc, re) = (tempered("rc", 0.0, "trc")? / area, tempered("re", 0.0, "tre")? / area);
    let delay = card.or("ptf", 0.0) * PI / 180.0 * card.or("tf", 0.0);
    if delay < 0.0 {
        return Err(error(d, format!("model '{}' has a negative excess phase", card.name)));
    }
    let external = bc.c * (1.0 - inside);
    let structure = Structure {
        pnp,
        vertical,
        rc: rc > 0.0,
        rb: rb > 0.0,
        re: re > 0.0,
        external: external > 0.0,
        delayed: delay > 0.0,
    };

    let vte_forward = emission("nf", 1.0, "tnf")?;
    let vte_reverse = emission("nr", 1.0, "tnr")?;
    let vte_substrate = emission("ns", 1.0, "tns")?;
    // Limiting concerns a single device, however many are in parallel, and goes by
    // the steepness of each junction: with `nf` = 0.1, steps that suit `kT/q` never
    // arrive.
    let critical = critical_voltage(is_forward / m, vte_forward);
    let off = d.params.get_or("off", 0.0) != 0.0;
    let af = card.or("af", 1.0);
    let params = Params {
        is_forward,
        vte_forward,
        is_reverse,
        vte_reverse,
        inv_beta_forward: 1.0 / beta("bf", 100.0, "tbf")?,
        inv_beta_reverse: 1.0 / beta("br", 1.0, "tbr")?,
        is_leak_e: leakage("ise", "ne", 1.5, "tise", area)?,
        vte_leak_e: emission("ne", 1.5, "tne")?,
        is_leak_c: leakage("isc", "nc", 2.0, "tisc", area_bc)?,
        vte_leak_c: emission("nc", 2.0, "tnc")?,
        is_substrate,
        vte_substrate,
        inv_early_forward: inverse("vaf", "tvaf", 1.0)?,
        inv_early_reverse: inverse("var", "tvar", 1.0)?,
        inv_knee_forward: inverse("ikf", "tikf", area)?,
        inv_knee_reverse: inverse("ikr", "tikr", area)?,
        rolloff: positive(d, card, "nkf", 0.5)?.min(1.0),
        rb_min,
        rb_rest: rb - rb_min,
        irb: tempered("irb", 0.0, "tirb")? * area,
        transit_forward: tempered("tf", 0.0, "ttf")?,
        transit_reverse: tempered("tr", 0.0, "ttr")?,
        transit_growth: card.or("xtf", 0.0),
        inv_transit_voltage: card.nonzero("vtf").map_or(0.0, |v| 1.0 / (1.44 * v)),
        transit_current: tempered("itf", 0.0, "titf")? * area,
        delay,
        be,
        bc: Depletion { c: bc.c * inside, ..bc },
        external: Depletion { c: external, ..bc },
        substrate: layer("s", 0.0, area_sub, 0.0)?,
        conductance_c: if structure.rc { 1.0 / rc } else { 0.0 },
        conductance_e: if structure.re { 1.0 / re } else { 0.0 },
        start: if off || critical.is_infinite() { 0.0 } else { critical },
        critical,
        critical_reverse: critical_voltage(is_reverse / m, vte_reverse),
        critical_substrate: critical_voltage(is_substrate / m, vte_substrate),
        multiplier: m,
        four_kt: 4.0 * K * t,
        flicker: card.or("kf", 0.0) * real::pow(m, 1.0 - af),
        flicker_exponent: af,
    };
    Ok((structure, params))
}

/// What is left of the variable part of the base resistance when the base
/// current, `x` times `irb`, crowds at the edge of the emitter. SPICE defines it
/// as
///
/// ```text
/// 3 (tan z - z) / (z tan^2 z)     z = (sqrt(1 + 14.59025 x) - 1) / (2.4317 sqrt(x))
/// ```
///
/// which loses all its digits for small currents. With `r = (z / pi)^2` and the
/// expansion `1 - z cot z = 2 (zeta(2) r + zeta(4) r^2 + zeta(6) r^3 + ...)` it
/// does not.
#[inline(always)]
fn crowding<L: Lane, const V: usize>(x: Dual<L, V>) -> Dual<L, V> {
    const A: f64 = 14.59025;
    const B: f64 = 2.4317;
    /// zeta(2k) - 1; the ones that are split off add up to `1 / (1 - r)`.
    const ZETA: [f64; 14] = [
        0.6449340668482264,
        0.08232323371113819,
        0.01734306198444914,
        0.00407735619794434,
        0.0009945751278180853,
        0.0002460865533080483,
        6.124813505870483e-05,
        1.528225940865187e-05,
        3.81729326499984e-06,
        9.539620338727962e-07,
        2.38450502727733e-07,
        5.960818905125948e-08,
        1.4901554828365043e-08,
        3.725334024788457e-09,
    ];
    let constant = |x: f64| Dual::constant(L::splat(x));
    let one = L::splat(1.0);
    let x = x.max(constant(0.0));
    let root = (x * L::splat(A) + one).sqrt() + one;
    let r = x * L::splat((A / (B * PI)).sq()) / root.sq();
    let series = ZETA.iter().rev().fold(constant(0.0), |sum, &z| sum * r + L::splat(z));
    let s = (series + (constant(1.0) - r).recip()) * L::splat(2.0);
    (constant(1.0) - r * s) * s * L::splat(3.0 / (PI * PI))
}

/// Current of a junction with the saturation current `is`, which may be missing.
#[inline(always)]
fn junction<L: LaneWith<Dual<L, V>>, const V: usize>(v: Dual<L, V>, is: L, vte: L) -> Dual<L, V> {
    let zero = L::splat(0.0);
    L::cond(is.is_gt(zero), || junction::ideal(v, vte) * is, || Dual::constant(zero))
}

/// What passes the base from the emitter and what passes it from the collector, less the
/// saturation current each, and the charge that is in their way, relative to that at zero bias.
#[inline(always)]
fn through_the_base<L: LaneWith<Dual<L, V>>, const V: usize>(
    p: &Params<L>,
    vbe: Dual<L, V>,
    vbc: Dual<L, V>,
) -> [Dual<L, V>; 3] {
    let one = L::splat(1.0);
    let forward = junction(vbe, p.is_forward, p.vte_forward);
    let reverse = junction(vbc, p.is_reverse, p.vte_reverse);
    // A base that is about to be punched through is far outside what the model
    // describes, but must not turn currents round.
    let width = one - vbc * p.inv_early_forward - vbe * p.inv_early_reverse;
    let width = width.max(Dual::constant(L::splat(1e-3))).recip();
    let injected = (forward * p.inv_knee_forward + reverse * p.inv_knee_reverse) * L::splat(4.0) + one;
    let injected = injected.max(Dual::constant(L::splat(1e-12)));
    let half = L::splat(0.5);
    let rolled =
        L::cond(p.rolloff.is_lt(half).or(p.rolloff.is_gt(half)), || injected.powf(p.rolloff), || injected.sqrt());
    [forward, reverse, width * (rolled + one) * half]
}

/// The equations between the inner terminals.
struct Transistor {
    polarity: f64,
    vertical: bool,
}

/// `V` and `B` are 4 and 6, or 6 and 8 if the transport current is delayed.
impl<const V: usize, const B: usize> Model<V, B, 2> for Transistor {
    type Params<L: Lane> = Params<L>;
    const LIMITED: usize = 3;
    const COST: f64 = 200.0;
    const INTERNALS: &'static [&'static str] = &[
        "vbe", "vbc", "ic", "ib", "ie", "is", "gm", "gpi", "gmu", "go", "gx", "cpi", "cmu", "cbx", "csub", "qbe",
        "qbc", "qbx", "qsub",
    ];
    const CHARGE_ONLY: &'static [usize] = &[EXTERNAL];

    /// Half the shortest e-fold: the charge in the base multiplies currents that are
    /// exponentials themselves, and decides about the resistance of the base.
    fn bend(&self, p: &Params<f64>) -> f64 {
        0.5 * junction::shortest([
            (true, p.vte_forward),
            (true, p.vte_reverse),
            (p.is_leak_e > 0.0, p.vte_leak_e),
            (p.is_leak_c > 0.0, p.vte_leak_c),
            (p.is_substrate > 0.0, p.vte_substrate),
            (p.transit_growth != 0.0 && p.inv_transit_voltage != 0.0, 1.0 / p.inv_transit_voltage.abs()),
            (true, p.be.bend()),
            (true, p.bc.bend()),
            (true, p.external.bend()),
            (true, p.substrate.bend()),
        ])
    }

    #[inline(always)]
    fn flows<L: LaneWith<Dual<L, V>>>(
        &self,
        p: &Params<L>,
        v: [Dual<L, V>; V],
        gmin: f64,
        charges: bool,
    ) -> [Flow<L, V>; B] {
        let zero = L::splat(0.0);
        let one = L::splat(1.0);
        let nothing = Dual::constant(zero);
        let (vbe, vbc, vsub, vbb) = (v[VBE], v[VBC], v[VSUB], v[VBB]);
        let gmin = p.multiplier * gmin;

        let [forward, reverse, base_charge] = through_the_base(p, vbe, vbc);
        let i_be = forward * p.inv_beta_forward + junction(vbe, p.is_leak_e, p.vte_leak_e) + vbe * gmin;
        let i_bc = reverse * p.inv_beta_reverse + junction(vbc, p.is_leak_c, p.vte_leak_c) + vbc * gmin;
        let i_sub = junction(vsub, p.is_substrate, p.vte_substrate) + vsub * gmin;

        let arriving = forward / base_charge;
        let leaving = reverse / base_charge;
        let i_bb = L::cond(
            (p.rb_min + p.rb_rest).is_gt(zero),
            || {
                let rest = L::cond(p.irb.is_gt(zero), || crowding((i_be + i_bc) / p.irb), || base_charge.recip());
                vbb / (rest * p.rb_rest + p.rb_min)
            },
            || nothing,
        );

        let [mut q_be, mut q_bc, mut q_external, mut q_sub] = [nothing; 4];
        if charges {
            let diffusion = L::cond(
                p.transit_forward.is_gt(zero),
                || {
                    let growth = L::cond(
                        p.transit_growth.is_gt(zero).or(p.transit_growth.is_lt(zero)),
                        || {
                            // Without a knee current the growth is complete at
                            // any current, also at none, where 0/0 would arise.
                            let level = L::cond(
                                p.transit_current.is_gt(zero),
                                || forward / (forward + p.transit_current),
                                || Dual::constant(one),
                            );
                            junction::exp(vbc * p.inv_transit_voltage) * level.sq() * p.transit_growth
                        },
                        || nothing,
                    );
                    let conducting = || arriving * (growth + one);
                    L::cond(vbe.v.is_gt(zero), conducting, || forward) * p.transit_forward
                },
                || nothing,
            );
            q_be = diffusion + p.be.charge(vbe);
            q_bc = reverse * p.transit_reverse + p.bc.charge(vbc);
            q_external = p.external.charge(vbb + vbc);
            q_sub = p.substrate.charge(vsub);
        }

        // Excess phase: a filter with the transfer function
        // 1 / (1 + s td + (s td)^2 / 3), as two equations of first order. Either
        // can be solved for its own unknown even if nothing changes with time.
        let (mut transport, mut delay, mut rate) = (arriving - leaving, [nothing; 2], [nothing; 2]);
        if V > RATE {
            let scale = L::splat(DELAY_SCALE);
            let td = p.delay * DELAY_SCALE;
            transport = v[DELAYED] - leaving;
            delay = [(v[DELAYED] + v[RATE] * L::splat(3.0) - arriving) * scale, v[RATE] * td];
            rate = [-v[RATE] * scale, v[DELAYED] * (td / 3.0)];
        }
        let mut all = [[nothing; 2]; 8];
        all[BASE_EMITTER] = [i_be, q_be];
        all[BASE_COLLECTOR] = [i_bc, q_bc];
        all[TRANSPORT] = [transport, nothing];
        all[BASE] = [i_bb, nothing];
        all[EXTERNAL] = [nothing, q_external];
        all[SUBSTRATE] = [i_sub, q_sub];
        all[DELAY_EQUATION] = delay;
        all[RATE_EQUATION] = rate;
        std::array::from_fn(|b| Flow { i: all[b][0], q: all[b][1] })
    }

    fn start<L: Lane>(&self, p: &Params<L>) -> [L; V] {
        std::array::from_fn(|k| if k == VBE { p.start } else { L::splat(0.0) })
    }

    #[inline(always)]
    fn limit<L: Lane>(&self, p: &Params<L>, mut v: [L; V], old: [L; V]) -> [L; V] {
        let junctions = [
            (VBE, p.vte_forward, p.critical),
            (VBC, p.vte_reverse, p.critical_reverse),
            (VSUB, p.vte_substrate, p.critical_substrate),
        ];
        for (k, vte, critical) in junctions {
            v[k] = junction::limit(v[k], old[k], vte, critical);
        }
        v
    }

    #[inline(always)]
    fn conductances<L: Lane>(&self, p: &Params<L>) -> [L; 2] {
        [p.conductance_c, p.conductance_e]
    }

    fn four_kt<L: Lane>(&self, p: &Params<L>) -> L {
        p.four_kt
    }

    fn noise<L: LaneWith<Dual<L, V>>>(&self, p: &Params<L>, v: &[L; V], flows: &[Flow<L, V>; B]) -> Vec<BranchNoise<L>> {
        let white = |branch, white, label| BranchNoise {
            branch,
            white,
            flicker: L::splat(0.0),
            exponent: L::splat(1.0),
            label,
        };
        // The base is passed from both ends, and each of the two streams is a noise of its own.
        // Of the current, their difference, nothing may be left: a saturated transistor.
        let [vbe, vbc] = [VBE, VBC].map(|k| Dual::constant(v[k]));
        let [forward, reverse, base_charge]: [Dual<L, V>; 3] = through_the_base(p, vbe, vbc);
        let streams = (forward.v + p.is_forward + reverse.v + p.is_reverse) / base_charge.v;
        let base = flows[BASE_EMITTER].i.v + flows[BASE_COLLECTOR].i.v;
        let flicker = p.flicker * base.abs().powf(p.flicker_exponent);
        let shot = |branch: usize, input, label| junction::noise(branch, &flows[branch], v, input, p.four_kt, label);
        vec![
            white(BASE, flows[BASE].i.d[VBB] * p.four_kt, "rb"),
            white(TRANSPORT, streams * (2.0 * Q), "ic"),
            BranchNoise { flicker, ..shot(BASE_EMITTER, VBE, "ib") },
            shot(BASE_COLLECTOR, VBC, "ibc"),
            shot(SUBSTRATE, VSUB, "is"),
        ]
    }

    fn internals<L: LaneWith<Dual<L, V>>>(&self, _: &Params<L>, v: &[L; V], _: &[L; 2], flows: &[Flow<L, V>; B]) -> Vec<L> {
        let i = |b: usize| flows[b].i.v * self.polarity;
        let zero = L::splat(0.0);
        // The delayed current is an unknown, so the slopes that belong to it are
        // found in the equation that defines it.
        let slope = |input: usize| {
            let direct = flows[TRANSPORT].i.d[input];
            if B > DELAY_EQUATION {
                direct - flows[DELAY_EQUATION].i.d[input] / DELAY_SCALE
            } else {
                direct
            }
        };
        let (from_s, to_s) = if self.vertical { (i(SUBSTRATE), zero) } else { (zero, i(SUBSTRATE)) };
        let collector = i(TRANSPORT) - i(BASE_COLLECTOR) - from_s;
        let base = i(BASE_EMITTER) + i(BASE_COLLECTOR) + to_s;
        vec![
            v[VBE],
            v[VBC],
            collector,
            base,
            -i(TRANSPORT) - i(BASE_EMITTER),
            from_s - to_s,
            slope(VBE) + slope(VBC),
            flows[BASE_EMITTER].i.d[VBE],
            flows[BASE_COLLECTOR].i.d[VBC],
            -slope(VBC),
            flows[BASE].i.d[VBB],
            flows[BASE_EMITTER].q.d[VBE],
            flows[BASE_COLLECTOR].q.d[VBC],
            flows[EXTERNAL].q.d[VBC],
            flows[SUBSTRATE].q.d[VSUB],
            flows[BASE_EMITTER].q.v,
            flows[BASE_COLLECTOR].q.v,
            flows[EXTERNAL].q.v,
            flows[SUBSTRATE].q.v,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::crowding;
    use sumac_num::Dual;

    #[test]
    fn crowding_is_the_expression_it_replaces() {
        for k in -40..=60 {
            let x = 10f64.powf(k as f64 / 10.0);
            let z = ((1.0 + 14.59025 * x).sqrt() - 1.0) / (2.4317 * x.sqrt());
            let want = 3.0 * (z.tan() - z) / (z * z.tan().powi(2));
            // What the subtraction in this form of it loses.
            let lost = 1e-15 / (z * z) + 1e-15 * z.tan();
            let got = crowding(Dual::<f64, 1>::input(x, 0));
            assert!((got.v / want - 1.0).abs() < 1e-11 + lost, "x = {x}: {} instead of {want}", got.v);
        }
        for x in [0.0, -1.0] {
            let none = crowding(Dual::<f64, 1>::input(x, 0));
            assert!((none.v - 1.0).abs() < 1e-15 && none.d[0].is_finite());
        }
    }
}
