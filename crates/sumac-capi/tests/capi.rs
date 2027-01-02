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
    ["handle", "circuit", "deck", "outcome", "measure", "block", "result", "sim", "control", "transient"].map(|n| read(&format!("src/{n}.rs"))).join("\n")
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
        "u8" => "uint8_t",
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
        "SumacChunk" => "sumac_chunk",
        "SumacCycleFn" => "sumac_cycle_fn",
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

/// Numbers of one meaning are all different and without a gap, whatever branch added them. Two kinds of
/// model or device with one number would build one for the other.
#[test]
fn no_number_of_the_header_stands_for_two_things() {
    let mut all: Vec<(u32, String)> = Vec::new();
    for line in read("include/sumac.h").lines() {
        let mut words = line.split_whitespace();
        if let (Some("#define"), Some(name), Some(Ok(value))) = (words.next(), words.next(), words.next().map(str::parse)) {
            all.push((value, name.trim_start_matches("SUMAC_").to_string()));
        }
    }
    const DEVICES: [&str; 14] = [
        "RESISTOR", "CAPACITOR", "INDUCTOR", "MUTUAL", "VSOURCE", "ISOURCE", "VCVS", "VCCS", "CCCS", "CCVS", "DIODE", "BJT", "MOSFET", "SWITCH",
    ];
    let of = |belongs: &dyn Fn(&str) -> bool| all.iter().filter(|(_, name)| belongs(name)).cloned().collect::<Vec<_>>();
    let starting = |with: &str| of(&|name| name.starts_with(with));
    let groups = [
        of(&|name| DEVICES.contains(&name)),
        starting("MODEL_"),
        starting("ERR_"),
        starting("ROW_"),
        starting("SWEEP_"),
        starting("EDGE_"),
        starting("CYCLE_"),
        starting("NUMERIC_"),
        starting("PRESET_"),
    ];
    for (mut group, (least, first)) in groups.into_iter().zip([(14, 0), (11, 0), (9, 1), (3, 0), (3, 0), (3, 0), (10, 0), (2, 0), (3, 0)]) {
        group.sort();
        assert!(group.len() >= least, "{group:?}");
        assert!(group.iter().zip(first..).all(|((number, _), k)| *number == k), "{group:?}");
    }
}

