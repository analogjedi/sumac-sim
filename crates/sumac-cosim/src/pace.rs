/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! How long the next analog step may be, as far as this can be judged from
//! outside.
//!
//! The solver predicts a step from the last three points and judges it by how
//! well that went. Co-simulation ends steps at any moment, and the solver
//! concludes from a short step that went well that it may take a longer one. That
//! goes wrong in three ways:
//!
//! * Two of the points may be femtoseconds apart. What the solver then sees
//!   between them is mostly what its own iteration left unfinished, and a step of
//!   ordinary length magnifies that beyond all bounds. A step that follows such
//!   points has to start afresh, as after a corner in a waveform.
//! * The first step after a corner has no error control. It is a tenth of what the
//!   solver thinks possible, which is far too much after steps that others have
//!   ended. That step has to be held back then, but only then: it also damps what
//!   the corner has excited, and a shorter one does so less.
//! * A step many times longer than the last one trusts the slope of that one too
//!   far. In a circuit with a diode, 5 V appeared where there is never more than
//!   0.7 V, and passed as a solution. After a step that others have ended the next
//!   one may be longer by no more than the solver itself would allow.

use crate::drive::Move;
use crate::time::seconds;
use sumac_circuit::DeviceId;

/// Points closer to each other than this fraction of the step that follows are no
/// basis for it.
const CLOSE: f64 = 0.01;
/// The first step after a corner, compared to an ordinary one.
const FIRST: f64 = 0.25;
/// An ordinary step between two corners, compared to the time between them.
const BETWEEN: f64 = 0.25;
/// If two corners are closer to each other than this, the solver may take them
/// for one.
const SAME: f64 = 1e-13;
/// A step after one that others have ended, compared to that one.
const GROWTH: f64 = 2.5;

pub(crate) struct Pace {
    /// Length of an ordinary step: the last one that the solver ended by itself,
    /// or a longer one since then that it did not.
    ordinary: f64,
    /// Where the solver wants to end the present step, if nobody interferes.
    chosen: f64,
    /// The last step did not end there.
    cut: bool,
    /// The last two steps, if the next one builds on them.
    last: [f64; 2],
    /// Upper limit for the next step.
    most: f64,
    /// Corners to come: the ends of ramps that digital outputs have started, each
    /// with its source, and the next one in the waveforms of the analog sources.
    ramps: Vec<(DeviceId, f64)>,
    source: f64,
}

impl Pace {
    /// `source` is the first corner of the analog sources.
    pub fn new(source: f64) -> Pace {
        Pace {
            ordinary: 0.0,
            chosen: f64::NAN,
            cut: false,
            last: [f64::INFINITY; 2],
            most: f64::INFINITY,
            ramps: Vec::new(),
            source,
        }
    }

    /// Whether the next step, for which there is this much room, has to start
    /// afresh.
    pub fn must_start_afresh(&mut self, room: f64) -> bool {
        let likely = self.ordinary.min(room);
        let close = self.last[0].min(self.last[1]) < CLOSE * likely;
        if close {
            self.last = [f64::INFINITY; 2];
            self.limit(FIRST * likely);
        }
        close
    }
    pub fn most(&self) -> f64 {
        self.most
    }
    pub fn next_corner(&self) -> f64 {
        self.ramps.iter().map(|r| r.1).fold(self.source, f64::min)
    }
    /// The solver proposes this step, for which it had time until `limit`.
    pub fn proposed(&mut self, from: f64, to: f64, limit: f64) {
        let length = to - from;
        // It ends steps at corners too, but does not choose where they are.
        let free = to < limit && !reaches(to, self.next_corner());
        self.chosen = if free { to } else { f64::NAN };
        self.ordinary = if free { length } else { self.ordinary.max(length) };
    }
    /// `next_corner` finds the first corner of the analog sources after a time.
    /// Returns whether the step ends at a corner, so that the solver has to start
    /// afresh there.
    pub fn committed(&mut self, from: f64, to: f64, next_corner: impl Fn(f64) -> f64) -> bool {
        self.last = [to - from, self.last[0]];
        let pending = self.ramps.len();
        self.ramps.retain(|&(_, end)| !reaches(to, end));
        let mut corner = self.ramps.len() < pending;
        if reaches(to, self.source) {
            self.source = next_corner(to);
            corner = true;
        }
        if corner {
            self.corner(to);
            return true;
        }
        self.cut = to != self.chosen;
        self.most = f64::INFINITY;
        if self.cut {
            self.limit(GROWTH * (to - from));
        }
        false
    }
    /// The solver starts afresh, perhaps for a reason of its own.
    pub fn forget(&mut self) {
        self.last = [f64::INFINITY; 2];
    }
    /// Outputs start these ramps. A ramp that a new one interrupts never gets to
    /// its end, so there is no corner any more.
    pub fn ramps(&mut self, now: f64, moves: &[Move]) {
        self.ramps.retain(|&(source, _)| moves.iter().all(|m| m.0 != source));
        self.ramps.extend(moves.iter().map(|&(source, _, length)| (source, now + length)));
        self.corner(now);
    }

