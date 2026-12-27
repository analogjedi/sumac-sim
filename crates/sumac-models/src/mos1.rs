/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! MOSFET level 1 of SPICE: the square law of Shichman and Hodges, in the transistor of `mosfet.rs`.
//!
//! Names, defaults and equations are those of ngspice 47 (`src/spicelib/devices/mos1`: copyright 1990
//! Regents of the University of California, author 1985 Thomas L. Quarles, modified 2000
//! AlansFixes), restated with exact slopes.

use crate::card::{Card, Names};
use crate::compact::parameters;
use crate::mos_parts as parts;
use crate::mosfet::{self, Around, Gate, Level, Site};
use sumac_circuit::{Circuit, Device, DeviceId};
use sumac_device::{BuildError, DeviceBuilder, System};
use sumac_num::{Dual, Lane};

/// Builder for MOSFETs whose card says `level = 1` or no level.
pub struct Mos1;

impl DeviceBuilder for Mos1 {
    fn claims(&self, circuit: &Circuit, dev: DeviceId) -> bool {
        // A card with a version and no level lacks its level: this model has no versions.
        mosfet::claims(circuit, dev, |card| match card.get("level") {
            Some(level) => level == 1.0,
            None => card.get("version").is_none(),
        })
    }

    fn mosfet_models(&self) -> Option<&'static str> {
        Some("level 1, the default (SPICE level 1)")
    }

    fn build(&self, circuit: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        mosfet::build::<SquareLaw>(circuit, devs, sys)
    }
}

parameters! {
    /// One transistor at its size and temperature, with all its copies. Voltages are those of an NMOS.
    Params {
        around: Around<L>,
        beta: L,
        lambda: L,
        gamma: L,
        sqrt_phi: L,
        vbi: L,
    }
}

struct SquareLaw;

impl Level for SquareLaw {
    const NUMBER: u8 = 1;
    const NAMES: Names = Names {
        kinds: mosfet::KINDS,
        what: "MOSFET level 1",
        known: parts::LEVEL1,
        aliases: parts::ALIASES,
        unsupported: parts::OF_HSPICE,
        // Of levels 2 and 3, and `utra`, which SPICE's manual has and its models do not. `idle_parameters` tells that
        // they are not used.
        ignored: &[
            "alpha", "delta", "delvt0", "delvto", "eta", "kappa", "neff", "nfs", "theta", "ucrit", "uexp", "vmax", "wd",
            "xd", "xj", "xl", "xw", "utra",
        ],
    };
    const COST: f64 = 60.0;
    type Params<L: Lane> = Params<L>;

    fn check(d: &Device, card: &Card, _: f64) -> Result<Vec<String>, BuildError> {
        parts::check_card(d, card, parts::INTRINSIC)?;
        let idle = card.get("nsub").is_some() && card.get("tox").is_none();
        let note = || format!("model '{}': nsub without tox computes neither gamma nor phi nor vto, as in ngspice", card.name);
        Ok(idle.then(note).into_iter().collect())
    }

    fn parameters(site: &Site, warnings: &mut Vec<String>) -> Result<Params<f64>, BuildError> {
        let (card, w, m) = (site.card, site.size.w, site.m);
        let oxide = card.get("tox").map_or(0.0, parts::oxide);
        let p = parts::prepare(card, site.sign, site.t, oxide, parts::INTRINSIC).map_err(|e| site.fault(e))?;
        let l = site.edge("length", "l - 2 ld", site.size.l - 2.0 * card.or("ld", 0.0))?;
        Ok(Params {
            around: site.around([l, w], [l, w], &p, 0.5, warnings)?,
            beta: p.kp * m * w / l,
            lambda: card.or("lambda", 0.0),
            gamma: p.gamma,
            sqrt_phi: p.phi.sqrt(),
            vbi: p.vbi,
        })
    }

    #[inline(always)]
    fn around<L: Lane>(p: &Params<L>) -> &Around<L> {
        &p.around
    }

    #[inline(always)]
    fn gate<L: Lane, const V: usize>(p: &Params<L>, [vgs, _, vbs]: [Dual<L, V>; 3]) -> Gate<L, V> {
        let von = threshold(p, vbs);
        let vgst = vgs - von;
        Gate { von, vgst, vdsat: vgst }
    }

    #[inline(always)]
    fn channel<L: Lane, const V: usize>(p: &Params<L>, v: [Dual<L, V>; 3]) -> (Dual<L, V>, Gate<L, V>) {
        let (on, vds) = (Self::gate(p, v), v[parts::VDS]);
        let vgst = on.vgst;
        let square = Dual::select(vgst.v.is_le(vds.v), vgst.sq() * L::splat(0.5), vds * (vgst - vds * L::splat(0.5)));
        let ids = (vds * p.lambda + L::splat(1.0)) * square * p.beta;
        // Exactly nothing below the threshold.
        (Dual::select(vgst.v.is_gt(L::splat(0.0)), ids, Dual::constant(L::splat(0.0))), on)
    }
}

/// The gate voltage at which the channel turns on, with the body at `vbs`.
#[inline(always)]
fn threshold<L: Lane, const V: usize>(p: &Params<L>, vbs: Dual<L, V>) -> Dual<L, V> {
    let zero = L::splat(0.0);
    let reverse = vbs.v.is_le(zero);
    let nothing = Dual::constant(zero);
    // The root, and its tangent for a body that is forward biased, down to 0.
    let root = (Dual::constant(p.around.phi) - Dual::select(reverse, vbs, nothing)).sqrt();
    let tangent = Dual::constant(p.sqrt_phi) - vbs / (p.sqrt_phi * 2.0);
    let tangent = Dual::select(tangent.v.is_gt(zero), tangent, nothing);
    Dual::select(reverse, root, tangent) * p.gamma + p.vbi
}
