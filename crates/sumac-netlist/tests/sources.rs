/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Independent sources. The defaults are those of ngspice 47 and depend on the
//! `.tran` card: here a step of 1 ns and a stop time of 1 us.

mod common;

use common::*;
use sumac_circuit::{Circuit, Distribution, Noise, Random, Source, Wave};

fn source(text: &str) -> Source {
    let c = circuit(&format!("v1 a 0 {text}\n.tran 1n 1u"));
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    device(&c, "v1").source.clone().unwrap()
}

fn wave(text: &str) -> Wave {
    source(text).wave.unwrap_or_else(|| panic!("{text} has no waveform"))
}

#[test]
fn dc_and_ac_values() {
    let read = |text: &str| {
        let s = source(text);
        assert_eq!((&s.wave, s.dc_value()), (&None, s.dc.unwrap_or(0.0)));
        (s.dc, s.ac_mag, s.ac_phase)
    };
    assert_eq!(read("1.8"), (Some(1.8), 0.0, 0.0));
    assert_eq!(read("dc 1.8"), (Some(1.8), 0.0, 0.0));
    assert_eq!(read("dc=1.8 ac=2"), (Some(1.8), 2.0, 0.0));
    assert_eq!(read("dc {1+1} ac 2 90"), (Some(2.0), 2.0, 90.0));
    assert_eq!(read("1 ac"), (Some(1.0), 1.0, 0.0));
    assert_eq!(read("ac 3"), (None, 3.0, 0.0));
    assert_eq!(read("AC 1 DC 2"), (Some(2.0), 1.0, 0.0));
    for text in ["ac 2 acphase 90", "acphase=90 ac=2", "acmag 2 acphase 90", "acphase 90 ac 2", "acmag=2 acphase=90", "ac acmag 2 acphase 90"] {
        assert_eq!(read(text), (None, 2.0, 90.0), "{text}");
    }
    assert_eq!(read("1 acphase 45"), (Some(1.0), 1.0, 45.0));
    // A parameter with such a name is a value.
    let c = circuit("v1 a 0 acmag ac acmag acphase\n.param acmag=3 acphase=30\n.tran 1n 1u");
    let s = device(&c, "v1").source.as_ref().unwrap();
    assert_eq!((s.dc, s.ac_mag, s.ac_phase), (Some(3.0), 3.0, 30.0));
}

/// ngspice takes 0 V in silence.
#[test]
fn dc_without_a_value_is_zero() {
    for text in ["v1 a 0 DC", "v1 a 0 dc ac 1", "v1 a 0 dc sin(1 2 1meg)", "v1 a 0 ac 1 dc", "i1 a 0 dc pulse(1 2)"] {
        let c = circuit(&format!("{text}\n.tran 1n 1u"));
        let name = &text[..2];
        assert_eq!(device(&c, name).source.as_ref().unwrap().dc, Some(0.0), "{text}");
        assert_eq!(c.warnings, [format!("test.cir:2: '{name}' has no value after 'dc': 0 is used")]);
    }
}

#[test]
fn a_dc_value_next_to_a_waveform_is_for_the_operating_point() {
    let s = source("0.9 ac 1 sin(1 2 1meg)");
    assert_eq!((s.dc, s.ac_mag, s.dc_value()), (Some(0.9), 1.0, 0.9));
    let s = source("sin(1 2 1meg)");
    assert_eq!((s.dc, s.dc_value()), (None, 1.0));
}

#[test]
fn currents_have_the_same_forms() {
    let c = circuit("i1 a b dc 1m ac 1 pulse(0 1m)\n.tran 1n 1u");
    let s = device(&c, "i1").source.as_ref().unwrap();
    assert_eq!((s.dc, s.ac_mag), (Some(1e-3), 1.0));
    assert!(matches!(s.wave, Some(Wave::Pulse { v2: 1e-3, .. })));
}

