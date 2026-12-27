/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Files as the rest of the reader sees them: one stretch of text per
//! statement, with comments and continuation marks gone.
//!
//! A process kit is millions of characters long, nearly all of it never used.
//! So the text is cleaned where it stands instead of being copied: comments and
//! continuation marks are overwritten with spaces, and a line break inside a
//! statement by [`JOIN`]. Nothing moves, which has two benefits. A statement is
//! simply a slice of the file, and the line number of any word, needed only for
//! messages, can be counted from its position.

use crate::block::{is_card, Aside};
use crate::number::{signed, Place};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::OnceLock;

/// Stands for a line break inside a statement. A vertical tab, which counts as
/// a blank and has no use in a netlist.
pub(crate) const JOIN: u8 = 0x0b;

/// A file after cleaning.
#[derive(Debug)]
pub(crate) struct SourceFile {
    pub path: PathBuf,
    pub text: String,
    /// Start and end of each statement in `text`.
    pub statements: Vec<(u32, u32)>,
    /// The lines of the `.control` blocks, of which nothing is left in `text`.
    pub blocks: Vec<Aside>,
    /// Where lines end. Only messages need it, but there may be thousands.
    line_ends: OnceLock<Vec<u32>>,
}

/// A piece of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Span {
    pub file: u32,
    pub start: u32,
    pub end: u32,
}

/// What is wrong with a file, and how far into it.
pub(crate) struct Bad {
    pub offset: usize,
    pub message: String,
}

impl SourceFile {
    /// `skip_title` leaves out the first line, which SPICE takes as the title.
    pub fn new(path: PathBuf, bytes: Vec<u8>, skip_title: bool) -> Result<Self, (usize, String)> {
        if bytes.contains(&0) {
            return Err((0, "this is not a text file".into()));
        }
        if bytes.len() >= u32::MAX as usize {
            return Err((0, "the file is larger than 4 GB".into()));
        }
        // Files with accents in an older encoding are still readable: outside
        // comments, everything that matters is ASCII.
        let text = String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
        let mut bytes = text.into_bytes();
        if bytes.starts_with(b"\xef\xbb\xbf") {
            bytes[..3].fill(b' ');
        }
        if bytes.contains(&JOIN) {
            for b in &mut bytes {
                if *b == JOIN {
                    *b = b' ';
                }
            }
        }
        if !bytes.contains(&b'\n') {
            for b in &mut bytes {
                if *b == b'\r' {
                    *b = b'\n';
                }
            }
        }
        match clean(&mut bytes, skip_title) {
            Ok((statements, blocks)) => {
                // Only whole characters were overwritten, so this cannot lose anything.
                let text = String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
                Ok(SourceFile { path, text, statements, blocks, line_ends: OnceLock::new() })
            }
            Err(bad) => Err((1 + line_ends(&bytes[..bad.offset]).count(), bad.message)),
        }
    }

    /// A file that holds no statements but the points of a waveform. `None` if that is no text.
    pub fn table(path: PathBuf, mut bytes: Vec<u8>) -> Option<Self> {
        if bytes.starts_with(b"\xef\xbb\xbf") {
            bytes[..3].fill(b' ');
        }
        // This would count as the end of a line.
        bytes.iter_mut().filter(|b| **b == JOIN).for_each(|b| *b = b' ');
        let text = String::from_utf8(bytes).ok().filter(|t| !t.contains('\0'))?;
        Some(SourceFile { path, text, statements: Vec::new(), blocks: Vec::new(), line_ends: OnceLock::new() })
    }

    /// Line number, from 1, of a position in `text`.
    pub fn line_at(&self, offset: usize) -> usize {
        let ends = self.line_ends.get_or_init(|| line_ends(self.text.as_bytes()).collect());
        1 + ends.partition_point(|&e| (e as usize) < offset)
    }
}

fn line_ends(text: &[u8]) -> impl Iterator<Item = u32> + '_ {
    text.iter().enumerate().filter(|(_, &b)| b == b'\n' || b == JOIN).map(|(i, _)| i as u32)
}

pub(crate) fn is_blank(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | JOIN | 0x0c)
}

/// Start and end of each statement, and what was set aside.
type Cleaned = (Vec<(u32, u32)>, Vec<Aside>);

