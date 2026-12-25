/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What a simulator process inherits. The one test here has a program of its own:
//! it opens a descriptor that every process started meanwhile inherits, and other
//! tests start compilers and simulators all the time.

// Only macOS and glibc can close what others have opened when a process starts.
#![cfg(any(target_os = "macos", target_env = "gnu"))]

use sumac_cosim::{Library, LibraryOptions};
use sumac_cosim_adapters::{build, lacks, root};
use std::io::Read;
use std::os::{fd::AsRawFd, unix::net::UnixStream};
use std::path::Path;

/// Whatever else the program has open is none of the simulator's business. If it
/// inherits the connection of another one, the end of that goes unnoticed.
#[test]
fn a_simulator_inherits_no_open_files() {
    extern "C" {
        fn dup(fd: i32) -> i32;
        fn close(fd: i32) -> i32;
    }
    if lacks("a_simulator_inherits_no_open_files", &["icarus"]) {
        return;
    }
    let library = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("open_files{}", std::env::consts::DLL_SUFFIX));
    build("icarus", &["--top", "bad"], &[&root().join("host/tests/models/release.sv")], &library).unwrap();
    let (ours, mut other) = UnixStream::pair().unwrap();
    other.set_read_timeout(Some(std::time::Duration::from_secs(1))).unwrap();
    // Unlike the original, a duplicate stays open in new processes.
    let copy = unsafe { dup(ours.as_raw_fd()) };
    let _e = Library::open(&library, LibraryOptions::default()).unwrap();
    unsafe { close(copy) };
    drop(ours);
    assert_eq!(other.read(&mut [0]).expect("nobody else holds the other end"), 0);
}
