/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The work on private unknowns, written out for the patterns that nearly all transistors have.
//!
//! [`Reduced`](crate::reduced::Reduced) eliminates the private unknowns of any device by a plan that it
//! reads as it goes. For a pattern that is known when the program is built the compiler computes the same
//! plan, and what is left is a straight line of additions and multiplications for four transistors at a
//! time, without a place looked up. The movement of the charges and their sizes are written out alike.
//!
//! No number changes: every sum has the same terms in the same order, no operation is fused in either
//! way, and the results are kept in the same places. A batch gets these functions only if the plan made
//! for it at run time is the same as the one made here (`Plan::is` in `reduced.rs`). Every other device
//! takes the general way. The last block of a batch, if it is not full, is filled up with its last
//! transistor: see [`Compiled::index`].

use sumac_device::{DeviceBatch, Unknown};
use sumac_num::{F64s, Lane};

/// Transistors at a time: a block of the BSIM4 model has as many on every platform.
pub(crate) const LANES: usize = 4;
type L = F64s<LANES>;
type Four = [f64; LANES];

/// Most local unknowns, unknowns outside, entries, entries with a capacitance, private unknowns and
/// entries that are left, of any pattern. [`FiveInside`] has 9, 4, 39, 22, 5 and 16, the most of each. The
/// lists of numbers in the macros below are as long, and it does not compile if one is not.
const N: usize = 9;
const OUTER: usize = 4;
const ENTRIES: usize = 39;
const STORING: usize = 22;
const PIVOTS: usize = 5;
const LEFT: usize = 16;
/// Most steps of an elimination and most products on one way of a substitution. [`FiveInside`] has
/// 180 and 28. What does not fit does not compile, and what is left over costs nothing.
const STEPS: usize = 192;
const PASSES: usize = 64;
/// No place.
const NONE: u8 = u8::MAX;

/// What a step of the elimination does with the sum at hand. Places are those in what is kept of the
/// elimination, or in the matrix that is left.
#[derive(Clone, Copy, PartialEq)]
enum Do {
    Nothing,
    /// Begin with an entry of the Jacobian, with its capacitance if it has any, or with zero.
    Begin(u8, bool),
    /// Take off the product of a factor and an entry in the row of a pivot.
    Less(u8, u8),
    /// It is a pivot: keep one over it.
    Pivot(u8),
    /// It is in the column of the last pivot: keep it, divided by that.
    Factor(u8),
    /// It is in the row of a pivot.
    Right(u8),
    /// It is left.
    Left(u8),
}

/// A step of the substitution on the way down, in the order of the pivots.
#[derive(Clone, Copy, PartialEq)]
enum Down {
    Nothing,
    /// Pivot number so-and-so with its unknown: keep what is left of its equation.
    Pivot(u8, u8),
    /// Take off that times a factor, whose place is given, in the equation of an unknown.
    Less(u8, u8),
}

/// A step on the way back, from the last pivot to the first.
#[derive(Clone, Copy, PartialEq)]
enum Up {
    Nothing,
    /// Begin with what was left of the equation of this pivot.
    Begin(u8),
    /// Take off the product of an entry in its row, whose place is given, and an unknown.
    Less(u8, u8),
    /// This unknown is that times the inverse at the place given.
    Found(u8, u8),
}

/// A pattern with its plan.
pub(crate) struct Pattern {
    pub entries: &'static [(u8, u8)],
    /// The entries that can have a capacitance.
    storing: &'static [(u8, u8)],
    pub n: usize,
    pub n_private: usize,
    n_outer: usize,
    /// The unknown of each pivot.
    order: [u8; PIVOTS],
    /// How many numbers are kept of the elimination of a transistor.
    pub factors: usize,
    /// Rows and columns of the entries that are left.
    n_left: usize,
    left: [(u8, u8); LEFT],
    steps: [Do; STEPS],
    down: [Down; PASSES],
    up: [Up; PASSES],
}

const fn holds(list: &[(u8, u8)], e: (u8, u8)) -> bool {
    let mut k = 0;
    while k < list.len() {
        if list[k].0 == e.0 && list[k].1 == e.1 {
            return true;
        }
        k += 1;
    }
    false
}

