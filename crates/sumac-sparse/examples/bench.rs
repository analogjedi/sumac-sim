/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Times the solver on MatrixMarket files.
//!
//! ```text
//! cargo run --release -p sumac-sparse --example bench -- a.mtx b.mtx ...
//! ```
//!
//! Every time is the median of 25 samples in microseconds, single-threaded, and
//! each sample repeats the operation for at least two milliseconds. "Both" is a
//! refactorisation followed by a solve, the work of one Newton iteration. The
//! residual is the largest of all rows, relative to the terms in its row.
//!
//! Files with complex entries are timed with complex numbers.
//!
//! With `--bits` as the first argument it times nothing and prints a hash of the bits
//! of every solution instead, which must be the same on every kind of processor.

use sumac_num::C64;
use sumac_sparse::{Accuracy, Lu, Pattern, Scalar, Settings, Symbolic};
use std::sync::Arc;
use std::time::Instant;

fn main() {
    let mut files: Vec<String> = std::env::args().skip(1).collect();
    let only_bits = files.first().is_some_and(|f| f == "--bits");
    if only_bits {
        files.remove(0);
    }
    if files.is_empty() {
        eprintln!("usage: bench [--bits] file.mtx ...");
        std::process::exit(2);
    }
    if only_bits {
        for file in &files {
            match bits(file) {
                Ok(text) => println!("{text}"),
                Err(e) => println!("{file}: {e}"),
            }
        }
        return;
    }
    println!(
        "{:<14} {:>6} {:>7} {:>8} {:>8} {:>10} {:>10} {:>10} {:>9} {:>10} {:>8}",
        "matrix", "n", "nnz", "nnz(L+U)", "flops", "analyze", "factor", "refactor", "solve", "both", "residual"
    );
    for file in &files {
        if let Err(e) = bench(file) {
            println!("{file}: {e}");
        }
    }
}

/// Factor, solve both ways, refactor with slightly other values and solve both ways
/// again. A hash (FNV-1a) of each solution, and what the solver did.
fn bits(file: &str) -> Result<String, Box<dyn std::error::Error>> {
    let (p, a, complex) = read(file)?;
    if complex {
        hashes(file, &p, a, |x| [x.re, x.im].to_vec())
    } else {
        hashes(file, &p, a.iter().map(|x| x.re).collect::<Vec<f64>>(), |x| [x].to_vec())
    }
}

fn hashes<T: Scalar>(file: &str, p: &Pattern, mut a: Vec<T>, parts: fn(T) -> Vec<f64>) -> Result<String, Box<dyn std::error::Error>> {
    let n = p.n();
    let sample: Vec<f64> = a.iter().map(|v| v.magnitude()).collect();
    let mut lu = Lu::new(Arc::new(Symbolic::analyze(p, Some(&sample), &Settings::default())?));
    let b: Vec<T> = (0..n).map(|i| T::from_real(1.0 + i as f64 / n as f64)).collect();
    let mut text = file.rsplit('/').next().unwrap().trim_end_matches(".mtx").to_string();
    for round in 0..2 {
        if round == 0 {
            lu.factor(&a)?;
        } else {
            a.iter_mut().enumerate().for_each(|(k, v)| *v = v.times(1.0 + (k % 7) as f64 / 64.0));
            lu.refactor(&a)?;
        }
        for transpose in [false, true] {
            let mut x = b.clone();
            let good = if transpose { lu.solve_transpose(&mut x) } else { lu.solve(&mut x) } == Accuracy::Good;
            let bytes = x.iter().flat_map(|&v| parts(v)).flat_map(|v| v.to_bits().to_le_bytes());
            let hash = bytes.fold(0xcbf29ce484222325u64, |h, byte| (h ^ byte as u64).wrapping_mul(0x100000001b3));
            text += &format!(" {hash:016x}{}", if good { "" } else { " (refused)" });
        }
    }
    let work = lu.work();
    text += &format!(" refined {} from scratch {} operations {:e}", work.refined, work.from_scratch(), lu.stats().operations);
    Ok(text)
}

fn bench(file: &str) -> Result<(), Box<dyn std::error::Error>> {
    let (p, a, complex) = read(file)?;
    if complex {
        time(file, &p, a)
    } else {
        time(file, &p, a.iter().map(|x| x.re).collect::<Vec<f64>>())
    }
}

