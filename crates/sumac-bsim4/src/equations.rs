//! The BSIM4.5 equations, for several transistors at once.
//!
//! Only values are written out; dual numbers supply the derivatives. Quantities
//! that depend on fewer voltages carry fewer derivatives until they are combined.
//! A few functions that occur several times give their own slope, where that is
//! more accurate or quicker than composing it.
//!
//! Exponentials, logarithms and powers are long chains of dependent operations.
//! The processor works on several at once if they are close together, so
//! independent ones come one after the other, as soon as their arguments are
//! known.
//!
//! Voltages are those of an NMOS with positive drain-source voltage: the caller
//! takes care of polarity and of which side acts as the drain.
//!
//! This file is part of the translation of the BSIM4 code of the UC Berkeley
//! BSIM Research Group; see `LICENSE-BSIM4` for the copyright notice and terms.

use crate::setup::{Channel, Junction, EPSSI, EXP_LIMIT, MAX_EXP, MIN_EXP};
use sumac_num::{Dual, Lane, LaneWith, MaskOps, SimdLane};

/// A lane that combines with all the dual numbers used here.
pub(crate) trait Real: SimdLane + LaneWith<Dual<Self, 0>> + LaneWith<Dual<Self, 1>> + LaneWith<Dual<Self, 2>> + LaneWith<Dual<Self, 3>> {}
impl<L> Real for L where L: SimdLane + LaneWith<Dual<L, 0>> + LaneWith<Dual<L, 1>> + LaneWith<Dual<L, 2>> + LaneWith<Dual<L, 3>> {}

/// A function of `Vgs`, `Vds` and `Vbs`, in this order.
pub(crate) type Gdb<L> = Dual<L, 3>;
/// A function of `Vds` and `Vbs`.
type Db<L> = Dual<L, 2>;

/// View a function of fewer voltages as one of all three.
trait Widen<L> {
    fn widen(self) -> Gdb<L>;
}
/// Function of `Vbs` only.
impl<L: Lane> Widen<L> for Dual<L, 1> {
    #[inline(always)]
    fn widen(self) -> Gdb<L> {
        let zero = L::splat(0.0);
        Dual { v: self.v, d: [zero, zero, self.d[0]] }
    }
}
/// Function of `Vds` and `Vbs`.
impl<L: Lane> Widen<L> for Dual<L, 2> {
    #[inline(always)]
    fn widen(self) -> Gdb<L> {
        Dual { v: self.v, d: [L::splat(0.0), self.d[0], self.d[1]] }
    }
}

/// `f(x)`, given `f` with its derivative at `x.v`.
#[inline(always)]
fn through<L: Lane, const N: usize>(f: Dual<L, 1>, x: Dual<L, N>) -> Dual<L, N> {
    x.chain(f.v, f.d[0])
}

/// `a + b Vds` for `a` and `b` that depend on `Vbs`.
#[inline(always)]
fn linear_in_vds<L: Lane>(a: Dual<L, 1>, b: Dual<L, 1>, vds: L) -> Db<L> {
    Dual { v: b.v.mul_add(vds, a.v), d: [b.v, b.d[0].mul_add(vds, a.d[0])] }
}

/// `1 + x`, bent so that it stays positive below `x = -0.5`.
#[inline(always)]
fn positive_from_half<L: Lane, const N: usize>(x: Dual<L, N>) -> Dual<L, N> {
    let k = L::splat;
    L::cond(x.v.is_ge(k(-0.5)), || x + k(1.0), || (x * k(3.0) + k(1.0)) / (x * k(8.0) + k(3.0)))
}

/// `1 + x`, bent so that it stays positive below `x = -0.9`.
#[inline(always)]
fn positive_from_tenth<L: Lane, const N: usize>(x: Dual<L, N>) -> Dual<L, N> {
    let k = L::splat;
    L::cond(x.v.is_ge(k(-0.9)), || x + k(1.0), || (x + k(0.8)) / (x * k(20.0) + k(17.0)))
}

/// `(t + sqrt(t^2 + c)) / 2`: the positive part of `t` with a corner that `c`
/// rounds off.
#[inline(always)]
fn positive_part<L: Lane, const N: usize>(t: Dual<L, N>, c: L) -> Dual<L, N> {
    let (v, root) = positive_part_and_root(t.v, c);
    t.chain(v, v / root)
}

/// [`positive_part`] with a rounding that depends on the voltages too.
#[inline(always)]
fn positive_part_varying<L: Lane, const N: usize>(t: Dual<L, N>, c: Dual<L, N>) -> Dual<L, N> {
    let (v, root) = positive_part_and_root(t.v, c.v);
    let inverse = root.recip();
    let (by_t, by_c) = (v * inverse, inverse * 0.25);
    Dual { v, d: std::array::from_fn(|i| t.d[i].mul_add(by_t, c.d[i] * by_c)) }
}

