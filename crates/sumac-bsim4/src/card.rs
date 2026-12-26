//! Model cards: parameter names, their defaults, and which options are
//! supported.
//!
//! This file is part of the translation of the BSIM4 code of the UC Berkeley
//! BSIM Research Group; see `LICENSE-BSIM4` for the copyright notice and terms.

use sumac_circuit::{ModelCard, ModelKind};
use sumac_num::math::{ln, max};
use std::collections::HashMap;
use std::sync::OnceLock;

/// Declares a set of parameters: a struct with one field per parameter, an
/// index for each, and a table of defaults. Field names are netlist names.
macro_rules! parameters {
    ($(#[$doc:meta])* $Set:ident, $Id:ident, $DEFAULTS:ident { $($name:ident = $default:expr,)* }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug)]
        pub(crate) struct $Set<T> { $(pub $name: T,)* }

        #[allow(non_camel_case_types)]
        #[derive(Clone, Copy)]
        enum $Id { $($name,)* }

        impl $Id {
            const ALL: &'static [(&'static str, $Id)] = &[$((stringify!($name), $Id::$name),)*];
        }

        impl<T: Copy> $Set<T> {
            fn at(&mut self, id: $Id) -> &mut T {
                match id { $($Id::$name => &mut self.$name,)* }
            }
            pub fn map<U>(&self, f: impl Fn(T) -> U) -> $Set<U> {
                $Set { $($name: f(self.$name),)* }
            }
            fn zip<U: Copy, V>(&self, o: &$Set<U>, f: impl Fn(T, U) -> V) -> $Set<V> {
                $Set { $($name: f(self.$name, o.$name),)* }
            }
        }

        const $DEFAULTS: $Set<f64> = $Set { $($name: $default,)* };
    };
}

// Where a default depends on another parameter, on the polarity or on an option
// the table holds the NMOS value or a placeholder and `Card::new` sets the rest.
parameters! {
    /// Parameters with a single value.
    Plain, PlainId, PLAIN_DEFAULTS {
        // Oxide
        toxe = 30e-10, toxp = 0.0, toxm = 0.0, toxref = 30e-10, dtox = 0.0, epsrox = 3.9,
        // Drawn to effective size
        xl = 0.0, xw = 0.0,
        lint = 0.0, ll = 0.0, lln = 1.0, lw = 0.0, lwn = 1.0, lwl = 0.0,
        wint = 0.0, wl = 0.0, wln = 1.0, ww = 0.0, wwn = 1.0, wwl = 0.0,
        dlc = 0.0, llc = 0.0, lwc = 0.0, lwlc = 0.0,
        dwc = 0.0, wlc = 0.0, wwc = 0.0, wwlc = 0.0, dwj = 0.0,
        // Channel
        voffl = 0.0, pditsl = 0.0, lc = 5e-9, tnom = 0.0,
        // Resistances
        rdswmin = 0.0, rdwmin = 0.0, rswmin = 0.0, rsh = 0.0,
        rshg = 0.1, xgw = 0.0, xgl = 0.0, ngcon = 1.0,
        gbmin = 1e-12, rbdb = 50.0, rbpb = 50.0, rbsb = 50.0, rbps = 50.0, rbpd = 50.0,
        // Gate overlap
        cgdo = 0.0, cgso = 0.0, cgbo = 0.0, xpart = 0.0,
        // Diffusion geometry
        dmcg = 0.0, dmci = 0.0, dmdg = 0.0, dmcgt = 0.0,
        // Junctions
        jss = 1e-4, jsws = 0.0, jswgs = 0.0, njs = 1.0, xtis = 3.0, ijthsfwd = 0.1,
        jsd = 0.0, jswd = 0.0, jswgd = 0.0, njd = 0.0, xtid = 0.0, ijthdfwd = 0.0,
        ijthsrev = 0.1, xjbvs = 1.0, bvs = 10.0, ijthdrev = 0.0, xjbvd = 0.0, bvd = 0.0,
        cjs = 5e-4, cjsws = 5e-10, cjswgs = 0.0, cjd = 0.0, cjswd = 0.0, cjswgd = 0.0,
        mjs = 0.5, mjsws = 0.33, mjswgs = 0.0, mjd = 0.0, mjswd = 0.0, mjswgd = 0.0,
        pbs = 1.0, pbsws = 1.0, pbswgs = 0.0, pbd = 0.0, pbswd = 0.0, pbswgd = 0.0,
        tcj = 0.0, tcjsw = 0.0, tcjswg = 0.0, tpb = 0.0, tpbsw = 0.0, tpbswg = 0.0,
        jtss = 0.0, jtssws = 0.0, jtsswgs = 0.0, jtsd = 0.0, jtsswd = 0.0, jtsswgd = 0.0,
        njts = 20.0, njtssw = 20.0, njtsswg = 20.0, tnjts = 0.0, tnjtssw = 0.0, tnjtsswg = 0.0,
        xtss = 0.02, xtssws = 0.02, xtsswgs = 0.02, xtsd = 0.0, xtsswd = 0.0, xtsswgd = 0.0,
        vtss = 10.0, vtssws = 10.0, vtsswgs = 10.0, vtsd = 0.0, vtsswd = 0.0, vtsswgd = 0.0,
        // Mechanical stress and well proximity
        saref = 1e-6, sbref = 1e-6, wlod = 0.0, kvsat = 0.0,
        ku0 = 0.0, lku0 = 0.0, wku0 = 0.0, pku0 = 0.0, tku0 = 0.0, llodku0 = 0.0, wlodku0 = 0.0,
        kvth0 = 0.0, lkvth0 = 0.0, wkvth0 = 0.0, pkvth0 = 0.0, llodvth = 0.0, wlodvth = 0.0,
        stk2 = 0.0, lodk2 = 1.0, steta0 = 0.0, lodeta0 = 1.0,
        web = 0.0, wec = 0.0, scref = 1e-6,
        // Version 4.6: tunnelling at the drain junction apart from the source,
        // and how it grows in narrow transistors
        njtsd = 20.0, njtsswd = 20.0, njtsswgd = 20.0, tnjtsd = 0.0, tnjtsswd = 0.0, tnjtsswgd = 0.0,
        jtweff = 0.0,
        // Noise
        noia = 6.25e41, noib = 3.125e26, noic = 8.75e9, em = 4.1e7, ef = 1.0, lintnoi = 0.0,
        tnoia = 1.5, tnoib = 3.5, rnoia = 0.577, rnoib = 0.5164, ntnoi = 1.0,
    }
}

