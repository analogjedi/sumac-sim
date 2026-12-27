/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Independent sources.
//!
//! Values that are left out get the defaults of ngspice. Some of those depend on
//! the step and the stop time of the transient analysis.

use crate::card::Card;
use crate::deck::NoTable;
use crate::elements::Builder;
use crate::expr::{fault, Res};
use crate::number::{number, show};
use crate::scope::{Formula, Scope};
use crate::suggest::did_you_mean;
use crate::{flicker, random::number_key};
use sumac_circuit::{Distribution, Noise, Random, Source, Wave, JUMP};
use std::cell::Cell;
use std::rc::Rc;

/// A source with its numbers not yet evaluated.
#[derive(Default)]
pub(crate) struct SourceForm<'d> {
    dc: Option<Rc<Formula<'d>>>,
    /// Whether `ac` is there. It may have no value.
    ac: bool,
    magnitude: Option<Rc<Formula<'d>>>,
    phase: Option<Rc<Formula<'d>>>,
    wave: Option<WaveForm<'d>>,
    /// Together with the instance and the seed, what random numbers belong to.
    key: u64,
}

struct WaveForm<'d> {
    name: &'d str,
    shape: Shape,
    values: Vec<Rc<Formula<'d>>>,
    /// The points of a piecewise linear waveform, if they come from a file.
    table: Option<&'d [f64]>,
    /// `td=` and `r=` of a piecewise linear waveform.
    delay: Option<Rc<Formula<'d>>>,
    repeat: Option<Rc<Formula<'d>>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Pulse,
    Sin,
    Exp,
    Pwl,
    Sffm,
    Am,
    Noise,
    Random,
    /// The program that runs the simulation gives the values.
    External,
}

/// Name, shape, smallest and largest number of values.
const SHAPES: &[(&str, Shape, usize, usize)] = &[
    ("pulse", Shape::Pulse, 2, 8),
    ("sin", Shape::Sin, 2, 6),
    ("sine", Shape::Sin, 2, 6),
    ("exp", Shape::Exp, 2, 6),
    ("pwl", Shape::Pwl, 2, usize::MAX),
    ("sffm", Shape::Sffm, 2, 8),
    ("am", Shape::Am, 2, 8),
    // Seven is the most: this one has a message of its own.
    ("trnoise", Shape::Noise, 1, usize::MAX),
    ("trrandom", Shape::Random, 2, 5),
    ("external", Shape::External, 0, 0),
];
const UNSUPPORTED: &[&str] = &["pat", "lfsr", "file", "portnum", "z0", "pwr"];

/// Step and stop time of the transient analysis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Timing {
    /// `None` if the card gives only the stop time.
    pub step: Option<f64>,
    pub stop: f64,
    /// The latest stop time of all `.tran` cards: what is made ahead has to last until then.
    pub longest: f64,
}