#[inline(always)]
fn positive_part_and_root<L: Lane>(t: L, c: L) -> (L, L) {
    let root = (t.sq() + c).sqrt();
    // Where `t` is negative the sum loses digits. This is the same without loss,
    // which matters most for the slope: it is the result divided by the root.
    let negative = c * 0.5 / (root - t);
    (L::select(t.is_lt(L::splat(0.0)), negative, (t + root) * 0.5), root)
}

/// The smaller solution `x` of `a x^2 / 2 - b x + c = 0`, for positive `b`.
#[inline(always)]
fn smaller_root<L: Lane, const N: usize>(a: Dual<L, N>, b: Dual<L, N>, c: Dual<L, N>) -> Dual<L, N> {
    let root = (b.v.sq() - a.v * c.v * 2.0).sqrt();
    // The reference has `(b - root) / a`, which loses all digits for small `a`.
    let x = c.v * 2.0 / (b.v + root);
    // Differentiate the equation: (b - a x) dx = x^2/2 da - x db + dc.
    let by_c = root.recip();
    let by_b = x * by_c;
    let by_a = by_b * x * 0.5;
    Dual { v: x, d: std::array::from_fn(|i| a.d[i].mul_add(by_a, c.d[i] * by_c) - b.d[i] * by_b) }
}

/// `exp`, constant beyond the cut-offs.
#[inline(always)]
fn cut_exp<L: Lane, const N: usize>(x: Dual<L, N>) -> Dual<L, N> {
    let k = L::splat;
    let (low, high) = (x.v.is_lt(k(-EXP_LIMIT)), x.v.is_gt(k(EXP_LIMIT)));
    let e = x.v.exp();
    let slope = L::select(low.or(high), k(0.0), e);
    x.chain(L::select(low, k(MIN_EXP), L::select(high, k(MAX_EXP), e)), slope)
}

/// `ln(1 + exp(x))`. Written out like this, not with a more accurate formula,
/// because deep below threshold the rounding of `1 + exp(x)` shows in the
/// result and has to be the same as in the reference.
#[inline(always)]
fn softplus<L: Lane, const N: usize>(x: Dual<L, N>) -> Dual<L, N> {
    let k = L::splat;
    let (low, high) = (x.v.is_lt(k(-EXP_LIMIT)), x.v.is_gt(k(EXP_LIMIT)));
    let e = L::select(low, k(MIN_EXP), x.v.exp());
    let sum = e + 1.0;
    // The slope below the cut-off is zero in the reference.
    let slope = L::select(low, k(0.0), L::select(high, k(1.0), e / sum));
    x.chain(L::select(high, x.v, sum.ln()), slope)
}

/// How strongly source and drain reach into a channel `x` characteristic
/// lengths long: `e / ((e - 1)^2 + tiny)` with `e = exp(x)`.
#[inline(always)]
pub(crate) fn short_channel<L: Lane, const N: usize>(x: Dual<L, N>) -> Dual<L, N> {
    let k = L::splat;
    let long = x.v.is_ge(k(EXP_LIMIT));
    let e = L::select(long, k(1.0), x.v).exp();
    let inverse = ((e - 1.0).sq() + e * (2.0 * MIN_EXP)).recip();
    let v = e * inverse;
    let slope = v * (k(1.0) - e.sq()) * inverse;
    x.chain(L::select(long, k(1.0 / (MAX_EXP - 2.0)), v), L::select(long, k(0.0), slope))
}

#[inline(always)]
fn is_zero<L: Lane>(x: L) -> L::Mask {
    x.is_ge(L::splat(0.0)).and(x.is_le(L::splat(0.0)))
}

/// Gate voltage after subtracting the drop across the depleted gate, against
/// the undiminished voltage.
#[inline(always)]
pub(crate) fn poly_depletion<L: Real>(c: &Channel<L>, vgs: L) -> Dual<L, 1> {
    let k = L::splat;
    let v = Dual::<L, 1>::input(vgs, 0);
    let over = v - c.poly_onset;
    let t4 = (over * (k(2.0) / c.poly_scale) + k(1.0)).sqrt();
    let t2 = over * k(2.0) / (t4 + k(1.0));
    let drop = t2.sq() * (k(0.5) / c.poly_scale);
    // At most the band gap.
    let depleted = v - (k(1.12) - positive_part(k(1.12 - 0.05) - drop, k(0.224)));
    Dual::select(vgs.is_gt(c.poly_onset), depleted, v)
}

