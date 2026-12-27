/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use crate::ast::{BinOp, Expr, Func};
use crate::bounds::Bounds;
use crate::functions::{
    binary_func, binary_func_slopes, finite, operator, operator_slopes, unary, unary_fault, unary_slope, whole_quotient,
};
use sumac_num::math;
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;

/// An expression ready for repeated evaluation over numbered inputs.
///
/// The expression becomes a list of single operations in which every repeated
/// subexpression appears once. One pass forward through the list gives the
/// value, one pass backward gives the partial derivatives with respect to all
/// inputs together, whatever their number. Neither pass allocates memory.
///
/// The result is finite for all finite inputs; [`functions`](crate::functions)
/// says what is returned outside a function's domain and at its corners.
///
/// Copies share the operations, so cloning is cheap.
#[derive(Clone, Debug)]
pub struct Program(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    expr: Expr<usize>,
    n_inputs: usize,
    /// Follow the inputs in the list of values, and are followed in turn by
    /// the result of each operation.
    constants: Vec<f64>,
    ops: Vec<Op<u32>>,
    /// The operations whose value jumps somewhere: see [`Program::n_states`].
    jumps: Vec<u32>,
    /// The values by which some operation divides, but for constants other than 0.
    divisors: Vec<u32>,
    tables: Vec<Table>,
    /// Which value is the result.
    root: u32,
}

/// Which side of its jumps each operation is on, for one evaluation.
struct States<'a> {
    /// Where to stay, whatever the arguments say.
    held: Option<&'a [f64]>,
    /// Receives what the arguments say.
    now: &'a mut [f64],
}

/// One operation. `A` says where the operands are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Op<A> {
    Neg(A),
    Not(A),
    Square(A),
    Bin(BinOp, A, A),
    Unary(Func, A),
    Binary(Func, A, A),
    If(A, A, A),
    Table(u32, A),
}

/// Two programs are equal when they were made from equal expressions.
impl PartialEq for Program {
    fn eq(&self, other: &Program) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || (self.0.n_inputs == other.0.n_inputs && self.0.expr == other.0.expr)
    }
}

thread_local! {
    /// Values and slopes of the evaluation in progress. Grows to the size of
    /// the largest program and is then reused.
    static SCRATCH: Cell<Vec<f64>> = const { Cell::new(Vec::new()) };
}

impl Program {
    /// `n_inputs` must exceed every input number used in `expr`.
    ///
    /// # Panics
    /// If it does not, or if `expr` holds a function with the wrong number of
    /// arguments or a table without points.
    pub fn new(expr: Expr<usize>, n_inputs: usize) -> Self {
        let mut builder = Builder { n_inputs, ops: Vec::new(), seen: HashMap::new(), tables: Vec::new() };
        let root = builder.add(&expr);

        // Constants are only known now, so give everything its final place.
        let mut constants: Vec<f64> = Vec::new();
        let mut index: HashMap<u64, u32> = HashMap::new();
        for op in &builder.ops {
            op.operands(|a| {
                if let Operand::Num(bits) = a {
                    index.entry(bits).or_insert_with(|| {
                        constants.push(f64::from_bits(bits));
                        (n_inputs + constants.len() - 1) as u32
                    });
                }
            });
        }
        if let Operand::Num(bits) = root {
            index.entry(bits).or_insert_with(|| {
                constants.push(f64::from_bits(bits));
                (n_inputs + constants.len() - 1) as u32
            });
        }
        let first_op = (n_inputs + constants.len()) as u32;
        let place = |a: Operand| match a {
            Operand::Num(bits) => index[&bits],
            Operand::Input(i) => i,
            Operand::Op(k) => first_op + k,
        };
        let ops: Vec<Op<u32>> = builder.ops.iter().map(|op| op.map(place)).collect();
        let root = place(root);
        let jumps = (0..).zip(&ops).filter(|(_, op)| op.jumps(&builder.tables)).map(|(k, _)| k).collect();
        let may_be_zero = |a: &u32| (*a as usize).checked_sub(n_inputs).and_then(|k| constants.get(k)).is_none_or(|&c| c == 0.0);
        let divisors = ops.iter().filter_map(Op::divisor).filter(may_be_zero).collect();
        Program(Arc::new(Inner { expr, n_inputs, constants, ops, jumps, divisors, tables: builder.tables, root }))
    }

