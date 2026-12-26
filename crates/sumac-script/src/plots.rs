/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The plots of a block: one for every analysis, and `const`.

use crate::random::Random;
use crate::{Host, Sheet};
use sumac_post::{Function, Kind, Plotted, Row, Scope, Values, Vector, CONSTANTS};
use std::cell::OnceCell;
use std::collections::HashMap;

/// One set of results.
#[derive(Clone, Debug)]
pub struct Plot {
    /// `tran1`
    pub name: String,
    pub kind: Kind,
    /// `Transient Analysis`
    pub title: String,
    /// What `set curplottitle` put in place of the title of the circuit.
    pub heading: Option<String>,
    pub vectors: Vec<Vector>,
    /// Position of the vector the others are drawn over.
    pub scale: Option<usize>,
    /// What each row of the signals is; `None` when every row is a point.
    pub rows: Option<Vec<Row>>,
    /// Start, step and stop of the analysis that made a transient plot.
    pub tran: Option<(f64, f64, f64)>,
    /// Which of the plots that the host has handed over this is, counted from 0. `None`
    /// for one that a command made.
    pub origin: Option<usize>,
    index: HashMap<String, usize>,
}

impl Plot {
    pub(crate) fn new(kind: Kind, title: &str, vectors: Vec<Vector>, scale: Option<usize>) -> Plot {
        let mut plot = Plot { name: String::new(), kind, title: title.into(), heading: None, vectors, scale, rows: None, tran: None, origin: None, index: HashMap::new() };
        plot.sort();
        plot
    }

    fn sort(&mut self) {
        self.index.clear();
        // The name as it stands counts before what it may also be called: a node `time` is
        // `v(time)`, and `time` the scale.
        for (k, v) in self.vectors.iter().enumerate() {
            self.index.entry(v.name.to_lowercase()).or_insert(k);
        }
        for (k, v) in self.vectors.iter().enumerate() {
            self.index.entry(plain(&v.name)).or_insert(k);
        }
    }

    /// Puts a vector in, in place of the one of that name.
    pub(crate) fn put(&mut self, vector: Vector) {
        match self.find(&vector.name) {
            Some(k) => {
                let name = std::mem::take(&mut self.vectors[k].name);
                self.vectors[k] = Vector { name, ..vector };
            }
            None => {
                let k = self.vectors.len();
                self.index.entry(vector.name.to_lowercase()).or_insert(k);
                self.index.entry(plain(&vector.name)).or_insert(k);
                self.vectors.push(vector);
            }
        }
    }

    pub(crate) fn remove(&mut self, k: usize) {
        self.vectors.remove(k);
        self.scale = self.scale.map(|s| if s > k { s - 1 } else { s });
        self.sort();
    }

    /// All vectors as tables whose columns are equally long, for a file. The first has the
    /// scale and the signals, and what was made of them in another length follows by itself.
    /// `title` is that of the circuit.
    pub fn sheets(&self, title: &str) -> Vec<Sheet> {
        let title = self.heading.as_deref().unwrap_or(title);
        let mut left: Vec<&Vector> = self.vectors.iter().collect();
        if let Some(k) = self.scale {
            let scale = left.remove(k);
            left.insert(0, scale);
        }
        let mut sheets = Vec::new();
        while let Some(first) = left.first() {
            let n = first.values.len();
            let (same, others) = left.iter().partition(|v| v.values.len() == n);
            sheets.push(Sheet {
                title: title.into(),
                name: self.title.clone(),
                vectors: Vec::<&Vector>::into_iter(same).cloned().collect(),
                rows: self.marks(n).filter(|_| sheets.is_empty()),
            });
            left = others;
        }
        sheets
    }

    /// What the rows of a table with the scale are, which is `n` rows long.
    pub(crate) fn marks(&self, n: usize) -> Option<Vec<Row>> {
        self.rows.clone().filter(|rows| rows.len() == n && self.scale.is_some_and(|k| self.vectors[k].values.len() == n))
    }

    /// The vectors in the order of their names, which is the order ngspice lists them in.
    pub(crate) fn sorted(&self) -> Vec<&Vector> {
        let mut all: Vec<&Vector> = self.vectors.iter().collect();
        all.sort_by_key(|v| shown(&v.name).to_lowercase());
        all
    }
}

