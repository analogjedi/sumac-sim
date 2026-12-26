/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The functions of an expression.

use crate::eval::{choose, combine, complex, joined, map, pair, Env, Value};
use crate::expr::signal_function;
use crate::spectrum::{grid_step, to_lines, to_rows};
use crate::table::pick;
use crate::types::{Problem, Values};
use sumac_num::{math, real, C64};
use std::f64::consts::{LN_10, PI, TAU};

/// The longest vector `vector(n)` makes: 160 MB of numbers. A slip in `n` should end with a
/// message and not with a machine out of memory.
const LONGEST: f64 = 20e6;

/// The largest mean of `poisson()`, which counts its events one by one.
const MOST_EVENTS: f64 = 1e6;

const J: C64 = C64 { re: 0.0, im: 1.0 };

/// Works out a built-in function. `values` are its arguments.
pub(crate) fn call(env: &Env<'_>, name: &str, mut values: Vec<Value>) -> Result<Value, Problem> {
    let wanted = arguments(name)?;
    let many = matches!(name, "min" | "max") && !values.is_empty();
    if values.len() != wanted && !many {
        return Err(Problem::new(format!(
            "{name}() takes {wanted} argument{}, not {}",
            if wanted == 1 { "" } else { "s" },
            values.len()
        )));
    }
    let mut rest = values.split_off(1).into_iter();
    let a = values.pop().expect("one argument at least");
    let mut next = || rest.next().expect("as many as were counted");
    // What an angle is multiplied with to be in radians.
    let angle = if env.scope.degrees() { PI / 180.0 } else { 1.0 };
    let single = a.len() == 1;
    let result = match name {
        "mag" | "abs" => a.real_result(f64::abs, C64::abs),
        "real" | "re" => a.real_result(|x| x, |z| z.re),
        "imag" => a.real_result(|_| 0.0, |z| z.im),
        "conj" => a.each(|x| x, C64::conj),
        "j" => {
            let values = (0..a.len()).map(|k| pair(J * complex(a.values.at(k)))).collect();
            a.with(Values::Complex(values))
        }
        "ph" | "phase" => {
            let turn = matches!(a.values, Values::Complex(_)).then_some(TAU / angle);
            Value { turn, ..a.real_result(|x| C64::from(x).arg() / angle, |z| z.arg() / angle).without_unit() }
        }
        "cph" => {
            let phase = a.real_result(|x| C64::from(x).arg(), C64::arg).without_unit();
            let whole = unwrap(&phase.values.real_parts(), TAU).iter().map(|x| x / angle).collect();
            phase.with(Values::Real(whole))
        }
        "unwrap" => {
            let whole = unwrap(&a.values.real_parts(), 360.0);
            a.with(Values::Real(whole))
        }
        "db" => {
            let mut level = a.real_result(|x| 20.0 * real::log10(x.abs()), |z| 20.0 * real::log10(z.abs()));
            level.unit = "dB".to_string();
            level
        }
        "log10" => a.each(real::log10, |z| ln(z) * (1.0 / LN_10)).without_unit(),
        "ln" | "log" => a.each(real::ln, ln).without_unit(),
        "exp" => a.each(real::exp, exp).without_unit(),
        "sqrt" => {
            // A vector with one negative element is complex as a whole, so that no element is
            // lost.
            let below = matches!(&a.values, Values::Real(v) if v.iter().any(|x| *x < 0.0));
            let a = if below { a.into_complex() } else { a };
            a.each(f64::sqrt, sqrt).without_unit()
        }
        "sin" => a.each(|x| real::sin(x * angle), |z| sin(z * angle)).without_unit(),
        "cos" => a.each(|x| real::cos(x * angle), |z| cos(z * angle)).without_unit(),
        "tan" => a.each(|x| real::tan(x * angle), |z| sin(z * angle) / cos(z * angle)).without_unit(),
        "asin" => a.each(|x| real::asin(x) / angle, |z| -J * asinh(J * z) * (1.0 / angle)).without_unit(),
        "acos" => a.each(|x| real::acos(x) / angle, |z| (C64::from(PI / 2.0) + J * asinh(J * z)) * (1.0 / angle)).without_unit(),
        "atan" | "arctan" => a.each(|x| real::atan(x) / angle, |z| -J * atanh(J * z) * (1.0 / angle)).without_unit(),
        "sinh" => a.each(real::sinh, |z| (exp(z) - exp(-z)) * 0.5).without_unit(),
        "cosh" => a.each(real::cosh, |z| (exp(z) + exp(-z)) * 0.5).without_unit(),
        "tanh" => a.each(real::tanh, tanh).without_unit(),
        "asinh" => a.each(real::asinh, asinh).without_unit(),
        "acosh" => a.each(real::acosh, |z| ln(z + sqrt(z + C64::ONE) * sqrt(z - C64::ONE))).without_unit(),
        "atanh" => a.each(real::atanh, atanh).without_unit(),
        "floor" => a.each(f64::floor, |z| C64::new(z.re.floor(), z.im.floor())),
        "ceil" => a.each(f64::ceil, |z| C64::new(z.re.ceil(), z.im.ceil())),
        "nint" => a.each(f64::round_ties_even, |z| C64::new(z.re.round_ties_even(), z.im.round_ties_even())),
        "int" => a.real_result(f64::trunc, |z| z.re.trunc()),
        "sgn" => a.real_result(sign, |z| sign(z.re)).without_unit(),
        "pos" => a.real_result(|x| step(x, 0.0), |z| step(z.re, 0.0)).without_unit(),
        "u" => a.real_result(|x| step(x, 0.5), |z| step(z.re, 0.5)).without_unit(),
        "uramp" => a.real_result(|x| math::max(x, 0.0), |z| math::max(z.re, 0.0)),
        "sqr" => a.each(|x| x * x, |z| z * z).without_unit(),
        "norm" => {
            let solved = env.solved(&a).unwrap_or_else(|| (0..a.len()).collect());
            let largest = solved.into_iter().map(|k| complex(a.values.at(k)).abs()).fold(0.0, f64::max);
            if largest == 0.0 {
                return Err(Problem::new("norm() of a vector that is zero everywhere"));
            }
            a.each(|x| x / largest, |z| z * (1.0 / largest)).without_unit()
        }
        "length" => Value::number(a.len() as f64),
        "mean" => {
            let a = env.what_was(a);
            let [re, im] = sum(&a.values);
            let n = a.len() as f64;
            a.reduced([re / n, im / n])
        }
        "avg" => {
            let solved = env.solved(&a);
            let (mut sum, mut count) = (C64::ZERO, 0usize);
            // The first row was always solved.
            let mut mean = |k: usize, z: C64| {
                if solved.as_ref().is_none_or(|s| s.get(count) == Some(&k)) {
                    (sum, count) = (sum + z, count + 1);
                }
                sum * (1.0 / count as f64)
            };
            let values = match &a.values {
                Values::Real(v) => Values::Real(v.iter().enumerate().map(|(k, x)| mean(k, C64::from(*x)).re).collect()),
                Values::Complex(v) => Values::Complex(v.iter().enumerate().map(|(k, z)| pair(mean(k, complex(*z)))).collect()),
            };
            a.with(values)
        }
        "stddev" => {
            let a = env.what_was(a);
            let n = a.len() as f64;
            if single {
                return Err(Problem::new("stddev() needs two elements"));
            }
            let [re, im] = sum(&a.values);
            let mean = C64::new(re / n, im / n);
            let squares: f64 = (0..a.len()).map(|k| (complex(a.values.at(k)) - mean).norm_sq()).sum();
            Value { unit: a.unit, ..Value::number((squares / (n - 1.0)).sqrt()) }
        }
        "vecmax" | "maximum" => env.what_was(a).extreme(|x, best| x > best),
        "vecmin" | "minimum" => env.what_was(a).extreme(|x, best| x < best),
        "min" | "max" => {
            if rest.len() == 0 && !single {
                return Err(Problem::new(format!("{name}() compares its arguments; vec{name}() is the extreme of one signal")));
            }
            // Of complex numbers the real parts are compared.
            let first = move |x: f64, y: f64| if name == "min" { x < y } else { x > y };
            rest.fold(a, |a, b| {
                let values = combine(
                    &a.values,
                    &b.values,
                    |x, y| if x.is_nan() || first(x, y) { x } else { y },
                    |x, y| if x.re.is_nan() || first(x.re, y.re) { x } else { y },
                );
                let unit = if a.unit == b.unit || b.unit.is_empty() { a.unit.clone() } else { String::new() };
                joined(a, &b, values, unit)
            })
        }
        "pow" => return power(a, &next()),
        "pwr" | "pwrs" => {
            // ngspice makes a source of an expression with signals, and there `pwr` keeps the
            // sign of x. In a `.param` it is |x|^y.
            let signed = name == "pwrs" || env.signals;
            let b = next();
            let values = combine(
                &a.values,
                &b.values,
                |x, y| if signed { sign(x) * real::pow(x.abs(), y) } else { real::pow(x.abs(), y) },
                |x, y| C64::from(real::pow(x.abs(), y.re)),
            );
            joined(a, &b, values, String::new())
        }
        "atan2" => {
            let b = next();
            let values = combine(&a.values, &b.values, |y, x| real::atan2(y, x) / angle, |y, x| C64::from(real::atan2(y.re, x.re) / angle));
            joined(a, &b, values, String::new())
        }
        "if" | "ternary_fcn" => choose(a, next(), &next()),
        "limit" => {
            let (low, high) = (next(), next());
            let above = combine(&a.values, &low.values, math::max, |x, y| C64::from(math::max(x.re, y.re)));
            let values = combine(&above, &high.values, math::min, |x, y| C64::from(math::min(x.re, y.re)));
            let unit = a.unit.clone();
            joined(a, &low, values, unit)
        }
        "vector" => Value::real((0..count(&a)?).map(|k| k as f64).collect()),
        "cvector" => a_complex((0..count(&a)?).map(|k| [k as f64, 0.0]).collect()),
        "unitvec" => Value::real(vec![1.0; count(&a)?]),
        "integ" => {
            let x = env.scale(&a, name)?;
            let mut sum = C64::ZERO;
            let mut running = vec![[0.0, 0.0]];
            for k in 1..a.len() {
                sum += (complex(a.values.at(k - 1)) + complex(a.values.at(k))) * (0.5 * (x[k] - x[k - 1]));
                running.push(pair(sum));
            }
            a.with_pairs(running).without_unit()
        }
        "deriv" => {
            let x = env.scale(&a, name)?;
            let slopes = match env.solved(&a) {
                None => derivative(&x, &a.values)?,
                Some(solved) => {
                    let places: Vec<f64> = solved.iter().map(|&k| x[k]).collect();
                    let slopes = derivative(&places, &pick(&a.values, solved.iter().copied()))?;
                    // Between two solved rows on the line from one slope to the other. Of two rows
                    // at one moment each keeps its own.
                    let part = |p: usize| -> Vec<f64> {
                        let y: Vec<f64> = (0..slopes.len()).map(|k| slopes.at(k)[p]).collect();
                        let own = |k: usize| solved.binary_search(&k).map_or_else(|_| between(&places, &y, x[k]), |at| y[at]);
                        (0..x.len()).map(own).collect()
                    };
                    match &slopes {
                        Values::Real(_) => Values::Real(part(0)),
                        Values::Complex(_) => Values::Complex(part(0).into_iter().zip(part(1)).map(|(re, im)| [re, im]).collect()),
                    }
                }
            };
            a.with(slopes).without_unit()
        }
        "group_delay" => {
            let frequency = env.scale(&a, name)?;
            let phase: Vec<f64> = (0..a.len()).map(|k| complex(a.values.at(k)).arg()).collect();
            let slopes = derivative(&frequency, &Values::Real(unwrap(&phase, TAU)))?;
            let delay = slopes.real_parts().iter().map(|s| -s / TAU).collect();
            Value { unit: "s".to_string(), ..a.with(Values::Real(delay)) }
        }
        "vecd" => {
            let last = a.len() - 1;
            let step = |k: usize| complex(a.values.at((k + 1).min(last))) - complex(a.values.at(k.saturating_sub(1)));
            let steps = (0..a.len()).map(|k| pair(step(k))).collect();
            a.with_pairs(steps)
        }
        "m3avg" => {
            let last = a.len() - 1;
            let mean = |k: usize| {
                let at = |k: usize| complex(a.values.at(k));
                if k == 0 || k == last { at(k) } else { at(k - 1) * 0.25 + at(k) * 0.5 + at(k + 1) * 0.25 }
            };
            let means = (0..a.len()).map(|k| pair(mean(k))).collect();
            a.with_pairs(means)
        }
        "sortorder" => {
            let v = a.values.real_parts();
            let mut order: Vec<usize> = (0..v.len()).collect();
            order.sort_by(|&p, &q| v[p].total_cmp(&v[q]));
            Value::real(order.into_iter().map(|k| k as f64).collect())
        }
        "interpolate" => {
            let from = env.scale(&a, name)?;
            let current = env.scope.current().and_then(|p| Some((p, p.scale()?)));
            let to = current.and_then(|(p, k)| p.real(k)).ok_or_else(|| Problem::new("interpolate() needs a plot with a real scale to put the vector on"))?;
            let from = match env.solved(&a) {
                Some(solved) => solved.into_iter().map(|k| from[k]).collect(),
                None => from,
            };
            let was = env.what_was(a);
            let onto = to.iter().map(|&x| between(&from, &was.values.real_parts(), x)).collect();
            Value { plot: None, ..was.with(Values::Real(onto)) }
        }
        "fft" => {
            let Values::Real(rows) = &a.values else {
                return Err(Problem::new("fft() of a complex vector is not built"));
            };
            // A signal has a spectrum only on an even grid; other numbers are taken as they are.
            if let Some(time) = env.whole_scale(&a).filter(|time| time.len() == a.len()) {
                grid_step(&time.values.real_parts())?;
            }
            let lines = Values::Complex(to_lines(rows));
            Value { plot: None, ..a.with(lines) }
        }
        "ifft" => {
            if single {
                return Err(Problem::new("ifft() needs two lines at least"));
            }
            let lines: Vec<[f64; 2]> = (0..a.len()).map(|k| a.values.at(k)).collect();
            Value { plot: None, ..a.with(Values::Real(to_rows(&lines))) }
        }
        "sunif" | "sgauss" | "rnd" | "poisson" | "exponential" => {
            let drawn = a.values.real_parts().iter().map(|&x| random(env, name, x)).collect::<Result<_, _>>()?;
            a.with(Values::Real(drawn)).without_unit()
        }
        _ => unreachable!("arguments() knows only the names above"),
    };
    // One number that does not exist: ln(-1), or the mean of a vector with a gap. A vector
    // keeps what it has.
    if result.len() == 1 && result.first().iter().any(|x| x.is_nan() || (single && x.is_infinite() && name != "exp")) {
        return Err(Problem::new(format!("{name}() has no value here")));
    }
    Ok(result)
}

