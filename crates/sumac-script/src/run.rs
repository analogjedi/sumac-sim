/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Carries out the statements of a block one after another.

use crate::commands::list_items;
use crate::plots::{Plot, Plots, View};
use crate::random::Random;
use crate::read::{Script, Statement, What};
use crate::variables::{as_number, Value, Variables};
use crate::words::{expression, tokens, words, Digits, Known, Split, Token, Word};
use crate::{Ended, Host, Made, Ran, Said, Shown};
use sumac_num::math;
use sumac_post::{eval, parse, scalar, Function, Kind, Measured, Problem, Values, Vector};
use std::cell::OnceCell;
use std::collections::HashMap;
use std::time::Instant;

/// How many bytes the rounds of a loop may leave in memory: half of what the smallest machine
/// has, a Mac with 8 GB.
const MOST_LEFT: f64 = 4e9;

/// What a line of output takes in memory beside its text, in bytes: its place in the list and
/// what the allocator adds.
const LINE: usize = 48;

/// What comes after a statement.
pub(crate) enum Flow {
    Next,
    /// Leave that many loops.
    Break(usize),
    /// Go on with the next round of the loop that many loops out.
    Continue(usize),
    /// Go on at a place of the list of statements that many lists further out.
    Goto { out: usize, to: usize },
    Quit(i32),
    /// The block cannot go on, for this reason.
    Stop(String),
}

/// Carries out a block. `limit` is the number of rounds after which a loop is taken for
/// endless; `hear` gets every line as it is made.
pub fn run(script: &Script, host: &mut dyn Host, limit: u64, hear: &mut dyn FnMut(Said<'_>)) -> Ended {
    let constants = match host.constants() {
        Ok(constants) => constants,
        Err(p) => return Ended { stopped: Some(p.message), ..Ended::default() },
    };
    let mut block = Block {
        host,
        hear,
        variables: Variables::default(),
        functions: Vec::new(),
        plots: Plots::new(&constants),
        ended: Ended::default(),
        handed: 0,
        fouriers: 0,
        loops: 0,
        random: OnceCell::new(),
        removed: false,
        steered: Vec::new(),
        started: Instant::now(),
        line: String::new(),
        rounds: HashMap::new(),
        limit,
        kept: 0,
    };
    let mut flow = block.first(&script.body);
    if let Flow::Next = flow {
        flow = block.list(&script.body, &mut Vec::new());
    }
    block.end_line();
    block.ended.shown = Shown {
        // Without `const`, which is not handed on.
        plots: block.plots.iter().count() - 1,
        measured: block.ended.measured.len(),
        tables: block.ended.tables.len(),
        fourier: block.ended.fourier.len(),
    };
    if matches!(flow, Flow::Next) && !block.removed {
        block.rest();
    }
    let mut ended = block.ended;
    ended.plots = block.plots.into_results();
    match flow {
        Flow::Quit(code) => ended.quit = Some(code),
        Flow::Stop(why) => ended.stopped = Some(why),
        _ => {}
    }
    ended
}

/// A block while it runs.
pub(crate) struct Block<'a> {
    pub host: &'a mut dyn Host,
    hear: &'a mut dyn FnMut(Said<'_>),
    pub variables: Variables,
    pub functions: Vec<Function>,
    pub plots: Plots,
    pub ended: Ended,
    /// How many plots the host has handed over.
    handed: usize,
    /// How often `fourier` was called, for the names of its results.
    pub fouriers: usize,
    /// How many loops are open.
    loops: usize,
    /// Begun with the first number that is drawn.
    pub random: OnceCell<Random>,
    /// Whether `remcirc` has taken the circuit away.
    pub removed: bool,
    /// The variables that are options of the simulator, until the next `reset`.
    pub steered: Vec<String>,
    pub started: Instant,
    /// The line that `echo -n` has begun.
    line: String,
    /// How often each loop has gone round, and how many bytes the block held before, by the
    /// number of its statement.
    rounds: HashMap<usize, (u64, usize)>,
    limit: u64,
    /// What lines of output, tables and functions take in memory, in bytes. No command gives it
    /// back.
    pub kept: usize,
}

