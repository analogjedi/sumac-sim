/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What `.sens` asks for: how an output follows the value of every element.
//!
//! An element adds something to a few equations, and the transposed equations, solved once, tell what
//! an addition to each of them does to the output. So every derivative is exact and costs a product,
//! as in a noise analysis. No element is moved by a small amount, and nothing is solved twice.

use crate::ac::{all_finite, frequencies, SmallSignal};
use crate::steady::Purpose;
use crate::transfer::{at_rest, Sum};
use crate::{Error, Simulator};
use sumac_circuit::{Circuit, Device, DeviceId, Kind, Output, SweepScale};
use sumac_device::{Adjustable, DeviceBuilder, Quantity, Unknown};
use sumac_num::{real, C64};
use std::collections::HashMap;

/// So many devices are named in a message.
const NAMED: usize = 5;

/// With respect to what an output is derived.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    /// The value of an element, or the DC value of a source.
    Value,
    /// The resistance for small signals, where the netlist gives one with `ac=`.
    AcValue,
    /// The number of copies, `m=`.
    Copies,
    /// The logarithm of the value: the value times the derivative by it.
    Logarithm,
    /// The magnitude of a source in a small-signal analysis.
    AcMagnitude,
}

/// One result of [`Simulator::sensitivities`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sensitivity {
    pub device: DeviceId,
    pub by: By,
}

/// An element with a value, and where it is in the equations.
struct Element {
    device: DeviceId,
    value: Adjustable,
    p: Unknown,
    n: Unknown,
    /// Its current, if that is an unknown.
    branch: Option<Unknown>,
}

/// Two coils that are coupled: the positions of both in the list, and the inductance between them.
struct Coupling {
    coils: [usize; 2],
    mutual: f64,
}

/// An independent source: its unit contributions, copies not counted.
struct Source {
    device: DeviceId,
    rows: Sum,
    copies: Option<f64>,
    dc: f64,
    /// Of one volt or ampere of its magnitude for small signals.
    phase: C64,
}

/// Everything that has a value.
struct Values {
    elements: Vec<Element>,
    couplings: Vec<Coupling>,
    sources: Vec<Source>,
}

/// The solution of the transposed equations, with laws or without.
struct Reach<'a> {
    y: &'a [C64],
    common: &'a [C64],
}

impl Reach<'_> {
    /// What one unit added to this equation does to the output.
    fn of(&self, row: Unknown) -> C64 {
        let of_law = self.common.get(row as usize).copied().unwrap_or(C64::ZERO);
        -(self.y[row as usize] + of_law)
    }
}

impl Element {
    /// Derivative of the output by the resistance, capacitance or inductance as it is between the
    /// nodes, that of all copies together. `x` is the solution, at the frequency `omega`.
    fn by_itself(&self, r: f64, omega: f64, x: &[C64], to: &Reach) -> C64 {
        let across = x[self.p as usize] - x[self.n as usize];
        let path = to.of(self.p) - to.of(self.n);
        match (self.value.what, self.branch) {
            (Quantity::Resistance, None) => -(path * across * (1.0 / r) * (1.0 / r)),
            // Its own equation is `v - r i = 0`.
            (Quantity::Resistance, Some(i)) => -(to.of(i) * x[i as usize]),
            (Quantity::Capacitance, _) => path * across * C64::new(0.0, omega),
            (Quantity::Inductance, i) => {
                let i = i.expect("the current of a coil is an unknown");
                -(to.of(i) * x[i as usize]) * C64::new(0.0, omega)
            }
        }
    }
}

impl Values {
    fn new(sim: &Simulator, builders: &[&dyn DeviceBuilder]) -> Result<Values, Error> {
        let circuit = &sim.circuit;
        let mut elements: Vec<Element> = Vec::new();
        let mut place: HashMap<DeviceId, usize> = HashMap::new();
        for (device, d) in (0..).zip(&circuit.devices) {
            if is_part(circuit, d) {
                continue;
            }
            let Some(builder) = builders.iter().find(|b| b.claims(circuit, device)) else { continue };
            if let Some(value) = builder.adjustable(circuit, device)? {
                place.insert(device, elements.len());
                elements.push(Element { device, value, p: d.nodes[0], n: d.nodes[1], branch: sim.branch(device) });
            }
        }
        let mut couplings = Vec::new();
        for d in circuit.devices.iter().filter(|d| d.kind == Kind::Mutual) {
            if let [Some(a), Some(b)] = [0, 1].map(|k| d.controls.get(k).and_then(|c| place.get(c)).copied()) {
                let inside = elements[a].value.actual() * elements[b].value.actual();
                couplings.push(Coupling { coils: [a, b], mutual: d.params.get_or("k", 0.0) * inside.sqrt() });
            }
        }
        let dc = sim.core.drive.values(None);
        let source = |(s, dc): (&sumac_device::SourceStamp, f64)| {
            let d = &circuit.devices[s.device as usize];
            let is_current = d.kind == Kind::ISource;
            let angle = s.source.ac_phase * (std::f64::consts::PI / 180.0);
            Source {
                device: s.device,
                rows: if is_current { vec![(d.nodes[0], 1.0), (d.nodes[1], -1.0)] } else { s.rows.clone() },
                copies: is_current.then(|| d.params.get_or("m", 1.0)),
                dc,
                phase: C64::new(real::cos(angle), real::sin(angle)),
            }
        };
        let sources = sim.core.eq.sys.sources.iter().zip(dc).map(source).collect();
        Ok(Values { elements, couplings, sources })
    }

