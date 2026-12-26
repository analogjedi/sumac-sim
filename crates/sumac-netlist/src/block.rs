/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The lines between `.control` and `.endc`.
//!
//! They are in a language of their own, in which `$` is no comment, a name of a
//! file keeps its case and `+` may stand for itself. So they are set aside as
//! they stand before the file is cleaned, and nothing here looks into them.

use crate::analysis::items;
use crate::controls::split_keyword;
use crate::text::{is_blank, JOIN};
use crate::Deck;
use std::path::PathBuf;

/// One line of a `.control` block, as it stands in the file.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockLine {
    pub file: PathBuf,
    /// Counted from 1.
    pub line: usize,
    pub text: String,
}

/// The lines of one block in a file that is being cleaned.
#[derive(Debug)]
pub(crate) struct Aside {
    /// Position of `.control` among the statements of the file.
    pub statement: usize,
    /// Where each line begins, and its text.
    pub lines: Vec<(u32, String)>,
}

/// Whether the line that begins with `text` is the card `card`, `.control` or
/// `.endc`.
pub(crate) fn is_card(text: &[u8], card: &[u8]) -> bool {
    text.len() >= card.len()
        && text[..card.len()].eq_ignore_ascii_case(card)
        && text.get(card.len()).is_none_or(|&b| is_blank(b) || b == b'\n')
}

impl Deck {
    /// The lines of the `.control` blocks, in the order in which they were read, as they
    /// stand in their files. Several blocks are one.
    pub fn block(&self) -> &[BlockLine] {
        &self.index.block
    }

    /// The keyword and the rest of every such card of the top level, whether the `.if` around it
    /// holds or not.
    fn cards(&self, keywords: &[&str]) -> Vec<(&str, &str)> {
        let mut found = Vec::new();
        let mut open = vec![&self.index.top];
        while let Some(block) = open.pop() {
            let cards = block.cards.iter().chain(block.options.iter().map(|o| &o.card));
            found.extend(cards.map(|c| split_keyword(self.index.text(*c))).filter(|c| keywords.contains(&c.0)));
            open.extend(block.conditions.iter().flat_map(|c| &c.branches).map(|b| &b.1));
        }
        found
    }

    /// What the `.save` and `.probe` cards of the top level name: a `save` in a block adds to
    /// it, while [`crate::Variant::saves`] takes its place.
    pub fn saved(&self) -> Vec<String> {
        let mut found = Vec::new();
        for (_, rest) in self.cards(&[".save", ".probe"]) {
            match items(rest) {
                Ok(list) if !list.is_empty() => found.extend(list.into_iter().map(String::from)),
                // `.probe` alone asks for everything.
                _ => found.push("all".into()),
            }
        }
        found
    }

    /// Whether there are numbers for a block, [`sumac_circuit::Circuit::csparams`].
    pub fn has_constants(&self) -> bool {
        !self.cards(&[".csparam"]).is_empty()
    }

    /// Whether a block may take the current through any device from the results, as it is after
    /// `.option savecurrents`.
    pub fn saves_currents(&self) -> bool {
        self.cards(&[".option", ".options", ".opt"]).iter().any(|(_, rest)| rest.split_whitespace().any(|w| w == "savecurrents"))
    }

    /// The netlist as it is read: a line for each card, with the number of its first line, in
    /// lower case and without comments. Included files are not in it.
    pub fn listing(&self) -> Vec<(usize, String)> {
        let Some(file) = self.index.files.first() else { return Vec::new() };
        let text = |&(start, end): &(u32, u32)| {
            let card = file.text[start as usize..end as usize].replace(char::from(JOIN), " ");
            (file.line_at(start as usize), card.split_whitespace().collect::<Vec<_>>().join(" "))
        };
        file.statements.iter().map(text).collect()
    }
}
