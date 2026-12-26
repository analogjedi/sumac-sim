//! BSIM3 version 3.2: the transistors of the SkyWater 130 memory cells.
//!
//! What those cards ask for is here: mobility model 1, the charges of
//! `capmod = 3` with 60 % of the channel charge at the source, and noise models 1
//! and 2. A card that asks for anything else is refused. The equations, the
//! constants and the order of the smoothing functions are those of version 3.2
//! in ngspice (`bsim3v32`), with three exceptions:
//!
//! * ngspice multiplies the junction capacitances by their temperature factor
//!   again in every analysis. Here they depend on the temperature alone.
//! * Slopes are exact derivatives. The original leaves out some terms.
//! * The junctions have shot noise. The original has none.
//!
//! `paramchk = 1` pulls a few parameters back into range, as the original does
//! and as ngspice does unless its start file says `set ng_nomodcheck`. Every
//! such repair is reported among the warnings. Without it, which is the
//! default, the card is taken as it is.
//!
//! The equations are a translation of BSIM3v3.2.4 by the UC Berkeley BSIM
//! Research Group; see `LICENSE-BSIM3` for the copyright notice and terms.

use crate::card::constants::{CELSIUS, K, Q};
use crate::card::{multiplier, positive, temperature, Card, Cards, Names};
use crate::compact::{parameters, Batch, BranchNoise, Flow, Instance, Model, SeriesResistor, Shape};
use crate::junction::{shortest, Depletion};
use crate::{error, only};
use sumac_bsim4::limiting;
use sumac_circuit::{Circuit, Device, DeviceId, Kind, ModelKind};
use sumac_device::{junction_noise, BuildError, DeviceBuilder, System, UnknownKind};
use sumac_num::{math, real, Dual, Lane, LaneWith, MaskOps};
use std::collections::{BTreeMap, HashSet};
use std::f64::consts::PI;

const ACM: &str = "the area calculation method ACM";

pub(crate) const NAMES: Names = Names {
    kinds: &[ModelKind::Nmos, ModelKind::Pmos],
    what: "BSIM3 transistor",
    known: &[
        "level", "version", "mobmod", "capmod", "noimod", "binunit", "paramchk", "tnom", "lmin", "lmax", "wmin",
        "wmax", "tox", "toxm", "xj", "nch", "ngate", "vfb", "vth0", "k1", "k2", "k3", "k3b", "w0", "nlx", "dvt0",
        "dvt1", "dvt2", "dvt0w", "dvt1w", "dvt2w", "vbm", "u0", "ua", "ub", "uc", "ute", "ua1", "ub1", "uc1", "vsat",
        "at", "a0", "ags", "a1", "a2", "b0", "b1", "keta", "rdsw", "prwg", "prwb", "prt", "wr", "voff", "nfactor",
        "cit", "cdsc", "cdscb", "cdscd", "eta0", "etab", "dsub", "pclm", "pdiblc1", "pdiblc2", "pdiblcb", "drout",
        "pscbe1", "pscbe2", "pvag", "delta", "alpha0", "alpha1", "beta0", "kt1", "kt1l", "kt2", "lint", "wint", "ll",
        "lln", "lw", "lwn", "lwl", "wl", "wln", "ww", "wwn", "wwl", "dwg", "dwb", "xl", "xw", "dlc", "dwc", "llc",
        "lwc", "lwlc", "wlc", "wwc", "wwlc", "xpart", "cgso", "cgdo", "cgbo", "cgsl", "cgdl", "ckappa", "cf", "clc",
        "cle", "vfbcv", "acde", "moin", "noff", "voffcv", "rsh", "js", "jsw", "nj", "xti", "ijth", "cj", "mj", "pb",
        "cjsw", "mjsw", "pbsw", "cjswg", "mjswg", "pbswg", "tcj", "tpb", "tcjsw", "tpbsw", "tcjswg", "tpbswg",
        "noia", "noib", "noic", "em", "ef", "af", "kf", "elm",
    ],
    aliases: &[("vtho", "vth0"), ("npeak", "nch")],
    unsupported: &[
        ("nqsmod", "a channel that takes time to charge"),
        ("acm", ACM),
        ("calcacm", ACM),
        // These act with `acm` alone. ngspice ignores them otherwise, but a card
        // that gives them expects resistances.
        ("hdif", ACM),
        ("ldif", ACM),
        ("ld", ACM),
        ("rd", ACM),
        ("rs", ACM),
        ("rdc", ACM),
        ("rsc", ACM),
    ],
    ignored: &[],
};

/// Builder for MOSFETs whose card says `level = 49` or 8 and `version = 3.2`.
pub struct Bsim3;

impl DeviceBuilder for Bsim3 {
    fn claims(&self, circuit: &Circuit, dev: DeviceId) -> bool {
        let d = &circuit.devices[dev as usize];
        d.kind == Kind::Mosfet
            && d.model.is_some_and(|m| {
                let card = &circuit.models[m as usize].params;
                matches!(card.get("level"), Some(l) if l == 49.0 || l == 8.0) && card.get("version") == Some(3.2)
            })
    }

    fn mosfet_models(&self) -> Option<&'static str> {
        Some("level 8 or 49 with version 3.2 (BSIM3)")
    }

    fn build(&self, circuit: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        let mut cards = Cards::new(circuit, &NAMES);
        let mut groups: BTreeMap<Structure, Vec<Instance<Params<f64>>>> = BTreeMap::new();
        let mut repaired = HashSet::new();
        for &device in devs {
            let d = &circuit.devices[device as usize];
            only(
                d,
                &[
                    "l", "w", "nf", "ad", "as", "pd", "ps", "nrd", "nrs", "delvto", "mulu0", "m", "temp", "dtemp",
                    "off", "min", "geomod", "rgeomod",
                ],
            )?;
            // They come with symbols that also serve BSIM4, and with 0 they ask for nothing.
            for name in ["min", "geomod", "rgeomod"] {
                let v = d.params.get_or(name, 0.0);
                if v != 0.0 {
                    return Err(error(d, format!("{name} = {v} is a choice that BSIM3 does not have, only BSIM4")));
                }
            }
            if d.params.get_or("nf", 1.0) != 1.0 {
                return Err(error(d, "BSIM3 has no fingers: use m or nf = 1"));
            }
            if d.nodes.len() != 4 {
                return Err(error(d, format!("needs 4 nodes (drain, gate, source, body), has {}", d.nodes.len())));
            }
            let m = multiplier(d)?;
            if m == 0.0 {
                continue;
            }
            let pmos = d.model.is_some_and(|m| circuit.models[m as usize].kind == ModelKind::Pmos);
            let card = cards.of(d)?;
            let mut repairs = Vec::new();
            let (params, noise_model) = parameters(circuit, d, card, m, pmos, &mut repairs)?;
            for (parameter, value, used) in repairs {
                // Every transistor of the model would repeat it.
                if repaired.insert((d.model, parameter)) {
                    sys.warnings.push(format!(
                        "{}: model '{}': {parameter} = {value} is out of range: {used} is used instead, \
                         as paramchk = 1 asks and ngspice does without 'set ng_nomodcheck'",
                        d.name, card.name
                    ));
                }
            }
            let structure =
                Structure { pmos, noise_model, rd: params.conductance_d > 0.0, rs: params.conductance_s > 0.0 };
            let mut unknowns = d.nodes.clone();
            for (present, name) in [(structure.rd, "drain"), (structure.rs, "source")] {
                if present {
                    unknowns.push(sys.add_unknown(format!("{}#{name}", d.name), UnknownKind::Voltage));
                }
            }
            groups.entry(structure).or_default().push(Instance { device, unknowns, params });
        }
        for (structure, instances) in groups {
            let model = Transistor { polarity: structure.polarity(), noise_model: structure.noise_model };
            sys.batches.push(Box::new(Batch::<_, 3, 4, 2>::new(model, structure.shape(), &instances)));
        }
        Ok(())
    }
}

