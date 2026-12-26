// Generated from batch.rs by make_values.py: the same without derivatives.
// Like that file, part of the translation of Berkeley BSIM4 code: see LICENSE-BSIM4.
#![allow(dead_code, unused, clippy::all)]
use crate::batch::{Nodes, Shape, MAX_LOCAL};
use crate::setup::{Channel, Edges};
use crate::values_equations::{
    self as equations, breakdown_current, charges, external_conductance, gate_induced_leakage, junction_charge,
    junction_current, overlap_charge, poly_depletion, Bias, Charges, Core, Gdb, Real,
};
use sumac_num::{Dual, Lane, MaskOps};

/// Everything a transistor does at one bias, seen as an NMOS. Pairs are drain
/// first, then source.
pub(crate) struct State<L: Real> {
    /// Whether the drain acts as the drain. If not, `core`, `charges` and
    /// `leakage` have the roles of drain and source exchanged.
    pub forward: L::Mask,
    pub core: Core<L>,
    pub charges: Charges<L>,
    /// Gate-induced leakage from the acting drain and source to the body.
    pub leakage: [Gdb<L>; 2],
    pub junction: [Dual<L, 0>; 2],
    pub junction_charge: [Dual<L, 0>; 2],
    pub overlap: [Dual<L, 0>; 2],
    /// Conductance of the bias-dependent diffusion resistances.
    pub external: [Dual<L, 0>; 2],
}

/// Evaluate at the node voltages `v`, which are relative to the inner source.
/// `between` gives the voltage between two nodes without that detour.
#[inline(always)]
pub(crate) fn evaluate<L: Real>(
    c: &Channel<L>,
    e: &Edges<L>,
    shape: Shape,
    n: &Nodes,
    v: &[L; MAX_LOCAL],
    between: impl Fn(usize, usize) -> L,
    with_charges: bool,
) -> State<L> {
    let zero = L::splat(0.0);
    let (vd, vg, vb) = (v[n.di], v[n.gi], v[n.bi]);
    let forward = vd.is_ge(zero);
    let bias = Bias {
        vgs: L::select(forward, vg, vg - vd),
        vds: L::select(forward, vd, -vd),
        vbs: L::select(forward, vb, vb - vd),
    };
    let core = equations::channel(c, bias, shape.mobility_1);
    let leaks = c.gidl.is_gt(zero).or(c.gisl.is_gt(zero));
    let leakage = L::cond(leaks, || leakage(c, forward, bias, core.vgs_eff), || [Dual::constant(zero); 2]);

    let sides = [(&e.drain, between(n.db, n.di)), (&e.source, between(n.sb, n.si))];
    let junction = sides.map(|(j, v)| {
        let i = junction_current(j, v);
        if shape.breakdown {
            i + breakdown_current(j, v)
        } else {
            i
        }
    });
    let none = Dual::constant(zero);
    let (charges, junction_charge, overlap) = if with_charges {
        (
            charges(c, &core, bias.vds),
            sides.map(|(j, v)| junction_charge(j, v)),
            [
                overlap_charge(v[n.gm] - v[n.di], c.cgdo, c.cgdl, c.ckappad),
                overlap_charge(v[n.gm] - v[n.si], c.cgso, c.cgsl, c.ckappas),
            ],
        )
    } else {
        let q = Dual::constant(zero);
        (Charges { gate: q, drain: q, source: q, body: q }, [none; 2], [none; 2])
    };
    let external = if shape.external_rds {
        [
            external_conductance(c, vg - vd, vb - vd, c.drain_r0, c.drain_rmin, e.resistors.drain),
            external_conductance(c, vg, vb, c.source_r0, c.source_rmin, e.resistors.source),
        ]
    } else {
        [Dual::constant(zero); 2]
    };
    State { forward, core, charges, leakage, junction, junction_charge, overlap, external }
}

/// Gate-induced leakage at both ends of the channel.
#[inline(always)]
fn leakage<L: Real>(c: &Channel<L>, forward: L::Mask, at: Bias<L>, vgs: Dual<L, 0>) -> [Gdb<L>; 2] {
    let vgd = poly_depletion(c, at.vgs - at.vds);
    // Each is a function of the field between gate and diffusion and of the
    // junction bias; put them in terms of Vgs, Vds and Vbs.
    let drain = gate_induced_leakage(c, forward, at.vds - vgs.v, at.vbs - at.vds);
    let source = gate_induced_leakage(c, forward.not(), -at.vds - vgd.v, at.vbs);
    let drain = Dual { v: drain.v, d: std::array::from_fn(|_| L::splat(0.0)) };
    let source = Dual { v: source.v, d: std::array::from_fn(|_| L::splat(0.0)) };
    [drain, source]
}