#[test]
fn pulse() {
    let pulse = |delay, rise, fall, width, period, cycles| Wave::Pulse { v1: 0.0, v2: 1.8, delay, rise, fall, width, period, cycles };
    let (step, stop) = (1e-9, 1e-6);
    assert_eq!(wave("pulse(0 1.8 1n 2n 3n 4n 20n)"), pulse(1e-9, 2e-9, 3e-9, 4e-9, 20e-9, 0.0));
    assert_eq!(wave("pulse(0 1.8)"), pulse(0.0, step, step, stop, stop, 0.0));
    assert_eq!(wave("pulse 0 1.8 1n"), pulse(1e-9, step, step, stop, stop, 0.0));
    // Edges cannot take no time at all.
    assert_eq!(wave("pulse(0 1.8 0 0 -1n 4n 20n)"), pulse(0.0, step, step, 4e-9, 20e-9, 0.0));
    // With a fall time but no width, the width is zero.
    assert_eq!(wave("pulse(0 1.8 0 1n 1n)"), pulse(0.0, 1e-9, 1e-9, 0.0, stop, 0.0));
    assert_eq!(wave("pulse(0 1.8 0 1n 1n 0 20n)"), pulse(0.0, 1e-9, 1e-9, 0.0, 20e-9, 0.0));
    assert_eq!(wave("pulse(0, 1.8, 0, 1n, 1n, 5n, 20n, 3)"), pulse(0.0, 1e-9, 1e-9, 5e-9, 20e-9, 3.0));
}

#[test]
fn sine() {
    let sine = |freq, delay, damping, phase| Wave::Sin { offset: 1.0, amplitude: 2.0, freq, delay, damping, phase };
    assert_eq!(wave("sin(1 2 3meg 4n 5 90)"), sine(3e6, 4e-9, 5.0, 90.0));
    assert_eq!(wave("sin(1 2)"), sine(1e6, 0.0, 0.0, 0.0));
    assert_eq!(wave("sin(1 2 0)"), sine(1e6, 0.0, 0.0, 0.0));
}

#[test]
fn exponential() {
    let exp = |rise_delay, rise_tau, fall_delay, fall_tau| Wave::Exp { v1: 0.0, v2: 1.0, rise_delay, rise_tau, fall_delay, fall_tau };
    assert_eq!(wave("exp(0 1 2n 3n 40n 5n)"), exp(2e-9, 3e-9, 40e-9, 5e-9));
    assert_eq!(wave("exp(0 1)"), exp(1e-9, 1e-9, 2e-9, 1e-9));
    assert_eq!(wave("exp(0 1 2n)"), exp(2e-9, 1e-9, 2e-9 + 1e-9, 1e-9));
    // A delay of 0 is a delay, and no time constant.
    assert_eq!(wave("exp(0 1 0 3n)"), exp(0.0, 3e-9, 1e-9, 1e-9));
    assert_eq!(wave("exp(0 1 0 0 0 0)"), exp(0.0, 1e-9, 0.0, 1e-9));
    // But nothing falls before it has risen.
    assert_eq!(wave("exp(0 1 2n 3n 0 5n)"), exp(2e-9, 3e-9, 2e-9 + 1e-9, 5e-9));
    assert_eq!(wave("exp(0 1 -2n 3n 0 5n)"), exp(-2e-9, 3e-9, 0.0, 5e-9));
}

