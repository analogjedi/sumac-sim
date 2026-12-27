/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! VBIC transistors, levels 4 and 9. The names C1 to C21, N1 to N6 and H10 to H18 count the
//! rules of the model, its noise and its heat that are tested: those that need the program are in
//! `crates/sumac-cli/tests/vbic.rs`.

mod common;

use common::{
    ac, ac_between, assert_close, build, circuit, driven_system, internals, noise, operating_point, raw, scatter,
    sums, unknown, Sums,
};
use sumac_circuit::{Circuit, ModelKind};
use sumac_device::testing::{check_batch, check_bend, check_limiting, eval_all, Checks};
use sumac_device::{check_paths, lower, AtEnd, EvalCx, Limiting, System};
use std::collections::HashMap;

const DECK: &str = include_str!("ngspice/vbic.cir");
const PARAMETERS: &str = include_str!("ngspice/vbic_parameters.cir");
/// `GMIN` and the tolerances of the decks.
const GMIN: f64 = 1e-15;
const RELTOL: f64 = 1e-9;
const VNTOL: f64 = 1e-11;
const TEMPERATURES: [f64; 3] = [-40.0, 27.0, 125.0];
/// Without the points at which everything is 0, the transistors, points and temperatures.
const POINTS: usize = 38;

fn plots() -> Vec<raw::Plot> {
    let plots = raw::read(include_bytes!("ngspice/vbic.raw"));
    assert_eq!(plots.len(), 3);
    plots
}

fn is_pnp(c: &Circuit, device: usize) -> bool {
    c.models[c.devices[device].model.unwrap() as usize].kind == ModelKind::Pnp
}

/// The unknown of an inner node, or the terminal outside when there is no resistance between.
fn inner(sys: &System, q: &str, node: &str, terminal: &str) -> usize {
    let name = format!("{q}#{node}");
    let found = (1..sys.len()).find(|&u| sys.name(u as u32) == name);
    found.unwrap_or_else(|| if terminal == "e" { 0 } else { unknown(sys, &format!("{terminal}{}", &q[1..])) as usize })
}

/// The voltages of row `k` that ngspice found, inner nodes included. All terminals follow the
/// same three voltages, turned round for a pnp.
fn bias(c: &Circuit, sys: &System, plot: &raw::Plot, k: usize) -> Vec<f64> {
    let mut x = vec![0.0; sys.len()];
    for (u, x) in x.iter_mut().enumerate().skip(1) {
        let name = sys.name(u as u32);
        if name.contains('#') && !name.contains("#transport") {
            *x = plot.real(&format!("v({name})"))[k];
        }
    }
    for (i, d) in c.devices.iter().enumerate() {
        for terminal in ["c", "b", "s"] {
            let v = plot.real(&format!("v({terminal}0)"))[k];
            x[unknown(sys, &format!("{terminal}{}", &d.name[1..])) as usize] = if is_pnp(c, i) { -v } else { v };
        }
    }
    settle_delays(sys, &mut x);
    x
}

/// ngspice has other unknowns for the delay. When nothing changes with time the delayed
/// current is the undelayed one.
fn settle_delays(sys: &System, x: &mut [f64]) {
    let s = sums(sys, x, GMIN);
    for u in (1..sys.len()).filter(|&u| sys.name(u as u32).ends_with("#transport")) {
        x[u] -= s.f[u] / s.g[u][u];
    }
}

/// Hold the currents of all transistors in row `k` against those of ngspice: those of the
/// terminals, and that nothing is left over at an inner node. Returns how many inner nodes
/// ngspice itself had not balanced: it stops when its next step is below its tolerances.
fn compare_currents(c: &Circuit, sys: &System, plot: &raw::Plot, k: usize, x: &[f64]) -> usize {
    let mut unbalanced = 0;
    let plain = sums(sys, x, GMIN);
    for d in &c.devices {
        let n = &d.name[1..];
        // ngspice has the same gmin whatever the size of a transistor.
        let size = d.params.get_or("area", 1.0) * d.params.get_or("m", 1.0);
        let scaled = (size != 1.0).then(|| sums(sys, x, GMIN / size));
        let s = scaled.as_ref().unwrap_or(&plain);
        // And it has one more inside the collector, which is no conductance between two nodes.
        let at = |node: &str, terminal: &str| inner(sys, &d.name, node, terminal);
        let (cx, ci, bi) = (at("collector", "c"), at("collci", ""), at("basebi", ""));
        let extra = GMIN * (2.0 * x[bi] - 2.0 * x[ci]);
        let sum = |u: usize| s.f[u] + if u == cx { extra } else if u == ci { -extra } else { 0.0 };

        let theirs = ["c", "b", "s"].map(|t| -plot.real(&format!("i(e{t}{n})"))[k]);
        let emitter = -theirs.iter().sum::<f64>();
        let largest = theirs.iter().fold(emitter.abs(), |m, i| m.max(i.abs()));
        // A voltage has 16 digits, which matters across a small resistance.
        let rounding = |u: usize| 1e-15 * s.g[u].iter().zip(x).map(|(g, x)| (g * x).abs()).sum::<f64>();
        let what = |of: &str| format!("current of {of} of {} in row {k}, {} C", d.name, c.options.temp);
        for (t, want) in ["c", "b", "s"].iter().zip(theirs) {
            let u = unknown(sys, &format!("{t}{n}")) as usize;
            assert_close(sum(u), want, 0.0, 1e-9 * largest + 1e-18 + rounding(u), &what(t));
        }
        let own = format!("{}#", d.name);
        for u in (1..sys.len()).filter(|&u| sys.name(u as u32).starts_with(&own)) {
            let node = sys.name(u as u32);
            if !node.contains("#transport") && sum(u).abs() > 1e-9 * largest + 1e-18 + rounding(u) {
                let one_step = s.g[u].iter().zip(x).map(|(g, x)| g.abs() * (RELTOL * x.abs() + VNTOL)).sum::<f64>();
                assert_close(sum(u), 0.0, 0.0, one_step, &what(node));
                unbalanced += 1;
            }
        }
    }
    unbalanced
}

/// C5, C10: at the voltages that ngspice found, the same current in every terminal of twelve
/// transistors, and nothing left over at any inner node. Among them are transistors at a
/// temperature of their own. Each point stands in the file twice, see the deck.
#[test]
fn c5_currents_equal_those_of_ngspice() {
    let mut c = circuit(DECK);
    let (mut unbalanced, mut points) = (0, 0);
    for (plot, temp) in plots().iter().zip(TEMPERATURES) {
        c.options.temp = temp;
        let sys = build(&c);
        for k in (1..plot.len()).step_by(2) {
            let x = bias(&c, &sys, plot, k);
            if ["c", "b", "s"].iter().any(|t| x[unknown(&sys, &format!("{t}1")) as usize] != 0.0) {
                unbalanced += compare_currents(&c, &sys, plot, k, &x);
                points += 1;
            }
        }
    }
    assert_eq!(points, 3 * POINTS);
    assert!(unbalanced <= 20, "{unbalanced} of some 8000 inner nodes");
}

/// The outputs of the model whose names ngspice has too.
const OUTPUTS: [&str; 18] = [
    "ic", "ib", "ie", "is", "p", "gm", "go", "gpi", "gmu", "gx", "cbe", "cbex", "cbc", "cbcx", "cbep", "cbcp", "qbe",
    "qbc",
];

fn column(q: &str, output: &str) -> String {
    match output {
        "ic" | "ib" | "ie" | "is" => format!("i(@{q}[{output}])"),
        _ => format!("@{q}[{output}]"),
    }
}

/// C16: every output that ngspice gives too, but `gm` and `go` where the current is delayed:
/// ngspice leaves the delayed part out. The two voltages stand in the unknowns.
#[test]
fn c16_outputs_equal_those_of_ngspice() {
    let mut c = circuit(DECK);
    for (plot, temp) in plots().iter().zip(TEMPERATURES) {
        c.options.temp = temp;
        let sys = build(&c);
        for k in (1..plot.len()).step_by(2) {
            let x = bias(&c, &sys, plot, k);
            let all = internals(&c, &sys, &x, GMIN);
            for (i, d) in c.devices.iter().enumerate().take(9) {
                let ours = &all[&d.name];
                let theirs = |output: &str| plot.real(&column(&d.name, output))[k];
                let currents = ["ic", "ib", "ie", "is"].map(|o| theirs(o).abs());
                let largest = currents.into_iter().fold(0.0, f64::max);
                // The slopes of the transport current are differences of two parts.
                let slope = theirs("gm").abs().max(theirs("go").abs()).max(theirs("gpi").abs());
                let size = d.params.get_or("area", 1.0) * d.params.get_or("m", 1.0);
                let gmin = 2.0 * GMIN * size;
                for output in OUTPUTS {
                    let floor = match output {
                        "gm" | "go" if d.name == "q1" => {
                            let floor = 1e-7 * all["q2"]["gm"].abs().max(all["q2"]["go"].abs()) + 1e-20;
                            assert_close(ours[output], all["q2"][output], 0.0, floor, "with a delay");
                            continue;
                        }
                        "ic" | "ib" | "ie" | "is" => 1e-9 * largest + 1e-18 + 11.0 * gmin,
                        "p" => 1e-9 * 11.0 * largest + 1e-17 + 220.0 * gmin,
                        "gm" | "go" | "gpi" | "gmu" => 1e-9 * slope + gmin,
                        "gx" => 0.0,
                        _ => 1e-24,
                    };
                    let what = format!("{output} of {} in row {k}, {temp} C", d.name);
                    assert_close(ours[output], theirs(output), 1e-9, floor, &what);
                }
                let sign = if is_pnp(&c, i) { -1.0 } else { 1.0 };
                let at = |node: &str, terminal: &str| sign * x[inner(&sys, &d.name, node, terminal)];
                assert_close(ours["vbe"], at("basebi", "") - at("emitter", "e"), 1e-15, 0.0, "vbe");
                assert_close(ours["vbc"], at("basebi", "") - at("collci", ""), 1e-15, 0.0, "vbc");
            }
        }
    }
}

