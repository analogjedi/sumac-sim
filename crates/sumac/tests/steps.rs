/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Sweeps over steps. A step has to be the run that has its values, to the last bit, however many
//! steps run side by side.

use sumac::raw::{read, read_marked, Format, RawWriter};
use sumac::{number, show, Cancel, Control, Design, Error, ErrorKind, LoadOptions, Outcome, Progress, Rules, Run, Step};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn design(text: &str) -> Design {
    Design::parse(text, Path::new("deck.cir"), &LoadOptions::default()).unwrap()
}

fn simulate(design: &Design) -> Result<Outcome, Error> {
    design.simulate(&Rules::default(), &mut Control::default())
}

fn with_threads(text: &str, threads: usize) -> Design {
    let mut d = design(text);
    d.set_option("threads", threads as f64).unwrap();
    d
}

fn scratch(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("steps-{}-{name}", std::process::id()))
}

/// An amplifier with a value of every kind: parameters, a source, devices with a value and
/// without, inside a subcircuit and outside, models, and the temperature. All analyses.
const AMPLIFIER: &str = "an amplifier
.param rx=1k cx=1n bias=0.7
vcc cc 0 10
v1 in 0 dc {bias} ac 1 sin({bias} 10m 1meg)
rb in b {rx}
rc cc c rmod 4.7k
c1 c out {cx}
rl out 0 10k
q1 c b 0 bjt
x1 c out stage r=2k
.subckt stage a b r=1k
r1 a m {r*(1+0.1*(temper-27)/100)}
d1 m b dio 1
.ends
.model bjt npn(bf=100 is=1e-16 vaf=50 cje=1p tf=0.1n)
.model rmod r(tc1=1m)
.model dio d(is=1e-15 cjo=1p)
.op
.dc v1 0.5 0.9 0.05
.ac dec 5 1k 100meg
.tran 10n 1u
.noise v(out) v1 dec 3 1k 1meg
";

/// Everything a run gives, as bits: a NaN is equal to itself, and 0 is not -0.
fn bits(run: &Run) -> Vec<(String, Vec<String>, Vec<Vec<u64>>)> {
    let plots = run.plots.iter().map(|p| {
        let columns = p.columns.iter().map(|c| c.iter().map(|v| v.to_bits()).collect()).collect();
        (p.info.name.clone(), p.info.signals.iter().map(|s| s.name.clone()).collect(), columns)
    });
    plots.collect()
}

/// The run of a user who gives the values of a step.
fn own_run(text: &str, step: &Step) -> Run {
    let mut d = design(text);
    // As text, the way one gives them to the command.
    for pair in step.label().split(' ') {
        let (name, value) = pair.rsplit_once('=').unwrap();
        let value = number(value).unwrap();
        match name {
            "temp" => d.set_temp(value).unwrap(),
            "rx" | "cx" | "bias" => d.set_param(name, value).unwrap(),
            other => d.alter(other, value).unwrap(),
        }
    }
    d.run().unwrap()
}

/// Every step of the deck is its own run, and the number of threads changes nothing.
fn check(cards: &str) {
    let swept = format!("{AMPLIFIER}{cards}");
    let one = simulate(&with_threads(&swept, 1)).unwrap();
    assert!(one.steps.len() > 1 && one.error().is_none(), "{cards}: {:?}", one.error());
    for step in &one.steps {
        let run = step.run.as_ref().unwrap();
        for text in [&swept, AMPLIFIER] {
            let own = own_run(text, step);
            assert_eq!(bits(run), bits(&own), "{cards}: step {}", step.label());
            let work = |r: &Run| r.stats.analyses.iter().map(|a| a.work).collect::<Vec<_>>();
            assert_eq!(work(run), work(&own), "{cards}: step {}", step.label());
        }
    }
    for threads in [4, 16] {
        let more = simulate(&with_threads(&swept, threads)).unwrap();
        assert_eq!(more.warnings, one.warnings);
        assert_eq!(more.steps.len(), one.steps.len());
        for (a, b) in more.steps.iter().zip(&one.steps) {
            assert_eq!((a.index, &a.values, &a.names), (b.index, &b.values, &b.names));
            assert_eq!(bits(a.run.as_ref().unwrap()), bits(b.run.as_ref().unwrap()), "{cards}: {threads} threads, step {}", a.label());
        }
    }
}

