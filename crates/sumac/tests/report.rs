/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the command shows, to the letter: text for a person, JSON for a program.

use sumac::{About, Control, Design, LoadOptions, Outcome, Rules};
use std::path::Path;

fn simulate(text: &str) -> Outcome {
    let design = Design::parse(text, Path::new("rc.cir"), &LoadOptions::default()).unwrap();
    design.simulate(&Rules::default(), &mut Control::default()).unwrap()
}

fn about(title: &str) -> About {
    About { deck: "decks/rc.cir".into(), title: title.into(), program: "sumac 0.0.3".into(), ..About::default() }
}

#[test]
fn a_deck_of_analyses() {
    let outcome = simulate(
        "rc lowpass
v1 in 0 dc 1 ac 1 pwl(0 1 1 1)
r1 in out 1k
r2 out 0 1k
.op
.dc v1 0 2 0.5
.tran 1m 5m
.ac dec 10 1 1meg
.noise v(out) v1 lin 1 1k 1k
.end
",
    );
    let rows = outcome.steps[0].extent(2).unwrap().rows;
    let noise = |name: &str| {
        let plots = &outcome.steps[0].run.as_ref().unwrap().plots;
        plots[5].signal(name).unwrap()[0]
    };
    let expected = format!(
        "rc lowpass
operating point
  v(in)      1.000000e+00 V
  v(out)     5.000000e-01 V
  i(v1)     -5.000000e-04 A
DC sweep: 0 V to 2 V, 5 rows
transient analysis: 0 s to 5 ms, {rows} rows
AC analysis: 1 Hz to 1 MHz, 61 rows
noise analysis: 1 kHz, 1 row
summed noise
  v(onoise_total)     {} V
  v(inoise_total)     {} V
waveforms: add --raw rc.raw and open it in a viewer; --json gives all the rest as data
",
        sumac::post::figure(noise("v(onoise_total)")),
        sumac::post::figure(noise("v(inoise_total)"))
    );
    assert_eq!(outcome.text(&about("rc lowpass")), expected);
    let quiet = About { raw: true, ..about("rc lowpass") };
    assert!(!outcome.text(&quiet).contains("waveforms"));
    // Nothing but an operating point has no waveforms.
    let outcome = simulate("t\nv1 a 0 -2\n.op\n");
    assert_eq!(outcome.text(&about("t")), "t\noperating point\n  v(a)     -2.000000e+00 V\n  i(v1)     0.000000e+00 A\n");
}

#[test]
fn a_deck_with_measurements() {
    let outcome = simulate(
        "triangle
v1 out 0 pwl(0 0 1m 1 2m 0 3m 1 4m 0)
r1 out 0 1k
.tran 2m 4m
.meas tran trise trig v(out) val=0.1 rise=1 targ v(out) val=0.9 rise=1
.meas tran vmax max v(out)
.meas tran vavg avg v(out) from=1m to=3m
.meas tran tcross when v(out)=5
.meas tran half param='vmax/2'
.meas ac gain max vm(out)
.print tran v(out)
.end
",
    );
    let rows = outcome.steps[0].extent(0).unwrap().rows;
    let line = "-".repeat(80);
    let expected = format!(
        "triangle
transient analysis: 0 s to 4 ms, {rows} rows
{blank:36}triangle
{blank:36}Transient Analysis
{line}
Index   time            v(out)
{line}
0\t0.000000e+00\t0.000000e+00
1\t2.000000e-03\t0.000000e+00
2\t4.000000e-03\t0.000000e+00
measurements, transient analysis
  trise  =  8.000000e-04   trig 1.000000e-04   targ 9.000000e-04
  vmax   =  1.000000e+00   at 1.000000e-03
  vavg   =  5.000000e-01   from 1.000000e-03 to 3.000000e-03
  tcross    failed: v(out) never reaches 5 between 0 s and 4 ms
  half   =  5.000000e-01
measurements, AC analysis
  gain    failed: the deck runs no AC analysis
waveforms: add --raw rc.raw and open it in a viewer; --json gives all the rest as data
",
        blank = ""
    );
    assert_eq!(outcome.text(&about("triangle")), expected);
}

/// A second analysis of one kind gives each result again: the heading says which one it is from.
/// Two cards of one name do not make a second heading.
#[test]
fn measurements_of_two_analyses_of_one_kind() {
    let outcome = simulate(
        "t\nv1 a 0 1\nr1 a 0 1k\n.dc v1 0 1 1\n.op\n.dc v1 0 2 1\n.meas dc x max v(a)\n.meas dc x min v(a)\n.end\n",
    );
    let text = outcome.text(&about("t"));
    let expected = "measurements, DC sweep dc1
  x =  1.000000e+00   at 1.000000e+00
  x =  0.000000e+00   at 0.000000e+00
measurements, DC sweep dc2
  x =  2.000000e+00   at 2.000000e+00
  x =  0.000000e+00   at 0.000000e+00
waveforms:";
    assert!(text.contains(expected), "{text}");
}

