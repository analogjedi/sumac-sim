/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A swept deck on the command line.

use sumac::raw;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const DECK: &str = "a loaded divider
.param rx=1k
v1 in 0 dc 1 pulse(0 1 0 1u 1u 1m 2m)
r1 in out {rx}
r2 out 0 rload 1k
c1 out 0 10n
.model rload r(tc1=1m)
.op
.tran 1u 50u
.step param rx list 1k 3.3k
.step r2 1k 2k 1k
.temp 27 85
.step rload(tc1) list 1m 0.3
.end
";

fn scratch(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-{name}", std::process::id()))
}

/// Run a deck. The files of the test are removed by the test.
fn run(name: &str, deck: &str, options: &[&str]) -> (Output, PathBuf) {
    let (file, out) = (scratch(&format!("{name}.cir")), scratch(&format!("{name}.raw")));
    std::fs::write(&file, deck).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_sumac"));
    let o = command.arg("run").arg(&file).arg("--raw").arg(&out).args(options).output().unwrap();
    std::fs::remove_file(file).unwrap();
    (o, out)
}

fn said(o: &Output) -> (String, String) {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (text(&o.stdout), text(&o.stderr))
}

/// The numbers in the title of a plot are given to a run of its own, which has to give the same
/// numbers to the last bit.
#[test]
fn a_step_is_the_run_with_the_values_of_its_title() {
    let (o, out) = run("all", DECK, &["--quiet", "--threads", "4"]);
    assert_eq!((o.status.code(), said(&o)), (Some(0), Default::default()));
    let all = raw::read(&out).unwrap();
    std::fs::remove_file(&out).unwrap();
    assert_eq!(all.len(), 2 * 16);
    let last = "a loaded divider [step 16 of 16: rx=3300 r2=2000 rload(tc1)=0.3 temp=85]";
    assert_eq!(all[31].info.title, last);
    for (k, step) in all.chunks(2).enumerate() {
        let title = &step[0].info.title;
        let label = title.split_once(&format!("[step {} of 16: ", k + 1)).unwrap().1.strip_suffix(']').unwrap();
        let mut options = vec!["--quiet".to_string()];
        for value in label.split(' ') {
            let (name, number) = value.split_once('=').unwrap();
            match name {
                "temp" => options.extend(["--temp".to_string(), number.to_string()]),
                "rx" => options.extend(["--param".to_string(), value.to_string()]),
                _ => options.extend(["--alter".to_string(), value.to_string()]),
            }
        }
        let options: Vec<&str> = options.iter().map(String::as_str).collect();
        let (o, out) = run("own", DECK, &options);
        assert_eq!(o.status.code(), Some(0), "{options:?}: {}", said(&o).1);
        let own = raw::read(&out).unwrap();
        std::fs::remove_file(&out).unwrap();
        assert_eq!(own.len(), 2);
        for (own, step) in own.iter().zip(step) {
            assert_eq!(own.info.title, "a loaded divider");
            assert_eq!((&own.info.signals, &own.columns), (&step.info.signals, &step.columns), "{title}");
        }
    }
}

#[test]
fn a_value_from_the_command_line_takes_the_place_of_a_sweep() {
    let (o, out) = run("given", DECK, &["--param", "rx=2k", "--temp", "27", "--alter", "r2=2k", "--alter", "rload(tc1)=0"]);
    let titles: Vec<String> = raw::read(&out).unwrap().into_iter().map(|p| p.info.title).collect();
    std::fs::remove_file(out).unwrap();
    assert_eq!(titles, ["a loaded divider"; 2]);
    let (shown, told) = said(&o);
    assert!(o.status.success() && shown.contains("  v(out)     5.000000e-01 V\n") && !shown.contains("step "), "{shown}");
    let whys: Vec<&str> = told.lines().map(|l| l.split_once(".cir:").unwrap().1).collect();
    assert_eq!(whys.len(), 4, "{told}");
    for (line, what) in [("10", "rx"), ("11", "r2"), ("12", "temp"), ("13", "rload(tc1)")] {
        let why = format!("{line}: this card is left out: '{what}' has a value from outside");
        assert!(whys.contains(&why.as_str()), "{why}: {told}");
    }
}

