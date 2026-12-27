/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Sources with a transfer function, `e1 out 0 laplace {v(in)} = {1/(1+s*1m)}`.
//!
//! The function has to be a ratio of two polynomials in `s`. It is worked out as one, with
//! numbers for coefficients, and becomes as many integrators in a row as the denominator has
//! powers: what engineers call the controllable form. With
//!
//! ```text
//! H(s) = (n0 + n1 s + ...) / (d0 + d1 s + ... + dn s^n)
//! ```
//!
//! the state `z1` is what comes in divided by the denominator, and the state `z(k+1)` is the
//! rate at which `zk` changes. The time of these rates is counted in units of the fastest root
//! that the denominator can have, or of the run if that is shorter, so that all states are about
//! as large as what comes in.

use crate::behavior::{own_node, sum, times, Input, Lowered, Lowering};
use crate::elaborate::Elaborator;
use crate::elements::Element;
use crate::expr::{fault, Res};
use crate::functions::{Meaning, FUNCTIONS};
use crate::scope::{any, Formula, Scope, Var};
use sumac_circuit::{Kind, NodeId, Quantity, GROUND};
use sumac_expr::{BinOp, Expr, Func};
use sumac_num::real;

/// The highest power of `s` in a denominator. Every one costs an unknown, and the more there
/// are, the more digits the sum of the states loses.
const HIGHEST: usize = 10;
/// The highest power on the way to the ratio, where a factor may still cancel.
const HIGHEST_BETWEEN: usize = 100;
/// A sum of two coefficients that is less than so much of them is a difference that rounding has
/// left. In place of 0 it would be a root at a frequency that nobody has written.
const NOTHING: f64 = 4.0 * f64::EPSILON;

/// Coefficients, that of the lowest power first. The last one is not 0, so 0 has none.
type Polynomial = Vec<f64>;

/// A transfer function as a ratio of polynomials.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Ratio {
    above: Polynomial,
    below: Polynomial,
}

/// Why something is no ratio of polynomials, without the name of the element.
type Outcome<T> = Result<T, String>;

fn trimmed(mut p: Polynomial) -> Polynomial {
    while p.last() == Some(&0.0) {
        p.pop();
    }
    p
}

fn add(a: &[f64], b: &[f64]) -> Outcome<Polynomial> {
    let at = |p: &[f64], k: usize| p.get(k).copied().unwrap_or(0.0);
    let sums = (0..a.len().max(b.len())).map(|k| {
        let (x, y) = (at(a, k), at(b, k));
        let sum = x + y;
        if sum.abs() <= NOTHING * x.abs().max(y.abs()) { 0.0 } else { sum }
    });
    finite(trimmed(sums.collect()))
}

fn multiply(a: &[f64], b: &[f64]) -> Outcome<Polynomial> {
    if a.is_empty() || b.is_empty() {
        return Ok(Vec::new());
    }
    let degree = a.len() + b.len() - 2;
    if degree > HIGHEST_BETWEEN {
        return Err(too_high(degree));
    }
    let mut out = vec![0.0; degree + 1];
    for (i, x) in a.iter().enumerate().filter(|x| *x.1 != 0.0) {
        for (j, y) in b.iter().enumerate().filter(|y| *y.1 != 0.0) {
            // A coefficient that is lost here would be a root that is lost.
            if (x * y).abs() < f64::MIN_POSITIVE {
                return Err(OUT_OF_RANGE.into());
            }
            out[i + j] += x * y;
        }
    }
    finite(trimmed(out))
}

const OUT_OF_RANGE: &str = "the coefficients of the transfer function are too large or too small for numbers";

fn finite(p: Polynomial) -> Outcome<Polynomial> {
    if p.iter().all(|c| c.is_finite()) { Ok(p) } else { Err(OUT_OF_RANGE.into()) }
}

fn too_high(degree: usize) -> String {
    format!("a transfer function of degree {degree} is not supported (up to {HIGHEST})")
}

const NO_DENOMINATOR: &str = "the denominator of the transfer function is 0";

impl Ratio {
    fn number(v: f64) -> Ratio {
        Ratio { above: trimmed(vec![v]), below: vec![1.0] }
    }

    fn times(&self, other: &Ratio) -> Outcome<Ratio> {
        Ok(Ratio { above: multiply(&self.above, &other.above)?, below: multiply(&self.below, &other.below)? })
    }

    fn over(&self, other: &Ratio) -> Outcome<Ratio> {
        if other.above.is_empty() {
            return Err(NO_DENOMINATOR.into());
        }
        Ok(Ratio { above: multiply(&self.above, &other.below)?, below: multiply(&self.below, &other.above)? })
    }

