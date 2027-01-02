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
    /// The sizes it is made for, in the order of `LIMITS`. Only a card that is
    /// named directly can do without some of them.
    limits: [Option<Rc<Formula<'d>>>; 4],
}
pub(crate) const LIMITS: [&str; 4] = ["lmin", "lmax", "wmin", "wmax"];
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

impl Size {
    /// Into how many parts the width is divided before it is compared.
    fn parts<'d>(&self, at: &'d str) -> Res<'d, f64> {
        let nf = if self.per_finger { self.nf } else { 1.0 };
        if nf.is_nan() || nf <= 0.0 {
            return fault(at, format!("the number of fingers nf is {nf}"));
        }
        Ok(nf)
    }
}

/// Whether a size belongs to a card with these limits, edges included.
fn inside(v: f64, low: f64, high: f64) -> bool {
    let near = |limit: f64| (v - limit).abs() < TOLERANCE;
    near(low) || near(high) || (low < v && v < high)
}

/// Metres in micrometres, for people.
fn um(v: f64) -> String {
    format!("{:.6}", v * 1e6).trim_end_matches('0').trim_end_matches('.').to_string()
}

/// What an element calls the kinds of model it accepts.
pub(crate) fn describe(kind: ModelKind) -> &'static str {
    match kind {
        ModelKind::R => "a resistor",
        ModelKind::C => "a capacitor",
        ModelKind::D => "a diode",
        ModelKind::Npn | ModelKind::Pnp => "a bipolar transistor",
        ModelKind::Nmos | ModelKind::Pmos => "a MOSFET",
        ModelKind::VdmosN | ModelKind::VdmosP => "a power MOSFET",
        ModelKind::Psp103va => "a PSP 103 MOSFET",
        ModelKind::Sw | ModelKind::Vswitch => "a voltage-controlled switch",
        ModelKind::Csw | ModelKind::Iswitch => "a current-controlled switch",
    }
}

pub(crate) fn kind_of(word: &str) -> Option<ModelKind> {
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
        "vswitch" => ModelKind::Vswitch,
        "iswitch" => ModelKind::Iswitch,
        // A `vdmos` with the word `pchan` is the other one: see `Scope::find_model`.
        "vdmos" | "vdmosn" => ModelKind::VdmosN,
        "vdmosp" => ModelKind::VdmosP,
        "psp103va" => ModelKind::Psp103va,
        _ => return None,
    })
}

/// Whether a card that is of this kind can be called by this type.
pub(crate) fn is_of_type(kind: ModelKind, word: &str) -> bool {
    kind_of(word) == Some(kind) || (word == "vdmos" && kind == ModelKind::VdmosP)
}

/// Words and values on the card of a power transistor that tell people about it, and no simulator.
/// ngspice drops them, too.
pub(crate) fn is_a_note(kind: ModelKind, name: &str) -> bool {
    matches!(kind, ModelKind::VdmosN | ModelKind::VdmosP) && matches!(name, "nchan" | "pchan" | "mfg" | "vds" | "ron" | "qg")
}

impl<'d> Scope<'d> {
    /// Whether some card, whatever its type, has this name.
    pub fn is_model(&self, ctx: &Context<'d>, name: &str) -> bool {
        self.cards_named(ctx, name).is_some()
    }