/// Transistors that agree in all of this share a batch.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Structure {
    pmos: bool,
    noise_model: NoiseModel,
    rd: bool,
    rs: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum NoiseModel {
    /// The formulas of SPICE2.
    Spice2,
    /// Thermal noise from the channel charge, flicker noise from oxide traps.
    Bsim3,
}

// Controlling voltages, against the inner source.
const VGS: usize = 0;
const VDS: usize = 1;
const VBS: usize = 2;

// Branches. The first three end at the inner source and carry all the charge of
// gate, inner drain and body.
const GATE: usize = 0;
const CHANNEL: usize = 1;
const BODY_SOURCE: usize = 2;
const BODY_DRAIN: usize = 3;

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
        let all = vec![VGS, VDS, VBS];
        Shape {
            n_local: n_local as usize,
            n_private: n_local as usize - 4,
            inputs: vec![(gate, s), (d, s), (body, s)],
            branches: vec![((gate, s), all.clone()), ((d, s), all.clone()), ((body, s), all.clone()), ((body, d), all)],
            resistors,
            polarity: self.polarity(),
        }
    }
}

// The model's own constants, not those of the rest of the simulator.
const EPSOX: f64 = 3.453133e-11;
const EPSSI: f64 = 1.03594e-10;
const CHARGE: f64 = 1.60219e-19;
const K_OVER_Q: f64 = 8.617087e-5;
/// Exponentials are constant beyond this argument.
const EXP_LIMIT: f64 = 34.0;
const MAX_EXP: f64 = 5.834617425e14;
const MIN_EXP: f64 = 1.713908431e-15;
/// Rounds corners in the charge model, volts.
const DELTA: f64 = 0.02;

parameters! {
    /// A junction between body and drain or source.
    Junction {
        /// Saturation current, and emission coefficient times kT/q.
        is: L,
        vte: L,
        /// From here on, where the current is `knee`, it follows its tangent.
        v_knee: L,
        knee: L,
        bottom: Depletion<L>,
        side: Depletion<L>,
        gate_side: Depletion<L>,
    }
}

parameters! {
    /// One transistor at its size and temperature. Voltages are those of an NMOS.
    Params {
        multiplier: L,
        /// 0 for a transistor that starts switched off, otherwise 1.
        on: L,
        vtm: L,
        four_kt: L,
        temp: L,
        // Size
        leff: L,
        weff: L,
        cox: L,
        /// Oxide capacitance of the area that counts for charges.
        cox_area: L,
        tox: L,
        // Threshold
        vth0: L,
        vfb: L,
        phi: L,
        sqrt_phi: L,
        k1: L,
        k1ox: L,
        k2ox: L,
        vbsc: L,
        xdep0: L,
        /// `sqrt(eps_si / eps_ox * tox)`
        length_factor: L,
        vbi: L,
        dvt0: L,
        dvt1: L,
        dvt2: L,
        dvt0w: L,
        dvt1w: L,
        dvt2w: L,
        /// Narrow width: a shift for each volt of `k3 + k3b vbs`.
        narrow: L,
        k3: L,
        k3b: L,
        /// Lateral doping and temperature, and what of it follows the body.
        vth_shift: L,
        vth_shift_b: L,
        eta0: L,
        etab: L,
        theta0: L,
        // Subthreshold
        nfactor: L,
        cdsc: L,
        cdscb: L,
        cdscd: L,
        cit: L,
        voff: L,
        cdep0: L,
        /// Doping of the gate, as the voltage that depletes it; zero if nothing
        /// does.
        poly: L,
        // Mobility and resistance
        u0: L,
        ua: L,
        ub: L,
        uc: L,
        vsat: L,
        rds0: L,
        prwg: L,
        prwb: L,
        dwg: L,
        dwb: L,
        // Bulk charge
        xj: L,
        a0: L,
        ags: L,
        b0_width: L,
        keta: L,
        a1: L,
        a2: L,
        // Output resistance
        delta: L,
        litl: L,
        pclm: L,
        theta_rout: L,
        pdiblcb: L,
        pvag: L,
        pscbe1: L,
        pscbe2: L,
        /// Impact ionisation per metre of channel, and its voltage.
        ionisation: L,
        beta0: L,
        // Charge
        noff: L,
        voffcv: L,
        vfbzb: L,
        ldeb: L,
        acde: L,
        moin: L,
        bulk_factor_cv: L,
        cgso: L,
        cgdo: L,
        cgbo: L,
        cgsl: L,
        cgdl: L,
        ckappa: L,
        source: Junction<L>,
        drain: Junction<L>,
        conductance_d: L,
        conductance_s: L,
        // Noise
        noia: L,
        noib: L,
        noic: L,
        em: L,
        ef: L,
        af: L,
        kf: L,
    }
}

