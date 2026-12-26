/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A line of a block with its variables put in, as words or as the text of an
//! expression.
//!
//! What stands here was found by asking ngspice 47 one line at a time: a comma ends
//! a word, braces and backslashes vanish, quotes keep blanks but not `$`, and a list
//! gives several words, of which the first and the last stick to what they touch.

use crate::variables::Value;
use sumac_post::short;

/// What a `$` can ask for.
pub(crate) trait Known {
    /// `$name`. Without case; what is always there, `$curplot`, is found too.
    fn variable(&self, name: &str) -> Option<Value>;
    /// `$&name`: the numbers of a vector, real parts if it is complex.
    fn vector(&self, name: &str) -> Result<Vec<f64>, String>;
}

/// How a number that is put in is written.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Digits {
    /// Six digits, as ngspice does. For texts and names of files.
    Six,
    /// All it has. ngspice puts six digits into expressions and `alter` too, so that
    /// `let x = $y` is another number than `y`; a number that is worked with stays itself here.
    All,
}

/// One word.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Word {
    pub text: String,
    /// The number itself where the whole word is one that was put in.
    pub number: Option<f64>,
    /// Whether double quotes are in it, which make a text of what looks like a number.
    pub quoted: bool,
    pub parens: Parens,
}

/// The parentheses of a word that make a list. One that stands in quotes or comes out of a
/// variable is a character like others.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Parens {
    /// Whether the word begins with `(`, and whether it ends with `)`.
    pub first: bool,
    pub last: bool,
    /// How many more are opened in it than closed.
    pub open: isize,
}

impl Word {
    /// Puts another one behind it that no blank parts from it.
    pub fn join(&mut self, other: &Word) {
        self.text.push_str(&other.text);
        self.number = None;
        self.quoted |= other.quoted;
        self.parens = Parens { last: other.parens.last, open: self.parens.open + other.parens.open, ..self.parens };
    }
}

/// The most characters, each word counted as one more, that variables may make of a line. A
/// loop with `set x = "$x$x"` in it doubles a text in every round. A waveform of half a million
/// points fits, `echo $&time > file`.
const MOST_TEXT: usize = 10_000_000;

/// Which characters outside quotes end a word and stand for themselves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Split {
    /// Blanks and commas only.
    Blanks,
    /// Also `>` and `>>`, before the name of a file.
    Files,
    /// Also `=`.
    Equals,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Token {
    Word(Word),
    /// `>`, or `>>` for `true`.
    To(bool),
    Equals,
    /// Stands between two of the others when no blank does: `a=b` or `a>b`.
    Glue,
}

