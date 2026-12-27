/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Cards that want something made of the results: `.meas`, `.print`, `.four`. Nothing is
//! measured here. The reader keeps the cards for whoever runs the circuit, records the signals
//! they look at, and works out the parameters they name.

use crate::analysis::{is_analysis, items, wanted, Wanted};
use crate::card::Card;
use crate::elaborate::Elaborator;
use crate::expr::Res;
use sumac_circuit::CardFunction;
use sumac_post::{calls, lacks_analysis, names, parse, parse_fourier, parse_list, parse_measure, signals, Expr};

/// What a plot has by itself, in the brackets of `v()` or `i()`.
const OWN: &[&str] =
    &["onoise", "inoise", "onoise_spectrum", "inoise_spectrum", "onoise_total", "inoise_total", "v-sweep", "i-sweep"];

/// What a plot calls its own vectors before a bracket.
const BRACKETED: &[&str] = &["output_impedance_at_v", "pole", "zero"];

/// What a card looks at.
#[derive(Default)]
struct Needs {
    /// As `.save` would name them. A bare name may be a node, a parameter or a result.
    signals: Vec<String>,
    /// The bare names in numbers and expressions.
    names: Vec<String>,
    /// The functions it calls.
    calls: Vec<String>,
}

impl Needs {
    fn of(items: &[Expr]) -> Needs {
        Needs {
            signals: items.iter().flat_map(signals).collect(),
            names: items.iter().flat_map(names).collect(),
            calls: items.iter().flat_map(calls).collect(),
        }
    }
}

