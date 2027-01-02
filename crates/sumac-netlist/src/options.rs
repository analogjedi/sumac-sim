/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Which of several values for an option counts.
//!
//! ngspice has no single rule, and a kit often sets an option that the deck
//! sets as well. What follows was found by experiment with ngspice 47 and in its
//! source (`inp_getopts`, `eval_opt` and `cp_getvar`):
//!
//! - The order is that of the text, with included files and library sections in
//!   the place where they are asked for. Subcircuits are no different for
//!   `.option`, except that nothing counts in one that is never called.
//! - For most options the last card counts, and on one card the first value.
//! - A card with an expression counts less than one with plain numbers only,
//!   wherever it stands. Among such cards the last value counts.
//! - For `scale`, `seed` and `cshunt` the first value counts.
//! - For `wnflag` the first card counts, and on one card the last value.
//! - `.temp` counts more than `.option temp`, and the last one counts. One
//!   inside a subcircuit is read where the subcircuit is called, once for each
//!   call. The reader does not know the order of calls and cards, so such a
//!   card is refused.

use crate::card::Card;
use crate::controls::{split_keyword, NUMBERS};
use crate::deck::{Block, OptionCard};
use crate::elaborate::Elaborator;
use crate::expr::{fault, Res};
use crate::number::show;
use std::collections::{HashMap, HashSet};

/// One `name=value`, or a name alone, on a card with options.
#[derive(Clone, Copy)]
pub(crate) struct Setting<'d> {
    pub name: &'d str,
    pub value: Option<&'d str>,
    /// Place of the card among all cards with options.
    card: usize,
    /// Whether the card has an expression.
    computed: bool,
}

impl<'d> Setting<'d> {
    /// What it sets: some options have two names.
    fn option(&self) -> &'d str {
        match self.name {
            "num_threads" => "threads",
            "trap" | "trapezoidal" | "gear" if self.value.is_none() => "method",
            name => name,
        }
    }

    /// Whether the first card with this option counts, not the last.
    fn first_counts(&self) -> bool {
        matches!(self.name, "scale" | "seed" | "cshunt" | "wnflag")
    }

    /// Of several values for one option that with the largest weight counts.
    fn weight(&self) -> (bool, isize, isize) {
        let (card, place) = (self.card as isize, self.name.as_ptr() as isize);
        match self.name {
            "wnflag" => (true, -card, place),
            _ if self.first_counts() => (true, -card, -place),
            _ if self.computed => (false, card, place),
            _ => (true, card, -place),
        }
    }

    /// Why `self` counts and `other` does not.
    fn reason(&self, other: &Setting<'d>) -> &'static str {
        if self.card == other.card {
            let last = self.name == "wnflag" || (self.computed && !self.first_counts());
            if last { "the last value on a card counts" } else { "the first value on a card counts" }
        } else if self.first_counts() {
            "the first card counts"
        } else if other.computed && !self.computed {
            "a card without expressions counts more than one with them"
        } else {
            "the last card counts"
        }
    }
}

