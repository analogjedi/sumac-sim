/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Accepted solutions, and what they say about the next one.

/// The last few accepted points since the waveforms last had a corner, newest
/// first.
pub(crate) struct History {
    points: Vec<(f64, Vec<f64>)>,
    len: usize,
}

const DEPTH: usize = 3;

impl History {
    pub fn new(n: usize) -> History {
        History { points: vec![(0.0, vec![0.0; n]); DEPTH], len: 0 }
    }
    pub fn len(&self) -> usize {
        self.len
    }
    /// Time of point `k`, counted back from the newest.
    pub fn time(&self, k: usize) -> f64 {
        self.points[k].0
    }
    pub fn newest(&self) -> &[f64] {
        &self.points[0].1
    }
    /// The point before that one, if there are two.
    pub fn older(&self) -> &[f64] {
        &self.points[1].1
    }
    pub fn push(&mut self, t: f64, x: &[f64]) {
        self.points.rotate_right(1);
        self.points[0].0 = t;
        self.points[0].1.copy_from_slice(x);
        self.len = (self.len + 1).min(DEPTH);
    }
    /// Put another point in the place of the newest.
    pub fn replace(&mut self, t: f64, x: &[f64]) {
        self.points[0].0 = t;
        self.points[0].1.copy_from_slice(x);
    }
    /// Only the newest `n` points say something about what follows. After a
    /// corner that is one.
    pub fn keep(&mut self, n: usize) {
        self.len = self.len.min(n);
    }

    /// So many count again, as before [`History::keep`]: nothing has been pushed since.
    pub fn restore(&mut self, n: usize) {
        self.len = n;
    }

    /// Continue the polynomial through the last `order + 1` points to time `t`.
    pub fn predict(&self, order: usize, t: f64, out: &mut [f64]) {
        debug_assert!(order < self.len);
        let points = &self.points[..=order];
        combine(weights(points.iter().map(|p| p.0), t), points.iter().map(|p| &p.1[..]), out);
    }
    /// The same through one more point, given apart, and the last `order` ones.
    pub fn predict_after(&self, newest: (f64, &[f64]), order: usize, t: f64, out: &mut [f64]) {
        debug_assert!(order <= self.len && order < DEPTH);
        let points = &self.points[..order];
        let times = std::iter::once(newest.0).chain(points.iter().map(|p| p.0));
        combine(weights(times, t), std::iter::once(newest.1).chain(points.iter().map(|p| &p.1[..])), out);
    }

    /// Value of one unknown at `t`, inside the step from the newest point to
    /// `end`. `points` are left of the past, and `inner` is another known value.
    pub fn interpolate(
        &self,
        u: usize,
        points: usize,
        inner: Option<(f64, f64)>,
        end: (f64, f64),
        t: f64,
    ) -> f64 {
        let ((t0, x0), (t1, x1)) = ((self.points[0].0, self.points[0].1[u]), end);
        let linear = x0 + (x1 - x0) * ((t - t0) / (t1 - t0));
        let past = || (points > 1).then(|| (self.points[1].0, self.points[1].1[u]));
        let Some((tb, xb)) = inner.or_else(past) else { return linear };
        // Newton's form: the straight line plus a term that vanishes at both ends.
        let bend = ((x1 - x0) / (t1 - t0) - (x0 - xb) / (t0 - tb)) / (t1 - tb);
        linear + bend * (t - t0) * (t - t1)
    }
}

/// Value at `t` of the cubic through two points, each given as a time, a value and a slope.
pub fn cubic((t0, x0, p0): (f64, f64, f64), (t1, x1, p1): (f64, f64, f64), t: f64) -> f64 {
    let h = t1 - t0;
    let (s, d) = ((t - t0) / h, x1 - x0);
    x0 + s * (d + (1.0 - s) * ((1.0 - s) * (h * p0 - d) + s * (d - h * p1)))
}

/// Lagrange weights at `t` for points at the given times.
fn weights(times: impl Iterator<Item = f64>, t: f64) -> [f64; DEPTH] {
    let (mut at, mut n) = ([0.0; DEPTH], 0);
    for time in times {
        at[n] = time;
        n += 1;
    }
    let mut w = [0.0; DEPTH];
    for (i, w) in w.iter_mut().enumerate().take(n) {
        *w = (0..n).filter(|&k| k != i).map(|k| (t - at[k]) / (at[i] - at[k])).product();
    }
    w
}

fn combine<'a>(w: [f64; DEPTH], points: impl Iterator<Item = &'a [f64]>, out: &mut [f64]) {
    let mut all = [&[][..]; DEPTH];
    let n = points.zip(&mut all).map(|(p, a)| *a = p).count();
    match n {
        1 => out.copy_from_slice(all[0]),
        2 => {
            for ((o, a), b) in out.iter_mut().zip(all[0]).zip(all[1]) {
                *o = w[0] * a + w[1] * b;
            }
        }
        _ => {
            for (((o, a), b), c) in out.iter_mut().zip(all[0]).zip(all[1]).zip(all[2]) {
                *o = w[0] * a + w[1] * b + w[2] * c;
            }
        }
    }
}
