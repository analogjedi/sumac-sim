/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! MOSFET level 3 of SPICE: the semi-empirical model for short channels, in the transistor of `mosfet.rs`.
//!
//! Names, defaults and equations are those of ngspice 47 (`src/spicelib/devices/mos3`: copyright 1990
//! Regents of the University of California, author 1985 Thomas L. Quarles, modified 2000
//! AlansFixes), restated with exact slopes; those there are partly others than the slopes of its current. Of the two forms
//! that ngspice has of the shortening of the channel, this is the one without a jump at saturation: `badmos3`, which chooses the
//! other, is no option here.

use crate::card::constants::{K, Q, REFERENCE};
use crate::card::{Card, Names};
use crate::compact::parameters;
use crate::junction::{silicon_gap, thermal_voltage};
use crate::mos_parts::{self as parts, Must, EPS0, INTRINSIC, SILICON};
use crate::mosfet::{self, Around, Gate, Level, Site};
use sumac_circuit::{Circuit, Device, DeviceId};
use sumac_device::{BuildError, DeviceBuilder, System};
use sumac_num::{real, Dual, Lane};

/// The oxide of a card that gives none, metres.
const TOX: f64 = 1e-7;
/// Grading coefficient of the junctions' side walls where the card gives none. Level 1 has another.
const MJSW: f64 = 0.33;
/// The static feedback of `eta` = 1 in a channel of 1 m on an oxide of 1 F/m^2, F m.
const FEEDBACK: f64 = 8.15e-22;
/// L. D. Yau's trapezoid of charge below the gate, with the cylindrical junctions of L. M. Dang: the width of the
/// depletion layer at the junction, by a polynomial of the width of the layer below the channel, both in units of the depth
/// of the junction.
const CYLINDER: [f64; 3] = [0.0631353, 0.8013292, -0.01110777];
/// The least conductance of a saturated channel from which the field at its end is computed, siemens for one transistor.
const LEAST_CONDUCTANCE: f64 = 1e-12;

/// Builder for MOSFETs whose card says `level = 3`.
pub struct Mos3;

impl DeviceBuilder for Mos3 {
    fn claims(&self, circuit: &Circuit, dev: DeviceId) -> bool {
        mosfet::claims(circuit, dev, |card| card.get("level") == Some(3.0))
    }

    fn mosfet_models(&self) -> Option<&'static str> {
        Some("level 3 (SPICE level 3)")
    }

    fn build(&self, circuit: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        mosfet::build::<ShortChannel>(circuit, devs, sys)
    }
}

const FROM_DOPING: &str = "a depletion layer that is given and does not follow from nsub";

/// What the values that level 1 does not have must be, with their units.
const LIMITS: &[(&str, &str, Must)] = &[
    ("vmax", "m/s", Must::NotNegative),
    ("xj", "m", Must::NotNegative),
    ("nfs", "per cm^2", Must::NotNegative),
    ("delta", "", Must::NotNegative),
    ("theta", "1/V", Must::NotNegative),
    ("kappa", "", Must::NotNegative),
];

parameters! {
    /// One transistor at its size and temperature, with all its copies. Voltages are those of an NMOS.
    Params {
        around: Around<L>,
        beta: L,
        theta: L,
        gamma: L,
        sqrt_phi: L,
        vbi: L,
        /// How much of the voltage along the channel comes off the threshold.
        eta: L,
        /// The width of the depletion layer below the channel at 1 V, and how far the junctions reach below the gate, both
        /// in depths of the junction; and that depth in lengths of the channel. All are 0 if short channels are as long ones.
        layer: L,
        below: L,
        depth: L,
        /// The effect of a narrow channel.
        narrow: L,
        /// kT/q if the channel conducts below the threshold, else 0; and the part of the surface states in its slope.
        weak: L,
        states: L,
        /// The voltage along the channel at which its carriers are fast, before `theta`; 0 if they never are.
        fast: L,
        /// `kappa alpha`, by which the channel becomes shorter, and its root.
        shortening: L,
        root: L,
        length: L,
        /// See [`LEAST_CONDUCTANCE`].
        least: L,
    }
}

