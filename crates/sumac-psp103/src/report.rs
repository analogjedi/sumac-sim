//! The operating-point quantities of one transistor that `.save @n1[...]` asks for.
//! A transient analysis may want them at each point, so a whole block is evaluated at once,
//! and of it only what the names need.
//!
//! This file is part of the translation of PSP 103.8.2 and JUNCAP 200.6.2; see
//! `LICENSE-PSP103` for the copyright notice and terms of NXP Semiconductors,
//! Delft University of Technology, and CEA.

use crate::batch::{junction, AtZero, Nodes};
use crate::equations::{evaluate_mos_and_look, evaluate_noise_point, NoiseEval};
use crate::juncap::{eval_juncap, JuncapSide};
use crate::macros::{Real, QELE};
use crate::scaling::{ScaledParams, Shape};
use sumac_num::Dual;
use std::cell::LazyCell;
use std::f64::consts::PI;
use std::ops::Deref;

/// The names, with the meaning that the block `OPinfo` of `PSP103_module.include:1961-2290`
/// gives them:
///
/// * currents, conductances, capacitances and noise densities include `mult` and `m`, and
///   resistances are divided by them,
/// * all is in the polarity of an n-channel transistor,
/// * with a negative `vds` source and drain change places: `vds` is never negative, `vgs`,
///   `vsb`, `ijs`, `cjs`, `cgsol` and so on belong to the terminal that acts as the source,
/// * `cgg` to `cbb` are those of the channel with the inner fringes. The overlaps and the outer
///   fringes are in `cgsol` and `cgdol`, those of the gate to the body in neither.
///
/// `gjs` and `gjd` of a p-channel transistor are negative there, and so here. ngspice 47 does not
/// divide `rout` and `rg` by `m`, although the source asks for it. We do.
///
/// Three names are our own: `id` is `ide`, `gmbs` is `gmb`, and `cgtot` is the whole capacitance
/// of the gate, as `.ac` shows it at low frequencies.
///
/// Left out are `sidedge`, for which the source gives the root of what the name says, the
/// constants of the junctions (`cjosbot`, `vbisbot`, `idsatsbot` and the like), and the
/// parameters after scaling (`lp_...`).
pub(crate) const NAMES: &[&str] = &[
    "id", "ctype", "sdint", "ise", "ige", "ide", "ibe", "ids", "idb", "isb", "igs", "igd", "igb", "idedge", "igcs",
    "igcd", "iavl", "igisl", "igidl", "ijs", "ijsbot", "ijsgat", "ijssti", "ijd", "ijdbot", "ijdgat", "ijdsti", "vds",
    "vgs", "vsb", "vto", "vts", "vth", "vgt", "vdss", "vsat", "gm", "gmb", "gmbs", "gds", "gjs", "gjd", "cdd", "cdg",
    "cds", "cdb", "cgd", "cgg", "cgs", "cgb", "csd", "csg", "css", "csb", "cbd", "cbg", "cbs", "cbb", "cgsol", "cgdol",
    "cgtot", "cjs", "cjsbot", "cjsgat", "cjssti", "cjd", "cjdbot", "cjdgat", "cjdsti", "weff", "leff", "u", "rout",
    "vearly", "beff", "fug", "rg", "sfl", "sqrtsff", "sqrtsfw", "sid", "sig", "cigid", "fknee", "sigs", "sigd",
    "siavl", "ssi", "sdi", "sfledge", "tk",
];

/// The current, conductance and capacitance of a junction, and the current and capacitance of its
/// bottom, gate edge and STI edge, which cost three more evaluations of it.
struct Junction<W, P> {
    whole: W,
    parts: P,
}

/// Each value is worked out when a name first asks for it.
fn junction_of<'a, L: Real>(
    there: bool,
    side: &'a JuncapSide<L>,
    at_zero: &'a AtZero<L>,
    v: L,
    scale: L,
) -> Junction<impl Deref<Target = [L; 3]> + 'a, impl Deref<Target = [[L; 2]; 3]> + 'a> {
    let zero = L::splat(0.0);
    let v = Dual::<L, 1>::input(v, 0);
    let whole = LazyCell::new(move || {
        if !there {
            return [zero; 3];
        }
        let (i, q) = junction(side, at_zero, v, true);
        [i.v * scale, i.d[0] * scale, q.d[0] * scale]
    });
    let parts = LazyCell::new(move || {
        if !there {
            return [[zero; 2]; 3];
        }
        // The quick JUNCAP knows only the sum of the currents, and the source says 0 for the parts.
        let known = if side.express { 0.0 } else { 1.0 };
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|[bot, gat, sti]| {
            let mut one = *side;
            one.bot.weight *= L::splat(bot);
            one.gat.weight *= L::splat(gat);
            one.sti.weight *= L::splat(sti);
            let (i, q) = eval_juncap(&one, v, true);
            [i.v * scale * known, q.d[0] * scale]
        })
    });
    Junction { whole, parts }
}

