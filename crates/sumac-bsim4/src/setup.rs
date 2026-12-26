//! Everything that depends on size and temperature but not on bias, computed
//! once per distinct transistor.
//!
//! All arithmetic here is plain `f64`. Variable names follow the BSIM4.5 manual
//! where it has a name for the quantity. Exponentials and logarithms are our own,
//! so that results are the same on every platform.
//!
//! This file is part of the translation of the BSIM4 code of the UC Berkeley
//! BSIM Research Group; see `LICENSE-BSIM4` for the copyright notice and terms.

use crate::card::{Binned, Card, Junctions, Repair, EPS0, PI};
use crate::equations;
use crate::geometry::{diffusions, resistances, Contacts};
use sumac_num::math::{exp, ln, max, min};
use sumac_num::{real, Dual, Lane, SimdLane};

/// Permittivity of silicon in F/m, elementary charge in C and Boltzmann's
/// constant over charge in V/K, as rounded by the reference.
pub(crate) const EPSSI: f64 = 1.03594e-10;
const Q: f64 = 1.60219e-19;
const K_OVER_Q: f64 = 8.617087e-5;
/// The reference uses these more exact values in poly depletion, noise and
/// voltage limiting.
pub(crate) const CHARGE: f64 = 1.6021766208e-19;
pub(crate) const BOLTZMANN: f64 = 1.38064852e-23;
pub(crate) const ZERO_CELSIUS: f64 = 273.15;

/// Exponentials are cut off beyond `exp(+-34)`.
pub(crate) const EXP_LIMIT: f64 = 34.0;
pub(crate) const MAX_EXP: f64 = 5.834617425e14;
pub(crate) const MIN_EXP: f64 = 1.713908431e-15;

/// Nothing limits the current of a junction with `diomod = 0`. So that no voltage on the
/// way to a solution overflows, its tangent still takes over, where the current is
/// `exp(100)` = 3e43 times the saturation current: far beyond any that means something.
const OUT_OF_REACH: f64 = 100.0;

/// One transistor as drawn: the instance parameters that shape it, and what the card
/// says where the device line may say something else. Lengths in metres. `None` where the
/// reference distinguishes "not given" from a value.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Drawn {
    pub l: f64,
    pub w: f64,
    pub nf: f64,
    pub source_area: Option<f64>,
    pub drain_area: Option<f64>,
    pub source_perimeter: Option<f64>,
    pub drain_perimeter: Option<f64>,
    /// Diffusion resistance in squares.
    pub source_squares: Option<f64>,
    pub drain_squares: Option<f64>,
    /// What lies beyond the outermost gates, and the contacts there.
    pub geomod: u8,
    pub rgeomod: u8,
    /// `min`: with an even number of fingers the source has fewer diffusions, not the
    /// drain.
    pub min_source: bool,
    /// Distance from the gate contact to the channel, and the number of gate contacts.
    pub xgw: f64,
    pub ngcon: f64,
    /// Gate edge to isolation edge on either side, and finger spacing.
    pub sa: f64,
    pub sb: f64,
    pub sd: Option<f64>,
    /// Distance to the well edge, or the three integrals derived from it.
    pub sc: Option<f64>,
    pub sca: Option<f64>,
    pub scb: Option<f64>,
    pub scc: Option<f64>,
    pub delvto: f64,
    pub mulu0: f64,
    /// Temperature in kelvin.
    pub temp: f64,
}

/// Bit patterns of the values that determine a set of constants, to find
/// transistors that can share one.
pub(crate) type Key = [u64; 20];

fn key(values: &[Option<f64>]) -> Key {
    let mut key = [0; 20];
    for (k, v) in values.iter().enumerate() {
        key[2 * k] = v.is_some() as u64;
        key[2 * k + 1] = v.map_or(0, f64::to_bits);
    }
    key
}

impl Drawn {
    /// Everything the channel depends on apart from the card.
    pub fn channel_key(&self) -> [Key; 2] {
        [
            key(&[Some(self.l), Some(self.w), Some(self.nf), Some(self.temp), Some(self.delvto), Some(self.mulu0)]),
            key(&[Some(self.sa), Some(self.sb), self.sd, self.sc, self.sca, self.scb, self.scc]),
        ]
    }
    /// Everything the junctions and resistors depend on apart from the card.
    pub fn edges_key(&self) -> [Key; 2] {
        [
            key(&[
                Some(self.l),
                Some(self.w),
                Some(self.nf),
                Some(self.temp),
                Some(self.geomod as f64),
                Some(self.rgeomod as f64),
                Some(self.min_source as u8 as f64),
                Some(self.xgw),
                Some(self.ngcon),
            ]),
            key(&[
                self.source_area,
                self.drain_area,
                self.source_perimeter,
                self.drain_perimeter,
                self.source_squares,
                self.drain_squares,
            ]),
        ]
    }
}

