/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Device-contract, symmetry, SIMD lane-width, operating-point and netlist tests
//! for `sumac-psp103` (`PSP 103.8.2` quasi-static `psp103va` + `JUNCAP 200.6.2`).

use sumac_circuit::{Analysis, Circuit, Device, Kind, ModelCard, ModelKind, Params, SweepScale};
use sumac_device::testing::{check_batch, check_bend, check_limiting, eval_all, Checks};
use sumac_device::{check_paths, lower, DeviceBuilder, EvalCx, Limiting, NoiseSource, System};
use sumac_engine::{Simulator, TranSpec};
use sumac_netlist::{Deck, Dialect, Variant};
use sumac_psp103::{Psp103, Psp103Lanes};
use std::path::Path;

fn make_card(name: &str, pairs: &[(&str, f64)]) -> ModelCard {
    let mut params = Params::default();
    for &(k, v) in pairs {
        params.set(k, v);
    }
    ModelCard { name: name.into(), kind: ModelKind::Psp103va, params }
}

fn all_builders() -> Vec<&'static dyn DeviceBuilder> {
    let mut list = sumac_models::builders();
    list.push(&sumac_bsim4::Bsim4);
    list.push(&Psp103);
    list
}

fn parse_and_build(netlist: &str) -> (Circuit, Simulator) {
    let deck = Deck::parse(netlist, Path::new("psp103_test.cir"), &Dialect::default())
        .unwrap_or_else(|e| panic!("parse failed: {e}"));
    let circuit = deck
        .elaborate(&Variant::default())
        .unwrap_or_else(|e| panic!("elaborate failed: {e}"));
    let sim = Simulator::new(circuit.clone(), &all_builders())
        .unwrap_or_else(|e| panic!("simulator build failed: {e}"));
    (circuit, sim)
}

