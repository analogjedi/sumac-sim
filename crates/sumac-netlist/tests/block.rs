/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The lines of `.control` blocks, which come out as they stand in the file.

mod common;

use common::parse;
use sumac_netlist::{BlockLine, Deck, Dialect, Variant};
use std::path::Path;

fn lines(deck: &Deck) -> Vec<(usize, &str)> {
    deck.block().iter().map(|l| (l.line, l.text.as_str())).collect()
}

#[test]
fn a_block_keeps_what_the_reader_would_change() {
    // Case, `$`, `;`, `//`, `*`, `+`, tabs and blanks, an empty line, and cards of a deck.
    let text = "title\nV1 A 0 1\n.control\nlet X = $&Y ; note\n  echo \"A $ b\" > Out.TXT // c\n\n* remark\n+ more\n\t.param q=1\n.endc\nR1 A 0 1K\n.op\n";
    let deck = parse(text).unwrap();
    let expected = [(4, "let X = $&Y ; note"), (5, "  echo \"A $ b\" > Out.TXT // c"), (6, ""), (7, "* remark"), (8, "+ more"), (9, "\t.param q=1")];
    assert_eq!(lines(&deck), expected);
    assert!(deck.block().iter().all(|l| l.file == Path::new("test.cir")));
    // The circuit is that of the lines around it, and messages still name the right line.
    let c = deck.elaborate(&Variant::default()).unwrap();
    assert_eq!((c.devices.len(), c.analyses.len()), (2, 1));
    let e = parse("title\nv1 a 0 1\n.control\nrun\n\n.endc\nr1 a 0 {nosuch}\n").unwrap().elaborate(&Variant::default()).unwrap_err();
    assert_eq!((e.line, e.message.as_str()), (7, "unknown parameter 'nosuch'"));
}

#[test]
fn several_blocks_are_one() {
    let deck = parse("title\r\nr1 a 0 1\r\n.CONTROL\r\nop\r\n.ENDC\r\n.control\r\nprint a\r\n.endc\r\n").unwrap();
    assert_eq!(lines(&deck), [(4, "op"), (7, "print a")]);
    // Only a line that begins with the word begins or ends a block, and the title never does.
    let deck = parse(".control\nr1 a 0 1 $ .control\n.control\necho .endc\n.endcx\n .endc rest\nr2 a 0 1\n").unwrap();
    assert_eq!(lines(&deck), [(4, "echo .endc"), (5, ".endcx")]);
    assert_eq!(deck.elaborate(&Variant::default()).unwrap().devices.len(), 2);
    assert!(parse("title\nr1 a 0 1\n").unwrap().block().is_empty());
}

#[test]
fn a_block_belongs_to_the_part_that_is_read() {
    let dir = std::env::temp_dir().join(format!("sumac-block-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("common.inc"), "r1 a 0 1\n.control\nop\n.endc\n").unwrap();
    std::fs::write(dir.join("two.lib"), ".lib one\n.control\necho one\n.endc\n.endl\n.lib two\n.control\necho Two\n.endc\n.endl\n").unwrap();
    let deck = "title\n.control\necho first\n.endc\n.include common.inc\n.lib two.lib two\nv1 a 0 1\n.control\necho last\n.endc\n";
    let deck = Deck::parse(deck, &dir.join("deck.cir"), &Dialect::default()).unwrap();
    let line = |file: &str, line, text: &str| BlockLine { file: dir.join(file), line, text: text.into() };
    assert_eq!(deck.block(), [line("deck.cir", 3, "echo first"), line("common.inc", 3, "op"), line("two.lib", 8, "echo Two"), line("deck.cir", 9, "echo last")]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn what_the_cards_save_and_the_netlist_itself() {
    let deck = parse("Title\nV1 A 0 1 ; source\n.save V(a) i(v1), @r1[i]\nr1 a\n+ 0 1k\n.probe\n.print tran v(a)\n.if (1)\n.save b\n.endif\n").unwrap();
    assert_eq!(deck.saved(), ["v(a)", "i(v1)", "@r1[i]", "all", "b"]);
    let other = parse("title\nr1 a 0 1\n.print tran v(a)\n.csparam x=1\n").unwrap();
    assert!(other.saved().is_empty() && other.has_constants() && !deck.has_constants());
    let expected = [(2, "v1 a 0 1"), (3, ".save v(a) i(v1), @r1[i]"), (4, "r1 a 0 1k"), (6, ".probe"), (7, ".print tran v(a)")];
    assert_eq!(deck.listing().iter().take(5).map(|(n, t)| (*n, t.as_str())).collect::<Vec<_>>(), expected);
}
