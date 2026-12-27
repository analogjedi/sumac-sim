/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The node for the temperature of a transistor.

use sumac::{Design, LoadOptions};
use std::path::Path;

/// A source on the thermal node of a transistor that does not heat itself does nothing to it.
/// One line for each such node says so, with what to set. A resistor there asks for nothing.
#[test]
fn a_source_that_no_temperature_follows_is_told() {
    let warnings = |card: &str, more: &str| {
        let deck = format!("thermal\nvx c 0 1\nvb b 0 0.7\nrs s 0 1\n.model x npn level=4 {card}\n{more}\n.op\n.end\n");
        let run = Design::parse(&deck, Path::new("thermal.cir"), &LoadOptions::default()).unwrap().run().unwrap();
        assert!(run.error().is_none(), "{more}: {:?}", run.error());
        run.warnings
    };
    let told = |first: &str, why: &str, set: &str| {
        format!(
            "source '{first}, whose thermal node 'dt' it is on: the transistor does not heat itself, because its model 'x' \
             has {why}. With {set} there its temperature follows the node; 'dtemp' of the transistor makes it warmer \
             without that"
        )
    };
    let one = "q1 c b 0 s dt x";
    for (card, why, set) in [
        ("", "no rth above 0", "rth above 0"),
        ("rth=0", "no rth above 0", "rth above 0"),
        ("rth=300 selft=0", "selft = 0", "selft = 1"),
        ("selft=0", "no rth above 0, and selft = 0", "rth above 0 and selft = 1"),
    ] {
        assert_eq!(warnings(card, &format!("{one}\nvt dt 0 20")), [told("vt' has no effect on q1", why, set)]);
    }
    // Every kind of source, at either end.
    let whys = ("no rth above 0", "rth above 0");
    for source in ["it 0 dt 1m", "it dt 0 1m", "bt dt 0 v=20", "bt 0 dt i=1m", "et dt 0 c 0 1", "gt 0 dt c 0 1", "ft 0 dt vx 1", "ht dt 0 vx 1"] {
        let found = warnings("", &format!("{one}\n{source}"));
        assert_eq!(found, [told(&format!("{}' has no effect on q1", &source[..2]), whys.0, whys.1)], "{source}");
    }
    // Three transistors and two sources on one node make one line, two nodes two.
    let three = "q1 c b 0 s dt x\nq2 c b 0 s dt x\nq3 c b 0 s dt x\nit 0 dt 1m\nvt dt 0 20";
    assert_eq!(warnings("", three), [told("it' has no effect on q1 and 2 more", whys.0, whys.1)]);
    assert_eq!(warnings("", "q1 c b 0 s dt x\nq2 c b 0 s t2 x\nvt dt 0 20\nv2 t2 0 20").len(), 2);
    // Nothing that sets a temperature: resistors, one of them an expression, ground, or a node that nobody drives.
    for more in ["rt dt 0 1g", "rt dt 0 r='1k+v(c)'", "ct dt 0 1p", "", "vt d 0 20\nrt d 0 1k"] {
        assert_eq!(warnings("rth=300 selft=0", &format!("{one}\n{more}")), Vec::<String>::new(), "{more}");
    }
    assert!(warnings("", "q1 c b 0 s 0 x\nvt dt 0 20").is_empty());
    // One that heats itself follows its source.
    assert!(warnings("rth=300", &format!("{one}\nvt dt 0 20")).is_empty());
}
