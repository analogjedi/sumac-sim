/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Comparison with ngspice, transistor by transistor.
//!
//! `tests/reference/generate.py` made the tables. The model is evaluated at
//! exactly the node voltages ngspice found, so only the equations are compared,
//! not two solvers.
//!
//! Currents, charges and noise must agree to nearly all digits. So must slopes,
//! except where ngspice simplifies them; [`Simplified`] lists those places.
//! Correcting them in ngspice (`exact-slopes.patch`) makes all slopes agree too.

mod support;

use std::collections::BTreeMap;
use std::f64::consts::PI;
use support::*;

/// Collects deviations. `cargo test -- --nocapture` shows the largest of each
/// kind.
#[derive(Default)]
struct Report {
    worst: BTreeMap<String, (f64, String)>,
    failures: Vec<String>,
}

impl Report {
    fn check(&mut self, what: &str, got: f64, want: f64, relative: f64, absolute: f64, at: impl Fn() -> String) {
        let deviation = (got - want).abs();
        let share = deviation / (relative * want.abs() + absolute);
        let text = || format!("{got:.12e}, ngspice {want:.12e}, {}", at());
        if share.is_nan() || share > 1.0 {
            self.failures.push(format!("{what}: {}", text()));
        }
        let worst = self.worst.entry(what.into()).or_insert((-1.0, String::new()));
        if share > worst.0 {
            *worst = (share, text());
        }
    }
    fn finish(self) {
        println!("largest deviations, as a share of what is allowed");
        for (what, (share, text)) in &self.worst {
            println!("{what:9} {share:.1e}  {text}");
        }
        let n = self.failures.len();
        assert!(n == 0, "{n} deviations, first ones:\n{}", self.failures[..n.min(30)].join("\n"));
    }
}

/// What ngspice simplifies in the derivatives of the drain current for a model
/// card. The current itself is not affected.
struct Simplified {
    /// The Coulomb scattering term `ud (Vth / field)^2` is differentiated as if
    /// the threshold voltage in the numerator were constant.
    coulomb: bool,
    /// The source velocity limit ignores that oxide capacitance and channel
    /// width depend on the bias.
    source_velocity: bool,
    /// Channel length modulation takes the slope of the critical field from
    /// after the overshoot correction, but its value from before.
    overshoot: bool,
}

impl Simplified {
    fn of(t: &Table) -> Simplified {
        let get = |n: &str, default: f64| t.card.params.get(n).unwrap_or(default);
        Simplified {
            coulomb: get("ud", 1e14) != 0.0,
            source_velocity: get("vtl", 0.0) > 0.0,
            overshoot: get("lambda", 0.0) > 0.0,
        }
    }
    /// Largest error this causes in the slope of `ln(id)`, per volt.
    fn per_volt(&self) -> f64 {
        match self {
            Simplified { source_velocity: true, .. } => 0.05,
            Simplified { overshoot: true, .. } => 0.02,
            Simplified { coulomb: true, .. } => 0.01,
            _ => 0.0,
        }
    }
}

/// Relative and absolute tolerance for a column of the DC tables.
///
/// Voltages between inner nodes are differences of numbers up to 5.5, so they
/// are uncertain by about 1e-15 V, and every result by that times its slope.
fn allowed(column: &str, t: &Table, row: &[f64]) -> (f64, f64) {
    let get = |n: &str| row[t.column(n).unwrap()].abs();
    let conductance = get("gm") + get("gds") + get("gmbs");
    match column {
        // How well ngspice solves Kirchhoff's law: `abstol` and the rounding of
        // a voltage across a contact of several siemens.
        "i(d)" | "i(g)" | "i(s)" | "i(b)" => (1e-9, 3e-13),
        "id" => (1e-9, 4e-15 * conductance + 1e-30),
        "ibd" => (1e-9, 4e-15 * get("gbd")),
        "ibs" => (1e-9, 4e-15 * get("gbs")),
        "isub" | "igidl" | "igisl" => (1e-9, 1e-30),
        "vth" | "vdsat" | "vgsteff" => (1e-11, 1e-14),
        "vdseff" => (1e-11, 2e-15),
        "qg" | "qb" | "qd" | "qs" => (1e-11, 4e-15 * get("cgg") + 1e-33),
        "gm" | "gds" | "gmbs" => (1e-8, Simplified::of(t).per_volt() * get("id") + 1e-14 * conductance + 1e-50),
        "gbd" | "gbs" | "gcrg" | "capbd" | "capbs" | "cgdo" | "cgso" => (1e-11, 1e-50),
        "cgg" | "cgd" | "cdg" | "cdd" | "cbg" | "cbd" => (1e-8, 1e-13 * get("cgg") + 1e-50),
        // In saturation ngspice has 1 where 1 - 2 delta / (...) belongs in the
        // body slope of the effective drain voltage for charge.
        "cgb" | "cbb" | "cdb" => (0.0, 0.1 * get("cgg") + 1e-50),
        _ => panic!("no tolerance for {column}"),
    }
}

