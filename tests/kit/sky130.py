# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""The SkyWater 130 kit, for kit.py: the open_pdks build of it, file sky130.lib.spice.

The devices are found by reading the library: each subcircuit and each diode, resistor and capacitor model it defines.
A transistor is built once at the centre of every size bin its model cards cover, and with several fingers, given
diffusions and a multiplier.
"""
import re

from describe import WIRES, Device, Kit, Setup, mosfet_setup, read_library

PREFIX = "sky130_fd_pr__"

SETUPS = {}
for _name, _vd, _vg in (("01v8", 1.8, 1.8), ("03v3", 3.3, 3.3), ("05v0", 5, 5), ("16v0", 16, 5), ("20v0", 20, 5)):
    SETUPS["n" + _name] = mosfet_setup(1, _vd, _vg)
    SETUPS["p" + _name] = mosfet_setup(-1, _vd, _vg)
SETUPS["npn"] = Setup("bipolar", [2, 0.7, 0, 0],
                      [(1, 0.2, 0.9, 0.05, 0, 0.1, 3.1, 1.5), (0, 0, 5, 0.5, 1, 0.6, 0.8, 0.1),
                       (2, -0.1, 3, 0.31), (1, -3, 0.6, 0.6, 0, 0, 1, 1)],
                      [[2, 0.7, 0, 0], [0.1, 0.8, 0, 0], [3, 0, 0, 0]],
                      noise=[([2, 0.7, 0, 0], [0, 1], 1), ([0.1, 0.8, 0, 0], [0, 1], 1)],
                      drive=[(1.6, 1.4, 90), (0.4, 0.4, -90), None, None])
SETUPS["pnp"] = Setup("bipolar", [-2, -0.7, 0, 0],
                      [(1, -0.2, -0.9, -0.05, 0, -0.1, -3.1, -1.5),
                       (0, 0, -5, -0.5, 1, -0.6, -0.8, -0.1), (2, 0.1, -3, -0.31),
                       (1, 3, -0.6, -0.6, 0, 0, -1, -1)],
                      [[-2, -0.7, 0, 0], [-0.1, -0.8, 0, 0], [-3, 0, 0, 0]],
                      noise=[([-2, -0.7, 0, 0], [0, 1], 1), ([-0.1, -0.8, 0, 0], [0, 1], 1)],
                      drive=[(-1.6, -1.4, 90), (-0.4, -0.4, -90), None, None])
# Cathode, anode for the kit's `N P`, which are the diode's anode and cathode.
SETUPS["diode"] = Setup("diode", [-1, 0], [(0, -15, 1, 0.5), (0, 0.3, 0.9, 0.05)], [[-3, 0], [0, 0], [0.6, 0]],
                        noise=[([0.6, 0], [0], 0), ([-3, 0], [0], 0)], drive=[(-1.5, 1.5, -90), None])
SETUPS["resistor"] = Setup("resistor", [1, 0, 0], [(0, -2, 5, 0.5, 2, -1, 0, 1), (1, 0, 3, 1)], [[1, 0, 0]],
                           noise=[([1, 0, 0], [0], 0)], drive=[(1, 1, -90), None, None], rest=[[0, 0, 0]])
SETUPS["capacitor"] = Setup("capacitor", [1, 0, 0, 0], [(0, -2, 2, 1)],
                            [[-2, 0, 0, 0], [-0.4, 0, 0, 0], [0, 0, 0, 0], [0.4, 0, 0, 0], [2, 0, 0, 0]],
                            drive=[(0, 2, -90), None, None, None])
DIODES = [(1, 4), (100, 40), (10, 0), (0.2025, 1.8)]    # area and perimeter


def mosfet_class(name, kinds):
    for key, volts in (("20v0", "20v0"), ("16v0", "16v0"), ("d10v5", "05v0"), ("05v0", "05v0"), ("nhv", "05v0"),
                       ("flash", "05v0"), ("03v3", "03v3")):
        if key in name:
            break
    else:
        volts = "01v8"
    polarity = "p" if "pmos" in kinds or ("pfet" in name and not kinds) else "n"
    return polarity + volts


def conductance(d, subckts):
    return max([d.conductance] + [conductance(subckts[c], subckts) for c in d.calls])


def sized(d, subckts):
    """The bins of a device, its own or those of the one it wraps."""
    if d.bins:
        return d.bins, d.kinds
    for c in d.calls:
        bins, kinds = sized(subckts[c], subckts)
        if bins:
            return bins, kinds
    return [], d.kinds


class Description(Kit):
    title = "the SkyWater 130 kit"
    variable = "SUMAC_SKY130"
    standard = ("deps/open_pdks-sky130A/sky130A/libs.tech/ngspice/sky130.lib.spice",)
    prefix = PREFIX
    table = "kit.md"
    parts = ("currents", "noise", "thermal")
    main_corner, main_temp = "tt", 27.0
    corners, temps = ("tt", "ss", "ff", "sf", "fs"), (-40.0, 27.0, 125.0)
    # The start file that open_pdks ships for ngspice, on one thread and without
    # `option klu`: with it, and 0.001 ohm between body nodes, voltages become NaN.
    start = "set ngbehavior=hsa\nset skywaterpdk\nset ng_nomodcheck\nset num_threads=1\noption noinit\n"
    # The kit runs ngspice with `set ng_nomodcheck`.  The card of this device has a
    # negative `prwg` and `rdswmin`, with which the current then is no function of the
    # voltage any more.  With the check ngspice uses 0 instead, as Sumac does.
    with_model_check = {PREFIX + "nfet_20v0_reverse_iso"}
    setups = SETUPS
    # ngspice's slopes are not always those of its own DC curves.  kit.md says why.
    ac_limit = {"MOSFET": 0.03, "bipolar": 0.15, "diode": 1e-6, "resistor": 0.15, "capacitor": 1e-6}
    # The noise of these transistors cannot be judged by ngspice: with tnoimod=1 and a card of version 4.5, as all but
    # one have, it leaves out what the manual moves to the source, and has no number where that is more than all.
    # kit.md has the details.
    noise_limit = {"bipolar": 0.03, "diode": 1e-6, "resistor": 1e-6}
    no_noise = {PREFIX + "model__parasitic__res_po": "it consists of capacitors"}
    # The manual's formula for tnoimod=1 has Ids/Vdseff where the slope of the current should be.  Without voltage the
    # two differ by the factor Vdsat/(Vdsat + delta).  The cards have `delta` from 0.01 V to 0.097 V, and with that
    # value and Vdsat = 0.43 V, at -40 C, it is 0.86.  Nothing makes the noise larger.
    thermal_limit = {"resistor": (1e-6, 1e-6), "MOSFET": (0.15, 1e-3)}
    no_thermal = {PREFIX + "special_" + name: "a card of BSIM3, which has another formula" for name in
                  ("nfet_pass", "nfet_latch", "pfet_pass", "pfet_latch", "nfet_pass_flash")}
    # What ngspice itself cannot run.
    no_reference = {
        PREFIX + "special_pfet_pass": "the kit writes the name of the subcircuit after the parameters",
    }

    def tested(self, device, corner, temp):
        # The other corners change the 1.8 V and 5 V transistors.
        return corner == self.main_corner or (temp == self.main_temp and device.setup[1:] in ("01v8", "05v0"))

    def models(self, corner, devices):
        return [f'.lib "{self.path}" {corner}']

    def settles(self, device):
        # In the 20 V transistors, with their resistor that depends on voltages, ngspice stops further away.
        return 1e-12 if device.setup[1:] == "20v0" else self.settled

    def beyond_reference(self, device, copy, analysis, at):
        """In breakdown ngspice leaves out the current of the sidewall: it takes
        the voltage from a variable that is only set when the sidewall has a
        resistance of its own (dioload.c, `vdsw`).  The diode without perimeter
        covers that region.

        The noise of a bipolar in saturation passes through the slope of its base
        resistance, which is missing in ngspice's AC analysis, see gf180.py."""
        if analysis == "noise":
            return device.setup in ("npn", "pnp") and at == 1
        return device.setup == "diode" and analysis == 2 and at < -10 and not device.lines[copy].endswith("=0")

    def devices(self):
        subckts, models = read_library(self.path, self.main_corner)
        out = []
        for d in subckts.values():
            call = "x{n} " + d.name
            ports, has = d.ports, d.defaults
            if ports[:3] in (["d", "g", "s"],) or "nfet" in d.name or "pfet" in d.name:
                bins, kinds = sized(d, subckts)
                lines = []
                if "w" in has and "l" in has and bins:
                    for lo_l, hi_l, lo_w, hi_w in bins:
                        l, w = (lo_l * hi_l) ** 0.5 * 1e6, (lo_w * hi_w) ** 0.5 * 1e6
                        lines.append(f"{call} w={w:.6g} l={l:.6g}")
                    first = lines[-1]
                    l, w = (float(v) for v in re.search(r"w=(\S+) l=(\S+)", first).groups()[::-1])
                    if "nrd" in has:
                        diffusion = (f"ad={0.29 * w:.5g} as={0.31 * w:.5g} pd={2 * w + .58:.5g} "
                                     f"ps={2 * w + .62:.5g} nrd=0.2 nrs=0.3")
                        lines.append(f"{first} {diffusion} m=3")
                        if "sa" in has:
                            lines.append(f"{first} {diffusion} sa=0.28 sb=0.4 sd=0.2")
                    if "nf" in has and d.passes_w:
                        lines.append(f"{call} w={4 * w:.6g} l={l:.6g} nf=4")
                else:
                    lines = [call, call + " m=2"]
                out.append(Device(d.name, mosfet_class(d.name, kinds), lines, ports, conductance(d, subckts)))
            elif "npn" in d.name or "pnp" in d.name:
                out.append(Device(d.name, "npn" if "npn" in d.name else "pnp", [call, call + " m=2"], ports))
            elif "diode" in d.name:
                size = ("a", "p") if "a" in has else ("area", "perim")
                lines = [f"{call} {size[0]}={a} {size[1]}={p}" for a, p in DIODES]
                out.append(Device(d.name, "diode", lines, ports))
            elif "__res_" in d.name or d.name == "short":
                if "w" in has and "l" in has:
                    lines = [f"{call} w={w} l={l}" for w, l in ((0.35, 1), (1, 10), (5.73, 2))]
                    lines += [f"{call} w=1 l=5 m=2"]
                elif "l" in has:
                    lines = [f"{call} l={l}" for l in (1, 5, 50)] + [call + " l=5 m=2"]
                else:
                    lines = [call, call + " m=2"]
                out.append(Device(d.name, "resistor", lines, ports))
            elif "__cap_" in d.name:
                if "w" in has and "l" in has:
                    lines = [f"{call} w={w} l={l}" for w, l in ((5, 0.5), (2, 2), (10, 5))] + [f"{call} w=5 l=5 m=2"]
                else:
                    lines = [call, call + " m=2"]
                out.append(Device(d.name, "capacitor", lines, ports, WIRES))
            else:
                out.append(Device(d.name, None, [], ports, note="no rule to connect it"))
        for d in models.values():
            kind = next(iter(d.kinds))
            two = ["1", "2"]
            if kind == "d":
                lines = [f"d{{n}} {d.name} area={a} pj={p}" for a, p in DIODES]
                out.append(Device("model " + d.name, "diode", lines, two))
            elif kind == "r":
                lines = [f"r{{n}} {d.name} w={w} l={l}" for w, l in ((0.35, 1), (1, 10), (5, 2))]
                out.append(Device("model " + d.name, "resistor", lines, two))
            elif kind == "c":
                lines = [f"c{{n}} {d.name} w={w} l={l}" for w, l in ((1, 1), (2, 10), (30, 5))]
                out.append(Device("model " + d.name, "capacitor", lines, two))
            else:
                out.append(Device("model " + d.name, None, [], two, note=f"no rule for a model of type {kind}"))
        return out