    /// The solver starts afresh here.
    fn corner(&mut self, now: f64) {
        self.last = [f64::INFINITY; 2];
        self.most = f64::INFINITY;
        let left = self.next_corner() - now;
        if left > SAME && BETWEEN * left < self.ordinary {
            // The solver itself takes only a tenth of that time.
            self.ordinary = BETWEEN * left;
            self.cut = false;
        } else if self.cut {
            self.limit(FIRST * self.ordinary);
        }
    }
    fn limit(&mut self, most: f64) {
        // Two events may be so close that nothing fits in between.
        self.most = most.max(seconds(1));
    }
}

/// Whether a step that ends at `t` reaches this corner: for the solver the two are one
/// if they lie in the same instant.
fn reaches(t: f64, corner: f64) -> bool {
    t >= corner - sumac_engine::instant(corner)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEVER: f64 = f64::INFINITY;

    /// Steps that begin at `from` and end at these times. The solver chose those
    /// marked true; events ended the others.
    fn steps(pace: &mut Pace, mut from: f64, ends: &[(f64, bool)]) {
        for &(to, chosen) in ends {
            pace.proposed(from, to, if chosen { NEVER } else { to });
            pace.committed(from, to, |_| NEVER);
            from = to;
        }
    }

    #[test]
    fn the_last_bit_of_the_way_to_a_corner_is_no_ordinary_step() {
        // Ordinary steps take 1 ns. An event 2 fs before the corner leaves 2 fs.
        let mut pace = Pace::new(4e-9);
        let end = 4e-9 - 2e-15;
        steps(&mut pace, 1e-9, &[(2e-9, true), (3e-9, true), (end, false), (4e-9, true)]);
        assert!((0.24e-9..0.26e-9).contains(&pace.most()), "{:e}", pace.most());
    }

    #[test]
    fn the_solver_may_round_a_corner_differently() {
        let corner = 3e-9f64;
        for k in [-3, 0, 3] {
            let mut pace = Pace::new(corner);
            let there = f64::from_bits((corner.to_bits() as i64 + k) as u64);
            // The solver is left alone at first. Two samples make it think that it
            // may take a long step, and then comes the corner.
            steps(&mut pace, 0.0, &[(1e-9, true), (1.5e-9, false), (2e-9, false), (there, true)]);
            assert_eq!(pace.next_corner(), NEVER);
            assert!((0.24e-9..0.26e-9).contains(&pace.most()), "{k} bits off: {:e}", pace.most());
        }
    }

    #[test]
    fn a_ramp_that_is_interrupted_has_no_end() {
        let mut pace = Pace::new(NEVER);
        pace.ramps(1e-9, &[(0, 1.0, 5e-9), (1, 1.0, 4e-9)]);
        assert_eq!(pace.next_corner(), 1e-9 + 4e-9);
        // The second source turns back. The first one goes on.
        pace.ramps(2e-9, &[(1, 0.0, 9e-9)]);
        assert_eq!(pace.next_corner(), 1e-9 + 5e-9);
    }

    #[test]
    fn no_limit_is_shorter_than_a_femtosecond() {
        // After 1 s, two times differ by at least 0.2 fs.
        let bit = f64::EPSILON;
        let mut pace = Pace::new(NEVER);
        steps(&mut pace, 1.0, &[(1.0 + bit, true), (1.0 + 2.0 * bit, false)]);
        assert_eq!(pace.most(), 1e-15);
        pace.ramps(1.0 + 2.0 * bit, &[(0, 1.0, 1e-14)]);
        assert_eq!(pace.most(), 1e-15);
        assert!(1.0 + pace.most() > 1.0);
    }

    #[test]
    fn a_solver_left_alone_is_not_limited() {
        // Steps grow by 2.5 at most, end at a corner, and start again small.
        let mut pace = Pace::new(2e-9);
        let mut from = 0.0;
        for to in [0.4e-9, 1.4e-9, 1.999e-9, 2e-9, 2.0001e-9, 2.00035e-9, 2.0009e-9, 2.0011e-9] {
            assert!(!pace.must_start_afresh(NEVER) && pace.most() == NEVER, "step to {to:e}");
            pace.proposed(from, to, NEVER);
            pace.committed(from, to, |_| NEVER);
            from = to;
        }
    }
}