impl<'d> Elaborator<'d> {
    /// Does with a card what is to be done before the run. No card is refused for what it says:
    /// the circuit is the same without it. Whoever works it out has to tell what is wrong.
    pub fn after(&mut self, keyword: &str, rest: &'d str) -> Res<'d, ()> {
        // The breaks between continued lines become blanks.
        let text = rest.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut needs = match keyword {
            ".meas" | ".measure" => {
                let needs = |m: sumac_post::Measure| Needs { signals: m.signals(), names: m.uses(), calls: m.calls() };
                // It needs the same whatever the analysis.
                let whole = if lacks_analysis(&text) { format!("tran {text}") } else { text.clone() };
                parse_measure(&whole).map_or(Needs::default(), needs)
            }
            ".print" => {
                match parse_list(after_analysis(&text)) {
                    Ok(list) if !list.is_empty() => Needs::of(&list),
                    // What can be understood is recorded, as from `.save`.
                    _ => {
                        self.save(keyword, rest)?;
                        Needs::default()
                    }
                }
            }
            ".four" | ".fourier" => parse_fourier(&text).map_or(Needs::default(), |(frequency, items)| {
                let mut needs = Needs::of(&items);
                needs.names.extend(names(&frequency));
                needs.calls.extend(calls(&frequency));
                needs
            }),
            ".plot" => {
                self.scope.warn(rest, "'.plot' draws nothing here: its signals are in the results, and '--raw FILE' writes them");
                for item in items(after_analysis(rest))? {
                    // `(0,5)` after a signal says how far its axis goes.
                    if !item.starts_with('(') {
                        self.save_item(item)?;
                    }
                }
                return Ok(());
            }
            ".csparam" => {
                for pair in Card::new(rest)?.pairs {
                    let value = self.number(pair.value)?;
                    self.circuit.csparams.push((pair.name.to_string(), value));
                }
                return Ok(());
            }
            _ => return Ok(()),
        };
        self.functions(&mut needs);
        let mut missing = Vec::new();
        for name in &needs.signals {
            if let Err(why) = self.look_at(name, rest)? {
                if keyword == ".print" {
                    self.scope.warn(rest, format!("cannot record '{name}': {why}"));
                }
                missing.push((name.clone(), why));
            }
        }
        for name in &needs.names {
            self.parameter(name, rest);
        }
        let (file, line) = self.scope.index.locate(rest).map_or((String::new(), 0), |(path, line)| (path.display().to_string(), line));
        self.circuit.after.push(sumac_circuit::Card { word: keyword.to_string(), text, file, line, missing });
        Ok(())
    }

    /// `.save par('v(a)-v(b)')`: what is recorded are signals, and what is made of them is worked
    /// out after the run. `false` if the item is no such expression.
    pub(crate) fn save_expression(&mut self, item: &'d str) -> Res<'d, bool> {
        let needs = Needs::of(&parse_list(item).unwrap_or_default());
        let number = |name: &str| matches!(name, "time" | "hertz" | "temper") || self.scope.top().ctx.slot(name).is_some();
        let why_not = |name: &String| wanted(&self.circuit, name, &mut |_| {}).err();
        let (names, others): (Vec<String>, Vec<String>) = needs.signals.into_iter().partition(|name| why_not(name).is_none());
        if let Some(name) = others.iter().find(|name| !number(name)) {
            let Some(why) = why_not(name).filter(|_| item.contains('\'')) else { return Ok(false) };
            self.scope.warn(item, format!("cannot record '{item}': {why}"));
            return Ok(true);
        }
        if names.is_empty() {
            return Ok(false);
        }
        let list = names.join(", ");
        self.scope.warn(
            item,
            format!("'.save' records signals and no expressions: for '{item}' it records {list}, and '.print' or '.meas' works it out"),
        );
        for name in &names {
            // It has just been found.
            let _ = self.look_at(name, item)?;
        }
        Ok(true)
    }

    /// Keeps the functions of the deck that a card calls, and adds what their bodies need.
    fn functions(&mut self, needs: &mut Needs) {
        while let Some(name) = needs.calls.pop() {
            let Some(function) = self.scope.top().ctx.find_function(&name) else { continue };
            if self.circuit.functions.iter().any(|f| f.name == name) {
                continue;
            }
            let arguments: Vec<String> = function.args.iter().map(|a| self.scope.index.text(*a).to_string()).collect();
            // Within quotes or braces, so that its signs mean what they mean in the deck.
            let body = self.scope.index.text(function.body).split_whitespace().collect::<Vec<_>>().join(" ");
            let body = if body.starts_with(['{', '\'', '"']) { body } else { format!("{{{body}}}") };
            if let Ok(body) = parse(&body) {
                // What stands for an argument is the caller's.
                let its = |name: &String| {
                    let inner = name.split_once('(').map_or(name.as_str(), |(_, inner)| inner.trim_end_matches(')'));
                    !arguments.iter().any(|a| a == inner)
                };
                needs.signals.extend(signals(&body).into_iter().filter(its));
                needs.names.extend(names(&body).into_iter().filter(its));
                needs.calls.extend(calls(&body));
            }
            self.circuit.functions.push(CardFunction { name, arguments, body });
        }
    }

    /// Records a signal. A bare name that is no node is not missing: it may be a parameter, a
    /// result, or something that a plot has by itself, such as `time`.
    fn look_at(&mut self, name: &str, at: &'d str) -> Res<'d, Result<(), String>> {
        let mut found = Vec::new();
        let mut result = wanted(&self.circuit, name, &mut |w| found.push(w));
        let own = name.strip_suffix(')').and_then(|n| n.split_once('(')).is_some_and(|(name, inner)| OWN.contains(&inner) || BRACKETED.contains(&name))
            || ["#input_impedance", "#output_impedance"].iter().any(|end| name.ends_with(end));
        if own || !name.contains(['(', '@', '#']) {
            result = Ok(());
        }
        for wanted in found {
            match wanted {
                Wanted::Save(save) => self.circuit.saves.push(save),
                Wanted::Current(device) => self.save_current(device, name, at)?,
            }
        }
        Ok(result)
    }

    /// Works out a parameter that a card names, if there is one.
    fn parameter(&mut self, name: &str, at: &'d str) {
        let Some(slot) = self.scope.top().ctx.slot(name) else { return };
        if self.circuit.params.iter().any(|p| p.0 == name) {
            return;
        }
        match self.scope.param(0, slot) {
            Ok(value) => self.circuit.params.push((name.to_string(), value)),
            Err(f) => self.scope.warn(at, format!("the parameter '{name}' has no value here: {}", f.message)),
        }
    }
}

/// The text without the analysis it begins with.
fn after_analysis(text: &str) -> &str {
    let text = text.trim_start();
    let (word, rest) = text.split_at(text.find(char::is_whitespace).unwrap_or(text.len()));
    if is_analysis(word) { rest } else { text }
}
