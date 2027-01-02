/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the repository says about ownership and origin stays true: `LICENSE` is
//! the text that mozilla.org publishes, every notice file and every path that
//! `COPYRIGHT` and `THIRD-PARTY.md` name exists, and the licence texts inside
//! the notice files are those of their originals, byte for byte. A file that
//! translates the code of others names its notice file, and test data of the
//! SkyWater kit carry the kit's notice where the file can hold a comment.
//!
//! These files are at the root of the repository, not in this crate. Where the
//! crate stands alone, as in a package, there is nothing to check.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// SHA-256 of `LICENSE`: the Mozilla Public License 2.0 as
/// https://www.mozilla.org/media/MPL/2.0/index.txt has it, 373 lines.
const LICENSE: &str = "3f3d9e0024b1921b067d6f7f88deb4a60cbe7a78e76c64e3f1d7fc3b779b9d04";

/// How `COPYRIGHT` begins: the copyright line and the notice of Exhibit A.
const COPYRIGHT: &str = "\
Sumac
Copyright (c) 2026 D. Jamie Haas and contributors

This Source Code Form is subject to the terms of the Mozilla Public
License, v. 2.0. If a copy of the MPL was not distributed with this
file, You can obtain one at https://mozilla.org/MPL/2.0/.
";

/// Licence texts that notice files hold as they are: the file, the first line
/// of the text, which occurrence of that line, the number of lines, and the
/// SHA-256 of those lines in the original.
const TEXTS: &[(&str, &str, usize, usize, &str)] = {
    // ngspice 47, COPYING, lines 53 to 79.
    const BSD: (&str, usize, &str) = (
        "Copyright 1985 - 2018, Regents of the University of California and others",
        27,
        "c80ca8d4c41f8e58e15046d70b151eabfaf15b22ade6d00688c18a0f6bc0648e",
    );
    // ngspice 47, src/spicelib/devices/*/B?TERMS_OF_USE, from line 2.
    const TERMS: &str = "The terms under which the software is provided  are as the following.";
    // https://www.apache.org/licenses/LICENSE-2.0.txt, from line 2.
    const APACHE: (&str, usize, &str) = (
        "                                 Apache License",
        201,
        "c71d239df91726fc519c6eb72d318ec65820627232b2f796219e87dcf35d0ab4",
    );
    &[
        ("crates/sumac-bsim4/NOTICE", BSD.0, 0, BSD.1, BSD.2),
        ("crates/sumac-models/NOTICE", BSD.0, 0, BSD.1, BSD.2),
        ("crates/sumac-circuit/NOTICE", BSD.0, 0, BSD.1, BSD.2),
        ("crates/sumac-models/LICENSE-VBIC", BSD.0, 0, BSD.1, BSD.2),
        // bsim4v5, then bsim4v6: they differ in the last two lines.
        (
            "crates/sumac-bsim4/LICENSE-BSIM4",
            TERMS,
            0,
            32,
            "384c3b657c77a0fc105b43f7f34328e389c4ea22731f85f24db79216277c5411",
        ),
        (
            "crates/sumac-bsim4/LICENSE-BSIM4",
            TERMS,
            1,
            32,
            "b042c64be2299df146686132acc6ce1abb1a0c37cbd66d8dd93109ca52aa9019",
        ),
        // bsim3v32
        (
            "crates/sumac-models/LICENSE-BSIM3",
            TERMS,
            0,
            29,
            "03bdcb101d64b9afd7f9a502ee36ecadaaed9726fb43d404a4fc08b52828113b",
        ),
        ("crates/sumac-bsim4/LICENSE-SKY130", APACHE.0, 0, APACHE.1, APACHE.2),
        ("crates/sumac-models/LICENSE-SKY130", APACHE.0, 0, APACHE.1, APACHE.2),
        ("crates/sumac-netlist/LICENSE-SKY130", APACHE.0, 0, APACHE.1, APACHE.2),
        // https://www.netlib.org/fdlibm/e_log.c, lines 5 to 10.
        (
            "crates/sumac-num/NOTICE",
            " * Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.",
            0,
            6,
            "dae370dcfe6650ebe078f82ef2fb19c8398ede24ee34f1c792f128f494f073b6",
        ),
        // PSP 103.8.2 / JUNCAP 200.6.2: psp103.va copyright notice and Si2 CMC In-Code Statement.
        (
            "crates/sumac-psp103/LICENSE-PSP103",
            "//  (c) Copyright notice",
            0,
            13,
            "ea282b63ab725872540a64696aad9b50bc66a7bda13d4f61567bb5ba77265765",
        ),
        (
            "crates/sumac-psp103/LICENSE-PSP103",
            "                      Silicon Integration Initiative (Si2)",
            0,
            37,
            "295b2a8734afe660ee15d0fdcb8d2e86cf093a24032d288b14033da1eed8ea3e",
        ),
    ]
};

