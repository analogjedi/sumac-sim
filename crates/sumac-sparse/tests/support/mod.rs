/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Random circuits and an independent way to solve them.
#![allow(dead_code)]

use sumac_num::{math::fma, C64};
use sumac_sparse::{Pattern, Scalar};

pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    /// Evenly distributed between 0 and 1.
    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
    /// A whole number below `n`, which must not be zero.
    pub fn below(&mut self, n: usize) -> usize {
        ((self.next() >> 20) % n as u64) as usize
    }
    /// Powers of ten between two exponents are equally likely.
    pub fn decades(&mut self, from: f64, to: f64) -> f64 {
        10f64.powf(from + (to - from) * self.unit())
    }
    pub fn shuffled(&mut self, n: usize) -> Vec<u32> {
        let mut v: Vec<u32> = (0..n as u32).collect();
        for i in (1..n).rev() {
            v.swap(i, self.below(i + 1));
        }
        v
    }
}

/// One element's contribution to a matrix entry.
#[derive(Clone, Copy)]
pub struct Stamp {
    pub row: usize,
    pub col: usize,
    pub value: f64,
    /// Number of the element, or `None` for the +1 and -1 of branch equations,
    /// which never change.
    pub element: Option<usize>,
}

/// The matrix of a circuit in modified nodal analysis, element by element.
#[derive(Clone, Default)]
pub struct Circuit {
    pub n: usize,
    pub stamps: Vec<Stamp>,
    pub elements: usize,
}

impl Circuit {
    fn stamp(&mut self, row: usize, col: usize, value: f64, element: Option<usize>) {
        self.stamps.push(Stamp { row, col, value, element });
    }
    pub fn unknown(&mut self) -> usize {
        self.n += 1;
        self.n - 1
    }
    /// Conductance between two nodes, or from one node to ground.
    pub fn conductance(&mut self, a: usize, b: Option<usize>, g: f64) {
        self.transconductance(a, b, a, b, g);
    }
    /// Current from `a` to `b`, controlled by the voltage between `c` and `d`.
    pub fn transconductance(&mut self, a: usize, b: Option<usize>, c: usize, d: Option<usize>, g: f64) {
        let element = Some(self.elements);
        self.elements += 1;
        for (row, s) in [(Some(a), 1.0), (b, -1.0)] {
            for (col, t) in [(Some(c), 1.0), (d, -1.0)] {
                if let (Some(row), Some(col)) = (row, col) {
                    self.stamp(row, col, s * t * g, element);
                }
            }
        }
    }
    /// Voltage source between two nodes. Returns its branch current, whose row
    /// has a zero on the diagonal.
    pub fn voltage_source(&mut self, a: usize, b: Option<usize>) -> usize {
        let branch = self.unknown();
        for (node, s) in [(Some(a), 1.0), (b, -1.0)] {
            if let Some(node) = node {
                self.stamp(node, branch, s, None);
                self.stamp(branch, node, s, None);
            }
        }
        branch
    }
    /// Turn a voltage source into an inductor (by its own current) or into a
    /// controlled source (by another unknown).
    pub fn control(&mut self, branch: usize, by: usize, gain: f64) {
        let element = Some(self.elements);
        self.elements += 1;
        self.stamp(branch, by, -gain, element);
    }

    /// Give the unknowns and the equations other numbers.
    pub fn renumber(&mut self, row: &[u32], col: &[u32]) {
        for s in &mut self.stamps {
            s.row = row[s.row] as usize;
            s.col = col[s.col] as usize;
        }
    }

    /// Multiply the value of each element by a factor of its own.
    pub fn scale(&mut self, mut factor: impl FnMut() -> f64) {
        let factors: Vec<f64> = (0..self.elements).map(|_| factor()).collect();
        for s in &mut self.stamps {
            if let Some(e) = s.element {
                s.value *= factors[e];
            }
        }
    }

