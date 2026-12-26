/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The state at time 0: circuit and engines have to agree on it, and engines must
//! not mistake the search for it for signal edges.

mod common;
use common::*;
use sumac_circuit::{Circuit, NodeId, Source, GROUND};
use sumac_cosim::*;
use sumac_engine::TranSpec;

/// An inverter from one node to another, with thresholds of 0.3 and 0.7 V.
fn inverter(s: &mut Setup, name: &str, from: NodeId, to: NodeId) -> Log {
    let model = Inverter::default();
    let log = model.log.clone();
    let e = s.engine(name, Native::new(model)).unwrap();
    s.input(e, "a", A2d::volts(from, 0.3, 0.7)).unwrap();
    s.output(e, "q", D2a::volts(to, 0.0, 1.0).resistance(1e3)).unwrap();
    log
}

#[test]
fn a_loop_without_a_consistent_state_is_refused() {
    let mut c = Circuit::new("");
    let a = c.node("a");
    capacitor(&mut c, "c", a, GROUND, 1e-13);
    let mut s = Setup::new(c);
    inverter(&mut s, "inv", a, a);
    let e = build(s).unwrap().run(&spec(1e-9, 10e-9), |_, _| panic!("there is no result")).unwrap_err();
    assert_eq!(e, Error::NoInitialState { turns: 21, signals: vec!["inv.a".into(), "inv.q".into()] });
    let e = e.to_string();
    assert!(e.starts_with("no consistent state at time 0: after 21 turns") && e.contains("inv.a, inv.q"), "{e}");
}

#[test]
fn the_same_loop_runs_from_a_given_voltage() {
    let mut c = exact("");
    let a = c.node("a");
    capacitor(&mut c, "c", a, GROUND, 1e-13);
    c.ics.push((a, 0.5));
    let mut s = Setup::new(c);
    let log = inverter(&mut s, "inv", a, a);
    let mut sim = build(s).unwrap();
    let mut first = None;
    // The solver begins with a step whose error it does not control: make it small.
    sim.run(&TranSpec { uic: true, ..spec(1e-12, 5e-9) }, |_, x| {
        first.get_or_insert(x[a as usize]);
    })
    .unwrap();
    assert!((first.unwrap() - 0.5).abs() < 1e-12, "{first:?}");
    // The input starts as 0, so the output is 1 and charges the capacitor from
    // 0.5 V towards 1 V with a time constant of 100 ps. It gets to 0.7 V after:
    let want = 1e3 * 1e-13 * (0.5f64 / 0.3).ln();
    let log = log.borrow();
    assert_eq!(log[0], (0, Logic::L0));
    assert_eq!(log[1].1, Logic::L1);
    assert!((seconds(log[1].0) - want).abs() < 30e-15, "{} instead of {want}", log[1].0);
    assert!(log.len() > 20, "it oscillates");
}

/// Its output toggles at every rising edge of `a`.
#[derive(Clone, Default)]
struct Toggle;

impl Model for Toggle {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("a", 1), Port::output("q", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        if pins.rose(0) {
            pins.set(1, !pins.high(1));
        }
    }
}

#[test]
fn the_search_does_not_clock_a_flip_flop() {
    let run = |resettable: bool| {
        let mut c = Circuit::new("");
        let (a, b, q) = (c.node("a"), c.node("b"), c.node("q"));
        resistor(&mut c, "r", a, GROUND, 1e3);
        let mut s = Setup::new(c);
        // The clock is 1 at time 0, which the first guess does not know.
        inverter(&mut s, "inv", a, b);
        let flop = Claiming::new(Native::new(Toggle), |i| i.resettable = resettable);
        let e = s.engine("flop", flop).unwrap();
        s.input(e, "a", A2d::volts(b, 0.3, 0.7)).unwrap();
        s.output(e, "q", D2a::volts(q, 0.0, 1.0)).unwrap();
        let mut sim = build(s).unwrap();
        sim.run(&spec(1e-9, 10e-9), |_, x| assert!((x[b as usize] - 1.0).abs() < 1e-6)).unwrap();
        (sim.value(e, "q").unwrap(), sim.warnings().join("\n"))
    };
    assert_eq!(run(true), (Value::Logic(Logic::L0), String::new()));
    // An engine that cannot start again has seen an edge. At least it is said.
    let (q, warnings) = run(false);
    assert_eq!(q, Value::Logic(Logic::L1));
    assert!(warnings.starts_with("flop cannot be started again, so it has seen the search"), "{warnings}");
}

