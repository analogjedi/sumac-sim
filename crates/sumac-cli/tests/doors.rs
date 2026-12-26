/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! One netlist, three doors: a run by itself, a step of a sweep and a block of commands. What
//! holds behind one of them holds behind the others.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

const NOISE: &str = "a resistor that is noisy or not
.param r=1k q=1
v1 a 0 dc 1 ac 1
r1 a b {r} noisy={q}
c1 b 0 1n
.noise v(b) v1 dec 5 1k 1meg
.meas noise d find onoise_spectrum at=1k
.meas noise n integ onoise_spectrum
.meas noise t param='onoise_total'
";
const OPEN: &str = "a node between two capacitors
v1 a 0 dc 1
c1 a b 1n
c2 b 0 1n
r1 a 0 {r}
.param r=1k
";
/// The resistance of `r2` is negative above 1 V at the node `c`, whatever the voltage across it.
const NEGATIVE: &str = "a divider with a resistor that turns negative
.param c=3
v1 a 0 dc 10 ac 1
vc c 0 {c}
r1 a b 1k
r2 b 0 r={1k*(1-v(c))}
";
/// Its equations have two solutions with 10 V. In one the resistance of `r2` is negative.
const SECOND: &str = "a divider with a second solution
.param v=10
v1 a 0 dc {v} ac 1
r1 a b 1k
r2 b 0 r={1k*(1-v(b)/3)}
.noise v(b) v1 dec 5 1k 2k
.meas noise d find onoise_spectrum at=1k
";
const PULSE: &str = "a low-pass
.param r=1k
v1 a 0 pulse(0 1 1u 10n 10n 5u 12u)
r1 a b {r}
c1 b 0 1n
";

struct Said {
    code: Option<i32>,
    out: String,
    err: String,
}

impl Said {
    /// The number in a line `name = number`.
    fn number(&self, name: &str) -> String {
        let line = self.out.lines().find_map(|l| l.trim_start().strip_prefix(name)?.trim_start().strip_prefix("= "));
        line.unwrap_or_else(|| panic!("no {name} in {}", self.out)).split_whitespace().next().unwrap().to_string()
    }
    /// The row of a step in the table at the end.
    fn row(&self, step: usize) -> Vec<&str> {
        let table = self.out.split("measurements of all steps\n").nth(1).unwrap_or_else(|| panic!("no table in {}", self.out));
        table.lines().nth(step).unwrap().split_whitespace().collect()
    }
}

/// A file of its own for each call: the tests run side by side.
fn file(name: &str) -> PathBuf {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("doors-{}-{}-{name}", std::process::id(), COUNT.fetch_add(1, Relaxed)))
}

fn run(name: &str, deck: &str, options: &[&str]) -> Said {
    let path = file(&format!("{name}.cir"));
    std::fs::write(&path, format!("{deck}.end\n")).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_sumac")).arg("run").arg(&path).args(options).output().unwrap();
    std::fs::remove_file(path).unwrap();
    let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
    Said { code: o.status.code(), out: text(o.stdout), err: text(o.stderr) }
}

#[test]
fn a_step_that_changes_the_noise_measures_it_like_a_run_by_itself() {
    let swept = run("noise", &format!("{NOISE}.step param r list 1k 4k\n.step param q list 1 0\n"), &[]);
    assert_eq!((swept.code, swept.err.as_str()), (Some(0), ""));
    for (step, r, q) in [(1, "1k", "1"), (2, "4k", "1"), (3, "1k", "0"), (4, "4k", "0")] {
        let one = run("noise", NOISE, &["--param", &format!("r={r}"), "--param", &format!("q={q}")]);
        let row = swept.row(step);
        assert_eq!(row[row.len() - 3..], [one.number("d"), one.number("n"), one.number("t")], "step {step}");
        // sqrt(4 k T R) at 27 C, and nothing without noise. The corner at 1 kHz is far away.
        let paper = if q == "1" { (4.0 * 1.380649e-23 * 300.15 * if r == "1k" { 1e3 } else { 4e3f64 }).sqrt() } else { 0.0 };
        let d: f64 = one.number("d").parse().unwrap();
        assert!((d - paper).abs() <= 1e-3 * paper, "{d:e} and {paper:e}");
    }
}

