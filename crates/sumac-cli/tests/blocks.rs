/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A netlist with a `.control` block, through the command.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A folder of its own for one test, with a netlist in it.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str, deck: &str) -> Folder {
        let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("block-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("rc.cir"), deck).unwrap();
        Folder(folder)
    }
    fn run(&self, options: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_sumac")).args(["run", "rc.cir"]).args(options).current_dir(&self.0).output().unwrap()
    }
    fn read(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.0.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}
fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// 1 V charges 1 uF through `rx`: half of it is reached after `rx * 1 uF * ln 2`.
const RC: &str = "rc with a block\n.param rx=1k\n.csparam rx={rx}\nv1 in 0 pulse(0 1 0 1n 1n 1 2)\nr1 in out {rx}\nc1 out 0 1u\n.op\n";

#[test]
fn a_block_is_carried_out_and_its_lines_are_the_output() {
    let block = ".control\necho resistance is $&rx ohm\nop\nprint v(in)\nplot v(in)\nset filetype=ascii\nwrite op.raw v(in)\n.endc\n";
    let folder = Folder::new("lines", &format!("{RC}{block}"));
    let o = folder.run(&[]);
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    // The analysis of the card comes after the block; a block shows what it wants to have seen.
    assert_eq!(out(&o), "rc with a block\nresistance is 1000 ohm\nv(in) = 0.000000e+00\nASCII raw file \"op.raw\"\n");
    assert!(err(&o).contains("this program draws nothing") && err(&o).lines().count() == 1, "{}", err(&o));
    assert!(folder.read("op.raw").starts_with(b"Title: rc with a block"));

    let o = folder.run(&["--quiet"]);
    assert_eq!((o.status.code(), &out(&o)[..]), (Some(0), ""));
    // One object, and nothing else on standard output.
    let o = folder.run(&["--json"]);
    assert!(out(&o).starts_with("{\"format\"") && out(&o).contains("{\"error\": false, \"text\": \"resistance is 1000 ohm\"}"), "{}", out(&o));
}

#[test]
fn what_a_block_could_not_do_is_said_once_and_ends_in_status_1() {
    let both = "v2 in 0 2\n.tran 1u 1m\n";
    for (deck, block, said) in [
        ("", "print nosuch\nop", &["error: rc.cir:9: there is no signal, parameter or constant 'nosuch'", "error: 1 command of the block failed"][..]),
        ("", "quit 3", &["error: the netlist ended with 'quit 3'"]),
        // The analyses that stand as cards fail after the block, each for itself.
        (both, "echo hello", &["error: op: no unique solution", "error: tran: no unique solution"]),
    ] {
        let folder = Folder::new("fails", &format!("{RC}{deck}.control\n{block}\n.endc\n"));
        let o = folder.run(&["--quiet"]);
        assert_eq!((o.status.code(), &out(&o)[..]), (Some(1), ""), "{block}");
        let lines = err(&o);
        let lines: Vec<&str> = lines.lines().collect();
        assert!(lines.len() == said.len() && lines.iter().zip(said).all(|(l, s)| l.starts_with(s)), "{block}: {lines:?}");
    }
    let folder = Folder::new("fine", &format!("{RC}.control\nquit\n.endc\n"));
    assert_eq!(folder.run(&[]).status.code(), Some(0));
}

/// The block runs once for each step, one after another, and a step is the run in which its
/// value is given on the command line.
#[test]
fn a_swept_netlist_runs_its_block_once_for_each_step() {
    let block = ".control\ntran 10u 5m\nmeas tran half when v(out)=0.5\nwrite at_{$&rx}.raw\necho $&rx >> all.txt\necho $&rx > last.txt\n.endc\n";
    let folder = Folder::new("steps", &format!("{RC}.step param rx list 1k 2k 3k\n{block}"));
    let o = folder.run(&["--threads", "3", "--raw", "all.raw"]);
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    let text = out(&o);
    let places: Vec<usize> = ["step 1 of 3: rx=1000", "at_1000.raw", "step 2 of 3: rx=2000", "at_2000.raw", "step 3 of 3: rx=3000", "at_3000.raw", "measurements of all steps"]
        .iter()
        .map(|t| text.find(t).unwrap_or_else(|| panic!("{t}: {text}")))
        .collect();
    assert!(places.is_sorted(), "{text}");
    for (rx, half) in [(1e3, "6.93"), (2e3, "1.386"), (3e3, "2.079")] {
        assert!(text.contains(&format!("half = {half}")), "{rx}: {text}");
    }
    assert_eq!((folder.read("all.txt"), folder.read("last.txt")), (b"1000\n2000\n3000\n".to_vec(), b"3000\n".to_vec()));
    assert_eq!(err(&o), "warning: 'last.txt' is written in each step: it holds what the last step wrote\n");

    // The second in which a file is written may be another one.
    let undated = |folder: &Folder, name: &str| -> Vec<Vec<u8>> {
        let data = folder.read(name);
        assert!(data.split(|b| *b == b'\n').any(|l| l.starts_with(b"Date:")), "{name}");
        data.split(|b| *b == b'\n').filter(|l| !l.starts_with(b"Date:")).map(<[u8]>::to_vec).collect()
    };
    let alone = Folder::new("alone", &format!("{RC}{block}"));
    for rx in ["1000", "2000", "3000"] {
        assert_eq!(alone.run(&["--param", &format!("rx={rx}")]).status.code(), Some(0));
        let name = format!("at_{rx}.raw");
        assert!(undated(&alone, &name) == undated(&folder, &name), "{name}");
    }
}

#[test]
fn a_block_writes_no_file_of_the_run() {
    let folder = Folder::new("own", &format!("{RC}.control\nop\nwrite r.raw\necho x > s.json\necho x > rc.cir\necho x > ../x\n.endc\n"));
    let o = folder.run(&["--raw", "r.raw", "--stats", "s.json"]);
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(err(&o).matches("writes itself at the end").count(), 2, "{}", err(&o));
    assert_eq!(err(&o).matches("--write-outside allows it").count(), 1, "{}", err(&o));
    assert!(folder.read("rc.cir").starts_with(RC.as_bytes()) && folder.read("r.raw").starts_with(b"Title:") && folder.read("s.json").starts_with(b"{"));
    let o = Folder::new("out", &format!("{RC}.control\necho x > {}\n.endc\n", folder.0.join("allowed.txt").display())).run(&["--write-outside"]);
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    assert_eq!(folder.read("allowed.txt"), b"x\n");
}

/// A loop without end stops with a message.
#[test]
fn an_endless_loop_is_stopped() {
    let folder = Folder::new("loop", &format!("{RC}.control\nset looplimit = 1000\nwhile 1\nlet x = 1\nend\necho never\n.endc\n"));
    let o = folder.run(&[]);
    assert_eq!(o.status.code(), Some(1));
    assert!(err(&o).contains("1000") && err(&o).contains("looplimit") && !out(&o).contains("never"), "{}", err(&o));
    assert!(Path::new(&folder.0).exists());
}

/// The examples of docs/control.md and docs/manual.md, and what the pages say of them.
#[cfg(unix)]
#[test]
fn the_page_on_blocks_shows_what_comes_out() {
    let read = |name: &str| std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs").join(name)).unwrap();
    let (page, manual) = (read("control.md"), read("manual.md"));
    let section = manual.split("\n## Commands in the netlist\n").nth(1).unwrap().split("\n## ").next().unwrap();
    let cut = |text: &str, mark: &str| text.split(mark).skip(1).map(|b| b.split("\n```").next().unwrap().to_string()).collect::<Vec<_>>();
    let blocks = |mark: &str| [cut(&page, mark), cut(section, mark)].concat();
    let written = blocks("\n```text\n");
    let shown = |begin: &str| written.iter().find(|b| b.starts_with(begin)).unwrap_or_else(|| panic!("no block begins with '{begin}'"));

    let folder = Folder::new("page", &format!("a load\nv1 in 0 2\nr1 in out 5k\nr2 out 0 1k\n.control\n{}\nprint @r1[resistance]\n.endc\n", shown("let tries")));
    let o = folder.run(&[]);
    // Each round comes nearer to 1 kOhm, which gives 1 V.
    let found: f64 = out(&o).lines().last().unwrap().rsplit(' ').next().unwrap().parse().unwrap();
    assert!((found - 1e3).abs() < 2.0 && o.status.success(), "{}{}", out(&o), err(&o));

    let mut shell = Command::new("sh");
    shell.args(["-e", "-c", &blocks("\n```sh\n").join("\n")]).env("F", env!("CARGO_BIN_EXE_sumac")).env("W", &folder.0);
    let o = shell.output().unwrap();
    assert!(o.status.success(), "{}", err(&o));
    for part in [shown("R/Ohm"), shown("tries = ")] {
        assert!(out(&o).contains(&format!("{part}\n")), "the page shows\n{part}\nand what comes out is\n{}", out(&o));
    }

    std::fs::write(folder.0.join("rc.cir"), format!("a load\n.param rl=1\nv1 in 0 pulse(0 1)\nr1 in out 1k\nr2 out 0 {{rl}}\n{}\n.end\n", shown(".csparam"))).unwrap();
    let o = folder.run(&[]);
    assert_eq!((o.status.code(), &err(&o)[..]), (Some(0), ""));
    assert!(folder.read("out_1000.raw") != folder.read("out_2000.raw"));
}
