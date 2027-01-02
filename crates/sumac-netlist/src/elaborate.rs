/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! From an index of definitions to a flat circuit.
//!
//! Starting at the top level, every call of a subcircuit is replaced by its
//! contents. Names inside get the name of the instance in front, `x1.x2.net`, as
//! in ngspice; devices are named in the same way, `x1.x2.m3`.
//!
//! References to devices and to nodes in other places are looked up at the very
//! end, when all of them exist.

use crate::alter::Changes;
use crate::analysis;
use crate::behavior::Programs;
use crate::card::Pair;
use crate::deck::{Condition, Index};
use crate::elements::{self, Body, Call, Element, Form, NodeRef, Rule, Simple};
use crate::expr::{fault, Fault, Res};
use crate::models::{SharedCards, Size};
use crate::number::{self, show, Place};
use crate::random;
use crate::scope::{Context, Formula, Frame, PlainSize, Scope};
use crate::sources::Timing;
use crate::suggest::did_you_mean;
use crate::{BinWidth, Dialect, Error, Variant};
use sumac_circuit::{Circuit, Device, DeviceId, Kind, ModelKind, NodeId, Quantity, Source, GROUND};
use std::collections::HashMap;
use std::rc::Rc;

/// How deeply subcircuits may be nested. Enough for any real design; protects
/// the stack.
const MAX_LEVELS: usize = 200;

pub(crate) struct Elaborator<'d> {
    pub scope: Scope<'d>,
    pub circuit: Circuit,
    /// `.option scale`
    pub scale: f64,
    /// `.option defl` and its like, by the parameter of a transistor. `scale` does not count for them.
    pub default_sizes: Vec<(&'static str, f64)>,
    /// Whether the width of one finger selects a transistor's model card, and
    /// whether the dialect says so.
    pub per_finger: bool,
    hspice: bool,
    pub timing: Option<Timing>,
    /// Names after `.global`, and their nodes once they are used.
    globals: Rc<HashMap<&'d str, u32>>,
    pub global_nodes: Vec<Option<NodeId>>,
    /// By caller, subcircuit and chosen branches of `.if`.
    contexts: HashMap<(*const Context<'d>, u32, Vec<usize>), Rc<Context<'d>>>,
    bodies: HashMap<*const Context<'d>, Rc<Body<'d>>>,
    pub cards: SharedCards<'d>,
    pub programs: Programs,
    postponed: Vec<Postponed<'d>>,
    pub initial: Vec<Initial<'d>>,
    /// Sources inserted to measure the current of other devices.
    meters: HashMap<DeviceId, DeviceId>,
}

/// A reference that is looked up when all devices and nodes exist.
struct Postponed<'d> {
    device: DeviceId,
    wanted: Wanted,
    /// What the names in the surrounding subcircuit start with.
    path: String,
    name: &'d str,
}

pub(crate) enum Wanted {
    /// The device in this place of `Device::controls`.
    Control(usize),
    /// As above, but only one of so many equal shares of its current counts.
    Share(usize, f64),
    /// Inputs of a behavioural device.
    InputVoltage(usize),
    InputCurrent(usize),
}

/// An entry of `.ic` or `.nodeset`.
pub(crate) struct Initial<'d> {
    /// `None` until all nodes exist.
    pub node: Option<NodeId>,
    pub path: String,
    pub name: &'d str,
    pub value: f64,
    /// `.nodeset` instead of `.ic`.
    pub guess: bool,
}

pub(crate) fn elaborate(index: &Index, dialect: &Dialect, variant: &Variant) -> Result<Circuit, Error> {
    // They stand among the words of the deck, so they have to last as long.
    let numbers: Vec<String> = variant.changes.iter().map(|c| show(c.value)).collect();
    work_out(index, dialect, variant, &numbers)
}

fn work_out<'d>(index: &'d Index, dialect: &Dialect, variant: &'d Variant, numbers: &'d [String]) -> Result<Circuit, Error> {
    let mut e = Elaborator::new(index, dialect, Changes::new(&variant.changes, numbers));
    match e.run(variant) {
        Ok(()) => {
            let mut circuit = e.circuit;
            circuit.warnings = index.warnings.list().collect();
            circuit.warnings.extend(e.scope.warnings.borrow().list());
            Ok(circuit)
        }
        Err(f) => {
            let mut error = index.error(*f);
            error.warnings.extend(e.scope.warnings.borrow().list());
            Err(error)
        }
    }
}

