/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The adapters of `cosim/`, against each other and against Sumac. Needs
//! Verilator, Icarus and Python; a test that lacks one of them is skipped.

use sumac_circuit::{Circuit, Device, Kind as Part, Source, GROUND};
use sumac_cosim::*;
use sumac_cosim_adapters::*;
use sumac_engine::TranSpec;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

const NS: Tick = 1_000_000;

fn source(name: &str) -> PathBuf {
    let here = root().join("host/tests/models").join(name);
    if here.exists() {
        here
    } else {
        root().join("examples").join(name)
    }
}

fn target(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}{}", std::env::consts::DLL_SUFFIX))
}

/// Build a library once per test run, however many tests want it.
fn library(language: &str, file: &str, args: &[&str]) -> PathBuf {
    static BUILT: OnceLock<Mutex<HashMap<String, Arc<OnceLock<PathBuf>>>>> = OnceLock::new();
    let tag: String = args.iter().flat_map(|a| a.chars()).filter(char::is_ascii_alphanumeric).collect();
    let name = format!("{language}-{}-{tag}", file.replace('.', "_"));
    let slot = BUILT.get_or_init(Default::default).lock().unwrap().entry(name.clone()).or_default().clone();
    slot.get_or_init(|| {
        let out = target(&name);
        build(language, args, &[&source(file)], &out).unwrap_or_else(|e| panic!("{name}: {e}"));
        out
    })
    .clone()
}