/// A parameter that `paramchk = 1` replaces, its value and the one used instead.
type Repair = (&'static str, f64, f64);

fn parameters(
    c: &Circuit,
    d: &Device,
    card: &Card,
    m: f64,
    pmos: bool,
    repairs: &mut Vec<Repair>,
) -> Result<(Params<f64>, NoiseModel), BuildError> {
    let fault = |what: String| error(d, format!("model '{}': {what}", card.name));
    let choice = |name: &str, default: f64, allowed: &[f64]| match card.or(name, default) {
        v if allowed.contains(&v) => Ok(v),
        v => Err(fault(format!("{name} = {v} is not supported"))),
    };
    choice("mobmod", 1.0, &[1.0])?;
    choice("capmod", 3.0, &[3.0])?;
    // Both give 60 % of the channel's charge to the source.
    choice("xpart", 0.0, &[0.0, 0.4])?;
    // The transit time of the channel, for `nqsmod` alone. 5 is what the model has if it is not
    // given; some cards say 0. Whoever chose another value expects `nqsmod`.
    choice("elm", 5.0, &[0.0, 5.0])?;
    // The units of coefficients that no supported card has.
    choice("binunit", 1.0, &[1.0, 2.0])?;
    // The repairs of the model as published, for a card that asks for them.
    let check = choice("paramchk", 0.0, &[0.0, 1.0])? == 1.0;
    let mut repair = |name: &'static str, value: f64, used: f64| {
        repairs.push((name, value, used));
        used
    };
    let noise_model = match choice("noimod", 1.0, &[1.0, 2.0])? {
        1.0 => NoiseModel::Spice2,
        _ => NoiseModel::Bsim3,
    };
    let not_negative = |name: &str, default: f64| match card.or(name, default) {
        v if v >= 0.0 => Ok(v),
        v => Err(fault(format!("{name} is {v}, but must not be negative"))),
    };
    let by_type = |nmos: f64, other: f64| if pmos { other } else { nmos };
    let sign = by_type(1.0, -1.0);

    let temp = temperature(c, d)?;
    let tnom = card.get("tnom").unwrap_or(c.options.tnom) + CELSIUS;
    let ratio = temp / tnom;
    let (dt, heat) = (temp - tnom, ratio - 1.0);
    let (vtm0, vtm) = (K_OVER_Q * tnom, K_OVER_Q * temp);
    let gap = |t: f64| 1.16 - 7.02e-4 * t * t / (t + 1108.0);

    // Size
    let (l, w) = (d.params.get_or("l", 5e-6), d.params.get_or("w", 5e-6));
    for (name, v) in [("l", l), ("w", w)] {
        if v.is_nan() || v <= 0.0 {
            return Err(error(d, format!("{name} = {v} must be positive")));
        }
    }
    // How much both edges move inwards: a constant and three terms that depend on
    // the drawn size, each given by its name and default.
    let edge = |constant: f64, [a, b, c]: [(&str, f64); 3], l_power: f64, w_power: f64| {
        let (l, w) = (real::pow(l, l_power), real::pow(w, w_power));
        constant + card.or(a.0, a.1) / l + card.or(b.0, b.1) / w + card.or(c.0, c.1) / (l * w)
    };
    let (lln, lwn) = (card.or("lln", 1.0), card.or("lwn", 1.0));
    let (wln, wwn) = (card.or("wln", 1.0), card.or("wwn", 1.0));
    let of = |name: &str| card.or(name, 0.0);
    let effective = |what: &str, drawn: f64, shrink: f64| match drawn - 2.0 * shrink {
        v if v > 0.0 => Ok(v),
        v => Err(fault(format!("the effective {what} is {v}"))),
    };
    let (long, wide) = (l + card.or("xl", 0.0), w + card.or("xw", 0.0));
    let (lint, wint) = (of("lint"), of("wint"));
    let leff =
        effective("channel length", long, edge(lint, [("ll", 0.0), ("lw", 0.0), ("lwl", 0.0)], lln, lwn))?;
    let weff = effective("channel width", wide, edge(wint, [("wl", 0.0), ("ww", 0.0), ("wwl", 0.0)], wln, wwn))?;
    // For charges the edges may be elsewhere; by default they are not.
    let (dlc, dwc) = (card.or("dlc", lint), card.or("dwc", wint));
    let by_size = [("llc", of("ll")), ("lwc", of("lw")), ("lwlc", of("lwl"))];
    let leff_cv = effective("channel length for charges", long, edge(dlc, by_size, lln, lwn))?;
    let by_size = [("wlc", of("wl")), ("wwc", of("ww")), ("wwlc", of("wwl"))];
    let weff_cv = effective("channel width for charges", wide, edge(dwc, by_size, wln, wwn))?;

    // Oxide and doping
    let tox = positive(d, card, "tox", 150e-10)?;
    let toxm = positive(d, card, "toxm", tox)?;
    let cox = EPSOX / tox;
    let nch = match positive(d, card, "nch", 1.7e17)? {
        n if n > 1e20 => n * 1e-6,
        n => n,
    };
    let xj = positive(d, card, "xj", 0.15e-6)?;
    let t300 = tnom / 300.15;
    let ni = 1.45e10 * t300 * t300.sqrt() * real::exp(21.5565981 - gap(tnom) / (2.0 * vtm0));
    let phi = 2.0 * vtm0 * real::ln(nch / ni);
    if phi.is_nan() || phi <= 0.0 {
        return Err(fault(format!("nch = {nch} leaves no potential to invert the channel")));
    }
    let sqrt_phi = phi.sqrt();
    let xdep0 = (2.0 * EPSSI / (CHARGE * nch * 1e6)).sqrt() * sqrt_phi;
    let vbi = vtm0 * real::ln(1e20 * nch / (ni * ni));
    let (k1, k2) = match (card.get("k1"), card.get("k2")) {
        (None, None) => return Err(fault("needs k1 and k2; deriving them from the doping is not supported".into())),
        (k1, k2) => (k1.unwrap_or(0.53), k2.unwrap_or(-0.0186)),
    };
    // The body bias beyond which it has no more influence.
    let vbsc = if k2 < 0.0 { (0.9 * (phi - (0.5 * k1 / k2).sq())).clamp(-30.0, -3.0) } else { -30.0 };
    let vbm = match card.or("vbm", -3.0) {
        v if v < 0.0 => v,
        v => return Err(fault(format!("vbm is {v}, but must be negative"))),
    };
    let vbsc = vbsc.min(vbm);
    let (vth0, vfb) = match (card.get("vth0"), card.get("vfb")) {
        (Some(vth0), Some(vfb)) => (sign * vth0, vfb),
        (Some(vth0), None) => (sign * vth0, sign * vth0 - phi - k1 * sqrt_phi),
        (None, Some(vfb)) => (vfb + phi + k1 * sqrt_phi, vfb),
        (None, None) => (-1.0 + phi + k1 * sqrt_phi, -1.0),
    };
    let (k1ox, k2ox) = (k1 * tox / toxm, k2 * tox / toxm);

    // Threshold
    let length_factor = (EPSSI / EPSOX * tox).sqrt();
    let reach = (EPSSI / EPSOX * tox * xdep0).sqrt();
    let drout = not_negative("drout", 0.56)?;
    let dsub = not_negative("dsub", drout)?;
    let twice = |t: f64| t + 2.0 * t * t;
    let decay = |x: f64| twice(if x > -EXP_LIMIT { real::exp(x) } else { MIN_EXP });
    let (dvt0, dvt1) = (card.or("dvt0", 2.2), not_negative("dvt1", 0.53)?);
    let (dvt0w, dvt1w) = (card.or("dvt0w", 0.0), not_negative("dvt1w", 5.3e6)?);
    let nlx = card.or("nlx", 1.74e-7);
    if nlx < -leff {
        return Err(fault(format!("nlx = {nlx} is more negative than the channel is long")));
    }
    let width_with = |name: &str, default: f64| match weff + card.or(name, default) {
        0.0 => Err(fault(format!("{name} cancels the channel width {weff}"))),
        v => Ok(v),
    };
    let narrow = tox * phi / width_with("w0", 2.5e-6)?;
    let k3 = card.or("k3", 80.0);
    let kt1 = card.or("kt1", -0.11) + card.or("kt1l", 0.0) / leff;
    let vth_shift = k1ox * ((1.0 + nlx / leff).sqrt() - 1.0) * sqrt_phi + kt1 * heat;
    let at_flat_band = length_factor * xdep0.sqrt();
    let vfbzb = vth0
        - dvt0w * decay(-0.5 * dvt1w * weff * leff / at_flat_band) * (vbi - phi)
        - dvt0 * decay(-0.5 * dvt1 * leff / at_flat_band) * (vbi - phi)
        + k3 * narrow
        + vth_shift
        - phi
        - k1 * sqrt_phi;
    let delvto = sign * d.params.get_or("delvto", 0.0);
    // More than there are atoms in a cubic centimetre is per cubic metre.
    let ngate = match not_negative("ngate", 0.0)? {
        n if n > 1.000001e24 => n * 1e-6,
        n => n,
    };

    // Mobility and resistance
    let u0 = match card.or("u0", by_type(0.067, 0.025)) {
        // In cm^2/(V s)
        u if u > 1.0 => u / 1e4,
        u => u,
    };
    let u0 = u0 * real::pow(ratio, card.or("ute", -1.5)) * d.params.get_or("mulu0", 1.0);
    let vsat = card.or("vsat", 8e4) - card.or("at", 3.3e4) * heat;
    let rdsw = card.or("rdsw", 0.0);
    let mut rds0 = (rdsw + card.or("prt", 0.0) * heat) / real::pow(weff * 1e6, card.or("wr", 1.0));
    if check && rdsw < 0.0 {
        rds0 = repair("rdsw", rdsw, 0.0);
    } else if check && rds0 > 0.0 && rds0 < 0.001 {
        rds0 = repair("the channel's resistance", rds0, 0.0);
    }
    for (what, v, ok) in [
        ("the mobility", u0, u0 > 0.0),
        ("the saturation velocity", vsat, vsat > 0.0),
        // In a card's equations a negative one gives the current a pole.
        ("the channel's resistance rdsw", rds0, rds0 >= 0.0),
    ] {
        if !ok {
            return Err(fault(format!("{what} is {v} at {:.2} Celsius", temp - CELSIUS)));
        }
    }
    let (mut a1, mut a2) = (card.or("a1", 0.0), card.or("a2", 1.0));
    if check && a2 < 0.01 {
        a2 = repair("a2", a2, 0.01);
    } else if check && a2 > 1.0 {
        a2 = repair("a2", a2, 1.0);
        if a1 != 0.0 {
            a1 = repair("a1", a1, 0.0);
        }
    }
    if !(a2 > 0.0 && a2 <= 1.0) {
        return Err(fault(format!("a2 is {a2}, but must be above 0 and at most 1")));
    }
    let pscbe2 = card.or("pscbe2", 1e-5);
    let pscbe1 = not_negative("pscbe1", 4.24e8)?;

    // Overlap
    let (cgsl, cgdl) = (card.or("cgsl", 0.0), card.or("cgdl", 0.0));
    let overlap = |name: &str, light: f64| {
        card.get(name).unwrap_or(match card.get("dlc") {
            Some(dlc) if dlc > 0.0 => dlc * cox - light,
            _ => 0.6 * xj * cox,
        })
    };
    // The check looks at what the formula gives as well as at what the card says.
    let mut checked = |name: &'static str, v: f64| if check && v < 0.0 { repair(name, v, 0.0) } else { v };
    let cgso = checked("cgso", overlap("cgso", cgsl));
    let cgdo = checked("cgdo", overlap("cgdo", cgdl));
    let cgbo = checked("cgbo", card.or("cgbo", 2.0 * dwc * cox));
    let cf = card.or("cf", 2.0 * EPSOX / PI * real::ln(1.0 + 0.4e-6 / tox));

    // Junctions
    let nj = positive(d, card, "nj", 1.0)?;
    let vte = vtm * nj;
    let growth = if temp == tnom {
        1.0
    } else {
        real::exp((gap(tnom) / vtm0 - gap(temp) / vtm + card.or("xti", 3.0) * real::ln(ratio)) / nj)
    };
    let (js, jsw) = (card.or("js", 1e-4) * growth, card.or("jsw", 0.0) * growth);
    let ijth = not_negative("ijth", 0.1)?;
    let cjsw = card.or("cjsw", 5e-10);
    let (mjsw, pbsw) = (card.or("mjsw", 0.33), card.or("pbsw", 1.0).max(0.1));
    let depletion = |c: f64, tc: &str, grading: f64, pb: f64, tpb: &str, size: f64| {
        let c = c * math::max(1.0 + card.or(tc, 0.0) * dt, 0.0) * size * m;
        let pb = (pb - card.or(tpb, 0.0) * dt).max(0.01);
        Depletion::new(c, pb, grading, 0.0).map_err(&fault)
    };
    let junction = |area: &str, perimeter: &str| {
        let (area, perimeter) = (d.params.get_or(area, 0.0), d.params.get_or(perimeter, 0.0));
        let is = if area <= 0.0 && perimeter <= 0.0 { 1e-14 } else { math::max(area * js + perimeter * jsw, 0.0) };
        let (outside, along_gate) =
            if perimeter < weff { (0.0, perimeter) } else { (perimeter - weff, weff) };
        Ok(Junction {
            is,
            vte,
            v_knee: if is > 0.0 && ijth > 0.0 { vte * real::ln(ijth / is + 1.0) } else { f64::INFINITY },
            knee: ijth,
            bottom: depletion(card.or("cj", 5e-4), "tcj", card.or("mj", 0.5), card.or("pb", 1.0).max(0.1), "tpb", area)?,
            side: depletion(cjsw, "tcjsw", mjsw, pbsw, "tpbsw", outside)?,
            gate_side: depletion(
                card.or("cjswg", cjsw),
                "tcjswg",
                card.or("mjswg", mjsw),
                card.or("pbswg", card.or("pbsw", 1.0)).max(0.1),
                "tpbswg",
                along_gate,
            )?,
        })
    };
    let rsh = card.or("rsh", 0.0);
    let conductance = |squares: &str, default: f64| match rsh * d.params.get_or(squares, default) {
        r if r > 0.0 => m / r,
        _ => 0.0,
    };

    let params = Params {
        multiplier: m,
        on: if d.params.get_or("off", 0.0) != 0.0 { 0.0 } else { 1.0 },
        vtm,
        four_kt: 4.0 * K * temp,
        temp,
        leff,
        weff,
        cox,
        cox_area: cox * weff_cv * leff_cv,
        tox,
        vth0: vth0 + delvto,
        vfb: vfb + delvto,
        phi,
        sqrt_phi,
        k1,
        k1ox,
        k2ox,
        vbsc,
        xdep0,
        length_factor,
        vbi,
        dvt0,
        dvt1,
        dvt2: card.or("dvt2", -0.032),
        dvt0w,
        dvt1w,
        dvt2w: card.or("dvt2w", -0.032),
        narrow,
        k3,
        k3b: card.or("k3b", 0.0),
        vth_shift,
        vth_shift_b: card.or("kt2", 0.022) * heat,
        eta0: card.or("eta0", 0.08),
        etab: card.or("etab", -0.07),
        theta0: twice(real::exp(-0.5 * dsub * leff / reach)),
        nfactor: card.or("nfactor", 1.0),
        cdsc: card.or("cdsc", 2.4e-4),
        cdscb: card.or("cdscb", 0.0),
        cdscd: card.or("cdscd", 0.0),
        cit: card.or("cit", 0.0),
        voff: card.or("voff", -0.08),
        cdep0: (CHARGE * EPSSI * nch * 1e6 / 2.0 / phi).sqrt(),
        poly: if ngate > 1e18 && ngate < 1e25 { 1e6 * CHARGE * EPSSI * ngate / (cox * cox) } else { 0.0 },
        u0,
        ua: card.or("ua", 2.25e-9) + card.or("ua1", 4.31e-9) * heat,
        ub: card.or("ub", 5.87e-19) + card.or("ub1", -7.61e-18) * heat,
        uc: card.or("uc", -0.0465e-9) + card.or("uc1", -0.056e-9) * heat,
        vsat,
        rds0,
        prwg: card.or("prwg", 0.0),
        prwb: card.or("prwb", 0.0),
        dwg: card.or("dwg", 0.0),
        dwb: card.or("dwb", 0.0),
        xj,
        a0: card.or("a0", 1.0),
        ags: card.or("ags", 0.0),
        b0_width: card.or("b0", 0.0) / width_with("b1", 0.0)?,
        keta: card.or("keta", -0.047),
        a1,
        a2,
        delta: not_negative("delta", 0.01)?,
        litl: (3.0 * xj * tox).sqrt(),
        pclm: positive(d, card, "pclm", 1.3)?,
        theta_rout: card.or("pdiblc1", 0.39) * twice(real::exp(-0.5 * drout * leff / reach)) + card.or("pdiblc2", 0.0086),
        pdiblcb: card.or("pdiblcb", 0.0),
        pvag: card.or("pvag", 0.0),
        pscbe1,
        pscbe2,
        ionisation: (card.or("alpha0", 0.0) + card.or("alpha1", 0.0) * leff) / leff,
        beta0: card.or("beta0", 30.0),
        noff: positive(d, card, "noff", 1.0)?,
        voffcv: card.or("voffcv", 0.0),
        vfbzb: vfbzb + delvto,
        ldeb: (EPSSI * vtm0 / (CHARGE * nch * 1e6)).sqrt() / 3.0,
        acde: card.or("acde", 1.0) * real::pow(nch / 2e16, -0.25),
        moin: positive(d, card, "moin", 15.0)?,
        bulk_factor_cv: 1.0 + real::pow(not_negative("clc", 0.1e-6)? / leff_cv, card.or("cle", 0.6)),
        cgso: (cgso + cf) * weff_cv,
        cgdo: (cgdo + cf) * weff_cv,
        cgbo: cgbo * leff_cv,
        cgsl: cgsl * weff_cv,
        cgdl: cgdl * weff_cv,
        ckappa: positive(d, card, "ckappa", 0.6)?,
        source: junction("as", "ps")?,
        drain: junction("ad", "pd")?,
        conductance_d: conductance("nrd", 1.0),
        conductance_s: conductance("nrs", 1.0),
        noia: card.or("noia", by_type(1e20, 9.9e18)),
        noib: card.or("noib", by_type(5e4, 2.4e3)),
        noic: card.or("noic", by_type(-1.4e-12, 1.4e-12)),
        em: card.or("em", 4.1e7),
        ef: card.or("ef", 1.0),
        af: card.or("af", 1.0),
        kf: card.or("kf", 0.0),
    };
    Ok((params, noise_model))
}

