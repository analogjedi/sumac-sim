//! Core surface-potential, current, charge and noise equations of PSP 103.8.2.
//!
//! Translated from `PSP103_macrodefs.include` and `PSP103_module.include`; see
//! `LICENSE-PSP103` for the copyright notice and terms of NXP Semiconductors,
//! Delft University of Technology, and CEA.

use crate::macros::*;
use crate::scaling::{ScaledParams, Shape};
use sumac_num::{real, Dual, MaskOps};

/// Constant scaling factor `2^16` on the private correlated-noise node `noi`,
/// paired with `NOI_WHITE = 2^-32` so `NOI_WHITE * NOI_SCALE^2 == 1.0` with zero
/// binary64 mantissa rounding while keeping `J_C` entries well above `1e-24`.
pub const NOI_SCALE: f64 = 65536.0;
pub const NOI_WHITE: f64 = 1.0 / (NOI_SCALE * NOI_SCALE);

/// Outputs of `SPCalculation` (`PSP103_macrodefs.include:435-786`).
struct SpOut<L: Real + DualLane<N>, const N: usize> {
    vgb1: Dual<L, N>,
    del_vg: Dual<L, N>,
    phit1: Dual<L, N>,
    inv_phit1: Dual<L, N>,
    xg: Dual<L, N>,
    qeff1: Dual<L, N>,
    voxm: Dual<L, N>,
    alpha: Dual<L, N>,
    dps: Dual<L, N>,
    qim: Dual<L, N>,
    qim1: Dual<L, N>,
    qbm: Dual<L, N>,
    s1: Dual<L, N>,
    dl: Dual<L, N>,
    gdl: Dual<L, N>,
    h: Dual<L, N>,
    eta_p: Dual<L, N>,
    gvsat: Dual<L, N>,
    gvsatinv: Dual<L, N>,
    gmob_dl: Dual<L, N>,
    x_ds: Dual<L, N>,
    x_m: Dual<L, N>,
    gf: Dual<L, N>,
    vdsat: Dual<L, N>,
    vdsat_lim: Dual<L, N>,
    udse: Dual<L, N>,
    gmob: Dual<L, N>,
    xitsb: Dual<L, N>,
    vdse: Dual<L, N>,
    vgsinr: Dual<L, N>,
    vsginr: Dual<L, N>,
    vgdinr: Dual<L, N>,
    vdginr: Dual<L, N>,
}

/// Intrinsic MOS currents, charges and correlated-noise coefficients at `(GP, DI, SI, BP)`,
/// normalized before multiplying by `chnl_type * scale_i` (except `noi_*`, which
/// already carry their exact physical prefactors).
pub struct MosEval<L: Real + DualLane<N>, const N: usize> {
    pub i_gp: Dual<L, N>,
    pub i_di: Dual<L, N>,
    pub i_si: Dual<L, N>,
    pub i_bp: Dual<L, N>,
    pub q_gp: Dual<L, N>,
    pub q_di: Dual<L, N>,
    pub q_si: Dual<L, N>,
    pub q_bp: Dual<L, N>,
    /// Threshold voltage `vth_i` in NMOS polarity for gate step limiting.
    pub vth: L,
    /// `tau = mig_eff * CGeff` for `Q(noi, si) = tau * u` and `Q(di, si) += kd * tau * u`.
    pub noi_tau: Dual<L, N>,
    /// `NOI_SCALE * sqrt(scale_i) * CGeff * sqrt(nt * mig_eff)`.
    pub noi_kg: Dual<L, N>,
    /// `-NOI_SCALE * sigVds * sqrt(scale_i) * c_igid * sqid`.
    pub noi_kd: Dual<L, N>,
}

/// Source-side surface potential `sp_s` (`PSP103_macrodefs.include:97-168`),
/// returning `(sp, sp_s_x1)` (`sp_s_x1` is reused by `sp_s_d`).
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn sp_s<L: Real + DualLane<N>, const N: usize>(
    xg: Dual<L, N>,
    xn: Dual<L, N>,
    delta: Dual<L, N>,
    gf: Dual<L, N>,
    gf2: Dual<L, N>,
    inv_gf2: Dual<L, N>,
    xi: Dual<L, N>,
    inv_xi: Dual<L, N>,
    margin: Dual<L, N>,
) -> (Dual<L, N>, Dual<L, N>) {
    let one = L::splat(1.0);
    let two = L::splat(2.0);
    let half = L::splat(0.5);

    let is_small = xg.v.abs().is_le(margin.v);
    let is_neg = xg.v.is_lt(-margin.v);
    let is_pos = is_small.not().and(is_neg.not());

    let sp_small = {
        let t1 = inv_xi * inv_xi * L::splat(ONE_SIXTH * INV_SQRT2);
        xg * inv_xi * (cf(1.0) + xg * (cf(1.0) - delta) * gf * t1)
    };

    let sp_neg = L::cond(
        is_neg,
        || {
            let xg_n = Dual::select(is_neg, xg, -(margin * two));
            let yg = -xg_n;
            let ysub = (yg * inv_xi) * L::splat(1.25);
            let ym6 = ysub - L::splat(6.0);
            let eta = (ysub + L::splat(10.0) - safe_sqrt(ym6 * ym6 + L::splat(64.0))) * half;
            let temp = yg - eta;
            let a = temp * temp + gf2 * (eta + one);
            let cc = temp * two - gf2;
            let tau = -eta + safe_ln(a * inv_gf2);
            let y0 = sigma(a, cc, tau, eta);
            let delta0 = expl_high(y0);
            let delta1 = one / delta0;
            let t = one / (y0 * y0 + two);
            let xi0 = y0 * y0 * t;
            let xi1 = (y0 * t * t) * L::splat(4.0);
            let xi2 = (t * L::splat(8.0) - xi0 * L::splat(12.0)) * t * t;
            let ym = yg - y0;
            let temp1 = delta * delta1;
            let pc = ym * two + gf2 * (delta0 - one - temp1 + delta * (cf(1.0) - xi1));
            let qc = ym * ym - gf2 * (delta0 - y0 - one + temp1 + delta * (y0 - one - xi0));
            let t2 = cf(2.0) - gf2 * (delta0 + temp1 - delta * xi2);
            let disc = pc * pc - (qc * t2) * two;
            -y0 - (qc / (pc + safe_sqrt(disc))) * two
        },
        || cf(0.0),
    );

    let (sp_pos, sp_x1) = L::cond(
        is_pos,
        || {
            let xg_p = Dual::select(is_pos, xg, margin * two);
            let sp_xg1 = one / (gf * L::splat(7.324648775608221e-1) + L::splat(1.25));
            let a_fac = (xi * L::splat(1.25) * sp_xg1 - one) * sp_xg1;
            let xbar = xg_p * inv_xi * (a_fac * xg_p + one);
            let temp = expl_low(-xbar);
            let w = cf(1.0) - temp;
            let x1 = xg_p + gf2 * half - gf * safe_sqrt(xg_p + gf2 * L::splat(0.25) - w);
            let sp = sp_s_pos_tail(xg_p, xn, delta, x1, gf2);
            (sp, x1)
        },
        || (cf(0.0), cf(0.0)),
    );

    let sp = Dual::select(is_small, sp_small, Dual::select(is_neg, sp_neg, sp_pos));
    let x1_out = Dual::select(is_pos, sp_x1, cf(0.0));
    (sp, x1_out)
}

/// Shared positive-`xg` tail of `sp_s` and `sp_s_d` (`PSP103_macrodefs.include:131-167, 177-213`).
#[inline(always)]
fn sp_s_pos_tail<L: Real + DualLane<N>, const N: usize>(
    xg: Dual<L, N>,
    xn: Dual<L, N>,
    delta: Dual<L, N>,
    sp_s_x1: Dual<L, N>,
    gf2: Dual<L, N>,
) -> Dual<L, N> {
    let one = L::splat(1.0);
    let two = L::splat(2.0);
    let half = L::splat(0.5);
    let five = L::splat(5.0);

    let bx = xn + L::splat(3.0);
    let eta = mina(sp_s_x1, bx, five) - (bx - safe_sqrt(bx * bx + five)) * half;
    let temp = xg - eta;
    let temp1 = expl_low(-eta);
    let temp2 = one / (eta * eta + two);
    let xi0 = eta * eta * temp2;
    let xi1 = (eta * temp2 * temp2) * L::splat(4.0);
    let xi2 = (temp2 * L::splat(8.0) - xi0 * L::splat(12.0)) * temp2 * temp2;
    let raw_a = temp * temp - gf2 * (temp1 + eta - one - delta * (eta + one + xi0));
    let a = clip_low(raw_a, L::splat(1.0e-40));
    let b = cf(1.0) - (gf2 * (temp1 - delta * xi2)) * half;
    let cc = temp * two + gf2 * (cf(1.0) - temp1 - delta * (xi1 + one));
    let tau = xn - eta + safe_ln(a / gf2);
    let x0 = sigma2(a, b, cc, tau, eta);

    let se05 = L::splat(SE05);
    let m1 = x0.v.is_lt(se05);
    let m2 = m1.not().and(x0.v.is_gt(xn.v - se05));

    let x0_1 = clip_both(x0, L::splat(-SE05), se05);
    let exp1 = x0_1.exp();
    let d1_1 = one / exp1;
    let d0_1 = delta * exp1;

    // Only a surface potential above 230 thermal voltages needs the other two.
    let (delta0, delta1) = if L::all(m1) {
        (d0_1, d1_1)
    } else {
        let diff2 = clip_both(x0 - xn, L::splat(-SE05), se05);
        let d0_2 = diff2.exp();
        let d1_2 = delta / d0_2;

        let d0_3 = L::splat(KE05) / p3(clip_low(xn - x0 - se05, L::splat(0.0)));
        let d1_3 = L::splat(KE05) / p3(clip_low(x0 - se05, L::splat(0.0)));
        (
            Dual::select(m1, d0_1, Dual::select(m2, d0_2, d0_3)),
            Dual::select(m1, d1_1, Dual::select(m2, d1_2, d1_3)),
        )
    };

    let t = one / (x0 * x0 + two);
    let xi0_x = x0 * x0 * t;
    let xi1_x = (x0 * t * t) * L::splat(4.0);
    let xi2_x = (t * L::splat(8.0) - xi0_x * L::splat(12.0)) * t * t;
    let xm = xg - x0;
    let pc = xm * two + gf2 * (cf(1.0) - delta1 + delta0 - delta * (xi1_x + one));
    let qc = xm * xm - gf2 * (delta1 + x0 - one + delta0 - delta * (x0 + one + xi0_x));
    let t2 = cf(2.0) - gf2 * (delta1 + delta0 - delta * xi2_x);
    let disc = pc * pc - (qc * t2) * two;
    x0 + (qc / (pc + safe_sqrt(disc))) * two
}

/// Drain-side surface potential `sp_s_d` (`PSP103_macrodefs.include:172-213`).
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn sp_s_d<L: Real + DualLane<N>, const N: usize>(
    xg: Dual<L, N>,
    xn: Dual<L, N>,
    delta: Dual<L, N>,
    sp_s_x1: Dual<L, N>,
    gf: Dual<L, N>,
    gf2: Dual<L, N>,
    inv_xi: Dual<L, N>,
    margin: Dual<L, N>,
) -> Dual<L, N> {
    let is_small = xg.v.abs().is_le(margin.v);
    let sp_small = {
        let t1 = inv_xi * inv_xi * L::splat(ONE_SIXTH * INV_SQRT2);
        xg * inv_xi * (cf(1.0) + xg * (cf(1.0) - delta) * gf * t1)
    };
    let sp_pos = L::cond(
        is_small.not(),
        || {
            let xg_p = Dual::select(is_small.not(), xg, margin * L::splat(2.0));
            sp_s_pos_tail(xg_p, xn, delta, sp_s_x1, gf2)
        },
        || cf(0.0),
    );
    Dual::select(is_small, sp_small, sp_pos)
}

/// Edge-transistor normalized inversion charge `qi_edge` (`PSP103_macrodefs.include:239-259`).
#[inline(always)]
fn qi_edge<L: Real + DualLane<N>, const N: usize>(
    xg_edge: Dual<L, N>,
    xn_edge: Dual<L, N>,
    xbedge: Dual<L, N>,
    dxthedge: Dual<L, N>,
    gfedge: L,
    gfedge2: L,
    lngfedge2: L,
) -> Dual<L, N> {
    let one = L::splat(1.0);
    let two = L::splat(2.0);
    let half = L::splat(0.5);

    let xsth = clip_low(xbedge + xn_edge, L::splat(1.0e-20));
    let sq_xsth = safe_sqrt(xsth);
    let xth0 = xsth + sq_xsth * gfedge;
    let xth = xth0 + dxthedge;
    let n = cf(1.0) + c(gfedge) / (sq_xsth * two);
    let n_inv = one / n;
    let xgt = xg_edge - xth;
    let above = xgt.v.is_gt(L::splat(-12.0));

    let hi = L::cond(
        above,
        || {
            let xgt_hi = Dual::select(above, xgt, cf(0.0));
            let xgt0 = xgt_hi + lngfedge2 - one;
            let xgt0e = (xgt0 + safe_sqrt(xgt0 * xgt0 + L::splat(10.0))) * half;
            let qi0si = xgt_hi - n * safe_ln(xgt0e) + lngfedge2;
            let qi0 = (qi0si + safe_sqrt(qi0si * qi0si + two)) * half;
            let exp_x = expl_high(xgt_hi - qi0);
            let d0 = exp_x * gfedge2;
            let d0p = pow_dual(d0, n_inv);
            let sqerr = n * n + ((qi0 + n) * two - d0p) * d0p;
            let errq = n * ((safe_sqrt(sqerr) - n) / d0p - one);
            qi0 - errq
        },
        || cf(0.0),
    );
    let lo = L::cond(
        above.not(),
        || expl_low(n_inv * (xgt + lngfedge2)),
        || cf(0.0),
    );
    Dual::select(above, hi, lo)
}

