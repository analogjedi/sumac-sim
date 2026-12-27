/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Works out expressions on the plots of a scope.

use crate::expr::{brief, parse, Expr, Family, Node, Op};
use crate::functions;
use crate::types::{Plotted, Problem, Row, Scope, Values, Vector};
use sumac_num::math::NAN;
use sumac_num::C64;
use std::cell::{Cell, OnceCell};

/// How many operations may wait for each other, those inside functions made with `define`
/// included. It ends a function that calls itself. Each takes stack, and 400 fit into the 2 MiB
/// that a thread has by default; the reader alone allows 100 for one expression.
const DEPTH: usize = 400;

/// How many functions made with `define` or `.func` one expression may call in all. Where each
/// of a row of functions calls the one before it twice, 60 of them would work for ever. No
/// expression that is meant needs a hundredth of this.
const CALLS: usize = 10_000;

/// The constants every simulator of this family knows, in SI units and as ngspice 47 has them.
/// They are the values fixed in 2019 for the SI, except `kelvin`, absolute zero in degrees
/// Celsius.
pub const CONSTANTS: [(&str, f64); 11] = [
    ("pi", std::f64::consts::PI),
    ("e", std::f64::consts::E),
    ("c", 299_792_458.0),
    ("kelvin", -273.15),
    ("echarge", 1.602176634e-19),
    ("boltz", 1.380649e-23),
    ("planck", 6.62607015e-34),
    ("yes", 1.0),
    ("true", 1.0),
    ("no", 0.0),
    ("false", 0.0),
];

/// Works out an expression. An element for which an operation has no value is `nan` or `inf`,
/// and the others keep theirs; a single number without a value is an error.
pub fn eval(expr: &Expr, scope: &dyn Scope) -> Result<Vector, Problem> {
    work_out(expr, scope, true)
}

/// The same for an expression without a signal in it, as the level of an event may be: a number
/// made of parameters and results.
pub(crate) fn eval_number(expr: &Expr, scope: &dyn Scope) -> Result<Vector, Problem> {
    work_out(expr, scope, false)
}

fn work_out(expr: &Expr, scope: &dyn Scope, signals: bool) -> Result<Vector, Problem> {
    let value = Env { scope, bound: &[], signals, depth: &Cell::new(0), calls: &Cell::new(0) }.value(&expr.node)?;
    Ok(Vector { turn: value.turn, ..Vector::new(expr.name(), value.unit, value.values) })
}

/// One real number: element 0, real part. `dropped` is set when an imaginary part was lost.
pub fn scalar(expr: &Expr, scope: &dyn Scope, dropped: &mut bool) -> Result<f64, Problem> {
    let [re, im] = eval(expr, scope)?.values.at(0);
    if re.is_nan() {
        return Err(Problem::new(format!("'{}' is not a number", brief(expr.text()))));
    }
    *dropped |= im != 0.0;
    Ok(re)
}

/// What an operation works on and gives.
#[derive(Clone, Debug)]
pub(crate) struct Value {
    pub values: Values,
    pub unit: String,
    /// The plot it came from, when that was named: its scale is there.
    pub plot: Option<String>,
    /// See [`Vector::turn`]. A sum with a phase in it and a multiple of one jump as well, so
    /// that `180 + 180/pi*vp(out)` is known for what it is. Any other operation loses it.
    pub turn: Option<f64>,
}

impl Value {
    pub fn number(x: f64) -> Value {
        Value::real(vec![x])
    }

    pub fn real(v: Vec<f64>) -> Value {
        Value { values: Values::Real(v), unit: String::new(), plot: None, turn: None }
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// The same with other numbers.
    pub fn with(self, values: Values) -> Value {
        Value { values, turn: None, ..self }
    }

    pub fn without_unit(self) -> Value {
        Value { unit: String::new(), ..self }
    }

    /// Element 0, for an index or a condition.
    pub fn first(&self) -> [f64; 2] {
        self.values.at(0)
    }
}

/// An argument of a function made with `define`. It is worked out when it is first used, and
/// once, however often the body names it.
struct Bound<'a> {
    name: &'a str,
    node: &'a Node,
    env: &'a Env<'a>,
    value: OnceCell<Result<Value, Problem>>,
}

