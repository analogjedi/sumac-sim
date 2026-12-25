/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Where the equations have no continuous solution, the circuit goes where a
//! vanishing capacitance at every node would take it, in no time: charges and fluxes
//! are the same before and after. docs/architecture.md has the rule.
mod tools;

use sumac::{Design, LoadOptions, Plot, Run};
use std::path::{Path, PathBuf};

fn deck(name: &str) -> String {
    let path = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/corpus/repro")).join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn try_run(deck: &str) -> Run {
    Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap()
}

fn run(deck: &str) -> Run {
    let run = try_run(deck);
    assert!(run.error().is_none(), "{:?}", run.error());
    run
}

fn points<'a>(p: &'a Plot, name: &str) -> impl Iterator<Item = (f64, f64)> + 'a {
    p.signal("time").unwrap().iter().copied().zip(p.signal(name).unwrap().iter().copied())
}

/// Mean time between rises of a signal through `level`, without the first.
fn period(p: &Plot, name: &str, level: f64) -> f64 {
    let all: Vec<_> = points(p, name).collect();
    let rises = all.windows(2).filter(|w| w[0].1 < level && w[1].1 >= level);
    let at: Vec<f64> = rises.map(|w| w[0].0 + (w[1].0 - w[0].0) * (level - w[0].1) / (w[1].1 - w[0].1)).collect();
    assert!(at.len() > 4, "{name} rises {} times", at.len());
    (at[at.len() - 1] - at[1]) / (at.len() - 2) as f64
}

#[test]
fn comparators_with_hysteresis_flip() {
    // Each deck ends after ten periods and a half.
    for (name, end) in [
        ("hyst_uic.cir", 0.0023066481691932806),
        ("hyst_table.cir", 0.0023048464031649022),
        ("hyst_algebraic.cir", 0.0022964405929152116),
    ] {
        let run = run(&deck(name));
        let (right, got) = (end / 10.5, period(&run.plots[0], "v(n)", 2.5));
        assert!((got / right - 1.0).abs() < 2e-3, "{name}: period {got:e} s, not {right:e} s");
        let most = points(&run.plots[0], "v(n)").fold(0.0, |m: f64, p| m.max(p.1));
        assert!(most < 3.76, "{name}: v(n) passes the threshold and reaches {most} V");
    }
}

#[test]
fn a_half_bridge_without_capacitance_hands_over_its_current() {
    let run = run(&deck("halfbridge.cir"));
    let p = &run.plots[0];
    for (t, v) in points(p, "v(x)") {
        assert!((-0.1..48.1).contains(&v), "v(x) is {v} V at {t:e} s");
    }
    // 4 us of 10 at 48 V, less what 10 mohm and the dead times take, across 4 ohm.
    let last: Vec<_> = points(p, "i(vm)").filter(|p| p.0 >= 280.1e-6).collect();
    let charge: f64 = last.windows(2).map(|w| 0.5 * (w[0].1 + w[1].1) * (w[1].0 - w[0].0)).sum();
    let mean = charge / (last[last.len() - 1].0 - last[0].0);
    assert!((mean - 4.795).abs() < 0.02, "the coil carries {mean} A");
}

#[test]
fn transistors_follow_an_ideal_comparator() {
    let Some(library) = tools::sky130("transistors_follow_an_ideal_comparator") else { return };
    let run = run(&deck("sky_oscillator.cir").replace("sky130.lib.spice", library.to_str().unwrap()));
    // See tests/families, sky: where this value comes from.
    let (right, got) = (222.73e-9, period(&run.plots[0], "v(n)", 0.9));
    assert!((got / right - 1.0).abs() < 0.002, "period {got:e} s, not {right:e} s");
}

/// 1 mA (v-1)(v-2)(v-3) out of a node: at rest at 1 V and at 3 V. From 1.45 V the
/// current takes any capacitance down to 1 V. Newton's method goes to 3 V, as the slope
/// there is nearly level.
const TWO_STATES: &str = "bn p 0 i = 1m*(v(p)-1)*(v(p)-2)*(v(p)-3)\nrp p 0 1g\n";

