/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Sources that take their waveform from a file, or from random numbers.

use sumac::{Control, Design, LoadOptions, Rules, Run, TranSpec};
use std::path::Path;

fn design(text: &str) -> Design {
    Design::parse(text, &Path::new(env!("CARGO_TARGET_TMPDIR")).join("deck.cir"), &LoadOptions::default()).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

/// Runs the lines after a title.
#[track_caller]
fn run(lines: &str) -> Run {
    let run = design(&format!("title\n{lines}\n.end\n")).run().unwrap_or_else(|e| panic!("{e}\n{lines}"));
    assert!(run.error().is_none(), "{:?}", run.error());
    run
}

/// All values of all plots, bit for bit.
fn bits(run: &Run) -> Vec<Vec<u64>> {
    run.plots.iter().flat_map(|p| &p.columns).map(|c| c.iter().map(|v| v.to_bits()).collect()).collect()
}

#[test]
fn a_waveform_from_a_file_gives_the_results_of_the_same_points_in_the_netlist() {
    let file = format!("points-{}.csv", std::process::id());
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(&file);
    std::fs::write(&path, "# time, volts\r\n0, 0\r\n1u, 1\r\n1u, 5\r\n3.3u, -2m\r\n4.7u, 0.1\r\n").unwrap();
    let with = |points: &str| run(&format!("v1 a 0 pwl({points}) td=0.2u r=1u\nr1 a b 1k\nc1 b 0 1n\n.tran 10n 9u"));
    let written = with("0 0 1u 1 1u 5 3.3u -2m 4.7u 0.1");
    let read = with(&format!("file={file}"));
    std::fs::remove_file(&path).unwrap();
    assert!(written.plots[0].points() > 500);
    assert_eq!(bits(&written), bits(&read));
}

/// What is said about lines that must not run.
#[track_caller]
fn refused(lines: &str) -> String {
    match Design::parse(&format!("title\n{lines}\n.end\n"), Path::new("deck.cir"), &LoadOptions::default()).and_then(|d| d.run()) {
        Err(e) => e.to_string(),
        Ok(run) => run.error().unwrap_or_else(|| panic!("this should be refused:\n{lines}")).to_string(),
    }
}

/// The rows of a signal at its own times, and those times.
fn rows<'r>(run: &'r Run, plot: usize, name: &str) -> (&'r [f64], &'r [f64]) {
    (&run.plots[plot].columns[0], run.plots[plot].signal(name).unwrap())
}

#[test]
fn noise_begins_at_the_dc_value() {
    let lines = "v1 a 0 dc 2 ac 1 trnoise(1m 1u 1 1m 5m 2u 3u)\nv2 b 0 dc 1 trrandom(2 10u 25u 0.1 3)\nr1 a c 1k\nr2 c 0 1k\n\
                 .op\n.dc v1 0 1 1\n.ac lin 1 1k 1k\n.noise v(c) v1 lin 1 1k 1k\n.tran 1u 100u\n";
    let run = run(lines);
    let at = |plot: usize, name: &str| run.plots[plot].signal(name).unwrap();
    assert_eq!((at(0, "a")[0], at(0, "b")[0]), (2.0, 1.0));
    assert_eq!((at(1, "a"), at(1, "b")), (&[0.0, 1.0][..], &[1.0, 1.0][..]));
    assert_eq!(at(2, "a"), [1.0, 0.0]);
    let last = run.plots.len() - 1;
    let (time, b) = rows(&run, last, "b");
    assert_eq!((at(last, "a")[0], b[0]), (2.0, 4.0));
    // As in ngspice 47: 4 V until 25 us. Then a value for 10 us each.
    assert!(time.iter().zip(b).filter(|p| *p.0 <= 25e-6).all(|p| *p.1 == 4.0));
    for k in 0..7 {
        let from = 25e-6 + k as f64 * 10e-6;
        let v: Vec<f64> = time.iter().zip(b).filter(|p| *p.0 > from + 0.02e-6 && *p.0 < from + 9.99e-6).map(|p| *p.1).collect();
        assert!(v.len() > 5 && v.iter().all(|x| *x == v[0]) && v[0] != 4.0, "{k}: {v:?}");
    }
}