/// Those of [`NAMES`] that are `asked` for, at the same places of `out`, for a block of
/// transistors. `single` gives the parameters of one lane, and `v` the voltages of the local nodes
/// in the polarity of an n-channel transistor.
#[allow(clippy::too_many_arguments)]
pub(crate) fn internals<'a, L: Real>(
    p: &ScaledParams<L>,
    at_zero: &[AtZero<L>; 2],
    single: impl Fn(usize) -> &'a ScaledParams<f64>,
    shape: Shape,
    n: &Nodes,
    v: &[L],
    asked: &[bool],
    out: &mut [L],
) {
    let zero = L::splat(0.0);
    let between = |a: usize, b: usize| v[a] - v[b];
    let (v_gp, v_di, v_bp) = (between(n.gp, n.si), between(n.di, n.si), between(n.bp, n.si));
    let scale = p.scale_i;

    let mut inside = None;
    let mos = evaluate_mos_and_look(
        p,
        shape,
        Dual::<L, 3>::input(v_gp, 0),
        Dual::<L, 3>::input(v_di, 1),
        Dual::<L, 3>::input(v_bp, 2),
        true,
        |found| inside = Some(found),
    );
    let Some(x) = inside else { return };
    let at_s = junction_of(shape.swjuncap, &p.juncap_s, &at_zero[0], between(n.bs, n.si), scale);
    let at_d = junction_of(shape.swjuncap, &p.juncap_d, &at_zero[1], between(n.bd, n.di), scale);

    // What belongs to the terminal that acts as the source comes first in each pair.
    let forward = v_di.is_ge(zero);
    let in_order = |a: L, b: L| [L::select(forward, a, b), L::select(forward, b, a)];
    let scaled = |a: L, b: L| in_order(a * scale, b * scale);
    let whole = |k: usize| in_order(at_s.whole[k], at_d.whole[k]);
    let parts = |part: usize, k: usize| in_order(at_s.parts[part][k], at_d.parts[part][k]);
    let [igsov, igdov] = scaled(x.igsov.v, x.igdov.v);
    let [igisl, igidl] = scaled(x.igisl.v, x.igidl.v);
    let [ids, idedge, iavl] = [x.ids, x.ids_edge, x.iimpact].map(|i| i.v * scale);
    let [igcs, igcd, igb] = [x.igcs, x.igcd, x.igb].map(|i| i.v * scale);
    let ijs = || whole(0)[0];
    let ijd = || whole(0)[1];
    let ide = || ids + idedge + iavl - igcd - igdov + igidl - ijd();

    let vgs = L::select(forward, v_gp, v_gp - v_di);
    let vds = L::select(forward, v_di, -v_di);
    let vsb = L::select(forward, -v_bp, v_di - v_bp);
    let (vth, vdss) = (mos.vth, x.vdsat);
    let vgt = vgs - vth;

    // Slopes by the gate, by the acting drain, by the acting source and by the body.
    let slopes = |f: Dual<L, 3>| {
        let [g, d, b] = f.d.map(|slope| slope * scale);
        let [d, s] = in_order(d, -(g + d + b));
        [g, d, s, b]
    };
    let [gm, gds, _, gmb] = slopes(Dual::select(forward, mos.i_di, mos.i_si));
    let gds = || gds + whole(1)[1];
    let q_s = -(x.qg + x.qb + x.qd);
    let (q_s, q_d) = (Dual::select(forward, q_s, x.qd), Dual::select(forward, x.qd, q_s));
    let [cgg, by_d, by_s, by_b] = slopes(x.qg);
    let (cgd, cgs, cgb) = (-by_d, -by_s, -by_b);
    let [by_g, cdd, by_s, by_b] = slopes(q_d);
    let (cdg, cds, cdb) = (-by_g, -by_s, -by_b);
    let [by_g, by_d, css, by_b] = slopes(q_s);
    let (csg, csd, csb) = (-by_g, -by_d, -by_b);
    let [by_g, by_d, by_s, cbb] = slopes(x.qb);
    let (cbg, cbd, cbs) = (-by_g, -by_d, -by_s);
    let [cgsol, cgdol] = scaled(x.qfgs.d[0], x.qfgd.d[0]);

    // None of our names is about the noise of the junctions, so it gets no currents of theirs.
    let noise = LazyCell::new(|| -> Vec<NoiseEval> {
        let of = |k| evaluate_noise_point(single(k), shape, v_gp.get(k), v_di.get(k), v_bp.get(k), 0.0, 0.0);
        (0..L::W).map(of).collect()
    });
    let noise = |what: fn(&NoiseEval) -> f64| L::from_fn(|k| what(&noise[k]));
    let sfl = || noise(|n| n.flicker);
    let sid = || noise(|n| n.sid);
    let shot = || in_order(noise(|n| n.shot_igs), noise(|n| n.shot_igd));
    let sig = || {
        let mig = noise(|n| n.mig);
        let on = |k: usize| p.swign.get(k) > 0.0 && mig.get(k) != 1.0e-40;
        let sig1k = L::splat(2.0e3 * PI) * L::from_fn(|k| x.cgeff[usize::from(on(k))].get(k));
        let sig1k = sig1k * sig1k * mig;
        scale * p.nt * sig1k / (L::splat(1.0) + sig1k * mig)
    };
    let per = |a: L, b: L, least: f64| L::from_fn(|k| if b.get(k).abs() < least { 0.0 } else { a.get(k) / b.get(k) });
    let one = L::splat(1.0);

    let mut names = NAMES.iter().zip(asked).zip(out.iter_mut());
    let mut put = |name: &str, value: &dyn Fn() -> L| {
        let ((known, asked), place) = names.next().expect("as many values as names");
        debug_assert_eq!(*known, name);
        if *asked {
            *place = value();
        }
    };
    put("id", &ide);
    put("ctype", &|| p.chnl_type);
    put("sdint", &|| L::select(forward, one, -one));
    put("ise", &|| -ids - idedge - igcs - igsov + igisl - ijs());
    put("ige", &|| igcs + igcd + igsov + igdov + igb);
    put("ide", &ide);
    put("ibe", &|| -iavl - igb - igidl - igisl + ijs() + ijd());
    put("ids", &|| ids);
    put("idb", &|| iavl + igidl - ijd());
    put("isb", &|| igisl - ijs());
    put("igs", &|| igcs + igsov);
    put("igd", &|| igcd + igdov);
    put("igb", &|| igb);
    put("idedge", &|| idedge);
    put("igcs", &|| igcs);
    put("igcd", &|| igcd);
    put("iavl", &|| iavl);
    put("igisl", &|| igisl);
    put("igidl", &|| igidl);
    put("ijs", &ijs);
    put("ijsbot", &|| parts(0, 0)[0]);
    put("ijsgat", &|| parts(1, 0)[0]);
    put("ijssti", &|| parts(2, 0)[0]);
    put("ijd", &ijd);
    put("ijdbot", &|| parts(0, 0)[1]);
    put("ijdgat", &|| parts(1, 0)[1]);
    put("ijdsti", &|| parts(2, 0)[1]);
    put("vds", &|| vds);
    put("vgs", &|| vgs);
    put("vsb", &|| vsb);
    put("vto", &|| x.vto);
    put("vts", &|| x.vts);
    put("vth", &|| vth);
    put("vgt", &|| vgt);
    put("vdss", &|| vdss);
    put("vsat", &|| vds - vdss);
    put("gm", &|| gm);
    put("gmb", &|| gmb);
    put("gmbs", &|| gmb);
    put("gds", &gds);
    put("gjs", &|| whole(1)[0] * p.chnl_type);
    put("gjd", &|| whole(1)[1] * p.chnl_type);
    put("cdd", &|| cdd);
    put("cdg", &|| cdg);
    put("cds", &|| cds);
    put("cdb", &|| cdb);
    put("cgd", &|| cgd);
    put("cgg", &|| cgg);
    put("cgs", &|| cgs);
    put("cgb", &|| cgb);
    put("csd", &|| csd);
    put("csg", &|| csg);
    put("css", &|| css);
    put("csb", &|| csb);
    put("cbd", &|| cbd);
    put("cbg", &|| cbg);
    put("cbs", &|| cbs);
    put("cbb", &|| cbb);
    put("cgsol", &|| cgsol);
    put("cgdol", &|| cgdol);
    put("cgtot", &|| mos.q_gp.d[0] * scale);
    put("cjs", &|| whole(2)[0]);
    put("cjsbot", &|| parts(0, 1)[0]);
    put("cjsgat", &|| parts(1, 1)[0]);
    put("cjssti", &|| parts(2, 1)[0]);
    put("cjd", &|| whole(2)[1]);
    put("cjdbot", &|| parts(0, 1)[1]);
    put("cjdgat", &|| parts(1, 1)[1]);
    put("cjdsti", &|| parts(2, 1)[1]);
    put("weff", &|| p.we);
    put("leff", &|| p.le);
    put("u", &|| per(gm, gds(), 1.0e-18));
    put("rout", &|| per(one, gds(), 1.0e-18));
    put("vearly", &|| per(ide(), gds(), 1.0e-18));
    put("beff", &|| L::select(vgt.abs().is_lt(L::splat(1.0e-12)), zero, ide().abs() * 2.0 / (vgt * vgt)));
    put("fug", &|| per(gm / (2.0 * PI), cgg + cgsol + cgdol, 1.0e-30));
    put("rg", &|| per(one, p.ggate * scale, 1.0e-300));
    put("sfl", &sfl);
    put("sqrtsff", &|| per((sfl() / 1000.0).sqrt(), gm, 1.0e-18));
    put("sqrtsfw", &|| per(sid().sqrt(), gm, 1.0e-18));
    put("sid", &sid);
    put("sig", &sig);
    put("cigid", &|| noise(|n| n.c_igid));
    put("fknee", &|| L::select(sid().is_gt(zero), sfl() / sid(), zero));
    put("sigs", &|| shot()[0]);
    put("sigd", &|| shot()[1]);
    put("siavl", &|| noise(|n| n.siavl));
    put("ssi", &|| ijs().abs() * (2.0 * QELE));
    put("sdi", &|| ijd().abs() * (2.0 * QELE));
    put("sfledge", &|| noise(|n| n.flicker_edge));
    put("tk", &|| p.tkd);
}