#[test]
fn of_two_states_the_one_that_a_capacitance_leads_to() {
    // Given at the start.
    let from = |v: f64| {
        let run = run(&format!("two\n{TWO_STATES}.ic v(p)={v}\n.tran 1u 10u uic\n.end\n"));
        let v = run.plots[0].signal("v(p)").unwrap().to_vec();
        assert!(v.iter().all(|x| (x - v[0]).abs() < 1e-3), "{v:?}");
        v[0]
    };
    for (start, rest) in [(1.45, 1.0), (1.99, 1.0), (2.01, 3.0), (2.55, 3.0), (0.0, 1.0), (9.0, 3.0)] {
        let got = from(start);
        assert!((got - rest).abs() < 1e-3, "from {start} V to {got} V, not {rest} V");
    }
    // Let go by a switch, with the devices in any order.
    let parts = [
        "vh h 0 1.45",
        "s1 h p g 0 sw",
        "vg g 0 pwl(0 5 4u 5 6u 0)",
        "bn p 0 i = 1m*(v(p)-1)*(v(p)-2)*(v(p)-3)",
        "rp p 0 1g",
    ];
    for first in 0..parts.len() {
        for threads in [1, 4] {
            let list: Vec<&str> = parts.iter().cycle().skip(first).take(parts.len()).copied().collect();
            let run = run(&format!(
                "two\n{}\n.model sw sw(vt=2.5 vh=0.5 ron=1 roff=1e12)\n.options threads={threads}\n.tran 0.1u 10u\n.end\n",
                list.join("\n")
            ));
            let v = run.plots[0].signal("v(p)").unwrap();
            assert!((v[0] - 1.45).abs() < 2e-3, "held at {} V", v[0]);
            assert!((v[v.len() - 1] - 1.0).abs() < 1e-3, "ends at {} V", v[v.len() - 1]);
        }
    }
}

/// Between 1 kilohm from a source and a device whose current falls twice as its voltage
/// rises, a node has three states to rest in while the source is between 2.2 and 2.8 V. A
/// jump ends at the first state on its way: from the lowest to the middle one as the source
/// rises, and from the highest to the middle one as it falls. Never past it.
#[test]
fn a_jump_ends_at_the_first_state_on_its_way() {
    // The wider the falls, the earlier a state ends: (width, times in the middle state).
    for (width, times) in [("50m", [0.68e-3, 1.43e-3]), ("0.5m", [0.725e-3, 1.475e-3])] {
        for step in ["2u", "40u"] {
            for reltol in ["1e-2", "1e-3", "1e-4"] {
                let run = run(&format!(
                    "three\nvs s 0 pwl(0 0 1m 4 2m 0)\nr1 s x 1k\n\
                     b1 x 0 i = v(x)/1k - 0.4m*(tanh((v(x)-1)/{width}) + tanh((v(x)-1.5)/{width}))\n\
                     .options reltol={reltol}\n.tran {step} 2m\n.end\n"
                ));
                let p = &run.plots[0];
                // In the middle state the node is at half the source's voltage.
                for at in times {
                    let (t, x) = points(p, "v(x)").take_while(|(t, _)| *t <= at).last().unwrap();
                    let source = if t < 1e-3 { 4e3 * t } else { 4e3 * (2e-3 - t) };
                    assert!((x - source / 2.0).abs() < 0.05, "width {width}, step {step}, reltol {reltol}: {x} V at {t:e} s, not {} V", source / 2.0);
                }
            }
        }
    }
}

