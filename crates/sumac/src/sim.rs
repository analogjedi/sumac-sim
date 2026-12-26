/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Stepping a simulation by hand.

use crate::design::{control, device};
use crate::signals::{find, signal};
use crate::{builders, Cancel, Design, Error, Signal, TranSpec};
use sumac_circuit::{Circuit, DeviceId, Kind, Source, Wave};
use sumac_device::Unknown;
use sumac_engine::Simulator;
use sumac_num::math::usual_rounding;

/// One circuit being simulated step by step.
///
/// Signals are numbered like the unknowns of the equations: 0 is ground, then
/// the circuit's nodes, then internal nodes and branch currents.
pub struct Simulation {
    /// As it will be at the next start.
    circuit: Circuit,
    sim: Simulator,
    signals: Vec<Signal>,
    /// Operating point, present after [`Simulation::op`].
    op: Option<Vec<f64>>,
    stop: Option<f64>,
    cancel: Cancel,
}

impl Design {
    pub fn simulation(&self) -> Result<Simulation, Error> {
        let mut circuit = self.circuit()?;
        crate::session::tell_not_run(self, &mut circuit.warnings);
        let sim = Simulator::new(circuit.clone(), &builders());
        let sim = sim.map_err(|e| Error::from(e).after(&circuit.warnings))?;
        circuit.warnings.extend_from_slice(&sim.system().warnings);
        let sys = sim.system();
        let signals = (0..sys.len() as Unknown).map(|u| signal(sys, u)).collect();
        Ok(Simulation { circuit, sim, signals, op: None, stop: None, cancel: Cancel::new() })
    }
}

fn not_started() -> Error {
    Error::state("no transient analysis has been started")
}

impl Simulation {
    pub fn signals(&self) -> &[Signal] {
        &self.signals
    }
    pub fn signal_index(&self, name: &str) -> Result<usize, Error> {
        find(self.signals.iter().map(|s| s.name.as_str()), name)
            .ok_or_else(|| Error::argument(format!("there is no signal '{name}'")))
    }
    /// The circuit as it will be at the next start.
    pub fn circuit(&self) -> &Circuit {
        &self.circuit
    }
    /// About the circuit, and about the transient analysis so far.
    pub fn warnings(&self) -> Vec<String> {
        let doubtful = self.sim.remarks().iter().filter(|r| r.is_warning()).map(|r| r.to_string());
        [&self.circuit.warnings[..], self.sim.warnings()].concat().into_iter().chain(doubtful).collect()
    }

    /// What may be good to know about them and is no reason to worry.
    pub fn remarks(&self) -> impl Iterator<Item = &sumac_engine::Remark> {
        self.sim.remarks().iter().filter(|r| !r.is_warning())
    }

    /// What there is to say about states that the circuit does not stay in: see
    /// [`sumac_engine::Simulator::notes`].
    pub fn notes(&self) -> &[String] {
        self.sim.notes()
    }
    /// Which natural frequencies grow at the committed point, or at the operating point, which is
    /// solved if nothing has been: see [`sumac_engine::Simulator::stability`].
    pub fn stability(&mut self) -> Result<sumac_engine::Stability, Error> {
        if self.op.is_none() && self.stop.is_none() {
            self.op()?;
        }
        Ok(self.sim.stability()?)
    }

    /// Work done since the last start or operating point.
    pub fn stats(&self) -> sumac_engine::Stats {
        self.sim.stats()
    }

    /// Let `cancel` stop an operating point, a start or a proposal. Committed
    /// time and values stay as they were, and stepping may go on after the request
    /// has been taken back.
    pub fn set_cancel(&mut self, cancel: Cancel) {
        self.cancel = cancel.clone();
        self.sim.set_cancel(cancel);
    }

    fn rebuild(&mut self) -> Result<(), Error> {
        usual_rounding().map_err(Error::unsupported)?;
        self.sim = Simulator::new(self.circuit.clone(), &builders())?;
        self.sim.set_cancel(self.cancel.clone());
        Ok(())
    }

    /// Solve the operating point; [`Simulation::values`] then holds it. Ends a
    /// transient analysis.
    pub fn op(&mut self) -> Result<&[f64], Error> {
        (self.op, self.stop) = (None, None);
        self.rebuild()?;
        self.op = Some(self.sim.op()?.to_vec());
        Ok(self.op.as_deref().expect("just set"))
    }

    /// Start a transient analysis at time 0. Starting again begins afresh.
    pub fn start(&mut self, spec: &TranSpec) -> Result<(), Error> {
        (self.op, self.stop) = (None, None);
        self.rebuild()?;
        self.sim.start_transient(spec)?;
        self.stop = Some(spec.stop);
        Ok(())
    }

    fn running(&self) -> Result<f64, Error> {
        self.stop.ok_or_else(not_started)
    }

