/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Elements: what each letter means and which parameters it takes.
//!
//! An element is read once for all instances of the subcircuit it stands in.
//! What remains to be done for each instance is to evaluate its [`Formula`]s.

use crate::alter::NewValue;
use crate::behavior::{self, Gives, Live};
use crate::card::{Card, Pair};
use crate::controlled;
use crate::deck::card_without_dot;
use crate::expr::{self, brief, fault, is_blank, skip_blanks, skip_group, Res};
use crate::models::{describe, ModelRef};
use crate::random;
use crate::scope::{Context, Formula, PlainSize, Scope, ELEMENT};
use crate::sources::SourceForm;
use crate::suggest::did_you_mean;
use sumac_circuit::{Kind, ModelKind};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// A node as named inside a subcircuit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NodeRef {
    Ground,
    /// Position in the list of `.global` nodes.
    Global(u32),
    /// Position in [`Body::nodes`].
    Local(u32),
}

/// All elements of a subcircuit, as seen from one context.
pub(crate) struct Body<'d> {
    /// The ports, then the nodes that exist only inside.
    pub nodes: Vec<&'d str>,
    index: HashMap<&'d str, u32>,
    globals: Rc<HashMap<&'d str, u32>>,
    pub elements: Vec<Element<'d>>,
}

impl<'d> Body<'d> {
    /// The node called `name`, if the subcircuit has it.
    pub fn find(&self, name: &str) -> Option<NodeRef> {
        if name == "0" {
            return Some(NodeRef::Ground);
        }
        // `gnd` is also a popular name for a port, and then it is one.
        if let Some(k) = self.index.get(name) {
            return Some(NodeRef::Local(*k));
        }
        if name == "gnd" {
            return Some(NodeRef::Ground);
        }
        self.globals.get(name).map(|k| NodeRef::Global(*k))
    }
}

fn is_separator(c: char) -> bool {
    c.is_ascii() && is_blank(c as u8)
}

pub(crate) struct Element<'d> {
    pub name: &'d str,
    pub line: &'d str,
    pub form: Form<'d>,
}

pub(crate) enum Form<'d> {
    /// Becomes one device.
    Simple(Simple<'d>),
    /// Is described by an expression.
    Live(Live<'d>),
    /// Calls a subcircuit.
    Call(Call<'d>),
}

pub(crate) struct Simple<'d> {
    pub kind: Kind,
    pub nodes: Vec<NodeRef>,
    pub params: Vec<Value<'d>>,
    pub m: Option<Rc<Formula<'d>>>,
    pub model: Option<Rc<ModelRef<'d>>>,
    pub source: Option<SourceForm<'d>>,
    /// Names of the devices it refers to.
    pub controls: Vec<&'d str>,
}

/// A parameter of an element.
pub(crate) struct Value<'d> {
    pub name: &'static str,
    pub rule: Rule,
    pub formula: Rc<Formula<'d>>,
}

/// What to do with a parameter's value.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Rule {
    AsIs,
    /// Multiplied by `.option scale`.
    Length,
    /// Multiplied by the square of `.option scale`.
    Area,
    /// Describes something the simulator does not have. Only this value, which
    /// leaves the feature unused, is accepted.
    Only(f64),
    /// Has no influence on any result.
    NoEffect,
}

/// Reads `tc=1m 2u` on a resistor like `tc=1m,2u`, as ngspice does if a number
/// follows the first one.
fn second_coefficient(card: &mut Card<'_>) {
    let text = card.text;
    let place = |part: &str| part.as_ptr() as usize - text.as_ptr() as usize;
    let Some(tc) = card.pairs.iter_mut().find(|p| p.name == "tc" && p.more.is_empty()) else { return };
    let next = skip_blanks(text, place(tc.value) + tc.value.len());
    let is_number = |w: &&str| w.starts_with(|c: char| matches!(c, '+' | '-' | '0'..='9'));
    if let Some(k) = card.words.iter().position(|w| place(w) == next).filter(|k| is_number(&card.words[*k])) {
        tc.more.push(card.words.remove(k));
    }
}

/// Parameters of an element: name, name in the circuit, rule.
type Table = &'static [(&'static str, &'static str, Rule)];

const RESISTOR: Table = {
    use Rule::*;
    &[
        ("r", "r", AsIs),
        ("resistance", "r", AsIs),
        ("tc", "tc1", AsIs),
        ("tc1", "tc1", AsIs),
        ("tc2", "tc2", AsIs),
        ("tce", "tce", AsIs),
        ("l", "l", Length),
        ("w", "w", Length),
        ("ac", "ac", AsIs),
        ("noisy", "noisy", AsIs),
        ("noise", "noisy", AsIs),
        ("temp", "temp", AsIs),
        ("dtemp", "dtemp", AsIs),
        ("scale", "scale", Only(1.0)),
        ("bv_max", "bv_max", NoEffect),
    ]
};
const CAPACITOR: Table = {
    use Rule::*;
    &[
        ("c", "c", AsIs),
        ("cap", "c", AsIs),
        ("capacitance", "c", AsIs),
        ("tc", "tc1", AsIs),
        ("tc1", "tc1", AsIs),
        ("tc2", "tc2", AsIs),
        ("l", "l", Length),
        ("w", "w", Length),
        ("ic", "ic", AsIs),
        ("temp", "temp", AsIs),
        ("dtemp", "dtemp", AsIs),
        ("scale", "scale", AsIs),
        ("bv_max", "bv_max", NoEffect),
    ]
};
const INDUCTOR: Table = {
    use Rule::*;
    &[
        ("l", "l", AsIs),
        ("ind", "l", AsIs),
        ("inductance", "l", AsIs),
        ("tc", "tc1", AsIs),
        ("tc1", "tc1", AsIs),
        ("tc2", "tc2", AsIs),
        ("ic", "ic", AsIs),
        ("temp", "temp", AsIs),
        ("dtemp", "dtemp", AsIs),
        ("scale", "scale", Only(1.0)),
    ]
};
const COUPLING: Table = &[("k", "k", Rule::AsIs), ("coefficient", "k", Rule::AsIs)];
const DIODE: Table = {
    use Rule::*;
    &[
        // Kits compute these in the units of their model cards, so ngspice does
        // not scale them. It does scale l and w.
        ("area", "area", AsIs),
        ("pj", "pj", AsIs),
        ("perim", "pj", AsIs),
        ("l", "l", Length),
        ("w", "w", Length),
        ("ic", "ic", AsIs),
        ("off", "off", AsIs),
        ("temp", "temp", AsIs),
        ("dtemp", "dtemp", AsIs),
        ("lm", "lm", Length),
        ("wm", "wm", Length),
        ("lp", "lp", Length),
        ("wp", "wp", Length),
        ("thermal", "thermal", Only(0.0)),
    ]
};
const BJT: Table = {
    use Rule::*;
    &[
        ("area", "area", AsIs),
        ("areab", "areab", AsIs),
        ("areac", "areac", AsIs),
        ("icvbe", "icvbe", AsIs),
        ("icvce", "icvce", AsIs),
        ("off", "off", AsIs),
        ("temp", "temp", AsIs),
        ("dtemp", "dtemp", AsIs),
    ]
};
const VDMOS: Table = {
    use Rule::*;
    &[
        ("icvds", "icvds", AsIs),
        ("icvgs", "icvgs", AsIs),
        ("off", "off", AsIs),
        ("temp", "temp", AsIs),
        ("dtemp", "dtemp", AsIs),
    ]
};

