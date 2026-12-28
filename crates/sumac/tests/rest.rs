/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Whether a state can stand: the engine counts the natural frequencies that grow there, and finds
//! each of them. The right answers come from exact arithmetic for the networks and from a dense
//! computation of all natural frequencies for the oscillators.

use sumac::{builders, Cancel, Control, Design, LoadOptions, Plot, Rules, TranSpec};
use sumac_engine::{Simulator, Stability, Verdict};
use std::path::Path;

fn design(deck: &str) -> Design {
    Design::parse(deck, Path::new("rest.cir"), &LoadOptions::default()).unwrap()
}

/// At the operating point.
fn ask(deck: &str) -> Stability {
    Simulator::new(design(deck).circuit().unwrap(), &builders()).unwrap().stability().unwrap()
}

/// How many of the modes that were counted have been found. A pair counts twice.
fn found(s: &Stability) -> usize {
    s.modes.iter().map(|m| if m.frequency > 0.0 { 2 } else { 1 }).sum()
}

const PIERCE: &str = "pierce, 10 MHz, quality 5000
vdd vdd 0 1.8
b1 out0 0 v=0.9*(1-tanh(20*(v(in)-0.9)/0.9))
ro out0 out 500
rf in out 1meg
cin in 0 20p
cout out 0 20p
lm out m1 10m
cm m1 m2 2.5330296e-14
rm m2 in 60
cp out in 4p
.op
";

const COLPITTS: &str = "colpitts, 10 MHz
vcc vcc 0 5
rb1 vcc b 22k
rb2 b 0 10k
cb b 0 10n
q1 c b e qn
lc vcc c 1u
rl vcc c 5k
c1 c e 300p
c2 e 0 1.5n
re e 0 1k
.model qn npn(is=1e-15 bf=150 vaf=100 cje=5p cjc=2p tf=0.3n)
.op
";

/// The loop has gain only within the narrow band of the crystal.
const BUTLER: &str = "butler, crystal in the feedback path, 10 MHz, quality 21000
vcc vcc 0 5
rb1 vcc b 47k
rb2 b 0 47k
q1 vcc b e qn
re e 0 1k
cb b bb 10n
c1 bb tap 82p
c2 tap 0 150p
lb bb 0 5u
lm e m1 10m
cm m1 m2 25.33f
rm m2 tap 30
c0 e tap 3p
.model qn npn(is=1e-15 bf=150 vaf=100 cje=5p cjc=2p tf=0.3n)
.op
";

const CROSS_COUPLED: &str = "cross-coupled pair with tanks, 1 GHz
vdd vdd 0 2
l1 vdd a 5n
l2 vdd b 5n
r1 vdd a 300
r2 vdd b 300
c1 a 0 5p
c2 b 0 5.05p
q1 a b e qn
q2 b a e qn
ie e 0 4m
.model qn npn(is=1e-16 bf=100 cje=50f cjc=20f tf=5p)
.op
";

