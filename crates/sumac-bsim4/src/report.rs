//! What can be said about a single transistor at an operating point: its
//! internal values and its noise. Not used while solving, so evaluated one
//! transistor at a time.
//!
//! This file is part of the translation of the BSIM4 code of the UC Berkeley
//! BSIM Research Group; see `LICENSE-BSIM4` for the copyright notice and terms.

use crate::batch::{evaluate, Batch, State, MAX_LOCAL};
use crate::card::Card;
use crate::equations::{gate_conductance, noise_charge, Gdb, Real};
use crate::setup::{gate_area, Channel, Drawn, Edges, BOLTZMANN, CHARGE, EPSSI};
use sumac_device::{junction_noise, EvalCx, NoiseSource};
use sumac_num::math::{ln, max};
use sumac_num::Lane;

/// Names of internal values, the ones ngspice uses. Like there,
///
/// * currents, conductances, capacitances and charges include the multiplier,
/// * `id`, `gm`, `gds`, `gmbs`, the 16 capacitances and `qg` to `qs` describe the
///   intrinsic device with drain and source exchanged if `vds` is negative, so
///   that `id` is never negative,
/// * voltages have the sign they would have in an NMOS and refer to the inner
///   source.
pub(crate) const NAMES: &[&str] = &[
    "id", "gm", "gds", "gmbs", "ibd", "ibs", "gbd", "gbs", "isub", "igidl", "igisl", "vth", "vdsat", "vgs", "vds",
    "vbs", "cgg", "cgd", "cgs", "cgb", "cdg", "cdd", "cds", "cdb", "csg", "csd", "css", "csb", "cbg", "cbd", "cbs",
    "cbb", "capbd", "capbs", "qg", "qb", "qd", "qs", "gcrg", "vgsteff", "vdseff", "cgdo", "cgso", "cgbo", "weff",
    "leff",
];

/// Parameters that only noise needs, for one distinct channel.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NoiseParameters {
    /// Four times Boltzmann's constant times absolute temperature.
    four_kt: f64,
    noia: f64,
    noib: f64,
    noic: f64,
    em: f64,
    ef: f64,
    /// Channel length for flicker noise.
    leff: f64,
    tnoia: f64,
    tnoib: f64,
    rnoia: f64,
    rnoib: f64,
    /// With `tnoimod = 0`: `ntnoi`, and the gate area for capacitance, all fingers.
    from_charge: Option<(f64, f64)>,
}

impl NoiseParameters {
    pub fn new(card: &Card, drawn: &Drawn, channel: &Channel<f64>) -> NoiseParameters {
        let p = &card.p;
        NoiseParameters {
            four_kt: 4.0 * BOLTZMANN * drawn.temp,
            noia: p.noia,
            noib: p.noib,
            noic: p.noic,
            em: p.em,
            ef: p.ef,
            leff: channel.leff - 2.0 * p.lintnoi,
            tnoia: p.tnoia,
            tnoib: p.tnoib,
            rnoia: p.rnoia,
            rnoib: p.rnoib,
            from_charge: card.options.charge_noise.then(|| (p.ntnoi, gate_area(card, drawn))),
        }
    }
}

/// One transistor taken out of its block.
struct Single {
    c: Channel<f64>,
    e: Edges<f64>,
    m: f64,
    v: [f64; MAX_LOCAL],
    state: State<f64>,
}

impl Single {
    fn new<L: Real>(batch: &Batch<L>, x: &[f64], instance: usize) -> Single {
        let (block, lane) = (&batch.blocks[instance / L::W], instance % L::W);
        let c = batch.channels[block.channel as usize].map(|v| v.get(lane));
        let e = batch.edges[block.edges as usize].map(|v| v.get(lane));
        let n = batch.topology.n_local;
        let mut nodes = [0.0; MAX_LOCAL];
        for (v, &u) in nodes.iter_mut().zip(&batch.topology.index[instance * n..][..n]) {
            *v = x[u as usize] * c.sign;
        }
        let between = |p: usize, q: usize| nodes[p] - nodes[q];
        let v = std::array::from_fn(|k| if k < n { between(k, batch.nodes.si) } else { 0.0 });
        let state = evaluate(&c, &e, batch.shape, &batch.nodes, &v, between, true);
        Single { c, e, m: block.multiplier.get(lane), v, state }
    }

    /// Current of the drain and of the source junction, without `gmin`.
    fn junction_currents(&self) -> [f64; 2] {
        self.state.junction.map(|j| j.v * self.m)
    }
}

