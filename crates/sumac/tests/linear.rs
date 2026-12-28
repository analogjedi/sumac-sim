/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The layer over the engine, on circuits built in code whose answers are known.

use sumac::circuit::{Analysis, Circuit, Device, Kind, Save, Source, Sweep, SweepScale, SweepTarget, Wave, GROUND};
use sumac::{raw, Design, ErrorKind, Mark, Plot, TranSpec, Unit};
use std::f64::consts::TAU;
use std::path::PathBuf;

const R: f64 = 1e3;
const C: f64 = 1e-9;

fn step_source() -> Source {
    let wave =
        Wave::Pulse { v1: 0.0, v2: 1.0, delay: 0.0, rise: 1e-12, fall: 1e-12, width: 1.0, period: 2.0, cycles: 0.0 };
    Source { dc: Some(0.0), ac_mag: 1.0, ac_phase: 0.0, wave: Some(wave) }
}

/// v1 - r1 - out - c1 - ground.
fn low_pass(analyses: Vec<Analysis>) -> Circuit {
    let mut c = Circuit::new("low pass");
    let (a, out) = (c.node("in"), c.node("out"));
    c.add(Device::new("v1", Kind::VSource, &[a, GROUND]).with_source(step_source())).unwrap();
    c.add(Device::new("r1", Kind::Resistor, &[a, out]).with("r", R)).unwrap();
    c.add(Device::new("c1", Kind::Capacitor, &[out, GROUND]).with("c", C)).unwrap();
    c.options.reltol = 1e-5;
    c.analyses = analyses;
    c
}

fn tran(stop: f64, start: f64) -> Analysis {
    Analysis::Tran { step: stop / 100.0, stop, start, max_step: Some(stop / 250.0), uic: false }
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    dir.join(format!("{}-{name}", std::process::id()))
}

fn column<'a>(p: &'a Plot, name: &str) -> &'a [f64] {
    p.signal(name).unwrap_or_else(|| panic!("no {name} among {:?}", p.info.signals))
}

#[test]
fn op_ac_tran_and_dc_match_the_formulas() {
    let dc = Analysis::Dc { sweeps: vec![Sweep { target: SweepTarget::Source(0), start: -1.0, stop: 1.0, step: 0.5 }] };
    let ac = Analysis::Ac { scale: SweepScale::Decade, points: 4, start: 1e3, stop: 1e8 };
    let run = Design::from_circuit(low_pass(vec![Analysis::Op, ac, tran(5e-6, 0.0), dc])).run().unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    let [op, ac, tr, dc] = &run.plots[..] else { panic!("{} plots", run.plots.len()) };

    assert_eq!(op.info.name, "Operating Point");
    assert_eq!(op.points(), 1);
    let names: Vec<&str> = op.info.signals.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["v(in)", "v(out)", "i(v1)"]);
    assert_eq!(op.info.signals[2].unit, Unit::Ampere);

    assert!(ac.info.complex);
    assert_eq!(ac.points(), 21);
    for (f, v) in column(ac, "frequency").chunks(2).zip(column(ac, "v(out)").chunks(2)) {
        let wrc = TAU * f[0] * R * C;
        let (re, im) = (1.0 / (1.0 + wrc * wrc), -wrc / (1.0 + wrc * wrc));
        assert!((v[0] - re).abs() < 1e-12 && (v[1] - im).abs() < 1e-12, "at {}: {v:?}", f[0]);
    }

    let (t, v) = (column(tr, "time"), column(tr, "out"));
    assert_eq!((t[0], t[t.len() - 1]), (0.0, 5e-6));
    assert!(t.windows(2).all(|w| w[1] > w[0]));
    for (&t, &v) in t.iter().zip(v) {
        let exact = if t > 1e-12 { 1.0 - (-(t - 5e-13) / (R * C)).exp() } else { 0.0 };
        assert!((v - exact).abs() < 2e-4, "at {t:e}: {v} instead of {exact}");
    }

    assert_eq!(dc.info.signals[0].name, "v(v-sweep)");
    assert_eq!(column(dc, "v(v-sweep)"), [-1.0, -0.5, 0.0, 0.5, 1.0]);
    assert_eq!(column(dc, "out"), column(dc, "v(v-sweep)"));

    let stats = &run.stats;
    assert_eq!((stats.devices, stats.unknowns), (3, 3));
    // Two node diagonals, the resistor's two off-diagonals, the source's two.
    assert_eq!(stats.matrix_nonzeros, 6);
    assert_eq!(stats.analyses.iter().map(|a| a.analysis).collect::<Vec<_>>(), ["op", "ac", "tran", "dc"]);
    assert_eq!(stats.analyses[2].points, tr.points() as u64);
    // Every step ends at a point. The rows between them are for the charge.
    let points = tr.marks.iter().filter(|m| **m == Mark::Point).count();
    assert_eq!(stats.analyses[2].work.accepted + 1, points as u64);
    let json = stats.to_json();
    for key in ["\"load_s\":", "\"elaborate_s\":", "\"matrix_nonzeros\":6", "\"type\":\"tran\"", "\"accepted\":", "\"refined\":0", "\"renewed\":0"] {
        assert!(json.contains(key), "{key} missing from {json}");
    }
}

