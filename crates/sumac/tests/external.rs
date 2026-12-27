/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Sources that a netlist leaves to the program: `v1 a 0 external`.

use sumac::{Design, ErrorKind, LoadOptions, TranSpec};
use std::path::Path;

const DECK: &str = "external\nv1 in 0 0.5 external\nr1 in out 1k\nc1 out 0 1p\n.op\n.tran 0.1n 10n\n.end\n";

fn design() -> Design {
    Design::parse(DECK, Path::new("external.cir"), &LoadOptions::default()).unwrap()
}

#[test]
fn a_transient_analysis_needs_somebody_to_drive_it() {
    let run = design().run().unwrap();
    // The operating point has a value to go by.
    assert_eq!(run.plots[0].signal("out").unwrap()[0], 0.5);
    let e = run.stats.analyses[1].error.as_ref().unwrap();
    assert_eq!(e.kind, ErrorKind::State);
    assert!(e.to_string().contains("'v1' is an external source"), "{e}");

    // Told to hold a value, it does.
    let mut held = design();
    held.set_external("V1", Some(0.75));
    let run = held.run().unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    assert!(run.plots[1].signal("in").unwrap().iter().all(|&v| v == 0.75));
}

#[test]
fn several_sources_move_together_or_not_at_all() {
    let deck = "two\nv1 a 0 external\nv2 b 0 1 external\nv3 c 0 1\nr1 a m 1k\nr2 b m 1k\nr3 c m 1k\n.end\n";
    let design = Design::parse(deck, Path::new("two.cir"), &LoadOptions::default()).unwrap();
    let mut sim = design.simulation().unwrap();
    let [a, b] = ["a", "b"].map(|n| sim.signal_index(n).unwrap());
    sim.start(&TranSpec { step: 1e-9, stop: 1e-8, max_step: None, uic: false }).unwrap();
    assert_eq!([sim.value(a).unwrap(), sim.value(b).unwrap()], [0.0, 1.0]);

    assert!(sim.set_all(&[("v1", 5.0, 1e-9), ("v3", 5.0, 1e-9)]).unwrap_err().to_string().contains("v3"));
    assert!(sim.set_all(&[("v1", 5.0, 1e-9), ("v2", 5.0, 0.0)]).unwrap_err().to_string().contains("v2"));
    // A ramp without end would leave the source where it is, and of two values for
    // one source only one could hold. Neither may pass before a start either.
    for sim in [&mut sim, &mut design.simulation().unwrap()] {
        for (changes, says) in [
            ([("v1", 5.0, 1e-9), ("v2", 5.0, f64::INFINITY)], "'v2' needs a finite ramp"),
            ([("v1", 5.0, f64::NAN), ("v2", 5.0, 1e-9)], "'v1' needs a finite ramp"),
            ([("v1", 5.0, 1e-9), ("V1", 6.0, 1e-9)], "'V1' is given twice"),
        ] {
            let e = sim.set_all(&changes).unwrap_err();
            assert!(e.kind == ErrorKind::Argument && e.to_string().contains(says), "{e}");
        }
    }
    sim.set_all(&[("v1", 2.0, 1e-9), ("v2", 0.0, 1e-9)]).unwrap();
    while sim.time().unwrap() < 1e-8 {
        let t = sim.propose(1.0).unwrap();
        sim.commit(false).unwrap();
        let part = (t / 1e-9).min(1.0);
        let [va, vb] = [a, b].map(|k| sim.value(k).unwrap());
        assert!((va - 2.0 * part).abs() < 1e-9 && (vb - (1.0 - part)).abs() < 1e-9, "{t:e}: {va} {vb}");
    }
}

/// A source that a program drives beside VBIC transistors, one of which heats itself, gives what the same
/// edges in the netlist give.
#[test]
fn a_driven_source_beside_vbic_transistors() {
    let deck = |source: &str| {
        format!(
            "vbic\n.model n npn level=4 is=1e-17 ibei=1e-19 rci=40 rbi=40 re=1 rcx=10 cje=4e-14 cjc=2e-14 tf=1e-11 vef=40\n\
             .model w npn level=4 is=1e-17 ibei=1e-19 rci=40 rbi=40 re=1 rcx=10 cje=4e-14 cjc=2e-14 tf=1e-11 vef=40 rth=1000 cth=1e-12\n\
             vcc vcc 0 3\nv1 in 0 {source}\nr1 in b 200\nq1 c b 0 0 n\nrc vcc c 1k\nr2 in e 200\nq2 d e 0 0 dt w\nrd vcc d 1k\n\
             cl d 0 50f\n.options reltol=1e-5\n.end\n"
        )
    };
    let (start, edge, stop) = (2e-9, 0.2e-9, 12e-9);
    let run = |source: &str, driven: bool| {
        let design = Design::parse(&deck(source), Path::new("vbic.cir"), &LoadOptions::default()).unwrap();
        let mut sim = design.simulation().unwrap();
        let of = ["c", "d", "dt"].map(|n| sim.signal_index(n).unwrap());
        sim.start(&TranSpec { step: 1e-10, stop, max_step: Some(1e-10), uic: false }).unwrap();
        let mut rows = Vec::new();
        let mut now = 0.0;
        for (until, value) in [(start, 0.6), (start + 5e-9, 0.95), (stop, 0.6)] {
            if driven && now > 0.0 {
                sim.set_all(&[("v1", value, edge)]).unwrap();
            }
            while now < until {
                now = sim.propose(until).unwrap();
                sim.commit(false).unwrap();
            }
            rows.push(of.map(|k| sim.value(k).unwrap()));
        }
        rows
    };
    let table = run("pwl(0 0.6 2n 0.6 2.2n 0.95 7n 0.95 7.2n 0.6)", false);
    let host = run("0.6 external", true);
    for (host, table) in host.iter().zip(&table) {
        for (a, b) in host.iter().zip(table) {
            assert!((a - b).abs() < 1e-4 * b.abs().max(1.0), "{host:?} and {table:?}");
        }
    }
    // Both transistors conduct after the first edge, and the one gets warm.
    assert!(host[1][0] < 1.0 && host[1][1] < 1.0 && host[1][2] > 0.5, "{host:?}");
}
