/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Measurements on a plot: the card `.meas` and the command `meas`.
//!
//! A signal is the straight lines through its rows, in the order of the run, and every form is
//! worked out exactly on those lines: a window is cut where it says, not at the next row.

use crate::curve::{integral, integral_of_square, place, short_way, Curve, Rows, ROUNDING};
use crate::eval::{eval, eval_number, one_turn};
use crate::expr::{brief, calls, names, parse, parse_value, signals, Expr};
use crate::format::{figure, short};
use crate::types::{Kind, Measured, Plotted, Problem, Scope};

/// One measurement, as a card or a command wrote it.
#[derive(Clone, Debug, PartialEq)]
pub struct Measure {
    name: String,
    analysis: Kind,
    form: Form,
    /// What was read and has no effect.
    notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum Form {
    TrigTarg(Mark, Mark),
    When(Box<Event>),
    Find(Expr, Mark),
    Slope(Expr, Mark),
    Over(Over, Expr, Box<Span>),
    Param(Expr),
    /// It could not be read. The measurement exists and fails, so that whoever looks for its
    /// result finds the reason.
    Unread { form: String, why: String },
}

/// A place on the scale: named, or found by an event.
#[derive(Clone, Debug, PartialEq)]
enum Mark {
    At(Expr),
    Event(Box<Event>),
}

/// A signal reaches a level or meets another signal.
#[derive(Clone, Debug, PartialEq)]
struct Event {
    signal: Expr,
    level: Expr,
    direction: Direction,
    count: Count,
    window: Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Rise,
    Fall,
    Cross,
}

#[derive(Clone, Debug, PartialEq)]
enum Count {
    Last,
    /// From 1.
    Number(Expr),
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Window {
    td: Option<Expr>,
    from: Option<Expr>,
    to: Option<Expr>,
}

/// Which part of the run a form such as AVG looks at.
#[derive(Clone, Debug, PartialEq)]
enum Span {
    Window(Window),
    /// `avg v(out) trig v(a)=1 targ v(b)=1`, as LTspice writes it. A side that is missing is
    /// that end of the data.
    Between(Option<Mark>, Option<Mark>),
}

/// What a form over a window gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Over {
    Avg,
    Rms,
    Integ,
    Min,
    Max,
    Pp,
    MinAt,
    MaxAt,
}

const OVER: [(&str, Over); 9] = [
    ("avg", Over::Avg),
    ("rms", Over::Rms),
    ("integ", Over::Integ),
    ("integral", Over::Integ),
    ("min", Over::Min),
    ("max", Over::Max),
    ("pp", Over::Pp),
    ("min_at", Over::MinAt),
    ("max_at", Over::MaxAt),
];

/// The analysis that a card names, `None` for a word that is none.
fn analysis(word: &str) -> Option<Kind> {
    Some(match word {
        "tran" => Kind::Tran,
        "ac" => Kind::Ac,
        "dc" => Kind::Dc,
        "noise" => Kind::Noise,
        // What `fft` made. ngspice has it for the command only.
        "sp" => Kind::Spectrum,
        // Analyses of this and other simulators along which nothing can be measured here.
        "op" | "tf" | "fft" | "four" | "tran_cont" | "ac_cont" | "dc_cont" | "noise_cont" => Kind::Other,
        _ => return None,
    })
}

/// The words after which a measurement begins, besides those of `OVER`.
const PLACES: [&str; 7] = ["trig", "targ", "when", "find", "deriv", "derivative", "param"];

/// Whether a card leaves out its analysis, as LTspice allows: `.meas top max v(out)`. It then
/// holds for every one that the deck runs. Put the word in front to read it.
pub fn lacks_analysis(words: &str) -> bool {
    let mut words = Words::new(words);
    let first = words.next().unwrap_or_default().to_lowercase();
    let form = words.next().unwrap_or_default().to_lowercase();
    analysis(&first).is_none() && (PLACES.contains(&form.as_str()) || OVER.iter().any(|o| o.0 == form))
}

/// Reads a measurement. `words` is the card after `.meas`, or the command after `meas`:
/// `tran trise trig v(out) val=0.1 rise=1 targ v(out) val=0.9 rise=1`. A form that is not known
/// is no error here: it gives a measurement that fails and says why. An error means that there
/// is no name to report under.
pub fn parse_measure(words: &str) -> Result<Measure, Problem> {
    let mut words = Words::new(words);
    let first = words.next().unwrap_or_default().to_lowercase();
    let kind = analysis(&first)
        .ok_or_else(|| Problem::new(format!("name the analysis first, tran, ac, dc or noise, not '{}'", brief(&first))))?;
    let name = words.next().filter(|w| *w != "=").ok_or_else(|| Problem::new("the measurement has no name"))?.to_lowercase();
    let mut notes = Vec::new();
    let form = words.peek().unwrap_or_default().to_lowercase();
    let read = match kind {
        Kind::Other => Err(Problem::new(format!("measurements on '{first}' are not built; there are tran, ac, dc and noise"))),
        _ => words.form(kind, &mut notes),
    };
    let form = read.unwrap_or_else(|p| Form::Unread { form, why: p.message });
    Ok(Measure { name, analysis: kind, form, notes })
}

/// The words of a measurement that have not been read.
pub(crate) struct Words<'a> {
    rest: &'a str,
}

