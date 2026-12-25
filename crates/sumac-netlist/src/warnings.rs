/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Collects warnings. The same message for many places counts as one.

use std::collections::HashMap;

#[derive(Debug, Default)]
pub(crate) struct Warnings {
    list: Vec<Warning>,
    by_message: HashMap<String, usize>,
}

#[derive(Debug)]
struct Warning {
    message: String,
    /// Where it occurred first, and the address of the text there.
    place: String,
    at: usize,
    /// The same for the second place.
    second: String,
    last_at: usize,
    /// Number of places after the first.
    more: usize,
}

impl Warnings {
    /// `at` is where the text that causes the warning starts. `place` describes
    /// it, or is empty for the deck as a whole.
    pub fn add(&mut self, at: *const u8, message: String, place: impl FnOnce() -> String) {
        let at = at as usize;
        match self.by_message.get(&message) {
            Some(&k) => {
                // Instances of one subcircuit repeat what its text causes.
                let w = &mut self.list[k];
                if w.at != at && w.last_at != at {
                    w.last_at = at;
                    w.more += 1;
                    if w.more == 1 {
                        w.second = place();
                    }
                }
            }
            None => {
                self.by_message.insert(message.clone(), self.list.len());
                self.list.push(Warning { message, place: place(), at, second: String::new(), last_at: at, more: 0 });
            }
        }
    }

    pub fn list(&self) -> impl Iterator<Item = String> + '_ {
        self.list.iter().map(|w| {
            let place = if w.place.is_empty() { String::new() } else { format!("{}: ", w.place) };
            match w.more {
                0 => format!("{place}{}", w.message),
                1 => format!("{place}{} (also at {})", w.message, w.second),
                n => format!("{place}{} (and in {n} more places)", w.message),
            }
        })
    }
}
