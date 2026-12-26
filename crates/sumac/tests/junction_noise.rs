/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The shot noise of junctions, from the netlist to the result, against closed forms. A current
//! through a junction is the difference of two streams of carriers, and its noise goes with their
//! sum. ngspice takes `2 q |I|` of the difference, so there a junction at rest is silent, and so
//! is a saturated bipolar transistor.

use sumac::{Design, LoadOptions, Plot, Run};
use std::path::Path;

const Q: f64 = 1.6021766208e-19;
const KT: f64 = 1.38064852e-23 * 300.15;

fn run(deck: &str) -> Run {
    let run = Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none() && run.warnings.is_empty(), "{:?} {:?} in\n{deck}", run.error(), run.warnings);
    run
}

/// The first value of a signal in the last plot that has it.
fn value(run: &Run, signal: &str) -> f64 {
    let has = |p: &&Plot| p.signal(signal).is_some();
    run.plots.iter().rev().find(has).unwrap_or_else(|| panic!("no {signal}")).signal(signal).unwrap()[0]
}

fn close(got: f64, want: f64, part: f64, what: &str) {
    assert!((got - want).abs() <= part * want.abs(), "{what}: {got:e} instead of {want:e}");
}

/// Power of the noise of the current into node `a`, which is held at `v` volts.
fn of_the_current(circuit: &str, v: f64, gmin: f64) -> f64 {
    let run = run(&format!(
        "current\n{circuit}\nva a 0 {v} ac 1\nh1 out 0 va 1\n.options gmin={gmin:e}\n\
         .op\n.noise v(out) va lin 1 1k 1k\n.end\n"
    ));
    value(&run, "onoise_spectrum").powi(2)
}

/// The two streams of an ideal junction are the saturation current and `e^(V/VT)` times that.
/// At 0 V, where the current is nothing, they make the noise of a resistor: `4 k T` times the slope,
/// also with an emission coefficient. `gmin` helps the solver and is no part of the device: with it
/// a diode at 5 V reverse had the noise of 5 pA instead of 1e-16 A.
#[test]
fn a_diode_has_the_noise_of_both_directions() {
    let vt = KT / Q;
    for gmin in [1e-20, 1e-12, 1e-9] {
        for v in [-0.07, -0.02, -1e-4, -1e-7, 0.0, 1e-10, 1e-9, 1e-7, 1e-6, 1e-3, 0.02, 0.1, 0.3, 0.6] {
            let streams = 1e-12 * ((v / vt).exp() + 1.0);
            let noise = of_the_current(".model dd d(is=1e-12)\nd1 a 0 dd", v, gmin);
            close(noise, 2.0 * Q * streams, 5e-8, &format!("{v} V, gmin = {gmin:e}"));
        }
        let noise = of_the_current(".model dd d(is=1e-16)\nd1 a 0 dd", -5.0, gmin);
        close(noise, 2.0 * Q * 1e-16, 1e-4, &format!("5 V reverse, gmin = {gmin:e}"));
        let noise = of_the_current(".model dd d(is=1e-12 n=1.7)\nd1 a 0 dd area=3", 0.0, gmin);
        close(noise, 4.0 * KT * 3e-12 / (1.7 * vt), 1e-9, &format!("n = 1.7, gmin = {gmin:e}"));
    }
}

