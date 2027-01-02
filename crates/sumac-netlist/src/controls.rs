/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Cards that do not describe the circuit but what to do with it: options,
//! initial conditions, analyses and what to record.

use crate::analysis::{is_analysis, items, left_out, time, wanted, without_uic, Reader, Wanted};
use crate::card::Card;
use crate::elaborate::{has_branch, Elaborator, Initial};
use crate::elements::Body;
use crate::expr::{self, brief, fault, is_blank, skip_blanks, skip_group, Res};
use crate::number::show;
use crate::sources::Timing;
use crate::suggest::did_you_mean;
use crate::Variant;
use sumac_circuit::{Integration, Numeric, Preset, Save, GROUND};
use std::collections::HashSet;

/// Options with a number, as far as they mean something here.
pub(crate) const NUMBERS: &[&str] = &[
    "temp", "tnom", "reltol", "vntol", "abstol", "chgtol", "gmin", "trtol", "itl1", "itl2", "itl4", "threads", "num_threads", "seed", "stability",
    "scale", "wnflag", "maxord", "rshunt", "cshunt",
];

/// The keyword of a card and everything after it.
pub(crate) fn split_keyword(card: &str) -> (&str, &str) {
    let end = card.bytes().position(|b| is_blank(b) || b == b'(').unwrap_or(card.len());
    card.split_at(end)
}

/// Options for what the line of an old MOSFET does not give, each with the parameter it stands for.
const DEFAULT_SIZES: &[(&str, &str)] = &[("defl", "l"), ("defw", "w"), ("defad", "ad"), ("defas", "as"), ("defm", "m")];

impl<'d> Elaborator<'d> {
    /// All cards of the top level, with their keywords.
    pub fn top_cards(&self) -> Vec<(&'d str, &'d str)> {
        let index = self.scope.index;
        let blocks = self.scope.top().ctx.blocks.iter();
        blocks.flat_map(|b| &b.cards).map(|c| split_keyword(index.text(*c))).collect()
    }

    pub fn number(&self, text: &'d str) -> Res<'d, f64> {
        let formula = self.scope.formula(&self.scope.top().ctx, text, 0)?;
        self.scope.eval(&formula)
    }

    pub fn options(&mut self, variant: &Variant) -> Res<'d, ()> {
        self.circuit.options = Default::default();
        self.scale = 1.0;
        self.default_sizes.clear();
        let mut order = None;
        let cards = self.option_cards()?;
        // What counts most comes last.
        for setting in self.settings(&cards)? {
            match (setting.name, setting.value) {
                ("trap" | "trapezoidal", None) => self.circuit.options.method = Integration::Trapezoidal,
                ("gear", None) => self.circuit.options.method = Integration::Gear2,
                ("trbdf2", None) => self.circuit.options.method = Integration::TrBdf2,
                (name, None)
                    if matches!(name, "method" | "numeric" | "preset")
                        || DEFAULT_SIZES.iter().any(|(option, _)| *option == name)
                        || NUMBERS.contains(&name) =>
                {
                    return fault(name, format!("option '{name}' needs a value"));
                }
                (name, None) => self.unknown_option(name)?,
                (name, Some(value)) => self.option(name, value, &mut order)?,
            }
        }
        if let Some(t) = self.temperature_card(&cards)? {
            self.circuit.options.temp = t;
        }
        if let Some(t) = variant.temp {
            self.circuit.options.temp = t;
        }
        if let Some(seed) = variant.seed {
            self.circuit.options.seed = seed;
        }
        if let Some(gmin) = variant.gmin {
            self.circuit.options.gmin = gmin;
        }
        let t = self.circuit.options.temp;
        if !(t.is_finite() && t > -273.15) {
            return fault("", format!("the circuit temperature is {} Celsius", show(t)));
        }
        Ok(())
    }

