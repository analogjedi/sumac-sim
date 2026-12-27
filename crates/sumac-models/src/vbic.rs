//! Bipolar transistor: VBIC 1.2, the levels 4 and 9 of ngspice.
//!
//! The equations of this file are a translation of those in ngspice 47,
//! `src/spicelib/devices/vbic`; see `LICENSE-VBIC` for the copyright notices and terms.
//! Only values are written out: dual numbers supply the slopes. Quantities that depend on
//! fewer voltages carry fewer slopes until they are combined.
//!
//! The network, in ngspice's names for the inner nodes:
//!
//! ```text
//!                     c                       cx: behind the outer collector resistance
//!                    rcx                      ci: collector of the transistor proper
//!       b     ccp     |                       bx: behind the outer base resistance
//!       |   s----rbp-cx                       bi: base of the transistor proper
//!      rbx  |  /      |                       bp: base of the parasitic transistor, whose
//!       |   bp       rci                          emitter is the base and whose collector
//!      bx--/          |                           is the substrate
//!       |------rbi-bi-ci                      ei, si: behind their resistances
//!       |            \ |
//!        -------------ei--re--e
//! ```

use crate::card::constants::{self, CELSIUS};
use crate::card::{positive, Card, Names};
use crate::compact::{parameters, Batch, BranchNoise, Flow, Instance, Lanes, Model, SeriesResistor, Shape, NOWHERE};
use crate::error;
use crate::junction::{self, critical_voltage};
use sumac_circuit::{Circuit, Device, DeviceId, Kind, ModelCard, ModelId, ModelKind, NodeId, GROUND};
use sumac_device::{junction_noise, AtEnd, BuildError, System, UnknownKind};
use sumac_num::{real, Dual, Lane, LaneWith, MaskOps, SimdLane, Tracked};
use std::collections::BTreeMap;

/// Boltzmann's constant and the elementary charge as the code of the model has them. A card
/// was extracted with these: with today's values a current at 0.8 V differs by 6e-5.
const K: f64 = 1.380662e-23;
const Q: f64 = 1.602189e-19;

/// The smallest resistance that a card can give, ohms: `R_MIN` in ngspice's `vbicmpar.c`.
const LEAST_RESISTANCE: f64 = 0.01;

/// What ngspice's `vbicsetup.c` takes for the three resistances that are always there, ohms.
const INNER_RESISTANCE: f64 = 0.1;

pub(crate) const NAMES: Names = Names {
    kinds: &[ModelKind::Npn, ModelKind::Pnp],
    what: "bipolar transistor",
    known: &[
        "level", "afn", "ajc", "aje", "ajs", "art", "avc1", "avc2", "bfn", "cbco", "cbeo", "ccso", "cjc", "cjcp",
        "cje", "cjep", "cth", "dear", "dtemp", "ea", "eaic", "eaie", "eais", "eanc", "eane", "eans", "eap", "fc",
        "gamm", "hrcf", "ibbe", "ibci", "ibcip", "ibcn", "ibcnp", "ibei", "ibeip", "iben", "ibenp", "ikf", "ikp",
        "ikr", "is", "isp", "isrr", "itf", "kfn", "mc", "me", "ms", "nbbe", "nci", "ncip", "ncn", "ncnp", "nei", "nen",
        "nf", "nfp", "nkf", "nr", "pc", "pe", "ps", "qbm", "qco", "qtf", "rbi", "rbp", "rbx", "rci", "rcx", "re", "rs",
        "rth", "selft", "tavc", "td", "tf", "tnbbe", "tnf", "tnom", "tr", "tvbbe1", "tvbbe2", "vbbe", "vef", "ver",
        "vers", "vo", "vrt", "vtf", "wbe", "wsp", "xii", "xikf", "xin", "xis", "xisr", "xrbi", "xrbp", "xrbx", "xrci",
        "xrcx", "xre", "xrs", "xtf", "xvo",
        // Read without effect, as in ngspice: it computes `ebbe` itself and only keeps `vref`.
        "ebbe", "vref",
        // Limits for ngspice's warnings about the safe operating area, which are not given here.
        "vbe_max", "vbc_max", "vce_max", "vsub_max", "vbefwd", "vbcfwd", "vsubfwd",
    ],
    aliases: &[
        ("bvbc", "vbc_max"),
        ("bvbe", "vbe_max"),
        ("bvce", "vce_max"),
        ("bvsub", "vsub_max"),
        ("cbc0", "cbco"),
        ("cbe0", "cbeo"),
        ("qc0", "qco"),
        ("tref", "tnom"),
        ("v0", "vo"),
        ("xrb", "xrbx"),
        ("xrc", "xrcx"),
        ("xv0", "xvo"),
    ],
    unsupported: &[],
    ignored: &[],
};

/// What only version 1.3 of the model has. A card with one of them was made for that version.
const ONLY_1_3: [&str; 12] =
    ["abk", "avcx1", "avcx2", "bbk", "ibk0", "mcx", "tavcx", "tcrth", "tcvef", "tcver", "vpte", "qnibeir"];

/// Refuse a card that was made for version 1.3.
pub(crate) fn not_1_3(card: &ModelCard) -> Result<(), String> {
    let newer = |(name, value): &(sumac_circuit::Name, f64)| {
        ONLY_1_3.contains(&name.as_str()) || name.as_str() == "vers" && *value > 1.2
    };
    match card.params.iter().find(newer) {
        Some((name, _)) => Err(format!("parameter '{name}' of model '{}': VBIC 1.3 is not supported", card.name)),
        None => Ok(()),
    }
}

/// Whether a transistor of this card heats itself, if it has a node for its temperature.
fn heats(card: &Card) -> bool {
    card.or("rth", 0.0) > 0.0 && card.or("selft", 1.0) == 1.0
}

/// The transistors of a circuit, collected until their batches are made.
#[derive(Default)]
pub(crate) struct Transistors {
    groups: BTreeMap<Structure, Vec<Instance<Params<f64>>>>,
    /// Those that heat themselves.
    hot: BTreeMap<Structure, Vec<Instance<Hot<f64>>>>,
    /// Transistors by model whose card asks for self-heating while they have no node for it:
    /// the thermal resistance, how many there are, and the first.
    cold: BTreeMap<ModelId, (f64, usize, DeviceId)>,
    /// Nodes for the temperature of transistors that do not heat themselves: how many of them
    /// are there, and the first.
    unheeded: BTreeMap<NodeId, (usize, DeviceId)>,
}

/// A source that sets the voltage between its nodes or the current through them. A resistor whose
/// value is an expression is none.
fn is_source(d: &Device) -> bool {
    use Kind::*;
    match d.kind {
        VSource | ISource | Vcvs | Vccs | Cccs | Ccvs | BehavioralV => true,
        BehavioralI => d.behavior.as_ref().is_none_or(|b| b.resistance.is_none()),
        _ => false,
    }
}

impl Transistors {
    pub fn add(
        &mut self,
        circuit: &Circuit,
        device: DeviceId,
        card: &Card,
        m: f64,
        pnp: bool,
        sys: &mut System,
    ) -> Result<(), BuildError> {
        let d = &circuit.devices[device as usize];
        let Read { structure, params, hot } = parameters(circuit, d, card, m, pnp)?;
        let mut unknowns = d.nodes.clone();
        if hot.is_none() {
            if let Some(thermal) = unknowns.get(4).copied() {
                // The node is there although nothing heats it. As in ngspice it is held at 0
                // with 1 W/K, whatever the size of the transistor, which does not see it.
                sys.next_element();
                sys.stamp(thermal, thermal, 1.0, 0.0);
                unknowns.truncate(4);
                if thermal != GROUND {
                    self.unheeded.entry(thermal).or_insert((0, device)).0 += 1;
                }
            } else if heats(card) {
                let model = d.model.expect("the card is that of the model");
                self.cold.entry(model).or_insert((card.or("rth", 0.0), 0, device)).1 += 1;
            }
        }
        for (present, name, kind) in structure.inner() {
            if present {
                unknowns.push(sys.add_unknown(format!("{}#{name}", d.name), kind));
            }
        }
        match hot {
            Some(params) => self.hot.entry(structure).or_default().push(Instance { device, unknowns, params }),
            None => self.groups.entry(structure).or_default().push(Instance { device, unknowns, params }),
        }
        Ok(())
    }

    pub fn build(self, circuit: &Circuit, sys: &mut System) {
        for (structure, instances) in self.groups {
            let model = Transistor { polarity: structure.polarity() };
            let shape = structure.shape();
            sys.batches.push(if structure.delayed {
                Box::new(Batch::<_, 11, 13, 4>::new(model, shape, &instances))
            } else {
                Box::new(Batch::<_, 9, 11, 4>::new(model, shape, &instances))
            });
        }
        for (structure, instances) in self.hot {
            let transistor = Transistor { polarity: structure.polarity() };
            let shape = structure.shape();
            sys.batches.push(if structure.delayed {
                Box::new(Batch::<_, 16, 18, 0>::new(HotTransistor::<11, 13>(transistor), shape, &instances))
            } else {
                Box::new(Batch::<_, 14, 16, 0>::new(HotTransistor::<9, 11>(transistor), shape, &instances))
            });
        }
        for (model, (rth, count, first)) in self.cold {
            sys.warnings.push(format!(
                "model '{}' has rth = {rth} K/W, but {count} of its transistors have no fifth node (the first is {}): \
                 they do not heat themselves, as in ngspice 47. A fifth node, on which nothing else need hang, lets them",
                circuit.models[model as usize].name, circuit.devices[first as usize].name
            ));
        }
        warn_of_sources(self.unheeded, circuit, sys);
    }
}

/// Who puts a source on the node for a temperature wants a transistor to be as warm as that. If
/// nothing heats the transistor it does not see the node, as in ngspice. A resistor there is no
/// sign of a wish: IHP's cards have one of 1 Gohm on every such node.
fn warn_of_sources(mut unheeded: BTreeMap<NodeId, (usize, DeviceId)>, circuit: &Circuit, sys: &mut System) {
    if unheeded.is_empty() {
        return;
    }
    for source in circuit.devices.iter().filter(|d| is_source(d)) {
        for &node in source.nodes.iter().take(2) {
            // One line for each node, however many sources and transistors are there.
            let Some((count, first)) = unheeded.remove(&node) else { continue };
            let transistor = &circuit.devices[first as usize];
            let card = &circuit.models[transistor.model.expect("it has a card") as usize];
            let given = |name: &str, absent: f64| card.params.get(name).unwrap_or(absent);
            let (cold, off) = (!(given("rth", 0.0) > 0.0), given("selft", 1.0) != 1.0);
            let (why, set) = match (cold, off) {
                (true, true) => ("no rth above 0, and selft = 0", "rth above 0 and selft = 1"),
                (true, false) => ("no rth above 0", "rth above 0"),
                _ => ("selft = 0", "selft = 1"),
            };
            let others = if count > 1 { format!(" and {} more", count - 1) } else { String::new() };
            sys.warnings.push(format!(
                "source '{}' has no effect on {}{others}, whose thermal node '{}' it is on: the transistor does not heat \
                 itself, because its model '{}' has {why}. With {set} there its temperature follows the node; 'dtemp' of the \
                 transistor makes it warmer without that",
                source.name, transistor.name, circuit.node_name(node), card.name
            ));
        }
    }
}