/// C6: every parameter with an effect, but `td`, moves the currents or the charges as it does
/// in ngspice, and by enough for the comparison to see. `cbeo` and `cbco` are compared by the
/// charges of the terminals.
#[test]
fn c6_each_parameter_does_what_it_does_in_ngspice() {
    let c = circuit(PARAMETERS);
    let mut c = c;
    c.options.temp = 70.0;
    let plots = raw::read(include_bytes!("ngspice/vbic_parameters.raw"));
    let sys = build(&c);
    let plot = &plots[0];
    let mut seen: HashMap<String, f64> = HashMap::new();
    let mut unbalanced = 0;
    for k in (1..plot.len()).step_by(2) {
        let x = bias(&c, &sys, plot, k);
        let all = internals(&c, &sys, &x, GMIN);
        unbalanced += compare_currents(&c, &sys, plot, k, &x);
        for d in &c.devices {
            let theirs = |q: &str, output: &str| plot.real(&column(q, output))[k];
            for output in &OUTPUTS[10..] {
                let what = format!("{output} of {} in row {k}", c.models[d.model.unwrap() as usize].name);
                assert_close(all[&d.name][output], theirs(&d.name, output), 1e-9, 1e-24, &what);
            }
            let current = |q: &str, t: &str| plot.real(&format!("i(e{t}{})", &q[1..]))[k];
            let largest = ["c", "b", "s"].iter().fold(0.0, |m, t| f64::max(m, current("q1", t).abs()));
            // Not what the tolerance lets pass.
            let moved = |a: f64, b: f64| if (a - b).abs() < 1e-8 * largest { 0.0 } else { (a - b).abs() / b.abs() };
            let charge = |a: f64, b: f64| if a == b { 0.0 } else { (a - b).abs() / b.abs() };
            let by = (["c", "b", "s"].iter().map(|t| moved(current(&d.name, t), current("q1", t))))
                .chain(OUTPUTS[10..].iter().map(|o| charge(theirs(&d.name, o), theirs("q1", o))))
                .fold(0.0, f64::max);
            let name = c.models[d.model.unwrap() as usize].name.trim_end_matches('_').to_string();
            let most = seen.entry(name).or_default();
            *most = most.max(by);
        }
    }
    assert!(unbalanced <= 10, "{unbalanced} inner nodes");
    let blind: Vec<_> = seen.iter().filter(|(_, by)| **by < 1e-6).map(|(name, _)| name.as_str()).collect();
    let mut blind = blind;
    blind.sort();
    // The first is the card that nothing was changed on. The constant capacitances carry no
    // current here: they are tested below.
    assert_eq!(blind, ["cbco", "cbeo", "steady"]);
    assert_eq!(seen.len(), 100);
}

/// What the devices of a small deck say at `x`, which is given by the names of the unknowns.
fn look(deck: &str, temp: f64, gmin: f64, at: impl Fn(&str) -> f64) -> (System, Vec<f64>, Sums) {
    let mut c = circuit(&format!("\n{deck}\n.control\n"));
    c.options.temp = temp;
    let sys = build(&c);
    let mut x: Vec<f64> = (0..sys.len()).map(|u| if u == 0 { 0.0 } else { at(sys.name(u as u32)) }).collect();
    settle_delays(&sys, &mut x);
    let s = sums(&sys, &x, gmin);
    (sys, x, s)
}

/// The text of a card in the deck, without the word `.model`, the name and the kind.
fn card(name: &str) -> String {
    let lines: Vec<&str> = DECK.lines().collect();
    let first = lines.iter().position(|l| l.starts_with(&format!(".model {name} "))).unwrap();
    let rest = lines[first + 1..].iter().take_while(|l| l.starts_with('+')).map(|l| &l[1..]);
    let words = lines[first].split_whitespace().skip(3).collect::<Vec<_>>().join(" ");
    std::iter::once(words.as_str()).chain(rest).collect::<Vec<_>>().join(" ")
}

/// Voltages of the nodes of a transistor with the terminals c b 0 s, in several regions. Those
/// inside lie a little off, so that every resistance carries a current.
const REGIONS: [[f64; 3]; 8] = [
    [2.0, 0.8, 0.0],
    [2.0, 1.1, 0.0],
    [0.1, 0.8, 0.0],
    [-0.8, 0.0, -2.0],
    [10.0, 0.7, -2.0],
    [0.0, -5.2, 0.0],
    [0.0, 0.0, 0.7],
    [1.0, 0.0, 0.0],
];

fn near([c, b, s]: [f64; 3]) -> impl Fn(&str) -> f64 {
    move |name| match name.split_once('#').map_or(name, |n| n.1) {
        "c" => c,
        "b" => b,
        "s" => s,
        "collector" => c - 0.013,
        "base" => b - 0.011,
        "emitter" => 0.007,
        "substrate" => s + 0.003,
        "collci" => c - 0.071,
        "basebi" => b - 0.029,
        "basebp" => c - 0.005,
        _ => 0.0,
    }
}

fn bits(s: &Sums) -> Vec<u64> {
    let slopes = s.g.iter().chain(&s.c).flatten();
    s.f.iter().chain(&s.q).chain(slopes).map(|v| (v + 0.0).to_bits()).collect()
}

fn same_everywhere(a: &str, b: &str) {
    for temp in TEMPERATURES {
        for region in REGIONS {
            let one = |deck: &str| bits(&look(deck, temp, GMIN, near(region)).2);
            assert_eq!(one(a), one(b), "{a}\n{b}\nat {region:?}, {temp} C");
        }
    }
}

/// C2: the other names of twelve parameters.
#[test]
fn c2_other_names_mean_the_same() {
    let base = "level=4 is=1e-17 rbx=10 rcx=10 cje=1e-14 cjc=1e-14 vo=1 gamm=1e-11 rci=50";
    for (other, name, value) in [
        ("cbc0", "cbco", 1e-15),
        ("cbe0", "cbeo", 1e-15),
        ("qc0", "qco", 1e-14),
        ("tref", "tnom", 40.0),
        ("v0", "vo", 2.0),
        ("xrb", "xrbx", 1.1),
        ("xrc", "xrcx", 1.2),
        ("xv0", "xvo", 1.3),
        ("bvbc", "vbc_max", 5.0),
        ("bvbe", "vbe_max", 5.0),
        ("bvce", "vce_max", 5.0),
        ("bvsub", "vsub_max", 5.0),
    ] {
        let deck = |name: &str| format!(".model x npn {base} {name}={value}\nq1 c b 0 s x");
        same_everywhere(&deck(other), &deck(name));
    }
}

/// C3: what a card leaves out has the default of ngspice. Resistances of 0 are not among them:
/// one that is given has 0.01 ohms at least.
#[test]
fn c3_defaults() {
    let all = "afn=1 ajc=-0.5 aje=-0.5 ajs=-0.5 art=0.1 avc1=0 avc2=0 bfn=1 cbco=0 cbeo=0 ccso=0 cjc=0 cjcp=0 cje=0 \
        cjep=0 cth=0 dear=0 dtemp=0 ea=1.12 eaic=1.12 eaie=1.12 eais=1.12 eanc=1.12 eane=1.12 eans=1.12 eap=1.12 ebbe=0 \
        fc=0.9 gamm=0 hrcf=1 ibbe=1e-06 ibci=1e-16 ibcip=0 ibcn=0 ibcnp=0 ibei=1e-18 ibeip=0 iben=0 ibenp=0 ikf=0 ikp=0 \
        ikr=0 is=1e-16 isp=0 isrr=1 itf=0 kfn=0 mc=0.33 me=0.33 ms=0.33 nbbe=1 nci=1 ncip=1 ncn=2 ncnp=2 nei=1 nen=2 \
        nf=1 nfp=1 nkf=0.5 nr=1 pc=0.75 pe=0.75 ps=0.75 qbm=0 qco=0 qtf=0 rbi=0.1 rbp=0.1 rci=0.1 rth=0 tavc=0 td=0 \
        tf=0 tnbbe=0 tnf=0 tnom=27 tr=0 tvbbe1=0 tvbbe2=0 vbbe=0 vef=0 ver=0 vers=1.2 vo=0 vref=0 vrt=0 vtf=0 wbe=1 \
        wsp=1 xii=3 xikf=0 xin=3 xis=3 xisr=0 xrbi=0 xrbp=0 xrbx=0 xrci=0 xrcx=0 xre=0 xrs=0 xtf=0 xvo=0";
    assert_eq!(all.split_whitespace().count(), 109 - 5);
    let written = format!(".model x npn level=4 {all}\nq1 c b 0 s x");
    same_everywhere(".model x npn level=4\nq1 c b 0 s x", &written);
    // Both levels are the same model.
    let of = |level: u32| format!(".model x npn {} level={level}\nq1 c b 0 s x", card("full").replace("level=4", ""));
    same_everywhere(&of(4), &of(9));
}