fn open(path: &PathBuf, args: &[&str]) -> Library {
    let options = LibraryOptions { args: args.iter().map(|a| a.to_string()).collect(), seed: 1, log: None };
    Library::open(path, options).unwrap()
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// Random values for some of the inputs at random moments, which practically
/// never coincide with an event inside the model.
fn stimulus(engine: &Library, seed: u64, moments: usize, gap: Tick) -> Vec<(Tick, Vec<Change>)> {
    stimulus_on(engine, seed, moments, gap, 1)
}

/// The same at multiples of `grid`.
fn stimulus_on(engine: &Library, seed: u64, moments: usize, gap: Tick, grid: Tick) -> Vec<(Tick, Vec<Change>)> {
    let mut rng = Rng(seed);
    let mut inputs = Vec::new();
    let mut id = 0;
    for p in &engine.info().ports {
        for _ in 0..p.width {
            if p.dir == Dir::In {
                inputs.push((id, p.kind, p.name.clone()));
            }
            id += 1;
        }
    }
    let random = |rng: &mut Rng, id: u32, kind: sumac_cosim::Kind| match kind {
        sumac_cosim::Kind::Real => Change::real(id, rng.below(2000) as f64 / 1000.0),
        sumac_cosim::Kind::Logic => Change::logic(id, rng.below(2) == 1),
    };
    let mut t = 0;
    let mut all = vec![(0, inputs.iter().map(|i| random(&mut rng, i.0, i.1)).collect::<Vec<_>>())];
    for _ in 0..moments {
        t += grid * (1 + rng.below(gap / grid));
        let mut changes = Vec::new();
        // The clock moves often, a reset rarely, everything else now and then.
        for (id, kind, name) in &inputs {
            let odds = match name.as_str() {
                "clk" => 2,
                "rst" => 40,
                _ => 12,
            };
            if rng.below(odds) == 0 {
                changes.push(match name.as_str() {
                    "rst" => Change::logic(*id, rng.below(4) == 0),
                    _ => random(&mut rng, *id, *kind),
                });
            }
        }
        all.push((t, changes));
    }
    all
}

type Waveform = Vec<(Tick, u32, u64)>;

fn bits(v: Value) -> u64 {
    match v {
        Value::Logic(l) => l as u64,
        Value::Real(r) => r.to_bits(),
    }
}

/// One run of an engine under a stimulus, driven as the kernel drives it.
struct Run {
    stimulus: Vec<(Tick, Vec<Change>)>,
    done: usize,
    raw: Waveform,
}

impl Run {
    fn new(engine: &mut Library, stimulus: Vec<(Tick, Vec<Change>)>) -> Run {
        let mut out = Vec::new();
        engine.start(&stimulus[0].1, &mut out).unwrap();
        let raw = out.iter().map(|c| (0, c.id, bits(c.value))).collect();
        Run { stimulus, done: 1, raw }
    }

    /// Run to the next moment of the stimulus and apply it.
    fn step(&mut self, engine: &mut Library) -> bool {
        let Some((t, changes)) = self.stimulus.get(self.done).cloned() else { return false };
        self.done += 1;
        let mut out = Vec::new();
        loop {
            let r = engine.advance(t, &mut out).unwrap();
            self.raw.extend(out.drain(..).map(|c| (r.tick, c.id, bits(c.value))));
            if r.tick == t {
                break;
            }
        }
        let r = engine.exchange(t, &changes, &mut out).unwrap();
        assert_eq!(r.tick, t);
        self.raw.extend(out.drain(..).map(|c| (t, c.id, bits(c.value))));
        true
    }

    /// The value of every output after each moment at which it changed.
    fn waveform(&self) -> Waveform {
        let mut last: HashMap<(Tick, u32), u64> = HashMap::new();
        for &(t, id, v) in &self.raw {
            last.insert((t, id), v);
        }
        let mut all: Waveform = last.into_iter().map(|((t, id), v)| (t, id, v)).collect();
        all.sort_unstable();
        let mut now = HashMap::new();
        all.retain(|&(_, id, v)| now.insert(id, v) != Some(v));
        all
    }
}

fn run(engine: &mut Library, stimulus: Vec<(Tick, Vec<Change>)>) -> Waveform {
    let mut r = Run::new(engine, stimulus);
    while r.step(engine) {}
    engine.finish().unwrap();
    r.waveform()
}

fn same(a: &Waveform, b: &Waveform) {
    let first = a.iter().zip(b).position(|(x, y)| x != y);
    if let Some(k) = first {
        panic!("waveforms differ first at entry {k}: Verilator {:?}, Icarus {:?}", &a[k..a.len().min(k + 4)], &b[k..b.len().min(k + 4)]);
    }
    assert_eq!(a.len(), b.len(), "one waveform goes on");
}

fn differential(file: &str, top: &str, gap: Tick, seeds: u64, least: usize) {
    differential_on(file, top, gap, 1, seeds, least)
}

fn differential_on(file: &str, top: &str, gap: Tick, grid: Tick, seeds: u64, least: usize) {
    let args = ["--top", top];
    let (v, i) = (library("verilator", file, &args), library("icarus", file, &args));
    let mut entries = 0;
    for seed in 0..seeds {
        let (mut v, mut i) = (open(&v, &[]), open(&i, &[]));
        assert_eq!(v.info().ports, i.info().ports);
        let s = stimulus_on(&v, seed, 1500, gap, grid);
        let (a, b) = (run(&mut v, s.clone()), run(&mut i, s));
        same(&a, &b);
        entries += a.len();
    }
    println!("{file}: {entries} output changes agree to the femtosecond over {seeds} seeds");
    assert!(entries > least * seeds as usize, "only {entries} changes: the stimulus does too little");
}

#[test]
fn differential_stress() {
    if lacks("differential_stress", &["verilator", "icarus"]) {
        return;
    }
    differential("stress.sv", "stress", 4 * NS, 6, 1000);
}

/// Inputs that change together with events inside the model: it acts on the new
/// values.
#[test]
fn differential_coincidences() {
    if lacks("differential_coincidences", &["verilator", "icarus"]) {
        return;
    }
    differential_on("stress.sv", "stress", 6 * NS, NS, 6, 1000);
    differential_on("sampler.sv", "sampler", 20 * NS, 5 * NS, 6, 200);
}

/// A model that reads a voltage at given times, and is told of it at the same times.
#[test]
fn a_sample_is_seen_at_the_moment_it_is_taken() {
    if lacks("a_sample_is_seen_at_the_moment_it_is_taken", &["verilator", "icarus"]) {
        return;
    }
    for (language, sample) in [("verilator", None), ("icarus", Some((0.0, 10e-9))), ("icarus", Some((0.0, 5e-9)))] {
        let mut c = Circuit::new("");
        let [x, a, b] = ["x", "a", "b"].map(|n| c.node(n));
        let ramp = sumac_circuit::Wave::Pwl { points: vec![(0.0, 0.0), (1e-6, 1.0)], delay: 0.0, repeat_from: None };
        c.add(Device::new("v", Part::VSource, &[x, GROUND]).with_source(Source::wave(ramp))).unwrap();
        let mut s = Setup::new(c);
        s.settings.record = true;
        let e = open(&library(language, "sampler.sv", &["--top", "sampler"]), &[]);
        let d = s.engine("dut", e).unwrap();
        s.real_input(d, "x", x, GROUND).unwrap();
        if let Some((first, interval)) = sample {
            s.sample(d, first, interval).unwrap();
        }
        s.output(d, "direct", D2a::volts(a, 0.0, 1.0)).unwrap();
        s.output(d, "clocked", D2a::volts(b, 0.0, 1.0)).unwrap();
        let mut sim = s.build(&sumac_models::builders()).unwrap();
        // Steps of any length, so that the simulator is stopped at any time in between.
        sim.run(&TranSpec { step: 3.7e-9, stop: 0.5e-6, max_step: None, uic: false }, |_, _| {}).unwrap();
        let mut seen = 0;
        for e in sim.events().iter().filter(|e| !e.input) {
            let Value::Real(v) = e.change.value else { panic!("{e:?}") };
            assert!((v - seconds(e.tick) / 1e-6).abs() < 1e-9, "{language}: {v} at {}", e.tick);
            assert_eq!(e.tick % (10 * NS), 0);
            seen += 1;
        }
        assert_eq!(seen, 100, "{language}: two signals, 50 times each");
    }
}

#[test]
fn differential_examples() {
    if lacks("differential_examples", &["verilator", "icarus"]) {
        return;
    }
    differential("sar.v", "sar", 4 * NS, 3, 18);
    differential("pll.sv", "pll", 40 * NS, 3, 1000);
    differential("pwm.v", "pwm", 300 * NS, 3, 100);
}

#[test]
fn instances_do_not_disturb_each_other() {
    if lacks("instances_do_not_disturb_each_other", &["verilator", "icarus"]) {
        return;
    }
    for language in ["verilator", "icarus"] {
        let path = library(language, "stress.sv", &["--top", "stress"]);
        let alone = |seed| {
            let mut e = open(&path, &[]);
            let s = stimulus(&e, seed, 400, 4 * NS);
            run(&mut e, s)
        };
        let (mut a, mut b) = (open(&path, &[]), open(&path, &[]));
        let (sa, sb) = (stimulus(&a, 11, 400, 4 * NS), stimulus(&b, 12, 400, 4 * NS));
        let (mut ra, mut rb) = (Run::new(&mut a, sa), Run::new(&mut b, sb));
        while ra.step(&mut a) | rb.step(&mut b) {}
        assert!(ra.waveform() == alone(11) && rb.waveform() == alone(12), "{language}: instances interfere");
        assert!(ra.waveform() != rb.waveform());
    }
}

#[test]
fn an_engine_can_be_started_again() {
    if lacks("an_engine_can_be_started_again", &["verilator", "icarus"]) {
        return;
    }
    for language in ["verilator", "icarus"] {
        let mut e = open(&library(language, "stress.sv", &["--top", "stress"]), &[]);
        let s = stimulus(&e, 5, 200, 4 * NS);
        let first = Run::new(&mut e, s.clone());
        let mut first = first;
        while first.step(&mut e) {}
        e.reset().unwrap();
        assert_eq!(run(&mut e, s), first.waveform(), "{language}");
    }
}

#[test]
fn parameters_reach_the_top_module() {
    if lacks("parameters_reach_the_top_module", &["verilator", "icarus"]) {
        return;
    }
    for language in ["verilator", "icarus"] {
        let toggles = |args: &[&str]| {
            let mut e = open(&library(language, "stress.sv", args), &[]);
            let quiet = stimulus(&e, 1, 0, NS).remove(0);
            // Without the values at time 0, which are reported either way.
            run(&mut e, vec![quiet, (300 * NS + 1, vec![])]).iter().filter(|c| c.0 > 0).count()
        };
        let (slow, fast) = (toggles(&["--top", "stress", "-G", "STEP=10"]), toggles(&["--top", "stress"]));
        assert!(fast > 2 * slow, "{language}: {fast} against {slow}");
    }
}

#[test]
fn sar_converts_and_both_simulators_tell_the_same_story() {
    if lacks("sar_converts_and_both_simulators_tell_the_same_story", &["verilator", "icarus"]) {
        return;
    }
    let [v, i] = ["verilator", "icarus"].map(|l| library(l, "sar.v", &["--top", "sar"]));
    for code in [0u32, 1, 14, 127, 128, 201, 255] {
        let vin = (code as f64 + 0.5) * 1.8 / 256.0;
        let (a, b) = (sar(open(&v, &[]), vin).unwrap(), sar(open(&i, &[]), vin).unwrap());
        assert_eq!((a.code, a.done, b.code, b.done), (code, true, code, true), "{vin} V");
        let outputs = |r: &SarResult| r.events.iter().filter(|e| !e.input).map(|e| (e.tick, e.change)).collect::<Vec<_>>();
        assert_eq!(outputs(&a), outputs(&b), "{vin} V");
        assert_eq!(a.counters.late_events + b.counters.late_events, 0);
    }
}

#[test]
fn pll_locks() {
    if lacks("pll_locks", &["verilator", "icarus"]) {
        return;
    }
    for (language, sample) in [("verilator", None), ("icarus", Some((0.3e-9, 1e-9)))] {
        let r = pll(open(&library(language, "pll.sv", &["--top", "pll"]), &[]), sample).unwrap();
        println!("{language}: vctrl {} V, {} edges, {:?}", r.vctrl, r.vco_edges, r.counters);
        assert!((r.vctrl - 0.8).abs() < 0.01 && (159..=161).contains(&r.vco_edges), "{language}");
    }
}

#[test]
fn buck_regulates_the_same_in_all_three_languages() {
    if lacks("buck_regulates_the_same_in_all_three_languages", &["verilator", "icarus", "python"]) {
        return;
    }
    let python = library("python", "pwm.py", &["--class", "Pwm"]);
    let [v, i] = ["verilator", "icarus"].map(|l| library(l, "pwm.v", &["--top", "pwm"]));
    let p = buck(open(&python, &[]), None, 150e-6).unwrap();
    let v = buck(open(&v, &[]), None, 150e-6).unwrap();
    let i = buck(open(&i, &[]), Some((499e-9, 500e-9)), 150e-6).unwrap();
    for (name, r) in [("python", &p), ("verilator", &v), ("icarus", &i)] {
        println!("{name}: mean {} V, peak {} V, {} edges", r.mean, r.peak, r.gate.len());
        assert!((r.mean - 1.8).abs() < 0.01 && r.peak < 1.95 && r.gate.len() > 590, "{name}");
    }
    // Python and Verilator see the voltage at the same moments, so their pulses
    // agree but for rounding. Icarus is told a nanosecond earlier, when the
    // voltage differs a little.
    for (name, other, within) in [("verilator", &v, 10), ("icarus", &i, NS / 2)] {
        assert_eq!(p.gate.len(), other.gate.len(), "{name}");
        let worst = p.gate.iter().zip(&other.gate).map(|(a, b)| {
            assert_eq!(a.1, b.1, "{name}: pulses differ at {} and {}", a.0, b.0);
            a.0.abs_diff(b.0)
        });
        let worst = worst.max().unwrap();
        println!("gate edges, Python against {name}: at most {worst} fs apart");
        assert!(worst <= within, "{name}: {worst} fs");
    }
}

fn end_after_go(language: &str, how: u32) -> Result<(Option<Tick>, Vec<Tick>), Error> {
    let how = format!("HOW={how}");
    let e = open(&library(language, "ends.sv", &["--top", "ends", "-G", &how]), &[]);
    let mut c = Circuit::new("");
    let [go, q] = ["go", "q"].map(|n| c.node(n));
    c.add(Device::new("vgo", Part::VSource, &[go, GROUND]).with_source(Source::wave(sumac_circuit::Wave::Pwl {
        points: vec![(0.0, 0.0), (1e-9, 0.0), (2e-9, 1.0)],
        delay: 0.0,
        repeat_from: None,
    })))
    .unwrap();
    let mut s = Setup::new(c);
    s.settings.record = true;
    let d = s.engine("dut", e)?;
    s.input(d, "go", A2d::volts(go, 0.5, 0.5))?;
    s.output(d, "q", D2a::volts(q, 0.0, 1.0))?;
    let mut sim = s.build(&sumac_models::builders())?;
    sim.run(&TranSpec { step: 1e-9, stop: 100e-9, max_step: None, uic: false }, |_, _| {})?;
    let ended = sim.ended_by().map(|e| e.1);
    Ok((ended, sim.events().iter().filter(|e| !e.input).map(|e| e.tick).collect()))
}

#[test]
fn finish_ends_the_run_and_failures_are_errors() {
    if lacks("finish_ends_the_run_and_failures_are_errors", &["verilator", "icarus"]) {
        return;
    }
    for language in ["verilator", "icarus"] {
        let (ended, edges) = end_after_go(language, 0).unwrap();
        // `go` passes its threshold at 1.5 ns.
        let ended = ended.expect("$finish ends the simulation");
        assert!(ended.abs_diff(11_500_000) <= 1000 && edges.len() == 1, "{language}: {ended} {edges:?}");
        for how in [1, 2] {
            let text = end_after_go(language, how).expect_err("$fatal and $stop are failures").to_string();
            assert!(text.contains("dut") && text.contains("$fatal"), "{language} {how}: {text}");
        }
    }
}

#[test]
fn a_model_can_probe_a_node() {
    if lacks("a_model_can_probe_a_node", &["verilator"]) {
        return;
    }
    let e = open(&library("verilator", "probe.sv", &["--top", "probe"]), &[]);
    let mut c = Circuit::new("");
    let [sense, y] = ["sense", "y"].map(|n| c.node(n));
    c.add(Device::new("v", Part::VSource, &[sense, GROUND]).with_source(Source::dc(0.625))).unwrap();
    let mut s = Setup::new(c);
    let d = s.engine("dut", e).unwrap();
    s.tie(d, "go", Value::Logic(Logic::L0)).unwrap();
    s.output(d, "y", D2a::volts(y, 0.0, 1.0)).unwrap();
    let mut sim = s.build(&sumac_models::builders()).unwrap();
    let mut last = 0.0;
    sim.run(&TranSpec { step: 1e-9, stop: 50e-9, max_step: None, uic: false }, |_, x| last = x[y as usize]).unwrap();
    assert!((last - 0.625).abs() < 1e-9, "{last}");
}

fn refusal(language: &str, verilog: &str, args: &[&str]) -> Option<String> {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let file = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("bad{n}.sv"));
    std::fs::write(&file, verilog).unwrap();
    let mut all = vec!["--top", "bad"];
    all.extend(args);
    build(language, &all, &[&file], &target(&format!("bad{n}"))).err()
}