/// Transistors that differ only in numbers share a batch; those that differ in one of these
/// do not.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Structure {
    pnp: bool,
    rcx: bool,
    rbx: bool,
    re: bool,
    rs: bool,
    /// The forward transport current is delayed.
    delayed: bool,
    /// Constant capacitances between the terminals.
    overlaps: bool,
    /// Its temperature is an unknown.
    hot: bool,
}

// Controlling voltages. The first six lie across junctions and are limited.
const VBEI: usize = 0;
const VBEX: usize = 1;
const VBCI: usize = 2;
const VBCX: usize = 3;
const VBEP: usize = 4;
const VBCP: usize = 5;
/// Across the resistances that depend on the state of the transistor.
const VRCI: usize = 6;
const VRBI: usize = 7;
const VRBP: usize = 8;
/// With excess phase, the delayed transport current and its change during a third of the delay
/// are unknowns of their own, as in the Gummel-Poon model.
const DELAYED: usize = 9;
const RATE: usize = 10;

// Branches, with ngspice's names for their currents.
const IBE: usize = 0;
const IBEX: usize = 1;
/// `Itzf - Itzr`.
const TRANSPORT: usize = 2;
const IBC: usize = 3;
/// The charge of the epitaxial collector.
const QBCX: usize = 4;
const IBEP: usize = 5;
const ICCP: usize = 6;
const IBCP: usize = 7;
const IRCI: usize = 8;
const IRBI: usize = 9;
const IRBP: usize = 10;
/// The controlling voltages of each of these branches. A delayed transport current also depends
/// on `DELAYED`, and everything on the temperature of a transistor that heats itself.
const NEEDS: [&[usize]; 11] = [
    &[VBEI, VBCI],
    &[VBEX],
    &[VBEI, VBCI],
    &[VBEI, VBCI],
    &[VBCX],
    &[VBCI, VBEP],
    &[VBCI, VBEP, VBCP],
    &[VBCP],
    &[VBCI, VBCX, VRCI],
    &[VBEI, VBCI, VRBI],
    &[VBCI, VBEP, VRBP],
];
/// Not branches of the network but the equations of the two unknowns of the delay.
const DELAY_EQUATION: usize = 11;
const RATE_EQUATION: usize = 12;

/// Of a transistor that heats itself, the rise of its temperature above that of the
/// surroundings, in kelvins.
const RISE: usize = 6;

/// Where a transistor that heats itself has the controlling voltage `k` of one that does not.
const fn among_hot(k: usize) -> usize {
    if k < RISE {
        k
    } else {
        k + 1
    }
}

/// See the constant of this name in `bjt.rs`: those two equations are in microamperes.
const DELAY_SCALE: f64 = 1e6;

impl Structure {
    fn polarity(self) -> f64 {
        if self.pnp {
            -1.0
        } else {
            1.0
        }
    }

