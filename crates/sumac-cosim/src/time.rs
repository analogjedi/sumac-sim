/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Digital time: whole femtoseconds.

/// Time in femtoseconds. Whole numbers, so that "at the same moment" is an
/// exact statement.
pub type Tick = u64;
/// A time that never comes.
pub const NEVER: Tick = u64::MAX;

const PER_SECOND: f64 = 1e15;
/// Latest time a co-simulation may reach. Up to 8 s, neighbouring femtoseconds
/// are different numbers when written in seconds in double precision; beyond,
/// events would merge or change places.
pub const LATEST: Tick = 8_000_000_000_000_000;

/// The time in seconds. Dividing, rather than multiplying by 1e-15, gives the
/// same number as writing the time in decimal: tick 1000000 is exactly `1e-9`.
pub fn seconds(t: Tick) -> f64 {
    if t == NEVER {
        f64::INFINITY
    } else {
        t as f64 / PER_SECOND
    }
}

/// The tick nearest to `t` seconds. Undoes [`seconds`] exactly.
pub fn tick_at(t: f64) -> Tick {
    // Multiplying may miss by one or two if the time is long.
    let guess = (t * PER_SECOND).round() as Tick;
    let miss = |k: &Tick| (seconds(*k) - t).abs();
    let near = guess.saturating_sub(2)..=guess.saturating_add(2);
    near.min_by(|a, b| miss(a).total_cmp(&miss(b))).unwrap_or(guess)
}

/// The time as a designer would write it, such as `12.500003 ns`. Exact.
pub fn show(t: Tick) -> String {
    let units = [(1, "fs"), (1_000, "ps"), (1_000_000, "ns"), (1_000_000_000, "us"), (1_000_000_000_000, "ms")];
    if t == NEVER {
        return "never".into();
    }
    if t == 0 {
        return "0".into();
    }
    let &(size, name) = units.iter().rev().find(|u| t >= u.0).unwrap_or(&units[0]);
    let digits = (size as f64).log10().round() as usize;
    let fraction = format!("{:0digits$}", t % size);
    let fraction = fraction.trim_end_matches('0');
    if fraction.is_empty() || size == 1 {
        format!("{} {name}", t / size)
    } else {
        format!("{}.{fraction} {name}", t / size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_survive_the_way_to_seconds_and_back() {
        let mut k: Tick = 0;
        while k < LATEST {
            for d in 0..200 {
                let t = (k + d * 7919).min(LATEST);
                assert_eq!(tick_at(seconds(t)), t);
                assert!(seconds(t + 1) > seconds(t), "ticks {t} and {} are the same time", t + 1);
            }
            k = k * 5 / 4 + 1;
        }
    }

    #[test]
    fn a_time_between_ticks_belongs_to_the_nearer_one() {
        for t in [0u64, 1, 999, 1_000_000, 123_456_789_012, 1_000_000_000_000_001] {
            let (a, b) = (seconds(t), seconds(t + 1));
            assert_eq!(tick_at(a + 0.3 * (b - a)), t);
            assert_eq!(tick_at(a + 0.8 * (b - a)), t + 1);
        }
        // In double precision, three times 1 ns is a little more than 3 ns, and
        // three times 1.1 ns a little less than 3.3 ns.
        let three = std::hint::black_box(3.0);
        let (more, less) = (three * 1e-9, three * 1.1e-9);
        assert!(more > 3e-9 && less < 3.3e-9);
        assert_eq!((tick_at(more), tick_at(less)), (3_000_000, 3_300_000));
    }

    #[test]
    fn decimal_times_are_what_they_look_like() {
        for (t, s) in [(1_000_000, 1e-9), (2_500_000, 2.5e-9), (1, 1e-15), (100, 1e-13), (3_300_000_000_000, 3.3e-3)] {
            assert_eq!(seconds(t), s);
            assert_eq!(tick_at(s), t);
        }
    }

    #[test]
    fn times_are_shown_exactly() {
        for (t, text) in [
            (0, "0"),
            (7, "7 fs"),
            (1_000, "1 ps"),
            (1_020, "1.02 ps"),
            (12_500_003, "12.500003 ns"),
            (3_000_000_000_001, "3.000000000001 ms"),
            (NEVER, "never"),
        ] {
            assert_eq!(show(t), text);
        }
    }
}
