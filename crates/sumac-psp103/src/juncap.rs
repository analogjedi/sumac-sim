//! The JUNCAP 200.6.2 source/drain-to-bulk junction model (full and express).
//!
//! Translated from `JUNCAP200_parlist.include`, `JUNCAP200_varlist.include`,
//! `JUNCAP200_InitModel.include` and `JUNCAP200_macrodefs.include`; see
//! `LICENSE-PSP103` for the copyright notice and terms of NXP Semiconductors,
//! Delft University of Technology, and CEA.

use crate::card::ModelParams;
use crate::macros::*;
use sumac_num::{real, Dual, MaskOps};

/// Precomputed constants of one JUNCAP component (bottom, STI-edge, or gate-edge).
#[derive(Clone, Copy, Debug)]
pub struct JuncapComp<T> {
    pub weight: T,
    pub qpref: T,
    pub qpref2: T,
    pub vbiinv: T,
    pub one_minus_p: T,
    pub one_over_one_minus_p: T,
    pub idsat: T,
    pub csrh: T,
    pub ctat: T,
    pub vbi: T,
    pub wdepnulr: T,
    pub vbirinv: T,
    pub p: T,
    pub ftd: T,
    pub btatpart: T,
    pub atat: T,
    pub cbbt: T,
    pub vbir: T,
    pub wdepnulrinv: T,
    pub fbbt: T,
    pub vbr: T,
    pub vbrinv: T,
    pub pbr: T,
    pub fstop: T,
    pub slope: T,
    pub cjo: T,
    pub zflag: T,
}

impl JuncapComp<f64> {
    pub fn gather<L: Real>(from: impl Fn(usize) -> JuncapComp<f64>) -> JuncapComp<L> {
        macro_rules! g {
            ($f:ident) => {
                L::from_fn(|k| from(k).$f)
            };
        }
        JuncapComp {
            weight: g!(weight),
            qpref: g!(qpref),
            qpref2: g!(qpref2),
            vbiinv: g!(vbiinv),
            one_minus_p: g!(one_minus_p),
            one_over_one_minus_p: g!(one_over_one_minus_p),
            idsat: g!(idsat),
            csrh: g!(csrh),
            ctat: g!(ctat),
            vbi: g!(vbi),
            wdepnulr: g!(wdepnulr),
            vbirinv: g!(vbirinv),
            p: g!(p),
            ftd: g!(ftd),
            btatpart: g!(btatpart),
            atat: g!(atat),
            cbbt: g!(cbbt),
            vbir: g!(vbir),
            wdepnulrinv: g!(wdepnulrinv),
            fbbt: g!(fbbt),
            vbr: g!(vbr),
            vbrinv: g!(vbrinv),
            pbr: g!(pbr),
            fstop: g!(fstop),
            slope: g!(slope),
            cjo: g!(cjo),
            zflag: g!(zflag),
        }
    }
}

/// Precomputed constants of one junction (source-bulk or drain-bulk).
#[derive(Clone, Copy, Debug)]
pub struct JuncapSide<T> {
    pub active: T,
    pub express: bool,
    pub ifactor: T,
    pub cfactor: T,
    pub phitr: T,
    pub phitd: T,
    pub phitdinv: T,
    pub perfc: T,
    pub berfc: T,
    pub cerfc: T,
    pub alphaav: T,
    pub vmax: T,
    pub exp_vmax_over_phitd: T,
    pub vbimin: T,
    pub vch: T,
    pub vfmin: T,
    pub vbbtlim: T,
    pub bot: JuncapComp<T>,
    pub sti: JuncapComp<T>,
    pub gat: JuncapComp<T>,
    // JUNCAP-express parameters
    pub isatfor1: T,
    pub mfor1: T,
    pub isatfor2: T,
    pub mfor2: T,
    pub isatrev: T,
    pub mrev: T,
    pub m0flag: T,
    pub xhighf1: T,
    pub expxhf1: T,
    pub xhighf2: T,
    pub expxhf2: T,
    pub xhighr: T,
    pub expxhr: T,
}

impl JuncapSide<f64> {
    pub fn gather<L: Real>(express: bool, from: impl Fn(usize) -> JuncapSide<f64>) -> JuncapSide<L> {
        macro_rules! g {
            ($f:ident) => {
                L::from_fn(|k| from(k).$f)
            };
        }
        JuncapSide {
            active: g!(active),
            express,
            ifactor: g!(ifactor),
            cfactor: g!(cfactor),
            phitr: g!(phitr),
            phitd: g!(phitd),
            phitdinv: g!(phitdinv),
            perfc: g!(perfc),
            berfc: g!(berfc),
            cerfc: g!(cerfc),
            alphaav: g!(alphaav),
            vmax: g!(vmax),
            exp_vmax_over_phitd: g!(exp_vmax_over_phitd),
            vbimin: g!(vbimin),
            vch: g!(vch),
            vfmin: g!(vfmin),
            vbbtlim: g!(vbbtlim),
            bot: JuncapComp::gather(|k| from(k).bot),
            sti: JuncapComp::gather(|k| from(k).sti),
            gat: JuncapComp::gather(|k| from(k).gat),
            isatfor1: g!(isatfor1),
            mfor1: g!(mfor1),
            isatfor2: g!(isatfor2),
            mfor2: g!(mfor2),
            isatrev: g!(isatrev),
            mrev: g!(mrev),
            m0flag: g!(m0flag),
            xhighf1: g!(xhighf1),
            expxhf1: g!(expxhf1),
            xhighf2: g!(xhighf2),
            expxhf2: g!(expxhf2),
            xhighr: g!(xhighr),
            expxhr: g!(expxhr),
        }
    }
}

