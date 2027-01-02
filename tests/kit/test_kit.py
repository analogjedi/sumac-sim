# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Tests of the kit comparison itself, with a made-up kit and made-up results.  They need neither a simulator nor a kit.

    python3 -m unittest discover -s tests/kit
"""
import argparse
import cmath
import contextlib
import importlib
import io
import math
import os
import re
import stat
import sys
import tempfile
import unittest
from array import array
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "referee")]
import describe  # noqa: E402
import kit as K  # noqa: E402
import rawfile  # noqa: E402

# The shape of the files of GF180MCU, with nothing in them.
MAIN = """
.lib typical
.subckt nfet_03v3 d g s b w=1u l=1u nf=1 m=1 ad=0 as=0 pd=0 ps=0
m0 d g s b nfet_03v3 w=w l=l nf=nf m=m
.ends
.subckt nfet_03v3_dss d g s b w=1u l=1u nf=1 m=1
m0 d g s b nfet_03v3 w=w l=l nf=nf m=m
.ends
.model nfet_03v3.0 nmos level=14 version=4.5 lmin=2.8e-7 lmax=1.001e-5 wmin=2.2e-7 wmax=1.0001e-4
.endl typical
.lib bjt_typical
.subckt npn_10p00x10p00 c b e s m=1
q0 c b e s inside
.model inside npn is=1e-18
.ends
.endl
.lib diode_typical
.model diode_nd2ps_03v3 d level=3 is=1e-7 bv=9
.endl
.lib res_typical
.subckt nplus_u 1 2 3 r_width=1u r_length=1u m=1
r1 1 2 r=1
.ends
.subckt ppolyf_u 1 2 3 r_width=1u r_length=1u m=1
r1 1 2 r=1
.ends
.endl
.lib moscap_typical
.subckt cap_nmos_03v3 1 2 c_width=1u c_length=1u
c1 1 2 1p
.ends
.endl
.lib mimcap_typical
.endl
.lib cap_mim
.endl
"""
DEVICES = ["nfet_03v3", "nfet_03v3_dss", "npn_10p00x10p00", "diode_nd2ps_03v3", "nplus_u", "ppolyf_u", "cap_nmos_03v3"]
# And three devices in the shape of the SkyWater 130 kit.
SKYWATER = """
.lib tt
.subckt sky130_fd_pr__nfet_01v8 d g s b w=1 l=1 nf=1 m=1
m0 d g s b inside w=w l=l nf=nf m=m
.model inside.0 nmos level=54 lmin=1.45e-7 lmax=1.55e-7 wmin=0.9e-6 wmax=1.1e-6
.ends
.subckt sky130_fd_pr__special_nfet_pass d g s b w=1 l=1 nf=1 m=1
m0 d g s b inside w=w l=l nf=nf m=m
.model inside.0 nmos level=49 lmin=1.45e-7 lmax=1.55e-7 wmin=0.13e-6 wmax=0.15e-6
.ends
.subckt sky130_fd_pr__npn_05v5_w1p00l1p00 c b e s m=1
q0 c b e s inside
.model inside npn is=1e-18
.ends
.endl tt
"""


def made_up_kit(folder, main=MAIN, end=".spice"):
    folder.mkdir(parents=True, exist_ok=True)
    for name, text in (("design", ".param none=0\n"), ("sm141064", main), ("smbb000149", ".lib typical\n.endl\n")):
        (folder / (name + end)).write_text(text)
    return folder


def answers(kit, group, part, sim, wrong=None):
    """What a program could have answered: every device is a network of conductances and capacitances, with its own
    numbers.  `wrong` changes a number: it gets the name of the meter, the analysis, the point and the number."""
    setup = kit.setups[group[0][1].setup]
    volts = lambda rails, t: rails[t] if t < len(rails) else 0.0
    push = [cmath.rect(size, math.radians(phase)) for size, phase in K.DRIVE]
    # Behind the two ends of a resistor is only the junction to the well, which carries little.
    little = lambda t: 1e-4 if part == "thermal" and t > 1 else 1
    conductance = lambda copy, t, k: (1 + copy + 3 * t + 2 * k) * 1e-5 * (1 if t == k else -1) * little(t)
    capacitance = lambda copy, t, k: (2 + copy + t + 5 * k) * 1e-14 * (1 if t == k else -1)

    def current(copy, t, device, at):
        """`at` gives the voltage of a terminal, or its phasor with a frequency."""
        voltage, omega = at
        # A capacitor carries nothing at DC.
        g = 0 if setup.kind == "capacitor" else 1
        return sum((g * conductance(copy, t, k) + (1j * omega * capacitance(copy, t, k) if omega else 0)) * voltage(k)
                   for k in range(len(device.terminals)))

    def plot(k, title, axis, points, meters):
        columns = []
        for name, copy, t, device, bias in meters:
            values = [current(copy, t, device, p(bias)) for p in points]
            columns.append([wrong(name, k, i, v) if wrong else v for i, v in enumerate(values)])
        return rawfile.Plot(title, ["axis"] + [f"i({m[0]})" for m in meters], [axis] + columns)

    every = [(K.meter(n, c, t), c, t, d, None) for n, d in group for c in range(len(d.lines))
             for t in range(len(d.terminals))]
    probes = lambda names: [(K.meter(n, c, t, name), c, t, d, bias) for n, d in group for c in d.probes()
                            for name, bias in names for t in range(len(d.terminals))]
    if part == "noise":
        out = []
        for number, device, copy, bias, t in K.listeners(kit, group):
            values = [1e-12 * (1 + copy + t + 10 / f) for f in (1.0, 1e9)]
            name = K.meter(number, copy, t, bias)
            out.append(rawfile.Plot("noise", ["frequency", "onoise_spectrum"], [
                [1.0, 1e9], [wrong(name, 0, i, v) if wrong else v for i, v in enumerate(values)]]))
        return out
    if part == "thermal":
        (number, device), = group
        resting = K.resting(kit, device)
        out = [plot(0, "ac", [1.0, 1e9], [lambda _, f=f: (lambda t: 1.0 if t == 0 else 0.0, 2 * math.pi * f)
                                          for f in (1.0, 1e9)],
                    [(K.meter(number, c, t, b), c, t, device, None) for c, b in resting
                     for t in range(len(device.terminals))])]
        for copy, b in resting:
            # As in the kit: only a resistor with a model knows that it is warmer than the others.
            warmer = 20 if "dtemp=20" in device.lines[copy] and device.name in kit.no_noise else 0
            value = math.sqrt(4 * K.BOLTZMANN * (298.15 + warmer) * conductance(copy, 0, 0))
            name = K.meter(number, copy, 0, b)
            out.append(rawfile.Plot("noise", ["frequency", "onoise_spectrum"], [
                [1.0, 1e9], [wrong(name, 1, i, value) if wrong else value for i in (0, 1)]]))
        return out
    if part == "charge":
        times = [setup.period * i / 400 for i in range(401)]

        def wave(t, time):
            offset, size, phase = t < len(setup.drive) and setup.drive[t] or (0, 0, 0)
            return offset + size * math.sin(2 * math.pi * time / setup.period + math.radians(phase))

        points = [lambda _, time=time: (lambda k: wave(k, time), 0) for time in times]
        return [plot(0, "tran", times, points, [m for m in every if m[1] in m[3].probes()])]
    if part == "slopes":
        if sim == "sumac":
            slowly = [lambda bias: (lambda k: push[k], 2 * math.pi * K.SLOWLY)]
            return [plot(0, "ac", [K.SLOWLY], slowly, probes([(b, b) for b in range(len(setup.biases))]))]
        moved = [(name, (b, turn)) for b in range(len(setup.biases)) for name, turn in K.around(b)]
        step = lambda at: (lambda k: volts(setup.biases[at[0]], k) + K.STEP * (at[1] * push[k]).real, 0)
        return [plot(0, "op", [0.0], [step], probes(moved))]
    out = []
    for k, run in enumerate(K.deck(kit, group, "typical", 25.0, part, sim)[1]):
        kind, *words = run.split()
        if kind == "ac":
            tones = [1e5, 1e6, 1e7]
            points = [lambda _, f=f: (lambda t: push[t], 2 * math.pi * f) for f in tones]
            out.append(plot(k, "ac", tones, points, probes([(b, b) for b in range(len(setup.biases))])))
            continue
        states = [dict(enumerate(setup.rails))]
        axis = [0.0]
        for s in range(0, len(words), 4):       # the first source is the inner loop
            rail, (start, stop, step) = int(words[s][5:]), map(float, words[s + 1:s + 4])
            values = [start + i * step for i in range(K.points(words[s:s + 4]))]
            axis = values if s == 0 else axis * len(values)
            states = [state | {rail: v} for state in states for v in values] if s == 0 else \
                     [state | {rail: v} for v in values for state in states]
        out.append(plot(k, kind, axis, [lambda _, v=v: (lambda t: v.get(t, 0.0), 0) for v in states], every))
    return out


class MadeUp(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.kit = K.find("gf180", made_up_kit(self.folder / "models"))

    def judged(self, name, wrong=None, parts=K.PARTS, reference=None):
        """The verdict on a device whose results Sumac changes by `wrong`."""
        number = [d.name for d in self.kit.devices()].index(name)
        group = [(number, self.kit.devices()[number])]

        def run(kit, sim, program, group, corner, temp, part, args, *more):
            if sim == "ngspice":
                return reference if isinstance(reference, str) else answers(kit, group, part, sim)
            return wrong if isinstance(wrong, str) else answers(kit, group, part, sim, wrong)
        args = argparse.Namespace(ngspice="", sumac="")
        with mock.patch.object(K, "run", run), contextlib.redirect_stderr(io.StringIO()):
            rows = [r for part in parts if K.takes(self.kit, group[0][1], part)
                    for r in K.check_group(self.kit, group, "typical", 25.0, part, args)]
        row, = K.merged(rows)
        return K.verdict(self.kit, row)


class Comparison(MadeUp):
    def test_equal_results_pass(self):
        self.assertEqual([d.name for d in self.kit.devices()], DEVICES)
        for name in DEVICES:
            self.assertEqual(self.judged(name), "", name)

    def off(self, part, factor, meter="", analysis=None, point=None):
        """A change of the numbers of one part of the comparison."""
        return lambda name, k, i, v: v * factor if meter in name and analysis in (None, k) and point in (None, i) else v

    def test_one_current_of_one_terminal(self):
        for name in DEVICES[:-1]:       # a capacitor carries none
            # One point of the first sweep, the second terminal of the first copy.
            off = lambda by: self.judged(name, self.off("currents", 1 + by, "_0_1", 2, 20), ["currents"])
            self.assertRegex(off(1e-5), "^DC differs by 1.0e-05: terminal", name)
            self.assertEqual(off(1e-7), "", name)

    def test_a_diode_in_breakdown(self):
        """Only the diode without a perimeter is compared there."""
        diode = next(d for d in self.kit.devices() if d.name == "diode_nd2ps_03v3")
        for copy, line in enumerate(diode.lines):
            found = self.judged(diode.name, self.off("currents", 1.1, f"_{copy}_0", 2, 0), ["currents"])
            self.assertEqual("differs" in found, "pj=0u" in line, line)

    def test_a_sign(self):
        for part, meter in (("currents", "_0_0"), ("charge", "_0_0"), ("slopes", "_0b0_0")):
            self.assertRegex(self.judged("npn_10p00x10p00", self.off(part, -1, meter), [part]), "differs by", part)

    def test_a_small_current_next_to_a_large_one(self):
        """The rounding of the large one is no excuse for more than it explains."""
        add = lambda by: lambda name, k, i, v: v + by if "_0_1" in name and k == 2 else v
        self.assertEqual(self.judged("nfet_03v3", add(1e-13), ["currents"]), "")
        self.assertRegex(self.judged("nfet_03v3", add(1e-9), ["currents"]), "^DC differs")

    def test_ac_slopes_noise_and_charge(self):
        for name, part, analysis, limit in (
                ("nfet_03v3", "currents", 0, 0.03), ("nplus_u", "currents", 0, 1e-6), ("nfet_03v3", "slopes", 0, 4e-5),
                ("nfet_03v3", "noise", 0, 1e-3), ("nplus_u", "noise", 0, 1e-6), ("npn_10p00x10p00", "noise", 0, 0.03),
                ("diode_nd2ps_03v3", "charge", 0, 3e-5), ("cap_nmos_03v3", "currents", 0, 1e-6)):
            word = "AC" if part == "currents" else part
            self.assertRegex(self.judged(name, self.off(part, 1 + 3 * limit, "", analysis), [part]), f"^{word} differs")
            self.assertEqual(self.judged(name, self.off(part, 1 + limit / 3, "", analysis), [part]), "", (name, part))

    def test_noise_without_a_reference(self):
        """At 0 V a resistor has the noise of its admittance, and a program that is silent or cold is found."""
        for name in ("nplus_u", "ppolyf_u"):
            self.assertEqual(self.judged(name, None, ["thermal"]), "", name)
            for factor in (0, 1 - 1e-6, 1 + 1e-3, math.sqrt(296.15 / 298.15), math.nan):
                found = self.judged(name, self.off("thermal", factor, "_1b0_0", 1), ["thermal"])
                self.assertRegex(found, "^thermal differs by .*: r_width=2u r_length=10u, 1.* Hz", (name, factor))
            found = self.judged(name, self.off("thermal", 0, "_1b0_0", 1, 1), ["thermal"])
            self.assertRegex(found, "r_length=10u, 1e.09 Hz")
        # The kit tells only a resistor with a model that it is warmer.
        last = len(next(d for d in self.kit.devices() if d.name == "nplus_u").lines) - 1
        for name, seen in (("nplus_u", False), ("ppolyf_u", True)):
            found = self.judged(name, self.off("thermal", 0.97, f"_{last}b0_0", 1), ["thermal"])
            self.assertEqual("differs" in found, seen, name)
        # Nothing but what conducts nothing may be silent.
        device = describe.Device("name", "resistor", ["r{n} name"], ["1", "2"])
        for siemens, noise, seen in ((-0.0, -0.0, 0), (0.0, 1e-15, math.nan), (1e-3, 0.0, 1), (-1e-3, 4e-12, math.nan)):
            plots = [rawfile.Plot("ac", ["f", "i(v0_0b0_0)", "i(v0_0b0_1)"], [[1.0], [siemens + 1e-9j], [-siemens]]),
                     rawfile.Plot("noise", ["f", "onoise_spectrum"], [[1.0], [noise]])]
            self.assertEqual(str(K.thermal(self.kit, 0, device, 27, plots).value), str(float(seen)))

    def test_a_junction_below_a_resistor(self):
        """It has the noise of its conductance, too."""
        device = describe.Device("name", "resistor", ["r{n} name"], ["1", "2", "3"])
        names = ["f", "i(v0_0b0_0)", "i(v0_0b0_1)", "i(v0_0b0_2)"]
        for noisy, seen in ((1e-3, 0), (0.999e-3, 1e-3), (1.001e-3, 1e-3)):
            loud = math.sqrt(4 * K.BOLTZMANN * 300.15 * noisy)
            plots = [rawfile.Plot("ac", names, [[1.0], [1e-3], [-0.999e-3], [-1e-6]]),
                     rawfile.Plot("noise", ["f", "onoise_spectrum"], [[1.0], [loud]])]
            self.assertAlmostEqual(K.thermal(self.kit, 0, device, 27, plots).value, seen, 5)

    def test_a_channel_that_has_lost_its_noise(self):
        """Its charges at 1 GHz are not looked at, and neither is a class of devices for which the kit has no limit."""
        for name in ("nfet_03v3", "nfet_03v3_dss"):
            self.assertEqual(self.judged(name, None, ["thermal"]), "", name)
            for factor, seen in ((0, True), (0.8, True), (0.9, False), (1.1, False), (1.2, True), (math.nan, True)):
                found = self.judged(name, self.off("thermal", factor, "_1b0_0", 1, 0), ["thermal"])
                self.assertEqual(", 1 Hz: " in found, seen, (name, factor))
            self.assertEqual(self.judged(name, self.off("thermal", 0, "_1b0_0", 1, 1), ["thermal"]), "")
        # Only the gate has a voltage, and the drain the signal.
        deck, runs = K.deck(self.kit, [(0, self.kit.devices()[0])], "typical", 25.0, "thermal", "sumac")
        self.assertEqual([l.split(" ", 2)[2] for l in deck.splitlines() if l.startswith("vrest")][:4],
                         ["0 0 ac 1", "0 3.3", "0 0", "0 0"])
        self.assertEqual(runs[0], "ac dec 1 1 1e9")
        self.assertRegex(runs[1], r"^noise v\(o0_0b0_0\) vrest0_0 dec 1 1 1e9$")
        self.assertFalse(K.takes(self.kit, next(d for d in self.kit.devices() if d.setup == "npn"), "thermal"))
        # A bound can be tighter on one side, and what is worst is what breaks its own bound most.
        with mock.patch.object(type(self.kit), "thermal_limit", {"MOSFET": (0.15, 1e-3)}):
            for low, high, seen in ((0.95, 1.0004, ""), (0.95, 1.001, "2.0e-03"), (0.8, 1.0004, "3.6e-01")):
                wrong = lambda name, k, i, v: v * (low if "_1b0" in name else high if "_0b0" in name else 1) if k else v
                self.assertIn(seen, self.judged("nfet_03v3", wrong, ["thermal"]) or "", (low, high))
                self.assertEqual(self.judged("nfet_03v3", wrong, ["thermal"]) == "", not seen, (low, high))
        with mock.patch.object(type(self.kit), "thermal_limit", {"resistor": (1e-6, 1e-6)}):
            self.assertFalse(K.takes(self.kit, self.kit.devices()[0], "thermal"))

    def test_what_skywater_allows(self):
        """0.83 of its noise is what a switch of 1/0.15 um has in the code of version 4.5, and 0.867 what the manual's
        formula leaves of it at worst, in a transistor for radio frequencies."""
        library = self.folder / "sky130.lib.spice"
        library.write_text(SKYWATER)
        self.kit = K.find("sky130", library)
        switch, other, bipolar = (d.name for d in self.kit.devices())
        for power, seen in ((0, True), (0.83, True), (0.867, False), (1, False), (1.0005, False), (1.002, True)):
            wrong = self.off("thermal", math.sqrt(power), "_0b0_0", 1, 0)
            self.assertEqual("thermal differs" in self.judged(switch, wrong, ["thermal"]), seen, power)
        takes = {name: [p for p in K.PARTS if K.takes(self.kit, d, p)] for name, d in
                 zip((switch, other, bipolar), self.kit.devices())}
        self.assertEqual(takes, {switch: ["currents", "slopes", "thermal", "charge"],
                                 other: ["currents", "slopes", "charge"],
                                 bipolar: ["currents", "slopes", "noise", "charge"]})
        # The second bias of a bipolar is in saturation, where ngspice cannot say.
        for factor, bias, seen in ((1.04, 0, True), (1.02, 0, False), (1.04, 1, False)):
            wrong = self.off("noise", factor, f"_0b{bias}_")
            self.assertEqual("noise differs" in self.judged(bipolar, wrong, ["noise"]), seen, (factor, bias))

    def test_silence_is_no_agreement(self):
        silent = answers

        def zero(kit, group, part, sim, wrong=None):
            return silent(kit, group, part, sim, lambda name, k, i, v: 0.0)
        with mock.patch.dict(globals(), answers=zero):
            self.assertRegex(self.judged("nplus_u", None, ["noise"]), "no noise in either program")

    def test_what_is_not_a_number(self):
        for part in K.PARTS[:-1]:       # a resistor does not heat itself
            wrong = self.off(part, math.nan, "", None, 0)
            self.assertRegex(self.judged("nplus_u", wrong, [part]), "differs by nan", part)

    def test_a_frequency_that_is_missing(self):
        whole = answers

        def cut(kit, group, part, sim, wrong=None):
            out = whole(kit, group, part, sim, wrong)
            if part in ("noise", "thermal") and sim == "sumac":
                first = out[part == "thermal"].data         # before it comes the admittance
                first["onoise_spectrum"] = first["onoise_spectrum"][:1]
            return out
        with mock.patch.dict(globals(), answers=cut):
            for part in ("noise", "thermal"):
                self.assertRegex(self.judged("nplus_u", None, [part]), f"^{part} differs by nan: 1 frequencies of 2")

    def test_who_refuses(self):
        self.assertEqual(self.judged("nplus_u", "no such model"), "Sumac refuses: no such model")
        self.assertEqual(self.judged("nplus_u", reference="singular"), "ngspice refuses: singular")
        self.kit.no_reference = {"nplus_u": "a reason"}
        self.assertEqual(self.judged("nplus_u", reference="singular"), "")

    def test_where_ngspice_contradicts_itself(self):
        """The saturated bipolar is left out of AC and noise, and the slopes see it."""
        for bias, seen in ((0, True), (1, False)):
            wrong = lambda name, k, i, v: v * 1.2 if f"b{bias}_" in name else v
            for part in ("currents", "noise"):
                self.assertEqual("differs" in self.judged("npn_10p00x10p00", wrong, [part]), seen, (bias, part))
            self.assertRegex(self.judged("npn_10p00x10p00", wrong, ["slopes"]), "slopes differs")
        # The noise of the transistors with resistors beside them: only those of several fingers are left out.
        lines = next(d for d in self.kit.devices() if d.name == "nfet_03v3_dss").lines
        for copy, line in enumerate(lines):
            if copy in self.kit.devices()[1].probes():
                wrong = lambda name, k, i, v: v * 1.2 if f"_{copy}b" in name else v
                self.assertEqual("differs" in self.judged("nfet_03v3_dss", wrong, ["noise"]), "nf=" not in line, line)


class Descriptions(MadeUp):
    def test_sizes_of_a_transistor(self):
        lines = self.kit.devices()[0].lines
        self.assertIn("x{n} nfet_03v3 w=0.22u l=0.28u", lines)
        self.assertIn("x{n} nfet_03v3 w=100u l=10u", lines)     # the card ends 1 nm beyond the largest size
        self.assertTrue(any("nf=4" in l for l in lines) and any("m=3" in l for l in lines))

    def test_several_fingers_become_several_transistors_in_ngspice(self):
        device = self.kit.devices()[0]
        line = "x{n} nfet_03v3 w=40u l=0.28u nf=4 ad=3.6p as=5.4p pd=40.72u ps=61.08u nrd=0.0045 nrs=0.0045 m=2"
        self.assertEqual(self.kit.reference_lines(device, line, "noise"), 4 * [
            "x{n} nfet_03v3 w=10u l=0.28u nf=1 ad=0.9p as=1.35p pd=10.18u ps=15.27u nrd=0.018 nrs=0.018 m=2"])
        self.assertEqual(self.kit.reference_lines(device, line, "currents"), [line])
        # With a wider drain that would be another circuit.
        self.assertEqual(self.kit.reference_lines(self.kit.devices()[1], line, "noise"), [line])

    def test_a_resistor_gets_no_multiplier_in_the_noise_of_ngspice(self):
        resistor = next(d for d in self.kit.devices() if d.name == "nplus_u")
        resistor.picked = [3]
        self.assertTrue(resistor.lines[3].endswith(" m=2"))
        lines = lambda part, sim: [l.split()[0] + l[l.index(" nplus_u"):] for l in K.deck(
            self.kit, [(7, resistor)], "typical", 25.0, part, sim)[0].splitlines() if l.startswith("x7_3b0")]
        self.assertEqual(lines("noise", "ngspice"), ["x7_3b0 nplus_u r_width=2u r_length=10u",
                                                     "x7_3b0_1 nplus_u r_width=2u r_length=10u"])
        for part, sim in (("noise", "sumac"), ("currents", "ngspice")):
            self.assertEqual(lines(part, sim), ["x7_3b0 nplus_u r_width=2u r_length=10u m=2"], (part, sim))

    def test_a_device_without_a_rule_is_said(self):
        text = MAIN.replace(".endl typical", ".subckt novelty 1 2\nr1 1 2 1\n.ends\n.endl typical")
        kit = K.find("gf180", made_up_kit(self.folder / "more", text))
        novelty, = (d for d in kit.devices() if d.name == "novelty")
        for skipped, status, said in (([], 0, "1 of 1 checks pass\n"),
                                      ([novelty], 1, "not tested: novelty: no rule to connect it\n1 of 1 checks pass, 1 bad\n")):
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                rows = [K.Row(kit.devices()[0], "typical", 25.0)]
                self.assertEqual(K.report(kit, rows, skipped, argparse.Namespace(verbose=False, table=None)), status)
            self.assertEqual(out.getvalue(), said)

    def test_where_the_files_are(self):
        installed = made_up_kit(self.folder / "root/deps/gf180mcu/gf180mcuD/libs.tech/ngspice", end=".ngspice")
        with mock.patch.dict(os.environ, {"SUMAC_REFEREE_ROOT": str(self.folder / "root")}):
            os.environ.pop("SUMAC_GF180", None)
            kit = K.find("gf180", None)
            self.assertEqual(kit.path, installed.resolve())
            self.assertIn("sm141064.ngspice", "".join(kit.models("typical", kit.devices())))
            os.environ["SUMAC_GF180"] = str(self.folder / "models")
            self.assertEqual(K.find("gf180", None).path, (self.folder / "models").resolve())
            os.environ["SUMAC_GF180"] = str(self.folder / "nowhere")
            with self.assertRaisesRegex(LookupError, "SUMAC_GF180") as named:
                K.find("gf180", None)
            self.assertNotIsInstance(named.exception, K.NotHere)
        with self.assertRaisesRegex(LookupError, "no description"):
            K.find("describe", None)

    def test_the_cards_of_our_own(self):
        """They lie beside the program.  No junction gets a voltage at which ngspice leaves the exponential law."""
        kit = K.find("classic", None)
        cards = [l.split()[1] for l in kit.path.read_text().splitlines() if l.startswith(".model")]
        self.assertEqual([d.name for d in kit.devices()], cards)
        for sign, setup in ((1, kit.setups["n"]), (-1, kit.setups["p"])):
            at = [list(rails) for rails in setup.biases + setup.rest] + [rails for rails, _, _ in setup.noise]
            for sweep in setup.sweeps:
                steps = [[(rail, a + k * step) for k in range(round((b - a) / step) + 1)]
                         for rail, a, b, step in (sweep[:4], sweep[4:])]
                at += [[dict((x, y)).get(t, v) for t, v in enumerate(setup.rails)] for x in steps[0] for y in steps[1]]
            for device in kit.devices()[:2]:
                at += [rails for temp in kit.temps for _, rails in kit.points(device, temp) if device.setup == "np"[sign < 0]]
            self.assertGreater(len(at), 150)
            for drain, _, source, body in at:
                for volts in (sign * (body - drain), sign * (body - source)):
                    self.assertTrue(volts <= -0.4999 or volts >= -0.0501, (drain, source, body))

    def test_sections(self):
        kit = self.kit
        by_name = {d.name: d for d in kit.devices()}
        lines = "\n".join(kit.models("ss", [by_name["npn_10p00x10p00"], by_name["nplus_u"]]))
        self.assertRegex(lines, r"design.spice[^$]*bjt_ss[^$]*res_ss")
        self.assertTrue(kit.tested(by_name["nfet_03v3"], "sf", 25))
        self.assertFalse(kit.tested(by_name["nplus_u"], "sf", 25))


FAKE = """#!{python}
import os, signal, sys
sys.path.insert(0, {referee!r})
import rawfile
from array import array
with open("../../calls", "a") as calls:
    calls.write("x")
