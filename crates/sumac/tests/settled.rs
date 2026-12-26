/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What settles within femtoseconds after a corner is passed over by a step that is long enough,
//! and not followed: where it swings and is fed, as inside some transistor models, it never ends.
use sumac::{Cancel, Control, Design, LoadOptions, Memory, Progress};
use std::path::Path;
use std::time::Duration;

/// A ramp that ends, a capacitor, and behind it a tank with a period of 6 fs that a source feeds as
/// long as it swings by less than 0.1 mV. The first step after the corner is refused for the current
/// of the ramp alone; the shorter it is made, the larger the error, until it follows the swing. The
/// question what grows is switched off: it finds the tank at once and holds every step for it.
#[test]
fn a_swing_within_femtoseconds_is_not_followed_after_a_corner() {
    let deck = "a fed tank behind a ramp\nva a 0 pwl(0 0 1n 0 2n 1 4n 1)\nca a x 100f\ncx x 0 100f\n\
                lx x 0 0.01f\nbx 0 x i=1m*tanh(10k*v(x))\n.options reltol=1e-4 stability=0\n.tran 10p 4n\n.end\n";
    let design = Design::parse(deck, Path::new("test.cir"), &LoadOptions::default()).unwrap();
    let (cancel, mut out) = (Cancel::new(), Memory::default());
    let mut each = |p: &Progress| {
        if p.steps > 5_000 {
            cancel.request();
        }
    };
    let mut control = Control::new(cancel.clone()).on_progress(Duration::ZERO, &mut each);
    let run = design.run_controlled(&mut out, &mut control).unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    let p = &out.plots[0];
    let (t, amps) = (p.signal("time").unwrap(), p.signal("i(va)").unwrap());
    for (&t, &i) in t.iter().zip(amps) {
        // 100 fF take 0.1 mA while their voltage rises by 1 V in 1 ns, and nothing afterwards.
        let right = if t > 1.01e-9 && t < 1.99e-9 { -1e-4 } else { 0.0 };
        assert!(t > 0.99e-9 && t < 1.01e-9 || t > 1.99e-9 && t < 2.01e-9 || (i - right).abs() < 1e-7, "{i} A at {t} s");
    }
}
