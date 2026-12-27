/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the comparisons with ngspice share. Each case is a deck that ngspice
//! has run (`ngspice/*.cir`) with its results (`*.raw`). The tests read model
//! cards and devices from the same deck, so there is one source for every number.
#![allow(dead_code)]

#[path = "../../../sumac-circuit/tests/common/raw.rs"]
pub mod raw;

use sumac_circuit::{Circuit, Device, Kind, ModelCard, ModelKind, Params, Source};
use sumac_device::testing::{eval_with_memory, Evaluated};
use sumac_device::{lower, EvalCx, Limiting, NoiseSource, System, Unknown};
use sumac_num::C64;
use std::collections::HashMap;
use std::f64::consts::TAU;

/// Read the devices of a deck, without its sources: most tests impose the
/// voltages that ngspice found. Only what the decks here use is understood,
/// such as plain numbers and `name=value`.
pub fn circuit(deck: &str) -> Circuit {
    read(deck, false)
}

/// Read a deck. `sources` tells whether to include independent sources, and
/// the switches that are controlled by one.
pub fn read(deck: &str, sources: bool) -> Circuit {
    let mut c = Circuit::new("");
    let mut lines: Vec<String> = Vec::new();
    for l in deck.lines().skip(1) {
        match l.strip_prefix('+') {
            Some(more) => lines.last_mut().unwrap().push_str(more),
            None => lines.push(l.to_string()),
        }
    }
    let end = lines.iter().position(|l| l.starts_with(".control")).unwrap();
    lines.truncate(end);
    for l in lines.iter().filter(|l| l.starts_with(".model")) {
        let words: Vec<&str> = l.split_whitespace().collect();
        let kind = match words[2] {
            "r" => ModelKind::R,
            "c" => ModelKind::C,
            "d" => ModelKind::D,
            "npn" => ModelKind::Npn,
            "pnp" => ModelKind::Pnp,
            "nmos" => ModelKind::Nmos,
            "pmos" => ModelKind::Pmos,
            "sw" => ModelKind::Sw,
            "csw" => ModelKind::Csw,
            "vswitch" => ModelKind::Vswitch,
            "iswitch" => ModelKind::Iswitch,
            other => panic!("{other}"),
        };
        c.add_model(ModelCard { name: words[1].into(), kind, params: params(&words[3..]) });
    }
    for l in &lines {
        let words: Vec<&str> = l.split_whitespace().collect();
        let Some(first) = words.first().and_then(|w| w.chars().next()) else { continue };
        let (kind, n_nodes) = match first {
            'r' => (Kind::Resistor, 2),
            'c' => (Kind::Capacitor, 2),
            'd' => (Kind::Diode, 2),
            'q' => (Kind::Bjt, 4),
            'm' => (Kind::Mosfet, 4),
            's' => (Kind::Switch, 4),
            'v' if sources => (Kind::VSource, 2),
            'i' if sources => (Kind::ISource, 2),
            'w' if sources => (Kind::Switch, 2),
            _ => continue,
        };
        // A transistor of bipolar kind has as many nodes as stand before the name of its model.
        let n_nodes = match kind {
            Kind::Bjt => words[1..].iter().position(|w| c.models.iter().any(|m| m.name == *w)).expect("a model"),
            _ => n_nodes,
        };
        let mut nodes: Vec<_> = words[1..=n_nodes].iter().map(|n| c.node(n)).collect();
        if kind == Kind::Bjt {
            nodes.resize(n_nodes.max(4), 0);
        }
        if matches!(kind, Kind::VSource | Kind::ISource) {
            let after = |name| words.iter().position(|w| *w == name).map_or(0.0, |i| words[i + 1].parse().unwrap());
            let source = Source { ac_mag: after("ac"), ..Source::dc(after("dc")) };
            c.add(Device::new(words[0], kind, &nodes).with_source(source)).unwrap();
            continue;
        }
        let mut d = Device::new(words[0], kind, &nodes);
        let mut rest = &words[n_nodes + 1..];
        if first == 'w' {
            d.controls = vec![c.find_device(rest[0]).unwrap()];
            rest = &rest[1..];
        }
        d.params = params(rest);
        for w in rest.iter().filter(|w| !w.contains('=')) {
            if let Some(m) = c.models.iter().position(|m| m.name == *w) {
                d.model = Some(m as u32);
            } else {
                match (*w, kind) {
                    ("on" | "off", _) => d.params.set("on", (*w == "on") as u32 as f64),
                    (_, Kind::Resistor) => d.params.set("r", w.parse().unwrap()),
                    (_, Kind::Capacitor) => d.params.set("c", w.parse().unwrap()),
                    _ => panic!("what is '{w}' in '{l}'?"),
                }
            }
        }
        c.add(d).unwrap();
    }
    c
}