#[derive(Clone, Copy)]
struct RawComp {
    cjor: f64,
    vbir: f64,
    p: f64,
    phig: f64,
    idsatr: f64,
    csrh: f64,
    xjun: f64, // 1.0 for bottom component
    ctat: f64,
    mefftat: f64,
    cbbt: f64,
    fbbtr: f64,
    stfbbt: f64,
    vbr: f64,
    pbr: f64,
}

#[allow(clippy::too_many_arguments)]
fn init_comp(
    raw: RawComp,
    weight: f64,
    tkr: f64,
    tkd: f64,
    auxt: f64,
    phitrinv: f64,
    phitd: f64,
    phitdinv: f64,
    deltaphigr: f64,
    deltaphigd: f64,
    alphaav: f64,
) -> JuncapComp<f64> {
    let phigr = raw.phig + deltaphigr;
    let phigd = raw.phig + deltaphigd;
    let ftd = real::pow(auxt, 1.5) * real::exp(0.5 * (phigr * phitrinv - phigd * phitdinv));
    let idsat = raw.idsatr * ftd * ftd;
    let ubi = raw.vbir * auxt - 2.0 * phitd * real::ln(ftd);
    let arg = (VBILOW - ubi) * phitdinv;
    let vbi = if arg > 100.0 {
        ubi + phitd * arg
    } else {
        ubi + phitd * real::ln(1.0 + real::exp(arg))
    };
    let vbiinv = 1.0 / vbi;
    let one_minus_p = 1.0 - raw.p;
    let one_over_one_minus_p = 1.0 / one_minus_p;
    let cjo = raw.cjor * real::pow(raw.vbir * vbiinv, raw.p);
    let qpref = cjo * vbi * one_over_one_minus_p;
    let qpref2 = JUNCAP_A * cjo;
    let wdepnulr = raw.xjun * EPSSI / raw.cjor;
    let wdepnulrinv = 1.0 / wdepnulr;
    let vbirinv = 1.0 / raw.vbir;
    let delta_e = max_f64(0.5 * phigd, phitd);
    let atat = delta_e * phitdinv;
    let btatpart =
        (32.0 * raw.mefftat * MELE * QELE * (delta_e * delta_e * delta_e)).sqrt() / (3.0 * HBAR);
    let fbbt = clip_low_f64(raw.fbbtr * (1.0 + raw.stfbbt * (tkd - tkr)), 0.0);
    let fstop = 1.0 / (1.0 - real::pow(alphaav, raw.pbr));
    let vbrinv = 1.0 / raw.vbr;
    let slope = -(fstop * fstop * real::pow(alphaav, raw.pbr - 1.0)) * raw.pbr * vbrinv;
    JuncapComp {
        weight,
        qpref,
        qpref2,
        vbiinv,
        one_minus_p,
        one_over_one_minus_p,
        idsat,
        csrh: raw.csrh,
        ctat: raw.ctat,
        vbi,
        wdepnulr,
        vbirinv,
        p: raw.p,
        ftd,
        btatpart,
        atat,
        cbbt: raw.cbbt,
        vbir: raw.vbir,
        wdepnulrinv,
        fbbt,
        vbr: raw.vbr,
        vbrinv,
        pbr: raw.pbr,
        fstop,
        slope,
        cjo,
        zflag: 1.0,
    }
}