/// Oxide capacitance per area including the distance of the charge from the
/// interface, against the voltage that attracts it.
#[inline(always)]
fn centroid<L: Real>(c: &Channel<L>, v: L) -> Dual<L, 1> {
    let k = L::splat;
    let t = (Dual::<L, 1>::input(v, 0) + c.centroid_onset) * c.centroid_scale;
    let depth = k(1.9e-9) / (t.powf(k(0.7)) + k(1.0));
    behind_oxide(c, depth)
}

/// Series connection of the oxide and a layer of silicon.
#[inline(always)]
fn behind_oxide<L: Real>(c: &Channel<L>, depth: Dual<L, 1>) -> Dual<L, 1> {
    c.coxp / (depth * (c.coxp / EPSSI) + L::splat(1.0))
}

/// Bias of the channel, seen from the side that acts as source.
#[derive(Clone, Copy)]
pub(crate) struct Bias<L> {
    pub vgs: L,
    pub vds: L,
    pub vbs: L,
}

/// What the channel does at one bias. Currents are per finger.
#[derive(Clone, Copy)]
pub(crate) struct Core<L> {
    /// Current from drain to source.
    pub id: Gdb<L>,
    /// Impact ionisation current from drain to body.
    pub isub: Gdb<L>,
    /// Channel conductance `id / vdseff` before the source-end velocity limit.
    pub ids: Gdb<L>,
    /// Transconductance parameter with bias-dependent mobility.
    pub beta: Gdb<L>,
    pub vth: L,
    pub vgsteff: L,
    pub vdsat: L,
    pub vdseff: L,
    pub ueff: L,
    /// Saturation voltage for a velocity-saturated channel.
    pub esat_l: L,
    /// Bulk charge factor, and the same without the influence of the body bias
    /// through `keta`, which is what flicker noise uses.
    pub abulk: L,
    pub abulk_unbiased: L,
    /// Depletion width under the gate.
    pub xdep: L,
    /// Series resistance that the current includes.
    pub rds: L,
    /// Gate voltage without the drop across the depleted layer of the gate, as a
    /// function of the gate voltage.
    pub vgs_eff: Dual<L, 1>,
    inner: Inner<L>,
}

/// Intermediate results shared by current and charge.
#[derive(Clone, Copy)]
struct Inner<L> {
    vbseff: Dual<L, 1>,
    vgst: Gdb<L>,
    /// Subthreshold slope factor times thermal voltage.
    swing: Gdb<L>,
    abulk0: Dual<L, 1>,
}

