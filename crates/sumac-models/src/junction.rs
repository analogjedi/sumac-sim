/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The p-n junction: what diodes and bipolar transistors have in common.

use crate::card::constants::{CELSIUS, K, Q, REFERENCE};
use crate::compact::{parameters, BranchNoise, Flow};
use sumac_device::junction_noise;
use sumac_num::{math, real, Dual, Lane, LaneWith, MaskOps};
use std::f64::consts::{E, SQRT_2};

/// `kT/q` in volts.
pub(crate) fn thermal_voltage(t: f64) -> f64 {
    K / Q * t
}

/// e^x, continued along its tangent above x = 230. A Newton iterate can ask for
/// any voltage, and an infinite current would spoil the whole solution.
#[inline(always)]
pub(crate) fn exp<L: Lane, const N: usize>(x: Dual<L, N>) -> Dual<L, N> {
    const MAX: f64 = 230.0;
    L::cond(
        x.v.is_gt(L::splat(MAX)),
        || {
            let top = L::splat(math::exp(MAX));
            x.chain(top * (x.v - MAX + 1.0), top)
        },
        || x.exp(),
    )
}

/// Current of an ideal junction in units of its saturation current:
/// `e^(v/vte) - 1`. Below `-3 vte` a cubic term replaces the exponential, so
/// that the slope does not vanish entirely.
#[inline(always)]
pub(crate) fn ideal<L: LaneWith<Dual<L, N>>, const N: usize>(v: Dual<L, N>, vte: L) -> Dual<L, N> {
    L::cond(
        v.v.is_lt(vte * -3.0),
        || {
            let a = vte * (3.0 / E) / v;
            -(a * a * a) - L::splat(1.0)
        },
        || exp(v / vte) - L::splat(1.0),
    )
}

parameters! {
    /// Charge of a depletion layer. Above a fraction `fc` of the built-in
    /// potential the capacitance continues as a straight line, because the
    /// formula has a pole at the potential itself.
    Depletion {
        /// Capacitance at zero bias, farads.
        c: L,
        /// Built-in potential, volts.
        potential: L,
        /// Grading coefficient.
        m: L,
        /// Where the straight line begins, volts.
        limit: L,
        /// Charge there, relative to `c`.
        limit_charge: L,
        /// Capacitance and its slope there, relative to `c`.
        limit_c: L,
        limit_slope: L,
    }
}

impl Depletion<f64> {
    /// `fc` is the fraction of the built-in potential where the straight line
    /// begins. The grading `m` is below 1.
    pub fn new(c: f64, potential: f64, m: f64, fc: f64) -> Result<Self, String> {
        // This order, so that of several faults the same one is told as ever.
        let layer = Self::graded(c, potential, m, fc);
        match layer {
            Ok(_) if m >= 1.0 => Err(format!("a junction has a grading coefficient of {m}")),
            _ => layer,
        }
    }

    /// The same for every grading but 1, where the charge is a logarithm: its formula divides by
    /// `1 - m`. Whoever calls this keeps the cards away from there.
    pub fn graded(c: f64, potential: f64, m: f64, fc: f64) -> Result<Self, String> {
        for (what, value, ok) in [
            ("a capacitance", c, c >= 0.0),
            // Without capacitance the potential shapes no charge, and its
            // temperature dependence may well have taken it below zero.
            ("a built-in potential", potential, potential > 0.0 || c == 0.0),
            ("a grading coefficient", m, m >= 0.0 && m != 1.0),
            ("a limit fc", fc, (0.0..1.0).contains(&fc)),
        ] {
            if !ok || value.is_infinite() {
                return Err(format!("a junction has {what} of {value}"));
            }
        }
        let limit = fc * potential;
        let limit_c = real::pow(1.0 - fc, -m);
        Ok(Depletion {
            c,
            potential,
            m,
            limit,
            limit_charge: potential * (1.0 - real::pow(1.0 - fc, 1.0 - m)) / (1.0 - m),
            limit_c,
            limit_slope: limit_c * m / (potential * (1.0 - fc)),
        })
    }

    /// See [`sumac_device::DeviceBatch::bend`]. The capacitance changes fastest, in
    /// proportion, where the straight line begins.
    pub fn bend(&self) -> f64 {
        if self.c > 0.0 && self.m > 0.0 {
            (self.potential - self.limit) / self.m
        } else {
            f64::INFINITY
        }
    }
}

/// The shortest of the voltages for which the device has a use.
pub(crate) fn shortest(volts: impl IntoIterator<Item = (bool, f64)>) -> f64 {
    volts.into_iter().filter(|v| v.0).fold(f64::INFINITY, |shortest, v| shortest.min(v.1))
}

impl<L: Lane> Depletion<L> {
    #[inline(always)]
    pub fn charge<const N: usize>(&self, v: Dual<L, N>) -> Dual<L, N> {
        L::cond(
            self.c.is_gt(L::splat(0.0)),
            || {
                L::cond(
                    v.v.is_lt(self.limit),
                    || {
                        let x = v.v / self.potential;
                        let a = L::splat(1.0) - x;
                        let relative = a.powf(-self.m);
                        // Close to 0 V hardly a digit of the difference is left, and 200 pF turn
                        // what is lost into picoamperes in a step of 1e-14 s: a series there.
                        let q = L::cond(
                            x.abs().is_lt(L::splat(1e-3)),
                            || {
                                let next = |n: f64, rest: L| L::splat(1.0) + x * (self.m + (n - 2.0)) * (1.0 / n) * rest;
                                v.v * next(2.0, next(3.0, next(4.0, next(5.0, L::splat(1.0)))))
                            },
                            || self.potential * (L::splat(1.0) - a * relative) / (L::splat(1.0) - self.m),
                        );
                        v.chain(self.c * q, self.c * relative)
                    },
                    || {
                        let d = v.v - self.limit;
                        let q = self.limit_charge + d * (self.limit_c + self.limit_slope * 0.5 * d);
                        v.chain(self.c * q, self.c * (self.limit_c + self.limit_slope * d))
                    },
                )
            },
            || Dual::constant(L::splat(0.0)),
        )
    }
}