    pub fn pattern(&self) -> (Pattern, Vec<u32>) {
        let entries: Vec<(u32, u32)> = self.stamps.iter().map(|s| (s.row as u32, s.col as u32)).collect();
        Pattern::from_entries(self.n, &entries)
    }
    /// The matrix values. `make` turns each stamp into a real or complex value.
    pub fn load<T: Scalar>(&self, p: &Pattern, slot: &[u32], make: impl Fn(&Stamp) -> T) -> Vec<T> {
        let mut a = vec![T::ZERO; p.nnz()];
        for (s, &slot) in self.stamps.iter().zip(slot) {
            a[slot as usize] = a[slot as usize] + make(s);
        }
        a
    }
}

/// A random circuit of up to about `size` unknowns: conductances over many
/// decades, transistors, sources, inductors, a supply that touches everything,
/// unknowns that nothing else depends on, and parts without a connection. It may
/// have no solution.
pub fn random_circuit(size: usize, r: &mut Rng) -> Circuit {
    let mut c = Circuit::default();
    let nodes = r.below(size + 1);
    c.n = nodes;
    let parts = 1 + r.below(3);
    let peer = |i: usize, r: &mut Rng| i % parts + parts * r.below((nodes - i % parts).div_ceil(parts));
    let grounded = if r.chance(0.8) { 1.0 } else { 0.7 };
    for i in 0..nodes {
        if r.chance(grounded) {
            c.conductance(i, None, r.decades(-12.0, 0.0));
        }
        for _ in 0..r.below(3) {
            let j = peer(i, r);
            if j != i {
                c.conductance(i, Some(j), r.decades(-9.0, 3.0));
            }
        }
        if r.chance(0.3) {
            // The controlling nodes may lie in another part, which makes that
            // part independent of this one but not the reverse.
            let (g, s) = (r.below(nodes), r.below(nodes));
            c.transconductance(i, Some(peer(i, r)), g, Some(s), r.decades(-6.0, 0.0));
        }
    }
    if nodes > 0 {
        if r.chance(0.3) {
            let hub = r.below(nodes);
            for i in (0..nodes).filter(|&i| i != hub) {
                c.conductance(i, Some(hub), r.decades(-9.0, -1.0));
            }
        }
        for _ in 0..r.below(1 + nodes / 3) {
            let (a, b) = (r.below(nodes), r.below(nodes));
            let branch = c.voltage_source(a, (a != b && r.chance(0.5)).then_some(b));
            match r.below(4) {
                0 => c.control(branch, branch, r.decades(-6.0, 3.0)),
                1 => c.control(branch, r.below(nodes), r.decades(-2.0, 4.0)),
                2 if r.chance(0.3) => (0..nodes).for_each(|i| c.control(branch, i, r.decades(-3.0, 1.0))),
                _ => {}
            }
        }
    }
    for _ in 0..r.below(3) {
        let alone = c.unknown();
        c.conductance(alone, None, r.decades(-12.0, 0.0));
    }
    let row = r.shuffled(c.n);
    let col = if r.chance(0.2) { r.shuffled(c.n) } else { row.clone() };
    c.renumber(&row, &col);
    c
}

/// A chain of `stages` inverters connected by resistive wires, in the middle of
/// a transient analysis with step size `step`. A rising or falling edge has just
/// arrived at stage `front`: transistors near it conduct, those before and after
/// it are on or off for good. The pattern does not depend on `step` or `front`.
pub fn inverter_chain(stages: usize, step: f64, front: f64) -> Circuit {
    let mut c = Circuit::default();
    let supply = c.unknown();
    c.voltage_source(supply, None);
    let mut input = c.unknown();
    c.voltage_source(input, None);
    let farad = 1.0 / step;
    for k in 0..stages {
        let output = c.unknown();
        // From 0 to 1 as the edge passes. Every other stage has the opposite sign.
        let passed = 1.0 / (1.0 + ((k as f64 - front) * 2.0).exp());
        let level = if k % 2 == 0 { passed } else { 1.0 - passed };
        let switching = 4.0 * passed * (1.0 - passed);
        let on = |level: f64| 10f64.powf(-13.0 + 9.0 * level);
        for (rail, conducts, w) in [(None, level, 1.0), (Some(supply), 1.0 - level, 2.0)] {
            c.conductance(output, rail, w * (on(conducts) + 1e-5 * switching));
            c.transconductance(output, rail, input, rail, w * (1e-3 * switching + 0.1 * on(conducts)));
            c.conductance(output, rail, w * 2e-16 * farad);
            c.conductance(input, rail, w * 5e-16 * farad);
        }
        c.conductance(input, Some(output), 3e-16 * farad);
        // The wire to the next stage.
        input = output;
        for _ in 0..k % 4 {
            let next = c.unknown();
            c.conductance(input, Some(next), 0.02);
            c.conductance(next, None, 1e-15 * farad);
            input = next;
        }
    }
    c
}

