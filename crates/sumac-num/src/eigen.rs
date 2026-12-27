/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Eigenvalues of a dense real matrix that need not be symmetric.
//!
//! The matrix is balanced, brought to Hessenberg form by reflections, and iterated with the double
//! shift of Francis until it falls apart into blocks of one or two rows. See G. H. Golub and
//! C. F. Van Loan, "Matrix Computations", chapter 7. All that is used are sums, products, quotients
//! and square roots, one after the other, so every processor finds the same bits.

use crate::math::fma;
use crate::C64;

/// Iterations for one eigenvalue before the search is given up. Two or three are usual.
const MOST: usize = 60;
/// After so many the shifts are chosen otherwise, in case they run in a circle.
const STUCK: usize = 10;
/// After so many an entry is taken for zero if it is nothing beside the largest of the matrix, and not
/// only if it is nothing beside its neighbours on the diagonal.
const COARSE: usize = 15;
/// A row and a column are scaled if that makes them smaller by more than this factor.
const GAIN: f64 = 0.95;

/// All eigenvalues of the matrix with `n` rows, given row by row, each pair of conjugate ones side by
/// side. `a` is used up. `None` if the iteration does not end, or for numbers that are not finite.
pub fn eigenvalues(a: &mut [f64], n: usize) -> Option<Vec<C64>> {
    assert_eq!(a.len(), n * n, "the matrix must be square");
    let largest = a.iter().fold(0.0_f64, |m, x| if x.abs() > m || x.is_nan() { x.abs() } else { m });
    if largest == 0.0 {
        return Some(vec![C64::ZERO; n]);
    }
    if !largest.is_finite() {
        return None;
    }
    // So that no square overflows. What is lost at the other end is far below rounding.
    a.iter_mut().for_each(|x| *x /= largest);
    balance(a, n);
    hessenberg(a, n);
    let mut found = iterate(a, n)?;
    found.iter_mut().for_each(|s| *s = *s * largest);
    Some(found)
}

/// Scales rows and columns against each other until they are of about the same size. That is a
/// similarity, and with powers of two it is exact.
fn balance(a: &mut [f64], n: usize) {
    loop {
        let mut done = true;
        for i in 0..n {
            let (mut column, mut row) = (0.0, 0.0);
            for j in (0..n).filter(|&j| j != i) {
                column += a[j * n + i].abs();
                row += a[i * n + j].abs();
            }
            if column == 0.0 || row == 0.0 {
                continue;
            }
            let (size, mut factor) = (column + row, 1.0);
            while column < 0.5 * row {
                factor *= 2.0;
                column *= 2.0;
                row *= 0.5;
            }
            while column >= 2.0 * row {
                factor *= 0.5;
                column *= 0.5;
                row *= 2.0;
            }
            if column + row < GAIN * size {
                done = false;
                (0..n).for_each(|j| a[i * n + j] /= factor);
                (0..n).for_each(|j| a[j * n + i] *= factor);
            }
        }
        if done {
            return;
        }
    }
}

/// A sum of products in eight interleaved parts, which a processor can do side by side.
fn dot(x: &[f64], y: &[f64]) -> f64 {
    let mut parts = [0.0_f64; 8];
    let (x8, y8) = (x.chunks_exact(8), y.chunks_exact(8));
    let rest = x8.remainder().iter().zip(y8.remainder()).fold(0.0_f64, |s, (a, b)| fma(*a, *b, s));
    for (x, y) in x8.zip(y8) {
        for k in 0..8 {
            parts[k] = fma(x[k], y[k], parts[k]);
        }
    }
    parts.iter().fold(rest, |s, p| s + p)
}

/// `y += f x`
fn add(y: &mut [f64], f: f64, x: &[f64]) {
    y.iter_mut().zip(x).for_each(|(y, x)| *y = fma(f, *x, *y));
}

/// The reflection `1 - b v v'` that turns `x` into a multiple of the first direction. `x` becomes
/// `v`. Returns `b` and that multiple, or nothing for a vector of zeros.
fn reflection(x: &mut [f64]) -> Option<(f64, f64)> {
    let size = dot(x, x).sqrt();
    if size == 0.0 {
        return None;
    }
    let to = if x[0] > 0.0 { -size } else { size };
    x[0] -= to;
    Some((2.0 / dot(x, x), to))
}

