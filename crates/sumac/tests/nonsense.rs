/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Every parameter of every kind of device, set to numbers that make no sense,
//! as a program can do through the C interface. Whatever happens must be a
//! result of finite numbers or an error, never a panic.

use sumac::circuit::{Analysis, Circuit, Device, Kind, ModelCard, ModelKind, Params, Source, SweepScale};
use sumac::{Design, Error, ErrorKind, PlotInfo, Signal, Sink};
use std::panic::{catch_unwind, AssertUnwindSafe};

const VALUES: [f64; 7] = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -1.0, 1e300, -1e300];

fn circuit(kind: Kind, model: Option<ModelKind>, on_model: &[(&str, f64)], on_device: &[(&str, f64)]) -> Circuit {
    let mut c = Circuit::new("nonsense");
    let [a, b, g] = ["a", "b", "g"].map(|n| c.node(n));
    let source = |v| Source { ac_mag: 1.0, ..Source::dc(v) };
    c.add(Device::new("v1", Kind::VSource, &[a, 0]).with_source(source(1.0))).unwrap();
    c.add(Device::new("v2", Kind::VSource, &[g, 0]).with_source(source(0.7))).unwrap();
    c.add(Device::new("r1", Kind::Resistor, &[a, b]).with("r", 1e3)).unwrap();
    c.add(Device::new("c1", Kind::Capacitor, &[b, 0]).with("c", 1e-12)).unwrap();
    let nodes: &[u32] = match kind {
        Kind::Bjt => &[b, g, 0],
        Kind::Mosfet => &[b, g, 0, 0],
        Kind::Switch | Kind::Vcvs | Kind::Vccs => &[b, 0, g, 0],
        _ => &[b, 0],
    };
    let mut d = Device::new("x1", kind, nodes);
    on_device.iter().for_each(|&(name, v)| d.params.set(name, v));
    if let Some(kind) = model {
        let params: Params = on_model.iter().copied().collect();
        d.model = Some(c.add_model(ModelCard { name: "m".into(), kind, params }));
    }
    c.add(d).unwrap();
    c.analyses = vec![
        Analysis::Op,
        Analysis::Ac { scale: SweepScale::Decade, points: 1, start: 1e3, stop: 1e5 },
        Analysis::Noise { output: (b, 0), input: 0, scale: SweepScale::Decade, points: 1, start: 1e3, stop: 1e5 },
        Analysis::Tran { step: 1e-9, stop: 1e-8, start: 0.0, max_step: None, uic: false },
        Analysis::Tran { step: 1e-9, stop: 1e-8, start: 0.0, max_step: None, uic: true },
    ];
    c
}

/// Looks at every number and ends a transient that grows for ever.
#[derive(Default)]
struct Watch {
    skip: Vec<bool>,
    points: usize,
    bad: bool,
}

impl Sink for Watch {
    fn begin(&mut self, info: &PlotInfo) -> Result<(), Error> {
        // There is no noise at an input that does not reach the output, and none
        // that would be equivalent.
        let column = |s: &Signal| std::iter::repeat_n(s.name.contains("inoise"), info.width());
        self.skip = info.signals.iter().flat_map(column).collect();
        self.points = 0;
        Ok(())
    }
    fn point(&mut self, row: &[f64]) -> Result<(), Error> {
        self.bad |= row.iter().zip(&self.skip).any(|(v, skip)| !skip && !v.is_finite());
        self.points += 1;
        if self.points < 1000 { Ok(()) } else { Err(Error::new(ErrorKind::State, "enough")) }
    }
    fn end(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

fn with<'a>(list: &[(&'a str, f64)], name: &'a str, v: f64) -> Vec<(&'a str, f64)> {
    list.iter().copied().filter(|p| p.0 != name).chain([(name, v)]).collect()
}