/// Whether an expression has this function without anybody having defined it. Names like `vdb`
/// belong to signals: a definition would never be asked.
pub fn built_in(name: &str) -> bool {
    signal_function(name).is_some() || arguments(name).is_ok()
}

/// How many arguments a built-in function takes.
pub(crate) fn arguments(name: &str) -> Result<usize, Problem> {
    Ok(match name {
        "mag" | "abs" | "real" | "re" | "imag" | "conj" | "j" | "ph" | "phase" | "cph" | "unwrap" | "db" | "log10" | "ln"
        | "log" | "exp" | "sqrt" | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "arctan" | "sinh" | "cosh" | "tanh"
        | "asinh" | "acosh" | "atanh" | "floor" | "ceil" | "nint" | "int" | "sgn" | "pos" | "u" | "uramp" | "sqr" | "norm"
        | "length" | "mean" | "avg" | "stddev" | "vecmax" | "maximum" | "vecmin" | "minimum" | "vector" | "cvector"
        | "unitvec" | "integ" | "deriv" | "group_delay" | "vecd" | "m3avg" | "sortorder" | "interpolate" | "fft" | "ifft"
        | "rnd" | "sgauss" | "sunif" | "poisson" | "exponential" => 1,
        "min" | "max" | "pow" | "pwr" | "pwrs" | "atan2" => 2,
        "limit" | "if" | "ternary_fcn" => 3,
        "par" => return Err(Problem::new("write par('expression'), with the quotes")),
        "timer" | "clock" | "mtimeavg" => return Err(Problem::new(format!("the function {name}() is not built"))),
        // Currents of transistors, as LTspice names them.
        "ic" | "ib" | "ie" | "id" | "ig" | "is" => {
            let instead = "i(device) is the current into its first node, and a source of 0 V in series measures any other";
            return Err(Problem::new(format!("there is no function '{name}': {instead}")));
        }
        _ => return Err(Problem::new(format!("there is no function '{name}'"))),
    })
}