/// Every jump of the node leaves the capacitor and the coil as they were, but for what
/// their currents do in the length of the step.
#[test]
fn charges_and_fluxes_are_the_same_before_and_after_a_jump() {
    let run = run(&format!(
        "both\nvdd vdd 0 10\ns1 vdd x g 0 sw\nvg g 0 pulse(0 5 1u 1n 1n 2u 5u)\nd1 0 x dd\n\
         l1 x o {l}\nro o 0 5\nrc x c 100\nc1 c 0 {c}\n\
         .model sw sw(vt=2.5 vh=0.5 ron=10m roff=1e9)\n.model dd d(is=1e-9 n=0.01)\n.tran 0.1u 40u\n.end\n",
        l = 20e-6, c = 1e-9
    ));
    let p = &run.plots[0];
    let of = |name| p.signal(name).unwrap();
    let (t, x, c, i, o) = (of("time"), of("v(x)"), of("v(c)"), of("i(l1)"), of("v(o)"));
    let mut jumps = 0;
    for k in (1..t.len()).filter(|&k| (x[k] - x[k - 1]).abs() > 1.0 && t[k] - t[k - 1] < 1e-12) {
        jumps += 1;
        let h = t[k] - t[k - 1];
        let charge = 1e-9 * (c[k] - c[k - 1]) - (x[k] - c[k]) / 100.0 * h;
        let flux = 20e-6 * (i[k] - i[k - 1]) - (x[k] - o[k]) * h;
        assert!(charge.abs() < 1e-12 * 1e-9 * 10.0, "at {:e} s the capacitor gains {charge:e} C from nowhere", t[k]);
        assert!(flux.abs() < 1e-12 * 20e-6 * 2.0, "at {:e} s the coil gains {flux:e} Vs from nowhere", t[k]);
        assert!((c[k] - c[k - 1]).abs() < 1e-4 && (i[k] - i[k - 1]).abs() < 1e-4);
    }
    assert_eq!(jumps, 16, "8 pulses, two jumps each");
    assert!(run.stats.analyses[0].work.jumps >= 16, "{:?}", run.stats.analyses[0].work);
    let told: Vec<_> = run.warnings.iter().filter(|w| w.contains("jumps")).collect();
    assert!(told.len() == 1 && told[0].contains("v(x)") && told[0].contains("1.0006"), "{told:?}");
}

/// Three inverting stages in a ring, with nothing that stores charge.
#[test]
fn a_circuit_without_rest_is_refused_by_name() {
    let run = try_run(
        "ring\nb1 0 a i = 1m*tanh(-5*v(c))\nr1 a 0 1k\nb2 0 b i = 1m*tanh(-5*v(a))\nr2 b 0 1k\n\
         b3 0 c i = 1m*tanh(-5*v(b))\nr3 c 0 1k\n.ic v(a)=0.1\n.tran 1u 10u uic\n.end\n",
    );
    let e = run.error().expect("there is no state to start from").to_string();
    assert!(e.contains("rest") && ["v(a)", "v(b)", "v(c)"].iter().any(|n| e.contains(n)), "{e}");
}

/// The state of a loop with a clock may have no operating point: with the output low the
/// comparator turns on, with the output high it turns off.
#[test]
fn a_loop_without_an_operating_point_starts_from_given_values() {
    let loop_ = "pwm\nvr r 0 pulse(0 1 0 9u 1u 0 10u)\nvin in 0 12\nb1 s 0 v = v(fb)>v(r) ? v(in) : 0\n\
                 l1 s o 47u\nc1 o 0 10u\nr1 o 0 5\nef fb 0 vv 0 1\nbv vv 0 v=min(max(0.1*(5-v(o))+0.45,0),0.95)\n";
    let e = try_run(&format!("{loop_}.tran 0.1u 2m\n.end\n")).error().expect("it has no operating point").to_string();
    assert!(e.contains("uic"), "the message does not say what to do: {e}");
    let run = run(&format!("{loop_}.tran 0.1u 2m uic\n.end\n"));
    let o = run.plots[0].signal("v(o)").unwrap();
    // On average 12 V times the duty cycle, which is 0.1 (5 - v) + 0.45: 6 V + 5.4 V over 2.2.
    let end = o[o.len() - 1];
    assert!((end - 11.4 / 2.2).abs() < 0.05, "v(o) ends at {end} V");
}
