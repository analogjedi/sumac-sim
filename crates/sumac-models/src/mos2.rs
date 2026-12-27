/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! MOSFET level 2 of SPICE: the charge below the channel integrated along it, in the transistor of `mosfet.rs`.
//!
//! Names, defaults and equations are those of ngspice 47 (`src/spicelib/devices/mos2`: copyright 1990
//! Regents of the University of California, author 1985 Thomas L. Quarles, modified 2000
//! AlansFixes), restated with exact slopes; those there are partly others than the slopes of its current. In three places the
//! code there does something else than the model, and here the model counts:
//!
//! * With `vmax` and without `nfs` a channel below its threshold carries nothing. There, a negative saturation voltage makes
//!   it conduct up to 1 V below the threshold.
//! * Without `nsub` a channel that becomes shorter than 0.25 um stays above nothing without a jump. There, it becomes endlessly long
//!   at that point.
//! * With `vmax` the saturation voltage is the solution of its equation. There, the formulas for it miss that in long channels and
//!   with the body in forward bias.

use crate::card::constants::Q;
use crate::card::{Card, Names};
use crate::compact::parameters;
use crate::junction::{at_temperature, silicon_gap, thermal_voltage};
use crate::mos_parts::{self as parts, Must, EPS0, INTRINSIC, SILICON};
use crate::mosfet::{self, Around, Gate, Level, Site};
use sumac_circuit::{Circuit, Device, DeviceId};
use sumac_device::{BuildError, DeviceBuilder, System};
use sumac_num::{Dual, Lane, MaskOps};

/// The oxide of a card that gives none, metres.
const TOX: f64 = 1e-7;
/// Grading coefficient of the junctions' side walls where the card gives none. Level 1 has another.
const MJSW: f64 = 0.33;
/// The field from which the gate slows the carriers down where the card gives none, V/cm.
const UCRIT: f64 = 1e4;
/// The least length of a channel in a body whose doping is not known, metres.
const LEAST_LENGTH: f64 = 0.25e-6;
/// The least slope factor of the weak inversion. No channel has one below 1; the formula of the short channel comes
/// there, and to a current that grows without end below 0, where the layers of drain and source are longer than the channel.
const LEAST_SLOPE: f64 = 0.1;
/// Steps of Newton's method for the saturation voltage with fast carriers, before the last one. They start from the solution of a
/// channel whose charge falls in a straight line. Among 40,000 random transistors four leave rounding, and up to 2e-7 V with the
/// body forward biased by 0.5 V and more, of which the last one leaves rounding.
const STEPS: usize = 4;
/// Where the charge below the end of the channel is computed as if the bands were bent by this at least, volts.
const LEAST_BENDING: f64 = 1e-12;

/// Builder for MOSFETs whose card says `level = 2`.
pub struct Mos2;

impl DeviceBuilder for Mos2 {
    fn claims(&self, circuit: &Circuit, dev: DeviceId) -> bool {
        mosfet::claims(circuit, dev, |card| card.get("level") == Some(2.0))
    }

    fn mosfet_models(&self) -> Option<&'static str> {
        Some("level 2 (SPICE level 2)")
    }

    fn build(&self, circuit: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        mosfet::build::<BodyCharge>(circuit, devs, sys)
    }
}

/// What the values that level 1 does not have, or takes in either sign, must be, with their units.
const LIMITS: &[(&str, &str, Must)] = &[
    ("lambda", "1/V", Must::NotNegative),
    ("gamma", "V^0.5", Must::NotNegative),
    ("delta", "", Must::NotNegative),
    ("uexp", "", Must::NotNegative),
    ("ucrit", "V/cm", Must::Positive),
    ("vmax", "m/s", Must::NotNegative),
    ("xj", "m", Must::NotNegative),
    ("neff", "", Must::Positive),
    ("nfs", "per cm^2", Must::NotNegative),
];