    /// Number of operations whose value jumps as their arguments move: comparisons,
    /// `u`, `sgn`, the ones that round, `%`, and tables with two values at one
    /// point. Between its jumps such an operation is in a *state*, a number that
    /// [`held`](Self::held) writes down.
    ///
    /// Not counted are functions that merely run off to infinity, and `atan2` where
    /// it turns from pi to -pi.
    pub fn n_states(&self) -> usize {
        self.0.jumps.len()
    }

    /// Value and partial derivatives, like [`eval`](Self::eval), or the value alone
    /// without `partials`. `now` receives the state that the inputs ask for of every
    /// operation that jumps. With `states`, the operations stay in those instead, and
    /// the expression goes on smoothly where it would jump. That does not show in `now`:
    /// where one operation decides about another, as in `a > (b > 0 ? 1 : 2)`, both are asked
    /// for the states in which the expression is without `states`.
    pub fn held(&self, inputs: &[f64], partials: Option<&mut [f64]>, states: Option<&[f64]>, now: &mut [f64]) -> f64 {
        let p = &*self.0;
        assert!(now.len() == p.jumps.len() && states.is_none_or(|s| s.len() == p.jumps.len()), "one state per jump");
        p.with_scratch(|scratch| {
            let (values, slopes) = scratch.split_at_mut(p.n_values());
            p.forward(inputs, values, Some(&mut States { held: states, now }));
            if let Some(partials) = partials {
                assert_eq!(partials.len(), p.n_inputs, "one partial derivative per input");
                p.backward(values, slopes, states);
                partials.copy_from_slice(&slopes[..p.n_inputs]);
            }
            let result = values[p.root as usize];
            if now.len() > 1 && states.is_some_and(|s| s != now) {
                p.forward(inputs, values, Some(&mut States { held: None, now }));
            }
            result
        })
    }

    pub fn n_inputs(&self) -> usize {
        self.0.n_inputs
    }

    pub fn expr(&self) -> &Expr<usize> {
        &self.0.expr
    }

    /// Whether the result is a sum of inputs with constant factors, and of a constant: then its
    /// slopes are the same everywhere. A form that only comes to that is not seen.
    pub fn is_linear(&self) -> bool {
        fn is_fixed(e: &Expr<usize>) -> bool {
            match e {
                Expr::Num(_) => true,
                Expr::Neg(a) => is_fixed(a),
                Expr::Bin(_, a, b) => is_fixed(a) && is_fixed(b),
                _ => false,
            }
        }
        fn is_linear(e: &Expr<usize>) -> bool {
            match e {
                Expr::Num(_) | Expr::Var(_) => true,
                Expr::Neg(a) => is_linear(a),
                Expr::Bin(BinOp::Add | BinOp::Sub, a, b) => is_linear(a) && is_linear(b),
                Expr::Bin(BinOp::Mul, a, b) => is_fixed(a) && is_linear(b) || is_linear(a) && is_fixed(b),
                Expr::Bin(BinOp::Div, a, b) => is_linear(a) && is_fixed(b),
                _ => false,
            }
        }
        is_linear(&self.0.expr)
    }

    /// Number of operations, a measure of the cost of one evaluation.
    pub fn len(&self) -> usize {
        self.0.ops.len()
    }

    /// Whether there is nothing to compute: the result is an input or a constant.
    pub fn is_empty(&self) -> bool {
        self.0.ops.is_empty()
    }