/// One random number. `x` is the element of the argument in its place: what `rnd` stays below,
/// the mean of `poisson` and `exponential`, and nothing to the other two.
fn random(env: &Env<'_>, name: &str, x: f64) -> Result<f64, Problem> {
    let draw = || env.scope.random().ok_or_else(|| Problem::new(format!("{name}() is for a '.control' block: a card has no random numbers here")));
    Ok(match name {
        "sunif" => 2.0 * draw()? - 1.0,
        // Marsaglia's polar method.
        "sgauss" => loop {
            let (a, b) = (2.0 * draw()? - 1.0, 2.0 * draw()? - 1.0);
            let s = a * a + b * b;
            if s < 1.0 {
                break a * (-2.0 * real::ln(s) / s).sqrt();
            }
        },
        "rnd" => (draw()? * x.abs().trunc()).floor(),
        "exponential" => -x * real::ln(draw()?),
        "poisson" if (0.0..=MOST_EVENTS).contains(&x) => {
            // The events of a time of that length, each after a wait of mean 1.
            let (mut events, mut time) = (0.0, -real::ln(draw()?));
            while time <= x {
                events += 1.0;
                time -= real::ln(draw()?);
            }
            events
        }
        _ => return Err(Problem::new(format!("poisson() needs a mean between 0 and {MOST_EVENTS}, not {x}"))),
    })
}

