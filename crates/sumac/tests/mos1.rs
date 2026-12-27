/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! MOSFET level 1, from the netlist to the result: closed forms worked out here, what is refused and
//! in which words, and what a transistor does that is off. The comparison with ngspice is
//! `tests/kit/kit.py --kit classic`; `classic_points` has points of it that need no ngspice.

use sumac::{Control, Design, LoadOptions, Mark, Plot, Rules, Run};
use sumac_device::testing::{check_batch, check_batch_from, check_bend, Checks};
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

/// A transistor between four sources, with `more` on its line.
fn biased(card: &str, line: &str, [vd, vg, vs, vb]: [f64; 4], more: &str) -> String {
    format!(
        "one transistor\n.model n {card}\nvd d 0 {vd}\nvg g 0 {vg}\nvs s 0 {vs}\nvb b 0 {vb}\nm1 d g s b n {line}\n\
         .options gmin=1e-18\n{more}\n.end\n"
    )
}

/// `beta (1 + lambda vds) f`, worked out by hand for a card of round numbers: `beta` = 1e-3 A/V^2, a
/// threshold of 0.6 V + 0.5 (sqrt(0.64 - vbs) - 0.8), `lambda` = 0.05.
#[test]
fn mos1_closed_forms() {
    let card = "nmos level=1 vto=0.6 kp=1e-4 gamma=0.5 phi=0.64 lambda=0.05 is=0";
    for ([vd, vg, vs, vb], id) in [
        // Saturation: 1e-3 (1 + 0.05 vds) vgst^2 / 2.
        ([2.0, 1.6, 0.0, 0.0], 5.5e-4),
        ([4.0, 2.6, 0.0, 0.0], 2.4e-3),
        // The body at -0.36 V raises the threshold by 0.5 (1 - 0.8) = 0.1 V, at -0.8 V by 0.2 V.
        ([2.0, 1.7, 0.0, -0.36], 5.5e-4),
        ([2.0, 1.8, 0.0, -0.8], 5.5e-4),
        // At +0.16 V it follows the tangent: 0.8 - 0.16/1.6 = 0.7, the threshold is 0.55 V.
        ([2.0, 1.55, 0.0, 0.16], 5.5e-4),
        // Beyond 1.28 V nothing is left of the root: 0.6 - 0.4 V.
        ([2.0, 1.2, 0.0, 1.5], 5.5e-4),
        // Along the straight part: 1e-3 (1 + 0.05 vds) vds (vgst - vds/2).
        ([0.5, 1.6, 0.0, 0.0], 3.84375e-4),
        ([1.0, 2.6, 0.0, 0.0], 1.575e-3),
        // Where the two meet.
        ([1.0, 1.6, 0.0, 0.0], 5.25e-4),
        // Drain and source change their roles.
        ([-1.0, 0.6, 1.0, -1.0], -5.5e-4),
        // Nothing at the threshold and below.
        ([2.0, 0.6, 0.0, 0.0], 0.0),
        ([2.0, -3.0, 0.0, 0.0], 0.0),
    ] {
        let found = |card: &str, sign: f64| {
            let deck = biased(card, "w=10u l=1u", [vd, vg, vs, vb].map(|v| v * sign), ".save @m1[id] i(vd)\n.op");
            // What the junctions pass by `gmin` is no part of it.
            value(&run(&deck), "@m1[id]")
        };
        let what = format!("{vd} {vg} {vs} {vb}");
        let (n, p) = (found(card, 1.0), found(&card.replace("nmos", "pmos").replace("vto=", "vto=-"), -1.0));
        assert!((n - id).abs() <= 1e-12 * id.abs() + 1e-17, "{what}: {n:e} A instead of {id:e} A");
        assert_eq!(n, p, "{what}: a PMOS is the same with all signs changed");
    }
}

/// What a card has computed that gives the doping, by the formulas of ngspice's manual with numbers
/// put in here, at 27 and at 100 Celsius.
#[test]
fn mos1_computed_parameters() {
    let oxide = 3.9 * 8.854214871e-12 / 20e-9;
    let gap = |t: f64| 1.16 - 7.02e-4 * t * t / (t + 1108.0);
    let (nominal, vt) = (300.15, K * 300.15 / Q);
    let phi = 2.0 * vt * (1e16f64 * 1e6 / 1.45e16).ln();
    let gamma = (2.0 * 11.7 * 8.854214871e-12 * Q * 1e22).sqrt() / oxide;
    for (kind, sign) in [("nmos", 1.0), ("pmos", -1.0)] {
        for tpg in [1.0, 0.0, -1.0] {
            let gate = if tpg == 0.0 { 3.2 } else { 3.25 + 0.5 * gap(nominal) * (1.0 - sign * tpg) };
            let flat = gate - (3.25 + 0.5 * gap(nominal) + 0.5 * sign * phi) - 5e10 * 1e4 * Q / oxide;
            let vto = sign * flat + gamma * phi.sqrt() + phi;
            let kp = 500.0 * oxide * 1e-4;
            for celsius in [27.0, 100.0] {
                let t = celsius + 273.15;
                // The potential of an intrinsic step, as SPICE has it.
                let shift = |t: f64| {
                    let arg = 1.1150877 / (2.0 * K * 300.15) - gap(t) / (2.0 * K * t);
                    -2.0 * K * t / Q * (1.5 * (t / 300.15).ln() + Q * arg)
                };
                let phi_t = t / 300.15 * (phi - shift(nominal)) + shift(t);
                let von = vto - gamma * phi.sqrt() + 0.5 * sign * (gap(nominal) - gap(t)) + 0.5 * (phi_t - phi) + gamma * phi_t.sqrt();
                let card = format!("{kind} tox=20n nsub=1e16 nss=5e10 tpg={tpg} u0=500 ld=0.1u is=0");
                let bias = [3.0, von + 1.0, 0.0, 0.0].map(|v| v * sign);
                let deck = biased(&card, "w=10u l=1.2u", bias, &format!(".temp {celsius}\n.save @m1[id] @m1[von] @m1[cgs]\n.op"));
                let run = run(&deck);
                let what = format!("{kind} tpg={tpg} at {celsius}");
                close(value(&run, "@m1[von]"), sign * von, 1e-12, &what);
                let beta = kp / (t / nominal).powf(1.5) * 10.0;
                // The gate stands 1 V above the threshold, up to the last digits of the threshold.
                close(value(&run, "@m1[id]"), beta / 2.0, 1e-12, &what);
                close(value(&run, "@m1[cgs]"), oxide * 1e-6 * 10e-6 * 2.0 / 3.0, 1e-12, &what);
            }
        }
    }
}

