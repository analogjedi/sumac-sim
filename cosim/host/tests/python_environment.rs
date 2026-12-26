/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Which Python a model gets. The one test here has a program of its own, because the
//! interpreter starts only once in a process, and because it changes the environment.

use sumac_cosim::{Library, LibraryOptions};
use sumac_cosim_adapters::{build, lacks, python, root};
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;
use std::process::Command;

/// What a program prints.
fn said(program: &str, arguments: &[&str]) -> String {
    let done = Command::new(program).args(arguments).output().unwrap();
    assert!(done.status.success(), "{program} {arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
    String::from_utf8(done.stdout).unwrap().trim_end().into()
}

/// A model runs in the Python for which it was built. An interpreter that is not told which
/// one it is takes the first python3 in PATH for itself: it knows nothing of the packages of a
/// virtual environment, and takes the standard library of another Python of the same version.
#[test]
fn a_model_gets_the_packages_of_the_environment_for_which_it_was_built() {
    if lacks("a_model_gets_the_packages_of_the_environment_for_which_it_was_built", &["python"]) {
        return;
    }
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("python environment");
    let at = |name: &str| folder.join(name).into_os_string().into_string().unwrap();
    let _ = fs::remove_dir_all(&folder);
    for part in ["other/bin", "other/lib"] {
        fs::create_dir_all(at(part)).unwrap();
    }

    // Made from the Python that build.py takes, which need not be the one that runs it.
    let ask = "import sys; sys.path.insert(0, sys.argv[1]); import build; print(build.chosen_python()[0]['program'])";
    let chosen = said(&python(), &["-B", "-c", ask, root().to_str().unwrap()]);
    said(&chosen, &["-m", "venv", "--without-pip", &at("env")]);
    let python = at("env/bin/python3");
    let packages = said(&python, &["-c", "import sysconfig; print(sysconfig.get_path('purelib'))"]);
    fs::write(Path::new(&packages).join("only_here.py"), "").unwrap();

    std::env::set_var("PYTHON", &python);
    let model = folder.join(format!("where{}", std::env::consts::DLL_SUFFIX));
    build("python", &["--class", "Where"], &[&root().join("host/tests/models/where.py")], &model).unwrap();

    // Another one of the same version, which comes first in PATH.
    let expected = said(&python, &["-c", "import os, sys; print(sys.prefix); print(os.__file__)"]);
    let args: Vec<String> = expected.lines().map(String::from).collect();
    let library = Path::new(&args[1]).parent().unwrap();
    symlink(library, folder.join("other/lib").join(library.file_name().unwrap())).unwrap();
    fs::write(at("other/bin/python3"), format!("#!/bin/sh\nexec '{chosen}' \"$@\"\n")).unwrap();
    fs::set_permissions(at("other/bin/python3"), fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("PATH", format!("{}:{}", at("other/bin"), std::env::var("PATH").unwrap()));

    Library::open(&model, LibraryOptions { args, ..Default::default() }).unwrap();
}