/// `a ^ b`
pub(crate) fn power(a: Value, b: &Value) -> Result<Value, Problem> {
    let values = combine(&a.values, &b.values, real::pow, |x, y| {
        if x == C64::ZERO {
            return C64::from(real::pow(0.0, y.re));
        }
        // A whole power is a product, so that (3 , 4)^2 is exactly -7 , 24.
        if y.im == 0.0 && y.re.fract() == 0.0 && y.re.abs() <= 64.0 {
            let mut product = C64::ONE;
            for _ in 0..y.re.abs() as u32 {
                product *= x;
            }
            return if y.re < 0.0 { C64::ONE / product } else { product };
        }
        exp(y * ln(x))
    });
    let result = joined(a, b, values, String::new());
    if result.len() == 1 && result.first().iter().any(|x| x.is_nan() || x.is_infinite()) {
        return Err(Problem::new("a power has no value: zero to a negative one, or a negative number to a broken one"));
    }
    Ok(result)
}

impl Env<'_> {
    /// A signal without the elements that only hold what has flowed.
    fn what_was(&self, a: Value) -> Value {
        match self.solved(&a) {
            Some(solved) => {
                let values = pick(&a.values, solved.into_iter());
                a.with(values)
            }
            None => a,
        }
    }
}

impl Value {
    fn each(self, real: impl Fn(f64) -> f64, both: impl Fn(C64) -> C64) -> Value {
        let values = map(&self.values, real, both);
        self.with(values)
    }