/// What stands behind a `$`.
enum Reference<'a> {
    /// Nothing that has a meaning: the `$` is a character.
    Plain,
    Variable { name: &'a str, index: Option<&'a str> },
    Count(&'a str),
    IsSet(&'a str),
    Vector(&'a str),
    Process,
}

/// ngspice hands what stands between two backquotes to a shell and puts in what that prints,
/// within quotes of either kind and behind a backslash too.
fn no_program(line: &str, wrong: &mut Vec<String>) {
    if line.contains('`') {
        wrong.push("a deck starts no other program, which '`' asks for".into());
    }
}

/// Splits a line into words. What cannot be put in is told in `wrong` and leaves
/// nothing in its place.
pub(crate) fn tokens(line: &str, split: Split, known: &dyn Known, digits: Digits, wrong: &mut Vec<String>) -> Vec<Token> {
    no_program(line, wrong);
    let mut out = Out::default();
    let mut depth = 0usize;
    let mut braces = 0usize;
    let mut rest = line;
    while let Some(c) = out.next(rest) {
        let after = &rest[c.len_utf8()..];
        rest = after;
        match c {
            c if c.is_whitespace() => out.end(),
            ',' if depth == 0 && out.word.is_some() => out.end(),
            '"' | '\'' => match after.find(c) {
                Some(n) => {
                    out.piece("");
                    if let Some(w) = &mut out.word {
                        w.quoted |= c == '"';
                    }
                    quoted(&after[..n], known, digits, wrong, &mut out);
                    rest = &after[n + 1..];
                }
                None => out.piece(c.encode_utf8(&mut [0; 4])),
            },
            '\\' => {
                // It goes, and protects nothing but a quote or another one.
                if let Some(c) = after.chars().next().filter(|c| "\\\"'".contains(*c)) {
                    out.piece(&after[..c.len_utf8()]);
                    rest = &after[c.len_utf8()..];
                }
            }
            '{' => match closing(after) {
                Some(inside) if has_comma(inside) => {
                    wrong.push(format!("'{{{inside}}}': braces with a comma in them are not taken here, nor by ngspice"));
                    rest = &after[inside.len() + 1..];
                }
                Some(_) => braces += 1,
                None => wrong.push("a '{' without its '}'".into()),
            },
            '}' if braces > 0 => braces -= 1,
            '}' => wrong.push("a '}' without its '{'".into()),
            '>' if split == Split::Files => {
                out.end();
                let twice = after.strip_prefix('>');
                rest = twice.unwrap_or(after);
                out.tokens.push(Token::To(twice.is_some()));
            }
            '=' if split == Split::Equals => {
                if out.word.is_some() {
                    out.end();
                    out.tokens.push(Token::Glue);
                }
                out.tokens.push(Token::Equals);
                if after.starts_with(|c: char| !c.is_whitespace()) {
                    out.tokens.push(Token::Glue);
                }
            }
            '$' => rest = reference(after, known, digits, wrong, &mut out),
            c => {
                match c {
                    '(' | '[' => depth += 1,
                    ')' | ']' => depth = depth.saturating_sub(1),
                    _ => {}
                }
                out.typed(c);
            }
        }
    }
    out.end();
    if out.full() {
        wrong.push(too_long());
        return Vec::new();
    }
    out.tokens
}

fn too_long() -> String {
    format!("the line has more than {MOST_TEXT} characters once its variables are put in")
}

/// The words of a line alone.
pub(crate) fn words(line: &str, known: &dyn Known, digits: Digits, wrong: &mut Vec<String>) -> Vec<Word> {
    tokens(line, Split::Blanks, known, digits, wrong).into_iter().filter_map(Token::word).collect()
}

impl Token {
    pub fn word(self) -> Option<Word> {
        match self {
            Token::Word(w) => Some(w),
            _ => None,
        }
    }
}

/// The text of an expression: variables put in with all their digits, braces gone,
/// quotes kept.
pub(crate) fn expression(line: &str, known: &dyn Known, wrong: &mut Vec<String>) -> String {
    no_program(line, wrong);
    let mut text = String::new();
    let mut open: Vec<usize> = Vec::new();
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        rest = after;
        match c {
            '\\' => {}
            '{' => open.push(text.len()),
            '}' => match open.pop() {
                Some(from) if !may_drop_braces(&text[..from], &text[from..], after) => wrong.push(format!(
                    "'{{{}}}': braces do not group in a block, ngspice drops them and works out what is left. Write '( )'",
                    &text[from..]
                )),
                Some(_) => {}
                None => wrong.push("a '}' without its '{'".into()),
            },
            '$' => {
                let mut out = Out::default();
                rest = reference(after, known, Digits::All, wrong, &mut out);
                out.end();
                let words: Vec<String> = out.tokens.into_iter().filter_map(Token::word).map(|w| w.text).collect();
                text.push_str(&words.join(" "));
                if text.len() > MOST_TEXT {
                    wrong.push(too_long());
                    return String::new();
                }
            }
            c => text.push(c),
        }
    }
    if !open.is_empty() {
        wrong.push("a '{' without its '}'".into());
    }
    text
}

/// Whether an expression keeps its meaning when the braces around `inside` go.
fn may_drop_braces(before: &str, inside: &str, after: &str) -> bool {
    let inside = inside.trim();
    let mut last = ' ';
    // A sign at the beginning or in `1e-3` joins nothing.
    let joins = inside.char_indices().any(|(k, c)| {
        let sign = matches!(c, '+' | '-') && (k == 0 || matches!(last, 'e' | 'E') && inside.starts_with(|c: char| c.is_ascii_digit() || c == '.'));
        last = c;
        (!sign && "+-*/%^<>=&|?:~".contains(c)) || c.is_whitespace()
    });
    let (before, after) = (before.trim_end(), after.trim_start());
    !joins || ((before.is_empty() || before.ends_with(['=', '<', '>', '(', ',', '['])) && (after.is_empty() || after.starts_with(['=', '<', '>', ')', ',', ']'])))
}

/// The words as they are made.
#[derive(Default)]
struct Out {
    tokens: Vec<Token>,
    word: Option<Word>,
    /// How many pieces the word has, to know whether it is one number and no more.
    pieces: usize,
    /// How many characters and words there are.
    length: usize,
}

impl Out {
    fn full(&self) -> bool {
        self.length > MOST_TEXT
    }
    /// The next character of a line, as long as there is room for it.
    fn next(&self, rest: &str) -> Option<char> {
        rest.chars().next().filter(|_| !self.full())
    }
    fn piece(&mut self, text: &str) {
        self.length += text.len();
        let word = self.word.get_or_insert_with(Word::default);
        word.text.push_str(text);
        word.parens.last = false;
        self.pieces += 1;
    }
    /// A character that stands outside quotes.
    fn typed(&mut self, c: char) {
        let first = self.word.is_none() && c == '(';
        self.piece(c.encode_utf8(&mut [0; 4]));
        if let Some(Word { parens, .. }) = &mut self.word {
            parens.first |= first;
            parens.last = c == ')';
            parens.open += isize::from(c == '(') - isize::from(c == ')');
        }
    }
    fn end(&mut self) {
        if let Some(mut w) = self.word.take() {
            if self.pieces != 1 {
                w.number = None;
            }
            self.tokens.push(Token::Word(w));
            self.length += 1;
        }
        self.pieces = 0;
    }
    fn value(&mut self, value: &Value, digits: Digits) {
        match value {
            Value::List(items) => {
                for (k, item) in items.iter().enumerate() {
                    if self.full() {
                        break;
                    }
                    if k > 0 {
                        self.end();
                    }
                    self.value(item, digits);
                }
            }
            value => {
                self.piece(&value.text(digits));
                if let (Some(x), Some(w)) = (value.number(), &mut self.word) {
                    w.number = Some(x);
                }
            }
        }
    }
}

/// What stands between quotes: one stretch, whatever is put in.
fn quoted(inside: &str, known: &dyn Known, digits: Digits, wrong: &mut Vec<String>, out: &mut Out) {
    let mut rest = inside;
    let mut braces = 0usize;
    while let Some(c) = out.next(rest) {
        let after = &rest[c.len_utf8()..];
        rest = after;
        match c {
            '{' if closing(after).is_some_and(|i| !has_comma(i)) => braces += 1,
            '}' if braces > 0 => braces -= 1,
            '$' => {
                let mut part = Out::default();
                rest = reference(after, known, digits, wrong, &mut part);
                part.end();
                for (k, token) in part.tokens.iter().enumerate() {
                    if let Token::Word(w) = token {
                        out.piece(if k > 0 { " " } else { "" });
                        out.piece(&w.text);
                    }
                }
            }
            c => out.piece(c.encode_utf8(&mut [0; 4])),
        }
    }
}

/// The text up to the `}` that closes a brace just opened.
fn closing(text: &str) -> Option<&str> {
    let mut depth = 0;
    for (k, c) in text.char_indices() {
        match c {
            '{' => depth += 1,
            '}' if depth == 0 => return Some(&text[..k]),
            '}' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Whether there is a comma outside parentheses.
fn has_comma(text: &str) -> bool {
    let mut depth = 0;
    text.chars().any(|c| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        c == ',' && depth == 0
    })
}

/// Puts in what the text behind a `$` asks for, and gives what is left of the text.
fn reference<'a>(text: &'a str, known: &dyn Known, digits: Digits, wrong: &mut Vec<String>, out: &mut Out) -> &'a str {
    let (what, rest) = what_is_asked(text);
    match what {
        Reference::Plain => out.piece("$"),
        Reference::Process => wrong.push("'$$', the number of a process, is not given here: it would differ from run to run".into()),
        Reference::IsSet(name) => out.piece(if known.variable(name).is_some() { "1" } else { "0" }),
        Reference::Count(name) => match known.variable(name) {
            Some(Value::List(items)) => out.piece(&items.len().to_string()),
            Some(_) => out.piece("1"),
            None => wrong.push(no_variable(name, known)),
        },
        Reference::Vector(name) => match known.vector(name) {
            // Two characters at least for each: more of them would only make the line too long.
            Ok(numbers) => out.value(&Value::List(numbers.into_iter().take(MOST_TEXT).map(|x| Value::Written(short(x), x)).collect()), digits),
            Err(why) => wrong.push(why),
        },
        Reference::Variable { name, index } => match (known.variable(name), index) {
            (None, _) => wrong.push(no_variable(name, known)),
            (Some(value), None) => out.value(&value, digits),
            (Some(value), Some(index)) => {
                // `$list[$k]` is written often.
                let inside: Vec<String> = words(index, known, Digits::Six, wrong).into_iter().map(|w| w.text).collect();
                match range(&inside.concat()) {
                    Some((first, last)) => out.value(&Value::List(pick(value, first, last)), digits),
                    None => wrong.push(format!("'${name}[{index}]': the place in a list is a number, counted from 1, or two with '-' between them")),
                }
            }
        },
    }
    rest
}

fn no_variable(name: &str, known: &dyn Known) -> String {
    // The two characters are part of a name, which nobody expects of `$out-$k` or `$k.`.
    match name.find(['-', '.']).filter(|n| known.variable(&name[..*n]).is_some()) {
        Some(n) => format!("there is no variable '{name}': '{}' belongs to the name. Write '{{${}}}{}'", &name[n..n + 1], &name[..n], &name[n..]),
        None => format!("there is no variable '{name}'"),
    }
}

/// `2`, `2-3`, `3-1`, `-2`, `2-`: first and last place, counted from 1.
fn range(text: &str) -> Option<(usize, usize)> {
    let text = text.trim();
    let number = |t: &str| t.trim().parse::<f64>().ok().filter(|x| *x >= 0.0 && x.fract() == 0.0 && *x < 1e9).map(|x| x as usize);
    match text.split_once('-') {
        Some((a, b)) if a.trim().is_empty() && b.trim().is_empty() => None,
        Some((a, b)) => {
            let first = if a.trim().is_empty() { Some(1) } else { number(a) };
            let last = if b.trim().is_empty() { Some(usize::MAX) } else { number(b) };
            Some((first?, last?))
        }
        None => number(text).map(|n| (n, n)),
    }
}

/// The items from one place to another, backwards if the second comes first. ngspice
/// takes 0 for 1 and gives nothing for what lies behind the end.
fn pick(value: Value, first: usize, last: usize) -> Vec<Value> {
    let items = match value {
        Value::List(items) => items,
        value => vec![value],
    };
    let (first, last) = (first.max(1), last.max(1));
    let (low, high) = (first.min(last), first.max(last).min(items.len()));
    let mut out: Vec<Value> = if low > high { Vec::new() } else { items[low - 1..high].to_vec() };
    if first > last {
        out.reverse();
    }
    out
}

fn what_is_asked(text: &str) -> (Reference<'_>, &str) {
    let name = |t: &str| t.find(|c: char| !(c.is_alphanumeric() || "_.-".contains(c))).unwrap_or(t.len());
    let mut chars = text.chars();
    match chars.next() {
        Some('$') => (Reference::Process, &text[1..]),
        Some('&') => {
            let n = vector_name(&text[1..]);
            if n == 0 {
                return (Reference::Vector(""), &text[1..]);
            }
            (Reference::Vector(&text[1..1 + n]), &text[1 + n..])
        }
        Some(c @ ('#' | '?')) => {
            let n = name(&text[1..]);
            if n == 0 {
                return (Reference::Plain, text);
            }
            let found = &text[1..1 + n];
            (if c == '#' { Reference::Count(found) } else { Reference::IsSet(found) }, &text[1 + n..])
        }
        _ => {
            let n = name(text);
            if n == 0 {
                return (Reference::Plain, text);
            }
            let (found, rest) = text.split_at(n);
            // Not `]` of an index within the index.
            let index = rest.strip_prefix('[').and_then(|inside| {
                let mut depth = 0;
                inside.char_indices().find(|(_, c)| {
                    match c {
                        '[' => depth += 1,
                        ']' => depth -= 1,
                        _ => {}
                    }
                    depth < 0
                }).map(|(k, _)| (&inside[..k], &inside[k + 1..]))
            });
            match index {
                Some((index, rest)) => (Reference::Variable { name: found, index: Some(index) }, rest),
                None => (Reference::Variable { name: found, index: None }, rest),
            }
        }
    }
}

/// How long the name of a vector is: `v(out)`, `op1.a`, `v1#branch`, `@m1[id]`.
fn vector_name(text: &str) -> usize {
    let device = text.starts_with('@');
    let plain = |t: &str| t.find(|c: char| !(c.is_alphanumeric() || "_.#".contains(c) || device && c == ':')).unwrap_or(t.len());
    let start = usize::from(device);
    let n = start + plain(&text[start..]);
    let close = match text[n..].chars().next() {
        Some('(') if !device && n > 0 => ')',
        Some('[') if device => ']',
        _ => return n,
    };
    text[n..].find(close).map_or(n, |k| n + k + 1)
}

/// A number with all its digits, in a form that every part of the program reads back
/// as the same number.
pub(crate) fn full(x: f64) -> String {
    if x == 0.0 || (1e-3..1e15).contains(&x.abs()) {
        format!("{x}")
    } else {
        format!("{x:e}")
    }
}

/// A number as the words ask for it.
pub(crate) fn number(x: f64, digits: Digits) -> String {
    match digits {
        Digits::Six => short(x),
        Digits::All => full(x),
    }
}
