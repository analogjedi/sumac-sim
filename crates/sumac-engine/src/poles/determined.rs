/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! How far off a listed frequency may be: whether the equations determine it at all.
//!
//! Where `m` natural frequencies lie in one place `p` the determinant goes like `(s - p)^m`. A fifth of
//! `p` away from twenty of them it is 1e-14 of its scale, so every `s` in that disc solves the equations
//! to rounding, and a dense matrix scatters the twenty over it. That each of them solves the equations
//! says nothing then, nor does the determinant far away, where scattered and true ones give the same.
//!
//! What does say something is the determinant at the places themselves. Let `P` be the determinant over
//! its leading coefficient, `z_i` any distinct places, as many as there are frequencies, and
//!
//! ```text
//! W_i = P(z_i) / product of (z_i - z_j) over all j but i
//! ```
//!
//! the corrections of K. Weierstrass. Then `P(s) = (1 + sum of W_j / (s - z_j)) * product of (s - z_j)`,
//! so at a true frequency the sum is -1. One whose nearest place is `z_i`, at a distance `t`, is at least
//! `t` and at least `|z_i - z_j| / 2` away from every other `z_j`, therefore
//!
//! ```text
//! 1 <= sum of |W_j| / max(t, |z_i - z_j| / 2)
//! ```
//!
//! and the `t` at which both sides are equal is how far off `z_i` may be. For places on a circle around
//! an `m`-fold frequency that is the radius of the circle, and for one that is alone it is `|W_i|`.
//! Rounding of the determinant is in `W` like any other error, so what it hides counts as unknown.
//!
//! This holds for the true ones: each has a listed one that near. Of several that lie together another listed
//! one may be a little farther from all the true ones, and [`MARGIN`] is for that.

use crate::rest::Around;
use crate::{Cancel, Error};
use sumac_num::{math, real, C64};
use std::f64::consts::TAU;

/// Places closer to each other than the first number, a part of their size, are spread over a circle, of
/// this radius at least: equal ones have no product of distances. The second is whether pivots may serve for
/// more than one place, which saves most of the work and some digits now and then.
///
/// Any choice of places is a proof for itself, so the first that says that all are known is enough. 1e-7 is
/// for frequencies that depend on each other, of which rounding hides 1e-8 and more. 1e-4 is for the slow ones
/// of ten nodes with 1e-12 S to ground behind 1e-2 S, each of them known to 1e-6 and no better. The smaller ones
/// are for hundreds that do not depend on each other and differ by little, as in an array of like cells: one
/// circle might hold them all.
const TRIES: [(f64, bool); 5] = [(1e-7, true), (1e-4, false), (1e-7, false), (1e-10, false), (1e-13, false)];
/// Pivots serve for places that differ in size by less than this factor.
const ALIKE: f64 = 2.0;
/// How far beside a frequency the determinant is taken where it is exactly zero, in parts of its size. How
/// close is close enough for zero depends on what else is at a node: 1e-12 S beside 1e-2 S are known to 1e-6.
const BESIDE: [f64; 6] = [1e-12, 1e-10, 1e-8, 1e-6, 1e-5, 1e-4];
/// How far off a frequency may be is looked for between these parts of its size, in so many halvings.
const WITHIN: [f64; 2] = [1e-20, 1e10];
const HALVINGS: usize = 50;
/// What is found is taken so many times. In 19,000 chains of stages without this factor the true error was up to
/// 1.2 times the estimate, and 1.28 times in chains that were sought out for it: one or two frequencies at the edge
/// of a cluster.
const MARGIN: f64 = 1.3;

/// A frequency that is not known well enough.
pub(super) struct Unknown {
    /// The middle of those that cannot be told apart from it, and how many they are.
    pub around: C64,
    pub together: usize,
    /// How far off it may be, as a part of its size.
    pub by: f64,
}

/// The place `k` of `n` on a circle, none of them on the real axis.
fn on_circle(middle: C64, radius: f64, k: usize, n: usize) -> C64 {
    let angle = TAU * (k as f64 + 0.25) / n as f64;
    middle + C64::new(radius * real::cos(angle), radius * real::sin(angle))
}

