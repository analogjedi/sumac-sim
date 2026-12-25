/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the kernels compute, down to the last bit.
//!
//! The update of a front may be cut into tiles of any shape and may use any
//! instructions, but each entry has to go through the same fused operations in the
//! same order. Then factors do not depend on how the loops are written.

use super::*;
use crate::pivoting::{Arranged, Columns, Pivoting};
use crate::testing::Rng;
use crate::{Pattern, Settings, Symbolic};
use sumac_num::C64;
use std::hint::black_box;
use std::path::{Path, PathBuf};

trait Entry: Scalar {
    fn make(part: impl FnMut() -> f64) -> Self;
    fn parts(self) -> [f64; 2];
    /// `sum - l * u`, written out.
    fn step(sum: Self, l: Self, u: Self) -> Self;
}

/// One operation that the compiler can neither join with others nor reorder.
#[inline(never)]
fn fused(a: f64, b: f64, c: f64) -> f64 {
    fma(black_box(a), black_box(b), black_box(c))
}

impl Entry for f64 {
    fn make(mut part: impl FnMut() -> f64) -> f64 {
        part()
    }
    fn parts(self) -> [f64; 2] {
        [self, 0.0]
    }
    fn step(sum: f64, l: f64, u: f64) -> f64 {
        fused(-l, u, sum)
    }
}

impl Entry for C64 {
    fn make(mut part: impl FnMut() -> f64) -> C64 {
        C64::new(part(), part())
    }
    fn parts(self) -> [f64; 2] {
        [self.re, self.im]
    }
    fn step(sum: C64, l: C64, u: C64) -> C64 {
        let re = fused(-l.re, u.re, sum.re);
        let im = fused(-l.re, u.im, sum.im);
        C64::new(fused(l.im, u.im, re), fused(-l.im, u.re, im))
    }
}

fn bits<T: Entry>(x: T) -> [u64; 2] {
    x.parts().map(f64::to_bits)
}

/// The same with one pattern for everything that is not a number. The sign and the
/// payload of such a result are not a property of the source: they depend on the
/// order in which the compiler puts the operands of an instruction, and Rust leaves
/// them open. That an entry is not a number must agree.
fn comparable<T: Entry>(x: T) -> [u64; 2] {
    x.parts().map(|part| if part.is_nan() { f64::NAN.to_bits() } else { part.to_bits() })
}

/// Kinds of numbers to fill a front with.
#[derive(Clone, Copy, Debug)]
enum Kind {
    /// Sizes from 1e-6 to 1e6.
    Usual,
    /// Any bits at all: every exponent, now and then something not finite.
    Any,
    /// Mostly zeros of both signs, subnormal numbers, the largest and smallest
    /// normal ones, infinities, and what is not a number, with different bits.
    Special,
    /// Products and sums that become subnormal or vanish.
    Tiny,
}

fn number(kind: Kind, r: &mut Rng) -> f64 {
    const SPECIAL: [u64; 20] = [
        0,
        1 << 63,
        1,
        1 << 63 | 1,
        0x000f_ffff_ffff_ffff,
        0x0010_0000_0000_0000,
        0x8010_0000_0000_0000,
        0x7fef_ffff_ffff_ffff,
        0xffef_ffff_ffff_ffff,
        0x7ff0_0000_0000_0000,
        0xfff0_0000_0000_0000,
        0x7ff8_0000_0000_0000,
        0xfff8_0000_0000_0000,
        0x7ff8_0000_0000_1234,
        0xfff8_0000_0000_4321,
        0x7ff0_0000_0000_0077,
        0x3ff0_0000_0000_0000,
        0xbff0_0000_0000_0000,
        0x1ff0_0000_0000_0001,
        0x5ff0_0000_0000_0001,
    ];
    let usual = |r: &mut Rng, sizes: f64| (r.unit() - 0.5) * 10f64.powf(sizes * (r.unit() - 0.5));
    match kind {
        Kind::Usual => usual(r, 12.0),
        Kind::Any => f64::from_bits(r.next()),
        Kind::Special if r.below(3) == 0 => f64::from_bits(SPECIAL[r.below(SPECIAL.len())]),
        Kind::Special => [0.0, -0.0, 1.0, -1.0, usual(r, 2.0)][r.below(5)],
        Kind::Tiny => usual(r, 12.0) * 1e-157,
    }
}

