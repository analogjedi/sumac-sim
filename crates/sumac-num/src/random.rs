/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Random numbers that depend on where they are used, not on what was drawn before.
//!
//! A number belongs to a key, and a key is made of a seed, of names and of numbers. So the
//! same input gives the same numbers on every machine, with any number of threads and in any
//! order, and another thing that also draws changes nothing.

use crate::math;

/// Scrambles `x` so that close inputs give unrelated outputs (SplitMix64).
fn scramble(x: u64) -> u64 {
    let x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// Extends a key by a name.
pub fn key(parent: u64, name: &str) -> u64 {
    // FNV-1a, which is the same on every machine.
    let h = name.bytes().fold(0xcbf2_9ce4_8422_2325, |h: u64, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3));
    number_key(parent, h)
}

/// Extends a key by a number.
pub fn number_key(parent: u64, n: u64) -> u64 {
    scramble(scramble(parent) ^ n)
}

/// The `k`th number between -1 and 1 that belongs to `key`.
pub fn symmetric(key: u64, k: u64) -> f64 {
    // The half makes both signs equally likely and leaves out -1, 0 and 1. With
    // one bit less than a mantissa has, nothing is rounded.
    let u = (number_key(key, k) >> 12) as f64 + 0.5;
    u * (1.0 / (1u64 << 51) as f64) - 1.0
}

/// A normally distributed number (Marsaglia's polar method). Uses our own
/// logarithm, so that all platforms agree to the last bit.
pub fn normal(key: u64) -> f64 {
    let mut k = 0;
    loop {
        let (a, b) = (symmetric(key, k), symmetric(key, k + 1));
        let s = a * a + b * b;
        if s < 1.0 {
            return a * (-2.0 * math::ln(s) / s).sqrt();
        }
        k += 2;
    }
}

/// A number between 0 and 1, neither of them, that belongs to `key`.
pub fn uniform(key: u64) -> f64 {
    // Exact: the other one is a multiple of 2^-52 with room for the sum.
    0.5 * (1.0 + symmetric(key, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_belong_to_their_keys() {
        // What earlier versions drew has to stay as it is.
        let k = key(1, "x1");
        assert_eq!((symmetric(k, 0), normal(k)), (-0.708022365722756, -0.44734364157092077));
        assert_eq!(uniform(k), 0.5 * (1.0 + symmetric(k, 0)));
        assert_ne!(key(key(1, "a"), "b"), key(key(1, "b"), "a"));
        assert_ne!(number_key(k, 1), number_key(k, 2));
    }

    #[test]
    fn uniform_numbers_fill_their_range() {
        let x: Vec<f64> = (0..100_000).map(|k| uniform(number_key(7, k))).collect();
        assert!(x.iter().all(|&u| u > 0.0 && u < 1.0));
        for tenth in 0..10 {
            let n = x.iter().filter(|&&u| (u * 10.0) as usize == tenth).count();
            assert!((9600..10400).contains(&n), "{n} of 100000 in tenth {tenth}");
        }
    }
}
