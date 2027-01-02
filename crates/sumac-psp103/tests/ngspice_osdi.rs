/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Direct referee comparisons against `ngspice 47` + `psp103.osdi` across
//! `SWGEO = 0, 1, 2`, temperatures `-40, 27, 125 C`, double-solve DC operating
//! points, AC four-port admittances, negative-`vds` and correlated `SWIGN = 1`
//! noise (`vds > 0` and `vds < 0`), drain-source reversal symmetry, and IHP
//! SG13G2 subcircuit multipliers with off-state `gmin`.

#[path = "../../sumac-circuit/tests/common/raw.rs"]
mod raw;

use sumac_circuit::{Circuit, SweepScale};
use sumac_device::DeviceBuilder;
use sumac_engine::Simulator;
use sumac_netlist::{Deck, Dialect, Variant};
use sumac_num::C64;
use sumac_psp103::Psp103;
use std::path::{Path, PathBuf};
use std::process::Command;

fn all_builders() -> Vec<&'static dyn DeviceBuilder> {
    let mut list = sumac_models::builders();
    list.push(&sumac_bsim4::Bsim4);
    list.push(&Psp103);
    list
}

/// The folders that may hold `deps` and `install`: `$SUMAC_REFEREE_ROOT`, or else those that the repository lies in.
fn roots() -> Vec<PathBuf> {
    match std::env::var_os("SUMAC_REFEREE_ROOT") {
        Some(root) => vec![PathBuf::from(root)],
        None => Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().map(PathBuf::from).collect(),
    }
}

/// The file that `variable` names, or the first that is there of `places` below the roots.
fn find(variable: &str, places: &[&str]) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(variable).map(PathBuf::from) {
        assert!(path.is_file(), "{variable} names '{}', which is not a file", path.display());
        return Some(path.canonicalize().unwrap_or(path));
    }
    let found = roots().into_iter().flat_map(|root| places.iter().map(move |place| root.join(place))).find(|p| p.is_file());
    found.map(|path| path.canonicalize().unwrap_or(path))
}

/// ngspice and the compiled model: in the folder `osdi` beside the models of the kit, where the kit's own script puts it,
/// or where the kit comparison looks as well (tests/kit/ihp.py).
fn find_ngspice_and_osdi(test_name: &str) -> Option<(PathBuf, PathBuf)> {
    let Some(ngspice) = find("SUMAC_NGSPICE", &["install/ngspice/bin/ngspice"]) else {
        println!("skipped {test_name}: no ngspice; set SUMAC_NGSPICE to its path");
        return None;
    };
    let beside = ihp_models().map(|models| models.with_file_name("osdi").join("psp103.osdi"));
    let osdi = match beside.filter(|p| p.is_file() && std::env::var_os("SUMAC_PSP103_OSDI").is_none()) {
        Some(osdi) => Some(osdi),
        None => find("SUMAC_PSP103_OSDI", &["deps/openvaf-r/osdi-ihp/psp103.osdi", "install/ngspice/lib/ngspice/psp103.osdi"]),
    };
    let Some(osdi) = osdi else {
        println!("skipped {test_name}: no psp103.osdi; set SUMAC_PSP103_OSDI to its path");
        return None;
    };
    Some((ngspice, osdi))
}

/// The folder with `cornerMOSlv.lib` of SG13G2: `$SUMAC_IHP_HBT` itself or in the kit that it names, as in the finder of
/// `crates/sumac/tests/tools`. A folder with the three bipolar files only has none of it.
fn ihp_models() -> Option<PathBuf> {
    let named = std::env::var_os("SUMAC_IHP_HBT").map(PathBuf::from);
    let places = named.clone().map_or_else(|| roots().iter().map(|root| root.join("deps/ihp-sg13g2")).collect(), |n| vec![n]);
    let folders: Vec<PathBuf> = places
        .iter()
        .flat_map(|place| ["", "ihp-sg13g2/libs.tech/ngspice/models", "libs.tech/ngspice/models"].map(|folder| place.join(folder)))
        .collect();
    let there = |file: &str| folders.iter().find(|folder| folder.join(file).is_file());
    if let Some(named) = named {
        assert!(there("cornerHBT.lib").is_some(), "SUMAC_IHP_HBT names '{}', where the models are not", named.display());
    }
    there("cornerMOSlv.lib").map(|folder| folder.canonicalize().unwrap_or_else(|_| folder.clone()))
}

