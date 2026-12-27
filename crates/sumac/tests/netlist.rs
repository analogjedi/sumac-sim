/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Netlists, and SKY130 circuits against ngspice. A test that needs the kit or
//! ngspice says so when it skips.

mod tools;

use sumac::{raw, Design, LoadOptions, Plot};
use std::path::{Path, PathBuf};
use std::process::Command;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn parse(deck: &str) -> Design {
    Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).unwrap()
}

#[test]
fn a_linear_deck_runs_with_its_settings() {
    let deck = "divider\n.param rtop=1k\nv1 in 0 dc 2 ac 1 pulse(0 2 1u 1n 1n 5u 10u)\nr1 in out {rtop}\n\
                r2 out 0 1k\nc1 out 0 1n\n.options reltol=1e-4\n.save v(out) i(v1)\n.op\n.dc v1 0 2 1\n\
                .ac dec 2 1k 100k\n.tran 100n 4u 1u\n.end\n";
    let mut d = parse(deck);
    let run = d.run().unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    assert_eq!(run.plots.len(), 4);
    for p in &run.plots {
        assert!(p.signal("v(out)").is_some() && p.signal("i(v1)").is_some() && p.signal("v(in)").is_none());
    }
    assert!((run.plots[0].signal("out").unwrap()[0] - 1.0).abs() < 1e-12);
    assert_eq!(run.plots[3].signal("time").unwrap()[0], 1e-6);
    assert_eq!(d.circuit().unwrap().options.reltol, 1e-4);

    d.set_param("rtop", 3e3).unwrap();
    d.set_option("reltol", 1e-5).unwrap();
    assert!((d.run().unwrap().plots[0].signal("out").unwrap()[0] - 0.5).abs() < 1e-12);
    assert_eq!(d.circuit().unwrap().options.reltol, 1e-5);

    d.set_external("v1", Some(4.0));
    assert!((d.run().unwrap().plots[0].signal("out").unwrap()[0] - 1.0).abs() < 1e-12);
}

/// Whatever ends a run before its first analysis, the error comes with the warnings: they
/// often tell the cause.
#[test]
fn an_error_comes_with_what_was_noticed_before_it() {
    let failure = |deck: &str| parse(deck).run().unwrap_err();
    let cases = [
        // Nothing to run, because the analysis stands in a control block.
        ("t\nv1 a 0 1\nr1 a 0 1k\n.control\ntran 1n 1u\n.endc\n.end\n", "no analysis", "the '.control' block is not carried out by this call"),
        // Found while the equations are made, and while the names to save are looked up.
        ("t\nv1 a 0 1\nm1 a a 0 0 n\n.model n nmos level=6\n.disto dec 10 1 1g\n.op\n.end\n", "m1", "'.disto'"),
        ("t\nv1 a 0 1\nr1 a 0 1k\n.disto dec 10 1 1g\n.save @r1[x]\n.op\n.end\n", "cannot save", "'.disto'"),
        ("t\nv1 a 0 1\nd1 a 0 d\n.model d d\n.disto dec 10 1 1g\n.save @d1[id]\n.tran 1n 1u\n.end\n", "cannot save", "'.disto'"),
    ];
    for (deck, message, warning) in cases {
        let e = failure(deck);
        assert!(e.to_string().contains(message), "{deck}\n{e}");
        assert!(e.warnings.len() == 1 && e.warnings[0].contains(warning), "{deck}\n{:?}", e.warnings);
    }
    // The source that the program wants to drive was taken for the title.
    let mut d = parse("v1 a 0 dc 1\nr1 a 0 1k\n.op\n.end\n");
    d.set_external("v1", None);
    for e in [d.run().unwrap_err(), d.simulation().err().unwrap()] {
        assert!(e.to_string().contains("no device 'v1'") && e.warnings[0].contains("the first line is the title"), "{e:?}");
    }
    // The same when a simulation is to be stepped by hand.
    let e = parse(cases[1].0).simulation().err().unwrap();
    assert!(e.warnings.len() == 1 && e.warnings[0].contains("'.disto'"), "{e:?}");
}

// ---- SKY130, against ngspice reading the same deck

fn ngspice(program: &Path, folder: &Path, deck: &Path) -> Vec<Plot> {
    std::fs::write(folder.join(".spiceinit"), "set ngbehavior=hsa\nset skywaterpdk\nset ng_nomodcheck\noption klu\n")
        .unwrap();
    let out = folder.join("ngspice.raw");
    let status = Command::new(program).arg("-b").arg("-r").arg(&out).arg(deck).current_dir(folder).output().unwrap();
    assert!(out.exists(), "ngspice failed: {}", String::from_utf8_lossy(&status.stderr));
    raw::read(&out).unwrap()
}

