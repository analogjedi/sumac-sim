/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! ngspice's power MOSFET, `.model NAME vdmos`: the square law with a weak inversion, a gate whose
//! capacitance to the drain follows the voltage between them, resistances at every terminal, and the
//! diode from source to drain that such a transistor has by its construction.
//!
//! Names, defaults and equations are those of ngspice 47 (`src/spicelib/devices/vdmos`: copyright 1990
//! Regents of the University of California, author 1985 Thomas L. Quarles, modified 2000 AlansFixes,
//! VDMOS: 2018 Holger Vogt, 2020 Dietmar Warning; its noise: author 1987 Gary W. Ng; the capacitances:
//! `DevCapVDMOS` in `devsup.c`), restated with exact slopes. The differences:
//!
//! * `lambda` counts the size of the voltage from drain to source also where the current flows back.
//! * The gate has charges, not capacitances that are added up over the steps. Both capacitances are
//!   functions of their own voltage alone, so there is a charge for each, and a cycle ends where it began.
//! * The part of the drain's resistance that depends on the voltage (`rq`, `vq`) follows the voltage of
//!   the same point, with its slope.
//! * All resistances have noise, and so has the diode.
//! * Self-heating and the soft recovery of the diode are not there.

use crate::card::constants::CELSIUS;
use crate::card::{multiplier, temperature, Card, Cards, Names};
use crate::compact::{parameters, Batch, BranchNoise, Flow, Instance, Model, SeriesResistor, Shape};
use crate::diode::breakdown_voltage;
use crate::junction::{self, at_temperature, critical_voltage, hold, shortest, silicon_gap, thermal_voltage, Depletion};
use crate::mos_parts::{self as parts, acting, show, Heat, Must, Noise, VBS, VDS, VGS};
use crate::{error, only};
use sumac_bsim4::limiting;
use sumac_circuit::{Circuit, Device, DeviceId, Kind, ModelKind};
use sumac_device::{BuildError, DeviceBuilder, System, UnknownKind};
use sumac_num::{real, Dual, Lane, LaneWith, MaskOps};
use std::collections::{BTreeMap, HashSet};
use std::f64::consts::{FRAC_PI_2, LN_2};

pub(crate) const NAMES: Names = Names {
    kinds: &[ModelKind::VdmosN, ModelKind::VdmosP],
    what: "VDMOS",
    known: &[
        "vto", "kp", "lambda", "theta", "rd", "rs", "rg", "rq", "vq", "mtriode", "subshift", "ksubthres", "tcvth", "mu",
        "texp0", "texp1", "trd1", "trd2", "trg1", "trg2", "trs1", "trs2", "trb1", "trb2", "tksubthres1", "tksubthres2",
        "rds", "rb", "is", "n", "bv", "ibv", "nbv", "tt", "eg", "xti", "vj", "cjo", "m", "fc", "cgdmin", "cgdmax", "a",
        "cgs", "kf", "af", "tnom", "phi",
    ],
    aliases: &[("vth0", "vto"), ("vtotc", "tcvth"), ("bex", "mu")],
    unsupported: &[("vp", "soft recovery of the body diode")],
    // Limits that ngspice can watch over, what counts with self-heating only, and LTspice's weak inversion.
    ignored: &[
        "vgs_max", "vgd_max", "vds_max", "vgsr_max", "vgdr_max", "pd_max", "id_max", "idr_max", "te_max", "rth_ext",
        "derating", "rthjc", "rthca", "cthj", "subthres", "subslope",
    ],
};

/// What every value on a card must be, with its unit.
const LIMITS: &[(&str, &str, Must)] = &[
    ("kp", "A/V^2", Must::Positive),
    ("theta", "1/V", Must::NotNegative),
    ("rd", "ohm", Must::NotNegative),
    ("rs", "ohm", Must::NotNegative),
    ("rg", "ohm", Must::NotNegative),
    ("rq", "ohm", Must::NotNegative),
    ("rb", "ohm", Must::NotNegative),
    ("rds", "ohm", Must::NotNegative),
    ("mtriode", "", Must::Positive),
    ("ksubthres", "V", Must::Positive),
    ("is", "A", Must::NotNegative),
    ("n", "", Must::Positive),
    ("ibv", "A", Must::Positive),
    ("nbv", "", Must::Positive),
    ("tt", "s", Must::NotNegative),
    // ngspice takes 0.1 eV for less, with a warning.
    ("eg", "eV", Must::AtLeast(0.1)),
    ("vj", "V", Must::Positive),
    ("cjo", "F", Must::NotNegative),
    ("m", "", Must::Grading),
    ("fc", "", Must::UpTo(0.95)),
    ("cgdmin", "F", Must::NotNegative),
    ("cgs", "F", Must::NotNegative),
    ("a", "1/V", Must::NotNegative),
    ("kf", "", Must::NotNegative),
    ("phi", "V", Must::Positive),
];