write = lambda name, kind, *numbers: rawfile.write(name, kind, ["sweep", "i(v)"], [array("d", numbers)] * 2)
{body}
"""


class Bipolars(unittest.TestCase):
    """The two descriptions of VBIC transistors.  Neither needs a file here."""

    def setUp(self):
        self.ihp, self.own = (importlib.import_module(name).Description(Path("nowhere")) for name in ("ihp_hbt", "vbic"))

    def test_who_takes_part_where(self):
        names = lambda temp: {d.name for d in self.ihp.devices() if self.ihp.tested(d, "hbt_typ", temp)}
        self.assertEqual(names(27.0) - names(125.0), {f"npn13G2{x}{end}, warm" for x in ("", "l", "v") for end in ("", "_5t")})
        self.assertEqual(len(names(125.0)), 9)
        parts = lambda device: [p for p in K.PARTS if K.takes(self.ihp, device, p)]
        for device in self.ihp.devices():
            self.assertEqual(parts(device), ["heat"] if device.name.endswith("heat") else ["currents", "slopes", "charge"])
            hot = {"selft=1" in line for line in device.lines}
            self.assertEqual(hot, {not device.name.endswith(("2", "2l", "2v", "_5t"))}, device.name)

    def test_one_that_heats_itself_shares_no_run(self):
        """In ngspice it would lend its rise to the cold one after it."""
        for group in K.chunks(self.ihp, list(enumerate(self.ihp.devices())), 90):
            self.assertEqual(len({"selft=1" in line for _, d in group for line in d.lines}), 1)

    def test_a_cold_one_as_warm(self):
        self.assertEqual(self.ihp.as_warm("x{n} q_5t selft=1 Nx=2 dtemp=20", 3.25), "x{n} q_5t selft=0 Nx=2 dtemp=23.25")
        self.assertEqual(self.ihp.as_warm("x{n} q_5t selft=1 Nx=2", 3.25), "x{n} q_5t selft=0 Nx=2 dtemp=3.25")

    def test_heat(self):
        """One terminal of one bias point of one copy is off."""
        device = next(d for d in self.ihp.devices() if d.name == "npn13G2_5t, heat")
        decks = []

        def answer(kit, sim, program, group, corner, temp, part, args, *more):
            self.assertEqual(sim, "sumac")
            text, runs = K.deck(kit, group, corner, temp, part, sim, *more)
            decks.append(text)
            saved = re.findall(r"i\((\S+)\)|v\((\S+)\)", " ".join(l for l in text.splitlines() if l.startswith(".save")))
            columns = {f"i({v})" if v else t: [1e-3 if v else 7.5] for v, t in saved}
            if more:
                columns["i(v0_1_2b1)"] = [1e-3 * (1 + off)]
            return [rawfile.Plot("op", ["axis", *columns], [[0.0], *columns.values()])]
        for off, seen in ((0.0, ""), (3e-7, ""), (-1e-5, r"^heat differs by 1.0e-05: terminal e, selft=1 Nx=4, bias 1, 7.5 K")):
            with mock.patch.object(K, "run", answer), contextlib.redirect_stderr(io.StringIO()):
                row, = K.check_group(self.ihp, [(0, device)], "hbt_typ", 27.0, "heat", argparse.Namespace(sumac=""))
            self.assertRegex(K.verdict(self.ihp, row), seen or "^$")
        hot, cold = decks[:2]
        # The fifth node of the hot one hangs on nothing.
        self.assertEqual(len(re.findall(r"\bt0_1b2\b", hot)), 2)
        self.assertRegex(hot, r"(?m)^x0_1b2 n0_1_0b2 n0_1_1b2 n0_1_2b2 n0_1_3b2 t0_1b2 npn13G2_5t selft=1 Nx=4$")
        self.assertRegex(cold, r"(?m)^x0_1b2 .* t0_1b2 npn13G2_5t selft=0 Nx=4 dtemp=7.5$")
        self.assertRegex(cold, r"(?m)^vt0_1b2 t0_1b2 0 0$")

    def test_limits_of_their_own(self):
        limits = [(self.own, "dc", "DC", 1e-6), (self.own, "charge", "charge", 1e-3), (self.ihp, "dc", "DC", 1e-5),
                  (self.ihp, "charge", "charge", 1e-4), (self.ihp, "slopes", "slopes", 4e-5)]
        for kit, part, word, limit in limits:
            for factor in (0.5, 2):
                row = K.Row(kit.devices()[0], "", 27.0, **{part: K.Worst(limit * factor, "here")})
                self.assertEqual(K.verdict(kit, row).startswith(word), factor > 1, (kit.title, part))

    def test_small_signals_that_ngspice_has_wrong(self):
        """They are not compared, and the table does not say that they are equal."""
        for device in self.ihp.devices():
            wrong = self.ihp.beyond_reference(device, 0, "ac", 0)
            self.assertEqual(wrong, device.name.endswith("warm"))
            self.assertFalse(self.ihp.beyond_reference(device, 0, "slopes", 0))
        warm = next(d for d in self.ihp.devices() if d.name.endswith("warm"))
        with mock.patch.object(K, "run", lambda *a, **k: []), contextlib.redirect_stderr(io.StringIO()), \
                mock.patch.object(K, "currents", lambda *a: (K.Worst(1e-9), K.Worst(), 1e-3)):
            row, = K.check_group(self.ihp, [(0, warm)], "hbt_typ", 27.0, "currents", argparse.Namespace(ngspice="", sumac=""))
        self.assertIsNone(row.ac)

    def test_our_own_cards(self):
        """Every card is in the file and is asked for, at two temperatures and in two sizes."""
        cards = set(re.findall(r"(?m)^\.subckt (\w+)", importlib.import_module("vbic").LIBRARY.read_text()))
        devices = self.own.devices()
        self.assertEqual({d.lines[0].split()[1] for d in devices}, cards)
        self.assertEqual(len(cards), 6)
        for card in cards:
            lines = next(d.lines for d in devices if d.name == card)
            self.assertTrue(any("size=4 m=3" in l for l in lines) and any("dtemp=25" in l for l in lines))

    def test_all_native_devices_of_ihp(self):
        full = importlib.import_module("ihp")
        kit = full.Description(Path("nowhere"), osdi=None)
        devices = kit.devices()
        self.assertEqual(len(devices), 38)
        self.assertEqual(set(kit.no_reference), set(full.Description.warm_no_reference) | set(full.PSP_DEVICES))
        self.assertNotIn("osdi", kit.start)
        for d in devices:
            self.assertIn(d.setup, kit.setups, d.name)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            subset = root / "subset"
            subset.mkdir()
            (subset / "cornerHBT.lib").write_text("* three-file HBT subset\n")
            self.assertIsNone(full.Description.find(subset))
            models = root / "ihp-sg13g2/libs.tech/ngspice/models"
            models.mkdir(parents=True)
            for name in ("cornerHBT.lib", "cornerDIO.lib"):
                (models / name).write_text("* model library\n")
            self.assertEqual(full.Description.find(root), models)
            osdi = root / "ihp-sg13g2/libs.tech/ngspice/osdi/psp103.osdi"
            osdi.parent.mkdir(parents=True)
            osdi.write_bytes(b"osdi")
            with mock.patch.dict(os.environ):
                os.environ.pop("SUMAC_PSP103_OSDI", None)  # whoever follows the manual has set it
                with_osdi = full.Description(models)
            self.assertEqual(with_osdi.no_reference, full.Description.warm_no_reference)
            self.assertIn(f"osdi {osdi.resolve()}", with_osdi.start)
            self.assertEqual((with_osdi.missing, set(kit.missing)), ({}, set(full.PSP_DEVICES)))
            with mock.patch.dict(os.environ, {"SUMAC_PSP103_OSDI": str(root / "other.osdi")}):
                with self.assertRaisesRegex(LookupError, "SUMAC_PSP103_OSDI names '.*other.osdi', which is not a file"):
                    full.Description(models)
                (root / "other.osdi").write_bytes(b"osdi")
                self.assertIn(f"osdi {(root / 'other.osdi').resolve()}", full.Description(models).start)
            pnp = models / "sg13g2_hbt_mod.lib"
            pnp.write_text(
                ".subckt pnpMPA c b e\n"
                ".param a=2p dev_a=a*1e12 sub_a=13.33\n"
                "QpnpMPA c b e pnpMPA_mod area=dev_a\n"
                ".model pnpMPA_mod pnp\n"
                "+ is = '1.66e-19'\n"
                "+ isc = '(isc0*(sub_a))/(dev_a)'\n"
                "+ ikr = '(ikr0*(sub_a))/(dev_a)'\n"
                "+ rc = '(rc0/(sub_a))*(dev_a)'\n"
                "+ cjc = '((ccb0*(sub_a))/(dev_a))*1'\n"
                ".ends pnpMPA\n"
            )
            rewritten = "\n".join(full.subckt_without_ngspice_area_bug(pnp, "pnpMPA"))
            self.assertIn(".subckt pnpMPA_ref c b e", rewritten)
            self.assertIn("QpnpMPA c b e pnpMPA_mod area=dev_a areab=1 areac=1", rewritten)
            self.assertIn("+ isc = '(isc0*(sub_a))'", rewritten)
            self.assertIn("+ cjc = '((ccb0*(sub_a)))*1'", rewritten)
            self.assertIn("+ ikr = '(ikr0*(sub_a))/(dev_a)'", rewritten)
            self.assertIn("+ rc = '(rc0/(sub_a))*(dev_a)'", rewritten)

    def test_ihp_without_the_compiled_model(self):
        """Its transistors are not compared and the report says so.  Two warm ones without a reference, as on x86-64, are
        another matter, and neither makes the check fail."""
        kit = importlib.import_module("ihp").Description(Path("nowhere"), osdi=None)
        by_name = {d.name: d for d in kit.devices()}
        row = lambda name, **said: K.Row(by_name[name], "typ", 27.0, **said)
        good, warm = row("dantenna", dc=K.Worst(1e-9, "1")), row("npn13G2l, warm", ngspice="no solution")
        nmos = row("sg13_lv_nmos", ngspice="unknown model")
        for rows, status, last in (
                ([good, warm], 0, "1 of 2 checks pass, 1 without a reference"),
                ([good, warm, nmos], 0, "1 of 3 checks pass, 1 without a reference, 1 not compared: no psp103.osdi"),
                ([nmos], K.SKIPPED, "0 of 1 checks pass, 1 not compared: no psp103.osdi"),
                ([good, row("sg13_lv_nmos", ngspice="unknown model", sumac="not supported")], 1, "1 of 2 checks pass, 1 bad")):
            with contextlib.redirect_stdout(io.StringIO()) as out:
                self.assertEqual(K.report(kit, rows, [], argparse.Namespace(verbose=False, table=None)), status)
            self.assertEqual(out.getvalue().splitlines()[-1], last)
            self.assertEqual("SUMAC_PSP103_OSDI" in out.getvalue(), "psp103.osdi" in last)

    def test_only_the_psp_devices_of_ihp_have_wider_tolerances(self):
        full = importlib.import_module("ihp")
        kit = full.Description(Path("nowhere"), osdi=None)
        for d in kit.devices():
            psp, kind = d.name in full.PSP_DEVICES, kit.setups[d.setup].kind
            for part in ("currents", "slopes", "noise", "thermal"):
                wanted = "reltol=1e-7 abstol=1e-13" if psp else "reltol=1e-9 abstol=1e-15"
                self.assertTrue(K.options_of(kit, d, part).startswith(wanted), (d.name, part))
            self.assertTrue(K.options_of(kit, d, "charge").startswith("reltol=1e-5 abstol=1e-13"), d.name)
            self.assertEqual(kit.settles(d), 2e-13 if psp else 3e-14, d.name)
            if kind == "capacitor":
                self.assertEqual(kit.ac_limits(d), 1e-5 if psp else 1e-6, d.name)
        # One run holds devices of one setup, and has the options of the first of them.
        for group in K.chunks(kit, list(enumerate(kit.devices())), 90):
            self.assertEqual(len({d.name in full.PSP_DEVICES for _, d in group}), 1)

    def test_the_rounding_of_a_small_resistance(self):
        """ngspice on an x86-64 processor was 1.2e-13 A off next to 0.1 ohm at 5 V.  That excuses nothing where every
        resistance is larger, nor a part in 100,000 of a large current."""
        own = importlib.import_module("vbic")
        kit = own.Description(own.LIBRARY)
        devices = {d.name: d for d in kit.devices()}
        self.assertEqual([round(kit.conductance(devices[name], copy), 3) for name, copy in (
            ("plain", 0), ("plain", 1), ("qs", 1), ("full", 0), ("full", 1), ("sub", 1), ("bd", 2))],
            [10, 40, 40, 0.667, 2.667, 0.4, 10])

        def off(name, size, change):
            """The verdict on currents of some `size` amperes of which one is changed: the collector with size=4 m=3."""
            group = [(0, devices[name])]
            number = lambda name, k, i, v: v * size / 1e-5
            wrong = lambda name, k, i, v: change(number(name, k, i, v)) if (name, k, i) == ("v0_1_0", 3, 10) else number(name, k, i, v)
            dc = K.currents(kit, *group[0], *(answers(kit, group, "currents", sim, how) for sim, how in (
                ("ngspice", number), ("sumac", wrong))))[0]
            return dc.value > K.DC_LIMIT
        for name, seen in (("plain", False), ("qs", False), ("full", True), ("full_pnp", True), ("sub", True)):
            self.assertEqual(off(name, 1e-9, lambda v: v + 1.2e-13), seen, name)
        for name in ("plain", "qs", "full", "full_pnp", "sub", "bd"):
            self.assertTrue(off(name, 1e-3, lambda v: v * (1 + 1e-5)), name)
            self.assertFalse(off(name, 1e-3, lambda v: v), name)


class Runs(MadeUp):
    def test_the_longest_file(self):
        """A caller who allows less than the tool does is no reason to stop, and is obeyed."""
        for endless in (-1, 2 ** 63 - 1):       # Linux, macOS
            for soft, hard, limit in ((endless, endless, K.LONGEST_FILE), (10, endless, 10), (10, 20, 10),
                                      (2 * K.LONGEST_FILE, 3 * K.LONGEST_FILE, K.LONGEST_FILE)):
                system = mock.Mock(RLIM_INFINITY=endless, RLIMIT_FSIZE=1, getrlimit=lambda _: (soft, hard))
                with mock.patch.object(K, "resource", system):
                    K.limit_files()
                system.setrlimit.assert_called_once_with(1, (limit, hard))

    def test_the_start_file(self):
        """Resistors with an equation have noise in ngspice only if it is told so.  Nothing else is changed by that."""
        with mock.patch.object(K, "simulate", lambda *a: a[4]):
            args = argparse.Namespace(model_check=False, work=None)
            starts = {part: K.run(self.kit, "ngspice", "", [(0, self.kit.devices()[0])], "typical", 25.0, part, args)
                      for part in K.PARTS}
        for part, start in starts.items():
            self.assertEqual(start, self.kit.start + ("set enable_noisy_r\n" if part == "noise" else ""), part)

    def program(self, body):
        path = self.folder / "program"
        path.write_text(FAKE.format(python=sys.executable, referee=str(HERE.parent / "referee"), body=body))
        path.chmod(path.stat().st_mode | stat.S_IXUSR)
        return str(path)

    def calls(self):
        return len((self.folder / "work/calls").read_text())

    def simulate(self, body, runs, sim="ngspice"):
        return K.simulate("a deck that makes it " + body, runs, sim, self.program(body), "", self.folder / "work")

    def test_ngspice_runs_once_for_a_deck(self):
        for _ in range(2):
            plot, = self.simulate('write("out0.raw", "op", 1.0)', ["op"])
            self.assertEqual(list(plot.data["i(v)"]), [1.0])
        self.assertEqual(self.calls(), 1)

    def test_a_program_that_was_stopped_is_run_again(self):
        stop = 'write("out0.raw", "op", 1.0)\nos.kill(os.getpid(), signal.SIGKILL)'
        for n in (1, 2):
            self.assertEqual(self.simulate(stop, ["op"]), "stopped before its end")
            self.assertEqual(self.calls(), n)

    def test_results_that_end_too_early(self):
        for sim, name in (("ngspice", "out0.raw"), ("sumac", "out.raw")):
            sweep = ["dc vrail0 0 1 0.5 vrail1 0 1 1"]
            body = f'write("{name}", "dc", {{}})'
            self.assertRegex(self.simulate(body.format("0, 0.5, 1, 0, 0.5"), sweep, sim), "5 of 6 points")
            self.assertEqual(len(self.simulate(body.format("0, 0.5, 1, 0, 0.5, 1"), sweep, sim)), 1)
            body, whole = f'write("{name}", "tran", 0.0, {{}})', ["tran 1e-12 1e-9 0 1e-12"]
            self.assertRegex(self.simulate(body.format("5e-10"), whole, sim), "ends at 5e-10 s")
            self.assertEqual(len(self.simulate(body.format("1e-9"), whole, sim)), 1)
        # Sumac writes one file for all analyses, ngspice one for each.
        self.assertEqual(self.simulate('write("out.raw", "op", 1.0)', ["op", "op"], "sumac"), "1 analyses of 2")
        self.assertEqual(self.simulate('write("out0.raw", "op", 1.0)', ["op", "op"]), "no output")

    def test_what_a_program_says(self):
        said = self.simulate('print("reading"); sys.exit("error: unknown model")', ["op"], "sumac")
        self.assertEqual(said, "error: unknown model")
        self.assertEqual(self.simulate('print("Error: singular matrix")', ["op"]), "Error: singular matrix")


class LastLine(MadeUp):
    """tools/check puts the last line of the report into its table."""
    def last(self, rows, skipped=()):
        with contextlib.redirect_stdout(io.StringIO()) as out:
            status = K.report(self.kit, rows, skipped, argparse.Namespace(verbose=False, table=None))
        return status, out.getvalue().splitlines()[-1]

    def row(self, dc=0.0, **refused):
        """A check of one device, or one that ngspice or Sumac refuses."""
        device = self.kit.devices()[0]
        found = {} if refused else {"dc": K.Worst(dc, "id"), "ac": K.Worst(0.0, "id")}
        return K.Row(device, "typical", 25.0, **found, **refused)

    def test_what_ngspice_cannot_run_has_not_passed(self):
        self.assertEqual(self.last([self.row(), self.row(1e-7)]), (0, "2 of 2 checks pass"))
        listed = self.row(ngspice="unknown subckt")
        with mock.patch.object(type(self.kit), "no_reference", {listed.device.name}):
            self.assertEqual(self.last([self.row(), listed, listed]), (0, "1 of 3 checks pass, 2 without a reference"))

    def test_without_a_reference_sumac_still_has_to_run_it(self):
        refused, loud = self.row(ngspice="unknown subckt", sumac="unknown model"), self.row(ngspice="unknown subckt")
        loud.thermal = K.Worst(0.1, "1 Hz", 1e-6)           # which is held against the admittance and not against ngspice
        with mock.patch.object(type(self.kit), "no_reference", {refused.device.name}):
            self.assertEqual(self.last([self.row(), refused, loud]), (1, "1 of 3 checks pass, 2 bad"))
            self.assertEqual(self.last([refused]), (1, "0 of 1 checks pass, 1 bad"))

    def test_nothing_had_a_reference(self):
        listed = self.row(ngspice="unknown subckt")
        with mock.patch.object(type(self.kit), "no_reference", {listed.device.name}):
            self.assertEqual(self.last([listed, listed]), (K.SKIPPED, "0 of 2 checks pass, 2 without a reference"))

    def test_a_file_that_ngspice_lacks(self):
        """Such rows are counted apart from those that ngspice cannot run at all, and the report says what to do."""
        listed, lacking = self.row(ngspice="unknown subckt"), self.row(ngspice="unknown model")
        listed.device, lacking.device = self.kit.devices()[1], self.kit.devices()[0]
        with mock.patch.multiple(type(self.kit), no_reference={listed.device.name, lacking.device.name},
                                 missing={lacking.device.name: "a.osdi"}, no_file={"a.osdi": "compile it"}, create=True):
            for rows, status, said in (
                    ([self.row(), listed, lacking, lacking], 0,
                     "1 of 4 checks pass, 1 without a reference, 2 not compared: no a.osdi"),
                    ([self.row(1e-2), lacking], 1, "0 of 2 checks pass, 1 bad, 1 not compared: no a.osdi"),
                    ([lacking], K.SKIPPED, "0 of 1 checks pass, 1 not compared: no a.osdi")):
                out = io.StringIO()
                with contextlib.redirect_stdout(out):
                    self.assertEqual(K.report(self.kit, rows, [], argparse.Namespace(verbose=False, table=None)), status)
                lines = out.getvalue().splitlines()
                self.assertEqual(lines[-1], said)
                self.assertIn(f"not compared: {lacking.device.name}: compile it", lines)
                self.assertEqual("skipped: ngspice has a result for none of them: no a.osdi" in lines, status == K.SKIPPED)

    def test_what_is_bad(self):
        wrong = [self.row(1e-2), self.row(sumac="unknown model"), self.row(ngspice="unknown subckt")]
        self.assertEqual(self.last([self.row(), *wrong]), (1, "1 of 4 checks pass, 3 bad"))
        # A device that nobody has said how to connect is no check.
        new = describe.Device("new", "", [], [], note="?")
        self.assertEqual(self.last([self.row()], [new]), (1, "1 of 1 checks pass, 1 bad"))


class Main(MadeUp):
    def main(self, *words):
        out = io.StringIO()
        with mock.patch.object(sys, "argv", ["kit.py", "--sumac", "none", *words]), contextlib.redirect_stdout(out), \
                contextlib.redirect_stderr(io.StringIO()):
            return K.main(), out.getvalue()

    def whole(self, wrong=None):
        def run(kit, sim, program, group, corner, temp, part, args, *more):
            return answers(kit, group, part, sim, wrong if sim == "sumac" else None)
        table = self.folder / "gf180.md"
        with mock.patch.object(K, "run", run), mock.patch.object(type(self.kit), "table", str(table)):
            (self.folder / "gf180.head.md").write_text("The text above.\n")
            status, text = self.main("--kit", "gf180", "--library", str(self.folder / "models"), "--corners", "typical",
                                     "--temps=25", "--table", str(table))
        return status, text, table.read_text()

    def test_all_devices(self):
        status, text, table = self.whole()
        self.assertEqual((status, text), (0, "7 of 7 checks pass\n"))
        self.assertIn("The text above.\n\n7 devices, 7 checks: 7 pass, 0 fail, 0 without reference.", table)
        for name in DEVICES:
            self.assertRegex(table, rf"(?m)^\| {name} \| yes \| yes \|")
        # The 1/f noise of a resistor with an equation has nothing to be compared with, and its table says so.
        self.assertRegex(table, r"(?m)^\| device .* \| slopes \| noise \| thermal \| charge \|$")
        self.assertRegex(table, r"(?m)^\| ppolyf_u .*\|  \| [^|]+ \| [^|]+ \|$")

    def test_one_that_is_off(self):
        status, text, table = self.whole(lambda name, k, i, v: v * 1.01 if name.startswith("v4_2b0") else v)
        self.assertEqual(status, 1)
        self.assertRegex(text, r"^typical 25 C nplus_u: AC differs by 1.0e-02: terminal \d, r_width=50u .*\n"
                               r"6 of 7 checks pass, 1 bad\n$")
        self.assertEqual(len(re.findall(r"\*\*bad\*\*", table)), 1)

    def test_nothing_compared(self):
        self.assertEqual(self.main("--kit", "gf180", "--library", str(self.folder / "models"), "--only", "nothing"),
                         (1, "0 of 0 checks pass\n"))

    def test_what_cannot_be_asked(self):
        with self.assertRaisesRegex(SystemExit, "no part everything"):
            self.main("--kit", "gf180", "--library", str(self.folder / "models"), "--parts", "everything")
        with self.assertRaisesRegex(SystemExit, "is not at"):
            self.main("--kit", "gf180", "--library", str(self.folder / "nowhere"))

    def test_a_kit_that_is_not_there(self):
        with mock.patch.dict(os.environ, {"SUMAC_REFEREE_ROOT": str(self.folder / "nowhere")}):
            for name, variable in (("gf180", "SUMAC_GF180"), ("ihp", "SUMAC_IHP_HBT"), ("sky130", "SUMAC_SKY130")):
                os.environ.pop(variable, None)
                status, text = self.main("--kit", name)
                self.assertEqual(status, 77)
                self.assertRegex(text, rf"^skipped: .* is not at .*nowhere/deps/.*{variable}\n$")

    def test_a_folder_with_the_three_bipolar_files_only(self):
        place = self.folder / "three"
        place.mkdir()
        with mock.patch.dict(os.environ, {"SUMAC_IHP_HBT": str(place)}):
            with self.assertRaisesRegex(SystemExit, "is not at"):       # a folder with nothing in it is a mistake
                self.main("--kit", "ihp")
            (place / "cornerHBT.lib").write_text("")
            status, text = self.main("--kit", "ihp")
        self.assertEqual(status, 77)
        self.assertRegex(text, r"^skipped: the working devices of IHP's kit SG13G2 is not at .*three; .*SUMAC_IHP_HBT\n$")


class Charges(unittest.TestCase):
    """What a charge that is next to nothing is measured against."""

    def worst(self, share, charge, other):
        device = SimpleNamespace(setup="s", terminals=["pad", "sub"], lines=["x{n} dev"], probes=lambda: [0])
        plots = [[SimpleNamespace(axis=[0.0, 1e-9], data={f"i({K.meter(0, 0, t)})": [q / 1e-9] * 2
                                                          for t, q in enumerate((2e-13, sub))})] for sub in (charge, other)]
        kit = SimpleNamespace(setups={"s": SimpleNamespace(period=1e-9)}, charge_share=share)
        return K.charges(kit, 0, device, *plots).value

    def test_the_share(self):
        self.assertAlmostEqual(self.worst(1e-9, 6.4807e-23, 6.4779e-23), 1.4e-4, 9)
        self.assertAlmostEqual(self.worst(1e-8, 6.4807e-23, 6.4779e-23), 1.4e-5, 9)
        self.assertAlmostEqual(self.worst(1e-8, 6.4807e-23, 0.0), 0.0324, 4)        # a diode that is missing
        self.assertAlmostEqual(self.worst(1e-8, 1e-18, 1.001e-18), 1e-3, 9)         # one that carries more than that


if __name__ == "__main__":
    unittest.main()
