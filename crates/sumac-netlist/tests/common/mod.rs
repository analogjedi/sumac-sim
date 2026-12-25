/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Helpers shared by the tests.
#![allow(dead_code)]

use sumac_circuit::{Circuit, Device, DeviceId, Kind, NodeId, Quantity};
use sumac_netlist::{Deck, Dialect, Error, Variant};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The SKY130 library: `$SUMAC_SKY130`, or where our own build keeps it.
pub fn sky130() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("SUMAC_SKY130").map(PathBuf::from) {
        // Whoever names the library wants these tests: a wrong name must not pass as "skipped".
        assert!(path.is_file(), "SUMAC_SKY130 names '{}', which is not a file", path.display());
        return Some(path);
    }
    let path = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../deps/open_pdks-sky130A/sky130A/libs.tech/ngspice/sky130.lib.spice"));
    if path.is_file() {
        return Some(path);
    }
    println!("skipped: no SKY130 library at '{}', set SUMAC_SKY130", path.display());
    None
}

pub fn parse(text: &str) -> Result<Deck, Error> {
    Deck::parse(text, Path::new("test.cir"), &Dialect::default())
}

/// Reads and expands a deck. The title line is added here, so that the first
/// line of `text` is line 2.
pub fn circuit(text: &str) -> Circuit {
    try_circuit(text).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

pub fn try_circuit(text: &str) -> Result<Circuit, Error> {
    variant(text, &Variant::default())
}

pub fn variant(text: &str, variant: &Variant) -> Result<Circuit, Error> {
    parse(&format!("title\n{text}\n"))?.elaborate(variant)
}

/// The message for a deck that must not work, as the user sees it.
pub fn error(text: &str) -> String {
    match try_circuit(text) {
        Ok(_) => panic!("this should be an error:\n{text}"),
        Err(e) => e.to_string(),
    }
}

/// Checks the complete message for each deck.
pub fn check_errors(cases: &[(&str, &str)]) {
    let wrong: Vec<String> = cases
        .iter()
        .map(|(deck, expected)| (deck, expected, error(deck)))
        .filter(|(_, expected, found)| expected != &found)
        .map(|(deck, expected, found)| format!("{deck}\n  expected: {expected}\n  found:    {found}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Checks that each deck works and gives exactly this one warning.
pub fn check_warnings(cases: &[(&str, &str)]) {
    let wrong: Vec<String> = cases
        .iter()
        .map(|(deck, expected)| (deck, expected, circuit(deck).warnings))
        .filter(|(_, expected, found)| found.len() != 1 || found[0] != **expected)
        .map(|(deck, expected, found)| format!("{deck}\n  expected: {expected}\n  found:    {found:?}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

pub fn device<'c>(c: &'c Circuit, name: &str) -> &'c Device {
    let names = || c.devices.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(" ");
    let id = c.find_device(name).unwrap_or_else(|| panic!("no device '{name}' among {}", names()));
    &c.devices[id as usize]
}

pub fn param(c: &Circuit, name: &str, param: &str) -> f64 {
    device(c, name).params.get(param).unwrap_or_else(|| panic!("{name} has no '{param}'"))
}

/// Names of the nodes of a device.
pub fn nodes(c: &Circuit, name: &str) -> Vec<String> {
    device(c, name).nodes.iter().map(|n| c.node_name(*n).to_string()).collect()
}

/// `$expected` within a relative tolerance of 1e-12.
#[macro_export]
macro_rules! close {
    ($found:expr, $expected:expr) => {{
        let (found, expected): (f64, f64) = ($found, $expected);
        let off = (found - expected).abs();
        assert!(off <= 1e-12 * found.abs().max(expected.abs()), "{} is {found} instead of {expected}", stringify!($found));
    }};
}

/// Values of parameters or expressions, found through a resistor each.
pub fn values<const N: usize>(cards: &str, expressions: [&str; N]) -> [f64; N] {
    let resistors: String = expressions.iter().enumerate().map(|(k, e)| format!("rr{k} a 0 r={{1e6+({e})}}\n")).collect();
    let c = circuit(&format!("{cards}\n{resistors}"));
    std::array::from_fn(|k| ((param(&c, &format!("rr{k}"), "r") - 1e6) * 1e4).round() / 1e4)
}

/// The expressions of a data file, each with its value.
pub fn golden_expressions(text: &str) -> Vec<(f64, &str)> {
    let lines = text.lines().filter(|l| !l.starts_with('#'));
    lines.map(|l| l.split_once(' ').map(|(v, e)| (v.parse().unwrap(), e)).unwrap()).collect()
}

/// `ours` gives the value of an expression and the size of the terms it was
/// computed from.
pub fn compare_expressions(golden: &[(f64, &str)], ours: impl Fn(usize) -> (f64, f64)) {
    let mut worst: f64 = 0.0;
    for (k, (theirs, text)) in golden.iter().enumerate() {
        let (ours, terms) = ours(k);
        let off = if ours == *theirs { 0.0 } else { (ours - theirs).abs() / terms };
        assert!(off < 2e-15, "{text} is {ours:e} instead of {theirs:e}, {off:e} of its terms");
        worst = worst.max(off);
    }
    println!("{} expressions, largest relative difference {worst:.1e}", golden.len());
}

/// An operating point.
pub struct Solution<'c> {
    circuit: &'c Circuit,
    x: Vec<f64>,
    branches: HashMap<DeviceId, usize>,
}

impl Solution<'_> {
    pub fn v(&self, node: &str) -> f64 {
        let id = self.circuit.find_node(node).unwrap_or_else(|| panic!("no node '{node}'"));
        self.x[id as usize]
    }
    /// Current through a device that has one of its own among the unknowns.
    pub fn i(&self, device: &str) -> f64 {
        self.x[self.branches[&self.circuit.find_device(device).unwrap()]]
    }
}

/// Operating point of circuits made of linear and behavioural elements: a dense
/// matrix, and Newton's method without any help for difficult cases. It shares
/// no code with the simulator, so it can judge what a netlist was made into.
pub fn solve(c: &Circuit) -> Solution<'_> {
    let nodes = c.node_count();
    let mut branches = HashMap::new();
    for (k, d) in c.devices.iter().enumerate() {
        if matches!(d.kind, Kind::VSource | Kind::Vcvs | Kind::Ccvs | Kind::BehavioralV | Kind::Inductor) {
            branches.insert(k as DeviceId, nodes + branches.len());
        }
    }
    let n = nodes + branches.len();
    let mut x = vec![0.0; n];
    for _ in 0..200 {
        // `a` times the new solution is `b`.
        let mut a = vec![vec![0.0; n]; n];
        let mut b = vec![0.0; n];
        for (k, d) in c.devices.iter().enumerate() {
            let at = |n: usize| d.nodes[n] as usize;
            let m = d.params.get_or("m", 1.0);
            let gain = d.params.get_or("gain", 0.0);
            let branch = branches.get(&(k as DeviceId)).copied();
            let control = d.controls.first().map(|c| branches[c]);
            if let Some(i) = branch {
                a[at(0)][i] += 1.0;
                a[at(1)][i] -= 1.0;
                a[i][at(0)] += 1.0;
                a[i][at(1)] -= 1.0;
            }
            // Slopes of the device's own equation, or of the current from p to n if
            // it has none, and what remains without them.
            let mut slopes: Vec<(usize, f64)> = Vec::new();
            let mut rest = 0.0;
            match d.kind {
                Kind::Resistor => {
                    let g = 1.0 / d.params.get("r").unwrap();
                    slopes = vec![(at(0), g), (at(1), -g)];
                }
                Kind::ISource | Kind::VSource => rest = d.source.as_ref().unwrap().dc_value(),
                Kind::Vccs | Kind::Vcvs => slopes = vec![(at(2), gain), (at(3), -gain)],
                Kind::Cccs | Kind::Ccvs => slopes = vec![(control.unwrap(), gain)],
                Kind::BehavioralI | Kind::BehavioralV => {
                    let law = d.behavior.as_ref().unwrap();
                    let unknown = |q: &Quantity| match q {
                        Quantity::Voltage(n) => Some(*n as usize),
                        Quantity::Current(d) => Some(branches[d]),
                        Quantity::Time | Quantity::Temperature => None,
                    };
                    let known = |q: &Quantity| if *q == Quantity::Temperature { c.options.temp } else { 0.0 };
                    let inputs: Vec<f64> = law.inputs.iter().map(|q| unknown(q).map_or(known(q), |u| x[u])).collect();
                    let mut partials = vec![0.0; inputs.len()];
                    rest = law.program.eval(&inputs, &mut partials);
                    for ((q, slope), input) in law.inputs.iter().zip(&partials).zip(&inputs) {
                        if let Some(u) = unknown(q) {
                            slopes.push((u, *slope));
                            rest -= slope * input;
                        }
                    }
                }
                Kind::Capacitor | Kind::BehavioralQ | Kind::Inductor | Kind::Mutual => {}
                other => panic!("{}: {other:?} is not for this solver", d.name),
            }
            match branch {
                Some(i) => {
                    b[i] += rest;
                    slopes.iter().for_each(|(u, slope)| a[i][*u] -= slope);
                }
                None if d.nodes.is_empty() => {}
                None => {
                    b[at(0)] -= m * rest;
                    b[at(1)] += m * rest;
                    for (u, slope) in slopes {
                        a[at(0)][u] += m * slope;
                        a[at(1)][u] -= m * slope;
                    }
                }
            }
        }
        // Ground, and a tiny conductance for nodes that are connected to nothing.
        a.iter_mut().for_each(|row| row[0] = 0.0);
        a[0] = vec![0.0; n];
        a[0][0] = 1.0;
        b[0] = 0.0;
        for (k, row) in a.iter_mut().enumerate().take(nodes).skip(1) {
            row[k] += 1e-18;
        }
        let new = gauss(a, b);
        let largest = new.iter().fold(0.0, |m: f64, v| m.max(v.abs()));
        let done = new.iter().zip(&x).all(|(a, b)| (a - b).abs() <= 1e-13 * a.abs().max(b.abs()) + 1e-15 * largest);
        x = new;
        if done {
            return Solution { circuit: c, x, branches };
        }
    }
    panic!("no convergence")
}

fn gauss(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Vec<f64> {
    let n = b.len();
    for k in 0..n {
        let pivot = (k..n).max_by(|i, j| a[*i][k].abs().total_cmp(&a[*j][k].abs())).unwrap();
        assert!(a[pivot][k] != 0.0, "the circuit has no unique solution");
        a.swap(k, pivot);
        b.swap(k, pivot);
        for i in k + 1..n {
            let f = a[i][k] / a[k][k];
            if f != 0.0 {
                let (above, below) = a.split_at_mut(i);
                below[0][k..].iter_mut().zip(&above[k][k..]).for_each(|(x, y)| *x -= f * y);
                b[i] -= f * b[k];
            }
        }
    }
    for k in (0..n).rev() {
        let rest: f64 = (k + 1..n).map(|j| a[k][j] * b[j]).sum();
        b[k] = (b[k] - rest) / a[k][k];
    }
    b
}

/// Node of a name, which must exist.
pub fn node(c: &Circuit, name: &str) -> NodeId {
    c.find_node(name).unwrap_or_else(|| panic!("no node '{name}'"))
}
