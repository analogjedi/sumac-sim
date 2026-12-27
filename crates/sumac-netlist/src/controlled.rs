/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Forms of controlled sources that are not supported, and what to say.

use crate::card::Card;
use crate::expr::{fault, skip_blanks, Res};

/// Names of forms, what they are and what does the same. ngspice 47 has the
/// gates; the others come from HSPICE and PSpice, and ngspice refuses them, too.
const FORMS: &[(&str, &str, &str)] = &[
    ("laplace", "a transfer function", ""),
    ("pole", "a transfer function given by its poles and zeros", ""),
    ("foster", "a transfer function given by poles and residues", ""),
    ("freq", "a transfer function given by a table over frequency", ""),
    ("chebyshev", "a filter", ""),
    ("delay", "a delay", ""),
    ("opamp", "an ideal amplifier", ""),
    ("transformer", "an ideal transformer", ""),
    ("vcr", "a resistor that depends on a voltage", ": write r1 a b r={expression}"),
    ("vccap", "a capacitor that depends on a voltage", ": write c1 a b c={expression}"),
    ("pwl", "a piecewise linear function", ": write table {v(a)} = (0, 0) (1, 5)"),
    ("ppwl", "a piecewise linear function", ": write table {v(a)} = (0, 0) (1, 5)"),
    ("npwl", "a piecewise linear function", ": write table {v(a)} = (0, 0) (1, 5)"),
    ("and", "a gate with several inputs", ""),
    ("nand", "a gate with several inputs", ""),
    ("or", "a gate with several inputs", ""),
    ("nor", "a gate with several inputs", ""),
];

fn refuse<'d>(name: &str, word: &'d str) -> Res<'d, ()> {
    if word == "laplace" && name.starts_with(['e', 'g']) {
        let message = "'laplace' with lists of coefficients is not supported: write laplace {v(in)} = {(1+s*t1)/(1+s*t2)}";
        return fault(word, format!("'{name}': {message}"));
    }
    match FORMS.iter().find(|f| f.0 == word) {
        Some((_, what, instead)) => fault(word, format!("'{name}': '{word}' ({what}) is not supported{instead}")),
        None => Ok(()),
    }
}

/// Looks at the fourth word of a line, which ends at `end`, before the rest is
/// split into words: these forms do not follow the usual pattern.
pub(crate) fn check_form<'d>(line: &'d str, name: &str, word: &'d str, end: usize) -> Res<'d, ()> {
    let next = line.as_bytes().get(skip_blanks(line, end)).copied().unwrap_or(b' ');
    // A node may have such a name as well.
    if matches!(next, b'=' | b'{' | b'\'' | b'"') || line.as_bytes().get(end) == Some(&b'(') {
        refuse(name, word)?;
    }
    if !matches!(next, b'=' | b'{' | b'\'' | b'"') {
        return Ok(());
    }
    let expression = matches!(word, "value" | "vol" | "volts" | "voltage" | "v" | "cur" | "current" | "i" | "func" | "q" | "table");
    let known: &[&str] = match name.as_bytes()[0] {
        b'e' => &["value", "vol", "volts", "voltage", "table"],
        b'g' => &["value", "cur", "current", "i", "table"],
        _ => &[],
    };
    if !expression || known.contains(&word) {
        return Ok(());
    }
    let instead = match name.as_bytes()[0] {
        b'e' => "the expression for its voltage follows 'value=' or 'vol='",
        b'g' => "the expression for its current follows 'value=' or 'cur='",
        _ => "it takes a voltage source and a gain, and a 'b' source takes expressions",
    };
    fault(word, format!("'{name}' has no form '{word}': {instead}"))
}

/// The same for a card that is not two nodes, an input and a gain.
pub(crate) fn check_words<'d>(card: &Card<'d>, plain: usize) -> Res<'d, ()> {
    if card.words.len() != plain || !card.pairs.is_empty() {
        for word in card.words.iter().skip(3).take(2) {
            refuse(card.words[0], word)?;
        }
    }
    Ok(())
}