const FULL: &str = "level=1 vto=0.7 kp=5e-5 gamma=0.4 phi=0.65 lambda=0.02 rd=20 rs=30 tox=20n ld=0.1u cgso=3e-10 cgdo=2e-10 \
                    cgbo=1e-10 cj=3e-4 cjsw=2e-10 mj=0.45 mjsw=0.33 pb=0.85 fc=0.6 js=1e-4";
/// What PSpice adds to a card.
const PSPICE: &str = "rg=200 rb=300 rds=50k n=1.2 tt=2n jssw=1e-10 pbsw=0.7";
const LINE: &str = "w=10u l=1.2u ad=20p as=25p pd=24u ps=26u";

/// The derivatives are those of the values in every region and at its borders, also where the
/// charges are counted from another point.
#[test]
fn mos1_slopes() {
    for kind in ["nmos", "pmos"] {
        for card in [FULL.to_string(), FULL.replace("rd=20 rs=30 ", ""), FULL.replace("tox=20n ", ""), format!("{FULL} {PSPICE}")] {
            let sign = if kind == "nmos" { 1.0 } else { -1.0 };
            let card = if sign < 0.0 { card.replace("vto=", "vto=-") } else { card };
            let circuit = design(&biased(&format!("{kind} {card}"), LINE, [0.0; 4], ".op")).unwrap();
            let sys = sumac_device::lower(&circuit.circuit().unwrap(), &sumac_models::builders()).unwrap();
            let b = &**sys.batches.iter().find(|b| !b.internal_names().is_empty()).unwrap();
            assert_eq!(b.counts_along(), card.contains("tox"));
            let node = |name: &str| (0..sys.len() as u32).find(|u| sys.name(*u) == name).map(|u| u as usize);
            let at = |vd: f64, vg: f64, vb: f64| {
                let mut x = vec![0.0; sys.len()];
                for (name, v) in [("d", vd), ("m1#drain", vd), ("g", vg), ("m1#gate", vg), ("b", vb), ("m1#body", vb)] {
                    if let Some(u) = node(name) {
                        x[u] = sign * v;
                    }
                }
                // Neither the source nor what lies behind it at 0 V, where numbers are special.
                (1..x.len()).for_each(|u| x[u] += 0.125);
                x
            };
            let von = |vbs: f64| 0.7 + 0.4 * ((0.65f64 - vbs).sqrt() - 0.65f64.sqrt());
            let mut points = Vec::new();
            for vb in [0.0, -1.0, 0.4] {
                let edge = if vb > 0.0 { 0.7 - 0.4 * vb / (2.0 * 0.65f64.sqrt()) } else { von(vb) };
                // Cutoff, with the body bare, depleted and next to a channel; on. At a border itself
                // the slopes of the capacitances jump, so the points are on both sides of it.
                for over in [-2.0, -0.65, -0.5, -0.325, -0.1, 0.0, 0.01, 0.025, 0.3, 1.5] {
                    for side in [-1e-4, 1e-4] {
                        for vd in [0.0, 1e-3, -1e-3, 0.01, 0.0247, 0.0253, 0.3, 1.5, 4.0, -0.02, -0.7] {
                            points.push((vd, edge + over + side, vb));
                        }
                    }
                }
            }
            let mut corners = 0;
            for (k, &(vd, vg, vb)) in points.iter().enumerate() {
                let x = at(vd, vg, vb);
                let checks = Checks::default();
                check_batch(b, &x, 1e-12, &checks).unwrap_or_else(|e| panic!("{kind} {vd} {vg} {vb}: {e}"));
                let away: Vec<f64> = x.iter().enumerate().map(|(u, x)| if u == 0 { 0.0 } else { x + 0.3 * ((u * 7 + k) as f64).cos() }).collect();
                // Where source and drain change their roles, the capacitances have a corner as well.
                if vd == 0.0 {
                    continue;
                }
                // A way over a border is cut into pieces, and where one of them ends on the border there is a
                // corner. The next place has none.
                let from_afar = |x: &[f64]| check_batch_from(b, x, &away, 1e-12, &checks);
                if let Err(e) = from_afar(&x) {
                    corners += 1;
                    from_afar(&at(vd + 1e-3, vg + 2e-3, vb)).unwrap_or_else(|_| panic!("{kind} {vd} {vg} {vb} from afar: {e}"));
                }
            }
            assert!(corners < points.len() / 50, "{corners} of {}", points.len());
            // Away from the places where formulas meet.
            for (vd, vg, vb) in [(2.0, 1.5, -1.0), (0.1, 3.0, -0.5), (2.0, 1.5, 0.45), (3.0, -2.0, 0.0)] {
                check_bend(b, &at(vd, vg, vb), 1e-12).unwrap_or_else(|e| panic!("{kind} {vd} {vg} {vb}: {e}"));
            }
        }
    }
}

