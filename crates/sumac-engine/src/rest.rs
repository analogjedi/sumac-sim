/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Whether a state can stand: which natural frequencies of the circuit grow there.
//!
//! With `G` and `C`, the derivatives of currents and charges at a state, a small deviation moves
//! as `v exp(s t)` where `det(G + s C) = 0`. The state cannot stand if such an `s` has a positive
//! real part.
//!
//! How many there are follows from the change of the argument of the determinant along a contour
//! around the right half plane, without finding a single one (the argument principle, as in
//! Nyquist's criterion). The argument of a determinant is the sum of those of the pivots. As one
//! number it cannot be followed: with a thousand RC sections it turns hundreds of times. Each
//! pivot by itself is a ratio of two minors and turns seldom, so a few samples for each decade are
//! enough, and more only where a pivot turns fast: at resonances and in loops with gain.
//!
//! The count is no proof. Two sharp resonances between two samples may turn a pivot once round,
//! and no argument shows it. So nothing is said and nothing done on a count alone: every growing
//! mode is found by inverse iteration as well. That gives its frequency, its rate and the nodes
//! that swing, and none can be found that is not there.

mod state;
mod watch;
mod words;

pub use state::{Growing, Stability, Verdict};
pub(crate) use watch::Watch;

use crate::Cancel;
use sumac_num::{math, real, C64};
use sumac_sparse::{Lu, Pattern, Refactored, Settings, Stats, Symbolic};
use std::cmp::Ordering;
use std::f64::consts::{LN_10, PI};
use std::sync::Arc;

/// The contour leans to the right of the imaginary axis by this part of the frequency. A tank
/// without loss lies on the axis itself, where no arithmetic knows the side. What needs more
/// than 1.6e8 periods to grow by a factor of e is not said to grow.
pub(crate) const LEAN: f64 = 1e-9;
/// The contour begins and ends at these distances from the origin, in rad/s. Below the first a
/// mode takes more than a quarter of an hour. The fastest growing one in 1,700 small circuits and
/// the benchmark has 4e11 rad/s, a loop of a comparator.
pub(crate) const INNER: f64 = 1e-3;
const OUTER: f64 = 1e16;
/// It ends earlier where a pivot drowns: where 47 uF, which count for 5e10 S at 1e15 rad/s, are added
/// to what a megohm to ground conducts, the sign of what is left is as good as thrown. The large
/// linear capacitors are kept out of such sums, see [`state::Derivatives`], but not a capacitance that
/// belongs to a device. A pivot has drowned if it is no larger than so many units of rounding of the
/// largest capacitance. The contour then comes in to where the pivot is larger than the second number
/// of them, by a decade at least, but nothing is decided if it had to end below the third, 1.6 GHz.
const DROWNED: f64 = 1e6 * f64::EPSILON;
const DRY: f64 = 1e5 * f64::EPSILON;
const REACH: f64 = 1e10;
/// From here on, 160 GHz, a contour that came in says enough to say no more about it.
const ENOUGH: f64 = 1e12;
/// Samples for each decade of the frequency, and pieces of each quarter circle, to begin with.
/// How far a pivot may turn decides what is found, and not these: with 4 for each decade the count
/// takes three times the work and finds the same.
const PER_DECADE: f64 = 1.0;
const ARC: usize = 4;
/// No pivot may turn by more than this between two samples, or there is one more between them.
const TURN: f64 = 0.25 * PI;
/// So often is an interval halved: a decade then has shrunk to 2e-12, where double precision ends.
const DEPTH: i32 = 40;
/// Between the intervals before and after one, the slope of the logarithm of a pivot's size over
/// that of the frequency may change by this over the length of the one between. One resonance
/// changes it by 2, two of them by 4.
const BEND: f64 = 4.0;
/// Two neighbours are factored again so many times until both have the same choice of pivots.
const AGAIN: usize = 6;
/// A sum of turns is a whole number of half turns to this, or something has gone wrong.
const WHOLE: f64 = 0.01;
/// The argument falls by at least this where a growing mode is looked for.
const FALL: f64 = 0.05;
/// A mode close to the left of the axis is worth watching if the argument rises there by more
/// than this for a factor of e in frequency, which is a quality above 5, ...
const RISE: f64 = 10.0;
/// ... and so many of them are looked for, the sharpest first, ...
const RISES: usize = 8;
/// ... and it has a real part below this part of its frequency.
const NEAR: f64 = 0.1;
/// A mode satisfies its equations to this part of their terms.
const RESIDUAL: f64 = 1e-8;
/// What moves by less than this part of the largest may be nothing but rounding, seen from there: some
/// units of the last place are [`RESIDUAL`] of it.
const FLOOR: f64 = 1e-7;
/// Nothing is left to gain below this, nor if the frequency moves by less than that part.
const EXACT: f64 = 1e-11;
const STILL: f64 = 1e-13;
/// It is clear which mode it will be when the estimate moves by less than this part of its distance
/// from where the search began. With 0.05, 22 of 19,200 random networks kept a growing mode without
/// a name, with 0.005 it is 15.
const SETTLED: f64 = 0.005;
/// Iterations for one mode, each with two solutions.
const ITERATIONS: usize = 60;
/// And for one beside the axis. What is not found so soon is not sharp.
const SHARP: usize = 20;
/// A mode that is known is found again from this part of its frequency beside its last place, with
/// so many iterations, to this residual. It is lost if it is farther away than that part.
const BESIDE: f64 = 1e-3;
const FEW: usize = 12;
const ROUGH: f64 = 1e-6;
const MOVED: f64 = 0.2;
/// The search for a mode whose place is known to many digits starts from this part of it beside.
const NEXT: f64 = 1e-6;
/// Each solution of that search is improved so often. What small terms lack beside large ones comes
/// with the second and the third.
const IMPROVED: usize = 3;
/// Modes closer to each other than this part of their size are one.
const SAME: f64 = 1e-6;
/// What has a smaller imaginary part than this does not oscillate.
const REAL: f64 = 1e-7;
/// Where to look for the modes of a ring, one direction after the other: near the imaginary axis,
/// as a crystal's, away from it, as those of a ring of inverters, and on the real axis.
const DIRECTIONS: [(f64, f64); 4] = [(LEAN, 1.0), (0.5, 0.8), (0.8, 0.5), (1.0, 0.0)];
/// A ring is taken apart before anything is looked for if it is wider than a decade, and no more
/// if it is as narrow as this. Both are differences of logarithms.
const WIDE: f64 = 1.01 * LN_10;
const THIN: f64 = 1e-3;
/// From one place so many modes are found in vain, those that do not grow, before the next place.
const IN_VAIN: usize = 3;
/// To find the modes that have been counted takes at most as many factorizations as the count,
/// and this many.
const NAMING: usize = 100;
/// If there is no count, modes are looked for in so many places where the argument fell.
const TRIED: usize = 8;
/// Units of rounding that each entry of the matrix may be off, in the test of whether rounding
/// alone could have moved a mode across the contour.
const ROUNDED: f64 = 16.0 * f64::EPSILON;