impl Block<'_> {
    /// The commands that begin with `pre_` belong before everything else, wherever they stand.
    fn first(&mut self, body: &[Statement]) -> Flow {
        for s in body {
            if let What::Command(text) = &s.what {
                if text.len() > 4 && text.is_char_boundary(4) && text[..4].eq_ignore_ascii_case("pre_") {
                    match self.command(&s.place, &text[4..]) {
                        Flow::Next => {}
                        other => return other,
                    }
                }
            }
        }
        Flow::Next
    }

    /// `around` holds the lists of statements that this one stands in.
    fn list<'s>(&mut self, body: &'s [Statement], around: &mut Vec<&'s [Statement]>) -> Flow {
        around.push(body);
        let mut k = 0;
        let mut flow = Flow::Next;
        while let Some(statement) = body.get(k) {
            k += 1;
            if self.host.cancelled() {
                flow = Flow::Stop("cancelled".into());
                break;
            }
            match self.statement(statement, around) {
                Flow::Next => {}
                Flow::Goto { out: 0, to } => k = to,
                Flow::Goto { out, to } => {
                    flow = Flow::Goto { out: out - 1, to };
                    break;
                }
                other => {
                    flow = other;
                    break;
                }
            }
        }
        around.pop();
        flow
    }

    fn statement<'s>(&mut self, s: &'s Statement, around: &mut Vec<&'s [Statement]>) -> Flow {
        let place = &s.place;
        match &s.what {
            What::Command(text) if text.len() > 4 && text.is_char_boundary(4) && text[..4].eq_ignore_ascii_case("pre_") => Flow::Next,
            What::Command(text) => self.command(place, text),
            What::Wrong(why) => self.wrong(place, why),
            What::Label(_) => Flow::Next,
            What::If { condition, then, other } => {
                let list = if self.holds(place, condition) { then } else { other };
                self.list(list, around)
            }
            What::While { condition, first, body } => {
                let mut again = !*first || self.holds(place, condition);
                while again {
                    if let Err(flow) = self.round(s, body, around) {
                        return flow;
                    }
                    again = self.holds(place, condition);
                }
                Flow::Next
            }
            What::Repeat { times, body } => {
                let times = match self.times(times) {
                    Ok(n) => n,
                    Err(p) => return self.wrong(place, &p.message),
                };
                let mut k = 0;
                while times.is_none_or(|n| k < n) {
                    if let Err(flow) = self.round(s, body, around) {
                        return flow;
                    }
                    k += 1;
                }
                Flow::Next
            }
            What::Foreach { words, body } => {
                let (name, values) = match self.foreach(words) {
                    Ok(found) => found,
                    Err(p) => return self.wrong(place, &p.message),
                };
                for value in values {
                    // The variable keeps its last value after the loop, as in ngspice.
                    self.variables.set(&name, value);
                    if let Err(flow) = self.round(s, body, around) {
                        return flow;
                    }
                }
                Flow::Next
            }
            What::Break(n) => self.leave(place, "break", n, Flow::Break),
            What::Continue(n) => self.leave(place, "continue", n, Flow::Continue),
            What::Goto(name) => {
                let name = match self.text(name) {
                    Ok(name) => name.to_lowercase(),
                    Err(p) => return self.wrong(place, &p.message),
                };
                // ngspice finds a label only behind it; one that comes later is no harder.
                let found = around.iter().rev().enumerate().find_map(|(out, list)| {
                    let to = list.iter().position(|s| matches!(&s.what, What::Label(l) if *l == name))?;
                    Some(Flow::Goto { out, to })
                });
                match (found, self.count(s)) {
                    (None, _) => self.wrong(place, &format!("there is no label '{name}' in this list of commands or around it")),
                    (_, Err(why)) => Flow::Stop(why),
                    (Some(flow), Ok(())) => flow,
                }
            }
        }
    }

    /// One round of a loop. `Err` holds what comes after the loop.
    fn round<'s>(&mut self, s: &'s Statement, body: &'s [Statement], around: &mut Vec<&'s [Statement]>) -> Result<(), Flow> {
        self.count(s).map_err(Flow::Stop)?;
        self.loops += 1;
        let flow = self.list(body, around);
        self.loops -= 1;
        match flow {
            Flow::Next | Flow::Continue(1) => Ok(()),
            Flow::Break(1) => Err(Flow::Next),
            Flow::Break(n) => Err(Flow::Break(n - 1)),
            Flow::Continue(n) => Err(Flow::Continue(n - 1)),
            other => Err(other),
        }
    }

    /// Counts a round. All rounds of one statement count together, however often the loop is
    /// begun, so that loops within loops end as well. What the rounds leave behind is counted
    /// too: a machine is out of memory long before a loop with an analysis in it has gone round
    /// a million times.
    fn count(&mut self, s: &Statement) -> Result<(), String> {
        // A loop with nothing in it has to be stoppable as well.
        if self.host.cancelled() {
            return Err("cancelled".into());
        }
        let limit = self.variables.number("looplimit").map_or(self.limit, |x| math::max(x, 0.0) as u64);
        let held = self.plots.held() + self.variables.held() + self.kept + self.ended.measured.len() * std::mem::size_of::<Measured>();
        let (rounds, before) = self.rounds.entry(s.number).or_insert((0, held));
        if *rounds >= limit {
            return Err(format!("{}: gone round {limit} times and taken for endless. 'set looplimit = N' in the block allows more", s.place));
        }
        let most = self.variables.number("memlimit").unwrap_or(MOST_LEFT);
        if held.saturating_sub(*before) as f64 > most {
            return Err(format!(
                "{}: {rounds} rounds have left more than {} MB in memory. 'destroy all' lets go of the plots, 'save' takes fewer signals, and \
                 'set memlimit = N' in the block allows N bytes",
                s.place,
                most / 1e6
            ));
        }
        *rounds += 1;
        Ok(())
    }

    /// `break` and `continue`, over one loop or as many as the number says.
    fn leave(&mut self, place: &str, word: &str, n: &str, flow: impl Fn(usize) -> Flow) -> Flow {
        let n = match self.text(n) {
            Ok(n) if n.is_empty() => Some(1),
            Ok(n) => n.parse::<usize>().ok().filter(|n| *n > 0),
            Err(p) => return self.wrong(place, &p.message),
        };
        match n {
            None => self.wrong(place, &format!("the form is '{word} [NUMBER OF LOOPS]'")),
            Some(n) if n > self.loops => self.wrong(place, &format!("'{word}' stands in {} loops, not {n}", self.loops)),
            Some(n) => flow(n),
        }
    }

    /// How often `repeat` goes round; `None` for ever.
    fn times(&mut self, text: &str) -> Result<Option<u64>, Problem> {
        let words = self.words(text, Digits::All)?;
        match &words[..] {
            [] => Ok(None),
            [w] => match w.number.or_else(|| as_number(&w.text)) {
                Some(x) if x >= 0.0 => Ok(Some(x as u64)),
                Some(x) => Err(Problem::new(format!("cannot repeat {x} times"))),
                None => Err(Problem::new(format!("'{}' is no number of times. The value of a vector is '$&NAME'", w.text))),
            },
            _ => Err(Problem::new("the form is 'repeat [NUMBER]'")),
        }
    }

    fn foreach(&mut self, text: &str) -> Result<(String, Vec<Value>), Problem> {
        let words = self.words(&text.to_lowercase(), Digits::Six)?;
        let Some((name, words)) = words.split_first() else { return Err(Problem::new("the form is 'foreach NAME VALUE ...'")) };
        // ngspice takes the parentheses of a list for values; nobody means that.
        let words = list_items(words);
        // A word stays as it was typed here, `1.50`, where `set` would make a number of it. Only
        // its case is lost, as in ngspice.
        let value = |w: Word| match w.number {
            Some(x) => Value::Written(w.text, x),
            None => Value::Text(w.text),
        };
        Ok((name.text.clone(), words.into_iter().map(value).filter(|v| *v != Value::Text(String::new())).collect()))
    }

    /// Whether a condition holds: ngspice asks for any element that is not zero. One that
    /// cannot be worked out is an error and does not hold.
    fn holds(&mut self, place: &str, condition: &str) -> bool {
        if condition.trim().is_empty() {
            self.fail(place, "a condition is missing");
            return false;
        }
        let found = self.expression(condition).and_then(|text| {
            // `if $x` where the variable has an empty text.
            if text.trim().is_empty() {
                return Ok(false);
            }
            let v = self.evaluate(&text)?;
            let known = |v: &Values, k: usize| v.at(k).iter().all(|x| !x.is_nan());
            match (0..v.values.len()).find(|&k| known(&v.values, k) && v.values.at(k) != [0.0, 0.0]) {
                Some(_) => Ok(true),
                None if (0..v.values.len()).all(|k| known(&v.values, k)) => Ok(false),
                None => Err(Problem::new(format!("'{}' is not a number", text.trim()))),
            }
        });
        found.unwrap_or_else(|p| {
            self.fail(place, &p.message);
            false
        })
    }

    // What commands are made of.

    /// Ends a statement that went wrong; the block goes on, as in ngspice.
    pub(crate) fn wrong(&mut self, place: &str, why: &str) -> Flow {
        match self.host.fault() {
            // It is no mistake of this line.
            Some(fault) => Flow::Stop(fault.message),
            None => {
                self.fail(place, why);
                Flow::Next
            }
        }
    }

    /// Tells what went wrong, a line for each line of `why`, and counts it once.
    pub fn fail(&mut self, place: &str, why: &str) {
        for line in why.lines() {
            self.kept += LINE + line.len();
            (self.hear)(Said::Error(&format!("{place}: {line}")));
        }
        self.ended.failed += 1;
    }

    /// Tells once that something is asked for and not done.
    pub fn tell(&mut self, place: &str, what: &str) {
        // The same sentence from another line says nothing new.
        let known = self.ended.told.iter().any(|t| t.strip_suffix(what).is_some_and(|p| p.ends_with(": ")));
        if !known {
            self.ended.told.push(format!("{place}: {what}"));
        }
    }

    /// Lines of output.
    pub fn say(&mut self, text: &str) {
        for line in text.lines() {
            self.kept += LINE + line.len();
            let begun = std::mem::take(&mut self.line);
            match begun.is_empty() {
                true => (self.hear)(Said::Output(line)),
                false => (self.hear)(Said::Output(&(begun + line))),
            }
        }
    }

    /// Output without the end of its line.
    pub fn begin_line(&mut self, text: &str) {
        self.kept += text.len();
        self.line.push_str(text);
    }

    /// Ends a line that was begun.
    pub fn end_line(&mut self) {
        if !self.line.is_empty() {
            self.say("\n");
        }
    }

    pub fn view(&self) -> View<'_> {
        View { host: &*self.host, plots: &self.plots, functions: &self.functions, degrees: self.degrees(), random: &self.random }
    }

    fn degrees(&self) -> bool {
        matches!(self.variables.get("units"), Some(Value::Text(t)) if t.to_lowercase().starts_with("deg"))
    }

    /// The tokens of a line. One that asks for something unknown is not carried out.
    pub fn tokens(&self, text: &str, split: Split, digits: Digits) -> Result<Vec<Token>, Problem> {
        let mut wrong = Vec::new();
        let found = tokens(text, split, self, digits, &mut wrong);
        if wrong.is_empty() { Ok(found) } else { Err(Problem::new(wrong.join("\n"))) }
    }

    pub fn words(&self, text: &str, digits: Digits) -> Result<Vec<Word>, Problem> {
        let mut wrong = Vec::new();
        let found = words(text, self, digits, &mut wrong);
        if wrong.is_empty() { Ok(found) } else { Err(Problem::new(wrong.join("\n"))) }
    }

    /// The words with single blanks.
    pub fn text(&self, text: &str) -> Result<String, Problem> {
        Ok(self.words(text, Digits::Six)?.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "))
    }

    /// The text of an expression, in lower case, which is how ngspice prints it.
    pub fn expression(&self, text: &str) -> Result<String, Problem> {
        let mut wrong = Vec::new();
        let found = expression(text, self, &mut wrong);
        // A name in double quotes is that name: `print "a"`.
        if wrong.is_empty() { Ok(found.replace('"', "").to_lowercase()) } else { Err(Problem::new(wrong.join("\n"))) }
    }

    pub fn evaluate(&self, text: &str) -> Result<Vector, Problem> {
        eval(&parse(text)?, &self.view())
    }

    /// One number.
    pub fn number(&mut self, place: &str, text: &str) -> Result<f64, Problem> {
        let mut dropped = false;
        let x = scalar(&parse(text)?, &self.view(), &mut dropped)?;
        if dropped {
            self.tell(place, "a complex value was taken for a number: its real part. vm(), vdb() and vp() give magnitude and phase");
        }
        Ok(x)
    }

    /// Takes over what analyses made; the last plot is the current one then.
    pub fn take(&mut self, ran: Ran) -> Result<(), Problem> {
        for made in ran.made {
            let measured = self.add(made);
            self.measured(measured);
        }
        for m in ran.measured {
            self.keep_measured(m);
        }
        self.variables.set("sim_status", Value::Number(f64::from(u8::from(ran.failed.is_some()))));
        ran.failed.map_or(Ok(()), Err)
    }

    /// The cards after the block. Their results are shown by whoever shows those of a deck
    /// without a block.
    fn rest(&mut self) {
        let kept: Vec<usize> = self.plots.iter().filter_map(|p| p.origin).collect();
        let ran = self.host.rest(&kept);
        for made in ran.made {
            let measured = self.add(made);
            self.ended.measured.extend(measured);
        }
        self.ended.measured.extend(ran.measured);
        self.ended.rest = ran.failed;
    }

    fn add(&mut self, made: Made) -> Vec<Measured> {
        let name = kind_name(made.kind);
        let mut plot = Plot::new(made.kind, &made.title, made.vectors, made.scale);
        plot.rows = made.rows;
        plot.tran = made.tran;
        plot.origin = Some(self.handed);
        self.handed += 1;
        self.plots.add(plot, name);
        made.measured
    }
}

