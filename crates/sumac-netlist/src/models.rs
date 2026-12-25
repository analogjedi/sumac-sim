/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Model cards: finding the one an element means, and evaluating it.
//!
//! A kit describes a transistor by many cards, one for each range of length and
//! width (a *bin*), and each has hundreds of parameters. So the bin is chosen
//! first, from the few numbers that matter for that, and only the chosen card is
//! read. Most of its parameters turn out to be the same for all instances. The
//! others are evaluated for each, and equal results share one card.

use crate::card::Card;
use crate::deck::Model;
use crate::elaborate::Elaborator;
use crate::expr::{self, fault, is_blank, skip_blanks, Res};
use crate::random;
use crate::scope::{Context, Formula, Scope, MODEL};
use crate::suggest::did_you_mean;
use sumac_circuit::{ModelCard, ModelId, ModelKind, Params};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

/// The cards that a model name can mean.
pub(crate) struct ModelRef<'d> {
    pub name: &'d str,
    pub kind: ModelKind,
    /// The frame whose parameters the cards see.
    level: usize,
    /// Whether the name is that of a card, not of a set of bins.
    exact: bool,
    cards: Vec<Bin<'d>>,
}

struct Bin<'d> {
    model: u32,
    /// The sizes it is made for. Only a card that is named directly can do
    /// without them.
    limits: Option<[Rc<Formula<'d>>; 4]>,
}
const LIMITS: [&str; 4] = ["lmin", "lmax", "wmin", "wmax"];
/// Sizes this close to the limit of a card still belong to it, in metres.
const TOLERANCE: f64 = 1e-9;

/// Size of a transistor as far as it matters for the choice of a bin.
pub(crate) struct Size {
    /// As written, before `.option scale`.
    pub l: Option<f64>,
    pub w: Option<f64>,
    pub nf: f64,
    pub scale: f64,
    /// Compare the width of one finger instead of all of them.
    pub per_finger: bool,
    /// Follow HSPICE, or what ngspice takes for it, in all details.
    pub hspice: bool,
}

/// What an element calls the kinds of model it accepts.
fn describe(kind: ModelKind) -> &'static str {
    match kind {
        ModelKind::R => "a resistor",
        ModelKind::C => "a capacitor",
        ModelKind::D => "a diode",
        ModelKind::Npn | ModelKind::Pnp => "a bipolar transistor",
        ModelKind::Nmos | ModelKind::Pmos => "a MOSFET",
        ModelKind::Sw => "a voltage-controlled switch",
        ModelKind::Csw => "a current-controlled switch",
    }
}

fn kind_of(word: &str) -> Option<ModelKind> {
    Some(match word {
        "r" | "res" => ModelKind::R,
        "c" | "cap" => ModelKind::C,
        "d" => ModelKind::D,
        "npn" => ModelKind::Npn,
        "pnp" => ModelKind::Pnp,
        "nmos" => ModelKind::Nmos,
        "pmos" => ModelKind::Pmos,
        "sw" => ModelKind::Sw,
        "csw" => ModelKind::Csw,
        _ => return None,
    })
}

impl<'d> Scope<'d> {
    /// Whether some card, whatever its type, has this name.
    pub fn is_model(&self, ctx: &Context<'d>, name: &str) -> bool {
        self.cards_named(ctx, name).is_some()
    }

    /// The cards called `name`, or its bins if there is no card of just that
    /// name, from the nearest definition that has any.
    fn cards_named(&self, ctx: &Context<'d>, name: &str) -> Option<(usize, Vec<u32>, bool)> {
        let text = |id: &u32| self.index.text(self.index.models[*id as usize].name);
        let base = match name.rsplit_once('.') {
            Some((base, tail)) if !base.is_empty() && !tail.is_empty() && tail.bytes().all(|c| c.is_ascii_digit()) => base,
            _ => name,
        };
        for (c, block) in ctx.visible() {
            let same_name = block.models.get(base).into_iter().flatten().filter(|id| text(id) == name);
            let exact: Vec<u32> = same_name.copied().collect();
            if !exact.is_empty() {
                return Some((c.level, exact, true));
            }
            let bins = block.models.get(name).into_iter().flatten();
            let bins: Vec<u32> = bins.filter(|id| self.index.models[**id as usize].bin.is_some()).copied().collect();
            if !bins.is_empty() {
                return Some((c.level, bins, false));
            }
        }
        None
    }

