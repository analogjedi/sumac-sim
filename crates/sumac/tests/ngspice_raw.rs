/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Raw files written by ngspice can be read, and a circuit built here gives the
//! names and values ngspice gives for the same netlist.

mod tools;

use sumac::circuit::{Analysis, Circuit, Device, Kind, Source, Sweep, SweepScale, SweepTarget, GROUND};
use sumac::{raw, Design};
use std::path::PathBuf;
use std::process::Command;

#[test]
fn ngspice_agrees_on_names_and_values() {
    let Some(program) = tools::ngspice("ngspice_agrees_on_names_and_values") else { return };
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-raw", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    // Without one here ngspice takes the start file of the user's home. That of the SkyWater kit asks for KLU, which
    // refuses .noise.
    std::fs::write(folder.join(".spiceinit"), "").unwrap();
    let deck = "linear\nv1 in 0 dc 1 ac 1\ni1 0 x dc 1m\nr1 in out 1k\nc1 out 0 1n\nl1 out y 1u\n\
                r2 y 0 1k\nrx x 0 1k\ne1 e 0 out 0 2\nre e 0 1k\n\
                .op\n.dc v1 0 1 0.5\n.dc i1 0 1m 0.5m\n.dc temp 0 50 25\n.ac dec 2 1k 100k\n.noise v(out) v1 dec 200 1k 100meg\n.end\n";
    std::fs::write(folder.join("linear.cir"), deck).unwrap();

    let mut c = Circuit::new("linear");
    let [a, x, out, y, e] = ["in", "x", "out", "y", "e"].map(|n| c.node(n));
    let mut ac = Source::dc(1.0);
    ac.ac_mag = 1.0;
    c.add(Device::new("v1", Kind::VSource, &[a, GROUND]).with_source(ac)).unwrap();
    c.add(Device::new("i1", Kind::ISource, &[GROUND, x]).with_source(Source::dc(1e-3))).unwrap();
    c.add(Device::new("r1", Kind::Resistor, &[a, out]).with("r", 1e3)).unwrap();
    c.add(Device::new("c1", Kind::Capacitor, &[out, GROUND]).with("c", 1e-9)).unwrap();
    c.add(Device::new("l1", Kind::Inductor, &[out, y]).with("l", 1e-6)).unwrap();
    c.add(Device::new("r2", Kind::Resistor, &[y, GROUND]).with("r", 1e3)).unwrap();
    c.add(Device::new("rx", Kind::Resistor, &[x, GROUND]).with("r", 1e3)).unwrap();
    c.add(Device::new("e1", Kind::Vcvs, &[e, GROUND, out, GROUND]).with("gain", 2.0)).unwrap();
    c.add(Device::new("re", Kind::Resistor, &[e, GROUND]).with("r", 1e3)).unwrap();
    let sweep = |target, stop, step| Analysis::Dc { sweeps: vec![Sweep { target, start: 0.0, stop, step }] };
    c.analyses = vec![
        Analysis::Op,
        sweep(SweepTarget::Source(0), 1.0, 0.5),
        sweep(SweepTarget::Source(1), 1e-3, 0.5e-3),
        sweep(SweepTarget::Temperature, 50.0, 25.0),
        Analysis::Ac { scale: SweepScale::Decade, points: 2, start: 1e3, stop: 1e5 },
        Analysis::Noise {
            output: (out, GROUND),
            input: 0,
            scale: SweepScale::Decade,
            points: 200,
            start: 1e3,
            stop: 1e8,
        },
    ];
    let ours = Design::from_circuit(c).run().unwrap();
    assert!(ours.error().is_none(), "{:?}", ours.error());

    for ascii in ["0", "1"] {
        let path = folder.join(format!("ngspice{ascii}.raw"));
        let mut command = Command::new(&program);
        command.arg("-b").arg("-r").arg(&path).arg("linear.cir").current_dir(&folder);
        if ascii == "1" {
            command.env("SPICE_ASCIIRAWFILE", "1");
        }
        command.output().unwrap();
        let theirs = raw::read(&path).unwrap();
        assert_eq!(theirs.len(), ours.plots.len());
        for plot in &ours.plots {
            // ngspice orders the analyses its own way; match them by content.
            let other = theirs
                .iter()
                .find(|p| p.info.name == plot.info.name && (p.info.signals[0] == plot.info.signals[0]))
                .unwrap_or_else(|| panic!("ngspice has no {} over {:?}", plot.info.name, plot.info.signals[0]));
            assert_eq!(other.points(), plot.points(), "{}", plot.info.name);
            assert_eq!(other.info.signals.len(), plot.info.signals.len(), "{:?}", other.info.signals);
            let width = plot.info.width();
            for (signal, ours) in plot.info.signals.iter().zip(&plot.columns) {
                let theirs = other.signal(&signal.name).unwrap_or_else(|| panic!("ngspice has no {}", signal.name));
                for (k, (a, b)) in ours.iter().zip(theirs).enumerate() {
                    // ngspice leaves noise in the imaginary part of the scale.
                    if signal.name == "frequency" && k % width == 1 {
                        continue;
                    }
                    // Both solve a linear circuit directly: only rounding differs.
                    // Noise depends on physical constants, and totals on how
                    // they are integrated. ngspice needs a fine sweep for an
                    // accurate input-referred total: at 5 points per decade it
                    // is 25 percent high here, at 200 within 0.6 percent.
                    let allowed = match plot.info.name.as_str() {
                        "Noise Spectral Density Curves" if signal.name != "frequency" => 1e-5 * b.abs(),
                        "Integrated Noise" => 1e-2 * b.abs(),
                        _ => 1e-9 * b.abs() + 1e-12,
                    };
                    assert!((a - b).abs() <= allowed, "{}: {a} vs ngspice {b}", signal.name);
                }
            }
        }
    }
}