/// The equations around one state. Unknowns count from zero: ground is left out.
#[derive(Clone, Copy)]
pub(crate) struct Linear<'a> {
    pub pattern: &'a Pattern,
    pub g: &'a [f64],
    pub c: &'a [f64],
    /// The largest capacitance between nodes.
    pub largest: f64,
}

impl Linear<'_> {
    /// `(a G + b C) x`, or with the transposed matrices.
    fn apply(&self, a: C64, b: C64, transposed: bool, x: &[C64], y: &mut [C64]) {
        y.fill(C64::ZERO);
        for col in 0..self.pattern.n() {
            for k in self.pattern.col(col) {
                let row = self.pattern.row_idx()[k] as usize;
                let m = a * self.g[k] + b * self.c[k];
                if transposed {
                    y[col] += m * x[row];
                } else {
                    y[row] += m * x[col];
                }
            }
        }
    }
    /// By which part of the sizes of its terms an equation of `(G + s C) v = 0` is wrong, the worst of
    /// them. Where nothing moves, what rounding leaves of `v` must not count, so there is a floor for
    /// the sizes.
    fn wrong(&self, s: C64, v: &[C64]) -> f64 {
        let (mut sum, mut size) = (vec![C64::ZERO; v.len()], vec![0.0; v.len()]);
        let floor = FLOOR * v.iter().map(|v| v.abs()).fold(0.0, math::max);
        for (col, &v) in v.iter().enumerate() {
            for k in self.pattern.col(col) {
                let row = self.pattern.row_idx()[k] as usize;
                let (g, c) = (v * self.g[k], s * v * self.c[k]);
                sum[row] += g + c;
                size[row] += g.abs() + c.abs() + floor * (self.g[k].abs() + s.abs() * self.c[k].abs());
            }
        }
        sum.iter().zip(&size).filter(|t| *t.1 > 0.0).map(|(sum, size)| sum.abs() / size).fold(0.0, math::max)
    }
    /// How far rounding of the entries may move the mode `s`, times `|w C v|`.
    fn rounding(&self, s: C64, v: &[C64], w: &[C64]) -> f64 {
        let size = s.abs();
        let (v, w): (Vec<f64>, Vec<f64>) = v.iter().zip(w).map(|(v, w)| (v.abs(), w.abs())).unzip();
        let mut sum = 0.0;
        for col in 0..self.pattern.n() {
            for k in self.pattern.col(col) {
                let row = self.pattern.row_idx()[k] as usize;
                sum += w[row] * (self.g[k].abs() + size * self.c[k].abs()) * v[col];
            }
        }
        ROUNDED * sum
    }
}

/// Factors of `G + s C`, and what they have cost.
#[derive(Default)]
pub(crate) struct Factors {
    lu: Option<Lu<C64>>,
    a: Vec<C64>,
    /// Counts the choices of pivots. Samples can be compared only within one.
    choice: u64,
    pub factorizations: usize,
    pub solutions: usize,
}

