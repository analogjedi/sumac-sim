/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! ngspice's power MOSFET, from the netlist to the result: closed forms worked out here, slopes, what
//! is refused and in which words. The comparison with ngspice is `tests/kit/kit.py --kit classic`, and
//! points of it that need no ngspice are in `mos1.rs`, `classic_points`.

use sumac::{Design, LoadOptions, Plot, Run};
use sumac_device::testing::{check_batch, check_bend, Checks};
use std::path::Path;

/// The constants of ngspice 47, which the results are compared with.
const Q: f64 = 1.6021766208e-19;
const K: f64 = 1.38064852e-23;

fn design(deck: &str) -> Result<Design, String> {
    Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).map_err(|e| e.to_string())
}

fn run(deck: &str) -> Run {
    let run = design(deck).unwrap_or_else(|e| panic!("{e}\n{deck}")).run().unwrap_or_else(|e| panic!("{e}\n{deck}"));
    assert!(run.error().is_none(), "{:?} in\n{deck}", run.error());
    run
}

/// What stops this netlist, and whatever else is said before.
fn stopped(deck: &str) -> String {
    match design(deck) {
        Err(e) => e,
        Ok(d) => match d.run() {
            Err(e) => e.to_string(),
            Ok(run) => run.error().unwrap_or_else(|| panic!("nothing stops\n{deck}")).to_string(),
        },
    }
}

/// The first value of a signal in the last plot that has it.
fn value(run: &Run, signal: &str) -> f64 {
    let has = |p: &&Plot| p.signal(signal).is_some();
    run.plots.iter().rev().find(has).unwrap_or_else(|| panic!("no {signal}")).signal(signal).unwrap()[0]
}

fn close(got: f64, want: f64, part: f64, what: &str) {
    assert!((got - want).abs() <= part * want.abs(), "{what}: {got:e} instead of {want:e}, {:.1e} off", (got / want - 1.0).abs());
}

/// A transistor between three sources, with `more` behind it.
fn biased(card: &str, line: &str, [vd, vg, vs]: [f64; 3], more: &str) -> String {
    format!(
        "one transistor\n.model x vdmos {card}\nvd d 0 {vd}\nvg g 0 {vg}\nvs s 0 {vs}\nm1 d g s x {line}\n\
         .options gmin=1e-18\n{more}\n.end\n"
    )
}

/// The card with all signs of its voltages changed.
fn mirrored(card: &str) -> String {
    format!("pchan {}", card.replace("vto=", "vto=-"))
}

/// The square law with round numbers, far enough above the threshold that the weak inversion is 1e-17
/// of the voltage: 40 times `ksubthres` for 1 V.
#[test]
fn vdmos_closed_forms() {
    let card = "vto=3 kp=8 lambda=0.05 theta=0.25 mtriode=2 ksubthres=0.025 is=0";
    for ([vd, vg, vs], id) in [
        // Saturation: 8 (1 + 0.05 vds) / (1 + 0.25 vgst) vgst^2 / 2.
        ([4.0, 7.0, 0.0], 8.0 * 1.2 / 2.0 * 8.0),
        ([20.0, 5.0, 0.0], 8.0 * 2.0 / 1.5 * 2.0),
        // As a switch, with twice the voltage along it: 8 (1 + 0.05 vds) / (1 + 0.25 vgst) 2 vds (vgst - vds).
        ([1.0, 7.0, 0.0], 8.0 * 1.05 / 2.0 * 2.0 * 3.0),
        ([0.5, 5.0, 0.0], 8.0 * 1.025 / 1.5 * 1.0 * 1.5),
        // Drain and source change their roles: the same current backwards.
        ([-1.0, 6.0, 0.0], -8.0 * 1.05 / 2.0 * 2.0 * 3.0),
        ([0.0, 7.0, 1.0], -8.0 * 1.05 / 2.0 * 2.0 * 3.0),
    ] {
        let found = |card: &str, sign: f64| {
            value(&run(&biased(card, "", [vd, vg, vs].map(|v| v * sign), ".save @m1[id] i(vd)\n.op")), "@m1[id]")
        };
        let what = format!("{vd} {vg} {vs}");
        let (n, p) = (found(card, 1.0), found(&mirrored(card), -1.0));
        close(n, id, 1e-12, &what);
        assert_eq!(n, p, "{what}: a p-channel is the same with all signs changed");
    }
    // Far below the threshold every 2.3 / 2 times `ksubthres` are a factor of ten.
    let id = |vg: f64| value(&run(&biased("vto=3 ksubthres=0.1 subshift=0.2 is=0", "", [5.0, vg, 0.0], ".save @m1[id]\n.op")), "@m1[id]");
    close(id(1.4), 10.0 * (0.1 * (-18.0f64).exp()).powi(2), 1e-7, "below the threshold");
    // No overflow far above it either, where ngspice's own formula ends at 709 times `ksubthres`.
    close(id(103.2), 20.0 * 5.0 * (100.0 - 2.5), 1e-12, "far above");
}

