/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Sources given by expressions.

mod common;

use common::{assert_close, build, internals, operating_point, scatter, sums, sums_after, unknown};
use sumac_circuit::{Behavior, Circuit, Device, DeviceId, Kind, ModelCard, ModelKind, Quantity, Source};
use sumac_device::testing::{check_batch, eval_all, eval_with_memory, Checks};
use sumac_device::{lower, DeviceBatch, EvalCx, Limiting, Unnoticed};
use sumac_expr::{BinOp, Expr, Func, Program};

type E = Expr<usize>;

fn input(k: usize) -> E {
    Expr::Var(k)
}
fn times(a: impl Into<Value>, b: E) -> E {
    Expr::bin(BinOp::Mul, a.into().0, b)
}
fn plus(a: E, b: E) -> E {
    Expr::bin(BinOp::Add, a, b)
}
fn minus(a: E, b: E) -> E {
    Expr::bin(BinOp::Sub, a, b)
}
struct Value(E);
impl From<f64> for Value {
    fn from(x: f64) -> Self {
        Value(Expr::Num(x))
    }
}
impl From<E> for Value {
    fn from(x: E) -> Self {
        Value(x)
    }
}

fn behavioral(name: &str, kind: Kind, nodes: &[u32], expr: E, inputs: &[Quantity]) -> Device {
    let mut d = Device::new(name, kind, nodes);
    d.behavior = Some(Behavior { program: Program::new(expr, inputs.len()), inputs: inputs.to_vec(), resistance: None });
    d
}

/// Linear expressions must give the very equations of the linear elements.
#[test]
fn linear_expressions_equal_linear_elements() {
    use Quantity::{Current, Voltage};
    let circuit = |by_expression: bool| {
        let mut c = Circuit::new("");
        let [p, n, cp, cn] = ["p", "n", "cp", "cn"].map(|name| c.node(name));
        let sense = c.add(Device::new("vs", Kind::VSource, &[cp, cn]).with_source(Source::dc(0.25))).unwrap();
        let control = [Voltage(cp), Voltage(cn)];
        let difference = |gain: f64| times(gain, minus(input(0), input(1)));
        let sources = [
            (Kind::Vcvs, vec![p, n, cp, cn], 3.0, Kind::BehavioralV, difference(3.0), &control[..]),
            (Kind::Vccs, vec![p, n, cp, cn], 2e-3, Kind::BehavioralI, difference(2e-3), &control[..]),
            (Kind::Ccvs, vec![p, n], 50.0, Kind::BehavioralV, times(50.0, input(0)), &[Current(sense)]),
            (Kind::Cccs, vec![p, n], 4.0, Kind::BehavioralI, times(4.0, input(0)), &[Current(sense)]),
        ];
        for (k, (linear, nodes, gain, by, expr, inputs)) in sources.into_iter().enumerate() {
            let name = format!("x{k}");
            c.add(if by_expression {
                behavioral(&name, by, &[p, n], expr, inputs)
            } else {
                let d = Device::new(name, linear, &nodes).with("gain", gain);
                if nodes.len() == 2 {
                    d.with_controls(&[sense])
                } else {
                    d
                }
            })
            .unwrap();
        }
        c.add(if by_expression {
            behavioral(
                "c",
                Kind::BehavioralQ,
                &[p, n],
                times(2e-12, minus(input(0), input(1))),
                &[Voltage(p), Voltage(n)],
            )
            .with("m", 3.0)
        } else {
            Device::new("c", Kind::Capacitor, &[p, n]).with("c", 2e-12).with("m", 3.0)
        })
        .unwrap();
        build(&c)
    };
    let (ours, linear) = (circuit(true), circuit(false));
    assert_eq!((ours.len(), linear.len()), (8, 8));
    // Same unknowns, perhaps in another order.
    let at: Vec<usize> = (0..8).map(|u| unknown(&ours, linear.name(u)) as usize).collect();
    let mut seed = 7;
    for _ in 0..20 {
        let x: Vec<f64> = (0..8).map(|u| if u == 0 { 0.0 } else { scatter(&mut seed, -3.0, 3.0) }).collect();
        let mut permuted = vec![0.0; 8];
        at.iter().zip(&x).for_each(|(&to, x)| permuted[to] = *x);
        let (a, b) = (sums(&ours, &permuted, 0.0), sums(&linear, &x, 0.0));
        // The equation of ground is ignored.
        for row in 1..8 {
            assert_close(a.f[at[row]], b.f[row], 1e-14, 1e-14, "f");
            assert_close(a.q[at[row]], b.q[row], 1e-14, 1e-25, "q");
            for col in 1..8 {
                assert_close(a.g[at[row]][at[col]], b.g[row][col], 1e-15, 0.0, "df/dx");
                assert_close(a.c[at[row]][at[col]], b.c[row][col], 1e-15, 0.0, "dq/dx");
            }
        }
    }
}