impl Factors {
    /// Returns whether it worked. The order of elimination is chosen at the first call.
    fn factor(&mut self, of: Linear, s: C64) -> bool {
        self.a.clear();
        self.a.extend(of.g.iter().zip(of.c).map(|(&g, &c)| C64::from(g) + s * c));
        self.factorizations += 1;
        if let Some(lu) = &mut self.lu {
            return match lu.refactor(&self.a) {
                Ok(done) => {
                    self.choice += u64::from(done == Refactored::Repivoted);
                    true
                }
                Err(_) => {
                    // What comes next may not be compared with what was before.
                    self.choice += 1;
                    false
                }
            };
        }
        let sample: Vec<f64> = self.a.iter().map(|v| v.abs()).collect();
        let Ok(symbolic) = Symbolic::analyze(of.pattern, Some(&sample), &Settings::default()) else { return false };
        let mut lu = Lu::new(Arc::new(symbolic));
        let done = lu.factor(&self.a).is_ok();
        if done {
            self.lu = Some(lu);
        }
        done
    }
    /// How large the factors are, if there are any.
    fn size(&self) -> Option<Stats> {
        self.lu.as_ref().map(Lu::stats)
    }
    fn solve(&mut self, transposed: bool, b: &mut [C64]) {
        self.solutions += 1;
        let lu = self.lu.as_mut().expect("nothing has been factored");
        if transposed {
            lu.solve_transpose_unchecked(b);
        } else {
            lu.solve_unchecked(b);
        }
    }
}

/// What is asked.
#[derive(Clone, Copy)]
pub(crate) struct Question<'a> {
    pub of: Linear<'a>,
    /// Modes that grow by less than this, in 1/s, do not count. The contour is moved to the right
    /// by it.
    pub least: f64,
    /// Most factorizations of the count.
    pub most: usize,
    /// Look for so many modes just left of the axis as well.
    pub beside: usize,
    pub cancel: &'a Cancel,
}

/// A natural frequency of the circuit.
#[derive(Clone)]
pub(crate) struct Mode {
    /// Rate of growth and frequency, 1/s and rad/s. The frequency is not negative, and zero for
    /// what does not oscillate.
    pub s: C64,
    /// What moves, and how much each equation counts in it.
    pub v: Vec<C64>,
    pub w: Vec<C64>,
    /// `C v` and `w C`, both divided by `w C v`: they take the mode out of any other vector.
    cv: Vec<C64>,
    cw: Vec<C64>,
    /// How far off `s` may be for rounding alone.
    rounding: f64,
}

impl Mode {
    pub fn oscillates(&self) -> bool {
        self.s.im > 0.0
    }
    /// It stands for its conjugate as well.
    fn number(&self) -> usize {
        1 + usize::from(self.oscillates())
    }
    /// Close to the axis, on whichever side.
    fn is_near(&self) -> bool {
        self.oscillates() && self.s.re.abs() < NEAR * self.s.im
    }
    /// Close enough to `m` to be what has become of it.
    fn is_from(&self, m: &Mode) -> bool {
        (self.s - m.s).abs() < MOVED * m.s.abs()
    }
    fn is(&self, s: C64) -> bool {
        (self.s - s).abs() < SAME * s.abs()
    }
}

/// What a question has found.
pub(crate) struct Answer {
    /// How many modes grow, if that could be told.
    pub count: Option<usize>,
    /// What oscillates faster than this, in rad/s, has not been counted, because rounding hides it.
    pub up_to: Option<f64>,
    /// Those that have been found. There may be fewer than were counted.
    pub growing: Vec<Mode>,
    /// Those close to the left of the axis, the sharpest first.
    pub beside: Vec<Mode>,
}

/// One sample of the contour.
struct Sample {
    /// Where, as the parameter of its piece.
    t: f64,
    s: C64,
    choice: u64,
    /// Argument of each pivot, and the logarithm of its size.
    turns: Vec<f64>,
    sizes: Vec<f64>,
}

/// The contour goes once around the right half plane, but only its upper half is walked: the
/// lower one is its mirror. `t` is the angle over that of the ray, or the logarithm of the radius.
#[derive(Clone, Copy)]
enum Piece {
    Ray,
    /// Around the origin at this radius, from the real axis to the ray.
    Arc(f64),
    /// And back to the real axis, `t` from -1 to 0.
    Back(f64),
}

/// A part of the ray where the sum of the arguments changes: between these two radii, and by how
/// much.
type Place = (f64, f64, f64);

struct Walk<'a> {
    q: Question<'a>,
    f: &'a mut Factors,
    /// Factorizations when it began.
    before: usize,
    inner: f64,
    outer: f64,
    /// Where a pivot would not have drowned, if the contour could not be followed because one has.
    dry: Option<f64>,
    /// The samples of the ray, each with the logarithm of its radius and the sum of all turns up
    /// to it.
    ray: Vec<(f64, f64)>,
    falls: Vec<Place>,
    /// How steeply for a factor of e in frequency.
    rises: Vec<Place>,
}

/// The part of the right half plane between two radii, given by their logarithms.
#[derive(Clone, Copy)]
struct Ring {
    from: f64,
    to: f64,
    /// How far the arguments turn on both arcs, from the real axis to the ray.
    inner: f64,
    outer: f64,
    /// So many modes it holds.
    count: usize,
}

/// An angle between -pi and pi.
fn wrapped(a: f64) -> f64 {
    let a = a % (2.0 * PI);
    if a > PI {
        a - 2.0 * PI
    } else if a <= -PI {
        a + 2.0 * PI
    } else {
        a
    }
}