    fn unknown_option(&self, name: &'d str) -> Res<'d, ()> {
        match name {
            // Leaving it out would give another circuit.
            "rseries" => return fault(name, "option 'rseries', a resistor in series with each inductor, is not supported"),
            "badmos3" => {
                let why = "option 'badmos3' is not supported: MOSFETs of level 3 have the newer form of the model, without a jump at saturation";
                self.scope.warn(name, why);
            }
            "oldlimit" => self.scope.warn(name, "option 'oldlimit' has no effect: it changes only the way to a solution"),
            "savecurrents" => {
                let why = "of 'savecurrents' only the currents that a '.control' block names are recorded; name others on '.save', as in '.save all @m1[id]'";
                self.scope.warn(name, why);
            }
            _ => {
                let hint = did_you_mean(name, NUMBERS.iter().copied().chain(["method", "numeric", "preset"]));
                self.scope.warn(name, format!("option '{name}' is not supported: ignored{hint}"));
            }
        }
        Ok(())
    }

    fn option(&mut self, name: &'d str, value: &'d str, order: &mut Option<f64>) -> Res<'d, ()> {
        if name == "method" {
            let raw = value.trim_matches(['\'', '"']);
            self.circuit.options.method = match raw.to_ascii_lowercase().as_str() {
                "trap" | "trapezoidal" => Integration::Trapezoidal,
                "gear" | "gear2" => Integration::Gear2,
                "trbdf2" => Integration::TrBdf2,
                other => {
                    let hint = did_you_mean(other, ["trap", "gear", "trbdf2"].into_iter());
                    return fault(value, format!("unknown integration method '{raw}'{hint}"));
                }
            };
            return Ok(());
        }
        if name == "numeric" {
            let raw = value.trim_matches(['\'', '"']);
            self.circuit.options.numeric = match raw.to_ascii_lowercase().as_str() {
                "strict" => Numeric::Strict,
                "certified" => Numeric::Certified,
                lower => {
                    let hint = did_you_mean(lower, ["strict", "certified"].into_iter());
                    return fault(value, format!("unknown numeric mode '{raw}'{hint}"));
                }
            };
            return Ok(());
        }
        if name == "preset" {
            let raw = value.trim_matches(['\'', '"']);
            self.circuit.options.preset = match raw.to_ascii_lowercase().as_str() {
                "golden" => Preset::Golden,
                "accurate" => Preset::Accurate,
                "fast" => Preset::Fast,
                lower => {
                    let hint = did_you_mean(lower, ["golden", "accurate", "fast"].into_iter());
                    return fault(value, format!("unknown preset '{raw}'{hint}"));
                }
            };
            return Ok(());
        }
        if let Some((_, parameter)) = DEFAULT_SIZES.iter().find(|(option, _)| *option == name) {
            self.default_sizes.push((parameter, self.number(value)?));
            self.scope.warn(name, format!("option '{name}' counts for MOSFETs of SPICE's levels 1 to 3 only, as in ngspice"));
            return Ok(());
        }
        if !NUMBERS.contains(&name) {
            return self.unknown_option(name);
        }
        let v = self.number(value)?;
        let check = |ok: bool, what: &str| if ok { Ok(v) } else { fault(value, format!("option '{name}' needs {what}, not {}", show(v))) };
        let positive = || check(v > 0.0, "a positive number");
        let count = || check(v >= 1.0 && v.fract() == 0.0 && v < 1e9, "a positive whole number").map(|v| v as usize);
        let whole = || check(v >= 0.0 && v.fract() == 0.0 && v < 9e15, "a whole number");
        let o = &mut self.circuit.options;
        match name {
            "temp" => o.temp = check(v > -273.15, "a temperature in Celsius")?,
            "tnom" => o.tnom = check(v > -273.15, "a temperature in Celsius")?,
            "reltol" => o.reltol = positive()?,
            "vntol" => o.vntol = positive()?,
            "abstol" => o.abstol = positive()?,
            "chgtol" => o.chgtol = positive()?,
            "gmin" => o.gmin = check(v >= 0.0, "a number that is not negative")?,
            "trtol" => o.trtol = positive()?,
            "itl1" => o.itl1 = count()?,
            "itl2" => o.itl2 = count()?,
            "itl4" => o.itl4 = count()?,
            "threads" | "num_threads" => o.threads = whole()? as usize,
            "seed" => o.seed = whole()? as u64,
            "stability" => o.stability = check(v == 0.0 || v == 1.0 || v == 2.0, "0, 1 or 2")? as usize,
            "scale" => self.scale = positive()?,
            "wnflag" => self.per_finger = v != 0.0,
            "rshunt" => o.rshunt = Some(v),
            "cshunt" => o.cshunt = Some(v),
            "maxord" => {
                *order = Some(v);
                if v != 2.0 {
                    self.scope.warn(name, format!("integration of order {} is not supported: order 2 is used", show(v)));
                }
            }
            _ => unreachable!("listed in NUMBERS"),
        }
        Ok(())
    }