/// Build a circuit covering every `SWGEO` mode (`0, 1, 2`), channel polarity,
/// STI stress, WPE, gate tunneling (`SWIGATE = 0, 1, 2`), impact ionization,
/// GIDL/GISL, edge conduction (`SWEDGE = 0, 1`), NUD (`SWNUD = 0, 1, 2`),
/// `SWDELVTAC = 0, 1`, `SWQSAT = 0, 1`, `SWQPART = 0, 1`, `SWJUNCAP = 0..3`,
/// `SWJUNASYM = 0, 1`, `SWJUNEXP = 0, 1`, `SWIGN = 0, 1`, and collapsed vs
/// active parasitic resistance networks.
fn build_diverse_system<B: DeviceBuilder>(builder: &B, with_noise: bool, count_scale: usize) -> (Circuit, System) {
    let mut c = Circuit::new("psp103 diverse contract suite");
    c.options.temp = 27.0;
    let n_d = c.node("d");
    let n_g = c.node("g");
    let n_s = c.node("s");
    let n_b = c.node("b");
    if with_noise {
        c.analyses.push(Analysis::Noise {
            output: (n_d, 0),
            input: 0,
            scale: SweepScale::Decade,
            points: 5,
            start: 1.0e2,
            stop: 1.0e10,
        });
    }

    // Card 0: Full global NMOS (`swgeo=1`, all switches & all 7 parasitics on).
    let m0 = c.add_model(make_card(
        "n_global_full",
        &[
            ("type", 1.0),
            ("swgeo", 1.0),
            ("swigate", 1.0),
            ("swimpact", 1.0),
            ("swgidl", 1.0),
            ("swjuncap", 3.0),
            ("swjunasym", 1.0),
            ("swjunexp", 0.0),
            ("swnud", 2.0),
            ("swedge", 1.0),
            ("swdelvtac", 1.0),
            ("swqsat", 1.0),
            ("swqpart", 0.0),
            ("swign", 1.0),
            ("qmc", 1.0),
            ("toxo", 2.2e-9),
            ("toxovo", 2.2e-9),
            ("toxovdo", 2.3e-9),
            ("lov", 2.5e-8),
            ("lovd", 2.4e-8),
            ("nsubo", 3.0e23),
            ("npo", 4.0e26),
            ("vfbo", -0.92),
            ("uo", 0.042),
            ("mueo", 0.6),
            ("themuo", 1.6),
            ("cso", 0.2),
            ("thesato", 0.25),
            ("alpl", 0.015),
            ("alp1l1", 0.008),
            ("alp2l1", 0.005),
            ("cfl", 5.0e-8),
            ("a1o", 1.2),
            ("a2o", 12.0),
            ("a3o", 0.7),
            ("a4o", 0.1),
            ("iginvlw", 1.0e-4),
            ("igovw", 2.0e-5),
            ("igovdw", 2.2e-5),
            ("agidlw", 1.0e-9),
            ("agidldw", 1.1e-9),
            ("bgidlo", 41.0),
            ("bgidldo", 41.0),
            ("cgbovl", 1.0e-17),
            ("cinrw", 1.5e-16),
            ("cinrdw", 1.4e-16),
            ("fcinrdepo", 0.4),
            ("fcinracco", 0.3),
            ("fcgovacco", 0.25),
            ("fcgovaccdo", 0.25),
            ("cfrw", 1.2e-16),
            ("cfrdw", 1.2e-16),
            ("gfacnudo", 1.15),
            ("vsbnudo", 0.2),
            ("dvsbnudo", 0.6),
            ("nsubedgeo", 5.0e23),
            ("vfbedgeo", -0.85),
            ("wedge", 2.0e-8),
            ("nfaedgelw", 1.0e23),
            ("rshg", 8.0),
            ("rint", 5.0e-12),
            ("rsh", 12.0),
            ("rshd", 14.0),
            ("rbulko", 40.0),
            ("rwello", 30.0),
            ("rjunso", 25.0),
            ("rjundo", 28.0),
            ("kuo", 1.0e-7),
            ("kvtho", 2.0e-8),
            ("stetao", 1.0e-8),
            ("kvthoweo", 1.0e-3),
            ("kuoweo", -2.0e-3),
            ("fntexcl", 1.0e-6),
        ],
    ));

    // Card 1: Global PMOS (`swgeo=1`, `swnud=1`, `swjunexp=1`, `swjuncap=2`, no parasitics).
    let m1 = c.add_model(make_card(
        "p_global_collapsed",
        &[
            ("type", -1.0),
            ("swgeo", 1.0),
            ("swigate", 1.0),
            ("swimpact", 1.0),
            ("swgidl", 1.0),
            ("swjuncap", 2.0),
            ("swjunasym", 0.0),
            ("swjunexp", 1.0),
            ("swnud", 1.0),
            ("swedge", 0.0),
            ("swdelvtac", 0.0),
            ("swqsat", 0.0),
            ("swqpart", 1.0),
            ("swign", 0.0),
            ("toxo", 2.5e-9),
            ("nsubo", 2.8e23),
            ("npo", 3.5e26),
            ("vfbo", -0.95),
            ("uo", 0.015),
            ("thesato", 0.18),
            ("gfacnudo", 1.12),
            ("iginvlw", 5.0e-5),
            ("igovw", 1.0e-5),
            ("agidlw", 5.0e-10),
            ("cfrw", 1.0e-16),
            ("cinrw", 1.0e-16),
        ],
    ));

    // Card 2: Binned PMOS (`swgeo=2`, `swigate=2`, `swjuncap=3`, `swign=1`).
    let m2 = c.add_model(make_card(
        "p_binned",
        &[
            ("type", -1.0),
            ("swgeo", 2.0),
            ("swigate", 2.0),
            ("swimpact", 1.0),
            ("swgidl", 1.0),
            ("swjuncap", 3.0),
            ("swjunexp", 1.0),
            ("swqpart", 1.0),
            ("swign", 1.0),
            ("potox", 2.4e-9),
            ("potoxov", 2.4e-9),
            ("potoxovd", 2.4e-9),
            ("povfb", -0.95),
            ("plvfb", -0.01),
            ("pwvfb", 0.005),
            ("plwvfb", -0.001),
            ("poneff", 2.8e23),
            ("ponp", 3.5e26),
            ("pobetn", 0.012),
            ("plbetn", 0.002),
            ("pwbetn", 0.003),
            ("pomue", 0.45),
            ("pothemu", 1.5),
            ("pothesat", 0.18),
            ("poalp", 0.02),
            ("pocf", 0.01),
            ("pocox", 2.0e-14),
            ("pocgov", 5.0e-16),
            ("pocgovd", 5.0e-16),
            ("pofcgovacc", 0.2),
            ("pofcgovaccd", 0.2),
            ("pocfr", 2.0e-16),
            ("pocfrd", 2.0e-16),
            ("poiginv", 1.0e-15),
            ("poigov", 2.0e-16),
            ("poigovd", 2.0e-16),
            ("pogc2ov", 0.37),
            ("pogc3ov", -0.06),
            ("poagidl", 1.0e-13),
            ("poagidld", 1.0e-13),
            ("poa1", 0.8),
            ("poa2", 14.0),
            ("rint", 4.0e-12),
        ],
    ));

    // Card 3: Local NMOS (`swgeo=0`, `swjuncap=1`, explicit JUNCAP instance geometry).
    let m3 = c.add_model(make_card(
        "n_local_j1",
        &[
            ("type", 1.0),
            ("swgeo", 0.0),
            ("swjuncap", 1.0),
            ("swign", 1.0),
            ("tox", 2.2e-9),
            ("neff", 3.5e23),
            ("vfb", -0.88),
            ("betn", 0.08),
            ("cox", 1.5e-14),
            ("cgov", 4.0e-16),
            ("cgovd", 4.0e-16),
            ("rg", 25.0),
            ("rse", 8.0),
            ("rde", 9.0),
        ],
    ));

    // Card 4: Local NMOS (`swgeo=0`, `swjuncap=0` - junctions completely disabled).
    let m4 = c.add_model(make_card(
        "n_local_nojunc",
        &[
            ("type", 1.0),
            ("swgeo", 0.0),
            ("swjuncap", 0.0),
            ("swign", 0.0),
            ("tox", 2.2e-9),
            ("neff", 3.0e23),
            ("vfb", -0.9),
            ("betn", 0.07),
            ("cox", 1.2e-14),
        ],
    ));

    let mut ids = Vec::new();
    for k in 0..count_scale.max(1) {
        let f = 1.0 + 0.07 * (k as f64);
        let d0 = Device::new(format!("ng_{k}"), Kind::Mosfet, &[n_d, n_g, n_s, n_b])
            .with_model(m0)
            .with("w", 2.0e-6 * f)
            .with("l", 0.13e-6 * (1.0 + 0.03 * (k % 5) as f64))
            .with("nf", ((k % 3) + 1) as f64)
            .with("mult", ((k % 2) + 1) as f64)
            .with("as", 0.8e-12 * f)
            .with("ad", 0.7e-12 * f)
            .with("ps", 3.2e-6 * f)
            .with("pd", 3.0e-6 * f)
            .with("nrs", 0.5)
            .with("nrd", 0.6)
            .with("sa", 0.35e-6)
            .with("sb", 0.45e-6)
            .with("sd", 0.38e-6)
            .with("sca", 0.05)
            .with("scb", 0.02)
            .with("scc", 0.005)
            .with("dta", (k as f64 % 3.0 - 1.0) * 15.0)
            .with("delvto", 0.005 * ((k % 3) as f64 - 1.0))
            .with("factuo", 1.0 + 0.02 * (k % 3) as f64);

        let d1 = Device::new(format!("pg_{k}"), Kind::Mosfet, &[n_d, n_g, n_s, n_b])
            .with_model(m1)
            .with("w", 1.5e-6 * f)
            .with("l", 0.28e-6)
            .with("as", 0.6e-12 * f)
            .with("ad", 0.6e-12 * f)
            .with("ps", 2.8e-6 * f)
            .with("pd", 2.8e-6 * f)
            .with("sc", 1.1e-6);

        let d2 = Device::new(format!("pb_{k}"), Kind::Mosfet, &[n_d, n_g, n_s, n_b])
            .with_model(m2)
            .with("w", 1.8e-6 * f)
            .with("l", 0.25e-6)
            .with("nf", 2.0)
            .with("as", 0.65e-12)
            .with("ad", 0.65e-12)
            .with("ps", 3.1e-6)
            .with("pd", 3.1e-6);

        let d3 = Device::new(format!("nl1_{k}"), Kind::Mosfet, &[n_d, n_g, n_s, n_b])
            .with_model(m3)
            .with("absource", 0.5e-12 * f)
            .with("abdrain", 0.45e-12 * f)
            .with("lssource", 1.5e-6)
            .with("lsdrain", 1.4e-6)
            .with("lgsource", 1.0e-6)
            .with("lgdrain", 1.0e-6);

        let d4 = Device::new(format!("nl0_{k}"), Kind::Mosfet, &[n_d, n_g, n_s, n_b])
            .with_model(m4)
            .with("mult", 1.5);

        for d in [d0, d1, d2, d3, d4] {
            ids.push(c.add(d).unwrap());
        }
    }

    let mut sys = System::new(&c);
    builder.build(&c, &ids, &mut sys).unwrap();
    (c, sys)
}

fn preset_biases(n_unknowns: usize) -> Vec<Vec<f64>> {
    let terminals: &[[f64; 4]] = &[
        [1.05, 1.15, 0.05, -0.25], // NMOS forward saturation
        [0.10, 1.00, 0.00, -0.10], // NMOS linear
        [0.85, 0.22, 0.00, 0.00],  // NMOS subthreshold
        [0.50, -0.9, 0.00, 0.15],  // NMOS accumulation + GIDL
        [-0.8, 0.95, 0.10, -0.20], // NMOS reverse saturation (Vds < 0)
        [3e-3, 0.70, 0.00, -0.05], // small positive Vds
        [-3e-3, 0.7, 0.00, -0.05], // small negative Vds
        [-1.0, -1.1, 0.00, 0.25],  // PMOS forward saturation
        [-0.1, -0.9, 0.05, 0.10],  // PMOS linear
        [0.75, -0.5, -0.1, 0.85],  // PMOS reverse + forward junction
    ];
    terminals
        .iter()
        .enumerate()
        .map(|(pi, &[vd, vg, vs, vb])| {
            let mut x = vec![0.0; n_unknowns];
            x[1] = vd;
            x[2] = vg;
            x[3] = vs;
            x[4] = vb;
            for (u, slot) in x.iter_mut().enumerate().skip(5) {
                let off = 0.02 * (((u * 11 + pi * 7) % 9) as f64 - 4.0) * 0.25;
                *slot = match u % 4 {
                    0 => vd + off,
                    1 => vg + off,
                    2 => vs + off,
                    _ => vb + off,
                };
            }
            x
        })
        .collect()
}

