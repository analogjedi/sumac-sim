/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The netlists in `examples/`, run through the command as a newcomer runs them. The number that
//! the comment at the head of each tells the reader to look for has to come out, digit for digit,
//! and it has to agree with one that does not come from this simulator.

use sumac::{raw, Plot};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

/// What a run of an example gave.
struct Example {
    text: String,
    warnings: String,
    plots: Vec<Plot>,
    raw: PathBuf,
}

impl Example {
    fn run(name: &str) -> Example {
        let deck = folder().join(name);
        // Tests run side by side, and two of them run the same example.
        static RUNS: AtomicU32 = AtomicU32::new(0);
        let raw = format!("{}-{}-{name}.raw", std::process::id(), RUNS.fetch_add(1, Ordering::Relaxed));
        let raw = Path::new(env!("CARGO_TARGET_TMPDIR")).join(raw);
        let o = Command::new(env!("CARGO_BIN_EXE_sumac"))
            .arg("run")
            .arg(&deck)
            .arg("--raw")
            .arg(&raw)
            .arg("--quiet")
            .output()
            .unwrap();
        let warnings = String::from_utf8(o.stderr).unwrap();
        assert_eq!(o.status.code(), Some(0), "{name}: {warnings}");
        let plots = raw::read(&raw).unwrap();
        Example { text: std::fs::read_to_string(deck).unwrap(), warnings, plots, raw }
    }

    fn signal(&self, plot: &str, name: &str) -> &[f64] {
        let plot = self.plots.iter().find(|p| p.info.name == plot).unwrap_or_else(|| panic!("no plot '{plot}'"));
        plot.signal(name).unwrap_or_else(|| panic!("no signal '{name}'"))
    }

    /// The comment has these words, which begin with a number, and `value` is that number in as
    /// many digits.
    fn says(&self, words: &str, value: f64) {
        assert!(self.text.contains(words), "the comment does not say '{words}'");
        let number = words.split(' ').next().unwrap();
        let digits = number.split('.').nth(1).map_or(0, str::len);
        assert_eq!(format!("{value:.digits$}"), number, "the comment says '{words}', and {value} comes out");
    }
}

impl Drop for Example {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.raw);
    }
}

fn close(what: &str, value: f64, right: f64, within: f64) {
    assert!((value - right).abs() <= within, "{what}: {value} instead of {right}, limit {within}");
}

fn highest(y: &[f64]) -> f64 {
    y.iter().copied().fold(f64::NEG_INFINITY, f64::max)
}

const TRAN: &str = "Transient Analysis";
/// Boltzmann's constant and the charge of the electron.
const K: f64 = 1.380649e-23;
const Q: f64 = 1.602176634e-19;

/// Judged by the closed forms of an RC low-pass.
fn rc() {
    let e = Example::run("rc.cir");
    assert_eq!(e.warnings, "");
    let (tau, rise) = (1e-6, 1e-9);
    let out = *e.signal(TRAN, "out").last().unwrap();
    close("v(out)", out, 1.0 - (-5.0f64).exp() * ((rise / tau as f64).exp() - 1.0) * tau / rise, 1e-6);
    e.says("0.99326 V", out);
    // Complex numbers, the real part and the imaginary part in turn.
    let corner = 1.0 / (2.0 * std::f64::consts::PI * tau);
    let at = e.signal("AC Analysis", "frequency").chunks(2).position(|f| (f[0] / corner - 1.0).abs() < 1e-5).unwrap();
    let out = &e.signal("AC Analysis", "out")[2 * at..][..2];
    close("the real part at the corner", out[0], 0.5, 1e-6);
    close("the imaginary part at the corner", out[1], -0.5, 1e-6);
    e.says("0.707107 there", out[0].hypot(out[1]));
    let noise = e.signal("Integrated Noise", "onoise_total")[0];
    close("the noise", noise, (K * 300.15 / 1e-9).sqrt(), 1e-10);
    e.says("2.036 uV", noise * 1e6);
}

/// Judged by the equations of the two transistors, which have a base current but, at zero volts
/// between base and collector, no Early effect.
fn bandgap() {
    let e = Example::run("bandgap.cir");
    assert_eq!(e.warnings, "");
    let (r1, r2, is, bf, eg, nominal) = (6e3, 53e3, 2e-18, 5.0, 1.17, 300.15);
    let right = |celsius: f64| {
        let t = celsius + 273.15;
        let (vt, ratio) = (K * t / Q, t / nominal);
        let i = vt * 8f64.ln() / r1;
        let saturation = is * ((ratio - 1.0) * eg / vt + 3.0 * f64::ln(ratio)).exp() * (1.0 + 1.0 / bf);
        vt * (i / saturation + 1.0).ln() + r2 * i
    };
    let (celsius, reference) =
        (e.signal("DC transfer characteristic", "temp-sweep"), e.signal("DC transfer characteristic", "ref"));
    assert_eq!(celsius.len(), 34);
    for (&c, &v) in celsius.iter().zip(reference) {
        // The amplifier needs 1.2 uV at its input, which r2 and r1 make eleven times larger.
        close(&format!("v(ref) at {c} C"), v, right(c), 20e-6);
    }
    let at = |c: f64| reference[celsius.iter().position(|&x| x == c).unwrap()];
    assert_eq!(at(40.0), highest(reference));
    assert!(reference.iter().all(|&v| v >= at(-40.0)));
    e.says("1.2239 V at 40 C", at(40.0));
    e.says("1.2220 V at -40 C", at(-40.0));
    e.says("1.9 mV in 165 K", 1e3 * (at(40.0) - at(-40.0)));
    e.says("9.5 ppm/K", 1e6 * (at(40.0) - at(-40.0)) / at(40.0) / 165.0);
}