const MOSFET: Table = {
    use Rule::*;
    &[
        ("l", "l", Length),
        ("w", "w", Length),
        ("ad", "ad", Area),
        ("as", "as", Area),
        ("pd", "pd", Length),
        ("ps", "ps", Length),
        ("nrd", "nrd", AsIs),
        ("nrs", "nrs", AsIs),
        ("nf", "nf", AsIs),
        ("sa", "sa", Length),
        ("sb", "sb", Length),
        ("sd", "sd", Length),
        ("delvto", "delvto", AsIs),
        ("delvt0", "delvto", AsIs),
        ("mulu0", "mulu0", AsIs),
        ("icvds", "icvds", AsIs),
        ("icvgs", "icvgs", AsIs),
        ("icvbs", "icvbs", AsIs),
        ("off", "off", AsIs),
        ("temp", "temp", AsIs),
        ("dtemp", "dtemp", AsIs),
        ("wnflag", "wnflag", AsIs),
        ("sc", "sc", Length),
        ("sca", "sca", AsIs),
        ("scb", "scb", AsIs),
        ("scc", "scc", AsIs),
        ("min", "min", AsIs),
        ("geomod", "geomod", AsIs),
        ("rgeomod", "rgeomod", AsIs),
        // A length, but `.option scale` has no influence on it in ngspice either.
        ("xgw", "xgw", AsIs),
        ("ngcon", "ngcon", AsIs),
        ("geo", "geo", Only(0.0)),
        ("trnqsmod", "trnqsmod", Only(0.0)),
        ("acnqsmod", "acnqsmod", Only(0.0)),
        ("nqsmod", "nqsmod", Only(0.0)),
    ]
};

const PSP103: Table = {
    use Rule::*;
    &[
        ("l", "l", AsIs),
        ("w", "w", AsIs),
        ("sa", "sa", AsIs),
        ("sb", "sb", AsIs),
        ("sd", "sd", AsIs),
        ("sca", "sca", AsIs),
        ("scb", "scb", AsIs),
        ("scc", "scc", AsIs),
        ("sc", "sc", AsIs),
        ("nf", "nf", AsIs),
        ("ngcon", "ngcon", AsIs),
        ("xgw", "xgw", AsIs),
        ("nrs", "nrs", AsIs),
        ("nrd", "nrd", AsIs),
        ("jw", "jw", AsIs),
        ("delvto", "delvto", AsIs),
        ("delvt0", "delvto", AsIs),
        ("factuo", "factuo", AsIs),
        ("delvtoedge", "delvtoedge", AsIs),
        ("factuoedge", "factuoedge", AsIs),
        ("absource", "absource", AsIs),
        ("lssource", "lssource", AsIs),
        ("lgsource", "lgsource", AsIs),
        ("abdrain", "abdrain", AsIs),
        ("lsdrain", "lsdrain", AsIs),
        ("lgdrain", "lgdrain", AsIs),
        ("as", "as", AsIs),
        ("ps", "ps", AsIs),
        ("ad", "ad", AsIs),
        ("pd", "pd", AsIs),
        ("mult", "mult", AsIs),
        ("trise", "trise", AsIs),
        ("dtemp", "trise", AsIs),
        ("dta", "dta", AsIs),
        ("ifactor", "ifactor", AsIs),
        ("cfactor", "cfactor", AsIs),
        ("temp", "temp", AsIs),
        ("off", "off", AsIs),
        ("icvds", "icvds", AsIs),
        ("icvgs", "icvgs", AsIs),
        ("icvbs", "icvbs", AsIs),
    ]
};

/// What a source is asked for by name.
const SOURCE: Table = &[("dc", "dc", Rule::AsIs), ("ac", "ac", Rule::AsIs), ("acmag", "ac", Rule::AsIs), ("acphase", "acphase", Rule::AsIs), ("m", "m", Rule::AsIs)];

/// The parameters of the devices that start with this letter, and the one that is their value.
fn table(letter: char) -> (Table, &'static str) {
    match letter {
        'r' => (RESISTOR, "r"),
        'c' => (CAPACITOR, "c"),
        'l' => (INDUCTOR, "l"),
        'k' => (COUPLING, "k"),
        'v' | 'i' => (SOURCE, "dc"),
        'd' => (DIODE, ""),
        'q' => (BJT, ""),
        'm' => (MOSFET, ""),
        'n' => (PSP103, ""),
        _ => (&[], ""),
    }
}

/// Whether a device with this letter has a value that needs no name, as `1k` of a resistor.
pub(crate) fn has_value(letter: char) -> bool {
    !table(letter).1.is_empty()
}

/// Of several names for one parameter always the same, and nothing for the value of the device:
/// `delvto` for `delvt0`, and an empty name for `resistance`.
pub(crate) fn one_name(letter: char, param: &str) -> &str {
    let (table, value) = table(letter);
    match table.iter().find(|t| t.0 == param).map_or(param, |t| t.1) {
        name if name == value => "",
        name => name,
    }
}

pub(crate) struct Call<'d> {
    pub subckt: u32,
    pub nodes: Vec<NodeRef>,
    pub args: Vec<Pair<'d>>,
    /// The arguments with their names looked up, for each context that this
    /// call has led to. More than one only if the subcircuit uses `.if`.
    pub read: RefCell<Vec<(*const Context<'d>, Rc<Arguments<'d>>)>>,
}

pub(crate) struct Arguments<'d> {
    /// By parameter slot.
    pub given: Rc<[Option<Rc<Formula<'d>>>]>,
    /// Number of copies, unless the subcircuit has a parameter of that name.
    pub m: Option<Rc<Formula<'d>>>,
    pub size: Option<PlainSize>,
}

/// Reads the elements of one context.
pub(crate) struct Builder<'s, 'd> {
    pub scope: &'s Scope<'d>,
    pub ctx: &'s Context<'d>,
    body: Body<'d>,
    /// Many elements share few models.
    models: HashMap<&'d str, Rc<ModelRef<'d>>>,
    /// Identifies the element being read in random functions.
    pub key: u64,
    /// Values for the element being read, instead of those on its line.
    new: Vec<NewValue<'d>>,
}

/// What the letters we do not know stand for in ngspice.
const UNSUPPORTED: &[(char, &str)] = &[
    ('a', "XSPICE code models"),
    ('j', "JFETs"),
    ('o', "lossy transmission lines"),
    ('p', "coupled transmission lines"),
    ('t', "transmission lines"),
    ('u', "distributed RC lines"),
    ('y', "transmission lines"),
    ('z', "MESFETs and HFETs"),
];

