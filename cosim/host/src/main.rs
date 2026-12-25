/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `adapters EXAMPLE LANGUAGE`: build the digital part of an example, run it
//! with its circuit and print what happened.

use sumac_cosim::{Library, LibraryOptions};
use sumac_cosim_adapters::*;

fn main() -> Result<(), AnyError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [name, language] = args.as_slice() else {
        return Err("usage: adapters sar|pll|pwm verilator|icarus|python".into());
    };
    if !matches!(name.as_str(), "sar" | "pll" | "pwm") || (language == "python" && name != "pwm") {
        return Err(format!("there is no example '{name}' in {language}").into());
    }
    let (build_args, source) = example(language, name);
    // Icarus reads the files again whenever an engine is made, so they stay to the end.
    let folder = Scratch::new("example")?;
    let output = folder.library(&format!("{name}-{language}"));
    build(language, &build_args, &[&source], &output)?;
    let engine = Library::open(&output, LibraryOptions::default())?;
    let blind = language == "icarus";
    match name.as_str() {
        "sar" => {
            for vin in [0.1, 0.77, 1.234, 1.7] {
                let library = Library::open(&output, LibraryOptions::default())?;
                let r = sar(library, vin)?;
                println!("{vin} V -> code {} (ideal {}), done {}", r.code, (vin / 1.8 * 256.0) as u32, r.done);
            }
        }
        "pll" => {
            let r = pll(engine, blind.then_some((0.3e-9, 1e-9)))?;
            println!("vctrl {:.4} V (0.8 V in lock), {} VCO edges in 2 us (160)", r.vctrl, r.vco_edges);
            println!("{:?}", r.counters);
        }
        _ => {
            let r = buck(engine, blind.then_some((499e-9, 500e-9)), 150e-6)?;
            println!("vout mean {:.4} V, peak {:.4} V, {} gate edges", r.mean, r.peak, r.gate.len());
            println!("{:?}", r.counters);
        }
    }
    Ok(())
}
