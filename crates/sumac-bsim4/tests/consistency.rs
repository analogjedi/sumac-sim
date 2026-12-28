/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The checks every device model must pass, on all transistors of the
//! reference tables: SKY130 cards and cards that exercise the other options.

mod support;
use sumac_device::testing::{check_batch, check_bend, eval_all, Checks};
use sumac_device::{EvalCx, Limiting};
use support::*;

/// Place of an inner node among the nodes of the transistor, if it has this one.
fn inner_node(r: &Rebuilt, name: &str) -> Option<usize> {
    let t = r.batch().topology();
    (4..t.n_local).find(|&k| r.system.name(t.index[k]) == format!("m0#{name}"))
}

/// Move points `by` that much away from the places where the slope of a charge jumps, if
/// they are closer than a fifth of it.
///
/// At zero drain voltage source and drain exchange their roles, and BSIM4 is not
/// symmetric there. At zero junction voltage the capacitance jumps if the given
/// perimeter is shorter than the gate edge.
fn step_off_the_kinks(table: &Table, r: &Rebuilt, x: &mut [f64], by: f64) {
    let t = r.batch().topology();
    let terminal = terminals(r);
    let last = |n: usize| terminal.iter().rposition(|&k| k == n).unwrap();
    let (drain, source) = (last(0), last(2));
    let no_perimeter = |name: &str| table.instance.iter().any(|(n, v)| n == name && *v == 0.0);
    for unknowns in t.index.chunks(t.n_local) {
        let mut shift = |a: usize, b: usize, by: f64| {
            if (x[unknowns[a] as usize] - x[unknowns[b] as usize]).abs() < 0.2 * by.abs() {
                for (k, _) in terminal.iter().enumerate().filter(|(_, &n)| n == terminal[a]) {
                    x[unknowns[k] as usize] += by;
                }
            }
        };
        shift(drain, source, by);
        for (_, end) in [("ps", source), ("pd", drain)].into_iter().filter(|end| no_perimeter(end.0)) {
            shift(3, end, -by);
        }
    }
}

#[test]
fn derivatives_conservation_and_determinism() {
    let mut problems = Vec::new();
    for t in read("sky130").iter().chain(&read("options")).filter(|t| t.kind == "dc") {
        let r = Rebuilt::new(t);
        let mut x = r.solution(t);
        step_off_the_kinks(t, &r, &mut x, 1e-3);
        if let Err(e) = check_batch(r.batch(), &x, 1e-12, &Checks::default()) {
            problems.push(format!("{}: {e}", t.title()));
        }
    }
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
}

/// Where the drain passes the voltage of the source, the two change places, and BSIM4 counts
/// its voltages from the other one. The charges meet there, but their slopes do not: this is
/// the step in the supply current of an inverter whose output comes back through the rail.
/// Each side has to come with its own slope right up to 0 V. A difference across 0 V would
/// hide the kink, and `derivatives_conservation_and_determinism` stays 1 mV away from it.
#[test]
fn charges_have_a_slope_on_either_side_of_zero_drain_voltage() {
    // Volts. Far below what bends the charges, and far enough above the rounding of 1.8 V.
    const STEP: f64 = 1e-6;
    // Of the largest capacitance of the transistor. Rounding and the third derivative leave 3e-8.
    const TOLERANCE: f64 = 1e-6;
    let (mut checked, mut kinks, mut problems) = (0, 0, Vec::new());
    for mut t in read("sky130").into_iter().chain(read("options")).filter(|t| t.kind == "dc") {
        t.rows.truncate(1);
        let r = Rebuilt::new(&t);
        let (b, of_terminal) = (r.batch(), terminals(&r));
        let index = &b.topology().index;
        let last = |n: usize| index[of_terminal.iter().rposition(|&k| k == n).unwrap()] as usize;
        let (drain, source) = (last(0), last(2));
        let sign = if t.card.kind == sumac_circuit::ModelKind::Nmos { 1.0 } else { -1.0 };
        for gate in [0.4, 1.8] {
            // The body is 0.1 V away, because a junction without a perimeter has a kink at 0 V.
            let measure = |offset: f64| {
                let mut x = vec![0.0; r.system.len()];
                for (&u, &n) in index.iter().zip(&of_terminal) {
                    x[u as usize] = sign * [1.8, 1.8 + gate, 1.8, 1.7][n];
                }
                x[drain] += offset;
                let e = evaluate(b, &x);
                let mut q = vec![0.0; x.len()];
                for (k, &u) in index.iter().enumerate() {
                    q[u as usize] += e.q[b.topology().residual_layout().at(0, k)];
                }
                let c = matrices(b, &e, x.len()).1;
                (q, c.iter().map(|row| row[drain]).collect::<Vec<f64>>(), c)
            };
            let (at_zero, _, all) = measure(0.0);
            let scale = all.iter().flatten().fold(0.0, |m: f64, c| m.max(c.abs()));
            let [below, above] = [-STEP, STEP].map(|h| {
                let (near, far) = (measure(h).0, measure(2.0 * h).0);
                // So close to 0 V that the slope has no room to change on the way.
                let slope = measure(1e-3 * h).1;
                for (u, &slope) in slope.iter().enumerate() {
                    let limit = (4.0 * (near[u] - at_zero[u]) - (far[u] - at_zero[u])) / (2.0 * h);
                    if (limit - slope).abs() > TOLERANCE * scale {
                        let (title, node) = (t.title(), r.system.name(u as u32));
                        problems.push(format!("{title}, gate {gate}, {node} from {h:e} V: {limit:e} F, not {slope:e} F"));
                    }
                }
                slope
            });
            checked += 1;
            kinks += usize::from((above[source] - below[source]).abs() > 1e-3 * scale);
        }
    }
    println!("{kinks} kinks in {checked}");
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
    // Without a single kink this test would look at the wrong place.
    assert!(checked > 100 && 2 * kinks > checked, "{kinks} kinks in {checked} cases");
}

