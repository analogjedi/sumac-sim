/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Where the equations have no continuous solution, the circuit goes where a
//! vanishing capacitance at every node would take it, in no time: charges and fluxes
//! are the same before and after. docs/architecture.md has the rule.
mod tools;

use sumac::{Design, LoadOptions, Plot, Run, TranSpec};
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

/// The same oscillator with other values. The time in which such a jump is crossed at first,
/// a millionth of the print step, is too short for transistors: some of their nodes have no
/// solution so soon, and no step leads on from where some of the jumps end. They are then
/// crossed again, and slower than at first: each of these runs would stop without that.
#[test]
fn a_jump_that_leads_nowhere_is_crossed_again() {
    let Some(library) = tools::sky130("a_jump_that_leads_nowhere_is_crossed_again") else { return };
    let step = "v(p) > v(n) ? 1.8 : 0";
    // Widths in um, ohms of the threshold and of the delay, farads of the delay, a load, the
    // print step and the end, reltol, and where v(n) is then at a reltol of 1e-6.
    for (comparator, [p1, n1, p2, n2], [r1, r3], c3, load, tran, reltol, right) in [
        (step, [16.06, 0.51, 7.46, 1.39], ["1.316e+05", "1.345e+06"], "7.055e-15", "\nCL c1 0 2.73e-15", "1.588e-11 3.335e-08", 1e-3, 1.2892),
        ("0.9 + 0.9*tanh((v(p)-v(n))/2.36e-05)", [3.8, 1.48, 2.3, 0.72], ["1.302e+04", "4.724e+06"], "4.747e-15", "\nCL c1 0 1.73e-16", "3.862e-11 7.883e-08", 1e-4, 1.2761),
        (step, [7.19, 1.4, 1.7, 0.46], ["2.149e+05", "1.331e+05"], "1.795e-14", "\nCL c1 0 1.43e-15", "1.107e-10 8.395e-09", 1e-3, 1.2315),
        (step, [1.66, 12.51, 4.27, 1.16], ["1.34e+05", "1.352e+05"], "2.256e-14", "", "8.218e-12 1.072e-08", 1e-3, 1.2363),
    ] {
        let mut deck = deck("sky_oscillator.cir").replace("sky130.lib.spice", library.to_str().unwrap());
        for (from, to) in [
            (step, comparator.to_string()),
            ("Xp1 c1 c vdd vdd pfet w=1.3", format!("Xp1 c1 c vdd vdd pfet w={p1}")),
            ("Xn1 c1 c 0 0 nfet w=0.65", format!("Xn1 c1 c 0 0 nfet w={n1}")),
            ("Xp2 o c1 vdd vdd pfet w=1.3", format!("Xp2 o c1 vdd vdd pfet w={p2}")),
            ("Xn2 o c1 0 0 nfet w=0.65", format!("Xn2 o c1 0 0 nfet w={n2}")),
            ("R1 o p 1meg", format!("R1 o p {r1}")),
            ("R2 p ref 1meg", format!("R2 p ref {r1}")),
            ("R3 o n 10meg", format!("R3 o n {r3}")),
            ("C3 n 0 10f", format!("C3 n 0 {c3}{load}")),
            (".options reltol=0.001", format!(".options reltol={reltol}")),
            (".tran 1n 1.2u", format!(".tran {tran}")),
        ] {
            assert_eq!(deck.matches(from).count(), 1, "{from}");
            deck = deck.replace(from, &to);
        }
        let run = run(&deck);
        let n = run.plots[0].signal("v(n)").unwrap();
        // Where it ends hangs on some fifty jumps and scatters by millivolts from one reltol
        // to the next.
        assert!((n[n.len() - 1] - right).abs() < 0.015, "{tran}: v(n) ends at {} V, not {right} V", n[n.len() - 1]);
        // On the way to where a jump ends, steps that are much too long are not tried again
        // and again.
        let work = run.stats.analyses[0].work;
        assert!(work.evaluations < 14_000 * work.jumps, "{tran}: {work:?}");
    }
}