parameters! {
    /// Parameters that also vary with channel length and width: `name`, with
    /// `lname`, `wname` and `pname` multiplying 1/L, 1/W and 1/(L W).
    Binned, BinnedId, BINNED_DEFAULTS {
        // Threshold
        vth0 = 0.7, k1 = 0.0, k2 = 0.0, k3 = 80.0, k3b = 0.0, w0 = 2.5e-6, vfb = 0.0,
        gamma1 = 0.0, gamma2 = 0.0, vbx = 0.0, vbm = -3.0, xt = 1.55e-7,
        nsub = 6e16, ndep = 1.7e17, nsd = 1e20, ngate = 0.0, phin = 0.0, xj = 0.15e-6,
        dvt0 = 2.2, dvt1 = 0.53, dvt2 = -0.032, dvt0w = 0.0, dvt1w = 5.3e6, dvt2w = -0.032,
        lpe0 = 1.74e-7, lpeb = 0.0, dvtp0 = 0.0, dvtp1 = 0.0,
        eta0 = 0.08, etab = -0.07, dsub = 0.0, drout = 0.56,
        kt1 = -0.11, kt1l = 0.0, kt2 = 0.022,
        // Subthreshold
        cdsc = 2.4e-4, cdscb = 0.0, cdscd = 0.0, cit = 0.0, nfactor = 1.0,
        voff = -0.08, tvoff = 0.0, minv = 0.0,
        // Mobility and velocity
        u0 = 0.067, ua = 1e-9, ub = 1e-19, uc = -0.0465e-9, ud = 1e14,
        ute = -1.5, ua1 = 1e-9, ub1 = -1e-18, uc1 = -0.056e-9, ud1 = 0.0, up = 0.0, lp = 1e-8,
        vsat = 8e4, at = 3.3e4, a0 = 1.0, ags = 0.0, a1 = 0.0, a2 = 1.0,
        b0 = 0.0, b1 = 0.0, keta = -0.047, lambda = 0.0, vtl = 2e5, xn = 3.0,
        // Output resistance and substrate current
        delta = 0.01, pclm = 1.3, pdiblc1 = 0.39, pdiblc2 = 0.0086, pdiblcb = 0.0,
        pscbe1 = 4.24e8, pscbe2 = 1e-5, pvag = 0.0, fprout = 0.0, pdits = 0.0, pditsd = 0.0,
        alpha0 = 0.0, alpha1 = 0.0, beta0 = 0.0,
        agidl = 0.0, bgidl = 2.3e9, cgidl = 0.5, egidl = 0.8,
        // Version 4.6: the same at the source
        agisl = 0.0, bgisl = 2.3e9, cgisl = 0.5, egisl = 0.8,
        // Series resistance
        rdsw = 200.0, rdw = 100.0, rsw = 100.0, prwg = 1.0, prwb = 0.0, prt = 0.0,
        wr = 1.0, dwg = 0.0, dwb = 0.0,
        xrcrg1 = 12.0, xrcrg2 = 1.0,
        // Capacitance
        cgsl = 0.0, cgdl = 0.0, ckappas = 0.6, ckappad = 0.0, cf = 0.0,
        clc = 0.1e-6, cle = 0.6, acde = 1.0, moin = 15.0, noff = 1.0, voffcv = 0.0,
        // Well proximity
        kvth0we = 0.0, k2we = 0.0, ku0we = 0.0,
    }
}