impl Walk<'_> {
    fn place(&self, piece: Piece, t: f64) -> C64 {
        let on_ray = |r: f64| C64::new(self.q.least + LEAN * r, r);
        let on_arc = |r: f64, t: f64| match t {
            0.0 => C64::from(self.q.least + r),
            1.0 => on_ray(r),
            _ => {
                let angle = t * real::atan2(1.0, LEAN);
                C64::new(self.q.least + r * real::cos(angle), r * real::sin(angle))
            }
        };
        match piece {
            Piece::Ray => on_ray(real::exp(t)),
            Piece::Arc(r) => on_arc(r, t),
            Piece::Back(r) => on_arc(r, -t),
        }
    }

    fn may_go_on(&self) -> bool {
        self.f.factorizations - self.before < self.q.most && !self.q.cancel.is_requested()
    }

    /// Factor at the place of a sample, for the first time or once more.
    fn take(&mut self, sample: &mut Sample) -> Option<()> {
        if !self.may_go_on() {
            return None;
        }
        if !self.f.factor(self.q.of, sample.s) {
            // Nothing but rounding is left of a pivot.
            self.dry = Some(sample.s.abs());
            return None;
        }
        sample.choice = self.f.choice;
        sample.turns.clear();
        sample.sizes.clear();
        for p in self.f.lu.as_ref()?.inverse_pivots() {
            sample.turns.push(-p.arg());
            sample.sizes.push(-real::ln(p.abs()));
        }
        sample.turns.iter().chain(&sample.sizes).all(|v| v.is_finite()).then_some(())
    }

    fn sample(&self, piece: Piece, t: f64) -> Sample {
        // No choice of pivots has this number: it has not been taken yet.
        Sample { t, s: self.place(piece, t), choice: u64::MAX, turns: Vec::new(), sizes: Vec::new() }
    }

    /// Bring two neighbours to one choice of pivots.
    fn pair(&mut self, a: &mut Sample, b: &mut Sample) -> Option<()> {
        for s in [&mut *a, &mut *b] {
            if s.choice != self.f.choice || s.turns.is_empty() {
                self.take(s)?;
            }
        }
        for _ in 0..AGAIN {
            match a.choice.cmp(&b.choice) {
                Ordering::Equal => return Some(()),
                Ordering::Less => self.take(a)?,
                Ordering::Greater => self.take(b)?,
            }
        }
        (a.choice == b.choice).then_some(())
    }

    /// Follow the arguments of all pivots along one piece from the sample `first` to `t1`, with so
    /// many equal parts to begin with. Returns all samples, each but the first with how far the sum
    /// has turned since the one before, or nothing if they cannot be followed.
    fn follow(&mut self, piece: Piece, first: Sample, t1: f64, parts: usize) -> Option<Path> {
        let t0 = first.t;
        let part = (t1 - t0) / parts as f64;
        let narrow = part * real::powi(0.5, DEPTH);
        let mut at = vec![first];
        at.extend((1..=parts).map(|k| self.sample(piece, if k == parts { t1 } else { t0 + part * k as f64 })));
        // For each interval how far the sum has turned in it, once that is known.
        let mut turned: Vec<Option<f64>> = vec![None; parts];
        loop {
            let mut i = 0;
            while i < turned.len() {
                if turned[i].is_none() {
                    let (left, right) = at.split_at_mut(i + 1);
                    let (a, b) = (&mut left[i], &mut right[0]);
                    if self.pair(a, b).is_none() {
                        if let Piece::Ray = piece {
                            self.keep_falls(&at, &turned);
                        }
                        return None;
                    }
                    let (mut sum, mut most) = (0.0, 0.0);
                    for (x, y) in a.turns.iter().zip(&b.turns) {
                        let d = wrapped(y - x);
                        sum += d;
                        most = math::max(most, d.abs());
                    }
                    if most > TURN {
                        if b.t - a.t <= narrow {
                            self.dry = self.dry_place(&at[i], &at[i + 1]);
                            if let (Piece::Ray, None) = (piece, self.dry) {
                                self.keep_falls(&at, &turned);
                            }
                            return None;
                        }
                        self.halve(piece, i, &mut at, &mut turned);
                        continue;
                    }
                    turned[i] = Some(sum);
                }
                i += 1;
            }
            // Two resonances within an interval turn a pivot once round, which no argument shows.
            // Its size does.
            let bent: Vec<usize> = (1..turned.len().saturating_sub(1))
                .filter(|&i| at[i + 1].t - at[i].t > narrow && is_bent(&at[i - 1..i + 3]))
                .collect();
            if bent.is_empty() {
                break;
            }
            for &i in bent.iter().rev() {
                self.halve(piece, i, &mut at, &mut turned);
            }
        }
        let turned = turned.into_iter().flatten().collect();
        Some(Path { at, turned })
    }

    /// Where the pivot that turns most between two neighbours is more than rounding, if it is not here.
    /// Beyond [`ENOUGH`] a pivot that cannot be followed is taken for that, whatever its size.
    fn dry_place(&self, a: &Sample, b: &Sample) -> Option<f64> {
        let turn = |k: usize| wrapped(b.turns[k] - a.turns[k]).abs();
        let most = (0..a.turns.len()).max_by(|&k, &l| turn(k).total_cmp(&turn(l)))?;
        let pivot = real::exp(math::min(a.sizes[most], b.sizes[most]));
        let is_drowned = pivot < DROWNED * self.q.of.largest * b.s.abs();
        if is_drowned {
            return Some(pivot / (DRY * self.q.of.largest));
        }
        let at = a.s.abs();
        (at > ENOUGH).then_some(0.3 * at)
    }

    /// The count ends here without an answer. Where the argument fell until now there is something
    /// to find all the same.
    fn keep_falls(&mut self, at: &[Sample], turned: &[Option<f64>]) {
        for (ends, turned) in at.windows(2).zip(turned) {
            if let Some(turned) = turned.filter(|t| *t < -FALL) {
                self.falls.push((real::exp(ends[0].t), real::exp(ends[1].t), turned));
            }
        }
    }

    fn halve(&self, piece: Piece, i: usize, at: &mut Vec<Sample>, turned: &mut Vec<Option<f64>>) {
        let middle = self.sample(piece, 0.5 * (at[i].t + at[i + 1].t));
        at.insert(i + 1, middle);
        turned[i] = None;
        turned.insert(i + 1, None);
    }

    /// The modes right of the contour, as far out as it can be followed.
    fn count(&mut self) -> Option<Ring> {
        loop {
            self.dry = None;
            let ring = self.count_within();
            let Some(dry) = self.dry.filter(|_| ring.is_none() && self.outer > REACH) else { return ring };
            self.outer = math::max(math::min(0.1 * self.outer, dry), REACH);
            self.before = self.f.factorizations;
            self.ray.clear();
            self.falls.clear();
            self.rises.clear();
        }
    }

    fn count_within(&mut self) -> Option<Ring> {
        let (from, to) = (real::ln(self.inner), real::ln(self.outer));
        if self.f.lu.is_none() && !self.f.factor(self.q.of, C64::from(self.q.least + (self.inner * OUTER).sqrt())) {
            return None;
        }
        let first = self.sample(Piece::Arc(self.inner), 0.0);
        let mut path = self.follow(Piece::Arc(self.inner), first, 1.0, ARC)?;
        let (inner, corner) = (path.sum(), path.at.pop()?);
        let parts = ((to - from) / LN_10 * PER_DECADE - 1e-9).ceil().max(1.0) as usize;
        let mut path = self.follow(Piece::Ray, Sample { t: from, ..corner }, to, parts)?;
        let mut sum = 0.0;
        self.ray.push((from, 0.0));
        for (ends, &turned) in path.at.windows(2).zip(&path.turned) {
            let (a, b) = (ends[0].t, ends[1].t);
            sum += turned;
            self.ray.push((b, sum));
            if turned < -FALL {
                self.falls.push((real::exp(a), real::exp(b), turned));
            }
            let steep = turned / (b - a);
            if turned > FALL && steep > RISE {
                self.rises.push((real::exp(a), real::exp(b), steep));
            }
        }
        let corner = path.at.pop()?;
        let back = self.follow(Piece::Back(self.outer), Sample { t: -1.0, ..corner }, 0.0, ARC)?;
        self.ring(from, to, inner, -back.sum())
    }

    /// The ring between two samples of the ray whose arcs are known.
    fn ring(&self, from: f64, to: f64, inner: f64, outer: f64) -> Option<Ring> {
        let sum = |at: f64| self.ray.iter().find(|r| r.0 == at).map(|r| r.1);
        // Clockwise around it: once round for each mode, and half of that on the upper half.
        let z = (outer - inner - (sum(to)? - sum(from)?)) / PI;
        let whole = z.round();
        ((z - whole).abs() < WHOLE && whole >= 0.0).then_some(Ring { from, to, inner, outer, count: whole as usize })
    }

    /// Two rings instead of one, which meet at the sample of the ray that is nearest to the middle,
    /// or at a new one.
    fn split(&mut self, r: Ring) -> Option<[Ring; 2]> {
        let middle = 0.5 * (r.from + r.to);
        let within = self.ray.iter().map(|a| a.0).filter(|&t| t > r.from && t < r.to);
        let known = within.min_by(|a, b| (a - middle).abs().total_cmp(&(b - middle).abs()));
        let at = match known {
            Some(t) => t,
            None => {
                let first = self.sample(Piece::Ray, r.from);
                let turned = self.follow(Piece::Ray, first, middle, 1)?.sum();
                let k = self.ray.iter().position(|a| a.0 == r.from)?;
                self.ray.insert(k + 1, (middle, self.ray[k].1 + turned));
                middle
            }
        };
        let arc = Piece::Arc(real::exp(at));
        let first = self.sample(arc, 0.0);
        let between = self.follow(arc, first, 1.0, ARC)?.sum();
        Some([self.ring(r.from, at, r.inner, between)?, self.ring(at, r.to, between, r.outer)?])
    }
}