fn find_ihp_models(test_name: &str) -> Option<PathBuf> {
    let models = ihp_models();
    if models.is_none() {
        println!("skipped {test_name}: no MOSFETs of SG13G2; set SUMAC_IHP_HBT to the folder with its models");
    }
    models
}

struct TempWork {
    dir: PathBuf,
}

impl TempWork {
    fn new(tag: &str, osdi: &Path, include_dir: Option<&Path>) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "psp103_referee_{}_{}",
            std::process::id(),
            tag
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut init = format!(
            "set num_threads=1\nset ngbehavior=hsa\nosdi {}\n",
            osdi.display()
        );
        if let Some(inc) = include_dir {
            init.push_str(&format!("set sourcepath = ( . {} )\n", inc.display()));
        }
        std::fs::write(dir.join(".spiceinit"), init).unwrap();
        Self { dir }
    }

    fn run_ngspice(&self, ngspice: &Path, name: &str, deck: &str) -> Vec<raw::Plot> {
        let cir = self.dir.join(format!("{name}.cir"));
        let raw_path = self.dir.join(format!("{name}.raw"));
        let log_path = self.dir.join(format!("{name}.log"));
        std::fs::write(&cir, deck).unwrap();
        let out = Command::new(ngspice)
            .current_dir(&self.dir)
            .args(["-b", "-r"])
            .arg(&raw_path)
            .arg("-o")
            .arg(&log_path)
            .arg(&cir)
            .output()
            .expect("failed to launch ngspice");
        let log = std::fs::read_to_string(&log_path).unwrap_or_default();
        assert!(out.status.success(), "ngspice failed on {name}:\n{log}");
        let lower = log.to_lowercase();
        assert!(
            !lower.contains("gmin stepping") && !lower.contains("source stepping"),
            "ngspice fell back to homotopy stepping on {name}:\n{log}"
        );
        let bytes = std::fs::read(&raw_path).expect("missing ngspice raw output");
        raw::read(&bytes)
    }
}

impl Drop for TempWork {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn build_sim(deck: &str, include_dir: Option<&Path>) -> (Circuit, Simulator) {
    let mut dialect = Dialect::default();
    if let Some(inc) = include_dir {
        dialect.include_dirs.push(inc.to_path_buf());
    }
    let parsed = Deck::parse(deck, Path::new("referee.cir"), &dialect).unwrap();
    let circuit = parsed.elaborate(&Variant::default()).unwrap();
    let sim = Simulator::new(circuit.clone(), &all_builders()).unwrap();
    (circuit, sim)
}

const SYNTHETIC_MODELS: &str = "\
.model n_global psp103va (
+ type=1 tr=27 swgeo=1 swigate=1 swimpact=1 swgidl=1 swjuncap=3 swjunasym=1
+ swnud=2 swedge=1 swdelvtac=1 swqsat=1 swqpart=0 swign=1 qmc=1
+ toxo=2.2n toxovo=2.2n toxovdo=2.3n lov=25n lovd=24n nsubo=3e23 npo=4e26
+ vfbo=-0.92 uo=0.042 mueo=0.6 themuo=1.6 cso=0.2 thesato=0.25
+ alpl=0.015 alp1l1=0.008 alp2l1=0.005 cfl=5e-8
+ a1o=1.2 a2o=12 a3o=0.7 a4o=0.1
+ iginvlw=1e-4 igovw=2e-5 igovdw=2.2e-5 agidlw=1e-9 agidldw=1.1e-9 bgidlo=41 bgidldo=41
+ cgbovl=1e-17 cinrw=1.5e-16 cinrdw=1.4e-16 fcinrdepo=0.4 fcinracco=0.3
+ fcgovacco=0.25 fcgovaccdo=0.25 cfrw=1.2e-16 cfrdw=1.2e-16
+ gfacnudo=1.15 vsbnudo=0.2 dvsbnudo=0.6
+ nsubedgeo=5e23 vfbedgeo=-0.85 wedge=20n nfaedgelw=1e23
+ rshg=8 rint=5e-12 rsh=12 rshd=14 rbulko=40 rwello=30 rjunso=25 rjundo=28
+ kuo=1e-7 kvtho=2e-8 stetao=1e-8 kvthoweo=1e-3 kuoweo=-2e-3 fntexcl=1e-6)