/// With `uic` nobody computes an operating point, and nodes without an initial
/// condition count as 0 V. A supply is at its voltage all the same. Digital inputs
/// used to see it come up 1 fs after the start, and a clock that rests at 1 did
/// its work once too often.
#[test]
fn sources_do_not_switch_on_when_the_operating_point_is_left_out() {
    for uic in [false, true] {
        for stop in [10e-9, 8.0] {
            let mut c = Circuit::new("");
            let (vdd, high, driven, slow) = (c.node("vdd"), c.node("high"), c.node("driven"), c.node("slow"));
            voltage(&mut c, "v", vdd, Source::dc(1.0));
            resistor(&mut c, "r1", vdd, high, 1e3);
            // This one does start at 0 V, and gets to 1 V later.
            resistor(&mut c, "r2", vdd, slow, 1e3);
            capacitor(&mut c, "c2", slow, GROUND, 1e-3 * 0.1 * stop);
            let mut s = Setup::new(c);
            s.settings.record = true;
            let one = s.engine("one", Native::new(Script::logic(&[(0, Logic::L1)]))).unwrap();
            s.output(one, "q", D2a::volts(driven, 0.0, 1.0)).unwrap();
            // Each of these is the clock of a flip-flop.
            let mut inputs = Vec::new();
            for (name, node) in [("high", high), ("driven", driven), ("slow", slow)] {
                let e = s.engine(name, Native::new(Toggle)).unwrap();
                s.input(e, "a", A2d::ratio(node, Rails::nodes(GROUND, vdd), 0.3, 0.7)).unwrap();
                s.watch(e, "q").unwrap();
                inputs.push(e);
            }
            let mut sim = build(s).unwrap();
            sim.run(&TranSpec { uic, ..spec(0.02 * stop, stop) }, |_, _| {}).unwrap();
            let q: Vec<Value> = inputs.iter().map(|&e| sim.value(e, "q").unwrap()).collect();
            let want = [false, false, uic].map(|v| Value::Logic(v.into()));
            assert_eq!(q, want, "uic: {uic}, stop {stop}; {:?}", sim.events());
        }
    }
}

/// An inverter whose output comes back to its input after 1 ns, without anything
/// analog that remembers a state. There is none at time 0 on which all agree. With
/// `uic` it starts from any.
#[test]
fn an_oscillator_without_memory_starts_if_the_operating_point_is_left_out() {
    let run = |uic: bool| {
        let mut c = exact("");
        let a = c.node("a");
        resistor(&mut c, "r", a, GROUND, 1e6);
        let mut s = Setup::new(c);
        let model = Inverter::default();
        let log = model.log.clone();
        let e = s.engine("inv", Native::new(model)).unwrap();
        s.input(e, "a", A2d::volts(a, 0.3, 0.7)).unwrap();
        let output = D2a::volts(a, 0.0, 1.0).resistance(0.0).edges(1e-10, 1e-10).delay(1e-9);
        s.output(e, "q", output).unwrap();
        build(s).unwrap().run(&TranSpec { uic, ..spec(1e-10, 50e-9) }, |_, _| {}).map(|_| log.take())
    };
    let e = run(false).unwrap_err();
    assert!(matches!(&e, Error::NoInitialState { signals, .. } if signals.contains(&"inv.a".to_string())), "{e}");
    let log = run(true).unwrap();
    // 1 ns and 70 % of an edge from one change to the next.
    assert_eq!(log.len(), 1 + 46);
    for w in log[1..].windows(2) {
        let gap = w[1].0 - w[0].0;
        assert!((1_070_000..=1_070_010).contains(&gap), "{gap} fs from {} on", w[0].0);
        assert_ne!(w[0].1, w[1].1);
    }
}