fn params(words: &[&str]) -> Params {
    let pairs = words.iter().filter_map(|w| w.split_once('='));
    pairs.map(|(k, v)| (k, v.parse::<f64>().unwrap_or_else(|_| panic!("number {v}")))).collect()
}

/// The equations of a deck's devices at a temperature in Celsius.
pub fn system(deck: &str, temp: f64) -> System {
    let mut c = circuit(deck);
    c.options.temp = temp;
    build(&c)
}

/// The same with independent sources.
pub fn driven_system(deck: &str, temp: f64) -> System {
    let mut c = read(deck, true);
    c.options.temp = temp;
    build(&c)
}

pub fn build(c: &Circuit) -> System {
    lower(c, &sumac_models::builders()).unwrap_or_else(|e| panic!("{e}"))
}

pub fn unknown(sys: &System, name: &str) -> Unknown {
    (0..sys.len() as Unknown).find(|&u| sys.name(u) == name).unwrap_or_else(|| panic!("no unknown '{name}'"))
}

/// Sums of all devices' contributions to each equation.
pub struct Sums {
    /// Current leaving each node.
    pub f: Vec<f64>,
    pub q: Vec<f64>,
    /// Derivatives, by row and column.
    pub g: Vec<Vec<f64>>,
    pub c: Vec<Vec<f64>>,
    pub batches: Vec<Evaluated>,
}

pub fn sums(sys: &System, x: &[f64], gmin: f64) -> Sums {
    add_up(sys, x, gmin, Limiting::Off, &mut states(sys), None)
}

/// The same for the next point in time after `before`, which the devices
/// remember.
pub fn sums_after(sys: &System, x: &[f64], gmin: f64, before: &Sums) -> Sums {
    add_up(sys, x, gmin, Limiting::Off, &mut states(sys), Some(before))
}

fn states(sys: &System) -> Vec<Vec<f64>> {
    let topologies = sys.batches.iter().map(|b| b.topology());
    topologies.map(|t| vec![0.0; t.limit_layout().len(t.n_blocks())]).collect()
}

fn add_up(
    sys: &System,
    x: &[f64],
    gmin: f64,
    limiting: Limiting,
    states: &mut [Vec<f64>],
    before: Option<&Sums>,
) -> Sums {
    let n = sys.len();
    assert!(x.len() == n && x[0] == 0.0);
    let mut s =
        Sums { f: vec![0.0; n], q: vec![0.0; n], g: vec![vec![0.0; n]; n], c: vec![vec![0.0; n]; n], batches: vec![] };
    for e in &sys.stamps {
        let (r, c) = (e.row as usize, e.col as usize);
        s.f[r] += e.g * x[c];
        s.q[r] += e.c * x[c];
        s.g[r][c] += e.g;
        s.c[r][c] += e.c;
    }
    for source in &sys.sources {
        for &(row, weight) in &source.rows {
            s.f[row as usize] += weight * source.source.dc_value();
        }
    }
    let cx = EvalCx { x, from: &[], time: 0.0, charges: true, derivatives: true, limiting, gmin };
    for (k, (b, state)) in sys.batches.iter().zip(states).enumerate() {
        let t = b.topology();
        let memory = match before {
            Some(before) => before.batches[k].memory.clone(),
            None => vec![0.0; t.memory_layout().len(t.n_blocks())],
        };
        let r = eval_with_memory(b.as_ref(), &cx, state, &memory, usize::MAX);
        state.copy_from_slice(&r.limit);
        for i in 0..t.n_inst() {
            let index = &t.index[i * t.n_local..][..t.n_local];
            for (k, &u) in index.iter().enumerate() {
                s.f[u as usize] += r.f[t.residual_layout().at(i, k)];
                s.q[u as usize] += r.q[t.residual_layout().at(i, k)];
            }
            for (e, &(row, col)) in t.jacobian.iter().enumerate() {
                let (row, col) = (index[row as usize] as usize, index[col as usize] as usize);
                s.g[row][col] += r.j[t.jacobian_layout().at(i, e)];
                s.c[row][col] += r.jc[t.jacobian_layout().at(i, e)];
            }
        }
        s.batches.push(r);
    }
    s
}