/// Capacitance from gate to drain far below 0 V and far above, farads.
const CGD: [f64; 2] = [2e-11, 2e-9];
/// Conductance between drain and source of a card without `rds`, for the solver and once for each
/// transistor, however many copies of it there are.
const SHUNT: f64 = 1e-15;
/// The least saturation current of the diode, as of every diode here.
const LEAST_IS: f64 = 1e-28;

/// Builder for transistors whose card is of type `vdmos`.
pub struct Vdmos;

impl DeviceBuilder for Vdmos {
    fn claims(&self, circuit: &Circuit, dev: DeviceId) -> bool {
        let d = &circuit.devices[dev as usize];
        d.kind == Kind::Mosfet && d.model.is_some_and(|m| NAMES.kinds.contains(&circuit.models[m as usize].kind))
    }

    fn build(&self, circuit: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        let mut cards = Cards::new(circuit, &NAMES);
        let mut groups: BTreeMap<Structure, Vec<Instance<Params<f64>>>> = BTreeMap::new();
        let mut told = HashSet::new();
        for &device in devs {
            let d = &circuit.devices[device as usize];
            only(d, &["m", "temp", "dtemp", "off", "icvds", "icvgs"])?;
            if d.nodes.len() != 3 {
                return Err(error(d, format!("needs 3 nodes (drain, gate, source), has {}", d.nodes.len())));
            }
            let m = multiplier(d)?;
            if m == 0.0 {
                continue;
            }
            let card = cards.of(d)?;
            let model = &circuit.models[d.model.expect("it has a card") as usize];
            if told.insert(d.model) {
                sys.warnings.extend(check(d, card, &model.params)?);
            }
            let pmos = model.kind == ModelKind::VdmosP;
            let params = parameters(circuit, d, card, m, pmos, &mut sys.warnings)?;
            let structure = Structure {
                pmos,
                quasi: params.extra > 0.0,
                rd: params.rd > 0.0,
                rs: params.g_source > 0.0,
                rg: params.g_gate > 0.0,
                rb: params.g_body > 0.0,
                rds: card.or("rds", 0.0) > 0.0,
            };
            let mut unknowns = d.nodes.clone();
            let inner = [(structure.rd, "drain"), (structure.rs, "source"), (structure.rg, "gate"), (structure.rb, "body")];
            for (_, name) in inner.iter().filter(|(present, _)| *present) {
                unknowns.push(sys.add_unknown(format!("{}#{name}", d.name), UnknownKind::Voltage));
            }
            groups.entry(structure).or_default().push(Instance { device, unknowns, params });
        }
        for (structure, instances) in groups {
            let model = Transistor { polarity: structure.polarity() };
            sys.batches.push(match structure.quasi {
                false => Box::new(Batch::<_, 3, 4, 5>::new(model, structure.shape(), &instances)),
                true => Box::new(Batch::<_, 5, 5, 5>::new(model, structure.shape(), &instances)),
            });
        }
        Ok(())
    }
}

