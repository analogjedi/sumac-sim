/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the MOSFET levels 1 to 3 of SPICE have in common: sizes, junctions with areas and
//! perimeters, series resistances, what a card without them has computed from its doping, the
//! noise of the channel, and the steps that Newton's method may take.
//!
//! The equations and the constants are those of ngspice 47 (`src/spicelib/devices/mos1`:
//! copyright 1990 Regents of the University of California, author 1985 Thomas L. Quarles,
//! modified 2000 AlansFixes; its noise: author 1987 Gary W. Ng), restated. Where they differ from
//! the model as it is documented, the manual says so in "Before comparing with ngspice".

use crate::card::{Card, Names};
use crate::compact::{parameters, BranchNoise, Flow};
use crate::error;
use crate::card::constants::{CELSIUS, K, Q};
use crate::junction::{at_temperature, critical_voltage, exp, hold, shortest, silicon_gap, thermal_voltage, Depletion};
use sumac_bsim4::limiting;
use sumac_circuit::Device;
use sumac_device::BuildError;
use sumac_num::{real, Dual, Lane, LaneWith, MaskOps};

/// Permittivity of vacuum that these models compute with, F/m. It is not today's value, which the
/// rest of the simulator has.
pub(crate) const EPS0: f64 = 8.854214871e-12;
/// Relative permittivity of the oxide and of silicon.
const OXIDE: f64 = 3.9;
pub(crate) const SILICON: f64 = 11.7;
/// Electrons and holes in undoped silicon, per cubic metre. Level 1 has it at every temperature.
pub(crate) const INTRINSIC: f64 = 1.45e16;
/// The flicker noise of a card without an oxide thickness is that with this one, metres.
const NOISE_OXIDE: f64 = 1e-7;
/// Length and width of a transistor for which neither its line nor its card gives them, metres.
pub(crate) const DEFAULT_SIZE: f64 = 1e-4;

/// A number as C's `%g` writes it: six digits, and an exponent of at least two.
pub(crate) fn show(v: f64) -> String {
    let trimmed = |t: String| if t.contains('.') { t.trim_end_matches('0').trim_end_matches('.').to_string() } else { t };
    let text = format!("{v:.5e}");
    let Some((digits, exponent)) = text.split_once('e').and_then(|(d, e)| Some((d, e.parse::<i32>().ok()?))) else {
        return format!("{v}");
    };
    if (-4..6).contains(&exponent) {
        return trimmed(format!("{v:.*}", (5 - exponent) as usize));
    }
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{}e{sign}{:02}", trimmed(digits.to_string()), exponent.abs())
}

/// The steepest grading of a junction that a card may give. An abrupt one has 0.5. Published cards
/// fit up to 1.07, and hyperabrupt junctions reach about 2.
const STEEPEST: f64 = 2.0;
/// How far a grading must be from 1. The charge divides by the distance, and at this one
/// rounding costs it three of its sixteen digits.
const FROM_ONE: f64 = 1e-3;

