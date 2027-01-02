/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What names mean, and what they are worth.
//!
//! As in ngspice, an expression inside a subcircuit sees the parameters of that
//! subcircuit, then those of its caller, the caller's caller and so on, up to
//! the top level. Subcircuits, models and functions are looked up where they are
//! written instead: in the subcircuit itself, then in the one whose definition
//! surrounds it, then at the top level.
//!
//! So a name means the same for all instances that are reached through the same
//! chain of definitions. Such a chain is a [`Context`]. Names are looked up once
//! for each, and an instance (a [`Frame`]) only has to evaluate.
//!
//! Everything here is lazy. A parameter is read and evaluated when something
//! needs it, so mistakes in the parts of a kit that are not used do no harm.

use crate::alter::Changes;
use crate::deck::{Block, Function, Index, Param, Subckt};
use crate::expr::{self, brief, fault, Atom, Fault, Parsed, Res};
use crate::functions::{built_in, Meaning, FUNCTIONS};
use crate::number::{self, Place};
use crate::random::{self, Law};
use crate::suggest::did_you_mean;
use crate::warnings::Warnings;
use sumac_circuit::{constants, NodeId};
use sumac_expr::{BinOp, Expr, Func};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// A subcircuit as reached through one chain of callers.
pub(crate) struct Context<'d> {
    /// Number of callers, which is also where its frame is while it is expanded.
    pub level: usize,
    pub caller: Option<Rc<Context<'d>>>,
    /// The definition this one is written in. `None` for the top level.
    pub outer: Option<Rc<Context<'d>>>,
    /// `None` for the top level.
    pub subckt: Option<&'d Subckt>,
    /// The body, then the branches of `.if` that apply.
    pub blocks: Vec<&'d Block>,
    /// Those of the blocks that define models, subcircuits or functions. A name
    /// is looked for once per element, so blocks without any are left out: there
    /// can be one for each `.if`.
    defining: Vec<&'d Block>,
    /// Number of parameters before those of each block.
    offsets: Vec<u32>,
    formulas: Vec<OnceCell<Rc<Formula<'d>>>>,
}

impl<'d> Context<'d> {
    pub fn new(caller: Option<Rc<Context<'d>>>, subckt: Option<&'d Subckt>, blocks: Vec<&'d Block>, index: &'d Index) -> Self {
        let outer = subckt.and_then(|s| {
            // Only code inside the surrounding definition can get here, so that
            // definition is among the callers.
            let wanted = s.parent.map(|p| &index.subckts[p as usize]);
            let mut c = caller.clone();
            while let Some(x) = &c {
                if x.subckt.map(std::ptr::from_ref) == wanted.map(std::ptr::from_ref) {
                    break;
                }
                c = x.caller.clone();
            }
            c
        });
        let mut total = 0;
        let mut offsets = Vec::with_capacity(blocks.len());
        for b in &blocks {
            offsets.push(total);
            total += b.params.len() as u32;
        }
        let defines = |b: &&&Block| !(b.models.is_empty() && b.subckts.is_empty() && b.functions.is_empty());
        let defining = blocks.iter().filter(defines).copied().collect();
        Context {
            defining,
            level: caller.as_ref().map_or(0, |c| c.level + 1),
            caller,
            outer,
            subckt,
            blocks,
            offsets,
            formulas: std::iter::repeat_with(OnceCell::new).take(total as usize).collect(),
        }
    }

    /// Where the parameter `name` of this subcircuit is kept.
    pub fn slot(&self, name: &str) -> Option<u32> {
        // A branch of `.if` may give a new value to a parameter from outside it.
        let blocks = self.blocks.iter().zip(&self.offsets).rev();
        blocks.into_iter().find_map(|(b, offset)| b.param_index.get(name).map(|k| offset + k))
    }
    /// The name of a parameter where it is defined.
    pub fn param_name(&self, name: &str, index: &'d Index) -> Option<&'d str> {
        self.slot(name).map(|slot| index.text(self.param(slot).name))
    }
    fn param(&self, slot: u32) -> &'d Param {
        let k = self.offsets.partition_point(|&o| o <= slot) - 1;
        // Blocks without parameters share their offset with the next one; the
        // last of them is the one that holds the slot.
        &self.blocks[k].params[(slot - self.offsets[k]) as usize]
    }
    /// Whether an expression in this subcircuit may name this parameter.
    pub fn knows(&self, name: &str) -> bool {
        self.find_param(name, None).is_some()
    }
    /// The parameter an expression in this subcircuit means by `name`.
    fn find_param(&self, name: &str, skip: Option<u32>) -> Option<(usize, u32)> {
        if let Some(slot) = self.slot(name).filter(|s| skip != Some(*s)) {
            return Some((self.level, slot));
        }
        let mut next = self.caller.as_deref();
        while let Some(c) = next {
            if let Some(slot) = c.slot(name) {
                return Some((c.level, slot));
            }
            next = c.caller.as_deref();
        }
        None
    }
    /// The blocks in which subcircuits, models and functions are looked for,
    /// nearest first, with the context each belongs to.
    pub fn visible(&self) -> impl Iterator<Item = (&Context<'d>, &'d Block)> {
        let contexts = std::iter::successors(Some(self), |c| c.outer.as_deref());
        contexts.flat_map(|c| c.defining.iter().rev().map(move |b| (c, *b)))
    }
    pub fn find_subckt(&self, name: &str) -> Option<u32> {
        self.visible().find_map(|(_, b)| b.subckts.get(name).copied())
    }
    pub fn find_function(&self, name: &str) -> Option<&'d Function> {
        self.visible().find_map(|(_, b)| b.functions.get(name))
    }
    /// All parameter names an expression here may use.
    fn param_names(&self) -> impl Iterator<Item = &'d str> + '_ {
        let contexts = std::iter::successors(Some(self), |c| c.caller.as_deref());
        contexts.flat_map(|c| c.blocks.iter().flat_map(|b| b.param_index.keys().map(|k| &**k)))
    }
}

