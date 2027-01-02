/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use crate::paths::Paths;
use crate::system::Unknown;
use sumac_circuit::DeviceId;
use sumac_num::Lane;
use std::ops::Range;

/// Where a batch keeps field `f` of instance `i` in its state and output
/// arrays: instances are grouped into blocks of `block` (the SIMD width), and
/// within a block each field occupies `block` consecutive numbers. With
/// `block == 1` this is simply one instance after another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub block: usize,
    pub fields: usize,
}

impl Layout {
    #[inline(always)]
    pub fn at(self, instance: usize, field: usize) -> usize {
        (instance / self.block * self.fields + field) * self.block + instance % self.block
    }
    /// Array length for `blocks` whole blocks.
    #[inline(always)]
    pub fn len(self, blocks: usize) -> usize {
        blocks * self.block * self.fields
    }
}

/// The shape of a batch. Fixed once built.
#[derive(Clone, Debug)]
pub struct Topology {
    /// The circuit device behind each instance, for names and diagnostics.
    pub devices: Vec<DeviceId>,
    /// Unknowns each instance connects to: its terminals first, then its own.
    pub n_local: usize,
    /// The last `n_private` of those belong to one instance only, so the engine
    /// may eliminate them locally instead of giving them a row in the matrix.
    pub n_private: usize,
    /// Global unknown of each local one: `index[instance * n_local + local]`.
    /// Different locals of one instance may share a global unknown.
    pub index: Vec<Unknown>,
    /// `(row, column)` in local numbering of every Jacobian entry the batch
    /// writes. Each pair appears once.
    pub jacobian: Vec<(u8, u8)>,
    /// SIMD width of the output layout.
    pub block: usize,
    /// Numbers of limiting state per instance.
    pub n_limit: usize,
    /// Numbers of memory per instance: see [`EvalOut::memory`].
    pub n_memory: usize,
    /// Rough evaluation time per instance in nanoseconds, used to decide how
    /// to split work between threads.
    pub cost_ns: f64,
}

impl Topology {
    pub fn n_inst(&self) -> usize {
        self.devices.len()
    }
    pub fn n_blocks(&self) -> usize {
        self.n_inst().div_ceil(self.block)
    }
    /// Layout of `f` and `q`.
    pub fn residual_layout(&self) -> Layout {
        Layout { block: self.block, fields: self.n_local }
    }
    /// Layout of `j` and `jc`.
    pub fn jacobian_layout(&self) -> Layout {
        Layout { block: self.block, fields: self.jacobian.len() }
    }
    pub fn limit_layout(&self) -> Layout {
        Layout { block: self.block, fields: self.n_limit }
    }
    pub fn memory_layout(&self) -> Layout {
        Layout { block: self.block, fields: self.n_memory }
    }
}

/// What a device says that is held at an end of the range of its model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AtEnd {
    /// The end of a sentence that begins with the name of the device.
    pub how: String,
    /// A device gets there by itself, as a transistor gets hot. The other end takes a source, or
    /// a search for a solution that has gone astray.
    pub by_itself: bool,
}

/// How to treat junction and channel voltages that jump too far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limiting {
    /// Evaluate exactly at `x`; do not read or write the limiting state. A device whose model
    /// ends somewhere is evaluated there if `x` lies beyond, and says that it was limited.
    Off,
    /// First iteration with no history: evaluate at the device's own starting
    /// bias, whatever `x` says, and store it as the state.
    Start,
    /// Restrict the change since the state, then store the voltages used.
    On,
    /// Evaluate exactly at `x`, like `Off`, and store those voltages as the
    /// state. Used at the predicted start of a time step.
    Adopt,
}

