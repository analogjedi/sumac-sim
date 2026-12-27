/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Reading model cards and the parameters all devices share.

use crate::error;
use sumac_circuit::{Circuit, Device, ModelCard, ModelId, ModelKind};
use sumac_device::BuildError;
use std::collections::HashMap;

/// Physical constants with the values ngspice uses (CODATA 2014).
pub(crate) mod constants {
    pub use sumac_circuit::constants::{CELSIUS, K, Q};
    /// 27 Celsius in kelvin: where SPICE's silicon formulas are anchored.
    pub const REFERENCE: f64 = 27.0 + CELSIUS;
    /// Permittivity of vacuum, F/m.
    pub const EPS0: f64 = 1.0 / (4e-7 * std::f64::consts::PI * 299792458.0 * 299792458.0);
    /// Permittivity of silicon dioxide, F/m.
    pub const EPS_OXIDE: f64 = 3.9 * EPS0;
}

/// The parameter names of one kind of model card.
pub(crate) struct Names {
    pub kinds: &'static [ModelKind],
    /// What such a card is called in messages.
    pub what: &'static str,
    pub known: &'static [&'static str],
    /// Other spellings, as (spelling, known name).
    pub aliases: &'static [(&'static str, &'static str)],
    /// Parameters of features that are missing here, as (name, feature). Zero
    /// is accepted: it means the feature is not used.
    pub unsupported: &'static [(&'static str, &'static str)],
    /// Parameters of other simulators that ngspice drops from a card of this
    /// kind, so they are dropped here too. Listed one by one, because cards in
    /// wide use carry them.
    pub ignored: &'static [&'static str],
}

impl Names {
    fn resolve(&self, name: &str) -> Option<&'static str> {
        let alias = self.aliases.iter().find(|(a, _)| *a == name).map(|(_, known)| *known);
        alias.or_else(|| self.known.iter().find(|k| **k == name).copied())
    }
    /// Every name a card may contain.
    pub fn all(&self) -> impl Iterator<Item = &'static str> + '_ {
        let known = self.known.iter().copied().chain(self.aliases.iter().map(|a| a.0));
        known.chain(self.unsupported.iter().map(|u| u.0)).chain(self.ignored.iter().copied())
    }
}

/// A model card with aliases resolved and every name checked.
pub(crate) struct Card {
    pub name: String,
    names: &'static Names,
    values: HashMap<&'static str, f64>,
}

impl Card {
    fn read(card: &ModelCard, names: &'static Names) -> Result<Card, String> {
        if !names.kinds.contains(&card.kind) {
            return Err(format!("model '{}' is not a {} model", card.name, names.what));
        }
        let mut values = HashMap::new();
        for (name, value) in card.params.iter() {
            let name = name.as_str();
            if !value.is_finite() {
                return Err(format!("parameter '{name}' of model '{}' is {value}", card.name));
            }
            if let Some(known) = names.resolve(name) {
                values.insert(known, value);
            } else if let Some((_, feature)) = names.unsupported.iter().find(|u| u.0 == name) {
                if value != 0.0 {
                    return Err(format!("parameter '{name}' of model '{}': {feature} is not supported", card.name));
                }
            } else if !names.ignored.contains(&name) {
                return Err(format!("model '{}' has an unknown parameter '{name}'", card.name));
            }
        }
        Ok(Card { name: card.name.clone(), names, values })
    }
    /// `None` if the card does not give the parameter.
    pub fn get(&self, name: &str) -> Option<f64> {
        debug_assert!(self.names.known.contains(&name), "'{name}' is missing in the list of known names");
        self.values.get(name).copied()
    }
    pub fn or(&self, name: &str, default: f64) -> f64 {
        self.get(name).unwrap_or(default)
    }
    /// The parameter if it is given and not zero.
    pub fn nonzero(&self, name: &str) -> Option<f64> {
        self.get(name).filter(|v| *v != 0.0)
    }
}

/// Finds the names that a card may contain, where that depends on what is on it, or says why
/// there is no such model.
type Choose = Box<dyn Fn(&ModelCard) -> Result<&'static Names, String>>;

/// The cards of a circuit, each read once however many devices use it.
pub(crate) struct Cards<'a> {
    circuit: &'a Circuit,
    choose: Choose,
    read: HashMap<ModelId, Card>,
}

impl<'a> Cards<'a> {
    pub fn new(circuit: &'a Circuit, names: &'static Names) -> Self {
        Cards::choosing(circuit, move |_| Ok(names))
    }
    /// Cards whose `level` or another parameter decides which names they may contain.
    pub fn choosing(
        circuit: &'a Circuit,
        choose: impl Fn(&ModelCard) -> Result<&'static Names, String> + 'static,
    ) -> Self {
        Cards { circuit, choose: Box::new(choose), read: HashMap::new() }
    }
    /// The card of a device that must have one.
    pub fn of(&mut self, d: &Device) -> Result<&Card, BuildError> {
        let id = d.model.ok_or_else(|| error(d, "needs a model"))?;
        if let std::collections::hash_map::Entry::Vacant(slot) = self.read.entry(id) {
            let card = &self.circuit.models[id as usize];
            slot.insert((self.choose)(card).and_then(|names| Card::read(card, names)).map_err(|m| error(d, m))?);
        }
        Ok(&self.read[&id])
    }
}

/// Temperature of a device in kelvin.
pub(crate) fn temperature(c: &Circuit, d: &Device) -> Result<f64, BuildError> {
    let celsius = d.params.get("temp").unwrap_or(c.options.temp + d.params.get_or("dtemp", 0.0));
    let t = celsius + constants::CELSIUS;
    if t > 0.0 && t.is_finite() {
        Ok(t)
    } else {
        Err(error(d, format!("the temperature is {celsius} Celsius")))
    }
}

/// Number of identical devices in parallel. Zero means there is none.
pub(crate) fn multiplier(d: &Device) -> Result<f64, BuildError> {
    let m = d.params.get_or("m", 1.0);
    if m >= 0.0 && m.is_finite() {
        Ok(m)
    } else {
        Err(error(d, format!("the multiplier m is {m}")))
    }
}

/// A model parameter for which only positive numbers make sense.
pub(crate) fn positive(d: &Device, card: &Card, name: &str, default: f64) -> Result<f64, BuildError> {
    match card.or(name, default) {
        v if v > 0.0 => Ok(v),
        v => Err(error(d, format!("{name} of model '{}' is {v}, but must be positive", card.name))),
    }
}