/// Where names are looked up.
pub(crate) struct Env<'a> {
    pub scope: &'a dyn Scope,
    bound: &'a [Bound<'a>],
    /// Whether signals are worked on, and not only parameters: `pwr` is not the same for both.
    pub signals: bool,
    /// How many operations are waiting now.
    depth: &'a Cell<usize>,
    /// How many functions have been called.
    calls: &'a Cell<usize>,
}

impl Env<'_> {
    fn value(&self, node: &Node) -> Result<Value, Problem> {
        let depth = self.depth.get();
        if depth == DEPTH {
            return Err(Problem::new("the expression is nested too deep; does a function call itself?"));
        }
        self.depth.set(depth + 1);
        let value = self.operation(node);
        self.depth.set(depth);
        value
    }

    fn operation(&self, node: &Node) -> Result<Value, Problem> {
        match node {
            Node::Number(x, _) => Ok(Value::number(*x)),
            Node::Name { name, quoted } => self.named(name, *quoted),
            Node::Signal(family, name) => self.signal(*family, name),
            Node::Minus(a) => {
                let a = self.value(a)?;
                let values = map(&a.values, |x| -x, |z| -z);
                Ok(Value { turn: a.turn, ..a.with(values) })
            }
            Node::Not(a) => {
                let a = self.value(a)?;
                Ok(Value::real((0..a.len()).map(|k| truth(a.values.at(k)).map_or(NAN, |t| f64::from(!t))).collect()))
            },
            Node::Power(a, b) => functions::power(self.value(a)?, &self.value(b)?),
            Node::Chain(first, rest) => self.chain(first, rest),
            Node::Pair(a, b) => {
                let (a, b) = (self.value(a)?, self.value(b)?);
                let n = a.len().max(b.len());
                let j = C64::new(0.0, 1.0);
                let sum = (0..n).map(|k| pair(complex(a.values.at(k)) + j * complex(b.values.at(k)))).collect();
                Ok(a.with(Values::Complex(sum)))
            }
            Node::Choose(parts) => {
                let [condition, yes, no] = &**parts;
                let condition = self.value(condition)?;
                if condition.len() != 1 {
                    return Ok(choose(condition, self.value(yes)?, &self.value(no)?));
                }
                // Only the side that counts is worked out: the other one may have no value.
                let holds = truth(condition.first()).ok_or_else(|| Problem::new("the condition before '?' is not a number"))?;
                self.value(if holds { yes } else { no })
            }
            Node::Element { of, at, to, whole } => self.element(of, at, to.as_deref(), whole.as_deref()),
            Node::Call(name, arguments) => self.call(name, arguments),
        }
    }

    fn chain(&self, first: &Node, rest: &[(Op, Node)]) -> Result<Value, Problem> {
        let mut left = self.value(first)?;
        for (op, node) in rest {
            left = operate(*op, left, &self.value(node)?)?;
        }
        Ok(left)
    }

    fn element(&self, of: &Node, at: &Node, to: Option<&Node>, whole: Option<&str>) -> Result<Value, Problem> {
        let value = match self.value(of) {
            Ok(value) => value,
            // `data[3]` as the name of a node.
            Err(problem) => return whole.and_then(|name| self.stored(name)).ok_or(problem),
        };
        let position = |node: &Node| {
            let index = self.value(node)?;
            let x = index.first()[0];
            // The nearest whole number, a half upward, as ngspice does it.
            let k = (x + 0.5).floor();
            if k >= 0.0 && k < value.len() as f64 {
                Ok(k as usize)
            } else {
                let n = value.len();
                Err(Problem::new(format!("there is no element {x}: the vector has {n}, from 0 to {}", n - 1)))
            }
        };
        let from = position(at)?;
        let to = to.map_or(Ok(from), position)?;
        let order: Vec<usize> = if from <= to { (from..=to).collect() } else { (to..=from).rev().collect() };
        let values = match &value.values {
            Values::Real(v) => Values::Real(order.iter().map(|&k| v[k]).collect()),
            Values::Complex(v) => Values::Complex(order.iter().map(|&k| v[k]).collect()),
        };
        Ok(value.with(values))
    }

    /// A bare name. Outside quotes a signal is meant first, inside a parameter: a level written
    /// `'vdd/2'` is the parameter, also where a node has the same name.
    fn named(&self, name: &str, quoted: bool) -> Result<Value, Problem> {
        if let Some(bound) = self.bound.iter().find(|b| b.name.eq_ignore_ascii_case(name)) {
            return bound.value.get_or_init(|| bound.env.value(bound.node)).clone();
        }
        let parameter = || self.scope.parameter(name).map(Value::number);
        let found = if quoted { parameter().or_else(|| self.stored(name)) } else { self.stored(name).or_else(parameter) };
        if let Some(value) = found.or_else(|| self.constant(name)).filter(|v| v.len() > 0) {
            return Ok(value);
        }
        // Somebody may have defined a function `pole(n)`.
        if let Some((function, k)) = name.strip_suffix(')').and_then(|n| n.split_once('(')) {
            if let (Ok(k), Some(_)) = (k.parse(), self.scope.function(function, 1)) {
                return self.call(function, &[Node::Number(k, name.to_string())]);
            }
        }
        Err({
            Problem::new(match name {
                "all" | "allv" | "alli" => format!("'{name}' stands for several signals and cannot be part of an expression"),
                "hertz" => "'hertz' has a value only in an AC or noise analysis".to_string(),
                _ => format!("there is no signal, parameter or constant '{name}'"),
            })
        })
    }

    /// A vector of a plot, the current one or one named before a point.
    fn stored(&self, name: &str) -> Option<Value> {
        if let Some(plot) = self.scope.current() {
            let name = if name == "hertz" { "frequency" } else { name };
            if let Some(k) = plot.find(name) {
                return Some(vector(plot, k, None));
            }
        }
        let (prefix, rest) = name.split_once('.')?;
        let plot = self.scope.plot(prefix)?;
        Some(vector(plot, plot.find(rest)?, Some(prefix)))
    }

    fn constant(&self, name: &str) -> Option<Value> {
        let name = name.strip_prefix("const.").unwrap_or(name);
        if let Some(plot) = self.scope.plot("const") {
            if let Some(k) = plot.find(name) {
                return Some(vector(plot, k, None));
            }
        }
        if name == "i" {
            return Some(Value::number(0.0).with(Values::Complex(vec![[0.0, 1.0]])));
        }
        CONSTANTS.iter().find(|c| c.0 == name).map(|c| Value::number(c.1))
    }

    fn signal(&self, family: Family, name: &str) -> Result<Value, Problem> {
        // `define gain(a, b) v(a)/v(b)`: the names of the nodes are what the caller wrote.
        if let Some(bound) = self.bound.iter().find(|b| b.name.eq_ignore_ascii_case(name)) {
            return match bound.node {
                Node::Name { name, .. } | Node::Number(_, name) => bound.env.signal(family, name),
                _ => Err(Problem::new(format!("'{name}' must be the name of a signal in {}", family.written(name)))),
            };
        }
        if let Some(value) = self.stored(&family.written(name)).filter(|v| v.len() > 0) {
            return Ok(value);
        }
        // `v(ac1.out)` is the same as `ac1.v(out)`.
        if let Some((prefix, rest)) = name.split_once('.') {
            if let Some(plot) = self.scope.plot(prefix) {
                if let Some(k) = plot.find(&family.written(rest)) {
                    return Ok(vector(plot, k, Some(prefix)));
                }
            }
        }
        if family == Family::Voltage && matches!(name, "0" | "gnd") {
            return Ok(Value::number(0.0));
        }
        let written = family.written(name);
        // `@m1[w]` is a number of the circuit; a block can ask for it.
        if let (Family::Device, Some(x)) = (family, self.scope.parameter(&written)) {
            return Ok(Value::number(x));
        }
        Err(Problem::new(match family {
            _ if self.scope.current().is_none() => format!("there are no results to take {written} from"),
            Family::Device => format!("{written} is not among the results; name it on a .save card to record it"),
            Family::Voltage => format!("{written} is not among the results: no such node, or not saved"),
            Family::Current => format!("{written} is not among the results: no such source, or not saved"),
        }))
    }

    fn call(&self, name: &str, arguments: &[Node]) -> Result<Value, Problem> {
        let Some(function) = self.scope.function(name, arguments.len()) else {
            /// Enough for any function that a person writes.
            const MOST: usize = 32;
            if let Err(unknown) = functions::arguments(name) {
                let Some(takes) = (0..MOST).find(|n| self.scope.function(name, *n).is_some()) else { return Err(unknown) };
                let s = if takes == 1 { "" } else { "s" };
                return Err(Problem::new(format!("the function {name}() takes {takes} argument{s}, not {}", arguments.len())));
            }
            let values = arguments.iter().map(|a| self.value(a)).collect::<Result<Vec<_>, _>>()?;
            return functions::call(self, name, values);
        };
        self.calls.set(self.calls.get() + 1);
        if self.calls.get() > CALLS {
            return Err(Problem::new(format!("the expression calls more than {CALLS} functions, those within functions counted")));
        }
        let body = parse(&function.body).map_err(|p| Problem::new(format!("in the function {name}: {p}")))?;
        let bound: Vec<Bound> = function
            .arguments
            .iter()
            .zip(arguments)
            .map(|(name, node)| Bound { name, node, env: self, value: OnceCell::new() })
            .collect();
        Env { bound: &bound, ..*self }
            .value(&body.node)
            .map_err(|p| if p.message.starts_with("in the function") { p } else { Problem::new(format!("in the function {name}: {p}")) })
    }

    /// The scale of the plot that `value` is from.
    pub fn whole_scale(&self, value: &Value) -> Option<Value> {
        let plot = match &value.plot {
            Some(name) => self.scope.plot(name),
            None => self.scope.current(),
        }?;
        Some(vector(plot, plot.scale()?, None))
    }

    /// The elements of `value` that tell what a signal was, if it has one for each row of its plot
    /// and some of these are there only for what has flowed. `None` when all do.
    pub fn solved(&self, value: &Value) -> Option<Vec<usize>> {
        let plot = match &value.plot {
            Some(name) => self.scope.plot(name),
            None => self.scope.current(),
        }?;
        let rows = plot.rows().filter(|rows| rows.len() == value.len() && rows.contains(&Row::Within))?;
        Some((0..rows.len()).filter(|&k| rows[k] != Row::Within).collect())
    }

    /// The numbers that `value` is drawn over, as many as it has.
    pub fn scale(&self, value: &Value, function: &str) -> Result<Vec<f64>, Problem> {
        let Some(scale) = self.whole_scale(value) else {
            return Err(Problem::new(format!("{function}() needs a plot with a scale, time or frequency")));
        };
        let x = scale.values.real_parts();
        if x.len() < value.len() {
            return Err(Problem::new(format!(
                "{function}(): the vector has {} elements and the scale of its plot {}",
                value.len(),
                x.len()
            )));
        }
        Ok(x[..value.len()].to_vec())
    }
}