#[test]
fn what_cannot_be_translated_is_refused_by_name() {
    if lacks("what_cannot_be_translated_is_refused_by_name", &["verilator", "icarus"]) {
        return;
    }
    let both = [
        ("module bad(inout wire io); endmodule", "'io'"),
        ("module bad(output logic [3:0] mem [2]); assign mem[0] = 0; assign mem[1] = 0; endmodule", "'mem'"),
        ("module bad(input logic [15:8] high, output logic q); assign q = high[8]; endmodule", "'high'"),
        ("module bad(input logic a, output logic q); assign q = a; endmodule", "there is no module"),
    ];
    for (k, (text, names)) in both.iter().enumerate() {
        for language in ["verilator", "icarus"] {
            let text = if k == 3 { text.replace("bad", "other") } else { text.to_string() };
            let said = refusal(language, &text, &[]).unwrap_or_else(|| panic!("{language} accepted: {text}"));
            // Verilator words the missing module in its own way.
            assert!(said.contains(names) || (k == 3 && said.contains("bad")), "{language}: {said}");
        }
    }
    let release = "module bad(input logic en, output wire q); assign q = en ? 1'b1 : 1'bz; endmodule";
    assert!(refusal("verilator", release, &[]).unwrap().contains("Z is assigned"));
    assert_eq!(refusal("icarus", release, &[]), None);
    let pattern = "module bad(input logic [1:0] a, output logic q);
        always_comb casez (a) 2'b1?: q = 1; default: q = 0; endcase endmodule";
    assert_eq!(refusal("verilator", pattern, &[]), None, "a pattern is not a released output");
    let floating = "module bad(input logic a, output logic q, output logic lost); assign q = a; endmodule";
    assert!(refusal("verilator", floating, &[]).unwrap().contains("'lost'"));
    let fine = "module bad(input logic a, output logic q); assign q = a; endmodule";
    for language in ["verilator", "icarus"] {
        assert!(refusal(language, fine, &["--phase", "nothing=1"]).unwrap().contains("nothing"));
    }
}

