/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Everything a deck asks for: one run for each step of its sweep.
//!
//! A step is the run of a copy of the design that has the values of the step. So it is the run in
//! which a user gives these values, and nothing can make the two differ. The steps know nothing of
//! each other. Several run at a time, each on one thread, and they are handed over in their order,
//! whatever the order in which they end.

use crate::design::{has_room, STACK};
use crate::outcome::{Outcome, Rules, Step};
use crate::pass::{pass, pass_into};
use crate::{session, Cancel, Control, Design, Error, Progress, Sink};
use sumac_netlist::{Over, Steps};
use std::any::Any;
use std::collections::{BTreeMap, HashSet};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

/// A step that has ended waits until those before it have ended too. While the results that wait
/// are larger than this, no further step begins: one slow step must not fill the memory with the
/// results of all others.
const MOST_WAITING: usize = 1 << 30;

/// How soon a request to stop reaches the steps. A person does not notice it, and the steps are
/// not held up by it.
const POLL: Duration = Duration::from_millis(20);

impl Design {
    /// Everything a deck asks for, one [`Step`] for each set of values it is to be run with.
    /// A step that fails does not stop the others: look at [`Outcome::error`]. This call fails
    /// only when no step can begin.
    ///
    /// The steps run side by side on as many threads as the option `threads` says, or as the
    /// machine has. The result does not depend on how many. While there are several, the progress
    /// that is reported is that of the sweep: steps that have ended, of all steps.
    pub fn simulate(&self, rules: &Rules, control: &mut Control<'_>) -> Result<Outcome, Error> {
        let mut steps = Vec::new();
        let mut keep = |step| {
            steps.push(step);
            Ok(())
        };
        let mut outcome = self.simulate_each(rules, control, &mut keep)?;
        outcome.steps = steps;
        Ok(outcome)
    }

    /// The same, handing over each step as soon as it and all before it have ended, and not
    /// keeping it: `steps` of the returned value stays empty. An error of `each` ends the sweep.
    pub fn simulate_each(
        &self,
        rules: &Rules,
        control: &mut Control<'_>,
        each: &mut dyn FnMut(Step) -> Result<(), Error>,
    ) -> Result<Outcome, Error> {
        self.simulate_into(rules, control, None, each)
    }

    /// The same, with the plots of all steps going to `sink`, step after step. Where nothing is
    /// swept they go there while they are made, and the step has the rows of a plot only if a card
    /// of the deck has to see them.
    pub fn simulate_into(
        &self,
        rules: &Rules,
        control: &mut Control<'_>,
        sink: Option<&mut dyn Sink>,
        each: &mut dyn FnMut(Step) -> Result<(), Error>,
    ) -> Result<Outcome, Error> {
        let steps = self.loops()?;
        let mut out = HandOver { count: steps.count(), sink, each, held: Vec::new(), warnings: Told::default(), notes: Told::default(), result: Ok(false) };
        out.warnings.add(&steps.warnings);
        if steps.loops.is_empty() {
            let step = pass_into(self, rules, control, out.sink.take());
            out.take(step);
        } else {
            let threads = match self.threads().unwrap_or(steps.threads) {
                0 => std::thread::available_parallelism().map_or(1, |n| n.get()),
                n => n,
            };
            // The steps of a block write the same files.
            if steps.count() == 1 || session::wanted(self) {
                self.one_by_one(&steps, rules, control, &mut out);
            } else {
                self.side_by_side(&steps, threads.min(steps.count()), rules, control, &mut out)?;
            }
        }
        let (warnings, notes) = out.end()?;
        Ok(Outcome { steps: Vec::new(), warnings, notes })
    }

    /// How many steps there are, 1 when nothing is swept.
    pub fn step_count(&self) -> Result<usize, Error> {
        Ok(self.loops()?.count())
    }

