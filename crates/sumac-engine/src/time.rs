/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What two instants are.

/// Two times closer together than this part of the time itself are one instant, and no
/// step is shorter.
///
/// A step finds a capacitor's current from the difference of two voltages. Take 1 nF
/// across a ramp that began at 0: at time `t` the voltage is `s t`, stored to
/// `s t EPSILON / 2`, and the step `h` adds `s h`. So the current is known to about
/// `t EPSILON / h` of itself, whatever the capacitance and the slope, and at this floor
/// that is 1/4096: a quarter of the default `reltol`. In the family `sliver` 1024 is enough
/// and 512 is not. Edges of 1 ps are still told apart after a second.
pub const RESOLUTION: f64 = 4096.0 * f64::EPSILON;

/// Length of the instant at time `t`.
pub fn instant(t: f64) -> f64 {
    RESOLUTION * t
}
