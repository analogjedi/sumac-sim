/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The C interface, with a small engine written in C and compiled here.

mod common;
use common::*;
use sumac_circuit::{Circuit, GROUND};
use sumac_cosim::*;
use std::cell::RefCell;
use std::f64::consts::TAU;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

fn compiler() -> Command {
    let include = concat!("-I", env!("CARGO_MANIFEST_DIR"), "/include");
    let mut c = Command::new(std::env::var("CC").unwrap_or_else(|_| "cc".into()));
    c.args(["-Wall", "-Wextra", "-Werror", "-pedantic", include]);
    c
}

fn succeed(c: &mut Command) {
    let out = c.output().unwrap_or_else(|e| panic!("{c:?}: {e}"));
    assert!(out.status.success(), "{c:?}\n{}", String::from_utf8_lossy(&out.stderr));
}

/// Compile `tests/engine.c`. The name tells variants apart.
fn library(name: &str, flags: &[&str]) -> PathBuf {
    let to = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}{}", std::env::consts::DLL_SUFFIX));
    let from = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/engine.c");
    succeed(compiler().args(["-std=c99", "-O1", "-shared", "-fPIC", from, "-o"]).arg(&to).args(flags));
    to
}

fn options(args: &[&str], seed: u64) -> LibraryOptions {
    LibraryOptions { args: args.iter().map(|a| a.to_string()).collect(), seed, log: None }
}

/// The model of `tests/engine.c` in Rust.
#[derive(Clone)]
struct Twin {
    random: u32,
    next: Tick,
    ticks: u32,
    code: u64,
    busy: bool,
}

impl Twin {
    fn new(seed: u64) -> Native<Twin> {
        let model = Twin { random: seed as u32 | 1, next: NEVER, ticks: 0, code: 0, busy: false };
        Native::with_precision(model, 1000)
    }
    fn period(&mut self) -> Tick {
        let mut r = self.random;
        r ^= r << 13;
        r ^= r >> 17;
        r ^= r << 5;
        self.random = r;
        (1000 + r as Tick % 8) * 1000
    }
}

const RUN: u32 = 0;
const X: u32 = 1;
const CODE: u32 = 2;
const Y: u32 = 6;
const BUSY: u32 = 7;

impl Model for Twin {
    fn ports(&self) -> Vec<Port> {
        vec![
            Port::input("run", 1),
            Port::real_input("x"),
            Port::output("code", 4),
            Port::real_output("y"),
            Port::output("busy", 1),
        ]
    }
    fn act(&mut self, p: &mut Pins) {
        let t = p.now();
        let due = self.next == t;
        if p.changed(RUN) || p.first() {
            self.next = if p.high(RUN) { t + self.period() } else { NEVER };
        }
        if due && p.high(RUN) {
            self.next = t + self.period();
            self.ticks += 1;
            if self.ticks.is_multiple_of(3) {
                self.code = if p.real(X) > 0.5 { self.code + 1 } else { self.code.wrapping_sub(1) } & 15;
                self.busy = !self.busy;
            }
        }
        p.set_word(CODE, 4, self.code);
        p.set_real(Y, self.code as f64 / 16.0);
        p.set(BUSY, self.busy);
        p.wake_at(self.next);
    }
}

type Record = (Vec<Event>, Vec<Vec<u64>>);

/// Run an engine with a sine at its inputs and loads at its outputs, and return
/// all that happened. With `real` it also reads the sine as a number, so that it
/// runs when the analog side has got there; without, it runs ahead.
fn simulate(engine: impl CosimEngine + 'static, real: bool) -> Record {
    let mut c = Circuit::new("");
    let [input, msb, y] = ["in", "msb", "y"].map(|n| c.node(n));
    voltage(&mut c, "vin", input, sine(0.5, 0.5, 11.3e6));
    for (name, node) in [("1", msb), ("2", y)] {
        resistor(&mut c, &format!("r{name}"), node, GROUND, 1e4);
        capacitor(&mut c, &format!("c{name}"), node, GROUND, 1e-13);
    }
    let mut s = Setup::new(c);
    s.settings.record = true;
    let e = s.engine("dut", engine).unwrap();
    s.input(e, "run", A2d::volts(input, 0.2, 0.4)).unwrap();
    if real {
        s.real_input(e, "x", input, GROUND).unwrap();
    } else {
        s.tie(e, "x", Value::Real(0.7)).unwrap();
    }
    s.output(e, "code[3]", D2a::volts(msb, 0.0, 1.8)).unwrap();
    s.output(e, "y", D2a::volts(y, 0.0, 1.0).edges(50e-12, 50e-12)).unwrap();
    let mut sim = build(s).unwrap();
    let mut points = Vec::new();
    sim.run(&spec(1e-9, 400e-9), |t, x| {
        points.push(std::iter::once(&t).chain(x).map(|v| v.to_bits()).collect());
    })
    .unwrap();
    (sim.events().to_vec(), points)
}

