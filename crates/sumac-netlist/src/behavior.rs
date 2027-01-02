/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Elements described by expressions of voltages, currents and time.
//!
//! All of them become one of the three behavioural devices of the circuit: a
//! voltage, a current or a charge. Parameters are replaced by their values here,
//! so what is left depends on the simulator's unknowns only.

use crate::elaborate::{Elaborator, Initial, Wanted};
use crate::elements::{Body, Element, NodeRef};
use crate::elaborate::single_voltage;
use crate::expr::{fault, Res};
use crate::models::{ModelRef, Size};
use crate::number::show;
use crate::scope::{any, Formula, Scope, Var};
use sumac_circuit::{Behavior, Circuit, Device, DeviceId, Kind, NodeId, Quantity, Source, GROUND};
use sumac_expr::{BinOp, Expr, Func, Program};
use sumac_num::real;
use std::collections::HashMap;
use std::rc::Rc;

/// What an expression describes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gives {
    Voltage,
    Current,
    Charge,
    /// The current is the voltage across the element divided by the expression.
    Resistance,
    /// The current is the expression times the rate at which the voltage across
    /// the element changes.
    Capacitance,
}

pub(crate) struct Live<'d> {
    pub gives: Gives,
    pub nodes: [NodeRef; 2],
    pub formula: Rc<Formula<'d>>,
    /// What comes out is the expression behind this function of `s`.
    pub transfer: Option<Rc<Formula<'d>>>,
    pub m: Option<Rc<Formula<'d>>>,
    /// Resistors and capacitors can take temperature coefficients from it, and
    /// resistors their noise.
    pub model: Option<Rc<ModelRef<'d>>>,
    pub l: Option<Rc<Formula<'d>>>,
    pub w: Option<Rc<Formula<'d>>>,
    pub tc1: Option<Rc<Formula<'d>>>,
    pub tc2: Option<Rc<Formula<'d>>>,
    pub tce: Option<Rc<Formula<'d>>>,
    pub temp: Option<Rc<Formula<'d>>>,
    pub dtemp: Option<Rc<Formula<'d>>>,
    pub noisy: Option<Rc<Formula<'d>>>,
    pub scale: Option<Rc<Formula<'d>>>,
}

impl<'d> Live<'d> {
    pub fn new(gives: Gives, nodes: [NodeRef; 2], formula: Rc<Formula<'d>>) -> Self {
        Live {
            gives,
            nodes,
            formula,
            transfer: None,
            m: None,
            model: None,
            l: None,
            w: None,
            tc1: None,
            tc2: None,
            tce: None,
            temp: None,
            dtemp: None,
            noisy: None,
            scale: None,
        }
    }
}

type Symbolic<'d> = Expr<Var<'d>>;

pub(crate) fn sum<V>(mut terms: Vec<Expr<V>>) -> Option<Expr<V>> {
    // Adding halves keeps long polynomials from nesting deeply.
    match terms.len() {
        0 | 1 => terms.pop(),
        n => {
            let right = sum(terms.split_off(n / 2))?;
            Some(Expr::bin(BinOp::Add, sum(terms)?, right))
        }
    }
}

/// `poly(n)` over node pairs or over the currents of voltage sources:
/// `p0 + p1 x1 + ... + pn xn + p(n+1) x1 x1 + x1 x2 ... + xn xn + x1 x1 x1 ...`
pub(crate) fn polynomial<'d>(text: &'d str, inputs: &[&'d str], voltages: bool, p: &[Rc<Formula<'d>>]) -> Res<'d, Rc<Formula<'d>>> {
    let x: Vec<Symbolic<'d>> = if voltages {
        let voltage = |n: &'d str| Expr::Var(Var::Voltage(n));
        inputs.chunks(2).map(|pair| Expr::bin(BinOp::Sub, voltage(pair[0]), voltage(pair[1]))).collect()
    } else {
        inputs.iter().map(|n| Expr::Var(Var::Current(n))).collect()
    };
    // A single coefficient for a single input is a plain gain: SPICE's rule.
    let offset = (x.len() == 1 && p.len() == 1) as usize;

    let mut terms = Vec::new();
    // The factors of the current term, as a list that never decreases.
    let mut factors: Vec<usize> = Vec::new();
    let mut skipped = 0;
    for coefficient in p {
        while skipped < offset {
            next_term(&mut factors, x.len());
            skipped += 1;
        }
        if factors.len() > 50 {
            return fault(text, format!("a polynomial of degree {} is not supported", factors.len()));
        }
        let c = coefficient.expr.clone();
        let product = factors.iter().map(|&k| x[k].clone()).reduce(|a, b| Expr::bin(BinOp::Mul, a, b));
        if coefficient.constant() != Some(0.0) {
            terms.push(match product {
                Some(x) => Expr::bin(BinOp::Mul, c, x),
                None => c,
            });
        }
        next_term(&mut factors, x.len());
    }
    let depth = 100 + p.iter().map(|c| c.depth).max().unwrap_or(0);
    let expr = sum(terms).unwrap_or(Expr::Num(0.0));
    Ok(Rc::new(Formula { text, expr, live: true, depth }))
}

