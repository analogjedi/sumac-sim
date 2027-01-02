/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Oscillations that grow in a transient analysis.
//!
//! A step is as long as the errors at its end allow, and an oscillation below the tolerances is no
//! error. So steps pass over it that are longer than its period, and their formula takes it away
//! where the circuit would make it grow. Therefore the analysis asks from time to time what grows,
//! and takes no step that takes away more than a small part of what the circuit adds.
//!
//! What grows must have something to grow from. When a circuit loses its damping, as an oscillator
//! does that is switched on, that is what is left of the last disturbance. So a few resonances that
//! are sharp and close to growing are watched all the time, for little work, and if one is on its way
//! the steps keep what is left of it.

use super::state::{growing, most, Derivatives, Verdict};
use super::{again, ask, words, Factors, Mode, Question};
use crate::equations::Hold;
use crate::tran::{
    drawn::{followed, followed_fast_trap},
    Stepper,
};
use crate::{Core, Error, Stats};
use sumac_circuit::Integration;
use sumac_num::{math, real, C64};
use std::f64::consts::TAU;

/// What grows by less than this, as the part of itself, until the analysis ends moves nothing
/// that is below a tolerance above it.
const SLOW: f64 = 0.1;
/// Steps may take away this part of what a mode grows by. Its rate then is so much too low:
/// measured are 1.9 % for a crystal oscillator, and 9.3 % with 0.1.
const GROWTH: f64 = 0.02;

/// A disturbance is worth keeping until it has lost so many powers of e. Then it is less than
/// rounding even if it was as large as the signals: -ln 2^-52. Without this bound the wire of a
/// supply, whose damping changes by a tenth while a bias settles, made a run of 10,000 steps one
/// of millions.
const KEPT: f64 = 36.0;

/// Steps are held for a mode that is on its way as soon as two of its rates say so, but it is said only
/// when so many questions in a row agree. In a converter one rate may be that of the switch closed and
/// the next that of the diode, and a line through both leads nowhere. And it must have lost this part
/// of its damping since the first of them: that of a resonant converter drifts while its output
/// charges, and never gets to nothing.
const SURE: u32 = 4;
const GONE: f64 = 0.9;

/// The work of an evaluation with derivatives, of a factorization and of a solution, in one unit.
/// They are times of circuits of transistors, and what decides is only their relation. In a large
/// circuit a factorization is as many solutions as its number of operations says.
const EVALUATION: f64 = 1.53;
const FACTORIZATION: f64 = 0.33;
const SOLUTION: f64 = 0.19;
/// A complex number is this much more work than a real one.
const COMPLEX: f64 = 2.0;
/// All questions but the first together may take this part of the work of the run, ...
const SHARE: f64 = 0.05;
/// ... and a short one, where the watched modes are now, is asked when the run has worked so many
/// times as much as the last one took. A whole one has to wait this much longer.
const RATIO: f64 = 20.0;
const WHOLE: f64 = 5.0;
/// But one is asked whenever this part of the run has gone by without any, and one at its end,
/// whatever share that takes. A regulator that began to oscillate while its load came up was a flat
/// line of 53 steps otherwise, too little work for a second question. It is not a simple fraction,
/// so that a drive of whole periods is not always met in the same phase.
const PART: f64 = 0.219;
/// And one when a source comes to rest and does not move again. What it brought up is then what it
/// will be, and what its last corner has excited is still there to grow from. Oscillators whose bias
/// came up over a few steps of many periods each were flat lines otherwise. But that is a reason only
/// so often in a run, and once more when the last source rests: a test bench may have hundreds of
/// them. Together these questions may take [`FREE`] operations, too. The last edges of clocks do not
/// count: they bring nothing new, and an adder of 1,000 transistors took 4 % more work.
const RESTS: u32 = 4;
/// As long as those together take no more operations than this in their factorizations, a few tenths
/// of a second. Six questions made the run of a mesh of 10,000 nodes four times as long.
const FREE: f64 = 2e8;
/// A whole one is asked at once when a watched mode has gone too far to be found again, but only so
/// often in a run: a converter changes its modes at every edge.
const LOSSES: u32 = 8;
/// After steps have been held so often for a mode that was on its way and then was not, they are held
/// only for what grows, unless something has grown: an oscillator that swings goes to and fro between
/// the two, and that is not in vain. The diodes of a converter do that in every period: a rectifier
/// for three phases took six times the steps, for nothing.
const VAIN: u32 = 8;
/// Real operations in one of complex numbers.
const PARTS: f64 = 4.0;
/// Steps longer than this part of a period do not show an oscillation.
const SHOWN: f64 = 0.25;
/// So many modes are watched, first those that grow, the fastest first, then the sharpest.
const WATCH: usize = 4;