/// A ring of amplifier stages, all of the same gain except the first. Each output
/// also acts back on its input a little. No single stage is remarkable, but going
/// round the ring multiplies all gains.
pub fn amplifier_ring(stages: usize, gain: f64, first_gain: f64) -> Circuit {
    let mut c = Circuit { n: stages, ..Default::default() };
    for k in 0..stages {
        let input = (k + stages - 1) % stages;
        c.conductance(k, None, 1e-5);
        c.conductance(input, Some(k), 1e-12);
        c.transconductance(k, None, input, None, 1e-5 * if k == 0 { first_gain } else { gain });
    }
    c
}

/// Largest residual of `x`, each relative to the sum of the magnitudes of the terms in
/// its equation (Oettli and Prager, Numer. Math. 6, 1964). It does not depend on how
/// rows and columns are scaled. Computed with extra precision.
pub fn backward_error<T: Number>(p: &Pattern, a: &[T], x: &[T], b: &[T], transpose: bool) -> f64 {
    let n = p.n();
    let mut r: Vec<(Twice, Twice)> = b.iter().map(|b| (Twice::new(b.re()), Twice::new(b.im()))).collect();
    let mut size: Vec<f64> = b.iter().map(|b| b.magnitude()).collect();
    for c in 0..n {
        for k in p.col(c) {
            let row = p.row_idx()[k] as usize;
            let (i, j) = if transpose { (c, row) } else { (row, c) };
            let (a, x) = (a[k], x[j]);
            r[i].0 = r[i].0.less_product(a.re(), x.re()).less_product(-a.im(), x.im());
            r[i].1 = r[i].1.less_product(a.re(), x.im()).less_product(a.im(), x.re());
            size[i] += a.magnitude() * x.magnitude();
        }
    }
    (0..n).map(|i| (r[i].0.hi.abs() + r[i].1.hi.abs()) / size[i].max(f64::MIN_POSITIVE)).fold(0.0, worse)
}

/// The larger of two errors. Unlike `f64::max` this returns one that is not a
/// number instead of hiding it.
pub fn worse(a: f64, b: f64) -> f64 {
    if a.is_nan() || b <= a { a } else { b }
}

pub fn largest<T: Scalar>(values: &[T]) -> f64 {
    values.iter().map(|v| v.magnitude()).fold(0.0, f64::max)
}

/// Magnitude of `b` minus a sum of products, computed with extra precision.
pub fn residual<T: Number>(b: T, terms: &[(T, T)]) -> f64 {
    let (mut re, mut im) = (Twice::new(b.re()), Twice::new(b.im()));
    for (a, x) in terms {
        re = re.less_product(a.re(), x.re()).less_product(-a.im(), x.im());
        im = im.less_product(a.re(), x.im()).less_product(a.im(), x.re());
    }
    re.hi.abs() + im.hi.abs()
}

/// What the tests need to know about a matrix entry besides [`Scalar`].
pub trait Number: Scalar {
    fn from_parts(re: f64, im: f64) -> Self;
    fn re(self) -> f64;
    fn im(self) -> f64;
}
impl Number for f64 {
    fn from_parts(re: f64, _: f64) -> f64 {
        re
    }
    fn re(self) -> f64 {
        self
    }
    fn im(self) -> f64 {
        0.0
    }
}
impl Number for C64 {
    fn from_parts(re: f64, im: f64) -> C64 {
        C64 { re, im }
    }
    fn re(self) -> f64 {
        self.re
    }
    fn im(self) -> f64 {
        self.im
    }
}