/// Declares a struct whose fields are all of type `T`: `f64` as computed here,
/// or one SIMD lane per transistor for evaluation.
macro_rules! constants {
    ($(#[$doc:meta])* $Set:ident { $($(#[$field_doc:meta])* $name:ident,)* }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug)]
        pub(crate) struct $Set<T> { $($(#[$field_doc])* pub $name: T,)* }

        impl<T: Copy> $Set<T> {
            /// Apply `f` to every field.
            pub fn map<U>(&self, f: impl Fn(T) -> U) -> $Set<U> {
                $Set { $($name: f(self.$name),)* }
            }
        }
        impl<L: SimdLane> $Set<L> {
            /// Collect one set per lane; `of(k)` is the set for lane `k`.
            pub fn gather<'a>(of: impl Fn(usize) -> &'a $Set<f64>) -> Self {
                $Set { $($name: L::from_fn(|k| of(k).$name),)* }
            }
        }
    };
}

constants! {
    /// The channel and gate of one kind of transistor.
    Channel {
        /// +1 for NMOS, -1 for PMOS.
        sign,
        nf,
        leff,
        weff,
        // Body bias
        /// Lowest body bias the equations are used at.
        vbsc,
        phi,
        sqrt_phi,
        /// Depletion width divided by the square root of the band bending.
        xdep_scale,
        // Threshold: Vth = const + root * sqrt(Phis) + body * Vbseff
        //            - short- and narrow-channel terms - drain-induced lowering
        vth_const,
        vth_root,
        vth_body,
        /// Channel length over the characteristic length at unit depletion width.
        short_length,
        short_bias,
        short_amount,
        narrow_length,
        narrow_bias,
        narrow_amount,
        eta0,
        etab,
        dibl,
        pocket,
        pocket_bias,
        // Subthreshold swing: contributions to n - 1
        n_depletion,
        n_coupling,
        n_coupling_body,
        n_coupling_drain,
        n_const,
        vtm,
        mstar,
        voffcbn,
        /// Oxide over depletion capacitance.
        cox_over_cdep,
        // Poly depletion
        poly_onset,
        poly_scale,
        // Width and series resistance
        dwg,
        dwb,
        prwg,
        prwb,
        rds0,
        rdswmin,
        // Bulk charge
        bulk_root,
        bulk_const,
        /// Twice the square root of the junction depth.
        bulk_reach,
        a0,
        ags,
        bulk_width,
        keta,
        // Mobility and velocity
        toxe,
        u0,
        ua,
        ub,
        uc,
        ud,
        vsat,
        coxe,
        a1,
        a2,
        delta,
        /// Velocity overshoot; zero when switched off.
        lambda,
        /// Source-end velocity limit times its transmission factor; zero when
        /// switched off.
        v_limit,
        // Charge centroid
        centroid_onset,
        centroid_scale,
        coxp,
        // Output resistance
        /// Zero when switched off, like the following three.
        fprout,
        pvag,
        clm_length,
        dibl_rout,
        pdiblcb,
        dits,
        dits_length,
        dits_drain,
        scbe_voltage,
        scbe_inverse_length,
        litl,
        // Impact ionisation and gate-induced leakage
        ionisation,
        ionisation_voltage,
        gidl,
        bgidl,
        cgidl,
        egidl,
        /// The same at the source.
        gisl,
        bgisl,
        cgisl,
        egisl,
        /// 1 for the equations of version 4.6, else zero.
        version_46,
        // Bias-dependent resistors outside the channel
        vfbsd,
        source_r0,
        source_rmin,
        drain_r0,
        drain_rmin,
        // Gate resistance
        xrcrg1,
        xrcrg2,
        // Charge
        cox_wl,
        vfbzb,
        /// Depth of the accumulation charge: Debye length, how fast it shrinks
        /// with voltage, and a small length that rounds the corner.
        debye_length,
        debye_rate,
        debye_margin,
        noff,
        voffcv,
        k1ox,
        dphi_voltage,
        dphi_scale,
        bulk_cv,
        /// 1 if the source takes all, half or 40% of the channel charge.
        split_0_100,
        split_50_50,
        // Gate overlap, all fingers
        cgdo,
        cgso,
        cgbo,
        cgdl,
        cgsl,
        ckappad,
        ckappas,
        // Limiting
        start_vgs,
        // Noise
        cit,
    }
}

constants! {
    /// One junction with its three parts: bottom, side wall at the isolation
    /// and side wall at the gate.
    Junction {
        is,
        /// Emission coefficient times thermal voltage.
        nvt,
        /// The exponential is continued by its tangent from here on.
        vjm,
        // Forward bias: capacitance at zero bias and its increase per volt
        c_zero,
        c_slope,
        // Reverse bias, for each part: capacitance at zero bias, reciprocal of
        // the built-in potential, grading and the scale of the charge
        c_bottom,
        c_side,
        c_gate,
        per_phi_bottom,
        per_phi_side,
        per_phi_gate,
        m_bottom,
        m_side,
        m_gate,
        q_bottom,
        q_side,
        q_gate,
        // Trap-assisted tunnelling
        trap_bottom,
        trap_side,
        trap_gate,
        trap_nvt_bottom,
        trap_nvt_side,
        trap_nvt_gate,
        trap_v_bottom,
        trap_v_side,
        trap_v_gate,
        /// Breakdown: the saturation current times `xjbvs`, the voltage, and where the
        /// tangent takes over. No current with `diomod = 1`.
        break_is,
        break_v,
        break_limit,
    }
}

constants! {
    /// Constant conductances around the intrinsic device.
    Resistors {
        drain,
        source,
        gate,
        body_db,
        body_pb,
        body_sb,
        body_ps,
        body_pd,
    }
}

/// What surrounds the channel. Kept apart because layouts often give each
/// transistor its own diffusion areas but use few channel sizes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Edges<T> {
    pub source: Junction<T>,
    pub drain: Junction<T>,
    pub resistors: Resistors<T>,
}

impl<T: Copy> Edges<T> {
    pub fn map<U>(&self, f: impl Fn(T) -> U + Copy) -> Edges<U> {
        Edges { source: self.source.map(f), drain: self.drain.map(f), resistors: self.resistors.map(f) }
    }
}
impl<L: SimdLane> Edges<L> {
    pub fn gather<'a>(of: impl Fn(usize) -> &'a Edges<f64>) -> Self {
        Edges {
            source: Junction::gather(|k| &of(k).source),
            drain: Junction::gather(|k| &of(k).drain),
            resistors: Resistors::gather(|k| &of(k).resistors),
        }
    }
}

/// `x^y` for `x >= 0`. Exact for the usual exponents 0 and 1.
fn pow(x: f64, y: f64) -> f64 {
    if y == 0.0 {
        1.0
    } else if y == 1.0 {
        x
    } else {
        exp(ln(x) * y)
    }
}

/// How strongly source and drain reach into a channel that is `x` characteristic
/// lengths long.
fn short_channel(x: f64) -> f64 {
    equations::short_channel(Dual::<f64, 0>::constant(x)).v
}

/// `exp`, continued linearly above and constant below the cut-off.
fn long_exp(x: f64) -> f64 {
    if x > EXP_LIMIT {
        MAX_EXP * (1.0 + x - EXP_LIMIT)
    } else if x < -EXP_LIMIT {
        MIN_EXP
    } else {
        exp(x)
    }
}

/// Temperature-dependent physics shared by channel and junctions.
struct Thermal {
    /// Thermal voltage at the nominal and at the device temperature.
    vtm0: f64,
    vtm: f64,
    ni: f64,
    /// Band gap over thermal voltage, nominal minus actual.
    gap_shift: f64,
    /// Band gap at nominal temperature, in units of `vtm`.
    gap: f64,
    ratio: f64,
    delta: f64,
}

impl Thermal {
    fn new(temp: f64, tnom: f64) -> Thermal {
        let gap = |t: f64| 1.16 - 7.02e-4 * t * t / (t + 1108.0);
        let (vtm0, vtm) = (K_OVER_Q * tnom, K_OVER_Q * temp);
        let t = tnom / 300.15;
        Thermal {
            vtm0,
            vtm,
            ni: 1.45e10 * t * t.sqrt() * exp(21.5565981 - gap(tnom) / (2.0 * vtm0)),
            gap_shift: gap(tnom) / vtm0 - gap(temp) / vtm,
            gap: gap(tnom) / vtm,
            ratio: temp / tnom,
            delta: temp - tnom,
        }
    }
}

/// Effective dimensions.
struct Size {
    /// Drawn length and finger width with `xl` and `xw` added.
    l_new: f64,
    w_new: f64,
    leff: f64,
    weff: f64,
    leff_cv: f64,
    weff_cv: f64,
    weff_cj: f64,
}

impl Size {
    fn new(card: &Card, g: &Drawn) -> Result<Size, String> {
        let p = &card.p;
        let l = g.l + p.xl;
        let w = g.w / g.nf + p.xw;
        if !(l > 0.0 && w > 0.0) {
            return Err(format!("length {l} or finger width {w} is not positive after adding xl and xw"));
        }
        // Each correction has a constant part and parts that shrink with size.
        let (t0, t1) = (pow(l, p.lln), pow(w, p.lwn));
        let trim_l = |a: f64, b: f64, c: f64| a / t0 + b / t1 + c / (t0 * t1);
        let (t2, t3) = (pow(l, p.wln), pow(w, p.wwn));
        let trim_w = |a: f64, b: f64, c: f64| a / t2 + b / t3 + c / (t2 * t3);
        let dw_cv = trim_w(p.wlc, p.wwc, p.wwlc);
        let s = Size {
            l_new: l,
            w_new: w,
            leff: l - 2.0 * (p.lint + trim_l(p.ll, p.lw, p.lwl)),
            weff: w - 2.0 * (p.wint + trim_w(p.wl, p.ww, p.wwl)),
            leff_cv: l - 2.0 * (p.dlc + trim_l(p.llc, p.lwc, p.lwlc)),
            weff_cv: w - 2.0 * (p.dwc + dw_cv),
            weff_cj: w - 2.0 * (p.dwj + dw_cv),
        };
        for (name, v) in [
            ("channel length", s.leff),
            ("channel width", s.weff),
            ("channel length for capacitance", s.leff_cv),
            ("channel width for capacitance", s.weff_cv),
            ("junction width", s.weff_cj),
        ] {
            if v.is_nan() || v <= 0.0 {
                return Err(format!("effective {name} is {v}"));
            }
        }
        Ok(s)
    }
}

/// Shifts from the stress of the isolation, which depends on how close it is.
struct Stress {
    vsat_factor: f64,
    vth0: f64,
    k2: f64,
    eta0: f64,
}

impl Stress {
    const NONE: Stress = Stress { vsat_factor: 1.0, vth0: 0.0, k2: 0.0, eta0: 0.0 };

    fn new(card: &Card, g: &Drawn, s: &Size, ratio: f64) -> Result<Stress, String> {
        let p = &card.p;
        let sd = g.sd.unwrap_or(2.0 * p.dmcg);
        if !(g.sa > 0.0 && g.sb > 0.0 && (g.nf == 1.0 || sd > 0.0)) {
            return Ok(Stress::NONE);
        }
        if !(p.saref > 0.0 && p.sbref > 0.0) {
            return Err(format!("saref = {} and sbref = {} must be positive", p.saref, p.sbref));
        }
        // The same small number the reference adds to keep both away from zero.
        const TINY: f64 = 1e-9;
        let size_term = |l_coeff: f64, w_coeff: f64, lw_coeff: f64, l_exp: f64, w_exp: f64| {
            let (tl, tw) = (pow(s.l_new, l_exp), pow(s.w_new + p.wlod, w_exp));
            1.0 + l_coeff / tl + w_coeff / tw + lw_coeff / (tl * tw)
        };
        let ku0 = size_term(p.lku0, p.wku0, p.pku0, p.llodku0, p.wlodku0) * (1.0 + p.tku0 * (ratio - 1.0)) + TINY;
        let kvth0 = size_term(p.lkvth0, p.wkvth0, p.pkvth0, p.llodvth, p.wlodvth);
        let kvth0 = (kvth0 * kvth0 + TINY).sqrt();

        let half = 0.5 * g.l;
        let reference = 1.0 / (p.saref + half) + 1.0 / (p.sbref + half);
        let (mut a, mut b) = (0.0, 0.0);
        for finger in 0..g.nf as usize {
            let shift = finger as f64 * (sd + g.l);
            a += 1.0 / g.nf / (g.sa + half + shift);
            b += 1.0 / g.nf / (g.sb + half + shift);
        }
        let actual = a + b;
        let off = actual - reference;
        let mobility = |inverse_distance: f64| p.ku0 / ku0 * inverse_distance;
        Ok(Stress {
            vsat_factor: (1.0 + p.kvsat * mobility(actual)) / (1.0 + p.kvsat * mobility(reference)),
            vth0: p.kvth0 / kvth0 * off,
            k2: p.stk2 / pow(kvth0, p.lodk2) * off,
            eta0: p.steta0 / pow(kvth0, p.lodeta0) * off,
        })
    }
}

/// Effective number that multiplies the well-proximity coefficients.
fn well_proximity(card: &Card, g: &Drawn, notes: &mut Vec<Repair>) -> f64 {
    let p = &card.p;
    let sc_ref = if p.scref > 0.0 { p.scref } else { 1e-6 };
    let mut repair = |name, v: f64, used: f64| {
        if v != used {
            notes.push((name, v, used));
        }
        used
    };
    let sc = g.sc.unwrap_or(0.0);
    let (sca, scb, scc) = if g.sca.is_none() && g.scb.is_none() && g.scc.is_none() && sc > 0.0 {
        repair("scref", p.scref, sc_ref);
        // Integrals over the finger width for a well edge at distance `sc`.
        let w = g.w / g.nf;
        let far = sc + w;
        let term = |a: f64, b: f64, decay: f64| {
            ((a * sc + b * sc_ref) * exp(-decay * sc / sc_ref) - (a * far + b * sc_ref) * exp(-decay * far / sc_ref))
                / w
        };
        (sc_ref * sc_ref / (sc * far), term(0.1, 0.01, 10.0), term(0.05, 0.0025, 20.0))
    } else {
        repair("sc", sc, max(sc, 0.0));
        let mut positive = |name, v: Option<f64>| v.map_or(0.0, |v| repair(name, v, max(v, 0.0)));
        (positive("sca", g.sca), positive("scb", g.scb), positive("scc", g.scc))
    };
    sca + p.web * scb + p.wec * scc
}

fn must(ok: bool, text: impl FnOnce() -> String) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(text())
    }
}