/// The header tells a program which plots and units it may meet. An analysis that comes later brings its
/// own, and nothing else would say that the header lacks them.
#[test]
fn the_header_names_every_plot_and_unit() {
    let (header, data) = (read("include/sumac.h"), read("../sumac/src/data.rs"));
    let names: Vec<_> = data.lines().filter(|l| l.contains("Unit::") || l.contains("PlotKind::")).filter_map(|l| l.split_once(" => ")).collect();
    assert!(names.len() >= 20, "{names:?}");
    for (kind, name) in names {
        assert!(header.contains(name.trim_end_matches(',')), "{kind} is {name}");
    }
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

/// One C file with the static library.
fn build(source: &str, name: &str) -> PathBuf {
    let program = scratch(name);
    let mut compile = Command::new(std::env::var("CC").unwrap_or_else(|_| "cc".into()));
    compile.args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-pedantic", "-O1", "-I"]).arg(manifest().join("include"));
    compile.arg(manifest().join(source)).arg(library("libsumac_capi.a")).arg("-o").arg(&program);
    compile.args(["-lpthread", "-lm"]);
    if cfg!(target_os = "linux") {
        compile.arg("-ldl");
    }
    succeed(&mut compile);
    program
}

/// `examples/stream.c` checks its own numbers and says so with its exit status.
#[test]
fn the_example_that_keeps_no_waveform_works() {
    succeed(&mut Command::new(build("../../examples/stream.c", "stream")));
}

/// `sumac_circuit_tran_cycles` checks charge balance, partial trailing cycles, callback
/// cancellation, re-entrancy, bit-identity across 1, 4 and 16 threads, and O(1) memory.
#[test]
fn cycle_summaries_are_identical_across_threads_and_take_no_memory() {
    let prog = build("tests/cycles.c", "cycles");
    succeed(Command::new(&prog).arg("check"));
    let deck = scratch("long_cycles.cir");
    let text = "long\nv1 in 0 pulse(0 1 100n 10n 10n 400n 1u)\nr1 in out 1k\nc1 out 0 1n\nc2 in 0 10p\n\
                r2 in d 100\nd1 d 0 dio\n.model dio d(is=1f cjo=1p tt=1n)\n.tran 10n 4m\n.end\n";
    std::fs::write(&deck, text).unwrap();
    let run = |threads: &str| {
        let out = Command::new(&prog).args(["stream", deck.to_str().unwrap(), threads, "1e-6"]).output().unwrap();
        let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
        assert!(out.status.success(), "{threads}: {}", text(&out.stderr));
        (text(&out.stdout), text(&out.stderr))
    };
    let (first, grown1) = run("1");
    let count: u64 = first.split(' ').next().unwrap().parse().unwrap();
    assert_eq!(count, 4000, "{first}");
    let grown1: i64 = grown1.parse().unwrap();
    assert!(grown1 < 1_500_000, "RSS grew by {grown1} bytes across 4000 cycles");
    for threads in ["4", "16"] {
        let (other, grown) = run(threads);
        assert_eq!(other, first, "{threads} threads");
        let grown: i64 = grown.parse().unwrap();
        assert!(grown < 1_500_000, "RSS grew by {grown} bytes with {threads} threads");
    }
}

/// A long run by three ways: streamed, kept, and read back from its raw file. The rows are the same to the last bit,
/// with any number of threads, and the memory of the streamed run does not grow with their number.
#[test]
fn a_long_run_is_streamed_as_it_is_kept_and_written_and_takes_no_memory() {
    let rows = build("tests/rows.c", "rows");
    let deck = scratch("long.cir");
    // Edges that make rows of all three kinds, 8,000 of them, and a diode for some work.
    let text = "long\nv1 in 0 pulse(0 1 100n 10n 10n 400n 1u)\nr1 in out 1k\nc1 out 0 1n\nc2 in 0 10p\n\
                r2 in d 100\nd1 d 0 dio\n.model dio d(is=1f cjo=1p tt=1n)\n.tran 10n 4m\n.end\n";
    std::fs::write(&deck, text).unwrap();
    let run = |way: &str, threads: &str| {
        let out = Command::new(&rows).arg(way).arg(&deck).arg(threads).arg(scratch("long.raw")).output().unwrap();
        let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
        assert!(out.status.success(), "{way}: {}", text(&out.stderr));
        (text(&out.stdout), text(&out.stderr))
    };
    let (kept, _) = run("keep", "1");
    let numbers: u64 = kept.split(' ').next().unwrap().parse().unwrap();
    let without_marks = |line: &str| line.rsplit_once(' ').unwrap().0.to_string();
    assert_eq!(without_marks(&run("raw", "1").0), without_marks(&kept));
    for threads in ["1", "4", "16"] {
        let (streamed, grown) = run("stream", threads);
        assert_eq!(streamed, kept, "{threads} threads");
        // A tenth of what the numbers take, which is 21 MB.
        let grown: u64 = grown.parse().unwrap();
        assert!(numbers > 2_000_000 && grown < numbers * 8 / 10, "{grown} bytes for {numbers} numbers");
    }
}

/// The same three ways with every transistor that has a model of its own.
#[test]
fn mosfets_of_levels_1_to_3_and_vdmos_are_streamed_as_they_are_kept_and_written() {
    let level = |n: u32, more: &str| {
        let card = |kind: &str, vto: f64| format!(".model {}{n} {kind} level={n} vto={vto} tox=20n nsub=1e16 u0=500 cgso=0.3n cgdo=0.3n cj=1e-4 rd=5 rs=5 {more}\n", &kind[..1]);
        format!("{}{}mn{n} d{n} in 0 0 n{n} w=20u l=2u\nmp{n} d{n} in vcc vcc p{n} w=40u l=2u\nc{n} d{n} 0 0.2p\n", card("nmos", 0.7), card("pmos", -0.7))
    };
    let power = ".model x vdmos vto=1.5 kp=0.5 rd=0.1 rs=0.05 rg=5 cgs=20p cgdmin=2p cgdmax=20p cjo=20p\n\
                 .model y vdmos pchan vto=-1.5 kp=0.5 rq=0.5 vq=2 rg=5 cgs=20p cgdmin=2p cgdmax=20p cjo=20p\nm8 o in 0 x\nm9 q in vcc y\nr8 vcc o 100\nr9 q 0 100\n";
    let text = format!(
        "all\n{}{}{}{power}vcc vcc 0 5\nvin in 0 pulse(0 5 1n 1n 1n 19n 40n)\n.tran 0.1n 400n\n.end\n",
        level(1, "lambda=0.02 gamma=0.5"), level(2, "ucrit=1e4 uexp=0.1 vmax=5e4"), level(3, "theta=0.05 eta=0.02 kappa=0.3 vmax=1e5")
    );
    stream("mosfets", &text, 10_000);
}

/// The same with VBIC transistors of both kinds, one of them with a node for its temperature, whose rise is
/// one of the signals.
#[test]
fn vbic_transistors_are_streamed_as_they_are_kept_and_written() {
    let text = "vbic\n.model n npn level=4 is=1e-17 ibei=1e-19 rci=40 rbi=40 re=1 rcx=10 cje=4e-14 cjc=2e-14 tf=1e-11 vef=40\n\
                + rth=1000 cth=1e-12\n.model p pnp level=9 is=1e-17 ibei=1e-19 rci=40 rbi=40 cje=4e-14 cjc=2e-14 tf=1e-11 td=1p\n\
                vcc vcc 0 3\nvin in 0 pulse(0.6 0.9 1n 0.1n 0.1n 4n 10n)\nq1 c in 0 0 dt n\nr1 vcc a 300\nr2 a c 300\n\
                q2 out a vcc 0 p\nr3 out 0 1k\nc1 out 0 50f\n.tran 0.1n 200n\n.end\n";
    stream("vbic", text, 10_000);
}

/// Runs a deck in three ways, as it is kept, as it is written and as a stream with 1, 4 and 16 threads,
/// and all give the same values, more than `least` of them.
#[track_caller]
fn stream(name: &str, text: &str, least: u64) {
    let rows = build("tests/rows.c", &format!("{name}_rows"));
    let deck = scratch(&format!("{name}.cir"));
    std::fs::write(&deck, text).unwrap();
    let run = |way: &str, threads: &str| {
        let out = Command::new(&rows).arg(way).arg(&deck).arg(threads).arg(scratch(&format!("{name}.raw"))).output().unwrap();
        let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
        assert!(out.status.success(), "{way}: {}", text(&out.stderr));
        text(&out.stdout)
    };
    let kept = run("keep", "1");
    let without_marks = |line: &str| line.rsplit_once(' ').unwrap().0.to_string();
    assert_eq!(without_marks(&run("raw", "1")), without_marks(&kept));
    for threads in ["1", "4", "16"] {
        assert_eq!(run("stream", threads), kept, "{threads} threads");
    }
    assert!(kept.split(' ').next().unwrap().parse::<u64>().unwrap() > least, "{kept}");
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