    /// What is asked for, in the order of the devices.
    fn list(&self, ac: bool) -> Vec<Sensitivity> {
        let mut list = Vec::new();
        for e in &self.elements {
            let resistor = e.value.what == Quantity::Resistance;
            if ac || resistor {
                list.push(Sensitivity { device: e.device, by: By::Value });
                if ac && e.value.ac.is_some() {
                    list.push(Sensitivity { device: e.device, by: By::AcValue });
                }
                list.extend([By::Copies, By::Logarithm].map(|by| Sensitivity { device: e.device, by }));
            }
        }
        for s in &self.sources {
            if ac {
                list.push(Sensitivity { device: s.device, by: By::AcMagnitude });
            } else {
                list.push(Sensitivity { device: s.device, by: By::Value });
                list.extend(s.copies.map(|_| Sensitivity { device: s.device, by: By::Copies }));
            }
        }
        list.sort_by_key(|s| s.device);
        list
    }

    /// The values that belong to [`Values::list`], without a frequency for direct current.
    fn take(&self, omega: Option<f64>, x: &[C64], to: &Reach, out: &mut Vec<(DeviceId, C64)>) {
        out.clear();
        let w = omega.unwrap_or(0.0);
        // By the inductance at the terminals; a coupling factor stays when an inductance changes.
        let mut coupled = vec![C64::ZERO; if omega.is_some() { self.elements.len() } else { 0 }];
        for c in self.couplings.iter().filter(|_| omega.is_some()) {
            let [a, b] = c.coils.map(|k| self.elements[k].branch.expect("the current of a coil is an unknown"));
            let both = to.of(a) * x[b as usize] + to.of(b) * x[a as usize];
            for k in c.coils {
                let l = self.elements[k].value.actual();
                if l != 0.0 {
                    coupled[k] -= both * C64::new(0.0, w) * (0.5 * c.mutual / l);
                }
            }
        }
        for (k, e) in self.elements.iter().enumerate() {
            let v = &e.value;
            let resistor = v.what == Quantity::Resistance;
            if omega.is_none() && !resistor {
                continue;
            }
            let mut push = |value: C64| out.push((e.device, value));
            if resistor && v.copies == 0.0 {
                // It is not there. A copy of it would add its conductance.
                let nominal = v.ac.filter(|_| omega.is_some()).unwrap_or(v.value) * v.factor;
                let path = to.of(e.p) - to.of(e.n);
                push(C64::ZERO);
                if omega.is_some() && v.ac.is_some() {
                    push(C64::ZERO);
                }
                push(path * (x[e.p as usize] - x[e.n as usize]) * (1.0 / nominal));
                push(C64::ZERO);
                continue;
            }
            let ac = v.ac.filter(|_| omega.is_some());
            let nominal = ac.unwrap_or(v.value);
            // As it is between the nodes for each unit of what the netlist says.
            let part = if v.what == Quantity::Capacitance { v.factor * v.copies } else { v.factor / v.copies };
            let mut by_itself = e.by_itself(nominal * part, w, x, to);
            if omega.is_some() {
                by_itself += coupled[k];
            }
            let by_value = by_itself * part;
            if ac.is_some() {
                push(C64::ZERO);
            }
            push(by_value);
            if v.what == Quantity::Capacitance {
                push(by_itself * (nominal * v.factor));
            } else {
                push(by_value * (-nominal / v.copies));
            }
            push(by_value * nominal);
        }
        for s in &self.sources {
            let unit = s.rows.iter().fold(C64::ZERO, |sum, &(row, weight)| sum + to.of(row) * weight);
            let copies = s.copies.unwrap_or(1.0);
            if omega.is_some() {
                out.push((s.device, unit * s.phase * copies));
            } else {
                out.push((s.device, unit * copies));
                out.extend(s.copies.map(|_| (s.device, unit * s.dc)));
            }
        }
        out.sort_by_key(|v| v.0);
    }
}

/// Whether this is a part that an element is made of, as the integrator in `b1 a 0 v=idt(v(1))` is,
/// and none that stands in the netlist.
fn is_part(circuit: &Circuit, d: &Device) -> bool {
    d.name.contains('#') && d.nodes.iter().any(|&n| circuit.is_helper(n))
}