/// Smooth saturation transition `Vds * (1 + (Vds / Vdsat)^ax)^(-1/ax)` without
/// intermediate overflow for large `Vds / Vdsat`.
#[inline(always)]
fn smooth_vdse<L: Real + DualLane<N>, const N: usize>(
    vds: Dual<L, N>,
    vdsat: Dual<L, N>,
    axloc: L,
) -> Dual<L, N> {
    let ratio = vds / vdsat;
    let huge = ratio.v.is_gt(L::splat(1.0e8));
    let safe_ratio = Dual::select(huge, cf(1.0), ratio);
    let temp = pow_nonneg(safe_ratio, axloc);
    let inv_neg_ax = L::splat(-1.0) / axloc;
    let normal = vds * pow_pos(temp + L::splat(1.0), inv_neg_ax);
    Dual::select(huge, vdsat, normal)
}

/// Core surface-potential solver `SPCalculation` (`PSP103_macrodefs.include:435-786`).
#[allow(clippy::too_many_arguments)]
fn sp_calculation<L: Real + DualLane<N>, const N: usize>(
    p: &ScaledParams<L>,
    shape: Shape,
    vgs: Dual<L, N>,
    vds: Dual<L, N>,
    vsb: Dual<L, N>,
    vgb: Dual<L, N>,
    vdsx: Dual<L, N>,
    vsbstar: Dual<L, N>,
    phib: L,
    g_0: L,
    cfloc: L,
    thesatloc: L,
    axloc: L,
    alploc: L,
) -> SpOut<L, N> {
    let zero = L::splat(0.0);
    let one = L::splat(1.0);
    let two = L::splat(2.0);
    let half = L::splat(0.5);

    let mut vgb1 = if shape.swfix { vgb - p.vfb_t } else { vgs + vsbstar - p.vfb_t };
    let vsbx = vsbstar + (vds - vdsx) * half;
    let vdsp = (vdsx * two) / (safe_sqrt(vdsx * p.cfd_i + one) + one);
    let del_vg = (vdsp * cfloc) * (vsbx * p.cfb_i + one);
    let dphit1 = ((vdsx * p.psced_i + one) * p.psce_i) * (vsbx * p.psceb_i + one);
    vgb1 += del_vg;

    let has_dnsub = p.dnsub_i.is_gt(zero);
    let mut gf = L::cond(
        has_dnsub,
        || {
            let dnsub = maxa(cf(0.0), vgs + vsb - p.vnsub_i, p.nslp_i) * p.dnsub_i;
            safe_sqrt(dnsub + one) * g_0
        },
        || c(g_0),
    );
    let mut gf2 = gf * gf;

    let has_ctg = p.ctg_i.is_gt(zero);
    let d_ctg = L::cond(
        has_ctg,
        || {
            let xgct = (vgb1 * two) * p.inv_phit;
            let temp1 = gf2 + xgct;
            let temp2 = maxa(temp1 + xgct, cf(0.0), L::splat(5.0));
            let xsct0 = (temp1 - gf * safe_sqrt(temp2)) * half;
            let xbct = phib * p.inv_phit;
            let xsbstar = vsbx * p.inv_phit;
            let t1 = xsbstar + (xbct + L::splat(2.0));
            let xsct = mina(xsct0, t1, L::splat(5.0));
            let t2 = (xsct - (xsbstar + xbct * half) * (p.ctb_i + one)) * p.ctg_t;
            Dual::select(has_ctg, expl_low(t2), cf(1.0))
        },
        || cf(1.0),
    );
    let ct_fact = d_ctg * p.ct_t + one;
    let phit1 = (ct_fact * p.phit) * (dphit1 + one);
    let inv_phit1 = one / phit1;
    let xg = vgb1 * inv_phit1;

    if shape.swfix {
        gf = gf * safe_sqrt(inv_phit1 / p.inv_phit);
        gf2 = gf * gf;
    }
    let inv_gf2 = one / gf2;

    let xi = gf * L::splat(INV_SQRT2) + one;
    let inv_xi = one / xi;
    let ux = vsbstar * inv_phit1;
    let xn_s = inv_phit1 * phib + ux;
    let se = L::splat(SE);
    let xn_lt_se = xn_s.v.is_lt(se);
    let xn_clamped = Dual::select(xn_lt_se, xn_s, c(se));
    let delta_ns = Dual::select(
        xn_lt_se,
        (-xn_clamped).exp(),
        L::splat(KE) / p3(clip_low(xn_s - se, zero)),
    );
    let margin = xi * L::splat(1.0e-5);

    let (x_s, sp_s_x1) = sp_s(xg, xn_s, delta_ns, gf, gf2, inv_gf2, xi, inv_xi, margin);
    let vdsat_lim = phit1 * L::splat(3.912023005);

    let xg_pos = xg.v.is_gt(zero);

    // `xg <= 0` values
    let xgm_neg = xg - x_s;
    let qbs_neg = xgm_neg * phit1;
    let voxm_neg = qbs_neg;

    // `xg > 0` values
    let [
        xgm_pos,
        qbs_pos,
        qbd_pos,
        voxm_pos,
        qeff1_pos,
        alpha_pos,
        dps_pos,
        qim_pos,
        qim1_pos,
        qbm_pos,
        s1_pos,
        dl_pos,
        gdl_pos,
        h_pos,
        eta_p_pos,
        gvsat_pos,
        gvsatinv_pos,
        gmob_dl_pos,
        x_ds_pos,
        x_m_pos,
        vdsat_pos,
        udse_pos,
        gmob_pos,
        xitsb_pos,
        vdse_pos,
        x_s_used,
    ] = L::cond(
        xg_pos,
        || {
            // Substitute valid positive numbers in masked-off (`xg <= 0`) lanes so no
            // intermediate division or logarithm sees non-inversion values.
            let xg_p = Dual::select(xg_pos, xg, cf(1.0));
            let xs_p = Dual::select(xg_pos, x_s, cf(0.5));
            let x1_p = Dual::select(xg_pos, sp_s_x1, cf(0.5));

            let t_s = one / (xs_p * xs_p + two);
            let xi0s = xs_p * xs_p * t_s;
            let xi1s = (xs_p * t_s * t_s) * L::splat(4.0);
            let xi2s = (t_s * L::splat(8.0) - xi0s * L::splat(12.0)) * t_s * t_s;

            let se05 = L::splat(SE05);
            let m1_s = xs_p.v.is_lt(se05);
            let m2_s = m1_s.not().and(xs_p.v.is_gt(xn_s.v - se05));

            let exp_xs = clip_both(xs_p, zero, se05).exp();
            let es_1 = one / exp_xs;
            let d1s_1 = delta_ns * exp_xs;

            let (delta_1s, es) = if L::all(m1_s) {
                (d1s_1, es_1)
            } else {
                let exp_xs_xn = clip_both(xs_p - xn_s, L::splat(-SE05), se05).exp();
                let d1s_2 = exp_xs_xn;
                let es_2 = delta_ns / d1s_2;

                let d1s_3 = L::splat(KE05) / p3(clip_low(xn_s - xs_p - se05, zero));
                let es_3 = L::splat(KE05) / p3(clip_low(xs_p - se05, zero));
                (
                    Dual::select(m1_s, d1s_1, Dual::select(m2_s, d1s_2, d1s_3)),
                    Dual::select(m1_s, es_1, Dual::select(m2_s, es_2, es_3)),
                )
            };
            let ds_general = delta_1s - delta_ns * (xs_p + one + xi0s);

            let xs_small = xs_p.v.is_lt(L::splat(1.0e-5));
            let xs_lo = Dual::select(xs_small, xs_p, cf(1.0e-6));
            let poly_s = cf(1.0) - (xs_lo * (cf(1.0) - xs_lo * L::splat(0.25))) * L::splat(ONE_THIRD);
            let ps_lo = (xs_lo * xs_lo * poly_s) * half;
            let ds_lo =
                (delta_ns * xs_lo * xs_lo * xs_lo * (xs_lo * L::splat(1.75) + one)) * L::splat(ONE_SIXTH);
            let sq_poly_s = safe_sqrt(poly_s);
            let sqm_lo = (xs_lo * sq_poly_s) * L::splat(INV_SQRT2);
            let alpha_lo = cf(1.0)
                + gf * L::splat(INV_SQRT2)
                    * (cf(1.0) - xs_lo * half + xs_lo * xs_lo * L::splat(ONE_SIXTH))
                    / sq_poly_s;

            let xs_hi = Dual::select(xs_small, cf(1.0e-4), xs_p);
            let es_hi = Dual::select(xs_small, (-cf::<L, N>(1.0e-4)).exp(), es);
            let ps_hi = xs_hi - one + es_hi;
            let sqm_hi = safe_sqrt(ps_hi);
            let alpha_hi = cf(1.0) + (gf * (cf(1.0) - es_hi) / sqm_hi) * half;

            let ps = Dual::select(xs_small, ps_lo, ps_hi);
            let ds = Dual::select(xs_small, ds_lo, ds_general);
            let sqm_s = Dual::select(xs_small, sqm_lo, sqm_hi);
            let alpha_s = Dual::select(xs_small, alpha_lo, alpha_hi);

            // Drain saturation voltage (`PSP103_macrodefs.include:576-628`)
            let rxcor = (vsbx * (p.xcor_t * L::splat(0.2)) + one) / (vsbx * p.xcor_t + one);
            let ds_big = ds.v.is_gt(L::splat(KE05));
            let (qbs, rhob, xitsb, gmob_init, vdsat) = L::cond(
                ds_big,
                || {
                    let ds_b = Dual::select(ds_big, ds, cf(1.0e-10));
                    let xgs = gf * safe_sqrt(ps + ds_b);
                    let qis = gf2 * ds_b * phit1 / (xgs + gf * sqm_s);
                    let qbs = sqm_s * gf * phit1;
                    let rsb_neg = p.rsb_i.is_lt(zero);
                    let rhob = Dual::select(
                        rsb_neg,
                        one / (cf(1.0) - vsbx * p.rsb_i),
                        vsbx * p.rsb_i + one,
                    );
                    let rsg_neg = p.rsg_i.is_lt(zero);
                    let rsg_fac = Dual::select(
                        rsg_neg,
                        cf(1.0) - qis * p.rsg_i,
                        one / (qis * p.rsg_i + one),
                    );
                    let gr = (rhob * rsg_fac * qis) * p.ther_i;
                    let eeffm = (qbs + qis * p.eta_mu) * p.e_eff0;
                    let temp1 = safe_ln(ps / (ps + ds_b + L::splat(1.0e-14)));
                    let mutmp = pow_nonneg(eeffm * p.mue_t, p.themu_t)
                        + (temp1 * (p.thecs_t * half)).exp() * p.cs_t;
                    let gmob_s = (mutmp + gr + one) * rxcor;
                    let tsb_neg = p.thesatb_i.is_lt(zero);
                    let xitsb = Dual::select(
                        tsb_neg,
                        one / (cf(1.0) - vsbx * p.thesatb_i),
                        vsbx * p.thesatb_i + one,
                    );
                    let temp2 = qis * xitsb;
                    let wsat = (temp2 / (temp2 + L::splat(100.0))) * L::splat(100.0);
                    let tsg_neg = p.thesatg_i.is_lt(zero);
                    let tsg_fac = Dual::select(
                        tsg_neg,
                        one / (cf(1.0) - wsat * p.thesatg_i),
                        wsat * p.thesatg_i + one,
                    );
                    let thesat1 = (tsg_fac / gmob_s) * thesatloc;
                    let phi_inf = qis / alpha_s + phit1;
                    let mut ysat = thesat1 * phi_inf * L::splat(INV_SQRT2);
                    if shape.is_pmos {
                        ysat = ysat / safe_sqrt(ysat + one);
                    }
                    let za = two / (safe_sqrt(ysat * L::splat(4.0) + one) + one);
                    let ty = za * ysat;
                    let phi_0 = phi_inf
                        * za
                        * (cf(1.0)
                            + (ty * (cf(1.0) - ty * za) / ((ty * ty * za) * L::splat(4.0) + one))
                                * L::splat(0.86));
                    let asat = xgs + gf2 * half;
                    let phi_2 = (gf2 * ds_b * phit1
                        / (asat + safe_sqrt(asat * asat - gf2 * ds_b * L::splat(0.98))))
                        * L::splat(0.98);
                    let phi_0_2 = phi_0 + phi_2;
                    let phi0_phi2 = (phi_0 * phi_2) * two;
                    let phi_sat = phi0_phi2
                        / (phi_0_2 + safe_sqrt(phi_0_2 * phi_0_2 - phi0_phi2 * L::splat(1.98)));
                    let vdsat_b = phi_sat
                        - phit1
                            * safe_ln(
                                cf(1.0)
                                    + phi_sat * (phi_sat - asat * phit1 * two) * inv_gf2
                                        / (phit1 * phit1 * ds_b),
                            );
                    (
                        Dual::select(ds_big, qbs, cf(0.0)),
                        Dual::select(ds_big, rhob, cf(0.0)),
                        Dual::select(ds_big, xitsb, cf(0.0)),
                        Dual::select(ds_big, gmob_s, cf(1.0)),
                        Dual::select(ds_big, vdsat_b, vdsat_lim),
                    )
                },
                || (cf(0.0), cf(0.0), cf(0.0), cf(1.0), vdsat_lim),
            );
            let _ = gmob_init;

            let vdse = smooth_vdse(vds, vdsat, axloc);
            let udse = vdse * inv_phit1;
            let xn_d = xn_s + udse;
            let udse_lt_se = udse.v.is_lt(se);
            let udse_clamped = Dual::select(udse_lt_se, udse, c(se));
            let k_ds = Dual::select(
                udse_lt_se,
                (-udse_clamped).exp(),
                L::splat(KE) / p3(clip_low(udse - se, zero)),
            );
            let delta_nd = delta_ns * k_ds;

            let mut x_d = sp_s_d(xg_p, xn_d, delta_nd, x1_p, gf, gf2, inv_xi, margin);
            let mut x_ds = x_d - xs_p;

            let xds_tiny = x_ds.v.is_lt(L::splat(1.0e-10));
            if L::any(xds_tiny) {
                let pc = (xg_p - xs_p) * two
                    + gf2 * (cf(1.0) - es + delta_1s * k_ds - delta_nd * (xi1s + one));
                let qc = gf2 * (cf(1.0) - k_ds) * ds;
                let t2 = cf(2.0) - gf2 * (es + delta_1s * k_ds - delta_nd * xi2s);
                let disc = pc * pc - (t2 * qc) * two;
                let x_ds_small = (qc / (pc + safe_sqrt(disc))) * two;
                x_ds = Dual::select(xds_tiny, x_ds_small, x_ds);
                x_d = Dual::select(xds_tiny, xs_p + x_ds_small, x_d);
            }
            let mut dps = x_ds * phit1;

            let xi0d = x_d * x_d / (x_d * x_d + two);
            let xd_lt_se05 = x_d.v.is_lt(se05);
            let xd_lt_1e5 = x_d.v.is_lt(L::splat(1.0e-5));
            let xd_gt_xnd = xd_lt_se05.not().and(x_d.v.is_gt(xn_d.v - se05));

            // Between 1e-5 and 230 thermal voltages one exponential does.
            let (ed, dd, sqd) = if L::all(xd_lt_1e5.not().and(xd_lt_se05)) {
                let ed = (-x_d).exp();
                (ed, delta_nd * (one / ed - x_d - one - xi0d), safe_sqrt(x_d - one + ed))
            } else {
                let ed_1 = (-clip_both(x_d, zero, se05)).exp();
                let xd_lo = Dual::select(xd_lt_1e5, x_d, cf(1.0e-6));
                let poly_d = cf(1.0) - (xd_lo * (cf(1.0) - xd_lo * L::splat(0.25))) * L::splat(ONE_THIRD);
                let sqd_lo = (xd_lo * safe_sqrt(poly_d)) * L::splat(INV_SQRT2);
                let dd_lo =
                    (delta_nd * xd_lo * xd_lo * xd_lo * (xd_lo * L::splat(1.75) + one)) * L::splat(ONE_SIXTH);

                let xd_mid = Dual::select(xd_lt_1e5.not().and(xd_lt_se05), x_d, cf(1.0e-4));
                let ed_mid = (-xd_mid).exp();
                let pd_mid = xd_mid - one + ed_mid;
                let sqd_mid = safe_sqrt(pd_mid);
                let dd_mid = delta_nd * (one / ed_mid - xd_mid - one - xi0d);

                let exp_xd_xnd = clip_both(x_d - xn_d, L::splat(-SE05), se05).exp();
                let ed_2 = delta_nd / exp_xd_xnd;
                let dd_2 = exp_xd_xnd - delta_nd * (x_d + one + xi0d);

                let ed_3 = L::splat(KE05) / p3(clip_low(x_d - se05, zero));
                let t_3 = L::splat(KE05) / p3(clip_low(xn_d - x_d - se05, zero));
                let dd_3 = t_3 - delta_nd * (x_d + one + xi0d);

                let ed = Dual::select(xd_lt_se05, ed_1, Dual::select(xd_gt_xnd, ed_2, ed_3));
                let dd = Dual::select(
                    xd_lt_se05,
                    Dual::select(xd_lt_1e5, dd_lo, dd_mid),
                    Dual::select(xd_gt_xnd, dd_2, dd_3),
                );
                let sqd_hi = safe_sqrt(clip_low(x_d - one + ed, zero));
                let sqd = Dual::select(
                    xd_lt_se05,
                    Dual::select(xd_lt_1e5, sqd_lo, sqd_mid),
                    sqd_hi,
                );
                (ed, dd, sqd)
            };
            let qbd = sqd * gf * phit1;

            // Mid-point surface potential (`PSP103_macrodefs.include:683-729`)
            let mut x_m = (xs_p + x_d) * half;
            let ed_es = ed * es;
            let mut em = Dual::select(ed_es.v.is_gt(zero), safe_sqrt(ed_es), cf(0.0));
            let d_bar = (ds + dd) * half;
            let mut dm = d_bar + (x_ds * x_ds * (em - inv_gf2 * two)) * L::splat(0.125);

            let xm_small = x_m.v.is_lt(L::splat(1.0e-5));
            let has_kp = p.kp.is_gt(zero);

            let xm_lo = Dual::select(xm_small, x_m, cf(1.0e-6));
            let poly_m = cf(1.0) - (xm_lo * (cf(1.0) - xm_lo * L::splat(0.25))) * L::splat(ONE_THIRD);
            let pm_lo = (xm_lo * xm_lo * poly_m) * half;
            let xgm_lo = gf * safe_sqrt(dm + pm_lo);
            let eta_p_lo = Dual::select(has_kp, one / safe_sqrt(xgm_lo * p.kp + one), cf(1.0));
            let sq_poly_m = safe_sqrt(poly_m);
            let sqm_lo2 = (xm_lo * sq_poly_m) * L::splat(INV_SQRT2);
            let alpha_lo2 = eta_p_lo
                + (gf * (cf(1.0) - xm_lo * half + xm_lo * xm_lo * L::splat(ONE_SIXTH)) / sq_poly_m)
                    * L::splat(INV_SQRT2);

            let [xm_hi_out, dm_hi, pm_hi, xgm_hi, eta_p_hi, sqm_hi2, alpha_hi2, xds_hi, dps_hi] =
                L::cond(
                    xm_small.not(),
                    || {
                        let mut xm_h = Dual::select(xm_small, cf(1.0e-4), x_m);
                        let mut em_h = Dual::select(xm_small, (-cf::<L, N>(1.0e-4)).exp(), em);
                        let mut dm_h = dm;
                        let mut pm_h = xm_h - one + em_h;
                        let mut xgm_h = gf * safe_sqrt(dm_h + pm_h);
                        let mut eta_p_h = cf(1.0);
                        let mut xds_h = x_ds;
                        let mut dps_h = dps;
                        if L::any(has_kp) {
                            let d0 = cf(1.0) - em_h + (xgm_h * inv_gf2) * two;
                            let eta_kp = one / safe_sqrt(xgm_h * p.kp + one);
                            let t = eta_kp / (eta_kp + one);
                            let x_pm = (t * t * gf2 * dm_h) * p.kp;
                            let p_pd = (xgm_h - x_pm) * two + gf2 * (cf(1.0) - em_h + dm_h);
                            let q_pd = x_pm * (x_pm - xgm_h * two);
                            let xi_pd = cf(1.0) - (gf2 * (em_h + dm_h)) * half;
                            let u_pd = q_pd * p_pd / (p_pd * p_pd - xi_pd * q_pd);
                            let xm_kp = xm_h + u_pd;
                            let km = clip_both(u_pd, L::splat(-SE05), se05).exp();
                            let em_kp = em_h / km;
                            let dm_kp = dm_h * km;
                            let pm_kp = xm_kp - one + em_kp;
                            let xgm_kp = gf * safe_sqrt(dm_kp + pm_kp);
                            let km0 = cf(1.0) - em_kp + (xgm_kp * eta_kp * inv_gf2) * two;
                            let xds_kp = xds_h * km * (d0 + d_bar) / (km0 + km * d_bar);
                            let dps_kp = xds_kp * phit1;

                            xm_h = Dual::select(has_kp, xm_kp, xm_h);
                            em_h = Dual::select(has_kp, em_kp, em_h);
                            dm_h = Dual::select(has_kp, dm_kp, dm_h);
                            pm_h = Dual::select(has_kp, pm_kp, pm_h);
                            xgm_h = Dual::select(has_kp, xgm_kp, xgm_h);
                            eta_p_h = Dual::select(has_kp, eta_kp, eta_p_h);
                            xds_h = Dual::select(has_kp, xds_kp, xds_h);
                            dps_h = Dual::select(has_kp, dps_kp, dps_h);
                        }
                        let sqm_h = safe_sqrt(pm_h);
                        let alpha_h = eta_p_h + (gf * (cf(1.0) - em_h) / sqm_h) * half;
                        [xm_h, dm_h, pm_h, xgm_h, eta_p_h, sqm_h, alpha_h, xds_h, dps_h]
                    },
                    || [x_m, dm, cf(1.0e-8), cf(0.0), cf(1.0), cf(1.0e-4), cf(1.0), x_ds, dps],
                );
            x_m = Dual::select(xm_small, x_m, xm_hi_out);
            let _ = &mut em;
            dm = Dual::select(xm_small, dm, dm_hi);
            let pm = Dual::select(xm_small, pm_lo, pm_hi);
            let xgm = Dual::select(xm_small, xgm_lo, xgm_hi);
            let eta_p = Dual::select(xm_small, eta_p_lo, eta_p_hi);
            let sqm = Dual::select(xm_small, sqm_lo2, sqm_hi2);
            let alpha = Dual::select(xm_small, alpha_lo2, alpha_hi2);
            x_ds = Dual::select(xm_small, x_ds, xds_hi);
            dps = Dual::select(xm_small, dps, dps_hi);

            let qim = phit1 * (gf2 * dm / (xgm + gf * sqm));
            let qim1 = qim + phit1 * alpha;
            let qbm = sqm * gf * phit1;

            let rsg_neg = p.rsg_i.is_lt(zero);
            let rsg_m = Dual::select(rsg_neg, cf(1.0) - qim * p.rsg_i, one / (qim * p.rsg_i + one));
            let gr = (rhob * rsg_m * qim) * p.ther_i;

            let qeff = qbm + qim * p.eta_mu;
            let qeff1 = qbm + qim * p.eta_mu1;
            let eeffm = qeff * p.e_eff0;
            let temp1 = safe_ln(pm / (pm + dm + L::splat(1.0e-14)));
            let mutmp = pow_nonneg(eeffm * p.mue_t, p.themu_t)
                + (temp1 * (p.thecs_t * half)).exp() * p.cs_t;
            let gmob = (mutmp + gr + one) * rxcor;

            let s1 = safe_ln(((vds - dps) * p.inv_vp + one) / ((vdse - dps) * p.inv_vp + one));
            let dl = s1 * alploc;
            let gdl = one / (dl * dl + dl + one);

            let temp2 = qim * xitsb;
            let wsat = (temp2 / (temp2 + L::splat(100.0))) * L::splat(100.0);
            let gmob_dl = gmob * gdl;
            let tsg_neg = p.thesatg_i.is_lt(zero);
            let tsg_m = Dual::select(
                tsg_neg,
                one / (cf(1.0) - wsat * p.thesatg_i),
                wsat * p.thesatg_i + one,
            );
            let thesat1 = (tsg_m / gmob_dl) * thesatloc;
            let mut zsat = thesat1 * thesat1 * dps * dps;
            if shape.is_pmos {
                zsat = zsat / (thesat1 * dps + one);
            }
            let gvsat = (gmob_dl * (safe_sqrt(zsat * two + one) + one)) * half;
            let gvsatinv = one / gvsat;

            let voxm = xgm * phit1;
            let ratio_v = gmob_dl * gvsatinv;
            let alpha1 = alpha * ((zsat * ratio_v * ratio_v) * half + one);
            let h = ratio_v * qim1 / alpha1;

            [
                xgm, qbs, qbd, voxm, qeff1, alpha, dps, qim, qim1, qbm, s1, dl, gdl, h, eta_p,
                gvsat, gvsatinv, gmob_dl, x_ds, x_m, vdsat, udse, gmob, xitsb, vdse, xs_p,
            ]
        },
        || {
            [
                cf(0.0),
                cf(0.0),
                cf(0.0),
                cf(0.0),
                cf(0.0),
                cf(0.0),
                cf(0.0),
                cf(0.0),
                cf(0.0),
                cf(0.0),
                cf(0.0),
                cf(0.0),
                cf(1.0),
                cf(1.0),
                cf(1.0),
                cf(1.0),
                cf(1.0),
                cf(1.0),
                cf(0.0),
                x_s,
                vdsat_lim,
                cf(0.0),
                cf(1.0),
                cf(0.0),
                vds,
                x_s,
            ]
        },
    );
    let _ = (xgm_pos, x_s_used);

    let qbs = Dual::select(xg_pos, qbs_pos, qbs_neg);
    let qbd = Dual::select(xg_pos, qbd_pos, qbs_neg);
    let voxm = Dual::select(xg_pos, voxm_pos, voxm_neg);
    let qeff1 = Dual::select(xg_pos, qeff1_pos, voxm_neg);
    let alpha = Dual::select(xg_pos, alpha_pos, cf(0.0));
    let dps = Dual::select(xg_pos, dps_pos, cf(0.0));
    let qim = Dual::select(xg_pos, qim_pos, cf(0.0));
    let qim1 = Dual::select(xg_pos, qim1_pos, cf(0.0));
    let qbm = Dual::select(xg_pos, qbm_pos, cf(0.0));
    let s1 = Dual::select(xg_pos, s1_pos, cf(0.0));
    let dl = Dual::select(xg_pos, dl_pos, cf(0.0));
    let gdl = Dual::select(xg_pos, gdl_pos, cf(1.0));
    let h = Dual::select(xg_pos, h_pos, cf(1.0));
    let eta_p = Dual::select(xg_pos, eta_p_pos, cf(1.0));
    let gvsat = Dual::select(xg_pos, gvsat_pos, cf(1.0));
    let gvsatinv = Dual::select(xg_pos, gvsatinv_pos, cf(1.0));
    let gmob_dl = Dual::select(xg_pos, gmob_dl_pos, cf(1.0));
    let x_ds = Dual::select(xg_pos, x_ds_pos, cf(0.0));
    let x_m = Dual::select(xg_pos, x_m_pos, x_s);
    let vdsat = Dual::select(xg_pos, vdsat_pos, vdsat_lim);
    let udse = Dual::select(xg_pos, udse_pos, cf(0.0));
    let gmob = Dual::select(xg_pos, gmob_pos, cf(1.0));
    let xitsb = Dual::select(xg_pos, xitsb_pos, cf(0.0));
    let vdse = Dual::select(xg_pos, vdse_pos, vds);

    let vgsinr = phit1 * (x_s - xn_s);
    let vsginr = vgb1 - vgsinr - qbs;
    let vgdinr = dps + vgsinr - vds;
    let vdginr = vgb1 - vgdinr - qbd;

    SpOut {
        vgb1,
        del_vg,
        phit1,
        inv_phit1,
        xg,
        qeff1,
        voxm,
        alpha,
        dps,
        qim,
        qim1,
        qbm,
        s1,
        dl,
        gdl,
        h,
        eta_p,
        gvsat,
        gvsatinv,
        gmob_dl,
        x_ds,
        x_m,
        gf,
        vdsat,
        vdsat_lim,
        udse,
        gmob,
        xitsb,
        vdse,
        vgsinr,
        vsginr,
        vgdinr,
        vdginr,
    }
}