/// `v1 = sin(v(a)) i(v1) + exp(v(b))`, and a current and a charge that depend
/// on the voltage across themselves and on another one.
fn nonlinear() -> Circuit {
    let mut c = Circuit::new("");
    let (a, b, d) = (c.node("a"), c.node("b"), c.node("d"));
    let own: DeviceId = 0;
    let call = |f, x| Expr::Call(f, vec![x]);
    let v = plus(times(call(Func::Sin, input(0)), input(1)), call(Func::Exp, input(2)));
    let inputs = [Quantity::Voltage(a), Quantity::Current(own), Quantity::Voltage(b)];
    c.add(behavioral("v1", Kind::BehavioralV, &[a, b], v, &inputs)).unwrap();
    let square = times(times(1e-3, input(0)), minus(input(0), input(1)));
    let either = Expr::If(
        Box::new(Expr::bin(BinOp::Gt, input(1), Expr::Num(0.0))),
        Box::new(square.clone()),
        Box::new(times(2.0, square.clone())),
    );
    let inputs = [Quantity::Voltage(d), Quantity::Voltage(a)];
    for (name, kind) in [("i1", Kind::BehavioralI), ("i2", Kind::BehavioralI)] {
        c.add(behavioral(name, kind, &[d, b], either.clone(), &inputs).with("m", 2.5)).unwrap();
    }
    c.add(behavioral("q1", Kind::BehavioralQ, &[d, 0], times(1e-9, square), &inputs).with("m", 2.0)).unwrap();
    c.add(behavioral("i3", Kind::BehavioralI, &[a, 0], Expr::Num(1e-3), &[])).unwrap();
    c
}

#[test]
fn passes_the_checks_every_model_must_pass() {
    let c = nonlinear();
    let sys = build(&c);
    assert_eq!(sys.batches.len(), 4);
    let mut seed = 3;
    for _ in 0..200 {
        let x: Vec<f64> = (0..sys.len()).map(|u| if u == 0 { 0.0 } else { scatter(&mut seed, -3.0, 3.0) }).collect();
        for b in &sys.batches {
            assert!(b.depends_on_x_only());
            // The equation of a voltage source is not a current.
            let conserves = b.internal_names() != ["v"];
            check_batch(b.as_ref(), &x, 1e-12, &Checks { conserves, ..Checks::default() }).unwrap();
        }
        let (a, b, d) = (x[1], x[2], x[3]);
        let inside = internals(&c, &sys, &x, 0.0);
        let i = d * (d - a) * if a > 0.0 { 1e-3 } else { 2e-3 };
        assert_close(inside["i2"]["i"], 2.5 * i, 1e-14, 0.0, "i2");
        assert_close(inside["q1"]["q"], 2e-12 * d * (d - a), 1e-14, 0.0, "q1");
        let current = x[unknown(&sys, "v1#branch") as usize];
        let v = a.sin() * current + b.exp();
        assert_close(inside["v1"]["v"], v, 1e-14, 1e-15, "v1");
        let s = sums(&sys, &x, 0.0);
        assert_close(s.f[1], current + 1e-3, 1e-14, 1e-15, "current out of a");
        assert_close(s.f[2], -current - 5.0 * i, 1e-14, 1e-15, "current out of b");
        assert_close(s.f[3], 5.0 * i, 1e-14, 1e-15, "current out of d");
        assert_close(s.f[4], a - b - v, 1e-14, 1e-14, "voltage of v1");
    }
}