impl<'a> Words<'a> {
    pub(crate) fn new(rest: &'a str) -> Words<'a> {
        Words { rest }
    }

    /// What has not been read.
    pub(crate) fn rest(&self) -> &'a str {
        self.rest
    }

    /// The next word and what follows it. A word ends at a blank or at `=`, unless that stands
    /// in parentheses or quotes; `=` is a word of its own.
    fn cut(&self) -> Option<(&'a str, &'a str)> {
        let text = self.rest.trim_start();
        if let Some(rest) = text.strip_prefix('=') {
            return Some((&text[..1], rest));
        }
        let end = |from: usize| {
            let mut open = 0usize;
            let mut quote = None;
            for (k, c) in text[from..].char_indices() {
                match c {
                    _ if quote == Some(c) => quote = None,
                    _ if quote.is_some() => {}
                    '\'' | '"' => quote = Some(c),
                    '(' | '[' | '{' => open += 1,
                    ')' | ']' | '}' => open = open.saturating_sub(1),
                    _ if open == 0 && (c == '=' || c.is_whitespace()) => return from + k,
                    _ => {}
                }
            }
            text.len()
        };
        let mut at = end(0);
        // `v (out)` is one signal.
        let more = text[at..].trim_start();
        const SIGNALS: [&str; 13] = ["v", "i", "vm", "vp", "vr", "vi", "vdb", "im", "ip", "ir", "ii", "idb", "par"];
        if more.starts_with('(') && SIGNALS.iter().any(|s| text[..at].eq_ignore_ascii_case(s)) {
            at = end(text.len() - more.len());
        }
        (at > 0).then(|| text.split_at(at))
    }