/// One instance of a subcircuit while it is being expanded.
pub(crate) struct Frame<'d> {
    pub ctx: Rc<Context<'d>>,
    /// What the caller gives for each parameter, instead of its default. Empty
    /// if nothing is given.
    pub given: Rc<[Option<Rc<Formula<'d>>>]>,
    values: Vec<Cell<Value>>,
    /// What all names inside start with: nothing, or for example `x1.x2.`
    pub path: String,
    /// Identifies the instance in random functions.
    pub key: u64,
    /// Number of copies in parallel, all levels taken together.
    pub m: f64,
    /// The nodes that the names in this subcircuit stand for.
    pub nodes: Vec<NodeId>,
    pub called_with: Option<PlainSize>,
    /// The line that calls the subcircuit, empty for the top level.
    pub line: &'d str,
}

/// `l`, `w` and `nf` on the line that calls a subcircuit, if they are written as
/// plain numbers there. In that case ngspice has another rule for choosing a
/// transistor's model card, in single precision.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PlainSize {
    pub l: f32,
    pub w: f32,
    pub nf: f32,
}

impl<'d> Frame<'d> {
    pub fn new(ctx: Rc<Context<'d>>, path: String, key: u64) -> Self {
        let values = vec![Cell::new(Value::Unknown); ctx.formulas.len()];
        Frame { ctx, given: Rc::new([]), values, path, key, m: 1.0, nodes: Vec::new(), called_with: None, line: "" }
    }
}

impl Frame<'_> {
    /// Whether nothing has asked for the value of the parameter in `slot`.
    pub fn unused(&self, slot: u32) -> bool {
        matches!(self.values[slot as usize].get(), Value::Unknown)
    }
}

#[derive(Clone, Copy)]
enum Value {
    Unknown,
    /// Being computed. Whoever needs it now asks in a circle.
    Busy,
    Known(f64),
    /// Cannot be computed, for the reason at this place in [`Scope::failures`].
    Failed(usize),
}