/// What the capacitances are at some voltages, by the formulas of the model.
#[test]
fn vdmos_capacitances() {
    let caps = |vgd: f64| {
        let deck = biased("cgs=3n cgdmin=10p cgdmax=1n a=0.5", "m=2", [2.0, 2.0 + vgd, 0.0], ".save @m1[cgs] @m1[cgd]\n.op");
        let run = run(&deck);
        (value(&run, "@m1[cgs]"), value(&run, "@m1[cgd]"))
    };
    let s = (1e-9 - 10e-12) / (1.0 + std::f64::consts::FRAC_PI_2);
    let y = 1e-9 - s;
    for (vgd, cgd) in [
        (0.0, y),
        (3.0, s * 1.5f64.tanh() + y),
        (1e-3, s * 0.5e-3f64.tanh() + y),
        (-1e-3, s * (-0.5e-3f64).atan() + y),
        (-10.0, s * (-5.0f64).atan() + y),
        (50.0, 1e-9),
    ] {
        close(caps(vgd).0, 6e-9, 1e-12, "cgs");
        close(caps(vgd).1, 2.0 * cgd, 1e-12, &format!("cgd at {vgd} V"));
    }
    // Its limit far below 0 V is `cgdmin`.
    close(caps(-1e6).1, 20e-12, 2e-4, "cgd at -1 MV");
}

const FULL: &str = "vto=3.2 kp=15 lambda=0.01 theta=0.05 mtriode=1.3 subshift=0.05 ksubthres=0.12 rd=30m rs=10m rg=2 rb=20m rds=1meg \
                    bv=40 ibv=1m nbv=2 is=1p n=1.1 tt=40n cjo=0.8n vj=0.7 m=0.4 fc=0.45 cgdmin=20p cgdmax=1.1n a=0.6 cgs=1.2n";

/// The derivatives are those of the values in every region and at its borders.
#[test]
fn vdmos_slopes() {
    let bare = FULL.replace("rd=30m rs=10m rg=2 rb=20m rds=1meg ", "");
    for card in [FULL.to_string(), bare, format!("{FULL} rq=0.2 vq=10")] {
        for sign in [1.0, -1.0] {
            let card = if sign < 0.0 { mirrored(&card) } else { card.clone() };
            let circuit = design(&biased(&card, "m=2", [0.0; 3], ".op")).unwrap();
            let sys = sumac_device::lower(&circuit.circuit().unwrap(), &sumac_models::builders()).unwrap();
            let b = &**sys.batches.iter().find(|b| !b.internal_names().is_empty()).unwrap();
            assert!(!b.counts_along());
            let at = |vd: f64, vg: f64, drop: f64| {
                let mut x = vec![0.0; sys.len()];
                for (u, x) in x.iter_mut().enumerate().skip(1) {
                    // The source is not at 0 V, where numbers are special. The outer drain is `drop` above the inner.
                    *x = sign * match sys.name(u as u32) {
                        "d" => vd + drop,
                        "m1#drain" => vd,
                        "g" | "m1#gate" => vg,
                        _ => 0.0,
                    } + 0.125;
                }
                x
            };
            for vg in [-5.0, 0.0, 2.0, 2.97, 3.1999, 3.2001, 3.3, 5.0, 12.0] {
                for vd in [0.0, 1e-3, -1e-3, 0.04, 0.3, 1.4, 5.0, 30.0, 39.9, 40.5, -0.02, -0.05, -0.3, -0.7] {
                    if vd == 0.0 && vg < 5.0 {
                        // The current bends the other way beyond 0 V, and with little channel within microvolts.
                        continue;
                    }
                    for drop in [0.0, 0.1, -0.1] {
                        let what = format!("{card} {vd} {vg} {drop}");
                        check_batch(b, &at(vd, vg, drop), 1e-12, &Checks::default()).unwrap_or_else(|e| panic!("{what}: {e}"));
                    }
                }
                // Where gate and drain meet, the two halves of the capacitance do.
                for side in [-1e-3, -1e-6, 0.0, 1e-6, 1e-3] {
                    check_batch(b, &at(vg + side, vg, 0.05), 1e-12, &Checks::default()).unwrap_or_else(|e| panic!("{vg} {side}: {e}"));
                }
            }
            for (vd, vg) in [(5.0, 2.0), (5.0, 3.2), (0.1, 10.0), (20.0, 5.0), (-0.6, 0.0), (40.1, 0.0)] {
                check_bend(b, &at(vd, vg, 0.02), 1e-12).unwrap_or_else(|e| panic!("{card} {vd} {vg}: {e}"));
            }
        }
    }
}