/// C4: resistances.
#[test]
fn c4_resistances_have_a_least_value() {
    let deck = |r: &str| format!(".model x npn level=4 cje=1e-14 isp=1e-17 {r}\nq1 c b 0 s x");
    for name in ["rcx", "rci", "rbx", "rbi", "re", "rs", "rbp"] {
        same_everywhere(&deck(&format!("{name}=0")), &deck(&format!("{name}=0.01")));
        same_everywhere(&deck(&format!("{name}=0.003")), &deck(&format!("{name}=0.01")));
    }
    for name in ["rci", "rbi", "rbp"] {
        same_everywhere(&deck(""), &deck(&format!("{name}=0.1")));
    }
    // The other four have no node inside when they are left out.
    let nodes = |r: &str| look(&deck(r), 27.0, 0.0, |_| 0.0).0.len();
    assert_eq!(nodes(""), 4 + 3);
    assert_eq!(nodes("rcx=1 rbx=1 re=1 rs=1"), 4 + 7);
    assert_eq!(nodes("rcx=1 rbx=1 re=1 rs=1 td=1e-12"), 4 + 9);
}

/// C1: a substrate that is not named is ground.
#[test]
fn c1_three_nodes_are_four_with_the_substrate_grounded() {
    let mut c = circuit(&format!("\n.model x npn {}\nq1 c b 0 0 x\n.control\n", card("full")));
    let mut results = Vec::new();
    for nodes in [4, 3] {
        c.devices[0].nodes.truncate(nodes);
        // The reader of netlists adds the node.
        c.devices[0].nodes.resize(4, 0);
        let sys = build(&c);
        let mut x: Vec<f64> = (0..sys.len()).map(|u| near(REGIONS[0])(sys.name(u as u32))).collect();
        x[0] = 0.0;
        results.push(bits(&sums(&sys, &x, GMIN)));
    }
    assert_eq!(results[0], results[1]);
}

/// C11: a pnp is the npn with all voltages and currents turned round.
#[test]
fn c11_pnp_mirrors_npn() {
    for name in ["full", "steady", "plain", "qs", "sub", "bd", "bare", "least"] {
        for temp in TEMPERATURES {
            for region in REGIONS {
                let of = |kind: &str, sign: f64| {
                    let deck = format!(".model x {kind} {}\nq1 c b 0 s x", card(name));
                    look(&deck, temp, GMIN, |n| sign * near(region)(n))
                };
                let ((_, _, n), (_, _, p)) = (of("npn", 1.0), of("pnp", -1.0));
                let what = format!("{name} at {region:?}, {temp} C");
                for (n, p) in n.f.iter().chain(&n.q).zip(p.f.iter().chain(&p.q)) {
                    assert_close(-p, *n, 1e-12, 0.0, &what);
                }
                let slopes = |s: &Sums| s.g.iter().chain(&s.c).flatten().copied().collect::<Vec<_>>();
                for (n, p) in slopes(&n).into_iter().zip(slopes(&p)) {
                    assert_close(p, n, 1e-12, 0.0, &what);
                }
            }
        }
    }
}

/// C12: one transistor of twice the area with `m=3` is six side by side.
#[test]
fn c12_area_and_multiplier_mean_parallel_devices() {
    for name in ["full", "qs", "sub", "bd"] {
        for region in REGIONS {
            let of = |more: &str| {
                let deck = format!(".model x npn {}\nq1 c b 0 s x {more}", card(name));
                look(&deck, 27.0, GMIN, near(region))
            };
            let ((sys, _, six), (_, _, one)) = (of("area=2 m=3"), of(""));
            let currents = |u: &usize| !sys.name(*u as u32).contains("#transport_");
            for u in (0..sys.len()).filter(currents) {
                let what = format!("{name}: {} at {region:?}", sys.name(u as u32));
                // What stays is the difference of currents into a node.
                let size: f64 = six.g[u].iter().zip(near_all(&sys, region)).map(|(g, x)| (g * x).abs()).sum();
                assert_close(six.f[u], 6.0 * one.f[u], 1e-12, 1e-13 * size, &what);
                assert_close(six.q[u], 6.0 * one.q[u], 1e-12, 1e-27, &what);
            }
        }
    }
    let gone = circuit("\n.model x npn level=4\nq1 c b 0 s x m=0\n.control\n");
    assert!(build(&gone).batches.is_empty());
}

fn near_all(sys: &System, region: [f64; 3]) -> Vec<f64> {
    (0..sys.len()).map(|u| if u == 0 { 0.0 } else { near(region)(sys.name(u as u32)) }).collect()
}

/// C13: every number is finite however far Newton's method goes astray.
#[test]
fn c13_all_numbers_are_finite() {
    let mut seed = 7;
    let mut c = circuit(DECK);
    for temp in [-100.0, 27.0, 500.0] {
        c.options.temp = temp;
        let sys = build(&c);
        for round in 0..400 {
            let reach = [1.0, 10.0, 100.0][round % 3];
            let x: Vec<f64> = (0..sys.len()).map(|u| if u == 0 { 0.0 } else { scatter(&mut seed, -reach, reach) }).collect();
            let s = sums(&sys, &x, 1e-12);
            let slopes = s.g.iter().chain(&s.c).flatten();
            for (k, v) in s.f.iter().chain(&s.q).chain(slopes).enumerate() {
                assert!(v.is_finite(), "number {k} is {v} at {temp} C within {reach} V");
            }
        }
    }
}

/// C14: `gmin` lies across five junctions, scaled with the size of the transistor, and nowhere
/// else.
#[test]
fn c14_gmin_lies_across_the_junctions() {
    for region in REGIONS {
        let deck = format!(".model x npn {}\nq1 c b 0 s x area=2 m=3", card("plain"));
        let with = |gmin: f64| look(&deck, 27.0, gmin, near(region));
        let ((sys, x, much), (_, _, little)) = (with(1e-9), with(1e-15));
        let at = |node: &str| unknown(&sys, node) as usize;
        let [bx, ei, si, ci, bi, bp] = ["q1#base", "q1#emitter", "s", "q1#collci", "q1#basebi", "q1#basebp"].map(at);
        let mut want = vec![0.0; sys.len()];
        for (p, n) in [(bi, ei), (bx, ei), (bi, ci), (bx, bp), (si, bp)] {
            let i = 6.0 * (1e-9 - 1e-15) * (x[p] - x[n]);
            want[p] += i;
            want[n] -= i;
        }
        for (u, want) in want.into_iter().enumerate() {
            let what = format!("gmin at {} at {region:?}", sys.name(u as u32));
            let size: f64 = little.g[u].iter().zip(&x).map(|(g, x)| (g * x).abs()).sum();
            assert_close(much.f[u] - little.f[u], want, 1e-12, 1e-12 * size, &what);
        }
        assert_eq!(much.q, little.q);
    }
}

/// C9, at rest: the delay changes no current that does not change with time.
#[test]
fn c9_a_delay_changes_nothing_at_rest() {
    for region in REGIONS {
        let of = |td: &str| {
            let deck = format!(".model x npn {} {td}\nq1 c b 0 s x", card("steady"));
            let (sys, _, s) = look(&deck, 27.0, GMIN, near(region));
            (sys, s)
        };
        let ((sys, delayed), (plain, steady)) = (of("td=2e-11"), of(""));
        for u in 1..plain.len() {
            let same = unknown(&sys, plain.name(u as u32)) as usize;
            let size: f64 = steady.g[u].iter().map(|g| g.abs()).sum();
            assert_close(delayed.f[same], steady.f[u], 1e-12, 1e-14 * size, plain.name(u as u32));
        }
    }
}

/// C6 for the constant capacitances: between the terminals, not the inner nodes.
#[test]
fn constant_capacitances_lie_between_the_terminals() {
    let of = |more: &str| {
        let deck = format!(".model x npn level=4 rcx=10 rbx=10 re=10 cje=1e-14 {more}\nq1 c b e s x area=3");
        look(&deck, 27.0, GMIN, |n| if n == "e" { 0.1 } else { near(REGIONS[0])(n) })
    };
    let ((sys, x, with), (_, _, without)) = (of("cbeo=2e-15 cbco=5e-15"), of(""));
    let [c, b, e] = ["c", "b", "e"].map(|n| unknown(&sys, n) as usize);
    let (be, bc) = (6e-15 * (x[b] - x[e]), 15e-15 * (x[b] - x[c]));
    let mut want = vec![0.0; sys.len()];
    (want[c], want[b], want[e]) = (-bc, be + bc, -be);
    for (u, want) in want.into_iter().enumerate() {
        assert_close(with.q[u] - without.q[u], want, 1e-10, 1e-28, sys.name(u as u32));
    }
}

