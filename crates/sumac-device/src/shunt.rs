/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The options `rshunt` and `cshunt`: a resistance and a capacitance from every
//! node to ground, there to keep nodes from floating.

use crate::batch::{AtEnd, DeviceBatch, EvalCx, EvalFlags, EvalOut, Jumps, NoiseSource, Topology, Unnoticed};
use crate::paths::Paths;
use crate::system::{System, Unknown, UnknownKind};
use sumac_circuit::Circuit;
use std::ops::Range;

/// As in ngspice, the resistance is also at the nodes inside devices and the
/// capacitance is not, and neither makes noise.
pub(crate) fn add(circuit: &Circuit, sys: &mut System) {
    let (r, c) = (circuit.options.rshunt, circuit.options.cshunt);
    if r.is_none() && c.is_none() {
        return;
    }
    if r.is_some() {
        sys.batches = std::mem::take(&mut sys.batches).into_iter().map(open_up).collect();
    }
    for u in 1..sys.len() as Unknown {
        let is_node = (u as usize) < sys.n_nodes();
        if sys.kind(u) != UnknownKind::Voltage || (is_node && circuit.is_helper(u)) {
            continue;
        }
        let g = r.map_or(0.0, |r| 1.0 / r);
        let c = c.filter(|_| is_node).unwrap_or(0.0);
        if g != 0.0 || c != 0.0 {
            sys.next_element();
            sys.stamp(u, u, g, c);
        }
    }
}

/// The engine may eliminate private unknowns before it adds linear elements, so
/// one that gets a resistance is no longer private.
fn open_up(batch: Box<dyn DeviceBatch>) -> Box<dyn DeviceBatch> {
    if batch.topology().n_private == 0 {
        return batch;
    }
    let topology = Topology { n_private: 0, ..batch.topology().clone() };
    Box::new(Open { batch, topology })
}

/// A batch whose inner unknowns others may touch.
///
/// It has to pass on every method of [`DeviceBatch`], those with a default
/// too: one that is missing below is lost for all devices with inner unknowns
/// as soon as `rshunt` is set, and nothing would say so.
struct Open {
    batch: Box<dyn DeviceBatch>,
    topology: Topology,
}

impl DeviceBatch for Open {
    fn topology(&self) -> &Topology {
        &self.topology
    }
    fn eval(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        self.batch.eval(cx, blocks, out)
    }
    fn depends_on_x_only(&self) -> bool {
        self.batch.depends_on_x_only()
    }
    fn never_stores(&self, entry: usize) -> bool {
        self.batch.never_stores(entry)
    }
    fn jumps(&self) -> Jumps {
        self.batch.jumps()
    }
    fn bend(&self, instance: usize) -> f64 {
        self.batch.bend(instance)
    }
    fn bend_at(&self, instance: usize, local: usize) -> f64 {
        self.batch.bend_at(instance, local)
    }
    fn held(&self, instance: usize, x: &[f64], limit: &[f64]) -> Option<AtEnd> {
        self.batch.held(instance, x, limit)
    }
    fn wiring(&self) -> usize {
        self.batch.wiring()
    }
    fn eval_held(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        self.batch.eval_held(cx, blocks, out)
    }
    fn first_jump(
        &self,
        at: &dyn Fn(Unknown, f64) -> f64,
        from: f64,
        to: f64,
        memory: &[f64],
        size: Option<Unnoticed<'_>>,
    ) -> Option<f64> {
        self.batch.first_jump(at, from, to, memory, size)
    }
    fn fault(&self, x: &[f64], time: f64) -> Option<(usize, &'static str)> {
        self.batch.fault(x, time)
    }
    fn ties(&self, tie: &mut dyn FnMut(Unknown, Unknown, f64)) {
        self.batch.ties(tie)
    }
    fn step_limit(&self, x: &[f64], x_before: &[f64], dt: f64, memory: &[f64]) -> f64 {
        self.batch.step_limit(x, x_before, dt, memory)
    }
    fn look_ahead(&self, x: &[f64], time: f64, dt: f64, part: f64, seen: &mut [[f64; 2]]) -> f64 {
        self.batch.look_ahead(x, time, dt, part, seen)
    }
    fn acts_by_itself(&self) -> bool {
        self.batch.acts_by_itself()
    }
    fn moves_charge_by_itself(&self) -> bool {
        self.batch.moves_charge_by_itself()
    }
    fn stores_anything(&self) -> bool {
        self.batch.stores_anything()
    }
    fn counts_along(&self) -> bool {
        self.batch.counts_along()
    }
    fn noise(&self, cx: &EvalCx<'_>, instance: usize, out: &mut Vec<NoiseSource>) {
        self.batch.noise(cx, instance, out)
    }
    fn no_noise(&self, cx: &EvalCx<'_>, instance: usize) -> Option<&'static str> {
        self.batch.no_noise(cx, instance)
    }
    fn resistance(&self, cx: &EvalCx<'_>, instance: usize) -> Option<f64> {
        self.batch.resistance(cx, instance)
    }
    fn hold_resistance(&mut self, instance: usize, ohms: f64, part: f64) {
        self.batch.hold_resistance(instance, ohms, part)
    }
    fn internal_names(&self) -> &[&'static str] {
        self.batch.internal_names()
    }
    fn internals(&self, cx: &EvalCx<'_>, instance: usize, out: &mut [f64]) {
        self.batch.internals(cx, instance, out)
    }
    fn some_internals(&self, cx: &EvalCx<'_>, wanted: &[(usize, usize)], out: &mut Vec<f64>) {
        self.batch.some_internals(cx, wanted, out)
    }
    fn paths(&self) -> Paths {
        self.batch.paths()
    }
}

#[cfg(test)]
mod tests {
    /// The names of the methods in the block of `source` that begins with `start`
    /// and ends with a closing brace on a line of its own.
    fn methods(source: &str, start: &str) -> Vec<String> {
        let from = source.find(start).unwrap_or_else(|| panic!("no '{start}' in the source"));
        let block = &source[from..];
        let block = &block[..block.find("\n}\n").expect("the block ends")];
        let name = |rest: &str| rest.split(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap().to_string();
        block.lines().filter_map(|line| line.trim_start().strip_prefix("fn ")).map(name).collect()
    }

    /// A method of the interface that `Open` does not pass on is lost in silence
    /// for every device with inner unknowns as soon as `rshunt` is set. The
    /// compiler cannot tell, because the methods have default bodies; so this
    /// reads both sources and compares the names.
    #[test]
    fn open_passes_on_every_method_of_the_device_interface() {
        let wanted = methods(include_str!("batch.rs"), "pub trait DeviceBatch");
        let passed = methods(include_str!("shunt.rs"), "impl DeviceBatch for Open");
        assert!(wanted.len() >= 13, "the interface was not read whole: {wanted:?}");
        let missing: Vec<_> = wanted.iter().filter(|m| !passed.contains(m)).collect();
        assert!(missing.is_empty(), "Open does not pass on {missing:?}");
    }
}