/// Evaluates `juncapcommon` in scalar `f64` for JUNCAP-express 5-point fitting.
fn eval_full_scalar(s: &JuncapSide<f64>, v: f64) -> f64 {
    let ab = s.bot.weight;
    let ls = s.sti.weight;
    let lg = s.gat.weight;
    if ab == 0.0 && ls == 0.0 && lg == 0.0 {
        return 0.0;
    }
    let _vj = hypfunction5_f64(v, s.vfmin, s.vch);
    let (mut idmult, zinv) = if v < s.vmax {
        let zi = expl_f64(0.5 * (v * s.phitdinv));
        (zi * zi, zi)
    } else {
        let idm = (1.0 + (v - s.vmax) * s.phitdinv) * s.exp_vmax_over_phitd;
        (idm, idm.sqrt())
    };
    idmult -= 1.0;
    let z = 1.0 / zinv;
    let two_psistar = if v > 0.0 {
        2.0 * (s.phitd * real::ln(2.0 + z + ((z + 1.0) * (z + 3.0)).sqrt()))
    } else {
        -v + 2.0
            * (s.phitd
                * real::ln(2.0 * zinv + 1.0 + ((1.0 + zinv) * (1.0 + 3.0 * zinv)).sqrt()))
    };
    let vjlim = s.vbimin - two_psistar;
    let vjsrh = hypfunction2_f64(v, vjlim, s.phitd);
    let vbbt = hypfunction2_f64(v, s.vbbtlim, s.phitr);
    let vav = hypfunction2_f64(v, 0.0, EPSAV);

    let comp_i = |c: &JuncapComp<f64>| -> f64 {
        if c.weight == 0.0 {
            return 0.0;
        }
        let id = c.idsat * idmult;
        let (isrh, vbi_minus_vjsrh, wsrh, wdep, asrh) = if c.csrh == 0.0 && c.ctat == 0.0 {
            (0.0, 1.0, 0.0, 0.0, 0.0)
        } else {
            let vm = c.vbi - vjsrh;
            let wsrhstep = 1.0 - (1.0 - two_psistar / vm).sqrt();
            let dwsrh = if c.p == 0.5 {
                0.0
            } else {
                ((wsrhstep * wsrhstep * real::ln(wsrhstep) / (1.0 - wsrhstep)) + wsrhstep)
                    * (1.0 - 2.0 * c.p)
            };
            let ws = wsrhstep + dwsrh;
            let tmp = if c.p == 0.5 { (vm * c.vbirinv).sqrt() } else { real::pow(vm * c.vbirinv, c.p) };
            let wd = c.wdepnulr * tmp;
            let a_srh = c.ftd * ((zinv - 1.0) * wd);
            (c.csrh * (a_srh * ws), vm, ws, wd, a_srh)
        };
        let itat = if c.ctat == 0.0 {
            0.0
        } else {
            let btat = c.btatpart * ((wdep * c.one_minus_p) / vbi_minus_vjsrh);
            let two_a_3b = (JUNCAP_TWOTHIRDS * c.atat) / btat;
            let umax_before = two_a_3b * two_a_3b;
            let umax = (umax_before * umax_before / (umax_before * umax_before + 1.0)).sqrt();
            let sqrtumax = umax.sqrt();
            let umax15 = umax * sqrtumax;
            let pwr = -c.p * c.one_over_one_minus_p;
            let base = 1.0 + btat * umax15;
            let wgamma = if pwr == -1.0 { 1.0 / base } else { real::pow(base, pwr) };
            let wtat = wsrh * wgamma / (wsrh + wgamma);
            let ktat = (0.375 * (btat / sqrtumax)).sqrt();
            let ltat = 2.0 * (two_a_3b * sqrtumax) - umax;
            let mtat = c.atat * two_a_3b * sqrtumax - c.atat * umax + 0.5 * (btat * umax15);
            let xerfc = (ltat - 1.0) * ktat;
            let erfctimes = calcerfcexpmtat_f64(xerfc, mtat, s.perfc, s.berfc, s.cerfc);
            let gammamax = SQRTPI * 0.5 * (c.atat * erfctimes / ktat);
            c.ctat * (asrh * gammamax * wtat)
        };
        let ibbt = if c.cbbt == 0.0 {
            0.0
        } else {
            let arg = (c.vbir - vbbt) * c.vbirinv;
            let tmp = if c.p == 0.5 { arg.sqrt() } else { real::pow(arg, c.p) };
            let fmaxr = c.one_over_one_minus_p * ((c.vbir - vbbt) * c.wdepnulrinv / tmp);
            let etmp = expl_f64(-c.fbbt / fmaxr);
            c.cbbt * (v * fmaxr * fmaxr * etmp)
        };
        let fbreakdown = if c.vbr > VBRMAX {
            1.0
        } else if vav > -s.alphaav * c.vbr {
            let x = vav * c.vbrinv;
            let tmp = if c.pbr == 4.0 { x * x * x * x } else { real::pow(x.abs(), c.pbr) };
            1.0 / (1.0 - tmp)
        } else {
            c.fstop + (vav + s.alphaav * c.vbr) * c.slope
        };
        s.ifactor * (id + isrh + itat + ibbt) * fbreakdown
    };

    ab * comp_i(&s.bot) + ls * comp_i(&s.sti) + lg * comp_i(&s.gat)
}

