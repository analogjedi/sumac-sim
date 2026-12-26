/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A model can load a library that tells the processor to round in another way. The analog
//! side then says so instead of computing other numbers than everywhere else.

#![cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]

mod common;
#[path = "../../sumac-num/tests/common/register.rs"]
mod register;

use common::*;
use sumac_circuit::GROUND;
use sumac_cosim::{Cosim, D2a, Error, Model, Native, Pins, Port, Setup, Tick};
use register::{Changed, CHANGES};
use std::cell::RefCell;
use std::rc::Rc;

const NS: Tick = 1_000_000;

/// Its output rises after 5 ns, and then it rounds in another way.
#[derive(Clone)]
struct Careless {
    change: u64,
    /// Kept here, so that the test can take it back.
    changed: Rc<RefCell<Option<Changed>>>,
}

impl Model for Careless {
    fn ports(&self) -> Vec<Port> {
        vec![Port::output("q", 1)]
    }
    fn act(&mut self, pins: &mut Pins) {
        if pins.first() {
            return pins.wake_at(5 * NS);
        }
        pins.set(0, true);
        *self.changed.borrow_mut() = Some(Changed::by(self.change));
    }
}

fn filter(model: Careless) -> Result<Cosim, Error> {
    let mut c = exact("a filter");
    let (a, b) = (c.node("a"), c.node("b"));
    resistor(&mut c, "r1", a, b, 1e3);
    capacitor(&mut c, "c1", b, GROUND, 1e-12);
    let mut s = Setup::new(c);
    let e = s.engine("careless", Native::new(model))?;
    s.output(e, "q", D2a::volts(a, 0.0, 1.0))?;
    build(s)
}

#[test]
fn a_model_that_changes_the_rounding_is_found_out() {
    for &change in CHANGES {
        let changed = Rc::new(RefCell::new(None));
        let mut sim = filter(Careless { change, changed: changed.clone() }).unwrap();
        let mut last = 0.0;
        let answer = sim.run(&spec(1e-9, 20e-9), |t, _| last = t);
        assert!(changed.borrow_mut().take().is_some(), "the model has not run");
        assert!(matches!(answer, Err(Error::Rounding(_))), "{change:#x}: {answer:?}");
        assert!(last < 5.1e-9, "went on to {last:e} s");
    }
    let quiet = Careless { change: 0, changed: Rc::default() };
    filter(quiet).unwrap().run(&spec(1e-9, 20e-9), |_, _| ()).unwrap();
}

#[test]
fn nothing_is_set_up_with_another_rounding() {
    let model = Careless { change: 0, changed: Rc::default() };
    let other = Changed::by(CHANGES[0]);
    let answer = filter(model);
    drop(other);
    assert!(matches!(answer.err(), Some(Error::Rounding(_))));
}