/// Newton's method from a cold start with nothing but the devices' own
/// limiting. Returns the solution and the number of iterations.
pub fn operating_point(sys: &System, gmin: f64) -> (Vec<f64>, usize) {
    let mut x = vec![0.0; sys.len()];
    let mut states = states(sys);
    for k in 0..200 {
        let s = add_up(sys, &x, gmin, if k == 0 { Limiting::Start } else { Limiting::On }, &mut states, None);
        let limited = s.batches.iter().any(|b| b.flags.limited);
        let step = solve(sys, &s, 0.0, false, s.f.iter().map(|f| C64::from(-f)).collect());
        assert!(step.iter().all(|s| s.re.is_finite()), "not finite in iteration {k}");
        let mut change = 0.0f64;
        for (x, step) in x.iter_mut().zip(&step) {
            *x += step.re;
            change = change.max(step.re.abs());
        }
        if !limited && change < 1e-9 {
            return (x, k + 1);
        }
    }
    panic!("no convergence");
}

/// Numbers between `lo` and `hi`, the same ones in every run.
pub fn scatter(seed: &mut u64, lo: f64, hi: f64) -> f64 {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    lo + (hi - lo) * (*seed >> 11) as f64 / (1u64 << 53) as f64
}

/// Internal values of every device, by device name and then by their own.
pub fn internals(c: &Circuit, sys: &System, x: &[f64], gmin: f64) -> HashMap<String, HashMap<&'static str, f64>> {
    let cx = EvalCx { x, from: &[], time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin };
    let mut all = HashMap::new();
    for b in &sys.batches {
        for (i, &device) in b.topology().devices.iter().enumerate() {
            let mut values = vec![f64::NAN; b.internal_names().len()];
            b.internals(&cx, i, &mut values);
            let named = b.internal_names().iter().copied().zip(values).collect();
            all.insert(c.devices[device as usize].name.clone(), named);
        }
    }
    all
}

/// Voltages of all unknowns at row `k` of a plot, matched by name. Unknowns
/// that ngspice does not have stay zero.
pub fn voltages(sys: &System, plot: &raw::Plot, k: usize) -> Vec<f64> {
    let mut x = vec![0.0; sys.len()];
    for (u, x) in x.iter_mut().enumerate().skip(1) {
        let name = sys.name(u as Unknown).replace("#collector", "#collcx");
        let current = name.strip_suffix("#branch").map(|device| format!("i({device})"));
        let candidates = [Some(format!("v({name})")), current, Some(name)];
        let column = candidates.into_iter().flatten().find(|c| plot.columns.contains(c));
        if let Some(c) = column {
            *x = plot.real(&c)[k];
        }
    }
    x
}

/// Solve `(G + j omega C) y = b` for the circuit linearised in `s`, or the same
/// with the transposed matrix.
fn solve(sys: &System, s: &Sums, f: f64, transposed: bool, mut b: Vec<C64>) -> Vec<C64> {
    let n = sys.len();
    let mut a = vec![vec![C64::from(0.0); n]; n];
    for r in 0..n {
        for c in 0..n {
            let y = C64::new(s.g[r][c], TAU * f * s.c[r][c]);
            *(if transposed { &mut a[c][r] } else { &mut a[r][c] }) = y;
        }
    }
    // Ground, and unknowns that nothing in the deck touches.
    for k in 0..n {
        a[k][0] = C64::from(0.0);
        if k == 0 || a[k].iter().all(|y| y.abs() == 0.0) {
            a[k] = vec![C64::from(0.0); n];
            (a[k][k], b[k]) = (C64::from(1.0), C64::from(0.0));
        }
    }
    for k in 0..n {
        let pivot = (k..n).max_by(|&i, &j| a[i][k].abs().total_cmp(&a[j][k].abs())).unwrap();
        a.swap(k, pivot);
        b.swap(k, pivot);
        for r in k + 1..n {
            let factor = a[r][k] / a[k][k];
            for c in k..n {
                let y = a[k][c];
                a[r][c] -= factor * y;
            }
            let y = b[k];
            b[r] -= factor * y;
        }
    }
    for k in (0..n).rev() {
        for c in k + 1..n {
            let y = a[k][c] * b[c];
            b[k] -= y;
        }
        b[k] = b[k] / a[k][k];
    }
    b
}

