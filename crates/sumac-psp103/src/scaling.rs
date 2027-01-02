//! Geometry scaling, binning (`SWGEO = 0, 1, 2`), mechanical stress, well
//! proximity, temperature scaling and JUNCAP 200 initialization for PSP 103.8.2.
//!
//! Translated from `PSP103_module.include`, `PSP103_scaling.include` and
//! `PSP103_macrodefs.include`; see `LICENSE-PSP103` for the copyright notice
//! and terms of NXP Semiconductors, Delft University of Technology, and CEA.

use crate::card::{instance_value, InstanceDefaults, ModelParams};
use crate::juncap::{init_juncap_sides, JuncapSide};
use crate::macros::*;
use sumac_circuit::Device;
use sumac_num::real;

/// Parameters read from one `N...` PSP 103 device instance line.
#[derive(Clone, Copy, Debug)]
pub struct InstanceParams {
    pub l: f64,
    pub w: f64,
    pub sa: f64,
    pub sb: f64,
    pub sd: f64,
    pub sca: f64,
    pub scb: f64,
    pub scc: f64,
    pub sc: f64,
    pub nf: f64,
    pub ngcon: f64,
    pub xgw: f64,
    pub nrs: f64,
    pub nrd: f64,
    pub jw: f64,
    pub delvto: f64,
    pub factuo: f64,
    pub delvtoedge: f64,
    pub factuoedge: f64,
    pub absource: f64,
    pub lssource: f64,
    pub lgsource: f64,
    pub abdrain: f64,
    pub lsdrain: f64,
    pub lgdrain: f64,
    pub as_: f64,
    pub ps: f64,
    pub ad: f64,
    pub pd: f64,
    pub mult: f64,
    pub trise: f64,
    pub dta: f64,
    pub ifactor: f64,
    pub cfactor: f64,
    /// SPICE instance multiplier `m=` (defaults to `1.0`; distinct from `mult=`).
    pub m_factor: f64,
    /// Explicit SPICE `temp=` override in Celsius, if given on the instance.
    pub temp_c: Option<f64>,
    pub off: bool,
    pub ic: [f64; 3],
}

impl InstanceParams {
    pub fn from_defaults(d: &InstanceDefaults) -> Self {
        Self {
            l: d.l,
            w: d.w,
            sa: d.sa,
            sb: d.sb,
            sd: d.sd,
            sca: d.sca,
            scb: d.scb,
            scc: d.scc,
            sc: d.sc,
            nf: d.nf,
            ngcon: d.ngcon,
            xgw: d.xgw,
            nrs: d.nrs,
            nrd: d.nrd,
            jw: d.jw,
            delvto: d.delvto,
            factuo: d.factuo,
            delvtoedge: d.delvtoedge,
            factuoedge: d.factuoedge,
            absource: d.absource,
            lssource: d.lssource,
            lgsource: d.lgsource,
            abdrain: d.abdrain,
            lsdrain: d.lsdrain,
            lgdrain: d.lgdrain,
            as_: d.as_,
            ps: d.ps,
            ad: d.ad,
            pd: d.pd,
            mult: d.mult,
            trise: d.trise,
            dta: d.dta,
            ifactor: d.ifactor,
            cfactor: d.cfactor,
            m_factor: 1.0,
            temp_c: None,
            off: false,
            ic: [0.0; 3],
        }
    }

    pub fn read(dev: &Device, defaults: &InstanceDefaults) -> Result<Self, String> {
        let mut p = Self::from_defaults(defaults);
        for (name, v) in dev.params.iter() {
            if !v.is_finite() {
                return Err(format!("{name} is {v}"));
            }
            let name = name.as_str();
            let ranged = || instance_value(name, v);
            match name {
                "l" => p.l = ranged()?,
                "w" => p.w = ranged()?,
                "sa" => p.sa = v,
                "sb" => p.sb = v,
                "sd" => p.sd = v,
                "sca" => p.sca = ranged()?,
                "scb" => p.scb = ranged()?,
                "scc" => p.scc = ranged()?,
                "sc" => p.sc = v,
                "nf" => p.nf = ranged()?,
                "ngcon" => p.ngcon = ranged()?,
                "xgw" => p.xgw = v,
                "nrs" => p.nrs = v,
                "nrd" => p.nrd = v,
                "jw" => p.jw = ranged()?,
                "delvto" | "delvt0" => p.delvto = v,
                "factuo" => p.factuo = ranged()?,
                "delvtoedge" => p.delvtoedge = v,
                "factuoedge" => p.factuoedge = ranged()?,
                "absource" => p.absource = ranged()?,
                "lssource" => p.lssource = ranged()?,
                "lgsource" => p.lgsource = ranged()?,
                "abdrain" => p.abdrain = ranged()?,
                "lsdrain" => p.lsdrain = ranged()?,
                "lgdrain" => p.lgdrain = ranged()?,
                "as" => p.as_ = ranged()?,
                "ps" => p.ps = ranged()?,
                "ad" => p.ad = ranged()?,
                "pd" => p.pd = ranged()?,
                "mult" => p.mult = ranged()?,
                "trise" | "dtemp" => p.trise = v,
                "dta" => p.dta = v,
                "ifactor" => p.ifactor = ranged()?,
                "cfactor" => p.cfactor = ranged()?,
                "m" => p.m_factor = v,
                "temp" => p.temp_c = Some(v),
                "off" => p.off = v != 0.0,
                "icvds" => p.ic[0] = v,
                "icvgs" => p.ic[1] = v,
                "icvbs" => p.ic[2] = v,
                other => return Err(format!("unknown parameter '{other}'")),
            }
        }
        if p.m_factor < 0.0 {
            return Err(format!("m = {} must not be negative", p.m_factor));
        }
        Ok(p)
    }
}

/// Structural options and internal-node presence shared by a [`Batch`](crate::batch::Batch).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Shape {
    pub is_pmos: bool,
    pub swigate: u8,
    pub swimpact: bool,
    pub swgidl: bool,
    pub swnud: u8,
    pub swedge: bool,
    pub swdelvtac: bool,
    pub swqsat: bool,
    pub swqpart: bool,
    pub swfix: bool,
    pub swjuncap: bool,
    pub swjunexp: bool,
    pub has_rg: bool,
    pub has_rse: bool,
    pub has_rde: bool,
    pub has_rwell: bool,
    pub has_rbulk: bool,
    pub has_rjuns: bool,
    pub has_rjund: bool,
    pub has_noi: bool,
}

/// All bias-independent instance constants after geometry, stress, WPE and
/// temperature scaling.
#[derive(Clone, Copy, Debug)]
pub struct ScaledParams<T> {
    pub chnl_type: T,
    pub mult_i: T,
    pub m_factor: T,
    pub scale_i: T,
    pub sqrt_scale_i: T,

    pub tkd: T,
    pub phit: T,
    pub inv_phit: T,
    pub phita: T,
    pub inv_phita: T,
    pub nt0: T,
    pub nt: T,
    pub ntedge: T,
    /// 1 for noise that gate and channel share (`swign = 1`), else 0.
    pub swign: T,

    pub vfb_t: T,
    pub phib_dc: T,
    pub sqrt_phib_dc: T,
    pub g_0_dc: T,
    pub phix_dc: T,
    pub aphi_dc: T,
    pub bphi_dc: T,
    pub phix1_dc: T,
    pub alpha_b: T,

    pub gfacnud_i: T,
    pub us1: T,
    pub us21: T,

    pub phib_ac: T,
    pub g_0_ac: T,
    pub phix_ac: T,
    pub aphi_ac: T,
    pub bphi_ac: T,
    pub phix1_ac: T,

    pub kp: T,
    pub qq: T,
    pub qlim2: T,

    pub dnsub_i: T,
    pub vnsub_i: T,
    pub nslp_i: T,

    pub ct_t: T,
    pub ctg_i: T,
    pub ctg_t: T,
    pub ctb_i: T,

    pub cf_i: T,
    pub cfac_i: T,
    pub cfd_i: T,
    pub cfb_i: T,

    pub psce_i: T,
    pub psced_i: T,
    pub psceb_i: T,

    pub bet_i: T,
    pub mue_t: T,
    pub themu_t: T,
    pub cs_t: T,
    pub thecs_t: T,
    pub xcor_t: T,
    pub e_eff0: T,
    pub eta_mu: T,
    pub eta_mu1: T,

    pub ther_i: T,
    pub rsb_i: T,
    pub rsg_i: T,

    pub thesat_t: T,
    pub thesatac_t: T,
    pub thesatb_i: T,
    pub thesatg_i: T,

    pub ax_i: T,
    pub inv_ax: T,
    pub axac_i: T,

    pub alp_i: T,
    pub alpac_i: T,
    pub alp1_i: T,
    pub alp2_i: T,
    pub inv_vp: T,

    pub gov_s: T,
    pub gov2_s: T,
    pub sp_ov_eps2_s: T,
    pub sp_ov_a_s: T,
    pub sp_ov_delta1_s: T,
    pub dxgb_ov_s: T,

    pub gov_d: T,
    pub gov2_d: T,
    pub sp_ov_eps2_d: T,
    pub sp_ov_a_d: T,
    pub sp_ov_delta1_d: T,
    pub dxgb_ov_d: T,

    pub gco_i: T,
    pub iginv_i: T,
    pub igov_i: T,
    pub igovd_i: T,
    pub gc2_i: T,
    pub gc3_i: T,
    pub gc2ov_i: T,
    pub gc3ov_i: T,
    pub chib_i: T,
    pub inv_chib: T,
    pub bch: T,
    pub bov: T,
    pub bov_d: T,
    pub gcq: T,
    pub gcqov: T,

    pub agidl_i: T,
    pub agidld_i: T,
    pub agidls: T,
    pub agidlds: T,
    pub bgidls: T,
    pub bgidlds: T,
    pub cgidl_i: T,
    pub cgidld_i: T,

    pub a1_i: T,
    pub a2_t: T,
    pub a3_i: T,
    pub a4_i: T,

    pub cox_i: T,
    pub cgov_i: T,
    pub cgovd_i: T,
    pub fcgovacc_i: T,
    pub fcgovaccd_i: T,
    pub cgovaccg_i: T,
    pub cgbov_i: T,
    pub cinr_i: T,
    pub cinrd_i: T,
    pub dvfbinr_i: T,
    pub fcinrdep_i: T,
    pub fcinracc_i: T,
    pub vinr_max: T,
    pub ainr: T,
    pub cfr_i: T,
    pub cfrd_i: T,

    pub betnedge_i: T,
    pub betedge_i: T,
    pub vfbedge_t: T,
    pub phit0edge: T,
    pub phibedge: T,
    pub gfedge: T,
    pub gfedge2: T,
    pub lngfedge2: T,
    pub phixedge: T,
    pub aphiedge: T,
    pub bphiedge: T,
    pub phix1edge: T,
    pub psceedge_i: T,
    pub pscededge_i: T,
    pub pscebedge_i: T,
    pub cfedge_i: T,
    pub cfdedge_i: T,
    pub cfbedge_i: T,

