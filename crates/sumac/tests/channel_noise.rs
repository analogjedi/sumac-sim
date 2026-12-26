/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The thermal noise of a BSIM4 channel with `tnoimod = 1`, from the netlist to the result,
//! against physics and against the manual of BSIM4.3.0. ngspice is no judge of it: with cards of
//! version 4.5 it leaves a closed switch with less than its noise, down to nothing.
//!
//! `crates/sumac-bsim4/tests/noise.rs` asks the same of every card of the reference tables.

use sumac::{Design, LoadOptions, Plot, Run};
use std::path::Path;

mod tools;

const KT: f64 = 1.38064852e-23 * 300.15;

/// Cards with the kind of values that SKY130 has, for a 1.8 V and for a 5 V transistor. With the
/// second one `theta` leaves its limits when the gate is far up: it would be 2.6 there. No
/// flicker noise, and a mobility that does not depend on the voltages, so that the critical field
/// is known here.
const LOW: &str = "toxe=4.1n vth0=0.5 u0=0.03 vsat=9e4 delta=0.01 rnoia=0.94 rnoib=0.26 tnoia=2.5e7 tnoib=0";
const HIGH: &str = "toxe=11.6n vth0=0.75 u0=0.031 vsat=1e5 delta=0.0246 rnoia=0.794 rnoib=0.38 tnoia=7.5e6 tnoib=7.2e6";

fn models(more: &str) -> String {
    let of = |name: &str, card: &str, kind: &str| {
        let card = if kind == "pmos" { card.replace("vth0=", "vth0=-") } else { card.into() };
        format!(".model {name} {kind} level=54 version=4.5 tnoimod=1 noia=0 noib=0 noic=0 ua=0 ub=0 uc=0 ud=0\n+ {card} {more}\n")
    };
    [of("low", LOW, "nmos"), of("high", HIGH, "nmos"), of("plow", LOW, "pmos")].concat()
}

fn run(deck: &str) -> Run {
    let run = Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none(), "{:?} in\n{deck}", run.error());
    run
}

/// The first value of a signal in the last plot that has it.
fn value(run: &Run, signal: &str) -> f64 {
    let has = |p: &&Plot| p.signal(signal).is_some();
    run.plots.iter().rev().find(has).unwrap_or_else(|| panic!("no {signal}")).signal(signal).unwrap()[0]
}

/// Of the operating point, which is the first plot.
fn op(run: &Run, name: &str) -> f64 {
    run.plots[0].signal(&format!("@m1[{name}]")).unwrap_or_else(|| panic!("no {name}"))[0]
}

fn close(got: f64, want: f64, part: f64, what: &str) {
    assert!((got - want).abs() <= part * want.abs(), "{what}: {got:e} instead of {want:e}");
}

const SAVE: &str = ".save all @m1[id] @m1[gm] @m1[gds] @m1[gmbs] @m1[vdsat] @m1[vdseff] @m1[vgsteff] @m1[leff]\n";