/// What the channel does, seen from the side that acts as source.
struct Channel<L, const V: usize> {
    ids: Dual<L, V>,
    /// Impact ionisation, from the acting drain to the body.
    isub: Dual<L, V>,
    vth: Dual<L, V>,
    vdsat: Dual<L, V>,
    mobility: Dual<L, V>,
    /// Charge of the inverted channel, for noise.
    inversion: Dual<L, V>,
    gate: Dual<L, V>,
    body: Dual<L, V>,
    drain: Dual<L, V>,
}

/// `1 + x`, bent so that it stays positive below `x = -0.5`.
#[inline(always)]
fn from_half<L: LaneWith<Dual<L, V>>, const V: usize>(x: Dual<L, V>) -> Dual<L, V> {
    let k = L::splat;
    L::cond(x.v.is_ge(k(-0.5)), || x + k(1.0), || (x * k(3.0) + k(1.0)) / (x * k(8.0) + k(3.0)))
}

/// `1 + x`, bent so that it stays positive below `x = -0.9`.
#[inline(always)]
fn from_tenth<L: LaneWith<Dual<L, V>>, const V: usize>(x: Dual<L, V>) -> Dual<L, V> {
    let k = L::splat;
    L::cond(x.v.is_ge(k(-0.9)), || x + k(1.0), || (x + k(0.8)) / (x * k(20.0) + k(17.0)))
}