impl Pattern {
    /// The plan of `Plan::new` in `reduced.rs`, made by the compiler.
    const fn new(entries: &'static [(u8, u8)], storing: &'static [(u8, u8)], n: usize, n_private: usize) -> Pattern {
        let n_outer = n - n_private;
        let mut there = [[false; N]; N];
        let mut entry = [[NONE; N]; N];
        let mut k = 0;
        while k < entries.len() {
            let (r, c) = (entries[k].0 as usize, entries[k].1 as usize);
            assert!(!there[r][c]);
            there[r][c] = true;
            entry[r][c] = k as u8;
            k += 1;
        }
        // Per place, what is taken off, in the order of the pivots.
        let mut less = [[[(NONE, NONE); PIVOTS]; N]; N];
        let mut n_less = [[0usize; N]; N];
        let mut waiting = [true; N];
        let mut order = [NONE; PIVOTS];
        let (mut steps, mut at) = ([Do::Nothing; STEPS], 0);
        let (mut down, mut n_down) = ([Down::Nothing; PASSES], 0);
        // Where the inverse of each pivot is kept, and its row by columns.
        let mut inverse = [NONE; PIVOTS];
        let mut row = [[NONE; N]; PIVOTS];
        let mut kept = 0;
        macro_rules! sum {
            ($r:expr, $c:expr, $end:expr) => {{
                let e = entry[$r][$c];
                steps[at] = Do::Begin(e, e != NONE && holds(storing, ($r as u8, $c as u8)));
                at += 1;
                let mut i = 0;
                while i < n_less[$r][$c] {
                    let (f, u) = less[$r][$c][i];
                    steps[at] = Do::Less(f, u);
                    at += 1;
                    i += 1;
                }
                steps[at] = $end;
                at += 1;
            }};
        }
        let mut p = 0;
        while p < n_private {
            // The one that causes the least work goes first, as in the general plan.
            let (mut best, mut least) = (N, usize::MAX);
            let mut k = n_outer;
            while k < n {
                if waiting[k] {
                    let (mut below, mut right, mut i) = (0, 0, 0);
                    while i < n {
                        if i != k && waiting[i] {
                            below += there[i][k] as usize;
                            right += there[k][i] as usize;
                        }
                        i += 1;
                    }
                    if below * right < least {
                        (best, least) = (k, below * right);
                    }
                }
                k += 1;
            }
            let k = best;
            there[k][k] = true;
            order[p] = k as u8;
            inverse[p] = kept as u8;
            sum!(k, k, Do::Pivot(kept as u8));
            down[n_down] = Down::Pivot(p as u8, k as u8);
            n_down += 1;
            kept += 1;
            let (mut rows, mut n_rows) = ([(0usize, 0usize); N], 0);
            let mut r = 0;
            while r < n {
                if r != k && waiting[r] && there[r][k] {
                    sum!(r, k, Do::Factor(kept as u8));
                    down[n_down] = Down::Less(kept as u8, r as u8);
                    n_down += 1;
                    rows[n_rows] = (r, kept);
                    n_rows += 1;
                    kept += 1;
                }
                r += 1;
            }
            let mut c = 0;
            while c < n {
                if c != k && waiting[c] && there[k][c] {
                    sum!(k, c, Do::Right(kept as u8));
                    row[p][c] = kept as u8;
                    let mut i = 0;
                    while i < n_rows {
                        let (r, f) = rows[i];
                        there[r][c] = true;
                        less[r][c][n_less[r][c]] = (f as u8, kept as u8);
                        n_less[r][c] += 1;
                        i += 1;
                    }
                    kept += 1;
                }
                c += 1;
            }
            waiting[k] = false;
            p += 1;
        }
        let (mut left, mut n_left) = ([(NONE, NONE); LEFT], 0);
        let mut r = 0;
        while r < n_outer {
            let mut c = 0;
            while c < n_outer {
                if there[r][c] {
                    sum!(r, c, Do::Left(n_left as u8));
                    left[n_left] = (r as u8, c as u8);
                    n_left += 1;
                }
                c += 1;
            }
            r += 1;
        }
        let (mut up, mut n_up) = ([Up::Nothing; PASSES], 0);
        let mut p = n_private;
        while p > 0 {
            p -= 1;
            up[n_up] = Up::Begin(p as u8);
            n_up += 1;
            let mut c = 0;
            while c < n {
                if row[p][c] != NONE {
                    up[n_up] = Up::Less(row[p][c], c as u8);
                    n_up += 1;
                }
                c += 1;
            }
            up[n_up] = Up::Found(order[p], inverse[p]);
            n_up += 1;
        }
        Pattern { entries, storing, n, n_private, n_outer, order, factors: kept, n_left, left, steps, down, up }
    }
    /// The unknowns of the pivots, in their order.
    pub fn order(&self) -> impl Iterator<Item = usize> + '_ {
        self.order[..self.n_private].iter().map(|&k| k as usize)
    }
    /// Row and column of each entry that is left, in the order in which they are kept.
    pub fn left(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.left[..self.n_left].iter().map(|&(r, c)| (r as usize, c as usize))
    }
    /// Whether entry `e` can have a capacitance.
    pub const fn stores(&self, e: usize) -> bool {
        holds(self.storing, self.entries[e])
    }
}