/// Drain and substrate current of the channel.
#[inline(always)]
pub(crate) fn channel<L: Real>(c: &Channel<L>, bias: Bias<L>, mobility_1: bool) -> Core<L> {
    let k = L::splat;
    let zero = k(0.0);

    let vgs_eff = poly_depletion(c, bias.vgs);

    // Body bias, kept smoothly between vbsc and 0.95 phi.
    let vbs = Dual::<L, 1>::input(bias.vbs, 0);
    let vb = positive_part(vbs - c.vbsc - k(0.001), c.vbsc * -0.004) + c.vbsc;
    let most = c.phi * 0.95;
    let vb = most - positive_part(most - vb - k(0.001), most * 0.004);
    let sqrt_phis = (c.phi - vb).sqrt();
    let xdep = sqrt_phis * c.xdep_scale;
    let sqrt_xdep = xdep.sqrt();

    // Threshold voltage.
    let theta0 = short_channel(c.short_length / (sqrt_xdep * positive_from_half(vb * c.short_bias)));
    let narrow = L::cond(
        is_zero(c.narrow_amount),
        || Dual::constant(zero),
        || short_channel(c.narrow_length / (sqrt_xdep * positive_from_half(vb * c.narrow_bias))) * c.narrow_amount,
    );
    let coupling = vb * c.etab + c.eta0;
    let coupling = L::cond(
        coupling.v.is_lt(k(1e-4)),
        || (k(2e-4) - coupling) / (k(3.0) - coupling * k(2e4)),
        || coupling,
    );
    let vth_long = sqrt_phis * c.vth_root + vb * c.vth_body - theta0 * c.short_amount - narrow + c.vth_const;
    let vth = linear_in_vds(vth_long, coupling * -c.dibl, bias.vds);

    // Subthreshold swing.
    let n = positive_from_half(linear_in_vds(
        c.n_depletion / xdep + (vb * c.n_coupling_body + c.n_coupling) * theta0 + c.n_const,
        theta0 * c.n_coupling_drain,
        bias.vds,
    ));
    let swing = n * c.vtm;

    // Pocket implants lower the threshold of long channels at high Vds.
    let vth = L::cond(
        c.pocket.is_gt(zero),
        || {
            let t0 = Db::input(bias.vds, 0) * -c.pocket_bias;
            let e = L::cond(t0.v.is_lt(k(-EXP_LIMIT)), || Dual::constant(k(MIN_EXP)), || t0.exp());
            vth + swing * ((e + k(1.0)) * (c.pocket / c.leff) + k(1.0)).ln()
        },
        || vth,
    );

    // Gate overdrive that turns smoothly into the subthreshold exponential.
    let vgst = Dual { v: vgs_eff.v - vth.v, d: [vgs_eff.d[0], -vth.d[0], -vth.d[1]] };
    let (vth3, swing) = (vth.widen(), swing.widen());
    let weak = cut_exp((c.voffcbn - vgst * (k(1.0) - c.mstar)) / swing);
    let strong = swing * softplus(vgst * c.mstar / swing);
    let vgsteff = strong / (n.widen() * weak * c.cox_over_cdep + c.mstar);
    let cox = through(centroid(c, vgsteff.v), vgsteff);
    let v2 = vgsteff + c.vtm * 2.0;

    // Channel width and series resistance.
    let root = sqrt_phis - c.sqrt_phi;
    let weff = c.weff - (vgsteff * c.dwg + (root * c.dwb).widen()) * k(2.0);
    let weff = L::cond(
        weff.v.is_lt(k(2e-8)),
        || (k(4e-8) - weff) * k(2e-8) / (k(6e-8) - weff * k(2.0)),
        || weff,
    );
    let rds = L::cond(
        is_zero(c.rds0).and(is_zero(c.rdswmin)),
        || Dual::constant(zero),
        || {
            let t = (vgsteff * c.prwg + k(1.0)).recip() + (root * c.prwb).widen();
            positive_part(t, k(0.01)) * c.rds0 + c.rdswmin
        },
    );

    // Bulk charge factor.
    let t1 = c.bulk_root / sqrt_phis + c.bulk_const;
    let t5 = c.leff / (sqrt_xdep * c.bulk_reach + c.leff);
    let abulk0 = t1 * (t5 * c.a0 + c.bulk_width) + k(1.0);
    let abulk = abulk0.widen() - (t1 * t5 * t5.sq() * (c.ags * c.a0)).widen() * vgsteff;
    let bend = positive_from_tenth(vb * c.keta).recip();
    let abulk0 = at_least_a_tenth(abulk0) * bend;
    let abulk_unbiased = at_least_a_tenth(abulk);
    let abulk = abulk_unbiased * bend.widen();

    // Mobility.
    let field = (vgsteff + vth3 * k(2.0)) / c.toxe;
    // If the threshold is negative, `field` is zero at one gate voltage, and the
    // current with it. That is a gap in the equations of version 4.5, which 4.6
    // closed.
    let coulomb = L::cond(
        is_zero(c.ud),
        || Dual::constant(zero),
        || {
            let positive_field = || (vgsteff + (vth3.sq() + k(1e-4)).sqrt() * k(2.0)) / c.toxe;
            (vth3 / L::cond(c.version_46.is_gt(zero), positive_field, || field)).sq() * c.ud
        },
    );
    let t5 = if mobility_1 {
        field * (field * c.ub + c.ua) * (vb * c.uc + k(1.0)).widen()
    } else {
        field * (field * c.ub + (vb * c.uc).widen() + c.ua)
    } + coulomb;
    let slowdown =
        L::cond(t5.v.is_ge(k(-0.8)), || t5 + k(1.0), || (t5 + k(0.6)) / (t5 * k(10.0) + k(7.0)));
    let ueff = c.u0 / slowdown;

    // Saturation voltage.
    let wr = weff * rds * (c.vsat * c.coxe);
    let esat_l = slowdown * (c.vsat * c.leff * 2.0 / c.u0);
    let lambda = L::cond(
        is_zero(c.a1),
        || Dual::constant(c.a2),
        || {
            // Approach the end value from the side given by the sign of a1.
            let up = c.a1.is_gt(zero);
            let room = L::select(up, k(1.0) - c.a2, c.a2);
            let t = positive_part(vgsteff * -c.a1.abs() + (room - 1e-4), room * 4e-4);
            Dual::select(up, k(1.0) - t, t)
        },
    );
    let two_over_lambda = k(2.0) / lambda;
    let vdsat = L::cond(
        is_zero(rds.v).and(lambda.v.is_ge(k(1.0))).and(lambda.v.is_le(k(1.0))),
        || esat_l * v2 / (abulk * esat_l + v2),
        || {
            let t9 = abulk * wr;
            let t0 = abulk * (t9 * k(2.0) - k(2.0) + two_over_lambda);
            let t1 = v2 * (two_over_lambda - k(1.0) + t9 * k(3.0)) + abulk * esat_l;
            let t2 = v2 * (esat_l + v2 * wr * k(2.0));
            smaller_root(t0, t1, t2)
        },
    );

    // Drain voltage that acts on the channel: Vds, limited to Vdsat.
    let vds = Gdb::input(bias.vds, 1);
    let vdseff = smooth_min(vds, vdsat, c.delta);
    let beyond = vds - vdseff;
    let scbe = avalanche(beyond, c.scbe_voltage);
    let ionisation =
        L::cond(c.ionisation.is_gt(zero), || avalanche(beyond, c.ionisation_voltage), || Dual::constant(zero));

    // Velocity overshoot.
    let esat = esat_l / c.leff;
    let esat_l = L::cond(
        is_zero(c.lambda),
        || esat_l,
        || {
            let t6 = beyond / (esat * c.litl) + k(1.0);
            esat_l * ((k(1.0) - k(2.0) / (t6.sq() + k(1.0))) * (c.lambda / c.leff) / ueff + k(1.0))
        },
    );

    // Version 4.5 goes on with the critical field without overshoot.
    let esat = Dual::select(c.version_46.is_gt(zero), esat_l / c.leff, esat);

    // Current without output conductance.
    let share = abulk / v2;
    let vasat = (esat_l + vdsat + wr * vgsteff * (k(1.0) - share * vdsat * k(0.5)) * k(2.0))
        / (two_over_lambda - k(1.0) + wr * abulk);
    let cox_w = cox * weff;
    let beta = ueff * cox_w / c.leff;
    let drive = beta * vgsteff * (k(1.0) - vdseff * share * k(0.5));
    let idl = drive / (vdseff / esat_l + k(1.0) + drive * rds);

    // Channel-length modulation, drain-induced barrier lowering, pocket
    // implants. Each contributes a factor 1 + (Vds - Vdseff) / VA; here all
    // Early voltages VA appear as reciprocals.
    let pocket = L::cond(c.fprout.is_gt(zero), || v2 / (v2 + c.fprout), || Dual::constant(k(1.0)));
    let gate_control =
        L::cond(is_zero(c.pvag), || Dual::constant(k(1.0)), || positive_from_tenth(vgsteff * c.pvag / esat_l));
    let modulation = L::cond(
        beyond.v.is_gt(k(1e-10)).and(c.clm_length.is_gt(zero)),
        || {
            let cclm = pocket * gate_control * (rds * idl + k(1.0)) * (vdsat / esat + c.leff) / c.clm_length;
            (cclm * beyond / vasat + k(1.0)).ln() / cclm + k(1.0)
        },
        || Dual::constant(k(1.0)),
    );
    let inverse_dibl = (share * vdsat + k(1.0)) / (v2 * gate_control)
        * (positive_from_tenth(vb * c.pdiblcb) * c.dibl_rout).widen();
    let inverse_dits = L::cond(
        c.dits.is_gt(zero),
        || {
            let t0 = Db::input(bias.vds, 0) * c.dits_drain;
            let e = L::cond(t0.v.is_gt(k(EXP_LIMIT)), || Dual::constant(k(MAX_EXP)), || t0.exp());
            (c.dits / (e * c.dits_length + k(1.0))).widen() / pocket
        },
        || Dual::constant(zero),
    );
    let idsa = idl * (beyond * inverse_dibl + k(1.0)) * (beyond * inverse_dits + k(1.0)) * modulation;

    // Impact ionisation, and its effect on the drain current.
    let isub = ionisation * c.ionisation * idsa * vdseff;
    let ids = idsa * (scbe * c.scbe_inverse_length + k(1.0));
    let id = ids * vdseff;

    // Velocity at the source end.
    let id = L::cond(
        c.v_limit.is_gt(zero),
        || {
            let v = id / (cox_w * vgsteff * c.v_limit);
            let v6 = v.sq() * v.sq().sq();
            let limited = id * ((v6 + k(1.0)).ln() * k(-1.0 / 6.0)).exp();
            // The reference does not limit a current against the voltage.
            Dual::select(id.v.is_gt(zero), limited, id)
        },
        || id,
    );

    Core {
        id,
        isub,
        ids,
        beta,
        vth: vth.v,
        vgsteff: vgsteff.v,
        vdsat: vdsat.v,
        vdseff: vdseff.v,
        ueff: ueff.v,
        esat_l: esat_l.v,
        abulk: abulk.v,
        abulk_unbiased: abulk_unbiased.v,
        xdep: xdep.v,
        rds: rds.v,
        vgs_eff,
        inner: Inner { vbseff: vb, vgst, swing, abulk0 },
    }
}

