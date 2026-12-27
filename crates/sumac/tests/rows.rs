/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The rows of a transient run. Whoever reads them draws straight lines between them, and the
//! area under those of a source's current is the charge that it has delivered: see "Rows" in
//! docs/architecture.md. The mark of a row says whether the circuit was solved at its moment.

use sumac::circuit::{Circuit, DeviceId};
use sumac::{builders, Design, LoadOptions, Mark, Plot, Run, TranSpec};
use sumac_device::{BuildError, DeviceBatch, DeviceBuilder, EvalCx, EvalFlags, EvalOut, NoiseSource, System, Topology, Unknown};
use sumac_engine::{Row, Simulator};
use std::f64::consts::TAU;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

fn try_run(deck: &str) -> Run {
    let run = Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    run
}
fn run(deck: &str) -> Plot {
    try_run(deck).plots.into_iter().next().unwrap()
}

/// `(time, value, what the row is)`.
type Rows = Vec<(f64, f64, Mark)>;

fn rows(p: &Plot, name: &str) -> Rows {
    let (t, y) = (p.signal("time").unwrap(), p.signal(name).unwrap());
    (0..t.len()).map(|k| (t[k], y[k], p.marks[k])).collect()
}
fn points(p: &Plot, name: &str) -> Vec<(f64, f64)> {
    rows(p, name).into_iter().filter(|r| r.2 == Mark::Point).map(|r| (r.0, r.1)).collect()
}
fn count(p: &Plot, mark: Mark) -> usize {
    p.marks.iter().filter(|m| **m == mark).count()
}
/// The area under the lines from row to row.
fn area(rows: &[(f64, f64, Mark)]) -> f64 {
    rows.windows(2).map(|w| 0.5 * (w[0].1 + w[1].1) * (w[1].0 - w[0].0)).sum()
}
/// The rows from each point to the next one.
fn steps(rows: &Rows) -> Vec<&[(f64, f64, Mark)]> {
    let ends: Vec<usize> = (0..rows.len()).filter(|&k| rows[k].2 == Mark::Point).collect();
    ends.windows(2).map(|w| &rows[w[0]..=w[1]]).collect()
}

/// A pulse through a resistance into loads whose charge or flux says what has flowed in each step.
/// A row within a step makes the lines hold that to the last digits, also in a first step after a
/// corner. Steps without one add up to less than a tolerance of what has flowed.
#[test]
fn a_row_within_a_step_holds_what_flows_in_it() {
    const R: f64 = 1e3;
    let corners = [1e-6, 1.01e-6, 6.01e-6, 6.02e-6, 13e-6, 13.01e-6, 18.01e-6, 18.02e-6];
    // The charge that flows in a time in which the voltage of the source has the integral `u` and
    // the state of the load moves by `x`. The number is that of the rows within steps, at least.
    type Known = fn(f64, f64) -> f64;
    let cases: [(&str, &str, Known, [usize; 2]); 3] = [
        ("c1 b 0 1n", "v(b)", |_, x| 1e-9 * x, [30, 70]),
        ("l1 b 0 1m", "i(l1)", |u, x| (u - 1e-3 * x) / R, [8, 45]),
        // What goes into the capacitance, and what the voltage there drives through 3 kohm.
        ("c1 b 0 1n\nr2 b 0 3k", "v(b)", |u, x| 1e-9 * x + (u / R - 1e-9 * x) / (1.0 / R + 1.0 / 3e3) / 3e3, [20, 65]),
    ];
    for (load, state, known, at_least) in cases {
        for (reltol, at_least) in [1e-3, 1e-4].into_iter().zip(at_least) {
            let p = run(&format!("load\nv1 a 0 pulse(0 1 1u 10n 10n 5u 12u)\nr1 a b {R}\n{load}\n.options reltol={reltol}\n.tran 24u 24u\n.end\n"));
            let (i, u, x) = (rows(&p, "i(v1)"), points(&p, "v(a)"), points(&p, state));
            let (mut within, mut first) = (0, 0);
            let (mut flowed, mut missed) = (0.0, 0.0f64);
            for (k, step) in steps(&i).into_iter().enumerate() {
                let right = -known(0.5 * (u[k + 1].0 - u[k].0) * (u[k].1 + u[k + 1].1), x[k + 1].1 - x[k].1);
                let off = area(step) - right;
                flowed += right.abs();
                if step.iter().any(|r| r.2 == Mark::Within) {
                    within += 1;
                    first += usize::from(corners.iter().any(|t| (t - step[0].0).abs() < 1e-15));
                    assert!(off.abs() < 1e-9 * flowed, "{load:?}, reltol {reltol}: {off:e} C of {right:e} C are missing at {:e} s", step[0].0);
                } else {
                    missed += off;
                }
                // Nothing stands behind the current of a coil in a first step, where it says
                // nothing of itself either.
                assert!(missed.abs() <= reltol * flowed || load.starts_with('l'), "{load:?}, reltol {reltol}: {missed:e} C are missing at {:e} s", step[0].0);
            }
            assert!(within >= at_least && (first > 0 || load.starts_with('l')), "{load:?}, reltol {reltol}: {within} rows, {first} of them in first steps");
            assert!(missed.abs() < reltol * flowed, "{load:?}, reltol {reltol}: {missed:e} C are missing");
        }
    }
}

