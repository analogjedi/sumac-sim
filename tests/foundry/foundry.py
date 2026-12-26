#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Compares Sumac with the results that the foundry ships with the open 180 nm kit GF180MCU.

    python3 foundry.py --sumac PROGRAM [--ngspice PROGRAM] [--library KIT] [--data FOLDER] [--sheets FOLDER]
                       [--work DIR] [--jobs N] [--only TEXT] [--table FILE] [--verbose]

The kit comes with 149 files of currents, capacitances and resistances and calls them measured.  They are results of
HSPICE with the foundry's own model cards; foundry.md says how one sees that.  So they are no silicon, but a third
simulator that has nothing in common with Sumac or ngspice except the cards.  For each of the 86 files with results
this program builds the circuit that gave its numbers, runs it in Sumac, and in ngspice if --ngspice names one, and
says how far each lies from the foundry.

The kit is found as in tests/kit/kit.py: --library, SUMAC_GF180, or below SUMAC_REFEREE_ROOT.  The files are looked
for beside the models, as in the foundry's repository; open_pdks and ciel do not install them.  The noise and the 10 V
transistors stand only in the spreadsheets from which the files were made (180MCU_SPICE_DATA); without that folder they
are left out, and the program says so.

Exit status: 0 if there are numbers for every quantity and none lies further from the foundry than QUANTITIES allows,
and 77 if there is no kit or no data.
"""
import argparse
import csv
import html
import math
import os
import re
import sys
import zipfile
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "kit"), str(HERE.parent / "referee")]
import kit as tool  # noqa: E402

DATA, SHEETS = "180MCU_SPICE_DATA_clean/gf180mcu_data", "180MCU_SPICE_DATA"
START = "set ngbehavior=hsa\nset num_threads=1\noption noinit\n"
# The foundry used a gmin of 1e-16 S: a transistor that is off carries 1e-14 A and that conductance times the voltage.
OPTIONS = "reltol=1e-7 abstol=1e-17 vntol=1e-10 gmin=1e-16"
# The 10 V transistors carry so much that ngspice finds no solution to 1e-17 A.
HIGH_VOLTAGE = "reltol=1e-7 abstol=1e-12 vntol=1e-10 gmin=1e-16"
# For the slopes such small currents mean nothing, and ngspice does not find the operating point of so many circuits.
SLOPES = "reltol=1e-7 abstol=1e-12 vntol=1e-10 gmin=1e-12"
FREQUENCY = 1e6             # hertz, for capacitances: far below every resistance in the devices
FEMTO = 1e15


@dataclass
class Limit:
    """How far a quantity may lie from the foundry's.  None: only shown, with the reason in foundry.head.md."""
    ninety: float           # nine of ten numbers, relative
    largest: float          # every number
    unit: str = "A"


# DIGITS: what is left where the foundry prints six digits, once the rounding is taken off: its own sweeps end at 1e-6
# or worse.  Slopes come from differences of such numbers.  VT: the foundry's thermal voltage is 3e-5 smaller (older
# values of k and q), which is 1e-3 in a current that grows by e with every 26 mV over 0.9 V.  Its k alone, by which all
# noise goes, is 2e-5 smaller, and the currents add their digits.
DIGITS, SLOPE, VT, NOISE = 1e-5, 1e-3, 1e-3, 5e-5
QUANTITIES = {
    "drain current, strong inversion": Limit(DIGITS, 10 * DIGITS),
    "drain current, weak inversion": Limit(DIGITS, 10 * DIGITS),
    "transconductance": Limit(SLOPE, 10 * SLOPE, "S"),
    "output conductance": Limit(SLOPE, 10 * SLOPE, "S"),
    "gate capacitance": Limit(DIGITS, 30 * DIGITS, "fF"),
    "MOS capacitor": Limit(DIGITS, DIGITS, "fF"),
    "MIM capacitor": Limit(1e-3, 1e-3, "fF"),
    "resistance": Limit(DIGITS, 10 * DIGITS, "ohm"),
    "collector current": Limit(VT, 3 * VT),
    "base current": Limit(VT, 6 * VT),           # at 175 C that of the pnp passes through 0
    "current gain": Limit(VT, 6 * VT, ""),
    "collector current at a given base current": Limit(DIGITS, 3 * VT),
    "diode, forward at 25 C up to 10 pA": Limit(3 * VT, 3 * VT),
    "diode, forward": Limit(None, None),
    "diode, reverse": Limit(None, None),
    "diode, breakdown": Limit(None, None),
    "noise of a transistor": Limit(NOISE, 2 * NOISE, "V2/Hz"),
    "noise of a resistor": Limit(NOISE, 2 * NOISE, "A2/Hz"),
    "current below 0.1 pA": Limit(None, None),
}
# The 10 V transistors: the foundry's tables belong to an older revision of their cards.
OLDER, OLDER_WEAK = Limit(None, 0.03), Limit(None, 0.1)
# Below this a current is the leak of a junction, 1e-14 A and the foundry's smallest conductance times the voltage.
LEAK, LEAKAGE = 1e-13, "current below 0.1 pA"
# Between base and collector the foundry's bipolars have some 1e-15 S more than ours.
BIPOLAR_LEAK = 3e-15
# The foundry gives a junction without area a saturation current of 1e-14 A.  ngspice and Sumac do so with cards of
# version 4.5, but not with those of version 4.6, which these transistors have: so much their currents may differ.
WITHOUT_LEAK, ITS_LEAK = ("pfet_06v0", "pfet_06v0_dss", "nfet_06v0_nvt", "nfet_10v0_asym", "pfet_10v0_asym"), 1.1e-14
# A transistor counts as strongly inverted above this current for a width as large as its length, the usual definition
# of a threshold voltage at a constant current.
THRESHOLD = 1e-7
# The names of the transistors in the spreadsheets.
FOUNDRY_NAMES = {"nmos_3p3": "nfet_03v3", "pmos_3p3": "pfet_03v3", "nmos_3p3_sab": "nfet_03v3_dss",
                 "pmos_3p3_sab": "pfet_03v3_dss", "nmos_6p0": "nfet_06v0", "pmos_6p0": "pfet_06v0",
                 "nmos_6p0_sab": "nfet_06v0_dss", "pmos_6p0_sab": "pfet_06v0_dss", "nmos_6p0_nat": "nfet_06v0_nvt",
                 "nmos_10p0_asym": "nfet_10v0_asym", "pmos_10p0_asym": "pfet_10v0_asym"}