/// Prepare the channel of one distinct transistor. Errors name the parameter at
/// fault, and so do the notes about parameters that `paramchk = 1` changed.
pub(crate) fn prepare_channel(card: &Card, g: &Drawn, notes: &mut Vec<Repair>) -> Result<Channel<f64>, String> {
    let size = Size::new(card, g)?;
    let th = Thermal::new(g.temp, card.p.tnom + ZERO_CELSIUS);

    let (il, iw) = if card.options.bins_in_um {
        (1e-6 / size.leff, 1e-6 / size.weff)
    } else {
        (1.0 / size.leff, 1.0 / size.weff)
    };
    let mut b = card.b.map(|[base, l, w, lw]| base + l * il + w * iw + lw * il * iw);
    check(card, g, &size, &b)?;
    if card.options.clamp {
        clamp(&mut b, notes);
    }
    for (name, v) in [("ckappas", &mut b.ckappas), ("ckappad", &mut b.ckappad)] {
        if *v < 0.02 {
            notes.push((name, *v, 0.02));
            *v = 0.02;
        }
    }
    channel(card, g, &size, &th, &b, notes)
}

/// Prepare the junctions and resistors of one distinct transistor.
pub(crate) fn prepare_edges(card: &Card, g: &Drawn, notes: &mut Vec<Repair>) -> Result<Edges<f64>, String> {
    let size = Size::new(card, g)?;
    let th = Thermal::new(g.temp, card.p.tnom + ZERO_CELSIUS);
    must(g.ngcon == 1.0 || g.ngcon == 2.0, || format!("ngcon = {} must be 1 or 2", g.ngcon))?;
    Ok(Edges {
        source: junction(card, g, &size, &th, Side::Source, notes),
        drain: junction(card, g, &size, &th, Side::Drain, notes),
        resistors: resistors(card, g, &size, diffusion_resistances(card, g)?),
    })
}

