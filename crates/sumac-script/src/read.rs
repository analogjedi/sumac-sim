/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! From the lines of a block to its statements. Nothing is worked out here, so a
//! block that does not hold together is refused before anything has run.

use sumac_post::Problem;

/// How deep `if` and loops may stand in one another. Written by hand nobody comes
/// near it; it keeps a damaged file from using up the stack.
const DEEPEST: usize = 100;

/// One line of a block and where it stands, `deck.cir:12`.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub place: String,
    pub text: String,
}

/// A block that has been read.
#[derive(Clone, Debug)]
pub struct Script {
    pub(crate) body: Vec<Statement>,
    /// Quantities of devices that the block names, `@m1[id]`. An analysis records
    /// only what it is told to, so this must be known before the first one.
    quantities: Vec<String>,
}

impl Script {
    /// The quantities of devices the block names, `@m1[id]`, without case and each once. A `*`
    /// in the name of a device stands for what a variable puts in there: `@m*[id]`.
    pub fn quantities(&self) -> &[String] {
        &self.quantities
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Statement {
    pub place: String,
    /// Its own number in the block: the rounds of a loop are counted under it.
    pub number: usize,
    pub what: What,
}

/// Texts are as written, less comments: variables are put in when the statement
/// is reached, every time anew.
#[derive(Clone, Debug)]
pub(crate) enum What {
    Command(String),
    If { condition: String, then: Vec<Statement>, other: Vec<Statement> },
    /// `first` asks before the first round, `while`; without it `dowhile`.
    While { condition: String, first: bool, body: Vec<Statement> },
    Repeat { times: String, body: Vec<Statement> },
    Foreach { words: String, body: Vec<Statement> },
    Break(String),
    Continue(String),
    Label(String),
    Goto(String),
    /// Something that is wrong where it stands, and why. ngspice says so when it
    /// gets there and goes on, so it is no reason to refuse the block.
    Wrong(String),
}

/// A statement whose `end` has not come yet.
struct Open {
    place: String,
    number: usize,
    word: &'static str,
    rest: String,
    /// The statements so far, and those before `else`.
    body: Vec<Statement>,
    then: Option<Vec<Statement>>,
}

impl Open {
    fn close(self) -> Statement {
        let what = match self.word {
            "if" => match self.then {
                Some(then) => What::If { condition: self.rest, then, other: self.body },
                None => What::If { condition: self.rest, then: self.body, other: Vec::new() },
            },
            "repeat" => What::Repeat { times: self.rest, body: self.body },
            "foreach" => What::Foreach { words: self.rest, body: self.body },
            word => What::While { condition: self.rest, first: word == "while", body: self.body },
        };
        Statement { place: self.place, number: self.number, what }
    }
}

/// Reads a block. `warn` is told what ngspice passes over without a word.
pub fn read(lines: &[Line], warn: &mut dyn FnMut(String)) -> Result<Script, Problem> {
    let mut open: Vec<Open> = Vec::new();
    let mut body: Vec<Statement> = Vec::new();
    let mut quantities = Vec::new();
    let lines = joined(lines);
    let values = values(&lines);
    for (number, (place, text)) in lines.into_iter().enumerate() {
        find_quantities(&text, &values, &mut quantities);
        let (word, rest) = first_word(&text);
        let word = word.to_ascii_lowercase();
        let rest = rest.trim().to_string();
        let what = match word.as_str() {
            "if" | "while" | "dowhile" | "repeat" | "foreach" => {
                if open.len() == DEEPEST {
                    return Err(Problem::new(format!("{place}: more than {DEEPEST} loops and conditions within one another")));
                }
                let word = ["if", "while", "dowhile", "repeat", "foreach"].into_iter().find(|w| *w == word).unwrap_or("if");
                open.push(Open { place, number, word, rest, body: Vec::new(), then: None });
                continue;
            }
            "else" => match open.last_mut() {
                Some(o) if o.word == "if" && o.then.is_none() => {
                    o.then = Some(std::mem::take(&mut o.body));
                    if !rest.is_empty() {
                        warn(format!("{place}: 'else' takes no condition, as in ngspice: '{rest}' is not read. Write 'if' on a line of its own, with an 'end' of its own"));
                    }
                    continue;
                }
                _ => What::Wrong("there is no 'if' that this 'else' belongs to".into()),
            },
            // ngspice takes the four long words for `end`, whatever they close.
            "end" | "endif" | "endwhile" | "endrepeat" | "endforeach" => match open.pop() {
                Some(o) => {
                    let closed = o.close();
                    open.last_mut().map_or(&mut body, |o| &mut o.body).push(closed);
                    continue;
                }
                None => What::Wrong(format!("there is nothing that this '{word}' ends")),
            },
            "break" => What::Break(rest),
            "continue" => What::Continue(rest),
            "label" => What::Label(rest.to_lowercase()),
            "goto" => What::Goto(rest),
            _ => What::Command(text.trim().to_string()),
        };
        open.last_mut().map_or(&mut body, |o| &mut o.body).push(Statement { place, number, what });
    }
    match open.pop() {
        Some(o) => Err(Problem::new(format!("{}: this '{}' has no 'end'", o.place, o.word))),
        None => Ok(Script { body, quantities }),
    }
}

/// The lines without comments, a line that begins with `+` joined to the one before.
fn joined(lines: &[Line]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for l in lines {
        let text = l.text.trim_start();
        if text.starts_with('*') || text.starts_with('#') {
            continue;
        }
        match (text.strip_prefix('+'), out.last_mut()) {
            (Some(more), Some((_, before))) => {
                before.push(' ');
                before.push_str(uncommented(more).trim());
            }
            (Some(more), None) => out.push((l.place.clone(), uncommented(more).trim().to_string())),
            (None, _) => out.push((l.place.clone(), uncommented(text).trim_end().to_string())),
        }
    }
    out.retain(|(_, text)| !text.trim().is_empty());
    out
}

/// The line up to its comment, which begins with `;`, `//`, or `$` and a blank,
/// but not inside quotes. A quote that is never closed is a character like any other.
fn uncommented(text: &str) -> &str {
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            q @ (b'"' | b'\'') => {
                if let Some(n) = b[i + 1..].iter().position(|&c| c == q) {
                    i += n + 1;
                }
            }
            b';' => return &text[..i],
            b'/' if b.get(i + 1) == Some(&b'/') => return &text[..i],
            b'$' if b.get(i + 1).is_some_and(|c| c.is_ascii_whitespace()) => return &text[..i],
            _ => {}
        }
        i += 1;
    }
    text
}