/// Steps from `x1 x2` to `x1 x3` and so on, and from the last term of one degree
/// to the first of the next.
fn next_term(factors: &mut Vec<usize>, inputs: usize) {
    match factors.iter().rposition(|&k| k + 1 < inputs) {
        Some(at) => {
            let next = factors[at] + 1;
            factors[at..].fill(next);
        }
        None => {
            factors.push(0);
            factors.fill(0);
        }
    }
}

/// Straight lines through the points, constant beyond the first and the last.
pub(crate) fn table<'d>(text: &'d str, x: &Formula<'d>, points: &[Rc<Formula<'d>>]) -> Res<'d, Rc<Formula<'d>>> {
    let points = points.iter().map(|p| p.expr.clone()).collect();
    let expr = Expr::Var(Var::Table { x: Box::new(x.expr.clone()), points, extend: false });
    Ok(Rc::new(Formula { text, expr, live: true, depth: x.depth + 1 }))
}

/// The voltage between two nodes, as `v(a)` or `v(a,b)` would give it.
pub(crate) fn between<'d>(text: &'d str, nodes: [&'d str; 2]) -> Rc<Formula<'d>> {
    let [a, b] = nodes.map(|n| Expr::Var(Var::Voltage(n)));
    let expr = if nodes[1] == "0" { a } else { Expr::bin(BinOp::Sub, a, b) };
    Rc::new(Formula { text, expr, live: true, depth: 2 })
}

/// Splits a current into a charge and the rest. A derivative that is not a term of the
/// current, or such a term times a constant, stays in the rest: see [`Inner`].
fn split(e: Symbolic<'_>) -> (Option<Symbolic<'_>>, Option<Symbolic<'_>>) {
    if !has_derivative(&e) {
        return (Some(e), None);
    }
    let both = |op: BinOp, (a, qa), (b, qb)| {
        let join = |a: Option<_>, b: Option<_>| match (a, b) {
            (a, None) => a,
            (None, Some(b)) if op == BinOp::Sub => Some(Expr::Neg(Box::new(b))),
            (None, b) => b,
            (Some(a), Some(b)) => Some(Expr::bin(op, a, b)),
        };
        (join(a, b), join(qa, qb))
    };
    match e {
        Expr::Var(Var::Derivative(q)) => (None, Some(*q)),
        Expr::Neg(a) => {
            let (rest, charge) = split(*a);
            let negative = |e| Expr::Neg(Box::new(e));
            (rest.map(negative), charge.map(negative))
        }
        Expr::Bin(op @ (BinOp::Add | BinOp::Sub), a, b) => both(op, split(*a), split(*b)),
        // A factor may only move inside the derivative if it does not change.
        Expr::Bin(BinOp::Mul, a, b) if is_fixed(&a) => {
            let (rest, charge) = split(*b);
            let times = |e| Expr::bin(BinOp::Mul, (*a).clone(), e);
            (rest.map(times), charge.map(times))
        }
        Expr::Bin(op @ (BinOp::Mul | BinOp::Div), a, b) if is_fixed(&b) => {
            let (rest, charge) = split(*a);
            let with = |e| Expr::bin(op, e, (*b).clone());
            (rest.map(with), charge.map(with))
        }
        e => (Some(e), None),
    }
}

fn has_derivative(e: &Symbolic<'_>) -> bool {
    any(e, &|v| matches!(v, Var::Derivative(_)))
}

/// The same expression with the constant factors of a derivative inside it: `k*ddt(x)` becomes `ddt(k*x)`.
/// A derivative is the voltage of a node, and is judged with the tolerance of a voltage. By itself it is
/// volts per second, thousands of them at a node that is at rest but for a microvolt, and the factor is
/// what makes a voltage of it.
///
/// A derivative that holds another one, at whatever depth, is left as written, with all that is in it and
/// all that is before it. Its factor belongs to both: inside the inner one it would take that far below the
/// tolerance of a voltage, and what the outer one makes of the error there is thousands of volts.
fn factors_inside(e: Symbolic<'_>) -> Symbolic<'_> {
    if !has_derivative(&e) {
        return e;
    }
    let boxed = |e: Box<_>| Box::new(factors_inside(*e));
    match e {
        Expr::Bin(BinOp::Mul, a, b) if is_fixed(&a) => take_in(factors_inside(*b), &|e| Expr::bin(BinOp::Mul, (*a).clone(), e)),
        Expr::Bin(op @ (BinOp::Mul | BinOp::Div), a, b) if is_fixed(&b) => {
            take_in(factors_inside(*a), &|e| Expr::bin(op, e, (*b).clone()))
        }
        Expr::Bin(op, a, b) => Expr::Bin(op, boxed(a), boxed(b)),
        Expr::Neg(a) => Expr::Neg(boxed(a)),
        Expr::Not(a) => Expr::Not(boxed(a)),
        Expr::If(c, a, b) => Expr::If(boxed(c), boxed(a), boxed(b)),
        Expr::Call(f, args) => Expr::Call(f, args.into_iter().map(factors_inside).collect()),
        Expr::Table(x, points) => Expr::Table(boxed(x), points),
        Expr::Var(v) => Expr::Var(match v {
            // An integral has a node of its own, and what is in it is an expression like any other.
            Var::Integral { of, start } => Var::Integral { of: boxed(of), start },
            Var::Pow(args) => Var::Pow(Box::new(args.map(factors_inside))),
            Var::Table { x, points, extend } => Var::Table { x: boxed(x), points, extend },
            v => v,
        }),
        Expr::Num(v) => Expr::Num(v),
    }
}

/// `times` applied to `e`, inside the derivatives that are terms of it. Without one that takes it `e`
/// stays in one piece, or its last bits would change for nothing.
fn take_in<'d>(e: Symbolic<'d>, times: &impl Fn(Symbolic<'d>) -> Symbolic<'d>) -> Symbolic<'d> {
    if !takes_factors(&e) {
        return times(e);
    }
    let inside = |e: Box<_>| Box::new(take_in(*e, times));
    match e {
        Expr::Var(Var::Derivative(of)) => Expr::Var(Var::Derivative(Box::new(times(*of)))),
        Expr::Neg(a) => Expr::Neg(inside(a)),
        Expr::Bin(op, a, b) => Expr::Bin(op, inside(a), inside(b)),
        e => times(e),
    }
}

/// Whether some term is a derivative that holds no other one.
fn takes_factors(e: &Symbolic<'_>) -> bool {
    match e {
        Expr::Var(Var::Derivative(of)) => !has_derivative(of),
        Expr::Neg(a) => takes_factors(a),
        Expr::Bin(BinOp::Add | BinOp::Sub, a, b) => takes_factors(a) || takes_factors(b),
        _ => false,
    }
}

/// Whether an expression has the same value throughout the simulation.
fn is_fixed(e: &Symbolic<'_>) -> bool {
    !any(e, &|v| {
        matches!(
            v,
            Var::Voltage(_) | Var::Current(_) | Var::Time | Var::Temperature | Var::Derivative(_) | Var::Integral { .. }
        )
    })
}

/// An input of a program. Devices and the nodes inside other subcircuits may
/// not exist yet when the expression is read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Input<'d> {
    Known(Quantity),
    Voltage(&'d str),
    Current(&'d str),
}

/// A finished expression and what its variables stand for.
pub(crate) type Lowered<'d> = (Expr<usize>, Vec<Input<'d>>);

/// Replaces parameters by numbers, names by inputs, and integrals and derivatives by the
/// voltages of nodes made for them.
pub(crate) struct Lowering<'a, 'd> {
    scope: &'a Scope<'d>,
    body: &'a Body<'d>,
    globals: &'a [Option<NodeId>],
    circuit: &'a mut Circuit,
    element: &'d str,
    text: &'d str,
    inputs: Vec<Input<'d>>,
    inner: &'a mut Vec<Inner<'d>>,
}

/// An integral or a derivative over time, which is the voltage of a node of its own: what is
/// integrated flows into 1 F, and what is differentiated is a charge that sends its current
/// through 1 ohm. So both follow the integration method and its tolerances, as every charge does.
pub(crate) struct Inner<'d> {
    /// The [`Var`] it stands for. The same one again has the same node.
    is: Var<'d>,
    /// `b1#idt1`, without the path.
    name: String,
    node: NodeId,
    of: Expr<usize>,
    inputs: Vec<Input<'d>>,
    /// Whether some use of this integral gives it a start.
    given: bool,
}

