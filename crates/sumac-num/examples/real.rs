/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Evaluates one of the functions of `sumac_num::real` for `tests/real.py`, which judges
//! the results. Numbers come and go as their 8 bytes, lowest first.
//!
//! ```text
//! real sin < arguments > results
//! ```

use sumac_num::real;
use std::io::{Read, Write};

fn main() -> std::io::Result<()> {
    let name = std::env::args().nth(1).unwrap_or_default();
    let mut bytes = Vec::new();
    std::io::stdin().read_to_end(&mut bytes)?;
    let x: Vec<f64> = bytes.chunks_exact(8).map(|b| f64::from_le_bytes(b.try_into().unwrap())).collect();
    let one: Option<fn(f64) -> f64> = real::ONE_ARGUMENT.iter().find(|f| f.0 == name).map(|f| f.1);
    let two: Option<fn(f64, f64) -> f64> = real::TWO_ARGUMENTS.iter().find(|f| f.0 == name).map(|f| f.1);
    let y: Vec<f64> = match (one, two) {
        (Some(f), _) => x.iter().map(|&x| f(x)).collect(),
        (_, Some(f)) => x.chunks_exact(2).map(|x| f(x[0], x[1])).collect(),
        _ => {
            eprintln!("no function '{name}'");
            std::process::exit(2);
        }
    };
    std::io::stdout().write_all(&y.iter().flat_map(|y| y.to_le_bytes()).collect::<Vec<u8>>())
}