/// Three transistors in parallel are one with `m` = 3, in everything: also in breakdown and in noise.
#[test]
fn vdmos_m() {
    for card in [format!("{FULL} kf=1e-20 af=1.3"), format!("{FULL} rq=0.2 vq=10 kf=1e-20 af=1.3")] {
        for (vd, vg) in [(5.0, 4.5), (39.95, 0.0), (0.2, 10.0), (-0.7, 0.0)] {
            let all = |line: &str, others: &str| {
                let more = format!("{others}\n.options reltol=1e-9 gmin=1e-9\n.op\n.ac lin 1 1meg 1meg\n.noise v(d) vg lin 1 1k 1k");
                let deck = biased(&card, line, [vd, vg, 0.0], &more)
                    .replace(&format!("vd d 0 {vd}"), &format!("rd dd d 1m\nvd dd 0 {vd} ac 1"))
                    .replace(&format!("vg g 0 {vg}"), &format!("vg g 0 {vg} ac 0.5"));
                let run = run(&deck);
                let mut all: Vec<f64> = ["i(vd)", "i(vg)", "i(vs)", "onoise_spectrum"].map(|v| value(&run, v)).to_vec();
                all.extend(["i(vd)", "i(vs)"].map(|v| run.plots[0].signal(v).unwrap()[0]));
                all
            };
            let (one, three) = (all("m=3", ""), all("", "m2 d g s x\nm3 d g s x"));
            for (a, b) in one.iter().zip(&three) {
                assert!((a - b).abs() <= 1e-9 * b.abs() + 1e-15, "{vd} {vg}: {a:e} and {b:e}");
            }
        }
    }
}

/// A switch leaves `sqrt(kT/C)` on a capacitor, with the noise of its channel and of its resistances.
#[test]
fn vdmos_closed_switch_noise() {
    for card in ["vto=3 is=1e-20 cgs=0 cgdmin=0 cgdmax=0 cjo=0", "vto=3 is=1e-20 cgs=0 cgdmin=0 cgdmax=0 cjo=0 rd=50m rs=20m rq=0.1 vq=10"] {
        let run = run(&format!(
            "closed\n.model x vdmos {card}\nvin in 0 1\nvg g 0 9\nm1 out g in x\nc1 out 0 1n\n.options gmin=1e-18\n\
             .noise v(out) vin dec 20 1 1e14\n.end\n"
        ));
        close(value(&run, "v(onoise_total)"), (K * 300.15 / 1e-9f64).sqrt(), 5e-3, card);
    }
}

/// The body diode with `rb`, and the breakdown, against the laws themselves.
#[test]
fn vdmos_body_diode() {
    let vt = K * 300.15 / Q;
    let id = |vd: f64| value(&run(&biased("is=2p n=1.2 rb=50m bv=30 ibv=1m nbv=2", "", [vd, 0.0, 0.0], ".save i(vd)\n.op")), "i(vd)");
    let forward = id(-0.9);
    close(1.2 * vt * (forward / 2e-12 + 1.0).ln() + 0.05 * forward, 0.9, 1e-6, "forward");
    close(id(30.0), -1e-3, 0.01, "ibv at bv");
    let beyond = -id(30.5);
    close((beyond / 1e-3).ln() * 2.0 * vt + 0.05 * beyond, 0.5, 1e-3, "breakdown");
}

