/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! MOSFET level 3, from the netlist to the result: its formulas worked out here once more, that its current has no jump, what
//! is refused and in which words. What it shares with level 1 is in `mos1.rs`, where `classic_points` has points of ngspice
//! for its cards, too.

use sumac::{Design, LoadOptions, Plot, Run};
use sumac_device::testing::{check_batch, check_batch_from, check_bend, Checks};
use std::path::Path;

/// The constants of ngspice 47, which the results are compared with.
const Q: f64 = 1.6021766208e-19;
const K: f64 = 1.38064852e-23;
const EPS0: f64 = 8.854214871e-12;

fn design(deck: &str) -> Result<Design, String> {
    Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).map_err(|e| e.to_string())
}

fn run(deck: &str) -> Run {
    let run = design(deck).unwrap_or_else(|e| panic!("{e}\n{deck}")).run().unwrap_or_else(|e| panic!("{e}\n{deck}"));
    assert!(run.error().is_none(), "{:?} in\n{deck}", run.error());
    run
}

/// What stops this netlist.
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
        "one transistor\n.model n {card}\nvd d 0 {vd:?}\nvg g 0 {vg:?}\nvs s 0 {vs:?}\nvb b 0 {vb:?}\nm1 d g s b n {line}\n\
         .options gmin=1e-18\n{more}\n.end\n"
    )
}

/// Every part of the channel, with a doping so that the channel becomes shorter.
const CHANNEL: &str = "level=3 kp=60u gamma=0.5 phi=0.7 tox=20n nsub=2e16 xj=0.25u ld=0.05u wd=0.1u xl=0.02u xw=0.04u delta=0.8 \
                       eta=0.05 theta=0.07 kappa=0.4 u0=550 is=0";

/// The current of that card with 10 um by 1.2 um at 27 Celsius, straight from the formulas, with a threshold of 0.7 V, the
/// surface states `nfs` per cm^2 and the fastest carriers at `vmax`.
fn by_hand([vgs, vds, vbs]: [f64; 3], nfs: f64, vmax: f64) -> f64 {
    let (l, w) = (1.2e-6 - 0.1e-6 + 0.02e-6, 10e-6 - 0.2e-6 + 0.04e-6);
    let (vt, oxide, eps) = (K * 300.15 / Q, 3.9 * EPS0 / 20e-9, 11.7 * EPS0);
    let alpha = 2.0 * eps / (Q * 2e22);
    let root: f64 = if vbs <= 0.0 { (0.7 - vbs).sqrt() } else { 0.7f64.sqrt() / (1.0 + vbs / 1.4) };
    // The depletion layer in depths of the junction.
    let layer = alpha.sqrt() * root / 0.25e-6;
    let at_junction = 0.0631353 + 0.8013292 * layer - 0.01110777 * layer * layer;
    let short = 1.0 - 0.25e-6 / l * ((at_junction + 0.2) * (1.0 - (layer / (1.0 + layer)).powi(2)).sqrt() - 0.2);
    let narrow = 0.8 * std::f64::consts::PI * eps / (2.0 * oxide * w);
    let fb = 0.5 * short / (4.0 * root) + narrow;
    let charge = 0.5 * short * root + narrow * root * root;
    let vth = 0.7 - 0.5 * 0.7f64.sqrt() - 0.05 * 8.15e-22 / (oxide * l.powi(3)) * vds + charge;
    let n = 1.0 + Q * nfs * 1e4 / oxide + charge / (2.0 * root * root);
    let von = if nfs > 0.0 { vth + n * vt } else { vth };
    if nfs == 0.0 && vgs <= von {
        return 0.0;
    }
    let over = vgs.max(von) - vth;
    let slower = 1.0 + 0.07 * over;
    let fast = vmax * l * slower / 550e-4;
    let end = over / (1.0 + fb);
    let vdsat = if vmax > 0.0 { end + fast - (end * end + fast * fast).sqrt() } else { end };
    let along = vds.min(vdsat);
    let speed = if vmax > 0.0 { 1.0 / (1.0 + along / fast) } else { 1.0 };
    let id = 60e-6 * w / l / slower * (over - 0.5 * (1.0 + fb) * along) * along * speed;
    let mut shorter = if vmax > 0.0 {
        let field = 0.4 * fast * (1.0 + vdsat / fast) / (vdsat / fast) / l;
        let half = 0.5 * alpha * field;
        if vds > vdsat { (half * half + 0.4 * alpha * (vds - vdsat)).sqrt() - half } else { 0.0 }
    } else if vds > vdsat {
        (0.4 * alpha * (vds - vdsat + vdsat / 8.0)).sqrt()
    } else {
        (0.4 * alpha * vdsat / 8.0).sqrt() * (vds / vdsat).powi(4)
    };
    if shorter > l / 2.0 {
        shorter = l - l * l / (4.0 * shorter);
    }
    let weak = if vgs < von { ((vgs - von) / (n * vt)).exp() } else { 1.0 };
    id / (1.0 - shorter / l) * weak
}