    fn peek(&self) -> Option<&'a str> {
        self.cut().map(|c| c.0)
    }

    pub(crate) fn next(&mut self) -> Option<&'a str> {
        let (word, rest) = self.cut()?;
        self.rest = rest;
        Some(word)
    }

    fn eat(&mut self, word: &str) -> bool {
        let found = self.peek().is_some_and(|w| w.eq_ignore_ascii_case(word));
        if found {
            self.next();
        }
        found
    }

    /// An expression without blanks.
    fn signal(&mut self, of: &str) -> Result<Expr, Problem> {
        match self.next() {
            Some(word) if word != "=" => parse(word),
            _ => Err(Problem::new(format!("the signal after {} is missing", of.to_uppercase()))),
        }
    }

    /// The value after `=`.
    fn value(&mut self, of: &str) -> Result<Expr, Problem> {
        let word = if self.eat("=") { self.next() } else { None };
        parse_value(word.ok_or_else(|| Problem::new(format!("write {}=value", of.to_uppercase())))?)
    }

    fn form(&mut self, kind: Kind, notes: &mut Vec<String>) -> Result<Form, Problem> {
        let form = self.next().ok_or_else(|| Problem::new("it does not say what to measure"))?.to_lowercase();
        if let Some((_, over)) = OVER.iter().find(|o| o.0 == form) {
            let signal = self.signal(&form)?;
            let mut window = Window::default();
            let (mut trig, mut targ) = (None, None);
            while let Some(word) = self.next() {
                let side = match word.to_lowercase().as_str() {
                    "trig" => &mut trig,
                    "targ" => &mut targ,
                    _ => {
                        self.window_word(word, kind, &mut window, notes)?;
                        // A range has its ends from the one or from the other.
                        if (trig.is_some() || targ.is_some()) && window != Window::default() {
                            return Err(unknown(word));
                        }
                        continue;
                    }
                };
                if side.is_some() || window != Window::default() {
                    return Err(unknown(word));
                }
                *side = Some(self.side(word, kind, notes)?);
            }
            let events = trig.is_some() || targ.is_some();
            let span = if events { Span::Between(trig, targ) } else { Span::Window(window) };
            return Ok(Form::Over(*over, signal, Box::new(span)));
        }
        match form.as_str() {
            "trig" | "targ" => {
                let first = self.side(&form, kind, notes)?;
                let other = if form == "trig" { "targ" } else { "trig" };
                if !self.eat(other) {
                    // `trig at=2m td=1m`: a place that is named waits for nothing.
                    let missing = Problem::new(format!("{} is missing", other.to_uppercase()));
                    return Err(self.next().map_or(missing, unknown));
                }
                let second = self.side(other, kind, notes)?;
                if let Some(word) = self.next() {
                    return Err(unknown(word));
                }
                Ok(if form == "trig" { Form::TrigTarg(first, second) } else { Form::TrigTarg(second, first) })
            }
            "when" => Ok(Form::When(Box::new(self.event(kind, notes)?))),
            "find" | "deriv" | "derivative" => {
                let signal = self.signal(&form)?;
                let word = self.next().unwrap_or_default().to_lowercase();
                let mark = match word.as_str() {
                    "at" => {
                        let at = self.value("at")?;
                        while let Some(word) = self.next() {
                            self.unused(word, notes)?;
                        }
                        Mark::At(at)
                    }
                    "when" => Mark::Event(Box::new(self.event(kind, notes)?)),
                    _ => return Err(Problem::new(format!("{} needs AT=x or WHEN signal=x", form.to_uppercase()))),
                };
                Ok(if form == "find" { Form::Find(signal, mark) } else { Form::Slope(signal, mark) })
            }
            "param" => {
                self.eat("=");
                // Without quotes the expression goes on to the end of the card.
                let quoted = self.rest.trim_start().starts_with(['\'', '{']);
                let text = if quoted { self.next().unwrap_or_default() } else { std::mem::take(&mut self.rest) };
                while let Some(word) = self.next() {
                    self.unused(word, notes)?;
                }
                Ok(Form::Param(parse_value(text)?))
            }
            _ => Err(Problem::new(format!("the form '{}' is not known", brief(&form)))),
        }
    }

    /// What stands after TRIG or TARG.
    fn side(&mut self, side: &str, kind: Kind, notes: &mut Vec<String>) -> Result<Mark, Problem> {
        let start = self.rest;
        if self.eat("at") && self.peek() == Some("=") {
            return Ok(Mark::At(self.value("at")?));
        }
        self.rest = start;
        let signal = self.signal(side)?;
        // LTspice writes `trig v(out)=0.5`, HSPICE and ngspice `trig v(out) val=0.5`.
        let level = if self.peek() == Some("=") { Some(self.value("val")?) } else { None };
        Ok(Mark::Event(Box::new(self.event_words(signal, level, Some(side), kind, notes)?)))
    }

    /// `signal=level` and the words after it, to the end.
    fn event(&mut self, kind: Kind, notes: &mut Vec<String>) -> Result<Event, Problem> {
        let signal = self.signal("when")?;
        let level = self.value(signal.text())?;
        self.event_words(signal, Some(level), None, kind, notes)
    }

    fn event_words(
        &mut self,
        signal: Expr,
        mut level: Option<Expr>,
        side: Option<&str>,
        kind: Kind,
        notes: &mut Vec<String>,
    ) -> Result<Event, Problem> {
        let mut window = Window::default();
        let mut which = None;
        while let Some(word) = self.peek().map(str::to_lowercase) {
            if side.is_some() && matches!(word.as_str(), "trig" | "targ") {
                break;
            }
            self.next();
            let direction = match word.as_str() {
                "val" if level.is_none() => {
                    level = Some(self.value("val")?);
                    continue;
                }
                "rise" => Direction::Rise,
                "fall" => Direction::Fall,
                "cross" => Direction::Cross,
                // Each side of TRIG and TARG has a delay and no window.
                "from" | "to" if side.is_some() => return Err(unknown(&word)),
                _ => {
                    self.window_word(&word, kind, &mut window, notes)?;
                    continue;
                }
            };
            if which.is_some() {
                return Err(Problem::new("write only one of CROSS, RISE and FALL"));
            }
            let from = self.rest;
            let last = self.eat("=") && self.eat("last");
            which = Some(if last {
                (direction, Count::Last)
            } else {
                self.rest = from;
                (direction, Count::Number(self.value(&word)?))
            });
        }
        let level = level.ok_or_else(|| Problem::new(format!("VAL is missing after {}", side.unwrap_or("when").to_uppercase())))?;
        let (direction, count) = match which {
            Some(which) => which,
            None => (Direction::Cross, Count::Number(parse_value("1")?)),
        };
        Ok(Event { signal, level, direction, count, window })
    }

    /// TD, FROM or TO, or a word without effect.
    fn window_word(&mut self, word: &str, kind: Kind, window: &mut Window, notes: &mut Vec<String>) -> Result<(), Problem> {
        let end = match word.to_lowercase().as_str() {
            "td" => &mut window.td,
            "from" => &mut window.from,
            "to" => &mut window.to,
            _ => return self.unused(word, notes),
        };
        let value = self.value(word)?;
        if word.eq_ignore_ascii_case("td") && kind != Kind::Tran {
            notes.push("TD is a delay in time and has no effect outside a transient analysis".to_string());
        } else {
            *end = Some(value);
        }
        Ok(())
    }

    /// Words that serve an optimiser, of which there is none.
    fn unused(&mut self, word: &str, notes: &mut Vec<String>) -> Result<(), Problem> {
        if !["goal", "minval", "weight"].iter().any(|w| word.eq_ignore_ascii_case(w)) {
            return Err(unknown(word));
        }
        self.value(word)?;
        notes.push(format!("{} has no effect: nothing is optimised here", word.to_uppercase()));
        Ok(())
    }
}

fn unknown(word: &str) -> Problem {
    Problem::new(format!("'{}' is not expected here", brief(word)))
}

impl Measure {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn analysis(&self) -> Kind {
        self.analysis
    }