#[test]
fn currents_charges_and_slopes() {
    let mut report = Report::default();
    for t in read("sky130").iter().chain(&read("options")).filter(|t| t.kind == "dc") {
        compare_dc(t, &mut report, allowed);
    }
    report.finish();
}

fn compare_dc(t: &Table, report: &mut Report, allowed: impl Fn(&str, &Table, &[f64]) -> (f64, f64)) {
    let r = Rebuilt::new(t);
    let (x, b) = (r.solution(t), r.batch());
    let e = evaluate(b, &x);
    let (topology, terminal) = (b.topology(), terminals(&r));
    let mut internals = vec![0.0; b.internal_names().len()];
    for (row, values) in t.rows.iter().enumerate() {
        let i = r.instance[row];
        // The current through a contact leaves one node of a terminal and
        // enters another, so only the transistor's own currents remain.
        let mut current = [0.0; 4];
        for (k, &terminal) in terminal.iter().enumerate() {
            current[terminal] += e.f[topology.residual_layout().at(i, k)];
        }
        // Currents must balance at every inner node, or some resistance differs.
        let most = (0..4).map(|k| e.f[topology.residual_layout().at(i, k)].abs()).fold(0.0, f64::max);
        for k in 4..topology.n_local {
            let excess = e.f[topology.residual_layout().at(i, k)];
            let at = || format!("{} at {:?}", r.system.name(topology.index[i * topology.n_local + k]), t.title());
            // 1000 S times the rounding error of a node voltage is 1e-12 A.
            report.check("balance", excess, 0.0, 0.0, 1e-9 * most + 2e-12, at);
        }
        b.internals(&at(&x), i, &mut internals);
        let own = ["i(d)", "i(g)", "i(s)", "i(b)"].into_iter().zip(current);
        let all = own.chain(b.internal_names().iter().copied().zip(internals.iter().copied()));
        for (name, got) in all {
            let Some(column) = t.column(name) else { continue };
            let (relative, absolute) = allowed(name, t, values);
            let at = || format!("{} at {:?}", t.title(), &values[..4]);
            report.check(name, got, values[column], relative, absolute, at);
        }
    }
}

/// Small-signal currents into all terminals for a volt at drain, gate and body.
#[test]
fn admittances() {
    let mut report = Report::default();
    for t in read("sky130").iter().chain(&read("options")).filter(|t| t.kind == "ac") {
        // The simplified slopes, see above; and nearly everything depends on
        // the body slope of the charges through the resistances of the body.
        compare_ac(t, &mut report, |column| if column.ends_with("b)") { 2e-2 } else { 2e-3 });
    }
    report.finish();
}

/// `allowed` is relative to the largest admittance of the transistor. Some RF
/// transistors have 1000 S between body nodes; rounding in the solution of a
/// matrix with such entries leaves some 1e-13 S.
fn compare_ac(t: &Table, report: &mut Report, allowed: impl Fn(&str) -> f64) {
    const OMEGA: f64 = 2.0 * PI * 1e9;
    let r = Rebuilt::new(t);
    let (b, n, names) = (r.batch(), r.system.len(), r.names());
    let unknown = |terminal: &str, row: usize| names[format!("{terminal}{row}").as_str()];
    let rows = 0..t.rows.len();
    let applied = |row: usize| (0..4).map(move |k| (unknown(["d", "g", "s", "b"][k], row), t.rows[row][k]));
    let fixed: Vec<(usize, f64)> = rows.clone().flat_map(applied).collect();
    let (x, _) = operating_point(b, n, &fixed, &[]);
    let (g, c) = matrices(b, &evaluate(b, &x), n);
    let wc: Vec<Vec<f64>> = c.iter().map(|row| row.iter().map(|c| c * OMEGA).collect()).collect();

    for driven in ["d", "g", "b"] {
        // Every copy at once: they have no node in common.
        let (mut a, mut wa, mut v) = (g.clone(), wc.clone(), vec![0.0; n]);
        hold(&mut a, &mut wa, &fixed);
        for row in rows.clone() {
            v[unknown(driven, row)] = 1.0;
        }
        let (re, im) = solve_complex(&a, &wa, &v, false);
        for (row, terminal) in rows.clone().flat_map(|row| ["d", "g", "s", "b"].map(|k| (row, k))) {
            let (g, wc) = (&g[unknown(terminal, row)], &wc[unknown(terminal, row)]);
            let sum = |f: &dyn Fn(usize) -> f64| (0..n).map(f).sum::<f64>();
            let current = [sum(&|k| g[k] * re[k] - wc[k] * im[k]), sum(&|k| g[k] * im[k] + wc[k] * re[k])];
            for (part, got) in ["re", "im"].into_iter().zip(current) {
                let column = format!("{part}y({terminal}{driven})");
                let values = &t.rows[row];
                let size = values[4..].iter().fold(0.0f64, |m, v| m.max(v.abs()));
                let want = values[t.column(&column).unwrap()];
                let at = || format!("{} at {:?}", t.title(), &values[..4]);
                report.check(&column, got, want, 0.0, allowed(&column) * size + 2e-12, at);
            }
        }
    }
}

