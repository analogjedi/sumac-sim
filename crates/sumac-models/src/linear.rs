/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Linear elements and independent sources. They become constant matrix
//! entries and are never evaluated during a simulation.

use crate::card::constants::{CELSIUS, EPS0, EPS_OXIDE, K};
use crate::card::{multiplier, temperature, Card, Cards, Names};
use crate::{branch_current, error, only};
use sumac_circuit::{Circuit, Device, DeviceId, Kind, ModelKind};
use sumac_device::{Adjustable, BuildError, DeviceBuilder, LinearNoise, Quantity, SourceStamp, Stamp, System, Unknown};
use sumac_num::real;

/// Builds R, C, L, K, V, I, E, F, G and H elements.
pub struct Linear;

impl DeviceBuilder for Linear {
    fn claims(&self, circuit: &Circuit, dev: DeviceId) -> bool {
        use Kind::*;
        matches!(
            circuit.devices[dev as usize].kind,
            Resistor | Capacitor | Inductor | Mutual | VSource | ISource | Vcvs | Vccs | Cccs | Ccvs
        )
    }

    fn build(&self, circuit: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        let (mut resistors, mut capacitors) = (Cards::new(circuit, &RESISTOR), Cards::new(circuit, &CAPACITOR));
        for &id in devs {
            sys.next_element();
            let d = &circuit.devices[id as usize];
            match d.kind {
                Kind::Resistor => resistor(circuit, id, d.model.map(|_| resistors.of(d)).transpose()?, sys)?,
                Kind::Capacitor => capacitor(circuit, id, d.model.map(|_| capacitors.of(d)).transpose()?, sys)?,
                _ => other(circuit, id, sys)?,
            }
        }
        crate::coupling::check(circuit, devs)
    }

    fn adjustable(&self, circuit: &Circuit, dev: DeviceId) -> Result<Option<Adjustable>, BuildError> {
        let d = &circuit.devices[dev as usize];
        let mut cards = Cards::new(circuit, if d.kind == Kind::Resistor { &RESISTOR } else { &CAPACITOR });
        match d.kind {
            Kind::Resistor => {
                let mut value = resistance(circuit, d, d.model.map(|_| cards.of(d)).transpose()?)?;
                value.ac = d.params.get("ac");
                Ok(Some(value))
            }
            Kind::Capacitor => capacitance(circuit, d, d.model.map(|_| cards.of(d)).transpose()?).map(Some),
            Kind::Inductor => inductance(circuit, d).map(Some),
            _ => Ok(None),
        }
    }
}

/// `bv_max` in both is only a limit for warnings and changes no result.
pub(crate) const RESISTOR: Names = Names {
    kinds: &[ModelKind::R],
    what: "resistor",
    known: &[
        "r", "rsh", "narrow", "short", "defw", "l", "tc1", "tc2", "tce", "tnom", "kf", "af", "ef", "lf", "wf", "noisy",
        "bv_max", "t_abs",
    ],
    aliases: &[
        ("res", "r"),
        ("dw", "narrow"),
        ("dlr", "short"),
        ("w", "defw"),
        ("tc1r", "tc1"),
        ("tc2r", "tc2"),
        ("noise", "noisy"),
    ],
    unsupported: &[("sw_et", "self-heating")],
    // Spectre's switch for noise and its coefficients for a resistance that
    // depends on the voltage. The netlist reader warns about them.
    ignored: &["isnoisy", "p2", "q2", "p3", "q3"],
};
pub(crate) const CAPACITOR: Names = Names {
    kinds: &[ModelKind::C],
    what: "capacitor",
    known: &[
        "cap", "cj", "cjsw", "defw", "defl", "narrow", "short", "del", "tc1", "tc2", "tnom", "di", "thick", "bv_max",
    ],
    aliases: &[("cox", "cj"), ("capsw", "cjsw"), ("w", "defw"), ("l", "defl")],
    unsupported: &[],
    ignored: &[],
};

fn need(d: &Device, name: &str) -> Result<f64, BuildError> {
    d.params.get(name).ok_or_else(|| error(d, format!("needs a value for '{name}'")))
}

fn nodes<const N: usize>(d: &Device) -> Result<[Unknown; N], BuildError> {
    let wrong = |_| error(d, format!("needs {N} nodes, has {}", d.nodes.len()));
    <[Unknown; N]>::try_from(&d.nodes[..]).map_err(wrong)
}

