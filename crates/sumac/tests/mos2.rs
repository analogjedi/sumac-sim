/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! MOSFET level 2, from the netlist to the result: its formulas worked out here once more, that its current has no jump, what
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
const CHANNEL: &str = "level=2 kp=60u gamma=0.5 phi=0.7 tox=20n nsub=2e16 xj=0.25u ld=0.05u delta=0.8 u0=550 ucrit=3e4 is=0";

/// What else the card says.
#[derive(Clone, Copy, Debug, Default)]
struct More {
    nfs: f64,
    vmax: f64,
    neff: f64,
    uexp: f64,
    lambda: f64,
}

/// The current of that card with 10 um by 1.2 um at 27 Celsius, straight from the formulas, with a threshold of 0.7 V. The
/// saturation voltage with fast carriers comes from halving the interval in which it is.
fn by_hand([vgs, vds, vbs]: [f64; 3], k: More) -> f64 {
    let (l, w) = (1.2e-6 - 0.1e-6, 10e-6);
    let (vt, oxide, eps) = (K * 300.15 / Q, 3.9 * EPS0 / 20e-9, 11.7 * EPS0);
    let xd = (2.0 * eps / (Q * 2e22)).sqrt();
    let root = |v: f64| if v <= 0.0 { (0.7 - v).sqrt() } else { 0.7f64.sqrt() / (1.0 + v / 1.4) };
    let end = |v: f64| 0.25e-6 / (2.0 * l) * ((1.0 + 2.0 * xd * root(v) / 0.25e-6).sqrt() - 1.0);
    let charge = |v: f64| 0.5 * (1.0 - end(v) - end(v - vds)) * root(v);
    let gamma = charge(vbs) / root(vbs);
    let narrow = 0.8 * std::f64::consts::PI * eps / (4.0 * oxide * w);
    let without = 0.7 - 0.5 * 0.7f64.sqrt() + narrow * (0.7 - vbs);
    // How the charge below the channel falls with the voltage of the body.
    let falls = |v: f64| if v <= 0.0 { 0.5 / root(v) } else { 0.5 * root(v).powi(2) / 0.7f64.powf(1.5) };
    let end_falls = |v: f64| xd / (2.0 * l) * falls(v) / (1.0 + 2.0 * xd * root(v) / 0.25e-6).sqrt();
    let steep = gamma * falls(vbs) - 0.5 * (end_falls(vbs) + end_falls(vbs - vds)) * root(vbs);
    let n = 1.0 + Q * k.nfs * 1e4 / oxide + narrow + steep;
    let von = without + charge(vbs) + if k.nfs > 0.0 { n * vt } else { 0.0 };
    if k.nfs == 0.0 && vgs <= without {
        return 0.0;
    }
    let gate = if k.nfs > 0.0 { vgs.max(von) } else { vgs };
    let field = 3e4 * 100.0 * eps / oxide;
    let mobility = if vgs - von > field { (field / (vgs - von)).powf(k.uexp) } else { 1.0 };
    let (drive, part, bent) = ((gate - without) / (1.0 + narrow), gamma / (1.0 + narrow), 0.7 - vbs);
    let less = part * part * (1.0 - (1.0 + 4.0 * (drive + bent) / (part * part)).sqrt()) / 2.0;
    let mut vdsat = (drive + less).max(0.0);
    let fast = k.vmax * l / (550e-4 * mobility);
    if k.vmax > 0.0 && vdsat > 0.0 {
        let slow = |v: f64| {
            let r = (v + bent).sqrt();
            let current = (drive - v / 2.0) * v - part * 2.0 / 3.0 * (r.powi(3) - root(vbs).powi(3));
            current < fast * (drive - v - part * r)
        };
        let (mut low, mut high) = (0.0, vdsat);
        for _ in 0..60 {
            let middle = 0.5 * (low + high);
            *(if slow(middle) { &mut low } else { &mut high }) = middle;
        }
        vdsat = low;
    }
    let v = vds.min(vdsat);
    let id = (drive - v / 2.0) * v - part * 2.0 / 3.0 * (root(vbs - v).powi(3) - root(vbs).powi(3));
    let shorter = if k.lambda > 0.0 {
        k.lambda * vds
    } else if k.vmax > 0.0 {
        let xd = xd / k.neff.sqrt();
        let begin = fast / l * xd / 2.0;
        xd * ((begin * begin + (vds - vdsat).max(0.0)).sqrt() - begin) / l
    } else {
        let quarter = (vds - vdsat) / 4.0;
        xd * (quarter + (1.0 + quarter * quarter).sqrt()).sqrt() / l
    };
    let least = xd * 0.8f64.sqrt() / l;
    let mut left = 1.0 - shorter;
    if left < least {
        left = least / (1.0 + (shorter - (1.0 - least)) / least);
    }
    let weak = if k.nfs > 0.0 && vgs < von { ((vgs - von) / (n * vt)).exp() } else { 1.0 };
    60e-6 * w / l * (1.0 + narrow) * mobility / left * id * weak
}