/// A pattern as a type, for functions that are compiled once for each.
pub(crate) trait Known {
    const P: Pattern;
}

/// Inner ends of the channel and three nodes in the body, as with `rbodymod=1` in BSIM4. Drain, gate,
/// source and body, then the inner drain (4) and source (5), the body at the drain (6), below the channel
/// (7) and at the source (8).
pub(crate) struct FiveInside;
/// Inner ends of the channel alone: drain (4) and source (5).
pub(crate) struct TwoInside;

const FIVE: &[(u8, u8)] = &[
    (1, 1), (1, 4), (1, 5), (1, 7), (4, 1), (4, 4), (4, 5), (4, 7), (5, 1), (5, 4), (5, 5), (5, 7), (7, 1), (7, 4), (7, 5), (7, 7),
    (0, 0), (0, 4), (2, 2), (2, 5), (3, 3), (3, 6), (3, 7), (3, 8), (4, 0), (4, 6), (5, 2), (5, 8), (6, 3), (6, 4), (6, 6), (6, 7),
    (7, 3), (7, 6), (7, 8), (8, 3), (8, 5), (8, 7), (8, 8),
];
const FIVE_STORE: &[(u8, u8)] = &[
    (1, 1), (1, 4), (1, 5), (1, 7), (4, 1), (4, 4), (4, 5), (4, 7), (5, 1), (5, 4), (5, 5), (5, 7), (7, 1), (7, 4), (7, 5), (7, 7),
    (4, 6), (5, 8), (6, 4), (6, 6), (8, 5), (8, 8),
];
const TWO: &[(u8, u8)] = &[
    (1, 1), (1, 4), (1, 5), (1, 3), (4, 1), (4, 4), (4, 5), (4, 3), (5, 1), (5, 4), (5, 5), (5, 3), (3, 1), (3, 4), (3, 5), (3, 3),
    (0, 0), (0, 4), (2, 2), (2, 5), (4, 0), (5, 2),
];
const TWO_STORE: &[(u8, u8)] =
    &[(1, 1), (1, 4), (1, 5), (1, 3), (4, 1), (4, 4), (4, 5), (4, 3), (5, 1), (5, 4), (5, 5), (5, 3), (3, 1), (3, 4), (3, 5), (3, 3)];

impl Known for FiveInside {
    const P: Pattern = Pattern::new(FIVE, FIVE_STORE, 9, 5);
}
impl Known for TwoInside {
    const P: Pattern = Pattern::new(TWO, TWO_STORE, 6, 2);
}

/// Which of the known patterns a batch has.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Fixed {
    No,
    Five,
    Two,
}
/// Call a function for the pattern, or do the other thing if there is none.
macro_rules! with_pattern {
    ($fixed:expr, fixed::$f:ident($($arg:expr),*), $else:expr) => {
        match $fixed {
            crate::fixed::Fixed::Five => crate::fixed::$f::<crate::fixed::FiveInside>($($arg),*),
            crate::fixed::Fixed::Two => crate::fixed::$f::<crate::fixed::TwoInside>($($arg),*),
            crate::fixed::Fixed::No => $else,
        }
    };
}
pub(crate) use with_pattern;