/// C7: slopes, conservation, limiting and independence of how work is split.
#[test]
fn c7_passes_the_checks_every_model_must_pass() {
    let mut seed = 1;
    let mut c = circuit(DECK);
    for temp in TEMPERATURES {
        c.options.temp = temp;
        let sys = build(&c);
        for round in 0..200 {
            let region = REGIONS[round % REGIONS.len()];
            let x: Vec<f64> = (0..sys.len())
                .map(|u| match sys.name(u as u32) {
                    _ if u == 0 => 0.0,
                    name if name.contains("#transport") => scatter(&mut seed, -1e-3, 1e-3),
                    name => {
                        let short = if name.contains('#') { name } else { &name[..1] };
                        near(region)(short) + scatter(&mut seed, -0.2, 0.2)
                    }
                })
                .collect();
            for b in &sys.batches {
                let t = b.topology();
                // The equations of the delay are not currents into the device.
                let delayed = (0..t.n_local).any(|k| sys.name(t.index[k]).ends_with("#transport"));
                let checks = Checks { conserves: !delayed, f_floor: 1e-12, ..Checks::default() };
                check_batch(b.as_ref(), &x, 1e-12, &checks).unwrap_or_else(|e| panic!("{temp} C: {e}"));
                if delayed {
                    let cx =
                        EvalCx { x: &x, from: &x, time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin: 1e-12 };
                    let r = eval_all(b.as_ref(), &cx, &vec![0.0; t.limit_layout().len(t.n_blocks())], usize::MAX);
                    for v in [&r.f, &r.q] {
                        for i in 0..t.n_inst() {
                            let into = (0..t.n_local - 2).map(|k| v[t.residual_layout().at(i, k)]);
                            let (sum, size) = into.fold((0.0, 0.0), |(s, m), v| (s + v, f64::max(m, v.abs())));
                            assert_close(sum, 0.0, 0.0, 1e-12 * size, "sum of all terminals");
                        }
                    }
                }
                let state: Vec<f64> =
                    (0..t.limit_layout().len(t.n_blocks())).map(|_| scatter(&mut seed, -6.0, 0.9)).collect();
                let x2: Vec<f64> = x.iter().enumerate().map(|(k, x)| x + 0.1 * (k as f64).sin()).collect();
                check_limiting(b.as_ref(), &state, &x, &x2, 1e-12).unwrap_or_else(|e| panic!("{temp} C: {e}"));
            }
        }
    }
}

/// Newton's method trusts what the transistors say about how fast they bend. In every region,
/// with up to 0.1 V across the resistances at the terminals and 0.05 V across those inside.
/// Not where the collector is flooded so much that its own resistance bends in microvolts,
/// see `Transistor::bend`.
#[test]
fn bend_no_faster_than_they_declare() {
    let mut seed = 3;
    let mut c = circuit(DECK);
    for temp in TEMPERATURES {
        c.options.temp = temp;
        let sys = build(&c);
        for round in 0..400 {
            let [vc, vb, vs] = REGIONS[round % REGIONS.len()];
            let mut x = vec![0.0; sys.len()];
            for (i, d) in c.devices.iter().enumerate() {
                let sign = if is_pnp(&c, i) { -1.0 } else { 1.0 };
                let mut by = |v: f64, most: f64| v + scatter(&mut seed, -most, most);
                let [c, b, s] = [vc, vb, vs].map(|v| by(v, 0.1));
                let [cx, bx, ei, si] = [c, b, 0.0, s].map(|v| by(v, 0.1));
                let [ci, bi, bp] = [cx, bx, cx].map(|v| by(v, 0.05));
                // Not more forward than 0.85 V: down with the base.
                let down = (bi - ci.min(cx) - 0.85).max(0.0);
                let [b, bx, bi] = [b, bx, bi].map(|v| v - down);
                let n = &d.name[1..];
                for (name, v) in [
                    (format!("c{n}"), c), (format!("b{n}"), b), (format!("s{n}"), s),
                    (format!("q{n}#collector"), cx), (format!("q{n}#base"), bx), (format!("q{n}#emitter"), ei),
                    (format!("q{n}#substrate"), si), (format!("q{n}#collci"), ci), (format!("q{n}#basebi"), bi),
                    (format!("q{n}#basebp"), bp),
                    (format!("q{n}#transport"), sign * by(0.0, 1e-3)),
                    (format!("q{n}#transport_rate"), sign * by(0.0, 1e-3)),
                ] {
                    if let Some(u) = (1..sys.len()).find(|&u| sys.name(u as u32) == name) {
                        x[u] = sign * v;
                    }
                }
            }
            for b in &sys.batches {
                check_bend(b.as_ref(), &x, 1e-12).unwrap_or_else(|e| panic!("{temp} C: {e}"));
            }
        }
    }
}

/// C17, the quick part: the limiting of the devices is enough to find the currents from a cold
/// start, with sources at the terminals. A strong quasi-saturation needs the engine as well.
#[test]
fn c17_finds_operating_points_from_a_cold_start() {
    for name in ["full", "sub", "bd", "plain", "bare"] {
        for temp in TEMPERATURES {
            for [vc, vb, vs] in REGIONS {
                let deck = format!(
                    "\n.model x npn {}\nq1 c b 0 s x\nvc c 0 dc {vc}\nvb b 0 dc {vb}\nvs s 0 dc {vs}\n.control\n",
                    card(name)
                );
                let mut c = common::read(&deck, true);
                c.options.temp = temp;
                let (_, iterations) = operating_point(&build(&c), 1e-12);
                assert!(iterations <= 40, "{iterations} iterations for {name} at {vc} {vb} {vs} V, {temp} C");
            }
        }
    }
}

fn build_error(card: &str, device: &str) -> String {
    let c = circuit(&format!("\n.model m1 npn {card}\nq1 c b e s m1 {device}\n.control\n"));
    lower(&c, &sumac_models::builders()).err().unwrap_or_else(|| panic!("{card} {device} should be refused")).to_string()
}

/// C15: what is refused, and in which words.
#[test]
fn c15_refusals() {
    let card = |text: &str| build_error(text, "");
    let device = |text: &str| build_error("level=4", text);
    for level in [10, 11, 12] {
        let words = "which is not supported: that is VBIC 1.3 as Xyce numbers it; VBIC 1.2 is level 4 or 9";
        assert_eq!(card(&format!("level={level} ibei=1e-18")), format!("q1: model 'm1' has level={level}, {words}"));
    }
    for level in ["0", "2", "3", "5", "8", "13"] {
        assert_eq!(card(&format!("level={level}")), format!("q1: model 'm1' has level={level}, which is not supported"));
    }
    for name in
        ["abk", "avcx1", "avcx2", "bbk", "ibk0", "mcx", "tavcx", "tcrth", "tcvef", "tcver", "vpte", "qnibeir"]
    {
        for level in [4, 9] {
            let words = format!("q1: parameter '{name}' of model 'm1': VBIC 1.3 is not supported");
            assert_eq!(card(&format!("level={level} {name}=0")), words);
        }
    }
    assert_eq!(card("level=4 vers=1.3"), "q1: parameter 'vers' of model 'm1': VBIC 1.3 is not supported");
    let selft = "q1: parameter 'selft' of model 'm1': a value other than 0 and 1 is not supported";
    assert_eq!(card("level=4 selft=2"), selft);
    assert_eq!(
        card("level=4 bf=100"),
        "q1: model 'm1' has an unknown parameter 'bf': it belongs to the Gummel-Poon model, level 1, and this card has level=4"
    );
    assert_eq!(
        card("ibei=1e-18"),
        "q1: model 'm1' has an unknown parameter 'ibei': it belongs to the VBIC model, which needs level=4"
    );
    assert_eq!(card("level=4 bogus=1"), "q1: model 'm1' has an unknown parameter 'bogus'");
    assert_eq!(card("bogus=1"), "q1: model 'm1' has an unknown parameter 'bogus'");
    for name in ["rcx", "rci", "rbx", "rbi", "re", "rs", "rbp"] {
        let words = format!("q1: parameter '{name}' of model 'm1': a negative resistance is not supported");
        assert_eq!(card(&format!("level=4 {name}=-1")), words);
    }
    // Words that other models have too.
    for name in ["is", "nf", "nr", "nfp", "nei", "nen", "nci", "ncn", "ncip", "ncnp", "nbbe", "nkf", "pe", "pc", "ps", "afn"] {
        assert_eq!(card(&format!("level=4 {name}=0")), format!("q1: {name} of model 'm1' is 0, but must be positive"));
    }
    let outside = |name: &str, value: &str, what: &str| {
        let words = format!("q1: parameter '{name}' of model 'm1': the value {value} is not supported, it must be {what}");
        assert_eq!(card(&format!("level=4 {name}={value}")), words);
    };
    for name in ["me", "mc", "ms"] {
        outside(name, "1", "between 0 and 1");
    }
    outside("fc", "1", "from 0 to below 1");
    for name in ["wbe", "wsp"] {
        outside(name, "1.5", "from 0 to 1");
        outside(name, "-0.5", "from 0 to 1");
    }
    for name in [
        "ibei", "iben", "ibci", "ibcn", "isp", "isrr", "ibeip", "ibenp", "ibcip", "ibcnp", "ibbe", "cje", "cjc", "cjep",
        "cjcp", "cbeo", "cbco", "ccso", "qco", "tf", "tr", "td", "rth", "cth", "kfn", "gamm", "avc1", "avc2",
    ] {
        outside(name, "-1", "0 or more");
    }
    outside("tnom", "-300", "above -273.15");
    // The law of the temperature may take `avc2` below 0 too. Without an avalanche that is nothing.
    let below = build_error("level=4 avc1=1 avc2=10 tavc=-4e-3", "dtemp=300");
    assert!(below.starts_with("q1: avc2 of model 'm1' is -") && below.ends_with(" at 327.00 Celsius"), "{below}");
    build(&circuit("\n.model m1 npn level=4 avc2=10 tavc=-4e-3\nq1 c b 0 m1 dtemp=300\n.control\n"));
    assert!(device("area=0").contains("has an area of 0"));
    assert_eq!(device("areab=2"), "q1: unknown parameter 'areab'");
    assert_eq!(device("icvbe=0.6"), "q1: initial voltages are not supported here; set them on the nodes with .ic");
}