    /// Looks up a model for an element that accepts the given kinds.
    pub fn find_model(&self, ctx: &Context<'d>, name: &'d str, wanted: &[ModelKind]) -> Res<'d, ModelRef<'d>> {
        let Some((level, mut ids, exact)) = self.cards_named(ctx, name) else {
            let all = ctx.visible().flat_map(|(_, b)| b.models.keys().map(|k| &**k));
            return fault(name, format!("unknown model '{name}'{}", did_you_mean(name, all)));
        };
        let card = |id: u32| &self.index.models[id as usize];

        // As in ngspice, the first of several cards with equal names counts. The
        // same file included twice is not worth a warning.
        let mut seen: HashMap<&str, &Model> = HashMap::new();
        ids.retain(|&id| {
            let m = card(id);
            match seen.get(self.index.text(m.name)) {
                None => {
                    seen.insert(self.index.text(m.name), m);
                    true
                }
                Some(first) => {
                    if first.name != m.name {
                        let place = self.index.place(self.index.text(first.name));
                        let name = self.index.text(m.name);
                        self.warn(name, format!("model '{name}' is already defined at {place}: this one is ignored"));
                    }
                    false
                }
            }
        });

        let word = self.index.text(card(ids[0]).kind);
        let Some(kind) = kind_of(word) else {
            return fault(word, format!("models of type '{word}' are not supported (needed for '{name}')"));
        };
        if !wanted.contains(&kind) {
            return fault(name, format!("model '{name}' describes {}, not {}", describe(kind), describe(wanted[0])));
        }
        if exact {
            ids.truncate(1);
        }
        let owner = std::iter::successors(Some(ctx), |c| c.outer.as_deref()).find(|c| c.level == level);
        let owner = owner.expect("the card was found in one of these");
        let mut cards = Vec::with_capacity(ids.len());
        for id in ids {
            let body = self.index.text(card(id).body);
            let mut limits = Vec::with_capacity(4);
            for name in LIMITS {
                if let Some(text) = find_value(body, name) {
                    limits.push(self.formula(owner, text, 0)?);
                }
            }
            let limits = <[_; 4]>::try_from(limits).ok();
            // A card without limits is not a bin and can only be named directly.
            if exact || limits.is_some() {
                cards.push(Bin { model: id, limits });
            }
        }
        if cards.is_empty() {
            return fault(name, format!("no card of model '{name}' has all of lmin, lmax, wmin and wmax"));
        }
        Ok(ModelRef { name, kind, level, exact, cards })
    }

    /// The value of a parameter in a card without bins, under any of its names.
    pub fn card_value(&self, model: &ModelRef<'d>, names: &[&str]) -> Res<'d, Option<f64>> {
        if !model.exact {
            return Ok(None);
        }
        let card = &self.index.models[model.cards[0].model as usize];
        let pairs = Card::new(self.index.text(card.body))?.pairs;
        let Some(pair) = pairs.iter().rfind(|p| names.contains(&p.name)) else { return Ok(None) };
        let key = random::key(random::key(MODEL, self.index.text(card.name)), pair.name);
        let formula = self.formula(&self.frames[model.level].ctx, pair.value, key)?;
        self.eval(&formula).map(Some)
    }

    /// The card for a transistor of this size.
    fn choose(&self, model: &ModelRef<'d>, at: &'d str, size: &Size) -> Res<'d, u32> {
        let bins = &model.cards;
        if model.exact && bins[0].limits.is_none() {
            return Ok(bins[0].model);
        }
        let (Some(l), Some(w)) = (size.l, size.w) else {
            if model.exact {
                return Ok(bins[0].model);
            }
            return fault(at, format!("needs both l and w to choose among the cards of model '{}'", model.name));
        };
        let nf = if size.per_finger { size.nf } else { 1.0 };
        if nf.is_nan() || nf <= 0.0 {
            return fault(at, format!("the number of fingers nf is {nf}"));
        }
        let mut limits = Vec::with_capacity(bins.len());
        for b in bins {
            let mut values = [0.0; 4];
            for (v, f) in values.iter_mut().zip(b.limits.iter().flatten()) {
                *v = self.eval(f)?;
            }
            limits.push(values);
        }

        // Neighbouring bins share an edge, and ngspice accepts either card there.
        // Of several that fit, the last one wins.
        let (l, w) = (l * size.scale, w / nf * size.scale);
        let near = |v: f64, limit: f64| (v - limit).abs() < TOLERANCE;
        let inside = |v: f64, low: f64, high: f64| near(v, low) || near(v, high) || (low < v && v < high);
        let fits = |b: &[f64; 4]| inside(l, b[0], b[1]) && inside(w, b[2], b[3]);

        // But if the subcircuit around the transistor and its cards is called
        // with plain numbers for l and w, ngspice in HSPICE mode has already
        // dropped all cards that these do not fit, not counting the upper limits.
        // Doing the same makes a difference of up to a percent on such edges. Where
        // no card is left, at the largest sizes, ngspice gives up; we do not.
        let frame = self.frame();
        if let Some(s) = frame.called_with.filter(|_| size.hspice && model.level == frame.ctx.level) {
            let scale = size.scale as f32;
            let (l, w) = (scale * s.l, scale * s.w / s.nf);
            let inside = |v: f32, low: f64, high: f64| v >= low as f32 && v < high as f32;
            let kept = |b: &[f64; 4]| inside(l, b[0], b[1]) && inside(w, b[2], b[3]);
            if let Some(k) = limits.iter().rposition(|b| kept(b) && fits(b)) {
                return Ok(bins[k].model);
            }
        }
        if let Some(k) = limits.iter().rposition(fits) {
            return Ok(bins[k].model);
        }

        let um = |v: f64| format!("{:.6}", v * 1e6).trim_end_matches('0').trim_end_matches('.').to_string();
        let finger = if nf == 1.0 { "" } else { " per finger" };
        if model.exact {
            let [l0, l1, w0, w1] = limits[0].map(um);
            let (l, w, name) = (um(l), um(w), model.name);
            let message = format!("model '{name}' is made for l = {l0} to {l1} um and w = {w0} to {w1} um, not for l = {l} um, w = {w} um{finger}");
            self.warn(at, message);
            return Ok(bins[0].model);
        }
        let sizes = |min: usize, of: &dyn Fn(&[f64; 4]) -> bool| {
            let mut ranges: Vec<(f64, f64)> = limits.iter().filter(|b| of(b)).map(|b| (b[min], b[min + 1])).collect();
            ranges.sort_by(|a, b| a.0.total_cmp(&b.0));
            let (low, mut high) = *ranges.first()?;
            let mut gaps = "";
            for (from, to) in ranges {
                if from > high + TOLERANCE {
                    gaps = ", with gaps";
                }
                high = high.max(to);
            }
            Some((format!("{} to {} um", um(low), um(high)), gaps))
        };
        let hint = if let Some((range, gaps)) = sizes(2, &|b| inside(l, b[0], b[1])) {
            format!("at this length w can be {range}{finger}{gaps}")
        } else if let Some((range, gaps)) = sizes(0, &|b| inside(w, b[2], b[3])) {
            format!("at this width l can be {range}{gaps}")
        } else {
            "both are outside its range".to_string()
        };
        fault(at, format!("model '{}' has no card for l = {} um, w = {} um{finger}: {hint}", model.name, um(l), um(w)))
    }
}