/// Temperature of a resistor in kelvin. PSpice's `t_abs` on the model card takes the place of
/// the circuit's temperature. It may be absolute zero: `t_abs=-273.15` is how libraries write a
/// resistor without noise.
fn resistor_temperature(c: &Circuit, d: &Device, card: Option<&Card>) -> Result<f64, BuildError> {
    let Some((card, t_abs)) = card.and_then(|k| Some((k, k.get("t_abs")?))) else { return temperature(c, d) };
    if t_abs + CELSIUS < 0.0 {
        let name = &card.name;
        return Err(error(d, format!("model '{name}': 't_abs' is {t_abs}, below -273.15 degrees Celsius")));
    }
    if d.params.get("temp").is_some() {
        return temperature(c, d);
    }
    let celsius = t_abs + d.params.get_or("dtemp", 0.0);
    let t = celsius + CELSIUS;
    if t >= 0.0 && t.is_finite() {
        Ok(t)
    } else {
        Err(error(d, format!("the temperature is {celsius} Celsius")))
    }
}

/// Factor by which a value changes with temperature, given in kelvin. Coefficients given on
/// the device replace those of its model.
fn temperature_factor(c: &Circuit, d: &Device, card: Option<&Card>, t: f64) -> f64 {
    let model = |name: &str| card.and_then(|k| k.get(name));
    let dt = t - (model("tnom").unwrap_or(c.options.tnom) + CELSIUS);
    let coefficient = |name: &str| d.params.get(name).or_else(|| model(name)).unwrap_or(0.0);
    1.0 + dt * (coefficient("tc1") + dt * coefficient("tc2"))
}

/// `F[p] += g * (x[a] - x[b])`, `F[n] -=` the same, and likewise for charge.
fn transfer(s: &mut System, p: Unknown, n: Unknown, a: Unknown, b: Unknown, g: f64, c: f64) {
    s.stamp(p, a, g, c);
    s.stamp(p, b, -g, -c);
    s.stamp(n, a, -g, -c);
    s.stamp(n, b, g, c);
}

/// Let the branch current flow from `p` to `n` through the element, and start
/// its equation with `v(p) - v(n)`.
fn branch(c: &Circuit, id: DeviceId, s: &mut System, p: Unknown, n: Unknown) -> Unknown {
    let i = s.branch_unknown(c, id);
    s.stamp(p, i, 1.0, 0.0);
    s.stamp(n, i, -1.0, 0.0);
    s.stamp(i, p, 1.0, 0.0);
    s.stamp(i, n, -1.0, 0.0);
    i
}

/// Effective length and width of a resistor, and whether its line says either.
fn resistor_size(d: &Device, card: Option<&Card>) -> (f64, f64, bool) {
    let model = |name: &str| card.and_then(|k| k.get(name));
    let size = |name: &str, default: &str, less: &str| {
        d.params.get(name).or(model(default)).unwrap_or(10e-6) - 2.0 * model(less).unwrap_or(0.0)
    };
    let drawn = d.params.get("l").or(d.params.get("w")).is_some();
    (size("l", "l", "short"), size("w", "defw", "narrow"), drawn)
}

/// Noise of a resistor, apart from what its resistance and its current make of it.
#[derive(Clone, Copy)]
pub(crate) struct ResistorNoise {
    /// `4 k T`: thermal noise times the resistance.
    pub four_kt: f64,
    /// Times a power of the current, of all copies together.
    pub flicker: f64,
    pub current_exponent: f64,
    /// Of the frequency.
    pub exponent: f64,
}