parameters! {
    /// One transistor at its size and temperature, with all its copies. Voltages are those of an NMOS.
    Params {
        around: Around<L>,
        beta: L,
        gamma: L,
        sqrt_phi: L,
        vbi: L,
        /// The effect of a narrow channel.
        narrow: L,
        /// The width of the depletion layer of a junction at 1 V in halves of the junction's depth, and half that depth in lengths of
        /// the channel. Both are 0 if short channels are as long ones.
        layer: L,
        depth: L,
        /// kT/q if the channel conducts below the threshold, else 0; and the part of the surface states in its slope.
        weak: L,
        states: L,
        /// The gate voltage above the threshold from which it slows the carriers down, and by which power of it.
        critical: L,
        power: L,
        /// The voltage along the channel at which its carriers are fast, if the gate does not slow them down; 0 if they never are.
        fast: L,
        /// The part of its length by which the channel becomes shorter with the drain's voltage, by `lambda`, and
        /// for a depletion layer at its end with 1 V across it. One of the two is 0.
        lambda: L,
        reach: L,
        /// The least length of the channel, as a part of it.
        least: L,
    }
}

struct BodyCharge;

/// The threshold and all that follows from it but the current.
struct Bias<L, const V: usize> {
    on: Gate<L, V>,
    /// The gate voltage that makes the channel, not below the threshold in weak inversion, above that which it needs without
    /// a charge below the channel.
    over: Dual<L, V>,
    /// The root of what bends the bands, at the source and at the drain.
    source: Dual<L, V>,
    drain: Dual<L, V>,
    gamma: Dual<L, V>,
    /// Mobility, as a part of that without a field.
    mobility: Dual<L, V>,
    /// The slope factor of the weak inversion.
    slope: Dual<L, V>,
}

/// The root of what bends the bands where the body is at `v` against the channel. It goes to 0 slowly for a body that is
/// forward biased.
#[inline(always)]
fn root<L: Lane, const V: usize>(p: &Params<L>, v: Dual<L, V>) -> Dual<L, V> {
    let (zero, one) = (Dual::<L, V>::constant(L::splat(0.0)), Dual::<L, V>::constant(L::splat(1.0)));
    let phi = p.around.phi;
    let reverse = v.v.is_le(L::splat(0.0));
    let straight = (Dual::constant(phi) - Dual::select(reverse, v, zero)).sqrt();
    let forward = Dual::constant(p.sqrt_phi) / (one + Dual::select(reverse, zero, v) / (phi * 2.0));
    Dual::select(reverse, straight, forward)
}

/// By how much `r = root(p, v)` falls with `v`.
#[inline(always)]
fn falls<L: Lane, const V: usize>(p: &Params<L>, v: Dual<L, V>, r: Dual<L, V>) -> Dual<L, V> {
    let forward = r.sq() / (p.around.phi * p.sqrt_phi);
    Dual::select(v.v.is_le(L::splat(0.0)), r.recip(), forward) * L::splat(0.5)
}

