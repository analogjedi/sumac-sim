/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Elements and the ways to write them. Expected numbers were obtained from
//! ngspice 47 in HSPICE mode, unless a test says why Sumac differs.

mod common;

use common::*;
use sumac_circuit::{Kind, ModelKind, Quantity};

/// Resistance of `r1` for a line and the cards it needs.
fn ohms(line: &str) -> f64 {
    let c = circuit(&format!("{line}\n.model rm r rsh=100 res=77\n.model short r rsh=0.1"));
    param(&c, "r1", "r")
}

#[test]
fn resistors_with_a_value() {
    let same = ["r1 a 0 1.5k", "r1 a 0 r=1.5k", "r1 a 0 R = 1.5K", "r1 a 0 '1500'", "r1 a 0 {1.5k}", "r1 a 0 1.5kOhm", "r1 a 0 resistance=1500", "r1 (a, 0) 1.5k", "r1 a 0 1.5k tc1=0"];
    for line in same {
        assert_eq!(ohms(line), 1500.0, "{line}");
    }
    let c = circuit("r1 a 0 1k tc1=1m tc2 = 2u ac=500 m=2 temp=50 noisy=0\nr2 a 0 1k tc=1m,2u\nr3 a 0 1k tc=1m dtemp=5");
    for (name, value) in [("r", 1e3), ("tc1", 1e-3), ("tc2", 2e-6), ("ac", 500.0), ("m", 2.0), ("temp", 50.0), ("noisy", 0.0)] {
        assert_eq!(param(&c, "r1", name), value);
    }
    assert_eq!((param(&c, "r2", "tc1"), param(&c, "r2", "tc2")), (1e-3, 2e-6));
    assert_eq!((param(&c, "r3", "tc1"), param(&c, "r3", "dtemp")), (1e-3, 5.0));
}

/// Layout extractors write `noise=0`, and ngspice reads `tc=` with two numbers.
#[test]
fn other_spellings_for_resistors() {
    let c = circuit("r1 a 0 1k noise=0\nr2 a 0 1k tc=1m 2u noise=1 m=2\nr3 a 0 tc = 1m -2u r=1k\nr4 a 0 1k tc=1m noisy=1 noise=0");
    assert_eq!((param(&c, "r1", "noisy"), param(&c, "r2", "noisy"), param(&c, "r4", "noisy")), (0.0, 1.0, 0.0));
    assert_eq!((param(&c, "r2", "tc1"), param(&c, "r2", "tc2"), param(&c, "r2", "m")), (1e-3, 2e-6, 2.0));
    assert_eq!((param(&c, "r3", "tc1"), param(&c, "r3", "tc2"), param(&c, "r3", "r")), (1e-3, -2e-6, 1e3));
    // Only for resistors, and only a number.
    check_errors(&[
        ("c1 a 0 1p tc=1m 2u", "test.cir:2: unexpected '2u' in the description of 'c1'"),
        ("r1 a 0 1k tc=1m x", "test.cir:2: unexpected 'x' in the description of 'r1'"),
    ]);
    // Of the elements described by expressions, only resistors make noise.
    let live = "test.cir:2: the noise of elements described by expressions is not simulated";
    check_warnings(&[("b1 a 0 i='1m*v(a)' noisy=1", live)]);
}