/// A piece of the contour that has been followed.
struct Path {
    at: Vec<Sample>,
    /// How far the sum of all arguments turns from each sample to the next.
    turned: Vec<f64>,
}

impl Path {
    fn sum(&self) -> f64 {
        self.turned.iter().sum()
    }
}

/// Whether the size of a pivot bends between the outer two of four neighbours by more than one
/// resonance in the middle explains. Nothing is known if they have different pivots.
fn is_bent(four: &[Sample]) -> bool {
    let [p, a, b, n] = four else { unreachable!("four samples") };
    if [p, a, n].iter().any(|s| s.choice != b.choice) {
        return false;
    }
    let (before, own, after) = (a.t - p.t, b.t - a.t, n.t - b.t);
    (0..a.sizes.len()).any(|k| {
        let bend = (n.sizes[k] - b.sizes[k]) / after - (a.sizes[k] - p.sizes[k]) / before;
        (bend * own).abs() > BEND
    })
}

fn norm(x: &[C64]) -> f64 {
    x.iter().map(|v| v.norm_sq()).sum::<f64>().sqrt()
}

/// Without conjugating either of them.
fn dot(x: &[C64], y: &[C64]) -> C64 {
    x.iter().zip(y).fold(C64::ZERO, |s, (a, b)| s + *a * *b)
}