#[test]
fn the_search_is_no_race() {
    // At time 0 both inputs of a flip-flop go from the first guess to 1, but the engine
    // is started with that. Later clock and data do change together.
    let mut c = Circuit::new("");
    let n = c.node("n");
    voltage(&mut c, "v", n, points(&[(0.0, 1.0), (5e-9, 1.0), (6e-9, 0.0)]));
    let mut s = Setup::new(c);
    let e = s.engine("pair", Native::new(Pair)).unwrap();
    s.input(e, "d", A2d::volts(n, 0.4, 0.6)).unwrap();
    s.input(e, "clk", A2d::volts(n, 0.4, 0.6)).unwrap();
    let mut sim = build(s).unwrap();
    for stop in [4e-9, 10e-9, 10e-9, 4e-9] {
        sim.run(&spec(1e-9, stop), |_, _| {}).unwrap();
        let races = (stop > 5e-9) as usize;
        assert_eq!((sim.counters().races, sim.warnings().len()), (races as u64, races), "{:?}", sim.warnings());
    }
}

/// Two inputs in different phases.
#[derive(Clone)]
struct Pair;

impl Model for Pair {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("d", 1), Port::input("clk", 1).phase(1)]
    }
    fn act(&mut self, _: &mut Pins) {}
}

/// Its output becomes 1 with the input and stays 1.
#[derive(Clone, Default)]
struct Latch;

impl Model for Latch {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("a", 1), Port::output("q", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        if pins.high(0) {
            pins.set(1, true);
        }
    }
}

#[test]
fn nothing_remains_of_a_wrong_first_guess() {
    let mut c = Circuit::new("");
    let (a, q) = (c.node("a"), c.node("q"));
    resistor(&mut c, "r", a, GROUND, 1e3);
    let mut s = Setup::new(c);
    let e = s.engine("latch", Native::new(Latch)).unwrap();
    s.input(e, "a", A2d::volts(a, 0.3, 0.7).initial(Logic::L1)).unwrap();
    s.output(e, "q", D2a::volts(q, 0.0, 1.0)).unwrap();
    let mut sim = build(s).unwrap();
    sim.run(&spec(1e-9, 10e-9), |_, x| assert!(x[q as usize].abs() < 1e-9)).unwrap();
    assert_eq!(sim.value(e, "q").unwrap(), Value::Logic(Logic::L0));
    assert_eq!(sim.warnings(), [""; 0]);
}

/// The user of a co-simulation has no other way to hear that nothing holds a node.
#[test]
fn a_node_that_nothing_holds_is_a_warning_here_too() {
    let mut c = Circuit::new("");
    let (a, b) = (c.node("a"), c.node("b"));
    voltage(&mut c, "v", a, points(&[(0.0, 0.0), (1e-9, 1.0)]));
    resistor(&mut c, "r", a, GROUND, 1e3);
    capacitor(&mut c, "c", a, b, 1e-13);
    let mut sim = build(Setup::new(c)).unwrap();
    for _ in 0..2 {
        sim.run(&spec(1e-9, 2e-9), |_, _| ()).unwrap();
        let said = sim.warnings();
        assert!(said.len() == 1 && said[0].starts_with("no direct current reaches v(b), and nothing but gates or a"), "{said:?}");
    }
}

/// Toggles at every falling edge of `a`.
#[derive(Clone, Default)]
struct Stage;

impl Model for Stage {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("a", 1), Port::output("q", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        if pins.fell(0) {
            pins.set(1, !pins.high(1));
        }
    }
}

#[test]
fn a_ripple_counter_starts_at_zero() {
    // Every stage that is put right gives the next one another edge.
    let mut c = Circuit::new("");
    let nodes: Vec<_> = (0..=8).map(|k| c.node(&format!("n{k}"))).collect();
    voltage(&mut c, "v", nodes[0], points(&[(0.0, 0.0), (10e-9, 0.0), (11e-9, 1.0), (20e-9, 1.0), (21e-9, 0.0)]));
    let mut s = Setup::new(c);
    for k in 0..8 {
        let e = s.engine(&format!("stage{k}"), Native::new(Stage)).unwrap();
        // The wrong first guess clocks all stages.
        s.input(e, "a", A2d::volts(nodes[k], 0.3, 0.7).initial(Logic::L1)).unwrap();
        s.output(e, "q", D2a::volts(nodes[k + 1], 0.0, 1.0)).unwrap();
    }
    let mut sim = build(s).unwrap();
    let mut states = Vec::new();
    sim.run(&spec(1e-9, 40e-9), |_, x| states.push(nodes.iter().map(|&n| x[n as usize]).collect::<Vec<_>>())).unwrap();
    assert!(states[0].iter().all(|v| v.abs() < 1e-9), "{:?}", states[0]);
    assert_eq!(sim.warnings(), [""; 0]);
    // The first falling edge makes the count 1.
    let last = states.last().unwrap();
    assert!((last[1] - 1.0).abs() < 1e-6 && last[2..].iter().all(|v| v.abs() < 1e-6), "{last:?}");
}