/// All currents of the sources and what an AC analysis finds.
fn currents(deck: &str) -> Vec<f64> {
    let run = run(deck);
    let mut all: Vec<f64> = ["vd", "vg", "vs", "vb"].iter().map(|v| value(&run, &format!("i({v})"))).collect();
    all.push(run.plots.iter().find_map(|p| p.signal("onoise_spectrum")).unwrap()[0]);
    all
}

#[test]
fn mos1_m_and_scale() {
    let more = ".options reltol=1e-9\n.op\n.ac lin 1 1meg 1meg\n.noise v(d) vg lin 1 1k 1k";
    let bias = |line: &str, more: &str| {
        let deck = biased(&format!("nmos {FULL} {PSPICE} kf=1e-26"), line, [2.0, 1.5, 0.0, -0.5], more);
        deck.replace("vd d 0 2", "rd dd d 1k\nvd dd 0 2 ac 1").replace("vg g 0 1.5", "vg g 0 1.5 ac 0.5")
    };
    let one = |deck: String| currents(&deck);
    let same = |a: Vec<f64>, b: Vec<f64>, what: &str| {
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().zip(&b) {
            // The last digit of 0.5 V across `rb` is 1e-18 A.
            assert!((a - b).abs() <= 1e-9 * b.abs() + 1e-17, "{what}: {a:e} instead of {b:e}");
        }
    };
    let three = format!("{more}\nm2 d g s b n {LINE}\nm3 d g s b n {LINE}");
    same(one(bias(&format!("{LINE} m=3"), more)), one(bias(LINE, &three)), "m = 3");
    let half = "w=5u l=0.6u ad=5p as=6.25p pd=12u ps=13u";
    same(one(bias(LINE, &format!("{more} \n.options scale=0.5"))), one(bias(half, more)), "scale = 0.5");
}

#[test]
fn mos1_default_level() {
    let deck = |card: &str| {
        let more = ".ac dec 3 1k 1g\n.tran 1n 100n\n.op";
        biased(card, LINE, [2.0, 1.5, 0.0, -0.5], more).replace("vg g 0 1.5", "vg g 0 pulse(0 3 1n 1n 1n 20n 50n)")
    };
    let (with, without) = (run(&deck(&format!("nmos {FULL}"))), run(&deck(&format!("nmos {}", FULL.replace("level=1 ", "")))));
    assert!(with.plots.len() == 3 && with.plots[1].points() > 50);
    for (a, b) in with.plots.iter().zip(&without.plots) {
        assert_eq!(a.columns, b.columns, "{}", a.info.name);
    }
}

/// A switch leaves `sqrt(kT/C)` on a capacitor, whatever its resistance. The formula that ngspice
/// takes by default has no noise at all where `vds` is 0.
#[test]
fn closed_switch_noise() {
    for nlev in ["", "nlev=0", "nlev=3"] {
        let run = run(&format!(
            "closed\n.model n nmos vto=0.7 kp=100u gamma=0.4 phi=0.6 tox=20n is=1e-20 {nlev}\nvin in 0 1\nvg g 0 5\n\
             m1 out g in 0 n w=10u l=1u\nc1 out 0 1p\n.options gmin=1e-18\n.noise v(out) vin dec 20 1 1e14\n.end\n"
        ));
        let right = (K * 300.15 / 1e-12f64).sqrt();
        let found = value(&run, "v(onoise_total)");
        println!("{nlev}: {found:e} V, sqrt(kT/C) = {right:e} V");
        close(found, right, 5e-3, nlev);
    }
}

/// Two transistors that are off between the supplies: their junctions and `gmin` alone say where the
/// node between them lies.
#[test]
fn off_stack() {
    let deck = |is: [&str; 2], gmin: &str| {
        format!(
            "off\n.model n nmos vto=0.7 kp=100u is={}\n.model p pmos vto=-0.7 kp=50u is={}\nvdd vdd 0 5\nvp gp 0 5\n\
             mn out 0 0 0 n w=10u l=1u\nmp out gp vdd vdd p w=20u l=1u\n.options gmin={gmin} reltol=1e-6\n.op\n.end\n",
            is[0], is[1]
        )
    };
    let vt = K * 300.15 / Q;
    let run1 = run(&deck(["1e-14", "3e-14"], "1e-12"));
    // The current of each junction at a level `v` of the node.
    let junction = |is: f64, v: f64| is * ((v / vt).exp() - 1.0) + 1e-12 * v;
    let up = |v: f64| -junction(3e-14, v - 5.0);
    let (mut lo, mut hi) = (0.0, 5.0);
    for _ in 0..200 {
        let v = 0.5 * (lo + hi);
        // What flows in through the p-transistor against what leaves through the other.
        if up(v) > -junction(1e-14, -v) {
            lo = v;
        } else {
            hi = v;
        }
    }
    println!("the level is {lo} V, found {}", value(&run1, "v(out)"));
    assert!((value(&run1, "v(out)") - lo).abs() < 1e-6, "{} instead of {lo}", value(&run1, "v(out)"));
    // Nothing else hangs on the supply but its own junction, which has no voltage.
    close(-value(&run1, "i(vdd)"), up(lo), 1e-9, "the current of the supply");
    // `gmin` alone, without any junction to restrict a step.
    let level = value(&run(&deck(["0", "0"], "1e-12")), "v(out)");
    assert!((level - 2.5).abs() < 1e-6, "{level}");
    let message = stopped(&deck(["0", "0"], "0"));
    println!("{message}");
    assert!(message.contains("at v(out)"), "{message}");
}