/// Where the dice begin: any number but zero will do.
const SEED: u64 = 0x9E37_79B9_7F4A_7C15;

/// Always the same numbers, between -0.5 and 0.5 (Marsaglia's xorshift).
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64 - 0.5
    }
    fn vector(&mut self, n: usize) -> Vec<C64> {
        (0..n).map(|_| C64::new(self.next(), self.next())).collect()
    }
}

/// How to look for the mode nearest to a place.
struct Search<'a> {
    from: C64,
    /// Go on from the estimate once it is clear which mode it will be.
    moves: bool,
    iterations: usize,
    /// Vectors to begin with, if they are known from before.
    start: Option<(&'a [C64], &'a [C64])>,
    /// These are taken out: the nearest of the others is wanted.
    but: &'a [Mode],
    residual: f64,
}

/// Inverse iteration with both vectors: `v <- (G + s0 C)^-1 C v` and the same for `w` with the
/// transposed matrices. The quotient of both, `-(w G v) / (w C v)`, is right to second order.
fn nearest(of: Linear, f: &mut Factors, search: &Search) -> Option<Mode> {
    let n = of.pattern.n();
    if !f.factor(of, search.from) {
        return None;
    }
    let mut dice = Dice(SEED);
    // Without vectors to begin with, any currents are as good as others. Any voltages are not: 1000 F
    // that were charged to one of them outweigh what swings by 1e13, and the search settles for a mode
    // that hardly moves.
    let (mut v, mut w) = match search.start {
        Some((v, w)) => (v.to_vec(), w.to_vec()),
        None => (dice.vector(n), dice.vector(n)),
    };
    let (mut t, mut gv, mut cv) = (vec![C64::ZERO; n], vec![C64::ZERO; n], vec![C64::ZERO; n]);
    let mut last: Option<C64> = None;
    let (mut may_move, mut but) = (search.moves, search.but);
    let mut found = None;
    for k in 0..search.iterations {
        for (x, transposed) in [(&mut v, false), (&mut w, true)] {
            if k == 0 && search.start.is_none() {
                t.copy_from_slice(x);
            } else {
                of.apply(C64::ZERO, C64::ONE, transposed, x, &mut t);
            }
            f.solve(transposed, &mut t);
            for m in but {
                let (own, other) = if transposed { (&m.w, &m.cv) } else { (&m.v, &m.cw) };
                let part = dot(other, &t);
                t.iter_mut().zip(own).for_each(|(t, o)| *t -= part * *o);
                if m.oscillates() {
                    let part = other.iter().zip(&t).fold(C64::ZERO, |s, (a, b)| s + a.conj() * *b);
                    t.iter_mut().zip(own).for_each(|(t, o)| *t -= part * o.conj());
                }
            }
            let size = norm(&t);
            if !(size > 0.0 && size.is_finite()) {
                return None;
            }
            x.iter_mut().zip(&t).for_each(|(x, t)| *x = *t * (1.0 / size));
        }
        of.apply(C64::ONE, C64::ZERO, false, &v, &mut gv);
        of.apply(C64::ZERO, C64::ONE, false, &v, &mut cv);
        let below = dot(&w, &cv);
        if below == C64::ZERO {
            continue;
        }
        let s = -(dot(&w, &gv) / below);
        let moved = last.map_or(f64::INFINITY, |l| (s - l).abs());
        last = Some(s);
        let rest = gv.iter().zip(&cv).map(|(g, c)| (*g + s * *c).norm_sq()).sum::<f64>().sqrt();
        let residual = rest / math::max(norm(&gv) + s.abs() * norm(&cv), f64::MIN_POSITIVE);
        found = (residual < search.residual).then_some((s, below));
        if residual < EXACT || (moved < STILL * s.abs() && k > 2) {
            break;
        }
        if may_move && k >= 3 && moved < SETTLED * (s - search.from).abs() {
            // Close to it, where the others are far away and need not be taken out any more, which
            // is no more exact than they are. Not onto it: nothing could be solved.
            (may_move, but) = (false, &[]);
            if !f.factor(of, s + (s - search.from) * 1e-3) && !f.factor(of, search.from) {
                return None;
            }
        }
    }
    let (mut s, below) = found.filter(|f| f.0.re.is_finite() && f.0.im.is_finite())?;
    if s.im.abs() <= REAL * s.abs() {
        s.im = 0.0;
    }
    let (mut cw, one) = (vec![C64::ZERO; n], C64::ONE / below);
    of.apply(C64::ZERO, C64::ONE, true, &w, &mut cw);
    cv.iter_mut().chain(&mut cw).for_each(|x| *x = *x * one);
    if s.im < 0.0 {
        s = s.conj();
        [&mut v, &mut w, &mut cv, &mut cw].into_iter().flatten().for_each(|x| *x = x.conj());
    }
    let rounding = of.rounding(s, &v, &w) / below.abs();
    Some(Mode { s, v, w, cv, cw, rounding })
}