/// Area of the gate for capacitance, all fingers, of a transistor whose channel exists.
pub(crate) fn gate_area(card: &Card, g: &Drawn) -> f64 {
    Size::new(card, g).map_or(0.0, |s| s.weff_cv * s.leff_cv * g.nf)
}

fn contacts(card: &Card) -> Contacts {
    let p = &card.p;
    Contacts { to_gate: p.dmcg - p.dmcgt, to_isolation: p.dmci, to_middle: p.dmdg - p.dmcgt }
}

/// Resistances of the source and the drain diffusion, by 12.2.2 of the manual: `nrs` and
/// `nrd` count if they are given, else the drawing does if `rgeomod` is not 0.
pub(crate) fn diffusion_resistances(card: &Card, g: &Drawn) -> Result<[f64; 2], String> {
    let sheet = card.p.rsh;
    let given = [g.source_squares, g.drain_squares];
    let drawn = if g.rgeomod == 0 || given.iter().all(|n| n.is_some()) {
        [0.0; 2]
    } else {
        let w = Size::new(card, g)?.weff_cj;
        resistances(g.geomod, g.rgeomod, g.nf, g.min_source, w, &contacts(card), sheet)?
    };
    Ok([0, 1].map(|k| given[k].map_or(drawn[k], |squares| sheet * squares)))
}

/// Values the equations cannot work with.
fn check(card: &Card, g: &Drawn, s: &Size, b: &Binned<f64>) -> Result<(), String> {
    let p = &card.p;
    for (name, v) in [
        ("ndep", b.ndep), ("nsub", b.nsub), ("nsd", b.nsd), ("xj", b.xj),
        ("pclm", b.pclm), ("moin", b.moin), ("acde", b.acde), ("noff", b.noff),
    ] {
        must(v > 0.0, || format!("{name} = {v} must be positive"))?;
    }
    for (name, v) in [
        ("ngate", b.ngate), ("dvt1", b.dvt1), ("dvt1w", b.dvt1w), ("dsub", b.dsub), ("delta", b.delta),
        ("drout", b.drout), ("fprout", b.fprout), ("pdits", b.pdits), ("pditsl", p.pditsl), ("clc", b.clc),
    ] {
        must(v >= 0.0, || format!("{name} = {v} must not be negative"))?;
    }
    must(b.ngate <= 1e25, || format!("ngate = {} is too high", b.ngate))?;
    for (name, v) in [("lpe0", b.lpe0), ("lpeb", b.lpeb)] {
        must(v >= -s.leff, || format!("{name} = {v} is below minus the channel length {}", s.leff))?;
    }
    for (name, v) in [("w0", b.w0), ("b1", b.b1)] {
        must(v != -s.weff, || format!("{name} = {v} cancels the channel width"))?;
    }
    must(2.0 * p.lintnoi < s.leff, || format!("lintnoi = {} is more than half the channel length", p.lintnoi))?;
    must(g.l + p.xl > p.xgl, || format!("xgl = {} is longer than the gate", p.xgl))?;
    for (name, v) in [
        ("vtss", p.vtss), ("vtsd", p.vtsd), ("vtssws", p.vtssws), ("vtsswd", p.vtsswd),
        ("vtsswgs", p.vtsswgs), ("vtsswgd", p.vtsswgd), ("njs", p.njs), ("njd", p.njd),
    ] {
        must(v > 0.0, || format!("{name} = {v} must be positive"))?;
    }
    Ok(())
}

/// Parameters that would give the equations poles or negative resistances. The
/// reference also announces that it raises `xn` to 3, but only after its last
/// use of it.
fn clamp(b: &mut Binned<f64>, notes: &mut Vec<Repair>) {
    let mut repair = |name, v: &mut f64, used: f64| {
        if *v != used {
            notes.push((name, *v, used));
            *v = used;
        }
    };
    if b.a2 > 1.0 {
        repair("a1", &mut b.a1, 0.0);
    }
    let a2 = b.a2.clamp(0.01, 1.0);
    repair("a2", &mut b.a2, a2);
    let prwg = max(b.prwg, 0.0);
    repair("prwg", &mut b.prwg, prwg);
}

