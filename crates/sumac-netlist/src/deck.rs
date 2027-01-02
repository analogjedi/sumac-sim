/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Reading files into an index of what they define.
//!
//! Nothing is evaluated here, and model cards are not even looked into beyond
//! their names. A process kit defines thousands of them; a circuit uses a few.

use crate::block::BlockLine;
use crate::number::{self, Place};
use crate::expr::{self, Fault, Res};
use crate::suggest::did_you_mean;
use crate::text::{self, SourceFile, Span};
use crate::warnings::Warnings;
use crate::{Dialect, Error};
use std::collections::{hash_map::Entry, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// `.lib` with one name begins a section. Whoever leaves the section out of a line that reads a
/// library writes the same.
const OPEN_SECTION: &str = "'.lib' section without '.endl'; to read a library, name the file and a section of it";

/// What one scope defines: the whole deck, a subcircuit, or a branch of `.if`.
#[derive(Debug, Default)]
pub(crate) struct Block {
    pub params: Vec<Param>,
    /// Name to position in `params`. The last definition counts.
    pub param_index: HashMap<Box<str>, u32>,
    pub functions: HashMap<Box<str>, Function>,
    /// Model cards by name, without the bin number: `nch.1` and `nch.2` are
    /// both under `nch`, as is a plain `nch`.
    pub models: HashMap<Box<str>, Vec<u32>>,
    pub subckts: HashMap<Box<str>, u32>,
    pub elements: Vec<Span>,
    /// `.ic`, `.tran` and other cards that need numbers.
    pub cards: Vec<Span>,
    /// `.option` and `.temp`.
    pub options: Vec<OptionCard>,
    pub conditions: Vec<Condition>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Param {
    pub name: Span,
    pub value: Span,
}

/// A card with options. Which of several values counts depends on their order
/// in the text, across all files and subcircuits.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OptionCard {
    /// Counts all such cards as they are read.
    pub order: usize,
    pub card: Span,
}

#[derive(Debug)]
pub(crate) struct Function {
    pub args: Vec<Span>,
    pub body: Span,
}

/// A model card, not looked into.
#[derive(Debug)]
pub(crate) struct Model {
    pub name: Span,
    /// The digits after the last dot of the name, if it has such a tail.
    pub bin: Option<Span>,
    pub kind: Span,
    /// Everything after the kind.
    pub body: Span,
}

#[derive(Debug)]
pub(crate) struct Subckt {
    pub name: Span,
    pub ports: Vec<Span>,
    pub body: Block,
    /// The subcircuit this one is defined in.
    pub parent: Option<u32>,
}

/// `.if` with its `.elseif` and `.else`, whose condition is `None`.
#[derive(Debug)]
pub(crate) struct Condition {
    pub branches: Vec<(Option<Span>, Block)>,
}

/// Everything read from a set of files.
#[derive(Debug, Default)]
pub(crate) struct Index {
    pub files: Vec<SourceFile>,
    pub title: String,
    pub top: Block,
    pub subckts: Vec<Subckt>,
    pub models: Vec<Model>,
    pub globals: Vec<Span>,
    /// `.option` and `.temp` cards found inside subcircuits, with the outermost
    /// one around each. They have no scope.
    pub inner_options: Vec<(OptionCard, u32)>,
    /// What stands between `.control` and `.endc`.
    pub block: Vec<BlockLine>,
    /// Whether there is a `.step` card or a `.temp` card with several values.
    pub may_sweep: bool,
    pub warnings: Warnings,
    /// The files with the points of waveforms, and which one is named where: at this address.
    tables: Vec<Table>,
    named_tables: HashMap<usize, usize>,
}

/// The numbers in a file, or why there are none. That matters only where the source is used.
pub(crate) type Table = Result<Points, NoTable>;

#[derive(Debug)]
pub(crate) struct Points {
    /// A time and a value in turn.
    pub numbers: Vec<f64>,
    /// So many numbers, more than two, stand in every one of several lines.
    pub columns: Option<usize>,
    file: u32,
}

#[derive(Clone, Debug)]
pub(crate) enum NoTable {
    /// It cannot be read.
    Unread(String),
    NotText,
    /// Something in it is no number.
    Word(Span),
    /// A line with this many numbers, from which no pairs can be made.
    Line(Span, usize),
}

impl Index {
    /// What is in the file whose name, as [`Card::table`](crate::card::Card::table) has it,
    /// stands here.
    pub fn table(&self, name: &str) -> Option<&Table> {
        self.named_tables.get(&(name.as_ptr() as usize)).map(|&k| &self.tables[k])
    }

    /// The word that number `k` of these points is in its file.
    pub fn word(&self, points: &Points, k: usize) -> &str {
        lines(&self.files[points.file as usize].text).flat_map(words).nth(k).expect("it was read from there")
    }

    pub fn text(&self, s: Span) -> &str {
        &self.files[s.file as usize].text[s.start as usize..s.end as usize]
    }

    /// Where a piece of text from one of the files stands.
    pub fn locate(&self, s: &str) -> Option<(&Path, usize)> {
        let p = s.as_ptr() as usize;
        self.files.iter().find_map(|f| {
            let start = f.text.as_ptr() as usize;
            // The end is included: an error may point behind the last word.
            (start..=start + f.text.len()).contains(&p).then(|| (f.path.as_path(), f.line_at(p - start)))
        })
    }

    pub fn error(&self, f: Fault<'_>) -> Error {
        let (file, line) = match self.locate(f.at) {
            Some((path, line)) => (path.to_path_buf(), line),
            None => (self.files.first().map(|f| f.path.clone()).unwrap_or_default(), 0),
        };
        let message = match f.instance {
            Some(name) => format!("{} ({})", f.message, self.instance(&name, f.at, f.calls.into_iter())),
            None => f.message,
        };
        Error { file, line, message, warnings: self.warnings.list().collect() }
    }

    /// Describes the instance `path`, in which there is something wrong at `at`.
    /// If that is in a kit, the mistake is probably in the line that calls it,
    /// so where the chain of calls leads to another file, that is mentioned.
    pub fn instance<'a>(&self, path: &str, at: &str, calls: impl Iterator<Item = &'a str>) -> String {
        let mut text = format!("in {path}");
        let mut last = self.locate(at).map(|p| p.0);
        let mut how = ", called at";
        for (file, line) in calls.filter_map(|c| self.locate(c)) {
            if last.is_some_and(|f| f != file) {
                text += &format!("{how} {}:{line}", file.display());
                how = ", from";
            }
            last = Some(file);
        }
        text
    }

    /// `file:line` for use inside a message.
    pub fn place(&self, s: &str) -> String {
        match self.locate(s) {
            Some((path, line)) => format!("{}:{line}", path.display()),
            None => String::new(),
        }
    }
}

