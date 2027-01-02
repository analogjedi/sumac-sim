/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Model cards: which one an element gets, what is on it, and random numbers.

mod common;

use common::*;
use sumac_circuit::{Circuit, ModelCard, ModelKind};
use sumac_netlist::{BinWidth, Deck, Dialect, Variant};
use std::path::Path;

fn card<'c>(c: &'c Circuit, name: &str) -> &'c ModelCard {
    &c.models[device(c, name).model.unwrap_or_else(|| panic!("{name} has no model")) as usize]
}

/// Card 0: L 0.1 to 0.2, W 1 to 2. Card 1: L 0.2 to 0.4, W 1 to 2.
/// Card 2: L 0.1 to 0.4, W 2 to 4. All in um.
const BINS: &str = "
.option scale=1u
.model n.0 nmos level=54 lmin=0.1e-6 lmax=0.2e-6 wmin=1e-6 wmax=2e-6
.model n.1 nmos level=54 lmin=0.2e-6 lmax=0.4e-6 wmin=1e-6 wmax=2e-6
.model n.2 nmos level=54 lmin=0.1e-6 lmax=0.4e-6 wmin=2e-6 wmax=4e-6
";

fn bin_of(size: &str, width: BinWidth) -> Result<String, String> {
    let dialect = Dialect { bin_width: width, ..Dialect::default() };
    let deck = format!("title{BINS}m1 d g s b n {size}");
    let c = Deck::parse(&deck, Path::new("test.cir"), &dialect).and_then(|d| d.elaborate(&Variant::default()));
    c.map(|c| card(&c, "m1").name.clone()).map_err(|e| e.message)
}

#[test]
fn the_size_chooses_the_card() {
    let bin = |size: &str| bin_of(size, BinWidth::PerFinger);
    assert_eq!(bin("l=0.15 w=1.5").unwrap(), "n.0");
    assert_eq!(bin("l=0.3 w=1.5").unwrap(), "n.1");
    assert_eq!(bin("l=0.3 w=3").unwrap(), "n.2");
    // Of two cards that share an edge, the last one is used.
    assert_eq!(bin("l=0.2 w=1.5").unwrap(), "n.1");
    assert_eq!(bin("l=0.2 w=2").unwrap(), "n.2");
    // The outermost sizes are legal, and so is an error of rounding.
    assert_eq!(bin("l=0.4 w=4").unwrap(), "n.2");
    assert_eq!(bin("l=0.0995 w=0.9995").unwrap(), "n.0");
    assert_eq!(
        bin("l=0.05 w=1.5").unwrap_err(),
        "model 'n' has no card for l = 0.05 um, w = 1.5 um: at this width l can be 0.1 to 0.4 um"
    );
    let gap = ".model n.0 nmos lmin=0 lmax=1 wmin=1u wmax=2u\n.model n.1 nmos lmin=0 lmax=1 wmin=3u wmax=4u\nm1 d g s b n l=1u nf=2 w=5u";
    assert_eq!(error(gap), "test.cir:4: model 'n' has no card for l = 1 um, w = 2.5 um per finger: at this length w can be 1 to 4 um per finger, with gaps");
    assert_eq!(bin("l=0.05 w=5").unwrap_err(), "model 'n' has no card for l = 0.05 um, w = 5 um: both are outside its range");
    assert_eq!(bin("l=0.2").unwrap_err(), "needs both l and w to choose among the cards of model 'n'");
}

#[test]
fn width_of_one_finger_or_of_all() {
    let bin = |size: &str, width| bin_of(size, width).unwrap();
    assert_eq!(bin("l=0.15 w=3 nf=2", BinWidth::PerFinger), "n.0");
    assert_eq!(bin("l=0.15 w=3 nf=2", BinWidth::Total), "n.2");
    assert_eq!(bin("l=0.15 w=3", BinWidth::PerFinger), "n.2");
    // An element can say what it wants.
    assert_eq!(bin("l=0.15 w=3 nf=2 wnflag=0", BinWidth::PerFinger), "n.2");
    assert_eq!(bin("l=0.15 w=3 nf=2 wnflag=1", BinWidth::Total), "n.0");
    let c = circuit(&format!("{BINS}.option wnflag=0\nm1 d g s b n l=0.15 w=3 nf=2"));
    assert_eq!(card(&c, "m1").name, "n.2");
    assert!(device(&c, "m1").params.get("wnflag").is_none());
}

