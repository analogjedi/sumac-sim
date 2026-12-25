/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::collections::HashSet;
use std::fmt;
use std::sync::{Mutex, OnceLock};

/// A parameter name. Each distinct name is stored once for the life of the
/// process, so names are cheap to copy and compare even with millions of
/// devices. There are only a few thousand distinct names in practice.
#[derive(Clone, Copy, Eq)]
pub struct Name(&'static str);

impl Name {
    pub fn new(s: &str) -> Name {
        static ALL: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
        let mut all = ALL.get_or_init(Default::default).lock().unwrap();
        if let Some(&n) = all.get(s) {
            return Name(n);
        }
        let n: &'static str = Box::leak(s.to_owned().into_boxed_str());
        all.insert(n);
        Name(n)
    }
    pub fn as_str(self) -> &'static str {
        self.0
    }
}
impl PartialEq for Name {
    fn eq(&self, o: &Name) -> bool {
        std::ptr::eq(self.0, o.0)
    }
}
impl std::hash::Hash for Name {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.0.hash(h)
    }
}
impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// Named numbers, in the order they were given. A later value replaces an
/// earlier one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Params(Vec<(Name, f64)>);

impl Params {
    pub fn set(&mut self, name: &str, value: f64) {
        let n = Name::new(name);
        match self.0.iter_mut().find(|(k, _)| *k == n) {
            Some(slot) => slot.1 = value,
            None => self.0.push((n, value)),
        }
    }
    /// `None` means "not given", which models often treat differently from any
    /// default value.
    pub fn get(&self, name: &str) -> Option<f64> {
        self.0.iter().find(|(k, _)| k.as_str() == name).map(|&(_, v)| v)
    }
    pub fn get_or(&self, name: &str, default: f64) -> f64 {
        self.get(name).unwrap_or(default)
    }
    pub fn iter(&self) -> impl Iterator<Item = (Name, f64)> + '_ {
        self.0.iter().copied()
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<'a> FromIterator<(&'a str, f64)> for Params {
    fn from_iter<I: IntoIterator<Item = (&'a str, f64)>>(it: I) -> Self {
        let mut p = Params::default();
        for (k, v) in it {
            p.set(k, v);
        }
        p
    }
}
