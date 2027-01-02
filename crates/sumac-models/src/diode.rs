/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Junction diode, SPICE levels 1 and 3.
//!
//! Level 3 differs only in geometry: it accepts a width and a length, knows the
//! capacitance of metal and polysilicon lying over the diode, and scales the
//! breakdown current with the area.

use crate::card::constants::{CELSIUS, EPS_OXIDE, K, REFERENCE};
use crate::card::{multiplier, positive, temperature, Card, Cards, Names};
use crate::compact::{parameters, Batch, BranchNoise, Flow, Instance, Model, SeriesResistor, Shape};
use crate::junction::{self, at_temperature, critical_voltage, hold, silicon_gap, thermal_voltage, Depletion};
use crate::{error, only};
use sumac_circuit::{Circuit, Device, DeviceId, Kind, ModelKind};
use sumac_device::{BuildError, DeviceBuilder, System, UnknownKind};
use sumac_num::{real, Dual, Lane, LaneWith, MaskOps};

pub(crate) const NAMES: Names = Names {
    kinds: &[ModelKind::D],
    what: "diode",
    known: &[
        "level", "tnom", "area", "pj", "is", "jsw", "n", "ns", "tlev", "tlevc", "eg", "gap1", "gap2", "xti", "rs",
        "rsw", "trs", "trs2", "tt", "ttt1", "ttt2", "cjo", "vj", "m", "tm1", "tm2", "cta", "tpb", "fc", "cjp", "php",
        "mjsw", "ctp", "tphp", "fcs", "ikf", "ikr", "ikp", "isr", "nr", "jtun", "jtunsw", "ntun", "xtitun", "keg",
        "bv", "ibv", "nbv", "tcv", "kf", "af", "lm", "wm", "xm", "xom", "lp", "wp", "xp", "xoi", "xw", "fv_max",
        "bv_max", "id_max", "te_max", "pd_max",
    ],
    aliases: &[
        ("tref", "tnom"),
        ("js", "is"),
        ("isw", "jsw"),
        ("trs1", "trs"),
        ("cj0", "cjo"),
        ("cj", "cjo"),
        ("pb", "vj"),
        ("mj", "m"),
        ("tvj", "tpb"),
        ("ctc", "cta"),
        ("cjsw", "cjp"),
        ("vjsw", "php"),
        ("ik", "ikf"),
        ("vb", "bv"),
        ("vrb", "bv"),
        ("var", "bv"),
        ("ib", "ibv"),
        ("nz", "nbv"),
        ("tbv1", "tcv"),
    ],
    unsupported: &[
        ("vp", "soft reverse recovery"),
        ("rth0", "self-heating"),
        ("cth0", "self-heating"),
    ],
    ignored: &["scalm"],
};

/// Builder for all diodes.
pub struct Diode;

impl DeviceBuilder for Diode {
    fn claims(&self, circuit: &Circuit, dev: DeviceId) -> bool {
        circuit.devices[dev as usize].kind == Kind::Diode
    }

