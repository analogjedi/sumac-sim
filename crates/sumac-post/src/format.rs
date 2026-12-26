/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Numbers as text, in the two ways ngspice writes them.

use sumac_num::real;

/// Digits after the point that `print` writes unless `numdgt` is set.
const DIGITS: usize = 6;

/// A number as `print` writes it: `1.264821e+00`. A negative one has a digit less, which keeps
/// the columns of a table in line: `-2.50000e-07`.
pub fn number(x: f64) -> String {
    digits(x, DIGITS)
}

/// The same with another number of digits after the point, as after `set numdgt=9`.
pub fn digits(x: f64, digits: usize) -> String {
    if !x.is_finite() {
        return if x.is_nan() { "nan" } else if x > 0.0 { "inf" } else { "-inf" }.to_string();
    }
    exponential(x, if x < 0.0 { digits.saturating_sub(1) } else { digits }, 'e')
}

/// A number as `echo $&v` writes it: at most six digits, `123457`, `1.5E-09`, `10`.
pub fn short(x: f64) -> String {
    if !x.is_finite() {
        return if x.is_nan() { "NAN" } else if x > 0.0 { "INF" } else { "-INF" }.to_string();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0" } else { "0" }.to_string();
    }
    let long = exponential(x, DIGITS - 1, 'E');
    let (mantissa, exponent) = long.split_once('E').expect("an exponent");
    let exponent: i32 = exponent.parse().expect("digits of an exponent");
    let trim = |s: &str| if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s.to_string() };
    // C's %G: the exponent is written when it is below -4 or the digits do not reach it.
    if (-4..DIGITS as i32).contains(&exponent) {
        trim(&format!("{x:.*}", (DIGITS as i32 - 1 - exponent) as usize))
    } else {
        format!("{}E{exponent:+03}", trim(mantissa))
    }
}

/// A number in the tables of this program, `-1.000000e-03`: seven digits, whatever its sign.
pub fn figure(x: f64) -> String {
    if x.is_finite() {
        exponential(x, DIGITS, 'e')
    } else {
        number(x)
    }
}

/// A quantity in a sentence: `4 ms`, `159.155 Hz`, `0 s`.
pub fn engineering(x: f64, unit: &str) -> String {
    const PREFIXES: [&str; 13] = ["a", "f", "p", "n", "u", "m", "", "k", "M", "G", "T", "P", "E"];
    /// The place of the empty one.
    const ONE: i32 = 6;
    let space = if unit.is_empty() { "" } else { " " };
    if !x.is_finite() || x == 0.0 || unit.is_empty() {
        // Without a unit a prefix would read like one.
        return format!("{}{space}{unit}", short(x).to_lowercase());
    }
    // Six digits first, then the prefix: 999.9999 us is 1 ms.
    let rounded: f64 = exponential(x, DIGITS - 1, 'e').parse().expect("a number was written");
    let group = ((real::log10(rounded.abs()) / 3.0).floor() as i32).clamp(-ONE, PREFIXES.len() as i32 - 1 - ONE);
    let scaled = rounded / real::powi(1000.0, group);
    format!("{} {}{unit}", short(scaled).to_lowercase(), PREFIXES[(group + ONE) as usize])
}

/// `1.234e+05`: Rust leaves out the sign and the second digit of an exponent.
fn exponential(x: f64, digits: usize, letter: char) -> String {
    let text = format!("{x:.digits$e}");
    let (mantissa, exponent) = text.split_once('e').expect("an exponent");
    let exponent: i32 = exponent.parse().expect("digits of an exponent");
    format!("{mantissa}{letter}{exponent:+03}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each line was printed by ngspice 47.
    #[test]
    fn numbers_look_as_ngspice_writes_them() {
        for (x, text) in [
            (1.2648211, "1.264821e+00"),
            (0.0, "0.000000e+00"),
            (-0.0, "-0.000000e+00"),
            (-2.5e-7, "-2.50000e-07"),
            (-273.15, "-2.73150e+02"),
            (1e100, "1.000000e+100"),
            (12345678901234567890.0, "1.234568e+19"),
            (f64::INFINITY, "inf"),
        ] {
            assert_eq!(number(x), text);
        }
        for (x, unit, text) in [
            (4e-3, "s", "4 ms"),
            (0.0, "s", "0 s"),
            (159.1549431, "Hz", "159.155 Hz"),
            (1e6, "Hz", "1 MHz"),
            (999.9999999e-6, "s", "1 ms"),
            (-2.5e-7, "A", "-250 nA"),
            (1e-3, "", "0.001"),
            (3e-21, "A", "0.003 aA"),
        ] {
            assert_eq!(engineering(x, unit), text);
        }
        assert_eq!(figure(-1e-3), "-1.000000e-03");
        assert_eq!(digits(1.0 / 3.0, 9), "3.333333333e-01");
        assert_eq!(digits(-0.00123456789, 9), "-1.23456789e-03");
        for (x, text) in [
            (123456789.0, "1.23457E+08"),
            (1.5e-9, "1.5E-09"),
            (10.0, "10"),
            (0.1, "0.1"),
            (1e6, "1E+06"),
            (1e5, "100000"),
            (123456.7, "123457"),
            (1e-5, "1E-05"),
            (0.0001, "0.0001"),
            (999999.4, "999999"),
            (999999.5, "1E+06"),
            (-0.00123456789, "-0.00123457"),
            (1e100, "1E+100"),
            (0.0, "0"),
            (-0.0, "-0"),
            (1.0 / 3.0, "0.333333"),
            (0.00012345678, "0.000123457"),
            (1234567.0, "1.23457E+06"),
        ] {
            assert_eq!(short(x), text, "{x}");
        }
    }
}