impl Fixed {
    /// The pattern of these devices, if it is known and they say of every entry for which it has no
    /// capacitance that there is none.
    pub fn of(b: &dyn DeviceBatch) -> Fixed {
        let t = b.topology();
        let has = |p: &Pattern| {
            let none = |e| p.stores(e) || b.never_stores(e);
            t.block == LANES && (t.n_local, t.n_private) == (p.n, p.n_private) && t.jacobian == p.entries && (0..p.entries.len()).all(none)
        };
        [Fixed::Five, Fixed::Two].into_iter().find(|f| f.pattern().is_some_and(has)).unwrap_or(Fixed::No)
    }
    /// Unknowns and capacitances of a block.
    #[inline(always)]
    fn sizes(self) -> (usize, usize) {
        self.pattern().map_or((0, 0), |p| (p.n * LANES, p.storing.len() * LANES))
    }
    pub fn pattern(self) -> Option<&'static Pattern> {
        match self {
            Fixed::No => None,
            Fixed::Five => Some(const { &<FiveInside as Known>::P }),
            Fixed::Two => Some(const { &<TwoInside as Known>::P }),
        }
    }
}

/// What the functions below need to know of a batch.
pub(crate) struct Compiled {
    pub fixed: Fixed,
    /// The unknowns of each block, one transistor after the other. In a last block that is not full the
    /// last transistor stands for those that are missing. Empty without a pattern.
    index: Vec<Unknown>,
    /// The volts that count for each capacitance: see [`gross`]. Empty without a pattern, and if an unknown
    /// is no node.
    volts: Vec<f64>,
}

impl Compiled {
    /// `node` says whether an unknown is a node, and `volts` what a capacitance to it counts with.
    pub fn new(b: &dyn DeviceBatch, node: impl Fn(Unknown) -> bool, volts: impl Fn(Unknown) -> f64) -> Compiled {
        let (t, fixed) = (b.topology(), Fixed::of(b));
        let mut compiled = Compiled { fixed, index: Vec::new(), volts: Vec::new() };
        let Some(p) = fixed.pattern() else { return compiled };
        compiled.index.extend_from_slice(&t.index);
        while compiled.index.len() < t.n_blocks() * LANES * p.n {
            compiled.index.extend_from_slice(&t.index[t.index.len() - p.n..]);
        }
        if t.index.iter().all(|&u| node(u)) {
            for block in compiled.index.chunks_exact(LANES * p.n) {
                for s in 0..p.storing.len() {
                    let column = p.storing[s].1 as usize;
                    compiled.volts.extend((0..LANES).map(|l| volts(block[l * p.n + column])));
                }
            }
        }
        compiled
    }
    /// The unknowns of a block.
    #[inline(always)]
    pub fn index(&self, block: usize) -> &[Unknown] {
        let n = self.fixed.sizes().0;
        &self.index[block * n..][..n]
    }
    /// The volts for [`gross`] of a block, if that is for these devices.
    #[inline(always)]
    pub fn volts(&self, block: usize) -> Option<&[f64]> {
        let n = self.fixed.sizes().1;
        (!self.volts.is_empty()).then(|| &self.volts[block * n..][..n])
    }
}