/// A supply behind a transistor of the simplest kind, a square above a threshold, and one behind a
/// diode and a resistance. No charge at any node says what the lines miss of their currents: the
/// currents do, where they are smooth.
#[test]
fn what_a_supply_delivers_is_held_without_a_charge_too() {
    let square = |t: f64| -1e-4 * (0.1 + 0.5 * (TAU * 1e6 * t).sin()).max(0.0).powi(2);
    let clipped = |t: f64| {
        let vt = 1.380649e-23 * 300.15 / 1.602176634e-19;
        let v = 5.0 * (TAU * 1e6 * t).sin() - 1.0;
        let (mut low, mut high) = (-1e-14, 5e-3f64);
        for _ in 0..60 {
            let i = 0.5 * (low + high);
            if 1e3 * i + vt * (1.0 + i / 1e-14).ln() > v { high = i } else { low = i }
        }
        low
    };
    let clip = "vin g 0 sin(0 5 1meg)\nr1 g a 1k\nd1 a b dm\nvb b 0 1\n.model dm d is=1e-14\n.temp 27\n";
    let cases: [(&str, &str, &dyn Fn(f64) -> f64); 2] = [
        ("vdd b 0 1.8\nvin g 0 sin(0.6 0.5 1meg)\nb1 b 0 i=0.1m*max(v(g)-0.5,0)**2\n", "i(vdd)", &square),
        (clip, "i(vb)", &clipped),
    ];
    for (circuit, supply, known) in cases {
        for (reltol, most) in [(1e-3, 3.0), (1e-4, 2.0)] {
            let p = run(&format!("supply\n{circuit}.options reltol={reltol}\n.tran 5u 5u\n.end\n"));
            let (mut off, mut worst, mut flowed) = (0.0, 0.0f64, 0.0);
            for step in steps(&rows(&p, supply)) {
                let (from, h) = (step[0].0, 0.01 * (step[step.len() - 1].0 - step[0].0));
                let part = |k: usize| h / 6.0 * (known(from + k as f64 * h) + 4.0 * known(from + (k as f64 + 0.5) * h) + known(from + (k as f64 + 1.0) * h));
                let right: f64 = (0..100).map(part).sum();
                off += area(step) - right;
                flowed += right.abs();
                worst = worst.max(f64::abs(off));
            }
            worst /= flowed * reltol;
            assert!(worst < most, "{supply}, reltol {reltol}: the charge is {worst} tolerances off");
        }
    }
}

/// A current that breaks within a step says nothing of itself, and where no charge stands behind it
/// nobody else does. Such a step has no row more. Of the first one the two stages know it all.
#[test]
fn what_nothing_explains_is_not_told() {
    for steep in [20, 100, 1000] {
        for reltol in [1e-2, 1e-3, 1e-4] {
            let p = run(&format!("steep\nv1 a 0 sin(0 1 1k)\nb1 a 0 i=1m*tanh({steep}*v(a))\n.options reltol={reltol}\n.tran 5m 5m\n.end\n"));
            let i = rows(&p, "i(v1)");
            let told: Vec<_> = i.iter().filter(|r| r.2 == Mark::Within && r.0 > 1e-5).collect();
            assert!(told.is_empty(), "steepness {steep}, reltol {reltol}: {told:?}");
        }
    }
}

/// A charge pump whose diodes open and close within steps. What the charges say of such a step may
/// be more than what flows at any moment of it, and no row shows that: the supply never takes
/// anything back, and never delivers more than at the edge of the clock.
#[test]
fn no_row_shows_more_than_has_ever_flowed() {
    for n in [0.01, 1.0] {
        let range = |reltol: f64, step: f64, all: bool| {
            let p = run(&format!(
                "pump\nvck ck 0 pulse(0 5 5u 10n 10n 4.99u 10u)\nvdd vdd 0 5\nc1 ck top 1n\nd1 vdd top di\nd2 top out di\nc2 out 0 1n\n\
                 .model di d(is=1e-9 n={n})\n.options reltol={reltol}\n.tran 0.1u 85u 0 {step}\n.end\n"
            ));
            let i = rows(&p, "i(vdd)").into_iter().filter(|r| all || r.2 == Mark::Point);
            i.fold((0.0f64, 0.0f64), |(low, high), r| (low.min(r.1), high.max(r.1)))
        };
        let (most, _) = range(1e-5, 1e-8, false);
        for reltol in [1e-2, 1e-3] {
            let (low, high) = range(reltol, 1e-7, true);
            assert!(high < -5e-3 * most && low > (1.0 + 10.0 * reltol) * most, "n={n}, reltol {reltol}: {low:e} to {high:e} A for {most:e} A");
        }
    }
}

/// 300 V across 1 uF behind an ammeter: 0.3 mC is known to 1e-18 C, and rounding is all that the
/// current of the meter has. After the first step that is not worth a row.
#[test]
fn rounding_asks_for_no_row() {
    let p = run(
        "cancel\nvp p 0 pwl(0 300 1 301)\nvn n 0 pwl(0 -100 3 -101)\nc1 a p 1u\nc2 a n 3u\nvm a 0 0\nrd d 0 1k\n\
         .options reltol=1e-4\n.tran 1n 100n\n.save i(vm)\n.end\n",
    );
    let i = rows(&p, "i(vm)");
    let told = i.iter().filter(|r| r.2 == Mark::Within && r.0 > 1e-10).count();
    assert_eq!(told, 0, "{told} of {} rows", i.len());
}

const PULSE: &str = "rc\nv1 a 0 pulse(0 1 1u 10n 10n 5u 12u)\nr1 a b 1k\nc1 b 0 1n\nc2 a 0 1p\n.options reltol=1e-4\n.tran 24u 24u\n";

/// Only a current that is written down asks for rows of its own. The points are what they are.
#[test]
fn what_nobody_reads_asks_for_nothing() {
    let (all, one) = (run(&format!("{PULSE}.save v(b) i(v1)\n.end\n")), run(&format!("{PULSE}.save v(b)\n.end\n")));
    assert_eq!(points(&all, "v(b)"), points(&one, "v(b)"));
    assert_eq!(one.points(), count(&one, Mark::Point));
    assert!(count(&all, Mark::Within) > 50 && count(&all, Mark::After) == 8, "{} and {} rows more", count(&all, Mark::Within), count(&all, Mark::After));
}