#[test]
fn time_and_temperature_are_inputs() {
    let mut c = Circuit::new("");
    let a = c.node("a");
    let inputs = [Quantity::Time, Quantity::Voltage(a), Quantity::Temperature];
    let expr = times(times(input(0), input(1)), input(2));
    c.add(behavioral("b1", Kind::BehavioralI, &[a, 0], expr, &inputs)).unwrap();
    c.options.temp = 85.0;
    let sys = build(&c);
    let batch = sys.batches[0].as_ref();
    assert!(!batch.depends_on_x_only());
    let cx = EvalCx { x: &[0.0, 2.0], from: &[], time: 3.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin: 0.0 };
    let r = eval_all(batch, &cx, &[], usize::MAX);
    assert_eq!(r.f[0], 3.0 * 2.0 * 85.0);
    // Outside transient analysis time stands still at zero.
    assert_eq!(sums(&sys, &[0.0, 2.0], 0.0).f[1], 0.0);
}

/// Newton's method converges at once if the derivatives are right.
#[test]
fn finds_an_operating_point() {
    let mut c = Circuit::new("");
    let (a, b) = (c.node("a"), c.node("b"));
    c.add(Device::new("v1", Kind::VSource, &[a, 0]).with_source(Source::dc(2.0))).unwrap();
    c.add(Device::new("r1", Kind::Resistor, &[a, b]).with("r", 1e3)).unwrap();
    let square = times(times(1e-3, input(0)), input(0));
    c.add(behavioral("b1", Kind::BehavioralI, &[b, 0], square, &[Quantity::Voltage(b)])).unwrap();
    let sys = build(&c);
    let (x, iterations) = operating_point(&sys, 0.0);
    // (2 - v) / 1000 = v^2 / 1000 has the solution 1.
    assert_close(x[b as usize], 1.0, 1e-12, 0.0, "v(b)");
    assert!(iterations <= 8, "{iterations}");
    // Nothing is remembered.
    let again = sums_after(&sys, &x, 0.0, &sums(&sys, &x, 0.0));
    assert_close(again.f[b as usize], 0.0, 0.0, 1e-12, "current");
}

/// The noise of a resistor between `a` and `b` at 10 Hz with these voltages, thermal and
/// flicker. Its value is the expression, in ohms, of the voltage across it, or a number.
/// Not a number stands for thermal noise that is missing and has been reported.
fn noise_of_resistor(ohms: Result<E, f64>, model: Option<&[(&str, f64)]>, params: &[(&str, f64)], v: [f64; 2]) -> [f64; 2] {
    let mut c = Circuit::new("");
    let (a, b) = (c.node("a"), c.node("b"));
    let m = params.iter().find(|p| p.0 == "m").map_or(1.0, |p| p.1);
    let mut d = match ohms {
        Ok(r) => {
            let r = times(1.0 / m, r);
            let i = Expr::bin(BinOp::Div, minus(input(0), input(1)), r.clone());
            let mut d = behavioral("r1", Kind::BehavioralI, &[a, b], i, &[Quantity::Voltage(a), Quantity::Voltage(b)]);
            d.behavior.as_mut().unwrap().resistance = Some(Program::new(r, 2));
            d
        }
        Err(r) => Device::new("r1", Kind::Resistor, &[a, b]).with("r", r),
    };
    let copies = if d.behavior.is_some() { "copies" } else { "m" };
    for (name, v) in params {
        d = d.with(if *name == "m" { copies } else { name }, *v);
    }
    if let Some(card) = model {
        let params = card.iter().copied().collect();
        d = d.with_model(c.add_model(ModelCard { name: "x".into(), kind: ModelKind::R, params }));
    }
    c.add(d).unwrap();
    let sys = build(&c);
    let x = [0.0, v[0], v[1]];
    let mut found = [0.0; 2];
    for n in &sys.noise {
        found[0] += n.white;
        found[1] += n.density(&x, 10.0) - n.white;
    }
    let mut sources = Vec::new();
    for batch in &sys.batches {
        let cx = EvalCx { x: &x, from: &[], time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin: 1e-12 };
        batch.noise(&cx, 0, &mut sources);
        if let Some(why) = batch.no_noise(&cx, 0) {
            assert_eq!(why, sumac_device::NO_THERMAL_NOISE);
            assert!(sources.iter().all(|s| s.label != "thermal"));
            found[0] = f64::NAN;
        }
    }
    for s in sources {
        assert_eq!((s.from, s.to, s.white == 0.0), (0, 1, s.label == "flicker"));
        found[0] += s.white;
        found[1] += s.flicker / 10f64.powf(s.exponent);
    }
    found
}

