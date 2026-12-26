/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The analog halves of the examples in `cosim/examples`, and the call that
//! builds the digital halves.

use sumac_circuit::{Circuit, Device, Kind, NodeId, Source, GROUND};
use sumac_cosim::*;
use sumac_engine::TranSpec;
use std::path::{Path, PathBuf};
use std::process::Command;

pub type AnyError = Box<dyn std::error::Error>;

/// The directory `cosim/`.
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The Python that runs `build.py`. Any will do, and `tools/check` names its own, because there may be
/// no `python3` in the `PATH`. Which one a model runs in is for `build.py` to choose.
pub fn python() -> String {
    let named = |name| std::env::var(name).ok().filter(|program| !program.is_empty());
    named("PYTHON").or_else(|| named("PYTHON_FOR_BUILD_PY")).unwrap_or_else(|| "python3".into())
}

/// Run `build.py LANGUAGE ARGS -o OUTPUT`. On failure the error is what it said.
pub fn build(language: &str, args: &[&str], sources: &[&Path], output: &Path) -> Result<(), String> {
    let done = Command::new(python())
        .arg(root().join("build.py"))
        .arg(language)
        .args(args)
        .args(sources)
        .arg("-o")
        .arg(output)
        .output()
        .map_err(|e| e.to_string())?;
    let said = String::from_utf8_lossy(&done.stderr);
    if done.status.success() {
        // Such as which Python it chose.
        eprint!("{said}");
        Ok(())
    } else {
        Err(said.into_owned())
    }
}

/// Whether a test has to be skipped because this machine cannot build libraries
/// in one of these languages. Says so, and why, in the way `tools/check` counts.
/// A simulator that is installed and does not work is no reason to skip: then the
/// test fails here, with what `build.py check` said.
pub fn lacks(test: &str, languages: &[&str]) -> bool {
    let python = python();
    let done = Command::new(&python).arg(root().join("build.py")).arg("check").args(languages).output();
    let done = done.unwrap_or_else(|e| panic!("{python}: {e}"));
    if done.status.success() {
        return false;
    }
    let why = String::from_utf8_lossy(&done.stdout);
    let missing = done.status.code() == Some(1) && !why.is_empty();
    assert!(missing, "build.py check: {why}{}", String::from_utf8_lossy(&done.stderr));
    // Whoever names a program wants these tests.
    for (variable, language) in [("VERILATOR", "verilator: "), ("IVERILOG", "icarus: "), ("VVP", "icarus: ")] {
        assert!(std::env::var_os(variable).is_none() || !why.contains(language), "{variable} is set, but {why}");
    }
    for language in why.lines() {
        println!("skipped {test}: {language}");
    }
    true
}

/// A new folder among the temporary ones of the system, removed with all it holds
/// when this goes.
pub struct Scratch(PathBuf);