/// What an expression can depend on.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Var<'d> {
    /// A parameter of the frame at `level`.
    Param { level: usize, slot: u32 },
    /// `site` tells apart all random functions in one subcircuit.
    Random { law: Law, args: Vec<Expr<Var<'d>>>, level: usize, site: u64 },
    /// `pow(x, y)`, which treats negative and zero bases differently from `^`.
    Pow(Box<[Expr<Var<'d>>; 2]>),
    /// From here on only known while the circuit is being solved.
    Voltage(&'d str),
    Current(&'d str),
    Time,
    Temperature,
    /// The points are given one coordinate after another.
    Table { x: Box<Expr<Var<'d>>>, points: Vec<Expr<Var<'d>>>, extend: bool },
    Derivative(Box<Expr<Var<'d>>>),
    /// The integral over time of `of`, which begins at `start` or, if none is given, at 0.
    Integral { of: Box<Expr<Var<'d>>>, start: Option<Box<Expr<Var<'d>>>> },
    /// The variable of a transfer function.
    S,
}

/// An expression with all names looked up.
#[derive(Debug)]
pub(crate) struct Formula<'d> {
    pub text: &'d str,
    pub expr: Expr<Var<'d>>,
    /// Depends on voltages, currents or time.
    pub live: bool,
    pub depth: u32,
}

impl<'d> Formula<'d> {
    pub fn number(text: &'d str, value: f64) -> Rc<Self> {
        Rc::new(Formula { text, expr: Expr::Num(value), live: false, depth: 1 })
    }
    /// The value, if it is the same for all instances.
    pub fn constant(&self) -> Option<f64> {
        match self.expr {
            Expr::Num(v) => Some(v),
            _ => None,
        }
    }
}

/// Whether an expression as it is written is true or false, and no other number.
fn is_condition<V>(e: &Expr<V>) -> bool {
    use BinOp::*;
    matches!(e, Expr::Not(_) | Expr::Bin(Lt | Le | Gt | Ge | Eq | Ne | And | Or, ..))
}

/// Whether `test` holds for a variable anywhere in the expression.
pub(crate) fn any(e: &Expr<Var<'_>>, test: &impl Fn(&Var<'_>) -> bool) -> bool {
    match e {
        Expr::Num(_) => false,
        Expr::Var(v) => {
            test(v)
                || match v {
                    Var::Pow(args) => args.iter().any(|a| any(a, test)),
                    Var::Random { args, .. } => args.iter().any(|a| any(a, test)),
                    Var::Table { x, points, .. } => any(x, test) || points.iter().any(|a| any(a, test)),
                    Var::Derivative(a) => any(a, test),
                    Var::Integral { of, start } => any(of, test) || start.as_ref().is_some_and(|s| any(s, test)),
                    _ => false,
                }
        }
        Expr::Neg(a) | Expr::Not(a) | Expr::Table(a, _) => any(a, test),
        Expr::Bin(_, a, b) => any(a, test) || any(b, test),
        Expr::If(c, a, b) => any(c, test) || any(a, test) || any(b, test),
        Expr::Call(_, args) => args.iter().any(|a| any(a, test)),
    }
}

/// Whether the value depends on voltages, currents or time.
fn moves(e: &Expr<Var<'_>>) -> bool {
    any(e, &|v| {
        matches!(v, Var::Voltage(_) | Var::Current(_) | Var::Time | Var::Derivative(_) | Var::Integral { .. })
    })
}

/// Where an expression stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// It must give a number before the simulation starts.
    Number,
    /// It may depend on the solution.
    Live,
    /// It is a function of `s`, and of nothing else that is no number.
    Transfer,
}

/// Limits for expressions after functions have been replaced by their bodies.
/// The first protects the stack, the second the memory.
const MAX_DEPTH: u32 = 1000;
const MAX_SIZE: u32 = 1_000_000;
const MAX_CALLS: u32 = 1_000_000;
/// How much stack may be in use before a chain of parameters is worked off in
/// portions. Each parameter counts as one, and so do 16 levels of an expression.
const MAX_LOAD: u32 = 150;

/// An expression under construction.
#[derive(Clone)]
struct Part<'d> {
    expr: Expr<Var<'d>>,
    depth: u32,
    size: u32,
    /// Something in it is wrong for all instances, such as `1/0`.
    mistake: bool,
}

impl<'d> Part<'d> {
    fn number(v: f64) -> Self {
        Part { expr: Expr::Num(v), depth: 1, size: 1, mistake: false }
    }
    fn var(v: Var<'d>) -> Self {
        Part { expr: Expr::Var(v), depth: 1, size: 1, mistake: false }
    }
    fn wrong(self) -> Self {
        Part { mistake: true, ..self }
    }
    fn constant(&self) -> Option<f64> {
        match self.expr {
            Expr::Num(v) => Some(v),
            _ => None,
        }
    }
}

/// Why a value could not be computed.
enum Stop<'d> {
    /// A mathematical mistake in the current expression.
    Math(&'static str),
    /// A mistake elsewhere.
    Fault(Box<Fault<'d>>),
}
impl From<&'static str> for Stop<'_> {
    fn from(message: &'static str) -> Self {
        Stop::Math(message)
    }
}
impl<'d> From<Box<Fault<'d>>> for Stop<'d> {
    fn from(f: Box<Fault<'d>>) -> Self {
        Stop::Fault(f)
    }
}

/// Everything needed to evaluate expressions.
pub(crate) struct Scope<'d> {
    pub index: &'d Index,
    /// Values that take the place of those in the deck.
    pub changes: Changes<'d>,
    /// The chain of instances being expanded, starting at the top level.
    pub frames: Vec<Frame<'d>>,
    /// Circuit temperature, Celsius.
    pub temp: f64,
    pub seed: u64,
    /// The option of that name.
    pub gmin: f64,
    pub warnings: RefCell<Warnings>,
    failures: RefCell<Vec<(&'d str, String)>>,
    /// Stack in use, in the units of `MAX_LOAD`.
    load: Cell<u32>,
    /// Whether some parameter is being computed.
    working: Cell<bool>,
    /// A parameter that was not computed because too many others wait for it.
    postponed: Cell<Option<(usize, u32)>>,
    bodies: RefCell<HashMap<*const Function, Rc<Parsed<'d>>>>,
}

impl<'d> Scope<'d> {
    pub fn new(index: &'d Index, changes: Changes<'d>) -> Self {
        Scope {
            index,
            changes,
            frames: Vec::new(),
            temp: 27.0,
            seed: 1,
            gmin: sumac_circuit::Options::default().gmin,
            warnings: RefCell::default(),
            failures: RefCell::new(Vec::new()),
            load: Cell::new(0),
            working: Cell::new(false),
            postponed: Cell::new(None),
            bodies: RefCell::new(HashMap::new()),
        }
    }
    pub fn top(&self) -> &Frame<'d> {
        &self.frames[0]
    }
    /// The instance being expanded.
    pub fn frame(&self) -> &Frame<'d> {
        &self.frames[self.frames.len() - 1]
    }
    pub fn warn(&self, at: &str, message: impl Into<String>) {
        self.warnings.borrow_mut().add(at.as_ptr(), message.into(), || {
            let mut place = self.index.place(at);
            if let Some(path) = self.frames.last().and_then(|f| f.path.strip_suffix('.')) {
                place += &format!(" ({})", self.index.instance(path, at, self.frames.iter().rev().map(|f| f.line)));
            }
            place
        });
    }

    // ---- From text to formulas

    /// An expression whose value is known before the simulation starts. `key`
    /// identifies it in random functions.
    pub fn formula(&self, ctx: &Context<'d>, text: &'d str, key: u64) -> Res<'d, Rc<Formula<'d>>> {
        self.read(ctx, text, key, Mode::Number, None)
    }

    /// The expression of a behavioural source, which may also depend on
    /// voltages, currents and time.
    pub fn behavior(&self, ctx: &Context<'d>, text: &'d str, key: u64) -> Res<'d, Rc<Formula<'d>>> {
        self.read(ctx, text, key, Mode::Live, None)
    }

    /// A transfer function: an expression of numbers and of `s`.
    pub fn transfer(&self, ctx: &Context<'d>, text: &'d str, key: u64) -> Res<'d, Rc<Formula<'d>>> {
        self.read(ctx, text, key, Mode::Transfer, None)
    }

    /// The value of an element, which makes it a behavioural source if it
    /// depends on voltages, currents or time.
    pub fn number_or_behavior(&self, ctx: &Context<'d>, text: &'d str, key: u64) -> Res<'d, Rc<Formula<'d>>> {
        let f = self.behavior(ctx, text, key)?;
        // Some functions mean something else in behavioural expressions.
        if f.live {
            Ok(f)
        } else {
            self.formula(ctx, text, key)
        }
    }

    /// The value for the parameter in `slot` of a subcircuit, given on the line
    /// that calls it. It sees the parameters of the subcircuit itself, except
    /// the one that it defines, so `w=w` passes on the caller's `w`.
    pub fn argument(&self, ctx: &Context<'d>, slot: Option<u32>, name: &str, text: &'d str) -> Res<'d, Rc<Formula<'d>>> {
        self.read(ctx, text, random::key(PARAMETER, name), Mode::Number, slot)
    }

    fn read(&self, ctx: &Context<'d>, text: &'d str, key: u64, mode: Mode, skip: Option<u32>) -> Res<'d, Rc<Formula<'d>>> {
        if let Some(v) = number::signed(text, Place::Value) {
            return Ok(Formula::number(text, v));
        }
        let parsed = match mode {
            Mode::Number | Mode::Transfer => expr::parse(text)?,
            Mode::Live => expr::parse_behavior(text)?,
        };
        let t = Translator { scope: self, ctx, skip, mode, key, draws: Cell::new(0), calls: Cell::new(0), live: Cell::new(false), text };
        let part = t.translate(&parsed, None, 1)?;
        Ok(Rc::new(Formula { text, expr: part.expr, live: t.live.get(), depth: part.depth }))
    }

    fn body(&self, f: &'d Function) -> Res<'d, Rc<Parsed<'d>>> {
        if let Some(b) = self.bodies.borrow().get(&std::ptr::from_ref(f)) {
            return Ok(b.clone());
        }
        let b = Rc::new(expr::parse(self.index.text(f.body))?);
        self.bodies.borrow_mut().insert(f, b.clone());
        Ok(b)
    }

    fn default_of(&self, ctx: &Context<'d>, slot: u32) -> Res<'d, Rc<Formula<'d>>> {
        let cell = &ctx.formulas[slot as usize];
        if let Some(f) = cell.get() {
            return Ok(f.clone());
        }
        let p = ctx.param(slot);
        let f = self.formula(ctx, self.index.text(p.value), random::key(PARAMETER, self.index.text(p.name)))?;
        Ok(cell.get_or_init(|| f).clone())
    }

    // ---- From formulas to numbers

    /// The value of a formula in the instances being expanded.
    pub fn eval(&self, f: &Formula<'d>) -> Res<'d, f64> {
        self.eval_expr(&f.expr, f.text)
    }

    pub fn eval_expr(&self, e: &Expr<Var<'d>>, text: &'d str) -> Res<'d, f64> {
        self.value(e).map_err(|stop| match stop {
            Stop::Fault(f) => f,
            Stop::Math(message) => {
                Fault::new(text, format!("{message} in '{}'", brief(text)))
            }
        })
    }

    fn value(&self, e: &Expr<Var<'d>>) -> Result<f64, Stop<'d>> {
        Ok(match e {
            Expr::Num(v) => *v,
            Expr::Var(v) => return self.variable(v),
            Expr::Neg(a) => -self.value(a)?,
            Expr::Not(a) => (self.value(a)? == 0.0) as u8 as f64,
            Expr::Bin(op, a, b) => match (op, self.value(a)?) {
                (BinOp::And, 0.0) => 0.0,
                (BinOp::Or, a) if a != 0.0 => 1.0,
                (_, a) => op.exact(a, self.value(b)?)?,
            },
            Expr::If(c, a, b) => self.value(if self.value(c)? != 0.0 { a } else { b })?,
            Expr::Call(f, args) => {
                let mut values = [0.0; 3];
                for (v, a) in values.iter_mut().zip(args) {
                    *v = self.value(a)?;
                }
                f.exact(&values[..args.len()])?
            }
            Expr::Table(..) => return Err("a table is used".into()),
        })
    }

    fn variable(&self, v: &Var<'d>) -> Result<f64, Stop<'d>> {
        match v {
            Var::Param { level, slot } => Ok(self.param(*level, *slot)?),
            Var::Random { law, args, level, site } => {
                let nominal = self.value(&args[0])?;
                // Without a spread or a number of deviations there is nothing to draw, and then
                // ngspice does not look at the other of the two. It may have no value: a kit
                // writes `agauss(0, s/sqrt(m*l*w), 0)` also for a device that `m=0` switches off.
                let count = args.get(2).map_or(Ok(1.0), |a| self.value(a));
                let spread = if matches!(count, Ok(n) if n <= 0.0) { 0.0 } else { self.value(&args[1])? };
                let count = if spread <= 0.0 { 1.0 } else { count? };
                let values = [nominal, spread, count];
                let key = random::number_key(random::number_key(self.seed, self.frames[*level].key), *site);
                let drawn = law.draw(&values[..args.len()], key);
                if drawn.is_finite() { Ok(drawn) } else { Err("result is too large".into()) }
            }
            Var::Pow(args) => Ok(c_pow(self.value(&args[0])?, self.value(&args[1])?)?),
            Var::Voltage(_) | Var::Current(_) | Var::Time | Var::Temperature | Var::Table { .. } | Var::Derivative(_) | Var::Integral { .. } | Var::S => {
                Err("a quantity that is only known during the simulation is used".into())
            }
        }
    }

    /// The value of a parameter of one of the instances being expanded.
    pub fn param(&self, level: usize, slot: u32) -> Res<'d, f64> {
        if let Value::Known(v) = self.frames[level].values[slot as usize].get() {
            return Ok(v);
        }
        if self.working.get() {
            return self.compute(level, slot);
        }
        // `.param t1=... t2='t1+1n' t3='t2+1n' ...` can go on for thousands of
        // steps. To save the stack, `compute` gives up after some and names a
        // parameter that has to be computed first.
        let mut waiting = vec![(level, slot)];
        loop {
            let (l, s) = waiting[waiting.len() - 1];
            self.working.set(true);
            let result = self.compute(l, s);
            self.working.set(false);
            match self.postponed.take() {
                Some(first) if result.is_err() => {
                    if waiting.contains(&first) {
                        return self.circular(first.0, first.1);
                    }
                    waiting.push(first);
                }
                // If it failed, those that need it will find out.
                _ => {
                    waiting.pop();
                    if waiting.is_empty() {
                        return result;
                    }
                }
            }
        }
    }

    fn compute(&self, level: usize, slot: u32) -> Res<'d, f64> {
        let frame = &self.frames[level];
        let cell = &frame.values[slot as usize];
        match cell.get() {
            Value::Known(v) => return Ok(v),
            Value::Busy => return self.circular(level, slot),
            Value::Failed(k) => {
                let (at, message) = &self.failures.borrow()[k];
                return fault(at, message.clone());
            }
            Value::Unknown => {}
        }
        if self.postponed.get().is_some() || self.load.get() >= MAX_LOAD {
            self.postponed.set(self.postponed.get().or(Some((level, slot))));
            return fault("", "too many parameters depend on one another");
        }
        cell.set(Value::Busy);
        let result = self.loaded(1, || {
            let formula = match frame.given.get(slot as usize) {
                Some(Some(given)) => given.clone(),
                _ => self.default_of(&frame.ctx, slot)?,
            };
            self.loaded(formula.depth / 16, || self.eval(&formula))
        });
        cell.set(match &result {
            Ok(v) => Value::Known(*v),
            Err(_) if self.postponed.get().is_some() => Value::Unknown,
            // Remember the reason, instead of finding it again and again.
            Err(f) => {
                let mut failures = self.failures.borrow_mut();
                failures.push((f.at, f.message.clone()));
                Value::Failed(failures.len() - 1)
            }
        });
        result
    }

    /// Runs `f` with `more` units of stack marked as used.
    fn loaded<T>(&self, more: u32, f: impl FnOnce() -> T) -> T {
        let before = self.load.get();
        self.load.set(before + more);
        let result = f();
        self.load.set(before);
        result
    }

    fn circular(&self, level: usize, slot: u32) -> Res<'d, f64> {
        let frame = &self.frames[level];
        let name = self.index.text(frame.ctx.param(slot).name);
        match frame.given.get(slot as usize).and_then(Option::as_ref) {
            // A likely reason is an exchange such as `w=l l=w`.
            Some(f) => fault(
                f.text,
                format!("parameter '{name}' depends on itself: a value on this line sees the subcircuit's own parameters first"),
            ),
            None => fault(name, format!("parameter '{name}' depends on itself")),
        }
    }
}