/// Sizes written as plain numbers on the line that calls a transistor's
/// subcircuit are compared in single precision, as in ngspice and with the same
/// effect for the same decks.
#[test]
fn edges_depend_on_how_the_size_is_written() {
    let bin = |call: &str| {
        let c = circuit(&format!(
            ".option scale=1u\n.param nominal=0.65
.subckt fet d g s b l=1 w=1 nf=1\nm1 d g s b n l={{l}} w={{w}} nf={{nf}}
.model n.0 nmos level=54 lmin=1e-7 lmax=1e-6 wmin=0.6e-6 wmax=0.65e-6
.model n.1 nmos level=54 lmin=1e-7 lmax=1e-6 wmin=0.65e-6 wmax=0.7e-6\n.ends
x1 d g s b fet l=0.15 {call}"
        ));
        card(&c, "x1.m1").name.clone()
    };
    // 1e-6 times 0.65 is below 0.65e-6 in single precision.
    assert_eq!(bin("w=0.65"), "n.0");
    assert_eq!(bin("w={0.65}"), "n.1");
    assert_eq!(bin("w=nominal"), "n.1");
    assert_eq!(bin("w=0.66"), "n.1");
    assert_eq!(bin("w=1.3 nf=2"), "n.0");
    // ngspice refuses the largest legal size if it is written as a number.
    assert_eq!(bin("w=0.7"), "n.1");
}

#[test]
fn a_card_can_be_named_directly() {
    let c = circuit(&format!("{BINS}m1 d g s b n.0 l=0.15 w=1.5\nm2 d g s b n.0 l=0.3 w=1.5"));
    assert_eq!((card(&c, "m1").name.as_str(), card(&c, "m2").name.as_str()), ("n.0", "n.0"));
    // ngspice would not accept this size. There is no better card to offer.
    assert_eq!(c.warnings, ["test.cir:8: model 'n.0' is made for l = 0.1 to 0.2 um and w = 1 to 2 um, not for l = 0.3 um, w = 1.5 um"]);
}

/// A card that is named directly need not give all four limits. Those that it gives are compared with what the line
/// says, and only with that.
#[test]
fn the_limits_that_a_card_gives_are_compared() {
    let warnings = |limits: &str, size: &str| circuit(&format!(".model n nmos {limits}\nm1 d g s b n {size}")).warnings;
    for (limits, size, message) in [
        ("lmin=1u lmax=5u", "l=20u w=100u", "l = 1 to 5 um, not for l = 20 um"),
        ("lmin=1u lmax=5u", "l=20u", "l = 1 to 5 um, not for l = 20 um"),
        ("lmin=1u", "l=0.5u w=1u", "l from 1 um on, not for l = 0.5 um"),
        ("wmax=5u", "l=1u w=6u", "w up to 5 um, not for w = 6 um"),
        ("wmax=5u", "l=1u w=12u nf=2", "w up to 5 um, not for w = 6 um per finger"),
        ("lmax=5u wmin=1u", "l=9u w=2u", "l up to 5 um and w from 1 um on, not for l = 9 um, w = 2 um"),
        ("lmin=1u lmax=5u", "l=9u w=2u nf=2", "l = 1 to 5 um, not for l = 9 um"),
        ("lmin=1u lmax=5u wmin=1u wmax=5u", "l=9u", "l = 1 to 5 um, not for l = 9 um"),
    ] {
        assert_eq!(warnings(limits, size), [format!("test.cir:3: model 'n' is made for {message}")], "{limits}, {size}");
    }
    for (limits, size) in [
        ("lmin=1u lmax=5u", "l=5u w=100u"),
        ("lmin=1u lmax=5u", "l=4.9995u"),
        ("lmin=1u lmax=5u", "w=100u"),
        ("lmin=1u lmax=5u", ""),
        ("lmin=1u", "l=1"),
        ("wmax=5u", "l=1u w=8u nf=2"),
    ] {
        assert!(warnings(limits, size).is_empty(), "{limits}, {size}: {:?}", warnings(limits, size));
    }
}