#[test]
fn mos3_closed_forms() {
    let mut worst = 0.0f64;
    for (nfs, vmax) in [(0.0, 0.0), (3e11, 0.0), (0.0, 1.4e5), (3e11, 1.4e5)] {
        for vbs in [0.0, -2.0, 0.4] {
            for vgs in [0.3, 0.62, 0.9, 2.0, 5.0] {
                for vds in [0.01, 0.2, 1.0, 3.0, 8.0] {
                    let id = by_hand([vgs, vds, vbs], nfs, vmax);
                    let found = |kind: &str, sign: f64| {
                        let card = format!("{kind} {CHANNEL} vto={} nfs={nfs} vmax={vmax}", 0.7 * sign);
                        let volts = [vds, vgs, 0.0, vbs].map(|v| v * sign);
                        value(&run(&biased(&card, "w=10u l=1.2u", volts, ".save @m1[id]\n.op")), "@m1[id]")
                    };
                    let (n, p) = (found("nmos", 1.0), found("pmos", -1.0));
                    let what = format!("nfs={nfs:e} vmax={vmax:e} at {vgs} {vds} {vbs}");
                    assert!((n - id).abs() <= 1e-11 * id.abs() + 1e-17, "{what}: {n:e} A instead of {id:e} A");
                    assert_eq!(n, p, "{what}: a PMOS is the same with all signs changed");
                    if id > 1e-9 {
                        worst = worst.max((n / id - 1.0).abs());
                    }
                }
            }
        }
    }
    println!("{worst:e}");
}

/// The cards of level 3 in `tests/kit/classic.lib`, without resistances behind which the voltages would be others.
fn cards() -> Vec<(String, String)> {
    let all = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/kit/classic.lib")).unwrap().replace("\n+", "");
    let of = |l: &str| {
        let (name, card) = l.strip_prefix(".model ")?.split_once(' ')?;
        let kept: Vec<&str> = card.split(' ').filter(|w| !["rd=", "rs=", "rsh="].iter().any(|r| w.starts_with(r))).collect();
        name[1..].starts_with("3_").then(|| (name.to_string(), kept.join(" ")))
    };
    all.lines().filter_map(of).collect()
}

/// The current has no jump where the channel saturates and where it turns on, for every card. A step
/// of 1e-12 of the voltage is on both sides of the border, and the current moves by 1e-9 of itself at most.
#[test]
fn mos3_has_no_jumps() {
    let all = cards();
    assert_eq!(all.len(), 42);
    for (name, card) in &all {
        let sign = if name.starts_with('n') { 1.0 } else { -1.0 };
        let at = |vd: f64, vg: f64, vb: f64| {
            let volts = [vd, vg, 0.0, vb].map(|v| v * sign);
            let run = run(&biased(card, "w=5u l=0.8u", volts, ".save @m1[id] @m1[von] @m1[vdsat]\n.op"));
            ["@m1[id]", "@m1[von]", "@m1[vdsat]"].map(|what| value(&run, what))
        };
        for vb in [0.0, -1.5, 0.3] {
            // Saturation, which a feedback of the drain moves: a few steps find it.
            for over in [0.3, 1.5, 4.0] {
                let vg = at(1.0, 0.0, vb)[1] * sign + over;
                let mut vd = 0.5;
                for _ in 0..12 {
                    vd = at(vd, vg, vb)[2] * sign;
                }
                let (below, above) = (at(vd * (1.0 - 1e-12), vg, vb), at(vd * (1.0 + 1e-12), vg, vb));
                assert!(below[2].abs() > vd * (1.0 - 1e-12) && above[2].abs() < vd * (1.0 + 1e-12), "{name}: not at the border");
                close(below[0], above[0], 1e-9, &format!("{name}: saturation at {vd} V with {vg} {vb}"));
                assert!(above[0] > 0.0);
            }
            for vd in [0.05, 3.0] {
                let von = at(vd, 0.0, vb)[1] * sign;
                let (below, above) = (at(vd, von - 1e-12, vb)[0], at(vd, von + 1e-12, vb)[0]);
                if card.contains("nfs") {
                    close(below, above, 1e-9, &format!("{name}: von = {von} V with {vd} {vb}"));
                    assert!(below > 1e-10, "{name}: {below:e}");
                } else {
                    let on = at(vd, von + 1.0, vb)[0];
                    assert!((above - below).abs() < 1e-9 * on, "{name}: {below:e} and {above:e} A at the threshold");
                }
            }
        }
    }
}

