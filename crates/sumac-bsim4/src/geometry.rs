//! Areas and perimeters of the source and drain diffusions of a multi-finger
//! device whose isolated and shared diffusions all have contacts as wide as the
//! gate (`geomod = 0`).
//!
//! This file is part of the translation of the BSIM4 code of the UC Berkeley
//! BSIM Research Group; see `LICENSE-BSIM4` for the copyright notice and terms.

/// Distances from gate to contact, already corrected for `dmcgt`.
pub(crate) struct Contacts {
    /// Contact centre to gate edge, shared diffusion.
    pub to_gate: f64,
    /// Contact centre to isolation edge.
    pub to_isolation: f64,
}

/// Area and perimeter of one node's diffusions, summed over fingers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Diffusion {
    pub area: f64,
    pub perimeter: f64,
}

/// Source and drain diffusion of `nf` fingers of width `w` each. With an even
/// number of fingers the outer diffusions both belong to the source.
pub(crate) fn diffusions(nf: f64, w: f64, contacts: &Contacts) -> (Diffusion, Diffusion) {
    // Fingers bordering an end diffusion and a shared one, for each node.
    let (source, drain) = if nf % 2.0 != 0.0 {
        let shared = 2.0 * ((nf - 1.0) / 2.0).max(0.0);
        ((1.0, shared), (1.0, shared))
    } else {
        ((2.0, 2.0 * (nf / 2.0 - 1.0).max(0.0)), (0.0, nf))
    };
    let end = contacts.to_gate + contacts.to_isolation;
    let total = |(ends, shared): (f64, f64)| Diffusion {
        area: ends * end * w + shared * contacts.to_gate * w,
        perimeter: ends * (2.0 * end + w) + shared * 2.0 * contacts.to_gate,
    };
    (total(source), total(drain))
}