/// Without power from outside the noise between two nodes is `4 k T` times the real part of the
/// impedance that AC analysis finds there, at every frequency and whatever is in between.
#[test]
fn at_rest_the_noise_is_that_of_the_impedance() {
    let bipolar = ".model qq npn(is=1e-15 bf=100 br=2 vaf=50 var=9 ikf=0.03 ikr=0.01 cje=0.1p cjc=0.1p tf=1n tr=10n iss=1e-13)";
    let nmos3 = ".model m3 nmos level=8 version=3.2 k1=0.5 k2=0 vth0=0.7 js=1e-3 tox=4.1n cj=1m cjsw=0.1n";
    let nmos4 = ".model m4 nmos level=54 version=4.5 tnoimod=1 vth0=0.7 jss=1e-3 toxe=4.1n";
    let area = "w=10u l=1u ad=10p as=10p pd=22u ps=22u";
    for (what, circuit) in [
        ("diode", ".model dd d(is=1e-9 rs=1 cjo=1p)\nd1 a 0 dd".to_string()),
        ("collector of a transistor", format!("{bipolar}\nq1 a b 0 0 qq\nrb b 0 1g")),
        ("emitter of a transistor", format!("{bipolar}\nq1 0 b a 0 qq\nrb b 0 1meg")),
        ("base of a transistor", format!("{bipolar}\nq1 c a 0 0 qq\nrc c 0 1g")),
        ("substrate of a transistor", format!("{bipolar}\nq1 0 0 0 a qq")),
        // Their gates take the channel away, whose noise is another matter.
        ("junctions of a BSIM3 transistor", format!("{nmos3}\nm1 0 g 0 a m3 {area}\nvg g 0 -1")),
        ("junctions of a BSIM4 transistor", format!("{nmos4}\nm1 0 g 0 a m4 {area}\nvg g 0 -1")),
    ] {
        let run = run(&format!(
            "at rest\n{circuit}\nia 0 a 0 ac 1\n.options gmin=1e-20\n.op\n.ac dec 1 1k 1g\n.noise v(a) ia dec 1 1k 1g\n.end\n"
        ));
        let impedance = run.plots[1].signal("v(a)").unwrap();
        let spectrum = run.plots[2].signal("onoise_spectrum").unwrap();
        assert_eq!((impedance.len(), spectrum.len()), (14, 7));
        for (k, (z, noise)) in impedance.chunks(2).zip(spectrum).enumerate() {
            let (noise, size) = (noise * noise / (4.0 * KT), z[0].hypot(z[1]));
            // The capacitances of BSIM4 are not quite reciprocal, so its `Re(Z)` is good to
            // 1e-10 of the impedance only.
            let allowed = 1e-7 * z[0] + 2e-10 * size;
            assert!((noise - z[0]).abs() < allowed, "{what}, 10^{} Hz: {noise:e} ohm of {z:?}", k + 3);
        }
    }
}

/// A saturated transistor is a switch like any other: `sqrt(kT/C)`, 64.4 uV on 1 pF, whatever
/// flows into its base. No current passes it, so `2 q |I|` had nothing to say, and the capacitor
/// here got less than 1 nV.
#[test]
fn a_saturated_transistor_leaves_the_square_root_of_kt_over_c() {
    for base in ["1m", "10u"] {
        let run = run(&format!(
            "switch\n.model qq npn(is=1e-15 bf=100 br=1)\nib 0 b {base}\nq1 a b 0 qq\nc1 a 0 1p\nia 0 a 0 ac 1\n\
             .noise v(a) ia dec 5 1 1e15\n.end\n"
        ));
        close(value(&run, "v(onoise_total)"), (KT / 1e-12).sqrt(), 1e-3, &format!("{base} into the base"));
    }
}

/// A transistor that is off has the noise of its saturation current, whatever `gmin` is.
#[test]
fn gmin_makes_no_noise_in_a_bipolar_transistor() {
    for gmin in [1e-20, 1e-12, 1e-9] {
        let noise = of_the_current(".model qq npn(is=1e-18 bf=100 br=1)\nvb b 0 -1\nq1 a b 0 qq", 5.0, gmin);
        // The base-collector junction has 1e-18 A, and what passes the base cannot be seen.
        close(noise, 2.0 * Q * 1e-18, 1e-4, &format!("gmin = {gmin:e}"));
    }
}

/// The junctions between the channel and the body of a MOS transistor, forward biased by 0.45 V.
/// BSIM3 had no noise for them. Two currents of 36 nA have `sqrt(2 q I)` = 0.152 pA/rtHz.
#[test]
fn junctions_of_mos_transistors_have_shot_noise() {
    for card in ["level=8 version=3.2 k1=0.5 k2=0 js=1e-4 tox=4.1n", "level=54 version=4.5 tnoimod=1 jss=1e-4 toxe=4.1n"] {
        let run = run(&format!(
            "body\n.model mm nmos {card} vth0=0.7\nva a 0 0.45 ac 1\nm1 0 0 0 a mm w=10u l=1u ad=10p as=10p pd=22u ps=22u\n\
             h1 out 0 va 1\n.options gmin=1e-20\n.op\n.noise v(out) va lin 1 1k 1k\n.end\n"
        ));
        let current = -run.plots[0].signal("i(va)").unwrap()[0];
        assert!(current > 6e-8 && current < 9e-8, "{card}: {current:e} A");
        close(value(&run, "onoise_spectrum").powi(2), 2.0 * Q * current, 1e-3, card);
    }
}