/// Starts at 1 and toggles at every rising edge of `a`.
#[derive(Clone, Default)]
struct DownStage;

impl Model for DownStage {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("a", 1), Port::output("q", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        if pins.first() || pins.rose(0) {
            pins.set(1, !pins.high(1));
        }
    }
}

#[test]
fn the_order_of_engines_does_not_matter_to_a_counter() {
    // Wired directly. The last stage comes first, so that every stage that is put
    // right disturbs one that has just been started.
    let mut s = Setup::new(Circuit::new(""));
    let stages: Vec<_> = (0..150).map(|k| s.engine(&format!("s{k}"), Native::new(DownStage)).unwrap()).collect();
    let clock = Script::logic(&[(0, Logic::L0), (1_000_000, Logic::L1)]);
    let clock = s.engine("clock", Native::new(clock)).unwrap();
    for (&to, &from) in stages.iter().zip(stages[1..].iter().chain([&clock])) {
        s.wire((from, "q"), (to, "a"), None).unwrap();
    }
    s.watch(stages[0], "q").unwrap();
    let mut sim = build(s).unwrap();
    let zeros = |sim: &Cosim| {
        let is_zero = |e: &&EngineId| sim.value(**e, "q").unwrap() == Value::Logic(Logic::L0);
        stages.iter().filter(is_zero).copied().collect::<Vec<_>>()
    };
    sim.start(&spec(1e-9, 10e-9)).unwrap();
    assert_eq!((zeros(&sim).len(), sim.warnings()), (0, &[][..]));
    while sim.step(|_, _| {}).unwrap() {}
    assert_eq!(zeros(&sim), [stages[149]], "one edge of the clock reaches the first stage only");
}

/// Ends the simulation if its input is 0, as a test bench does when it finds
/// something wrong.
#[derive(Clone, Default)]
struct Guard;

impl Model for Guard {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("ok", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        if !pins.high(0) {
            pins.finish();
        }
    }
}

#[test]
fn a_wrong_first_guess_does_not_end_the_simulation() {
    let mut c = Circuit::new("");
    let n = c.node("n");
    voltage(&mut c, "v", n, points(&[(0.0, 1.0), (5e-9, 1.0), (6e-9, 0.0)]));
    let mut s = Setup::new(c);
    let e = s.engine("guard", Native::new(Guard)).unwrap();
    s.input(e, "ok", A2d::volts(n, 0.4, 0.6)).unwrap();
    let mut sim = build(s).unwrap();
    for _ in 0..2 {
        let mut end = 0.0;
        sim.run(&spec(1e-9, 10e-9), |t, _| end = t).unwrap();
        assert!((end - 5.6e-9).abs() < 1e-13, "it ended at {end}");
        assert_eq!(sim.ended_by().map(|e| e.0), Some("guard"));
    }
}

/// Starts with the opposite of its input and never changes.
#[derive(Clone, Default)]
struct Stubborn;

impl Model for Stubborn {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("a", 1), Port::output("q", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        if pins.first() {
            pins.set(1, !pins.high(0));
        }
    }
}

#[test]
fn an_engine_that_never_agrees_with_its_own_start_is_reported() {
    let mut c = Circuit::new("");
    let a = c.node("a");
    let mut s = Setup::new({
        resistor(&mut c, "r", a, GROUND, 1e6);
        c
    });
    let e = s.engine("odd", Native::new(Stubborn)).unwrap();
    s.input(e, "a", A2d::volts(a, 0.3, 0.7)).unwrap();
    s.output(e, "q", D2a::volts(a, 0.0, 1.0)).unwrap();
    let mut sim = build(s).unwrap();
    sim.run(&spec(1e-9, 5e-9), |_, _| {}).unwrap();
    assert!(sim.warnings()[0].starts_with("odd gives other outputs whenever it is started"), "{:?}", sim.warnings());
}

/// `y` is the voltage of node `m`, looked up without an input for it.
struct Reader {
    info: EngineInfo,
    probes: std::rc::Rc<Probes>,
    seen: Vec<f64>,
}