/// Dot-cards that are evaluated once the circuit is known.
const LATER: &[&str] = &[
    ".option", ".options", ".opt", ".temp", ".ic", ".nodeset", ".op", ".dc", ".ac", ".tran", ".noise", ".tf", ".sens", ".pz", ".save", ".print", ".plot", ".probe",
    ".measure", ".meas", ".four", ".fourier", ".csparam", ".step",
];
/// Valid SPICE that asks for output or for analyses we do not have. Leaving
/// them out does not change the circuit.
const IGNORED: &[&str] = &[
    ".disto", ".sp", ".hb", ".pss", ".width", ".graph", ".backanno", ".biaschk", ".savebias", ".protect",
    ".prot", ".unprotect", ".unprot", ".lprint", ".lplot", ".view", ".stim", ".end_model", ".osdi",
];
/// Valid in some SPICE, and the circuit would be a different one without them.
const REFUSED: &[&str] = &[".alter", ".connect", ".data", ".enddata", ".del", ".hdl", ".malias", ".loadbias", ".vec", ".aliases"];
const KNOWN: &[&str] = &[
    ".param", ".params", ".parameter", ".func", ".subckt", ".macro", ".ends", ".eom", ".model", ".include", ".inc", ".incl", ".lib",
    ".endl", ".if", ".elseif", ".else", ".endif", ".end", ".title", ".global", ".control", ".endc",
];

/// Whether a `.sens` card is written for Xyce, whose analysis of that name is another one: it follows
/// chosen parameters, and transient analyses with them.
fn of_xyce(card: &str) -> bool {
    let is_name = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    ["objfunc", "acobjfunc", "objvars", "param"].iter().any(|word| {
        card.match_indices(word).any(|(at, _)| {
            let after = card[at + word.len()..].trim_start();
            after.starts_with('=') && !card[..at].bytes().next_back().is_some_and(is_name)
        })
    })
}

/// The card that `word` would be with a dot in front.
pub(crate) fn card_without_dot(word: &str) -> Option<&'static str> {
    let mut all = LATER.iter().chain(IGNORED).chain(REFUSED).chain(KNOWN);
    all.find(|card| card[1..] == *word).copied()
}

/// Whether a title line is probably the first element of a netlist that was
/// written without a title: a name with a number in it, such as `r1` or `XM2`,
/// and at least three more words of which one is a value or an assignment.
fn looks_like_element(title: &str) -> bool {
    let words: Vec<&str> = title.split_whitespace().collect();
    let Some((name, rest)) = words.split_first() else { return false };
    let letter = name.bytes().next().map_or(b' ', |b| b.to_ascii_lowercase());
    b"bcdefghijklmqrvx".contains(&letter)
        && name.bytes().any(|b| b.is_ascii_digit())
        && rest.len() >= 3
        && (rest.iter().any(|w| w.contains('=')) || rest.last().is_some_and(|w| number::signed(w, Place::Value).is_some()))
}

/// Whether the first line is one of the two cards that ngspice reads although
/// it is the title: an include, or a library with a section. ngspice looks for
/// the files before it sets the title aside, and only for a card that starts
/// the line.
fn names_a_file(line: &str) -> bool {
    let mut words = line.split_whitespace();
    let Some(card) = words.next().filter(|_| line.starts_with('.')) else { return false };
    let card = card.to_ascii_lowercase();
    card.starts_with(".inc") || (card.starts_with(".lib") && words.count() >= 2)
}

/// Limits on nesting, which protect the stack. Real designs stay far below.
const MAX_FILES_DEEP: usize = 100;
const MAX_BLOCKS_DEEP: usize = 200;

/// A subcircuit or condition that has been opened and not closed yet.
enum Open {
    Subckt { id: u32, start: Span },
    If { start: Span, branches: Vec<(Option<Span>, Block)>, condition: Option<Span> },
}

pub(crate) struct Reader<'a> {
    index: Index,
    dialect: &'a Dialect,
    /// Files already read, by their real path.
    known_files: HashMap<PathBuf, u32>,
    /// The same for the files with the points of waveforms, in [`Index::tables`].
    known_tables: HashMap<PathBuf, usize>,
    sections: HashMap<u32, HashMap<String, (usize, usize)>>,
    /// Sections found while reading a file as a whole, and all sections that
    /// were asked for: file and first statement.
    skipped: Vec<(u32, usize, Span)>,
    selected: HashSet<(u32, usize)>,
    /// What is being read right now, to notice a file that includes itself.
    active: Vec<(u32, usize)>,
    open: Vec<(Open, Block)>,
    /// How many of the open blocks were opened by the files that include this one.
    floor: usize,
    top: Block,
    /// Where `.end` was seen, until something follows it.
    ended: Option<Span>,
    /// Number of cards with options read so far.
    option_cards: usize,
    /// Names of parameters on `.step` cards that no `.param` card has defined before.
    by_step: HashSet<Span>,
}

