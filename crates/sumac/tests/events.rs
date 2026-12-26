/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A device that jumps does so at its own moment: at most an instant after it had to, and
//! each one by itself. docs/architecture.md has the rule.

use sumac::{Design, LoadOptions, Plot, Run};
use std::path::Path;

fn run(deck: &str) -> Run {
    let run = Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none(), "{:?}\n{deck}", run.error());
    run
}

fn points<'a>(p: &'a Plot, name: &str) -> impl Iterator<Item = (f64, f64)> + 'a {
    p.signal("time").unwrap().iter().copied().zip(p.signal(name).unwrap().iter().copied())
}

/// The last row before a signal first passes `level`.
fn before(p: &Plot, name: &str, level: f64) -> f64 {
    let all: Vec<_> = points(p, name).collect();
    let passes = all.windows(2).find(|w| (w[0].1 < level) != (w[1].1 < level));
    passes.unwrap_or_else(|| panic!("{name} never passes {level}"))[0].0
}

/// One instant, and room for the rounding of times.
fn instant(t: f64) -> f64 {
    1.005 * 4096.0 * f64::EPSILON * t
}

/// The ramp reaches the threshold of the switch at a time that is known exactly.
#[test]
fn a_change_of_state_is_taken_within_an_instant() {
    for level in [0.1, 0.37, 0.5, 0.73] {
        for step in ["1u", "30u"] {
            for reltol in ["1e-2", "1e-3", "1e-5"] {
                let run = run(&format!(
                    "ramp\nvr r 0 pwl(0 0 1m 1)\nvv v 0 1\nr1 v o 1k\ns1 o 0 r 0 sw\n\
                     .model sw sw(vt={level} vh=0 ron=1 roff=1e9)\n.options reltol={reltol}\n.tran {step} 1m\n.end\n"
                ));
                let (at, right) = (before(&run.plots[0], "v(o)", 0.5), 1e-3 * level);
                let late = at - right;
                assert!(
                    late >= -1e-3 * instant(right) && late <= instant(right),
                    "threshold {level} V, step {step}, reltol {reltol}: the switch closes {late:e} s after {right:e} s"
                );
            }
        }
    }
}

/// A switch closes as a ramp passes 1 V, at 1 ms, and another one opens a little later. In
/// between, 1 V charges 1 fF through 1 kilohm, in 1 ps.
#[test]
fn two_changes_close_to_each_other_are_two() {
    let level = 1.0 + 1e6 * 4096.0 * f64::EPSILON;
    for step in ["1u", "20u", "200u"] {
        let run = run(&format!(
            "two\nvr r 0 pwl(0 0 2m 2)\nvk k 0 {level:?}\nvs s 0 1\nvone one 0 1\n\
             s1 s a r one sw\ns2 a b k r sw\nr1 b c 1k\nc1 c 0 1f\n\
             .model sw sw(vt=0 vh=0 ron=1 roff=1e15)\n.tran {step} 2m uic\n.end\n"
        ));
        let c = run.plots[0].signal("v(c)").unwrap();
        assert!((c[c.len() - 1] - 1.0).abs() < 1e-3, "step {step}: the capacitor ends at {} V", c[c.len() - 1]);
    }
}

/// Two switches put 100 V across 1 uH for a time in which the engine would cross a jump, and
/// for less. The step in which the first one closes ends where the second one opens.
#[test]
fn a_change_during_a_jump_has_a_moment_of_its_own() {
    // The switches see the ramp itself, or what other sources make of it.
    for sees in ["vc c r 0", "ec c 0 r 0 1", "bc c 0 v = 2 - v(m)\nbm m 0 v = 2 - v(r)"] {
        for (at, step) in [(1e-3, "20u"), (1e-6, "20n")] {
            for instants in [10.0, 300.0, 10_000.0] {
                let level = 1.0 + instants * 4096.0 * f64::EPSILON;
                let window = (level - 1.0) * at;
                let run = run(&format!(
                    "window\nvr r 0 pwl(0 0 {:e} 2)\n{sees}\nvk k 0 {level:?}\nvs s 0 100\nvone one 0 1\n\
                     s1 s a c one sw\ns2 a b k c sw\ns3 b 0 c k short\nl1 b 0 1u\n\
                     .model sw sw(vt=0 vh=0 ron=1 roff=1e15)\n.model short sw(vt=0 vh=0 ron=1u roff=1e15)\n\
                     .tran {step} {:e}\n.end\n",
                    2.0 * at,
                    2.0 * at
                ));
                // The coil keeps its current through the third switch for 1 s.
                let right = 100.0 * window / 1e-6 * (-at).exp();
                let i = run.plots[0].signal("i(l1)").unwrap();
                let i = i[i.len() - 1];
                assert!((i / right - 1.0).abs() < 1e-3, "{sees}, {instants} instants at {at} s: the coil ends with {i} A, not {right} A");
            }
        }
    }
}