/// Refuse what no transistor can have, and return what is worth a warning.
fn check(d: &Device, card: &Card, given: &sumac_circuit::Params) -> Result<Vec<String>, BuildError> {
    let refused = |what: String| error(d, format!("model '{}': {what}", card.name));
    parts::check_values(card, LIMITS).map_err(refused)?;
    let [low, high] = [("cgdmin", CGD[0]), ("cgdmax", CGD[1])].map(|(name, default)| card.or(name, default));
    if high < low {
        return Err(refused(format!("cgdmax is {} F; it must not be below cgdmin, {} F", show(high), show(low))));
    }
    if card.get("bv") == Some(0.0) {
        return Err(refused("bv is 0 V; it must not be 0".into()));
    }
    let mut notes: Vec<String> = given
        .iter()
        .filter(|(n, _)| n.as_str() == "phi" || NAMES.ignored.contains(&n.as_str()))
        .map(|(n, _)| match n.as_str() {
            "phi" => format!("model '{}': 'phi' is read and has no effect, as in ngspice", card.name),
            "subthres" | "subslope" => format!(
                "model '{}': '{n}' is LTspice's and is not used, as in ngspice: weak inversion follows ksubthres and subshift",
                card.name
            ),
            "rthjc" | "rthca" | "cthj" => {
                format!("model '{}': '{n}' is read and not used: there is no self-heating", card.name)
            }
            _ => format!("model '{}': '{n}' is read and not checked", card.name),
        })
        .collect();
    let mut idle = |why: &str| notes.push(format!("model '{}': quasi-saturation needs {why}; it is off, as in ngspice", card.name));
    match (card.get("rq"), card.get("vq")) {
        (Some(_), Some(0.0)) => return Err(refused("vq is 0 V; it must not be 0".into())),
        (Some(_), Some(_)) if card.or("rd", 0.0) == 0.0 => idle("a drain resistance rd"),
        (Some(_), None) | (None, Some(_)) => idle("both rq and vq"),
        _ => {}
    }
    Ok(notes)
}

/// Transistors that agree in all of this share a batch.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Structure {
    pmos: bool,
    /// Whether the resistance of the drain depends on the voltage.
    quasi: bool,
    rd: bool,
    rs: bool,
    rg: bool,
    rb: bool,
    /// Whether the card gives a resistance between drain and source.
    rds: bool,
}

// Branches. Those of the gate carry charge alone. The last one is there with quasi-saturation only.
const GATE_SOURCE: usize = 0;
const GATE_DRAIN: usize = 1;
const CHANNEL: usize = 2;
const DIODE: usize = 3;
const DRAIN: usize = 4;

// Controlling voltages beside `VGS` and `VDS`: along the diode, and with quasi-saturation along the
// resistance of the drain and between the terminals.
const DIODE_V: usize = VBS;
const ALONG_DRAIN: usize = 3;
const OUTSIDE: usize = 4;

impl Structure {
    fn polarity(self) -> f64 {
        if self.pmos {
            -1.0
        } else {
            1.0
        }
    }

    fn shape(self) -> Shape {
        let [drain, gate, source] = [0, 1, 2];
        let mut n_local = 3;
        let mut resistors = Vec::new();
        let mut inner = |which: usize, present: bool, outer: u8, label| {
            if !present {
                return outer;
            }
            n_local += 1;
            // With quasi-saturation the drain's resistance is a branch of the model.
            if !(which == 0 && self.quasi) {
                resistors.push(SeriesResistor { which, ends: (outer, n_local - 1), label });
            }
            n_local - 1
        };
        let d = inner(0, self.rd, drain, "rd");
        let s = inner(1, self.rs, source, "rs");
        let g = inner(2, self.rg, gate, "rg");
        let anode = inner(3, self.rb, source, "rb");
        resistors.push(SeriesResistor { which: 4, ends: (drain, source), label: if self.rds { "rds" } else { "" } });
        let mut inputs = vec![(g, s), (d, s), (anode, drain)];
        let mut branches =
            vec![((g, s), vec![VGS]), ((g, d), vec![VGS, VDS]), ((d, s), vec![VGS, VDS]), ((anode, drain), vec![DIODE_V])];
        if self.quasi {
            inputs.extend([(drain, d), (drain, source)]);
            branches.push(((drain, d), vec![ALONG_DRAIN, OUTSIDE]));
        }
        Shape {
            n_local: n_local as usize,
            n_private: n_local as usize - 3,
            inputs,
            branches,
            resistors,
            capacitors: vec![],
            polarity: self.polarity(),
        }
    }
}

