#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Runs every device of the SkyWater 130 kit in ngspice and in Sumac and
compares the current of every terminal.

    python3 kit.py --library sky130.lib.spice --ngspice ngspice --sumac sumac
                   [--work DIR] [--table FILE] [--only TEXT] [--jobs N]
                   [--corners tt,ss,...] [--temps=-40,27,125] [--model-check]

The devices are found by reading the library: each subcircuit and each diode,
resistor and capacitor model it defines.  A transistor is built once at the
centre of every size bin its model cards cover, and with several fingers, given
diffusions and a multiplier.  Every device gets an operating point and DC
sweeps, and an AC analysis at a few bias points, because capacitors carry no
current at DC.

ngspice needs some fifteen seconds to read the library, so devices of one class
share a run, and results are kept in the work directory under a hash of the
deck.  Sumac runs each device on its own.

With --table the program writes kit.md; the text above the table comes from
kit.head.md.  Exit status: 0 if Sumac accepts and matches every device, and if
ngspice accepts all but those listed in NO_REFERENCE.
"""
import argparse
import hashlib
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "referee"))
import rawfile  # noqa: E402

PREFIX = "sky130_fd_pr__"
MAIN_CORNER, MAIN_TEMP = "tt", 27.0

# Largest relative difference of a terminal current that passes.
DC_LIMIT = 1e-6
# In AC, relative to the largest current of the device, and by class: there
# ngspice's slopes are not always those of its own DC curves.  kit.md says why.
AC_LIMIT = {"MOSFET": 0.03, "bipolar": 0.15, "diode": 1e-6, "resistor": 0.15, "capacitor": 1e-6}
# The kit runs ngspice with `set ng_nomodcheck`.  The card of this device has a
# negative `prwg` and `rdswmin`, with which the current then is no function of the
# voltage any more.  With the check ngspice uses 0 instead, as Sumac does.
WITH_MODEL_CHECK = {PREFIX + "nfet_20v0_reverse_iso"}
# What ngspice itself cannot run.
NO_REFERENCE = {
    PREFIX + "special_pfet_pass": "the kit writes the name of the subcircuit after the parameters",
}
# Currents that are the small difference of large ones carry the rounding of
# the large ones: every current may be off by this part of the largest current
# in the same device at the same bias...
ROUNDING = 1e-14
# ...and by this part of the highest voltage times the largest conductance
# inside.  With 0.001 ohm between body nodes, the last digit of 2 V is 2e-13 A.
LAST_DIGIT = 1e-15
# ngspice stops when the currents move by less than `abstol` in an iteration, so
# its last digits below a part of that mean nothing.  In the 20 V transistors,
# with their resistor that depends on voltages, it stops further away.
SETTLED = {"20v0": 1e-12, None: 2e-13}
CONDUCTANCE = 0.2           # siemens, for a device about which nothing is known
WIRES = 200                 # the plates of a capacitor
AC_ROUNDING = 1e-12

# Settings of the simulators: tight, so that differences are those of the models.
# `abstol` has to stay above the rounding of the body currents, or ngspice never
# finds an operating point; the voltages decide.
OPTIONS = "reltol=1e-7 abstol=1e-11 vntol=1e-10 gmin=1e-12"


# ---------------------------------------------------------------- the library

@dataclass
class Definition:
    name: str
    ports: list = field(default_factory=list)
    defaults: dict = field(default_factory=dict)
    bins: list = field(default_factory=list)     # (lmin, lmax, wmin, wmax)
    kinds: set = field(default_factory=set)      # types of the models inside
    calls: set = field(default_factory=set)      # subcircuits used by the elements
    passes_w: bool = False                       # whether an element gets the width asked for
    conductance: float = CONDUCTANCE             # largest of the resistors in its models


def read_library(path, corner):
    """The subcircuits and the global models of one corner, by name."""
    subckts, models = {}, {}

    def logical(lines):
        out = []
        for line in lines:
            text = line.strip()
            if text.startswith("+") and out:
                out[-1] += " " + text[1:]
            elif text and not text.startswith("*"):
                out.append(text)
        return out

    def read(lines, base):
        inside = None
        for line in logical(lines):
            low = line.lower()
            if m := re.match(r"\.inc(?:lude)?\s+[\"']?([^\"'\s]+)", line, re.I):
                file = base / m.group(1)
                read(file.read_text().splitlines(), file.parent)
            elif low.startswith(".subckt"):
                head, _, tail = low.partition("=")
                words = head.split()
                if tail:
                    words = words[:-1]
                inside = Definition(words[1], ports=words[2:])
                inside.defaults.update(assignments(low[len(" ".join(words)) - 2:]))
                subckts.setdefault(words[1], inside)
            elif low.startswith(".ends"):
                inside = None
            elif low.startswith(".model"):
                words = low.replace("(", " ").split()
                kind = words[2]
                given = assignments(low)
                if inside is None:
                    models[words[1]] = Definition(words[1], kinds={kind})
                    continue
                inside.kinds.add(kind)
                for r in ("rbpb", "rbpd", "rbps", "rbdb", "rbsb"):
                    if number(given.get("rbodymod")) == 1 and r in given:
                        inside.conductance = max(inside.conductance, 1 / max(number(given[r]), 1e-3))
                if number(given.get("rdsmod")) == 1:
                    # Diffusions without resistance count as 0.001 ohm.
                    inside.conductance = 1000.0
                limits = [given.get(k) for k in ("lmin", "lmax", "wmin", "wmax")]
                if None not in limits:
                    inside.bins.append(tuple(float(v) for v in limits))
            elif inside and low.startswith(".param"):
                # Later parameters are often computed; only plain sizes matter.
                for k, v in assignments(low).items():
                    inside.defaults.setdefault(k, v)
            elif inside:
                inside.calls |= set(low.split()[1:])
                inside.passes_w |= bool(re.search(r"\bw\s*=\s*[{']?w\b", low))

    text = path.read_text().splitlines()
    start = next(i for i, l in enumerate(text) if re.match(rf"\s*\.lib\s+{corner}\s*$", l, re.I))
    stop = next(i for i in range(start, len(text)) if text[i].strip().lower().startswith(".endl"))
    read(text[start + 1:stop], path.parent)
    for d in subckts.values():
        d.calls &= subckts.keys() - {d.name}
    return subckts, models


def number(text):
    """A plain number of the library, zero for anything else."""
    try:
        return float(text)
    except (TypeError, ValueError):
        return 0.0


def assignments(text):
    return dict(re.findall(r"(\w+)\s*=\s*([^\s={}']+)", text))


# ---------------------------------------------------- what to do with a device

@dataclass
class Setup:
    """How a class of devices is connected.  Every terminal hangs on a rail."""
    rails: list                 # voltage of each rail at the operating point
    sweeps: list                # (rail, start, stop, step[, rail, start, stop, step])
    biases: list                # rail voltages for AC
    ac: list = None             # AC drive of each rail, by default all different


@dataclass
class Device:
    name: str
    setup: str                  # key into the setups
    lines: list                 # descriptions, with {n} for the number
    terminals: list
    conductance: float = CONDUCTANCE
    note: str = ""


def mosfet_setup(sign, vd, vg):
    s = lambda *v: [sign * x if x else 0.0 for x in v]

    # Only the drain of a high-voltage device stands more than 11 V.
    vs = min(vd, 9)

    def sweep(rail, a, b, n):
        return (rail, sign * a, sign * b, sign * (b - a) / n)
    return Setup(
        rails=s(vd, vg, 0, 0, 0),
        sweeps=[
            # Transfer curves into accumulation, where the gate induces leakage.
            sweep(1, -0.25 * vg, vg, 10) + sweep(0, 0.02 * vd, vd, 2),
            # Output curves, from a slightly forward-biased drain junction.
            sweep(0, -0.4, vd, 8) + sweep(1, 0, vg, 2),
            # The source rises: body effect, then exchanged roles.
            sweep(2, 0, vs, 6) + sweep(1, 0, vg, 2),
            # Drain at the source's potential and below: the source leaks.
            sweep(2, 0.05 * vs, vs, 4) + sweep(0, 0, 0.2 * vd, 1),
            # With the drain halfway, or that of a high-voltage device breaks down.
            sweep(3, 0.4, -min(vd / 2, 4), 5) + sweep(0, 0.4 * vd, 0.5 * vd, 1),
        ],
        # Never exactly 0 V between body and diffusions: without `pd` and `ps`
        # the capacitance of the model jumps there, as the perimeter minus the
        # edge along the gate is negative and counts in forward bias only.
        biases=[s(vd, vg, 0, -0.05, 0), s(0.05 * vd, vg, 0, -0.05, 0), s(vd / 2, 0.45 * vg, 0, -0.3, 0),
                s(0, -0.2 * vg, 0, -0.05, 0), s(-0.3 * vd, 0.6 * vg, 0, -0.35 * vd, -0.35 * vd)])


SETUPS = {}
for _name, _vd, _vg in (("01v8", 1.8, 1.8), ("03v3", 3.3, 3.3), ("05v0", 5, 5), ("16v0", 16, 5), ("20v0", 20, 5)):
    SETUPS["n" + _name] = mosfet_setup(1, _vd, _vg)
    SETUPS["p" + _name] = mosfet_setup(-1, _vd, _vg)
SETUPS["npn"] = Setup([2, 0.7, 0, 0], [(1, 0.2, 0.9, 0.05, 0, 0.1, 3.1, 1.5), (0, 0, 5, 0.5, 1, 0.6, 0.8, 0.1),
                                       (2, -0.1, 3, 0.31), (1, -3, 0.6, 0.6, 0, 0, 1, 1)],
                      [[2, 0.7, 0, 0], [0.1, 0.8, 0, 0], [3, 0, 0, 0]])
SETUPS["pnp"] = Setup([-2, -0.7, 0, 0], [(1, -0.2, -0.9, -0.05, 0, -0.1, -3.1, -1.5),
                                         (0, 0, -5, -0.5, 1, -0.6, -0.8, -0.1), (2, 0.1, -3, -0.31),
                                         (1, 3, -0.6, -0.6, 0, 0, -1, -1)],
                      [[-2, -0.7, 0, 0], [-0.1, -0.8, 0, 0], [-3, 0, 0, 0]])
# Cathode, anode for the kit's `N P`, which are the diode's anode and cathode.
SETUPS["diode"] = Setup([-1, 0], [(0, -15, 1, 0.5), (0, 0.3, 0.9, 0.05)], [[-3, 0], [0, 0], [0.6, 0]])
SETUPS["resistor"] = Setup([1, 0, 0], [(0, -2, 5, 0.5, 2, -1, 0, 1), (1, 0, 3, 1)], [[1, 0, 0]])
SETUPS["capacitor"] = Setup([1, 0, 0, 0], [(0, -2, 2, 1)], [[-2, 0, 0, 0], [-0.4, 0, 0, 0], [0, 0, 0, 0],
                                                           [0.4, 0, 0, 0], [2, 0, 0, 0]])
DIODES = [(1, 4), (100, 40), (10, 0), (0.2025, 1.8)]    # area and perimeter
DRIVE = [(1, 0), (0.7, 90), (0.4, 200), (0.9, 300), (0.3, 45)]


def mosfet_class(name, kinds):
    for key, volts in (("20v0", "20v0"), ("16v0", "16v0"), ("d10v5", "05v0"), ("05v0", "05v0"), ("nhv", "05v0"),
                       ("flash", "05v0"), ("03v3", "03v3")):
        if key in name:
            break
    else:
        volts = "01v8"
    polarity = "p" if "pmos" in kinds or ("pfet" in name and not kinds) else "n"
    return polarity + volts


def beyond_reference(device, copy, k, axis):
    """Whether ngspice is wrong here.  In breakdown it leaves out the current of
    the sidewall: it takes the voltage from a variable that is only set when the
    sidewall has a resistance of its own (dioload.c, `vdsw`).  The diode without
    perimeter covers that region."""
    return device.setup == "diode" and k == 2 and axis < -10 and not device.lines[copy].endswith("=0")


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


def devices(subckts, models):
    """What to build of every device of the library."""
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
                    diffusion = f"ad={0.29 * w:.5g} as={0.31 * w:.5g} pd={2 * w + .58:.5g} ps={2 * w + .62:.5g} nrd=0.2 nrs=0.3"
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
                lines = [f"{call} w={w} l={l}" for w, l in ((0.35, 1), (1, 10), (5.73, 2))] + [f"{call} w=1 l=5 m=2"]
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


# ------------------------------------------------------------------- the decks

def meter(device, copy, terminal, bias=None):
    at = "" if bias is None else f"b{bias}"
    return f"v{device}_{copy}{at}_{terminal}"


def deck(group, corner, temp, library, sim):
    """One deck for all devices of `group`, a list of (number, device) of one
    setup.  The first analyses use the shared rails, the AC analysis a set of
    rails for each bias."""
    setup = SETUPS[group[0][1].setup]
    out = [f"kit devices, {corner}, {temp:g} C", f".options {OPTIONS} temp={temp:g}"]
    count = max([len(setup.rails)] + [len(d.terminals) for _, d in group])
    voltage = lambda rails, t: rails[t] if t < len(rails) else 0.0
    for t in range(count):
        out.append(f"vrail{t} rail{t} 0 {voltage(setup.rails, t):.12g}")
    for b, rails in enumerate(setup.biases):
        for t in range(count):
            size, phase = DRIVE[t]
            out.append(f"vbias{b}_{t} bias{b}_{t} 0 dc {voltage(rails, t):.12g} ac {size} {phase}")
    saved = []

    def place(number, device, copy, line, bias):
        nodes = []
        for t in range(len(device.terminals)):
            name = meter(number, copy, t, bias)
            rail = f"rail{t}" if bias is None else f"bias{bias}_{t}"
            out.append(f"{name} {rail} n{name[1:]} 0")
            nodes.append(f"n{name[1:]}")
            saved.append(f"i({name})")
        element, _, rest = line.replace("{n}", f"{number}_{copy}" + ("" if bias is None else f"b{bias}")).partition(" ")
        out.append(f"{element} {' '.join(nodes)} {rest}")

    for number, device in group:
        for copy, line in enumerate(device.lines):
            place(number, device, copy, line, None)
        for copy in ac_copies(device):
            for bias in range(len(setup.biases)):
                place(number, device, copy, device.lines[copy], bias)
    # The library comes after the devices: ngspice passes `m` on to a subcircuit
    # in a subcircuit only if it has not read their definitions yet.
    out.append(f'.lib "{library}" {corner}')
    out += [".save " + " ".join(saved[i:i + 50]) for i in range(0, len(saved), 50)]
    # AC comes first: ngspice multiplies the junction capacitances of BSIM3 by
    # their temperature factor again in every analysis.
    runs = ["ac dec 1 1e5 1e7", "op"]
    for s in setup.sweeps:
        runs.append("dc " + " ".join(f"vrail{v}" if i % 4 == 0 else f"{v:.12g}" for i, v in enumerate(s)))
    if sim == "ngspice":
        out.append(".control")
        for k, run in enumerate(runs):
            out += [run, f"write out{k}.raw"]
        out += ["quit", ".endc"]
    else:
        out += ["." + run for run in runs]
    return "\n".join(out + [".end", ""]), len(runs)


def ac_copies(device):
    """The first and the last of the sizes, and the last variant."""
    n = len(device.lines)
    return sorted({0, n // 2, n - 1})


# The start file that open_pdks ships for ngspice, on one thread and without
# `option klu`: with it, and 0.001 ohm between body nodes, voltages become NaN.
NO_CHECK = "set ng_nomodcheck\n"
SPICEINIT = f"set ngbehavior=hsa\nset skywaterpdk\n{NO_CHECK}set num_threads=1\noption noinit\n"


def execute(command, cwd):
    with open(cwd / "log.txt", "w+") as log:
        try:
            code = subprocess.run(command, cwd=cwd, stdout=log, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                                  timeout=600).returncode
        except subprocess.TimeoutExpired:
            code = -1
    return code, (cwd / "log.txt").read_text(errors="replace")


def run(sim, program, group, corner, temp, args):
    """Plots of one run, or the reason why there are none."""
    text, count = deck(group, corner, temp, args.library, sim)
    names = [f"out{k}.raw" for k in range(count)] if sim == "ngspice" else ["out.raw"]
    check = args.model_check or group[0][1].name in WITH_MODEL_CHECK
    start = SPICEINIT.replace(NO_CHECK, "") if check else SPICEINIT
    digest = hashlib.sha256((text + start).encode()).hexdigest()[:20]
    cwd = args.work / sim / digest
    keep = sim == "ngspice"
    if not (keep and (cwd / "done").exists()):
        cwd.mkdir(parents=True, exist_ok=True)
        for old in cwd.glob("*"):
            old.unlink()
        (cwd / "deck.cir").write_text(text)
        if sim == "ngspice":
            (cwd / ".spiceinit").write_text(start)
            execute([program, "-b", "deck.cir"], cwd)
        else:
            code, log = execute([program, "run", "deck.cir", "--raw", "out.raw", "--quiet"], cwd)
            if code:
                return brief(log, cwd)
        (cwd / "done").write_text("")
    if not all((cwd / n).exists() for n in names):
        return brief((cwd / "log.txt").read_text(errors="replace"), cwd)
    plots = [p for n in names for p in rawfile.read(cwd / n)]
    if len(plots) != count:
        return f"{len(plots)} analyses of {count}"
    # The sweeps come last.
    for sweep, plot in zip(reversed(SETUPS[group[0][1].setup].sweeps), reversed(plots)):
        asked = points(sweep)
        if len(plot.axis) != asked:
            return f"no solution after {len(plot.axis)} of {asked} points of a DC sweep"
    return plots


def points(sweep):
    """The number of points of a DC sweep over one or two sources."""
    count = 1
    for k in range(0, len(sweep), 4):
        _, start, stop, step = sweep[k:k + 4]
        count *= int((stop - start) / step + 1.001)
    return count


def brief(log, cwd):
    lines = [l.strip() for l in log.splitlines() if l.strip()]
    telling = [l for l in lines if re.search(r"(?i)error|unknown|could not|cannot|not supported|singular|too small", l)]
    return " ".join((telling or lines or ["no output"])[:3])[:400].replace(str(cwd), "")


# -------------------------------------------------------------- the comparison

@dataclass
class Worst:
    value: float = 0.0
    where: str = ""

    def add(self, value, where):
        if value > self.value or value != value:
            self.value, self.where = value, where()


def compare(number, device, reference, plots):
    """Largest relative difference of a terminal current at DC and in AC."""
    setup = SETUPS[device.setup]
    dc, ac, current = Worst(), Worst(), 0.0
    terminals = range(len(device.terminals))
    for k, (ref, got) in enumerate(zip(reference, plots)):
        is_ac = k == 0
        if len(ref.axis) != len(got.axis):
            return Worst(float("nan"), f"{len(got.axis)} points of {len(ref.axis)} in analysis {k}"), ac, current
        copies = [(c, b) for c in ac_copies(device) for b in range(len(setup.biases))] if is_ac else \
                 [(c, None) for c in range(len(device.lines))]
        for copy, bias in copies:
            names = [f"i({meter(number, copy, t, bias)})" for t in terminals]
            a, b = [ref.data[n] for n in names], [got.data[n] for n in names]
            # `nrd` stands for some 0.2 ohm in the diffusions.
            parallel = float((re.search(r"\bm=(\d+)", device.lines[copy]) or [0, 1])[1])
            inside = parallel * max(device.conductance, 5 if "nrd=" in device.lines[copy] else 0)
            settled = SETTLED.get(device.setup[1:], SETTLED[None]) * parallel
            residue = settled + LAST_DIGIT * inside * max(abs(v) for s in setup.sweeps for k, v in enumerate(s) if k % 4)
            for i in range(len(ref.axis)):
                if beyond_reference(device, copy, k, ref.axis[i]):
                    continue
                largest = max(abs(x[i]) for x in a)
                if not is_ac:
                    current = max(current, largest)
                for t in terminals:
                    x, y = a[t][i], b[t][i]
                    if not (abs(x) < float("inf") and abs(y) < float("inf")):
                        difference = float("nan") if x == x or y == y else 0.0
                    else:
                        size = largest if is_ac else max(abs(x), abs(y))
                        slack = largest * AC_ROUNDING + LAST_DIGIT * inside if is_ac else largest * ROUNDING + residue
                        # Where rounding is no excuse, the difference counts in full.
                        excess = abs(x - y) - (slack if slack > size * DC_LIMIT else 0)
                        difference = excess / size if excess > 0 else 0.0

                    def where():
                        size = device.lines[copy].partition(" ")[2].partition(" ")[2] or "as is"
                        at = f"bias {bias}, {ref.axis[i]:.3g} Hz" if is_ac else f"analysis {k}, point {i}"
                        return f"terminal {device.terminals[t]}, {size}, {at}: {x:.10g} and {y:.10g}"
                    (ac if is_ac else dc).add(difference, where)
    return dc, ac, current


@dataclass
class Row:
    device: Device
    corner: str
    temp: float
    ngspice: str = ""           # why it does not load, or nothing
    sumac: str = ""
    dc: Worst = None
    ac: Worst = None
    current: float = 0.0        # the largest at DC, to show that the device was on


def chunks(numbered, limit):
    """Groups of one setup with at most `limit` elements in a run."""
    by_setup = {}
    for item in numbered:
        by_setup.setdefault((item[1].setup, item[1].name in WITH_MODEL_CHECK), []).append(item)
    for items in by_setup.values():
        group, size = [], 0
        for item in items:
            if group and size + len(item[1].lines) > limit:
                yield group
                group, size = [], 0
            group.append(item)
            size += len(item[1].lines)
        yield group


def check_group(group, corner, temp, args):
    # With many devices in a deck, one of them can keep all from converging.
    reference = run("ngspice", args.ngspice, group, corner, temp, args)
    if isinstance(reference, str) and len(group) > 1:
        half = len(group) // 2
        return check_group(group[:half], corner, temp, args) + check_group(group[half:], corner, temp, args)
    rows = []
    for number, device in group:
        row = Row(device, corner, temp)
        plots = run("sumac", args.sumac, [(number, device)], corner, temp, args)
        row.ngspice = reference if isinstance(reference, str) else ""
        row.sumac = plots if isinstance(plots, str) else ""
        if not row.ngspice and not row.sumac:
            row.dc, row.ac, row.current = compare(number, device, reference, plots)
        rows.append(row)
    print(f"{corner} {temp:g} C: " + ", ".join(d.name.replace(PREFIX, "") for _, d in group)[:100], file=sys.stderr)
    return rows


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--library", type=Path, default=os.environ.get("SUMAC_SKY130"))
    p.add_argument("--ngspice", default=os.environ.get("SUMAC_NGSPICE", "ngspice"))
    p.add_argument("--sumac", required=True, type=lambda f: str(Path(f).resolve()))
    p.add_argument("--work", type=lambda f: Path(f).resolve(), default=HERE / "_work")
    p.add_argument("--table", type=Path)
    p.add_argument("--only", default="")
    p.add_argument("--jobs", type=int, default=4)
    p.add_argument("--verbose", action="store_true", help="print a line for every check")
    p.add_argument("--corners", default="tt,ss,ff,sf,fs")
    p.add_argument("--temps", default="-40,27,125")
    p.add_argument("--model-check", action="store_true",
                   help="leave out `set ng_nomodcheck`, with which the kit runs ngspice")
    args = p.parse_args()
    if not args.library or not args.library.exists():
        sys.exit("give the kit's sky130.lib.spice with --library or SUMAC_SKY130")
    args.library = args.library.resolve()

    subckts, models = read_library(args.library, MAIN_CORNER)
    everything = list(enumerate(devices(subckts, models)))
    numbered = [(n, d) for n, d in everything if d.setup and args.only in d.name]
    jobs = []
    for corner in args.corners.split(","):
        for temp in (float(t) for t in args.temps.split(",")):
            if corner != MAIN_CORNER and temp != MAIN_TEMP:
                continue
            # The other corners change the 1.8 V and 5 V transistors.
            chosen = numbered if corner == MAIN_CORNER else [i for i in numbered if i[1].setup[1:] in ("01v8", "05v0")]
            jobs += [(group, corner, temp) for group in chunks(chosen, 90)]
    with ThreadPoolExecutor(args.jobs) as pool:
        rows = [r for part in pool.map(lambda j: check_group(*j, args), jobs) for r in part]
    return report(rows, [d for _, d in everything if not d.setup], args)


def device_class(device):
    return {"npn": "bipolar", "pnp": "bipolar"}.get(device.setup, device.setup if device.setup in AC_LIMIT else "MOSFET")


def verdict(row):
    """Why a row fails, or nothing."""
    if row.ngspice:
        return "" if row.device.name in NO_REFERENCE else "ngspice refuses: " + row.ngspice
    if row.sumac:
        return "Sumac refuses: " + row.sumac
    if not row.dc.value <= DC_LIMIT:
        return f"DC differs by {row.dc.value:.1e}: {row.dc.where}"
    if not row.ac.value <= AC_LIMIT[device_class(row.device)]:
        return f"AC differs by {row.ac.value:.1e}: {row.ac.where}"
    return ""


def report(rows, skipped, args):
    bad = without = 0
    for r in rows:
        problem = verdict(r)
        bad += bool(problem)
        without += bool(r.ngspice) and not problem  # It was compared with nothing, so it has not passed.
        if problem or args.verbose:
            values = f"DC {r.dc.value:.1e}, AC {r.ac.value:.1e} ({r.ac.where})" if r.dc else "no reference"
            print(f"{r.corner} {r.temp:g} C {r.device.name.replace(PREFIX, '')}: {problem or values}")
    for d in skipped:
        print(f"not tested: {d.name}: {d.note}")
    passed = len(rows) - bad - without
    bad += len(skipped)
    print(f"{passed} of {len(rows)} checks pass" + (f", {bad} bad" if bad else "")
          + (f", {without} without a reference" if without else ""))
    if args.table:
        args.table.write_text(table(rows))
    return 1 if bad else 0


def table(rows):
    """The rows as markdown, one line for each device."""
    conditions = list(dict.fromkeys((r.corner, r.temp) for r in rows))
    # The temperatures of the main corner in order, then the other corners.
    conditions.sort(key=lambda c: (c[0] != MAIN_CORNER, c[0], c[1]))
    label = lambda c: f"{c[1]:g} C" if c[0] == MAIN_CORNER else c[0]
    show = lambda v: "0" if v == 0 else "< 1e-9" if v < 1e-9 else f"{v:.0e}"
    by_device = {}
    for r in rows:
        by_device.setdefault(r.device.name, {})[r.corner, r.temp] = r
    out = [(HERE / "kit.head.md").read_text().rstrip(), ""]
    checks = [r for r in rows if not verdict(r) and r.dc]
    out.append(f"{len(by_device)} devices, {len(rows)} checks: {len(checks)} pass, "
               f"{sum(bool(verdict(r)) for r in rows)} fail, {sum(r.ngspice != '' and not verdict(r) for r in rows)} "
               "without reference.")
    for name in ("MOSFET", "bipolar", "diode", "resistor", "capacitor"):
        found = {n: rs for n, rs in by_device.items() if device_class(next(iter(rs.values())).device) == name}
        if not found:
            continue
        used = [c for c in conditions if any(c in rs for rs in found.values())]
        heads = ["device", "ngspice", "Sumac", "current"] + ["DC " + label(c) for c in used] + ["AC"]
        out += ["", f"## {name[0].upper() + name[1:]}s", "", "| " + " | ".join(heads) + " |", "|" + " --- |" * len(heads)]
        for device, rs in sorted(found.items()):
            tested = [r for r in rs.values() if r.dc]
            loads = lambda reasons: "no" if any(reasons) else "yes"
            cells = [device.replace(PREFIX, ""), loads(r.ngspice for r in rs.values()),
                     loads(r.sumac for r in rs.values()), f"{max(r.current for r in tested):.0e}" if tested else ""]
            for c in used:
                r = rs.get(c)
                cells.append(("" if r is None or not r.dc else show(r.dc.value)) + (" **bad**" if r and verdict(r) else ""))
            cells.append(show(max(r.ac.value for r in tested)) if tested else "")
            out.append("| " + " | ".join(cells) + " |")
    return "\n".join(out + [""])


if __name__ == "__main__":
    sys.exit(main())