class Printed(float):
    """A number of the foundry, with half of its last digit: by so much it may be off."""
    __slots__ = ("half",)

    def __new__(cls, value, half=0.0):
        self = super().__new__(cls, value)
        self.half = half
        return self


@dataclass
class Curve:
    """Numbers of the foundry along one axis, and how to read the same from the plots of a run."""
    quantity: object        # a key of QUANTITIES, or a function that gives one for each value
    device: str
    where: str              # size, corner, temperature and the voltages that stay
    axis: str               # what changes along the curve
    at: list
    foundry: list
    read: object            # from plots to a list of numbers
    slack: float = 0.0      # what the difference may be for a known reason, in the unit of the numbers


@dataclass
class Bench:
    """A circuit, its analyses, and the curves that it gives."""
    name: str
    corner: str
    temp: float
    devices: list           # descriptions of the kit, for the sections to load
    lines: list
    saved: list
    runs: list
    curves: list = field(default_factory=list)
    options: str = OPTIONS
    after: list = field(default_factory=list)       # parameters that replace those of the kit

    def deck(self, kit, sim):
        out = [self.name, f".options {self.options} temp={self.temp:g}"] + self.lines
        first, *rest = kit.models(self.corner, self.devices)
        out += [first] + self.after + rest
        out += [".save " + " ".join(self.saved[i:i + 50]) for i in range(0, len(self.saved), 50)]
        return "\n".join(out + tool.statements(self.runs, sim) + [".end", ""])


# ------------------------------------------------------------ reading files

def printed(texts):
    """These numbers, each with half of its last digit.

    Zeros at the end are not printed.  So the last digit is that of the longest number with the same power of ten."""
    parts, lowest = [], {}
    for text in texts:
        value = float(text)
        mantissa, _, power = text.lower().partition("e")
        first = math.floor(math.log10(abs(value))) if value else None
        last = int(power or 0) - len(mantissa.partition(".")[2])
        parts.append((value, first))
        lowest[first] = min(last, lowest.get(first, last))
    return [Printed(value, 0.5 * 10.0 ** lowest[first] if value else 0.0) for value, first in parts]


def groups(path, values, *keys):
    """The rows of a file as dictionaries, in lists for each value of the columns `keys`; `values` are its results."""
    with open(path, newline="") as f:
        rows = list(csv.DictReader(f))
    for column in values:
        for row, number in zip(rows, printed([r[column] for r in rows])):
            row[column] = number
    out = {}
    for row in rows:
        out.setdefault(tuple(row[k] for k in keys), []).append(row)
    return out


def grid(values):
    """First value, step and number of the even grid behind these printed voltages, from the one next to 0 V."""
    found = sorted({abs(v) for v in values})
    sign = -1 if min(values) < 0 <= -max(values) else 1
    if min(values) < 0 < max(values):       # through zero, for a transistor that is on without a gate voltage
        found, sign = sorted(set(values)), 1
    if len(found) == 1:
        return sign * found[0], 1.0, 1
    first, span = found[0], found[-1] - found[0]
    for n in range(2, round(span / min(b - a for a, b in zip(found, found[1:]))) + 3):
        if all(place(v, (first, span / (n - 1), n)) is not None for v in found):
            return sign * first, sign * span / (n - 1), n
    raise ValueError(f"no even grid behind {found}")


def place(value, grid):
    """The number of a voltage on a grid, or None.  The foundry prints three digits of a voltage."""
    first, step, n = grid
    k = round((value - first) / step)
    digit = 10.0 ** (math.floor(math.log10(abs(value))) - 2) if value else 0
    return k if 0 <= k < n and abs(first + k * step - value) <= 0.5001 * digit + 1e-12 else None


def sweep(source, start, step, n):
    return f"{source} {start:.9g} {start + step * (n - 1):.9g} {step:.9g}"


def capacitance(plots, name, k=0):
    """What flows out of a source of 1 V AC, as a capacitance in fF."""
    return -plots[0].data[name][k].imag / (2 * math.pi * FREQUENCY) * FEMTO


# ------------------------------------------------------------- the circuits

def transistor_currents(kit, data):
    """Drain currents: at 50 mV against the gate voltage for five body voltages, and against the drain voltage."""
    for path in sorted((data / "MOS_iv").glob("*_meas_id.csv")):
        device = kit.named[path.name.removesuffix("_meas_id.csv")]
        by_temp = {}
        for (w, l, temp), rows in groups(path, ["id"], "W (um)", "L (um)", "temp").items():
            points = [(*(float(r[k]) for k in ("vds", "vgs", "vbs")), r["id"]) for r in rows]
            by_temp.setdefault(float(temp), []).append((float(w), float(l), points))
        for temp, sizes in by_temp.items():
            yield currents_bench(kit, device, "typical", temp, sizes)


