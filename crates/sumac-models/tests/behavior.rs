/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Sources given by expressions.

mod common;

use common::{assert_close, build, internals, operating_point, scatter, sums, sums_after, unknown};
use sumac_circuit::{Behavior, Circuit, Device, DeviceId, Kind, Quantity, Source};
use sumac_device::testing::{check_batch, eval_all, eval_with_memory, Checks};
use sumac_device::{lower, EvalCx, Limiting, Unnoticed};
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
    d.behavior = Some(Behavior { program: Program::new(expr, inputs.len()), inputs: inputs.to_vec() });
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
    let cx = EvalCx { x: &[0.0, 2.0], time: 3.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin: 0.0 };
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

#[test]
fn problems_are_named() {
    let refused = |edit: &dyn Fn(&mut Circuit)| {
        let mut c = nonlinear();
        edit(&mut c);
        lower(&c, &sumac_models::builders()).err().expect("should be refused").to_string()
    };
    assert_eq!(refused(&|c| c.devices[0].params.set("m", 2.0)), "v1: unknown parameter 'm'");
    assert_eq!(refused(&|c| c.devices[1].params.set("tc1", 2.0)), "i1: unknown parameter 'tc1'");
    assert_eq!(refused(&|c| c.devices[1].behavior = None), "i1: has no expression");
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
        refused(&|c| c.devices[1].behavior = Some(Behavior { program: program.clone(), inputs: inputs.clone() })),
        "i1: depends on 251 quantities, at most 250 are supported"
    );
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
        let cx = EvalCx { x: &x, time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin: 1e-12 };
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
