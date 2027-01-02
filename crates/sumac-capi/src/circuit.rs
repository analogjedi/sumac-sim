/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Circuits: read from a netlist or built element by element, then run.

use crate::control::Watch;
use crate::handle::*;
use crate::result::{raw_format, SumacResult, ResultBody};
use sumac::circuit::{
    Analysis, Circuit, Device, Kind, ModelCard, ModelKind, Params, Save, Source, Sweep, SweepScale, SweepTarget, Wave,
};
use sumac::{raw::RawWriter, BinWidth, Design, Error, ErrorKind, LoadOptions, Mark, Memory, Rules, Sink};
use std::ffi::{c_char, c_double, c_int, CString};
use std::path::{Path, PathBuf};
use std::ptr;

pub const SUMAC_BIN_PER_FINGER: c_int = 0;
pub const SUMAC_BIN_TOTAL: c_int = 1;

pub const SUMAC_RESISTOR: c_int = 0;
pub const SUMAC_CAPACITOR: c_int = 1;
pub const SUMAC_INDUCTOR: c_int = 2;
pub const SUMAC_MUTUAL: c_int = 3;
pub const SUMAC_VSOURCE: c_int = 4;
pub const SUMAC_ISOURCE: c_int = 5;
pub const SUMAC_VCVS: c_int = 6;
pub const SUMAC_VCCS: c_int = 7;
pub const SUMAC_CCCS: c_int = 8;
pub const SUMAC_CCVS: c_int = 9;
pub const SUMAC_DIODE: c_int = 10;
pub const SUMAC_BJT: c_int = 11;
pub const SUMAC_MOSFET: c_int = 12;
pub const SUMAC_SWITCH: c_int = 13;

pub const SUMAC_MODEL_R: c_int = 0;
pub const SUMAC_MODEL_C: c_int = 1;
pub const SUMAC_MODEL_D: c_int = 2;
pub const SUMAC_MODEL_NPN: c_int = 3;
pub const SUMAC_MODEL_PNP: c_int = 4;
pub const SUMAC_MODEL_NMOS: c_int = 5;
pub const SUMAC_MODEL_PMOS: c_int = 6;
pub const SUMAC_MODEL_SW: c_int = 7;
pub const SUMAC_MODEL_CSW: c_int = 8;
pub const SUMAC_MODEL_VDMOSN: c_int = 9;
pub const SUMAC_MODEL_VDMOSP: c_int = 10;

pub const SUMAC_SWEEP_LINEAR: c_int = 0;
pub const SUMAC_SWEEP_DECADE: c_int = 1;
pub const SUMAC_SWEEP_OCTAVE: c_int = 2;

pub const SUMAC_NUMERIC_STRICT: c_int = 0;
pub const SUMAC_NUMERIC_CERTIFIED: c_int = 1;

pub const SUMAC_PRESET_GOLDEN: c_int = 0;
pub const SUMAC_PRESET_ACCURATE: c_int = 1;
pub const SUMAC_PRESET_FAST: c_int = 2;

fn kind(k: c_int) -> Result<Kind, Error> {
    use Kind::*;
    let all =
        [Resistor, Capacitor, Inductor, Mutual, VSource, ISource, Vcvs, Vccs, Cccs, Ccvs, Diode, Bjt, Mosfet, Switch];
    usize::try_from(k)
        .ok()
        .and_then(|k| all.get(k).copied())
        .ok_or_else(|| argument(format!("unknown device kind {k}")))
}

fn sweep_scale(s: c_int) -> Result<SweepScale, Error> {
    match s {
        SUMAC_SWEEP_LINEAR => Ok(SweepScale::Linear),
        SUMAC_SWEEP_DECADE => Ok(SweepScale::Decade),
        SUMAC_SWEEP_OCTAVE => Ok(SweepScale::Octave),
        _ => Err(argument(format!("unknown frequency scale {s}"))),
    }
}

fn model_kind(k: c_int) -> Result<ModelKind, Error> {
    use ModelKind::*;
    let all = [R, C, D, Npn, Pnp, Nmos, Pmos, Sw, Csw, VdmosN, VdmosP];
    usize::try_from(k).ok().and_then(|k| all.get(k).copied()).ok_or_else(|| argument(format!("unknown model kind {k}")))
}

