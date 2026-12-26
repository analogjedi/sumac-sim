/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! No step passes over the wave of a source, whatever the circuit does or does not notice of
//! it, and a wave that is not there costs nothing. docs/architecture.md has the rule.

use sumac::{Design, LoadOptions, Run};
use std::f64::consts::TAU;
use std::path::Path;

fn run(deck: &str) -> Run {
    let run = Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none(), "{:?}\n{deck}", run.error());
    run
}

/// How far `wave` is from the straight line between two rows of v(a) at most.
fn farthest(run: &Run, wave: impl Fn(f64) -> f64) -> f64 {
    let p = &run.plots[0];
    let (t, v) = (p.signal("time").unwrap(), p.signal("v(a)").unwrap());
    let mut most = 0.0f64;
    for (t, v) in t.windows(2).zip(v.windows(2)) {
        for part in (1..40).map(|k| k as f64 / 40.0) {
            most = most.max((wave(t[0] + (t[1] - t[0]) * part) - (v[0] + (v[1] - v[0]) * part)).abs());
        }
    }
    most
}

/// Nothing in these circuits stores charge, so every row is exact and the error of a step
/// says nothing about its length. The first step after the start of the wave would be a
/// whole number of periods with some of the print steps.
#[test]
fn a_wave_is_followed_from_its_first_step() {
    for (reltol, part) in [("1e-2", 0.1), ("1e-3", 0.024), ("1e-4", 0.0052)] {
        for tran in ["10n 100n", "20n 1u", "1u 2u"] {
            let deck = |source: &str| format!("wave\nv1 a 0 {source}\nr1 a 0 1k\n.options reltol={reltol}\n.tran {tran}\n.end\n");
            let since = |t: f64| (t - 20e-9).max(0.0);
            let sine = |t: f64| (TAU * 1e9 * since(t)).sin();
            let off = farthest(&run(&deck("sin(0 1 1g 20n)")), sine);
            assert!(off < 1.01 * part, "sine, {tran}, reltol {reltol}: {off} V off the line");
            let index = 5.0;
            let fm = |t: f64| (TAU * 1e9 * since(t) + index * (TAU * 1e8 * since(t)).sin()).sin();
            let off = farthest(&run(&deck("sffm(0 1 1g 5 100meg 20n)")), fm);
            assert!(off < 1.01 * part, "sffm, {tran}, reltol {reltol}: {off} V off the line");
        }
    }
}

/// A corner of another source lies less than an instant before the start of the wave. The two
/// are one corner to the engine, and the wave has begun where it ends. This one is gone after
/// two nanoseconds, so at the end of a step of three or four nothing would tell of it.
#[test]
fn a_wave_that_begins_within_the_instant_is_followed() {
    let instant = 4096.0 * f64::EPSILON * 20e-9;
    let since = |t: f64| (t - 20e-9).max(0.0);
    for before in [0.9, 0.5, 0.1, 0.0, -0.5] {
        let corner = 20e-9 - before * instant;
        let run = run(&format!("wave\nv1 a 0 sin(0 1 1g 20n 5g)\nr1 a 0 1k\nv2 b 0 pwl(0 0 {corner:?} 1 1u 1)\nr2 b 0 1k\n.tran 10n 200n\n.end\n"));
        let off = farthest(&run, |t| (-5e9 * since(t)).exp() * (TAU * 1e9 * since(t)).sin());
        assert!(off < 0.025, "{before} instants before: {off} V off the line");
    }
}

/// They would take ten thousand periods.
#[test]
fn a_wave_without_a_size_costs_nothing() {
    for source in ["sin(1 0 100meg)", "sin(0 1 100meg 0 1e9)", "sffm(1 0 100meg 5 1meg)", "am(1 0 0 1meg 100meg)", "exp(1 1 0 1n 2n 1n)"] {
        let run = run(&format!("quiet\nv1 a 0 {source}\nr1 a b 1k\nc1 b 0 1u\n.tran 10u 100u\n.end\n"));
        let work = run.stats.analyses[0].work;
        assert!(work.accepted < 250, "{source}: {work:?}");
    }
}

/// Nor does one that is smaller than what the options call nothing, as a volt or as an ampere.
#[test]
fn a_wave_below_the_tolerances_costs_nothing() {
    for (source, seen) in [("v1 a 0 sin(1 1n 100meg)", false), ("i1 0 a sin(1m 0.1p 100meg)", false), ("v1 a 0 sin(1 1u 100meg)", true)] {
        let run = run(&format!("quiet\n{source}\nr1 a 0 1k\nr2 a b 1k\nc1 b 0 1u\n.tran 0.1u 1u\n.end\n"));
        let work = run.stats.analyses[0].work;
        assert_eq!(work.accepted > 1000, seen, "{source}: {work:?}");
    }
}

/// 1 kilohm and 1 fF are done with their start within a picosecond, however long the steps may be.
/// A run begins with the rates that go with its charges, so nothing excuses the bend of its first
/// step, which is made short enough to show what happens. No warning is needed.
#[test]
fn no_first_step_passes_over_what_a_run_begins_with() {
    for tran in ["100u 1m", "1u 1m", "10n 1u", "0.01n 10n"] {
        let run = run(&format!("fast\nv1 s 0 0\nr1 s a 1k\nc1 a 0 1f ic=1\n.tran {tran} uic\n.end\n"));
        let p = &run.plots[0];
        let rows: Vec<_> = p.signal("time").unwrap().iter().copied().zip(p.signal("v(a)").unwrap().iter().copied()).collect();
        assert!(rows.iter().filter(|(t, _)| *t < 5e-12).count() >= 5, "{tran}: the decay has no rows");
        for (t, v) in rows {
            assert!((v - (-t / 1e-12_f64).exp()).abs() < 1e-3, "{tran}: {v} V at {t:e} s");
        }
        assert!(run.warnings.is_empty() && run.stats.analyses[0].work.blind_first_steps == 0, "{tran}: {:?}", run.warnings);
    }
}

/// The doubler of a charge pump at the first edge of its clock. The step after the first one is
/// refused until it is far shorter, but only for the current that the clock delivers: every
/// voltage has long been right. What the first step may have passed over would show in one.
#[test]
fn the_current_of_a_source_makes_no_first_step_too_long() {
    let run = run(
        "doubler\nvck ck 0 pulse(0 5 5u 10n 10n 4.99u 10u)\nvdd vdd 0 5\nc1 ck top 1n\nd1 vdd top di\nd2 top out di\n\
         c2 out 0 10n\n.model di d(is=1e-9 n=0.1)\n.options reltol=1e-4\n.tran 0.1u 6u\n.end\n",
    );
    let work = run.stats.analyses[0].work;
    assert!(work.rejected > 0, "nothing is refused, so nothing is tested: {work:?}");
    assert!(work.blind_first_steps == 0 && run.warnings.is_empty(), "{work:?}, {:?}", run.warnings);
}