    /// The values of every step, without running: for a caller that spreads the steps itself.
    /// One step without values when nothing is swept.
    pub fn steps(&self) -> Result<Vec<Vec<(String, f64)>>, Error> {
        let steps = self.loops()?;
        Ok((0..steps.count()).map(|k| named(&steps, k)).collect())
    }

    /// Step `index` of the sweep. `alone` says that no other runs beside it.
    fn step(&self, steps: &Steps, index: usize, alone: bool, rules: &Rules, cancel: &Cancel) -> Step {
        let run = || {
            if cancel.is_requested() {
                return Err(sumac_engine::Error::Cancelled.into());
            }
            let mut design = self.clone();
            for (over, value) in steps.at(index) {
                match over {
                    Over::Temp => design.set_temp(value)?,
                    Over::Param(name) => design.set_param(name, value)?,
                    Over::Value(target) => design.changes.set(target.clone(), value),
                }
            }
            if !alone {
                design.set_option("threads", 1.0)?;
            }
            Ok(pass(&design, rules, &mut Control::new(cancel.clone())))
        };
        let step = run().unwrap_or_else(|e| Step { error: Some(e), ..Step::default() });
        Step { index, values: named(steps, index), ..step }
    }

    /// The steps on the thread of the caller, each with all the threads there are.
    fn one_by_one(&self, steps: &Steps, rules: &Rules, control: &mut Control<'_>, out: &mut HandOver<'_, '_>) {
        let mut begun = HashSet::new();
        for k in 0..steps.count() {
            let mut step = self.step(steps, k, true, rules, control.cancel());
            let files: HashSet<_> = std::mem::take(&mut step.files).into_iter().collect();
            for file in &files {
                if begun.contains(file) {
                    let told = format!("'{}' is written in each step: it holds what the last step wrote", file.display());
                    out.warnings.add(&[told]);
                }
            }
            begun.extend(files);
            out.take(step);
            control.report(counted(k + 1, steps.count()));
            if out.result.is_err() {
                return;
            }
        }
    }

