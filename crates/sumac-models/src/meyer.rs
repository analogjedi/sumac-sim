/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The capacitances that J. E. Meyer gave the gate (RCA Review 32, 1971), which SPICE's levels 1 to 3
//! have: three functions of all voltages, and the derivatives of no charge.
//!
//! What flows into one of them from one point to another therefore depends on the way. It is taken
//! along the straight line between the two, by Simpson's rule: see
//! [`sumac_device::DeviceBatch::counts_along`]. The capacitances are those of `DEVqmeyer` in ngspice 47
//! (`src/spicelib/devices/devsup.c`: copyright 1990 Regents of the University of California, author
//! 1985 Thomas L. Quarles), restated; what they are there is half of what they are here.

use sumac_num::{Dual, Lane, LaneWith};

/// From this drain voltage on, at least, the channel counts as saturated, volts. Without it the
/// capacitances have a pole where the channel turns on.
const LEAST_SATURATION: f64 = 0.025;

/// Pieces of a way with a corner of a capacitance on it. The first step after the edge of a clock often is one, and
/// may be so long that Simpson's three points see a transistor at its ends that turned off in the first tenth. In a charge
/// pump at `reltol=1e-4` the current of the supply was 4 % off with 2 pieces, 0.03 % with 4 and 0.02 % with 8.
const PIECES: usize = 8;

/// Those from the gate to source, drain and body, for a transistor with the gate `vgst` above the
/// threshold and a channel that is saturated from `vdsat` on. Source and drain are those that act as such: `vds` is not
/// negative.
#[inline(always)]
pub(crate) fn capacitances<L: LaneWith<Dual<L, V>>, const V: usize>(
    vgst: Dual<L, V>,
    vds: Dual<L, V>,
    vdsat: Dual<L, V>,
    phi: L,
    cox: L,
) -> [Dual<L, V>; 3] {
    let k = L::splat;
    let constant = Dual::<L, V>::constant;
    let zero = constant(k(0.0));
    let on = vgst.v.is_gt(k(0.0));
    let depleting = vgst.v.is_gt(phi * -0.5);
    // The body sees the gate as far as no channel shields it.
    let depleted = Dual::select(vgst.v.is_le(-phi), constant(cox), -(vgst * (cox / phi)));
    let body = Dual::select(on, zero, depleted);

    let full = cox * (2.0 / 3.0);
    let channel = Dual::select(on, constant(full), vgst * (cox / (phi * 0.75)) + full);
    let channel = Dual::select(depleting, channel, zero);
    // Source and drain share the channel, the drain up to saturation.
    let vdsat = Dual::select(vdsat.v.is_gt(k(LEAST_SATURATION)), vdsat, constant(k(LEAST_SATURATION)));
    let saturated = vds.v.is_ge(vdsat.v);
    let whole = Dual::select(saturated, vdsat, vdsat * k(2.0) - vds);
    let part = |x: Dual<L, V>| channel * (constant(k(1.0)) - (x / whole).sq());
    let source = Dual::select(saturated, channel, part(vdsat - vds));
    let drain = Dual::select(saturated, zero, part(vdsat));
    [source, drain, body]
}

/// The part of the characteristics that a point is in: a number for each. Between two of them the
/// capacitances have a corner.
#[inline(always)]
pub(crate) fn region<L: Lane>(vgst: L, vds: L, vdsat: L, forward: L::Mask, phi: L) -> L {
    let k = L::splat(1.0);
    let one = |holds: L::Mask, weight: f64| L::select(holds, k * weight, k * 0.0);
    let saturated = vds.is_ge(vdsat.max(k * LEAST_SATURATION));
    let gate = one(vgst.is_gt(-phi), 1.0) + one(vgst.is_gt(phi * -0.5), 1.0) + one(vgst.is_gt(k * 0.0), 1.0);
    gate + one(vdsat.is_gt(k * LEAST_SATURATION), 1.0) + one(saturated, 8.0) + one(forward, 16.0)
}

/// What `B` branches with the capacitances `c` take up while the voltages go straight from `from`
/// to `v`, with exact slopes. `across` picks the voltages of the branches, and `bends` says whether
/// the capacitances have a corner on the way: see [`region`].
///
/// Simpson's rule over three points, and over [`PIECES`] pieces where there is a corner. Written so that without
/// a way it has the capacitances of the point, to the last bit.
#[inline(always)]
pub(crate) fn taken<L: Lane, const V: usize, const B: usize>(
    v: [Dual<L, V>; V],
    from: [L; V],
    c: impl Fn([Dual<L, V>; V]) -> [Dual<L, V>; B],
    across: impl Fn([Dual<L, V>; V]) -> [Dual<L, V>; B],
    bends: L::Mask,
) -> [Dual<L, V>; B] {
    let start = from.map(Dual::constant);
    let (here, there) = (c(v), c(start));
    let mean = |pieces: usize| {
        let share = 1.0 / (3 * pieces) as f64;
        let mut mean: [Dual<L, V>; B] = std::array::from_fn(|b| here[b] + (there[b] - here[b]) * L::splat(share));
        for k in 1..pieces {
            let back = L::splat(k as f64 / pieces as f64);
            let between = c(std::array::from_fn(|n| v[n] + (start[n] - v[n]) * back));
            let weight = L::splat(share * if k % 2 == 1 { 4.0 } else { 2.0 });
            for b in 0..B {
                mean[b] = mean[b] + (between[b] - here[b]) * weight;
            }
        }
        mean
    };
    let mean = L::cond(bends, || mean(PIECES), || mean(2));
    let (u, u0) = (across(v), across(start));
    std::array::from_fn(|b| mean[b] * (u[b] - u0[b]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A long step over the turn-off of a transistor with its drain on the gate: what the gate gives to
    /// the source is known from the piecewise linear capacitance, and three points miss it by half.
    #[test]
    fn a_way_over_a_corner() {
        let (phi, cox) = (0.65, 60e-15);
        let across = |v: [Dual<f64, 1>; 1]| [v[0]];
        let source = |v: [Dual<f64, 1>; 1]| [capacitances(v[0], Dual::constant(5.0), v[0], phi, cox)[0]];
        let taken = |from: f64, to: f64, bends: bool| taken([Dual::input(to, 0)], [from], source, across, bends)[0];
        // Full down to 0, then falling to nothing at -phi / 2.
        let charge = |to: f64| if to > 0.0 { 2.0 / 3.0 * cox * to } else { 0.0 };
        let whole = charge(0.1) + 2.0 / 3.0 * cox * phi / 4.0;
        let (there, back) = (taken(0.1, -2.5, true), taken(-2.5, 0.1, true));
        assert!((-there.v / whole - 1.0).abs() < 0.1 && (back.v / whole - 1.0).abs() < 0.1, "{there:?} {whole:e}");
        assert!(taken(0.1, -2.5, false).v < -1.5 * whole, "three points would do");
        let place = |to: f64| region(to, 5.0, to, true, phi);
        assert!(place(0.1) != place(-2.5) && place(0.1) == place(4.0) && place(0.1) != place(6.0));
        // Without a way the capacitance of the point, in either case.
        for bends in [false, true] {
            assert_eq!(taken(0.3, 0.3, bends).d[0], source([Dual::constant(0.3)])[0].v);
        }
        // The slopes are those of what is taken.
        let by = (taken(0.1, -2.5 + 1e-4, true).v - taken(0.1, -2.5 - 1e-4, true).v) / 2e-4;
        assert!((there.d[0] - by).abs() < 1e-6 * cox, "{} {by}", there.d[0]);
    }
}
