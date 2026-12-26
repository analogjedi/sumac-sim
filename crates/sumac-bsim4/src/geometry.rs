//! Areas, perimeters and resistances of the source and drain diffusions of a
//! multi-finger device: chapter "Layout-Dependent Parasitics" of the BSIM4 manual.
//!
//! The manual defines the lengths (Figure 12.1), what lies beyond the outermost
//! gates (`geomod`, Table 12.1) and the contacts there (`rgeomod`, Table 12.2), but
//! it prints no formula for an area, a perimeter or a resistance. Those of areas and
//! perimeters follow from the drawing. Those of the resistances are the ones that
//! ngspice's version 4.8 shows from outside; its older versions know wide contacts
//! alone.
//!
//! This file is part of the translation of the BSIM4 code of the UC Berkeley
//! BSIM Research Group; see `LICENSE-BSIM4` for the copyright notice and terms.

/// Distances from the edge of a gate, all but the second already corrected for
/// `dmcgt`.
pub(crate) struct Contacts {
    /// To the contact centre, which is the middle of a shared diffusion.
    pub to_gate: f64,
    /// From there to the isolation edge.
    pub to_isolation: f64,
    /// To the middle of a merged diffusion, one between two gates without a contact.
    pub to_middle: f64,
}

/// Area and perimeter of one node's diffusions, summed over fingers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Diffusion {
    pub area: f64,
    pub perimeter: f64,
}

/// What lies beyond the outermost gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Isolated,
    Shared,
    Merged,
}

/// Table 12.1: the ends of source and drain for each `geomod`. The last two are meant
/// for an even number of fingers, where they give the source or the drain one shared
/// and one isolated end.
const ENDS: [(End, End); 11] = {
    use End::*;
    [
        (Isolated, Isolated),
        (Isolated, Shared),
        (Shared, Isolated),
        (Shared, Shared),
        (Isolated, Merged),
        (Shared, Merged),
        (Merged, Isolated),
        (Merged, Shared),
        (Merged, Merged),
        (Isolated, Shared),
        (Shared, Isolated),
    ]
};

/// The contact of an end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Contact {
    /// As wide as the gate.
    Wide,
    Point,
    /// None: the diffusion is merged.
    None,
}

/// Table 12.2: the contacts of source and drain for each `rgeomod` but 0, which means
/// that there is no resistance.
const CONTACTS: [(Contact, Contact); 8] = {
    use Contact::*;
    [
        (Wide, Wide),
        (Wide, Point),
        (Point, Wide),
        (Point, Point),
        (Wide, None),
        (Point, None),
        (None, Wide),
        (None, Point),
    ]
};

/// The diffusions of one node, counted by the gate edges that border them. One between
/// two fingers borders two edges, and each gets half of it.
struct Node {
    ends: Vec<End>,
    /// Edges of the diffusions between two fingers. "All inside S/D diffusions are
    /// assumed shared."
    inner: f64,
}

/// Source and drain of a device with `nf` fingers. With an odd number each has one end.
/// With an even number both ends belong to one node: to the drain if `min_source`,
/// which leaves the source with the fewer diffusions, else to the source.
fn nodes(geomod: u8, nf: f64, min_source: bool) -> [Node; 2] {
    let (source, drain) = ENDS[geomod as usize];
    let ends = if nf % 2.0 != 0.0 {
        [vec![source], vec![drain]]
    } else {
        match geomod {
            9 => [vec![End::Isolated, End::Shared], vec![]],
            10 => [vec![], vec![End::Isolated, End::Shared]],
            _ if min_source => [vec![], vec![drain; 2]],
            _ => [vec![source; 2], vec![]],
        }
    };
    ends.map(|ends| Node { inner: nf - ends.len() as f64, ends })
}

