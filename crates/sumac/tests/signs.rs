/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The sign of a zero and of what is not a number is not the same on every platform, and a
//! result does not show it. `0 / 0` is negative on x86-64 and positive on arm64, and there
//! compilers have given some zeros the wrong sign.

use sumac::{Design, LoadOptions, Run};
use std::path::Path;

fn run(deck: &str) -> Run {
    let run = Design::parse(deck, Path::new("signs.cir"), &LoadOptions::default()).unwrap().run().unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    run
}

/// `quiet` makes no noise, and nothing gets there from `v1`. What gets to `faint` grows with
/// the frequency and is so little at first that its square is zero.
const NOISE: &str = "noise
v1 in 0 dc 1 ac 1
r1 in a 1k
c1 a faint 1e-171
g1 faint 0 faint 0 1
v2 b 0 dc 1
e1 quiet 0 b 0 2
.noise v(quiet) v1 dec 1 1 100
.noise v(faint) v1 dec 1 1 1e20
.end
";

#[test]
fn input_noise_that_is_undefined_has_one_form() {
    let run = run(NOISE);
    let undefined = |plot: usize, signal: &str| -> Vec<u64> {
        let values = run.plots[plot].signal(signal).unwrap().iter();
        values.filter(|v| v.is_nan()).map(|v| v.to_bits()).collect()
    };
    assert_eq!(undefined(0, "inoise_spectrum"), [0x7ff8 << 48; 3]);
    let faint = undefined(2, "inoise_spectrum");
    assert!(faint.len() > 5 && faint.iter().all(|&bits| bits == 0x7ff8 << 48), "{faint:x?}");
    // Where there is no noise it adds nothing to the total, whatever the gain is there: that is the
    // noise of `r1` over the whole band, 4.07 nV times the root of 1e20.
    let total = run.plots[3].signal("v(inoise_total)").unwrap()[0];
    assert!((total / 40.71 - 1.0).abs() < 1e-3, "{total}");
}

/// The imaginary part of `v(in)` is -1 times the sine of 0.
#[test]
fn a_zero_has_no_sign() {
    let run = run("zero\nv1 in 0 ac -1\nr1 in 0 1k\n.ac dec 1 1 10\n.end\n");
    let values = run.plots[0].signal("in").unwrap();
    assert_eq!(values, [-1.0, 0.0, -1.0, 0.0]);
    assert!(values.iter().all(|v| *v != 0.0 || v.is_sign_positive()), "{values:?}");
}