    fn build(&self, circuit: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        let mut cards = Cards::new(circuit, &NAMES);
        let (mut without, mut with_resistance) = (Vec::new(), Vec::new());
        let (mut with_sidewall, mut with_both) = (Vec::new(), Vec::new());
        for &device in devs {
            let d = &circuit.devices[device as usize];
            only(d, &["area", "pj", "perim", "w", "l", "lm", "wm", "lp", "wp", "m", "temp", "dtemp", "off", "ic"])?;
            let &[anode, cathode] = &d.nodes[..] else {
                return Err(error(d, format!("needs 2 nodes, has {}", d.nodes.len())));
            };
            if d.params.get("ic").is_some() {
                return Err(error(d, "an initial voltage is not supported here; set it on the nodes with .ic"));
            }
            let m = multiplier(d)?;
            if m == 0.0 {
                continue;
            }
            let Some(params) = parameters(circuit, d, cards.of(d)?, m, &mut sys.warnings)? else {
                continue;
            };
            match (params.conductance > 0.0, params.conductance_side > 0.0) {
                (false, false) => without.push(Instance { device, unknowns: vec![anode, cathode], params }),
                (true, false) => {
                    let inside = sys.add_unknown(format!("{}#internal", d.name), UnknownKind::Voltage);
                    with_resistance.push(Instance { device, unknowns: vec![anode, cathode, inside], params });
                }
                (false, true) => {
                    let side = sys.add_unknown(format!("{}#sidewall", d.name), UnknownKind::Voltage);
                    with_sidewall.push(Instance { device, unknowns: vec![anode, cathode, side], params });
                }
                (true, true) => {
                    let inside = sys.add_unknown(format!("{}#internal", d.name), UnknownKind::Voltage);
                    let side = sys.add_unknown(format!("{}#sidewall", d.name), UnknownKind::Voltage);
                    with_both.push(Instance { device, unknowns: vec![anode, cathode, inside, side], params });
                }
            }
        }
        // The junction lies between the inner anode and the cathode.
        let shape = |inner: u8| Shape {
            n_local: 2,
            n_private: 0,
            inputs: vec![(inner, 1)],
            branches: vec![((inner, 1), vec![0])],
            resistors: vec![],
            capacitors: vec![],
            polarity: 1.0,
        };
        if !without.is_empty() {
            sys.batches.push(Box::new(Batch::new(Junction, shape(0), &without)));
        }
        if !with_resistance.is_empty() {
            let shape = Shape {
                n_local: 3,
                n_private: 1,
                resistors: vec![SeriesResistor { which: 0, ends: (0, 2), label: "rs" }],
                ..shape(2)
            };
            sys.batches.push(Box::new(Batch::new(Junction, shape, &with_resistance)));
        }
        // With `rsw`, the sidewall has an inner anode of its own.
        let split_shape = |inner: u8, side: u8, n_local: usize, resistors: Vec<SeriesResistor>| Shape {
            n_local,
            n_private: n_local - 2,
            inputs: vec![(inner, 1), (side, 1)],
            branches: vec![((inner, 1), vec![0]), ((side, 1), vec![1])],
            resistors,
            capacitors: vec![],
            polarity: 1.0,
        };
        if !with_sidewall.is_empty() {
            let resistors = vec![SeriesResistor { which: 1, ends: (0, 2), label: "rsw" }];
            sys.batches.push(Box::new(Batch::new(SplitJunction, split_shape(0, 2, 3, resistors), &with_sidewall)));
        }
        if !with_both.is_empty() {
            let resistors = vec![
                SeriesResistor { which: 0, ends: (0, 2), label: "rs" },
                SeriesResistor { which: 1, ends: (0, 3), label: "rsw" },
            ];
            sys.batches.push(Box::new(Batch::new(SplitJunction, split_shape(2, 3, 4, resistors), &with_both)));
        }
        Ok(())
    }
}

parameters! {
    /// One diode at its temperature, area and multiplier included.
    Params {
        /// Emission coefficient times kT/q, of the bottom and of the sidewall.
        vte: L,
        vte_side: L,
        /// Saturation currents of bottom and sidewall.
        is: L,
        is_side: L,
        /// Reverse voltage at which breakdown begins, infinite for never, and
        /// the voltage that multiplies the current by e beyond it.
        breakdown: L,
        vt_breakdown: L,
        /// Recombination inside the depletion layer.
        recombination: L,
        vt_recombination: L,
        /// Tunnelling through bottom and sidewall.
        tunnel: L,
        tunnel_side: L,
        vt_tunnel: L,
        /// Currents above which high injection flattens the characteristic,
        /// infinite for never: bottom forward, bottom reverse, sidewall.
        knee: L,
        knee_reverse: L,
        knee_side: L,
        transit_time: L,
        bottom: Depletion<L>,
        side: Depletion<L>,
        /// Capacitance of the layers on top.
        cover: L,
        /// Zero when `area = 0` behind `rs > 0` leaves the bottom open, 1 otherwise.
        bottom_gmin: L,
        /// Of the series resistance and of the sidewall's own, zero if there is none.
        conductance: L,
        conductance_side: L,
        start: L,
        start_side: L,
        critical: L,
        critical_side: L,
        four_kt: L,
        /// Flicker noise is `flicker |i|^flicker_exponent / f`.
        flicker: L,
        flicker_exponent: L,
    }
}