/// Whether something is true, found out by the compiler.
macro_rules! const_true {
    ($e:expr) => {
        const { $e }
    };
}
macro_rules! each {
    ($i:ident $b:block $n:ident: $($k:literal)*) => {{
        // The list has every number below the constant.
        const { assert!([$($k),*].len() == $n) };
        $({ const $i: usize = $k; $b })*
    }};
}
/// Run a block for each step of an elimination, and for each of a substitution, whose number is a constant
/// in it. There is no loop over constants in the language.
macro_rules! steps {
    ($i:ident, $b:block) => { each!($i $b STEPS: 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63 64 65 66 67 68 69 70 71 72 73 74 75 76 77 78 79 80 81 82 83 84 85 86 87 88 89 90 91 92 93 94 95 96 97 98 99 100 101 102 103 104 105 106 107 108 109 110 111 112 113 114 115 116 117 118 119 120 121 122 123 124 125 126 127 128 129 130 131 132 133 134 135 136 137 138 139 140 141 142 143 144 145 146 147 148 149 150 151 152 153 154 155 156 157 158 159 160 161 162 163 164 165 166 167 168 169 170 171 172 173 174 175 176 177 178 179 180 181 182 183 184 185 186 187 188 189 190 191) };
}
macro_rules! passes {
    ($i:ident, $b:block) => { each!($i $b PASSES: 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63) };
}
/// The same for local unknowns, for those outside, for entries and for entries with a capacitance.
macro_rules! locals {
    ($i:ident, $b:block) => { each!($i $b N: 0 1 2 3 4 5 6 7 8) };
}
macro_rules! outers {
    ($i:ident, $b:block) => { each!($i $b OUTER: 0 1 2 3) };
}
macro_rules! entries {
    ($i:ident, $b:block) => { each!($i $b ENTRIES: 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38) };
}
macro_rules! capacitances {
    ($i:ident, $b:block) => { each!($i $b STORING: 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21) };
}
/// Number `k` of each transistor in a block.
///
/// # Safety
/// There must be as many numbers at `from`.
#[inline(always)]
unsafe fn read(from: *const f64, k: usize) -> L {
    F64s(*(from.add(k * LANES) as *const Four))
}
/// # Safety
/// As for [`read`], and nobody else may use them.
#[inline(always)]
unsafe fn write(to: *mut f64, k: usize, x: L) {
    *(to.add(k * LANES) as *mut Four) = x.0;
}
/// Local unknown `k` of each transistor in a block, whose `n` unknowns each are at `index`.
///
/// # Safety
/// The unknowns must be places at `x` that nobody writes to.
#[inline(always)]
unsafe fn gather(index: *const Unknown, n: usize, x: *const f64, k: usize) -> L {
    let at = |lane: usize| *x.add(*index.add(lane * n + k) as usize);
    F64s([at(0), at(1), at(2), at(3)])
}

/// `eliminate` of `reduced.rs` for one block.
#[allow(unused_assignments)]
pub(crate) fn eliminate<K: Known>(live: usize, j: &[f64], jc: &[f64], alpha: f64, a: &mut [f64], factors: &mut [f64]) -> bool {
    let p = const { &K::P };
    assert!(j.len() == p.entries.len() * LANES && jc.len() == j.len() && a.len() == p.n_left * LANES && factors.len() == p.factors * LANES);
    let (j, jc, a, keep) = (j.as_ptr(), jc.as_ptr(), a.as_mut_ptr(), factors.as_mut_ptr());
    let zero = L::default();
    let (mut sum, mut inverse) = (zero, zero);
    let mut good = true;
    // SAFETY: the lengths have just been checked against the plan, which has given out all places.
    unsafe {
        steps!(I, {
            match const { K::P.steps[I] } {
                Do::Nothing => {}
                Do::Begin(NONE, _) => sum = zero,
                Do::Begin(e, true) => sum = read(j, e as usize) + read(jc, e as usize) * alpha,
                // Its capacitance is zero. Adding that makes -0 a 0, as it does in the general way.
                Do::Begin(e, false) => sum = read(j, e as usize) + 0.0,
                Do::Less(f, u) => sum -= read(keep, f as usize) * read(keep, u as usize),
                Do::Pivot(f) => {
                    inverse = L::splat(1.0) / sum;
                    good &= inverse.0.iter().zip(0..).fold(true, |ok, (i, l)| ok & (i.is_finite() | (l >= live)));
                    write(keep, f as usize, inverse);
                }
                Do::Factor(f) => write(keep, f as usize, sum * inverse),
                Do::Right(f) => write(keep, f as usize, sum),
                Do::Left(e) => write(a, e as usize, sum),
            }
        });
    }
    good
}