/// Parts of the sums in [`MosEval`], and some voltages, for `report.rs`. All without `m` and
/// `mult`, and in NMOS polarity. The currents are those of the acting source and drain, the
/// charges those of the terminals.
pub struct Inside<L: Real + DualLane<N>, const N: usize> {
    pub ids: Dual<L, N>,
    pub ids_edge: Dual<L, N>,
    pub iimpact: Dual<L, N>,
    pub igcs: Dual<L, N>,
    pub igcd: Dual<L, N>,
    pub igb: Dual<L, N>,
    /// Through the overlaps at the terminals called source and drain, whichever acts as which,
    /// as the two below.
    pub igsov: Dual<L, N>,
    pub igdov: Dual<L, N>,
    pub igisl: Dual<L, N>,
    pub igidl: Dual<L, N>,
    /// Charges of gate, drain and body without overlaps and outer fringes, with inner fringes.
    pub qg: Dual<L, N>,
    pub qd: Dual<L, N>,
    pub qb: Dual<L, N>,
    /// Charges of the overlaps and outer fringes from the gate to source and drain.
    pub qfgs: Dual<L, N>,
    pub qfgd: Dual<L, N>,
    pub vto: L,
    pub vts: L,
    pub vdsat: L,
    /// `CGeff` of the induced gate noise with `swign` at 0 and at 1.
    pub cgeff: [L; 2],
}

