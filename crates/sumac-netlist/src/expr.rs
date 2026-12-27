/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Expressions as text: where one ends, and what it says.
//!
//! Precedence, from tightest: `^` and `**` (left to right), the signs and `!`,
//! `* / % \`, `+ -`, comparisons, `==` and `!=`, `&&`, `||`, `?:`. So `-2^2` is
//! -4, and `a*-b^2` is `-(a*b^2)`; ngspice gets a sign after an operator wrong.
//!
//! PSpice writes `&`, `|` and `~` for `&&`, `||` and `!`. They mean nothing else, so both
//! ways are read everywhere. Its `^`, an exclusive or, is the power here, as in ngspice.
//!
//! Quotes and braces only group, at any depth: `{a+{b}}`, `'a'`, `{"a"}`.

use crate::number::{self, Place};
use sumac_expr::{BinOp, Expr};

/// A mistake in the text, with the word that shows it.
#[derive(Debug)]
pub(crate) struct Fault<'d> {
    pub at: &'d str,
    pub message: String,
    /// The subcircuit instance in which it came to light.
    pub instance: Option<String>,
    /// The lines that call it and the instances around it, innermost first.
    pub calls: Vec<&'d str>,
}
pub(crate) type Res<'d, T> = Result<T, Box<Fault<'d>>>;

impl<'d> Fault<'d> {
    pub fn new(at: &'d str, message: impl Into<String>) -> Box<Self> {
        Box::new(Fault { at, message: message.into(), instance: None, calls: Vec::new() })
    }
}

pub(crate) fn fault<'d, T>(at: &'d str, message: impl Into<String>) -> Res<'d, T> {
    Err(Fault::new(at, message))
}

/// The variables of an expression as written.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Atom<'d> {
    Name(&'d str),
    /// `v(a)` or `v(a, b)`
    Voltage(&'d str, Option<&'d str>),
    /// `i(device)`
    Current(&'d str),
    /// Any other function. Which ones exist depends on the `.func` cards in
    /// scope, so that is decided later.
    Call(&'d str, Vec<Expr<Atom<'d>>>),
}

pub(crate) type Parsed<'d> = Expr<Atom<'d>>;

/// How deeply an expression may be nested. Far beyond anything written by hand,
/// and small enough for functions that call themselves on the parts.
pub(crate) const MAX_DEPTH: usize = 500;

fn is_name_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}
fn is_name_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'$' | b'#' | b'[' | b']') || b >= 0x80
}
pub(crate) fn is_blank(b: u8) -> bool {
    crate::text::is_blank(b) || b == b'\n'
}

/// Position after the bracket or quote that closes the one at `open`, if any.
pub(crate) fn skip_group(s: &str, open: usize) -> Option<usize> {
    let b = s.as_bytes();
    let q = b[open];
    if matches!(q, b'\'' | b'"') {
        return b[open + 1..].iter().position(|&c| c == q).map(|n| open + n + 2);
    }
    let close = match q {
        b'(' => b')',
        b'{' => b'}',
        _ => return None,
    };
    let mut depth = 0usize;
    for (i, &c) in b.iter().enumerate().skip(open) {
        if c == q {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return Some(i + 1);
            }
        }
    }
    None
}

pub(crate) fn skip_blanks(s: &str, mut at: usize) -> usize {
    let b = s.as_bytes();
    while at < b.len() && is_blank(b[at]) {
        at += 1;
    }
    at
}