/// The value given for `name` in a card, without reading all of it.
fn find_value<'d>(text: &'d str, name: &str) -> Option<&'d str> {
    let b = text.as_bytes();
    let mut from = 0;
    while let Some(found) = text[from..].find(name) {
        let at = from + found;
        from = at + name.len();
        let equals = skip_blanks(text, from);
        let whole = at == 0 || is_blank(b[at - 1]) || matches!(b[at - 1], b'(' | b',');
        if whole && b.get(equals) == Some(&b'=') {
            let start = skip_blanks(text, equals + 1);
            return expr::extent(text, start).ok().map(|end| &text[start..end]);
        }
    }
    None
}

/// `4.8.2` means 4.82, as in ngspice.
fn version(text: &str) -> Option<f64> {
    let digits = text.trim_matches(|c| c == '\'' || c == '"' || c == '{' || c == '}');
    let (whole, rest) = digits.split_once('.')?;
    let fraction: String = rest.split('.').collect();
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    if rest.contains('.') && all_digits(whole) && all_digits(&fraction) {
        format!("{whole}.{fraction}").parse().ok()
    } else {
        None
    }
}

/// Lengths on model cards are in metres, except for these on diode cards, which
/// `.option scale` changes just as it does those of the instance.
fn scaled(kind: ModelKind, name: &str) -> bool {
    kind == ModelKind::D && matches!(name, "xw" | "lm" | "wm" | "lp" | "wp")
}

/// A card as seen from one context.
pub(crate) struct CardTemplate<'d> {
    /// Parameters that differ between instances are present, but not a number.
    card: ModelCard,
    /// With the factor to apply to each value.
    varying: Vec<(&'d str, f64, Rc<Formula<'d>>)>,
    /// The cards made so far, by the values of the varying parameters.
    made: HashMap<Vec<u64>, ModelId>,
}