/// A resistor whose value is an equation has the noise of one with that value, whatever
/// decides about it: the card, the size, the temperature, the number of copies.
#[test]
fn a_resistance_by_expression_is_as_noisy_as_a_resistor() {
    let near = |a: [f64; 2], b: [f64; 2], what: &str| {
        for (a, b) in a.iter().zip(b) {
            assert_close(*a, b, 1e-12, 0.0, what);
        }
    };
    let card = [("kf", 3e-24), ("af", 1.7), ("ef", 0.9), ("noise", 1.0), ("narrow", 0.1e-6), ("lf", 1.1)];
    let size = [("l", 5e-6), ("w", 2e-6)];
    // 1 kohm and 200 ohm for each volt across it.
    let across = || minus(input(0), input(1));
    let bent = || plus(Expr::Num(1e3), times(200.0, Expr::Call(Func::Abs, vec![across()])));
    for v in [[2.0, 0.5], [0.5, 2.0], [0.0, -0.3], [0.7, 0.7], [0.0, 0.0]] {
        let r = 1e3 + 200.0 * f64::abs(v[0] - v[1]);
        for more in [&[][..], &[("m", 3.0)], &[("temp", 125.0)], &[("dtemp", -60.0), ("m", 0.5)]] {
            let params = [&size[..], more].concat();
            let expected = noise_of_resistor(Err(r), Some(&card), &params, v);
            assert!(expected[0] > 0.0 && (expected[1] > 0.0) == (v[0] != v[1]));
            near(noise_of_resistor(Ok(bent()), Some(&card), &params, v), expected, &format!("{v:?} {more:?}"));
        }
    }
    // Without a model it has thermal noise. What is said about it alone goes before the card.
    let v = [2.0, 0.5];
    let thermal = [noise_of_resistor(Err(1300.0), None, &[], v)[0], 0.0];
    for (model, params, expected) in [
        (None, &[][..], thermal),
        (None, &[("noisy", 0.0)], [0.0; 2]),
        (None, &[("noisy", 1.0)], thermal),
        (Some(&[][..]), &[], thermal),
        (Some(&[("noise", 0.0), ("kf", 1e-20)]), &[], [0.0; 2]),
        (Some(&[("noise", 0.0)]), &[("noisy", 1.0)], thermal),
        (Some(&card[..]), &[("noisy", 0.0)], [0.0; 2]),
    ] {
        near(noise_of_resistor(Ok(bent()), model, params, v), expected, &format!("{model:?} {params:?}"));
    }
    // The value counts, not the slope, which has no limit here at 0 V.
    let root = plus(Expr::Num(1e3), times(200.0, Expr::Call(Func::Sqrt, vec![Expr::Call(Func::Abs, vec![across()])])));
    let expected = noise_of_resistor(Err(1e3), None, &[], [0.7, 0.7]);
    near(noise_of_resistor(Ok(root), None, &[], [0.7, 0.7]), expected, "a root of the voltage");
    // Nothing is known of the noise of a resistance of 0 or below, and it is said. The flicker
    // noise is that of the current.
    for r in [0.0, -1300.0] {
        let known = noise_of_resistor(Err(1300.0), Some(&card), &size, v);
        let found = noise_of_resistor(Ok(plus(Expr::Num(r), times(0.0, across()))), Some(&card), &size, v);
        assert!(found[0].is_nan(), "{r}");
        assert!(r == 0.0 || (found[1] / known[1] - 1.0).abs() < 1e-12, "{r}: {found:?}");
        assert_eq!(noise_of_resistor(Ok(Expr::Num(r)), None, &[("noisy", 0.0)], v), [0.0; 2]);
    }
    // Any other current has no noise.
    let mut c = nonlinear();
    c.devices[1].params.set("m", 2.0);
    let mut sources = Vec::new();
    for b in &build(&c).batches {
        let cx = EvalCx { x: &[0.5; 5], from: &[], time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin: 0.0 };
        b.noise(&cx, 0, &mut sources);
    }
    assert!(sources.is_empty());
}