/// In a step of the length `h` the formula takes this part of an oscillation away, times a power
/// of `w h`. The drawn step of the default method has the sixth power, measured, and the others
/// the fourth: 1/4 for backward differences and 0.0037 for the two stages, both from the factor by
/// which their formula multiplies `exp(j w t)` in a step that is short against the period.
fn loss(method: Integration) -> (f64, i32) {
    match method {
        Integration::Trapezoidal => (0.0119, 6),
        Integration::Gear2 => (0.25, 4),
        Integration::TrBdf2 => (0.0037, 4),
    }
}

/// The longest step that keeps the growth of a mode with this rate and frequency.
fn longest(rate: f64, w: f64, method: Integration, drawn: bool, reltol: f64) -> f64 {
    if method == Integration::Trapezoidal && !drawn {
        // Plain trapezoidal integration has unit modulus at `rate = 0` and multiplies a
        // positive growth rate `rate` by `1 / (1 + (w h)^2 / 4) + O(rate^2 h)`, while a
        // real growth rate gains `(rate h)^2 / 12`.
        let osc = 2.0 * (GROWTH / (1.0 - GROWTH)).sqrt() / w;
        return math::min(osc, 2.0 * followed_fast_trap(reltol) / rate);
    }
    let (loss, power) = loss(method);
    let slow = real::pow(GROWTH * rate / (loss * w), 1.0 / f64::from(power - 1)) / w;
    math::min(slow, followed(reltol) / rate)
}

/// `factorization` is the work of one. A step drawn with kept derivatives counts like any other. Else
/// the questions would come later the less a step costs, and what an oscillation has to grow from is
/// gone within a few of its time constants: a VCO whose bias comes up in 200 ns was asked about at
/// 581 ns and stayed a flat line.
fn work(s: &Stats, factorization: f64) -> f64 {
    let (evaluations, factorizations) = (s.evaluations + s.kept_slopes, s.factorizations + s.kept_slopes);
    evaluations as f64 * EVALUATION + factorizations as f64 * factorization + s.solves as f64 * SOLUTION
}

/// A mode that is watched.
struct Watched {
    mode: Mode,
    /// When it was there.
    time: f64,
    /// So many questions in a row have found that it will grow before the run ends if it goes on
    /// like this.
    comes: u32,
    /// Its rate at the first of them.
    from: f64,
    /// So many powers of e it has lost while steps were held only because it was to come.
    lost: f64,
    /// Accumulated plain-trapezoidal phase lag (in radians) on resolved steps under `preset=fast`.
    phase_lag: f64,
}

/// When something was asked last, as the work of the run until then, and how much work it was.
#[derive(Clone, Copy, Default)]
struct Asked {
    at: f64,
    cost: f64,
}

#[derive(Clone, Copy, PartialEq)]
enum Due {
    Nothing,
    Short,
    Whole,
    /// A whole one that does not count for the share.
    Free,
    /// One because a source has come to rest.
    Rest,
    /// About the state that the run ends in.
    End,
}

