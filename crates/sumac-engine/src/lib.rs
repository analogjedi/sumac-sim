/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Solves circuit equations: operating point, DC sweeps, transient,
//! small-signal and noise analysis.
//!
//! [`Simulator`] owns one circuit. Transient analysis is a dialogue: propose a
//! step, look at it, then commit it or propose a shorter one. That is what makes
//! exact co-simulation with programs that cannot go back in time possible; for
//! plain use, [`Simulator::run_transient`] does it all.

mod ac;
mod cancel;
mod drive;
mod equations;
mod error;
mod follow;
mod history;
mod internals;
mod joined;
mod noise;
mod op;
mod open;
mod pool;
mod reduced;
mod rest;
mod solver;
mod steady;
mod time;
mod tran;

pub use ac::frequencies;
pub use cancel::Cancel;
pub use error::Error;
pub use sumac_device::Unknown;
pub use internals::Internal;
pub use noise::{NoiseOrigin, NoisePoint, NoiseReport};
pub use open::{Remark, Topic};
pub use rest::{Growing, Stability, Verdict};
pub use time::{instant, RESOLUTION};
pub use tran::{Mark, Row};

use drive::Drive;
use equations::Equations;
use sumac_circuit::{Circuit, Device, DeviceId, Kind, NodeId, Options, Sweep, SweepList, SweepScale, SweepTarget};
use sumac_device::{lower, DeviceBuilder, System, UnknownKind};
use sumac_num::C64;
use noise::{Density, Generators, Sum};
use op::Dc;
use open::{held, Open};
use pool::Pool;
use rest::Watch;
use steady::Purpose;
use tran::Stepper;
use std::collections::HashMap;

/// How much work an analysis took.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Transient steps kept, repeated for accuracy, and repeated because
    /// Newton's method failed.
    pub accepted: u64,
    pub rejected: u64,
    pub diverged: u64,
    /// Repeated because a growing mode would have been turned round.
    pub unstable: u64,
    /// Evaluations of all devices with their derivatives, each followed by a
    /// matrix factorisation.
    pub evaluations: u64,
    /// Evaluations without derivatives, to see whether a solution is one.
    pub checks: u64,
    /// Matrices that the steps of a transient analysis factored, and solutions found with
    /// the factors.
    pub factorizations: u64,
    pub solves: u64,
    /// Steps that end with the currents that belong to their end, and those in which some device
    /// has turned.
    pub drawn: u64,
    pub kinks: u64,
    /// Moments at which a node of the circuit changed its voltage in no time, because
    /// nothing that stores charge holds it.
    pub jumps: u64,
    /// Those that no step was short enough for: while it lasted, conduction moved a node
    /// that does store charge, or a voltage the current of a coil.
    pub unheld: u64,
    /// Changes of state that come late by more than a tenth of a tolerance because their
    /// moment could not be found, or because it lies in a jump that cannot be crossed any
    /// faster.
    pub events_not_located: u64,
    /// First steps after a corner that were so much longer than what followed that they may
    /// have passed over something fast.
    pub blind_first_steps: u64,
    /// Solutions of the linear equations that had to be refined until they satisfied
    /// them to rounding.
    pub refined: u64,
    /// Matrices factored once more, with other pivots, because that was not enough.
    pub renewed: u64,
    /// How often it was asked which natural frequencies grow.
    pub questions: u64,
    /// And how often only where a few of them are now that were close to growing.
    pub short_questions: u64,
    /// Transient steps that are shorter only for the sake of an oscillation that no error shows.
    pub limited_steps: u64,
}

/// What a transient analysis should cover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TranSpec {
    /// Suggested interval between points; also limits the step, as in SPICE.
    pub step: f64,
    pub stop: f64,
    /// The longest step. Without it `step` and a fiftieth of the run limit the steps, except for one
    /// after a corner whose currents only a longer one finds.
    pub max_step: Option<f64>,
    /// Start from the initial conditions instead of the operating point.
    pub uic: bool,
}

/// What a point of a DC sweep leaves for the next one. See
/// [`Simulator::dc_point`].
#[derive(Clone, Debug, Default)]
pub struct DcState {
    unknowns: HashMap<String, f64>,
    /// What each device with a memory remembers.
    memory: HashMap<String, Vec<f64>>,
}

