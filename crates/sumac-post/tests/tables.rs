/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The tables of `.print` and `print`.

mod common;

use common::{Bench, Plot};
use sumac_post::{parse_list, table, table_text, Kind, Row, Table, Values};

fn made(items: &str, bench: &Bench, grid: Option<(f64, f64, f64)>) -> Table {
    table("rc lowpass", &parse_list(items).unwrap(), bench, grid).unwrap()
}

fn columns(table: &Table) -> Vec<(&str, Vec<f64>)> {
    let real = |v: &Values| match v {
        Values::Real(v) => v.clone(),
        Values::Complex(v) => v.iter().flatten().copied().collect(),
    };
    table.columns.iter().map(|c| (c.name.as_str(), real(&c.values))).collect()
}

fn ramp() -> Bench {
    let plot = Plot::new("tran1", Kind::Tran)
        .real("time", "s", &[0.0, 1.0, 3.0, 4.0])
        .real("v(a)", "V", &[0.0, 2.0, 6.0, 0.0])
        .real("i(v1)", "A", &[0.0, -1.0, -1.0, 0.0]);
    Bench { plots: vec![plot], parameters: vec![("k".into(), 10.0)], ..Bench::default() }
}

#[test]
fn rows_of_the_plot_and_rows_on_the_print_step() {
    let bench = ramp();
    let t = made("v(a) half=par('v(a)/2') k", &bench, None);
    assert_eq!(
        columns(&t),
        [
            ("time", vec![0.0, 1.0, 3.0, 4.0]),
            ("v(a)", vec![0.0, 2.0, 6.0, 0.0]),
            ("half", vec![0.0, 1.0, 3.0, 0.0]),
            ("k", vec![10.0; 4]),
        ]
    );
    assert_eq!(t.columns.iter().map(|c| c.unit.as_str()).collect::<Vec<_>>(), ["s", "V", "V", ""]);
    // On the straight lines, and only as far as the data reaches.
    let t = made("v(a) k", &bench, Some((0.0, 1.5, 100.0)));
    assert_eq!(columns(&t), [("time", vec![0.0, 1.5, 3.0]), ("v(a)", vec![0.0, 3.0, 6.0]), ("k", vec![10.0; 3])]);
    let t = made("v(a)", &bench, Some((0.5, 1.0, 3.5)));
    assert_eq!(columns(&t), [("time", vec![0.5, 1.5, 2.5, 3.5]), ("v(a)", vec![1.0, 3.0, 5.0, 3.0])]);
    // The scale is not shown twice, and `all` leaves it out.
    let t = made("time v(a) all", &bench, None);
    assert_eq!(columns(&t).iter().map(|c| c.0).collect::<Vec<_>>(), ["time", "v(a)", "v(a)", "i(v1)"]);
    assert_eq!(columns(&made("alli", &bench, None)).len(), 2);
    let problem = |items: &str, grid| table("", &parse_list(items).unwrap(), &bench, grid).unwrap_err().message;
    assert_eq!(problem("v(a)", Some((0.0, 1e-9, 4.0))), "a table with 4000000001 rows: choose a larger step");
    assert_eq!(problem("v(b)", None), "v(b) is not among the results: no such node, or not saved");
}

/// A row at which nothing was solved is no value of the signal at that moment.
#[test]
fn rows_within_a_step_are_no_points_of_the_grid() {
    let mut bench = ramp();
    bench.plots[0].rows = Some(vec![Row::Point, Row::Within, Row::Point, Row::Point]);
    let t = made("i(v1)", &bench, Some((0.0, 1.5, 4.0)));
    assert_eq!(columns(&t)[1], ("i(v1)", vec![0.0, -0.5, -1.0]));
    // Without a grid the table has the other rows, and what is no signal stays whole.
    let t = made("v(a) length(v(a))", &bench, None);
    let c = columns(&t);
    assert_eq!((c[0].1.len(), c[1].1.len(), c[2].1.clone()), (3, 3, vec![4.0; 3]));
}

/// Vectors that have nothing to do with the plot stand without its scale, and the shorter one
/// goes on with its last value.
#[test]
fn vectors_of_other_lengths() {
    let t = made("vector(3) 7", &ramp(), None);
    assert_eq!(columns(&t), [("vector(3)", vec![0.0, 1.0, 2.0]), ("7", vec![7.0; 3])]);
    let op = Plot::new("op1", Kind::Op).real("v(a)", "V", &[1.5]).real("i(v1)", "A", &[-1e-3]);
    let bench = Bench { plots: vec![op], ..Bench::default() };
    assert_eq!(columns(&made("i(v1) v(a)", &bench, None)), [("i(v1)", vec![-1e-3]), ("v(a)", vec![1.5])]);
}

#[test]
fn the_text_of_a_table() {
    let line = "-".repeat(80);
    let t = made("v(a) i(v1)", &ramp(), None);
    assert_eq!(
        table_text(&t),
        format!(
            "{blank:35}rc lowpass\n{blank:35}Transient Analysis\n{line}\n\
             Index   time            v(a)            i(v1)\n{line}\n\
             0\t0.000000e+00\t0.000000e+00\t0.000000e+00\n\
             1\t1.000000e+00\t2.000000e+00\t-1.00000e+00\n\
             2\t3.000000e+00\t6.000000e+00\t-1.00000e+00\n\
             3\t4.000000e+00\t0.000000e+00\t0.000000e+00\n",
            blank = ""
        )
    );
    let ac = Plot::new("ac1", Kind::Ac)
        .complex("frequency", "Hz", &[[1.0, 0.0], [10.0, 0.0]])
        .complex("v(out)", "V", &[[1.0, 0.0], [0.5, -0.5]]);
    let bench = Bench { plots: vec![ac], ..Bench::default() };
    let text = table_text(&made("v(out) vdb(out)", &bench, None));
    assert_eq!(
        text.lines().skip(3).filter(|l| *l != line).collect::<Vec<_>>(),
        [
            "Index   frequency       re(v(out))      im(v(out))      vdb(out)",
            "0\t1.000000e+00\t1.000000e+00\t0.000000e+00\t0.000000e+00",
            "1\t1.000000e+01\t5.000000e-01\t-5.00000e-01\t-3.01030e+00",
        ]
    );
}