/// Without a voltage along it the channel is a resistor in equilibrium: the power of its noise is
/// `4 k T` times the conductance that AC analysis finds, at either end, whatever the model says.
///
/// BSIM4 takes `Vdseff/Ids` for the resistance. But `Vdseff`, which has to turn from `Vds` to
/// `Vdsat` without a corner, starts with a slope of `Vdsat/(Vdsat+delta)`, and that much of
/// the noise is there.
#[test]
fn a_channel_without_current_has_the_noise_of_its_conductance() {
    for (model, vgs, size, more) in [
        ("low", 1.8, "w=10u l=0.15u", ""),
        ("low", 1.0, "w=10u l=0.15u nf=4 m=3", ""),
        ("low", 0.6, "w=1u l=1u", ""),
        // Below threshold, down to a channel of far less than 1 nS. `gmin` has no noise, so it
        // must not be there.
        ("low", 0.35, "w=1u l=1u", ""),
        ("low", 0.1, "w=1u l=1u", ""),
        ("high", 5.0, "w=1u l=0.5u", ""),
        ("high", 3.3, "w=1u l=0.5u nf=2", ""),
        ("high", 1.8, "w=1u l=0.5u", ""),
        ("high", 5.0, "w=5u l=0.5u m=2", "rdsmod=1 rdw=300 rsw=500"),
        ("high", 5.0, "w=5u l=0.5u nrd=2 nrs=3", "rsh=20"),
        ("plow", -1.8, "w=10u l=0.15u nf=2", ""),
    ] {
        for transistor in ["m1 a g 0 0", "m1 0 g a 0"] {
            let run = run(&format!(
                "at rest\n{}vg g 0 {vgs}\nva a 0 0 ac 1\n{transistor} {model} {size}\nh1 out 0 va 1\n{SAVE}\
                 .options gmin=1e-20\n.op\n.ac lin 1 1k 1k\n.noise v(out) va lin 1 1k 1k\n.end\n",
                models(more)
            ));
            let what = format!("{transistor} {model} {size} {more} at {vgs} V");
            let conductance = -value(&run, "i(va)");
            let noise = value(&run, "onoise_spectrum").powi(2) / (4.0 * KT);
            let vdsat = op(&run, "vdsat");
            let share = vdsat / (vdsat + if model == "high" { 0.0246 } else { 0.01 });
            if more.is_empty() {
                // At each end is a contact of 1000 S. Behind it AC analysis with 1 V knows a
                // conductance to some 1e-13 S only, so the weakest channel is asked itself.
                let gds = op(&run, "gds");
                assert!((conductance - gds).abs() < 1e-4 * gds + 1e-12, "{what}: {conductance:e} S, {gds:e} S inside");
                close(noise, share * gds, 1e-4, &what);
            } else {
                // The resistances at the ends have all of their noise.
                assert!(noise > share * conductance && noise < (1.0 + 1e-6) * conductance, "{what}: {noise:e} S of {conductance:e} S");
            }
        }
    }
}

/// Noise on 1 pF behind a switch, summed up to 100 GHz, in volts.
fn on_the_capacitor(model: &str, vgs: f64, size: &str, nodes: &str) -> (f64, f64) {
    let run = run(&format!(
        "switch\n{}vg g 0 {vgs}\nvin in 0 0 ac 1\nm1 {nodes} {model} {size}\nc1 out 0 1p\n{SAVE}\
         .op\n.noise v(out) vin dec 20 1 1e11\n.end\n",
        models("")
    ));
    (value(&run, "v(onoise_total)"), op(&run, "vdsat"))
}

/// A switch leaves `sqrt(kT/C)` on a capacitor: 64.4 uV on 1 pF, whatever its resistance.
/// In the code of version 4.5 less than nothing is left for the channel of the second card, and
/// ngspice gives no number. The capacitance of the switch itself takes a little away, and the
/// voltage in series with its source, which shakes the junction there, adds a little: less than
/// 1 % together.
#[test]
fn a_closed_switch_leaves_the_square_root_of_kt_over_c() {
    let all = (KT / 1e-12).sqrt();
    for (model, vgs, size, delta) in [
        ("low", 1.8, "w=2u l=0.15u", 0.01),
        ("low", 1.2, "w=1u l=0.15u", 0.01),
        ("high", 5.0, "w=1u l=0.5u", 0.0246),
        ("high", 3.3, "w=1u l=0.5u", 0.0246),
        ("high", 1.8, "w=1u l=0.5u", 0.0246),
    ] {
        for nodes in ["out g in 0", "in g out 0"] {
            let (noise, vdsat) = on_the_capacitor(model, vgs, size, nodes);
            let share = noise / all / (vdsat / (vdsat + delta)).sqrt();
            assert!((share - 1.0).abs() < 0.01, "{nodes} {model} {size} at {vgs} V: {noise:e} V, {share:.4} of what it must be");
        }
    }
}