impl<'d> SourceForm<'d> {
    /// Reads everything after the two nodes.
    pub fn read(b: &Builder<'_, 'd>, card: &mut Card<'d>) -> Res<'d, Self> {
        let mut out = SourceForm { key: b.key, ..SourceForm::default() };
        if let Some(table) = card.table {
            card.pairs.retain(|p| p.name != "file" || !std::ptr::eq(p.value, table));
        }
        if let Some(p) = card.pairs.iter().find(|p| UNSUPPORTED.contains(&p.name)) {
            return fault(p.name, format!("'{}' is not supported", p.name));
        }
        let keyword = |w: &str| {
            // The longer names may also belong to a parameter, which then is meant.
            let longer = matches!(w, "acmag" | "acphase") && !b.ctx.knows(w);
            longer || matches!(w, "dc" | "ac" | "distof1" | "distof2") || SHAPES.iter().any(|s| s.0 == w)
        };
        let mut words = card.words.split_off(3).into_iter().peekable();
        if words.peek().is_none() && card.pairs.iter().all(|p| p.name == "m") {
            b.scope.warn(card.text, format!("'{}' has no value: 0 is used", card.words[0]));
        }
        let mut first = true;
        let mut table = card.table;
        while let Some(word) = words.next() {
            // A value needs no name if it comes first.
            let unnamed = std::mem::take(&mut first);
            let mut values = |most: usize| -> Res<'d, Vec<_>> {
                let mut list = Vec::new();
                let mut last = word;
                let mut open = 0;
                while list.len() < most {
                    // The list ends with its bracket, if there is one. Pairs may have their own.
                    let goes_on = |w: &&str| {
                        let between = card.between(last, w);
                        open += between.matches('(').count() as i32 - between.matches(')').count() as i32;
                        !keyword(w) && (open > 0 || !between.contains(')'))
                    };
                    let Some(value) = words.next_if(goes_on) else { break };
                    list.push(b.formula(value, word)?);
                    last = value;
                }
                Ok(list)
            };
            if let Some(&(_, shape, least, most)) = SHAPES.iter().find(|s| s.0 == word) {
                if let Some(name) = table.take_if(|name| shape == Shape::Pwl && (name.as_ptr() > word.as_ptr())) {
                    if let Some(at) = words.peek().filter(|w| **w == "file").map(|w| w.as_ptr()) {
                        words.next_if(|w| w.as_ptr() == at);
                        words.next_if(|w| std::ptr::eq(*w, name));
                    }
                    if out.wave.is_some() {
                        return fault(word, format!("'{}' has two waveforms", card.words[0]));
                    }
                    let points = points(b, card.words[0], name)?;
                    out.wave = Some(WaveForm { name: word, shape, values: Vec::new(), table: Some(points), delay: None, repeat: None });
                    continue;
                }
                let values = values(usize::MAX)?;
                if out.wave.is_some() {
                    return fault(word, format!("'{}' has two waveforms", card.words[0]));
                }
                if values.len() < least || values.len() > most {
                    let range = match most {
                        usize::MAX => format!("at least {least}"),
                        0 => "no".into(),
                        _ => format!("{least} to {most}"),
                    };
                    return fault(word, format!("'{word}' takes {range} values, not {}", values.len()));
                }
                out.wave = Some(WaveForm { name: word, shape, values, table: None, delay: None, repeat: None });
                continue;
            }
            match word {
                "dc" | "ac" | "acmag" | "acphase" if out.has(word) => return fault(word, format!("'{}' has two values for '{word}'", card.words[0])),
                "dc" => match values(1)?.pop() {
                    Some(v) => out.dc = Some(v),
                    None => {
                        b.scope.warn(word, format!("'{}' has no value after 'dc': 0 is used", card.words[0]));
                        out.dc = Some(Formula::number(word, 0.0));
                    }
                },
                "ac" => {
                    let mut list = values(2)?.into_iter();
                    out.ac = true;
                    out.magnitude = list.next();
                    if let Some(phase) = list.next() {
                        if out.has("acphase") {
                            return fault(word, format!("'{}' has two values for 'acphase'", card.words[0]));
                        }
                        out.phase = Some(phase);
                    }
                }
                "acmag" | "acphase" if keyword(word) => match values(1)?.pop() {
                    Some(value) if word == "acmag" => out.magnitude = Some(value),
                    Some(value) => out.phase = Some(value),
                    None => return fault(word, format!("'{}' has no value after '{word}'", card.words[0])),
                },
                "distof1" | "distof2" => {
                    values(2)?;
                    b.scope.warn(word, format!("'{word}' only matters for distortion analysis, which is not supported: ignored"));
                }
                _ if UNSUPPORTED.contains(&word) => return fault(word, format!("'{word}' sources are not supported")),
                _ if unnamed => {
                    out.dc = Some(b.formula(word, "dc").map_err(|mut f| {
                        if f.at == word && f.message.starts_with("unknown parameter") {
                            let words = SHAPES.iter().map(|s| s.0).chain(["dc", "ac"]);
                            let hint = did_you_mean(word, words);
                            f.message = format!("'{word}' is neither a value nor a kind of source{hint}");
                        }
                        f
                    })?);
                }
                _ => return fault(word, format!("unexpected '{word}' in the description of '{}'", card.words[0])),
            }
        }

        for pair in std::mem::take(&mut card.pairs) {
            let extra = |at: usize| match pair.more.get(at) {
                Some(word) => fault(word, format!("unexpected '{word}' after '{}='", pair.name)),
                None => Ok(()),
            };
            if out.has(pair.name) {
                return fault(pair.name, format!("'{}' has two values for '{}'", card.words[0], pair.name));
            }
            let value = b.formula(pair.value, pair.name)?;
            match (pair.name, &mut out.wave) {
                ("dc", _) => {
                    extra(0)?;
                    out.dc = Some(value);
                }
                ("ac", _) => {
                    extra(1)?;
                    out.magnitude = Some(value);
                    if let Some(phase) = pair.more.first() {
                        if out.has("acphase") {
                            return fault(phase, format!("'{}' has two values for 'acphase'", card.words[0]));
                        }
                        out.phase = Some(b.formula(phase, "ac")?);
                    }
                }
                ("acmag", _) => {
                    extra(0)?;
                    out.magnitude = Some(value);
                }
                ("acphase", _) => {
                    extra(0)?;
                    out.phase = Some(value);
                }
                ("td", Some(w)) if w.shape == Shape::Pwl => {
                    extra(0)?;
                    w.delay = Some(value);
                }
                ("r", Some(w)) if w.shape == Shape::Pwl => {
                    extra(0)?;
                    w.repeat = Some(value);
                }
                ("td" | "r", _) => return fault(pair.name, format!("'{}' only belongs to 'pwl'", pair.name)),
                (name, _) => {
                    let hint = did_you_mean(name, ["dc", "ac", "m"].into_iter());
                    return fault(name, format!("a source has no parameter '{name}'{hint}"));
                }
            }
        }
        Ok(out)
    }