    fn plus(&self, other: &Ratio) -> Outcome<Ratio> {
        if self.below == other.below {
            return Ok(Ratio { above: add(&self.above, &other.above)?, below: self.below.clone() });
        }
        let above = add(&multiply(&self.above, &other.below)?, &multiply(&other.above, &self.below)?)?;
        Ok(Ratio { above, below: multiply(&self.below, &other.below)? })
    }

    fn negative(self) -> Ratio {
        Ratio { above: self.above.iter().map(|c| -c).collect(), ..self }
    }

    fn to_the(&self, n: f64) -> Outcome<Ratio> {
        if !(n >= 0.0 && n.fract() == 0.0) {
            return Err("a power of s needs a whole exponent that is not negative".into());
        }
        let degree = self.above.len().max(self.below.len()).saturating_sub(1) as f64 * n;
        if degree > HIGHEST_BETWEEN as f64 {
            return Err(too_high(degree as usize));
        }
        // The exponent may be huge where the base has lost its `s`, so by squares.
        let (mut product, mut square, mut left) = (Ratio::number(1.0), self.clone(), n);
        while left > 0.0 {
            if (left / 2.0).fract() != 0.0 {
                product = product.times(&square)?;
            }
            left = (left / 2.0).floor();
            if left > 0.0 {
                square = square.times(&square)?;
            }
        }
        Ok(product)
    }

    /// What `e` says about `s`, in the instance on top of the stack.
    pub fn of<'d>(scope: &Scope<'d>, e: &Expr<Var<'d>>, text: &'d str, name: &str) -> Res<'d, Ratio> {
        if !has_s(e) {
            return Ok(Ratio::number(scope.eval_expr(e, text)?));
        }
        let part = |e: &Expr<Var<'d>>| Ratio::of(scope, e, text, name);
        let refuse = |what: &str| {
            fault(text, format!("'{name}': the transfer function must be a ratio of polynomials in s; '{what}' cannot be used there"))
        };
        let power = |base: &Expr<Var<'d>>, exponent: &Expr<Var<'d>>| -> Res<'d, Outcome<Ratio>> {
            let n = if has_s(exponent) { f64::NAN } else { scope.eval_expr(exponent, text)? };
            Ok(part(base)?.to_the(n))
        };
        let found = match e {
            Expr::Var(Var::S) => Ok(Ratio { above: vec![0.0, 1.0], below: vec![1.0] }),
            Expr::Neg(a) => Ok(part(a)?.negative()),
            Expr::Bin(BinOp::Add, a, b) => part(a)?.plus(&part(b)?),
            Expr::Bin(BinOp::Sub, a, b) => part(a)?.plus(&part(b)?.negative()),
            Expr::Bin(BinOp::Mul, a, b) => part(a)?.times(&part(b)?),
            Expr::Bin(BinOp::Div, a, b) => part(a)?.over(&part(b)?),
            Expr::Bin(BinOp::Pow, a, b) => power(a, b)?,
            Expr::Var(Var::Pow(args)) => power(&args[0], &args[1])?,
            Expr::Bin(op, ..) => return refuse(sign(*op)),
            Expr::Not(_) => return refuse("!"),
            Expr::If(..) => return refuse("?:"),
            Expr::Call(f, _) => return refuse(function(*f)),
            Expr::Var(Var::Random { .. }) => return refuse("a random function"),
            Expr::Num(_) | Expr::Var(_) | Expr::Table(..) => return refuse("table"),
        };
        found.or_else(|message| fault(text, format!("'{name}': {message}")))
    }

    /// Without the powers of `s` that both have, and checked.
    fn checked(mut self) -> Outcome<Ratio> {
        while self.above.first() == Some(&0.0) && self.below.first() == Some(&0.0) {
            self.above.remove(0);
            self.below.remove(0);
        }
        if self.above.is_empty() {
            self.below = vec![1.0];
        }
        let (above, below) = (self.above.len().saturating_sub(1), self.below.len() - 1);
        if above > below {
            return Err(format!(
                "the numerator of the transfer function has degree {above} and the denominator degree {below}; the numerator must not be higher"
            ));
        }
        if below > HIGHEST {
            return Err(too_high(below));
        }
        Ok(self)
    }
}

fn has_s(e: &Expr<Var<'_>>) -> bool {
    any(e, &|v| matches!(v, Var::S))
}

fn sign(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Rem => "%",
        BinOp::Pow => "^",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        BinOp::And => "&&",
        BinOp::Or => "||",
    }
}

fn function(f: Func) -> &'static str {
    let is = |m: Meaning| matches!(m, Meaning::Plain(g) | Meaning::Many(g) if g == f);
    FUNCTIONS.iter().find(|k| is(k.1)).map_or("limit", |k| k.0)
}