/// A comparator flips in no time, and `g` is high only while it is on its way. The latch
/// behind it, 10 kilohm and 1 fF, must not see that: how long the engine takes to cross the
/// jump is its own affair. It depends on the longest step, and that on the print step. A
/// picofarad in series with the 1 fF takes next to no voltage, and must not hide that both its
/// ends are moving. Nor must a coil at that node, whose current does not change in no time.
#[test]
fn a_latch_does_not_depend_on_the_print_step() {
    for load in ["c2 l 0 1f", "c2 l m 1p\nc3 m 0 1f\nr4 m 0 1e12", "c2 l 0 1f\nl2 l m 1u\nr4 m 0 1g"] {
        for step in ["1u", "100u", "10m"] {
            let run = run(&format!(
                "latch\nvin in 0 pwl(0 0 1m 1 2m 1)\nr1 in p 1k\nr2 c p 3k\n\
                 b1 c 0 v = 0.5+0.5*tanh((v(p)-0.5)/10m)\nb2 g 0 v = 4*v(c)*(1-v(c))\n\
                 b3 lo 0 v = 0.5+0.5*tanh((v(l)-0.5+0.45*v(g))/50m)\nr3 lo l 10k\n{load}\n\
                 .tran {step} 2m\n.end\n"
            ));
            let p = &run.plots[0];
            let (_, l) = points(p, "v(l)").filter(|(t, _)| *t >= 0.9e-3).next().unwrap();
            assert!(l.abs() < 1e-6, "'{load}' with a print step of {step}: the latch is at {l} V");
            assert!(points(p, "v(c)").any(|(_, c)| c > 0.99), "the comparator has not flipped");
        }
    }
}

/// Two coils that share all of their flux are an ideal transformer: the capacitor behind it takes
/// the voltage in front of it, and the charge that this needs, in no time. Nothing is let go there,
/// and no faster crossing is tried. If they share a hundredth less, the charge takes its time.
#[test]
fn an_ideal_transformer_hands_on_charge_in_no_time() {
    for (k, at_once) in [("1", true), ("0.99", false)] {
        let run = run(&format!(
            "transformer\nvin in 0 pwl(0 0 1m 1)\nb1 a 0 v = v(in) > 0.5 ? 1 : 0\nl1 a 0 1m\nl2 b 0 1m\nk1 l1 l2 {k}\n\
             c1 b 0 1n\nr1 b 0 1k\n.tran 10u 0.6m uic\n.end\n"
        ));
        let work = run.stats.analyses[0].work;
        // A source with an expression does not say how far its derivatives hold, so each step that
        // is drawn asks twice for them.
        assert!(work.unheld == 0 && work.evaluations < 450, "k = {k}: {work:?}, {:?}", run.warnings);
        let (a, b): (Vec<_>, Vec<_>) = (points(&run.plots[0], "v(a)").collect(), points(&run.plots[0], "v(b)").collect());
        let after = b[a.iter().position(|a| a.1 > 0.5).expect("the source jumps")].1;
        assert!(if at_once { after > 0.99 } else { after < 0.01 }, "k = {k}: v(b) is {after} V when the jump is over");
    }
}

/// Whoever does not want to limit the steps may allow one that is longer than the run. A
/// jump takes no longer for that.
#[test]
fn a_jump_takes_no_time_whatever_the_longest_step_is() {
    for longest in ["", "0 6u", "0 1"] {
        let run = run(&format!("comparator\nvs s 0 sin(0 1 1meg)\nb1 o 0 v = v(s) > 0.5 ? 5 : 0\nr1 o 0 1k\n.tran 10n 6u {longest}\n.end\n"));
        let all: Vec<_> = points(&run.plots[0], "v(o)").collect();
        let jumps: Vec<f64> = all.windows(2).filter(|w| w[0].1 != w[1].1).map(|w| w[1].0 - w[0].0).collect();
        assert!(jumps.len() == 12 && jumps.iter().all(|&dt| dt < 1e-12), "longest step '{longest}': the output changes in {jumps:?} s");
    }
}