impl<'a> Reader<'a> {
    pub fn read(text: Vec<u8>, path: &Path, dialect: &'a Dialect) -> Result<Index, Error> {
        let mut r = Reader {
            index: Index::default(),
            dialect,
            known_files: HashMap::new(),
            known_tables: HashMap::new(),
            sections: HashMap::new(),
            skipped: Vec::new(),
            selected: HashSet::new(),
            active: Vec::new(),
            open: Vec::new(),
            floor: 0,
            top: Block::default(),
            ended: None,
            option_cards: 0,
            by_step: HashSet::new(),
        };
        let first = text.iter().position(|&b| b == b'\n').unwrap_or(text.len());
        let line = String::from_utf8_lossy(&text[..first]).into_owned();
        let title = line.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}').to_string();
        let names_a_file = names_a_file(line.trim_start_matches('\u{feff}'));
        let id = r.add_file(path.to_path_buf(), text, !names_a_file)?;
        if let Ok(real) = path.canonicalize() {
            r.known_files.insert(real, id);
        }
        r.index.title = title.clone();
        let first_word = title.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        if first_word == ".title" {
            r.index.title = title[first_word.len()..].trim().to_string();
        } else if names_a_file {
            // It is read below, like any other card.
        } else if first_word.starts_with('.') && first_word[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
            let message = format!("the first line is the title and was not read as a card: '{}'", expr::brief(&title));
            r.index.warnings.add(std::ptr::null(), message, || format!("{}:1", path.display()));
        } else if looks_like_element(&title) {
            let message = format!("the first line is the title and was not read, although it looks like an element: '{}'", expr::brief(&title));
            r.index.warnings.add(std::ptr::null(), message, || format!("{}:1", path.display()));
        }
        r.statements(id, 0, usize::MAX)?;
        for (file, from, s) in std::mem::take(&mut r.skipped) {
            if !r.selected.contains(&(file, from)) {
                let name = expr::brief(&r.text(s)[4..]);
                r.warn(s, format!("library section '{name}' was not read: select it with .lib 'file' {name}"));
            }
        }