/// Silicon's band gap in electron-volts, as SPICE has always computed it.
pub(crate) fn silicon_gap(t: f64) -> f64 {
    1.16 - 7.02e-4 * t * t / (t + 1108.0)
}

/// Built-in potential and zero-bias capacitance at temperature `t`, from their
/// values at `tnom` (both kelvin). `gap` is the band gap at a temperature.
pub(crate) fn at_temperature(
    t: f64,
    tnom: f64,
    gap: impl Fn(f64) -> f64,
    potential: f64,
    c: f64,
    m: f64,
) -> (f64, f64) {
    let shift = |t: f64| {
        let arg = 1.1150877 / (2.0 * K * REFERENCE) - gap(t) / (2.0 * K * t);
        -2.0 * thermal_voltage(t) * (1.5 * real::ln(t / REFERENCE) + Q * arg)
    };
    let at_reference = (potential - shift(tnom)) / (tnom / REFERENCE);
    let factor =
        |t: f64, potential: f64| 1.0 + m * (400e-6 * (t - REFERENCE) - (potential - at_reference) / at_reference);
    let moved = shift(t) + t / REFERENCE * at_reference;
    (moved, c / factor(tnom, potential) * factor(t, moved))
}

/// The lowest built-in potential that a temperature may lead to, volts. BSIM3 and BSIM4 hold
/// their junctions at the same value.
const LOWEST_POTENTIAL: f64 = 0.01;

/// The built-in potential to use at `t` kelvin, where the law of the temperature gives
/// `potential` and the card says `own` as its parameter `name`. The heat takes a shallow one
/// through zero, and the charge has no value from there on: ngspice goes on with NaN. It is
/// held above zero instead, and the first device of each model tells it.
pub(crate) fn hold(potential: f64, [model, name]: [&str; 2], own: f64, t: f64, warnings: &mut Vec<String>) -> f64 {
    if potential >= LOWEST_POTENTIAL || own < LOWEST_POTENTIAL || potential.is_nan() {
        return potential;
    }
    let message = format!(
        "model '{model}': the built-in potential {name} = {own} V becomes {potential:.4} V at {:.2} Celsius: the \
         junction's capacitance is computed with {LOWEST_POTENTIAL} V instead",
        t - CELSIUS
    );
    if !warnings.contains(&message) {
        warnings.push(message);
    }
    LOWEST_POTENTIAL
}

/// Voltage at which the junction's characteristic bends most sharply. Newton's
/// method starts here, and is slowed down above.
pub(crate) fn critical_voltage(is: f64, vte: f64) -> f64 {
    vte * real::ln(vte / (SQRT_2 * is))
}

/// Newton's method overshoots badly on an exponential. Above the critical
/// voltage, let a step of more than `2 vte` grow with its logarithm only.
#[inline(always)]
pub(crate) fn limit<L: Lane>(v: L, old: L, vte: L, critical: L) -> L {
    let from = old.max(L::splat(0.0));
    let step = (v - from) / vte;
    let far = v.is_gt(critical).and(step.is_gt(L::splat(2.0)));
    L::cond(far, || from + vte * ((step - 1.0).ln() + 2.0), || v)
}

/// Shot noise of the junction in a branch whose current is `flow`, with the controlling voltage
/// `input` across it.
pub(crate) fn noise<L: Lane, const V: usize>(
    branch: usize,
    flow: &Flow<L, V>,
    v: &[L; V],
    input: usize,
    four_kt: L,
    label: &'static str,
) -> BranchNoise<L> {
    let white = junction_noise(flow.i.v, flow.i.d[input], v[input], four_kt);
    BranchNoise { branch, white, flicker: L::splat(0.0), exponent: L::splat(1.0), label }
}

#[cfg(test)]
mod tests {
    use super::Depletion;
    use sumac_num::Dual;

    /// Next to 0 V the charge is the capacitance times the voltage, to the last digits. The
    /// first step of a run with `uic` divides it by 1e-14 s.
    #[test]
    fn a_charge_next_to_nothing_keeps_its_digits() {
        let (c, potential, m) = (200e-12, 0.8, 0.5);
        let layer = Depletion::<f64>::new(c, potential, m, 0.5).unwrap();
        let at = |v: f64| layer.charge(Dual::<f64, 1>::input(v, 0));
        for v in [1.5e-12, -1.5e-12, 1e-9, -1e-9] {
            let want = c * v * (1.0 + 0.5 * m * v / potential);
            assert!((at(v).v / want - 1.0).abs() < 1e-15, "{v} V: {:e} C instead of {want:e} C", at(v).v);
        }
        // Where the series ends, nothing jumps.
        for edge in [1e-3 * potential, -1e-3 * potential] {
            let (inside, outside) = (at(edge * (1.0 - 1e-9)), at(edge * (1.0 + 1e-9)));
            let grown = 2e-9 * edge * outside.d[0];
            assert!((outside.v - inside.v - grown).abs() < 1e-12 * outside.v.abs());
        }
    }
}
