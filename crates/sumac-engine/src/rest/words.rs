/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What to say about a state that cannot stand. Who reads it knows circuits: say what would
//! swing, how fast and where.

use super::state::Growing;

/// The longest step that is advised, as a part of the period.
const SAMPLED: f64 = 1.0 / 30.0;

/// `10.03 MHz`: a positive number with so many digits, three at least.
pub(crate) fn figures(x: f64, digits: usize, unit: &str) -> String {
    const PREFIXES: [(&str, f64); 12] = [
        ("T", 1e12),
        ("G", 1e9),
        ("M", 1e6),
        ("k", 1e3),
        ("", 1.0),
        ("m", 1e-3),
        ("u", 1e-6),
        ("n", 1e-9),
        ("p", 1e-12),
        ("f", 1e-15),
        ("a", 1e-18),
        ("z", 1e-21),
    ];
    // What the last digit rounds up to 1000 is 1 of the next larger unit.
    let round = x * (1.0 + 0.5 * sumac_num::real::powi(0.1, digits as i32));
    match PREFIXES.iter().find(|p| round >= p.1) {
        Some((prefix, size)) if round < 1e15 => {
            let before = if round >= 100.0 * size { 3 } else if round >= 10.0 * size { 2 } else { 1 };
            format!("{:.*} {prefix}{unit}", digits - before, x / size)
        }
        _ => format!("{x:.*e} {unit}", digits - 1),
    }
}

/// `v(a) would oscillate at 10.03 MHz and grow by e in 73.6 us`, or what it does otherwise.
pub(crate) fn would(m: &Growing) -> String {
    let what = m.nodes.first().map_or("the circuit", String::as_str);
    let time = figures(1.0 / m.rate, 3, "s");
    if m.frequency > 0.0 {
        format!("{what} would oscillate at {} and grow by e in {time}", figures(m.frequency, 4, "Hz"))
    } else {
        format!("{what} would run away, growing by e in {time}")
    }
}

fn also(m: &Growing) -> String {
    match m.nodes.get(1..) {
        Some(others) if !others.is_empty() => format!(" (also {})", others.join(", ")),
        _ => String::new(),
    }
}

fn more(modes: &[Growing]) -> String {
    match modes.len() - 1 {
        0 => String::new(),
        1 => " 1 more mode grows.".into(),
        n => format!(" {n} more modes grow."),
    }
}

/// About an operating point. The first of `modes` is the fastest.
pub(crate) fn operating_point(modes: &[Growing]) -> String {
    let first = &modes[0];
    let rests = if first.frequency > 0.0 { "" } else { " A latch or an oscillator rests like this at its balance." };
    format!("the operating point is not stable: {}{}.{rests}{}", would(first), also(first), more(modes))
}

/// About a small-signal analysis.
pub(crate) fn small_signals(modes: &[Growing]) -> String {
    format!("this analysis describes a state that does not last: {}.", would(&modes[0]))
}

/// At the start of a transient analysis. From the operating point nothing moves by itself. The
/// steps may be `held` to a longest one, for the first of the modes or for another one.
pub(crate) fn start(modes: &[Growing], held: Option<(f64, Option<Growing>)>, rests: bool) -> String {
    let steps = held.map_or(String::new(), |(h, other)| {
        let it = other.map_or("it".into(), |m| format!("an oscillation at {}{}", figures(m.frequency, 4, "Hz"), at(&m)));
        format!(" Steps are held to {} to follow {it}.", figures(h, 3, "s"))
    });
    let kick = if rests { " A circuit that nothing disturbs stays at rest: give it a kick." } else { "" };
    format!("t = 0: the state is not stable: {}.{steps}{kick}", would(&modes[0]))
}

/// Later in it.
pub(crate) fn begins(t: f64, m: &Growing, held: f64) -> String {
    format!(
        "t = {}: an oscillation at {} begins to grow{}. Steps are held to {} to follow it.",
        time(t),
        figures(m.frequency, 4, "Hz"),
        at(m),
        figures(held, 3, "s")
    )
}