/// The words of every refusal, and that nothing else passes in silence.
#[test]
fn refusals_by_name() {
    let known = "There are: level 1, the default (SPICE level 1); level 2 (SPICE level 2); level 3 (SPICE level 3); level 8 or 49 with version 3.2 (BSIM3); \
                 level 14 or 54 with version 4.5 or 4.6 (BSIM4)";
    let card = |card: &str| biased(card, "w=10u l=1u", [1.0; 4], ".op");
    let line = |line: &str| biased("nmos ld=0.1u", line, [1.0; 4], ".op");
    for level in ["4", "5", "6", "9", "10", "44", "68", "72", "73", "103"] {
        assert_eq!(stopped(&card(&format!("nmos level={level}"))), format!("m1: model 'n': no support for MOSFETs of level {level}. {known}"));
    }
    assert_eq!(
        stopped(&card("pmos level=18")),
        format!("m1: model 'n': no support for MOSFETs of level 18. {known}. Level 18 is Xyce's power MOSFET; ngspice's is '.model NAME vdmos'.")
    );
    // A card with a version is one of BSIM that lacks its level, and not the first model of SPICE.
    assert_eq!(
        stopped(&card("nmos version=4.5 tox=4n")),
        format!("m1: model 'n': no support for MOSFETs of level 1 (the default) with version 4.5. {known}")
    );
    for (text, message) in [
        ("nmos wl=1", "model 'n' has an unknown parameter 'wl'"),
        ("nmos phi=0", "model 'n': phi is 0 V; it must be positive"),
        ("nmos nsub=1e10 tox=1e-8", "model 'n': nsub is 1e+10 per cm^3; it must exceed the intrinsic density 1.45e+10"),
        ("nmos tox=-1e-8", "model 'n': tox is -1e-08 m; it must be positive"),
        ("nmos tox=0", "model 'n': tox is 0 m; it must be positive"),
        ("nmos kp=0", "model 'n': kp is 0 A/V^2; it must be positive"),
        ("nmos is=-1e-14", "model 'n': is is -1e-14 A; it must not be negative"),
        ("nmos cj=-1", "model 'n': cj is -1 F/m^2; it must not be negative"),
        ("nmos rsh=-5", "model 'n': rsh is -5 ohm; it must not be negative"),
        ("nmos fc=0.96", "model 'n': fc is 0.96; it must be from 0 to 0.95"),
        ("nmos mj=1", "model 'n': mj is 1; it must be from 0 to 2, and not within 0.001 of 1"),
        ("nmos mjsw=0.9995", "model 'n': mjsw is 0.9995; it must be from 0 to 2, and not within 0.001 of 1"),
        ("nmos mj=2.1", "model 'n': mj is 2.1; it must be from 0 to 2, and not within 0.001 of 1"),
        ("nmos mj=-0.1", "model 'n': mj is -0.1; it must be from 0 to 2, and not within 0.001 of 1"),
        ("nmos pb=0", "model 'n': pb is 0 V; it must be positive"),
        ("nmos tpg=2", "model 'n': tpg is 2; it must be -1, 0 or 1"),
        ("nmos nlev=4", "model 'n': nlev is 4; it must be 0, 1, 2 or 3"),
        ("nmos n=0", "model 'n': n is 0; it must be positive"),
        ("nmos rg=-1", "model 'n': rg is -1 ohm; it must not be negative"),
        ("nmos tt=-1n", "model 'n': tt is -1e-09 s; it must not be negative"),
        ("nmos capop=2", "parameter 'capop' of model 'n': a gate with other capacitances than Meyer's (HSPICE's choice of them) is not supported"),
        ("nmos acm=3", "parameter 'acm' of model 'n': HSPICE's way to compute the areas of the junctions is not supported"),
        ("nmos kf=-1", "model 'n': kf is -1; it must not be negative"),
        ("nmos l=0 ", "model 'n': l is 0 m; it must be positive"),
    ] {
        assert_eq!(stopped(&card(text)), format!("m1: {message}"), "{text}");
    }
    for (text, message) in [
        ("l=0.1u w=1u", "the channel length l - 2 ld is -1e-07 m; it must be positive"),
        ("l=-1u w=1u", "l is -1e-06 m; it must be positive"),
        ("l=1u w=0", "w is 0 m; it must be positive"),
        ("l=1u w=1u ad=-1p", "ad is -1e-12 m^2; it must not be negative"),
        ("l=1u w=1u nrd=-1", "nrd is -1 squares; it must not be negative"),
    ] {
        assert_eq!(stopped(&line(text)), format!("m1: {message}"), "{text}");
    }
    let unknown = stopped(&line("l=1u w=1u sens_l"));
    assert!(unknown.contains("sens_l"), "{unknown}");
    let unknown = stopped(&line("l=1u w=1u sens_l=1"));
    assert!(unknown.contains("'m1' has no parameter 'sens_l'"), "{unknown}");
}

/// Three rules in which nothing else shows whether they are kept.
#[test]
fn rules_of_the_card() {
    let current = |card: &str, line: &str, bias: [f64; 4]| -value(&run(&biased(card, line, bias, ".options gmin=0\n.op")), "i(vd)");
    // `rd=0` and `rs=0` are resistances that are given: `rsh` does not count at that end. With
    // `rs` the current solves `i = beta/2 (vov - rs i)^2`.
    let (beta, vov) = (1e-3, 1.3);
    let through = |rs: f64| {
        let b = beta * rs * vov + 1.0;
        (b - (b * b - (beta * rs * vov).powi(2)).sqrt()) / (beta * rs * rs)
    };
    let sheet = |more: &str| current(&format!("nmos kp=100u vto=0.7 rsh=10 {more}"), "w=10u l=1u", [2.0, 2.0, 0.0, 0.0]);
    close(sheet("rd=0 rs=0"), beta / 2.0 * vov * vov, 1e-9, "none at either end");
    close(sheet("rd=0"), through(10.0), 1e-9, "rsh at the source alone");
    // `js` counts if the line gives both areas, else `is` does.
    for level in 1..=3 {
        let leak = |line: &str| current(&format!("nmos level={level} vto=5 is=1e-14 js=1"), line, [2.0, 0.0, 0.0, 0.0]);
        close(leak("w=10u l=1u ad=1n"), 1e-14, 1e-9, "one area");
        close(leak("w=10u l=1u ad=1n as=1n"), 1e-9, 1e-9, "both areas");
        // No surface potential is left in the heat.
        let deck = biased(&format!("nmos level={level} phi=0.3"), "w=10u l=1u", [1.0; 4], ".temp 200\n.op");
        assert_eq!(stopped(&deck), "m1: model 'n': phi, 0.3 V, becomes -0.279952 V at 200 Celsius; it must be positive");
    }
}

