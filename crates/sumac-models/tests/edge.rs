/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Corners of parameter and bias space where ngspice 47 runs, so must we.

mod common;

use common::{assert_close, sums, system, unknown, Sums};
use sumac_device::testing::eval_with_memory;
use sumac_device::{EvalCx, Limiting, System};
use std::f64::consts::TAU;

/// Everything at the given node voltages; unnamed unknowns are zero.
fn at(sys: &System, voltages: &[(&str, f64)]) -> Sums {
    let mut x = vec![0.0; sys.len()];
    for &(name, v) in voltages {
        x[unknown(sys, name) as usize] = v;
    }
    sums(sys, &x, 1e-12)
}

fn finite(s: &Sums) -> bool {
    let mut all = s.f.iter().chain(&s.q).chain(s.g.iter().flatten()).chain(s.c.iter().flatten());
    all.all(|v| v.is_finite())
}

/// With `itf=0` the transit time grows with `xtf` whatever the current, also
/// where the current rounds to nothing.
#[test]
fn transit_time_of_a_barely_forward_biased_transistor() {
    let deck = "t\n.model q npn tf=1e-9 xtf=2 vtf=5\nq1 c b 0 0 q\n.control\n";
    let sys = system(deck, 27.0);
    for vbe in [-1e-20, 0.0, 1e-300, 1e-20, 3e-18, 1e-12] {
        let s = at(&sys, &[("c", 1.0), ("b", vbe)]);
        assert!(finite(&s), "vbe = {vbe:e}");
    }
}

/// A negative `xtf` shortens the transit time. The capacitance is ngspice's,
/// from the base current of an AC analysis at 1 MHz.
#[test]
fn negative_xtf_is_not_ignored() {
    let deck = "t\n.model q npn tf=1e-9 xtf=-0.5\nq1 c b 0 0 q\n.control\n";
    let sys = system(deck, 27.0);
    let s = at(&sys, &[("c", 2.0), ("b", 0.7)]);
    let b = unknown(&sys, "b") as usize;
    assert_close(s.c[b][b], 6.887290516149235e-06 / (TAU * 1e6), 1e-9, 0.0, "capacitance at the base");
}

/// The built-in potential of a junction without capacitance means nothing, even
/// where its temperature dependence has taken it below zero.
#[test]
fn junctions_without_capacitance_need_no_sensible_potential() {
    for (deck, nodes) in [
        ("t\n.model q npn vjs=0.4 vje=0.4 vjc=0.4\nq1 c b 0 0 q\n.control\n", [("c", 2.0), ("b", 0.5)]),
        ("t\n.model d d vj=0.4 php=0.4\nd1 c 0 d pj=1\nd2 b 0 d\n.control\n", [("c", 0.3), ("b", -1.0)]),
    ] {
        let sys = system(deck, 150.0);
        let s = at(&sys, &nodes);
        assert!(finite(&s));
        assert!(s.q.iter().all(|&q| q == 0.0), "there is no capacitance, so no charge");
    }
}

/// The heat takes the potential of the substrate junction of GF180's npn transistors below
/// zero, and a Schottky diode's as well. The currents have nothing to do with it, and the
/// capacitance goes on as at the lowest potential that BSIM allows, 0.01 V.
#[test]
fn a_built_in_potential_is_held_above_zero() {
    let deck = "t\n.model q npn cjs=1e-13 vjs=0.35175 mjs=0.14716 tref=25\nq1 c b 0 0 q\nq2 e b 0 0 q\n.control\n";
    let bare = deck.replace("cjs=1e-13 ", "");
    let held = |sys: &System| sys.warnings.clone();
    let substrate = |t: f64| {
        let (sys, without) = (system(deck, t), system(&bare, t));
        let bias = [("c", 3.0), ("e", 3.0), ("b", 0.4)];
        let (s, w) = (at(&sys, &bias), at(&without, &bias));
        assert_eq!(s.f, w.f, "the currents at {t}");
        let c = unknown(&sys, "c") as usize;
        (s.c[c][c], held(&sys))
    };
    // The potential passes 0.01 V at 133.13 Celsius. Nothing jumps there, or later.
    let mut last = substrate(133.0).0;
    for t in [133.1, 133.2, 133.3, 134.0, 136.0, 137.0, 140.0, 150.0, 160.0, 175.0] {
        let (c, warnings) = substrate(t);
        assert!((c / last - 1.0).abs() < 0.02, "from {last:e} to {c:e} at {t}");
        assert_eq!(warnings.len(), (t > 133.15) as usize, "{t}: {warnings:?}");
        last = c;
    }
    assert_eq!(
        substrate(150.0).1,
        ["model 'q': the built-in potential vjs = 0.35175 V becomes -0.0445 V at 150.00 Celsius: the junction's \
          capacitance is computed with 0.01 V instead"]
    );
    let diode = |vj: &str, t: f64| {
        let sys = system(&format!("t\n.model d d cjo=1e-12 {vj}\nd1 a 0 d\nd2 a 0 d\n.control\n"), t);
        let a = unknown(&sys, "a") as usize;
        (at(&sys, &[("a", -5.0)]).c[a][a], held(&sys))
    };
    let (c, warnings) = diode("vj=0.3 tlevc=1 tpb=2e-3", 175.0);
    assert_close(c, 2e-12 * 501f64.powf(-0.5), 1e-12, 0.0, "two diodes at 5 V, grading 0.5");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(diode("vj=0.3", 100.0).1, [""; 0]);
}

