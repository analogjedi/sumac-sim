/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Which couplings coils can have.

use crate::error;
use sumac_circuit::{Circuit, Device, DeviceId, Kind};
use sumac_device::BuildError;
use std::collections::BTreeMap;

/// The coupling of each coil with the others, and 1 with itself.
type Couplings = BTreeMap<DeviceId, BTreeMap<DeviceId, f64>>;

/// What rounding leaves of a 0 is far less than this, for a thousand coils as well.
const ROUNDING: f64 = 1e-12;
/// Coils of which much is left are eliminated first, or rounding would grow. In each round they may
/// have so much less.
const STEP: f64 = 0.1;

/// Refuses couplings that no coils can have. Each of them may be within -1 and 1 and the energy
/// of the field is negative for some currents all the same, which then grow without end: where
/// two pairs of three coils have 0.9, the third has 0.62 at least.
pub(crate) fn check(c: &Circuit, devs: &[DeviceId]) -> Result<(), BuildError> {
    let pairs: Vec<&Device> =
        devs.iter().map(|&id| &c.devices[id as usize]).filter(|d| d.kind == Kind::Mutual).collect();
    let among = |coils: &[DeviceId]| {
        let mut k: Couplings = coils.iter().map(|&a| (a, BTreeMap::from([(a, 1.0)]))).collect();
        for d in pairs.iter().filter(|d| d.controls.iter().all(|coil| coils.binary_search(coil).is_ok())) {
            for (a, b) in [(0, 1), (1, 0)] {
                let row = k.get_mut(&d.controls[a]).expect("one of the coils");
                *row.entry(d.controls[b]).or_insert(0.0) += d.params.get("k").expect("checked before");
            }
        }
        k
    };
    let mut coils: Vec<DeviceId> = pairs.iter().flat_map(|d| d.controls.iter().copied()).collect();
    coils.sort_unstable();
    coils.dedup();
    if possible(among(&coils)) {
        return Ok(());
    }
    // The fewest that cannot be together: without any one of them the others could.
    let mut some = coils.len();
    while some > 0 {
        let mut at = 0;
        while at < coils.len() {
            let fewer = [&coils[..at], &coils[(at + some).min(coils.len())..]].concat();
            if possible(among(&fewer)) {
                at += some;
            } else {
                coils = fewer;
            }
        }
        some /= 2;
    }
    let theirs: Vec<_> = pairs.iter().filter(|d| d.controls.iter().all(|coil| coils.contains(coil))).collect();
    let names: Vec<String> = coils.iter().map(|&id| format!("'{}'", c.devices[id as usize].name)).collect();
    // Often one was forgotten.
    let all = coils.len() * (coils.len() - 1) / 2;
    let missing = if theirs.len() < all { " (a pair without a coupling counts as 0)" } else { "" };
    Err(error(
        theirs[0],
        format!(
            "{} cannot be coupled like this: the energy of their field would be negative for some currents{missing}",
            names.join(", ")
        ),
    ))
}

/// Whether the energy is negative for no currents. One coil after the other is eliminated: its
/// current is the one for which the energy is least, whatever the others carry, and what is left
/// is the energy as it depends on the others alone.
fn possible(mut k: Couplings) -> bool {
    let mut least = 1.0;
    while least > ROUNDING {
        least *= STEP;
        for coil in k.keys().copied().collect::<Vec<_>>() {
            let own = k[&coil][&coil];
            if own < least {
                continue;
            }
            let row = k.remove(&coil).expect("one of the coils");
            for (a, x) in row.iter().filter(|(a, _)| **a != coil) {
                let other = k.get_mut(a).expect("coupled both ways");
                other.remove(&coil);
                for (b, y) in row.iter().filter(|(b, _)| **b != coil) {
                    *other.entry(*b).or_insert(0.0) -= x * y / own;
                }
            }
        }
    }
    // Next to nothing is left of these, so nothing can couple them.
    k.iter().all(|(a, row)| row.iter().all(|(b, x)| if a == b { *x >= -ROUNDING } else { x.abs() <= ROUNDING }))
}