#[test]
fn a_released_output_is_z_with_icarus() {
    if lacks("a_released_output_is_z_with_icarus", &["icarus"]) {
        return;
    }
    let mut e = open(&library("icarus", "release.sv", &["--top", "bad"]), &[]);
    let out = run(&mut e, vec![(0, vec![Change::logic(0, false)]), (NS, vec![Change::logic(0, true)]), (2 * NS, vec![])]);
    assert_eq!(out, vec![(0, 1, Logic::Z as u64), (NS, 1, 1)]);
}

#[test]
fn a_hanging_model_is_reported() {
    if lacks("a_hanging_model_is_reported", &["icarus"]) {
        return;
    }
    let mut e = open(&library("icarus", "hang.sv", &["--top", "bad"]), &["timeout=1"]);
    let mut out = Vec::new();
    e.start(&[Change::logic(0, false)], &mut out).unwrap();
    let why = e.exchange(NS, &[Change::logic(0, true)], &mut out).unwrap_err().to_string();
    assert!(why.contains("did not answer"), "{why}");
}

/// The runtime of Verilator would end the whole program.
#[test]
fn a_verilator_model_that_never_settles_is_an_error() {
    if lacks("a_verilator_model_that_never_settles_is_an_error", &["verilator"]) {
        return;
    }
    for how in 0..3 {
        let path = library("verilator", "unrest.sv", &["--top", "unrest", "-G", &format!("HOW={how}")]);
        let options = LibraryOptions { log: Some(Rc::new(|_, _| {})), ..Default::default() };
        let mut e = Library::open(path, options).unwrap();
        let mut out = Vec::new();
        for _ in 0..2 {
            e.start(&[Change::logic(0, false)], &mut out).unwrap();
            let why = e.exchange(NS, &[Change::logic(0, true)], &mut out).unwrap_err().to_string();
            assert!(why.contains("did not converge"), "{how}: {why}");
            e.reset().unwrap();
        }
    }
}