#[test]
fn two_changes_of_a_source_during_a_jump_are_two() {
    for instants in [10.0, 1000.0, 10_000.0] {
        let window = 1e-3 * instants * 4096.0 * f64::EPSILON;
        for (opens, shuts) in [("time > 1m ? 1 : 0", "time > {T} ? 0 : 1"), ("u(time - 1m)", "1 - u(time - {T})")] {
            let shuts = shuts.replace("{T}", &format!("{:?}", 1e-3 + window));
            let run = run(&format!("window\nb1 a 0 v = 100*({opens})*({shuts})\nr1 a b 1u\nl1 b 0 1u\n.tran 20u 2m\n.end\n"));
            let right = 100.0 * window / 1e-6 * (-1e-3_f64).exp();
            let i = run.plots[0].signal("i(l1)").unwrap();
            let i = i[i.len() - 1];
            assert!((i / right - 1.0).abs() < 1e-3, "{opens}, {instants} instants: the coil ends with {i} A, not {right} A");
        }
    }
}

/// A step ends an instant after a change, but none ends within the last instant before a corner. If
/// a corner follows after less than two, the change is taken there, and is not late: the corner of
/// another source just after a ramp has reached the threshold, or the end of the very edge that
/// reaches it. Edges of 1 fs are that short after 0.3 ms.
#[test]
fn a_change_right_before_a_corner_is_taken_at_the_corner() {
    let instant = 4096.0 * f64::EPSILON * 1e-3;
    for (rest, edge) in [(1.1, 2.4), (1.5, 3.4), (1.9, 3.9), (1.5, 20.0)] {
        let run = run(&format!(
            "corner\nvr r 0 pwl(0 0 2m 1)\nbr a 0 v = v(r) > 0.5 ? 1 : 0\nr1 a c 1k\nc1 c 0 1n\n\
             vx x 0 pwl(0 0 {:e} 0 2m 1)\nvk k 0 pulse(0 1 1.01m {e:e} {e:e} 5u 10u)\n\
             bk b 0 v = v(k) > {} ? 1 : 0\nr2 b d 1k\nc2 d 0 1n\n.tran 1u 1.04m\n.end\n",
            1e-3 + rest * instant,
            1.0 - rest / edge,
            e = edge * instant,
        ));
        let on = |t: f64| 1.0 - (-t.max(0.0) / 1e-6).exp();
        let clocked = |t: f64| (0..3).map(|k| on(t - 1.01e-3 - 1e-5 * k as f64) - on(t - 1.015e-3 - 1e-5 * k as f64)).sum::<f64>();
        for (what, right) in [("v(c)", &(|t| on(t - 1e-3)) as &dyn Fn(f64) -> f64), ("v(d)", &clocked)] {
            for (t, v) in points(&run.plots[0], what) {
                assert!((v - right(t)).abs() < 1e-3, "{rest} instants of {edge}: {what} is {v} V at {t:e} s, not {} V", right(t));
            }
        }
        assert_eq!(run.stats.analyses[0].work.events_not_located, 0, "{rest} instants of {edge}");
    }
}