/// The noise of `m` equal resistors in parallel, or `None` if it is switched off.
pub(crate) fn resistor_noise(
    c: &Circuit,
    d: &Device,
    card: Option<&Card>,
    m: f64,
) -> Result<Option<ResistorNoise>, BuildError> {
    let model = |name: &str| card.and_then(|k| k.get(name));
    // `noise` of a model is a switch in ngspice, for the thermal and the flicker
    // noise, and a factor for the noise in simulators that follow HSPICE. The two
    // agree for 0 and 1.
    if let (Some(v), Some(k)) = (model("noisy").filter(|v| *v != 0.0 && *v != 1.0), card) {
        return Err(error(d, format!("'noise' of model '{}' is {v}, only 0 and 1 are supported", k.name)));
    }
    // What the device says comes first. ngspice rounds it, a half upwards: -0.5 is 0.
    let noisy = d.params.get("noisy").or(model("noisy")).unwrap_or(1.0);
    if (noisy + 0.5).floor() == 0.0 {
        return Ok(None);
    }
    let (kf, af) = (model("kf").unwrap_or(0.0), model("af").unwrap_or(1.0));
    let power = |name: &str| model(name).unwrap_or(1.0);
    let (length, width, drawn) = resistor_size(d, card);
    let area = if drawn { real::pow(length, power("lf")) * real::pow(width, power("wf")) } else { 1.0 };
    Ok(Some(ResistorNoise {
        four_kt: 4.0 * K * resistor_temperature(c, d, card)?,
        // Of `m` resistors, each with its share of the current. Without a coefficient the
        // size does not count, and it may be 0.
        flicker: if kf == 0.0 { 0.0 } else { kf * real::pow(m, 1.0 - af) / area },
        current_exponent: af,
        exponent: power("ef"),
    }))
}

/// Above this conductance (siemens), rounding errors of the node voltages make
/// the element's current uncertain by more than SPICE's usual 1 pA.
const STIFF: f64 = 1e3;
/// A small-signal resistance that is larger than the other one by more than
/// this factor loses too many digits as a conductance: it would be the small
/// difference of two large ones.
const LOPSIDED: f64 = 1e3;

/// The value of a resistor, `ac=` left out.
fn resistance(c: &Circuit, d: &Device, card: Option<&Card>) -> Result<Adjustable, BuildError> {
    let model = |name: &str| card.and_then(|k| k.get(name));
    let (length, width, _) = resistor_size(d, card);
    let nominal = match (d.params.get("r"), card) {
        (Some(r), _) => r,
        (None, None) => need(d, "r")?,
        (None, Some(k)) => match (k.nonzero("rsh"), k.get("r")) {
            (Some(_), _) if !(length > 0.0 && width > 0.0) => {
                return Err(error(d, format!("the effective length is {length} and the effective width {width}")));
            }
            (Some(sheet), _) => sheet * length / width,
            (None, Some(r)) => r,
            (None, None) => {
                return Err(error(d, format!("has no value, and model '{}' has neither 'rsh' nor 'r'", k.name)));
            }
        },
    };
    let factor = match d.params.get("tce").or(model("tce")) {
        Some(tce) => {
            let dt = resistor_temperature(c, d, card)? - (model("tnom").unwrap_or(c.options.tnom) + CELSIUS);
            real::pow(1.01, tce * dt)
        }
        None => temperature_factor(c, d, card, resistor_temperature(c, d, card)?),
    };
    Ok(Adjustable { what: Quantity::Resistance, value: nominal, factor, copies: multiplier(d)?, ac: None })
}

fn resistor(c: &Circuit, id: DeviceId, card: Option<&Card>, s: &mut System) -> Result<(), BuildError> {
    let d = &c.devices[id as usize];
    only(d, &["r", "tc1", "tc2", "tce", "l", "w", "ac", "noisy", "m", "temp", "dtemp"])?;
    let [p, n] = nodes(d)?;
    let m = multiplier(d)?;
    if m == 0.0 {
        return Ok(());
    }

    let Adjustable { value: nominal, factor, .. } = resistance(c, d, card)?;
    let actual = |r: f64| {
        let r = r * factor / m;
        if !r.is_finite() {
            return Err(error(d, format!("the resistance is {r}")));
        }
        // Like ngspice, never less than a picoohm. This keeps loops of shorts
        // solvable.
        Ok(r.abs().max(1e-12).copysign(r))
    };
    let r = actual(nominal)?;
    let r_ac = d.params.get("ac").map_or(Ok(r), actual)?;

    // Small-signal analyses add what differs to the matrix of the other value.
    // A short for either kind of signal needs a current of its own, like any
    // short, and so does a pair of values that conductances cannot hold.
    let stiff = r.abs().min(r_ac.abs()) * STIFF < 1.0;
    if !stiff && (r_ac / r).abs() <= LOPSIDED {
        transfer(s, p, n, p, n, 1.0 / r, 0.0);
        if r_ac != r {
            let dc = s.stamps.len();
            transfer(s, p, n, p, n, 1.0 / r_ac - 1.0 / r, 0.0);
            s.ac_stamps.extend(s.stamps.drain(dc..));
        }
    } else {
        let i = branch(c, id, s, p, n);
        s.stamp(i, i, -r, 0.0);
        if r_ac != r {
            // Nothing else is in this place of the matrix. Taking the first value
            // away leaves exactly zero, so the second is exact however small it
            // is; their difference would have the digits of the larger one only.
            for g in [r, -r_ac] {
                s.ac_stamps.push(Stamp { row: i, col: i, g, c: 0.0, element: s.element() });
            }
        }
    }

    if let Some(noise) = resistor_noise(c, d, card, m)? {
        s.noise.push(LinearNoise {
            device: id,
            from: p,
            to: n,
            // Of the value for small signals, which noise is. No other is in equilibrium with
            // the circuit around it, and the first one may only set the operating point, as
            // where `ac=1e9` opens a loop. Of a value below 0 nothing is known.
            white: if r_ac > 0.0 { noise.four_kt / r_ac } else { 0.0 },
            cold: noise.four_kt == 0.0,
            flicker: noise.flicker,
            current_exponent: noise.current_exponent,
            exponent: noise.exponent,
            conductance: 1.0 / r,
        });
    }
    Ok(())
}