/// First part of the key of random functions in parameters. Elements and models
/// have their own, so that equal names do not give equal numbers.
const PARAMETER: u64 = 1;
pub(crate) const ELEMENT: u64 = 2;
pub(crate) const MODEL: u64 = 3;

/// `pow` of the C library, with the impossible cases as errors.
fn c_pow(x: f64, y: f64) -> Result<f64, &'static str> {
    if x == 0.0 && y == 0.0 {
        Ok(1.0)
    } else if x < 0.0 && y.fract() != 0.0 {
        Err("a negative number is raised to a fractional power")
    } else {
        BinOp::Pow.exact(x, y)
    }
}

/// Looks up the names of one expression.
struct Translator<'s, 'd> {
    scope: &'s Scope<'d>,
    ctx: &'s Context<'d>,
    /// A parameter of `ctx` that this expression must not see.
    skip: Option<u32>,
    mode: Mode,
    key: u64,
    /// Number of random functions so far.
    draws: Cell<u64>,
    /// Number of calls of users' functions so far.
    calls: Cell<u32>,
    live: Cell<bool>,
    text: &'d str,
}

/// A user's function that is being replaced by its body.
struct Call<'c, 'd> {
    function: &'d Function,
    args: Vec<Part<'d>>,
    from: Option<&'c Call<'c, 'd>>,
}