/// A CMOS inverter: transfer curve, operating point and one switching cycle.
fn inverter(library: &Path) -> String {
    format!(
        "sky130 inverter\n.lib \"{}\" tt\n.options reltol=1e-4\n\
         vdd vdd 0 1.8\nvin in 0 dc 0.9 pulse(0 1.8 1n 100p 100p 4n 10n)\n\
         xp out in vdd vdd sky130_fd_pr__pfet_01v8 w=2 l=0.15\n\
         xn out in 0 0 sky130_fd_pr__nfet_01v8 w=1 l=0.15\n\
         cl out 0 10f\n.op\n.dc vin 0 1.8 0.05\n.tran 10p 10n\n.end\n",
        library.display()
    )
}

/// Value at `t` of a sampled signal, linear between samples.
fn at(time: &[f64], v: &[f64], t: f64) -> f64 {
    let k = time.partition_point(|&x| x < t).clamp(1, time.len() - 1);
    v[k - 1] + (v[k] - v[k - 1]) * (t - time[k - 1]) / (time[k] - time[k - 1])
}

#[test]
fn sky130_inverter_agrees_with_ngspice() {
    let name = "sky130_inverter_agrees_with_ngspice";
    let Some(library) = tools::sky130(name) else { return };
    let Some(program) = tools::ngspice(name) else { return };
    let folder = scratch("inverter");
    let deck = folder.join("inverter.cir");
    std::fs::write(&deck, inverter(&library)).unwrap();

    let ours = Design::load(&deck, &LoadOptions::default()).unwrap().run().unwrap();
    assert!(ours.error().is_none(), "{:?}", ours.error());
    let theirs = ngspice(&program, &folder, &deck);
    let find = |plots: &[Plot], name: &str| plots.iter().find(|p| p.info.name == name).cloned().unwrap();

    let (a, b) = (find(&ours.plots, "Operating Point"), find(&theirs, "Operating Point"));
    for signal in ["v(out)", "i(vdd)"] {
        let (x, y) = (a.signal(signal).unwrap()[0], b.signal(signal).unwrap()[0]);
        assert!((x - y).abs() <= 2e-3 * y.abs() + 1e-9, "op {signal}: {x} vs ngspice {y}");
    }
    let (a, b) = (find(&ours.plots, "DC transfer characteristic"), find(&theirs, "DC transfer characteristic"));
    assert_eq!(a.points(), b.points());
    for (x, y) in a.signal("out").unwrap().iter().zip(b.signal("out").unwrap()) {
        assert!((x - y).abs() < 2e-3, "dc v(out): {x} vs ngspice {y}");
    }
    let (a, b) = (find(&ours.plots, "Transient Analysis"), find(&theirs, "Transient Analysis"));
    let (ta, va) = (a.signal("time").unwrap(), a.signal("out").unwrap());
    let (tb, vb) = (b.signal("time").unwrap(), b.signal("out").unwrap());
    // Away from the edges the two must agree closely; on them, the instant of
    // crossing half the supply must.
    for t in [0.9e-9, 3e-9, 4.9e-9, 8e-9, 10e-9] {
        let (x, y) = (at(ta, va, t), at(tb, vb, t));
        assert!((x - y).abs() < 5e-3, "tran v(out) at {t:e}: {x} vs ngspice {y}");
    }
    let crossings = |t: &[f64], v: &[f64]| -> Vec<f64> {
        (1..t.len())
            .filter(|&k| (v[k - 1] - 0.9) * (v[k] - 0.9) < 0.0)
            .map(|k| t[k - 1] + (t[k] - t[k - 1]) * (0.9 - v[k - 1]) / (v[k] - v[k - 1]))
            .collect()
    };
    let (ca, cb) = (crossings(ta, va), crossings(tb, vb));
    assert_eq!(ca.len(), cb.len(), "{ca:?} vs {cb:?}");
    for (x, y) in ca.iter().zip(&cb) {
        assert!((x - y).abs() < 2e-12, "crossing at {x:e} vs ngspice {y:e}");
    }
}

/// Our names and ngspice's must be the same, subcircuits included.
#[test]
fn signal_names_match_ngspice() {
    let name = "signal_names_match_ngspice";
    let Some(program) = tools::ngspice(name) else { return };
    let folder = scratch("names");
    let deck = folder.join("names.cir");
    let text = "names\n.subckt half a b\nvs a m 0\nr1 m b 1k\nr2 b 0 1k\n.ends\nv1 in 0 1\nx1 in out half\n\
                l1 out y 1u\nr3 y 0 1k\n.op\n.end\n";
    std::fs::write(&deck, text).unwrap();
    let ours = Design::load(&deck, &LoadOptions::default()).unwrap().run().unwrap();
    let theirs = ngspice(&program, &folder, &deck);
    let sorted = |p: &Plot| {
        let mut n: Vec<String> = p.info.signals.iter().map(|s| s.name.clone()).collect();
        n.sort();
        n
    };
    assert_eq!(sorted(&ours.plots[0]), sorted(&theirs[0]));
}