/// The first word and the rest. `if(x)` is an `if` too.
fn first_word(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    let end = text.find(|c: char| c.is_whitespace()).unwrap_or(text.len());
    let word = &text[..end];
    match word.find('(') {
        Some(n) if ["if", "while", "dowhile"].iter().any(|w| w.eq_ignore_ascii_case(&word[..n])) => text.split_at(n),
        _ => text.split_at(end),
    }
}

/// Every `@name[quantity]` in the text. An analysis has to know them before it runs. Which
/// devices a name with a `*` means is seen in the circuit; the quantity that a variable puts in,
/// `@m1[$q]`, is one of the words that the block has for its variables.
fn find_quantities(text: &str, values: &[String], found: &mut Vec<String>) {
    let mut rest = text;
    while let Some(at) = rest.find('@') {
        rest = &rest[at + 1..];
        let Some((name, length)) = with_stars(rest, "_.:#-+") else { continue };
        let Some(inside) = rest[length..].strip_prefix('[') else { continue };
        let Some((what, length)) = with_stars(inside, "_") else { continue };
        if name.is_empty() || what.is_empty() || !inside[length..].starts_with(']') {
            continue;
        }
        let whats = match what.matches('*').count() {
            0 => vec![what],
            1 => values.iter().map(|v| what.replace('*', v)).collect(),
            _ => continue,
        };
        for what in whats {
            let quantity = format!("@{name}[{what}]").to_lowercase();
            if !found.contains(&quantity) {
                found.push(quantity);
            }
        }
    }
}

