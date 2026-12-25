/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Monte Carlo functions.
//!
//! A random number here depends only on the seed and on where it is used: the
//! instance, the element or parameter, and which of the random functions in its
//! expression it is. It does not depend on what was drawn before. So a run can
//! be repeated, adding a device to a circuit does not change the others, and the
//! work may be split in any way.

use sumac_num::math;

/// The random functions of HSPICE. `gauss` and `agauss` draw from a normal
/// distribution, `unif` and `aunif` from a uniform one, `limit` from two values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Law {
    /// `agauss(nominal, abs, sigma)`: standard deviation `abs / sigma`.
    Agauss,
    /// `gauss(nominal, rel, sigma)`: standard deviation `nominal * rel / sigma`.
    Gauss,
    /// `aunif(nominal, abs)`: within `abs` of the nominal value.
    Aunif,
    /// `unif(nominal, rel)`: within `nominal * rel` of the nominal value.
    Unif,
    /// `limit(nominal, abs)`: `abs` above or below the nominal value.
    Limit,
}

impl Law {
    /// Smallest and largest number of arguments.
    pub fn arity(self) -> (usize, usize) {
        match self {
            Law::Agauss | Law::Gauss => (2, 3),
            Law::Aunif | Law::Unif | Law::Limit => (2, 2),
        }
    }

    /// The random value that belongs to `key`.
    pub fn draw(self, args: &[f64], key: u64) -> f64 {
        let nominal = args[0];
        let spread = |width: f64| {
            let sigma = args.get(2).copied().unwrap_or(1.0);
            // As in ngspice, a spread that makes no sense means none.
            if width > 0.0 && sigma > 0.0 {
                width / sigma * normal(key)
            } else {
                0.0
            }
        };
        nominal
            + match self {
                Law::Agauss => spread(args[1]),
                Law::Gauss if args[1] > 0.0 => spread(1.0) * nominal * args[1],
                Law::Gauss => 0.0,
                Law::Aunif => args[1] * symmetric(key, 0),
                Law::Unif => nominal * args[1] * symmetric(key, 0),
                Law::Limit => args[1].copysign(symmetric(key, 0)),
            }
    }
}

/// Scrambles `x` so that close inputs give unrelated outputs (SplitMix64).
fn scramble(x: u64) -> u64 {
    let x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// Extends a key by a name.
pub(crate) fn key(parent: u64, name: &str) -> u64 {
    // FNV-1a, which is the same on every machine.
    let h = name.bytes().fold(0xcbf2_9ce4_8422_2325, |h: u64, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3));
    number_key(parent, h)
}

/// Extends a key by a number.
pub(crate) fn number_key(parent: u64, n: u64) -> u64 {
    scramble(scramble(parent) ^ n)
}

/// The `k`th number between -1 and 1 that belongs to `key`.
fn symmetric(key: u64, k: u64) -> f64 {
    // The half makes both signs equally likely and leaves out -1, 0 and 1. With
    // one bit less than a mantissa has, nothing is rounded.
    let u = (number_key(key, k) >> 12) as f64 + 0.5;
    u * (1.0 / (1u64 << 51) as f64) - 1.0
}

/// A normally distributed number (Marsaglia's polar method). Uses our own
/// logarithm, so that all platforms agree to the last bit.
fn normal(key: u64) -> f64 {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(law: Law, args: &[f64]) -> Vec<f64> {
        (0..100_000).map(|k| law.draw(args, key(7, &k.to_string()))).collect()
    }
    fn mean_and_deviation(x: &[f64]) -> (f64, f64) {
        let mean = x.iter().sum::<f64>() / x.len() as f64;
        (mean, (x.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / x.len() as f64).sqrt())
    }

    #[test]
    fn distributions() {
        let near = |a: f64, b: f64, by: f64| assert!((a - b).abs() < by, "{a} is not {b}");
        // With 100,000 samples the mean is good to 0.003 deviations.
        for (law, args, mean, deviation) in [
            (Law::Agauss, vec![5.0, 6.0, 3.0], 5.0, 2.0),
            (Law::Agauss, vec![5.0, 2.0], 5.0, 2.0),
            (Law::Gauss, vec![10.0, 0.3, 3.0], 10.0, 1.0),
            (Law::Aunif, vec![1.0, 3f64.sqrt()], 1.0, 1.0),
            (Law::Unif, vec![2.0, 3f64.sqrt()], 2.0, 2.0),
            (Law::Limit, vec![2.0, 0.5], 2.0, 0.5),
        ] {
            let (m, d) = mean_and_deviation(&sample(law, &args));
            near(m, mean, 0.015 * deviation);
            near(d, deviation, 0.015 * deviation);
        }
        // The tails are those of a normal distribution.
        let x = sample(Law::Agauss, &[0.0, 1.0, 1.0]);
        let beyond = |s: f64| x.iter().filter(|v| v.abs() > s).count() as f64 / x.len() as f64;
        near(beyond(1.0), 0.3173, 0.005);
        near(beyond(2.0), 0.0455, 0.002);
        near(beyond(3.0), 0.0027, 0.0006);
        assert!(sample(Law::Limit, &[2.0, 0.5]).iter().all(|&v| v == 1.5 || v == 2.5));
        assert!(sample(Law::Aunif, &[0.0, 1.0]).iter().all(|&v| v.abs() < 1.0));
    }

    #[test]
    fn no_spread_gives_the_nominal_value() {
        for args in [[3.0, 0.0, 1.0], [3.0, 1.0, 0.0], [3.0, -1.0, 1.0], [3.0, 1.0, -1.0]] {
            assert_eq!(Law::Agauss.draw(&args, 1), 3.0);
            assert_eq!(Law::Gauss.draw(&args, 1), 3.0);
        }
    }

    #[test]
    fn values_never_change() {
        // Results of earlier runs have to stay reproducible.
        for (seed, name, uniform, normal) in [
            (1, "x1", -0.708022365722756, -0.44734364157092077),
            (2, "x1", 0.1399637933340545, 0.2509790551942002),
            (1, "x2", 0.4182137358714326, 0.7541618862924145),
        ] {
            let k = key(seed, name);
            assert_eq!(Law::Aunif.draw(&[0.0, 1.0], k), uniform);
            let x = Law::Agauss.draw(&[0.0, 1.0, 1.0], k);
            // The logarithm of the program that made these numbers may differ
            // in the last bit.
            assert!((x - normal).abs() < 1e-15, "{x} is not {normal}");
        }
        assert_ne!(key(key(1, "a"), "b"), key(key(1, "b"), "a"));
    }
}
