/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Independent sources.
//!
//! Values that are left out get the defaults of ngspice. Some of those depend on
//! the step and the stop time of the transient analysis.

use crate::card::Card;
use crate::elements::Builder;
use crate::expr::{fault, Res};
use crate::scope::{Formula, Scope};
use crate::suggest::did_you_mean;
use sumac_circuit::{Source, Wave};
use std::rc::Rc;

/// A source with its numbers not yet evaluated.
#[derive(Default)]
pub(crate) struct SourceForm<'d> {
    dc: Option<Rc<Formula<'d>>>,
    ac: Option<Vec<Rc<Formula<'d>>>>,
    wave: Option<WaveForm<'d>>,
}

struct WaveForm<'d> {
    name: &'d str,
    shape: Shape,
    values: Vec<Rc<Formula<'d>>>,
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
    ("external", Shape::External, 0, 0),
];
const UNSUPPORTED: &[&str] = &["trnoise", "trrandom", "pat", "lfsr", "file", "portnum", "z0", "pwr"];

/// Step and stop time of the transient analysis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Timing {
    pub step: f64,
    pub stop: f64,
}

impl<'d> SourceForm<'d> {
    /// Reads everything after the two nodes.
    pub fn read(b: &Builder<'_, 'd>, card: &mut Card<'d>) -> Res<'d, Self> {
        let mut out = SourceForm::default();
        if let Some(p) = card.pairs.iter().find(|p| UNSUPPORTED.contains(&p.name)) {
            return fault(p.name, format!("'{}' is not supported", p.name));
        }
        let keyword = |w: &str| matches!(w, "dc" | "ac" | "distof1" | "distof2") || SHAPES.iter().any(|s| s.0 == w);
        let mut words = card.words.split_off(3).into_iter().peekable();
        if words.peek().is_none() && card.pairs.iter().all(|p| p.name == "m") {
            b.scope.warn(card.text, format!("'{}' has no value: 0 is used", card.words[0]));
        }
        let mut first = true;
        while let Some(word) = words.next() {
            // A value needs no name if it comes first.
            let unnamed = std::mem::take(&mut first);
            let mut values = |most: usize| -> Res<'d, Vec<_>> {
                let mut list = Vec::new();
                let mut last = word;
                while list.len() < most {
                    // The list ends with its bracket, if there is one.
                    let Some(value) = words.next_if(|w| !keyword(w) && !card.separates(')', last, w)) else { break };
                    list.push(b.formula(value, word)?);
                    last = value;
                }
                Ok(list)
            };
            if let Some(&(_, shape, least, most)) = SHAPES.iter().find(|s| s.0 == word) {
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
                out.wave = Some(WaveForm { name: word, shape, values, delay: None, repeat: None });
                continue;
            }
            match word {
                "dc" | "ac" if out.has(word) => return fault(word, format!("'{}' has two values for '{word}'", card.words[0])),
                "dc" => match values(1)?.pop() {
                    Some(v) => out.dc = Some(v),
                    None => {
                        b.scope.warn(word, format!("'{}' has no value after 'dc': 0 is used", card.words[0]));
                        out.dc = Some(Formula::number(word, 0.0));
                    }
                },
                "ac" => out.ac = Some(values(2)?),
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
                    let phase = pair.more.first().map(|p| b.formula(p, "ac"));
                    out.ac = Some(std::iter::once(Ok(value)).chain(phase).collect::<Res<'d, _>>()?);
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

    fn has(&self, name: &str) -> bool {
        (name == "dc" && self.dc.is_some()) || (name == "ac" && self.ac.is_some())
    }

    pub fn evaluate(&self, scope: &Scope<'d>, timing: Option<Timing>, line: &'d str) -> Res<'d, Source> {
        let number = |f: &Rc<Formula<'d>>| scope.eval(f);
        let ac = self.ac.as_ref().map(|list| list.iter().map(number).collect::<Res<'d, Vec<f64>>>()).transpose()?;
        let part = |k: usize, default: f64| ac.as_ref().map_or(0.0, |v| v.get(k).copied().unwrap_or(default));
        let dc = self.dc.as_ref().map(number).transpose()?;
        let mut wave = self.wave.as_ref().map(|w| w.evaluate(scope, timing)).transpose()?;
        if let Some(Wave::External { initial }) = &mut wave {
            *initial = dc.unwrap_or(0.0);
        }
        let source = Source {
            dc,
            // `ac` alone means a magnitude of 1.
            ac_mag: part(0, 1.0),
            ac_phase: part(1, 0.0),
            wave,
        };
        match source.check() {
            Ok(()) => Ok(source),
            Err(message) => fault(self.wave.as_ref().map_or(line, |w| w.name), message),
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
                Timing { step: 1e-9, stop: 1.0 }
            })
        };
        let step = || known().step;
        let stop = || known().stop;
        let positive = |k: usize| given(k).filter(|x| *x > 0.0);
        let nonzero = |k: usize| given(k).filter(|x| *x != 0.0);

        Ok(match self.shape {
            Shape::Pulse => Wave::Pulse {
                v1: v[0],
                v2: v[1],
                delay: or(2, 0.0),
                rise: positive(3).unwrap_or_else(step),
                fall: positive(4).unwrap_or_else(step),
                // ngspice makes a pulse with exactly five values one without a
                // flat top.
                width: match given(5) {
                    Some(w) if w >= 0.0 => w,
                    None if v.len() == 5 => 0.0,
                    _ => stop(),
                },
                period: positive(6).unwrap_or_else(stop),
                cycles: positive(7).unwrap_or(0.0),
            },
            Shape::Sin => Wave::Sin {
                offset: v[0],
                amplitude: v[1],
                freq: nonzero(2).unwrap_or_else(|| 1.0 / stop()),
                delay: or(3, 0.0),
                damping: or(4, 0.0),
                phase: or(5, 0.0),
            },
            Shape::Exp => {
                let rise_delay = nonzero(2).unwrap_or_else(step);
                Wave::Exp {
                    v1: v[0],
                    v2: v[1],
                    rise_delay,
                    rise_tau: nonzero(3).unwrap_or_else(step),
                    fall_delay: nonzero(4).unwrap_or_else(|| rise_delay + step()),
                    fall_tau: nonzero(5).unwrap_or_else(step),
                }
            }
            Shape::Pwl => self.piecewise(scope, &v)?,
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
            // The DC value of the source is not known here.
            Shape::External => Wave::External { initial: 0.0 },
        })
    }

    fn piecewise(&self, scope: &Scope<'d>, v: &[f64]) -> Res<'d, Wave> {
        if !v.len().is_multiple_of(2) {
            return fault(self.name, format!("'{}' needs pairs of a time and a value, but has {} numbers", self.name, v.len()));
        }
        let points: Vec<(f64, f64)> = v.chunks(2).map(|p| (p[0], p[1])).collect();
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