/// Names that came with version 4.6. A card of version 4.5 cannot use them.
const SINCE_46: &[&str] = &[
    "njtsd", "njtsswd", "njtsswgd", "tnjtsd", "tnjtsswd", "tnjtsswgd", "jtweff", "ados", "bdos", "mtrlmod",
    "cvchargemod", "eot", "vddeot", "tempeot", "leffeot", "weffeot", "phig", "epsrgate", "easub", "epsrsub", "ni0sub",
    "bg0sub", "tbgasub", "tbgbsub", "voffcvl", "dlcigd",
];
/// The same, for names that also exist with `l`, `w` and `p` in front.
const BINNED_SINCE_46: &[&str] = &[
    "agisl", "bgisl", "cgisl", "egisl", "minvcv", "ucs", "ucste", "aigs", "bigs", "cigs", "aigd", "bigd", "cigd",
];

fn is_since_46(name: &str) -> bool {
    let binned = |n: &str| BINNED_SINCE_46.contains(&n);
    SINCE_46.contains(&name) || binned(name) || name.strip_prefix(['l', 'w', 'p']).is_some_and(binned)
}

/// Names that belong to BSIM4.5 or 4.6 but have no influence with the options supported
/// here: gate tunnelling, gate stacks other than oxide and polysilicon
/// (`mtrlmod 1`), `cvchargemod 1`, `mobmod 2/3`, `capmod 0/1`, `rbodymod 2`, `fnoimod 0`,
/// bin limits (the front end has chosen the bin) and operating limits that only produce
/// warnings.
const WITHOUT_EFFECT: &[&str] = &[
    "level", "lmin", "lmax", "wmin", "wmax", "dlcig",
    "kf", "af", "rbps0", "rbpsl", "rbpsw", "rbpsnf", "rbpd0", "rbpdl", "rbpdw", "rbpdnf", "rbpbx0",
    "rbpbxl", "rbpbxw", "rbpbxnf", "rbpby0", "rbpbyl", "rbpbyw", "rbpbynf", "rbsbx0", "rbsby0", "rbdbx0",
    "rbdby0", "rbsdbxl", "rbsdbxw", "rbsdbxnf", "rbsdbyl", "rbsdbyw", "rbsdbynf", "vgs_max", "vgd_max",
    "vgb_max", "vds_max", "vbs_max", "vbd_max", "vgsr_max", "vgdr_max", "vgbr_max", "vbsr_max", "vbdr_max",
    "eot", "vddeot", "tempeot", "leffeot", "weffeot", "phig", "epsrgate", "easub", "epsrsub", "ni0sub", "bg0sub",
    "tbgasub", "tbgbsub", "voffcvl", "dlcigd",
];
/// The same, for names that also exist with `l`, `w` and `p` in front.
const BINNED_WITHOUT_EFFECT: &[&str] = &[
    "aigc", "bigc", "cigc", "aigsd", "bigsd", "cigsd", "aigbacc", "bigbacc", "cigbacc", "aigbinv", "bigbinv",
    "cigbinv", "nigc", "nigbinv", "nigbacc", "ntox", "eigbinv", "pigcd", "poxedge", "vfbsdoff", "tvfbsdoff",
    "vfbcv", "eu", "minvcv", "ucs", "ucste", "aigs", "bigs", "cigs", "aigd", "bigd", "cigd",
];

