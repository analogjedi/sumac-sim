/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Cards that do not describe the circuit but what to do with it: options,
//! initial conditions, analyses and what to record.

use crate::card::Card;
use crate::elaborate::{has_branch, Elaborator, Initial};
use crate::elements::Body;
use crate::expr::{self, brief, fault, is_blank, skip_blanks, skip_group, Res};
use crate::number::show;
use crate::sources::Timing;
use crate::suggest::did_you_mean;
use crate::Variant;
use sumac_circuit::{Analysis, Integration, Kind, NodeId, Save, Sweep, SweepScale, SweepTarget, GROUND};
use std::collections::HashSet;

/// Options with a number, as far as they mean something here.
pub(crate) const NUMBERS: &[&str] = &[
    "temp", "tnom", "reltol", "vntol", "abstol", "chgtol", "gmin", "trtol", "itl1", "itl2", "itl4", "threads", "num_threads", "seed",
    "scale", "wnflag", "maxord", "rshunt", "cshunt",
];

/// The keyword of a card and everything after it.
pub(crate) fn split_keyword(card: &str) -> (&str, &str) {
    let end = card.bytes().position(|b| is_blank(b) || b == b'(').unwrap_or(card.len());
    card.split_at(end)
}

impl<'d> Elaborator<'d> {
    /// All cards of the top level, with their keywords.
    fn top_cards(&self) -> Vec<(&'d str, &'d str)> {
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
        let mut order = None;
        let cards = self.option_cards()?;
        // What counts most comes last.
        for setting in self.settings(&cards)? {
            match (setting.name, setting.value) {
                ("trap" | "trapezoidal", None) => self.circuit.options.method = Integration::Trapezoidal,
                ("gear", None) => self.circuit.options.method = Integration::Gear2,
                ("trbdf2", None) => self.circuit.options.method = Integration::TrBdf2,
                (name, None) if name == "method" || NUMBERS.contains(&name) => {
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
            "defl" | "defw" | "defad" | "defas" | "defm" | "badmos3" | "oldlimit" => {
                self.scope.warn(name, format!("option '{name}' has no effect: only MOSFET levels that are not supported use it"));
            }
            _ => {
                let hint = did_you_mean(name, NUMBERS.iter().copied().chain(["method"]));
                self.scope.warn(name, format!("option '{name}' is not supported: ignored{hint}"));
            }
        }
        Ok(())
    }

    fn option(&mut self, name: &'d str, value: &'d str, order: &mut Option<f64>) -> Res<'d, ()> {
        if name == "method" {
            self.circuit.options.method = match value.trim_matches(['\'', '"']) {
                "trap" | "trapezoidal" => Integration::Trapezoidal,
                "gear" | "gear2" => Integration::Gear2,
                "trbdf2" => Integration::TrBdf2,
                other => {
                    let hint = did_you_mean(other, ["trap", "gear", "trbdf2"].into_iter());
                    return fault(value, format!("unknown integration method '{other}'{hint}"));
                }
            };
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
        for (_, rest) in self.top_cards().iter().filter(|c| c.0 == ".tran") {
            let card = Card::new(rest)?;
            if let [step, stop, ..] = card.words[..] {
                let timing = Timing { step: self.number(step)?, stop: self.number(stop)? };
                match self.timing {
                    None => self.timing = Some(timing),
                    Some(first) if first != timing => {
                        self.scope.warn(rest, "sources that leave out times get them from the first .tran card, for all of them");
                    }
                    Some(_) => {}
                }
            }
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

    /// Everything that refers to devices and nodes of the finished circuit.
    pub fn controls(&mut self) -> Res<'d, ()> {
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
        for (keyword, rest) in &cards {
            if let Some(a) = self.analysis(keyword, rest)? {
                self.circuit.analyses.push(a);
            }
        }
        let noise = self.circuit.analyses.iter().any(|a| matches!(a, Analysis::Noise { .. }));
        if noise && self.has_quiet_resistor {
            self.scope.warn("", "resistors whose value depends on voltages have no noise, as in ngspice");
        }

        for (keyword, rest) in &cards {
            if matches!(*keyword, ".save" | ".probe" | ".print" | ".plot") {
                self.save(keyword, rest)?;
            }
        }
        // `.print` adds to what is recorded anyway; `.save` replaces it.
        let given = |k: &str| cards.iter().any(|c| c.0 == k);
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
        if !saves.is_empty() && !given(".save") && !given(".probe") {
            saves.insert(0, Save::AllNodes);
        }
        if saves.contains(&Save::AllNodes) {
            saves.retain(|s| !matches!(s, Save::Voltage(_)));
        }
        Ok(())
    }

    fn analysis(&mut self, keyword: &str, rest: &'d str) -> Res<'d, Option<Analysis>> {
        let at = if rest.trim().is_empty() { rest } else { rest.trim_start() };
        let words = |form: &str, least: usize, most: usize| -> Res<'d, Vec<&'d str>> {
            let card = Card::new(rest)?;
            if let Some(p) = card.pairs.first() {
                return fault(p.name, format!("unexpected '{}=': the form is '{keyword} {form}'", p.name));
            }
            if card.words.len() < least || card.words.len() > most {
                return fault(at, format!("the form is '{keyword} {form}'"));
            }
            Ok(card.words)
        };
        Ok(Some(match keyword {
            ".op" => {
                if let Some(word) = rest.split_whitespace().next() {
                    return fault(word, format!("unexpected '{word}' after '.op'"));
                }
                Analysis::Op
            }
            ".dc" => {
                let words = words("source start stop step [source2 start2 stop2 step2]", 4, 40)?;
                if !words.len().is_multiple_of(4) {
                    return fault(at, "the form is '.dc source start stop step [source2 start2 stop2 step2]'");
                }
                let sweeps = words.chunks(4).map(|w| self.sweep(w)).collect::<Res<'d, Vec<_>>>()?;
                if let Some(k) = (1..sweeps.len()).find(|&k| sweeps[..k].iter().any(|s| s.target == sweeps[k].target)) {
                    return fault(words[4 * k], format!("'{}' is swept twice", words[4 * k]));
                }
                Analysis::Dc { sweeps }
            }
            ".ac" => {
                let words = words("dec|oct|lin points start stop", 4, 4)?;
                let (scale, points, start, stop) = self.frequencies(&words)?;
                Analysis::Ac { scale, points, start, stop }
            }
            ".noise" => self.noise(rest, at)?,
            ".tran" => {
                let mut words = words("step stop [start [max_step]] [uic]", 2, 5)?;
                let uic = words.last() == Some(&"uic");
                words.truncate(words.len() - uic as usize);
                if words.len() < 2 || words.len() > 4 {
                    return fault(at, "the form is '.tran step stop [start [max_step]] [uic]'");
                }
                let v = words.iter().map(|w| self.number(w)).collect::<Res<'d, Vec<f64>>>()?;
                let bad = |k: usize, what: &str| fault(words[k], format!("the {what} of '.tran' cannot be {}", show(v[k])));
                if v[0] <= 0.0 {
                    return bad(0, "step");
                }
                if v[1] <= 0.0 {
                    return bad(1, "stop time");
                }
                let start = v.get(2).copied().unwrap_or(0.0);
                if start < 0.0 || start >= v[1] {
                    return bad(2, "start time");
                }
                if v.get(3).is_some_and(|&m| m <= 0.0) {
                    return bad(3, "largest step");
                }
                Analysis::Tran { step: v[0], stop: v[1], start, max_step: v.get(3).copied(), uic }
            }
            _ => return Ok(None),
        }))
    }

    fn sweep(&self, w: &[&'d str]) -> Res<'d, Sweep> {
        let target = match self.find_device("", w[0]) {
            Some(id) if matches!(self.circuit.devices[id as usize].kind, Kind::VSource | Kind::ISource) => SweepTarget::Source(id),
            Some(_) => return fault(w[0], format!("'{}' cannot be swept: only sources and 'temp' can", w[0])),
            None if w[0] == "temp" => SweepTarget::Temperature,
            None => return self.unknown("", w[0], false),
        };
        let (start, stop, step) = (self.number(w[1])?, self.number(w[2])?, self.number(w[3])?);
        if start != stop && (step == 0.0 || (stop > start) != (step > 0.0)) {
            return fault(w[3], format!("steps of {} do not lead from {} to {}", show(step), show(start), show(stop)));
        }
        if target == SweepTarget::Temperature && start.min(stop) <= -273.15 {
            return fault(w[1], format!("{} is below absolute zero", show(start.min(stop))));
        }
        Ok(Sweep { target, start, stop, step })
    }

    fn frequencies(&self, w: &[&'d str]) -> Res<'d, (SweepScale, usize, f64, f64)> {
        let scale = match w[0] {
            "dec" => SweepScale::Decade,
            "oct" => SweepScale::Octave,
            "lin" => SweepScale::Linear,
            other => return fault(other, format!("expected 'dec', 'oct' or 'lin', not '{other}'")),
        };
        let (points, start, stop) = (self.number(w[1])?, self.number(w[2])?, self.number(w[3])?);
        if points < 1.0 || points.fract() != 0.0 || points > 1e9 {
            return fault(w[1], format!("the number of points cannot be {}", show(points)));
        }
        if start < 0.0 || start == 0.0 && scale != SweepScale::Linear {
            return fault(w[2], format!("the first frequency cannot be {}", show(start)));
        }
        if stop < start {
            return fault(w[3], format!("the last frequency, {}, is below the first", show(stop)));
        }
        Ok((scale, points as usize, start, stop))
    }

    fn noise(&self, rest: &'d str, at: &'d str) -> Res<'d, Analysis> {
        const FORM: &str = "the form is '.noise v(out[, ref]) source dec|oct|lin points start stop'";
        let items = items(rest)?;
        let Some((&output, others)) = items.split_first() else { return fault(at, FORM) };
        let Some(("v", nodes)) = function(output) else { return fault(at, FORM) };
        let mut nodes = nodes.split(',').map(str::trim);
        let mut node = |default: Option<NodeId>| match (nodes.next(), default) {
            (Some(name), _) if !name.is_empty() => match self.find_node("", name) {
                Some(n) => Ok(n),
                None => self.unknown("", name, true),
            },
            (None, Some(d)) => Ok(d),
            _ => fault(at, FORM),
        };
        let output = (node(None)?, node(Some(GROUND))?);
        if nodes.next().is_some() || !(5..=6).contains(&others.len()) {
            return fault(at, FORM);
        }
        let input = match self.find_device("", others[0]) {
            Some(id) if matches!(self.circuit.devices[id as usize].kind, Kind::VSource | Kind::ISource) => id,
            Some(_) => return fault(others[0], format!("'{}' is not an independent source", others[0])),
            None => return self.unknown("", others[0], false),
        };
        // A sixth value asks for the noise of each device. We always give it.
        let (scale, points, start, stop) = self.frequencies(&others[1..5])?;
        Ok(Analysis::Noise { output, input, scale, points, start, stop })
    }

    /// `.save v(a) i(v1) @m1[gm]`, and the like for `.print` and `.probe`.
    fn save(&mut self, keyword: &str, rest: &'d str) -> Res<'d, ()> {
        let mut items = items(rest)?;
        if matches!(keyword, ".print" | ".plot" | ".probe")
            && items.first().is_some_and(|w| matches!(*w, "tran" | "ac" | "dc" | "op" | "noise" | "disto"))
        {
            items.remove(0);
        }
        if items.is_empty() {
            // `.probe` alone asks for everything, which is the default.
            self.circuit.saves.push(Save::AllNodes);
        }
        for item in items {
            self.save_item(item)?;
        }
        Ok(())
    }

    fn save_item(&mut self, item: &'d str) -> Res<'d, ()> {
        if matches!(item, "all" | "allv" | "alli") {
            self.circuit.saves.push(Save::AllNodes);
            return Ok(());
        }
        // Nothing in the circuit depends on what is recorded, so a name that
        // does not exist is not worth refusing the whole deck.
        let skip = |e: &Self, why: String| {
            e.scope.warn(item, format!("cannot record '{item}': {why}"));
            Ok(())
        };
        if let Some(inner) = item.strip_prefix('@') {
            let Some((device, value)) = inner.strip_suffix(']').and_then(|i| i.split_once('[')) else {
                return skip(self, "expected '@device[quantity]'".into());
            };
            let Some(id) = self.find_device("", device) else {
                return skip(self, format!("there is no element '{device}'"));
            };
            let own_current = value == "i" && has_branch(self.circuit.devices[id as usize].kind);
            self.circuit.saves.push(if own_current { Save::Current(id) } else { Save::Internal(id, value.to_string()) });
            return Ok(());
        }
        if let Some(device) = item.strip_suffix("#branch") {
            return match self.find_device("", device) {
                Some(id) => self.save_current(id, item),
                None => skip(self, format!("there is no element '{device}'")),
            };
        }
        match function(item) {
            Some(("v" | "vm" | "vp" | "vr" | "vi" | "vdb" | "vt", nodes)) => {
                for name in nodes.split(',').map(str::trim) {
                    match self.find_node("", name) {
                        Some(GROUND) => {}
                        Some(n) => self.circuit.saves.push(Save::Voltage(n)),
                        None => return skip(self, format!("there is no node '{name}'")),
                    }
                }
                Ok(())
            }
            Some(("i" | "im" | "ip" | "ir" | "ii" | "idb", device)) => match self.find_device("", device.trim()) {
                Some(id) => self.save_current(id, item),
                None => skip(self, format!("there is no element '{}'", device.trim())),
            },
            Some((f, _)) => skip(self, format!("'{f}(...)' is not supported")),
            None => match self.find_node("", item) {
                Some(GROUND) => Ok(()),
                Some(n) => {
                    self.circuit.saves.push(Save::Voltage(n));
                    Ok(())
                }
                None => skip(self, format!("there is no node '{item}'")),
            },
        }
    }

    fn save_current(&mut self, device: u32, item: &'d str) -> Res<'d, ()> {
        let source = if has_branch(self.circuit.devices[device as usize].kind) {
            device
        } else {
            let source = self.meter(device, item)?;
            let name = &self.circuit.devices[source as usize].name;
            self.scope.warn(item, format!("the current for '{item}' is that of the added source '{name}'"));
            source
        };
        self.circuit.saves.push(Save::Current(source));
        Ok(())
    }
}

/// Splits a list such as `v(a, b) i(v1), out` at blanks and commas outside
/// brackets.
fn items(text: &str) -> Res<'_, Vec<&str>> {
    let b = text.as_bytes();
    let mut list = Vec::new();
    let mut at = 0;
    loop {
        while at < b.len() && (is_blank(b[at]) || b[at] == b',') {
            at += 1;
        }
        if at == b.len() {
            return Ok(list);
        }
        let start = at;
        while at < b.len() && !is_blank(b[at]) && b[at] != b',' {
            if matches!(b[at], b'(' | b'{' | b'\'' | b'"') {
                match skip_group(text, at) {
                    Some(end) => at = end,
                    None => return fault(&text[at..at + 1], format!("'{}' is never closed", b[at] as char)),
                }
            } else {
                at += 1;
            }
        }
        // `v (a)` is as good as `v(a)`.
        let open = skip_blanks(text, at);
        if b.get(open) == Some(&b'(') && b[start..at].iter().all(u8::is_ascii_alphabetic) {
            match skip_group(text, open) {
                Some(end) => at = end,
                None => return fault(&text[open..open + 1], "'(' is never closed"),
            }
        }
        list.push(&text[start..at]);
    }
}

/// Splits `f(x)` into `f` and `x`.
fn function(item: &str) -> Option<(&str, &str)> {
    let (name, rest) = item.split_once('(')?;
    Some((name.trim_end(), rest.strip_suffix(')')?))
}
