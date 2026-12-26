/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Programs and data some tests compare with. They are not part of this
//! repository, and those tests are skipped where they are missing. `tools/check`
//! counts the tests that say so.
#![allow(dead_code)]

use std::path::PathBuf;

/// The ngspice program: `$SUMAC_NGSPICE`, or where our own build puts it.
pub fn ngspice(test: &str) -> Option<PathBuf> {
    find(&format!("skipped {test}"), "SUMAC_NGSPICE", "ngspice", "install/ngspice/bin/ngspice")
}

/// The same for a test that does the rest of its work without it.
pub fn ngspice_for_a_part(test: &str) -> Option<PathBuf> {
    find(&format!("in part {test}"), "SUMAC_NGSPICE", "ngspice", "install/ngspice/bin/ngspice")
}

/// The SKY130 library: `$SUMAC_SKY130`, or where our own build keeps it.
pub fn sky130(test: &str) -> Option<PathBuf> {
    let place = "deps/open_pdks-sky130A/sky130A/libs.tech/ngspice/sky130.lib.spice";
    find(&format!("skipped {test}"), "SUMAC_SKY130", "SKY130 library", place)
}

/// `place` is relative to the folder that holds the repository.
fn find(without: &str, variable: &str, what: &str, place: &str) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(variable).map(PathBuf::from) {
        assert!(path.is_file(), "{variable} names '{}', which is not a file", path.display());
        return Some(path);
    }
    let path = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../..")).join(place);
    if path.is_file() {
        return Some(path);
    }
    eprintln!("{without}: no {what}; set {variable} to its path");
    None
}