    /// Returns the value and writes the partial derivative with respect to each
    /// input into `partials` (length `n_inputs`, overwritten).
    pub fn eval(&self, inputs: &[f64], partials: &mut [f64]) -> f64 {
        let p = &*self.0;
        assert_eq!(partials.len(), p.n_inputs, "one partial derivative per input");
        p.with_scratch(|scratch| {
            let (values, slopes) = scratch.split_at_mut(p.n_values());
            p.forward(inputs, values, None);
            p.backward(values, slopes, None);
            for (d, s) in partials.iter_mut().zip(&*slopes) {
                *d = *s;
            }
            values[p.root as usize]
        })
    }

    /// The value alone.
    pub fn value(&self, inputs: &[f64]) -> f64 {
        let p = &*self.0;
        p.with_scratch(|scratch| {
            let values = &mut scratch[..p.n_values()];
            p.forward(inputs, values, None);
            values[p.root as usize]
        })
    }

    /// Limits of the value, and of its slope, while the inputs for which `runs`
    /// holds go from `from` to `to` together and the others stay as they are.
    /// Nothing if some operation has no useful limits there.
    pub fn bounds(&self, inputs: &[f64], runs: impl Fn(usize) -> bool, from: f64, to: f64) -> Option<Bounds> {
        let p = &*self.0;
        assert_eq!(inputs.len(), p.n_inputs, "number of inputs");
        // Taken out while in use, so that a panic or a second call finds an empty one.
        thread_local!(static ROOM: Cell<Vec<Bounds>> = const { Cell::new(Vec::new()) });
        let mut v = ROOM.take();
        v.clear();
        let input = |(k, &x)| if runs(k) { Bounds::running(from, to) } else { Bounds::constant(x) };
        v.extend(inputs.iter().enumerate().map(input));
        v.extend(p.constants.iter().map(|&x| Bounds::constant(x)));
        for op in &p.ops {
            let at = |a: u32| v[a as usize];
            let y = match *op {
                Op::Neg(a) => at(a).neg(),
                Op::Not(a) => at(a).not(),
                Op::Square(a) => at(a).square(),
                Op::Bin(op, a, b) => Bounds::binary(op, at(a), at(b))?,
                Op::Unary(f, a) => at(a).unary(f)?,
                Op::Binary(f, a, b) => Bounds::binary_func(f, at(a), at(b))?,
                Op::If(c, a, b) => Bounds::choose(at(c), at(a), at(b)),
                Op::Table(t, a) => {
                    let t = &p.tables[t as usize];
                    at(a).table(&t.points, |x| value_at(&t.points, x))
                }
            };
            v.push(y.finite());
        }
        let all = v[p.root as usize];
        ROOM.set(v);
        Some(all)
    }

    /// The same value, or the reason why it means nothing.
    ///
    /// Iterations may pass through points outside a function's domain, so
    /// [`eval`](Self::eval) and [`value`](Self::value) always give a number.
    /// A solution that ends at such a point is wrong, and this tells. Only what
    /// the result depends on counts: `x > 0 ? ln(x) : 0` is right everywhere.
    pub fn exact(&self, inputs: &[f64]) -> Result<f64, &'static str> {
        let p = &*self.0;
        p.with_scratch(|scratch| {
            let (values, needed) = scratch.split_at_mut(p.n_values());
            p.forward(inputs, values, None);
            p.fault(values, needed).map_or(Ok(values[p.root as usize]), Err)
        })
    }

    /// Whether some operation divides by a value that may be 0.
    pub fn can_divide_by_zero(&self) -> bool {
        !self.0.divisors.is_empty()
    }

    /// Whether the result depends on a division by exactly 0, by `/` or `%`, whatever else is
    /// wrong with it. A power of 0 is none: it has the value that HSPICE gives it.
    pub fn divides_by_zero(&self, inputs: &[f64]) -> bool {
        let p = &*self.0;
        p.with_scratch(|scratch| {
            let (values, needed) = scratch.split_at_mut(p.n_values());
            p.forward(inputs, values, None);
            let is_zero = |a: u32| values[a as usize] == 0.0;
            // The first look is cheap, and nearly always the last.
            p.divisors.iter().any(|&a| is_zero(a)) && {
                let mut found = false;
                p.each_needed(values, needed, |op| found |= op.divisor().is_some_and(is_zero));
                found
            }
        })
    }
}

