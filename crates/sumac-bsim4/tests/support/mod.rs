/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Reading the reference tables and rebuilding the transistors in them.
#![allow(dead_code)]

use sumac_bsim4::Bsim4;
use sumac_circuit::{Analysis, Circuit, Device, Kind, ModelCard, ModelKind, NodeId, Params, SweepScale};
use sumac_device::testing::{eval_all, Evaluated};
use sumac_device::{lower, DeviceBatch, DeviceBuilder, EvalCx, Limiting, System};
use std::collections::HashMap;
use std::path::PathBuf;

/// Measurements of one transistor at many operating points.
pub struct Table {
    pub kind: String,
    pub card: ModelCard,
    /// Celsius.
    pub temp: f64,
    pub columns: Vec<String>,
    pub instance: Vec<(String, f64)>,
    pub rows: Vec<Vec<f64>>,
}

impl Table {
    pub fn column(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c == name)
    }
    pub fn title(&self) -> String {
        let p = |n: &str| self.instance.iter().find(|(k, _)| k == n).map_or(0.0, |x| x.1);
        format!("{} l={:.3e} w={:.3e} nf={} {} C", self.card.name, p("l"), p("w"), p("nf"), self.temp)
    }
}

/// Read `tests/reference/<name>.txt` and `.f64`. See `generate.py` for the
/// format.
pub fn read(name: &str) -> Vec<Table> {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/reference");
    let text = std::fs::read_to_string(base.join(format!("{name}.txt"))).unwrap();
    let bytes = std::fs::read(base.join(format!("{name}.f64"))).unwrap();
    let (numbers, rest) = bytes.as_chunks::<8>();
    assert!(rest.is_empty(), "{name}.f64 is cut off");
    let numbers: Vec<f64> = numbers.iter().map(|b| f64::from_le_bytes(*b)).collect();
    let pairs = |words: &[&str]| -> Vec<(String, f64)> {
        words.chunks(2).map(|p| (p[0].to_string(), p[1].parse().unwrap())).collect()
    };

    let mut cards: Vec<ModelCard> = Vec::new();
    let mut layouts: Vec<Vec<String>> = Vec::new();
    let mut tables = Vec::new();
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let words: Vec<&str> = line.split_whitespace().collect();
        if line.starts_with(' ') {
            for (n, v) in pairs(&words) {
                cards.last_mut().unwrap().params.set(&n, v);
            }
            continue;
        }
        match words[0] {
            "card" => cards.push(ModelCard {
                name: words[1].into(),
                kind: if words[2] == "nmos" { ModelKind::Nmos } else { ModelKind::Pmos },
                params: Params::default(),
            }),
            "columns" => layouts.push(words[2..].iter().map(|s| s.to_string()).collect()),
            kind => {
                let number = |k: usize| words[k].parse::<usize>().unwrap();
                let columns = layouts[number(3)].clone();
                let n = columns.len();
                tables.push(Table {
                    kind: kind.into(),
                    card: cards.iter().find(|c| c.name == words[1]).unwrap().clone(),
                    temp: words[2].parse().unwrap(),
                    rows: numbers[number(5)..][..number(4) * n].chunks(n).map(|r| r.to_vec()).collect(),
                    columns,
                    instance: pairs(&words[6..]),
                });
            }
        }
    }
    tables
}

/// The transistor of a table, once per row, each with its own four nodes
/// `d<row> g<row> s<row> b<row>`.
pub struct Rebuilt {
    pub system: System,
    /// Instance of each row.
    pub instance: Vec<usize>,
}

pub fn circuit(table: &Table, copies: usize) -> Circuit {
    let mut c = Circuit::new(table.title());
    c.options.temp = table.temp;
    let model = c.add_model(table.card.clone());
    for row in 0..copies {
        let nodes: Vec<NodeId> = ["d", "g", "s", "b"].iter().map(|n| c.node(&format!("{n}{row}"))).collect();
        let mut dev = Device::new(format!("m{row}"), Kind::Mosfet, &nodes).with_model(model);
        for (n, v) in &table.instance {
            dev = dev.with(n, *v);
        }
        c.add(dev).unwrap();
    }
    c
}