impl<'d> Translator<'_, 'd> {
    /// Puts parts together, unless that gets out of hand.
    fn join(&self, parts: Vec<Part<'d>>, build: impl FnOnce(Vec<Expr<Var<'d>>>) -> Expr<Var<'d>>) -> Res<'d, Part<'d>> {
        let depth = 1 + parts.iter().map(|p| p.depth).max().unwrap_or(0);
        let size = parts.iter().fold(1u32, |s, p| s.saturating_add(p.size));
        if depth > MAX_DEPTH || size > MAX_SIZE {
            return self.too_large();
        }
        let mistake = parts.iter().any(|p| p.mistake);
        Ok(Part { expr: build(parts.into_iter().map(|p| p.expr).collect()), depth, size, mistake })
    }

    fn too_large<T>(&self) -> Res<'d, T> {
        fault(self.text, format!("'{}' is too large once its functions are expanded", brief(self.text)))
    }

    /// `depth` counts the levels from the outermost expression.
    fn translate(&self, e: &Parsed<'d>, call: Option<&Call<'_, 'd>>, depth: u32) -> Res<'d, Part<'d>> {
        if depth > MAX_DEPTH {
            return self.too_large();
        }
        let part = |e: &Parsed<'d>| self.translate(e, call, depth + 1);
        match e {
            Expr::Num(v) => Ok(Part::number(*v)),
            Expr::Var(atom) => self.atom(atom, call, depth),
            Expr::Neg(a) => {
                let a = part(a)?;
                match a.constant() {
                    Some(v) => Ok(Part::number(-v)),
                    None => self.join(vec![a], |mut p| Expr::Neg(Box::new(p.remove(0)))),
                }
            }
            Expr::Not(a) => {
                let a = part(a)?;
                match a.constant() {
                    Some(v) => Ok(Part::number((v == 0.0) as u8 as f64)),
                    None => self.join(vec![a], |mut p| Expr::Not(Box::new(p.remove(0)))),
                }
            }
            Expr::Bin(op, a, b) => {
                if *op == BinOp::Pow && is_condition(a) && is_condition(b) {
                    let message = "'^' is the power here, as in ngspice, and no exclusive or as in PSpice: between two conditions write '!='";
                    self.scope.warn(self.text, message);
                }
                let (a, b) = (part(a)?, part(b)?);
                self.binary(*op, a, b)
            }
            Expr::If(c, a, b) => {
                let (c, a, b) = (part(c)?, part(a)?, part(b)?);
                self.choice(c, a, b)
            }
            // The parser makes neither of these.
            Expr::Call(..) | Expr::Table(..) => fault(self.text, "unexpected expression"),
        }
    }

    /// Computes what can be computed now. A mistake such as a division by zero
    /// is left in place: it only counts if the value is ever needed.
    fn binary(&self, op: BinOp, a: Part<'d>, b: Part<'d>) -> Res<'d, Part<'d>> {
        let mut mistake = a.mistake || b.mistake;
        match (op, a.constant(), b.constant()) {
            (_, Some(x), Some(y)) => match op.exact(x, y) {
                Ok(v) => return Ok(Part::number(v)),
                Err(_) => mistake = true,
            },
            // This is what makes nominal model cards constant: kits multiply
            // each mismatch term by a switch that is 0.
            (BinOp::Mul | BinOp::And, Some(0.0), _) | (BinOp::Mul | BinOp::And, _, Some(0.0)) if !mistake => {
                return Ok(Part::number(0.0));
            }
            (BinOp::Add, Some(0.0), _) => return Ok(b),
            (BinOp::Add | BinOp::Sub, _, Some(0.0)) => return Ok(a),
            _ => {}
        }
        let whole = self.join(vec![a, b], |mut p| {
            let b = p.pop().expect("two parts");
            Expr::bin(op, p.pop().expect("two parts"), b)
        })?;
        Ok(Part { mistake, ..whole })
    }

    fn choice(&self, c: Part<'d>, a: Part<'d>, b: Part<'d>) -> Res<'d, Part<'d>> {
        match c.constant() {
            Some(0.0) => Ok(b),
            Some(_) => Ok(a),
            None => self.join(vec![c, a, b], |p| {
                let [c, a, b] = <[_; 3]>::try_from(p).expect("three parts").map(Box::new);
                Expr::If(c, a, b)
            }),
        }
    }

    fn plain(&self, f: Func, args: Vec<Part<'d>>) -> Res<'d, Part<'d>> {
        let values = args.iter().map(Part::constant).collect::<Option<Vec<f64>>>();
        if let Some(Ok(v)) = values.as_ref().map(|v| f.exact(v)) {
            return Ok(Part::number(v));
        }
        let whole = self.join(args, |args| Expr::Call(f, args))?;
        Ok(if values.is_some() { whole.wrong() } else { whole })
    }

    fn atom(&self, atom: &Atom<'d>, call: Option<&Call<'_, 'd>>, depth: u32) -> Res<'d, Part<'d>> {
        match atom {
            Atom::Name(name) => self.name(name, call, depth),
            Atom::Call(name, args) => self.call(name, args, call, depth),
            Atom::Voltage(a, b) => {
                self.only_live(a, "node voltages")?;
                for name in std::iter::once(a).chain(b) {
                    if call.is_some_and(|c| c.argument(self.scope, name).is_some()) {
                        return fault(
                            name,
                            format!("v({name}) means the node '{name}', not the function's argument: rename the argument"),
                        );
                    }
                }
                let a = Part::var(Var::Voltage(a));
                match b {
                    Some(b) => self.binary(BinOp::Sub, a, Part::var(Var::Voltage(b))),
                    None => Ok(a),
                }
            }
            Atom::Current(device) => {
                self.only_live(device, "currents")?;
                Ok(Part::var(Var::Current(device)))
            }
        }
    }

    fn only_live(&self, at: &'d str, what: &str) -> Res<'d, ()> {
        self.live.set(true);
        match self.mode {
            Mode::Live => Ok(()),
            Mode::Number | Mode::Transfer => {
                fault(at, format!("{what} change during the simulation and cannot be used in '{}'", brief(self.text)))
            }
        }
    }

    fn name(&self, name: &'d str, call: Option<&Call<'_, 'd>>, depth: u32) -> Res<'d, Part<'d>> {
        if let Some(arg) = call.and_then(|c| c.argument(self.scope, name)) {
            return Ok(arg.clone());
        }
        // Also where a parameter has this name.
        if name == "s" && self.mode == Mode::Transfer {
            return Ok(Part::var(Var::S));
        }
        if let Some((level, slot)) = self.ctx.find_param(name, self.skip) {
            if level == 0 {
                // Global parameters have one value for the whole run. If this one
                // cannot be computed, whoever needs the result will hear of it.
                let part = Part::var(Var::Param { level, slot });
                let value = self.scope.loaded(depth / 16, || self.scope.param(0, slot));
                return Ok(value.map_or_else(|_| part.wrong(), Part::number));
            }
            return Ok(Part::var(Var::Param { level, slot }));
        }
        match name {
            // `temp`, `vt` and `gmin` are PSpice's.
            "temper" | "temp" => Ok(match self.mode {
                Mode::Live => Part::var(Var::Temperature),
                Mode::Number | Mode::Transfer => Part::number(self.scope.temp),
            }),
            "vt" => {
                let temperature = match self.mode {
                    Mode::Live => Part::var(Var::Temperature),
                    Mode::Number | Mode::Transfer => Part::number(self.scope.temp),
                };
                let kelvin = self.binary(BinOp::Add, temperature, Part::number(constants::CELSIUS))?;
                self.binary(BinOp::Mul, Part::number(constants::K / constants::Q), kelvin)
            }
            "gmin" => Ok(Part::number(self.scope.gmin)),
            "time" => {
                self.only_live(name, "time")?;
                Ok(Part::var(Var::Time))
            }
            "pi" => Ok(Part::number(std::f64::consts::PI)),
            "e" if self.mode == Mode::Live => Ok(Part::number(std::f64::consts::E)),
            "hertz" => fault(name, "expressions that depend on frequency ('hertz') are not supported"),
            _ => {
                let hint = if FUNCTIONS.iter().any(|f| f.0 == name) || self.ctx.find_function(name).is_some() {
                    format!(" ('{name}' is a function and needs arguments)")
                } else if name == "m" && self.ctx.subckt.is_some() {
                    " (to use the multiplier in an expression, declare 'm=1' on the '.subckt' line)".to_string()
                } else {
                    let args = call.iter().flat_map(|c| &c.function.args).map(|a| self.scope.index.text(*a));
                    did_you_mean(name, self.ctx.param_names().chain(args))
                };
                fault(name, format!("unknown parameter '{name}'{hint}"))
            }
        }
    }

    fn call(&self, name: &'d str, args: &[Parsed<'d>], call: Option<&Call<'_, 'd>>, depth: u32) -> Res<'d, Part<'d>> {
        let n = args.len();
        let count = |least: usize, most: usize| -> Res<'d, ()> {
            if n >= least && n <= most {
                return Ok(());
            }
            let wanted = match (least, most) {
                (1, 1) => "one argument".to_string(),
                (_, usize::MAX) => format!("at least {least} arguments"),
                _ if least == most => format!("{least} arguments"),
                _ => format!("{least} to {most} arguments"),
            };
            fault(name, format!("function '{name}' takes {wanted}, not {n}"))
        };

        if let Some(function) = self.ctx.find_function(name) {
            count(function.args.len(), function.args.len())?;
            let mut outer = call;
            while let Some(c) = outer {
                if std::ptr::eq(c.function, function) {
                    return fault(name, format!("function '{name}' calls itself"));
                }
                outer = c.from;
            }
            // The result can be small even if the way there is long.
            self.calls.set(self.calls.get() + 1);
            if self.calls.get() > MAX_CALLS {
                return self.too_large();
            }
            let args = args.iter().map(|a| self.translate(a, call, depth + 1)).collect::<Res<'d, Vec<_>>>()?;
            let body = self.scope.body(function)?;
            return self.translate(&body, Some(&Call { function, args, from: call }), depth + 1);
        }

        let Some(meaning) = built_in(name) else {
            let users = self.ctx.visible().flat_map(|(_, b)| b.functions.keys().map(|k| &**k));
            return fault(name, format!("unknown function '{name}'{}", did_you_mean(name, FUNCTIONS.iter().map(|f| f.0).chain(users))));
        };
        match meaning {
            Meaning::Plain(f) => count(f.arity(), f.arity())?,
            Meaning::Many(_) => count(1, usize::MAX)?,
            Meaning::Square | Meaning::Step | Meaning::Ramp01 | Meaning::Compare(_) | Meaning::Ddt | Meaning::Sdt => count(1, 1)?,
            Meaning::Idt if n == 1 || n == 2 => {}
            Meaning::Idt => {
                return fault(name, "idt() takes what is integrated and, if wanted, the value at the start: idt(x) or idt(x, ic)");
            }
            Meaning::Pow | Meaning::Pwr => count(2, 2)?,
            Meaning::If => count(3, 3)?,
            Meaning::Limit => count(2, 3)?,
            Meaning::Random(law) => count(law.arity().0, law.arity().1)?,
            Meaning::Table { .. } => {
                count(3, usize::MAX)?;
                if n.is_multiple_of(2) {
                    return fault(name, format!("'{name}' needs pairs of numbers after its first argument"));
                }
            }
            Meaning::Unsupported => return fault(name, format!("function '{name}' is not supported")),
        }
        let mut args = args.iter().map(|a| self.translate(a, call, depth + 1)).collect::<Res<'d, Vec<_>>>()?;
        match meaning {
            Meaning::Plain(f) => self.plain(f, args),
            Meaning::Many(f) => {
                let mut all = args.into_iter();
                let first = all.next().expect("at least one argument");
                all.try_fold(first, |a, b| self.plain(f, vec![a, b]))
            }
            Meaning::Square => self.binary(BinOp::Mul, args[0].clone(), args.remove(0)),
            Meaning::Pow => {
                let mut mistake = args.iter().any(|a| a.mistake);
                if let (Some(x), Some(y)) = (args[0].constant(), args[1].constant()) {
                    // Behavioural sources give 0 where parameters give an error.
                    let v = match self.mode {
                        Mode::Number | Mode::Transfer => c_pow(x, y).ok(),
                        Mode::Live if x == 0.0 || x < 0.0 && y.fract() != 0.0 => Some(0.0),
                        Mode::Live => BinOp::Pow.exact(x, y).ok(),
                    };
                    if let Some(v) = v {
                        return Ok(Part::number(v));
                    }
                    mistake = true;
                }
                let whole = self.join(args, |p| Expr::Var(Var::Pow(Box::new(<[_; 2]>::try_from(p).expect("two arguments")))))?;
                Ok(Part { mistake, ..whole })
            }
            Meaning::Pwr => self.plain(if self.mode == Mode::Live { Func::Pwrs } else { Func::Pwr }, args),
            Meaning::If => {
                let [c, a, b] = <[_; 3]>::try_from(args).ok().expect("three arguments");
                self.choice(c, a, b)
            }
            Meaning::Limit if n == 3 => self.plain(Func::Limit, args),
            Meaning::Limit => self.random(Law::Limit, args),
            Meaning::Random(law) => self.random(law, args),
            Meaning::Step => {
                let sign = self.plain(Func::Sgn, args)?;
                let twice = self.binary(BinOp::Add, Part::number(1.0), sign)?;
                self.binary(BinOp::Mul, Part::number(0.5), twice)
            }
            Meaning::Ramp01 => {
                args.extend([Part::number(0.0), Part::number(1.0)]);
                self.plain(Func::Limit, args)
            }
            Meaning::Compare(op) => self.binary(op, args.remove(0), Part::number(0.0)),
            Meaning::Table { extend } => {
                if self.mode != Mode::Live {
                    return fault(name, format!("'{name}' can only be used in behavioral sources"));
                }
                self.join(args, |mut p| {
                    let x = Box::new(p.remove(0));
                    Expr::Var(Var::Table { x, points: p, extend })
                })
            }
            Meaning::Ddt => {
                self.only_live(name, "time derivatives")?;
                self.join(args, |mut p| Expr::Var(Var::Derivative(Box::new(p.remove(0)))))
            }
            Meaning::Idt | Meaning::Sdt => {
                self.only_live(name, "integrals over time")?;
                if args.get(1).is_some_and(|start| moves(&start.expr)) {
                    return fault(name, "the start value of idt() must not depend on voltages, currents or time");
                }
                // The integral of PSpice and Xyce is 0 at every operating point, also in a loop.
                let from_zero = matches!(meaning, Meaning::Sdt).then_some(Expr::Num(0.0));
                self.join(args, |mut p| {
                    let start = p.get(1).cloned().or(from_zero).map(Box::new);
                    Expr::Var(Var::Integral { of: Box::new(p.swap_remove(0)), start })
                })
            }
            Meaning::Unsupported => unreachable!("handled above"),
        }
    }

    fn random(&self, law: Law, args: Vec<Part<'d>>) -> Res<'d, Part<'d>> {
        let nth = self.draws.get();
        self.draws.set(nth + 1);
        // No spread, no draw. The count goes on, so that switching one source of
        // variation off leaves the others as they were.
        if args[1].constant() == Some(0.0) {
            return Ok(args.into_iter().next().expect("two arguments"));
        }
        let (level, site) = (self.ctx.level, random::number_key(self.key, nth));
        self.join(args, |args| Expr::Var(Var::Random { law, args, level, site }))
    }
}

impl<'d> Call<'_, 'd> {
    /// The value for the argument called `name`, if there is one.
    fn argument(&self, scope: &Scope<'d>, name: &str) -> Option<&Part<'d>> {
        self.function.args.iter().position(|a| scope.index.text(*a) == name).map(|k| &self.args[k])
    }
}