#[test]
fn noise_gives_a_spectrum_and_its_total() {
    let noise =
        Analysis::Noise { output: (2, 0), input: 0, scale: SweepScale::Decade, points: 50, start: 1.0, stop: 1e10 };
    let run = Design::from_circuit(low_pass(vec![noise, Analysis::Op])).run().unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    assert_eq!(run.plot_analysis, [0, 0, 1]);
    let (spectrum, total) = (&run.plots[0], &run.plots[1]);
    assert_eq!(run.stats.analyses[0].points, spectrum.points() as u64);
    assert_eq!(spectrum.info.signals[1].unit, Unit::VoltPerRootHertz);
    let kt = 1.380649e-23 * 300.15;
    for (f, v) in column(spectrum, "frequency").iter().zip(column(spectrum, "onoise_spectrum")) {
        let exact = (4.0 * kt * R / (1.0 + (TAU * f * R * C).powi(2))).sqrt();
        assert!((v / exact - 1.0).abs() < 1e-6, "at {f}: {v} instead of {exact}");
    }
    // Over all frequencies a capacitor collects kT/C, whatever the resistor.
    let v = column(total, "v(onoise_total)")[0];
    assert!((v / (kt / C).sqrt() - 1.0).abs() < 2e-3, "{v} instead of {}", (kt / C).sqrt());
    let path = scratch("noise.raw");
    raw::write(&path, &run.plots, raw::Format::Binary).unwrap();
    assert_eq!(raw::read(&path).unwrap(), run.plots);
}

#[test]
fn recording_starts_where_asked() {
    let run = Design::from_circuit(low_pass(vec![tran(5e-6, 2e-6)])).run().unwrap();
    let t = column(&run.plots[0], "time");
    assert_eq!((t[0], t[t.len() - 1]), (2e-6, 5e-6));
    let v = column(&run.plots[0], "out")[0];
    assert!((v - (1.0 - (-2.0f64).exp())).abs() < 2e-4, "{v}");

    let run = Design::from_circuit(low_pass(vec![tran(5e-6, 6e-6)])).run().unwrap();
    assert!(run.error().unwrap().to_string().contains("record"));
}

/// A divider whose top resistor has a temperature coefficient, fed by v1.
fn divider(sweeps: Vec<Sweep>) -> Circuit {
    let mut c = Circuit::new("divider");
    let (a, b) = (c.node("a"), c.node("b"));
    c.add(Device::new("v1", Kind::VSource, &[a, GROUND]).with_source(Source::dc(1.0))).unwrap();
    c.add(Device::new("r1", Kind::Resistor, &[a, b]).with("r", R).with("tc1", 2e-3)).unwrap();
    c.add(Device::new("r2", Kind::Resistor, &[b, GROUND]).with("r", R)).unwrap();
    c.analyses = vec![Analysis::Dc { sweeps }];
    c
}

fn ratio(temp: f64) -> f64 {
    R / (R + R * (1.0 + 2e-3 * (temp - 27.0)))
}

