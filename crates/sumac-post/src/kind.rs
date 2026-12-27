/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the analyses are called.

use crate::types::Kind;

impl Kind {
    /// One word, as a card and JSON have it: `tran`.
    pub fn word(self) -> &'static str {
        self.names().0
    }

    /// For the reports of this program: `transient analysis`.
    pub fn heading(self) -> &'static str {
        self.names().1
    }

    /// What ngspice calls such a plot: `Transient Analysis`.
    pub fn title(self) -> &'static str {
        self.names().2
    }

    /// For the middle of a sentence: `a transient analysis`.
    pub(crate) fn phrase(self) -> String {
        let article = match self {
            Kind::Op | Kind::Ac => "an",
            Kind::NoiseTotal => "the",
            _ => "a",
        };
        format!("{article} {}", self.heading())
    }

    fn names(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Kind::Op => ("op", "operating point", "Operating Point"),
            Kind::Dc => ("dc", "DC sweep", "DC transfer characteristic"),
            Kind::Ac => ("ac", "AC analysis", "AC Analysis"),
            Kind::Tran => ("tran", "transient analysis", "Transient Analysis"),
            Kind::Noise => ("noise", "noise analysis", "Noise Spectral Density Curves"),
            Kind::NoiseTotal => ("noise-total", "summed noise", "Integrated Noise"),
            Kind::Tf => ("tf", "transfer function", "Transfer Function"),
            Kind::Sens => ("sens", "sensitivity analysis", "Sensitivity Analysis"),
            Kind::Pz => ("pz", "poles and zeros", "Pole-Zero Analysis"),
            Kind::Spectrum => ("spectrum", "spectrum", "Spectrum"),
            Kind::Other => ("other", "plot of another kind", "Unknown"),
        }
    }
}