/// Whether the charges have a surface-potential calculation of their own
/// (`PSP103_module.include:1396`).
fn own_calculation_ac(shape: Shape) -> bool {
    shape.swnud == 1 || shape.swdelvtac || shape.swqsat
}

/// That calculation (`SPcalc_ac`, `PSP103_module.include:1390-1429`).
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn calculation_ac<L: Real + DualLane<N>, const N: usize>(
    p: &ScaledParams<L>,
    shape: Shape,
    vgs: Dual<L, N>,
    vds: Dual<L, N>,
    vsb: Dual<L, N>,
    vgb: Dual<L, N>,
    vdb: Dual<L, N>,
    vdsx: Dual<L, N>,
    vsbstar_dc_tmp: Dual<L, N>,
) -> SpOut<L, N> {
    let (vsbstar_ac, phib_loc, g0_loc) = if shape.swdelvtac {
        let t = mina(vdb, vsb, p.bphi_ac) + p.phix_ac;
        let vs_ac = vsb - mina(t, cf(0.0), p.aphi_ac) + p.phix1_ac;
        (vs_ac, p.phib_ac, p.g_0_ac)
    } else {
        (vsbstar_dc_tmp, p.phib_dc, p.g_0_dc)
    };
    let (cf_loc, thesat_loc, ax_loc, alp_loc) = if shape.swqsat {
        (p.cfac_i, p.thesatac_t, p.axac_i, p.alpac_i)
    } else {
        (p.cf_i, p.thesat_t, p.ax_i, p.alp_i)
    };
    sp_calculation(
        p,
        shape,
        vgs,
        vds,
        vsb,
        vgb,
        vdsx,
        vsbstar_ac,
        phib_loc,
        g0_loc,
        cf_loc,
        thesat_loc,
        ax_loc,
        alp_loc,
    )
}

/// Evaluates the intrinsic PSP 103.8.2 core (`evaluateStatic` + `evaluateDynamic`
/// + correlated noise coefficients if `shape.has_noi`) at NMOS-polarized pin
/// voltages `v_gp_si`, `v_di_si`, `v_bp_si` (`= -vsb_raw`).
#[allow(clippy::too_many_arguments)]
pub fn evaluate_mos<L: Real + DualLane<N>, const N: usize>(
    p: &ScaledParams<L>,
    shape: Shape,
    v_gp_si: Dual<L, N>,
    v_di_si: Dual<L, N>,
    v_bp_si: Dual<L, N>,
    with_charges: bool,
) -> MosEval<L, N> {
    evaluate_mos_and_look(p, shape, v_gp_si, v_di_si, v_bp_si, with_charges, |_| {})
}

