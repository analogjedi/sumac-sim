# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Six VBIC transistors of our own, for kit.py: tests/kit/vbic/cards.inc says what each is for.

They hang on voltage sources in all regions of operation: forward, saturated, reverse, with a collector full of
carriers, with an avalanche and with a base-emitter junction in breakdown.  tests/vbic has the model in whole circuits.
"""
import re
from pathlib import Path

from describe import Device, Kit, Setup

LIBRARY = Path(__file__).resolve().parent / "vbic/cards.inc"
# The resistances of a card, with those that a card without them has in ngspice and in Sumac; 0 is none.
RESISTANCES = {"rcx": 0, "rci": 0.1, "rbx": 0, "rbi": 0.1, "re": 0, "rs": 0, "rbp": 0.1}


def setup(sign, highest=6, **more):
    """Collector, base, emitter and substrate."""
    s = lambda *v: [sign * x if x else 0.0 for x in v]
    sweep = lambda rail, a, b, step: (rail, sign * a, sign * b, sign * step)
    return Setup(
        "bipolar", s(2, 0.8, 0, 0),
        [sweep(1, 0.2, 1.0, 0.05) + sweep(0, 0.1, 3.1, 1.5),
         sweep(0, 0, highest, 0.5) + sweep(1, 0.6, 0.9, 0.1),
         # The emitter falls and rises, and the substrate with it against the base.
         sweep(2, -0.1, 3, 0.31), sweep(3, 0.3, -3, -0.33),
         # The transistor the other way round, and the base-emitter junction backwards.
         sweep(1, -3, 0.6, 0.6) + sweep(0, 0, 1, 1), sweep(2, 0, 5, 0.25) + sweep(0, 2, 3, 1)],
        [s(2, 0.8, 0, 0), s(0.1, 0.8, 0, -0.5), s(3, 0, 0, 0), s(highest - 1, 0.75, 0, 0), s(1, 0.95, 0, -1)], **more)


def quiet(sign):
    """The noise of the collector and of the base, forward, at a small and at a large current."""
    return [([sign * 3, sign * v, 0, 0], [0, 1], 1) for v in (0.6, 0.72)]


def drive(sign):
    return [(sign * 1.6, sign * 1.4, 90), (sign * 0.45, sign * 0.45, -90), None, (sign * -0.5, sign * 0.4, 30)]


class Description(Kit):
    title = "the file with our own VBIC cards"
    variable = "SUMAC_VBIC_CARDS"
    standard = (LIBRARY,)
    table = "vbic.md"
    main_corner = "cards"
    corners, temps = ("cards",), (-40.0, 27.0, 125.0)
    parts = ("currents", "slopes", "noise", "thermal", "charge")
    start = "set num_threads=1\noption noinit\n"
    # ngspice does not multiply its gmin with the size of a transistor, and it has one more inside the collector.
    options = {part: "reltol=1e-9 abstol=1e-15 vntol=1e-11 gmin=1e-18" for part in ("currents", "slopes", "noise")} | {
        "charge": "reltol=1e-5 abstol=1e-13 vntol=1e-8 gmin=1e-18", "thermal": "reltol=1e-9 abstol=1e-15 vntol=1e-11 gmin=0"}
    settled = 1e-15             # `abstol`
    charge_limit = 1e-3
    ac_limit = {"bipolar": 1e-6}
    noise_limit = {"bipolar": 1e-3}
    thermal_limit = {"bipolar": (1e-5, 1e-5)}
    no_noise = {name: why for names, why in (
        (("full", "full_pnp", "sub"), "ngspice leaves out rs, the parasitic transistor and the outer part of the base"),
        (("full", "full_pnp", "bd"), "with a resistance of the emitter ngspice adds the noise of rbp there"),
    ) for name in names}
    setups = {
        "npn": setup(1, noise=quiet(1)),
        "pnp": setup(-1),
        "npn, charge": setup(1, noise=quiet(1), drive=drive(1)),
        "breakdown": setup(1, 4, drive=drive(1)),
        "rest": Setup("bipolar", [], [], [], rest=[[0, 0, 0, 0]]),
        "charge": Setup("bipolar", [], [], [], drive=drive(1)),
        "charge, pnp": Setup("bipolar", [], [], [], drive=drive(-1)),
    }

    def devices(self):
        def device(name, setup, call):
            variants = ("", " size=4 m=3", " dtemp=25")[:2 if "dtemp" in call else 3]
            lines = [f"x{{n}} {call}{more}" for more in variants]
            return Device(name, setup, lines, ["c", "b", "e", "s"])
        out = [device(name, setup, name) for name, setup in (
            ("full", "npn"), ("full_pnp", "pnp"), ("plain", "npn, charge"), ("qs", "npn"), ("sub", "npn, charge"),
            ("bd", "breakdown"))]
        # The thermal noise of those in which the slopes at 0 V are those of a network in equilibrium: the ideality
        # factors of the transport currents, isrr and wsp are 1, and no carriers flood the collector.  They are 200 K
        # warmer, because at room temperature less than a digit is left of what conducts there.
        out += [device(f"{name}, at rest", "rest", f"{name} dtemp=200") for name in ("plain", "bd")]
        # What ngspice has wrong in a transient analysis, the charge qco of the collector, is left out there.
        return out + [device(f"{name}, qco=0", setup, f"{name} charge=0") for name, setup in (
            ("full", "charge"), ("full_pnp", "charge, pnp"), ("qs", "charge"))]

    def conductance(self, device, copy):
        """That of the smallest resistance in the transistor.  What flows through it is the difference of two voltages of
        some volts, and where a card leaves `rci` at 0.1 ohm, the last digit of 5 V is 1.1e-13 A with size=4 m=3.  By so
        much ngspice's four currents of one transistor miss a sum of 0, and other processors and another order of the
        elements give it other digits there."""
        _, name, *more = device.lines[copy].split()
        card = re.search(rf"(?ms)^\.subckt {name} .*?^\.ends", self.path.read_text())[0]
        given = {r: float(v) for r, v in re.findall(r"\b(r\w+)=([\d.]+)", card) if r in RESISTANCES}
        sizes = [float(m.partition("=")[2]) for m in more if m.startswith("size=")]
        return max(1 / r for r in (RESISTANCES | given).values() if r) * (sizes or [1])[0]

    def models(self, corner, devices):
        return [f'.lib "{self.path}" {corner}']
