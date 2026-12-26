/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Plots made by hand, and a scope to look them up in.
#![allow(dead_code)]

use sumac_post::{Function, Kind, Plotted, Row, Scope};

pub enum Column {
    Real(Vec<f64>),
    /// Real and imaginary parts in turn.
    Complex(Vec<f64>),
}

pub struct Plot {
    pub name: String,
    pub kind: Kind,
    /// Name, unit, numbers. The first is the scale if `scaled`.
    pub vectors: Vec<(String, String, Column)>,
    pub scaled: bool,
    pub rows: Option<Vec<Row>>,
}

impl Plot {
    pub fn new(name: &str, kind: Kind) -> Plot {
        Plot { name: name.to_string(), kind, vectors: Vec::new(), scaled: !matches!(kind, Kind::Op | Kind::Other), rows: None }
    }

    pub fn real(mut self, name: &str, unit: &str, v: &[f64]) -> Plot {
        self.vectors.push((name.to_string(), unit.to_string(), Column::Real(v.to_vec())));
        self
    }

    pub fn complex(mut self, name: &str, unit: &str, v: &[[f64; 2]]) -> Plot {
        let flat = v.iter().flatten().copied().collect();
        self.vectors.push((name.to_string(), unit.to_string(), Column::Complex(flat)));
        self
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
        &self.vectors[index].0
    }
    fn unit(&self, index: usize) -> &str {
        &self.vectors[index].1
    }
    fn find(&self, name: &str) -> Option<usize> {
        let of = |name: &str| self.vectors.iter().position(|v| v.0.eq_ignore_ascii_case(name));
        let current = name.strip_suffix("#branch").map(|n| format!("i({n})"));
        of(name).or_else(|| of(&format!("v({name})"))).or_else(|| of(&current?))
    }
    fn real(&self, index: usize) -> Option<&[f64]> {
        match &self.vectors[index].2 {
            Column::Real(v) => Some(v),
            Column::Complex(_) => None,
        }
    }
    fn complex(&self, index: usize) -> Option<&[f64]> {
        match &self.vectors[index].2 {
            Column::Real(_) => None,
            Column::Complex(v) => Some(v),
        }
    }
    fn scale(&self) -> Option<usize> {
        self.scaled.then_some(0)
    }
    fn rows(&self) -> Option<&[Row]> {
        self.rows.as_deref()
    }
}

/// The first plot is the current one.
#[derive(Default)]
pub struct Bench {
    pub plots: Vec<Plot>,
    pub functions: Vec<Function>,
    pub parameters: Vec<(String, f64)>,
    pub degrees: bool,
}

impl Scope for Bench {
    fn current(&self) -> Option<&dyn Plotted> {
        self.plots.first().map(|p| p as &dyn Plotted)
    }
    fn plot(&self, name: &str) -> Option<&dyn Plotted> {
        self.plots.iter().find(|p| p.name.eq_ignore_ascii_case(name)).map(|p| p as &dyn Plotted)
    }
    fn function(&self, name: &str, arguments: usize) -> Option<&Function> {
        self.functions.iter().find(|f| f.name == name && f.arguments.len() == arguments)
    }
    fn parameter(&self, name: &str) -> Option<f64> {
        self.parameters.iter().find(|p| p.0 == name).map(|p| p.1)
    }
    fn degrees(&self) -> bool {
        self.degrees
    }
}