impl Plotted for Plot {
    fn kind(&self) -> Kind {
        self.kind
    }
    fn count(&self) -> usize {
        self.vectors.len()
    }
    fn name(&self, index: usize) -> &str {
        &self.vectors[index].name
    }
    fn unit(&self, index: usize) -> &str {
        &self.vectors[index].unit
    }
    fn turn(&self, index: usize) -> Option<f64> {
        self.vectors[index].turn
    }
    fn find(&self, name: &str) -> Option<usize> {
        let name = name.trim().to_lowercase();
        let one = plain(&name);
        let found = self.index.get(&name).or_else(|| self.index.get(&one));
        found.or_else(|| {
            // The current of a device that is no source is that of the source which the reader
            // of the netlist put in front of it: `x1.v_r2` for `x1.r2`.
            let device = one.strip_suffix("#branch")?;
            let (path, leaf) = device.split_at(device.rfind('.').map_or(0, |k| k + 1));
            self.index.get(&format!("{path}v_{leaf}#branch"))
        }).copied()
    }
    fn real(&self, index: usize) -> Option<&[f64]> {
        match &self.vectors[index].values {
            Values::Real(v) => Some(v),
            Values::Complex(_) => None,
        }
    }
    fn complex(&self, index: usize) -> Option<&[f64]> {
        match &self.vectors[index].values {
            Values::Real(_) => None,
            Values::Complex(v) => Some(v.as_flattened()),
        }
    }
    fn scale(&self) -> Option<usize> {
        self.scale
    }
    fn rows(&self) -> Option<&[Row]> {
        self.rows.as_deref()
    }
}

/// The summed noise of a current source stands in a raw file as `i(inoise_total)`.
const NO_DEVICE: &str = "inoise_total";

/// The one name behind all the ways to write a signal: `out` for `v(out)`, `x1.v1#branch`
/// for `i(x1.v1)`, `i(v.x1.v1)` and `v.x1.v1#branch`.
fn plain(name: &str) -> String {
    let name = name.to_lowercase();
    let inside = |head: &str| name.strip_prefix(head).and_then(|r| r.strip_suffix(')')).map(str::trim);
    // A raw file has `i(@m1[id])` for the value of a device that is a current.
    if let Some(quantity) = inside("i(").or(inside("v(")).filter(|q| q.starts_with('@')) {
        return plain(quantity);
    }
    if let Some(device) = inside("i(") {
        return if device == NO_DEVICE { NO_DEVICE.into() } else { format!("{}#branch", without_letter(device)) };
    }
    if let Some(node) = inside("v(") {
        return node.to_string();
    }
    match name.strip_prefix('@') {
        Some(quantity) => format!("@{}", without_letter(quantity)),
        None if name.ends_with("#branch") => without_letter(&name).to_string(),
        None => name,
    }
}

/// `x1.v1` for `v.x1.v1`: ngspice puts the letter of a device before the path to it.
fn without_letter(name: &str) -> &str {
    match name.split_once('.') {
        Some((letter, path)) if letter.len() == 1 && path.rsplit('.').next().is_some_and(|last| path.contains('.') && last.starts_with(letter)) => path,
        _ => name,
    }
}

/// A name as `display` and `print all` show it: a node by its own name, unless that is a
/// number, and a current as `v1#branch`.
pub(crate) fn shown(name: &str) -> String {
    let inside = |head: &str| name.strip_prefix(head).and_then(|r| r.strip_suffix(')'));
    match (inside("v("), inside("i(")) {
        (Some(node), _) if !node.starts_with(|c: char| c.is_ascii_digit()) => node.to_string(),
        (_, Some(NO_DEVICE)) => NO_DEVICE.into(),
        // The value of a device under the name it was asked for.
        (_, Some(device)) if device.starts_with('@') => device.to_string(),
        (_, Some(device)) => format!("{device}#branch"),
        _ => name.to_string(),
    }
}

/// All plots of a block. The first is `const`.
#[derive(Clone, Debug)]
pub(crate) struct Plots {
    list: Vec<Plot>,
    current: usize,
    /// The number that the names of all kinds share.
    number: usize,
    /// What the vectors take in memory, in bytes.
    held: usize,
}