parameters! {
    /// One transistor at its temperature, with all its copies. Voltages are those of an n-channel.
    Params {
        /// How many there are.
        copies: L,
        vth: L,
        beta: L,
        lambda: L,
        theta: L,
        mtriode: L,
        subshift: L,
        /// Voltage of the gate that multiplies the current by e^2 far below the threshold.
        slope: L,
        cgs: L,
        /// The capacitance to the drain: `swing` times a function of `a v` from -pi/2 to 1, and `middle`.
        swing: L,
        middle: L,
        a: L,
        /// The diode: emission coefficient times kT/q, saturation current, transit time, and the
        /// reverse voltage at which breakdown begins, infinite for never, with its own exponential.
        vte: L,
        is: L,
        transit_time: L,
        breakdown: L,
        vt_breakdown: L,
        critical: L,
        layer: Depletion<L>,
        /// Of the resistances, zero where there is none, and between drain and source.
        g_drain: L,
        g_source: L,
        g_gate: L,
        g_body: L,
        shunt: L,
        /// Resistance of the drain, the part that comes with the voltage, and how much voltage.
        rd: L,
        extra: L,
        vq: L,
        noise: Noise<L>,
        // Where Newton's method starts.
        start_vgs: L,
        start_vds: L,
        start_diode: L,
    }
}

fn parameters(
    c: &Circuit,
    d: &Device,
    card: &Card,
    m: f64,
    pmos: bool,
    warnings: &mut Vec<String>,
) -> Result<Params<f64>, BuildError> {
    let fault = |what: String| error(d, format!("model '{}': {what}", card.name));
    let sign = if pmos { -1.0 } else { 1.0 };
    let t = Heat { now: temperature(c, d)?, nominal: card.get("tnom").unwrap_or(c.options.tnom) + CELSIUS };
    if t.nominal <= 0.0 {
        return Err(fault(format!("tnom is {} Celsius", show(t.nominal - CELSIUS))));
    }
    let (dt, ratio) = (t.now - t.nominal, t.now / t.nominal);
    // A value times a polynomial of the temperature, which must not turn its sign.
    let warmed = |name: &str, own: f64, unit: &str, [first, second]: [&str; 2]| {
        let v = own * (1.0 + card.or(first, 0.0) * dt + card.or(second, 0.0) * dt * dt);
        if own > 0.0 && !(v > 0.0) {
            let celsius = show(t.now - CELSIUS);
            let what = format!("{name}, {} {unit}, becomes {} {unit} at {celsius} Celsius", show(own), show(v));
            return Err(fault(format!("{what}; it must be positive")));
        }
        Ok(v)
    };
    let resistance = |name: &str, temperature: [&str; 2]| warmed(name, card.or(name, 0.0), "ohm", temperature);
    let rd = match card.get("texp0") {
        // The exponent counts where it is given, and else the polynomial, as in ngspice.
        Some(exponent) => card.or("rd", 0.0) * real::pow(ratio, exponent),
        None => resistance("rd", ["trd1", "trd2"])?,
    };
    let (rs, rg) = (resistance("rs", ["trs1", "trs2"])?, resistance("rg", ["trg1", "trg2"])?);
    let rb = resistance("rb", ["trb1", "trb2"])?;
    let conductance = |r: f64| if r > 0.0 { m / r } else { 0.0 };
    let shunt = conductance(card.or("rds", 0.0));
    let vq = card.or("vq", 0.0).abs();
    let quasi = rd > 0.0 && vq > 0.0;

    let vth = sign * (card.or("vto", sign * 3.0) + card.or("tcvth", 0.0) * dt);
    let beta = card.or("kp", if pmos { 10.0 } else { 20.0 }) * m * real::pow(ratio, card.or("mu", -1.5));
    let slope = warmed("ksubthres", card.or("ksubthres", 0.1), "V", ["tksubthres1", "tksubthres2"])?;
    // The two functions are 0 and flat at 0 V, and end at -pi/2 and at 1.
    let [low, high] = [card.or("cgdmin", CGD[0]), card.or("cgdmax", CGD[1])];
    let swing = (high - low) / (1.0 + FRAC_PI_2);

    let vt = thermal_voltage(t.now);
    let (n, vj, grading) = (card.or("n", 1.0), card.or("vj", 0.8), card.or("m", 0.5));
    let vte = n * vt;
    let growth = ((ratio - 1.0) * card.or("eg", 1.11) / vt + card.or("xti", 3.0) * real::ln(ratio)) / n;
    let is = m * card.or("is", 1e-14).max(LEAST_IS) * real::exp(growth);
    let (potential, cjo) = at_temperature(t.now, t.nominal, silicon_gap, vj, m * card.or("cjo", 5e-10), grading);
    let potential = if cjo == 0.0 { potential } else { hold(potential, [&card.name, "vj"], vj, t.now, warnings) };
    let layer = Depletion::graded(cjo, potential, grading, card.or("fc", 0.5)).map_err(fault)?;
    let vt_breakdown = card.or("nbv", 1.0) * vt;
    let breakdown = match card.get("bv") {
        Some(bv) => breakdown_voltage(bv.abs(), m * card.or("ibv", 1e-10), is, vt_breakdown, vt)
            .ok_or_else(|| fault("bv and ibv do not fit the saturation current of the body diode".into()))?,
        None => f64::INFINITY,
    };
    let critical = critical_voltage(is, vte).max(vte);

    // What the line says, if it says anything. Else a transistor just turned on, as in ngspice.
    let given = ["icvgs", "icvds"].map(|name| sign * d.params.get_or(name, 0.0));
    let start = if d.params.get_or("off", 0.0) != 0.0 {
        [0.0; 3]
    } else if given.iter().any(|v| *v != 0.0) {
        [given[0], given[1], -given[1]]
    } else {
        [vth + 0.1, 0.0, critical]
    };
    Ok(Params {
        copies: m,
        vth,
        beta,
        lambda: card.or("lambda", 0.0),
        theta: card.or("theta", 0.0),
        mtriode: card.or("mtriode", 1.0),
        subshift: card.or("subshift", 0.0),
        slope,
        cgs: m * card.or("cgs", 1.4e-9),
        swing: m * swing,
        middle: m * (high - swing),
        a: card.or("a", 1.0),
        vte,
        is,
        transit_time: card.or("tt", 0.0),
        breakdown,
        vt_breakdown,
        critical,
        layer,
        g_drain: conductance(rd),
        g_source: conductance(rs),
        g_gate: conductance(rg),
        g_body: conductance(rb),
        shunt: if shunt > 0.0 { shunt } else { SHUNT },
        rd: rd / m,
        extra: if quasi { card.or("rq", 0.0) / m * real::pow(ratio, card.or("texp1", 0.3)) } else { 0.0 },
        vq,
        noise: Noise::by_current(card.or("kf", 0.0), card.or("af", 1.0), t, m),
        start_vgs: start[0],
        start_vds: start[1],
        start_diode: start[2],
    })
}