/// C21: a transistor whose card has a thermal resistance, but which has no node for its
/// temperature, stays cold, and one line says so for all of them.
#[test]
fn c21_no_thermal_node_no_heating() {
    let deck = |rth: &str| {
        let more = "q1 c b 0 s x\nq2 c b 0 s x\nq3 c b 0 s y";
        format!("\n.model x npn level=4 {rth}\n.model y npn level=9 rth=0\n{more}\n.control\n")
    };
    let warnings = |rth: &str| build(&circuit(&deck(rth))).warnings;
    assert_eq!(
        warnings("rth=300"),
        ["model 'x' has rth = 300 K/W, but 2 of its transistors have no fifth node (the first is q1): they do not heat \
          themselves, as in ngspice 47. A fifth node, on which nothing else need hang, lets them"]
    );
    assert!(warnings("rth=300 selft=0").is_empty());
    assert_eq!(warnings("rth=300 selft=1").len(), 1);
    same_everywhere(".model x npn level=4 rth=300\nq1 c b 0 s x", ".model x npn level=4\nq1 c b 0 s x");
}

/// One noise current of a transistor, with the names of the nodes between which it flows.
struct Generator {
    label: &'static str,
    ends: [String; 2],
    white: f64,
    flicker: f64,
    exponent: f64,
}

/// The noise currents of the only device that has a batch.
fn generators(sys: &System, x: &[f64]) -> Vec<Generator> {
    let [batch] = &sys.batches[..] else { panic!("one batch") };
    let cx = EvalCx { x, from: x, time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin: GMIN };
    let mut found = Vec::new();
    batch.noise(&cx, 0, &mut found);
    let node = |k: u8| {
        let name = sys.name(batch.topology().index[k as usize]);
        name.strip_prefix("q1#").unwrap_or(name).to_string()
    };
    found
        .into_iter()
        .map(|n| Generator {
            label: n.label,
            ends: [node(n.from), node(n.to)],
            white: n.white,
            flicker: n.flicker,
            exponent: n.exponent,
        })
        .collect()
}

/// Constants of the noise, those of ngspice.
const FOUR_K: f64 = 4.0 * 1.38064852e-23;
const TWO_Q: f64 = 2.0 * 1.6021766208e-19;

/// N1t: without any voltage a transistor is a network of conductances. The noise at each of its
/// terminals is `4kT` times the real part of the impedance there, whatever makes it: here every
/// junction, both transport currents and all resistances have a share that shows. The slopes
/// of the model at 0 V are those of such a network only if `nf`, `nr`, `isrr`, `nfp` and `wsp`
/// are 1. The constants of the model and those of the noise differ by 2e-6.
#[test]
fn n1_without_a_voltage_the_noise_is_that_of_the_impedance() {
    let card = "level=4 is=2e-6 ibei=1.5e-6 nei=1.3 wbe=0.5 ibci=1.5e-6 nci=1.2 isp=2e-6 ibeip=2e-6 ibcip=2e-6 \
        ncip=1.1 rcx=3000 rci=4000 rbx=2500 rbi=5000 re=2000 rs=3500 rbp=4500 cje=1e-12 cjc=2e-12 cjep=1e-12 cjcp=3e-12 \
        vo=2 gamm=1e-9 vef=20 ver=5 ikf=1e-3 ikp=1e-3 ibbe=1e-9 vbbe=4 qco=1e-12 xis=0 xii=0 ea=0.1 eaie=0.1 eaic=0.1 \
        eais=0.1 eap=0.1 kfn=1e-10";
    let loads = "r1 c 0 20000\nr2 b 0 30000\nr3 e 0 25000\nr4 s 0 40000";
    let mut shares: HashMap<&str, f64> = HashMap::new();
    for temp in TEMPERATURES {
        for port in ["c", "b", "e", "s"] {
            let deck = format!("\n.model x npn {card}\nq1 c b e s x\n{loads}\ni1 0 {port} dc 0 ac 1\n.control\n");
            let sys = driven_system(&deck, temp);
            let x = vec![0.0; sys.len()];
            let s = sums(&sys, &x, 0.0);
            let out = unknown(&sys, port);
            for f in [1.0, 1e6, 3e7, 1e9] {
                let want = FOUR_K * (temp + 273.15) * ac(&sys, &s, f)[out as usize].re;
                let seen = noise(&sys, &s, &x, 0.0, f, out).powi(2);
                assert_close(seen, want, 1e-6, 0.0, &format!("noise at {port}, {f} Hz, {temp} C"));
                for g in generators(&sys, &x) {
                    let [from, to] = g.ends.each_ref().map(|end| place(&sys, end));
                    let share = g.white * ac_between(&sys, &s, f, from, to)[out as usize].norm_sq() / want;
                    let most = shares.entry(g.label).or_default();
                    *most = most.max(share);
                }
            }
        }
    }
    assert_eq!(shares.len(), ALL.len());
    assert!(shares.values().all(|share| *share > 0.03), "{shares:?}");
}

/// Every noise current that a transistor can have, and where it flows.
const ALL: [(&str, [&str; 2]); 14] = [
    ("rcx", ["c", "collector"]),
    ("rbx", ["b", "base"]),
    ("re", ["e", "emitter"]),
    ("rs", ["s", "substrate"]),
    ("rci", ["collector", "collci"]),
    ("rbi", ["base", "basebi"]),
    ("rbp", ["basebp", "collector"]),
    ("ic", ["collci", "emitter"]),
    ("iccp", ["base", "substrate"]),
    ("ib", ["basebi", "emitter"]),
    ("ibex", ["base", "emitter"]),
    ("ibep", ["base", "basebp"]),
    ("ibc", ["basebi", "collci"]),
    ("ibcp", ["substrate", "basebp"]),
];

/// The unknown behind a name of [`Generator::ends`].
fn place(sys: &System, end: &str) -> usize {
    (if end.len() == 1 { unknown(sys, end) } else { unknown(sys, &format!("q1#{end}")) }) as usize
}

/// N2t, and `m=4` of N3t: the noise of a stage as ngspice has it, from 1 Hz to 1 GHz, with a card
/// and at a point where ngspice has every source right. See the deck for what that takes.
#[test]
fn n2_in_the_forward_region_the_noise_is_that_of_ngspice() {
    let plots = raw::read(include_bytes!("ngspice/vbic_noise.raw"));
    assert_eq!(plots.len(), 12);
    for (four, temp) in plots.chunks(4).zip(TEMPERATURES) {
        let sys = driven_system(include_str!("ngspice/vbic_noise.cir"), temp);
        let (x, _) = operating_point(&sys, GMIN);
        let s = sums(&sys, &x, GMIN);
        for (plot, out) in four[1..].iter().zip(["c1", "c2", "c3"]) {
            let out_at = unknown(&sys, out);
            assert_close(x[out_at as usize], four[0].real(&format!("v({out})"))[0], 1e-7, 0.0, "operating point");
            let (frequencies, spectrum) = (plot.real("frequency"), plot.real("onoise_spectrum"));
            assert_eq!(frequencies.len(), 19);
            for (f, seen) in frequencies.into_iter().zip(spectrum) {
                let ours = noise(&sys, &s, &x, GMIN, f, out_at);
                assert_close(ours, seen, 1e-5, 0.0, &format!("noise at {out}, {f} Hz, {temp} C"));
            }
        }
    }
}

/// N3t: one transistor of twice the area with `m=3` makes the noise of six side by side,
/// flicker noise included.
#[test]
fn n3_area_and_multiplier_add_up_noise_powers() {
    let around = "vcc p 0 dc 3\nr1 p c 300\nr2 p b 60000\nr3 e 0 20\nvs s 0 dc 0";
    for name in ["full", "qs", "sub", "bd"] {
        let flicker = if name == "full" { "" } else { "kfn=1e-12 afn=1.3 bfn=1.1" };
        let of = |transistors: String| {
            let deck = format!("\n.model x npn {} {flicker}\n{around}\n{transistors}\n.control\n", card(name));
            let sys = driven_system(&deck, 27.0);
            let (x, _) = operating_point(&sys, GMIN);
            let s = sums(&sys, &x, GMIN);
            [1.0, 1e3, 1e6, 1e9].map(|f| noise(&sys, &s, &x, GMIN, f, unknown(&sys, "c")))
        };
        let one = of("q1 c b e s x area=2 m=3".into());
        let six = of((1..=6).map(|k| format!("q{k} c b e s x\n")).collect());
        for (one, six) in one.into_iter().zip(six) {
            assert_close(one, six, 1e-9, 0.0, name);
        }
        assert!(one[0] > 1.1 * one[2], "{name}: no flicker noise in {one:?}");
    }
}