/// A node behind 1 milliohm and 1 fF follows a jump within 1e-18 s, which is less than time is
/// resolved to: its charge cannot be held, and the run says so. Behind 1 kilohm it can.
#[test]
fn a_charge_that_no_step_is_short_enough_to_hold_is_reported() {
    for (ohms, held) in [("1m", false), ("1k", true)] {
        let run = run(&format!(
            "step\nvin in 0 pwl(0 0 1m 1)\nb1 x 0 v = v(in) > 0.5 ? 1 : 0\nr1 x y {ohms}\nc1 y 0 1f\n.tran 10u 1m\n.end\n"
        ));
        let told: Vec<_> = run.warnings.iter().filter(|w| w.contains("not held")).collect();
        let unheld = run.stats.analyses[0].work.unheld;
        assert!((unheld == 0, told.is_empty()) == (held, held), "{ohms}: {unheld} times, {told:?}");
        // What that means for whoever reads the rows.
        assert!(told.iter().all(|w| w.contains("Do not read the peaks of currents of sources around such times")), "{told:?}");
        assert!(told.iter().all(|w| w.contains("v(y)") && w.contains("tolerances")), "{told:?}");
        let y = run.plots[0].signal("v(y)").unwrap();
        assert!((y[y.len() - 1] - 1.0).abs() < 1e-3, "{ohms}: ends at {} V", y[y.len() - 1]);
    }
}

/// A coil is handed from one switch to another. The comparator that closes the second one looks
/// at the one that has opened the first, so both are open for no time at all. The coil keeps
/// its 1 A if a crossing can be short against L / R. If none can, the run says so.
#[test]
fn a_coil_keeps_its_current_from_one_switch_to_the_next() {
    for (ohms, held) in [("1meg", true), ("1000g", false)] {
        for reltol in [1e-3, 1e-4] {
            let run = run(&format!(
                "hand\nvg g 0 pwl(0 0 20u 2)\nb1 g1 0 v = v(g) > 1 ? 0 : 1\nb2 g2 0 v = v(g1) > 0.5 ? 0 : 1\n\
                 l1 a 0 1u ic=1\ns1 a 0 g1 0 sw\ns2 a 0 g2 0 sw\n.model sw sw(vt=0.5 vh=0 ron=1u roff={ohms})\n\
                 .options reltol={reltol}\n.tran 0.4u 20u uic\n.end\n"
            ));
            let told = run.warnings.iter().filter(|w| w.contains("i(l1) moves by") && w.contains("its flux is not held")).count();
            let unheld = run.stats.analyses[0].work.unheld;
            assert_eq!((unheld, told), (!held as u64, !held as usize), "{ohms}, reltol {reltol}: {:?}", run.warnings);
            let i = run.plots[0].signal("i(l1)").unwrap();
            let off = (i[i.len() - 1] / (-2e-5_f64).exp() - 1.0).abs();
            assert!(!held || off < 2.0 * reltol, "{ohms}, reltol {reltol}: the coil ends with {} A", i[i.len() - 1]);
        }
    }
}

/// Two coils on one core know their currents the less the better they are coupled: at 3 A in one
/// of them rounding makes 3e-13 A in the other at a coupling of 0.99, and 3e-11 A at 0.9999,
/// which is more than `abstol`. So the first turn-off of a flyback converter without junction
/// capacitance is a jump that rounding must not hide. The values are those of ngspice.
#[test]
fn a_flyback_converter_hands_its_current_to_the_other_winding() {
    for (coupling, right) in [("0.99", 24.5213), ("0.9999", 24.7710)] {
        let run = run(&format!(
            "flyback\nv1 in 0 300\nl1 in sw 1m\nl2 0 sec 10u\nk1 l1 l2 {coupling}\ns1 sw 0 g 0 sm\n\
             vg g 0 pulse(0 5 1u 10n 10n 10u 20u)\nd0 sw cl dcl\nvcl cl 0 500\nd1 sec out dd\nc1 out 0 100u ic=12\n\
             r1 out 0 10\n.model sm sw(vt=2.5 vh=0.5 ron=0.1 roff=1meg)\n.model dd d(is=1e-9 n=1.2)\n\
             .model dcl d(is=1e-12)\n.tran 0.1u 15u uic\n.end\n"
        ));
        let amps = points(&run.plots[0], "i(l2)").last().unwrap().1;
        assert!((amps / right - 1.0).abs() < 1e-3, "coupling {coupling}: {amps} A at 15 us, not {right} A");
    }
}