    pub cox_over_q: T,
    pub sfl_prefac: T,
    pub fntexc_i: T,
    pub fac_exc: T,
    pub nfa_i: T,
    pub nfb_i: T,
    pub nfc_i: T,
    pub ef_i: T,
    pub sfl_prefac_edge: T,
    pub nfaedge_i: T,
    pub nfbedge_i: T,
    pub nfcedge_i: T,
    pub efedge_i: T,

    pub ggate: T,
    pub gsource: T,
    pub gdrain: T,
    pub gbulk: T,
    pub gjuns: T,
    pub gjund: T,
    pub gwell: T,

    pub le: T,
    pub we: T,
    pub nf_i: T,

    pub juncap_s: JuncapSide<T>,
    pub juncap_d: JuncapSide<T>,
}

impl ScaledParams<f64> {
    pub fn gather<L: Real>(express: bool, from: impl Fn(usize) -> ScaledParams<f64>) -> ScaledParams<L> {
        macro_rules! g {
            ($f:ident) => {
                L::from_fn(|k| from(k).$f)
            };
        }
        ScaledParams {
            chnl_type: g!(chnl_type),
            mult_i: g!(mult_i),
            m_factor: g!(m_factor),
            scale_i: g!(scale_i),
            sqrt_scale_i: g!(sqrt_scale_i),
            tkd: g!(tkd),
            phit: g!(phit),
            inv_phit: g!(inv_phit),
            phita: g!(phita),
            inv_phita: g!(inv_phita),
            nt0: g!(nt0),
            nt: g!(nt),
            ntedge: g!(ntedge),
            swign: g!(swign),
            vfb_t: g!(vfb_t),
            phib_dc: g!(phib_dc),
            sqrt_phib_dc: g!(sqrt_phib_dc),
            g_0_dc: g!(g_0_dc),
            phix_dc: g!(phix_dc),
            aphi_dc: g!(aphi_dc),
            bphi_dc: g!(bphi_dc),
            phix1_dc: g!(phix1_dc),
            alpha_b: g!(alpha_b),
            gfacnud_i: g!(gfacnud_i),
            us1: g!(us1),
            us21: g!(us21),
            phib_ac: g!(phib_ac),
            g_0_ac: g!(g_0_ac),
            phix_ac: g!(phix_ac),
            aphi_ac: g!(aphi_ac),
            bphi_ac: g!(bphi_ac),
            phix1_ac: g!(phix1_ac),
            kp: g!(kp),
            qq: g!(qq),
            qlim2: g!(qlim2),
            dnsub_i: g!(dnsub_i),
            vnsub_i: g!(vnsub_i),
            nslp_i: g!(nslp_i),
            ct_t: g!(ct_t),
            ctg_i: g!(ctg_i),
            ctg_t: g!(ctg_t),
            ctb_i: g!(ctb_i),
            cf_i: g!(cf_i),
            cfac_i: g!(cfac_i),
            cfd_i: g!(cfd_i),
            cfb_i: g!(cfb_i),
            psce_i: g!(psce_i),
            psced_i: g!(psced_i),
            psceb_i: g!(psceb_i),
            bet_i: g!(bet_i),
            mue_t: g!(mue_t),
            themu_t: g!(themu_t),
            cs_t: g!(cs_t),
            thecs_t: g!(thecs_t),
            xcor_t: g!(xcor_t),
            e_eff0: g!(e_eff0),
            eta_mu: g!(eta_mu),
            eta_mu1: g!(eta_mu1),
            ther_i: g!(ther_i),
            rsb_i: g!(rsb_i),
            rsg_i: g!(rsg_i),
            thesat_t: g!(thesat_t),
            thesatac_t: g!(thesatac_t),
            thesatb_i: g!(thesatb_i),
            thesatg_i: g!(thesatg_i),
            ax_i: g!(ax_i),
            inv_ax: g!(inv_ax),
            axac_i: g!(axac_i),
            alp_i: g!(alp_i),
            alpac_i: g!(alpac_i),
            alp1_i: g!(alp1_i),
            alp2_i: g!(alp2_i),
            inv_vp: g!(inv_vp),
            gov_s: g!(gov_s),
            gov2_s: g!(gov2_s),
            sp_ov_eps2_s: g!(sp_ov_eps2_s),
            sp_ov_a_s: g!(sp_ov_a_s),
            sp_ov_delta1_s: g!(sp_ov_delta1_s),
            dxgb_ov_s: g!(dxgb_ov_s),
            gov_d: g!(gov_d),
            gov2_d: g!(gov2_d),
            sp_ov_eps2_d: g!(sp_ov_eps2_d),
            sp_ov_a_d: g!(sp_ov_a_d),
            sp_ov_delta1_d: g!(sp_ov_delta1_d),
            dxgb_ov_d: g!(dxgb_ov_d),
            gco_i: g!(gco_i),
            iginv_i: g!(iginv_i),
            igov_i: g!(igov_i),
            igovd_i: g!(igovd_i),
            gc2_i: g!(gc2_i),
            gc3_i: g!(gc3_i),
            gc2ov_i: g!(gc2ov_i),
            gc3ov_i: g!(gc3ov_i),
            chib_i: g!(chib_i),
            inv_chib: g!(inv_chib),
            bch: g!(bch),
            bov: g!(bov),
            bov_d: g!(bov_d),
            gcq: g!(gcq),
            gcqov: g!(gcqov),
            agidl_i: g!(agidl_i),
            agidld_i: g!(agidld_i),
            agidls: g!(agidls),
            agidlds: g!(agidlds),
            bgidls: g!(bgidls),
            bgidlds: g!(bgidlds),
            cgidl_i: g!(cgidl_i),
            cgidld_i: g!(cgidld_i),
            a1_i: g!(a1_i),
            a2_t: g!(a2_t),
            a3_i: g!(a3_i),
            a4_i: g!(a4_i),
            cox_i: g!(cox_i),
            cgov_i: g!(cgov_i),
            cgovd_i: g!(cgovd_i),
            fcgovacc_i: g!(fcgovacc_i),
            fcgovaccd_i: g!(fcgovaccd_i),
            cgovaccg_i: g!(cgovaccg_i),
            cgbov_i: g!(cgbov_i),
            cinr_i: g!(cinr_i),
            cinrd_i: g!(cinrd_i),
            dvfbinr_i: g!(dvfbinr_i),
            fcinrdep_i: g!(fcinrdep_i),
            fcinracc_i: g!(fcinracc_i),
            vinr_max: g!(vinr_max),
            ainr: g!(ainr),
            cfr_i: g!(cfr_i),
            cfrd_i: g!(cfrd_i),
            betnedge_i: g!(betnedge_i),
            betedge_i: g!(betedge_i),
            vfbedge_t: g!(vfbedge_t),
            phit0edge: g!(phit0edge),
            phibedge: g!(phibedge),
            gfedge: g!(gfedge),
            gfedge2: g!(gfedge2),
            lngfedge2: g!(lngfedge2),
            phixedge: g!(phixedge),
            aphiedge: g!(aphiedge),
            bphiedge: g!(bphiedge),
            phix1edge: g!(phix1edge),
            psceedge_i: g!(psceedge_i),
            pscededge_i: g!(pscededge_i),
            pscebedge_i: g!(pscebedge_i),
            cfedge_i: g!(cfedge_i),
            cfdedge_i: g!(cfdedge_i),
            cfbedge_i: g!(cfbedge_i),
            cox_over_q: g!(cox_over_q),
            sfl_prefac: g!(sfl_prefac),
            fntexc_i: g!(fntexc_i),
            fac_exc: g!(fac_exc),
            nfa_i: g!(nfa_i),
            nfb_i: g!(nfb_i),
            nfc_i: g!(nfc_i),
            ef_i: g!(ef_i),
            sfl_prefac_edge: g!(sfl_prefac_edge),
            nfaedge_i: g!(nfaedge_i),
            nfbedge_i: g!(nfbedge_i),
            nfcedge_i: g!(nfcedge_i),
            efedge_i: g!(efedge_i),
            ggate: g!(ggate),
            gsource: g!(gsource),
            gdrain: g!(gdrain),
            gbulk: g!(gbulk),
            gjuns: g!(gjuns),
            gjund: g!(gjund),
            gwell: g!(gwell),
            le: g!(le),
            we: g!(we),
            nf_i: g!(nf_i),
            juncap_s: JuncapSide::gather(express, |k| from(k).juncap_s),
            juncap_d: JuncapSide::gather(express, |k| from(k).juncap_d),
        }
    }

    /// Initial gate-to-source voltage guess (as NMOS polarity) when starting `.op`.
    pub fn start_vgs(&self) -> f64 {
        let pd = 1.0 + 0.25 * self.g_0_dc * self.kp;
        let fac = self.phib_dc + 2.0 * self.phit;
        let vto = self.vfb_t + pd * fac + self.g_0_dc * (self.phit * fac).sqrt();
        clip_both_f64(vto + 0.1, -5.0, 5.0)
    }

    /// Bend length in volts for [`DeviceBatch::bend`](sumac_device::DeviceBatch::bend).
    pub fn bend(&self) -> f64 {
        let mut vt_min = self.phit;
        for side in [&self.juncap_s, &self.juncap_d] {
            if side.active > 0.0 {
                let mut m_max = 1.0;
                if side.express {
                    m_max = max_f64(m_max, max_f64(side.mfor1, side.mfor2));
                    if side.m0flag == 0.0 {
                        m_max = max_f64(m_max, side.mrev.abs());
                    }
                }
                vt_min = min_f64(vt_min, side.phitd / m_max);
            }
        }
        // Five coupled differences (gate, drain, source, body and correlated-noise `noi`)
        // can move in opposite directions simultaneously, bending up to 2.5 / vt_min.
        0.4 * vt_min
    }
}

fn sp_ov_init(gov: f64, gov2: f64) -> (f64, f64, f64) {
    let inv_gov = 1.0 / gov;
    let sp_ov_eps = 3.1 * gov + 8.5;
    let sp_ov_eps2 = sp_ov_eps * sp_ov_eps;
    let sp_ov_delta = 0.5 * sp_ov_eps;
    let sp_ov_a = if inv_gov < 0.06 {
        64.0 * inv_gov
    } else if inv_gov <= 0.45 {
        22.0 * inv_gov + 3.0
    } else if inv_gov <= 1.6 {
        -7.2 * inv_gov + 15.5
    } else {
        gov
    };
    let sp_ov_delta1 =
        sp_ov_delta + gov2 * 0.5 - gov * (sp_ov_delta + gov2 * 0.25 + sp_ov_a).sqrt();
    (sp_ov_eps2, sp_ov_a, sp_ov_delta1)
}