/// Makes all entries below the first subdiagonal zero.
fn hessenberg(a: &mut [f64], n: usize) {
    let mut v = vec![0.0; n];
    let mut w = vec![0.0; n];
    for k in 0..n.saturating_sub(2) {
        let v = &mut v[k + 1..];
        (k + 1..n).for_each(|i| v[i - k - 1] = a[i * n + k]);
        if v[1..].iter().all(|x| *x == 0.0) {
            continue;
        }
        let Some((b, to)) = reflection(v) else { continue };
        let w = &mut w[k + 1..];
        w.fill(0.0);
        for i in k + 1..n {
            add(w, v[i - k - 1], &a[i * n + k + 1..(i + 1) * n]);
        }
        for i in k + 1..n {
            add(&mut a[i * n + k + 1..(i + 1) * n], -b * v[i - k - 1], w);
        }
        for i in 0..n {
            let row = &mut a[i * n + k + 1..(i + 1) * n];
            let f = dot(row, v);
            add(row, -b * f, v);
        }
        (k + 1..n).for_each(|i| a[i * n + k] = 0.0);
        a[(k + 1) * n + k] = to;
    }
}

/// The eigenvalues of `[[a, b], [c, d]]`.
fn of_two(a: f64, b: f64, c: f64, d: f64) -> [C64; 2] {
    let p = 0.5 * (a - d);
    let q = fma(p, p, b * c);
    if q >= 0.0 {
        // The larger distance from `d` first: the other one is a quotient, not a difference.
        let z = if p < 0.0 { p - q.sqrt() } else { p + q.sqrt() };
        let other = if z == 0.0 { d } else { d - b * c / z };
        [C64::new(d + z, 0.0), C64::new(other, 0.0)]
    } else {
        let im = (-q).sqrt();
        [C64::new(d + p, im), C64::new(d + p, -im)]
    }
}

/// Iterates a matrix in Hessenberg form.
fn iterate(a: &mut [f64], n: usize) -> Option<Vec<C64>> {
    let mut found = vec![C64::ZERO; n];
    let mut end = n;
    let mut rounds = 0;
    let largest = a.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    while end > 0 {
        let at = |i: usize, j: usize| a[i * n + j];
        // Where the last block begins that hangs together.
        let mut begin = end - 1;
        while begin > 0 {
            let beside = at(begin - 1, begin - 1).abs() + at(begin, begin).abs();
            // Where that does not end, rounding of the largest entries is in the way.
            let beside = if beside == 0.0 || rounds >= COARSE { largest } else { beside };
            if at(begin, begin - 1).abs() <= f64::EPSILON * beside {
                a[begin * n + begin - 1] = 0.0;
                break;
            }
            begin -= 1;
        }
        let at = |i: usize, j: usize| a[i * n + j];
        if begin + 1 == end {
            found[begin] = C64::new(at(begin, begin), 0.0);
            (end, rounds) = (begin, 0);
            continue;
        }
        if begin + 2 == end {
            let two = of_two(at(begin, begin), at(begin, begin + 1), at(begin + 1, begin), at(begin + 1, begin + 1));
            found[begin..end].copy_from_slice(&two);
            (end, rounds) = (begin, 0);
            continue;
        }
        rounds += 1;
        if rounds > MOST {
            return None;
        }
        // The shifts are the eigenvalues of `[[x, .], [., y]]` whose off-diagonal product is `w`.
        let last = end - 1;
        let (mut x, mut y, mut w) = (at(last, last), at(last - 1, last - 1), at(last, last - 1) * at(last - 1, last));
        if rounds % STUCK == 0 {
            let s = at(last, last - 1).abs() + at(last - 1, last - 2).abs();
            (x, y, w) = (x + 0.75 * s, x + 0.75 * s, -0.4375 * s * s);
        }
        // The first column of the product of both shifted matrices, as far down as two small
        // subdiagonal entries let it begin.
        let mut from = last - 2;
        let mut v;
        loop {
            let z = at(from, from);
            let (r, s) = (x - z, y - z);
            v = [
                fma(r, s, -w) / at(from + 1, from) + at(from, from + 1),
                at(from + 1, from + 1) - z - r - s,
                at(from + 2, from + 1),
            ];
            let size = v.iter().map(|v| v.abs()).sum::<f64>();
            if size > 0.0 {
                v.iter_mut().for_each(|v| *v /= size);
            }
            if from == begin {
                break;
            }
            let small = at(from, from - 1).abs() * (v[1].abs() + v[2].abs());
            let large = v[0].abs() * (at(from - 1, from - 1).abs() + z.abs() + at(from + 1, from + 1).abs());
            if small <= f64::EPSILON * large {
                break;
            }
            from -= 1;
        }
        // The bulge that this makes is chased down and out.
        for k in from..last {
            let height = 3.min(end - k);
            if k > from {
                (0..height).for_each(|i| v[i] = a[(k + i) * n + k - 1]);
            }
            let Some((b, to)) = reflection(&mut v[..height]) else { continue };
            if k > from {
                a[k * n + k - 1] = to;
                (1..height).for_each(|i| a[(k + i) * n + k - 1] = 0.0);
            } else if k > begin {
                a[k * n + k - 1] *= 1.0 - b * v[0] * v[0];
            }
            reflect_rows(a, n, k, k..end, &v[..height], b);
            for i in begin..end.min(k + 4) {
                let row = &mut a[i * n + k..i * n + k + height];
                let f = b * row.iter().zip(&v).fold(0.0_f64, |s, (a, v)| fma(*a, *v, s));
                row.iter_mut().zip(&v).for_each(|(a, v)| *a = fma(-f, *v, *a));
            }
        }
    }
    Some(found)
}