#[test]
fn only_numbered_cards_are_bins() {
    let c = circuit(".model n.x nmos level=1 lmin=0 lmax=1 wmin=0 wmax=1\n.model n nmos level=2\nm1 a a a a n l=1u w=1u");
    assert_eq!(card(&c, "m1").params.get("level"), Some(2.0));
    // The numbering need not start at 0, nor be complete.
    let c = circuit(".model n.7 nmos level=7 lmin=0 lmax=1 wmin=0 wmax=1\nm1 a a a a n l=1u w=1u");
    assert_eq!(card(&c, "m1").name, "n.7");
}

#[test]
fn models_belong_to_the_subcircuit_that_defines_them() {
    let deck = ".model rm r rsh=1\n.subckt a p\nr1 p 0 rm l=1 w=1\n.model rm r rsh=2\n.ends\n.subckt b p\nr1 p 0 rm l=1 w=1\nx1 p c\n.model rm r rsh=3\n.ends\n.subckt c p\nr1 p 0 rm l=1 w=1\n.ends\nx1 n a\nx2 n b\nr1 n 0 rm l=1 w=1";
    let c = circuit(deck);
    let sheet = |name: &str| card(&c, name).params.get("rsh").unwrap();
    // A subcircuit does not see the models of the one that calls it.
    assert_eq!(["r1", "x1.r1", "x2.r1", "x2.x1.r1"].map(sheet), [1.0, 2.0, 3.0, 1.0]);
}

#[test]
fn equal_cards_are_shared() {
    let deck = ".subckt fet d l=1 w=1 mult=1\nm1 d d 0 0 n l=l w=w\n.model n.0 nmos level=54 lmin=0 lmax=1 wmin=0 wmax=1 vth0={0.4+slope/sqrt(l*w*mult)} toxe=4n k1='slope*w'\n.ends\nx1 a fet\nx2 a fet mult=4\nx3 a fet l=1 w=1\n.option scale=1u\n";
    let c = circuit(&format!(".param slope=0\n{deck}"));
    assert_eq!(c.models.len(), 1);
    let c = circuit(&format!(".param slope=0.1\n{deck}"));
    assert_eq!(c.models.len(), 2);
    let vth: Vec<f64> = ["x1.m1", "x2.m1", "x3.m1"].iter().map(|m| card(&c, m).params.get("vth0").unwrap()).collect();
    assert_eq!(vth, [0.4 + 0.1, 0.4 + 0.1 / 2.0, 0.4 + 0.1]);
}

#[test]
fn numbers_on_cards() {
    let c = circuit(".model n nmos level = 5.400000e+1 version = 4.5 binunit = 2.0e0 (vth0 = 0.4 k1=0.5)\n+ u0 = '2*0.03' tox = {4n} mobmod=0 vth0=0.45\nm1 a a a a n l=1u w=1u");
    let m = card(&c, "m1");
    let get = |p: &str| m.params.get(p).unwrap();
    assert_eq!((m.kind, get("level"), get("version"), get("binunit")), (ModelKind::Nmos, 54.0, 4.5, 2.0));
    // The last value counts.
    assert_eq!((get("vth0"), get("k1"), get("u0")), (0.45, 0.5, 0.06));
    // Versions have their digits after the first point run together.
    let version = |v: &str| card(&circuit(&format!(".model n nmos version={v}\nm1 a a a a n l=1u w=1u")), "m1").params.get("version").unwrap();
    assert_eq!([version("4.5.0"), version("4.6.1"), version("3.2.4"), version("4.62")], [4.5, 4.61, 3.24, 4.62]);
}