/// A comparator that changes a hundred thousand times while its input rises to 1 V. Each
/// attempt to find the moment of a change finds that of another one. It is taken all the
/// same, a tolerance late at most, and the run says so. A single threshold is found.
#[test]
fn a_change_that_is_not_found_is_reported() {
    for (law, found) in [("sin(3e5*v(b)) > 0.5", false), ("v(b) > 0.5", true)] {
        let run = run(&format!("comb\nv1 a 0 pwl(0 0 1n 1)\nr1 a b 1k\nc1 b 0 1n\nb1 o 0 v = {law} ? 1 : 0\nr2 o 0 1k\n.tran 1u 10u\n.end\n"));
        let told = run.warnings.iter().filter(|w| w.contains("the moment at which b1 changes, t =") && w.contains("tolerances only")).count();
        let counted = run.stats.analyses[0].work.events_not_located;
        assert!((counted == 0, told) == (found, !found as usize), "{law}: {counted} counted, {:?}", run.warnings);
    }
}

/// Two sources change their states 2 and 3.15 instants after 1 ms, and a wave falls to its corner
/// after 3.5. The crossing should end an instant after the first change, but what is that close to
/// the corner is at the corner. So there is no shorter one, and looking for it has to end.
#[test]
fn changes_just_before_a_corner_are_crossed_with_it() {
    let after = |instants: f64| 1e-3 + instants * instant(1e-3);
    let run = run(&format!(
        "corner\nb1 a 0 v = time > {:?} ? 1 : 0\nr1 a b 50\nc1 b 0 1n\nb2 c 0 v = time > {:?} ? -8 : 0\nr2 c b 50\n\
         v3 d 0 pwl(0 0 1m 0 {:?} -9)\nr3 d 0 1k\n.tran 10u 2m\n.end\n",
        after(2.0),
        after(3.15),
        after(3.5)
    ));
    let end = points(&run.plots[0], "v(b)").last().unwrap().1;
    assert!((end + 3.5).abs() < 1e-5, "v(b) ends at {end} V");
    // The first one has come late by an instant and a half. Less than two are not late.
    assert_eq!(run.stats.analyses[0].work.events_not_located, 0);
}

/// One switch hands the current of a coil to the other winding, which is a jump, and a few
/// instants later another one opens. Two windings know their currents only to rounding, and
/// that may leave no way across the jump short enough to end before the other switch opens. Then
/// that one opens late, and the run says so.
#[test]
fn a_change_that_a_jump_passes_over_is_reported() {
    for coupling in [0.98, 0.999] {
        for reltol in [1e-4, 1e-5] {
            for later in [1e-8, 3e-8, 1e-7, 1e-6] {
                let level = 2.5 - later;
                let run = run(&format!(
                    "two\nv1 a 0 13\nvg g 0 pulse(0 5 4u 10n 10n 6u 24u)\nl1 a b 100u\nl2 0 c 5u\nk1 l1 l2 {coupling}\n\
                     s1 b 0 g 0 one\nd1 b clamp di\nvc clamp 0 30\nd2 c out di\nr1 out 0 10\nc1 out 0 100u\n\
                     s2 e 0 g 0 two\nr2 a e 1k\n.model one sw(vt=2.5 vh=0 ron=0.1 roff=1e8)\n\
                     .model two sw(vt={level:?} vh=0 ron=1 roff=1e8)\n.model di d(is=1e-12)\n\
                     .options reltol={reltol:e}\n.tran 0.5u 15u\n.end\n"
                ));
                let (gate, e) = (points(&run.plots[0], "v(g)"), points(&run.plots[0], "v(e)"));
                // How far the gate is past the level in rows in which the switch is still closed.
                let closed = gate.zip(e).filter(|((time, _), (_, e))| *time > 1e-5 && *e < 1.0);
                let late = closed.map(|((_, gate), _)| level - gate).fold(0.0, f64::max);
                let told = run.warnings.iter().any(|w| w.contains("the moment at which s2 changes, t =") && w.contains("tolerances only"));
                let counted = run.stats.analyses[0].work.events_not_located;
                assert!(late < 5.0 * reltol || told && counted == 1, "{coupling}, {reltol}, {later} V: {late} V late, {counted} counted, {:?}", run.warnings);
            }
        }
    }
}

