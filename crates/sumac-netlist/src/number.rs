/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! SPICE numbers: `1.8`, `-2.5e-3`, `10u`, `3meg`, `1kohm`.

/// Where a number stands decides what `mil` means, as in ngspice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// A plain value on an element line, where 1mil is a thousandth of an inch.
    Value,
    /// Inside an expression. ngspice takes 1mil for a thousandth there, so
    /// neither reading is safe and it is refused.
    Expression,
}

/// The shortest text that reads back as the same number: `2`, not `2.0`, and `2e-9`, not
/// `0.000000002`. For messages, and for whatever is to be typed again.
pub fn show(v: f64) -> String {
    let text = format!("{v:?}");
    text.strip_suffix(".0").map(str::to_string).unwrap_or(text)
}

/// What a netlist means by a plain number such as `1.8`, `-10u`, `2meg` or `1kohm`. For values
/// that come from elsewhere and have to be the same to the last bit.
pub fn number(text: &str) -> Option<f64> {
    signed(&text.trim().to_ascii_lowercase(), Place::Value)
}

/// Length of the word at the start of `s` that a number has to fill.
fn word_length(s: &[u8]) -> usize {
    let mut i = 0;
    while i < s.len() {
        let exponent_sign = matches!(s[i], b'+' | b'-')
            && i > 0
            && matches!(s[i - 1], b'e' | b'd')
            // The e belongs to the number only if digits alone come before it.
            && s[..i - 1].iter().all(|b| b.is_ascii_digit() || *b == b'.')
            && s.get(i + 1).is_some_and(u8::is_ascii_digit);
        if s[i].is_ascii_alphanumeric() || s[i] == b'.' || s[i] == b'_' || s[i] >= 0x80 || exponent_sign {
            i += 1;
        } else {
            break;
        }
    }
    i
}

/// Whether `s` starts like an unsigned number.
pub(crate) fn starts_number(s: &[u8]) -> bool {
    match s {
        [b'.', d, ..] => d.is_ascii_digit(),
        [d, ..] => d.is_ascii_digit(),
        [] => false,
    }
}

/// Reads the unsigned number at the start of `s` (lower case), and says how
/// long it is. The error comes with the offending word.
pub(crate) fn unsigned(s: &str, place: Place) -> Result<(f64, usize), (&str, String)> {
    let b = s.as_bytes();
    let n = word_length(b);
    // Non-ASCII letters are taken whole, so this is a character boundary.
    let word = &s[..n];
    let bad = |why: &str| Err((word, format!("'{word}' is not a number{why}")));
    if !starts_number(b) {
        return bad("");
    }

    // digits [. digits] [e [sign] digits]
    let digits = |mut i: usize| {
        while i < n && b[i].is_ascii_digit() {
            i += 1;
        }
        i
    };
    let mut i = digits(0);
    if i < n && b[i] == b'.' {
        i = digits(i + 1);
    }
    let mantissa = &s[..i];
    let mut exponent = 0i32;
    if i < n && matches!(b[i], b'e' | b'd') {
        let signed = i + 1 < n && matches!(b[i + 1], b'+' | b'-');
        let from = i + 1 + signed as usize;
        let to = digits(from);
        if to > from {
            // An exponent too long for an integer is certainly out of range.
            exponent = s[from..to].parse().unwrap_or(99_999).min(99_999);
            if b[i + 1] == b'-' {
                exponent = -exponent;
            }
            i = to;
        } else if i + 1 == n {
            return bad(": its exponent has no digits");
        }
    }

    // A scale factor, then any unit. Anything else in the word is a mistake,
    // such as 4k7 for 4.7k, that must not be read as 4k.
    let tail = &s[i..n];
    let (scale, unit) = scale_factor(tail);
    if !unit.chars().all(char::is_alphabetic) {
        return bad(": digits cannot follow the unit");
    }
    if tail.starts_with('x') {
        return bad(": write 'meg' for a million");
    }
    let mil = tail.starts_with("mil");
    if mil && place == Place::Expression {
        return bad(" inside an expression: write 25.4u for a thousandth of an inch, 1m for a thousandth");
    }

    let value = if scale == 0 && !s[..i].contains('d') {
        s[..i].parse::<f64>()
    } else {
        // Rounding once, from the decimal digits, makes 10u the same number as 1e-5.
        format!("{mantissa}e{}", exponent + scale).parse::<f64>()
    };
    match value {
        Ok(v) if v.is_finite() => Ok((if mil { v * 25.4 } else { v }, n)),
        Ok(_) => bad(": it is too large"),
        Err(_) => bad(""),
    }
}