/// What a number has to be.
#[derive(Clone, Copy)]
pub(crate) enum Must {
    Positive,
    NotNegative,
    AtLeast(f64),
    /// From 0 to this.
    UpTo(f64),
    /// The grading of a junction.
    Grading,
    OneOf(&'static [f64]),
}
use Must::*;

impl Must {
    fn holds(self, v: f64) -> bool {
        match self {
            Positive => v > 0.0,
            NotNegative => v >= 0.0,
            AtLeast(least) => v >= least,
            UpTo(most) => (0.0..=most).contains(&v),
            Grading => (0.0..=STEEPEST).contains(&v) && (v - 1.0).abs() >= FROM_ONE,
            OneOf(all) => all.contains(&v),
        }
    }
    /// `name` with the value `v` of this unit is not what it must be.
    pub fn check(self, name: &str, v: f64, unit: &str) -> Result<(), String> {
        if self.holds(v) {
            return Ok(());
        }
        let what = match self {
            Positive => "be positive".into(),
            NotNegative => "not be negative".into(),
            AtLeast(least) => format!("be at least {}", show(least)),
            UpTo(most) => format!("be from 0 to {}", show(most)),
            Grading => format!("be from 0 to {}, and not within {} of 1", show(STEEPEST), show(FROM_ONE)),
            OneOf(all) => {
                let all: Vec<String> = all.iter().map(|v| show(*v)).collect();
                let (last, others) = all.split_last().expect("there are some");
                format!("be {} or {last}", others.join(", "))
            }
        };
        let space = if unit.is_empty() { "" } else { " " };
        Err(format!("{name} is {}{space}{unit}; it must {what}", show(v)))
    }
}

/// The names of level 1. `u0` and `uo` are the same, and so are `vto` and `vt0`. The sizes that a card is made for,
/// `lmin` to `wmax`, have done their work when it was chosen.
pub(crate) const LEVEL1: &[&str] = &[
    "level", "vto", "kp", "gamma", "phi", "lambda", "rd", "rs", "rsh", "cbd", "cbs", "is", "js", "pb", "cgso", "cgdo",
    "cgbo", "cj", "cjsw", "mj", "mjsw", "fc", "tox", "ld", "u0", "nsub", "nss", "tpg", "tnom", "kf", "af", "nlev",
    "gdsnoi", "l", "w", "rg", "rb", "rds", "n", "tt", "jssw", "pbsw", "lmin", "lmax", "wmin", "wmax",
];
pub(crate) const ALIASES: &[(&str, &str)] = &[("vt0", "vto"), ("uo", "u0")];

/// What PSpice's cards have and SPICE's do not, each with the value that says nothing. Vendors' power
/// transistors are often written like that. ngspice passes over them, and with `rg` over what sets the speed
/// of a switch. `pbsw` says nothing where it is `pb`.
const OF_PSPICE: &[(&str, f64)] = &[("rg", 0.0), ("rb", 0.0), ("rds", 0.0), ("n", 1.0), ("tt", 0.0), ("jssw", 0.0)];
/// Parameters of HSPICE that change what others mean. 0 is what SPICE does.
pub(crate) const OF_HSPICE: &[(&str, &str)] = &[
    ("capop", "a gate with other capacitances than Meyer's (HSPICE's choice of them)"),
    ("acm", "HSPICE's way to compute the areas of the junctions"),
];

/// What every value on a card must be, with its unit.
const LIMITS: &[(&str, &str, Must)] = &[
    ("l", "m", Positive),
    ("w", "m", Positive),
    ("tox", "m", Positive),
    ("kp", "A/V^2", Positive),
    ("u0", "cm^2/Vs", Positive),
    ("phi", "V", Positive),
    ("pb", "V", Positive),
    ("is", "A", NotNegative),
    ("js", "A/m^2", NotNegative),
    ("cj", "F/m^2", NotNegative),
    ("cjsw", "F/m", NotNegative),
    ("cbd", "F", NotNegative),
    ("cbs", "F", NotNegative),
    ("cgso", "F/m", NotNegative),
    ("cgdo", "F/m", NotNegative),
    ("cgbo", "F/m", NotNegative),
    ("rd", "ohm", NotNegative),
    ("rs", "ohm", NotNegative),
    ("rsh", "ohm", NotNegative),
    ("rg", "ohm", NotNegative),
    ("rb", "ohm", NotNegative),
    ("rds", "ohm", NotNegative),
    ("n", "", Positive),
    ("tt", "s", NotNegative),
    ("jssw", "A/m", NotNegative),
    ("pbsw", "V", Positive),
    ("kf", "", NotNegative),
    ("fc", "", UpTo(0.95)),
    ("mj", "", Grading),
    ("mjsw", "", Grading),
    ("tpg", "", OneOf(&[-1.0, 0.0, 1.0])),
    ("nlev", "", OneOf(&[0.0, 1.0, 2.0, 3.0])),
];

/// Whether every value that the card gives is what it must be.
pub(crate) fn check_values(card: &Card, limits: &[(&str, &str, Must)]) -> Result<(), String> {
    limits.iter().try_for_each(|(name, unit, must)| card.get(name).map_or(Ok(()), |v| must.check(name, v, unit)))
}

/// Refuse what no transistor can have, in silicon with so many carriers of its own.
pub(crate) fn check_card(d: &Device, card: &Card, intrinsic: f64) -> Result<(), BuildError> {
    let refused = |m: String| error(d, format!("model '{}': {m}", card.name));
    check_values(card, LIMITS).map_err(refused)?;
    match card.get("nsub") {
        Some(n) if n * 1e6 <= intrinsic => Err(refused(format!(
            "nsub is {} per cm^3; it must exceed the intrinsic density {}",
            show(n),
            show(intrinsic / 1e6)
        ))),
        _ => Ok(()),
    }
}

/// What a card says to no purpose, and what it says that ngspice does not hear, once for each card.
pub(crate) fn idle_parameters(card: &Card, given: &sumac_circuit::Params, names: &Names, level: u8) -> Vec<String> {
    let mut notes: Vec<String> = given
        .iter()
        .filter(|(n, _)| names.ignored.contains(&n.as_str()))
        .map(|(n, _)| format!("model '{}': '{n}' is no parameter of level {level}; it is not used, as in ngspice", card.name))
        .collect();
    if card.or("gdsnoi", 1.0) != 1.0 && card.or("nlev", 2.0) != 3.0 {
        notes.push(format!("model '{}': gdsnoi counts with nlev=3 only, as in ngspice", card.name));
    }
    let counts = OF_PSPICE.iter().filter(|(n, nothing)| card.or(n, *nothing) != *nothing).map(|(n, _)| *n);
    let counts: Vec<&str> = counts.chain((card.or("pbsw", pb(card)) != pb(card)).then_some("pbsw")).collect();
    if !counts.is_empty() {
        notes.push(format!("model '{}': as in PSpice, and not as in ngspice, these count: {}", card.name, counts.join(", ")));
    }
    notes
}

/// The built-in potential of the junctions, volts.
fn pb(card: &Card) -> f64 {
    card.or("pb", 0.8)
}

/// The size of a transistor, in metres, square metres and squares.
pub(crate) struct Size {
    pub l: f64,
    pub w: f64,
    ad: f64,
    r#as: f64,
    pd: f64,
    ps: f64,
    nrd: f64,
    nrs: f64,
}

impl Size {
    /// `note` is told what comes from the card, where ngspice does not look for it.
    pub fn read(d: &Device, card: &Card, mut note: impl FnMut(&'static str, String)) -> Result<Size, BuildError> {
        let mut edge = |name: &'static str, what: &str| {
            let v = d.params.get(name).unwrap_or_else(|| match card.get(name) {
                Some(v) => {
                    let default = show(DEFAULT_SIZE);
                    note(
                        name,
                        format!(
                            "{}: {what} taken from model '{}' ({} m); ngspice ignores it there and uses {default} m",
                            d.name,
                            card.name,
                            show(v)
                        ),
                    );
                    v
                }
                None => DEFAULT_SIZE,
            });
            Positive.check(name, v, "m").map(|_| v).map_err(|m| error(d, m))
        };
        let (l, w) = (edge("l", "length")?, edge("w", "width")?);
        let other = |name: &str, default: f64, unit: &str| {
            let v = d.params.get_or(name, default);
            NotNegative.check(name, v, unit).map(|_| v).map_err(|m| error(d, m))
        };
        Ok(Size {
            l,
            w,
            ad: other("ad", 0.0, "m^2")?,
            r#as: other("as", 0.0, "m^2")?,
            pd: other("pd", 0.0, "m")?,
            ps: other("ps", 0.0, "m")?,
            nrd: other("nrd", 1.0, "squares")?,
            nrs: other("nrs", 1.0, "squares")?,
        })
    }