#[test]
fn a_block_that_changes_the_noise_measures_it_like_a_run_by_itself() {
    let block = ".control\nalter r1 = 4k\nrun\nprint noise2.onoise_total\nalter r1 noisy = 0\nnoise v(b) v1 dec 5 1k 1meg\n\
                 print noise4.onoise_total\n.endc\n";
    let block = run("block", &format!("{NOISE}{block}"), &[]);
    assert_eq!((block.code, block.err.as_str()), (Some(0), ""));
    assert_eq!(block.number("noise4.onoise_total"), "0.000000e+00");
    let one = run("block", NOISE, &["--param", "r=4k"]);
    assert_eq!(block.number("noise2.onoise_total"), one.number("t"));
}

#[test]
fn a_note_about_a_node_is_told_once_whoever_runs_the_analysis() {
    let cards = ".op\n.noise v(b) v1 dec 2 1 10\n";
    for (name, deck) in [
        ("alone", format!("{OPEN}{cards}")),
        ("steps", format!("{OPEN}{cards}.step param r list 1k 2k 3k\n")),
        ("block", format!("{OPEN}.control\nop\nalter r1 = 2k\nop\nnoise v(b) v1 dec 2 1 10\n.endc\n")),
        ("cards", format!("{OPEN}{cards}.control\nrun\nreset\nrun\n.endc\n")),
    ] {
        let o = run(name, &deck, &[]);
        assert_eq!(o.code, Some(0), "{}", o.err);
        assert!(o.err.starts_with("note: no direct current reaches v(b), ") && o.err.lines().count() == 1, "{name}: {}", o.err);
    }
}

/// The operating point asks for less than 0 ohms, and noise for 0 or less.
#[test]
fn a_negative_resistance_is_told_whoever_runs_the_analysis() {
    let (cards, noise) = (".op\n.ac dec 1 1k 1k\n", ".noise v(b) v1 dec 1 1k 1k\n");
    let op = |ohms: &str, volts: &str| format!("warning: the resistance of r2 ({ohms} with {volts} across it) is negative at the operating point: ");
    let (three, four) = (op("-2 kOhm", "20 V"), op("-3 kOhm", "15 V"));
    let quiet = "warning: noise: r2 has a resistance of 0 or below at the operating point and makes no thermal noise";
    for (name, deck, wanted) in [
        ("n-alone", format!("{NEGATIVE}{cards}"), vec![&three[..]]),
        ("n-noise", format!("{NEGATIVE}{cards}{noise}"), vec![quiet, &three]),
        ("n-steps", format!("{NEGATIVE}{cards}{noise}.step param c list 0 3 4\n"), vec![quiet, &three, &four]),
        ("n-temps", format!("{NEGATIVE}{cards}.temp 0 27 50\n"), vec![&three]),
        ("n-sweep", format!("{NEGATIVE}.dc temp 0 50 25\n"), vec![&three]),
        ("n-block", format!("{NEGATIVE}.control\nop\nop\nalter vc = 0\nop\nalter vc = 4\nop\n.endc\n"), vec![&three, &four]),
        ("n-later", format!("{NEGATIVE}.control\nalter vc = 0\nop\nalter vc = 3\nnoise v(b) v1 dec 1 1k 1k\n.endc\n"), vec![quiet, &three]),
        ("n-none", NEGATIVE.replace("c=3", "c=0") + cards + noise, vec![]),
        // 0 ohms make no noise and deliver no power.
        ("n-closed", NEGATIVE.replace("1k*(1-v(c))", "v(c)>1 ? 0 : 1k") + cards + noise, vec![quiet]),
    ] {
        let o = run(name, &deck, &[]);
        assert_eq!(o.code, Some(0), "{name}: {}", o.err);
        // The steps are run side by side, and told of in their order.
        let told: Vec<&str> = o.err.lines().chain(o.out.lines()).filter(|l| l.starts_with("warning: ")).collect();
        assert!(told.len() == wanted.len() && told.iter().zip(&wanted).all(|(t, w)| t.starts_with(w)), "{name}: {told:#?}");
    }
}

