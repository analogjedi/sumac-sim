/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Everything read from SKY130 against what ngspice makes of it.
//!
//! `data/sky130_tt.inst` has one instance of every subcircuit in section `tt`,
//! and `data/sky130_tt.golden` what ngspice 47, set up as open_pdks does, turned
//! them into: each device with its nodes and parameters as written (`dev`) and
//! as stored in SI units (`stored`), and each distinct evaluated model card.
//! `data/sky130_combined.*` are the same for the "combined" library.
//!
//! These files hold numbers computed from the SkyWater PDK, copyright The
//! SkyWater PDK Authors, licensed under the Apache License 2.0. The licence and
//! what was changed are in the file `LICENSE-SKY130` of this crate.

mod common;

use common::sky130;
use sumac_circuit::{Circuit, Kind, ModelKind, Quantity};
use sumac_netlist::{Deck, Dialect, Error, Variant};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Relative difference allowed. ngspice prints 16 digits.
const TOLERANCE: f64 = 2e-15;

struct Card<'a> {
    name: &'a str,
    kind: &'a str,
    params: Vec<(&'a str, &'a str)>,
}

#[derive(Default)]
struct Report {
    what: String,
    numbers: usize,
    worst: f64,
    worst_at: String,
    problems: Vec<String>,
}

impl Report {
    fn number(&mut self, at: impl Fn() -> String, ours: f64, theirs: f64) {
        self.numbers += 1;
        let off = if ours == theirs { 0.0 } else { (ours - theirs).abs() / ours.abs().max(theirs.abs()) };
        if off > self.worst {
            (self.worst, self.worst_at) = (off, at());
        }
        if off.is_nan() || off > TOLERANCE {
            self.problems.push(format!("{}: {ours:e} instead of {theirs:e}", at()));
        }
    }
    fn finish(self) {
        self.finish_except(&[]);
    }
    /// The differences have to be these.
    fn finish_except(self, known: &[&str]) {
        println!("{}: {} numbers, largest relative difference {:.1e} ({})", self.what, self.numbers, self.worst, self.worst_at);
        let n = self.problems.len();
        assert!(self.problems == known, "{n} differences:\n{}", self.problems[..n.min(40)].join("\n"));
    }
}

fn pairs(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.split_whitespace().map(|p| p.split_once('=').unwrap())
}

fn compare(circuit: &Circuit, golden: &str, what: &str) -> Report {
    let mut report = Report::default();
    let mut cards: Vec<Card> = Vec::new();
    let mut checked_cards = HashSet::new();
    let mut devices = 0;
    let by_name: HashMap<&str, usize> = circuit.devices.iter().enumerate().map(|(k, d)| (d.name.as_str(), k)).collect();
    let find = |theirs: &str| by_name.get(theirs.split_once('.').unwrap().1).map(|k| &circuit.devices[*k]);

    for line in golden.lines() {
        if let Some(rest) = line.strip_prefix("card ") {
            let words: Vec<&str> = rest.split(' ').collect();
            cards.push(Card { name: words[1], kind: words[2], params: Vec::new() });
        } else if let Some(rest) = line.strip_prefix("stored ") {
            let (name, params) = rest.split_once(' ').unwrap();
            let Some(d) = find(name) else { continue };
            for (p, v) in pairs(params) {
                let default = match p {
                    "nf" | "m" | "area" => 1.0,
                    "areab" | "areac" => d.params.get_or("area", 1.0),
                    _ => 0.0,
                };
                report.number(|| format!("{name} stored {p}"), d.params.get_or(p, default), v.parse().unwrap());
            }
        } else if let Some(rest) = line.strip_prefix("dev ") {
            devices += 1;
            let fields: Vec<&str> = rest.split('|').map(str::trim).collect();
            let mut words = fields[0].split(' ');
            let name = words.next().unwrap();
            let Some(d) = find(name) else {
                report.problems.push(format!("{name} is missing"));
                continue;
            };
            let kind = match &name[..1] {
                "r" => Kind::Resistor,
                "c" => Kind::Capacitor,
                "d" => Kind::Diode,
                "q" => Kind::Bjt,
                "m" => Kind::Mosfet,
                other => panic!("unexpected element '{other}'"),
            };
            if d.kind != kind {
                report.problems.push(format!("{name} is a {:?}", d.kind));
            }
            let theirs: Vec<&str> = words.collect();
            let ours: Vec<&str> = d.nodes.iter().map(|n| circuit.node_name(*n)).collect();
            if ours != theirs {
                report.problems.push(format!("{name} is connected to {ours:?} instead of {theirs:?}"));
            }
            for (p, v) in pairs(fields[2]) {
                let v: f64 = v.parse().unwrap();
                // These two have their scale applied in ngspice's `stored`.
                let scale = match (kind, p) {
                    (Kind::Mosfet, "l" | "w" | "pd" | "ps" | "sa" | "sb" | "sd") => 1e-6,
                    (Kind::Mosfet, "ad" | "as") => 1e-12,
                    (Kind::Resistor | Kind::Capacitor, "l" | "w") => 1e-6,
                    _ => 1.0,
                };
                match d.params.get(p) {
                    Some(ours) => report.number(|| format!("{name} {p}"), ours, v * scale),
                    None if p == "m" && v == 1.0 => {}
                    None => report.problems.push(format!("{name} has no '{p}'")),
                }
            }
            match (fields[1], d.model) {
                ("-", None) => {}
                ("-", Some(_)) => report.problems.push(format!("{name} has a model")),
                (_, None) => report.problems.push(format!("{name} has no model")),
                (k, Some(id)) => {
                    let k: usize = k.parse().unwrap();
                    if checked_cards.insert((k, id)) {
                        compare_card(&mut report, &circuit.models[id as usize], &cards[k], name);
                    }
                }
            }
        } else {
            let (p, v) = line.split_once(' ').unwrap();
            cards.last_mut().unwrap().params.push((p, v));
        }
    }
    report.what = format!("{what}: {devices} devices, {} cards", checked_cards.len());
    report
}