/// `None` for a diode of no size, and for one whose junction nothing reaches.
fn parameters(
    c: &Circuit,
    d: &Device,
    card: &Card,
    m: f64,
    warnings: &mut Vec<String>,
) -> Result<Option<Params<f64>>, BuildError> {
    let level3 = match card.or("level", 1.0) {
        1.0 => false,
        3.0 => true,
        level => return Err(error(d, format!("diode model '{}' has level {level}; 1 and 3 are supported", card.name))),
    };
    let own = |name: &str| d.params.get(name);
    let positive = |name: &str, default: f64| positive(d, card, name, default);

    let mut area = own("area").or(card.get("area")).unwrap_or(1.0);
    let mut perimeter = own("pj").or(own("perim")).or(card.get("pj")).unwrap_or(0.0);
    let mut cover = 0.0;
    if level3 {
        match (own("w"), own("l")) {
            (Some(w), Some(l)) => {
                let (w, l) = (w + card.or("xw", 0.0), l + card.or("xw", 0.0));
                (area, perimeter) = (w * l, 2.0 * (w + l));
            }
            (None, None) => {}
            _ => return Err(error(d, "needs both w and l, or neither")),
        }
        for (length, width, shrink, thickness) in [("lm", "wm", "xm", "xom"), ("lp", "wp", "xp", "xoi")] {
            let size = |name| own(name).unwrap_or(card.or(name, 0.0)) + card.or(shrink, 0.0);
            let angstroms = positive(thickness, 1e4)?;
            cover += EPS_OXIDE / (angstroms * 1e-10) * size(length) * size(width);
        }
    } else {
        for name in ["w", "l", "lm", "wm", "lp", "wp", "xw", "xm", "xp"] {
            let on_card = if NAMES.known.contains(&name) { card.or(name, 0.0) } else { 0.0 };
            if own(name).is_some() || on_card != 0.0 {
                return Err(error(d, format!("'{name}' needs a level 3 diode model, but '{}' has level 1", card.name)));
            }
        }
    }
    if area.is_nan() || perimeter.is_nan() || area < 0.0 || perimeter < 0.0 {
        return Err(error(d, format!("area {area} and perimeter {perimeter} must not be negative")));
    }
    let (area_m, perimeter_m) = (area * m, perimeter * m);

    let t = temperature(c, d)?;
    let tnom = card.get("tnom").unwrap_or(c.options.tnom) + CELSIUS;
    let (vt, dt) = (thermal_voltage(t), t - tnom);
    let polynomial = |first: &str, second: &str| 1.0 + card.or(first, 0.0) * dt + card.or(second, 0.0) * dt * dt;

    // Saturation currents follow the density of charge carriers: a power of the
    // temperature times an exponential of the band gap.
    let tlev = card.or("tlev", 0.0);
    let gap = |t: f64| card.or("eg", 1.16) - card.or("gap1", 7.02e-4) * t * t / (t + card.or("gap2", 1108.0));
    let exponent = |scale: f64| match tlev {
        2.0 => scale * (gap(tnom) / thermal_voltage(tnom) - gap(t) / vt),
        _ => scale * (t / tnom - 1.0) * card.or("eg", 1.11) / vt,
    };
    if ![0.0, 1.0, 2.0].contains(&tlev) {
        return Err(error(d, format!("diode model '{}' has tlev={tlev}; 0, 1 and 2 are supported", card.name)));
    }
    let growth = |n: f64, xti: f64, scale: f64| real::exp((exponent(scale) + xti * real::ln(t / tnom)) / n);
    let (n, n_side) = (positive("n", 1.0)?, positive("ns", 1.0)?);
    let (n_recombination, n_tunnel) = (positive("nr", 2.0)?, positive("ntun", 30.0)?);
    let xti = card.or("xti", 3.0);
    let is = card.or("is", 1e-14).max(1e-28) * area_m * growth(n, xti, 1.0);
    let is_side = card.or("jsw", 0.0) * perimeter_m * growth(n_side, xti, 1.0);
    let recombination = card.or("isr", 0.0) * area_m * growth(n_recombination, xti, 1.0);
    let tunnel = growth(n_tunnel, card.or("xtitun", 3.0), card.or("keg", 1.0));

    let bottom_m = card.or("m", 0.5) * polynomial("tm1", "tm2");
    let side_m = card.or("mjsw", 0.33);
    let mut layer = |name: &str, c: f64, m: f64, fc: f64, [tpb, tc]: [&str; 2]| {
        let own = card.or(name, 1.0);
        let (potential, c) = match card.or("tlevc", 0.0) {
            0.0 if tlev == 2.0 => at_temperature(t, tnom, gap, own, c, m),
            0.0 => at_temperature(t, tnom, silicon_gap, own, c, m),
            1.0 => {
                let dt = t - REFERENCE;
                (own - card.or(tpb, 0.0) * dt, c * (1.0 + card.or(tc, 0.0) * dt))
            }
            other => return Err(error(d, format!("diode model '{}' has tlevc={other}; use 0 or 1", card.name))),
        };
        let potential = if c == 0.0 { potential } else { hold(potential, [&card.name, name], own, t, warnings) };
        Depletion::new(c, potential, m, fc).map_err(|e| error(d, format!("{e} (model '{}')", card.name)))
    };
    let bottom = layer("vj", card.or("cjo", 0.0) * area_m, bottom_m, card.or("fc", 0.5), ["tpb", "cta"])?;
    let side = layer("php", card.or("cjp", 0.0) * perimeter_m, side_m, card.or("fcs", 0.5), ["tphp", "ctp"])?;

    let vt_breakdown = positive("nbv", n)? * vt;
    let breakdown = match card.get("bv") {
        // Without a junction there is no current to match `ibv` with.
        Some(bv) if area_m != 0.0 || perimeter_m != 0.0 => {
            let shift = card.or("tcv", 0.0) * dt;
            let bv = if tlev == 0.0 { bv - shift } else { bv * (1.0 - shift) };
            let ibv = card.or("ibv", 1e-3) * if level3 { area_m } else { m };
            breakdown_voltage(bv, ibv, is + is_side, vt_breakdown, vt).ok_or_else(|| {
                error(d, format!("bv and ibv of model '{}' do not fit its saturation current", card.name))
            })?
        }
        _ => f64::INFINITY,
    };

    let poly_rs = polynomial("trs", "trs2");
    let rs = card.or("rs", 0.0) * poly_rs;
    let rsw = card.or("rsw", 0.0) * poly_rs;
    let transit_time = card.or("tt", 0.0) * polynomial("ttt1", "ttt2");
    if rs.is_nan() || transit_time.is_nan() || rs < 0.0 || transit_time < 0.0 {
        let message = format!("model '{}' has rs = {rs} ohms and tt = {transit_time} s here", card.name);
        return Err(error(d, message));
    }
    if rsw.is_nan() || rsw < 0.0 {
        return Err(error(d, format!("model '{}' has rsw = {rsw} ohms here", card.name)));
    }
    // Knee currents this small would switch the diode off, so they mean "none".
    let knee = |name: &str, size: f64| card.get(name).filter(|i| *i >= 1e-28).map_or(f64::INFINITY, |i| i * size);
    let vte_side = if card.get("ns").is_some() { n_side * vt } else { n * vt };
    let conductance = if rs > 0.0 { area_m / rs } else { 0.0 };
    let conductance_side = if rsw > 0.0 && perimeter_m > 0.0 { perimeter_m / rsw } else { 0.0 };
    let off = own("off").unwrap_or(0.0) != 0.0;
    let start_at = |crit: f64| if off || crit.is_infinite() { 0.0 } else { crit };
    let (critical, critical_side) = if conductance_side > 0.0 {
        (
            if is > 0.0 { critical_voltage(is, n * vt) } else { f64::INFINITY },
            if is_side > 0.0 { critical_voltage(is_side, vte_side) } else { f64::INFINITY },
        )
    } else {
        (critical_voltage(is + is_side, n * vt), f64::INFINITY)
    };
    let af = card.or("af", 1.0);
    // No area and no perimeter: an open circuit, `gmin` included. That is also
    // what ngspice makes of it if the model has a series resistance.
    if area_m == 0.0 && perimeter_m == 0.0 && cover == 0.0 {
        return Ok(None);
    }
    // ngspice multiplies the conductance of the series resistance by the area
    // alone. Without an area the bottom junction lies behind an open circuit,
    // with its cover and its `gmin`; only a sidewall with `rsw` still conducts.
    let bottom_open = area_m == 0.0 && rs > 0.0;
    if bottom_open && conductance_side == 0.0 {
        warnings.push(format!(
            "{}: the area is 0, and the series resistance of model '{}' is divided by it: nothing of this \
             diode is connected, neither its perimeter nor its cover, as in ngspice",
            d.name, card.name
        ));
        return Ok(None);
    }
    Ok(Some(Params {
        vte: n * vt,
        vte_side,
        is,
        is_side,
        breakdown,
        vt_breakdown,
        recombination,
        vt_recombination: n_recombination * vt,
        tunnel: card.or("jtun", 0.0) * area_m * tunnel,
        tunnel_side: card.or("jtunsw", 0.0) * perimeter_m * tunnel,
        vt_tunnel: n_tunnel * vt,
        knee: knee("ikf", area_m),
        knee_reverse: knee("ikr", area_m),
        knee_side: knee("ikp", perimeter_m),
        transit_time,
        bottom,
        side,
        cover: if bottom_open { 0.0 } else { cover * m },
        bottom_gmin: if bottom_open { 0.0 } else { 1.0 },
        conductance,
        conductance_side,
        start: start_at(critical),
        start_side: start_at(critical_side),
        critical,
        critical_side,
        four_kt: 4.0 * K * t,
        flicker: card.or("kf", 0.0) * real::pow(m, 1.0 - af),
        flicker_exponent: af,
    }))
}