        match r.open.last() {
            Some((Open::Subckt { start, .. }, _)) => Err(r.error(*start, "this subcircuit is never closed: '.ends' is missing")),
            Some((Open::If { start, .. }, _)) => Err(r.error(*start, "this condition is never closed: '.endif' is missing")),
            None => {
                r.index.top = r.top;
                Ok(r.index)
            }
        }
    }

    fn text(&self, s: Span) -> &str {
        self.index.text(s)
    }

    fn error(&self, at: Span, message: impl Into<String>) -> Error {
        self.index.error(*Fault::new(self.text(at), message))
    }

    fn add_file(&mut self, path: PathBuf, bytes: Vec<u8>, skip_title: bool) -> Result<u32, Error> {
        match SourceFile::new(path.clone(), bytes, skip_title) {
            Ok(f) => {
                self.index.files.push(f);
                Ok(self.index.files.len() as u32 - 1)
            }
            Err((line, message)) => {
                Err(Error { file: path, line, message, warnings: self.index.warnings.list().collect() })
            }
        }
    }

    /// The span of `part`, a slice of statement `s`.
    fn span(&self, s: Span, part: &str) -> Span {
        let start = s.start + (part.as_ptr() as usize - self.text(s).as_ptr() as usize) as u32;
        Span { file: s.file, start, end: start + part.len() as u32 }
    }

    fn block(&mut self) -> &mut Block {
        match self.open.last_mut() {
            Some((_, block)) => block,
            None => &mut self.top,
        }
    }

    fn in_subckt(&self) -> bool {
        self.open.iter().any(|(o, _)| matches!(o, Open::Subckt { .. }))
    }

    /// Reads statements of another file, as asked for at `at`.
    fn enter(&mut self, at: Span, file: u32, from: usize, to: usize) -> Result<(), Error> {
        if let Some(first) = self.active.iter().position(|a| *a == (file, from)) {
            let name = |f: u32| self.index.files[f as usize].path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let chain: Vec<String> = self.active[first..].iter().map(|a| name(a.0)).chain([name(file)]).collect();
            return Err(self.error(at, format!("this file includes itself: {}", chain.join(" > "))));
        }
        if self.active.len() == MAX_FILES_DEEP {
            return Err(self.error(at, format!("files include one another more than {MAX_FILES_DEEP} levels deep")));
        }
        self.statements(file, from, to)
    }

    fn statements(&mut self, file: u32, from: usize, to: usize) -> Result<(), Error> {
        self.active.push((file, from));
        let outer = std::mem::replace(&mut self.floor, self.open.len());
        let mut control: Option<Span> = None;
        // A library section that is defined here rather than asked for.
        let mut section: Option<Span> = None;

        let count = self.index.files[file as usize].statements.len().min(to);
        for k in from..count {
            let (start, end) = self.index.files[file as usize].statements[k];
            let s = Span { file, start, end };
            let text = self.text(s);
            let keyword = text.split(|c: char| c.is_whitespace() || c == '(').next().unwrap_or("");
            let keyword = if keyword.starts_with('.') { keyword.to_ascii_lowercase() } else { String::new() };

            if control.is_some() {
                if keyword == ".endc" {
                    control = None;
                }
                continue;
            }
            if section.is_some() {
                if keyword == ".endl" {
                    if let Some((_, end)) = self.argument(s, keyword.len())? {
                        self.nothing_more(s, end, ".endl")?;
                    }
                    section = None;
                }
                continue;
            }
            if keyword == ".control" {
                control = Some(s);
                self.block_lines(file, k);
                continue;
            }
            if keyword == ".lib" && self.file_and_section(s)?.1.is_none() {
                section = Some(s);
                self.skipped.push((file, k + 1, s));
                continue;
            }
            if let Some(e) = self.ended.take() {
                let place = self.index.place(self.text(e));
                self.warn(s, format!("text after '.end' ({place}) is part of the circuit, as in ngspice"));
            }
            if keyword.is_empty() {
                self.table(s);
                self.block().elements.push(s);
            } else {
                self.dot_card(s, &keyword)?;
            }
        }
        if let Some(s) = control {
            return Err(self.error(s, "'.control' without '.endc'"));
        }
        if let Some(s) = section {
            return Err(self.error(s, OPEN_SECTION));
        }
        self.floor = outer;
        self.active.pop();
        Ok(())
    }

    /// Adds the lines that were set aside at statement `k` of a file.
    fn block_lines(&mut self, file: u32, k: usize) {
        let f = &self.index.files[file as usize];
        let Some(aside) = f.blocks.iter().find(|a| a.statement == k) else { return };
        let lines = aside.lines.iter().map(|(at, text)| BlockLine { file: f.path.clone(), line: f.line_at(*at as usize), text: text.clone() });
        self.index.block.extend(lines.collect::<Vec<_>>());
    }

    fn warn(&mut self, at: Span, message: impl Into<String>) {
        let text = self.text(at);
        let (at, place) = (text.as_ptr(), self.index.place(text));
        self.index.warnings.add(at, message.into(), || place);
    }

    /// Splits off the first word after the keyword, honouring quotes.
    fn argument(&self, s: Span, from: usize) -> Result<Option<(Span, usize)>, Error> {
        let text = self.text(s);
        let at = expr::skip_blanks(text, from);
        let Some(&c) = text.as_bytes().get(at) else { return Ok(None) };
        if matches!(c, b'\'' | b'"') {
            let Some(end) = expr::skip_group(text, at) else {
                return Err(self.error(self.span(s, &text[at..]), "the quote is never closed"));
            };
            return Ok(Some((self.span(s, &text[at + 1..end - 1]), end)));
        }
        let end = text.as_bytes()[at..].iter().position(|&b| expr::is_blank(b)).map_or(text.len(), |n| at + n);
        Ok(Some((self.span(s, &text[at..end]), end)))
    }

    /// The two arguments of `.lib`.
    fn file_and_section(&self, s: Span) -> Result<(Span, Option<Span>), Error> {
        let Some((first, at)) = self.argument(s, 4)? else {
            return Err(self.error(s, "'.lib' needs a file and a section, or the name of a section"));
        };
        let Some((second, end)) = self.argument(s, at)? else { return Ok((first, None)) };
        self.nothing_more(s, end, ".lib")?;
        Ok((first, Some(second)))
    }

    /// Refuses whatever follows a card that is complete at `from`. A word that
    /// is dropped may be one that was meant to change something.
    fn nothing_more(&self, s: Span, from: usize, card: &str) -> Result<(), Error> {
        let rest = self.text(s)[from..].trim();
        if rest.is_empty() {
            return Ok(());
        }
        Err(self.error(self.span(s, rest), format!("unexpected '{rest}' after '{card}'")))
    }

    fn dot_card(&mut self, s: Span, keyword: &str) -> Result<(), Error> {
        match keyword {
            ".param" | ".params" | ".parameter" => self.params(s, keyword.len()),
            ".func" => self.function(s, keyword.len()),
            ".subckt" | ".macro" => self.begin_subckt(s, keyword.len()),
            ".ends" | ".eom" => self.end_subckt(s, keyword.len()),
            ".model" => self.model(s),
            ".include" | ".inc" | ".incl" => {
                let Some((name, end)) = self.argument(s, keyword.len())? else {
                    return Err(self.error(s, format!("'{keyword}' needs a file name")));
                };
                self.nothing_more(s, end, keyword)?;
                let file = self.open_file(name)?;
                self.enter(s, file, 0, usize::MAX)
            }
            ".lib" => self.library(s),
            ".endl" => Err(self.error(s, "'.endl' without a '.lib' section")),
            ".if" => {
                let condition = self.rest(s, keyword.len());
                self.begin(s, Open::If { start: s, branches: Vec::new(), condition: Some(condition) })
            }
            ".elseif" | ".else" | ".endif" => self.next_branch(s, keyword),
            ".end" => {
                self.nothing_more(s, keyword.len(), keyword)?;
                self.ended = Some(s);
                Ok(())
            }
            ".title" => {
                self.index.title = self.text(s)[keyword.len()..].trim().to_string();
                Ok(())
            }
            ".global" => {
                let mut at = keyword.len();
                if self.argument(s, at)?.is_none() {
                    return Err(self.error(s, "'.global' needs the names of nodes"));
                }
                while let Some((name, next)) = self.argument(s, at)? {
                    self.index.globals.push(name);
                    at = next;
                }
                Ok(())
            }
            ".endc" => Err(self.error(s, "'.endc' without '.control'")),
            ".osdi" => {
                self.warn(s, "'.osdi' has no effect: compiled Verilog-A models are not loaded");
                Ok(())
            }
            _ if LATER.contains(&keyword) && !(keyword == ".sens" && of_xyce(self.text(s))) => self.later(s, keyword),
            _ if IGNORED.contains(&keyword) || keyword == ".sens" => {
                self.warn(s, format!("'{keyword}' is not supported: ignored"));
                Ok(())
            }
            _ if REFUSED.contains(&keyword) => Err(self.error(s, format!("'{keyword}' is not supported"))),
            _ => {
                let known = LATER.iter().chain(IGNORED).chain(KNOWN).copied();
                Err(self.error(s, format!("unknown card '{keyword}'{}", did_you_mean(keyword, known))))
            }
        }
    }

    fn later(&mut self, s: Span, keyword: &str) -> Result<(), Error> {
        if matches!(keyword, ".option" | ".options" | ".opt" | ".temp") {
            let words = self.text(s).split(|c: char| c == ',' || c.is_ascii() && expr::is_blank(c as u8)).filter(|w| !w.is_empty());
            self.index.may_sweep |= keyword == ".temp" && words.count() > 2;
            self.option_card(s, keyword);
        } else if !self.in_subckt() || matches!(keyword, ".ic" | ".nodeset") {
            if keyword == ".step" {
                self.index.may_sweep = true;
                self.stepped(s)?;
            }
            self.block().cards.push(s);
        } else if keyword == ".step" {
            return Err(self.error(s, "'.step' inside a subcircuit is not supported: put the card outside"));
        } else {
            self.warn(s, format!("'{keyword}' inside a subcircuit is not supported: ignored"));
        }
        Ok(())
    }

    /// As in LTspice, `.step param x ...` makes `x` a parameter if no `.param` does.
    fn stepped(&mut self, s: Span) -> Result<(), Error> {
        let words = self.checked(crate::analysis::items(&self.text(s)[".step".len()..]))?;
        let Some(at) = words.iter().take(2).position(|w| *w == "param") else { return Ok(()) };
        let Some(name) = words.get(at + 1) else { return Ok(()) };
        if !valid_name(name) {
            return Err(self.error(self.span(s, name), format!("'{name}' cannot be the name of a parameter")));
        }
        let first = words[at + 2..].iter().find(|w| **w != "list");
        let (key, param): (Box<str>, _) = (
            (*name).into(),
            Param { name: self.span(s, name), value: self.span(s, first.unwrap_or(name)) },
        );
        let known = self.open.iter().map(|(_, block)| block).chain([&self.top]).any(|b| b.param_index.contains_key(&key));
        if !known {
            self.by_step.insert(param.name);
            let block = self.block();
            block.param_index.insert(key, block.params.len() as u32);
            block.params.push(param);
        }
        Ok(())
    }

    fn option_card(&mut self, s: Span, keyword: &str) {
        let card = OptionCard { order: self.option_cards, card: s };
        self.option_cards += 1;
        let outermost = self.open.iter().find_map(|(o, _)| match o {
            Open::Subckt { id, .. } => Some(*id),
            Open::If { .. } => None,
        });
        match outermost {
            Some(id) => self.index.inner_options.push((card, id)),
            None => {
                if keyword != ".temp" && !self.open.is_empty() {
                    self.warn(s, "options in a branch of '.if' only count if the branch does; ngspice always takes them");
                }
                self.block().options.push(card);
            }
        }
    }

    fn rest(&self, s: Span, from: usize) -> Span {
        Span { start: s.start + from as u32, ..s }
    }

    fn library(&mut self, s: Span) -> Result<(), Error> {
        let (name, section) = self.file_and_section(s)?;
        let Some(section) = section else { return Ok(()) };
        let file = self.open_file(name)?;
        if !self.sections.contains_key(&file) {
            let found = self.find_sections(file)?;
            self.sections.insert(file, found);
        }
        let wanted = self.text(section).to_ascii_lowercase();
        let sections = &self.sections[&file];
        match sections.get(&wanted) {
            Some(&(from, to)) => {
                self.selected.insert((file, from));
                self.enter(s, file, from, to)
            }
            None => {
                let hint = did_you_mean(&wanted, sections.keys().map(String::as_str));
                Err(self.error(section, format!("'{}' has no section '{wanted}'{hint}", self.text(name))))
            }
        }
    }

    /// The statements between each `.lib name` and its `.endl`.
    fn find_sections(&mut self, file: u32) -> Result<HashMap<String, (usize, usize)>, Error> {
        let mut found = HashMap::new();
        let mut current: Option<(Span, usize)> = None;
        for k in 0..self.index.files[file as usize].statements.len() {
            let (start, end) = self.index.files[file as usize].statements[k];
            let s = Span { file, start, end };
            let text = self.text(s).as_bytes();
            let is = |word: &[u8]| {
                text.len() >= word.len()
                    && text[..word.len()].eq_ignore_ascii_case(word)
                    && text.get(word.len()).is_none_or(|&b| expr::is_blank(b))
            };
            if is(b".endl") {
                let Some((title, from)) = current.take() else {
                    return Err(self.error(s, "'.endl' without a '.lib' section"));
                };
                if let Some((_, end)) = self.argument(s, ".endl".len())? {
                    self.nothing_more(s, end, ".endl")?;
                }
                match found.entry(self.text(title).to_ascii_lowercase()) {
                    Entry::Vacant(v) => drop(v.insert((from, k))),
                    Entry::Occupied(o) => {
                        self.warn(title, format!("library section '{}' is defined more than once: the first one is used", o.key()));
                    }
                }
            } else if is(b".lib") {
                if let (name, None) = self.file_and_section(s)? {
                    if let Some((open, _)) = current {
                        return Err(self.error(open, OPEN_SECTION));
                    }
                    current = Some((name, k + 1));
                }
            }
        }
        match current {
            Some((open, _)) => Err(self.error(open, OPEN_SECTION)),
            None => Ok(found),
        }
    }

    /// The path of the file called `name`.
    fn find_file(&self, name: Span) -> Result<PathBuf, String> {
        let written = self.text(name);
        let wanted = expand(written).map_err(|variable| format!("environment variable '{variable}' in '{written}' is not set"))?;
        let here = self.index.files[name.file as usize].path.parent().unwrap_or(Path::new("")).to_path_buf();
        let dirs = std::iter::once(&here).chain(&self.dialect.include_dirs);
        let Some(path) = dirs.clone().map(|d| d.join(&wanted)).find(|p| p.is_file()) else {
            if dirs.map(|d| d.join(&wanted)).any(|p| p.is_dir()) {
                return Err(format!("'{}' is a folder", wanted.display()));
            }
            let here = if here.as_os_str().is_empty() { Path::new(".") } else { &here };
            let where_to = if wanted.is_absolute() { String::new() } else { format!(" (looked in '{}'{})", here.display(), self.include_dirs()) };
            return Err(format!("cannot find '{}'{where_to}", wanted.display()));
        };
        Ok(path)
    }

    /// Reads the file that a source of statement `s` takes its waveform from, if there is one.
    fn table(&mut self, s: Span) {
        let Some(at) = text::table_name(self.text(s).as_bytes()) else { return };
        let name = self.span(s, &self.text(s)[at]);
        let address = self.text(name).as_ptr() as usize;
        let k = match self.read_table(name) {
            Ok(k) => k,
            Err(why) => {
                self.index.tables.push(Err(why));
                self.index.tables.len() - 1
            }
        };
        self.index.named_tables.insert(address, k);
    }

    fn read_table(&mut self, name: Span) -> Result<usize, NoTable> {
        let quoted = self.text(name).starts_with(['\'', '"']);
        let plain = Span { start: name.start + quoted as u32, end: name.end - quoted as u32, ..name };
        let path = self.find_file(plain).map_err(NoTable::Unread)?;
        let real = path.canonicalize().unwrap_or_else(|_| path.clone());
        if let Some(&k) = self.known_tables.get(&real) {
            return Ok(k);
        }
        let bytes = std::fs::read(&path).map_err(|e| NoTable::Unread(format!("cannot read '{}': {e}", path.display())))?;
        if bytes.len() >= u32::MAX as usize {
            return Err(NoTable::Unread(format!("'{}' is larger than 4 GB", path.display())));
        }
        let table = SourceFile::table(path, bytes).ok_or(NoTable::NotText)?;
        let file = self.index.files.len() as u32;
        let numbers = points(&table.text, file);
        self.index.files.push(table);
        self.index.tables.push(numbers);
        let k = self.index.tables.len() - 1;
        self.known_tables.insert(real, k);
        Ok(k)
    }

    /// Reads the file called `name`, unless that has been done already.
    fn open_file(&mut self, name: Span) -> Result<u32, Error> {
        let path = self.find_file(name).map_err(|message| self.error(name, message))?;
        let real = path.canonicalize().unwrap_or_else(|_| path.clone());
        if let Some(&id) = self.known_files.get(&real) {
            return Ok(id);
        }
        let bytes = std::fs::read(&path).map_err(|e| self.error(name, format!("cannot read '{}': {e}", path.display())))?;
        let id = self.add_file(path, bytes, false)?;
        self.known_files.insert(real, id);
        Ok(id)
    }

    fn include_dirs(&self) -> String {
        self.dialect.include_dirs.iter().map(|d| format!(", '{}'", d.display())).collect()
    }

    /// `.param a=1 b='2*a'`, and `.param f(x)='...'`, which defines a function.
    fn params(&mut self, s: Span, from: usize) -> Result<(), Error> {
        let mut at = from;
        let mut found = 0;
        // Values that ngspice cuts short at a blank, if other parameters share the
        // card. The result differs, so the user has to know.
        let mut cut_short = Vec::new();
        loop {
            let text = self.text(s);
            let b = text.as_bytes();
            while at < b.len() && (expr::is_blank(b[at]) || b[at] == b',') {
                at += 1;
            }
            if at == b.len() {
                break;
            }
            if b[at] == b'+' && found > 0 && b.get(at + 1).is_some_and(|&c| expr::is_blank(c)) && expr::skip_blanks(text, at + 1) < b.len() {
                // A kit has this, and ngspice does not mind.
                self.warn(self.span(s, &text[at..at + 1]), "a '+' between two parameters is ignored: was a continuation line joined to the one before?");
                at += 1;
                continue;
            }
            let name_end = b[at..].iter().position(|&c| expr::is_blank(c) || matches!(c, b'=' | b'(' | b',')).map_or(b.len(), |n| at + n);
            let name = &text[at..name_end];
            let next = expr::skip_blanks(text, name_end);
            if b.get(next) == Some(&b'(') {
                at = self.function_at(s, at)?;
                continue;
            }
            if name.is_empty() || b.get(next) != Some(&b'=') || b.get(next + 1) == Some(&b'=') {
                let word = if name.is_empty() { &text[at..at + 1] } else { name };
                return Err(self.error(self.span(s, word), format!("expected 'name = value' at '{word}'")));
            }
            // `dev/gauss=...` is Spectre's way to describe the statistics of the
            // parameter before it. No expression could refer to it.
            let statistics = name.contains('/') && name.split('/').all(valid_name);
            if !statistics && !valid_name(name) {
                return Err(self.error(self.span(s, name), format!("'{name}' cannot be the name of a parameter")));
            }
            let from = expr::skip_blanks(text, next + 1);
            let to = self.checked(expr::extent(text, from))?;
            if from == to {
                return Err(self.error(self.span(s, name), format!("expected a value after '{name}='")));
            }
            if statistics {
                let message = format!("'{name}' has no effect: statistics are described by functions such as agauss()");
                self.warn(self.span(s, name), message);
                at = to;
                continue;
            }
            let param = Param { name: self.span(s, name), value: self.span(s, &text[from..to]) };
            let key: Box<str> = name.into();
            found += 1;
            if let Some(n) = first_blank(&text[from..to]) {
                let part = expr::brief(&text[from..from + n]);
                cut_short.push((param.name, format!("ngspice reads only '{part}' of the value of '{name}', because it has blanks but no quotes")));
            }
            self.check_replaced(&key, &param);
            let block = self.block();
            block.param_index.insert(key, block.params.len() as u32);
            block.params.push(param);
            at = to;
        }
        if found > 1 {
            for (name, message) in cut_short {
                self.warn(name, message);
            }
        }
        Ok(())
    }

    /// The last definition counts, as in ngspice. One in the same file that
    /// loses is most likely a mistake; across files it is how one overrides what
    /// a library says.
    fn check_replaced(&mut self, key: &str, new: &Param) {
        let block = self.block();
        let Some(&k) = block.param_index.get(key) else { return };
        let Param { name, value } = block.params[k as usize];
        if name.file != new.name.file || self.by_step.contains(&name) {
            return;
        }
        let (old, value) = (self.text(value), self.text(new.value));
        if !old.eq_ignore_ascii_case(value) {
            let message = format!("'{key}' is defined again: '{}' replaces '{}'", expr::brief(value), expr::brief(old));
            self.warn(new.name, message);
        }
    }

    fn checked<T>(&self, r: Res<'_, T>) -> Result<T, Error> {
        r.map_err(|f| self.index.error(*f))
    }

    fn function(&mut self, s: Span, from: usize) -> Result<(), Error> {
        let end = self.function_at(s, from)?;
        let text = self.text(s);
        if expr::skip_blanks(text, end) < text.len() {
            let rest = text[end..].trim_start();
            return Err(self.error(self.span(s, rest), format!("unexpected '{}' after the function", expr::brief(rest))));
        }
        Ok(())
    }

    /// `name(a, b) = body`, where the `=` may be left out. Returns where it ends.
    fn function_at(&mut self, s: Span, from: usize) -> Result<usize, Error> {
        let text = self.text(s);
        let b = text.as_bytes();
        let at = expr::skip_blanks(text, from);
        let whole = self.span(s, &text[at..]);
        let malformed = || self.error(whole, "expected a function such as 'f(x, y) = x*y'");
        let open = text[at..].find('(').map(|n| at + n).ok_or_else(malformed)?;
        let name = text[at..open].trim_end();
        let close = expr::skip_group(text, open).ok_or_else(malformed)?;
        if !valid_name(name) {
            return Err(malformed());
        }
        let mut args = Vec::new();
        for a in text[open + 1..close - 1].split(',') {
            let a = a.trim();
            if !valid_name(a) && !(a.is_empty() && close == open + 2) {
                return Err(self.error(self.span(s, &text[open..close]), format!("'{a}' cannot be the name of an argument")));
            }
            if args.iter().any(|b| self.text(*b) == a) {
                return Err(self.error(self.span(s, a), format!("argument '{a}' appears twice")));
            }
            if !a.is_empty() {
                args.push(self.span(s, a));
            }
        }
        let mut start = expr::skip_blanks(text, close);
        if b.get(start) == Some(&b'=') {
            start = expr::skip_blanks(text, start + 1);
        }
        let end = self.checked(expr::extent(text, start))?;
        if start == end {
            return Err(self.error(whole, format!("function '{name}' has no body")));
        }
        let body = self.span(s, &text[start..end]);
        let key: Box<str> = name.into();
        self.block().functions.insert(key, Function { args, body });
        Ok(end)
    }

    fn begin(&mut self, s: Span, what: Open) -> Result<(), Error> {
        if self.open.len() == MAX_BLOCKS_DEEP {
            return Err(self.error(s, format!("subcircuits and conditions are nested more than {MAX_BLOCKS_DEEP} levels deep")));
        }
        self.open.push((what, Block::default()));
        Ok(())
    }

    fn begin_subckt(&mut self, s: Span, from: usize) -> Result<(), Error> {
        let text = self.text(s);
        let b = text.as_bytes();
        let mut words = Vec::new();
        let mut at = from;
        let params_at = loop {
            while at < b.len() && (expr::is_blank(b[at]) || matches!(b[at], b'(' | b')' | b',')) {
                at += 1;
            }
            if at == b.len() {
                break at;
            }
            let end = b[at..].iter().position(|&c| expr::is_blank(c) || matches!(c, b'(' | b')' | b',' | b'=')).map_or(b.len(), |n| at + n);
            let word = &text[at..end];
            if word == "params:" {
                break end;
            }
            if b.get(expr::skip_blanks(text, end)) == Some(&b'=') {
                break at;
            }
            words.push(self.span(s, word));
            at = end;
        };
        if words.is_empty() {
            return Err(self.error(s, "this subcircuit has no name"));
        }
        let name = words.remove(0);
        let mut seen = HashSet::new();
        if let Some(p) = words.iter().find(|p| !seen.insert(self.text(**p))) {
            return Err(self.error(*p, format!("port '{}' appears twice", self.text(*p))));
        }

        let parent = self.open.iter().rev().find_map(|(o, _)| match o {
            Open::Subckt { id, .. } => Some(*id),
            Open::If { .. } => None,
        });
        let id = self.index.subckts.len() as u32;
        let key: Box<str> = self.text(name).into();
        self.index.subckts.push(Subckt { name, ports: words, body: Block::default(), parent });
        match self.block().subckts.get(&key).copied() {
            None => {
                self.block().subckts.insert(key, id);
            }
            // The same file may be included twice; that is no news.
            Some(first) if self.index.subckts[first as usize].name != name => {
                let place = self.index.place(self.text(self.index.subckts[first as usize].name));
                self.warn(name, format!("subcircuit '{key}' is already defined at {place}: this one is ignored"));
            }
            Some(_) => {}
        }
        self.begin(s, Open::Subckt { id, start: s })?;
        self.params(s, params_at)
    }

    /// Takes the innermost open block. A file may hold just a part of one, but not
    /// end one that it did not begin.
    fn close(&mut self, s: Span) -> Result<Option<(Open, Block)>, Error> {
        if self.open.len() == self.floor && self.floor > 0 {
            return Err(self.error(s, "this ends something that was begun in another file"));
        }
        Ok(self.open.pop())
    }

    fn end_subckt(&mut self, s: Span, from: usize) -> Result<(), Error> {
        let name = match self.argument(s, from)? {
            Some((name, end)) => {
                self.nothing_more(s, end, ".ends")?;
                Some(name)
            }
            None => None,
        };
        match self.close(s)? {
            Some((Open::Subckt { id, .. }, block)) => {
                let opened = self.index.subckts[id as usize].name;
                if let Some(name) = name.filter(|n| self.text(*n) != self.text(opened)) {
                    let inner = format!("'{}' ({})", self.text(opened), self.index.place(self.text(opened)));
                    let is_named = |o: &Open| match o {
                        Open::Subckt { id, .. } => self.text(self.index.subckts[*id as usize].name) == self.text(name),
                        Open::If { .. } => false,
                    };
                    // The name of a subcircuit around this one: the `.ends` between them was
                    // forgotten, and what follows would land in the wrong subcircuit.
                    if self.open.iter().any(|(o, _)| is_named(o)) {
                        let message = format!("'.ends {}' stands inside subcircuit {inner}, whose own '.ends' is missing", self.text(name));
                        return Err(self.error(s, message));
                    }
                    // Any other name is a slip that kits have, and the end is where it says.
                    self.warn(s, format!("'.ends {}' closes subcircuit {inner}, as in ngspice", self.text(name)));
                }
                self.index.subckts[id as usize].body = block;
                Ok(())
            }
            Some((Open::If { start, .. }, _)) => Err(self.error(start, "this condition is never closed: '.endif' is missing")),
            None => Err(self.error(s, "'.ends' without '.subckt'")),
        }
    }

    fn next_branch(&mut self, s: Span, keyword: &str) -> Result<(), Error> {
        let Some((Open::If { start, mut branches, condition }, block)) = self.close(s)? else {
            return Err(self.error(s, format!("'{keyword}' without '.if'")));
        };
        if condition.is_none() && keyword != ".endif" {
            return Err(self.error(s, format!("'{keyword}' after '.else'")));
        }
        if keyword != ".elseif" {
            self.nothing_more(s, keyword.len(), keyword)?;
        }
        branches.push((condition, block));
        if keyword == ".endif" {
            self.block().conditions.push(Condition { branches });
        } else {
            let condition = (keyword == ".elseif").then(|| self.rest(s, keyword.len()));
            self.open.push((Open::If { start, branches, condition }, Block::default()));
        }
        Ok(())
    }

    fn model(&mut self, s: Span) -> Result<(), Error> {
        let text = self.text(s);
        let b = text.as_bytes();
        let word = |from: usize| {
            let at = expr::skip_blanks(text, from);
            let end = b[at..].iter().position(|&c| expr::is_blank(c) || matches!(c, b'(' | b')' | b'=' | b',')).map_or(b.len(), |n| at + n);
            (at, end)
        };
        let (n0, n1) = word(".model".len());
        let (k0, k1) = word(n1);
        if n0 == n1 || k0 == k1 {
            return Err(self.error(s, "expected '.model name type (...)'"));
        }
        let name = &text[n0..n1];
        let tail = name.rfind('.').filter(|&dot| dot > 0 && dot + 1 < name.len() && name[dot + 1..].bytes().all(|c| c.is_ascii_digit()));
        let base: Box<str> = name[..tail.unwrap_or(name.len())].into();
        let model = Model {
            name: self.span(s, name),
            bin: tail.map(|dot| self.span(s, &name[dot + 1..])),
            kind: self.span(s, &text[k0..k1]),
            body: self.span(s, &text[k1..]),
        };
        let id = self.index.models.len() as u32;
        self.index.models.push(model);
        self.block().models.entry(base).or_default().push(id);
        Ok(())
    }
}