fn compare_card(report: &mut Report, ours: &sumac_circuit::ModelCard, theirs: &Card, device: &str) {
    let kind = match theirs.kind {
        "nmos" => ModelKind::Nmos,
        "pmos" => ModelKind::Pmos,
        "npn" => ModelKind::Npn,
        "pnp" => ModelKind::Pnp,
        "d" => ModelKind::D,
        "r" => ModelKind::R,
        "c" => ModelKind::C,
        other => panic!("unexpected model type '{other}'"),
    };
    if ours.name != theirs.name || ours.kind != kind {
        report.problems.push(format!("{device} has model {} ({:?}) instead of {} ({kind:?})", ours.name, ours.kind, theirs.name));
        return;
    }
    let mut names = HashSet::new();
    // The last value for a parameter counts.
    for (p, v) in theirs.params.iter().rev() {
        if p.contains('/') || !names.insert(*p) {
            continue;
        }
        match ours.params.get(p) {
            Some(x) => report.number(|| format!("{device}, model {} {p}", ours.name), x, v.parse().unwrap()),
            None => report.problems.push(format!("model {} has no '{p}'", ours.name)),
        }
    }
    for (p, _) in ours.params.iter() {
        if !names.contains(p.as_str()) {
            report.problems.push(format!("model {} has '{p}', which ngspice does not have", ours.name));
        }
    }
}

fn try_load(lib: &Path, section: &str, instances: &str) -> Result<Circuit, Error> {
    let text = format!("families\n.lib '{}' {section}\n{instances}", lib.display());
    Deck::parse(&text, Path::new("families.cir"), &Dialect::default())?.elaborate(&Variant::default())
}

fn load(lib: &Path, section: &str, instances: &str) -> Circuit {
    try_load(lib, section, instances).unwrap_or_else(|e| panic!("{section}: {e}"))
}

#[test]
fn every_family_matches_ngspice() {
    let Some(lib) = sky130() else { return };
    let circuit = load(&lib, "tt", include_str!("data/sky130_tt.inst"));
    compare(&circuit, include_str!("data/sky130_tt.golden"), "tt").finish();
}

/// open_pdks also has a newer library for several simulators, with fewer and
/// wider bins, and with parameters that depend on the size in more ways.
fn combined() -> Option<PathBuf> {
    let path = sky130()?.parent()?.join("../combined/sky130.lib.spice");
    if !path.is_file() {
        println!("skipped: there is no '{}'", path.display());
        return None;
    }
    Some(path)
}

#[test]
fn every_family_of_the_combined_library_matches_ngspice() {
    let Some(lib) = combined() else { return };
    let circuit = load(&lib, "tt", include_str!("data/sky130_combined.inst"));
    compare(&circuit, include_str!("data/sky130_combined.golden"), "combined").finish_except(&[
        // ngspice scales these three for version 4.5 of BSIM4 only.
        "m.x24.m1 stored sa: 5.1e-7 instead of 5.1e-1",
        "m.x24.m1 stored sb: 5.2e-7 instead of 5.2e-1",
        "m.x24.m1 stored sd: 5.3e-7 instead of 5.3e-1",
        // It reads only the first word of an unquoted value with blanks.
        "m.x901.m1 delvto: -2.5e-3 instead of 3.5e-3",
    ]);
}