/// [`evaluate_mos`], which also shows `look` what it has found on the way. Where nobody looks,
/// that costs nothing.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
pub fn evaluate_mos_and_look<L: Real + DualLane<N>, const N: usize>(
    p: &ScaledParams<L>,
    shape: Shape,
    v_gp_si: Dual<L, N>,
    v_di_si: Dual<L, N>,
    v_bp_si: Dual<L, N>,
    with_charges: bool,
    look: impl FnOnce(Inside<L, N>),
) -> MosEval<L, N> {
    let zero = L::splat(0.0);
    let one = L::splat(1.0);
    let two = L::splat(2.0);
    let half = L::splat(0.5);

    let vgs_prime = v_gp_si;
    let vds_raw = v_di_si;
    let vsb_prime = -v_bp_si;
    let vgb = vgs_prime + vsb_prime;
    let vdb_prime = vds_raw + vsb_prime;
    let vgd_prime = vgs_prime - vds_raw;

    let xgs_ov = -vgs_prime * p.inv_phita;
    let xgd_ov = -vgd_prime * p.inv_phita;
    let xgb_ov = -(vgb - p.vfb_t) * p.inv_phita;

    // Source-drain interchange (`PSP103_module.include:1086-1094`)
    let forward = vds_raw.v.is_ge(zero);
    let sig_vds = L::select(forward, one, L::splat(-1.0));
    let vgs = Dual::select(forward, vgs_prime, vgs_prime - vds_raw);
    let vsb = Dual::select(forward, vsb_prime, vsb_prime + vds_raw);
    let vds = Dual::select(forward, vds_raw, -vds_raw);
    let vdb = vds + vsb;
    let vdsx = vds * vds / (safe_sqrt(vds * vds + L::splat(0.01)) + L::splat(0.1));

    // Conditioning of terminal voltages (`SPcalc_dc`, `PSP103_module.include:1104-1116`)
    let temp_vsb = mina(vdb, vsb, p.bphi_dc) + p.phix_dc;
    let vsbstar_dc_tmp = vsb - mina(temp_vsb, cf(0.0), p.aphi_dc) + p.phix1_dc;
    let mut vsbstar_dc = vsbstar_dc_tmp;
    if shape.swnud != 0 {
        let nud_active = (p.gfacnud_i - one).abs().is_gt(L::splat(0.0));
        if L::any(nud_active) {
            let vmb = vsbstar_dc + (vds - vdsx) * half;
            let us = safe_sqrt(vmb + p.phib_dc) - p.sqrt_phib_dc;
            let t = ((us - p.us1) / p.us21) * two - one;
            let usnew = us
                - (t + safe_sqrt(t * t + L::splat(0.4804530139182)))
                    * (p.us21 * (one - p.gfacnud_i) * L::splat(0.25));
            let vmbnew = usnew * usnew + usnew * (p.sqrt_phib_dc * two);
            let adapted = vmbnew - (vds - vdsx) * half;
            vsbstar_dc = Dual::select(nud_active, adapted, vsbstar_dc);
        }
    }

    let dc = sp_calculation(
        p,
        shape,
        vgs,
        vds,
        vsb,
        vgb,
        vdsx,
        vsbstar_dc,
        p.phib_dc,
        p.g_0_dc,
        p.cf_i,
        p.thesat_t,
        p.ax_i,
        p.alp_i,
    );

    let xg_dc_pos = dc.xg.v.is_gt(zero);
    let fdl_dc = L::cond(
        xg_dc_pos,
        || {
            let qim1_safe = Dual::select(xg_dc_pos, dc.qim1, cf(1.0));
            let qim1_1 = one / qim1_safe;
            let r1 = dc.qim * qim1_1;
            let r2 = dc.phit1 * (dc.alpha * qim1_1);
            let s2 = safe_ln(vdsx * p.inv_vp + one);
            let dl1 = dc.dl
                + (qim1_1 * r1 * dc.s1) * p.alp1_i
                + (dc.qbm * r2 * r2 * s2) * p.alp2_i;
            Dual::select(xg_dc_pos, (dl1 * dl1 + dl1 + one) * dc.gdl, cf(1.0))
        },
        || cf(1.0),
    );

    let ids = Dual::select(
        xg_dc_pos,
        (fdl_dc * dc.qim1 * dc.dps * dc.gvsatinv) * p.bet_i,
        cf(0.0),
    );

    // Gate overlap surface potentials (`PSP103_module.include:1182-1189`)
    let need_ov = shape.swigate != 0 || shape.swgidl || with_charges;
    let (xs_ov, xd_ov, vovs, vovd) = if need_ov {
        let sp_ov_xgs = (xgs_ov + safe_sqrt(xgs_ov * xgs_ov + p.sp_ov_eps2_s)) * half;
        let xs_ov = -sp_ov_xgs - p.gov2_s * half
            + safe_sqrt(sp_ov_xgs + p.gov2_s * L::splat(0.25) + p.sp_ov_a_s) * p.gov_s
            + p.sp_ov_delta1_s;
        let sp_ov_xgd = (xgd_ov + safe_sqrt(xgd_ov * xgd_ov + p.sp_ov_eps2_d)) * half;
        let xd_ov = -sp_ov_xgd - p.gov2_d * half
            + safe_sqrt(sp_ov_xgd + p.gov2_d * L::splat(0.25) + p.sp_ov_a_d) * p.gov_d
            + p.sp_ov_delta1_d;
        let vovs = -(xgs_ov + xs_ov) * p.phita;
        let vovd = -(xgd_ov + xd_ov) * p.phita;
        (xs_ov, xd_ov, vovs, vovd)
    } else {
        (cf(0.0), cf(0.0), cf(0.0), cf(0.0))
    };

    // Gate tunneling currents (`PSP103_module.include:1192-1298`)
    let (mut igsov, mut igdov, mut igb, mut igcs, mut igcd) =
        (cf(0.0), cf(0.0), cf(0.0), cf(0.0), cf(0.0));
    if shape.swigate != 0 {
        let has_igov = p.igov_i.is_gt(zero);
        if L::any(has_igov) {
            let mut zg = safe_sqrt(vovs * vovs + L::splat(1.0e-6)) * p.inv_chib;
            let gc3_neg = p.gc3ov_i.is_lt(zero);
            if L::any(gc3_neg) {
                zg = Dual::select(gc3_neg, mina(zg, c(p.gcqov), L::splat(1.0e-6)), zg);
            }
            let temp = (zg * (zg * p.gc3ov_i + p.gc2ov_i) - L::splat(1.5)) * p.bov;
            let tp = Dual::select(temp.v.is_gt(zero), p3(temp), expl_low(temp));
            let fs1 = xs_ov + L::splat(3.0);
            let fs2 = c(-p.gco_i - L::splat(3.0));
            let fs3 = vgs_prime * L::splat(30.0);
            let t_mne = mne(fs1, fs3, 0.9);
            let fs = mxe(fs2, t_mne, 0.3);
            igsov = Dual::select(has_igov, (tp * fs) * p.igov_i, cf(0.0));
        }

        let has_igovd = p.igovd_i.is_gt(zero);
        if L::any(has_igovd) {
            let mut zg = safe_sqrt(vovd * vovd + L::splat(1.0e-6)) * p.inv_chib;
            let gc3_neg = p.gc3ov_i.is_lt(zero);
            if L::any(gc3_neg) {
                zg = Dual::select(gc3_neg, mina(zg, c(p.gcqov), L::splat(1.0e-6)), zg);
            }
            let temp = (zg * (zg * p.gc3ov_i + p.gc2ov_i) - L::splat(1.5)) * p.bov_d;
            let tp = Dual::select(temp.v.is_gt(zero), p3(temp), expl_low(temp));
            let fs1 = xd_ov + L::splat(3.0);
            let fs2 = c(-p.gco_i - L::splat(3.0));
            let fs3 = vgd_prime * L::splat(30.0);
            let t_mne = mne(fs1, fs3, 0.9);
            let fs = mxe(fs2, t_mne, 0.3);
            igdov = Dual::select(has_igovd, (tp * fs) * p.igovd_i, cf(0.0));
        }

        let has_iginv = p.iginv_i.is_gt(zero);
        if L::any(has_iginv) {
            let udse_sub = smooth_vdse(vds, dc.vdsat_lim, p.ax_i) * dc.inv_phit1;
            let udse_ig = Dual::select(xg_dc_pos, dc.udse, udse_sub);
            let temp_e = expl_low(dc.x_ds - udse_ig);
            let vm = vsbstar_dc + dc.phit1 * (dc.x_ds * half - safe_ln((temp_e + one) * half));
            let dch = dc.phit1 * p.gco_i;
            let psi_t = mina(cf(0.0), dc.voxm + dch, L::splat(0.01));
            let mut zg = safe_sqrt(dc.voxm * dc.voxm + L::splat(1.0e-6)) * p.inv_chib;
            let gc3_neg = p.gc3_i.is_lt(zero);
            if L::any(gc3_neg) {
                zg = Dual::select(gc3_neg, mina(zg, c(p.gcq), L::splat(1.0e-6)), zg);
            }
            let dsi = expl(dc.x_m + (psi_t - p.alpha_b - vm) * dc.inv_phit1);
            let dgate = dsi * expl(-(vgs + vsbstar_dc - vm) * dc.inv_phit1);
            let temp_b = (zg * (zg * p.gc3_i + p.gc2_i) - L::splat(1.5)) * p.bch;
            let tp = Dual::select(temp_b.v.is_gt(zero), p3(temp_b), expl_low(temp_b));
            let igc0 = (tp * safe_ln((dsi + one) / (dgate + one))) * p.iginv_i;

            let gc23_nonzero = p.gc2_i.abs().is_gt(zero).or(p.gc3_i.abs().is_gt(zero));
            let part_active = xg_dc_pos.and(gc23_nonzero);
            let (igc_part, igcd_h) = L::cond(
                part_active,
                || {
                    let denom = Dual::select(part_active, zg * (p.gc3_i * two) + p.gc2_i, cf(1.0));
                    let h_safe = Dual::select(part_active, dc.h, cf(1.0));
                    let u0 = c(p.chib_i) / (denom * p.bch);
                    let x = (dc.dps / u0) * half;
                    let u0_div_h = u0 / h_safe;
                    let bg = u0_div_h * (cf(1.0) - u0_div_h) * half;
                    let ag = cf(0.5) - bg * L::splat(3.0);
                    let x_small = x.v.is_lt(L::splat(1.0e-3));

                    let xsq = x * x;
                    let igc_lo = cf(1.0)
                        + xsq
                            * (u0_div_h * L::splat(ONE_THIRD)
                                + L::splat(ONE_SIXTH)
                                + (xsq * (u0_div_h * L::splat(0.2) + L::splat(0.05)))
                                    * L::splat(ONE_SIXTH));
                    let igcd_h_lo = igc_lo * half
                        - (x * (cf(1.0)
                            + xsq
                                * ((bg + L::splat(0.25)) * L::splat(0.4)
                                    + (xsq * (bg + L::splat(0.125)))
                                        * L::splat(0.0285714285714))))
                            * L::splat(ONE_SIXTH);

                    let x_hi = Dual::select(x_small, cf(1.0), x);
                    let inv_x = one / x_hi;
                    let ex = expl(x_hi);
                    let inv_ex = one / ex;
                    let sh = ex - inv_ex;
                    let ch = ex + inv_ex;
                    let igc_hi = ((cf(1.0) - u0_div_h) * sh * inv_x + u0_div_h * ch) * half;
                    let igcd_h_hi =
                        (igc_hi - sh * (bg - ag * inv_x * inv_x) - ag * ch * inv_x) * half;

                    (
                        Dual::select(part_active, Dual::select(x_small, igc_lo, igc_hi), cf(1.0)),
                        Dual::select(
                            part_active,
                            Dual::select(x_small, igcd_h_lo, igcd_h_hi),
                            cf(0.5),
                        ),
                    )
                },
                || (cf(1.0), cf(0.5)),
            );

            let sg = (dc.xg / safe_sqrt(dc.xg * dc.xg + L::splat(1.0e-6)) + one) * half;
            let igc = igc0 * igc_part * sg;
            let igcd_raw = igc0 * igcd_h * sg;
            let igcs_raw = igc - igcd_raw;
            let igb_raw = igc0 * igc_part * (cf(1.0) - sg);
            igcd = Dual::select(has_iginv, igcd_raw, cf(0.0));
            igcs = Dual::select(has_iginv, igcs_raw, cf(0.0));
            igb = Dual::select(has_iginv, igb_raw, cf(0.0));
        }
    }

    // GIDL / GISL (`PSP103_module.include:1300-1319`)
    let (mut igidl, mut igisl) = (cf(0.0), cf(0.0));
    if shape.swgidl {
        let gidl_on = p.agidld_i.is_gt(zero).and(vovd.v.is_lt(zero));
        if L::any(gidl_on) {
            let vtovd = safe_sqrt(
                vovd * vovd + (vdb_prime * vdb_prime) * (p.cgidld_i * p.cgidld_i) + L::splat(1.0e-6),
            );
            let t2 = expl_low(-c(p.bgidlds) / vtovd);
            igidl = Dual::select(gidl_on, -(vdb_prime * vovd * vtovd * t2) * p.agidlds, cf(0.0));
        }
        let gisl_on = p.agidl_i.is_gt(zero).and(vovs.v.is_lt(zero));
        if L::any(gisl_on) {
            let vtovs = safe_sqrt(
                vovs * vovs + (vsb_prime * vsb_prime) * (p.cgidl_i * p.cgidl_i) + L::splat(1.0e-6),
            );
            let t2 = expl_low(-c(p.bgidls) / vtovs);
            igisl = Dual::select(gisl_on, -(vsb_prime * vovs * vtovs * t2) * p.agidls, cf(0.0));
        }
    }

    // Edge transistor drain current (`PSP103_module.include:1321-1359`)
    let mut ids_edge = cf(0.0);
    if shape.swedge {
        let edge_on = p.betnedge_i.is_gt(zero);
        if L::any(edge_on) {
            let t_vsb = mina(vdb, vsb, p.bphiedge) + p.phixedge;
            let vsbstaredge = vsb - mina(t_vsb, cf(0.0), p.aphiedge) + p.phix1edge;
            let vsbxedge = vsbstaredge + (vds - vdsx) * half;
            let dphit1edge =
                ((vdsx * p.pscededge_i + one) * p.psceedge_i) * (vsbxedge * p.pscebedge_i + one);
            let phit1edge = (dphit1edge + one) * p.phit0edge;
            let inv_phit1edge = one / phit1edge;
            let vdspedge = (vdsx * two) / (safe_sqrt(vdsx * p.cfdedge_i + one) + one);
            let del_vgedge = (vdspedge * p.cfedge_i) * (vsbxedge * p.cfbedge_i + one);
            let xgedge = if shape.swfix {
                inv_phit1edge * (vgb + del_vgedge - p.vfbedge_t)
            } else {
                inv_phit1edge * (vgs + vsbstaredge + del_vgedge - p.vfbedge_t)
            };
            let xbedge = inv_phit1edge * p.phibedge;
            let dxthedge = safe_ln(xbedge / p.gfedge + safe_sqrt(xbedge)) * two;
            let xnedge_s = inv_phit1edge * vsbstaredge;
            let qseffedge = qi_edge(
                xgedge,
                xnedge_s,
                xbedge,
                dxthedge,
                p.gfedge,
                p.gfedge2,
                p.lngfedge2,
            );
            let xnedge_d = inv_phit1edge * (dc.vdse + vsbstaredge);
            let small_edge =
                qseffedge.v.is_lt(L::splat(1.0e-3)).and(dc.vdse.v.is_lt(L::splat(1.0e-6)));
            let qdseff_small = qseffedge * (expl_low(xnedge_s - xnedge_d) - one);
            let qdeff_full = qi_edge(
                xgedge,
                xnedge_d,
                xbedge,
                dxthedge,
                p.gfedge,
                p.gfedge2,
                p.lngfedge2,
            );
            let qdseffedge =
                Dual::select(small_edge, qdseff_small, qdeff_full - qseffedge);
            let qdeffedge =
                Dual::select(small_edge, qdseff_small + qseffedge, qdeff_full);
            let qmeffedge = (qdeffedge + qseffedge) * half;
            let dsqredge = clip_low(xgedge - qmeffedge, L::splat(1.0e-40));
            let alphabmedge =
                cf(1.0) - c(p.gfedge * half) / safe_sqrt(dsqredge + p.gfedge2 * L::splat(0.25));
            let raw_edge = -(phit1edge
                * phit1edge
                * (alphabmedge * qmeffedge + one)
                * qdseffedge
                / dc.gmob)
                * p.betedge_i;
            ids_edge = Dual::select(edge_on, raw_edge, cf(0.0));
        }
    }

    // Impact ionization (`PSP103_module.include:1361-1370`)
    let mut iimpact = cf(0.0);
    if shape.swimpact {
        let del_vsat = vds - dc.dps * p.a3_i;
        let ii_on = xg_dc_pos.and(del_vsat.v.is_gt(zero));
        if L::any(ii_on) {
            let dvs_safe = Dual::select(ii_on, del_vsat, cf(1.0));
            let t2 = ((safe_sqrt(vsbstar_dc + p.phib_dc) - p.sqrt_phib_dc) * p.a4_i + one) * p.a2_t
                / (dvs_safe + L::splat(1.0e-30));
            let mavl = (dvs_safe * expl(-t2)) * p.a1_i;
            iimpact = Dual::select(ii_on, mavl * (ids + ids_edge), cf(0.0));
        }
    }

    // Threshold voltage `vth_i` (`PSP103_module.include:1372-1377`)
    let p_d = (dc.gf.v * p.kp) * L::splat(0.25) + one;
    let facvsb0 = p.phib_dc + dc.phit1.v * two;
    let facvsb = vsbstar_dc.v + facvsb0;
    let vts_i = p.vfb_t + p_d * facvsb - vsbstar_dc.v
        + dc.gf.v * (dc.phit1.v * facvsb).max(zero).sqrt();
    let vth = vts_i - dc.del_vg.v;

    // Combine static currents into unswapped `(GP, DI, SI, BP)` (`PSP103_module.include:1699-1714`)
    let i_ch = ids + ids_edge;
    let i_gp = igcs + igcd + igb + igsov + igdov;
    let i_bp = -(iimpact + igb + igisl + igidl);
    let i_di_fwd = i_ch + iimpact - igcd - igdov + igidl;
    let i_di_rev = -i_ch - igcs - igdov + igidl;
    let i_di = Dual::select(forward, i_di_fwd, i_di_rev);
    let i_si = -(i_gp + i_di + i_bp);

    // Dynamic charges & correlated noise (`PSP103_module.include:1384-1604, 1811-1882`)
    let need_ac = with_charges || shape.has_noi;
    let mut inner = [cf(0.0); 5];
    let mut phit1_last = dc.phit1.v;
    let (q_gp, q_di, q_si, q_bp, cox_qm, eta_p_ac, gvsat_ac, gmob_dl_ac) = if need_ac {
        let ac = if own_calculation_ac(shape) {
            calculation_ac(p, shape, vgs, vds, vsb, vgb, vdb, vdsx, vsbstar_dc_tmp)
        } else {
            dc_clone(&dc)
        };
        phit1_last = ac.phit1.v;

        let has_qq = p.qq.is_gt(zero);
        let cox_qm = L::cond(
            has_qq,
            || {
                let qm_den =
                    pow_pos(ac.qeff1 * ac.qeff1 + p.qlim2, L::splat(-ONE_SIXTH)) * p.qq + one;
                Dual::select(has_qq, c(p.cox_i) / qm_den, c(p.cox_i))
            },
            || c(p.cox_i),
        );

        if with_charges {
            let xg_ac_pos = ac.xg.v.is_gt(zero);
            let (qg_n, qd_n, qb_n) = L::cond(
                xg_ac_pos,
                || {
                    let h_safe = Dual::select(xg_ac_pos, ac.h, cf(1.0));
                    let fj = (ac.dps / h_safe) * half;
                    let fj2 = fj * fj;
                    let qg_p = ac.voxm
                        + (ac.eta_p
                            * ac.dps
                            * (fj * ac.gdl * L::splat(ONE_THIRD) - one + ac.gdl))
                            * half;
                    let temp = ac.alpha * ac.dps * L::splat(ONE_SIXTH);
                    let (qclm, qd_p) = if shape.swqpart {
                        let qd = ac.gdl
                            * ac.gdl
                            * (ac.qim - temp * (cf(2.0) - fj) * L::splat(3.0))
                            * half;
                        (cf(0.0), qd)
                    } else {
                        let qclm = (cf(1.0) - ac.gdl) * (ac.qim - (ac.alpha * ac.dps) * half);
                        let qd = (ac.gdl
                            * ac.gdl
                            * (ac.qim - temp * (cf(1.0) - fj - fj2 * L::splat(0.2)))
                            + qclm * (ac.gdl + one))
                            * half;
                        (qclm, qd)
                    };
                    let qi_p = ac.gdl * (ac.qim + temp * fj) + qclm;
                    let qb_p = qg_p - qi_p;
                    (
                        Dual::select(xg_ac_pos, qg_p, ac.voxm),
                        Dual::select(xg_ac_pos, qd_p, cf(0.0)),
                        Dual::select(xg_ac_pos, qb_p, ac.voxm),
                    )
                },
                || (ac.voxm, cf(0.0), ac.voxm),
            );

            let mut qg = qg_n * cox_qm;
            let mut qd = -qd_n * cox_qm;
            let mut qb = -qb_n * cox_qm;

            // Inner fringe charges (`PSP103_module.include:1505-1555`)
            let has_cinr = p.cinr_i.is_gt(zero).or(p.cinrd_i.is_gt(zero));
            if L::any(has_cinr) {
                let acc_on = p.fcinracc_i.is_gt(L::splat(1.0e-10));
                let (finracc, dvinracc) = L::cond(
                    acc_on,
                    || {
                        let facc_safe = L::select(acc_on, p.fcinracc_i, one);
                        let vmax_safe = L::select(acc_on, p.vinr_max, one);
                        let vginr = ac.vgb1 - p.dvfbinr_i + vmax_safe;
                        let temp = maxa(vginr, c(vmax_safe), p.ainr);
                        let temp1 = temp * (temp * two - vmax_safe - vginr);
                        let temp2 = c(vmax_safe) / temp;
                        let vginreff = vginr * temp2;
                        let fqinr = safe_sqrt(cf(1.0) - vginreff * facc_safe);
                        let dv = (cf(1.0) - fqinr) / facc_safe + vginr - vginreff;
                        let fa = (cf(0.5) / fqinr - one)
                            * (temp1 + vginr * (c(vmax_safe) - temp))
                            * temp2
                            / temp1
                            + one;
                        (
                            Dual::select(acc_on, fa, cf(1.0)),
                            Dual::select(acc_on, dv, ac.vgb1),
                        )
                    },
                    || (cf(1.0), ac.vgb1),
                );

                let dep_on = p.fcinrdep_i.is_gt(zero);
                let (finrdep, dvinrdep) = L::cond(
                    dep_on,
                    || {
                        let temp = ac.phit1 * (ac.gf * L::splat(INV_SQRT2) + one)
                            + p.phib_ac * half;
                        let xginrdep = ac.vgb1 / temp;
                        let se05 = L::splat(SE05);
                        let in_mid = xginrdep.v.abs().is_lt(se05);
                        let is_low = xginrdep.v.is_le(L::splat(-SE05));
                        let mid_clamped = clip_both(xginrdep, L::splat(-SE05), se05);
                        let f_mid = one / ((-mid_clamped).exp() + one);
                        let f_low = L::splat(KE05) / p3(clip_low(c(L::splat(-SE05)) - xginrdep, zero));
                        let fd = Dual::select(in_mid, f_mid, Dual::select(is_low, f_low, cf(1.0)));

                        let lt_se05 = xginrdep.v.is_lt(se05);
                        let exp_arg = Dual::select(lt_se05, xginrdep, cf(0.0));
                        let t1 = Dual::select(lt_se05, safe_ln(exp_arg.exp() + one), xginrdep);
                        let dvd = temp * t1;
                        (Dual::select(dep_on, fd, cf(1.0)), Dual::select(dep_on, dvd, cf(0.0)))
                    },
                    || (cf(1.0), cf(0.0)),
                );

                let finr = (finrdep - finracc) * p.fcinrdep_i + finracc;
                let dvinr = (dvinrdep - dvinracc) * p.fcinrdep_i + dvinracc;
                let c_d = L::select(forward, p.cinrd_i, p.cinr_i);
                let c_s = L::select(forward, p.cinr_i, p.cinrd_i);
                let qginr = finr * (ac.vgdinr * c_d + ac.vgsinr * c_s);
                let qsinr = (ac.vsginr - dvinr) * c_s;
                let qdinr = (ac.vdginr - dvinr) * c_d;
                qg = Dual::select(has_cinr, qg + qginr, qg);
                qd = Dual::select(has_cinr, qd + qdinr, qd);
                qb = Dual::select(has_cinr, qb - (qginr + qdinr + qsinr), qb);
            }

            // Overlaps & outer fringe (`PSP103_module.include:1557-1604`)
            let qgs_ov = vovs * p.cgov_i;
            let qgd_ov = vovd * p.cgovd_i;

            let ov_acc_side = |cgov: L, fcgovacc: L, dxgb: L| -> Dual<L, N> {
                let on = cgov.is_gt(zero).and(fcgovacc.is_gt(zero));
                L::cond(
                    on,
                    || {
                        let temp = (xgb_ov * half + dxgb) * p.cgovaccg_i;
                        let lt_se05 = temp.v.is_lt(L::splat(SE05));
                        let yb = expl_low(Dual::select(lt_se05, temp, cf(0.0)));
                        let yb_big = yb.v.is_gt(L::splat(1.0e-10));
                        let xgbeff_mid = Dual::select(yb_big, safe_ln(yb + one), yb);
                        let xgbeff = Dual::select(lt_se05, xgbeff_mid, temp);
                        let t1_big = xgbeff * (cf(1.0) - safe_ln(xgbeff + one) / (xgbeff + two));
                        let t1_tiny = (xgbeff * two) / (xgbeff + two);
                        let t1 = Dual::select(lt_se05.and(yb_big.not()), t1_tiny, t1_big);
                        let pref = L::splat(-2.0) * fcgovacc / p.cgovaccg_i * cgov * p.phita;
                        Dual::select(on, t1 * pref, cf(0.0))
                    },
                    || cf(0.0),
                )
            };
            let qg_ov_s = ov_acc_side(p.cgov_i, p.fcgovacc_i, p.dxgb_ov_s);
            let qg_ov_d = ov_acc_side(p.cgovd_i, p.fcgovaccd_i, p.dxgb_ov_d);
            let qgb_ov = vgb * p.cgbov_i + qg_ov_s + qg_ov_d;

            let qfgs = vgs_prime * p.cfr_i + qgs_ov;
            let qfgd = vgd_prime * p.cfrd_i + qgd_ov;

            let qs_ch = -(qg + qb + qd);
            let qd_u = Dual::select(forward, qd, qs_ch);
            let q_gp = qg + qfgs + qfgd + qgb_ov;
            let q_di = qd_u - qfgd;
            let q_bp = qb - qgb_ov;
            let q_si = -(q_gp + q_di + q_bp);
            inner = [qg, qd_u, qb, qfgs, qfgd];
            (q_gp, q_di, q_si, q_bp, cox_qm, ac.eta_p, ac.gvsat, ac.gmob_dl)
        } else {
            (
                cf(0.0),
                cf(0.0),
                cf(0.0),
                cf(0.0),
                cox_qm,
                ac.eta_p,
                ac.gvsat,
                ac.gmob_dl,
            )
        }
    } else {
        (cf(0.0), cf(0.0), cf(0.0), cf(0.0), cf(0.0), cf(1.0), cf(1.0), cf(1.0))
    };

    // Correlated induced gate/drain noise coefficients (`PSP103_module.include:1830-1882, 1942-1947`)
    let (noi_tau, noi_kg, noi_kd) = if shape.has_noi {
        let on = xg_dc_pos.and(p.nt.is_gt(zero)).and(p.bet_i.is_gt(zero));
        L::cond(
            on,
            || {
                let qim1_s = Dual::select(on, dc.qim1, cf(1.0));
                let alpha_s = Dual::select(on, dc.alpha, cf(1.0));
                let h_s = Dual::select(on, dc.h, cf(1.0));
                let h0 = qim1_s / alpha_s;
                let t1 = dc.qim / qim1_s;
                let sqt2 = (dc.dps / h0) * L::splat(0.5 * ONE_SIXTH);
                let t2 = sqt2 * sqt2;
                let r = h0 / h_s - one;
                let lc = clip_low(cf(1.0) - (r * t2) * L::splat(12.0), L::splat(1.0e-20));
                let lcinv2 = one / (lc * lc);
                let g_ideal = Dual::select(
                    on,
                    (fdl_dc * qim1_s * dc.gvsatinv) * p.bet_i,
                    cf(1.0),
                );
                let mid0 = clip_low(
                    t1 + t2 * L::splat(12.0) - ((t1 + one) * t2 * r) * L::splat(24.0),
                    L::splat(1.0e-40),
                );
                let mut mid = g_ideal * lcinv2 * mid0;

                let mut sidexc = cf(0.0);
                let has_exc = p.fntexc_i.is_gt(zero);
                if L::any(has_exc) {
                    let temp2_exc = dc.qim * dc.xitsb;
                    let wsat_exc =
                        (temp2_exc / (temp2_exc + L::splat(100.0))) * L::splat(100.0);
                    let tsg_neg = p.thesatg_i.is_lt(zero);
                    let temp_exc = Dual::select(
                        tsg_neg,
                        one / (cf(1.0) - wsat_exc * p.thesatg_i),
                        wsat_exc * p.thesatg_i + one,
                    );
                    let thesat1_exc = (temp_exc / dc.gmob) * p.thesat_t;
                    let mut zsat_exc = thesat1_exc * thesat1_exc * dc.dps * dc.dps;
                    if shape.is_pmos {
                        zsat_exc = zsat_exc / (thesat1_exc * dc.dps + one);
                    }
                    let gvsat_exc =
                        (dc.gmob * (safe_sqrt(zsat_exc * two + one) + one)) * half;
                    let gfac = dc.gmob / (gvsat_exc * lc);
                    sidexc = Dual::select(
                        has_exc,
                        (ids * dc.vdse * gfac * gfac) * p.fac_exc,
                        cf(0.0),
                    );
                    mid = Dual::select(has_exc, mid + sidexc / p.nt0, mid);
                }
                let sqid = safe_sqrt(mid * p.nt);

                let mig0 = clip_low(
                    t1 / L::splat(12.0)
                        - t2 * (t1 + L::splat(0.2) - t2 * L::splat(12.0))
                        - (t2 * (t1 + one - t2 * L::splat(12.0)) * r) * L::splat(1.6),
                    L::splat(1.0e-40),
                );
                let mut mig = (lcinv2 / g_ideal) * mig0;
                let mut migid0 = lcinv2
                    * sqt2
                    * (cf(1.0)
                        - t2 * L::splat(12.0)
                        - (t1 + t2 * L::splat(19.2) - (t1 * t2) * L::splat(12.0)) * r);
                let cgeff =
                    gvsat_ac * gvsat_ac * cox_qm * eta_p_ac / (gmob_dl_ac * gmob_dl_ac);
                if L::any(has_exc) {
                    let d_mig = sidexc * (t2 * L::splat(12.0) + one)
                        / ((g_ideal * g_ideal) * (p.nt0 * L::splat(12.0)));
                    let d_migid = sidexc * sqt2 * (r + one) / (g_ideal * p.nt0);
                    mig = Dual::select(has_exc, mig + d_mig, mig);
                    migid0 = Dual::select(has_exc, migid0 - d_migid, migid0);
                }
                let sqig = safe_sqrt(c(p.nt) / mig);
                let sqid_pos = sqid.v.is_gt(zero);
                let sqid_safe = Dual::select(sqid_pos, sqid, cf(1.0));
                let c_raw = Dual::select(sqid_pos, migid0 * sqig / sqid_safe, cf(0.0));
                let c_igid = Dual::select(
                    c_raw.v.is_ge(zero),
                    Dual::select(c_raw.v.is_lt(one), c_raw, cf(1.0)),
                    cf(0.0),
                );

                let tau = Dual::select(on, mig * cgeff, cf(0.0));
                let kg = Dual::select(
                    on,
                    (cgeff * safe_sqrt(mig * p.nt)) * (p.sqrt_scale_i * L::splat(NOI_SCALE)),
                    cf(0.0),
                );
                let kd = Dual::select(
                    on,
                    -(c_igid * sqid) * (sig_vds * p.sqrt_scale_i * L::splat(NOI_SCALE)),
                    cf(0.0),
                );
                (tau, kg, kd)
            },
            || (cf(0.0), cf(0.0), cf(0.0)),
        )
    } else {
        (cf(0.0), cf(0.0), cf(0.0))
    };

    let [qg, qd, qb, qfgs, qfgd] = inner;
    look(Inside {
        ids,
        ids_edge,
        iimpact,
        igcs,
        igcd,
        igb,
        igsov,
        igdov,
        igisl,
        igidl,
        qg,
        qd,
        qb,
        qfgs,
        qfgd,
        vto: p.vfb_t + p_d * facvsb0 + dc.gf.v * (phit1_last * facvsb0).max(zero).sqrt(),
        vts: vts_i,
        vdsat: dc.vdsat.v,
        cgeff: [
            cox_qm.v * eta_p_ac.v,
            gvsat_ac.v * gvsat_ac.v * cox_qm.v * eta_p_ac.v / (gmob_dl_ac.v * gmob_dl_ac.v),
        ],
    });
    MosEval { i_gp, i_di, i_si, i_bp, q_gp, q_di, q_si, q_bp, vth, noi_tau, noi_kg, noi_kd }
}