/// Every step ends at a point. A corner at which a current jumps has a second row one rounding
/// later, and every other row is between two points.
#[test]
fn every_row_says_what_it_is() {
    let r = try_run(&format!("{PULSE}.end\n"));
    let i = rows(&r.plots[0], "i(v1)");
    assert_eq!(count(&r.plots[0], Mark::Point) as u64, r.stats.analyses[0].work.accepted + 1);
    let mut corners = [1e-6, 1.01e-6, 6.01e-6, 6.02e-6, 13e-6, 13.01e-6, 18.01e-6, 18.02e-6].into_iter();
    for step in steps(&i) {
        for (k, r) in step.iter().enumerate() {
            assert!(k == 0 || step[k - 1].0 < r.0, "two rows at {:e} s", r.0);
            if r.2 == Mark::After {
                let corner = corners.next().unwrap();
                assert!(k == 1 && r.0 - step[0].0 < 4e-16 * corner && (r.0 - corner).abs() < 1e-15, "a second row at {:e} s", r.0);
            }
        }
    }
    assert_eq!(corners.next(), None);
    let only = r.plots[0].clone().only_points();
    assert_eq!(rows(&only, "i(v1)"), i.into_iter().filter(|r| r.2 == Mark::Point).collect::<Rows>());
}

/// Who steps by hand sees the points of the run to the last bit, and no other rows.
#[test]
fn steps_by_hand_end_at_the_points() {
    let deck = format!("{PULSE}.end\n");
    let p = run(&deck);
    let mut s = Design::parse(&deck, Path::new("test.cir"), &LoadOptions::default()).unwrap().simulation().unwrap();
    let (stop, i) = (24e-6, s.signal_index("i(v1)").unwrap());
    s.start(&TranSpec { step: stop, stop, max_step: None, uic: false }).unwrap();
    let mut seen = vec![(0.0, s.value(i).unwrap())];
    while s.time().unwrap() < stop {
        s.propose(stop).unwrap();
        s.commit(false).unwrap();
        seen.push((s.time().unwrap(), s.value(i).unwrap()));
    }
    assert_eq!(seen, points(&p, "i(v1)"));
    assert!(p.points() > seen.len() + 50, "{} rows, {} points", p.points(), seen.len());
}

/// A conductance to ground that has no current the next so many times it is asked for it.
struct Wall {
    refuses: AtomicUsize,
}

struct Batch {
    topology: Topology,
    wall: &'static Wall,
}

impl DeviceBuilder for &'static Wall {
    fn claims(&self, c: &Circuit, dev: DeviceId) -> bool {
        c.devices[dev as usize].name == "dwall"
    }
    fn build(&self, c: &Circuit, devs: &[DeviceId], sys: &mut System) -> Result<(), BuildError> {
        let topology = Topology {
            devices: devs.to_vec(),
            n_local: 1,
            n_private: 0,
            index: devs.iter().map(|&d| c.devices[d as usize].nodes[0]).collect(),
            jacobian: vec![(0, 0)],
            block: 1,
            n_limit: 0,
            n_memory: 0,
            cost_ns: 10.0,
        };
        sys.batches.push(Box::new(Batch { topology, wall: self }));
        Ok(())
    }
}