fn capacitor(c: &Circuit, id: DeviceId, card: Option<&Card>, s: &mut System) -> Result<(), BuildError> {
    let d = &c.devices[id as usize];
    only(d, &["c", "tc1", "tc2", "l", "w", "m", "ic", "temp", "dtemp", "scale"])?;
    let [p, n] = nodes(d)?;
    let value = capacitance(c, d, card)?.actual();
    if !value.is_finite() {
        return Err(error(d, format!("the capacitance is {value}")));
    }
    transfer(s, p, n, p, n, 0.0, value);
    if let Some(v) = d.params.get("ic") {
        s.capacitor_ics.push((p, n, v, value));
    }
    Ok(())
}

fn capacitance(c: &Circuit, d: &Device, card: Option<&Card>) -> Result<Adjustable, BuildError> {
    let value = match (d.params.get("c"), card) {
        (Some(value), _) => value,
        (None, None) => need(d, "c")?,
        (None, Some(k)) => match k.get("cap") {
            Some(value) => value,
            None => from_geometry(d, k)?,
        },
    };
    let mut factor = temperature_factor(c, d, card, temperature(c, d)?);
    if let Some(scale) = d.params.get("scale") {
        if !scale.is_finite() {
            return Err(error(d, format!("the scale factor is {scale}")));
        }
        factor *= scale;
    }
    Ok(Adjustable { what: Quantity::Capacitance, value, factor, copies: multiplier(d)?, ac: None })
}

/// Capacitance from area and perimeter.
fn from_geometry(d: &Device, k: &Card) -> Result<f64, BuildError> {
    let per_area = match (k.get("cj"), k.nonzero("thick")) {
        (Some(cj), _) => cj,
        (None, Some(thick)) => k.get("di").map_or(EPS_OXIDE, |di| di * EPS0) / thick,
        (None, None) => 0.0,
    };
    let per_length = k.or("cjsw", 0.0);
    if per_area == 0.0 && per_length == 0.0 {
        return Err(error(d, format!("has no value, and model '{}' gives no capacitance", k.name)));
    }
    // ngspice 47 accepts `defl` but never applies it: an instance without `l`
    // gets the length zero there, and `short` makes that negative.
    let Some(length) = d.params.get("l").or(k.get("defl")) else {
        return Err(error(d, "needs a length 'l'"));
    };
    let width = d.params.get("w").unwrap_or(k.or("defw", 10e-6));
    let shrink = 2.0 * k.or("del", 0.0);
    let (length, width) = (length - k.or("short", shrink), width - k.or("narrow", shrink));
    if length < 0.0 || width < 0.0 {
        return Err(error(d, format!("the effective length is {length} and the effective width {width}")));
    }
    Ok(per_area * length * width + per_length * 2.0 * (length + width))
}