pub(crate) fn read<'d>(scope: &Scope<'d>, ctx: &Context<'d>, globals: &Rc<HashMap<&'d str, u32>>) -> Res<'d, Body<'d>> {
    let body = Body { nodes: Vec::new(), index: HashMap::new(), globals: globals.clone(), elements: Vec::new() };
    let mut b = Builder { scope, ctx, body, models: HashMap::new(), key: 0, new: Vec::new() };
    if let Some(s) = ctx.subckt {
        for p in &s.ports {
            let name = scope.index.text(*p);
            b.body.index.insert(name, b.body.nodes.len() as u32);
            b.body.nodes.push(name);
        }
    }
    for line in ctx.blocks.iter().flat_map(|b| &b.elements) {
        let line = scope.index.text(*line);
        let e = b.element(line).map_err(|mut f| {
            let word = line.split(is_separator).next().unwrap_or("");
            if let Some(card) = card_without_dot(word) {
                f.message += &format!(" (is this '{card}' without its dot?)");
            }
            f
        })?;
        b.body.elements.push(e);
    }
    Ok(b.body)
}

/// Reads an element of `body` again, for the one instance in which these values take the place of
/// what its line says.
pub(crate) fn read_again<'d>(
    scope: &Scope<'d>,
    ctx: &Context<'d>,
    body: &Body<'d>,
    e: &Element<'d>,
    new: Vec<NewValue<'d>>,
) -> Res<'d, Element<'d>> {
    let (nodes, index, globals) = (body.nodes.clone(), body.index.clone(), body.globals.clone());
    let body = Body { nodes, index, globals, elements: Vec::new() };
    let mut b = Builder { scope, ctx, body, models: HashMap::new(), key: 0, new };
    let element = b.element(e.line)?;
    let Some(left) = b.new.iter().find(|n| !n.taken.get()) else { return Ok(element) };
    let message = match left.param {
        "" => format!("'{}' is not given by a value that could be replaced", e.name),
        param => {
            let known = table(e.name.chars().next().unwrap_or(' ')).0.iter().map(|t| t.0);
            format!("'{}' has no parameter '{param}'{}", e.name, did_you_mean(param, known))
        }
    };
    fault(e.line, message)
}