/// A circuit at rest has a noise voltage of `4 k T Re(Z)` at every port and at every frequency,
/// and AC analysis knows `Z`. So this needs no second simulator and no formula of the model.
///
/// It is the test for what a channel sends into its gate and its body. A noise voltage that stays
/// in series with the source when no current flows is heard there, the more the longer the
/// channel, and up to any frequency. Closed switches of 20 um had up to twelve times their noise
/// from it, and another one with drain and source exchanged; a transistor that serves as a
/// capacitor had five times its noise.
#[test]
fn at_rest_the_noise_is_that_of_the_impedance() {
    for (model, vgs, circuit) in [
        ("low", 1.8, "m1 out g 0 0 low w=5u l=8u\nc1 out 0 100f"),
        ("low", 1.2, "m1 out g 0 0 low w=5u l=2u\nc1 out 0 100f"),
        ("low", 0.63, "m1 out g 0 0 low w=2u l=20u\nc1 out 0 1p"),
        ("low", 0.63, "m1 0 g out 0 low w=2u l=20u\nc1 out 0 1p"),
        ("high", 5.0, "m1 out g 0 0 high w=5u l=20u\nc1 out 0 1p"),
        ("high", 1.0, "m1 out g 0 0 high w=5u l=20u\nc1 out 0 1p"),
        ("high", 1.0, "m1 0 g out 0 high w=5u l=20u\nc1 out 0 1p"),
        ("plow", -1.0, "m1 out g 0 0 plow w=5u l=8u\nc1 out 0 1p"),
        ("plow", -1.0, "m1 0 g out 0 plow w=5u l=8u\nc1 out 0 1p"),
        // As a capacitor, with the gate behind a resistor.
        ("low", 1.2, "r1 g out 100k\nm1 0 out 0 0 low w=10u l=10u"),
        ("high", 3.3, "r1 g out 100k\nm1 0 out 0 0 high w=10u l=10u"),
        ("plow", -1.5, "r1 g out 100k\nm1 0 out 0 0 plow w=10u l=10u"),
    ] {
        let run = run(&format!(
            "at rest\n{}vg g 0 {vgs}\n{circuit}\ni1 0 out 0 ac 1\n{SAVE}\
             .op\n.ac dec 5 1 1e11\n.noise v(out) i1 dec 5 1 1e11\n.end\n",
            models("")
        ));
        // A closed switch has a little less, see above. In a capacitor all of it is the resistor's.
        let vdsat = op(&run, "vdsat");
        let share = if circuit.starts_with('r') { 1.0 } else { vdsat / (vdsat + if model == "high" { 0.0246 } else { 0.01 }) };
        let spectrum = run.plots[2].signal("onoise_spectrum").unwrap();
        let impedance = run.plots[1].signal("out").unwrap();
        assert_eq!((impedance.len(), spectrum.len()), (112, 56));
        for (k, (z, noise)) in impedance.chunks(2).zip(spectrum).enumerate() {
            let (noise, size) = (noise * noise / (4.0 * KT), z[0].hypot(z[1]));
            let what = format!("{circuit} at {vgs} V, 10^{} Hz: {noise:e} ohm, impedance {z:?}", k as f64 / 5.0);
            assert!(noise < z[0] + 1e-5 * size, "{what}");
            // Where the capacitances of a long channel count, `Re(Z)` has a part of theirs: in
            // BSIM4 they are not reciprocal.
            if z[1].abs() < 0.01 * size {
                close(noise, share * z[0], 1e-3, &what);
            }
        }
    }
}

/// An open switch cannot leave more than that. The part of the noise that lies in series with
/// the source would, if it grew as the channel vanishes: ngspice lets it grow until the channel
/// has 1 nS a finger, and with cards of version 4.6 it has some millivolts here.
#[test]
fn an_open_switch_leaves_no_more() {
    let all = (KT / 1e-12).sqrt();
    for (model, size) in [("low", "w=10u l=0.15u"), ("high", "w=10u l=0.5u nf=4")] {
        for vgs in [-0.5, 0.0, 0.2, 0.3, 0.4, 0.5, 0.6] {
            for nodes in ["out g in 0", "in g out 0"] {
                let (noise, _) = on_the_capacitor(model, vgs, size, nodes);
                assert!(noise < all, "{nodes} {model} {size} at {vgs} V: {noise:e} V");
            }
        }
    }
}

/// Neither may a transistor that is off be heard in a circuit that it only loads, here a node of
/// 50 ohm at 1 GHz and the gate of a pull-down.
#[test]
fn a_transistor_that_is_off_is_silent() {
    for circuit in [
        "r1 in out 50\nm1 dd 0 out 0 low w=100u l=0.15u nf=20",
        "r1 in out 10k\nm1 dd out 0 0 low w=10u l=0.15u",
    ] {
        let run = run(&format!(
            "off\n{}vdd dd 0 1.8\nvin in 0 0 ac 1\n{circuit}\n.noise v(out) vin lin 1 1g 1g\n.ac lin 1 1g 1g\n.end\n",
            models("")
        ));
        // What the resistor makes: `4 k T R` through the gain from the input.
        let ohms = if circuit.contains("10k") { 10e3 } else { 50.0 };
        let gain = run.plots.last().unwrap().signal("out").unwrap();
        let of_the_resistor = (4.0 * KT * ohms).sqrt() * gain[0].hypot(gain[1]);
        close(value(&run, "onoise_spectrum"), of_the_resistor, 1e-3, circuit);
    }
}

