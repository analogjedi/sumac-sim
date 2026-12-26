/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The thermal noise of the channel against physics and against the manual, on the transistors
//! of the reference tables: SKY130 cards and cards for the other options, of both versions.
//!
//! No other simulator is the judge here. The code of version 4.5, which ngspice has, leaves a
//! closed switch with a part of its noise only, down to nothing; see `by_the_manual` in
//! `reference.rs`.

mod support;

use sumac_device::testing::eval_all;
use sumac_device::{EvalCx, NoiseSource};
use std::f64::consts::PI;
use support::*;

/// Every transistor at every temperature it has a table for.
fn transistors() -> Vec<Table> {
    let all = ["sky130", "options", "version46"].into_iter().flat_map(read).filter(|t| t.kind == "dc");
    all.map(|mut t| {
        t.rows.truncate(1);
        t.kind = "noise".into();
        t
    })
    .collect()
}

/// A transistor whose terminals are held at given voltages.
struct Held<'a> {
    r: &'a Rebuilt,
    x: Vec<f64>,
}

impl Held<'_> {
    fn node(&self, k: usize) -> usize {
        self.r.batch().topology().index[k] as usize
    }
    fn inside(&self, name: &str) -> f64 {
        let b = self.r.batch();
        let mut values = vec![0.0; b.internal_names().len()];
        b.internals(&EvalCx { gmin: 0.0, ..at(&self.x) }, 0, &mut values);
        values[b.internal_names().iter().position(|n| *n == name).unwrap()]
    }
    fn sources(&self) -> Vec<NoiseSource> {
        let mut sources = Vec::new();
        self.r.batch().noise(&at(&self.x), 0, &mut sources);
        sources
    }
    /// Thermal noise of the current into terminal `k`, as the conductance `g` in `4 k T g`, and
    /// the real part of the admittance there. Without `gmin`, which has no noise, and without
    /// the shot noise of the junctions' leakage.
    fn noise_and_conductance(&self, k: usize, frequency: f64, four_kt: f64) -> (f64, f64) {
        let (b, n) = (self.r.batch(), self.x.len());
        let t = b.topology();
        let cx = EvalCx { gmin: 0.0, ..at(&self.x) };
        let (g, c) = matrices(b, &eval_all(b, &cx, &vec![0.0; t.limit_layout().len(t.n_blocks())], 1), n);
        // What a current into each node adds to that into the terminal: the solution of the
        // transposed equations of the inner nodes, with 1 at this terminal and 0 at the others.
        let held: Vec<usize> = (0..4).map(|k| self.node(k)).chain([0]).collect();
        let turned = |a: &[Vec<f64>], one: f64| -> Vec<Vec<f64>> {
            let entry = |i: usize, j: usize| if held.contains(&i) { one * f64::from(i == j) } else { a[j][i] };
            (0..n).map(|i| (0..n).map(|j| entry(i, j)).collect()).collect()
        };
        let wc: Vec<Vec<f64>> = c.iter().map(|row| row.iter().map(|c| c * 2.0 * PI * frequency).collect()).collect();
        let mut one = vec![0.0; n];
        one[self.node(k)] = 1.0;
        let (re, im) = solve_complex(&turned(&g, 1.0), &turned(&wc, 0.0), &one, false);
        let noise: f64 = self
            .sources()
            .iter()
            .filter(|s| s.label != "ibd" && s.label != "ibs")
            .map(|s| {
                let [p, q] = [s.from, s.to].map(|k| self.node(k as usize));
                s.white * ((re[p] - re[q]).powi(2) + (im[p] - im[q]).powi(2))
            })
            .sum();
        let own = self.node(k);
        (noise / four_kt, (0..n).map(|j| re[j] * g[j][own] - im[j] * wc[j][own]).sum())
    }
}

/// The inner nodes are where their terminals are. Voltages are those of an NMOS.
fn without_current<'a>(t: &Table, r: &'a Rebuilt, v: [f64; 4]) -> Held<'a> {
    let sign = if t.card.kind == sumac_circuit::ModelKind::Nmos { 1.0 } else { -1.0 };
    let mut x = vec![0.0; r.system.len()];
    for (k, terminal) in terminals(r).into_iter().enumerate() {
        x[r.batch().topology().index[k] as usize] = sign * v[terminal];
    }
    x[0] = 0.0;
    Held { r, x }
}