/// Everything an evaluation may depend on.
#[derive(Clone, Copy)]
pub struct EvalCx<'a> {
    /// Values of all unknowns; `x[0]` is 0.
    pub x: &'a [f64],
    /// Values of all unknowns at the place from which a batch that
    /// [counts along the way](DeviceBatch::counts_along) counts its charges. All other
    /// batches leave it alone, and it may be empty for them.
    pub from: &'a [f64],
    pub time: f64,
    /// Whether charges are needed. If false, leave `q` and `jc` alone and skip
    /// the work.
    pub charges: bool,
    /// Whether derivatives are needed. If false, leave `j` and `jc` alone and
    /// skip the work: a model written for `Dual<L, N>` with any `N` only has to
    /// use `N = 0`. The values must be the same to the last bit. Limiting
    /// voltages needs the slopes, so without them `Limiting::On` means: evaluate
    /// junctions and channels exactly at `x` and leave their state alone, but
    /// let devices with discrete states, such as switches, follow their rules.
    pub derivatives: bool,
    pub limiting: Limiting,
    /// Conductance placed across semiconductor junctions.
    pub gmin: f64,
}

/// Results for a range of blocks. Each slice covers exactly that range, in the
/// layouts given by [`Topology`]. All of it must be written, except as noted on
/// [`EvalCx`]. Lanes past the last instance are ignored but must be written.
pub struct EvalOut<'a> {
    /// Current leaving each local unknown's node into the device.
    pub f: &'a mut [f64],
    /// Charge, with the same sign convention. Of a batch that counts along the way:
    /// what has flowed in since the place `from`.
    pub q: &'a mut [f64],
    /// `dF/dx`, one number per entry of [`Topology::jacobian`].
    pub j: &'a mut [f64],
    /// `dQ/dx`, for the same entries.
    pub jc: &'a mut [f64],
    /// Limiting state: read, then replaced by the voltages used.
    pub limit: &'a mut [f64],
    /// What the device remembers from the last accepted solution, such as which
    /// way a switch with hysteresis was thrown. All zeros at the start of an
    /// analysis, so zeros must mean "nothing yet".
    pub memory: &'a [f64],
    /// What it will remember if this solution is accepted. The engine makes this
    /// the `memory` of later calls only then, so rejected time steps leave no
    /// trace.
    pub new_memory: &'a mut [f64],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EvalFlags {
    /// Some instance was evaluated noticeably away from `x`, so the iteration
    /// cannot have converged.
    pub limited: bool,
}

impl EvalFlags {
    pub fn merge(self, o: EvalFlags) -> EvalFlags {
        EvalFlags { limited: self.limited | o.limited }
    }
}

/// A noise current between two local unknowns, with power spectral density
/// `white + flicker / f^exponent` in A^2/Hz.
#[derive(Clone, Debug)]
pub struct NoiseSource {
    pub from: u8,
    pub to: u8,
    pub white: f64,
    pub flicker: f64,
    pub exponent: f64,
    pub label: &'static str,
}

/// Noise of the current `i` through a junction with the voltage `v` across it, in A^2/Hz.
/// `slope` is `di/dv` and `four_kt` four times the thermal energy.
///
/// Carriers cross a junction in both directions, each at a time of its own. The current is the
/// difference of the two streams and the noise goes with their sum. Whatever makes them, in
/// equilibrium they are equal, and a voltage makes the ratio `e^(q|v|/kT)` of them. So the noise
/// is `2 q |i| coth(q |v| / 2 k T)`: from some tenths of a volt on the shot noise `2 q |i|`, and
/// at 0 V, where no current is left, that of a resistor, `4 k T` times the slope.
pub fn junction_noise<L: Lane>(i: L, slope: L, v: L, four_kt: L) -> L {
    const CHARGE: f64 = 1.6021766208e-19;
    let one = L::splat(1.0);
    let back = (v.abs() * (-4.0 * CHARGE) / four_kt).exp();
    let streams = i.abs() * (2.0 * CHARGE) * ((one + back) / (one - back));
    // Next to 0 V the quotient of two small numbers has no digits. What is best there is good to
    // 1e-8, as is the quotient from there on.
    L::select(back.is_lt(L::splat(1.0 - 1e-8)), streams, slope.abs() * four_kt)
}