#[test]
fn a_step_is_the_run_with_its_values() {
    for cards in [
        ".step param rx list 500 1k 2k",
        ".step temp list -40 27 125",
        ".temp -40 27 125",
        ".step v1 0.6 0.8 0.1",
        ".step rl list 5k 20k",
        ".step c1 list 100p 10n",
        ".step x1.r1 list 1k 5k",
        ".step x1.d1[area] list 0.5 2",
        ".step rc[tc1] list 0 2m",
        ".step npn bjt(bf) 50 150 50",
        ".step dec dio(is) 1f 1p 1",
        ".step rmod(tc1) list -1m 1m",
    ] {
        check(cards);
    }
}

/// Loops of random things with random values, up to three deep.
#[test]
fn random_nested_sweeps() {
    let things = ["param rx", "param cx", "param bias", "temp", "vcc", "rl", "c1", "x1.d1[area]", "bjt(bf)", "npn bjt(vaf)", "rmod(tc1)"];
    let around = [1e3, 1e-9, 0.7, 60.0, 9.0, 1e4, 1e-9, 1.0, 100.0, 50.0, 1e-3];
    let mut state = 0x9e3779b97f4a7c15u64;
    let mut random = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    for _ in 0..8 {
        let mut left: Vec<usize> = (0..things.len()).collect();
        let mut cards = String::new();
        for _ in 0..2 + random(2) {
            let which = left.remove(random(left.len()));
            let values: Vec<String> = (0..1 + random(3)).map(|_| show(around[which] * (0.8 + 0.4 * random(10_000) as f64 / 1e4))).collect();
            cards += &format!(".step {} list {}\n", things[which], values.join(" "));
        }
        if cards.lines().all(|c| c.split(" list ").nth(1).unwrap().split(' ').count() == 1) {
            cards += ".step rb list 1k 2k\n";
        }
        check(&cards);
    }
}

/// A value of a sweep is the number that one would type, to the last bit.
#[test]
fn a_step_is_the_deck_with_the_value_typed_in() {
    let swept = simulate(&design(&format!("{AMPLIFIER}.step param cx 0.1n 0.7n 0.1n\n.step temp 20 40 20"))).unwrap();
    assert_eq!(swept.steps.len(), 14);
    for (k, step) in swept.steps.iter().enumerate() {
        let c = format!("cx=0.{}n", 1 + k % 7);
        let typed = AMPLIFIER.replace("cx=1n", &c) + if k < 7 { ".temp 20\n" } else { ".temp 40\n" };
        assert_eq!(bits(step.run.as_ref().unwrap()), bits(&design(&typed).run().unwrap()), "{c}: {}", step.label());
    }
}