/// A resistor whose value is an equation of voltages is a source for the simulator. Its
/// noise needs the resistance, the model if there is one, and what the line says.
#[test]
fn noise_of_resistors_with_an_equation() {
    let given = |cards: &str| -> Vec<(String, f64)> {
        let c = circuit(&format!("v1 a 0 1\n.noise v(a) v1 dec 1 1 10\n{cards}"));
        assert_eq!(c.warnings, [""; 0], "{cards}");
        let d = device(&c, "r1");
        assert_eq!((d.kind, d.model.is_some()), (Kind::BehavioralI, cards.contains("rm")), "{cards}");
        // All copies together, at 0 V as well.
        let ohms = d.behavior.as_ref().unwrap().resistance.as_ref().unwrap();
        for v in [0.0, 2.0] {
            close!(ohms.value(&[v]), (1e3 + v) / d.params.get_or("copies", 1.0));
        }
        d.params.iter().map(|(n, v)| (n.to_string(), v)).collect()
    };
    let list = |l: &[(&str, f64)]| -> Vec<(String, f64)> { l.iter().map(|(n, v)| (n.to_string(), *v)).collect() };
    assert_eq!(given("r1 a 0 r='1k+v(a)'"), []);
    assert_eq!(given("r1 a 0 r='1k+v(a)' noisy=0 l=1u"), list(&[("noisy", 0.0), ("l", 1e-6)]));
    assert_eq!(given("r1 a 0 r='1k+v(a)' noise=1"), list(&[("noisy", 1.0)]));
    let card = ".model rm r noise=1 kf=1e-20\n.option scale=1u";
    let all = given(&format!("r1 a 0 rm r='1k+v(a)' l=2 w=1 dtemp=5 m=3\n{card}"));
    assert_eq!(all, list(&[("l", 2e-6), ("w", 1e-6), ("dtemp", 5.0), ("copies", 3.0)]));
    assert_eq!(given(&format!("r1 a 0 rm r='1k+v(a)' noise=0 temp=50\n{card}")), list(&[("noisy", 0.0), ("temp", 50.0)]));
    // No copies, no noise. Nor do other elements make any that have an equation.
    for line in ["r1 a 0 rm r='1k+v(a)' m=0", "g1 a 0 cur='1m*v(a)'", "b1 a 0 i='1m*v(a)'", "e1 a 0 vol='2*v(a)'", "c1 a 0 q='1p*v(a)'"] {
        let c = circuit(&format!("{line}\n{card}"));
        assert!(c.devices[0].behavior.as_ref().unwrap().resistance.is_none() && c.devices[0].model.is_none(), "{line}");
    }
}

#[test]
fn resistors_with_a_model() {
    // Values are left to the device, as they depend on its model card.
    let c = circuit(".option scale=1u\nr1 a 0 rm l=2 w=1\nr2 a 0 rm\nr3 a 0 1k rm\nr4 a 0 rm 2k\nr5 a 0 rm r={3k} tc1=1m\nr6 a 0 rm w='1' l={w}\n.model rm r rsh=100 dw=0.1u\n.param w=5");
    let r = |name: &str| device(&c, name).params.get("r");
    assert_eq!([r("r1"), r("r2"), r("r3"), r("r4"), r("r5")], [None, None, Some(1e3), Some(2e3), Some(3e3)]);
    close!(param(&c, "r1", "l"), 2e-6);
    close!(param(&c, "r6", "l"), 5e-6);
    assert!(c.devices.iter().all(|d| d.model == Some(0)));
    assert_eq!((c.models.len(), c.models[0].kind), (1, ModelKind::R));
}

#[test]
fn resistances_that_depend_on_voltages_become_currents() {
    let c = circuit("v1 a 0 2\nr1 a b r='1k*(1+0.5*v(a,b))' m=2\nr2 b 0 1k\nr3 a 0 {1k+temper-27+0*v(a)} tc1=1m");
    assert_eq!(device(&c, "r1").kind, Kind::BehavioralI);
    let s = solve(&c);
    let across = 2.0 - s.v("b");
    close!(across / (1e3 * (1.0 + 0.5 * across)) * 2.0, s.v("b") / 1e3);
    // One that only depends on the temperature is still a resistor.
    assert_eq!(device(&circuit("r1 a 0 r='1k+temper'"), "r1").kind, Kind::Resistor);
    // The resistance itself is there, too: 3 V across two in parallel, each of 2.5 kOhm.
    let ohms = |name: &str| device(&c, name).behavior.as_ref().unwrap().resistance.as_ref().map(|r| r.value(&[5.0, 2.0]));
    close!(ohms("r1").unwrap(), 1250.0);
    let none = circuit("r1 a 0 r='1k+v(a)' m=0\nb1 a 0 i='v(a)/1k'");
    assert!(["r1", "b1"].iter().all(|name| device(&none, name).behavior.as_ref().unwrap().resistance.is_none()));
}