impl Inner {
    fn n_values(&self) -> usize {
        self.n_inputs + self.constants.len() + self.ops.len()
    }

    /// Runs `f` on scratch space for the values and as many slopes.
    fn with_scratch<R>(&self, f: impl FnOnce(&mut [f64]) -> R) -> R {
        SCRATCH.with(|cell| {
            let mut scratch = cell.take();
            let n = 2 * self.n_values();
            if scratch.len() < n {
                scratch.resize(n, 0.0);
            }
            let r = f(&mut scratch[..n]);
            cell.set(scratch);
            r
        })
    }

    fn forward(&self, inputs: &[f64], v: &mut [f64], mut states: Option<&mut States<'_>>) {
        assert_eq!(inputs.len(), self.n_inputs, "number of inputs");
        let first_op = self.n_inputs + self.constants.len();
        v[..self.n_inputs].copy_from_slice(inputs);
        v[self.n_inputs..first_op].copy_from_slice(&self.constants);
        let mut jumps = self.jumps.iter().enumerate().peekable();
        for (k, op) in self.ops.iter().enumerate() {
            if let Some(states) = states.as_deref_mut() {
                if let Some((j, _)) = jumps.next_if(|j| *j.1 as usize == k) {
                    states.now[j] = self.state(op, v);
                    if let Some(state) = states.held.map(|h| h[j]).filter(|&h| h != states.now[j]) {
                        v[first_op + k] = finite(self.in_state(op, v, state));
                        continue;
                    }
                }
            }
            let at = |a: u32| v[a as usize];
            let y = match *op {
                Op::Neg(a) => -at(a),
                Op::Not(a) => {
                    if at(a) == 0.0 {
                        1.0
                    } else {
                        0.0
                    }
                }
                Op::Square(a) => at(a) * at(a),
                Op::Bin(BinOp::Add, a, b) => at(a) + at(b),
                Op::Bin(BinOp::Sub, a, b) => at(a) - at(b),
                Op::Bin(BinOp::Mul, a, b) => at(a) * at(b),
                Op::Bin(op, a, b) => operator(op, at(a), at(b)),
                Op::Unary(f, a) => unary(f, at(a)),
                Op::Binary(f, a, b) => binary_func(f, at(a), at(b)),
                Op::If(c, a, b) => {
                    if at(c) != 0.0 {
                        at(a)
                    } else {
                        at(b)
                    }
                }
                Op::Table(t, a) => value_at(&self.tables[t as usize].points, at(a)),
            };
            v[first_op + k] = finite(y);
        }
    }

    /// The state that its operands ask for of an operation that jumps.
    fn state(&self, op: &Op<u32>, v: &[f64]) -> f64 {
        let at = |a: u32| v[a as usize];
        match *op {
            Op::Bin(BinOp::Rem, a, b) => whole_quotient(at(a), at(b)),
            Op::Bin(op, a, b) => operator(op, at(a), at(b)),
            Op::Unary(f, a) => unary(f, at(a)),
            Op::Table(t, a) => self.tables[t as usize].section(at(a)) as f64,
            _ => unreachable!("{op:?} does not jump"),
        }
    }
    /// The value of such an operation in the given state.
    fn in_state(&self, op: &Op<u32>, v: &[f64], state: f64) -> f64 {
        let at = |a: u32| v[a as usize];
        match *op {
            Op::Bin(BinOp::Rem, a, b) => math::fma(-at(b), state, at(a)),
            Op::Table(t, a) => value_at(self.tables[t as usize].piece(state as usize), at(a)),
            // The state is the value.
            _ => state,
        }
    }

