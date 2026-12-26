/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Where the files of a `.control` block may go. One test, because it needs a working folder of
//! its own, and that belongs to the whole process.

use sumac::raw::read;
use sumac::{Control, Design, LoadOptions, Rules, Step};
use std::path::{Path, PathBuf};

/// 2 V over two equal resistors, so that `b` is at 1 V.
const CIRCUIT: &str = "files\nv1 a 0 2\nr1 a b 1k\nr2 b 0 1k\n.include part.inc\n";

fn run(rules: &Rules, block: &str) -> Step {
    std::fs::write("deck.cir", format!("{CIRCUIT}.control\n{block}\n.endc\n")).unwrap();
    let design = Design::load(Path::new("deck.cir"), &LoadOptions::default()).unwrap();
    design.simulate(rules, &mut Control::default()).unwrap().steps.remove(0)
}

fn errors(step: &Step) -> Vec<&str> {
    // Without the place, `deck.cir:7: `.
    step.output.iter().filter(|l| l.error).map(|l| l.text.split_once(": ").unwrap().1).collect()
}

/// Everything below a folder, with its contents.
fn all_files(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() && !path.is_symlink() {
            found.extend(all_files(&path));
        } else if path.is_file() {
            found.push((path.clone(), std::fs::read(&path).unwrap()));
        }
    }
    found.sort();
    found
}