/// Vector `k` of a plot.
fn vector(plot: &dyn Plotted, k: usize, prefix: Option<&str>) -> Value {
    let values = match (plot.real(k), plot.complex(k)) {
        (Some(v), _) => Values::Real(v.to_vec()),
        (None, Some(v)) => Values::Complex(v.as_chunks::<2>().0.to_vec()),
        (None, None) => Values::Real(Vec::new()),
    };
    Value { values, unit: plot.unit(k).to_string(), plot: prefix.map(str::to_string), turn: plot.turn(k) }
}

pub(crate) fn complex([re, im]: [f64; 2]) -> C64 {
    C64::new(re, im)
}

pub(crate) fn pair(z: C64) -> [f64; 2] {
    [z.re, z.im]
}

/// One operation on each element.
pub(crate) fn map(v: &Values, real: impl Fn(f64) -> f64, both: impl Fn(C64) -> C64) -> Values {
    match v {
        Values::Real(v) => Values::Real(v.iter().map(|&x| real(x)).collect()),
        Values::Complex(v) => Values::Complex(v.iter().map(|&z| pair(both(complex(z)))).collect()),
    }
}

/// One operation on the elements of two vectors; the shorter goes on with its last value.
pub(crate) fn combine(a: &Values, b: &Values, real: impl Fn(f64, f64) -> f64, both: impl Fn(C64, C64) -> C64) -> Values {
    let n = a.len().max(b.len());
    match (a, b) {
        (Values::Real(a), Values::Real(b)) => {
            let (last_a, last_b) = (a.len() - 1, b.len() - 1);
            Values::Real((0..n).map(|k| real(a[k.min(last_a)], b[k.min(last_b)])).collect())
        }
        _ => Values::Complex((0..n).map(|k| pair(both(complex(a.at(k)), complex(b.at(k))))).collect()),
    }
}