/// What every analysis needs.
pub(crate) struct Core {
    eq: Equations,
    opt: Options,
    drive: Drive,
    pool: Pool,
    stats: Stats,
    cancel: Cancel,
    /// What the user should know about the analysis.
    warnings: Vec<String>,
    remarks: Vec<Remark>,
    /// States that cannot stand.
    notes: Vec<String>,
}

impl Core {
    /// A node has not kept its charge while a jump was crossed at time `t`, or a coil its flux,
    /// but has moved by so many tolerances.
    fn tell_let_go(&mut self, let_go: Option<(Unknown, f64)>, t: f64) {
        let Some((u, by)) = let_go else { return };
        self.stats.unheld += 1;
        if self.stats.unheld == 1 {
            let node = solver::describe(&self.eq.sys, u);
            let what = if self.eq.sys.kind(u) == UnknownKind::Current { "flux" } else { "charge" };
            self.warnings.push(format!(
                "{node} moves by {by:.3} tolerances while the jump at t = {t:e} s lasts: its {what} is not held there (further ones are counted, not reported)"
            ));
        }
    }
}

pub struct Simulator {
    circuit: Circuit,
    core: Core,
    dc: Dc,
    /// What the DC equations do not say.
    open: Open,
    /// Last DC solution.
    x: Vec<f64>,
    solved: bool,
    stepper: Option<Stepper>,
    stop: f64,
    /// Asks what grows during a transient analysis.
    watch: Option<Box<Watch>>,
}

impl Simulator {
    pub fn new(circuit: Circuit, builders: &[&dyn DeviceBuilder]) -> Result<Simulator, Error> {
        for (what, list) in [(".ic", &circuit.ics), (".nodeset", &circuit.nodesets)] {
            if let Some(&(node, v)) = list.iter().find(|p| p.0 == 0 || p.0 as usize >= circuit.node_count() || !p.1.is_finite()) {
                let name = if (node as usize) < circuit.node_count() { circuit.node_name(node) } else { "?" };
                return Err(Error::Request(format!("{what} cannot set node {node} ('{name}') to {v} V")));
            }
        }
        let names = circuit.devices.iter().map(|d| d.name.clone()).collect();
        let mut sys = lower(&circuit, builders)?;
        let mut open = Open::close(&mut sys, &circuit);
        let eq = Equations::new(sys, names, &circuit.options);
        let laws = open.usual_laws(&eq.sys, &circuit);
        let opt = circuit.options.clone();
        let threads = match opt.threads {
            0 => eq.useful_threads().min(fast_cores()),
            n => n,
        };
        Ok(Simulator {
            dc: Dc::with(&eq, laws),
            open,
            x: vec![0.0; eq.len()],
            solved: false,
            stepper: None,
            watch: None,
            stop: 0.0,
            circuit,
            core: Core {
                drive: Drive::new(&eq.sys),
                pool: Pool::new(threads),
                stats: Stats::default(),
                cancel: Cancel::new(),
                warnings: Vec::new(),
                remarks: Vec::new(),
                notes: Vec::new(),
                opt,
                eq,
            },
        })
    }

    /// Let `cancel` stop whatever this simulator does. A cancelled step leaves
    /// the committed time and solution as they were.
    pub fn set_cancel(&mut self, cancel: Cancel) {
        self.core.cancel = cancel;
    }

    /// Work done so far by all analyses.
    pub fn stats(&self) -> Stats {
        self.core.stats
    }
    /// What the user should know about the present transient analysis: initial
    /// conditions that contradict each other, and the first jump. About any analysis: that
    /// it starts from a state that is not steady. A noise analysis adds what makes no noise
    /// although one would expect it to, and whether its sums may be wrong.
    pub fn warnings(&self) -> &[String] {
        &self.core.warnings
    }
    /// What the last operating point or transient analysis has to say about states that satisfy
    /// all equations and that the circuit leaves all the same, as an oscillator does.
    pub fn notes(&self) -> &[String] {
        &self.core.notes
    }
    /// Threads in use.
    pub fn threads(&self) -> usize {
        self.core.pool.threads()
    }

    pub fn circuit(&self) -> &Circuit {
        &self.circuit
    }
    /// The equations being solved: names and kinds of all unknowns.
    pub fn system(&self) -> &System {
        &self.core.eq.sys
    }
    /// The unknown that holds a device's current, if it has one.
    pub fn branch(&self, dev: DeviceId) -> Option<Unknown> {
        self.core.eq.sys.branch.get(&dev).copied()
    }