/// The voltage of a coil is a rate, and over a few instants a rate is mostly rounding. A first
/// step is long enough for one to be known, or its solution would not pass, nor that of any
/// shorter one: with first steps of 10 instants this run takes 28,000 steps, not 3,000.
#[test]
fn a_first_step_is_long_enough_for_the_voltage_of_a_coil() {
    let run = run("coupled\nv1 a 0 13\nvg g 0 pulse(0 5 4u 10n 10n 6u 24u)\nl1 a b 100u\nl2 0 c 5u\nk1 l1 l2 0.98\n\
         s1 b 0 g 0 sm\nd1 b clamp di\nvc clamp 0 30\nd2 c out di\nr1 out 0 10\nc1 out 0 100u\n\
         .model sm sw(vt=2.5 vh=0 ron=0.1 roff=1e8)\n.model di d(is=1e-12)\n.options reltol=1e-6\n.tran 0.5u 100u\n.end\n");
    let work = run.stats.analyses[0].work;
    assert!(work.accepted < 6_000 && work.evaluations < 10_000, "{work:?}");
}

/// Between ideal diodes and capacitors a current falls like 1 through the time since the jump, and
/// at first no step however short follows it. So the jump goes on, crossing after crossing. If each
/// began with the time that has been too long for all before it, this pump would take 97,000
/// evaluations and not 33,000.
#[test]
fn a_jump_that_goes_on_is_not_begun_all_over_again() {
    let run = run("pump\nv1 in 0 1.7\nvr r 0 pulse(0 1 0 10n 1f 0 10n)\nb1 ck 0 v = v(r) > 0.5 ? 1.7 : 0\n\
         c1 ck a 10n\nd1 in a d\nd2 a out d\nc2 out 0 20n\nr1 out 0 10k\n.model d d(is=1e-12)\n\
         .options reltol=1e-6\n.tran 1n 80n\n.end\n");
    let work = run.stats.analyses[0].work;
    assert!(work.evaluations < 60_000, "{work:?}");
}

/// When the output of this comparator rises it lifts the input by 1 V, which is half of the
/// hysteresis. So both comparisons of the law change their states in one jump, and neither asks
/// for the other one's old state after that.
#[test]
fn a_comparator_that_kicks_its_own_input_switches_once() {
    let run = run("kick\nv1 a 0 pwl(0 60 1m 40)\nr1 a in 1k\nr2 in out 49k\n\
         b1 out 0 v = v(in) < (v(out) > 2.5 ? 45 : 43) ? 50 : 0\n.tran 10u 1m\n.end\n");
    assert_eq!(run.stats.analyses[0].work.jumps, 1);
    let end = points(&run.plots[0], "v(out)").last().unwrap().1;
    assert!((end - 50.0).abs() < 1e-6, "v(out) ends at {end} V");
}

/// The output of this oscillator jumps at a fold of its law, and takes the input of an ideal comparator
/// across its threshold. That one flips on the way, which is no reason to find no end. The input of the
/// oscillator goes to and fro between 1.25 V and 3.75 V, on its way to 0 V and to 5 V.
#[test]
fn a_comparator_flips_while_another_one_jumps() {
    for reltol in [1e-2, 1e-3, 1e-4] {
        let run = run(&format!(
            "behind\nvr ref 0 2.5\nb1 c 0 v = 2.5 + 2.5*tanh(1e4*(v(p)-v(n)))\nr1 c p 10k\nr2 p ref 10k\nr3 c n 100k\n\
             c3 n 0 1n\nr4 c m 100k\nr5 m 0 100k\nb2 o 0 v = v(m) > 1 ? 3 : 0\nr6 o q 1k\nc6 q 0 10p\n.ic v(n)=0\n\
             .options reltol={reltol}\n.tran 2u 2m uic\n.end\n"
        ));
        let q: Vec<_> = points(&run.plots[0], "v(q)").skip(1).filter(|(t, _)| *t > 1e-6).collect();
        let edges: Vec<f64> = q.windows(2).filter(|w| (w[0].1 < 1.5) != (w[1].1 < 1.5)).map(|w| w[1].0).collect();
        assert_eq!(edges.len(), 17, "reltol {reltol}: {edges:?}");
        for (k, t) in edges.iter().enumerate() {
            let right = 1e-4 * (4f64.ln() + k as f64 * 3f64.ln());
            assert!((t / right - 1.0).abs() < 1e-3 + 2.0 * reltol, "reltol {reltol}: edge {k} at {t:e} s, not {right:e} s");
        }
    }
}