/// A number with twice the usual precision, as the sum of two others.
#[derive(Clone, Copy, Debug)]
pub struct Twice {
    pub hi: f64,
    pub lo: f64,
}

impl Twice {
    pub fn new(hi: f64) -> Self {
        Twice { hi, lo: 0.0 }
    }
    fn sum(a: f64, b: f64) -> Self {
        let hi = a + b;
        let t = hi - a;
        Twice { hi, lo: (a - (hi - t)) + (b - t) }
    }
    fn plus(self, o: Twice) -> Self {
        let s = Twice::sum(self.hi, o.hi);
        Twice::sum(s.hi, s.lo + self.lo + o.lo)
    }
    fn negated(self) -> Self {
        Twice { hi: -self.hi, lo: -self.lo }
    }
    fn times(self, o: Twice) -> Self {
        let hi = self.hi * o.hi;
        Twice::sum(hi, fma(self.hi, o.hi, -hi) + self.hi * o.lo + self.lo * o.hi)
    }
    fn over(self, o: Twice) -> Self {
        let q = Twice::new(self.hi / o.hi);
        let left = self.plus(q.times(o).negated());
        q.plus(Twice::new(left.hi / o.hi))
    }
    fn less_product(self, a: f64, b: f64) -> Self {
        self.plus(Twice::new(a).times(Twice::new(b)).negated())
    }
}

/// The inverse of a matrix by Gauss-Jordan elimination with the largest pivot in
/// the whole matrix at each step, in double-double arithmetic. `None` if the
/// matrix is singular.
pub struct Dense<T> {
    n: usize,
    /// By rows. A complex number takes a two by two block.
    inverse: Vec<Twice>,
    width: usize,
    kind: std::marker::PhantomData<T>,
}

impl<T: Number> Dense<T> {
    pub fn invert(p: &Pattern, a: &[T]) -> Option<Self> {
        let width = if T::from_parts(0.0, 1.0).im() == 0.0 { 1 } else { 2 };
        let n = p.n() * width;
        let mut m = vec![Twice::new(0.0); n * n];
        for c in 0..p.n() {
            for k in p.col(c) {
                let r = p.row_idx()[k] as usize;
                let (re, im) = (Twice::new(a[k].re()), Twice::new(a[k].im()));
                let (r, c) = (r * width, c * width);
                m[r * n + c] = re;
                if width == 2 {
                    m[r * n + c + 1] = im.negated();
                    m[(r + 1) * n + c] = im;
                    m[(r + 1) * n + c + 1] = re;
                }
            }
        }
        let size = m.iter().fold(0.0, |s, x| f64::max(s, x.hi.abs()));
        let (mut row_done, mut col_done) = (vec![false; n], vec![false; n]);
        let mut pivots = vec![(0, 0); n];
        for pivot in &mut pivots {
            let mut top = 0.0;
            for i in (0..n).filter(|&i| !row_done[i]) {
                for j in (0..n).filter(|&j| !col_done[j]) {
                    if m[i * n + j].hi.abs() > top {
                        (top, *pivot) = (m[i * n + j].hi.abs(), (i, j));
                    }
                }
            }
            if top <= 1e-24 * size {
                return None;
            }
            let (pi, pj) = *pivot;
            (row_done[pi], col_done[pj]) = (true, true);
            // Exchange the roles of row `pi` and column `pj`.
            let d = Twice::new(1.0).over(m[pi * n + pj]);
            m[pi * n + pj] = Twice::new(1.0);
            m[pi * n..(pi + 1) * n].iter_mut().for_each(|x| *x = x.times(d));
            let row = m[pi * n..(pi + 1) * n].to_vec();
            for i in (0..n).filter(|&i| i != pi) {
                let f = std::mem::replace(&mut m[i * n + pj], Twice::new(0.0)).negated();
                if f.hi != 0.0 {
                    for (x, &y) in m[i * n..(i + 1) * n].iter_mut().zip(&row) {
                        *x = x.plus(f.times(y));
                    }
                }
            }
        }
        // Element (i, j) now belongs to the unknown of the column that row i was
        // exchanged with, and to the equation of the row that column j was.
        let mut inverse = m.clone();
        let mut row_of = vec![0; n];
        pivots.iter().for_each(|&(i, j)| row_of[j] = i);
        for &(i, j) in &pivots {
            for c in 0..n {
                inverse[j * n + row_of[c]] = m[i * n + c];
            }
        }
        Some(Dense { n: p.n(), inverse, width, kind: std::marker::PhantomData })
    }