impl<'d> Lowering<'_, 'd> {
    /// The node whose voltage is this derivative, or this integral without its start.
    fn inner(&mut self, is: &Var<'d>, of: &Symbolic<'d>) -> Res<'d, Expr<usize>> {
        let known = self.inner.iter().find(|i| i.is == *is).map(|i| i.node);
        let node = match known {
            Some(node) => node,
            None => {
                let kind = if matches!(is, Var::Integral { .. }) { "idt" } else { "ddt" };
                let alike = self.inner.iter().filter(|i| std::mem::discriminant(&i.is) == std::mem::discriminant(is));
                let name = format!("{}#{kind}{}", self.element, 1 + alike.count());
                let node = own_node(self.circuit, &self.scope.frame().path, &name, self.text)?;
                let at = self.inner.len();
                self.inner.push(Inner { is: is.clone(), name, node, of: Expr::Num(0.0), inputs: Vec::new(), given: false });
                let outside = std::mem::take(&mut self.inputs);
                let of = self.lower(of)?;
                (self.inner[at].of, self.inner[at].inputs) = (of, std::mem::replace(&mut self.inputs, outside));
                node
            }
        };
        Ok(self.input(Input::Known(Quantity::Voltage(node))))
    }

    pub fn input(&mut self, input: Input<'d>) -> Expr<usize> {
        let k = self.inputs.iter().position(|i| *i == input).unwrap_or_else(|| {
            self.inputs.push(input);
            self.inputs.len() - 1
        });
        Expr::Var(k)
    }

    fn lower(&mut self, e: &Symbolic<'d>) -> Res<'d, Expr<usize>> {
        let bad = |message: &str| fault(self.text, format!("{message} in '{}'", crate::expr::brief(self.text)));
        Ok(match e {
            Expr::Num(v) => Expr::Num(*v),
            Expr::Var(v) => return self.variable(v, e),
            Expr::Neg(a) => match self.lower(a)? {
                Expr::Num(v) => Expr::Num(-v),
                a => Expr::Neg(Box::new(a)),
            },
            Expr::Not(a) => match self.lower(a)? {
                Expr::Num(v) => Expr::Num((v == 0.0) as u8 as f64),
                a => Expr::Not(Box::new(a)),
            },
            Expr::Bin(op, a, b) => match (self.lower(a)?, self.lower(b)?) {
                (Expr::Num(a), Expr::Num(b)) => match op.exact(a, b) {
                    Ok(v) => Expr::Num(v),
                    Err(message) => return bad(message),
                },
                (_, Expr::Num(0.0)) if *op == BinOp::Div => return bad("division by zero"),
                (a, b) => Expr::bin(*op, a, b),
            },
            Expr::If(c, a, b) => match self.lower(c)? {
                Expr::Num(0.0) => self.lower(b)?,
                Expr::Num(_) => self.lower(a)?,
                c => Expr::If(Box::new(c), Box::new(self.lower(a)?), Box::new(self.lower(b)?)),
            },
            Expr::Call(f, args) => {
                let args = args.iter().map(|a| self.lower(a)).collect::<Res<'d, Vec<_>>>()?;
                let numbers: Option<Vec<f64>> = args.iter().map(number).collect();
                match numbers.map(|n| f.exact(&n)) {
                    Some(Ok(v)) => Expr::Num(v),
                    Some(Err(message)) => return bad(message),
                    None => Expr::Call(*f, args),
                }
            }
            Expr::Table(..) => return bad("unexpected table"),
        })
    }

    fn variable(&mut self, v: &Var<'d>, e: &Symbolic<'d>) -> Res<'d, Expr<usize>> {
        let m = self.scope.frame().m;
        Ok(match v {
            Var::Param { .. } | Var::Random { .. } => Expr::Num(self.scope.eval_expr(e, self.text)?),
            Var::Voltage(name) => match self.body.find(name).map(|n| self.scope.resolve(n, self.globals)) {
                Some(Some(GROUND)) => Expr::Num(0.0),
                Some(Some(node)) => self.input(Input::Known(Quantity::Voltage(node))),
                _ => self.input(Input::Voltage(name)),
            },
            Var::Current(name) => {
                let i = self.input(Input::Current(name));
                // Of `m` copies of this subcircuit, each has its own share of
                // the current, and it is the share that the expression means.
                if m == 1.0 || m == 0.0 {
                    i
                } else {
                    Expr::bin(BinOp::Div, i, Expr::Num(m))
                }
            }
            Var::Time => self.input(Input::Known(Quantity::Time)),
            Var::Temperature => self.input(Input::Known(Quantity::Temperature)),
            Var::Pow(args) => power(self.lower(&args[0])?, self.lower(&args[1])?),
            Var::Table { x, points, extend } => {
                let x = self.lower(x)?;
                let mut list = Vec::with_capacity(points.len() / 2);
                for pair in points.chunks(2) {
                    let (Expr::Num(x), Expr::Num(y)) = (self.lower(&pair[0])?, self.lower(&pair[1])?) else {
                        return fault(self.text, "the points of a table cannot depend on voltages");
                    };
                    if let Some(&(before, _)) = list.last().filter(|l: &&(f64, f64)| l.0 >= x) {
                        let (x, before) = (show(x), show(before));
                        return fault(self.text, format!("the first coordinates of a table must increase, but {x} follows {before}"));
                    }
                    list.push((x, y));
                }
                interpolation(x, list, *extend)
            }
            Var::S => return fault(self.text, "'s' stands in a transfer function only"),
            Var::Derivative(of) => return self.inner(v, of),
            Var::Integral { of, start } => {
                let start = start.as_ref().map(|s| self.lower(s)).transpose()?;
                // Two that differ in their start alone are one node.
                let is = Var::Integral { of: of.clone(), start: None };
                let node = self.inner(&is, of)?;
                self.inner.iter_mut().filter(|i| i.is == is).for_each(|i| i.given |= start.is_some());
                match start {
                    None | Some(Expr::Num(0.0)) => node,
                    Some(start) => Expr::bin(BinOp::Add, start, node),
                }
            }
        })
    }
}