#[test]
fn problems_are_named() {
    let refused = |edit: &dyn Fn(&mut Circuit)| {
        let mut c = nonlinear();
        edit(&mut c);
        lower(&c, &sumac_models::builders()).err().expect("should be refused").to_string()
    };
    assert_eq!(refused(&|c| c.devices[0].params.set("m", 2.0)), "v1: unknown parameter 'm'");
    assert_eq!(refused(&|c| c.devices[1].params.set("tc1", 2.0)), "i1: unknown parameter 'tc1'");
    // Only a resistor has noise to speak of.
    assert_eq!(refused(&|c| c.devices[1].params.set("noisy", 1.0)), "i1: unknown parameter 'noisy'");
    assert_eq!(refused(&|c| c.devices[1].behavior = None), "i1: has no expression");
    let resistor = |c: &mut Circuit, inputs: usize| {
        c.devices[1].behavior.as_mut().unwrap().resistance = Some(Program::new(Expr::Num(1e3), inputs));
    };
    assert_eq!(refused(&|c| resistor(c, 1)), "i1: gives 2 of 1 inputs");
    let of_model = |kind: ModelKind, name: &'static str, value: f64| {
        refused(&move |c: &mut Circuit| {
            let params = [(name, value)].into_iter().collect();
            resistor(c, 2);
            c.devices[1].model = Some(c.add_model(ModelCard { name: "x".into(), kind, params }));
        })
    };
    assert_eq!(of_model(ModelKind::R, "noise", 2.0), "i1: 'noise' of model 'x' is 2, only 0 and 1 are supported");
    assert_eq!(of_model(ModelKind::R, "bogus", 2.0), "i1: model 'x' has an unknown parameter 'bogus'");
    assert_eq!(refused(&|c| c.devices[1].behavior.as_mut().unwrap().inputs.truncate(1)), "i1: gives 1 of 2 inputs");
    assert_eq!(refused(&|c| c.devices[1].nodes.truncate(1)), "i1: needs 2 nodes, has 1");
    assert_eq!(
        refused(&|c| c.devices[1].behavior.as_mut().unwrap().inputs[0] = Quantity::Current(2)),
        "i1: depends on the current through 'i2', which is neither a voltage source nor an inductor"
    );
    let many = 251;
    let sum = (0..many).map(input).reduce(plus).unwrap();
    let inputs = vec![Quantity::Voltage(1); many];
    let program = Program::new(sum, many);
    assert_eq!(
        refused(&|c| c.devices[1].behavior = Some(Behavior { program: program.clone(), inputs: inputs.clone(), resistance: None })),
        "i1: depends on 251 quantities, at most 250 are supported"
    );
}