const FULL: &str = "level=3 vto=0.7 kp=5e-5 gamma=0.4 phi=0.65 rd=20 rs=30 tox=20n nsub=1e16 xj=0.2u ld=0.1u delta=0.5 eta=0.03 \
                    theta=0.06 kappa=0.3 u0=550 cgso=3e-10 cgdo=2e-10 cgbo=1e-10 cj=3e-4 cjsw=2e-10 mj=0.45 pb=0.85 fc=0.6 js=1e-4";
const LINE: &str = "w=10u l=1.2u ad=20p as=25p pd=24u ps=26u";

/// The derivatives are those of the values in every region and next to its borders, also where the
/// charges are counted from another point.
#[test]
fn mos3_slopes() {
    for kind in ["nmos", "pmos"] {
        for more in ["", "nfs=2e11", "vmax=1.5e5", "nfs=2e11 vmax=1.5e5"] {
            let sign = if kind == "nmos" { 1.0 } else { -1.0 };
            let card = format!("{kind} {} {more}", if sign < 0.0 { FULL.replace("vto=", "vto=-") } else { FULL.into() });
            let circuit = design(&biased(&card, LINE, [0.0; 4], ".op")).unwrap();
            let sys = sumac_device::lower(&circuit.circuit().unwrap(), &sumac_models::builders()).unwrap();
            let b = &**sys.batches.iter().find(|b| !b.internal_names().is_empty()).unwrap();
            assert!(b.counts_along());
            let node = |name: &str| (0..sys.len() as u32).find(|u| sys.name(*u) == name).map(|u| u as usize);
            let at = |vd: f64, vg: f64, vb: f64| {
                let mut x = vec![0.0; sys.len()];
                for (name, v) in [("d", vd), ("m1#drain", vd), ("g", vg), ("b", vb)] {
                    x[node(name).unwrap()] = sign * v;
                }
                // Neither the source nor what lies behind it at 0 V, where numbers are special.
                (1..x.len()).for_each(|u| x[u] += 0.125);
                x
            };
            let ideal = card.replace("rd=20 rs=30 ", "");
            let known = |vd: f64, vg: f64, vb: f64, what: &str| {
                let volts = [vd, vg, 0.0, vb].map(|v| v * sign);
                sign * value(&run(&biased(&ideal, LINE, volts, &format!(".save @m1[{what}]\n.op"))), &format!("@m1[{what}]"))
            };
            let mut points = Vec::new();
            for vb in [0.0, -1.0, 0.4] {
                // Around the threshold and where the capacitances of the gate have their corners. At a border itself slopes
                // jump, so the points are on both sides of it.
                for vd in [0.0, 1e-3, 0.02, 0.3, 1.5, 4.0] {
                    let von = known(vd, 0.0, vb, "von");
                    for over in [-2.0, -0.65, -0.5, -0.325, -0.1, 0.0, 0.05, 0.3, 1.5] {
                        for side in [-1e-4, 1e-4] {
                            points.push((vd, von + over + side, vb));
                        }
                    }
                }
                for vg in [1.0, 2.0, 5.0] {
                    let mut vd = 0.5;
                    for _ in 0..12 {
                        vd = known(vd, vg, vb, "vdsat");
                    }
                    points.extend([(vd - 1e-4, vg, vb), (vd + 1e-4, vg, vb)]);
                }
                // Source and drain exchanged.
                points.extend([(-1e-3, 2.0, vb), (-0.02, 2.0, vb), (-0.7, 0.3, vb), (-0.7, 2.0, vb)]);
            }
            let mut corners = 0;
            for (k, &(vd, vg, vb)) in points.iter().enumerate() {
                let x = at(vd, vg, vb);
                let what = format!("{kind} {more} {vd} {vg} {vb}");
                let checks = Checks::default();
                check_batch(b, &x, 1e-12, &checks).unwrap_or_else(|e| panic!("{what}: {e}"));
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
                    from_afar(&at(vd + 1e-3, vg + 2e-3, vb)).unwrap_or_else(|_| panic!("{what} from afar: {e}"));
                }
            }
            assert!(corners < points.len() / 50, "{corners} of {}", points.len());
            // Away from the places where formulas meet.
            for (vd, vg, vb) in [(2.0, 1.5, -1.0), (0.1, 3.0, -0.5), (2.0, 1.5, 0.45), (3.0, 0.4, 0.0), (3.0, -2.0, 0.0)] {
                check_bend(b, &at(vd, vg, vb), 1e-12).unwrap_or_else(|e| panic!("{kind} {more} {vd} {vg} {vb}: {e}"));
            }
        }
    }
}