#[test]
fn mos2_closed_forms() {
    let mut worst = 0.0f64;
    let plain = More { neff: 1.0, ..More::default() };
    for k in [
        plain,
        More { uexp: 0.2, ..plain },
        More { nfs: 3e11, ..plain },
        More { nfs: 3e11, uexp: 0.2, lambda: 0.04, ..plain },
        More { vmax: 5e4, ..plain },
        More { nfs: 3e11, vmax: 5e4, neff: 2.0, uexp: 0.2, ..plain },
        More { nfs: 1e10, vmax: 2e5, lambda: 0.03, ..plain },
    ] {
        for vbs in [0.0, -2.0, 0.4] {
            for vgs in [0.3, 0.62, 0.9, 2.0, 5.0] {
                for vds in [0.01, 0.2, 1.0, 3.0, 8.0] {
                    let id = by_hand([vgs, vds, vbs], k);
                    let found = |kind: &str, sign: f64| {
                        let More { nfs, vmax, neff, uexp, lambda } = k;
                        let card = format!("{kind} {CHANNEL} vto={} nfs={nfs} vmax={vmax} neff={neff} uexp={uexp} lambda={lambda}", 0.7 * sign);
                        let volts = [vds, vgs, 0.0, vbs].map(|v| v * sign);
                        value(&run(&biased(&card, "w=10u l=1.2u", volts, ".save @m1[id]\n.op")), "@m1[id]")
                    };
                    let (n, p) = (found("nmos", 1.0), found("pmos", -1.0));
                    let what = format!("{k:?} at {vgs} {vds} {vbs}");
                    assert!((n - id).abs() <= 1e-10 * id.abs() + 1e-16, "{what}: {n:e} A instead of {id:e} A");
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

/// Below the threshold a channel without `nfs` carries nothing, with fast carriers as without. ngspice 47 has 16 uA there.
#[test]
fn mos2_is_off_below_the_threshold() {
    for more in ["", "vmax=1e5"] {
        for vg in [0.36, 0.4, 0.6, 0.79] {
            let card = format!("nmos level=2 vto=0.8 kp=50u gamma=0.5 phi=0.65 tox=20n is=0 {more}");
            let run = run(&biased(&card, "w=10u l=1u", [3.0, vg, 0.0, 0.0], ".save @m1[id] @m1[vdsat]\n.op"));
            // `gmin` of the drain's junction is all there is.
            close(value(&run, "@m1[id]"), 3e-18, 1e-12, "the current");
            assert_eq!(value(&run, "@m1[vdsat]"), 0.0, "{more} {vg}");
        }
    }
}

/// The layers of drain and source are longer than this channel, and the formula of the short channel gives its weak
/// inversion a slope factor next to 0, and with a little less length one below it: the current would grow without end
/// the further the gate goes down. The factor is held at 0.1.
#[test]
fn mos2_a_channel_that_is_too_short_still_turns_off() {
    let at = |l: &str, vg: f64| {
        let card = "nmos level=2 vto=0.7 kp=50u gamma=2.5 phi=0.6 tox=20n nsub=1e16 xj=1u nfs=1e10 is=0 lambda=0.01";
        let run = run(&biased(card, &format!("w=10u l={l}"), [0.05, vg, 0.0, 0.0], ".save @m1[id] @m1[von]\n.op"));
        (value(&run, "@m1[id]"), value(&run, "@m1[von]"))
    };
    let von = at("0.3u", 0.0).1;
    let (on, below) = (at("0.3u", von).0, at("0.3u", von - 0.003).0);
    assert!(on > 1e-9, "{on:e}");
    close(below, on * (-0.003 / (0.1 * K * 300.15 / Q)).exp(), 1e-6, "3 mV below");
    for l in ["0.3u", "0.28u", "0.25u"] {
        assert!(at(l, von - 1.0).0 < 1e-17, "{l}");
    }
}

/// Where a channel without a doping comes down to 0.25 um, it becomes shorter ever more slowly, and the current goes on without
/// a jump. In ngspice 47 it falls to nothing at that point.
#[test]
fn mos2_a_channel_without_doping_does_not_end() {
    let id = |vd: f64, lambda: f64| {
        let card = format!("nmos level=2 vto=0.8 kp=50u gamma=0.5 phi=0.65 tox=20n is=0 lambda={lambda}");
        value(&run(&biased(&card, "w=10u l=0.5u", [vd, 2.0, 0.0, 0.0], ".save @m1[id]\n.op")), "@m1[id]")
    };
    let saturated = id(4.0, 0.0);
    // Half of the channel is left at 5 V.
    close(id(4.0, 0.1), saturated / 0.6, 1e-12, "above 0.25 um");
    close(id(5.0 - 1e-9, 0.1), id(5.0 + 1e-9, 0.1), 1e-9, "at 0.25 um");
    // `least^2 / (2 least - left)`, with a fifth left of the channel by the first formula.
    close(id(8.0, 0.1), saturated / (0.25 / 0.8), 1e-12, "below 0.25 um");
}

/// The cards of level 2 in `tests/kit/classic.lib`, without resistances behind which the voltages would be others.
fn cards() -> Vec<(String, String)> {
    let all = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/kit/classic.lib")).unwrap().replace("\n+", "");
    let of = |l: &str| {
        let (name, card) = l.strip_prefix(".model ")?.split_once(' ')?;
        let kept: Vec<&str> = card.split(' ').filter(|w| !["rd=", "rs=", "rsh="].iter().any(|r| w.starts_with(r))).collect();
        name[1..].starts_with("2_").then(|| (name.to_string(), kept.join(" ")))
    };
    all.lines().filter_map(of).collect()
}

/// The current has no jump where the channel saturates and where it turns on, for every card. A step
/// of 1e-12 of the voltage is on both sides of the border, and the current moves by 1e-9 of itself at most.
#[test]
fn mos2_has_no_jumps() {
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

const FULL: &str = "level=2 vto=0.7 kp=5e-5 gamma=0.4 phi=0.65 rd=20 rs=30 tox=20n nsub=1e16 xj=0.2u ld=0.1u delta=0.5 ucrit=2e4 \
                    uexp=0.15 neff=1.5 u0=550 cgso=3e-10 cgdo=2e-10 cgbo=1e-10 cj=3e-4 cjsw=2e-10 mj=0.45 pb=0.85 fc=0.6 js=1e-4";
const LINE: &str = "w=10u l=1.2u ad=20p as=25p pd=24u ps=26u";

/// The derivatives are those of the values in every region and next to its borders, also where the
/// charges are counted from another point.
#[test]
fn mos2_slopes() {
    for kind in ["nmos", "pmos"] {
        for more in ["", "lambda=0.05", "nfs=2e11", "vmax=6e4", "nfs=2e11 vmax=6e4"] {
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
            // Not at 0 V, where the threshold in weak inversion has a corner: its slope factor is a slope of the root itself.
            for vb in [-0.05, -1.0, 0.4] {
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
fn mos2_m_and_scale() {
    let more = ".options reltol=1e-9\n.op\n.ac lin 1 1meg 1meg\n.noise v(d) vg lin 1 1k 1k";
    // Next to the threshold, where a least conductance counts, and well above it.
    for vg in ["1.5", "0.93"] {
        let bias = |line: &str, more: &str| {
            let deck = biased(&format!("nmos {FULL} vmax=6e4 kf=1e-26"), line, [2.0, 0.0, 0.0, -0.5], more);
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

/// A switch leaves `sqrt(kT/C)` on a capacitor, with every part of the channel in use.
#[test]
fn mos2_closed_switch_noise() {
    let run = run(&format!(
        "closed\n.model n nmos {CHANNEL} vto=0.7 vmax=6e4 nfs=2e11\nvin in 0 1\nvg g 0 5\nm1 out g in 0 n w=10u l=1u\nc1 out 0 1p\n\
         .options gmin=1e-18\n.noise v(out) vin dec 20 1 1e14\n.end\n"
    ));
    close(value(&run, "v(onoise_total)"), (K * 300.15 / 1e-12f64).sqrt(), 5e-3, "the noise of a switch");
}

#[test]
fn mos2_refusals_by_name() {
    let card = |card: &str| biased(&format!("nmos level=2 {card}"), "w=10u l=1u", [1.0; 4], ".op");
    for (text, message) in [
        ("wl=1", "model 'n' has an unknown parameter 'wl'"),
        ("phi=0", "model 'n': phi is 0 V; it must be positive"),
        ("tox=0", "model 'n': tox is 0 m; it must be positive"),
        ("nsub=1.4e10", "model 'n': nsub is 1.4e+10 per cm^3; it must exceed the intrinsic density 1.45e+10"),
        ("vmax=-1", "model 'n': vmax is -1 m/s; it must not be negative"),
        ("lambda=-0.1", "model 'n': lambda is -0.1 1/V; it must not be negative"),
        ("gamma=-0.1", "model 'n': gamma is -0.1 V^0.5; it must not be negative"),
        ("uexp=-0.1", "model 'n': uexp is -0.1; it must not be negative"),
        ("ucrit=0", "model 'n': ucrit is 0 V/cm; it must be positive"),
        ("neff=0", "model 'n': neff is 0; it must be positive"),
        ("xj=-1u", "model 'n': xj is -1e-06 m; it must not be negative"),
        ("nfs=-1", "model 'n': nfs is -1 per cm^2; it must not be negative"),
        ("delta=-1", "model 'n': delta is -1; it must not be negative"),
        ("ld=0.6u", "the channel length l - 2 ld is -2e-07 m; it must be positive"),
    ] {
        assert_eq!(stopped(&card(text)), format!("m1: {message}"), "{text}");
    }
}

#[test]
fn mos2_what_is_read_and_not_used_is_said() {
    let said = |deck: &str| run(deck).warnings.iter().map(|w| w.to_string()).collect::<Vec<String>>();
    for (card, warning) in [
        ("eta=0.02", "model 'n': 'eta' is no parameter of level 2; it is not used, as in ngspice"),
        ("utra=0.3", "model 'n': 'utra' is no parameter of level 2; it is not used, as in ngspice"),
        ("theta=0.1", "model 'n': 'theta' is no parameter of level 2; it is not used, as in ngspice"),
        ("l=1u", "m1: length taken from model 'n' (1e-06 m); ngspice ignores it there and uses 0.0001 m"),
    ] {
        assert_eq!(said(&biased(&format!("nmos level=2 {card}"), "w=1u", [1.0; 4], ".op")), [warning], "{card}");
    }
    // Its gate has an oxide even if the card says nothing of it.
    let held = said("held\n.model n nmos level=2 vto=0.7\nv1 a 0 2\nc1 a x 1p\nvd d 0 1\nm1 d x 0 0 n w=10u l=1u\n.op\n.end\n");
    assert!(held.iter().any(|w| w.starts_with("node 'x' is held by charge alone and touches the gate of 'm1' (level 2)")), "{held:?}");
}