fn clean(text: &mut [u8], skip_title: bool) -> Result<Cleaned, Bad> {
    let mut statements: Vec<(u32, u32)> = Vec::new();
    let mut blocks: Vec<Aside> = Vec::new();
    // Where the text of the latest statement ends, and the quote it left open.
    let mut content_end = 0;
    let mut quote = 0;
    // Whether the latest line asked to be continued with a double backslash.
    let mut unfinished = false;

    let mut at = 0;
    if skip_title {
        at = end_of_line(text, 0) + 1;
    }
    while at < text.len() {
        let Some(first) = (at..text.len()).find(|&i| text[i] == b'\n' || !is_blank(text[i])) else { break };
        let c = text[first];
        if c == b'\n' {
            at = first + 1;
            continue;
        }
        if matches!(c, b'*' | b'#' | b'$' | b';') || text[first..].starts_with(b"//") {
            at = end_of_line(text, first) + 1;
            continue;
        }

        let plus = c == b'+';
        let joined = plus || unfinished;
        if joined {
            if statements.is_empty() {
                return Err(Bad { offset: first, message: "'+' continues a line, but there is no line before it".into() });
            }
            for b in &mut text[content_end..first + plus as usize] {
                *b = if matches!(*b, b'\n' | JOIN) { JOIN } else { b' ' };
            }
        } else {
            quote = 0;
        }

        let start = first + plus as usize;
        let is_file_name = !joined && names_a_file(&text[start..]);
        let (content, line_end) = strip_comment(text, start, &mut quote, is_file_name);
        text[content..line_end].fill(b' ');
        let mut end = trimmed(text, start, content);
        unfinished = end >= start + 2 && &text[end - 2..end] == b"\\\\";
        if unfinished {
            text[end - 2..end].fill(b' ');
            end = trimmed(text, start, end);
        }
        match statements.last_mut() {
            Some(last) if joined => last.1 = last.1.max(end as u32),
            _ => statements.push((start as u32, end as u32)),
        }
        content_end = end;
        at = line_end + 1;
        if c == b'.' && is_card(&text[first..], b".control") {
            let lines = set_aside(text, &mut at);
            blocks.push(Aside { statement: statements.len() - 1, lines });
        }
    }

    // Everything but file names is read without regard to case.
    for &(start, end) in &statements {
        let s = &mut text[start as usize..end as usize];
        if names_a_file(s) || has_prefix(s, b".title") {
            continue;
        }
        let name = table_name(s).unwrap_or(0..0);
        s[..name.start].make_ascii_lowercase();
        s[name.end..].make_ascii_lowercase();
    }
    Ok((statements, blocks))
}

/// Takes the lines from `at` to the next `.endc` out of the text, or all that
/// are left, and moves `at` behind them.
fn set_aside(text: &mut [u8], at: &mut usize) -> Vec<(u32, String)> {
    let mut lines = Vec::new();
    while *at < text.len() {
        let end = end_of_line(text, *at);
        let first = (*at..end).find(|&i| !is_blank(text[i])).unwrap_or(end);
        if is_card(&text[first..], b".endc") {
            break;
        }
        let line = String::from_utf8_lossy(&text[*at..end]);
        lines.push((*at as u32, line.trim_end_matches('\r').to_string()));
        text[*at..end].fill(b' ');
        *at = end + 1;
    }
    lines
}

fn end_of_line(text: &[u8], from: usize) -> usize {
    text[from..].iter().position(|&b| b == b'\n').map_or(text.len(), |n| from + n)
}

/// Position just after the last non-blank character of `text[start..end]`.
fn trimmed(text: &[u8], start: usize, end: usize) -> usize {
    (start..end).rev().find(|&i| !is_blank(text[i])).map_or(start, |i| i + 1)
}

fn has_prefix(s: &[u8], prefix: &[u8]) -> bool {
    s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix)
}

fn names_a_file(s: &[u8]) -> bool {
    has_prefix(s, b".inc") || has_prefix(s, b".lib")
}