    /// The unknowns that belong to one transistor alone, in their order, and whether they
    /// are there.
    fn inner(self) -> [(bool, &'static str, UnknownKind); 9] {
        [
            (self.rcx, "collector", UnknownKind::Voltage),
            (self.rbx, "base", UnknownKind::Voltage),
            (self.re, "emitter", UnknownKind::Voltage),
            (self.rs, "substrate", UnknownKind::Voltage),
            (true, "collci", UnknownKind::Voltage),
            (true, "basebi", UnknownKind::Voltage),
            (true, "basebp", UnknownKind::Voltage),
            (self.delayed, "transport", UnknownKind::Current),
            (self.delayed, "transport_rate", UnknownKind::Current),
        ]
    }

    fn shape(self) -> Shape {
        let [c, b, e, s] = [0, 1, 2, 3];
        // The fifth terminal is the rise of the temperature.
        let terminals = if self.hot { 5 } else { 4 };
        let mut n_local = terminals;
        let outside = [c, b, e, s, NOWHERE, NOWHERE, NOWHERE, NOWHERE, NOWHERE];
        let mut present = self.inner().map(|i| i.0).into_iter();
        let [cx, bx, ei, si, ci, bi, bp, delayed, rate] = outside.map(|otherwise| {
            if present.next() == Some(true) {
                n_local += 1;
                n_local - 1
            } else {
                otherwise
            }
        });
        let mut inputs =
            vec![(bi, ei), (bx, ei), (bi, ci), (bi, cx), (bx, bp), (si, bp), (cx, ci), (bx, bi), (bp, cx)];
        let ends = [
            (bi, ei),
            (bx, ei),
            (ci, ei),
            (bi, ci),
            (bi, cx),
            (bx, bp),
            (bx, si),
            (si, bp),
            (cx, ci),
            (bx, bi),
            (bp, cx),
        ];
        let mut branches: Vec<_> = ends.into_iter().zip(NEEDS.map(<[usize]>::to_vec)).collect();
        if self.delayed {
            inputs.extend([(delayed, NOWHERE), (rate, NOWHERE)]);
            branches[TRANSPORT].1.push(DELAYED);
            branches.push(((delayed, NOWHERE), vec![VBEI, VBCI, DELAYED, RATE]));
            branches.push(((rate, NOWHERE), vec![DELAYED, RATE]));
        }
        let series = [(self.rcx, (c, cx), "rcx"), (self.rbx, (b, bx), "rbx"), (self.re, (e, ei), "re"), (self.rs, (s, si), "rs")];
        let mut resistors = Vec::new();
        if self.hot {
            // The rise stands behind the junctions, because it is limited as they are.
            // Everything depends on it, the resistances too, which are branches here. One that
            // is not there lies between nowhere and nowhere.
            inputs.insert(RISE, (4, NOWHERE));
            for (_, needs) in &mut branches {
                needs.iter_mut().for_each(|k| *k = among_hot(*k));
                needs.push(RISE);
            }
            for (present, ends, _) in series {
                let ends = if present { ends } else { (NOWHERE, NOWHERE) };
                branches.push((ends, vec![RISE, inputs.len()]));
                inputs.push(ends);
            }
            branches.push(((4, NOWHERE), (0..inputs.len()).collect()));
        } else {
            let present = series.into_iter().enumerate().filter(|(_, r)| r.0);
            resistors.extend(present.map(|(which, (_, ends, label))| SeriesResistor { which, ends, label }));
        }
        Shape {
            n_local: n_local as usize,
            n_private: (n_local - terminals) as usize,
            inputs,
            branches,
            resistors,
            capacitors: if self.overlaps { vec![(0, (b, e)), (1, (b, c))] } else { vec![] },
            polarity: self.polarity(),
        }
    }
}

/// `parameters!` for one kind of number throughout, which can be made into another kind.
macro_rules! flat {
    ($(#[$doc:meta])* $name:ident { $($(#[$field_doc:meta])* $field:ident),* $(,)? }) => {
        parameters! { $(#[$doc])* $name { $($(#[$field_doc])* $field: L),* } }
        impl<L: Copy> $name<L> {
            #[inline(always)]
            fn map<M>(&self, into: impl Fn(L) -> M) -> $name<M> {
                $name { $($field: into(self.$field)),* }
            }
        }
    };
}

flat! {
    /// What the temperature changes. The same numbers as on the card before, and those to
    /// compute with after.
    Tempered {
        rcx, rci, rbx, rbi, re, rs, rbp,
        vo, gamm, ikf, avc2,
        is, isrr, isp, ibei, iben, ibci, ibcn, ibeip, ibenp, ibcip, ibcnp,
        nf, nr, vbbe, nbbe,
        pe, pc, ps,
        cje, cjc, cjep, cjcp,
    }
}

flat! {
    /// How the temperature changes it: exponents, energies in electronvolts, coefficients in
    /// 1/K, and the ideality factors and grading coefficients that the laws contain.
    Laws {
        tnom,
        xrcx, xrci, xrbx, xrbi, xre, xrs, xrbp,
        xvo, xikf, tavc, tnf, tvbbe1, tvbbe2, tnbbe,
        xis, xisr, xii, xin,
        ea, dear, eap, eaie, eane, eaic, eanc, eais, eans,
        nfp, nei, nen, nci, ncn, ncip, ncnp,
        me, mc, ms,
    }
}

/// The parameters at `t` kelvin, from those at `tnom`.
///
/// Written for dual numbers, so that a transistor that heats itself has the slopes with
/// respect to its temperature. For one that does not, `N` is 0 and this runs once.
fn at_temperature<L: Lane, const N: usize>(p: &Tempered<L>, law: &Laws<L>, t: Dual<L, N>) -> Tempered<Dual<L, N>> {
    let ratio = t / law.tnom;
    let ln_ratio = ratio.ln();
    let above = t - law.tnom;
    let vt = t * L::splat(K / Q);
    // Most cards leave most of the laws alone. Where all lanes do, the exponential is not
    // computed: the result is the same, and this runs in every evaluation of a hot transistor.
    let (zero, changes) = (L::splat(0.0), |x: L| x.is_lt(L::splat(0.0)).or(x.is_gt(L::splat(0.0))));
    let power = |value: L, x: L| {
        L::cond(changes(x).and(changes(value)), || (ln_ratio * x).exp() * value, || Dual::constant(value))
    };
    // Boltzmann's factor of an energy, as a logarithm.
    let boltzmann = |energy: L| (ratio - L::splat(1.0)) * energy / vt;
    let saturation = |i: L, x: L, energy: L, n: L| {
        let grown = || ((ln_ratio * x + boltzmann(energy)) / n).exp() * i;
        L::cond(changes(i).and(changes(x).or(changes(energy))), grown, || Dual::constant(i))
    };
    let linear = |value: L, slope: L| (above * slope + L::splat(1.0)) * value;
    // The built-in potential falls to zero smoothly: the model never lets it change its sign.
    // First what the carrier densities on both sides give at `tnom`, then that at `t`.
    let potential = |p: L, energy: L| {
        let vt_nominal = vt / ratio;
        let own = ((-(vt_nominal.recip() * p)).exp() * L::splat(-1.0) + L::splat(1.0)).ln();
        let at_nominal = own * vt_nominal * L::splat(2.0) + p;
        let moved = at_nominal * ratio - vt * ln_ratio * L::splat(3.0) - (ratio - L::splat(1.0)) * energy;
        let root = ((-moved / vt).exp() * L::splat(4.0) + L::splat(1.0)).sqrt();
        moved + ((root + L::splat(1.0)) * L::splat(0.5)).ln() * vt * L::splat(2.0)
    };
    let (pe, pc, ps) = (potential(p.pe, law.eaie), potential(p.pc, law.eaic), potential(p.ps, law.eais));
    let capacitance = |c: L, p: L, now: Dual<L, N>, m: L| {
        L::cond(changes(c), || (now.recip() * p).powf(m) * c, || Dual::constant(zero))
    };
    Tempered {
        rcx: power(p.rcx, law.xrcx),
        rci: power(p.rci, law.xrci),
        rbx: power(p.rbx, law.xrbx),
        rbi: power(p.rbi, law.xrbi),
        re: power(p.re, law.xre),
        rs: power(p.rs, law.xrs),
        rbp: power(p.rbp, law.xrbp),
        vo: power(p.vo, law.xvo),
        gamm: saturation(p.gamm, law.xis, law.ea, L::splat(1.0)),
        ikf: power(p.ikf, law.xikf),
        avc2: linear(p.avc2, law.tavc),
        is: saturation(p.is, law.xis, law.ea, p.nf),
        isrr: saturation(p.isrr, law.xisr, law.dear, p.nr),
        isp: saturation(p.isp, law.xis, law.eap, law.nfp),
        ibei: saturation(p.ibei, law.xii, law.eaie, law.nei),
        iben: saturation(p.iben, law.xin, law.eane, law.nen),
        ibci: saturation(p.ibci, law.xii, law.eaic, law.nci),
        ibcn: saturation(p.ibcn, law.xin, law.eanc, law.ncn),
        ibeip: saturation(p.ibeip, law.xii, law.eaic, law.nci),
        ibenp: saturation(p.ibenp, law.xin, law.eanc, law.ncn),
        ibcip: saturation(p.ibcip, law.xii, law.eais, law.ncip),
        ibcnp: saturation(p.ibcnp, law.xin, law.eans, law.ncnp),
        nf: linear(p.nf, law.tnf),
        nr: linear(p.nr, law.tnf),
        vbbe: (above * (above * law.tvbbe2 + law.tvbbe1) + L::splat(1.0)) * p.vbbe,
        nbbe: linear(p.nbbe, law.tnbbe),
        cje: capacitance(p.cje, p.pe, pe, law.me),
        cjc: capacitance(p.cjc, p.pc, pc, law.mc),
        cjep: capacitance(p.cjep, p.pc, pc, law.mc),
        cjcp: capacitance(p.cjcp, p.ps, ps, law.ms),
        pe,
        pc,
        ps,
    }
}

parameters! {
    /// The charge of a depletion layer relative to its capacitance at 0 V. Three forms: that
    /// of SPICE, whose capacitance goes on as a straight line above `fc` times the built-in
    /// potential; a smooth one, where `aj` is above 0; and one that also becomes constant
    /// where the layer reaches through the epitaxial collector, at `vrt`.
    ///
    /// All three are `primitive(v')` and `(v - v') c`, where `v'` is `v` held within the range
    /// in which the layer grows, and `c` the relative capacitance outside.
    Layer {
        /// The inverse of the potential, what its own share of the charge is multiplied with,
        /// and the exponent of the charge.
        inv_potential: L,
        size: L,
        exponent: L,
        /// Where the straight line begins, volts, the capacitance there and half its slope.
        limit: L,
        limit_c: L,
        limit_slope: L,
        /// Where the layer reaches through, and the capacitance from there on.
        reach: L,
        reach_c: L,
        /// `4 aj^2`, or 0 for the form of SPICE.
        smooth: L,
        /// `4 art^2` if the smooth form reaches through, else 0.
        smooth_reach: L,
        /// Middle and half the width of the range of that form, volts.
        middle: L,
        inv_half: L,
        /// `v'` and its charge at 0 V, which is the origin.
        origin: L,
        origin_charge: L,
    }
}

impl<L: Lane> Layer<L> {
    #[inline(always)]
    fn new(potential: L, m: L, fc: L, aj: L, vrt: L, art: L) -> Layer<L> {
        let (zero, one) = (L::splat(0.0), L::splat(1.0));
        let limit = fc * potential;
        let limit_c = (one - fc).powf(-m);
        let (is_smooth, reaches) = (aj.is_gt(zero), vrt.is_gt(zero));
        let smooth_reach = L::select(is_smooth.and(reaches).and(art.is_gt(zero)), art * 4.0 * art, zero);
        let mut layer = Layer {
            inv_potential: potential.recip(),
            size: potential / (one - m),
            exponent: one - m,
            limit,
            limit_c,
            limit_slope: m * 0.5 / potential * limit_c / (one - fc),
            reach: L::select(reaches, -vrt, L::splat(f64::NEG_INFINITY)),
            reach_c: L::cond(reaches, || (vrt / potential + one).powf(-m), || zero),
            smooth: L::select(is_smooth, aj * 4.0 * aj, zero),
            smooth_reach,
            middle: (limit - vrt) * 0.5,
            inv_half: L::splat(2.0) / (vrt + limit),
            origin: zero,
            origin_charge: zero,
        };
        let origin = L::cond(
            is_smooth,
            || {
                let [held, _] = layer.held(Dual::<L, 0>::constant(zero));
                [held.v, layer.primitive(held).v]
            },
            || [zero; 2],
        );
        [layer.origin, layer.origin_charge] = origin;
        layer
    }
}

impl Layer<f64> {
    /// See [`sumac_device::DeviceBatch::bend`]: as for the depletion layer of `junction.rs`,
    /// or where a smooth form turns.
    fn bend(&self) -> f64 {
        let m = 1.0 - self.exponent;
        let own = if m > 0.0 { (1.0 / self.inv_potential - self.limit) / m } else { f64::INFINITY };
        let smooth = if self.smooth > 0.0 { self.smooth.sqrt() } else { f64::INFINITY };
        let reach = if self.smooth_reach > 0.0 { self.smooth.min(self.smooth_reach).sqrt() / self.inv_half } else { f64::INFINITY };
        own.min(smooth).min(reach)
    }
}

impl<L: Lane> Layer<L> {
    /// The charge while the layer follows the voltage `v`.
    #[inline(always)]
    fn primitive<const N: usize>(&self, v: Dual<L, N>) -> Dual<L, N> {
        let one = L::splat(1.0);
        ((v * -self.inv_potential + one).powf(self.exponent) * -one + one) * self.size
    }

    /// `v'` of a smooth form and the capacitance outside.
    #[inline(always)]
    fn held<const N: usize>(&self, v: Dual<L, N>) -> [Dual<L, N>; 2] {
        let (one, half) = (L::splat(1.0), L::splat(0.5));
        L::cond(
            self.smooth_reach.is_gt(L::splat(0.0)),
            || {
                let x = (v - self.middle) * self.inv_half;
                let root = |distance: Dual<L, N>, width: L| (distance.sq() + width).sqrt();
                let held = x * L::splat(2.0) / (root(x - one, self.smooth) + root(x + one, self.smooth_reach));
                let forward = (held + one) * half;
                [held / self.inv_half + self.middle, forward * (self.limit_c - self.reach_c) + self.reach_c]
            },
            || {
                let beyond = v - self.limit;
                let held = (beyond - (beyond.sq() + self.smooth).sqrt()) * half + self.limit;
                [held, Dual::constant(self.limit_c)]
            },
        )
    }

    #[inline(always)]
    fn charge<const N: usize>(&self, v: Dual<L, N>) -> Dual<L, N> {
        let zero = L::splat(0.0);
        L::cond(
            self.smooth.is_gt(zero),
            || {
                let [held, c] = self.held(v);
                self.primitive(held) - self.origin_charge + (v - held + self.origin) * c
            },
            || {
                let held = v.max(Dual::constant(self.reach)).min(Dual::constant(self.limit));
                let beyond = v - held;
                let c = L::select(beyond.v.is_lt(zero), self.reach_c, self.limit_c);
                // Only the capacitance above the limit has a slope.
                let slope = L::select(beyond.v.is_lt(zero), zero, self.limit_slope);
                self.primitive(held) + beyond * (beyond * slope + c)
            },
        )
    }
}

flat! {
    /// What the temperature does not change, for all units together, with the infinities that
    /// a 0 on the card stands for as the 0 of their inverses.
    Fixed {
        /// `area * m`.
        size,
        /// Base width modulation.
        inv_vef,
        inv_ver,
        /// High injection. A `qbm` below 0.5 means the old form of the charge of the base.
        inv_ikr,
        nkf,
        inv_nkf,
        qbm,
        wsp,
        inv_ikp,
        ibbe,
        wbe,
        avc1,
        mc,
        inv_hrcf,
        /// Shape of the depletion layers: `aj` of base-emitter, base-collector and substrate.
        fc,
        aje,
        ajc,
        ajs,
        vrt,
        art,
        ccso,
        qco,
        tf,
        qtf,
        xtf,
        inv_vtf,
        inv_itf,
        /// Without a knee current the growth of the transit time is complete at any current.
        complete,
        tr,
        td,
        cbeo,
        cbco,
        /// Flicker noise is `flicker |i|^afn / f^bfn`.
        flicker,
        afn,
        bfn,
    }
}

flat! {
    /// How far a junction voltage may go in one iteration, at the temperature of the surroundings.
    /// This changes the way to a solution and not the solution.
    Limits {
        vt,
        start,
        critical,
        /// The voltage that makes `e` of the breakdown, and where its current is bent most.
        /// Infinitely far away if there is none.
        v_breakdown,
        critical_breakdown,
        breakdown,
    }
}

parameters! {
    /// One transistor at its temperature. Currents, conductances and charges are those of all
    /// units together; the voltages of the junctions are those that make `e`, and stand as
    /// their inverses.
    Params {
        fixed: Fixed<L>,
        limits: Limits<L>,
        vt: L,
        inv_vt: L,
        is: L,
        inv_vf: L,
        is_reverse: L,
        inv_vr: L,
        inv_ikf: L,
        /// The parasitic transistor.
        isp: L,
        inv_vp: L,
        /// Base current, ideal and not, and breakdown of the junction.
        ibei: L,
        inv_vei: L,
        iben: L,
        inv_ven: L,
        vbbe: L,
        inv_vbb: L,
        ebbe: L,
        ibci: L,
        inv_vci: L,
        ibcn: L,
        inv_vcn: L,
        ibeip: L,
        ibenp: L,
        ibcip: L,
        inv_vcip: L,
        ibcnp: L,
        inv_vcnp: L,
        /// Avalanche.
        avc2: L,
        pc: L,
        /// Epitaxial collector.
        g_ci: L,
        gamm: L,
        inv_vo: L,
        /// The two resistances whose conductance goes with a base charge.
        g_bi: L,
        g_bp: L,
        /// Charges.
        cje: L,
        be: Layer<L>,
        cjc: L,
        cjep: L,
        bc: Layer<L>,
        cjcp: L,
        cs: Layer<L>,
        g_cx: L,
        g_bx: L,
        g_e: L,
        g_s: L,
        four_kt: L,
    }
}

impl<L: Lane> Params<L> {
    /// A transistor at `t` kelvin, from what `at_temperature` gives there. The same equations
    /// for one that stays at its temperature and one that heats itself.
    #[inline(always)]
    fn new(now: &Tempered<L>, law: &Laws<L>, fixed: Fixed<L>, limits: Limits<L>, t: L) -> Params<L> {
        let (zero, scale) = (L::splat(0.0), fixed.size);
        let vt = t * (K / Q);
        // Zero stands for infinity in these, and so does what is below it, as in ngspice.
        let inverse = |v: L| L::select(v.is_gt(zero), v.recip(), zero);
        let conductance = |r: L| L::select(r.is_gt(zero), scale / r, zero);
        let per_volt = |ideality: L| (ideality * vt).recip();
        let v_breakdown = now.nbbe * vt;
        Params {
            fixed,
            limits,
            vt,
            inv_vt: vt.recip(),
            is: now.is * scale,
            inv_vf: per_volt(now.nf),
            is_reverse: now.is * now.isrr * scale,
            inv_vr: per_volt(now.nr),
            inv_ikf: inverse(now.ikf * scale),
            isp: now.isp * scale,
            inv_vp: per_volt(law.nfp),
            ibei: now.ibei * scale,
            inv_vei: per_volt(law.nei),
            iben: now.iben * scale,
            inv_ven: per_volt(law.nen),
            vbbe: now.vbbe,
            inv_vbb: v_breakdown.recip(),
            ebbe: (-now.vbbe / v_breakdown).exp(),
            ibci: now.ibci * scale,
            inv_vci: per_volt(law.nci),
            ibcn: now.ibcn * scale,
            inv_vcn: per_volt(law.ncn),
            ibeip: now.ibeip * scale,
            ibenp: now.ibenp * scale,
            ibcip: now.ibcip * scale,
            inv_vcip: per_volt(law.ncip),
            ibcnp: now.ibcnp * scale,
            inv_vcnp: per_volt(law.ncnp),
            avc2: now.avc2,
            pc: now.pc,
            g_ci: conductance(now.rci),
            gamm: now.gamm,
            inv_vo: inverse(now.vo),
            g_bi: conductance(now.rbi),
            g_bp: conductance(now.rbp),
            cje: now.cje * scale,
            be: Layer::new(now.pe, law.me, fixed.fc, fixed.aje, zero, zero),
            cjc: now.cjc * scale,
            cjep: now.cjep * scale,
            bc: Layer::new(now.pc, law.mc, fixed.fc, fixed.ajc, fixed.vrt, fixed.art),
            cjcp: now.cjcp * scale,
            cs: Layer::new(now.ps, law.ms, fixed.fc, fixed.ajs, zero, zero),
            g_cx: conductance(now.rcx),
            g_bx: conductance(now.rbx),
            g_e: conductance(now.re),
            g_s: conductance(now.rs),
            four_kt: t * (4.0 * constants::K),
        }
    }
}

impl<L: Lane> Limits<L> {
    fn start<const V: usize>(&self) -> [L; V] {
        std::array::from_fn(|k| if k == VBEI || k == VBEX { self.start } else { L::splat(0.0) })
    }

    /// The first six of the voltages limited, those across junctions.
    #[inline(always)]
    fn apply<const V: usize>(&self, mut v: [L; V], old: [L; V]) -> [L; V] {
        // In breakdown the exponential of the base-emitter junction runs the other way.
        let near = (self.v_breakdown * 10.0 - self.breakdown).min(L::splat(0.0));
        for k in [VBEI, VBEX] {
            v[k] = L::cond(
                v[k].is_lt(near),
                || {
                    let beyond = -(v[k] + self.breakdown);
                    let old = -(old[k] + self.breakdown);
                    let limited = junction::limit(beyond, old, self.v_breakdown, self.critical_breakdown);
                    L::select(limited.is_lt(beyond), -(limited + self.breakdown), v[k])
                },
                || junction::limit(v[k], old[k], self.vt, self.critical),
            );
        }
        for k in [VBCI, VBCX, VBEP, VBCP] {
            v[k] = junction::limit(v[k], old[k], self.vt, self.critical);
        }
        v
    }
}

/// The range in which a parameter makes sense, as a message words it.
#[derive(Clone, Copy)]
enum Range {
    ZeroOrMore,
    /// A grading coefficient. At 1 the charge has no value.
    Grading,
    BelowOne,
    Share,
}

impl Range {
    fn check(self, card: &Card, name: &str, default: f64) -> Result<f64, String> {
        let v = card.or(name, default);
        let (ok, what) = match self {
            Range::ZeroOrMore => (v >= 0.0, "0 or more"),
            Range::Grading => ((0.0..1.0).contains(&v), "between 0 and 1"),
            Range::BelowOne => ((0.0..1.0).contains(&v), "from 0 to below 1"),
            Range::Share => ((0.0..=1.0).contains(&v), "from 0 to 1"),
        };
        if ok {
            Ok(v)
        } else {
            Err(format!("parameter '{name}' of model '{}': the value {v} is not supported, it must be {what}", card.name))
        }
    }
}

/// Everything that a circuit says about one transistor.
struct Read {
    structure: Structure,
    params: Params<f64>,
    /// Of one that heats itself.
    hot: Option<Hot<f64>>,
}

/// The first number at a temperature with which the model cannot compute, and its name. The
/// linear laws end somewhere, and exponentials overflow far from where a card was made.
fn useless(now: &Tempered<f64>) -> Option<(&'static str, f64)> {
    let positive = [("nf", now.nf), ("nr", now.nr), ("nbbe", now.nbbe), ("pe", now.pe), ("pc", now.pc), ("ps", now.ps)];
    let finite = [
        ("rcx", now.rcx), ("rci", now.rci), ("rbx", now.rbx), ("rbi", now.rbi), ("re", now.re), ("rs", now.rs),
        ("rbp", now.rbp), ("vo", now.vo), ("gamm", now.gamm), ("ikf", now.ikf), ("avc2", now.avc2), ("is", now.is),
        ("isrr", now.isrr), ("isp", now.isp), ("ibei", now.ibei), ("iben", now.iben), ("ibci", now.ibci),
        ("ibcn", now.ibcn), ("ibeip", now.ibeip), ("ibenp", now.ibenp), ("ibcip", now.ibcip), ("ibcnp", now.ibcnp),
        ("vbbe", now.vbbe), ("cje", now.cje), ("cjc", now.cjc), ("cjep", now.cjep), ("cjcp", now.cjcp),
    ];
    let bad = positive.into_iter().find(|(_, v)| !(*v > 0.0 && v.is_finite()));
    // Below 0 the rate of the avalanche grows without bounds in saturation.
    let bad = bad.or((now.avc2 < 0.0).then_some(("avc2", now.avc2)));
    bad.or(finite.into_iter().find(|(_, v)| !v.is_finite()))
}

/// The coldest and the hottest that a transistor that heats itself may become, Celsius. The
/// laws of the model are fitted near room temperature, and their exponentials overflow far from
/// it. VBIC 1.3 has these two numbers as the defaults of `tminclip` and `tmaxclip`.
const RANGE: [f64; 2] = [-100.0, 500.0];

fn parameters(c: &Circuit, d: &Device, card: &Card, m: f64, pnp: bool) -> Result<Read, BuildError> {
    let or = |name: &str, default: f64| card.or(name, default);
    let zero = |name: &str| card.or(name, 0.0);
    let within = |range: Range, name: &str, default: f64| range.check(card, name, default).map_err(|e| error(d, e));
    let size = |name: &str, default: f64| within(Range::ZeroOrMore, name, default);
    let above_zero = |name: &str, default: f64| positive(d, card, name, default);
    let refuse = |name: &str, why: &str| Err(error(d, format!("parameter '{name}' of model '{}': {why}", card.name)));

    if ![0.0, 1.0].contains(&or("selft", 0.0)) {
        return refuse("selft", "a value other than 0 and 1 is not supported");
    }
    for name in ["rcx", "rci", "rbx", "rbi", "re", "rs", "rbp"] {
        if zero(name) < 0.0 {
            return refuse(name, "a negative resistance is not supported");
        }
    }
    let afn = above_zero("afn", 1.0)?;
    let resistance = |name: &str, default: f64| card.get(name).map_or(default, |r| r.max(LEAST_RESISTANCE));
    let (avc1, avc2) = (size("avc1", 0.0)?, size("avc2", 0.0)?);
    let nominal = Tempered {
        rcx: resistance("rcx", 0.0),
        rci: resistance("rci", INNER_RESISTANCE),
        rbx: resistance("rbx", 0.0),
        rbi: resistance("rbi", INNER_RESISTANCE),
        re: resistance("re", 0.0),
        rs: resistance("rs", 0.0),
        rbp: resistance("rbp", INNER_RESISTANCE),
        vo: zero("vo"),
        gamm: size("gamm", 0.0)?,
        ikf: zero("ikf"),
        // Of a card without an avalanche its law must not end the range of the temperature.
        avc2: if avc1 > 0.0 { avc2 } else { 0.0 },
        is: above_zero("is", 1e-16)?,
        isrr: size("isrr", 1.0)?,
        isp: size("isp", 0.0)?,
        ibei: size("ibei", 1e-18)?,
        iben: size("iben", 0.0)?,
        ibci: size("ibci", 1e-16)?,
        ibcn: size("ibcn", 0.0)?,
        ibeip: size("ibeip", 0.0)?,
        ibenp: size("ibenp", 0.0)?,
        ibcip: size("ibcip", 0.0)?,
        ibcnp: size("ibcnp", 0.0)?,
        nf: above_zero("nf", 1.0)?,
        nr: above_zero("nr", 1.0)?,
        vbbe: zero("vbbe"),
        nbbe: above_zero("nbbe", 1.0)?,
        pe: above_zero("pe", 0.75)?,
        pc: above_zero("pc", 0.75)?,
        ps: above_zero("ps", 0.75)?,
        cje: size("cje", 0.0)?,
        cjc: size("cjc", 0.0)?,
        cjep: size("cjep", 0.0)?,
        cjcp: size("cjcp", 0.0)?,
    };
    // Unlike the Gummel-Poon model, whose card falls back on `.options tnom`, this one means
    // 27 Celsius, as in ngspice.
    let tnom = or("tnom", 27.0) + CELSIUS;
    if tnom <= 0.0 {
        return refuse("tnom", &format!("the value {} is not supported, it must be above -273.15", tnom - CELSIUS));
    }
    let law = Laws {
        tnom,
        xrcx: zero("xrcx"),
        xrci: zero("xrci"),
        xrbx: zero("xrbx"),
        xrbi: zero("xrbi"),
        xre: zero("xre"),
        xrs: zero("xrs"),
        xrbp: zero("xrbp"),
        xvo: zero("xvo"),
        xikf: zero("xikf"),
        tavc: zero("tavc"),
        tnf: zero("tnf"),
        tvbbe1: zero("tvbbe1"),
        tvbbe2: zero("tvbbe2"),
        tnbbe: zero("tnbbe"),
        xis: or("xis", 3.0),
        xisr: zero("xisr"),
        xii: or("xii", 3.0),
        xin: or("xin", 3.0),
        ea: or("ea", 1.12),
        dear: zero("dear"),
        eap: or("eap", 1.12),
        eaie: or("eaie", 1.12),
        eane: or("eane", 1.12),
        eaic: or("eaic", 1.12),
        eanc: or("eanc", 1.12),
        eais: or("eais", 1.12),
        eans: or("eans", 1.12),
        nfp: above_zero("nfp", 1.0)?,
        nei: above_zero("nei", 1.0)?,
        nen: above_zero("nen", 2.0)?,
        nci: above_zero("nci", 1.0)?,
        ncn: above_zero("ncn", 2.0)?,
        ncip: above_zero("ncip", 1.0)?,
        ncnp: above_zero("ncnp", 2.0)?,
        me: within(Range::Grading, "me", 0.33)?,
        mc: within(Range::Grading, "mc", 0.33)?,
        ms: within(Range::Grading, "ms", 0.33)?,
    };
    let area = d.params.get_or("area", 1.0);
    if area.is_nan() || area <= 0.0 || area.is_infinite() {
        return Err(error(d, format!("has an area of {area}")));
    }
    let scale = area * m;

    // Here `dtemp` counts beside `temp` too, as in ngspice's VBIC, and the card has one more.
    let celsius = d.params.get("temp").unwrap_or(c.options.temp) + d.params.get_or("dtemp", 0.0) + zero("dtemp");
    let t = celsius + CELSIUS;
    if t <= 0.0 || !t.is_finite() {
        return Err(error(d, format!("the temperature is {celsius} Celsius")));
    }
    let at = |t: f64| at_temperature(&nominal, &law, Dual::<f64, 0>::constant(t)).map(|x| x.v);
    let now = at(t);
    if let Some((name, v)) = useless(&now) {
        return Err(error(d, format!("{name} of model '{}' is {v} at {celsius:.2} Celsius", card.name)));
    }

    let nkf = above_zero("nkf", 0.5)?;
    // Zero stands for infinity in these, and so does what is below it, as in ngspice.
    let inverse = |v: f64| if v > 0.0 { 1.0 / v } else { 0.0 };
    let breaks = nominal.vbbe > 0.0;
    let ibbe = size("ibbe", 1e-6)? * if breaks { scale } else { 0.0 };
    let itf = zero("itf");
    let fixed = Fixed {
        size: scale,
        inv_vef: inverse(zero("vef")),
        inv_ver: inverse(zero("ver")),
        inv_ikr: inverse(zero("ikr") * scale),
        nkf,
        inv_nkf: 1.0 / nkf,
        qbm: zero("qbm"),
        wsp: within(Range::Share, "wsp", 1.0)?,
        inv_ikp: inverse(zero("ikp") * scale),
        ibbe,
        wbe: within(Range::Share, "wbe", 1.0)?,
        avc1,
        mc: law.mc,
        inv_hrcf: inverse(or("hrcf", 1.0)),
        fc: within(Range::BelowOne, "fc", 0.9)?,
        aje: or("aje", -0.5),
        ajc: or("ajc", -0.5),
        ajs: or("ajs", -0.5),
        vrt: zero("vrt"),
        art: or("art", 0.1),
        ccso: size("ccso", 0.0)? * scale,
        qco: size("qco", 0.0)? * scale,
        tf: size("tf", 0.0)?,
        qtf: zero("qtf"),
        xtf: zero("xtf"),
        inv_vtf: inverse(zero("vtf")) / 1.44,
        inv_itf: inverse(itf * scale),
        complete: if itf > 0.0 { 0.0 } else { 1.0 },
        tr: size("tr", 0.0)?,
        td: size("td", 0.0)?,
        cbeo: size("cbeo", 0.0)? * scale,
        cbco: size("cbco", 0.0)? * scale,
        // The noise powers of transistors side by side add up, whatever `afn` is.
        flicker: size("kfn", 0.0)? * real::pow(scale, 1.0 - afn),
        afn,
        bfn: or("bfn", 1.0),
    };
    let vt = K / Q * t;
    let v_breakdown = now.nbbe * vt;
    let critical = critical_voltage(nominal.is * scale, vt);
    let off = d.params.get_or("off", 0.0) != 0.0;
    let limits = Limits {
        vt,
        start: if off || critical.is_infinite() { 0.0 } else { critical },
        critical,
        v_breakdown,
        critical_breakdown: if breaks && ibbe > 0.0 { critical_voltage(ibbe, v_breakdown) } else { f64::INFINITY },
        breakdown: if breaks { now.vbbe } else { f64::INFINITY },
    };
    let params = Params::new(&now, &law, fixed, limits, t);

    let (rth, cth) = (size("rth", 0.0)?, size("cth", 0.0)?);
    let hot = if d.nodes.len() == 5 && heats(card) {
        if !(RANGE[0]..=RANGE[1]).contains(&celsius) {
            let words = format!(
                "the temperature is {celsius} Celsius, and a transistor that heats itself has a model for {} to {} Celsius",
                RANGE[0], RANGE[1]
            );
            return Err(error(d, words));
        }
        // Where the model ends earlier: a linear law may pass through zero on the way.
        let [least, most] = RANGE.map(|end| {
            let (mut good, mut bad) = (t, end + CELSIUS);
            if useless(&at(bad)).is_none() {
                return bad - t;
            }
            for _ in 0..60 {
                let middle = 0.5 * (good + bad);
                *(if useless(&at(middle)).is_none() { &mut good } else { &mut bad }) = middle;
            }
            good - t
        });
        let transistor = Transistor { polarity: 1.0 };
        // A current grows e-fold within the thermal energy at this temperature over the energy
        // that the carriers need, of which each current has its share.
        let steepest = [
            (true, law.ea / nominal.nf),
            (nominal.ibei > 0.0, law.eaie / law.nei),
            (nominal.iben > 0.0, law.eane / law.nen),
            (nominal.ibci > 0.0 || nominal.ibeip > 0.0, law.eaic / law.nci),
            (nominal.ibcn > 0.0 || nominal.ibenp > 0.0, law.eanc / law.ncn),
            (nominal.isp > 0.0, law.eap / law.nfp),
            (nominal.ibcip > 0.0, law.eais / law.ncip),
            (nominal.ibcnp > 0.0, law.eans / law.ncnp),
        ];
        let steepest = steepest.into_iter().filter(|e| e.0).fold(LEAST_ENERGY, |most, e| most.max(e.1));
        Some(Hot {
            nominal,
            laws: law,
            fixed,
            limits,
            ambient: t,
            least,
            most,
            g_th: scale / rth,
            c_th: scale * cth.max(LEAST_THERMAL_CAPACITANCE),
            bend: Model::<9, 11, 4>::bend(&transistor, &params),
            bend_of_rise: vt * t / steepest,
        })
    } else {
        None
    };
    let structure = Structure {
        pnp,
        rcx: params.g_cx > 0.0,
        rbx: params.g_bx > 0.0,
        re: params.g_e > 0.0,
        rs: params.g_s > 0.0,
        delayed: fixed.td > 0.0,
        overlaps: fixed.cbeo > 0.0 || fixed.cbco > 0.0,
        hot: hot.is_some(),
    };
    Ok(Read { structure, params, hot })
}

/// The same quantity as a function of more voltages: slope number `k` becomes number `at[k]`.
#[inline(always)]
fn among<L: Lane, const N: usize, const M: usize>(x: Dual<L, N>, at: [usize; N]) -> Dual<L, M> {
    let mut d = [L::splat(0.0); M];
    for (k, slope) in at.into_iter().zip(x.d) {
        d[k] = slope;
    }
    Dual { v: x.v, d }
}

/// Current of a junction that may be missing, with the inverse of the voltage that makes `e`.
/// Not that of `junction.rs`, which has a longer tail in reverse.
#[inline(always)]
fn diode<L: Lane>(v: Dual<L, 1>, is: L, inv_v: L) -> Dual<L, 1> {
    let zero = L::splat(0.0);
    L::cond(is.is_gt(zero), || (junction::exp(v * inv_v) - L::splat(1.0)) * is, || Dual::constant(zero))
}

/// Never reached with sensible parameters: what stands under a root stays above zero although
/// a reverse current of junctions lowers it.
const LEAST: f64 = 1e-30;

/// Where the equations leave their results. Each depends on few of the controlling voltages:
/// slope number `k` of `x` is the one with respect to voltage `at[k]`.
trait Results<L> {
    fn current<const N: usize>(&mut self, branch: usize, x: Dual<L, N>, at: [usize; N]);
    fn charge<const N: usize>(&mut self, branch: usize, x: Dual<L, N>, at: [usize; N]);
}

/// The results of a transistor that stays at its temperature. What is not written is zero.
struct Cold<'a, L, const V: usize, const B: usize>(&'a mut [Flow<L, V>; B]);

#[inline(always)]
fn place<L: Lane, const N: usize, const V: usize>(to: &mut Dual<L, V>, x: Dual<L, N>, at: [usize; N]) {
    to.v = x.v;
    for (k, slope) in at.into_iter().zip(x.d) {
        to.d[k] = slope;
    }
}

impl<L: Lane, const V: usize, const B: usize> Results<L> for Cold<'_, L, V, B> {
    #[inline(always)]
    fn current<const N: usize>(&mut self, branch: usize, x: Dual<L, N>, at: [usize; N]) {
        place(&mut self.0[branch].i, x, at);
    }
    #[inline(always)]
    fn charge<const N: usize>(&mut self, branch: usize, x: Dual<L, N>, at: [usize; N]) {
        place(&mut self.0[branch].q, x, at);
    }
}

/// Those of one that heats itself: the slopes with respect to the temperature come with the
/// values, and those of the slopes are left out.
struct Warm<'a, L, const V: usize, const B: usize>(&'a mut [Flow<L, V>; B]);

#[inline(always)]
fn warm<L: Lane, const N: usize, const V: usize>(to: &mut Dual<L, V>, x: Dual<Tracked<L, 1>, N>, at: [usize; N]) {
    to.v = x.v.0.v;
    to.d[RISE] = x.v.0.d[0];
    for (k, slope) in at.into_iter().zip(x.d) {
        to.d[among_hot(k)] = slope.0.v;
    }
}

impl<L: Lane, const V: usize, const B: usize> Results<Tracked<L, 1>> for Warm<'_, L, V, B> {
    #[inline(always)]
    fn current<const N: usize>(&mut self, branch: usize, x: Dual<Tracked<L, 1>, N>, at: [usize; N]) {
        warm(&mut self.0[branch].i, x, at);
    }
    #[inline(always)]
    fn charge<const N: usize>(&mut self, branch: usize, x: Dual<Tracked<L, 1>, N>, at: [usize; N]) {
        warm(&mut self.0[branch].q, x, at);
    }
}