pub(crate) struct Watch {
    stop: f64,
    /// Nodes that the circuit has, those inside devices apart.
    circuit_nodes: usize,
    factors: Factors,
    at: Derivatives,
    drive: Vec<f64>,
    watched: Vec<Watched>,
    /// Work of the committed steps, and of the proposed one. What was given up does not count, or
    /// it would have a say in the steps that follow.
    done: f64,
    next: f64,
    /// Work of all questions but the first.
    spent: f64,
    /// Work of a real factorization of this circuit.
    factorization: f64,
    /// Operations of a whole question, and of all that did not count for the share.
    operations: f64,
    free: f64,
    /// Whole ones asked because a mode was lost.
    losses: u32,
    /// How often a mode was no longer on its way, without having grown.
    vain: u32,
    /// Whether an oscillation has grown at any time.
    grown: bool,
    whole: Asked,
    short: Asked,
    due: Due,
    /// The next corner of the sources, which of them have come to rest, and how often one that came to
    /// rest was a reason to ask.
    corner: f64,
    resting: Vec<bool>,
    rests: u32,
    /// Operations of those questions.
    at_rest: f64,
    /// Time of the last whole question.
    asked: f64,
    /// Time of the last committed point, and the longer one of the last two steps.
    time: f64,
    step: f64,
    before: f64,
    /// What has been mentioned: that an oscillation grows, that one is on its way, which is no news
    /// after that, and that a question has no answer.
    told: bool,
    announced: bool,
    warned: bool,
    /// And that one leaves out what is fast.
    partly: bool,
    /// What is to be mentioned when it first makes a step shorter, and whether that is something
    /// that only comes.
    news: Option<(String, bool)>,
    /// Largest accumulated plain-trapezoidal phase lag (in radians) across watched oscillating modes.
    osc_phase_lag: f64,
    /// Bounded post-switch discovery checks under `preset=fast` when a switch releases an initially
    /// damped resonator before any high-Q mode is watched.
    pending_switch_look: bool,
    switch_looks: u32,
}

impl Watch {
    pub fn new(core: &Core, circuit_nodes: usize, stop: f64) -> Watch {
        Watch {
            stop,
            circuit_nodes,
            factors: Factors::default(),
            at: Derivatives::new(&core.eq),
            drive: vec![0.0; core.eq.len()],
            watched: Vec::new(),
            done: 0.0,
            next: 0.0,
            spent: 0.0,
            factorization: FACTORIZATION,
            operations: 0.0,
            free: 0.0,
            losses: 0,
            vain: 0,
            grown: false,
            whole: Asked::default(),
            short: Asked::default(),
            due: Due::Nothing,
            corner: 0.0,
            resting: Vec::new(),
            rests: 0,
            at_rest: 0.0,
            asked: 0.0,
            time: 0.0,
            step: 0.0,
            before: 0.0,
            told: false,
            announced: false,
            warned: false,
            partly: false,
            news: None,
            osc_phase_lag: 0.0,
            pending_switch_look: false,
            switch_looks: 0,
        }
    }

    pub fn osc_phase_lag(&self) -> Option<f64> {
        (self.osc_phase_lag > 0.0).then_some(self.osc_phase_lag)
    }

    /// At time 0. `rests`: the circuit is at its operating point, and nothing moves unless a source
    /// does.
    pub fn start(&mut self, core: &mut Core, s: &mut Stepper, rests: bool) -> Result<(), Error> {
        (self.corner, self.resting) = (s.corner(), s.resting(&core.drive, self.stop).collect());
        let mut modes = self.ask_all(core, s, self.stop)?;
        let held = self.hold(core, s).map(|(h, k)| (h, &self.watched[k].mode));
        if !rests {
            // On the way from one state to another something runs away in every latch.
            modes.retain(Mode::oscillates);
        }
        if !modes.is_empty() {
            let known = |modes: &[Mode]| growing(&core.eq, &self.at, self.circuit_nodes, modes);
            let held = held.map(|(h, m)| (h, (!m.is(modes[0].s)).then(|| known(std::slice::from_ref(m)).remove(0))));
            self.told = held.is_some();
            core.notes.push(words::start(&known(&modes), held, rests));
        }
        Ok(())
    }

    /// A step has been proposed. An earlier one is given up.
    pub fn proposed(&mut self, before: &Stats, now: &Stats) {
        self.next = work(now, self.factorization) - work(before, self.factorization);
    }