    fn real_result(self, real: impl Fn(f64) -> f64, both: impl Fn(C64) -> f64) -> Value {
        let values = match &self.values {
            Values::Real(v) => v.iter().map(|&x| real(x)).collect(),
            Values::Complex(v) => v.iter().map(|&z| both(complex(z))).collect(),
        };
        self.with(Values::Real(values))
    }

    fn into_complex(self) -> Value {
        let values = (0..self.len()).map(|k| self.values.at(k)).collect();
        self.with(Values::Complex(values))
    }

    /// Pairs worked out from a vector are complex only if the vector was.
    fn with_pairs(self, pairs: Vec<[f64; 2]>) -> Value {
        let values = match &self.values {
            Values::Real(_) => Values::Real(pairs.iter().map(|z| z[0]).collect()),
            Values::Complex(_) => Values::Complex(pairs),
        };
        self.with(values)
    }

    fn reduced(self, one: [f64; 2]) -> Value {
        Value { plot: None, ..self.with_pairs(vec![one]) }
    }

    /// The largest or smallest element; of complex numbers, of each part on its own, as ngspice
    /// does it.
    fn extreme(self, better: impl Fn(f64, f64) -> bool) -> Value {
        let part = |p: usize| {
            (0..self.len()).map(|k| self.values.at(k)[p]).reduce(|best, x| if x.is_nan() || better(x, best) { x } else { best })
        };
        let one = [part(0).unwrap_or(math::NAN), part(1).unwrap_or(math::NAN)];
        self.reduced(one)
    }
}