/// `x`, bent so that it stays positive below 0.1.
#[inline(always)]
fn at_least_a_tenth<L: Lane, const N: usize>(x: Dual<L, N>) -> Dual<L, N> {
    let k = L::splat;
    L::cond(x.v.is_lt(k(0.1)), || (-x + k(0.2)) / (x * k(-20.0) + k(3.0)), || x)
}

/// `x exp(-v0 / x)`, cut off where the exponential becomes negligible.
#[inline(always)]
fn avalanche<L: Real>(x: Gdb<L>, v0: L) -> Gdb<L> {
    let k = L::splat;
    let on = x.v.is_gt(v0 / EXP_LIMIT);
    let ratio = v0 / x.v;
    let e = (-ratio).exp();
    let (v, slope) = (x.v * L::select(on, e, k(MIN_EXP)), L::select(on, e * (ratio + 1.0), k(MIN_EXP)));
    x.chain(v, slope)
}

/// The smaller of `vds` and `limit`, rounded off over a distance set by `delta`.
/// Exactly zero at `vds = 0` and never above `vds`.
#[inline(always)]
fn smooth_min<L: Real>(vds: Gdb<L>, limit: Gdb<L>, delta: L) -> Gdb<L> {
    let zero = L::splat(0.0);
    let v = limit - positive_part_varying(limit - vds - delta, limit * (delta * 4.0));
    let off = is_zero(vds.v);
    Dual {
        v: L::select(off, zero, v.v.min(vds.v)),
        d: [L::select(off, zero, v.d[0]), v.d[1], L::select(off, zero, v.d[2])],
    }
}

