/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The netlists in `examples/`, run through the command as a newcomer runs them. The number that
//! the comment at the head of each tells the reader to look for has to come out, digit for digit,
//! and it has to agree with one that does not come from this simulator. Those in `examples/gf180`,
//! `examples/sky130` and `examples/ihp` need the kits of these names.

#[path = "../../sumac/tests/tools/mod.rs"]
mod tools;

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
        let text = std::fs::read_to_string(&deck).unwrap();
        Example::simulate(name, &deck, text, Command::new(env!("CARGO_BIN_EXE_sumac")))
    }

    /// One of `examples/gf180`, with the transistors of one corner.
    fn of_gf180(kit: &Path, name: &str, corner: &str) -> Example {
        let text = std::fs::read_to_string(folder().join("gf180").join(name)).unwrap();
        let typical = "sm141064.spice\" typical";
        assert_eq!(text.matches(typical).count(), 1, "{name}");
        // An installed kit has the same files, which ended in .ngspice until 2025.
        let end = kit.extension().unwrap().to_str().unwrap();
        let asked = text.replace(typical, &format!("sm141064.spice\" {corner}")).replace(".spice\"", &format!(".{end}\""));
        Example::changed(name, corner, text, &asked, "GF180", kit)
    }

    /// One of the examples for a kit whose library has the corner as its section, which `library` ends with.
    /// Every `change` is made in the netlist, the comment stays.
    fn of_kit(variable: &str, kit: &Path, name: &str, corner: [&str; 2], change: &[[&str; 2]]) -> Example {
        let text = std::fs::read_to_string(folder().join(name)).unwrap();
        let library = kit.file_name().unwrap().to_str().unwrap();
        let [typical, other] = corner.map(|corner| format!("{library}\" {corner}\n"));
        assert_eq!(text.matches(&typical).count(), 1, "{name}");
        let mut asked = text.replace(&typical, &other);
        for [old, new] in change {
            assert!(asked.contains(old), "{name} has no '{old}'");
            asked = asked.replace(old, new);
        }
        Example::changed(&name.replace('/', "-"), corner[1], text, &asked, variable, kit)
    }

    /// Runs what was made of an example, with the folder of the kit in the environment.
    fn changed(name: &str, corner: &str, text: String, asked: &str, variable: &str, kit: &Path) -> Example {
        let deck = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-{corner}-{name}", std::process::id()));
        std::fs::write(&deck, asked).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_sumac"));
        command.env(variable, kit.parent().unwrap());
        let e = Example::simulate(name, &deck, text, command);
        std::fs::remove_file(deck).unwrap();
        e
    }

    fn simulate(name: &str, deck: &Path, text: String, mut command: Command) -> Example {
        // Tests run side by side, and two of them run the same example.
        static RUNS: AtomicU32 = AtomicU32::new(0);
        let raw = format!("{}-{}-{name}.raw", std::process::id(), RUNS.fetch_add(1, Ordering::Relaxed));
        let raw = Path::new(env!("CARGO_TARGET_TMPDIR")).join(raw);
        let o = command.arg("run").arg(deck).arg("--raw").arg(&raw).arg("--quiet").output().unwrap();
        let warnings = String::from_utf8(o.stderr).unwrap();
        assert_eq!(o.status.code(), Some(0), "{name}: {warnings}");
        let plots = raw::read(&raw).unwrap();
        Example { text, warnings, plots, raw }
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

/// The mean of the last ten periods of a signal, from one time that it rises past `middle` to the
/// next.
fn period(e: &Example, signal: &str, middle: f64) -> f64 {
    let (t, y) = (e.signal(TRAN, "time"), e.signal(TRAN, signal));
    let up: Vec<f64> = (1..t.len())
        .filter(|&k| y[k - 1] < middle && y[k] >= middle)
        .map(|k| t[k - 1] + (t[k] - t[k - 1]) * (middle - y[k - 1]) / (y[k] - y[k - 1]))
        .collect();
    assert!(up.len() > 11, "{} periods", up.len());
    (up[up.len() - 1] - up[up.len() - 11]) / 10.0
}

/// The mean of a signal over the last `long` seconds.
fn mean(e: &Example, signal: &str, long: f64) -> f64 {
    let (t, y) = (e.signal(TRAN, "time"), e.signal(TRAN, signal));
    let from = t[t.len() - 1] - long;
    let mut area = 0.0;
    for k in 1..t.len() {
        if t[k] > from {
            let begin = t[k - 1].max(from);
            let first = y[k - 1] + (y[k] - y[k - 1]) * (begin - t[k - 1]) / (t[k] - t[k - 1]);
            area += (t[k] - begin) * (first + y[k]) / 2.0;
        }
    }
    area / long
}

/// Judged by ngspice 47 at reltol 1e-5 and steps of at most 0.1 ps, whose period is 399.362 ps.
fn ring() {
    let e = Example::run("ring.cir");
    assert_eq!(e.warnings, "");
    let period = period(&e, "a", 0.9);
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

/// Judged by the closed forms of an RC low-pass, whose resistor is another one in each step.
fn sweep() {
    let e = Example::run("sweep.cir");
    assert_eq!(e.warnings, "");
    let o = Command::new(env!("CARGO_BIN_EXE_sumac")).arg("run").arg(folder().join("sweep.cir")).output().unwrap();
    let said = String::from_utf8(o.stdout).unwrap();
    let table = said.split("measurements of all steps\n").nth(1).unwrap_or_else(|| panic!("no table of all steps: {said}"));
    // Below its heading, until a line that has words.
    let rows: Vec<Vec<f64>> =
        table.lines().skip(1).map_while(|l| l.split_whitespace().map(|w| w.parse().ok()).collect()).collect();
    let resistors = [1e3, 2e3, 5e3];
    assert_eq!(rows.len(), 6, "{table}");
    for (k, row) in rows.iter().enumerate() {
        let (rx, temp) = (resistors[k % 3], [27.0, 77.0][k / 3]);
        assert_eq!(row[..3], [k as f64 + 1.0, rx, temp], "{table}");
        let tau = rx * (1.0 + 2e-3 * (temp - 27.0)) * 1e-9;
        close("the corner", row[3] * 2.0 * std::f64::consts::PI * tau, 1.0, 1e-5);
        // The curve is a line from point to point, and where it reaches 90 % that comes later than
        // the curve does. The six steps are at most 0.71 % off.
        close("the rise time", row[4] / (tau * 9f64.ln()), 1.0, 8e-3);
        // Each step has its own plots, with its values in the title.
        let title = format!("[step {} of 6: rx={rx} temp={temp}]", k + 1);
        let plots: Vec<&str> = e.plots.iter().filter(|p| p.info.title.ends_with(&title)).map(|p| p.info.name.as_str()).collect();
        assert_eq!(plots, ["AC Analysis", TRAN], "{title}");
    }
    e.says("159.155 kHz", rows[0][3] / 1e3);
    e.says("144.686 kHz", rows[3][3] / 1e3);
    e.says("2.213 us", rows[0][4] * 1e6);
}

/// Judged by ngspice 47 at reltol 1e-5 and the same longest step.
fn gf180_ring(kit: &Path) {
    for (corner, words, right) in
        [("typical", "1.020 ns", 1.02066), ("ss", "1.242 ns", 1.24190), ("ff", "0.856 ns", 0.855754)]
    {
        let e = Example::of_gf180(kit, "ring.cir", corner);
        assert_eq!(e.warnings, "");
        let period = period(&e, "n1", 1.65) * 1e9;
        close(&format!("the period, {corner}"), period, right, 1e-3 * right);
        e.says(words, period);
        if corner == "typical" {
            e.says("46.4 ps", 1e3 * period / 22.0);
            e.says("980 MHz", 1e3 / period);
        }
    }
}

/// The magnitude and the phase in degrees of v(out) at every frequency.
fn response(e: &Example) -> (Vec<f64>, Vec<(f64, f64)>) {
    let f = e.signal("AC Analysis", "frequency").chunks(2).map(|f| f[0]).collect();
    let out = e.signal("AC Analysis", "out").chunks(2).map(|v| (v[0].hypot(v[1]), v[1].atan2(v[0]).to_degrees())).collect();
    (f, out)
}

/// Where the magnitude has fallen to `to`, on the straight line between two rows, and the phase there.
fn fallen(f: &[f64], out: &[(f64, f64)], to: f64) -> (f64, f64) {
    let k = out.iter().position(|v| v.0 < to).unwrap();
    let part = (out[k - 1].0 - to) / (out[k - 1].0 - out[k].0);
    (f[k - 1] + (f[k] - f[k - 1]) * part, out[k - 1].1 + (out[k].1 - out[k - 1].1) * part)
}

/// Judged by ngspice 47, with `enable_noisy_r` set for the noise. Its unity gain comes from the
/// same straight line between two rows.
fn gf180_opamp(kit: &Path) {
    let e = Example::of_gf180(kit, "opamp.cir", "typical");
    assert_eq!(e.warnings, "");
    let (f, out) = response(&e);
    close("the gain", out[0].0, 44407.9, 5.0);
    e.says("44407 at 1 Hz", out[0].0);
    e.says("93 dB", 20.0 * out[0].0.log10());
    let (unity, phase) = fallen(&f, &out, 1.0);
    let unity = 1e-6 * unity;
    close("the frequency where the gain is 1", unity, 13.1922, 1e-3);
    close("the phase there", phase, -115.276, 0.01);
    e.says("13.2 MHz", unity);
    e.says("-115 degrees", phase);
    let noise = e.signal("Noise Spectral Density Curves", "inoise_spectrum");
    let frequency = e.signal("Noise Spectral Density Curves", "frequency");
    let at = |f: f64| 1e9 * noise[frequency.iter().position(|&x| (x / f - 1.0).abs() < 1e-6).unwrap()];
    close("the noise at 1 kHz", at(1e3), 246.606, 0.01);
    close("the noise at 1 MHz", at(1e6), 17.8105, 2e-3);
    e.says("247 nV/sqrt(Hz) at 1 kHz", at(1e3));
    e.says("17.8 nV/sqrt(Hz) at 1 MHz", at(1e6));
    let supply = -1e6 * e.signal("Operating Point", "i(vdd)")[0];
    close("the supply current", supply, 131.971, 1e-2);
    e.says("132 uA from vdd", supply);
}

/// Judged by ngspice 47 at reltol 1e-6 and steps of at most 0.2 ns.
fn gf180_doubler(kit: &Path) {
    let e = Example::of_gf180(kit, "doubler.cir", "typical");
    assert_eq!(e.warnings, "");
    let (t, out) = (e.signal(TRAN, "time"), e.signal(TRAN, "out"));
    let first = t.iter().position(|&t| t > 19.9e-6).unwrap();
    let (mut area, mut time) = (0.0, 0.0);
    for k in first..t.len() {
        area += (t[k] - t[k - 1]) * (out[k] + out[k - 1]) / 2.0;
        time += t[k] - t[k - 1];
    }
    let (mean, last) = (area / time, &out[first..]);
    let ripple = 1e3 * (highest(last) + highest(&last.iter().map(|v| -v).collect::<Vec<_>>()));
    let given = *e.signal(TRAN, "ein").last().unwrap();
    let got = *e.signal(TRAN, "eout").last().unwrap();
    close("the output", mean, 5.67009, 2e-3);
    close("the ripple", ripple, 41.51, 0.5);
    close("the energy given", given, 6.9200, 5e-3);
    close("the energy got", got, 6.4300, 3e-3);
    e.says("5.67 V in the mean", mean);
    e.says("42 mV of ripple", ripple);
    e.says("6.92 and", given);
    e.says("6.43 (a volt means a nanojoule)", got);
    e.says("93 %", 100.0 * got / given);
}

/// Judged by ngspice 47 at reltol 1e-5 and the same longest step.
fn sky130_ring(kit: &Path) {
    let areas = [[" ad=0.29 as=0.29 pd=2.58 ps=2.58", ""], [" ad=0.58 as=0.58 pd=4.58 ps=4.58", ""]];
    for (corner, change, words, right) in [
        ("tt", &[][..], "518.5 ps", 518.583),
        ("ss", &[], "739.6 ps", 739.621),
        ("ff", &[], "388.1 ps", 388.225),
        ("tt", &areas, "445 ps", 444.933),
    ] {
        let e = Example::of_kit("SKY130", kit, "sky130/ring.cir", ["tt", corner], change);
        assert_eq!(e.warnings, "");
        let period = period(&e, "n1", 0.9) * 1e12;
        // Without areas ngspice takes a negative capacitance for the side wall in forward bias.
        close(&format!("the period, {corner}"), period, right, if change.is_empty() { 5e-4 } else { 2e-3 } * right);
        e.says(words, period);
        if words == "518.5 ps" {
            e.says("23.6 ps", period / 22.0);
            e.says("1.93 GHz", 1e3 / period);
        }
    }
}

/// Judged by ngspice 47, with `enable_noisy_r` set for the noise. The white noise of these
/// transistors is not the same there, on purpose.
fn sky130_opamp(kit: &Path) {
    let e = Example::of_kit("SKY130", kit, "sky130/opamp.cir", ["tt"; 2], &[]);
    assert_eq!(e.warnings, "");
    let (f, out) = response(&e);
    close("the gain", out[0].0, 4507.64, 0.5);
    e.says("4508 at 1 Hz", out[0].0);
    e.says("73 dB", 20.0 * out[0].0.log10());
    let (unity, phase) = fallen(&f, &out, 1.0);
    close("the frequency where the gain is 1", 1e-6 * unity, 14.5265, 1e-3);
    close("the phase there", phase, -117.454, 0.01);
    e.says("14.5 MHz", 1e-6 * unity);
    e.says("-117 degrees", phase);
    e.says("63 are left", 180.0 + phase);
    let noise = e.signal("Noise Spectral Density Curves", "inoise_spectrum");
    let frequency = e.signal("Noise Spectral Density Curves", "frequency");
    let at = |f: f64| 1e9 * noise[frequency.iter().position(|&x| (x / f - 1.0).abs() < 1e-6).unwrap()];
    close("the noise at 1 kHz", at(1e3), 404.936, 0.1);
    close("the noise at 1 MHz", at(1e6), 28.106 * 1.025, 0.05);
    e.says("405 nV/sqrt(Hz) at 1 kHz", at(1e3));
    e.says("28.8 nV/sqrt(Hz) at 1 MHz", at(1e6));
    let supply = -1e6 * e.signal("Operating Point", "i(vdd)")[0];
    close("the supply current", supply, 131.630, 1e-2);
    e.says("132 uA from vdd", supply);
}

/// Judged by ngspice 47: at rest, without the heat in everything, and with the heat by the slope of
/// its DC sweep from -1 to 1 mV and at frequencies that the heat cannot follow. Its AC analysis has
/// the heat with the wrong sign.
fn ihp_amplifier(kit: &Path) {
    let gain = |e: &Example| {
        let (f, out) = response(e);
        let fast = f.iter().position(|f| (f / 1e9 - 1.0).abs() < 1e-6).unwrap();
        let bandwidth = fallen(&f[fast..], &out[fast..], out[fast].0 / 2f64.sqrt()).0;
        [out[0].0, out[fast].0, 1e-9 * bandwidth]
    };
    for (corner, cold, fast, words) in [
        ("hbt_typ", [5.044265, 5.043787, 79.41391], [4.93539, 79.08393], ["4.94 at 1 GHz", "79.0 GHz"]),
        ("hbt_bcs", [5.596194, 5.595794, 90.0057], [5.455064, 89.69181], ["5.46 at 1 GHz", "89.6 GHz"]),
        ("hbt_wcs", [4.586148, 4.585586, 70.74365], [4.50042, 70.39068], ["4.50 and", "70.4 GHz"]),
    ] {
        let run = |change: &[[&str; 2]]| Example::of_kit("IHP", kit, "ihp/amplifier.cir", ["hbt_typ", corner], change);
        let e = run(&[["Nx=4", "Nx=4 selft=0"]]);
        assert_eq!(e.warnings, "");
        for (value, right) in gain(&e).into_iter().zip(cold) {
            close(&format!("without the heat, {corner}"), value, right, 1e-6 * right);
        }
        if corner == "hbt_typ" {
            e.says("5.04 at 1 kHz", gain(&e)[0]);
        }
        let e = run(&[]);
        assert_eq!(e.warnings, "");
        let [slow, at_1g, bandwidth] = gain(&e);
        close(&format!("the gain at 1 GHz, {corner}"), at_1g, fast[0], 1e-3 * fast[0]);
        close(&format!("the bandwidth, {corner}"), bandwidth, fast[1], 1e-3 * fast[1]);
        e.says(words[0], at_1g);
        e.says(words[1], bandwidth);
        if corner == "hbt_typ" {
            close("the gain at 1 kHz", slow, 5.87398, 1e-3);
            e.says("5.87 at 1 kHz", slow);
            e.says("13.9 dB", 20.0 * at_1g.log10());
            let rest = |name| e.signal("Operating Point", name)[0];
            close("the heat", rest("x1.t"), 12.21025, 1e-3);
            e.says("12.2 K a transistor", rest("x1.t"));
            close("the voltage of the pair", rest("c1") - rest("e"), 2.249870 - 0.7508338, 1e-5);
            e.says("1.5 V, times", rest("c1") - rest("e"));
            close("the supply current", -1e3 * rest("i(vcc)"), 10.99352, 1e-3);
            e.says("11.0 mA from 2.5 V", -1e3 * rest("i(vcc)"));
        }
    }
}

/// Judged by ngspice 47 with the kit's own PSP 103, at reltol 1e-5 and steps of at most 0.1 ps.
fn ihp_ring(kit: &Path) {
    for (corner, change, words, right) in [
        ("mos_tt", &[][..], "584.7 ps", 584.678),
        ("mos_ss", &[], "717.0 ps", 716.980),
        ("mos_ff", &[], "475.1 ps", 475.150),
        ("mos_tt", &[["l=0.13u", "l=0.13u ng=2"]], "515.3 ps", 515.332),
    ] {
        let e = Example::of_kit("IHP", kit, "ihp/ring.cir", ["mos_tt", corner], change);
        assert_eq!(e.warnings, "");
        let long = period(&e, "n1", 0.6) * 1e12;
        close(&format!("the period, {corner}"), long, right, 1e-4 * right);
        e.says(words, long);
        if words == "584.7 ps" {
            e.says("26.6 ps", long / 22.0);
            e.says("1.71 GHz", 1e3 / long);
            let current = -1e6 * mean(&e, "i(vdd)", 10.0 * long * 1e-12);
            close("the supply current", current, 217.296, 0.1);
            e.says("217 uA from vdd", current);
        }
    }
}

/// The names of the netlists in a folder have to be those that have a check here.
fn all_checked<F>(folder: PathBuf, checks: &[(&str, F)]) {
    let mut found: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".cir"))
        .collect();
    let mut checked: Vec<_> = checks.iter().map(|(name, _)| name.to_string()).collect();
    found.sort();
    checked.sort();
    assert_eq!(found, checked, "an example without a check here, or a check without an example");
}

