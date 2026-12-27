/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Physical constants that both the reader of netlists and the models of devices need, with
//! the values that ngspice 47 uses (CODATA 2014).

/// Elementary charge, coulombs.
pub const Q: f64 = 1.6021766208e-19;
/// Boltzmann's constant, joules per kelvin.
pub const K: f64 = 1.38064852e-23;
/// Zero Celsius in kelvin.
pub const CELSIUS: f64 = 273.15;
