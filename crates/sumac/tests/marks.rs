/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the commands make of the rows of a transient analysis. Some of them are no points: they
//! are there for the charge that has flowed, and are no measurement of their moment.

use sumac::post::Values;
use sumac::{Control, Design, LoadOptions, Mark, Outcome, Plot, PlotInfo, Rules, Sink, Step};
use std::path::Path;

/// A pulse into a resistor and a capacitor. The source delivers 1 nC at each rise.
const PULSE: &str = "pulse
v1 a 0 pulse(0 1 1u 10n 10n 5u 12u)
r1 a b 1k
c1 b 0 1n
.tran 2u 24u
";

fn simulate(cards: &str) -> Outcome {
    let design = Design::parse(&format!("{PULSE}{cards}.end\n"), Path::new("deck.cir"), &LoadOptions::default()).unwrap();
    let outcome = design.simulate(&Rules::default(), &mut Control::default()).unwrap();
    assert_eq!(outcome.error().map(ToString::to_string), None);
    outcome
}

fn value(step: &Step, name: &str) -> f64 {
    let found = step.measured.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("no measurement {name}"));
    found.value.unwrap_or_else(|| panic!("{name}: {:?}", found.why))
}

/// Time, the current of the source and the mark, of all rows.
fn rows(p: &Plot) -> Vec<(f64, f64, Mark)> {
    let (t, i) = (p.signal("time").unwrap(), p.signal("i(v1)").unwrap());
    (0..t.len()).map(|k| (t[k], i[k], p.marks[k])).collect()
}

/// The line through some rows at a moment.
fn at(rows: &[(f64, f64, Mark)], t: f64) -> f64 {
    let k = rows.iter().rposition(|r| r.0 <= t).unwrap();
    match rows.get(k + 1) {
        Some(next) => rows[k].1 + (next.1 - rows[k].1) * (t - rows[k].0) / (next.0 - rows[k].0),
        None => rows[k].1,
    }
}

const CARDS: &str = ".meas tran charge integ i(v1) from=0.5u to=5.9u
.meas tran low min i(v1)
.meas tran there find i(v1) at=TIME
.print tran i(v1)
";

/// The charge takes all rows. The extreme of a signal, its value at a moment and a table take the
/// solved ones: at the moment of a row that was not solved the current is something else.
#[test]
fn the_charge_takes_all_rows_and_a_value_the_solved_ones() {
    // The row that lies farthest from the line through its solved neighbours.
    let all = rows(&simulate(".save v(b) i(v1)\n").steps[0].run.as_ref().unwrap().plots[0]);
    let solved: Vec<_> = all.iter().copied().filter(|r| r.2 != Mark::Within).collect();
    let off = |r: &(f64, f64, Mark)| (r.1 - at(&solved, r.0)).abs();
    let far = all.iter().filter(|r| r.2 == Mark::Within).max_by(|a, b| off(a).total_cmp(&off(b))).unwrap();
    assert!(off(far) > 5e-6, "{far:?} is {:e} A off, and this test sees nothing", off(far));

    let cards = CARDS.replace("TIME", &format!("{:e}", far.0));
    for block in [false, true] {
        // The same as cards of the deck and as commands of a block.
        let outcome = if block {
            let commands = cards.replace(".meas", "meas").replace(".print tran", "print");
            simulate(&format!(".control\nrun\n{commands}.endc\n"))
        } else {
            simulate(&format!("{cards}.save v(b) i(v1)\n"))
        };
        let step = &outcome.steps[0];
        let plot = &step.run.as_ref().unwrap().plots[0];
        let (found, line) = (value(step, "there"), at(&solved, far.0));
        assert!((found - line).abs() < 1e-9 * line.abs(), "block {block}: {found:e} A, and the solved rows say {line:e} A");
        let lowest = solved.iter().map(|r| r.1).fold(0.0, f64::min);
        assert_eq!(value(step, "low"), lowest, "block {block}");
        // The window ends 4.9 time constants after the rise.
        let state = plot.signal("v(b)").unwrap();
        let t = plot.signal("time").unwrap();
        let k = t.iter().position(|t| *t >= 5.9e-6).unwrap();
        let part = (5.9e-6 - t[k - 1]) / (t[k] - t[k - 1]);
        let delivered = 1e-9 * (state[k - 1] + (state[k] - state[k - 1]) * part);
        let charge = -value(step, "charge");
        assert!((charge - delivered).abs() < 1e-3 * delivered, "block {block}: {charge:e} C of {delivered:e} C");
        // The plot has every row, and each says what it is.
        assert_eq!(plot.marks, all.iter().map(|r| r.2).collect::<Vec<_>>(), "block {block}");
    }

    // A table on the print step.
    let step = &simulate(&cards).steps[0];
    let Values::Real(times) = &step.tables[0].columns[0].values else { panic!("no times") };
    let Values::Real(shown) = &step.tables[0].columns[1].values else { panic!("no currents") };
    for (t, i) in times.iter().zip(shown) {
        assert!((i - at(&solved, *t)).abs() < 1e-12, "{i:e} A at {t:e} s");
    }
}