    /// And committed. If the question that may be due now is stopped, it is asked before the next step.
    pub fn committed(&mut self, core: &mut Core, s: &mut Stepper) {
        self.done += self.next;
        self.next = 0.0;
        let dt = s.time - self.time;
        if dt > 0.0
            && !s.last_step_drawn()
            && core.opt.preset == sumac_circuit::Preset::Fast
            && core.opt.method == Integration::Trapezoidal
        {
            let before_lag = self.osc_phase_lag;
            for w in &mut self.watched {
                let omega = w.mode.s.im;
                if omega > 0.0 && omega * dt <= std::f64::consts::PI {
                    let lag = math::max(omega * dt - 2.0 * real::atan(0.5 * omega * dt), 0.0);
                    w.phase_lag += lag;
                    self.osc_phase_lag = math::max(self.osc_phase_lag, w.phase_lag);
                }
            }
            if self.osc_phase_lag > before_lag {
                let updated = crate::fast_trap_warning(Some(self.osc_phase_lag));
                if let Some(slot) = core.warnings.iter_mut().find(|w| w.starts_with("preset=fast uses plain second-order")) {
                    *slot = updated;
                }
            }
        }
        let last = std::mem::replace(&mut self.before, dt);
        (self.time, self.step) = (s.time, math::max(last, self.before));
        if let Some((news, comes)) = self.news.take_if(|_| s.is_held()) {
            core.notes.push(news);
            *(if comes { &mut self.announced } else { &mut self.told }) = true;
        }
        let (left, whole, short) = (SHARE * self.done - self.spent, self.whole, self.short);
        let waits = self.done - whole.at >= WHOLE * RATIO * whole.cost;
        // The short ones alone may take the whole share, but not from a whole one that waits.
        let kept = if waits { whole.cost } else { 0.0 };
        // Where one had no answer, the next would only cost as much.
        let may_ask = !self.warned && self.free + self.operations <= FREE;
        let comes_to_rest = self.comes_to_rest(core, s);
        let is_high_q = |w: &Watched| w.mode.s.im > 0.0 && w.mode.s.re.abs() <= 0.2 * w.mode.s.im;
        let just_switched = s.take_just_switched();
        if just_switched && !self.grown && !self.watched.iter().any(is_high_q) {
            self.pending_switch_look = true;
        }
        let release_look = self.pending_switch_look && !s.in_fast_burst() && {
            self.pending_switch_look = false;
            !self.grown
                && !self.watched.iter().any(is_high_q)
                && self.switch_looks < RESTS
                && !self.warned
                && self.at_rest + self.operations <= FREE
        };
        if release_look {
            self.switch_looks += 1;
        }
        self.due = if s.time >= self.stop {
            if self.told || !may_ask { Due::Nothing } else { Due::End }
        } else if s.time - self.asked >= PART * self.stop && may_ask {
            Due::Free
        } else if waits && whole.cost <= left {
            Due::Whole
        } else if (comes_to_rest || release_look) && !self.warned && self.at_rest + self.operations <= FREE {
            Due::Rest
        } else if !self.watched.is_empty() && self.done - short.at >= RATIO * short.cost && short.cost + kept <= left {
            Due::Short
        } else {
            Due::Nothing
        };
        if core.opt.preset == sumac_circuit::Preset::Fast
            && core.opt.method == Integration::Trapezoidal
            && matches!(self.due, Due::Nothing)
            && self.wants_fast_draws() != s.fast_draws_active()
        {
            let _ = self.hold(core, s);
        }
        let _ = self.look(core, s);
    }

    /// Whether a source has come to rest at the committed point, and that is a reason to ask.
    fn comes_to_rest(&mut self, core: &Core, s: &Stepper) -> bool {
        // Only at a corner can a source come to rest.
        if std::mem::replace(&mut self.corner, s.corner()) == self.corner {
            return false;
        }
        let mut comes = false;
        for (rested, rests) in self.resting.iter_mut().zip(s.resting(&core.drive, self.stop)) {
            comes |= rests && !*rested;
            *rested = rests;
        }
        let counts = comes && (self.rests < RESTS || self.resting.iter().all(|&r| r));
        self.rests += u32::from(counts);
        counts
    }

