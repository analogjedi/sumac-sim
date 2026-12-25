/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Prints what a netlist becomes: `cargo run --example expand -- deck.cir [temperature]`

use sumac_circuit::Circuit;
use sumac_netlist::{Deck, Dialect, Variant};
use std::path::Path;

fn print(c: &Circuit) {
    println!("* {}", c.title);
    for (k, m) in c.models.iter().enumerate() {
        println!("model {k} {} {:?} with {} parameters", m.name, m.kind, m.params.len());
    }
    for d in &c.devices {
        let nodes: Vec<&str> = d.nodes.iter().map(|n| c.node_name(*n)).collect();
        print!("{} {:?} ({})", d.name, d.kind, nodes.join(" "));
        if let Some(m) = d.model {
            print!(" model {m}");
        }
        for (name, value) in d.params.iter() {
            print!(" {name}={value:e}");
        }
        for control in &d.controls {
            print!(" <- {}", c.devices[*control as usize].name);
        }
        if let Some(s) = &d.source {
            print!(" {s:?}");
        }
        if let Some(b) = &d.behavior {
            print!(" {:?} of {:?}", b.program.expr(), b.inputs);
        }
        println!();
    }
    println!("{:?}", c.options);
    for a in &c.analyses {
        println!("{a:?}");
    }
    let volts = |list: &[(u32, f64)]| list.iter().map(|(n, v)| format!(" v({})={v}", c.node_name(*n))).collect::<String>();
    println!("ic{}\nnodeset{}\nsave {:?}", volts(&c.ics), volts(&c.nodesets), c.saves);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(path) = args.get(1) else {
        eprintln!("usage: expand deck.cir [temperature]");
        std::process::exit(2);
    };
    let temp = args.get(2).and_then(|t| t.parse().ok());
    let circuit = Deck::load(Path::new(path), &Dialect::default())
        .and_then(|deck| deck.elaborate(&Variant { temp, ..Variant::default() }));
    match circuit {
        Ok(c) => {
            print(&c);
            for w in &c.warnings {
                println!("warning: {w}");
            }
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}
