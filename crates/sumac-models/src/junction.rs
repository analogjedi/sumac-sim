/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The p-n junction: what diodes and bipolar transistors have in common.

use crate::card::constants::{K, Q, REFERENCE};
use crate::compact::{parameters, BranchNoise, Flow};
use sumac_device::junction_noise;
use sumac_num::{math, Dual, Lane, LaneWith, MaskOps};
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
    /// begins.
    pub fn new(c: f64, potential: f64, m: f64, fc: f64) -> Result<Self, String> {
        for (what, value, ok) in [
            ("a capacitance", c, c >= 0.0),
            // Without capacitance the potential shapes no charge, and its
            // temperature dependence may well have taken it below zero.
            ("a built-in potential", potential, potential > 0.0 || c == 0.0),
            ("a grading coefficient", m, (0.0..1.0).contains(&m)),
            ("a limit fc", fc, (0.0..1.0).contains(&fc)),
        ] {
            if !ok || value.is_infinite() {
                return Err(format!("a junction has {what} of {value}"));
            }
        }
        let limit = fc * potential;
        let limit_c = (1.0 - fc).powf(-m);
        Ok(Depletion {
            c,
            potential,
            m,
            limit,
            limit_charge: potential * (1.0 - (1.0 - fc).powf(1.0 - m)) / (1.0 - m),
            limit_c,
            limit_slope: limit_c * m / (potential * (1.0 - fc)),
        })
    }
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
        -2.0 * thermal_voltage(t) * (1.5 * (t / REFERENCE).ln() + Q * arg)
    };
    let at_reference = (potential - shift(tnom)) / (tnom / REFERENCE);
    let factor =
        |t: f64, potential: f64| 1.0 + m * (400e-6 * (t - REFERENCE) - (potential - at_reference) / at_reference);
    let moved = shift(t) + t / REFERENCE * at_reference;
    (moved, c / factor(tnom, potential) * factor(t, moved))
}

/// Voltage at which the junction's characteristic bends most sharply. Newton's
/// method starts here, and is slowed down above.
pub(crate) fn critical_voltage(is: f64, vte: f64) -> f64 {
    vte * (vte / (SQRT_2 * is)).ln()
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