pub(crate) fn internals<L: Real>(batch: &Batch<L>, cx: &EvalCx<'_>, instance: usize, out: &mut [f64]) {
    let one = Single::new(batch, cx.x, instance);
    let Single { c, m, v, state, .. } = &one;
    let (m, n, core) = (*m, &batch.nodes, &state.core);
    let fingers = m * c.nf;
    let [i_d, i_s] = one.junction_currents();
    let [v_d, v_s] = [v[n.db] - v[n.di], v[n.sb] - v[n.si]];
    let gmin = cx.gmin * m;
    let [acting_drain, acting_source] = state.leakage;
    let (gidl, gisl) = if state.forward { (acting_drain, acting_source) } else { (acting_source, acting_drain) };
    let by_node = |q: Gdb<f64>| {
        let [g, d, b] = q.d;
        [g * m, d * m, -(g + d + b) * m, b * m]
    };
    let q = &state.charges;
    let [cg, cd, cs, cb] = [q.gate, q.drain, q.source, q.body].map(by_node);
    let gate = if batch.shape.gate_network { gate_conductance(c, core).v * fingers } else { 0.0 };

    let mut values = Vec::with_capacity(NAMES.len());
    values.extend([core.id.v * fingers, core.id.d[0] * fingers, core.id.d[1] * fingers, core.id.d[2] * fingers]);
    values.extend([i_d + gmin * v_d, i_s + gmin * v_s]);
    values.extend(state.junction.map(|j| j.d[0] * m + gmin));
    values.extend([core.isub.v * fingers, gidl.v * fingers, gisl.v * fingers]);
    values.extend([core.vth, core.vdsat, v[n.gi], v[n.di], v[n.bi]]);
    for row in [cg, cd, cs, cb] {
        values.extend(row);
    }
    values.extend(state.junction_charge.map(|q| q.d[0] * m));
    values.extend([q.gate.v * m, q.body.v * m, q.drain.v * m, q.source.v * m]);
    values.extend([gate, core.vgsteff, core.vdseff]);
    values.extend(state.overlap.map(|q| q.d[0] * m));
    values.extend([c.cgbo * m, c.weff, c.leff]);
    out.copy_from_slice(&values);
}