/// What a simulator does at the end may take as long as any other answer.
#[test]
fn a_model_gets_time_to_finish() {
    if lacks("a_model_gets_time_to_finish", &["icarus"]) {
        return;
    }
    // Work for hours and work for a moment, however fast the machine is.
    for (work, args, enough) in [("MILLIONS=1000000", vec!["timeout=1"], false), ("MILLIONS=1", vec![], true)] {
        let mut e = open(&library("icarus", "slow_end.sv", &["--top", "slow_end", "-G", work]), &args);
        e.start(&[Change::logic(0, false)], &mut Vec::new()).unwrap();
        let started = std::time::Instant::now();
        match e.finish() {
            Ok(()) => assert!(enough),
            Err(why) => assert!(!enough && why.to_string().contains("timeout="), "{why}"),
        }
        // The engine waits for the end of the process that it kills, so that one is gone by now.
        let waited = started.elapsed().as_secs_f64();
        assert!(enough || (0.9..60.0).contains(&waited), "{waited} s");
    }
}

fn faulty(class: &str, args: &[&str]) -> Library {
    open(&library("python", "faulty.py", &["--class", class]), args)
}

#[test]
fn python_errors_arrive_with_their_traceback() {
    if lacks("python_errors_arrive_with_their_traceback", &["python"]) {
        return;
    }
    for (class, text) in [("Raises", "deliberately"), ("TooWide", "4 bits wide")] {
        let mut e = faulty(class, &[]);
        let mut out = Vec::new();
        e.start(&[Change::logic(0, false)], &mut out).unwrap();
        let why = e.advance(20 * NS, &mut out).unwrap_err().to_string();
        assert!(why.contains(text) && why.contains("Traceback"), "{why}");
    }
    let log = Rc::new(RefCell::new(String::new()));
    let sink = log.clone();
    let options = LibraryOptions { log: Some(Rc::new(move |_, m| sink.borrow_mut().push_str(m))), ..Default::default() };
    let missing = library("python", "faulty.py", &["--class", "Absent"]);
    assert!(Library::open(missing, options).is_err());
    assert!(log.borrow().contains("Absent"), "{}", log.borrow());
}

