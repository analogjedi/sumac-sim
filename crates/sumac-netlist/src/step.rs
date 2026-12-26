/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What a deck is to be run over: `.step` cards, and `.temp` with several values.
//!
//! Each step is a run of its own, whose [`Variant`] says what the swept things are worth. So the
//! loops are worked out here before the first run, from the values that the deck itself has. The
//! circuit of a step is then read like that of any other run: one that leaves nothing to sweep.

use crate::alter::{Change, Changes, Target};
use crate::analysis::{items, scale, Reader};
use crate::card::Card;
use crate::deck::Index;
use crate::elaborate::Elaborator;
use crate::expr::{fault, Fault, Res};
use crate::models;
use crate::number::{self, show, Place};
use crate::{Dialect, Error, Variant};
use sumac_circuit::SweepScale;
use sumac_num::real;
use std::fmt;

/// More runs than anyone means to ask for. A decimal point in the wrong place is likelier.
const MOST: usize = 100_000;

/// What a loop changes from run to run. As text `rx`, `temp`, `r1` or `rm(tc1)`.
#[derive(Clone, Debug, PartialEq)]
pub enum Over {
    /// A parameter of the top level.
    Param(String),
    /// The temperature of the circuit.
    Temp,
    /// The value or a parameter of a device, or a parameter of a model.
    Value(Target),
}

impl fmt::Display for Over {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Over::Param(name) => write!(f, "{name}"),
            Over::Temp => write!(f, "temp"),
            Over::Value(target) => write!(f, "{target}"),
        }
    }
}

/// One loop of a sweep.
#[derive(Clone, Debug, PartialEq)]
pub struct Loop {
    pub over: Over,
    pub values: Vec<f64>,
}

/// All the runs a deck asks for: one for each combination of the values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Steps {
    /// The innermost first: its value changes with every run.
    pub loops: Vec<Loop>,
    /// What the user should know about the loops, such as one that is left out.
    pub warnings: Vec<String>,
    /// `.option threads` of the deck, 0 without one.
    pub threads: usize,
}

impl Steps {
    /// How many runs there are: 1 if nothing is swept.
    pub fn count(&self) -> usize {
        self.loops.iter().map(|l| l.values.len()).product()
    }

    /// What is swept and what it is worth in run `index`, counted from 0. Innermost loop first.
    pub fn at(&self, index: usize) -> Vec<(&Over, f64)> {
        let mut rest = index;
        let one = |l: &'_ Loop| {
            let value = l.values[rest % l.values.len()];
            rest /= l.values.len();
            value
        };
        let values: Vec<f64> = self.loops.iter().map(one).collect();
        self.loops.iter().map(|l| &l.over).zip(values).collect()
    }
}

impl Variant {
    /// Whether this says what the thing that a loop changes is worth.
    fn gives(&self, over: &Over) -> bool {
        match over {
            Over::Temp => self.temp.is_some(),
            Over::Param(name) => self.params.iter().any(|p| p.0.eq_ignore_ascii_case(name)),
            Over::Value(target) => self.changes.iter().any(|c| same(&c.target, target)),
        }
    }

    fn give(&mut self, over: &Over, value: f64) {
        match over {
            Over::Temp => self.temp = Some(value),
            Over::Param(name) => self.params.push((name.clone(), value)),
            Over::Value(target) => self.changes.push(Change { target: target.clone(), value }),
        }
    }
}

/// The type word before a model counts for nothing here.
fn same(a: &Target, b: &Target) -> bool {
    a.to_string() == b.to_string()
}

/// A card that sweeps.
pub(crate) struct Swept<'d> {
    /// Where it stands.
    at: &'d str,
    over: Over,
    values: Values<'d>,
}