/// Everything without a model card.
fn other(c: &Circuit, id: DeviceId, s: &mut System) -> Result<(), BuildError> {
    let d = &c.devices[id as usize];
    if d.model.is_some() {
        return Err(error(d, "this kind of element cannot have a model"));
    }
    let m = multiplier(d)?;
    let control = |s: &mut System| -> Result<Unknown, BuildError> {
        match d.controls[..] {
            [v] => branch_current(c, d, v, s),
            _ => Err(error(d, "needs exactly one controlling voltage source")),
        }
    };
    match d.kind {
        Kind::Inductor => {
            only(d, &["l", "tc1", "tc2", "m", "ic", "temp", "dtemp"])?;
            let [p, n] = nodes(d)?;
            let l = inductance(c, d)?.actual();
            let i = branch(c, id, s, p, n);
            s.stamp(i, i, 0.0, -l);
            if let Some(v) = d.params.get("ic") {
                s.inductor_ics.push((i, v));
            }
        }
        Kind::Mutual => {
            only(d, &["k"])?;
            let [] = nodes(d)?;
            let k = need(d, "k")?;
            let [a, b] = d.controls[..] else { return Err(error(d, "needs two inductors")) };
            if a == b {
                return Err(error(d, format!("couples '{}' with itself", c.devices[a as usize].name)));
            }
            let l = |id: DeviceId| -> Result<f64, BuildError> {
                let ind = &c.devices[id as usize];
                if ind.kind != Kind::Inductor {
                    return Err(error(d, format!("'{}' is not an inductor", ind.name)));
                }
                Ok(inductance(c, ind)?.actual())
            };
            if k.is_nan() || k.abs() > 1.0 {
                return Err(error(d, format!("coupling {k} is outside -1 to 1")));
            }
            // From the inductances as they appear at the terminals, so that `k`
            // stays the coupling factor. ngspice 47 leaves `m` out here, which
            // makes the pair couple more than perfectly for m > 1/k^2.
            let mutual = k * (l(a)? * l(b)?).sqrt();
            let (ia, ib) = (s.branch_unknown(c, a), s.branch_unknown(c, b));
            s.stamp(ia, ib, 0.0, -mutual);
            s.stamp(ib, ia, 0.0, -mutual);
        }
        Kind::VSource | Kind::ISource => {
            only(d, &["m"])?;
            let [p, n] = nodes(d)?;
            let source = d.source.clone().ok_or_else(|| error(d, "has no value"))?;
            source.check().map_err(|message| error(d, message))?;
            let rows =
                if d.kind == Kind::VSource { vec![(branch(c, id, s, p, n), -1.0)] } else { vec![(p, m), (n, -m)] };
            s.sources.push(SourceStamp { device: id, source, rows });
        }
        Kind::Vccs => {
            only(d, &["gain", "m"])?;
            let [p, n, cp, cn] = nodes(d)?;
            transfer(s, p, n, cp, cn, m * need(d, "gain")?, 0.0);
        }
        Kind::Vcvs => {
            only(d, &["gain"])?;
            let [p, n, cp, cn] = nodes(d)?;
            let gain = need(d, "gain")?;
            let i = branch(c, id, s, p, n);
            s.stamp(i, cp, -gain, 0.0);
            s.stamp(i, cn, gain, 0.0);
        }
        Kind::Cccs => {
            only(d, &["gain", "m"])?;
            let [p, n] = nodes(d)?;
            let (gain, j) = (m * need(d, "gain")?, control(s)?);
            s.stamp(p, j, gain, 0.0);
            s.stamp(n, j, -gain, 0.0);
        }
        Kind::Ccvs => {
            only(d, &["gain"])?;
            let [p, n] = nodes(d)?;
            let (gain, j) = (need(d, "gain")?, control(s)?);
            let i = branch(c, id, s, p, n);
            s.stamp(i, j, -gain, 0.0);
        }
        _ => unreachable!("not claimed"),
    }
    Ok(())
}

fn inductance(c: &Circuit, d: &Device) -> Result<Adjustable, BuildError> {
    let (value, factor) = (need(d, "l")?, temperature_factor(c, d, None, temperature(c, d)?));
    let all = Adjustable { what: Quantity::Inductance, value, factor, copies: multiplier(d)?, ac: None };
    let l = all.actual();
    if l.is_finite() {
        Ok(all)
    } else {
        Err(error(d, format!("the inductance is {l}")))
    }
}