#[test]
fn no_parameter_makes_the_simulator_panic() {
    type Given = &'static [(&'static str, f64)];
    type Names = &'static [&'static str];
    let cases: [(Kind, Option<ModelKind>, Given, Given, Names, Names); 14] = [
        (Kind::Resistor, Some(ModelKind::R), &[("rsh", 10.0)], &[("l", 1e-6), ("w", 1e-6)],
            &["r", "rsh", "tc1", "tce", "tnom", "kf", "af", "ef", "lf", "narrow", "defw"], &["r", "ac", "m", "l", "w", "tc1", "temp", "dtemp"]),
        (Kind::Capacitor, Some(ModelKind::C), &[("cj", 1e-3)], &[("l", 1e-6), ("w", 1e-6)], &["cap", "cj", "cjsw", "thick", "di"], &["c", "m", "l", "ic", "temp"]),
        (Kind::Inductor, None, &[], &[("l", 1e-6)], &[], &["l", "m", "ic", "tc1"]),
        (Kind::Vcvs, None, &[], &[("gain", 2.0)], &[], &["gain"]),
        (Kind::Vccs, None, &[], &[("gain", 1e-3)], &[], &["gain", "m"]),
        (Kind::Diode, Some(ModelKind::D), &[("is", 1e-14), ("cjo", 1e-12), ("rs", 1.0)], &[],
            &["is", "n", "rs", "cjo", "vj", "m", "tt", "bv", "ibv", "eg", "xti", "kf", "af", "tnom", "fc"], &["area", "m", "temp", "dtemp", "ic"]),
        (Kind::Bjt, Some(ModelKind::Npn), &[("is", 1e-16), ("bf", 100.0), ("rb", 10.0)], &[],
            &["is", "bf", "br", "nf", "nr", "vaf", "ikf", "ise", "ne", "rb", "rc", "re", "cje", "vje", "mje", "tf", "ptf", "itf", "eg", "xti", "fc", "kf"],
            &["area", "m", "temp"]),
        (Kind::Switch, Some(ModelKind::Sw), &[("vt", 0.5), ("vh", 0.1)], &[], &["vt", "vh", "ron", "roff"], &["on", "m"]),
        (Kind::Mosfet, Some(ModelKind::Nmos), &[("level", 54.0), ("version", 4.5)], &[("w", 1e-6), ("l", 1e-6)],
            &["toxe", "vth0", "k1", "k2", "u0", "vsat", "ndep", "ngate", "xj", "cgso", "cjs", "pbs", "mjs", "js", "rdsw", "nfactor", "voff", "eta0",
              "tnom", "noia", "ef", "rshg", "dvt0", "dvt1", "lpe0", "minv", "pclm", "delta", "lint", "wint", "ll", "lln", "agidl", "cgidl", "bvs", "xjbvs"],
            &["w", "l", "nf", "m", "as", "ad", "ps", "pd", "nrs", "nrd", "sa", "sb", "sd", "temp", "delvto", "mulu0"]),
        (Kind::Mosfet, Some(ModelKind::Nmos), &[("level", 54.0), ("version", 4.5), ("rgatemod", 3.0), ("rbodymod", 1.0), ("rdsmod", 1.0), ("igcmod", 1.0),
            ("fnoimod", 1.0), ("tnoimod", 1.0), ("permod", 0.0)], &[("w", 1e-6), ("l", 1e-6), ("nf", 2.0)],
            &["toxe", "rshg", "xrcrg1", "gbmin", "rbpb", "rdswmin", "aigc", "nigc", "ntnoi", "em"], &["w", "nf", "rbpb", "min", "geomod", "rgeomod"]),
        (Kind::Mosfet, Some(ModelKind::Nmos), &[("level", 54.0), ("version", 4.5), ("diomod", 2.0), ("tnoimod", 0.0), ("geomod", 9.0),
            ("rgeomod", 3.0), ("rsh", 10.0), ("dmcg", 1e-7), ("dmci", 1e-7), ("dmdg", 1e-7)], &[("w", 1e-6), ("l", 1e-6), ("nf", 2.0)],
            &["diomod", "bvs", "bvd", "xjbvs", "ijthsrev", "ijthsfwd", "njs", "jss", "tnoimod", "ntnoi", "rsh", "dmcg", "dmci", "dmdg", "dmcgt", "dwj"],
            &["w", "nf", "min", "geomod", "rgeomod", "xgw", "ngcon", "nrs", "temp"]),
        (Kind::Mosfet, Some(ModelKind::Nmos), &[("level", 54.0), ("version", 4.6), ("diomod", 0.0), ("tnoimod", 0.0), ("xpart", -1.0)],
            &[("w", 1e-6), ("l", 1e-6)], &["bvs", "xjbvs", "njs", "jss", "ntnoi", "rdsw", "clc", "xpart"], &["w", "l", "temp", "as", "ps"]),
        (Kind::Capacitor, None, &[], &[("c", 1e-12)], &[], &["c", "ic"]),
        (Kind::Resistor, None, &[], &[("r", 1e3)], &[], &["r", "ac", "m"]),
    ];
    let mut wrong = Vec::new();
    let mut runs = 0;
    for (kind, model, card, own, on_card, on_device) in cases {
        let all = on_card.iter().map(|n| (true, *n)).chain(on_device.iter().map(|n| (false, *n)));
        for (in_card, name) in all {
            for v in VALUES {
                let c = match in_card {
                    true => circuit(kind, model, &with(card, name, v), own),
                    false => circuit(kind, model, card, &with(own, name, v)),
                };
                runs += 1;
                let what = format!("{kind:?} {} {name}={v:e}", if in_card { "card" } else { "device" });
                let mut watch = Watch::default();
                if catch_unwind(AssertUnwindSafe(|| Design::from_circuit(c).run_into(&mut watch))).is_err() {
                    wrong.push(format!("{what}: panic"));
                }
                if watch.bad {
                    wrong.push(format!("{what}: a result is not finite"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {runs}:\n{}", wrong.len(), wrong.join("\n"));
}