    /// The steps on `workers` threads. That may be a single one: reading a netlist takes a thread
    /// with a large stack, which so is started once and not for every step.
    fn side_by_side(
        &self,
        steps: &Steps,
        workers: usize,
        rules: &Rules,
        control: &mut Control<'_>,
        out: &mut HandOver<'_, '_>,
    ) -> Result<(), Error> {
        let count = steps.count();
        let next = AtomicUsize::new(0);
        // Not the flag of the caller: the steps also have to stop when nobody takes them any more.
        let stop = Cancel::new();
        if control.cancel().is_requested() {
            stop.request();
        }
        let waiting = Waiting::default();
        let work = |results: Sender<Ended>| {
            has_room();
            loop {
                waiting.enter(&stop);
                let k = next.fetch_add(1, Relaxed);
                if k >= count {
                    return;
                }
                let step = catch_unwind(AssertUnwindSafe(|| self.step(steps, k, false, rules, &stop)));
                waiting.add(step.as_ref().map_or(0, size));
                if results.send((k, step)).is_err() {
                    return;
                }
            }
        };
        let mut panicked = None;
        std::thread::scope(|scope| {
            let (sender, results) = channel();
            for started in 0..workers {
                let (work, sender) = (&work, sender.clone());
                let thread = std::thread::Builder::new().stack_size(STACK).spawn_scoped(scope, move || work(sender));
                match thread {
                    Err(e) if started == 0 => return Err(Error::io("cannot start a thread for the steps", e)),
                    // Those that did start do all the work.
                    Err(_) => break,
                    Ok(_) => {}
                }
            }
            drop(sender);
            let mut early = BTreeMap::new();
            let mut due = 0;
            loop {
                match results.recv_timeout(POLL) {
                    Ok((k, Ok(step))) => {
                        early.insert(k, step);
                    }
                    Ok((_, Err(cause))) => {
                        panicked.get_or_insert(cause);
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return Ok(()),
                }
                while let Some(step) = early.remove(&due) {
                    waiting.remove(size(&step));
                    out.take(step);
                    due += 1;
                    control.report(counted(due, count));
                }
                if control.cancel().is_requested() || out.result.is_err() || panicked.is_some() {
                    stop.request();
                }
            }
        })?;
        match panicked {
            // A fault of the program, which ends as if it had happened on this thread.
            Some(cause) => resume_unwind(cause),
            None => Ok(()),
        }
    }
}

/// The index of a step, and the step or the panic it ended in.
type Ended = (usize, Result<Step, Box<dyn Any + Send>>);

fn named(steps: &Steps, index: usize) -> Vec<(String, f64)> {
    steps.at(index).into_iter().map(|(over, value)| (over.to_string(), value)).collect()
}

/// The progress of a sweep.
fn counted(ended: usize, of: usize) -> Progress {
    Progress { analysis: 0, reached: ended as f64, end: of as f64, steps: ended as u64 }
}

/// The memory that the results of a step take.
fn size(step: &Step) -> usize {
    let plots = step.run.iter().flat_map(|r| &r.plots);
    plots.flat_map(|p| &p.columns).map(|c| std::mem::size_of_val(&c[..])).sum()
}

/// How much waits to be handed over, in bytes.
#[derive(Default)]
struct Waiting(Mutex<usize>, Condvar);

impl Waiting {
    fn add(&self, bytes: usize) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) += bytes;
    }
    fn remove(&self, bytes: usize) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) -= bytes;
        self.1.notify_all();
    }
    /// Wait until another step may begin. The steps begin in their order, so the one that all
    /// others wait for has begun by then and is not held up.
    fn enter(&self, stop: &Cancel) {
        let mut bytes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        while *bytes > MOST_WAITING && !stop.is_requested() {
            bytes = self.1.wait_timeout(bytes, POLL).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

/// Sentences, each of them once.
#[derive(Default)]
struct Told {
    list: Vec<String>,
    seen: HashSet<String>,
}

impl Told {
    fn add(&mut self, sentences: &[String]) {
        for s in sentences {
            if self.seen.insert(s.clone()) {
                self.list.push(s.clone());
            }
        }
    }
}

/// Hands the steps to the caller, in their order.
struct HandOver<'s, 'e> {
    count: usize,
    sink: Option<&'s mut dyn Sink>,
    each: &'e mut dyn FnMut(Step) -> Result<(), Error>,
    /// Steps that could not begin, as long as no other one has.
    held: Vec<Step>,
    warnings: Told,
    notes: Told,
    /// Whether a step has begun, or why there is no point in going on.
    result: Result<bool, Error>,
}

impl HandOver<'_, '_> {
    fn take(&mut self, step: Step) {
        let begun = step.run.is_some() || step.error.is_none() || !step.output.is_empty();
        match self.result {
            Err(_) => {}
            Ok(false) if !begun => self.held.push(step),
            Ok(_) => {
                let mut held = std::mem::take(&mut self.held);
                held.push(step);
                self.result = held.into_iter().try_for_each(|s| self.give(s)).map(|()| true);
            }
        }
    }

    fn give(&mut self, mut step: Step) -> Result<(), Error> {
        let noticed = step.run.as_ref().map(|r| &r.warnings).or(step.error.as_ref().map(|e| &e.warnings));
        self.warnings.add(noticed.map_or(&[], |w| &w[..]));
        self.notes.add(step.run.as_ref().map_or(&[], |r| &r.notes[..]));
        if let Some(sink) = &mut self.sink {
            if let Err(e) = step.replay(self.count, *sink) {
                step.error.get_or_insert(e);
            }
        }
        (self.each)(step)
    }

    /// The warnings and the notes. An error if no step could begin: then the first one says why.
    fn end(self) -> Result<(Vec<String>, Vec<String>), Error> {
        if self.result? {
            return Ok((self.warnings.list, self.notes.list));
        }
        let error = self.held.into_iter().find_map(|s| s.error);
        Err(error.unwrap_or_else(|| Error::state("there was nothing to run")))
    }
}
