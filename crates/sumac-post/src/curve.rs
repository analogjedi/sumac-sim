/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A signal over its scale as the straight lines through its rows, in the order of the run.

use crate::types::{Kind, Plotted, Problem, Row, Values};

/// How far beyond the data a place may lie and still mean its end, as a part of the length of
/// the data. A sweep adds its steps and may end at 1.2 less one rounding where the deck says
/// 1.2. A thousandth of a millionth is far above any rounding and far below any step.
const SLIP: f64 = 1e-9;

/// Two values that differ by less than this part of the largest are the same: a few operations
/// round by as much.
pub(crate) const ROUNDING: f64 = 4.0 * f64::EPSILON;

/// The rows of a plot that a measurement looks at.
pub(crate) struct Rows {
    /// The scale, negative where it falls along the run: it never gets smaller.
    s: Vec<f64>,
    /// 1, or -1 for a sweep downward.
    direction: f64,
    /// The rows taken from the plot; `None` when all are.
    taken: Option<Vec<usize>>,
}

/// One signal on such rows.
pub(crate) struct Curve<'a> {
    rows: &'a Rows,
    y: Vec<f64>,
    /// Of a phase, how much a whole turn is. It jumps by that when it leaves its range, and a
    /// line from one end of the range to the other would pass values that it never had. So its
    /// lines go the short way, on beyond the end of the range.
    pub turn: Option<f64>,
}

/// A step of a curve: of a phase the short way round.
pub(crate) fn short_way(step: f64, turn: Option<f64>) -> f64 {
    turn.map_or(step, |turn| step - turn * (step / turn).round())
}

impl Rows {
    /// The rows of a plot that has one curve.
    pub fn new(plot: &dyn Plotted, solved: bool) -> Result<Rows, Problem> {
        let mut curves = Rows::curves(plot, solved)?;
        match curves.len() {
            1 => Ok(curves.remove(0)),
            n => Err(Problem::new(format!("the sweep has {n} curves, and this needs one"))),
        }
    }

    /// The curves of a plot: one, or for a sweep within a sweep one for each outer value. The
    /// next begins where the scale turns back. `solved` leaves out the rows at which nothing was
    /// solved: they are there to hold what has flowed, and are no measurement of their moment.
    pub fn curves(plot: &dyn Plotted, solved: bool) -> Result<Vec<Rows>, Problem> {
        let scale = plot.scale().ok_or_else(|| Problem::new("this analysis has a single row and nothing to measure along"))?;
        let x = match (plot.real(scale), plot.complex(scale)) {
            (Some(x), _) => x.to_vec(),
            (None, Some(x)) => x.iter().step_by(2).copied().collect(),
            (None, None) => Vec::new(),
        };
        let taken: Option<Vec<usize>> = match plot.rows() {
            Some(rows) if solved => Some((0..x.len()).filter(|&k| rows.get(k) != Some(&Row::Within)).collect()),
            _ => None,
        };
        let x: Vec<f64> = match &taken {
            Some(taken) => taken.iter().map(|&k| x[k]).collect(),
            None => x,
        };
        if x.is_empty() {
            return Err(Problem::new("the analysis gave no rows"));
        }
        if x.iter().any(|x| !x.is_finite()) {
            return Err(Problem::new("the scale is not a number everywhere"));
        }
        let mut curves = Vec::new();
        let mut first = 0;
        while first < x.len() {
            let steps = || x[first..].windows(2).map(|w| w[1] - w[0]);
            let direction = steps().find(|h| *h != 0.0).map_or(1.0, f64::signum);
            let turn = steps().position(|h| h * direction < 0.0).map(|k| first + k);
            if let Some(k) = turn.filter(|_| plot.kind() != Kind::Dc) {
                return Err(Problem::new(format!("the scale turns back at {}", place(x[k], plot))));
            }
            let after = turn.map_or(x.len(), |k| k + 1);
            let part = match &taken {
                Some(taken) => Some(taken[first..after].to_vec()),
                None if after - first < x.len() => Some((first..after).collect()),
                None => None,
            };
            curves.push(Rows { s: x[first..after].iter().map(|x| x * direction).collect(), direction, taken: part });
            first = after;
        }
        Ok(curves)
    }

    /// 1, or -1 for a sweep downward.
    pub fn direction(&self) -> f64 {
        self.direction
    }