/// Just above the threshold the capacitances of the gate share the channel as if it saturated at 25 mV: here with
/// 10 mV at the drain and the gate 20 mV above the threshold, by the formulas of Meyer with numbers put in.
#[test]
fn the_gate_just_above_the_threshold() {
    let oxide = 3.9 * 8.854214871e-12 / 20e-9 * 10e-6 * 1e-6;
    for level in 1..=3 {
        let card = format!("nmos level={level} vto=0.7 kp=100u tox=20n phi=0.65");
        let run = run(&biased(&card, "w=10u l=1u", [0.01, 0.72, 0.0, 0.0], ".save @m1[cgs] @m1[cgd]\n.op"));
        let share = |part: f64| oxide * 2.0 / 3.0 * (1.0 - part * part);
        close(value(&run, "@m1[cgs]"), share(15.0 / 40.0), 1e-9, "to the source");
        close(value(&run, "@m1[cgd]"), share(25.0 / 40.0), 1e-9, "to the drain");
    }
}

/// A junction that is graded more steeply than 1, as published cards of the 1.2 um processes fit it: the
/// charge that a ramp of its voltage moves is the integral of the capacitance, on both sides of `fc pb`.
#[test]
fn a_grading_above_one() {
    for (level, m) in [(1, 1.067), (2, 1.067), (3, 1.5), (1, 0.998), (1, 1.002)] {
        for bottom in [true, false] {
            let part = if bottom { "cj=1m mj" } else { "cjsw=1m mjsw" };
            let deck = format!(
                "a steep junction\nm1 d 0 0 0 n w=10u l=1u ad=1n pd=1n\n.model n nmos level={level} vto=5 is=0 pb=0.8 {part}={m}\n\
                 vd d 0 pwl(0 0 1u 5 2u 5 3u 0 4u 0 5u -0.6)\n.options gmin=0 reltol=1e-5\n.tran 1n 5u\n\
                 .meas tran up integ i(vd) from=0 to=1u\n.meas tran back integ i(vd) from=2u to=3u\n\
                 .meas tran on integ i(vd) from=4u to=5u\n.end\n"
            );
            let run = design(&deck).unwrap().simulate(&Rules::default(), &mut Control::default()).unwrap();
            let got = |name: &str| run.steps[0].measured.iter().find(|m| m.name == name).unwrap().value.unwrap();
            // 1 pF at 0 V, which is 1 mF/m^2 on 1e-9 m^2.
            let whole = |v: f64| 1e-12 * 0.8 * ((1.0 + v / 0.8).powf(1.0 - m) - 1.0) / (1.0 - m);
            close(-got("up"), whole(5.0), 1e-5, "the charge up to 5 V");
            close(got("back"), whole(5.0), 1e-5, "the charge back to 0 V");
            // Up to 0.4 V, and from there with a straight line.
            let (edge, slope) = (0.5f64.powf(-m), m * 0.5f64.powf(-m) / 0.4);
            let on = -whole(-0.4) + 1e-12 * (edge * 0.2 + slope * 0.02);
            close(got("on"), on, 1e-5, "the charge to 0.6 V forward");
        }
    }
}