/// Small-signal response of every unknown to the sources' AC values.
pub fn ac(sys: &System, s: &Sums, f: f64) -> Vec<C64> {
    let mut b = vec![C64::from(0.0); sys.len()];
    for source in &sys.sources {
        for &(row, weight) in &source.rows {
            b[row as usize] -= C64::from(weight * source.source.ac_mag);
        }
    }
    solve(sys, s, f, false, b)
}

/// The same to a current of 1 A from the first unknown to the second.
pub fn ac_between(sys: &System, s: &Sums, f: f64, from: usize, to: usize) -> Vec<C64> {
    let mut b = vec![C64::from(0.0); sys.len()];
    b[from] -= C64::from(1.0);
    b[to] += C64::from(1.0);
    solve(sys, s, f, false, b)
}

/// Noise voltage density at an unknown, in V/sqrt(Hz).
pub fn noise(sys: &System, s: &Sums, x: &[f64], gmin: f64, f: f64, out: Unknown) -> f64 {
    noise_with(sys, s, x, gmin, f, out, |n, _| n.white)
}

/// The same as ngspice has it. For the shot noise of a current it takes `2 q |i|`. But a current
/// is the difference of two streams, one in each direction, and the noise goes with their sum.
/// It also counts what flows through `gmin`, which is no part of the device. `current` gets the
/// label of a generator and the internal values of its device. If it is one of that kind, it
/// returns the `i` that ngspice takes, zero if ngspice does not have that generator.
///
/// So a comparison is about all the rest: the other generators, the flicker noise, and the way
/// of each to the output. What the shot noise is, other tests hold against closed forms.
pub fn noise_of_ngspice(
    sys: &System,
    s: &Sums,
    x: &[f64],
    gmin: f64,
    f: f64,
    out: Unknown,
    current: impl Fn(&str, &dyn Fn(&str) -> f64) -> Option<f64>,
) -> f64 {
    noise_with(sys, s, x, gmin, f, out, |n, internal| {
        current(n.label, internal).map_or(n.white, |i| 2.0 * 1.6021766208e-19 * i.abs())
    })
}

/// Noise with a white part of each generator of a device that `white` makes from the generator
/// and the internal values of the device.
fn noise_with(
    sys: &System,
    s: &Sums,
    x: &[f64],
    gmin: f64,
    f: f64,
    out: Unknown,
    white: impl Fn(&NoiseSource, &dyn Fn(&str) -> f64) -> f64,
) -> f64 {
    let mut b = vec![C64::from(0.0); sys.len()];
    b[out as usize] = C64::from(1.0);
    let gain = solve(sys, s, f, true, b);
    let power = |from: Unknown, to: Unknown| (gain[from as usize] - gain[to as usize]).norm_sq();
    let mut sum: f64 = sys.noise.iter().map(|n| n.density(x, f) * power(n.from, n.to)).sum();
    let cx = EvalCx { x, from: &[], time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin };
    for b in &sys.batches {
        let t = b.topology();
        for i in 0..t.n_inst() {
            let mut found = Vec::new();
            b.noise(&cx, i, &mut found);
            let index = &t.index[i * t.n_local..][..t.n_local];
            let mut values = vec![f64::NAN; b.internal_names().len()];
            b.internals(&cx, i, &mut values);
            let internal = |name: &str| values[b.internal_names().iter().position(|n| *n == name).unwrap()];
            for n in found {
                let density = white(&n, &internal) + n.flicker / f.powf(n.exponent);
                sum += density * power(index[n.from as usize], index[n.to as usize]);
            }
        }
    }
    sum.sqrt()
}

pub fn assert_close(got: f64, want: f64, relative: f64, absolute: f64, what: &str) {
    let error = (got - want).abs();
    assert!(
        error <= relative * want.abs() + absolute,
        "{what}: {got:e} instead of {want:e}, off by {:.1e} relative, {error:.1e} absolute",
        error / want.abs()
    );
}