    /// The values of a signal at these rows. Of a complex signal the real part counts, and
    /// `dropped` is set if that loses something.
    pub fn curve(&self, values: &Values, all: usize, dropped: &mut bool) -> Result<Curve<'_>, Problem> {
        if values.len() != all && values.len() != 1 {
            return Err(Problem::new(format!("it has {} elements where the scale has {all}", values.len())));
        }
        if let Values::Complex(v) = values {
            *dropped |= v.iter().any(|z| z[1] != 0.0);
        }
        let one = |k: usize| values.at(k)[0];
        let y = match &self.taken {
            Some(taken) => taken.iter().map(|&k| one(k)).collect(),
            None => (0..self.s.len()).map(one).collect(),
        };
        Ok(Curve { rows: self, y, turn: None })
    }

    /// The smallest and the largest place.
    pub fn range(&self) -> (f64, f64) {
        let ends = (self.s[0] * self.direction, self.s[self.s.len() - 1] * self.direction);
        (ends.0.min(ends.1), ends.0.max(ends.1))
    }

    /// The part of the run between two places given by value, cut to the data; its first and
    /// last place, along the run.
    pub fn window(&self, from: f64, to: f64) -> Option<(f64, f64)> {
        let (low, high) = self.range();
        let (a, b) = (from.max(low), to.min(high));
        (a < b).then(|| if self.direction > 0.0 { (a, b) } else { (-b, -a) })
    }

    /// A place by value as one along the run, if the data reaches it.
    pub fn along(&self, x: f64) -> Option<f64> {
        let (low, high) = self.range();
        let slip = SLIP * (high - low);
        (x >= low - slip && x <= high + slip).then(|| x.clamp(low, high) * self.direction)
    }

    /// The value on the scale of a place along the run.
    pub fn place(&self, s: f64) -> f64 {
        // Never -0.
        s * self.direction + 0.0
    }

    /// The last row at or before a place inside the data.
    fn before(&self, s: f64) -> usize {
        self.s.partition_point(|&p| p <= s).max(1) - 1
    }
}

impl Curve<'_> {
    /// From row `k` to the next one.
    fn step(&self, k: usize) -> f64 {
        short_way(self.y[k + 1] - self.y[k], self.turn)
    }

    /// The value at a place along the run. Where the curve jumps it is that after the jump.
    pub fn at(&self, s: f64) -> f64 {
        let p = &self.rows.s;
        let k = self.rows.before(s);
        if k + 1 == p.len() || p[k] >= s {
            return self.y[k];
        }
        let part = (s - p[k]) / (p[k + 1] - p[k]);
        self.y[k] + self.step(k) * part
    }

    /// By how much more than anywhere else rounding may have moved the value at a place between
    /// two rows: the place itself is rounded, and a steep line makes much of that.
    pub fn doubt(&self, s: f64) -> f64 {
        let p = &self.rows.s;
        let k = self.rows.before(s);
        if k + 1 == p.len() || p[k] >= s {
            return 0.0;
        }
        ROUNDING * self.step(k).abs() * s.abs() / (p[k + 1] - p[k])
    }

    /// The slope at a place: that of the line it lies on. At a row it is that of the parabola
    /// through the row and its neighbours, which is the mean of the slopes of both lines, the
    /// shorter line counting more.
    pub fn slope(&self, s: f64) -> Option<f64> {
        let p = &self.rows.s;
        let line = |k: usize| {
            let h = p[k + 1] - p[k];
            (h > 0.0).then(|| (h, self.step(k) / h))
        };
        let k = self.rows.before(s);
        let after = if k + 1 < p.len() { line(k) } else { None };
        // At a jump this is no line, and the value there is that after the jump.
        let before = if p[k] == s && k > 0 { line(k - 1) } else { None };
        let slope = match (before, after) {
            (Some((h1, s1)), Some((h2, s2))) => (s1 * h2 + s2 * h1) / (h1 + h2),
            (Some((_, s)), None) | (None, Some((_, s))) => s,
            (None, None) => return None,
        };
        Some(slope * self.rows.direction)
    }

    /// The corners of the curve between two places along the run, both ends included.
    pub fn between(&self, from: f64, to: f64) -> Vec<(f64, f64)> {
        let p = &self.rows.s;
        let first = p.partition_point(|&p| p <= from);
        let after = p.partition_point(|&p| p <= to);
        let mut corners = vec![(from, self.at(from))];
        corners.extend((first..after).map(|k| (p[k], self.y[k])));
        if corners.last().is_some_and(|c| c.0 < to) {
            corners.push((to, self.at(to)));
        }
        corners
    }
}

/// The integral of a curve given by its corners.
pub(crate) fn integral(corners: &[(f64, f64)]) -> f64 {
    corners.windows(2).map(|w| (w[1].0 - w[0].0) * (w[0].1 + w[1].1) * 0.5).sum()
}

/// The integral of its square, exact for straight lines.
pub(crate) fn integral_of_square(corners: &[(f64, f64)]) -> f64 {
    let line = |w: &[(f64, f64)]| {
        let (y0, y1) = (w[0].1, w[1].1);
        (w[1].0 - w[0].0) * (y0 * y0 + y0 * y1 + y1 * y1) / 3.0
    };
    corners.windows(2).map(line).sum()
}

/// A place on the scale of a plot, for a message: `4 ms`.
pub(crate) fn place(x: f64, plot: &dyn Plotted) -> String {
    let unit = match plot.kind() {
        Kind::Tran => "s",
        Kind::Ac | Kind::Noise | Kind::Sens | Kind::Spectrum => "Hz",
        _ => plot.scale().map_or("", |k| plot.unit(k)),
    };
    crate::format::engineering(x, unit)
}