/// A switch holds 1 nF at 1 V, until its control falls back through 1 V by 1 mV in 10 us.
/// That is a way back, because nothing that stores charge has moved since the switch has
/// closed, and it may be late by as much as the tolerance allows. Not of the control alone:
/// what the switch lets go, a current source takes to 0.5 V in 50 us, or in 5 us.
#[test]
fn what_a_late_change_lets_go_is_within_the_tolerance() {
    for (amps, after) in [(1e-5, 5e-5), (1e-4, 5e-6)] {
        for reltol in [1e-2, 1e-3, 1e-4] {
            let end = 1.1e-3 + after;
            let run = run(&format!(
                "late\nvr r 0 pwl(0 0 1m 1.01 2m 0.91)\nvone one 0 1\nvs s 0 1\ns1 s c r one sw\nc1 c 0 1n\n\
                 i1 c 0 pwl(0 0 1.0005m 0 1.0010m {amps:e})\n.model sw sw(vt=0 vh=0 ron=1 roff=1e15)\n.ic v(c)=1\n\
                 .options reltol={reltol:e}\n.tran {:e} {end:e} uic\n.end\n",
                0.01 * end
            ));
            let v = run.plots[0].signal("v(c)").unwrap();
            let (v, right) = (v[v.len() - 1], 0.5 - amps);
            assert!((v - right).abs() <= 2.0 * reltol, "{amps} A, reltol {reltol}: {v} V, not {right} V");
        }
    }
}

/// A switch without hysteresis holds 1 uF at 1 V against 1 mA. It closes and opens without end,
/// each time as late as the tolerance allows. Had it been in time it would have gone back at
/// once. So what it lets go is no error, although it pulls a thousand times harder than the
/// source, and calls for no more changes than that.
#[test]
fn a_switch_that_rides_on_its_threshold_costs_what_its_tolerance_asks() {
    let run = run("clamp\ni1 0 x 1m\nc1 x 0 1u\ns1 x 0 x 0 sw\n.model sw sw(vt=1 vh=0 ron=1 roff=1e9)\n.ic v(x)=0\n.tran 5u 2m uic\n.end\n");
    let off = points(&run.plots[0], "v(x)").filter(|p| p.0 > 1.001e-3).map(|p| (p.1 - 1.0).abs()).fold(0.0, f64::max);
    let steps = run.stats.analyses[0].work.accepted;
    assert!(off < 1e-3 && steps < 20_000, "off by up to {off} V, {steps} steps");
}

/// A buck converter that switches as its output passes 9.1 V and 9.2 V. At its switching
/// moments two devices with memory and a diode without charge depend on each other. A point
/// that is not solved to rounding there lets the comparator change its mind.
#[test]
fn a_hysteretic_converter_switches_twice_a_period() {
    let (period, first) = (1.1419208276905126e-06, 5.0771153524768255e-05 - 12.5 * 1.1419208276905126e-06);
    for (part, reltol) in [(6.0, "1e-3"), (20.0, "1e-2")] {
        let run = run(&format!(
            "buck\nvin in 0 12\ns1 in x q 0 swb\nd1 0 x df\nl1 x o 100u\nr1 o 0 4\n\
             bq q 0 v = v(o) < (v(q) > 2.5 ? 9.2 : 9.1) ? 5 : 0\n\
             .model swb sw(vt=2.5 vh=0 ron=10m roff=1e9)\n.model df d(is=1e-9 n=1)\n\
             .options reltol={reltol}\n.tran {:?} {:?} uic\n.end\n",
            period / part,
            first + 12.5 * period
        ));
        let q: Vec<_> = points(&run.plots[0], "v(q)").collect();
        let changes = q.windows(2).filter(|w| (w[0].1 > 2.5) != (w[1].1 > 2.5)).count();
        // Off for the first time, and then twice in each period.
        assert!((25..=26).contains(&changes), "a {part}th of a period, reltol {reltol}: {changes} changes in 12.5 periods");
    }
}