struct ShortChannel;

/// The carriers of silicon at this temperature, per cubic metre.
fn intrinsic(t: f64) -> f64 {
    let ratio = t / 300.0;
    INTRINSIC * ratio * ratio.sqrt() * real::exp(0.5 * silicon_gap(t) * (1.0 / 300.0 - 1.0 / t) * Q / K)
}

/// The threshold and all that follows from it but the current.
struct Bias<L, const V: usize> {
    on: Gate<L, V>,
    /// The gate voltage above the threshold that makes the channel, not below that in weak inversion.
    over: Dual<L, V>,
    /// `1 + fb`: how much steeper the charge below the channel grows than that in it.
    body: Dual<L, V>,
    /// By how much the gate slows the carriers down.
    slower: Dual<L, V>,
    /// See [`Params::fast`], with `theta`.
    fast: Dual<L, V>,
    /// The slope factor of the weak inversion.
    slope: Dual<L, V>,
}

#[inline(always)]
fn bias<L: Lane, const V: usize>(p: &Params<L>, [vgs, vds, vbs]: [Dual<L, V>; 3]) -> Bias<L, V> {
    let k = L::splat;
    let constant = Dual::<L, V>::constant;
    let (zero, one, phi) = (constant(k(0.0)), constant(k(1.0)), p.around.phi);
    // The root of what bends the bands, which goes to 0 slowly for a body that is forward biased.
    let reverse = vbs.v.is_le(k(0.0));
    let root = (constant(phi) - Dual::select(reverse, vbs, zero)).sqrt();
    let forward = constant(p.sqrt_phi) / (one + Dual::select(reverse, zero, vbs) / (phi * 2.0));
    let root = Dual::select(reverse, root, forward);
    let bent = root.sq();
    // The junctions carry a part of the charge below a short channel.
    let layer = root * p.layer;
    let width = one - (layer / (layer + one)).sq();
    let wide = (layer * k(CYLINDER[2]) + k(CYLINDER[1])) * layer + k(CYLINDER[0]);
    let short = one - ((wide + p.below) * width.sqrt() - p.below) * p.depth;
    let gamma = short * p.gamma;
    let body = gamma / (root * k(4.0)) + p.narrow + k(1.0);
    let charge = gamma * root + bent * p.narrow;
    let vth = charge + p.vbi - vds * p.eta;
    let slope = charge / (bent * k(2.0)) + p.states + k(1.0);
    let von = vth + slope * p.weak;
    let gate = Dual::select(vgs.v.is_gt(von.v), vgs, von);
    let over = gate - vth;
    let slower = over * p.theta + k(1.0);
    // Saturation: where the channel ends, or where the carriers are fast, or a little before both. The difference
    // `over + fast - sqrt(over^2 + fast^2)`, without a loss of digits.
    let end = over / body;
    let fast = slower * p.fast;
    let both = end * fast * k(2.0) / (end + fast + (end.sq() + fast.sq()).sqrt());
    let vdsat = Dual::select(p.fast.is_gt(k(0.0)), both, end);
    Bias { on: Gate { von, vgst: vgs - von, vdsat }, over, body, slower, fast, slope }
}