    /// The conductances of the resistances in series with drain, source, gate and body, and of the one along
    /// the channel; 0 where there is none.
    pub fn series(&self, card: &Card, m: f64) -> [f64; 5] {
        let one = |own: &str, squares: f64| {
            let r = card.get(own).unwrap_or(card.or("rsh", 0.0) * squares);
            if r > 0.0 {
                m / r
            } else {
                0.0
            }
        };
        [one("rd", self.nrd), one("rs", self.nrs), one("rg", 0.0), one("rb", 0.0), one("rds", 0.0)]
    }

    /// The junctions at drain and source, of `m` transistors.
    /// `side` is the grading coefficient of the side wall where the card gives none.
    pub fn junctions(&self, card: &Card, side: f64, m: f64, t: Heat, warnings: &mut Vec<String>) -> Result<[Junction<f64>; 2], String> {
        let pb = pb(card);
        let (bottom_m, side_m, fc) = (card.or("mj", 0.5), card.or("mjsw", side), card.or("fc", 0.5));
        let grown = |pb: f64, c: f64, m: f64| at_temperature(t.now, t.nominal, silicon_gap, pb, c, m);
        let potential = hold(grown(pb, 0.0, bottom_m).0, [&card.name, "pb"], pb, t.now, warnings);
        let (side_pb, side_potential) = match card.get("pbsw") {
            Some(own) => (own, hold(grown(own, 0.0, side_m).0, [&card.name, "pbsw"], own, t.now, warnings)),
            None => (pb, potential),
        };
        let vt = card.or("n", 1.0) * thermal_voltage(t.now);
        let (js, whole) = (card.or("js", 0.0) * t.saturation(), card.or("is", 1e-14) * t.saturation());
        let jssw = card.or("jssw", 0.0) * t.saturation();
        let by_size = |area: f64, perimeter: f64| js * area + jssw * perimeter;
        let is_by_size = by_size(self.ad, self.pd) > 0.0 && by_size(self.r#as, self.ps) > 0.0;
        let one = |capacitance: &str, area: f64, perimeter: f64| -> Result<Junction<f64>, String> {
            let bottom = card.get(capacitance).unwrap_or(card.or("cj", 0.0) * area);
            let is = m * if is_by_size { by_size(area, perimeter) } else { whole };
            Ok(Junction {
                is,
                vt,
                // Not below `vt`, where the logarithm of the rule changes its sign. A junction without a current needs
                // no steps held back, and holding them back would cost time and no result: no test can tell.
                critical: if is > 0.0 { critical_voltage(is, vt).max(vt) } else { f64::INFINITY },
                bottom: Depletion::graded(m * grown(pb, bottom, bottom_m).1, potential, bottom_m, fc)?,
                side: Depletion::graded(m * grown(side_pb, card.or("cjsw", 0.0) * perimeter, side_m).1, side_potential, side_m, fc)?,
                transit: card.or("tt", 0.0),
            })
        };
        Ok([one("cbd", self.ad, self.pd)?, one("cbs", self.r#as, self.ps)?])
    }
}

/// The temperature of a transistor and that for which its card holds, kelvin.
#[derive(Clone, Copy)]
pub(crate) struct Heat {
    pub now: f64,
    pub nominal: f64,
}

impl Heat {
    /// How much larger a saturation current is than at the nominal temperature.
    fn saturation(self) -> f64 {
        let at = |t: f64| silicon_gap(t) / thermal_voltage(t);
        real::exp(at(self.nominal) - at(self.now))
    }
}

/// The capacitance of an oxide of this thickness, F/m^2.
pub(crate) fn oxide(thickness: f64) -> f64 {
    OXIDE * EPS0 / thickness
}

/// The channel before its size is known. Voltages are those of an NMOS.
#[derive(Debug)]
pub(crate) struct Prepared {
    pub kp: f64,
    pub gamma: f64,
    pub phi: f64,
    /// The threshold without the body's part, and with it.
    pub vbi: f64,
    pub vto: f64,
    /// Capacitance of the oxide, F/m^2; 0 if the card gives no thickness.
    pub oxide: f64,
}

/// What the card gives, what follows from its doping, and all of it at the transistor's temperature.
/// `sign` is -1 for a PMOS, `oxide` the capacitance of the oxide, F/m^2, and 0 if nothing follows from the doping,
/// and `intrinsic` the carriers that silicon has of its own, per cubic metre.
pub(crate) fn prepare(card: &Card, sign: f64, t: Heat, oxide: f64, intrinsic: f64) -> Result<Prepared, String> {
    let mut kp = card.or("kp", 2e-5);
    let (mut gamma, mut phi, mut vto) = (card.or("gamma", 0.0), card.or("phi", 0.6), card.or("vto", 0.0));
    let (gap, gap_nominal) = (silicon_gap(t.now), silicon_gap(t.nominal));
    if oxide > 0.0 {
        if card.get("kp").is_none() {
            // `u0` is given in cm^2/Vs.
            kp = card.or("u0", 600.0) * oxide * 1e-4;
        }
        if let Some(doping) = card.get("nsub").map(|n| n * 1e6) {
            if card.get("phi").is_none() {
                phi = (2.0 * thermal_voltage(t.nominal) * real::ln(doping / intrinsic)).max(0.1);
            }
            if card.get("gamma").is_none() {
                gamma = (2.0 * SILICON * EPS0 * Q * doping).sqrt() / oxide;
            }
            if card.get("vto").is_none() {
                // Work functions of gate and body: an affinity of 3.25 V, and aluminium at 3.2 V.
                let gate = match card.or("tpg", 1.0) {
                    0.0 => 3.2,
                    tpg => 3.25 + 0.5 * gap_nominal - sign * tpg * 0.5 * gap_nominal,
                };
                let body = 3.25 + 0.5 * gap_nominal + sign * 0.5 * phi;
                let flat = gate - body - card.or("nss", 0.0) * 1e4 * Q / oxide;
                vto = flat + sign * (gamma * phi.sqrt() + phi);
            }
        }
    }
    let ratio = t.now / t.nominal;
    // The surface potential follows the temperature like that of a junction.
    let (phi_now, _) = at_temperature(t.now, t.nominal, silicon_gap, phi, 0.0, 0.0);
    if phi_now <= 0.0 {
        let celsius = show(t.now - CELSIUS);
        return Err(format!("phi, {} V, becomes {} V at {celsius} Celsius; it must be positive", show(phi), show(phi_now)));
    }
    let vbi = sign * vto - gamma * phi.sqrt() + sign * 0.5 * (gap_nominal - gap) + 0.5 * (phi_now - phi);
    Ok(Prepared {
        kp: kp / (ratio * ratio.sqrt()),
        gamma,
        phi: phi_now,
        vbi,
        vto: vbi + gamma * phi_now.sqrt(),
        oxide,
    })
}

parameters! {
    /// A junction from the body to drain or source, of all copies of the transistor.
    Junction {
        is: L,
        /// `n kT/q`.
        vt: L,
        /// Where Newton's steps begin to be held back.
        critical: L,
        bottom: Depletion<L>,
        side: Depletion<L>,
        /// How long its carriers stay: the current this many seconds is a charge as well.
        transit: L,
    }
}

impl Junction<f64> {
    /// See [`sumac_device::DeviceBatch::bend`].
    pub fn bend(&self) -> f64 {
        shortest([(self.is > 0.0, self.vt), (true, self.bottom.bend()), (true, self.side.bend())])
    }
}

impl<L: Lane> Junction<L> {
    #[inline(always)]
    pub fn current<const V: usize>(&self, v: Dual<L, V>, gmin: L) -> Dual<L, V>
    where
        L: LaneWith<Dual<L, V>>,
    {
        (exp(v / self.vt) - L::splat(1.0)) * self.is + v * gmin
    }
    #[inline(always)]
    pub fn charge<const V: usize>(&self, v: Dual<L, V>) -> Dual<L, V>
    where
        L: LaneWith<Dual<L, V>>,
    {
        let depleted = self.bottom.charge(v) + self.side.charge(v);
        let stays = self.transit.is_gt(L::splat(0.0));
        L::cond(stays, || depleted + self.current(v, L::splat(0.0)) * self.transit, || depleted)
    }
    #[inline(always)]
    fn limit(&self, new: L, old: L) -> L {
        limiting::junction_at(new, old, self.vt, self.critical)
    }
}

// Controlling voltages, against the inner source.
pub(crate) const VGS: usize = 0;
pub(crate) const VDS: usize = 1;
pub(crate) const VBS: usize = 2;

/// The voltages as seen from the side that acts as source, and whether that is the source.
#[inline(always)]
pub(crate) fn acting<L: Lane, const V: usize>(v: [Dual<L, V>; 3]) -> ([Dual<L, V>; 3], L::Mask) {
    let forward = v[VDS].v.is_ge(L::splat(0.0));
    let turned = [v[VGS] - v[VDS], -v[VDS], v[VBS] - v[VDS]];
    (std::array::from_fn(|k| Dual::select(forward, v[k], turned[k])), forward)
}

/// Restrict a step of the three voltages. `threshold` is that of the gate, `source` and `drain`
/// restrict the voltages of the two junctions, from the new and the old one.
#[inline(always)]
pub(crate) fn limit<L: Lane>(
    v: [L; 3],
    old: [L; 3],
    threshold: L,
    source: impl Fn(L, L) -> L,
    drain: impl Fn(L, L) -> L,
) -> [L; 3] {
    let zero = L::splat(0.0);
    let forward = old[VDS].is_ge(zero);
    let pick = |f: L, r: L| L::select(forward, f, r);
    // `changed` where a limit acted. Elsewhere the voltage asked for, to the last digit.
    let unless_kept = |limited: L, asked: L, changed: L, kept: L| {
        L::select(limited.is_lt(asked).or(limited.is_gt(asked)), changed, kept)
    };
    // The gate against the side that acted as source. The other gate voltage stays, so a
    // limited gate moves the drain.
    let vgd = v[VGS] - v[VDS];
    let asked = pick(v[VGS], vgd);
    let gate = limiting::gate(asked, pick(old[VGS], old[VGS] - old[VDS]), threshold);
    let vds = unless_kept(gate, asked, pick(gate - vgd, v[VGS] - gate), v[VDS]);
    let vds = pick(limiting::drain(vds, old[VDS]), limiting::drain_reversed(vds, old[VDS]));
    let moved = unless_kept(gate, asked, gate + vds, unless_kept(vds, v[VDS], gate + vds, v[VGS]));
    let vgs = pick(gate, moved);
    let from_source = source(v[VBS], old[VBS]);
    // The body against the drain, in the same way.
    let asked = v[VBS] - v[VDS];
    let vbd = drain(asked, old[VBS] - old[VDS]);
    let from_drain = unless_kept(vbd, asked, vbd + vds, unless_kept(vds, v[VDS], vbd + vds, v[VBS]));
    [vgs, vds, L::select(vds.is_ge(zero), from_source, from_drain)]
}

/// [`limit`] with these two junctions.
#[inline(always)]
pub(crate) fn limit_with<L: Lane>(v: [L; 3], old: [L; 3], threshold: L, junctions: [&Junction<L>; 2]) -> [L; 3] {
    limit(v, old, threshold, |new, old| junctions[0].limit(new, old), |new, old| junctions[1].limit(new, old))
}

parameters! {
    /// Noise of the channel.
    Noise {
        four_kt: L,
        /// Weight of the thermal noise.
        thermal: L,
        /// Flicker noise for each `|id|^af`, and for each `gm^2`. One of the two is 0.
        by_current: L,
        by_slope: L,
        af: L,
        /// The exponent of the frequency.
        exponent: L,
    }
}

impl Noise<f64> {
    pub fn new(card: &Card, t: Heat, [l, w]: [f64; 2], oxide: f64, m: f64) -> Self {
        let oxide = if oxide > 0.0 { oxide } else { OXIDE * EPS0 / NOISE_OXIDE };
        let (kf, af, nlev) = (card.or("kf", 0.0), card.or("af", 1.0), card.or("nlev", 2.0));
        let one = |kind: bool, v: f64| if kind { v } else { 0.0 };
        // `|id/m|^af`, m times.
        let copies = m * real::pow(m, -af);
        let area = if nlev == 0.0 { l * l } else { w * l };
        Noise {
            four_kt: 4.0 * K * t.now,
            thermal: if nlev == 3.0 { card.or("gdsnoi", 1.0) } else { 1.0 },
            by_current: one(nlev < 2.0, kf * copies / (area * oxide)),
            by_slope: one(nlev >= 2.0, kf / (m * area * oxide)),
            af,
            exponent: if nlev >= 2.0 { af } else { 1.0 },
        }
    }
}

impl Noise<f64> {
    /// Of a power transistor: its flicker noise is `kf |id|^af / (f Cox'^2)` for each copy, with the
    /// oxide of a card that gives none.
    pub fn by_current(kf: f64, af: f64, t: Heat, m: f64) -> Self {
        let oxide = OXIDE * EPS0 / NOISE_OXIDE;
        let by_current = kf * m * real::pow(m, -af) / (oxide * oxide);
        Noise { four_kt: 4.0 * K * t.now, thermal: 1.0, by_current, by_slope: 0.0, af, exponent: 1.0 }
    }
}

impl<L: Lane> Noise<L> {
    /// Of a channel with these slopes and this voltage from drain to source, seen from the side
    /// that acts as source. Between the noise of a closed switch, `4kT gds`, and the two thirds of
    /// `gm` in saturation it follows the square law's charge along the channel.
    pub fn channel(&self, branch: usize, [id, gm, gds, vds, vdsat]: [L; 5]) -> BranchNoise<L> {
        let (zero, one) = (L::splat(0.0), L::splat(1.0));
        let on = vdsat.is_gt(zero);
        let a = one - (vds.abs() / L::select(on, vdsat, one)).min(one);
        let conductance = (gm.abs() + gds * (a * 2.0 + 1.0) / (a + 1.0)) * (2.0 / 3.0);
        BranchNoise {
            branch,
            white: L::select(on, conductance * self.four_kt * self.thermal, zero),
            flicker: self.by_current * id.abs().max(L::splat(1e-38)).powf(self.af) + self.by_slope * gm.sq(),
            exponent: self.exponent,
            label: "id",
        }
    }
    /// Of the junction in `branch`, whose current is `flow`, with `v` across it.
    pub fn junction<const V: usize>(&self, branch: usize, flow: &Flow<L, V>, v: L, label: &'static str) -> BranchNoise<L> {
        // The body is in the exponent of the junction alone, with the slope along it.
        let white = sumac_device::junction_noise(flow.i.v, flow.i.d[VBS], v, self.four_kt);
        BranchNoise { branch, white, flicker: L::splat(0.0), exponent: L::splat(1.0), label }
    }
}

#[cfg(test)]
mod tests {
    use super::show;

    #[test]
    fn numbers_read_as_in_c() {
        let all = [
            (1e10, "1e+10"),
            (-1e-8, "-1e-08"),
            (1e-6, "1e-06"),
            (1e-4, "0.0001"),
            (0.0, "0"),
            (4.0, "4"),
            (0.95, "0.95"),
            (1.45e10, "1.45e+10"),
            (123456.0, "123456"),
            (999999.9, "1e+06"),
            (-0.5, "-0.5"),
        ];
        for (v, text) in all {
            assert_eq!(show(v), text);
        }
    }
}