/// The words of every refusal, and that nothing else passes in silence.
#[test]
fn vdmos_refusals_by_name() {
    let card = |text: &str| biased(text, "", [1.0; 3], ".op");
    for (text, message) in [
        ("kp=0", "kp is 0 A/V^2; it must be positive"),
        ("theta=-1", "theta is -1 1/V; it must not be negative"),
        ("rd=-1", "rd is -1 ohm; it must not be negative"),
        ("mtriode=0", "mtriode is 0; it must be positive"),
        ("ksubthres=0", "ksubthres is 0 V; it must be positive"),
        ("ksubthres=0.1 tksubthres1=-0.1 tnom=-3", "ksubthres, 0.1 V, becomes -0.2 V at 27 Celsius; it must be positive"),
        ("rs=1m trs1=-0.1 tnom=-3", "rs, 0.001 ohm, becomes -0.002 ohm at 27 Celsius; it must be positive"),
        ("n=0", "n is 0; it must be positive"),
        ("nbv=0", "nbv is 0; it must be positive"),
        ("bv=0", "bv is 0 V; it must not be 0"),
        ("eg=0.05", "eg is 0.05 eV; it must be at least 0.1"),
        ("m=1", "m is 1; it must be from 0 to 2, and not within 0.001 of 1"),
        ("fc=0.99", "fc is 0.99; it must be from 0 to 0.95"),
        ("a=-1", "a is -1 1/V; it must not be negative"),
        ("cgdmin=2n cgdmax=1n", "cgdmax is 1e-09 F; it must not be below cgdmin, 2e-09 F"),
        ("rd=1 rq=1 vq=0", "vq is 0 V; it must not be 0"),
        ("tnom=-300", "tnom is -300 Celsius"),
    ] {
        assert_eq!(stopped(&card(text)), format!("m1: model 'x': {message}"), "{text}");
    }
    let unsupported = stopped(&card("vp=1"));
    assert!(unsupported.contains("'vp'") && unsupported.contains("soft recovery of the body diode"), "{unsupported}");
    let unknown = stopped(&card("gamma=1"));
    assert!(unknown.contains("'gamma'"), "{unknown}");

    let thermal = "self-heating of a VDMOS (the flag 'thermal' and the nodes of junction and case) is not supported";
    let line = |m1: &str| stopped(&format!("a\n.model x vdmos\n.model nm nmos\nv1 d 0 1\nr1 tj 0 1\nr2 tc 0 1\n{m1}\n.op\n.end\n"));
    for (m1, message) in [
        ("m1 d d 0 tj tc x thermal", thermal),
        ("m1 d d 0 tj tc x", thermal),
        ("m1 d d 0 x thermal", thermal),
        ("m1 d d 0 x w=1u", "has no parameter 'w'"),
        ("m1 d d 0 x l=1u", "has no parameter 'l'"),
        ("m1 d d 0 x oof", "oof"),
        // The other MOSFETs have a body.
        ("m1 d d 0 nm", "needs a drain, a gate, a source, a bulk and a model"),
    ] {
        let said = line(m1);
        assert!(said.contains("m1") && said.contains(message), "{m1}: {said}");
    }
}

#[test]
fn vdmos_what_is_read_and_not_used_is_said() {
    for (card, warnings) in [
        ("mfg=acme vds=100 ron=10m qg=20n nchan", vec![]),
        ("phi=0.7", vec!["model 'x': 'phi' is read and has no effect, as in ngspice"]),
        ("vds_max=60 id_max=3", vec!["model 'x': 'vds_max' is read and not checked", "model 'x': 'id_max' is read and not checked"]),
        ("rthjc=0.4", vec!["model 'x': 'rthjc' is read and not used: there is no self-heating"]),
        ("rd=1 rq=1", vec!["model 'x': quasi-saturation needs both rq and vq; it is off, as in ngspice"]),
        ("rq=1 vq=10", vec!["model 'x': quasi-saturation needs a drain resistance rd; it is off, as in ngspice"]),
    ] {
        let said: Vec<String> = run(&biased(card, "", [1.0; 3], ".op")).warnings.iter().map(|w| w.to_string()).collect();
        assert_eq!(said, warnings, "{card}");
    }
    // LTspice's words for weak inversion change nothing, whatever they say, 1 V below the threshold.
    let below = |words: &str| {
        let card = format!("vto=3 kp=5 rd=10m rs=5m lambda=0.01 is=1e-12 {words}");
        let run = run(&biased(&card, "", [10.0, 2.0, 0.0], ".op"));
        (value(&run, "i(vd)"), run.warnings.iter().map(|w| w.to_string()).collect::<Vec<String>>())
    };
    let not_used =
        |n: &str| format!("model 'x': '{n}' is LTspice's and is not used, as in ngspice: weak inversion follows ksubthres and subshift");
    let (current, quiet) = below("");
    assert!(current < 0.0 && quiet.is_empty(), "{current:e}, {quiet:?}");
    assert_eq!(below("subthres=10 subslope=-1"), (current, vec![not_used("subthres"), not_used("subslope")]));
}