/// The reverse voltage at which breakdown must begin for the current to reach
/// `ibv` at `bv`. `None` if there is no such voltage.
pub(crate) fn breakdown_voltage(bv: f64, ibv: f64, is: f64, vt_breakdown: f64, vt: f64) -> Option<f64> {
    if ibv < is * bv / vt {
        return Some(bv);
    }
    let mut v = bv - vt_breakdown * real::ln(1.0 + ibv / is);
    for _ in 0..1000 {
        let next = bv - vt_breakdown * real::ln(ibv / is + 1.0 - v / vt);
        if (next - v).abs() <= 1e-15 * bv.abs() {
            return Some(next);
        }
        v = next;
    }
    None
}

/// The equations of the diode proper.
struct Junction;

/// Forward, reverse and breakdown regions, relative to the saturation current.
#[inline(always)]
fn characteristic<L: LaneWith<Dual<L, N>>, const N: usize>(p: &Params<L>, v: Dual<L, N>, vte: L) -> Dual<L, N> {
    L::cond(
        v.v.is_lt(-p.breakdown).and(v.v.is_lt(vte * -3.0)),
        || -junction::exp(-(v + p.breakdown) / p.vt_breakdown),
        || junction::ideal(v, vte),
    )
}

/// Far above the knee, a current grows with the square root of what it would
/// be without high injection.
#[inline(always)]
fn high_injection<L: Lane, const N: usize>(i: Dual<L, N>, knee: L) -> Dual<L, N> {
    let flattened = || i / ((i / knee).sqrt() + L::splat(1.0));
    L::cond(i.v.is_gt(L::splat(1e-18)).and(knee.is_lt(L::splat(f64::INFINITY))), flattened, || i)
}