    /// Find the operating point. Returns the value of every unknown.
    pub fn op(&mut self) -> Result<&[f64], Error> {
        self.solve_dc(Purpose::Rest)?;
        self.look_at_the_operating_point(false)?;
        Ok(&self.x)
    }

    /// The last DC solution: of an operating point, of the present point of a
    /// sweep, or the one around which a small-signal analysis was made.
    pub fn solution(&self) -> &[f64] {
        &self.x
    }

    /// Returns whether the solution is no steady state but the start of a movement.
    fn solve_dc(&mut self, purpose: Purpose) -> Result<bool, Error> {
        // Those of the point before say nothing about this one, nor if there is none.
        self.core.notes.clear();
        let mut b = vec![0.0; self.core.eq.len()];
        // Only a transient analysis holds initial conditions, and it starts
        // from the waveforms: a DC value given beside them does not apply.
        let hold_ics = purpose == Purpose::Transient;
        if hold_ics {
            self.core.drive.at(0.0, &mut b);
        } else {
            self.core.drive.dc(&mut b);
        }
        if purpose == Purpose::SmallSignals {
            self.core.warnings.clear();
        }
        let hold = if hold_ics { &self.circuit.ics[..] } else { &[] };
        let mut other = self.solver_for(hold)?;
        let dc = other.as_mut().unwrap_or(&mut self.dc);
        let mut x = std::mem::take(&mut self.x);
        let guess = if self.solved { &[][..] } else { &self.circuit.nodesets };
        let r = steady::may_rest(&self.core, &self.circuit, dc, purpose);
        let mut r = r.and_then(|()| dc.solve(&mut self.core, &b, guess, hold, &mut x, self.solved));
        if let Some(conductances) = dc.misplaced(&self.core.eq, &r) {
            r = self.open.laws(&self.core.eq.sys, &self.circuit, &held(hold), &conductances).and_then(|laws| {
                dc.place(&self.core.eq, laws);
                dc.solve(&mut self.core, &b, guess, hold, &mut x, self.solved || r.is_ok())
            });
        }
        let r = r.and_then(|()| steady::settle(&mut self.core, &self.circuit, &self.open, dc, purpose, &mut b, &mut x));
        self.x = x;
        self.solved = r.is_ok();
        if r.is_err() {
            self.x.fill(0.0);
        }
        let moves = r?;
        if let Some(remark) = other.as_ref().unwrap_or(&self.dc).remark(&self.core.eq) {
            remark.join(&mut self.core.remarks);
        }
        for &(node, v) in hold {
            let got = self.x[node as usize];
            if (got - v).abs() > 1e-3 * v.abs() + 1e-5 {
                let name = self.circuit.node_name(node);
                return Err(Error::Request(format!("cannot hold v({name}) at {v} V: the circuit fixes it at {got} V")));
            }
        }
        Ok(moves)
    }

    /// Solve at every combination of swept values, the first sweep varying
    /// fastest. `each` receives the swept values and the solution.
    ///
    /// Each run of the first sweep is a curve of its own: it starts like an
    /// operating point, and from there on the circuit remembers the point
    /// before, such as which way its switches were thrown. ngspice does so for
    /// voltage-controlled switches with a positive hysteresis; its other
    /// switches begin a curve with the end of the curve before as their past.
    pub fn dc_sweep(&mut self, sweeps: &[Sweep], mut each: impl FnMut(&[f64], &[f64])) -> Result<(), Error> {
        self.dc_sweep_with(sweeps, |sim, at| each(at, &sim.x))
    }

    /// Like [`Simulator::dc_sweep`], but `each` receives the simulator itself, to
    /// ask for more than the solution, which [`Simulator::solution`] holds.
    pub fn dc_sweep_with(
        &mut self,
        sweeps: &[Sweep],
        mut each: impl FnMut(&Simulator, &[f64]),
    ) -> Result<(), Error> {
        let mut grid = Vec::new();
        for s in sweeps {
            let dev = self.swept(s.target)?;
            let count = (s.stop - s.start) / s.step;
            if !(count >= 0.0) || count > 1e8 {
                return Err(Error::Request(format!("cannot sweep from {} to {} in steps of {}", s.start, s.stop, s.step)));
            }
            grid.push((dev, (count + 1e-6).floor() as usize + 1, move |k: usize| s.start + k as f64 * s.step));
        }
        self.walk(&grid, &mut each)
    }