/// The run has a row at every sample, and what the source says is what the circuit gets.
#[test]
fn every_sample_is_a_row() {
    let run = run("v1 a 0 trnoise(1m 1u)\nr1 a b 1k\nr2 b 0 1k\n.tran 1u 20m\n");
    let (time, b) = rows(&run, 0, "b");
    let mut found = Vec::new();
    let mut k = 1;
    for (t, v) in time.iter().zip(b) {
        if (t - k as f64 * 1e-6).abs() < 1e-15 {
            found.push(2.0 * v);
            k += 1;
        }
    }
    assert_eq!(found.len(), 20_000);
    let mean = found.iter().sum::<f64>() / 2e4;
    let rms = (found.iter().map(|v| v * v).sum::<f64>() / 2e4).sqrt();
    let beyond = found.iter().filter(|v| v.abs() > 2e-3).count() as f64 / 2e4;
    assert!(mean.abs() < 3e-5 && (rms - 1e-3).abs() < 3e-5 && (beyond - 0.0455).abs() < 0.006, "{mean} {rms} {beyond}");
}

#[test]
fn steps_have_two_levels() {
    let run = run("v1 a 0 dc 1 trnoise(0 0 0 0 10m 20u 40u)\nr1 a 0 1k\n.tran 100u 20m\n");
    let (time, a) = rows(&run, 0, "a");
    let (mut up, mut whole) = (0.0, 0.0);
    for k in 1..time.len() {
        let h = time[k] - time[k - 1];
        whole += h;
        up += 0.5 * h * (a[k] + a[k - 1] - 2.0) / 0.01;
    }
    // 40 of 60 us. Some 333 cycles let the share vary by 3 %.
    assert!((up / whole - 2.0 / 3.0).abs() < 0.07, "{}", up / whole);
    let between = a.iter().filter(|&&v| v != 1.0 && v != 1.01).count();
    assert!(a.contains(&1.0) && a.contains(&1.01) && between < a.len() / 3, "{between} of {}", a.len());
}

/// Another source, other cards before it, and not a digit of the first one changes where both
/// runs have a row.
#[test]
fn another_source_changes_nothing() {
    let first = "v1 a 0 trnoise(1m 1u 1 1m 5m 20u 40u)\nr1 a 0 1k\n";
    let alone = run(&format!("{first}.tran 1u 1m"));
    let together = run(&format!("v2 b 0 trnoise(2m 1u 0.5 1m)\nr2 b 0 1k\nv3 c 0 trrandom(1 7u)\nr3 c 0 1\n{first}.tran 1u 1m"));
    let ((ta, a), (tb, b)) = (rows(&alone, 0, "a"), rows(&together, 0, "a"));
    let both: Vec<(f64, f64)> = ta.iter().zip(a).filter_map(|(t, x)| tb.iter().position(|u| u == t).map(|k| (*x, b[k]))).collect();
    assert!(both.len() > 1000 && both.iter().all(|p| p.0.to_bits() == p.1.to_bits()), "{}", both.len());
}

#[test]
fn an_analysis_does_not_run_out_of_noise() {
    let deck = "title\nv1 a 0 trnoise(0 1u 1 1m)\nr1 a 0 1k\n.tran 1u 1m\n.end\n";
    let mut sim = design(deck).simulation().unwrap();
    let spec = |stop: f64| TranSpec { step: 1e-6, stop, max_step: None, uic: false };
    sim.start(&spec(1e-3)).unwrap();
    let message = "the 1/f noise of 'v1' was made for 1 ms, and this analysis runs to 2 ms";
    assert_eq!(sim.start(&spec(2e-3)).unwrap_err().to_string(), message);
    let steps = deck.replace("0 1u 1 1m", "0 0 0 0 1m 1u 1u");
    let mut sim = design(&steps).simulation().unwrap();
    assert_eq!(sim.start(&spec(2e-3)).unwrap_err().to_string(), message.replace("1/f", "step"));
    // White noise has no end, and a command makes the source anew.
    design(&deck.replace("0 1u 1 1m", "1m 1u")).simulation().unwrap().start(&spec(2e-3)).unwrap();
    let block = deck.replace(".end\n", ".control\ntran 1u 2m\nmeas tran last max v(a) from=1.5m to=2m\n.endc\n.end\n");
    let outcome = design(&block).simulate(&Rules::default(), &mut Control::default()).unwrap();
    assert!(outcome.steps[0].output.iter().all(|l| !l.error), "{:?}", outcome.steps[0].output);
}

#[test]
fn noise_without_a_step_is_refused() {
    let message = refused("v1 a 0 trnoise(1m)\nr1 a 0 1\n.tran 1n 1u");
    assert_eq!(message, "deck.cir:2: 'trnoise' has an amplitude but no time step: its second number must be above 0");
}