#[inline(always)]
fn limit_junction<L: Lane>(p: &Params<L>, v: L, old: L, vte: L, critical: L) -> L {
    // In breakdown the exponential runs the other way.
    let near = (p.vt_breakdown * 10.0 - p.breakdown).min(L::splat(0.0));
    L::cond(
        v.is_lt(near),
        || {
            let beyond = -(v + p.breakdown);
            let limited = junction::limit(beyond, -(old + p.breakdown), p.vt_breakdown, critical);
            L::select(limited.is_lt(beyond), -(limited + p.breakdown), v)
        },
        || junction::limit(v, old, vte, critical),
    )
}

impl Model<1, 1, 1> for Junction {
    type Params<L: Lane> = Params<L>;
    const LIMITED: usize = 1;
    const COST: f64 = 30.0;
    const INTERNALS: &'static [&'static str] = &["vd", "id", "gd", "cd", "charge"];

    fn bend(&self, p: &Params<f64>) -> f64 {
        junction::shortest([
            (true, p.vte),
            (p.is_side > 0.0, p.vte_side),
            (p.breakdown.is_finite(), p.vt_breakdown),
            (p.recombination > 0.0, p.vt_recombination),
            (p.tunnel > 0.0 || p.tunnel_side > 0.0, p.vt_tunnel),
            (true, p.bottom.bend()),
            (true, p.side.bend()),
        ])
    }

    #[inline(always)]
    fn flows<L: LaneWith<Dual<L, 1>>>(
        &self,
        p: &Params<L>,
        [v]: [Dual<L, 1>; 1],
        gmin: f64,
        charges: bool,
    ) -> [Flow<L, 1>; 1] {
        let zero = L::splat(0.0);
        let one = L::splat(1.0);
        let present = |x: L| x.is_gt(zero);
        let nothing = || Dual::constant(zero);

        let ideal = characteristic(p, v, p.vte);
        let mut bottom = ideal * p.is;
        let same = p.vte_side.is_le(p.vte).and(p.vte_side.is_ge(p.vte));
        let mut side = L::cond(
            present(p.is_side),
            || L::cond(same, || ideal, || characteristic(p, v, p.vte_side)) * p.is_side,
            nothing,
        );
        let edge = p.vte * -3.0;
        bottom += L::cond(
            present(p.recombination),
            || {
                // Constant in reverse, where the ideal current has settled too.
                let v = v.max(Dual::constant(edge));
                let width = ((one - v / p.bottom.potential).sq() + L::splat(0.005)).powf(p.bottom.m * 0.5);
                (junction::exp(v / p.vt_recombination) - one) * width * p.recombination
            },
            nothing,
        );
        let tunnel = L::cond(present(p.tunnel + p.tunnel_side), || one - junction::exp(-v / p.vt_tunnel), nothing);
        bottom += tunnel * p.tunnel;
        side += tunnel * p.tunnel_side;

        let bottom =
            L::cond(v.v.is_ge(edge), || high_injection(bottom, p.knee), || -high_injection(-bottom, p.knee_reverse));
        let i = bottom + high_injection(side, p.knee_side) + v * L::splat(gmin);
        let q =
            if charges { i * p.transit_time + p.bottom.charge(v) + p.side.charge(v) + v * p.cover } else { nothing() };
        [Flow { i, q }]
    }

    fn start<L: Lane>(&self, p: &Params<L>) -> [L; 1] {
        [p.start]
    }

    #[inline(always)]
    fn limit<L: Lane>(&self, p: &Params<L>, [v]: [L; 1], [old]: [L; 1]) -> [L; 1] {
        [limit_junction(p, v, old, p.vte, p.critical)]
    }

    #[inline(always)]
    fn conductances<L: Lane>(&self, p: &Params<L>) -> [L; 1] {
        [p.conductance]
    }

    fn four_kt<L: Lane>(&self, p: &Params<L>) -> L {
        p.four_kt
    }

    fn noise<L: LaneWith<Dual<L, 1>>>(&self, p: &Params<L>, v: &[L; 1], [junction]: &[Flow<L, 1>; 1]) -> Vec<BranchNoise<L>> {
        let flicker = p.flicker * junction.i.v.abs().powf(p.flicker_exponent);
        vec![BranchNoise { flicker, ..junction::noise(0, junction, v, 0, p.four_kt, "id") }]
    }

    fn internals<L: LaneWith<Dual<L, 1>>>(&self, _: &Params<L>, v: &[L; 1], _: &[L; 1], [junction]: &[Flow<L, 1>; 1]) -> Vec<L> {
        vec![v[0], junction.i.v, junction.i.d[0], junction.q.d[0], junction.q.v]
    }
}