def currents_bench(kit, device, corner, temp, sizes):
    sign = -1 if device.name.startswith("p") else 1
    low = 0.05
    first = [p for p in sizes[0][2] if abs(p[0]) == low]
    second = [p for p in sizes[0][2] if abs(p[0]) != low]
    gate, body = grid([p[1] for p in first]), grid([p[2] for p in first])
    drain, gates = grid([p[0] for p in second] + [sign * low]), grid([p[1] for p in second])
    lines, saved, curves = [f"vd d 0 {sign * low}", "vg g 0 0", "vb b 0 0"], [], []
    for k, (w, l, points) in enumerate(sizes):
        lines += [f"vm{k} d d{k} 0", f"x{k} d{k} g 0 b {device.name} w={w:.6g}u l={l:.6g}u"]
        saved.append(f"i(vm{k})")

        def quantity(value, square=l / w):
            return LEAKAGE if value < LEAK else \
                "drain current, strong inversion" if value * square > THRESHOLD else "drain current, weak inversion"

        def read(plots, name=saved[-1], plot=0, at=()):
            values = plots[plot].data[name]
            return [sign * values[i] for i in at]
        size = f"{w:g}/{l:g} um, {temp:g} C"
        # The current at 0 V is nothing but rounding.
        families = [(0, "vgs", gate, "vbs", body, {}), (1, "vds", drain, "vgs", gates, {})]
        for vds, vgs, vbs, current in points:
            family = families[0] if abs(vds) == low else families[1]
            x, y = (vgs, vbs) if family[0] == 0 else (vds, vgs)
            if vds:
                i, j = place(x, family[2]), place(y, family[4])
                family[5].setdefault(j, []).append((x, i, current))
        for plot, axis, xs, other, ys, found in families:
            for j, values in sorted(found.items()):
                at = [i + j * xs[2] for _, i, _ in values]
                where = f"{size}, {other} = {ys[0] + j * ys[1]:.4g} V"
                curve = Curve(quantity, device.name, where, axis, [x for x, _, _ in values], [c for _, _, c in values],
                              lambda plots, read=read, plot=plot, at=at: read(plots, plot=plot, at=at),
                              ITS_LEAK if device.name in WITHOUT_LEAK else 0.0)
                curves.append(curve)
                if plot == 1 or j == 0:
                    slope = slopes(curve, w, l, "transconductance" if plot == 0 else "output conductance")
                    curves += [slope] if slope.at else []
    runs = [f"dc {sweep('vg', *gate)} {sweep('vb', *body)}", f"dc {sweep('vd', *drain)} {sweep('vg', *gates)}"]
    options = HIGH_VOLTAGE if "10v0" in device.name else OPTIONS
    return Bench(f"{device.name} {corner} {temp:g} C: drain currents", corner, temp, [device], lines, saved, runs,
                 curves, options)


def slopes(curve, w, l, quantity):
    """The slope of a curve, from the points on both sides, where six digits of a current give three of the slope."""
    at = curve.at
    step = abs(at[1] - at[0]) if len(at) > 1 else 0
    chosen = []
    for i in range(1, len(at) - 1):
        a, b = curve.foundry[i - 1], curve.foundry[i + 1]
        even = abs(abs(at[i + 1] - at[i - 1]) - 2 * step) < 1e-6
        if even and curve.foundry[i] * l / w > THRESHOLD and abs(b - a) > 1e3 * 1e-6 * max(a, b):
            chosen.append(i)

    def read(plots):
        values = curve.read(plots)
        return [abs(values[i + 1] - values[i - 1]) / (2 * step) for i in chosen]
    return Curve(quantity, curve.device, curve.where, curve.axis, [at[i] for i in chosen],
                 [Printed(abs(b - a) / (2 * step), (a.half + b.half) / (2 * step))
                  for a, b in ((curve.foundry[i - 1], curve.foundry[i + 1]) for i in chosen)], read)


def gate_capacitances(kit, data):
    """Slopes of the charge of the gate: by its own voltage, by those of source and drain, and by both together."""
    driven = {"cgg": "g", "cgs": "s", "cgd": "d", "cgc": "sd"}
    by_size = {}
    for which in driven:
        for path in sorted((data / "MOS_cv").glob(f"*_meas_{which}.csv")):
            for key, rows in groups(path, [which], "device_name", "W (um)", "L (um)", "nf", "corner", "temp").items():
                # The body voltages are printed with three digits.
                body = grid([float(r["vbs"]) for r in rows])
                even = lambda v: body[0] + place(v, body) * body[1]
                for r in rows:
                    vds, vgs, vbs = float(r["vds"]), float(r["vgs"]), even(float(r["vbs"]))
                    # Some tables have the wrong sign: cgc of the PMOS, where a positive gate voltage would turn them
                    # on, and all but cgc of the narrow native NMOS.
                    if key[0][0] == "p" and which == "cgc" or key[:2] == ("nfet_06v0_nvt", "0.8") and which != "cgc":
                        vds, vgs, vbs = -vds, -vgs, -vbs
                    # At 0 V the model exchanges source and drain, and both capacitances jump.  Behind the resistors of
                    # these devices rounding decides on which side of 0 V the transistor is.
                    if not (vds == 0 and which in ("cgs", "cgd") and key[0].endswith("_dss")):
                        by_size.setdefault(key, []).append((which, vds, vgs, vbs, r[which]))
    for (name, w, l, nf, corner, temp), points in by_size.items():
        device, lines, saved, curves = kit.named[name], [], [], {}
        for k, (which, vds, vgs, vbs, value) in enumerate(points):
            volts = {"d": vds, "g": vgs, "s": 0.0, "b": vbs}
            lines += [f"v{t}{k} {t}{k} 0 {v:.9g}" + (" ac 1" if t in driven[which] else "") for t, v in volts.items()]
            lines.append(f"x{k} d{k} g{k} s{k} b{k} {name} w={float(w):g}u l={float(l):g}u nf={float(nf):g}")
            saved.append(f"i(vg{k})")
            axis, stays = ("vgs", f"vbs = {vbs:.4g} V") if which in ("cgg", "cgc") else ("vds", f"vgs = {vgs:.4g} V")
            curves.setdefault((which, axis, stays), []).append((vgs if axis == "vgs" else vds, value, k))
        read = lambda plots, which, ks: [(1 if which == "cgg" else -1) * capacitance(plots, f"i(vg{k})") for k in ks]
        yield Bench(f"{name} {w}/{l} um: gate capacitances", corner, float(temp), [device], lines, saved,
                    [f"ac lin 1 {FREQUENCY:g} {FREQUENCY:g}"],
                    [Curve("gate capacitance", name, f"{which}, {float(w):g}/{float(l):g} um, {stays}", axis,
                           [p[0] for p in ps], [p[1] for p in ps],
                           lambda plots, which=which, ks=[p[2] for p in ps]: read(plots, which, ks))
                     for (which, axis, stays), ps in curves.items()], SLOPES)