/// Applies a reflection of two or three rows from `k` on to these columns.
fn reflect_rows(a: &mut [f64], n: usize, k: usize, columns: std::ops::Range<usize>, v: &[f64], b: f64) {
    let (one, rest) = a[k * n..].split_at_mut(n);
    let (two, rest) = rest.split_at_mut(n);
    let (one, two) = (&mut one[columns.clone()], &mut two[columns.clone()]);
    if let [v0, v1, v2] = *v {
        let three = &mut rest[columns];
        for ((x, y), z) in one.iter_mut().zip(two).zip(three) {
            let f = -b * fma(v2, *z, fma(v1, *y, v0 * *x));
            (*x, *y, *z) = (fma(f, v0, *x), fma(f, v1, *y), fma(f, v2, *z));
        }
    } else {
        for (x, y) in one.iter_mut().zip(two) {
            let f = -b * fma(v[1], *y, v[0] * *x);
            (*x, *y) = (fma(f, v[0], *x), fma(f, v[1], *y));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same numbers in every run, between -0.5 and 0.5.
    fn dice() -> impl FnMut() -> f64 {
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1u64 << 53) as f64 - 0.5
        }
    }

    /// The matrix whose characteristic polynomial has these roots.
    fn companion(roots: &[C64]) -> Vec<f64> {
        let mut p = vec![C64::from(1.0)];
        for &r in roots {
            p.push(C64::ZERO);
            for k in (1..p.len()).rev() {
                let one = p[k - 1];
                p[k] = p[k] - one * r;
            }
        }
        let n = roots.len();
        let mut a = vec![0.0; n * n];
        (0..n).for_each(|j| a[j] = -p[j + 1].re);
        (1..n).for_each(|i| a[i * n + i - 1] = 1.0);
        a
    }

    /// The largest distance of a root from the nearest that was found and not yet taken.
    fn off(mut found: Vec<C64>, roots: &[C64]) -> f64 {
        assert_eq!(found.len(), roots.len());
        roots.iter().fold(0.0, |most: f64, &r| {
            let near = (0..found.len()).min_by(|&i, &j| (found[i] - r).abs().total_cmp(&(found[j] - r).abs())).unwrap();
            most.max((found.swap_remove(near) - r).abs())
        })
    }

    #[test]
    fn the_roots_of_a_polynomial_are_found() {
        let real = |x: f64| C64::new(x, 0.0);
        let cases: [&[C64]; 4] = [
            &[real(3.0)],
            &[real(1.0), real(-2.0), real(3.0), real(-4.0), real(5.0)],
            &[C64::new(0.5, 2.0), C64::new(0.5, -2.0), real(-1.0), C64::new(-3.0, 0.1), C64::new(-3.0, -0.1)],
            &[real(0.0), real(0.0), real(1.0), real(1.0)],
        ];
        for (roots, allowed) in cases.into_iter().zip([1e-15, 1e-12, 1e-11, 1e-7]) {
            let found = eigenvalues(&mut companion(roots), roots.len()).unwrap();
            assert!(off(found.clone(), roots) < allowed, "{found:?} for {roots:?}");
        }
    }

    /// Three equal roots with one direction: each moves by the cube root of rounding.
    #[test]
    fn a_triple_eigenvalue_is_as_sharp_as_it_can_be() {
        let mut a = companion(&[C64::new(-2.0, 0.0); 3]);
        let found = eigenvalues(&mut a, 3).unwrap();
        assert!(off(found.clone(), &[C64::new(-2.0, 0.0); 3]) < 1e-4, "{found:?}");
        // Their mean is exact.
        assert!((found.iter().map(|s| s.re).sum::<f64>() + 6.0).abs() < 1e-13);
    }

    #[test]
    fn a_rotation_has_a_conjugate_pair() {
        let (s, c) = (0.6, 0.8);
        let found = eigenvalues(&mut [c, -s, s, c], 2).unwrap();
        assert_eq!(found[0], found[1].conj());
        assert!((found[0] - C64::new(c, s)).abs() < 1e-15);
        // Nothing converges to anything here without another choice of shifts.
        let n = 6;
        let mut a = vec![0.0; n * n];
        (0..n).for_each(|i| a[(i + 1) % n * n + i] = 1.0);
        let found = eigenvalues(&mut a, n).unwrap();
        assert!(found.iter().all(|z| (z.abs() - 1.0).abs() < 1e-13), "{found:?}");
    }

    /// Of sizes that are 12 decades apart, by a similarity that hides them.
    #[test]
    fn a_larger_matrix_keeps_its_eigenvalues() {
        let n = 80;
        let mut dice = dice();
        let wanted: Vec<f64> = (0..n).map(|k| -(1.0 + k as f64) * if k % 2 == 0 { 1.0 } else { 0.01 }).collect();
        // Upper triangular, then rotated in many planes.
        let mut a = vec![0.0; n * n];
        for i in 0..n {
            a[i * n + i] = wanted[i];
            (i + 1..n).for_each(|j| a[i * n + j] = 0.2 * dice());
        }
        for i in 0..n {
            for j in 0..i {
                let t = 0.3 * dice();
                let (c, s) = (1.0 / (1.0 + t * t).sqrt(), t / (1.0 + t * t).sqrt());
                for k in 0..n {
                    let (x, y) = (a[i * n + k], a[j * n + k]);
                    (a[i * n + k], a[j * n + k]) = (c * x - s * y, s * x + c * y);
                }
                for k in 0..n {
                    let (x, y) = (a[k * n + i], a[k * n + j]);
                    (a[k * n + i], a[k * n + j]) = (c * x - s * y, s * x + c * y);
                }
            }
        }
        // And scaled, which balancing takes back.
        for i in 0..n {
            let f = [1e6, 1.0, 1e-6][i % 3];
            (0..n).for_each(|k| a[i * n + k] *= f);
            (0..n).for_each(|k| a[k * n + i] /= f);
        }
        let found = eigenvalues(&mut a, n).unwrap();
        let wanted: Vec<C64> = wanted.iter().map(|&x| C64::new(x, 0.0)).collect();
        assert!(off(found, &wanted) < 1e-8);
    }

    #[test]
    fn what_is_no_number_has_no_eigenvalues() {
        assert!(eigenvalues(&mut [1.0, f64::NAN, 0.0, 1.0], 2).is_none());
        assert!(eigenvalues(&mut [1.0, f64::INFINITY, 0.0, 1.0], 2).is_none());
        assert_eq!(eigenvalues(&mut [0.0; 4], 2).unwrap(), [C64::ZERO; 2]);
        assert!(eigenvalues(&mut [], 0).unwrap().is_empty());
    }
}