impl Rebuilt {
    pub fn new(table: &Table) -> Rebuilt {
        let mut c = circuit(table, table.rows.len());
        if table.kind == "noise" {
            c.analyses.push(noise_analysis(&c));
        }
        Rebuilt::with(&c, &Bsim4)
    }
    pub fn with(c: &Circuit, builder: &dyn DeviceBuilder) -> Rebuilt {
        let system = lower(c, &[builder]).unwrap_or_else(|e| panic!("{}: {e}", c.title));
        assert_eq!(system.batches.len(), 1);
        let devices = &system.batches[0].topology().devices;
        let mut instance = vec![0; devices.len()];
        for (i, &d) in devices.iter().enumerate() {
            instance[d as usize] = i;
        }
        Rebuilt { system, instance }
    }
    pub fn batch(&self) -> &dyn DeviceBatch {
        &*self.system.batches[0]
    }
    /// Unknowns by name.
    pub fn names(&self) -> HashMap<&str, usize> {
        (0..self.system.len()).map(|u| (self.system.name(u as u32), u)).collect()
    }
    /// All unknowns at the voltages found in the table.
    pub fn solution(&self, table: &Table) -> Vec<f64> {
        let names = self.names();
        let mut x = vec![0.0; self.system.len()];
        let mut known = 1;
        for (row, values) in table.rows.iter().enumerate() {
            for (column, value) in table.columns.iter().zip(values) {
                let Some(node) = column.strip_prefix("v(").and_then(|c| c.strip_suffix(')')) else { continue };
                let name =
                    if node.starts_with('#') { format!("m{row}{node}") } else { format!("{node}{row}") };
                let u = *names.get(name.as_str()).unwrap_or_else(|| panic!("{}: no node {name}", table.title()));
                x[u] = *value;
                known += 1;
            }
        }
        assert_eq!(known, x.len(), "{}: other inner nodes than ngspice", table.title());
        x
    }
}

pub fn noise_analysis(c: &Circuit) -> Analysis {
    Analysis::Noise {
        output: (c.devices[0].nodes[0], 0),
        input: 0,
        scale: SweepScale::Decade,
        points: 1,
        start: 1.0,
        stop: 10.0,
    }
}

pub fn at(x: &[f64]) -> EvalCx<'_> {
    EvalCx { x, from: &[], time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin: 1e-12 }
}

pub fn evaluate(b: &dyn DeviceBatch, x: &[f64]) -> Evaluated {
    let t = b.topology();
    eval_all(b, &at(x), &vec![0.0; t.limit_layout().len(t.n_blocks())], 1)
}

/// Terminal 0 to 3 (d, g, s, b) that each local unknown belongs to.
pub fn terminals(r: &Rebuilt) -> Vec<usize> {
    let t = r.batch().topology();
    (0..t.n_local)
        .map(|k| {
            if k < 4 {
                return k;
            }
            let name = r.system.name(t.index[k]);
            match name.rsplit('#').next().unwrap() {
                "drain" => 0,
                "gate" | "midgate" => 1,
                "source" => 2,
                "dbody" | "body" | "sbody" => 3,
                other => panic!("unexpected node {other}"),
            }
        })
        .collect()
}

/// Numbers that look random but are the same in every run (xorshift).
pub struct Random(pub u64);

impl Random {
    /// Uniformly distributed between `lo` and `hi`.
    pub fn between(&mut self, lo: f64, hi: f64) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        lo + (hi - lo) * ((self.0 >> 11) as f64 / (1u64 << 53) as f64)
    }
    /// Voltages of `n` unknowns, up to `size` either way. The first is ground.
    pub fn vector(&mut self, n: usize, size: f64) -> Vec<f64> {
        (0..n).map(|k| if k == 0 { 0.0 } else { self.between(-size, size) }).collect()
    }
}

/// A resistor from a node to a fixed voltage.
#[derive(Clone, Copy)]
pub struct Load {
    pub unknown: usize,
    pub conductance: f64,
    pub supply: f64,
}