def capacitors(kit, data):
    """Capacitance of the MOS and the MIM capacitors against their voltage."""
    for folder, quantity in (("MOSCAP_cv", "MOS capacitor"), ("MIMCAP_cv", "MIM capacitor")):
        for path in sorted((data / folder).glob("*_meas_cv.csv")):
            for (name, corner, temp), rows in groups(path, ["Cj"], "device_name", "corner", "temp").items():
                # The foundry's numbers are for one density of MIM capacitors, the kit has it between any two metals.
                devices = [d for n, d in kit.named.items() if n == name or re.match(rf"{name}_m\dm\d", n)]
                lines, saved, curves = [], [], {}
                for device in devices:
                    for r in rows:
                        k, w, l = len(saved), float(r["W (um)"]), float(r["L (um)"])
                        lines += [f"v{k} p{k} 0 dc {r['Vj']} ac 1",
                                  f"x{k} p{k} 0 {device.name} c_width={w:g}u c_length={l:g}u"]
                        saved.append(f"i(v{k})")
                        curves.setdefault((device.name, f"{w:g} x {l:g} um, {corner}, {temp} C"), []).append(
                            (float(r["Vj"]), r["Cj"], k))
                yield Bench(f"{name} {corner} {temp} C: capacitance", corner.partition("_")[2], float(temp), devices,
                            lines, saved, [f"ac lin 1 {FREQUENCY:g} {FREQUENCY:g}"],
                            [Curve(quantity, n, where, "v", [p[0] for p in ps], [p[1] for p in ps],
                                   lambda plots, ks=[p[2] for p in ps]: [capacitance(plots, f"i(v{k})") for k in ks])
                             for (n, where), ps in curves.items()], SLOPES)


def resistors(kit, data):
    """Resistance for a square, at 1 V, against size and temperature."""
    conditions = {}
    for path in sorted((data / "RES_r").glob("*_meas.csv")):
        for (corner, temp), rows in groups(path, ["res"], "corner", "temp").items():
            conditions.setdefault((corner, float(temp)), []).extend(rows)
    for (corner, temp), rows in conditions.items():
        lines, saved, curves, used = [], [], {}, {}
        for r in rows:
            k, device = len(saved), kit.named[r["device"]]
            used[device.name] = device
            w, l = float(r["width"]), float(r["length"])
            # The well below p+ is at the higher end, or their junction conducts.
            below = " 0" * (len(device.terminals) - 2) if not device.name.startswith("pplus") else f" p{k}"
            lines += [f"v{k} p{k} 0 {float(r['voltage']):g}",
                      f"x{k} p{k} 0{below} {device.name} r_width={w:.6g}u r_length={l:.6g}u"]
            saved.append(f"i(v{k})")
            curves.setdefault((device.name, f"{corner}, {temp:g} C"), []).append(
                (f"{w:.4g}/{l:.4g}", r["res"], k, float(r["voltage"]) * w / l))
        yield Bench(f"resistors {corner} {temp:g} C", corner, temp, list(used.values()), lines, saved, ["op"],
                    [Curve("resistance", n, where, "size", [p[0] for p in ps], [p[1] for p in ps],
                           lambda plots, ps=ps: [p[3] / -plots[0].data[f"i(v{p[2]})"][0] for p in ps])
                     for (n, where), ps in curves.items()])


def bipolars(kit, data):
    """Collector and base current against the base voltage, and the collector current at a given base current."""
    for kind in ("npn", "pnp"):
        for temp, rows in groups(data / "BJT_beta" / f"bjt_{kind}_beta_meas.csv", ["ic", "ib"], "temp").items():
            yield gummel_bench(kit, kind, float(temp[0]), rows)
        for temp, rows in groups(data / "BJT_iv" / f"bjt_{kind}_iv_meas.csv", ["ic"], "temp").items():
            yield output_bench(kit, kind, float(temp[0]), rows)


def by_name(rows):
    out = {}
    for r in rows:
        out.setdefault(r["device_name"], []).append(r)
    return out


def bipolar(kit, name, k, base):
    """A transistor with meters in collector and base; emitter and substrate are at 0 V."""
    rest = " 0" * (len(kit.named[name].terminals) - 2)
    return [f"vc{k} c c{k} 0", f"vb{k} {base} b{k} 0", f"x{k} c{k} b{k}{rest} {name}"]