.model p_binned psp103va (
+ type=-1 tr=27 swgeo=2 swigate=2 swimpact=1 swgidl=1 swjuncap=3 swjunexp=1
+ swqpart=1 swign=1
+ potox=2.4n potoxov=2.4n potoxovd=2.4n povfb=-0.95 plvfb=-0.01 pwvfb=0.005
+ poneff=2.8e23 ponp=3.5e26 pobetn=0.012 plbetn=0.002 pwbetn=0.003
+ pomue=0.45 pothemu=1.5 pothesat=0.18 poalp=0.02 pocf=0.01
+ pocox=2e-14 pocgov=5e-16 pocgovd=5e-16 pofcgovacc=0.2 pofcgovaccd=0.2
+ pocfr=2e-16 pocfrd=2e-16 poiginv=1e-15 poigov=2e-16 poigovd=2e-16
+ pogc2ov=0.37 pogc3ov=-0.06 poagidl=1e-13 poagidld=1e-13 poa1=0.8 poa2=14 rint=4e-12)

.model n_local psp103va (
+ type=1 swgeo=0 swjuncap=2 swign=1 tox=2.2n neff=3.5e23 vfb=-0.88 betn=0.08
+ cox=1.5e-14 cgov=4e-16 cgovd=4e-16 rg=20 rse=6 rde=7)

.model n_edge psp103va (
+ type=1 swgeo=0 swedge=1 swnud=1 swign=0 gfacnud=0.3 vsbnud=0.1 dvsbnud=0.3 vfb=-0.5 neff=5e23
+ vfbedge=-1.6 ct=0.3 psce=0.1 psceb=1 betn=0.07 betnedge=0.01 nfa=0 nfb=0 nfaedge=0 nfbedge=0)
";