struct Transistor {
    polarity: f64,
}

/// `ln(1 + e^x)` and its slope, for any `x`.
#[inline(always)]
fn softplus<L: Lane, const V: usize>(x: Dual<L, V>) -> Dual<L, V> {
    let small = (-x.v.abs()).exp();
    let up = x.v.is_gt(L::splat(0.0));
    let whole = small + 1.0;
    x.chain(L::select(up, x.v, L::splat(0.0)) + small.ln_1p(), L::select(up, L::splat(1.0), small) / whole)
}

/// The channel, seen from the side that acts as source.
struct Channel<L, const V: usize> {
    ids: Dual<L, V>,
    /// How far the gate is above the threshold, with the weak inversion below it.
    over: Dual<L, V>,
}

/// The square law, for `vds >= 0`.
#[inline(always)]
fn channel<L: Lane, const V: usize>(p: &Params<L>, vgs: Dual<L, V>, vds: Dual<L, V>) -> Channel<L, V> {
    let vgst = vgs - p.vth;
    let over = softplus((vgst - p.subshift) / p.slope) * p.slope;
    let nothing = Dual::constant(L::splat(0.0));
    let above = Dual::select(vgst.v.is_gt(L::splat(0.0)), vgst, nothing);
    let along = vds * p.mtriode;
    let square =
        Dual::select(over.v.is_le(along.v), over.sq() * L::splat(0.5), along * (over - along * L::splat(0.5)));
    let beta = (vds * p.lambda + L::splat(1.0)) / (above * p.theta + L::splat(1.0)) * p.beta;
    Channel { ids: beta * square, over }
}

