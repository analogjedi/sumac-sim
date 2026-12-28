/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Running a design again with other values: those of devices and sources, parameters of
//! models, and what is recorded.
//!
//! Nothing is patched in a circuit. A change is part of the design, and every run works the
//! circuit out anew from the deck with the number in the place of the deck's text.

use crate::{Design, Error};
use sumac_netlist::{no_such_device, Change, Target};

/// Values put in the place of the netlist's, in the order in which they were given.
#[derive(Clone, Debug, Default)]
pub(crate) struct Changes {
    pub list: Vec<Change>,
    /// The same as text, for whoever asks.
    texts: Vec<(String, f64)>,
}

impl Changes {
    pub fn set(&mut self, target: Target, value: f64) {
        let text = target.to_string();
        self.texts.retain(|t| t.0 != text);
        self.list.retain(|c| c.target.to_string() != text);
        self.texts.push((text, value));
        self.list.push(Change { target, value });
    }
}

impl Design {
    /// Replace a value of the netlist: `r1`, `v1`, `x1.c2` the value of a device, `m1[w]` a
    /// parameter of one, `rm(tc1)` a parameter of a model card. It holds from the next run on,
    /// and that run refuses a name that does not exist. A device that has no value of its own is
    /// refused here.
    pub fn alter(&mut self, target: &str, value: f64) -> Result<(), Error> {
        if self.deck().is_none() {
            return Err(Error::state(format!("'{target}': only a circuit read from a netlist has values to replace")));
        }
        if !value.is_finite() {
            return Err(Error::argument(format!("'{target}' must be finite")));
        }
        let named = target.parse().map_err(|why: String| {
            // Nobody should be sent to a parameter of a device that is not there.
            let missing = self.circuit().ok().and_then(|c| no_such_device(&c, target));
            Error::argument(missing.unwrap_or(why))
        });
        self.changes.set(named?, value);
        Ok(())
    }

    /// What has been replaced, each thing once.
    pub fn alterations(&self) -> &[(String, f64)] {
        &self.changes.texts
    }

    pub fn clear_alterations(&mut self) {
        self.changes = Changes::default();
    }

    /// Record only these, in the words of `.save`: `v(out)`, `i(v1)`, `@m1[id]`, `all`. It takes
    /// the place of what the netlist says; `None` gives that back.
    pub fn set_saves(&mut self, items: Option<Vec<String>>) {
        self.saves = items.map(|list| list.iter().map(|item| item.to_ascii_lowercase()).collect());
    }
}