/// PSpice's parameters are what a netlist can write in their place: resistors at the gate, the body and along the
/// channel, and diodes for junctions with a slope, a transit time and side walls of their own.
#[test]
fn what_pspice_adds_to_a_card() {
    // Two saturation currents and two depletion layers for each junction. The rest of the card has none.
    let area = |of: f64| format!("is={} cjo={} vj=0.85 m=0.45", 1e-4 * of, 3e-4 * of);
    let side = |of: f64| format!("is={} cjo={} vj=0.7 m=0.33", 1e-10 * of, 2e-10 * of);
    for (level, kind) in [(1, "nmos"), (2, "nmos"), (3, "pmos")] {
        let s = if kind == "nmos" { 1.0 } else { -1.0 };
        let channel = format!("{kind} level={level} vto={} kp=5e-5 gamma=0.4 phi=0.65 rd=20 rs=30 tox=20n cgso=3e-10 cgdo=2e-10", 0.7 * s);
        let more = "cj=3e-4 cjsw=2e-10 mj=0.45 mjsw=0.33 pb=0.85 fc=0.6 js=1e-4 rg=200 rb=300 rds=50k n=1.2 tt=2n jssw=1e-10 pbsw=0.7";
        let junction = |ends: &str, name: &str, what: String| {
            let ends = if s > 0.0 { ends.to_string() } else { ends.split(' ').rev().collect::<Vec<_>>().join(" ") };
            format!("d{name} {ends} d{name}\n.model d{name} d({what} n=1.2 tt=2n fc=0.6)\n")
        };
        let apart = [
            format!("m1 d1 g1 s1 b1 c w=10u l=1.2u\n.model c {} is=0", channel.replace("rd=20 rs=30 ", "")),
            "rd d d1 20\nrs s s1 30\nrg g g1 200\nrb b b1 300\nrds d1 s1 50k".into(),
            junction("b1 d1", "da", area(2e-11)) + &junction("b1 d1", "dp", side(2.4e-5)),
            junction("b1 s1", "sa", area(2.5e-11)) + &junction("b1 s1", "sp", side(2.6e-5)),
        ];
        let whole = format!("m1 d g s b c {LINE}\n.model c {channel} {more}");
        // Once as an amplifier, and once with the drain drawn below the body, so that its junction stores charge.
        for (drain, pulse) in [(2.0, "1.5 3"), (-0.8, "0 0.5")] {
            let results = [whole.clone(), apart.join("\n")].map(|device| {
                let pulse: Vec<String> = pulse.split(' ').map(|v| (s * v.parse::<f64>().unwrap()).to_string()).collect();
                let deck = format!(
                    "as in PSpice\n{device}\nvdd dd 0 {}\nrl dd d 1k\nvg g 0 {} ac 1 pulse({} 1n 1n 1n 20n 50n)\nvs s 0 0\nvb b 0 0\n\
                     .options gmin=1e-18 reltol=1e-6\n.op\n.ac dec 2 1k 1g\n.noise v(d) vg dec 1 1k 1g\n.tran 0.1n 40n\n.end\n",
                    drain * s, pulse[0], pulse.join(" ")
                );
                let run = run(&deck);
                let mut all = Vec::new();
                for signal in ["v(d)", "i(vb)", "i(vg)", "onoise_spectrum"] {
                    for p in &run.plots {
                        let Some(y) = p.signal(signal) else { continue };
                        let Some(t) = p.signal("time") else {
                            all.push((format!("{signal} in {}", p.info.name), y.to_vec()));
                            continue;
                        };
                        let at = |time: f64| {
                            let k = t.partition_point(|t| *t < time);
                            y[k - 1] + (y[k] - y[k - 1]) * (time - t[k - 1]) / (t[k] - t[k - 1])
                        };
                        all.push((format!("{signal} in time"), (1..40).map(|k| at(k as f64 * 1e-9 + 0.4e-9)).collect()));
                    }
                }
                all
            });
            assert!(results[0].len() >= 9, "{}", results[0].len());
            for ((name, a), (_, b)) in results[0].iter().zip(&results[1]) {
                let largest = b.iter().fold(0.0f64, |m, v| m.max(v.abs()));
                let part = if name.contains("time") { 2e-4 } else { 1e-6 };
                assert_eq!(a.len(), b.len());
                for (a, b) in a.iter().zip(b) {
                    assert!((a - b).abs() <= part * largest + 1e-15, "level {level}, {drain} V, {name}: {a:e} and {b:e}");
                }
            }
        }
    }
}

#[test]
fn what_is_read_and_not_used_is_said() {
    for (card, line, warning) in [
        ("nmos xj=1u", LINE, "model 'n': 'xj' is no parameter of level 1; it is not used, as in ngspice"),
        ("nmos utra=0.3", LINE, "model 'n': 'utra' is no parameter of level 1; it is not used, as in ngspice"),
        ("nmos level=3 utra=0.3", LINE, "model 'n': 'utra' is no parameter of level 3; it is not used, as in ngspice"),
        ("nmos nsub=1e16", LINE, "model 'n': nsub without tox computes neither gamma nor phi nor vto, as in ngspice"),
        ("nmos gdsnoi=2", LINE, "model 'n': gdsnoi counts with nlev=3 only, as in ngspice"),
        ("nmos rg=5 n=1.1 tt=1n", LINE, "model 'n': as in PSpice, and not as in ngspice, these count: rg, n, tt"),
        ("nmos pbsw=0.7", LINE, "model 'n': as in PSpice, and not as in ngspice, these count: pbsw"),
        ("nmos l=1u", "w=1u", "m1: length taken from model 'n' (1e-06 m); ngspice ignores it there and uses 0.0001 m"),
        ("nmos w=2u", "l=1u", "m1: width taken from model 'n' (2e-06 m); ngspice ignores it there and uses 0.0001 m"),
    ] {
        let run = run(&biased(card, line, [1.0; 4], ".op"));
        let said: Vec<String> = run.warnings.iter().map(|w| w.to_string()).collect();
        assert_eq!(said, [warning], "{card}");
    }
    // Values that say nothing are nothing to tell, whoever knows their names.
    let quiet = run(&biased("nmos rg=0 rb=0 rds=0 n=1 tt=0 jssw=0 pb=0.7 pbsw=0.7 capop=0 acm=0", LINE, [1.0; 4], ".op"));
    assert!(quiet.warnings.is_empty(), "{:?}", quiet.warnings);
    // Without a size it has ngspice's: a square, whatever its size is.
    let id = |card: &str, line: &str| value(&run(&biased(card, line, [2.0, 1.0, 0.0, 0.0], ".save @m1[id] @m1[cgs]\n.op")), "@m1[cgs]");
    assert_eq!(id("nmos tox=20n", ""), id("nmos tox=20n", "l=100u w=100u"));
    assert_eq!(id("nmos tox=20n l=1u w=2u", ""), id("nmos tox=20n", "l=1u w=2u"));
}

/// The deck of the manual's "The gate of levels 1 to 3 moves charge that no transistor moves": a switch that
/// samples 1 V and 2 V in turn. `v(qg)`, `v(qin)`, `v(qs)` and `v(qb)` are what the sources of clock, input, hold
/// capacitor and body have delivered, in fC.
fn pump(more: &str) -> String {
    format!(
        "pump\n.model n nmos level=1 vto=0.7 kp=100u tox=20n gamma=0.4 phi=0.6 is=1e-20\n\
         vin in 0 pulse(1 2 0.75u 10n 10n 0.99u 2u)\nvclk g 0 pulse(0 5 0 10n 10n 480n 1u)\nm1 in g s b n l=1u w=10u\n\
         ch s c 1p\nvs c 0 0\nvb b 0 0\n\
         f1 0 qg vclk -1\ncqg qg 0 1f\nf2 0 qin vin -1\ncqin qin 0 1f\nf3 0 qs vs -1\ncqs qs 0 1f\nf4 0 qb vb -1\ncqb qb 0 1f\n\
         .ic v(qin)=0 v(qg)=0 v(qs)=0 v(qb)=0 v(s)=1\n{more}\n.end\n"
    )
}