/// Find the voltages of all unknowns not in `fixed`, by Newton's method from
/// the devices' own starting bias. Returns them with the number of iterations.
pub fn operating_point(b: &dyn DeviceBatch, n: usize, fixed: &[(usize, f64)], loads: &[Load]) -> (Vec<f64>, usize) {
    let t = b.topology();
    let mut x = vec![0.0; n];
    for &(u, v) in fixed {
        x[u] = v;
    }
    let is_fixed = |u: usize| u == 0 || fixed.iter().any(|&(f, _)| f == u);
    let mut limit = vec![0.0; t.limit_layout().len(t.n_blocks())];
    let mut limiting = Limiting::Start;
    for iteration in 1..200 {
        let e = eval_all(b, &EvalCx { charges: false, limiting, ..at(&x) }, &limit, 1);
        (limit, limiting) = (e.limit.clone(), Limiting::On);
        let (mut a, _) = matrices(b, &e, n);
        let mut f = vec![0.0; n];
        for (k, &u) in t.index.iter().enumerate() {
            f[u as usize] -= e.f[t.residual_layout().at(k / t.n_local, k % t.n_local)];
        }
        for l in loads {
            a[l.unknown][l.unknown] += l.conductance;
            f[l.unknown] -= l.conductance * (x[l.unknown] - l.supply);
        }
        for u in (0..n).filter(|&u| is_fixed(u)) {
            a[u].fill(0.0);
            (a[u][u], f[u]) = (1.0, 0.0);
        }
        solve(&mut a, &mut f);
        for (x, dx) in x.iter_mut().zip(&f) {
            *x += dx;
        }
        if !e.flags.limited && f.iter().all(|dx| dx.abs() < 1e-12) {
            return (x, iteration);
        }
    }
    panic!("no operating point");
}

/// `dF/dx` and `dQ/dx` of a whole batch as dense matrices.
pub fn matrices(b: &dyn DeviceBatch, e: &Evaluated, n: usize) -> (Vec<Vec<f64>>, Vec<Vec<f64>>) {
    let t = b.topology();
    let (mut g, mut c) = (vec![vec![0.0; n]; n], vec![vec![0.0; n]; n]);
    for i in 0..t.n_inst() {
        let unknowns = &t.index[i * t.n_local..][..t.n_local];
        for (k, &(row, column)) in t.jacobian.iter().enumerate() {
            let (row, column) = (unknowns[row as usize] as usize, unknowns[column as usize] as usize);
            g[row][column] += e.j[t.jacobian_layout().at(i, k)];
            c[row][column] += e.jc[t.jacobian_layout().at(i, k)];
        }
    }
    (g, c)
}

/// Replace `b` by the solution of `a x = b`.
pub fn solve(a: &mut [Vec<f64>], b: &mut [f64]) {
    let n = b.len();
    for k in 0..n {
        let p = (k..n).max_by(|&i, &j| a[i][k].abs().total_cmp(&a[j][k].abs())).unwrap();
        a.swap(k, p);
        b.swap(k, p);
        assert!(a[k][k] != 0.0, "singular matrix");
        for i in k + 1..n {
            let factor = a[i][k] / a[k][k];
            if factor != 0.0 {
                let (above, below) = a.split_at_mut(i);
                for (x, y) in below[0][k..].iter_mut().zip(&above[k][k..]) {
                    *x -= factor * y;
                }
                b[i] -= factor * b[k];
            }
        }
    }
    for k in (0..n).rev() {
        let sum: f64 = (k + 1..n).map(|j| a[k][j] * b[j]).sum();
        b[k] = (b[k] - sum) / a[k][k];
    }
}

/// Solve `(g + j w c) x = b` for real `b`, or the same with transposed
/// matrices. Returns real and imaginary part of `x`.
pub fn solve_complex(g: &[Vec<f64>], wc: &[Vec<f64>], b: &[f64], transposed: bool) -> (Vec<f64>, Vec<f64>) {
    let n = b.len();
    let mut a = vec![vec![0.0; 2 * n]; 2 * n];
    for i in 0..n {
        for k in 0..n {
            let (g, wc) = if transposed { (g[k][i], wc[k][i]) } else { (g[i][k], wc[i][k]) };
            (a[i][k], a[n + i][n + k]) = (g, g);
            (a[i][n + k], a[n + i][k]) = (-wc, wc);
        }
    }
    let mut x = b.to_vec();
    x.resize(2 * n, 0.0);
    solve(&mut a, &mut x);
    let imaginary = x.split_off(n);
    (x, imaginary)
}