/// A node that a part of an element needs for itself.
pub(crate) fn own_node<'d>(circuit: &mut Circuit, path: &str, name: &str, at: &'d str) -> Res<'d, NodeId> {
    let name = format!("{path}{name}");
    if circuit.find_node(&name).is_some() {
        return fault(at, format!("the name '{name}' is needed for a node inside this element"));
    }
    Ok(circuit.helper_node(&name))
}

fn number(e: &Expr<usize>) -> Option<f64> {
    match e {
        Expr::Num(v) => Some(*v),
        _ => None,
    }
}

/// `pow(x, y)` of a behavioural source: for negative `x` the power if `y` is a
/// whole number, else 0.
fn power(x: Expr<usize>, y: Expr<usize>) -> Expr<usize> {
    let zero = || Expr::Num(0.0);
    let positive = Expr::bin(BinOp::Gt, x.clone(), zero());
    let whole = match number(&y) {
        // `^` agrees where the exponent is a whole number.
        Some(n) if n.fract() == 0.0 => return Expr::bin(BinOp::Pow, x, y),
        Some(_) => return Expr::If(Box::new(positive), Box::new(Expr::bin(BinOp::Pow, x, y)), Box::new(zero())),
        None => Expr::bin(BinOp::Eq, y.clone(), Expr::call1(Func::Nint, y.clone())),
    };
    let defined = Expr::bin(BinOp::Or, positive, whole);
    Expr::If(Box::new(defined), Box::new(Expr::bin(BinOp::Pow, x, y)), Box::new(zero()))
}