#[test]
fn files_stay_in_the_working_folder() {
    let top = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("block-files-{}", std::process::id()));
    let (inside, outside) = (top.join("in"), top.join("out"));
    std::fs::create_dir_all(inside.join("sub")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("there.txt"), "kept").unwrap();
    std::env::set_current_dir(&inside).unwrap();
    std::fs::write("part.inc", "r3 b 0 1g\n").unwrap();
    let rules = Rules { outputs: vec!["all.raw".into()], ..Rules::default() };

    // What is allowed, and what comes of it.
    let step = run(&rules, "op\nwrite one.raw a b\nset filetype=ascii\nwrite Two.RAW\nset appendwrite\nwrite one.raw b\nwrdata sub/table.txt b\necho first > note\necho second >> ./note\necho again > note");
    assert_eq!((errors(&step), &step.error), (vec![], &None));
    let names = |path: &str| read(Path::new(path)).unwrap().iter().map(|p| p.info.signals.iter().map(|s| s.name.clone()).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>();
    assert_eq!(names("one.raw"), ["v(a) v(b)", "v(b)"]);
    assert_eq!(names("Two.RAW"), ["v(a) v(b) i(v1)"]);
    assert!((read(Path::new("one.raw")).unwrap()[1].signal("b").unwrap()[0] - 1.0).abs() < 1e-5);
    assert_eq!(std::fs::read_to_string("note").unwrap(), "again\n");
    assert!(std::fs::read_to_string("sub/table.txt").unwrap().starts_with(" 2.00000000e+00  9.99999"));

    // What is not.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, "leads_out").unwrap();
        std::os::unix::fs::symlink(outside.join("there.txt"), "file_out").unwrap();
        std::os::unix::fs::symlink(outside.join("new.txt"), "nowhere_yet").unwrap();
        std::os::unix::fs::symlink("part.inc", "alias").unwrap();
        std::fs::hard_link("part.inc", "twin").unwrap();
        std::fs::hard_link(outside.join("there.txt"), "second_name").unwrap();
        // The name under which that which is added to a raw file is made.
        std::os::unix::fs::symlink(outside.join("there.txt"), format!("one.raw.{}.part", std::process::id())).unwrap();
    }
    let absolute = outside.join("a.txt");
    let absolute = absolute.to_str().unwrap();
    let block = format!(
        "op\nwrite {absolute}\nwrdata ../out/b b\necho x > sub/../../out/c\necho x > ~/d\nprint b > leads_out/e\necho x > file_out\necho x >> nowhere_yet\n\
         echo x > .profile\necho x > sub/.hidden/f\necho x > deck.cir\nwrite part.inc\necho x >> alias\nwrdata twin b\nwrite all.raw\necho x > nofolder/g\necho x > sub\nset f = ../out/h\necho x > $f\n\
         echo x > second_name\nset appendwrite\nwrite one.raw b"
    );
    std::fs::write("deck.cir", format!("{CIRCUIT}.control\n{block}\n.endc\n")).unwrap();
    let before = all_files(&top);
    let step = run(&rules, &block);
    let out = |path: &str| format!("'{path}' lies outside the working folder: --write-outside allows it");
    let input = |path: &str, real: &str| format!("{path}: not overwriting this file, it is the netlist or a file the netlist includes ({})", inside.canonicalize().unwrap().join(real).display());
    let whole = format!("'{absolute}' is a whole path, and a block writes below the working folder: --write-outside allows it");
    let mut expected = vec![whole, out("../out/b"), out("sub/../../out/c"), out("~/d")];
    if cfg!(unix) {
        expected.extend([out("leads_out/e"), out("file_out"), out("nowhere_yet")]);
    }
    expected.extend([
        "'.profile' is a hidden file: --write-outside allows it".into(),
        "'sub/.hidden/f' is a hidden file: --write-outside allows it".into(),
        input("deck.cir", "deck.cir"),
        input("part.inc", "part.inc"),
        input("alias", "part.inc"),
        input("twin", "part.inc"),
        "'all.raw' is a file that this run writes itself at the end, as with --raw".into(),
        "cannot write 'nofolder/g': No such file or directory (os error 2)".into(),
        "'sub' is there and is no file".into(),
        out("../out/h"),
    ]);
    if cfg!(unix) {
        expected.extend([
            "'second_name' is there under a second name as well, which may lie outside the working folder: --write-outside allows it".into(),
            format!("cannot add to 'one.raw': 'one.raw.{}.part' is in the way", std::process::id()),
        ]);
    }
    assert_eq!(errors(&step), expected);
    assert_eq!(step.error.unwrap().to_string(), format!("{} commands of the block failed (the first: deck.cir:8)", expected.len()));
    assert!(before == all_files(&top), "something was written");
    // Where the file system ignores case this is the netlist too.
    if Path::new("DECK.CIR").exists() {
        assert_eq!(errors(&run(&rules, "echo x > DECK.CIR")), [input("DECK.CIR", "deck.cir")]);
    }

    // A deck that is named by its whole path can still write beside itself.
    let beside = |path: &str, block: &str| {
        let text = format!("beside\nr1 a 0 1\n.control\n{block}\n.endc\n");
        let design = Design::parse(&text, &inside.join(path), &LoadOptions::default()).unwrap();
        design.simulate(&rules, &mut Control::default()).unwrap().steps.remove(0)
    };
    let step = beside("sub/deck.cir", "echo $inputdir > {$inputdir}/Beside.txt\nset f = \"$inputdir/Beside.txt\"\necho $f >> $inputdir/Beside.txt");
    assert_eq!((errors(&step), std::fs::read_to_string("sub/Beside.txt").unwrap()), (vec![], "sub\nsub/beside.txt\n".into()));
    assert_eq!(beside("deck.cir", "echo $inputdir").output[0].text, ".");
    assert_eq!(beside("../out/deck.cir", "echo $inputdir").output[0].text, inside.join("../out").display().to_string());
    std::fs::remove_file("sub/Beside.txt").unwrap();

    // The user may allow it. The files that the run reads stay refused.
    let step = run(&Rules { write_outside: true, ..Rules::default() }, &format!("op\necho x > {absolute}\necho y > ../out/b\necho z > file_out\necho x > {}", inside.join("part.inc").display()));
    assert_eq!(errors(&step).len(), 1);
    let text = |name: &str| std::fs::read_to_string(outside.join(name)).unwrap();
    assert_eq!((text("a.txt"), text("b"), text("there.txt")), ("x\n".into(), "y\n".into(), "z\n".into()));

    // No program is started, whatever the way to ask for it.
    let before = all_files(&top);
    let step = run(&Rules::default(), "shell touch made\nsystem touch made\n!touch made\necho `touch made`\ncd ..");
    assert_eq!((errors(&step).len(), step.output.iter().filter(|l| !l.error).map(|l| l.text.as_str()).collect::<Vec<_>>()), (5, vec!["`touch made`"]));
    let now: Vec<_> = all_files(&top).into_iter().map(|f| f.0).collect();
    assert_eq!(now, before.into_iter().map(|f| f.0).collect::<Vec<_>>());
    std::env::set_current_dir(env!("CARGO_MANIFEST_DIR")).unwrap();
    std::fs::remove_dir_all(&top).unwrap();
}