/// `q1, q2, d1`, and how many more there are.
fn named(circuit: &Circuit, devices: &[DeviceId]) -> String {
    let names = devices.iter().take(NAMED).map(|&d| circuit.devices[d as usize].name.as_str()).collect::<Vec<_>>();
    let more = devices.len() - names.len();
    names.join(", ") + &if more > 0 { format!(" and {more} more") } else { String::new() }
}

impl Simulator {
    /// The elements whose kind is none of these.
    fn others(&self, kinds: &[Kind]) -> Vec<DeviceId> {
        let is_other = |d: &Device| !kinds.contains(&d.kind) && !is_part(&self.circuit, d);
        (0..).zip(&self.circuit.devices).filter(|(_, d)| is_other(d)).map(|(id, _)| id).collect()
    }

    /// How `output` follows the values of all resistors, capacitors, inductors and independent
    /// sources: around the operating point, or at each frequency of `sweep` (scale, points, start and
    /// stop). `each` receives the frequency, 0 for the operating point, and a number for each
    /// member of the list that it gets with it. `builders` are those that the simulator was made with.
    pub fn sensitivities(
        &mut self,
        output: Output,
        sweep: Option<(SweepScale, usize, f64, f64)>,
        builders: &[&dyn DeviceBuilder],
        mut each: impl FnMut(f64, &[Sensitivity], &[C64]),
    ) -> Result<(), Error> {
        use Kind::*;
        let sum = self.output(output)?;
        let list = match sweep {
            Some((scale, points, start, stop)) => frequencies(scale, points, start, stop)?,
            None => Vec::new(),
        };
        let moving = self.others(&[Resistor, Capacitor, Inductor, Mutual, VSource, ISource, Vcvs, Vccs, Cccs, Ccvs]);
        if sweep.is_some() && !moving.is_empty() {
            return Err(Error::Request(format!(
                "'.sens' with 'ac': the circuit has devices whose operating point the elements move ({}), and that part is not \
                 built: 'ac' sensitivities are given for circuits of R, C, L, linear controlled sources and independent sources",
                named(&self.circuit, &moving)
            )));
        }
        let values = Values::new(self, builders)?;
        let asked = values.list(sweep.is_some());
        self.solve_dc(Purpose::SmallSignals)?;
        self.look_at_the_operating_point(true)?;
        if sweep.is_none() {
            self.look_at_held_integrals("sens");
        }
        let silent = self.others(&[Resistor, Capacitor, Inductor, VSource, ISource]);
        if !silent.is_empty() {
            let (n, s) = (silent.len(), if silent.len() == 1 { "" } else { "s" });
            let models = if n == 1 { "its model" } else { "their models" };
            self.core.notes.push(format!(
                "sens: no sensitivities are given for the parameters of {n} device{s} and {models} ({})",
                named(&self.circuit, &silent)
            ));
        }
        let n = self.core.eq.len();
        let (mut x, mut y) = (vec![C64::ZERO; n], vec![C64::ZERO; n]);
        let mut row = Vec::new();
        let mut out = Vec::new();
        let mut give = |f: f64, omega: Option<f64>, x: &[C64], y: &[C64], common: &[C64]| {
            values.take(omega, x, &Reach { y, common }, &mut row);
            out.clear();
            out.extend(row.iter().map(|v| v.1));
            if let Some(k) = out.iter().position(|v| !(v.re.is_finite() && v.im.is_finite())) {
                let device = &self.circuit.devices[asked[k].device as usize].name;
                return Err(Error::NotFinite { unknown: "the output".into(), device: Some(format!("the sensitivity to {device}")) });
            }
            each(f, &asked, &out);
            Ok(())
        };
        if sweep.is_none() {
            let mut s = at_rest(&mut self.core, &self.x, self.dc.laws.as_ref(), &self.kept)?;
            x.iter_mut().zip(&self.x).for_each(|(x, v)| *x = C64::from(*v));
            s.reached_by(&sum, &mut y, &mut self.core.stats);
            s.share(&mut y);
            all_finite(&self.core.eq, &y)?;
            return give(0.0, None, &x, &y, s.common());
        }
        let (mut re, mut im) = (vec![0.0; n], vec![0.0; n]);
        self.core.drive.dc(&mut re);
        let mut s = SmallSignal::new(&mut self.core, &self.x, &re, self.dc.laws.as_ref());
        self.core.drive.ac(&mut re, &mut im);
        for f in list {
            self.core.cancel.check()?;
            s.set_frequency(&self.core.eq, f)?;
            s.respond(&self.core.eq, &re, &im, &mut x, &mut self.core.stats)?;
            s.reached_by(&sum, &mut y, &mut self.core.stats);
            s.share(&mut y);
            all_finite(&self.core.eq, &y)?;
            give(f, Some(std::f64::consts::TAU * f), &x, &y, s.common())?;
        }
        Ok(())
    }
}