/// Replace the equations of unknowns with given values by `x = b`.
fn hold(g: &mut [Vec<f64>], wc: &mut [Vec<f64>], fixed: &[(usize, f64)]) {
    for u in fixed.iter().map(|f| f.0).chain([0]) {
        g[u].fill(0.0);
        wc[u].fill(0.0);
        g[u][u] = 1.0;
    }
}

/// Noise voltage at the drain from each noise source in the transistor.
#[test]
fn noise_contributions() {
    let mut report = Report::default();
    for t in read("sky130").iter().chain(&read("options")).filter(|t| t.kind == "noise") {
        // How noise travels to the drain depends on the simplified slopes.
        compare_noise(t, &mut report, 5e-3);
    }
    report.finish();
}

fn compare_noise(t: &Table, report: &mut Report, allowed: f64) {
    let r = Rebuilt::new(t);
    let (b, n, names) = (r.batch(), r.system.len(), r.names());
    let topology = b.topology();
    for (row, values) in t.rows.iter().enumerate() {
        let get = |column: &str| values[t.column(column).unwrap()];
        let unknown = |terminal: &str, row: usize| names[format!("{terminal}{row}").as_str()];
        let mut fixed: Vec<(usize, f64)> = ["g", "s", "b"].map(|k| (unknown(k, row), get(&format!("v({k})")))).into();
        for other in (0..t.rows.len()).filter(|&other| other != row) {
            fixed.extend(["d", "g", "s", "b"].map(|k| (unknown(k, other), 0.0)));
        }
        let load = Load { unknown: unknown("d", row), conductance: 1.0 / get("load"), supply: get("v(supply)") };
        let (x, _) = operating_point(b, n, &fixed, &[load]);

        // How much a current into each node moves the drain.
        let omega = 2.0 * PI * get("frequency");
        let (mut g, mut c) = matrices(b, &evaluate(b, &x), n);
        g[load.unknown][load.unknown] += load.conductance;
        c.iter_mut().flatten().for_each(|c| *c *= omega);
        hold(&mut g, &mut c, &fixed);
        let mut drain = vec![0.0; n];
        drain[load.unknown] = 1.0;
        let (mut re, mut im) = solve_complex(&g, &c, &drain, true);
        for u in fixed.iter().map(|f| f.0).chain([0]) {
            (re[u], im[u]) = (0.0, 0.0);
        }

        let mut sources = Vec::new();
        b.noise(&at(&x), r.instance[row], &mut sources);
        for (column, &want) in t.columns.iter().zip(values).skip(6) {
            let Some(source) = sources.iter().find(|s| s.label == column) else {
                assert_eq!(want, 0.0, "{}: {column} is missing", t.title());
                continue;
            };
            let [p, q] = [source.from, source.to]
                .map(|k| topology.index[r.instance[row] * topology.n_local + k as usize] as usize);
            let gain = (re[p] - re[q]).hypot(im[p] - im[q]);
            let density = source.white + source.flicker / get("frequency").powf(source.exponent);
            let got = gain * density.sqrt();
            // ngspice takes the root of a negative number where the formula for
            // channel noise fails; we take that noise as zero.
            let want = if want.is_nan() { 0.0 } else { want };
            report.check(column, got, want, allowed, 1e-24, || format!("{} at {:?}", t.title(), &values[..6]));
        }
    }
}

/// The equations of version 4.6: the card of `pfet_20v0`, and cards for each
/// thing that differs from 4.5.
#[test]
fn version_46() {
    let mut report = Report::default();
    for t in &read("version46") {
        match t.kind.as_str() {
            "dc" => compare_dc(t, &mut report, allowed),
            "ac" => compare_ac(t, &mut report, |column| if column.ends_with("b)") { 2e-2 } else { 2e-3 }),
            _ => compare_noise(t, &mut report, 5e-3),
        }
    }
    report.finish();
}

/// Everything again, slopes included, against ngspice with `exact-slopes.patch`
/// applied. Give the directory with tables that `generate.py` made with it in
/// `EXACT_TABLES`.
#[test]
#[ignore = "needs a patched ngspice"]
fn every_slope_against_corrected_ngspice() {
    let directory = std::env::var("EXACT_TABLES").expect("EXACT_TABLES names a directory");
    let mut report = Report::default();
    for file in ["sky130", "options"] {
        for t in &read(&format!("{directory}/{file}")) {
            match t.kind.as_str() {
                "dc" => compare_dc(t, &mut report, |column, t, row| {
                    let get = |n: &str| row[t.column(n).unwrap()].abs();
                    match column {
                        "gm" | "gds" | "gmbs" => (1e-8, 1e-14 * (get("gm") + get("gds") + get("gmbs")) + 1e-50),
                        "cgb" | "cbb" | "cdb" => (1e-8, 1e-13 * get("cgg") + 1e-50),
                        _ => allowed(column, t, row),
                    }
                }),
                "ac" => compare_ac(t, &mut report, |_| 1e-8),
                _ => compare_noise(t, &mut report, 1e-7),
            }
        }
    }
    report.finish();
}