/// A front as the kernels see it, with gaps between the columns of L and the rows
/// of U, and targets all over an array with room to spare.
struct Block<T> {
    width: usize,
    below: usize,
    right: usize,
    l: Vec<T>,
    l_step: usize,
    u: Vec<T>,
    u_step: usize,
    values: Vec<T>,
    to: Vec<u32>,
}

impl<T: Entry> Block<T> {
    fn new(kind: Kind, [width, below, right]: [usize; 3], r: &mut Rng) -> Self {
        let (l_step, u_step) = (below + r.below(4), right + r.below(4));
        let targets = below * right;
        let mut some = |n: usize| -> Vec<T> { (0..n).map(|_| T::make(|| number(kind, r))).collect() };
        let (l, u, values) = (some(width * l_step), some(width * u_step), some(targets + 5));
        // Any order, each place at most once.
        let mut to: Vec<u32> = (0..values.len() as u32).collect();
        for k in (1..to.len()).rev() {
            to.swap(k, r.below(k + 1));
        }
        to.truncate(targets);
        Block { width, below, right, l, l_step, u, u_step, values, to }
    }

    /// One entry after the other, one operation after the other.
    fn plainly(&self) -> Vec<T> {
        let mut values = self.values.clone();
        for j in 0..self.right {
            for i in 0..self.below {
                let mut sum = T::ZERO;
                for k in 0..self.width {
                    sum = T::step(sum, self.l[k * self.l_step + i], self.u[k * self.u_step + j]);
                }
                let x = &mut values[self.to[j * self.below + i] as usize];
                *x = black_box(*x) + black_box(sum);
            }
        }
        values
    }

    fn assert_same(&self, found: &[T], what: &str) {
        for (place, (found, expected)) in found.iter().zip(self.plainly()).enumerate() {
            let shape = (self.width, self.below, self.right);
            let (found, expected) = (comparable(*found), comparable(expected));
            assert!(found == expected, "{what}, {shape:?}, value {place}: {found:x?} instead of {expected:x?}");
        }
    }

    fn check_update(&self, what: &str) {
        let mut values = self.values.clone();
        let (l, u) = ((self.l.as_ptr(), self.l_step), (self.u.as_ptr(), self.u_step));
        // SAFETY: `new` made the blocks and the list as large as stated, and all
        // places in the list lie in `values`.
        unsafe { update(self.width, l, u, values.as_mut_ptr(), self.to.as_ptr(), self.below, self.right) };
        self.assert_same(&values, what);
    }

    fn check_tile<const R: usize, const C: usize>(kind: Kind, width: usize, r: &mut Rng) {
        let block = Self::new(kind, [width, R, C], r);
        let mut values = block.values.clone();
        let (l, u) = ((block.l.as_ptr(), block.l_step), (block.u.as_ptr(), block.u_step));
        // SAFETY: as in `check_update`.
        unsafe { tile::<T, R, C>(width, l, u, values.as_mut_ptr(), block.to.as_ptr(), R) };
        block.assert_same(&values, &format!("tile {R} by {C}, {kind:?}"));
    }
}

const KINDS: [Kind; 4] = [Kind::Usual, Kind::Any, Kind::Special, Kind::Tiny];