/// Where the unquoted expression starting at `from` ends.
///
/// Blanks do not end it as long as an operator is due next, so `a + b` is one
/// expression. A sign that follows a blank but touches the next word starts a
/// new value: `1 -2` is two numbers. A name with a `=` after it belongs to the
/// next assignment.
pub(crate) fn extent<'d>(s: &'d str, from: usize) -> Res<'d, usize> {
    let b = s.as_bytes();
    let mut at = from;
    let mut end = from;
    let mut wants_value = true;
    loop {
        let next = skip_blanks(s, at);
        let blank_before = next > at;
        at = next;
        let Some(&c) = b.get(at) else { break };
        if wants_value {
            match c {
                b'+' | b'-' | b'!' | b'~' => {
                    at += 1;
                    continue;
                }
                b'(' | b'{' | b'\'' | b'"' => match skip_group(s, at) {
                    Some(e) => at = e,
                    None => return fault(&s[at..at + 1], format!("'{}' is never closed", c as char)),
                },
                _ if number::starts_number(&b[at..]) || is_name_start(c) => {
                    let is_name = is_name_start(c);
                    while at < b.len() && (is_name_char(b[at]) || exponent_sign(b, at, is_name)) {
                        at += 1;
                    }
                    let open = skip_blanks(s, at);
                    if is_name && b.get(open) == Some(&b'(') {
                        match skip_group(s, open) {
                            Some(e) => at = e,
                            None => return fault(&s[open..open + 1], "'(' is never closed"),
                        }
                    } else if is_name && b.get(open) == Some(&b'=') && b.get(open + 1) != Some(&b'=') {
                        break;
                    }
                }
                _ => break,
            }
            end = at;
            wants_value = false;
        } else {
            let two = b.get(at..at + 2).unwrap_or(b"");
            at += match c {
                b'+' | b'-' if blank_before && b.get(at + 1).is_some_and(|&n| !is_blank(n)) => break,
                b'*' if two == b"**" => 2,
                b'<' | b'>' | b'=' | b'!' if two == b"<=" || two == b">=" || two == b"==" || two == b"!=" || two == b"<>" => 2,
                b'&' | b'|' if two == b"&&" || two == b"||" => 2,
                b'+' | b'-' | b'*' | b'/' | b'^' | b'%' | b'\\' | b'<' | b'>' | b'?' | b':' | b'&' | b'|' => 1,
                _ => break,
            };
            wants_value = true;
        }
    }
    Ok(end.max(from))
}

/// Whether the sign at `at` belongs to the exponent of a number, as in `1e-3`.
fn exponent_sign(b: &[u8], at: usize, in_name: bool) -> bool {
    !in_name
        && matches!(b[at], b'+' | b'-')
        && matches!(b[at - 1], b'e' | b'd')
        && b.get(at + 1).is_some_and(u8::is_ascii_digit)
        && b[..at - 1].iter().rev().take_while(|c| c.is_ascii_alphanumeric()).all(u8::is_ascii_digit)
}

/// Reads a complete expression, as ngspice reads one that gives a number:
/// all six comparisons bind alike, so `a == b < c` is `(a == b) < c`.
pub(crate) fn parse(text: &str) -> Res<'_, Parsed<'_>> {
    read(text, false)
}

/// Reads the expression of a behavioural source, where ngspice binds `==` and
/// `!=` more loosely than the other comparisons, as C does.
pub(crate) fn parse_behavior(text: &str) -> Res<'_, Parsed<'_>> {
    read(text, true)
}

fn read(text: &str, equality_last: bool) -> Res<'_, Parsed<'_>> {
    let mut p = Parser { text, at: 0, nesting: 0, equality: if equality_last { 3 } else { 4 } };
    p.blanks();
    if p.at == text.len() {
        return fault(text, "expected an expression");
    }
    let (e, _) = p.choice()?;
    p.blanks();
    if p.at < text.len() {
        return p.unexpected("an operator");
    }
    Ok(e)
}

struct Parser<'d> {
    text: &'d str,
    at: usize,
    /// Brackets and signs open at the moment.
    nesting: usize,
    /// How tightly `==` and `!=` bind; the other comparisons have level 4.
    equality: u8,
}

/// An expression and how deeply it is nested.
type Sized<'d> = (Parsed<'d>, usize);