#[test]
fn python_can_end_the_simulation_and_hdl_refuses_stray_arguments() {
    if lacks("python_can_end_the_simulation_and_hdl_refuses_stray_arguments", &["verilator", "icarus", "python"]) {
        return;
    }
    let mut e = faulty("Finishes", &[]);
    let mut out = Vec::new();
    e.start(&[Change::logic(0, false)], &mut out).unwrap();
    let r = e.advance(50 * NS, &mut out).unwrap();
    assert!(r.finished && r.tick == 10 * NS, "{r:?}");
    for language in ["verilator", "icarus"] {
        let path = library(language, "stress.sv", &["--top", "stress"]);
        let options = LibraryOptions { args: vec!["speed=11".into()], ..Default::default() };
        let options = LibraryOptions { log: Some(Rc::new(|_, _| {})), ..options };
        let why = Library::open(path, options).err().expect("refused").to_string();
        assert!(why.contains("speed=11"), "{language}: {why}");
    }
}

#[test]
fn a_python_model_may_ask_to_be_woken_from_the_start() {
    if lacks("a_python_model_may_ask_to_be_woken_from_the_start", &["python"]) {
        return;
    }
    let mut e = faulty("Asks", &[]);
    let out = run(&mut e, vec![(0, vec![]), (30 * NS, vec![])]);
    assert_eq!(out, vec![(0, 0, 0), (5 * NS, 0, 1), (15 * NS, 0, 0), (25 * NS, 0, 1)]);
    let why = faulty("AsksForThePast", &[]).start(&[], &mut Vec::new()).unwrap_err().to_string();
    assert!(why.contains("asked to be woken"), "{why}");
}