#[test]
fn piecewise_linear() {
    let pwl = |delay, repeat_from| Wave::Pwl { points: vec![(0.0, 0.0), (1e-9, 1.8), (3e-9, 0.5)], delay, repeat_from };
    assert_eq!(wave("pwl(0 0 1n 1.8 3n 0.5)"), pwl(0.0, None));
    assert_eq!(wave("pwl 0 0, 1n 1.8, 3n 0.5"), pwl(0.0, None));
    assert_eq!(wave("pwl((0 0) (1n 1.8) (3n 0.5))"), pwl(0.0, None));
    assert_eq!(wave("pwl((0,0),(1n,1.8),(3n,0.5)) r=0"), pwl(0.0, Some(0.0)));
    assert_eq!(wave("pwl (0 0) (1n 1.8) (3n 0.5) ac 1"), pwl(0.0, None));
    assert_eq!(wave("pwl(0 0 1n 1.8 3n 0.5) r=0 td=10n"), pwl(10e-9, Some(0.0)));
    assert_eq!(wave("pwl(0 0 1n 1.8 3n 0.5) td = 10n r = 1n"), pwl(10e-9, Some(1e-9)));
    assert_eq!(wave("pwl(0 0 1n 1.8 3n 0.5) r=-1"), pwl(0.0, None));
    assert_eq!(wave("pwl('0' 0 {t} 1.8 '3*t' 0.5)\n.param t=1n"), Wave::Pwl { points: vec![(0.0, 0.0), (1e-9, 1.8), (3.0 * 1e-9, 0.5)], delay: 0.0, repeat_from: None });
}

#[test]
fn modulated() {
    let fm = |carrier, index, signal, delay, phase_c, phase_s| Wave::Sffm { offset: 1.0, amplitude: 2.0, carrier, index, signal, delay, phase_c, phase_s };
    assert_eq!(wave("sffm(1 2 30meg 4 5meg 6n 7 8)"), fm(30e6, 4.0, 5e6, 6e-9, 8.0, 7.0));
    assert_eq!(wave("sffm(1 2 30meg 4 5meg)"), fm(30e6, 4.0, 5e6, 0.0, 0.0, 0.0));
    let am = |offset, amplitude, modulating, carrier, delay| (offset, amplitude, modulating, carrier, delay);
    let found = match wave("am(0.5 1 2 3meg 40meg 5n)") {
        Wave::Am { offset, amplitude, modulating, carrier, delay, .. } => am(offset, amplitude, modulating, carrier, delay),
        other => panic!("{other:?}"),
    };
    assert_eq!(found, am(0.5, 2.0, 3e6, 40e6, 5e-9));
}

#[test]
fn external_sources() {
    let c = circuit("v1 a 0 external\nv2 b 0 1.5 external\ni3 0 b dc 2m external\nr1 a b 1k\n.tran 1n 1u");
    for (name, dc, initial) in [("v1", None, 0.0), ("v2", Some(1.5), 1.5), ("i3", Some(2e-3), 2e-3)] {
        let source = device(&c, name).source.as_ref().unwrap();
        assert_eq!((source.dc, source.wave.clone()), (dc, Some(Wave::External { initial })), "{name}");
    }
}

#[test]
fn values_can_depend_on_the_instance() {
    let c = circuit(".subckt s a high=1 t=1n\nv1 a 0 pulse(0 {high} 0 t t {5*t} {20*t})\n.ends\nx1 a s high=3 t=2n\n.tran 1n 1u");
    let expected = Wave::Pulse { v1: 0.0, v2: 3.0, delay: 0.0, rise: 2e-9, fall: 2e-9, width: 10e-9, period: 40e-9, cycles: 0.0 };
    assert_eq!(device(&c, "x1.v1").source.as_ref().unwrap().wave, Some(expected));
}

#[test]
fn without_a_transient_analysis_defaults_are_a_guess() {
    let c = circuit("v1 a 0 pulse(0 1)");
    let warning = "test.cir:2: this 'pulse' leaves out times that follow from the .tran card, and there is none: 1 ns and 1 s are used";
    assert_eq!(c.warnings, [warning]);
    assert!(circuit("v1 a 0 pulse(0 1 0 1n 1n 5n 20n)").warnings.is_empty());
}