/// Thermal noise of the drain current by equations 9.2.3 to 9.2.6 of the manual, as the
/// conductance `g` in `4 k T g`, from the values that the operating point reports, and what the
/// resistances `rd` and `rs` at the ends add. The end that acts as the source has `rs`.
fn by_the_manual(run: &Run, [rnoia, tnoia]: [f64; 2], [vsat, u0]: [f64; 2], [rd, rs]: [f64; 2]) -> f64 {
    let [id, gm, gds, gmbs, vdseff, vgsteff, leff] = ["id", "gm", "gds", "gmbs", "vdseff", "vgsteff", "leff"].map(|n| op(run, n));
    let esat_l = 2.0 * vsat / u0 * leff;
    let beta = rnoia * (1.0 + tnoia * leff * (vgsteff / esat_l).powi(2));
    let channel = vdseff / id.abs() * (gds + beta * (gm + gmbs)).powi(2);
    // Feedback through the resistances, which the noise voltage of each enters, too.
    let slopes = gm + gds + gmbs;
    (channel + slopes * slopes * rs + gds * gds * rd) / (1.0 + slopes * rs + gds * rd).powi(2)
}

/// The circuit of the next two tests: noise of the current into the drain.
fn drain_noise(model: &str, change: &str, [vds, vgs, vbs]: [f64; 3], size: &str) -> Run {
    // A supply at each terminal; with `vds` below zero source and drain exchange their roles.
    run(&format!(
        "current\n{}vd d 0 {vds} ac 1\nvg g 0 {vgs}\nvb b 0 {vbs}\nm1 d g 0 b {model} {size}\nh1 out 0 vd 1\n{SAVE}\
         .options reltol=1e-9\n.op\n.noise v(out) vd lin 1 1k 1k\n.end\n",
        models(change)
    ))
}

const BIASES: [(&str, [f64; 3]); 8] = [
    ("low", [0.9, 0.8, 0.0]),
    ("low", [1.8, 1.8, -0.5]),
    ("low", [0.1, 1.2, 0.0]),
    ("low", [0.9, 0.35, 0.0]),
    ("high", [2.5, 1.5, 0.0]),
    ("high", [5.0, 5.0, 0.0]),
    ("high", [0.2, 5.0, -1.0]),
    ("plow", [-0.9, -0.8, 0.0]),
];

/// The same with drain and source exchanged: all voltages seen from the other end.
fn exchanged([vds, vgs, vbs]: [f64; 3]) -> [f64; 3] {
    [-vds, vgs - vds, vbs - vds]
}

#[test]
fn with_current_the_noise_is_the_manuals() {
    for (model, v) in BIASES {
        let (noise, field) = if model == "high" { ([0.794, 7.5e6], [1e5, 0.031]) } else { ([0.94, 2.5e7], [9e4, 0.03]) };
        for (size, change, ends) in [
            ("w=5u l=0.5u", "", [1e-3, 1e-3]),
            ("w=12u l=0.5u nf=3 m=2", "", [0.5e-3, 0.5e-3]),
            ("w=5u l=0.5u nrd=2 nrs=4", "rsh=20", [40.0, 80.0]),
            // The code is that of version 4.6.
            ("w=5u l=0.5u nrd=2 nrs=4", "rsh=20 version=4.62", [40.0, 80.0]),
        ] {
            for (v, ends) in [(v, ends), (exchanged(v), [ends[1], ends[0]])] {
                let run = drain_noise(model, change, v, size);
                let got = value(&run, "onoise_spectrum").powi(2) / (4.0 * KT);
                close(got, by_the_manual(&run, noise, field, ends), 1e-5, &format!("{model} at {v:?}, {size} {change}"));
            }
        }
    }
}

