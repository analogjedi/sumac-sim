/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Which of several values for an option counts. Every row was compared with
//! ngspice 47 in its `hsa` mode; `crates/sumac/tests/dialect.rs` runs some of
//! them in both simulators.

mod common;

use common::*;
use sumac_circuit::Circuit;
use sumac_netlist::{Deck, Dialect, Variant};
use std::path::Path;

/// A transistor with two cards, to see `scale` and `wnflag` at work.
const REST: &str = "m1 d d 0 0 n l=1 w=4 nf=2\nr1 d 0 1k\n.model n.1 nmos level=54 lmin=0 lmax=1 wmin=0 wmax=3 vth0=1\n\
                    .model n.2 nmos level=54 lmin=0 lmax=1 wmin=3 wmax=9 vth0=2";
const SUB: &str = ".subckt s a\nr1 a 0 1k\n{}\n.ends";

/// Reads a deck that may include `k.inc`.
fn with_file(name: &str, deck: &str, included: &str) -> Circuit {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-options-{name}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("k.inc"), included).unwrap();
    let text = format!("title\n{deck}\n{REST}\n");
    let circuit = Deck::parse(&text, &folder.join("test.cir"), &Dialect::default()).unwrap().elaborate(&Variant::default());
    std::fs::remove_dir_all(&folder).unwrap();
    circuit.unwrap()
}

/// Decks in which A comes before B in the text.
fn placements(a: &str, b: &str) -> Vec<(&'static str, String, String)> {
    let row = |what, deck: String, file: String| (what, deck, file);
    vec![
        row("two cards", format!("{a}\n{b}"), String::new()),
        row("the second in a file", format!("{a}\n.include k.inc"), format!("* kit\n{b}\n")),
        row("the first in a file", format!(".include k.inc\n{b}"), format!("* kit\n{a}\n")),
        row("the second in a section", format!("{a}\n.lib 'k.inc' tt"), format!(".lib tt\n{b}\n.endl\n")),
        row("the first in a section", format!(".lib 'k.inc' tt\n{b}"), format!(".lib tt\n{a}\n.endl\n")),
        row("the second in a subcircuit", format!("{a}\n{}\nx1 d s", SUB.replace("{}", b)), String::new()),
        row("the first in a subcircuit", format!("{}\nx1 d s\n{b}", SUB.replace("{}", a)), String::new()),
        row("the first in a branch", format!(".if (1)\n{a}\n.endif\n{b}"), String::new()),
    ]
}

fn has(c: &Circuit, part: &str) -> bool {
    c.warnings.iter().any(|w| w.contains(part))
}

#[test]
fn the_first_scale_counts_wherever_it_stands() {
    for (k, (what, deck, file)) in placements(".option scale=1u", ".options scale=0.01u").iter().enumerate() {
        let c = with_file(&format!("scale{k}"), deck, file);
        close!(param(&c, "m1", "w"), 4e-6);
        assert!(has(&c, "option 'scale' = 1e-8 has no effect: it is 1e-6 at "), "{what}: {:?}", c.warnings);
        assert!(has(&c, "and the first card counts, as in ngspice"), "{what}: {:?}", c.warnings);
    }
}

#[test]
fn the_last_card_counts_for_other_options() {
    let read = |c: &Circuit, name: &str| match name {
        "temp" => c.options.temp,
        "tnom" => c.options.tnom,
        "gmin" => c.options.gmin,
        _ => c.options.reltol,
    };
    for name in ["temp", "tnom", "gmin", "reltol"] {
        for (k, (what, deck, file)) in placements(&format!(".option {name}=0.25"), &format!(".opt {name}=0.5")).iter().enumerate() {
            let c = with_file(&format!("{name}{k}"), deck, file);
            assert_eq!(read(&c, name), 0.5, "{name}, {what}");
            assert!(has(&c, &format!("option '{name}' = 0.25 has no effect: it is 0.5 at ")), "{what}: {:?}", c.warnings);
        }
    }
}