#[test]
fn resistances_with_voltages_and_temperature_coefficients() {
    // 100 K above the reference temperature.
    let hot = "v1 a 0 1\n.option tnom=27\n.temp 127\n";
    let i = |line: &str| -solve(&circuit(&format!("{hot}{line}"))).i("v1");
    close!(i("r1 a 0 r='1k+0*v(a)' tc1=1m tc2=1u"), 1e-3 / 1.11);
    close!(i("r1 a 0 r='1k+0*v(a)' tc1=1m temp=37"), 1e-3 / 1.01);
    close!(i("r1 a 0 r='1k+0*v(a)' tc1=1m dtemp=100"), 1e-3 / 1.2);
    close!(i("r1 a 0 r='1k+0*v(a)' tce=1"), 1e-3 / 1.01f64.powf(100.0));
    // Those of a model count as well. ngspice forgets them.
    let c = circuit(&format!("{hot}r1 a 0 rm r='1k+0*v(a)'\n.model rm r tc1=1m tnom=77"));
    close!(-solve(&c).i("v1"), 1e-3 / 1.05);
    assert_eq!(c.warnings, ["test.cir:5: the temperature coefficients of model 'rm' count here, although ngspice ignores them"]);
    // The switch for self-heating does nothing, and 0 means off.
    let c = circuit("r1 a 0 rm r='1k+v(a)'\nr2 a 0 r0 r='1k+v(a)'\n.model rm r sw_et=1\n.model r0 r sw_et=0");
    assert_eq!(c.warnings, ["test.cir:2: model 'rm': 'sw_et' is ignored, as in ngspice: self-heating is not simulated"]);
}

#[test]
fn capacitors() {
    let c = circuit(".option scale=1u\n.param mm_ok=1\nc1 a 0 1p\nc2 a 0 c='2p' ic=0.5\nc3 a 0 cm w=1 l=2 scale='1+0.25*mm_ok'\nc4 a 0 1p cm\nc5 a 0 3p tc1=1m tc2=2u m=3 scale=1.5\nc6 a 0 cap=1f\n.model cm c cox=1m capsw=1n");
    assert_eq!((param(&c, "c1", "c"), param(&c, "c2", "c"), param(&c, "c2", "ic")), (1e-12, 2e-12, 0.5));
    close!(param(&c, "c3", "w"), 1e-6);
    close!(param(&c, "c3", "l"), 2e-6);
    close!(param(&c, "c3", "scale"), 1.25);
    assert_eq!((device(&c, "c4").model, param(&c, "c4", "c")), (Some(0), 1e-12));
    assert_eq!(
        (param(&c, "c5", "tc1"), param(&c, "c5", "tc2"), param(&c, "c5", "m"), param(&c, "c5", "scale")),
        (1e-3, 2e-6, 3.0, 1.5),
    );
    assert_eq!(param(&c, "c6", "c"), 1e-15);
}

#[test]
fn a_charge_that_depends_on_voltages() {
    let c = circuit("c1 a b q='1p*v(a,b)+2p*v(a,b)**2' m=3");
    let d = device(&c, "c1");
    assert_eq!((d.kind, nodes(&c, "c1")), (Kind::BehavioralQ, vec!["a".to_string(), "b".to_string()]));
    let law = d.behavior.as_ref().unwrap();
    assert_eq!(law.inputs, [Quantity::Voltage(node(&c, "a")), Quantity::Voltage(node(&c, "b"))]);
    let mut slopes = [0.0; 2];
    close!(law.program.eval(&[2.5, 0.5], &mut slopes), 3.0 * (2e-12 + 8e-12));
    close!(slopes[0], 3.0 * 9e-12);
    close!(slopes[1], -3.0 * 9e-12);
}