fn dc_clone<L: Real + DualLane<N>, const N: usize>(s: &SpOut<L, N>) -> SpOut<L, N> {
    SpOut {
        vgb1: s.vgb1,
        del_vg: s.del_vg,
        phit1: s.phit1,
        inv_phit1: s.inv_phit1,
        xg: s.xg,
        qeff1: s.qeff1,
        voxm: s.voxm,
        alpha: s.alpha,
        dps: s.dps,
        qim: s.qim,
        qim1: s.qim1,
        qbm: s.qbm,
        s1: s.s1,
        dl: s.dl,
        gdl: s.gdl,
        h: s.h,
        eta_p: s.eta_p,
        gvsat: s.gvsat,
        gvsatinv: s.gvsatinv,
        gmob_dl: s.gmob_dl,
        x_ds: s.x_ds,
        x_m: s.x_m,
        gf: s.gf,
        vdsat: s.vdsat,
        vdsat_lim: s.vdsat_lim,
        udse: s.udse,
        gmob: s.gmob,
        xitsb: s.xitsb,
        vdse: s.vdse,
        vgsinr: s.vgsinr,
        vsginr: s.vsginr,
        vgdinr: s.vgdinr,
        vdginr: s.vdginr,
    }
}

/// All scalar noise spectral densities of one instance at its DC operating point
/// (`PSP103_module.include:1802-1956`), already scaled by `scale_i = m_factor * mult_i`.
pub struct NoiseEval {
    pub idid_white: f64,
    /// The thermal noise of the channel with the part that the gate shares.
    pub sid: f64,
    /// Correlation of the two, and `mig`, for `report.rs`.
    pub c_igid: f64,
    pub mig: f64,
    pub igig_active: bool,
    pub flicker: f64,
    pub ef: f64,
    pub shot_igs: f64,
    pub shot_igd: f64,
    pub jnoise_s: f64,
    pub jnoise_d: f64,
    /// The part of `jnoise_d`, or with `vds` below 0 of `jnoise_s`, that impact ionization has.
    pub siavl: f64,
    pub flicker_edge: f64,
    pub ef_edge: f64,
    pub idid_edge_white: f64,
    pub rgate_white: f64,
    pub rsource_white: f64,
    pub rdrain_white: f64,
    pub rbulk_white: f64,
    pub rjuns_white: f64,
    pub rjund_white: f64,
    pub rwell_white: f64,
}