impl<'d> Elaborator<'d> {
    /// The cards that count, with their keywords, in the order of the text.
    pub(crate) fn option_cards(&self) -> Res<'d, Vec<(usize, &'d str, &'d str)>> {
        let index = self.scope.index;
        let mut cards: Vec<OptionCard> = self.scope.top().ctx.blocks.iter().flat_map(|b| &b.options).copied().collect();
        if !index.inner_options.is_empty() {
            let used = self.called_names();
            for &(card, subckt) in &index.inner_options {
                let name = index.text(index.subckts[subckt as usize].name);
                let text = index.text(card.card);
                if !used.contains(name) {
                    self.scope.warn(text, format!("this card has no effect: nothing calls the subcircuit '{name}' around it"));
                } else if split_keyword(text).0 == ".temp" {
                    // ngspice meets it once for each call, in the place of the call and
                    // only if that call is made, and takes the last `.temp` it meets.
                    // The order of the text gives another temperature for half of the
                    // ways to arrange a definition, a call and a second card.
                    let message = format!(
                        "'.temp' inside the subcircuit '{name}' is not supported: ngspice takes it for the whole circuit, \
                         at the place of each call of '{name}'. Put the card outside the subcircuit"
                    );
                    return fault(text, message);
                } else {
                    cards.push(card);
                }
            }
        }
        cards.sort_by_key(|c| c.order);
        let split = |c: &OptionCard| {
            let (keyword, rest) = split_keyword(index.text(c.card));
            (c.order, keyword, rest)
        };
        Ok(cards.iter().map(split).collect())
    }

    /// The names of all subcircuits that are called, directly or by others. Like
    /// ngspice this goes by the text alone, whatever the conditions say.
    fn called_names(&self) -> HashSet<&'d str> {
        let index = self.scope.index;
        let mut bodies: HashMap<&'d str, Vec<&'d Block>> = HashMap::new();
        for s in &index.subckts {
            bodies.entry(index.text(s.name)).or_default().push(&s.body);
        }
        let mut called = HashSet::new();
        let mut open = vec![&index.top];
        while let Some(block) = open.pop() {
            open.extend(block.conditions.iter().flat_map(|c| &c.branches).map(|b| &b.1));
            for line in block.elements.iter().map(|e| index.text(*e)).filter(|l| l.starts_with('x')) {
                let Ok(card) = Card::new(line) else { continue };
                let Some(&name) = card.words.iter().rfind(|w| **w != "params:") else { continue };
                if called.insert(name) {
                    open.extend(bodies.get(name).into_iter().flatten());
                }
            }
        }
        called
    }

    /// All values given to options, so that the one that counts comes last. The
    /// others are reported if they differ.
    pub(crate) fn settings(&self, cards: &[(usize, &'d str, &'d str)]) -> Res<'d, Vec<Setting<'d>>> {
        let mut all: Vec<Setting<'d>> = Vec::new();
        for &(card, _, rest) in cards.iter().filter(|c| c.1 != ".temp") {
            let computed = rest.contains(['{', '\'']);
            let read = Card::new(rest)?;
            for p in &read.pairs {
                if let Some(&extra) = p.more.first() {
                    let is_method_dup = p.name == "method"
                        && matches!(
                            extra.trim_matches(['\'', '"']).to_ascii_lowercase().as_str(),
                            "trap" | "trapezoidal" | "gear" | "gear2" | "trbdf2"
                        );
                    if matches!(p.name, "numeric" | "preset") || is_method_dup {
                        return fault(
                            extra,
                            format!("option '{}' takes one value, not '{},{}'", p.name, p.value, p.more.join(",")),
                        );
                    }
                }
            }
            let words = read.words.iter().map(|w| (*w, None));
            let pairs = read.pairs.iter().map(|p| (p.name, Some(p.value)));
            all.extend(words.chain(pairs).map(|(name, value)| Setting { name, value, card, computed }));
        }
        let mut kept = Vec::new();
        for s in all {
            if !self.is_void(&s)? {
                kept.push(s);
            }
        }
        let mut all = kept;
        all.sort_by_key(Setting::weight);

        let counts: HashMap<&str, Setting<'d>> = all.iter().map(|s| (s.option(), *s)).collect();
        for s in &all {
            let winner = &counts[s.option()];
            let (Some(this), Some(that)) = (self.shown(s)?, self.shown(winner)?) else { continue };
            if this != that {
                let (name, place, why) = (s.name, self.scope.index.place(winner.name), winner.reason(s));
                let message = format!("option '{name}' = {this} has no effect: it is {that} at {place}, and {why}, as in ngspice");
                self.scope.warn(s.name, message);
            }
        }
        Ok(all)
    }

    /// Whether this is a shunt that is none. ngspice passes over it as well.
    fn is_void(&self, s: &Setting<'d>) -> Res<'d, bool> {
        let least = match s.name {
            "rshunt" => 1e-30,
            "cshunt" => 0.0,
            _ => return Ok(false),
        };
        let Some(value) = s.value else { return Ok(false) };
        let v = self.number(value)?;
        if v <= least {
            self.scope.warn(value, format!("option '{}' = {} is not above zero: ignored, as in ngspice", s.name, show(v)));
        }
        Ok(v <= least)
    }

    /// The value for a message, `None` for an option that is not supported.
    fn shown(&self, s: &Setting<'d>) -> Res<'d, Option<String>> {
        Ok(match (s.option(), s.value) {
            ("method", value) => {
                let method = value.unwrap_or(s.name).trim_matches(['\'', '"']).to_ascii_lowercase();
                Some(if method == "trapezoidal" { "trap".into() } else { method })
            }
            ("numeric" | "preset", Some(value)) => Some(value.trim_matches(['\'', '"']).to_ascii_lowercase()),
            (name, Some(value)) if NUMBERS.contains(&name) => Some(show(self.number(value)?)),
            _ => None,
        })
    }

    /// The temperature that `.temp` sets, if there is such a card: the first one where it has
    /// several.
    pub(crate) fn temperature_card(&self, cards: &[(usize, &'d str, &'d str)]) -> Res<'d, Option<f64>> {
        let mut chosen: Option<(Vec<f64>, &'d str)> = None;
        let text = |list: &[f64]| list.iter().map(|t| show(*t)).collect::<Vec<_>>().join(" ");
        for &(_, _, rest) in cards.iter().filter(|c| c.1 == ".temp") {
            let words = Card::new(rest)?.words;
            let Some(first) = words.first() else { return fault(rest, "expected a temperature after '.temp'") };
            let mut list = Vec::with_capacity(words.len());
            for word in &words {
                let t = self.number(word)?;
                if t <= -273.15 {
                    return fault(word, format!("the circuit temperature cannot be {} Celsius", show(t)));
                }
                list.push(t);
            }
            let new = text(&list);
            if let Some((before, at)) = chosen.replace((list, first)).filter(|b| text(&b.0) != new) {
                let (old, place) = (text(&before), self.scope.index.place(at));
                self.scope.warn(first, format!("this '.temp' with {new} Celsius replaces the one with {old} at {place}, as in ngspice"));
            }
        }
        let Some((list, at)) = chosen else { return Ok(None) };
        let (t, before) = (list[0], self.circuit.options.temp);
        let option = self.settings(cards)?.into_iter().rfind(|s| s.name == "temp");
        if let Some(s) = option.filter(|_| list != [before]) {
            let (new, old, place) = (text(&list), show(before), self.scope.index.place(at));
            let message = format!("option 'temp' = {old} has no effect: '.temp' sets {new} at {place} and counts more, as in ngspice");
            self.scope.warn(s.name, message);
        }
        Ok(Some(t))
    }
}