    /// Whether it works out an expression of numbers and results.
    pub fn is_param(&self) -> bool {
        matches!(self.form, Form::Param(_))
    }

    /// What was read and has no effect, for the user.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// The signals that must be saved, as a `.save` card would name them. A bare name is given
    /// as it stands; it may be a parameter.
    pub fn signals(&self) -> Vec<String> {
        let mut found = Vec::new();
        let mut add = |expr: &Expr| {
            for name in signals(expr) {
                if !found.contains(&name) {
                    found.push(name);
                }
            }
        };
        match &self.form {
            Form::Find(signal, _) | Form::Slope(signal, _) | Form::Over(_, signal, _) => add(signal),
            Form::Param(expr) => {
                // A bare name is a number there.
                add(expr);
                found.retain(|name| name.contains(['(', '@', '#']));
                return found;
            }
            _ => {}
        }
        for event in self.events() {
            add(&event.signal);
            add(&event.level);
        }
        found
    }

    /// The bare names in values and in PARAM: parameters, and results of other measurements.
    pub fn uses(&self) -> Vec<String> {
        sorted(self.values().into_iter().flat_map(names))
    }

    /// The functions it calls, among them those of the deck.
    pub fn calls(&self) -> Vec<String> {
        let signals = match &self.form {
            Form::Find(signal, _) | Form::Slope(signal, _) | Form::Over(_, signal, _) => Some(signal),
            _ => None,
        };
        let signals = signals.into_iter().chain(self.events().into_iter().map(|e| &e.signal));
        sorted(self.values().into_iter().chain(signals).flat_map(calls))
    }

    /// Everything that has to be one number.
    fn values(&self) -> Vec<&Expr> {
        fn window(w: &Window) -> impl Iterator<Item = &Expr> {
            [&w.td, &w.from, &w.to].into_iter().flatten()
        }
        let mut values: Vec<&Expr> = Vec::new();
        match &self.form {
            Form::TrigTarg(a, b) => values.extend([a, b].into_iter().filter_map(Mark::named)),
            Form::Find(_, mark) | Form::Slope(_, mark) => values.extend(mark.named()),
            Form::Over(_, _, span) => match &**span {
                Span::Window(w) => values.extend(window(w)),
                Span::Between(a, b) => values.extend([a, b].into_iter().flatten().filter_map(Mark::named)),
            },
            Form::Param(expr) => values.push(expr),
            Form::When(_) | Form::Unread { .. } => {}
        }
        for event in self.events() {
            values.push(&event.level);
            if let Count::Number(n) = &event.count {
                values.push(n);
            }
            values.extend(window(&event.window));
        }
        values
    }

    fn events(&self) -> Vec<&Event> {
        let marks = match &self.form {
            Form::TrigTarg(a, b) => vec![a, b],
            Form::Find(_, mark) | Form::Slope(_, mark) => vec![mark],
            Form::When(event) => return vec![event],
            Form::Over(_, _, span) => match &**span {
                Span::Between(a, b) => [a, b].into_iter().flatten().collect(),
                Span::Window(_) => Vec::new(),
            },
            Form::Param(_) | Form::Unread { .. } => Vec::new(),
        };
        marks.into_iter().filter_map(|m| if let Mark::Event(e) = m { Some(&**e) } else { None }).collect()
    }

    fn form_name(&self) -> String {
        let of = |name: &str, mark: &Mark| match mark {
            Mark::At(_) => format!("{name}-at"),
            Mark::Event(_) => format!("{name}-when"),
        };
        match &self.form {
            Form::TrigTarg(..) => "trig-targ".to_string(),
            Form::When(_) => "when".to_string(),
            Form::Find(_, mark) => of("find", mark),
            Form::Slope(_, mark) => of("deriv", mark),
            Form::Over(over, ..) => OVER.iter().find(|o| o.1 == *over).map_or("", |o| o.0).to_string(),
            Form::Param(_) => "param".to_string(),
            Form::Unread { form, .. } => form.clone(),
        }
    }

    /// The result when it cannot be measured at all, for this reason.
    pub fn failed(&self, why: impl Into<String>) -> Measured {
        Measured { why: Some(why.into()), ..self.empty() }
    }

    fn empty(&self) -> Measured {
        Measured {
            name: self.name.clone(),
            analysis: self.analysis,
            form: self.form_name(),
            value: None,
            at: None,
            from: None,
            to: None,
            trig: None,
            targ: None,
            why: None,
        }
    }

    /// Measures on the scope's current plot. Never fails as a call: a failure is in the result.
    pub fn measure(&self, scope: &dyn Scope) -> Measured {
        self.measure_noting(scope, &mut Vec::new())
    }