#[test]
fn mos3_m_and_scale() {
    let more = ".options reltol=1e-9\n.op\n.ac lin 1 1meg 1meg\n.noise v(d) vg lin 1 1k 1k";
    // Next to the threshold, where a least conductance counts, and well above it.
    for vg in ["1.5", "0.93"] {
        let bias = |line: &str, more: &str| {
            let deck = biased(&format!("nmos {FULL} vmax=1.5e5 kf=1e-26"), line, [2.0, 0.0, 0.0, -0.5], more);
            let deck = deck.replace("vd d 0 2.0", "rd dd d 1k\nvd dd 0 2 ac 1").replace("vg g 0 0.0", &format!("vg g 0 {vg} ac 0.5"));
            let run = run(&deck);
            let mut all: Vec<f64> = ["vd", "vg", "vs", "vb"].iter().map(|v| value(&run, &format!("i({v})"))).collect();
            all.push(run.plots.iter().find_map(|p| p.signal("onoise_spectrum")).unwrap()[0]);
            all
        };
        let same = |a: Vec<f64>, b: Vec<f64>, what: &str| {
            for (a, b) in a.iter().zip(&b) {
                close(*a, *b, 1e-9, what);
            }
        };
        let three = format!("{more}\nm2 d g s b n {LINE}\nm3 d g s b n {LINE}");
        same(bias(&format!("{LINE} m=3"), more), bias(LINE, &three), "m = 3");
        same(bias(&format!("{LINE} \n.options scale=0.5"), more), bias("w=5u l=0.6u ad=5p as=6.25p pd=12u ps=13u", more), "scale = 0.5");
    }
}

/// Three transistors in parallel are three also where the channel conducts so little that the field at its end is
/// computed from a least conductance: that is one for each. Nanoamperes, a millivolt or two above the threshold.
#[test]
fn mos3_m_next_to_the_threshold() {
    let card = "nmos level=3 vto=0.7 kp=5e-5 gamma=0.5 phi=0.65 tox=20n nsub=2e16 xj=0.2u ld=0.1u u0=500 kappa=0.4 is=0 vmax=1.5e5";
    let at = |vg: f64, line: &str| {
        let run = run(&biased(card, line, [3.0, vg, 0.0, 0.0], ".save @m1[id] @m1[von]\n.op"));
        (value(&run, "@m1[id]"), value(&run, "@m1[von]"))
    };
    let von = at(0.0, "w=10u l=1.2u").1;
    for over in [0.5e-3, 1e-3, 2e-3, 4e-3] {
        let (one, three) = (at(von + over, "w=10u l=1.2u").0, at(von + over, "w=10u l=1.2u m=3").0);
        assert!(one > 1e-11 && one < 1e-8, "{one:e}");
        close(three, 3.0 * one, 1e-12, "m = 3");
    }
}