/// The equations between the inner nodes.
struct Transistor {
    polarity: f64,
}

/// All currents and charges at the controlling voltages `v`, of which there are 9, or 11 if the
/// transport current is delayed.
#[inline(always)]
fn equations<L: Lane, const V: usize>(p: &Params<L>, v: &[L; V], gmin: f64, charges: bool, to: &mut impl Results<L>) {
    let (zero, half, one) = (L::splat(0.0), L::splat(0.5), L::splat(1.0));
    let present = |x: L| x.is_gt(zero);
    let nothing = || Dual::<L, 1>::constant(zero);
    // Each junction as a function of its own voltage.
    let own = |k: usize| Dual::<L, 1>::input(v[k], 0);
    let [vbei, vbex, vbci, vbcx, vbep, vbcp] = [VBEI, VBEX, VBCI, VBCX, VBEP, VBCP].map(own);
    let gmin = p.fixed.size * gmin;

    // The transistor proper. Below, `inner` numbers its two voltages.
    let forward = diode(vbei, p.is, p.inv_vf);
    let reverse = diode(vbci, p.is_reverse, p.inv_vr);
    let wanted = |c: L| if charges { present(c) } else { present(zero) };
    let depletion = |layer: &Layer<L>, v: Dual<L, 1>, needed: L::Mask| L::cond(needed, || layer.charge(v), nothing);
    let q_bei = depletion(&p.be, vbei, wanted(p.cje).or(present(p.fixed.inv_ver)));
    let q_bci = depletion(&p.bc, vbci, wanted(p.cjc).or(present(p.fixed.inv_vef)));
    let (e, c) = (|x: Dual<L, 1>| among::<L, 1, 2>(x, [0]), |x: Dual<L, 1>| among::<L, 1, 2>(x, [1]));
    // The base has a width left however far the two layers reach into it.
    let least_width = L::splat(1e-4);
    let width = e(q_bei) * p.fixed.inv_ver + c(q_bci) * p.fixed.inv_vef + (one - least_width);
    let width = ((width.sq() + L::splat(1e-8)).sqrt() + width) * half + least_width;
    let injected = (e(forward) * p.inv_ikf + c(reverse) * p.fixed.inv_ikr) * L::splat(4.0);
    let square_root = p.fixed.nkf.is_lt(half).or(p.fixed.nkf.is_gt(half)).not();
    let root = |x: Dual<L, 2>| {
        let x = x.max(Dual::constant(L::splat(LEAST)));
        L::cond(square_root, || x.sqrt(), || x.powf(p.fixed.nkf))
    };
    let base_charge = L::cond(
        p.fixed.qbm.is_lt(half),
        || {
            let grown = L::cond(square_root, || width.sq(), || width.powf(p.fixed.inv_nkf));
            (width + root(grown + injected)) * half
        },
        || width * (root(injected + one) + one) * half,
    );
    let per_charge = base_charge.recip();
    let (arriving, leaving) = (e(forward) * per_charge, c(reverse) * per_charge);

    let base_current = |v: Dual<L, 1>| {
        let breakdown = L::cond(
            present(p.fixed.ibbe),
            || (junction::exp((v + p.vbbe) * -p.inv_vbb) - p.ebbe) * p.fixed.ibbe,
            nothing,
        );
        diode(v, p.ibei, p.inv_vei) + diode(v, p.iben, p.inv_ven) - breakdown
    };
    let outer_part = one - p.fixed.wbe;
    let i_be = L::cond(present(p.fixed.wbe), || base_current(vbei) * p.fixed.wbe, nothing) + vbei * gmin;
    let i_bex = L::cond(present(outer_part), || base_current(vbex) * outer_part, nothing) + vbex * gmin;

    let i_bcj = c(diode(vbci, p.ibci, p.inv_vci) + diode(vbci, p.ibcn, p.inv_vcn));
    let multiplied = L::cond(
        present(p.fixed.avc1),
        || {
            let across = vbci * -one + p.pc;
            let across = ((across.sq() + L::splat(0.01)).sqrt() + across) * half;
            let rate = across * junction::exp(across.powf(p.fixed.mc - one) * -p.avc2) * p.fixed.avc1;
            (arriving - leaving - i_bcj) * c(rate)
        },
        || Dual::constant(zero),
    );
    let i_bc = i_bcj - multiplied + c(vbci * gmin);

    // The epitaxial collector. Its conductivity follows the carriers on its two sides.
    let across = Dual::<L, 3>::input(v[VRCI], 0);
    let flooded = |v: Dual<L, 1>| (junction::exp(v * p.inv_vt) * p.gamm + one).sqrt();
    let [k_bci, k_bcx] = L::cond(
        present(p.gamm),
        || [flooded(vbci), flooded(vbcx)],
        || [Dual::constant(one); 2],
    );
    let ohmic = L::cond(
        present(p.gamm),
        || {
            let (a, b) = (among::<L, 1, 3>(k_bci, [1]), among::<L, 1, 3>(k_bcx, [2]));
            across + (a - b - ((a + one) / (b + one)).ln()) * p.vt
        },
        || across,
    );
    let i_rci = L::cond(
        present(p.inv_vo),
        || {
            let field = (across.sq() + L::splat(0.01)).sqrt() * (p.inv_vo * p.fixed.inv_hrcf * 0.5) + one;
            let saturated = ohmic * p.inv_vo / field;
            ohmic / (saturated.sq() + one).sqrt()
        },
        || ohmic,
    ) * p.g_ci;

    // The parasitic transistor. `outer` numbers Vbci and Vbep.
    let (i_fp, q_bp) = L::cond(
        present(p.isp),
        || {
            let part = |v: Dual<L, 1>, share: L| {
                L::cond(present(share), || junction::exp(v * p.inv_vp) * share, nothing)
            };
            let ep = among::<L, 1, 2>(part(vbep, p.fixed.wsp), [1]);
            let i = (ep + among(part(vbci, one - p.fixed.wsp), [0]) - one) * p.isp;
            let x = i * (p.fixed.inv_ikp * 4.0) + one;
            (i, (x.max(Dual::constant(L::splat(LEAST))).sqrt() + one) * half)
        },
        || (Dual::constant(zero), Dual::constant(one)),
    );
    let i_ccp = L::cond(
        present(p.isp),
        || {
            let i_rp = diode(vbcp, p.isp, p.inv_vp);
            (among::<L, 2, 3>(i_fp, [0, 1]) - among(i_rp, [2])) / among(q_bp, [0, 1])
        },
        || Dual::constant(zero),
    );
    let i_bep = diode(vbep, p.ibeip, p.inv_vci) + diode(vbep, p.ibenp, p.inv_vcn) + vbep * gmin;
    let i_bcp = diode(vbcp, p.ibcip, p.inv_vcip) + diode(vbcp, p.ibcnp, p.inv_vcnp) + vbcp * gmin;

    // The two resistances that the charge of a base modulates.
    let i_rbi = among::<L, 2, 3>(base_charge, [0, 1]) * Dual::input(v[VRBI], 2) * p.g_bi;
    let i_rbp = among::<L, 2, 3>(q_bp, [0, 1]) * Dual::input(v[VRBP], 2) * p.g_bp;

    if charges {
        let diffusion = L::cond(
            present(p.fixed.tf),
            || {
                // The transit time grows while the current is a forward one.
                let growth = L::cond(
                    p.fixed.xtf.is_gt(zero).or(p.fixed.xtf.is_lt(zero)).and(present(forward.v)),
                    || {
                        let level = forward * p.fixed.inv_itf;
                        let level = level / (level + one);
                        let rise = junction::exp(vbci * p.fixed.inv_vtf) * p.fixed.xtf;
                        c(rise) * e(level.sq() + p.fixed.complete)
                    },
                    || Dual::constant(zero),
                );
                (width * p.fixed.qtf + one) * (growth + one) * arriving * p.fixed.tf
            },
            || Dual::constant(zero),
        );
        to.charge(IBE, e(q_bei * (p.cje * p.fixed.wbe)) + diffusion, [VBEI, VBCI]);
        let outer = p.cje * outer_part;
        to.charge(IBEX, depletion(&p.be, vbex, present(outer)) * outer, [VBEX]);
        to.charge(IBC, q_bci * p.cjc + reverse * p.fixed.tr + k_bci * p.fixed.qco, [VBCI]);
        to.charge(QBCX, k_bcx * p.fixed.qco, [VBCX]);
        let parasitic = among::<L, 1, 2>(depletion(&p.bc, vbep, present(p.cjep)) * p.cjep, [1]);
        to.charge(IBEP, parasitic + i_fp * p.fixed.tr, [VBCI, VBEP]);
        to.charge(IBCP, depletion(&p.cs, vbcp, present(p.cjcp)) * p.cjcp + vbcp * p.fixed.ccso, [VBCP]);
    }

    // Excess phase: a filter with the transfer function 1 / (1 + s td + (s td)^2 / 3), as
    // two equations of first order. See `bjt.rs`, which has the same.
    if V > RATE {
        let scale = L::splat(DELAY_SCALE);
        let td = p.fixed.td * DELAY_SCALE;
        let [delayed, rate] = [DELAYED, RATE].map(|k| v[k]);
        let transport = Dual::<L, 3>::input(delayed, 2) - among(leaving, [0, 1]);
        to.current(TRANSPORT, transport, [VBEI, VBCI, DELAYED]);
        let change = Dual::<L, 4>::input(delayed, 2) + Dual::input(rate, 3) * L::splat(3.0) - among(arriving, [0, 1]);
        to.current(DELAY_EQUATION, change * scale, [VBEI, VBCI, DELAYED, RATE]);
        to.charge(DELAY_EQUATION, own(RATE) * td, [RATE]);
        to.current(RATE_EQUATION, -own(RATE) * scale, [RATE]);
        to.charge(RATE_EQUATION, own(DELAYED) * (td / 3.0), [DELAYED]);
    } else {
        to.current(TRANSPORT, arriving - leaving, [VBEI, VBCI]);
    }
    to.current(IBE, i_be, [VBEI]);
    to.current(IBEX, i_bex, [VBEX]);
    to.current(IBC, i_bc, [VBEI, VBCI]);
    to.current(IBEP, i_bep, [VBEP]);
    to.current(ICCP, i_ccp, [VBCI, VBEP, VBCP]);
    to.current(IBCP, i_bcp, [VBCP]);
    to.current(IRCI, i_rci, [VRCI, VBCI, VBCX]);
    to.current(IRBI, i_rbi, [VBEI, VBCI, VRBI]);
    to.current(IRBP, i_rbp, [VBCI, VBEP, VRBP]);
}

