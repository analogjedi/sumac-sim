/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! From voltages to digital inputs: thresholds, and where a proposed step
//! passes them.

use crate::engine::Logic;
use crate::time::{seconds, tick_at, Tick};
use sumac_circuit::{NodeId, GROUND};
use sumac_device::Unknown;
use sumac_engine::Simulator;
use sumac_num::math;

/// A voltage with respect to ground: a number, or that of a circuit node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rail {
    Volts(f64),
    Node(NodeId),
}

/// The two supplies of a digital signal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rails {
    pub low: Rail,
    pub high: Rail,
}

impl Rails {
    pub fn volts(low: f64, high: f64) -> Rails {
        Rails { low: Rail::Volts(low), high: Rail::Volts(high) }
    }
    pub fn nodes(low: NodeId, high: NodeId) -> Rails {
        Rails { low: Rail::Node(low), high: Rail::Node(high) }
    }
}

/// Turns a voltage into a digital input. The input becomes 1 when the voltage
/// reaches `v_ih` and 0 when it falls to `v_il`; in between it keeps its value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct A2d {
    pub node: NodeId,
    /// The voltage is measured from this node.
    pub reference: NodeId,
    /// Thresholds count from the low rail (0) to the high rail (1), so they can
    /// follow a supply. With the rails at 0 V and 1 V they are simply volts.
    pub rails: Rails,
    pub v_il: f64,
    pub v_ih: f64,
    /// Value for an operating point between the thresholds. `X` only if the
    /// engine knows it.
    pub initial: Logic,
}

impl A2d {
    /// Thresholds in volts.
    pub fn volts(node: NodeId, v_il: f64, v_ih: f64) -> A2d {
        A2d::ratio(node, Rails::volts(0.0, 1.0), v_il, v_ih)
    }
    /// Thresholds as fractions of a supply, for example 0.3 and 0.7.
    pub fn ratio(node: NodeId, rails: Rails, v_il: f64, v_ih: f64) -> A2d {
        A2d { node, reference: GROUND, rails, v_il, v_ih, initial: Logic::L0 }
    }
    /// Measure the voltage from this node instead of ground.
    pub fn against(self, reference: NodeId) -> A2d {
        A2d { reference, ..self }
    }
    pub fn initial(self, initial: Logic) -> A2d {
        A2d { initial, ..self }
    }
}

/// A constant plus a weighted sum of node voltages.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Sum {
    constant: f64,
    terms: Vec<(Unknown, f64)>,
}

impl Sum {
    /// `v(p) - v(n)`
    pub fn difference(p: NodeId, n: NodeId) -> Sum {
        let mut s = Sum::default();
        s.add(Rail::Node(p), 1.0);
        s.add(Rail::Node(n), -1.0);
        s
    }
    fn add(&mut self, v: Rail, weight: f64) {
        match v {
            Rail::Volts(v) => self.constant += weight * v,
            Rail::Node(GROUND) => {}
            Rail::Node(n) => match self.terms.iter_mut().find(|t| t.0 == n) {
                Some(t) => t.1 += weight,
                None => self.terms.push((n, weight)),
            },
        }
    }
    pub fn of(&self, voltage: impl Fn(Unknown) -> f64) -> f64 {
        self.terms.iter().fold(self.constant, |s, &(u, w)| s + w * voltage(u))
    }
}

/// One digital input that follows a voltage.
pub(crate) struct Comparator {
    /// The engine and the input it feeds.
    pub partner: usize,
    pub id: u32,
    /// The engine's unit of time.
    unit: Tick,
    /// The voltage minus the upper and minus the lower threshold.
    over_high: Sum,
    over_low: Sum,
    /// The upper threshold minus the lower one: negative if the supply is reversed.
    apart: Sum,
    pub state: Logic,
    pub initial: Logic,
    /// When it changed, as far as can be told from the step in which it did.
    pub passed: f64,
    /// Both at the end of the last attempt at the present step.
    tried: Option<Attempt>,
}

#[derive(Clone, Copy)]
struct Attempt {
    end: f64,
    over_high: f64,
    over_low: f64,
}