/// The same places with those that are as good as equal spread over a circle.
fn apart(listed: &[C64], spread: f64) -> Vec<C64> {
    let mut places = listed.to_vec();
    let mut is_done = vec![false; listed.len()];
    for first in 0..listed.len() {
        if is_done[first] {
            continue;
        }
        is_done[first] = true;
        let mut group = vec![first];
        let mut next = 0;
        while let Some(&i) = group.get(next) {
            next += 1;
            for j in 0..listed.len() {
                if !is_done[j] && (listed[i] - listed[j]).abs() <= spread * listed[i].abs() {
                    is_done[j] = true;
                    group.push(j);
                }
            }
        }
        if group.len() > 1 {
            let middle = mean(group.iter().map(|&i| listed[i]));
            let widest = group.iter().map(|&i| (listed[i] - middle).abs()).fold(0.0, math::max);
            // From closer the group does not look like one place, and the more there are the less.
            let radius = math::max(widest * (group.len() as f64).sqrt(), spread * middle.abs());
            group.iter().enumerate().for_each(|(k, &i)| places[i] = on_circle(middle, radius, k, group.len()));
        }
    }
    places
}

fn mean(all: impl ExactSizeIterator<Item = C64>) -> C64 {
    let part = 1.0 / all.len() as f64;
    all.fold(C64::ZERO, |sum, s| sum + s) * part
}

/// The corrections at some places.
struct Corrections {
    places: Vec<C64>,
    sizes: Vec<f64>,
}

impl Corrections {
    /// `listed` are all frequencies but those that are exactly zero, of which there are `still`, and `far` is
    /// a place away from all of them. See [`TRIES`] for the rest.
    fn new(place: &mut Around, listed: &[C64], still: usize, far: C64, (spread, again): (f64, bool), cancel: &Cancel) -> Result<Corrections, Error> {
        let mut places = apart(listed, spread);
        let product = |s: C64, places: &[C64], but: usize| {
            let others = places.iter().enumerate().filter(|o| o.0 != but).map(|(_, z)| real::ln((s - *z).abs()));
            others.sum::<f64>() + if still > 0 { still as f64 * real::ln(s.abs()) } else { 0.0 }
        };
        // The logarithm of the leading coefficient. Without it nothing is known.
        let leading = place.size(far).map_or(f64::NEG_INFINITY, |size| size - product(far, &places, usize::MAX));
        let mut last = 0.0;
        let mut size_at = |s: C64| {
            let is_near = s.abs() < ALIKE * last && last < ALIKE * s.abs();
            if again && is_near {
                return place.size_again(s);
            }
            last = s.abs();
            place.size(s)
        };
        let mut sizes: Vec<f64> = Vec::with_capacity(places.len());
        for i in 0..places.len() {
            cancel.check()?;
            // The other one of a pair has the same.
            if i > 0 && listed[i] == listed[i - 1].conj() && places[i] == listed[i] {
                places[i] = places[i - 1].conj();
                sizes.push(sizes[i - 1]);
                continue;
            }
            // Where a pivot is exactly zero there is no determinant. Any other place beside it serves as well.
            let size = size_at(places[i]).or_else(|| {
                let s = places[i];
                BESIDE.iter().find_map(|part| {
                    places[i] = s * (1.0 + part);
                    size_at(places[i])
                })
            });
            sizes.push(size.map_or(f64::INFINITY, |size| real::exp(size - leading - product(places[i], &places, i))));
        }
        Ok(Corrections { places, sizes })
    }

    /// Whether a true frequency may be as far as `t` away from place `i`, its nearest.
    fn allow(&self, i: usize, t: f64) -> bool {
        let z = self.places[i];
        let sum: f64 = self.places.iter().zip(&self.sizes).map(|(o, w)| w / math::max(t, 0.5 * (z - *o).abs())).sum();
        // Nor is anything known from what is no number.
        !(sum < 1.0)
    }

    /// How far a true frequency may be away from place `i`.
    fn reach(&self, i: usize) -> f64 {
        let size = self.places[i].abs();
        let (mut from, mut to) = WITHIN.map(|part| real::ln(part * size)).into();
        for _ in 0..HALVINGS {
            let middle = 0.5 * (from + to);
            *(if self.allow(i, real::exp(middle)) { &mut from } else { &mut to }) = middle;
        }
        real::exp(to)
    }
}