#[test]
fn mistakes_about_models() {
    let rest = "\n.model rm r rsh=1\n.model dm d\n.model qn npn\n.model n.0 nmos lmin=0 lmax=1 wmin=0\n.model odd nmos k1=1 2";
    let cases = [
        ("d1 a 0 dn", "unknown model 'dn' (did you mean 'dm'?)"),
        ("d1 a 0 rm", "model 'rm' describes a resistor, not a diode"),
        ("s1 a b c d rm", "model 'rm' describes a resistor, not a voltage-controlled switch"),
        ("m1 a a a a n l=1 w=1", "no card of model 'n' has all of lmin, lmax, wmin and wmax"),
        ("m1 a a a a", "'m1' has no model"),
        ("d1 a 0", "'d1' has no model"),
        ("q1 a b c d e f g", "unknown model 'e'"),
        ("r1 a 0 xx", "'xx' is neither a value, nor a parameter, nor a model"),
        ("d1 a 0 dm 1 2", "unexpected '2' in the description of 'd1'"),
        ("m1 a a a a n.0 l=1 w=1 vth0=2", "'m1' has no parameter 'vth0'"),
        (".model x", "expected '.model name type (...)'"),
    ];
    let cases = cases.map(|(card, message)| (format!("{card}{rest}"), format!("test.cir:2: {message}")));
    check_errors(&cases.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>());
    check_errors(&[(&format!("m1 a a a a odd{rest}"), "test.cir:7: expected 'name = value' in model 'odd', not '2'")]);
    // A type that is not known only matters if it is used.
    check_errors(&[
        ("r1 a 0 x\n.model x y", "test.cir:3: models of type 'y' are not supported (needed for 'x')"),
        // With three nodes, as power transistors are written, and with a type that no program has.
        ("m1 d g 0 x\n.model x vdmoz(vto=3)", "test.cir:3: models of type 'vdmoz' are not supported (needed for 'x')"),
        ("m1 d g 0 x l=1u\n.model x nmos level=8", "test.cir:2: 'm1' needs a drain, a gate, a source, a bulk and a model"),
        ("m1 d g 0 0", "test.cir:2: 'm1' has no model"),
    ]);
    assert!(circuit("r1 a 0 1\n.model x y").warnings.is_empty());
    check_warnings(&[(
        "r1 a 0 rm l=1 w=1\n.model rm r rsh=1\n.model rm r rsh=2",
        "test.cir:4: model 'rm' is already defined at test.cir:3: this one is ignored",
    )]);
    // Inside a subcircuit, missing and unsupported models name both the model and the kit device.
    check_errors(&[
        (
            ".subckt sg13_lv_nmos d g s b w=1u l=0.13u\nnsg13 d g s b sg13g2_lv_nmos_psp_rf w=w l=l\n.ends\n.model sg13g2_lv_nmos_psp_rf pspnqs103va type=1\nxm1 d g 0 0 sg13_lv_nmos",
            "test.cir:5: models of type 'pspnqs103va' are not supported (needed for 'sg13g2_lv_nmos_psp_rf' in subcircuit 'sg13_lv_nmos') (in xm1)",
        ),
        (
            ".subckt sg13_lv_nmos d g s b w=1u l=0.13u\nnsg13 d g s b sg13g2_lv_nmos_psp w=w l=l\n.ends\nxm1 d g 0 0 sg13_lv_nmos",
            "test.cir:3: unknown model 'sg13g2_lv_nmos_psp' in subcircuit 'sg13_lv_nmos' (in xm1)",
        ),
        (
            ".subckt rsil a b bn w=1u l=1u\nr1 a b rmod_missing w=w l=l\n.ends\nxr1 a 0 0 rsil",
            "test.cir:3: 'rmod_missing' is neither a value, nor a parameter, nor a model in subcircuit 'rsil' (in xr1)",
        ),
        (
            ".subckt dantenna a b\nd1 a b dmod_missing\n.ends\nxd1 a 0 dantenna",
            "test.cir:3: unknown model 'dmod_missing' in subcircuit 'dantenna' (in xd1)",
        ),
        (
            ".subckt odd_va a b\n.model dm d\nn1 a b dm\n.ends\nx1 a 0 odd_va",
            "test.cir:4: 'n1': an N element takes a model of type psp103va, and 'dm' in subcircuit 'odd_va' describes a diode (in x1)",
        ),
        (
            "n1 a 0",
            "test.cir:2: 'n1' needs 4 nodes and a model of type psp103va",
        ),
        (
            ".model np psp103va type=1\nn1 d g 0 np w=1u l=0.13u",
            "test.cir:3: 'n1' needs 4 nodes, but has 3",
        ),
        (
            ".model np psp103va type=1\nn1 d g 0 0 0 np w=1u l=0.13u",
            "test.cir:3: 'n1' needs 4 nodes, but has 5",
        ),
        (
            ".model np psp103va type=1\nn1 d g 0 0 x1 x2 x3 np w=1u l=0.13u",
            "test.cir:3: 'n1' needs 4 nodes, but has 7",
        ),
        (
            ".model np nmos level=1\nn1 d g 0 0 np w=1u l=0.13u",
            "test.cir:3: 'n1': an N element takes a model of type psp103va, and 'np' describes a MOSFET",
        ),
        (
            ".model np psp103va type=1\nn1 d g 0 0 np extra w=1u l=0.13u",
            "test.cir:3: unexpected 'extra' in the description of 'n1'",
        ),
    ]);
}