impl DeviceBatch for Batch {
    fn topology(&self) -> &Topology {
        &self.topology
    }
    fn eval(&self, cx: &EvalCx<'_>, blocks: Range<usize>, out: EvalOut<'_>) -> EvalFlags {
        for (slot, i) in blocks.enumerate() {
            let left = self.wall.refuses.load(Relaxed);
            self.wall.refuses.store(left.saturating_sub(1), Relaxed);
            out.f[slot] = if left > 0 { f64::NAN } else { 1e-6 * cx.x[self.topology.index[i] as usize] };
            if cx.derivatives {
                out.j[slot] = 1e-6;
            }
            if cx.charges {
                out.q[slot] = 0.0;
                if cx.derivatives {
                    out.jc[slot] = 0.0;
                }
            }
        }
        EvalFlags::default()
    }
    fn noise(&self, _: &EvalCx<'_>, _: usize, _: &mut Vec<NoiseSource>) {}
}

/// A comparator throws 1 V onto 10 fF at once, in a step of its own, and onto 10 fF more behind
/// 10 Mohm. A device that cannot follow at first makes the engine try that in other times, and take
/// back the end of the jump where nothing leads on from there, or from where it has settled.
/// Whatever it takes and wherever the run stops, the lines hold the charge of the jump once, and what
/// they miss of the tail is a tolerance of the tail: what flows in a jump is on no account. No point
/// is lost but those that were taken back. Nor does a corner right after the jump take anything away.
/// The rows of the other two methods are the points, and what is taken back leaves none there either.
#[test]
fn a_jump_that_is_crossed_again_holds_its_charge() {
    let (stop, reltol, farad) = (1e-6, 1e-4, 1e-14);
    // The clock has as many volts as the time has microseconds. The crossing takes 1e-14 s.
    let corners = ["", "vx x 0 pwl(0 0 0.500000012u 0 1u 1)\n", "vx x 0 pwl(0 0 0.500000019u 0 1u 1)\n"];
    for (method, corner) in [("trap", corners[0]), ("trap", corners[1]), ("trap", corners[2]), ("gear", ""), ("trbdf2", "")] {
        let deck = format!(
            "wall\nvc clock 0 pwl(0 0 1u 1)\nb1 a 0 v=v(clock)>0.5 ? 1 : 0\nvm a c 0\nc1 c 0 10f\nr1 c d 10meg\nc2 d 0 10f\n{corner}\
             dwall clock 0 dm\n.model dm d\n.options reltol={reltol} method={method}\n.tran 10n 1u\n.end\n"
        );
        let circuit = Design::parse(&deck, Path::new("wall.cir"), &LoadOptions::default()).unwrap().circuit().unwrap();
        let device = |name: &str| circuit.devices.iter().position(|d| d.name == name).unwrap() as DeviceId;
        let [c, d] = ["c", "d"].map(|name| circuit.find_node(name).unwrap() as usize);
        // The rows hold the charge at every point. The lines to a point that repeats another hold what
        // the current of that one brings in between, which may be too much.
        let hold = |what: &str, rows: &[Row], meter: Unknown| {
            let (mut held, mut slack) = (0.0, 1e-22);
            for w in rows.windows(2) {
                let (row, i, h) = (&w[1], meter as usize, w[1].time - w[0].time);
                assert!(h > 0.0, "{what}: the row at {:e} s is not later than the one before", row.time);
                held += 0.5 * (w[0].x[i] + row.x[i]) * h;
                if w[0].x == row.x {
                    slack += row.x[i] * h;
                }
                let (off, tail) = (held - farad * (row.x[c] + row.x[d]), farad * row.x[d]);
                let point = row.mark == Mark::Point;
                let holds = if method == "trap" { !point || off.abs() < reltol * tail + slack } else { point };
                assert!(holds, "{what}: {off:e} C too much at {:e} s, {:?}", row.time, row.mark);
            }
        };
        // How many points have been taken back. The device refuses from the point `place` on, counted
        // from the first that is not before `start`. If somebody `asks`, what there is a little later
        // in the same instant is told first. Nothing if no way passes.
        let go = |start: f64, place: usize, asks: bool, refuses: usize| {
            let what = format!("{method}, corner '{corner}', place {place}, asks {asks}, {refuses} refusals");
            let wall: &'static Wall = Box::leak(Box::new(Wall { refuses: 0.into() }));
            let mut with: Vec<&dyn DeviceBuilder> = vec![Box::leak(Box::new(wall))];
            with.extend(builders());
            let mut s = Simulator::new(circuit.clone(), &with).unwrap();
            s.start_transient(&TranSpec { step: 1e-8, stop, max_step: Some(5e-8), uic: false }).unwrap();
            let meter = s.branch(device("vm")).unwrap();
            s.keep_rows(&[meter]);
            let (mut rows, mut committed, mut past) = (Vec::<Row>::new(), vec![(0.0, 0.0)], 0);
            while s.time() < stop {
                let there = past == place + 1;
                s.propose(if there && asks { s.time() + 2e-19 } else { stop }).ok()?;
                s.commit(false);
                committed.push((s.time(), s.committed()[c]));
                rows.extend(s.take_rows());
                hold(&what, &[&rows[..], &s.last_rows()].concat(), meter);
                past += usize::from(s.time() >= start);
                if past == place + 1 + usize::from(asks) {
                    wall.refuses.store(refuses, Relaxed);
                }
            }
            rows.extend(s.last_rows());
            let gone = |p: &&(f64, f64)| !rows.iter().any(|r| r.time == p.0 && r.mark == Mark::Point);
            let lost: Vec<_> = committed.iter().filter(gone).collect();
            assert!(lost.iter().all(|p| p.1 > 0.5), "{what}: no rows of {lost:?}");
            Some((lost.len(), committed))
        };
        let free = go(stop, 0, false, 0).unwrap().1;
        let start = free.iter().rfind(|p| p.1 < 0.5).unwrap().0;
        // Before the jump, where it has ended, and where it has settled. The other two methods let
        // nothing settle.
        for place in 0..if method == "trap" { 3 } else { 2 } {
            for asks in [false, true] {
                let lost: Vec<usize> = (0..).map_while(|refuses| go(start, place, asks, refuses)).map(|run| run.0).collect();
                let again = lost.iter().filter(|n| **n > 0).count();
                let what = format!("{method}, corner '{corner}', place {place}, asks {asks}: {lost:?} points were taken back");
                assert!(lost.len() > 10 && lost[0] == 0 && (place == 0 || again > 2) && lost.iter().all(|n| *n < 5), "{what}");
            }
        }
    }
}

/// A switch of 1 ohm fills capacitors from 0.1 fF to 1 pF. That is over in a step that crosses a
/// jump, or while it settles, or in the steps after that. The lines hold the charge all the same.
#[test]
fn a_switch_delivers_its_charge_however_fast_it_is() {
    for femto in [0.1, 1.0, 3.0, 10.0, 100.0, 1000.0] {
        for reltol in [1e-3, 1e-4] {
            for step in ["2n", "10n"] {
                let p = run(&format!(
                    "switch\nv1 s 0 1\nvm s p 0\nvc clock 0 pwl(0 0 1u 1)\ns1 p a clock 0 sw\nc1 a 0 {femto}f\n\
                     .model sw sw(vt=0.5 vh=0 ron=1 roff=1e15)\n.ic v(a)=0\n.options reltol={reltol}\n.tran {step} 1u\n.end\n"
                ));
                let v = p.signal("v(a)").unwrap();
                let (held, flowed) = (area(&rows(&p, "i(vm)")), 1e-15 * femto * (v.last().unwrap() - v[0]));
                assert!((held / flowed - 1.0).abs() < reltol, "{femto} fF, reltol {reltol}, step {step}: {held:e} C of {flowed:e} C");
            }
        }
    }
}

/// Switches of 1 nOhm that throw each other, each as soon as the one before has filled its
/// capacitor: jumps with no time between them. The lines hold the charge of them all, whichever is
/// the largest. And where the capacitors switch loads on and off, the current of these is at every
/// row one that flows.
#[test]
fn jumps_right_behind_each_other_hold_their_charges() {
    for pico in [&[2, 1][..], &[1, 2], &[3, 2, 1], &[1, 3, 2]] {
        let mut deck = String::from(
            "chain\nv1 s 0 1\nvm s p 0\nvl s q 0\nvc a0 0 pwl(0 0 1u 1)\n.model sw sw(vt=0.5 vh=0 ron=1n roff=1e15)\n\
             .model on sw(vt=0.5 vh=0 ron=1m roff=1e15)\n.model off sw(vt=-0.5 vh=0 ron=1m roff=1e15)\n\
             sl1 q l1 a1 0 on\nrl1 l1 0 500\nsl2 q l2 0 a2 off\nrl2 l2 0 1k\n",
        );
        for (k, pico) in (1..).zip(pico) {
            deck += &format!("s{k} p a{k} a{} 0 sw\nc{k} a{k} 0 {pico}p\nr{k} a{k} 0 1t\n", k - 1);
        }
        let p = run(&format!("{deck}.options reltol=1e-4\n.tran 10n 1u\n.end\n"));
        let onto = |(k, pico): (usize, &i32)| {
            let v = p.signal(&format!("v(a{k})")).unwrap();
            1e-12 * *pico as f64 * (v.last().unwrap() - v[0])
        };
        // The resistors take 1 pA each for the 0.5 us after that.
        let flowed = (1..).zip(pico).map(onto).sum::<f64>() + 5e-19 * pico.len() as f64;
        let held = area(&rows(&p, "i(vm)"));
        assert!((held / flowed - 1.0).abs() < 1e-6, "{pico:?} pF: the lines hold {held:e} C of {flowed:e} C");
        // One load is of 2 mA and goes on, the other of 1 mA and goes off.
        for (t, i, _) in rows(&p, "i(vl)") {
            assert!((1e3 * i - (1e3 * i).round()).abs() < 1e-3, "{pico:?} pF: {i:e} A through the loads at {t:e} s");
        }
    }
}

/// A voltage doubler. Where an edge of its clock ends nothing jumps, but the current of the diode
/// that has charged the capacitors is over in a small part of the next step. It fades more slowly
/// than a current of a resistance does. What flows through the clock is what the first capacitor
/// takes up, and no step may miss more of it than a few tolerances of the voltage make.
#[test]
fn the_current_of_a_diode_that_lets_go_holds_its_charge() {
    for (c, edge, reltol) in [(1e-10, "5n", 1e-3), (1e-11, "10n", 1e-3), (1e-8, "3n", 1e-2)] {
        let p = run(&format!(
            "doubler\nvck ck 0 pulse(0 5 5u {edge} {edge} 4.9u 10u)\nvdd vdd 0 5\nvm ck clk 0\nc1 clk top {c}\nd1 vdd top dm\nd2 top out dm\n\
             c2 out 0 {c}\n.model dm d(is=1e-9)\n.options reltol={reltol}\n.tran 0.1u 85u\n.end\n"
        ));
        let (i, clk, top) = (rows(&p, "i(vm)"), points(&p, "v(clk)"), points(&p, "v(top)"));
        for (k, step) in steps(&i).into_iter().enumerate() {
            let taken = c * (clk[k + 1].1 - top[k + 1].1 - clk[k].1 + top[k].1);
            let off = area(step) - taken;
            assert!(off.abs() < 5.0 * reltol * c * 5.0, "{c} F, {edge}, reltol {reltol}: {off:e} C more than {taken:e} C at {:e} s", step[0].0);
        }
    }
}

/// The area under the lines from row to row between two times.
fn area_between(rows: &[(f64, f64, Mark)], from: f64, to: f64) -> f64 {
    let part = |w: &[(f64, f64, Mark)]| {
        let ((a, x, _), (b, y, _)) = (w[0], w[1]);
        let (low, high) = (a.max(from), b.min(to));
        if low < high { (high - low) * (x + (y - x) * (0.5 * (low + high) - a) / (b - a)) } else { 0.0 }
    };
    rows.windows(2).map(part).sum()
}

/// By what part the lines hold more than the charge that a sine gives to a bridge of diodes with
/// a constant current behind it.
fn bridge_holds_too_much(n: f64, volts: f64, amps: f64, reltol: f64, step: &str) -> f64 {
    let vt = 1.380649e-23 * 300.15 / 1.602176634e-19;
    let i = rows(
        &run(&format!(
            "bridge\nv1 a b sin(0 {volts} 1k)\nd1 a p dm\nd2 b p dm\nd3 0 a dm\nd4 0 b dm\n.model dm d(is=1e-14 n={n})\ni1 p 0 {amps}\n\
             .temp 27\n.options reltol={reltol}\n.tran {step} 5m 0 {step}\n.end\n"
        )),
        "i(v1)",
    );
    // The first half period begins with an operating point.
    let held: f64 = (1..10).map(|k| area_between(&i, 5e-4 * k as f64, 5e-4 * (k + 1) as f64).abs()).sum();
    let flowed = 4.5e-3 * amps * (1.0 - 4.0 * n * vt * 2f64.ln() / (0.5 * TAU * volts));
    held / flowed - 1.0
}

/// The source of such a bridge gives `I tanh(v / 2nVt)`, which turns round within a step, and no
/// charge says so. The manual names how much of the charge the lines miss then, and that a short
/// largest step helps. What one bridge misses is a matter of where its steps happen to end: any
/// change of the engine deals anew. So the worst of 45 has to be within what the manual says of
/// 540, and the mean, which luck does not move, says whether the lines have become worse.
#[test]
fn a_current_that_turns_round_misses_no_more_than_the_manual_says() {
    for (reltol, step, most, mean) in [(1e-3, "0.05m", 0.042, 0.02), (1e-3, "1m", 0.042, 0.02), (1e-4, "0.05m", 0.019, 0.006), (1e-3, "1u", 0.0025, 0.0015)] {
        let mut sum = 0.0;
        for n in [0.01, 0.03, 0.1, 1.0, 2.0] {
            for volts in [10.0, 60.0, 325.0] {
                for amps in [0.05, 0.3, 2.0] {
                    let off = bridge_holds_too_much(n, volts, amps, reltol, step);
                    assert!(off.abs() < most, "n={n}, {volts} V, {amps} A, reltol {reltol}, step {step}: {:.3} % of the charge", 100.0 * off);
                    sum += off.abs();
                }
            }
        }
        println!("reltol {reltol}, step {step}: {:.3} %", 100.0 * sum / 45.0);
        assert!(sum / 45.0 < mean, "reltol {reltol}, step {step}: {:.3} % of the charge in the mean", 100.0 * sum / 45.0);
    }
}

/// What a doubler draws from its supply is what its load and its capacitors take. Its first diode
/// opens at the end of an edge, where the point is 7 mV off at reltol 1e-3, and the lines count what
/// the capacitor takes up afterwards twice. This is one of the worst of 360, and the manual says how
/// far off the mean current is.
#[test]
fn what_a_doubler_draws_is_as_far_off_as_the_manual_says() {
    let (c, load, period) = (1.41789e-11, 3.59497e7, 2.30771e-5);
    for (reltol, most) in [(1e-3, 0.025), (1e-4, 0.0015)] {
        let p = run(&format!(
            "doubler\nvck ck 0 pulse(0 1.8 11.5385u 21.6977n 21.6977n 11.5168u {period})\nvdd vdd 0 1.8\nc1 ck top {c}\nd1 vdd top dm\nd2 top out dm\n\
             c2 out 0 {c}\nrl out 0 {load}\n.model dm d(is=4.38e-13 n=1.05 cjo=1.42e-13)\n.options reltol={reltol}\n.tran 2.30771u 276.925u\n.end\n"
        ));
        let (from, to) = (6.25 * period, 11.25 * period);
        let over = |name: &str| area_between(&rows(&p, name), from, to);
        let at = |name: &str, t: f64| area_between(&rows(&p, name), t - 1e-6 * period, t + 1e-6 * period) / (2e-6 * period);
        let moved = |name: &str| at(name, to) - at(name, from);
        let taken = over("v(out)") / load + c * (moved("v(out)") + moved("v(top)") - moved("v(ck)"));
        let off = -over("i(vdd)") / taken - 1.0;
        assert!(off.abs() < most, "reltol {reltol}: {:.3} % of {taken:e} C", 100.0 * off);
    }
}

/// The table of the manual's "Measure charge in the netlist" is that of the netlist beside it: the
/// doubler with the meter in it. Without the meter the steps are others, and so are the numbers.
#[test]
fn the_meter_and_the_ways_to_miss_charge_are_as_the_manual_says() {
    let manual = include_str!("../../../docs/manual.md");
    let section = manual.split_once("### Measure charge in the netlist").unwrap().1;
    let meter = section.split_once("```text").unwrap().1.split_once("```").unwrap().0;
    let table: Vec<Vec<f64>> = section
        .lines()
        .filter(|l| l.starts_with("| 1e-"))
        .take(3)
        .map(|l| l.split('|').filter_map(|cell| cell.trim().trim_end_matches(" nC").parse().ok()).collect())
        .collect();
    assert_eq!(table.iter().map(|row| row[0]).collect::<Vec<_>>(), [1e-2, 1e-3, 1e-4]);
    for row in table {
        let with = |method: &str| {
            run(&format!(
                "doubler\nvdd vdd 0 5\nvck ck 0 pulse(0 5 5u 10n 10n 4.99u 10u)\nc1 ck top 1n\nd1 vdd top dm\nd2 top out dm\nc2 out 0 10n\n\
                 .model dm d(is=1e-9)\n{meter}\n.options reltol={} method={method}\n.tran 1u 85u\n.end\n",
                row[0]
            ))
        };
        let (trap, gear, two) = (with("trap"), with("gear"), with("trbdf2"));
        let i = rows(&trap, "i(vdd)");
        let solved: Rows = i.iter().copied().filter(|r| r.2 == Mark::Point).collect();
        let metered = rows(&trap, "v(q)").last().unwrap().1;
        let found = [-1e9 * area(&i), -1e9 * area(&solved), -1e9 * area(&rows(&gear, "i(vdd)")), -1e9 * area(&rows(&two, "i(vdd)")), metered];
        for (found, said) in found.into_iter().zip(&row[1..]) {
            assert!((found - said).abs() < 0.006, "reltol {}: {found:.3} nC where the manual says {said}: {row:?}", row[0]);
        }
    }
}

/// The edges of a clock lift a node 51 mV over the threshold of a square law for a hundredth of the
/// period. No charge stands behind that current, and its pulse is a few straight lines. The manual
/// names how much too large the charge is then, and that a short largest step helps.
#[test]
fn a_pulse_just_over_a_threshold_is_as_far_off_as_the_manual_says() {
    let (half, edge, c, r, gain, threshold) = (275.159e-9, 28.8644e-9, 93.54e-15, 169.7e3, 5.832e-3, 0.54);
    let tau = 2.0 * c * r;
    // Half a period after an edge that would move the node by `by`: the charge, and where it ends.
    let after = |from: f64, by: f64| {
        let at = |t: f64| {
            let s = f64::min(t, edge);
            (by * tau / edge * (1.0 - (-s / tau).exp()) + from * (-s / tau).exp()) * ((s - t) / tau).exp()
        };
        let h = half / 1e5;
        let charge: f64 = (0..100_000).map(|k| h * gain * (at((k as f64 + 0.5) * h) - threshold).max(0.0).powi(2)).sum();
        (charge, at(half))
    };
    for (reltol, step, most) in [(1e-3, "27.5n", 1.15), (1e-4, "27.5n", 0.29), (1e-5, "27.5n", 0.035), (1e-3, "0.55n", 0.005)] {
        let i = rows(
            &run(&format!(
                "pulse\nvck ck 0 pulse(0 1.8 {half} {edge} {edge} {} {})\nc0 ck g {c}\nc1 g 0 {c}\nr1 g 0 {r}\nvdd vdd 0 1.8\n\
                 b1 vdd 0 i = {gain}*max(v(g)-{threshold},0)^2\n.options reltol={reltol}\n.tran {step} 2.75159u 0 {step}\n.end\n",
                half - edge,
                2.0 * half
            )),
            "i(vdd)",
        );
        let mut node = 0.0;
        for k in [1.0, 3.0, 5.0, 7.0] {
            let (charge, top) = after(node, 0.9);
            node = after(top, -0.9).1;
            let off = -area_between(&i, k * half, (k + 1.0) * half) / charge - 1.0;
            assert!((-1e-3..most).contains(&off), "reltol {reltol}, step {step}, half period {k}: {:.2} % of {charge:e} C", 100.0 * off);
        }
    }
}

/// The power of a sine in a resistance, as somebody forms it who multiplies the lines of the voltage
/// and of the current. What both bend between the rows is missed twice, and the manual says how much
/// that is.
#[test]
fn the_power_of_a_sine_is_as_far_off_as_the_manual_says() {
    for (reltol, step, most) in [(1e-3, "1m", 0.026), (1e-4, "1m", 0.0025), (1e-5, "1m", 0.0003), (1e-3, "20u", 0.003)] {
        let p = run(&format!("sine\nv1 a 0 sin(0 10 1k)\nr1 a 0 100\n.options reltol={reltol}\n.tran {step} 10m\n.end\n"));
        let (t, v, i) = (p.signal("time").unwrap(), p.signal("v(a)").unwrap(), p.signal("i(v1)").unwrap());
        let part = |k: usize| (t[k] - t[k - 1]) / 6.0 * (2.0 * (v[k - 1] * i[k - 1] + v[k] * i[k]) + v[k - 1] * i[k] + v[k] * i[k - 1]);
        let given = -(1..t.len()).map(part).sum::<f64>() / 10e-3;
        assert!(given < 0.5 && given > 0.5 * (1.0 - most), "reltol {reltol}, step {step}: {given} W of 0.5 W");
    }
}

/// The current of one source says the same whatever else is recorded: every row of the run with all
/// `names` lies on its lines from the run that records nothing but it, and the areas are the same.
fn is_the_same_alone(circuit: &str, names: &[String]) -> usize {
    let record = |save: &str| run(&format!("observed\n{circuit}.save {save}\n.end\n"));
    let all = record(&names.join(" "));
    let mut rows_of_others = 0;
    for name in names {
        let (alone, with) = (rows(&record(name), name), rows(&all, name));
        let peak = alone.iter().fold(0.0f64, |m, r| m.max(r.1.abs()));
        for r in &with {
            let k = alone.partition_point(|a| a.0 < r.0);
            let line = if alone[k].0 == r.0 {
                assert_eq!(alone[k].1, r.1, "{name} at {:e} s", r.0);
                r.1
            } else {
                rows_of_others += 1;
                let (a, b) = (alone[k - 1], alone[k]);
                a.1 + (r.0 - a.0) / (b.0 - a.0) * (b.1 - a.1)
            };
            assert!((line - r.1).abs() <= 1e-13 * peak, "{name} at {:e} s: {line:e} alone, {:e} with others", r.0, r.1);
        }
        assert!(alone.iter().all(|a| with.iter().any(|r| r.0 == a.0)), "{name}: a row is missing");
        let flowed = area(&alone.iter().map(|r| (r.0, r.1.abs(), r.2)).collect::<Rows>());
        let off = area(&with) - area(&alone);
        assert!(off.abs() <= 1e-13 * flowed, "{name}: {off:e} C of {flowed:e} C hang on what else is recorded");
    }
    rows_of_others
}

/// Three branches that have nothing to do with one another, and settle at nearly the same time. What
/// was recorded of the first one once moved the charge of the second one behind its edge by 1.9 %.
#[test]
fn the_charge_of_a_current_does_not_hang_on_what_else_is_recorded() {
    let mut circuit = String::new();
    for (k, c) in ["0.2p", "0.203p", "0.26p"].iter().enumerate() {
        circuit += &format!("v{k} s{k} 0 pwl(0 0 1n 0 1.01n 1 3n 1)\nr{k} s{k} a{k} 1\nc{k} a{k} 0 {c}\n");
    }
    circuit += ".options reltol=0.01\n.tran 500p 3n\n";
    let tail = |save: &str| {
        let i = rows(&run(&format!("three\n{circuit}.save {save}\n.end\n")), "i(v1)");
        area(&i.into_iter().filter(|r| r.0 >= 1.01e-9).collect::<Rows>())
    };
    let alone = tail("i(v1)");
    for save in ["i(v1) i(v2)", "i(v0) i(v1) i(v2)"] {
        let with = tail(save);
        assert!((with - alone).abs() < 1e-12 * alone.abs(), "{save}: {with:e} C, and {alone:e} C alone");
    }
    let names: Vec<String> = (0..3).map(|k| format!("i(v{k})")).collect();
    assert!(is_the_same_alone(&circuit, &names) > 0);
}

/// Many currents that settle at places close to one another and to both ends of a step, beside some that
/// go on without a jump where others have one, and diodes that turn within a step.
#[test]
fn many_currents_say_the_same_as_each_one_alone() {
    let mut circuit = String::from(".model dm d is=1e-14 cjo=2p rs=1\n");
    let mut names = Vec::new();
    for k in 0..24 {
        // From a hundredth of the edge to a hundred times as long.
        let c = 1e-13 * 10f64.powf((k as f64 - 12.0) / 6.0);
        circuit += &format!("vn{k} n{k} 0 pulse(0 1 1n 10p 10p 2n 4n)\nrn{k} n{k} a{k} 1\ncn{k} a{k} 0 {:e}\n", 2e-13 * (1.0 + 0.013 * k as f64));
        circuit += &format!("vw{k} w{k} 0 pulse(0 1 1n 10p 10p 2n 4n)\nrw{k} w{k} b{k} 10\ncw{k} b{k} 0 {c:e}\n");
        names.extend([format!("i(vn{k})"), format!("i(vw{k})")]);
    }
    for k in 0..6 {
        circuit += &format!("vd{k} d{k} 0 sin(0 5 {}meg)\ndd{k} d{k} e{k} dm\nrd{k} e{k} 0 {}k\ncd{k} e{k} 0 {k}p\n", 100 + 17 * k, 1 + k);
        names.push(format!("i(vd{k})"));
    }
    // This one has next to no jump at a corner of the others.
    circuit += "vl l 0 pulse(0 1 1n 1n 1n 1n 4n)\nrl l m 1k\ncl m 0 1p\n";
    names.push("i(vl)".into());
    for reltol in [1e-2, 1e-3] {
        let others = is_the_same_alone(&format!("{circuit}.options reltol={reltol}\n.tran 500p 9n\n"), &names);
        assert!(others > 1000, "reltol {reltol}: {others}");
    }
}

/// Transistors whose gates are driven by the sources themselves. Those of MOSFETs of levels 1 to 3 and of a VDMOS
/// have no charge that is a function of the voltages, only what has flowed along the way.
#[test]
fn the_currents_of_gates_say_the_same_as_each_one_alone() {
    let mut circuit = String::from("vdd vdd 0 5\n");
    let mut names = vec!["i(vdd)".to_string()];
    let models = [
        "nmos level=1 vto=0.7 tox=20n kp=100u gamma=0.4 lambda=0.02 cbd=20f cbs=20f cgso=1n cgdo=1n",
        "nmos level=2 vto=0.7 tox=20n nsub=1e16 u0=600 vmax=5e4 cbd=20f cbs=20f cgso=1n cgdo=1n",
        "nmos level=3 vto=0.7 tox=20n nsub=1e16 u0=600 theta=0.05 vmax=1e5 cbd=20f cbs=20f cgso=1n cgdo=1n",
        "vdmos vto=1 kp=0.01 lambda=0.02 rd=2 rs=1 rg=10 rb=1 cgs=20p cgdmin=2p cgdmax=20p cjo=20p",
        "npn level=4 is=1e-17 ibei=1e-19 iben=1e-16 rcx=10 rci=60 rbi=50 cje=3e-14 cjc=2e-14 tf=6p ikf=5m",
    ];
    for (k, model) in models.iter().enumerate() {
        let (line, high) = match k {
            4 => ("q4 d4 g4 0 0 x4".to_string(), 0.85),
            3 => ("m3 d3 g3 0 x3".to_string(), 4.0),
            _ => (format!("m{k} d{k} g{k} 0 0 x{k} w=100u l=2u"), 4.0),
        };
        circuit += &format!(".model x{k} {model}\n{line}\nr{k} vdd d{k} 2k\nc{k} d{k} 0 0.{k}1p\n");
        circuit += &format!("vg{k} g{k} 0 pulse(0 {high} 1n 10p 200p 2n 5n)\n");
        names.push(format!("i(vg{k})"));
    }
    for reltol in [1e-2, 1e-3] {
        let others = is_the_same_alone(&format!("{circuit}.options reltol={reltol}\n.tran 500p 9n\n"), &names);
        assert!(others > 100, "reltol {reltol}: {others}");
    }
}

/// The capacitance across a ramp doubles at 0.5 V, and so does the current. Its new value stands on a row a
/// few roundings of the time behind the jump, where rounding once made 2.4 % of the change of it.
#[test]
fn a_row_right_after_a_jump_has_the_whole_of_it() {
    let circuit = "v1 a 0 pwl(0 0 10.37u 0 110.37u 1)\nb1 a 0 i=ddt(1n*v(a)+1n*max(v(a)-0.5,0))\n";
    let i = rows(&run(&format!("ramp\n{circuit}.tran 1u 120u\n.end\n")), "i(v1)");
    let behind: Vec<_> = i.iter().filter(|r| r.0 > 60.37e-6 && r.0 < 110e-6).collect();
    assert!(behind[0].2 == Mark::Within && behind[0].0 < 60.37e-6 + 1e-15, "{:?}", behind[0]);
    assert!(behind.iter().all(|r| (r.1 + 2e-5).abs() < 1e-9), "{:?}", behind[0]);
}

/// The current of a ramp into a resistance and a capacitance goes on from a corner without a jump and settles soon
/// after. A source that does jump at the same corner has a second row there, and that row is not a beginning for the others.
#[test]
fn a_second_row_at_a_corner_belongs_to_those_that_jump_there() {
    let mut circuit = String::from("vj j 0 pulse(0 1 1n 1p 1p 2n 4n)\nrj j jj 1k\ncj jj 0 1p\n");
    let mut names = vec!["i(vj)".to_string()];
    for k in 0..25 {
        // Time constants from 10 fs to 100 ps.
        let c = 1e-17 * 10f64.powf(k as f64 / 6.0);
        circuit += &format!("vr{k} r{k} 0 pulse(0 1 1n 1n 1n 1n 4n)\nrr{k} r{k} q{k} 1k\ncr{k} q{k} 0 {c:e}\n");
        names.push(format!("i(vr{k})"));
    }
    for reltol in [1e-2, 1e-3] {
        let others = is_the_same_alone(&format!("{circuit}.options reltol={reltol}\n.tran 500p 9n\n"), &names);
        assert!(others > 1000, "reltol {reltol}: {others}");
    }
}