/// What a vector takes in memory, in bytes.
pub(crate) fn size(vector: &Vector) -> usize {
    // Beside the numbers: the name three times, twice of it to find the vector by. Measured
    // with a million operating points.
    const NAMES: usize = 300;
    NAMES
        + match &vector.values {
            Values::Real(v) => std::mem::size_of_val(&v[..]),
            Values::Complex(v) => std::mem::size_of_val(&v[..]),
        }
}

impl Plots {
    /// With `more` numbers known from the start, the `.csparam` cards.
    pub fn new(more: &[(String, f64)]) -> Plots {
        let vector = |name: &str, x: f64| Vector::new(name, "", Values::Real(vec![x]));
        let vectors = CONSTANTS.iter().map(|(name, x)| vector(name, *x)).collect();
        let mut constants = Plot::new(Kind::Other, "constants", vectors, None);
        constants.name = "const".into();
        for (name, x) in more {
            constants.put(vector(name, *x));
        }
        Plots { list: vec![constants], current: 0, number: 1, held: 0 }
    }

    /// Adds a plot and makes it the current one. ngspice has one number for the names of all
    /// kinds, and raises it only when a name is taken: `op1 op2 dc2 ac2 tran2 tran3 sp3`.
    pub fn add(&mut self, mut plot: Plot, kind: &str) -> &str {
        while self.position(&format!("{kind}{}", self.number)).is_some() {
            self.number += 1;
        }
        plot.name = format!("{kind}{}", self.number);
        self.held += plot.vectors.iter().map(size).sum::<usize>();
        self.list.push(plot);
        self.current = self.list.len() - 1;
        &self.list[self.current].name
    }

    pub fn position(&self, name: &str) -> Option<usize> {
        self.list.iter().position(|p| p.name.eq_ignore_ascii_case(name.trim()))
    }
    pub fn current(&self) -> &Plot {
        &self.list[self.current]
    }
    pub fn current_index(&self) -> usize {
        self.current
    }
    pub fn get(&self, k: usize) -> &Plot {
        &self.list[k]
    }
    /// For what takes no room: titles, units, single values.
    pub fn get_mut(&mut self, k: usize) -> &mut Plot {
        &mut self.list[k]
    }
    pub fn put(&mut self, k: usize, vector: Vector) {
        let old = self.list[k].find(&vector.name).map_or(0, |v| size(&self.list[k].vectors[v]));
        self.held = self.held + size(&vector) - old;
        self.list[k].put(vector);
    }
    pub fn remove(&mut self, k: usize, vector: usize) {
        self.held -= size(&self.list[k].vectors[vector]);
        self.list[k].remove(vector);
    }
    pub fn held(&self) -> usize {
        self.held
    }
    pub fn count(&self) -> usize {
        self.list.len()
    }
    pub fn iter(&self) -> std::slice::Iter<'_, Plot> {
        self.list.iter()
    }
    pub fn choose(&mut self, k: usize) {
        self.current = k;
    }
    /// Removes a plot other than `const`. When it was the current one the newest follows.
    pub fn destroy(&mut self, k: usize) {
        self.held -= self.list.remove(k).vectors.iter().map(size).sum::<usize>();
        if self.current == k {
            self.current = self.list.len() - 1;
        } else if self.current > k {
            self.current -= 1;
        }
    }
    /// The plots without `const`, to hand them on.
    pub fn into_results(mut self) -> Vec<Plot> {
        self.list.split_off(1)
    }
}

/// What an expression of the block can name.
pub(crate) struct View<'a> {
    pub host: &'a dyn Host,
    pub plots: &'a Plots,
    pub functions: &'a [Function],
    pub degrees: bool,
    pub random: &'a OnceCell<Random>,
}