/// Where a mode is now that was `m` a moment ago: one factorization and a few solutions. Nothing if
/// it has moved too far to be sure that it is the same.
pub(crate) fn again(of: Linear, f: &mut Factors, m: &Mode) -> Option<Mode> {
    let from = m.s + C64::from(BESIDE * m.s.im);
    let search = Search { from, moves: false, iterations: FEW, start: Some((&m.v, &m.w)), but: &[], residual: ROUGH };
    nearest(of, f, &search).filter(|now| now.oscillates() && now.is_from(m))
}

/// Confirms natural frequencies of one pair of matrices whose places are known to many digits.
pub(crate) struct Around<'a> {
    of: Linear<'a>,
    f: Factors,
}

impl<'a> Around<'a> {
    pub fn new(pattern: &'a Pattern, g: &'a [f64], c: &'a [f64]) -> Around<'a> {
        Around { of: Linear { pattern, g, c, largest: 0.0 }, f: Factors::default() }
    }

    /// The logarithm of the size of the determinant at `s`.
    pub fn size(&mut self, s: C64) -> Option<f64> {
        self.f.lu = None;
        if !self.f.factor(self.of, s) {
            return None;
        }
        Some(self.f.lu.as_ref()?.inverse_pivots().map(|p| -real::ln(p.abs())).sum())
    }

    /// The natural frequency at `s`, with the digits that `s` lacks. None farther away than `reach` is
    /// taken. With a reach of zero there are others too close to `s` to tell them apart, and it stays.
    /// Nothing if the equations have no solution there without something that drives them, to the part
    /// `limit` of their terms.
    ///
    /// This is inverse iteration as in [`nearest`], but every equation has to hold in units of its own
    /// terms. Where a coil links two nodes with nothing but a few femtofarads, a wrong frequency would
    /// not be seen beside the volts in the equation of the coil.
    pub fn confirm(&mut self, s: C64, reach: f64, limit: f64) -> Option<C64> {
        let alone = reach > 0.0;
        // At the place itself hardly anything could be solved if it is exact.
        let beside = |s: C64| if alone { s + C64::from(NEXT * s.abs()) } else { s };
        let mut from = beside(s);
        // The pivots for another frequency could be bad ones here.
        self.f.lu = None;
        if !self.f.factor(self.of, from) {
            return Some(s);
        }
        let n = self.of.pattern.n();
        let mut dice = Dice(SEED);
        let (mut v, mut w) = (dice.vector(n), dice.vector(n));
        let (mut t, mut rest) = (vec![C64::ZERO; n], vec![C64::ZERO; n]);
        let mut best = (f64::INFINITY, s);
        for k in 0..FEW {
            for (x, transposed) in [(&mut v, false), (&mut w, true)] {
                if k == 0 {
                    t.copy_from_slice(x);
                } else {
                    self.of.apply(C64::ZERO, C64::ONE, transposed, x, &mut t);
                }
                x.copy_from_slice(&t);
                self.f.solve(transposed, x);
                for _ in 0..IMPROVED {
                    self.of.apply(C64::ONE, from, transposed, x, &mut rest);
                    rest.iter_mut().zip(&t).for_each(|(r, t)| *r = *t - *r);
                    self.f.solve(transposed, &mut rest);
                    x.iter_mut().zip(&rest).for_each(|(x, d)| *x += *d);
                }
                let size = norm(x);
                if !(size > 0.0 && size.is_finite()) {
                    return None;
                }
                x.iter_mut().for_each(|x| *x = *x * (1.0 / size));
            }
            let before = best;
            let mut look = |s: C64| {
                let wrong = self.of.wrong(s, &v);
                if wrong < best.0 {
                    best = (wrong, s);
                }
            };
            look(s);
            if alone {
                self.of.apply(C64::ONE, C64::ZERO, false, &v, &mut t);
                let above = dot(&w, &t);
                self.of.apply(C64::ZERO, C64::ONE, false, &v, &mut t);
                let mut new = -(above / dot(&w, &t));
                if s.im == 0.0 {
                    new.im = 0.0;
                }
                // What oscillates must go on doing so.
                if (new - s).abs() < reach && (new.im > 0.0) == (s.im > 0.0) {
                    look(new);
                }
            }
            if k > 1 && best.0 < limit && best.0 > 0.5 * before.0 {
                break;
            }
            // Where the first place was a bad one, each round comes closer from the last.
            if (best.1 - before.1).abs() > NEXT * s.abs() {
                from = beside(best.1);
                if !self.f.factor(self.of, from) {
                    return Some(best.1);
                }
            }
        }
        (best.0 < limit).then_some(best.1)
    }
}

/// Which modes grow at a state.
pub(crate) fn ask(q: Question, f: &mut Factors) -> Answer {
    let before = f.factorizations;
    let inner = math::max(INNER, q.least);
    let mut walk = Walk { q, f, before, inner, outer: OUTER, dry: None, ray: Vec::new(), falls: Vec::new(), rises: Vec::new() };
    let mut answer = Answer { count: None, up_to: None, growing: Vec::new(), beside: Vec::new() };
    let whole = walk.count();
    answer.count = whole.map(|w| w.count);
    // Without an answer there either the work was too much, or everything has drowned.
    answer.up_to = (walk.outer < ENOUGH && (whole.is_some() || walk.dry.is_some())).then_some(walk.outer);
    // All that have been found, whatever they do: each is found once.
    let mut all: Vec<Mode> = Vec::new();
    match whole {
        Some(whole) if whole.count > 0 => {
            let taken = walk.f.factorizations - before;
            walk.q.most = 2 * taken + NAMING;
            walk.name(whole, &mut all);
        }
        Some(_) => {}
        None => walk.name_some(&mut all),
    }
    if q.beside > 0 && whole.is_some() {
        walk.find_beside(&mut all);
    }
    let (growing, other): (Vec<Mode>, Vec<Mode>) = all.into_iter().partition(|m| walk.grows(m) == Some(true));
    answer.growing = growing;
    answer.beside = other.into_iter().filter(Mode::is_near).collect();
    answer.beside.sort_by(|a, b| (a.s.re.abs() / a.s.im).total_cmp(&(b.s.re.abs() / b.s.im)));
    answer
}

impl Walk<'_> {
    /// Whether a mode lies right of the contour. Nothing if rounding alone may have brought it
    /// there: an island that only capacitance links with the rest has a mode at zero, and what
    /// rounding makes of it may look like a slow growth.
    fn grows(&self, m: &Mode) -> Option<bool> {
        let from = m.s - C64::from(self.q.least);
        let size = from.abs();
        let by = from.re - LEAN * from.im;
        if size <= self.inner || size >= self.outer || by <= 0.0 {
            Some(false)
        } else {
            (by > m.rounding).then_some(true)
        }
    }