/// One that does not grow yet.
pub(crate) fn comes(t: f64, m: &Growing, held: f64) -> String {
    format!(
        "t = {}: a resonance at {}{} is losing its damping. Steps are held to {} to keep what is left of it.",
        time(t),
        figures(m.frequency, 4, "Hz"),
        at(m),
        figures(held, 3, "s")
    )
}

/// The state that the analysis ends in, after steps too long to show the oscillation.
pub(crate) fn ends(t: f64, m: &Growing, step: f64) -> String {
    format!(
        "t = {}: the run ends in a state that is not stable: {}. Its steps of up to {} cannot show that. Give .tran a longest \
         step of {} and a later end.",
        time(t),
        would(m),
        figures(step, 3, "s"),
        figures(SAMPLED / m.frequency, 3, "s")
    )
}

fn at(m: &Growing) -> String {
    m.nodes.first().map_or(String::new(), |node| format!(" at {node}"))
}

/// A question of a transient analysis had no answer: for the work that it took, or because
/// capacitances have `drowned` everything.
pub(crate) fn undecided(t: f64, drowned: bool) -> String {
    let why = if drowned { DROWNED } else { "too many sharp resonances for the work a question may take" };
    format!(
        "t = {}: whether an oscillation grows here was not decided ({why}). \
         Steps are not limited; an oscillation that starts below the tolerances may be missed.",
        time(t)
    )
}

/// It had one only `up_to` this frequency.
pub(crate) fn partly(t: f64, up_to: f64) -> String {
    format!(
        "t = {}: whether an oscillation faster than {} grows here was not looked at ({DROWNED}). \
         Steps are not limited for its sake; one that starts below the tolerances may be missed.",
        time(t),
        figures(up_to, 3, "Hz")
    )
}

const DROWNED: &str = "beside a very large capacitance of a device rounding hides it";

fn time(t: f64) -> String {
    if t > 0.0 { figures(t, 3, "s") } else { "0".into() }
}

/// The same about an operating point.
pub(crate) fn open(up_to: Option<f64>) -> String {
    match up_to {
        Some(f) => format!("nothing slower than {} grows at the operating point. What is faster was not looked at ({DROWNED}).", figures(f, 3, "Hz")),
        None => "whether the operating point is stable was not decided.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_held_for_the_mode_that_needs_it() {
        let latch = Growing { frequency: 0.0, rate: 1e9, nodes: vec!["v(a)".into(), "v(b)".into()] };
        let ring = Growing { frequency: 2.5e8, rate: 1e7, nodes: vec!["v(c)".into()] };
        let begin = "t = 0: the state is not stable: v(a) would run away, growing by e in 1.00 ns.";
        assert_eq!(start(&[latch.clone(), ring.clone()], None, false), begin);
        let held = " Steps are held to 25.4 ps to follow an oscillation at 250.0 MHz at v(c).";
        assert_eq!(start(&[latch, ring.clone()], Some((2.54e-11, Some(ring))), false), format!("{begin}{held}"));
    }

    #[test]
    fn numbers_are_rounded_to_their_digits() {
        let four = [(1.00251e7, "10.03 MHz"), (9.9996e5, "1.000 MHz"), (9.9994e5, "999.9 kHz"), (32768.0, "32.77 kHz"), (0.5, "500.0 mHz")];
        for (x, text) in four {
            assert_eq!(figures(x, 4, "Hz"), text);
        }
        let three = [(7.3615e-5, "73.6 us"), (2.51e-10, "251 ps"), (9.996e-7, "1.00 us"), (1000.0, "1.00 ks"), (3e-25, "3.00e-25 s")];
        for (x, text) in three {
            assert_eq!(figures(x, 3, "s"), text);
        }
    }
}