/// While a jump is crossed, what holds a node in its place flows through the ammeter beside it, and a
/// source that reads this current is a long way off for a while. Its voltage is measured by where
/// it is then, and not by the 0.3 V that it has had before.
#[test]
fn what_reads_an_ammeter_beside_a_jump_is_no_obstacle() {
    let run = run("reader\nb1 ck 0 v = time > 1u ? 27 : 0\nc1 ck a 11n\nr1 a 0 1meg\nd1 a b d\nc2 b 0 36n\n\
         vm m b 0\nr2 m 0 58k\nh1 h 0 vm 80k\n.model d d(is=3e-13 n=0.1)\n\
         .options reltol=1e-6\n.tran 100n 2u\n.end\n");
    // The two capacitors share 27 V less 51 mV at the diode, and r2 takes 1.6 mV.
    let end = points(&run.plots[0], "v(b)").last().unwrap().1;
    assert!((end - 6.3055).abs() < 1e-3, "v(b) ends at {end} V");
}

/// 0.4 mA against an open switch of 30 gigohm charge 20 fF to 12 MV. That is 0.24 uC, which is known to
/// 5e-23 C, and after a crossing of one instant this makes 0.2 mA in the current of a source. If
/// steps were refused for that, they would never get longer, and 100,000 of them end a run.
#[test]
fn a_run_gets_on_after_a_crossing_of_one_instant() {
    let run = run("instant\nv1 a 0 2\ni1 a b 0.4m\nc1 b 0 20f\nvg g 0 pulse(0 5 0 4.8p 0.6n 0.8u 2u)\ns1 b d g 0 sw\n\
         v2 d 0 17\nr1 d e 3.9k\nc2 e 0 0.14n\nb1 d 0 i = 0.3m*tanh(v(d)/0.8)\nv3 f 0 pwl(0 0 2.5u 0 3u 100)\nc3 f d 2.9p\n\
         .model sw sw(vt=2.5 vh=0 ron=5 roff=30g)\n.options reltol=1e-5 method=gear\n.tran 0.6u 22u\n.end\n");
    assert!(run.stats.analyses[0].work.accepted < 5_000, "{:?}", run.stats.analyses[0].work);
}

/// By 4 mV at 1 V: more than the error that a step may have, so it has a moment and a row on
/// either side, and it is counted and reported. One of half a millivolt is no event, and no
/// step ends for it.
#[test]
fn a_small_jump_is_found_and_reported() {
    for (after, is_one) in [(1.004, true), (1.0005, false)] {
        let run = run(&format!("small\nvin in 0 pwl(0 0 1m 1)\nb1 x 0 v = v(in) > 0.5 ? {after} : 1.0\nr1 x 0 1k\n.tran 10u 1m\n.end\n"));
        let told: Vec<_> = run.warnings.iter().filter(|w| w.contains("jumps")).collect();
        assert_eq!((run.stats.analyses[0].work.jumps, told.len()), (is_one as u64, is_one as usize), "to {after} V: {told:?}");
        assert!(told.iter().all(|w| w.starts_with("tran: v(x) jumps at t = 5.0000")), "{told:?}");
        let rows: Vec<_> = points(&run.plots[0], "v(x)").collect();
        let there = rows.windows(2).find(|w| w[1].1 > 1.0 + 0.9 * (after - 1.0)).unwrap();
        let has_moment = there[0].0 >= 0.5e-3 && there[0].0 < 0.5e-3 * (1.0 + 1e-12) && there[1].0 - there[0].0 < 1e-9;
        assert!((there[0].1 - 1.0).abs() < 1e-9 && has_moment == is_one, "to {after} V: {there:?}");
    }
}

/// A source that rounds its input to levels of a quarter of a tolerance changes its state
/// 8,000 times in this run. None of them means anything to a voltage. To the current of the
/// source each is eight tolerances, so its steps are kept shorter, but no step ends for one.
#[test]
fn a_change_below_the_tolerance_is_no_event() {
    let deck = |level: &str| format!("levels\nv1 in 0 sin(0.5 0.5 1k)\nb1 q 0 v = {level}\nr1 q x 1k\nc1 x 0 10n\n.tran 10u 1m\n.end\n");
    let (plain, rounded) = (run(&deck("v(in)")), run(&deck("floor(4000*v(in))/4000")));
    let steps = |r: &Run| r.stats.analyses[0].work.accepted;
    assert!(steps(&rounded) < 10 * steps(&plain), "{} steps instead of {}", steps(&rounded), steps(&plain));
    let end = |r: &Run| *r.plots[0].signal("v(x)").unwrap().last().unwrap();
    assert!((end(&rounded) - end(&plain)).abs() < 1e-3, "{} V instead of {} V", end(&rounded), end(&plain));
}