/// Where a source has the name of the file with the points of its `pwl`, with quotes if there are
/// any: after `pwl file=` or `pwl file`, with or without a bracket.
pub(crate) fn table_name(s: &[u8]) -> Option<Range<usize>> {
    if !matches!(s.first(), Some(b'v' | b'V' | b'i' | b'I')) {
        return None;
    }
    let separates = |b: u8| is_blank(b) || matches!(b, b',' | b'(' | b')' | b'=');
    let skip = |from: usize, which: &dyn Fn(u8) -> bool| s[from..].iter().position(|&b| !which(b)).map_or(s.len(), |n| from + n);
    let word_end = |from: usize| match s[from] {
        q @ (b'\'' | b'"') => s[from + 1..].iter().position(|&b| b == q).map_or(s.len(), |n| from + n + 2),
        b'{' => s[from..].iter().position(|&b| b == b'}').map_or(s.len(), |n| from + n + 1),
        _ => skip(from, &|b| !separates(b)),
    };
    let (mut at, mut words) = (0, 0);
    loop {
        let from = skip(at, &separates);
        if from == s.len() {
            return None;
        }
        // Before this come the name and the nodes, which may be called anything. After a `=` it is
        // the function of this name.
        let is_value = s[at..from].contains(&b'=');
        at = word_end(from);
        words += 1;
        if words > 3 && !is_value && s[from..at].eq_ignore_ascii_case(b"pwl") {
            break;
        }
    }
    let from = skip(at, &|b| is_blank(b) || b == b'(');
    let to = skip(from, &|b| !separates(b));
    if !s[from..to].eq_ignore_ascii_case(b"file") {
        return None;
    }
    let mut start = skip(to, &is_blank);
    let equals = s.get(start) == Some(&b'=');
    if equals {
        start = skip(start + 1, &is_blank);
    }
    let end = match s.get(start)? {
        b'\'' | b'"' => word_end(start),
        _ => skip(start, &|b| !is_blank(b) && !matches!(b, b',' | b'(' | b')')),
    };
    // `pwl(file 1 2n 3)` begins with a parameter called `file`.
    let number = || std::str::from_utf8(&s[start..end]).is_ok_and(|w| signed(&w.to_ascii_lowercase(), Place::Value).is_some());
    (end > start && (equals || !number())).then_some(start..end)
}

/// Finds the end of the statement text on this line and the end of the line.
/// Comments start with `;`, with `//`, or with a `$` that follows a blank or a
/// comma, unless they are inside quotes.
fn strip_comment(text: &mut [u8], from: usize, quote: &mut u8, file_name: bool) -> (usize, usize) {
    let mut i = from;
    while i < text.len() {
        let b = text[i];
        // Nearly every character is none of the special ones.
        if !SPECIAL[b as usize] {
            i += 1;
            continue;
        }
        match b {
            b'\n' => return (i, i),
            b'\'' | b'"' => {
                if *quote == 0 {
                    *quote = b;
                } else if *quote == b {
                    *quote = 0;
                }
            }
            _ if *quote != 0 => {}
            b';' => return (i, end_of_line(text, i)),
            // In front of a file name it is part of a variable: $PDK_ROOT/x.lib.
            b'$' if file_name && text.get(i + 1).is_some_and(|c| !is_blank(*c) && *c != b'\n') => {}
            b'$' if i == from || matches!(text[i - 1], b' ' | b'\t' | b',') => return (i, end_of_line(text, i)),
            // `//` may also be a sloppy path separator.
            b'/' if text.get(i + 1) == Some(&b'/') && (!file_name || is_blank(text[i - 1])) => {
                return (i, end_of_line(text, i))
            }
            _ => {}
        }
        i += 1;
    }
    (i, i)
}

