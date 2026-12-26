/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A process that has a Python already. The one test here has a program of its own, because
//! that Python stays.

use sumac_cosim::{Library, LibraryOptions};
use sumac_cosim_adapters::{build, lacks, root};
use std::ffi::{c_char, c_int, c_void, CString};
use std::path::Path;
use std::process::Command;

/// A process has room for one Python. A model of another version would run in it without a
/// word, or bring the process down.
#[test]
fn a_model_of_another_version_of_python_is_refused() {
    extern "C" {
        fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    }
    if lacks("a_model_of_another_version_of_python_is_refused", &["python"]) {
        return;
    }
    let at = |name: &str| Path::new(env!("CARGO_TARGET_TMPDIR")).join(name).into_os_string().into_string().unwrap();
    let (code, stand_in) = (at("another_python.c"), at(&format!("another_python{}", std::env::consts::DLL_SUFFIX)));
    let model = at(&format!("another_python_model{}", std::env::consts::DLL_SUFFIX));
    build("python", &["--class", "Pwm"], &[&root().join("examples/pwm.py")], model.as_ref()).unwrap();

    std::fs::write(&code, "const char *Py_GetVersion(void) { return \"3.1.4 (made up)\"; }\n").unwrap();
    let compiler = std::env::var("CC").unwrap_or_else(|_| "cc".into());
    assert!(Command::new(compiler).args(["-shared", "-fPIC", "-o", &stand_in, &code]).status().unwrap().success());
    // RTLD_NOW and RTLD_GLOBAL: the first model makes its Python visible to all in the same way.
    let mode = if cfg!(target_os = "macos") { 2 | 8 } else { 2 | 0x100 };
    assert!(!unsafe { dlopen(CString::new(stand_in).unwrap().as_ptr(), mode) }.is_null());

    let refused = Library::open(&model, LibraryOptions::default()).err().expect("it is for another version").to_string();
    for said in ["this model was built for Python 3.", "this process has Python 3.1.4 already"] {
        assert!(refused.contains(said), "{refused}");
    }
}