#[inline(always)]
fn bias<L: Lane, const V: usize>(p: &Params<L>, [vgs, vds, vbs]: [Dual<L, V>; 3]) -> Bias<L, V> {
    let k = L::splat;
    let constant = Dual::<L, V>::constant;
    let (zero, one) = (constant(k(0.0)), constant(k(1.0)));
    let vbd = vbs - vds;
    let (source, drain) = (root(p, vbs), root(p, vbd));
    // The junctions carry a part of the charge below a short channel.
    let (at_source, at_drain) = ((source * p.layer + k(1.0)).sqrt(), (drain * p.layer + k(1.0)).sqrt());
    let gamma = (one - (at_source + at_drain - k(2.0)) * p.depth) * p.gamma;
    let narrow = p.narrow;
    let bent = constant(p.around.phi) - vbs;
    let without = bent * narrow + p.vbi;
    let vth = without + gamma * source;
    // With the slope of `gamma * source`.
    let falling = falls(p, vbs, source);
    let less = (falling / at_source + falls(p, vbd, drain) / at_drain) * (p.gamma * p.depth * p.layer * k(0.5));
    let slope = (gamma * falling - less * source + (p.states + narrow + k(1.0))).max(constant(k(LEAST_SLOPE)));
    let von = vth + slope * p.weak;
    let vgst = vgs - von;
    let below = p.weak.is_gt(k(0.0)).and(vgst.v.is_lt(k(0.0)));
    let over = Dual::select(below, von, vgs) - without;
    let slowed = p.power.is_gt(k(0.0)).and(vgst.v.is_gt(p.critical));
    let mobility = L::cond(slowed, || (constant(p.critical) / Dual::select(slowed, vgst, one)).powf(p.power), || one);
    // Saturation: where the channel ends, or where the carriers are fast.
    let steeper = narrow + k(1.0);
    let (drive, part) = (over / steeper, gamma / steeper);
    let (charged, bending) = (part.v.is_gt(k(0.0)), drive + bent);
    let holds = charged.and(bending.v.is_gt(k(0.0)));
    let (part_or, bending) = (Dual::select(charged, part, one), Dual::select(holds, bending, one));
    let there = bending * k(2.0) / (part_or + (part_or.sq() + bending * k(4.0)).sqrt());
    let end = Dual::select(charged, Dual::select(holds, drive - part * there, zero), drive).max(zero);
    let limited = p.fast.is_gt(k(0.0));
    let vdsat = L::cond(limited, || fast_carriers(end, drive, part, bent, source, constant(p.fast) / mobility), || end);
    Bias { on: Gate { von, vgst, vdsat }, over, source, drain, gamma, mobility, slope }
}

/// The voltage along the channel at which its carriers reach their highest speed, by G. Baum: where the current of the channel is
/// that of its charge at that speed. `end` is where the charge ends, `drive` the gate voltage without a charge
/// below the channel, `part` that charge at 1 V, `bent` what bends the bands at the source, `source` its root there, and `fast`
/// how much voltage makes the carriers fast. All voltages are those of a wide channel.
///
/// Written by the root of what bends the bands at the end of the channel this is an equation of the fourth degree, and SPICE takes its
/// lowest positive solution by Ferrari's formulas. By the voltage itself it is one concave function that rises up to `end`, so
/// Newton's method has one solution to find and comes to it from below. A last step with slopes gives those of the solution.
#[inline(always)]
fn fast_carriers<L: Lane, const V: usize>(
    end: Dual<L, V>,
    drive: Dual<L, V>,
    part: Dual<L, V>,
    bent: Dual<L, V>,
    source: Dual<L, V>,
    fast: Dual<L, V>,
) -> Dual<L, V> {
    let k = L::splat;
    let (least, two_thirds) = (k(LEAST_BENDING), 2.0 / 3.0);
    let cube = source.v * source.v * source.v;
    // The root at `v`, the charge there, and the current of the channel up to there.
    let at = |v: L| {
        let r = (v + bent.v).max(least).sqrt();
        (r, drive.v - v - part.v * r, (drive.v - v * 0.5) * v - part.v * two_thirds * (r * r * r - cube))
    };
    // The function begins at 0 V, or above it for a body that is forward biased by more than `phi`. With such a body the current
    // may be too large there already, and the channel ends there.
    let lowest = (-bent).max(Dual::constant(k(0.0)));
    let low = lowest.v;
    let (_, charge, current) = at(low);
    let room = end.v - low;
    let found = room.is_gt(k(0.0)).and((fast.v * charge).is_gt(current));
    let room = L::select(found, room, k(1.0));
    // The solution for a charge that falls to nothing in a straight line.
    let missing = fast.v - current / L::select(found, charge, k(1.0));
    let both = room + fast.v;
    let mut v = low + room * missing * 2.0 / (both + (both * both - room * missing * 2.0).max(k(0.0)).sqrt());
    for _ in 0..STEPS {
        let (r, charge, current) = at(v);
        let steep = charge + fast.v * (part.v * 0.5 / r + k(1.0));
        // Not beyond the beginning.
        v = (v - (current - fast.v * charge) / steep).max(low + (v - low) * 0.125);
    }
    let r = bent + v;
    let r = Dual::select(r.v.is_gt(least), r, Dual::constant(least)).sqrt();
    let charge = drive - v - part * r;
    let current = (drive - v * 0.5) * v - part * (r.sq() * r - source.sq() * source) * k(two_thirds);
    let steep = charge.v + fast.v * (part.v * 0.5 / r.v + k(1.0));
    let solution = Dual::constant(v) - (current - fast * charge) * steep.recip();
    let on = Dual::select(found, solution.max(lowest), lowest);
    Dual::select(end.v.is_gt(k(0.0)), on, Dual::constant(k(0.0)))
}