/// `forward` for one block, whose unknowns are in `index`.
///
/// # Safety
/// The unknowns must be below the length of `full`.
#[inline(always)]
pub(crate) unsafe fn forward<K: Known>(index: &[Unknown], full: &[f64], factors: &[f64], out: &mut [f64], own: &mut [f64]) {
    let p = const { &K::P };
    assert!(index.len() == p.n * LANES && factors.len() == p.factors * LANES);
    assert!(out.len() == p.n_outer * LANES && own.len() == p.n_private * LANES);
    let (index, full, keep) = (index.as_ptr(), full.as_ptr(), factors.as_ptr());
    let (out, own) = (out.as_mut_ptr(), own.as_mut_ptr());
    // The equations outside begin with nothing, those inside with their right-hand sides.
    let mut r = [L::default(); N];
    locals!(I, {
        if const_true!(I >= K::P.n_outer && I < K::P.n) {
            r[I] = gather(index, const { K::P.n }, full, I);
        }
    });
    let mut here = L::default();
    passes!(I, {
        match const { K::P.down[I] } {
            Down::Nothing => {}
            Down::Pivot(p, k) => {
                here = r[k as usize];
                write(own, p as usize, here);
            }
            Down::Less(f, row) => r[row as usize] -= read(keep, f as usize) * here,
        }
    });
    outers!(I, {
        if const_true!(I < K::P.n_outer) {
            write(out, I, r[I]);
        }
    });
}

/// `backward` for one block.
///
/// # Safety
/// The unknowns must be places in `full` that nobody else writes to, and the private ones places that
/// nobody else reads.
#[inline(always)]
#[allow(unused_assignments)]
pub(crate) unsafe fn backward<K: Known>(index: &[Unknown], factors: &[f64], own: &[f64], full: *mut f64) {
    let p = const { &K::P };
    assert!(index.len() == p.n * LANES && factors.len() == p.factors * LANES && own.len() == p.n_private * LANES);
    let (index, keep, own) = (index.as_ptr(), factors.as_ptr(), own.as_ptr());
    let mut d = [L::default(); N];
    outers!(I, {
        if const_true!(I < K::P.n_outer) {
            d[I] = gather(index, const { K::P.n }, full, I);
        }
    });
    let mut sum = L::default();
    passes!(I, {
        match const { K::P.up[I] } {
            Up::Nothing => {}
            Up::Begin(p) => sum = read(own, p as usize),
            Up::Less(f, column) => sum -= read(keep, f as usize) * d[column as usize],
            Up::Found(k, f) => d[k as usize] = read(keep, f as usize) * sum,
        }
    });
    locals!(I, {
        if const_true!(I >= K::P.n_outer && I < K::P.n) {
            // The lanes past the end have the places of the last transistor and any numbers, so its own
            // lane has to come after them.
            for lane in (0..LANES).rev() {
                *full.add(*index.add(lane * const { K::P.n } + I) as usize) = d[I].0[lane];
            }
        }
    });
}

/// `move_charges` of `equations.rs` for one block, without the products of capacitances that are always 0.
///
/// # Safety
/// The unknowns must be below the length of `dx`, whose numbers must be finite: 0 F times anything
/// else is not 0.
#[inline(always)]
pub(crate) unsafe fn move_charges<K: Known>(index: &[Unknown], jc: &[f64], dx: &[f64], out: &mut [f64]) {
    let p = const { &K::P };
    assert!(index.len() == p.n * LANES && jc.len() == p.entries.len() * LANES && out.len() == p.n * LANES);
    let (index, jc, dx, out) = (index.as_ptr(), jc.as_ptr(), dx.as_ptr(), out.as_mut_ptr());
    let mut d = [L::default(); N];
    locals!(I, {
        if const_true!(I < K::P.n && K::P.column_stores(I)) {
            d[I] = gather(index, const { K::P.n }, dx, I);
        }
    });
    // By rows, each in the order of the entries.
    locals!(I, {
        if const_true!(I < K::P.n) {
            let mut sum = L::default();
            entries!(E, {
                if const_true!(K::P.is_term(I, E)) {
                    sum += read(jc, E) * d[const { K::P.column_of(E) }];
                }
            });
            write(out, I, sum);
        }
    });
}