/// By how much the channel is shorter than it is long.
#[inline(always)]
fn shortening<L: Lane, const V: usize>(p: &Params<L>, vds: Dual<L, V>, b: &Bias<L, V>, ids: Dual<L, V>) -> Dual<L, V> {
    let k = L::splat;
    let zero = Dual::<L, V>::constant(k(0.0));
    let vdsat = b.on.vdsat;
    let (saturated, limited) = (vds.v.is_gt(vdsat.v), p.fast.is_gt(k(0.0)));
    let shorter = L::cond(
        limited,
        // From the field at the end of the channel, which its conductance there tells.
        || {
            let share = vdsat / (vdsat + b.fast);
            let conductance = ids * share / b.fast;
            let conductance = Dual::select(conductance.v.is_gt(p.least), conductance, Dual::constant(p.least));
            let field = ids * (p.shortening * k(0.5) / p.length) / conductance;
            let rest = (vds - vdsat) * p.shortening;
            Dual::select(saturated, rest / (field + (field.sq() + rest).sqrt()), zero)
        },
        // Without a limit to the speed. It begins below saturation, with a fourth power that meets the root there.
        || {
            let before = (vdsat * k(0.125)).sqrt() * (vds / vdsat).sq().sq();
            let after = (vds - vdsat * k(0.875)).sqrt();
            Dual::select(saturated, after, before) * p.root
        },
    );
    let shorter = Dual::select(p.shortening.is_gt(k(0.0)), shorter, zero);
    // The layers of drain and source would meet. Half the channel is left before that, and never nothing.
    let half = shorter.v.is_gt(p.length * 0.5);
    let met = Dual::constant(p.length) - Dual::constant(p.length * p.length * 0.25) / shorter;
    Dual::select(half, met, shorter)
}

impl Level for ShortChannel {
    const NUMBER: u8 = 3;
    const NAMES: Names = Names {
        kinds: mosfet::KINDS,
        what: "MOSFET level 3",
        known: &[
            "level", "vto", "kp", "gamma", "phi", "rd", "rs", "rsh", "cbd", "cbs", "is", "js", "pb", "cgso", "cgdo", "cgbo",
            "cj", "cjsw", "mj", "mjsw", "fc", "tox", "ld", "u0", "nsub", "nss", "tpg", "tnom", "kf", "af", "nlev", "gdsnoi",
            "l", "w", "xl", "wd", "xw", "delvto", "vmax", "xj", "nfs", "eta", "delta", "theta", "kappa",
            "rg", "rb", "rds", "n", "tt", "jssw", "pbsw", "lmin", "lmax", "wmin", "wmax",
        ],
        aliases: &[("vt0", "vto"), ("uo", "u0"), ("delvt0", "delvto")],
        // ngspice lists the two among its parameters and refuses a card with them.
        unsupported: &[("alpha", FROM_DOPING), ("xd", FROM_DOPING), parts::OF_HSPICE[0], parts::OF_HSPICE[1]],
        // Of levels 1 and 2, and `utra`, which SPICE's manual has and its models do not. `idle_parameters` tells that
        // they are not used.
        ignored: &["lambda", "neff", "ucrit", "uexp", "utra"],
    };
    const COST: f64 = 110.0;
    type Params<L: Lane> = Params<L>;

    fn check(d: &Device, card: &Card, tnom: f64) -> Result<Vec<String>, BuildError> {
        parts::check_values(card, LIMITS).map_err(|m| crate::error(d, format!("model '{}': {m}", card.name)))?;
        // At a temperature that is none the next step stops.
        parts::check_card(d, card, intrinsic(if tnom > 0.0 { tnom } else { REFERENCE }))?;
        Ok(Vec::new())
    }