/// The length of the channel with this voltage across it, as a part of that without.
#[inline(always)]
fn length<L: Lane, const V: usize>(p: &Params<L>, vds: Dual<L, V>, b: &Bias<L, V>) -> Dual<L, V> {
    let k = L::splat;
    let one = Dual::<L, V>::constant(k(1.0));
    let beyond = vds - b.on.vdsat;
    let by_layer = || {
        let layer = L::cond(
            p.fast.is_gt(k(0.0)),
            // It begins where the carriers are fast, with the field that is there.
            || {
                let field = Dual::constant(p.fast * p.reach * 0.5) / b.mobility;
                let beyond = beyond.max(Dual::constant(k(0.0)));
                beyond / ((field.sq() + beyond).sqrt() + field)
            },
            // A layer that begins below saturation, slowly.
            || {
                let quarter = beyond * k(0.25);
                (quarter + (quarter.sq() + k(1.0)).sqrt()).sqrt()
            },
        );
        layer * p.reach
    };
    let shorter = L::cond(p.reach.is_gt(k(0.0)), by_layer, || vds * p.lambda);
    let left = one - shorter;
    // The layers of drain and source would meet. Something is left before that.
    let met = Dual::constant(p.least * p.least) / Dual::select(left.v.is_lt(p.least), -left + p.least * 2.0, one);
    Dual::select(left.v.is_lt(p.least), met, left)
}

impl Level for BodyCharge {
    const NUMBER: u8 = 2;
    const NAMES: Names = Names {
        kinds: mosfet::KINDS,
        what: "MOSFET level 2",
        known: &[
            "level", "vto", "kp", "gamma", "phi", "lambda", "rd", "rs", "rsh", "cbd", "cbs", "is", "js", "pb", "cgso", "cgdo",
            "cgbo", "cj", "cjsw", "mj", "mjsw", "fc", "tox", "ld", "u0", "nsub", "nss", "tpg", "tnom", "kf", "af", "nlev",
            "gdsnoi", "l", "w", "delta", "uexp", "ucrit", "vmax", "xj", "neff", "nfs",
            "rg", "rb", "rds", "n", "tt", "jssw", "pbsw", "lmin", "lmax", "wmin", "wmax",
        ],
        aliases: parts::ALIASES,
        unsupported: parts::OF_HSPICE,
        // Of level 3, and `utra`, which SPICE's manual has and its models do not. `idle_parameters` tells that they are
        // not used.
        ignored: &["alpha", "delvt0", "delvto", "eta", "kappa", "theta", "wd", "xd", "xl", "xw", "utra"],
    };
    const COST: f64 = 150.0;
    type Params<L: Lane> = Params<L>;

    fn check(d: &Device, card: &Card, _: f64) -> Result<Vec<String>, BuildError> {
        parts::check_values(card, LIMITS).map_err(|m| crate::error(d, format!("model '{}': {m}", card.name)))?;
        parts::check_card(d, card, INTRINSIC)?;
        Ok(Vec::new())
    }