fn check_tiles<T: Entry>() {
    let r = &mut Rng::new(1);
    for round in 0..40 {
        for kind in KINDS {
            for width in (0..=MAX_WIDTH as usize + 1).filter(|w| round < 10 || *w < 6) {
                Block::<T>::check_tile::<8, 4>(kind, width, r);
                Block::<T>::check_tile::<8, 2>(kind, width, r);
                Block::<T>::check_tile::<8, 1>(kind, width, r);
                Block::<T>::check_tile::<4, 4>(kind, width, r);
                Block::<T>::check_tile::<4, 2>(kind, width, r);
                Block::<T>::check_tile::<4, 1>(kind, width, r);
                Block::<T>::check_tile::<2, 4>(kind, width, r);
                Block::<T>::check_tile::<2, 2>(kind, width, r);
                Block::<T>::check_tile::<2, 1>(kind, width, r);
                Block::<T>::check_tile::<1, 4>(kind, width, r);
                Block::<T>::check_tile::<1, 2>(kind, width, r);
                Block::<T>::check_tile::<1, 1>(kind, width, r);
            }
        }
    }
}

#[test]
fn every_tile_is_a_plain_chain_of_fused_operations() {
    check_tiles::<f64>();
    check_tiles::<C64>();
}

fn check_updates<T: Entry>() {
    let r = &mut Rng::new(2);
    for below in 0..=26 {
        for right in 0..=13 {
            for kind in KINDS {
                for width in [0, 1, 2, 3, 5, 2 + r.below(MAX_WIDTH as usize - 1)] {
                    Block::<T>::new(kind, [width, below, right], r).check_update(&format!("update, {kind:?}"));
                }
            }
        }
    }
}

#[test]
fn the_update_is_the_same_for_every_remainder_of_rows_and_columns() {
    check_updates::<f64>();
    check_updates::<C64>();
}

/// The update again, with nothing to read or write next to the blocks.
///
/// In a solver the blocks of a front lie inside the value array, and the last one
/// can end where the array ends. A form that loads one entry more than the tile has
/// computes the right numbers and passes the tests above, wherever something
/// readable follows. Here nothing does: a load or a store outside a block ends the
/// test with a signal instead of a failed assertion.
#[cfg(any(target_os = "macos", all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64"))))]
mod fenced {
    use super::*;
    use std::ffi::c_void;
    use std::ops::{Deref, DerefMut};

    unsafe extern "C" {
        fn mmap(addr: *mut c_void, len: usize, prot: i32, flags: i32, fd: i32, offset: i64) -> *mut c_void;
        fn mprotect(addr: *mut c_void, len: usize, prot: i32) -> i32;
        fn munmap(addr: *mut c_void, len: usize) -> i32;
    }

    /// A multiple of the page size, be that 4, 16 or 64 KiB.
    const STRETCH: usize = 1 << 16;
    const NO_ACCESS: i32 = 0;
    const READ_AND_WRITE: i32 = 1 | 2;
    const PRIVATE: i32 = 2;
    const ANONYMOUS: i32 = if cfg!(target_os = "macos") { 0x1000 } else { 0x20 };

    /// A copy of a slice between two stretches of memory that cannot be accessed.
    /// It ends where the second one begins, or begins where the first one ends.
    struct Fenced<T> {
        mapping: *mut c_void,
        size: usize,
        data: *mut T,
        len: usize,
    }

    impl<T: Copy> Fenced<T> {
        fn new(content: &[T], at_end: bool) -> Self {
            let bytes = size_of_val(content);
            let inside = bytes.div_ceil(STRETCH).max(1) * STRETCH;
            let size = inside + 2 * STRETCH;
            // SAFETY: the mapping is new, and the stretches named afterwards are parts
            // of it that start at multiples of the page size. `data` is where the
            // accessible part ends or begins, as far from it as the content is long.
            unsafe {
                let mapping = mmap(std::ptr::null_mut(), size, READ_AND_WRITE, PRIVATE | ANONYMOUS, -1, 0);
                assert!(mapping as isize != -1, "no memory for a fenced block");
                let first = mapping.cast::<u8>().add(STRETCH);
                let second = first.add(inside);
                assert_eq!(mprotect(mapping, STRETCH, NO_ACCESS), 0);
                assert_eq!(mprotect(second.cast(), STRETCH, NO_ACCESS), 0);
                let data = if at_end { second.sub(bytes) } else { first }.cast::<T>();
                assert!(data.is_aligned());
                std::ptr::copy_nonoverlapping(content.as_ptr(), data, content.len());
                Fenced { mapping, size, data, len: content.len() }
            }
        }
    }