impl CosimEngine for Reader {
    fn info(&self) -> &EngineInfo {
        &self.info
    }
    fn start(&mut self, _: &[Change], out: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        let m = self.probes.open("m");
        // Unknown until the kernel has looked for the node, which is at once.
        let v = self.probes.read(m).unwrap_or(0.0);
        self.seen.push(v);
        out.push(Change::real(0, 0.5 * v + 1.0));
        Ok(Outcome::at(0, NEVER))
    }
    fn advance(&mut self, limit: Tick, _: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        Ok(Outcome::at(limit, NEVER))
    }
    fn exchange(&mut self, t: Tick, _: &[Change], _: &mut Vec<Change>) -> Result<Outcome, EngineError> {
        Ok(Outcome::at(t, NEVER))
    }
    fn reset(&mut self) -> Result<(), EngineError> {
        Ok(())
    }
    fn probes(&self) -> Option<std::rc::Rc<Probes>> {
        Some(self.probes.clone())
    }
}

#[test]
fn voltages_an_engine_looks_up_by_itself_take_part_in_the_search() {
    let mut c = Circuit::new("");
    let m = c.node("m");
    resistor(&mut c, "r", m, GROUND, 1e3);
    let mut s = Setup::new(c);
    let ports = vec![Port::real_output("y")];
    let info = EngineInfo { ports, precision: 1, lookahead: true, resettable: true, four_state: true };
    let probes = std::rc::Rc::new(Probes::default());
    let e = s.engine("reader", Reader { info, probes, seen: Vec::new() }).unwrap();
    // y = v / 2 + 1 and v = y / 2 give v = 2/3.
    s.output(e, "y", D2a::volts(m, 0.0, 1.0).resistance(1e3)).unwrap();
    let mut sim = build(s).unwrap();
    let mut last = 0.0;
    sim.run(&spec(1e-9, 5e-9), |_, x| last = x[m as usize]).unwrap();
    assert!((last - 2.0 / 3.0).abs() < 1.5e-3, "{last}");
    assert_eq!(sim.warnings(), [""; 0]);
}

#[test]
fn a_latch_takes_one_of_its_states() {
    // Two inverters in a ring, and four. If all change together, they never agree.
    for n in [2, 4, 14] {
        let mut c = Circuit::new("");
        let nodes: Vec<_> = (0..n).map(|k| c.node(&format!("n{k}"))).collect();
        resistor(&mut c, "r", nodes[0], GROUND, 1e9);
        let mut s = Setup::new(c);
        // Others only listen: that they have nothing to say does not mean that all agree.
        let mut logs = Vec::new();
        for (k, &node) in nodes.iter().enumerate() {
            let recorder = Recorder::default();
            logs.push(recorder.log.clone());
            let e = s.engine(&format!("ear{k}"), Native::new(recorder)).unwrap();
            s.input(e, "a", A2d::volts(node, 0.3, 0.7)).unwrap();
        }
        for k in 0..n {
            inverter(&mut s, &format!("inv{k}"), nodes[k], nodes[(k + 1) % n]);
        }
        let mut sim = build(s).unwrap();
        let mut last = Vec::new();
        sim.run(&spec(1e-9, 10e-9), |t, x| {
            let v: Vec<f64> = nodes.iter().map(|&n| x[n as usize]).collect();
            for k in 0..n {
                assert!((v[k] + v[(k + 1) % n] - 1.0).abs() < 1e-5, "{v:?} at {t}");
            }
            last = v;
        })
        .unwrap();
        for (log, v) in logs.iter().zip(last) {
            assert_eq!(*log.borrow(), [(0, (v > 0.5).into())]);
        }
        assert_eq!((sim.counters().crossings, sim.counters().edges), (0, 0));
        assert_eq!(sim.warnings(), [""; 0]);
    }
}

/// Its output is 1 if neither input is.
#[derive(Clone)]
struct Nor;