/// A fourth node would be the body. Such a transistor has it at its source, so nothing is connected
/// there, and that is said where it is not the source.
#[test]
fn vdmos_a_fourth_node() {
    let deck = |line: &str| format!("a\n.model x vdmos rd=0.1\nv1 d 0 5\nvg g 0 4\nvb b 0 -3\nm1 d g 0 {line}\n.save @m1[id] i(v1) i(vb)\n.op\n.end\n");
    let three = run(&deck("x"));
    for (line, warnings) in [
        ("0 x", vec![]),
        ("b x off", vec!["test.cir:6: 'm1' is a VDMOS, whose body is at its source: 'b' is not connected to it, as in ngspice"]),
    ] {
        let four = run(&deck(line));
        let said: Vec<String> = four.warnings.iter().map(|w| w.to_string()).collect();
        assert_eq!(said, warnings);
        assert!((value(&four, "i(v1)") / value(&three, "i(v1)") - 1.0).abs() < 1e-6);
        assert_eq!(value(&four, "i(vb)"), 0.0);
    }
}

/// Both words for the type, and all names of a parameter.
#[test]
fn vdmos_names() {
    let id = |deck: &str| value(&run(deck), "@m1[id]");
    let more = ".save @m1[id]\n.op";
    let down = biased("pchan vto=-3 kp=5", "", [-5.0, -5.0, 0.0], more);
    close(id(&down), 10.0, 1e-9, "pchan");
    assert_eq!(id(&down.replace("vdmos pchan", "vdmosp")), id(&down));
    // Without a threshold a p-channel has -3 V.
    assert_eq!(id(&down.replace("vto=-3", "")), id(&down));
    let up = biased("vto=2 tcvth=-10m mu=-1", "dtemp=30", [5.0, 5.0, 0.0], more);
    close(id(&up), 10.0 * 300.15 / 330.15 * 3.3f64.powi(2), 1e-9, "warm");
    for other in [up.replace("vto=", "vth0="), up.replace("tcvth", "vtotc"), up.replace("mu=", "bex="), up.replace("x vdmos", "x vdmosn")] {
        assert_eq!(id(&other), id(&up), "{other}");
    }
}

/// The charge that has gone into the gate is that of its two capacitances at every row, and nothing is
/// left after a cycle.
#[test]
fn vdmos_gate_charge() {
    let (cgs, low, high, a) = (1.5e-9, 30e-12, 1.8e-9, 0.4);
    let run = run(&format!(
        "gate charge\n.model x vdmos vto=3.5 kp=30 cgs={cgs} cgdmin={low} cgdmax={high} a={a}\nvd dd 0 50\nrl dd d 10\n\
         i1 0 g pwl(0 0 1n 1m)\nrg g 0 1e12\nm1 d g 0 x\n.tran 10n 40u\n.end\n"
    ));
    let s = (high - low) / (1.0 + std::f64::consts::FRAC_PI_2);
    let y = high - s;
    let qgd = |v: f64| {
        let u = a * v;
        y * v + s / a * if v > 0.0 { u.cosh().ln() } else { u * u.atan() - (u * u).ln_1p() / 2.0 }
    };
    let plot = run.plots.last().unwrap();
    let [time, vg, vd] = ["time", "v(g)", "v(d)"].map(|n| plot.signal(n).unwrap());
    let charge = |k: usize| cgs * vg[k] + qgd(vg[k] - vd[k]);
    let end = charge(time.len() - 1) - charge(0);
    let mut worst = 0.0f64;
    for k in 1..time.len() {
        let given = if time[k] < 1e-9 { 0.5e-3 * time[k] * time[k] / 1e-9 } else { 1e-3 * (time[k] - 0.5e-9) };
        worst = worst.max((charge(k) - charge(0) - given).abs() / end);
    }
    println!("the largest difference is {worst:e} of {end:e} C, {} rows, the gate ends at {} V", time.len(), vg[time.len() - 1]);
    assert!(worst < 1e-6, "{worst:e}");
}