/// A step that stops on its way has the rows of its own run until there, and the file marks them.
#[test]
fn a_step_that_stops_halfway() {
    // From `tf` on there is no value of v(z) that agrees with itself.
    let text = "t\n.param tf=1\nb1 z 0 v={time > tf ? (v(z) > 0.5 ? 0 : 1) : 0}\nr1 z 0 1k\n.tran 1u 10u\n.step param tf list 1 3u 2\n";
    for threads in [1, 4, 16] {
        let outcome = simulate(&with_threads(text, threads)).unwrap();
        for (step, tf) in outcome.steps.iter().zip([1.0, 3e-6, 2.0]) {
            let mut own = design(text);
            own.set_param("tf", tf).unwrap();
            let own = own.run().unwrap();
            assert_eq!(bits(step.run.as_ref().unwrap()), bits(&own), "{threads} threads, tf={tf}");
            assert_eq!(step.error.as_ref().map(|e| e.to_string()), own.error().map(|e| e.to_string()));
            assert_eq!(step.error.is_some(), tf == 3e-6);
        }
        let file = scratch(&format!("halfway-{threads}.raw"));
        outcome.write_raw(&file, Format::Binary).unwrap();
        let plots = read_marked(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(plots.iter().map(|p| p.1).collect::<Vec<_>>(), [false, true, false]);
        assert!(plots[1].0.points() > 50, "{} rows", plots[1].0.points());
    }
}

/// `n = 0` has no circuit, `n = 3` one that cannot be solved, and the others are as good as ever.
const SOME_FAIL: &str = "t\nv1 a 0 1\nr1 a b {1k/n}\nr2 b 0 1k\n.if (n==3)\nv2 a 0 2\n.endif\n.op\n.dc v1 0 1 0.5\n.step param n 0 4 1\n";

#[test]
fn a_step_that_fails_does_not_stop_the_others() {
    for threads in [1, 4, 16] {
        let outcome = simulate(&with_threads(SOME_FAIL, threads)).unwrap();
        let b = |k: usize| outcome.steps[k].run.as_ref().unwrap().plots[0].signal("b").unwrap()[0];
        assert_eq!((b(1), b(2), b(4)), (0.5, 1.0 / 1.5, 0.8), "{threads} threads");
        let errors: Vec<Option<String>> = outcome.steps.iter().map(|s| s.error.as_ref().map(|e| e.to_string())).collect();
        assert_eq!(errors[0].as_deref(), Some("deck.cir:3: division by zero in '{1k/n}'"));
        assert!(errors[3].is_some() && [1, 2, 4].iter().all(|k| errors[*k].is_none()), "{errors:?}");
        assert!(outcome.steps[0].run.is_none() && outcome.steps[0].label() == "n=0");
        assert!(outcome.steps[3].run.as_ref().unwrap().plots.is_empty());
        assert_eq!(outcome.error(), outcome.steps[0].error.as_ref());

        // The file has the plots of the steps that gave any.
        let file = scratch(&format!("{threads}.raw"));
        outcome.write_raw(&file, Format::Binary).unwrap();
        let titles: Vec<String> = read(&file).unwrap().into_iter().map(|p| p.info.title).collect();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(titles, ["t [step 2 of 5: n=1]", "t [step 2 of 5: n=1]", "t [step 3 of 5: n=2]", "t [step 3 of 5: n=2]", "t [step 5 of 5: n=4]", "t [step 5 of 5: n=4]"]);
    }
    // Where no step can begin there is nothing to hand over.
    let none = SOME_FAIL.replace("n 0 4 1", "n list 0 0");
    assert_eq!(simulate(&design(&none)).unwrap_err().to_string(), "deck.cir:3: division by zero in '{1k/n}'");
    let refused = |card: &str, why: &str| {
        let e = simulate(&design(&format!("t\nr1 a 0 1\nd1 a 0 dio\n.model dio d\n.op\n{card}\n"))).unwrap_err();
        assert_eq!(e.to_string(), format!("deck.cir:{why}"));
    };
    refused(".step r9 1 2 1", "6: there is no element 'r9' (did you mean 'r1'?)");
    refused(".step dia(is) 1 2 1", "6: there is no model 'dia' (did you mean 'dio'?)");
    refused(".step npn dio(is) 1 2 1", "4: model 'dio' is of type 'd', not 'npn'");
}

/// All steps in one file, one after the other, whether it is written while they run or at the end.
#[test]
fn the_raw_file_of_a_sweep() {
    let text = format!("{AMPLIFIER}.step rl list 1k 2k 3k\n.temp 27 85\n");
    let (whole, streamed) = (scratch("whole.raw"), scratch("streamed.raw"));
    let outcome = simulate(&design(&text)).unwrap();
    outcome.write_raw(&whole, Format::Binary).unwrap();
    let mut seen = Vec::new();
    let mut writer = RawWriter::create(&streamed, Format::Binary).unwrap();
    let mut each = |step: Step| {
        seen.push(step.index);
        Ok(())
    };
    let rest = with_threads(&text, 4).simulate_into(&Rules::default(), &mut Control::default(), Some(&mut writer), &mut each).unwrap();
    writer.finish().unwrap();
    assert_eq!((seen, rest.steps.len()), ((0..6).collect(), 0));
    let plots = read(&whole).unwrap();
    assert_eq!(plots, read(&streamed).unwrap());
    let titles: Vec<&str> = plots.iter().map(|p| p.info.title.as_str()).collect();
    assert_eq!(titles.len(), 6 * 6);
    assert_eq!((titles[0], titles[35]), ("an amplifier [step 1 of 6: rl=1000 temp=27]", "an amplifier [step 6 of 6: rl=3000 temp=85]"));
    for (step, written) in outcome.steps.iter().zip(plots.chunks(6)) {
        let kept = &step.run.as_ref().unwrap().plots;
        assert!(kept.iter().zip(written).all(|(a, b)| a.columns == b.columns && a.info.name == b.info.name));
    }
    std::fs::remove_file(&whole).unwrap();
    std::fs::remove_file(&streamed).unwrap();
}

/// A run of a swept deck by the calls that do a single run would drop all steps but one.
#[test]
fn a_single_run_needs_one_value() {
    let text = "t\nv1 a 0 1\nr1 a b {rx}\nr2 b 0 1k\n.op\n.step param rx list 1k 3k\n";
    let mut d = design(text);
    let refused = "deck.cir:6: this card asks for one run for each value of 'rx': simulate() does them, run() does a single one";
    assert_eq!(d.run().unwrap_err().to_string(), refused);
    assert_eq!(d.circuit().unwrap_err().to_string(), refused);
    d.set_param("rx", 3e3).unwrap();
    assert_eq!(d.run().unwrap().plots[0].signal("b").unwrap(), [0.25]);
    // Then nothing is left to step, and that is told.
    let outcome = simulate(&d).unwrap();
    assert_eq!((outcome.steps.len(), outcome.steps[0].label().as_str()), (1, ""));
    assert_eq!(outcome.warnings, ["deck.cir:6: this card is left out: 'rx' has a value from outside"]);
    assert_eq!(d.steps().unwrap(), [vec![]]);
    let all = design(text).steps().unwrap();
    assert_eq!(all, [vec![("rx".to_string(), 1e3)], vec![("rx".to_string(), 3e3)]]);
}

/// What every step says is told once.
#[test]
fn warnings_are_told_once() {
    let text = "t\nv1 a 0 1\nr1 a 0 {rx}\n.op\n.option bogus=1\n.step param rx 1k 9k 1k\n.save v(nowhere) v(a)\n";
    let outcome = simulate(&design(text)).unwrap();
    assert_eq!(outcome.steps.len(), 9);
    assert_eq!(outcome.warnings.len(), 2, "{:?}", outcome.warnings);
    assert!(outcome.warnings[0].contains("bogus") && outcome.warnings[1].contains("nowhere"));
}

#[test]
fn a_sweep_can_be_watched_and_stopped() {
    let text = format!("{AMPLIFIER}.step rl 1k 40k 1k\n");
    for threads in [1, 4] {
        let d = with_threads(&text, threads);
        let mut seen: Vec<Progress> = Vec::new();
        let mut each = |p: &Progress| seen.push(*p);
        let mut control = Control::default().on_progress(Duration::ZERO, &mut each);
        d.simulate(&Rules::default(), &mut control).unwrap();
        assert_eq!(seen.iter().map(|p| (p.reached, p.end)).collect::<Vec<_>>(), (1..=40).map(|k| (k as f64, 40.0)).collect::<Vec<_>>());

        // Every step is reported, and those that had not begun as cancelled. They are so many that
        // the last one is far away even if this thread has to wait for its turn on a busy machine.
        let long = with_threads(&format!("{AMPLIFIER}.step rl 1k 4000k 1k\n"), threads);
        let cancel = Cancel::new();
        let mut steps = Vec::new();
        let mut each = |step: Step| {
            steps.push(step);
            cancel.request();
            Ok(())
        };
        long.simulate_each(&Rules::default(), &mut Control::new(cancel.clone()), &mut each).unwrap();
        assert_eq!(steps.iter().map(|s| s.index).collect::<Vec<_>>(), (0..4000).collect::<Vec<_>>());
        assert!(steps[0].error.is_none());
        let last = steps.last().unwrap();
        assert_eq!((last.error.as_ref().unwrap().kind, last.run.is_none(), last.label().as_str()), (ErrorKind::Cancelled, true, "rl=4000000"));

        // Cancelled before it begins, it is no result at all.
        let e = d.simulate(&Rules::default(), &mut Control::new(cancel.clone())).unwrap_err();
        assert_eq!(e.kind, ErrorKind::Cancelled);

        // Whoever takes the steps can end it, and the flag of the caller is not touched.
        let (cancel, mut taken) = (Cancel::new(), 0);
        let mut each = |_: Step| {
            taken += 1;
            Err(Error::new(ErrorKind::Io, "no room"))
        };
        let e = d.simulate_each(&Rules::default(), &mut Control::new(cancel.clone()), &mut each).unwrap_err();
        assert_eq!((e.to_string().as_str(), taken, cancel.is_requested()), ("no room", 1, false));
    }
}

/// A summary weighs nothing and still says how far each plot went.
#[test]
fn what_is_kept_of_a_step() {
    let outcome = simulate(&design(&format!("{AMPLIFIER}.step rl list 1k 2k\n"))).unwrap();
    for step in outcome.steps {
        let extents: Vec<_> = (0..6).map(|k| step.extent(k)).collect();
        let (names, values) = (step.names.clone(), step.values.clone());
        let kept = step.summary();
        assert!(kept.run.is_none() && kept.names == names && kept.values == values);
        assert_eq!((0..6).map(|k| kept.extent(k)).collect::<Vec<_>>(), extents);
        assert_eq!(extents[3].map(|e| (e.first, e.last)), Some((0.0, 1e-6)));
    }
}
