/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The header agrees with the library, a C program can use it, and so can the
//! Python package.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

fn manifest() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn read(path: &str) -> String {
    std::fs::read_to_string(manifest().join(path)).unwrap()
}

fn sources() -> String {
    ["handle", "circuit", "deck", "outcome", "measure", "block", "result", "sim", "control"].map(|n| read(&format!("src/{n}.rs"))).join("\n")
}

/// Name to (return type, parameter types), written the C way without spaces.
type Functions = BTreeMap<String, (String, Vec<String>)>;

fn c_type(rust: &str) -> String {
    let rust = rust.trim();
    if let Some(inner) = rust.strip_prefix("*mut ") {
        return format!("{}*", c_type(inner));
    }
    if let Some(inner) = rust.strip_prefix("*const ") {
        // `*const c_char` is `const char*`; a const pointer to pointers keeps
        // the const next to the star.
        let inner = c_type(inner);
        return match inner.strip_suffix('*') {
            Some(_) => format!("{inner}const*"),
            None => format!("const{inner}*"),
        };
    }
    match rust {
        "c_char" => "char",
        "c_int" => "int",
        "c_double" | "f64" => "double",
        "u32" => "uint32_t",
        "u64" => "uint64_t",
        "usize" => "size_t",
        "SumacCircuit" => "sumac_circuit",
        "SumacResult" => "sumac_result",
        "SumacOutcome" => "sumac_outcome",
        "SumacMeasure" => "sumac_measure",
        "SumacSim" => "sumac_sim",
        "SumacCancel" => "sumac_cancel",
        "SumacProgress" => "sumac_progress",
        "c_void" => "void",
        other => panic!("no C type for {other}"),
    }
    .into()
}

fn exported() -> Functions {
    let text = sources();
    let mut out = Functions::new();
    for part in text.split("#[no_mangle]").skip(1) {
        let head = &part[..part.find('{').unwrap()];
        let head = &head[head.find("fn ").unwrap() + 3..];
        let (name, rest) = head.split_once('(').unwrap();
        let (params, ret) = rest.rsplit_once(')').unwrap();
        let params = params.split(',').filter(|p| !p.trim().is_empty());
        let params = params.map(|p| c_type(p.split_once(':').unwrap().1)).collect();
        let ret = ret.trim().strip_prefix("->").map_or("void".into(), c_type);
        out.insert(name.into(), (ret, params));
    }
    out
}

/// The header without comments and preprocessor lines.
fn declarations(header: &str) -> String {
    let mut text = String::new();
    let mut rest = header;
    while let Some(at) = rest.find("/*") {
        text.push_str(&rest[..at]);
        rest = &rest[at + rest[at..].find("*/").unwrap() + 2..];
    }
    text.push_str(rest);
    text.lines().filter(|l| !l.starts_with('#') && !l.starts_with("extern") && *l != "}").collect::<Vec<_>>().join(" ")
}

fn declared() -> Functions {
    let squeeze = |s: &str| s.replace(' ', "");
    // A declared type and name: the name is the trailing identifier.
    let split = |s: &str| {
        let s = s.trim();
        let at = s.rfind(|c: char| !(c.is_alphanumeric() || c == '_')).map_or(0, |k| k + 1);
        (squeeze(&s[..at]), s[at..].to_string())
    };
    let mut out = Functions::new();
    for statement in declarations(&read("include/sumac.h")).split(';') {
        if statement.contains("typedef") || !statement.contains('(') {
            continue;
        }
        let (head, params) = statement.split_once('(').unwrap();
        let (ret, name) = split(head);
        let params = params.trim().trim_end_matches(')');
        let params = if params.trim() == "void" { Vec::new() } else { params.split(',').map(|p| split(p).0).collect() };
        assert!(out.insert(name.clone(), (ret, params)).is_none(), "{name} declared twice");
    }
    out
}

#[test]
fn header_declares_exactly_what_the_library_exports() {
    let (rust, c) = (exported(), declared());
    assert!(rust.len() > 60, "only {} functions found", rust.len());
    let names = |f: &Functions| f.keys().cloned().collect::<Vec<_>>();
    assert_eq!(names(&c), names(&rust));
    for (name, signature) in &rust {
        assert_eq!(&c[name], signature, "{name}");
    }
}

#[test]
fn header_constants_match() {
    let mut rust = BTreeMap::new();
    for line in sources().lines() {
        if let Some(rest) = line.strip_prefix("pub const SUMAC_") {
            let (name, rest) = rest.split_once(':').unwrap();
            let value = rest.split_once('=').unwrap().1.trim().trim_end_matches(';');
            rust.insert(format!("SUMAC_{name}"), value.to_string());
        }
    }
    let mut c = BTreeMap::new();
    for line in read("include/sumac.h").lines() {
        let mut words = line.split_whitespace();
        if let (Some("#define"), Some(name), Some(value)) = (words.next(), words.next(), words.next()) {
            c.insert(name.to_string(), value.to_string());
        }
    }
    assert_eq!(c, rust);
}