impl Comparator {
    pub fn new(a: &A2d, partner: usize, id: u32, unit: Tick) -> Comparator {
        let over = |threshold: f64| {
            let mut s = Sum::difference(a.node, a.reference);
            s.add(a.rails.low, threshold - 1.0);
            s.add(a.rails.high, -threshold);
            s
        };
        let mut apart = Sum::default();
        apart.add(a.rails.high, a.v_ih - a.v_il);
        apart.add(a.rails.low, a.v_il - a.v_ih);
        Comparator {
            partner,
            id,
            unit,
            over_high: over(a.v_ih),
            over_low: over(a.v_il),
            apart,
            state: a.initial,
            initial: a.initial,
            passed: 0.0,
            tried: None,
        }
    }

    /// The state these voltages lead to.
    pub fn decide(&self, voltage: impl Fn(Unknown) -> f64) -> Logic {
        self.after(self.over_high.of(&voltage), self.over_low.of(&voltage))
    }

    /// Both thresholds are asked each time. Usually the second question answers
    /// itself, but not while a supply they follow is at zero or reversed, as
    /// before power-up: then the input keeps its state instead of toggling.
    fn after(&self, over_high: f64, over_low: f64) -> Logic {
        if over_high >= 0.0 && over_low > 0.0 {
            Logic::L1
        } else if over_low <= 0.0 && over_high < 0.0 {
            Logic::L0
        } else {
            self.state
        }
    }

    /// The state after the proposed step, how far the upper threshold is above the
    /// lower one, the states the comparator could change to, and for each the way to
    /// its threshold: below zero before it, above zero beyond.
    fn follow(&mut self, sim: &Simulator) -> (Logic, Course, impl Iterator<Item = (Logic, Course)>) {
        let high = Course::over_step(sim, &self.over_high, self.tried.map(|a| (a.end, a.over_high)));
        let low = Course::over_step(sim, &self.over_low, self.tried.map(|a| (a.end, a.over_low)));
        let apart = Course::over_step(sim, &self.apart, None);
        let end = sim.proposed().expect("a step is proposed").0;
        self.tried = Some(Attempt { end, over_high: high.end, over_low: low.end });
        // Of the two thresholds to pass, the last one counts. Which one that is depends on the
        // sign of the supply. If it changes, then close to an end of the step, and the other end
        // decides.
        let (up, down) = if apart.start + apart.end >= 0.0 { (high, low) } else { (low, high) };
        let both = [(Logic::L1, up), (Logic::L0, down.negative())];
        let state = self.state;
        (self.after(high.end, low.end), apart, both.into_iter().filter(move |w| w.0 != state))
    }

    /// The first time the engine can express that is not before `t` and lies
    /// after `clear`.
    fn on_grid(&self, t: f64, clear: Tick) -> Tick {
        tick_at(t).max(clear + 1).next_multiple_of(self.unit)
    }
    /// Where to end a step that is to contain a crossing expected at `t`: if there
    /// is room for it, a little later, in case the estimate is slightly wrong.
    fn aim(&self, t: f64, clear: Tick, tolerance: f64) -> Tick {
        let margin = math::max((0.5 * tolerance).min(tolerance - seconds(self.unit)), 0.0);
        self.on_grid(t + margin, clear)
    }
}

/// How a quantity develops over the proposed step: the parabola through its
/// ends and one more point. `s` runs from 0 at the start of the step to 1 at its
/// end.
#[derive(Clone, Copy, Debug)]
struct Course {
    start: f64,
    end: f64,
    /// How far the middle lies above the straight line.
    bow: f64,
}