    fn parameters(site: &Site, warnings: &mut Vec<String>) -> Result<Params<f64>, BuildError> {
        let (card, m) = (site.card, site.m);
        let oxide = parts::oxide(card.or("tox", TOX));
        let mut p = parts::prepare(card, site.sign, site.t, oxide, intrinsic(site.t.nominal)).map_err(|e| site.fault(e))?;
        let shift = site.sign * card.or("delvto", 0.0);
        p.vbi += shift;
        p.vto += shift;
        // The flicker noise does not know the corrections of the mask, as in ngspice.
        let (diffused, narrowed) = (site.size.l - 2.0 * card.or("ld", 0.0), site.size.w - 2.0 * card.or("wd", 0.0));
        let l = site.edge("length", "l - 2 ld + xl", diffused + card.or("xl", 0.0))?;
        let w = site.edge("width", "w - 2 wd + xw", narrowed + card.or("xw", 0.0))?;
        if card.or("kf", 0.0) > 0.0 {
            site.edge("length", "for the flicker noise, l - 2 ld,", diffused)?;
            site.edge("width", "for the flicker noise, w - 2 wd,", narrowed)?;
        }
        // How wide a depletion layer is: `sqrt(alpha v)`. Without a doping nothing is known of it.
        let alpha = card.get("nsub").map_or(0.0, |n| 2.0 * SILICON * EPS0 / (Q * n * 1e6));
        let xj = card.or("xj", 0.0);
        let short = |v: f64| if xj > 0.0 && alpha > 0.0 { v } else { 0.0 };
        let ratio = site.t.now / site.t.nominal;
        // In m^2/Vs.
        let mobility = card.or("u0", 600.0) / (ratio * ratio.sqrt()) * 1e-4;
        let shortening = card.or("kappa", 0.2) * alpha;
        let nfs = card.or("nfs", 0.0);
        Ok(Params {
            around: site.around([l, w], [diffused, narrowed], &p, MJSW, warnings)?,
            beta: p.kp * m * w / l,
            theta: card.or("theta", 0.0),
            gamma: p.gamma,
            sqrt_phi: p.phi.sqrt(),
            vbi: p.vbi,
            eta: card.or("eta", 0.0) * FEEDBACK / (oxide * l * l * l),
            layer: short(alpha.sqrt() / xj),
            below: short(card.or("ld", 0.0) / xj),
            depth: short(xj / l),
            narrow: card.or("delta", 0.0) * 0.5 * std::f64::consts::PI * SILICON * EPS0 / oxide / w,
            weak: if nfs > 0.0 { thermal_voltage(site.t.now) } else { 0.0 },
            // `nfs` is given per cm^2.
            states: Q * nfs * 1e4 / oxide,
            fast: l * card.or("vmax", 0.0) / mobility,
            shortening,
            root: shortening.sqrt(),
            length: l,
            least: LEAST_CONDUCTANCE * m,
        })
    }

    #[inline(always)]
    fn around<L: Lane>(p: &Params<L>) -> &Around<L> {
        &p.around
    }

    #[inline(always)]
    fn gate<L: Lane, const V: usize>(p: &Params<L>, v: [Dual<L, V>; 3]) -> Gate<L, V> {
        bias(p, v).on
    }

    #[inline(always)]
    fn channel<L: Lane, const V: usize>(p: &Params<L>, v: [Dual<L, V>; 3]) -> (Dual<L, V>, Gate<L, V>) {
        let k = L::splat;
        let (zero, one) = (Dual::<L, V>::constant(k(0.0)), Dual::<L, V>::constant(k(1.0)));
        let b = bias(p, v);
        let vds = v[parts::VDS];
        // The channel as if it were saturated from `vdsat` on.
        let along = Dual::select(vds.v.is_gt(b.on.vdsat.v), b.on.vdsat, vds);
        let ids = (b.over - along * b.body * k(0.5)) * along * p.beta / b.slower;
        let slowed = Dual::select(p.fast.is_gt(k(0.0)), ids / (along / b.fast + k(1.0)), ids);
        let ids = slowed / (one - shortening(p, vds, &b, slowed) / p.length);
        // Below `von` it falls by the exponential.
        let below = b.on.vgst.v.is_lt(k(0.0));
        let ids = L::cond(below, || ids * (Dual::select(below, b.on.vgst, zero) / (b.slope * p.weak)).exp(), || ids);
        // Without weak inversion exactly nothing below the threshold.
        (Dual::select(b.over.v.is_gt(k(0.0)), ids, zero), b.on)
    }

    /// The exponential of the weak inversion, at its steepest.
    fn bend(p: &Params<f64>) -> f64 {
        if p.weak > 0.0 {
            p.weak * (1.0 + p.states + 0.5 * p.narrow)
        } else {
            f64::INFINITY
        }
    }
}