    /// `slope[i]` becomes the derivative of the result with respect to value `i`.
    /// `states` holds the operations that jump, as in `forward`.
    fn backward(&self, v: &[f64], slope: &mut [f64], states: Option<&[f64]>) {
        let first_op = self.n_inputs + self.constants.len();
        slope.fill(0.0);
        slope[self.root as usize] = 1.0;
        let state = |k: usize| states.zip(self.jumps.binary_search(&(k as u32)).ok()).map(|(s, j)| s[j]);
        for (k, op) in self.ops.iter().enumerate().rev() {
            let g = slope[first_op + k];
            // Most often the untaken side of a condition.
            if g == 0.0 {
                continue;
            }
            let at = |a: u32| v[a as usize];
            let y = v[first_op + k];
            // A slope may overflow by itself; times zero it would then be NaN.
            let mut pass = |a: u32, d: f64| {
                let s = &mut slope[a as usize];
                *s = finite(*s + finite(g * finite(d)));
            };
            match *op {
                Op::Neg(a) => pass(a, -1.0),
                Op::Not(_) => {}
                Op::Square(a) => pass(a, 2.0 * at(a)),
                Op::Bin(BinOp::Add, a, b) => {
                    pass(a, 1.0);
                    pass(b, 1.0);
                }
                Op::Bin(BinOp::Sub, a, b) => {
                    pass(a, 1.0);
                    pass(b, -1.0);
                }
                Op::Bin(BinOp::Mul, a, b) => {
                    pass(a, at(b));
                    pass(b, at(a));
                }
                Op::Bin(BinOp::Rem, a, b) if states.is_some() => {
                    pass(a, 1.0);
                    pass(b, -state(k).expect("a remainder jumps"));
                }
                Op::Bin(op, a, b) => {
                    let (da, db) = operator_slopes(op, at(a), at(b), y);
                    pass(a, da);
                    pass(b, db);
                }
                Op::Unary(f, a) => pass(a, unary_slope(f, at(a), y)),
                Op::Binary(f, a, b) => {
                    let (da, db) = binary_func_slopes(f, at(a), at(b), y);
                    pass(a, da);
                    pass(b, db);
                }
                Op::If(c, a, b) => pass(if at(c) != 0.0 { a } else { b }, 1.0),
                Op::Table(t, a) => {
                    let table = &self.tables[t as usize];
                    pass(a, slope_at(state(k).map_or(&table.points[..], |s| table.piece(s as usize)), at(a)));
                }
            }
        }
    }
}

impl Inner {
    /// What is wrong with the first operation that is outside its domain, of
    /// those that the result depends on. `needed` is scratch space.
    fn fault(&self, v: &[f64], needed: &mut [f64]) -> Option<&'static str> {
        let at = |a: u32| v[a as usize];
        let mut first = None;
        self.each_needed(v, needed, |op| {
            let fault = match *op {
                Op::Square(a) => BinOp::Mul.exact(at(a), at(a)).err(),
                Op::Bin(op, a, b) => op.exact(at(a), at(b)).err(),
                Op::Unary(f, a) => unary_fault(f, at(a)),
                Op::Binary(f, a, b) => f.exact(&[at(a), at(b)]).err(),
                Op::Neg(_) | Op::Not(_) | Op::If(..) | Op::Table(..) => None,
            };
            first = fault.or(first);
        });
        first
    }

    /// Hands out the operations that the result depends on, the last one first. `needed` is
    /// scratch space.
    fn each_needed(&self, v: &[f64], needed: &mut [f64], mut each: impl FnMut(&Op<u32>)) {
        let first_op = self.n_inputs + self.constants.len();
        needed.fill(0.0);
        needed[self.root as usize] = 1.0;
        for (k, op) in self.ops.iter().enumerate().rev() {
            if needed[first_op + k] == 0.0 {
                continue;
            }
            each(op);
            let at = |a: u32| v[a as usize];
            let mut need = |a: u32| needed[a as usize] = 1.0;
            match *op {
                Op::If(c, a, b) => {
                    need(c);
                    need(if at(c) != 0.0 { a } else { b });
                }
                Op::Bin(BinOp::And, a, _) if at(a) == 0.0 => need(a),
                Op::Bin(BinOp::Or, a, _) if at(a) != 0.0 => need(a),
                _ => op.operands(need),
            }
        }
    }
}