#[test]
fn every_section_of_the_combined_library_loads_and_expands() {
    let Some(lib) = combined() else { return };
    let sections = sections(&lib);
    assert!(sections.len() >= 49, "{sections:?}");
    for section in &sections {
        let mut instances: Vec<&str> = include_str!("data/sky130_combined.inst").lines().collect();
        let mut refused = Vec::new();
        let circuit = loop {
            let e = match try_load(&lib, section, &instances.join("\n")) {
                Ok(c) => break c,
                Err(e) => e.to_string(),
            };
            // The section for Monte Carlo runs lacks some devices, and parameters
            // for others. ngspice does not accept those either.
            assert!(section == "mc" && e.contains("unknown "), "{section}: {e}");
            let line = e.rsplit("families.cir:").next().unwrap().split([':', ')']).next().unwrap();
            // After the title and `.lib`.
            instances[line.parse::<usize>().unwrap() - 3] = "";
            refused.push(e);
        };
        assert!(circuit.devices.len() > if section == "mc" { 400 } else { 1000 }, "{section}: {}", circuit.devices.len());
        assert!(refused.len() < 65, "{section}: {}", refused.join("\n"));
    }
}

#[test]
fn transistors_on_edges_get_the_card_that_ngspice_chooses() {
    let Some(lib) = sky130() else { return };
    compare_bins(&lib, include_str!("data/sky130_bins.golden"));
}

/// Elements whose values depend on voltages, at operating points computed by
/// ngspice: `v node volts` and `i element amperes` (or coulombs). The currents
/// are those that flow in ngspice, not what its query `@b1[i]` answers, which
/// lacks the factor for the temperature.
fn compare_bias(lib: &Path, temp: f64, golden: &str) {
    let text = format!("bias\n.lib '{}' tt\n{}", lib.display(), include_str!("data/sky130_bias.inst"));
    let deck = Deck::parse(&text, Path::new("bias.cir"), &Dialect::default()).unwrap();
    let circuit = deck.elaborate(&Variant { temp: Some(temp), ..Variant::default() }).unwrap_or_else(|e| panic!("{e}"));
    let mut volts: HashMap<&str, f64> = HashMap::from([("0", 0.0)]);
    let mut count = [0; 3];
    let mut worst = (0.0, "");
    for line in golden.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        let (name, value) = (words[1], words[2].parse::<f64>().unwrap());
        if words[0] == "v" {
            volts.insert(name, value);
            continue;
        }
        // ngspice turns `x1.rbody` into `b.x1.brbody`.
        let (path, leaf) = name[2..].rsplit_once('.').unwrap();
        let id = circuit.find_device(&format!("{path}.{}", &leaf[1..])).unwrap_or_else(|| panic!("no {name}"));
        let d = &circuit.devices[id as usize];
        let v = |n: sumac_circuit::NodeId| volts[circuit.node_name(n)];
        let ours = match (d.kind, &d.behavior) {
            (Kind::Resistor, None) => {
                count[0] += 1;
                (v(d.nodes[0]) - v(d.nodes[1])) / d.params.get("r").unwrap()
            }
            (Kind::BehavioralI | Kind::BehavioralQ, Some(b)) => {
                count[1 + (d.kind == Kind::BehavioralQ) as usize] += 1;
                let inputs: Vec<f64> = b
                    .inputs
                    .iter()
                    .map(|q| match *q {
                        Quantity::Voltage(n) => v(n),
                        Quantity::Temperature => temp,
                        other => panic!("{name} depends on {other:?}"),
                    })
                    .collect();
                b.program.value(&inputs)
            }
            other => panic!("{name} is {other:?}"),
        };
        // Voltages are printed in 16 digits, which matters where they cancel.
        let floor = if d.kind == Kind::BehavioralQ { 1e-16 } else { 1e-9 };
        let off = (ours - value).abs() / value.abs().max(floor);
        if off > worst.0 {
            worst = (off, name);
        }
        // ngspice rounds the constants inside such expressions to 10 digits.
        assert!(off < 1e-9, "{name} at {temp} C: {ours:e} instead of {value:e}");
    }
    println!("{temp} C: {} currents, {} charges and {} plain resistors, worst relative error {:.1e} ({})", count[1], count[2], count[0], worst.0, worst.1);
}

#[test]
fn voltage_dependent_elements_match_ngspice() {
    let Some(lib) = sky130() else { return };
    compare_bias(&lib, 27.0, include_str!("data/sky130_bias27.golden"));
    compare_bias(&lib, 85.0, include_str!("data/sky130_bias85.golden"));
}

