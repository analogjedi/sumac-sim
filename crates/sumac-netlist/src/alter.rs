/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Values that take the place of those in a deck: for one step of a sweep, or because the user
//! says so.
//!
//! Nothing is changed in a finished circuit. The number stands where the element or the model
//! card is read, in the place of the deck's text, so what comes out is the circuit of a deck
//! with this number typed in.

use crate::analysis;
use crate::card::{Card, Pair};
use crate::elaborate::Elaborator;
use crate::elements;
use crate::expr::{fault, Res};
use crate::models;
use crate::scope::{Context, Scope};
use crate::step::Swept;
use crate::suggest::did_you_mean;
use sumac_circuit::{Circuit, ModelKind};
use std::cell::{Cell, RefCell};
use std::fmt;
use std::str::FromStr;

/// What a value belongs to. As text, `r1`, `x1.m1[w]` or `rm(tc1)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// The value of a device, or one of its parameters.
    Device { name: String, param: Option<String> },
    /// A parameter of a model card, or of all cards of a model that has one for each range of
    /// sizes. `kind` is the word that LTspice writes before it, `npn 2n2222(vaf)`.
    Model { name: String, param: String, kind: Option<String> },
}

/// A number instead of the one in the deck.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub target: Target,
    pub value: f64,
}

/// The text that names the same thing again.
impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Target::Device { name, param: None } => write!(f, "{name}"),
            Target::Device { name, param: Some(param) } => write!(f, "{name}[{param}]"),
            Target::Model { name, param, .. } => write!(f, "{name}({param})"),
        }
    }
}

/// Reads what a user writes. Other spellings of the same thing give the same target: `r1` for
/// `r1[resistance]`, `x1.r1` for `r.x1.r1`. Whether it exists shows when the circuit is worked
/// out.
impl FromStr for Target {
    type Err = String;

    fn from_str(text: &str) -> Result<Target, String> {
        let text = text.trim().to_ascii_lowercase();
        let odd = || format!("'{text}' names no value of a netlist: expected a device, 'm1[w]' or 'model(param)'");
        let word = |s: &str| !s.is_empty() && !s.contains(|c: char| c.is_whitespace() || "()[]{}=,;'\"@".contains(c));
        if text == "temp" {
            return Err("'temp' is the temperature of the circuit, not a value in the netlist".into());
        }
        if let Some(name) = text.strip_prefix("param ") {
            return Err(format!("'{}' is a parameter of the netlist, not a device or a model", name.trim()));
        }
        if let Some((model, param)) = text.strip_suffix(')').and_then(|t| t.split_once('(')) {
            let (kind, name) = match model.trim().rsplit_once(char::is_whitespace) {
                Some((kind, name)) => (Some(kind.trim()), name),
                None => (None, model.trim()),
            };
            let param = param.trim();
            if !word(name) || !word(param) || !kind.is_none_or(word) {
                return Err(odd());
            }
            if let Some(kind) = kind.filter(|k| models::kind_of(k).is_none()) {
                return Err(format!("'{kind}' is not a type of model that is supported"));
            }
            if models::LIMITS.contains(&param) {
                return Err(format!("'{param}' says for which sizes a model card is made, and cannot be replaced"));
            }
            return Ok(Target::Model { name: name.into(), param: param.into(), kind: kind.map(str::to_string) });
        }
        if let Some((device, param)) = text.split_once(':').filter(|(d, p)| word(d) && word(p)) {
            return Err(format!("a parameter of a device is written '{device}[{param}]', not '{text}'"));
        }
        let device = text.strip_prefix('@').unwrap_or(&text);
        let (name, param) = match device.strip_suffix(']').and_then(|d| d.split_once('[')) {
            Some((name, param)) => (name.trim(), Some(param.trim())),
            None => (device, None),
        };
        if !word(name) || !param.is_none_or(word) || param.is_none() && text.starts_with('@') {
            return Err(odd());
        }
        let name = plain_name(name);
        let letter = first_letter(name);
        if letter == 'x' {
            return Err(format!("'{name}' is a subcircuit, and what it is called with cannot be replaced: use a '.param' for it"));
        }
        let param = param.map(|p| elements::one_name(letter, p)).filter(|p| !p.is_empty());
        if param.is_none() && !elements::has_value(letter) {
            let often = match letter {
                'e' | 'f' | 'g' | 'h' => "gain",
                'm' => "w",
                'd' | 'q' => "area",
                _ => "m",
            };
            return Err(format!("'{name}' has no value of its own: name the parameter, as in '{name}[{often}]'"));
        }
        Ok(Target::Device { name: name.into(), param: param.map(str::to_string) })
    }
}