impl Scope for View<'_> {
    fn current(&self) -> Option<&dyn Plotted> {
        Some(self.plots.current())
    }
    fn plot(&self, name: &str) -> Option<&dyn Plotted> {
        self.plots.position(name).map(|k| self.plots.get(k) as &dyn Plotted)
    }
    fn function(&self, name: &str, arguments: usize) -> Option<&Function> {
        self.functions.iter().find(|f| f.arguments.len() == arguments && f.name.eq_ignore_ascii_case(name))
    }
    /// A block sees no parameters. Values of devices and models are not in a plot unless they
    /// were saved, and are asked of the circuit.
    fn parameter(&self, name: &str) -> Option<f64> {
        name.starts_with('@').then(|| self.host.quantity(&name.to_lowercase())).flatten()
    }
    fn degrees(&self) -> bool {
        self.degrees
    }
    fn random(&self) -> Option<f64> {
        Some(self.random.get_or_init(|| Random::new(self.host.seed())).next())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(name: &str, x: f64) -> Vector {
        Vector::new(name, "", Values::Real(vec![x]))
    }

    fn plot(names: &[&str]) -> Plot {
        Plot::new(Kind::Op, "Operating Point", names.iter().enumerate().map(|(k, n)| one(n, k as f64)).collect(), None)
    }

    #[test]
    fn every_way_to_write_a_signal() {
        let p = plot(&["time", "v(out)", "i(v1)", "i(v.x1.v1)", "@m.x1.m1[gm]", "v(time)", "v(1)", "v(x1.a)", "i(@m.x1.m1[id])", "i(inoise_total)", "i(v.x1.v_r2)", "v(@m1[vth])"]);
        for (name, k) in [
            ("OUT", 1), ("v(out)", 1), ("V1#branch", 2), ("i(v1)", 2), ("i(x1.v1)", 3), ("v.x1.v1#branch", 3), ("x1.v1#branch", 3),
            ("@x1.m1[gm]", 4), ("@m.x1.m1[GM]", 4), ("time", 0), ("v(time)", 5), ("v(1)", 6), ("x1.a", 7),
            ("@x1.m1[id]", 8), ("i(@m.x1.m1[id])", 8), ("inoise_total", 9), ("i(x1.r2)", 10), ("i(r.x1.r2)", 10), ("x1.v_r2#branch", 10), ("@m1[vth]", 11),
        ] {
            assert_eq!(p.find(name), Some(k), "{name}");
        }
        assert_eq!((p.find("v1"), p.find("i(out)"), p.find("vdb(out)")), (None, None, None));
        assert_eq!(p.sorted().iter().map(|v| shown(&v.name)).collect::<Vec<_>>(), ["@m.x1.m1[gm]", "@m.x1.m1[id]", "@m1[vth]", "inoise_total", "out", "time", "time", "v(1)", "v.x1.v1#branch", "v.x1.v_r2#branch", "v1#branch", "x1.a"]);
    }

    /// The names that ngspice 47 gave for these commands.
    #[test]
    fn one_number_for_all_kinds() {
        let mut plots = Plots::new(&[]);
        let mut names = Vec::new();
        for kind in ["op", "op", "unknown"] {
            names.push(plots.add(plot(&["a"]), kind).to_string());
        }
        plots.destroy(plots.position("op2").unwrap());
        for kind in ["op", "dc", "ac", "tran", "tran", "sp", "noise", "noise"] {
            names.push(plots.add(plot(&["a"]), kind).to_string());
        }
        assert_eq!(names, ["op1", "op2", "unknown2", "op2", "dc2", "ac2", "tran2", "tran3", "sp3", "noise3", "noise4"]);
    }

    #[test]
    fn which_plot_is_current() {
        let mut plots = Plots::new(&[("half".into(), 0.5)]);
        assert_eq!(plots.current().name, "const");
        assert!(plots.current().find("half").is_some());
        for _ in 0..3 {
            plots.add(plot(&["a"]), "op");
        }
        plots.choose(plots.position("op2").unwrap());
        plots.destroy(2);
        assert_eq!(plots.current().name, "op3");
        plots.choose(1);
        plots.destroy(2);
        assert_eq!(plots.current().name, "op1");
        plots.destroy(1);
        assert_eq!((plots.current().name.as_str(), plots.count()), ("const", 1));
    }

    #[test]
    fn a_vector_of_that_name_is_replaced() {
        let mut p = plot(&["time", "v(out)"]);
        p.scale = Some(0);
        p.put(one("out", 7.0));
        p.put(one("gain", 8.0));
        assert_eq!((p.vectors.len(), p.vectors[1].name.as_str(), p.real(1).unwrap()[0]), (3, "v(out)", 7.0));
        p.remove(1);
        assert_eq!((p.find("out"), p.find("gain"), p.scale), (None, Some(1), Some(0)));
    }
}