/// The engine leaves out the capacitances that a transistor says it never has.
#[test]
fn what_never_stores_has_no_capacitance() {
    let mut random = Random(0x2545_f491_4f6c_dd1d);
    let mut left_out = 0;
    for t in read("sky130").iter().chain(&read("options")).chain(&read("version46")).filter(|t| t.kind == "dc") {
        let r = Rebuilt::new(t);
        let topology = r.batch().topology();
        let free: Vec<usize> = (0..topology.jacobian.len()).filter(|&e| r.batch().never_stores(e)).collect();
        left_out += free.len();
        for x in [r.solution(t), random.vector(r.system.len(), 2.0)] {
            let state = vec![0.0; topology.limit_layout().len(topology.n_blocks())];
            let e = eval_all(r.batch(), &at(&x), &state, 1);
            let at = |i: usize, k: usize| e.jc[topology.jacobian_layout().at(i, k)];
            assert!((0..topology.n_inst()).all(|i| free.iter().all(|&k| at(i, k).to_bits() == 0)), "{}", t.title());
        }
    }
    assert!(left_out > 0);
}

/// Newton's method trusts what the transistors say about how fast they bend.
#[test]
fn bend_no_faster_than_they_declare() {
    let mut problems = Vec::new();
    for t in read("sky130").iter().chain(&read("options")).filter(|t| t.kind == "dc") {
        let r = Rebuilt::new(t);
        let mut x = r.solution(t);
        step_off_the_kinks(t, &r, &mut x, 50e-3);
        if let Err(e) = check_bend(r.batch(), &x, 1e-12) {
            problems.push(format!("{}: {e}", t.title()));
        }
    }
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
}

/// On its way Newton's method may ask for anything, and a single NaN would spoil
/// the whole circuit.
#[test]
fn no_voltage_gives_an_infinite_result() {
    let mut random = Random(0x2545_f491_4f6c_dd1d);
    let mut problems = Vec::new();
    for t in read("sky130").iter().chain(&read("version46")).filter(|t| t.kind == "dc") {
        let r = Rebuilt::new(t);
        let topology = r.batch().topology();
        let mut state = vec![0.0; topology.limit_layout().len(topology.n_blocks())];
        for size in [1.0, 10.0, 100.0].repeat(5) {
            let x = random.vector(r.system.len(), size);
            for limiting in [Limiting::Off, Limiting::Start, Limiting::On] {
                let e = eval_all(r.batch(), &EvalCx { limiting, ..at(&x) }, &state, 1);
                if [&e.f, &e.q, &e.j, &e.jc, &e.limit].iter().any(|v| v.iter().any(|v| !v.is_finite())) {
                    problems.push(format!("{}: up to {size} V, limiting {limiting:?}", t.title()));
                }
                state = e.limit;
            }
        }
    }
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
}

/// The saturation voltage solves a quadratic equation. Its leading coefficient
/// vanishes without channel resistance and without saturation coefficient `a1`,
/// and the textbook formula for the root then loses all digits.
#[test]
fn saturation_voltage_is_continuous_where_the_quadratic_degenerates() {
    let mut t = read("options").into_iter().find(|t| t.kind == "dc" && t.card.name == "no_rds_n").unwrap();
    let mut evaluate = |name: &str, value: f64| {
        t.card.params.set(name, value);
        let r = Rebuilt::new(&t);
        let (x, b) = (r.solution(&t), r.batch());
        let mut values = vec![0.0; b.internal_names().len()];
        let column = |n: &str| b.internal_names().iter().position(|c| *c == n).unwrap();
        let (vdsat, id) = (column("vdsat"), column("id"));
        let rows = r.instance.iter().map(|&i| {
            b.internals(&at(&x), i, &mut values);
            [values[vdsat], values[id]]
        });
        rows.collect::<Vec<_>>()
    };
    let exact = evaluate("rdsw", 0.0);
    // So little of either changes the results by less than 1e-10.
    for (name, value) in [("rdsw", 1e-9), ("rdsw", 1e-12), ("rdsw", 0.0), ("a1", -1e-11), ("a1", 1e-11)] {
        for (row, (got, want)) in evaluate(name, value).iter().zip(&exact).enumerate() {
            let close = got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1e-10 * w.abs());
            assert!(close, "row {row}: vdsat and id are {got:?} with {name} = {value:e} and {want:?} without");
        }
    }
}