#[test]
fn temperature_sweeps_inside_and_outside_a_source_sweep() {
    let temp = Sweep { target: SweepTarget::Temperature, start: -40.0, stop: 120.0, step: 80.0 };
    let v = Sweep { target: SweepTarget::Source(0), start: 1.0, stop: 2.0, step: 1.0 };
    for sweeps in [vec![temp, v], vec![v, temp]] {
        let temperature_first = sweeps[0].target == SweepTarget::Temperature;
        let run = Design::from_circuit(divider(sweeps)).run().unwrap();
        assert!(run.error().is_none(), "{:?}", run.error());
        let p = &run.plots[0];
        let temps = [-40.0, 40.0, 120.0];
        let expected: Vec<(f64, f64)> = if temperature_first {
            [1.0, 2.0].iter().flat_map(|&v| temps.map(|t| (t, v * ratio(t)))).collect()
        } else {
            temps.iter().flat_map(|&t| [1.0, 2.0].map(|v| (v, v * ratio(t)))).collect()
        };
        assert_eq!(p.info.signals[0].name, if temperature_first { "temp-sweep" } else { "v(v-sweep)" });
        assert_eq!(p.points(), expected.len());
        for ((&x, &b), (want_x, want_b)) in p.columns[0].iter().zip(column(p, "b")).zip(expected) {
            assert_eq!(x, want_x);
            assert!((b - want_b).abs() < 1e-12, "{b} instead of {want_b}");
        }
    }
}

#[test]
fn settings_override_the_circuit() {
    let mut c = divider(vec![]);
    c.analyses = vec![Analysis::Op];
    let mut d = Design::from_circuit(c);
    d.set_temp(127.0).unwrap();
    d.set_option("reltol", 1e-6).unwrap();
    assert!((column(&d.run().unwrap().plots[0], "b")[0] - ratio(127.0)).abs() < 1e-12);
    assert_eq!(d.circuit().unwrap().options.reltol, 1e-6);
    for (name, value) in [("reltol", 0.0), ("itl1", 1.5), ("method", 7.0), ("nothing", 1.0), ("temp", -300.0)] {
        let e = d.set_option(name, value).unwrap_err();
        assert_eq!(e.kind, ErrorKind::Argument, "{name}={value}");
    }
    let said = d.set_option("method", 7.0).unwrap_err().to_string();
    assert_eq!(said, "option 'method' is 0 (trapezoidal), 1 (Gear) or 2 (TR-BDF2)");
    d.set_option("method", 2.0).unwrap();
    d.set_param("w", 1.0).unwrap();
    assert!(d.run().unwrap_err().to_string().contains("'w'"));
}

#[test]
fn raw_files_round_trip_and_stream() {
    let ac = Analysis::Ac { scale: SweepScale::Linear, points: 5, start: 1.0, stop: 1e6 };
    let design = Design::from_circuit(low_pass(vec![Analysis::Op, ac, tran(2e-6, 0.0)]));
    let run = design.run().unwrap();
    for (format, name) in [(raw::Format::Binary, "b.raw"), (raw::Format::Ascii, "a.raw")] {
        let path = scratch(name);
        raw::write(&path, &run.plots, format).unwrap();
        assert_eq!(raw::read(&path).unwrap(), run.plots, "{name}");
        // Written while running, the file holds the same.
        let streamed = scratch(&format!("s{name}"));
        let mut writer = raw::RawWriter::create(&streamed, format).unwrap();
        let empty = design.run_into(&mut writer).unwrap();
        writer.finish().unwrap();
        assert!(empty.plots.is_empty() && empty.error().is_none());
        assert_eq!(raw::read(&streamed).unwrap(), run.plots, "streamed {name}");
    }
    // A file cut short is an error, not a shorter result.
    let path = scratch("cut.raw");
    raw::write(&path, &run.plots, raw::Format::Binary).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() - 5]).unwrap();
    assert!(raw::read(&path).unwrap_err().to_string().contains("cut short"));
}

#[test]
fn saves_choose_the_signals() {
    let mut c = low_pass(vec![Analysis::Op]);
    let out = c.find_node("out").unwrap();
    c.saves = vec![Save::Current(0), Save::Voltage(out), Save::Voltage(out), Save::Voltage(GROUND)];
    let run = Design::from_circuit(c.clone()).run().unwrap();
    let names: Vec<&str> = run.plots[0].info.signals.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["i(v1)", "v(out)", "v(0)"]);

    for (save, culprit) in [(Save::Current(1), "r1"), (Save::Internal(1, "gm".into()), "gm")] {
        c.saves = vec![save];
        let e = Design::from_circuit(c.clone()).run().unwrap_err();
        assert_eq!(e.kind, ErrorKind::Unsupported);
        assert!(e.to_string().contains(culprit), "{e}");
    }
}