    /// The same, and adds to `notes` what the user has to be told about this result.
    pub fn measure_noting(&self, scope: &dyn Scope, notes: &mut Vec<String>) -> Measured {
        let mut result = self.empty();
        let mut work = Work { scope, kind: self.analysis, real_part: None, at_the_end: None };
        let value = work.form(&self.form, &mut result);
        if let Some(signal) = work.real_part {
            notes.push(format!(
                "'{}' is complex and its real part was measured; vm(), vdb() and vp() give magnitude, decibels and phase",
                brief(&signal)
            ));
        }
        if let Some(expression) = work.at_the_end {
            notes.push(format!("the signals in '{}' are taken at the last row: PARAM is one number", brief(&expression)));
        }
        match value {
            Ok(x) if x.is_finite() => Measured { value: Some(x), ..result },
            Ok(_) => self.failed("the result is not a number"),
            Err(p) => self.failed(p.message),
        }
    }
}

impl Mark {
    fn named(&self) -> Option<&Expr> {
        match self {
            Mark::At(x) => Some(x),
            Mark::Event(_) => None,
        }
    }
}

/// Where a window begins and where it ends, on the scale; `None` where the data do.
type Ends = (Option<f64>, Option<f64>);

/// One measurement being made.
struct Work<'a> {
    scope: &'a dyn Scope,
    kind: Kind,
    /// The first signal that lost an imaginary part.
    real_part: Option<String>,
    /// The expression of PARAM, if signals are in it.
    at_the_end: Option<String>,
}

impl<'a> Work<'a> {
    fn form(&mut self, form: &Form, result: &mut Measured) -> Result<f64, Problem> {
        match form {
            Form::Unread { why, .. } => Err(Problem::new(why.clone())),
            Form::Param(expr) => self.last(expr),
            Form::When(event) => {
                let curves = Rows::curves(self.plot()?, true)?;
                Ok(self.event(event, &curves)?.1)
            }
            Form::TrigTarg(trig, targ) => {
                let curves = Rows::curves(self.plot()?, true)?;
                let mut side = |mark: &Mark, name: &str| {
                    self.mark(mark, &curves).map(|m| m.1).map_err(|p| Problem::new(format!("{name}: {p}")))
                };
                let (from, to) = (side(trig, "trig")?, side(targ, "targ")?);
                (result.trig, result.targ) = (Some(from), Some(to));
                Ok(to - from)
            }
            Form::Find(signal, mark) | Form::Slope(signal, mark) => {
                let curves = Rows::curves(self.plot()?, true)?;
                let (which, at) = self.mark(mark, &curves)?;
                // A place that was named is on the first curve that reaches it.
                let candidates = which.map_or(0..curves.len(), |k| k..k + 1);
                let (rows, s) = candidates.into_iter().find_map(|k| Some((&curves[k], curves[k].along(at)?))).ok_or_else(|| {
                    let (low, high) = extent(curves.iter().map(Rows::range));
                    Problem::new(format!("{} lies outside the data, {} to {}", self.at(at), self.at(low), self.at(high)))
                })?;
                let curve = self.curve(signal, rows)?;
                result.at = Some(at);
                let y = if matches!(form, Form::Find(..)) {
                    curve.at(s)
                } else {
                    curve.slope(s).ok_or_else(|| Problem::new("a slope needs two rows"))?
                };
                if y.is_nan() {
                    return Err(Problem::new(format!("{} is not a number at {}", brief(signal.text()), self.at(at))));
                }
                Ok(y)
            }
            Form::Over(over, signal, span) => self.over(*over, signal, span, result),
        }
    }

    fn over(&mut self, over: Over, signal: &Expr, span: &Span, result: &mut Measured) -> Result<f64, Problem> {
        let plot = self.plot()?;
        let ends = match span {
            Span::Window(window) => self.ends(window)?,
            Span::Between(trig, targ) => self.between(trig, targ)?,
        };
        // How much there was is held by all rows, what the signal was only by the solved ones.
        if matches!(over, Over::Avg | Over::Rms | Over::Integ) {
            let rows = Rows::new(plot, false)?;
            let (from, to) = self.window(ends, &rows)?;
            let corners = self.corners(signal, &rows, (from, to), result)?;
            // A spectrum of noise is a density: its squares add up.
            let noise = self.kind == Kind::Noise;
            return Ok(match over {
                Over::Integ if noise => integral_of_square(&corners).sqrt(),
                // Along the run, so that a sweep downward gives the other sign. Never -0.
                Over::Integ => integral(&corners) * rows.direction() + 0.0,
                Over::Avg if !noise => integral(&corners) / (to - from),
                _ => (integral_of_square(&corners) / (to - from)).sqrt(),
            });
        }
        let curves = Rows::curves(plot, true)?;
        // Place and value. The first place counts at which it is reached, and a later one is no
        // higher if only the last digits say so, far below what any simulation knows.
        const SAME: f64 = 1e-12;
        let more = |a: f64, b: f64| a - b > SAME * b.abs();
        let mut least: Option<(f64, f64)> = None;
        let mut most: Option<(f64, f64)> = None;
        for (k, from, to) in self.windows(ends, &curves)? {
            let rows = &curves[k];
            for (s, y) in self.corners(signal, rows, (from, to), result)? {
                if least.is_none_or(|l| more(l.1, y)) {
                    least = Some((rows.place(s), y));
                }
                if most.is_none_or(|m| more(y, m.1)) {
                    most = Some((rows.place(s), y));
                }
            }
        }
        let (Some(least), Some(most)) = (least, most) else { return Err(Problem::new("the analysis gave no rows")) };
        let extreme = if matches!(over, Over::Min | Over::MinAt) { least } else { most };
        Ok(match over {
            Over::Pp => most.1 - least.1,
            Over::MinAt | Over::MaxAt => extreme.0,
            _ => {
                result.at = Some(extreme.0);
                extreme.1
            }
        })
    }