/// Leakage that the gate field induces where it overlaps the drain, per finger,
/// from the drain to the body. Give the source's voltages for the leakage there.
///
/// `at_drain` tells which parameters count: those of the physical drain or of the
/// source. `field` is drain voltage minus effective gate voltage, `vbd` the bias
/// of the junction. The result is a function of these two.
#[inline(always)]
pub(crate) fn gate_induced_leakage<L: Real>(c: &Channel<L>, at_drain: L::Mask, field: L, vbd: L) -> Dual<L, 2> {
    let k = L::splat;
    let amount = L::select(at_drain, c.gidl, c.gisl);
    let t1 = (Dual::<L, 2>::input(field, 0) - L::select(at_drain, c.egidl, c.egisl)) / (c.toxe * 3.0);
    let vbd = Dual::<L, 2>::input(vbd, 1);
    let on = amount.is_gt(k(0.0)).and(t1.v.is_gt(k(0.0))).and(vbd.v.is_le(k(0.0)));
    L::cond(
        on,
        || {
            let t2 = L::select(at_drain, c.bgidl, c.bgisl) / t1;
            let e = L::cond(t2.v.is_lt(k(100.0)), || (-t2).exp(), || Dual::constant(k(3.720075976e-44)));
            let cube = -(vbd * vbd.sq());
            t1 * amount * e * (cube / (cube + L::select(at_drain, c.cgidl, c.cgisl)))
        },
        || Dual::constant(k(0.0)),
    )
}

/// Intrinsic charges of the whole device.
#[derive(Clone, Copy)]
pub(crate) struct Charges<L> {
    pub gate: Gdb<L>,
    pub drain: Gdb<L>,
    pub source: Gdb<L>,
    pub body: Gdb<L>,
}