    /// Like [`Simulator::dc_sweep_with`], over values that need not be evenly spaced.
    pub fn dc_lists_with(
        &mut self,
        sweeps: &[SweepList],
        mut each: impl FnMut(&Simulator, &[f64]),
    ) -> Result<(), Error> {
        let mut grid = Vec::new();
        for s in sweeps {
            grid.push((self.swept(s.target)?, s.values.len(), move |k: usize| s.values[k]));
        }
        self.walk(&grid, &mut each)
    }

    /// The source that a sweep moves.
    fn swept(&self, target: SweepTarget) -> Result<DeviceId, Error> {
        let SweepTarget::Source(dev) = target else {
            return Err(Error::Request("temperature sweeps need the circuit to be rebuilt at each point".into()));
        };
        if self.core.drive.rows(dev).is_none() {
            let name = &self.circuit.devices[dev as usize].name;
            return Err(Error::Request(format!("'{name}' is not an independent source")));
        }
        Ok(dev)
    }

    /// Goes through a grid of sources, each with the number of its values and the values.
    fn walk(
        &mut self,
        grid: &[(DeviceId, usize, impl Fn(usize) -> f64)],
        each: &mut dyn FnMut(&Simulator, &[f64]),
    ) -> Result<(), Error> {
        let total: usize = grid.iter().map(|g| g.1).product();
        let mut at = vec![0.0; grid.len()];
        let mut result = Ok(());
        for k in 0..total {
            if k % grid.first().map_or(1, |g| g.1) == 0 {
                self.forget();
            }
            let mut rest = k;
            for (v, (dev, n, value)) in at.iter_mut().zip(grid) {
                *v = value(rest % n);
                rest /= n;
                self.core.drive.sweep(&self.circuit, *dev, Some(*v))?;
            }
            result = self.solve_and_remember();
            if result.is_err() {
                break;
            }
            each(self, &at);
        }
        self.forget();
        for &(dev, ..) in grid {
            self.core.drive.sweep(&self.circuit, dev, None)?;
        }
        result
    }

    fn solve_and_remember(&mut self) -> Result<(), Error> {
        self.solve_dc(Purpose::Rest)?;
        let v = &mut self.dc.values;
        v.memory.copy_from_slice(&v.new_memory);
        Ok(())
    }

    /// The next DC solution is found as if it were the first.
    fn forget(&mut self) {
        self.dc.values.memory.fill(0.0);
        self.solved = false;
    }

    /// One point of a sweep that also changes the circuit itself, as a
    /// temperature does. `before` is the state at the point before, which may
    /// come from another simulator of the same circuit; without it, the point is
    /// the first of a curve. Returns the solution and the state to go on from.
    pub fn dc_point(&mut self, sources: &[(DeviceId, f64)], before: Option<&DcState>) -> Result<(&[f64], DcState), Error> {
        self.forget();
        if let Some(state) = before {
            self.resume(state);
        }
        for &(dev, value) in sources {
            self.core.drive.sweep(&self.circuit, dev, Some(value))?;
        }
        let result = self.solve_and_remember();
        for &(dev, _) in sources {
            self.core.drive.sweep(&self.circuit, dev, None)?;
        }
        let state = self.dc_state();
        self.dc.values.memory.fill(0.0);
        result?;
        Ok((&self.x, state))
    }

    /// Everything by name: another temperature may select other models and with
    /// them another order of the unknowns.
    fn dc_state(&self) -> DcState {
        let sys = &self.core.eq.sys;
        let unknowns = (0..sys.len()).map(|u| (sys.name(u as Unknown).to_string(), self.x[u])).collect();
        let name = |dev: DeviceId| self.circuit.devices[dev as usize].name.clone();
        let memory = self.core.eq.memories().map(|(dev, places)| {
            (name(dev), places.map(|k| self.dc.values.memory[k]).collect())
        });
        DcState { unknowns, memory: memory.collect() }
    }