/// The better answer where `text` was refused because a device like this has no value of its own: that
/// `circuit` has none of this name.
pub fn no_such_device(circuit: &Circuit, text: &str) -> Option<String> {
    let text = text.trim().to_ascii_lowercase();
    let name = plain_name(&text);
    let refused = !text.contains(['[', '(', '@', ' ']) && first_letter(name) != 'x' && !elements::has_value(first_letter(name));
    // One element may have become several devices, each with a mark after its name.
    let is = |full: &str| full.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with('#'));
    if !refused || circuit.devices.iter().any(|d| is(&d.name)) {
        return None;
    }
    analysis::unknown::<()>(circuit, "", name, false).err().map(|fault| fault.message)
}

/// `x1.r1` for what ngspice calls `r.x1.r1`.
fn plain_name(name: &str) -> &str {
    match name.split_once('.') {
        Some((letter, rest)) if letter.len() == 1 && first_letter(rest) == first_letter(letter) => rest,
        _ => name,
    }
}

/// The letter that says what a device is: the first one of the last part of its name.
fn first_letter(name: &str) -> char {
    name.rsplit('.').next().and_then(|leaf| leaf.chars().next()).unwrap_or(' ')
}

/// The changes of one run, while its circuit is worked out.
#[derive(Default)]
pub(crate) struct Changes<'d>(Vec<Written<'d>>);

/// A change whose number is a word like those of the deck.
struct Written<'d> {
    target: &'d Target,
    text: &'d str,
    /// How many devices, or readings of a model card, took it.
    used: Cell<usize>,
    /// The subcircuits, or the top level, in which a model of this name is defined, as far as
    /// they were met.
    homes: RefCell<Vec<*const crate::deck::Subckt>>,
}

/// One value for the element that is being read.
pub(crate) struct NewValue<'d> {
    /// Its one name, empty for the value of the device itself.
    pub param: &'d str,
    pub text: &'d str,
    /// Whether the element has taken it.
    pub taken: Cell<bool>,
}

impl<'d> Changes<'d> {
    /// `texts` are the numbers of the changes, in the same order.
    pub fn new(changes: &'d [Change], texts: &'d [String]) -> Self {
        let written = |(c, text): (&'d Change, &'d String)| Written {
            target: &c.target,
            text,
            used: Cell::new(0),
            homes: RefCell::default(),
        };
        Changes(changes.iter().zip(texts).map(written).collect())
    }

    pub fn none_for_devices(&self) -> bool {
        self.0.iter().all(|c| matches!(c.target, Target::Model { .. }))
    }

    /// What is replaced of the device with this full name.
    pub fn of_device(&self, full: &str) -> Vec<NewValue<'d>> {
        let one = |c: &Written<'d>| match c.target {
            Target::Device { name, param } if name == full || name == plain_name(full) => {
                c.used.set(c.used.get() + 1);
                Some(NewValue { param: param.as_deref().unwrap_or(""), text: c.text, taken: Cell::new(false) })
            }
            _ => None,
        };
        self.0.iter().filter_map(one).collect()
    }

    /// Whether `text` is one of the numbers, and so stands in no file.
    pub fn wrote(&self, text: &str) -> bool {
        self.0.iter().any(|c| c.text.as_ptr() == text.as_ptr())
    }
}

