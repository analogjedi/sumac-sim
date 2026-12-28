/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Requests and accidents that must end in a message, never in a crash, a hang,
//! a damaged file or a plausible wrong answer.

use sumac::circuit::{Analysis, Circuit, Device, Kind, Source, Sweep, SweepScale, SweepTarget, Wave, GROUND};
use sumac::raw::{Format, RawWriter};
use sumac::{raw, Design, ErrorKind, PlotInfo, Signal, Sink, TranSpec, Unit};
use std::path::PathBuf;

/// v1 - r1 - out - r2 - ground.
fn divider(analyses: Vec<Analysis>) -> Circuit {
    let mut c = Circuit::new("divider");
    let (a, out) = (c.node("in"), c.node("out"));
    c.add(Device::new("v1", Kind::VSource, &[a, GROUND]).with_source(Source::dc(1.0))).unwrap();
    c.add(Device::new("r1", Kind::Resistor, &[a, out]).with("r", 1e3)).unwrap();
    c.add(Device::new("r2", Kind::Resistor, &[out, GROUND]).with("r", 1e3)).unwrap();
    c.analyses = analyses;
    c
}

fn scratch(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-{name}", std::process::id()))
}

fn sweep(target: SweepTarget, start: f64, stop: f64, step: f64) -> Sweep {
    Sweep { target, start, stop, step }
}

fn refused(analysis: Analysis) -> (ErrorKind, String) {
    let run = Design::from_circuit(divider(vec![analysis])).run().unwrap();
    let e = run.error().expect("the analysis was accepted").clone();
    assert!(run.plots.is_empty(), "a refused analysis left a plot behind");
    (e.kind, e.to_string())
}

#[test]
fn frequency_sweeps_too_large_to_hold_are_refused() {
    use SweepScale::*;
    for (scale, points) in [(Linear, 10_usize.pow(13)), (Linear, usize::MAX), (Decade, 10_usize.pow(12))] {
        let (kind, text) = refused(Analysis::Ac { scale, points, start: 1.0, stop: 1e9 });
        assert_eq!(kind, ErrorKind::Argument, "{text}");
        assert!(text.contains("points"), "{text}");
        let noise = Analysis::Noise { output: (2, 0), input: 0, scale, points, start: 1.0, stop: 1e9 };
        assert_eq!(refused(noise).0, ErrorKind::Argument);
    }
}

#[test]
fn dc_sweeps_that_would_record_wrong_values_are_refused() {
    let v1 = SweepTarget::Source(0);
    let temp = SweepTarget::Temperature;
    for target in [v1, temp] {
        let twice = vec![sweep(target, 0.0, 1.0, 1.0), sweep(target, 5.0, 6.0, 1.0)];
        let (kind, text) = refused(Analysis::Dc { sweeps: twice });
        assert_eq!(kind, ErrorKind::Argument, "{text}");
        assert!(text.contains("twice"), "{text}");
    }
    // The product of the counts does not fit any integer.
    let mut c = divider(Vec::new());
    for name in ["v2", "v3"] {
        let n = c.node(name);
        c.add(Device::new(name, Kind::VSource, &[n, GROUND]).with_source(Source::dc(0.0))).unwrap();
    }
    let huge = |d| sweep(SweepTarget::Source(d), 0.0, 1e8, 1.0);
    c.analyses = vec![Analysis::Dc { sweeps: vec![huge(0), huge(3), huge(4)] }];
    let run = Design::from_circuit(c).run().unwrap();
    assert!(run.error().unwrap().to_string().contains("too many points"), "{:?}", run.error());
}

#[test]
fn names_that_would_break_a_raw_file_are_refused() {
    for bad in ["a b", "a\nb", "a\tb", ""] {
        let mut c = divider(vec![Analysis::Op]);
        let n = c.node(bad);
        c.add(Device::new("r3", Kind::Resistor, &[n, GROUND]).with("r", 1.0)).unwrap();
        let e = Design::from_circuit(c).run().unwrap_err();
        assert_eq!(e.kind, ErrorKind::Build, "{bad:?}: {e}");
        let mut c = divider(vec![Analysis::Op]);
        c.add(Device::new(bad, Kind::Resistor, &[1, GROUND]).with("r", 1.0)).unwrap();
        assert!(Design::from_circuit(c).run().is_err(), "device {bad:?}");
    }
}

#[test]
fn a_step_limit_that_is_not_a_number_is_refused() {
    let mut sim = Design::from_circuit(divider(Vec::new())).simulation().unwrap();
    sim.start(&TranSpec { step: 1e-6, stop: 1e-3, max_step: None, uic: false }).unwrap();
    assert_eq!(sim.propose(f64::NAN).unwrap_err().kind, ErrorKind::Argument);
}