#[test]
fn oscillators_are_found_with_frequency_and_rate() {
    // Deck, factorizations at most, and frequency, rate and first node of each mode.
    type Known = (&'static str, usize, &'static [(f64, f64, &'static str)]);
    let known: [Known; 4] = [
        (PIERCE, 66, &[(1.0025097e7, 1.3584180e4, "v(m1)")]),
        (COLPITTS, 46, &[(1.0296440e7, 7.5437769e6, "v(c)")]),
        (BUTLER, 132, &[(9.9926285e6, 4.8949966e3, "v(m1)")]),
        (CROSS_COUPLED, 60, &[(0.0, 9.0254694e9, "v(a)"), (0.0, 3.9757921e9, "v(a)")]),
    ];
    for (deck, most, modes) in known {
        let s = ask(deck);
        let title = deck.lines().next().unwrap();
        assert_eq!((s.verdict, s.count, found(&s)), (Verdict::Unstable, Some(2), 2), "{title}: {s:?}");
        assert!(s.factorizations <= most, "{title}: {} factorizations", s.factorizations);
        assert_eq!(s.modes.len(), modes.len(), "{title}");
        for (m, &(frequency, rate, node)) in s.modes.iter().zip(modes) {
            assert!((m.frequency - frequency).abs() <= 1e-4 * frequency, "{title}: {m:?}");
            assert!((m.rate - rate).abs() <= 1e-4 * rate, "{title}: {m:?}");
            assert_eq!(m.nodes[0], node, "{title}: {m:?}");
        }
    }
}

/// A ring of inverters at its balance: the loop has a gain of 1.5^31, and its modes lie on a circle.
#[test]
fn all_modes_of_a_ring_are_found() {
    let mut deck = String::from("ring of 31 stages\n");
    for k in 0..31 {
        let next = (k + 1) % 31;
        deck += &format!("g{k} n{next} 0 n{k} 0 1.5m\nr{k} n{next} 0 1k\nc{k} n{next} 0 1p\n");
    }
    let s = ask(&(deck + ".op\n"));
    // s RC = 1.5 exp(j pi (2 k + 1) / 31) - 1
    let turn = |k: usize| (1.5 * sumac_num::real::cos(std::f64::consts::PI * (2 * k + 1) as f64 / 31.0) - 1.0) * 1e9;
    let rates: Vec<f64> = (0..16).map(turn).filter(|r| *r > 0.0).collect();
    assert_eq!((s.verdict, s.count, s.modes.len()), (Verdict::Unstable, Some(2 * rates.len()), rates.len()), "{s:?}");
    for (m, rate) in s.modes.iter().zip(rates) {
        assert!((m.rate - rate).abs() < 1e-6 * rate, "{m:?}, not {rate:e}");
    }
}

/// What a run says, first the warnings, then the notes.
fn said(deck: &str) -> (Vec<String>, Vec<String>) {
    let run = design(deck).run().unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    (run.warnings, run.notes)
}

/// A designer reads one line for each analysis, and nothing if there is nothing to say.
#[test]
fn analyses_say_that_their_operating_point_does_not_last() {
    let small = "vin s 0 ac 1\nrs s 0 1k\n.ac dec 3 1 1k\n.noise v(out) vin dec 3 1 1k\n";
    let (warnings, notes) = said(&format!("{PIERCE}{small}"));
    let swings = "v(m1) would oscillate at 10.03 MHz and grow by e in 73.6 us";
    assert_eq!(notes, [format!("the operating point is not stable: {swings} (also v(out0), v(out)).")]);
    let lasts = |analysis: &str| format!("{analysis}: this analysis describes a state that does not last: {swings}.");
    assert_eq!(warnings, [lasts("ac"), lasts("noise")]);

    let balance = "A latch or an oscillator rests like this at its balance.";
    let latch = format!("v(a) would run away, growing by e in 111 ps (also v(b), v(e)). {balance} 1 more mode grows.");
    assert_eq!(said(CROSS_COUPLED), (vec![], vec![format!("the operating point is not stable: {latch}")]));

    let quiet = "divider\nv1 in 0 1 ac 1\nr1 in a 1k\nr2 a 0 1k\nc1 a 0 1p\n.op\n.ac dec 3 1 1k\n";
    assert_eq!(said(quiet), (vec![], vec![]));
    assert_eq!(said(&format!("{PIERCE}{small}.options stability=0\n")), (vec![], vec![]));
}

fn ladder(ends: (&str, &str), extra: &str) -> String {
    let mut deck = format!("ladder of 100 sections\nv1 in 0 0\nrs in n0 {}\n", ends.0);
    for k in 0..100 {
        deck += &format!("l{k} n{k} n{} 1u\nc{k} n{} 0 1p\n", k + 1, k + 1);
    }
    deck + &format!("rl n100 0 {}\n{extra}.op\n", ends.1)
}

/// A hundred sharp resonances take more work than a question may. Then nothing is claimed.
#[test]
fn a_question_that_takes_too_long_has_no_answer() {
    let s = ask(&ladder(("1", "1meg"), ""));
    assert_eq!((s.verdict, s.count, s.modes.len()), (Verdict::Undecided, None, 0), "{s:?}");
    assert!(s.factorizations <= 400);
}

/// But what has been found by then is not kept back. A hundred modes of this ladder grow, the
/// one at 47.96 MHz by e in 109 ns, as a dense computation finds.
#[test]
fn what_grows_is_named_without_a_count() {
    let s = ask(&ladder(("50", "5k"), "g1 n100 0 n50 0 2m\n"));
    assert_eq!((s.verdict, s.count), (Verdict::Unstable, None), "{s:?}");
    assert!(s.modes.iter().any(|m| (m.frequency / 47.96e6 - 1.0).abs() < 1e-3 && (m.rate * 109e-9 - 1.0).abs() < 0.01), "{s:?}");
    assert!(s.factorizations <= 420);
}

/// Nobody hears of it who has not asked for an answer at any price.
#[test]
fn an_open_question_is_said_only_on_request() {
    let deck = ladder(("1", "1meg"), "");
    assert_eq!(said(&deck), (vec![], vec![]));
    let open = "whether the operating point is stable was not decided.";
    assert_eq!(said(&format!("{deck}.options stability=2\n")), (vec![], vec![open.into()]));
    // Fifty times the work is enough for the ladder whose ends fit.
    assert_eq!(said(&format!("{}.options stability=2\n", ladder(("1k", "1k"), ""))), (vec![], vec![]));
}

/// A transient analysis asks as well, and warns if there is no answer: what it computes may miss
/// an oscillation.
#[test]
fn a_transient_analysis_says_what_its_start_does_not_last() {
    let kick = "A circuit that nothing disturbs stays at rest: give it a kick.";
    let run = |deck: &str| said(&deck.replace(".op\n", ".tran 5n 20u\n"));
    let swings = "v(m1) would oscillate at 10.03 MHz and grow by e in 73.6 us";
    let (warnings, notes) = run(PIERCE);
    assert_eq!(warnings.len(), 0);
    assert_eq!(notes.len(), 1);
    assert!(notes[0].starts_with(&format!("t = 0: the state is not stable: {swings}.")) && notes[0].ends_with(kick), "{}", notes[0]);
    // It grows by 2 % in 1.5 us, and so little is not worth a word.
    assert_eq!(said(&PIERCE.replace(".op\n", ".tran 5n 1.5u\n")), (vec![], vec![]));

    // A latch that begins somewhere else is on its way, and does not rest. That its tanks begin to
    // swing on the way is worth a word.
    let latch = CROSS_COUPLED.replace(".op\n", ".tran 0.1n 5n\n");
    assert_eq!(said(&latch).1.len(), 1);
    let moving = latch.replace(".1n 5n\n", ".1n 5n uic\n") + ".ic v(vdd)=2 v(a)=2.1 v(b)=2 v(e)=1.3\n";
    let (_, notes) = said(&moving);
    assert!(notes.len() == 1 && notes[0].contains("would oscillate at 993.1 MHz") && !notes[0].contains(kick), "{notes:?}");

    let (warnings, notes) = said(&ladder(("1", "1meg"), "").replace(".op\n", ".tran 1n 10u\n"));
    assert_eq!((warnings.len(), notes.len()), (1, 0));
    assert!(warnings[0].starts_with("tran: t = 0: whether an oscillation grows here was not decided"), "{warnings:?}");
}

/// Half of what a signal swings between two moments.
fn swing(p: &Plot, name: &str, from: f64, to: f64) -> f64 {
    let (t, y) = (p.signal("time").unwrap(), p.signal(name).unwrap());
    let within = t.iter().zip(y).filter(|p| *p.0 >= from && *p.0 <= to).map(|p| *p.1);
    let (low, high) = within.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| (l.min(v), h.max(v)));
    0.5 * (high - low)
}

/// A tank of 10 MHz with a little more gain than loss grows by e in 20 us. It is kicked to 1 nV and
/// stays far below every tolerance, so that no error tells the steps of 1 us and more, ten periods,
/// that there is something. The exact answer is an exponential function.
#[test]
fn an_oscillation_below_the_tolerances_grows_as_it_should() {
    let tank = "tank\nl1 a 0 2.5330296u\nc1 a 0 100p\nr1 a 0 1k\ng1 a 0 a 0 -1.01m\nik 0 a pulse(0 10p 0 1n 1n 10n 1)\n.tran 1u 100u\n";
    for method in ["trap", "gear", "trbdf2"] {
        let run = design(&format!("{tank}.options method={method}\n")).run().unwrap();
        assert!(run.error().is_none() && run.warnings.is_empty(), "{:?}", run.warnings);
        let p = &run.plots[0];
        // Later than that it would grow by little until the end, and the steps get longer.
        let grown = swing(p, "v(a)", 70e-6, 71e-6) / swing(p, "v(a)", 10e-6, 11e-6);
        let rate = sumac_num::real::ln(grown) / 60e-6;
        assert!(rate > 0.975 * 5e4 && rate < 1.005 * 5e4, "{method}: {rate:e} /s");
        assert_eq!(run.notes.len(), 1, "{:?}", run.notes);
        assert!(run.notes[0].contains("Steps are held to"), "{}", run.notes[0]);
        let work = run.stats.analyses[0].work;
        assert!(work.limited_steps > 9 * work.accepted / 10 && work.questions > 1, "{work:?}");
    }
}

/// The gain of this ring comes up slowly, with v(g). At 6.3 us it is enough, and by then the ring has
/// forgotten in every step longer than its period of 25 ns that it was ever disturbed. Its swing at
/// 16 us is 0.866 V, and in the end 1.42 V, as steps of 0.25 ns find with a reltol of 1e-6.
const RING: &str = "ring of 40 MHz\nvs s 0 pwl(0 0 1u 10)\nl1 a s 1u\nc1 a 0 15.8p\nr1 a s 20k\nvg g0 0 pwl(0 0 1u 1)\nrg g0 g 100k\n\
                cg g 0 200p\nb1 a s i=-2e-4*v(g)*v(a,s)+1e-4*v(a,s)^3\n.tran 200n 40u\n";

/// A question that is stopped is asked again before the next step, and has the same answer.
#[test]
fn a_run_that_is_stopped_at_its_questions_goes_on_the_same() {
    let ring = RING.replace("200n 40u", "200n 9u");
    let run = |stopped: bool| {
        let mut sim = Simulator::new(design(&ring).circuit().unwrap(), &builders()).unwrap();
        let cancel = Cancel::new();
        sim.set_cancel(cancel.clone());
        sim.start_transient(&TranSpec { step: 2e-7, stop: 9e-6, max_step: None, uic: false }).unwrap();
        let mut trace = Vec::new();
        while sim.time() < 9e-6 {
            if sim.propose(9e-6).is_err() {
                cancel.reset();
                sim.propose(9e-6).unwrap();
            }
            if stopped {
                cancel.request();
            }
            sim.commit(false);
            trace.push((sim.time(), sim.committed().to_vec()));
        }
        (trace, sim.notes().to_vec(), sim.stats().questions, sim.stats().limited_steps)
    };
    let whole = run(false);
    assert!(whole.2 > 3 && whole.3 > 1000 && whole.1.len() == 2, "{} questions, {} steps, {:?}", whole.2, whole.3, whole.1);
    assert!(whole == run(true));
}

/// See [`RING`]: nothing has disturbed it since the first microsecond.
#[test]
fn what_is_left_of_a_resonance_is_kept_until_it_grows() {
    let run = design(RING).run().unwrap();
    assert!(run.error().is_none() && run.warnings.is_empty(), "{:?}", run.warnings);
    let early = swing(&run.plots[0], "v(a)", 15e-6, 16e-6);
    assert!((early / 0.866 - 1.0).abs() < 0.02, "{early} V");
    assert!(run.notes.len() == 2, "{:?}", run.notes);
    assert!(run.notes[0].contains("a resonance at 40.04 MHz at v(a) is losing its damping. Steps are held to"), "{:?}", run.notes);
    assert!(run.notes[1].contains("us: an oscillation at 40.04 MHz begins to grow at v(a). Steps are held to"), "{:?}", run.notes);
    assert!(run.stats.analyses[0].work.short_questions > 100);
}

/// The wire of a supply and the capacitance behind it ring at 500 MHz with a quality of 25, and the
/// damping changes by a tenth while a load settles in 20 us. A straight line through two of the
/// rates gets to zero soon, but nothing would be left by then: no step is held for that.
#[test]
fn a_resonance_that_only_drifts_holds_no_step() {
    let deck = "wire\nv1 ext 0 1.8\nrb ext x 0.1\nlb x vdd 1n\ncd vdd 0 100p\nb1 vdd 0 i=v(ld)*v(vdd)/400*(1+0.1*v(vdd))\n\
                vl l0 0 pulse(1 0.5 1u 1u 1u 10 20)\nrl l0 ld 1k\ncl ld 0 20n\n.tran 1u 1m\n";
    let run = design(deck).run().unwrap();
    let work = run.stats.analyses[0].work;
    assert!(work.short_questions > 20 && work.limited_steps == 0 && work.accepted < 2000, "{work:?}");
    assert_eq!((run.warnings, run.notes), (vec![], vec![]));
}

/// Three stages in a loop that has too little phase margin at 1.8 MHz when its gain `v(g)` is there.
fn loop_with_gain(gain: &str) -> String {
    let mut deck = format!("loop\nvin in 0 pwl(0 0 1u 0.1)\n{gain}\nb1 n1 0 i=-1m*tanh((v(in)-v(n3))*10*v(g))\n");
    deck += "g2 n2 0 n1 0 -1m\ng3 n3 0 n2 0 -1m\n";
    for k in 1..4 {
        deck += &format!("r{k} n{k} 0 1k\nc{k} n{k} 0 159p\n");
    }
    deck + ".tran 10u 1m\n"
}

/// The gain comes up in 100 us. The run takes 130 steps if nobody asks after its start, and that is
/// too little work for a second question by its share. With steps of 5.7 ns at a reltol of 1e-6 it
/// swings by 0.102 V in the end.
#[test]
fn a_short_run_asks_again_as_well() {
    let run = design(&loop_with_gain("vg g0 0 pwl(0 0 1u 1)\nrg g0 g 100k\ncg g 0 1n")).run().unwrap();
    let swings = swing(&run.plots[0], "v(n3)", 0.8e-3, 0.9e-3);
    assert!((swings / 0.102 - 1.0).abs() < 0.02, "{swings} V");
    assert!(run.notes.len() == 1 && run.notes[0].contains("begins to grow at v(n1)"), "{:?}", run.notes);
}

/// In a mesh of 10,000 nodes a question takes as long as a hundred steps. A short run asks once.
#[test]
fn a_large_circuit_is_asked_less_often() {
    let n = 100;
    let mut deck = String::from("mesh\nv1 in 0 pulse(0 1 1n 1n)\nr0 in m0_0 10\n");
    for i in 0..n {
        for j in 0..n {
            deck += &format!("c{i}_{j} m{i}_{j} 0 1f\n");
            if i + 1 < n {
                deck += &format!("ra{i}_{j} m{i}_{j} m{}_{j} 100\n", i + 1);
            }
            if j + 1 < n {
                deck += &format!("rb{i}_{j} m{i}_{j} m{i}_{} 100\n", j + 1);
            }
        }
    }
    let run = design(&(deck + ".tran 1n 5n\n.save v(m0_0)\n")).run().unwrap();
    assert_eq!((run.stats.analyses[0].work.questions, run.warnings, run.notes), (1, vec![], vec![]));
}

/// The gain comes when it is too late to show anything. A flat line that would not last is not
/// handed over without a word.
#[test]
fn the_state_at_the_end_is_looked_at() {
    let run = design(&loop_with_gain("vg g 0 pwl(0 0 0.9m 0 1m 1)")).run().unwrap();
    assert_eq!(run.notes.len(), 1, "{:?}", run.notes);
    let (begin, end) = ("t = 1.00 ms: the run ends in a state that is not stable: v(n1) would oscillate at 1.8", " and a later end.");
    assert!(run.notes[0].starts_with(begin) && run.notes[0].ends_with(end), "{}", run.notes[0]);
    assert!(run.warnings.is_empty());
}

/// Where nothing can grow nothing is said to, though some modes lie on the axis itself or, as that
/// of an island which only capacitance links with the rest, at zero.
#[test]
fn what_cannot_grow_does_not() {
    let passive = [
        "tank without loss\nl1 a 0 1u\nc1 a 0 1n\n.op\n",
        "island\nv1 in 0 1\nc1 in a 1p\nc2 a b 1f\nr1 a b 1m\nc3 b 0 2p\n.op\n",
        "island with a large conductance\nv1 in 0 1\nc1 in a 1f\nr1 a b 1u\nc2 b 0 1f\n.op\n",
        "sections\nv1 in 0 1\nr1 in a 1k\nc1 a 0 1p\nr2 a b 1k\nc2 b 0 1p\nr3 b c 1k\nc3 c 0 1p\n.op\n",
        "transformer without loss\nv1 in 0 1\nr1 in a 50\nl1 a 0 1u\nl2 b 0 4u\nk1 l1 l2 0.999\nc1 b 0 1p\n.op\n",
    ];
    for deck in passive {
        let s = ask(deck);
        assert_ne!(s.verdict, Verdict::Unstable, "{deck}{s:?}");
        assert_eq!(s.modes, [], "{deck}");
    }
}

/// `nets.py` in tests/rest made these networks and found the numbers in exact arithmetic.
#[test]
fn random_networks_are_counted_as_in_exact_arithmetic() {
    let all = include_str!("rest/networks.txt");
    let (mut networks, mut growing) = (0, 0);
    for network in all.split("#### ").skip(1) {
        let (head, deck) = network.split_once('\n').unwrap();
        let (name, right) = head.split_once(' ').unwrap();
        let right: usize = right.parse().unwrap();
        let s = ask(&format!("{name}\n{deck}.op\n"));
        assert_eq!((s.count, found(&s)), (Some(right), right), "{name}: {s:?}");
        (networks, growing) = (networks + 1, growing + usize::from(right > 0));
    }
    assert_eq!((networks, growing), (173, 104));
}

/// `r2` has a second solution at 13.8 V, where it is negative, and a search from 0 V comes past it
/// there. The tank has gain on one side of 5 V only. The point that is taken lies at 2.17 V, and
/// nobody hears of the other one, nor of the taken one twice.
#[test]
fn the_question_is_about_the_point_that_is_taken() {
    let analyses = [".op", ".ac lin 1 1k 1k", ".noise v(t) v1 lin 1 1k 1k", ".tran 10p 1n"];
    let deck = |gain: &str, analysis: &str| {
        format!(
            "taken\nv1 a 0 10 ac 1\nr1 a b 1k\nr2 b 0 r={{1k*(1-v(b)/3)}} noise=0\nl1 t 0 1n\nc1 t 0 1p\nr3 t 0 1k\n\
             b1 t 0 i={{v(b) {gain} 5 ? -5m*v(t) : -0.5m*v(t)}}\n{analysis}\n"
        )
    };
    for analysis in analyses {
        let quiet = design(&deck(">", analysis)).run().unwrap();
        assert!(quiet.error().is_none(), "{analysis}: {:?}", quiet.error());
        let said = [&quiet.notes[..], &quiet.warnings].concat();
        assert!(!said.iter().any(|s| s.contains("would")), "{analysis}: {said:?}");
        let grows = design(&deck("<", analysis)).run().unwrap();
        let count = |list: &[String]| list.iter().filter(|s| s.contains("v(t) would oscillate at")).count();
        // What small signals say of such a state may be wrong, and that is a warning.
        let small = analysis.starts_with(".ac") || analysis.starts_with(".noise");
        assert_eq!((count(&grows.notes), count(&grows.warnings)), if small { (0, 1) } else { (1, 0) }, "{analysis}");
    }
}

/// Whoever runs a deck with its steps and its block hears the same as from a plain run.
#[test]
fn a_sweep_and_a_block_hand_on_what_does_not_last() {
    let tank = "tank\nv1 in 0 0 ac 1\nr0 in a 1meg\nl1 a 0 1n\nc1 a 0 1p\nr1 a 0 1k\ng1 a 0 a 0 {-gm}\n.param gm=5m\n";
    let simulate = |cards: &str| {
        let made = design(&format!("{tank}{cards}")).simulate(&Rules::default(), &mut Control::default()).unwrap();
        assert!(made.error().is_none(), "{cards}: {:?}", made.error());
        let warnings: Vec<String> = made.warnings.into_iter().filter(|w| w.contains("does not last")).collect();
        (made.notes, warnings, made.steps)
    };
    let grows = |s: &str| s.contains("v(a) would oscillate at");
    let (op, tran) = ("the operating point is not stable", "t = 0: the state is not stable");
    let (plain, ..) = simulate(".op\n.tran 10p 100p\n");
    assert!(plain.len() == 2 && plain.iter().all(|n| grows(n)), "{plain:?}");
    assert!(plain[0].starts_with(op) && plain[1].starts_with(tran), "{plain:?}");

    // Only two of the three steps have gain enough, and each says so itself.
    let (notes, warnings, steps) = simulate(".op\n.step param gm list 0.5m 5m 6m\n");
    assert_eq!((notes.len(), warnings.len()), (2, 0), "{notes:?}");
    let each: Vec<usize> = steps.iter().map(|s| s.run.as_ref().unwrap().notes.len()).collect();
    assert_eq!(each, [0, 1, 1]);

    // Twice in a block is once, and small signals warn there as well.
    let (notes, warnings, _) = simulate(".control\nop\nop\ntran 10p 100p\nac lin 1 1k 1k\nnoise v(a) v1 lin 1 1k 1k\n.endc\n");
    assert_eq!(notes, plain);
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    for (w, analysis) in warnings.iter().zip(["ac: ", "noise: "]) {
        assert!(w.starts_with(analysis) && grows(w), "{w}");
    }
}

/// A new operating point says nothing of the one before it, nor does one that is not found.
#[test]
fn notes_are_about_the_present_state() {
    let circuit = "loop\nv1 c 0 1\nl1 a 0 1n\nc1 a 0 1p\nr1 a 0 1k\nb1 a 0 i={-5m*v(c)*v(a)}\ni1 0 d 0\nr2 d 0 r={1k*(1+v(d)**2)}\n.op\n";
    let mut s = design(circuit).simulation().unwrap();
    s.control("v1", Some(1.0)).unwrap();
    s.control("i1", Some(0.0)).unwrap();
    s.op().unwrap();
    assert_eq!(s.notes().len(), 1);
    s.control("i1", Some(1e-3)).unwrap();
    assert!(s.op().is_err());
    assert_eq!(s.notes(), [""; 0]);
    s.control("i1", Some(0.0)).unwrap();
    s.op().unwrap();
    assert_eq!(s.notes().len(), 1);
    s.control("v1", Some(0.0)).unwrap();
    s.op().unwrap();
    assert_eq!(s.notes(), [""; 0]);
}

/// A step takes the derivatives of the devices where it is expected to end, and keeps them on the way
/// from there to its end. The question is about the end: a junction whose current grows by e in 26 mV
/// damps an oscillation the more, the more there is across it.
#[test]
fn the_question_does_not_use_kept_derivatives() {
    let (l, c) = (25e-9, 10e-9);
    let deck = format!(
        "tank and junction\nvs s 0 sin(0.45 0.1 500k)\nl1 a s {l}\nc1 a 0 {c}\ng1 a s a s -2m\nd1 a 0 d\n.model d d(is=1e-14)\n.options stability=0\n.op\n"
    );
    let mut sim = Simulator::new(design(&deck).circuit().unwrap(), &builders()).unwrap();
    sim.start_transient(&TranSpec { step: 2e-8, stop: 2e-6, max_step: None, uic: false }).unwrap();
    let thermal = 1.380649e-23 * 300.15 / 1.602176634e-19;
    let (mut asked, mut moved) = (0, 0.0f64);
    let a = sim.circuit().find_node("a").unwrap();
    while sim.time() < 2e-6 {
        sim.propose(2e-6).unwrap();
        sim.commit(false);
        let before = sim.committed().to_vec();
        let s = sim.stability().unwrap();
        assert_eq!(sim.committed(), before);
        let junction = 1e-14 / thermal * sumac_num::real::exp(before[a as usize] / thermal);
        let rate = (2e-3 - junction - 1e-12) / (2.0 * c);
        assert_eq!((s.verdict, s.modes.len()), (Verdict::Unstable, 1));
        moved = moved.max((s.modes[0].rate / rate - 1.0).abs());
        asked += 1;
    }
    let work = sim.stats();
    // Digits of the constants in the engine make 4e-6, and kept derivatives would make 2e-4.
    assert!(moved < 1e-5, "{moved:e}");
    assert!(asked > 50 && work.evaluations < 2 * asked && work.checks > asked / 2, "{asked} steps, {work:?}");
}

/// A mains transformer, a bridge and 47 uF whose ground is a megohm from the other one, and a flyback
/// at three distances between its grounds. Beside so much capacitance nobody can add up what the
/// megohm conducts at the end of the contour, and the question had no answer: a warning in fourteen
/// of forty power circuits. And the switch of the flyback changes the damping of its leakage from one
/// question to the next, which was said to be on its way to nothing.
#[test]
fn what_floats_gets_no_false_note() {
    let mains = "mains\nvac l n sin(0 325 50)\nrn n 0 1\nrp l a 40\nlp a n 25\nls s1 s2 78m\nk1 lp ls 0.998\nrs s1 s 0.6\nd1 s p dr\n\
                 d2 s2 p dr\nd3 m s dr\nd4 m s2 dr\n.model dr d(is=5e-9 n=1.8 rs=40m cjo=30p tt=4u)\ncb p m 47u\nrl p m 1k\nrg m 0 1meg\n\
                 .tran 100u 100m\n";
    let flyback = |r: &str| {
        format!(
            "flyback\nvin in 0 24\nvg g 0 pulse(0 10 0 20n 20n 0.736u 2u)\n.model sw sw(vt=5 vh=1 ron=0.05 roff=10meg)\ns1 d 0 g 0 sw\n\
             coss d 0 17.6p\nlp in d 43.44u ic=0\ndcl d cl fast\nccl cl in 10n ic=24\nrcl cl in 4.04k\n\
             .model fast d(is=1e-9 n=1.6 rs=0.2 cjo=40p)\n.model sch d(is=1e-6 n=1.05 rs=5m cjo=100p vj=0.5 m=0.4)\n\
             ls g0 a 10.8611u\nd0 a o sch\nc0 o e 1u ic=6.966\nre e g0 5m\ncx o g0 100n ic=6.966\nrl o g0 35.17\nrg g0 0 {r}\n\
             k1 lp ls 0.98\n.tran 50n 60u uic\n"
        )
    };
    for deck in [mains.into(), flyback("1"), flyback("1meg"), flyback("395.6meg")] {
        let run = design(&deck).run().unwrap();
        assert!(run.error().is_none() && run.stats.analyses[0].work.questions > 2, "{:?}", run.stats);
        assert_eq!((run.warnings, run.notes), (vec![], vec![]), "{deck}");
    }
}

/// What does grow is found all the same on such an island: a tank of 5.033 MHz with a negative
/// conductance beside 47 uF, 1 megohm from ground.
#[test]
fn an_oscillation_on_an_island_is_found() {
    let deck = "island\nvs in 0 1\nrs in p 10\ncb p m 47u\nrm m 0 1meg\nl1 x m 1u\nc1 x m 1n\ng1 x m x m -1m\nb1 x m i=1m*v(x,m)^3\n\
                ck x p 1p\n.tran 1u 40u\n";
    let run = design(deck).run().unwrap();
    assert!(run.error().is_none() && run.warnings.is_empty(), "{:?}", run.warnings);
    assert!(run.notes.iter().any(|n| n.contains("5.03") && n.contains("MHz")), "{:?}", run.notes);
}

/// Two tanks of 5.6 GHz across each other, whose bias comes up within 100 ps: the mode that will grow
/// is then too far from where it was to be found again. So all are asked for at once, and not a fifth
/// of the run later, when nothing is left for the oscillation to grow from: a VCO of SKY130
/// transistors was a flat line.
#[test]
fn a_mode_that_leaps_is_looked_for_at_once() {
    let deck = "pair\nvdd vdd 0 1.8\nl1 vdd a 2n\nr1 vdd a 400\nc1 a 0 400f\nl2 vdd b 2n\nr2 vdd b 401\nc2 b 0 400f\n\
                vg g 0 pwl(0 1m 0.1u 1m 0.18u 2.3m 0.1801u 12m)\nb1 a 0 i=v(g)/3*(1+tanh(3*v(b,a)))\n\
                b2 b 0 i=v(g)/3*(1+tanh(3*v(a,b)))\n.tran 10n 2u\n";
    let run = design(deck).run().unwrap();
    assert!(run.error().is_none() && run.warnings.is_empty(), "{:?}", run.warnings);
    assert!(run.notes.iter().any(|n| n.starts_with("t = 180 ns: an oscillation at 3.6")), "{:?}", run.notes);
    assert!(swing(&run.plots[0], "v(a)", 1.5e-6, 2e-6) > 1.9);
}

/// Two bipolar transistors across two tanks of 75 MHz, whose bias comes up over a few steps of 20
/// periods each. With steps of 50 ps at a reltol of 1e-6 it swings by 0.1752 V.
fn switched_on(bias: &str) -> String {
    format!(
        "pair\n.model q npn(is=1e-16 bf=100 tf=0.13n cje=5f cjc=3f)\nvcc s 0 2\nl1 s a 2.09u\nr1 s a 8.9k\nc1 a 0 2p\n\
         l2 s b 2.12u\nr2 s b 8.9k\nc2 b 0 2p\nq1 a b e q\nq2 b a e q\nib e 0 {bias}\n.tran 0.25u 38u\n"
    )
}

/// The questions that are due by the work of the run come when nothing is left to grow from, and the
/// oscillator is a flat line. So one is asked when a source comes to rest, also if another one never
/// does.
#[test]
fn it_is_asked_what_grows_when_a_source_comes_to_rest() {
    let once = "pulse(3.2u 32u 2.4u 2.4u 1n 1 2)";
    let sine = format!("{once}\nvk k 0 sin(0 1 200k)\nrk k 0 1k");
    let clock = format!("{once}\nvk k 0 pulse(0 1 0 12n 12n 0.8u 1.8u)\nrk k 0 1k");
    for bias in [once, &sine, &clock] {
        let run = design(&switched_on(bias)).run().unwrap();
        assert!(run.error().is_none() && run.warnings.is_empty(), "{:?}", run.warnings);
        assert!(run.notes.iter().any(|n| n.starts_with("t = 4.80 us: an oscillation at 73.36 MHz")), "{bias}: {:?}", run.notes);
        let swings = swing(&run.plots[0], "v(a)", 13e-6, 16e-6);
        assert!((swings / 0.1752 - 1.0).abs() < 0.01, "{bias}: {swings} V");
    }
}

/// Straight lines that end with a point which only repeats the value before it have come to rest where
/// that value begins, not at the last corner that they name.
#[test]
fn a_bias_that_is_held_by_one_more_point_has_come_to_rest() {
    for held in ["34.2u 32u", "20u 32u 34.2u 32u", "100u 32u"] {
        let run = design(&switched_on(&format!("pwl(0 3.2u 2.4u 3.2u 4.8u 32u {held})"))).run().unwrap();
        assert!(run.error().is_none() && run.warnings.is_empty(), "{:?}", run.warnings);
        assert!(run.notes.iter().any(|n| n.starts_with("t = 4.80 us: an oscillation at 73.36 MHz")), "{held}: {:?}", run.notes);
        let swings = swing(&run.plots[0], "v(a)", 13e-6, 16e-6);
        assert!((swings / 0.1752 - 1.0).abs() < 0.01, "{held}: {swings} V");
    }
}

/// Forty sources come to rest one after the other: that is a reason to ask four times, and once more
/// for the last. A clock brings nothing new with its last edge, nor does a source of random values, and a
/// sine that has begun never rests.
#[test]
fn sources_that_come_to_rest_do_not_ask_without_end() {
    let questions = |sources: &str| {
        let run = design(&format!("bits\n{sources}\n.tran 1u 100u\n")).run().unwrap();
        assert!(run.error().is_none() && run.warnings.is_empty() && run.notes.is_empty(), "{:?} {:?}", run.warnings, run.notes);
        run.stats.analyses[0].work.questions
    };
    let part = |k: usize, wave: &str| format!("v{k} n{k} 0 {wave}\nr{k} n{k} m{k} 1k\nc{k} m{k} 0 1n\n");
    let bits: String = (0..40).map(|k| part(k, &format!("pwl(0 0 {}u 0 {}.1u 1)", k + 1, k + 1))).collect();
    let clocks: String = (0..40).map(|k| part(k, &format!("pulse(0 1 {}n 10n 10n 2u 40u)", 10 * k))).collect();
    let sines: String = (0..40).map(|k| part(k, &format!("sin(0 1 100k {}u)", k + 1))).collect();
    let (bits, clocks, sines) = (questions(&bits), questions(&clocks), questions(&sines));
    // The last values of these begin one after the other, too.
    let random: String = (0..40).map(|k| part(k, &format!("trrandom(2 {}.{}u 0 1 0)", 30 + k / 4, 25 * (k % 4)))).collect();
    let random = questions(&random);
    assert!(bits <= clocks + 5 && bits > clocks, "{bits} and {clocks}");
    assert!(sines == clocks, "{sines} and {clocks}");
    assert!(random == clocks, "{random} and {clocks}");
}

/// A tank between `a` and `b` that is loaded with 10 kohm from `b` to `c`, and gets `g` from what drives it.
/// The rate of growth is `(g - 1e-4) / 2 C`.
fn tank(fast: bool, [a, b, c]: [&str; 3], g: f64) -> (String, f64, f64) {
    let (l, cap) = if fast { (1e-9, 2.533e-13) } else { (1e-6, 2.533e-10) };
    let deck = format!("lt {a} {b} {l:e}\nct {a} {b} {cap:e}\ngt {a} {b} {a} {b} {:e}\nrt {b} {c} 10k\n", -g);
    let rate = 0.5 * (g - 1e-4) / cap;
    (deck, (1.0 / (l * cap) - rate * rate).sqrt() / std::f64::consts::TAU, rate)
}

/// 1000 F are 1e19 S at the far end of the contour. Neither may they hide there what a transistor or a
/// megohm conducts, nor may the search for what has been counted settle for them.
#[test]
fn no_capacitor_is_too_large_for_what_grows_beside_it() {
    for big in [1e-6, 1e-4, 0.047, 1.0, 20.0, 300.0, 1000.0, 1e4] {
        for tie in ["1", "1k", "1meg", "1g"] {
            // A model of a battery, a supply that floats, two capacitors in series, three in a ring, and
            // one that hangs on another somewhere else.
            let beds = [
                format!("v1 oc 0 4\nr1 oc x 50m\nr2 x p 20m\nc1 x p {big:e}\nrm p 0 {tie}\nrz m 0 1\n"),
                format!("v1 p m 5\nc1 p m {big:e}\nrm m 0 {tie}\n"),
                format!("r1 p m 1k\nc1 p q {big:e}\nc2 q m {big:e}\nrq q 0 {tie}\nrm m 0 1meg\n"),
                format!("v1 p m 5\nc1 p q {big:e}\nc2 q m {big:e}\nc3 p m {big:e}\nrq q m 1meg\nrm m 0 {tie}\n"),
                format!("r1 p m 1k\nc1 p q {big:e}\nc2 q m {big:e}\nc3 p m {big:e}\nrm m 0 {tie}\ncy m 0 1p\n"),
                format!("v1 p 0 5\nrz m 0 1u\nr1 p y 1k\nc1 y 0 {big:e}\nc2 y z {big:e}\nr2 z 0 {tie}\n"),
            ];
            for bed in beds {
                for fast in [false, true] {
                    let (grows, f, rate) = tank(fast, ["p", "x1", "m"], 1e-3);
                    let deck = format!("big\n{bed}{grows}.op\n");
                    let s = ask(&deck);
                    assert_eq!((s.verdict, s.count, s.up_to), (Verdict::Unstable, Some(2), None), "{deck}{s:?}");
                    let m = &s.modes[0];
                    // What the bed has in series with the load, 70 mohm at most, changes little.
                    assert!((m.frequency / f - 1.0).abs() < 1e-4 && (m.rate / rate - 1.0).abs() < 2e-3, "{deck}{m:?}, not {f} and {rate}");
                    assert!(m.nodes[0] == "v(x1)", "{deck}{m:?}");
                    let deck = format!("big\n{bed}{}.op\n", tank(fast, ["p", "x1", "m"], -1e-3).0);
                    let s = ask(&deck);
                    assert_eq!((s.verdict, s.count, s.up_to), (Verdict::Stable, Some(0), None), "{deck}{s:?}");
                }
            }
        }
    }
}

/// The charge of a diode cannot be kept out of the sums. What they hide is said.
#[test]
fn what_a_capacitance_hides_is_not_called_stable() {
    let deck = |cj: &str| {
        let (tank, ..) = tank(true, ["p", "x", "m"], 1e-3);
        format!("hidden\nv1 p m 5\nd1 m p dj\n.model dj d(is=1e-15 cjo={cj})\nrm m 0 1meg\n{tank}")
    };
    let s = ask(&(deck("10m") + ".op\n"));
    assert_eq!(s.verdict, Verdict::Undecided, "{s:?}");
    assert!(s.up_to.is_some_and(|f| f < 10e9), "{s:?}");
    let run = design(&(deck("10m") + ".tran 1n 20n\n")).run().unwrap();
    assert!(run.warnings.len() == 1 && run.warnings[0].contains("faster than 1.59 GHz") && run.warnings[0].contains("hides"), "{:?}", run.warnings);
    let s = ask(&(deck("10p") + ".op\n"));
    assert_eq!((s.verdict, s.up_to), (Verdict::Unstable, None), "{s:?}");
}

/// From the attack: 27 MHz beside 1000 F of a battery, and 2.3 GHz on a supply with 10 uF that floats.
#[test]
fn oscillators_beside_large_capacitors_swing() {
    let colpitts = "colpitts on a battery\n.model qn npn(is=1e-15 bf=150 vaf=80 rb=30 rc=2 re=0.3 cje=1p cjc=0.5p tf=30p tr=5n)\nvoc oc 0 4\n\
                    rb1 oc x 50m\nrb2 x vcc 20m\ncb2 x vcc 1000\ncdec vcc 0 10u\nl1 vcc c 0.5u\nrq vcc c 3k\nq1 c b e qn\nc1 c e 100p\n\
                    c2 e 0 200p\nre e 0 1k\nr1 vcc b 47k\nr2 b 0 27k\ncb b 0 10n\nik c 0 pulse(0 1u 0.1u 5n 5n 10n 1)\n.tran 100n 3u\n";
    let pair = "pair that floats\nvs vp gf 5\nc1 vp gf 10u\nrg gf 0 1meg\nla vp oa 1n\nlb vp ob 1n\nra vp oa 400\nrb vp ob 400\nca oa ob 2p\n\
                q1 oa ob t qn\nq2 ob oa t qn\nrt t gf 1.8k\n.model qn npn(is=1e-16 bf=100 vaf=60 rb=20 re=1 rc=5 cje=0.2p cjc=0.1p tf=4p tr=1n)\n\
                ik oa ob pulse(0 1u 1n 100p 100p 1n 1)\n.tran 1n 40n\n";
    for (deck, node, from, to, least) in [(colpitts, "v(c)", 2e-6, 3e-6, 3.5), (pair, "v(oa)", 30e-9, 40e-9, 0.35)] {
        let run = design(deck).run().unwrap();
        assert!(run.error().is_none() && run.warnings.is_empty(), "{:?}", run.warnings);
        let swing = swing(&run.plots[0], node, from, to);
        assert!(swing > least, "{node} swings by {swing}");
    }
}