def gummel_bench(kit, kind, temp, rows):
    devices = by_name(rows)
    base, collector = (grid([float(r[k]) for r in rows]) for k in ("vbp", "vcp"))
    lines, saved, curves = ["vc c 0 0", "vb b 0 0"], [], []
    for k, (name, mine) in enumerate(devices.items()):
        lines += bipolar(kit, name, k, "b")
        saved += [f"i(vc{k})", f"i(vb{k})"]
        by_collector = {}
        for r in mine:
            i, j = place(float(r["vbp"]), base), place(float(r["vcp"]), collector)
            by_collector.setdefault(j, []).append((float(r["vbp"]), i + j * base[2], r["ic"], r["ib"]))
        for j, ps in sorted(by_collector.items()):
            where, at = f"vce = {collector[0] + j * collector[1]:g} V, {temp:g} C", [p[0] for p in ps]

            def read(plots, which, k=k, ps=ps):
                return [abs(plots[0].data[f"i(v{which}{k})"][p[1]]) for p in ps]
            curves += [Curve(lambda i: LEAKAGE if i < LEAK else "collector current", name, where, "vbe", at,
                             [p[2] for p in ps], lambda plots, read=read: read(plots, "c"), BIPOLAR_LEAK),
                       Curve(lambda i: LEAKAGE if i < LEAK else "base current", name, where, "vbe", at,
                             [p[3] for p in ps], lambda plots, read=read: read(plots, "b"), BIPOLAR_LEAK)]
            # The gain where the transistor is used, from 1 nA on.
            on = [i for i, p in enumerate(ps) if p[2] > 1e-9 and p[3] > 1e-12]

            def gain(plots, read=read, on=on):
                collector, base = read(plots, "c"), read(plots, "b")
                return [collector[i] / base[i] for i in on]
            curves.append(Curve("current gain", name, where, "vbe", [at[i] for i in on],
                                [ratio(ps[i][2], ps[i][3]) for i in on], gain))
    return Bench(f"{kind} {temp:g} C: currents against the base voltage", "typical", temp,
                 [kit.named[n] for n in devices], lines, saved,
                 [f"dc {sweep('vb', *base)} {sweep('vc', *collector)}"], curves)


def ratio(a, b):
    return Printed(a / b, a / b * (a.half / a + b.half / b))


def output_bench(kit, kind, temp, rows):
    devices = by_name(rows)
    collector, base = (grid([float(r[k]) for r in rows]) for k in ("vcp", "ibp"))
    # One swept voltage sets the base currents of all transistors.
    lines, saved, curves = ["vc c 0 0", "vi i 0 0"], [], []
    for k, (name, mine) in enumerate(devices.items()):
        lines += [f"gi{k} 0 f{k} i 0 1"] + bipolar(kit, name, k, f"f{k}")
        saved.append(f"i(vc{k})")
        by_base = {}
        for r in mine:
            i, j = place(float(r["vcp"]), collector), place(float(r["ibp"]), base)
            by_base.setdefault(j, []).append((float(r["vcp"]), i + j * collector[2], r["ic"]))
        curves += [Curve("collector current at a given base current", name,
                         f"ib = {(base[0] + j * base[1]) * 1e6:.4g} uA, {temp:g} C", "vce",
                         [p[0] for p in ps], [p[2] for p in ps],
                         lambda plots, k=k, ps=ps: [plots[0].data[f"i(vc{k})"][p[1]] for p in ps])
                   for j, ps in sorted(by_base.items())]
    return Bench(f"{kind} {temp:g} C: currents against the collector voltage", "typical", temp,
                 [kit.named[n] for n in devices], lines, saved,
                 [f"dc {sweep('vc', *collector)} {sweep('vi', *base)}"], curves)


def diodes(kit, data):
    """Currents from a third beyond breakdown to 1 V in forward bias."""
    for path in sorted((data / "diode_iv").glob("*_iv_meas.csv")):
        device = kit.named[path.name.removesuffix("_iv_meas.csv")]
        breakdown = float(device.setup.split()[1])
        for (corner, temp), rows in groups(path, ["In"], "corner", "temp").items():
            volts = sorted({float(r["Vn"]) for r in rows})
            even = volts[0], (volts[-1] - volts[0]) / (len(volts) - 1), len(volts)
            lines, saved, curves, sizes = ["vn n 0 0"], [], [], {}
            for r in rows:
                sizes.setdefault((r["Area (pm^2)"], r["Pj (um)"]), []).append((float(r["Vn"]), r["In"]))
            for k, ((area, edge), ps) in enumerate(sizes.items()):
                lines += [f"vm{k} n n{k} 0", f"d{k} n{k} 0 {device.name} area={float(area):g}p pj={float(edge):g}u"]
                saved.append(f"i(vm{k})")
                low = "diode, forward at 25 C up to 10 pA" if temp == "25" else "diode, forward"
                parts = [(lambda i, low=low: LEAKAGE if i < LEAK else low if i < 1e-11 else "diode, forward",
                          [p for p in ps if p[0] > 0]),
                         (lambda i: LEAKAGE if i < LEAK else "diode, reverse",
                          [p for p in ps if -0.9 * breakdown < p[0] < 0]),
                         (lambda i: LEAKAGE if i < LEAK else "diode, breakdown",
                          [p for p in ps if p[0] <= -0.9 * breakdown])]
                for quantity, some in parts:
                    at = [place(p[0], even) for p in some]
                    curves.append(Curve(
                        quantity, device.name, f"{float(area):g} um2, {float(edge):g} um, {corner}, {temp} C", "v",
                        [p[0] for p in some], [p[1] for p in some],
                        lambda plots, name=saved[-1], at=at: [abs(plots[0].data[name][i]) for i in at]))
            yield Bench(f"{device.name} {corner} {temp} C: currents", corner.partition("_")[2], float(temp), [device],
                        lines, saved, [f"dc {sweep('vn', *even)}"], curves)