#[test]
fn psp103va_elements_and_bins() {
    let deck = "
.option scale=1u
.model np.0 psp103va type=1 swgeo=2 lmin=0.1e-6 lmax=0.3e-6 wmin=0.15e-6 wmax=2e-6
.model np.1 psp103va type=1 swgeo=2 lmin=0.3e-6 lmax=10e-6 wmin=0.15e-6 wmax=10e-6
.subckt sg13_lv_nmos d g s b w=1u l=0.13u ng=2 m=3 trise=15
nsg13 d g s b np w=w l=l nf='ng' mult='m' as=0.36p ad=0.19p ps=2.68u pd=1.76u dta=trise ngcon=2 delvto=1m factuo=1.05
.ends
xm1 d g 0 0 sg13_lv_nmos w=2u l=0.13u
xm2 d g 0 0 sg13_lv_nmos w=4u l=0.5u
";
    let c = circuit(deck);
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    assert_eq!(card(&c, "xm1.nsg13").kind, ModelKind::Psp103va);
    assert_eq!(card(&c, "xm1.nsg13").name, "np.0");
    assert_eq!(card(&c, "xm2.nsg13").name, "np.1");
    assert_eq!(param(&c, "xm1.nsg13", "w"), 2e-6);
    assert_eq!(param(&c, "xm1.nsg13", "l"), 0.13e-6);
    assert_eq!(param(&c, "xm1.nsg13", "nf"), 2.0);
    assert_eq!(param(&c, "xm1.nsg13", "mult"), 3.0);
    assert_eq!(param(&c, "xm1.nsg13", "dta"), 15.0);
    assert_eq!(param(&c, "xm1.nsg13", "delvto"), 1e-3);
    assert_eq!(param(&c, "xm1.nsg13", "factuo"), 1.05);
}

// ---- Random numbers

fn with_seed(deck: &str, seed: u64) -> Circuit {
    variant(deck, &Variant { seed: Some(seed), ..Variant::default() }).unwrap()
}

#[test]
fn a_global_parameter_is_drawn_once_per_run() {
    // ngspice draws again at each use, which would make a process variation a
    // mismatch.
    let deck = ".param shift={agauss(0,1,1)} twice={2*shift}\n.subckt s a\nr1 a 0 r={100+shift}\nr2 a 0 r={200+twice}\n.ends\nx1 a s\nx2 a s\nr0 a 0 r={100+shift}";
    let c = with_seed(deck, 1);
    let r = |name: &str| param(&c, name, "r");
    assert_eq!([r("x1.r1"), r("x2.r1")], [r("r0"); 2]);
    assert_eq!(r("x1.r2"), 200.0 + 2.0 * (r("r0") - 100.0));
    assert_ne!(r("r0"), 100.0);
}