fn time<T: Scalar>(file: &str, p: &Pattern, a: Vec<T>) -> Result<(), Box<dyn std::error::Error>> {
    let n = p.n();
    let sample: Vec<f64> = a.iter().map(|v| v.magnitude()).collect();
    let settings = Settings::default();
    let analyze = median(|| {
        Symbolic::analyze(p, Some(&sample), &settings).unwrap();
    });
    let mut lu = Lu::new(Arc::new(Symbolic::analyze(p, Some(&sample), &settings)?));
    lu.factor(&a)?;
    let factor = median(|| lu.factor(&a).unwrap());
    let stats = lu.stats();
    let refactor = median(|| {
        lu.refactor(&a).unwrap();
    });
    let b: Vec<T> = (0..n).map(|i| T::from_real(1.0 + i as f64 / n as f64)).collect();
    let mut x = b.clone();
    let solve = median(|| {
        x.copy_from_slice(&b);
        lu.solve(&mut x);
    });
    let both = median(|| {
        lu.refactor(&a).unwrap();
        x.copy_from_slice(&b);
        lu.solve(&mut x);
    });
    let name = file.rsplit('/').next().unwrap().trim_end_matches(".mtx");
    let residual = lu.refine(&a, &b, &mut x, 0);
    print!("{name:<14} {n:>6} {:>7} {:>8} {:>8.2e} ", p.nnz(), stats.entries, stats.operations);
    println!("{analyze:>10.2} {factor:>10.2} {refactor:>10.2} {solve:>9.2} {both:>10.2} {residual:>8.1e}");
    Ok(())
}

fn median(mut run: impl FnMut()) -> f64 {
    const SHORTEST: f64 = 2e-3;
    let mut time = |repeats: usize| {
        let start = Instant::now();
        for _ in 0..repeats {
            run();
        }
        start.elapsed().as_secs_f64()
    };
    let mut repeats = 1;
    loop {
        let t = time(repeats);
        if t >= SHORTEST {
            break;
        }
        repeats = ((1.3 * SHORTEST / t.max(1e-9) * repeats as f64) as usize).clamp(repeats + 1, 10 * repeats);
    }
    let mut samples: Vec<f64> = (0..25).map(|_| time(repeats) / repeats as f64).collect();
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2] * 1e6
}

/// Read a matrix in MatrixMarket coordinate format, and whether it is a complex one.
/// Repeated entries add up.
fn read(file: &str) -> Result<(Pattern, Vec<C64>, bool), Box<dyn std::error::Error>> {
    let text = std::fs::read_to_string(file)?;
    let mut lines = text.lines();
    let header = lines.next().ok_or("empty file")?.to_lowercase();
    let words: Vec<&str> = header.split_whitespace().collect();
    let symmetric = match words[..] {
        ["%%matrixmarket", "matrix", "coordinate", "real" | "integer" | "complex", "general"] => false,
        ["%%matrixmarket", "matrix", "coordinate", "real" | "integer", "symmetric"] => true,
        _ => return Err(format!("unsupported format '{header}'").into()),
    };
    let complex = words[3] == "complex";
    let mut lines = lines.filter(|l| !l.starts_with('%') && !l.trim().is_empty());
    let size: Vec<usize> = lines.next().ok_or("no size line")?.split_whitespace().map(str::parse).collect::<Result<_, _>>()?;
    let &[rows, cols, count] = &size[..] else { return Err("bad size line".into()) };
    if rows != cols {
        return Err(format!("the matrix is not square ({rows} x {cols})").into());
    }
    let (mut at, mut values) = (Vec::new(), Vec::new());
    for line in lines {
        let mut fields = line.split_whitespace();
        let mut field = || fields.next().ok_or_else(|| format!("incomplete line '{line}'"));
        let (r, c): (u32, u32) = (field()?.parse()?, field()?.parse()?);
        let re: f64 = field()?.parse()?;
        let im: f64 = if complex { field()?.parse()? } else { 0.0 };
        let v = C64::new(re, im);
        if r < 1 || r as usize > rows || c < 1 || c as usize > cols {
            return Err(format!("position ({r}, {c}) is outside the matrix").into());
        }
        at.push((r - 1, c - 1));
        values.push(v);
        if symmetric && r != c {
            at.push((c - 1, r - 1));
            values.push(v);
        }
    }
    let mirrored = at.iter().filter(|(r, c)| symmetric && r < c).count();
    if at.len() - mirrored != count {
        return Err(format!("{} entries instead of {count}", at.len() - mirrored).into());
    }
    let (p, slot) = Pattern::from_entries(rows, &at);
    let mut a = vec![C64::ZERO; p.nnz()];
    for (&s, v) in slot.iter().zip(values) {
        a[s as usize] += v;
    }
    Ok((p, a, complex))
}