    /// Another DC value. The waveform and what `.ac` uses stay.
    pub fn set_value(&mut self, value: Rc<Formula<'d>>) {
        self.dc = Some(value);
    }

    /// Another magnitude for `.ac`. The phase stays.
    pub fn set_magnitude(&mut self, magnitude: Rc<Formula<'d>>) {
        self.magnitude = Some(magnitude);
    }

    /// Another phase for `.ac`. The magnitude stays.
    pub fn set_phase(&mut self, phase: Rc<Formula<'d>>) {
        self.phase = Some(phase);
    }

    fn has(&self, name: &str) -> bool {
        match name {
            "dc" => self.dc.is_some(),
            "ac" => self.ac || self.magnitude.is_some(),
            "acmag" => self.magnitude.is_some(),
            "acphase" => self.phase.is_some(),
            _ => false,
        }
    }

    pub fn evaluate(&self, scope: &Scope<'d>, timing: Option<Timing>, line: &'d str) -> Res<'d, Source> {
        let number = |f: &Rc<Formula<'d>>| scope.eval(f);
        let magnitude = self.magnitude.as_ref().map(number).transpose()?;
        let phase = self.phase.as_ref().map(number).transpose()?;
        let mut dc = self.dc.as_ref().map(number).transpose()?;
        let mut wave = self.wave.as_ref().map(|w| w.evaluate(scope, timing)).transpose()?;
        let key = number_key(number_key(scope.seed, scope.frame().key), self.key);
        match &mut wave {
            Some(Wave::External { initial }) => *initial = dc.unwrap_or(0.0),
            Some(Wave::Noise(n)) => (n.offset, n.key) = (*dc.get_or_insert(0.0), key),
            Some(Wave::Random(r)) => (r.offset, r.key) = (*dc.get_or_insert(0.0), key),
            _ => {}
        }
        let mut source = Source {
            dc,
            // `ac` alone means a magnitude of 1, and so does a phase alone, as in ngspice.
            ac_mag: magnitude.unwrap_or(if self.ac || phase.is_some() { 1.0 } else { 0.0 }),
            ac_phase: phase.unwrap_or(0.0),
            wave,
        };
        // Only now is it known that the numbers of the noise make sense.
        let ready = source.check().and_then(|()| match &mut source.wave {
            Some(Wave::Noise(n)) => {
                n.prepare(timing.map_or(0.0, |t| t.longest))?;
                n.flicker = flicker::samples(n.flicker_key(), n.exponent, n.flicker_rms, n.samples()).into();
                Ok(())
            }
            _ => Ok(()),
        });
        match ready {
            Ok(()) => Ok(source),
            Err(message) => fault(self.wave.as_ref().map_or(line, |w| w.name), message),
        }
    }
}