impl Course {
    /// The third point is where an earlier attempt at this step ended, given as
    /// time and value. It lies on the same curve, and usually closer to the
    /// crossing than anything else that is known. But if it is much closer to the
    /// end of the step than the crossing is, tiny differences between the two
    /// solutions would decide about the curvature. Then, and in the first
    /// attempt, the point is what the integration method implies.
    fn over_step(sim: &Simulator, what: &Sum, tried: Option<(f64, f64)>) -> Course {
        let (t1, x1) = sim.proposed().expect("a step is proposed");
        let (t0, x0) = (sim.time(), sim.committed());
        let (start, end) = (what.of(|u| x0[u as usize]), what.of(|u| x1[u as usize]));
        let earlier = tried.map(|(t, value)| ((t - t0) / (t1 - t0), value));
        // On a straight line zero is `end / (end - start)` from the end.
        let useful = |s: f64| (1.0 - s).abs() * (end - start).abs() > 0.01 * end.abs();
        let (s, value) = match earlier {
            Some((s, value)) if s > 0.01 && useful(s) => (s, value),
            _ => (0.5, what.of(|u| sim.interpolate(u, 0.5 * (t0 + t1)))),
        };
        let bow = (value - start - (end - start) * s) / (4.0 * s * (1.0 - s));
        Course { start, end, bow }
    }
    fn negative(self) -> Course {
        Course { start: -self.start, end: -self.end, bow: -self.bow }
    }

    /// Slope at the start; the parabola is `start + rate s - 4 bow s^2`.
    fn rate(&self) -> f64 {
        self.end - self.start + 4.0 * self.bow
    }

    /// Where it first reaches zero, coming from below. It must do so at some
    /// point of the step.
    fn first_zero(&self) -> f64 {
        if self.start >= 0.0 {
            return 0.0;
        }
        let (b, a) = (self.rate(), -4.0 * self.bow);
        let root = math::max(b * b - 4.0 * a * self.start, 0.0).sqrt();
        // Two ways to write the same root; each is accurate where the other cancels.
        let s = if b > 0.0 { -2.0 * self.start / (b + root) } else { (root - b) / (2.0 * a) };
        s.clamp(0.0, 1.0)
    }

    /// Where it will reach zero if it goes on as it ends, before the end of a
    /// step that has not got there.
    fn expected_zero(&self) -> Option<f64> {
        let slope = self.end - self.start - 4.0 * self.bow;
        (slope > 0.0).then(|| 1.0 - self.end / slope)
    }

    /// Where it changes its sign, if it is at least `floor` away from zero at both ends.
    fn sign_change(self, floor: f64) -> Option<f64> {
        if self.start < -floor && self.end > floor {
            Some(self.first_zero())
        } else if self.start > floor && self.end < -floor {
            Some(self.negative().first_zero())
        } else {
            None
        }
    }

    /// The highest point strictly inside the step: where, and how high.
    fn peak(&self) -> Option<(f64, f64)> {
        let s = self.rate() / (8.0 * self.bow);
        (self.bow > 0.0 && s > 0.0 && s < 1.0).then(|| (s, self.start + 0.5 * self.rate() * s))
    }
}

/// Informed guesses at the time of a crossing before falling back to halving.
const MAX_GUESSES: usize = 8;
/// The distance of a crossing from the end of the step may be wrong by this part
/// of it. At the end itself the voltage is known.
const DOUBT: f64 = 0.25;

/// The search for the first crossing in a step. The step is solved again, always
/// from the committed time, until it ends right after the crossing. So near
/// misses leave no trace in the result.
pub(crate) struct Search {
    /// How late the step may end after a crossing.
    tolerance: f64,
    /// Excursions beyond a threshold by less than this are within the uncertainty
    /// of the solution and do not count.
    floor: f64,
    /// A step that ends here contains no crossing.
    clear: Tick,
    /// A step that ends here does; this comparator is the first to change.
    beyond: Option<(f64, usize)>,
    /// Where the present attempt was to end.
    asked: Option<f64>,
    tries: usize,
}

/// Something in a step that calls for a shorter one.
struct Finding {
    time: f64,
    /// Where to end the step instead.
    aim: Tick,
    /// The comparator that has changed by the end of the step.
    who: Option<usize>,
}

impl Search {
    /// Begin with the first proposal of a step from time `start`.
    pub fn new(start: f64, tolerance: f64, floor: f64, comparators: &mut [Comparator]) -> Search {
        for c in comparators {
            c.tried = None;
        }
        Search { tolerance, floor, clear: tick_at(start), beyond: None, asked: None, tries: 0 }
    }

