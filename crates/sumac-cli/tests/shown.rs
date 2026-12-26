/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the command prints: the results that a deck asks for, without any option.

use std::process::{Command, Output};

const DECK: &str = "a divider
.param rb=1k
v1 in 0 dc 2 pwl(0 0 1m 2)
r1 in out 1k
r2 out 0 {rb}
.op
.tran 0.5m 1m
.print tran v(out) par('v(in)-v(out)')
.meas tran top max v(out)
.meas tran late when v(out)=0.75
.end
";

fn run(name: &str, deck: &str, options: &[&str]) -> Output {
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let file = format!("{}-{name}.cir", std::process::id());
    std::fs::write(folder.join(&file), deck).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_sumac")).current_dir(folder).args(["run", &file]).args(options).output();
    std::fs::remove_file(folder.join(&file)).unwrap();
    output.unwrap()
}

/// What stands on standard output, with the name of the deck instead of the file's and without
/// the number of rows, which is the simulator's own choice.
fn shown(name: &str, deck: &str, options: &[&str]) -> String {
    let o = run(name, deck, options);
    assert_eq!((o.status.code(), String::from_utf8_lossy(&o.stderr).as_ref()), (Some(0), ""));
    let text = String::from_utf8(o.stdout).unwrap().replace(&format!("{}-{name}", std::process::id()), name);
    let without_rows = |line: &str| line.strip_suffix(" rows").and_then(|l| l.rsplit_once(", ")).map_or(line, |l| l.0).to_string();
    text.lines().map(|l| without_rows(l) + "\n").collect()
}

#[test]
fn a_deck_shows_its_results_without_any_option() {
    let expected = "\
a divider
operating point
  v(in)      2.000000e+00 V
  v(out)     1.000000e+00 V
  i(v1)     -1.000000e-03 A
transient analysis: 0 s to 1 ms
                                   a divider
                                   Transient Analysis
--------------------------------------------------------------------------------
Index   time            v(out)          par('v(in)-v(out)')
--------------------------------------------------------------------------------
0\t0.000000e+00\t0.000000e+00\t0.000000e+00
1\t5.000000e-04\t5.000000e-01\t5.000000e-01
2\t1.000000e-03\t1.000000e+00\t1.000000e+00
measurements, transient analysis
  top  =  1.000000e+00   at 1.000000e-03
  late =  7.500000e-04
waveforms: add --raw divider.raw and open it in a viewer; --json gives all the rest as data
";
    assert_eq!(shown("divider", DECK, &[]), expected);
    // Whoever writes the waveforms need not be told how.
    let with_file = shown("divider", DECK, &["--raw", "/dev/null"]);
    assert_eq!(with_file, expected.split_inclusive('\n').filter(|l| !l.starts_with("waveforms")).collect::<String>());
    assert_eq!(shown("divider", DECK, &["--quiet"]), "");
}

/// The output rises to 1 V with 1 kOhm and to 1.6 V with 4 kOhm.
#[test]
fn a_sweep_ends_with_a_table_of_its_measurements() {
    let deck = DECK.replace(".op\n", ".step param rb list 1k 4k\n").replace("v(out)=0.75", "v(out)=1.2");
    let deck: String = deck.split_inclusive('\n').filter(|l| !l.starts_with(".print")).collect();
    let expected = "\
a divider
step 1 of 2: rb=1000
transient analysis: 0 s to 1 ms
measurements, transient analysis
  top  =  1.000000e+00   at 1.000000e-03
  late    failed: v(out) never reaches 1.2 between 0 s and 1 ms
step 2 of 2: rb=4000
transient analysis: 0 s to 1 ms
measurements, transient analysis
  top  =  1.600000e+00   at 1.000000e-03
  late =  7.500000e-04
measurements of all steps
  step    rb           top          late
     1  1000  1.000000e+00        failed
     2  4000  1.600000e+00  7.500000e-04
waveforms: add --raw steps.raw and open it in a viewer; --json gives all the rest as data
";
    assert_eq!(shown("steps", &deck, &[]), expected);
    let json = shown("steps", &deck, &["--json"]);
    assert!(json.starts_with("{\"format\": 1, \"program\": \"sumac ") && json.ends_with("}\n"), "{json}");
    assert_eq!(json.matches("\"name\": \"late\"").count(), 2, "{json}");
}