pub(crate) fn noise<L: Real>(batch: &Batch<L>, cx: &EvalCx<'_>, instance: usize, out: &mut Vec<NoiseSource>) {
    let one = Single::new(batch, cx.x, instance);
    let p = &batch.noise[batch.channel_of[instance] as usize];
    let (n, shape, m) = (&batch.nodes, batch.shape, one.m);
    let mut add = |from: usize, to: usize, white: f64, flicker: f64, exponent: f64, label| {
        // Between coinciding nodes nothing would be left of it.
        if from != to {
            out.push(NoiseSource { from: from as u8, to: to as u8, white, flicker, exponent, label });
        }
    };

    let Single { c, e, state, .. } = &one;
    let core = &state.core;
    let r = &e.resistors;
    let (mut gd, mut gs) =
        if shape.external_rds { (state.external[0].v, state.external[1].v) } else { (r.drain, r.source) };

    if let Some((ntnoi, area)) = p.from_charge {
        // (10.9) of the manual: the noise of the channel, in series with the resistance that
        // is part of its current. With `rdsmod = 1` that one lies outside and has a noise of
        // its own.
        let charge = area * noise_charge(c, core, one.v[n.di].abs());
        let channel = ntnoi / (core.rds / c.nf + c.leff * c.leff / (core.ueff * charge));
        add(n.di, n.si, p.four_kt * m * channel, 0.0, 1.0, "id");
    } else {
        let [gm, gds, gmbs] = core.id.d.map(|g| g * c.nf);
        let vds_per_ids = if core.ids.v == 0.0 { 0.0 } else { 1.0 / (core.ids.v * c.nf) };
        // Channel thermal noise, equations 9.2.3 to 9.2.6 of the manual of BSIM4.3.0. The part
        // `theta` of it is a noise voltage in series with the source, for the noise that a channel
        // induces in the gate. At the drain both together are `4 k T vds_per_ids whole^2`,
        // whatever `theta` is.
        let saturation = (core.vgsteff / core.esat_l).sq();
        let beta = p.rnoia * (1.0 + saturation * p.tnoia * c.leff);
        let theta = p.rnoib * (1.0 + saturation * p.tnoib * c.leff);
        let (whole, slopes) = (beta * (gm + gmbs) + gds, gm + gmbs + gds);
        // So that something is left for the channel. The first two limits are those of version 4.6;
        // the third is tighter only if a slope is negative.
        let theta = theta.min(0.9).min(0.9 * beta).min(0.9 * (whole / slopes).abs());
        // Below threshold the noise in the gate goes away with the charge of the channel. The
        // voltage alone would grow without end, and it shakes the overlap and the junction, too: a
        // transistor that is off would be the loudest of all. ngspice stops it at 1 nS a finger.
        let theta = theta * (core.vgsteff / (2.0 * c.vtm)).min(1.0);
        // Nor is there any of it without a voltage along the channel. That is a resistor in
        // equilibrium then, and by the equations of the model its gate has no loss that could make a
        // noise. A voltage in series with one end alone would shake the gate and the body from there,
        // the more the longer the channel, and it would matter which end is called the source.
        let theta = theta * (one.v[n.di].abs() / core.vdsat).min(1.0);
        let from_source = theta * theta * vds_per_ids;
        let channel = whole * whole * vds_per_ids - from_source * slopes * slopes;
        add(n.di, n.si, p.four_kt * m * channel, 0.0, 1.0, "id");
        let acting = if state.forward { &mut gs } else { &mut gd };
        // The channel's share is a noise voltage in series with the resistance, so it adds to the
        // noise current. The code of version 4.5 divides by this, against its own manual.
        *acting *= 1.0 + from_source * *acting;
    }
    add(n.d, n.di, p.four_kt * m * gd, 0.0, 1.0, "rd");
    add(n.s, n.si, p.four_kt * m * gs, 0.0, 1.0, "rs");

    add(n.di, n.si, 0.0, m * flicker(p, c, state, one.v[n.di].abs()), p.ef, "1overf");

    if shape.gate_network {
        add(n.g, n.gm, p.four_kt * m * r.gate, 0.0, 1.0, "rg");
    }
    if shape.body_network {
        for (a, b, g, label) in [
            (n.bi, n.sb, r.body_ps, "rbps"),
            (n.bi, n.db, r.body_pd, "rbpd"),
            (n.bi, n.b, r.body_pb, "rbpb"),
            (n.b, n.sb, r.body_sb, "rbsb"),
            (n.b, n.db, r.body_db, "rbdb"),
        ] {
            add(a, b, p.four_kt * m * g, 0.0, 1.0, label);
        }
    }

    // Shot noise of the junctions, which the reference leaves out.
    let v = &one.v;
    for (k, body, inner, label) in [(0, n.db, n.di, "ibd"), (1, n.sb, n.si, "ibs")] {
        let slope = state.junction[k].d[0] * m;
        let white = junction_noise(one.junction_currents()[k], slope, v[body] - v[inner], p.four_kt);
        add(body, inner, white, 0.0, 1.0, label);
    }
}

/// Numerator of the flicker noise density, which falls with frequency to the
/// power `ef`: charge carriers trapped in the oxide change both the number of
/// carriers in the channel and their mobility.
fn flicker(p: &NoiseParameters, c: &Channel<f64>, state: &State<f64>, vds: f64) -> f64 {
    const TINY: f64 = 1e-38;
    let core = &state.core;
    let kt = 0.25 * p.four_kt;
    let id = (core.id.v * c.nf).abs();
    let esat = 2.0 * c.vsat / core.ueff;
    // Length of the pinched-off region.
    let pinched = if p.em <= 0.0 {
        0.0
    } else {
        max(c.litl * ln((((vds - core.vdseff) / c.litl + p.em) / esat).max(TINY)), 0.0)
    };
    let l2 = p.leff * p.leff;
    let n_star = c.vtm / 1.60219e-19 * (c.coxe + EPSSI / core.xdep + c.cit);
    // Carriers per area at the source and at the drain end, where there are never more. With
    // no voltage along the channel `vdseff` can be a rounding error below zero.
    let n0 = c.coxe * core.vgsteff / CHARGE;
    let nl = (n0 * (1.0 - core.abulk / (core.vgsteff + 2.0 * c.vtm) * core.vdseff)).min(n0);
    let traps = p.noia * ln(((n0 + n_star) / (nl + n_star)).max(TINY))
        + p.noib * (n0 - nl)
        + p.noic * 0.5 * (n0 * n0 - nl * nl);
    let strong = CHARGE * CHARGE * kt * id * core.ueff / (1e10 * core.abulk_unbiased * c.coxe * l2) * traps
        + kt * id * id / (1e10 * l2 * c.weff * c.nf) * pinched * (p.noia + p.noib * nl + p.noic * nl * nl)
            / (nl + n_star).sq();
    let weak = p.noia * kt / (c.weff * c.nf * c.leff * 1e10 * n_star * n_star) * id * id;
    if strong + weak > 0.0 {
        strong * weak / (strong + weak)
    } else {
        0.0
    }
}