pub type SumacCircuit = Handle<CircuitBody>;

pub struct CircuitBody {
    pub(crate) design: Design,
    /// The netlist, as the user named it.
    pub(crate) name: String,
    load: LoadOptions,
    /// Something was loaded or added, so nothing else may be loaded.
    used: bool,
    /// Warnings of the last run, or what had been noticed when a netlist could not be read
    /// or used.
    pub(crate) warnings: Vec<CString>,
    pub(crate) watch: Watch,
    /// What the netlist may do when everything it asks for is done.
    pub(crate) rules: Rules,
}

impl CircuitBody {
    fn build(&mut self) -> Result<&mut Circuit, Error> {
        let c = self.design.built_mut()?;
        self.used = true;
        Ok(c)
    }
    fn device(&mut self, id: u32) -> Result<&mut Device, Error> {
        self.build()?.devices.get_mut(id as usize).ok_or_else(|| argument(format!("there is no device number {id}")))
    }
    /// The source of an independent source, created on first use.
    fn source(&mut self, id: u32) -> Result<&mut Source, Error> {
        let d = self.device(id)?;
        if !matches!(d.kind, Kind::VSource | Kind::ISource) {
            return Err(argument(format!("'{}' is not an independent source", d.name)));
        }
        Ok(d.source.get_or_insert(Source::dc(0.0)))
    }
    /// Set a waveform. It replaces the DC value by the waveform's value at time
    /// 0, until a DC value is set again.
    fn wave(&mut self, id: u32, wave: Wave) -> Result<(), Error> {
        let source = self.source(id)?;
        wave.check().map_err(argument)?;
        (source.dc, source.wave) = (None, Some(wave));
        Ok(())
    }
}

/// Make an empty circuit. Fails only if `out` is null or the processor does not do.
#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_create(out: *mut *mut SumacCircuit) -> c_int {
    let Some(out) = out.as_mut() else { return SUMAC_ERR_ARGUMENT };
    if sumac_num::processor::check().is_err() {
        *out = std::ptr::null_mut();
        return SUMAC_ERR_UNSUPPORTED;
    }
    create(out)
}