#[test]
fn osdi_dc_ac_and_negative_vds_noise_across_modes_and_temperatures() {
    let Some((ngspice, osdi)) = find_ngspice_and_osdi("osdi_dc_ac_and_negative_vds_noise_across_modes_and_temperatures")
    else {
        return;
    };
    let work = TempWork::new("modes", &osdi, None);

    // 1. Double-solve DC comparison (`dc vq 0 1 1`, taking second solve k = 1 to defeat
    //    ngspice+OSDI single-sweep internal state carryover) across -40, 27, 125 C.
    let biases: &[(f64, f64, f64, f64)] = &[
        (1.05, 1.10, 0.05, -0.20), // NMOS fwd sat / PMOS rev
        (0.15, 0.95, 0.00, -0.10), // NMOS triode
        (0.85, 0.25, 0.00, 0.00),  // NMOS subthreshold
        (0.60, -0.8, 0.00, 0.10),  // NMOS accumulation / GIDL
        (-0.75, 0.9, 0.10, -0.15), // NMOS reverse Vds < 0
        (-1.0, -1.1, 0.00, 0.20),  // PMOS fwd sat
    ];

    for temp in [-40.0, 27.0, 125.0] {
        for (bi, &(vd, vg, vs, vb)) in biases.iter().enumerate() {
            let body = format!(
                "dc check\n\
                 .options gmin=1e-12 reltol=1e-6 vntol=1e-9 abstol=1e-13\n\
                 .temp {temp}\n\
                 {SYNTHETIC_MODELS}\n\
                 Vq q 0 0\nRq q 0 1k\n\
                 Vd1 d1 0 {vd}\nVg1 g1 0 {vg}\nVs1 s1 0 {vs}\nVb1 b1 0 {vb}\n\
                 N1 d1 g1 s1 b1 n_global w=2u l=0.15u nf=2 mult=2 as=0.8p ad=0.7p ps=3.2u pd=3u nrs=0.5 nrd=0.6 sa=0.35u sb=0.45u sd=0.38u sca=0.05 scb=0.02 scc=0.005\n\
                 Vd2 d2 0 {vd}\nVg2 g2 0 {vg}\nVs2 s2 0 {vs}\nVb2 b2 0 {vb}\n\
                 N2 d2 g2 s2 b2 p_binned w=1.8u l=0.25u nf=2 as=0.65p ad=0.65p ps=3.1u pd=3.1u\n\
                 Vd3 d3 0 {vd}\nVg3 g3 0 {vg}\nVs3 s3 0 {vs}\nVb3 b3 0 {vb}\n\
                 N3 d3 g3 s3 b3 n_local absource=0.5p abdrain=0.45p lssource=1.5u lsdrain=1.4u lgsource=1u lgdrain=1u\n"
            );
            let ng_deck = format!("{body}.dc Vq 0 1 1\n.end\n");
            let plots = work.run_ngspice(&ngspice, &format!("dc_{temp}_{bi}"), &ng_deck);
            let plot = &plots[0];
            assert_eq!(plot.len(), 2);

            let (c, mut sim) = build_sim(&ng_deck, None);
            let x = sim.op().unwrap().to_vec();

            for idx in 1..=3 {
                let ig_ref = plot.real(&format!("i(vg{idx})"))[1].abs();
                for term in ["d", "g", "s", "b"] {
                    let src = format!("v{term}{idx}");
                    let got = x[sim.branch(c.find_device(&src).unwrap()).unwrap() as usize];
                    let want = plot.real(&format!("i({src})"))[1];
                    let tol = 1.0e-6 * want.abs() + 1.0e-5 * ig_ref + 1.0e-16;
                    assert!(
                        (got - want).abs() <= tol,
                        "DC mismatch temp={temp} bias={bi} {src}: got={got:e}, want={want:e}, diff={:e}, tol={tol:e}",
                        (got - want).abs()
                    );
                }
            }
        }
    }

    // 2. Four-port AC Y-matrix comparison at 1 GHz (`G` and `omega * C`) at 27 C.
    let f_ac = 1.0e9;
    let omega = std::f64::consts::TAU * f_ac;
    let mut g_ours = [[0.0; 4]; 4];
    let mut c_ours = [[0.0; 4]; 4];
    let mut g_ref = [[0.0; 4]; 4];
    let mut c_ref = [[0.0; 4]; 4];
    let terms = ["d", "g", "s", "b"];
    for (col, &excited) in terms.iter().enumerate() {
        let ac_tag = |t: &str| if t == excited { "ac 1" } else { "ac 0" };
        let body = format!(
            "ac port {excited}\n\
             .options gmin=1e-12 reltol=1e-7 vntol=1e-10 abstol=1e-13\n\
             {SYNTHETIC_MODELS}\n\
             Vd d 0 0.95 {}\nVg g 0 1.05 {}\nVs s 0 0.05 {}\nVb b 0 -0.20 {}\n\
             N1 d g s b n_global w=2u l=0.15u nf=2 mult=2 as=0.8p ad=0.7p ps=3.2u pd=3u nrs=0.5 nrd=0.6 sa=0.35u sb=0.45u sd=0.38u\n",
            ac_tag("d"),
            ac_tag("g"),
            ac_tag("s"),
            ac_tag("b")
        );
        let plots = work.run_ngspice(
            &ngspice,
            &format!("ac_{excited}"),
            &format!("{body}.ac lin 1 {f_ac} {f_ac}\n.end\n"),
        );
        let plot = &plots[0];
        let (c, mut sim) = build_sim(&format!("{body}.end\n"), None);
        let mut resp = Vec::new();
        sim.ac(SweepScale::Linear, 1, f_ac, f_ac, |_f, x| resp = x.to_vec())
            .unwrap();
        for (row, &meas) in terms.iter().enumerate() {
            let src = format!("v{meas}");
            let u = sim.branch(c.find_device(&src).unwrap()).unwrap() as usize;
            let y_got: C64 = -resp[u];
            let col_name = format!("i({src})");
            let y_want = C64 {
                re: -plot.real(&col_name)[0],
                im: -plot.imaginary(&col_name)[0],
            };
            g_ours[row][col] = y_got.re;
            c_ours[row][col] = y_got.im / omega;
            g_ref[row][col] = y_want.re;
            c_ref[row][col] = y_want.im / omega;
        }
    }
    let max_c = c_ref
        .iter()
        .flatten()
        .fold(0.0_f64, |m, v| m.max(v.abs()));
    for r in 0..4 {
        for col in 0..4 {
            let g_tol = 1.0e-5 * g_ref[r][col].abs() + 1.0e-11;
            let c_tol = 1.0e-6 * max_c;
            assert!(
                (g_ours[r][col] - g_ref[r][col]).abs() <= g_tol,
                "AC G[{r}][{col}] mismatch: got {:e}, want {:e}",
                g_ours[r][col],
                g_ref[r][col]
            );
            assert!(
                (c_ours[r][col] - c_ref[r][col]).abs() <= c_tol,
                "AC C[{r}][{col}] mismatch: got {:e}, want {:e}, max_c={max_c:e}",
                c_ours[r][col],
                c_ref[r][col]
            );
        }
    }

    // 3. Correlated `SWIGN=1` + edge flicker/thermal noise across `1 Hz .. 100 GHz` at BOTH
    //    positive `vds > 0` AND negative `vds < 0` (verifying `|sigVds * Sfl|`, `|sigVds * Sfledge|`,
    //    and induced gate/drain `sig_vds` correlation sign on both NMOS and PMOS!). In `n_edge`
    //    the edge transistor makes the noise, with the `phit1` that the calculation for the charges
    //    has left.
    let noise_cases: &[(&str, &str, f64, f64, f64, f64)] = &[
        ("n_fwd", "n_global", 1.05, 1.00, 0.00, -0.15),
        ("n_rev", "n_global", 0.00, 1.00, 1.05, -0.15),
        ("n_rev_triode", "n_global", -0.25, 0.85, 0.00, -0.25),
        ("p_fwd", "p_binned", -1.05, -1.05, 0.00, 0.15),
        ("p_rev", "p_binned", 0.00, -1.05, -1.05, 0.15),
        ("n_edge", "n_edge", 0.20, 0.30, 0.00, -1.50),
    ];

    for &(tag, model, vd, vg, vs, vb) in noise_cases {
        for (port_tag, out_expr, use_diff) in [("vd", "v(d)", false), ("vds", "v(d,s)", true)] {
            let body = format!(
                "noise {tag} {port_tag}\n\
                 .options gmin=1e-12 reltol=1e-9 vntol=1e-12 abstol=1e-15\n\
                 {SYNTHETIC_MODELS}\n\
                 Vg g0 0 {vg} ac 1\nRg g0 g 10k\nVd d0 0 {vd}\nRd d0 d 500\nVs s0 0 {vs}\nRs s0 s 500\nVb b 0 {vb}\n\
                 N1 d g s b {model} w=2u l=0.18u nf=2 mult=2 as=0.8p ad=0.8p ps=3.2u pd=3.2u\n"
            );
            let ng_deck = format!("{body}.noise {out_expr} Vg dec 4 1 100g\n.end\n");
            let plots = work.run_ngspice(&ngspice, &format!("noi_{tag}_{port_tag}"), &ng_deck);
            let psd_plot = plots
                .iter()
                .find(|p| p.columns.iter().any(|c| c == "onoise_spectrum"))
                .expect("missing noise spectrum plot");
            let want_psd = psd_plot.real("onoise_spectrum");

            let (c, mut sim) = build_sim(&ng_deck, None);
            let out_nodes = if use_diff {
                (c.find_node("d").unwrap(), c.find_node("s").unwrap())
            } else {
                (c.find_node("d").unwrap(), 0)
            };
            let mut got_psd = Vec::new();
            sim.noise(
                out_nodes,
                c.find_device("vg").unwrap(),
                SweepScale::Decade,
                4,
                1.0,
                1.0e11,
                |pt| got_psd.push(pt.output),
            )
            .unwrap();
            assert_eq!(got_psd.len(), want_psd.len());
            // ngspice's raw `onoise_spectrum` is in V/sqrt(Hz), while `Simulator::noise`
            // reports power spectral density in V^2/Hz.
            for (k, (&got, &want_rms)) in got_psd.iter().zip(&want_psd).enumerate() {
                let want = want_rms * want_rms;
                let rel = (got - want).abs() / want.max(1e-35);
                assert!(
                    rel <= 1.0e-6,
                    "noise PSD mismatch on {tag} {port_tag} pt {k}: got={got:e}, want={want:e}, rel={rel:e}"
                );
            }
        }
    }
}

