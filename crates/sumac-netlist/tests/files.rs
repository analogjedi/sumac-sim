/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Netlists in several files: `.include`, `.lib` and their sections, and errors
//! that name the right one.

mod common;

use common::{param, solve};
use sumac_circuit::{Circuit, Wave};
use sumac_netlist::{Deck, Dialect, Error, Variant};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A directory of its own for each test, removed at the end.
struct Files(PathBuf);

impl Files {
    fn new(name: &str, files: &[(&str, &str)]) -> Files {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-{count}-{name}", std::process::id()));
        for (file, text) in files {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        Files(dir)
    }
    fn load_as(&self, dialect: &Dialect) -> Result<Circuit, Error> {
        Deck::load(&self.0.join("top.cir"), dialect)?.elaborate(&Variant::default())
    }
    fn load(&self) -> Circuit {
        self.load_as(&Dialect::default()).unwrap_or_else(|e| panic!("{e}"))
    }
    /// The message without the directory.
    fn error(&self) -> String {
        let text = self.load_as(&Dialect::default()).unwrap_err().to_string();
        text.replace(&format!("{}/", self.0.display()), "").replace(&self.0.display().to_string(), ".")
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn includes_are_relative_to_the_file_that_has_them() {
    let files = Files::new(
        "include",
        &[
            ("top.cir", "title\n.include \"Lib/First.spice\"\nr1 a 0 r={k}\n.INC lib2/plain.spice\n.include 'lib2/quoted.spice'\n"),
            ("Lib/First.spice", ".param k=5\n.include ../Lib/deep/second.spice\n"),
            ("Lib/deep/second.spice", "* a file without a title\nr2 a 0 6\n"),
            ("lib2/plain.spice", "r3 a 0 7\n"),
            ("lib2/quoted.spice", "r4 a 0 8"),
        ],
    );
    let c = files.load();
    assert_eq!(["r1", "r2", "r3", "r4"].map(|r| param(&c, r, "r")), [5.0, 6.0, 7.0, 8.0]);
}

const LIBRARY: &str = "* corners
.lib tt
.param k=1
.lib common.lib shared
.endl tt
.lib ff
.param k=2
.lib 'common.lib' shared
.endl
.LIB Slow
.param k=3
.include body.spice
.ENDL Slow
";

#[test]
fn sections_of_libraries() {
    for (section, k) in [("tt", 1.0), ("ff", 2.0), ("slow", 3.0), ("SLOW", 3.0)] {
        let top = format!("title\n.lib \"corners.lib\" {section}\nr1 a 0 r={{k}}\n");
        let files = Files::new(
            &format!("sections-{section}"),
            &[
                ("top.cir", &top),
                ("corners.lib", LIBRARY),
                ("common.lib", ".lib other\n.param nonsense\n.endl\n.lib shared\n.include body.spice\n.endl\n"),
                ("body.spice", "r2 a 0 r={10*k}\n"),
            ],
        );
        let c = files.load();
        assert_eq!((param(&c, "r1", "r"), param(&c, "r2", "r")), (k, 10.0 * k));
        assert_eq!(c.devices.len(), 2);
    }
}

#[test]
fn the_first_of_two_equal_sections_counts() {
    let twice = ".lib a\n.param k=1\n.endl\n.lib A\n.param k=2\n.endl a\n";
    let files = Files::new("twice", &[("top.cir", "title\n.lib other.lib a\nr1 a 0 r={k}\n"), ("other.lib", twice)]);
    let c = files.load();
    assert_eq!(param(&c, "r1", "r"), 1.0);
    let end = "other.lib:4: library section 'a' is defined more than once: the first one is used";
    assert!(c.warnings.len() == 1 && c.warnings[0].ends_with(end), "{:?}", c.warnings);
}

#[test]
fn a_deck_can_hold_its_own_library() {
    let files = Files::new("own", &[("top.cir", "title\n.lib top.cir fast\nr1 a 0 r={k}\n.lib slow\n.param k=1\n.endl\n.lib fast\n.param k=2\n.endl\n")]);
    let c = files.load();
    assert_eq!(param(&c, "r1", "r"), 2.0);
    assert_eq!(c.warnings.len(), 1);
    assert!(c.warnings[0].ends_with("top.cir:4: library section 'slow' was not read: select it with .lib 'file' slow"), "{:?}", c.warnings);
}

#[test]
fn a_file_may_be_used_more_than_once() {
    let files = Files::new(
        "twice",
        &[
            ("top.cir", "title\nv1 a 0 1\nx1 a one\nx2 a two\n.subckt one p\n.include body.spice\n.ends\n.subckt two p\n.include body.spice\nr2 p 0 1\n.ends\n"),
            ("body.spice", "r1 p 0 1\n"),
        ],
    );
    let c = files.load();
    assert_eq!(solve(&c).i("v1"), -3.0);
}

#[test]
fn directories_to_search() {
    let files = Files::new("dirs", &[("top.cir", "title\n.include models.spice\n"), ("elsewhere/models.spice", "r1 a 0 1\n")]);
    assert_eq!(files.error(), "top.cir:2: cannot find 'models.spice' (looked in '.')");
    let dialect = Dialect { include_dirs: vec![files.0.join("elsewhere")], ..Dialect::default() };
    assert_eq!(files.load_as(&dialect).unwrap().devices.len(), 1);
}

#[test]
fn errors_name_the_file_and_the_line() {
    let error = |name: &str, top: &str, other: &str| Files::new(name, &[("top.cir", top), ("other.spice", other)]).error();
    assert_eq!(error("e1", "t\n.include other.spice", "\n* hello\nr1 a 0\n+ 'x*2'\n"), "other.spice:4: unknown parameter 'x'");
    assert_eq!(error("e2", "t\n.include other.spice\n.include missing.spice", ""), "top.cir:3: cannot find 'missing.spice' (looked in '.')");
    assert_eq!(error("e3", "t\n.lib other.spice ss", ".lib tt\n.endl\n.lib sf\n.endl"), "top.cir:2: 'other.spice' has no section 'ss' (did you mean 'sf'?)");
    assert_eq!(error("e4", "t\n.lib other.spice tt", ".lib tt\nr1 a 0 1"), "other.spice:1: '.lib' section without '.endl'; to read a library, name the file and a section of it");
    assert_eq!(error("e5", "t\n.include other.spice", "\n.include top.cir"), "other.spice:2: this file includes itself: top.cir > other.spice > top.cir");
    assert_eq!(error("e6", "t\n.include other.spice", ".include other.spice"), "other.spice:1: this file includes itself: other.spice > other.spice");
    assert_eq!(error("e7", "t\n.include other.spice", ".subckt s a\nr1 a 0 1"), "other.spice:1: this subcircuit is never closed: '.ends' is missing");
    assert_eq!(error("e8", "t\n.subckt s a\n.include other.spice", "r1 a 0 1\n.ends"), "other.spice:2: this ends something that was begun in another file");
    assert_eq!(error("e9", "t\n.if (1)\n.include other.spice", ".else\n"), "other.spice:1: this ends something that was begun in another file");
    assert_eq!(error("e10", "t\n.include $NOT_SET_ANYWHERE/x.lib", ""), "top.cir:2: environment variable 'NOT_SET_ANYWHERE' in '$NOT_SET_ANYWHERE/x.lib' is not set");
    assert_eq!(error("e11", "t\n.include $ to do", ""), "top.cir:2: '.include' needs a file name");
    assert_eq!(error("e12", "t\n.include \"other.spice", ""), "top.cir:2: the quote is never closed");
    assert_eq!(error("e13", "t\n.lib tt\nr1 a 0 1", ""), "top.cir:2: '.lib' section without '.endl'; to read a library, name the file and a section of it");
    assert_eq!(error("e14", "t\n.endl tt", ""), "top.cir:2: '.endl' without a '.lib' section");
}

#[test]
fn file_names_with_variables() {
    // The only variable that is certain to exist.
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    let files = Files::new("variables", &[("top.cir", "")]);
    let missing = "sumac-netlist-not-there.lib";
    for name in ["$HOME", "${HOME}", "~", "\"$HOME\"", "'${HOME}'"] {
        let quoted = name.ends_with(['"', '\'']).then(|| &name[..name.len() - 1]);
        let line = quoted.map_or(format!("{name}/{missing}"), |n| format!("{n}/{missing}{}", &name[name.len() - 1..]));
        std::fs::write(files.0.join("top.cir"), format!("t\n.include {line} $ comment\n")).unwrap();
        assert_eq!(files.error(), format!("top.cir:2: cannot find '{}'", home.join(missing).display()));
    }
}

#[test]
fn a_file_may_hold_a_part_of_a_subcircuit() {
    let files = Files::new("part", &[("top.cir", "t\n.include begin.spice\nr2 a 0 2\n.ends\nx1 a s\n"), ("begin.spice", ".subckt s a\nr1 a 0 1\n")]);
    assert_eq!(files.load().devices.len(), 2);
}

#[test]
fn a_deck_that_cannot_be_read() {
    let e = Deck::load(&std::env::temp_dir().join("sumac-netlist-not-there.cir"), &Dialect::default()).unwrap_err();
    assert!(e.message.starts_with("cannot read the file: "), "{e}");
    let files = Files::new("binary", &[("top.cir", "title\nr1 a 0 1\n")]);
    std::fs::write(files.0.join("top.cir"), b"title\nr1 a 0 \xff\xfe\x00\n").unwrap();
    assert_eq!(files.error(), "top.cir:0: this is not a text file");
    // Old encodings are fine, at least in comments.
    std::fs::write(files.0.join("top.cir"), b"title\nr1 a 0 1 $ 1 \xb5m at 27 \xb0C\n").unwrap();
    assert_eq!(param(&files.load(), "r1", "r"), 1.0);
}

#[test]
fn line_ends_of_other_systems() {
    let files = Files::new("crlf", &[("top.cir", "title\r\nr1 a 0\r\n+ 5\r\n* note\r\n.param x=1\r\nr2 a 0 r={x}\r\n.end\r\n")]);
    let c = files.load();
    assert_eq!((param(&c, "r1", "r"), param(&c, "r2", "r")), (5.0, 1.0));
}

#[test]
fn mistakes_that_show_in_a_kit_name_the_line_that_calls_it() {
    let kit = ".subckt nfet d g s b w=1 l=1\nm0 d g s b n w=w l=l\n.model n.0 nmos lmin=0.1u lmax=1u wmin=1u wmax=9u\n.ends\n";
    let cell = ".subckt cell a w=1\nxn a a 0 0 nfet w=w l=2\n.ends\n";
    let top = |calls: &str| format!("t\n.option scale=1u\n.include kit.spice\n.include cell.spice\n{calls}\n");
    let error = |calls: &str| Files::new("kit", &[("top.cir", &top(calls)), ("kit.spice", kit), ("cell.spice", cell)]).error();
    let size = |l: f64, w: f64| format!("kit.spice:2: model 'n' has no card for l = {l} um, w = {w} um");
    let hint = |what: &str| format!("at this {what}");
    assert_eq!(
        error("x1 a a 0 0 nfet w=20 l=0.5"),
        format!("{}: {} w can be 1 to 9 um (in x1, called at top.cir:5)", size(0.5, 20.0), hint("length"))
    );
    assert_eq!(
        error("x1 a cell"),
        format!("{}: {} l can be 0.1 to 1 um (in x1.xn, called at cell.spice:2, from top.cir:5)", size(2.0, 1.0), hint("width"))
    );
    // Without a change of file the instance says enough.
    assert_eq!(error("x1 a b nfett"), "top.cir:5: unknown subcircuit 'nfett' (did you mean 'nfet'?)");
}

/// The points, delay and repeat time of a piecewise linear source.
fn pwl(c: &Circuit, name: &str) -> (Vec<(f64, f64)>, f64, Option<f64>) {
    match common::device(c, name).source.as_ref().unwrap().wave.clone() {
        Some(Wave::Pwl { points, delay, repeat_from }) => (points, delay, repeat_from),
        other => panic!("{name}: {other:?}"),
    }
}

#[test]
fn a_waveform_may_come_from_a_file() {
    let top = "title
v1 a 0 pwl file=Table.pwl
v2 a 0 pwl(file='Table.pwl')
V3 A 0 PWL FILE \"Table.pwl\"
v4 a 0 dc 1 pwl (file Table.pwl)
v5 a 0 pwl(
+ file = Table.pwl )
v6 a 0 pwl file Table.pwl td=1n r=2n
v7 a 0 pwl(file=\"Table.pwl\" r=2n) td=1n
i1 a 0 pwl(1n 5 2n -2.5e-3 3n 7e6)
.include sub/more.inc
.end
";
    let table = "* a comment\n1n 5\n\n# another\n 2n, -2.5m ;\n3e-9\t7MEG\n";
    let files = Files::new(
        "table",
        &[("top.cir", top), ("Table.pwl", table), ("sub/more.inc", "v8 a 0 pwl file=\"My Table.csv\"\n"), ("sub/My Table.csv", "\u{feff}0,1\r\n1;2\r\n")],
    );
    let c = files.load();
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    let points = vec![(1e-9, 5.0), (2e-9, -2.5e-3), (3e-9, 7e6)];
    for name in ["v1", "v2", "v3", "v4", "v5", "i1"] {
        assert_eq!(pwl(&c, name), (points.clone(), 0.0, None), "{name}");
    }
    for name in ["v6", "v7"] {
        assert_eq!(pwl(&c, name), (points.clone(), 1e-9, Some(2e-9)), "{name}");
    }
    // Looked for beside the file that names it.
    assert_eq!(pwl(&c, "v8").0, [(0.0, 1.0), (1.0, 2.0)]);
    // Every file counts as one that was read, once.
    let deck = Deck::load(&files.0.join("top.cir"), &Dialect::default()).unwrap();
    let names: Vec<_> = deck.files().map(|f| f.file_name().unwrap().to_str().unwrap()).collect();
    assert_eq!(names, ["top.cir", "Table.pwl", "more.inc", "My Table.csv"]);
}

/// A jump is what it is in the netlist, and so is a time that runs backwards.
#[test]
fn the_points_of_a_file_follow_the_rules_of_the_netlist() {
    let written = "title\nv1 a 0 pwl(0 0 1u 1 1u 5 3u 0)\n";
    let load = |top: &str, table: &str| Files::new("rules", &[("top.cir", top), ("t.pwl", table)]).load_as(&Dialect::default());
    let from_file = "title\nv1 a 0 pwl(file=t.pwl)\n";
    let (a, b) = (load(written, "").unwrap(), load(from_file, "0 0\n1u 1\n1u 5\n3u 0\n").unwrap());
    assert_eq!(pwl(&a, "v1"), pwl(&b, "v1"));
    assert_eq!((a.warnings.len(), &a.warnings), (1, &b.warnings.iter().map(|w| w.replace(b.warnings[0].split("top.cir").next().unwrap(), a.warnings[0].split("top.cir").next().unwrap())).collect()));
    let message = load(from_file, "1 0\n0 0\n").unwrap_err().message;
    assert_eq!(message, "'v1': the time 0 stands after 1, but the times of 'pwl' must not go back");
}

/// Whoever has other columns, or a comma for the point, has to be told.
#[test]
fn a_file_with_other_columns_is_noticed() {
    let load = |table: &str| Files::new("columns", &[("top.cir", "title\nv1 a 0 pwl(file=t.pwl)\n"), ("t.pwl", table)]);
    let odd = "'v1': 3 numbers in one line; 'pwl' needs a time and a value in each, with a point in 1.5, not a comma";
    assert_eq!(load("0 0\n* time, volts\n1u 1,5\n").error(), format!("t.pwl:3: {odd}"));
    assert_eq!(load("0 1 2\n3 4 5\n").error(), format!("t.pwl:1: {odd}"));
    assert_eq!(load("0 0\n2u 1\n\n1u 2\n").error(), "t.pwl:4: 'v1': the time 1u stands after 2u, but the times of 'pwl' must not go back");
    let c = load("0,0;1,5\n2,5;3,5\n").load();
    assert!(c.warnings.len() == 1 && c.warnings[0].contains("t.pwl has 4 numbers in every line: they are read as 2 points"), "{:?}", c.warnings);
    // All in one line, some in one line, and each in its own.
    for table in ["0 0 1 1 2 0", "0 0\n1 1 2 0\n", "0\n0\n1\n1\n2\n0\n"] {
        let c = load(table).load();
        assert!(c.warnings.is_empty() && pwl(&c, "v1").0 == [(0.0, 0.0), (1.0, 1.0), (2.0, 0.0)], "{table}: {:?}", c.warnings);
    }
}

#[test]
fn files_that_hold_no_waveform_are_refused() {
    let error = |table: Option<&[u8]>, line: &str| {
        let files = Files::new("bad", &[("top.cir", &format!("title\n{line}\n")), ("folder/x", "")]);
        if let Some(bytes) = table {
            std::fs::write(files.0.join("table.pwl"), bytes).unwrap();
        }
        files.error()
    };
    let line = "v1 a 0 pwl file=table.pwl";
    assert_eq!(error(None, line), "top.cir:2: 'v1': cannot find 'table.pwl' (looked in '.')");
    assert_eq!(error(None, "v1 a 0 pwl file=folder"), "top.cir:2: 'v1': 'folder' is a folder");
    assert_eq!(error(Some(b"0 1\0"), line), "top.cir:2: 'v1': table.pwl is not a text file");
    assert_eq!(error(Some(b"0 1\xff"), line), "top.cir:2: 'v1': table.pwl is not a text file");
    assert_eq!(error(Some(b""), line), "top.cir:2: 'v1': table.pwl holds no points");
    assert_eq!(error(Some(b"* 0 1\n\n"), line), "top.cir:2: 'v1': table.pwl holds no points");
    let odd = error(Some(b"0 1 2 3 4 5\n6"), line);
    assert_eq!(odd, "top.cir:2: 'v1': table.pwl holds 7 numbers; 'pwl' needs pairs of a time and a value");
    assert_eq!(error(Some(b"0 1\r\n* no\r\nAbc 2\r\n"), line), "table.pwl:3: 'Abc' is not a number");
    // LTspice's times after the last one, and an expression.
    assert_eq!(error(Some(b"0 1\n1n+1n 2\n"), line), "table.pwl:2: '1n+1n' is not a number");
    let relative = error(Some(b"0 +1\n+1n 2\n"), line);
    assert_eq!(relative, "table.pwl:2: '+1n': a time with a plus sign counts from the one before in LTspice and from 0 elsewhere: leave the sign out");
    assert_eq!(error(Some(b"0 1"), "v1 a 0 pwl(file=table.pwl 1 2)"), "top.cir:2: unexpected '1' in the description of 'v1'");
    assert_eq!(error(Some(b"0 1"), "v1 a 0 pwl file=table.pwl time_scale_factor=2"), "top.cir:2: a source has no parameter 'time_scale_factor'");
}

/// Like a mistake in a subcircuit that nobody calls.
#[test]
fn a_waveform_of_nobody_is_not_missed() {
    let top = "title\n.subckt s a\nv1 a 0 pwl file=none\n.ends\nr1 a 0 1\n";
    Files::new("unused", &[("top.cir", top)]).load();
}