#[test]
fn a_capacitance_that_depends_on_voltages() {
    // i = c(v) dv/dt, which is not the derivative of c(v) v. A capacitor of its
    // own supplies dv/dt.
    let c = circuit("c1 a 0 c='1p*(1+v(a))' m=2\nv1 a 0 0.5");
    let kinds = ["c1#v", "c1#i", "c1#c", "c1"].map(|n| device(&c, n).kind);
    assert_eq!(kinds, [Kind::Vcvs, Kind::VSource, Kind::Capacitor, Kind::BehavioralI]);
    assert_eq!(nodes(&c, "c1#v"), ["c1#copy", "0", "a", "0"]);
    let law = device(&c, "c1").behavior.as_ref().unwrap();
    assert_eq!(law.inputs.len(), 2);
    // With 1 V/ns, the 1 pF reference draws 1 mA.
    let inputs: Vec<f64> = law.inputs.iter().map(|q| if matches!(q, Quantity::Voltage(_)) { 0.5 } else { 1e-3 }).collect();
    close!(law.program.value(&inputs), 2.0 * 1.5e-12 * 1e9);

    let scaled = circuit("c1 a 0 c='1p*(1+v(a))' scale=1.25 m=2\nv1 a 0 0.5");
    let law = device(&scaled, "c1").behavior.as_ref().unwrap();
    let inputs: Vec<f64> = law.inputs.iter().map(|q| if matches!(q, Quantity::Voltage(_)) { 0.5 } else { 1e-3 }).collect();
    close!(law.program.value(&inputs), 2.0 * 1.25 * 1.5e-12 * 1e9);
}

#[test]
fn inductors() {
    let c = circuit("l1 a 0 1n\nl2 a 0 l='2n' ic=1m\nl3 a 0 3n m=2 tc1=1m tc2=2u");
    assert_eq!((param(&c, "l1", "l"), param(&c, "l2", "l"), param(&c, "l2", "ic")), (1e-9, 2e-9, 1e-3));
    assert_eq!((param(&c, "l3", "m"), param(&c, "l3", "tc1"), param(&c, "l3", "tc2")), (2.0, 1e-3, 2e-6));
}

#[test]
fn diodes() {
    let c = circuit(".option scale=1u\nd1 a 0 dm\nd2 a 0 dm 2 off\nd3 a 0 dm area='w*l*0.5' pj='w+l' m=2\nd4 a 0 dm w=2 l=3 ic=0.6 temp=50\nd5 a 0 dm3 lm=2 wm=3\n.model dm d is=1e-14\n.model dm3 d level=3 xw=0.1 lp=4\n.param w=4 l=5");
    let d = |name: &str, p: &str| device(&c, name).params.get(p);
    assert_eq!(d("d1", "area"), None);
    assert_eq!((d("d2", "area"), d("d2", "off")), (Some(2.0), Some(1.0)));
    // Areas and perimeters are in the units of the model card, sizes are not.
    assert_eq!((d("d3", "area"), d("d3", "pj"), d("d3", "m")), (Some(10.0), Some(9.0), Some(2.0)));
    close!(d("d4", "w").unwrap(), 2e-6);
    close!(d("d4", "l").unwrap(), 3e-6);
    assert_eq!((d("d4", "ic"), d("d4", "temp")), (Some(0.6), Some(50.0)));
    close!(d("d5", "wm").unwrap(), 3e-6);
    // The only lengths on a model card that `scale` applies to.
    let card = &c.models[device(&c, "d5").model.unwrap() as usize];
    close!(card.params.get("xw").unwrap(), 1e-7);
    close!(card.params.get("lp").unwrap(), 4e-6);
}

#[test]
fn bipolar_transistors() {
    let c = circuit("q1 c b e qn\nq2 c b e s qn 2 off\nq3 c b e s qp area=3 areab=4 m=5 ic=0.6,2\n.model qn npn\n.model qp pnp bf=50\nq4 c b e 0 qn {1+1}");
    assert_eq!(nodes(&c, "q1"), ["c", "b", "e", "0"]);
    assert_eq!(nodes(&c, "q2"), ["c", "b", "e", "s"]);
    assert_eq!((param(&c, "q2", "area"), param(&c, "q2", "off")), (2.0, 1.0));
    let q3 = ["area", "areab", "m", "icvbe", "icvce"].map(|p| param(&c, "q3", p));
    assert_eq!(q3, [3.0, 4.0, 5.0, 0.6, 2.0]);
    assert_eq!(param(&c, "q4", "area"), 2.0);
    let kinds: Vec<ModelKind> = c.models.iter().map(|m| m.kind).collect();
    assert_eq!(kinds, [ModelKind::Npn, ModelKind::Pnp]);
}