    impl<T> Deref for Fenced<T> {
        type Target = [T];
        fn deref(&self) -> &[T] {
            // SAFETY: `new` put that many values there, and they live as long as `self`.
            unsafe { std::slice::from_raw_parts(self.data, self.len) }
        }
    }

    impl<T> DerefMut for Fenced<T> {
        fn deref_mut(&mut self) -> &mut [T] {
            // SAFETY: as in `deref`, and nothing else points there.
            unsafe { std::slice::from_raw_parts_mut(self.data, self.len) }
        }
    }

    impl<T> Drop for Fenced<T> {
        fn drop(&mut self) {
            // SAFETY: this is the mapping that `new` made, and nothing uses it any more.
            unsafe { munmap(self.mapping, self.size) };
        }
    }

    fn check<T: Entry>() {
        let r = &mut Rng::new(5);
        // Every remainder of rows and columns, and two full tiles in each direction.
        for below in 0..=17 {
            for right in 0..=9 {
                for width in [0, 1, 2, 5] {
                    let block = Block::<T>::new(Kind::Usual, [width, below, right], r);
                    // What the kernel may read: up to the last entry of the last column
                    // of L and of the last row of U, not the gap behind it.
                    let used = |step: usize, last: usize| if width == 0 { 0 } else { (width - 1) * step + last };
                    for at_end in [true, false] {
                        let l = Fenced::new(&block.l[..used(block.l_step, below)], at_end);
                        let u = Fenced::new(&block.u[..used(block.u_step, right)], at_end);
                        let mut values = Fenced::new(&block.values, at_end);
                        let to = Fenced::new(&block.to, at_end);
                        let (l, u) = ((l.as_ptr(), block.l_step), (u.as_ptr(), block.u_step));
                        // SAFETY: the blocks and the list are as large as stated, and all
                        // places in the list lie in `values`.
                        unsafe { update(width, l, u, values.as_mut_ptr(), to.as_ptr(), below, right) };
                        block.assert_same(&values, if at_end { "fenced at the end" } else { "fenced at the start" });
                    }
                }
            }
        }
    }

    #[test]
    fn no_tile_touches_memory_outside_its_blocks() {
        // QEMU (7.2 and 11.1) reads 16 bytes for a fused operation on one number of 8 in
        // memory, as vfnmadd231sd, so it dies here of code that is right.
        if cfg!(target_arch = "x86_64") && std::env::var_os("SUMAC_RUNNER").is_some() {
            eprintln!("skipped no_tile_touches_memory_outside_its_blocks: an emulator reads more than it should");
            return;
        }
        check::<f64>();
        check::<C64>();
    }
}

/// FNV-1a over the bits of the values.
fn hash<T: Entry>(values: &[T]) -> u64 {
    let words = values.iter().flat_map(|&x| bits(x));
    words.flat_map(u64::to_le_bytes).fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

fn matrix_files(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            matrix_files(&path, found);
        } else if path.extension().is_some_and(|e| e == "mtx") {
            found.push(path);
        }
    }
}

/// Read a matrix in MatrixMarket coordinate format. Repeated entries add up.
fn read(file: &Path) -> (Pattern, Vec<C64>) {
    let text = std::fs::read_to_string(file).unwrap();
    let symmetric = text.lines().next().unwrap().to_lowercase().ends_with("symmetric");
    let mut lines = text.lines().filter(|l| !l.starts_with('%'));
    let n: usize = lines.next().unwrap().split_whitespace().next().unwrap().parse().unwrap();
    let (mut positions, mut values) = (vec![], vec![]);
    for line in lines {
        let mut fields = line.split_whitespace();
        let mut place = || fields.next().map(|f| f.parse::<u32>().unwrap() - 1);
        let (Some(row), Some(col)) = (place(), place()) else { continue };
        let mut part = || fields.next().map_or(0.0, |f| f.parse::<f64>().unwrap());
        let value = C64::new(part(), part());
        positions.push((row, col));
        values.push(value);
        if symmetric && row != col {
            positions.push((col, row));
            values.push(value);
        }
    }
    let (p, slot) = Pattern::from_entries(n, &positions);
    let mut a = vec![C64::ZERO; p.nnz()];
    slot.iter().zip(values).for_each(|(&s, x)| a[s as usize] += x);
    (p, a)
}