    fn parameters(site: &Site, warnings: &mut Vec<String>) -> Result<Params<f64>, BuildError> {
        let (card, w, m) = (site.card, site.size.w, site.m);
        let oxide = parts::oxide(card.or("tox", TOX));
        let p = parts::prepare(card, site.sign, site.t, oxide, INTRINSIC).map_err(|e| site.fault(e))?;
        let l = site.edge("length", "l - 2 ld", site.size.l - 2.0 * card.or("ld", 0.0))?;
        let silicon = SILICON * EPS0;
        // How wide a depletion layer is at 1 V. Without a doping nothing is known of it.
        let layer = card.get("nsub").map_or(0.0, |n| (2.0 * silicon / (Q * n * 1e6)).sqrt());
        let (xj, nfs, vmax, lambda) = (card.or("xj", 0.0), card.or("nfs", 0.0), card.or("vmax", 0.0), card.or("lambda", 0.0));
        let short = |v: f64| if xj > 0.0 && layer > 0.0 { v } else { 0.0 };
        let (pb, _) = at_temperature(site.t.now, site.t.nominal, silicon_gap, card.or("pb", 0.8), 0.0, 0.0);
        let least = if layer > 0.0 { layer * sumac_num::math::max(pb, 0.0).sqrt() } else { LEAST_LENGTH };
        // `neff` counts with fast carriers only.
        let reach = if vmax > 0.0 { layer / card.or("neff", 1.0).sqrt() } else { layer };
        Ok(Params {
            around: site.around([l, w], [l, w], &p, MJSW, warnings)?,
            beta: p.kp * m * w / l,
            gamma: p.gamma,
            sqrt_phi: p.phi.sqrt(),
            vbi: p.vbi,
            narrow: card.or("delta", 0.0) * 0.25 * std::f64::consts::PI * silicon / (oxide * w),
            layer: short(2.0 * layer / xj),
            depth: short(0.5 * xj / l),
            weak: if nfs > 0.0 { thermal_voltage(site.t.now) } else { 0.0 },
            // `nfs` is given per cm^2, `ucrit` per cm.
            states: Q * nfs * 1e4 / oxide,
            critical: card.or("ucrit", UCRIT) * 100.0 * silicon / oxide,
            power: card.or("uexp", 0.0),
            // The mobility, in cm^2/Vs, is that of the card at every temperature, as in ngspice.
            fast: vmax * l / (card.or("u0", 600.0) * 1e-4),
            lambda,
            reach: if lambda > 0.0 { 0.0 } else { reach / l },
            least: least / l,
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
        let zero = Dual::<L, V>::constant(k(0.0));
        let b = bias(p, v);
        let [_, vds, vbs] = v;
        // From saturation on the channel ends at `vdsat`. That is so at 0 V too if it is off: it has no conductance there.
        let saturated = vds.v.is_ge(b.on.vdsat.v);
        let along = Dual::select(saturated, b.on.vdsat, vds);
        let last = L::cond(saturated, || root(p, vbs - along), || b.drain);
        // The difference of two third powers, which would lose its digits where the channel is a closed switch.
        let rise = Dual::select(vbs.v.is_le(k(0.0)), along / (last + b.source), last - b.source);
        let charge = b.gamma * rise * (last.sq() + last * b.source + b.source.sq()) * k(2.0 / 3.0);
        let ids = (b.over - along * ((p.narrow + k(1.0)) * 0.5)) * along - charge;
        let ids = ids * b.mobility * p.beta / length(p, vds, &b);
        // Below `von` it falls by the exponential.
        let below = p.weak.is_gt(k(0.0)).and(b.on.vgst.v.is_lt(k(0.0)));
        let falls = || {
            let weak = Dual::select(below, b.slope * p.weak, Dual::constant(k(1.0)));
            ids * (Dual::select(below, b.on.vgst, zero) / weak).exp()
        };
        (L::cond(below, falls, || ids), b.on)
    }

    /// The exponential of the weak inversion, at its steepest.
    fn bend(p: &Params<f64>) -> f64 {
        if p.weak > 0.0 {
            p.weak * (1.0 + p.states + p.narrow)
        } else {
            f64::INFINITY
        }
    }
}