#[test]
fn python_models_wake_only_at_their_triggers_and_are_separate() {
    if lacks("python_models_wake_only_at_their_triggers_and_are_separate", &["python"]) {
        return;
    }
    let (mut a, mut b) = (faulty("Edges", &["10"]), faulty("Edges", &["100"]));
    let edges = || (0..20u64).map(|k| (k * NS, vec![Change::logic(0, k % 2 == 1)])).collect::<Vec<_>>();
    let (sa, sb) = (edges(), edges());
    let (mut ra, mut rb) = (Run::new(&mut a, sa), Run::new(&mut b, sb));
    while ra.step(&mut a) | rb.step(&mut b) {}
    // q is ids 1 to 8, calls 9 to 16; the last bit of each tells the count.
    for (r, base) in [(&ra, 10u64), (&rb, 100)] {
        let word = |first: u32| {
            let mut v = [0u64; 8];
            for &(_, id, bit) in &r.waveform() {
                if (first..first + 8).contains(&id) {
                    v[(id - first) as usize] = bit;
                }
            }
            v.iter().fold(0, |n, b| n << 1 | b)
        };
        // Ten rising edges, nine falling ones after them.
        assert_eq!((word(1), word(9)), (base + 9, 9));
    }
}

/// Signals: clk, a, edges[3:0], comb, old.
#[test]
fn values_at_time_0_are_not_edges() {
    if lacks("values_at_time_0_are_not_edges", &["verilator", "icarus"]) {
        return;
    }
    let at_start = |language| {
        let mut e = open(&library(language, "initial.sv", &["--top", "initial_values"]), &[]);
        let ones = vec![Change::logic(0, true), Change::logic(1, true)];
        let out = run(&mut e, vec![(0, ones), (10 * NS + 1, vec![])]);
        let of = |id| out.iter().rfind(|c| c.1 == id).unwrap().2;
        (of(2) + of(3) + of(4) + of(5), of(6), of(7))
    };
    // No rising edge is counted, and `always_comb` sees the values.
    assert_eq!(at_start("verilator"), (0, 1, 1));
    // `always @*` waits for a change, which values that were always there are
    // not. Verilator evaluates it regardless. Use always_comb.
    assert_eq!(at_start("icarus"), (0, 1, 0));
}

#[test]
fn phases_settle_which_of_two_inputs_is_first() {
    if lacks("phases_settle_which_of_two_inputs_is_first", &["verilator", "icarus"]) {
        return;
    }
    for language in ["verilator", "icarus"] {
        for (first, q) in [("a", 1u64), ("clk", 0)] {
            let later = if first == "a" { "clk=1" } else { "a=1" };
            let path = library(language, "order.sv", &["--top", "order", "--phase", later]);
            // a is 0 before, so d is 1: q = 1 means the old value was sampled.
            let mut c = Circuit::new("");
            let [go, node] = ["go", "q"].map(|n| c.node(n));
            c.add(Device::new("v", Part::VSource, &[go, GROUND]).with_source(Source::wave(sumac_circuit::Wave::Pwl {
                points: vec![(0.0, 0.0), (1e-9, 0.0), (2e-9, 1.0)],
                delay: 0.0,
                repeat_from: None,
            })))
            .unwrap();
            let mut s = Setup::new(c);
            let d = s.engine("dut", open(&path, &[])).unwrap();
            for signal in ["clk", "a"] {
                s.input(d, signal, A2d::volts(go, 0.5, 0.5)).unwrap();
            }
            s.output(d, "q", D2a::volts(node, 0.0, 1.0)).unwrap();
            let mut sim = s.build(&sumac_models::builders()).unwrap();
            sim.run(&TranSpec { step: 1e-9, stop: 5e-9, max_step: None, uic: false }, |_, _| {}).unwrap();
            // With a applied first the new d = !1 = 0 is sampled.
            let expected = 1 - q;
            assert_eq!(bits(sim.value(d, "q").unwrap()), expected, "{language}, {first} first");
        }
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
        let (from, to) = (entry.path(), to.join(entry.file_name()));
        if from.is_dir() {
            copy(&from, &to);
        } else {
            std::fs::copy(from, to).unwrap();
        }
    }
}

