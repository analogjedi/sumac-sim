/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Numbers as a deck writes them: `1.5k`, `10u`, `3meg`, `2.5ns`.

use crate::types::Problem;

/// Reads the unsigned number at the start of `s`, and says how long it is. Letters after the
/// scale factor are a unit and mean nothing. In an expression in quotes ngspice takes `1mil`
/// for a thousandth and elsewhere for a thousandth of an inch, so `quoted` refuses the word.
pub(crate) fn read(s: &str, quoted: bool) -> Result<(f64, usize), Problem> {
    let b = s.as_bytes();
    let digits = |mut i: usize| {
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        i
    };
    let mut i = digits(0);
    if b.get(i) == Some(&b'.') {
        i = digits(i + 1);
    }
    let mantissa = &s[..i];
    let mut exponent = 0i32;
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let signed = matches!(b.get(i + 1), Some(b'+' | b'-'));
        let from = i + 1 + signed as usize;
        let to = digits(from);
        if to > from {
            // More digits than an integer holds are out of range in any case.
            exponent = s[from..to].parse().unwrap_or(99_999).min(99_999);
            if b[i + 1] == b'-' {
                exponent = -exponent;
            }
            i = to;
        }
    }
    let tail = &s[i..];
    let unit: usize = tail.chars().take_while(|c| c.is_alphabetic()).map(char::len_utf8).sum();
    let end = i + unit;
    let word = &s[..end + tail[unit..].chars().take_while(|c| c.is_alphanumeric()).map(char::len_utf8).sum::<usize>()];
    let bad = |why: &str| Err(Problem::new(format!("'{word}' is not a number{why}")));
    if word.len() > end {
        return bad(": digits cannot follow the unit");
    }
    let lower = tail[..unit].to_lowercase();
    if lower.starts_with('x') {
        return bad(": write 'meg' for a million");
    }
    let mil = lower.starts_with("mil");
    if mil && quoted {
        return bad(" inside quotes: write 25.4u for a thousandth of an inch, 1m for a thousandth");
    }
    // Rounding once, from the decimal digits, makes 10u the same number as 1e-5.
    match format!("{mantissa}e{}", exponent + scale(&lower)).parse::<f64>() {
        Ok(v) if v.is_finite() => Ok((if mil { v * 25.4 } else { v }, end)),
        Ok(_) => bad(": it is too large"),
        Err(_) => bad(""),
    }
}

/// Power of ten of the scale factor at the start of `unit`, which is in lower case.
fn scale(unit: &str) -> i32 {
    if unit.starts_with("meg") {
        return 6;
    }
    if unit.starts_with("mil") {
        return -6;
    }
    match unit.chars().next() {
        Some('t') => 12,
        Some('g') => 9,
        Some('k') => 3,
        Some('m') => -3,
        // Micro sign and Greek mu.
        Some('u' | '\u{b5}' | '\u{3bc}') => -6,
        Some('n') => -9,
        Some('p') => -12,
        Some('f') => -15,
        Some('a') => -18,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_factors_and_units() {
        for (text, expected, length) in [
            ("1", 1.0, 1),
            ("1.", 1.0, 2),
            (".5", 0.5, 2),
            ("1.5k", 1500.0, 4),
            ("10u", 1e-5, 3),
            ("10\u{b5}s", 1e-5, 5),
            ("2.5ns", 2.5e-9, 5),
            ("1kohm+2", 1000.0, 5),
            ("3MEG", 3e6, 4),
            ("3mil", 3e-6 * 25.4, 4),
            ("1e3k", 1e6, 4),
            ("1e-3)", 1e-3, 4),
            ("1e", 1.0, 2),
            ("5v", 5.0, 2),
            ("0-1", 0.0, 1),
        ] {
            assert_eq!(read(text, false).unwrap(), (expected, length), "{text}");
        }
        for text in ["1k5", "0x10", "1x", "1e999", "3mil"] {
            assert!(read(text, true).is_err(), "{text}");
        }
    }
}