#[test]
fn mosfets_and_scale() {
    let c = circuit(".option scale=1u\nm1 d g s b n w=2 l=0.15 ad=0.6 as=0.7 pd=4.6 ps=4.7 nrd=0.1 nrs=0.2 nf=2 sa=0.3 sb=0.4 sd=0.5 delvto=10m mulu0=1.1 m=3 off ic=1,2,3\n.model n nmos level=54");
    let m1 = [("w", 2e-6), ("l", 0.15e-6), ("ad", 0.6e-12), ("as", 0.7e-12), ("pd", 4.6e-6), ("ps", 4.7e-6), ("nrd", 0.1), ("nrs", 0.2), ("nf", 2.0), ("sa", 0.3e-6), ("sb", 0.4e-6), ("sd", 0.5e-6), ("delvto", 0.01), ("mulu0", 1.1), ("m", 3.0), ("off", 1.0), ("icvds", 1.0), ("icvgs", 2.0), ("icvbs", 3.0)];
    for (name, value) in m1 {
        close!(param(&c, "m1", name), value);
    }
    assert_eq!(device(&c, "m1").params.len(), m1.len());
}

#[test]
fn switches() {
    let c = circuit("s1 a 0 c 0 sm\ns2 a 0 c 0 sm on\nw1 a 0 v1 wm off\nv1 c 0 1\n.model sm sw vt=0.5 vh=0.1 ron=1 roff=1meg\n.model wm csw it=1m");
    assert_eq!((device(&c, "s1").params.get("on"), param(&c, "s2", "on"), param(&c, "w1", "on")), (None, 1.0, 0.0));
    assert_eq!((nodes(&c, "s1").len(), device(&c, "w1").controls.clone()), (4, vec![3]));
    // Each copy of a current-controlled switch compares its share.
    let c = circuit(".subckt s a\nv1 a b 0\nw1 b 0 v1 wm\n.ends\nx1 a s m=4\n.model wm csw it=1m");
    let names: Vec<&str> = c.devices.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["x1.v1", "x1.w1", "x1.w1#f", "x1.w1#v"]);
    assert_eq!((param(&c, "x1.w1#f", "gain"), device(&c, "x1.w1").controls.clone()), (0.25, vec![3]));
}

/// Voltage of node `o` for lines that also have `a` at 2 V, `b` at 3 V, and
/// 1 mA through `vs`.
fn out(lines: &str) -> f64 {
    let c = circuit(&format!("va a 0 2\nvb b 0 3\nvi c 0 1\nri c d 1k\nvs d 0 0\n{lines}"));
    solve(&c).v("o")
}

#[test]
fn linear_controlled_sources() {
    close!(out("e1 o 0 a b 2\nr1 o 0 1"), -2.0);
    close!(out("e1 (o 0) (a b) 2\nr1 o 0 1"), -2.0);
    close!(out("e1 o 0 vcvs a b gain=2\nr1 o 0 1"), -2.0);
    close!(out("g1 0 o a 0 1m\nr1 o 0 1k"), 2.0);
    close!(out("g1 0 o a 0 1m m=3\nr1 o 0 1k"), 6.0);
    close!(out("f1 0 o vs 5\nr1 o 0 1k"), 5.0);
    close!(out("h1 o 0 vs 5k\nr1 o 0 1k"), 5.0);
    close!(out("h1 o 0 vs {2k+3k}\nr1 o 0 1k"), 5.0);
    // The current through a resistor needs an ammeter, which is supplied.
    close!(out("h1 o 0 ri 5k\nr1 o 0 1k"), 5.0);
    let c = circuit("r1 a 0 1k\nf1 0 b r1 2\nr2 b 0 1k\nv1 a 0 1");
    assert_eq!(nodes(&c, "r1"), ["r1#in", "0"]);
    assert_eq!(nodes(&c, "v_r1"), ["a", "r1#in"]);
}

