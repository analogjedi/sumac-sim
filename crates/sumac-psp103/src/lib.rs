//! The PSP 103.8.2 surface-potential MOSFET model (`psp103va`, quasi-static)
//! with JUNCAP 200.6.2 source/drain junctions.
//!
//! Equations, parameter defaults, geometry/binning scaling (`SWGEO = 0, 1, 2`),
//! mechanical stress, well-proximity effect, temperature scaling and noise
//! (including correlated induced gate and channel thermal noise) are translated
//! from the PSP 103.8.2 and JUNCAP 200.6.2 Verilog-A release by NXP
//! Semiconductors, Delft University of Technology, and CEA; see
//! `LICENSE-PSP103` for the copyright notice and terms.

#![forbid(unsafe_code)]

mod batch;
mod card;
mod equations;
mod juncap;
mod macros;
mod report;
mod scaling;

use batch::{Batch, Member, Nodes};
use card::ModelParams;
use macros::Real;
use scaling::{scale_instance, InstanceParams, ScaledParams, Shape};

use sumac_circuit::{Analysis, Circuit, Device, DeviceId, Kind, ModelId, ModelKind};
use sumac_device::{BuildError, DeviceBatch, DeviceBuilder, System, Unknown, UnknownKind};
use sumac_num::F64s;
use std::collections::{BTreeMap, HashMap};

/// Builds PSP 103.8.2 MOSFETs whose `.model` card has kind `psp103va`.
pub struct Psp103;

/// [`Psp103`] evaluated `W` transistors per SIMD block. Results are bit-identical
/// for any `W`.
pub struct Psp103Lanes<const W: usize>;

fn error(dev: &Device, message: impl Into<String>) -> BuildError {
    BuildError { device: dev.name.clone(), message: message.into() }
}

fn claims(circuit: &Circuit, dev: DeviceId) -> bool {
    let d = &circuit.devices[dev as usize];
    let Some(m) = d.model.map(|id| &circuit.models[id as usize]) else {
        return false;
    };
    d.kind == Kind::Mosfet && m.kind == ModelKind::Psp103va
}

impl DeviceBuilder for Psp103 {
    fn claims(&self, circuit: &Circuit, dev: DeviceId) -> bool {
        claims(circuit, dev)
    }

    fn build(
        &self,
        circuit: &Circuit,
        devs: &[DeviceId],
        sys: &mut System,
    ) -> Result<(), BuildError> {
        // A block costs nearly the same whether all its lanes are in use or not, so that one or
        // two transistors of a kind are quicker in two lanes.
        build(circuit, devs, sys, |shape, members, params| match members.len() {
            ..=2 => Box::new(Batch::<F64s<2>>::new(shape, members, params)),
            _ => Box::new(Batch::<F64s<4>>::new(shape, members, params)),
        })
    }
}