/// A diode whose sidewall has its own series resistance `rsw`: bottom and
/// sidewall sit at separate inner anode nodes.
struct SplitJunction;

impl Model<2, 2, 2> for SplitJunction {
    type Params<L: Lane> = Params<L>;
    const LIMITED: usize = 2;
    const COST: f64 = 45.0;
    const INTERNALS: &'static [&'static str] = &["vd", "id", "gd", "cd", "charge"];

    fn bend(&self, p: &Params<f64>) -> f64 {
        junction::shortest([
            (p.is > 0.0, p.vte),
            (p.is_side > 0.0, p.vte_side),
            (p.breakdown.is_finite(), p.vt_breakdown),
            (p.recombination > 0.0, p.vt_recombination),
            (p.tunnel > 0.0 || p.tunnel_side > 0.0, p.vt_tunnel),
            (true, p.bottom.bend()),
            (true, p.side.bend()),
        ])
    }

    #[inline(always)]
    fn flows<L: LaneWith<Dual<L, 2>>>(
        &self,
        p: &Params<L>,
        [v_bot, v_side]: [Dual<L, 2>; 2],
        gmin: f64,
        charges: bool,
    ) -> [Flow<L, 2>; 2] {
        let zero = L::splat(0.0);
        let one = L::splat(1.0);
        let present = |x: L| x.is_gt(zero);
        let nothing = || Dual::constant(zero);

        let mut bottom = L::cond(present(p.is), || characteristic(p, v_bot, p.vte) * p.is, nothing);
        let edge = p.vte * -3.0;
        bottom += L::cond(
            present(p.recombination),
            || {
                let v = v_bot.max(Dual::constant(edge));
                let width = ((one - v / p.bottom.potential).sq() + L::splat(0.005)).powf(p.bottom.m * 0.5);
                (junction::exp(v / p.vt_recombination) - one) * width * p.recombination
            },
            nothing,
        );
        bottom += L::cond(
            present(p.tunnel),
            || (one - junction::exp(-v_bot / p.vt_tunnel)) * p.tunnel,
            nothing,
        );
        let bottom =
            L::cond(v_bot.v.is_ge(edge), || high_injection(bottom, p.knee), || -high_injection(-bottom, p.knee_reverse));
        let i_bot = bottom + v_bot * (p.bottom_gmin * gmin);
        let q_bot = if charges {
            i_bot * p.transit_time + p.bottom.charge(v_bot) + v_bot * p.cover
        } else {
            nothing()
        };

        let mut side = L::cond(present(p.is_side), || characteristic(p, v_side, p.vte_side) * p.is_side, nothing);
        side += L::cond(
            present(p.tunnel_side),
            || (one - junction::exp(-v_side / p.vt_tunnel)) * p.tunnel_side,
            nothing,
        );
        let i_side = high_injection(side, p.knee_side) + v_side * L::splat(gmin);
        let q_side = if charges { p.side.charge(v_side) } else { nothing() };

        [Flow { i: i_bot, q: q_bot }, Flow { i: i_side, q: q_side }]
    }

    fn start<L: Lane>(&self, p: &Params<L>) -> [L; 2] {
        [p.start, p.start_side]
    }

    #[inline(always)]
    fn limit<L: Lane>(&self, p: &Params<L>, [v_bot, v_side]: [L; 2], [old_bot, old_side]: [L; 2]) -> [L; 2] {
        [
            limit_junction(p, v_bot, old_bot, p.vte, p.critical),
            limit_junction(p, v_side, old_side, p.vte_side, p.critical_side),
        ]
    }

    #[inline(always)]
    fn conductances<L: Lane>(&self, p: &Params<L>) -> [L; 2] {
        [p.conductance, p.conductance_side]
    }

    fn four_kt<L: Lane>(&self, p: &Params<L>) -> L {
        p.four_kt
    }

    fn noise<L: LaneWith<Dual<L, 2>>>(
        &self,
        p: &Params<L>,
        v: &[L; 2],
        [bottom, side]: &[Flow<L, 2>; 2],
    ) -> Vec<BranchNoise<L>> {
        let flicker_bot = p.flicker * bottom.i.v.abs().powf(p.flicker_exponent);
        let flicker_side = p.flicker * side.i.v.abs().powf(p.flicker_exponent);
        vec![
            BranchNoise { flicker: flicker_bot, ..junction::noise(0, bottom, v, 0, p.four_kt, "id") },
            BranchNoise { flicker: flicker_side, ..junction::noise(1, side, v, 1, p.four_kt, "idsw") },
        ]
    }

    fn internals<L: LaneWith<Dual<L, 2>>>(
        &self,
        _: &Params<L>,
        v: &[L; 2],
        _: &[L; 2],
        [bottom, side]: &[Flow<L, 2>; 2],
    ) -> Vec<L> {
        vec![
            v[0],
            bottom.i.v + side.i.v,
            bottom.i.d[0] + side.i.d[1],
            bottom.q.d[0] + side.q.d[1],
            bottom.q.v + side.q.v,
        ]
    }
}