/// A number is true unless it is zero; `nan` is neither.
fn truth([re, im]: [f64; 2]) -> Option<bool> {
    (!re.is_nan() && !im.is_nan()).then_some(re != 0.0 || im != 0.0)
}

fn operate(op: Op, a: Value, b: &Value) -> Result<Value, Problem> {
    // ngspice wants the real parts to be in order and the imaginary parts as well, so that in an
    // AC analysis not even `frequency gt 1k` holds anywhere there.
    let ordered = matches!(op, Op::Less | Op::LessEqual | Op::More | Op::MoreEqual);
    let turned = |v: &Value| (0..v.len()).any(|k| v.values.at(k)[1].abs() > 0.0);
    if ordered && (turned(&a) || turned(b)) {
        return Err(Problem::new("complex numbers have no order: compare vm() or vp(), mag(), real() or ph() of them"));
    }
    // 1 or 0 for each element, and `nan` where a side is `nan`: whether that holds is unknown.
    let compare = |holds: fn([f64; 2], [f64; 2]) -> bool| {
        let n = a.len().max(b.len());
        let one = |k| {
            let (x, y) = (a.values.at(k), b.values.at(k));
            if x.iter().chain(&y).any(|p| p.is_nan()) {
                NAN
            } else {
                f64::from(holds(x, y))
            }
        };
        Value::real((0..n).map(one).collect())
    };
    Ok(match op {
        Op::Add | Op::Sub => {
            let values = match op {
                Op::Add => combine(&a.values, &b.values, |x, y| x + y, |x, y| x + y),
                _ => combine(&a.values, &b.values, |x, y| x - y, |x, y| x - y),
            };
            let unit = if a.unit == b.unit || (b.unit.is_empty() && b.len() == 1) {
                a.unit.clone()
            } else if a.unit.is_empty() && a.len() == 1 {
                b.unit.clone()
            } else {
                String::new()
            };
            let turn = one_turn(a.turn, b.turn);
            Value { turn, ..joined(a, b, values, unit) }
        }
        Op::Mul => {
            let values = combine(&a.values, &b.values, |x, y| x * y, |x, y| x * y);
            let turn = times(&a, number(b)).or(times(b, number(&a)));
            let unit = match (a.unit.is_empty(), b.unit.is_empty()) {
                (false, true) => a.unit.clone(),
                (true, false) => b.unit.clone(),
                _ => String::new(),
            };
            Value { turn, ..joined(a, b, values, unit) }
        }
        Op::Div => {
            let values = combine(&a.values, &b.values, |x, y| x / y, |x, y| if y == C64::ZERO { x * (1.0 / 0.0) } else { x / y });
            let unit = if b.unit.is_empty() { a.unit.clone() } else { String::new() };
            let turn = times(&a, number(b).map(|x| 1.0 / x));
            return checked(Value { turn, ..joined(a, b, values, unit) }, "a division by zero");
        }
        Op::WholeRemainder => {
            let whole = |x: f64| x.abs().floor();
            let values = combine(
                &a.values,
                &b.values,
                |x, y| whole(x) % whole(y),
                |x, y| C64::new(whole(x.re) % whole(y.re), whole(x.im) % whole(y.im)),
            );
            return checked(joined(a, b, values, String::new()), "a remainder of a division by zero");
        }
        Op::Remainder => {
            let values = combine(&a.values, &b.values, |x, y| x % y, |x, y| C64::from(x.re % y.re));
            return checked(joined(a, b, values, String::new()), "a remainder of a division by zero");
        }
        Op::Less => compare(|x, y| x[0] < y[0]),
        Op::LessEqual => compare(|x, y| x[0] <= y[0]),
        Op::More => compare(|x, y| x[0] > y[0]),
        Op::MoreEqual => compare(|x, y| x[0] >= y[0]),
        Op::Equal => compare(|x, y| x == y),
        Op::NotEqual => compare(|x, y| x != y),
        Op::And => compare(|x, y| x != [0.0, 0.0] && y != [0.0, 0.0]),
        Op::Or => compare(|x, y| x != [0.0, 0.0] || y != [0.0, 0.0]),
    })
}

