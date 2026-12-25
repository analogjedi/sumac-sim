/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Netlists that are far larger or deeper than any that people write. They work
//! or are refused, without delay and with the stack of an ordinary thread.

mod common;

use common::{circuit, error};
use sumac_circuit::Circuit;
use std::fmt::Write;
use std::time::Instant;

/// Far above what these take, and far below what they would take if the time
/// grew with the square of the size.
const PATIENCE: f64 = 20.0;

fn quickly<T>(what: &str, run: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = run();
    let time = start.elapsed().as_secs_f64();
    println!("{what}: {time:.2} s");
    assert!(time < PATIENCE, "{what} takes {time} s");
    result
}

fn lines(n: usize, line: impl Fn(&mut String, usize)) -> String {
    let mut text = String::new();
    for k in 0..n {
        line(&mut text, k);
        text.push('\n');
    }
    text
}

fn expand(what: &str, text: String) -> Circuit {
    quickly(what, || circuit(&text))
}

#[test]
fn long_lists() {
    const N: usize = 200_000;
    let resistors = lines(N, |t, k| write!(t, "r{k} n{k} n{} {{1k*k}}", k + 1).unwrap());

    let c = expand("many elements", format!(".param k=2\n{resistors}"));
    assert_eq!((c.devices.len(), c.node_count()), (N, N + 2));

    let c = expand("a voltage for every node", format!(".param k=2\n{resistors}{}", lines(N, |t, k| write!(t, ".ic v(n{k})=1").unwrap())));
    assert_eq!(c.ics.len(), N);

    let names = |p: &str| (0..N).map(|k| format!(" {p}{k}")).collect::<String>();
    let wanted = (0..N).map(|k| format!(" v(n{k})")).collect::<String>();
    let c = expand("recording every node", format!(".param k=2\n{resistors}.save{wanted}"));
    assert_eq!(c.saves.len(), N);

    let c = expand("many ports", format!("x1{} s\n.subckt s{}\nr1 p0 p1 1\n.ends", names("n"), names("p")));
    assert_eq!(c.devices.len(), 1);

    let chain = lines(N, |t, k| write!(t, ".param p{k}={{p{}+1}}", k + 1).unwrap());
    let c = expand("a chain of parameters", format!("{chain}.param p{N}=0\nr1 a 0 {{p0}}"));
    assert_eq!(common::param(&c, "r1", "r"), N as f64);

    let c = expand("a long waveform", format!("v1 a 0 pwl({})", (0..N).map(|k| format!("{k}n {} ", k % 2)).collect::<String>()));
    assert!(c.devices[0].source.is_some());

    let c = expand("a value on many lines", format!("r1 a 0\n{}", lines(N, |t, k| write!(t, "+ {}", if k == N / 2 { "1k" } else { "" }).unwrap())));
    assert_eq!(common::param(&c, "r1", "r"), 1e3);
}

#[test]
fn deep_nesting() {
    const N: usize = 100_000;
    let refused = |what: &str, text: String, message: &str| assert_eq!(quickly(what, || error(&text)), message);

    let too_deep = "test.cir:2: expression nested deeper than 500 levels";
    refused("brackets", format!("r1 a 0 {{{}1{}}}", "(".repeat(N), ")".repeat(N)), too_deep);
    refused("signs", format!("r1 a 0 {{{}1}}", "-".repeat(N)), too_deep);
    refused("functions", format!("r1 a 0 {{{}1{}}}", "abs(".repeat(N), ")".repeat(N)), too_deep);
    refused("conditions", format!("r1 a 0 {{{}1{}}}", "1?".repeat(N), ":1".repeat(N)), too_deep);
    refused("a sum", format!("b1 a 0 v=0{}", "+v(a)".repeat(N)), too_deep);

    let too_many = "test.cir:202: subcircuits and conditions are nested more than 200 levels deep";
    refused("definitions", format!("{}{}", lines(N, |t, k| write!(t, ".subckt s{k} a").unwrap()), ".ends\n".repeat(N)), too_many);
    refused(".if in .if", format!("{}{}", ".if (1)\n".repeat(N), ".endif\n".repeat(N)), too_many);

    // Each function calls the one before twice, so the work doubles with each.
    let double = lines(60, |t, k| write!(t, ".func f{}(x) {{f{k}(x)+f{k}(x)}}", k + 1).unwrap());
    let message = "test.cir:63: '{f60(1)}' is too large once its functions are expanded";
    refused("functions that call others twice", format!(".func f0(x) {{x+1}}\n{double}r1 a 0 {{f60(1)}}"), message);
    let message = "test.cir:63: 'f60(v(a))' is too large once its functions are expanded";
    refused("the same with a voltage", format!(".func f0(x) {{x+1}}\n{double}b1 a 0 v=f60(v(a))"), message);

    // Instances of instances work up to the limit.
    let chain = |n: usize| format!("x1 a s0\n{}.subckt s{n} a\nr1 a 0 1\n.ends", lines(n, |t, k| write!(t, ".subckt s{k} a\nx1 a s{}\n.ends", k + 1).unwrap()));
    assert_eq!(expand("instances", chain(199)).devices.len(), 1);
    let message = quickly("more instances", || error(&chain(1000)));
    assert!(message.contains(": subcircuits are nested more than 200 levels deep (in x1.x1."), "{message}");
}

// Each condition once cost a new copy of everything decided before it, which
// came to gigabytes of memory here.
#[test]
fn many_conditions_in_a_row() {
    let ifs = lines(30_000, |t, k| write!(t, ".if (1)\nr{k} a 0 1\n.endif").unwrap());
    let start = Instant::now();
    assert_eq!(circuit(&ifs).devices.len(), 30_000);
    assert_eq!(circuit(&format!("x1 a s\n.subckt s a\n{ifs}.ends")).devices.len(), 30_000);
    let time = start.elapsed().as_secs_f64();
    assert!(time < 5.0, "{time} s");
    // A branch that sets a parameter still counts for the conditions after it.
    let c = circuit(".if (1)\n.param p=2\n.endif\n.if (1)\nr1 a 0 1\n.endif\n.if (p == 2)\nr2 a 0 {p}\n.endif");
    assert_eq!(common::param(&c, "r2", "r"), 2.0);
}