    /// Find the modes that have been counted, first where the sum of the arguments fell: there a
    /// crystal is found at once. What does not grow nearby may hide the fall. Then the half plane
    /// is taken apart into rings until each mode is found.
    fn name(&mut self, whole: Ring, all: &mut Vec<Mode>) {
        for (a, b, _) in self.steepest_falls() {
            if self.missing(whole, all) == 0 {
                return;
            }
            let r = (a * b).sqrt();
            self.look(C64::new(self.q.least + LEAN * r, r), whole, all);
        }
        let mut open = vec![whole];
        while let Some(ring) = open.pop() {
            if self.missing(ring, all) == 0 {
                continue;
            }
            if ring.to - ring.from < WIDE {
                let r = real::exp(0.5 * (ring.from + ring.to));
                for (re, im) in DIRECTIONS {
                    if self.missing(ring, all) > 0 {
                        self.look(C64::new(self.q.least + re * r, im * r), ring, all);
                    }
                }
            }
            if self.missing(ring, all) > 0 && ring.to - ring.from > THIN {
                // The inner one is looked at first.
                let Some([a, b]) = self.split(ring) else { continue };
                open.extend([b, a]);
            }
        }
    }

    /// The count had no answer. What is found where the argument fell grows all the same, and that
    /// is the better answer: a loop around thirty LC sections had fifteen growing pairs, and an
    /// operating point without a word.
    fn name_some(&mut self, all: &mut Vec<Mode>) {
        for (a, b, _) in self.steepest_falls().into_iter().take(TRIED) {
            if self.q.cancel.is_requested() {
                return;
            }
            let r = (a * b).sqrt();
            self.find(C64::new(self.q.least + LEAN * r, r), ITERATIONS, all);
        }
    }

    fn steepest_falls(&mut self) -> Vec<Place> {
        let mut falls = std::mem::take(&mut self.falls);
        falls.sort_by(|a, b| a.2.total_cmp(&b.2));
        falls
    }

    /// How many modes of a ring have not been found.
    fn missing(&self, ring: Ring, all: &[Mode]) -> usize {
        let (from, to) = (real::exp(ring.from), real::exp(ring.to));
        let is_within = |m: &&Mode| {
            let size = (m.s - C64::from(self.q.least)).abs();
            self.grows(m) != Some(false) && size > from && size < to
        };
        ring.count.saturating_sub(all.iter().filter(is_within).map(Mode::number).sum())
    }

    /// Find the modes nearest to a place, until none is missing in the ring or some have been
    /// found in vain.
    fn look(&mut self, from: C64, ring: Ring, all: &mut Vec<Mode>) {
        for _ in 0..IN_VAIN {
            let before = self.missing(ring, all);
            while self.missing(ring, all) > 0 {
                let missing = self.missing(ring, all);
                if !self.may_go_on() || !self.find(from, ITERATIONS, all) {
                    return;
                }
                if self.missing(ring, all) == missing {
                    break;
                }
            }
            if self.missing(ring, all) == 0 || before == 0 {
                return;
            }
        }
    }

    /// Find the mode nearest to a place that is not known yet.
    fn find(&mut self, from: C64, iterations: usize, all: &mut Vec<Mode>) -> bool {
        let search = Search { from, moves: true, iterations, start: None, but: all.as_slice(), residual: RESIDUAL };
        match nearest(self.q.of, self.f, &search) {
            Some(m) if !all.iter().any(|a| a.is(m.s)) => {
                all.push(m);
                true
            }
            _ => false,
        }
    }

    /// Find the modes that belong to the places where the sum of the arguments rises fast.
    fn find_beside(&mut self, all: &mut Vec<Mode>) {
        let mut rises = std::mem::take(&mut self.rises);
        rises.sort_by(|a, b| b.2.total_cmp(&a.2));
        for (a, b, _) in rises.into_iter().take(RISES) {
            let near = all.iter().filter(|m| self.grows(m) != Some(true) && m.is_near()).count();
            if near < self.q.beside && !self.q.cancel.is_requested() {
                self.find(C64::new(self.q.least, (a * b).sqrt()), SHARP, all);
            }
        }
    }
}