/// `e^x + 2 e^2x`, constant far below zero.
#[inline(always)]
fn decay<L: LaneWith<Dual<L, V>>, const V: usize>(x: Dual<L, V>) -> Dual<L, V> {
    let e = L::cond(x.v.is_gt(L::splat(-EXP_LIMIT)), || x.exp(), || Dual::constant(L::splat(MIN_EXP)));
    e * (e * L::splat(2.0) + L::splat(1.0))
}

/// The depth of a charge below the oxide, in series with the oxide.
#[inline(always)]
fn behind_oxide<L: LaneWith<Dual<L, V>>, const V: usize>(cox: L, depth: Dual<L, V>) -> Dual<L, V> {
    let silicon = L::splat(EPSSI) / depth;
    silicon * cox / (silicon + cox)
}

/// The channel at voltages of an NMOS with `vds >= 0`.
#[inline(always)]
fn channel<L: LaneWith<Dual<L, V>>, const V: usize>(
    p: &Params<L>,
    vgs: Dual<L, V>,
    vds: Dual<L, V>,
    vbs: Dual<L, V>,
    charges: bool,
) -> Channel<L, V> {
    let k = L::splat;
    let one = k(1.0);
    let half = k(0.5);
    let constant = |x: f64| Dual::<L, V>::constant(k(x));

    // Body bias, limited to `vbsc`.
    let t = vbs - p.vbsc - k(1e-3);
    let vb = (t + (t.sq() - p.vbsc * 0.004).sqrt()) * half + p.vbsc;
    let vb = Dual::select(vb.v.is_lt(vbs.v), vbs, vb);
    let forward = vb.v.is_gt(k(0.0));
    let phis = L::cond(forward, || p.phi * p.phi / (vb + p.phi), || p.phi - vb);
    let sqrt_phis = L::cond(forward, || p.phi * p.sqrt_phi / (vb * half + p.phi), || phis.sqrt());
    let xdep = sqrt_phis * (p.xdep0 / p.sqrt_phi);

    // Threshold
    let spread = xdep.sqrt() * p.length_factor;
    let short = decay(-(p.dvt1 * p.leff * 0.5) / (spread * from_half(vb * p.dvt2)));
    let small = decay(-(p.dvt1w * p.weff * p.leff * 0.5) / (spread * from_half(vb * p.dvt2w)));
    let sharing = (short * p.dvt0 + small * p.dvt0w) * (p.vbi - p.phi);
    let eta = vb * p.etab + p.eta0;
    let eta = L::cond(eta.v.is_lt(k(1e-4)), || (k(2e-4) - eta) / (k(3.0) - eta * k(2e4)), || eta);
    let vth = sqrt_phis * p.k1ox + (p.vth0 - p.k1 * p.sqrt_phi) - vb * p.k2ox - sharing
        + (vb * p.k3b + p.k3) * p.narrow
        + (vb * p.vth_shift_b + p.vth_shift)
        - eta * p.theta0 * vds;

    // Subthreshold slope
    let coupling = vb * p.cdscb + vds * p.cdscd + p.cdsc;
    let n = from_half(((p.nfactor * EPSSI) / xdep + coupling * short + p.cit) / p.cox);

    // Voltage lost in the depleted gate
    let over = vgs - (p.vfb + p.phi);
    let vg = L::cond(
        p.poly.is_gt(k(0.0)).and(over.v.is_gt(k(0.0))),
        || {
            let t = ((over * (k(2.0) / p.poly) + one).sqrt() - one) * p.poly;
            // At most the band gap.
            let room = k(1.12 - 0.05) - t.sq() * (half / p.poly);
            vgs - (k(1.12) - (room + (room.sq() + k(0.224)).sqrt()) * half)
        },
        || vgs,
    );

    // Gate overdrive, from weak to strong inversion
    let vgst = vg - vth;
    let t10 = n * (p.vtm * 2.0);
    let above = vgst / t10;
    let below = (p.voff * 2.0 - vgst) / t10;
    let limit = k(EXP_LIMIT);
    let vgsteff = L::cond(
        above.v.is_gt(limit),
        || vgst,
        || {
            L::cond(
                below.v.is_gt(limit),
                || ((vgst - p.voff) / (n * p.vtm)).exp() * (p.vtm * p.cdep0 / p.cox),
                || t10 * (above.exp() + one).ln() / (n * below.exp() * (p.cox * 2.0 / p.cdep0) + one),
            )
        },
    );

    // Width and resistance
    let bend = sqrt_phis - p.sqrt_phi;
    let weff = p.weff - (vgsteff * p.dwg + bend * p.dwb) * k(2.0);
    let weff = L::cond(
        weff.v.is_lt(k(2e-8)),
        || (k(4e-8) - weff) * k(2e-8) / (k(6e-8) - weff * k(2.0)),
        || weff,
    );
    let rds = from_tenth(vgsteff * p.prwg + bend * p.prwb) * p.rds0;

    // Bulk charge
    let near = p.leff / ((xdep * p.xj).sqrt() * k(2.0) + p.leff);
    let factor = (p.k1ox * 0.5) / sqrt_phis;
    let bulk0 = factor * (near * p.a0 + p.b0_width) + one;
    let bulk = bulk0 - factor * (near * near.sq()) * (p.ags * p.a0) * vgsteff;
    let bent = |a: Dual<L, V>| L::cond(a.v.is_lt(k(0.1)), || (k(0.2) - a) / (k(3.0) - a * k(20.0)), || a);
    let by_body = {
        let t = vb * p.keta;
        L::cond(t.v.is_ge(k(-0.9)), || (t + one).recip(), || (t * k(20.0) + k(17.0)) / (t + k(0.8)))
    };
    let bulk0 = bent(bulk0) * by_body;
    let bulk = bent(bulk) * by_body;

    // Mobility
    let field = (vgsteff + vth * k(2.0)) / p.tox;
    let t = field * (vb * p.uc + p.ua + field * p.ub);
    let less = L::cond(t.v.is_ge(k(-0.8)), || t + one, || (t + k(0.6)) / (t * k(10.0) + k(7.0)));
    let mobility = p.u0 / less;

    // Saturation
    let speed = weff * (p.vsat * p.cox);
    let speed_rds = speed * rds;
    let esat_l = p.vsat * p.leff * 2.0 / mobility;
    let zero = k(0.0);
    let lambda = L::cond(
        p.a1.is_gt(zero),
        || {
            let rest = one - p.a2;
            let t = rest - vgsteff * p.a1 - k(1e-4);
            one - (t + (t.sq() + rest * 4e-4).sqrt()) * half
        },
        || {
            L::cond(
                p.a1.is_lt(zero),
                || {
                    let t = vgsteff * p.a1 + p.a2 - k(1e-4);
                    (t + (t.sq() + p.a2 * 4e-4).sqrt()) * half
                },
                || Dual::constant(p.a2),
            )
        },
    );
    let vgst2 = vgsteff + p.vtm * 2.0;
    let simple = p.rds0.is_le(zero).and(p.a1.is_ge(zero)).and(p.a1.is_le(zero)).and(p.a2.is_ge(one));
    let vdsat = L::cond(
        simple,
        || esat_l * vgst2 / (bulk * esat_l + vgst2),
        || {
            let t9 = bulk * speed_rds;
            let inverse = lambda.recip();
            let a = bulk * k(2.0) * (t9 - one + inverse);
            let b = vgst2 * (inverse * k(2.0) - one) + bulk * esat_l + vgst2 * t9 * k(3.0);
            let c = vgst2 * (esat_l + vgst2 * speed_rds * k(2.0));
            // The original has the difference to the root, divided by `a`. This is
            // the same without cancellation, and holds for `a = 0` too.
            c * k(2.0) / (b + (b.sq() - a * c * k(2.0)).sqrt())
        },
    );
    let t = vdsat - vds - p.delta;
    let vdseff = vdsat - (t + (t.sq() + vdsat * (p.delta * 4.0)).sqrt()) * half;
    let vdseff = Dual::select(vdseff.v.is_gt(vds.v), vds, vdseff);
    let beyond = vds - vdseff;

    // Early voltages
    let doubled = vgsteff * speed_rds * k(2.0);
    let va_sat = (esat_l + vdsat + doubled * (one - bulk * vdsat * half / vgst2))
        / (k(2.0) / lambda - one + speed_rds * bulk);
    let huge = constant(MAX_EXP);
    let va_clm = L::cond(
        beyond.v.is_gt(k(1e-10)),
        || (bulk + vgsteff / esat_l) * p.leff / (bulk * (p.pclm * p.litl)) * beyond,
        || huge,
    );
    let va_dibl = L::cond(
        p.theta_rout.is_gt(zero),
        || {
            let t = bulk * vdsat;
            (vgst2 - vgst2 * t / (vgst2 + t)) / p.theta_rout / from_tenth(vb * p.pdiblcb)
        },
        || huge,
    );
    let va = va_sat + from_tenth(p.pvag / esat_l * vgsteff) * (va_clm * va_dibl / (va_clm + va_dibl));
    let field_length = p.pscbe1 * p.litl;
    let inv_va_scbe = L::cond(
        p.pscbe2.is_gt(zero),
        || {
            let hot = beyond.v.is_gt(field_length / EXP_LIMIT);
            L::cond(hot, || (-field_length / beyond).exp(), || constant(1.0 / MAX_EXP)) * (p.pscbe2 / p.leff)
        },
        || constant(1.0 / MAX_EXP),
    );

    // Current
    let beta = mobility * weff * (p.cox / p.leff);
    let conductance = beta * vgsteff * (one - bulk * vdseff * half / vgst2) / (vdseff / esat_l + one);
    let linear = conductance * vdseff / (conductance * rds + one);
    let without_scbe = linear * (beyond / va + one);
    let ids = without_scbe * (beyond * inv_va_scbe + one);
    let isub = L::cond(
        p.ionisation.is_gt(zero).and(p.beta0.is_gt(zero)),
        || {
            let hot = beyond.v.is_gt(p.beta0 / EXP_LIMIT);
            let e = L::cond(hot, || (-p.beta0 / beyond).exp(), || constant(MIN_EXP));
            e * beyond * p.ionisation * without_scbe
        },
        || constant(0.0),
    );

    let nothing = constant(0.0);
    let mut out = Channel {
        ids,
        isub,
        vth,
        vdsat,
        mobility,
        inversion: nothing,
        gate: nothing,
        body: nothing,
        drain: nothing,
    };
    if !charges {
        return out;
    }

    // Charges have an overdrive of their own.
    let vb = L::cond(vb.v.is_lt(zero), || vb, || p.phi - phis);
    let scale = n * (p.noff * p.vtm);
    let t = (vgst - p.voffcv) / scale;
    let vgsteff = L::cond(
        t.v.is_gt(limit),
        || vgst - p.voffcv,
        || {
            let e = L::cond(t.v.is_lt(-limit), || constant(MIN_EXP), || t.exp());
            scale * (e + one).ln()
        },
    );

    // Accumulated and depleted body, `ldeb` deep at flat band.
    let t = p.vfbzb - vg + vb - k(DELTA);
    let vfbeff = p.vfbzb - (t + (t.sq() + p.vfbzb.abs() * (4.0 * DELTA)).sqrt()) * half;
    let t = (vg - vb - p.vfbzb) * (p.acde * 1e-8 / p.tox);
    let depth = L::cond(
        t.v.is_ge(limit),
        || constant(MAX_EXP),
        || L::cond(t.v.is_le(-limit), || constant(MIN_EXP), || t.exp()),
    ) * p.ldeb;
    let link = p.tox * 1e-3;
    let t = p.ldeb - depth - link;
    let depth = p.ldeb - (t + (t.sq() + link * p.ldeb * 4.0).sqrt()) * half;
    let area = behind_oxide(p.cox, depth) * (p.cox_area / p.cox);
    let accumulated = area * (vfbeff - p.vfbzb);
    let t = vg - vfbeff - vb - vgsteff;
    let depleted = L::cond(
        p.k1ox.is_gt(zero).or(p.k1ox.is_lt(zero)),
        || {
            let half_k1 = p.k1ox * 0.5;
            let root = L::cond(t.v.is_lt(zero), || t / p.k1ox + half_k1, || (t + half_k1.sq()).sqrt());
            area * p.k1ox * (root - half_k1)
        },
        || nothing,
    );

    // The surface potential goes on rising with inversion.
    let bends = p.k1ox.is_gt(zero);
    let per = L::select(bends, p.moin * p.vtm * p.k1ox.sq(), p.moin * p.vtm * 0.25);
    let t0 = L::select(bends, p.k1ox * p.sqrt_phi, p.sqrt_phi * 0.5);
    let rise = ((vgsteff + t0 * 2.0) * vgsteff / per + one).ln() * p.vtm;
    let t = (vth - p.vfbzb - p.phi) * k(4.0);
    let t = Dual::select(t.v.is_ge(zero), t, constant(1e-20));
    let depth = k(1.9e-9) / (((vgsteff + t) * (k(0.5e-8) / p.tox)).powf(k(0.7)) + one);
    let area = behind_oxide(p.cox, depth) * (p.cox_area / p.cox);

    // Inversion charge, 60 % of it at the source.
    let bulk = bulk0 * p.bulk_factor_cv;
    let over = vgsteff - rise;
    let vdsat = over / bulk;
    let t = vdsat - vds - k(DELTA);
    let vdseff = vdsat - (t + (t.sq() + vdsat * k(4.0 * DELTA)).sqrt()) * half;
    let fall = bulk * vdseff;
    let mean = over - fall * half + k(1e-20);
    let t3 = fall / (mean * k(12.0));
    let inversion = area * (over - fall * (half - t3));
    let bulk_charge = area * (one - bulk) * (vdseff * half - fall * vdseff / (mean * k(12.0)));
    let fall2 = fall.sq();
    let source = -(area * half / mean.sq())
        * (over * (fall2 * k(2.0 / 3.0) + over * (over - fall * k(4.0 / 3.0))) - fall2 * fall * k(2.0 / 15.0));
    out.inversion = inversion;
    out.gate = inversion + accumulated + depleted - bulk_charge;
    out.body = bulk_charge - accumulated - depleted;
    out.drain = -(out.gate + out.body + source);
    out
}

