/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Every kind of transistor in one stage with a load, and beside it what came with the analyses and sources that
//! libraries of other simulators use. Each was made without the other.

use sumac::{Design, LoadOptions, Plot, Run, TranSpec};
use std::path::Path;

/// A name, a model, the transistor from drain `d`, gate `g` and source `s`, and what biases the gate.
const TRANSISTORS: [(&str, &str, &str, f64); 5] = [
    (
        "level 1",
        "nmos level=1 vto=0.7 kp=100u gamma=0.4 phi=0.65 lambda=0.02 rd=5 rs=5 cbd=20f cbs=20f cgso=1n cgdo=1n",
        "m1 d g s 0 x w=100u l=2u",
        1.2,
    ),
    (
        "level 2",
        "nmos level=2 vto=0.7 tox=20n nsub=1e16 u0=600 ucrit=1e4 uexp=0.1 vmax=5e4 rd=5 rs=5 cbd=20f cbs=20f cgso=1n cgdo=1n",
        "m1 d g s 0 x w=100u l=2u",
        1.2,
    ),
    (
        "level 3",
        "nmos level=3 vto=0.7 tox=20n nsub=1e16 u0=600 theta=0.05 eta=0.02 kappa=0.3 vmax=1e5 rd=5 rs=5 cbd=20f cbs=20f cgso=1n cgdo=1n",
        "m1 d g s 0 x w=100u l=2u",
        1.2,
    ),
    ("vdmos", "vdmos vto=1 kp=0.01 lambda=0.02 rd=2 rs=1 rg=10 rb=1 cgs=20p cgdmin=2p cgdmax=20p cjo=20p", "m1 d g s x", 1.5),
    (
        "vbic",
        "npn level=4 is=1e-17 ibei=1e-19 iben=1e-16 rcx=10 rci=60 vo=2 gamm=2e-11 re=2 rbi=50 cje=3e-14 cjc=2e-14 tf=6p ikf=5m vef=60 ver=5",
        "q1 d g s 0 x",
        0.82,
    ),
];

/// The stage with its input at `in`, and more lines.
fn deck((_, model, line, _): (&str, &str, &str, f64), more: &str) -> String {
    format!("stage\n.model x {model}\n{line}\nvdd vdd 0 5\nrg in g 100\nrl vdd d 2k\nrs s 0 100\ncl d 0 10p\n{more}\n.end\n")
}

#[track_caller]
fn run(deck: &str) -> Run {
    let design = Design::parse(deck, Path::new("stage.cir"), &LoadOptions::default()).unwrap_or_else(|e| panic!("{e}\n{deck}"));
    let run = design.run().unwrap_or_else(|e| panic!("{e}\n{deck}"));
    assert!(run.error().is_none(), "{:?}\n{deck}", run.error());
    run
}

#[track_caller]
fn close(what: &str, is: f64, wanted: f64, part: f64) {
    assert!((is - wanted).abs() <= part * wanted.abs(), "{what}: {is:e} for {wanted:e}");
}

/// A signal at time `t`, between two rows.
fn at(plot: &Plot, name: &str, t: f64) -> f64 {
    let (time, v) = (plot.signal("time").unwrap(), plot.signal(name).unwrap());
    let k = time.partition_point(|&x| x < t).clamp(1, time.len() - 1);
    v[k - 1] + (v[k] - v[k - 1]) * (t - time[k - 1]) / (time[k] - time[k - 1])
}

/// Output resistance, slope with the supply, and slowest pole and zero as ngspice 47 has them. The gain is that
/// between its operating points 1 mV above and below, which are ours to seven digits. Its own `.tf` agrees with
/// them at level 1, with VDMOS and VBIC, but gives -3.184 at level 2 and -2.991 at level 3, and its zeros there are
/// off by the same. ngspice stops at `.sens` with a VBIC transistor: the slope with the supply is ours.
#[test]
fn transfer_functions_sensitivities_poles_and_zeros() {
    let wanted = [
        (-3.533544, 1.971579e3, 9.857893e-1, -5.00886e7, 1.547972e10),
        (-3.180020, 1.898358e3, 9.491792e-1, -5.20248e7, 1.182321e10),
        (-3.072687, 1.962236e3, 9.811179e-1, -5.03403e7, 1.094136e10),
        (-5.84579, 1.954007e3, 9.770033e-1, -2.12425e7, 2.520987e8),
        (-8.42142, 1.996651e3, 0.99832, -4.99957e7, 1.633679e11),
    ];
    for (transistor, (gain, output, supply, pole, zero)) in TRANSISTORS.into_iter().zip(wanted) {
        let (name, bias) = (transistor.0, transistor.3);
        let options = ".options reltol=1e-6 abstol=1e-14 vntol=1e-9 gmin=1e-14";
        let run = run(&deck(transistor, &format!("vin in 0 {bias}\n{options}\n.tf v(d) vin\n.sens v(d)\n.pz in 0 d 0 vol pz")));
        let first = |signal: &str| run.plots.iter().find_map(|p| p.signal(signal)).unwrap_or_else(|| panic!("{name}: no {signal}"))[0];
        close(name, first("transfer_function"), gain, 1e-4);
        close(name, first("output_impedance_at_v(d)"), output, 1e-4);
        close(name, first("vin"), first("transfer_function"), 1e-9);
        close(name, first("vdd"), supply, 1e-4);
        close(name, first("pole(1)"), pole, 1e-4);
        close(name, first("zero(1)"), zero, 0.03);
    }
}