/// Whether a device has states between which its equations jump, such as a switch
/// that is open or closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Jumps {
    Never,
    /// Some changes of state may make the output jump, others not: which, only a
    /// look at the values can tell.
    Perhaps,
    Always,
}

/// Jumps too small to matter: at most `part` of the output, or of the largest
/// magnitudes that the unknowns have reached, plus an absolute limit.
#[derive(Clone, Copy, Debug)]
pub struct Unnoticed<'a> {
    pub part: f64,
    pub largest: &'a [f64],
    pub voltage: f64,
    pub current: f64,
    pub charge: f64,
}

/// When something first differs, between `from`, where it does not, and `to`: a time at
/// which it does, and at the number next to it does not. Nothing if it does not differ
/// at `to`.
pub fn first_change(from: f64, to: f64, mut differs: impl FnMut(f64) -> bool) -> Option<f64> {
    if !differs(to) {
        return None;
    }
    let (mut before, mut after) = (from, to);
    loop {
        let middle = 0.5 * (before + after);
        if middle <= before || middle >= after {
            return Some(after);
        }
        if differs(middle) {
            after = middle;
        } else {
            before = middle;
        }
    }
}

/// Many instances of one device model, evaluated together.
///
/// # Limiting
///
/// When a device is evaluated at limited voltages `v'` instead of the requested
/// `v`, it must return the *linearised* values at `v`:
///
/// ```text
/// f = f(v') + G(v') (v - v')        q = q(v') + C(v') (v - v')
/// ```
///
/// Newton's method then needs no special treatment of limiting at all.
///
/// # Why the two derivatives stay separate
///
/// The engine forms `dF/dx + a dQ/dx` itself, for whatever `a` the integration
/// method needs. That lets it correct charges after the last Newton update
/// without evaluating the devices again, and AC analysis needs no extra code.
///
/// # Purity
///
/// `eval` must be a function of its arguments and of the batch's fixed
/// parameters. No interior mutability, no caches.
pub trait DeviceBatch: Send + Sync {
    fn topology(&self) -> &Topology;

    // The three about internal values stand before `eval` for the sake of the processor. Today's
    // compiler puts the code of a batch down in the reverse order of this list. Internal values
    // that share functions with `eval` would take those away from it, if they came later: rings
    // of PSP transistors then took 8 % more cycles for the same instructions.