/// N4t, N5t, N7t: where each noise current flows, `rbp` between `bp` and `cx` among them, and
/// that the avalanche has none: multiplied or not, the current of the collector's junction
/// makes the same noise. A pnp makes that of the npn.
#[test]
fn n4_each_source_lies_where_its_current_flows() {
    // `bd` multiplies, and has all of the parasitic transistor added.
    let more = "isp=1e-17 ibeip=1e-18 ibcip=1e-18 rs=20 rbp=30 wbe=0.5 kfn=1e-12 afn=1.2";
    let bd = card("bd").replace("wbe=0.8", "");
    let list = |kind: &str, card: &str, sign: f64, region: [f64; 3]| {
        let deck = format!(".model x {kind} {card} {more}\nq1 c b e s x");
        let near = |n: &str| if n == "e" { 0.0 } else { sign * near(region)(n) };
        let (sys, x, _) = look(&deck, 27.0, GMIN, near);
        generators(&sys, &x)
    };
    for region in REGIONS {
        let all = list("npn", &bd, 1.0, region);
        let found: Vec<_> = all.iter().map(|g| (g.label, g.ends.each_ref().map(|e| e.as_str()))).collect();
        assert_eq!(found, ALL, "{region:?}");
        for g in &all {
            assert!(g.white > 0.0 && g.white.is_finite(), "{} at {region:?}", g.label);
            assert_eq!(g.flicker != 0.0, ["ib", "ibex", "ibep"].contains(&g.label), "{}", g.label);
        }
        let calm = list("npn", &bd.replace("avc1=2.5", "avc1=0"), 1.0, region);
        let turned = list("pnp", &bd, -1.0, region);
        for (g, (calm, turned)) in all.iter().zip(calm.iter().zip(&turned)) {
            assert_eq!(g.white, calm.white, "{} at {region:?}", g.label);
            assert_close(turned.white, g.white, 1e-12, 0.0, g.label);
            assert_close(turned.flicker, g.flicker, 1e-12, 0.0, g.label);
        }
    }
    // The avalanche current is there: at 10 V most of the base current is its own.
    let current = |avc1: &str| {
        let deck = format!(".model x npn {} {more}\nq1 c b 0 s x", bd.replace("avc1=2.5", avc1));
        let (sys, _, s) = look(&deck, 27.0, 0.0, near(REGIONS[4]));
        s.f[unknown(&sys, "q1#basebi") as usize]
    };
    assert!((current("avc1=2.5") - current("avc1=0")).abs() > 1e-9);
}

/// N5t: the total is the sum over the list, each source through the circuit from its own two
/// nodes, and every source of the list has a share. The four constant resistances make the
/// same noise as resistors outside.
#[test]
fn n5_the_total_is_the_sum_of_all_sources() {
    let mut most: HashMap<&str, f64> = HashMap::new();
    let bare = ["rcx=30", "rbx=10", "rs=40"].iter().fold(card("sub"), |card, r| card.replace(r, ""));
    // Amplifying, saturated, and with the substrate above the collector: all junctions conduct
    // in one of them.
    for (vcc, rc, vs) in [(3.0, 300, 0.0), (0.3, 3000, 0.0), (0.1, 3000, 1.5)] {
        let around = format!(
            "vcc p 0 dc {vcc}\nvb g 0 dc 0.9\nr1 p c {rc}\nr2 g b 1000\nr3 e 0 20\nvs w 0 dc {vs}\nr4 w s 1000"
        );
        let of = |deck: String| {
            let sys = driven_system(&format!("\n{deck}\n{around}\n.control\n"), 27.0);
            let (x, _) = operating_point(&sys, GMIN);
            let s = sums(&sys, &x, GMIN);
            (sys, x, s)
        };
        let common = "wbe=0.5 kfn=1e-12 afn=1.2 bfn=0.9";
        let (sys, x, s) = of(format!(".model x npn {bare} {common} rcx=30 rbx=10 rs=40 re=5\nq1 c b e s x"));
        let (apart, y, t) = of(format!(".model x npn {bare} {common}\nq1 cx bx ei si x\n\
            r5 c cx 30\nr6 b bx 10\nr7 s si 40\nr8 e ei 5"));
        for f in [1.0, 1e3, 1e6, 1e9] {
            let out = unknown(&sys, "c");
            let through = |from: usize, to: usize| ac_between(&sys, &s, f, from, to)[out as usize].norm_sq();
            let total = noise(&sys, &s, &x, GMIN, f, out).powi(2);
            let resistors = sys.noise.iter().map(|n| n.density(&x, f) * through(n.from as usize, n.to as usize));
            let mut sum: f64 = resistors.sum();
            for g in generators(&sys, &x) {
                let [from, to] = g.ends.each_ref().map(|end| place(&sys, end));
                let part = (g.white + g.flicker / f.powf(g.exponent)) * through(from, to);
                sum += part;
                let share = most.entry(g.label).or_default();
                *share = share.max(part / total);
            }
            assert_close(sum, total, 1e-9, 0.0, &format!("sum at {f} Hz, {vcc} V"));
            let other = noise(&apart, &t, &y, GMIN, f, unknown(&apart, "c"));
            assert_close(other, total.sqrt(), 1e-9, 0.0, &format!("resistances outside at {f} Hz, {vcc} V"));
        }
    }
    assert_eq!(most.len(), ALL.len());
    assert!(most.values().all(|share| *share > 1e-3), "{most:?}");
}

/// N6t: where both junctions conduct, the two streams through the base cancel in the current
/// and add up in the noise. The same holds for the parasitic transistor.
#[test]
fn n6_saturated_both_streams_make_noise() {
    // The thermal voltage of the model, which has constants of its own.
    let vt = 1.380662e-23 / 1.602189e-19 * 300.15;
    let deck = ".model x npn level=4 is=4e-17 isrr=0.9 nr=1.02 ikf=1e-3 ikr=2e-3 isp=3e-17 wsp=0.6 ikp=1e-4 rbi=50 rbp=70\n\
        q1 c b 0 s x";
    let (vbei, vbci, vbep, vbcp) = (0.8, 0.8188, 0.81, 0.8139);
    let (bi, b) = (vbei, 0.82);
    let (ci, bp) = (bi - vbci, b - vbep);
    let (sys, x, _) = look(deck, 27.0, 0.0, |name| match name {
        "c" => ci + 0.001,
        "b" => b,
        "s" => bp + vbcp,
        "q1#collci" => ci,
        "q1#basebi" => bi,
        "q1#basebp" => bp,
        other => panic!("{other}"),
    });
    let of = |label: &str| generators(&sys, &x).into_iter().find(|g| g.label == label).unwrap().white;
    let (forward, reverse) = (4e-17 * (vbei / vt).exp(), 0.9 * 4e-17 * (vbci / vt / 1.02).exp());
    assert!((forward - reverse).abs() < 0.01 * forward, "{forward:e} {reverse:e}");
    // The width of a base without Early effect, which the model smooths at 1e-4.
    let width = 0.5 * ((0.9999f64.powi(2) + 1e-8).sqrt() + 0.9999) + 1e-4;
    let injected = (forward - 4e-17) / 1e-3 + (reverse - 3.6e-17) / 2e-3;
    let charge = 0.5 * (width + (width * width + 4.0 * injected).sqrt());
    assert_close(of("ic"), TWO_Q * (forward + reverse) / charge, 1e-9, 0.0, "transport");
    // It has two emitters, one of which is the base of the transistor proper.
    let forward = 3e-17 * (0.6 * (vbep / vt).exp() + 0.4 * (vbci / vt).exp());
    let reverse = 3e-17 * (vbcp / vt).exp();
    assert!((forward - reverse).abs() < 0.01 * forward, "{forward:e} {reverse:e}");
    let charge = 0.5 * (1.0 + (1.0 + 4.0 * (forward - 3e-17) / 1e-4).sqrt());
    assert_close(of("iccp"), TWO_Q * (forward + reverse) / charge, 1e-9, 0.0, "parasitic transport");
    // Its charge lowers the resistance of its base.
    assert_close(of("rbp"), FOUR_K * 300.15 * charge / 70.0, 1e-9, 0.0, "rbp");
}

/// A card of the deck for a transistor that heats itself, with 300 K/W and 1e-11 J/K, and the
/// same card for one that has a temperature of its own. Both are at the temperature of the
/// circuit apart from that.
fn hot_and_cold(name: &str) -> [String; 2] {
    let own = ["rth=", "cth=", "selft=", "dtemp="];
    let text = card(name);
    let words: Vec<&str> = text.split_whitespace().filter(|w| !own.iter().any(|o| w.starts_with(o))).collect();
    [format!("{} rth=300 cth=1e-11", words.join(" ")), words.join(" ")]
}

/// [`near`] for a transistor whose fifth node `dt` is at `rise`.
fn warm(region: [f64; 3], rise: f64) -> impl Fn(&str) -> f64 {
    move |name| if name == "dt" { rise } else { near(region)(name) }
}