fn interpolation(x: Expr<usize>, points: Vec<(f64, f64)>, extend: bool) -> Expr<usize> {
    let n = points.len();
    if !extend || n < 2 {
        return Expr::Table(Box::new(x), points);
    }
    let slope = |a: (f64, f64), b: (f64, f64)| Expr::Num((b.1 - a.1) / (b.0 - a.0));
    let beyond = |limit: f64, f: Func| Expr::Call(f, vec![Expr::bin(BinOp::Sub, x.clone(), Expr::Num(limit)), Expr::Num(0.0)]);
    let below = Expr::bin(BinOp::Mul, slope(points[0], points[1]), beyond(points[0].0, Func::Min));
    let above = Expr::bin(BinOp::Mul, slope(points[n - 2], points[n - 1]), beyond(points[n - 1].0, Func::Max));
    let inside = Expr::Table(Box::new(x.clone()), points);
    Expr::bin(BinOp::Add, inside, Expr::bin(BinOp::Add, below, above))
}

pub(crate) fn times(e: Expr<usize>, k: f64) -> Expr<usize> {
    match e {
        _ if k == 1.0 => e,
        Expr::Num(v) => Expr::Num(v * k),
        e => Expr::bin(BinOp::Mul, Expr::Num(k), e),
    }
}

/// Programs made so far. Instances with the same parameters share one, which
/// saves memory and lets the simulator evaluate them together.
#[derive(Default)]
pub(crate) struct Programs(HashMap<u64, Vec<Program>>);

impl Programs {
    fn get(&mut self, e: Expr<usize>, inputs: usize) -> Program {
        let same = self.0.entry(fingerprint(&e, inputs as u64)).or_default();
        if let Some(p) = same.iter().find(|p| p.n_inputs() == inputs && *p.expr() == e) {
            return p.clone();
        }
        same.push(Program::new(e, inputs));
        same[same.len() - 1].clone()
    }
}