/// Charge-thickness capacitance model.
#[inline(always)]
pub(crate) fn charges<L: Real>(c: &Channel<L>, core: &Core<L>, vds: L) -> Charges<L> {
    let k = L::splat;
    let zero = k(0.0);
    let Inner { vbseff, vgst, swing, abulk0 } = core.inner;
    let vgs_eff = core.vgs_eff;
    let area = c.cox_wl / c.coxe;

    // Overdrive for charge.
    let t0 = swing * c.noff;
    let vgc = t0 * softplus((vgst - c.voffcv) / t0);

    // Accumulation charge: depends on one voltage only.
    let vgb = Gdb { v: vgs_eff.v - vbseff.v, d: [vgs_eff.d[0], zero, -vbseff.d[0]] };
    let u = Dual::<L, 1>::input(vgb.v, 0);
    let vfbeff = c.vfbzb - positive_part(c.vfbzb - u - k(0.02), c.vfbzb.abs() * 0.08);
    // Depth of the charge, at most a Debye length.
    let depth = cut_exp((u - c.vfbzb) * c.debye_rate) * c.debye_length;
    let depth = c.debye_length
        - positive_part(c.debye_length - depth - c.debye_margin, c.debye_margin * c.debye_length * 4.0);
    let cox = behind_oxide(c, depth) * area;
    let accumulated = through(cox * (vfbeff - c.vfbzb), vgb);

    // Depletion charge.
    let t3 = through(u - vfbeff, vgb) - vgc;
    let depleted = L::cond(
        is_zero(c.k1ox),
        || Dual::constant(zero),
        || {
            let cox = through(cox, vgb);
            let half = c.k1ox * 0.5;
            L::cond(t3.v.is_lt(zero), || cox * t3, || cox * ((t3 + half.sq()).sqrt() - half) * c.k1ox)
        },
    );
    let fixed = accumulated + depleted;

    // Inversion charge. The surface potential still grows a little.
    let cox = through(centroid(c, vgc.v) * area, vgc);
    let v = Dual::<L, 1>::input(vgc.v, 0);
    let dphi = ((v + c.dphi_voltage) * v * c.dphi_scale + k(1.0)).ln() * c.vtm;
    let overdrive = through(positive_part_varying(v - dphi - k(0.001), v * k(0.004)), vgc);
    let bulk = (abulk0 * c.bulk_cv).widen();
    let vdsat = overdrive / bulk;
    let vd = smooth_min(Gdb::input(vds, 1), vdsat, k(0.02));
    let t0 = bulk * vd;
    let t2 = overdrive - t0 * k(0.5) + k(1e-20);
    let t3 = k(0.5) - t0 / (t2 * k(12.0));
    let inverted = cox * (overdrive - t0 * t3);
    let body = cox * (k(1.0) - bulk) * vd * t3;

    // The source's part of the channel charge: 40%, half or nothing.
    let even = c.split_50_50.is_gt(zero);
    let source = L::cond(
        c.split_0_100.is_gt(zero),
        || -(cox * (overdrive * k(0.5) + t0 * k(0.25) - t0.sq() / (t2 * k(24.0)))),
        || {
            L::cond(
                even,
                || inverted * k(-0.5),
                || {
                    let t = overdrive * (overdrive * (overdrive - t0 * k(4.0 / 3.0)) + t0.sq() * k(2.0 / 3.0))
                        - t0 * t0.sq() * k(2.0 / 15.0);
                    -(cox * t / (t2.sq() * k(2.0)))
                },
            )
        },
    );
    Charges {
        gate: inverted + fixed - body,
        body: body - fixed,
        source,
        drain: -(inverted + source),
    }
}

/// Charge of the carriers per gate area that makes the channel noise with `tnoimod = 0`:
/// (10.10) of the manual without `Wactive Lactive NF`.
///
/// The manual does not say which `Abulk` and which `Vdseff` it means there. With those of
/// the current the formula has a pole at `Abulk Vdseff = 2 Vgsteff`, which every transistor
/// comes to below threshold. So they have to be those of the charge model, where
/// `AbulkCV Vdseff` ends at `Vgsteff`, and with it the charge at two thirds of its value
/// without drain voltage. ngspice does the same.
#[inline(always)]
pub(crate) fn noise_charge<L: Real>(c: &Channel<L>, core: &Core<L>, vds: L) -> L {
    let k = L::splat;
    let bulk = core.inner.abulk0.v * c.bulk_cv;
    let t0 = bulk * smooth_min(Gdb::constant(vds), Gdb::constant(core.vgsteff / bulk), k(0.02)).v;
    let t2 = core.vgsteff - t0 * 0.5;
    centroid(c, core.vgsteff).v * (t2 + t0.sq() / (t2 * 12.0))
}

/// Charge between gate and lightly doped drain or source.
#[inline(always)]
pub(crate) fn overlap_charge<L: Real>(v: L, c0: L, light: L, kappa: L) -> Dual<L, 1> {
    let k = L::splat;
    let v = Dual::<L, 1>::input(v, 0);
    // Where the gate depletes the overlap region.
    let depleting = positive_part(-(v + k(0.02)), k(0.08));
    let t4 = (depleting * (k(4.0) / kappa) + k(1.0)).sqrt();
    v * (c0 + light) + (depleting - (t4 - k(1.0)) * (kappa * 0.5)) * light
}