#[test]
fn inside_an_instance_each_occurrence_is_drawn_for_itself() {
    let deck = ".subckt fet d\nm1 d d 0 0 n l=1u w=1u\n.model n nmos vth0={agauss(0.4,0.1,3)} k1={agauss(0.4,0.1,3)} k2={agauss(0,1,1)-agauss(0,1,1)}\n.ends\n.subckt pair d\nx1 d fet\nx2 d fet\n.ends\nx1 a pair\nx2 a pair";
    let c = with_seed(deck, 1);
    let cards: Vec<_> = ["x1.x1", "x1.x2", "x2.x1", "x2.x2"].iter().map(|x| card(&c, &format!("{x}.m1")).params.clone()).collect();
    let mut all: Vec<f64> = cards.iter().flat_map(|p| [p.get("vth0").unwrap(), p.get("k1").unwrap(), p.get("k2").unwrap()]).collect();
    all.sort_by(f64::total_cmp);
    assert!(all.windows(2).all(|w| w[0] != w[1]), "{all:?}");
    // Nominal value plus a third of 0.1 times a normal number.
    assert!(cards.iter().all(|p| (p.get("vth0").unwrap() - 0.4).abs() < 0.2));
}

#[test]
fn a_seed_always_gives_the_same_circuit() {
    let deck = ".param a={gauss(1,0.1,1)}\nr1 a 0 r={a}\nr2 a 0 r={aunif(1,0.5)}\n.model n nmos vth0={agauss(0.4,0.1,3)}\nm1 a a 0 0 n l=1u w=1u";
    let numbers = |seed: u64, more: &str| {
        let c = with_seed(&format!("{deck}{more}"), seed);
        (param(&c, "r1", "r"), param(&c, "r2", "r"), card(&c, "m1").params.get("vth0").unwrap())
    };
    let one = numbers(1, "");
    assert_eq!(one, numbers(1, ""));
    // Whatever else is in the netlist.
    assert_eq!(one, numbers(1, "\nr3 a 0 r={agauss(1,0.1,1)}\n.param b={agauss(1,0.1,1)}"));
    let two = numbers(2, "");
    assert!(one.0 != two.0 && one.1 != two.1 && one.2 != two.2);
    // The seed can be an option, and 1 is the default.
    assert_eq!(param(&circuit(&format!("{deck}\n.option seed=2")), "r1", "r"), two.0);
    assert_eq!(param(&circuit(deck), "r1", "r"), one.0);
}

#[test]
fn spread_of_random_numbers() {
    let resistors: String = (0..4000).map(|k| format!("rg{k} a 0 r={{agauss(1000,30,3)}}\nru{k} a 0 r={{aunif(1000,30)}}\nrl{k} a 0 r={{limit(1000,30)}}\nrr{k} a 0 r={{gauss(1000,0.03,3)}}\n")).collect();
    let c = circuit(&resistors);
    let sample = |kind: &str| (0..4000).map(|k| param(&c, &format!("{kind}{k}"), "r") - 1000.0).collect::<Vec<f64>>();
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let deviation = |v: &[f64]| (v.iter().map(|x| x * x).sum::<f64>() / v.len() as f64).sqrt();
    for kind in ["rg", "rr"] {
        let v = sample(kind);
        // Ten standard errors wide.
        assert!(mean(&v).abs() < 1.6 && (deviation(&v) - 10.0).abs() < 1.2, "{} {}", mean(&v), deviation(&v));
    }
    let v = sample("ru");
    assert!(mean(&v).abs() < 2.8 && (deviation(&v) - 30.0 / 3f64.sqrt()).abs() < 1.0 && v.iter().all(|x| x.abs() <= 30.0));
    assert!(sample("rl").iter().all(|x| x.abs() == 30.0));
}