    fn resume(&mut self, state: &DcState) {
        let sys = &self.core.eq.sys;
        for u in 1..sys.len() {
            if let Some(&x) = state.unknowns.get(sys.name(u as Unknown)) {
                self.x[u] = x;
            }
        }
        for (dev, places) in self.core.eq.memories() {
            if let Some(kept) = state.memory.get(&self.circuit.devices[dev as usize].name) {
                places.zip(kept).for_each(|(k, &v)| self.dc.values.memory[k] = v);
            }
        }
        self.solved = true;
    }

    /// Small-signal response at each frequency, around an operating point that is
    /// solved for this analysis. Whatever ran before has no influence on it: a
    /// switch whose control lies inside its hysteresis band is as `on` or `off`
    /// in the netlist say.
    pub fn ac(
        &mut self,
        scale: SweepScale,
        points: usize,
        start: f64,
        stop: f64,
        mut each: impl FnMut(f64, &[C64]),
    ) -> Result<(), Error> {
        let list = frequencies(scale, points, start, stop)?;
        self.solve_dc(Purpose::SmallSignals)?;
        self.look_at_the_operating_point(true)?;
        let n = self.core.eq.len();
        let (mut re, mut im, mut x) = (vec![0.0; n], vec![0.0; n], vec![C64::ZERO; n]);
        self.core.drive.dc(&mut re);
        let mut s = ac::SmallSignal::new(&mut self.core, &self.x, &re, self.dc.laws.as_ref());
        self.core.drive.ac(&mut re, &mut im);
        for f in list {
            self.core.cancel.check()?;
            s.set_frequency(&self.core.eq, f)?;
            s.respond(&self.core.eq, &re, &im, &mut x, &mut self.core.stats)?;
            each(f, &x);
        }
        Ok(())
    }