/// The steps of a sweep stand one after the other, and at the end all measurements together.
#[test]
fn a_swept_deck() {
    let step = |index: usize, rx: f64, top: &str| {
        let mut outcome = simulate(&format!("sweep\nv1 a 0 1\nr1 a b 1k\nr2 b 0 {rx}\n.dc v1 0 1 1\n.meas dc top max v(b)\n.meas dc t {top}\n"));
        let mut step = outcome.steps.remove(0);
        step.index = index;
        step.values = vec![("rx".to_string(), rx), ("temp".to_string(), 27.0)];
        step
    };
    let steps = vec![step(0, 1e3, "when v(b)=0.25"), step(1, 3e3, "when v(b)=5")];
    let outcome = Outcome { steps, ..Outcome::default() };
    assert_eq!(
        outcome.text(&about("sweep")),
        "sweep
step 1 of 2: rx=1000 temp=27
DC sweep: 0 V to 1 V, 2 rows
measurements, DC sweep
  top =  5.000000e-01   at 1.000000e+00
  t   =  5.000000e-01
step 2 of 2: rx=3000 temp=27
DC sweep: 0 V to 1 V, 2 rows
measurements, DC sweep
  top =  7.500000e-01   at 1.000000e+00
  t      failed: v(b) never reaches 5 between 0 V and 1 V
measurements of all steps
  step    rx  temp           top             t
     1  1000    27  5.000000e-01  5.000000e-01
     2  3000    27  7.500000e-01        failed
waveforms: add --raw rc.raw and open it in a viewer; --json gives all the rest as data
"
    );
}

#[test]
fn json() {
    let mut outcome = simulate(
        "a \"small\" deck
v1 a 0 dc 1 ac 1
.op
.dc v1 0 2 1
.ac lin 1 1k 1k
.meas dc x find v(a) at=0.5
.meas dc y when v(a)=9
.print ac v(a)
.end
",
    );
    outcome.steps[0].values = vec![("rx".to_string(), 2000.0)];
    outcome.steps[0].output = vec![sumac::Line { error: false, text: "a\tline".into() }];
    outcome.steps[0].quit = Some(2);
    outcome.warnings = vec!["one\nthing".to_string()];
    let expected = r#"{"format": 1, "program": "sumac 0.0.3", "deck": "decks/rc.cir", "title": "a \"small\" deck", "exit": 0, "warnings": ["one\nthing"],
 "steps": [
{"index": 0, "values": {"rx": 2000.0}, "error": null, "quit": 2, "plots": [
{"name": "op1", "kind": "op", "rows": 1, "complete": true, "signals": [{"name": "v(a)", "unit": "V", "value": 1.0}, {"name": "i(v1)", "unit": "A", "value": 0.0}]},
{"name": "dc1", "kind": "dc", "rows": 3, "complete": true, "signals": [{"name": "v(v-sweep)", "unit": "V"}, {"name": "v(a)", "unit": "V"}, {"name": "i(v1)", "unit": "A"}]},
{"name": "ac1", "kind": "ac", "rows": 1, "complete": true, "signals": [{"name": "frequency", "unit": "Hz", "value": [1000.0, 0.0]}, {"name": "v(a)", "unit": "V", "value": [1.0, 0.0]}, {"name": "i(v1)", "unit": "A", "value": [0.0, 0.0]}]}],
"measures": [
{"name": "x", "analysis": "dc", "form": "find-at", "value": 0.5, "at": 0.5, "from": null, "to": null, "trig": null, "targ": null, "why": null},
{"name": "y", "analysis": "dc", "form": "when", "value": null, "at": null, "from": null, "to": null, "trig": null, "targ": null, "why": "v(a) never reaches 9 between 0 V and 2 V"}],
"tables": [
{"analysis": "ac", "columns": ["frequency", "v(a)"], "units": ["Hz", "V"], "data": [[1000.0], [[1.0, 0.0]]]}],
"fourier": [], "output": [{"error": false, "text": "a\tline"}]}
]}
"#;
    // Where a line ends means nothing.
    let flat = |s: &str| s.replace(['\n', ' '], "");
    assert_eq!(flat(&outcome.json(&about("a \"small\" deck"))), flat(expected));
}