/// Charge is moved and never made: what enters the transistor at one terminal leaves it at the
/// others. And the clock is charged by an amount that ngspice 47 converges to, -19.24 fC in two
/// periods, although no transistor lets a charge through its gate.
#[test]
fn along_the_gate_of_a_pump() {
    let run = run(&pump(".options gmin=1e-18\n.tran 1n 12.25u"));
    let plot = run.plots.last().unwrap();
    let time = plot.signal("time").unwrap();
    let all = ["qg", "qin", "qs", "qb"].map(|name| plot.signal(name).unwrap());
    // Rows between two accepted points are drawn, each curve for itself.
    let points = (0..time.len()).filter(|k| plot.marks[*k] == Mark::Point);
    let worst = points.map(|k| all.iter().map(|q| q[k]).sum::<f64>().abs()).fold(0.0, f64::max);
    println!("the sum of all meters is {worst:e} fC at most");
    // They move 1000 fC in every period.
    assert!(worst < 1e-6, "{worst:e} fC");
    let at = |q: &[f64], t: f64| {
        let k = time.partition_point(|s| *s < t);
        q[k - 1] + (q[k] - q[k - 1]) * (t - time[k - 1]) / (time[k] - time[k - 1])
    };
    let gate = (at(all[0], 12.25e-6) - at(all[0], 2.25e-6)) / 5.0;
    println!("{gate} fC in two periods");
    assert!((gate / -19.24 - 1.0).abs() < 0.05, "{gate}");
}

/// A start in which the voltages given to two capacitors do not fit those of the gate: the devices count their
/// charges from the voltages that the circuit has, not from those that were given. The two voltages are those of
/// ngspice 47 with steps of 0.5 ps and `reltol=1e-6`; with longer steps it comes closer to them the shorter they are.
#[test]
fn along_from_a_start_that_contradicts() {
    let run = run("charge shared through a switch\nvg g 0 pulse(0 5 1n .1n .1n 10n 100n)\nm1 a g b 0 n w=5u l=.5u ad=5p as=5p\n\
                   .model n nmos vto=.7 kp=1e-4 tox=10n gamma=.5 cgso=.3n cgdo=.3n cj=.3m\n\
                   ca a 0 100f ic=3\ncb b 0 50f ic=0\n.tran .01n 50n uic\n.end\n");
    for (node, end) in [("v(a)", 2.000669), ("v(b)", 1.855690)] {
        close(*run.plots[0].signal(node).unwrap().last().unwrap(), end, 5e-5, node);
    }
}

#[test]
fn along_same_bytes_with_transistors() {
    let columns = |threads: usize| {
        let run = run(&pump(&format!(".options gmin=1e-18 threads={threads}\n.tran 1n 3u")));
        run.plots.last().unwrap().columns.iter().flatten().map(|v| v.to_bits()).collect::<Vec<u64>>()
    };
    let one = columns(1);
    assert!(one.len() > 1000 && [1, 4, 16].into_iter().all(|threads| columns(threads) == one));
}

/// A node that only charge holds has a level that is a convention, twice so at such a gate.
#[test]
fn a_gate_held_by_charge_is_told() {
    let deck = |card: &str| {
        format!(
            "held\n.model n nmos {card} vto=0.7\nv1 a 0 2\nc1 a x 1p\nvd d 0 1\nm1 d x 0 0 n w=10u l=1u\n.op\n.end\n"
        )
    };
    let with = run(&deck("tox=20n"));
    let said: Vec<&String> = with.warnings.iter().filter(|w| w.contains("held by charge")).collect();
    assert_eq!(
        said,
        ["node 'x' is held by charge alone and touches the gate of 'm1' (level 1): the charge of such a gate depends on the way \
          it was reached; the level given here counts it from 0 V along a straight line"]
    );
    // A gate with nothing but overlaps has a charge.
    let without = run(&deck("cgso=1n"));
    assert!(without.warnings.iter().all(|w| !w.contains("held by charge")), "{:?}", without.warnings);
    close(value(&without, "v(x)"), 2.0 * 1e-12 / (1e-12 + 1e-14), 1e-9, "a divider of two capacitances");
}