/// The equations of a transfer function: `dz(k)/dt = w z(k+1)`, for the last state
/// `dz(n)/dt = w (x - sum of feedback(k) z(k))`, and what comes out is the sum of
/// `out(k) z(k)` and `through x`.
#[derive(Debug)]
pub(crate) struct States {
    pub w: f64,
    pub feedback: Vec<f64>,
    pub out: Vec<f64>,
    pub through: f64,
    /// So many of the first states are integrals that nothing holds: the powers of `s` in the
    /// denominator.
    pub integrals: usize,
}

impl States {
    /// `stop` is the end of the transient analysis, if there is one.
    pub fn new(ratio: Ratio, stop: Option<f64>) -> Outcome<States> {
        let Ratio { above, below } = ratio.checked()?;
        let n = below.len() - 1;
        let last = below[n];
        // No root is larger than twice this.
        let bounds = below[..n].iter().enumerate().filter(|d| *d.1 != 0.0).map(|(k, d)| real::pow((d / last).abs(), 1.0 / (n - k) as f64));
        // What is integrated over a run much shorter than that stays small. Measured in parts of
        // the run it does not, and then `vntol` is a tolerance for it.
        let w = bounds.chain(stop.map(|t| 1.0 / t)).fold(0.0, f64::max);
        let w = if w == 0.0 { 1.0 } else { w };
        // From the powers of w: products of w first would leave the range of numbers sooner.
        let scaled = |p: &[f64], k: usize| p.get(k).map_or(0.0, |c| c / last * real::pow(w, k as f64 - n as f64));
        let feedback: Vec<f64> = (0..n).map(|k| scaled(&below, k)).collect();
        let through = scaled(&above, n);
        let out: Vec<f64> = (0..n).map(|k| scaled(&above, k) - feedback[k] * through).collect();
        let states = States { w, feedback, out, through, integrals: below.iter().take_while(|d| **d == 0.0).count() };
        let numbers = || states.feedback.iter().chain(&states.out).chain([&states.through, &states.w]);
        let lost = below[..n].iter().zip(&states.feedback).any(|(d, a)| *d != 0.0 && *a == 0.0);
        let farads = 1.0 / w;
        if lost || !(farads > 0.0 && farads.is_finite()) || !numbers().all(|c| c.is_finite()) {
            return Err(OUT_OF_RANGE.into());
        }
        Ok(states)
    }
}

impl<'d> Elaborator<'d> {
    /// The states of the element, each the voltage of a node of its own, and what comes out.
    pub fn transfer(&mut self, e: &Element<'d>, transfer: &Formula<'d>) -> Res<'d, (States, Vec<NodeId>)> {
        let ratio = Ratio::of(&self.scope, &transfer.expr, transfer.text, e.name)?;
        let stop = self.timing.map(|t| t.stop).filter(|t| t.is_finite() && *t > 0.0);
        let states = States::new(ratio, stop).or_else(|message| fault(transfer.text, format!("'{}': {message}", e.name)))?;
        let path = self.scope.frame().path.clone();
        let mut nodes = Vec::new();
        for k in 1..=states.feedback.len() {
            nodes.push(own_node(&mut self.circuit, &path, &format!("{}#s{k}", e.name), transfer.text)?);
        }
        Ok((states, nodes))
    }

    /// The integrators: a current into the capacitor of every state. `input` is what flows into
    /// the last one, with the inputs of that expression.
    pub fn integrators(&mut self, e: &Element<'d>, states: &States, nodes: &[NodeId], input: Lowered<'d>) -> Res<'d, ()> {
        let mut input = Some(input);
        for (k, &node) in nodes.iter().enumerate() {
            let name = format!("{}#s{}", e.name, k + 1);
            let (value, inputs) = match nodes.get(k + 1) {
                Some(&next) => (Expr::Var(0), vec![Input::Known(Quantity::Voltage(next))]),
                None => input.take().expect("there is one last state"),
            };
            self.behavioral(e, &name, Kind::BehavioralI, [GROUND, node], value, inputs)?;
            self.storage(e, &name, node, 1.0 / states.w)?;
            if k < states.integrals {
                self.starts_at_zero(node, false);
            }
        }
        Ok(())
    }
}

impl<'d> Lowering<'_, 'd> {
    /// The sum of the states, each times its factor, and of `more`.
    pub fn weighted(&mut self, nodes: &[NodeId], factors: &[f64], more: Option<Expr<usize>>) -> Expr<usize> {
        let mut terms: Vec<Expr<usize>> = more.into_iter().collect();
        for (&node, &factor) in nodes.iter().zip(factors).filter(|t| *t.1 != 0.0) {
            let state = self.input(Input::Known(Quantity::Voltage(node)));
            terms.push(times(state, factor));
        }
        sum(terms).unwrap_or(Expr::Num(0.0))
    }
}