#[derive(Debug, PartialEq)]
struct Table {
    points: Vec<(f64, f64)>,
}

impl Table {
    /// Whether it has two values at one point.
    fn jumps(&self) -> bool {
        self.points.windows(2).any(|p| p[1].0 <= p[0].0)
    }
    /// Number of the piece without jumps that `x` lies in.
    fn section(&self, x: f64) -> usize {
        self.points.windows(2).filter(|p| p[1].0 <= p[0].0 && p[1].0 <= x).count()
    }
    /// The points of that piece. As a table of its own it goes on at its last value.
    fn piece(&self, section: usize) -> &[(f64, f64)] {
        self.points.chunk_by(|a, b| a.0 < b.0).nth(section).expect("a section of this table")
    }
}

/// The two points of a table on either side of `x`, or the outermost point twice.
fn around(p: &[(f64, f64)], x: f64) -> ((f64, f64), (f64, f64)) {
    let k = p.partition_point(|q| q.0 <= x);
    (p[k.max(1) - 1], p[k.min(p.len() - 1)])
}
fn value_at(points: &[(f64, f64)], x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    let (a, b) = around(points, x);
    if x <= a.0 || b.0 <= a.0 {
        a.1
    } else {
        a.1 + (b.1 - a.1) * ((x - a.0) / (b.0 - a.0))
    }
}
fn slope_at(p: &[(f64, f64)], x: f64) -> f64 {
    let segment = |k: usize| {
        // Segment `k` ends at point `k`; the outermost ones are level.
        if k == 0 || k == p.len() || p[k].0 <= p[k - 1].0 {
            0.0
        } else {
            (p[k].1 - p[k - 1].1) / (p[k].0 - p[k - 1].0)
        }
    };
    let below = p.partition_point(|q| q.0 < x);
    let above = p.partition_point(|q| q.0 <= x);
    if below == above {
        segment(below)
    } else {
        0.5 * segment(below) + 0.5 * segment(above)
    }
}

/// Where an operand is while the program is being built. Numbers are held as
/// bits so that operations can be compared and hashed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Operand {
    Num(u64),
    Input(u32),
    Op(u32),
}

impl Operand {
    fn num(x: f64) -> Self {
        // One zero is enough, and keeps identical subexpressions identical.
        Operand::Num(if x == 0.0 { 0 } else { x.to_bits() })
    }
    fn as_num(self) -> Option<f64> {
        match self {
            Operand::Num(bits) => Some(f64::from_bits(bits)),
            _ => None,
        }
    }
}