# ----------------------------------------------------------- the spreadsheets

def cells(path):
    """{(row, column): text} of the first sheet of a spreadsheet."""
    book = zipfile.ZipFile(path)
    text = lambda part: "".join(html.unescape(t) for t in re.findall(r"<t[^>]*>(.*?)</t>", part, re.S))
    strings = [text(s) for s in re.findall(r"<si>(.*?)</si>", book.read("xl/sharedStrings.xml").decode(), re.S)]
    out = {}
    for a, body in re.findall(r"<c ([^>]*?)(?:/>|>(.*?)</c>)", book.read("xl/worksheets/sheet1.xml").decode(), re.S):
        value = re.search(r"<v>(.*?)</v>", body, re.S)
        letters, row = re.search(r'r="([A-Z]+)(\d+)"', a).groups()
        if value:
            column = 0
            for letter in letters:
                column = column * 26 + ord(letter) - 64
            out[int(row), column] = strings[int(value[1])] if 't="s"' in a else html.unescape(value[1])
    return out


def sheet_tables(found):
    """The tables of numbers of a sheet: their head line, the text below its first two cells, and their rows."""
    rows, columns = max(r for r, _ in found), max(c for _, c in found)
    c = 1
    while c <= columns:
        head = []
        while (1, c + len(head)) in found:
            head.append(found[1, c + len(head)].strip())
        axis = next((k for k, h in enumerate(head) if re.fullmatch(r"freq|-?v[gd]s( \(V\))?", h)), None)
        if axis:
            lines = [r for r in range(2, rows + 1) if (r, c + axis) in found]
            width = len(head) - axis - 1
            # A spreadsheet writes seventeen digits of a number that had six.
            values = printed([repr(float(found[r, c + axis + 1 + k])) for r in lines for k in range(width)])
            body = [[float(found[r, c + axis]), *values[i * width:(i + 1) * width]] for i, r in enumerate(lines)]
            yield head, [found.get((2, c + k), "") for k in range(axis)], body
        c += len(head) + 1


def sheet_sizes(found):
    """The sizes in the order of the tables, w and l in um."""
    out = []
    for r in range(2, max(r for r, _ in found) + 1):
        try:
            size = float(found[r, 1]), float(found[r, 2])
        except (KeyError, ValueError):
            continue
        out.append(size)
    return out