/// Scales a model card and instance parameters into [`Shape`] and [`ScaledParams<f64>`].
pub fn scale_instance(
    m: &ModelParams,
    inst: &InstanceParams,
    circuit_temp_c: f64,
    has_noise_analysis: bool,
) -> Result<(Shape, ScaledParams<f64>), String> {
    let g = &m.given_ac;
    let is_pmos = m.chnl_type < 0.0;

    // `DefACparam` for global, binning and stress parameters
    let cfacl_i = if g.cfacl { m.cfacl } else { m.cfl };
    let cfaclexp_i = if g.cfaclexp { m.cfaclexp } else { m.cflexp };
    let cfacw_i = if g.cfacw { m.cfacw } else { m.cfw };
    let thesataco_i = if g.thesataco { m.thesataco } else { m.thesato };
    let thesatacl_i = if g.thesatacl { m.thesatacl } else { m.thesatl };
    let thesataclexp_i = if g.thesataclexp { m.thesataclexp } else { m.thesatlexp };
    let thesatacw_i = if g.thesatacw { m.thesatacw } else { m.thesatw };
    let thesataclw_i = if g.thesataclw { m.thesataclw } else { m.thesatlw };
    let axaco_i = if g.axaco { m.axaco } else { m.axo };
    let axacl_i = if g.axacl { m.axacl } else { m.axl };
    let alpacl_i = if g.alpacl { m.alpacl } else { m.alpl };
    let alpaclexp_i = if g.alpaclexp { m.alpaclexp } else { m.alplexp };
    let alpacw_i = if g.alpacw { m.alpacw } else { m.alpw };
    let pocfac_i = if g.pocfac { m.pocfac } else { m.pocf };
    let plcfac_i = if g.plcfac { m.plcfac } else { m.plcf };
    let pwcfac_i = if g.pwcfac { m.pwcfac } else { m.pwcf };
    let plwcfac_i = if g.plwcfac { m.plwcfac } else { m.plwcf };
    let pothesatac_i = if g.pothesatac { m.pothesatac } else { m.pothesat };
    let plthesatac_i = if g.plthesatac { m.plthesatac } else { m.plthesat };
    let pwthesatac_i = if g.pwthesatac { m.pwthesatac } else { m.pwthesat };
    let plwthesatac_i = if g.plwthesatac { m.plwthesatac } else { m.plwthesat };
    let poaxac_i = if g.poaxac { m.poaxac } else { m.poax };
    let plaxac_i = if g.plaxac { m.plaxac } else { m.plax };
    let pwaxac_i = if g.pwaxac { m.pwaxac } else { m.pwax };
    let plwaxac_i = if g.plwaxac { m.plwaxac } else { m.plwax };
    let poalpac_i = if g.poalpac { m.poalpac } else { m.poalp };
    let plalpac_i = if g.plalpac { m.plalpac } else { m.plalp };
    let pwalpac_i = if g.pwalpac { m.pwalpac } else { m.pwalp };
    let plwalpac_i = if g.plwalpac { m.plwalpac } else { m.plwalp };
    let kvsatac_i = if g.kvsatac { m.kvsatac } else { m.kvsat };

    // Transistor temperature (`PSP103_module.include:624-635`)
    let tkr = KELVINCONVERSION + m.tr;
    let base_temp_c = inst.temp_c.unwrap_or(circuit_temp_c);
    let tka = (base_temp_c + KELVINCONVERSION) + inst.dta + inst.trise;
    if tka <= 0.0 {
        return Err(format!("device temperature is {tka} K"));
    }
    let rta = tka / tkr;
    let delta_ta = tka - tkr;
    let phita = tka * KBOL / QELE;
    let inv_phita = 1.0 / phita;
    let tkd = tka;

    // `TempInitialize`
    let tkd_sq = tkd * tkd;
    let delt = tkd - tkr;
    let rtn = tkr / tkd;
    let ln_rtn = real::ln(rtn);
    let phit = tkd * KBOL / QELE;
    let inv_phit = 1.0 / phit;
    let eg = 1.179 - 9.025e-5 * tkd - 3.05e-7 * tkd_sq;
    let phib_fac = max_f64(
        (1.045 + 4.5e-4 * tkd) * (0.523 + 1.4e-3 * tkd - 1.48e-6 * tkd_sq) * tkd_sq / 9.0e4,
        1.0e-3,
    );
    let nt0 = 4.0 * KBOL * tkd;

    // Instance geometry (`PSP103_module.include:659-696`)
    let mut nf_i = 1.0;
    let mut inv_nf = 1.0;
    if m.swgeo == 1 || m.swgeo == 2 {
        nf_i = clip_low_f64(inst.nf, 1.0);
        nf_i = (nf_i + 0.5).floor();
        inv_nf = 1.0 / nf_i;
    }
    let l_i = inst.l;
    let w_i = clip_low_f64(inst.w * inv_nf, 1.0e-9);
    let sa_i = inst.sa;
    let sb_i = inst.sb;
    let sd_i = inst.sd;
    let sc_i = inst.sc;
    let mut sca_i = inst.sca;
    let mut scb_i = inst.scb;
    let mut scc_i = inst.scc;
    let xgw_i = inst.xgw;
    let jw_i = inst.jw;
    let ngcon_i = if inst.ngcon < 1.5 { 1.0 } else { 2.0 };

    // `PSP103_scaling.include:28-50`
    let il = LEN / l_i;
    let iw = WEN / w_i;
    let (del_lps, del_wod) = if m.swgeo == 2 {
        (m.lvaro * (1.0 + m.lvarl * il), m.wvaro * (1.0 + m.wvarw * iw))
    } else {
        (
            m.lvaro * (1.0 + m.lvarl * il) * (1.0 + m.lvarw * iw),
            m.wvaro * (1.0 + m.wvarl * il) * (1.0 + m.wvarw * iw),
        )
    };
    let le = clip_low_f64(l_i + del_lps - 2.0 * m.lap, 1.0e-9);
    let we = clip_low_f64(w_i + del_wod - 2.0 * m.wot, 1.0e-9);
    let le_cv = clip_low_f64(l_i + del_lps - 2.0 * m.lap + m.dlq, 1.0e-9);
    let we_cv = clip_low_f64(w_i + del_wod - 2.0 * m.wot + m.dwq, 1.0e-9);
    let l_cv = clip_low_f64(l_i + del_lps + m.dlq, 1.0e-9);
    let w_cv = clip_low_f64(w_i + del_wod + m.dwq, 1.0e-9);
    let ile = LEN / le;
    let iwe = WEN / we;

    let l_f = clip_low_f64(l_i + del_lps, 1.0e-9);
    let l_slif = clip_low_f64(l_f + m.dlsil, 1.0e-9);
    let w_f = clip_low_f64(w_i + del_wod, 1.0e-9);
    let xgwe = clip_low_f64(xgw_i - 0.5 * del_wod, 1.0e-9);

    // Local model parameters (`SWGEO == 0` baseline)
    let mut vfb_p = m.vfb;
    let mut stvfb_p = m.stvfb;
    let mut st2vfb_p = m.st2vfb;
    let mut tox_p = m.tox;
    let mut epsrox_p = m.epsrox;
    let mut neff_p = m.neff;
    let mut facneffac_p = m.facneffac;
    let mut gfacnud_p = m.gfacnud;
    let mut vsbnud_p = m.vsbnud;
    let mut dvsbnud_p = m.dvsbnud;
    let mut vnsub_p = m.vnsub;
    let mut nslp_p = m.nslp;
    let mut dnsub_p = m.dnsub;
    let mut dphib_p = m.dphib;
    let mut delvtac_p = m.delvtac;
    let mut np_p = m.np;
    let mut toxov_p = m.toxov;
    let mut toxovd_p = m.toxovd;
    let mut nov_p = m.nov;
    let mut novd_p = m.novd;

    let mut ct_p = m.ct;
    let mut ctg_p = m.ctg;
    let mut ctb_p = m.ctb;
    let mut stct_p = m.stct;

    let mut psce_p = m.psce;
    let mut psced_p = m.psced;
    let mut psceb_p = m.psceb;

    let mut cf_p = m.cf;
    let mut cfac_p = if g.cfac { m.cfac } else { m.cf };
    let mut cfd_p = m.cfd;
    let mut cfb_p = m.cfb;

    let mut betn_p = m.betn;
    let mut stbet_p = m.stbet;
    let mut mue_p = m.mue;
    let mut stmue_p = m.stmue;
    let mut themu_p = m.themu;
    let mut stthemu_p = m.stthemu;
    let mut cs_p = m.cs;
    let mut stcs_p = m.stcs;
    let mut thecs_p = m.thecs;
    let mut stthecs_p = m.stthecs;
    let mut xcor_p = m.xcor;
    let mut stxcor_p = m.stxcor;
    let mut feta_p = m.feta;

    let mut rs_p = m.rs;
    let mut strs_p = m.strs;
    let mut rsb_p = m.rsb;
    let mut rsg_p = m.rsg;

    let mut thesat_p = m.thesat;
    let mut thesatac_p = if g.thesatac { m.thesatac } else { m.thesat };
    let mut stthesat_p = m.stthesat;
    let mut thesatb_p = m.thesatb;
    let mut thesatg_p = m.thesatg;

    let mut ax_p = m.ax;
    let mut axac_p = if g.axac { m.axac } else { m.ax };

    let mut alp_p = m.alp;
    let mut alpac_p = if g.alpac { m.alpac } else { m.alp };
    let mut alp1_p = m.alp1;
    let mut alp2_p = m.alp2;
    let mut vp_p = m.vp;

    let mut a1_p = m.a1;
    let mut a2_p = m.a2;
    let mut sta2_p = m.sta2;
    let mut a3_p = m.a3;
    let mut a4_p = m.a4;

    let mut gco_p = m.gco;
    let mut iginv_p = m.iginv;
    let mut igov_p = m.igov;
    let mut igovd_p = m.igovd;
    let mut stig_p = m.stig;
    let mut gc2_p = m.gc2;
    let mut gc3_p = m.gc3;
    let mut gc2ov_p = m.gc2ov;
    let mut gc3ov_p = m.gc3ov;
    let mut chib_p = m.chib;

    let mut agidl_p = m.agidl;
    let mut agidld_p = m.agidld;
    let mut bgidl_p = m.bgidl;
    let mut bgidld_p = m.bgidld;
    let mut stbgidl_p = m.stbgidl;
    let mut stbgidld_p = m.stbgidld;
    let mut cgidl_p = m.cgidl;
    let mut cgidld_p = m.cgidld;

    let mut cox_p = m.cox;
    let mut cgov_p = m.cgov;
    let mut cgovd_p = m.cgovd;
    let mut fcgovacc_p = m.fcgovacc;
    let mut fcgovaccd_p = m.fcgovaccd;
    let mut cgovaccg_p = m.cgovaccg;
    let mut cgbov_p = m.cgbov;
    let mut cinr_p = m.cinr;
    let mut cinrd_p = m.cinrd;
    let mut dvfbinr_p = m.dvfbinr;
    let mut fcinrdep_p = m.fcinrdep;
    let mut fcinracc_p = m.fcinracc;
    let mut axinr_p = m.axinr;
    let mut cfr_p = m.cfr;
    let mut cfrd_p = m.cfrd;

    let mut fnt_p = m.fnt;
    let mut fntexc_p = m.fntexc;
    let mut nfa_p = m.nfa;
    let mut nfb_p = m.nfb;
    let mut nfc_p = m.nfc;
    let mut ef_p = m.ef;

    let mut vfbedge_p = m.vfbedge;
    let mut stvfbedge_p = m.stvfbedge;
    let mut dphibedge_p = m.dphibedge;
    let mut neffedge_p = m.neffedge;
    let mut ctedge_p = m.ctedge;
    let mut betnedge_p = m.betnedge;
    let mut stbetedge_p = m.stbetedge;
    let mut psceedge_p = m.psceedge;
    let mut pscebedge_p = m.pscebedge;
    let mut pscededge_p = m.pscededge;
    let mut cfedge_p = m.cfedge;
    let mut cfdedge_p = m.cfdedge;
    let mut cfbedge_p = m.cfbedge;
    let mut fntedge_p = m.fntedge;
    let mut nfaedge_p = m.nfaedge;
    let mut nfbedge_p = m.nfbedge;
    let mut nfcedge_p = m.nfcedge;
    let mut efedge_p = m.efedge;

    let mut rg_p = m.rg;
    let mut rse_p = m.rse;
    let mut rde_p = m.rde;
    let mut rwell_p = m.rwell;
    let mut rbulk_p = m.rbulk;
    let mut rjuns_p = m.rjuns;
    let mut rjund_p = m.rjund;

    // Global scaling (`SWGEO == 1`, `PSP103_scaling.include:227-410`)
    if m.swgeo == 1 {
        vfb_p = m.vfbo + m.vfbl * ile + m.vfbw * iwe + m.vfblw * ile * iwe;
        stvfb_p = m.stvfbo + m.stvfbl * ile + m.stvfbw * iwe + m.stvfblw * ile * iwe;
        st2vfb_p = m.st2vfbo;
        tox_p = m.toxo;
        epsrox_p = m.epsroxo;
        let nsub0e = m.nsubo * max_f64(1.0 + m.nsubw * iwe * real::ln(1.0 + we / m.wseg), 1.0e-3);
        let npcke = m.npck * max_f64(1.0 + m.npckw * iwe * real::ln(1.0 + we / m.wsegp), 1.0e-3);
        let lpcke = m.lpck * max_f64(1.0 + m.lpckw * iwe * real::ln(1.0 + we / m.wsegp), 1.0e-3);
        let nsub = if le > 2.0 * lpcke {
            let aa = 7.5e10;
            let bb = (nsub0e + 0.5 * npcke).sqrt() - nsub0e.sqrt();
            let s = nsub0e.sqrt() + aa * real::ln(1.0 + 2.0 * lpcke / le * (real::exp(bb / aa) - 1.0));
            s * s
        } else if le >= lpcke {
            nsub0e + npcke * lpcke / le
        } else {
            nsub0e + npcke * (2.0 - le / lpcke)
        };
        neff_p = nsub * (1.0 - m.fol1 * ile - m.fol2 * ile * ile);
        facneffac_p = m.facneffaco + m.facneffacl * ile + m.facneffacw * iwe + m.facneffaclw * ile * iwe;
        gfacnud_p = m.gfacnudo
            + m.gfacnudl * real::pow(ile, m.gfacnudlexp)
            + m.gfacnudw * iwe
            + m.gfacnudlw * ile * iwe;
        vsbnud_p = m.vsbnudo;
        dvsbnud_p = m.dvsbnudo;
        vnsub_p = m.vnsubo;
        nslp_p = m.nslpo;
        dnsub_p = m.dnsubo;
        dphib_p = m.dphibo + m.dphibl * real::pow(ile, m.dphiblexp) + m.dphibw * iwe + m.dphiblw * ile * iwe;
        delvtac_p = m.delvtaco
            + m.delvtacl * real::pow(ile, m.delvtaclexp)
            + m.delvtacw * iwe
            + m.delvtaclw * ile * iwe;
        np_p = m.npo * max_f64(1.0e-6, 1.0 + m.npl * ile);
        toxov_p = m.toxovo;
        toxovd_p = m.toxovdo;
        nov_p = m.novo;
        novd_p = m.novdo;

        ct_p = (m.cto + m.ctl * real::pow(ile, m.ctlexp)) * (1.0 + m.ctw * iwe) * (1.0 + m.ctlw * ile * iwe);
        ctg_p = m.ctgo;
        ctb_p = m.ctbo;
        stct_p = m.stcto;

        cf_p = m.cfl * real::pow(ile, m.cflexp) * (1.0 + m.cfw * iwe);
        cfac_p = cfacl_i * real::pow(ile, cfaclexp_i) * (1.0 + cfacw_i * iwe);
        cfd_p = m.cfdo;
        cfb_p = m.cfbo;

        psce_p = m.pscel * real::pow(ile, m.pscelexp) * (1.0 + m.pscew * iwe);
        psced_p = m.pscedo;
        psceb_p = m.pscebo;

        let fbet1e = m.fbet1 * (1.0 + m.fbet1w * iwe);
        let lp1e = m.lp1 * max_f64(1.0 + m.lp1w * iwe, 1.0e-3);
        let gpe = max_f64(
            1.0 + fbet1e * lp1e / le * (1.0 - real::exp(-le / lp1e))
                + m.fbet2 * m.lp2 / le * (1.0 - real::exp(-le / m.lp2)),
            1.0e-15,
        );
        let gwe = 1.0 + m.betw1 * iwe + m.betw2 * iwe * real::ln(1.0 + we / m.wbet);
        betn_p = m.uo * we / (gpe * le) * gwe;
        stbet_p = m.stbeto + m.stbetl * ile + m.stbetw * iwe + m.stbetlw * ile * iwe;
        mue_p = m.mueo * (1.0 + m.muew * iwe);
        stmue_p = m.stmueo;
        themu_p = m.themuo;
        stthemu_p = m.stthemuo;
        cs_p = (m.cso + m.csl * real::pow(ile, m.cslexp)) * (1.0 + m.csw * iwe) * (1.0 + m.cslw * ile * iwe);
        stcs_p = m.stcso;
        thecs_p = m.thecso;
        stthecs_p = m.stthecso;
        xcor_p = m.xcoro * (1.0 + m.xcorl * ile) * (1.0 + m.xcorw * iwe) * (1.0 + m.xcorlw * ile * iwe);
        stxcor_p = m.stxcoro;
        feta_p = m.fetao;

        rs_p = m.rsw1 * iwe * (1.0 + m.rsw2 * iwe);
        strs_p = m.strso;
        rsb_p = m.rsbo;
        rsg_p = m.rsgo;

        thesat_p = (m.thesato + m.thesatl * gwe / gpe * real::pow(ile, m.thesatlexp))
            * (1.0 + m.thesatw * iwe)
            * (1.0 + m.thesatlw * ile * iwe);
        thesatac_p = (thesataco_i + thesatacl_i * gwe / gpe * real::pow(ile, thesataclexp_i))
            * (1.0 + thesatacw_i * iwe)
            * (1.0 + thesataclw_i * ile * iwe);
        stthesat_p = m.stthesato + m.stthesatl * ile + m.stthesatw * iwe + m.stthesatlw * ile * iwe;
        thesatb_p = m.thesatbo;
        thesatg_p = m.thesatgo;

        ax_p = m.axo / (1.0 + m.axl * ile);
        axac_p = axaco_i / (1.0 + axacl_i * ile);

        alp_p = m.alpl * real::pow(ile, m.alplexp) * (1.0 + m.alpw * iwe);
        alpac_p = alpacl_i * real::pow(ile, alpaclexp_i) * (1.0 + alpacw_i * iwe);
        let tmpx1 = real::pow(ile, m.alp1lexp);
        alp1_p = m.alp1l1 * tmpx1 * (1.0 + m.alp1w * iwe) / (1.0 + m.alp1l2 * ile * tmpx1);
        let tmpx2 = real::pow(ile, m.alp2lexp);
        alp2_p = m.alp2l1 * tmpx2 * (1.0 + m.alp2w * iwe) / (1.0 + m.alp2l2 * ile * tmpx2);
        vp_p = m.vpo;

        a1_p = m.a1o * (1.0 + m.a1l * ile) * (1.0 + m.a1w * iwe);
        a2_p = m.a2o;
        sta2_p = m.sta2o;
        a3_p = m.a3o * (1.0 + m.a3l * ile) * (1.0 + m.a3w * iwe);
        a4_p = m.a4o * (1.0 + m.a4l * ile) * (1.0 + m.a4w * iwe);

        gco_p = m.gcoo;
        iginv_p = m.iginvlw / (iwe * ile);
        igov_p = m.igovw * m.lov / (LEN * iwe);
        igovd_p = m.igovdw * m.lovd / (LEN * iwe);
        stig_p = m.stigo;
        gc2_p = m.gc2o;
        gc3_p = m.gc3o;
        gc2ov_p = m.gc2ovo;
        gc3ov_p = m.gc3ovo;
        chib_p = m.chibo;

        agidl_p = m.agidlw * m.lov / (LEN * iwe);
        agidld_p = m.agidldw * m.lovd / (LEN * iwe);
        bgidl_p = m.bgidlo;
        bgidld_p = m.bgidldo;
        stbgidl_p = m.stbgidlo;
        stbgidld_p = m.stbgidldo;
        cgidl_p = m.cgidlo;
        cgidld_p = m.cgidldo;

        cox_p = EPSO * m.epsroxo * we_cv * le_cv / m.toxo;
        cgov_p = EPSO * m.epsroxo * we_cv * m.lov / m.toxovo;
        cgovd_p = EPSO * m.epsroxo * we_cv * m.lovd / m.toxovdo;
        fcgovacc_p = m.fcgovacco;
        fcgovaccd_p = m.fcgovaccdo;
        cgovaccg_p = m.cgovaccgo;
        cgbov_p = m.cgbovl * l_cv / LEN;
        cinr_p = m.cinrw * we_cv / WEN;
        cinrd_p = m.cinrdw * we_cv / WEN;
        dvfbinr_p = m.dvfbinro;
        fcinrdep_p = m.fcinrdepo;
        fcinracc_p = m.fcinracco;
        axinr_p = m.axinro;
        cfr_p = m.cfrw * w_cv / WEN;
        cfrd_p = m.cfrdw * w_cv / WEN;

        let lnoi = max_f64(1.0 - 2.0 * m.lintnoi * ile / LEN, 1.0e-3);
        let lred = 1.0 / real::pow(lnoi, m.alpnoi);
        fnt_p = m.fnto;
        fntexc_p = m.fntexcl * betn_p * betn_p * iwe * iwe;
        nfa_p = lred * iwe * ile * m.nfalw;
        nfb_p = lred * iwe * ile * m.nfblw;
        nfc_p = lred * iwe * ile * m.nfclw;
        ef_p = m.efo;

        let we_edge = 2.0 * m.wedge + m.wedgew * we;
        let iwe_edge = WEN / we_edge;
        vfbedge_p = m.vfbedgeo;
        stvfbedge_p = m.stvfbedgeo + m.stvfbedgel * ile + m.stvfbedgew * iwe + m.stvfbedgelw * ile * iwe;
        dphibedge_p = m.dphibedgeo
            + m.dphibedgel * real::pow(ile, m.dphibedgelexp)
            + m.dphibedgew * iwe
            + m.dphibedgelw * ile * iwe;
        neffedge_p = m.nsubedgeo
            * (1.0 + m.nsubedgel * real::pow(ile, m.nsubedgelexp))
            * (1.0 + m.nsubedgew * iwe)
            * (1.0 + m.nsubedgelw * ile * iwe);
        ctedge_p = m.ctedgeo + m.ctedgel * real::pow(ile, m.ctedgelexp);
        let gpe_edge = max_f64(
            1.0 + m.fbetedge * m.lpedge / le * (1.0 - real::exp(-le / m.lpedge)),
            1.0e-15,
        );
        betnedge_p = m.uo * we_edge / (gpe_edge * le) * (1.0 + m.betedgew * iwe);
        stbetedge_p = m.stbetedgeo + m.stbetedgel * ile + m.stbetedgew * iwe + m.stbetedgelw * ile * iwe;
        psceedge_p = m.psceedgel * real::pow(ile, m.psceedgelexp) * (1.0 + m.psceedgew * iwe);
        pscebedge_p = m.pscebedgeo;
        pscededge_p = m.pscededgeo;
        cfedge_p = m.cfedgel * real::pow(ile, m.cfedgelexp) * (1.0 + m.cfedgew * iwe);
        cfdedge_p = m.cfdedgeo;
        cfbedge_p = m.cfbedgeo;
        fntedge_p = m.fntedgeo;
        nfaedge_p = iwe_edge * ile * m.nfaedgelw;
        nfbedge_p = iwe_edge * ile * m.nfbedgelw;
        nfcedge_p = iwe_edge * ile * m.nfcedgelw;
        efedge_p = m.efedgeo;
    }

    let mut kvthowe = m.kvthoweo + m.kvthowel * ile + m.kvthowew * iwe + m.kvthowelw * ile * iwe;
    let mut kuowe = m.kuoweo + m.kuowel * ile + m.kuowew * iwe + m.kuowelw * ile * iwe;

    // Binning scaling (`SWGEO == 2`, `PSP103_scaling.include:416-599`)
    if m.swgeo == 2 {
        let ilewe = ile * iwe;
        let iile = le / LEN;
        let iiwe = we / WEN;
        let iilewe = iile * iiwe;
        let iiilewe = iiwe / iile;

        let iilecv = le_cv / LEN;
        let iiwecv = we_cv / WEN;
        let iilewecv = iilecv * iiwecv;

        let ilecv = LEN / le_cv;
        let iiilewecv = iiwecv / iilecv;

        let iilcv = l_cv / LEN;
        let iiwcv = w_cv / WEN;
        let iilwcv = iilcv * iiwcv;

        let ilcv = LEN / l_cv;
        let iiilwcv = iiwcv / iilcv;

        vfb_p = m.povfb + ile * m.plvfb + iwe * m.pwvfb + ilewe * m.plwvfb;
        stvfb_p = m.postvfb + ile * m.plstvfb + iwe * m.pwstvfb + ilewe * m.plwstvfb;
        st2vfb_p = m.post2vfb;
        tox_p = m.potox;
        epsrox_p = m.poepsrox;
        neff_p = m.poneff + ile * m.plneff + iwe * m.pwneff + ilewe * m.plwneff;
        facneffac_p =
            m.pofacneffac + ile * m.plfacneffac + iwe * m.pwfacneffac + ilewe * m.plwfacneffac;
        gfacnud_p = m.pogfacnud + m.plgfacnud * ile + m.pwgfacnud * iwe + m.plwgfacnud * ile * iwe;
        vsbnud_p = m.povsbnud;
        dvsbnud_p = m.podvsbnud;
        vnsub_p = m.povnsub;
        nslp_p = m.ponslp;
        dnsub_p = m.podnsub;
        dphib_p = m.podphib + ile * m.pldphib + iwe * m.pwdphib + ilewe * m.plwdphib;
        delvtac_p = m.podelvtac + ile * m.pldelvtac + iwe * m.pwdelvtac + ilewe * m.plwdelvtac;
        np_p = m.ponp + ile * m.plnp + iwe * m.pwnp + ilewe * m.plwnp;
        toxov_p = m.potoxov;
        toxovd_p = m.potoxovd;
        nov_p = m.ponov + ile * m.plnov + iwe * m.pwnov + ilewe * m.plwnov;
        novd_p = m.ponovd + ile * m.plnovd + iwe * m.pwnovd + ilewe * m.plwnovd;

        ct_p = m.poct + ile * m.plct + iwe * m.pwct + ilewe * m.plwct;
        ctg_p = m.poctg;
        ctb_p = m.poctb;
        stct_p = m.postct;

        cf_p = m.pocf + ile * m.plcf + iwe * m.pwcf + ilewe * m.plwcf;
        cfac_p = pocfac_i + ile * plcfac_i + iwe * pwcfac_i + ilewe * plwcfac_i;
        cfd_p = m.pocfd;
        cfb_p = m.pocfb;

        psce_p = m.popsce + ile * m.plpsce + iwe * m.pwpsce + ilewe * m.plwpsce;
        psceb_p = m.popsceb;
        psced_p = m.popsced;

        betn_p = iiwe * ile * (m.pobetn + ile * m.plbetn + iwe * m.pwbetn + ilewe * m.plwbetn);
        stbet_p = m.postbet + ile * m.plstbet + iwe * m.pwstbet + ilewe * m.plwstbet;
        mue_p = m.pomue + ile * m.plmue + iwe * m.pwmue + ilewe * m.plwmue;
        stmue_p = m.postmue;
        themu_p = m.pothemu;
        stthemu_p = m.postthemu;
        cs_p = m.pocs + ile * m.plcs + iwe * m.pwcs + ilewe * m.plwcs;
        stcs_p = m.postcs;
        thecs_p = m.pothecs;
        stthecs_p = m.postthecs;
        xcor_p = m.poxcor + ile * m.plxcor + iwe * m.pwxcor + ilewe * m.plwxcor;
        stxcor_p = m.postxcor;
        feta_p = m.pofeta;

        rs_p = m.pors + ile * m.plrs + iwe * m.pwrs + ilewe * m.plwrs;
        strs_p = m.postrs;
        rsb_p = m.porsb;
        rsg_p = m.porsg;

        thesat_p = m.pothesat + ile * m.plthesat + iwe * m.pwthesat + ilewe * m.plwthesat;
        thesatac_p = pothesatac_i + ile * plthesatac_i + iwe * pwthesatac_i + ilewe * plwthesatac_i;
        stthesat_p =
            m.postthesat + ile * m.plstthesat + iwe * m.pwstthesat + ilewe * m.plwstthesat;
        thesatb_p = m.pothesatb + ile * m.plthesatb + iwe * m.pwthesatb + ilewe * m.plwthesatb;
        thesatg_p = m.pothesatg + ile * m.plthesatg + iwe * m.pwthesatg + ilewe * m.plwthesatg;

        ax_p = m.poax + ile * m.plax + iwe * m.pwax + ilewe * m.plwax;
        axac_p = poaxac_i + ile * plaxac_i + iwe * pwaxac_i + ilewe * plwaxac_i;

        alp_p = m.poalp + ile * m.plalp + iwe * m.pwalp + ilewe * m.plwalp;
        alpac_p = poalpac_i + ile * plalpac_i + iwe * pwalpac_i + ilewe * plwalpac_i;
        alp1_p = m.poalp1 + ile * m.plalp1 + iwe * m.pwalp1 + ilewe * m.plwalp1;
        alp2_p = m.poalp2 + ile * m.plalp2 + iwe * m.pwalp2 + ilewe * m.plwalp2;
        vp_p = m.povp;

        a1_p = m.poa1 + ile * m.pla1 + iwe * m.pwa1 + ilewe * m.plwa1;
        a2_p = m.poa2;
        sta2_p = m.posta2;
        a3_p = m.poa3 + ile * m.pla3 + iwe * m.pwa3 + ilewe * m.plwa3;
        a4_p = m.poa4 + ile * m.pla4 + iwe * m.pwa4 + ilewe * m.plwa4;
        gco_p = m.pogco;

        iginv_p = m.poiginv + iile * m.pliginv + iiwe * m.pwiginv + iilewe * m.plwiginv;
        igov_p = m.poigov + ile * m.pligov + iiwe * m.pwigov + iiilewe * m.plwigov;
        igovd_p = m.poigovd + ile * m.pligovd + iiwe * m.pwigovd + iiilewe * m.plwigovd;
        stig_p = m.postig;
        gc2_p = m.pogc2;
        gc3_p = m.pogc3;
        gc2ov_p = m.pogc2ov;
        gc3ov_p = m.pogc3ov;
        chib_p = m.pochib;

        agidl_p = m.poagidl + ile * m.plagidl + iiwe * m.pwagidl + iiilewe * m.plwagidl;
        agidld_p = m.poagidld + ile * m.plagidld + iiwe * m.pwagidld + iiilewe * m.plwagidld;
        bgidl_p = m.pobgidl;
        bgidld_p = m.pobgidld;
        stbgidl_p = m.postbgidl;
        stbgidld_p = m.postbgidld;
        cgidl_p = m.pocgidl;
        cgidld_p = m.pocgidld;

        cox_p = m.pocox + iilecv * m.plcox + iiwecv * m.pwcox + iilewecv * m.plwcox;
        cgov_p = m.pocgov + ilecv * m.plcgov + iiwecv * m.pwcgov + iiilewecv * m.plwcgov;
        cgovd_p = m.pocgovd + ilecv * m.plcgovd + iiwecv * m.pwcgovd + iiilewecv * m.plwcgovd;
        fcgovacc_p = m.pofcgovacc;
        fcgovaccd_p = m.pofcgovaccd;
        cgovaccg_p = m.pocgovaccg;
        cgbov_p = m.pocgbov + iilcv * m.plcgbov + iiwcv * m.pwcgbov + iilwcv * m.plwcgbov;
        cinr_p = m.pocinr + ilecv * m.plcinr + iiwecv * m.pwcinr + iiilewecv * m.plwcinr;
        cinrd_p = m.pocinrd + ilecv * m.plcinrd + iiwecv * m.pwcinrd + iiilewecv * m.plwcinrd;
        dvfbinr_p = m.podvfbinr;
        fcinrdep_p = m.pofcinrdep;
        fcinracc_p = m.pofcinracc;
        axinr_p = m.poaxinr;
        cfr_p = m.pocfr + ilcv * m.plcfr + iiwcv * m.pwcfr + iiilwcv * m.plwcfr;
        cfrd_p = m.pocfrd + ilcv * m.plcfrd + iiwcv * m.pwcfrd + iiilwcv * m.plwcfrd;

        fnt_p = m.pofnt;
        fntexc_p =
            ile * ile * (m.pofntexc + ile * m.plfntexc + iwe * m.pwfntexc + ilewe * m.plwfntexc);
        nfa_p = m.ponfa + ile * m.plnfa + iwe * m.pwnfa + ilewe * m.plwnfa;
        nfb_p = m.ponfb + ile * m.plnfb + iwe * m.pwnfb + ilewe * m.plwnfb;
        nfc_p = m.ponfc + ile * m.plnfc + iwe * m.pwnfc + ilewe * m.plwnfc;
        ef_p = m.poef;

        vfbedge_p = m.povfbedge;
        stvfbedge_p =
            m.postvfbedge + ile * m.plstvfbedge + iwe * m.pwstvfbedge + ilewe * m.plwstvfbedge;
        dphibedge_p =
            m.podphibedge + ile * m.pldphibedge + iwe * m.pwdphibedge + ilewe * m.plwdphibedge;
        neffedge_p =
            m.poneffedge + ile * m.plneffedge + iwe * m.pwneffedge + ilewe * m.plwneffedge;
        ctedge_p = m.poctedge + ile * m.plctedge + iwe * m.pwctedge + ilewe * m.plwctedge;
        betnedge_p =
            ile * (m.pobetnedge + ile * m.plbetnedge + iwe * m.pwbetnedge + ilewe * m.plwbetnedge);
        stbetedge_p =
            m.postbetedge + ile * m.plstbetedge + iwe * m.pwstbetedge + ilewe * m.plwstbetedge;
        psceedge_p =
            m.popsceedge + ile * m.plpsceedge + iwe * m.pwpsceedge + ilewe * m.plwpsceedge;
        pscebedge_p = m.popscebedge;
        pscededge_p = m.popscededge;
        cfedge_p = m.pocfedge + ile * m.plcfedge + iwe * m.pwcfedge + ilewe * m.plwcfedge;
        cfdedge_p = m.pocfdedge;
        cfbedge_p = m.pocfbedge;
        fntedge_p = m.pofntedge;
        nfaedge_p = m.ponfaedge + ile * m.plnfaedge + iwe * m.pwnfaedge + ilewe * m.plwnfaedge;
        nfbedge_p = m.ponfbedge + ile * m.plnfbedge + iwe * m.pwnfbedge + ilewe * m.plwnfbedge;
        nfcedge_p = m.ponfcedge + ile * m.plnfcedge + iwe * m.pwnfcedge + ilewe * m.plwnfcedge;
        efedge_p = m.poefedge;

        kvthowe = m.pokvthowe + ile * m.plkvthowe + iwe * m.pwkvthowe + ilewe * m.plwkvthowe;
        kuowe = m.pokuowe + ile * m.plkuowe + iwe * m.pwkuowe + ilewe * m.plwkuowe;
    }

    // Parasitic resistances, mechanical stress, and WPE (`SWGEO == 1 || SWGEO == 2`)
    if m.swgeo == 1 || m.swgeo == 2 {
        rg_p = m.rshg * (ONE_THIRD * w_f / ngcon_i + xgwe) / (ngcon_i * l_slif)
            + (m.rint + m.rvpoly) / (w_f * l_f)
            + nf_i * m.rgo;
        let rsh_i = clip_low_f64(m.rsh, 0.0);
        let rshd_i = if m.swjunasym == 0 { rsh_i } else { clip_low_f64(m.rshd, 0.0) };
        rse_p = inst.nrs * rsh_i;
        rde_p = inst.nrd * rshd_i;
        rwell_p = nf_i * m.rwello;
        rbulk_p = nf_i * m.rbulko;
        rjuns_p = nf_i * m.rjunso;
        rjund_p = nf_i * m.rjundo;

        if sa_i > 0.0 && sb_i > 0.0 && (nf_i == 1.0 || (nf_i > 1.0 && sd_i > 0.0)) {
            let mut tmpa = 0.0;
            let mut tmpb = 0.0;
            let mut lp = 0.0;
            while lp < nf_i - 0.5 {
                tmpa += 1.0 / (sa_i + 0.5 * l_i + lp * (sd_i + l_i));
                tmpb += 1.0 / (sb_i + 0.5 * l_i + lp * (sd_i + l_i));
                lp += 1.0;
            }
            let invsa = tmpa * inv_nf;
            let invsb = tmpb * inv_nf;
            let invsaref = 1.0 / (m.saref + 0.5 * l_i);
            let invsbref = 1.0 / (m.sbref + 0.5 * l_i);
            let lx = max_f64(l_i + del_lps, 1.0e-9);
            let wx = max_f64(w_i + del_wod + m.wlod, 1.0e-9);
            let templ = 1.0 / real::pow(lx, m.llodkuo);
            let tempw = 1.0 / real::pow(wx, m.wlodkuo);
            let kstressu0 = (1.0 + m.lkuo * templ + m.wkuo * tempw + m.pkuo * templ * tempw)
                * (1.0 + m.tkuo * (rta - 1.0));
            let rhobeta = m.kuo * (invsa + invsb) / kstressu0;
            let rhobetaref = m.kuo * (invsaref + invsbref) / kstressu0;
            let templ_v = 1.0 / real::pow(lx, m.llodvth);
            let tempw_v = 1.0 / real::pow(wx, m.wlodvth);
            let kstressvth0 =
                1.0 + m.lkvtho * templ_v + m.wkvtho * tempw_v + m.pkvtho * templ_v * tempw_v;
            let temp0 = invsa + invsb - invsaref - invsbref;

            let temp00 = (1.0 + rhobeta) / (1.0 + rhobetaref);
            betn_p *= temp00;
            thesat_p *= temp00 * (1.0 + m.kvsat * rhobetaref) / (1.0 + m.kvsat * rhobeta);
            thesatac_p *= temp00 * (1.0 + kvsatac_i * rhobetaref) / (1.0 + kvsatac_i * rhobeta);
            betnedge_p *= temp00;

            let dvfb = m.kvtho * temp0 / kstressvth0;
            vfb_p += dvfb;
            vfbedge_p += dvfb;

            let dcf = m.stetao * temp0 / real::pow(kstressvth0, m.lodetao);
            cf_p += dcf;
            cfac_p += dcf;
            cfedge_p += dcf;
        }

        if sca_i > 0.0 || scb_i > 0.0 || scc_i > 0.0 || sc_i > 0.0 {
            if sca_i == 0.0 && scb_i == 0.0 && scc_i == 0.0 {
                let temp0 = sc_i + w_i;
                let temp00 = 1.0 / m.scref;
                sca_i = m.scref * m.scref / (sc_i * temp0);
                scb_i = ((0.1 * sc_i + 0.01 * m.scref) * real::exp(-10.0 * sc_i * temp00)
                    - (0.1 * temp0 + 0.01 * m.scref) * real::exp(-10.0 * temp0 * temp00))
                    / w_i;
                scc_i = ((0.05 * sc_i + 0.0025 * m.scref) * real::exp(-20.0 * sc_i * temp00)
                    - (0.05 * temp0 + 0.0025 * m.scref) * real::exp(-20.0 * temp0 * temp00))
                    / w_i;
            }
            let temp0 = sca_i + m.web * scb_i + m.wec * scc_i;
            vfb_p += kvthowe * temp0;
            betn_p *= 1.0 + kuowe * temp0;
            vfbedge_p += kvthowe * temp0;
            betnedge_p *= 1.0 + kuowe * temp0;
        }
    }

    // Internal parameter clipping (`PSP103_scaling.include:690-850`)
    let vfb_i = vfb_p;
    let stvfb_i = stvfb_p;
    let st2vfb_i = st2vfb_p;
    let tox_i = clip_low_f64(tox_p, 1.0e-10);
    let epsrox_i = clip_low_f64(epsrox_p, 1.0);
    let neff_i = clip_both_f64(neff_p, 1.0e20, 1.0e26);
    let facneffac_i = clip_low_f64(facneffac_p, 0.0);
    let gfacnud_i = clip_low_f64(gfacnud_p, 0.01);
    let vsbnud_i = clip_low_f64(vsbnud_p, 0.0);
    let dvsbnud_i = clip_low_f64(dvsbnud_p, 0.1);
    let vnsub_i = vnsub_p;
    let nslp_i = clip_low_f64(nslp_p, 1.0e-3);
    let dnsub_i = clip_both_f64(dnsub_p, 0.0, 1.0);
    let dphib_i = dphib_p;
    let delvtac_i = delvtac_p;
    let np_i = clip_low_f64(np_p, 0.0);
    let toxov_i = clip_low_f64(toxov_p, 1.0e-10);
    let mut toxovd_i = clip_low_f64(toxovd_p, 1.0e-10);
    let nov_i = clip_both_f64(nov_p, 1.0e23, 1.0e27);
    let mut novd_i = clip_both_f64(novd_p, 1.0e23, 1.0e27);
    let ct_i = clip_low_f64(ct_p, 0.0);
    let ctg_i = clip_low_f64(ctg_p, 0.0);
    let ctb_i = ctb_p;
    let stct_i = stct_p;
    let cf_i = clip_low_f64(cf_p, 0.0);
    let cfac_i = clip_low_f64(cfac_p, 0.0);
    let cfd_i = clip_low_f64(cfd_p, 0.0);
    let cfb_i = clip_both_f64(cfb_p, 0.0, 1.0);
    let psce_i = clip_low_f64(psce_p, 0.0);
    let psceb_i = clip_both_f64(psceb_p, 0.0, 1.0);
    let psced_i = clip_low_f64(psced_p, 0.0);
    let betn_i = clip_low_f64(betn_p, 0.0);
    let stbet_i = stbet_p;
    let mue_i = clip_low_f64(mue_p, 0.0);
    let stmue_i = stmue_p;
    let themu_i = clip_low_f64(themu_p, 0.0);
    let stthemu_i = stthemu_p;
    let cs_i = clip_low_f64(cs_p, 0.0);
    let stcs_i = stcs_p;
    let thecs_i = clip_low_f64(thecs_p, 0.0);
    let stthecs_i = stthecs_p;
    let xcor_i = clip_low_f64(xcor_p, 0.0);
    let stxcor_i = stxcor_p;
    let feta_i = clip_low_f64(feta_p, 0.0);
    let rs_i = clip_low_f64(rs_p, 0.0);
    let strs_i = strs_p;
    let rsb_i = clip_both_f64(rsb_p, -0.5, 1.0);
    let rsg_i = clip_low_f64(rsg_p, -0.5);
    let thesat_i = clip_low_f64(thesat_p, 0.0);
    let thesatac_i = clip_low_f64(thesatac_p, 0.0);
    let stthesat_i = stthesat_p;
    let thesatb_i = clip_both_f64(thesatb_p, -0.5, 1.0);
    let thesatg_i = clip_low_f64(thesatg_p, -0.5);
    let ax_i = clip_low_f64(ax_p, 2.0);
    let axac_i = clip_low_f64(axac_p, 2.0);
    let alp_i = clip_low_f64(alp_p, 0.0);
    let alpac_i = clip_low_f64(alpac_p, 0.0);
    let alp1_i = clip_low_f64(alp1_p, 0.0);
    let alp2_i = clip_low_f64(alp2_p, 0.0);
    let vp_i = clip_low_f64(vp_p, 1.0e-10);
    let a1_i = clip_low_f64(a1_p, 0.0);
    let a2_i = clip_low_f64(a2_p, 0.0);
    let sta2_i = sta2_p;
    let a3_i = clip_low_f64(a3_p, 0.0);
    let a4_i = clip_low_f64(a4_p, 0.0);
    let gco_i = clip_both_f64(gco_p, -10.0, 10.0);
    let mut iginv_i = clip_low_f64(iginv_p, 0.0);
    let mut igov_i = clip_low_f64(igov_p, 0.0);
    let mut igovd_i = clip_low_f64(igovd_p, 0.0);
    let stig_i = stig_p;
    let gc2_i = clip_both_f64(gc2_p, 0.0, 10.0);
    let gc3_i = clip_both_f64(gc3_p, -10.0, 10.0);
    let (gc2ov_i, gc3ov_i) = if m.swigate == 2 {
        (clip_both_f64(gc2ov_p, 0.0, 10.0), clip_both_f64(gc3ov_p, -10.0, 10.0))
    } else {
        (gc2_i, gc3_i)
    };
    let chib_i = clip_low_f64(chib_p, 1.0);
    let agidl_i = clip_low_f64(agidl_p, 0.0);
    let mut agidld_i = clip_low_f64(agidld_p, 0.0);
    let bgidl_i = clip_low_f64(bgidl_p, 0.0);
    let mut bgidld_i = clip_low_f64(bgidld_p, 0.0);
    let stbgidl_i = stbgidl_p;
    let mut stbgidld_i = stbgidld_p;
    let cgidl_i = cgidl_p;
    let mut cgidld_i = cgidld_p;
    let cox_i = clip_low_f64(cox_p, 0.0);
    let cgov_i = clip_low_f64(cgov_p, 0.0);
    let mut cgovd_i = clip_low_f64(cgovd_p, 0.0);
    let fcgovacc_i = clip_both_f64(fcgovacc_p, 0.0, 1.0);
    let mut fcgovaccd_i = clip_both_f64(fcgovaccd_p, 0.0, 1.0);
    let cgovaccg_i = clip_both_f64(cgovaccg_p, 0.1, 1.0);
    let cgbov_i = clip_low_f64(cgbov_p, 0.0);
    let cinr_i = clip_low_f64(cinr_p, 0.0);
    let mut cinrd_i = clip_low_f64(cinrd_p, 0.0);
    let dvfbinr_i = dvfbinr_p;
    let fcinrdep_i = clip_both_f64(fcinrdep_p, 0.0, 1.0);
    let fcinracc_i = clip_both_f64(fcinracc_p, 0.0, 1.0);
    let axinr_i = clip_both_f64(axinr_p, 1.0e-2, 1.0);
    let cfr_i = clip_low_f64(cfr_p, 0.0);
    let mut cfrd_i = clip_low_f64(cfrd_p, 0.0);
    let fnt_i = clip_low_f64(fnt_p, 0.0);
    let fntexc_i = clip_low_f64(fntexc_p, 0.0);
    let nfa_i = clip_low_f64(nfa_p, 0.0);
    let nfb_i = clip_low_f64(nfb_p, 0.0);
    let nfc_i = clip_low_f64(nfc_p, 0.0);
    let ef_i = clip_low_f64(ef_p, 0.0);
    let vfbedge_i = vfbedge_p;
    let stvfbedge_i = stvfbedge_p;
    let dphibedge_i = dphibedge_p;
    let neffedge_i = clip_both_f64(neffedge_p, 1.0e20, 1.0e26);
    let ctedge_i = clip_low_f64(ctedge_p, 0.0);
    let betnedge_i = clip_low_f64(betnedge_p, 0.0);
    let stbetedge_i = stbetedge_p;
    let psceedge_i = clip_low_f64(psceedge_p, 0.0);
    let pscebedge_i = clip_both_f64(pscebedge_p, 0.0, 1.0);
    let pscededge_i = clip_low_f64(pscededge_p, 0.0);
    let cfedge_i = clip_low_f64(cfedge_p, 0.0);
    let cfdedge_i = clip_low_f64(cfdedge_p, 0.0);
    let cfbedge_i = clip_both_f64(cfbedge_p, 0.0, 1.0);
    let fntedge_i = clip_low_f64(fntedge_p, 0.0);
    let nfaedge_i = clip_low_f64(nfaedge_p, 0.0);
    let nfbedge_i = clip_low_f64(nfbedge_p, 0.0);
    let nfcedge_i = clip_low_f64(nfcedge_p, 0.0);
    let efedge_i = clip_low_f64(efedge_p, 0.0);
    let rg_i = clip_low_f64(rg_p, 0.0);
    let rse_i = clip_low_f64(rse_p, 0.0);
    let rde_i = clip_low_f64(rde_p, 0.0);
    let rbulk_i = clip_low_f64(rbulk_p, 0.0);
    let rjuns_i = clip_low_f64(rjuns_p, 0.0);
    let rjund_i = clip_low_f64(rjund_p, 0.0);
    let rwell_i = clip_low_f64(rwell_p, 0.0);

    let mult_i = clip_low_f64(inst.mult * nf_i, 0.0);
    let factuo_i = inst.factuo;
    let delvto_i = inst.delvto;
    let factuoedge_i = inst.factuoedge;
    let delvtoedge_i = inst.delvtoedge;

    if m.swjunasym == 0 {
        toxovd_i = toxov_i;
        novd_i = nov_i;
        agidld_i = agidl_i;
        bgidld_i = bgidl_i;
        stbgidld_i = stbgidl_i;
        cgidld_i = cgidl_i;
        igovd_i = igov_i;
        cgovd_i = cgov_i;
        fcgovaccd_i = fcgovacc_i;
        cinrd_i = cinr_i;
        cfrd_i = cfr_i;
    }

    // `PSP103_module.include:720-854`
    let epsox = EPSO * epsrox_i;
    let cox_prime = epsox / tox_i;
    let tox_sq = tox_i * tox_i;
    let cox_over_q = cox_prime / QELE;
    let neffac_i = clip_both_f64(facneffac_i * neff_i, 1.0e20, 1.0e26);

    let mut qq = 0.0;
    if m.qmc > 0.0 {
        qq = 0.4 * QMN * m.qmc * real::pow(cox_prime, TWO_THIRDS);
        if is_pmos {
            qq = (QMP / QMN) * qq;
        }
    }

    let e_eff0 = 1.0e-8 * cox_prime / EPSSI;
    let (eta_mu, eta_mu1) = if is_pmos {
        (ONE_THIRD * feta_i, ONE_THIRD)
    } else {
        (0.5 * feta_i, 0.5)
    };
    let inv_ax = 1.0 / ax_i;
    let inv_vp = 1.0 / vp_i;

    let coxov_prime = epsox / toxov_i;
    let coxov_prime_d = epsox / toxovd_i;
    let gov_s = (2.0 * QELE * nov_i * EPSSI * inv_phita).sqrt() / coxov_prime;
    let gov_d = (2.0 * QELE * novd_i * EPSSI * inv_phita).sqrt() / coxov_prime_d;
    let gov2_s = gov_s * gov_s;
    let gov2_d = gov_d * gov_d;
    let ln_expm1 = |x: f64| {
        if x > 500.0 {
            x
        } else {
            real::ln(real::exp(x) - 1.0)
        }
    };
    let dxgb_ov_th =
        ln_expm1(cgovaccg_i * 0.005 * inv_phita) / cgovaccg_i - ln_expm1(0.005 * inv_phita);
    let dxgb_ov_s = real::ln(0.5 * gov_s) + dxgb_ov_th;
    let dxgb_ov_d = real::ln(0.5 * gov_d) + dxgb_ov_th;
    let (sp_ov_eps2_s, sp_ov_a_s, sp_ov_delta1_s) = sp_ov_init(gov_s, gov2_s);
    let (sp_ov_eps2_d, sp_ov_a_d, sp_ov_delta1_d) = sp_ov_init(gov_d, gov2_d);

    // `TempScaling` (`PSP103_macrodefs.include:306-431`)
    let mut phib_dc = eg
        + dphib_i
        + 2.0 * phit * real::ln(neff_i * real::pow(phib_fac, -0.75) * 4.0e-26);
    phib_dc = max_f64(phib_dc, 5.0e-2);
    let mut g_0_dc = (2.0 * QELE * neff_i * EPSSI * inv_phit).sqrt() / cox_prime;

    let kp = if np_i > 0.0 {
        let arg2max = 8.0e7 / tox_sq;
        let np = max_f64(5.0e24, max_f64(np_i, arg2max));
        2.0 * cox_prime * cox_prime * phit / (QELE * np * EPSSI)
    } else {
        0.0
    };

    let qlim2 = 100.0 * phit * phit;
    if m.qmc > 0.0 {
        let qb0 = (phit * g_0_dc * g_0_dc * phib_dc).sqrt();
        let dphibq = 0.75 * qq * real::pow(qb0, TWO_THIRDS);
        phib_dc += dphibq;
        g_0_dc *= 1.0 + 2.0 * TWO_THIRDS * dphibq / qb0;
    }
    let sqrt_phib_dc = phib_dc.sqrt();
    let phix_dc = 0.95 * phib_dc;
    let aphi_dc = 0.0025 * phib_dc * phib_dc;
    let bphi_dc = aphi_dc;
    let phix2_dc = 0.5 * bphi_dc.sqrt();
    let phix1_dc = mina_f64(phix_dc - phix2_dc, 0.0, aphi_dc);
    let alpha_b = 0.5 * (phib_dc + eg);
    let us1 = (vsbnud_i + phib_dc).sqrt() - sqrt_phib_dc;
    let us21 = (vsbnud_i + dvsbnud_i + phib_dc).sqrt() - sqrt_phib_dc - us1;

    let mut phib_ac = eg
        + dphib_i
        + delvtac_i
        + 2.0 * phit * real::ln(neffac_i * real::pow(phib_fac, -0.75) * 4.0e-26);
    phib_ac = max_f64(phib_ac, 5.0e-2);
    let mut g_0_ac = (2.0 * QELE * neffac_i * EPSSI * inv_phit).sqrt() / cox_prime;
    if m.qmc > 0.0 {
        let qb0 = (phit * g_0_ac * g_0_ac * phib_ac).sqrt();
        let dphibq = 0.75 * qq * real::pow(qb0, TWO_THIRDS);
        phib_ac += dphibq;
        g_0_ac *= 1.0 + 2.0 * TWO_THIRDS * dphibq / qb0;
    }
    let phix_ac = 0.95 * phib_ac;
    let aphi_ac = 0.0025 * phib_ac * phib_ac;
    let bphi_ac = aphi_ac;
    let phix2_ac = 0.5 * bphi_ac.sqrt();
    let phix1_ac = mina_f64(phix_ac - phix2_ac, 0.0, aphi_ac);

    let vfb_t = vfb_i + stvfb_i * delt * (1.0 + st2vfb_i * delt) + delvto_i;
    let ct_t = ct_i * real::exp(stct_i * ln_rtn);
    let ctg_t = ctg_i / rtn;

    let betn_t = betn_i * real::exp(stbet_i * ln_rtn);
    let bet_i = factuo_i * betn_t * cox_prime;
    let themu_t = themu_i * real::exp(stthemu_i * ln_rtn);
    let mue_t = mue_i * real::exp(stmue_i * ln_rtn);
    let thecs_t = thecs_i * real::exp(stthecs_i * ln_rtn);
    let cs_t = cs_i * real::exp(stcs_i * ln_rtn);
    let xcor_t = xcor_i * real::exp(stxcor_i * ln_rtn);

    let rs_t = rs_i * real::exp(strs_i * ln_rtn);
    let ther_i = 2.0 * bet_i * rs_t;

    let tf_thesat = real::exp(stthesat_i * ln_rtn);
    let thesat_t = thesat_i * tf_thesat;
    let thesatac_t = thesatac_i * tf_thesat;

    let a2_t = a2_i * real::exp(-sta2_i * ln_rtn);

    let nt = fnt_i * 4.0 * KBOL * tkd;
    let sfl_prefac = phit * phit * bet_i / cox_over_q;

    let (
        vfbedge_t,
        betedge_i,
        phit0edge,
        phibedge,
        gfedge,
        gfedge2,
        lngfedge2,
        phixedge,
        aphiedge,
        bphiedge,
        phix1edge,
        sfl_prefac_edge,
        ntedge,
    ) = if m.swedge != 0 && betnedge_i > 0.0 {
        let vfbedge_t = vfbedge_i + stvfbedge_i * delt + delvtoedge_i;
        let betnedge_t = betnedge_i * real::exp(stbetedge_i * ln_rtn);
        let betedge_i = factuoedge_i * betnedge_t * cox_prime;
        let phit0edge = phit * (1.0 + ctedge_i * rtn);
        let phibedge = max_f64(
            eg + dphibedge_i
                + 2.0 * phit0edge * real::ln(neffedge_i * real::pow(phib_fac, -0.75) * 4.0e-26),
            5.0e-2,
        );
        let gfedge = (2.0 * QELE * neffedge_i * EPSSI * inv_phit).sqrt() / cox_prime;
        let gfedge2 = gfedge * gfedge;
        let lngfedge2 = real::ln(gfedge2);
        let phixedge = 0.95 * phibedge;
        let aphiedge = 0.0025 * phibedge * phibedge;
        let bphiedge = aphiedge;
        let phix2edge = 0.5 * bphiedge.sqrt();
        let phix1edge = mina_f64(phixedge - phix2edge, 0.0, aphiedge);
        let sfl_prefac_edge = phit * phit * betedge_i / cox_over_q;
        let ntedge = fntedge_i * 4.0 * KBOL * tkd;
        (
            vfbedge_t,
            betedge_i,
            phit0edge,
            phibedge,
            gfedge,
            gfedge2,
            lngfedge2,
            phixedge,
            aphiedge,
            bphiedge,
            phix1edge,
            sfl_prefac_edge,
            ntedge,
        )
    } else {
        (0.0, 0.0, phit, 0.05, 1.0, 1.0, 0.0, 0.0, 1.0e-4, 1.0e-4, 0.0, 0.0, 1.0)
    };

    // Gate leakage, GIDL, inner fringe, noise (`PSP103_module.include:772-854`)
    let inv_chib = 1.0 / chib_i;
    let b_fact = 4.0 * ONE_THIRD * (2.0 * QELE * MELE * chib_i).sqrt() / HBAR;
    let bch = b_fact * tox_i;
    let bov = b_fact * toxov_i;
    let bov_d = b_fact * toxovd_i;
    let gcq = if gc3_i < 0.0 { -0.495 * gc2_i / gc3_i } else { 0.0 };
    let gcqov = if m.swigate == 2 {
        if gc3ov_i < 0.0 {
            -0.495 * gc2ov_i / gc3ov_i
        } else {
            0.0
        }
    } else {
        gcq
    };
    let tf_ig = real::pow(rta, stig_i);
    iginv_i *= tf_ig;
    igov_i *= tf_ig;
    igovd_i *= tf_ig;

    let agidls = agidl_i * 4.0e-18 / (toxov_i * toxov_i);
    let agidlds = agidld_i * 4.0e-18 / (toxovd_i * toxovd_i);
    let bgidl_t = bgidl_i * max_f64(1.0 + stbgidl_i * delta_ta, 0.0);
    let bgidls = bgidl_t * toxov_i * 5.0e8;
    let bgidld_t = bgidld_i * max_f64(1.0 + stbgidld_i * delta_ta, 0.0);
    let bgidlds = bgidld_t * toxovd_i * 5.0e8;

    let vinr_max = if fcinracc_i > 1.0e-10 { 0.75 / fcinracc_i } else { 0.0 };
    let ainr = axinr_i * axinr_i;
    let fac_exc = MELE * 1.0e9 * fntexc_i;

    let ggate = if rg_i > 0.0 { 1.0 / rg_i } else { 0.0 };
    let gsource = if rse_i > 0.0 { 1.0 / rse_i } else { 0.0 };
    let gdrain = if rde_i > 0.0 { 1.0 / rde_i } else { 0.0 };
    let gbulk = if rbulk_i > 0.0 { 1.0 / rbulk_i } else { 0.0 };
    let gjuns = if rjuns_i > 0.0 { 1.0 / rjuns_i } else { 0.0 };
    let gjund = if rjund_i > 0.0 { 1.0 / rjund_i } else { 0.0 };
    let gwell = if rwell_i > 0.0 { 1.0 / rwell_i } else { 0.0 };

    // JUNCAP areas & perimeters (`PSP103_module.include:856-898`)
    let jww = if m.swgeo == 0 { clip_low_f64(jw_i, LG_CLIPLOW) } else { we };
    let jwcorr = if m.swjuncap == 3 { 1.0 } else { 0.0 };
    let (mut abs_i, mut lss_i, mut lgs_i, mut abd_i, mut lsd_i, mut lgd_i) = (
        inst.absource * inv_nf,
        inst.lssource * inv_nf,
        inst.lgsource * inv_nf,
        inst.abdrain * inv_nf,
        inst.lsdrain * inv_nf,
        inst.lgdrain * inv_nf,
    );
    if m.swjuncap == 2 || m.swjuncap == 3 {
        abs_i = inst.as_ * inv_nf;
        lss_i = inst.ps * inv_nf - jwcorr * jww;
        lgs_i = jww;
        abd_i = inst.ad * inv_nf;
        lsd_i = inst.pd * inv_nf - jwcorr * jww;
        lgd_i = jww;
    }
    let (absource_i, lssource_i, lgsource_i, abdrain_i, lsdrain_i, lgdrain_i) =
        if m.swjuncap == 1 || m.swjuncap == 2 || m.swjuncap == 3 {
            (
                clip_low_f64(abs_i, AB_CLIPLOW),
                clip_low_f64(lss_i, LS_CLIPLOW),
                clip_low_f64(lgs_i, LG_CLIPLOW),
                clip_low_f64(abd_i, AB_CLIPLOW),
                clip_low_f64(lsd_i, LS_CLIPLOW),
                clip_low_f64(lgd_i, LG_CLIPLOW),
            )
        } else {
            (0.0, 0.0, 0.0, 0.0, 0.0, 0.0)
        };

    let (juncap_s, juncap_d) = init_juncap_sides(
        m,
        tka,
        inst.ifactor,
        inst.cfactor,
        absource_i,
        lssource_i,
        lgsource_i,
        abdrain_i,
        lsdrain_i,
        lgdrain_i,
    );

    let scale_i = inst.m_factor * mult_i;
    let sqrt_scale_i = scale_i.sqrt();
    let active = scale_i > 0.0;

    let shape = Shape {
        is_pmos,
        swigate: if active && (iginv_i > 0.0 || igov_i > 0.0 || igovd_i > 0.0) {
            m.swigate
        } else {
            0
        },
        swimpact: active && m.swimpact != 0 && a1_i > 0.0,
        swgidl: active && m.swgidl != 0 && (agidl_i > 0.0 || agidld_i > 0.0),
        swnud: m.swnud,
        swedge: active && m.swedge != 0,
        swdelvtac: m.swdelvtac != 0,
        swqsat: m.swqsat != 0,
        swqpart: m.swqpart == 1,
        swfix: m.swfix > 0,
        swjuncap: active && m.swjuncap > 0,
        swjunexp: m.swjunexp > 0.5,
        has_rg: active && rg_i > 0.0,
        has_rse: active && rse_i > 0.0,
        has_rde: active && rde_i > 0.0,
        has_rwell: active && rwell_i > 0.0,
        has_rbulk: active && rbulk_i > 0.0,
        has_rjuns: active && rjuns_i > 0.0,
        has_rjund: active && rjund_i > 0.0,
        has_noi: has_noise_analysis && active && m.swign == 1 && bet_i > 0.0 && nt > 0.0,
    };

    let scaled = ScaledParams {
        chnl_type: m.chnl_type,
        mult_i,
        m_factor: inst.m_factor,
        scale_i,
        sqrt_scale_i,
        tkd,
        phit,
        inv_phit,
        phita,
        inv_phita,
        nt0,
        nt,
        ntedge,
        swign: f64::from(m.swign),
        vfb_t,
        phib_dc,
        sqrt_phib_dc,
        g_0_dc,
        phix_dc,
        aphi_dc,
        bphi_dc,
        phix1_dc,
        alpha_b,
        gfacnud_i,
        us1,
        us21,
        phib_ac,
        g_0_ac,
        phix_ac,
        aphi_ac,
        bphi_ac,
        phix1_ac,
        kp,
        qq,
        qlim2,
        dnsub_i,
        vnsub_i,
        nslp_i,
        ct_t,
        ctg_i,
        ctg_t,
        ctb_i,
        cf_i,
        cfac_i,
        cfd_i,
        cfb_i,
        psce_i,
        psced_i,
        psceb_i,
        bet_i,
        mue_t,
        themu_t,
        cs_t,
        thecs_t,
        xcor_t,
        e_eff0,
        eta_mu,
        eta_mu1,
        ther_i,
        rsb_i,
        rsg_i,
        thesat_t,
        thesatac_t,
        thesatb_i,
        thesatg_i,
        ax_i,
        inv_ax,
        axac_i,
        alp_i,
        alpac_i,
        alp1_i,
        alp2_i,
        inv_vp,
        gov_s,
        gov2_s,
        sp_ov_eps2_s,
        sp_ov_a_s,
        sp_ov_delta1_s,
        dxgb_ov_s,
        gov_d,
        gov2_d,
        sp_ov_eps2_d,
        sp_ov_a_d,
        sp_ov_delta1_d,
        dxgb_ov_d,
        gco_i,
        iginv_i,
        igov_i,
        igovd_i,
        gc2_i,
        gc3_i,
        gc2ov_i,
        gc3ov_i,
        chib_i,
        inv_chib,
        bch,
        bov,
        bov_d,
        gcq,
        gcqov,
        agidl_i,
        agidld_i,
        agidls,
        agidlds,
        bgidls,
        bgidlds,
        cgidl_i,
        cgidld_i,
        a1_i,
        a2_t,
        a3_i,
        a4_i,
        cox_i,
        cgov_i,
        cgovd_i,
        fcgovacc_i,
        fcgovaccd_i,
        cgovaccg_i,
        cgbov_i,
        cinr_i,
        cinrd_i,
        dvfbinr_i,
        fcinrdep_i,
        fcinracc_i,
        vinr_max,
        ainr,
        cfr_i,
        cfrd_i,
        betnedge_i,
        betedge_i,
        vfbedge_t,
        phit0edge,
        phibedge,
        gfedge,
        gfedge2,
        lngfedge2,
        phixedge,
        aphiedge,
        bphiedge,
        phix1edge,
        psceedge_i,
        pscededge_i,
        pscebedge_i,
        cfedge_i,
        cfdedge_i,
        cfbedge_i,
        cox_over_q,
        sfl_prefac,
        fntexc_i,
        fac_exc,
        nfa_i,
        nfb_i,
        nfc_i,
        ef_i,
        sfl_prefac_edge,
        nfaedge_i,
        nfbedge_i,
        nfcedge_i,
        efedge_i,
        ggate,
        gsource,
        gdrain,
        gbulk,
        gjuns,
        gjund,
        gwell,
        le,
        we,
        nf_i,
        juncap_s,
        juncap_d,
    };

    Ok((shape, scaled))
}