    /// Sum of the magnitudes in column `j` of the inverse.
    pub fn column_sum(&self, j: usize) -> f64 {
        let n = self.n * self.width;
        (0..n).map(|i| self.inverse[i * n + j * self.width].hi.abs()).sum()
    }

    /// Unknown `i` of the solution, and how much it can change when each
    /// equation is off by `error` times its given weight.
    pub fn unknown(&self, i: usize, b: &[T], transpose: bool, error: f64, weight: impl Fn(usize) -> f64) -> (T, f64) {
        let w = self.width;
        let n = self.n * w;
        let mut sum = [Twice::new(0.0); 2];
        let mut change = 0.0;
        for (j, b) in b.iter().enumerate() {
            // The transpose of a complex number's block is its conjugate, but the
            // transpose of the matrix leaves the numbers as they are.
            let (r, c) = if transpose { (j, i) } else { (i, j) };
            let re = self.inverse[r * w * n + c * w];
            let im = if w == 2 { self.inverse[(r * w + 1) * n + c * w] } else { Twice::new(0.0) };
            let (br, bi) = (Twice::new(b.re()), Twice::new(b.im()));
            sum[0] = sum[0].plus(re.times(br)).plus(im.times(bi).negated());
            sum[1] = sum[1].plus(re.times(bi)).plus(im.times(br));
            change += (re.hi.abs() + im.hi.abs()) * error * weight(j);
        }
        (T::from_parts(sum[0].hi, sum[1].hi), change)
    }
}

/// Whether rounding errors in the entries of a matrix can change some unknown by a
/// good part of itself. Rows and columns are scaled to a largest entry of about one
/// first. Such a matrix cannot be told from a singular one.
pub fn is_nearly_singular<T: Number>(p: &Pattern, a: &[T]) -> bool {
    let n = p.n();
    let mut a = a.to_vec();
    for _ in 0..30 {
        let (mut row, mut col) = (vec![0.0f64; n], vec![0.0f64; n]);
        for c in 0..n {
            for e in p.col(c) {
                let r = p.row_idx()[e] as usize;
                row[r] = row[r].max(a[e].magnitude());
                col[c] = col[c].max(a[e].magnitude());
            }
        }
        // Powers of two, which leave all digits as they are.
        let factor = |top: &f64| if *top == 0.0 { 1.0 } else { (-0.5 * top.log2()).round().exp2() };
        let (row, col): (Vec<f64>, Vec<f64>) = (row.iter().map(factor).collect(), col.iter().map(factor).collect());
        for c in 0..n {
            for e in p.col(c) {
                a[e] = a[e].times(row[p.row_idx()[e] as usize]).times(col[c]);
            }
        }
    }
    let Some(dense) = Dense::invert(p, &a) else { return true };
    let zero = vec![T::ZERO; n];
    [false, true].iter().any(|&transpose| {
        let mut size = vec![0.0; n];
        for c in 0..n {
            p.col(c).for_each(|e| size[if transpose { c } else { p.row_idx()[e] as usize }] += a[e].magnitude());
        }
        (0..n).any(|i| dense.unknown(i, &zero, transpose, 1.0, |j| size[j]).1 > 1e15)
    })
}