/// `V` and `B` are 9 and 11, or 11 and 13 if the transport current is delayed.
impl<const V: usize, const B: usize> Model<V, B, 4> for Transistor {
    type Params<L: Lane> = Params<L>;
    const LIMITED: usize = 6;
    const COST: f64 = 400.0;
    const INTERNALS: &'static [&'static str] = &[
        "ic", "ib", "ie", "is", "vbe", "vbc", "p", "gm", "go", "gpi", "gmu", "gx", "cbe", "cbex", "cbc", "cbcx",
        "cbep", "cbcp", "qbe", "qbc",
    ];
    const CHARGE_ONLY: &'static [usize] = &[QBCX];

    /// Somewhat less than half the shortest e-fold, because currents that are exponentials are multiplied with
    /// charges that are exponentials too. This leaves out one place: where the junction to the
    /// collector is forward by some 0.9 V, the collector is so full of carriers that the
    /// current through it changes between its two limits within `2 vo / Kbci`, microvolts.
    fn bend(&self, p: &Params<f64>) -> f64 {
        0.4 * junction::shortest([
            (true, 1.0 / p.inv_vf),
            (true, 1.0 / p.inv_vr),
            (p.isp > 0.0, 1.0 / p.inv_vp),
            (p.ibei > 0.0, 1.0 / p.inv_vei),
            (p.iben > 0.0, 1.0 / p.inv_ven),
            (p.fixed.ibbe > 0.0, p.limits.v_breakdown),
            (p.ibci > 0.0 || p.ibeip > 0.0, 1.0 / p.inv_vci),
            (p.ibcn > 0.0 || p.ibenp > 0.0, 1.0 / p.inv_vcn),
            (p.ibcip > 0.0, 1.0 / p.inv_vcip),
            (p.ibcnp > 0.0, 1.0 / p.inv_vcnp),
            (p.gamm > 0.0, p.vt),
            (p.fixed.xtf != 0.0 && p.fixed.inv_vtf > 0.0, 1.0 / p.fixed.inv_vtf),
            (p.cje > 0.0 || p.fixed.inv_ver > 0.0, p.be.bend()),
            (p.cjc > 0.0 || p.cjep > 0.0 || p.fixed.inv_vef > 0.0, p.bc.bend()),
            (p.cjcp > 0.0, p.cs.bend()),
        ])
    }

    #[inline(always)]
    fn flows<L: LaneWith<Dual<L, V>>>(
        &self,
        p: &Params<L>,
        v: [Dual<L, V>; V],
        gmin: f64,
        charges: bool,
    ) -> [Flow<L, V>; B] {
        let none = Dual::constant(L::splat(0.0));
        let mut all = [Flow { i: none, q: none }; B];
        self.flows_to(p, &v.map(|v| v.v), gmin, charges, &mut all);
        all
    }

    #[inline(always)]
    fn flows_to<L: LaneWith<Dual<L, V>>>(
        &self,
        p: &Params<L>,
        v: &[L; V],
        gmin: f64,
        charges: bool,
        to: &mut [Flow<L, V>; B],
    ) {
        equations(p, v, gmin, charges, &mut Cold(to));
    }

    fn start<L: Lane>(&self, p: &Params<L>) -> [L; V] {
        p.limits.start()
    }

    #[inline(always)]
    fn limit<L: Lane>(&self, p: &Params<L>, v: [L; V], old: [L; V]) -> [L; V] {
        p.limits.apply(v, old)
    }

    #[inline(always)]
    fn conductances<L: Lane>(&self, p: &Params<L>) -> [L; 4] {
        [p.g_cx, p.g_bx, p.g_e, p.g_s]
    }

    #[inline(always)]
    fn capacitances<L: Lane>(&self, p: &Params<L>) -> [L; 2] {
        [p.fixed.cbeo, p.fixed.cbco]
    }

    fn four_kt<L: Lane>(&self, p: &Params<L>) -> L {
        p.four_kt
    }

    /// The avalanche makes none of its own: neither the model nor ngspice knows it. All others
    /// lie where their currents flow, which ngspice does not get right for each of them.
    fn noise<L: LaneWith<Dual<L, V>>>(&self, p: &Params<L>, v: &[L; V], flows: &[Flow<L, V>; B]) -> Vec<BranchNoise<L>> {
        let zero = L::splat(0.0);
        let white = |branch, white, label| BranchNoise { branch, white, flicker: zero, exponent: L::splat(1.0), label };
        // A resistance that the state of the transistor changes, by the slope over its own voltage.
        let thermal = |branch: usize, input: usize, label| white(branch, flows[branch].i.d[input] * p.four_kt, label);
        let shot = |branch: usize, input: usize, label| {
            junction::noise(branch, &flows[branch], v, input, p.four_kt, label)
        };
        let flickering = |branch: usize, input: usize, label| BranchNoise {
            flicker: p.fixed.flicker * flows[branch].i.v.abs().powf(p.fixed.afn),
            exponent: p.fixed.bfn,
            ..shot(branch, input, label)
        };

        // A base is passed from both ends, and each of the two streams is a noise of its own. Of
        // the current, their difference, nothing may be left: a saturated transistor. Divided
        // are both by the charge of the base, which is also what modulates its resistance.
        let own = |k: usize| Dual::<L, 1>::input(v[k], 0);
        let stream = |input: usize, i: L, inv_v: L| junction::exp(own(input) * inv_v).v * i;
        let streams = stream(VBEI, p.is, p.inv_vf) + stream(VBCI, p.is_reverse, p.inv_vr);
        let charge = flows[IRBI].i.d[VRBI] / p.g_bi;
        let parasitic = stream(VBEP, p.isp * p.fixed.wsp, p.inv_vp)
            + stream(VBCI, p.isp * (L::splat(1.0) - p.fixed.wsp), p.inv_vp)
            + stream(VBCP, p.isp, p.inv_vp);
        let parasitic_charge = flows[IRBP].i.d[VRBP] / p.g_bp;
        let two_q = 2.0 * constants::Q;

        // What crosses the junction to the collector without the share that the avalanche adds.
        let collector = diode(own(VBCI), p.ibci, p.inv_vci) + diode(own(VBCI), p.ibcn, p.inv_vcn);
        vec![
            thermal(IRCI, VRCI, "rci"),
            thermal(IRBI, VRBI, "rbi"),
            thermal(IRBP, VRBP, "rbp"),
            white(TRANSPORT, streams / charge * two_q, "ic"),
            white(ICCP, parasitic / parasitic_charge * two_q, "iccp"),
            flickering(IBE, VBEI, "ib"),
            flickering(IBEX, VBEX, "ibex"),
            flickering(IBEP, VBEP, "ibep"),
            white(IBC, junction_noise(collector.v, collector.d[0], v[VBCI], p.four_kt), "ibc"),
            shot(IBCP, VBCP, "ibcp"),
        ]
    }

    /// The names of ngspice, with what `vbicask.c` puts behind them: `go` has the sign of
    /// the slope, and what the parasitic transistor carries counts as current of the collector.
    fn internals<L: LaneWith<Dual<L, V>>>(
        &self,
        p: &Params<L>,
        v: &[L; V],
        series: &[L; 4],
        flows: &[Flow<L, V>; B],
    ) -> Vec<L> {
        let i = |b: usize| flows[b].i.v;
        // The delayed current is an unknown, so the slopes that belong to it are found in the
        // equation that defines it.
        let slope = |input: usize| {
            let direct = flows[TRANSPORT].i.d[input];
            if B > DELAY_EQUATION {
                direct - flows[DELAY_EQUATION].i.d[input] / DELAY_SCALE
            } else {
                direct
            }
        };
        let collector = i(TRANSPORT) - i(ICCP) - i(IBC);
        let base = i(IBE) + i(IBC) + i(IBEX) + i(IBEP) + i(ICCP);
        let mut power = i(TRANSPORT) * (v[VBEI] - v[VBCI]) + i(ICCP) * (v[VBEP] - v[VBCP]);
        for (branch, voltage) in [
            (IBE, VBEI),
            (IBEX, VBEX),
            (IBC, VBCI),
            (IBEP, VBEP),
            (IBCP, VBCP),
            (IRCI, VRCI),
            (IRBI, VRBI),
            (IRBP, VRBP),
        ] {
            power += i(branch) * v[voltage];
        }
        let conductances = Model::<V, B, 4>::conductances(self, p);
        for (g, v) in conductances.into_iter().zip(series) {
            power += g * *v * *v;
        }
        vec![
            collector * self.polarity,
            base * self.polarity,
            (i(IBE) + i(IBEX) + i(TRANSPORT)) * -self.polarity,
            (i(ICCP) - i(IBCP)) * self.polarity,
            v[VBEI],
            v[VBCI],
            power.abs(),
            slope(VBEI),
            slope(VBCI),
            flows[IBE].i.d[VBEI],
            flows[IBC].i.d[VBCI],
            flows[IRBI].i.d[VRBI],
            flows[IBE].q.d[VBEI],
            flows[IBEX].q.d[VBEX],
            flows[IBC].q.d[VBCI],
            flows[QBCX].q.d[VBCX],
            flows[IBEP].q.d[VBEP],
            flows[IBCP].q.d[VBCP],
            flows[IBE].q.v,
            flows[IBC].q.v,
        ]
    }
}