impl<'d> Builder<'_, 'd> {
    fn element(&mut self, line: &'d str) -> Res<'d, Element<'d>> {
        let letter = line.chars().next().unwrap_or(' ');
        // `table {x} = (x1, y1) ...` does not follow the usual pattern.
        if matches!(letter, 'e' | 'g' | 'f' | 'h') {
            if let Some(e) = self.table_source(line)? {
                return Ok(e);
            }
        }
        let mut card = Card::new(line)?;
        let Some(&name) = card.words.first() else {
            return fault(line, format!("expected an element, not '{}'", brief(line)));
        };
        for (k, p) in card.pairs.iter().enumerate() {
            if card.pairs[..k].iter().any(|q| q.name == p.name) {
                self.scope.warn(p.name, format!("'{}' is given more than once for '{name}': the last value counts", p.name));
            }
        }
        self.key = random::key(ELEMENT, name);
        let form = match letter {
            'r' => self.resistor(&mut card)?,
            'c' => self.capacitor(&mut card)?,
            'l' => self.inductor(&mut card)?,
            'k' => self.coupling(&mut card)?,
            'v' | 'i' => self.source(&mut card, letter)?,
            'e' | 'g' | 'f' | 'h' => self.controlled(&mut card, letter)?,
            'b' => self.behavioral(&mut card)?,
            'd' => self.diode(&mut card)?,
            'q' => self.bjt(&mut card)?,
            'm' => self.mosfet(&mut card)?,
            'n' => self.verilog_a(&mut card)?,
            's' | 'w' => self.switch(&mut card, letter)?,
            'x' => self.call(&mut card)?,
            _ => {
                let what = UNSUPPORTED.iter().find(|u| u.0 == letter);
                let why = what.map_or("no element starts with this character".into(), |u| format!("{} are not supported", u.1));
                return fault(name, format!("'{name}': {why}"));
            }
        };
        Ok(Element { name, line, form })
    }

    /// An `N` element, which ngspice hands to a compiled Verilog-A model. Here it takes the
    /// built-in `psp103va`. Any other model is looked up first, so that the message names it and
    /// the subcircuit of the kit around it.
    fn verilog_a(&mut self, card: &mut Card<'d>) -> Res<'d, Form<'d>> {
        let name = card.words[0];
        let off = card.take_flag("off");
        let where_ = self.scope.in_subckt(self.ctx);
        let model_at = if card.words.get(5).is_some_and(|w| self.scope.is_model(self.ctx, w)) {
            Some(5)
        } else if card.words.len() >= 4 {
            Some(card.words.len() - 1)
        } else if card.words.len() == 3 && self.scope.is_model(self.ctx, card.words[2]) {
            Some(2)
        } else {
            None
        };
        if let Some(at) = model_at {
            let model_name = card.words[at];
            let found = self.scope.find_model(self.ctx, model_name, &[])?;
            if found.kind == ModelKind::Psp103va {
                if at != 5 {
                    let has = at.saturating_sub(1);
                    return fault(card.text, format!("'{name}' needs 4 nodes, but has {has}"));
                }
                if let Some(&extra) = card.words.get(at + 1) {
                    return self.unexpected(card, extra);
                }
                let mut out = Simple::new(Kind::Mosfet, self.nodes(card, 4)?);
                out.model = Some(self.model(model_name, &[ModelKind::Psp103va])?);
                if off {
                    out.params.push(Value {
                        name: "off",
                        rule: Rule::AsIs,
                        formula: Formula::number("off", 1.0),
                    });
                }
                self.initial(card, &["icvds", "icvgs", "icvbs"], &mut out)?;
                self.params(card, PSP103, &mut out)?;
                return Ok(Form::Simple(out));
            }
            let what = describe(found.kind);
            return fault(
                model_name,
                format!("'{name}': an N element takes a model of type psp103va, and '{model_name}'{where_} describes {what}"),
            );
        }
        fault(name, format!("'{name}' needs 4 nodes and a model of type psp103va{where_}"))
    }

    /// An expression that belongs to the element being read.
    pub fn formula(&self, text: &'d str, param: &str) -> Res<'d, Rc<Formula<'d>>> {
        self.scope.formula(self.ctx, text, random::key(self.key, param))
    }

    /// The number that takes the place of what the line gives for `param`, an empty name for the
    /// value itself.
    fn new_value(&self, param: &str) -> Option<&'d str> {
        let new = self.new.iter().rfind(|n| n.param == param)?;
        new.taken.set(true);
        Some(new.text)
    }

    pub fn node(&mut self, name: &'d str) -> Res<'d, NodeRef> {
        if let Some(n) = self.body.find(name) {
            return Ok(n);
        }
        if name.starts_with(['\'', '"', '{', '}']) {
            return fault(name, format!("expected the name of a node, not {name}"));
        }
        let k = self.body.nodes.len() as u32;
        self.body.nodes.push(name);
        self.body.index.insert(name, k);
        Ok(NodeRef::Local(k))
    }

    /// The nodes in the `count` words after the name.
    fn nodes(&mut self, card: &Card<'d>, count: usize) -> Res<'d, Vec<NodeRef>> {
        if card.words.len() < 1 + count {
            let has = card.words.len() - 1;
            return fault(card.text, format!("'{}' needs {count} nodes, but has {has}", card.words[0]));
        }
        card.words[1..1 + count].iter().map(|n| self.node(n)).collect()
    }

    fn model(&mut self, name: &'d str, wanted: &[ModelKind]) -> Res<'d, Rc<ModelRef<'d>>> {
        if let Some(m) = self.models.get(name).filter(|m| wanted.contains(&m.kind)) {
            return Ok(m.clone());
        }
        let m = Rc::new(self.scope.find_model(self.ctx, name, wanted)?);
        self.models.insert(name, m.clone());
        Ok(m)
    }

    fn unexpected<T>(&self, card: &Card<'d>, word: &'d str) -> Res<'d, T> {
        fault(word, format!("unexpected '{word}' in the description of '{}'", card.words[0]))
    }

    /// Reads the remaining `name=value` pairs.
    fn params(&self, card: &mut Card<'d>, table: Table, out: &mut Simple<'d>) -> Res<'d, ()> {
        let element = card.words[0];
        for pair in std::mem::take(&mut card.pairs) {
            // tc=1m,2u
            if let ("tc", [second]) = (pair.name, pair.more.as_slice()) {
                out.params.push(Value { name: "tc1", rule: Rule::AsIs, formula: self.formula(pair.value, "tc1")? });
                out.params.push(Value { name: "tc2", rule: Rule::AsIs, formula: self.formula(second, "tc2")? });
                continue;
            }
            if let Some(word) = pair.more.first() {
                return self.unexpected(card, word);
            }
            if pair.name == "m" {
                out.m = Some(self.formula(pair.value, "m")?);
                continue;
            }
            let Some(&(_, name, rule)) = table.iter().find(|t| t.0 == pair.name) else {
                let hint = did_you_mean(pair.name, table.iter().map(|t| t.0));
                return fault(pair.name, format!("'{element}' has no parameter '{}'{hint}", pair.name));
            };
            out.params.push(Value { name, rule, formula: self.formula(pair.value, name)? });
        }
        // All that the line says has been read by now, whether it had a name or not.
        for new in self.new.iter().filter(|n| !n.taken.get()) {
            let own = || out.params.iter().find(|v| v.name == new.param).map(|v| (v.name, v.rule));
            if new.param == "m" {
                out.m = Some(self.formula(new.text, "m")?);
            } else if let Some((name, rule)) = table.iter().find(|t| t.0 == new.param).map(|t| (t.1, t.2)).or_else(own) {
                out.params.retain(|v| v.name != name);
                out.params.push(Value { name, rule, formula: self.formula(new.text, name)? });
            } else {
                continue;
            }
            new.taken.set(true);
        }
        Ok(())
    }

    /// Reads `ic=a,b,c` as separate parameters.
    fn initial(&self, card: &mut Card<'d>, names: &[&'static str], out: &mut Simple<'d>) -> Res<'d, ()> {
        if let Some(ic) = card.take("ic") {
            let values: Vec<&'d str> = std::iter::once(ic.value).chain(ic.more).collect();
            if values.len() > names.len() {
                return self.unexpected(card, values[names.len()]);
            }
            for (name, text) in names.iter().zip(values) {
                out.params.push(Value { name, rule: Rule::AsIs, formula: self.formula(text, name)? });
            }
        }
        Ok(())
    }

    /// The flag `off` and one more word, the area.
    fn off_and_area(&self, card: &mut Card<'d>, first: usize, out: &mut Simple<'d>) -> Res<'d, ()> {
        if card.take_flag("off") {
            out.params.push(Value { name: "off", rule: Rule::AsIs, formula: Formula::number("off", 1.0) });
        }
        if let Some(area) = card.words.get(first) {
            out.params.push(Value { name: "area", rule: Rule::AsIs, formula: self.formula(area, "area")? });
        }
        match card.words.get(first + 1) {
            Some(word) => self.unexpected(card, word),
            None => Ok(()),
        }
    }

    /// Splits the words after the nodes of a resistor or a capacitor into the
    /// value and the model, which may come in any order.
    fn value_and_model(&mut self, card: &Card<'d>, wanted: ModelKind) -> Res<'d, (Option<&'d str>, Option<Rc<ModelRef<'d>>>)> {
        let (mut value, mut model) = (None, None);
        for &word in card.words.get(3..).unwrap_or(&[]) {
            if model.is_none() && self.scope.is_model(self.ctx, word) {
                model = Some(self.model(word, &[wanted])?);
            } else if value.is_none() {
                value = Some(word);
            } else {
                return self.unexpected(card, word);
            }
        }
        Ok((value, model))
    }

    /// The value for one of `names`, given with or without the name.
    fn main_value(&self, card: &mut Card<'d>, positional: Option<&'d str>, names: &[&str]) -> Res<'d, Option<&'d str>> {
        let mut value = positional;
        for name in names {
            if let Some(pair) = card.take(name) {
                if let Some(word) = pair.more.first() {
                    return self.unexpected(card, word);
                }
                if value.is_some() {
                    return fault(pair.name, format!("'{}' is given two values", card.words[0]));
                }
                value = Some(pair.value);
            }
        }
        Ok(self.new_value("").or(value))
    }

    /// The value as an expression. A plain word that is neither a model nor a
    /// parameter is most likely a mistyped model.
    fn value(&self, card: &Card<'d>, text: &'d str, what: &str) -> Res<'d, Rc<Formula<'d>>> {
        let key = random::key(self.key, what);
        self.scope.number_or_behavior(self.ctx, text, key).map_err(|mut f| {
            if f.at == text && card.words.contains(&text) && f.message.starts_with("unknown parameter") {
                let models = self.ctx.visible().flat_map(|(_, b)| b.models.keys().map(|k| &**k));
                let hint = did_you_mean(text, models);
                let where_ = self.scope.in_subckt(self.ctx);
                f.message = format!("'{text}' is neither a value, nor a parameter, nor a model{where_}{hint}");
            }
            f
        })
    }

    /// The name of the value may just have been misspelt.
    fn no_value<T>(&self, card: &mut Card<'d>, table: Table) -> Res<'d, T> {
        self.params(card, table, &mut Simple::new(Kind::Resistor, Vec::new()))?;
        fault(card.text, format!("'{}' has no value", card.words[0]))
    }

    fn resistor(&mut self, card: &mut Card<'d>) -> Res<'d, Form<'d>> {
        let nodes = self.nodes(card, 2)?;
        second_coefficient(card);
        let (value, model) = self.value_and_model(card, ModelKind::R)?;
        let value = self.main_value(card, value, &["r", "resistance"])?;
        if value.is_none() && model.is_none() {
            return self.no_value(card, RESISTOR);
        }
        let mut out = Simple::new(Kind::Resistor, nodes);
        if let Some(text) = value {
            let formula = self.value(card, text, "r")?;
            if formula.live {
                return self.live(card, Gives::Resistance, formula, model);
            }
            out.params.push(Value { name: "r", rule: Rule::AsIs, formula });
        }
        out.model = model;
        self.params(card, RESISTOR, &mut out)?;
        Ok(Form::Simple(out))
    }

    fn capacitor(&mut self, card: &mut Card<'d>) -> Res<'d, Form<'d>> {
        let nodes = self.nodes(card, 2)?;
        if let Some(charge) = card.take("q") {
            if let Some(word) = card.words.get(3).or(charge.more.first()) {
                return self.unexpected(card, word);
            }
            let formula = self.scope.behavior(self.ctx, charge.value, random::key(self.key, "q"))?;
            return self.live(card, Gives::Charge, formula, None);
        }
        let (value, model) = self.value_and_model(card, ModelKind::C)?;
        let value = self.main_value(card, value, &["c", "cap", "capacitance"])?;
        if value.is_none() && model.is_none() {
            return self.no_value(card, CAPACITOR);
        }
        let mut out = Simple::new(Kind::Capacitor, nodes);
        if let Some(text) = value {
            let formula = self.value(card, text, "c")?;
            if formula.live {
                return self.live(card, Gives::Capacitance, formula, model);
            }
            out.params.push(Value { name: "c", rule: Rule::AsIs, formula });
        }
        out.model = model;
        self.params(card, CAPACITOR, &mut out)?;
        Ok(Form::Simple(out))
    }

    /// A resistor or a capacitor whose value depends on voltages.
    fn live(
        &mut self,
        card: &mut Card<'d>,
        gives: Gives,
        formula: Rc<Formula<'d>>,
        model: Option<Rc<ModelRef<'d>>>,
    ) -> Res<'d, Form<'d>> {
        let name = card.words[0];
        let mut out = Simple::new(Kind::Resistor, Vec::new());
        self.params(card, if gives == Gives::Resistance { RESISTOR } else { CAPACITOR }, &mut out)?;
        let mut live = Live::new(gives, [self.node(card.words[1])?, self.node(card.words[2])?], formula);
        (live.m, live.model) = (out.m, model);
        for p in out.params {
            match p.name {
                "tc1" => live.tc1 = Some(p.formula),
                "tc2" => live.tc2 = Some(p.formula),
                "tce" => live.tce = Some(p.formula),
                "temp" => live.temp = Some(p.formula),
                "dtemp" => live.dtemp = Some(p.formula),
                "noisy" => live.noisy = Some(p.formula),
                // For flicker noise.
                "l" => live.l = Some(p.formula),
                "w" => live.w = Some(p.formula),
                "bv_max" => {}
                "scale" if gives == Gives::Capacitance => live.scale = Some(p.formula),
                "scale" if p.formula.constant() == Some(1.0) => {}
                other => return fault(p.formula.text, format!("'{name}' depends on voltages, so '{other}' is not supported")),
            }
        }
        Ok(Form::Live(live))
    }

    fn inductor(&mut self, card: &mut Card<'d>) -> Res<'d, Form<'d>> {
        let mut out = Simple::new(Kind::Inductor, self.nodes(card, 2)?);
        if let Some(word) = card.words.get(4) {
            return self.unexpected(card, word);
        }
        let positional = card.words.get(3).copied();
        if let Some(word) = positional.filter(|w| self.scope.is_model(self.ctx, w)) {
            return fault(word, "models for inductors are not supported");
        }
        let Some(text) = self.main_value(card, positional, &["l", "ind", "inductance"])? else {
            return self.no_value(card, INDUCTOR);
        };
        out.params.push(Value { name: "l", rule: Rule::AsIs, formula: self.formula(text, "l")? });
        self.params(card, INDUCTOR, &mut out)?;
        Ok(Form::Simple(out))
    }

    fn coupling(&mut self, card: &mut Card<'d>) -> Res<'d, Form<'d>> {
        let mut out = Simple::new(Kind::Mutual, Vec::new());
        let k = match card.take("k") {
            Some(pair) => pair.value,
            None if card.words.len() > 3 => card.words.pop().expect("more than three words"),
            None => return fault(card.text, format!("'{}' needs two inductors and a coupling factor", card.words[0])),
        };
        if card.words.len() < 3 {
            return fault(card.text, format!("'{}' needs at least two inductors", card.words[0]));
        }
        let k = self.new_value("").unwrap_or(k);
        out.params.push(Value { name: "k", rule: Rule::AsIs, formula: self.formula(k, "k")? });
        out.controls = card.words[1..].to_vec();
        self.params(card, &[], &mut out)?;
        Ok(Form::Simple(out))
    }

    fn source(&mut self, card: &mut Card<'d>, letter: char) -> Res<'d, Form<'d>> {
        let kind = if letter == 'v' { Kind::VSource } else { Kind::ISource };
        let mut out = Simple::new(kind, self.nodes(card, 2)?);
        if let Some(m) = card.take("m") {
            out.m = Some(self.formula(m.value, "m")?);
        }
        let mut source = SourceForm::read(self, card)?;
        if let Some(text) = self.new_value("m") {
            out.m = Some(self.formula(text, "m")?);
        }
        if let Some(text) = self.new_value("") {
            source.set_value(self.formula(text, "dc")?);
        }
        if let Some(text) = self.new_value("ac") {
            source.set_magnitude(self.formula(text, "ac")?);
        }
        if let Some(text) = self.new_value("acphase") {
            source.set_phase(self.formula(text, "acphase")?);
        }
        out.source = Some(source);
        Ok(Form::Simple(out))
    }

    fn controlled(&mut self, card: &mut Card<'d>, letter: char) -> Res<'d, Form<'d>> {
        let nodes = self.nodes(card, 2)?;
        let gives = if matches!(letter, 'e' | 'h') { Gives::Voltage } else { Gives::Current };
        let by_voltage = matches!(letter, 'e' | 'g');

        // An expression
        let names: &[&str] = match letter {
            'e' => &["value", "vol", "volts", "voltage"],
            'g' => &["value", "cur", "current", "i"],
            _ => &[],
        };
        let mut expression = None;
        for name in names {
            if let Some(pair) = card.take(name) {
                if let Some(word) = pair.more.first().or(card.words.get(3)) {
                    return self.unexpected(card, word);
                }
                expression = Some(pair.value);
            }
        }
        if expression.is_none() && by_voltage && card.words.get(3) == Some(&"value") {
            match card.words.get(4) {
                Some(text) if card.words.len() == 5 => expression = Some(text),
                _ => return fault(card.words[3], "expected one expression after 'value'"),
            }
        }
        if let Some(text) = expression {
            let formula = self.scope.behavior(self.ctx, text, random::key(self.key, "value"))?;
            return self.expression(card, gives, [nodes[0], nodes[1]], formula);
        }

        // A polynomial
        if card.words.get(3) == Some(&"poly") {
            let Some(n) = card.words.get(4).and_then(|w| w.parse::<usize>().ok()).filter(|n| (1..=100).contains(n)) else {
                return fault(card.words[3], "expected the number of inputs after 'poly', as in poly(2)");
            };
            let inputs = if by_voltage { 2 * n } else { n };
            let Some((inputs, coefficients)) = card.words[5..].split_at_checked(inputs).filter(|s| !s.1.is_empty()) else {
                return fault(card.text, format!("poly({n}) needs {inputs} names and at least one coefficient"));
            };
            let coefficients = coefficients.iter().map(|c| self.formula(c, "poly")).collect::<Res<'d, Vec<_>>>()?;
            if by_voltage {
                // The nodes exist even if nothing else is connected to them.
                inputs.iter().try_for_each(|n| self.node(n).map(|_| ()))?;
            }
            let formula = behavior::polynomial(card.text, inputs, by_voltage, &coefficients)?;
            return self.expression(card, gives, [nodes[0], nodes[1]], formula);
        }

        // A plain gain
        let inputs = if by_voltage { 2 } else { 1 };
        let keyword = match letter {
            'e' => "vcvs",
            'g' => "vccs",
            'f' => "cccs",
            _ => "ccvs",
        };
        let gain = card.take("gain");
        let expected = 3 + inputs + gain.is_none() as usize;
        controlled::check_words(card, expected)?;
        if card.words.len() == expected + 1 && card.words[3] == keyword {
            card.words.remove(3);
        }
        if gain.is_none() && card.words.len() > expected {
            // SPICE2 needs no 'poly' for a single input.
            self.scope.warn(card.words[expected], format!("'{}' has several coefficients: read as poly(1), as in ngspice", card.words[0]));
            let coefficients = card.words[expected - 1..].iter().map(|c| self.formula(c, "poly")).collect::<Res<'d, Vec<_>>>()?;
            if by_voltage {
                card.words[3..5].iter().try_for_each(|n| self.node(n).map(|_| ()))?;
            }
            let formula = behavior::polynomial(card.text, &card.words[3..expected - 1], by_voltage, &coefficients)?;
            return self.expression(card, gives, [nodes[0], nodes[1]], formula);
        }
        if card.words.len() != expected {
            let form = if by_voltage { "two controlling nodes and a gain" } else { "a voltage source and a gain" };
            return fault(card.text, format!("'{}' needs two nodes, {form}", card.words[0]));
        }
        let kind = match letter {
            'e' => Kind::Vcvs,
            'g' => Kind::Vccs,
            'f' => Kind::Cccs,
            _ => Kind::Ccvs,
        };
        let mut out = Simple::new(kind, nodes);
        if by_voltage {
            out.nodes.extend([self.node(card.words[3])?, self.node(card.words[4])?]);
        } else {
            out.controls = vec![card.words[3]];
        }
        let text = gain.map_or_else(|| card.words[3 + inputs], |pair| pair.value);
        out.params.push(Value { name: "gain", rule: Rule::AsIs, formula: self.formula(text, "gain")? });
        self.params(card, &[], &mut out)?;
        Ok(Form::Simple(out))
    }

    /// Finishes a source described by an expression.
    fn expression(&mut self, card: &mut Card<'d>, gives: Gives, nodes: [NodeRef; 2], formula: Rc<Formula<'d>>) -> Res<'d, Form<'d>> {
        const KNOWN: Table = {
            use Rule::*;
            &[
                ("tc1", "tc1", AsIs),
                ("tc2", "tc2", AsIs),
                ("temp", "temp", AsIs),
                ("dtemp", "dtemp", AsIs),
                ("reciproctc", "reciproctc", Only(0.0)),
                ("reciprocm", "reciprocm", Only(0.0)),
                ("noisy", "noisy", AsIs),
            ]
        };
        let mut out = Simple::new(Kind::BehavioralI, Vec::new());
        self.params(card, KNOWN, &mut out)?;
        let mut live = Live::new(gives, nodes, formula);
        live.m = out.m;
        for p in out.params {
            match p.name {
                "tc1" => live.tc1 = Some(p.formula),
                "tc2" => live.tc2 = Some(p.formula),
                "temp" => live.temp = Some(p.formula),
                "dtemp" => live.dtemp = Some(p.formula),
                "noisy" => live.noisy = Some(p.formula),
                _ if p.formula.constant() == Some(0.0) => {}
                other => return fault(p.formula.text, format!("'{other}' is not supported")),
            }
        }
        Ok(Form::Live(live))
    }

    fn behavioral(&mut self, card: &mut Card<'d>) -> Res<'d, Form<'d>> {
        let nodes = self.nodes(card, 2)?;
        if let Some(word) = card.words.get(3) {
            return self.unexpected(card, word);
        }
        let (gives, pair) = match (card.take("v"), card.take("i")) {
            (Some(v), None) => (Gives::Voltage, v),
            (None, Some(i)) => (Gives::Current, i),
            _ => return fault(card.text, format!("'{}' needs either v=... or i=...", card.words[0])),
        };
        if let Some(word) = pair.more.first() {
            return self.unexpected(card, word);
        }
        let formula = self.scope.behavior(self.ctx, pair.value, random::key(self.key, pair.name))?;
        self.expression(card, gives, [nodes[0], nodes[1]], formula)
    }

    /// `e1 p n table {x} = (x1, y1) (x2, y2) ...`, or with two nodes in place of
    /// `x`, `e1 p n a b table = (x1, y1) ...`.
    fn table_source(&mut self, line: &'d str) -> Res<'d, Option<Element<'d>>> {
        // The first words, without looking at the rest.
        let b = line.as_bytes();
        let separator = |c: u8| is_blank(c) || matches!(c, b',' | b'(' | b')');
        let mut words = [""; 6];
        let mut ends = [0; 6];
        let mut at = 0;
        for (w, end) in words.iter_mut().zip(&mut ends) {
            while at < b.len() && separator(b[at]) {
                at += 1;
            }
            let from = at;
            while at < b.len() && !separator(b[at]) && !matches!(b[at], b'=' | b'{' | b'\'' | b'"') {
                at += 1;
            }
            *w = &line[from..at];
            *end = at;
        }
        let name = words[0];
        if let Some(e) = self.laplace_source(line, words, ends)? {
            return Ok(Some(e));
        }
        controlled::check_form(line, name, words[3], ends[3])?;
        let between_nodes = words[5] == "table" && words[3] != "table";
        if !name.starts_with(['e', 'g']) || !(between_nodes || words[3] == "table") {
            return Ok(None);
        }
        self.key = random::key(ELEMENT, name);
        let nodes = [self.node(words[1])?, self.node(words[2])?];

        let skip_equals = |at: usize| match skip_blanks(line, at) {
            at if b.get(at) == Some(&b'=') => skip_blanks(line, at + 1),
            at => at,
        };
        let start = skip_equals(ends[if between_nodes { 5 } else { 3 }]);
        let (x, mut at) = if between_nodes {
            let inputs = [words[3], words[4]];
            inputs.iter().try_for_each(|n| self.node(n).map(|_| ()))?;
            (behavior::polynomial(line, &inputs, true, &[Formula::number("", 1.0)])?, start)
        } else {
            self.table_input(line, words[3], start)?
        };
        at = skip_equals(at);
        // All points may stand in one pair of braces.
        let braces = if b.get(at) == Some(&b'{') { skip_group(line, at) } else { None };
        let group = braces.filter(|&end| line[at..end].contains(','));
        let closing = group.map_or(b.len(), |end| end - 1);
        at += group.is_some() as usize;

        let mut points = Vec::new();
        let mut m = None;
        loop {
            while at < b.len() && (separator(b[at]) || at == closing) {
                at += 1;
            }
            if at == b.len() {
                break;
            }
            let word = at + b[at..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == b'_').count();
            let equals = skip_blanks(line, word);
            if word > at && b.get(equals) == Some(&b'=') {
                if &line[at..word] != "m" {
                    return fault(&line[at..word], format!("'{name}' has no parameter '{}'", &line[at..word]));
                }
                let from = skip_blanks(line, equals + 1);
                let to = expr::extent(line, from)?;
                if to == from {
                    return fault(&line[at..word], "expected a value after 'm='");
                }
                m = Some(self.formula(&line[from..to], "m")?);
                at = to;
                continue;
            }
            let end = if matches!(b[at], b'{' | b'\'' | b'"') {
                skip_group(line, at)
            } else {
                (at..b.len()).find(|&k| separator(b[k]) || k == closing).or(Some(b.len()))
            };
            let Some(end) = end else { return fault(&line[at..at + 1], "the bracket or quote is never closed") };
            points.push(self.formula(&line[at..end], "table")?);
            at = end;
        }
        if points.len() < 2 || points.len() % 2 != 0 {
            return fault(if between_nodes { words[5] } else { words[3] }, "a table needs pairs of numbers, as in (0, 0) (1, 5)");
        }
        let formula = behavior::table(line, &x, &points)?;
        let gives = if name.starts_with('e') { Gives::Voltage } else { Gives::Current };
        let mut live = Live::new(gives, nodes, formula);
        live.m = m;
        Ok(Some(Element { name, line, form: Form::Live(live) }))
    }

    /// `e1 p n laplace {x} = {H}`, or with two nodes in place of `x`, `e1 p n a b laplace=H`.
    /// `words` are the first ones of the line, and `ends` says where they end.
    fn laplace_source(&mut self, line: &'d str, words: [&'d str; 6], ends: [usize; 6]) -> Res<'d, Option<Element<'d>>> {
        let (b, name) = (line.as_bytes(), words[0]);
        let next = |k: usize| b.get(skip_blanks(line, ends[k])).copied().unwrap_or(b' ');
        let says_so = |k: usize| words[k] == "laplace" && matches!(next(k), b'=' | b'{' | b'\'' | b'"' | b'(');
        // Coefficients after the inputs are HSPICE's form.
        let between_nodes = says_so(5) && words[3] != "laplace";
        if !name.starts_with(['e', 'g']) || !(between_nodes || says_so(3)) {
            return Ok(None);
        }
        const EXAMPLE: &str = "as in laplace {v(in)} = {1/(1+s*1m)}";
        self.key = random::key(ELEMENT, name);
        let nodes = [self.node(words[1])?, self.node(words[2])?];
        let skip_equals = |at: usize| match skip_blanks(line, at) {
            at if b.get(at) == Some(&b'=') => skip_blanks(line, at + 1),
            at => at,
        };
        let (keyword, start) = if between_nodes { (words[5], skip_equals(ends[5])) } else { (words[3], skip_equals(ends[3])) };
        let (x, at) = if between_nodes {
            let inputs = [words[3], words[4]];
            inputs.iter().try_for_each(|n| self.node(n).map(|_| ()))?;
            (behavior::between(line, inputs), start)
        } else {
            let end = matches!(b.get(start), Some(b'{' | b'\'' | b'"' | b'(')).then(|| skip_group(line, start)).flatten();
            let Some(end) = end else {
                return fault(keyword, format!("'{name}': expected an expression after 'laplace', {EXAMPLE}"));
            };
            let x = self.scope.behavior(self.ctx, &line[start..end], random::key(self.key, "laplace"))?;
            (x, skip_equals(end))
        };
        let end = expr::extent(line, at)?;
        if end == at {
            return fault(keyword, format!("'{name}': expected a transfer function, {EXAMPLE}"));
        }
        let transfer = self.scope.transfer(self.ctx, &line[at..end], random::key(self.key, "s"))?;
        let mut m = None;
        let mut at = skip_blanks(line, end);
        while at < b.len() {
            let word = at + b[at..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == b'_').count();
            let from = skip_equals(word);
            if word == at || b.get(skip_blanks(line, word)) != Some(&b'=') {
                let end = (at..b.len()).find(|&k| is_blank(b[k])).unwrap_or(b.len());
                return fault(&line[at..end], format!("unexpected '{}' after the transfer function of '{name}'", &line[at..end]));
            }
            let param = &line[at..word];
            if param != "m" {
                return fault(param, format!("'{name}' has no parameter '{param}'"));
            }
            let to = expr::extent(line, from)?;
            if to == from {
                return fault(param, "expected a value after 'm='");
            }
            m = Some(self.formula(&line[from..to], "m")?);
            at = skip_blanks(line, to);
        }
        let gives = if name.starts_with('e') { Gives::Voltage } else { Gives::Current };
        let mut live = Live::new(gives, nodes, x);
        (live.transfer, live.m) = (Some(transfer), m);
        Ok(Some(Element { name, line, form: Form::Live(live) }))
    }

    /// The expression after `table`, and where it ends.
    fn table_input(&self, line: &'d str, keyword: &'d str, start: usize) -> Res<'d, (Rc<Formula<'d>>, usize)> {
        let b = line.as_bytes();
        let grouped = matches!(b.get(start), Some(b'{' | b'\'' | b'"' | b'('));
        let end = if grouped { skip_group(line, start) } else { expr::extent(line, start).ok() };
        let Some(end) = end.filter(|&e| e > start) else {
            return fault(keyword, "expected an expression after 'table', as in table {v(a)} = (0, 0) (1, 5)");
        };
        let x = self.scope.behavior(self.ctx, &line[start..end], random::key(self.key, "table"))?;
        Ok((x, end))
    }

    fn diode(&mut self, card: &mut Card<'d>) -> Res<'d, Form<'d>> {
        let mut out = Simple::new(Kind::Diode, self.nodes(card, 2)?);
        out.model = Some(self.model_word(card, 3, &[ModelKind::D])?);
        self.off_and_area(card, 4, &mut out)?;
        self.params(card, DIODE, &mut out)?;
        Ok(Form::Simple(out))
    }

    fn model_word(&mut self, card: &Card<'d>, at: usize, wanted: &[ModelKind]) -> Res<'d, Rc<ModelRef<'d>>> {
        match card.words.get(at) {
            Some(name) => self.model(name, wanted),
            None => fault(card.text, format!("'{}' has no model", card.words[0])),
        }
    }

    fn bjt(&mut self, card: &mut Card<'d>) -> Res<'d, Form<'d>> {
        const KINDS: &[ModelKind] = &[ModelKind::Npn, ModelKind::Pnp];
        // Three nodes, perhaps the substrate, perhaps a thermal node, then the
        // model: only the model's name tells them apart.
        let found = (4..=6).find(|&k| card.words.get(k).is_some_and(|w| self.scope.is_model(self.ctx, w)));
        let at = match found {
            Some(at) => at,
            None => {
                // Complain about the word that looks most like a model.
                let last = card.words.len().min(6) - 1;
                let guess = (4..=last).rev().find(|&k| card.words[k] != "off" && card.words[k].parse::<f64>().is_err());
                return match guess {
                    Some(k) => self.model(card.words[k], KINDS).and_then(|_| self.unexpected(card, card.words[k])),
                    None => fault(card.text, format!("'{}' needs a collector, a base, an emitter and a model", card.words[0])),
                };
            }
        };
        let mut nodes = self.nodes(card, at - 1)?;
        nodes.resize(nodes.len().max(4), NodeRef::Ground);
        let mut out = Simple::new(Kind::Bjt, nodes);
        out.model = Some(self.model(card.words[at], KINDS)?);
        self.off_and_area(card, at + 1, &mut out)?;
        self.initial(card, &["icvbe", "icvce"], &mut out)?;
        self.params(card, BJT, &mut out)?;
        Ok(Form::Simple(out))
    }

    /// A power transistor of ngspice: drain, gate and source, and a model of type `vdmos` as word
    /// number `at`. A fourth node is a body, which such a transistor has at its source: ngspice reads
    /// it and connects nothing there. Two more nodes are those of its temperatures.
    fn vdmos(&mut self, card: &mut Card<'d>, at: usize) -> Res<'d, Form<'d>> {
        let name = card.words[0];
        if card.take_flag("thermal") || card.take("thermal").is_some() || at == 6 {
            let what = "self-heating of a VDMOS (the flag 'thermal' and the nodes of junction and case) is not supported";
            return fault(card.text, format!("'{name}': {what}"));
        }
        let mut out = Simple::new(Kind::Mosfet, self.nodes(card, 3)?);
        out.model = Some(self.model_word(card, at, &[ModelKind::VdmosN, ModelKind::VdmosP])?);
        if at == 5 && card.words[4] != card.words[3] {
            let body = card.words[4];
            self.scope.warn(body, format!("'{name}' is a VDMOS, whose body is at its source: '{body}' is not connected to it, as in ngspice"));
        }
        if card.take_flag("off") {
            out.params.push(Value { name: "off", rule: Rule::AsIs, formula: Formula::number("off", 1.0) });
        }
        if let Some(word) = card.words.get(at + 1) {
            return self.unexpected(card, word);
        }
        self.initial(card, &["icvds", "icvgs"], &mut out)?;
        self.params(card, VDMOS, &mut out)?;
        Ok(Form::Simple(out))
    }

    fn mosfet(&mut self, card: &mut Card<'d>) -> Res<'d, Form<'d>> {
        const KINDS: &[ModelKind] = &[ModelKind::Nmos, ModelKind::Pmos];
        // As in ngspice, the first word after three nodes that is the name of a model is the model.
        let first = (4..=6).find(|&k| card.words.get(k).is_some_and(|w| self.scope.is_model(self.ctx, w)));
        if let Some(at) = first.filter(|&k| self.scope.is_vdmos(self.ctx, card.words[k])) {
            return self.vdmos(card, at);
        }
        // A power transistor is written with three nodes. Its type is what is missing here.
        if let Some(name) = card.words.get(4).filter(|w| card.words.len() == 5 && self.scope.is_model(self.ctx, w)) {
            self.model(name, KINDS)?;
            return fault(name, format!("'{}' needs a drain, a gate, a source, a bulk and a model", card.words[0]));
        }
        let mut out = Simple::new(Kind::Mosfet, self.nodes(card, 4)?);
        out.model = Some(self.model_word(card, 5, KINDS)?);
        if card.take_flag("off") {
            out.params.push(Value { name: "off", rule: Rule::AsIs, formula: Formula::number("off", 1.0) });
        }
        if let Some(word) = card.words.get(6) {
            return self.unexpected(card, word);
        }
        self.initial(card, &["icvds", "icvgs", "icvbs"], &mut out)?;
        self.params(card, MOSFET, &mut out)?;
        Ok(Form::Simple(out))
    }

    fn switch(&mut self, card: &mut Card<'d>, letter: char) -> Res<'d, Form<'d>> {
        let mut out;
        let at = if letter == 's' {
            out = Simple::new(Kind::Switch, self.nodes(card, 4)?);
            out.model = Some(self.model_word(card, 5, &[ModelKind::Sw, ModelKind::Vswitch])?);
            5
        } else {
            out = Simple::new(Kind::Switch, self.nodes(card, 2)?);
            let Some(control) = card.words.get(3) else {
                return fault(card.text, format!("'{}' needs a controlling voltage source and a model", card.words[0]));
            };
            out.controls = vec![control];
            out.model = Some(self.model_word(card, 4, &[ModelKind::Csw, ModelKind::Iswitch])?);
            4
        };
        match card.words.get(at + 1..).unwrap_or(&[]) {
            [] => {}
            [word @ ("on" | "off")] => {
                let smooth = match out.model.as_ref().map(|m| m.kind) {
                    Some(ModelKind::Vswitch) => Some("vswitch"),
                    Some(ModelKind::Iswitch) => Some("iswitch"),
                    _ => None,
                };
                if let Some(kind) = smooth {
                    // It has no state that this could set.
                    let name = card.words[0];
                    self.scope.warn(word, format!("'{name}': '{word}' has no effect on a switch whose model is of type '{kind}'"));
                    self.params(card, &[], &mut out)?;
                    return Ok(Form::Simple(out));
                }
                let on = (*word == "on") as u8 as f64;
                out.params.push(Value { name: "on", rule: Rule::AsIs, formula: Formula::number(word, on) });
            }
            [word, ..] => return self.unexpected(card, word),
        }
        self.params(card, &[], &mut out)?;
        Ok(Form::Simple(out))
    }

    fn call(&mut self, card: &mut Card<'d>) -> Res<'d, Form<'d>> {
        card.words.retain(|w| *w != "params:");
        let element = card.words[0];
        // The name comes last among the words, even if parameters precede it.
        let Some(name) = card.words.get(1..).and_then(|w| w.last().copied()) else {
            return fault(card.text, format!("'{element}' does not say which subcircuit it calls"));
        };
        let Some(id) = self.ctx.find_subckt(name) else {
            let hint = if self.scope.is_model(self.ctx, name) {
                ": this is a model, which elements such as M, D or Q use".to_string()
            } else {
                did_you_mean(name, self.ctx.visible().flat_map(|(_, b)| b.subckts.keys().map(|k| &**k)))
            };
            return fault(name, format!("unknown subcircuit '{name}'{hint}"));
        };
        let subckt = &self.scope.index.subckts[id as usize];
        let given = card.words.len() - 2;
        if given != subckt.ports.len() {
            let ports: Vec<&str> = subckt.ports.iter().map(|p| self.scope.index.text(*p)).collect();
            let (n, list) = (ports.len(), ports.join(" "));
            return fault(card.text, format!("'{element}' connects {given} nodes, but '{name}' has {n} ports ({list})"));
        }
        let nodes = card.words[1..1 + given].iter().map(|n| self.node(n)).collect::<Res<'d, Vec<_>>>()?;
        let mut args: Vec<Pair<'d>> = Vec::new();
        for pair in card.pairs.drain(..) {
            if let Some(word) = pair.more.first() {
                return fault(word, format!("unexpected '{word}' after '{}={}'", pair.name, pair.value));
            }
            args.retain(|a| a.name != pair.name);
            args.push(pair);
        }
        Ok(Form::Call(Call { subckt: id, nodes, args, read: RefCell::new(Vec::new()) }))
    }
}

impl<'d> Simple<'d> {
    fn new(kind: Kind, nodes: Vec<NodeRef>) -> Self {
        Simple { kind, nodes, params: Vec::new(), m: None, model: None, source: None, controls: Vec::new() }
    }
}