/// Initializes both source and drain JUNCAP 200.6.2 sides for one transistor.
#[allow(clippy::too_many_arguments)]
pub fn init_juncap_sides(
    m: &ModelParams,
    tka: f64,
    ifactor: f64,
    cfactor: f64,
    ab_s: f64,
    ls_s: f64,
    lg_s: f64,
    ab_d: f64,
    ls_d: f64,
    lg_d: f64,
) -> (JuncapSide<f64>, JuncapSide<f64>) {
    let express = m.swjunexp > 0.5;
    let asym = m.swjunasym != 0;

    let tkr = KELVINCONVERSION + m.trj;
    let tkd = max_f64(tka, KELVINCONVERSION + MINTEMP);
    let auxt = tkd / tkr;
    let kbol_over_qele = KBOL / QELE;
    let phitr = kbol_over_qele * tkr;
    let phitrinv = 1.0 / phitr;
    let phitd = kbol_over_qele * tkd;
    let phitdinv = 1.0 / phitd;

    let deltaphigr = -(7.02e-4 * tkr * tkr) / (1108.0 + tkr);
    let deltaphigd = -(7.02e-4 * tkd * tkd) / (1108.0 + tkd);

    let perfc = SQRTPI * AERFC;
    let berfc = (-5.0 * AERFC + 6.0 - real::pow(perfc, -2.0)) / 3.0;
    let cerfc = 1.0 - AERFC - berfc;
    let alphaav = 1.0 - 1.0 / m.frev;

    let src_raw = [
        RawComp {
            cjor: m.cjorbot,
            vbir: m.vbirbot,
            p: m.pbot,
            phig: m.phigbot,
            idsatr: m.idsatrbot,
            csrh: m.csrhbot,
            xjun: 1.0,
            ctat: m.ctatbot,
            mefftat: m.mefftatbot,
            cbbt: m.cbbtbot,
            fbbtr: m.fbbtrbot,
            stfbbt: m.stfbbtbot,
            vbr: m.vbrbot,
            pbr: m.pbrbot,
        },
        RawComp {
            cjor: m.cjorsti,
            vbir: m.vbirsti,
            p: m.psti,
            phig: m.phigsti,
            idsatr: m.idsatrsti,
            csrh: m.csrhsti,
            xjun: m.xjunsti,
            ctat: m.ctatsti,
            mefftat: m.mefftatsti,
            cbbt: m.cbbtsti,
            fbbtr: m.fbbtrsti,
            stfbbt: m.stfbbtsti,
            vbr: m.vbrsti,
            pbr: m.pbrsti,
        },
        RawComp {
            cjor: m.cjorgat,
            vbir: m.vbirgat,
            p: m.pgat,
            phig: m.phiggat,
            idsatr: m.idsatrgat,
            csrh: m.csrhgat,
            xjun: m.xjungat,
            ctat: m.ctatgat,
            mefftat: m.mefftatgat,
            cbbt: m.cbbtgat,
            fbbtr: m.fbbtrgat,
            stfbbt: m.stfbbtgat,
            vbr: m.vbrgat,
            pbr: m.pbrgat,
        },
    ];

    let drn_raw = if !asym {
        src_raw
    } else {
        [
            RawComp {
                cjor: m.cjorbotd,
                vbir: m.vbirbotd,
                p: m.pbotd,
                phig: m.phigbotd,
                idsatr: m.idsatrbotd,
                csrh: m.csrhbotd,
                xjun: 1.0,
                ctat: m.ctatbotd,
                mefftat: m.mefftatbotd,
                cbbt: m.cbbtbotd,
                fbbtr: m.fbbtrbotd,
                stfbbt: m.stfbbtbotd,
                vbr: m.vbrbotd,
                pbr: m.pbrbotd,
            },
            RawComp {
                cjor: m.cjorstid,
                vbir: m.vbirstid,
                p: m.pstid,
                phig: m.phigstid,
                idsatr: m.idsatrstid,
                csrh: m.csrhstid,
                xjun: m.xjunstid,
                ctat: m.ctatstid,
                mefftat: m.mefftatstid,
                cbbt: m.cbbtstid,
                fbbtr: m.fbbtrstid,
                stfbbt: m.stfbbtstid,
                vbr: m.vbrstid,
                pbr: m.pbrstid,
            },
            RawComp {
                cjor: m.cjorgatd,
                vbir: m.vbirgatd,
                p: m.pgatd,
                phig: m.phiggatd,
                idsatr: m.idsatrgatd,
                csrh: m.csrhgatd,
                xjun: m.xjungatd,
                ctat: m.ctatgatd,
                mefftat: m.mefftatgatd,
                cbbt: m.cbbtgatd,
                fbbtr: m.fbbtrgatd,
                stfbbt: m.stfbbtgatd,
                vbr: m.vbrgatd,
                pbr: m.pbrgatd,
            },
        ]
    };

    let vjunref_d = if asym { m.vjunrefd } else { m.vjunref };
    let fjunq_d = if asym { m.fjunqd } else { m.fjunq };

    let make_side = |raws: [RawComp; 3], ab: f64, ls: f64, lg: f64, vjunref: f64, fjunq: f64| {
        let mut bot = init_comp(
            raws[0], ab, tkr, tkd, auxt, phitrinv, phitd, phitdinv, deltaphigr, deltaphigd, alphaav,
        );
        let mut sti = init_comp(
            raws[1], ls, tkr, tkd, auxt, phitrinv, phitd, phitdinv, deltaphigr, deltaphigd, alphaav,
        );
        let mut gat = init_comp(
            raws[2], lg, tkr, tkd, auxt, phitrinv, phitd, phitdinv, deltaphigr, deltaphigd, alphaav,
        );

        let active = if m.swjuncap > 0 && !(ab == 0.0 && ls == 0.0 && lg == 0.0) { 1.0 } else { 0.0 };

        let (vmax, exp_vmax_over_phitd, vbimin, vch, vfmin, vbbtlim) = if m.swjuncap > 0 {
            let vmax_of = |idsat: f64, w: f64| {
                if idsat * w > 0.0 {
                    phitd * real::ln(m.imax / (idsat * w) + 1.0)
                } else {
                    VMAXLARGE
                }
            };
            let vmax = min_f64(
                min_f64(vmax_of(bot.idsat, ab), vmax_of(sti.idsat, ls)),
                vmax_of(gat.idsat, lg),
            );
            let exp_vmax_over_phitd = expl_f64(vmax * phitdinv);

            let (vbibot2, pbot2, vbibot2r) = if ab == 0.0 {
                (sti.vbi + gat.vbi, 0.9 * min_f64(sti.p, gat.p), sti.vbir + gat.vbir)
            } else {
                (bot.vbi, bot.p, bot.vbir)
            };
            let (vbisti2, psti2, vbisti2r) = if ls == 0.0 {
                (bot.vbi + gat.vbi, 0.9 * min_f64(bot.p, gat.p), bot.vbir + gat.vbir)
            } else {
                (sti.vbi, sti.p, sti.vbir)
            };
            let (vbigat2, pgat2, vbigat2r) = if lg == 0.0 {
                (bot.vbi + sti.vbi, 0.9 * min_f64(bot.p, sti.p), bot.vbir + sti.vbir)
            } else {
                (gat.vbi, gat.p, gat.vbir)
            };
            let vbimin = min_f64(min_f64(vbibot2, vbisti2), vbigat2);
            let vch = vbimin * EPSCH;
            let pmax = max_f64(max_f64(pbot2, psti2), pgat2);
            let vfmin = vbimin * (1.0 - real::pow(JUNCAP_A, -1.0 / pmax));
            let vbbtlim = min_f64(min_f64(vbibot2r, vbisti2r), vbigat2r) - DVBI;
            (vmax, exp_vmax_over_phitd, vbimin, vch, vfmin, vbbtlim)
        } else {
            // Safe dummy values for inactive junctions so branchless SIMD expressions stay finite.
            (VMAXLARGE, KE05INV, 1.0, 0.1, 0.5, 0.95)
        };

        let mut side = JuncapSide {
            active,
            express,
            ifactor,
            cfactor,
            phitr,
            phitd,
            phitdinv,
            perfc,
            berfc,
            cerfc,
            alphaav,
            vmax,
            exp_vmax_over_phitd,
            vbimin,
            vch,
            vfmin,
            vbbtlim,
            bot,
            sti,
            gat,
            isatfor1: 0.0,
            mfor1: 1.0,
            isatfor2: 0.0,
            mfor2: 1.0,
            isatrev: 0.0,
            mrev: 1.0,
            m0flag: 0.0,
            xhighf1: 0.0,
            expxhf1: 1.0,
            xhighf2: 0.0,
            expxhf2: 1.0,
            xhighr: 0.0,
            expxhr: 1.0,
        };

        if m.swjuncap > 0 && express {
            let v1 = -0.4 * vjunref;
            let v2 = -0.65 * vjunref;
            let v3 = -0.8 * vjunref;
            let v4 = 0.1;
            let v5 = 0.2;
            let i1 = eval_full_scalar(&side, v1);
            let i2 = eval_full_scalar(&side, v2);
            let i3 = eval_full_scalar(&side, v3);
            let i4 = eval_full_scalar(&side, v4);
            let i5 = eval_full_scalar(&side, v5);

            let isatfor1 = ab * bot.idsat + ls * sti.idsat + lg * gat.idsat;
            let mfor1 = 1.0;
            let mut isatfor2 = 0.0;
            let mut mfor2 = 1.0;
            let mut isatrev = 0.0;
            let mut mrev = 1.0;
            let mut m0flag = 0.0;

            let i4_cor = i4 - isatfor1 * (real::exp(v4 * phitdinv * mfor1) - 1.0);
            let i5_cor = i5 - isatfor1 * (real::exp(v5 * phitdinv * mfor1) - 1.0);
            if !(ab == 0.0 && ls == 0.0 && lg == 0.0) {
                if i4 > 0.0
                    && i5 > 0.0
                    && ((i4_cor / i4) > RELERR || (i5_cor / i5) > RELERR)
                    && i4_cor > 0.0
                    && i5_cor > 0.0
                    && i5_cor > i4_cor
                {
                    let alphaje = i4_cor / i5_cor;
                    mfor2 = phitd * real::ln(alphaje) / (v4 - v5);
                    isatfor2 = i4_cor / (real::exp(v4 * phitdinv * mfor2) - 1.0);
                }
                let i1_cor = i1
                    - isatfor1 * (real::exp(v1 * phitdinv * mfor1) - 1.0)
                    - isatfor2 * (real::exp(v1 * phitdinv * mfor2) - 1.0);
                let i2_cor = i2
                    - isatfor1 * (real::exp(v2 * phitdinv * mfor1) - 1.0)
                    - isatfor2 * (real::exp(v2 * phitdinv * mfor2) - 1.0);
                let i3_cor = i3
                    - isatfor1 * (real::exp(v3 * phitdinv * mfor1) - 1.0)
                    - isatfor2 * (real::exp(v3 * phitdinv * mfor2) - 1.0);
                if i1 < 0.0
                    && i2 < 0.0
                    && i3 < 0.0
                    && ((i1_cor / i1) > RELERR || (i2_cor / i2) > RELERR || (i3_cor / i3) > RELERR)
                    && i1_cor < 0.0
                    && i2_cor < 0.0
                    && i3_cor < 0.0
                {
                    let alphaje = i1_cor / i2_cor;
                    let m0_rev = -phitd * real::ln(alphaje) / (v1 - v2);
                    let tt0_a = v2 / (v2 - v1);
                    let tt1 = phitd * (alphaje - 1.0) * (real::pow(alphaje, tt0_a) - 1.0);
                    let tt0_b = v1 / (v1 - v2);
                    let tt2 = real::pow(alphaje, tt0_b) * (v2 - v1) + alphaje * v1 - v2;
                    let mcor_rev = tt1 / tt2;
                    mrev = m0_rev + mcor_rev;
                    if (v3 * phitdinv * mrev).abs() < 1.0e-6 {
                        m0flag = 1.0;
                        isatrev = i3_cor * (1.0 / v3 + 0.5 * phitdinv * mrev);
                        mrev = -0.5 * i3_cor * mrev * phitdinv / v3;
                    } else {
                        m0flag = 0.0;
                        isatrev = -i3_cor / (real::exp(-v3 * phitdinv * mrev) - 1.0);
                    }
                }
            }

            let zfrac = fjunq * (ab * bot.cjo + ls * sti.cjo + lg * gat.cjo);
            if ab * bot.cjo <= zfrac {
                bot.zflag = 0.0;
            }
            if ls * sti.cjo <= zfrac {
                sti.zflag = 0.0;
            }
            if lg * gat.cjo <= zfrac {
                gat.zflag = 0.0;
            }

            let (mut xhighf1, mut xhighf2, mut xhighr) = (0.0, 0.0, 0.0);
            if !(ab == 0.0 && ls == 0.0 && lg == 0.0) {
                xhighf1 = real::ln(0.5 * m.imax / (isatfor1 + 1.0e-21));
                xhighf2 = real::ln(0.5 * m.imax / (isatfor2 + 1.0e-21));
                xhighr = real::ln(0.5 * m.imax / (isatrev.abs() + 1.0e-21));
            }
            xhighf1 = min_f64(xhighf1, SE05);
            xhighf2 = min_f64(xhighf2, SE05);
            xhighr = min_f64(xhighr, SE05);

            side.bot = bot;
            side.sti = sti;
            side.gat = gat;
            side.isatfor1 = isatfor1;
            side.mfor1 = mfor1;
            side.isatfor2 = isatfor2;
            side.mfor2 = mfor2;
            side.isatrev = isatrev;
            side.mrev = mrev;
            side.m0flag = m0flag;
            side.xhighf1 = xhighf1;
            side.expxhf1 = real::exp(xhighf1);
            side.xhighf2 = xhighf2;
            side.expxhf2 = real::exp(xhighf2);
            side.xhighr = xhighr;
            side.expxhr = real::exp(xhighr);
        }

        side
    };

    let src = make_side(src_raw, ab_s, ls_s, lg_s, m.vjunref, m.fjunq);
    let drn = make_side(drn_raw, ab_d, ls_d, lg_d, vjunref_d, fjunq_d);
    (src, drn)
}

