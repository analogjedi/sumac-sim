/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The `sumac` command as a user runs it.

use sumac::raw;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn sumac(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sumac")).args(args).output().unwrap()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn scratch(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-{name}", std::process::id()))
}

#[test]
fn usage_mistakes_end_with_a_message() {
    for args in [&[][..], &["walk"], &["run"], &["run", "a.cir", "--frobnicate"], &["run", "a.cir", "--temp", "x"]] {
        let o = sumac(args);
        assert_eq!(o.status.code(), Some(2), "{args:?}: {}", stderr(&o));
        assert!(stderr(&o).contains("usage"), "{args:?}");
    }
    assert!(sumac(&["--version"]).status.success());
}

#[test]
fn a_missing_deck_fails_with_a_message() {
    let o = sumac(&["run", "/nonexistent/deck.cir"]);
    assert!(!o.status.success());
    assert!(stderr(&o).contains("error"), "{}", stderr(&o));
}

#[test]
fn a_deck_gives_a_raw_file_and_statistics() {
    let (deck, out, stats) = (scratch("d.cir"), scratch("d.raw"), scratch("d.json"));
    let text = "divider\n.param rtop=1k\nv1 in 0 dc 2\nr1 in out {rtop}\nr2 out 0 1k\n.op\n.tran 1u 10u\n.end\n";
    std::fs::write(&deck, text).unwrap();
    let path = |p: &PathBuf| p.to_str().unwrap().to_string();
    let o =
        sumac(&["run", &path(&deck), "--raw", &path(&out), "--stats", &path(&stats), "--param", "rtop=3k", "--quiet"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(o.stdout.is_empty() && o.stderr.is_empty(), "{}", stderr(&o));
    let plots = raw::read(&out).unwrap();
    assert_eq!(plots.len(), 2);
    assert!((plots[0].signal("out").unwrap()[0] - 0.5).abs() < 1e-12);
    let json = std::fs::read_to_string(&stats).unwrap();
    assert!(json.contains("\"unknowns\":3") && json.contains("\"type\":\"tran\""), "{json}");

    // Status 1 when an analysis fails, and the deck is never overwritten.
    std::fs::write(&deck, "clash\nv1 a 0 1\nv2 a 0 2\n.op\n.end\n").unwrap();
    let o = sumac(&["run", &path(&deck)]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    let o = sumac(&["run", &path(&deck), "--raw", &path(&deck)]);
    assert_eq!(o.status.code(), Some(1));
    assert!(std::fs::read_to_string(&deck).unwrap().starts_with("clash"));
}

/// The file has rows that are no points of the solution, so that the lines between the rows hold the
/// charge. Whoever asks for the points only gets those: one per step and that of the start.
#[test]
fn the_rows_between_the_points_can_be_left_out() {
    let (deck, out, stats) = (scratch("rows.cir"), scratch("rows.raw"), scratch("rows.json"));
    std::fs::write(&deck, "rc\nv1 a 0 pulse(0 1 1u 10n 10n 5u 12u)\nr1 a b 1k\nc1 b 0 1n\nc2 a 0 1p\n.op\n.tran 24u 24u\n.end\n").unwrap();
    let path = |p: &PathBuf| p.to_str().unwrap().to_string();
    let run = |more: &[&str]| {
        let mut args = vec!["run".to_string(), path(&deck), "--raw".into(), path(&out), "--stats".into(), path(&stats), "--quiet".into()];
        args.extend(more.iter().map(|a| a.to_string()));
        let o = sumac(&args.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(o.status.success(), "{}", stderr(&o));
        let plots = raw::read(&out).unwrap();
        assert_eq!((plots.len(), plots[0].points()), (2, 1));
        let columns = plots.into_iter().nth(1).unwrap().columns;
        let moments: Vec<Vec<u64>> = (0..columns[0].len()).map(|k| columns.iter().map(|c| c[k].to_bits()).collect()).collect();
        let json = std::fs::read_to_string(&stats).unwrap();
        let accepted = json.split("\"accepted\":").last().unwrap().split(|c: char| !c.is_ascii_digit()).next().unwrap();
        (moments, accepted.parse::<usize>().unwrap())
    };
    let ((all, steps), (points, same)) = (run(&[]), run(&["--points-only"]));
    assert_eq!((points.len(), same), (steps + 1, steps));
    assert!(all.len() > points.len() + 20, "{} rows, {} points", all.len(), points.len());
    let mut rest = all.iter();
    assert!(points.iter().all(|p| rest.any(|r| r == p)), "a point is not among the rows");
}

#[test]
fn help_is_given_for_the_run_command() {
    for args in [&["--help"][..], &["run", "--help"], &["run", "a.cir", "-h"]] {
        let o = sumac(args);
        assert!(o.status.success(), "{args:?}: {}", stderr(&o));
        let said = String::from_utf8_lossy(&o.stdout);
        assert!(said.starts_with("usage"), "{args:?}: {said}");
        // Every option has a line that says what it does.
        for option in [
            "raw",
            "stats",
            "numeric",
            "preset",
            "reltol",
            "temp",
            "param",
            "alter",
            "bin-width",
            "threads",
            "json",
            "quiet",
            "write-outside",
            "include",
            "cycle-summary",
            "cycle-period",
            "cycle-source",
            "cycle-trigger",
            "cycle-level",
            "cycle-edge",
            "cycle-origin",
            "cycle-holdoff",
            "cycle-periods",
            "cycle-signal",
        ] {
            let explained = |l: &str| l.starts_with(&format!("  --{option} ")) && l.split_whitespace().count() > 5;
            assert!(said.lines().any(explained), "--{option} in {said}");
        }
        let manual = said.split_whitespace().find(|w| w.starts_with("docs/")).unwrap();
        assert!(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(manual).is_file(), "{manual}");
    }
}

#[test]
fn file_arguments_that_would_destroy_something_are_refused() {
    // One file for two outputs, spelled differently, existing or not.
    let out = scratch("both.out");
    let same = out.parent().unwrap().join(".").join(out.file_name().unwrap());
    let (out, same) = (out.to_str().unwrap(), same.to_str().unwrap());
    let o = sumac(&["run", "a.cir", "--raw", out, "--stats", same]);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    let o = sumac(&["run", "a.cir", "--raw", out, "--cycle-summary", same, "--cycle-period", "1u"]);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    let o = sumac(&["run", "a.cir", "--stats", out, "--cycle-summary", same, "--cycle-period", "1u"]);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    // An option is not a file name.
    let o = sumac(&["run", "a.cir", "--raw", "--quiet"]);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    let o = sumac(&["run", "a.cir", "--cycle-summary", "--quiet"]);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    assert!(!Path::new("--quiet").exists());
}

#[cfg(unix)]
#[test]
fn a_deck_name_that_is_not_utf8_is_not_a_crash() {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::OsStr::from_bytes(b"/nonexistent/\xff.cir");
    let o = Command::new(env!("CARGO_BIN_EXE_sumac")).arg("run").arg(name).output().unwrap();
    assert!(matches!(o.status.code(), Some(1 | 3)), "{:?}: {}", o.status, stderr(&o));
}

/// The deck and what it includes, under any name, for both outputs.
#[test]
fn no_file_of_the_circuit_is_overwritten() {
    let folder = scratch("inputs");
    std::fs::create_dir_all(&folder).unwrap();
    let files = [
        ("deck.cir", "t\n.include a.inc\nv1 a 0 1\n.op\n.end\n"),
        ("a.inc", ".lib b.lib tt\n"),
        ("b.lib", ".lib tt\nr1 a 0 1k\n.endl\n"),
    ];
    for (name, text) in files {
        std::fs::write(folder.join(name), text).unwrap();
    }
    std::fs::hard_link(folder.join("b.lib"), folder.join("other.raw")).unwrap();
    let path = |name: &str| folder.join(name).to_str().unwrap().to_string();
    for name in ["deck.cir", "a.inc", "b.lib", "./a.inc", "other.raw"] {
        for option in ["--raw", "--stats", "--cycle-summary"] {
            let mut args = vec!["run".to_string(), path("deck.cir"), option.to_string(), path(name)];
            if option == "--cycle-summary" {
                args.extend(["--cycle-period".to_string(), "1u".to_string()]);
            }
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            let o = sumac(&refs);
            assert_eq!(o.status.code(), Some(1), "{option} {name}");
            assert!(stderr(&o).contains("not overwriting"), "{option} {name}: {}", stderr(&o));
        }
    }
    for (name, text) in files {
        assert_eq!(std::fs::read_to_string(folder.join(name)).unwrap(), text);
    }
    assert!(sumac(&["run", &path("deck.cir"), "--raw", &path("fine.raw")]).status.success());
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The cause of an error is often a card that was skipped or taken for the title.
#[test]
fn a_warning_is_shown_before_the_error_that_it_explains() {
    let deck = scratch("explained.cir");
    let decks = [
        ("t\nv1 a 0 1\nr1 a 0 1k\n.disto dec 10 1 1g\n.end\n", "'.disto'", "error: no analysis"),
        (".model dd d\nv1 a 0 1\nd1 a 0 dd\n.op\n.end\n", "the first line is the title", "unknown model 'dd'"),
    ];
    for (text, warning, error) in decks {
        std::fs::write(&deck, text).unwrap();
        let o = sumac(&["run", deck.to_str().unwrap(), "--quiet"]);
        assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
        let said = stderr(&o);
        let lines: Vec<&str> = said.lines().collect();
        assert_eq!(lines.len(), 2, "{said}");
        assert!(lines[0].starts_with("warning: ") && lines[0].contains(warning) && lines[1].contains(error), "{said}");
    }
    std::fs::remove_file(&deck).unwrap();
}

/// Something is wrong with each of these, and the user is told what.
#[test]
fn a_refused_or_failed_run_leaves_no_empty_file() {
    let folder = scratch("refused");
    std::fs::create_dir_all(&folder).unwrap();
    let path = |name: &str| folder.join(name).to_str().unwrap().to_string();
    let decks = [
        ("none", "t\nv1 a 0 1\nr1 a 0 1k\n.end\n", "no analysis"),
        ("hollow", "t\n.subckt top a\nv1 a 0 1\nr1 a 0 1k\n.ends\n.op\n.end\n", "the circuit has no elements"),
        ("jfet", "t\nj1 d g 0 m\n.op\n.end\n", "JFET"),
        ("model", "t\nv1 a 0 1\nd1 a 0 nosuch\n.op\n.end\n", "nosuch"),
        ("clash", "t\nv1 a 0 1\nv2 a 0 2\n.op\n.end\n", "raw: no file is left, nothing was computed"),
    ];
    for (name, text, says) in decks {
        std::fs::write(folder.join("deck.cir"), text).unwrap();
        let (raw, stats) = (path(&format!("{name}.raw")), path(&format!("{name}.json")));
        for older in [false, true] {
            if older {
                std::fs::write(&raw, "older").unwrap();
            }
            let o = sumac(&["run", &path("deck.cir"), "--raw", &raw, "--stats", &stats]);
            assert_eq!(o.status.code(), Some(1), "{name}: {}", stderr(&o));
            assert!(stderr(&o).contains(says), "{name}: {}", stderr(&o));
            // The statistics of an analysis that failed say why.
            assert_eq!(Path::new(&stats).exists(), name == "clash");
            // Refused, it leaves what an earlier run wrote. Having run, it does not:
            // that would look like its own results.
            let left = std::fs::read_to_string(&raw).ok();
            assert_eq!(left.as_deref(), (older && name != "clash").then_some("older"), "{name}");
        }
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The same for every kind of analysis: none of these has a first point.
#[test]
fn an_analysis_without_a_point_leaves_no_raw_file() {
    let folder = scratch("pointless");
    std::fs::create_dir_all(&folder).unwrap();
    let path = |name: &str| folder.join(name).to_str().unwrap().to_string();
    let cards = [
        ".op",
        ".dc v1 0 1 0.5",
        ".dc temp 0 50 25",
        ".ac dec 2 1 100",
        ".noise v(a) v1 dec 2 1 100",
        ".tran 1n 10n",
    ];
    for card in cards {
        std::fs::write(folder.join("deck.cir"), format!("t\nv1 a 0 dc 1 ac 1\nv2 a 0 2\nr1 a 0 1k\n{card}\n.end\n")).unwrap();
        std::fs::write(folder.join("out.raw"), "older").unwrap();
        let o = sumac(&["run", &path("deck.cir"), "--raw", &path("out.raw"), "--stats", &path("out.json")]);
        assert_eq!(o.status.code(), Some(1), "{card}: {}", stderr(&o));
        assert!(stderr(&o).contains("out.raw: no file is left, nothing was computed"), "{card}: {}", stderr(&o));
        assert!(!folder.join("out.raw").exists(), "{card}: a raw file without a point is left");
        // The statistics say why.
        assert!(std::fs::read_to_string(folder.join("out.json")).unwrap().contains("no unique solution"), "{card}");
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Notes tell what decided about a node, and `--quiet` hides them. It does not hide the
/// warnings that a source depends on a node that nothing holds, and that charge which a source
/// has passed on decides about a level.
#[test]
fn quiet_hides_notes_but_no_warnings() {
    let deck = scratch("notes.cir");
    let passed = "cc a m 1u\nrm m 0 1meg\ng1 0 out m 0 1m\nc3 out 0 1n\n";
    std::fs::write(&deck, format!("t\nv1 a 0 2\nc1 a b 1p\nc2 b 0 3p\ne1 x 0 y 0 1\nr1 x 0 1k\n{passed}.op\n.end\n")).unwrap();
    let raw = scratch("notes.raw");
    let run = |more: &[&str]| {
        let o = sumac(&[&["run", deck.to_str().unwrap(), "--raw", raw.to_str().unwrap()], more].concat());
        assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
        stderr(&o)
    };
    let note = "note: no direct current reaches v(b)";
    let warnings = ["warning: nothing links v(y) with ground", "warning: no direct current fixes the level v(out) = 2 MV"];
    let warned = |said: &str| warnings.iter().all(|w| said.contains(w));
    let said = run(&[]);
    assert!(said.contains(note) && warned(&said), "{said}");
    let said = run(&["--quiet"]);
    assert!(!said.contains("note:") && warned(&said), "{said}");
    std::fs::remove_file(&deck).unwrap();
    std::fs::remove_file(&raw).unwrap();
}

/// The folder of an older raw file does not let it be removed. The user still
/// reads why nothing was computed, and that the file is not of this run.
#[cfg(unix)]
#[test]
fn an_older_file_that_cannot_be_removed_does_not_hide_the_error() {
    use std::os::unix::fs::PermissionsExt;
    let folder = scratch("stuck");
    let locked = folder.join("locked");
    std::fs::create_dir_all(&locked).unwrap();
    let path = |p: &Path| p.to_str().unwrap().to_string();
    std::fs::write(folder.join("deck.cir"), "t\nv1 a 0 1\nv2 a 0 2\n.op\n.end\n").unwrap();
    std::fs::write(locked.join("old.raw"), "older").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
    // The administrator may do it all the same, and then there is nothing to see.
    let stuck = std::fs::File::create(locked.join("probe")).is_err();
    let raw = path(&locked.join("old.raw"));
    let o = sumac(&["run", &path(&folder.join("deck.cir")), "--raw", &raw, "--stats", &path(&folder.join("out.json"))]);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    if stuck {
        assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
        assert!(stderr(&o).contains("no unique solution"), "{}", stderr(&o));
        assert!(stderr(&o).contains("is not of this run and could not be removed"), "{}", stderr(&o));
        assert!(!stderr(&o).contains("no file is left"), "{}", stderr(&o));
        assert_eq!(std::fs::read_to_string(&raw).unwrap(), "older");
        assert!(std::fs::read_to_string(folder.join("out.json")).unwrap().contains("no unique solution"));
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn raw_output_does_not_overwrite_an_included_file() {
    let dir = scratch("overwrite");
    std::fs::create_dir_all(&dir).unwrap();
    let part = "r2 out 0 3k\n";
    std::fs::write(dir.join("part.inc"), part).unwrap();
    std::fs::write(dir.join("deck.cir"), "t\nv1 in 0 1\nr1 in out 1k\n.include part.inc\n.op\n.end\n").unwrap();
    let done = Command::new(env!("CARGO_BIN_EXE_sumac"))
        .args(["run", "deck.cir", "--raw", "part.inc", "--quiet"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert_eq!(std::fs::read(dir.join("part.inc")).unwrap(), part.as_bytes(), "the input was overwritten");
    assert!(!done.status.success(), "the command should refuse");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Files of the test below may not grow beyond this many bytes.
#[cfg(unix)]
const LARGEST_FILE: u64 = 200_000_000;

/// Whoever starts the tests in the background may have interrupts ignored, and
/// the command would respect that and run for ever. Its deck asks for a thousand
/// million points, so the system ends it when a file gets too large, even if
/// nobody is left to do so.
#[cfg(unix)]
fn heed_interrupts_and_limit_files(command: &mut Command) -> &mut Command {
    use std::ffi::c_int;
    use std::os::unix::process::CommandExt;
    extern "C" {
        fn signal(number: c_int, handler: usize) -> usize;
        fn setrlimit(resource: c_int, limit: *const [u64; 2]) -> c_int;
    }
    // Both numbers are the same on Linux and macOS.
    const SIGINT: c_int = 2;
    const RLIMIT_FSIZE: c_int = 1;
    let prepare = || {
        // 0 is SIG_DFL.
        unsafe { signal(SIGINT, 0) };
        match unsafe { setrlimit(RLIMIT_FSIZE, &[LARGEST_FILE; 2]) } {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
        }
    };
    unsafe { command.pre_exec(prepare) }
}

/// A command that is ended, and its files removed, however the test ends.
#[cfg(unix)]
struct Running {
    child: std::process::Child,
    files: Vec<PathBuf>,
}

#[cfg(unix)]
impl Drop for Running {
    fn drop(&mut self) {
        // Both do nothing if it has ended already.
        let _ = self.child.kill();
        let _ = self.child.wait();
        for file in &self.files {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// Sends a signal. Not with the program `kill`, which small Linux images lack.
#[cfg(unix)]
fn send(child: &std::process::Child, signal: std::ffi::c_int) {
    use std::ffi::c_int;
    extern "C" {
        fn kill(process: c_int, signal: c_int) -> c_int;
    }
    // The child has not been waited for, so the number is still its own.
    assert_eq!(unsafe { kill(child.id() as c_int, signal) }, 0);
}

/// What Ctrl-C does.
#[cfg(unix)]
fn interrupt(child: &std::process::Child) {
    // SIGINT.
    send(child, 2);
}

#[cfg(unix)]
#[test]
fn control_c_leaves_a_valid_raw_file() {
    let (deck, out) = (scratch("long.cir"), scratch("long.raw"));
    let text = "long\nv1 in 0 pulse(0 1 0 1p 1p 1 2)\nr1 in out 1k\nc1 out 0 1n\n.save v(out)\n.op\n.tran 1n 1 0 1n\n.tran 1n 1u\n.end\n";
    std::fs::write(&deck, text).unwrap();
    let child = heed_interrupts_and_limit_files(&mut Command::new(env!("CARGO_BIN_EXE_sumac")))
        .args([Path::new("run"), &deck, Path::new("--raw"), &out])
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut running = Running { child, files: vec![deck, out.clone()] };
    let child = &mut running.child;
    let patience = std::time::Duration::from_secs(20);
    // Points of the transient on the disk prove that it is under way.
    let started = std::time::Instant::now();
    while !raw::read(&out).is_ok_and(|p| p.len() == 2 && p[1].points() > 0) {
        assert!(child.try_wait().unwrap().is_none(), "ended before it was interrupted");
        if started.elapsed() > patience {
            panic!("no point of the transient analysis reached the file");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    interrupt(child);
    let sent = std::time::Instant::now();
    while child.try_wait().unwrap().is_none() {
        if sent.elapsed() > patience {
            panic!("the command did not stop when it was interrupted");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let mut said = String::new();
    std::io::Read::read_to_string(child.stderr.as_mut().unwrap(), &mut said).unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(130), "{said}");
    assert!(said.contains("cancelled at t = ") && said.contains("interrupted"), "{said}");
    println!("{} bytes written", out.metadata().unwrap().len());
    let plots = raw::read_marked(&out).unwrap();
    assert_eq!(plots.iter().map(|p| p.1).collect::<Vec<_>>(), [false, true]);
    let plot = &plots[1].0;
    let (t, v) = (&plot.columns[0], plot.signal("out").unwrap());
    for (t, v) in t.iter().zip(v) {
        assert!((v - (1.0 - (-t / 1e-6).exp())).abs() < 2e-3, "{v} at {t}");
    }
}

/// The steps that have ended are in the file, those under way as far as they came, and the
/// others are counted.
#[cfg(unix)]
#[test]
fn control_c_stops_a_sweep() {
    let (deck, out) = (scratch("sweep.cir"), scratch("sweep.raw"));
    let text = "sweep\n.param rx=1\nv1 in 0 pulse(0 1 0 1p 1p 1 2)\nr1 in out {rx}\nc1 out 0 1n\n.save v(out)\n.tran 1n 100u 0 1n\n.step param rx 1 10000 1\n.end\n";
    std::fs::write(&deck, text).unwrap();
    let child = heed_interrupts_and_limit_files(&mut Command::new(env!("CARGO_BIN_EXE_sumac")))
        .args([Path::new("run"), &deck, Path::new("--raw"), &out, Path::new("--threads"), Path::new("4")])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut running = Running { child, files: vec![deck, out.clone()] };
    let child = &mut running.child;
    let started = std::time::Instant::now();
    while !raw::read(&out).is_ok_and(|p| p.len() > 1) {
        assert!(child.try_wait().unwrap().is_none(), "ended before it was interrupted");
        assert!(started.elapsed() < std::time::Duration::from_secs(20), "no step reached the file");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    interrupt(child);
    let mut said = String::new();
    std::io::Read::read_to_string(child.stderr.as_mut().unwrap(), &mut said).unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(130), "{said}");
    let plots = raw::read_marked(&out).unwrap();
    for (k, (plot, broken)) in plots.iter().enumerate() {
        assert_eq!(plot.info.title, format!("sweep [step {} of 10000: rx={}]", k + 1, k + 1));
        assert!(*broken || plot.columns[0].last() == Some(&100e-6), "{k}");
    }
    let stopped = plots.iter().filter(|p| p.1).count();
    assert!(stopped <= 4 && said.matches("cancelled at t = ").count() == stopped, "{stopped}: {said}");
    // One that was stopped before its first point has begun, but there is nothing of it in the file.
    let nothing_yet = said.matches(": tran: cancelled\n").count();
    let left = format!("interrupted: {} of 10000 steps were not run\n", 10000 - plots.len() - nothing_yet);
    assert!(said.contains(&left), "{left}: {said}");
}

/// A sine wave of 5 GHz that nobody switched off, in a run of 500 million of its periods.
/// It would fill the disk. Instead it stops by itself, says why and keeps the points so far.
#[cfg(unix)]
#[test]
fn a_run_that_would_not_end_stops_by_itself() {
    let (deck, out) = (scratch("clock.cir"), scratch("clock.raw"));
    let text = "clock\nv1 in 0 sin(0 1 5g)\nr1 in out 1\nc1 out 0 1p\n.save v(out)\n.tran 1m 100m\n.end\n";
    std::fs::write(&deck, text).unwrap();
    let o = heed_interrupts_and_limit_files(&mut Command::new(env!("CARGO_BIN_EXE_sumac")))
        .args([Path::new("run"), &deck, Path::new("--raw"), &out, Path::new("--quiet")])
        .output()
        .unwrap();
    let said = stderr(&o);
    assert_eq!(o.status.code(), Some(1), "{said}");
    assert!(said.starts_with("error: tran: too many points at t = ") && said.lines().count() == 1, "{said}");
    let plots = raw::read_marked(&out).unwrap();
    assert!(plots.len() == 1 && plots[0].1, "the plot is not marked as incomplete");
    assert_eq!(plots[0].0.points(), 5_000_001);
    assert!(out.metadata().unwrap().len() < 80_001_000);
    for file in [deck, out] {
        std::fs::remove_file(file).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn cycle_summaries_report_completion_refusals_warnings_and_interrupts() {
    let folder = scratch("cycles-cli");
    std::fs::create_dir_all(&folder).unwrap();
    let path = |name: &str| folder.join(name).to_str().unwrap().to_string();

    // 1. Usage mistakes exit with 2.
    for bad in [
        &["run", "a.cir", "--cycle-summary", "c.csv"][..],
        &["run", "a.cir", "--cycle-period", "1u"],
        &["run", "a.cir", "--cycle-summary", "c.csv", "--cycle-period", "1u", "--cycle-level", "0.5"],
        &["run", "a.cir", "--cycle-summary", "c.csv", "--cycle-period", "1u", "--cycle-edge", "rise"],
        &["run", "a.cir", "--cycle-summary", "c.csv", "--cycle-period", "1u", "--cycle-holdoff", "10n"],
    ] {
        assert_eq!(sumac(bad).status.code(), Some(2), "{bad:?}");
    }

    // 2. Refusals before step 1 leave an older CSV untouched.
    let csv = path("out.csv");
    for (name, text, needle) in [
        ("step", "s\n.param r=1k\nv1 a 0 1\nr1 a 0 {r}\n.step param r list 1k 2k\n.tran 10n 1u\n.end\n", "sweep"),
        ("temp", "t\nv1 a 0 1\nr1 a 0 1k\n.temp 27 85\n.tran 10n 1u\n.end\n", "sweep"),
        ("ctl", "c\nv1 a 0 1\nr1 a 0 1k\n.tran 10n 1u\n.control\nrun\n.endc\n.end\n", ".control"),
        ("two", "w\nv1 a 0 1\nr1 a 0 1k\n.op\n.tran 10n 1u\n.end\n", "one transient analysis"),
        ("huge", "h\nv1 a 0 1\nr1 a 0 1k\n.tran 10n 20u\n.end\n", "1e9"),
    ] {
        let d = path(&format!("{name}.cir"));
        std::fs::write(&d, text).unwrap();
        std::fs::write(&csv, "older").unwrap();
        let period = if name == "huge" { "1e-25" } else { "500n" };
        let o = sumac(&["run", &d, "--cycle-summary", &csv, "--cycle-period", period]);
        assert_eq!(o.status.code(), Some(1), "{name}: {}", stderr(&o));
        assert!(stderr(&o).contains(needle), "{name}: {}", stderr(&o));
        assert_eq!(std::fs::read_to_string(&csv).unwrap(), "older", "{name}");
    }

    // Unrecorded trigger or signal is refused before step 1 and leaves any older CSV untouched.
    let saved_deck = path("saved.cir");
    std::fs::write(&saved_deck, "s\nv1 in 0 pulse(0 1 0 1n 1n 500n 1u)\nr1 in out 1k\n.save v(out)\n.tran 10n 2u\n.end\n").unwrap();
    std::fs::write(&csv, "older").unwrap();
    let o = sumac(&["run", &saved_deck, "--cycle-summary", &csv, "--cycle-trigger", "v(in)", "--cycle-level", "0.5"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(stderr(&o).contains(".save"), "{}", stderr(&o));
    assert_eq!(std::fs::read_to_string(&csv).unwrap(), "older");

    let o = sumac(&["run", &saved_deck, "--cycle-summary", &csv, "--cycle-period", "1u", "--cycle-signal", "v(in)"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(stderr(&o).contains("v(in)"), "{}", stderr(&o));
    assert_eq!(std::fs::read_to_string(&csv).unwrap(), "older");

    // Origin after stop time warns cleanly, and exact 1e9 budget (`20 us / 20 fs`) is accepted.
    let budget_deck = path("budget20.cir");
    std::fs::write(&budget_deck, "b\nv1 a 0 1\nr1 a 0 1k\n.tran 10u 20u\n.end\n").unwrap();
    let o = sumac(&["run", &budget_deck, "--cycle-summary", &csv, "--cycle-period", "20f", "--cycle-origin", "25u", "--quiet"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(stderr(&o).contains("not before the end"), "{}", stderr(&o));
    assert!(std::fs::read_to_string(&csv).unwrap().ends_with("# end of run: complete\n"));

    // Documented `examples/buck.cir` command matches the sample row in `docs/manual.md`.
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let buck_deck = repo.join("examples/buck.cir");
    let buck_csv = path("buck.csv");
    let o = sumac(&[
        "run",
        buck_deck.to_str().unwrap(),
        "--cycle-summary",
        &buck_csv,
        "--cycle-source",
        "vg",
        "--cycle-signal",
        "v(out)",
        "--cycle-signal",
        "i(l1)",
        "--quiet",
    ]);
    assert!(o.status.success(), "{}", stderr(&o));
    let buck_text = std::fs::read_to_string(&buck_csv).unwrap();
    let buck_row = buck_text.lines().nth(1).expect("first cycle row");
    let manual = std::fs::read_to_string(repo.join("docs/manual.md")).unwrap();
    let header_line = "cycle,t_start,t_end,points,complete,signal,integ,avg,rms,min,min_at,max,max_at,pp,first,last";
    let sample_row = manual
        .lines()
        .skip_while(|&l| l != header_line)
        .nth(1)
        .expect("manual sample row");
    let actual_cells: Vec<&str> = buck_row.split(',').collect();
    let sample_cells: Vec<&str> = sample_row.split(',').collect();
    assert_eq!(actual_cells.len(), 16);
    assert_eq!(sample_cells.len(), 16);
    for (k, (act, doc)) in actual_cells.iter().zip(&sample_cells).enumerate() {
        if let Some(prefix) = doc.strip_suffix("...") {
            assert!(prefix.len() >= 7 && act.starts_with(prefix), "col {k}: {act} does not start with {prefix}");
        } else {
            assert_eq!(act, doc, "col {k}");
        }
    }

    // 3. Complete run with .four, .print, .meas warns naming all three, writes `# end of run: complete`, and supports `--json`.
    let post_deck = path("post.cir");
    std::fs::write(
        &post_deck,
        "p\nv1 in 0 sin(0 1 1meg)\nr1 in out 1k\nc1 out 0 100p\n.tran 10n 2u\n.four 1meg v(out)\n.print tran v(out)\n.meas tran pk max v(out)\n.end\n",
    )
    .unwrap();
    let o = sumac(&["run", &post_deck, "--cycle-summary", &csv, "--cycle-source", "v1", "--cycle-signal", "v(out)", "--json"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let warn_text = stderr(&o);
    assert!(
        warn_text.contains("--cycle-summary keeps no waveform")
            && warn_text.contains(".four")
            && warn_text.contains(".print")
            && warn_text.contains(".meas"),
        "{warn_text}"
    );
    let out_json = String::from_utf8_lossy(&o.stdout);
    assert!(out_json.contains("\"exit\": 0"), "{out_json}");
    let csv_text = std::fs::read_to_string(&csv).unwrap();
    let lines: Vec<&str> = csv_text.lines().collect();
    assert_eq!(lines[0], "cycle,t_start,t_end,points,complete,signal,integ,avg,rms,min,min_at,max,max_at,pp,first,last");
    assert_eq!(lines.last().copied(), Some("# end of run: complete"), "{csv_text}");
    assert_eq!(lines.len(), 4, "{csv_text}");

    // Silent trigger warns and still closes cleanly.
    let o = sumac(&["run", &saved_deck, "--cycle-summary", &csv, "--cycle-trigger", "v(out)", "--cycle-level", "5", "--quiet"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(stderr(&o).contains("v(out)") && stderr(&o).contains("no cycles were recorded"), "{}", stderr(&o));
    assert!(std::fs::read_to_string(&csv).unwrap().ends_with("# end of run: complete\n"));

    // 4. Midway failure writes `# end of run: INCOMPLETE, stopped at t = ...` and exits with 1.
    let fail_deck = path("fail.cir");
    std::fs::write(&fail_deck, "f\nv1 a 0 pwl(0 1 2u 1e205)\nr1 a 0 1k\n.tran 50n 3u\n.end\n").unwrap();
    let o = sumac(&["run", &fail_deck, "--cycle-summary", &csv, "--cycle-period", "500n", "--quiet"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    let fail_csv = std::fs::read_to_string(&csv).unwrap();
    assert!(
        fail_csv.lines().last().is_some_and(|l| l.starts_with("# end of run: INCOMPLETE, stopped at t = ")),
        "{fail_csv}"
    );

    // 5. Ctrl-C interrupts promptly, marks the CSV INCOMPLETE, and reports kept cycles.
    let long_deck = path("long_cyc.cir");
    let long_csv = folder.join("long_cyc.csv");
    std::fs::write(&long_deck, "l\nv1 in 0 pulse(0 1 0 1p 1p 500n 1u)\nr1 in out 1k\nc1 out 0 1n\n.save v(out)\n.tran 1n 1 0 1n\n.end\n").unwrap();
    let child = heed_interrupts_and_limit_files(&mut Command::new(env!("CARGO_BIN_EXE_sumac")))
        .args([
            Path::new("run"),
            Path::new(&long_deck),
            Path::new("--cycle-summary"),
            &long_csv,
            Path::new("--cycle-period"),
            Path::new("1u"),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut running = Running { child, files: Vec::new() };
    let child = &mut running.child;
    let started = std::time::Instant::now();
    while !std::fs::read_to_string(&long_csv).is_ok_and(|s| s.lines().count() > 5) {
        assert!(child.try_wait().unwrap().is_none(), "ended before interrupt");
        assert!(started.elapsed() < std::time::Duration::from_secs(20), "no cycles reached disk");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    interrupt(child);
    let mut said = String::new();
    std::io::Read::read_to_string(child.stderr.as_mut().unwrap(), &mut said).unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(130), "{said}");
    assert!(said.contains("holds the cycles computed until then"), "{said}");
    let kept_csv = std::fs::read_to_string(&long_csv).unwrap();
    let last_line = kept_csv.lines().last().unwrap_or("");
    assert!(last_line.starts_with("# end of run: INCOMPLETE, stopped at t = "), "{kept_csv}");
    if let Some(last_data) = kept_csv.lines().rev().nth(1).filter(|l| !l.starts_with("cycle,")) {
        let t_end: f64 = last_data.split(',').nth(2).unwrap().parse().unwrap();
        let t_stop: f64 = last_line
            .strip_prefix("# end of run: INCOMPLETE, stopped at t = ")
            .unwrap()
            .strip_suffix(" s")
            .unwrap()
            .parse()
            .unwrap();
        assert!(t_stop >= t_end, "trailer stop {t_stop:e} < last row t_end {t_end:e}");
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

/// `tools/linux-check` promises to remove its container however it ends, and a
/// terminal that is closed ends it with a hangup. A script stands in for Docker
/// and writes down what it is asked, so this needs no Docker.
#[cfg(unix)]
#[test]
fn linux_check_removes_its_container_after_a_hangup() {
    use std::io::BufRead;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    extern "C" {
        fn signal(number: std::ffi::c_int, handler: usize) -> usize;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // The tool asks git which commit to check, and refuses to mount a path with a comma.
    let answers = |program: &str, args: &[&str]| {
        Command::new(program).args(args).current_dir(&repo).output().is_ok_and(|o| o.status.success())
    };
    let cloned = answers("git", &["rev-parse", "--verify", "HEAD^{commit}"]) && !repo.to_string_lossy().contains(',');
    if !(cloned && answers("python3", &["--version"])) {
        println!("skipped linux_check_removes_its_container_after_a_hangup: it needs python3, git and a clone");
        return;
    }
    let folder = scratch("stand-in for docker");
    std::fs::create_dir_all(&folder).unwrap();
    let (docker, asked) = (folder.join("docker"), folder.join("asked"));
    // Its container lasts until it is removed, as a real one would.
    let stand_in = r#"#!/bin/sh
echo "$*" >> "$ASKED"
case "$1" in
    version) echo 1.0 ;;
    run) echo $$ > "$ASKED.run"; echo started; exec sleep 20 ;;
    rm) kill "$(cat "$ASKED.run")" ;;
esac
"#;
    std::fs::write(&docker, stand_in).unwrap();
    std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o755)).unwrap();
    let usual = std::env::var_os("PATH").unwrap();
    let path = std::env::join_paths(std::iter::once(folder.clone()).chain(std::env::split_paths(&usual))).unwrap();
    let mut tool = Command::new("python3");
    // Whoever starts the tests with nohup has hangups ignored, and the tool would
    // respect that. 1 is SIGHUP and 0 is SIG_DFL, on Linux and on macOS.
    let heed_hangups = || {
        unsafe { signal(1, 0) };
        Ok(())
    };
    unsafe { tool.pre_exec(heed_hangups) };
    let mut tool = tool
        .arg("-B")
        .arg(repo.join("tools/linux-check"))
        .arg("--logs")
        .arg(folder.join("logs"))
        .env("PATH", path)
        .env("ASKED", &asked)
        .env("SUMAC_REFEREE_ROOT", &folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = String::new();
    let mut lines = std::io::BufReader::new(tool.stdout.take().unwrap());
    while !said.ends_with("started\n") {
        assert!(lines.read_line(&mut said).unwrap() > 0, "it ended before the container ran: {said}");
    }
    // SIGHUP.
    send(&tool, 1);
    let status = tool.wait().unwrap();
    let asked = std::fs::read_to_string(&asked).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(status.code(), Some(129), "{said}");
    let removed = asked.lines().filter(|l| l.starts_with("rm --force --volumes sumac-linux-check-")).count();
    assert_eq!(removed, 1, "{asked}");
}

/// The command blocks of docs/manual.md are pasted into shells that split a
/// variable at a blank unless it is quoted, and clones live in folders with
/// names like "My Projects".
#[cfg(unix)]
#[test]
fn the_documented_commands_work_in_a_folder_with_a_blank() {
    let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/manual.md")).unwrap();
    // The blocks marked sh, each with the number of its first line.
    let mut blocks: Vec<(usize, Vec<&str>)> = Vec::new();
    let mut open = false;
    for (k, line) in text.lines().enumerate() {
        match (open, line.trim()) {
            (false, "```sh") => {
                blocks.push((k + 2, Vec::new()));
                open = true;
            }
            (true, "```") => open = false,
            (true, _) => blocks.last_mut().unwrap().1.push(line),
            _ => {}
        }
    }
    // No variable stands outside double quotes, except in the files that the
    // blocks write out as they are.
    for (start, lines) in &blocks {
        let mut copied = false;
        for (k, line) in lines.iter().enumerate() {
            if copied {
                copied = *line != "END";
                continue;
            }
            copied = line.ends_with("<<'END'");
            let outside: String = line.split('"').step_by(2).collect();
            assert!(!outside.contains('$'), "docs/manual.md:{}: a variable outside quotes: {line}", start + k);
        }
    }
    // The examples of the command line, run as a reader would, at the root of the
    // clone. Those with the SkyWater kit need the kit, and take long. Those with
    // GF180MCU and SG13G2 run where the kit is at the place that they name. The
    // one that fetches the kits needs a network: tools/test_first_run.py tries it.
    let clone = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = std::env::var_os("SUMAC_REFEREE_ROOT").map_or(clone.join(".."), PathBuf::from);
    let gf180 = root.join("deps/gf180mcu/fd_pr/models/ngspice/design.spice").exists();
    let ihp = root.join("deps/ihp-sg13g2/ihp-sg13g2/libs.tech/ngspice/models/cornerHBT.lib").exists();
    for (there, kit) in [(gf180, "GF180MCU"), (ihp, "SG13G2")] {
        if !there {
            eprintln!("skipped the_documented_commands_work_in_a_folder_with_a_blank: no {kit} kit below {} for a part of it", root.display());
        }
    }
    let line_of = |heading: &str| text.lines().position(|l| l == heading).expect(heading);
    let section = line_of("## Command line")..line_of("## C interface");
    let runs = |lines: &[&str]| {
        let names = |what| lines.iter().any(|l| l.contains(what));
        !names("SKY130") && !names("first-run") && (gf180 || !names("GF180") && !names("examples/gf180")) && (ihp || !names("IHP"))
    };
    let script: Vec<&str> = blocks
        .iter()
        .filter(|(start, lines)| section.contains(start) && runs(lines))
        .flat_map(|(_, lines)| lines.iter().copied())
        .collect();
    assert!(script.iter().any(|l| l.contains("--bin-width")), "the examples of the options are not where they were");
    let folder = scratch("a folder with a blank");
    std::fs::create_dir_all(&folder).unwrap();
    let done = Command::new("sh")
        .args(["-e", "-c", &script.join("\n")])
        .current_dir(&clone)
        .env("F", env!("CARGO_BIN_EXE_sumac"))
        .env("W", &folder)
        .output()
        .unwrap();
    assert!(done.status.success(), "{}", stderr(&done));
    assert!(folder.join("rc.raw").exists() && folder.join("rc.json").exists());
    assert_eq!(folder.join("gfinv.raw").exists() && folder.join("gf_doubler.raw").exists(), gf180);
    assert_eq!(["ihp_ring.raw", "ihp_amplifier.raw", "ihp_devices.raw"].iter().all(|name| folder.join(name).exists()), ihp);
    if ihp {
        let models = root.join("deps/ihp-sg13g2/ihp-sg13g2/libs.tech/ngspice/models");
        let models = models.to_str().unwrap();
        let mm_deck = folder.join("ihp_mm.cir");
        let mm_raw = folder.join("ihp_mm.raw");
        std::fs::write(
            &mm_deck,
            "sg13g2 mismatch and osdi\n\
             .osdi psp103_nqs.osdi\n\
             .lib cornerCAP.lib cap_typ_mismatch\n\
             va a 0 dc 0 ac 1\n\
             xc1 a 0 cap_cmim w=10u l=10u mm_ok=1\n\
             xc2 a 0 cap_cmim w=10u l=10u mm_ok=1\n\
             xc3 a 0 0 cap_rfcmim w=10u l=10u wfeed=3u mm_ok=1\n\
             .control\n\
             pre_osdi psp103_nqs.osdi\n\
             ac lin 1 1g 1g\n\
             .endc\n\
             .end\n",
        )
        .unwrap();
        let o = sumac(&["run", mm_deck.to_str().unwrap(), "-I", models, "--raw", mm_raw.to_str().unwrap(), "--quiet"]);
        assert!(o.status.success(), "{}", stderr(&o));
        let warn = stderr(&o);
        assert!(warn.contains("'.osdi'") && warn.contains("'osdi'"), "{warn}");

        let mos_ok = folder.join("ihp_mos_ok.cir");
        let mos_raw = folder.join("ihp_mos_ok.raw");
        std::fs::write(
            &mos_ok,
            "mos\n.lib cornerMOSlv.lib mos_tt\nvd d 0 1.2\nxm d d 0 0 sg13_lv_nmos w=1u l=0.13u\n.op\n.end\n",
        )
        .unwrap();
        let o_mos = sumac(&["run", mos_ok.to_str().unwrap(), "-I", models, "--raw", mos_raw.to_str().unwrap(), "--quiet"]);
        assert!(o_mos.status.success(), "{}", stderr(&o_mos));

        for (deck_text, expected) in [
            (
                "mos_nqs\n.lib cornerMOSlv.lib mos_tt\nvd d 0 1.2\nxm d d 0 0 sg13_lv_nmos w=1u l=0.13u rfmode=1\n.op\n.end\n",
                &["'pspnqs103va'", "subcircuit 'sg13_lv_nmos'"][..],
            ),
            (
                "res\n.lib cornerRES.lib res_typ\nva a 0 1\nxr a 0 0 rsil w=1u l=5u b=0\n.op\n.end\n",
                &["warning:", "'b'", "'r3_cmc'", "subcircuit 'rsil'"],
            ),
        ] {
            let bad = folder.join("ihp_bad.cir");
            std::fs::write(&bad, deck_text).unwrap();
            let o = sumac(&["run", bad.to_str().unwrap(), "-I", models, "--quiet"]);
            assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
            let said = stderr(&o);
            for needle in expected {
                assert!(said.contains(needle), "missing {needle} in: {said}");
            }
        }
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn search_folders_for_bare_library_and_include_names() {
    let folder = scratch("search-folders");
    let (work, kit_a, kit_b) = (folder.join("work"), folder.join("kit_a"), folder.join("kit_b"));
    for d in [&work, &kit_a, &kit_b] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(kit_a.join("corner.lib"), ".lib typ\n.include \"mod.inc\"\n.endl\n").unwrap();
    std::fs::write(kit_a.join("mod.inc"), "r1 a 0 1k\n").unwrap();
    std::fs::write(kit_b.join("corner.lib"), ".lib typ\nr1 a 0 4k\n.endl\n").unwrap();
    std::fs::write(kit_b.join("extra.inc"), "r2 a 0 1k\n").unwrap();
    let deck = work.join("deck.cir");
    std::fs::write(&deck, "ihp style\n.lib corner.lib typ\n.include extra.inc\nv1 a 0 2\n.op\n.end\n").unwrap();
    let out = work.join("out.raw");
    fn s(p: &Path) -> &str {
        p.to_str().unwrap()
    }
    let (short_a, long_b) = (format!("-I{}", s(&kit_a)), format!("--include={}", s(&kit_b)));

    for form in [vec!["-I", s(&kit_a), "--include", s(&kit_b)], vec![short_a.as_str(), long_b.as_str()]] {
        let mut args = vec!["run", s(&deck), "--raw", s(&out), "--quiet"];
        args.extend(form);
        let o = sumac(&args);
        assert!(o.status.success(), "{args:?}: {}", stderr(&o));
        let plots = raw::read(&out).unwrap();
        // 2 V across two 1 kOhm resistors in parallel -> -4 mA from v1.
        assert!((plots[0].signal("i(v1)").unwrap()[0] - -4e-3).abs() < 1e-12);
    }

    // Files found through -I remain protected from being overwritten as outputs.
    let corner = kit_a.join("corner.lib");
    let clobber = sumac(&["run", s(&deck), "-I", s(&kit_a), "-I", s(&kit_b), "--raw", s(&corner)]);
    assert_eq!(clobber.status.code(), Some(1));
    assert!(stderr(&clobber).contains("not overwriting"), "{}", stderr(&clobber));

    for bad in [&["run", "a.cir", "-I"][..], &["run", "a.cir", "--include"], &["run", "a.cir", "--include="]] {
        assert_eq!(sumac(bad).status.code(), Some(2), "{bad:?}");
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn numeric_and_preset_flags_follow_precedence_and_defaults() {
    let strip_date = |bytes: &[u8]| -> Vec<u8> {
        let mut res = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i..].starts_with(b"Date:") {
                if let Some(nl) = bytes[i..].iter().position(|&b| b == b'\n') {
                    i += nl + 1;
                    continue;
                }
            }
            res.push(bytes[i]);
            i += 1;
        }
        res
    };

    let help = sumac(&["--help"]);
    assert!(help.status.success());
    let help_txt = String::from_utf8_lossy(&help.stdout).split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(help_txt.contains("today the same as strict") && help_txt.contains("today the same as golden"), "{help_txt}");

    for bad in [
        &["run", "a.cir", "--numeric"][..],
        &["run", "a.cir", "--numeric="],
        &["run", "a.cir", "--numeric", "fuzzy"],
        &["run", "a.cir", "--numeric=fuzzy"],
        &["run", "a.cir", "--preset"],
        &["run", "a.cir", "--preset="],
        &["run", "a.cir", "--preset", "turbo"],
        &["run", "a.cir", "--preset=turbo"],
    ] {
        let o = sumac(bad);
        assert_eq!(o.status.code(), Some(2), "{bad:?}: {}", stderr(&o));
    }

    let (deck, out, stats) = (scratch("modes.cir"), scratch("modes.raw"), scratch("modes.json"));
    let base = "rc_modes\nv1 a 0 pulse(0 1 1u 10n 10n 5u 12u)\nr1 a b 1k\nc1 b 0 1n\nc2 a 0 1p\n.tran 2u 24u\n";
    std::fs::write(&deck, format!("{base}.end\n")).unwrap();
    let path = |p: &PathBuf| p.to_str().unwrap().to_string();
    let run_with = |extra: &[&str]| -> (Vec<u8>, String, String) {
        let mut args = vec![
            "run".to_string(),
            path(&deck),
            "--raw".into(),
            path(&out),
            "--stats".into(),
            path(&stats),
            "--quiet".into(),
        ];
        args.extend(extra.iter().map(|s| s.to_string()));
        let o = sumac(&args.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(o.status.success(), "{extra:?}: {}", stderr(&o));
        (strip_date(&std::fs::read(&out).unwrap()), std::fs::read_to_string(&stats).unwrap(), stderr(&o))
    };

    let (b_def, j_def, err_def) = run_with(&[]);
    assert!(err_def.is_empty(), "default run emitted unexpected stderr: {err_def}");
    assert!(j_def.contains("\"numeric\":\"strict\",\"preset\":\"golden\""), "{j_def}");
    assert!(!j_def.contains("numeric_asked") && !j_def.contains("preset_asked"), "{j_def}");
    assert!(j_def.contains("\"undrawn_sources\":false"), "{j_def}");
    assert!(j_def.contains("\"q_mismatch_c\":null,\"undrawn_bound_c\":null"), "{j_def}");
    let (_, j_pts, _) = run_with(&["--points-only"]);
    assert!(j_pts.contains("\"q_mismatch_c\":null,\"undrawn_bound_c\":null"), "{j_pts}");

    let (b_sg1, _, err_sg1) = run_with(&["--numeric", "STRICT", "--preset", "Golden"]);
    let (b_sg2, _, _) = run_with(&["--numeric=strict", "--preset=golden"]);
    let (b_acc, j_acc, err_acc) = run_with(&["--preset=ACCURATE"]);
    let (b_rep, _, err_rep) = run_with(&["--preset", "FAST", "--preset=golden"]);
    assert!(err_sg1.is_empty() && err_rep.is_empty(), "{err_sg1} / {err_rep}");
    assert!(err_acc.contains("preset=accurate runs the golden path"), "{err_acc}");
    assert_eq!(b_def, b_sg1);
    assert_eq!(b_def, b_sg2);
    assert_eq!(b_def, b_acc);
    assert_eq!(b_def, b_rep);
    assert!(j_acc.contains("\"preset\":\"golden\",\"preset_asked\":\"accurate\""), "{j_acc}");

    // Netlist `.options preset=fast` is respected when CLI omits `--preset`, and overridden when CLI passes `--preset=golden`.
    std::fs::write(&deck, format!("{base}.options numeric=certified preset=fast\n.end\n")).unwrap();
    let (b_card_fast, j_card_fast, err_card_fast) = run_with(&[]);
    assert!(
        j_card_fast.contains("\"numeric\":\"strict\",\"numeric_asked\":\"certified\",\"preset\":\"fast\""),
        "{j_card_fast}"
    );
    assert!(j_card_fast.contains("\"undrawn_sources\":true"), "{j_card_fast}");
    assert!(j_card_fast.contains("\"source_charges\":{\"i(v1)\":"), "{j_card_fast}");
    assert!(err_card_fast.contains("numeric=certified runs the strict path"), "{err_card_fast}");
    assert!(err_card_fast.contains("preset=fast uses plain second-order"), "{err_card_fast}");
    assert!(b_card_fast.len() < b_def.len(), "fast raw should omit WITHIN rows");
    let (b_override, j_override, err_override) = run_with(&["--numeric=strict", "--preset=golden"]);
    assert_eq!(b_override, b_def);
    assert!(err_override.is_empty(), "{err_override}");
    assert!(j_override.contains("\"numeric\":\"strict\",\"preset\":\"golden\""), "{j_override}");
}