fn ramp_info() -> PlotInfo {
    PlotInfo {
        title: "long".into(),
        name: "Transient Analysis".into(),
        complex: false,
        signals: vec![Signal::new("time", Unit::Second), Signal::new("v(a)", Unit::Volt)],
    }
}

/// What a run that is killed leaves behind must load, in ngspice too, which
/// wants the point count and the data to match exactly.
#[test]
fn a_raw_file_that_was_never_finished_still_holds_its_points() {
    for format in [Format::Binary, Format::Ascii] {
        let path = scratch("killed.raw");
        let mut w = RawWriter::create(&path, format).unwrap();
        w.begin(&ramp_info()).unwrap();
        let written = 600_000;
        for k in 0..written {
            w.point(&[k as f64, 1.0]).unwrap();
        }
        // Read before the writer is dropped or finished.
        let plots = raw::read(&path).unwrap();
        let count = plots[0].points();
        assert!(count > written / 2 && count <= written, "{format:?}: {count} points");
        assert_eq!(plots[0].columns[0][count - 1], (count - 1) as f64);
        if format == Format::Binary {
            let bytes = std::fs::read(&path).unwrap();
            let data = bytes.windows(8).position(|w| w == b"Binary:\n").unwrap() + 8;
            assert_eq!(bytes.len() - data, count * 16, "data beyond the announced points");
        }
        drop(w);
        std::fs::remove_file(&path).unwrap();
    }
}

#[test]
fn an_existing_file_survives_a_run_that_cannot_start() {
    let path = scratch("precious.raw");
    std::fs::write(&path, "precious").unwrap();
    let mut w = RawWriter::create(&path, Format::Binary).unwrap();
    assert!(Design::from_circuit(divider(Vec::new())).run_into(&mut w).is_err());
    drop(w);
    assert_eq!(std::fs::read(&path).unwrap(), b"precious");

    // A finished file replaces all of the old one, however long that was.
    std::fs::write(&path, vec![b'x'; 100_000]).unwrap();
    let run = Design::from_circuit(divider(vec![Analysis::Op])).run().unwrap();
    raw::write(&path, &run.plots, Format::Binary).unwrap();
    assert_eq!(raw::read(&path).unwrap()[0].signal("out").unwrap(), [0.5]);
    assert!(std::fs::metadata(&path).unwrap().len() < 1000);
    // With nothing to write, the old results must not stay and look new.
    RawWriter::create(&path, Format::Binary).unwrap().finish().unwrap();
    assert!(!path.exists());
}

#[test]
fn an_ascii_value_without_its_imaginary_part_is_refused() {
    let path = scratch("half.raw");
    let text = "Title: t\nPlotname: AC Analysis\nFlags: complex\nNo. Variables: 2\nNo. Points: 1\nVariables:\n\
                \t0\tfrequency\tfrequency\n\t1\tv(a)\tvoltage\nValues:\n0\t1.0,2.0\n\t3.0\n\n";
    std::fs::write(&path, text).unwrap();
    assert!(raw::read(&path).unwrap_err().to_string().contains("3.0"));
    std::fs::remove_file(&path).unwrap();
}

/// Two simulators stepping at the same time give what each gives alone.
#[test]
fn two_simulators_in_two_threads_do_not_disturb_each_other() {
    fn trace(r: f64) -> Vec<f64> {
        let mut c = divider(Vec::new());
        let wave = Wave::Sin { offset: 0.0, amplitude: 1.0, freq: 1e5, delay: 0.0, damping: 0.0, phase: 0.0 };
        c.devices[0].source = Some(Source::wave(wave));
        c.add(Device::new("c1", Kind::Capacitor, &[2, GROUND]).with("c", 1e-9)).unwrap();
        c.devices[2].params.set("r", r);
        let mut sim = Design::from_circuit(c).simulation().unwrap();
        sim.start(&TranSpec { step: 1e-7, stop: 1e-4, max_step: None, uic: false }).unwrap();
        let mut out = Vec::new();
        while sim.time().unwrap() < 1e-4 {
            sim.propose(1e-4).unwrap();
            sim.commit(false).unwrap();
            out.extend([sim.time().unwrap(), sim.value(2).unwrap()]);
        }
        out
    }
    let alone = [trace(1e3), trace(5e3)];
    let together = std::thread::scope(|s| {
        let threads = [1e3, 5e3].map(|r| s.spawn(move || trace(r)));
        threads.map(|t| t.join().unwrap())
    });
    assert_eq!(alone, together);
}