/// H10, H13: rises and currents of transistors that heat themselves, against ngspice at the
/// temperature at which it has them right, see the deck: in several sizes, with `selft` absent
/// and 1, without a fifth node, with a resistor beside the thermal resistance, and with a
/// source on the node. Newton's method begins at 0 V.
#[test]
fn h10_the_rise_is_that_of_ngspice() {
    let deck = include_str!("ngspice/vbic_heat.cir");
    let plots = raw::read(include_bytes!("ngspice/vbic_heat.raw"));
    let biases = ["0.7", "0.8", "0.85", "0.9", "1.0"];
    assert_eq!(plots.len(), biases.len());
    for (plot, vb) in plots.iter().zip(biases) {
        let sys = driven_system(&deck.replace(" dc 0.7", &format!(" dc {vb}")), 27.0);
        let (x, _) = operating_point(&sys, GMIN);
        for q in 1..=10 {
            for name in [format!("v(dt{q})"), format!("i(vc{q})"), format!("i(vb{q})"), format!("i(vs{q})")] {
                let bare = &name[2..name.len() - 1];
                let unknown = if name.starts_with('v') { bare.to_string() } else { format!("{bare}#branch") };
                let Some(u) = (1..sys.len()).find(|&u| sys.name(u as u32) == unknown) else {
                    assert!(name == "v(dt4)" || q == 5, "{name}");
                    continue;
                };
                assert_close(x[u], plot.real(&name)[0], 1e-6, 1e-12, &format!("{name} at {vb} V"));
            }
        }
        let rise = |q: &str| x[unknown(&sys, &format!("dt{q}")) as usize];
        assert!(rise("1") > 0.01 && (rise("2") / rise("1") - 1.0).abs() < 1e-9);
    }
    // Hot enough to matter.
    assert!(plots[4].real("v(dt1)")[0] > 25.0 && plots[4].real("v(dt7)")[0] > 55.0);
}

/// H10, H13: without a thermal resistance, and with `selft=0`, the transistor is one without a
/// fifth node. The node is held at 0 with 1 W/K, whatever the size of the transistor.
#[test]
fn h10_a_cold_transistor_leaves_its_fifth_node_alone() {
    for more in ["rth=0", "rth=300 selft=0", "selft=1"] {
        for region in REGIONS {
            let text = &hot_and_cold("steady")[1];
            let of = |node: &str, more: &str| {
                look(&format!(".model x npn {text} {more}\nq1 c b 0 s {node} x area=2 m=3"), 27.0, GMIN, warm(region, 5.0))
            };
            let ((sys, _, five), (four, _, plain)) = (of("dt", more), of("", ""));
            assert!(sys.warnings.is_empty());
            for u in 1..sys.len() {
                let name = sys.name(u as u32);
                let (f, q, g) = if name == "dt" {
                    (5.0, 0.0, 1.0)
                } else {
                    let v = unknown(&four, name) as usize;
                    (plain.f[v], plain.q[v], plain.g[v][v])
                };
                assert_eq!((five.f[u], five.q[u], five.g[u][u]), (f, q, g), "{name} with {more}");
            }
        }
    }
}

/// H12, H3: at a given rise the currents, charges and slopes are those of a transistor whose
/// temperature is higher by as much. What comes out of its fifth node is what goes through the
/// thermal resistance without the power of all currents, and the charge there is the heat.
#[test]
fn h12_a_rise_is_a_temperature() {
    for name in ["steady", "qs", "sub", "bd", "plain", "bare"] {
        let [hot, cold] = hot_and_cold(name);
        for (temp, rise) in [(-40.0, 0.0), (-40.0, 60.0), (27.0, 20.0), (27.0, 150.0), (125.0, 33.0), (125.0, -100.0)] {
            for region in REGIONS {
                let size = "area=2 m=3";
                let (sys, x, h) =
                    look(&format!(".model x npn {hot}\nq1 c b 0 s dt x {size}"), temp, GMIN, warm(region, rise));
                let (same, y, c) =
                    look(&format!(".model x npn {cold}\nq1 c b 0 s x {size} dtemp={rise}"), temp, GMIN, near(region));
                assert_eq!(sys.len(), same.len() + 1);
                let (mut power, mut most) = (0.0, 0.0);
                for v in 1..same.len() {
                    let node = same.name(v as u32);
                    let u = unknown(&sys, node) as usize;
                    let what = format!("{node} of {name} at {region:?}, {temp} C and {rise} K");
                    // The parts of a sum of currents may cancel.
                    let parts: f64 = c.g[v].iter().zip(&y).map(|(g, x)| (g * x).abs()).sum();
                    assert_close(h.f[u], c.f[v], 1e-12, 1e-13 * parts, &format!("current into {what}"));
                    assert_close(h.q[u], c.q[v], 1e-12, 1e-27, &format!("charge of {what}"));
                    for w in 1..same.len() {
                        let col = unknown(&sys, same.name(w as u32)) as usize;
                        let row: [f64; 2] = [&c.g, &c.c].map(|m| m[v].iter().fold(0.0, |m, g| f64::max(m, g.abs())));
                        assert_close(h.g[u][col], c.g[v][w], 1e-12, 1e-12 * row[0], &format!("slope at {what}"));
                        assert_close(h.c[u][col], c.c[v][w], 1e-12, 1e-12 * row[1], &format!("capacitance at {what}"));
                    }
                    power += c.f[v] * y[v];
                    most += (parts + c.f[v].abs()) * y[v].abs();
                }
                let dt = unknown(&sys, "dt") as usize;
                assert_eq!(x[dt], rise);
                assert_close(h.f[dt], 6.0 * rise / 300.0 - power, 1e-12, 1e-13 * most, &format!("heat of {name}"));
                assert_close(h.q[dt], 6e-11 * rise, 1e-15, 0.0, "stored heat");
            }
        }
    }
}

/// H12 with a delay: at rest it changes neither the currents nor the heat.
#[test]
fn h12_a_delay_changes_no_heat_at_rest() {
    let [hot, _] = hot_and_cold("steady");
    for region in REGIONS {
        let of = |td: &str| look(&format!(".model x npn {hot} {td}\nq1 c b 0 s dt x"), 27.0, GMIN, warm(region, 40.0));
        let ((sys, x, delayed), (plain, _, steady)) = (of("td=2e-11"), of(""));
        for u in 1..plain.len() {
            let same = unknown(&sys, plain.name(u as u32)) as usize;
            let parts: f64 = delayed.g[same].iter().zip(&x).map(|(g, x)| (g * x).abs()).sum();
            assert_close(delayed.f[same], steady.f[u], 1e-12, 1e-13 * parts, plain.name(u as u32));
        }
    }
}

/// H17: a pnp heats itself as an npn does, to a positive rise.
#[test]
fn h17_a_pnp_gets_warm_as_an_npn_does() {
    for name in ["full", "qs", "sub", "bd", "plain", "bare"] {
        let [hot, _] = hot_and_cold(name);
        for region in REGIONS {
            let of = |kind: &str, sign: f64| {
                let at = move |n: &str| if n == "dt" { 35.0 } else { sign * near(region)(n) };
                look(&format!(".model x {kind} {hot}\nq1 c b 0 s dt x"), 60.0, GMIN, at)
            };
            let ((sys, _, npn), (_, _, pnp)) = (of("npn", 1.0), of("pnp", -1.0));
            let sign = |u: usize| if sys.name(u as u32) == "dt" { 1.0 } else { -1.0 };
            for u in 1..sys.len() {
                let what = format!("{} of {name} at {region:?}", sys.name(u as u32));
                assert_close(sign(u) * pnp.f[u], npn.f[u], 1e-12, 0.0, &what);
                assert_close(sign(u) * pnp.q[u], npn.q[u], 1e-12, 0.0, &what);
                for v in 1..sys.len() {
                    assert_close(sign(u) * sign(v) * pnp.g[u][v], npn.g[u][v], 1e-12, 0.0, &what);
                    assert_close(sign(u) * sign(v) * pnp.c[u][v], npn.c[u][v], 1e-12, 0.0, &what);
                }
            }
        }
    }
}

/// H18: the noise is that of the temperature of the device, in every one of its sources.
#[test]
fn h18_noise_at_the_temperature_of_the_device() {
    let re = ".model x npn level=4 is=1e-17 re=20 rth=300\nq1 c b e s dt x";
    let (sys, x, _) = look(re, 27.0, 0.0, |n| if n == "dt" { 50.0 } else { 0.0 });
    let seen = generators(&sys, &x).into_iter().find(|g| g.label == "re").unwrap();
    assert_close(seen.white, FOUR_K * (300.15 + 50.0) / 20.0, 1e-9, 0.0, "re");
    assert_eq!(seen.ends, ["e", "emitter"]);

    let [hot, cold] = hot_and_cold("sub");
    let more = "re=3 wbe=0.7 kfn=1e-12 afn=1.2 bfn=0.9";
    for region in REGIONS {
        let (sys, x, _) =
            look(&format!(".model x npn {hot} {more}\nq1 c b 0 s dt x m=2"), 27.0, GMIN, warm(region, 50.0));
        let (same, y, _) =
            look(&format!(".model x npn {cold} {more}\nq1 c b 0 s x m=2 dtemp=50"), 27.0, GMIN, near(region));
        let (hot, cold) = (generators(&sys, &x), generators(&same, &y));
        assert_eq!(hot.len(), ALL.len());
        for (h, c) in hot.iter().zip(&cold) {
            let what = format!("{} at {region:?}", c.label);
            assert_eq!((h.label, &h.ends), (c.label, &c.ends));
            assert_close(h.white, c.white, 1e-12, 0.0, &what);
            assert_close(h.flicker, c.flicker, 1e-12, 0.0, &what);
            assert_eq!(h.exponent, c.exponent);
        }
    }
}

