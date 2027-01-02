# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""The bipolar transistors of IHP's open 130 nm kit SG13G2, for kit.py: npn13G2, npn13G2l and npn13G2v and their forms
with a fifth terminal for the temperature, all VBIC cards of level 9.

Three files of the kit are enough, from ihp-sg13g2/libs.tech/ngspice/models: cornerHBT.lib, sg13g2_hbt_mod.lib and
sg13g2_hbt_stat.lib.  The MOSFETs of the kit use a model that Sumac does not have, and nothing here is about them.

With selft=0 the transistors have the temperature of the circuit and are compared at three temperatures.  With
selft=1, which the kit takes for granted, they heat themselves, and ngspice agrees with itself only at the 27 C at
which the cards were made: it applies the temperature laws twice, first to the temperature of the circuit and then
from there.  So the part `heat` holds the transistors that heat themselves against cold ones that are as warm, at
all three temperatures and without ngspice.

A transistor with selft=0 gets no voltage at its fifth terminal: here 1 W/K leads from there to ground, in ngspice
nothing does, and in neither does the transistor see it.
"""
import re

from describe import Device, Kit, Setup

NAMES = ("npn13G2", "npn13G2l", "npn13G2v")
WARM = ", warm"


def setup(terminals):
    """Collector, base, emitter, substrate and, where there is a fifth, the rise of the temperature in kelvins: a source
    there holds it.  The collector stands less than 1.6 V."""
    def v(c, b, e=0, s=0, rise=0):
        return [c, b, e, s, rise][:terminals]
    sweeps = [(1, 0.3, 0.9, 0.05, 0, 0.1, 1.3, 0.6), (0, 0, 1.6, 0.1, 1, 0.7, 0.9, 0.1),
              (2, -0.1, 1, 0.11), (3, 0.3, -1.5, -0.2), (1, -1, 0.6, 0.4, 0, 0, 0.6, 0.6)]
    sweeps += [(4, 0, 30, 5, 1, 0.75, 0.85, 0.1)] if terminals == 5 else []
    # The base never stands above the collector: ngspice has the charge qco of the collector wrong in a transient.
    return Setup("bipolar", v(1.2, 0.8), sweeps,
                 [v(1.2, 0.8), v(0.15, 0.8, s=-0.3), v(1.2, 0), v(1.2, 0.88, rise=10)],
                 drive=[(1.2, 0.3, 90), (0.45, 0.42, -90), None, (-0.3, 0.2, 30)])


class Description(Kit):
    title = "IHP's file cornerHBT.lib"
    variable = "SUMAC_IHP_HBT"
    standard = ("deps/ihp-sg13g2-models", "deps/ihp-sg13g2")  # The second is where tools/first-run --kit ihp puts it.
    table = "ihp_hbt.md"
    main_corner = "hbt_typ"
    corners, temps = ("hbt_typ",), (-40.0, 27.0, 125.0)
    parts = ("currents", "slopes", "charge", "heat")
    # ngspice has one gmin more inside the collector.
    options = {part: "reltol=1e-9 abstol=1e-15 vntol=1e-11 gmin=1e-18" for part in ("currents", "slopes")} | {
        "charge": "reltol=1e-5 abstol=1e-13 vntol=1e-8 gmin=1e-18"}
    settled = 3e-14
    # For the heat, which is the current of the fifth terminal: ngspice computes that of the parasitic transistor at
    # the wrong end of rs.  Without that point the limit of kit.py would do.
    dc_limit = 1e-5
    charge_limit = 1e-4
    ac_limit = {"bipolar": 1e-6}
    # Transistors that heat themselves never share a run with others: in ngspice one with selft=0 takes over the rise
    # of whichever transistor was computed before it.
    setups = {"cold": setup(4), "4 terminals, warm": setup(4), "5 terminals, warm": setup(5),
              "heat": Setup("bipolar", [], [], [], warm=[[1.2, 0.85, 0, 0], [0.2, 0.8, 0, 0], [1.5, 0.75, 0, -0.5]])}

    @classmethod
    def find(cls, path):
        """The folder with the three files."""
        for place in (path, path / "ihp-sg13g2/libs.tech/ngspice/models", path / "libs.tech/ngspice/models"):
            if (place / "cornerHBT.lib").exists():
                return place
        return None

    def devices(self):
        out = []
        for name in NAMES:
            longer = "" if name == "npn13G2" else " El=2.5"
            sizes = ["Nx=1", f"Nx=4{longer}"]
            for end, terminals in (("", ["c", "b", "e", "bn"]), ("_5t", ["c", "b", "e", "bn", "t"])):
                ground = "0 " if end else ""
                lines = [f"x{{n}} {ground}{name}{end} selft=0 {size}" for size in (*sizes, "Nx=2 dtemp=20")]
                out.append(Device(name + end, "cold", lines, terminals[:4]))
                # No dtemp here: the temperature laws would be applied twice.
                lines = [f"x{{n}} {name}{end} selft=1 {size}" for size in sizes]
                out.append(Device(name + end + WARM, f"{len(terminals)} terminals, warm", lines, terminals))
            lines = [f"x{{n}} {name}_5t selft=1 {size}" for size in (*sizes, "Nx=2 dtemp=20")]
            out.append(Device(name + "_5t, heat", "heat", lines, terminals))
        return out

    def tested(self, device, corner, temp):
        return temp == self.main_temp or not device.name.endswith(WARM)

    def as_warm(self, line, rise):
        given = re.search(r" dtemp=(\S+)", line)
        line = line.replace(given[0], "") if given else line
        return f"{line.replace('selft=1', 'selft=0')} dtemp={rise + (float(given[1]) if given else 0):.15g}"

    def models(self, corner, devices):
        return [f'.lib "{self.path / "cornerHBT.lib"}" {corner}']

    def beyond_reference(self, device, copy, analysis, at):
        """In the small signals of ngspice the heat has the wrong sign (vbicacld.c).  The part `slopes` holds ours against
        the slopes of its DC curves."""
        return analysis == "ac" and device.name.endswith(WARM)