fn channel(
    card: &Card,
    g: &Drawn,
    s: &Size,
    th: &Thermal,
    b: &Binned<f64>,
    notes: &mut Vec<Repair>,
) -> Result<Channel<f64>, String> {
    let (p, given, options, sign) = (&card.p, &card.given, &card.options, card.sign);
    let Size { leff, weff, leff_cv, weff_cv, weff_cj, .. } = *s;
    let ratio = th.ratio;
    let warm = ratio - 1.0;
    let coxe = p.epsrox * EPS0 / p.toxe;
    let coxp = p.epsrox * EPS0 / p.toxp;

    // Mobility, velocity and resistance against temperature.
    let ua = b.ua + b.ua1 * warm;
    let ub = b.ub + b.ub1 * warm;
    let uc = b.uc + b.uc1 * warm;
    let ud = b.ud + b.ud1 * warm;
    let vsat = b.vsat - b.at * warm;
    let u0 = if b.u0 > 1.0 { b.u0 / 1e4 } else { b.u0 };
    let u0 = u0 * (1.0 - b.up * exp(-leff / b.lp)) * pow(ratio, b.ute);
    must(u0 > 0.0, || format!("mobility u0 is {u0} at this size and temperature"))?;
    must(vsat > 0.0, || format!("vsat is {vsat} at this size and temperature"))?;
    let per_width = 1.0 / (pow(weff_cj * 1e6, b.wr) * g.nf);
    let r_shift = b.prt * warm;
    let mut rds0 = (b.rdsw + r_shift) * g.nf * per_width;
    let mut rdswmin = (p.rdswmin + r_shift) * g.nf * per_width;
    if options.clamp {
        // Not even its temperature coefficient turns a negative `rdsw` into a
        // resistance.
        rds0 = if b.rdsw < 0.0 { 0.0 } else { max(rds0, 0.0) };
        rdswmin = max(rdswmin, 0.0);
    }
    let external_rds = options.external_rds;
    for (name, r) in [("rdsw", b.rdsw + r_shift), ("rdswmin", p.rdswmin + r_shift)] {
        must(options.clamp || external_rds || r >= 0.0, || {
            format!("{name} = {r} is negative at this size and temperature (paramchk = 1 would make it zero)")
        })?;
        if r < 0.0 && !external_rds {
            notes.push((name, r, 0.0));
        }
    }
    if options.clamp && !external_rds && b.rdsw < 0.0 && b.rdsw + r_shift >= 0.0 {
        notes.push(("rdsw", b.rdsw, 0.0));
    }
    // The reference makes these zero whatever `paramchk` says.
    let mut outside = |name, r: f64| {
        let r = r + r_shift;
        if external_rds && r < 0.0 {
            notes.push((name, r, 0.0));
        }
        max(r, 0.0) * per_width
    };
    let mut external = [outside("rsw", b.rsw), outside("rswmin", p.rswmin), outside("rdw", b.rdw), outside("rdwmin", p.rdwmin)];
    if external_rds {
        (rds0, rdswmin) = (0.0, 0.0);
    } else {
        external = [0.0; 4];
    }

    // Doping, potentials, depletion widths.
    let ndep = if !given.ndep && given.gamma1 { 3.01248e22 * (b.gamma1 * coxe).sq() } else { b.ndep };
    let phi = th.vtm0 * ln(ndep / th.ni) + b.phin + 0.4;
    must(phi > 0.0, || format!("surface potential is {phi}"))?;
    let sqrt_phi = phi.sqrt();
    let q_ndep = Q * ndep * 1e6;
    let xdep0 = (2.0 * EPSSI / q_ndep).sqrt() * sqrt_phi;
    let litl = if options.version_46 { 3.0 * 3.9 / p.epsrox * b.xj * p.toxe } else { 3.0 * b.xj * p.toxe }.sqrt();
    let vbi = th.vtm0 * ln(b.nsd * ndep / (th.ni * th.ni));
    let cdep0 = (q_ndep * EPSSI / 2.0 / phi).sqrt();
    let ldeb = (EPSSI * th.vtm0 / q_ndep).sqrt() / 3.0;
    let acde = b.acde * pow(ndep / 2e16, -0.25);
    let mstar = 0.5 + real::atan(b.minv) / PI;
    let vfbsd = if b.ngate > 0.0 { th.vtm0 * ln(b.ngate / b.nsd) } else { 0.0 };
    let voff = b.voff * (1.0 + b.tvoff * th.delta);

    // Body effect, given directly or through the doping profile.
    let mut vbm = b.vbm;
    let (k1, k2) = if given.k1 || given.k2 {
        (if given.k1 { b.k1 } else { 0.53 }, if given.k2 { b.k2 } else { -0.0186 })
    } else {
        vbm = -vbm.abs();
        let vbx = if given.vbx { b.vbx } else { phi - 7.7348e-4 * ndep * b.xt * b.xt };
        let vbx = -vbx.abs();
        let gamma1 = if given.gamma1 { b.gamma1 } else { 5.753e-12 * ndep.sqrt() / coxe };
        let gamma2 = if given.gamma2 { b.gamma2 } else { 5.753e-12 * b.nsub.sqrt() / coxe };
        let t0 = gamma1 - gamma2;
        let t1 = (phi - vbx).sqrt() - sqrt_phi;
        let t2 = (phi * (phi - vbm)).sqrt() - phi;
        let k2 = t0 * t1 / (2.0 * t2 + vbm);
        (gamma2 - 2.0 * k2 * (phi - vbm).sqrt(), k2)
    };
    let (vfb, vth0) = match (given.vfb, given.vth0) {
        (true, true) => (b.vfb, b.vth0),
        (true, false) => (b.vfb, sign * (b.vfb + phi + k1 * sqrt_phi)),
        (false, true) => (sign * b.vth0 - phi - k1 * sqrt_phi, b.vth0),
        (false, false) => (-1.0, sign * (-1.0 + phi + k1 * sqrt_phi)),
    };
    let k1ox = k1 * p.toxe / p.toxm;

    // Geometry terms of the threshold.
    let factor1 = (EPSSI / (p.epsrox * EPS0) * p.toxe).sqrt();
    let short_length = b.dvt1 * leff / factor1;
    let narrow_length = b.dvt1w * weff * leff / factor1;
    let sqrt_xdep0 = xdep0.sqrt();
    let narrow = p.toxe * phi / (weff + b.w0);
    let lpe0 = k1ox * ((1.0 + b.lpe0 / leff).sqrt() - 1.0) * sqrt_phi;
    let kt1 = (b.kt1 + b.kt1l / leff) * warm;
    let reach = leff / (EPSSI / (p.epsrox * EPS0) * p.toxe * xdep0).sqrt();
    let vfbzb_shift = -b.dvt0w * short_channel(narrow_length / sqrt_xdep0) * (vbi - phi)
        - b.dvt0 * short_channel(short_length / sqrt_xdep0) * (vbi - phi)
        + b.k3 * narrow
        + lpe0
        + kt1
        - phi
        - k1 * sqrt_phi;

    // Layout effects.
    let stress = Stress::new(card, g, s, ratio)?;
    let vsat = vsat * stress.vsat_factor;
    let (mut vth0, mut k2) = (vth0 + stress.vth0, k2 + stress.k2);
    let eta0 = b.eta0 + stress.eta0;
    if options.well_proximity {
        let sc = well_proximity(card, g, notes);
        vth0 += b.kvth0we * sc;
        k2 += b.k2we * sc;
    }
    vth0 += g.delvto;
    let vfb = vfb + sign * g.delvto;
    // BSIM4 also scales mobility with stress and well proximity (ku0, ku0we).
    // ngspice computes those factors, then overwrites the result with this line,
    // and SKY130 parameters were in use with that behaviour.
    let u0 = u0 * g.mulu0;
    must(u0 > 0.0, || format!("mulu0 = {} must be positive", g.mulu0))?;

    let k2ox = k2 * p.toxe / p.toxm;
    let vbsc = if k2 < 0.0 { (0.9 * (phi - (0.5 * k1 / k2).sq())).clamp(-30.0, -3.0) } else { -30.0 };
    let vbsc = vbsc.min(vbm);
    let lpeb = (1.0 + b.lpeb / leff).sqrt();
    let centroid_onset = max(4.0 * (sign * vth0 - vfb - phi), 0.0);

    // Velocity limits are off unless their unbinned value is given and positive.
    let v_limit = if card.b.vtl[0] > 0.0 {
        let t0 = leff / (b.xn * leff + p.lc);
        b.vtl * (1.0 - t0) / (1.0 + t0)
    } else {
        0.0
    };
    let lambda = if card.b.lambda[0] > 0.0 { b.lambda } else { 0.0 };
    // The reference uses these as they come and divides by zero at some voltage.
    let at_size = "at this size makes the current infinite at some voltages";
    must(lambda >= 0.0, || format!("lambda = {lambda} {at_size}; it must not be negative"))?;
    must(b.a2 > 0.0, || format!("a2 = {} {at_size}; it must be positive (paramchk = 1 would make it 0.01)", b.a2))?;
    // Binning can turn this one negative. It then means no effect, not a
    // negative output conductance.
    let dibl_rout = b.pdiblc1 * short_channel(b.drout * reach) + b.pdiblc2;
    let dibl_rout = if dibl_rout > MIN_EXP { dibl_rout } else { 0.0 };
    let poly = b.ngate > 1e18 && b.ngate < 1e25;
    // Version 4.6 takes a negative `pscbe1` for no effect.
    let scbe = b.pscbe2 > 0.0 && b.pscbe1 >= 0.0;
    must(scbe || b.pscbe2 <= 0.0 || options.version_46, || {
        format!("pscbe1 = {} {at_size}; it must not be negative", b.pscbe1)
    })?;
    let ionisation = b.alpha0 + b.alpha1 * leff;
    let ionises = ionisation > 0.0 && b.beta0 > 0.0;
    let gidl = b.agidl > 0.0 && b.bgidl > 0.0 && b.cgidl > 0.0;
    let gisl = b.agisl > 0.0 && b.bgisl > 0.0 && b.cgisl > 0.0;

    Ok(Channel {
        sign,
        nf: g.nf,
        leff,
        weff,
        vbsc,
        phi,
        sqrt_phi,
        xdep_scale: xdep0 / sqrt_phi,
        vth_const: sign * vth0 - k1 * sqrt_phi * lpeb + b.k3 * narrow + lpe0 + kt1,
        vth_root: k1ox * lpeb,
        vth_body: b.k3b * narrow - k2ox + b.kt2 * warm,
        short_length,
        short_bias: b.dvt2,
        short_amount: b.dvt0 * (vbi - phi),
        narrow_length,
        narrow_bias: b.dvt2w,
        narrow_amount: b.dvt0w * (vbi - phi),
        eta0,
        etab: b.etab,
        dibl: short_channel(b.dsub * reach),
        pocket: b.dvtp0,
        pocket_bias: b.dvtp1,
        n_depletion: b.nfactor * EPSSI / coxe,
        n_coupling: b.cdsc / coxe,
        n_coupling_body: b.cdscb / coxe,
        n_coupling_drain: b.cdscd / coxe,
        n_const: b.cit / coxe,
        vtm: th.vtm,
        mstar,
        voffcbn: voff + p.voffl / leff,
        cox_over_cdep: coxe / cdep0,
        // Without a finite gate doping the onset is out of reach.
        poly_onset: if poly { vfb + phi } else { 1e30 },
        poly_scale: if poly { 1e6 * CHARGE * EPSSI * b.ngate / (coxe * coxe) } else { 1.0 },
        dwg: b.dwg,
        dwb: b.dwb,
        prwg: b.prwg,
        prwb: b.prwb,
        rds0,
        rdswmin,
        bulk_root: 0.5 * k1ox * lpeb,
        bulk_const: k2ox - b.k3b * narrow,
        bulk_reach: 2.0 * b.xj.sqrt(),
        a0: b.a0,
        ags: b.ags,
        bulk_width: b.b0 / (weff + b.b1),
        keta: b.keta,
        toxe: p.toxe,
        u0,
        ua,
        ub,
        uc,
        ud,
        vsat,
        coxe,
        a1: b.a1,
        a2: b.a2,
        delta: b.delta,
        lambda,
        v_limit,
        centroid_onset,
        centroid_scale: 1.0 / (2e8 * p.toxp),
        coxp,
        fprout: b.fprout * leff.sqrt(),
        pvag: b.pvag,
        clm_length: b.pclm * litl,
        dibl_rout,
        pdiblcb: b.pdiblcb,
        dits: b.pdits,
        dits_length: 1.0 + p.pditsl * leff,
        dits_drain: b.pditsd,
        scbe_voltage: if scbe { b.pscbe1 * litl } else { 0.0 },
        scbe_inverse_length: if scbe { b.pscbe2 / leff } else { 0.0 },
        litl,
        ionisation: if ionises { ionisation / leff } else { 0.0 },
        ionisation_voltage: if ionises { b.beta0 } else { 1.0 },
        gidl: if gidl { b.agidl * weff_cj } else { 0.0 },
        bgidl: b.bgidl,
        cgidl: if gidl { b.cgidl } else { 1.0 },
        egidl: b.egidl,
        gisl: if gisl { b.agisl * weff_cj } else { 0.0 },
        bgisl: b.bgisl,
        cgisl: if gisl { b.cgisl } else { 1.0 },
        egisl: b.egisl,
        version_46: if options.version_46 { 1.0 } else { 0.0 },
        vfbsd,
        source_r0: external[0],
        source_rmin: external[1],
        drain_r0: external[2],
        drain_rmin: external[3],
        xrcrg1: b.xrcrg1,
        xrcrg2: b.xrcrg2,
        // A negative xpart switches the intrinsic charges off.
        cox_wl: if p.xpart < 0.0 { 0.0 } else { coxe * weff_cv * leff_cv * g.nf },
        vfbzb: vfbzb_shift + sign * vth0,
        debye_length: ldeb,
        debye_rate: acde / (1e8 * p.toxp),
        debye_margin: 1e-3 * p.toxp,
        noff: b.noff,
        voffcv: b.voffcv,
        k1ox,
        dphi_voltage: if k1ox > 0.0 { 2.0 * k1ox * sqrt_phi } else { sqrt_phi },
        dphi_scale: 1.0 / (b.moin * th.vtm * if k1ox > 0.0 { k1ox * k1ox } else { 0.25 }),
        bulk_cv: 1.0 + pow(b.clc / leff_cv, b.cle),
        split_0_100: if p.xpart > 0.5 { 1.0 } else { 0.0 },
        split_50_50: if p.xpart == 0.5 { 1.0 } else { 0.0 },
        cgdo: (p.cgdo + b.cf) * weff_cv * g.nf,
        cgso: (p.cgso + b.cf) * weff_cv * g.nf,
        cgbo: p.cgbo * leff_cv * g.nf,
        cgdl: weff_cv * b.cgdl * g.nf,
        cgsl: weff_cv * b.cgsl * g.nf,
        ckappad: b.ckappad,
        ckappas: b.ckappas,
        start_vgs: sign * vth0 + 0.1,
        cit: b.cit,
    })
}