enum Values<'d> {
    List(Vec<&'d str>),
    /// Start, stop and step.
    Even([&'d str; 3]),
    /// Start, stop, and the points in each decade or octave.
    Spread(SweepScale, [&'d str; 3]),
}

impl<'d> Swept<'d> {
    /// Where the card stands, if this is what it sweeps.
    pub fn sweeps(&self, target: &Target) -> Option<&'d str> {
        matches!(&self.over, Over::Value(t) if same(t, target)).then_some(self.at)
    }

    /// Whether the values are numbers as they stand, and follow from nothing.
    fn plain(&self) -> bool {
        let words = match &self.values {
            Values::List(words) => &words[..],
            Values::Even(words) | Values::Spread(_, words) => words,
        };
        words.iter().all(|w| number::signed(w, Place::Value).is_some())
    }
}

/// Everything that the deck is to be run over and that `variant` gives no value for.
pub(crate) fn steps(index: &Index, dialect: &Dialect, variant: &Variant) -> Result<Steps, Error> {
    if !index.may_sweep {
        return Ok(Steps::default());
    }
    let mut e = Elaborator::new(index, dialect, Changes::default());
    let found = e.settle(variant).and_then(|()| {
        // The runs say again what was noticed until here.
        let before = e.scope.warnings.take();
        let loops = e.loops(variant)?;
        let found = std::mem::replace(&mut *e.scope.warnings.borrow_mut(), before);
        Ok((loops, found))
    });
    let (loops, warnings) = found.map_err(|f| {
        let mut error = index.error(*f);
        error.warnings.extend(e.scope.warnings.borrow().list());
        error
    })?;
    for (k, (card, found)) in loops.iter().enumerate().filter(|(_, l)| !l.0.plain()) {
        // Values that follow from what another card sweeps would not be the same in every step.
        for last in [false, true] {
            let mut corner = variant.clone();
            for (_, other) in loops.iter().enumerate().filter(|(j, _)| *j != k).map(|(_, l)| l) {
                corner.give(&other.over, other.values[if last { other.values.len() - 1 } else { 0 }]);
            }
            let mut e = Elaborator::new(index, dialect, Changes::default());
            // Where that cannot be worked out, the step itself fails and says why.
            let Ok(there) = e.settle(&corner).and_then(|()| e.loops(&corner)) else { continue };
            if there.iter().map(|l| &l.1).ne([found]) {
                let message = format!("the values for '{}' depend on what another card sweeps: write them as numbers", found.over);
                return Err(index.error(*Fault::new(card.at, message)));
            }
        }
    }
    let warnings = warnings.list().collect();
    Ok(Steps { loops: loops.into_iter().map(|l| l.1).collect(), warnings, threads: e.circuit.options.threads })
}

impl<'d> Elaborator<'d> {
    /// The loops that `variant` leaves to be run, innermost first, and the card of each.
    fn loops(&self, variant: &Variant) -> Res<'d, Vec<(Swept<'d>, Loop)>> {
        let mut loops: Vec<(Swept, Loop)> = Vec::new();
        for card in self.swept()? {
            if variant.gives(&card.over) {
                self.scope.warn(card.at, format!("this card is left out: '{}' has a value from outside", card.over));
                continue;
            }
            let values = self.values(&card)?;
            let before: usize = loops.iter().map(|l| l.1.values.len()).product();
            if values.len().saturating_mul(before) > MOST {
                return fault(card.at, format!("this makes more than {MOST} runs: {before} times {}", values.len()));
            }
            let swept = Loop { over: card.over.clone(), values };
            loops.push((card, swept));
        }
        let single = self.last_temperatures()?.filter(|t| t.1.len() == 1);
        if let Some((at, _)) = single.filter(|_| loops.iter().any(|l| l.1.over == Over::Temp)) {
            self.scope.warn(at, "this card has no effect: '.step temp' sweeps the temperature");
        }
        Ok(loops)
    }

    /// The cards that sweep, innermost loop first. Nothing is swept twice.
    pub fn swept(&self) -> Res<'d, Vec<Swept<'d>>> {
        if !self.scope.index.may_sweep {
            return Ok(Vec::new());
        }
        let cards = self.top_cards();
        let mut list = cards.iter().filter(|c| c.0 == ".step").map(|c| self.step(c.1)).collect::<Res<'d, Vec<_>>>()?;
        if let Some((at, words)) = self.last_temperatures()?.filter(|t| t.1.len() > 1) {
            list.push(Swept { at, over: Over::Temp, values: Values::List(words) });
        }
        for (k, card) in list.iter().enumerate() {
            let Some(first) = list[..k].iter().find(|c| c.over.to_string() == card.over.to_string()) else { continue };
            let message = if first.over == card.over || matches!((&first.over, &card.over), (Over::Value(_), Over::Value(_))) {
                format!("'{}' is swept twice, also at {}", card.over, self.scope.index.place(first.at))
            } else {
                format!("a parameter and something else are both called '{}' and both swept: rename the parameter", card.over)
            };
            return fault(card.at, message);
        }
        Ok(list)
    }

    /// The last `.temp` card, which is the one that counts.
    pub fn last_temperatures(&self) -> Res<'d, Option<(&'d str, Vec<&'d str>)>> {
        let cards = self.option_cards()?;
        let last = cards.iter().rfind(|c| c.1 == ".temp");
        last.map(|c| Ok((c.2, Card::new(c.2)?.words))).transpose()
    }

    /// One `.step` card, from what stands behind the word.
    fn step(&self, rest: &'d str) -> Res<'d, Swept<'d>> {
        let at = if rest.trim().is_empty() { rest } else { rest.trim_start() };
        let form = || {
            fault(at, "the form is '.step [dec|oct] WHAT start stop step' or '.step WHAT list x1 x2 ...', where WHAT is 'param x', \
                 'temp', a source, a resistor, 'm1[w]' or 'npn model(param)', and dec and oct take the number of points instead of a step")
        };
        let words = items(rest)?;
        if let Some(word) = words.iter().find(|w| w.starts_with("data=") || **w == "data") {
            return fault(word, "'data=' on '.step' is not supported: write the values behind 'list'");
        }
        let (spacing, words) = match words.split_first() {
            Some((first, others)) if scale(first).is_some() => (scale(first), others),
            _ => (None, &words[..]),
        };
        let (over, used) = match *words {
            ["param", name, ..] => {
                // Only this card makes it a parameter.
                if name == "temp" && self.scope.top().ctx.param_name(name, self.scope.index).is_some_and(|n| n.as_ptr() == name.as_ptr()) {
                    return fault(name, "there is no parameter 'temp': for the temperature write '.step temp ...'");
                }
                (Over::Param(name.to_string()), 2)
            }
            ["temp", ..] => (Over::Temp, 1),
            // `npn 2n2222(vaf)`, and the same with a blank before the bracket.
            [kind, _, bracket, ..] if models::kind_of(kind).is_some() && bracket.starts_with('(') => (self.value_of(rest, words, 3)?, 3),
            [kind, model, ..] if models::kind_of(kind).is_some() && model.contains('(') => (self.value_of(rest, words, 2)?, 2),
            [_, bracket, ..] if bracket.starts_with('(') => (self.value_of(rest, words, 2)?, 2),
            [_, ..] => (self.value_of(rest, words, 1)?, 1),
            [] => return form(),
        };
        let values = match (spacing, &words[used..]) {
            (None, ["list", values @ ..]) if !values.is_empty() => Values::List(values.to_vec()),
            (_, ["list", ..]) => return form(),
            (None | Some(SweepScale::Linear), &[start, stop, step]) => Values::Even([start, stop, step]),
            (Some(spacing), &[start, stop, points]) => Values::Spread(spacing, [start, stop, points]),
            _ => return form(),
        };
        Ok(Swept { at, over, values })
    }

    /// The device or model that the first words of a card name.
    fn value_of(&self, card: &'d str, words: &[&'d str], count: usize) -> Res<'d, Over> {
        let (first, last) = (words[0], words[count - 1]);
        let start = first.as_ptr() as usize - card.as_ptr() as usize;
        let text = &card[start..last.as_ptr() as usize - card.as_ptr() as usize + last.len()];
        // Without `param` it is a device. Where there is none of this name, the word was forgotten.
        let ctx = &self.scope.top().ctx;
        let is_device = || {
            let mut lines = ctx.blocks.iter().flat_map(|b| &b.elements).map(|e| self.scope.index.text(*e));
            lines.any(|line| line.split_whitespace().next() == Some(text))
        };
        if ctx.slot(text).is_some() && !is_device() {
            return fault(first, format!("there is no element '{text}': for the parameter write '.step param {text} ...'"));
        }
        text.parse().map(Over::Value).map_err(|why: String| {
            let word = !text.contains(['.', ':', '(', '[', '@']);
            Fault::new(first, if word && !is_device() { format!("there is no element '{text}'") } else { why })
        })
    }

    fn values(&self, card: &Swept<'d>) -> Res<'d, Vec<f64>> {
        let number = |word: &'d str| self.number(word);
        // Whether the last value is the one at which the card says to stop.
        let mut met = true;
        let values = match &card.values {
            Values::List(words) => words.iter().map(|w| number(w)).collect::<Res<'d, Vec<_>>>()?,
            Values::Even([start, stop, step]) => {
                let (from, to, by) = (number(start)?, number(stop)?, number(step)?);
                if from != to && (by == 0.0 || (to > from) != (by > 0.0)) {
                    return fault(step, format!("steps of {} do not lead from {} to {}", show(by), show(from), show(to)));
                }
                // The end belongs to it if the steps meet it but for rounding.
                let steps = if from == to { 0.0 } else { (to - from) / by };
                let count = (steps + 1e-9).floor();
                if count >= MOST as f64 {
                    return fault(step, format!("more than {MOST} values from {} to {}", show(from), show(to)));
                }
                met = steps - count <= 1e-9;
                (0..=count as usize).map(|k| by_hand(from + k as f64 * by, from.abs().max(to.abs()))).collect()
            }
            Values::Spread(spacing, words) => {
                let reader = Reader { circuit: &self.circuit, keyword: ".step", number: &number };
                let mut values = reader.spread(*spacing, *words, MOST)?;
                // Only after a whole decade is it a number that one would write.
                if *spacing == SweepScale::Decade {
                    let points = number(words[2])? as usize;
                    values.iter_mut().step_by(points).for_each(|v| *v = by_hand(*v, *v));
                }
                let stop = number(words[1])?;
                met = values.last().is_none_or(|last| (last / stop - 1.0).abs() < 1e-9);
                values
            }
        };
        if let (false, Some(last), Values::Even([_, stop, _]) | Values::Spread(_, [_, stop, _])) = (met, values.last(), &card.values) {
            // LTspice seems to run the stop value as well, and its manual does not say.
            let stop = show(number(stop)?);
            self.scope.warn(card.at, format!("the last value is {}: the steps do not meet {stop}, which is not run", show(*last)));
        }
        match values.iter().find(|v| card.over == Over::Temp && **v <= -273.15) {
            Some(v) => fault(card.at, format!("{} is below absolute zero", show(*v))),
            None => Ok(values),
        }
    }

    /// This is one run: refuses a deck that leaves something to sweep.
    pub fn check_swept(&self, cards: &[Swept<'d>], variant: &Variant) -> Res<'d, ()> {
        match cards.iter().find(|c| !variant.gives(&c.over)) {
            Some(c) => {
                let message = format!("this card asks for one run for each value of '{}': simulate() does them, run() does a single one", c.over);
                fault(c.at, message)
            }
            None => Ok(()),
        }
    }

    /// Tells of a parameter that is swept and that nothing has asked for.
    pub fn check_used(&self, cards: &[Swept<'d>]) {
        let ctx = self.scope.top().ctx.clone();
        // What a condition asks for was asked before this instance was made.
        for c in ctx.blocks.iter().flat_map(|b| &b.conditions) {
            let _ = self.decide(c, &ctx);
        }
        for card in cards {
            let Over::Param(name) = &card.over else { continue };
            if ctx.slot(name).is_some_and(|slot| self.scope.top().unused(slot)) {
                let message = format!(
                    "nothing uses the parameter '{name}', so it changes nothing; for other random numbers in every step write '.option seed={{{name}}}'"
                );
                self.scope.warn(card.at, message);
            }
        }
    }
}

/// A value of a sweep as one gets it with pencil and paper: 0.1u + 2 * 0.1u is 0.3u, and not the
/// next number after it. So the step is the run in which the value is typed, to the last bit.
/// `largest` is the largest number that went into it, and says how much rounding there can have
/// been.
fn by_hand(v: f64, largest: f64) -> f64 {
    let digits = 14.0 - real::log10(largest).floor();
    if !(0.0..=300.0).contains(&digits) {
        return v;
    }
    let short: f64 = format!("{v:.*}", digits as usize).parse().unwrap_or(v);
    if (short - v).abs() <= 2.0 * f64::EPSILON * largest { short } else { v }
}

#[cfg(test)]
mod tests {
    use super::by_hand;

    #[test]
    fn values_are_those_of_pencil_and_paper() {
        let value = |start: f64, k: f64, step: f64, stop: f64| by_hand(start + k * step, start.abs().max(stop.abs()));
        assert_eq!(value(1e-7, 2.0, 1e-7, 3e-7), 3e-7);
        assert_eq!(value(0.0, 3.0, 0.1, 1.0), 0.3);
        assert_eq!(value(-1.0, 9.0, 0.1, 1.0), -0.1);
        assert_eq!(value(-100.0, 9999.0, 0.01, 0.0), -0.01);
        assert_eq!(value(1.0, 1.0, 1e-14, 2.0), 1.0 + 1e-14);
        assert_eq!(value(0.0, 0.0, 1.0, 0.0), 0.0);
        // Nothing near it is shorter.
        let odd = std::f64::consts::PI;
        assert_eq!(value(odd, 1.0, 1.0, 5.0), odd + 1.0);
        assert_eq!(by_hand(1e300, 1e300), 1e300);
        assert_eq!(by_hand(1e-12 * 10.0, 1e-12 * 10.0), 1e-11);
    }
}