#[test]
fn the_first_card_decides_which_width_chooses_the_bin() {
    let card = |c: &Circuit| c.models[device(c, "m1").model.unwrap() as usize].name.clone();
    for (k, (what, deck, file)) in placements(".option wnflag=0", ".option wnflag=1").iter().enumerate() {
        assert_eq!(card(&with_file(&format!("wnflag{k}"), deck, file)), "n.2", "{what}");
    }
    // Not so on one card.
    assert_eq!(card(&circuit(&format!(".option wnflag=0 wnflag=1\n{REST}"))), "n.1");
}

#[test]
fn both_places_and_both_values_are_named() {
    let r = "r1 a 0 1k";
    check_warnings(&[
        (
            &format!(".option scale=1u\n{r}\n.option scale=2u"),
            "test.cir:4: option 'scale' = 2e-6 has no effect: it is 1e-6 at test.cir:2, and the first card counts, as in ngspice",
        ),
        (
            &format!(".option scale=1u scale=2u\n{r}"),
            "test.cir:2: option 'scale' = 2e-6 has no effect: it is 1e-6 at test.cir:2, and the first value on a card counts, as in ngspice",
        ),
        (
            &format!(".option gmin=1p\n{r}\n.option gmin=2p"),
            "test.cir:2: option 'gmin' = 1e-12 has no effect: it is 2e-12 at test.cir:4, and the last card counts, as in ngspice",
        ),
        (
            &format!(".option temp=50 temp=60\n{r}"),
            "test.cir:2: option 'temp' = 60 has no effect: it is 50 at test.cir:2, and the first value on a card counts, as in ngspice",
        ),
        (
            &format!(".option seed=3\n{r}\n.option seed=4"),
            "test.cir:4: option 'seed' = 4 has no effect: it is 3 at test.cir:2, and the first card counts, as in ngspice",
        ),
        (
            &format!(".option method=gear\n{r}\n.option trap"),
            "test.cir:2: option 'method' = gear has no effect: it is trap at test.cir:4, and the last card counts, as in ngspice",
        ),
        (
            &format!(".temp 50\n{r}\n.option temp=60"),
            "test.cir:4: option 'temp' = 60 has no effect: '.temp' sets 50 at test.cir:2 and counts more, as in ngspice",
        ),
        (
            &format!("{r}\n.subckt s a\nr1 a 0 1\n.option scale=2u\n.ends"),
            "test.cir:5: this card has no effect: nothing calls the subcircuit 's' around it",
        ),
        (
            &format!("{r}\n.if (1)\n.option gmin=1p\n.endif"),
            "test.cir:4: options in a branch of '.if' only count if the branch does; ngspice always takes them",
        ),
        (&format!("{r}\n.option defw=1u"), "test.cir:3: option 'defw' has no effect: only MOSFET levels that are not supported use it"),
    ]);
    check_errors(&[(
        &format!("{r}\n.option rseries=1"),
        "test.cir:3: option 'rseries', a resistor in series with each inductor, is not supported",
    )]);
}

#[test]
fn equal_values_are_no_news() {
    let c = circuit("r1 a 0 1k\n.option scale=1u gmin=1p trap\n.options scale=1e-6 gmin='1p' method=trapezoidal");
    assert_eq!(c.warnings, [""; 0]);
}

#[test]
fn shunts() {
    let read = |cards: &str| {
        let o = circuit(&format!("r1 a 0 1k\n{cards}")).options;
        (o.rshunt, o.cshunt)
    };
    assert_eq!(read(""), (None, None));
    assert_eq!(read(".option rshunt=1g cshunt={2f}"), (Some(1e9), Some(2e-15)));
    assert_eq!(read(".option rshunt=1g cshunt=1f\n.option rshunt=2g cshunt=2f"), (Some(2e9), Some(1e-15)));
    // One that is none does not stand in the way of another.
    assert_eq!(read(".option rshunt=1g cshunt=0\n.option rshunt=0 cshunt=2f"), (Some(1e9), Some(2e-15)));
    check_warnings(&[
        ("r1 a 0 1k\n.option rshunt=0", "test.cir:3: option 'rshunt' = 0 is not above zero: ignored, as in ngspice"),
        ("r1 a 0 1k\n.option cshunt=-1p", "test.cir:3: option 'cshunt' = -1e-12 is not above zero: ignored, as in ngspice"),
    ]);
}