#[test]
fn failures_are_reported_per_analysis() {
    let mut c = low_pass(vec![]);
    // A logarithmic sweep cannot start at zero.
    let impossible = Analysis::Ac { scale: SweepScale::Decade, points: 2, start: 0.0, stop: 10.0 };
    c.analyses = vec![impossible, Analysis::Op];
    let run = Design::from_circuit(c).run().unwrap();
    assert_eq!(run.stats.analyses[0].error.as_ref().unwrap().kind, ErrorKind::Argument);
    assert!(run.stats.analyses[1].error.is_none());
    assert_eq!((run.plots.len(), run.plot_analysis.clone()), (1, vec![1]));
    assert!(run.stats.to_json().contains("\"error\":\"cannot sweep frequency"));

    let nothing = Design::from_circuit(low_pass(vec![])).run().unwrap_err();
    assert!(nothing.to_string().contains("analysis"));

    let mut c = low_pass(vec![Analysis::Op]);
    c.add(Device::new("f1", Kind::Cccs, &[1, 0]).with("gain", 1.0).with_controls(&[1])).unwrap();
    let e = Design::from_circuit(c).run().unwrap_err();
    assert!(e.to_string().contains("f1") && e.to_string().contains("r1"), "{e}");
}

#[test]
fn stepping_with_a_source_driven_from_outside() {
    let mut s = Design::from_circuit(low_pass(vec![])).simulation().unwrap();
    let out = s.signal_index("out").unwrap();
    assert_eq!(s.signals()[0].name, "v(0)");
    assert_eq!(s.propose(1.0).unwrap_err().kind, ErrorKind::State);
    assert_eq!(s.set("v1", 1.0, 1e-9).unwrap_err().kind, ErrorKind::State);
    assert!(s.control("r1", None).unwrap_err().to_string().contains("r1"));

    s.control("V1", Some(0.5)).unwrap();
    assert!((s.op().unwrap()[out] - 0.5).abs() < 1e-12);
    s.set("v1", 0.25, 1.0).unwrap();
    assert!((s.op().unwrap()[out] - 0.25).abs() < 1e-12);

    let spec = TranSpec { step: 1e-8, stop: 10e-6, max_step: Some(2e-8), uic: false };
    s.start(&spec).unwrap();
    assert_eq!((s.time().unwrap(), s.value(out).unwrap()), (0.0, 0.25));
    assert_eq!(s.commit(false).unwrap_err().kind, ErrorKind::State);
    assert_eq!(s.control("v1", None).unwrap_err().kind, ErrorKind::State);

    let advance = |s: &mut sumac::Simulation, to: f64| {
        while s.time().unwrap() < to {
            s.propose(to).unwrap();
            s.commit(false).unwrap();
        }
    };
    advance(&mut s, 1e-6);
    s.set("v1", 1.25, 1e-9).unwrap();
    let t1 = s.propose(5e-6).unwrap();
    assert!(t1 > 1e-6 && s.time().unwrap() == 1e-6);
    let end = s.proposed().unwrap().1[out];
    assert_eq!(s.interpolate(out, t1).unwrap(), end);
    assert!((s.interpolate(out, 1e-6).unwrap() - 0.25).abs() < 1e-12);
    assert_eq!(s.interpolate(out, 2.0 * t1).unwrap_err().kind, ErrorKind::Argument);
    // A shorter proposal replaces the longer one.
    let t2 = s.propose(0.5 * (1e-6 + t1)).unwrap();
    assert!(t2 < t1);
    s.commit(false).unwrap();
    advance(&mut s, 3e-6);
    let exact = 1.25 - (-(3e-6 - 1.0005e-6) / (R * C)).exp();
    assert!((s.value(out).unwrap() - exact).abs() < 2e-4);
    assert!(s.stats().accepted > 0);
    advance(&mut s, 10e-6);
    assert_eq!(s.propose(20e-6).unwrap_err().kind, ErrorKind::State);

    // A new start begins afresh, from the value set before the first.
    s.start(&spec).unwrap();
    assert_eq!((s.time().unwrap(), s.value(out).unwrap()), (0.0, 0.25));
    assert_eq!(s.value(99).unwrap_err().kind, ErrorKind::Argument);
}