    /// Whether the card of this name describes a power transistor with three nodes.
    pub fn is_vdmos(&self, ctx: &Context<'d>, name: &str) -> bool {
        let card = self.cards_named(ctx, name).map(|(_, ids, _)| &self.index.models[ids[0] as usize]);
        card.is_some_and(|m| self.index.text(m.kind).starts_with("vdmos"))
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

    /// Names the enclosing subcircuit in a model diagnostic, if there is one.
    pub(crate) fn in_subckt(&self, ctx: &Context<'d>) -> String {
        match ctx.subckt {
            Some(s) => format!(" in subcircuit '{}'", self.index.text(s.name)),
            None => String::new(),
        }
    }

    /// Looks up a model for an element that accepts the given kinds.
    pub fn find_model(&self, ctx: &Context<'d>, name: &'d str, wanted: &[ModelKind]) -> Res<'d, ModelRef<'d>> {
        let where_ = self.in_subckt(ctx);
        let Some((level, mut ids, exact)) = self.cards_named(ctx, name) else {
            let all = ctx.visible().flat_map(|(_, b)| b.models.keys().map(|k| &**k));
            return fault(name, format!("unknown model '{name}'{where_}{}", did_you_mean(name, all)));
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
        let Some(mut kind) = kind_of(word) else {
            return fault(word, format!("models of type '{word}' are not supported (needed for '{name}'{where_})"));
        };
        if kind == ModelKind::VdmosN && Card::new(self.index.text(card(ids[0]).body))?.words.contains(&"pchan") {
            kind = ModelKind::VdmosP;
        }
        if !wanted.is_empty() && !wanted.contains(&kind) {
            return fault(name, format!("model '{name}' describes {}, not {}", describe(kind), describe(wanted[0])));
        }
        if exact {
            ids.truncate(1);
        }
        let owner = std::iter::successors(Some(ctx), |c| c.outer.as_deref()).find(|c| c.level == level);
        let owner = owner.expect("the card was found in one of these");
        let kind = self.switch_kind(owner, ids[0], kind)?;
        let mut cards = Vec::with_capacity(ids.len());
        for id in ids {
            let body = self.index.text(card(id).body);
            let mut limits = [const { None }; 4];
            for (limit, name) in limits.iter_mut().zip(LIMITS) {
                if let Some(text) = find_value(body, name) {
                    *limit = Some(self.formula(owner, text, 0)?);
                }
            }
            // A card without all four is not a bin and can only be named directly.
            if exact || limits.iter().all(Option::is_some) {
                cards.push(Bin { model: id, limits });
            }
        }
        if cards.is_empty() {
            return fault(name, format!("no card of model '{name}' has all of lmin, lmax, wmin and wmax"));
        }
        Ok(ModelRef { name, kind, level, exact, cards })
    }

    /// PSpice's libraries write a switch with a threshold and a hysteresis under the names of
    /// its smooth ones: `vswitch(vt=1.5 vh=0.3)`. It is a `sw` then, and an `iswitch` with `it`
    /// and `ih` a `csw`, as in ngspice.
    fn switch_kind(&self, ctx: &Context<'d>, id: u32, kind: ModelKind) -> Res<'d, ModelKind> {
        let (smooth, threshold, other) = match kind {
            ModelKind::Vswitch => (["von", "voff"], ["vt", "vh"], ModelKind::Sw),
            ModelKind::Iswitch => (["ion", "ioff"], ["it", "ih"], ModelKind::Csw),
            _ => return Ok(kind),
        };
        let card = self.model_card(ctx, id, kind)?;
        let gives = |names: [&str; 2]| card.pairs.iter().any(|p| names.contains(&p.name));
        match (gives(smooth), gives(threshold)) {
            (true, true) => {
                let ([on, off], [level, width]) = (smooth, threshold);
                let name = self.index.text(self.index.models[id as usize].name);
                let why = "a switch is one or the other";
                fault(name, format!("model '{name}' gives '{on}' or '{off}' together with '{level}' or '{width}': {why}"))
            }
            (false, true) => Ok(other),
            _ => Ok(kind),
        }
    }

    /// The value of a parameter in a card without bins, under any of its names.
    pub fn card_value(&self, model: &ModelRef<'d>, names: &[&str]) -> Res<'d, Option<f64>> {
        if !model.exact {
            return Ok(None);
        }
        let id = model.cards[0].model;
        let ctx = &self.frames[model.level].ctx;
        let pairs = self.model_card(ctx, id, model.kind)?.pairs;
        let Some(pair) = pairs.iter().rfind(|p| names.contains(&p.name)) else { return Ok(None) };
        let key = random::key(random::key(MODEL, self.index.text(self.index.models[id as usize].name)), pair.name);
        let formula = self.formula(ctx, pair.value, key)?;
        self.eval(&formula).map(Some)
    }

    /// Warns if a card that is named directly is made for other sizes. It is taken all the same: there is no
    /// better one to offer. What the card or the line does not say is not compared.
    fn check_size(&self, model: &ModelRef<'d>, at: &'d str, size: &Size) -> Res<'d, ()> {
        let limits = &model.cards[0].limits;
        if limits.iter().all(Option::is_none) || (size.l.is_none() && size.w.is_none()) {
            return Ok(());
        }
        let nf = size.parts(at)?;
        let limit = |k: usize| limits[k].as_ref().map(|f| self.eval(f)).transpose();
        let (mut made_for, mut is, mut fits) = (Vec::new(), Vec::new(), true);
        for (name, v, low, high) in [
            ("l", size.l, limit(0)?, limit(1)?),
            ("w", size.w.map(|w| w / nf), limit(2)?, limit(3)?),
        ] {
            let Some(v) = v.map(|v| v * size.scale) else { continue };
            made_for.push(match (low, high) {
                (Some(low), Some(high)) => format!("{name} = {} to {} um", um(low), um(high)),
                (Some(low), None) => format!("{name} from {} um on", um(low)),
                (None, Some(high)) => format!("{name} up to {} um", um(high)),
                (None, None) => continue,
            });
            is.push(format!("{name} = {} um", um(v)));
            fits &= inside(v, low.unwrap_or(f64::NEG_INFINITY), high.unwrap_or(f64::INFINITY));
        }
        if !fits {
            let finger = if nf != 1.0 && is.last().is_some_and(|s| s.starts_with('w')) { " per finger" } else { "" };
            let (made_for, is) = (made_for.join(" and "), is.join(", "));
            self.warn(at, format!("model '{}' is made for {made_for}, not for {is}{finger}", model.name));
        }
        Ok(())
    }

    /// The card for a transistor of this size.
    fn choose(&self, model: &ModelRef<'d>, at: &'d str, size: &Size) -> Res<'d, u32> {
        let bins = &model.cards;
        if model.exact {
            self.check_size(model, at, size)?;
            return Ok(bins[0].model);
        }
        let (Some(l), Some(w)) = (size.l, size.w) else {
            return fault(at, format!("needs both l and w to choose among the cards of model '{}'", model.name));
        };
        let nf = size.parts(at)?;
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

        let finger = if nf == 1.0 { "" } else { " per finger" };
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
        let name = scope.index.text(scope.index.models[id as usize].name);
        let key = random::key(MODEL, name);
        let card = scope.model_card(ctx, id, kind)?;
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