/// The points of source `v1` in the file called `name`, a time and a value in turn.
fn points<'d>(b: &Builder<'_, 'd>, v1: &str, name: &'d str) -> Res<'d, &'d [f64]> {
    let file = name.trim_matches(['\'', '"']);
    let index = b.scope.index;
    let points = match index.table(name) {
        Some(Ok(points)) => points,
        Some(Err(NoTable::Unread(why))) => return fault(name, format!("'{v1}': {why}")),
        Some(Err(NoTable::Word(word))) => {
            let word = index.text(*word);
            return match number(word) {
                Some(_) => fault(word, format!("'{word}': a time with a plus sign counts from the one before in LTspice and from 0 elsewhere: leave the sign out")),
                None => fault(word, format!("'{word}' is not a number")),
            };
        }
        Some(Err(NoTable::Line(line, count))) => {
            let message = format!("'{v1}': {count} numbers in one line; 'pwl' needs a time and a value in each, with a point in 1.5, not a comma");
            return fault(index.text(*line), message);
        }
        Some(Err(NoTable::NotText)) => return fault(name, format!("'{v1}': {file} is not a text file")),
        None => return fault(name, format!("'{v1}': {file} was not read")),
    };
    let numbers = &points.numbers;
    match numbers.len() {
        0 => fault(name, format!("'{v1}': {file} holds no points")),
        n if n % 2 == 1 => fault(name, format!("'{v1}': {file} holds {n} numbers; 'pwl' needs pairs of a time and a value")),
        _ => {
            if let Some(k) = (2..numbers.len()).step_by(2).find(|&k| numbers[k] < numbers[k - 2]) {
                let word = |k| index.word(points, k);
                return fault(word(k), format!("'{v1}': the time {} stands after {}, but the times of 'pwl' must not go back", word(k), word(k - 2)));
            }
            if let Some(n) = points.columns {
                let message = format!("{file} has {n} numbers in every line: they are read as {} points, each a time and a value, not as columns", n / 2);
                b.scope.warn(name, message);
            }
            Ok(numbers)
        }
    }
}