impl Scratch {
    pub fn new(name: &str) -> std::io::Result<Scratch> {
        let folder = std::env::temp_dir().join(format!("sumac-{name}-{}", std::process::id()));
        std::fs::create_dir(&folder)?;
        Ok(Scratch(folder))
    }
    /// Where to build the library `name`.
    pub fn library(&self, name: &str) -> PathBuf {
        self.0.join(format!("{name}{}", std::env::consts::DLL_SUFFIX))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Nothing depends on it, and there is nobody left to tell.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The arguments of `build.py` for one of the examples.
pub fn example(language: &str, name: &str) -> (Vec<&'static str>, PathBuf) {
    let file = match (language, name) {
        ("python", "pwm") => "pwm.py",
        (_, "pll") => "pll.sv",
        (_, "sar") => "sar.v",
        _ => "pwm.v",
    };
    let args = match (language, name) {
        ("python", _) => vec!["--class", "Pwm"],
        (_, "pll") => vec!["--top", "pll"],
        (_, "sar") => vec!["--top", "sar"],
        _ => vec!["--top", "pwm"],
    };
    (args, root().join("examples").join(file))
}

fn add(c: &mut Circuit, name: &str, kind: Kind, nodes: &[NodeId], parameter: &str, value: f64) -> Result<(), AnyError> {
    c.add(Device::new(name, kind, nodes).with(parameter, value))?;
    Ok(())
}

fn supply(c: &mut Circuit, name: &str, node: NodeId, volts: f64) -> Result<(), AnyError> {
    c.add(Device::new(name, Kind::VSource, &[node, GROUND]).with_source(Source::dc(volts)))?;
    Ok(())
}

fn settings(s: &mut Setup, engine: EngineId, real: &str, p: NodeId, sample: Option<(f64, f64)>) -> Result<(), AnyError> {
    s.real_input(engine, real, p, GROUND)?;
    // An engine that cannot say what it will do is told the voltage at fixed
    // times.
    if let Some((first, interval)) = sample {
        s.sample(engine, first, interval)?;
    }
    Ok(())
}

pub struct SarResult {
    pub code: u32,
    pub done: bool,
    pub events: Vec<Event>,
    pub counters: Counters,
}

/// Convert `vin` volts with a reference of 1.8 V. The DAC is an R-2R ladder
/// driven by the eight code bits.
pub fn sar(engine: impl CosimEngine + 'static, vin: f64) -> Result<SarResult, AnyError> {
    let mut c = Circuit::new("sar");
    let [input, finished] = ["in", "done"].map(|n| c.node(n));
    supply(&mut c, "vin", input, vin)?;
    let taps: Vec<NodeId> = (0..8).map(|k| c.node(&format!("n{k}"))).collect();
    add(&mut c, "rend", Kind::Resistor, &[taps[0], GROUND], "r", 2e3)?;
    for k in 0..8 {
        add(&mut c, &format!("c{k}"), Kind::Capacitor, &[taps[k], GROUND], "c", 10e-15)?;
        if k > 0 {
            add(&mut c, &format!("r{k}"), Kind::Resistor, &[taps[k - 1], taps[k]], "r", 1e3)?;
        }
    }
    let mut s = Setup::new(c);
    s.settings.record = true;
    let dut = s.engine("dut", engine)?;
    s.input(dut, "cmp", A2d::volts(input, -0.5e-3, 0.5e-3).against(taps[7]))?;
    for (k, &tap) in taps.iter().enumerate() {
        // The output resistance of a bit is the 2R of its leg.
        s.output(dut, &format!("code[{k}]"), D2a::volts(tap, 0.0, 1.8).resistance(2e3))?;
    }
    // An output is only followed if it is connected to something.
    s.output(dut, "done", D2a::volts(finished, 0.0, 1.8))?;
    let mut sim = s.build(&sumac_models::builders())?;
    sim.run(&TranSpec { step: 1e-9, stop: 100e-9, max_step: None, uic: false }, |_, _| {})?;
    let mut code = 0;
    for k in 0..8 {
        code |= u32::from(sim.value(dut, &format!("code[{k}]"))? == Value::Logic(Logic::L1)) << k;
    }
    let done = sim.value(dut, "done")? == Value::Logic(Logic::L1);
    Ok(SarResult { code, done, events: sim.events().to_vec(), counters: sim.counters() })
}

pub struct PllResult {
    /// Control voltage at the end.
    pub vctrl: f64,
    /// Rising edges of the VCO in the last 2 us.
    pub vco_edges: usize,
    pub counters: Counters,
}

/// The loop around `pll.sv`: a charge pump of 100 uA into a series RC and a
/// capacitor. It locks at 80 MHz, which the VCO reaches at 0.8 V.
pub fn pll(engine: impl CosimEngine + 'static, sample: Option<(f64, f64)>) -> Result<PllResult, AnyError> {
    let mut c = Circuit::new("pll");
    let [up, dn, ctl, zero, out] = ["up", "dn", "ctl", "zero", "vco"].map(|n| c.node(n));
    add(&mut c, "gup", Kind::Vccs, &[GROUND, ctl, up, GROUND], "gain", 100e-6)?;
    add(&mut c, "gdn", Kind::Vccs, &[ctl, GROUND, dn, GROUND], "gain", 100e-6)?;
    add(&mut c, "r1", Kind::Resistor, &[ctl, zero], "r", 7.3e3)?;
    add(&mut c, "c1", Kind::Capacitor, &[zero, GROUND], "c", 60e-12)?;
    add(&mut c, "c2", Kind::Capacitor, &[ctl, GROUND], "c", 6e-12)?;
    // Only for the operating point.
    add(&mut c, "rleak", Kind::Resistor, &[ctl, GROUND], "r", 1e9)?;
    let mut s = Setup::new(c);
    s.settings.record = true;
    let dut = s.engine("dut", engine)?;
    settings(&mut s, dut, "vctrl", ctl, sample)?;
    s.output(dut, "up", D2a::volts(up, 0.0, 1.0))?;
    s.output(dut, "dn", D2a::volts(dn, 0.0, 1.0))?;
    // Connected only so that its edges are reported.
    s.output(dut, "vco", D2a::volts(out, 0.0, 1.0))?;
    // Signals are numbered in the order of the ports: vctrl, up, dn, vco.
    let vco = 3;
    let mut sim = s.build(&sumac_models::builders())?;
    let mut vctrl = 0.0;
    let stop = 10e-6;
    sim.run(&TranSpec { step: 10e-9, stop, max_step: None, uic: false }, |_, x| vctrl = x[ctl as usize])?;
    let vco_edges = sim
        .events()
        .iter()
        .filter(|e| !e.input && e.change.id == vco && e.change.value == Value::Logic(Logic::L1))
        .filter(|e| seconds(e.tick) > stop - 2e-6)
        .count();
    Ok(PllResult { vctrl, vco_edges, counters: sim.counters() })
}

pub struct BuckResult {
    /// Time average of the output over the last 20 us, and its greatest value
    /// at any time.
    pub mean: f64,
    pub peak: f64,
    /// Times of the edges of the gate signal.
    pub gate: Vec<(Tick, Value)>,
    pub counters: Counters,
}

/// A 3.3 V synchronous buck at 1 A. The two switches are the output stage of the
/// gate signal itself: 50 mohm to the input or to ground.
pub fn buck(engine: impl CosimEngine + 'static, sample: Option<(f64, f64)>, stop: f64) -> Result<BuckResult, AnyError> {
    let mut c = Circuit::new("buck");
    let [vin, sw, out] = ["vin", "sw", "out"].map(|n| c.node(n));
    supply(&mut c, "vin", vin, 3.3)?;
    add(&mut c, "l1", Kind::Inductor, &[sw, out], "l", 1e-6)?;
    add(&mut c, "c1", Kind::Capacitor, &[out, GROUND], "c", 10e-6)?;
    add(&mut c, "rload", Kind::Resistor, &[out, GROUND], "r", 1.8)?;
    let mut s = Setup::new(c);
    s.settings.record = true;
    let dut = s.engine("dut", engine)?;
    settings(&mut s, dut, "vout", out, sample)?;
    s.output(dut, "gate", D2a::new(sw, Rails::nodes(GROUND, vin)).resistance(0.05).edges(1e-9, 1e-9))?;
    let mut sim = s.build(&sumac_models::builders())?;
    let (mut area, mut span, mut peak, mut last) = (0.0, 0.0, 0.0f64, (0.0, 0.0));
    sim.run(&TranSpec { step: 20e-9, stop, max_step: None, uic: false }, |t, x| {
        let v = x[out as usize];
        peak = peak.max(v);
        if last.0 >= stop - 20e-6 {
            area += 0.5 * (v + last.1) * (t - last.0);
            span += t - last.0;
        }
        last = (t, v);
    })?;
    let gate = sim.events().iter().filter(|e| !e.input).map(|e| (e.tick, e.change.value)).collect();
    Ok(BuckResult { mean: area / span, peak, gate, counters: sim.counters() })
}