/// Forty operating points of every card of `tests/kit/classic.lib`, at three temperatures, against what ngspice 47
/// gave for them. `tests/kit/kit.py --kit classic` compares more, and needs ngspice.
#[test]
fn classic_points() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/kit/");
    let read = |name: &str| std::fs::read_to_string(format!("{folder}{name}")).unwrap();
    let (cards, points) = (read("classic.lib"), read("classic.points"));
    // Before the name of the card there are the temperature and a voltage and a current for each terminal.
    let terminals = |p: &[&str]| (p.iter().position(|w| w.parse::<f64>().is_err()).unwrap() - 1) / 2;
    let points: Vec<Vec<&str>> = points.lines().filter(|l| !l.starts_with('*')).map(|l| l.split(' ').collect()).collect();
    for card in cards.lines().filter_map(|l| l.strip_prefix(".model ")) {
        let name = card.split(' ').next().unwrap();
        assert_eq!(points.iter().filter(|p| p[2 * terminals(p) + 1] == name).count(), 40, "{name}");
    }
    let mut worst = (0.0, String::new());
    for temp in ["-40", "27", "125"] {
        let here: Vec<&Vec<&str>> = points.iter().filter(|p| p[0] == temp).collect();
        let mut deck = format!("points\n.options reltol=1e-7 abstol=1e-15 vntol=1e-10 gmin=1e-18 temp={temp}\n{cards}\n");
        for (n, p) in here.iter().enumerate() {
            let count = terminals(p);
            for t in 0..count {
                deck += &format!("v{n}_{t} n{n}_{t} 0 {}\n", p[1 + t]);
            }
            let nodes: Vec<String> = (0..count).map(|t| format!("n{n}_{t}")).collect();
            deck += &format!("m{n} {} {}\n", nodes.join(" "), p[2 * count + 1..].join(" "));
        }
        let run = run(&(deck + ".op\n.end\n"));
        for (n, p) in here.iter().enumerate() {
            let (count, name) = (terminals(p), p[2 * terminals(p) + 1]);
            let theirs: Vec<f64> = p[count + 1..2 * count + 1].iter().map(|i| i.parse().unwrap()).collect();
            let largest = theirs.iter().fold(0.0, |a: f64, i| a.max(i.abs()));
            // Behind a resistance ngspice's nodes are good to 1e-10 V, which is 2.5 pA in 40 ohm.
            // A power transistor has 200 S and more, and without resistances its currents are good to 1e-11 A.
            let behind = match name.split_once('_').unwrap() {
                (_, "series" | "sheet") => 2.5e-12,
                ("nv" | "pv", "ohmic" | "warm" | "quasi" | "noise" | "100v" | "600v") => 2e-8,
                ("nv" | "pv", _) => 1e-11,
                _ => 0.0,
            };
            for (t, i) in theirs.iter().enumerate() {
                let ours = value(&run, &format!("i(v{n}_{t})"));
                let off = ((ours - i).abs() - 1e-15 - 1e-14 * largest - behind).max(0.0) / i.abs().max(1e-300);
                if off > worst.0 {
                    worst = (off, format!("{}: {ours:e} at terminal {t}", p.join(" ")));
                }
            }
        }
    }
    println!("{worst:?}");
    assert!(worst.0 < 1e-6, "{worst:?}");
}

/// The sizes that a card is made for choose among cards and warn outside, as on every card. ngspice 47 passes over them
/// at these levels, so with one card its currents, which are these, are the same with them and without, and with two
/// it finds none.
#[test]
fn the_sizes_that_a_card_is_made_for() {
    let deck = |cards: &str, size: &str| format!("sizes\nvd d 0 3\nvg g 0 2\nm1 d g 0 0 n {size}\n{cards}\n.op\n.end\n");
    let of = |deck: &str| {
        let run = run(deck);
        let said: Vec<String> = run.warnings.iter().map(|w| w.to_string()).collect();
        (value(&run, "i(vd)"), said.into_iter().filter(|w| !w.contains("'lambda'")).collect::<Vec<String>>())
    };
    for (level, ngspice) in [(1, -4.47850e-4), (2, -4.49468e-4), (3, -4.22500e-4)] {
        let card = |more: &str| format!(".model n nmos level={level} vto=0.7 kp=100u lambda=0.02 {more}");
        let (plain, _) = of(&deck(&card(""), "l=2u w=10u"));
        close(plain, ngspice, 1e-5, &format!("level {level}"));
        assert_eq!(of(&deck(&card("lmin=1u lmax=5u wmin=1u wmax=50u"), "l=2u w=10u")), (plain, vec![]), "level {level}");
        let outside = "test.cir:4: model 'n' is made for l = 1 to 5 um, not for l = 20 um";
        let far = of(&deck(&card("lmin=1u lmax=5u"), "l=20u w=100u"));
        assert_eq!(far.1, [outside], "level {level}");
        assert_eq!(far.0, of(&deck(&card(""), "l=20u w=100u")).0, "level {level}");
        let bins = card("lmin=1u lmax=5u wmin=1u wmax=50u").replace("n nmos", "n.1 nmos")
            + "\n"
            + &card("lmin=5u lmax=50u wmin=1u wmax=50u").replace("n nmos", "n.2 nmos").replace("vto=0.7", "vto=0.9");
        assert_eq!(of(&deck(&bins, "l=2u w=10u")), (plain, vec![]), "level {level}");
        let long = of(&deck(&card("").replace("vto=0.7", "vto=0.9"), "l=20u w=10u")).0;
        assert_eq!(of(&deck(&bins, "l=20u w=10u")), (long, vec![]), "level {level}");
    }
}

/// `.options defl` and its like are the size of an old transistor that does not say it, not scaled, and nobody else's.
#[test]
fn default_sizes_by_option() {
    let cards = ".model a nmos level=1 js=1e-3 vto=0.7\n.model c nmos level=3 vto=0.7\n.model b nmos level=14 version=4.5\n";
    let deck = |sizes: &str, more: &str| {
        format!(
            "sizes\n{cards}v1 1 0 2\nm1 1 1 0 0 a {sizes}\nv2 2 0 2\nm2 2 2 0 0 c {sizes}\nv3 3 0 2\nm3 3 3 0 0 b l=1u w=10u\n\
             .options scale=0.5 {more}\n.op\n.end\n"
        )
    };
    let currents = |deck: &str| ["i(v1)", "i(v2)", "i(v3)"].map(|i| value(&run(deck), i));
    let given = currents(&deck("l=4u w=12u ad=40p as=60p m=3", ""));
    assert_eq!(currents(&deck("", "defl=2u defw=6u defad=10p defas=15p defm=3")), given);
    // What the line says counts more.
    assert_eq!(currents(&deck("l=4u w=12u ad=40p as=60p m=3", "defl=1u defw=1u defad=1p defas=1p defm=1")), given);
}
