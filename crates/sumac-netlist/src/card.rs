/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A statement split into its words and its `name=value` pairs.

use crate::expr::{self, fault, is_blank, skip_blanks, skip_group, Res};
use crate::text::table_name;

/// `name = value`, or `name = value, value, ...`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pair<'d> {
    pub name: &'d str,
    pub value: &'d str,
    pub more: Vec<&'d str>,
}

/// One statement. Brackets and commas between words only separate them, so
/// `PULSE(0, 1.8)` and `PULSE 0 1.8` are the same.
#[derive(Debug, Default)]
pub(crate) struct Card<'d> {
    pub text: &'d str,
    /// Words without a name, in order. A quoted or braced expression is one word.
    pub words: Vec<&'d str>,
    pub pairs: Vec<Pair<'d>>,
    /// The name of a file with the points of a waveform, with its quotes. It is among the words,
    /// or the value of `file=`.
    pub table: Option<&'d str>,
}

impl<'d> Card<'d> {
    pub fn new(text: &'d str) -> Res<'d, Self> {
        let table = table_name(text.as_bytes()).unwrap_or(0..0);
        let mut card = Card { text, table: text.get(table.clone()).filter(|t| !t.is_empty()), ..Card::default() };
        let b = text.as_bytes();
        let mut at = 0;
        // Set after `name=value,`: a value without a name then belongs to it.
        let mut list = false;
        let mut open: Vec<usize> = Vec::new();
        loop {
            let mut comma = false;
            while at < b.len() && (is_blank(b[at]) || matches!(b[at], b',' | b'(' | b')')) {
                comma |= b[at] == b',';
                if b[at] == b'(' {
                    open.push(at);
                } else if b[at] == b')' && open.pop().is_none() {
                    return fault(&text[at..at + 1], "')' without '(' before it");
                }
                at += 1;
            }
            if at == b.len() {
                break;
            }
            list &= comma;
            // A file name may contain anything.
            let end = if at == table.start && !table.is_empty() { table.end } else { word_end(text, at)? };
            let word = &text[at..end];
            let equals = skip_blanks(text, end);
            if b.get(equals) == Some(&b'=') && b.get(equals + 1) != Some(&b'=') {
                if !word.bytes().next().is_some_and(|c| c.is_ascii_alphabetic() || c == b'_' || c >= 0x80) {
                    let instead = if word.is_empty() { String::new() } else { format!(", not '{word}'") };
                    return fault(&text[at..], format!("expected a name before '='{instead}"));
                }
                let from = skip_blanks(text, equals + 1);
                let to = if from == table.start { table.end } else { expr::extent(text, from)? };
                if to == from {
                    return fault(word, format!("expected a value after '{word}='"));
                }
                card.pairs.push(Pair { name: word, value: &text[from..to], more: Vec::new() });
                at = to;
                list = true;
            } else if end == at {
                // A stray '=': its name is missing.
                return fault(&text[at..at + 1], "expected a name before '='");
            } else {
                match card.pairs.last_mut() {
                    Some(last) if list => {
                        let to = expr::extent(text, at)?.max(end);
                        last.more.push(&text[at..to]);
                        at = to;
                        continue;
                    }
                    _ => card.words.push(word),
                }
                at = end;
                list = false;
            }
        }
        match open.last() {
            Some(&at) => fault(&text[at..at + 1], "'(' is never closed"),
            None => Ok(card),
        }
    }

    /// What stands between two words of the card, given in their order.
    pub fn between(&self, a: &str, b: &str) -> &'d str {
        let at = |word: &str| word.as_ptr() as usize - self.text.as_ptr() as usize;
        &self.text[at(a) + a.len()..at(b)]
    }

    /// Takes the pair with this name out of the card. The last one wins.
    pub fn take(&mut self, name: &str) -> Option<Pair<'d>> {
        let k = self.pairs.iter().rposition(|p| p.name == name)?;
        let found = self.pairs.remove(k);
        self.pairs.retain(|p| p.name != name);
        Some(found)
    }

    /// Takes a word that stands for a flag, such as `off`.
    pub fn take_flag(&mut self, name: &str) -> bool {
        let before = self.words.len();
        self.words.retain(|w| *w != name);
        self.words.len() < before
    }
}

/// Where the word starting at `at` ends.
fn word_end<'d>(text: &'d str, at: usize) -> Res<'d, usize> {
    let b = text.as_bytes();
    if matches!(b[at], b'{' | b'\'' | b'"') {
        return match skip_group(text, at) {
            Some(end) => Ok(end),
            None => fault(&text[at..at + 1], format!("'{}' is never closed", b[at] as char)),
        };
    }
    let stop = |c: u8| is_blank(c) || matches!(c, b',' | b'(' | b')' | b'=' | b'{' | b'\'' | b'"');
    Ok(b[at..].iter().position(|&c| stop(c)).map_or(b.len(), |n| at + n))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair<'d>(name: &'d str, value: &'d str) -> Pair<'d> {
        Pair { name, value, more: vec![] }
    }

    #[test]
    fn words_and_pairs() {
        let c = Card::new("m1 d g s b nch l = 0.15 w={a + b}\x0b as='w*2' pd=2*(w + 1) off").unwrap();
        assert_eq!(c.words, ["m1", "d", "g", "s", "b", "nch", "off"]);
        assert_eq!(c.pairs, [pair("l", "0.15"), pair("w", "{a + b}"), pair("as", "'w*2'"), pair("pd", "2*(w + 1)")]);
    }

    #[test]
    fn brackets_commas_and_lists() {
        let c = Card::new("v1 a 0 pulse(0, {v} 0 1n) dc=1").unwrap();
        assert_eq!(c.words, ["v1", "a", "0", "pulse", "0", "{v}", "0", "1n"]);
        let mut c = Card::new("m1 d g s b n ic=1, 2 , 3 off w=1, l=2").unwrap();
        assert!(c.take_flag("off") && !c.take_flag("off"));
        let ic = c.take("ic").unwrap();
        assert_eq!((ic.value, ic.more.as_slice()), ("1", ["2", "3"].as_slice()));
        assert_eq!(c.pairs, [pair("w", "1"), pair("l", "2")]);
        let mut c = Card::new("x1 a w=1 w=2").unwrap();
        assert_eq!(c.take("w").unwrap().value, "2");
        assert!(c.pairs.is_empty());
    }

    #[test]
    fn mistakes() {
        for text in ["r1 a b {x}=5", "=5", "r1 a 5=b", "r1 a b w=", "r1 a b w= l=1", "r1 a b 'x", "r1 a b {x", "r1 a b w=(1", "r1 a = = b"] {
            assert!(Card::new(text).is_err(), "{text}");
        }
    }
}