    /// Names of the internal values [`DeviceBatch::internals`] reports.
    fn internal_names(&self) -> &[&'static str] {
        &[]
    }
    /// Internal values (such as `gm` or `vth`) of one instance at `cx.x`. They
    /// are functions of the voltages alone: a value that depends on what the
    /// device remembers, as the conductance of a switch inside its hysteresis band
    /// does, cannot be reported here and must be left out.
    fn internals(&self, _cx: &EvalCx<'_>, _instance: usize, _out: &mut [f64]) {}
    /// The values of `wanted`, each an instance and the column of a name, one after another
    /// at the end of `out`. Those of one instance stand together. A device whose evaluation is
    /// expensive can work out here only what is asked for.
    fn some_internals(&self, cx: &EvalCx<'_>, wanted: &[(usize, usize)], out: &mut Vec<f64>) {
        let mut values = vec![0.0; self.internal_names().len()];
        for of_one in wanted.chunk_by(|a, b| a.0 == b.0) {
            values.fill(0.0);
            self.internals(cx, of_one[0].0, &mut values);
            out.extend(of_one.iter().map(|&(_, column)| values[column]));
        }
    }

    /// Evaluate the instances in `blocks`. Called concurrently on disjoint
    /// ranges.
    fn eval(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags;

    /// Whether the results depend on `cx.x` alone, not on time or memory. The
    /// engine may then follow the tangent of instances whose voltages barely
    /// move instead of evaluating them again.
    fn depends_on_x_only(&self) -> bool {
        false
    }

    /// Whether the derivative of a charge in this entry of the Jacobian is 0 in every instance and at
    /// every voltage, because no charge connects the two unknowns.
    fn never_stores(&self, _entry: usize) -> bool {
        false
    }

    /// Whether the device has states between which its equations jump.
    fn jumps(&self) -> Jumps {
        Jumps::Never
    }

    /// How far the voltages of an instance may move before its equations bend, in volts:
    /// while no terminal moves by more than `s` times this length, no derivative of a
    /// current or charge changes by more than a factor `e^(2 s)`, or by as much of the
    /// largest derivative of that current or charge, in the state the instance is held in.
    /// For a junction that is its `n kT/q`. Infinite if the equations are straight lines, 0
    /// if the device cannot say. Where two formulas of a model meet with different slopes
    /// there is no such length, and nothing is promised.
    ///
    /// Newton's method takes a point for solved when the correction that is left is small
    /// against this. An exponential may be steep enough to make any correction in volts a
    /// large one, and nobody but the device knows. One that answers 0 is judged by its
    /// derivatives at that point alone, which are blind to a constant part.
    fn bend(&self, _instance: usize) -> f64 {
        0.0
    }

    /// The same for one local unknown of the instance, if that is no voltage and has a length of
    /// its own: a transistor that heats itself has its temperature among its unknowns, and
    /// bends within kelvins. Only where [`DeviceBatch::bend`] is not 0.
    fn bend_at(&self, instance: usize, _local: usize) -> f64 {
        self.bend(instance)
    }

    /// Whether the instance is held at the end of the range of its model, and could therefore
    /// not follow. `x` is the last point that was tried and `limit` the limiting state of the
    /// whole batch. Asked only when an analysis has failed.
    fn held(&self, _instance: usize, _x: &[f64], _limit: &[f64]) -> Option<AtEnd> {
        None
    }

    /// So many of the first entries of the Jacobian are the wiring of a source and the same
    /// wherever the circuit is: that its current flows through its nodes, and that it holds
    /// the voltage between them. A row without them is what the law of the device gives,
    /// which is how one that does not say how fast it bends is judged.
    fn wiring(&self) -> usize {
        0
    }

    /// Like `eval` with [`Limiting::Off`], but every instance stays in the state that
    /// its memory names, so that the equations are smooth. `new_memory` receives the
    /// state that `x` asks for. Without memory yet, that one counts.
    fn eval_held(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        self.eval(cx, blocks, out)
    }

    /// The moment after `from`, and not after `to`, at which the first instance has
    /// to leave the state it is in; `at` gives every unknown as a function of time.
    /// With `size`, only changes that make the device's output jump count, not those
    /// between two formulas that meet there.
    fn first_jump(
        &self,
        _at: &dyn Fn(Unknown, f64) -> f64,
        _from: f64,
        _to: f64,
        _memory: &[f64],
        _size: Option<Unnoticed<'_>>,
    ) -> Option<f64> {
        None
    }

    /// The first instance whose equations divide by 0 at the solution `x`, and what is wrong
    /// there. Iterations may pass such a point. A solution at one has a value that the device
    /// made up, and nothing in the numbers shows it.
    fn fault(&self, _x: &[f64], _time: f64) -> Option<(usize, &'static str)> {
        None
    }

    /// Constant resistances between private unknowns and other nodes, as (private
    /// unknown, other node, conductance): what remains of the device's
    /// conductance there whatever the voltages.
    fn ties(&self, _tie: &mut dyn FnMut(Unknown, Unknown, f64)) {}

    /// Longest time step to try next, in seconds, given the solution just
    /// accepted, the one before it and the time between them. For devices that
    /// switch abruptly and should not be stepped over; the engine controls
    /// ordinary accuracy by itself.
    fn step_limit(&self, _x: &[f64], _x_before: &[f64], _dt: f64, _memory: &[f64]) -> f64 {
        f64::INFINITY
    }

    /// Longest step from `time` on, at most `dt`, over which nothing happens that
    /// the ends of the step do not show. Only for devices whose equations contain
    /// the time: the engine sees them at the ends of steps only, so a pulse in
    /// between would be lost without a word.
    ///
    /// Within the step the device's own function of time may leave the straight
    /// line between its ends by `part` of the range of values it has shown so
    /// far. That range is kept in `seen`, as least and greatest value of each
    /// instance; it starts out empty (infinity, minus infinity).
    fn look_ahead(&self, _x: &[f64], _time: f64, dt: f64, _part: f64, _seen: &mut [[f64; 2]]) -> f64 {
        dt
    }
    /// Whether [`DeviceBatch::look_ahead`] can ever return less than `dt`.
    fn acts_by_itself(&self) -> bool {
        false
    }
    /// Whether a charge of the device contains the time, so that it may change while every
    /// voltage stays what it is.
    fn moves_charge_by_itself(&self) -> bool {
        false
    }
    /// Whether the batch can store charge or flux in any state.
    fn stores_anything(&self) -> bool {
        true
    }

    /// Whether some capacitance of the batch is the derivative of no charge, such as those that
    /// the first MOSFET models of SPICE give the gate. What flows into them depends on the way.
    /// So `q` is not the charge at `cx.x` then, but what every branch of the device has taken up
    /// from the place [`EvalCx::from`] to `cx.x`, along the straight line between the two, and
    /// `jc` is the derivative of that. At `cx.x == cx.from` the charges are 0, and `jc` has the
    /// capacitances of that point.
    ///
    /// In a transient analysis the place is the last point that was accepted, so that the sum
    /// of all steps is the integral along the way.
    fn counts_along(&self) -> bool {
        false
    }

    /// Noise sources of one instance at the operating point `cx.x`. Noise
    /// analysis solves that point for itself, with nothing to remember, so a
    /// device with a memory takes the state it has there when its memory is empty.
    fn noise(&self, _cx: &EvalCx<'_>, _instance: usize, _out: &mut Vec<NoiseSource>) {}
    /// What a user should know about a source that `noise` leaves out at `cx.x`, although
    /// one would expect it: the end of a sentence that begins with the device's name.
    fn no_noise(&self, _cx: &EvalCx<'_>, _instance: usize) -> Option<&'static str> {
        None
    }

    /// The resistance in ohms, at `cx.x`, of an instance that is a resistor whose value is
    /// an expression. Nothing for any other device, and for a resistor with a number.
    fn resistance(&self, _cx: &EvalCx<'_>, _instance: usize) -> Option<f64> {
        None
    }
    /// From now on the resistance of such an instance is `part` of what its expression gives
    /// and the rest of `ohms`. In the beginning all of it is what the expression gives.
    fn hold_resistance(&mut self, _instance: usize, _ohms: f64, _part: f64) {}

    /// Which local unknowns exchange direct current with one another, and which charge.
    /// What only holds a charge or controls something, like the gate of a transistor,
    /// leaves its node without a steady state that the DC equations could find, and the
    /// engine has to know. About a device that does not say, it concludes nothing.
    fn paths(&self) -> Paths {
        Paths::unknown(self.topology().n_local)
    }
}

#[cfg(test)]
mod tests {
    use super::first_change;

    #[test]
    fn a_change_is_placed_at_the_first_number_that_shows_it() {
        let next = |t: f64| f64::from_bits(t.to_bits() + 1);
        for right in [next(1e-3), 1.1e-3, 0.7, next(0.7), 1.0] {
            assert_eq!(first_change(1e-3, 1.0, |t| t >= right), Some(right));
        }
        assert_eq!(first_change(1e-3, 1.0, |t| t > 1.0), None);
    }
}