/// While a jump is crossed currents go on flowing, and they may move a node that stores charge
/// by up to two tolerances. That is no jump of this node, however large the current is.
#[test]
fn a_node_that_stores_charge_does_not_jump() {
    for (storage, jumps) in [("", 1), ("c1 x 0 1n\n", 0)] {
        for k in 1..=40 {
            let amps = 5e-5 * k as f64;
            let run = run(&format!(
                "held\nvin c 0 pwl(0 0 1m 1)\ni1 0 x 1\nb1 x 0 i = 1 - (v(c) > 0.5 ? {amps:e} : 0)\nr1 x 0 1k\n{storage}.tran 10u 1m\n.end\n"
            ));
            let work = &run.stats.analyses[0].work;
            assert_eq!((work.jumps, work.unheld, run.warnings.len()), (jumps, 0, jumps as usize), "{amps} A: {:?}", run.warnings);
        }
    }
}

/// The junction behind the series resistance of a diode is at rest again long before anything
/// else happens. What conduction moves for good in a jump is a charge on the capacitor of 1 fF and
/// on the junction of 10 fF, so 1 kohm moves less than the tolerance, and once is enough.
#[test]
fn a_jump_is_not_crossed_again_for_the_sake_of_a_node_inside_a_device() {
    let evaluations = |r: &str| {
        let run = run(&format!(
            "inside\nvin in 0 sin(0 1 1meg)\nb1 c 0 v = v(in) > 0 ? 1 : 0\nc1 c o 1f\nd1 0 o d\nr1 o 0 {r}\n\
             .model d d(is=1e-18 rs=100 cjo=10f m=0)\n.tran 10n 10u\n.end\n"
        ));
        let work = &run.stats.analyses[0].work;
        assert_eq!((work.jumps, work.unheld), (20, 0), "with {r}");
        work.evaluations
    };
    // Next to nothing flows through 100 kohm.
    let (some, none) = (evaluations("1k"), evaluations("100k"));
    assert!(some < 5 * none / 4, "{some} evaluations instead of {none}");
}

/// While a switch hands over, a coil goes on feeding the output capacitor. As much flows into one
/// end of it as out of the other, through its series resistance, and the voltage across it does not
/// change. Nothing is lost that a faster jump would keep.
#[test]
fn a_jump_is_not_crossed_again_for_what_a_coil_feeds_into_a_capacitor() {
    let run = run("buck\nvin in 0 5\nvck ck 0 pulse(0 1 0 1n 1n 0.4u 1u)\ns1 in x ck 0 up\ns2 x 0 0 ck down\n\
                   .model up sw(ron=10m roff=10meg vt=0.5 vh=0)\n.model down sw(ron=10m roff=10meg vt=-0.5 vh=0)\n\
                   l1 x out 2.2u\nc1 out esr 10u\nr1 esr 0 10m\nr2 out 0 10\n.tran 10n 20u uic\n.end\n");
    let work = &run.stats.analyses[0].work;
    // Each jump is found by a step that was too long. That is one refusal.
    assert!(work.jumps >= 40 && work.unheld == 0 && work.rejected <= work.jumps, "{work:?}");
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

/// Where a step cannot be drawn, the error of a gate's current went on from step to step with alternating
/// sign. All longer steps were refused for it, and the run came to a halt. Here it is a behavioural source
/// that keeps the steps from being drawn. What follows such a step is the same in every circuit.
#[test]
fn a_current_that_alternates_does_not_hold_the_steps() {
    let text = deck("undrawn_steps_ring.cir");
    for (reltol, most) in [("1e-3", 3000), ("1e-4", 8000)] {
        let text = text.replace("\n.end", &format!("\n.options reltol={reltol}\n.end"));
        let mut s = Design::parse(&text, Path::new("test.cir"), &LoadOptions::default()).unwrap().simulation().unwrap();
        let stop = 7.122e-7;
        s.start(&TranSpec { step: 4.748e-9, stop, max_step: None, uic: false }).unwrap();
        let mut steps = 0;
        while s.time().unwrap() < stop {
            s.propose(stop).unwrap();
            s.commit(false).unwrap();
            steps += 1;
            assert!(steps < most, "{reltol}: {steps} steps to {:e} s", s.time().unwrap());
        }
    }
}