#[test]
fn mistakes_in_sources() {
    let cases = [
        ("pulse(1)", "'pulse' takes 2 to 8 values, not 1"),
        ("pulse(0 1 0 1 1 1 1 1 1)", "'pulse' takes 2 to 8 values, not 9"),
        ("puls(0 1)", "'puls' is neither a value nor a kind of source (did you mean 'pulse'?)"),
        ("pwl(0 0 1n)", "'pwl' needs pairs of a time and a value, but has 3 numbers"),
        ("pwl(0 0 2n 1 1n 0)", "waveform time 0.000000001 does not come after 0.000000002"),
        ("pwl(0 0 2n 1) r=1n", "the waveform cannot repeat from 0.000000001, which is not one of its times"),
        ("pwl(file=\"x.txt\")", "'v1': cannot find 'x.txt' (looked in '.')"),
        ("external 5", "'external' takes no values, not 1"),
        ("sin(0 1 1meg) r=5", "'r' only belongs to 'pwl'"),
        ("sin(0 1) pulse(0 1)", "'v1' has two waveforms"),
        ("sin(0 1 1meg", "'(' is never closed"),
        ("sin 0 1 1meg)", "')' without '(' before it"),
        // Not the DC value, and not one more value of the waveform either.
        ("sin(0 1 1meg) 5", "unexpected '5' in the description of 'v1'"),
        ("pwl((0 0) (1n 1)) 5", "unexpected '5' in the description of 'v1'"),
        ("ac 1 90 5", "unexpected '5' in the description of 'v1'"),
        ("1 2", "unexpected '2' in the description of 'v1'"),
        ("dc abc", "unknown parameter 'abc'"),
        ("dc 1 dc 2", "'v1' has two values for 'dc'"),
        ("1 dc=2", "'v1' has two values for 'dc'"),
        ("ac=1 ac=2", "'v1' has two values for 'ac'"),
        ("ac 1 acmag 2", "'v1' has two values for 'acmag'"),
        ("ac 1 30 acphase=2", "'v1' has two values for 'acphase'"),
        ("acphase 2 ac 1 30", "'v1' has two values for 'acphase'"),
        ("ac 1 acphase", "'v1' has no value after 'acphase'"),
        ("1 foo=2", "a source has no parameter 'foo'"),
    ];
    let cases = cases.map(|(text, message)| (format!("v1 a 0 {text}\n.tran 1n 1u"), format!("test.cir:2: {message}")));
    check_errors(&cases.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>());
    check_warnings(&[
        ("v1 a 0", "test.cir:2: 'v1' has no value: 0 is used"),
        ("v1 a 0 1 distof1 1", "test.cir:2: 'distof1' only matters for distortion analysis, which is not supported: ignored"),
    ]);
}

/// ngspice warns and jumps. The first value ends the line before, the last begins the one after.
#[test]
fn two_values_at_one_time_are_a_short_edge() {
    let read = |text: &str| {
        let c = circuit(&format!("v1 a 0 {text}\n.tran 1n 1u"));
        let Some(Wave::Pwl { points, .. }) = device(&c, "v1").source.clone().unwrap().wave else { panic!("{text}") };
        (points, c.warnings)
    };
    let (points, warnings) = read("pwl(0 0 1u 1 1u 7 1u 2 2u 2)");
    assert_eq!(points, [(0.0, 0.0), (1e-6, 1.0), (1e-6 + 1e-3 * (2e-6 - 1e-6), 2.0), (2e-6, 2.0)]);
    assert!(warnings.len() == 1 && warnings[0].contains("'pwl' has more than one value at 1e-6 s"), "{warnings:?}");
    // At the start, and at the end, where the interval before it counts.
    let (points, _) = read("pwl(0 0 0 5 1n 5)");
    assert_eq!(points, [(0.0, 0.0), (1e-3 * 1e-9, 5.0), (1e-9, 5.0)]);
    let (points, _) = read("pwl(0 0 1n 1 1n 0)");
    assert_eq!(points, [(0.0, 0.0), (1e-9, 1.0), (1e-9 + 1e-3 * 1e-9, 0.0)]);
}

fn noise(c: &Circuit, name: &str) -> Noise {
    match device(c, name).source.as_ref().unwrap().wave.clone() {
        Some(Wave::Noise(n)) => *n,
        other => panic!("{name}: {other:?}"),
    }
}

fn random(text: &str) -> Random {
    match wave(text) {
        Wave::Random(r) => r,
        other => panic!("{text}: {other:?}"),
    }
}