#[test]
fn an_engine_in_c_behaves_like_the_same_model_in_rust() {
    let path = library("twin", &[]);
    for (seed, real) in [(1, true), (1, false), (77, true), (77, false)] {
        let c = simulate(Library::open(&path, options(&[], seed)).unwrap(), real);
        let rust = simulate(Twin::new(seed), real);
        let outputs = c.0.iter().filter(|e| !e.input).count();
        assert!(outputs > 100 && c.0.len() > outputs, "{outputs} of {} events", c.0.len());
        assert!(c.0 == rust.0, "seed {seed}, reading {real}: the events differ");
        assert!(c.1 == rust.1, "seed {seed}, reading {real}: the voltages differ");
    }
}

#[test]
fn engines_of_one_library_do_not_disturb_each_other() {
    let path = library("pair", &[]);
    let open = |seed| Library::open(&path, options(&[], seed)).unwrap();
    let changes = |seeds: &[u64]| {
        let mut s = Setup::new(Circuit::new(""));
        s.settings.record = true;
        for (k, &seed) in seeds.iter().enumerate() {
            let e = s.engine(&format!("e{k}"), open(seed)).unwrap();
            s.tie(e, "run", Value::Logic(Logic::L1)).unwrap();
            s.tie(e, "x", Value::Real(1.0)).unwrap();
        }
        let mut sim = build(s).unwrap();
        // Twice, to see that starting again gives a fresh engine.
        let mut runs = [0, 1].map(|_| {
            sim.run(&spec(1e-9, 50e-9), |_, _| {}).unwrap();
            sim.events().iter().map(|e| (e.tick, e.change)).collect::<Vec<_>>()
        });
        assert!(runs[0].len() > 20 && runs[0] == runs[1]);
        std::mem::take(&mut runs[0])
    };
    let (alone, other, mut both) = (changes(&[5]), changes(&[9]), changes(&[5, 9]));
    assert_ne!(alone, other);
    let mut expected = [alone, other].concat();
    let key = |e: &(Tick, Change)| (e.0, e.1.id, format!("{}", e.1.value));
    expected.sort_by_key(key);
    both.sort_by_key(key);
    assert_eq!(both, expected);
}

#[test]
fn an_engine_learns_which_of_its_outputs_matter() {
    let path = library("quiet", &[]);
    let of = |args: &[&str], id: u32| {
        let (events, _) = simulate(Library::open(&path, options(args, 1)).unwrap(), true);
        events.iter().filter(|e| e.change.id == id).copied().collect::<Vec<_>>()
    };
    // `code[3]` and `y` are connected, `busy` is not.
    assert!(of(&[], BUSY).len() > 20 && of(&["quiet=1"], BUSY).is_empty());
    for id in [CODE, Y] {
        assert!(of(&[], id).len() > 3 && of(&[], id) == of(&["quiet=1"], id));
    }
}

#[test]
fn an_engine_can_look_up_node_voltages_by_itself() {
    let path = library("probes", &["-DPROBES"]);
    let mut c = exact("");
    let input = c.node("in");
    voltage(&mut c, "vin", input, sine(0.5, 0.5, 11.3e6));
    let setup = |node: &str| {
        let mut s = Setup::new(c.clone());
        s.settings.record = true;
        let e = s.engine("dut", Library::open(&path, options(&[node], 3)).unwrap()).unwrap();
        s.tie(e, "run", Value::Logic(Logic::L1)).unwrap();
        s.tie(e, "x", Value::Real(0.0)).unwrap();
        build(s).unwrap()
    };
    let mut sim = setup("node=in");
    sim.run(&spec(1e-9, 100e-9), |_, _| {}).unwrap();
    let mut n = 0;
    for e in sim.events().iter().filter(|e| e.change.id == Y) {
        let Value::Real(got) = e.change.value else { panic!() };
        let want = 0.5 + 0.5 * (TAU * 11.3e6 * seconds(e.tick)).sin();
        assert!((got - want).abs() < 1e-12, "{got} at {}, not {want}", e.tick);
        n += 1;
    }
    assert!(n > 95, "read {n} times");

    let e = setup("node=out").run(&spec(1e-9, 100e-9), |_, _| {}).unwrap_err().to_string();
    assert_eq!(e, "dut asks for the voltage of 'out', which is not a node");
}