/// Highest voltage a transistor is meant for.
fn highest(t: &Table) -> f64 {
    match &t.card.name {
        n if n.contains("g5v0") || n.contains("20v0") => 5.5,
        n if n.contains("01v8") => 1.95,
        _ => 2.5,
    }
}

fn four_kt(t: &Table) -> f64 {
    4.0 * 1.38064852e-23 * (t.temp + 273.15)
}

/// Without a voltage along it a channel is a resistor in equilibrium, and the power of its noise
/// is `4 k T` times its conductance, whatever the model says. This holds from the closed switch
/// to the open one, and at both ends. Nor does anything lie at the ends then but the noise of
/// the resistances there: the part of the channel's noise that is a voltage in series with the
/// source would shake the gate and the body, which have nothing to do in equilibrium. What that
/// is in a circuit, up to 100 GHz, is in `crates/sumac/tests/channel_noise.rs`.
///
/// BSIM4 has a little less, for a reason of its own. It takes `Vdseff/Ids` for the resistance
/// of the channel, but the slope of `Vdseff` at zero is not 1. The function that rounds the
/// corner between `Vds` and `Vdsat` over a distance `delta` makes it `Vdsat/(Vdsat+delta)`.
#[test]
fn a_channel_at_rest_has_the_noise_of_a_resistor() {
    let (mut points, mut least, mut failures) = (0, 1.0f64, Vec::new());
    for t in &transistors() {
        let r = Rebuilt::new(t);
        let delta = t.card.params.get("delta").unwrap_or(0.01);
        for part in [-0.3, 0.0, 0.1, 0.2, 0.3, 0.4, 0.6, 0.8, 1.0] {
            for body in [0.0, -0.4] {
                let at = without_current(t, &r, [0.0, part * highest(t), 0.0, body * highest(t)]);
                let (vdsat, gds) = (at.inside("vdsat"), at.inside("gds"));
                let share = vdsat / (vdsat + delta);
                // The resistances at both ends, which have their full noise.
                let (g, _) = matrices(r.batch(), &evaluate(r.batch(), &at.x), at.x.len());
                let sources = at.sources();
                let mut ends = 0.0;
                for (k, name, label) in [(0, "drain", "rd"), (2, "source", "rs")] {
                    let conductance = -g[at.node(k)][r.names()[format!("m0#{name}").as_str()]];
                    let noise = sources.iter().find(|s| s.label == label).unwrap().white / four_kt(t);
                    if (noise - conductance).abs() > 1e-9 * conductance {
                        let vgs = part * highest(t);
                        failures.push(format!("{}, vgs {vgs:.2}: {label} has {noise:e} S of {conductance:e} S", t.title()));
                    }
                    ends += 1.0 / conductance;
                }
                let all = ends + 1.0 / gds;
                for (k, junction) in [(0, "gbd"), (2, "gbs")] {
                    for frequency in [1.0, 1e5] {
                        let (noise, conductance) = at.noise_and_conductance(k, frequency, four_kt(t));
                        // Next to a contact of 1000 S rounding errors are some 1e-13 S. And the
                        // noise of the body's resistances comes through the capacitances.
                        let close = |a: f64, b: f64| (a - b).abs() <= 1e-4 * b + 1e-12;
                        points += 1;
                        least = least.min(share);
                        // Nor may there be more, which would be a machine that runs on heat.
                        if !close(noise, (ends + share / gds) / (all * all))
                            || !close(conductance, 1.0 / all + at.inside(junction))
                            || noise > conductance * (1.0 + 1e-4) + 1e-12
                        {
                            let vgs = part * highest(t);
                            failures.push(format!(
                                "{}, vgs {vgs:.2}, terminal {k}, {frequency} Hz: noise of {noise:e} S, conductance {conductance:e} S, share {share:.4}",
                                t.title()
                            ));
                        }
                    }
                }
            }
        }
    }
    println!("{points} points, smallest share {least:.3}");
    assert!(failures.is_empty(), "{} of {points}, first ones:\n{}", failures.len(), failures[..failures.len().min(20)].join("\n"));
}

