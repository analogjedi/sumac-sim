/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What a run says about the length of its steps: `set_by` and `error_term` in the file of `--stats`.

use sumac::{Design, LoadOptions, Run};
use sumac_engine::{ErrorTerm, SetBy, Stats};
use std::path::Path;

fn run(deck: &str) -> Run {
    let run = Design::parse(deck, Path::new("yardstick.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none(), "{deck}: {:?}", run.error());
    run
}

/// Forty corners in ten periods, at each of which a step ends.
const PULSES: &str = "pulses\nv1 a 0 pulse(0 1 10u 1u 1u 20u 50u)\nr1 a b 1k\nc1 b 0 1n\n.tran 1u 500u\n";
/// 50 kHz, with steps of 40 us at most: nothing but the error keeps them short.
const TANK: &str = "tank\nl1 a 0 10m ic=1m\nc1 a 0 1n\nr1 a 0 1meg\n.tran 100u 2m uic\n";
/// Nothing stores a charge, so only the source itself tells how fast it moves.
const WAVE: &str = "wave\nv1 a 0 sin(0 1 100k)\nr1 a 0 1k\n.tran 100u 1m\n";
const TIME: &str = "time\nb1 a 0 v=sin(6.28e5*time)\nr1 a 0 1k\n.tran 100u 1m\n";
/// A tank with a little more gain than loss, far below every tolerance.
const GROWS: &str = "grows\nl1 a 0 2.5330296u\nc1 a 0 100p\nr1 a 0 1k\ng1 a 0 a 0 -1.01m\n\
                     ik 0 a pulse(0 10p 0 1n 1n 10n 1)\n.tran 1u 100u\n";
/// A capacitor that a switch empties again and again.
const SAW: &str = "saw\nv1 a 0 10\nr1 a b 10k\nc1 b 0 1n ic=0\ns1 b 0 b 0 sw off\n.model sw sw(vt=3 vh=2 ron=100 roff=10meg)\n\
                   .tran 5u 100u uic\n";
/// No capacitance holds the node that this switch throws.
const JUMPS: &str = "jumps\nv1 a 0 pwl(0 0 100u 10)\nr1 a b 1k\ns1 b 0 a 0 sw off\nr2 b c 1k\nc2 c 0 100p\n\
                     .model sw sw(vt=5 vh=1 ron=1 roff=10meg)\n.tran 1u 100u\n";

/// Every step that was kept is counted once, whatever the circuit and the formula.
#[test]
fn each_step_is_counted_once() {
    for deck in [PULSES, TANK, WAVE, TIME, GROWS, SAW, JUMPS] {
        for method in ["trap", "gear", "trbdf2"] {
            for reltol in ["1e-2", "1e-3", "1e-4"] {
                let run = run(&format!("{deck}.options method={method} reltol={reltol}\n"));
                let work = run.stats.analyses[0].work;
                let what = format!("{} {method} {reltol}: {work:?}", &deck[..5]);
                assert!(work.accepted > 40, "{what}");
                assert_eq!(work.set_by.iter().sum::<u64>(), work.accepted, "{what}");
                assert_eq!(work.error_term.iter().sum::<u64>(), work.accepted, "{what}");
                // Every other step is judged by another estimate than that of a drawing.
                assert!(work.error_term[ErrorTerm::NotDrawn as usize] >= work.accepted - work.drawn, "{what}");
            }
        }
    }
}

/// Circuits in which it is known what keeps the steps short.
#[test]
fn the_reason_is_the_right_one() {
    let work = |deck: &str| run(deck).stats.analyses[0].work;
    let by = |w: &Stats, s: SetBy| w.set_by[s as usize];
    let term = |w: &Stats, t: ErrorTerm| w.error_term[t as usize];

    let w = work(PULSES);
    // The end of the run is one more, and begins nothing.
    assert_eq!((by(&w, SetBy::End), by(&w, SetBy::Restart)), (41, 39), "{w:?}");
    let w = work("rest\nv1 a 0 1\nr1 a b 1k\nc1 b 0 1n\n.tran 1u 500u\n");
    assert!(by(&w, SetBy::Longest) >= w.accepted - 5, "{w:?}");
    let w = work(TANK);
    assert!(by(&w, SetBy::Error) > w.accepted * 95 / 100, "{w:?}");
    // At a loose tolerance no voltage may be further than 5 % from where it was expected.
    let w = work(&format!("{TANK}.options reltol=0.1\n"));
    assert!(term(&w, ErrorTerm::Miss) > w.accepted * 9 / 10, "{w:?}");
    let w = work(WAVE);
    assert!(by(&w, SetBy::Wave) > 100, "{w:?}");
    let w = work(TIME);
    assert!(by(&w, SetBy::LookAhead) > 0 && by(&w, SetBy::Refused) > 100, "{w:?}");
    let w = work(GROWS);
    assert!(by(&w, SetBy::Held) > w.accepted * 9 / 10 && by(&w, SetBy::Held) <= w.limited_steps, "{w:?}");
    let w = work(SAW);
    assert!(by(&w, SetBy::Event) > 5 && by(&w, SetBy::Device) > 5, "{w:?}");
    let w = work(JUMPS);
    assert!(by(&w, SetBy::Jump) > 0 && by(&w, SetBy::Settling) > 0, "{w:?}");
}

/// The file has the counts by name, and only where there are steps.
#[test]
fn the_file_names_the_counts() {
    let run = run(&format!("{PULSES}.op\n"));
    let json = run.stats.to_json();
    let tran = run.stats.analyses.iter().position(|a| a.analysis == "tran").unwrap();
    let work = run.stats.analyses[tran].work;
    let object = |names: &[&str], n: &[u64]| {
        let all: Vec<_> = names.iter().zip(n).map(|(name, n)| format!("\"{name}\":{n}")).collect();
        format!("{{{}}}", all.join(","))
    };
    for (key, counts) in [("set_by", object(&SetBy::NAMES, &work.set_by)), ("error_term", object(&ErrorTerm::NAMES, &work.error_term))] {
        assert_eq!(json.matches(&format!("\"{key}\":")).count(), 1, "{json}");
        assert!(json.contains(&format!("\"{key}\":{counts}")), "{json}");
    }
}