/// An engine that runs freely, without a circuit to speak of.
fn alone(path: &Path, o: LibraryOptions) -> Result<Cosim, Error> {
    let mut s = Setup::new(Circuit::new(""));
    let e = s.engine("dut", Library::open(path, o)?)?;
    s.tie(e, "run", Value::Logic(Logic::L1))?;
    s.tie(e, "x", Value::Real(1.0))?;
    build(s)
}

#[test]
fn failures_are_explained_in_the_words_of_the_engine() {
    let path = library("failing", &[]);
    let quiet = |fail: &str| LibraryOptions { log: Some(Rc::new(|_, _| {})), ..options(&[fail], 1) };
    let Err(e) = Library::open(&path, quiet("fail=create")) else { panic!("it was created") };
    assert!(e.to_string().ends_with("the engine could not be created: the model is in a bad mood"), "{e}");

    let run = |fail: &str| alone(&path, quiet(fail)).unwrap().run(&spec(1e-9, 50e-9), |_, _| {}).unwrap_err();
    let e = run("fail=tick");
    let Error::Engine { engine, time, source } = &e else { panic!("{e}") };
    assert_eq!((engine.as_str(), source.to_string().as_str()), ("dut", "tick 5 went wrong"));
    // That tick comes after five periods of 1.000 to 1.007 ns, in the course of
    // the analog step that began at this time.
    assert!((4_000_000..=5_035_000).contains(time), "{time}");
    assert!(run("fail=logic").to_string().ends_with("to 9, which is no logic value"));
    assert!(run("fail=null").to_string().ends_with("changes, but not which"));
}

#[test]
fn a_model_can_end_the_simulation() {
    let path = library("ending", &[]);
    let messages = Rc::new(RefCell::new(Vec::new()));
    let to = messages.clone();
    let log: LogSink = Rc::new(move |s, m| to.borrow_mut().push((s, m.to_string())));
    let mut sim = alone(&path, LibraryOptions { log: Some(log), ..options(&["stop=7"], 1) }).unwrap();
    let mut last = 0.0;
    sim.run(&spec(1e-9, 50e-9), |t, _| last = t).unwrap();
    let (who, when) = sim.ended_by().expect("the model ends it");
    assert_eq!(who, "dut");
    assert!((7_000_000..7_050_000).contains(&when), "{when}");
    assert_eq!(last, seconds(when));
    assert_eq!(*messages.borrow(), [(Severity::Info, "7 ticks".to_string())]);
}