    /// Ask what is due at the committed point.
    pub fn look(&mut self, core: &mut Core, s: &mut Stepper) -> Result<(), Error> {
        match self.due {
            Due::Nothing => return Ok(()),
            Due::Short => {
                let lost = self.ask_again(core, s);
                self.spent += self.short.cost;
                // The tail current of an oscillator comes up within a step or two, and the mode that
                // will grow is far from where it was. A fifth of the run later nothing is left of it.
                if lost && self.losses < LOSSES && !self.warned && self.free + self.operations <= FREE {
                    self.losses += 1;
                    self.due = Due::Free;
                    return self.look(core, s);
                }
            }
            Due::Whole => {
                self.ask_all(core, s, self.stop - s.time)?;
                self.spent += self.whole.cost;
            }
            Due::Free => {
                self.ask_all(core, s, self.stop - s.time)?;
                self.free += self.operations;
            }
            Due::Rest => {
                // None of the others comes later for it: a bias that goes on settling after its source
                // rests makes something grow only then.
                let others = (self.whole, self.short.at, self.asked);
                self.ask_all(core, s, self.stop - s.time)?;
                (self.whole, self.short.at, self.asked) = others;
                self.at_rest += self.operations;
            }
            Due::End => {
                // What would grow by e in a time as long as the run.
                let modes = self.ask_all(core, s, SLOW * self.stop)?;
                let unseen = modes.iter().find(|m| m.oscillates() && self.step * m.s.im > SHOWN * TAU);
                if let Some(m) = unseen {
                    let m = growing(&core.eq, &self.at, self.circuit_nodes, std::slice::from_ref(m));
                    core.notes.push(words::ends(s.time, &m[0], self.step));
                }
                self.due = Due::Nothing;
                return Ok(());
            }
        }
        self.due = Due::Nothing;
        self.news = self.hold(core, s).and_then(|(h, k)| {
            let Watched { mode, comes, from, .. } = &self.watched[k];
            let is_sure = *comes >= SURE && mode.s.re > (1.0 - GONE) * from;
            let comes = &(*comes > 0);
            if self.told || *comes && (self.announced || !is_sure) {
                return None;
            }
            let m = growing(&core.eq, &self.at, self.circuit_nodes, std::slice::from_ref(mode));
            let words = if *comes { words::comes } else { words::begins };
            Some((words(s.time, &m[0], h), *comes))
        });
        Ok(())
    }

    /// Whether `preset=fast` draws its smooth steps too, for the sake of a watched oscillation
    /// that hardly dies away. What a switch does meanwhile says nothing about that: a rule that
    /// counted the switchings left resonators wrong by their whole amplitude, even where the
    /// switch was in another circuit. Not where the steps are too long to follow it anyway.
    fn wants_fast_draws(&self) -> bool {
        self.watched.iter().any(|w| {
            let im = w.mode.s.im;
            im > 0.0 && w.mode.s.re.abs() <= 0.2 * im && (self.grown || self.step * im <= std::f64::consts::PI)
        })
    }

    /// Hold the steps for the sake of what grows or will. Returns the longest step, if it is a
    /// limit, and which mode it is for.
    fn hold(&self, core: &Core, s: &mut Stepper) -> Option<(f64, usize)> {
        if core.opt.preset == sumac_circuit::Preset::Fast && core.opt.method == Integration::Trapezoidal {
            s.set_fast_draws(self.wants_fast_draws(), &core.eq);
        }
        let slowest = 1.0 / (self.stop - s.time);
        let drawn = s.draws() || core.opt.preset != sumac_circuit::Preset::Fast;
        let limit = |C64 { re, im }: C64| longest(math::max(re.abs(), slowest), im, core.opt.method, drawn, core.opt.reltol);
        let all = self
            .watched
            .iter()
            .enumerate()
            .filter(|w| w.1.comes > 0 && (self.grown || self.vain < VAIN) || w.1.mode.s.re > SLOW * slowest);
        let least = all.map(|(k, w)| (limit(w.mode.s), k)).min_by(|a, b| a.0.total_cmp(&b.0));
        let held = s.hold(least.map_or(f64::INFINITY, |l| l.0));
        least.filter(|_| held)
    }

    /// The derivatives at the committed point.
    fn derive(&mut self, core: &mut Core, s: &Stepper) {
        core.drive.at(s.time, &mut self.drive);
        self.at.take(&core.eq, &mut core.pool, s.committed(), &self.drive, s.memory(), s.time, Hold::Switches, core.opt.gmin);
    }