impl<const W: usize> DeviceBuilder for Psp103Lanes<W>
where
    F64s<W>: Real,
{
    fn claims(&self, circuit: &Circuit, dev: DeviceId) -> bool {
        claims(circuit, dev)
    }

    fn build(
        &self,
        circuit: &Circuit,
        devs: &[DeviceId],
        sys: &mut System,
    ) -> Result<(), BuildError> {
        build(circuit, devs, sys, |shape, members, params| {
            Box::new(Batch::<F64s<W>>::new(shape, members, params))
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct InstanceKey {
    model: ModelId,
    bits: [u64; 36],
}

impl InstanceKey {
    fn new(model: ModelId, p: &InstanceParams, circuit_temp_c: f64) -> Self {
        let eff_temp = p.temp_c.unwrap_or(circuit_temp_c);
        let vals = [
            p.l,
            p.w,
            p.sa,
            p.sb,
            p.sd,
            p.sca,
            p.scb,
            p.scc,
            p.sc,
            p.nf,
            p.ngcon,
            p.xgw,
            p.nrs,
            p.nrd,
            p.jw,
            p.delvto,
            p.factuo,
            p.delvtoedge,
            p.factuoedge,
            p.absource,
            p.lssource,
            p.lgsource,
            p.abdrain,
            p.lsdrain,
            p.lgdrain,
            p.as_,
            p.ps,
            p.ad,
            p.pd,
            p.mult,
            p.trise,
            p.dta,
            p.ifactor,
            p.cfactor,
            p.m_factor,
            eff_temp,
        ];
        Self { model, bits: vals.map(f64::to_bits) }
    }
}

fn build(
    circuit: &Circuit,
    devs: &[DeviceId],
    sys: &mut System,
    batch: impl Fn(Shape, &[Member], &[ScaledParams<f64>]) -> Box<dyn DeviceBatch>,
) -> Result<(), BuildError> {
    let has_noise = circuit
        .analyses
        .iter()
        .any(|a| matches!(a, Analysis::Noise { .. }));

    let mut cards: HashMap<ModelId, ModelParams> = HashMap::new();
    let mut param_index: HashMap<InstanceKey, (Shape, u32)> = HashMap::new();
    let mut all_params: Vec<ScaledParams<f64>> = Vec::new();
    let mut groups: BTreeMap<Shape, Vec<Member>> = BTreeMap::new();

    for &id in devs {
        let dev = &circuit.devices[id as usize];
        let fail = |msg: String| error(dev, msg);
        if dev.nodes.len() != 4 {
            return Err(fail(format!("needs 4 nodes, has {}", dev.nodes.len())));
        }
        let Some(model_id) = dev.model else {
            return Err(fail("needs a model".into()));
        };
        if let std::collections::hash_map::Entry::Vacant(e) = cards.entry(model_id) {
            let parsed = ModelParams::from_card(&circuit.models[model_id as usize]).map_err(fail)?;
            e.insert(parsed);
        }
        let card = &cards[&model_id];
        let inst = InstanceParams::read(dev, &card.inst).map_err(fail)?;
        let key = InstanceKey::new(model_id, &inst, circuit.options.temp);

        let (shape, param_idx) = if let Some(&cached) = param_index.get(&key) {
            cached
        } else {
            let (shape, scaled) =
                scale_instance(card, &inst, circuit.options.temp, has_noise).map_err(fail)?;
            let idx = all_params.len() as u32;
            all_params.push(scaled);
            param_index.insert(key, (shape, idx));
            (shape, idx)
        };

        let mut unknowns: Vec<Unknown> = dev.nodes.clone();
        if shape.has_noi {
            unknowns.push(0);
        }
        for name in Nodes::new(shape).1 {
            unknowns.push(sys.add_unknown(format!("{}#{name}", dev.name), UnknownKind::Voltage));
        }

        let scaled_ref = &all_params[param_idx as usize];
        let start = if inst.off {
            [0.0; 3]
        } else if inst.ic == [0.0; 3] {
            [0.1, scaled_ref.start_vgs(), 0.0]
        } else {
            inst.ic.map(|v| v * card.chnl_type)
        };

        groups
            .entry(shape)
            .or_default()
            .push(Member { device: id, param_idx, unknowns, start });
    }

    for (shape, mut members) in groups {
        members.sort_by_key(|m| m.param_idx);
        sys.batches.push(batch(shape, &members, &all_params));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sumac_circuit::{ModelCard, Params, SweepScale};
    use sumac_device::testing::{
        check_batch, check_bend, check_limiting, eval_all, Checks,
    };
    use sumac_device::{check_paths, EvalCx, Limiting};

    fn make_card(name: &str, pairs: &[(&str, f64)]) -> ModelCard {
        let mut params = Params::default();
        for &(k, v) in pairs {
            params.set(k, v);
        }
        ModelCard { name: name.into(), kind: ModelKind::Psp103va, params }
    }

    fn build_system<B: DeviceBuilder>(builder: &B, with_noise: bool) -> (Circuit, System) {
        let mut c = Circuit::new("psp103 test");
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
                start: 1.0e3,
                stop: 1.0e9,
            });
        }

        // 1. Rich global NMOS (`SWGEO=1`) with gate current, GIDL, impact ionization,
        //    JUNCAP full (`SWJUNCAP=3`), STI stress, WPE, poly depletion, QM, edge transistor,
        //    and all 7 parasitic resistances active.
        let m_nmos = c.add_model(make_card(
            "nch_global",
            &[
                ("type", 1.0),
                ("tr", 27.0),
                ("swgeo", 1.0),
                ("swigate", 1.0),
                ("swimpact", 1.0),
                ("swgidl", 1.0),
                ("swjuncap", 3.0),
                ("swjunasym", 1.0),
                ("swnud", 2.0),
                ("swedge", 1.0),
                ("swdelvtac", 1.0),
                ("swqsat", 1.0),
                ("swqpart", 0.0),
                ("swign", 1.0),
                ("swfix", 1.0),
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
                ("nsubedgeo", 5.0e23),
                ("vfbedgeo", -0.85),
                ("wedge", 2.0e-8),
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

        // 2. PMOS with JUNCAP-express (`SWJUNEXP=1`) and binning (`SWGEO=2`).
        let m_pmos = c.add_model(make_card(
            "pch_binned",
            &[
                ("type", -1.0),
                ("tr", 27.0),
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
                ("poneff", 2.8e23),
                ("ponp", 3.5e26),
                ("pobetn", 0.012),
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

        // 3. Local model (`SWGEO=0`) without parasitic resistors.
        let m_local = c.add_model(make_card(
            "nch_local",
            &[
                ("type", 1.0),
                ("swgeo", 0.0),
                ("swjuncap", 1.0),
                ("tox", 2.2e-9),
                ("neff", 3.5e23),
                ("vfb", -0.88),
                ("betn", 0.08),
                ("cox", 1.5e-14),
                ("cgov", 4.0e-16),
                ("cgovd", 4.0e-16),
            ],
        ));

        let d1 = Device::new("n1", Kind::Mosfet, &[n_d, n_g, n_s, n_b])
            .with_model(m_nmos)
            .with("w", 2.0e-6)
            .with("l", 0.13e-6)
            .with("nf", 2.0)
            .with("mult", 2.0)
            .with("as", 0.8e-12)
            .with("ad", 0.7e-12)
            .with("ps", 3.2e-6)
            .with("pd", 3.0e-6)
            .with("nrs", 0.5)
            .with("nrd", 0.5)
            .with("sa", 0.4e-6)
            .with("sb", 0.5e-6)
            .with("sd", 0.38e-6)
            .with("sc", 1.2e-6);
        let d2 = Device::new("n2", Kind::Mosfet, &[n_d, n_g, n_s, n_b])
            .with_model(m_nmos)
            .with("w", 1.0e-6)
            .with("l", 0.5e-6)
            .with("as", 0.4e-12)
            .with("ad", 0.4e-12)
            .with("ps", 2.2e-6)
            .with("pd", 2.2e-6);
        let d3 = Device::new("p1", Kind::Mosfet, &[n_d, n_g, n_s, n_b])
            .with_model(m_pmos)
            .with("w", 1.5e-6)
            .with("l", 0.25e-6)
            .with("as", 0.6e-12)
            .with("ad", 0.6e-12)
            .with("ps", 3.0e-6)
            .with("pd", 3.0e-6);
        let d4 = Device::new("nloc", Kind::Mosfet, &[n_d, n_g, n_s, n_b])
            .with_model(m_local)
            .with("absource", 0.5e-12)
            .with("abdrain", 0.5e-12)
            .with("lssource", 1.5e-6)
            .with("lsdrain", 1.5e-6)
            .with("lgsource", 1.0e-6)
            .with("lgdrain", 1.0e-6);

        let ids: Vec<DeviceId> = [d1, d2, d3, d4]
            .into_iter()
            .map(|d| c.add(d).unwrap())
            .collect();

        let mut sys = System::new(&c);
        builder.build(&c, &ids, &mut sys).unwrap();
        (c, sys)
    }

    fn bias_vectors(n_unknowns: usize) -> Vec<Vec<f64>> {
        let presets: &[[f64; 4]] = &[
            // [Vd, Vg, Vs, Vb]
            [0.9, 1.1, 0.05, -0.2],   // forward saturation
            [0.12, 1.0, 0.0, -0.1],   // forward linear
            [0.8, 0.25, 0.0, 0.0],    // subthreshold
            [0.4, -0.8, 0.0, 0.1],    // accumulation + GIDL
            [-0.75, 0.9, 0.1, -0.15], // reverse saturation (S/D swapped)
            [2.0e-3, 0.65, 0.0, 0.0], // near-zero Vds (away from swjunasym=1 Vds=0 swap kink)
            [-0.9, -1.1, 0.0, 0.2],   // PMOS forward saturation
            [0.6, -0.4, -0.2, 0.8],   // PMOS reverse + junction forward
        ];
        presets
            .iter()
            .enumerate()
            .map(|(p_idx, &[vd, vg, vs, vb])| {
                let mut x = vec![0.0; n_unknowns];
                x[1] = vd;
                x[2] = vg;
                x[3] = vs;
                x[4] = vb;
                for (u, slot) in x.iter_mut().enumerate().skip(5) {
                    // Perturb internal parasitic & noise unknowns deterministically around terminals
                    // so every off-diagonal Jacobian derivative (including `noi`) is exercised.
                    let off = 0.03 * (((u * 7 + p_idx * 13) % 11) as f64 - 5.0) * 0.2;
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
    fn batch_paths_bend_and_limiting_pass_with_and_without_noise() {
        let checks = Checks {
            derivative_tol: 2.0e-5,
            step: 1.0e-6,
            f_floor: 1.0e-14,
            q_floor: 1.0e-24,
            conserves: true,
        };
        for with_noise in [false, true] {
            let (_c, sys) = build_system(&Psp103, with_noise);
            assert!(!sys.batches.is_empty());
            let vectors = bias_vectors(sys.len());
            for (vi, x) in vectors.iter().enumerate() {
                for (bi, b) in sys.batches.iter().enumerate() {
                    check_paths(b.as_ref(), x).unwrap();
                    check_batch(b.as_ref(), x, 1.0e-12, &checks).unwrap_or_else(|e| {
                        panic!("with_noise={with_noise} vec={vi} batch={bi}: {e}")
                    });
                }
            }

            // Bend check away from the Vds = 0 branch swap and strong forward junction clamp.
            let bend_x = {
                let mut x = vec![0.0; sys.len()];
                x[1] = 0.85;
                x[2] = 0.95;
                x[3] = 0.05;
                x[4] = -0.15;
                for u in 5..sys.len() {
                    x[u] = 0.05;
                }
                x
            };
            for b in &sys.batches {
                check_bend(b.as_ref(), &bend_x, 1.0e-12).unwrap();

                // Limiting tangent check: adopt `bend_x`, then jump strongly in one direction.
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
                let mut x1 = bend_x.clone();
                let mut x2 = bend_x.clone();
                for u in 1..sys.len() {
                    x1[u] += 4.5;
                    x2[u] += 9.0;
                }
                check_limiting(b.as_ref(), &adopted.limit, &x1, &x2, 1.0e-12).unwrap();
            }
        }
    }

    #[test]
    fn lane_widths_produce_bit_identical_results() {
        let (_c1, sys1) = build_system(&Psp103Lanes::<1>, true);
        let (_c4, sys4) = build_system(&Psp103Lanes::<4>, true);
        assert_eq!(sys1.len(), sys4.len());
        assert_eq!(sys1.batches.len(), sys4.batches.len());

        for x in bias_vectors(sys1.len()) {
            let cx = EvalCx {
                x: &x,
                from: &x,
                time: 0.0,
                charges: true,
                derivatives: true,
                limiting: Limiting::Off,
                gmin: 1.0e-12,
            };
            for (b1, b4) in sys1.batches.iter().zip(&sys4.batches) {
                let (t1, t4) = (b1.topology(), b4.topology());
                assert_eq!(t1.n_inst(), t4.n_inst());
                let r1 = eval_all(
                    b1.as_ref(),
                    &cx,
                    &vec![0.0; t1.limit_layout().len(t1.n_blocks())],
                    usize::MAX,
                );
                let r4 = eval_all(
                    b4.as_ref(),
                    &cx,
                    &vec![0.0; t4.limit_layout().len(t4.n_blocks())],
                    usize::MAX,
                );
                let (rl1, rl4) = (t1.residual_layout(), t4.residual_layout());
                let (jl1, jl4) = (t1.jacobian_layout(), t4.jacobian_layout());
                for i in 0..t1.n_inst() {
                    for k in 0..t1.n_local {
                        assert_eq!(
                            r1.f[rl1.at(i, k)].to_bits(),
                            r4.f[rl4.at(i, k)].to_bits(),
                            "f mismatch at inst {i} local {k}"
                        );
                        assert_eq!(
                            r1.q[rl1.at(i, k)].to_bits(),
                            r4.q[rl4.at(i, k)].to_bits(),
                            "q mismatch at inst {i} local {k}"
                        );
                    }
                    for e in 0..t1.jacobian.len() {
                        assert_eq!(
                            r1.j[jl1.at(i, e)].to_bits(),
                            r4.j[jl4.at(i, e)].to_bits(),
                            "j mismatch at inst {i} entry {e}"
                        );
                        assert_eq!(
                            r1.jc[jl1.at(i, e)].to_bits(),
                            r4.jc[jl4.at(i, e)].to_bits(),
                            "jc mismatch at inst {i} entry {e}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn symmetric_transistor_is_smooth_at_zero_vds() {
        let mut c = Circuit::new("psp103 vds=0 symmetry");
        let n_d = c.node("d");
        let n_g = c.node("g");
        let n_s = c.node("s");
        let n_b = c.node("b");
        let m = c.add_model(make_card(
            "nch_sym",
            &[
                ("type", 1.0),
                ("swgeo", 1.0),
                ("swjunasym", 0.0),
                ("swigate", 1.0),
                ("swgidl", 1.0),
                ("swjuncap", 3.0),
                ("swign", 1.0),
                ("toxo", 2.2e-9),
                ("nsubo", 3.0e23),
                // Note: in PSP 103.8.2 `Vgdinr` uses poly-depleted `dps` whereas `Vgsinr`
                // uses `x_s` prior to poly-depletion, so `C_dd` is C^1 across `Vds = 0`
                // when `npo = 0` (or `cinrw = 0`) and `swjunasym = 0`.
                ("npo", 0.0),
                ("vfbo", -0.92),
                ("uo", 0.042),
                ("cinrw", 1.5e-16),
                ("cfrw", 1.2e-16),
            ],
        ));
        let id = c
            .add(
                Device::new("n1", Kind::Mosfet, &[n_d, n_g, n_s, n_b])
                    .with_model(m)
                    .with("w", 2.0e-6)
                    .with("l", 0.13e-6)
                    .with("as", 0.8e-12)
                    .with("ad", 0.8e-12)
                    .with("ps", 3.2e-6)
                    .with("pd", 3.2e-6),
            )
            .unwrap();
        c.analyses.push(Analysis::Noise {
            output: (n_d, 0),
            input: 0,
            scale: SweepScale::Decade,
            points: 5,
            start: 1.0e3,
            stop: 1.0e9,
        });
        let mut sys = System::new(&c);
        Psp103.build(&c, &[id], &mut sys).unwrap();
        let mut x = vec![0.0; sys.len()];
        x[1] = 0.0;  // Vd = 0
        x[2] = 0.75; // Vg = 0.75 (strong inversion, Vds = 0)
        x[3] = 0.0;  // Vs = 0
        x[4] = -0.1; // Vb = -0.1
        let checks = Checks {
            derivative_tol: 2.0e-5,
            step: 1.0e-6,
            f_floor: 1.0e-14,
            q_floor: 1.0e-24,
            conserves: true,
        };
        for b in &sys.batches {
            check_batch(b.as_ref(), &x, 1.0e-12, &checks).unwrap();
        }
    }
}