impl<'d> CardTemplate<'d> {
    fn read(scope: &Scope<'d>, ctx: &Context<'d>, id: u32, kind: ModelKind, scale: f64) -> Res<'d, Self> {
        let model = &scope.index.models[id as usize];
        let name = scope.index.text(model.name);
        let key = random::key(MODEL, name);
        let card = Card::new(scope.index.text(model.body))?;
        if let Some(word) = card.words.first() {
            return fault(word, format!("expected 'name = value' in model '{name}', not '{word}'"));
        }
        let (mut params, mut varying) = (Params::default(), Vec::new());
        let mut last = HashSet::new();
        // A parameter given twice has the last value.
        for pair in card.pairs.iter().rev().filter(|p| last.insert(p.name)).collect::<Vec<_>>().into_iter().rev() {
            if pair.name.contains('/') {
                // Spectre's way to describe statistics, in passing.
                scope.warn(pair.name, format!("'{}' in a model card has no effect", pair.name));
                continue;
            }
            if let Some(word) = pair.more.first() {
                return fault(word, format!("parameter '{}' takes one value", pair.name));
            }
            if let ("version", Some(v)) = (pair.name, version(pair.value)) {
                params.set("version", v);
                continue;
            }
            let formula = scope.formula(ctx, pair.value, random::key(key, pair.name))?;
            let factor = if scaled(kind, pair.name) { scale } else { 1.0 };
            match formula.constant() {
                Some(v) => params.set(pair.name, v * factor),
                None => {
                    params.set(pair.name, f64::NAN);
                    varying.push((pair.name, factor, formula));
                }
            }
        }
        // The bin was chosen by a quick look at the card. Make sure that it saw
        // the same numbers.
        for limit in LIMITS {
            if card.pairs.iter().filter(|p| p.name == limit).count() > 1 {
                return fault(name, format!("model '{name}' gives '{limit}' more than once"));
            }
        }
        if kind == ModelKind::R {
            warn_of_ignored(scope, name, &params);
        }
        Ok(CardTemplate { card: ModelCard { name: name.to_string(), kind, params }, varying, made: HashMap::new() })
    }
}

/// Parameters of Spectre's resistor that ngspice drops without a word, although
/// they would change results.
fn warn_of_ignored(scope: &Scope, name: &str, params: &Params) {
    let matters = |p: &&str| params.get(p).is_some_and(|v| v != 0.0);
    let bends: Vec<String> = ["p2", "q2", "p3", "q3"].iter().filter(|p| matters(p)).map(|p| format!("'{p}'")).collect();
    if let Some((last, others)) = bends.split_last() {
        let list = if others.is_empty() { last.clone() } else { format!("{} and {last}", others.join(", ")) };
        let are = if others.is_empty() { "is" } else { "are" };
        let why = "the resistance does not depend on the voltage";
        scope.warn(name, format!("model '{name}': {list} {are} ignored, as in ngspice: {why}"));
    }
    if params.get("isnoisy") == Some(0.0) {
        let why = "the resistor has thermal noise";
        scope.warn(name, format!("model '{name}': 'isnoisy = 0' is ignored, as in ngspice: {why}"));
    }
}

/// Evaluated cards, so that equal ones are kept once.
#[derive(Default)]
pub(crate) struct SharedCards<'d> {
    templates: HashMap<(*const Context<'d>, u32), CardTemplate<'d>>,
    by_content: HashMap<u64, Vec<ModelId>>,
}

impl<'d> Elaborator<'d> {
    /// The evaluated card for one element.
    pub fn model(&mut self, model: &ModelRef<'d>, at: &'d str, size: &Size) -> Res<'d, ModelId> {
        let id = self.scope.choose(model, at, size)?;
        let ctx = Rc::clone(&self.scope.frames[model.level].ctx);
        let key = (Rc::as_ptr(&ctx), id);
        if !self.cards.templates.contains_key(&key) {
            let new = CardTemplate::read(&self.scope, &ctx, id, model.kind, self.scale)?;
            self.cards.templates.insert(key, new);
        }
        let template = self.cards.templates.get_mut(&key).expect("just inserted");

        let mut values = Vec::with_capacity(template.varying.len());
        for (_, factor, f) in &template.varying {
            let v = self.scope.eval(f)? * factor;
            if !v.is_finite() {
                return fault(f.text, "result is too large");
            }
            values.push(v.to_bits());
        }
        if let Some(&id) = template.made.get(&values) {
            return Ok(id);
        }
        let mut card = template.card.clone();
        for ((name, ..), v) in template.varying.iter().zip(&values) {
            card.params.set(name, f64::from_bits(*v));
        }

        let mut h = DefaultHasher::new();
        (&card.name, card.kind).hash(&mut h);
        card.params.iter().for_each(|(_, v)| v.to_bits().hash(&mut h));
        let same = self.cards.by_content.entry(h.finish()).or_default();
        let id = match same.iter().find(|id| self.circuit.models[**id as usize] == card) {
            Some(&id) => id,
            None => {
                let id = self.circuit.add_model(card);
                same.push(id);
                id
            }
        };
        template.made.insert(values, id);
        Ok(id)
    }
}