impl<A: Copy> Op<A> {
    /// Whether the value jumps somewhere.
    fn jumps(&self, tables: &[Table]) -> bool {
        match *self {
            Op::Bin(op, ..) => matches!(op, BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::Eq | BinOp::Ne | BinOp::Rem),
            Op::Unary(f, _) => matches!(f, Func::Sgn | Func::Floor | Func::Ceil | Func::Nint | Func::Int | Func::Step),
            Op::Table(t, _) => tables[t as usize].jumps(),
            _ => false,
        }
    }
    /// What it divides by.
    fn divisor(&self) -> Option<A> {
        match *self {
            Op::Bin(BinOp::Div | BinOp::Rem, _, b) => Some(b),
            _ => None,
        }
    }
    fn map<B>(self, f: impl Fn(A) -> B) -> Op<B> {
        match self {
            Op::Neg(a) => Op::Neg(f(a)),
            Op::Not(a) => Op::Not(f(a)),
            Op::Square(a) => Op::Square(f(a)),
            Op::Bin(op, a, b) => Op::Bin(op, f(a), f(b)),
            Op::Unary(g, a) => Op::Unary(g, f(a)),
            Op::Binary(g, a, b) => Op::Binary(g, f(a), f(b)),
            Op::If(c, a, b) => Op::If(f(c), f(a), f(b)),
            Op::Table(t, a) => Op::Table(t, f(a)),
        }
    }
    fn operands(&self, mut f: impl FnMut(A)) {
        match *self {
            Op::Neg(a) | Op::Not(a) | Op::Square(a) | Op::Unary(_, a) | Op::Table(_, a) => f(a),
            Op::Bin(_, a, b) | Op::Binary(_, a, b) => {
                f(a);
                f(b);
            }
            Op::If(a, b, c) => {
                f(a);
                f(b);
                f(c);
            }
        }
    }
}

struct Builder {
    n_inputs: usize,
    ops: Vec<Op<Operand>>,
    seen: HashMap<Op<Operand>, u32>,
    tables: Vec<Table>,
}

impl Builder {
    fn push(&mut self, op: Op<Operand>) -> Operand {
        let ops = &mut self.ops;
        Operand::Op(*self.seen.entry(op).or_insert_with(|| {
            ops.push(op);
            ops.len() as u32 - 1
        }))
    }

    fn add(&mut self, e: &Expr<usize>) -> Operand {
        match e {
            Expr::Num(x) => Operand::num(*x),
            Expr::Var(i) => {
                assert!(*i < self.n_inputs, "input {i} of an expression with {} inputs", self.n_inputs);
                Operand::Input(*i as u32)
            }
            Expr::Neg(a) => match self.add(a) {
                Operand::Num(bits) => Operand::num(-f64::from_bits(bits)),
                a => match self.op(a) {
                    Some(Op::Neg(inner)) => inner,
                    _ => self.push(Op::Neg(a)),
                },
            },
            Expr::Not(a) => match self.add(a) {
                Operand::Num(bits) => Operand::num(if f64::from_bits(bits) == 0.0 { 1.0 } else { 0.0 }),
                a => {
                    let a = self.truth(a);
                    self.push(Op::Not(a))
                }
            },
            Expr::Bin(op, a, b) => {
                let (mut a, mut b) = (self.add(a), self.add(b));
                if matches!(op, BinOp::And | BinOp::Or) {
                    (a, b) = (self.truth(a), self.truth(b));
                }
                self.bin(*op, a, b)
            }
            Expr::If(c, a, b) => {
                let c = self.add(c);
                if let Some(c) = c.as_num() {
                    return self.add(if c != 0.0 { a } else { b });
                }
                let c = self.truth(c);
                let (a, b) = (self.add(a), self.add(b));
                if a == b {
                    a
                } else {
                    self.push(Op::If(c, a, b))
                }
            }
            Expr::Call(f, args) => {
                assert_eq!(args.len(), f.arity(), "arguments of {f:?}");
                match f {
                    Func::Limit => {
                        let (x, lo, hi) = (self.add(&args[0]), self.add(&args[1]), self.add(&args[2]));
                        let above = self.binary(Func::Max, x, lo);
                        self.binary(Func::Min, above, hi)
                    }
                    _ if f.arity() == 2 => {
                        let (a, b) = (self.add(&args[0]), self.add(&args[1]));
                        self.binary(*f, a, b)
                    }
                    _ => {
                        let a = self.add(&args[0]);
                        match a.as_num() {
                            Some(x) if unary_fault(*f, x).is_none() => Operand::num(unary(*f, x)),
                            _ => self.push(Op::Unary(*f, a)),
                        }
                    }
                }
            }
            Expr::Table(x, points) => {
                assert!(!points.is_empty(), "a table needs at least one point");
                let table = Table { points: points.clone() };
                let a = self.add(x);
                if let Some(x) = a.as_num() {
                    return Operand::num(finite(value_at(&table.points, x)));
                }
                let t = self.tables.iter().position(|t| *t == table).unwrap_or_else(|| {
                    self.tables.push(table);
                    self.tables.len() - 1
                });
                self.push(Op::Table(t as u32, a))
            }
        }
    }