/// The most that the rise may move in one iteration, kelvins. A current grows e-fold in 6.9 K at
/// room temperature, so this is a factor of 77, about what the limiting of a junction lets pass.
const LEAP: f64 = 30.0;

/// The least thermal capacitance, joules per kelvin, as in ngspice's `vbicsetup.c`: no device has
/// none, and a card that gives none would have a temperature without a history.
const LEAST_THERMAL_CAPACITANCE: f64 = 1e-12;

/// Electronvolts: below this no energy of a card makes a current steep. The power that heats
/// the transistor then bends with the voltages and with the powers of the temperature.
const LEAST_ENERGY: f64 = 0.1;

parameters! {
    /// A transistor that heats itself: what `Params` is made of at every temperature.
    Hot {
        nominal: Tempered<L>,
        laws: Laws<L>,
        fixed: Fixed<L>,
        limits: Limits<L>,
        /// The temperature of the surroundings, kelvins, and the least and the largest rise.
        ambient: L,
        least: L,
        most: L,
        /// Watts per kelvin and joules per kelvin of all units together.
        g_th: L,
        c_th: L,
        /// See `Model::bend`.
        bend: L,
        bend_of_rise: L,
    }
}

impl<L: Lane> Hot<L> {
    /// The transistor at a rise, with the slopes with respect to it.
    #[inline(always)]
    fn at(&self, rise: L) -> Params<Tracked<L, 1>> {
        let t = Dual::<L, 1>::input(rise, 0) + self.ambient;
        let now = at_temperature(&self.nominal, &self.laws, t).map(Tracked);
        let same = Tracked::constant;
        Params::new(&now, &self.laws.map(same), self.fixed.map(same), self.limits.map(same), Tracked(t))
    }
}