/// `rnoib` says how much of the noise lies in series with the source. With gate and body held by
/// ideal sources that makes no difference to the current.
#[test]
fn the_part_in_series_with_the_source_is_not_seen_at_the_drain() {
    for (model, v) in BIASES {
        for size in ["w=5u l=0.5u nrd=2 nrs=4", "w=12u l=0.5u nf=3 m=2"] {
            for v in [v, exchanged(v)] {
                let noise = |rnoib: f64| value(&drain_noise(model, &format!("rsh=20 rnoib={rnoib}"), v, size), "onoise_spectrum");
                let without = noise(0.0);
                for rnoib in [0.26, 0.5, 2.0] {
                    close(noise(rnoib), without, 1e-6, &format!("{model} at {v:?}, {size}, rnoib={rnoib}"));
                }
            }
        }
    }
}

/// But it is there: it moves the source against the gate, and the capacitance between them makes
/// a noise current of it, the one that a channel induces in the gate. Its voltage is
/// `4 k T theta^2 Vdseff/Ids` (equation 9.2.3), its way to the gate that of a voltage at the
/// source. Between saturation and a channel without current it falls with `Vds/Vdsat`.
#[test]
fn the_channel_induces_noise_in_the_gate() {
    for (vds, vgs) in [(1.5, 0.45), (1.5, 0.6), (1.5, 0.8), (1.5, 1.2), (0.2, 1.8), (0.05, 1.2), (0.02, 0.8)] {
        let run = run(&format!(
            "gate\n{}vd d 0 {vds}\nvg g 0 {vgs}\nvs s 0 0 ac 1\nm1 d g s 0 low w=5u l=0.5u\nh1 out 0 vg 1\n{SAVE}\
             .options reltol=1e-9\n.op\n.ac lin 1 100meg 100meg\n.noise v(out) vs lin 1 100meg 100meg\n.end\n",
            models("")
        ));
        let current = run.plots[1].signal("i(vg)").unwrap();
        // Below threshold it goes away with the charge of the channel.
        let theta = 0.26 * (op(&run, "vgsteff") / (2.0 * KT / 1.6021766208e-19)).min(1.0);
        let vdsat = op(&run, "vdsat");
        assert!(vds > 1.2 * vdsat || vds < 0.8 * vdsat, "{vdsat} V");
        let theta = theta * (vds / vdsat).min(1.0);
        let voltage = 4.0 * KT * theta * theta * op(&run, "vdseff") / op(&run, "id");
        let want = (voltage * (current[0].powi(2) + current[1].powi(2))).sqrt();
        close(value(&run, "onoise_spectrum"), want, 2e-3, &format!("{vgs} V at the gate, {vds} V at the drain"));
    }
}

/// The closed switches of the real kit, fully on. Their cards make 0.95 to 0.99 of `4 k T` times
/// the conductance, for the reason above, and the noise voltage goes with the root of it.
#[test]
fn closed_switches_of_the_sky130_kit() {
    let Some(library) = tools::sky130("closed_switches_of_the_sky130_kit") else { return };
    let all = (KT / 1e-12).sqrt();
    for (device, vgs, size) in [
        ("nfet_g5v0d10v5", 5.0, "w=1 l=0.5"),
        ("nfet_g5v0d10v5", 3.3, "w=1 l=0.5"),
        ("nfet_g5v0d10v5", 1.8, "w=1 l=0.5"),
        ("nfet_01v8", 1.8, "w=1 l=0.15"),
        ("nfet_01v8_lvt", 1.8, "w=5 l=0.15 nf=2"),
        ("pfet_01v8", -1.8, "w=1 l=0.15 mult=2"),
        ("pfet_g5v0d10v5", -5.0, "w=5 l=0.5"),
    ] {
        for nodes in ["out g in 0", "in g out 0"] {
            let run = run(&format!(
                "switch\n.lib \"{}\" tt\nvg g 0 {vgs}\nvin in 0 0 ac 1\nx1 {nodes} sky130_fd_pr__{device} {size}\nc1 out 0 1p\n\
                 .noise v(out) vin dec 10 1 1e11\n.end\n",
                library.display()
            ));
            let share = value(&run, "v(onoise_total)") / all;
            assert!((0.97..1.0).contains(&share), "{device} {size} at {vgs} V, {nodes}: {share:.4} of sqrt(kT/C)");
        }
    }
}