    /// The corners of a signal in a window, whose ends are noted in the result.
    fn corners(&mut self, signal: &Expr, rows: &Rows, (from, to): (f64, f64), result: &mut Measured) -> Result<Vec<(f64, f64)>, Problem> {
        let corners = self.curve(signal, rows)?.between(from, to);
        if let Some(gap) = corners.iter().find(|c| !c.1.is_finite()) {
            return Err(Problem::new(format!("{} is not a number at {}", brief(signal.text()), self.at(rows.place(gap.0)))));
        }
        let ends = [(rows.place(from), rows.place(from)), (rows.place(to), rows.place(to))];
        let (low, high) = extent(ends.into_iter().chain(result.from.zip(result.to)));
        (result.from, result.to) = (Some(low), Some(high));
        Ok(corners)
    }

    fn plot(&self) -> Result<&'a dyn Plotted, Problem> {
        let plot = self.scope.current().ok_or_else(|| Problem::new("there are no results to measure"))?;
        if plot.kind() != self.kind {
            return Err(Problem::new(format!("the plot is {}, not {}", plot.kind().phrase(), self.kind.phrase())));
        }
        Ok(plot)
    }

    /// A place on the scale, for a message.
    fn at(&self, x: f64) -> String {
        self.scope.current().map_or_else(|| short(x), |plot| place(x, plot))
    }

    /// One number from a value. A signal is none, and its first element would be a guess.
    fn value(&self, expr: &Expr) -> Result<f64, Problem> {
        let vector = eval_number(expr, self.scope)?;
        let n = vector.values.len();
        if n != 1 {
            return Err(Problem::new(format!("'{}' is a signal with {n} rows; a number is needed here", brief(expr.text()))));
        }
        let [re, im] = vector.values.at(0);
        if re.is_nan() || im != 0.0 {
            return Err(Problem::new(format!("'{}' is not a real number", brief(expr.text()))));
        }
        Ok(re)
    }

    /// The value of PARAM. A signal in it has its last value, as in LTspice.
    fn last(&mut self, expr: &Expr) -> Result<f64, Problem> {
        let values = eval(expr, self.scope)?.values;
        if values.len() == 1 && names_no_signal(expr) {
            return self.value(expr);
        }
        let [re, im] = values.at(values.len().saturating_sub(1));
        if im != 0.0 {
            self.real_part.get_or_insert_with(|| expr.text().to_string());
        }
        self.at_the_end = Some(expr.text().to_string());
        Ok(re)
    }

    fn curve<'r>(&mut self, expr: &Expr, rows: &'r Rows) -> Result<Curve<'r>, Problem> {
        let plot = self.plot()?;
        let all = plot.scale().map_or(0, |k| plot.real(k).map_or_else(|| plot.complex(k).map_or(0, |v| v.len() / 2), <[f64]>::len));
        let mut vector = eval(expr, self.scope)?;
        if vector.values.len() == 1 && names_no_signal(expr) {
            vector = eval_number(expr, self.scope)?;
        }
        let mut dropped = false;
        let mut curve = rows
            .curve(&vector.values, all, &mut dropped)
            .map_err(|p| Problem::new(format!("'{}': {p}", brief(expr.text()))))?;
        curve.turn = vector.turn;
        if dropped {
            self.real_part.get_or_insert_with(|| expr.text().to_string());
        }
        Ok(curve)
    }

    /// The larger of TD and FROM, and TO, as far as they are written.
    fn ends(&self, window: &Window) -> Result<Ends, Problem> {
        let value = |x: &Option<Expr>| x.as_ref().map(|x| self.value(x)).transpose();
        let from = [value(&window.td)?, value(&window.from)?].into_iter().flatten().reduce(f64::max);
        Ok((from, value(&window.to)?))
    }

    /// The places of TRIG and TARG. For one that is not written the run begins or ends.
    fn between(&mut self, trig: &Option<Mark>, targ: &Option<Mark>) -> Result<Ends, Problem> {
        let curves = Rows::curves(self.plot()?, true)?;
        let [rows] = &curves[..] else {
            return Err(Problem::new(format!("the sweep has {} curves, and a range from TRIG to TARG needs one", curves.len())));
        };
        let mut side = |mark: &Option<Mark>, name: &str| {
            let found = mark.as_ref().map(|m| self.mark(m, &curves)).transpose();
            found.map(|m| m.map(|m| m.1)).map_err(|p| Problem::new(format!("{name}: {p}")))
        };
        let (from, to) = (side(trig, "trig")?, side(targ, "targ")?);
        // Along the run: a sweep may go downward.
        let (low, high) = rows.range();
        let (first, last) = if rows.direction() < 0.0 { (high, low) } else { (low, high) };
        let (a, b) = (from.unwrap_or(first), to.unwrap_or(last));
        if (b - a) * rows.direction() <= 0.0 {
            let begin = if from.is_some() { "TRIG" } else { "the start" };
            let end = if to.is_some() { "TARG" } else { "the end" };
            return Err(Problem::new(format!("{end}, at {}, does not come after {begin}, at {}", self.at(b), self.at(a))));
        }
        Ok((Some(a), Some(b)))
    }

    /// The part of the run between two ends, those of the data where there is none.
    fn window(&self, (mut from, mut to): Ends, rows: &Rows) -> Result<(f64, f64), Problem> {
        // A sweep may run downward, and its window be written so.
        if self.kind == Kind::Dc && from.zip(to).is_some_and(|(a, b)| a > b) {
            std::mem::swap(&mut from, &mut to);
        }
        rows.window(from.unwrap_or(f64::NEG_INFINITY), to.unwrap_or(f64::INFINITY)).ok_or_else(|| {
            let (low, high) = rows.range();
            let (a, b) = (from.unwrap_or(low), to.unwrap_or(high));
            Problem::new(if a >= b {
                format!("the window from {} to {} is empty", self.at(a), self.at(b))
            } else {
                format!("the window from {} to {} lies outside the data, {} to {}", self.at(a), self.at(b), self.at(low), self.at(high))
            })
        })
    }

    /// The curves that reach into the window, by number, with the ends of their part of it.
    fn windows(&self, ends: Ends, curves: &[Rows]) -> Result<Vec<(usize, f64, f64)>, Problem> {
        let mut found = Vec::new();
        let mut why = None;
        for (k, rows) in curves.iter().enumerate() {
            match self.window(ends, rows) {
                Ok((from, to)) => found.push((k, from, to)),
                Err(p) => why = why.or(Some(p)),
            }
        }
        why.filter(|_| found.is_empty()).map_or(Ok(found), Err)
    }

    /// A place by its value on the scale, and which curve it is on, unless it was only named.
    fn mark(&mut self, mark: &Mark, curves: &[Rows]) -> Result<(Option<usize>, f64), Problem> {
        match mark {
            Mark::At(x) => Ok((None, self.value(x)?)),
            Mark::Event(event) => self.event(event, curves).map(|(k, x)| (Some(k), x)),
        }
    }

    /// Where the event happens: on which curve, and the place on the scale. The count goes on
    /// from one curve to the next.
    fn event(&mut self, event: &Event, curves: &[Rows]) -> Result<(usize, f64), Problem> {
        let wanted = match &event.count {
            Count::Last => None,
            Count::Number(n) => {
                let x = self.value(n)?;
                if x < 1.0 || x.fract() != 0.0 {
                    return Err(Problem::new(format!("{}: count from 1, not {}", event.direction.word(), short(x))));
                }
                Some(x)
            }
        };
        let mut found = Vec::new();
        let mut ends = Vec::new();
        for (which, from, to) in self.windows(self.ends(&event.window)?, curves)? {
            let rows = &curves[which];
            let signal = self.curve(&event.signal, rows)?;
            let level = self.curve(&event.level, rows)?;
            let (y, l) = (signal.between(from, to), level.between(from, to));
            let mut distance: Vec<(f64, f64)> = y.iter().zip(&l).map(|(y, l)| (y.0, y.1 - l.1)).collect();
            if let Some(gap) = distance.iter().find(|d| !d.1.is_finite()) {
                let text = format!("{} = {}", brief(event.signal.text()), brief(event.level.text()));
                return Err(Problem::new(format!("'{text}' cannot be decided at {}: a side is not a number there", self.at(rows.place(gap.0)))));
            }
            // Whether the curve is on the level must not hang on the last digit, least of all where
            // a window begins: another measurement may have found the level there.
            let size = |corners: &[(f64, f64)]| corners.iter().fold(0f64, |most, c| most.max(c.1.abs()));
            let everywhere = ROUNDING * (size(&y) + size(&l));
            for (s, d) in &mut distance {
                let cut = if *s == from || *s == to { signal.doubt(*s) + level.doubt(*s) } else { 0.0 };
                if d.abs() <= everywhere + cut {
                    *d = 0.0;
                }
            }
            let pieces = without_turns(distance, one_turn(signal.turn, level.turn));
            let counted = pieces.iter().flat_map(|p| crossings(p)).filter(|c| event.direction == Direction::Cross || c.1 == event.direction);
            found.extend(counted.map(|c| (which, rows.place(c.0))));
            ends.extend([(rows.place(from), rows.place(from)), (rows.place(to), rows.place(to))]);
        }
        let hit = match wanted {
            None => found.last(),
            Some(n) if n <= found.len() as f64 => found.get(n as usize - 1),
            Some(_) => None,
        };
        hit.copied().ok_or_else(|| {
            let what = match (level_number(&event.level, self), event.direction) {
                (Some(l), Direction::Rise) => format!("rises to {}", short(l)),
                (Some(l), Direction::Fall) => format!("falls to {}", short(l)),
                (Some(l), Direction::Cross) => format!("reaches {}", short(l)),
                (None, Direction::Rise) => format!("rises to {}", brief(event.level.text())),
                (None, Direction::Fall) => format!("falls to {}", brief(event.level.text())),
                (None, Direction::Cross) => format!("meets {}", brief(event.level.text())),
            };
            let (low, high) = extent(ends);
            let place = format!("between {} and {}", self.at(low), self.at(high));
            let signal = brief(event.signal.text());
            Problem::new(match found.len() {
                0 => format!("{signal} never {what} {place}"),
                1 => format!("{signal} {what} only once {place}"),
                n => format!("{signal} {what} only {n} times {place}"),
            })
        })
    }
}