/// Two resistors of `50 (1 - v / 4)` ohms, each of them twice, and a source that is none.
#[test]
fn a_resistance_can_be_held_in_parts() {
    let mut c = Circuit::new("");
    let nodes = [c.node("a"), c.node("b")];
    let inputs = nodes.map(Quantity::Voltage);
    let across = minus(input(0), input(1));
    let ohms = times(50.0, minus(Expr::Num(1.0), times(0.25, across.clone())));
    let current = Expr::bin(BinOp::Div, across.clone(), ohms.clone());
    for name in ["r1", "r2"] {
        let mut d = behavioral(name, Kind::BehavioralI, &nodes, current.clone(), &inputs).with("m", 2.0);
        d.behavior.as_mut().unwrap().resistance = Some(Program::new(ohms.clone(), 2));
        c.add(d).unwrap();
    }
    c.add(behavioral("b1", Kind::BehavioralI, &nodes, current, &inputs)).unwrap();
    let mut batch = build(&c).batches.pop().unwrap();
    // 6 V across them.
    let x = [0.0, 7.0, 1.0];
    let cx = EvalCx { x: &x, from: &[], time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin: 0.0 };
    let currents = |batch: &dyn DeviceBatch| [0, 1, 2].map(|k| eval_all(batch, &cx, &[], usize::MAX).f[batch.topology().n_local * k]);
    assert_eq!([0, 1, 2].map(|k| batch.resistance(&cx, k)), [Some(-12.5), Some(-12.5), None]);
    let free = currents(batch.as_ref());
    assert_eq!(free, [-0.48, -0.48, -0.24]);
    // The rest of 30 ohms, and that part of -12.5.
    for (part, ohms) in [(0.0, 30.0), (0.2, 21.5), (0.6, 4.5), (0.0, 30.0)] {
        batch.hold_resistance(1, 30.0, part);
        let [first, second, third] = currents(batch.as_ref());
        assert_close(second, 6.0 / ohms, 1e-14, 0.0, "held");
        assert_eq!([first, third], [free[0], free[2]]);
        // The question is always what the expression gives.
        assert_eq!(batch.resistance(&cx, 1), Some(-12.5));
        check_batch(batch.as_ref(), &x, 0.0, &Checks::default()).unwrap();
    }
    batch.hold_resistance(1, 30.0, 1.0);
    batch.hold_resistance(2, 30.0, 0.5);
    assert_eq!(currents(batch.as_ref())[..2], free[..2]);
}

/// As many inputs as are allowed.
#[test]
fn many_inputs() {
    let mut c = Circuit::new("");
    let nodes: Vec<u32> = (0..250).map(|k| c.node(&format!("n{k}"))).collect();
    let sum = (0..250).map(|k| times(k as f64, input(k))).reduce(plus).unwrap();
    let inputs: Vec<Quantity> = nodes.iter().map(|n| Quantity::Voltage(*n)).collect();
    c.add(behavioral("b1", Kind::BehavioralI, &nodes[..2], sum.clone(), &inputs)).unwrap();
    c.add(behavioral("b2", Kind::BehavioralV, &nodes[..2], sum, &inputs)).unwrap();
    let sys = build(&c);
    let x: Vec<f64> = (0..sys.len()).map(|u| u as f64 * 1e-3).collect();
    for (b, conserves) in sys.batches.iter().zip([false, true]) {
        check_batch(b.as_ref(), &x, 0.0, &Checks { conserves, f_floor: 1e-10, ..Checks::default() }).unwrap();
    }
}

/// A source says when its expression jumps. Two formulas that meet are no jump, if it is
/// told what counts.
#[test]
fn a_source_says_when_it_jumps() {
    let above = |yes: E, no: E| Expr::If(Expr::bin(BinOp::Gt, input(0), Expr::Num(0.5)).into(), yes.into(), no.into());
    for (expr, counts) in [(above(Expr::Num(1.0), Expr::Num(0.0)), true), (above(input(0), Expr::Num(0.5)), false)] {
        let mut c = Circuit::new("");
        let [a, control] = ["a", "c"].map(|name| c.node(name));
        c.add(behavioral("b", Kind::BehavioralV, &[a, 0], expr, &[Quantity::Voltage(control)])).unwrap();
        let sys = build(&c);
        let (batch, u) = (sys.batches[0].as_ref(), unknown(&sys, "c"));
        let x = vec![0.0; sys.len()];
        let cx = EvalCx { x: &x, from: &[], time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin: 1e-12 };
        let none = vec![0.0; batch.topology().memory_layout().len(1)];
        let memory = eval_with_memory(batch, &cx, &[], &none, usize::MAX).memory;
        let ramp = |v: u32, t: f64| if v == u { t } else { 0.0 };
        let any = batch.first_jump(&ramp, 0.0, 1.0, &memory, None).unwrap();
        assert!((any - 0.5).abs() < 1e-9, "at {any} V");
        let largest = vec![1.0; sys.len()];
        let size = Unnoticed { part: 1e-3, largest: &largest, voltage: 1e-6, current: 1e-12, charge: 1e-14 };
        assert_eq!(batch.first_jump(&ramp, 0.0, 1.0, &memory, Some(size)).is_some(), counts);
    }
}
