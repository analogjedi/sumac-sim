# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Sweep a load resistor and temperature, and find the frequency response.

A netlist would be read with sumac.load("deck.cir", params={...}); here the
circuit is built in code so that the example runs on its own.
"""

import os
import sys

# Use the package beside this folder.
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

import sumac  # noqa: E402


def divider(load, temp):
    c = sumac.Circuit("loaded divider")
    c.V("vin", "in", "0", dc=1.8, ac=1.0)
    c.R("r1", "in", "out", 10e3, tc1=1e-3)
    c.R("r2", "out", "0", 10e3)
    c.R("rload", "out", "0", load)
    c.C("cload", "out", "0", 1e-12)
    c.temp(temp)
    c.op()
    c.ac("dec", 20, 1e3, 1e9)
    return c


def bandwidth(plot):
    """First frequency at which the gain is 3 dB below the lowest frequency's."""
    out, frequency = plot["out"], plot.scale
    limit = abs(out[0]) / 2**0.5
    for k in range(len(out)):
        if abs(out[k]) < limit:
            return frequency[k]
    return float("nan")


print(f"{'load':>10} {'temp':>6} {'v(out)':>9} {'i(vin)':>12} {'f(-3dB)':>12}")
for load in (10e3, 100e3, 1e6):
    for temp in (-40.0, 27.0, 125.0):
        result = divider(load, temp).run()
        op = result["op"]
        print(
            f"{load:10.0f} {temp:6.0f} {op['out'][0]:9.5f} {op['i(vin)'][0]:12.4e} "
            f"{bandwidth(result['ac']):12.4e}"
        )