/// The others run, their results are written, and the exit code says that not all is well.
#[test]
fn a_step_that_fails_is_named_and_does_not_stop_the_others() {
    let deck = DECK.replace("{rx}", "{1k/rx}").replace(".step param rx list 1k 3.3k", ".step param rx 0 2 1");
    let deck: String = deck.split_inclusive('\n').filter(|l| !l.starts_with(".temp") && !l.starts_with(".step r")).collect();
    let stats = scratch("fails.json");
    let (o, out) = run("fails", &deck, &["--stats", stats.to_str().unwrap()]);
    let titles: Vec<String> = raw::read(&out).unwrap().into_iter().map(|p| p.info.title).collect();
    let counts = std::fs::read_to_string(&stats).unwrap();
    std::fs::remove_file(out).unwrap();
    std::fs::remove_file(stats).unwrap();
    let (shown, told) = said(&o);
    assert_eq!(o.status.code(), Some(1), "{told}");
    let which = |k: usize| format!("a loaded divider [step {} of 3: rx={k}]", k + 1);
    assert_eq!(titles, [which(1), which(1), which(2), which(2)]);
    assert!(told.starts_with("error: step 1 of 3 (rx=0): ") && told.contains(":4: division by zero in '{1k/rx}'"), "{told}");
    assert_eq!(told.lines().count(), 1, "{told}");
    let headings: Vec<&str> = shown.lines().filter(|l| l.starts_with("step ")).collect();
    assert_eq!(headings, ["step 1 of 3: rx=0", "step 2 of 3: rx=1", "step 3 of 3: rx=2"]);
    assert!(counts.starts_with("{\"load_s\":") && counts.contains("\"steps\":[{\"step\":1,\"values\":\"rx=0\",\"stats\":null},"), "{counts}");
    assert_eq!(counts.matches("\"unknowns\":3").count(), 2, "{counts}");
}

/// As after `| head -1`.
#[test]
fn nobody_reading_the_results_does_not_cost_the_raw_file() {
    let (file, out) = (scratch("pipe.cir"), scratch("pipe.raw"));
    std::fs::write(&file, DECK).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_sumac"));
    let mut child =
        command.arg("run").arg(&file).arg("--raw").arg(&out).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    drop(child.stdout.take());
    let o = child.wait_with_output().unwrap();
    assert_eq!((o.status.code(), said(&o).1.as_str()), (Some(0), ""));
    assert_eq!(raw::read(&out).unwrap().len(), 2 * 16);
    std::fs::remove_file(file).unwrap();
    std::fs::remove_file(out).unwrap();
}

/// The commands of docs/sweeps.md in one shell, and the table that the page shows.
#[cfg(unix)]
#[test]
fn the_page_on_sweeps_shows_what_comes_out() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let page = std::fs::read_to_string(root.join("docs/sweeps.md")).unwrap();
    let blocks = |mark: &'static str| page.split(mark).skip(1).map(|b| b.split("\n```").next().unwrap());
    // The viewer of the examples needs Python.
    let python = Command::new("python3").arg("--version").output().is_ok();
    let script: Vec<&str> =
        blocks("\n```sh\n").flat_map(str::lines).filter(|l| python || !l.starts_with("python3")).collect();
    let folder = scratch("the page");
    std::fs::create_dir_all(&folder).unwrap();
    let mut shell = Command::new("sh");
    shell.args(["-e", "-c", &script.join("\n")]).env("F", env!("CARGO_BIN_EXE_sumac")).env("W", &folder).current_dir(root);
    let o = shell.output().unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    let (shown, told) = said(&o);
    assert!(o.status.success(), "{told}");
    let table = blocks("\n```text\n").find(|b| b.starts_with("measurements of all steps")).unwrap();
    assert!(shown.contains(table), "the page shows\n{table}\nand what comes out is\n{shown}");
    // Both series of the page, the second of 100 runs.
    assert!(shown.contains("\n   100  100  "), "{shown}");
}