/// The transistors of the deck, all of which heat themselves.
fn hot_deck() -> String {
    let cards = ["full", "steady", "qs", "sub", "bd", "plain", "bare"];
    let mut deck = String::from("\n");
    for (k, name) in cards.iter().enumerate() {
        let [hot, _] = hot_and_cold(name);
        for (n, kind) in ["npn", "pnp"].iter().enumerate() {
            let q = 2 * k + n + 1;
            deck += &format!(".model x{q} {kind} {hot}\nq{q} c{q} b{q} 0 s{q} dt{q} x{q}\n");
        }
    }
    deck + ".control\n"
}

/// Voltages of the transistors of [`hot_deck`] near those of a region, and rises in a range.
fn in_region(sys: &System, region: [f64; 3], rises: [f64; 2], seed: &mut u64) -> Vec<f64> {
    let one = |u: usize| {
        let name = sys.name(u as u32);
        let after = name.trim_start_matches(|c: char| !c.is_ascii_digit());
        let number: usize = after.split('#').next().unwrap().parse().unwrap();
        let sign = if number % 2 == 1 { 1.0 } else { -1.0 };
        if name.starts_with("dt") {
            scatter(seed, rises[0], rises[1])
        } else if name.contains("#transport") {
            scatter(seed, -1e-3, 1e-3)
        } else {
            let short = if name.contains('#') { name } else { &name[..1] };
            sign * (near(region)(short) + scatter(seed, -0.05, 0.05))
        }
    };
    std::iter::once(0.0).chain((1..sys.len()).map(one)).collect()
}

/// H8: Newton's method trusts what a transistor says about how fast it bends, with volts and
/// kelvins each against their own length, see [`bend_no_faster_than_they_declare`]. In the
/// regions where a junction conducts: elsewhere there is no heat.
#[test]
fn h8_bends_no_faster_than_declared() {
    let mut seed = 11;
    let mut c = circuit(&hot_deck());
    let mut bent = 0;
    for temp in TEMPERATURES {
        c.options.temp = temp;
        let sys = build(&c);
        for round in 0..400 {
            let region = [REGIONS[0], REGIONS[2], REGIONS[6]][round % 3];
            let x = in_region(&sys, region, [0.0, 60.0], &mut seed);
            for b in &sys.batches {
                bent += usize::from(check_bend(b.as_ref(), &x, 1e-12).map_err(|e| println!("{temp} {region:?} {e}")).is_err());
            }
        }
    }
    assert_eq!(bent, 0);
}

/// C7, C13 for transistors that heat themselves: slopes, limiting, paths of currents and charges,
/// independence of how work is split, and finite numbers however far Newton's method goes astray.
#[test]
fn h_passes_the_checks_every_model_must_pass() {
    let mut seed = 5;
    let mut c = circuit(&hot_deck());
    for temp in TEMPERATURES {
        c.options.temp = temp;
        let sys = build(&c);
        for round in 0..200 {
            let x = in_region(&sys, REGIONS[round % REGIONS.len()], [-50.0, 200.0], &mut seed);
            for b in &sys.batches {
                let t = b.topology();
                // Heat does not come back, and the equations of the delay are not currents.
                let checks = Checks { conserves: false, f_floor: 1e-10, ..Checks::default() };
                check_batch(b.as_ref(), &x, 1e-12, &checks).unwrap_or_else(|e| panic!("{temp} C: {e}"));
                check_paths(b.as_ref(), &x).unwrap_or_else(|e| panic!("{temp} C: {e}"));
                let state: Vec<f64> =
                    (0..t.limit_layout().len(t.n_blocks())).map(|_| scatter(&mut seed, -6.0, 0.9)).collect();
                let x2: Vec<f64> = x.iter().enumerate().map(|(k, x)| x + 0.1 * (k as f64).sin()).collect();
                check_limiting(b.as_ref(), &state, &x, &x2, 1e-12).unwrap_or_else(|e| panic!("{temp} C: {e}"));
            }
        }
        for round in 0..400 {
            let reach = [1.0, 10.0, 100.0][round % 3];
            let x: Vec<f64> = (0..sys.len())
                .map(|u| match sys.name(u as u32) {
                    _ if u == 0 => 0.0,
                    name if name.starts_with("dt") => scatter(&mut seed, -100.0 * reach, 100.0 * reach),
                    _ => scatter(&mut seed, -reach, reach),
                })
                .collect();
            let s = sums(&sys, &x, 1e-12);
            let all = s.f.iter().chain(&s.q).chain(s.g.iter().chain(&s.c).flatten());
            assert!(all.into_iter().all(|v| v.is_finite()), "{temp} C within {reach} V");
        }
    }
}

/// H5: the rise moves by 30 K at most in one iteration, and stays in the range of the model.
/// H7: only one that is held at an end of the range has something to say about it.
#[test]
fn h5_the_rise_is_limited() {
    let deck = |more: &str| format!("\n.model x npn level=4 is=1e-17 rth=1000 {more}\nq1 c b 0 s dt x\n.control\n");
    let mut c = circuit(&deck(""));
    c.options.temp = 27.0;
    let sys = build(&c);
    let batch = &sys.batches[0];
    let t = batch.topology();
    let dt = unknown(&sys, "dt") as usize;
    // Where the rise stands among what is remembered.
    let place = t.limit_layout().at(0, 6);
    let ask = |rise: f64, before: f64| {
        let mut x = vec![0.0; sys.len()];
        x[dt] = rise;
        let mut state = vec![0.0; t.limit_layout().len(t.n_blocks())];
        state[place] = before;
        let cx = EvalCx { x: &x, from: &x, time: 0.0, charges: false, derivatives: true, limiting: Limiting::On, gmin: 1e-12 };
        let r = eval_all(batch.as_ref(), &cx, &state, usize::MAX);
        (r.limit[place], batch.held(0, &x, &r.limit))
    };
    assert_eq!(ask(100.0, 0.0).0, 30.0);
    assert_eq!(ask(-100.0, 10.0).0, -20.0);
    assert_eq!(ask(17.0, 0.0), (17.0, None));
    assert_eq!(ask(460.0, 455.0), (460.0, None));
    let words = |end: &str| {
        let how = format!(
            "is held at {end} \u{b0}C, the end of the range of its model (-100 \u{b0}C to 500 \u{b0}C): the transistor runs \
             away thermally, or its thermal resistance or the source on its thermal node asks for more"
        );
        // A transistor gets hot by itself, and not cold.
        Some(AtEnd { how, by_itself: end != "-100" })
    };
    assert_eq!(ask(600.0, 455.0), (473.0, words("500")));
    assert_eq!(ask(-200.0, -100.0), (-127.0, words("-100")));

    // Without limiting and without slopes, too, a transistor held at the end is not a solution.
    let outside = |rise: f64| {
        let x: Vec<f64> = (0..sys.len()).map(|u| if u == dt { rise } else { 0.0 }).collect();
        let state = vec![0.0; t.limit_layout().len(t.n_blocks())];
        let cx = EvalCx { x: &x, from: &x, time: 0.0, charges: false, derivatives: false, limiting: Limiting::Off, gmin: 1e-12 };
        eval_all(batch.as_ref(), &cx, &state, usize::MAX).flags.limited
    };
    assert_eq!([outside(472.0), outside(474.0), outside(-126.0), outside(-128.0)], [false, true, false, true]);

    // `tnf` ends the range where the ideality factor would pass through 0.
    let c = circuit(&deck("tnf=-4e-3 tnom=27"));
    let narrow = build(&c);
    let x: Vec<f64> = (0..sys.len()).map(|u| if u == dt { 400.0 } else { 0.0 }).collect();
    let t = narrow.batches[0].topology();
    let state = vec![0.0; t.limit_layout().len(t.n_blocks())];
    assert!(narrow.batches[0].held(0, &x, &state).unwrap().how.contains("(-100 \u{b0}C to 277 \u{b0}C)"));
}

/// H7: a circuit outside the range has no transistor that heats itself. One without
/// self-heating is as it was.
#[test]
fn h7_an_ambient_outside_the_range_is_refused() {
    let of = |temp: f64, node: &str| {
        let mut c = circuit(&format!("\n.model x npn level=4 rth=300\nq1 c b 0 s {node} x\n.control\n"));
        c.options.temp = temp;
        lower(&c, &sumac_models::builders()).map(|_| ()).map_err(|e| e.to_string())
    };
    let words = "q1: the temperature is 501 Celsius, and a transistor that heats itself has a model for -100 to 500 Celsius";
    assert_eq!(of(501.0, "dt"), Err(words.into()));
    assert!(of(500.0, "dt").is_ok() && of(-100.0, "dt").is_ok() && of(501.0, "").is_ok());
}