impl<'d> Elaborator<'d> {
    pub fn new(index: &'d Index, dialect: &Dialect, changes: Changes<'d>) -> Self {
        let mut globals = HashMap::new();
        for g in &index.globals {
            let next = globals.len() as u32;
            globals.entry(index.text(*g)).or_insert(next);
        }
        Elaborator {
            scope: Scope::new(index, changes),
            circuit: Circuit::new(index.title.clone()),
            scale: 1.0,
            default_sizes: Vec::new(),
            per_finger: dialect.bin_width == BinWidth::PerFinger,
            hspice: dialect.bin_width == BinWidth::PerFinger,
            timing: None,
            global_nodes: vec![None; globals.len()],
            globals: Rc::new(globals),
            contexts: HashMap::new(),
            bodies: HashMap::new(),
            cards: SharedCards::default(),
            programs: Programs::default(),
            postponed: Vec::new(),
            initial: Vec::new(),
            meters: HashMap::new(),
        }
    }

    /// Puts the top level on the stack of instances and works out the options.
    pub fn settle(&mut self, variant: &Variant) -> Res<'d, ()> {
        // Options may depend on parameters, and parameters on the temperature, on `gmin`
        // and on random numbers, all of which options can set.
        self.scope.temp = variant.temp.unwrap_or(self.circuit.options.temp);
        self.scope.seed = variant.seed.unwrap_or(self.circuit.options.seed);
        self.scope.gmin = variant.gmin.unwrap_or(self.circuit.options.gmin);
        let mut rounds = 0;
        loop {
            // Contexts remember what follows from global parameters.
            self.contexts.clear();
            self.enter_top(variant)?;
            self.per_finger = self.hspice;
            self.options(variant)?;
            let o = &self.circuit.options;
            if (o.temp, o.seed, o.gmin) == (self.scope.temp, self.scope.seed, self.scope.gmin) {
                return Ok(());
            }
            rounds += 1;
            if rounds > 2 {
                return fault("", "the circuit temperature, 'gmin' or the random seed depends on itself");
            }
            (self.scope.temp, self.scope.seed, self.scope.gmin) = (o.temp, o.seed, o.gmin);
        }
    }

    fn run(&mut self, variant: &'d Variant) -> Res<'d, ()> {
        self.settle(variant)?;
        let swept = self.swept()?;
        self.check_swept(&swept, variant)?;
        match variant.timing {
            Some((step, stop)) => self.timing = Some(Timing { step: Some(step).filter(|s| *s != 0.0), stop, longest: stop }),
            None => self.read_timing()?,
        }
        self.expand(Vec::new())?;
        self.check_changes(&swept)?;
        self.look_up()?;
        self.drop_unconnected_nets();
        self.controls(variant.saves.as_deref())?;
        self.check_used(&swept);
        Ok(())
    }

    /// A net may lead from port to port without ever meeting a device. It is no
    /// node then, in ngspice as well.
    fn drop_unconnected_nets(&mut self) {
        let new = self.circuit.drop_unconnected_nodes();
        let nodes = self.initial.iter_mut().map(|i| &mut i.node).chain(&mut self.global_nodes);
        nodes.for_each(|n| *n = n.and_then(|n| new[n as usize]));
    }

    /// Puts the top level on the stack of instances.
    fn enter_top(&mut self, variant: &Variant) -> Res<'d, ()> {
        let mut choices = Vec::new();
        loop {
            self.scope.frames.clear();
            let ctx = self.context(None, 0, &choices);
            let mut frame = Frame::new(ctx.clone(), String::new(), 0);
            let mut given: Vec<Option<Rc<Formula<'d>>>> = Vec::new();
            for (name, value) in &variant.params {
                let name = name.to_ascii_lowercase();
                if let Some(slot) = ctx.slot(&name) {
                    given.resize(given.len().max(slot as usize + 1), None);
                    given[slot as usize] = Some(Formula::number("", *value));
                }
            }
            frame.given = given.into();
            self.scope.frames.push(frame);
            if !self.decide_more(&ctx, &mut choices)? {
                self.check_choices(&ctx, &choices)?;
                break;
            }
        }
        for (name, _) in &variant.params {
            let ctx = &self.scope.top().ctx;
            let name = name.to_ascii_lowercase();
            if ctx.slot(&name).is_none() {
                let names = ctx.blocks.iter().flat_map(|b| b.param_index.keys().map(|k| &**k));
                return fault("", format!("the netlist has no global parameter '{name}'{}", did_you_mean(&name, names)));
            }
        }
        Ok(())
    }

    /// The context for a call of subcircuit `id`, or for the top level if there
    /// is no caller.
    fn context(&mut self, caller: Option<&Rc<Context<'d>>>, id: u32, choices: &[usize]) -> Rc<Context<'d>> {
        let index = self.scope.index;
        let key = (caller.map_or(std::ptr::null(), Rc::as_ptr), id, choices.to_vec());
        self.contexts
            .entry(key)
            .or_insert_with(|| {
                let subckt = caller.map(|_| &index.subckts[id as usize]);
                let mut blocks = vec![subckt.map_or(&index.top, |s| &s.body)];
                // The branches come in the order in which they were chosen.
                for (k, &choice) in choices.iter().enumerate() {
                    let c = blocks.iter().flat_map(|b| &b.conditions).nth(k).expect("this condition was decided");
                    blocks.extend(c.branches.get(choice).map(|b| &b.1));
                }
                Rc::new(Context::new(caller.cloned(), subckt, blocks, index))
            })
            .clone()
    }

    /// Which branch of `.if` applies to the instance on top of the stack. One
    /// more than there are means none.
    pub fn decide(&self, c: &'d Condition, ctx: &Context<'d>) -> Res<'d, usize> {
        for (k, (condition, _)) in c.branches.iter().enumerate() {
            match condition {
                Some(text) => {
                    let formula = self.scope.formula(ctx, self.scope.index.text(*text), 0)?;
                    if self.scope.eval(&formula)? != 0.0 {
                        return Ok(k);
                    }
                }
                None => return Ok(k),
            }
        }
        Ok(c.branches.len())
    }

    /// Decides the conditions of `ctx` that are still open, as many as can be
    /// decided in it, and tells whether there were any. The context has to be
    /// made anew to include the chosen branches, but doing that once for each
    /// condition would take time and memory with the square of their number.
    fn decide_more(&self, ctx: &Context<'d>, choices: &mut Vec<usize>) -> Res<'d, bool> {
        let before = choices.len();
        while let Some(condition) = ctx.condition(choices.len()) {
            let choice = self.decide(condition, ctx)?;
            choices.push(choice);
            // What such a branch holds can change what follows.
            let branch = condition.branches.get(choice).map(|b| &b.1);
            if branch.is_some_and(|b| !(b.params.is_empty() && b.functions.is_empty() && b.conditions.is_empty())) {
                break;
            }
        }
        Ok(choices.len() > before)
    }

    /// A branch may change parameters. If a condition would now be decided in
    /// another way, there is no good answer.
    fn check_choices(&self, ctx: &Context<'d>, choices: &[usize]) -> Res<'d, ()> {
        if ctx.blocks[1..].iter().all(|b| b.params.is_empty()) {
            return Ok(());
        }
        for (k, &choice) in choices.iter().enumerate() {
            let c = ctx.condition(k).expect("this condition was decided");
            if self.decide(c, ctx)? != choice {
                let text = c.branches[0].0.map_or("", |t| self.scope.index.text(t));
                return fault(text, "this condition depends on a parameter that its own branch changes");
            }
        }
        Ok(())
    }

    /// Adds everything inside the instance on top of the stack. `ports` are the
    /// nodes it is connected to.
    fn expand(&mut self, ports: Vec<NodeId>) -> Res<'d, ()> {
        let ctx = self.scope.frame().ctx.clone();
        let body = match self.bodies.get(&Rc::as_ptr(&ctx)) {
            Some(b) => b.clone(),
            None => {
                let b = Rc::new(elements::read(&self.scope, &ctx, &self.globals)?);
                self.bodies.insert(Rc::as_ptr(&ctx), b.clone());
                b
            }
        };
        let mut nodes = ports;
        nodes.reserve(body.nodes.len() - nodes.len());
        for name in &body.nodes[nodes.len()..] {
            nodes.push(self.circuit.node(&format!("{}{name}", self.scope.frame().path)));
        }
        let last = self.scope.frames.len() - 1;
        self.scope.frames[last].nodes = nodes;

        let plain = self.scope.changes.none_for_devices();
        for e in &body.elements {
            let new = if plain { Vec::new() } else { self.scope.changes.of_device(&format!("{}{}", self.scope.frame().path, e.name)) };
            if new.is_empty() {
                self.element(&body, e)?;
            } else {
                let changed = elements::read_again(&self.scope, &ctx, &body, e, new);
                changed.and_then(|e| self.element(&body, &e)).map_err(|mut f| {
                    if self.scope.changes.wrote(f.at) {
                        f.at = e.line;
                    }
                    f
                })?;
            }
        }
        for card in ctx.blocks.iter().flat_map(|b| &b.cards) {
            self.initial_conditions(&body, self.scope.index.text(*card))?;
        }
        Ok(())
    }

    fn element(&mut self, body: &Body<'d>, e: &Element<'d>) -> Res<'d, ()> {
        match &e.form {
            Form::Simple(s) => self.simple(e, s),
            Form::Live(l) => self.live(body, e, l),
            Form::Call(c) => self.call(e, c),
        }
    }

    /// The node a name stands for in the instance on top of the stack.
    pub fn resolve(&mut self, n: NodeRef) -> NodeId {
        if let Some(id) = self.scope.resolve(n, &self.global_nodes) {
            return id;
        }
        let NodeRef::Global(k) = n else { unreachable!("all other nodes exist") };
        let (name, _) = self.globals.iter().find(|g| *g.1 == k).expect("one name for each global node");
        let id = self.circuit.node(name);
        self.global_nodes[k as usize] = Some(id);
        id
    }

    pub fn add(&mut self, e: &Element<'d>, d: Device) -> Res<'d, DeviceId> {
        match self.circuit.add(d) {
            Ok(id) => Ok(id),
            Err(_) => fault(e.line, format!("'{}' is defined twice", e.name)),
        }
    }

    /// Looks up `name` for `device` when everything exists.
    pub fn postpone(&mut self, device: DeviceId, wanted: Wanted, name: &'d str) {
        self.postponed.push(Postponed { device, wanted, path: self.scope.frame().path.clone(), name });
    }

    pub fn multiplier(&self, m: &Formula<'d>) -> Res<'d, f64> {
        let v = self.scope.eval(m)?;
        if v < 0.0 {
            return fault(m.text, format!("the multiplier m is {}", show(v)));
        }
        Ok(v)
    }

    fn simple(&mut self, e: &Element<'d>, s: &Simple<'d>) -> Res<'d, ()> {
        let nodes: Vec<NodeId> = s.nodes.iter().map(|n| self.resolve(*n)).collect();
        let mut d = Device::new(format!("{}{}", self.scope.frame().path, e.name), s.kind, &nodes);
        let size_scale = if s.model.as_ref().is_some_and(|m| m.kind == ModelKind::Psp103va) {
            1.0
        } else {
            self.scale
        };
        let mut size = Size { l: None, w: None, nf: 1.0, scale: size_scale, per_finger: self.per_finger, hspice: self.hspice };
        for p in &s.params {
            let v = self.scope.eval(&p.formula)?;
            let scaled = match p.rule {
                Rule::AsIs => v,
                Rule::Length => v * self.scale,
                Rule::Area => v * self.scale * self.scale,
                Rule::NoEffect => continue,
                Rule::Only(accepted) if v == accepted => continue,
                Rule::Only(accepted) => {
                    let message = format!("'{}' = {} on '{}' is not supported, only {}", p.name, show(v), e.name, show(accepted));
                    return fault(p.formula.text, message);
                }
            };
            match p.name {
                "l" => size.l = Some(v),
                "w" => size.w = Some(v),
                "nf" => size.nf = v,
                "wnflag" => {
                    size.per_finger = v != 0.0;
                    continue;
                }
                _ => {}
            }
            d.params.set(p.name, scaled);
        }

        let copies = self.scope.frame().m;
        let own = s.m.as_ref().map_or(Ok(1.0), |m| self.multiplier(m))?;
        if s.kind == Kind::Mosfet && own * copies == 0.0 {
            // No copies. It may well have a size for which there is no card.
            return Ok(());
        }
        if matches!(s.kind, Kind::VSource | Kind::Vcvs | Kind::Ccvs) {
            single_voltage(e, own)?;
        }
        match s.kind {
            // A voltage is the same for any number of copies, and so is the
            // coupling of inductors.
            Kind::VSource | Kind::Vcvs | Kind::Mutual => {}
            // The current through the controlling source is already that of all
            // copies. Each copy only sees its share.
            Kind::Ccvs => {
                let gain = d.params.get_or("gain", 0.0);
                d.params.set("gain", if copies > 0.0 { gain / copies } else { gain });
            }
            Kind::Cccs if own != 1.0 => d.params.set("m", own),
            Kind::Cccs => {}
            _ if own * copies != 1.0 => d.params.set("m", own * copies),
            _ => {}
        }

        if let Some((name, _)) = d.params.iter().find(|p| !p.1.is_finite()) {
            return fault(e.line, format!("'{name}' of '{}' is too large", e.name));
        }

        if let Some(model) = &s.model {
            d.model = Some(self.model(model, e.line, &size)?);
        }
        if s.kind == Kind::Mosfet && !self.default_sizes.is_empty() {
            self.default_size(&mut d, s.m.is_some());
        }
        if let Some(source) = &s.source {
            d.source = Some(source.evaluate(&self.scope, self.timing, e.line)?);
        }
        if s.kind == Kind::Mutual {
            return self.couplings(e, &s.controls, d);
        }
        d.controls = vec![0; s.controls.len()];
        let id = self.add(e, d)?;
        for (k, name) in s.controls.iter().enumerate() {
            let share = s.kind == Kind::Switch && copies != 1.0 && copies > 0.0;
            self.postpone(id, if share { Wanted::Share(k, copies) } else { Wanted::Control(k) }, name);
        }
        Ok(())
    }

    /// What `.option defl` and its like give a transistor of SPICE's levels 1 to 3 that does not say it. ngspice
    /// asks the other levels for their own.
    fn default_size(&self, d: &mut Device, multiplied: bool) {
        let Some(card) = d.model.map(|m| &self.circuit.models[m as usize]) else { return };
        let level = card.params.get("level").or(card.params.get("version").is_none().then_some(1.0));
        let old = [1.0, 2.0, 3.0].map(Some).contains(&level);
        if !old || !matches!(card.kind, ModelKind::Nmos | ModelKind::Pmos) {
            return;
        }
        for &(name, v) in &self.default_sizes {
            if name == "m" {
                if !multiplied {
                    d.params.set("m", v * d.params.get_or("m", 1.0));
                }
            } else if d.params.get(name).is_none() {
                d.params.set(name, v);
            }
        }
    }

    /// Couples each inductor in the list with each other one.
    fn couplings(&mut self, e: &Element<'d>, inductors: &[&'d str], d: Device) -> Res<'d, ()> {
        for (i, a) in inductors.iter().enumerate() {
            for (j, b) in inductors.iter().enumerate().skip(i + 1) {
                if a == b {
                    return fault(b, format!("'{}' couples '{a}' with itself", e.name));
                }
                let mut pair = d.clone();
                if inductors.len() > 2 {
                    pair.name = format!("{}#{}#{}", d.name, i + 1, j + 1);
                }
                pair.controls = vec![0; 2];
                let id = self.add(e, pair)?;
                self.postpone(id, Wanted::Control(0), a);
                self.postpone(id, Wanted::Control(1), b);
            }
        }
        Ok(())
    }

    /// Expands a subcircuit.
    fn call(&mut self, e: &Element<'d>, c: &Call<'d>) -> Res<'d, ()> {
        let nodes: Vec<NodeId> = c.nodes.iter().map(|n| self.resolve(*n)).collect();
        let caller = self.scope.frame().ctx.clone();
        let subckt = &self.scope.index.subckts[c.subckt as usize];
        let name = self.scope.index.text(subckt.name);
        let mut outer = Some(&caller);
        while let Some(x) = outer {
            if x.subckt.is_some_and(|s| std::ptr::eq(s, subckt)) {
                return fault(e.line, format!("subcircuit '{name}' contains itself"));
            }
            outer = x.caller.as_ref();
        }
        if self.scope.frames.len() > MAX_LEVELS {
            return fault(e.line, format!("subcircuits are nested more than {MAX_LEVELS} levels deep"));
        }

        let path = format!("{}{}.", self.scope.frame().path, e.name);
        let key = random::key(self.scope.frame().key, e.name);
        let copies = self.scope.frame().m;
        let mut choices = Vec::new();
        let depth = self.scope.frames.len();
        let result = loop {
            self.scope.frames.truncate(depth);
            let ctx = self.context(Some(&caller), c.subckt, &choices);
            let args = match self.arguments(c, &ctx) {
                Ok(args) => args,
                Err(f) => break Err(f),
            };
            let mut frame = Frame::new(ctx.clone(), path.clone(), key);
            frame.given = args.given.clone();
            frame.called_with = args.size;
            frame.m = copies;
            frame.line = e.line;
            self.scope.frames.push(frame);
            match self.decide_more(&ctx, &mut choices) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(f) => break Err(f),
            }
            break self.check_choices(&ctx, &choices).and_then(|()| {
                if let Some(m) = &args.m {
                    let m = self.multiplier(m)?;
                    self.scope.frames[depth].m = copies * m;
                }
                self.check_ports(c, &nodes)?;
                self.expand(nodes)?;
                self.check_unused_m(c, depth)
            });
        };
        self.scope.frames.truncate(depth);
        result.map_err(|mut f| {
            if f.instance.is_none() {
                f.instance = Some(path[..path.len() - 1].to_string());
            }
            f.calls.push(e.line);
            f
        })
    }

    /// A subcircuit that declares `m` takes over what `m=` means on the line
    /// that calls it. If it then does nothing with it, there is one copy where
    /// several were asked for.
    fn check_unused_m(&mut self, c: &Call<'d>, depth: usize) -> Res<'d, ()> {
        let frame = &self.scope.frames[depth];
        let Some(slot) = frame.ctx.slot("m") else { return Ok(()) };
        let Some(formula) = frame.given.get(slot as usize).cloned().flatten() else { return Ok(()) };
        if !frame.unused(slot) {
            return Ok(());
        }
        let value = self.scope.eval(&formula)?;
        let Some(written) = c.args.iter().rfind(|a| a.name == "m") else { return Ok(()) };
        if value != 1.0 {
            let name = self.scope.index.text(self.scope.index.subckts[c.subckt as usize].name);
            let message = format!("subcircuit '{name}' declares 'm' and never uses it: 'm={}' has no effect", written.value);
            self.scope.warn(written.name, message);
        }
        Ok(())
    }

    /// In ngspice a port called `gnd`, or like a `.global` node, is that node,
    /// whatever it is connected to. Here the connection counts.
    fn check_ports(&self, c: &Call<'d>, nodes: &[NodeId]) -> Res<'d, ()> {
        let subckt = &self.scope.index.subckts[c.subckt as usize];
        for (port, &node) in subckt.ports.iter().zip(nodes) {
            let port = self.scope.index.text(*port);
            let (name, to) = (self.scope.index.text(subckt.name), self.circuit.node_name(node));
            let instead = match port {
                "0" | "gnd" if node == GROUND => continue,
                "0" => return fault(port, format!("port '0' of '{name}' is ground and cannot be connected to '{to}'")),
                "gnd" => "ground",
                _ if self.globals.contains_key(port) && to != port => "the global node of that name",
                _ => continue,
            };
            self.scope.warn(port, format!("port '{port}' of '{name}' is connected to '{to}' here; ngspice would use {instead} instead"));
        }
        Ok(())
    }

    /// The arguments of a call, with their names looked up.
    fn arguments(&self, c: &Call<'d>, ctx: &Rc<Context<'d>>) -> Res<'d, Rc<elements::Arguments<'d>>> {
        if let Some((_, args)) = c.read.borrow().iter().find(|r| r.0 == Rc::as_ptr(ctx)) {
            return Ok(args.clone());
        }
        let mut given: Vec<Option<Rc<Formula<'d>>>> = Vec::new();
        let mut m = None;
        for a in &c.args {
            match ctx.slot(a.name) {
                Some(slot) => {
                    let formula = self.scope.argument(ctx, Some(slot), a.name, a.value)?;
                    given.resize(given.len().max(slot as usize + 1), None);
                    given[slot as usize] = Some(formula);
                }
                None if a.name == "m" => m = Some(self.scope.argument(ctx, None, a.name, a.value)?),
                None => {
                    let subckt = &self.scope.index.subckts[c.subckt as usize];
                    let names = ctx.blocks.iter().flat_map(|b| b.param_index.keys().map(|k| &**k));
                    let hint = did_you_mean(a.name, names);
                    let name = self.scope.index.text(subckt.name);
                    // ngspice refuses all of them if there are no parameters.
                    let has_parameters = ctx.blocks.iter().any(|b| !b.param_index.is_empty());
                    if !(has_parameters && self.is_spare(&c.args, a)) {
                        return fault(a.name, format!("subcircuit '{name}' has no parameter '{}'{hint}", a.name));
                    }
                    self.scope.warn(a.name, format!("subcircuit '{name}' has no parameter '{}': ignored, as in ngspice", a.name));
                }
            }
        }
        let args = Rc::new(elements::Arguments { given: given.into(), m, size: plain_size(&c.args) });
        c.read.borrow_mut().push((Rc::as_ptr(ctx), args.clone()));
        Ok(args)
    }

    /// Whether an argument that the subcircuit does not know may be left out with
    /// a warning, as ngspice does without one. The symbols that come with a kit
    /// give sizes to all devices, also to those that exist in one size only, and
    /// the number of copies under a second name. Anything else is most likely a
    /// mistake.
    fn is_spare(&self, args: &[Pair<'d>], arg: &Pair<'d>) -> bool {
        let value = |p: &Pair<'d>| number::signed(p.value, Place::Value);
        match arg.name {
            "w" | "l" | "nf" | "ad" | "as" | "pd" | "ps" | "nrd" | "nrs" | "sa" | "sb" | "sd" => true,
            // Nothing is lost if it is 1 or what `m` says.
            "mf" | "mult" => {
                let m = args.iter().find(|a| a.name == "m");
                value(arg) == Some(1.0) || m.is_some_and(|m| m.value == arg.value || (value(m).is_some() && value(m) == value(arg)))
            }
            // Zero bends leave a straight resistor unchanged.
            "b" => value(arg) == Some(0.0),
            _ => false,
        }
    }

    // ---- When all devices and nodes exist

    pub fn find_device(&self, path: &str, name: &str) -> Option<DeviceId> {
        analysis::find_device(&self.circuit, path, name)
    }

    pub fn find_node(&self, path: &str, name: &str) -> Option<NodeId> {
        let find = |n: &str| self.circuit.find_node(n);
        let global = || self.globals.get(name).and_then(|k| self.global_nodes[*k as usize]);
        match path {
            "" => find(name),
            _ => find(&format!("{path}{name}")).or_else(global).or_else(|| if name.contains('.') { find(name) } else { None }),
        }
    }

    pub fn unknown<T>(&self, path: &str, name: &'d str, node: bool) -> Res<'d, T> {
        analysis::unknown(&self.circuit, path, name, node)
    }

    fn look_up(&mut self) -> Res<'d, ()> {
        // Where each pair of coils is coupled.
        let mut coupled = HashMap::new();
        for p in std::mem::take(&mut self.postponed) {
            if let Wanted::InputVoltage(k) = p.wanted {
                let Some(node) = self.find_node(&p.path, p.name) else { return self.unknown(&p.path, p.name, true) };
                let inputs = self.circuit.devices[p.device as usize].behavior.as_mut();
                inputs.expect("a behavioural device").inputs[k] = Quantity::Voltage(node);
                continue;
            }
            let Some(target) = self.find_device(&p.path, p.name) else { return self.unknown(&p.path, p.name, false) };
            let kind = self.circuit.devices[p.device as usize].kind;
            match p.wanted {
                Wanted::Control(k) if kind == Kind::Mutual => {
                    if self.circuit.devices[target as usize].kind != Kind::Inductor {
                        return fault(p.name, format!("'{}' is not an inductor", p.name));
                    }
                    let coils = &mut self.circuit.devices[p.device as usize].controls;
                    coils[k] = target;
                    // With its second coil the pair is complete.
                    let (a, b) = (coils[0], target);
                    let before = if k == 1 { coupled.insert((a.min(b), a.max(b)), p.name) } else { None };
                    if let Some(before) = before {
                        let [name, a, b] = [p.device, a, b].map(|id| &self.circuit.devices[id as usize].name);
                        let place = self.scope.index.place(before);
                        let message = format!("'{name}' couples '{a}' and '{b}', which are coupled at {place} already");
                        return fault(p.name, message);
                    }
                }
                Wanted::Control(k) => {
                    let source = match self.circuit.devices[target as usize].kind {
                        Kind::VSource => target,
                        _ => self.meter(target, p.name)?,
                    };
                    self.circuit.devices[p.device as usize].controls[k] = source;
                }
                Wanted::Share(k, copies) => {
                    let source = self.share(p.device, target, copies, p.name)?;
                    self.circuit.devices[p.device as usize].controls[k] = source;
                }
                Wanted::InputCurrent(k) => {
                    let source = if has_branch(self.circuit.devices[target as usize].kind) {
                        target
                    } else {
                        self.meter(target, p.name)?
                    };
                    let inputs = self.circuit.devices[p.device as usize].behavior.as_mut();
                    inputs.expect("a behavioural device").inputs[k] = Quantity::Current(source);
                }
                Wanted::InputVoltage(_) => unreachable!("handled above"),
            }
        }
        Ok(())
    }

    /// A voltage source of 0 V that carries the current into the first node of
    /// `device`: `x1.v_r2` for `x1.r2`, as ngspice calls it.
    pub fn meter(&mut self, device: DeviceId, at: &'d str) -> Res<'d, DeviceId> {
        if let Some(&source) = self.meters.get(&device) {
            return Ok(source);
        }
        let d = &self.circuit.devices[device as usize];
        let Some(&node) = d.nodes.first() else {
            return fault(at, format!("no current flows through '{}'", d.name));
        };
        let name = d.name.clone();
        let (path, leaf) = name.rsplit_once('.').map_or(("", name.as_str()), |(p, leaf)| (&name[..p.len() + 1], leaf));
        let inner = self.circuit.helper_node(&format!("{name}#in"));
        let source = Device::new(format!("{path}v_{leaf}"), Kind::VSource, &[node, inner]).with_source(Source::dc(0.0));
        let Ok(source) = self.circuit.add(source) else {
            return fault(at, format!("the current of '{name}' cannot be measured: rename 'v_{leaf}'"));
        };
        self.circuit.devices[device as usize].nodes[0] = inner;
        self.meters.insert(device, source);
        Ok(source)
    }

    /// A voltage source that carries the current of `target` divided by the
    /// number of copies.
    fn share(&mut self, user: DeviceId, target: DeviceId, copies: f64, at: &'d str) -> Res<'d, DeviceId> {
        let source = match self.circuit.devices[target as usize].kind {
            Kind::VSource => target,
            _ => self.meter(target, at)?,
        };
        let name = self.circuit.devices[user as usize].name.clone();
        let node = self.circuit.helper_node(&format!("{name}#share"));
        let copy = Device::new(format!("{name}#f"), Kind::Cccs, &[GROUND, node]).with("gain", 1.0 / copies);
        let sense = Device::new(format!("{name}#v"), Kind::VSource, &[node, GROUND]).with_source(Source::dc(0.0));
        let twice = |_| Fault::new(at, format!("the names '{name}#f' and '{name}#v' are needed"));
        self.circuit.add(copy.with_controls(&[source])).map_err(twice)?;
        self.circuit.add(sense).map_err(twice)
    }
}

fn plain_size(args: &[Pair<'_>]) -> Option<PlainSize> {
    let given = |name: &str| args.iter().find(|a| a.name == name).map(|a| number::signed(a.value, Place::Value));
    let nf = given("nf").unwrap_or(Some(1.0))?;
    let (l, w) = (given("l")??, given("w")??);
    (l > 0.0 && w > 0.0).then_some(PlainSize { l: l as f32, w: w as f32, nf: nf as f32 })
}

/// Refuses `m=` on an element that gives a voltage.
pub(crate) fn single_voltage<'d>(e: &Element<'d>, m: f64) -> Res<'d, ()> {
    if m == 1.0 {
        return Ok(());
    }
    let message = format!("'{}' gives a voltage, which is the same for any number of copies: remove 'm={}'", e.name, show(m));
    fault(e.line, message)
}

/// Whether the simulator knows the current through such a device.
pub(crate) fn has_branch(kind: Kind) -> bool {
    matches!(kind, Kind::VSource | Kind::Inductor | Kind::Vcvs | Kind::Ccvs | Kind::BehavioralV)
}

impl Scope<'_> {
    /// The node a name stands for in the instance on top of the stack, unless
    /// it is a global one that has not been used yet.
    pub fn resolve(&self, n: NodeRef, globals: &[Option<NodeId>]) -> Option<NodeId> {
        match n {
            NodeRef::Ground => Some(GROUND),
            NodeRef::Global(k) => globals[k as usize],
            NodeRef::Local(k) => Some(self.frame().nodes[k as usize]),
        }
    }
}

impl<'d> Context<'d> {
    /// The `k`th condition, in the order in which they are decided.
    fn condition(&self, k: usize) -> Option<&'d Condition> {
        self.blocks.iter().flat_map(|b| &b.conditions).nth(k)
    }
}