#[test]
fn every_example_gives_the_number_in_its_comment() {
    let checks: [(&str, fn()); 5] =
        [("rc.cir", rc), ("bandgap.cir", bandgap), ("ring.cir", ring), ("buck.cir", buck), ("sweep.cir", sweep)];
    all_checked(folder(), &checks);
    for (_, check) in checks {
        check();
    }
}

#[test]
fn every_example_for_gf180_gives_the_number_in_its_comment() {
    let checks: [(&str, fn(&Path)); 3] =
        [("ring.cir", gf180_ring), ("opamp.cir", gf180_opamp), ("doubler.cir", gf180_doubler)];
    all_checked(folder().join("gf180"), &checks);
    let Some([_, kit]) = tools::gf180("every_example_for_gf180_gives_the_number_in_its_comment") else { return };
    for (_, check) in checks {
        check(&kit);
    }
}

#[test]
fn every_example_for_sky130_gives_the_number_in_its_comment() {
    let checks: [(&str, fn(&Path)); 2] = [("ring.cir", sky130_ring), ("opamp.cir", sky130_opamp)];
    all_checked(folder().join("sky130"), &checks);
    let Some(kit) = tools::sky130("every_example_for_sky130_gives_the_number_in_its_comment") else { return };
    for (_, check) in checks {
        check(&kit);
    }
}

#[test]
fn every_example_for_ihp_gives_the_number_in_its_comment() {
    let checks: [(&str, &str, fn(&Path)); 2] =
        [("amplifier.cir", "cornerHBT.lib", ihp_amplifier), ("ring.cir", "cornerMOSlv.lib", ihp_ring)];
    all_checked(folder().join("ihp"), &checks.map(|(name, _, check)| (name, check)));
    for (_, library, check) in checks {
        let Some(kit) = tools::ihp("every_example_for_ihp_gives_the_number_in_its_comment", library) else { continue };
        check(&kit);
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
    // It says which step a plot is from.
    let swept = Example::run("sweep.cir");
    let values = said(&[swept.raw.to_str().unwrap(), "out", "5u"]);
    assert_eq!(values.lines().count(), 6, "{values}");
    let last = values.lines().last().unwrap();
    assert!(last.starts_with("Transient Analysis, step 6 of 6: rx=5000 temp=77: out is 0.59"), "{last}");
    for mistake in [&[raw, "nix"][..], &[raw, "out", "1"], &["no such file"]] {
        assert_eq!(look(mistake).unwrap().status.code(), Some(1), "{mistake:?}");
    }
}