#[test]
fn polynomials() {
    // In the order p0, p1 a, p2 b, p3 a^2, p4 a b, p5 b^2.
    close!(out("e1 o 0 poly(2) a 0 b 0 1 10 100 1000 1e4 1e5\nr1 o 0 1"), 1.0 + 20.0 + 300.0 + 4e3 + 6e4 + 9e5);
    close!(out("e1 o 0 poly(2) (a,0) (b,0) 1 10 100\nr1 o 0 1"), 321.0);
    close!(out("g1 0 o poly(1) a 0 1m 2m 3m\nr1 o 0 1k"), 1.0 + 4.0 + 12.0);
    close!(out("f1 0 o poly(1) vs 1m 2 3k\nr1 o 0 1k"), 1.0 + 2.0 + 3.0);
    close!(out("h1 o 0 poly(2) vs va 0 1k 2k\nr1 o 0 1k"), 1.0);
    // A single coefficient is the factor, not the constant.
    close!(out("e1 o 0 poly(1) a 0 7\nr1 o 0 1"), 14.0);
}

#[test]
fn sources_given_by_expressions() {
    close!(out("e1 o 0 vol='v(a)*v(b)+1'\nr1 o 0 1"), 7.0);
    close!(out("e1 o 0 value={v(a,b)*2}\nr1 o 0 1"), -2.0);
    close!(out("g1 0 o cur='1m*v(a)'\nr1 o 0 1k"), 2.0);
    close!(out("g1 0 o value = {1m*v(a)} m=2\nr1 o 0 1k"), 4.0);
    close!(out("b1 o 0 v=v(a)+1000*i(vs)\nr1 o 0 1"), 3.0);
    close!(out("b1 0 o i = 1m * v(a) + i(vs)\nr1 o 0 1k"), 3.0);
    close!(out("b1 0 o i={i(ri)*2}\nr1 o 0 1k"), 2.0);
    close!(out("b1 o 0 v=v(a) > 1 ? v(b) : 0\nr1 o 0 1k"), 3.0);
    close!(out("b1 o 0 v='temper'\nr1 o 0 1k"), 27.0);
    close!(out("e1 o 0 a 0 '1+1'\nr1 o 0 1"), 4.0);
    check_errors(&[("e1 o 0 a 0 'v(b)'", "test.cir:2: node voltages change during the simulation and cannot be used in 'v(b)'")]);
}

#[test]
fn random_behavioral_expressions_agree_with_ngspice() {
    let golden = golden_expressions(include_str!("data/behavior.golden"));
    let sources: String = golden.iter().enumerate().map(|(k, (_, e))| format!("b{k} y 0 i={{{e}}}\n")).collect();
    let c = circuit(&format!(".param p1=-0.75 p2=4\nr1 y 0 1\nr2 a b 1\nr3 c d 1\n{sources}"));
    let volts = [("a", 1.5), ("b", -2.25), ("c", 0.125), ("d", 3.0)].map(|(name, v)| (c.find_node(name).unwrap(), v));
    compare_expressions(&golden, |k| {
        let law = device(&c, &format!("b{k}")).behavior.as_ref().unwrap();
        let inputs = law.inputs.iter().map(|q| match q {
            Quantity::Voltage(n) => volts.iter().find(|(node, _)| node == n).unwrap().1,
            other => panic!("{other:?}"),
        });
        let inputs: Vec<f64> = inputs.collect();
        // ngspice stops at a logarithm of -1, but not when it rounds the exponent
        // in (-1)^0.1, so only that can be in the file.
        if let Err(message) = law.program.exact(&inputs) {
            assert_eq!(message, "negative number to a fractional power", "{}", golden[k].1);
        }
        let mut slopes = vec![0.0; inputs.len()];
        let y = law.program.eval(&inputs, &mut slopes);
        // ngspice adds the products of slope and voltage and subtracts them
        // again, which leaves their rounding errors.
        (y, inputs.iter().zip(&slopes).fold(y.abs(), |sum, (x, dy)| sum + (x * dy).abs()))
    });
}

