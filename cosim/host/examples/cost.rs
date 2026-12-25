/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What one event costs on each path, calling the engines directly, without a
//! circuit. `cargo run --release --example cost`; the machine should be idle.

use sumac_cosim::*;
use sumac_cosim_adapters::*;
use std::process::Command;
use std::time::Instant;

const NS: Tick = 1_000_000;
const REPEATS: usize = 7;

/// The same three behaviours as `tiny.sv`, in Rust, for comparison.
#[derive(Clone)]
struct Tiny(u32);

impl Model for Tiny {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("a", 1), Port::output("q", 1), Port::output("tick", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        let a = pins.high(0);
        pins.set(1, !a);
        if self.0 != 0 {
            if self.0 == 1 && !pins.first() {
                let tick = pins.high(2);
                pins.set(2, !tick);
            }
            let next = pins.now() + 5 * NS;
            pins.wake_at(next);
        }
    }
}

fn engine(folder: &Scratch, language: &str, mode: u32) -> Result<Box<dyn CosimEngine>, AnyError> {
    if language == "rust" {
        return Ok(Box::new(Native::new(Tiny(mode))));
    }
    let output = folder.library(&format!("tiny-{language}-{mode}"));
    let parameter = format!("MODE={mode}");
    let examples = root().join("host/examples");
    if language == "python" {
        let class = ["Echo", "Tick", "Silent"][mode as usize];
        build(language, &["--class", class], &[&examples.join("tiny.py")], &output)?;
    } else {
        build(language, &["--top", "tiny", "-G", &parameter], &[&examples.join("tiny.sv")], &output)?;
    }
    Ok(Box::new(Library::open(output, LibraryOptions::default())?))
}

/// Memory of the simulator processes of this program, in MB.
fn child_memory() -> f64 {
    let script = format!("ps -o rss= -p $(pgrep -P {} vvp | paste -sd, -) 2>/dev/null", std::process::id());
    let out = Command::new("sh").args(["-c", &script]).output().expect("sh");
    String::from_utf8_lossy(&out.stdout).split_whitespace().filter_map(|w| w.parse::<f64>().ok()).sum::<f64>() / 1024.0
}

/// Time per item of `count`, shortest and longest of the repeats.
fn measure(count: usize, mut body: impl FnMut()) -> String {
    let mut times: Vec<f64> = (0..REPEATS)
        .map(|_| {
            let start = Instant::now();
            body();
            start.elapsed().as_secs_f64() / count as f64
        })
        .collect();
    times.sort_by(f64::total_cmp);
    let show = |t: f64| if t < 1e-6 { format!("{:.0} ns", t * 1e9) } else { format!("{:.2} us", t * 1e6) };
    format!("{} to {}", show(times[0]), show(times[REPEATS - 1]))
}

fn main() -> Result<(), AnyError> {
    let folder = Scratch::new("cost")?;
    for language in ["rust", "verilator", "python", "icarus"] {
        let n = if language == "icarus" { 20_000 } else { 200_000 };
        let mut out = Vec::with_capacity(8);
        let start = |mode| -> Result<Box<dyn CosimEngine>, AnyError> {
            let mut e = engine(&folder, language, mode)?;
            e.start(&[Change::logic(0, false)], &mut Vec::new())?;
            Ok(e)
        };

        let mut e = start(0)?;
        let (mut t, mut a) = (0, false);
        let exchange = measure(n, || {
            for _ in 0..n {
                (t, a) = (t + NS, !a);
                out.clear();
                e.exchange(t, &[Change::logic(0, a)], &mut out).unwrap();
                assert_eq!(out.len(), 1);
            }
        });
        let empty = measure(n, || {
            for _ in 0..n {
                t += 1000;
                out.clear();
                e.advance(t, &mut out).unwrap();
                assert!(out.is_empty());
            }
        });

        let mut e = start(1)?;
        let toggle = measure(n, || {
            for _ in 0..n {
                out.clear();
                e.advance(LATEST, &mut out).unwrap();
                assert_eq!(out.len(), 1);
            }
        });
        let memory = child_memory();

        let mut e = start(2)?;
        e.watch(&[1]);
        let mut until = 2;
        let silent = measure(n, || {
            until += 5 * NS * n as Tick;
            out.clear();
            e.advance(until, &mut out).unwrap();
            assert!(out.is_empty());
        });

        let create = measure(10, || {
            for _ in 0..10 {
                e.reset().unwrap();
                e.start(&[Change::logic(0, false)], &mut Vec::new()).unwrap();
            }
        });

        println!("{language}");
        println!("  input change and answer        {exchange}");
        println!("  request with nothing to do     {empty}");
        println!("  output change found by advance {toggle}");
        println!("  internal event, not reported   {silent}");
        println!("  start again                    {create}");
        if language == "icarus" {
            println!("  memory of vvp after {} changes: {memory:.0} MB", REPEATS * n);
        }
    }
    Ok(())
}