impl<'d> Parser<'d> {
    fn bytes(&self) -> &'d [u8] {
        self.text.as_bytes()
    }
    fn blanks(&mut self) {
        self.at = skip_blanks(self.text, self.at);
    }
    /// The next non-blank character, 0 at the end.
    fn peek(&mut self) -> u8 {
        self.blanks();
        self.bytes().get(self.at).copied().unwrap_or(0)
    }
    fn eat(&mut self, token: &str) -> bool {
        self.blanks();
        let found = self.text.as_bytes()[self.at..].starts_with(token.as_bytes());
        if found {
            self.at += token.len();
        }
        found
    }
    /// The word at the current position, for messages.
    fn word(&self) -> &'d str {
        let b = self.bytes();
        let mut end = self.at;
        while end < b.len() && is_name_char(b[end]) {
            end += 1;
        }
        while end == self.at || !self.text.is_char_boundary(end) {
            if end >= b.len() {
                break;
            }
            end += 1;
        }
        &self.text[self.at..end]
    }
    fn unexpected<T>(&mut self, expected: &str) -> Res<'d, T> {
        self.blanks();
        let word = self.word();
        if word.is_empty() {
            fault(&self.text[self.text.len()..], format!("expected {expected} at the end of '{}'", brief(self.text)))
        } else {
            fault(word, format!("expected {expected} before '{word}' in '{}'", brief(self.text)))
        }
    }
    fn enter(&mut self) -> Res<'d, ()> {
        self.nesting += 1;
        self.check(self.nesting)
    }
    fn check(&self, depth: usize) -> Res<'d, ()> {
        if depth > MAX_DEPTH {
            return fault(self.text, format!("expression nested deeper than {MAX_DEPTH} levels"));
        }
        Ok(())
    }

    /// `a ? b : c`
    fn choice(&mut self) -> Res<'d, Sized<'d>> {
        let (condition, dc) = self.binary(0)?;
        if !self.eat("?") {
            return Ok((condition, dc));
        }
        self.enter()?;
        let (yes, dy) = self.choice()?;
        if !self.eat(":") {
            return self.unexpected("':'");
        }
        let (no, dn) = self.choice()?;
        self.nesting -= 1;
        let depth = 1 + dc.max(dy).max(dn);
        self.check(depth)?;
        Ok((Expr::If(Box::new(condition), Box::new(yes), Box::new(no)), depth))
    }

    /// The operator at the current position if it binds at least as tightly as
    /// `level`, with its own level.
    fn operator(&mut self, level: u8) -> Option<(BinOp, u8)> {
        self.blanks();
        let rest = &self.bytes()[self.at..];
        let (token, op, own) = match rest {
            [b'|', b'|', ..] => (2, BinOp::Or, 1),
            [b'&', b'&', ..] => (2, BinOp::And, 2),
            [b'|', ..] => (1, BinOp::Or, 1),
            [b'&', ..] => (1, BinOp::And, 2),
            [b'=', b'=', ..] => (2, BinOp::Eq, self.equality),
            [b'!', b'=', ..] | [b'<', b'>', ..] => (2, BinOp::Ne, self.equality),
            [b'<', b'=', ..] => (2, BinOp::Le, 4),
            [b'>', b'=', ..] => (2, BinOp::Ge, 4),
            // Inside brackets a single = can only be a comparison.
            [b'=', ..] => (1, BinOp::Eq, self.equality),
            [b'<', ..] => (1, BinOp::Lt, 4),
            [b'>', ..] => (1, BinOp::Gt, 4),
            [b'+', ..] => (1, BinOp::Add, 5),
            [b'-', ..] => (1, BinOp::Sub, 5),
            [b'*', b'*', ..] => return None,
            [b'*', ..] => (1, BinOp::Mul, 6),
            [b'/', ..] => (1, BinOp::Div, 6),
            [b'%', ..] => (1, BinOp::Rem, 6),
            _ => return None,
        };
        if own < level {
            return None;
        }
        self.at += token;
        Some((op, own))
    }

    fn binary(&mut self, level: u8) -> Res<'d, Sized<'d>> {
        let mut negative = self.peek() == b'-';
        let (mut left, mut depth) = self.sign()?;
        loop {
            // Whole-number division is `int(|a/b|)`; there is no operator for it.
            // A minus in front belongs to the whole term: -7 \ 2 is -(7 \ 2).
            if level <= 6 && self.peek() == b'\\' {
                self.at += 1;
                let (right, d) = self.sign()?;
                depth = 4 + depth.max(d);
                self.check(depth)?;
                let quotient = Expr::bin(BinOp::Div, left, right);
                left = Expr::Var(Atom::Call("int", vec![Expr::Var(Atom::Call("abs", vec![quotient]))]));
                if negative {
                    left = Expr::Neg(Box::new(left));
                }
                continue;
            }
            let Some((op, own)) = self.operator(level) else { return Ok((left, depth)) };
            negative &= own == 6;
            let (right, d) = self.binary(own + 1)?;
            depth = 1 + depth.max(d);
            self.check(depth)?;
            left = Expr::bin(op, left, right);
        }
    }

    fn sign(&mut self) -> Res<'d, Sized<'d>> {
        let c = self.peek();
        if !matches!(c, b'+' | b'-' | b'!' | b'~') {
            return self.power();
        }
        self.at += 1;
        self.enter()?;
        let (e, d) = self.sign()?;
        self.nesting -= 1;
        self.check(d + 1)?;
        Ok(match (c, e) {
            (b'-', Expr::Num(n)) => (Expr::Num(-n), d),
            (b'-', e) => (Expr::Neg(Box::new(e)), d + 1),
            (b'!' | b'~', e) => (Expr::Not(Box::new(e)), d + 1),
            (_, e) => (e, d),
        })
    }

    fn power(&mut self) -> Res<'d, Sized<'d>> {
        let (mut base, mut depth) = self.primary()?;
        while self.eat("**") || self.eat("^") {
            // The exponent may carry a sign of its own: 2^-1.
            let negative = match self.peek() {
                c @ (b'-' | b'+') => {
                    self.at += 1;
                    c == b'-'
                }
                _ => false,
            };
            let (mut exponent, d) = self.primary()?;
            if negative {
                exponent = match exponent {
                    Expr::Num(n) => Expr::Num(-n),
                    e => Expr::Neg(Box::new(e)),
                };
            }
            depth = 2 + depth.max(d);
            self.check(depth)?;
            base = Expr::bin(BinOp::Pow, base, exponent);
        }
        Ok((base, depth))
    }

    fn primary(&mut self) -> Res<'d, Sized<'d>> {
        let c = self.peek();
        let close = match c {
            b'(' => ")",
            b'{' => "}",
            b'\'' => "'",
            b'"' => "\"",
            _ if number::starts_number(&self.bytes()[self.at..]) => {
                return match number::unsigned(&self.text[self.at..], Place::Expression) {
                    Ok((v, n)) => {
                        self.at += n;
                        Ok((Expr::Num(v), 1))
                    }
                    Err((word, message)) => fault(word, message),
                };
            }
            _ if is_name_start(c) => return self.name(),
            _ => return self.unexpected("a value"),
        };
        self.at += 1;
        self.enter()?;
        let inner = self.choice()?;
        self.nesting -= 1;
        if !self.eat(close) {
            return self.unexpected(&format!("'{close}'"));
        }
        Ok(inner)
    }

    /// A name, or a function with its arguments.
    fn name(&mut self) -> Res<'d, Sized<'d>> {
        let name = self.word();
        self.at += name.len();
        if self.peek() != b'(' {
            return Ok((Expr::Var(Atom::Name(name)), 1));
        }
        self.at += 1;
        if name == "v" || name == "i" {
            let first = self.node(name)?;
            let second = if name == "v" && self.eat(",") { Some(self.node(name)?) } else { None };
            if !self.eat(")") {
                return self.unexpected("')'");
            }
            let atom = if name == "v" { Atom::Voltage(first, second) } else { Atom::Current(first) };
            return Ok((Expr::Var(atom), 1));
        }
        let mut args = Vec::new();
        let mut depth = 0;
        self.enter()?;
        if !self.eat(")") {
            loop {
                let (e, d) = self.choice()?;
                args.push(e);
                depth = depth.max(d);
                if self.eat(")") {
                    break;
                }
                if !self.eat(",") {
                    return self.unexpected("',' or ')'");
                }
            }
        }
        self.nesting -= 1;
        self.check(depth + 1)?;
        Ok((Expr::Var(Atom::Call(name, args)), depth + 1))
    }

    /// A node or device name inside `v()` or `i()`, where nearly any character
    /// is allowed.
    fn node(&mut self, function: &str) -> Res<'d, &'d str> {
        self.blanks();
        let rest = &self.text[self.at..];
        let n = rest.bytes().position(|c| is_blank(c) || matches!(c, b',' | b'(' | b')')).unwrap_or(rest.len());
        if n == 0 {
            return self.unexpected(if function == "v" { "a node name" } else { "a device name" });
        }
        self.at += n;
        Ok(&rest[..n])
    }
}