/// Noise, too, belongs to the solution without a negative resistance.
#[test]
fn whoever_runs_the_noise_finds_the_solution_that_the_circuit_has() {
    let paper = |v1: f64| {
        // v / (1 - v / 3) = v1 - v, the lower solution: v^2 - (6 + v1) v + 3 v1 = 0
        let v = 0.5 * (6.0 + v1 - ((6.0 + v1).powi(2) - 12.0 * v1).sqrt());
        let part = 1.0 - v / 3.0;
        (4.0 * 1.380649e-23 * 300.15 * (1.0 + 1.0 / part) * 1e3).sqrt() / (1.0 + 1.0 / (part * part))
    };
    let one = |v: &str| run("s-one", SECOND, &["--param", &format!("v={v}")]);
    let swept = run("s-steps", &format!("{SECOND}.step param v list 1 10 9\n"), &[]);
    let block = "alter v1 = 1\nrun\nprint noise1.onoise_spectrum[0]\nalter v1 = 10\nrun\nprint noise3.onoise_spectrum[0]\n\
                 alter v1 = 9\nrun\nprint noise5.onoise_spectrum[0]\n";
    let block = run("s-block", &format!("{SECOND}.control\n{block}.endc\n"), &[]);
    for (step, v, plot) in [(1, "1", 1), (2, "10", 3), (3, "9", 5)] {
        let (one, paper) = (one(v), paper(v.parse().unwrap()));
        assert_eq!((one.code, one.err.as_str()), (Some(0), ""));
        let d: f64 = one.number("d").parse().unwrap();
        assert!((d - paper).abs() <= 1e-5 * paper, "{v} V: {d:e} and {paper:e}");
        assert_eq!(swept.row(step).last(), Some(&one.number("d").as_str()));
        assert_eq!(block.number(&format!("noise{plot}.onoise_spectrum[0]")), one.number("d"));
    }
    for o in [swept, block] {
        assert_eq!((o.code, o.err.as_str()), (Some(0), ""));
    }
}

#[test]
fn points_only_holds_for_steps_and_blocks_and_changes_no_measurement() {
    let charge = "meas tran q integ i(v1) from=0 to=6u\n";
    for (name, deck, rows) in [
        ("p-steps", format!("{PULSE}.tran 2u 24u\n.{charge}.step param r list 1k 2k\n"), 2),
        ("p-block", format!("{PULSE}.control\ntran 2u 24u\n{charge}alter r1 = 2k\ntran 2u 24u\n{charge}.endc\n"), 2),
    ] {
        let raw = file(&format!("{name}.raw"));
        let mut found = Vec::new();
        for only in [false, true] {
            let options = ["--raw", raw.to_str().unwrap(), "--points-only"];
            let o = run(name, &deck, &options[..if only { 3 } else { 2 }]);
            assert_eq!((o.code, o.err.as_str()), (Some(0), ""));
            let charges: Vec<String> = o.out.lines().filter(|l| l.trim_start().starts_with("q = ")).map(|l| l.trim().to_string()).collect();
            let bytes = std::fs::read(&raw).unwrap();
            let count: Vec<usize> = String::from_utf8_lossy(&bytes)
                .lines()
                .filter_map(|l| l.strip_prefix("No. Points: ")?.trim().parse().ok())
                .filter(|&n| n > 1)
                .collect();
            assert_eq!((charges.len(), count.len()), (rows, rows), "{name}");
            found.push((charges, count));
        }
        std::fs::remove_file(raw).unwrap();
        assert_eq!(found[0].0, found[1].0, "{name}");
        assert!(found[0].1.iter().zip(&found[1].1).all(|(all, points)| points < all), "{name}: {found:?}");
    }
}

/// A sine wave of 5 GHz in a run of 100 ms: that step stops, and the next one runs.
#[test]
fn a_step_that_would_not_end_stops_and_the_others_go_on() {
    let deck = "clock\n.param f=1\nv1 in 0 sin(0 1 {f})\nr1 in out 1\nc1 out 0 1p\n.save v(out)\n.tran 1m 100m\n.meas tran hi max v(out)\n\
                .step param f list 5g 1\n";
    let o = run("clock", deck, &[]);
    assert_eq!(o.code, Some(1));
    assert!(o.err.starts_with("error: step 1 of 2 (f=5000000000): tran: too many points at t = ") && o.err.lines().count() == 1, "{}", o.err);
    assert_eq!((o.row(1).last(), o.row(2).last()), (Some(&"failed"), Some(&"5.877853e-01")));
}