enum Side {
    Source,
    Drain,
}

fn junction(card: &Card, g: &Drawn, s: &Size, th: &Thermal, side: Side, notes: &mut Vec<Repair>) -> Junction<f64> {
    let p = &card.p;
    let [default_source, default_drain] = diffusions(g.geomod, g.nf, g.min_source, s.weff_cj, &contacts(card));
    let gate_edge = s.weff_cj * g.nf;
    let source = matches!(side, Side::Source);
    let (default, area, perimeter) = if source {
        (default_source, g.source_area, g.source_perimeter)
    } else {
        (default_drain, g.drain_area, g.drain_perimeter)
    };
    let area = area.unwrap_or(default.area);
    // A given perimeter includes the edge along the gate. One that is shorter leaves no side
    // wall, in every version. This departs from the reference on purpose, which goes on with
    // a negative length for 4.5. That wall counts in forward bias only, and one with more
    // capacitance per metre than the edge along the gate makes the junction's negative there:
    // the body behind its resistors runs away, to thousands of volts. The subcircuits of
    // SKY130 hand on `ps = pd = 0` where nobody gives them, so it is a common case.
    //
    // Nobody is told where area and perimeter are both 0. That says that no junction counts
    // here, and is meant so: the 20 V transistors of SKY130 have diodes in its place, and a
    // netlist from a layout counts a diffusion that two transistors share for one of them.
    let cut = perimeter.filter(|p| *p < gate_edge);
    let short = cut.filter(|p| (*p, area) != (0.0, 0.0));
    let perimeter = perimeter.map_or(default.perimeter, |p| max(p - gate_edge, 0.0));
    let version_46 = card.options.version_46;
    let perimeter = if version_46 { max(perimeter, 0.0) } else { perimeter };

    let pick = |s: f64, d: f64| if source { s } else { d };
    let named = |s: &'static str, d: &'static str| if source { s } else { d };
    let side_wall = [pick(p.cjsws, p.cjswd), pick(p.jsws, p.jswd), pick(p.jtssws, p.jtsswd)];
    if let Some(given) = short.filter(|_| side_wall.iter().any(|v| *v != 0.0)) {
        notes.push((named("ps", "pd"), given, gate_edge));
    }
    let (nj, xti, ijth) = (pick(p.njs, p.njd), pick(p.xtis, p.xtid), pick(p.ijthsfwd, p.ijthdfwd));
    // The limits below hold whatever `paramchk` says.
    let mut limit = |name: &'static str, v: f64, used: f64| {
        if v != used {
            notes.push((name, v, used));
        }
        used
    };

    // Saturation current.
    let warm = exp((th.gap_shift + xti * ln(th.ratio)) / nj);
    let mut hot = |name, j: f64| limit(name, j * warm, max(j * warm, 0.0));
    let is = if area <= 0.0 && perimeter <= 0.0 {
        if version_46 { 0.0 } else { 1e-14 }
    } else {
        area * hot(named("jss", "jsd"), pick(p.jss, p.jsd))
            + perimeter * hot(named("jsws", "jswd"), pick(p.jsws, p.jswd))
            + gate_edge * hot(named("jswgs", "jswgd"), pick(p.jswgs, p.jswgd))
    };
    let is = max(is, 0.0);
    let nvt = th.vtm * nj;
    let junctions = card.options.junctions;
    let vjm = match junctions {
        _ if is <= 0.0 => 0.0,
        Junctions::Resistanceless => nvt * OUT_OF_REACH,
        _ => nvt * ln(1.0 + ijth / is),
    };

    // Breakdown. The tangent begins where the current is `ijthsrev`, of which the
    // saturation current is a part.
    let (xjbv, break_v, ijth) = (pick(p.xjbvs, p.xjbvd), pick(p.bvs, p.bvd), pick(p.ijthsrev, p.ijthdrev));
    let (break_is, break_limit) = match junctions {
        _ if is <= 0.0 => (0.0, 0.0),
        Junctions::WithoutBreakdown => (0.0, 0.0),
        Junctions::Resistanceless => (is * xjbv, -break_v - nvt * OUT_OF_REACH),
        Junctions::Limited => {
            let ijth = limit(named("ijthsrev", "ijthdrev"), ijth, if ijth > is { ijth } else { 10.0 * is });
            (is * xjbv, min(-break_v - nvt * ln((ijth / is - 1.0) / xjbv), 0.0))
        }
    };

    // Capacitance and built-in potential against temperature. Where the card
    // has no capacitance or a negative one, the reference leaves zero without
    // a word.
    let (c_bottom, c_side, c_gate) = (pick(p.cjs, p.cjd), pick(p.cjsws, p.cjswd), pick(p.cjswgs, p.cjswgd));
    let mut cap = |name, c: f64, tc: f64| match (tc * th.delta >= -1.0, c > 0.0) {
        (true, _) => c * (1.0 + tc * th.delta),
        (false, true) => limit(name, c * (1.0 + tc * th.delta), 0.0),
        (false, false) => 0.0,
    };
    let caps = [
        cap(named("cjs", "cjd"), c_bottom, p.tcj) * area,
        cap(named("cjsws", "cjswd"), c_side, p.tcjsw) * perimeter,
        cap(named("cjswgs", "cjswgd"), c_gate, p.tcjswg) * gate_edge,
    ];
    let mut potential = |name, pb: f64, tp: f64| {
        let v = pb - tp * th.delta;
        if v < 0.01 {
            limit(name, v, 0.01)
        } else {
            v
        }
    };
    let parts = [
        (caps[0], potential(named("pbs", "pbd"), pick(p.pbs, p.pbd), p.tpb), pick(p.mjs, p.mjd)),
        (caps[1], potential(named("pbsws", "pbswd"), pick(p.pbsws, p.pbswd), p.tpbsw), pick(p.mjsws, p.mjswd)),
        (caps[2], potential(named("pbswgs", "pbswgd"), pick(p.pbswgs, p.pbswgd), p.tpbswg), pick(p.mjswgs, p.mjswgd)),
    ];
    // Below version 4.6 a card may give a part a negative capacitance per length.
    // Like the reference, let it count in forward bias only.
    let [bottom, side, gate] = parts.map(|(c, phi, m)| (max(c, 0.0), 1.0 / phi, m, max(c, 0.0) * phi / (1.0 - m)));

    // Trap-assisted tunnelling. Where the area is 0 and no side wall is left of a perimeter
    // that was too short, nobody has given a junction. It does not leak along the gate then,
    // as it has no saturation current from there above. The reference comes to the same where
    // side wall and gate edge leak alike: its wall of negative length takes the current away
    // again. The foundry's own results for GF180 have none either. From version 4.6 on the
    // reference has no such wall, and the current is there.
    let no_junction = cut.is_some() && area <= 0.0 && !version_46;
    let trap = |j: f64, xt: f64, size: f64| j * long_exp(xt * th.gap * (th.ratio - 1.0)) * size;
    let trap_nvt = |n: f64, tn: f64| th.vtm0 * n * (1.0 + tn * (th.ratio - 1.0));
    let trap_edge = if no_junction { 0.0 } else { gate_edge * ((p.jtweff / s.weff_cj).sqrt() + 1.0) };
    Junction {
        is,
        nvt,
        vjm,
        c_zero: parts.iter().map(|&(c, ..)| c).sum(),
        c_slope: parts.iter().map(|&(c, phi, m)| c * m / phi).sum(),
        c_bottom: bottom.0,
        c_side: side.0,
        c_gate: gate.0,
        per_phi_bottom: bottom.1,
        per_phi_side: side.1,
        per_phi_gate: gate.1,
        m_bottom: bottom.2,
        m_side: side.2,
        m_gate: gate.2,
        q_bottom: bottom.3,
        q_side: side.3,
        q_gate: gate.3,
        trap_bottom: trap(pick(p.jtss, p.jtsd), pick(p.xtss, p.xtsd), area),
        trap_side: trap(pick(p.jtssws, p.jtsswd), pick(p.xtssws, p.xtsswd), perimeter),
        trap_gate: trap(pick(p.jtsswgs, p.jtsswgd), pick(p.xtsswgs, p.xtsswgd), trap_edge),
        trap_nvt_bottom: trap_nvt(pick(p.njts, p.njtsd), pick(p.tnjts, p.tnjtsd)),
        trap_nvt_side: trap_nvt(pick(p.njtssw, p.njtsswd), pick(p.tnjtssw, p.tnjtsswd)),
        trap_nvt_gate: trap_nvt(pick(p.njtsswg, p.njtsswgd), pick(p.tnjtsswg, p.tnjtsswgd)),
        trap_v_bottom: pick(p.vtss, p.vtsd),
        trap_v_side: pick(p.vtssws, p.vtsswd),
        trap_v_gate: pick(p.vtsswgs, p.vtsswgd),
        break_is,
        break_v,
        break_limit,
    }
}