/// A switch leaves `sqrt(kT/C)` on a capacitor, with every part of the channel in use.
#[test]
fn mos3_closed_switch_noise() {
    let run = run(&format!(
        "closed\n.model n nmos {CHANNEL} vto=0.7 vmax=1.5e5 nfs=2e11\nvin in 0 1\nvg g 0 5\nm1 out g in 0 n w=10u l=1u\nc1 out 0 1p\n\
         .options gmin=1e-18\n.noise v(out) vin dec 20 1 1e14\n.end\n"
    ));
    close(value(&run, "v(onoise_total)"), (K * 300.15 / 1e-12f64).sqrt(), 5e-3, "the noise of a switch");
}

#[test]
fn mos3_refusals_by_name() {
    let card = |card: &str| biased(&format!("nmos level=3 {card}"), "w=10u l=1u", [1.0; 4], ".op");
    for (text, message) in [
        ("input_delta=1", "model 'n' has an unknown parameter 'input_delta'"),
        ("alpha=1e-13", "parameter 'alpha' of model 'n': a depletion layer that is given and does not follow from nsub is not supported"),
        ("xd=1e-6", "parameter 'xd' of model 'n': a depletion layer that is given and does not follow from nsub is not supported"),
        ("phi=0", "model 'n': phi is 0 V; it must be positive"),
        ("tox=0", "model 'n': tox is 0 m; it must be positive"),
        // Of its own silicon has some more at 27 Celsius than level 1 knows of.
        ("nsub=1.46e10", "model 'n': nsub is 1.46e+10 per cm^3; it must exceed the intrinsic density 1.46681e+10"),
        ("vmax=-1", "model 'n': vmax is -1 m/s; it must not be negative"),
        ("kappa=-1", "model 'n': kappa is -1; it must not be negative"),
        ("theta=-0.1", "model 'n': theta is -0.1 1/V; it must not be negative"),
        ("xj=-1u", "model 'n': xj is -1e-06 m; it must not be negative"),
        ("nfs=-1", "model 'n': nfs is -1 per cm^2; it must not be negative"),
        ("delta=-1", "model 'n': delta is -1; it must not be negative"),
        ("ld=0.6u xl=0.1u", "the channel length l - 2 ld + xl is -1e-07 m; it must be positive"),
        ("wd=5.5u xw=0.5u", "the channel width w - 2 wd + xw is -5e-07 m; it must be positive"),
        ("wd=5.5u xw=2u kf=1e-26", "the channel width for the flicker noise, w - 2 wd, is -1e-06 m; it must be positive"),
    ] {
        assert_eq!(stopped(&card(text)), format!("m1: {message}"), "{text}");
    }
}

#[test]
fn mos3_what_is_read_and_not_used_is_said() {
    let said = |deck: &str| run(deck).warnings.iter().map(|w| w.to_string()).collect::<Vec<String>>();
    for (card, warning) in [
        ("lambda=0.02", "model 'n': 'lambda' is no parameter of level 3; it is not used, as in ngspice"),
        ("ucrit=1e4", "model 'n': 'ucrit' is no parameter of level 3; it is not used, as in ngspice"),
        ("\n.options badmos3", "test.cir:3: option 'badmos3' is not supported: MOSFETs of level 3 have the newer form of the model, without a jump at saturation"),
        ("l=1u", "m1: length taken from model 'n' (1e-06 m); ngspice ignores it there and uses 0.0001 m"),
    ] {
        assert_eq!(said(&biased(&format!("nmos level=3 {card}"), "w=1u", [1.0; 4], ".op")), [warning], "{card}");
    }
    // Its gate has an oxide even if the card says nothing of it.
    let held = said("held\n.model n nmos level=3 vto=0.7\nv1 a 0 2\nc1 a x 1p\nvd d 0 1\nm1 d x 0 0 n w=10u l=1u\n.op\n.end\n");
    assert!(held.iter().any(|w| w.starts_with("node 'x' is held by charge alone and touches the gate of 'm1' (level 3)")), "{held:?}");
}
