/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Netlists in several files: `.include`, `.lib` and their sections, and errors
//! that name the right one.

mod common;

use common::{param, solve};
use sumac_circuit::Circuit;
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