#[inline(always)]
fn mypower<L: DualLane<N>, const N: usize>(x: Dual<L, N>, power: L) -> Dual<L, N> {
    let half = L::splat(0.5);
    let is_half = power.is_le(half).and(power.is_ge(half));
    L::cond(is_half, || safe_sqrt(x), || pow_pos(x, power))
}

#[inline(always)]
fn mypower2<L: DualLane<N>, const N: usize>(x: Dual<L, N>, power: L) -> Dual<L, N> {
    let neg_one = L::splat(-1.0);
    let is_neg_one = power.is_le(neg_one).and(power.is_ge(neg_one));
    L::cond(is_neg_one, || L::splat(1.0) / x, || pow_pos(x, power))
}

#[inline(always)]
fn mypower3<L: DualLane<N>, const N: usize>(x: Dual<L, N>, power: L) -> Dual<L, N> {
    let four = L::splat(4.0);
    let is_four = power.is_le(four).and(power.is_ge(four));
    L::cond(
        is_four,
        || {
            let x2 = x * x;
            x2 * x2
        },
        || pow_pos(x.abs(), power),
    )
}

/// Evaluates JUNCAP 200.6.2 current `ijun` and charge `qjun` (if `with_charges`)
/// at normalized junction voltage `Vjun` (`-V(SI, BS)` for NMOS, `+V(SI, BS)` for PMOS).
#[inline(always)]
pub fn eval_juncap<L: DualLane<N>, const N: usize>(
    s: &JuncapSide<L>,
    v: Dual<L, N>,
    with_charges: bool,
) -> (Dual<L, N>, Dual<L, N>) {
    let zero = L::splat(0.0);
    let one = L::splat(1.0);
    let active = s.active.is_gt(zero);
    if !L::any(active) {
        return (cf(0.0), cf(0.0));
    }

    if s.express {
        let neg_se05 = L::splat(-SE05);
        let ke05 = L::splat(KE05);
        let tm0_f1 = (v * s.phitdinv) * s.mfor1;
        let tm1_f1 = expll(tm0_f1, neg_se05, ke05, s.xhighf1, s.expxhf1);
        let ijunfor1 = (tm1_f1 - one) * s.isatfor1;

        let tm0_f2 = (v * s.phitdinv) * s.mfor2;
        let tm1_f2 = expll(tm0_f2, neg_se05, ke05, s.xhighf2, s.expxhf2);
        let ijunfor2 = (tm1_f2 - one) * s.isatfor2;

        let m0 = s.m0flag.is_gt(zero);
        let ijunrev = L::cond(
            m0,
            || v * (v * s.mrev + s.isatrev),
            || {
                let tm0_r = (-v * s.phitdinv) * s.mrev;
                let tm1_r = expll(tm0_r, neg_se05, ke05, s.xhighr, s.expxhr);
                -(tm1_r - one) * s.isatrev
            },
        );
        let ijun = Dual::select(active, ijunfor1 + ijunfor2 + ijunrev, cf(0.0));

        let qjun = if with_charges {
            let vjv = hypfunction5(v, s.vfmin, s.vch);
            let comp_q = |comp: &JuncapComp<L>| -> Dual<L, N> {
                let zflag = comp.zflag.is_gt(L::splat(0.5)).and(comp.weight.is_gt(zero));
                L::cond(
                    zflag,
                    || {
                        let tmpv = mypower(one - (vjv * comp.vbiinv), comp.one_minus_p);
                        ((one - tmpv) * comp.qpref + (v - vjv) * comp.qpref2) * comp.weight
                    },
                    || cf(0.0),
                )
            };
            // Note: in `PSP103_module.include:1662-1663, 1778`, `JuncapExpressCharge` omits `CFACTOR`.
            let q = comp_q(&s.bot) + comp_q(&s.sti) + comp_q(&s.gat);
            Dual::select(active, q, cf(0.0))
        } else {
            cf(0.0)
        };
        return (ijun, qjun);
    }

    // Full JUNCAP 200.6.2 (`juncapcommon`)
    let vj = hypfunction5(v, s.vfmin, s.vch);
    let below_vmax = v.v.is_lt(s.vmax);
    let zinv_lo = expl((v * s.phitdinv) * L::splat(0.5));
    let idmult_lo = zinv_lo * zinv_lo;
    let idmult_hi = (((v - s.vmax) * s.phitdinv) + one) * s.exp_vmax_over_phitd;
    let idmult_hi_pos = clip_low(idmult_hi, L::splat(1.0e-30));
    let zinv_hi = safe_sqrt(idmult_hi_pos);

    let zinv = Dual::select(below_vmax, zinv_lo, zinv_hi);
    let idmult = Dual::select(below_vmax, idmult_lo, idmult_hi) - one;
    let z = one / zinv;

    let v_pos = v.v.is_gt(zero);
    // Keep masked-off lanes well inside finite floating-point bounds.
    let z_pos = Dual::select(v_pos, z, cf(1.0));
    let zinv_neg = Dual::select(v_pos, cf(1.0), zinv);
    let two_psistar_pos =
        safe_ln(z_pos + L::splat(2.0) + safe_sqrt((z_pos + one) * (z_pos + L::splat(3.0))))
            * (s.phitd * L::splat(2.0));
    let two_psistar_neg = -v
        + safe_ln(
            zinv_neg * L::splat(2.0)
                + one
                + safe_sqrt((zinv_neg + one) * (zinv_neg * L::splat(3.0) + one)),
        ) * (s.phitd * L::splat(2.0));
    let two_psistar = Dual::select(v_pos, two_psistar_pos, two_psistar_neg);

    let vjlim = c(s.vbimin) - two_psistar;
    let vjsrh = hypfunction2(v, vjlim, s.phitd);
    let vbbt = hypfunction2(v, c(s.vbbtlim), s.phitr);
    let vav = hypfunction2(v, cf(0.0), L::splat(EPSAV));

    let eval_comp = |comp: &JuncapComp<L>| -> (Dual<L, N>, Dual<L, N>) {
        let present = active.and(comp.weight.is_gt(zero));
        if !L::any(present) {
            return (cf(0.0), cf(0.0));
        }

        let qj = if with_charges {
            let tmp = mypower(one - (vj * comp.vbiinv), comp.one_minus_p);
            (((one - tmp) * comp.qpref + (v - vj) * comp.qpref2) * s.cfactor) * comp.weight
        } else {
            cf(0.0)
        };

        let id = idmult * comp.idsat;

        let need_srh = present.and(comp.csrh.is_gt(zero).or(comp.ctat.is_gt(zero)));
        let (isrh, vbi_minus_vjsrh, wsrh, wdep, asrh) = L::cond(
            need_srh,
            || {
                let vm = clip_low(c(comp.vbi) - vjsrh, L::splat(1.0e-30));
                let ratio = clip_both(two_psistar / vm, zero, L::splat(1.0 - 1.0e-15));
                let wsrhstep = one - safe_sqrt(one - ratio);
                let half = L::splat(0.5);
                let p_half = comp.p.is_le(half).and(comp.p.is_ge(half));
                let dwsrh = L::cond(
                    p_half,
                    || cf(0.0),
                    || {
                        let denom = clip_low(one - wsrhstep, L::splat(1.0e-30));
                        ((wsrhstep * wsrhstep * safe_ln(wsrhstep) / denom) + wsrhstep)
                            * (one - comp.p * L::splat(2.0))
                    },
                );
                let ws = wsrhstep + dwsrh;
                let tmp = mypower(vm * comp.vbirinv, comp.p);
                let wd = tmp * comp.wdepnulr;
                let a_srh = ((zinv - one) * wd) * comp.ftd;
                ((a_srh * ws) * comp.csrh, vm, ws, wd, a_srh)
            },
            || (cf(0.0), cf(1.0), cf(0.5), cf(1.0e-7), cf(0.0)),
        );

        let need_tat = present.and(comp.ctat.is_gt(zero));
        let itat = L::cond(
            need_tat,
            || {
                let btat_raw = ((wdep * comp.one_minus_p) / vbi_minus_vjsrh) * comp.btatpart;
                let btat = Dual::select(need_tat, clip_low(btat_raw, L::splat(1.0e-30)), cf(1.0));
                let two_a_3b = c(comp.atat * L::splat(JUNCAP_TWOTHIRDS)) / btat;
                let umax_before = two_a_3b * two_a_3b;
                let u2 = umax_before * umax_before;
                let umax = clip_low(safe_sqrt(u2 / (u2 + one)), L::splat(1.0e-30));
                let sqrtumax = safe_sqrt(umax);
                let umax15 = umax * sqrtumax;
                let pwr = -(comp.p * comp.one_over_one_minus_p);
                let wgamma = mypower2((btat * umax15) + one, pwr);
                let wtat = wsrh * wgamma / clip_low(wsrh + wgamma, L::splat(1.0e-30));
                let ktat = clip_low(safe_sqrt((btat / sqrtumax) * L::splat(0.375)), L::splat(1.0e-30));
                let ltat = (two_a_3b * sqrtumax) * L::splat(2.0) - umax;
                let mtat = (two_a_3b * sqrtumax) * comp.atat - (umax * comp.atat)
                    + (btat * umax15) * L::splat(0.5);
                let xerfc = (ltat - one) * ktat;
                let erfctimes = calcerfcexpmtat(xerfc, mtat, s.perfc, s.berfc, s.cerfc);
                let gammamax = ((erfctimes * comp.atat) / ktat) * L::splat(0.5 * SQRTPI);
                (asrh * gammamax * wtat) * comp.ctat
            },
            || cf(0.0),
        );

        let need_bbt = present.and(comp.cbbt.is_gt(zero));
        let ibbt = L::cond(
            need_bbt,
            || {
                let dv = clip_low(c(comp.vbir) - vbbt, L::splat(1.0e-30));
                let tmp = clip_low(mypower(dv * comp.vbirinv, comp.p), L::splat(1.0e-30));
                let fmaxr =
                    clip_low(((dv * comp.wdepnulrinv) / tmp) * comp.one_over_one_minus_p, L::splat(1.0e-30));
                let etmp = expl(-c(comp.fbbt) / fmaxr);
                (v * fmaxr * fmaxr * etmp) * comp.cbbt
            },
            || cf(0.0),
        );

        let has_br = present.and(comp.vbr.is_le(L::splat(VBRMAX)));
        let fbreakdown = L::cond(
            has_br,
            || {
                let thresh = -(s.alphaav * comp.vbr);
                let above = vav.v.is_gt(thresh);
                // Clamp in masked-off lanes so `1 - tmp` cannot vanish when `vav <= thresh`.
                let vav_safe = Dual::select(above, vav, c(thresh * L::splat(0.5)));
                let tmp = mypower3(vav_safe * comp.vbrinv, comp.pbr);
                let fb_hi = one / clip_low(one - tmp, L::splat(1.0e-30));
                let fb_lo = ((vav - thresh) * comp.slope) + comp.fstop;
                Dual::select(above, fb_hi, fb_lo)
            },
            || cf(1.0),
        );

        let ij = (((id + isrh + itat + ibbt) * s.ifactor) * fbreakdown) * comp.weight;
        (Dual::select(present, ij, cf(0.0)), Dual::select(present, qj, cf(0.0)))
    };

    let (i_bot, q_bot) = eval_comp(&s.bot);
    let (i_sti, q_sti) = eval_comp(&s.sti);
    let (i_gat, q_gat) = eval_comp(&s.gat);
    (i_bot + i_sti + i_gat, q_bot + q_sti + q_gat)
}
