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

/// A library of SG13G2, `cornerHBT.lib` or another: in the folder `$SUMAC_IHP_HBT`, or where the kit
/// comparison looks as well (tests/kit/ihp_hbt.py). A folder may hold the three files of the npn and
/// nothing else. Then the other libraries are looked for in the next place, or the test is skipped.
pub fn ihp(test: &str, library: &str) -> Option<PathBuf> {
    let named = std::env::var_os("SUMAC_IHP_HBT").map(PathBuf::from);
    let places = named.clone().map_or_else(|| ["-models", ""].map(|end| root().join(format!("deps/ihp-sg13g2{end}"))).to_vec(), |n| vec![n]);
    let folders: Vec<PathBuf> = places
        .iter()
        .flat_map(|place| ["", "ihp-sg13g2/libs.tech/ngspice/models", "libs.tech/ngspice/models"].map(|folder| place.join(folder)))
        .filter(|folder| folder.join("cornerHBT.lib").is_file())
        .collect();
    let found = folders.iter().map(|folder| folder.join(library)).find(|file| file.is_file());
    if found.is_none() {
        assert!(named.is_none() || !folders.is_empty(), "SUMAC_IHP_HBT names '{}', where the models are not", places[0].display());
        eprintln!("skipped {test}: no {library} of the SG13G2 kit; set SUMAC_IHP_HBT to the folder with its models");
    }
    found
}

/// The files `design` and `sm141064` of GF180MCU: in the folder `$SUMAC_GF180`, in a clone of the
/// foundry's repository, or in an installed kit, whose older releases end in `.ngspice`. The kit
/// comparison looks in the same places (tests/kit/gf180.py).
pub fn gf180(test: &str) -> Option<[PathBuf; 2]> {
    let named = std::env::var_os("SUMAC_GF180").map(PathBuf::from);
    let place = named.clone().unwrap_or_else(|| root().join("deps/gf180mcu"));
    let mut folders = ["", "models/ngspice", "fd_pr/models/ngspice", "libs.tech/ngspice"].map(String::from).to_vec();
    folders.extend(["D", "C", "B", "A"].map(|variant| format!("gf180mcu{variant}/libs.tech/ngspice")));
    let files = folders.iter().flat_map(|folder| {
        ["spice", "ngspice"].map(|end| ["design", "sm141064"].map(|name| place.join(folder).join(format!("{name}.{end}"))))
    });
    let found = files.into_iter().find(|[_, models]| models.is_file());
    if found.is_none() {
        assert!(named.is_none(), "SUMAC_GF180 names '{}', where the models are not", place.display());
        eprintln!("skipped {test}: no GF180MCU kit; set SUMAC_GF180 to the folder with its models");
    }
    found
}

/// The folder that holds the repository, or what the caller says instead, as for `tools/check`.
fn root() -> PathBuf {
    let here = || PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.."));
    std::env::var_os("SUMAC_REFEREE_ROOT").map_or_else(here, PathBuf::from)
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