/// The makefile of Verilator splits a path at a blank, whether it is that of the
/// clone, of the model or of the library.
#[test]
fn a_clone_in_a_folder_with_a_blank_builds_models() {
    if lacks("a_clone_in_a_folder_with_a_blank_builds_models", &["verilator", "icarus", "python"]) {
        return;
    }
    let clone = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("a clone  with blanks");
    for part in ["verilator", "icarus", "python", "examples"] {
        copy(&root().join(part), &clone.join("cosim").join(part));
    }
    std::fs::copy(root().join("build.py"), clone.join("cosim/build.py")).unwrap();
    copy(&root().join("../crates/sumac-cosim/include"), &clone.join("crates/sumac-cosim/include"));
    copy(&root().join("host/tests/models"), &clone.join("models"));
    for (language, name, class) in [
        ("verilator", "cosim/examples/sar.v", ["--top", "sar"]),
        ("icarus", "cosim/examples/sar.v", ["--top", "sar"]),
        // With a function in C++ that the model calls.
        ("verilator", "models/probe.sv", ["--top", "probe"]),
        ("python", "cosim/examples/pwm.py", ["--class", "Pwm"]),
    ] {
        let output = clone.join(format!("{language} {}{}", class[1], std::env::consts::DLL_SUFFIX));
        let done = std::process::Command::new(python())
            .arg(clone.join("cosim/build.py"))
            .arg(language)
            .args(class)
            .arg("-o")
            .args([&output, &clone.join(name)])
            .output()
            .unwrap();
        assert!(done.status.success(), "{language} {name}: {}", String::from_utf8_lossy(&done.stderr));
        let engine = open(&output, &[]);
        if class[1] == "sar" {
            let r = sar(engine, 0.77).unwrap();
            assert_eq!((r.code, r.done), (109, true), "{language}");
        }
    }
}

/// A simulator that is installed and does not work is not one that is missing:
/// the tests that need it must fail, not be skipped. `iverilog -V`, for one, says
/// nothing of a version when it cannot write to TMPDIR.
#[test]
fn a_simulator_that_does_not_say_its_version_is_not_taken_for_a_missing_one() {
    // It prints its arguments, and there is no version among them.
    let mute = "/bin/echo";
    for (language, variables) in [("verilator", &["VERILATOR"][..]), ("icarus", &["IVERILOG", "VVP"])] {
        let mut check = std::process::Command::new(python());
        check.arg(root().join("build.py")).args(["check", language]);
        for variable in variables {
            check.env(variable, mute);
        }
        let done = check.output().unwrap();
        let said = String::from_utf8_lossy(&done.stdout);
        assert_eq!(done.status.code(), Some(3), "{language}: {said}{}", String::from_utf8_lossy(&done.stderr));
        assert!(said.contains("/bin/echo does not say which version it is"), "{language}: {said}");
    }
}

/// SystemC is not installed, so this shows no more than that the shim and the
/// example are well-formed C++.
#[test]
fn the_systemc_shim_compiles_against_the_stand_in() {
    let at = |p: &str| format!("-I{}", root().join(p).display());
    for standard in ["-std=c++11", "-std=c++17"] {
        let done = std::process::Command::new(std::env::var("CXX").unwrap_or_else(|_| "c++".into()))
            .args([standard, "-Wall", "-Wextra", "-Werror", "-c", "-o"])
            .arg(PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("pll_sc{standard}.o")))
            .args([at("systemc"), at("systemc/standin"), at("../crates/sumac-cosim/include")])
            .arg(root().join("examples/pll_sc.cpp"))
            .output()
            .unwrap();
        assert!(done.status.success(), "{standard}\n{}", String::from_utf8_lossy(&done.stderr));
    }
}