impl<'d> WaveForm<'d> {
    fn evaluate(&self, scope: &Scope<'d>, timing: Option<Timing>) -> Res<'d, Wave> {
        let v = self.values.iter().map(|f| scope.eval(f)).collect::<Res<'d, Vec<f64>>>()?;
        let given = |k: usize| v.get(k).copied();
        let or = |k: usize, default: f64| given(k).unwrap_or(default);
        // Without a transient analysis these do not matter for the results, but
        // someone may start one by other means.
        let known = || {
            timing.unwrap_or_else(|| {
                scope.warn(
                    self.name,
                    format!("this '{}' leaves out times that follow from the .tran card, and there is none: 1 ns and 1 s are used", self.name),
                );
                Timing { step: Some(1e-9), stop: 1.0, longest: 1.0 }
            })
        };
        // Set when something follows from a step that the card does not give.
        let missing = Cell::new(false);
        let nothing = || {
            missing.set(true);
            1.0
        };
        let step = || known().step.unwrap_or_else(nothing);
        let stop = || known().stop;
        let positive = |k: usize| given(k).filter(|x| *x > 0.0);
        let nonzero = |k: usize| given(k).filter(|x| *x != 0.0);
        let edge = || known().step.or_else(|| self.edge(scope, positive(5), positive(6))).unwrap_or_else(nothing);
        // A pulse that says nothing about its end lasts longer than the analysis.
        let endless = v.len() < 5 && or(2, 0.0) >= 0.0;

        let wave = match self.shape {
            Shape::Pulse => {
                let rise = positive(3).unwrap_or_else(edge);
                Wave::Pulse {
                    v1: v[0],
                    v2: v[1],
                    delay: or(2, 0.0),
                    rise,
                    fall: positive(4).unwrap_or_else(|| if endless { known().step.unwrap_or(rise) } else { edge() }),
                    // ngspice makes a pulse with exactly five values one without a
                    // flat top.
                    width: match given(5) {
                        Some(w) if w >= 0.0 => w,
                        None if v.len() == 5 => 0.0,
                        _ => stop(),
                    },
                    period: positive(6).unwrap_or_else(stop),
                    cycles: positive(7).unwrap_or(0.0),
                }
            }
            Shape::Sin => Wave::Sin {
                offset: v[0],
                amplitude: v[1],
                freq: nonzero(2).unwrap_or_else(|| 1.0 / stop()),
                delay: or(3, 0.0),
                damping: or(4, 0.0),
                phase: or(5, 0.0),
            },
            Shape::Exp => {
                // A delay may well be 0 and is taken as it is stated, unlike in ngspice. But
                // nothing falls before it has risen: there a second delay of 0 is left out.
                let rise_delay = given(2).unwrap_or_else(step);
                Wave::Exp {
                    v1: v[0],
                    v2: v[1],
                    rise_delay,
                    rise_tau: nonzero(3).unwrap_or_else(step),
                    fall_delay: given(4).filter(|d| *d != 0.0 || rise_delay <= 0.0).unwrap_or_else(|| rise_delay + step()),
                    fall_tau: nonzero(5).unwrap_or_else(step),
                }
            }
            Shape::Pwl => self.piecewise(scope, self.table.unwrap_or(&v))?,
            Shape::Sffm => Wave::Sffm {
                offset: v[0],
                amplitude: v[1],
                carrier: given(2).unwrap_or_else(|| 5.0 / stop()),
                index: or(3, 90.0),
                signal: nonzero(4).unwrap_or_else(|| 500.0 / stop()),
                delay: or(5, 0.0),
                phase_s: or(6, 0.0),
                phase_c: or(7, 0.0),
            },
            Shape::Am => Wave::Am {
                offset: v[0],
                modulation_offset: v[1],
                amplitude: or(2, 1.0),
                modulating: given(3).unwrap_or_else(|| 5.0 / stop()),
                carrier: given(4).unwrap_or_else(|| 500.0 / stop()),
                delay: or(5, 0.0),
                phase_m: or(6, 0.0),
                phase_c: or(7, 0.0),
            },
            Shape::Noise => {
                if v.len() > 7 {
                    let message = format!(
                        "'trnoise' takes up to 7 numbers (rms, step, exponent and rms of the 1/f part, height, capture time \
                         and emission time of the steps), and this one has {}",
                        v.len()
                    );
                    return fault(self.name, message);
                }
                Wave::Noise(Box::new(Noise::new([0, 1, 2, 3, 4, 5, 6].map(|k| or(k, 0.0)), 0.0, 0)))
            }
            Shape::Random => {
                let law = match v[0] {
                    1.0 => Distribution::Uniform,
                    2.0 => Distribution::Normal,
                    3.0 => Distribution::Exponential,
                    4.0 => Distribution::Poisson,
                    other => {
                        let message = format!(
                            "'trrandom' needs a type from 1 to 4 (uniform, normal, exponential, Poisson), and this one has {}",
                            show(other)
                        );
                        return fault(self.name, message);
                    }
                };
                let (step, share) = (v[1], JUMP * v[1]);
                let edge = timing.and_then(|t| t.step).map_or(share, |s| s.min(share));
                Wave::Random(Random { offset: 0.0, key: 0, law, step, delay: or(2, 0.0), a: or(3, 1.0), b: or(4, 0.0), edge })
            }
            // The DC value of the source is not known here.
            Shape::External => Wave::External { initial: 0.0 },
        };
        if missing.get() {
            let message = format!("this '{}' leaves out times that follow from the step of '.tran', which gives none: write them", self.name);
            return fault(self.name, message);
        }
        Ok(wave)
    }

    /// The rise or fall time of a pulse of this width and period that does not say it, where
    /// `.tran` has no step to take it from. Only LTspice writes that card so, and what it takes is
    /// known: 10 % of the pulse or of the pause, whichever is shorter (LTwiki, "Most frequently
    /// asked questions for beginners").
    fn edge(&self, scope: &Scope<'d>, width: Option<f64>, period: Option<f64>) -> Option<f64> {
        let width = width?;
        let shorter = period.map_or(width, |p| width.min(p - width));
        if shorter <= 0.0 {
            return None;
        }
        let edge = 0.1 * shorter;
        let message = format!(
            "the rise or fall time of this '{}' is 0 or left out, and '.tran' gives no step to take it from: \
             {} s are used, a tenth of the pulse or of the pause after it, as in LTspice",
            self.name,
            show(edge)
        );
        scope.warn(self.name, message);
        Some(edge)
    }

    /// Two values at one time are a jump. No source of a circuit has one: it goes from the first to
    /// the last of them in a thousandth of the time to the next point, or else of that from the one before.
    fn split_jumps(&self, scope: &Scope<'d>, points: &mut Vec<(f64, f64)>) {
        let mut k = 1;
        while k < points.len() {
            let at = points[k].0;
            if points[k - 1].0 != at {
                k += 1;
                continue;
            }
            let after = points[k..].iter().take_while(|p| p.0 == at).count();
            points.drain(k..k + after - 1);
            let gap = points.get(k + 1).map(|n| n.0 - at).or_else(|| Some(at - points.get(k.checked_sub(2)?)?.0));
            let edge = JUMP * gap.unwrap_or(0.0);
            if !(at + edge > at) {
                // Times that run backwards, or nothing but one time: that is refused.
                return;
            }
            points[k].0 = at + edge;
            let message = format!("'{}' has more than one value at {} s: it goes from the first to the last in {} s", self.name, show(at), show(edge));
            scope.warn(self.name, message);
            k += 1;
        }
    }

    fn piecewise(&self, scope: &Scope<'d>, v: &[f64]) -> Res<'d, Wave> {
        if !v.len().is_multiple_of(2) {
            return fault(self.name, format!("'{}' needs pairs of a time and a value, but has {} numbers", self.name, v.len()));
        }
        let mut points: Vec<(f64, f64)> = v.chunks(2).map(|p| (p[0], p[1])).collect();
        self.split_jumps(scope, &mut points);
        let delay = self.delay.as_ref().map_or(Ok(0.0), |f| scope.eval(f))?;
        let mut repeat_from = None;
        if let Some(f) = &self.repeat {
            let from = scope.eval(f)?;
            // By convention, -1 switches the repetition off.
            if from >= -0.5 {
                if !points.iter().any(|p| p.0 == from) {
                    return fault(f.text, format!("the waveform cannot repeat from {from}, which is not one of its times"));
                }
                repeat_from = Some(from);
            }
        }
        Ok(Wave::Pwl { points, delay, repeat_from })
    }
}