struct Transistor {
    polarity: f64,
    noise_model: NoiseModel,
}

/// The voltages as seen from the side that acts as source, and whether that is
/// the source.
#[inline(always)]
fn acting<L: LaneWith<Dual<L, V>>, const V: usize>(v: [Dual<L, V>; 3]) -> ([Dual<L, V>; 3], L::Mask) {
    let forward = v[VDS].v.is_ge(L::splat(0.0));
    let turned = [v[VGS] - v[VDS], -v[VDS], v[VBS] - v[VDS]];
    (std::array::from_fn(|k| Dual::select(forward, v[k], turned[k])), forward)
}

impl<L: Lane> Junction<L> {
    #[inline(always)]
    fn current<const V: usize>(&self, v: Dual<L, V>, gmin: f64) -> Dual<L, V>
    where
        L: LaneWith<Dual<L, V>>,
    {
        let one = L::splat(1.0);
        let diode = L::cond(
            v.v.is_lt(self.v_knee),
            || ((v / self.vte).exp() - one) * self.is,
            || (v - self.v_knee) * ((self.is + self.knee) / self.vte) + self.knee,
        );
        let some = self.is.is_gt(L::splat(0.0));
        Dual::select(some, diode, Dual::constant(L::splat(0.0))) + v * L::splat(gmin)
    }