/// Charge from gate to drain, of which the capacitance is `swing tanh(a v) + middle` for a gate above
/// the drain and `swing atan(a v) + middle` below.
#[inline(always)]
fn gate_drain<L: Lane, const V: usize>(p: &Params<L>, v: Dual<L, V>) -> Dual<L, V> {
    let k = L::splat;
    let u = v.v * p.a;
    // The integral over `u` and the function itself.
    let (integral, function) = L::cond(
        u.is_gt(k(0.0)),
        || {
            let small = (u * -2.0).exp();
            (u + small.ln_1p() - LN_2, (k(1.0) - small) / (small + 1.0))
        },
        || {
            let angle = u.atan();
            (u * angle - (u * u).ln_1p() * 0.5, angle)
        },
    );
    // Close to 0 V hardly a digit of these differences is left: the series of both, up to u^8.
    let z = u * u;
    let series = |c: [f64; 4]| z * (z * (z * (z * c[3] + c[2]) + c[1]) + c[0]);
    let near = L::select(
        u.is_gt(k(0.0)),
        series([1.0 / 2.0, -1.0 / 12.0, 1.0 / 45.0, -17.0 / 2520.0]),
        series([1.0 / 2.0, -1.0 / 12.0, 1.0 / 30.0, -1.0 / 56.0]),
    );
    let integral = L::select(u.abs().is_lt(k(0.01)), near, integral);
    let some = p.a.is_gt(k(0.0));
    let integral = L::select(some, integral / L::select(some, p.a, k(1.0)), k(0.0));
    v.chain(p.swing * integral + p.middle * v.v, p.swing * function + p.middle)
}

/// Current of the body diode, without `gmin`.
#[inline(always)]
fn diode<L: LaneWith<Dual<L, V>>, const V: usize>(p: &Params<L>, v: Dual<L, V>) -> Dual<L, V> {
    L::cond(
        v.v.is_lt(-p.breakdown).and(v.v.is_lt(p.vte * -3.0)),
        || -junction::exp(-(v + p.breakdown) / p.vt_breakdown),
        || junction::ideal(v, p.vte),
    ) * p.is
}

/// The resistance of the drain with `outside` from drain to source.
#[inline(always)]
fn drain_resistance<L: Lane, const V: usize>(p: &Params<L>, outside: Dual<L, V>) -> Dual<L, V> {
    let nothing = Dual::constant(L::splat(0.0));
    let outside = Dual::select(outside.v.is_gt(L::splat(0.0)), outside, nothing);
    outside / (outside + p.vq) * p.extra + p.rd
}

