/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The side walls of a transistor whose perimeters nobody has given.

mod tools;

use sumac::{Design, LoadOptions};
use std::path::Path;

/// A transistor of BSIM4 version 4.5 that charges 10 fF while its supply rises by 5 V in
/// 1 ns, with `ps = pd = 0`, as the subcircuits of SKY130 hand them on where nobody gives
/// them. What is left for the side wall was -5 um: with more capacitance per metre there than
/// along the gate, the body behind its resistors ran away, and the run stopped after 5e-18 s.
/// The answer is that of the same transistor with perimeters of 5 um, whose side walls are
/// zero without any rule: 7.219 mV after 10 ps and 72.15 mV after 100 ps. ngspice 47 says
/// the same of that one, at any tolerance.
#[test]
fn a_transistor_without_perimeters_starts_like_one_without_side_walls() {
    let run = |perimeter: &str| {
        let deck = format!(
            "side walls\nvdd 1 0 pwl(0 0 1n 5)\n\
             m1 1 1 d 0 n1 w=5u l=0.5u ad=0 as=0 pd={perimeter} ps={perimeter}\nc1 d 0 10f\n\
             .model n1 nmos level=14 version=4.5 tnoimod=1 rbodymod=1 permod=1 vth0=0.8 toxe=11.6n\n\
             + cjsws=8.64e-11 cjswgs=5.48e-11\n.tran 10p 1n\n.end\n"
        );
        let run = Design::parse(&deck, Path::new("side_walls.cir"), &LoadOptions::default()).unwrap().run().unwrap();
        assert!(run.error().is_none(), "perimeters {perimeter}: {:?}", run.error());
        run
    };
    let (none, short, exact) = (run("0"), run("1u"), run("5u"));
    for r in [&none, &exact] {
        let p = &r.plots[0];
        let (t, v) = (p.signal("time").unwrap(), p.signal("v(d)").unwrap());
        let at = |when: f64| {
            let k = t.partition_point(|t| *t < when).max(1);
            v[k - 1] + (v[k] - v[k - 1]) * (when - t[k - 1]) / (t[k] - t[k - 1])
        };
        for (when, want) in [(10e-12, 7.219e-3), (100e-12, 72.15e-3)] {
            assert!((at(when) - want).abs() < 2e-3 * want, "{} V after {when:e} s, not {want}", at(when));
        }
    }
    for r in [&none, &short] {
        assert_eq!(r.plots[0].signal("v(d)"), exact.plots[0].signal("v(d)"));
    }
    assert!(none.warnings.is_empty() && exact.warnings.is_empty(), "{:?} {:?}", none.warnings, exact.warnings);
    assert!(short.warnings.len() == 1 && short.warnings[0].starts_with("m1: ps or pd is shorter"), "{:?}", short.warnings);
}

/// The current out of the drain of a p transistor that is off, at 125 Celsius: `d` at -0.05 V,
/// gate and source at 0 V and the body `b` at 3.3 V.
fn leakage(cards: &str) -> f64 {
    let deck = format!(
        "leakage\nvd d 0 -0.05\nvg g 0 0\nvb b 0 3.3\n{cards}\n.temp 125\n\
         .options gmin=1e-16 abstol=1e-18 vntol=1e-9 reltol=1e-6\n.op\n.end\n"
    );
    let run = Design::parse(&deck, Path::new("leakage.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none(), "{cards}: {:?}", run.error());
    run.plots[0].signal("i(vd)").unwrap()[0]
}

/// The drain current that the foundry of GF180MCU has for `pfet_03v3`, 10 um wide and long, at the
/// bias of `leakage`. The subcircuit hands on `ad = as = pd = ps = 0`. It is the least saturation
/// current of version 4.5, 1e-14 A, and `gmin` times 3.35 V.
const FOUNDRY: f64 = 1.0335e-14;

/// A transistor with a trap-assisted current of 10 pA per metre along the gate, and as much or
/// half as much along the side wall. The numbers but the foundry's are those of ngspice 47.
#[test]
fn a_junction_that_nobody_has_given_does_not_leak_along_the_gate() {
    let with = |version: f64, junctions: &str, gate: &str| {
        let card = format!(".model p1 pmos level=14 version={version} tnoimod=1 vth0=-0.8 toxe=8n jtss=1e-11 jtssws=1e-11");
        leakage(&format!("m1 d g 0 b p1 w=10u l=10u {junctions}\n{card} jtsswgs={gate}"))
    };
    let none = "ad=0 as=0 pd=0 ps=0";
    for (version, junctions, gate, want) in [
        (4.5, none, "1e-11", FOUNDRY),
        // ngspice has some left, because its side wall of negative length takes only half of it away.
        (4.5, none, "2e-11", FOUNDRY),
        // The edge along the gate is given, and nothing else of the junction.
        (4.5, "ad=0 as=0 pd=10u ps=10u", "1e-11", 2.60221e-14),
        // An area without a perimeter has its edge along the gate.
        (4.5, "ad=2p as=2p pd=0 ps=0", "2e-11", 4.41134e-11 + 2.0 * (2.60221e-14 - FOUNDRY)),
        // No length is negative in this version, and the current stays.
        (4.6, none, "1e-11", 1.60221e-14),
    ] {
        let got = with(version, junctions, gate);
        assert!((got / want - 1.0).abs() < 2e-5, "version {version}, {junctions}, {gate} A/m: {got:e} A, not {want:e}");
    }
}

/// The transistors of the kit whose card has such a current, in every corner. In the subcircuit
/// for discharges a second path carries `gmin` once more.
#[test]
fn transistors_of_gf180_do_not_leak_along_the_gate() {
    let Some(kit) = tools::gf180("transistors_of_gf180_do_not_leak_along_the_gate") else { return };
    let [design, models] = kit.map(|file| file.display().to_string());
    for corner in ["typical", "ff", "ss", "fs", "sf"] {
        for (name, want) in [("pfet_03v3", FOUNDRY), ("pfet_03v3_dss", 1.06703e-14)] {
            let files = format!(".include '{design}'\n.lib '{models}' {corner}");
            let got = leakage(&format!("{files}\nx1 d g 0 b {name} w=10u l=10u"));
            assert!((got / want - 1.0).abs() < 1e-3, "{name} in {corner}: {got:e} A, not {want:e}");
        }
    }
}