/// Between a terminal of a wide transistor and its channel there are thousands of
/// siemens. A rounding error of the supply voltage across them is more current
/// than an operating point may leave unbalanced.
#[test]
fn resistors_do_not_magnify_rounding_errors() {
    let (mut checked, mut problems) = (0, Vec::new());
    for mut t in read("sky130").into_iter().chain(read("options")).filter(|t| t.kind == "dc") {
        t.instance.retain(|(name, _)| name != "m");
        t.instance.push(("m".into(), 1000.0));
        t.rows.truncate(1);
        let r = Rebuilt::new(&t);
        let (b, topology) = (r.batch(), r.batch().topology());
        let (rl, jl) = (topology.residual_layout(), topology.jacobian_layout());
        let named = |name: &str| inner_node(&r, name);
        // Nodes that carry only the current of one resistor, and its other end.
        let ends = [(Some(0), named("drain")), (Some(1), named("midgate")), (Some(2), named("source"))];
        for (node, other) in ends.into_iter().chain([(named("gate"), named("midgate"))]) {
            let (Some(node), Some(other)) = (node, other) else { continue };
            let unknown = |k: usize| topology.index[k] as usize;
            let mut x = vec![16.3; r.system.len()];
            (x[0], x[unknown(node)], x[unknown(other)]) = (0.0, 0.1, 0.1 - 3e-10);
            let nothing = vec![0.0; topology.limit_layout().len(topology.n_blocks())];
            let before = eval_all(b, &EvalCx { limiting: Limiting::Adopt, ..at(&x) }, &nothing, 1).limit;
            for limiting in [Limiting::Off, Limiting::On] {
                let e = eval_all(b, &EvalCx { limiting, ..at(&x) }, &before, 1);
                let diagonal = |&(r, c): &(u8, u8)| (r as usize, c as usize) == (node, node);
                let entry = topology.jacobian.iter().position(diagonal).unwrap();
                let want = e.j[jl.at(0, entry)] * (x[unknown(node)] - x[unknown(other)]);
                let got = e.f[rl.at(0, node)];
                if (got - want).abs() > 1e-8 * want.abs() {
                    let name = r.system.name(topology.index[node]);
                    problems.push(format!("{} at {name}: {got:e} A instead of {want:e} A", t.title()));
                }
                checked += 1;
            }
        }
    }
    assert!(checked > 100, "only {checked} resistors");
    assert!(problems.is_empty(), "{} of {checked} are wrong:\n{}", problems.len(), problems.join("\n"));
}

/// The current of the drain junction follows from the voltage across it. Where the
/// junction conducts, its last digit counts, however far away the source is.
#[test]
fn a_junction_does_not_notice_the_source_voltage() {
    let (mut checked, mut problems) = (0, Vec::new());
    for mut t in read("sky130").into_iter().filter(|t| t.kind == "dc") {
        t.rows.truncate(1);
        let r = Rebuilt::new(&t);
        let topology = r.batch().topology();
        let of_terminal = terminals(&r);
        let Some(junction) = inner_node(&r, "dbody") else { continue };
        let forward = if t.card.kind == sumac_circuit::ModelKind::Nmos { 0.9 } else { -0.9 };
        // With all body nodes at one voltage only the junction feeds this one.
        let current = |source: f64| {
            let mut x = vec![0.0; r.system.len()];
            for (k, &u) in topology.index.iter().enumerate() {
                x[u as usize] = [0.1, 0.1, source, 0.1 + forward][of_terminal[k]];
            }
            evaluate(r.batch(), &x).f[topology.residual_layout().at(0, junction)]
        };
        let (near, far) = (current(0.1), current(16.3));
        assert!(near.abs() > 1e-9, "{}: the junction does not conduct", t.title());
        if near != far {
            problems.push(format!("{}: {near:e} A and {far:e} A", t.title()));
        }
        checked += 1;
    }
    assert!(checked > 50, "only {checked} junctions");
    assert!(problems.is_empty(), "{} of {checked} differ:\n{}", problems.len(), problems.join("\n"));
}