/// The first voltages of a time step are a prediction. They must not throw a
/// switch, and whatever a solution then does to it has to be verified by
/// another iteration. Inside the band a thrown switch stays thrown, or a switch
/// that controls itself would flip for ever.
#[test]
fn a_switch_changes_on_solutions_not_on_predictions() {
    let deck = "t\n.model s sw vt=0.5 vh=0.2 ron=1 roff=1e6\ns1 a 0 c 0 s\n.control\n";
    let sys = system(deck, 27.0);
    let batch = sys.batches[0].as_ref();
    let memory_of = |control: f64| {
        let mut x = vec![0.0; sys.len()];
        x[unknown(&sys, "c") as usize] = control;
        x
    };
    let mut limit = vec![0.0; batch.topology().limit_layout().len(1)];
    let mut eval = |control: f64, memory: &[f64], limiting| {
        let x = memory_of(control);
        let cx = EvalCx { x: &x, from: &[], time: 0.0, charges: true, derivatives: true, limiting, gmin: 1e-12 };
        let r = eval_with_memory(batch, &cx, &limit, memory, usize::MAX);
        limit.clone_from(&r.limit);
        (r.j[0] > 0.5, r.flags.limited, r.memory)
    };
    // Closed by a control above the band.
    let (closed, _, memory) = eval(1.0, &[0.0], Limiting::Start);
    assert!(closed);
    // A prediction below the band leaves it closed, and asks for a solution.
    let (closed, again, _) = eval(0.25, &memory, Limiting::Adopt);
    assert!(closed && again);
    // The solution is inside the band: nothing changes.
    let (closed, again, _) = eval(0.35, &memory, Limiting::On);
    assert!(closed && !again);
    // A solution below the band opens it, which needs another iteration.
    let (closed, again, _) = eval(0.29, &memory, Limiting::On);
    assert!(!closed && again);
    // Opening lifts the control back into the band: it stays open, and the step
    // converges.
    let (closed, again, kept) = eval(0.33, &memory, Limiting::On);
    assert!(!closed && !again);
    // An open switch is not closed by a prediction either.
    assert!(!eval(0.9, &kept, Limiting::Adopt).0);
    // A rejected step leaves no trace: the next one starts closed again.
    assert!(eval(0.33, &memory, Limiting::Adopt).0);
    assert!(!eval(0.33, &kept, Limiting::Adopt).0);
}

/// The SkyWater cards carry parameters of other simulators that ngspice drops.
#[test]
fn parameters_that_ngspice_drops_from_skywater_cards_are_accepted() {
    let deck = "t\n.model q npn bf=10 dcap=2 gap1=0.000473 gap2=1110\n.model d d is=1e-14 scalm=1e-6\n\
                q1 c b 0 0 q\nd1 b 0 d\n.control\n";
    let sys = system(deck, 27.0);
    assert!(!sys.batches.is_empty());
}