static SPECIAL: [bool; 256] = {
    let mut t = [false; 256];
    let mut i = 0;
    let list = b"\n'\";$/";
    while i < list.len() {
        t[list[i] as usize] = true;
        i += 1;
    }
    t
};

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<String> {
        let f = SourceFile::new("t".into(), text.as_bytes().to_vec(), false).unwrap();
        // One blank where the file has several, to make the tests readable.
        f.statements
            .iter()
            .map(|&(a, b)| {
                let s = &f.text[a as usize..b as usize];
                s.split(|c: char| c.is_ascii() && is_blank(c as u8)).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
            })
            .collect()
    }

    #[test]
    fn continuation_skips_comments_and_blank_lines() {
        assert_eq!(read("r1 a b\n* note\n\n  + 1k\n+\n+ tc1=1\nr2 a b 2\n"), ["r1 a b 1k tc1=1", "r2 a b 2"]);
        assert_eq!(read("r1 a b \\\\\n 1k\nr2 a b 2"), ["r1 a b 1k", "r2 a b 2"]);
    }

    #[test]
    fn comments() {
        assert_eq!(read("* all\n# of\n; this\n$ line\n// x\n  * y\nr1 a b 1k ; c\n"), ["r1 a b 1k"]);
        assert_eq!(read("r1 a b 1k $ c\nr2 a$b c 1 // d\nr3 a b '1;2$3//4'"), ["r1 a b 1k", "r2 a$b c 1", "r3 a b '1;2$3//4'"]);
        assert_eq!(read("r1 a b '1\n+ + 2' $ c"), ["r1 a b '1 + 2'"]);
    }

    #[test]
    fn case_is_kept_for_file_names_only() {
        assert_eq!(read("R1 A b 1K\n.INCLUDE \"Dir//File.Lib\" // x\n.Lib 'A' TT"), ["r1 a b 1k", ".INCLUDE \"Dir//File.Lib\"", ".Lib 'A' TT"]);
    }

    #[test]
    fn names_of_tables() {
        let name = |s: &str| table_name(s.as_bytes()).map(|r| s[r].to_string());
        for text in ["v1 a 0 pwl file=T.x", "V1 (a, 0) PWL( File = T.x )", "i1 a 0 dc {1 + 2} pwl file T.x td=1", "v1 a 0 dc=1 pwl(file T.x) r=0"] {
            assert_eq!(name(text).as_deref(), Some("T.x"), "{text}");
        }
        assert_eq!(name("v1 a 0 pwl file \"My T.x\" td=1").as_deref(), Some("\"My T.x\""));
        assert_eq!(name("v1 a 0 pwl file='../T,x'").as_deref(), Some("'../T,x'"));
        for text in [
            "v1 pwl file 3",
            "v1 a pwl file 3",
            "v1 a 0 pwl(file 1 2n 3)",
            "v1 a 0 dc=pwl(file,0,0,1,1)",
            "v1 a 0 dc {pwl(file,0,0,1,1)}",
            "v1 a 0 sin file=x",
            "v1 a 0 pwl file",
            "v1 a 0 pwl file=",
            "r1 a 0 pwl file=x",
        ] {
            assert_eq!(name(text), None, "{text}");
        }
        assert_eq!(read("V1 A 0 PWL(FILE=\"Dir/T.x\") TD=1N"), ["v1 a 0 pwl(file=\"Dir/T.x\") td=1n"]);
    }

    #[test]
    fn positions_give_the_original_line() {
        let f = SourceFile::new("t".into(), b"title\nr1 a b\n* note\n+ 1k\nr2 a b 2".to_vec(), true).unwrap();
        let at = |s: &str| f.line_at(f.text.find(s).unwrap());
        assert_eq!((at("r1"), at("1k"), at("r2")), (2, 4, 5));
        // Not even characters with a meaning of their own here disturb that.
        let f = SourceFile::new("t".into(), b"t\x0bitle\n\x0b\x0c* \x0b\nr1 a\x0bb 1\x0b".to_vec(), true).unwrap();
        assert_eq!(f.line_at(f.text.find("r1").unwrap()), 3);
    }

    #[test]
    fn odd_files() {
        assert_eq!(read("\u{feff}r1 a b 1\r\nr2 a b 2\r\n"), ["r1 a b 1", "r2 a b 2"]);
        assert_eq!(read("r1 a b 1\rr2 a b 2"), ["r1 a b 1", "r2 a b 2"]);
        assert_eq!(read(""), [""; 0]);
        assert!(SourceFile::new("t".into(), b"r1\0".to_vec(), false).is_err());
        assert!(SourceFile::new("t".into(), b"+ r1 a b".to_vec(), false).is_err_and(|e| e.0 == 1));
        let latin1 = SourceFile::new("t".into(), b"r1 a b 1 $ 10 \xb5m\nr2 a b 2".to_vec(), false).unwrap();
        assert_eq!(latin1.statements.len(), 2);
    }
}
