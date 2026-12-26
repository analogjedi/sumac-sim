/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The variables of a block, `set x = 5`. They are texts, not vectors: `$x` puts one
//! into a line before the line is read.

use crate::words::{full, number, Digits, Word};
use sumac_post::{parse, scalar, Function, Plotted, Scope};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    /// `set x` with nothing behind it.
    On,
    /// ngspice keeps what looks like a number as one: `007` comes back as `7`, `2k` as `2000`.
    /// Not in double quotes, `"007"`.
    Number(f64),
    Text(String),
    /// A number in the words in which it was put into a line, such as the six digits of `$&x`.
    Written(String, f64),
    List(Vec<Value>),
}

impl Value {
    /// What `$x` puts in for one value.
    pub fn text(&self, digits: Digits) -> String {
        match self {
            Value::On => "TRUE".into(),
            // A variable shows a whole number of 32 bits with all its digits, `$&x` only six.
            Value::Number(x) if x.fract() == 0.0 && x.abs() <= f64::from(i32::MAX) => full(*x),
            Value::Number(x) => number(*x, digits),
            Value::Text(t) => t.clone(),
            Value::Written(t, _) if digits == Digits::Six => t.clone(),
            Value::Written(_, x) => full(*x),
            Value::List(items) => items.iter().map(|i| i.text(digits)).collect::<Vec<_>>().join(" "),
        }
    }

    /// A word that was typed or put in.
    pub fn of(word: &Word) -> Value {
        match word.number.or_else(|| as_number(&word.text)) {
            Some(x) if !word.quoted => Value::Number(x),
            _ => Value::Text(word.text.clone()),
        }
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Value::Number(x) | Value::Written(_, x) => Some(*x),
            _ => None,
        }
    }

    /// What it takes in memory, in bytes.
    fn size(&self) -> usize {
        std::mem::size_of::<Value>()
            + match self {
                Value::On | Value::Number(_) => 0,
                Value::Text(t) | Value::Written(t, _) => t.len(),
                Value::List(items) => items.iter().map(Value::size).sum(),
            }
    }
}

/// The number that a word is: a sign, digits, a suffix, and letters that name a unit.
/// `2n3904` is a name here; ngspice makes `2e-09` of it and drops the rest without a word.
pub fn as_number(text: &str) -> Option<f64> {
    let rest = text.strip_prefix(['-', '+']).unwrap_or(text);
    let digits = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
    // The sign of an exponent is the only one inside a number.
    let tail = rest[digits..].strip_prefix(['e', 'E']).map_or(&rest[digits..], |t| t.strip_prefix(['-', '+']).unwrap_or(t));
    if digits == 0 || !tail.chars().all(char::is_alphanumeric) {
        return None;
    }
    let value = scalar(&parse(rest).ok()?, &Nothing, &mut false).ok()?;
    Some(if text.starts_with('-') { -value } else { value })
}

/// A place without a single name.
struct Nothing;

impl Scope for Nothing {
    fn current(&self) -> Option<&dyn Plotted> {
        None
    }
    fn plot(&self, _: &str) -> Option<&dyn Plotted> {
        None
    }
    fn function(&self, _: &str, _: usize) -> Option<&Function> {
        None
    }
    fn parameter(&self, _: &str) -> Option<f64> {
        None
    }
    fn degrees(&self) -> bool {
        false
    }
}

/// The variables by the names they were given: `set` makes these small, `setcs` keeps them, so
/// that there may be an `R` beside an `r`.
#[derive(Clone, Debug, Default)]
pub(crate) struct Variables {
    all: BTreeMap<String, Value>,
    /// What they take in memory, in bytes.
    held: usize,
}

impl Variables {
    /// The variable of that name, or else one that differs from it in case only.
    fn key(&self, name: &str) -> Option<String> {
        let small = name.to_lowercase();
        let alike = || self.all.keys().find(|k| k.to_lowercase() == small);
        self.all.get_key_value(name).or_else(|| self.all.get_key_value(&small)).map(|v| v.0).or_else(alike).cloned()
    }
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.all.get(&self.key(name)?)
    }
    pub fn set(&mut self, name: &str, value: Value) {
        self.held += value.size();
        self.held -= self.all.insert(name.to_string(), value).map_or(0, |old| old.size());
    }
    pub fn unset(&mut self, name: &str) -> bool {
        let old = self.key(name).and_then(|k| self.all.remove(&k));
        self.held -= old.as_ref().map_or(0, Value::size);
        old.is_some()
    }
    pub fn held(&self) -> usize {
        self.held
    }
    /// Whether the variable is there. `set x = 0` sets it, as in ngspice.
    pub fn is_set(&self, name: &str) -> bool {
        self.get(name).is_some()
    }
    /// The number a variable holds, also one that was set in quotes.
    pub fn number(&self, name: &str) -> Option<f64> {
        match self.get(name)? {
            Value::Text(t) => as_number(t),
            value => value.number(),
        }
    }
    pub fn iter(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.all.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_a_number() {
        for (text, x) in [("5", 5.0), ("007", 7.0), ("-2k", -2000.0), ("+3", 3.0), ("1e-12", 1e-12), ("1meg", 1e6), ("10mV", 0.01), (".5", 0.5), ("1E3", 1e3), ("2.5e-3k", 2.5)] {
            assert_eq!(as_number(text), Some(x), "{text}");
        }
        for text in ["", "-", "2n3904", "3k3", "1.2.3", "0x10", "abc", "5%", "1-2", "a5", "1e", "--3", "1 2", "inf", "nan"] {
            let found = as_number(text);
            assert!(found.is_none() || text == "1e", "{text}: {found:?}");
        }
    }
}