/// Tables 12.1 and 12.2 of the manual. Every transistor can have its own value.
pub(crate) const GEOMODS: &[f64] = &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0];
pub(crate) const RGEOMODS: &[f64] = &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];

/// Model options: name, default, supported values.
const OPTIONS: &[(&str, f64, &[f64])] = &[
    ("mobmod", 0.0, &[0.0, 1.0]),
    ("capmod", 2.0, &[2.0]),
    ("diomod", 1.0, &[0.0, 1.0, 2.0]),
    ("rdsmod", 0.0, &[0.0, 1.0]),
    ("rgatemod", 0.0, &[0.0, 3.0]),
    ("rbodymod", 0.0, &[0.0, 1.0]),
    ("permod", 1.0, &[1.0]),
    ("geomod", 0.0, GEOMODS),
    ("rgeomod", 0.0, RGEOMODS),
    ("fnoimod", 1.0, &[1.0]),
    ("tnoimod", 0.0, &[0.0, 1.0]),
    ("igcmod", 0.0, &[0.0]),
    ("igbmod", 0.0, &[0.0]),
    ("acnqsmod", 0.0, &[0.0]),
    ("trnqsmod", 0.0, &[0.0]),
    ("tempmod", 0.0, &[0.0]),
    ("wpemod", 0.0, &[0.0, 1.0]),
    ("mtrlmod", 0.0, &[0.0]),
    ("cvchargemod", 0.0, &[0.0]),
    // Density of states, which moves the charge away from the interface.
    ("ados", 1.0, &[1.0]),
    ("bdos", 1.0, &[1.0]),
    ("binunit", 1.0, &[1.0, 2.0]),
    ("paramchk", 1.0, &[0.0, 1.0]),
];

#[derive(Clone, Copy)]
enum Slot {
    Plain(PlainId),
    /// Which term: base, 1/L, 1/W or 1/(L W).
    Binned(BinnedId, usize),
    Option(usize),
    Version,
    Nothing,
}

/// Every known name. Cards have some 360 entries, so looking names up one by
/// one in a hash table beats asking the card for each parameter.
fn slots() -> &'static HashMap<String, Slot> {
    static SLOTS: OnceLock<HashMap<String, Slot>> = OnceLock::new();
    SLOTS.get_or_init(|| {
        let mut all = HashMap::new();
        let mut add = |name: String, slot| {
            let old = all.insert(name, slot);
            debug_assert!(old.is_none(), "parameter listed twice");
        };
        for &(n, id) in PlainId::ALL {
            add(n.into(), Slot::Plain(id));
        }
        for (k, prefix) in ["", "l", "w", "p"].into_iter().enumerate() {
            for &(n, id) in BinnedId::ALL {
                add(format!("{prefix}{n}"), Slot::Binned(id, k));
            }
            add(format!("{prefix}vtho"), Slot::Binned(BinnedId::vth0, k));
            for n in BINNED_WITHOUT_EFFECT {
                add(format!("{prefix}{n}"), Slot::Nothing);
            }
        }
        for (k, &(n, ..)) in OPTIONS.iter().enumerate() {
            add(n.into(), Slot::Option(k));
        }
        for &n in WITHOUT_EFFECT {
            add(n.into(), Slot::Nothing);
        }
        add("version".into(), Slot::Version);
        all
    })
}