/// A name of letters, digits and `other` with a `*` for each variable in it, and how long it is
/// in the text. `$d[id]` is none: that asks for an item of a list.
fn with_stars(text: &str, other: &str) -> Option<(String, usize)> {
    let mut name = String::new();
    let mut k = 0;
    while let Some(c) = text[k..].chars().next() {
        let after = &text[k + c.len_utf8()..];
        match c {
            '{' => {
                let inside = &after[..after.find('}')?];
                name.push_str(if inside.contains('$') { "*" } else { inside });
                k += inside.len() + 2;
            }
            '$' => {
                let n = after.find(|c: char| !(c.is_alphanumeric() || "_.-&".contains(c))).unwrap_or(after.len());
                if n == 0 || after[n..].starts_with('[') {
                    return None;
                }
                name.push('*');
                k += 1 + n;
            }
            c if c.is_alphanumeric() || other.contains(c) => {
                name.push(c);
                k += c.len_utf8();
            }
            _ => break,
        }
    }
    Some((name, k))
}

/// The words that `foreach` and `set` have for variables.
fn values(lines: &[(String, String)]) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for (_, text) in lines {
        let (word, rest) = first_word(text);
        if ["foreach", "set", "setcs"].iter().any(|w| w.eq_ignore_ascii_case(word)) {
            // Behind the name of the variable.
            for value in rest.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|v| !v.is_empty()).skip(1) {
                if !found.iter().any(|f| f == value) {
                    found.push(value.into());
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<Line> {
        text.lines().enumerate().map(|(k, l)| Line { place: format!("d:{}", k + 1), text: l.into() }).collect()
    }

    #[test]
    fn comments_end_where_ngspice_ends_them() {
        let cases = [
            ("echo a ; b", "echo a "),
            ("echo 5$ now", "echo 5"),
            ("echo a$", "echo a$"),
            ("echo $a$ b", "echo $a"),
            ("echo \"a;b // $ c\" ; d", "echo \"a;b // $ c\" "),
            ("echo 'a;b' // c", "echo 'a;b' "),
            ("echo don't ; stop", "echo don't "),
            ("let x = a/b", "let x = a/b"),
        ];
        for (text, expected) in cases {
            assert_eq!(uncommented(text), expected);
        }
    }

    #[test]
    fn lines_are_joined() {
        let text = "* title\nlet a = 1 ; one\n* between\n  + + 2\n\n # c\necho\n";
        assert_eq!(joined(&lines(text)), [("d:2".to_string(), "let a = 1 + 2".to_string()), ("d:7".to_string(), "echo".to_string())]);
    }

    #[test]
    fn a_block_that_does_not_hold_together() {
        let error = |text: &str| read(&lines(text), &mut |_| {}).unwrap_err().message;
        assert_eq!(error("echo\nif 1\nwhile 0\nend\n"), "d:2: this 'if' has no 'end'");
        assert_eq!(error("foreach a b\n"), "d:1: this 'foreach' has no 'end'");
        assert_eq!(error(&"if 1\n".repeat(200)), "d:101: more than 100 loops and conditions within one another");
        let mut said = Vec::new();
        let script = read(&lines("if 0\nelse if 1\nend\nend\nelse\n"), &mut |w| said.push(w)).unwrap();
        assert_eq!(said, ["d:2: 'else' takes no condition, as in ngspice: 'if 1' is not read. Write 'if' on a line of its own, with an 'end' of its own"]);
        assert!(matches!(&script.body[1].what, What::Wrong(w) if w == "there is nothing that this 'end' ends"), "{:?}", script.body);
        assert!(matches!(&script.body[2].what, What::Wrong(w) if w == "there is no 'if' that this 'else' belongs to"));
    }

    #[test]
    fn quantities_are_found() {
        let found = |text: &str| read(&lines(text), &mut |_| {}).unwrap().quantities().to_vec();
        assert_eq!(found("print @M1[id]*2 @m.x1.m2[gm]\nif @m1[ID] > $x\nend\nlet a = @{$n}[id] + @r1\n"), ["@m1[id]", "@m.x1.m2[gm]", "@*[id]"]);
        assert_eq!(found("foreach q gm Id\nprint @m1[$q] @m.x{$k}.m{1}[c{$q}] @m{$&n}[{$q}]\nend"),
            ["@m1[gm]", "@m1[id]", "@m.x*.m1[cgm]", "@m.x*.m1[cid]", "@m*[gm]", "@m*[id]"]);
        // An item of a list, and what belongs together only by chance.
        assert_eq!(found("set q = gm\nprint @$d[id] @m1[$q[1]] @m1[$q$q] @{$d @[id] a@example.com"), [""; 0]);
    }
}