fn sorted(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut names: Vec<String> = names.collect();
    names.sort();
    names.dedup();
    names
}

/// The smallest and the largest place of several ranges.
fn extent(ranges: impl IntoIterator<Item = (f64, f64)>) -> (f64, f64) {
    ranges.into_iter().fold((f64::INFINITY, f64::NEG_INFINITY), |all, r| (all.0.min(r.0), all.1.max(r.1)))
}

/// Whether nothing in an expression is written as a signal is: `v(a)`, `@m1[id]`.
fn names_no_signal(expr: &Expr) -> bool {
    signals(expr).iter().all(|name| !name.contains(['(', '@']))
}

/// The level of an event if it is one number.
fn level_number(level: &Expr, work: &Work<'_>) -> Option<f64> {
    work.value(level).ok()
}

/// Cuts a distance where a phase in it jumps from one end of its range to the other: that is no
/// passage through the values between. The line before the jump is carried on to the next row, and
/// the one after it begins at the row before, so that a level near the end of the range is found
/// on the side that it is written for.
fn without_turns(distance: Vec<(f64, f64)>, turn: Option<f64>) -> Vec<Vec<(f64, f64)>> {
    let mut pieces: Vec<Vec<(f64, f64)>> = vec![Vec::with_capacity(distance.len())];
    for (s, d) in distance {
        let piece = pieces.last_mut().expect("one at least");
        if let (Some(&(s0, d0)), Some(turn)) = (piece.last(), turn) {
            if (d - d0).abs() > turn / 2.0 {
                let step = short_way(d - d0, Some(turn));
                piece.push((s, d0 + step));
                pieces.push(vec![(s0, d - step), (s, d)]);
                continue;
            }
        }
        piece.push((s, d));
    }
    pieces
}