#[test]
fn noise_has_seven_numbers() {
    let c = circuit("v1 a 0 dc 2 ac 3 trnoise(1m, 'n' 1 2m 5m 20u 40u)\ni1 b 0 trnoise 1u 1n\nv3 c 0 trnoise(0 0 0 0)\n.param n=1n\n.tran 1n 1u");
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    let n = noise(&c, "v1");
    assert_eq!([n.offset, n.rms, n.step, n.exponent, n.flicker_rms], [2.0, 1e-3, 1e-9, 1.0, 2e-3]);
    assert_eq!([n.height, n.capture, n.emission], [5e-3, 20e-6, 40e-6]);
    assert_eq!((n.samples(), n.flicker.len(), n.flicker[0]), (1001, 1001, 0.0));
    let s = device(&c, "v1").source.as_ref().unwrap();
    assert_eq!((s.dc_value(), s.value(0.0), s.ac_mag), (2.0, 2.0, 3.0));
    let n = noise(&c, "i1");
    assert_eq!((n.rms, n.step, n.flicker.len()), (1e-6, 1e-9, 0));
    let s = device(&c, "v3").source.as_ref().unwrap();
    assert_eq!((s.dc_value(), s.value(3e-7), s.next_corner(0.0)), (0.0, 0.0, f64::INFINITY));
}

#[test]
fn random_values_have_a_type_a_step_a_delay_and_two_parameters() {
    let r = random("dc 1 trrandom(2 10u 25u 0.1 3)");
    assert_eq!((r.offset, r.law, r.step, r.delay, r.a, r.b), (1.0, Distribution::Normal, 1e-5, 2.5e-5, 0.1, 3.0));
    // An edge is as long as the step of .tran, or a thousandth of its own step.
    assert_eq!((r.edge, random("trrandom(3 10n)").edge), (1e-9, 1e-3 * 10e-9));
    let r = random("trrandom(1 1u)");
    assert_eq!((r.law, r.delay, r.a, r.b), (Distribution::Uniform, 0.0, 1.0, 0.0));
    assert_eq!(source("trrandom(4 1u 0 3 2)").dc_value(), 0.0);
    assert_eq!(source("trrandom(4 1u 0 3 2)").value(0.0), 2.0);
}

/// A number belongs to the seed, the full name of the source and its place, and to nothing else.
#[test]
fn random_numbers_belong_to_their_source() {
    let deck = "v1 a 0 trnoise(1 1n 1 1 1 10n 10n)\nv2 b 0 trnoise(1 1n 1 1 1 10n 10n)\nv3 r 0 trrandom(2 1n)\n\
                .subckt s p\nv1 p 0 trnoise(1 1n)\n.ends\nx1 c s\nx2 d s\n";
    let values = |c: &Circuit, name: &str| -> Vec<u64> {
        let s = device(c, name).source.as_ref().unwrap();
        (0..2000).map(|k| s.value(k as f64 * 0.5e-9).to_bits()).collect()
    };
    let c = circuit(&format!("{deck}.tran 1n 1u"));
    let all: Vec<_> = ["v1", "v2", "v3", "x1.v1", "x2.v1"].map(|n| values(&c, n)).into();
    for (k, a) in all.iter().enumerate() {
        assert!(!all[..k].contains(a), "source {k}");
    }
    // Other cards, another order, another stop time, the seed that is taken anyway.
    let more = circuit(&format!("x2 d s\nv0 z 0 trnoise(1 1n 1 1)\n.options seed=1\n{}\n.tran 1n 3u", deck.replace("x2 d s\n", "")));
    for (name, a) in ["v1", "v2", "v3", "x1.v1", "x2.v1"].iter().zip(&all) {
        assert_eq!(&values(&more, name), a, "{name}");
    }
    let other = circuit(&format!("{deck}.options seed=2\n.tran 1n 1u"));
    for (name, a) in ["v1", "v2", "v3", "x1.v1", "x2.v1"].iter().zip(&all) {
        assert_ne!(&values(&other, name), a, "{name}");
    }
}