impl<'d> Scope<'d> {
    /// The text of model card `id`, with the values that take the place of its own. `ctx` is
    /// where it is defined.
    pub fn model_card(&self, ctx: &Context<'d>, id: u32, kind: ModelKind) -> Res<'d, Card<'d>> {
        let model = &self.index.models[id as usize];
        let name = self.index.text(model.name);
        let mut card = Card::new(self.index.text(model.body))?;
        card.words.retain(|w| !models::is_a_note(kind, w));
        card.pairs.retain(|p| !models::is_a_note(kind, p.name));
        for c in &self.changes.0 {
            let Target::Model { name: wanted, param, kind: word } = c.target else { continue };
            // A set of cards, one for each range of sizes, is called by what they share.
            let shared = model.bin.map(|b| &name[..name.len() - self.index.text(b).len() - 1]);
            if wanted != name && Some(wanted.as_str()) != shared {
                continue;
            }
            let is = self.index.text(model.kind);
            // A `vswitch` may be read as a `sw`: then either word is right.
            if word.as_deref().is_some_and(|w| w != is && !models::is_of_type(kind, w)) {
                return fault(name, format!("model '{wanted}' is of type '{is}', not '{}'", word.as_deref().unwrap_or("")));
            }
            // At the end, where it counts more than the same value under another name.
            card.pairs.retain(|p| p.name != param);
            card.pairs.push(Pair { name: param, value: c.text, more: Vec::new() });
            c.used.set(c.used.get() + 1);
            let home = ctx.subckt.map_or(std::ptr::null(), std::ptr::from_ref);
            let mut homes = c.homes.borrow_mut();
            if !homes.contains(&home) {
                homes.push(home);
            }
        }
        Ok(card)
    }
}

impl<'d> Elaborator<'d> {
    /// Every change must have met what it names: a value that goes nowhere is a mistake. `cards`
    /// are those that sweep something, where the name may stand.
    pub fn check_changes(&self, cards: &[Swept<'d>]) -> Res<'d, ()> {
        for c in &self.scope.changes.0 {
            let at = cards.iter().find_map(|card| card.sweeps(c.target)).unwrap_or("");
            match c.target {
                Target::Device { name, .. } if c.used.get() == 0 => {
                    return analysis::unknown(&self.circuit, "", name, false).map_err(|mut f| {
                        f.at = at;
                        f
                    });
                }
                Target::Device { name, .. } if c.used.get() > 1 => return fault(at, format!("'{name}' means two devices")),
                Target::Device { name, param: None } if self.timing.is_some() && self.has_waveform(name) => {
                    let message = format!("'{name}' has a waveform, and '.tran' follows that: the new value counts in other analyses only");
                    self.scope.warn(at, message);
                }
                Target::Model { name, param, .. } if c.used.get() == 0 => {
                    let index = self.scope.index;
                    let all = || {
                        index.models.iter().flat_map(|m| {
                            let full = index.text(m.name);
                            let shared = m.bin.map(|b| &full[..full.len() - index.text(b).len() - 1]);
                            std::iter::once(full).chain(shared)
                        })
                    };
                    if !all().any(|n| n == name) {
                        return fault(at, format!("there is no model '{name}'{}", did_you_mean(name, all())));
                    }
                    self.scope.warn(at, format!("no device uses model '{name}': another value for its '{param}' changes nothing"));
                }
                Target::Model { name, param, .. } if c.homes.borrow().len() > 1 => {
                    let n = c.homes.borrow().len();
                    self.scope.warn(at, format!("model '{name}' is defined in {n} places: '{param}' is replaced in all of them"));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Whether this is a source that knows by itself what it does over time.
    fn has_waveform(&self, name: &str) -> bool {
        let device = analysis::find_device(&self.circuit, "", name).map(|id| &self.circuit.devices[id as usize]);
        let wave = device.and_then(|d| d.source.as_ref()).and_then(|s| s.wave.as_ref());
        wave.is_some_and(|w| !w.adds_to_dc())
    }
}