/// Not part of the function above, which has to work on any processor.
#[inline(never)]
fn create(out: &mut *mut SumacCircuit) -> c_int {
    *out = Handle::make(CircuitBody {
        design: Design::from_circuit(Circuit::new("")),
        name: String::new(),
        load: LoadOptions::default(),
        used: false,
        warnings: Vec::new(),
        watch: Watch::default(),
        rules: Rules::default(),
    });
    SUMAC_OK
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_free(circuit: *mut SumacCircuit) {
    free(circuit)
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_error(circuit: *const SumacCircuit) -> *const c_char {
    message(circuit)
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_set_bin_width(circuit: *mut SumacCircuit, bin_width: c_int) -> c_int {
    call(circuit, |c| {
        c.load.bin_width = match bin_width {
            SUMAC_BIN_PER_FINGER => BinWidth::PerFinger,
            SUMAC_BIN_TOTAL => BinWidth::Total,
            _ => return Err(argument(format!("unknown bin width rule {bin_width}"))),
        };
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_add_include_dir(circuit: *mut SumacCircuit, dir: *const c_char) -> c_int {
    call(circuit, |c| {
        c.load.include_dirs.push(PathBuf::from(string(dir, "dir")?));
        Ok(())
    })
}

fn load(c: &mut CircuitBody, name: &str, read: impl FnOnce(&LoadOptions) -> Result<Design, Error>) -> Result<(), Error> {
    if c.used {
        return Err(Error::new(ErrorKind::State, "this circuit already has contents: create another"));
    }
    c.warnings.clear();
    let design = read(&c.load).map_err(|e| noticed(&mut c.warnings, e))?;
    c.design.replace_circuit(design);
    c.name = name.into();
    c.used = true;
    Ok(())
}

/// Keep what had been noticed before an error, for the program to ask for.
pub(crate) fn noticed(warnings: &mut Vec<CString>, e: Error) -> Error {
    *warnings = e.warnings.iter().map(|w| text(w.as_str())).collect();
    e
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_load_file(circuit: *mut SumacCircuit, path: *const c_char) -> c_int {
    call(circuit, |c| {
        let path = string(path, "path")?;
        load(c, path, |how| Design::load(Path::new(path), how))
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_load_string(
    circuit: *mut SumacCircuit,
    netlist: *const c_char,
    name: *const c_char,
) -> c_int {
    call(circuit, |c| {
        let (netlist, name) = (string(netlist, "netlist")?, string(name, "name")?);
        load(c, name, |how| Design::parse(netlist, Path::new(name), how))
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_set_title(circuit: *mut SumacCircuit, title: *const c_char) -> c_int {
    call(circuit, |c| {
        c.build()?.title = string(title, "title")?.into();
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_set_temp(circuit: *mut SumacCircuit, celsius: c_double) -> c_int {
    call(circuit, |c| c.design.set_temp(celsius))
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_set_seed(circuit: *mut SumacCircuit, seed: u64) -> c_int {
    call(circuit, |c| {
        c.design.set_seed(seed);
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_set_param(
    circuit: *mut SumacCircuit,
    name: *const c_char,
    value: c_double,
) -> c_int {
    call(circuit, |c| c.design.set_param(string(name, "name")?, value))
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_set_option(
    circuit: *mut SumacCircuit,
    name: *const c_char,
    value: c_double,
) -> c_int {
    call(circuit, |c| c.design.set_option(string(name, "name")?, value))
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_node(
    circuit: *mut SumacCircuit,
    name: *const c_char,
    node: *mut u32,
) -> c_int {
    call(circuit, |c| {
        let name = string(name, "name")?.to_ascii_lowercase();
        let node = out(node, "node")?;
        if name.is_empty() {
            return Err(argument("a node needs a name"));
        }
        *node = c.build()?.node(&name);
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_add_model(
    circuit: *mut SumacCircuit,
    name: *const c_char,
    model_type: c_int,
    model: *mut u32,
) -> c_int {
    call(circuit, |c| {
        let name = string(name, "name")?.to_ascii_lowercase();
        let card = ModelCard { name, kind: model_kind(model_type)?, params: Params::default() };
        let model = out(model, "model")?;
        *model = c.build()?.add_model(card);
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_model_param(
    circuit: *mut SumacCircuit,
    model: u32,
    name: *const c_char,
    value: c_double,
) -> c_int {
    call(circuit, |c| {
        let name = string(name, "name")?.to_ascii_lowercase();
        let card = c.build()?.models.get_mut(model as usize);
        card.ok_or_else(|| argument(format!("there is no model number {model}")))?.params.set(&name, value);
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_add_device(
    circuit: *mut SumacCircuit,
    name: *const c_char,
    device_type: c_int,
    nodes: *const u32,
    n_nodes: usize,
    device: *mut u32,
) -> c_int {
    call(circuit, |c| {
        let name = string(name, "name")?.to_ascii_lowercase();
        let kind = kind(device_type)?;
        let mut nodes = array(nodes, n_nodes, "nodes")?.to_vec();
        let device = out(device, "device")?;
        let built = c.build()?;
        let wanted: &[usize] = match kind {
            Kind::Mutual => &[0],
            Kind::Vcvs | Kind::Vccs => &[4],
            // The fifth is the thermal one of a VBIC transistor. The usual number stands last.
            Kind::Bjt => &[3, 5, 4],
            Kind::Mosfet => &[3, 4],
            Kind::Switch => &[2, 4],
            _ => &[2],
        };
        if !wanted.contains(&nodes.len()) {
            return Err(argument(format!("'{name}' needs {} nodes, not {}", wanted[wanted.len() - 1], nodes.len())));
        }
        if let Some(n) = nodes.iter().find(|&&n| n as usize >= built.node_count()) {
            return Err(argument(format!("'{name}': there is no node number {n}")));
        }
        if kind == Kind::Bjt && nodes.len() == 3 {
            // The substrate that was left out is ground, as in a netlist.
            nodes.push(0);
        }
        *device = built.add(Device::new(name, kind, &nodes)).map_err(argument)?;
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_device_param(
    circuit: *mut SumacCircuit,
    device: u32,
    name: *const c_char,
    value: c_double,
) -> c_int {
    call(circuit, |c| {
        let name = string(name, "name")?.to_ascii_lowercase();
        c.device(device)?.params.set(&name, value);
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_device_model(circuit: *mut SumacCircuit, device: u32, model: u32) -> c_int {
    call(circuit, |c| {
        if model as usize >= c.build()?.models.len() {
            return Err(argument(format!("there is no model number {model}")));
        }
        c.device(device)?.model = Some(model);
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_device_control(
    circuit: *mut SumacCircuit,
    device: u32,
    control: u32,
) -> c_int {
    call(circuit, |c| {
        let other = c.device(control)?.name.clone();
        let d = c.device(device)?;
        if d.kind == Kind::Mutual && d.controls.contains(&control) {
            return Err(argument(format!("'{}' couples '{other}' with itself", d.name)));
        }
        d.controls.push(control);
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_find_device(
    circuit: *mut SumacCircuit,
    name: *const c_char,
    device: *mut u32,
) -> c_int {
    call(circuit, |c| {
        let name = string(name, "name")?.to_ascii_lowercase();
        let device = out(device, "device")?;
        let found = match c.design.built_mut() {
            Ok(built) => built.find_device(&name),
            Err(_) => c.design.circuit()?.find_device(&name),
        };
        *device = found.ok_or_else(|| argument(format!("there is no device '{name}'")))?;
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_source_dc(circuit: *mut SumacCircuit, device: u32, value: c_double) -> c_int {
    call(circuit, |c| {
        let source = c.source(device)?;
        if !value.is_finite() {
            return Err(argument("a source needs a finite value"));
        }
        source.dc = Some(value);
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_source_ac(
    circuit: *mut SumacCircuit,
    device: u32,
    magnitude: c_double,
    phase_deg: c_double,
) -> c_int {
    call(circuit, |c| {
        let source = c.source(device)?;
        if !magnitude.is_finite() || !phase_deg.is_finite() {
            return Err(argument("a source needs a finite value"));
        }
        (source.ac_mag, source.ac_phase) = (magnitude, phase_deg);
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_source_pulse(
    circuit: *mut SumacCircuit,
    device: u32,
    v1: c_double,
    v2: c_double,
    delay: c_double,
    rise: c_double,
    fall: c_double,
    width: c_double,
    period: c_double,
    cycles: c_double,
) -> c_int {
    call(circuit, |c| {
        if !(rise > 0.0 && fall > 0.0) {
            return Err(argument("a pulse needs rise and fall times greater than 0: a jump cannot be simulated"));
        }
        c.wave(device, Wave::Pulse { v1, v2, delay, rise, fall, width, period, cycles })
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_source_sin(
    circuit: *mut SumacCircuit,
    device: u32,
    offset: c_double,
    amplitude: c_double,
    frequency: c_double,
    delay: c_double,
    damping: c_double,
    phase_deg: c_double,
) -> c_int {
    call(circuit, |c| {
        c.wave(device, Wave::Sin { offset, amplitude, freq: frequency, delay, damping, phase: phase_deg })
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_source_exp(
    circuit: *mut SumacCircuit,
    device: u32,
    v1: c_double,
    v2: c_double,
    rise_delay: c_double,
    rise_tau: c_double,
    fall_delay: c_double,
    fall_tau: c_double,
) -> c_int {
    call(circuit, |c| c.wave(device, Wave::Exp { v1, v2, rise_delay, rise_tau, fall_delay, fall_tau }))
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_source_pwl(
    circuit: *mut SumacCircuit,
    device: u32,
    times: *const c_double,
    values: *const c_double,
    n: usize,
    delay: c_double,
) -> c_int {
    call(circuit, |c| {
        let (times, values) = (array(times, n, "times")?, array(values, n, "values")?);
        let points: Vec<(f64, f64)> = times.iter().copied().zip(values.iter().copied()).collect();
        c.wave(device, Wave::Pwl { points, delay, repeat_from: None })
    })
}

/// The source is driven by the program. Works on a circuit from a netlist too.
#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_source_external(
    circuit: *mut SumacCircuit,
    source: *const c_char,
    initial: c_double,
) -> c_int {
    call(circuit, |c| {
        let source = string(source, "source")?;
        c.design.set_external(source, (!initial.is_nan()).then_some(initial));
        Ok(())
    })
}

fn node_value(c: &mut CircuitBody, node: u32, value: f64) -> Result<(u32, f64), Error> {
    if node == 0 || node as usize >= c.build()?.node_count() || !value.is_finite() {
        return Err(argument(format!("cannot set node number {node} to {value}")));
    }
    Ok((node, value))
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_set_ic(circuit: *mut SumacCircuit, node: u32, volts: c_double) -> c_int {
    call(circuit, |c| {
        let ic = node_value(c, node, volts)?;
        c.build()?.ics.push(ic);
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_set_nodeset(circuit: *mut SumacCircuit, node: u32, volts: c_double) -> c_int {
    call(circuit, |c| {
        let guess = node_value(c, node, volts)?;
        c.build()?.nodesets.push(guess);
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_add_op(circuit: *mut SumacCircuit) -> c_int {
    call(circuit, |c| {
        c.build()?.analyses.push(Analysis::Op);
        Ok(())
    })
}

/// Sweep `n` things, the first fastest. Each target is the name of an
/// independent source or `temp`.
#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_add_dc(
    circuit: *mut SumacCircuit,
    n: usize,
    targets: *const *const c_char,
    start: *const c_double,
    stop: *const c_double,
    step: *const c_double,
) -> c_int {
    call(circuit, |c| {
        let targets = array(targets, n, "targets")?;
        let (start, stop, step) = (array(start, n, "start")?, array(stop, n, "stop")?, array(step, n, "step")?);
        if n == 0 {
            return Err(argument("a DC sweep needs something to sweep"));
        }
        let built = c.build()?;
        let mut sweeps = Vec::new();
        for k in 0..n {
            let name = string(targets[k], "target")?.to_ascii_lowercase();
            let target = if name == "temp" {
                SweepTarget::Temperature
            } else {
                SweepTarget::Source(
                    built.find_device(&name).ok_or_else(|| argument(format!("there is no device '{name}'")))?,
                )
            };
            sweeps.push(Sweep { target, start: start[k], stop: stop[k], step: step[k] });
        }
        built.analyses.push(Analysis::Dc { sweeps });
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_add_ac(
    circuit: *mut SumacCircuit,
    scale: c_int,
    points: usize,
    start: c_double,
    stop: c_double,
) -> c_int {
    call(circuit, |c| {
        let scale = sweep_scale(scale)?;
        c.build()?.analyses.push(Analysis::Ac { scale, points, start, stop });
        Ok(())
    })
}

/// Noise at `v(output) - v(reference)`, also referred to the source `input`.
#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_add_noise(
    circuit: *mut SumacCircuit,
    output: u32,
    reference: u32,
    input: *const c_char,
    scale: c_int,
    points: usize,
    start: c_double,
    stop: c_double,
) -> c_int {
    call(circuit, |c| {
        let input = string(input, "input")?.to_ascii_lowercase();
        let scale = sweep_scale(scale)?;
        let built = c.build()?;
        if let Some(n) = [output, reference].into_iter().find(|&n| n as usize >= built.node_count()) {
            return Err(argument(format!("there is no node number {n}")));
        }
        let input = built.find_device(&input).ok_or_else(|| argument(format!("there is no device '{input}'")))?;
        built.analyses.push(Analysis::Noise { output: (output, reference), input, scale, points, start, stop });
        Ok(())
    })
}

/// `max_step` 0 means the default.
#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_add_tran(
    circuit: *mut SumacCircuit,
    step: c_double,
    stop: c_double,
    start: c_double,
    max_step: c_double,
    uic: c_int,
) -> c_int {
    call(circuit, |c| {
        let max_step = (max_step != 0.0).then_some(max_step);
        c.build()?.analyses.push(Analysis::Tran { step, stop, start, max_step, uic: uic != 0 });
        Ok(())
    })
}

/// `all`, `v(node)` or `i(device)`.
#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_save(circuit: *mut SumacCircuit, what: *const c_char) -> c_int {
    call(circuit, |c| {
        let what = string(what, "what")?.to_ascii_lowercase();
        let built = c.build()?;
        let inner = |p: &str| what.strip_prefix(p).and_then(|w| w.strip_suffix(')'));
        let save = if what == "all" {
            Save::AllNodes
        } else if let Some(node) = inner("v(") {
            Save::Voltage(built.find_node(node).ok_or_else(|| argument(format!("there is no node '{node}'")))?)
        } else if let Some(dev) = inner("i(") {
            Save::Current(built.find_device(dev).ok_or_else(|| argument(format!("there is no device '{dev}'")))?)
        } else {
            return Err(argument(format!("cannot save '{what}': expected all, v(node) or i(device)")));
        };
        built.saves.push(save);
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_warning_count(circuit: *mut SumacCircuit, count: *mut usize) -> c_int {
    call(circuit, |c| {
        *out(count, "count")? = c.warnings.len();
        Ok(())
    })
}

/// The string lives until the next call that sets them.
#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_warning(
    circuit: *mut SumacCircuit,
    index: usize,
    warning: *mut *const c_char,
) -> c_int {
    call(circuit, |c| {
        let warning = out(warning, "warning")?;
        let w = c.warnings.get(index).ok_or_else(|| argument(format!("there is no warning number {index}")))?;
        *warning = w.as_ptr();
        Ok(())
    })
}

/// Hands every point to both.
struct Both<'a>(&'a mut RawWriter, &'a mut Memory);

impl Sink for Both<'_> {
    fn begin(&mut self, info: &sumac::PlotInfo) -> Result<(), Error> {
        self.0.begin(info)?;
        self.1.begin(info)
    }
    fn point(&mut self, row: &[f64]) -> Result<(), Error> {
        self.0.point(row)?;
        self.1.point(row)
    }
    fn row(&mut self, row: &[f64], mark: Mark) -> Result<(), Error> {
        self.0.row(row, mark)?;
        self.1.row(row, mark)
    }
    fn incomplete(&mut self, why: &Error) {
        self.0.incomplete(why);
        self.1.incomplete(why);
    }
    fn end(&mut self) -> Result<(), Error> {
        self.0.end()?;
        self.1.end()
    }
}

/// Keeps nothing.
struct Discard;

impl Sink for Discard {
    fn begin(&mut self, _: &sumac::PlotInfo) -> Result<(), Error> {
        Ok(())
    }
    fn point(&mut self, _: &[f64]) -> Result<(), Error> {
        Ok(())
    }
    fn end(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

/// Run every analysis. Writes a raw file while running if `raw_path` is not
/// null, and keeps the results in memory if `result` is not null.
#[no_mangle]
pub unsafe extern "C" fn sumac_circuit_run(
    circuit: *mut SumacCircuit,
    raw_path: *const c_char,
    format: c_int,
    result: *mut *mut SumacResult,
) -> c_int {
    if let Some(r) = result.as_mut() {
        *r = ptr::null_mut();
    }
    call(circuit, |c| {
        c.warnings.clear();
        let mut tell = c.watch.tell();
        let mut control = c.watch.control(ptr::null(), &mut tell);
        let mut writer = match raw_path.is_null() {
            true => None,
            false => {
                let path = Path::new(string(raw_path, "raw_path")?);
                c.design.inputs().check_output(path)?;
                Some(RawWriter::create(path, raw_format(format)?)?)
            }
        };
        let mut memory = Memory::default();
        let run = match (&mut writer, result.is_null()) {
            (Some(w), false) => c.design.run_controlled(&mut Both(w, &mut memory), &mut control),
            (Some(w), true) => c.design.run_controlled(w, &mut control),
            (None, false) => c.design.run_controlled(&mut memory, &mut control),
            (None, true) => c.design.run_controlled(&mut Discard, &mut control),
        };
        let mut run = run.map_err(|e| noticed(&mut c.warnings, e))?;
        // A file that cannot be completed must not cost the results in memory.
        let written = writer.map_or(Ok(()), RawWriter::finish);
        // A state that does not last changes what the results mean.
        c.warnings = run.warnings.iter().chain(&run.notes).map(|w| text(w.as_str())).collect();
        run.plots = memory.plots;
        // That it was cancelled matters more than what failed before.
        let failed = run.cancelled().or(run.error()).cloned().or(written.err());
        if let Some(r) = result.as_mut() {
            *r = Handle::make(ResultBody::new(run));
        }
        failed.map_or(Ok(()), Err)
    })
}
