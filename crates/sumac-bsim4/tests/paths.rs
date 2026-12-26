/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! No direct current through the gate, whatever the options and the voltages.

mod support;
use sumac_device::check_paths;
use support::*;

#[test]
fn the_gate_carries_charge_only() {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let (mut networks, mut problems) = (0, Vec::new());
    for t in read("sky130").iter().chain(&read("options")).chain(&read("version46")).filter(|t| t.kind == "dc") {
        let r = Rebuilt::new(t);
        let (b, of_terminal) = (r.batch(), terminals(&r));
        let paths = b.paths();
        // Everything that belongs to the gate is one group, everything else the other.
        let gate = |k: usize| of_terminal[k] == 1;
        for k in 0..b.topology().n_local {
            assert_eq!(paths.current[k] == paths.current[1], gate(k), "{}: {paths:?}", t.title());
            assert_eq!(paths.current[k] == paths.current[0], !gate(k), "{}: {paths:?}", t.title());
            assert_eq!(paths.charge[k], paths.charge[0]);
        }
        networks += ((4..of_terminal.len()).any(gate)) as usize;
        let solution = r.solution(t);
        let points = [0.0, 0.5, 2.0].map(|size| {
            let mut x = random.vector(r.system.len(), size);
            x[0] = 0.0;
            x
        });
        for x in points.iter().chain([&solution]) {
            if let Err(e) = check_paths(b, x) {
                problems.push(format!("{}: {e}", t.title()));
            }
        }
    }
    assert!(networks > 0, "no transistor with a resistance at the gate was among them");
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
}