    /// Noise of the voltage `output.0 - output.1`, also referred to the
    /// independent source `input`. `each` receives every frequency of the sweep.
    /// The report has the sums from `start` to `stop`, whatever the steps are. The
    /// operating point is the one [`Simulator::ac`] uses.
    #[allow(clippy::too_many_arguments)]
    pub fn noise(
        &mut self,
        output: (NodeId, NodeId),
        input: DeviceId,
        scale: SweepScale,
        points: usize,
        start: f64,
        stop: f64,
        mut each: impl FnMut(NoisePoint<'_>),
    ) -> Result<NoiseReport, Error> {
        let list = frequencies(scale, points, start, stop)?;
        if start == 0.0 {
            return Err(Error::Request("noise analysis must start above 0 Hz, where flicker noise is infinite".into()));
        }
        let Some(rows) = self.core.drive.rows(input).map(<[_]>::to_vec) else {
            let name = &self.circuit.devices[input as usize].name;
            return Err(Error::Request(format!("'{name}' is not an independent source")));
        };
        self.solve_dc(Purpose::SmallSignals)?;
        self.accepts_noise_input(input)?;
        self.look_at_the_operating_point(true)?;
        let n = self.core.eq.len();
        let (mut b, mut y) = (vec![0.0; n], vec![C64::ZERO; n]);
        self.core.drive.dc(&mut b);
        let mut s = ac::SmallSignal::new(&mut self.core, &self.x, &b, self.dc.laws.as_ref());
        let sources = Generators::new(&self.core, &self.x)?;
        if let Some(note) = sources.note.as_ref().filter(|n| !self.core.warnings.contains(n)) {
            self.core.warnings.push(note.clone());
        }
        let mut ask = |f: f64| {
            self.core.cancel.check()?;
            s.set_frequency(&self.core.eq, f)?;
            s.influence(&self.core.eq, output, &mut y, &mut self.core.stats)?;
            let mut parts = vec![0.0; sources.origins.len()];
            sources.parts(&y, s.common(), f, &mut parts);
            if let Some(k) = parts.iter().position(|p| !p.is_finite()) {
                let device = &self.circuit.devices[sources.origins[k].device as usize].name;
                return Err(Error::NotFinite {
                    unknown: solver::describe(&self.core.eq.sys, output.0),
                    device: Some(format!("the noise of {device}")),
                });
            }
            let gain = s.gain(&rows, &y);
            Ok(Density { f, output: parts.iter().sum(), gain, parts })
        };
        let report = NoiseReport { parts: vec![0.0; sources.origins.len()], ..Default::default() };
        let mut sum = Sum { report, ask: &mut ask, spare: 10_000, short: false };
        // The steps of the sweep need not end at `stop`, but the sums do.
        let steps = list.len();
        let rest = (list[steps - 1] < stop * (1.0 - 1e-9)).then_some(stop);
        let mut known: Vec<Density> = Vec::with_capacity(5);
        for (k, f) in list.into_iter().chain(rest).enumerate() {
            let at = (sum.ask)(f)?;
            if k < steps {
                each(NoisePoint { frequency: f, output: at.output, gain: at.gain, parts: &at.parts });
            }
            known.push(at);
            if let [a, b, c, d, e] = &known[..] {
                sum.collect([a, b, c, d, e])?;
                known.drain(..4);
            }
        }
        for two in known.windows(2) {
            sum.collect_between(&two[0], &two[1])?;
        }
        let Sum { mut report, short, .. } = sum;
        let message = "more resonances than could be followed: the totals may be wrong, unless the sweep gets more points";
        if short && !self.core.warnings.iter().any(|w| w == message) {
            self.core.warnings.push(message.into());
        }
        report.output = report.parts.iter().sum();
        report.origins = sources.origins;
        Ok(report)
    }

    /// Prepare a transient analysis and stop at time 0.
    pub fn start_transient(&mut self, spec: &TranSpec) -> Result<(), Error> {
        let ok = |v: f64| v > 0.0 && v.is_finite();
        if !ok(spec.step) || !ok(spec.stop) || !spec.max_step.is_none_or(ok) {
            return Err(Error::Request("transient analysis needs positive step and stop times".into()));
        }
        self.stepper = None;
        self.watch = None;
        self.core.warnings.clear();
        self.core.notes.clear();
        // The first of these in a run is reported.
        let stats = &mut self.core.stats;
        (stats.jumps, stats.unheld) = (0, 0);
        (stats.events_not_located, stats.blind_first_steps) = (0, 0);
        self.core.drive.settle();
        let mut q_shift = Vec::new();
        let mut moves = false;
        if spec.uic {
            if let Some(e) = &self.open.refused {
                return Err(e.clone());
            }
            self.x.fill(0.0);
            self.solved = false;
            for &(node, v) in &self.circuit.ics {
                self.x[node as usize] = v;
            }
            for &(i, v) in &self.core.eq.sys.inductor_ics {
                self.x[i as usize] = v;
            }
            for &(p, n, v, c) in &self.core.eq.sys.capacitor_ics {
                // Charge the capacitor as asked, whatever its nodes say.
                let q = c * (v - (self.x[p as usize] - self.x[n as usize]));
                q_shift.extend([(p, q), (n, -q)]);
            }
            let wrong = (1..self.x.len()).find(|&u| !self.x[u].is_finite());
            if let Some(u) = wrong.or(q_shift.iter().find(|q| !q.1.is_finite()).map(|q| q.0 as usize)) {
                let name = solver::describe(&self.core.eq.sys, u as Unknown);
                return Err(Error::Request(format!("an initial condition at {name} is not a finite number")));
            }
            // Nobody can give initial values for nodes inside devices. Zero
            // would forward bias every well at a supply.
            let Core { eq, opt, drive, pool, .. } = &mut self.core;
            let mut b = vec![0.0; eq.len()];
            drive.at(0.0, &mut b);
            eq.settle_inside(&mut self.x, &b, &mut self.dc.values, opt.gmin, pool);
        } else {
            moves = self.solve_dc(Purpose::Transient).map_err(|e| match e {
                Error::NoConvergence { unknowns, .. } => Error::NoStart { unknowns },
                other => other,
            })?;
        }
        let max_step = spec.max_step.unwrap_or_else(|| spec.step.min(spec.stop / 50.0));
        let rates = if moves { steady::begin_moving(&mut self.core, max_step, &mut self.x) } else { None };
        self.stop = spec.stop;
        let mut s = Stepper::new(&mut self.core, &self.x, &q_shift, spec.step, spec.stop, max_step)?;
        if spec.max_step.is_none() {
            s.may_be_longer();
        }
        // What was given need not be a state of the circuit.
        if let Some(rates) = rates {
            s.moves_already(&rates);
        } else if spec.uic || moves || !self.circuit.ics.is_empty() {
            let moved = s.begin(&mut self.core)?;
            if spec.uic {
                self.core.warnings.extend(self.contradiction(s.committed(), &moved));
            }
        }
        if self.core.opt.stability > 0 {
            let mut watch = Box::new(Watch::new(&self.core, self.circuit.node_count(), spec.stop));
            let rests = !spec.uic && !moves && self.circuit.ics.is_empty();
            if let Err(e) = watch.start(&mut self.core, &mut s, rests) {
                // Begin again from nothing: from this solution one would come out that differs in
                // its last digits.
                self.x.fill(0.0);
                self.solved = false;
                return Err(e);
            }
            self.watch = Some(watch);
        }
        self.stepper = Some(s);
        Ok(())
    }

    /// Whether the state `x` just after time 0 keeps the initial conditions, and if not,
    /// who is to blame. `moved`: see [`Stepper::begin`].
    fn contradiction(&self, x: &[f64], moved: &[f64]) -> Option<String> {
        let opt = &self.core.opt;
        let kept = |v: f64, given: f64, least: f64| (v - given).abs() <= 10.0 * (opt.reltol * v.abs().max(given.abs()) + least);
        let across = |of: &[f64], d: &Device| of[d.nodes[0] as usize] - of[d.nodes[1] as usize];
        let mut lost: Vec<String> = Vec::new();
        for &(node, v) in &self.circuit.ics {
            if !kept(x[node as usize], v, opt.vntol) {
                lost.push(format!("v({}) = {v} V", self.circuit.node_name(node)));
            }
        }
        // Largest charge and flux that a source has had to change.
        let (mut charge, mut flux) = (0.0f64, 0.0f64);
        for (dev, d) in (0..).zip(&self.circuit.devices) {
            let Some(given) = d.params.get("ic") else { continue };
            match d.kind {
                Kind::Capacitor if !kept(across(x, d), given, opt.vntol) => {
                    lost.push(format!("{} with {given} V", d.name));
                    let c = self.core.eq.sys.capacitor_ics.iter().filter(|c| (c.0, c.1) == (d.nodes[0], d.nodes[1])).map(|c| c.3);
                    charge = charge.max(c.fold(0.0, f64::max) * (across(x, d) - given).abs());
                }
                Kind::Inductor => {
                    let Some(i) = self.branch(dev) else { continue };
                    if !kept(x[i as usize], given, opt.abstol) {
                        lost.push(format!("{} with {given} A", d.name));
                        flux = flux.max(across(moved, d).abs());
                    }
                }
                _ => {}
            }
        }
        if lost.is_empty() {
            return None;
        }
        let much = |v: f64, all: f64| all > 0.0 && v.abs() > 1e-3 * all;
        let mut winners = Vec::new();
        for (dev, d) in (0..).zip(&self.circuit.devices) {
            let through = self.branch(dev).filter(|_| d.kind != Kind::Inductor).map_or(0.0, |i| moved[i as usize]);
            if much(through, charge) || d.kind == Kind::ISource && much(across(moved, d), flux) {
                winners.push(d.name.as_str());
            }
        }
        let by = if winners.is_empty() { "the rest of the circuit".into() } else { winners.join(", ") };
        Some(format!("initial conditions contradict {by} and are not kept: {}", lost.join(", ")))
    }

    fn stepper(&self) -> &Stepper {
        self.stepper.as_ref().expect("no transient analysis has been started")
    }

    /// Committed time of the transient analysis.
    pub fn time(&self) -> f64 {
        self.stepper().time
    }
    /// All unknowns at the committed time.
    pub fn committed(&self) -> &[f64] {
        self.stepper().committed()
    }
    /// Keep the rows of the run from here on, see [`Simulator::take_rows`]. The first one is the
    /// committed point. Every row has all unknowns, but only the `wanted` ones, those that will be
    /// written down, are a reason for more rows than points.
    pub fn keep_rows(&mut self, wanted: &[Unknown]) {
        self.stepper.as_mut().expect("no transient analysis has been started").keep_rows(wanted);
    }
    /// What there is to be written down of the run and has not been handed out yet, for whoever
    /// draws straight lines between the rows. That is every committed point, another row just
    /// after it where something jumps, and more between two of them where the lines would miss
    /// the charge that a source has delivered: the [`Mark`] of a row says which. The last point is
    /// held back, as the step after it may still have a say in its currents.
    pub fn take_rows(&mut self) -> Vec<Row> {
        self.stepper.as_mut().expect("no transient analysis has been started").take_rows()
    }
    /// What is held back, for a run that ends here. If it goes on, [`Simulator::take_rows`] will
    /// have it.
    pub fn last_rows(&self) -> Vec<Row> {
        self.stepper().last_rows(&self.core)
    }
    /// End of the proposed step and all unknowns there.
    pub fn proposed(&self) -> Option<(f64, &[f64])> {
        self.stepper().proposed()
    }
    /// An unknown at time `t` within the proposed step.
    pub fn interpolate(&self, u: Unknown, t: f64) -> f64 {
        self.stepper().interpolate(u, t)
    }
    /// Solve one step that ends at `limit` or earlier, without committing it.
    /// Replaces an earlier proposal. Returns the time it reaches. A limit in the
    /// present [`instant`] is reached as the circuit is now.
    pub fn propose(&mut self, limit: f64) -> Result<f64, Error> {
        let s = self.stepper.as_mut().expect("no transient analysis has been started");
        if !(limit > s.time) {
            return Err(Error::Request(format!("cannot step from {} back to {limit}", s.time)));
        }
        if let Some(w) = &mut self.watch {
            // Only if this was stopped when the last step was committed.
            w.look(&mut self.core, s)?;
        }
        let before = self.core.stats;
        let end = s.propose(&mut self.core, limit);
        if let Some(w) = &mut self.watch {
            w.proposed(&before, &self.core.stats);
        }
        end
    }
    /// Accept the proposed step. Set `corner` if something outside the circuit
    /// changes abruptly at this time.
    pub fn commit(&mut self, corner: bool) {
        let s = self.stepper.as_mut().expect("no transient analysis has been started");
        s.commit(&mut self.core, corner);
        if let Some(w) = &mut self.watch {
            w.committed(&mut self.core, s);
        }
    }
    /// The unknown that keeps the steps short, as `v(out)` or `i(l1)`, if the last step was one
    /// whose error tells.
    pub fn hardest_to_follow(&self) -> Option<String> {
        let eq = &self.core.eq;
        self.stepper().hardest(eq, &self.core.opt).map(|u| solver::describe(&eq.sys, u))
    }
    /// Whether the next step starts afresh, without using what was before.
    pub fn starts_afresh(&self) -> bool {
        self.stepper().starts_afresh()
    }
    /// Let an external source move to `value` within `ramp` seconds, starting at
    /// the committed time.
    pub fn set_external(&mut self, dev: DeviceId, value: f64, ramp: f64) -> Result<(), Error> {
        let t = self.stepper.as_ref().map_or(0.0, |s| s.time);
        self.core.drive.set(&self.circuit, dev, value, t, ramp)?;
        if let Some(s) = &mut self.stepper {
            s.restart(&self.core.drive);
        }
        Ok(())
    }

    /// Like [`Simulator::set_external`] for several sources that change at the
    /// same moment, each given as (source, value, ramp). The next step is
    /// shortened for the corner once, not once per source. It starts afresh even
    /// if nothing changes: a caller may know that the last points mislead.
    pub fn set_externals(&mut self, changes: &[(DeviceId, f64, f64)]) -> Result<(), Error> {
        let t = self.stepper.as_ref().map_or(0.0, |s| s.time);
        for &(dev, value, ramp) in changes {
            self.core.drive.set(&self.circuit, dev, value, t, ramp)?;
        }
        if let Some(s) = &mut self.stepper {
            s.restart(&self.core.drive);
        }
        Ok(())
    }

    /// Value of an external source for DC analyses and at the start of the next
    /// transient analysis. Ends the present one.
    pub fn preset_external(&mut self, dev: DeviceId, value: f64) -> Result<(), Error> {
        self.stepper = None;
        self.core.drive.preset(&self.circuit, dev, value)
    }

    /// Run a whole transient analysis. `each` receives every committed time,
    /// starting with 0, and all unknowns.
    pub fn run_transient(&mut self, spec: &TranSpec, mut each: impl FnMut(f64, &[f64])) -> Result<(), Error> {
        self.start_transient(spec)?;
        each(0.0, self.committed());
        while self.time() < self.stop {
            self.propose(self.stop)?;
            self.commit(false);
            each(self.time(), self.committed());
        }
        Ok(())
    }
}

/// Processor cores worth using for numerical work.
fn fast_cores() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get()).min(8)
}