fn fingerprint(e: &Expr<usize>, seed: u64) -> u64 {
    let mix = |h: u64, x: u64| (h ^ x).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29);
    let of = |h: u64, e: &Expr<usize>| fingerprint(e, h);
    match e {
        Expr::Num(v) => mix(mix(seed, 1), v.to_bits()),
        Expr::Var(k) => mix(mix(seed, 2), *k as u64),
        Expr::Neg(a) => of(mix(seed, 3), a),
        Expr::Not(a) => of(mix(seed, 4), a),
        Expr::Bin(op, a, b) => of(of(mix(mix(seed, 5), *op as u64), a), b),
        Expr::If(c, a, b) => of(of(of(mix(seed, 6), c), a), b),
        Expr::Call(f, args) => args.iter().fold(mix(mix(seed, 7), *f as u64), of),
        Expr::Table(x, points) => {
            points.iter().fold(of(mix(seed, 8), x), |h, p| mix(mix(h, p.0.to_bits()), p.1.to_bits()))
        }
    }
}

impl<'d> Elaborator<'d> {
    /// The factor by which a value changes with temperature.
    fn temperature_factor(&self, l: &Live<'d>) -> Res<'d, f64> {
        let value = |f: &Option<Rc<Formula<'d>>>| f.as_ref().map(|f| self.scope.eval(f)).transpose();
        let card = |names: &[&str]| match &l.model {
            Some(m) => self.scope.card_value(m, names),
            None => Ok(None),
        };
        // What is given for the element itself comes first.
        let or_card = |own: Option<f64>, names: &[&str]| if own.is_some() { Ok(own) } else { card(names) };
        let tc1 = or_card(value(&l.tc1)?, &["tc1", "tc1r"])?.unwrap_or(0.0);
        let tc2 = or_card(value(&l.tc2)?, &["tc2", "tc2r"])?.unwrap_or(0.0);
        let tce = or_card(value(&l.tce)?, &["tce"])?;
        let tnom = card(&["tnom", "tref"])?;
        let heats = card(&["sw_et"])?.is_some_and(|v| v != 0.0);
        if let Some(m) = l.model.as_ref().filter(|_| heats) {
            // Where the value is a number, the device refuses such a card.
            let message = format!("model '{}': 'sw_et' is ignored, as in ngspice: self-heating is not simulated", m.name);
            self.scope.warn(m.name, message);
        }
        if let Some(m) = l.model.as_ref().filter(|_| tc1 != 0.0 || tc2 != 0.0 || tce.is_some()) {
            let message = format!("the temperature coefficients of model '{}' count here, although ngspice ignores them", m.name);
            self.scope.warn(m.name, message);
        }
        // Only a resistor's card has it. That it is a temperature is checked with the noise.
        let own = if l.gives == Gives::Resistance { card(&["t_abs"])? } else { None };
        let around = own.unwrap_or(self.scope.temp);
        let t = value(&l.temp)?.unwrap_or(around + value(&l.dtemp)?.unwrap_or(0.0));
        let dt = t - tnom.unwrap_or(self.circuit.options.tnom);
        Ok(match tce {
            Some(tce) => real::pow(1.01, tce * dt),
            None => 1.0 + dt * (tc1 + dt * tc2),
        })
    }

    pub fn live(&mut self, body: &Body<'d>, e: &Element<'d>, l: &Live<'d>) -> Res<'d, ()> {
        let mut inner = Vec::new();
        self.live_itself(body, e, l, &mut inner)?;
        for i in inner {
            let integral = matches!(i.is, Var::Integral { .. });
            let kind = if integral { Kind::BehavioralI } else { Kind::BehavioralQ };
            self.behavioral(e, &i.name, kind, [GROUND, i.node], i.of, i.inputs)?;
            if integral {
                self.storage(e, &i.name, i.node, 1.0)?;
                self.starts_at_zero(i.node, i.given);
            } else {
                self.circuit.derivatives.push(i.node);
                let name = format!("{}{}#r", self.scope.frame().path, i.name);
                self.add(e, Device::new(name, Kind::Resistor, &[i.node, GROUND]).with("r", 1.0).with("noisy", 0.0))?;
            }
        }
        Ok(())
    }

    /// The capacitor of a node inside an element.
    pub fn storage(&mut self, e: &Element<'d>, name: &str, node: NodeId, farads: f64) -> Res<'d, ()> {
        let name = format!("{}{name}#c", self.scope.frame().path);
        self.add(e, Device::new(name, Kind::Capacitor, &[node, GROUND]).with("c", farads)).map(|_| ())
    }

    /// The voltage of `node` is an integral over time. `given`: the netlist says where it starts.
    pub fn starts_at_zero(&mut self, node: NodeId, given: bool) {
        self.circuit.integrals.push(node);
        self.circuit.given_integrals.extend(given.then_some(node));
        // An `.ic` card that names the node comes later and wins.
        self.initial.push(Initial { node: Some(node), path: String::new(), name: "", value: 0.0, guess: false });
    }

    fn live_itself(&mut self, body: &Body<'d>, e: &Element<'d>, l: &Live<'d>, inner: &mut Vec<Inner<'d>>) -> Res<'d, ()> {
        let own_copies = l.m.as_ref().map_or(Ok(1.0), |m| self.multiplier(m))?;
        let m = own_copies * self.scope.frame().m;
        let mut factor = self.temperature_factor(l)?;
        if let Some(s) = &l.scale {
            let v = self.scope.eval(s)?;
            if !v.is_finite() {
                return fault(s.text, format!("'scale' of '{}' is {v}", e.name));
            }
            factor *= v;
        }
        if !(factor.is_finite() && (factor * m).is_finite()) {
            return fault(e.line, format!("the value of '{}' is too large for its temperature and multiplier", e.name));
        }
        if let Some(noisy) = l.noisy.as_ref().filter(|_| l.gives != Gives::Resistance) {
            if self.scope.eval(noisy)? != 0.0 {
                self.scope.warn(noisy.text, "the noise of elements described by expressions is not simulated");
            }
        }
        let text = l.formula.text;
        let nodes = [self.resolve(l.nodes[0]), self.resolve(l.nodes[1])];
        let transfer = l.transfer.as_ref().map(|t| self.transfer(e, t)).transpose()?;
        let mut low = Lowering {
            scope: &self.scope,
            body,
            globals: &self.global_nodes,
            circuit: &mut self.circuit,
            element: e.name,
            text,
            inputs: Vec::new(),
            inner,
        };

        // A charge is derived once more by its element, so a `ddt()` in it is the inner one of two and is
        // left as written, like every derivative of a derivative.
        let formula = match l.gives {
            Gives::Charge => l.formula.expr.clone(),
            _ => factors_inside(l.formula.expr.clone()),
        };

        // The voltage across the element.
        let across = |low: &mut Lowering<'_, 'd>| {
            let mut v = |n: NodeId| match n {
                GROUND => Expr::Num(0.0),
                n => low.input(Input::Known(Quantity::Voltage(n))),
            };
            Expr::bin(BinOp::Sub, v(nodes[0]), v(nodes[1]))
        };
        if let Some((states, own)) = transfer {
            let feedback: Vec<f64> = states.feedback.iter().map(|a| -a).collect();
            let x = low.lower(&formula)?;
            let into = low.weighted(&own, &feedback, Some(x));
            let into = (into, std::mem::take(&mut low.inputs));
            let through = match states.through {
                0.0 => None,
                k => Some(times(low.lower(&formula)?, k)),
            };
            let out = low.weighted(&own, &states.out, through);
            let inputs = low.inputs;
            if !own.is_empty() {
                self.integrators(e, &states, &own, into)?;
            }
            let (kind, out) = if l.gives == Gives::Voltage {
                single_voltage(e, own_copies)?;
                (Kind::BehavioralV, out)
            } else {
                (Kind::BehavioralI, times(out, m))
            };
            self.behavioral(e, e.name, kind, nodes, out, inputs)?;
            return Ok(());
        }
        match l.gives {
            Gives::Voltage => {
                single_voltage(e, own_copies)?;
                let v = times(low.lower(&formula)?, factor);
                let inputs = low.inputs;
                self.behavioral(e, e.name, Kind::BehavioralV, nodes, v, inputs)?;
                Ok(())
            }
            Gives::Charge => {
                let q = times(low.lower(&formula)?, factor * m);
                let inputs = low.inputs;
                self.behavioral(e, e.name, Kind::BehavioralQ, nodes, q, inputs)?;
                Ok(())
            }
            Gives::Resistance => {
                let r = times(low.lower(&formula)?, factor / m);
                let i = Expr::bin(BinOp::Div, across(&mut low), r.clone());
                let inputs = low.inputs;
                if m == 0.0 {
                    self.behavioral(e, e.name, Kind::BehavioralI, nodes, Expr::Num(0.0), inputs)?;
                    return Ok(());
                }
                let r = self.programs.get(r, inputs.len());
                let id = self.behavioral(e, e.name, Kind::BehavioralI, nodes, i, inputs)?;
                self.resistor_noise(e, l, id, r, m)
            }
            Gives::Current => {
                let (rest, charge) = split(formula);
                let mut part = |of: Expr<Var<'d>>| -> Res<'d, _> {
                    let value = times(low.lower(&of)?, factor * m);
                    Ok((value, std::mem::take(&mut low.inputs)))
                };
                let rest = rest.map(&mut part).transpose()?;
                let charge = charge.map(&mut part).transpose()?;
                let beside = rest.is_some();
                if let Some((i, inputs)) = rest {
                    self.behavioral(e, e.name, Kind::BehavioralI, nodes, i, inputs)?;
                }
                if let Some((q, inputs)) = charge {
                    let name = if beside { format!("{}#q", e.name) } else { e.name.to_string() };
                    self.behavioral(e, &name, Kind::BehavioralQ, nodes, q, inputs)?;
                }
                Ok(())
            }
            Gives::Capacitance => {
                let c = times(low.lower(&formula)?, factor * m);
                let inputs = low.inputs;
                self.capacitance(e, nodes, c, inputs)
            }
        }
    }

    /// Gives the source `id` the noise of the resistor that it stands for: `m` in
    /// parallel, which have the resistance `r` together.
    ///
    /// It is the noise of every other resistor with that value: thermal noise, and what a
    /// model says about it. ngspice has thermal noise alone, and only if the line says
    /// `noisy=1` or its variable `enable_noisy_r` is set; it forgets model, temperature
    /// and `m` there. But the precision resistors of SKY130 and GF180 are made like this,
    /// and without their noise a filter or a bandgap looks quieter than it is. The
    /// foundry's own results for GF180 have it.
    fn resistor_noise(&mut self, e: &Element<'d>, l: &Live<'d>, id: DeviceId, r: Program, m: f64) -> Res<'d, ()> {
        let value = |f: &Option<Rc<Formula<'d>>>| f.as_ref().map(|f| self.scope.eval(f)).transpose();
        let length = |v: Option<f64>| v.map(|v| v * self.scale);
        let (long, wide) = (value(&l.l)?, value(&l.w)?);
        let params = [
            ("noisy", value(&l.noisy)?),
            ("l", length(long)),
            ("w", length(wide)),
            ("temp", value(&l.temp)?),
            ("dtemp", value(&l.dtemp)?),
            ("copies", Some(m).filter(|m| *m != 1.0)),
        ];
        if let Some(model) = &l.model {
            let size =
                Size { l: long, w: wide, nf: 1.0, scale: self.scale, per_finger: false, hspice: false };
            self.circuit.devices[id as usize].model = Some(self.model(model, e.line, &size)?);
        }
        let device = &mut self.circuit.devices[id as usize];
        device.behavior.as_mut().expect("it has a current").resistance = Some(r);
        for (name, v) in params {
            if let Some(v) = v {
                device.params.set(name, v);
            }
        }
        Ok(())
    }

    /// `i = c dv/dt`. A capacitor of 1 pF between two nodes of its own sees the
    /// same voltage and so provides the derivative.
    fn capacitance(
        &mut self,
        e: &Element<'d>,
        nodes: [NodeId; 2],
        c: Expr<usize>,
        mut inputs: Vec<Input<'d>>,
    ) -> Res<'d, ()> {
        const REFERENCE: f64 = 1e-12;
        let name = format!("{}{}", self.scope.frame().path, e.name);
        let copy = self.circuit.helper_node(&format!("{name}#copy"));
        let plate = self.circuit.helper_node(&format!("{name}#plate"));
        let [p, n] = nodes;
        self.add(e, Device::new(format!("{name}#v"), Kind::Vcvs, &[copy, GROUND, p, n]).with("gain", 1.0))?;
        let sense = Device::new(format!("{name}#i"), Kind::VSource, &[copy, plate]).with_source(Source::dc(0.0));
        let sense = self.add(e, sense)?;
        self.add(e, Device::new(format!("{name}#c"), Kind::Capacitor, &[plate, GROUND]).with("c", REFERENCE))?;
        inputs.push(Input::Known(Quantity::Current(sense)));
        let rate = Expr::bin(BinOp::Div, Expr::Var(inputs.len() - 1), Expr::Num(REFERENCE));
        self.behavioral(e, e.name, Kind::BehavioralI, nodes, Expr::bin(BinOp::Mul, c, rate), inputs)?;
        Ok(())
    }

    pub fn behavioral(
        &mut self,
        e: &Element<'d>,
        name: &str,
        kind: Kind,
        nodes: [NodeId; 2],
        value: Expr<usize>,
        inputs: Vec<Input<'d>>,
    ) -> Res<'d, DeviceId> {
        let program = self.programs.get(value, inputs.len());
        let mut later = Vec::new();
        let quantities = inputs.iter().enumerate().map(|(k, input)| match *input {
            Input::Known(q) => q,
            Input::Voltage(name) => {
                later.push((Wanted::InputVoltage(k), name));
                Quantity::Voltage(GROUND)
            }
            Input::Current(name) => {
                later.push((Wanted::InputCurrent(k), name));
                Quantity::Current(0)
            }
        });
        let behavior = Behavior { program, inputs: quantities.collect(), resistance: None };
        let mut d = Device::new(format!("{}{name}", self.scope.frame().path), kind, &nodes);
        d.behavior = Some(behavior);
        let id = self.add(e, d)?;
        for (wanted, name) in later {
            self.postpone(id, wanted, name);
        }
        Ok(id)
    }
}