/// Every place at which a distance becomes zero, and whether it does so rising. Reaching zero
/// from a side counts where it is reached, and so does leaving it again to the side it came
/// from. A curve that begins at zero has no side yet: leaving it is no crossing.
fn crossings(distance: &[(f64, f64)]) -> Vec<(f64, Direction)> {
    let toward = |above: bool| if above { Direction::Rise } else { Direction::Fall };
    let mut found = Vec::new();
    // The side it was on before it became zero.
    let mut came_from = None;
    for w in distance.windows(2) {
        let ((s0, d0), (s1, d1)) = (w[0], w[1]);
        if d0 != 0.0 {
            came_from = Some(d0 > 0.0);
        }
        if d0 * d1.signum() < 0.0 && d1 != 0.0 {
            let part = d0 / (d0 - d1);
            found.push(((s0 + (s1 - s0) * part).clamp(s0, s1), toward(d1 > 0.0)));
        } else if d0 != 0.0 && d1 == 0.0 {
            found.push((s1, toward(d0 < 0.0)));
        } else if d0 == 0.0 && d1 != 0.0 && came_from == Some(d1 > 0.0) {
            found.push((s0, toward(d1 > 0.0)));
        }
    }
    found
}

impl Direction {
    fn word(self) -> &'static str {
        match self {
            Direction::Rise => "RISE",
            Direction::Fall => "FALL",
            Direction::Cross => "CROSS",
        }
    }
}

/// The line a terminal shows: `trise = 2.197225e-04  trig 1.053605e-05  targ 2.302585e-04`.
pub fn line(m: &Measured) -> String {
    match m.value {
        None => format!("{} failed: {}", m.name, m.why.as_deref().unwrap_or("no reason is known")),
        Some(value) => format!("{} = {}{}", m.name, figure(value), places(m, "  ")),
    }
}

/// Where a result was found, each part after `space`: a place, or else the window.
pub fn places(m: &Measured, space: &str) -> String {
    match *m {
        Measured { at: Some(at), .. } => format!("{space}at {}", figure(at)),
        Measured { trig: Some(a), targ: Some(b), .. } => format!("{space}trig {}{space}targ {}", figure(a), figure(b)),
        Measured { from: Some(a), to: Some(b), .. } => format!("{space}from {} to {}", figure(a), figure(b)),
        _ => String::new(),
    }
}