/// A parameter outside its range, its value and the one used instead.
pub(crate) type Repair = (&'static str, f64, f64);

/// A model card with all defaults filled in, before any geometry or
/// temperature is known.
#[derive(Clone, Debug)]
pub(crate) struct Card {
    /// +1 for NMOS, -1 for PMOS.
    pub sign: f64,
    pub p: Plain<f64>,
    /// Base value and the coefficients of 1/L, 1/W and 1/(L W).
    pub b: Binned<[f64; 4]>,
    pub given: Given,
    pub options: Options,
    /// Parameters that were outside their limits.
    pub repairs: Vec<Repair>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Options {
    /// The equations of version 4.6 instead of 4.5.
    pub version_46: bool,
    /// `mobmod = 1`: body bias scales the whole mobility degradation.
    pub mobility_1: bool,
    /// `rdsmod = 1`: bias-dependent resistors outside the channel.
    pub external_rds: bool,
    /// `rgatemod = 3`: resistive gate with a middle node.
    pub gate_network: bool,
    /// `rbodymod = 1`: five resistors in the substrate.
    pub body_network: bool,
    pub well_proximity: bool,
    pub junctions: Junctions,
    /// What lies beyond the outermost gates, and the contacts there.
    pub geomod: u8,
    pub rgeomod: u8,
    /// `tnoimod = 0`: channel noise from the charge in the channel.
    pub charge_noise: bool,
    /// `binunit = 1`: binning lengths are in micrometres.
    pub bins_in_um: bool,
    /// `paramchk = 1`: pull parameters that make the equations misbehave back
    /// into range.
    pub clamp: bool,
}

/// `diomod`: how the current of a junction goes on beyond the exponential.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Junctions {
    /// 0: breakdown in reverse, and no resistance limits the current.
    Resistanceless,
    /// 1: no breakdown, and a tangent forward of `ijthsfwd`.
    WithoutBreakdown,
    /// 2: breakdown, and tangents in both directions.
    Limited,
}

/// Whether parameters were given, where that matters beyond a default value.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Given {
    pub ndep: bool,
    pub gamma1: bool,
    pub gamma2: bool,
    pub vbx: bool,
    pub k1: bool,
    pub k2: bool,
    pub vfb: bool,
    pub vth0: bool,
}

/// Permittivity of vacuum as rounded by the reference.
pub(crate) const EPS0: f64 = 8.85418e-12;
/// Likewise pi.
#[allow(clippy::approx_constant)]
pub(crate) const PI: f64 = 3.141592654;