/// The kinds of use that `THIRD-PARTY.md` explains.
const KINDS: &[&str] = &["translation", "follows", "data from", "computed with", "quoted"];

/// The root of the repository, or `None` where this crate stands alone.
fn repository() -> Option<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let workspace = std::fs::read_to_string(root.join("Cargo.toml")).unwrap_or_default();
    if workspace.contains("[workspace]") && root.join("crates/sumac/Cargo.toml").exists() {
        Some(root)
    } else {
        println!("skipped: this crate is not inside the Sumac repository");
        None
    }
}

fn read(root: &Path, name: &str) -> String {
    std::fs::read_to_string(root.join(name)).unwrap_or_else(|e| panic!("{name} cannot be read: {e}"))
}

fn sha256(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98,
        0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
        0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8,
        0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
        0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
        0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
        0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] =
        [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&(data.len() as u64 * 8).to_be_bytes());
    for block in message.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (word, bytes) in w.iter_mut().zip(block.chunks_exact(4)) {
            *word = u32::from_be_bytes(bytes.try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let choice = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(choice).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let majority = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(majority);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for (sum, x) in h.iter_mut().zip(v) {
            *sum = sum.wrapping_add(x);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

/// Whether `name` fits `pattern`, in which `*` stands for any characters.
fn fits(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == name,
        Some((before, after)) => {
            name.starts_with(before)
                && (before.len()..=name.len())
                    .filter(|&k| name.is_char_boundary(k))
                    .any(|k| fits(after, &name[k..]))
        }
    }
}

/// The files that a path from `THIRD-PARTY.md` stands for.
fn files(root: &Path, pattern: &str) -> Vec<PathBuf> {
    let mut found = vec![root.to_path_buf()];
    for part in pattern.split('/') {
        let mut next = Vec::new();
        for dir in found {
            if !part.contains('*') {
                next.push(dir.join(part));
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                if entry.file_name().to_str().is_some_and(|name| fits(part, name)) {
                    next.push(entry.path());
                }
            }
        }
        found = next;
    }
    found.retain(|path| path.is_file());
    found
}

/// The names in backquotes on a line.
fn quoted(line: &str) -> Vec<String> {
    line.split('`').skip(1).step_by(2).map(str::to_string).collect()
}

#[derive(Debug, Default)]
struct Entry {
    title: String,
    kind: Option<String>,
    /// Whether it has a line `- Notice:`, and the files that line names.
    notice: Option<Vec<String>>,
    paths: Vec<String>,
}

/// The entries of `THIRD-PARTY.md`: its sections that have a line `- Kind:`.
fn entries(text: &str) -> Vec<Entry> {
    #[derive(PartialEq)]
    enum Field {
        Notice,
        Paths,
        Other,
    }
    let mut all: Vec<Entry> = Vec::new();
    let mut field = Field::Other;
    for line in text.lines() {
        if let Some(title) = line.strip_prefix("## ") {
            all.push(Entry { title: title.to_string(), ..Entry::default() });
            field = Field::Other;
            continue;
        }
        let Some(entry) = all.last_mut() else { continue };
        if let Some(rest) = line.strip_prefix("- ") {
            field = Field::Other;
            if let Some(kind) = rest.strip_prefix("Kind:") {
                entry.kind = Some(kind.trim().to_string());
            } else if rest.starts_with("Notice:") {
                entry.notice = Some(quoted(rest));
                field = Field::Notice;
            } else if rest.starts_with("Paths:") {
                field = Field::Paths;
            }
        } else if !line.starts_with("  ") {
            field = Field::Other;
        } else if field == Field::Notice {
            entry.notice.as_mut().unwrap().extend(quoted(line));
        } else if field == Field::Paths {
            entry.paths.extend(quoted(line));
        }
    }
    all.retain(|entry| entry.kind.is_some());
    all
}

#[test]
fn the_hash_is_sha_256() {
    assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(sha256(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    // Two blocks, and a length that leaves no room for the padding in one.
    let long = [b'a'; 119];
    assert_eq!(sha256(&long), "31eba51c313a5c08226adf18d4a359cfdfd8d2e816b13f4af952f7ea6584dcfb");
}

#[test]
fn patterns_fit_one_file_name() {
    assert!(fits("*.rs", "lib.rs"));
    assert!(fits("sky130_*.golden", "sky130_tt.golden"));
    assert!(fits("NOTICE", "NOTICE"));
    assert!(!fits("*.rs", "lib.rs.orig"));
    assert!(!fits("sky130_*.golden", "behavior.golden"));
    assert!(!fits("NOTICE", "NOTICE.txt"));
}

#[test]
fn the_licence_is_the_text_mozilla_publishes() {
    let Some(root) = repository() else { return };
    let text = std::fs::read(root.join("LICENSE")).expect("LICENSE cannot be read");
    assert_eq!(sha256(&text), LICENSE, "LICENSE is not the Mozilla Public License 2.0 as published");
}

#[test]
fn copyright_keeps_its_notice_and_names_files_that_exist() {
    let Some(root) = repository() else { return };
    let text = read(&root, "COPYRIGHT");
    assert!(text.starts_with(COPYRIGHT), "the copyright line or the notice of the licence has changed");
    for name in ["LICENSE", "THIRD-PARTY.md"] {
        assert!(text.split_whitespace().any(|word| word.trim_end_matches('.') == name), "COPYRIGHT does not name {name}");
        assert!(root.join(name).is_file(), "{name}, which COPYRIGHT names, does not exist");
    }
    let named: BTreeSet<&str> =
        text.split_whitespace().filter(|word| word.contains('/') && !word.contains("://")).collect();
    for name in &named {
        assert!(root.join(name).is_file(), "{name}, which COPYRIGHT names, does not exist");
    }

    // And the other way round: a notice file that COPYRIGHT does not name.
    let mut present = BTreeSet::new();
    for dir in std::fs::read_dir(root.join("crates")).unwrap().flatten() {
        let Ok(inside) = std::fs::read_dir(dir.path()) else { continue };
        for file in inside.flatten() {
            let name = file.file_name().to_string_lossy().into_owned();
            if name == "NOTICE" || name.starts_with("LICENSE") {
                present.insert(format!("crates/{}/{name}", dir.file_name().to_string_lossy()));
            }
        }
    }
    assert!(present.len() >= 5, "only {} notice files found under crates/", present.len());
    let named: BTreeSet<String> = named.into_iter().map(str::to_string).collect();
    assert_eq!(named, present, "COPYRIGHT names other notice files than the crates hold");
}

/// What the part `[package]` of a manifest says about the licence: its lines
/// that set `license` and those that set `license-file`, without comments.
fn licence_lines(manifest: &str) -> (Vec<String>, Vec<String>) {
    let (mut licence, mut file) = (Vec::new(), Vec::new());
    let mut package = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            package = line == "[package]";
        } else if package && line.starts_with("license-file") {
            file.push(line.to_string());
        } else if package && line.starts_with("license") {
            licence.push(line.to_string());
        }
    }
    (licence, file)
}

#[test]
fn the_licence_lines_of_a_manifest_are_found() {
    let text = "[package]\nname = \"x\"\nlicense.workspace = true\n# license-file = \"NO\"\n  license-file = \"LICENSE-X\"\n\n\
                [dependencies]\nlicense = { path = \"../license\" }\n";
    let (licence, file) = licence_lines(text);
    assert_eq!(licence, ["license.workspace = true"]);
    assert_eq!(file, ["license-file = \"LICENSE-X\""]);
}

#[test]
fn every_manifest_names_the_licence_in_one_way() {
    let Some(root) = repository() else { return };
    assert!(
        read(&root, "Cargo.toml").lines().any(|line| line == "license = \"MPL-2.0\""),
        "the workspace does not say MPL-2.0"
    );
    let mut manifests = vec!["cosim/host".to_string()];
    for dir in std::fs::read_dir(root.join("crates")).unwrap().flatten() {
        if dir.path().join("Cargo.toml").is_file() {
            manifests.push(format!("crates/{}", dir.file_name().to_string_lossy()));
        }
    }
    assert!(manifests.len() >= 10, "only {} manifests found", manifests.len());
    let mut problems = Vec::new();
    let mut by_file = BTreeSet::new();
    for dir in &manifests {
        let (licence, file) = licence_lines(&read(&root, &format!("{dir}/Cargo.toml")));
        match (licence.as_slice(), file.as_slice()) {
            ([line], []) => {
                if !["license.workspace = true", "license = \"MPL-2.0\""].contains(&line.as_str()) {
                    problems.push(format!("{dir}: '{line}' is not the licence of the workspace"));
                }
            }
            // Further terms apply that no identifier names: the file says so,
            // and begins with the licence of the whole.
            ([], [line]) => {
                let name = line.split('"').nth(1).unwrap_or_default();
                let text = std::fs::read_to_string(root.join(dir).join(name)).unwrap_or_default();
                let head: String = text.lines().take(3).collect::<Vec<_>>().join(" ");
                if !head.contains("Mozilla Public License, version 2.0") {
                    problems.push(format!("{dir}: the licence file '{name}' is missing or does not begin with the MPL"));
                }
                by_file.insert(format!("{dir}/{name}"));
            }
            // cargo warns in every build when a manifest has both.
            ([_, ..], [_, ..]) => problems.push(format!("{dir}: names both a licence and a licence file")),
            _ => problems.push(format!("{dir}: does not name its licence, or names it twice")),
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    // The crates that translate Berkeley or CMC code, and no others.
    let expected = [
        "crates/sumac-bsim4/LICENSE-BSIM4",
        "crates/sumac-models/LICENSE-BSIM3",
        "crates/sumac-psp103/LICENSE-PSP103",
    ];
    let found: Vec<&str> = by_file.iter().map(String::as_str).collect();
    assert_eq!(found, expected, "other crates name a licence file than the three with Berkeley or CMC terms");
}

#[test]
fn every_path_in_the_list_of_third_party_material_exists() {
    let Some(root) = repository() else { return };
    let all = entries(&read(&root, "THIRD-PARTY.md"));
    assert!(all.len() >= 10, "only {} entries were read from THIRD-PARTY.md", all.len());
    let mut problems = Vec::new();
    for entry in &all {
        let title = &entry.title;
        let kind = entry.kind.as_deref().unwrap();
        if !KINDS.contains(&kind) {
            problems.push(format!("'{title}' has the kind '{kind}', which THIRD-PARTY.md does not explain"));
        }
        match &entry.notice {
            None => problems.push(format!("'{title}' has no line '- Notice:'")),
            Some(notice) => {
                // Code and data of others need a notice file to point to.
                if notice.is_empty() && matches!(kind, "translation" | "data from") {
                    problems.push(format!("'{title}' is a {kind} and names no notice file"));
                }
                for name in notice {
                    if !root.join(name).is_file() {
                        problems.push(format!("'{title}' names the notice file {name}, which does not exist"));
                    }
                }
            }
        }
        if entry.paths.is_empty() {
            problems.push(format!("'{title}' lists no paths"));
        }
        for pattern in &entry.paths {
            if files(&root, pattern).is_empty() {
                problems.push(format!("'{title}' lists {pattern}, which is no file"));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    println!(
        "{} entries, {} notice files, {} paths",
        all.len(),
        all.iter().flat_map(|e| e.notice.iter().flatten()).collect::<BTreeSet<_>>().len(),
        all.iter().map(|e| e.paths.len()).sum::<usize>()
    );
}

#[test]
fn licence_texts_in_notice_files_are_those_of_the_originals() {
    let Some(root) = repository() else { return };
    for &(file, first, occurrence, count, expected) in TEXTS {
        let text = read(&root, file);
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let start = lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.strip_suffix('\n') == Some(first))
            .map(|(k, _)| k)
            .nth(occurrence)
            .unwrap_or_else(|| panic!("{file} has no line '{first}' (occurrence {})", occurrence + 1));
        assert!(start + count <= lines.len(), "{file} ends before the text that begins '{first}' does");
        let found = sha256(lines[start..start + count].concat().as_bytes());
        assert_eq!(found, expected, "{file}: the {count} lines from '{first}' are not those of the original");
    }
}

/// Data of the SkyWater kit in which every line is read as data, so that the
/// file cannot say where it comes from. `LICENSE-SKY130` of its crate does.
const NO_ROOM_FOR_A_NOTICE: &[&str] = &["sky130_*.golden", "sky130_*.inst"];

/// What a file with data of the SkyWater kit says itself: who holds the
/// copyright, under which licence, and that it was changed (section 4 of the
/// Apache License asks for all three).
const KIT_NOTICE: &[&str] = &["The SkyWater PDK Authors", "Apache License, Version 2.0", "Changes:"];

#[test]
fn translations_and_kit_data_say_where_their_notice_is() {
    let Some(root) = repository() else { return };
    let mut problems = Vec::new();
    let (mut translations, mut kit) = (0, 0);
    for entry in entries(&read(&root, "THIRD-PARTY.md")) {
        let title = &entry.title;
        let notice: Vec<&str> = entry.notice.iter().flatten().filter_map(|name| name.rsplit('/').next()).collect();
        let translation = entry.kind.as_deref() == Some("translation");
        let from_kit = entry.kind.as_deref() == Some("data from") && notice.contains(&"LICENSE-SKY130");
        if !translation && !from_kit {
            continue;
        }
        for file in entry.paths.iter().flat_map(|pattern| files(&root, pattern)) {
            let shown = file.strip_prefix(&root).unwrap_or(&file).display().to_string();
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            if translation {
                // The copyright notice and the terms are one step away from
                // every copy of the file.
                translations += 1;
                if !notice.iter().any(|notice_file| text.contains(notice_file)) {
                    let names = notice.join(" or ");
                    problems.push(format!("{shown} is a translation ('{title}') and does not name {names}"));
                }
            } else if !NO_ROOM_FOR_A_NOTICE.iter().any(|pattern| fits(pattern, &name)) {
                kit += 1;
                for words in KIT_NOTICE {
                    if !text.contains(words) {
                        problems.push(format!("{shown} holds data of the SkyWater kit and does not say '{words}'"));
                    }
                }
            }
        }
    }
    let looked_at = format!("{translations} translations and {kit} files of kit data that can hold a comment");
    assert!(translations >= 10 && kit >= 5, "only {looked_at} were looked at");
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    println!("{looked_at} say where their notice is");
}

#[test]
fn a_changed_list_is_noticed() {
    // The reader of THIRD-PARTY.md must not pass because it reads nothing.
    let text = "\
# Title

## One

- Kind: translation
- Source: somewhere, `not/a/path`
- Notice: `a/NOTICE`, and
  `b/NOTICE` too
- Paths:
  - `src/*.rs`
  - `data/x.txt`

Text with `other/names`.

## Two

No kind here: `c/d`.

## Three

- Kind: follows
- Notice: none
- Paths:
  - `e/f`
- Terms: `g/h`
";
    let all = entries(text);
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].title, "One");
    assert_eq!(all[0].kind.as_deref(), Some("translation"));
    assert_eq!(all[0].notice, Some(vec!["a/NOTICE".to_string(), "b/NOTICE".to_string()]));
    assert_eq!(all[0].paths, ["src/*.rs", "data/x.txt"]);
    assert_eq!(all[1].notice, Some(Vec::new()));
    assert_eq!(all[1].paths, ["e/f"]);
}