#[test]
fn osdi_sg13g2_subcircuit_multiplier_and_off_state_gmin() {
    let Some((ngspice, osdi)) =
        find_ngspice_and_osdi("osdi_sg13g2_subcircuit_multiplier_and_off_state_gmin")
    else {
        return;
    };
    let Some(models_dir) = find_ihp_models("osdi_sg13g2_subcircuit_multiplier_and_off_state_gmin")
    else {
        return;
    };
    let work = TempWork::new("sg13g2_gmin", &osdi, Some(&models_dir));

    for (tag, vg) in [("off_gmin", 0.0), ("active", 0.95)] {
        let body = format!(
            "sg13g2 subckt multiplier & gmin ({tag})\n\
             .options gmin=1e-9 reltol=1e-7 vntol=1e-10 abstol=1e-13\n\
             .lib cornerMOSlv.lib mos_tt\n\
             .lib cornerMOSCAP.lib moscap_tt\n\
             .lib cornerDIO.lib dio_tt\n\
             Vq q 0 0\nRq q 0 1k\n\
             Vd1 d1 0 1.2\nVg1 g1 0 {vg}\nVs1 s1 0 0\nVb1 b1 0 0\n\
             X1 d1 g1 s1 b1 sg13_lv_nmos w=1u l=0.13u ng=2 m=2\n\
             Vd2 d2 0 1.2\nVs2 s2 0 0\n\
             X2 d2 s2 nmoscl_2 m=2\n\
             Vg3 g3 0 {vg}\nVsub3 sub3 0 1.2\n\
             X3 g3 sub3 sg13_moscap_n w=2u l=2u m=3\n"
        );
        let plots = work.run_ngspice(
            &ngspice,
            &format!("sg13_{tag}"),
            &format!("{body}.dc Vq 0 1 1\n.end\n"),
        );
        let plot = &plots[0];
        let (c, mut sim) = build_sim(&format!("{body}.end\n"), Some(&models_dir));
        let x = sim.op().unwrap().to_vec();

        for src in ["vd1", "vg1", "vs1", "vb1", "vd2", "vs2", "vg3", "vsub3"] {
            let got = x[sim.branch(c.find_device(src).unwrap()).unwrap() as usize];
            let want = plot.real(&format!("i({src})"))[1];
            let tol = 1.0e-7 * want.abs() + 1.0e-15;
            assert!(
                (got - want).abs() <= tol,
                "SG13G2 {tag} {src} mismatch: got={got:e}, want={want:e}, diff={:e}",
                (got - want).abs()
            );
        }
    }
}