fn a_complex(v: Vec<[f64; 2]>) -> Value {
    Value::number(0.0).with(Values::Complex(v))
}

/// The length that `vector(n)` asks for: the whole part of the size of `n`, at least one.
fn count(n: &Value) -> Result<usize, Problem> {
    let n = n.first()[0].abs().floor();
    if n > LONGEST {
        return Err(Problem::new(format!("a vector of {n} elements is too long; {LONGEST} is the most")));
    }
    Ok((n as usize).max(1))
}

fn sum(v: &Values) -> [f64; 2] {
    match v {
        Values::Real(v) => [v.iter().sum(), 0.0],
        Values::Complex(v) => v.iter().fold([0.0, 0.0], |s, z| [s[0] + z[0], s[1] + z[1]]),
    }
}

fn sign(x: f64) -> f64 {
    match x {
        x if x > 0.0 => 1.0,
        x if x < 0.0 => -1.0,
        x => x,
    }
}

/// 0 below zero, 1 above it.
fn step(x: f64, at_zero: f64) -> f64 {
    if x.is_nan() {
        x
    } else if x == 0.0 {
        at_zero
    } else {
        f64::from(x > 0.0)
    }
}

/// Takes whole turns out of the steps of a phase, so that none is longer than half a turn.
fn unwrap(phase: &[f64], turn: f64) -> Vec<f64> {
    let mut whole = 0.0;
    let mut before: Option<f64> = None;
    phase
        .iter()
        .map(|&p| {
            if let Some(before) = before {
                let turns = ((p - before) / turn).round();
                if turns.is_finite() {
                    whole -= turns * turn;
                }
            }
            before = Some(p);
            p + whole
        })
        .collect()
}