impl Card {
    pub fn new(card: &ModelCard, circuit_tnom: f64) -> Result<Card, String> {
        let nmos = match card.kind {
            ModelKind::Nmos => true,
            ModelKind::Pmos => false,
            _ => return Err(format!("model '{}' is not a MOSFET", card.name)),
        };
        let mut plain: Plain<Option<f64>> = PLAIN_DEFAULTS.map(|_| None);
        let mut binned: Binned<[Option<f64>; 4]> = BINNED_DEFAULTS.map(|_| [None; 4]);
        let mut options = [None; OPTIONS.len()];
        let mut version = None;
        for (name, value) in card.params.iter() {
            let Some(&slot) = slots().get(name.as_str()) else {
                return Err(format!("model '{}': unknown parameter '{name}'", card.name));
            };
            if !value.is_finite() {
                return Err(format!("model '{}': {name} is {value}", card.name));
            }
            match slot {
                Slot::Plain(id) => *plain.at(id) = Some(value),
                Slot::Binned(id, term) => binned.at(id)[term] = Some(value),
                Slot::Option(k) => options[k] = Some(value),
                Slot::Version => version = Some(value),
                Slot::Nothing => {}
            }
        }
        let version_46 = match version {
            Some(4.5) => false,
            // ngspice has one set of equations, those of 4.6.5, for all of them.
            Some(v) if (4.6..4.7).contains(&v) => true,
            Some(v) => {
                return Err(format!("model '{}': version = {v} is not supported (only 4.5 and 4.6 are)", card.name));
            }
            None => {
                let name = &card.name;
                return Err(format!("model '{name}': 'version' is not given; only versions 4.5 and 4.6 are supported"));
            }
        };
        if !version_46 {
            if let Some((name, _)) = card.params.iter().find(|(n, _)| is_since_46(n.as_str())) {
                return Err(format!("model '{}': '{name}' belongs to version 4.6, but the card says 4.5", card.name));
            }
        }
        let options = Options { version_46, ..read_options(&card.name, &options)? };

        // Dopings may be given per cubic metre; the thresholds are the reference's.
        for (doping, base_limit, term_limit) in [
            (&mut binned.ndep, 1e20, 1e20),
            (&mut binned.nsd, 1.000001e24, 1e23),
            (&mut binned.ngate, 1.000001e24, 1e23),
        ] {
            for (k, v) in doping.iter_mut().enumerate() {
                let limit = if k == 0 { base_limit } else { term_limit };
                *v = v.map(|v| if v > limit { v * 1e-6 } else { v });
            }
        }

        let mut p = plain.zip(&PLAIN_DEFAULTS, |g, d| g.unwrap_or(d));
        let mut b = binned.zip(&BINNED_DEFAULTS, |g, d| {
            [g[0].unwrap_or(d), g[1].unwrap_or(0.0), g[2].unwrap_or(0.0), g[3].unwrap_or(0.0)]
        });
        let given = Given {
            ndep: binned.ndep[0].is_some(),
            gamma1: binned.gamma1[0].is_some(),
            gamma2: binned.gamma2[0].is_some(),
            vbx: binned.vbx[0].is_some(),
            k1: binned.k1[0].is_some(),
            k2: binned.k2[0].is_some(),
            vfb: binned.vfb[0].is_some(),
            vth0: binned.vth0[0].is_some(),
        };

        // Defaults that follow other parameters. A drain junction defaults to
        // the source junction.
        macro_rules! default {
            ($($name:ident = $value:expr;)*) => { $(p.$name = plain.$name.unwrap_or($value);)* };
        }
        default! {
            toxp = p.toxe; toxm = p.toxe; tnom = circuit_tnom;
            llc = p.ll; lwc = p.lw; lwlc = p.lwl; wlc = p.wl; wwc = p.ww; wwlc = p.wwl;
            dlc = p.lint; dwc = p.wint; dwj = p.dwc; dmci = p.dmcg;
            jsd = p.jss; jswd = p.jsws; jswgd = p.jswgs; njd = p.njs; xtid = p.xtis; ijthdfwd = p.ijthsfwd;
            ijthdrev = p.ijthsrev; xjbvd = p.xjbvs; bvd = p.bvs;
            cjswgs = p.cjsws; mjswgs = p.mjsws; pbswgs = p.pbsws;
            cjd = p.cjs; cjswd = p.cjsws; cjswgd = p.cjswgs;
            mjd = p.mjs; mjswd = p.mjsws; mjswgd = p.mjswgs;
            pbd = p.pbs; pbswd = p.pbsws; pbswgd = p.pbswgs;
            jtsd = p.jtss; jtsswd = p.jtssws; jtsswgd = p.jtsswgs;
            xtsd = p.xtss; xtsswd = p.xtssws; xtsswgd = p.xtsswgs;
            vtsd = p.vtss; vtsswd = p.vtssws; vtsswgd = p.vtsswgs;
            njtsd = p.njts; njtsswd = p.njtssw; njtsswgd = p.njtsswg;
            tnjtsd = p.tnjts; tnjtsswd = p.tnjtssw; tnjtsswgd = p.tnjtsswg;
        }
        macro_rules! default_binned {
            ($($name:ident = $value:expr;)*) => { $(b.$name[0] = binned.$name[0].unwrap_or($value);)* };
        }
        default_binned! {
            dsub = b.drout[0]; ckappad = b.ckappas[0];
            cf = 2.0 * p.epsrox * EPS0 / PI * ln(1.0 + 0.4e-6 / p.toxe);
        }
        if !nmos {
            default! { noia = 6.188e40; noib = 1.5e25; }
            default_binned! { vth0 = -0.7; u0 = 0.025; }
        }
        if options.mobility_1 {
            default_binned! { uc = -0.0465; uc1 = -0.056; }
        }
        // Gate-induced leakage at the source is like that at the drain, term by
        // term, unless given.
        macro_rules! default_terms {
            ($($name:ident = $other:ident;)*) => {
                $(for k in 0..4 { b.$name[k] = binned.$name[k].unwrap_or(b.$other[k]); })*
            };
        }
        default_terms! { agisl = agidl; bgisl = bgidl; cgisl = cgidl; egisl = egidl; }
        if version_46 {
            default_binned! { ud = 0.0; }
        }
        // Both effects are off unless asked for by name.
        if binned.vtl[0].is_none() {
            b.vtl[0] = 0.0;
        }

        // Any two of toxe, toxp and dtox determine the third.
        match (plain.toxe, plain.toxp) {
            (Some(_), None) => p.toxp = p.toxe - p.dtox,
            (None, Some(_)) => p.toxe = p.toxp + p.dtox,
            _ => {}
        }
        for (name, v) in
            [("toxe", p.toxe), ("toxp", p.toxp), ("toxm", p.toxm), ("toxref", p.toxref), ("epsrox", p.epsrox)]
        {
            if v.is_nan() || v <= 0.0 {
                return Err(format!("model '{}': {name} = {v} must be positive", card.name));
            }
        }

        let coxe = p.epsrox * EPS0 / p.toxe;
        let overlap = |light: f64| match plain.dlc {
            Some(dlc) if dlc > 0.0 => dlc * coxe - light,
            _ => 0.6 * b.xj[0] * coxe,
        };
        default! {
            cgdo = overlap(b.cgdl[0]);
            cgso = overlap(b.cgsl[0]);
            cgbo = 2.0 * p.dwc * coxe;
        }

        let mut c = Card { sign: if nmos { 1.0 } else { -1.0 }, p, b, given, options, repairs: Vec::new() };
        c.clamp();
        Ok(c)
    }