/// The part `theta` of the noise that is moved from the channel to the source makes no
/// difference at the drain while gate and body are held: `rnoib` can be anything. So it is
/// with drain and source exchanged. (At the source it makes some 1e-5 at 125 C, since the
/// leakage of the junction there feels the voltage, too.)
#[test]
fn the_part_at_the_source_makes_no_difference_at_the_drain() {
    let (mut points, mut failures) = (0, Vec::new());
    for t in &transistors() {
        let r = Rebuilt::new(t);
        let other = |rnoib: f64| {
            let mut card = t.card.clone();
            card.params.set("rnoib", rnoib);
            Rebuilt::new(&Table { kind: t.kind.clone(), columns: t.columns.clone(), instance: t.instance.clone(), rows: t.rows.clone(), card, ..*t })
        };
        let others = [other(0.0), other(5.0)];
        // With `rdsmod = 1` the resistances follow the voltage of the inner source. There a noise
        // voltage in series with one is not quite the noise current across it.
        let allowed = if t.card.params.get("rdsmod") == Some(1.0) { 0.02 } else { 1e-6 };
        // Drain, gate, source and body; the body is never above the others.
        for v in [
            [1.0, 0.6, 0.0, 0.0],
            [1.0, 1.0, 0.0, -0.3],
            [0.05, 1.0, 0.0, 0.0],
            [0.4, 0.3, 0.0, 0.0],
            [1.0, 0.1, 0.0, 0.0],
            [0.0, 0.6, 1.0, 0.0],
            [0.0, 1.0, 0.05, 0.0],
            [0.0, 0.3, 0.4, -0.3],
        ] {
            let mut at = without_current(t, &r, v.map(|v| v * highest(t)));
            let held: Vec<(usize, f64)> = (0..4).map(|k| (at.node(k), at.x[at.node(k)])).collect();
            at.x = operating_point(r.batch(), at.x.len(), &held, &[]).0;
            // The current of impact ionization follows the voltage at the source, too, and is
            // no part of these equations.
            if at.inside("isub") > 1e-10 * at.inside("id") {
                continue;
            }
            let drain = if at.inside("vds") >= 0.0 { 0 } else { 2 };
            let (noise, _) = at.noise_and_conductance(drain, 1.0, four_kt(t));
            for other in &others {
                let (same, _) = Held { r: other, x: at.x.clone() }.noise_and_conductance(drain, 1.0, four_kt(t));
                points += 1;
                if (same - noise).abs() > allowed * noise || noise <= 0.0 {
                    failures.push(format!("{} at {v:?}: noise of {noise:e} S and {same:e} S", t.title()));
                }
            }
        }
    }
    println!("{points} points");
    assert!(failures.is_empty(), "{} of {points}, first ones:\n{}", failures.len(), failures[..failures.len().min(20)].join("\n"));
}

/// What is left of zero volts between drain and source once a circuit is solved: some 1e-16 V
/// of either sign. No density may be negative there, since a run ends with that.
#[test]
fn no_noise_is_negative_at_rest() {
    let (mut points, mut failures) = (0, Vec::new());
    for t in &transistors() {
        let r = Rebuilt::new(t);
        for part in [-0.2, 0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0] {
            for vds in [1e-15, 5e-16, 3e-16, 2e-16, 1e-16, 5e-17, 1e-17] {
                for vds in [vds, -vds] {
                    let at = without_current(t, &r, [vds, part * highest(t), 0.0, 0.0]);
                    points += 1;
                    for s in at.sources() {
                        // Neither may it be something that is no number.
                        if !(s.white >= 0.0 && s.flicker >= 0.0 && s.white + s.flicker < f64::INFINITY) {
                            failures.push(format!("{}, vgs {:.2}, vds {vds:e}: {s:?}", t.title(), part * highest(t)));
                        }
                    }
                }
            }
        }
    }
    println!("{points} points");
    assert!(failures.is_empty(), "{} at {points} points, first ones:\n{}", failures.len(), failures[..failures.len().min(20)].join("\n"));
}