impl Pattern {
    /// Whether the charge of unknown `r` depends on the voltage of entry `e`, and which one that is.
    const fn is_term(&self, r: usize, e: usize) -> bool {
        e < self.entries.len() && self.entries[e].0 as usize == r && self.stores(e)
    }
    const fn column_of(&self, e: usize) -> usize {
        if e < self.entries.len() { self.entries[e].1 as usize } else { 0 }
    }
    /// Whether the charges depend on local unknown `k`.
    const fn column_stores(&self, k: usize) -> bool {
        let mut e = 0;
        while e < self.storing.len() {
            if self.storing[e].1 as usize == k {
                return true;
            }
            e += 1;
        }
        false
    }
    /// The entry with capacitance number `s`, and 0 if there are not so many.
    const fn entry_of(&self, s: usize) -> usize {
        if s >= self.storing.len() {
            return 0;
        }
        let mut e = 0;
        while !(self.entries[e].0 == self.storing[s].0 && self.entries[e].1 == self.storing[s].1) {
            e += 1;
        }
        e
    }
}

/// `add_gross` of `equations.rs` for one block of which `live` transistors are there: the largest charge
/// at the nodes of each transistor, or on one of its capacitances at `volts`, is added at each of the nodes.
///
/// # Safety
/// The unknowns must be below the length of `out`.
pub(crate) unsafe fn gross<K: Known>(index: &[Unknown], live: usize, q: &[f64], jc: &[f64], volts: &[f64], out: &mut [f64]) {
    let p = const { &K::P };
    assert!(index.len() == p.n * LANES && q.len() == index.len() && live <= LANES);
    assert!(jc.len() == p.entries.len() * LANES && volts.len() == p.storing.len() * LANES);
    let (q, jc, volts, out) = (q.as_ptr(), jc.as_ptr(), volts.as_ptr(), out.as_mut_ptr());
    let mut largest = [0.0f64; LANES];
    let mut take = |x: L| {
        for l in 0..LANES {
            largest[l] = largest[l].max(x.0[l].abs());
        }
    };
    locals!(I, {
        if const_true!(I < K::P.n) {
            take(read(q, I));
        }
    });
    capacitances!(I, {
        if const_true!(I < K::P.storing.len()) {
            take(read(volts, I) * read(jc, const { K::P.entry_of(I) }));
        }
    });
    // Counted up to constants, which the compiler then writes out: iterators over the unknowns took 1 %
    // more instructions for a whole run of a ring oscillator.
    let index = index.as_ptr();
    #[allow(clippy::needless_range_loop)]
    for l in 0..live.min(LANES) {
        for k in 0..p.n {
            *out.add(*index.add(l * p.n + k) as usize) += largest[l];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sumac_circuit::{Circuit, Device, Kind, ModelCard, ModelKind, Params};
    use sumac_device::{lower, EvalCx, EvalFlags, EvalOut, System, Topology};
    use std::ops::Range;

    /// One transistor with this card.
    fn transistor(kind: ModelKind, card: &[(&str, f64)], instance: &[(&str, f64)]) -> System {
        let mut c = Circuit::new("");
        let nodes = ["d", "g", "s", "b"].map(|n| c.node(n));
        let mut params = Params::default();
        card.iter().for_each(|(name, value)| params.set(name, *value));
        let model = c.add_model(ModelCard { name: "m".into(), kind, params });
        let device = Device::new("m0", Kind::Mosfet, &nodes).with_model(model);
        c.add(instance.iter().fold(device, |d, (name, value)| d.with(name, *value))).unwrap();
        lower(&c, &[&sumac_bsim4::Bsim4]).unwrap()
    }

    /// A card of GF180MCU as far as its nodes go. All 198 cards of the kit have these three switches and
    /// this resistance, and none of its transistors has inner nodes without squares of drain and source.
    const GF180: [(&str, f64); 6] = [("level", 54.0), ("version", 4.5), ("rdsmod", 0.0), ("rbodymod", 0.0), ("rgatemod", 0.0), ("rsh", 7.0)];
    const SQUARES: [(&str, f64); 4] = [("l", 0.28e-6), ("w", 1e-6), ("nrd", 0.5), ("nrs", 0.5)];

    /// What is written out is worth nothing if a change of the model gives the transistors another
    /// pattern: they would take the general way, with the same results and in a third more time.
    #[test]
    fn the_kits_transistors_take_a_compiled_plan() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../sumac-bsim4/tests/reference/sky130.txt");
        let text = std::fs::read_to_string(path).unwrap();
        let mut cards: Vec<(&str, ModelKind, Vec<(&str, f64)>)> = Vec::new();
        let pairs = |words: &[&'static str]| -> Vec<(&'static str, f64)> { words.chunks(2).map(|p| (p[0], p[1].parse().unwrap())).collect() };
        let mut found = [0, 0];
        let text: &'static str = text.leak();
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let words: Vec<&str> = line.split_whitespace().collect();
            if line.starts_with(' ') {
                cards.last_mut().unwrap().2.extend(pairs(&words));
            } else if words[0] == "card" {
                cards.push((words[1], if words[2] == "nmos" { ModelKind::Nmos } else { ModelKind::Pmos }, Vec::new()));
            } else if words[0] == "dc" {
                let (name, kind, card) = cards.iter().find(|c| c.0 == words[1]).unwrap();
                // Those for 16 V have resistances of drain and source that depend on the bias, those for radio
                // frequencies nodes in the gate.
                let general = name.contains("g5v0d16v0") || name.starts_with("rf_");
                let right = if general { Fixed::No } else { Fixed::Five };
                assert_eq!(Fixed::of(&*transistor(*kind, card, &pairs(&words[6..])).batches[0]), right, "{name}");
                found[general as usize] += 1;
            }
        }
        assert!(found[0] > 80 && found[1] > 0, "{found:?}");
        for kind in [ModelKind::Nmos, ModelKind::Pmos] {
            assert_eq!(Fixed::of(&*transistor(kind, &GF180, &SQUARES).batches[0]), Fixed::Two);
        }
    }

    /// A transistor of GF180MCU, of which one thing is not as it should be.
    struct Changed(Topology, bool);
    impl DeviceBatch for Changed {
        fn topology(&self) -> &Topology {
            &self.0
        }
        fn eval(&self, _: &EvalCx<'_>, _: Range<usize>, _: EvalOut<'_>) -> EvalFlags {
            unreachable!("only its pattern is asked for")
        }
        fn never_stores(&self, _: usize) -> bool {
            self.1
        }
    }

    #[test]
    fn no_other_device_takes_a_compiled_plan() {
        let system = transistor(ModelKind::Nmos, &GF180, &SQUARES);
        let with = |silent: bool, change: &dyn Fn(&mut Topology)| {
            let mut t = system.batches[0].topology().clone();
            change(&mut t);
            Fixed::of(&Changed(t, silent))
        };
        assert_eq!(with(true, &|_| {}), Fixed::Two);
        assert_eq!(with(false, &|_| {}), Fixed::No, "it may store where the plan has nothing");
        assert_eq!(with(true, &|t| t.block = 1), Fixed::No);
        assert_eq!(with(true, &|t| t.n_private = 0), Fixed::No, "as with `rshunt`");
        assert_eq!(with(true, &|t| t.jacobian.swap(0, 1)), Fixed::No);
        assert_eq!(with(true, &|t| t.jacobian.truncate(21)), Fixed::No);
        let gate = [&GF180[..], &[("rgatemod", 3.0), ("rshg", 0.1)]].concat();
        assert_eq!(Fixed::of(&*transistor(ModelKind::Nmos, &gate, &SQUARES).batches[0]), Fixed::No);
    }

    /// The lists of a plan have room to spare, so that none ends where its steps did not. Those with one
    /// place for each unknown or entry are as long as those of the largest pattern.
    #[test]
    fn no_plan_is_cut_short() {
        let used = |p: &Pattern| {
            assert!(p.steps[STEPS - 1] == Do::Nothing && p.down[PASSES - 1] == Down::Nothing && p.up[PASSES - 1] == Up::Nothing);
            assert!(p.factors < NONE as usize);
            let steps = p.steps.iter().filter(|s| **s != Do::Nothing).count();
            (steps, p.down.iter().filter(|s| **s != Down::Nothing).count(), p.up.iter().filter(|s| **s != Up::Nothing).count())
        };
        let (five, two) = (Fixed::Five.pattern().unwrap(), Fixed::Two.pattern().unwrap());
        assert_eq!((used(five), used(two)), ((180, 23, 28), (100, 10, 12)));
        assert_eq!((five.n, five.n_outer, five.entries.len(), five.storing.len(), five.n_private, five.n_left), (N, OUTER, ENTRIES, STORING, PIVOTS, LEFT));
    }
}