/// The first blank outside brackets and quotes.
fn first_blank(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut at = 0;
    while at < b.len() {
        match b[at] {
            b'(' | b'{' | b'\'' | b'"' => at = expr::skip_group(s, at)?,
            c if expr::is_blank(c) => return Some(at),
            _ => at += 1,
        }
    }
    None
}

fn valid_name(s: &str) -> bool {
    let mut bytes = s.bytes();
    bytes.next().is_some_and(|c| c.is_ascii_alphabetic() || c == b'_' || c >= 0x80)
        && bytes.all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'$' | b'#' | b'[' | b']') || c >= 0x80)
}

/// The lines of a table. Those that begin with `*`, `#` or `;` are comments.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n').filter(|l| !l.trim_start().starts_with(['*', '#', ';']))
}

/// Blanks, commas, semicolons and the ends of lines separate the numbers of a table.
fn words(line: &str) -> impl Iterator<Item = &str> {
    line.split(|c: char| c.is_ascii_whitespace() || matches!(c, ',' | ';')).filter(|w| !w.is_empty())
}

/// The numbers of a table, or what in it is wrong.
fn points(text: &str, file: u32) -> Table {
    let span = |word: &str| {
        let start = (word.as_ptr() as usize - text.as_ptr() as usize) as u32;
        Span { file, start, end: start + word.len() as u32 }
    };
    let mut numbers = Vec::new();
    // How many numbers the lines have, and how many lines there are, if all have as many.
    let mut alike = Some((0, 0));
    for line in lines(text) {
        let before = numbers.len();
        for word in words(line) {
            // LTspice counts a time with a plus sign from the one before, others from 0.
            let relative = numbers.len().is_multiple_of(2) && word.starts_with('+');
            numbers.push(number::number(word).filter(|_| !relative).ok_or_else(|| NoTable::Word(span(word)))?);
        }
        let count = numbers.len() - before;
        // A time and a value may stand in lines of their own. Three numbers are another table,
        // or numbers with a comma for the point.
        if count > 1 && count % 2 == 1 {
            return Err(NoTable::Line(span(line.trim()), count));
        }
        if count > 0 {
            alike = alike.filter(|a| a.1 == 0 || a.0 == count).map(|a| (count, a.1 + 1));
        }
    }
    Ok(Points { numbers, columns: alike.filter(|a| a.0 > 2 && a.1 > 1).map(|a| a.0), file })
}

/// Replaces `~`, `$NAME` and `${NAME}`. The error is the variable that is not set.
fn expand(path: &str) -> Result<PathBuf, String> {
    let variable = |name: &str| std::env::var(name).map_err(|_| name.to_string());
    let mut out = String::new();
    let mut rest = path;
    if let Some(tail) = rest.strip_prefix("~/") {
        out = variable("HOME")? + "/";
        rest = tail;
    }
    while let Some(dollar) = rest.find('$') {
        out.push_str(&rest[..dollar]);
        let after = &rest[dollar + 1..];
        let (name, tail) = match after.strip_prefix('{').and_then(|a| a.split_once('}')) {
            Some(found) => found,
            None => after.split_at(after.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(after.len())),
        };
        if name.is_empty() {
            // A dollar sign in a file name.
            out.push('$');
            rest = after;
            continue;
        }
        out.push_str(&variable(name)?);
        rest = tail;
    }
    out.push_str(rest);
    Ok(PathBuf::from(out))
}