/// The slope at each element: of the parabola through it and its two neighbours, at both ends
/// of the parabola through the first or last three. This is what ngspice does with its
/// polynomial of degree 2. Beside a jump (two elements at one place) and where a sweep starts
/// again, the slope is that of the line on the other side.
fn derivative(x: &[f64], y: &Values) -> Result<Values, Problem> {
    let n = x.len();
    // The line from element k to the next: its length and its slope.
    let line = |k: usize| {
        let h = x[k + 1] - x[k];
        (h, (complex(y.at(k + 1)) - complex(y.at(k))) * (1.0 / h))
    };
    let forward = x.windows(2).map(|w| w[1] - w[0]).find(|h| *h != 0.0).ok_or_else(|| Problem::new("a slope needs two elements"))?;
    let slope = |k: usize| {
        if n == 2 {
            return line(0).1;
        }
        let middle = k.clamp(1, n - 2);
        let ((h1, s1), (h2, s2)) = (line(middle - 1), line(middle));
        if h1 * h2 <= 0.0 {
            return if h2 == 0.0 || (h1 != 0.0 && h1 * forward > 0.0) { s1 } else { s2 };
        }
        let bend = (s2 - s1) * (1.0 / (h1 + h2));
        if k < middle {
            s1 - bend * h1
        } else if k > middle {
            s2 + bend * h2
        } else {
            (s1 * h2 + s2 * h1) * (1.0 / (h1 + h2))
        }
    };
    let slopes: Vec<[f64; 2]> = (0..n).map(|k| pair(slope(k))).collect();
    Ok(match y {
        Values::Real(_) => Values::Real(slopes.iter().map(|z| z[0]).collect()),
        Values::Complex(_) => Values::Complex(slopes),
    })
}

/// The value at `x` of the straight lines through the points, whose places rise. Outside them
/// there is none.
fn between(places: &[f64], y: &[f64], x: f64) -> f64 {
    let k = places.partition_point(|&p| p <= x);
    if k == 0 {
        return math::NAN;
    }
    if places[k - 1] == x || k == places.len() {
        return if places[k - 1] == x { y[k - 1] } else { math::NAN };
    }
    let part = (x - places[k - 1]) / (places[k] - places[k - 1]);
    y[k - 1] + (y[k] - y[k - 1]) * part
}

fn exp(z: C64) -> C64 {
    C64::polar(real::exp(z.re), z.im)
}

fn ln(z: C64) -> C64 {
    C64::new(real::ln(z.abs()), z.arg())
}

/// The root whose real part is not negative.
fn sqrt(z: C64) -> C64 {
    let size = z.abs();
    if size == 0.0 {
        return C64::ZERO;
    }
    // The larger part first, so that nothing is lost in a difference.
    let large = ((size + z.re.abs()) * 0.5).sqrt();
    let small = z.im.abs() / (2.0 * large);
    let (re, im) = if z.re >= 0.0 { (large, small) } else { (small, large) };
    C64::new(re, if z.im < 0.0 { -im } else { im })
}

fn sin(z: C64) -> C64 {
    C64::new(real::sin(z.re) * real::cosh(z.im), real::cos(z.re) * real::sinh(z.im))
}

fn cos(z: C64) -> C64 {
    C64::new(real::cos(z.re) * real::cosh(z.im), -(real::sin(z.re) * real::sinh(z.im)))
}

fn tanh(z: C64) -> C64 {
    // Far out both exponentials overflow and the value is 1 or -1.
    if z.re.abs() > 20.0 {
        return C64::from(z.re.signum());
    }
    (exp(z) - exp(-z)) / (exp(z) + exp(-z))
}

fn asinh(z: C64) -> C64 {
    ln(z + sqrt(z * z + C64::ONE))
}

fn atanh(z: C64) -> C64 {
    (ln(C64::ONE + z) - ln(C64::ONE - z)) * 0.5
}