/// Judged by ngspice 47 at reltol 1e-5 and steps of at most 0.1 ps, whose period is 399.362 ps.
fn ring() {
    let e = Example::run("ring.cir");
    assert_eq!(e.warnings, "");
    let (t, a) = (e.signal(TRAN, "time"), e.signal(TRAN, "a"));
    let up: Vec<f64> = (1..t.len())
        .filter(|&k| a[k - 1] < 0.9 && a[k] >= 0.9)
        .map(|k| t[k - 1] + (t[k] - t[k - 1]) * (0.9 - a[k - 1]) / (a[k] - a[k - 1]))
        .collect();
    assert!(up.len() > 11, "{} periods", up.len());
    let period = (up[up.len() - 1] - up[up.len() - 11]) / 10.0;
    close("the period", period, 399.362e-12, 0.4e-12);
    e.says("399.4 ps", period * 1e12);
    e.says("39.9 ps", period * 1e11);
}

/// Judged by what the resistances in the path of the current lose.
fn buck() {
    let e = Example::run("buck.cir");
    assert_eq!(e.warnings.lines().count(), 1, "{}", e.warnings);
    assert!(e.warnings.contains("v(sw) jumps"), "{}", e.warnings);
    let (path, load) = (30e-3, 0.9);
    let out = 0.36 * 5.0 * load / (load + path);
    let (ripple, current) = ((5.0 - 1.8) * 180e-9 / 1e-6, out / load);
    let heat = path * (current * current + ripple * ripple / 12.0) + 5e-3 * ripple * ripple / 12.0;
    let efficiency = *e.signal(TRAN, "eta").last().unwrap();
    close("the efficiency", efficiency, out * current / (out * current + heat), 5e-5);
    e.says("0.9675", efficiency);
    let (t, coil) = (e.signal(TRAN, "time"), e.signal(TRAN, "i(l1)"));
    e.says("5.94 A", highest(coil));
    e.says("2.58 V", highest(e.signal(TRAN, "out")));
    let last = &coil[t.iter().position(|&t| t >= 199.5e-6).unwrap()..];
    let swing = highest(last) + highest(&last.iter().map(|i| -i).collect::<Vec<_>>());
    close("the ripple", swing, ripple, 1e-3);
    e.says("0.576 A", swing);
}

#[test]
fn every_example_gives_the_number_in_its_comment() {
    let checks: [(&str, fn()); 4] = [("rc.cir", rc), ("bandgap.cir", bandgap), ("ring.cir", ring), ("buck.cir", buck)];
    let mut found: Vec<String> = std::fs::read_dir(folder())
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".cir"))
        .collect();
    let mut checked = checks.map(|(name, _)| name.to_string());
    found.sort();
    checked.sort();
    assert_eq!(found, checked, "an example without a check here, or a check without an example");
    for (_, check) in checks {
        check();
    }
}

/// `examples/look.py`, with which the comments tell the reader to look at the results.
#[test]
fn the_viewer_reads_what_the_command_writes() {
    let look = |arguments: &[&str]| Command::new("python3").arg(folder().join("look.py")).args(arguments).output();
    if look(&["--help"]).is_err() {
        eprintln!("skipped the_viewer_reads_what_the_command_writes: no python3");
        return;
    }
    let e = Example::run("rc.cir");
    let raw = e.raw.to_str().unwrap();
    let said = |arguments: &[&str]| {
        let o = look(arguments).unwrap();
        assert!(o.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let table = said(&[raw]);
    let row: Vec<&str> =
        table.lines().find(|l| l.trim_start().starts_with("out")).unwrap().split_whitespace().collect();
    assert_eq!(row.len(), 5, "{table}");
    let last = *e.signal(TRAN, "out").last().unwrap();
    for (name, shown, right) in
        [("first", row[1], 0.0), ("lowest", row[2], 0.0), ("highest", row[3], last), ("last", row[4], last)]
    {
        close(name, shown.parse().unwrap(), right, 1e-6);
    }
    let noise = table.lines().find_map(|l| l.trim_start().strip_prefix("onoise_total ")).unwrap();
    close("onoise_total", noise.parse().unwrap(), e.signal("Integrated Noise", "onoise_total")[0], 1e-11);
    let corner = said(&[raw, "v(out)", "159.155k"]);
    assert_eq!(corner, "AC Analysis: out is 0.707107, -45.000 degrees at frequency 159155\n");
    // One of the transient and one of the AC analysis.
    let pictures = said(&[raw, "out"]);
    assert_eq!(pictures.matches("+----").count(), 2, "{pictures}");
    for mistake in [&[raw, "nix"][..], &[raw, "out", "1"], &["no such file"]] {
        assert_eq!(look(mistake).unwrap().status.code(), Some(1), "{mistake:?}");
    }
}