/// Shortens a long text for a message, which puts it in quotes. So those that it
/// has are left out.
pub(crate) fn brief(s: &str) -> String {
    const LONGEST: usize = 70;
    let s = s.trim();
    let unquoted = ['\'', '"'].iter().find_map(|q| s.strip_prefix(*q)?.strip_suffix(*q).filter(|s| !s.contains(*q)));
    let s = unquoted.unwrap_or(s);
    let mut words = s.split(|c: char| c.is_ascii() && is_blank(c as u8)).filter(|w| !w.is_empty());
    let mut out = words.next().unwrap_or("").to_string();
    for w in words {
        out.push(' ');
        out.push_str(w);
        if out.len() > LONGEST {
            break;
        }
    }
    if out.len() > LONGEST {
        let cut = (0..=LONGEST).rev().find(|&i| out.is_char_boundary(i)).unwrap_or(0);
        out.truncate(cut);
        out.push_str("...");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Evaluates an expression of numbers alone.
    fn value(text: &str) -> f64 {
        fn eval(e: &Parsed) -> f64 {
            match e {
                Expr::Num(n) => *n,
                Expr::Neg(a) => -eval(a),
                Expr::Not(a) => (eval(a) == 0.0) as u8 as f64,
                Expr::Bin(op, a, b) => op.exact(eval(a), eval(b)).unwrap(),
                Expr::If(c, a, b) => {
                    if eval(c) != 0.0 {
                        eval(a)
                    } else {
                        eval(b)
                    }
                }
                Expr::Var(Atom::Call("int", a)) => eval(&a[0]).trunc(),
                Expr::Var(Atom::Call("abs", a)) => eval(&a[0]).abs(),
                e => panic!("{e:?}"),
            }
        }
        eval(&parse(text).unwrap_or_else(|f| panic!("{text}: {}", f.message)))
    }

    #[test]
    fn precedence() {
        for (text, expected) in [
            ("-2^2", -4.0),
            ("2^3^2", 64.0),
            ("2**-1", 0.5),
            ("2*-3^2", -18.0),
            ("2*-3+1", -5.0),
            ("2--1", 3.0),
            ("2 - - 1", 3.0),
            ("+3", 3.0),
            ("1+2*3", 7.0),
            ("(1+2)*3", 9.0),
            ("8/2/2", 2.0),
            ("7 \\ 2", 3.0),
            ("-7 \\ 2 + 1", -2.0),
            ("(-7) \\ 2 + 1", 4.0),
            ("1 - 7 \\ 2", -2.0),
            ("-3 % 2 + 10", 9.0),
            ("1 < 2 == 1", 1.0),
            ("1 > 2 || 3 >= 3 && 1", 1.0),
            ("1 <> 2", 1.0),
            ("(2 = 2)", 1.0),
            ("!1 + 7", 7.0),
            ("!0", 1.0),
            ("1?2:0?3:4", 2.0),
            ("0?2:0?3:4", 4.0),
            ("1+1>1 ? 5 : 6", 5.0),
            // PSpice's signs, with the precedence of the doubled ones.
            ("1 > 2 | 3 >= 3 & 1", 1.0),
            ("1 | 1 & 0", 1.0),
            ("(1 | 1) & 0", 0.0),
            ("0 | 0 || 0 | 1", 1.0),
            ("2 & 3 && 4", 1.0),
            ("1 & 0", 0.0),
            ("0 & 1", 0.0),
            ("0 & 0", 0.0),
            ("0 | 0", 0.0),
            ("0 | 1", 1.0),
            ("~1 + 7", 7.0),
            ("~0", 1.0),
            ("~~5", 1.0),
            ("~(~1&1)", 1.0),
            ("{1+{2*'3'}}", 7.0),
            ("\"-1*-2.071\"", 2.071),
            ("'100.001n'", 100.001e-9),
        ] {
            assert_eq!(value(text), expected, "{text}");
        }
    }

    #[test]
    fn node_names_are_taken_as_they_are() {
        assert_eq!(parse("v(x1.net-3, a<1>)").unwrap(), Expr::Var(Atom::Voltage("x1.net-3", Some("a<1>"))));
        assert_eq!(parse("i(v.x1+)").unwrap(), Expr::Var(Atom::Current("v.x1+")));
        assert_eq!(parse("v").unwrap(), Expr::Var(Atom::Name("v")));
        assert_eq!(parse("f()").unwrap(), Expr::Var(Atom::Call("f", vec![])));
    }

    #[test]
    fn mistakes_are_named() {
        for (text, part) in [
            ("", "expected an expression"),
            ("1+", "expected a value at the end of '1+'"),
            ("1 2", "expected an operator before '2'"),
            ("(1", "expected ')' at the end"),
            ("1)", "expected an operator before ')'"),
            ("a?b", "expected ':'"),
            ("f(1,", "expected a value"),
            ("f(1 2)", "expected ',' or ')' before '2'"),
            ("v()", "expected a node name"),
            ("a & & b", "expected a value before '&'"),
            ("a ~ b", "expected an operator before '~'"),
            ("3*4k7", "'4k7' is not a number"),
            ("a \u{e9}+ $", "expected an operator before"),
        ] {
            let f = parse(text).expect_err(text);
            assert!(f.message.contains(part), "{text}: {}", f.message);
        }
    }

    #[test]
    fn extents() {
        for (text, first) in [
            ("1 w=2", "1"),
            ("a + b c=1", "a + b"),
            ("a+b c=1", "a+b"),
            ("a +b", "a"),
            ("1 -2", "1"),
            ("2 * 3 e=1", "2 * 3"),
            ("{a + b} d=5", "{a + b}"),
            ("'a' * 2 d=5", "'a' * 2"),
            ("rs*((l+dl)/w)*(1-av*max(v(a),v(b))) m=1", "rs*((l+dl)/w)*(1-av*max(v(a),v(b)))"),
            ("sqrt (4) x=1", "sqrt (4)"),
            ("1e-3 -2", "1e-3"),
            ("1e-3-2 x", "1e-3-2"),
            ("a==b ? 1 : 2 c=3", "a==b ? 1 : 2"),
            ("-a off", "-a"),
            ("-1n,2", "-1n"),
            ("4.8.2 x=1", "4.8.2"),
            ("~a & b |c d=5", "~a & b |c"),
        ] {
            assert_eq!(&text[..extent(text, 0).unwrap()], first);
        }
        assert!(extent("(a+b", 0).is_err());
        assert!(extent("'a+b", 0).is_err());
    }

    #[test]
    fn nesting_is_limited() {
        let deep = |n: usize| format!("{}1{}", "(".repeat(n), ")".repeat(n));
        assert!(parse(&deep(MAX_DEPTH - 1)).is_ok());
        assert!(parse(&deep(100_000)).is_err());
        assert!(parse(&"-".repeat(100_000)).is_err());
        assert!(parse(&format!("1{}", "+1".repeat(MAX_DEPTH - 2))).is_ok());
        assert!(parse(&format!("1{}", "+1".repeat(100_000))).is_err());
        assert!(parse(&"1?".repeat(100_000)).is_err());
    }
}