/// One pole as a Laplace transform, and the same as a resistor and a capacitor behind a source.
#[test]
fn a_laplace_source_behind_the_stage() {
    for transistor in TRANSISTORS {
        let (name, bias) = (transistor.0, transistor.3);
        let more = format!(
            "vin in 0 dc {bias} ac 1 pulse({} {bias} 20n 1n 1n 100n 300n)\nel l 0 laplace {{v(d)}} = {{1/(1+s*30n)}}\neb b 0 d 0 1\nrb b c 1k\n\
             cb c 0 30p\n.options reltol=1e-5\n.ac dec 2 100k 100meg\n.tran 1n 600n",
            bias - 0.3
        );
        let run = run(&deck(transistor, &more));
        let (l, c) = (run.plots[0].signal("l").unwrap(), run.plots[0].signal("c").unwrap());
        assert!(l.len() > 10 && l.iter().zip(c).all(|(l, c)| (l - c).abs() < 1e-9), "{name}: {l:?} {c:?}");
        let (l, c) = (run.plots[1].signal("l").unwrap(), run.plots[1].signal("c").unwrap());
        let off = l.iter().zip(c).map(|(l, c)| (l - c).abs()).fold(0.0, f64::max);
        let swing = c.iter().fold(0.0, |s: f64, v| s.max(5.0 - v));
        assert!(off < 1e-4 && swing > 0.1, "{name}: {off:e} V of {swing} V");
    }
}

/// An integrator drives the gate until the drain is at 4 V: there the loop rests, in `.op` and all along `.tran`,
/// and a step of the load brings it back there.
#[test]
fn an_integrator_in_a_loop_with_the_stage() {
    for transistor in TRANSISTORS {
        let (name, bias) = (transistor.0, transistor.3);
        let more = "b1 in 0 v=idt(1meg*(v(d)-4))\nil d 0 pwl(0 0 5u 0 5.1u 100u)\n.op\n.tran 10n 40u";
        let run = run(&deck(transistor, more));
        close(name, run.plots[0].signal("d").unwrap()[0], 4.0, 1e-5);
        let gate = run.plots[0].signal("in").unwrap()[0];
        assert!((gate - bias).abs() < 0.3, "{name}: {gate} V at the gate");
        for t in [0.0, 2e-6, 4.9e-6, 40e-6] {
            close(name, at(&run.plots[1], "d", t), 4.0, 1e-4);
        }
        // 100 uA less are left for the transistor.
        assert!(at(&run.plots[1], "in", 40e-6) < gate - 1e-3, "{name}");
        assert!((at(&run.plots[1], "d", 5.2e-6) - 4.0).abs() > 0.01, "{name}: the step is seen");
    }
}

/// The switch of PSpice, with a resistance that goes smoothly from one to the other, held by the stage's output:
/// `r = exp(m + 3 d x / 2 - 2 d x^3)` with `x` from -1/2 to 1/2, `m` and `d` the middle and the difference of the
/// logarithms.
#[test]
fn a_pspice_switch_held_by_the_stage() {
    for transistor in TRANSISTORS {
        let (name, bias) = (transistor.0, transistor.3);
        let more = format!(
            "vin in 0 pwl(0 0 1u {})\nsx vdd o d 0 y\nro o 0 1k\n.model y vswitch ron=10 roff=100k von=2 voff=4.8\n.options reltol=1e-5\n.tran 1n 1u",
            bias + 0.6
        );
        let run = run(&deck(transistor, &more));
        let plot = &run.plots[0];
        let (d, o) = (plot.signal("d").unwrap(), plot.signal("o").unwrap());
        let (on, off) = (10f64.ln(), 1e5f64.ln());
        let mut between = 0;
        for (d, o) in d.iter().zip(o) {
            let x = ((d - 3.4) / (2.0 - 4.8)).clamp(-0.5, 0.5);
            let r = (0.5 * (on + off) + (on - off) * (1.5 * x - 2.0 * x * x * x)).exp();
            between += usize::from(x.abs() < 0.45);
            close(name, *o, 5.0 * 1e3 / (1e3 + r), 1e-3);
        }
        assert!(between > 20 && d.iter().any(|d| *d > 4.8) && d.iter().any(|d| *d < 2.0), "{name}: {between} rows between");
    }
}