/// ngspice reads a card with an expression in another way and at another time.
#[test]
fn a_card_with_an_expression_counts_less() {
    let temp = |cards: &str| circuit(&format!("r1 a 0 1k\n.param p=50\n{cards}")).options.temp;
    assert_eq!(temp(".option temp=100\n.option temp={p}"), 100.0);
    assert_eq!(temp(".option temp='p'\n.option temp=100"), 100.0);
    assert_eq!(temp(".option temp=100\n.option temp=60 reltol={p}"), 100.0);
    assert_eq!(temp(".option temp={p} temp={p+1}"), 51.0);
    assert_eq!(temp(".option temp={p}\n.option temp={p+1}"), 51.0);
}

#[test]
fn temperature_cards_follow_the_text() {
    let temp = |cards: &str| circuit(&format!("{cards}\nr1 a 0 1k")).options.temp;
    assert_eq!(temp(".temp 50\n.temp 60"), 60.0);
    assert_eq!(temp(&SUB.replace("{}", ".temp 50")), 27.0);
    assert_eq!(temp(".if (1)\n.temp 50\n.endif\n.temp 60"), 60.0);
    assert_eq!(temp(".if (0)\n.temp 50\n.endif"), 27.0);
}

/// ngspice 47 cannot read these: it says "Could not set temperature to 50c",
/// or "bad type given for option temp" for the last one, and runs at 27
/// Celsius. The reader takes the number that the card gives, as on any other
/// card.
#[test]
fn a_temperature_is_read_like_any_other_number() {
    let temp = |cards: &str| circuit(&format!(".param p=50\n{cards}\nr1 a 0 1k"));
    for cards in [".temp 50c", ".temp 0.05k", ".temp p", ".option temp=p"] {
        let c = temp(cards);
        assert_eq!(c.options.temp, 50.0, "{cards}");
        assert!(c.warnings.is_empty(), "{cards}: {:?}", c.warnings);
    }
}

/// ngspice reads such a card where the subcircuit is called, once for each
/// call, and counts the last one it meets: 50 Celsius in the first deck, 60 in
/// the second and 27 in the last two. The text alone does not say that.
#[test]
fn a_temperature_card_in_a_called_subcircuit_is_refused() {
    let message = |line: usize| {
        format!(
            "test.cir:{line}: '.temp' inside the subcircuit 's' is not supported: ngspice takes it for the whole circuit, \
             at the place of each call of 's'. Put the card outside the subcircuit"
        )
    };
    let sub = SUB.replace("{}", ".temp 50");
    let branch = SUB.replace("{}", ".if (0)\n.temp 50\n.endif");
    check_errors(&[
        (&format!("{sub}\n.temp 60\nx1 a s"), &message(4)),
        (&format!("x1 a s\n.temp 60\n{sub}"), &message(6)),
        (&format!("{sub}\nx1 a s\n.temp 60"), &message(4)),
        (&format!("{sub}\nx1 a s"), &message(4)),
        (&format!("{sub}\n.subckt outer a\nx1 a s\n.ends\nx1 a outer"), &message(4)),
        (&format!("{sub}\n.if (0)\nx1 a s\n.endif\nr2 a 0 1k"), &message(4)),
        (&format!("{branch}\nx1 a s"), &message(5)),
    ]);
}

/// A subcircuit counts as called if another one calls it that is called.
#[test]
fn calls_are_followed_through_subcircuits() {
    let scale = |top: &str| {
        let subs = ".subckt inner a\nr1 a 0 1k\n.option scale=0.5\n.ends\n.subckt outer a\nx1 a inner\n.ends";
        param(&circuit(&format!("{subs}\n{top}\n{REST}")), "m1", "l")
    };
    assert_eq!(scale("x1 d outer"), 0.5);
    assert_eq!(scale(""), 1.0);
}