/// A transistor that heats itself, around the equations of one that does not: `N` controlling
/// voltages and `M` branches. They are run with parameters that carry their slopes with respect
/// to the temperature. Beside them there are the rise, the four constant resistances, which
/// change with the temperature, and the branch that carries the heat.
struct HotTransistor<const N: usize, const M: usize>(Transistor);

impl<const N: usize, const M: usize> HotTransistor<N, M> {
    /// The controlling voltages of the transistor inside.
    #[inline(always)]
    fn inner<L: Lane, const V: usize>(v: &[L; V]) -> [L; N] {
        std::array::from_fn(|k| v[among_hot(k)])
    }

    /// The flows of the transistor inside. What they have as slopes with respect to the
    /// temperature is not there: noise and outputs do not ask for it.
    fn inner_flows<L: Lane, const V: usize, const B: usize>(flows: &[Flow<L, V>; B]) -> [Flow<Tracked<L, 1>, N>; M] {
        let of = |x: &Dual<L, V>| Dual {
            v: Tracked::constant(x.v),
            d: std::array::from_fn(|k| Tracked::constant(x.d[among_hot(k)])),
        };
        std::array::from_fn(|b| Flow { i: of(&flows[b].i), q: of(&flows[b].q) })
    }
}

/// `V` is `N + 5` and `B` is `M + 5`.
impl<const N: usize, const M: usize, const V: usize, const B: usize> Model<V, B, 0> for HotTransistor<N, M> {
    type Params<L: Lane> = Hot<L>;
    const LIMITED: usize = 7;
    const COST: f64 = 950.0;
    const INTERNALS: &'static [&'static str] = <Transistor as Model<N, M, 4>>::INTERNALS;
    const CHARGE_ONLY: &'static [usize] = &[QBCX];
    const RISE: Option<(usize, usize)> = Some((RISE, B - 1));

    fn bend(&self, p: &Hot<f64>) -> f64 {
        p.bend
    }
    fn bend_of_rise(&self, p: &Hot<f64>) -> f64 {
        p.bend_of_rise
    }

    #[inline(always)]
    fn flows<L: LaneWith<Dual<L, V>>>(&self, p: &Hot<L>, v: [Dual<L, V>; V], gmin: f64, charges: bool) -> [Flow<L, V>; B] {
        let none = Dual::constant(L::splat(0.0));
        let mut all = [Flow { i: none, q: none }; B];
        self.flows_to(p, &v.map(|v| v.v), gmin, charges, &mut all);
        all
    }

    #[inline(always)]
    fn flows_to<L: LaneWith<Dual<L, V>>>(
        &self,
        p: &Hot<L>,
        values: &[L; V],
        gmin: f64,
        charges: bool,
        all: &mut [Flow<L, V>; B],
    ) {
        let now = p.at(values[RISE]);
        let inner = Self::inner(values).map(Tracked::constant);
        equations(&now, &inner, gmin, charges, &mut Warm(all));
        let conductances = Model::<N, M, 4>::conductances(&self.0, &now);
        for (k, g) in conductances.into_iter().enumerate() {
            let across = values[N + 1 + k];
            let i = &mut all[M + k].i;
            i.v = across * g.0.v;
            i.d[RISE] = across * g.0.d[0];
            i.d[N + 1 + k] = g.0.v;
        }

        // The power of every branch that carries a current: what flows, times the voltage.
        let rise = Dual::<L, V>::input(values[RISE], RISE);
        let mut heat = rise * p.g_th;
        let mut takes = |branch: usize, needs: &[usize], plus: usize, minus: Option<usize>| {
            let i = &all[branch].i;
            let across = minus.map_or(values[plus], |minus| values[plus] - values[minus]);
            heat.v -= i.v * across;
            heat.d[RISE] -= i.d[RISE] * across;
            for &k in needs {
                heat.d[among_hot(k)] -= i.d[among_hot(k)] * across;
            }
            heat.d[plus] -= i.v;
            if let Some(minus) = minus {
                heat.d[minus] += i.v;
            }
        };
        for (branch, voltage) in [
            (IBE, VBEI),
            (IBEX, VBEX),
            (IBC, VBCI),
            (IBEP, VBEP),
            (IBCP, VBCP),
            (IRCI, among_hot(VRCI)),
            (IRBI, among_hot(VRBI)),
            (IRBP, among_hot(VRBP)),
        ] {
            takes(branch, NEEDS[branch], voltage, None);
        }
        for k in 0..4 {
            takes(M + k, &[N + k], N + 1 + k, None);
        }
        let transport = if N > DELAYED { &[VBEI, VBCI, DELAYED] } else { NEEDS[TRANSPORT] };
        takes(TRANSPORT, transport, VBEI, Some(VBCI));
        takes(ICCP, NEEDS[ICCP], VBEP, Some(VBCP));
        all[B - 1] = Flow { i: heat, q: rise * p.c_th };
    }

    fn start<L: Lane>(&self, p: &Hot<L>) -> [L; V] {
        p.limits.start()
    }

    #[inline(always)]
    fn limit<L: Lane>(&self, p: &Hot<L>, v: [L; V], old: [L; V]) -> [L; V] {
        let mut v = p.limits.apply(v, old);
        v[RISE] = v[RISE].max(old[RISE] - LEAP).min(old[RISE] + LEAP);
        Model::<V, B, 0>::hold(self, p, v)
    }

    #[inline(always)]
    fn hold<L: Lane>(&self, p: &Hot<L>, mut v: [L; V]) -> [L; V] {
        v[RISE] = v[RISE].max(p.least).min(p.most);
        v
    }

    fn held(&self, p: &Hot<Lanes>, lane: usize, asked: f64, used: f64) -> Option<AtEnd> {
        let of = |x: Lanes| x.get(lane);
        let (ambient, least, most) = (of(p.ambient), of(p.least), of(p.most));
        let end = if asked.max(used) >= most {
            most
        } else if asked.min(used) <= least {
            least
        } else {
            return None;
        };
        // To a tenth of a kelvin, which no range of a model is known to.
        let celsius = |rise: f64| ((ambient + rise - CELSIUS) * 10.0).round() / 10.0;
        let how = format!(
            "is held at {} \u{b0}C, the end of the range of its model ({} \u{b0}C to {} \u{b0}C): the transistor runs away \
             thermally, or its thermal resistance or the source on its thermal node asks for more",
            celsius(end),
            celsius(least),
            celsius(most)
        );
        Some(AtEnd { how, by_itself: end == most })
    }

    fn conductances<L: Lane>(&self, _: &Hot<L>) -> [L; 0] {
        []
    }

    #[inline(always)]
    fn capacitances<L: Lane>(&self, p: &Hot<L>) -> [L; 2] {
        [p.fixed.cbeo, p.fixed.cbco]
    }

    /// That of the surroundings. No resistance is left outside of `noise` that would use it.
    fn four_kt<L: Lane>(&self, p: &Hot<L>) -> L {
        p.ambient * (4.0 * constants::K)
    }

    /// All of it at the temperature of the device. The thermal resistance makes none: neither
    /// the model nor ngspice knows one.
    fn noise<L: LaneWith<Dual<L, V>>>(&self, p: &Hot<L>, v: &[L; V], flows: &[Flow<L, V>; B]) -> Vec<BranchNoise<L>> {
        let now = p.at(v[RISE]);
        let conductances = Model::<N, M, 4>::conductances(&self.0, &now);
        let resistances = conductances.into_iter().zip(["rcx", "rbx", "re", "rs"]).enumerate();
        let series = resistances.map(|(k, (g, label))| BranchNoise {
            branch: M + k,
            white: (g * now.four_kt).0.v,
            flicker: L::splat(0.0),
            exponent: L::splat(1.0),
            label,
        });
        let inner = Self::inner(v).map(Tracked::constant);
        let of = Model::<N, M, 4>::noise(&self.0, &now, &inner, &Self::inner_flows(flows)).into_iter().map(|n| BranchNoise {
            branch: n.branch,
            white: n.white.0.v,
            flicker: n.flicker.0.v,
            exponent: n.exponent.0.v,
            label: n.label,
        });
        series.chain(of).collect()
    }

    fn internals<L: LaneWith<Dual<L, V>>>(&self, p: &Hot<L>, v: &[L; V], _: &[L; 0], flows: &[Flow<L, V>; B]) -> Vec<L> {
        let inner = Self::inner(v).map(Tracked::constant);
        let series = std::array::from_fn(|k| Tracked::constant(v[N + 1 + k]));
        let all = Model::<N, M, 4>::internals(&self.0, &p.at(v[RISE]), &inner, &series, &Self::inner_flows(flows));
        all.into_iter().map(|x| x.0.v).collect()
    }
}