    /// Examine the proposed step. Returns where the next attempt should end, or
    /// `None` if this one will do for every comparator.
    pub fn next(&mut self, sim: &Simulator, comparators: &mut [Comparator]) -> Option<f64> {
        let t0 = sim.time();
        let (end, _) = sim.proposed().expect("a step is proposed");
        let at = |s: f64| t0 + (end - t0) * s;

        let mut first: Option<Finding> = None;
        let mut found = |new: Finding| {
            if first.as_ref().is_none_or(|f| new.time < f.time) {
                first = Some(new);
            }
        };
        let mut landed = false;
        let mut expected = None;
        for (who, c) in comparators.iter_mut().enumerate() {
            let (after, apart, ways) = c.follow(sim);
            if let Some(time) = apart.sign_change(self.floor).map(at) {
                // The supply changes its sign, and the thresholds change places. Between them
                // before and after, the voltage may still pass both on the way. Look at the
                // time until then first, during which one of them decides alone.
                let aim = tick_at(time + 0.5 * self.tolerance);
                if tick_at(time) > self.clear && aim < tick_at(end) {
                    found(Finding { time, aim, who: None });
                    continue;
                }
            }
            for (state, way) in ways {
                let peak = way.peak().filter(|p| p.1 > self.floor);
                if after != state && peak.is_none() {
                    if self.beyond.is_some_and(|b| b.1 == who) {
                        expected = way.expected_zero().map(|s| c.aim(at(s), tick_at(end), self.tolerance));
                    }
                    continue;
                }
                let time = at(way.first_zero()).max(seconds(self.clear));
                let finding = if after == state {
                    c.passed = time;
                    // An engine cannot tell times apart that lie between two of its units:
                    // then the step may end anywhere up to the next one.
                    let earliest = time - DOUBT * (end - time);
                    let unit_after = c.on_grid(earliest, self.clear);
                    if end - earliest <= self.tolerance || unit_after >= tick_at(end) {
                        landed = true;
                        continue;
                    }
                    let aim = c.aim(time, self.clear, self.tolerance);
                    Finding { time, aim: if aim < tick_at(end) { aim } else { unit_after }, who: Some(who) }
                } else {
                    // It passes a threshold but is back before the end. If it really does,
                    // then where it is furthest beyond.
                    let (s, _) = peak.expect("checked above");
                    Finding { time, aim: tick_at(at(s)), who: None }
                };
                found(finding);
            }
        }

        let (guess, far) = match (first, self.beyond) {
            (Some(f), _) => {
                if let Some(who) = f.who {
                    self.beyond = Some((end, who));
                }
                (Some(f.aim), end)
            }
            // This attempt ends just before the crossing. But if the solver took a
            // shorter step than it was asked for, the rest is left to the next one.
            (None, Some((far, _))) if !landed && self.asked == Some(end) && end < far => {
                self.clear = tick_at(end);
                (expected, far)
            }
            (None, _) => return None,
        };
        let last = tick_at(far);
        let inside = |t: &Tick| *t > self.clear && *t < last;
        let middle = self.clear + last.saturating_sub(self.clear) / 2;
        let halfway = || match self.beyond {
            Some((_, who)) => {
                let unit = comparators[who].unit;
                let after = |t: Tick| Some(t.next_multiple_of(unit)).filter(inside);
                after(middle).or_else(|| after(self.clear + 1))
            }
            None => Some(middle).filter(inside),
        };
        let next = guess.filter(|_| self.tries < MAX_GUESSES).filter(inside).or_else(halfway);
        self.tries += 1;
        // With no time in between, that comparator cannot do better than `far`. The
        // others still have to be asked about a step that ends there.
        let next = next.map_or(far, seconds);
        self.asked = Some(next);
        Some(next).filter(|&t| t != end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first zero by brute force, to compare with.
    fn scan(c: &Course) -> Option<f64> {
        let at = |s: f64| if s == 1.0 { c.end } else { c.start + c.rate() * s - 4.0 * c.bow * s * s };
        let n = 200_000;
        (1..=n).map(|k| k as f64 / n as f64).find(|&s| at(s) >= 0.0)
    }

    #[test]
    fn the_first_zero_of_a_parabola_is_found_in_every_position() {
        let mut seen = [0; 3];
        for start in [-1.0, -0.3, -1e-3, -1e-9] {
            for end in [-2.0, -1e-3, 0.0, 1e-6, 0.4, 3.0] {
                for bow in [-2.0, -0.4, -1e-12, 0.0, 1e-12, 0.05, 0.4, 2.0] {
                    let c = Course { start, end, bow };
                    let there = end >= 0.0 || c.peak().is_some_and(|p| p.1 >= 0.0);
                    match (there, scan(&c)) {
                        (true, Some(s)) => {
                            assert!((c.first_zero() - s).abs() < 1e-5, "{c:?}: {} instead of {s}", c.first_zero());
                            seen[(end < 0.0) as usize] += 1;
                        }
                        (false, None) => seen[2] += 1,
                        // The scan can step over a peak that is narrower than its grid.
                        (true, None) => assert!(c.peak().unwrap().1 < 1e-6, "{c:?}"),
                        (false, Some(s)) => panic!("{c:?}: missed the zero at {s}"),
                    }
                }
            }
        }
        assert!(seen.iter().all(|&n| n > 5), "all cases must occur: {seen:?}");
    }

    fn comparator(a: A2d) -> Comparator {
        Comparator::new(&a, 0, 0, 1)
    }
    /// States after each of these voltages in turn.
    fn follow(c: &mut Comparator, volts: &[f64]) -> Vec<Logic> {
        let mut next = |v: f64| {
            c.state = c.decide(|_| v);
            c.state
        };
        volts.iter().map(|&v| next(v)).collect()
    }

    #[test]
    fn hysteresis_keeps_the_state_between_the_thresholds() {
        use Logic::{L0, L1};
        let mut c = comparator(A2d::volts(1, 0.4, 0.8));
        let states = follow(&mut c, &[0.0, 0.79, 0.8, 0.5, 0.41, 0.4, 0.6, 0.9]);
        assert_eq!(states, [L0, L0, L1, L1, L1, L0, L0, L1]);
    }

    #[test]
    fn a_single_threshold_separates_two_states() {
        use Logic::{L0, L1, X};
        let mut c = comparator(A2d::volts(1, 0.5, 0.5).initial(X));
        let (above, below) = (0.5 + 1e-16, 0.5 - 1e-16);
        // Exactly at the threshold nothing changes, or the state would alternate.
        assert_eq!(follow(&mut c, &[0.5, above, 0.5, 0.5, below, 0.5, 0.5]), [X, L1, L1, L1, L0, L0, L0]);
    }

    #[test]
    fn thresholds_follow_their_supply() {
        let a = A2d::ratio(1, Rails::nodes(2, 3), 0.25, 0.75).against(4);
        let volts = |v: f64| move |u: Unknown| [0.0, v, 0.5, 2.5, 0.1][u as usize];
        // Between 0.5 V and 2.5 V: 0.25 is 1 V and 0.75 is 2 V, seen from 0.1 V.
        let c = comparator(a);
        assert_eq!(c.decide(volts(2.09)), Logic::L0);
        assert_eq!(c.decide(volts(2.11)), Logic::L1);
        let c = comparator(a.initial(Logic::L1));
        assert_eq!(c.decide(volts(1.11)), Logic::L1);
        assert_eq!(c.decide(volts(1.09)), Logic::L0);
    }

    #[test]
    fn nothing_toggles_without_a_supply() {
        for initial in [Logic::L0, Logic::L1] {
            let c = comparator(A2d::ratio(1, Rails::nodes(GROUND, 2), 0.3, 0.7).initial(initial));
            // Input and supply both at zero: both thresholds are reached at once.
            assert_eq!(c.decide(|_| 0.0), initial);
            // Supply slightly negative: the thresholds have changed places.
            assert_eq!(c.decide(|u| if u == 2 { -0.1 } else { -0.05 }), initial);
        }
        // An input tied to the supply is 1 as soon as there is one.
        let c = comparator(A2d::ratio(1, Rails::nodes(GROUND, 2), 0.3, 0.7));
        assert_eq!(c.decide(|_| 1e-3), Logic::L1);
    }
}