/// Source and drain diffusion of `nf` fingers of width `w` each.
pub(crate) fn diffusions(geomod: u8, nf: f64, min_source: bool, w: f64, contacts: &Contacts) -> [Diffusion; 2] {
    let Contacts { to_gate, to_isolation, to_middle } = *contacts;
    let end = to_gate + to_isolation;
    nodes(geomod, nf, min_source).map(|n| {
        let count = |kind| n.ends.iter().filter(|e| **e == kind).count() as f64;
        let (isolated, shared, merged) = (count(End::Isolated), count(End::Shared) + n.inner, count(End::Merged));
        Diffusion {
            area: isolated * end * w + shared * to_gate * w + merged * to_middle * w,
            perimeter: isolated * (2.0 * end + w) + shared * 2.0 * to_gate + merged * 2.0 * to_middle,
        }
    })
}

/// Resistances of the source and the drain diffusion for the given `rgeomod`, with
/// `sheet` in ohms per square. All paths of a node are in parallel. One of length 0 is taken
/// as not drawn, as in ngspice, and not as a short circuit: `dmdg` is 0 where a card does not
/// know of merged diffusions. The resistance is 0 if no path is left.
///
/// * Contacts between the fingers are wide: the current crosses `to_gate`.
/// * So it does at a wide contact of an end.
/// * To a point contact it runs along the gate, in a strip as wide as the diffusion, and
///   gathers on the way: a third of the squares.
/// * A merged diffusion has no contact, whatever `rgeomod` says. The current crosses it to
///   its middle, where the next transistor begins.
pub(crate) fn resistances(
    geomod: u8,
    rgeomod: u8,
    nf: f64,
    min_source: bool,
    w: f64,
    contacts: &Contacts,
    sheet: f64,
) -> Result<[f64; 2], String> {
    if rgeomod == 0 || sheet <= 0.0 {
        return Ok([0.0; 2]);
    }
    let Contacts { to_gate, to_isolation, to_middle } = *contacts;
    // Reciprocals of the squares.
    let across = |length: f64| if length > 0.0 { w / length } else { 0.0 };
    let along = |width: f64| if width > 0.0 { 3.0 * width / w } else { 0.0 };
    let parallel = |node: Node, contact: Contact, name: &str| {
        let mut sum = node.inner * across(to_gate);
        for end in &node.ends {
            sum += match (end, contact) {
                (End::Merged, _) => across(to_middle),
                (_, Contact::Wide) => across(to_gate),
                (End::Isolated, Contact::Point) => along(to_gate + to_isolation),
                (End::Shared, Contact::Point) => along(2.0 * to_gate),
                (_, Contact::None) => {
                    return Err(format!(
                        "rgeomod = {rgeomod} says that the diffusion at the end of the {name} is merged, \
                         geomod = {geomod} that it is not"
                    ));
                }
            };
        }
        Ok(if sum > 0.0 { sheet / sum } else { 0.0 })
    };
    let (source, drain) = CONTACTS[rgeomod as usize - 1];
    let [s, d] = nodes(geomod, nf, min_source);
    Ok([parallel(s, source, "source")?, parallel(d, drain, "drain")?])
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTACTS: Contacts = Contacts { to_gate: 0.3, to_isolation: 0.5, to_middle: 0.2 };

    /// Counted on paper, for fingers 2 wide.
    #[test]
    fn areas_and_perimeters_follow_from_the_drawing() {
        let (end, inner, merged) = ((1.6, 3.6), (0.6, 0.6), (0.4, 0.4));
        let sum = |parts: &[(f64, (f64, f64))]| {
            let add = |of: fn(&(f64, f64)) -> f64| parts.iter().map(|(n, p)| n * of(p)).sum::<f64>();
            Diffusion { area: add(|p| p.0), perimeter: add(|p| p.1) }
        };
        for (geomod, nf, min_source, source, drain) in [
            (0, 1.0, false, vec![(1.0, end)], vec![(1.0, end)]),
            (0, 3.0, false, vec![(1.0, end), (2.0, inner)], vec![(1.0, end), (2.0, inner)]),
            (0, 4.0, false, vec![(2.0, end), (2.0, inner)], vec![(4.0, inner)]),
            (0, 4.0, true, vec![(4.0, inner)], vec![(2.0, end), (2.0, inner)]),
            (1, 1.0, false, vec![(1.0, end)], vec![(1.0, inner)]),
            (1, 2.0, false, vec![(2.0, end)], vec![(2.0, inner)]),
            (1, 2.0, true, vec![(2.0, inner)], vec![(2.0, inner)]),
            (2, 1.0, false, vec![(1.0, inner)], vec![(1.0, end)]),
            (3, 5.0, false, vec![(5.0, inner)], vec![(5.0, inner)]),
            (4, 3.0, false, vec![(1.0, end), (2.0, inner)], vec![(1.0, merged), (2.0, inner)]),
            (5, 4.0, true, vec![(4.0, inner)], vec![(2.0, merged), (2.0, inner)]),
            (6, 1.0, false, vec![(1.0, merged)], vec![(1.0, end)]),
            (7, 2.0, false, vec![(2.0, merged)], vec![(2.0, inner)]),
            (8, 1.0, true, vec![(1.0, merged)], vec![(1.0, merged)]),
            (9, 4.0, true, vec![(1.0, end), (3.0, inner)], vec![(4.0, inner)]),
            (10, 2.0, false, vec![(2.0, inner)], vec![(1.0, end), (1.0, inner)]),
        ] {
            let got = diffusions(geomod, nf, min_source, 2.0, &CONTACTS);
            for (name, got, want) in [("source", got[0], sum(&source)), ("drain", got[1], sum(&drain))] {
                let close = |a: f64, b: f64| (a - b).abs() < 1e-14 * b;
                assert!(
                    close(got.area, want.area) && close(got.perimeter, want.perimeter),
                    "geomod {geomod}, nf {nf}, {name}: {got:?} instead of {want:?}"
                );
            }
        }
    }

    #[test]
    fn resistances_of_all_edges_are_in_parallel() {
        let r = |geomod, rgeomod, nf, min_source| resistances(geomod, rgeomod, nf, min_source, 2.0, &CONTACTS, 10.0);
        let close = |got: Result<[f64; 2], String>, source: f64, drain: f64| {
            let got = got.unwrap();
            for (got, want) in got.iter().zip([source, drain]) {
                assert!((got - want).abs() <= 1e-13 * want, "{got} instead of {want}");
            }
        };
        let (wide, merged) = (10.0 * 0.3 / 2.0, 10.0 * 0.2 / 2.0);
        let (point, point_shared) = (10.0 * 2.0 / (3.0 * 0.8), 10.0 * 2.0 / (6.0 * 0.3));
        close(r(0, 0, 1.0, false), 0.0, 0.0);
        close(r(0, 1, 1.0, false), wide, wide);
        close(r(3, 1, 4.0, false), wide / 4.0, wide / 4.0);
        close(r(0, 2, 1.0, false), wide, point);
        close(r(3, 3, 1.0, false), point_shared, wide);
        close(r(0, 4, 2.0, false), point / 2.0, wide / 2.0);
        close(r(0, 4, 2.0, true), wide / 2.0, point / 2.0);
        close(r(4, 5, 3.0, false), wide / 3.0, 1.0 / (1.0 / merged + 2.0 / wide));
        // A merged end stays one if `rgeomod` speaks of a contact.
        close(r(6, 1, 1.0, false), merged, wide);
        close(r(9, 4, 4.0, false), 1.0 / (1.0 / point + 1.0 / point_shared + 2.0 / wide), wide / 4.0);
        let message = r(0, 5, 1.0, false).unwrap_err();
        assert!(message.contains("rgeomod = 5") && message.contains("the drain") && message.contains("geomod = 0"));
        // Where the drain has no end, nothing contradicts.
        close(r(0, 5, 2.0, false), wide / 2.0, wide / 2.0);
        // A part without a length leaves the others alone, and nothing drawn is in nobody's way.
        let of = |to_gate, to_middle| {
            let contacts = Contacts { to_gate, to_isolation: 0.0, to_middle };
            resistances(4, 1, 3.0, false, 2.0, &contacts, 10.0)
        };
        close(of(0.3, 0.0), wide / 3.0, wide / 2.0);
        close(of(0.0, 0.2), 0.0, merged);
        close(of(0.0, 0.0), 0.0, 0.0);
    }
}