/// Two `.tran` cards share the source: its noise has to last for the longer one.
#[test]
fn noise_is_made_for_the_longest_analysis() {
    let c = circuit("v1 a 0 trnoise(0 1n 1 1)\n.tran 1n 1u\n.tran 1n 3u");
    assert_eq!(noise(&c, "v1").samples(), 3002);
    // Without any there is nothing to last for, and nothing to refuse.
    let c = circuit("v1 a 0 dc 1 trnoise(0 1f 1 1)\nr1 a 0 1\n.op");
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
}

#[test]
fn noise_that_makes_no_sense_is_refused() {
    let step = "'trnoise' has an amplitude but no time step: its second number must be above 0";
    let times = "'trnoise' with steps needs a capture time and an emission time above 0";
    for (text, message) in [
        ("trnoise()", "'trnoise' takes at least 1 values, not 0"),
        (
            "trnoise(1 2 3 4 5 6 7 8)",
            "'trnoise' takes up to 7 numbers (rms, step, exponent and rms of the 1/f part, height, capture time and emission time of the \
             steps), and this one has 8",
        ),
        ("trnoise(1)", step),
        ("trnoise(1 0)", step),
        ("trnoise(0 0 1 1)", step),
        ("trnoise(-1 1n)", "'trnoise': the rms value must not be negative"),
        ("trnoise(1 -1n)", "'trnoise': the step must not be negative"),
        ("trnoise(0 1n 1 -1)", "'trnoise': the rms of the 1/f part must not be negative"),
        ("trnoise(0 0 0 0 -1 1u 1u)", "'trnoise': the height of the steps must not be negative"),
        ("trnoise(0 0 0 0 1)", times),
        ("trnoise(0 0 0 0 1 1u)", times),
        ("trnoise(0 0 0 0 1 -1u 1u)", times),
        ("trnoise(0 1n 2.5 1)", "'trnoise': the exponent of the 1/f part must be above 0 and below 2, and this one is 2.5"),
        ("trnoise(0 1n 2 1)", "'trnoise': the exponent of the 1/f part must be above 0 and below 2, and this one is 2"),
        ("trnoise(0 1n 0 1)", "'trnoise': the exponent of the 1/f part must be above 0 and below 2, and this one is 0"),
        (
            "trnoise(0 0.2p 1 1)",
            "'trnoise': the 1/f part would need 5000002 values (stop time / step), and up to 2097152 are made: use a longer step or \
             leave the 1/f part out",
        ),
        (
            "trnoise(0 0 0 0 1 1f 1f)",
            "'trnoise': the steps would change the level more than 2097152 times until the stop time: use longer capture and emission times",
        ),
        ("trrandom(1)", "'trrandom' takes 2 to 5 values, not 1"),
        ("trrandom(7 1n)", "'trrandom' needs a type from 1 to 4 (uniform, normal, exponential, Poisson), and this one has 7"),
        ("trrandom(1.5 1n)", "'trrandom' needs a type from 1 to 4 (uniform, normal, exponential, Poisson), and this one has 1.5"),
        ("trrandom(1 0)", "'trrandom' needs a time step above 0"),
        ("trrandom(1 -1n)", "'trrandom' needs a time step above 0"),
        ("trrandom(1 1n -1n)", "'trrandom': the delay must not be negative"),
        ("trrandom(3 1n 0 0)", "'trrandom' of type 3 needs a mean above 0"),
        ("trrandom(4 1n 0 -2)", "'trrandom' of type 4 needs a mean above 0 and up to 500, and this one has -2"),
        ("trrandom(4 1n 0 1000)", "'trrandom' of type 4 needs a mean above 0 and up to 500, and this one has 1000"),
        ("pat(1 0 0 1n 1n 1n b01)", "'pat' sources are not supported"),
    ] {
        assert_eq!(error(&format!("v1 a 0 {text}\n.tran 1n 1u")), format!("test.cir:2: {message}"), "{text}");
    }
}
