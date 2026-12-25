# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Regulate the output of an LC filter with a digital controller in Python.

The switch node of a buck converter is modelled as a source that the program
drives: once per switching period the controller reads the committed output
voltage and chooses the next duty cycle. Digital-to-analog edges are ramps.
"""

import os
import sys

# Use the package beside this folder.
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

import sumac  # noqa: E402

VIN, TARGET, PERIOD, EDGE = 3.3, 1.2, 1e-6, 5e-9


def converter():
    c = sumac.Circuit("buck output stage")
    c.V("vsw", "sw", "0", dc=0.0)
    c.L("l1", "sw", "mid", 4.7e-6)
    c.R("rl", "mid", "out", 0.05)
    c.C("c1", "out", "0", 22e-6)
    c.R("rload", "out", "0", 2.4)
    return c


def run(cycles=600, report=print):
    sim = converter().simulation()
    sim.control("vsw", 0.0)
    sim.start(step=PERIOD / 20, stop=cycles * PERIOD)
    out, inductor = sim.index("out"), sim.index("i(l1)")
    integral = TARGET / VIN
    for k in range(cycles):
        t = k * PERIOD
        v = sim[out]
        error = TARGET - v
        integral = min(max(integral + 0.002 * error, 0.0), 1.0)
        # The current term damps the resonance of the filter.
        duty = integral + 0.1 * error - 0.08 * (sim[inductor] - v / 2.4)
        duty = min(max(duty, 0.02), 0.95)
        sim.set("vsw", VIN, ramp=EDGE)
        sim.advance(t + duty * PERIOD)
        sim.set("vsw", 0.0, ramp=EDGE)
        sim.advance(t + PERIOD)
        if k % 100 == 99:
            report(f"t = {sim.time * 1e6:6.1f} us   v(out) = {sim[out]:.4f} V   duty = {duty:.3f}")
    return sim[out], sim.counts


if __name__ == "__main__":
    voltage, work = run()
    print(f"final output {voltage:.4f} V (target {TARGET} V), {work['accepted']} time steps")