    /// The committed time.
    pub fn time(&self) -> Result<f64, Error> {
        self.running()?;
        Ok(self.sim.time())
    }
    /// All signals at the committed time, or at the operating point.
    pub fn values(&self) -> Result<&[f64], Error> {
        match (&self.op, self.stop) {
            (Some(x), _) => Ok(x),
            (None, Some(_)) => Ok(self.sim.committed()),
            (None, None) => Err(Error::state("nothing has been solved yet")),
        }
    }
    pub fn value(&self, signal: usize) -> Result<f64, Error> {
        self.values()?.get(signal).copied().ok_or_else(|| self.no_signal(signal))
    }
    fn no_signal(&self, k: usize) -> Error {
        Error::argument(format!("there is no signal number {k}; there are {}", self.signals.len()))
    }

    /// Solve a step that ends at `limit` or earlier without committing it, and
    /// return where it ends. It never goes past the stop time.
    pub fn propose(&mut self, limit: f64) -> Result<f64, Error> {
        let stop = self.running()?;
        if self.sim.time() >= stop {
            return Err(Error::state(format!("the analysis has reached its stop time, {stop:e} s")));
        }
        // `min` below would quietly turn it into the stop time.
        if limit.is_nan() {
            return Err(Error::argument("the time limit of a step is not a number"));
        }
        // The caller may have loaded another library since the last step.
        usual_rounding().map_err(Error::unsupported)?;
        Ok(self.sim.propose(limit.min(stop))?)
    }
    /// End of the proposed step and all signals there.
    pub fn proposed(&self) -> Result<(f64, &[f64]), Error> {
        self.running()?;
        self.sim.proposed().ok_or_else(|| Error::state("no step is proposed"))
    }
    /// A signal at time `t` between the committed time and the proposed one.
    pub fn interpolate(&self, signal: usize, t: f64) -> Result<f64, Error> {
        let (end, x) = self.proposed()?;
        if signal >= x.len() {
            return Err(self.no_signal(signal));
        }
        let now = self.sim.time();
        if !(t >= now && t <= end) {
            return Err(Error::argument(format!("time {t:e} is outside the proposed step {now:e} to {end:e}")));
        }
        Ok(self.sim.interpolate(signal as Unknown, t))
    }
    /// Make the proposed step final. Set `corner` if something outside the
    /// circuit changes abruptly at its end.
    pub fn commit(&mut self, corner: bool) -> Result<(), Error> {
        self.proposed()?;
        usual_rounding().map_err(Error::unsupported)?;
        self.sim.commit(corner);
        Ok(())
    }

    fn source(&self, name: &str) -> Result<DeviceId, Error> {
        let id = device(&self.circuit, name)?;
        if !matches!(self.circuit.devices[id as usize].kind, Kind::VSource | Kind::ISource) {
            return Err(Error::argument(format!("'{name}' is not an independent source")));
        }
        Ok(id)
    }

    /// Take control of an independent source, which then holds `initial` (or its
    /// DC value) until [`Simulation::set`] changes it. Only before [`start`] or
    /// after it, not during a transient analysis.
    ///
    /// [`start`]: Simulation::start
    pub fn control(&mut self, name: &str, initial: Option<f64>) -> Result<(), Error> {
        if self.stop.is_some_and(|stop| self.sim.time() < stop) {
            return Err(Error::state(format!("take control of '{name}' before the transient analysis starts")));
        }
        let id = self.source(name)?;
        control(&mut self.circuit, id, initial)?;
        (self.op, self.stop) = (None, None);
        Ok(())
    }

    /// Move a controlled source to `value` along a ramp of `ramp` seconds that
    /// starts at the committed time. Discards a proposed step. Before a
    /// transient analysis, `value` is where the source starts at the next
    /// operating point or start, and `ramp` is unused.
    pub fn set(&mut self, name: &str, value: f64, ramp: f64) -> Result<(), Error> {
        self.set_all(&[(name, value, ramp)])
    }
    /// Like [`Simulation::set`] for several sources that change at the same
    /// moment, each given as (name, value, ramp). If one of them is refused, none
    /// changes.
    pub fn set_all(&mut self, changes: &[(&str, f64, f64)]) -> Result<(), Error> {
        let mut found: Vec<(DeviceId, f64, f64)> = Vec::with_capacity(changes.len());
        for &(name, value, ramp) in changes {
            let id = self.source(name)?;
            if found.iter().any(|&(other, ..)| other == id) {
                return Err(Error::argument(format!("'{name}' is given twice")));
            }
            let source = self.circuit.devices[id as usize].source.as_ref();
            if !matches!(source, Some(Source { wave: Some(Wave::External { .. }), .. })) {
                return Err(Error::state(format!("'{name}' is not controlled from outside: call control first")));
            }
            if !value.is_finite() {
                return Err(Error::argument(format!("'{name}' needs a finite value")));
            }
            // It would stay where it is for ever.
            if !ramp.is_finite() {
                return Err(Error::argument(format!("'{name}' needs a finite ramp time")));
            }
            if self.stop.is_some() && !(ramp > 0.0) {
                return Err(Error::argument(format!("'{name}' needs a positive ramp time")));
            }
            found.push((id, value, ramp));
        }
        if self.stop.is_some() {
            return Ok(self.sim.set_externals(&found)?);
        }
        for (id, value, _) in found {
            let source = self.circuit.devices[id as usize].source.as_mut().expect("checked above");
            source.wave = Some(Wave::External { initial: value });
        }
        self.op = None;
        Ok(())
    }
}