/// Current of a junction, without the conductance `gmin` across it.
#[inline(always)]
pub(crate) fn junction_current<L: Real>(j: &Junction<L>, v: L) -> Dual<L, 1> {
    let k = L::splat;
    let low = v.is_lt(j.nvt * -EXP_LIMIT);
    let e = (v.min(j.vjm) / j.nvt).exp();
    let i = j.is * L::select(low, k(MIN_EXP), e);
    // Beyond `vjm` the exponential continues as its tangent.
    let slope = L::select(low, k(0.0), i / j.nvt);
    let current = L::select(low, i, i + (v - j.vjm).max(k(0.0)) * slope) - j.is;
    let forward = Dual { v: current, d: [slope] };
    let trap = |i: L, nvt: L, v0: L| {
        let v = Dual::<L, 1>::input(v, 0);
        let distance = v0 - v;
        let x = L::cond(
            distance.v.is_lt(v0 * 1e-3),
            || v * (k(-1e3) / nvt),
            || v * (-v0 / nvt) / distance,
        );
        let e = L::cond(x.v.is_gt(k(EXP_LIMIT)), || (x + k(1.0 - EXP_LIMIT)) * k(MAX_EXP), || cut_exp(x));
        (k(1.0) - e) * i
    };
    L::cond(
        is_zero(j.trap_bottom).and(is_zero(j.trap_side)).and(is_zero(j.trap_gate)),
        || forward,
        || {
            forward
                + trap(j.trap_bottom, j.trap_nvt_bottom, j.trap_v_bottom)
                + trap(j.trap_side, j.trap_nvt_side, j.trap_v_side)
                + trap(j.trap_gate, j.trap_nvt_gate, j.trap_v_gate)
        },
    )
}

/// What the breakdown of a junction adds to [`junction_current`], for the cards that
/// model it. (11.2) of the manual multiplies the forward current `is (exp(v / nvt) - 1)` by
/// `1 + xjbvs exp(-(bvs + v) / nvt)`. Multiplied out, the second term leaves
/// `is xjbvs (exp(-bvs / nvt) - exp(-(bvs + v) / nvt))`, which is zero without a voltage.
/// Beyond `break_limit` it continues as its tangent.
#[inline(always)]
pub(crate) fn breakdown_current<L: Real>(j: &Junction<L>, v: L) -> Dual<L, 1> {
    let at = v.max(j.break_limit);
    let current = |v: L| j.break_is * ((j.break_v + v) / -j.nvt).exp();
    let i = current(at);
    let slope = i / j.nvt;
    Dual { v: current(L::splat(0.0)) - i + (v - at) * slope, d: [slope] }
}

/// Depletion charge of a junction.
#[inline(always)]
pub(crate) fn junction_charge<L: Real>(j: &Junction<L>, v: L) -> Dual<L, 1> {
    let k = L::splat;
    L::cond(
        v.is_lt(k(0.0)),
        || {
            // c = c0 (1 - v/phi)^-m, integrated.
            let arg = [j.per_phi_bottom, j.per_phi_side, j.per_phi_gate].map(|p| k(1.0) - v * p);
            let [b, s, g] = arg.map(|a| a.ln());
            let shrink = [b * -j.m_bottom, s * -j.m_side, g * -j.m_gate].map(|x| x.exp());
            let part = |i: usize, c0: L, q0: L| Dual { v: q0 * (k(1.0) - arg[i] * shrink[i]), d: [c0 * shrink[i]] };
            part(0, j.c_bottom, j.q_bottom) + part(1, j.c_side, j.q_side) + part(2, j.c_gate, j.q_gate)
        },
        || Dual { v: v * (j.c_zero + v * 0.5 * j.c_slope), d: [j.c_zero + v * j.c_slope] },
    )
}

/// Conductance of the diffusion between terminal and channel, against
/// gate and body voltage relative to the inner node.
#[inline(always)]
pub(crate) fn external_conductance<L: Real>(c: &Channel<L>, vg: L, vb: L, r0: L, rmin: L, contact: L) -> Dual<L, 2> {
    let k = L::splat;
    let accumulation = positive_part(Dual::<L, 2>::input(vg, 0) - c.vfbsd, k(1e-4));
    let t = (accumulation * c.prwg + k(1.0)).recip() - Dual::<L, 2>::input(vb, 1) * c.prwb;
    let r = positive_part(t, k(0.01)) * r0 + rmin;
    contact / (r * contact + k(1.0))
}

/// Conductance between the gate and the channel below it, per finger.
#[inline(always)]
pub(crate) fn gate_conductance<L: Real>(c: &Channel<L>, core: &Core<L>) -> Gdb<L> {
    (core.beta * (c.xrcrg2 * c.vtm) + core.ids) * c.xrcrg1
}