#[test]
fn time_in_expressions() {
    let c = circuit("b1 o 0 v=sin(6.283185307179586*1k*time)\nr1 o 0 1");
    let law = device(&c, "b1").behavior.as_ref().unwrap();
    assert_eq!(law.inputs, [Quantity::Time]);
    close!(law.program.value(&[0.25e-3]), 1.0);
}

/// SPICE2 needs no `poly` for a single input.
#[test]
fn polynomials_without_a_keyword() {
    close!(out("e1 o 0 a 0 1 2 3\nr1 o 0 1"), 1.0 + 4.0 + 12.0);
    close!(out("g1 0 o (a,0) 1m {2m}\nr1 o 0 1k"), 1.0 + 4.0);
    close!(out("f1 0 o vs 1m 2 3k\nr1 o 0 1k"), 1.0 + 2.0 + 3.0);
    close!(out("h1 o 0 vs 1 2k\nr1 o 0 1k"), 1.0 + 2.0);
    let deck = "v1 a 0 1\ne1 o 0 a 0 1 2\nr1 o 0 1";
    check_warnings(&[(deck, "test.cir:3: 'e1' has several coefficients: read as poly(1), as in ngspice")]);
}

#[test]
fn other_forms_of_tables() {
    let points = "(0,0) (1,10) (3,20)";
    let same = [
        format!("table = {{v(a)}} {points}"),
        format!("table={{v(a)}} = {points}"),
        format!("a 0 table {points}"),
        format!("a 0 table = {points}"),
        format!("(a,0) table = {{{points}}}"),
        "a 0 table = (0,0, 1,10, 3,20)".to_string(),
        "a 0 table {0 0, 1 {5+5}, 3 20}".to_string(),
    ];
    for form in same {
        close!(out(&format!("e1 o 0 {form}\nr1 o 0 1")), 15.0);
        close!(out(&format!("g1 0 o {form} m=2\nr1 o 0 1")), 30.0);
        close!(out(&format!("g1 0 o {form} m = {{1+1}}\nr1 o 0 1")), 30.0);
    }
}

#[test]
fn tables() {
    let t = |x: &str| out(&format!("e1 o 0 table {{{x}}} = (0,0) (1,10) (3,20)\nr1 o 0 1"));
    close!(t("v(a)"), 15.0);
    assert_eq!([t("v(a)-5"), t("v(b)*9")], [0.0, 20.0]);
    close!(out("g1 0 o table {v(a)} = 0,0 1,10m 3,20m\nr1 o 0 1k"), 15.0);
    close!(out("b1 o 0 v=pwl(v(a),0,0,1,10,3,20)\nr1 o 0 1"), 15.0);
    // pwl() continues its first and last line.
    close!(out("b1 o 0 v=pwl(v(a)+3,0,0,1,10,3,20)\nr1 o 0 1"), 30.0);
}

#[test]
fn derivatives_in_expressions_become_charges() {
    let c = circuit("b1 a 0 i=1m*v(a)+ddt(1p*v(a))\nv1 a 0 1");
    assert_eq!([device(&c, "b1").kind, device(&c, "b1#q").kind], [Kind::BehavioralI, Kind::BehavioralQ]);
    close!(device(&c, "b1").behavior.as_ref().unwrap().program.value(&[2.0]), 2e-3);
    close!(device(&c, "b1#q").behavior.as_ref().unwrap().program.value(&[2.0]), 2e-12);
    let c = circuit("b1 a 0 i=ddt(1p*v(a))*2\nv1 a 0 1");
    assert_eq!((c.devices.len(), device(&c, "b1").kind), (2, Kind::BehavioralQ));
}

#[test]
fn equal_expressions_share_one_program() {
    let c = circuit(".subckt s a b k=1\nr1 a b r='1k*(k+v(a,b))'\n.ends\nx1 a 0 s\nx2 b 0 s\nx3 a 0 s k=2");
    let expr = |k: usize| c.devices[k].behavior.as_ref().unwrap().program.expr();
    assert!(std::ptr::eq(expr(0), expr(1)));
    assert!(expr(0) != expr(2));
}