impl Model for Nor {
    fn ports(&self) -> Vec<Port> {
        vec![Port::input("a", 1), Port::input("b", 1), Port::output("q", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        let q = !pins.high(0) && !pins.high(1);
        pins.set(2, q);
    }
}

/// Two gates that answer each other at once.
#[test]
fn a_latch_of_two_engines_starts() {
    for (set, reset) in [(1.0, 0.0), (0.0, 1.0), (0.0, 0.0)] {
        for swapped in [false, true] {
            let mut c = Circuit::new("");
            let (a, b) = (c.node("set"), c.node("reset"));
            // What they are at the start, nothing, and a pulse at 10 and at 20 ns.
            let pulse = |first: f64, t: f64| {
                let edge = |t: f64, from: f64| [(t, from), (t + 1e-10, 1.0 - from)];
                let start = [(0.0, first), (5e-9, first), (5.1e-9, 0.0)];
                points(&[&start[..], &edge(t, 0.0), &edge(t + 1e-9, 1.0)].concat())
            };
            voltage(&mut c, "vs", a, pulse(set, 10e-9));
            voltage(&mut c, "vr", b, pulse(reset, 20e-9));
            let mut s = Setup::new(c);
            s.settings.record = true;
            let mut names = ["q", "n"];
            if swapped {
                names.reverse();
            }
            let mut gates = names.map(|name| s.engine(name, Native::new(Nor)).unwrap());
            if swapped {
                gates.reverse();
            }
            let [q, n] = gates;
            s.input(q, "a", A2d::volts(b, 0.3, 0.7)).unwrap();
            s.input(n, "a", A2d::volts(a, 0.3, 0.7)).unwrap();
            s.wire((q, "q"), (n, "b"), None).unwrap();
            s.wire((n, "q"), (q, "b"), None).unwrap();
            let mut sim = build(s).unwrap();
            let case = format!("set {set} reset {reset} swapped {swapped}");
            let spec = spec(1e-9, 30e-9);
            sim.start(&spec).unwrap_or_else(|e| panic!("{case}: {e}"));
            let high = |sim: &Cosim, e| sim.value(e, "q").unwrap() == Value::Logic(Logic::L1);
            let first = high(&sim, q);
            assert_eq!(high(&sim, n), !first, "{case}");
            if set != reset {
                assert_eq!(first, set == 1.0, "{case}");
            }
            assert_eq!(sim.warnings(), [""; 0], "{case}");
            while sim.step(|_, _| {}).unwrap() {}
            // It is set at 10 ns, unless it is already, and reset at 20 ns.
            let changes = sim.events().iter().filter(|e| e.engine == q && !e.input);
            let changes: Vec<_> = changes.map(|e| (e.tick / 1_000_000, e.change.value)).collect();
            let mut want = vec![(10, Value::Logic(Logic::L1)), (20, Value::Logic(Logic::L0))];
            if first {
                want.remove(0);
            }
            assert_eq!(changes, want, "{case}");
        }
    }
}

/// The first guess sets and resets a latch, and the search then takes back both at once.
/// Gates that always answer together would go round for ever.
#[test]
fn a_latch_let_go_by_the_search_takes_one_of_its_states() {
    let mut c = Circuit::new("");
    let (on, hold) = (c.node("on"), c.node("hold"));
    voltage(&mut c, "v", on, Source::dc(1.0));
    let mut s = Setup::new(c);
    inverter(&mut s, "inv", on, hold);
    let gates = ["q", "n"].map(|name| s.engine(name, Native::new(Nor)).unwrap());
    for (k, e) in gates.into_iter().enumerate() {
        s.input(e, "a", A2d::volts(hold, 0.3, 0.7)).unwrap();
        s.wire((gates[1 - k], "q"), (e, "b"), None).unwrap();
    }
    s.settings.record = true;
    let mut sim = build(s).unwrap();
    sim.run(&spec(1e-9, 10e-9), |_, x| assert!(x[hold as usize].abs() < 1e-6)).unwrap();
    let [q, n] = gates.map(|e| sim.value(e, "q").unwrap());
    assert_ne!(q, n);
    assert_eq!((sim.events().len(), sim.warnings().len()), (0, 0));
}

/// A gate that feeds itself has no state while its other input is 0. The first guess
/// says so, but at the operating point it is not.
#[test]
fn a_loop_that_is_switched_off_starts() {
    let run = |level: f64| {
        let mut c = Circuit::new("");
        let off = c.node("off");
        voltage(&mut c, "v", off, points(&[(0.0, level), (5e-9, level), (6e-9, 0.0)]));
        let mut s = Setup::new(c);
        let e = s.engine("ring", Native::new(Nor)).unwrap();
        s.input(e, "a", A2d::volts(off, 0.3, 0.7)).unwrap();
        s.wire((e, "q"), (e, "b"), None).unwrap();
        let mut sim = build(s).unwrap();
        let mut last = 0.0;
        let e = sim.run(&spec(1e-9, 10e-9), |t, _| last = t).unwrap_err();
        (last, e.to_string())
    };
    // It is refused only once the loop is closed.
    let (last, e) = run(1.0);
    assert!((last - 5.7e-9).abs() < 1e-12, "{last}: {e}");
    assert!(e.starts_with("engines connected without delay never settle at 5.70000") && e.ends_with("ring.q"), "{e}");
    let (last, e) = run(0.0);
    assert_eq!((last, e.as_str()), (0.0, "engines connected without delay never settle at 0; still changing: ring.q"));
}

#[test]
fn a_long_chain_settles() {
    let mut c = Circuit::new("");
    let nodes: Vec<_> = (0..=60).map(|k| c.node(&format!("n{k}"))).collect();
    resistor(&mut c, "r", nodes[0], GROUND, 1e3);
    let mut s = Setup::new(c);
    // Against the direction of the signal, so that no turn settles more than one.
    let logs: Vec<_> = (0..60).rev().map(|k| inverter(&mut s, &format!("inv{k}"), nodes[k], nodes[k + 1])).collect();
    let mut sim = build(s).unwrap();
    // The output of every other inverter is 1, and nothing ever happens.
    sim.run(&spec(1e-9, 10e-9), |t, x| {
        for (k, &n) in nodes.iter().enumerate() {
            let want = (k % 2) as f64;
            assert!((x[n as usize] - want).abs() < 1e-6, "n{k} is {} at {t}", x[n as usize]);
        }
    })
    .unwrap();
    assert_eq!((sim.counters().crossings, sim.counters().edges), (0, 0));
    for log in logs {
        assert_eq!(log.borrow().len(), 1, "every inverter is called once, for time 0");
    }
}

/// `y = gain x + 1`
#[derive(Clone)]
struct Amplifier {
    gain: f64,
}

impl Model for Amplifier {
    fn ports(&self) -> Vec<Port> {
        vec![Port::real_input("x"), Port::real_output("y")]
    }
    fn act(&mut self, pins: &mut Pins) {
        pins.set_real(1, self.gain * pins.real(0) + 1.0);
    }
}

#[test]
fn a_loop_through_real_numbers_converges_if_its_gain_is_below_one() {
    let run = |gain: f64| {
        let mut c = Circuit::new("");
        let m = c.node("m");
        resistor(&mut c, "r", m, GROUND, 1e3);
        let mut s = Setup::new(c);
        let e = s.engine("amp", Native::new(Amplifier { gain })).unwrap();
        s.real_input(e, "x", m, GROUND).unwrap();
        // Half of the output arrives at the input.
        s.output(e, "y", D2a::volts(m, 0.0, 1.0).resistance(1e3)).unwrap();
        let mut sim = build(s).unwrap();
        let mut last = 0.0;
        sim.run(&spec(1e-9, 10e-9), |_, x| last = x[m as usize]).map(|_| last)
    };
    for gain in [0.5, -1.5, 1.8] {
        let want = 0.5 / (1.0 - 0.5 * gain);
        // What the solver may be wrong by, enlarged by the loop.
        let allowed = (1e-3 * want + 1e-6) / (1.0 - 0.5 * f64::abs(gain));
        let got = run(gain).unwrap();
        assert!((got - want).abs() < allowed, "gain {gain}: {got}, not {want}");
    }
    let e = run(3.0).unwrap_err();
    assert!(matches!(&e, Error::NoInitialState { signals, .. } if signals.contains(&"amp.x".to_string())), "{e}");
}

#[test]
fn a_simulation_cannot_last_longer_than_femtoseconds_can_be_told_apart() {
    let mut s = Setup::new(Circuit::new(""));
    let e = s.engine("inv", Native::new(Inverter::default())).unwrap();
    s.tie(e, "a", Value::Logic(Logic::L0)).unwrap();
    let e = build(s).unwrap().run(&spec(1.0, 9.0), |_, _| {}).unwrap_err();
    assert_eq!(e.to_string(), "a co-simulation can last up to 8000 ms, not 9 s");
}