/// A node exists between terminal and channel only if there is a resistance; its
/// value then never drops below a milliohm.
fn resistors(card: &Card, g: &Drawn, s: &Size, [source, drain]: [f64; 2]) -> Resistors<f64> {
    let p = &card.p;
    let diffusion = |r: f64| if r > 0.0 { 1.0 / r } else { 1e3 };
    let body = |r: f64| if r < 1e-3 { 1e3 } else { p.gbmin + 1.0 / r };
    let gate = p.rshg * (g.xgw + s.weff_cj / 3.0 / g.ngcon) / (g.ngcon * g.nf * (s.l_new - p.xgl));
    Resistors {
        gate: if gate > 0.0 { 1.0 / gate } else { 1e3 },
        drain: diffusion(drain),
        source: diffusion(source),
        body_db: body(p.rbdb),
        body_pb: body(p.rbpb),
        body_sb: body(p.rbsb),
        body_ps: body(p.rbps),
        body_pd: body(p.rbpd),
    }
}

#[cfg(test)]
mod tests {
    use super::pow;

    #[test]
    fn powers() {
        assert_eq!(pow(3e-7, 1.0), 3e-7);
        assert_eq!((pow(0.0, 0.0), pow(0.0, 0.6), pow(2.0, 0.0)), (1.0, 0.0, 1.0));
        for (x, y) in [(1.2, -1.5), (1e-6, 0.98), (7.3, 2.5), (1e-14, 1.05)] {
            assert!((pow(x, y) / f64::powf(x, y) - 1.0).abs() < 1e-14);
        }
        assert!(pow(-1.0, 0.5).is_nan());
    }
}