/// With three voltages and four branches, or, with quasi-saturation, five of each.
impl<const V: usize, const B: usize> Model<V, B, 5> for Transistor {
    type Params<L: Lane> = Params<L>;
    const LIMITED: usize = 3;
    const COST: f64 = 80.0;
    const INTERNALS: &'static [&'static str] =
        &["id", "vgs", "vds", "von", "vth", "gm", "gds", "cgs", "cgd", "cds", "idio", "qdio", "rd", "rs"];
    const CHARGE_ONLY: &'static [usize] = &[GATE_SOURCE, GATE_DRAIN];

    fn bend(&self, p: &Params<f64>) -> f64 {
        shortest([
            // The current goes with the square of the exponential.
            (true, p.slope / 2.0),
            (true, p.vte),
            (p.breakdown.is_finite(), p.vt_breakdown),
            (true, p.layer.bend()),
            (p.a > 0.0 && p.swing > 0.0, 1.0 / p.a),
        ])
    }

    #[inline(always)]
    fn flows<L: LaneWith<Dual<L, V>>>(&self, p: &Params<L>, v: [Dual<L, V>; V], gmin: f64, charges: bool) -> [Flow<L, V>; B] {
        let nothing = Dual::constant(L::splat(0.0));
        let ([vgs, vds, _], forward) = acting([v[VGS], v[VDS], nothing]);
        let ids = channel(p, vgs, vds).ids;
        let junction = diode(p, v[DIODE_V]);
        let (mut i, mut q) = ([nothing; B], [nothing; B]);
        i[CHANNEL] = Dual::select(forward, ids, -ids);
        i[DIODE] = junction + v[DIODE_V] * (p.copies * gmin);
        if B > DRAIN {
            i[DRAIN] = v[ALONG_DRAIN] / drain_resistance(p, v[OUTSIDE]);
        }
        if charges {
            q[GATE_SOURCE] = v[VGS] * p.cgs;
            q[GATE_DRAIN] = gate_drain(p, v[VGS] - v[VDS]);
            q[DIODE] = junction * p.transit_time + p.layer.charge(v[DIODE_V]);
        }
        std::array::from_fn(|k| Flow { i: i[k], q: q[k] })
    }

    fn start<L: Lane>(&self, p: &Params<L>) -> [L; V] {
        let first = [p.start_vgs, p.start_vds, p.start_diode];
        std::array::from_fn(|k| if k < 3 { first[k] } else { L::splat(0.0) })
    }

    #[inline(always)]
    fn limit<L: Lane>(&self, p: &Params<L>, mut v: [L; V], old: [L; V]) -> [L; V] {
        let zero = L::splat(0.0);
        let same = |new: L, _: L| new;
        let [vgs, vds, _] = parts::limit([v[VGS], v[VDS], zero], [old[VGS], old[VDS], zero], p.vth, same, same);
        let (new, before) = (v[DIODE_V], old[DIODE_V]);
        // In breakdown the exponential runs the other way.
        let near = (p.vt_breakdown * 10.0 - p.breakdown).min(zero);
        v[DIODE_V] = L::cond(
            new.is_lt(near),
            || {
                let beyond = -(new + p.breakdown);
                let limited = limiting::junction_at(beyond, -(before + p.breakdown), p.vt_breakdown, p.critical);
                L::select(limited.is_lt(beyond).or(limited.is_gt(beyond)), -(limited + p.breakdown), new)
            },
            || limiting::junction_at(new, before, p.vte, p.critical),
        );
        (v[VGS], v[VDS]) = (vgs, vds);
        v
    }

    #[inline(always)]
    fn conductances<L: Lane>(&self, p: &Params<L>) -> [L; 5] {
        [p.g_drain, p.g_source, p.g_gate, p.g_body, p.shunt]
    }

    fn four_kt<L: Lane>(&self, p: &Params<L>) -> L {
        p.noise.four_kt
    }

    fn noise<L: LaneWith<Dual<L, V>>>(&self, p: &Params<L>, v: &[L; V], flows: &[Flow<L, V>; B]) -> Vec<BranchNoise<L>> {
        let (ch, vds) = seen(p, v);
        let mut all = vec![
            p.noise.channel(CHANNEL, [ch.ids.v, ch.ids.d[VGS], ch.ids.d[VDS], vds, ch.over.v / p.mtriode]),
            junction::noise(DIODE, &flows[DIODE], v, DIODE_V, p.noise.four_kt, "idio"),
        ];
        if B > DRAIN {
            let white = p.noise.four_kt / drain_resistance(p, Dual::<L, 0>::constant(v[OUTSIDE])).v;
            let (flicker, exponent) = (L::splat(0.0), L::splat(1.0));
            all.push(BranchNoise { branch: DRAIN, white, flicker, exponent, label: "rd" });
        }
        all
    }

    /// The values and signs of ngspice: voltages and currents are those of an n-channel, but `von`
    /// and `vth` are the transistor's own.
    fn internals<L: LaneWith<Dual<L, V>>>(&self, p: &Params<L>, v: &[L; V], _: &[L; 5], flows: &[Flow<L, V>; B]) -> Vec<L> {
        let (ch, _) = seen(p, v);
        let zero = L::splat(0.0);
        let of = |g: L| L::select(g.is_gt(zero), L::splat(1.0) / g, zero);
        let rd = if B > DRAIN {
            drain_resistance(p, Dual::<L, 0>::constant(v[OUTSIDE])).v
        } else {
            p.rd
        };
        vec![
            flows[CHANNEL].i.v,
            v[VGS],
            v[VDS],
            p.vth * self.polarity,
            p.vth * self.polarity,
            ch.ids.d[VGS],
            ch.ids.d[VDS],
            flows[GATE_SOURCE].q.d[VGS],
            flows[GATE_DRAIN].q.d[VGS],
            flows[DIODE].q.d[DIODE_V],
            flows[DIODE].i.v,
            flows[DIODE].q.v,
            rd,
            of(p.g_source),
        ]
    }
}

/// The channel with the slopes by the voltages as seen from the side that acts as source, and the
/// voltage along it.
fn seen<L: LaneWith<Dual<L, V>>, const V: usize>(p: &Params<L>, v: &[L; V]) -> (Channel<L, V>, L) {
    let constant = |v: L| Dual::<L, V>::constant(v);
    let ([vgs, vds, _], _) = acting([constant(v[VGS]), constant(v[VDS]), constant(L::splat(0.0))]);
    (channel(p, Dual::input(vgs.v, VGS), Dual::input(vds.v, VDS)), vds.v)
}