/// A built library file: the newest of the places cargo may have put it.
fn library(file: &str) -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let profile = exe
        .ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "build" || n == "deps"))
        .and_then(Path::parent)
        .expect("test programs live below the profile folder");
    let mut places = vec![profile.join(file), profile.join("deps").join(file)];
    if let Ok(units) = std::fs::read_dir(profile.join("build/sumac-capi")) {
        places.extend(units.flatten().map(|u| u.path().join("out").join(file)));
    }
    let age = |p: &PathBuf| p.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
    places.into_iter().filter(|p| p.exists()).max_by_key(age).unwrap_or_else(|| panic!("{file} was not built"))
}

fn shared_library() -> PathBuf {
    library(&format!("{}sumac_capi{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX))
}

fn scratch(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-{name}", std::process::id()))
}

fn succeed(command: &mut Command) {
    let out = command.output().unwrap_or_else(|e| panic!("{command:?}: {e}"));
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    assert!(out.status.success(), "{command:?}\n{}{}", text(&out.stdout), text(&out.stderr));
}

#[test]
fn a_c_program_works_with_both_libraries() {
    let compiler = std::env::var("CC").unwrap_or_else(|_| "cc".into());
    let shared = shared_library();
    let folder = shared.parent().unwrap().to_path_buf();
    for (name, library) in [("static", library("libsumac_capi.a")), ("shared", shared)] {
        let program = scratch(name);
        let mut compile = Command::new(&compiler);
        compile
            .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-pedantic", "-D_POSIX_C_SOURCE=200809L", "-I"])
            .arg(manifest().join("include"))
            .arg(manifest().join("tests/program.c"))
            .arg(&library)
            .arg("-o")
            .arg(&program);
        if name == "shared" {
            compile.arg(format!("-Wl,-rpath,{}", folder.display()));
        }
        compile.args(["-lpthread", "-lm"]);
        if cfg!(target_os = "linux") {
            compile.arg("-ldl");
        }
        succeed(&mut compile);
        let raw = scratch(&format!("{name}.raw"));
        succeed(Command::new(&program).arg(&raw).env("DYLD_LIBRARY_PATH", &folder).env("LD_LIBRARY_PATH", &folder));
        let plots = sumac::raw::read(&raw).unwrap();
        assert_eq!(plots.len(), 2);
        let steps = sumac::raw::read(&scratch(&format!("{name}.raw.steps"))).unwrap();
        let title = steps[7].info.title.as_str();
        assert_eq!((steps.len(), title), (8, "divider [step 8 of 8: rx=3000 rmod(tc1)=0.002 temp=127]"));
    }
}

/// A library from before a function was added: the package says which version it
/// found, and not which function it missed.
#[test]
fn the_python_package_names_the_version_of_another_library() {
    if Command::new("python3").arg("--version").output().is_err() {
        eprintln!("skipped: no python3");
        return;
    }
    let compiler = std::env::var("CC").unwrap_or_else(|_| "cc".into());
    let needed = format!("{}.{}", sumac_capi::SUMAC_API_VERSION_MAJOR, sumac_capi::SUMAC_API_VERSION_MINOR);
    for (name, source, said) in [
        ("older", "unsigned sumac_api_version(void) { return 2; }", ["version 0.2", &needed]),
        ("newer", "unsigned sumac_api_version(void) { return 1007; }", ["version 1.7", &needed]),
        ("other", "int something_else;", ["not a Sumac library", "version"]),
    ] {
        let (code, library) = (scratch(&format!("{name}.c")), scratch(&format!("{name}.lib")));
        std::fs::write(&code, source).unwrap();
        succeed(Command::new(&compiler).args(["-shared", "-fPIC", "-o"]).args([&library, &code]));
        let done = Command::new("python3")
            .args(["-B", "-c", "import sumac"])
            .current_dir(manifest().join("../../python"))
            .env("SUMAC_LIBRARY", &library)
            .env("PYTHON_COLORS", "0") // FORCE_COLOR would color what it says.
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&done.stderr);
        let last = text.lines().last().unwrap_or("");
        assert!(!done.status.success() && last.starts_with("ImportError") && said.iter().all(|s| last.contains(s)), "{text}");
    }
}

#[test]
fn the_python_package_passes_its_tests() {
    if Command::new("python3").arg("--version").output().is_err() {
        eprintln!("skipped: no python3");
        return;
    }
    let python = manifest().join("../../python");
    succeed(
        Command::new("python3")
            .args(["-m", "unittest", "discover", "-s", "tests"])
            .current_dir(&python)
            .env("SUMAC_LIBRARY", shared_library())
            .env("PYTHONDONTWRITEBYTECODE", "1"),
    );
}