    /// A condition may be any number, and is true if that is not 0. Saying so leaves
    /// all jumps to the comparisons.
    fn truth(&mut self, a: Operand) -> Operand {
        let logical = |op: BinOp| !matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem | BinOp::Pow);
        match (a, self.op(a)) {
            (Operand::Num(_), _) | (_, Some(Op::Not(_) | Op::Unary(Func::Step, _))) => a,
            (_, Some(Op::Bin(op, ..))) if logical(op) => a,
            _ => self.bin(BinOp::Ne, a, Operand::num(0.0)),
        }
    }

    fn op(&self, a: Operand) -> Option<Op<Operand>> {
        match a {
            Operand::Op(k) => Some(self.ops[k as usize]),
            _ => None,
        }
    }

    fn bin(&mut self, op: BinOp, a: Operand, b: Operand) -> Operand {
        let (x, y) = (a.as_num(), b.as_num());
        if let (Some(x), Some(y)) = (x, y) {
            // What is wrong, like 1/0, stays visible for `exact`.
            return op.exact(x, y).map_or_else(|_| self.push(Op::Bin(op, a, b)), Operand::num);
        }
        // Identities that hold exactly for every finite value.
        match (op, x, y) {
            (BinOp::Add, Some(0.0), _) => return b,
            (BinOp::Add | BinOp::Sub, _, Some(0.0)) => return a,
            (BinOp::Mul, Some(0.0), _) | (BinOp::Mul, _, Some(0.0)) | (BinOp::Div, Some(0.0), _) => {
                return Operand::num(0.0)
            }
            (BinOp::Mul, Some(1.0), _) => return b,
            (BinOp::Mul | BinOp::Div | BinOp::Pow, _, Some(1.0)) => return a,
            (BinOp::Pow, _, Some(2.0)) => return self.push(Op::Square(a)),
            _ => {}
        }
        if op == BinOp::Mul && a == b {
            return self.push(Op::Square(a));
        }
        let (a, b) = match op {
            BinOp::Add | BinOp::Mul | BinOp::Eq | BinOp::Ne => in_order(a, b),
            _ => (a, b),
        };
        self.push(Op::Bin(op, a, b))
    }

    fn binary(&mut self, f: Func, a: Operand, b: Operand) -> Operand {
        if let (Some(x), Some(y)) = (a.as_num(), b.as_num()) {
            return f.exact(&[x, y]).map_or_else(|_| self.push(Op::Binary(f, a, b)), Operand::num);
        }
        let (a, b) = match f {
            Func::Min | Func::Max if a == b => return a,
            Func::Min | Func::Max => in_order(a, b),
            _ => (a, b),
        };
        self.push(Op::Binary(f, a, b))
    }
}

/// A fixed order for operands that may be exchanged, so that `a*b` and `b*a`
/// are recognised as the same.
fn in_order(a: Operand, b: Operand) -> (Operand, Operand) {
    let rank = |o: Operand| match o {
        Operand::Input(i) => (0, i as u64),
        Operand::Op(k) => (1, k as u64),
        Operand::Num(bits) => (2, bits),
    };
    if rank(a) <= rank(b) {
        (a, b)
    } else {
        (b, a)
    }
}