/// A source may have a DC value that its waveform does not start at, as test
/// benches often do for the sake of `.ac` and `.op`. A transient analysis
/// starts from the waveform.
#[test]
fn a_transient_starts_from_the_waveform_not_the_dc_value() {
    let wave =
        Wave::Pulse { v1: 0.0, v2: 1.0, delay: 1e-6, rise: 1e-9, fall: 1e-9, width: 1e-6, period: 4e-6, cycles: 0.0 };
    let tran = Analysis::Tran { step: 1e-7, stop: 5e-7, start: 0.0, max_step: None, uic: false };
    let mut c = divider(vec![Analysis::Op, tran]);
    c.devices[0].source = Some(Source { dc: Some(5.0), ac_mag: 0.0, ac_phase: 0.0, wave: Some(wave) });
    let run = Design::from_circuit(c).run().unwrap();
    assert_eq!(run.plots[0].signal("out").unwrap(), [2.5]);
    assert!(run.plots[1].signal("out").unwrap().iter().all(|&v| v == 0.0), "{:?}", run.plots[1].signal("out"));
}

/// Netlists are read recursively, and a program that embeds the simulator may
/// call from a thread with little stack: 512 KiB is usual on macOS. This one has half of it.
/// The caller's own part of the work takes 112 to 144 KiB, more without optimisation than
/// with it. If it had to read this netlist too, 512 KiB would not do.
#[test]
fn deeply_nested_netlists_can_be_read_from_a_small_thread() {
    let mut deck = format!("deep\n.param a={{{}1{}}}\nv1 in 0 {{a}}\nx0 in s0\n", "(".repeat(490), ")".repeat(490));
    for k in 0..190 {
        deck += &format!(".subckt s{k} p\nx1 p s{}\n.ends\n", k + 1);
    }
    deck += ".subckt s190 p\nr1 p 0 1k\n.ends\n.op\n.end\n";
    let thread = std::thread::Builder::new().stack_size(256 * 1024).spawn(move || {
        let design = Design::parse(&deck, std::path::Path::new("deep.cir"), &Default::default()).unwrap();
        design.run().unwrap().plots[0].signal("in").unwrap().to_vec()
    });
    assert_eq!(thread.unwrap().join().unwrap(), [1.0]);
}

#[test]
fn an_absurd_thread_count_is_an_error() {
    let mut design = Design::from_circuit(divider(vec![Analysis::Op]));
    design.set_option("threads", 1e6).unwrap();
    let e = design.run().unwrap_err();
    assert_eq!(e.kind, ErrorKind::Argument);
    assert!(e.to_string().contains("threads"), "{e}");
}

/// What grows without bound leaves the range of the numbers at last. The analysis stops before and names it.
/// The first circuit is a capacitor on a negative resistance, which is at 1e200 V after 460.5 us. The second is
/// a network whose rows went up and down by chance from 5e302 V on, to the end of the run and with exit code 0.
#[test]
fn what_grows_without_bound_is_a_stop_and_no_noise() {
    let negative = "negative\nc1 a 0 1n ic=1\nr1 a 0 -1k\n.tran 1u 2m uic\n.end\n";
    let network = "network\nr1 1 0 0.136624\nr2 2 1 246.239\nr3 3 0 43.3364\nr4 4 0 4.78043m\nrx2 4 3 1.72454\n\
                   c0 2 1 0.307504p\nc1 2 0 1.14067p\nc2 1 3 2.41063n ic=-92\nvs in 0 24.24\nrs in 3 16.8176m\n\
                   e0 1 x0 3 0 -3\nvx0 x0 3 1.89\n.tran 1p 50p uic\n.end\n";
    for (deck, from, to) in [(negative, 460e-6, 470e-6), (network, 4e-12, 6e-12)] {
        for reltol in [1e-3, 1e-4, 1e-6] {
            let mut design = Design::parse(deck, std::path::Path::new("grows.cir"), &Default::default()).unwrap();
            design.set_option("reltol", reltol).unwrap();
            let said = design.run().unwrap().error().expect("an honest stop").to_string();
            assert!(said.contains(" has reached "), "{reltol}: {said}");
            let t: f64 = said.split("at t = ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
            assert!((from..to).contains(&t), "{reltol}: {said}");
        }
    }
}

/// The size alone ends the run, so the message may not claim that something grows: here a source is that large.
#[test]
fn a_number_beyond_the_range_is_named_without_a_cause() {
    let deck = "large\nv1 in 0 sin(0 1 1meg)\nb1 a 0 v=1e210*v(in)\nr1 a 0 1\nr2 in 0 1\n.tran 10n 3u\n.end\n";
    let design = Design::parse(deck, std::path::Path::new("large.cir"), &Default::default()).unwrap();
    let said = design.run().unwrap().error().expect("a stop").to_string();
    assert!(said.contains("v(a) has reached 6.3e207 at t = 1e-9 s, and beyond 1e200 nothing is computed."), "{said}");
    assert!(said.contains("If nothing in the circuit is meant to be that large, a loop has too much gain"), "{said}");
}
