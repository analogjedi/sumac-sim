/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Built-in circuit elements and semiconductor models, among the MOSFETs SPICE's
//! levels 1 to 3, BSIM3 and ngspice's VDMOS: BSIM4 has a crate of its own.

#![forbid(unsafe_code)]

mod behavior;
mod bjt;
mod bsim3;
mod card;
mod compact;
mod coupling;
mod diode;
mod junction;
mod linear;
mod meyer;
mod mos1;
mod mos2;
mod mos3;
mod mos_parts;
mod mosfet;
mod switch;
mod vbic;
mod vdmos;

pub use behavior::Behavioral;
pub use bjt::Bjt;
pub use bsim3::Bsim3;
pub use diode::Diode;
pub use linear::Linear;
pub use mos1::Mos1;
pub use mos2::Mos2;
pub use mos3::Mos3;
pub use switch::Switch;
pub use vdmos::Vdmos;

use sumac_circuit::{Circuit, Device, DeviceId, Kind, ModelKind};
use sumac_device::{BuildError, DeviceBuilder, System, Unknown};

/// All builders in this crate.
pub fn builders() -> Vec<&'static dyn DeviceBuilder> {
    vec![&Linear, &Diode, &Bjt, &Mos1, &Mos2, &Mos3, &Bsim3, &Vdmos, &Switch, &Behavioral]
}

/// Every parameter name that a model card of this kind may contain. Anything
/// else is an error when the circuit is built, so a front end that wants to
/// tolerate foreign parameters has to drop them first. Empty for kinds that
/// this crate does not handle.
pub fn model_parameters(kind: ModelKind) -> Vec<&'static str> {
    let names = match kind {
        ModelKind::R => &linear::RESISTOR,
        ModelKind::C => &linear::CAPACITOR,
        ModelKind::D => &diode::NAMES,
        // Of either level.
        ModelKind::Npn | ModelKind::Pnp => return bjt::NAMES.all().chain(vbic::NAMES.all()).collect(),
        ModelKind::Sw => &switch::BY_VOLTAGE,
        ModelKind::Csw => &switch::BY_CURRENT,
        ModelKind::Vswitch => &switch::SMOOTH_BY_VOLTAGE,
        ModelKind::Iswitch => &switch::SMOOTH_BY_CURRENT,
        ModelKind::VdmosN | ModelKind::VdmosP => &vdmos::NAMES,
        _ => return Vec::new(),
    };
    names.all().collect()
}

/// A build error about `dev`.
pub(crate) fn error(dev: &Device, message: impl Into<String>) -> BuildError {
    BuildError { device: dev.name.clone(), message: message.into() }
}

/// The current through another device that `dev` depends on.
pub(crate) fn branch_current(
    c: &Circuit,
    dev: &Device,
    through: DeviceId,
    s: &mut System,
) -> Result<Unknown, BuildError> {
    match c.devices.get(through as usize) {
        Some(d) => match d.kind {
            Kind::VSource | Kind::Inductor | Kind::Vcvs | Kind::Ccvs | Kind::BehavioralV => {
                Ok(s.branch_unknown(c, through))
            }
            _ => {
                let why = "which is neither a voltage source nor an inductor";
                Err(error(dev, format!("depends on the current through '{}', {why}", d.name)))
            }
        },
        None => Err(error(dev, "depends on the current through a device that does not exist")),
    }
}

/// Reject parameters this device would otherwise silently ignore.
pub(crate) fn only(dev: &Device, known: &[&str]) -> Result<(), BuildError> {
    match dev.params.iter().find(|(n, _)| !known.contains(&n.as_str())) {
        Some((n, _)) => Err(error(dev, format!("unknown parameter '{n}'"))),
        None => Ok(()),
    }
}