    #[inline(always)]
    fn charge<const V: usize>(&self, v: Dual<L, V>) -> Dual<L, V> {
        self.bottom.charge(v) + self.side.charge(v) + self.gate_side.charge(v)
    }
}

/// Charge of the overlap of the gate with a lightly doped diffusion.
#[inline(always)]
fn overlap<L: LaneWith<Dual<L, V>>, const V: usize>(v: Dual<L, V>, c: L, light: L, kappa: L) -> Dual<L, V> {
    let k = L::splat;
    let t = v + k(DELTA);
    let depleted = (t - (t.sq() + k(4.0 * DELTA)).sqrt()) * k(0.5);
    let root = (k(1.0) - depleted * k(4.0) / kappa).sqrt();
    v * (c + light) - (depleted + (root - k(1.0)) * (kappa * 0.5)) * light
}

impl Model<3, 4, 2> for Transistor {
    type Params<L: Lane> = Params<L>;
    const LIMITED: usize = 3;
    const COST: f64 = 300.0;
    const INTERNALS: &'static [&'static str] = &["id", "gm", "gds", "gmbs", "vth", "vdsat", "ibd", "ibs", "vgs", "vds", "vbs"];
    const CHARGE_ONLY: &'static [usize] = &[GATE];

    /// Below the threshold the current of the channel is an exponential of all four voltages
    /// whose exponents add up to those of a junction with `n` = 1. Products of such
    /// exponentials bend up to 1.4 times as fast where the tests look.
    fn bend(&self, p: &Params<f64>) -> f64 {
        let junctions = [&p.source, &p.drain].map(|j| {
            shortest([(j.is > 0.0, j.vte), (true, j.bottom.bend()), (true, j.side.bend()), (true, j.gate_side.bend())])
        });
        (0.5 * p.vtm).min(junctions[0]).min(junctions[1])
    }

    #[inline(always)]
    fn flows<L: LaneWith<Dual<L, 3>>>(
        &self,
        p: &Params<L>,
        v: [Dual<L, 3>; 3],
        gmin: f64,
        charges: bool,
    ) -> [Flow<L, 3>; 4] {
        let nothing = Dual::constant(L::splat(0.0));
        let ([vgs, vds, vbs], forward) = acting(v);
        let ch = channel(p, vgs, vds, vbs, charges);
        let vbd = v[VBS] - v[VDS];
        let mut body_source = p.source.current(v[VBS], gmin) - Dual::select(forward, nothing, ch.isub);
        let mut body_drain = p.drain.current(vbd, gmin) - Dual::select(forward, ch.isub, nothing);
        let mut drain_source = Dual::select(forward, ch.ids, -ch.ids);
        let mut q = [nothing; 4];
        if charges {
            let vgd = v[VGS] - v[VDS];
            let to_drain = overlap(vgd, p.cgdo, p.cgdl, p.ckappa);
            let to_source = overlap(v[VGS], p.cgso, p.cgsl, p.ckappa);
            let to_body = (v[VGS] - v[VBS]) * p.cgbo;
            let source = -(ch.gate + ch.body + ch.drain);
            q[GATE] = ch.gate + to_drain + to_source + to_body;
            q[CHANNEL] = Dual::select(forward, ch.drain, source) - to_drain;
            q[BODY_SOURCE] = ch.body - to_body;
            // The capacitances of a card's junctions are already those of all
            // copies, the rest is multiplied below.
            for q in &mut q {
                *q = *q * p.multiplier;
            }
            q[BODY_SOURCE] = q[BODY_SOURCE] + p.source.charge(v[VBS]);
            q[BODY_DRAIN] = p.drain.charge(vbd);
        }
        for i in [&mut body_source, &mut body_drain, &mut drain_source] {
            *i = *i * p.multiplier;
        }
        [
            Flow { i: nothing, q: q[GATE] },
            Flow { i: drain_source, q: q[CHANNEL] },
            Flow { i: body_source, q: q[BODY_SOURCE] },
            Flow { i: body_drain, q: q[BODY_DRAIN] },
        ]
    }

    fn start<L: Lane>(&self, p: &Params<L>) -> [L; 3] {
        let some = p.on * 0.1;
        [(p.vth0 + 0.1) * p.on, some, L::splat(0.0)]
    }

    #[inline(always)]
    fn limit<L: Lane>(&self, p: &Params<L>, v: [L; 3], old: [L; 3]) -> [L; 3] {
        let zero = L::splat(0.0);
        let forward = old[VDS].is_ge(zero);
        let pick = |f: L, r: L| L::select(forward, f, r);
        // `changed` where a limit acted. Elsewhere the voltage asked for, to the
        // last digit.
        let unless_kept = |limited: L, asked: L, changed: L, kept: L| {
            L::select(limited.is_lt(asked).or(limited.is_gt(asked)), changed, kept)
        };
        // The gate against the side that acted as source. The other gate voltage
        // stays, so a limited gate moves the drain.
        let vgd = v[VGS] - v[VDS];
        let asked = pick(v[VGS], vgd);
        let gate = limiting::gate(asked, pick(old[VGS], old[VGS] - old[VDS]), p.vth0);
        let vds = unless_kept(gate, asked, pick(gate - vgd, v[VGS] - gate), v[VDS]);
        let vds = pick(limiting::drain(vds, old[VDS]), limiting::drain_reversed(vds, old[VDS]));
        let moved = unless_kept(gate, asked, gate + vds, unless_kept(vds, v[VDS], gate + vds, v[VGS]));
        let vgs = pick(gate, moved);
        let junction = |new: L, old: L| limiting::junction(new, old, limiting::VT, limiting::vcrit());
        let from_source = junction(v[VBS], old[VBS]);
        // The body against the drain, in the same way.
        let asked = v[VBS] - v[VDS];
        let vbd = junction(asked, old[VBS] - old[VDS]);
        let from_drain = unless_kept(vbd, asked, vbd + vds, unless_kept(vds, v[VDS], vbd + vds, v[VBS]));
        [vgs, vds, L::select(vds.is_ge(zero), from_source, from_drain)]
    }

    #[inline(always)]
    fn conductances<L: Lane>(&self, p: &Params<L>) -> [L; 2] {
        [p.conductance_d, p.conductance_s]
    }

    fn four_kt<L: Lane>(&self, p: &Params<L>) -> L {
        p.four_kt
    }

    fn noise<L: LaneWith<Dual<L, 3>>>(&self, p: &Params<L>, v: &[L; 3], flows: &[Flow<L, 3>; 4]) -> Vec<BranchNoise<L>> {
        let k = L::splat;
        let zero = k(0.0);
        let ([vgs, vds, vbs], _) = acting(std::array::from_fn(|i| Dual::constant(v[i])));
        let ch = channel(p, vgs, vds, vbs, true);
        let (vgs, vds) = (vgs.v, vds.v);
        let (id, mobility, vth, vdsat) = (ch.ids.v.abs(), ch.mobility.v, ch.vth.v, ch.vdsat.v);
        let area = p.leff.sq();
        let (white, flicker) = match self.noise_model {
            NoiseModel::Spice2 => {
                // With the roles of drain and source exchanged, the sum of the
                // slopes seen from the acting source is the slope along the drain.
                let d = flows[CHANNEL].i.d;
                let slopes = L::select(v[VDS].is_ge(zero), d[VGS] + d[VDS] + d[VBS], d[VDS]);
                (slopes.abs() * (2.0 / 3.0), p.kf * id.max(k(1e-38)).powf(p.af) / (area * p.cox) * p.multiplier)
            }
            NoiseModel::Bsim3 => {
                let traps = |vgs: L| {
                    let clipped = |v: L| (p.cox * v / Q).max(zero);
                    let (n0, nl) = (clipped(vgs - vth), clipped(vgs - vth - vds.min(vdsat)));
                    let esat = p.vsat * 2.0 / mobility;
                    let shorter = L::select(
                        vds.is_gt(vdsat),
                        p.litl * (((vds - vdsat) / p.litl + p.em) / esat).max(k(1e-38)).ln(),
                        zero,
                    );
                    let along = p.noia * ((n0 + 2e14) / (nl + 2e14)).ln()
                        + p.noib * (n0 - nl)
                        + p.noic * 0.5 * (n0.sq() - nl.sq());
                    let at_drain = (p.noia + p.noib * nl + p.noic * nl.sq()) / (nl + 2e14).sq();
                    id * mobility * p.temp * (Q * Q * 8.62e-5) / (area * p.cox * 1e8) * along
                        + id.sq() * p.temp * 8.62e-5 / (area * p.weff * 1e8) * shorter * at_drain
                };
                let strong = traps(vgs);
                // Below threshold, in series with noise that follows the current.
                let border = traps(vth + 0.1);
                let weak = p.noia * p.temp * 8.62e-5 / (p.weff * p.leff * 4e36) * id.sq();
                let sum = weak + border;
                let joined = L::select(sum.is_gt(zero), border * weak / sum, zero);
                let density = L::select(vgs.is_ge(vth + 0.1), strong, joined);
                (mobility * (ch.inversion.v / area).abs() * p.multiplier, density * p.multiplier)
            }
        };
        let white = white * p.four_kt;
        // Shot noise of the two junctions, which the reference leaves out.
        let across = [Dual::input(v[VBS], 0), Dual::input(v[VBS] - v[VDS], 0)];
        let shot = |branch, junction: &Junction<L>, v: Dual<L, 3>, label| {
            let i = junction.current(v, 0.0) * p.multiplier;
            let white = junction_noise(i.v, i.d[0], v.v, p.four_kt);
            BranchNoise { branch, white, flicker: zero, exponent: k(1.0), label }
        };
        vec![
            BranchNoise { branch: CHANNEL, white, flicker, exponent: p.ef, label: "id" },
            shot(BODY_SOURCE, &p.source, across[0], "ibs"),
            shot(BODY_DRAIN, &p.drain, across[1], "ibd"),
        ]
    }

    fn internals<L: LaneWith<Dual<L, 3>>>(&self, p: &Params<L>, v: &[L; 3], flows: &[Flow<L, 3>; 4]) -> Vec<L> {
        let ([vgs, vds, vbs], _) = acting(std::array::from_fn(|i| Dual::constant(v[i])));
        let ch = channel(p, vgs, vds, vbs, false);
        let id = flows[CHANNEL].i;
        let sign = self.polarity;
        vec![
            id.v * sign,
            id.d[VGS],
            id.d[VDS],
            id.d[VBS],
            ch.vth.v * sign,
            ch.vdsat.v * sign,
            flows[BODY_DRAIN].i.v * sign,
            flows[BODY_SOURCE].i.v * sign,
            v[VGS] * sign,
            v[VDS] * sign,
            v[VBS] * sign,
        ]
    }
}