#[test]
fn contracts_across_all_switches_and_shapes() {
    let checks = Checks {
        derivative_tol: 2.0e-5,
        step: 1.0e-6,
        f_floor: 1.0e-14,
        q_floor: 1.0e-24,
        conserves: true,
    };

    for with_noise in [false, true] {
        let (_c, sys) = build_diverse_system(&Psp103, with_noise, 3);
        assert!(sys.batches.len() >= 4);

        for (vi, x) in preset_biases(sys.len()).iter().enumerate() {
            for (bi, b) in sys.batches.iter().enumerate() {
                check_paths(b.as_ref(), x).unwrap_or_else(|e| {
                    panic!("paths failed (noise={with_noise}, vec={vi}, batch={bi}): {e}")
                });
                check_batch(b.as_ref(), x, 1.0e-12, &checks).unwrap_or_else(|e| {
                    panic!("check_batch failed (noise={with_noise}, vec={vi}, batch={bi}): {e}")
                });
            }
        }

        // Bend-length and step-limiting tangent checks away from Vds = 0 branch swap.
        let mut bend_x = vec![0.0; sys.len()];
        bend_x[1] = 0.85;
        bend_x[2] = 0.95;
        bend_x[3] = 0.05;
        bend_x[4] = -0.15;
        for slot in bend_x.iter_mut().skip(5) {
            *slot = 0.05;
        }
        for b in &sys.batches {
            check_bend(b.as_ref(), &bend_x, 1.0e-12).unwrap();

            let t = b.topology();
            let state0 = vec![0.0; t.limit_layout().len(t.n_blocks())];
            let adopt_cx = EvalCx {
                x: &bend_x,
                from: &bend_x,
                time: 0.0,
                charges: true,
                derivatives: true,
                limiting: Limiting::Adopt,
                gmin: 1.0e-12,
            };
            let adopted = eval_all(b.as_ref(), &adopt_cx, &state0, usize::MAX);
            for sign in [1.0, -1.0] {
                let mut x1 = bend_x.clone();
                let mut x2 = bend_x.clone();
                for u in 1..sys.len() {
                    x1[u] += sign * 5.0;
                    x2[u] += sign * 10.0;
                }
                check_limiting(b.as_ref(), &adopted.limit, &x1, &x2, 1.0e-12).unwrap();
            }
        }

        // Extreme +-120 V stress vectors must never produce NaN or Inf under any limiting mode.
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        for case in 0..16 {
            let mut extreme = vec![0.0; sys.len()];
            for slot in extreme.iter_mut().skip(1) {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let unit = ((seed >> 11) as f64) * (1.0 / ((1u64 << 53) as f64));
                *slot = (2.0 * unit - 1.0) * (10.0 + 7.5 * case as f64);
            }
            for limiting in [Limiting::Off, Limiting::Start, Limiting::On] {
                for b in &sys.batches {
                    let t = b.topology();
                    let state = vec![0.0; t.limit_layout().len(t.n_blocks())];
                    let cx = EvalCx {
                        x: &extreme,
                        from: &bend_x,
                        time: 0.0,
                        charges: true,
                        derivatives: true,
                        limiting,
                        gmin: 1.0e-12,
                    };
                    let r = eval_all(b.as_ref(), &cx, &state, usize::MAX);
                    let rl = t.residual_layout();
                    let jl = t.jacobian_layout();
                    for i in 0..t.n_inst() {
                        for k in 0..t.n_local {
                            assert!(r.f[rl.at(i, k)].is_finite(), "non-finite f at case {case}");
                            assert!(r.q[rl.at(i, k)].is_finite(), "non-finite q at case {case}");
                        }
                        for e in 0..t.jacobian.len() {
                            assert!(r.j[jl.at(i, e)].is_finite(), "non-finite j at case {case}");
                            assert!(r.jc[jl.at(i, e)].is_finite(), "non-finite jc at case {case}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn what_never_stores_has_no_capacitance() {
    let mut c = Circuit::new("zero-charge psp103");
    let (d, g, s, b) = (c.node("d"), c.node("g"), c.node("s"), c.node("b"));
    let m = c.add_model(make_card(
        "n_zero_q",
        &[
            ("type", 1.0),
            ("swgeo", 0.0),
            ("swjuncap", 0.0),
            ("swign", 0.0),
            ("cox", 0.0),
            ("cgov", 0.0),
            ("cgovd", 0.0),
            ("cgbov", 0.0),
            ("cfr", 0.0),
            ("cfrd", 0.0),
            ("cinr", 0.0),
            ("cinrd", 0.0),
            ("betn", 0.05),
        ],
    ));
    let id = c
        .add(Device::new("n1", Kind::Mosfet, &[d, g, s, b]).with_model(m))
        .unwrap();
    let mut sys = System::new(&c);
    Psp103.build(&c, &[id], &mut sys).unwrap();
    let batch = &sys.batches[0];
    let t = batch.topology();
    let state = vec![0.0; t.limit_layout().len(t.n_blocks())];
    for x in preset_biases(sys.len()) {
        let cx = EvalCx {
            x: &x,
            from: &x,
            time: 0.0,
            charges: true,
            derivatives: true,
            limiting: Limiting::Off,
            gmin: 1.0e-12,
        };
        let r = eval_all(batch.as_ref(), &cx, &state, usize::MAX);
        for k in 0..t.n_local {
            assert_eq!(r.q[t.residual_layout().at(0, k)], 0.0);
        }
        for e in 0..t.jacobian.len() {
            assert_eq!(r.jc[t.jacobian_layout().at(0, e)], 0.0);
        }
    }
}

#[test]
fn pmos_mirrors_nmos_and_drain_source_reversal_is_symmetric() {
    let common_params: &[(&str, f64)] = &[
        ("swgeo", 1.0),
        ("swigate", 1.0),
        ("swimpact", 1.0),
        ("swgidl", 1.0),
        ("swjuncap", 3.0),
        ("swjunasym", 0.0),
        ("swedge", 1.0),
        ("swnud", 1.0),
        ("swdelvtac", 1.0),
        ("swqsat", 1.0),
        ("swqpart", 0.0),
        ("swign", 1.0),
        ("qmc", 0.0),
        ("mueo", 0.0),
        ("muew", 0.0),
        ("cso", 0.0),
        ("thesato", 0.0),
        ("thesatl", 0.0),
        ("toxo", 2.2e-9),
        ("toxovo", 2.2e-9),
        ("toxovdo", 2.2e-9),
        ("lov", 2.4e-8),
        ("lovd", 2.4e-8),
        ("nsubo", 3.0e23),
        ("npo", 3.5e26),
        ("vfbo", -0.9),
        ("uo", 0.04),
        ("iginvlw", 8.0e-5),
        ("igovw", 1.5e-5),
        ("agidlw", 8.0e-10),
        ("cfrw", 1.2e-16),
        ("cinrw", 1.4e-16),
        ("nsubedgeo", 4.5e23),
        ("vfbedgeo", -0.82),
        ("wedge", 2.0e-8),
        ("nfaedgelw", 1.0e23),
        ("rshg", 6.0),
        ("rsh", 10.0),
        ("rbulko", 30.0),
        ("rwello", 25.0),
        ("rjunso", 20.0),
        ("rjundo", 20.0),
    ];

    let build_one = |sign: f64, temp: f64| -> System {
        let mut c = Circuit::new("mirror");
        c.options.temp = temp;
        let (d, g, s, b) = (c.node("d"), c.node("g"), c.node("s"), c.node("b"));
        c.analyses.push(Analysis::Noise {
            output: (d, 0),
            input: 0,
            scale: SweepScale::Decade,
            points: 5,
            start: 1.0,
            stop: 1.0e10,
        });
        let mut pairs = common_params.to_vec();
        pairs.push(("type", sign));
        let m = c.add_model(make_card("m", &pairs));
        let dev = Device::new("n1", Kind::Mosfet, &[d, g, s, b])
            .with_model(m)
            .with("w", 2.0e-6)
            .with("l", 0.18e-6)
            .with("nf", 2.0)
            .with("as", 0.7e-12)
            .with("ad", 0.7e-12)
            .with("ps", 3.0e-6)
            .with("pd", 3.0e-6)
            .with("nrs", 0.5)
            .with("nrd", 0.5);
        let id = c.add(dev).unwrap();
        let mut sys = System::new(&c);
        Psp103.build(&c, &[id], &mut sys).unwrap();
        sys
    };

    // 1. Exact NMOS / PMOS polarity mirror across temperatures.
    for temp in [-40.0, 27.0, 125.0] {
        let sys_n = build_one(1.0, temp);
        let sys_p = build_one(-1.0, temp);
        assert_eq!(sys_n.len(), sys_p.len());
        let (bn, bp) = (&sys_n.batches[0], &sys_p.batches[0]);
        let t = bn.topology();
        let state = vec![0.0; t.limit_layout().len(t.n_blocks())];
        for xn in preset_biases(sys_n.len()) {
            let xp: Vec<f64> = xn.iter().map(|&v| -v).collect();
            let cx_n = EvalCx {
                x: &xn,
                from: &xn,
                time: 0.0,
                charges: true,
                derivatives: true,
                limiting: Limiting::Off,
                gmin: 1.0e-12,
            };
            let cx_p = EvalCx {
                x: &xp,
                from: &xp,
                time: 0.0,
                charges: true,
                derivatives: true,
                limiting: Limiting::Off,
                gmin: 1.0e-12,
            };
            let rn = eval_all(bn.as_ref(), &cx_n, &state, usize::MAX);
            let rp = eval_all(bp.as_ref(), &cx_p, &state, usize::MAX);
            let rl = t.residual_layout();
            let jl = t.jacobian_layout();
            for k in 0..t.n_local {
                let expect_f = -rn.f[rl.at(0, k)];
                let expect_q = -rn.q[rl.at(0, k)];
                assert!(
                    (rp.f[rl.at(0, k)] - expect_f).abs() <= 1e-14 * expect_f.abs() + 1e-24,
                    "PMOS/NMOS f mismatch at temp {temp} local {k}: {} vs {expect_f}",
                    rp.f[rl.at(0, k)]
                );
                assert!(
                    (rp.q[rl.at(0, k)] - expect_q).abs() <= 1e-14 * expect_q.abs() + 1e-28,
                    "PMOS/NMOS q mismatch at temp {temp} local {k}: {} vs {expect_q}",
                    rp.q[rl.at(0, k)]
                );
            }
            for e in 0..t.jacobian.len() {
                assert!(
                    (rp.j[jl.at(0, e)] - rn.j[jl.at(0, e)]).abs()
                        <= 1e-14 * rn.j[jl.at(0, e)].abs() + 1e-24
                );
                assert!(
                    (rp.jc[jl.at(0, e)] - rn.jc[jl.at(0, e)]).abs()
                        <= 1e-14 * rn.jc[jl.at(0, e)].abs() + 1e-28
                );
            }
            let mut ns_n: Vec<NoiseSource> = Vec::new();
            let mut ns_p: Vec<NoiseSource> = Vec::new();
            bn.noise(&cx_n, 0, &mut ns_n);
            bp.noise(&cx_p, 0, &mut ns_p);
            assert_eq!(ns_n.len(), ns_p.len());
            for (a, b) in ns_n.iter().zip(&ns_p) {
                assert_eq!(a.label, b.label);
                assert!((a.white - b.white).abs() <= 1e-14 * a.white.abs() + 1e-35);
                assert!((a.flicker - b.flicker).abs() <= 1e-14 * a.flicker.abs() + 1e-35);
                assert_eq!(a.exponent, b.exponent);
            }
        }
    }

    // 2. Drain-source reversal symmetry in a circuit simulator (including negative-Vds noise!).
    let sym_card = "\
.model nsym psp103va (type=1 swgeo=1 swigate=1 swimpact=0 swgidl=1 swjuncap=3 swjunasym=0
+ swedge=1 swign=1 toxo=2.2n nsubo=3e23 npo=0 vfbo=-0.9 uo=0.04 thesato=0.22
+ lov=24n lovd=24n iginvlw=8e-5 igovw=1.5e-5 agidlw=8e-10 cfrw=1.2e-16 cinrw=1.4e-16
+ nsubedgeo=4.5e23 vfbedgeo=-0.82 wedge=20n nfaedgelw=1e23
+ rshg=6 rsh=10 rbulko=30 rwello=25 rjunso=20 rjundo=20)";

    let deck_fwd = format!(
        "fwd\n{sym_card}\n\
         Vg g0 0 0.95 ac 1\nRg g0 g 8k\nVd d0 0 0.85\nRd d0 d 400\nVs s0 0 0.10\nRs s0 s 400\nVb b 0 -0.15\n\
         N1 d g s b nsym w=2u l=0.18u nf=2 as=0.7p ad=0.7p ps=3u pd=3u nrs=0.5 nrd=0.5\n\
         .noise v(d,s) Vg dec 4 1 10g\n.end\n"
    );
    // Same physical operating state, but drain and source pins of N1 are swapped (`vds < 0`).
    let deck_rev = format!(
        "rev\n{sym_card}\n\
         Vg g0 0 0.95 ac 1\nRg g0 g 8k\nVd d0 0 0.85\nRd d0 d 400\nVs s0 0 0.10\nRs s0 s 400\nVb b 0 -0.15\n\
         N1 s g d b nsym w=2u l=0.18u nf=2 as=0.7p ad=0.7p ps=3u pd=3u nrs=0.5 nrd=0.5\n\
         .noise v(d,s) Vg dec 4 1 10g\n.end\n"
    );

    let (cf, mut sf) = parse_and_build(&deck_fwd);
    let (cr, mut sr) = parse_and_build(&deck_rev);
    let xf = sf.op().unwrap().to_vec();
    let xr = sr.op().unwrap().to_vec();
    for node in ["d", "g", "s"] {
        let vf = xf[cf.find_node(node).unwrap() as usize];
        let vr = xr[cr.find_node(node).unwrap() as usize];
        assert!(
            (vf - vr).abs() <= 1e-12,
            "D/S swap voltage mismatch on {node}: {vf} vs {vr}"
        );
    }

    let mut nf_pts = Vec::new();
    let mut nr_pts = Vec::new();
    let vgf = cf.find_device("vg").unwrap();
    let vgr = cr.find_device("vg").unwrap();
    let out_f = (cf.find_node("d").unwrap(), cf.find_node("s").unwrap());
    let out_r = (cr.find_node("d").unwrap(), cr.find_node("s").unwrap());
    sf.noise(out_f, vgf, SweepScale::Decade, 4, 1.0, 1.0e10, |pt| {
        nf_pts.push((pt.frequency, pt.output));
    })
    .unwrap();
    sr.noise(out_r, vgr, SweepScale::Decade, 4, 1.0, 1.0e10, |pt| {
        nr_pts.push((pt.frequency, pt.output));
    })
    .unwrap();
    assert_eq!(nf_pts.len(), nr_pts.len());
    for ((f1, p1), (_f2, p2)) in nf_pts.iter().zip(&nr_pts) {
        let rel = (p1 - p2).abs() / p1.max(*p2);
        assert!(
            rel < 1e-10,
            "D/S swap noise mismatch at {f1} Hz: fwd={p1:e}, rev(vds<0)={p2:e}, rel={rel:e}"
        );
    }
}

#[test]
fn finds_an_operating_point_from_a_cold_start() {
    // 1. CMOS inverter + current mirror + binned model selection from cold start.
    let netlist = "\
psp103 cold start inverter and binned pair
.model nch psp103va (type=1 swgeo=1 swjuncap=3 swigate=1 swgidl=1 swign=1
+ toxo=2.2n nsubo=3e23 vfbo=-0.9 uo=0.042 thesato=0.25 rshg=8 rsh=12 rbulko=40)
.model pch psp103va (type=-1 swgeo=1 swjuncap=3 swigate=1 swgidl=1 swign=1
+ toxo=2.4n nsubo=2.8e23 vfbo=-0.95 uo=0.016 thesato=0.18 rshg=8 rsh=15 rbulko=45)

.model nbin.0 psp103va (type=1 swgeo=2 lmin=0.10u lmax=0.30u wmin=0.15u wmax=2.0u
+ potox=2.2n poneff=3e23 povfb=-0.88 pobetn=0.090 pocox=1.2e-14)
.model nbin.1 psp103va (type=1 swgeo=2 lmin=0.30u lmax=10.0u wmin=0.15u wmax=10.0u
+ potox=2.2n poneff=2.4e23 povfb=-0.92 pobetn=0.032 pocox=3.0e-14)

Vdd vdd 0 1.2
* Self-biased inverter stage (`v(bias)` settles right at the CMOS trip point) driving switching inverter (`v(out)`).
Np0 bias bias vdd vdd pch w=3.2u l=0.13u nf=2 as=0.9p ad=0.9p ps=3.4u pd=3.4u
Nn0 bias bias 0 0 nch w=1.2u l=0.13u nf=1 as=0.45p ad=0.45p ps=2.2u pd=2.2u
Vin in 0 dc 0 ac 1 pulse(0 1.2 0.2n 0.1n 0.1n 0.5n 1.2n)
Np out in vdd vdd pch w=3.2u l=0.13u nf=2 as=0.9p ad=0.9p ps=3.4u pd=3.4u
Nn out in 0 0 nch w=1.2u l=0.13u nf=1 as=0.45p ad=0.45p ps=2.2u pd=2.2u
Cload out 0 5f

* Current mirror with binned short & long transistors (w/nf = 1.5u fits wmax=2.0u of bin 0!)
Iref vdd mref 25u
Nm0 mref mref 0 0 nbin w=3.0u l=0.18u nf=2
Nm1 mout mref 0 0 nbin w=1.5u l=0.60u nf=1
Vmout vdd mout 0.4
.noise v(out) Vin dec 3 100 1g
.end
";
    let (c, mut sim) = parse_and_build(netlist);
    let x = sim.op().unwrap().to_vec();
    let v_bias = x[c.find_node("bias").unwrap() as usize];
    assert!(
        v_bias > 0.35 && v_bias < 0.85,
        "unexpected self-biased inverter midpoint v(bias) = {v_bias}"
    );
    let v_out = x[c.find_node("out").unwrap() as usize];
    assert!(v_out > 1.10, "unexpected v(out) at Vin=0: {v_out}");
    let v_mref = x[c.find_node("mref").unwrap() as usize];
    assert!(v_mref > 0.2 && v_mref < 1.2, "unexpected mirror gate v(mref) = {v_mref}");
    let i_mout = x[sim.branch(c.find_device("vmout").unwrap()).unwrap() as usize];
    assert!(i_mout > 1.0e-6 && i_mout < 5.0e-5, "unexpected binned mirror current {i_mout:e}");

    // AC sweep on inverter
    let mut ac_count = 0;
    sim.ac(SweepScale::Decade, 3, 1.0e3, 1.0e9, |_f, resp| {
        let g = resp[c.find_node("out").unwrap() as usize];
        assert!(g.re.is_finite() && g.im.is_finite());
        ac_count += 1;
    })
    .unwrap();
    assert!(ac_count >= 18);

    // Noise sweep on inverter
    let vin = c.find_device("vin").unwrap();
    let out_node = c.find_node("out").unwrap();
    let report = sim
        .noise((out_node, 0), vin, SweepScale::Decade, 3, 1.0e2, 1.0e9, |pt| {
            assert!(pt.output > 0.0 && pt.output.is_finite());
        })
        .unwrap();
    assert!(report.output > 0.0 && report.output.is_finite());

    // Transient switching sweep
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    sim.run_transient(
        &TranSpec { step: 2.0e-11, stop: 1.0e-9, max_step: Some(5.0e-11), uic: false },
        |_t, sol| {
            let v = sol[out_node as usize];
            min_v = min_v.min(v);
            max_v = max_v.max(v);
        },
    )
    .unwrap();
    assert!(min_v < 0.15 && max_v > 1.05, "inverter did not rail: [{min_v}, {max_v}]");
}

#[test]
fn multiplier_means_parallel_devices() {
    let card = "\
.model nch psp103va (type=1 swgeo=1 swjuncap=3 swigate=1 swgidl=1 swign=1
+ toxo=2.2n nsubo=3e23 vfbo=-0.9 uo=0.042 thesato=0.25 cinrw=1.4e-16 cfrw=1.2e-16
+ rshg=8 rsh=12 rbulko=40 rwello=30)";

    // 1. Direct `N1 ... m=3` equals three parallel `N` instances (`m=1` each) in DC (even at
    //    deep off-state with large `gmin=1e-6`), AC, and noise.
    for vg in [0.0, 0.95] {
        let single_m3 = format!(
            "m3\n.options gmin=1e-6\n{card}\n\
             Vd d0 0 1.1 ac 1\nRd d0 d 200\nVg g0 0 {vg} ac 1\nRg g0 g 5k\nVs s 0 0\nVb b 0 -0.2\n\
             N1 d g s b nch w=1.5u l=0.15u nf=2 as=0.6p ad=0.6p ps=2.6u pd=2.6u m=3\n\
             .noise v(d) Vg dec 2 100 1g\n.end\n"
        );
        let triple = format!(
            "triple\n.options gmin=1e-6\n{card}\n\
             Vd d0 0 1.1 ac 1\nRd d0 d 200\nVg g0 0 {vg} ac 1\nRg g0 g 5k\nVs s 0 0\nVb b 0 -0.2\n\
             Na d g s b nch w=1.5u l=0.15u nf=2 as=0.6p ad=0.6p ps=2.6u pd=2.6u\n\
             Nb d g s b nch w=1.5u l=0.15u nf=2 as=0.6p ad=0.6p ps=2.6u pd=2.6u\n\
             Nc d g s b nch w=1.5u l=0.15u nf=2 as=0.6p ad=0.6p ps=2.6u pd=2.6u\n\
             .noise v(d) Vg dec 2 100 1g\n.end\n"
        );
        let (cm, mut sm) = parse_and_build(&single_m3);
        let (ct, mut st) = parse_and_build(&triple);
        let xm = sm.op().unwrap().to_vec();
        let xt = st.op().unwrap().to_vec();
        for src in ["vd", "vg", "vs", "vb"] {
            let im = xm[sm.branch(cm.find_device(src).unwrap()).unwrap() as usize];
            let it = xt[st.branch(ct.find_device(src).unwrap()).unwrap() as usize];
            assert!(
                (im - it).abs() <= 1e-13 * it.abs().max(1e-12),
                "m=3 vs 3x parallel DC mismatch at vg={vg} on {src}: {im:e} vs {it:e}"
            );
        }

        let mut ym = Vec::new();
        let mut yt = Vec::new();
        let bm = sm.branch(cm.find_device("vd").unwrap()).unwrap() as usize;
        let bt = st.branch(ct.find_device("vd").unwrap()).unwrap() as usize;
        sm.ac(SweepScale::Decade, 2, 1.0e6, 1.0e10, |_f, r| ym.push(r[bm]))
            .unwrap();
        st.ac(SweepScale::Decade, 2, 1.0e6, 1.0e10, |_f, r| yt.push(r[bt]))
            .unwrap();
        for (a, b) in ym.iter().zip(&yt) {
            assert!((a.re - b.re).abs() <= 1e-12 * b.re.abs().max(1e-12));
            assert!((a.im - b.im).abs() <= 1e-12 * b.im.abs().max(1e-12));
        }

        let mut nm = Vec::new();
        let mut nt = Vec::new();
        sm.noise(
            (cm.find_node("d").unwrap(), 0),
            cm.find_device("vg").unwrap(),
            SweepScale::Decade,
            2,
            1.0e2,
            1.0e9,
            |pt| nm.push(pt.output),
        )
        .unwrap();
        st.noise(
            (ct.find_node("d").unwrap(), 0),
            ct.find_device("vg").unwrap(),
            SweepScale::Decade,
            2,
            1.0e2,
            1.0e9,
            |pt| nt.push(pt.output),
        )
        .unwrap();
        for (a, b) in nm.iter().zip(&nt) {
            assert!(
                (a - b).abs() <= 1e-12 * b.abs(),
                "m=3 vs 3x parallel noise mismatch at vg={vg}: {a:e} vs {b:e}"
            );
        }
    }

    // 2. `mult=3` scales intrinsic device currents by 3, while `gmin` stays per instance (`1 * gmin`),
    //    matching Verilog-A / OSDI semantics used by SG13G2 subcircuit wrappers.
    //    With zero bulk/drain series resistance (`V(di, bp) == 1.0 V`), `I_b(mult) = mult * I_int + 1 * gmin`,
    //    so `3 * I_b(mult=1) - I_b(mult=3) == 2 * gmin` identically!
    let no_r_card = "\
.model nch_nor psp103va (type=1 swgeo=1 swjuncap=3 swigate=1 swgidl=1
+ toxo=2.2n nsubo=3e23 vfbo=-0.9 uo=0.042 thesato=0.25)";
    let sub_mult = format!(
        "mult3\n.options gmin=1e-6\n{no_r_card}\n\
         Vd d 0 1.0\nVg g 0 0\nVs s 0 0\nVb b 0 0\n\
         N1 d g s b nch_nor w=1u l=1u as=0.5p ad=0.5p ps=2.5u pd=2.5u mult=3\n.end\n"
    );
    let sub_one = format!(
        "mult1\n.options gmin=1e-6\n{no_r_card}\n\
         Vd d 0 1.0\nVg g 0 0\nVs s 0 0\nVb b 0 0\n\
         N1 d g s b nch_nor w=1u l=1u as=0.5p ad=0.5p ps=2.5u pd=2.5u mult=1\n.end\n"
    );
    let (c3, mut s3) = parse_and_build(&sub_mult);
    let (c1, mut s1) = parse_and_build(&sub_one);
    let x3 = s3.op().unwrap().to_vec();
    let x1 = s1.op().unwrap().to_vec();
    let ib3 = x3[s3.branch(c3.find_device("vb").unwrap()).unwrap() as usize];
    let ib1 = x1[s1.branch(c1.find_device("vb").unwrap()).unwrap() as usize];
    assert!(
        ((3.0 * ib1 - ib3) - 2.0e-6).abs() <= 1.0e-15,
        "mult must not multiply per-instance gmin: ib3={ib3:e}, ib1={ib1:e}, 3*ib1-ib3={:e}",
        3.0 * ib1 - ib3
    );
}

#[test]
fn lane_widths_and_block_neighbours_produce_bit_identical_results() {
    // 23 * 5 = 115 transistors across 5 shapes so blocks of 1, 2, 4, and 8 pack partial tails
    // and heterogeneous neighbours.
    let (_c1, sys1) = build_diverse_system(&Psp103Lanes::<1>, true, 23);
    let (_c2, sys2) = build_diverse_system(&Psp103Lanes::<2>, true, 23);
    let (_c4, sys4) = build_diverse_system(&Psp103Lanes::<4>, true, 23);
    let (_c8, sys8) = build_diverse_system(&Psp103Lanes::<8>, true, 23);
    let (_cd, sysd) = build_diverse_system(&Psp103, true, 23);

    for other in [&sys2, &sys4, &sys8, &sysd] {
        assert_eq!(sys1.len(), other.len());
        assert_eq!(sys1.batches.len(), other.batches.len());
    }

    for x in preset_biases(sys1.len()) {
        let cx = EvalCx {
            x: &x,
            from: &x,
            time: 0.0,
            charges: true,
            derivatives: true,
            limiting: Limiting::Off,
            gmin: 1.0e-12,
        };
        for other in [&sys2, &sys4, &sys8, &sysd] {
            for (b1, bo) in sys1.batches.iter().zip(&other.batches) {
                let (t1, to) = (b1.topology(), bo.topology());
                assert_eq!(t1.n_inst(), to.n_inst());
                let r1 = eval_all(
                    b1.as_ref(),
                    &cx,
                    &vec![0.0; t1.limit_layout().len(t1.n_blocks())],
                    usize::MAX,
                );
                let ro = eval_all(
                    bo.as_ref(),
                    &cx,
                    &vec![0.0; to.limit_layout().len(to.n_blocks())],
                    usize::MAX,
                );
                let (rl1, rlo) = (t1.residual_layout(), to.residual_layout());
                let (jl1, jlo) = (t1.jacobian_layout(), to.jacobian_layout());
                for i in 0..t1.n_inst() {
                    for k in 0..t1.n_local {
                        assert_eq!(r1.f[rl1.at(i, k)].to_bits(), ro.f[rlo.at(i, k)].to_bits());
                        assert_eq!(r1.q[rl1.at(i, k)].to_bits(), ro.q[rlo.at(i, k)].to_bits());
                    }
                    for e in 0..t1.jacobian.len() {
                        assert_eq!(r1.j[jl1.at(i, e)].to_bits(), ro.j[jlo.at(i, e)].to_bits());
                        assert_eq!(r1.jc[jl1.at(i, e)].to_bits(), ro.jc[jlo.at(i, e)].to_bits());
                    }
                }
                let names = b1.internal_names();
                for i in 0..t1.n_inst() {
                    let [mut of_1, mut of_o] = [vec![0.0; names.len()], vec![0.0; names.len()]];
                    b1.internals(&cx, i, &mut of_1);
                    bo.internals(&cx, i, &mut of_o);
                    for (name, (a, b)) in names.iter().zip(of_1.iter().zip(&of_o)) {
                        assert_eq!(a.to_bits(), b.to_bits(), "{name}: {a:e} and {b:e}");
                    }
                }
            }
        }
    }
}

/// Only what the asked names need is evaluated, a block of transistors at a time. A name must
/// give the same bits alone, among all others, and with other names of its neighbours.
#[test]
fn a_saved_name_does_not_depend_on_what_else_is_saved() {
    let (_c, sys) = build_diverse_system(&Psp103, false, 2);
    for x in preset_biases(sys.len()).iter().take(6) {
        let cx = EvalCx { x, from: x, time: 0.0, charges: true, derivatives: true, limiting: Limiting::Off, gmin: 1.0e-12 };
        for b in &sys.batches {
            let (n_inst, n_names) = (b.topology().n_inst(), b.internal_names().len());
            let all: Vec<Vec<f64>> = (0..n_inst)
                .map(|i| {
                    let mut values = vec![0.0; n_names];
                    b.internals(&cx, i, &mut values);
                    values
                })
                .collect();
            let check = |wanted: &[(usize, usize)]| {
                let mut values = Vec::new();
                b.some_internals(&cx, wanted, &mut values);
                assert_eq!(values.len(), wanted.len());
                for (value, &(i, column)) in values.iter().zip(wanted) {
                    assert_eq!(value.to_bits(), all[i][column].to_bits(), "{} in {wanted:?}", b.internal_names()[column]);
                }
            };
            for column in 0..n_names {
                check(&[(n_inst - 1, column)]);
                let mixed: Vec<_> = (0..n_inst).map(|i| (i, (column + 7 * i) % n_names)).collect();
                check(&mixed);
            }
        }
    }
}

#[test]
fn operating_point_saves_and_refusals() {
    // 1. The saved names against one another and against the currents of the sources, for both types
    //    and both signs of `vds`. What ngspice says about each name is in `ngspice_osdi.rs`.
    let parameters = "swgeo=1 swjuncap=3 swigate=1 swgidl=1 swimpact=1
+ toxo=2.2n nsubo=3e23 vfbo=-0.9 uo=0.042 thesato=0.25 cinrw=1.4e-16 cfrw=1.2e-16 lov=2e-8
+ iginvlw=1e-4 igovw=2e-5 agidlw=1e-9 a1o=1.2 a2o=12";
    let names = [
        "id", "ide", "ige", "ise", "ibe", "gm", "gds", "gmb", "gmbs", "vth", "vgs", "vds", "vsb", "ijs", "ijd", "cgg",
        "cgd", "cgs", "cgb", "cdd", "cdg", "cds", "cdb", "css", "csg", "csd", "csb", "cbb", "cbg", "cbd", "cbs", "cjs",
        "cjd", "weff", "leff", "sdint", "cgtot", "cgsol", "cgdol", "vgt", "ids", "iavl", "igidl", "igd", "u", "rout", "gjd",
    ];
    // The voltages are those of an n-channel transistor.
    let solve = |sign: f64, multipliers: &str, [vd, vg, vs, vb]: [f64; 4]| {
        let [d, g, s, b] = [vd, vg, vs, vb].map(|v| v * sign);
        let deck = format!(
            "int\n.options gmin=0 reltol=1e-9 vntol=1e-12 abstol=1e-18\n.model nint psp103va (type={sign} {parameters})\n\
             Vd d 0 {d}\nVg g 0 {g}\nVs s 0 {s}\nVb b 0 {b}\n\
             N1 d g s b nint w=2u l=0.2u nf=2 as=0.8p ad=0.7p ps=3.2u pd=3u {multipliers}\n.end\n"
        );
        let (c, mut sim) = parse_and_build(&deck);
        let x = sim.op().unwrap().to_vec();
        let dev = c.find_device("n1").unwrap();
        let handles = names.iter().map(|n| sim.internal(dev, n).unwrap_or_else(|| panic!("no name {n}"))).collect();
        let mut values = Vec::new();
        sim.internals(&handles, &x, 0.0, |v| values.push(v));
        let into = ["vd", "vg", "vs", "vb"].map(|v| -sign * x[sim.branch(c.find_device(v).unwrap()).unwrap() as usize]);
        (names.into_iter().zip(values).collect::<std::collections::HashMap<_, _>>(), into)
    };
    for sign in [1.0, -1.0] {
        for vd in [0.85, -0.65] {
            let at = [vd, 0.95, 0.1, -0.15];
            let (v, [into_d, into_g, into_s, into_b]) = solve(sign, "", at);
            let close = |a: f64, b: f64, rel: f64, what: &str| {
                assert!((a - b).abs() <= rel * b.abs() + 1e-30, "{what} at vd={vd}, type {sign}: {a:e} and {b:e}");
            };
            // `D` acts as the drain while it is above `S`, else the other way round.
            let (drain, low) = if vd > 0.1 { (0, 0.1) } else { (2, vd) };
            let (into_drain, into_source) = if vd > 0.1 { (into_d, into_s) } else { (into_s, into_d) };
            close(v["id"], into_drain, 1e-9, "id");
            assert_eq!((v["id"], v["gmb"]), (v["ide"], v["gmbs"]));
            assert!((v["ise"] - into_source).abs() < 1e-9 * v["id"] && (v["ige"] - into_g).abs() < 1e-9 * v["id"]);
            assert!((v["ibe"] - into_b).abs() < 1e-9 * v["id"]);
            assert_eq!(v["sdint"], if vd > 0.1 { 1.0 } else { -1.0 });
            close(v["vds"], (vd - 0.1).abs(), 1e-12, "vds");
            close(v["vgs"], 0.95 - low, 1e-12, "vgs");
            close(v["vsb"], low + 0.15, 1e-12, "vsb");
            close(v["vgt"], v["vgs"] - v["vth"], 1e-12, "vgt");
            assert!(v["vth"] > 0.1 && v["vth"] < 0.8, "vth={}", v["vth"]);

            let h = 1.0e-6;
            let slope = |k: usize| {
                let [mut up, mut down] = [at, at];
                up[k] += h;
                down[k] -= h;
                (solve(sign, "", up).0["id"] - solve(sign, "", down).0["id"]) / (2.0 * h)
            };
            close(v["gm"], slope(1), 1e-6, "gm");
            close(v["gds"], slope(drain), 1e-6, "gds");
            // The source leaves the drain junction out of `gmb`, and gives `gjd` the sign of the type.
            close(v["gmb"] - sign * v["gjd"], slope(3), 1e-6, "gmb");

            // No charge appears from nowhere, and a shift of all voltages moves none.
            for [total, one, two, three] in [
                ["cgg", "cgd", "cgs", "cgb"], ["cdd", "cdg", "cds", "cdb"], ["css", "csg", "csd", "csb"], ["cbb", "cbg", "cbd", "cbs"],
                ["cgg", "cdg", "csg", "cbg"], ["cdd", "cgd", "csd", "cbd"], ["css", "cgs", "cds", "cbs"], ["cbb", "cgb", "cdb", "csb"],
            ] {
                let sum = v[one] + v[two] + v[three];
                assert!((v[total] - sum).abs() < 1e-9 * v["cgg"], "{total} at vd={vd}: {} and {sum}", v[total]);
            }
            close(v["cgtot"], v["cgg"] + v["cgsol"] + v["cgdol"], 1e-12, "cgtot");
            assert!(v["cjs"] > 0.0 && v["cjd"] > 0.0 && v["cjs"] > v["cjd"] && v["iavl"] >= 0.0 && v["igidl"] >= 0.0);
            assert!(v["weff"] > 5.0e-7 && v["weff"] < 1.5e-6, "one finger of two: {}", v["weff"]);

            // Six in parallel. `weff` and the ratios stay, and resistances fall.
            let (six, _) = solve(sign, "mult=2 m=3", at);
            for name in names {
                let factor = match name {
                    "rout" => 1.0 / 6.0,
                    "weff" | "leff" | "sdint" | "u" => 1.0,
                    _ if name.starts_with('v') => 1.0,
                    _ => 6.0,
                };
                close(six[name], v[name] * factor, 1e-9, name);
            }
        }
        // The same transistor with its ends exchanged looks the same, but for the junctions.
        let (a, b) = (solve(sign, "as=0.7p ps=3u", [0.9, 0.8, 0.0, -0.2]).0, solve(sign, "as=0.7p ps=3u", [0.0, 0.8, 0.9, -0.2]).0);
        for name in names.into_iter().filter(|n| *n != "sdint") {
            assert!((a[name] - b[name]).abs() <= 1e-9 * b[name].abs() + 1e-24, "{name}: {:e} and {:e}", a[name], b[name]);
        }
    }

    // 2. Honest refusal diagnostics for unsupported variants & invalid parameters.
    let bad_decks: &[(&str, &str)] = &[
        (
            "nqs\n.model m pspnqs103va (type=1)\nN1 1 2 0 0 m\n.end\n",
            "pspnqs103va",
        ),
        (
            "sh\n.model m psp103tva (type=1)\nN1 1 2 0 0 m\n.end\n",
            "psp103tva",
        ),
        (
            "swnqs\n.model m psp103va (type=1 swnqs=2)\nN1 1 2 0 0 m\n.end\n",
            "swnqs",
        ),
        (
            "rtho\n.model m psp103va (type=1 rtho=150)\nN1 1 2 0 0 m\n.end\n",
            "self-heating",
        ),
        (
            "cth\n.model m psp103va (type=1 cth=1e-9)\nN1 1 2 0 0 m\n.end\n",
            "self-heating",
        ),
        (
            "badsw\n.model m_bad psp103va (type=1 swgeo=5)\nN1 1 2 0 0 m_bad\n.end\n",
            "model 'm_bad'",
        ),
        (
            "badm\n.model m psp103va (type=1)\nN1 1 2 0 0 m m=-1\n.end\n",
            "m",
        ),
        (
            "badpar\n.model m psp103va (type=1 bogus_param=1)\nN1 1 2 0 0 m\n.end\n",
            "bogus_param",
        ),
        ("r\n.model m psp103va (type=0)\nN1 1 2 0 0 m\n.end\n", "model 'm': type = 0.0 must be 1 or -1"),
        ("r\n.model m psp103va (type=-0.5)\nN1 1 2 0 0 m\n.end\n", "model 'm': type = -0.5 must be 1 or -1"),
        ("r\n.model m psp103va (type=1 toxo=1e-11)\nN1 1 2 0 0 m\n.end\n", "model 'm': toxo = 1e-11 must be at least 1e-10"),
        ("r\n.model m psp103va (type=1 pbot=0.96)\nN1 1 2 0 0 m\n.end\n", "model 'm': pbot = 0.96 must be from 0.05 to 0.95"),
        ("r\n.model m psp103va (type=1 scref=0)\nN1 1 2 0 0 m\n.end\n", "model 'm': scref = 0.0 must be positive"),
        ("r\n.model m psp103va (type=1 l=1e-10)\nN1 1 2 0 0 m\n.end\n", "model 'm': l = 1e-10 must be at least 1e-9"),
        ("r\n.model m psp103va (type=1)\nN1 1 2 0 0 m l=-0.13u\n.end\n", "must be at least 1e-9"),
        ("r\n.model m psp103va (type=1)\nN1 1 2 0 0 m as=-1p\n.end\n", "as = -1e-12 must be at least 0.0"),
        ("r\n.model m psp103va (type=1)\nN1 1 2 0 0 m ngcon=3\n.end\n", "ngcon = 3.0 must be from 1.0 to 2.0"),
        ("r\n.model m psp103va (type=1)\nN1 1 2 0 0 m ngcon=2.0000001\n.end\n", "ngcon = 2.0000001 must be from 1.0 to 2.0"),
        ("r\n.model m psp103va (type=1)\nN1 1 2 0 0 m as='0.3-0.1-0.2'\n.end\n", "must be at least 0.0"),
        ("r\n.model m psp103va (type=1)\nN1 1 2 0 0 m nf=0\n.end\n", "nf = 0.0 must be a number of fingers from 1 to 2147483647"),
        ("r\n.model m psp103va (type=1 kuo=1e-8)\nN1 1 2 0 0 m nf=1e17 sa=1u sb=1u\n.end\n", "nf = 1e17 must be"),
    ];

    for &(text, expected) in bad_decks {
        let msg = match Deck::parse(text, Path::new("bad.cir"), &Dialect::default())
            .and_then(|d| d.elaborate(&Variant::default()))
        {
            Err(e) => e.to_string(),
            Ok(c) => lower(&c, &all_builders())
                .err()
                .unwrap_or_else(|| panic!("expected refusal containing '{expected}' for:\n{text}"))
                .to_string(),
        };
        assert!(
            msg.to_lowercase().contains(&expected.to_lowercase()),
            "expected '{expected}' in refusal message, got: {msg}"
        );
    }

    // 3. Values at the ends of the ranges are fine, and so is what ngspice rounds to a whole number.
    for (card, instance) in [
        ("type=-1 pbot=0.05 psti=0.95 toxo=1e-10 swjunexp=1", "l=1e-9 w=1e-9 ngcon=1 as=0 mult=0"),
        ("type=0.6 swgeo=0", "nf=0.5 ngcon=2"),
        ("type=-1.5", ""),
        // Arithmetic that ends one digit past the end.
        ("type=1 pscebo='(0.1+0.2)/0.3' epsroxo='(0.1+0.7)*1.25'", "ngcon='2*(0.1+0.2)/0.3'"),
    ] {
        parse_and_build(&format!("edge\n.model m psp103va ({card})\nV1 1 0 0\nN1 1 1 0 0 m {instance}\n.end\n"));
    }
}
