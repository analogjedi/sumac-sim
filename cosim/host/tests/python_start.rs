/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Threads that open their first Python model at the same moment. The one test here has a
//! program of its own, because the interpreter starts only once in a process.

use sumac_cosim::{Library, LibraryOptions};
use sumac_cosim_adapters::{build, lacks, root};
use std::path::{Path, PathBuf};
use std::sync::Barrier;

/// Python does not guard its own start. Where nobody else does, this ends the whole process
/// with "Fatal Python error" and exit status 1.
#[test]
fn several_threads_may_open_python_models_at_once() {
    const THREADS: usize = 4;
    if lacks("several_threads_may_open_python_models_at_once", &["python"]) {
        return;
    }
    // One library for each: a library asks for the interpreter only once.
    let libraries: Vec<PathBuf> = (0..THREADS)
        .map(|n| {
            let name = format!("python_start_{n}{}", std::env::consts::DLL_SUFFIX);
            let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
            build("python", &["--class", "Pwm"], &[&root().join("examples/pwm.py")], &out).unwrap();
            out
        })
        .collect();
    let together = &Barrier::new(THREADS);
    std::thread::scope(|threads| {
        for library in &libraries {
            threads.spawn(move || {
                together.wait();
                Library::open(library, LibraryOptions::default()).unwrap();
            });
        }
    });
}