    /// Step and stop time of `.tran`, on which defaults of sources depend.
    pub fn read_timing(&mut self) -> Res<'d, ()> {
        let mut longest = 0.0_f64;
        for (_, rest) in self.top_cards().iter().filter(|c| c.0 == ".tran") {
            let card = Card::new(rest)?;
            let value = |word| time(word, &|w| self.number(w));
            let timing = match *without_uic(&card.words).0 {
                [] => continue,
                [stop] => {
                    let stop = value(stop)?;
                    Timing { step: None, stop, longest: stop }
                },
                // A step of 0 is none, as in LTspice.
                [step, stop, ..] => {
                    let (step, stop) = (value(step)?, value(stop)?);
                    Timing { step: Some(step).filter(|s| *s != 0.0), stop, longest: stop }
                }
            };
            longest = longest.max(timing.stop);
            match self.timing {
                None => self.timing = Some(timing),
                Some(first) if first != timing => {
                    self.scope.warn(rest, "sources that leave out times get them from the first .tran card, for all of them");
                }
                Some(_) => {}
            }
        }
        if let Some(first) = &mut self.timing {
            first.longest = longest;
        }
        Ok(())
    }

    /// `.ic v(a)=1 v(b)=2` and `.nodeset`, in the instance being expanded.
    pub fn initial_conditions(&mut self, body: &Body<'d>, card: &'d str) -> Res<'d, ()> {
        let (keyword, rest) = split_keyword(card);
        if !matches!(keyword, ".ic" | ".nodeset") {
            return Ok(());
        }
        let malformed = |at: &'d str| fault(at, format!("expected 'v(node) = value' after '{keyword}', not '{}'", brief(at)));
        let b = rest.as_bytes();
        let mut at = 0;
        loop {
            while at < b.len() && (is_blank(b[at]) || b[at] == b',') {
                at += 1;
            }
            if at == b.len() {
                return Ok(());
            }
            let start = at;
            let open = skip_blanks(rest, at + 1);
            let name = if b[at] == b'v' && b.get(open) == Some(&b'(') {
                let Some(close) = skip_group(rest, open) else { return malformed(&rest[start..]) };
                at = close;
                rest[open + 1..close - 1].trim()
            } else {
                at += b[at..].iter().position(|&c| is_blank(c) || c == b'=').unwrap_or(b.len() - at);
                &rest[start..at]
            };
            let equals = skip_blanks(rest, at);
            if name.is_empty() || b.get(equals) != Some(&b'=') {
                return malformed(&rest[start..]);
            }
            let from = skip_blanks(rest, equals + 1);
            at = expr::extent(rest, from)?;
            if at == from {
                return fault(name, format!("expected a value for v({name})"));
            }
            if b[start] != b'v' || !rest[start..equals].contains('(') {
                if name == "all" && keyword == ".nodeset" {
                    self.scope.warn(name, "'.nodeset all=...' is not supported: ignored");
                    continue;
                }
                return malformed(&rest[start..]);
            }
            let formula = self.scope.formula(&self.scope.frame().ctx, &rest[from..at], 0)?;
            let value = self.scope.eval(&formula)?;
            let node = body.find(name).map(|n| self.resolve(n));
            let path = self.scope.frame().path.clone();
            self.initial.push(Initial { node, path, name, value, guess: keyword == ".nodeset" });
        }
    }

    /// Everything that refers to devices and nodes of the finished circuit. `saves` takes the
    /// place of the `.save` cards.
    pub fn controls(&mut self, saves: Option<&'d [String]>) -> Res<'d, ()> {
        for i in std::mem::take(&mut self.initial) {
            let Some(node) = i.node.or_else(|| self.find_node(&i.path, i.name)) else {
                return self.unknown(&i.path, i.name, true);
            };
            if node == GROUND {
                if i.value != 0.0 {
                    return fault(i.name, format!("ground cannot be set to {} V", i.value));
                }
                continue;
            }
            // The start that every integral has by itself comes without a name.
            if !i.guess && !i.name.is_empty() && self.circuit.integrals.contains(&node) {
                self.circuit.started_integrals.push(node);
            }
            let list = if i.guess { &mut self.circuit.nodesets } else { &mut self.circuit.ics };
            list.push((node, i.value));
        }
        for list in [&mut self.circuit.ics, &mut self.circuit.nodesets] {
            // The last value for a node counts.
            let mut seen = HashSet::new();
            list.reverse();
            list.retain(|(n, _)| seen.insert(*n));
            list.reverse();
        }

        let cards = self.top_cards();
        let number = |word| self.number(word);
        let read = |(keyword, rest): &(&str, &'d str)| {
            Reader { circuit: &self.circuit, keyword, number: &number }.read(rest).transpose()
        };
        self.circuit.analyses = cards.iter().filter_map(read).collect::<Res<'d, _>>()?;

        for item in saves.into_iter().flatten() {
            self.save_item(item)?;
        }
        // `.print` adds to what is recorded anyway; `.save` replaces it.
        let replaces = |k: &str| matches!(k, ".save" | ".probe");
        for (keyword, rest) in &cards {
            if replaces(keyword) && saves.is_none() {
                self.save(keyword, rest)?;
            }
            self.after(keyword, rest)?;
            if let Some(why) = left_out(keyword, rest) {
                self.scope.warn(rest, why);
            }
        }
        let replaced = saves.is_some() || cards.iter().any(|c| replaces(c.0));
        let saves = &mut self.circuit.saves;
        let mut seen = HashSet::new();
        saves.retain(|s| {
            seen.insert(match s {
                Save::AllNodes => (0, 0, String::new()),
                Save::Voltage(n) => (1, *n, String::new()),
                Save::Current(d) => (2, *d, String::new()),
                Save::Internal(d, what) => (3, *d, what.clone()),
            })
        });
        if !saves.is_empty() && !replaced {
            saves.insert(0, Save::AllNodes);
        }
        if saves.contains(&Save::AllNodes) {
            saves.retain(|s| !matches!(s, Save::Voltage(_)));
        }
        Ok(())
    }

    /// `.save v(a) i(v1) @m1[gm]`, and the like for `.print` and `.probe`.
    pub(crate) fn save(&mut self, keyword: &str, rest: &'d str) -> Res<'d, ()> {
        let mut items = items(rest)?;
        if matches!(keyword, ".print" | ".plot" | ".probe")
            && items.first().is_some_and(|w| is_analysis(w))
        {
            items.remove(0);
        }
        if items.is_empty() {
            // `.probe` alone asks for everything, which is the default.
            self.circuit.saves.push(Save::AllNodes);
        }
        for item in items {
            if (keyword, item) == (".probe", "alli") {
                self.scope.warn(item, "'alli' records the currents of voltage sources and inductors; name those of other devices, as i(r1)");
            }
            self.save_item(item)?;
        }
        Ok(())
    }

    pub(crate) fn save_item(&mut self, item: &'d str) -> Res<'d, ()> {
        let mut found = Vec::new();
        if let Err(why) = wanted(&self.circuit, item, &mut |w| found.push(w)) {
            if self.save_expression(item)? {
                return Ok(());
            }
            // Nothing in the circuit depends on what is recorded, so a name that
            // does not exist is not worth refusing the whole deck.
            self.scope.warn(item, format!("cannot record '{item}': {why}"));
        }
        for wanted in found {
            match wanted {
                Wanted::Save(save) => self.circuit.saves.push(save),
                Wanted::Current(device) => self.save_current(device, item, item)?,
            }
        }
        Ok(())
    }

    /// `at` is where the item stands in the deck.
    pub(crate) fn save_current(&mut self, device: u32, item: &str, at: &'d str) -> Res<'d, ()> {
        let source = if has_branch(self.circuit.devices[device as usize].kind) {
            device
        } else {
            let source = self.meter(device, at)?;
            let name = &self.circuit.devices[source as usize].name;
            self.scope.warn(at, format!("the current for '{item}' is that of the added source '{name}'"));
            source
        };
        self.circuit.saves.push(Save::Current(source));
        Ok(())
    }
}