def high_voltage_currents(kit, sheets):
    """The drain currents of the 10 V transistors, as in the files of the others."""
    size = lambda i: Printed(abs(i), i.half)
    for sign, sheet, name in ((1, "nmos_10p0_asym_iv.nl_out", "nfet_10v0_asym"),
                              (-1, "pmos_10p0_asym_iv.nl_out", "pfet_10v0_asym")):
        found = cells(sheet_path(sheets, "HV_FET", sheet))
        # Currents and voltages of the PMOS have their signs in the heads.
        tables = [t for t in sheet_tables(found) if t[0][0] in ("Id (A)", "-Id (A)")]
        sizes, temps = sheet_sizes(found), (25.0, -40.0, 125.0)
        # In all three tables of the PMOS the transistor is at 27 C, and only the resistors in front of it follow the
        # temperature.  No single temperature gives that, so the first stands for them.
        if sign < 0:
            temps = (27.0,)
        for n, temp in enumerate(temps):
            points = []
            for k in range(len(sizes) // 3):
                (_, _, transfer), (heads, _, output) = tables[2 * (n * (len(sizes) // 3) + k):][:2]
                mine = [(sign * 0.05, sign * row[0], -sign * 0.75 * j, size(i))
                        for row in transfer for j, i in enumerate(row[1:])]
                gates = [float(h.partition("=")[2]) for h in heads[3:]]
                mine += [(sign * row[0], g, 0.0, size(i))
                         for row in output for g, i in zip(gates, row[1:]) if abs(row[0]) != 0.05]
                points.append((*sizes[n * (len(sizes) // 3) + k], mine))
            yield currents_bench(kit, kit.named[name], "typical", temp, points)


def transistor_noise(kit, sheets):
    """Noise of the drain current as a voltage at the gate, 1 Hz to 100 kHz, for both corners of the flicker noise."""
    for folder, sheet in [("MOS", f"{d}_noi.nl_out") for d in
                          ("nfet_03v3", "pfet_03v3", "nfet_03v3_dss", "pfet_03v3_dss", "nfet_06v0", "pfet_06v0",
                           "nfet_06v0_dss", "nfet_06v0_nvt")] + [("HV_FET", "nmos_10p0_asym_noi.nl_out"),
                                                                 ("HV_FET", "pmos_10p0_asym_noi.nl_out")]:
        found = cells(sheet_path(sheets, folder, sheet))
        tables = list(sheet_tables(found))
        # One file has the name of another device than its tables.
        name = FOUNDRY_NAMES[tables[0][1][0]]
        sign = -1 if name[0] == "p" else 1
        sizes = list(dict.fromkeys(sheet_sizes(found)))
        for worst in (0, 1):
            lines, runs, curves = [], [], []
            for k, (_, (_, bias), rows) in enumerate(tables):
                w, l = sizes[k * len(sizes) // len(tables)]
                vds, vgs, vbs = (abs(float(v)) for v in bias.split("/"))
                lines += [f"vd{k} d{k} 0 {sign * vds}", f"vg{k} g{k} 0 {sign * vgs} ac 1",
                          f"vb{k} b{k} 0 {-sign * vbs}", f"x{k} d{k} g{k} 0 b{k} {name} w={w:g}u l={l:g}u",
                          f"h{k} o{k} 0 vd{k} 1"]
                runs.append(f"noise v(o{k}) vg{k} dec 1 {rows[0][0]:g} {rows[-1][0]:g}")
                where = f"{w:g}/{l:g} um, vds, vgs, vbs = {bias.strip()} V, fnoicor={worst}"
                curves.append(Curve("noise of a transistor", name, where, "f", [r[0] for r in rows],
                                    [r[1 + worst] for r in rows],
                                    lambda plots, k=k: [x * x for x in plots[k].data["inoise_spectrum"]]))
            # The 10 V PMOS is at 27 C here, too.
            temp = 27.0 if name == "pfet_10v0_asym" else 25.0
            yield Bench(f"{name}: noise, fnoicor={worst}", "typical", temp, [kit.named[name]], lines, [], runs, curves,
                        SLOPES, [f".param fnoicor={worst}"])


def resistor_noise(kit, sheets):
    """Noise of the current of the polysilicon resistors at 1 mA, from 1 Hz to 100 kHz."""
    for path in sorted((sheets / "Resistor").glob("RES*-noise-*.xlsx")) or sorted(sheets.glob("*/RES*-noise-*.xlsx")):
        found = cells(path)
        name = re.search(r"-noise-(\w+)", path.name)[1]
        lines, runs, curves = [], [], []
        for k, ((w, l), (_, (_, current), rows)) in enumerate(zip(sheet_sizes(found), sheet_tables(found))):
            # The foundry read the current through 2 ohm without noise.
            lines += [f"ip{k} 0 p{k} dc {float(current):g} ac 1", f"vs{k} p{k} q{k} 0", f"h{k} q{k} r{k} vs{k} 2",
                      f"x{k} r{k} 0 0 {name} r_width={w:.6g}u r_length={l:.6g}u"]
            runs.append(f"noise v(p{k}) ip{k} dec 1 {rows[0][0]:g} {rows[-1][0]:g}")
            # Below 100 Hz every curve is too high by the same factor, 1 + 0.051/f^2, whatever the resistor.
            some = [i for i, r in enumerate(rows) if r[0] > 99]
            curves.append(Curve("noise of a resistor", name, f"{w:.4g}/{l:.4g} um, {float(current) * 1e3:g} mA", "f",
                                [rows[i][0] for i in some], [rows[i][1] for i in some],
                                lambda plots, k=k, some=some: [plots[k].data["inoise_spectrum"][i] ** 2 for i in some]))
        yield Bench(f"{name}: noise", "typical", 25.0, [kit.named[name]], lines, [], runs, curves, SLOPES)


def sheet_path(sheets, folder, name):
    """A spreadsheet in the folders of the foundry's repository, or each in a folder of its own."""
    for path in (sheets / folder / f"{name}.xlsx", sheets / name / f"{name}.xlsx"):
        if path.exists():
            return path
    raise FileNotFoundError(f"no {name}.xlsx in {sheets}")


# -------------------------------------------------------------- the comparison

@dataclass
class Found:
    """How far a simulator lies from the foundry, for one quantity of one device."""
    differences: list = field(default_factory=list)     # relative, 0 where all printed digits agree
    largest: float = 0.0
    where: str = ""

    def add(self, difference, where):
        self.differences.append(difference)
        if difference > self.largest or difference != difference:
            self.largest, self.where = difference, where()

    def join(self, more):
        self.differences += more.differences
        if more.largest > self.largest or more.largest != more.largest:
            self.largest, self.where = more.largest, more.where

    def part(self, share):
        """The difference that this share of the numbers does not exceed."""
        return sorted(self.differences)[min(len(self.differences) - 1, int(share * len(self.differences)))]

    def equal(self):
        """The share of the numbers whose printed digits agree."""
        return sum(d == 0 for d in self.differences) / len(self.differences)


def compare(bench, plots, found):
    """Adds the differences of one run to `found`, a dictionary by quantity and device."""
    for curve in bench.curves:
        values = curve.read(plots)
        assert len(curve.at) == len(curve.foundry) == len(values), curve.where
        for at, theirs, ours in zip(curve.at, curve.foundry, values):
            quantity = curve.quantity(theirs) if callable(curve.quantity) else curve.quantity
            missing = abs(ours - theirs) - theirs.half - curve.slack
            # A number on the edge of the last digit counts as inside.
            difference = 0.0 if missing <= 1e-12 * abs(theirs) else missing / abs(theirs) if theirs else float("inf")
            found.setdefault((quantity, curve.device), Found()).add(
                difference, lambda: f"{curve.where}, {curve.axis} = {at if isinstance(at, str) else f'{at:.4g}'}: "
                                    f"{ours:.6g}, foundry {theirs:.6g} {QUANTITIES[quantity].unit}")


def check(kit, bench, args):
    """The differences of one bench for each simulator, or why it did not run."""
    out = {}
    for sim, program in (("sumac", args.sumac), ("ngspice", args.ngspice)):
        if program:
            start = START + (tool.NOISY if bench.runs[0].startswith("noise") else "")
            plots = tool.simulate(bench.deck(kit, sim), bench.runs, sim, program, start, args.work)
            if isinstance(plots, str):
                out[sim] = plots
            else:
                out[sim] = {}
                compare(bench, plots, out[sim])
    if args.progress:
        print(bench.name, file=sys.stderr)
    return out


def benches(kit, data, sheets):
    for make in (transistor_currents, gate_capacitances, capacitors, resistors, bipolars, diodes):
        yield from make(kit, data)
    if sheets:
        for make in (high_voltage_currents, transistor_noise, resistor_noise):
            yield from make(kit, sheets)


def verdict(quantity, device, found):
    """Why a quantity of a device fails, or nothing."""
    if found.largest != found.largest:
        return f"not a number: {found.where}"
    limit = QUANTITIES[quantity]
    if "10v0" in device and limit.largest is not None:
        limit = OLDER_WEAK if "weak" in quantity else OLDER
    if limit.largest is not None and not found.largest <= limit.largest:
        return f"{found.largest:.1e} from the foundry: {found.where}"
    if limit.ninety is not None and not found.part(0.9) <= limit.ninety:
        return f"one point in ten is more than {found.part(0.9):.1e} from the foundry, the worst: {found.where}"
    return ""


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--sumac", required=True, type=lambda f: str(Path(f).resolve()))
    p.add_argument("--ngspice")
    p.add_argument("--library", type=Path, help="where the files of the kit are")
    p.add_argument("--data", type=Path, help="the folder with the 149 files")
    p.add_argument("--sheets", type=Path, help="the folder with the foundry's spreadsheets")
    p.add_argument("--work", type=lambda f: Path(f).resolve(), default=HERE / "_work")
    p.add_argument("--jobs", type=int, default=4)
    p.add_argument("--only", default="", help="only circuits with this text in their names")
    p.add_argument("--table", type=Path)
    p.add_argument("--verbose", action="store_true", help="print a line for every quantity of every device")
    p.add_argument("--progress", action="store_true", help="print the name of every circuit")
    args = p.parse_args()
    try:
        kit = tool.find("gf180", args.library)
    except tool.NotHere as error:
        print(f"skipped: {error}")
        return tool.SKIPPED
    except LookupError as error:
        sys.exit(str(error))
    data, sheets = args.data or kit.path.parent / DATA, args.sheets or kit.path.parent / SHEETS
    if not data.is_dir():
        print(f"skipped: no {data}; the foundry's repository has these files, open_pdks and ciel leave them out")
        return tool.SKIPPED
    if not sheets.is_dir():
        print(f"no {sheets}: noise and the 10 V transistors are left out")
        sheets = None
    tool.limit_files()
    kit.named = {d.name: d for d in kit.devices()}
    found, refused = {"sumac": {}, "ngspice": {}}, {}
    with ThreadPoolExecutor(args.jobs) as pool:
        jobs = [(b.name, pool.submit(check, kit, b, args)) for b in benches(kit, data, sheets) if args.only in b.name]
        for name, job in jobs:
            for sim, result in job.result().items():
                if isinstance(result, str):
                    refused[name, sim] = result
                    continue
                for key, more in result.items():
                    found[sim].setdefault(key, Found()).join(more)
    return report(found, refused, sheets, args)


def report(found, refused, sheets, args):
    bad = 0
    # A file that is missing must not make a quantity disappear.
    for quantity in QUANTITIES if not args.only else ():
        if not any(q == quantity for q, _ in found["sumac"]) and (sheets or not quantity.startswith("noise")):
            bad += 1
            print(f"no numbers of the foundry: {quantity}")
    for (name, sim), reason in refused.items():
        bad += sim == "sumac"
        print(f"{name}: {sim} refuses: {reason}")
    for (quantity, device), f in found["sumac"].items():
        problem = verdict(quantity, device, f)
        bad += bool(problem)
        if problem or args.verbose:
            say = lambda f: f"{f.equal():.0%} equal, 90 % {f.part(0.9):.1e}, largest {f.largest:.1e} ({f.where})"
            other = found["ngspice"].get((quantity, device))
            print(f"{device}: {quantity}, {len(f.differences)} points: {problem or say(f)}"
                  + (f"; ngspice: {say(other)}" if other else ""))
    points = sum(len(f.differences) for f in found["sumac"].values())      # none is no success
    shown = sum(len(f.differences) for (q, _), f in found["sumac"].items() if QUANTITIES[q].largest is None)
    # tools/check shows this line alone, so what was left out has to stand in it.
    print(f"{points} comparisons with the foundry, {len(found['sumac'])} quantities, {shown} without a limit, "
          f"{'' if sheets else 'without noise and the 10 V transistors, '}{bad} bad")
    if args.table:
        args.table.write_text(table(found))
    return 1 if bad or not points else 0


def table(found):
    """The comparison as markdown, below the text of foundry.head.md: a line for each quantity, then for each device."""
    show = lambda v: "0" if v == 0 else f"{v:.0e}"
    head = "| {} | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest |"

    def cells(first, ours, theirs):
        line = [first, str(len(ours.differences))]
        for f in (ours, theirs):
            line += [f"{math.floor(100 * f.equal())} %", show(f.part(0.9)), show(f.largest)] if f else ["", "", ""]
        return line

    def whole(sim, quantity):
        """All devices together but those for 10 V, or nothing."""
        out = Found()
        for (q, device), f in found[sim].items():
            if q == quantity and "10v0" not in device:
                out.join(f)
        return out if out.differences else None

    used = [q for q in QUANTITIES if whole("sumac", q)]
    out = [(HERE / "foundry.head.md").read_text().rstrip(), "", "## All devices but the 10 V transistors", "",
           head.format("quantity"), "|" + " --- |" * 8]
    out += ["| " + " | ".join(cells(q, whole("sumac", q), whole("ngspice", q))) + " |" for q in used]
    for quantity in used:
        out += ["", f"## {quantity[0].upper() + quantity[1:]}", "",
                head.format("device") + " the largest of Sumac |", "|" + " --- |" * 9]
        for (q, device), f in sorted(found["sumac"].items()):
            if q == quantity:
                line = cells(device, f, found["ngspice"].get((q, device)))
                out.append("| " + " | ".join(line + [f.where or "none"]) + " |")
    return "\n".join(out + [""])


if __name__ == "__main__":
    sys.exit(main())