/// The names after `.lib` where a section begins.
fn sections(lib: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(lib).unwrap();
    let words = text.lines().map(|l| l.split_whitespace().collect::<Vec<_>>());
    words.filter(|w| w.len() == 2 && w[0].eq_ignore_ascii_case(".lib")).map(|w| w[1].to_string()).collect()
}

#[test]
fn every_section_loads_and_expands() {
    let Some(lib) = sky130() else { return };
    let sections = sections(&lib);
    assert!(sections.len() >= 51, "{sections:?}");
    // ngspice cannot read the call inside this one: the name of the subcircuit
    // comes after the parameters there.
    let pass = "xp d g s b sky130_fd_pr__special_pfet_pass w=0.14 l=0.15\n";
    let mut devices = HashMap::new();
    for section in &sections {
        // The cards for Monte Carlo runs cover other sizes.
        let instances = if section == "mc" { include_str!("data/sky130_mc.inst") } else { include_str!("data/sky130_tt.inst") };
        let c = load(&lib, section, &format!("{instances}{pass}"));
        *devices.entry(c.devices.len()).or_insert(0) += 1;
        for w in &c.warnings {
            let known = ["has no parameter 'm'", "in a model card has no effect", "are ignored, as in ngspice", "is ignored, as in ngspice"];
            let expected = known.iter().any(|k| w.contains(k));
            assert!(expected, "{section}: {w}");
        }
        assert!(c.devices.iter().any(|d| d.name.starts_with("xp.") && d.kind == Kind::Mosfet));
    }
    println!("number of sections by number of devices: {devices:?}");
    assert_eq!(devices.len(), 2, "sections other than mc should only differ in numbers");
}

/// Files with more answers of ngspice than the repository holds.
fn more_golden() -> Option<PathBuf> {
    let dir = std::env::var_os("SUMAC_GOLDEN").map(PathBuf::from);
    if dir.is_none() {
        println!("skipped: no more golden files, set SUMAC_GOLDEN to their directory");
    }
    dir
}

/// Compares with more golden files, named like `sf_ll-3.golden` with their
/// instances in `sf_ll-3.inst`, in the directory `$SUMAC_GOLDEN`.
#[test]
#[ignore]
fn more_golden_files() {
    let Some(lib) = sky130() else { return };
    let Some(dir) = more_golden() else { return };
    let mut paths: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    paths.retain(|p| p.extension().is_some_and(|e| e == "golden"));
    paths.sort();
    assert!(!paths.is_empty());
    for golden in paths {
        let name = golden.file_stem().unwrap().to_str().unwrap();
        let instances = std::fs::read_to_string(golden.with_extension("inst")).unwrap();
        let circuit = load(&lib, name.split('-').next().unwrap(), &instances);
        compare(&circuit, &std::fs::read_to_string(&golden).unwrap(), name).finish();
    }
}

/// Each line of the file is an instance of a transistor and what ngspice says
/// about the card it chose: lmin, lmax, wmin, wmax and vth0, in six digits.
fn compare_bins(lib: &Path, golden: &str) {
    let instances: String = golden.lines().map(|l| l.split('|').next().unwrap().to_string() + "\n").collect();
    let circuit = load(lib, "tt", &instances);
    assert_eq!(circuit.devices.len(), golden.lines().count());
    let mut wrong = Vec::new();
    for (d, line) in circuit.devices.iter().zip(golden.lines()) {
        let (text, answer) = line.split_once(" | ").unwrap();
        let card = &circuit.models[d.model.unwrap() as usize].params;
        for (name, theirs) in ["lmin", "lmax", "wmin", "wmax", "vth0"].iter().zip(answer.split(' ')) {
            let (ours, theirs) = (card.get(name).unwrap(), theirs.parse::<f64>().unwrap());
            if (ours - theirs).abs() > 1e-5 * theirs.abs() {
                wrong.push(format!("{text}: {name} is {ours:e} instead of {theirs:e}"));
                break;
            }
        }
    }
    let n = wrong.len();
    assert!(n == 0, "{n} of {} differ:\n{}", circuit.devices.len(), wrong[..n.min(30)].join("\n"));
    println!("{} transistors have the card that ngspice chooses", circuit.devices.len());
}

#[test]
#[ignore]
fn more_sizes_on_edges() {
    let Some(lib) = sky130() else { return };
    let Some(dir) = more_golden() else { return };
    compare_bins(&lib, &std::fs::read_to_string(dir.join("tt.grid")).unwrap());
}