#[test]
fn libraries_that_do_not_fit_are_refused() {
    let refused = |path: &Path, why: &str| {
        let Err(e) = Library::open(path, LibraryOptions::default()) else { panic!("{path:?} was accepted") };
        let e = e.to_string();
        assert!(e.contains(why) && e.contains(path.file_name().unwrap().to_str().unwrap()), "{e}");
    };
    refused(Path::new("no/such/library.so"), "No such file");
    refused(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/engine.c")), "");
    refused(&library("nameless", &["-DENTRY=something_else"]), "not a co-simulation library");
    refused(&library("future", &["-DVERSION=2"]), "uses version 2 of the interface, not 1");
    refused(&library("incomplete", &["-DINCOMPLETE"]), "lacks 'advance'");
}

#[test]
fn a_saved_state_continues_where_it_was() {
    let path = library("saved", &[]);
    let open = || Library::open(&path, options(&[], 12)).unwrap();
    let inputs = [Change::logic(RUN, true), Change::real(X, 1.0)];
    let next = |e: &mut Library, from: Tick, to: Tick| {
        let mut all = Vec::new();
        let mut t = from;
        while t < to {
            let mut out = Vec::new();
            t = e.advance(to, &mut out).unwrap().tick;
            if !out.is_empty() {
                all.push((t, out));
                e.exchange(t, &[], &mut Vec::new()).unwrap();
            }
        }
        all
    };
    let (mut a, mut b) = (open(), open());
    for e in [&mut a, &mut b] {
        e.start(&inputs, &mut Vec::new()).unwrap();
    }
    next(&mut a, 0, 20_000_000);
    let mut state = Vec::new();
    a.save(&mut state).unwrap();
    b.restore(&mut state.as_slice()).unwrap();
    let (a, b) = (next(&mut a, 20_000_000, 60_000_000), next(&mut b, 20_000_000, 60_000_000));
    assert!(a.len() > 10 && a == b);
    let e = open().restore(&mut &state[1..]).unwrap_err();
    assert_eq!(e.to_string(), "this is not a state of this model");
}

#[test]
fn the_header_and_the_loader_describe_the_same_layout() {
    let mut code = String::from("#include \"sumac_cosim.h\"\n");
    code += "#ifdef __cplusplus\n#define _Static_assert static_assert\n#endif\n";
    let mut check = |c: String, rust: usize| code += &format!("_Static_assert({c} == {rust}, \"{c}\");\n");
    macro_rules! same {
        ($c:literal, $rust:ty, $($field:ident)*) => {
            check(format!("sizeof({})", $c), size_of::<$rust>());
            $(check(format!("offsetof({}, {})", $c, stringify!($field)), std::mem::offset_of!($rust, $field));)*
        };
    }
    same!("fc_port", ffi::Port, name dir kind width phase);
    same!("fc_change", ffi::Change, id logic real);
    same!("fc_result", ffi::Result, tick next_event n_changes changes);
    same!("fc_host", ffi::Host, struct_size ctx log probe_open probe_read);
    same!("fc_config", ffi::Config, struct_size argc argv seed);
    same!("fc_engine_vtbl", ffi::EngineVtbl, abi_version struct_size caps reserved create destroy ports precision start
        advance exchange last_error finish watch save restore);
    for (c, rust) in [
        ("FC_ABI_VERSION", ffi::ABI_VERSION as i64),
        ("FC_OK", ffi::OK.into()),
        ("FC_FINISHED", ffi::FINISHED.into()),
        ("FC_EUNSUPPORTED", ffi::EUNSUPPORTED.into()),
        ("FC_EMODEL", ffi::EMODEL.into()),
        ("FC_EUSAGE", ffi::EUSAGE.into()),
        ("FC_IN", ffi::IN.into()),
        ("FC_OUT", ffi::OUT.into()),
        ("FC_INOUT", ffi::INOUT.into()),
        ("FC_LOGIC", ffi::LOGIC.into()),
        ("FC_REAL", ffi::REAL.into()),
        ("FC_L0", Logic::L0 as i64),
        ("FC_L1", Logic::L1 as i64),
        ("FC_Z", Logic::Z as i64),
        ("FC_X", Logic::X as i64),
        ("FC_CAP_LOOKAHEAD", ffi::CAP_LOOKAHEAD.into()),
        ("FC_CAP_RESETTABLE", ffi::CAP_RESETTABLE.into()),
        ("FC_CAP_FOUR_STATE", ffi::CAP_FOUR_STATE.into()),
        ("FC_CAP_PROBES", ffi::CAP_PROBES.into()),
        ("FC_INFO", ffi::INFO.into()),
        ("FC_WARNING", ffi::WARNING.into()),
        ("FC_ERROR", ffi::ERROR.into()),
    ] {
        code += &format!("_Static_assert({c} == {rust}, \"{c}\");\n");
    }
    code += &format!("_Static_assert(FC_NEVER == {NEVER}u, \"FC_NEVER\");\n");
    let file = Path::new(env!("CARGO_TARGET_TMPDIR")).join("layout.c");
    std::fs::write(&file, code).unwrap();
    let check = |language: [&str; 3]| succeed(compiler().args(language).arg("-fsyntax-only").arg(&file));
    check(["-x", "c", "-std=c11"]);
    // On Linux C++ is often a package of its own, and only this line needs it.
    let empty = Path::new(env!("CARGO_TARGET_TMPDIR")).join("empty.cpp");
    std::fs::write(&empty, "").unwrap();
    if compiler().args(["-x", "c++", "-fsyntax-only"]).arg(&empty).output().unwrap().status.success() {
        check(["-x", "c++", "-std=c++11"]);
    } else {
        println!("in part the_header_and_the_loader_describe_the_same_layout: the C compiler cannot compile C++");
    }
}