/// The frequency that is known worst, if that is worse than to the part `limit` of its size. `found` are all
/// of them, and `far` is a place away from them.
pub(super) fn worst(place: &mut Around, found: &[C64], far: C64, limit: f64, cancel: &Cancel) -> Result<Option<Unknown>, Error> {
    let listed: Vec<C64> = found.iter().copied().filter(|s| *s != C64::ZERO).collect();
    let mut least: Option<Unknown> = None;
    for how in TRIES {
        let w = Corrections::new(place, &listed, found.len() - listed.len(), far, how, cancel)?;
        let mut worst: Option<(usize, f64)> = None;
        for (i, s) in listed.iter().enumerate() {
            if w.allow(i, limit / MARGIN * s.abs()) {
                let by = MARGIN * w.reach(i) / s.abs();
                worst = worst.filter(|w| w.1 >= by).or(Some((i, by)));
            }
        }
        let Some((i, by)) = worst else { return Ok(None) };
        if least.as_ref().is_none_or(|l| by < l.by) {
            // Across the circle over which they are scattered, and some room.
            let across = math::min(3.0 / MARGIN * by, 1.0) * listed[i].abs();
            let near: Vec<C64> = listed.iter().copied().filter(|s| (*s - listed[i]).abs() <= across).collect();
            least = Some(Unknown { around: mean(near.iter().copied()), together: near.len(), by });
        }
    }
    Ok(least)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sumac_sparse::Pattern;

    /// How far off `listed` may be for stages with these poles, each driven by the one before it, or none
    /// known worse than `limit`.
    fn off(poles: &[f64], listed: &[C64], limit: f64) -> Option<Unknown> {
        let mut places = Vec::new();
        let mut values = Vec::new();
        for (k, p) in poles.iter().enumerate() {
            places.push((k as u32, k as u32));
            values.push((p.abs(), 1.0));
            if k > 0 {
                places.push((k as u32, k as u32 - 1));
                values.push((-10.0 * p.abs(), 0.0));
            }
        }
        let (pattern, at) = Pattern::from_entries(poles.len(), &places);
        let (mut g, mut c) = (vec![0.0; pattern.nnz()], vec![0.0; pattern.nnz()]);
        for (&k, v) in at.iter().zip(&values) {
            (g[k as usize], c[k as usize]) = *v;
        }
        let far = C64::new(600.0, 800.0);
        worst(&mut Around::new(&pattern, &g, &c), listed, far, limit, &Cancel::new()).unwrap()
    }

    fn real(all: &[f64]) -> Vec<C64> {
        all.iter().map(|&s| C64::from(s)).collect()
    }

    #[test]
    fn what_is_listed_right_is_known() {
        assert!(off(&[1.0, 2.0, 30.0], &real(&[-1.0, -2.0, -30.0]), 1e-9).is_none());
        // Equal ones, and an array of nearly equal ones that a circle of 1e-7 would hold.
        assert!(off(&[1.0; 20], &real(&[-1.0; 20]), 2e-7).is_none());
        let many: Vec<f64> = (0..200).map(|k| 1.0 + 5e-8 * k as f64).collect();
        assert!(off(&many, &real(&many.iter().map(|s| -s).collect::<Vec<_>>()), 1e-3).is_none());
    }

    /// Places on a circle around equal poles, as a dense matrix scatters them: the radius comes back.
    #[test]
    fn scattered_places_are_as_far_off_as_they_are() {
        for (n, radius) in [(3, 1e-5), (8, 0.02), (20, 0.2)] {
            let listed: Vec<C64> = (0..n).map(|k| on_circle(C64::from(-1.0), radius, k, n)).collect();
            let Some(found) = off(&vec![1.0; n], &listed, 1e-6) else { panic!("{n} at {radius}") };
            assert!(found.by > 0.8 * radius && found.by < 2.0 * radius && found.together == n, "{n}: {} instead of {radius}", found.by);
            assert!((found.around + C64::ONE).abs() < 1e-9, "{:?}", found.around);
        }
    }

    #[test]
    fn a_single_wrong_one_is_seen_and_how_far_off_it_is() {
        let Some(found) = off(&[1.0, 2.0, 30.0], &real(&[-1.0, -2.02, -30.0]), 1e-3) else { panic!("2.02 is not 2") };
        assert!((found.by - 0.01 * MARGIN).abs() < 5e-4 && found.together == 1 && found.around == C64::from(-2.02), "{}", found.by);
    }
}