/// A table without a grid has the rows at which something was solved, each with its own number.
#[test]
fn a_table_of_a_block_has_the_solved_rows() {
    let outcome = simulate(".control\nrun\nprint i(v1)\n.endc\n");
    let step = &outcome.steps[0];
    let marks = &step.run.as_ref().unwrap().plots[0].marks;
    let solved: Vec<usize> = (0..marks.len()).filter(|&k| marks[k] != Mark::Within).collect();
    assert!(solved.len() < marks.len());
    let text: String = step.output.iter().map(|l| format!("{}\n", l.text)).collect();
    let numbers: Vec<usize> = text.lines().filter_map(|l| l.split_once('\t')?.0.parse().ok()).collect();
    assert_eq!(numbers, solved);
    assert_eq!(step.tables[0].columns[1].values.len(), solved.len());
}

/// Counts what it is given.
#[derive(Default)]
struct Counted {
    only: bool,
    points: usize,
    others: usize,
}
impl Sink for Counted {
    fn begin(&mut self, _: &PlotInfo) -> Result<(), sumac::Error> {
        Ok(())
    }
    fn point(&mut self, _: &[f64]) -> Result<(), sumac::Error> {
        self.points += 1;
        Ok(())
    }
    fn row(&mut self, row: &[f64], mark: Mark) -> Result<(), sumac::Error> {
        if mark == Mark::Point {
            return self.point(row);
        }
        self.others += 1;
        Ok(())
    }
    fn points_only(&self) -> bool {
        self.only
    }
    fn end(&mut self) -> Result<(), sumac::Error> {
        Ok(())
    }
}

/// Whoever wants the points alone in his file gets them, from a run, a sweep and a block. What is
/// measured stays the same: the charge is that of all rows.
#[test]
fn points_alone_in_the_file_change_no_measurement() {
    let card = ".meas tran charge integ i(v1) from=0.5u to=5.9u\n";
    for cards in [
        card.to_string(),
        format!("{card}.step param x list 1 2\n"),
        format!(".control\nrun\n{}.endc\n", &card[1..]),
    ] {
        let design = Design::parse(&format!("{PULSE}{cards}.end\n"), Path::new("deck.cir"), &LoadOptions::default()).unwrap();
        let run = |only: bool| {
            let mut file = Counted { only, ..Counted::default() };
            let mut charges = Vec::new();
            let mut each = |step: Step| {
                charges.push(value(&step, "charge").to_bits());
                Ok(())
            };
            design.simulate_into(&Rules::default(), &mut Control::default(), Some(&mut file), &mut each).unwrap();
            (file, charges)
        };
        let ((all, charges), (points, same)) = (run(false), run(true));
        assert!(all.others > 0, "{cards}");
        assert_eq!((points.points, points.others), (all.points, 0), "{cards}");
        assert_eq!(charges, same, "{cards}");
    }
}

/// Two currents that flow into a node add up to the third one at every moment at which the circuit
/// was solved. In a row that holds the charge of each they need not, and what a block asks of a
/// signal is not asked of such a row.
#[test]
fn functions_of_a_block_look_at_the_solved_rows() {
    let block = "a diode on a ramp
i2 0 a pulse 2u 20u 50n 50n 50n 1u 2u
r2 a 0 50k
b2 a 0 i=1e-14*(exp(v(a)/26m)-1)
.save v(a) i(i2) i(b2) i(r2)
.control
tran 10n 5u
let rest = i(i2)-i(b2)-i(r2)
let most = vecmax(abs(rest))
let n = length(rest)
let last = avg(i(r2))[n-1]
let mean = mean(i(r2))
let steepest = vecmax(deriv(i(b2)))
.endc
.end
";
    let design = Design::parse(block, Path::new("deck.cir"), &LoadOptions::default()).unwrap();
    let outcome = design.simulate(&Rules::default(), &mut Control::default()).unwrap();
    assert_eq!(outcome.error().map(ToString::to_string), None);
    let plots = &outcome.steps[0].run.as_ref().unwrap().plots;
    let p = &plots[0];
    let one = |name: &str| plots.iter().find_map(|p| p.signal(name)).unwrap_or_else(|| panic!("no {name}"))[0];
    let within = |k: &usize| p.marks[*k] == Mark::Within;
    let rest = p.signal("rest").unwrap();
    let most = |of: &mut dyn Iterator<Item = usize>| of.map(|k| rest[k].abs()).fold(0.0, f64::max);
    let held = most(&mut (0..rest.len()).filter(within));
    let solved = most(&mut (0..rest.len()).filter(|k| !within(k)));
    assert!(held > 2e-8 && solved < 1e-9, "{held:e} A in rows that hold a charge and {solved:e} A in the others");
    assert_eq!(one("most"), solved);
    assert_eq!(one("n"), rest.len() as f64);
    let i: Vec<f64> = p.signal("i(v_r2)").unwrap().iter().zip(&p.marks).filter(|r| *r.1 != Mark::Within).map(|r| *r.0).collect();
    let mean = i.iter().sum::<f64>() / i.len() as f64;
    assert!((one("mean") - mean).abs() < 1e-12 * mean && (one("last") - mean).abs() < 1e-12 * mean, "{:e}, {:e} and {mean:e}", one("mean"), one("last"));
    // The whole ramp is 18 uA in 50 ns, and the diode takes less than that.
    assert!(one("steepest") > 100.0 && one("steepest") <= 360.0, "{}", one("steepest"));
}