/// Hashes of the factors, of the solution, and of that of the transposed system,
/// after the elimination of the matrix itself and of one with slightly other
/// values. Also the number of values in fronts of more than one pivot.
fn hashes<T: Entry>(p: &Pattern, a: &[T]) -> Option<([u64; 3], usize)> {
    let sample: Vec<f64> = a.iter().map(|x| x.magnitude()).collect();
    let sym = Symbolic::analyze(p, Some(&sample), &Settings::default()).ok()?;
    let mut f = Columns::default();
    f.clear(p.n());
    let matrix = Arranged { pattern: p, values: a, order: sym.order(), stages: sym.stages() };
    Pivoting::default().choose(matrix, 1e-3, f64::INFINITY, &mut f).ok()?;
    let mut plan = Plan::default();
    plan.build(p, sym.order(), sym.stages(), &f);
    let mut references = References::default();
    let r = &mut Rng::new(3);
    let mut all = [vec![], vec![], vec![]];
    for change in [0.0, 1e-3] {
        let a: Vec<T> = a.iter().map(|&x| x * T::from_real(1.0 + change * (r.unit() - 0.5))).collect();
        let mut v = vec![T::ZERO; plan.len];
        plan.refer(&mut references, p, &a);
        plan.load(&a, &mut v);
        let mut from = 0;
        while let Some(group) = plan.eliminate(&mut v, from, 1e5, &references, &a) {
            from = group + 1;
        }
        let b: Vec<T> = (0..p.n()).map(|_| T::make(|| r.unit() - 0.5)).collect();
        let (mut x, mut y) = (b.clone(), b);
        plan.solve(&v, &mut x);
        plan.solve_transpose(&v, &mut y);
        all[0].push(hash(&v));
        all[1].push(hash(&x));
        all[2].push(hash(&y));
    }
    let in_fronts = plan.groups.iter().filter(|g| g.width > 1).map(|g| g.count as usize * g.l_len()).sum();
    Some((all.map(|h| h[0] ^ h[1].rotate_left(1)), in_fronts))
}

/// Prints one line for each matrix file in the folder `SUMAC_MATRICES` and in the
/// folders inside it. Two versions of the kernels are the same if their lines are.
/// A real matrix is also eliminated as a complex one with made-up imaginary parts.
#[test]
#[ignore = "needs a folder of matrices in SUMAC_MATRICES"]
fn print_hashes_of_factors_and_solutions() {
    let folder = std::env::var_os("SUMAC_MATRICES").expect("SUMAC_MATRICES is not set");
    let mut files = vec![];
    matrix_files(Path::new(&folder), &mut files);
    files.sort();
    assert!(!files.is_empty(), "no matrix files");
    for file in files {
        let (p, mut a) = read(&file);
        let name = file.file_stem().unwrap().to_string_lossy().into_owned();
        let line = |kind: &str, result: Option<([u64; 3], usize)>| match result {
            Some(([lu, x, y], fronts)) => {
                println!("hash {name:<24} {kind:<7} factors {lu:016x} solution {x:016x} transposed {y:016x} fronts {fronts}")
            }
            None => println!("hash {name:<24} {kind:<7} cannot be factored"),
        };
        if a.iter().all(|x| x.im == 0.0) {
            let real: Vec<f64> = a.iter().map(|x| x.re).collect();
            line("real", hashes(&p, &real));
            let r = &mut Rng::new(4);
            a.iter_mut().for_each(|x| x.im = x.re * (r.unit() - 0.5));
        }
        line("complex", hashes(&p, &a));
    }
}