/// For each element of the condition that of one side or of the other.
pub(crate) fn choose(condition: Value, yes: Value, no: &Value) -> Value {
    let n = condition.len().max(yes.len()).max(no.len());
    let one = |k: usize| match truth(condition.values.at(k)) {
        Some(true) => yes.values.at(k),
        Some(false) => no.values.at(k),
        None => [NAN; 2],
    };
    let values = match (&yes.values, &no.values) {
        (Values::Real(_), Values::Real(_)) => Values::Real((0..n).map(|k| one(k)[0]).collect()),
        _ => Values::Complex((0..n).map(one).collect()),
    };
    let unit = if yes.unit == no.unit { yes.unit.clone() } else { String::new() };
    let first = Value { plot: condition.plot.or(yes.plot), ..Value::number(0.0) };
    joined(first, no, values, unit)
}

/// The result of an operation on two values: it is drawn over the scale of the first that
/// names a plot.
pub(crate) fn joined(a: Value, b: &Value, values: Values, unit: String) -> Value {
    Value { values, unit, plot: a.plot.or_else(|| b.plot.clone()), turn: None }
}

/// By how much a sum or a difference jumps where either side does.
pub(crate) fn one_turn(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    if a.is_some() && b.is_some() && a != b { None } else { a.or(b) }
}

/// The turn of a phase that is multiplied by a number.
fn times(phase: &Value, number: Option<f64>) -> Option<f64> {
    Some((phase.turn? * number?).abs()).filter(|t| t.is_normal())
}

fn number(v: &Value) -> Option<f64> {
    (v.len() == 1).then(|| v.first()[0])
}

/// A single number has to have a value.
pub(crate) fn checked(value: Value, what: &str) -> Result<Value, Problem> {
    let one = value.first();
    if value.len() == 1 && !(one[0].is_finite() && one[1].is_finite()) {
        return Err(Problem::new(format!("{what} has no value")));
    }
    Ok(value)
}