/// Power of ten of the scale factor at the start of `tail`, and what follows it.
fn scale_factor(tail: &str) -> (i32, &str) {
    for (name, power) in [("meg", 6), ("mil", -6)] {
        if let Some(rest) = tail.strip_prefix(name) {
            return (power, rest);
        }
    }
    let Some(c) = tail.chars().next() else { return (0, tail) };
    let power = match c {
        't' => 12,
        'g' => 9,
        'k' => 3,
        'm' => -3,
        // Micro sign and Greek mu.
        'u' | '\u{b5}' | '\u{3bc}' => -6,
        'n' => -9,
        'p' => -12,
        'f' => -15,
        'a' => -18,
        _ => return (0, tail),
    };
    (power, &tail[c.len_utf8()..])
}

/// A whole word as a signed number.
pub(crate) fn signed(word: &str, place: Place) -> Option<f64> {
    let (sign, rest) = match word.as_bytes().first()? {
        b'-' => (-1.0, &word[1..]),
        b'+' => (1.0, &word[1..]),
        _ => (1.0, word),
    };
    match unsigned(rest, place) {
        Ok((v, n)) if n == rest.len() => Some(sign * v),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(s: &str) -> f64 {
        signed(s, Place::Value).unwrap_or_else(|| panic!("{s} is not a number"))
    }

    #[test]
    fn suffixes_and_units() {
        for (text, expected) in [
            ("1", 1.0),
            ("1.", 1.0),
            (".5", 0.5),
            ("-2.5e-3", -2.5e-3),
            ("6.255e-015", 6.255e-15),
            ("+1.048000e-001", 0.1048),
            ("1d3", 1e3),
            ("1t", 1e12),
            ("1g", 1e9),
            ("3meg", 3e6),
            ("3megohm", 3e6),
            ("2k", 2e3),
            ("5m", 5e-3),
            ("10uf", 1e-5),
            ("0.15u", 0.15e-6),
            ("100.001n", 100.001e-9),
            ("7p", 7e-12),
            ("2f", 2e-15),
            ("2a", 2e-18),
            ("1e3meg", 1e9),
            ("2.5e-3k", 2.5),
            ("5volts", 5.0),
            ("1.1ev", 1.1),
            ("10\u{b5}m", 1e-5),
            ("5mil", 5.0 * 25.4e-6),
            ("1e-400", 0.0),
        ] {
            assert_eq!(value(text), expected, "{text}");
        }
    }

    #[test]
    fn malformed_numbers() {
        for text in ["", "-", ".", "abc", "4k7", "1k5", "0x10", "1x", "1.5.3", "1_0", "1e", "1e999", "1e99999999999", "--1", "1 2"] {
            assert_eq!(signed(text, Place::Value), None, "{text}");
        }
        assert!(signed("1mil", Place::Expression).is_none());
        let (word, why) = unsigned("4k7*2", Place::Value).unwrap_err();
        assert_eq!((word, why.as_str()), ("4k7", "'4k7' is not a number: digits cannot follow the unit"));
    }

    #[test]
    fn a_number_ends_where_an_operator_begins() {
        assert_eq!(unsigned("1e-3-2", Place::Expression), Ok((1e-3, 4)));
        assert_eq!(unsigned("2e+x", Place::Expression).unwrap_err().0, "2e");
        assert_eq!(unsigned("5-3", Place::Expression), Ok((5.0, 1)));
        assert_eq!(unsigned("1fe-3", Place::Expression), Ok((1e-15, 3)));
    }
}