    /// Tell what a question took that began when the factors had been used so often.
    fn count(&self, core: &mut Core, before: (usize, usize)) {
        core.stats.question_factorizations += (self.factors.factorizations - before.0) as u64;
        core.stats.question_solves += (self.factors.solutions - before.1) as u64;
    }
    /// What a question took that began when the factors had been used so often.
    fn asked(&self, before: (usize, usize)) -> Asked {
        let factorizations = (self.factors.factorizations - before.0) as f64;
        let solutions = (self.factors.solutions - before.1) as f64;
        Asked { at: self.done, cost: EVALUATION + COMPLEX * (self.factorization * factorizations + SOLUTION * solutions) }
    }

    /// Watch a mode from now on. `before` is where it was.
    fn watch(&self, mode: Mode, before: Option<&Watched>, time: f64) -> Watched {
        let phase_lag = before.map_or(0.0, |b| b.phase_lag);
        let (rate, rest) = (mode.s.re, self.stop - time);
        let Some(b) = before.filter(|b| rate * rest <= SLOW && time > b.time) else {
            return Watched { mode, time, comes: 0, from: rate, lost: 0.0, phase_lag };
        };
        let lost = b.lost + if b.comes > 0 { b.mode.s.re.abs() * (time - b.time) } else { 0.0 };
        // Whether a straight line through both rates gets to zero before the end, and whether
        // anything is left by then.
        let rise = rate - b.mode.s.re;
        let slope = rise / (time - b.time);
        let comes = rise > mode.rounding && rate + slope * rest > 0.0 && lost + 0.5 * rate * rate / slope < KEPT;
        Watched {
            mode,
            time,
            comes: if comes { b.comes + 1 } else { 0 },
            from: if comes && b.comes > 0 { b.from } else { rate },
            lost,
            phase_lag,
        }
    }

    fn watch_these(&mut self, watched: Vec<Watched>) {
        self.grown |= watched.iter().any(|w| w.mode.s.re > 0.0);
        let coming = |all: &[Watched]| all.iter().filter(|w| w.comes > 0).count();
        if !self.grown && coming(&watched) < coming(&self.watched) {
            self.vain += 1;
        }
        self.watched = watched;
    }

    /// Which modes grow at the committed point, the fastest first. Those and the sharpest of the
    /// others are watched from now on. What grows by little within the time `rest` does not count.
    fn ask_all(&mut self, core: &mut Core, s: &Stepper, rest: f64) -> Result<Vec<Mode>, Error> {
        // The choice of pivots goes back to nothing, so that a question that is stopped and asked
        // again has the same answer to the last digit.
        self.factors = Factors::default();
        let before = (0, 0);
        self.derive(core, s);
        // One that takes longer than the last may pass its share. The next then waits for longer.
        let (least, most) = (SLOW / rest, most(core.opt.stability));
        let q = Question { of: self.at.linear(&core.eq), least, most, beside: WATCH, cancel: &core.cancel };
        let answer = ask(q, &mut self.factors);
        core.cancel.check()?;
        core.stats.questions += 1;
        if let Some(size) = self.factors.size() {
            self.factorization = math::max(FACTORIZATION, SOLUTION * size.operations / (2 * size.entries) as f64);
            self.operations = PARTS * size.operations * self.factors.factorizations as f64;
        }
        self.whole = self.asked(before);
        self.count(core, before);
        self.short.at = self.done;
        self.asked = s.time;
        // That it leaves something out is no reason not to ask again.
        let partly = answer.up_to.filter(|_| answer.count.is_some());
        if let Some(w) = partly {
            if !std::mem::replace(&mut self.partly, true) {
                core.warnings.push(words::partly(s.time, w / TAU));
            }
        }
        let all = partly.is_some() && answer.count == Some(answer.growing.len());
        if Verdict::of(&answer) == Verdict::Undecided && !all && !std::mem::replace(&mut self.warned, true) {
            core.warnings.push(words::undecided(s.time, answer.count.is_none() && answer.up_to.is_some()));
        }
        let mut modes = answer.growing;
        modes.sort_by(|a, b| b.s.re.total_cmp(&a.s.re));
        if answer.count.is_some() || !modes.is_empty() {
            let all = modes.iter().filter(|m| m.oscillates()).cloned().chain(answer.beside).take(WATCH);
            let far = |w: &Watched, m: &Mode| (w.mode.s - m.s).abs();
            let watched = all.map(|m| {
                let known = self.watched.iter().filter(|w| m.is_from(&w.mode));
                let known = known.min_by(|a, b| far(a, &m).total_cmp(&far(b, &m)));
                self.watch(m, known, s.time)
            });
            let watched = watched.collect();
            self.watch_these(watched);
        }
        Ok(modes)
    }