/// What the name of a plot begins with.
pub(crate) fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Op => "op",
        Kind::Dc => "dc",
        Kind::Ac => "ac",
        Kind::Tran => "tran",
        Kind::Noise | Kind::NoiseTotal => "noise",
        Kind::Tf => "tf",
        Kind::Sens => "sens",
        Kind::Pz => "pz",
        Kind::Spectrum => "sp",
        Kind::Other => "unknown",
    }
}

impl Known for Block<'_> {
    fn variable(&self, name: &str) -> Option<Value> {
        let text = |t: &str| Some(Value::Text(t.to_string()));
        match name.to_lowercase().as_str() {
            "inputdir" => text(&self.host.folder()),
            "curplot" => text(&self.plots.current().name),
            "curplotname" => text(&self.plots.current().title),
            "curplottitle" => text(&self.plot_title(self.plots.current())),
            "plots" => Some(Value::List(self.plots.iter().map(|p| Value::Text(p.name.clone())).collect())),
            // This program never asks anything.
            "batchmode" => Some(Value::Number(1.0)),
            _ => self.variables.get(name).cloned(),
        }
    }

    fn vector(&self, name: &str) -> Result<Vec<f64>, String> {
        if name.is_empty() {
            return Err("'$&' needs the name of a vector; the value of an expression has to go into one first, with 'let'".into());
        }
        let v = parse(name).and_then(|e| eval(&e, &self.view())).map_err(|p| format!("'$&{name}': {}", p.message))?;
        Ok(v.values.real_parts().into_owned())
    }
}