/// Every name that `.save @n1[...]` knows, but for our own, means what it means in the Verilog-A:
/// both types, both signs of `vds`, `mult` and `m`, and each way to set the switches.
#[test]
fn osdi_saved_names() {
    let Some((ngspice, osdi)) = find_ngspice_and_osdi("osdi_saved_names") else {
        return;
    };
    let work = TempWork::new("names", &osdi, None);
    let instance = "w=2u l=0.18u nf=2 as=0.8p ad=0.7p ps=3.2u pd=3u absource=0.5p abdrain=0.45p lssource=1.5u \
                    lsdrain=1.4u lgsource=1u lgdrain=1u";
    for (model, sign) in [("n_global", 1.0), ("p_binned", -1.0), ("n_local", 1.0), ("n_edge", 1.0)] {
        for (bi, (vd, vg, vb)) in
            [(1.1, 1.0, -0.2), (-0.8, 0.5, -1.0), (0.1, 1.1, 0.0), (-0.3, -0.6, -0.3), (1.0, 0.2, 0.0)].into_iter().enumerate()
        {
            let [vd, vg, vb] = [vd, vg, vb].map(|v: f64| v * sign);
            for m in [1.0, 3.0] {
                let body = format!(
                    "names of {model}\n\
                     .options gmin=1e-12 reltol=1e-9 vntol=1e-12 abstol=1e-15\n\
                     {SYNTHETIC_MODELS}\n\
                     Vq q 0 0\nRq q 0 1k\n\
                     Vd d 0 {vd}\nVg g 0 {vg}\nVs s 0 0\nVb b 0 {vb}\n\
                     N1 d g s b {model} {instance} mult=2 m={m}\n"
                );
                let (c, mut sim) = build_sim(&format!("{body}.end\n"), None);
                let x = sim.op().unwrap().to_vec();
                let device = c.find_device("n1").unwrap();
                let names: Vec<&str> = sim.internal_names(device).to_vec();
                let wanted = names.iter().map(|n| sim.internal(device, n).unwrap()).collect();
                let mut ours = Vec::new();
                sim.internals(&wanted, &x, 0.0, |v| ours.push(v));
                let ours: std::collections::HashMap<&str, f64> = names.iter().copied().zip(ours).collect();
                assert_eq!((ours["id"], ours["gmbs"]), (ours["ide"], ours["gmb"]));

                let theirs: Vec<&str> = names.iter().copied().filter(|n| !["id", "gmbs", "cgtot"].contains(n)).collect();
                let save: String = theirs.iter().map(|n| format!(" @n1[{n}]")).collect();
                let plots = work.run_ngspice(
                    &ngspice,
                    &format!("{model}_{bi}_{m}"),
                    &format!("{body}.save all{save}\n.dc Vq 0 1 1\n.end\n"),
                );
                let reference = |name: &str| {
                    let columns = &plots[0].columns;
                    let at = |c: &&String| c.contains(&format!("@n1[{name}]"));
                    let column = columns.iter().find(at).unwrap_or_else(|| panic!("ngspice has no {name}"));
                    // ngspice 47 leaves these two as they are for one device.
                    let parallel = if ["rout", "rg"].contains(&name) { m } else { 1.0 };
                    plots[0].real(column)[1] / parallel
                };
                let largest = |of: &[&str]| of.iter().map(|n| reference(n).abs()).fold(0.0, f64::max);
                let current = 1e-5 * largest(&["ige"]) + 1e-9 * largest(&["ide"]) + 1e-16;
                let conductance = 1e-7 * largest(&["gm", "gds", "gjs", "gjd"]);
                let capacitance = 1e-6 * largest(&["cgg", "cgsol", "cjs", "cjd"]);
                for &name in &theirs {
                    let floor = match name {
                        "ctype" | "sdint" | "cigid" | "fknee" => 1e-9,
                        "gm" | "gmb" | "gds" | "gjs" | "gjd" => conductance,
                        "vds" | "vgs" | "vsb" | "vto" | "vts" | "vth" | "vgt" | "vdss" | "vsat" => 1e-10,
                        _ if name.starts_with('i') => current,
                        _ if name.starts_with('c') => capacitance,
                        // The shot noise of the smallest current that counts.
                        _ => 1e-34,
                    };
                    let (got, want) = (ours[name], reference(name));
                    assert!(
                        (got - want).abs() <= 2e-5 * want.abs() + floor,
                        "{name} of {model} at vd={vd} vg={vg} vb={vb} m={m}: {got:e}, ngspice {want:e}"
                    );
                }
            }
        }
    }
}