    /// Where the watched modes are at the committed point. One that is not found is not watched any
    /// more, until all are asked for again. Returns whether one is lost.
    /// This is not stopped: it is less work than a step or two.
    fn ask_again(&mut self, core: &mut Core, s: &Stepper) -> bool {
        core.stats.short_questions += 1;
        let before = (self.factors.factorizations, self.factors.solutions);
        self.derive(core, s);
        let mut watched: Vec<Watched> = Vec::new();
        let mut lost = false;
        for w in &self.watched {
            let now = again(self.at.linear(&core.eq), &mut self.factors, &w.mode);
            if let Some(mode) = now.filter(|m| !watched.iter().any(|w| w.mode.is(m.s))) {
                watched.push(self.watch(mode, Some(w), s.time));
            } else {
                lost = true;
            }
        }
        self.watch_these(watched);
        self.short = self.asked(before);
        self.count(core, before);
        lost
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// When a question is due must not depend on whether the steps keep their derivatives.
    #[test]
    fn a_step_with_kept_derivatives_counts_like_any_other() {
        let taken = Stats { evaluations: 100, factorizations: 130, solves: 800, ..Stats::default() };
        let kept = Stats { evaluations: 40, factorizations: 70, checks: 60, kept_slopes: 60, ..taken };
        assert_eq!(work(&taken, FACTORIZATION), work(&kept, FACTORIZATION));
        assert_eq!(work(&taken, 50.0), work(&kept, 50.0));
    }

    /// Plain trapezoidal integration multiplies `exp((rate + j w) t)` over a step `h` by
    /// `(1 + z / 2) / (1 - z / 2)` with `z = (rate + j w) h`. Unlike Gear2 or TR-BDF2 (which lose
    /// a fixed power of `w h` even at `rate = 0`), plain trapezoidal has `|R(j w h)| = 1` and
    /// scales `rate` by `1 / (1 + (w h)^2 / 4)`, so the relative loss of growth rate is
    /// `(w h)^2 / (4 + (w h)^2)` with zero exponent on `rate / w`.
    #[test]
    fn plain_trapezoidal_longest_step_matches_exact_bilinear_modulus() {
        let w = 1e7;
        for reltol in [1e-2, 1e-3, 1e-4, 1e-5] {
            for ratio in [1e-7, 1e-5, 1e-3, 1e-2, 0.05, 0.2, 0.5] {
                let rate = ratio * w;
                let h = longest(rate, w, Integration::Trapezoidal, false, reltol);
                let half_z = C64::new(0.5 * rate * h, 0.5 * w * h);
                let mult = (C64::ONE + half_z) / (C64::ONE - half_z);
                let eff_rate = real::ln(mult.abs()) / h;
                let frac_change = 1.0 - eff_rate / rate;
                // Must never lose more than GROWTH (2 %), and never overshoot by more than 3 reltol.
                assert!(
                    frac_change <= GROWTH * 1.005 && frac_change >= -3.1 * reltol,
                    "ratio={ratio:e} reltol={reltol:e}: h={h:e}, eff_rate/rate={}, frac_change={frac_change:e}",
                    eff_rate / rate
                );
                if ratio <= 1e-2 {
                    // In the oscillatory regime `w h` hits the ceiling tightly at `GROWTH` across 5 decades of Q.
                    assert!(
                        (frac_change - GROWTH).abs() <= 5e-4,
                        "ratio={ratio:e}: expected ~{GROWTH}, got {frac_change}"
                    );
                }
            }
        }
    }
}