    /// Limits that do not depend on geometry, whatever `paramchk` says. The
    /// reference clamps the overlap capacitances after it has used them for the
    /// first transistor size, so there the result depends on the order of the
    /// netlist. Here every size gets the clamped value.
    fn clamp(&mut self) {
        let p = &mut self.p;
        let repairs = &mut self.repairs;
        let mut limit = |name, v: &mut f64, used: f64| {
            if *v != used {
                repairs.push((name, *v, used));
                *v = used;
            }
        };
        macro_rules! limits {
            ($($($name:ident)+ => $within:expr;)+) => {
                $($(
                    let used = $within(p.$name);
                    limit(stringify!($name), &mut p.$name, used);
                )+)+
            };
        }
        let version_46 = self.options.version_46;
        let forward = |v: f64| if v > 0.0 { v } else if version_46 { 0.0 } else { 0.1 };
        limits! {
            pbs pbsws pbswgs pbd pbswd pbswgd => |v: f64| v.max(0.1);
            mjs mjsws mjswgs mjd mjswd mjswgd => |v: f64| v.min(0.99);
            ijthsfwd ijthdfwd => forward;
            cgdo cgso cgbo tnoia tnoib rnoia rnoib wlod lc => |v: f64| max(v, 0.0);
            kvsat => |v: f64| v.clamp(-1.0, 1.0);
        }
        if version_46 {
            limits! { cjsws cjswd jtweff => |v: f64| max(v, 0.0); }
        }
        if self.options.charge_noise {
            limits! { ntnoi => |v: f64| max(v, 0.0); }
        }
        // Note 8 of the appendix, for every version. ngspice makes those of 4.6 zero, which
        // moves the breakdown to 0 V.
        if self.options.junctions != Junctions::WithoutBreakdown {
            let or = |default: f64| move |v: f64| if v > 0.0 { v } else { default };
            limits! { bvs bvd => or(10.0); }
            if self.options.junctions == Junctions::Limited {
                limits! {
                    xjbvs xjbvd => or(1.0);
                    ijthsrev ijthdrev => or(0.1);
                }
            } else {
                limits! { xjbvs xjbvd => |v: f64| if v < 0.0 { 1.0 } else { v }; }
            }
        }
    }
}

fn read_options(model: &str, given: &[Option<f64>]) -> Result<Options, String> {
    let value = |name: &str| {
        let k = OPTIONS.iter().position(|o| o.0 == name).expect("listed option");
        given[k].unwrap_or(OPTIONS[k].1)
    };
    for &(name, default, supported) in OPTIONS {
        let v = value(name);
        if !supported.contains(&v) {
            let list = supported.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" or ");
            let k = OPTIONS.iter().position(|o| o.0 == name).expect("listed option");
            let source = if given[k].is_none() { format!(" (the default, {default})") } else { String::new() };
            return Err(format!("model '{model}': {name} = {v}{source} is not supported, only {list}"));
        }
    }
    Ok(Options {
        version_46: false,
        mobility_1: value("mobmod") == 1.0,
        external_rds: value("rdsmod") == 1.0,
        gate_network: value("rgatemod") == 3.0,
        body_network: value("rbodymod") == 1.0,
        well_proximity: value("wpemod") == 1.0,
        junctions: match value("diomod") {
            0.0 => Junctions::Resistanceless,
            1.0 => Junctions::WithoutBreakdown,
            _ => Junctions::Limited,
        },
        geomod: value("geomod") as u8,
        rgeomod: value("rgeomod") as u8,
        charge_noise: value("tnoimod") == 0.0,
        bins_in_um: value("binunit") == 1.0,
        clamp: value("paramchk") == 1.0,
    })
}