/// Noise that is slow for the stage comes out as the gain makes it, and a second run has the same.
#[test]
fn a_source_of_noise_at_the_gate() {
    for transistor in TRANSISTORS {
        let (name, bias) = (transistor.0, transistor.3);
        let more = format!("vin in 0 dc {bias} trnoise(100u 20u 0 0)\n.options reltol=1e-6 vntol=1e-9\n.tf v(d) vin\n.tran 2u 2m");
        let one = run(&deck(transistor, &more));
        let gain = one.plots[0].signal("transfer_function").unwrap()[0];
        let plot = &one.plots[1];
        let (rest, mut power) = (at(plot, "d", 0.0), 0.0);
        let zero = at(plot, "in", 0.0);
        for k in 1..100 {
            let t = 2e-5 * f64::from(k);
            let (input, output) = (at(plot, "in", t) - zero, at(plot, "d", t) - rest);
            power += input * input / 99.0;
            // The source goes from value to value in 20 us, and the stage is some 50 ns behind.
            assert!((output - gain * input).abs() < 2e-2 * gain.abs() * 1e-4 + 1e-7, "{name}, {t:e} s: {output:e} for {input:e}");
        }
        assert!(power.sqrt() > 0.6e-4 && power.sqrt() < 2.1e-4, "{name}: {:e} V", power.sqrt());
        let two = run(&deck(transistor, &more));
        assert_eq!(two.plots[1].signal("d"), plot.signal("d"), "{name}");
    }
}

/// A source that a program drives gives what the same edges in the netlist give.
#[test]
fn a_program_drives_the_gate() {
    for transistor in TRANSISTORS {
        let (name, bias) = (transistor.0, transistor.3);
        let (low, high, edge, stop) = (bias - 0.4, bias + 0.3, 2e-9, 300e-9);
        let run = |source: &str, driven: bool| {
            let deck = deck(transistor, &format!("vin in 0 {source}\n.options reltol=1e-5"));
            let design = Design::parse(&deck, Path::new("stage.cir"), &LoadOptions::default()).unwrap();
            let mut sim = design.simulation().unwrap();
            let of = ["d", "s"].map(|n| sim.signal_index(n).unwrap());
            sim.start(&TranSpec { step: 1e-9, stop, max_step: Some(1e-9), uic: false }).unwrap();
            let (mut rows, mut now) = (Vec::new(), 0.0);
            for (until, value) in [(20e-9, low), (60e-9, high), (160e-9, low), (stop, high)] {
                if driven && now > 0.0 {
                    sim.set_all(&[("vin", value, edge)]).unwrap();
                }
                while now < until {
                    now = sim.propose(until).unwrap();
                    sim.commit(false).unwrap();
                }
                rows.push(of.map(|k| sim.value(k).unwrap()));
            }
            rows
        };
        let table = run(&format!("pwl(0 {low} 20n {low} 22n {high} 60n {high} 62n {low} 160n {low} 162n {high})"), false);
        let host = run(&format!("{low} external"), true);
        for (a, b) in host.iter().flatten().zip(table.iter().flatten()) {
            assert!((a - b).abs() < 1e-4 * b.abs().max(1.0), "{name}: {host:?} and {table:?}");
        }
        assert!(host[0][0] - host[1][0] > 0.5, "{name}: {host:?}");
    }
}

/// Small signals beside an integral that goes on moving are not those of the state in which the circuit will be,
/// if a slope in it depends on that state. Whatever has such slopes must be known for it, or the warning is missing.
#[test]
fn an_integral_that_moves_on_is_told_beside_every_transistor() {
    let held = "vin in 0 dc 1 ac 1\nb1 i 0 v=idt(v(vdd),0)\n.ac dec 1 1k 10k";
    let says = |deck: &str| run(deck).warnings.iter().any(|w| w.contains("the circuit does not rest"));
    for transistor in TRANSISTORS {
        assert!(says(&deck(transistor, held)), "{}", transistor.0);
    }
    assert!(!says(&format!("without\nvdd vdd 0 5\nr1 vdd in 1k\n{held}\n.end\n")));
}