/// Voltages a solver may try on its way, without limiting to protect the
/// exponentials, with every optional part of the models switched on.
#[test]
fn hundred_volts_without_limiting_give_numbers() {
    let deck = "t
.model q1 npn is=1e-16 ibe=1e-16 ibc=1e-16 iss=1e-15 bf=500 ise=1e-12 isc=1e-12 vaf=10 var=5 ikf=1e-5 ikr=1e-5 nkf=0.9 \
    rb=1000 irb=1e-6 rbm=10 rc=10 re=1 cje=1e-12 cjc=1e-12 cjs=1e-12 xcjc=0.5 tf=1e-9 xtf=100 vtf=0.5 itf=1e-6 ptf=30 tr=1e-8
.model q2 pnp is=1e-12 nf=0.9 nr=0.9 ns=0.9 ikf=1 tf=1e-9 xtf=10 subs=1
.model d1 d level=3 is=1e-10 n=0.9 jsw=1e-10 ns=0.9 ikf=1e-5 ikr=1e-12 ikp=1e-6 isr=1e-9 jtun=1e-9 jtunsw=1e-9 ntun=10 \
    bv=2 nbv=0.9 cjo=1e-12 cjp=1e-12 tt=1e-8
.model d2 d is=1e-10 n=0.9 rs=1e-3 bv=60 tt=1e-8
q1 a b c s q1
q2 a b c s q2
d1 a b d1 area=100 pj=100 m=7
d2 c s d2
.control
";
    for temp in [-55.0, 27.0, 150.0] {
        let sys = system(deck, temp);
        let mut x = vec![0.0; sys.len()];
        let nodes = ["a", "b", "c", "s"].map(|n| unknown(&sys, n) as usize);
        let values = [-100.0, -5.0, 0.0, 0.8, 5.0, 100.0];
        for case in 0..values.len().pow(4) {
            for (k, &node) in nodes.iter().enumerate() {
                x[node] = values[case / values.len().pow(k as u32) % values.len()];
            }
            // Internal nodes sit at their terminals or far away from them.
            for far in [0.0, -100.0, 100.0] {
                x[sys.n_nodes()..].fill(far);
                let cx = EvalCx { x: &x, from: &[], time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin: 1e-12 };
                for batch in &sys.batches {
                    let t = batch.topology();
                    let memory = vec![0.0; t.memory_layout().len(t.n_blocks())];
                    let limit = vec![0.0; t.limit_layout().len(t.n_blocks())];
                    let r = eval_with_memory(batch.as_ref(), &cx, &limit, &memory, usize::MAX);
                    for (what, numbers) in [("f", &r.f), ("j", &r.j), ("q", &r.q), ("jc", &r.jc)] {
                        let bad = numbers.iter().position(|v| !v.is_finite());
                        assert!(bad.is_none(), "{what}[{bad:?}] at {temp} C, {x:?}, devices {:?}", t.devices);
                    }
                }
            }
        }
    }
}

/// No junction at all, as generated netlists have it: nothing flows, and there
/// is no breakdown voltage to work out. ngspice runs these.
#[test]
fn a_diode_without_area_or_multiplicity_carries_nothing() {
    for instance in ["area=0", "m=0"] {
        let deck = format!("t\n.model d d is=1e-14 bv=5\nd1 a 0 d {instance}\n.control\n");
        let sys = system(&deck, 27.0);
        let mut x = vec![0.0; sys.len()];
        for v in [-100.0, -5.0, 0.7] {
            x[unknown(&sys, "a") as usize] = v;
            let Sums { f, .. } = sums(&sys, &x, 1e-12);
            assert!(f.iter().all(|i| i.abs() <= 1.001e-12 * v.abs()), "{instance} at {v}: {f:?}");
        }
    }
}

/// When a switch has to be thrown while the voltages move is for the switch to say.
#[test]
fn a_switch_says_when_it_is_thrown() {
    let sys = system("t\n.model s sw vt=0.5 vh=0.2 ron=1 roff=1e6\ns1 a 0 c 0 s\n.control\n", 27.0);
    let (batch, c) = (sys.batches[0].as_ref(), unknown(&sys, "c"));
    let x = vec![0.0; sys.len()];
    let cx = EvalCx { x: &x, from: &[], time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin: 1e-12 };
    let limit = vec![0.0; batch.topology().limit_layout().len(1)];
    let none = vec![0.0; batch.topology().memory_layout().len(1)];
    let open = eval_with_memory(batch, &cx, &limit, &none, usize::MAX).memory;
    // The control goes from 0 V to 1 V in 1 s, and is at 0.7 V in between.
    let ramp = |u: u32, t: f64| if u == c { t } else { 0.0 };
    let thrown = batch.first_jump(&ramp, 0.0, 1.0, &open, None).unwrap();
    assert!((thrown - 0.7).abs() < 1e-9, "at {thrown} V");
    assert_eq!(batch.first_jump(&ramp, 0.0, 0.69, &open, None), None);
}
