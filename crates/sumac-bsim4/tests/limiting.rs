/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Limiting: a transistor asked for voltages far from the last ones is evaluated
//! closer to them, by the rules of ngspice, and continued along its tangent.

mod support;

use sumac_device::testing::{check_limiting, eval_all, Evaluated};
use sumac_device::{EvalCx, Limiting};
use support::*;

/// Transistors with every combination of internal nodes, NMOS and PMOS.
fn transistors() -> Vec<(Table, Rebuilt)> {
    let sky130 = read("sky130").into_iter().filter(|t| t.temp == 27.0 && t.kind != "ac");
    let options = read("options").into_iter().filter(|t| t.temp == 27.0 && t.kind != "ac");
    sky130.chain(options).map(|t| (Rebuilt::new(&t), t)).map(|(r, t)| (t, r)).collect()
}

/// Local unknowns behind the limiting state, with the names of their voltages in
/// ngspice, and the unknown of the inner source. The first number of the state is
/// the threshold voltage; the others are the voltages used, against the inner
/// source and with the sign they would have in an NMOS.
fn limited_nodes(r: &Rebuilt) -> (Vec<(usize, &'static str)>, usize) {
    let t = r.batch().topology();
    let named = |name: &str| (4..t.n_local).find(|&k| r.system.name(t.index[k]).ends_with(&format!("#{name}")));
    let (source, gate) = (named("source").unwrap_or(2), named("gate").unwrap_or(1));
    let mut nodes = vec![(named("drain").unwrap_or(0), "vds"), (gate, "vgs"), (named("body").unwrap_or(3), "vbs")];
    nodes.extend(named("dbody").map(|n| (n, "vdbs")));
    nodes.extend(named("sbody").map(|n| (n, "vsbs")));
    nodes.extend(named("midgate").map(|n| (n, "vgms")));
    if t.n_limit > 1 + nodes.len() {
        nodes.extend([(0, "vdes"), (2, "vses")]);
    }
    assert_eq!(t.n_limit, 1 + nodes.len());
    (nodes, source)
}

/// Compare results that were requested at `x` but evaluated at the voltages in
/// the new limiting state with the tangent at those voltages. Returns how many
/// transistors were really evaluated elsewhere.
fn check_tangent(t: &Table, r: &Rebuilt, x: &[f64], got: &Evaluated) -> usize {
    let (b, topology) = (r.batch(), r.batch().topology());
    let (rl, jl, ll) = (topology.residual_layout(), topology.jacobian_layout(), topology.limit_layout());
    let sign = if t.card.kind == sumac_circuit::ModelKind::Nmos { 1.0 } else { -1.0 };
    let (nodes, source) = limited_nodes(r);
    // No two transistors share a node, so all can move at once.
    let mut used = x.to_vec();
    for i in 0..topology.n_inst() {
        let unknown = |k: usize| topology.index[i * topology.n_local + k] as usize;
        for (k, &(node, _)) in nodes.iter().enumerate() {
            used[unknown(node)] = x[unknown(source)] + sign * got.limit[ll.at(i, k + 1)];
        }
    }
    let there = evaluate(b, &used);
    let mut internals = vec![0.0; b.internal_names().len()];
    let vth = b.internal_names().iter().position(|&n| n == "vth").unwrap();
    let mut moved = 0;
    for i in 0..topology.n_inst() {
        let unknown = |k: usize| topology.index[i * topology.n_local + k] as usize;
        let steps: Vec<f64> = (0..topology.n_local).map(|k| x[unknown(k)] - used[unknown(k)]).collect();
        moved += steps.iter().any(|s| s.abs() > 1e-9) as usize;
        let parts = [("f", &got.f, &there.f, &there.j), ("q", &got.q, &there.q, &there.jc)];
        for (what, got, there, slopes) in parts {
            for row in 0..topology.n_local {
                let (mut want, mut size) = (there[rl.at(i, row)], there[rl.at(i, row)].abs());
                for (e, _) in topology.jacobian.iter().enumerate().filter(|(_, &(r, _))| r as usize == row) {
                    let term = slopes[jl.at(i, e)] * steps[topology.jacobian[e].1 as usize];
                    want += term;
                    size += term.abs();
                }
                let got = got[rl.at(i, row)];
                assert!((got - want).abs() <= 1e-9 * size, "{}: {what}[{row}] = {got:e}, tangent {want:e}", t.title());
            }
        }
        b.internals(&at(&used), i, &mut internals);
        let (stored, now) = (got.limit[ll.at(i, 0)], internals[vth]);
        assert!((stored - now).abs() < 1e-9, "{}: stored threshold {stored}, now {now}", t.title());
    }
    moved
}

fn request(r: &Rebuilt, x: &[f64], state: &[f64], limiting: Limiting) -> Evaluated {
    eval_all(r.batch(), &EvalCx { limiting, ..at(x) }, state, 1)
}

/// Steps that ngspice restricted on its way to operating points: for the same
/// history and the same request, the voltages used must be the same. They depend
/// only on differences of voltages, so they may differ by rounding.
#[test]
fn steps_are_restricted_like_in_ngspice() {
    let mut worst = 0.0f64;
    let tables = read("limiting");
    assert!(tables.len() > 10);
    for t in &tables {
        let r = Rebuilt::new(t);
        let topology = r.batch().topology();
        let layout = topology.limit_layout();
        let sign = if t.card.kind == sumac_circuit::ModelKind::Nmos { 1.0 } else { -1.0 };
        let (nodes, _) = limited_nodes(&r);
        let column = |name: String| t.column(&name).unwrap();
        let mut x = vec![0.0; r.system.len()];
        let mut state = vec![0.0; layout.len(topology.n_blocks())];
        for (row, &i) in t.rows.iter().zip(&r.instance) {
            state[layout.at(i, 0)] = row[column("vth".into())];
            for (k, &(node, name)) in nodes.iter().enumerate() {
                state[layout.at(i, k + 1)] = row[column(format!("old({name})"))];
                // The inner source is at 0 V.
                x[topology.index[i * topology.n_local + node] as usize] = sign * row[column(format!("asked({name})"))];
            }
        }
        let restricted = request(&r, &x, &state, Limiting::On);
        for (row, &i) in t.rows.iter().zip(&r.instance) {
            for (k, &(_, name)) in nodes.iter().enumerate() {
                let (got, want) = (restricted.limit[layout.at(i, k + 1)], row[column(format!("used({name})"))]);
                worst = worst.max((got - want).abs());
                assert!((got - want).abs() < 1e-14, "{}: {name} = {got}, ngspice {want}, {row:?}", t.title());
            }
        }

        // The history of the first step is what ngspice starts from.
        let first = request(&r, &x, &state, Limiting::Start);
        let (row, i) = (&t.rows[0], r.instance[0]);
        let vth = (first.limit[layout.at(i, 0)], row[column("vth".into())]);
        assert!((vth.0 - vth.1).abs() < 1e-11, "{}: {vth:?}", t.title());
        for (k, &(_, name)) in nodes.iter().enumerate() {
            let (got, want) = (first.limit[layout.at(i, k + 1)], row[column(format!("old({name})"))]);
            assert!((got - want).abs() < 1e-14, "{}: starts at {name} = {got}, ngspice at {want}", t.title());
        }
    }
    println!("largest difference {worst:e} V");
}

/// States left by earlier iterations, and requests a few to a hundred volts away.
#[test]
fn limited_results_are_tangents() {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let (mut limited, mut all) = (0, 0);
    for (t, r) in &transistors() {
        let topology = r.batch().topology();
        let nothing = vec![0.0; topology.limit_layout().len(topology.n_blocks())];
        for size in [0.3, 3.0, 100.0] {
            let x0 = random.vector(r.system.len(), 2.0);
            let before = request(r, &x0, &nothing, Limiting::Adopt);
            let step = random.vector(x0.len(), size);
            let x: Vec<f64> = x0.iter().zip(&step).map(|(a, b)| a + b).collect();
            let got = request(r, &x, &before.limit, Limiting::On);
            let moved = check_tangent(t, r, &x, &got);
            assert_eq!(got.flags.limited, moved > 0, "{}", t.title());
            limited += moved;
            all += topology.n_inst();
        }
        let x = random.vector(r.system.len(), 5.0);
        let first = request(r, &x, &nothing, Limiting::Start);
        assert!(first.flags.limited);
        assert_eq!(check_tangent(t, r, &x, &first), topology.n_inst(), "{}", t.title());
    }
    println!("{limited} of {all} requests were limited");
    assert!(limited > all / 2);
}

/// Two requests in the same direction that end at the same limited point.
#[test]
fn distant_requests_lie_on_one_line() {
    let mut random = Random(0xd1b5_4a32_d192_ed03);
    let mut compared = 0;
    for (t, r) in &transistors() {
        let topology = r.batch().topology();
        let nothing = vec![0.0; topology.limit_layout().len(topology.n_blocks())];
        for _ in 0..10 {
            let x0 = random.vector(r.system.len(), 1.5);
            let before = request(r, &x0, &nothing, Limiting::Adopt).limit;
            let direction = random.vector(x0.len(), 100.0);
            let far = |k: f64| -> Vec<f64> { x0.iter().zip(&direction).map(|(a, b)| a + k * b).collect() };
            let (x1, x2) = (far(1.0), far(2.0));
            check_limiting(r.batch(), &before, &x1, &x2, 1e-12).unwrap_or_else(|e| panic!("{}: {e}", t.title()));
            let (s1, s2) = (request(r, &x1, &before, Limiting::On).limit, request(r, &x2, &before, Limiting::On).limit);
            let layout = topology.limit_layout();
            let same = |i: &usize| (0..topology.n_limit).all(|k| s1[layout.at(*i, k)] == s2[layout.at(*i, k)]);
            compared += (0..topology.n_inst()).filter(same).count();
        }
    }
    println!("{compared} pairs compared");
    assert!(compared > 1000);
}