/// Scalar operating-point noise evaluation for [`DeviceBatch::noise`](sumac_device::DeviceBatch::noise).
pub fn evaluate_noise_point(
    p: &ScaledParams<f64>,
    shape: Shape,
    v_gp_si: f64,
    v_di_si: f64,
    v_bp_si: f64,
    ijun_s: f64,
    ijun_d: f64,
) -> NoiseEval {
    let scale = p.scale_i;
    if scale <= 0.0 {
        return NoiseEval {
            idid_white: 0.0,
            sid: 0.0,
            c_igid: 0.0,
            mig: 1.0e-40,
            igig_active: false,
            flicker: 0.0,
            ef: p.ef_i,
            shot_igs: 0.0,
            shot_igd: 0.0,
            jnoise_s: 0.0,
            jnoise_d: 0.0,
            siavl: 0.0,
            flicker_edge: 0.0,
            ef_edge: p.efedge_i,
            idid_edge_white: 0.0,
            rgate_white: 0.0,
            rsource_white: 0.0,
            rdrain_white: 0.0,
            rbulk_white: 0.0,
            rjuns_white: 0.0,
            rjund_white: 0.0,
            rwell_white: 0.0,
        };
    }

    let c0 = |v: f64| Dual::<f64, 0>::constant(v);
    let vgs_prime = c0(v_gp_si);
    let vds_raw = c0(v_di_si);
    let vsb_prime = c0(-v_bp_si);
    let vgb = vgs_prime + vsb_prime;
    let vdb_prime = vds_raw + vsb_prime;
    let vgd_prime = vgs_prime - vds_raw;

    let forward = v_di_si >= 0.0;
    let vgs = if forward { vgs_prime } else { vgs_prime - vds_raw };
    let vsb = if forward { vsb_prime } else { vsb_prime + vds_raw };
    let vds = if forward { vds_raw } else { -vds_raw };
    let vdb = vds + vsb;
    let vdsx = vds * vds / (safe_sqrt(vds * vds + 0.01) + 0.1);

    let temp_vsb = mina(vdb, vsb, p.bphi_dc) + p.phix_dc;
    let vsbstar_dc_tmp = vsb - mina(temp_vsb, c0(0.0), p.aphi_dc) + p.phix1_dc;
    let mut vsbstar_dc = vsbstar_dc_tmp;
    if shape.swnud != 0 && p.gfacnud_i != 1.0 {
        let vmb = vsbstar_dc + (vds - vdsx) * 0.5;
        let us = safe_sqrt(vmb + p.phib_dc) - p.sqrt_phib_dc;
        let t = ((us - p.us1) / p.us21) * 2.0 - 1.0;
        let usnew = us
            - (t + safe_sqrt(t * t + 0.4804530139182)) * (0.25 * (1.0 - p.gfacnud_i) * p.us21);
        let vmbnew = usnew * usnew + usnew * (2.0 * p.sqrt_phib_dc);
        vsbstar_dc = vmbnew - (vds - vdsx) * 0.5;
    }

    let dc = sp_calculation(
        p,
        shape,
        vgs,
        vds,
        vsb,
        vgb,
        vdsx,
        vsbstar_dc,
        p.phib_dc,
        p.g_0_dc,
        p.cf_i,
        p.thesat_t,
        p.ax_i,
        p.alp_i,
    );

    let mut fdl_dc = 1.0;
    let mut ids = 0.0;
    if dc.xg.v > 0.0 {
        let qim1_1 = 1.0 / dc.qim1.v;
        let r1 = dc.qim.v * qim1_1;
        let r2 = dc.phit1.v * (dc.alpha.v * qim1_1);
        let s2 = real::ln(1.0 + vdsx.v * p.inv_vp);
        let dl1 = dc.dl.v
            + p.alp1_i * (qim1_1 * r1 * dc.s1.v)
            + p.alp2_i * (dc.qbm.v * r2 * r2 * s2);
        fdl_dc = (1.0 + dl1 + dl1 * dl1) * dc.gdl.v;
        ids = p.bet_i * (fdl_dc * dc.qim1.v * dc.dps.v * dc.gvsatinv.v);
    }

    // Gate leakage currents for shot noise
    let (mut igsov, mut igdov, mut igcs, mut igcd) = (0.0, 0.0, 0.0, 0.0);
    if shape.swigate != 0 {
        let xgs_ov = -vgs_prime * p.inv_phita;
        let xgd_ov = -vgd_prime * p.inv_phita;
        let sp_ov_xgs = (xgs_ov + safe_sqrt(xgs_ov * xgs_ov + p.sp_ov_eps2_s)) * 0.5;
        let xs_ov = -sp_ov_xgs - p.gov2_s * 0.5
            + safe_sqrt(sp_ov_xgs + p.gov2_s * 0.25 + p.sp_ov_a_s) * p.gov_s
            + p.sp_ov_delta1_s;
        let sp_ov_xgd = (xgd_ov + safe_sqrt(xgd_ov * xgd_ov + p.sp_ov_eps2_d)) * 0.5;
        let xd_ov = -sp_ov_xgd - p.gov2_d * 0.5
            + safe_sqrt(sp_ov_xgd + p.gov2_d * 0.25 + p.sp_ov_a_d) * p.gov_d
            + p.sp_ov_delta1_d;
        let vovs = -(xgs_ov + xs_ov) * p.phita;
        let vovd = -(xgd_ov + xd_ov) * p.phita;

        if p.igov_i > 0.0 {
            let mut zg = (vovs.v * vovs.v + 1.0e-6).sqrt() * p.inv_chib;
            if p.gc3ov_i < 0.0 {
                zg = mina_f64(zg, p.gcqov, 1.0e-6);
            }
            let temp = p.bov * (-1.5 + zg * (p.gc2ov_i + p.gc3ov_i * zg));
            let tp = if temp > 0.0 { p3_f64(temp) } else { expl_low_f64(temp) };
            let t_mne = mne(xs_ov + 3.0, vgs_prime * 30.0, 0.9);
            let fs = mxe(c0(-3.0 - p.gco_i), t_mne, 0.3).v;
            igsov = p.igov_i * (tp * fs);
        }
        if p.igovd_i > 0.0 {
            let mut zg = (vovd.v * vovd.v + 1.0e-6).sqrt() * p.inv_chib;
            if p.gc3ov_i < 0.0 {
                zg = mina_f64(zg, p.gcqov, 1.0e-6);
            }
            let temp = p.bov_d * (-1.5 + zg * (p.gc2ov_i + p.gc3ov_i * zg));
            let tp = if temp > 0.0 { p3_f64(temp) } else { expl_low_f64(temp) };
            let t_mne = mne(xd_ov + 3.0, vgd_prime * 30.0, 0.9);
            let fs = mxe(c0(-3.0 - p.gco_i), t_mne, 0.3).v;
            igdov = p.igovd_i * (tp * fs);
        }
        if p.iginv_i > 0.0 {
            let udse_ig = if dc.xg.v <= 0.0 {
                smooth_vdse(vds, dc.vdsat_lim, p.ax_i).v * dc.inv_phit1.v
            } else {
                dc.udse.v
            };
            let temp_e = expl_low_f64(dc.x_ds.v - udse_ig);
            let vm = vsbstar_dc.v + dc.phit1.v * (0.5 * dc.x_ds.v - real::ln(0.5 * (1.0 + temp_e)));
            let dch = p.gco_i * dc.phit1.v;
            let psi_t = mina_f64(0.0, dc.voxm.v + dch, 0.01);
            let mut zg = (dc.voxm.v * dc.voxm.v + 1.0e-6).sqrt() * p.inv_chib;
            if p.gc3_i < 0.0 {
                zg = mina_f64(zg, p.gcq, 1.0e-6);
            }
            let dsi = expl_f64(dc.x_m.v + (psi_t - p.alpha_b - vm) * dc.inv_phit1.v);
            let dgate = dsi * expl_f64(-(vgs.v + vsbstar_dc.v - vm) * dc.inv_phit1.v);
            let temp_b = p.bch * (-1.5 + zg * (p.gc2_i + p.gc3_i * zg));
            let tp = if temp_b > 0.0 { p3_f64(temp_b) } else { expl_low_f64(temp_b) };
            let igc0 = p.iginv_i * (tp * real::ln((1.0 + dsi) / (1.0 + dgate)));
            let (igc_p, igcd_h) = if dc.xg.v <= 0.0 || (p.gc2_i == 0.0 && p.gc3_i == 0.0) {
                (1.0, 0.5)
            } else {
                let u0 = p.chib_i / ((p.gc2_i + 2.0 * p.gc3_i * zg) * p.bch);
                let x = 0.5 * (dc.dps.v / u0);
                let u0_div_h = u0 / dc.h.v;
                let bg = u0_div_h * (1.0 - u0_div_h) * 0.5;
                let ag = 0.5 - 3.0 * bg;
                if x < 1.0e-3 {
                    let xsq = x * x;
                    let igc_l = 1.0
                        + xsq
                            * (ONE_SIXTH
                                + u0_div_h * ONE_THIRD
                                + ONE_SIXTH * (xsq * (0.05 + 0.2 * u0_div_h)));
                    let igcd_l = 0.5 * igc_l
                        - ONE_SIXTH
                            * (x * (1.0
                                + xsq
                                    * (0.4 * (bg + 0.25)
                                        + 0.0285714285714 * (xsq * (0.125 + bg)))));
                    (igc_l, igcd_l)
                } else {
                    let inv_x = 1.0 / x;
                    let ex = expl_f64(x);
                    let inv_ex = 1.0 / ex;
                    let sh = ex - inv_ex;
                    let ch = ex + inv_ex;
                    let igc_h = 0.5 * ((1.0 - u0_div_h) * sh * inv_x + u0_div_h * ch);
                    let igcd_h = 0.5 * (igc_h - sh * (bg - ag * inv_x * inv_x) - ag * ch * inv_x);
                    (igc_h, igcd_h)
                }
            };
            let sg = 0.5 * (1.0 + dc.xg.v / (dc.xg.v * dc.xg.v + 1.0e-6).sqrt());
            let igc = igc0 * igc_p * sg;
            igcd = igc0 * igcd_h * sg;
            igcs = igc - igcd;
        }
    }
    let _ = vdb_prime;

    // Edge transistor variables for edge noise & impact ionization
    let mut xgedge = 0.0;
    let mut qdseffedge = 0.0;
    let mut qmeffedge = 0.0;
    let mut dsqredge = 1.0e-40;
    let mut alphabmedge = 1.0;
    let mut ids_edge = 0.0;
    if shape.swedge && p.betnedge_i > 0.0 {
        let t_vsb = mina(vdb, vsb, p.bphiedge) + p.phixedge;
        let vsbstaredge = vsb - mina(t_vsb, c0(0.0), p.aphiedge) + p.phix1edge;
        let vsbxedge = vsbstaredge + (vds - vdsx) * 0.5;
        let dphit1edge =
            ((vdsx * p.pscededge_i + 1.0) * p.psceedge_i) * (vsbxedge * p.pscebedge_i + 1.0);
        let phit1edge = (dphit1edge + 1.0) * p.phit0edge;
        let inv_phit1edge = 1.0 / phit1edge;
        let vdspedge = (vdsx * 2.0) / (safe_sqrt(vdsx * p.cfdedge_i + 1.0) + 1.0);
        let del_vgedge = (vdspedge * p.cfedge_i) * (vsbxedge * p.cfbedge_i + 1.0);
        let xg_e = if shape.swfix {
            inv_phit1edge * (vgb + del_vgedge - p.vfbedge_t)
        } else {
            inv_phit1edge * (vgs + vsbstaredge + del_vgedge - p.vfbedge_t)
        };
        let xbedge = inv_phit1edge * p.phibedge;
        let dxthedge = safe_ln(xbedge / p.gfedge + safe_sqrt(xbedge)) * 2.0;
        let xnedge_s = inv_phit1edge * vsbstaredge;
        let qseff = qi_edge(xg_e, xnedge_s, xbedge, dxthedge, p.gfedge, p.gfedge2, p.lngfedge2);
        let xnedge_d = inv_phit1edge * (dc.vdse + vsbstaredge);
        let (qdeff, qdseff) = if qseff.v < 1.0e-3 && dc.vdse.v < 1.0e-6 {
            let qds = qseff * (expl_low(xnedge_s - xnedge_d) - 1.0);
            (qds + qseff, qds)
        } else {
            let qd = qi_edge(xg_e, xnedge_d, xbedge, dxthedge, p.gfedge, p.gfedge2, p.lngfedge2);
            (qd, qd - qseff)
        };
        xgedge = xg_e.v;
        qdseffedge = qdseff.v;
        qmeffedge = 0.5 * (qdeff.v + qseff.v);
        dsqredge = max_f64(xgedge - qmeffedge, 1.0e-40);
        alphabmedge = 1.0 - 0.5 * p.gfedge / (dsqredge + 0.25 * p.gfedge2).sqrt();
        ids_edge = -p.betedge_i
            * phit1edge.v
            * phit1edge.v
            * (alphabmedge * qmeffedge + 1.0)
            * qdseffedge
            / dc.gmob.v;
    }

    let mut mavl = 0.0;
    let mut iimpact = 0.0;
    if shape.swimpact && dc.xg.v > 0.0 {
        let del_vsat = vds.v - p.a3_i * dc.dps.v;
        if del_vsat > 0.0 {
            let t2 = p.a2_t
                * ((1.0 + p.a4_i * ((p.phib_dc + vsbstar_dc.v).sqrt() - p.sqrt_phib_dc))
                    / (del_vsat + 1.0e-30));
            mavl = p.a1_i * (del_vsat * expl_f64(-t2));
            iimpact = mavl * (ids + ids_edge);
        }
    }

    // Channel thermal, flicker & correlated noise (`PSP103_module.include:1819-1882`)
    let mut sfl = 0.0;
    let mut sqid = 0.0;
    let mut c_igid = 0.0;
    let mut mig = 1.0e-40;
    // Without a noise analysis there is no node for the noise that gate and channel share.
    let (mut igig_active, mut c_shared) = (false, 0.0);
    if dc.xg.v > 0.0 && p.mult_i > 0.0 && p.bet_i > 0.0 {
        let n1 = p.cox_over_q * dc.alpha.v * p.phit;
        let nm1 = p.cox_over_q * dc.qim1.v;
        let delta_n1 = p.cox_over_q * dc.alpha.v * dc.dps.v;
        let ln_ratio = if delta_n1 == 0.0 {
            0.0
        } else {
            real::ln(max_f64(nm1 + 0.5 * delta_n1, 1.0e-100) / max_f64(nm1 - 0.5 * delta_n1, 1.0e-100))
        };
        sfl = (p.nfa_i - p.nfb_i * n1 + p.nfc_i * (n1 * n1)) * ln_ratio
            + (p.nfb_i + p.nfc_i * (nm1 - 2.0 * n1)) * delta_n1;
        sfl = clip_low_f64(p.sfl_prefac * ids * dc.gvsatinv.v * sfl / n1, 0.0);

        let h0 = dc.qim1.v / dc.alpha.v;
        let t1 = dc.qim.v / dc.qim1.v;
        let sqt2 = 0.5 * ONE_SIXTH * (dc.dps.v / h0);
        let t2 = sqt2 * sqt2;
        let r = h0 / dc.h.v - 1.0;
        let lc = clip_low_f64(1.0 - 12.0 * (r * t2), 1.0e-20);
        let lcinv2 = 1.0 / (lc * lc);
        let g_ideal = p.bet_i * (fdl_dc * dc.qim1.v * dc.gvsatinv.v);
        let mut mid =
            g_ideal * lcinv2 * clip_low_f64(t1 + 12.0 * t2 - 24.0 * ((1.0 + t1) * t2 * r), 1.0e-40);
        let mut sidexc = 0.0;
        if p.fntexc_i > 0.0 {
            let temp2_exc = dc.qim.v * dc.xitsb.v;
            let wsat_exc = 100.0 * (temp2_exc / (100.0 + temp2_exc));
            let temp_exc = if p.thesatg_i < 0.0 {
                1.0 / (1.0 - p.thesatg_i * wsat_exc)
            } else {
                1.0 + p.thesatg_i * wsat_exc
            };
            let thesat1_exc = p.thesat_t * (temp_exc / dc.gmob.v);
            let mut zsat_exc = thesat1_exc * thesat1_exc * dc.dps.v * dc.dps.v;
            if shape.is_pmos {
                zsat_exc /= 1.0 + thesat1_exc * dc.dps.v;
            }
            let gvsat_exc = 0.5 * (dc.gmob.v * (1.0 + (1.0 + 2.0 * zsat_exc).sqrt()));
            let gfac = dc.gmob.v / (gvsat_exc * lc);
            sidexc = p.fac_exc * ids * dc.vdse.v * gfac * gfac;
            mid += sidexc / p.nt0;
        }
        sqid = (p.nt * mid).sqrt();

        if p.swign > 0.0 && p.nt > 0.0 {
            mig = (lcinv2 / g_ideal)
                * clip_low_f64(
                    t1 / 12.0
                        - t2 * (t1 + 0.2 - 12.0 * t2)
                        - 1.6 * (t2 * (t1 + 1.0 - 12.0 * t2) * r),
                    1.0e-40,
                );
            let mut migid0 = lcinv2
                * sqt2
                * (1.0 - 12.0 * t2 - (t1 + 19.2 * t2 - 12.0 * (t1 * t2)) * r);
            if p.fntexc_i > 0.0 {
                mig += sidexc * (1.0 + 12.0 * t2) / (12.0 * g_ideal * g_ideal * p.nt0);
                migid0 -= sidexc * sqt2 * (1.0 + r) / (g_ideal * p.nt0);
            }
            let sqig = (p.nt / mig).sqrt();
            c_igid = if sqid <= 0.0 { 0.0 } else { clip_both_f64(migid0 * sqig / sqid, 0.0, 1.0) };
            if shape.has_noi {
                (igig_active, c_shared) = (true, c_igid);
            }
        }
    }

    let shot_igcsx = 2.0 * QELE * igcs.abs();
    let shot_igcdx = 2.0 * QELE * igcd.abs();
    let shot_igsov = 2.0 * QELE * igsov.abs();
    let shot_igdov = 2.0 * QELE * igdov.abs();
    let shot_iavl = 2.0 * QELE * ((mavl + 1.0) * iimpact.abs());
    let jnoisex_s = 2.0 * QELE * ijun_s.abs();
    let jnoisex_d = 2.0 * QELE * ijun_d.abs();

    let (shot_igs, shot_igd, jnoise_s, jnoise_d) = if forward {
        (shot_igcsx + shot_igsov, shot_igcdx + shot_igdov, jnoisex_s, jnoisex_d + shot_iavl)
    } else {
        (shot_igcdx + shot_igsov, shot_igcsx + shot_igdov, jnoisex_s + shot_iavl, jnoisex_d)
    };

    let mut sfl_edge = 0.0;
    let mut sqid_edge = 0.0;
    if shape.swedge && p.betnedge_i > 0.0 && xgedge > 0.0 {
        let t1_e = 4.0 * dsqredge / p.gfedge2;
        let anoisedge = (t1_e + 1.0).sqrt() / ((t1_e + 1.1).sqrt() - 1.0);
        let cp = p.cox_over_q * p.phit;
        let n1edge = cp * anoisedge;
        let nm1edge = cp * (qmeffedge + anoisedge);
        let delta_n1edge = -cp * anoisedge * alphabmedge * qdseffedge;
        let ln_e = if delta_n1edge == 0.0 {
            0.0
        } else {
            real::ln(
                max_f64(nm1edge + 0.5 * delta_n1edge, 1.0e-100)
                    / max_f64(nm1edge - 0.5 * delta_n1edge, 1.0e-100),
            )
        };
        sfl_edge = (p.nfaedge_i - (p.nfbedge_i - p.nfcedge_i * n1edge) * n1edge) * ln_e
            + (p.nfbedge_i + p.nfcedge_i * (nm1edge - 2.0 * n1edge)) * delta_n1edge;
        sfl_edge = clip_low_f64(p.sfl_prefac_edge * ids_edge * dc.gvsatinv.v * sfl_edge / n1edge, 0.0);

        let h0edge = p.phit * (qmeffedge + anoisedge) / anoisedge;
        // The source keeps `phit1` in one variable, in which the calculation for the charges,
        // where there is one, has left its own by now.
        let phit1 = if own_calculation_ac(shape) {
            calculation_ac(p, shape, vgs, vds, vsb, vgb, vdb, vdsx, vsbstar_dc_tmp).phit1.v
        } else {
            dc.phit1.v
        };
        let t1edge = (phit1 / p.phit) * qmeffedge / (qmeffedge + anoisedge);
        let sqt2edge = -0.5 * ONE_SIXTH * p.phit * alphabmedge * qdseffedge / h0edge;
        let t2edge = sqt2edge * sqt2edge;
        let ah_dc = dc.alpha.v * dc.h.v;
        let redge = if ah_dc > 1.0e-10 { anoisedge * h0edge / ah_dc - 1.0 } else { 0.0 };
        let lcedge = clip_low_f64(1.0 - 12.0 * (redge * t2edge), 1.0e-20);
        let lcinv2edge = 1.0 / (lcedge * lcedge);
        let g_idealedge = p.betedge_i * p.phit * (qmeffedge + anoisedge) * fdl_dc * dc.gvsatinv.v;
        let midedge = g_idealedge
            * lcinv2edge
            * clip_low_f64(t1edge + 12.0 * t2edge - 24.0 * ((1.0 + t1edge) * t2edge * redge), 1.0e-40);
        sqid_edge = (p.ntedge * midedge).sqrt();
    }

    NoiseEval {
        idid_white: scale * sqid * sqid * (1.0 - c_shared * c_shared),
        sid: scale * sqid * sqid,
        c_igid,
        mig,
        igig_active,
        flicker: scale * sfl,
        ef: p.ef_i,
        shot_igs: scale * shot_igs,
        shot_igd: scale * shot_igd,
        jnoise_s: scale * jnoise_s,
        jnoise_d: scale * jnoise_d,
        siavl: scale * shot_iavl,
        flicker_edge: scale * sfl_edge,
        ef_edge: p.efedge_i,
        idid_edge_white: scale * sqid_edge * sqid_edge,
        rgate_white: scale * p.nt0 * p.ggate,
        rsource_white: scale * p.nt0 * p.gsource,
        rdrain_white: scale * p.nt0 * p.gdrain,
        rbulk_white: scale * p.nt0 * p.gbulk,
        rjuns_white: scale * p.nt0 * p.gjuns,
        rjund_white: scale * p.nt0 * p.gjund,
        rwell_white: scale * p.nt0 * p.gwell,
    }
}
