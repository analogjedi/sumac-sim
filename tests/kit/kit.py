#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Runs every device of a foundry's kit in ngspice and in Sumac and compares
the current of every terminal.

    python3 kit.py [--kit sky130|gf180|classic|vbic|ihp_hbt|ihp] [--library PATH] --ngspice ngspice --sumac sumac
                   [--work DIR] [--table FILE] [--only TEXT] [--jobs N]
                   [--corners tt,ss,...] [--temps=-40,27,125] [--parts currents,slopes,noise,thermal,charge,heat]
                   [--model-check] [--points FILE]

What is particular to a kit stands in a file with its name: sky130.py for the
SkyWater 130 kit, gf180.py for GF180MCU, ihp.py for the working devices of IHP's
SG13G2.  A further kit needs one more such file (describe.py has what they are made
of) and nothing else.  Three are smaller sets: classic.py has the MOSFET levels of
SPICE and the VDMOS with cards of our own, vbic.py bipolar transistors of our own,
ihp_hbt.py the three VBIC bipolars of SG13G2.  The files of the kit
are where --library or the kit's own variable says (SUMAC_SKY130 names the file
sky130.lib.spice, SUMAC_GF180 the folder with the model files), or below
SUMAC_REFEREE_ROOT.

Every device gets, in several sizes and variants, an operating point and DC
sweeps, and an AC analysis at a few bias points, because capacitors carry no
current at DC.  That is the part `currents`.  The part `slopes` holds the AC
analysis of Sumac at a very low frequency against differences of the DC currents
of ngspice, whose own AC analysis has not all slopes of its DC curves.  `noise`
compares the noise of a terminal's current, and `charge` the charge that has gone
through every terminal in the course of a transient.  `thermal` needs no ngspice:
the noise of a device without current follows from its admittance.  Nor does
`heat`: a transistor that heats itself has the currents of one that does not and
is as warm.

ngspice needs some fifteen seconds to read the SkyWater library, so devices of
one class share a run, and results are kept in the work directory under a hash
of the deck.  Sumac runs each device on its own.

With --points the program only writes what ngspice says of the operating points
that the description names, for a test that has no ngspice.

With --table the program writes the table of the kit, kit.md for SkyWater and
gf180.md for GF180MCU; the text above it comes from the file of that name with
the ending .head.md.  Exit status: 0 if Sumac accepts and matches every device,
and if ngspice accepts all but those that the description names, and 77 if
nothing was compared: if the kit is not there and nobody has said where it is, or
if ngspice had a result for none of the devices.  One that Sumac refuses is bad
also where ngspice has no result.  Where ngspice lacks a file, such as the
compiled psp103.osdi for the MOSFETs of SG13G2, the last line counts apart what
was not compared for that reason.
"""
import argparse
import bisect
import cmath
import hashlib
import importlib
import math
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from pathlib import Path

try:
    import resource
except ImportError:         # Windows has no limits for its programs
    resource = None

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "referee")]
import rawfile  # noqa: E402

# Largest relative difference of a terminal current that passes.
DC_LIMIT = 1e-6
# Currents that are the small difference of large ones carry the rounding of
# the large ones: every current may be off by this part of the largest current
# in the same device at the same bias...
ROUNDING = 1e-14
# ...and by this part of the highest voltage times the largest conductance
# inside.  With 0.001 ohm between body nodes, the last digit of 2 V is 2e-13 A.
LAST_DIGIT = 1e-15
AC_ROUNDING = 1e-12

# Settings of the simulators: tight, so that differences are those of the models.
# `abstol` has to stay above the rounding of the body currents, or ngspice never
# finds an operating point; the voltages decide.
OPTIONS = "reltol=1e-7 abstol=1e-11 vntol=1e-10"

# A transient is one period of a sine, 1 ns for most, in at least 4000 steps.  With `reltol` as above the steps would be
# shorter than that and more than a hundred times as many.  A current that is off by `abstol` all the time makes a
# charge of 1e-22 C, a millionth of what goes through the body of the smallest transistor; with less, ngspice gives up.
STEPS = 4000
CHARGE_OPTIONS = "reltol=1e-5 abstol=1e-13 vntol=1e-8"
# The charges are compared at so many times.  The limit is the error of the steps: with half the step the results of
# one and the same program move by up to 7e-6, those of ngspice as much as those of Sumac, and the two come closer.
SAMPLES = 50
CHARGE_LIMIT = 3e-5
HEAT_LIMIT = 1e-6

DRIVE = [(1, 0), (0.7, 90), (0.4, 200), (0.9, 300), (0.3, 45)]      # of the terminals in AC: size and phase

# For the slopes ngspice computes the DC currents with all terminals moved by STEP volts along DRIVE.  Sumac's AC
# analysis is so slow that 1 uF carries less than the 1e-9 S to which the last digits of the DC currents are good.
# The limit is ten times what the curvature of an exponential leaves of such a difference at -40 C, (STEP / vt)^2 / 6.
STEP, SLOWLY = 1e-4, 1e-4
SLOPE_LIMIT = 4e-5

# The noise of any network of resistors and capacitors in equilibrium is 4kT times the real part of its admittance
# (H. Nyquist, Physical Review 32, 1928).  Sumac's value of k is that of CODATA 2014, as in ngspice, and 3.5e-7
# smaller than this one, which defines the kelvin since 2019.
BOLTZMANN = 1.380649e-23
# The elementary charge, as both programs have it.
CHARGE = 1.6021766208e-19

NO_CHECK = "set ng_nomodcheck\n"
# Without this ngspice has no noise of a resistor with an equation.
NOISY = "set enable_noisy_r\n"
PARTS = ("currents", "slopes", "noise", "thermal", "charge", "heat")
WITHOUT_REFERENCE = ("thermal", "heat")
SKIPPED = 77                # the exit status by which a test says that it did not run
# No result of a run is as long as that; a program that does not come to an end stops there.
LONGEST_FILE = 2 << 30


# ------------------------------------------------------------------- the decks

def meter(device, copy, terminal, bias=None):
    at = "" if bias is None else f"b{bias}"
    return f"v{device}_{copy}{at}_{terminal}"


def options_of(kit, device, part):
    """The options of both programs in this part, for a device and all others of its setup."""
    return kit.options_of(device, part) or f"{CHARGE_OPTIONS if part == 'charge' else OPTIONS} gmin={kit.gmin}"


def deck(kit, group, corner, temp, part, sim, rises=None):
    """One deck for all devices of `group`, a list of (number, device) of one
    setup, and the analyses in it.  `rises` are for the part `heat` the results
    of the devices that heat themselves, to build others that are as warm."""
    setup = kit.setups[group[0][1].setup]
    out = [f"kit devices, {corner}, {temp:g} C", f".options {options_of(kit, group[0][1], part)} temp={temp:g}"]
    count = max([len(setup.rails)] + [len(d.terminals) for _, d in group])
    voltage = lambda rails, t: rails[t] if t < len(rails) else 0.0
    saved = []

    def place(number, device, copy, rails, bias=None):
        """A device on the rails, with a meter in front of every terminal."""
        nodes = []
        for t in range(len(device.terminals)):
            name = meter(number, copy, t, bias)
            out.append(f"{name} {rails}{t} n{name[1:]} 0")
            nodes.append(f"n{name[1:]}")
            saved.append(f"i({name})")
        lines = [device.lines[copy]]
        if sim == "ngspice":
            lines = kit.reference_lines(device, lines[0], part)
        for k, line in enumerate(lines):
            tag = ("" if bias is None else f"b{bias}") + (f"_{k}" if k else "")
            line = line.replace("{n}", f"{number}_{copy}{tag}")
            element, _, rest = line.partition(" ")
            out.append(f"{element} {' '.join(nodes)} {rest}")

    if part == "currents":
        # The first analyses use the shared rails, the AC analysis a set of rails for each bias.
        for t in range(count):
            out.append(f"vrail{t} rail{t} 0 {voltage(setup.rails, t):.12g}")
        for b, rails in enumerate(setup.biases):
            for t in range(count):
                size, phase = DRIVE[t]
                out.append(f"vbias{b}_{t} bias{b}_{t} 0 dc {voltage(rails, t):.12g} ac {size} {phase}")
        for number, device in group:
            for copy in range(len(device.lines)):
                place(number, device, copy, "rail")
            for copy in device.probes():
                for bias in range(len(setup.biases)):
                    place(number, device, copy, f"bias{bias}_", bias)
        # AC comes first: ngspice multiplies the junction capacitances of BSIM3 by
        # their temperature factor again in every analysis.
        runs = ["ac dec 1 1e5 1e7", "op"]
        for s in setup.sweeps:
            runs.append("dc " + " ".join(f"vrail{v}" if i % 4 == 0 else f"{v:.12g}" for i, v in enumerate(s)))
    elif part == "slopes":
        runs = ["op"] if sim == "ngspice" else [f"ac lin 1 {SLOWLY:g} {SLOWLY:g}"]
        for b, rails in enumerate(setup.biases):
            for name, turn in around(b) if sim == "ngspice" else [(b, 0)]:
                for t in range(count):
                    size, phase = DRIVE[t]
                    volts = voltage(rails, t) + STEP * (turn * cmath.rect(size, math.radians(phase))).real
                    out.append(f"vbias{name}_{t} bias{name}_{t} 0 dc {volts:.15g} ac {size} {phase}")
                for number, device in group:
                    for copy in device.probes():
                        place(number, device, copy, f"bias{name}_", name)
    elif part == "noise":
        # A source turns the current of a meter into the voltage that the analysis looks at.
        runs = []
        for b, (rails, _, driven) in enumerate(setup.noise):
            for t in range(count):
                out.append(f"vbias{b}_{t} bias{b}_{t} 0 {voltage(rails, t):.12g}" + (" ac 1" if t == driven else ""))
        for number, device, copy, b, t in listeners(kit, group):
            if t == setup.noise[b][1][0]:
                place(number, device, copy, f"bias{b}_", b)
            name = meter(number, copy, t, b)
            out.append(f"h{name[1:]} o{name[1:]} 0 {name} 1")
            runs.append(f"noise v(o{name[1:]}) vbias{b}_{setup.noise[b][2]} dec 1 1 1e9")
        saved = []
    elif part == "thermal":
        # The current of the first terminal, and its noise.
        for b, rails in enumerate(setup.rest):
            for t in range(count):
                out.append(f"vrest{b}_{t} rest{b}_{t} 0 {voltage(rails, t):.12g}" + (" ac 1" if t == 0 else ""))
        runs = ["ac dec 1 1 1e9"]
        for number, device in group:
            for copy, b in resting(kit, device):
                place(number, device, copy, f"rest{b}_", b)
                name = meter(number, copy, 0, b)
                out.append(f"h{name[1:]} o{name[1:]} 0 {name} 1")
                runs.append(f"noise v(o{name[1:]}) vrest{b}_0 dec 1 1 1e9")
        saved = []
    elif part == "heat":
        # Where no temperature is given, the last terminal hangs on nothing, and its voltage is the rise.
        runs = ["op"]
        for b, rails in enumerate(setup.warm):
            for t in range(count):
                out.append(f"vwarm{b}_{t} warm{b}_{t} 0 {voltage(rails, t):.12g}")
            for number, device in group:
                for copy in range(len(device.lines)):
                    line, last = device.lines[copy], len(device.terminals) - 1
                    nodes = [f"n{number}_{copy}_{t}b{b}" for t in range(last)]
                    for t, node in enumerate(nodes):
                        out.append(f"v{node[1:]} warm{b}_{t} {node} 0")
                        saved.append(f"i(v{node[1:]})")
                    rise = f"t{number}_{copy}b{b}"
                    if rises:
                        out.append(f"v{rise} {rise} 0 0")
                        line = kit.as_warm(line, rises[rise][0])
                    saved.append(f"v({rise})")
                    element, _, rest = line.replace("{n}", f"{number}_{copy}b{b}").partition(" ")
                    out.append(f"{element} {' '.join(nodes)} {rise} {rest}")
    else:
        for t in range(count):
            sine = setup.drive[t] if t < len(setup.drive) else None
            wave = f"sin({sine[0]:.12g} {sine[1]:.12g} {1 / setup.period:g} 0 0 {sine[2]})" if sine else "0"
            out.append(f"vrail{t} rail{t} 0 {wave}")
        for number, device in group:
            for copy in device.probes():
                place(number, device, copy, "rail")
        step = setup.period / STEPS
        runs = [f"tran {step:g} {setup.period:g} 0 {step:g}"]

    # The library comes after the devices: ngspice passes `m` on to a subcircuit
    # in a subcircuit only if it has not read their definitions yet.
    out += kit.models(corner, [d for _, d in group])
    out += [".save " + " ".join(saved[i:i + 50]) for i in range(0, len(saved), 50)]
    return "\n".join(out + statements(runs, sim) + [".end", ""]), runs


def statements(runs, sim):
    """The lines that make a simulator run these analyses and write the results."""
    if sim != "ngspice":
        return ["." + run for run in runs]
    noise = runs[0].startswith("noise")
    out = [".control"] + ["set appendwrite"] * noise
    for k, run in enumerate(runs):
        # Every noise analysis gives two plots, the spectrum and its integral.
        if noise:
            out += [run, f"setplot noise{2 * k + 1}", "write out0.raw onoise_spectrum inoise_spectrum"]
        else:
            out += [run, f"write out{k}.raw"]
    return out + ["quit", ".endc"]


def around(bias):
    """Four points around a bias, with their names: a step along the real part of DRIVE and one back, and the same
    along the imaginary part."""
    return [(f"{bias}a", 1), (f"{bias}b", -1), (f"{bias}c", -1j), (f"{bias}d", 1j)]


def resting(kit, device):
    """The copies of a device without current, each with the number of its voltages: every one of a resistor, and of a
    transistor those that the other parts look at."""
    copies = range(len(device.lines)) if device_class(kit, device) == "resistor" else device.probes()
    return [(copy, b) for copy in copies for b in range(len(kit.setups[device.setup].rest))]


def listeners(kit, group):
    """The noise analyses of a deck: device, copy, bias and terminal of each."""
    for number, device in group:
        for copy in device.probes():
            for b, (_, terminals, _) in enumerate(kit.setups[device.setup].noise):
                for t in terminals:
                    yield number, device, copy, b, t


def limit_files():
    """No file of a run gets longer than LONGEST_FILE.  Where the caller allows less, that stays the limit."""
    if resource:
        soft, hard = resource.getrlimit(resource.RLIMIT_FSIZE)
        allowed = [n for n in (soft, hard) if n != resource.RLIM_INFINITY]      # which is -1 on Linux
        resource.setrlimit(resource.RLIMIT_FSIZE, (min(allowed + [LONGEST_FILE]), hard))


def execute(command, cwd):
    with open(cwd / "log.txt", "w+") as log:
        try:
            code = subprocess.run(command, cwd=cwd, stdout=log, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                                  timeout=600).returncode
        except subprocess.TimeoutExpired:
            code = -1
    return code, (cwd / "log.txt").read_text(errors="replace")


def simulate(text, runs, sim, program, start, work):
    """The plots of a deck, one for each analysis, or the reason why there are none.

    What ngspice wrote is kept under a hash of the deck and of its start file."""
    names = ["out.raw"] if sim != "ngspice" else ["out0.raw"] if runs[0].startswith("noise") else \
            [f"out{k}.raw" for k in range(len(runs))]
    digest = hashlib.sha256((text + start).encode()).hexdigest()[:20]
    cwd = work / sim / digest
    keep = sim == "ngspice"
    if not (keep and (cwd / "done").exists()):
        cwd.mkdir(parents=True, exist_ok=True)
        for old in cwd.glob("*"):
            old.unlink()
        (cwd / "deck.cir").write_text(text)
        if sim == "ngspice":
            (cwd / ".spiceinit").write_text(start)
            if execute([program, "-b", "deck.cir"], cwd)[0] < 0:
                return "stopped before its end"         # by the time limit or from outside: nothing to keep
        else:
            code, log = execute([program, "run", "deck.cir", "--raw", "out.raw", "--quiet"], cwd)
            if code:
                return brief(log, cwd)
        (cwd / "done").write_text("")
    if not all((cwd / n).exists() for n in names):
        return brief((cwd / "log.txt").read_text(errors="replace"), cwd)
    plots = [p for n in names for p in rawfile.read(cwd / n)]
    if not keep:
        for n in names:
            (cwd / n).unlink()
    # The integral of a spectrum of noise is not compared.
    plots = [p for p in plots if "integrated" not in p.title.lower()]
    if len(plots) != len(runs):
        return f"{len(plots)} analyses of {len(runs)}"
    for asked, plot in zip(runs, plots):
        kind, *words = asked.split()
        if kind == "dc" and len(plot.axis) != points(words):
            return f"no solution after {len(plot.axis)} of {points(words)} points of a DC sweep"
        if kind == "tran" and not abs(plot.axis[-1] / float(words[1]) - 1) < 1e-6:
            return f"the transient ends at {plot.axis[-1]:.3g} s"
    return plots


def run(kit, sim, program, group, corner, temp, part, args, *more):
    """Plots of one run, or the reason why there are none."""
    text, runs = deck(kit, group, corner, temp, part, sim, *more)
    check = args.model_check or group[0][1].name in kit.with_model_check
    start = (kit.start.replace(NO_CHECK, "") if check else kit.start) + (NOISY if part == "noise" else "")
    return simulate(text, runs, sim, program, start, args.work)


def points(sweep):
    """The number of points of a DC sweep over one or two sources: name, start, stop and step of each."""
    count = 1
    for k in range(0, len(sweep), 4):
        start, stop, step = map(float, sweep[k + 1:k + 4])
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
    limit: float = 1.0          # that of this value, where not all values of a comparison have the same

    def add(self, value, where, limit=1.0):
        if value / limit > self.value / self.limit or value != value:
            self.value, self.where, self.limit = value, where(), limit


def size(device, copy):
    """What a device was asked to be, for messages."""
    return device.lines[copy].partition(" ")[2].partition(" ")[2] or "as is"


def currents(kit, number, device, reference, plots):
    """Largest relative difference of a terminal current at DC and in AC, and the
    largest current at DC."""
    setup = kit.setups[device.setup]
    dc, ac, current = Worst(), Worst(), 0.0
    terminals = range(len(device.terminals))
    for k, (ref, got) in enumerate(zip(reference, plots)):
        is_ac = k == 0
        if len(ref.axis) != len(got.axis):
            return Worst(float("nan"), f"{len(got.axis)} points of {len(ref.axis)} in analysis {k}"), ac, current
        copies = [(c, b) for c in device.probes() for b in range(len(setup.biases))] if is_ac else \
                 [(c, None) for c in range(len(device.lines))]
        for copy, bias in copies:
            names = [f"i({meter(number, copy, t, bias)})" for t in terminals]
            a, b = [ref.data[n] for n in names], [got.data[n] for n in names]
            parallel = float((re.search(r"\bm=(\d+)", device.lines[copy]) or [0, 1])[1])
            inside = parallel * kit.conductance(device, copy)
            settled = kit.settles(device) * parallel
            highest = max(abs(v) for s in setup.sweeps for k, v in enumerate(s) if k % 4)
            residue = settled + LAST_DIGIT * inside * highest
            for i in range(len(ref.axis)):
                if kit.beyond_reference(device, copy, *(("ac", bias) if is_ac else (k, ref.axis[i]))):
                    continue
                largest = max(abs(x[i]) for x in a)
                if not is_ac:
                    current = max(current, largest)
                for t in terminals:
                    x, y = a[t][i], b[t][i]
                    if not (abs(x) < float("inf") and abs(y) < float("inf")):
                        difference = float("nan") if x == x or y == y else 0.0
                    else:
                        whole = largest if is_ac else max(abs(x), abs(y))
                        slack = largest * AC_ROUNDING + LAST_DIGIT * inside if is_ac else largest * ROUNDING + residue
                        # Where rounding is no excuse, the difference counts in full.
                        excess = abs(x - y) - (slack if slack > whole * DC_LIMIT else 0)
                        difference = excess / whole if excess > 0 else 0.0

                    def where():
                        at = f"bias {bias}, {ref.axis[i]:.3g} Hz" if is_ac else f"analysis {k}, point {i}"
                        return f"terminal {device.terminals[t]}, {size(device, copy)}, {at}: {x:.10g} and {y:.10g}"
                    (ac if is_ac else dc).add(difference, where)
    return dc, ac, current


def slopes(kit, number, device, reference, plots):
    """Largest difference between a current in slow AC and the slope of the DC currents of the reference, relative to
    the largest slope of the device at that bias."""
    worst = Worst()
    setup = kit.setups[device.setup]
    terminals = range(len(device.terminals))
    for copy in device.probes():
        parallel = float((re.search(r"\bm=(\d+)", device.lines[copy]) or [0, 1])[1])
        for bias, rails in enumerate(setup.biases):
            at = lambda name, t: reference[0].data[f"i({meter(number, copy, t, name)})"][0]
            a = []
            for t in terminals:
                up, down, up_i, down_i = (at(name, t) for name, _ in around(bias))
                a.append(complex(up - down, up_i - down_i) / (2 * STEP))
            b = [plots[0].data[f"i({meter(number, copy, t, bias)})"][0] for t in terminals]
            whole = max(abs(x) for x in a)
            inside = parallel * kit.conductance(device, copy)
            slack = (kit.settles(device) * parallel + LAST_DIGIT * inside * max(map(abs, rails))) / STEP
            for t, x, y in zip(terminals, a, b):
                excess = abs(x - y) - (slack if slack > whole * SLOPE_LIMIT else 0)
                worst.add(excess / whole if excess > 0 else 0.0 if excess <= 0 else float("nan"), lambda: (
                    f"terminal {device.terminals[t]}, {size(device, copy)}, bias {bias}: {x:.8g} and {y:.8g}"))
    return worst


def noises(kit, number, device, group, reference, plots):
    """Largest relative difference of the noise density of a current, from 1 Hz to 1 GHz."""
    worst = Worst()
    # The run of the reference holds the analyses of the whole group.
    mine = [plot for listener, plot in zip(listeners(kit, group), reference) if listener[0] == number]
    for (_, _, copy, bias, t), ref, got in zip(listeners(kit, [(number, device)]), mine, plots):
        a, b = ref.data["onoise_spectrum"], got.data["onoise_spectrum"]
        if len(a) != len(b):
            return Worst(float("nan"), f"{len(b)} frequencies of {len(a)}")
        if kit.beyond_reference(device, copy, "noise", bias):
            continue
        if device_class(kit, device) == "diode":
            # ngspice counts what flows through `gmin`, which is there for the solver, as shot noise of the diode.
            # Sumac does not, so it is added here.  The other way round nothing would be left but rounding.  It is there
            # once, whatever `m` is.
            rails = kit.setups[device.setup].noise[bias][0]
            solver = 2 * CHARGE * float(re.search(r"gmin=(\S+)", options_of(kit, device, "noise"))[1]) * abs(rails[0] - rails[1])
            b = [math.sqrt(y * y + solver) for y in b]
        if not any(a) and not any(b):
            worst.add(math.nan, lambda: f"{size(device, copy)}, bias {bias}: no noise in either program")
        for f, x, y in zip(ref.axis, a, b):
            difference = abs(x - y) / max(abs(x), abs(y)) if x != y else 0.0
            worst.add(difference, lambda: f"terminal {device.terminals[t]}, {size(device, copy)}, bias {bias}, "
                                          f"{f:.3g} Hz: {x:.6g} and {y:.6g}")
    return worst


def thermal(kit, number, device, temp, plots):
    """Largest relative difference between the noise power of a device without current and what its admittance says.

    A junction to the well or the substrate conducts at 0 V and has noise there: that of both directions.

    The rule holds for the channel of a transistor, too, but not for the charges of the model, which it shares out
    between the terminals.  So a transistor is looked at only at 1 Hz, where they do not count."""
    worst = Worst()
    kind = device_class(kit, device)
    resistor, (below, above) = kind == "resistor", kit.thermal_limit[kind]
    # As many plots as analyses is what `simulate` gives or nothing.
    for (copy, b), noise in zip(resting(kit, device), plots[1:]):
        if kit.beyond_reference(device, copy, "thermal", b):
            continue
        warmer = re.search(r" dtemp=(-?[\d.]+)", device.lines[copy])
        kelvin = 273.15 + temp + (float(warmer[1]) if warmer else 0)
        current = [plots[0].data[f"i({meter(number, copy, t, b)})"] for t in range(len(device.terminals))]
        density = noise.data["onoise_spectrum"]
        if len(density) != len(plots[0].axis):
            return Worst(math.nan, f"{len(density)} frequencies of {len(plots[0].axis)}")
        for f, y, x in zip(plots[0].axis, current[0], density):
            if f > 1 and not resistor:
                break
            made = x * x / (4 * BOLTZMANN * kelvin)
            where = lambda: f"{size(device, copy)}, {f:.3g} Hz: {x:.6g} A/sqrt(Hz) for {y.real:.6g} S"
            if y.real > 0:
                worst.add(1 - made / y.real, where, below)
                worst.add(made / y.real - 1, where, above)
            elif not made == y.real == 0:       # what consists of capacitors alone conducts nothing and is silent
                worst.add(math.nan, where)
    return worst


def heat(number, device, bias_count, hot, cold):
    """Largest difference of a terminal current between a transistor that heats itself and one that is as warm,
    relative to the largest current of the transistor."""
    worst = Worst()
    for copy in range(len(device.lines)):
        for b in range(bias_count):
            names = [f"i(v{number}_{copy}_{t}b{b})" for t in range(len(device.terminals) - 1)]
            most = max(abs(cold[0].data[name][0]) for name in names)
            rise = hot[0].data[f"t{number}_{copy}b{b}"][0]
            for t, name in enumerate(names):
                x, y = hot[0].data[name][0], cold[0].data[name][0]
                worst.add(abs(x - y) / most if most else math.nan,
                          lambda: f"terminal {device.terminals[t]}, {size(device, copy)}, bias {b}, "
                                  f"{rise:.4g} K: {x:.10g} and {y:.10g}")
    return worst


def transported(time, current, samples):
    """The charge that has gone by at each of the samples, with a straight line between the points of a run."""
    charge = [0.0]
    for k in range(1, len(time)):
        charge.append(charge[-1] + 0.5 * (current[k] + current[k - 1]) * (time[k] - time[k - 1]))
    out = []
    for t in samples:
        k = max(1, min(len(time) - 1, bisect.bisect_left(time, t)))
        h, s = time[k] - time[k - 1], t - time[k - 1]
        out.append(charge[k - 1] + current[k - 1] * s + (current[k] - current[k - 1]) * s * s / (2 * h))
    return out


def charges(kit, number, device, reference, plots):
    """Largest difference of the charge that has gone through a terminal, relative
    to the most that has gone through it at any time."""
    worst = Worst()
    samples = [kit.setups[device.setup].period * k / SAMPLES for k in range(1, SAMPLES + 1)]
    for copy in device.probes():
        both = []
        for t in range(len(device.terminals)):
            name = f"i({meter(number, copy, t)})"
            both.append([transported(p.axis, p.data[name], samples) for p in (reference[0], plots[0])])
        most = [max(abs(q) for q in a) for a, _ in both]
        for t, (a, b) in enumerate(both):
            # A terminal that carries next to nothing shows the rounding of the others.
            whole = max(most[t], kit.charge_share * max(most))
            for at, x, y in zip(samples, a, b):
                difference = abs(x - y) / whole if x != y else 0.0
                worst.add(difference, lambda: f"terminal {device.terminals[t]}, {size(device, copy)}, "
                                              f"{at:.3g} s: {x:.6g} and {y:.6g} C, at most {most[t]:.6g} C")
    return worst


@dataclass
class Row:
    device: object
    corner: str
    temp: float
    ngspice: str = ""           # why it does not load, or nothing
    sumac: str = ""
    current: float = 0.0        # the largest at DC, to show that the device was on
    dc: Worst = None
    ac: Worst = None
    slopes: Worst = None
    noise: Worst = None
    thermal: Worst = None
    charge: Worst = None
    heat: Worst = None


def chunks(kit, numbered, limit):
    """Groups of one setup with at most `limit` elements in a run."""
    by_setup = {}
    for item in numbered:
        by_setup.setdefault((item[1].setup, item[1].name in kit.with_model_check), []).append(item)
    for items in by_setup.values():
        group, size = [], 0
        for item in items:
            if group and size + len(item[1].lines) > limit:
                yield group
                group, size = [], 0
            group.append(item)
            size += len(item[1].lines)
        yield group


def check_group(kit, group, corner, temp, part, args):
    """Fills in one part of the comparison for the devices of a group."""
    # With many devices in a deck, one of them can keep all from converging.
    reference = [] if part in WITHOUT_REFERENCE else run(kit, "ngspice", args.ngspice, group, corner, temp, part, args)
    if isinstance(reference, str) and len(group) > 1:
        half = len(group) // 2
        return [row for g in (group[:half], group[half:]) for row in check_group(kit, g, corner, temp, part, args)]
    rows = []
    for number, device in group:
        row = Row(device, corner, temp)
        plots = run(kit, "sumac", args.sumac, [(number, device)], corner, temp, part, args)
        row.ngspice = reference if isinstance(reference, str) else ""
        row.sumac = plots if isinstance(plots, str) else ""
        if row.ngspice or row.sumac:
            pass
        elif part == "currents":
            row.dc, row.ac, row.current = currents(kit, number, device, reference, plots)
            if all(kit.beyond_reference(device, copy, "ac", b) for copy in device.probes()
                   for b in range(len(kit.setups[device.setup].biases))):
                row.ac = None       # nothing was compared
        elif part == "slopes":
            row.slopes = slopes(kit, number, device, reference, plots)
        elif part == "noise":
            row.noise = noises(kit, number, device, group, reference, plots)
        elif part == "thermal":
            row.thermal = thermal(kit, number, device, temp, plots)
        elif part == "heat":
            cold = run(kit, "sumac", args.sumac, [(number, device)], corner, temp, part, args, plots[0].data)
            row.sumac = cold if isinstance(cold, str) else ""
            row.heat = None if row.sumac else heat(number, device, len(kit.setups[device.setup].warm), plots, cold)
        else:
            row.charge = charges(kit, number, device, reference, plots)
        rows.append(row)
    names = ", ".join(d.name.replace(kit.prefix, "") for _, d in group)[:100]
    print(f"{corner} {temp:g} C{'' if part == 'currents' else ', ' + part}: {names}", file=sys.stderr)
    return rows


def merged(rows):
    """One row for every device, corner and temperature, with all its parts."""
    whole = {}
    for r in rows:
        first = whole.setdefault((r.device.name, r.corner, r.temp), r)
        first.ngspice, first.sumac = first.ngspice or r.ngspice, first.sumac or r.sumac
        first.current = max(first.current, r.current)
        for part in ("dc", "ac", *PARTS[1:]):
            setattr(first, part, getattr(first, part) or getattr(r, part))
    return list(whole.values())


def points_file(kit, args):
    """The operating points of a description with the terminal currents that ngspice gives there, one in a line."""
    out = [f"* {kit.title}: currents of the terminals in ngspice 47, by kit.py --points.  Do not edit.",
           "* temperature, voltages and currents in the order of the terminals; the line of the transistor"]
    for temp in kit.temps:
        text, saved, asked = [f"points at {temp:g} C", f".options {OPTIONS} gmin={kit.gmin} temp={temp:g}"], [], []
        for device in kit.devices():
            for copy, rails in kit.points(device, temp):
                n = len(asked)
                text += [f"v{n}_{t} n{n}_{t} 0 {volts:.12g}" for t, volts in enumerate(rails)]
                saved += [f"i(v{n}_{t})" for t in range(len(rails))]
                element, _, rest = device.lines[copy].replace("{n}", str(n)).partition(" ")
                text.append(f"{element} {' '.join(f'n{n}_{t}' for t in range(len(rails)))} {rest}")
                asked.append((rails, rest))
        text += kit.models(kit.main_corner, kit.devices())
        text += [".save " + " ".join(saved[i:i + 50]) for i in range(0, len(saved), 50)]
        plots = simulate("\n".join(text + statements(["op"], "ngspice") + [".end", ""]), ["op"], "ngspice", args.ngspice,
                         kit.start, args.work)
        if isinstance(plots, str):
            sys.exit(plots)
        for n, (rails, rest) in enumerate(asked):
            currents = [plots[0].data[f"i(v{n}_{t})"][0] for t in range(len(rails))]
            out.append(" ".join([f"{temp:g}", *(f"{v:.12g}" for v in rails), *(f"{i:.12e}" for i in currents), rest]))
    return "\n".join(out + [""])


class NotHere(LookupError):
    """A kit is missing that nobody has asked for by its place."""


def find(name, library):
    """The description of a kit, with its files, or the reason why there is none."""
    if name in ("kit", "describe") or not (HERE / f"{name}.py").exists() or name.startswith("test_"):
        raise LookupError(f"no description {name}.py")
    kit = importlib.import_module(name).Description
    named = library or os.environ.get(kit.variable)
    root = Path(os.environ.get("SUMAC_REFEREE_ROOT") or HERE.parent.parent.parent)
    places = [Path(named)] if named else [root / place for place in kit.standard]
    found = next((path for path in map(kit.find, places) if path), None)
    if not found:
        # One variable can name a folder that has all that a smaller description of the same kit needs, and no more.
        named = named and not any(kit.smaller and (path / kit.smaller).exists() for path in places)
        raise (LookupError if named else NotHere)(f"{kit.title} is not at {' or '.join(map(str, places))}; name its "
                                                  f"files with --library or {kit.variable}")
    return kit(found)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--kit", default="sky130", help="the name of a description: sky130, gf180, classic, vbic, ihp_hbt or ihp")
    p.add_argument("--library", type=Path, help="where the files of the kit are")
    p.add_argument("--ngspice", default=os.environ.get("SUMAC_NGSPICE", "ngspice"))
    p.add_argument("--sumac", required=True, type=lambda f: str(Path(f).resolve()))
    p.add_argument("--work", type=lambda f: Path(f).resolve(), default=HERE / "_work")
    p.add_argument("--table", type=Path)
    p.add_argument("--only", default="")
    p.add_argument("--jobs", type=int, default=4)
    p.add_argument("--verbose", action="store_true", help="print a line for every check")
    p.add_argument("--corners", help="default: all of the kit")
    p.add_argument("--temps", help="default: those of the description")
    p.add_argument("--parts", help=f"of {', '.join(PARTS)}; default: those of the description")
    p.add_argument("--points", type=Path, help="write what ngspice says of the points of the description, and stop")
    p.add_argument("--model-check", action="store_true",
                   help="leave out `set ng_nomodcheck`, with which some kits run ngspice")
    args = p.parse_args()
    try:
        kit = find(args.kit, args.library)
    except NotHere as error:
        print(f"skipped: {error}")
        return SKIPPED
    except LookupError as error:
        sys.exit(str(error))
    parts = args.parts.split(",") if args.parts else kit.parts
    if unknown := set(parts) - set(PARTS):
        sys.exit(f"no part {', '.join(sorted(unknown))}")
    limit_files()

    if args.points:
        args.points.write_text(points_file(kit, args))
        return 0
    everything = list(enumerate(kit.devices()))
    numbered = [(n, d) for n, d in everything if d.setup and args.only in d.name]
    jobs = []
    for corner in args.corners.split(",") if args.corners else kit.corners:
        for temp in (float(t) for t in args.temps.split(",")) if args.temps else kit.temps:
            chosen = [i for i in numbered if kit.tested(i[1], corner, temp)]
            for part in parts:
                fit = [i for i in chosen if takes(kit, i[1], part)]
                jobs += [(kit, group, corner, temp, part, args) for group in chunks(kit, fit, 90)]
    with ThreadPoolExecutor(args.jobs) as pool:
        rows = merged(r for part in pool.map(lambda j: check_group(*j), jobs) for r in part)
    return report(kit, rows, [d for _, d in everything if not d.setup], args)


def device_class(kit, device):
    return kit.setups[device.setup].kind


def takes(kit, device, part):
    """Whether a part of the comparison is for this device."""
    needs = {"currents": "rails", "slopes": "biases", "noise": "noise", "thermal": "rest", "charge": "drive", "heat": "warm"}[part]
    classes, without = {"noise": (kit.noise_limit, kit.no_noise),
                        "thermal": (kit.thermal_limit, kit.no_thermal)}.get(part, (None, ()))
    return (bool(getattr(kit.setups[device.setup], needs)) and device.name not in without
            and (classes is None or device_class(kit, device) in classes))


def verdict(kit, row):
    """Why a row fails, or nothing.  Without a reference Sumac still has to run the device, and what needs none counts."""
    if row.ngspice and row.device.name not in kit.no_reference:
        return "ngspice refuses: " + row.ngspice
    if row.sumac:
        return "Sumac refuses: " + row.sumac
    for what, worst, limit in (("DC", row.dc, kit.dc_limit or DC_LIMIT), ("AC", row.ac, kit.ac_limits(row.device)),
                               ("slopes", row.slopes, SLOPE_LIMIT), ("noise", row.noise, kit.noise_limits(row.device)),
                               ("thermal", row.thermal, row.thermal and row.thermal.limit),
                               ("charge", row.charge, kit.own_charge_limit.get(row.device.name, kit.charge_limit or CHARGE_LIMIT)),
                               ("heat", row.heat, HEAT_LIMIT)):
        if worst and not worst.value <= limit:
            return f"{what} differs by {worst.value:.1e}: {worst.where}"
    return ""


def report(kit, rows, skipped, args):
    bad = without = 0
    lacking = {}
    for r in rows:
        problem = verdict(kit, r)
        bad += bool(problem)
        if r.ngspice and not problem:       # It was compared with nothing, so it has not passed.
            if file := kit.missing.get(r.device.name):
                lacking.setdefault(file, []).append(r.device.name.replace(kit.prefix, ""))
            else:
                without += 1
        if problem or args.verbose:
            values = [f"DC {r.dc.value:.1e}"] if r.dc else []
            values += [f"AC {r.ac.value:.1e} ({r.ac.where})"] if r.ac else []
            values += [f"{part} {worst.value:.1e} ({worst.where})" for part in PARTS[1:] if (worst := getattr(r, part))]
            if problem and args.verbose:
                values.insert(0, problem)
            print(f"{r.corner} {r.temp:g} C {r.device.name.replace(kit.prefix, '')}: "
                  f"{problem and not args.verbose and problem or ', '.join(values) or 'no reference'}")
    for d in skipped:
        print(f"not tested: {d.name}: {d.note}")
    passed = len(rows) - bad - without - sum(map(len, lacking.values()))
    bad += len(skipped)
    for file, names in lacking.items():
        print(f"not compared: {', '.join(dict.fromkeys(names))}: {kit.no_file[file]}")
    nothing = bool(rows) and not bad and not passed         # which is no success
    if nothing:
        print("skipped: ngspice has a result for none of them" + "".join(f": no {file}" for file in lacking))
    print(f"{passed} of {len(rows)} checks pass" + (f", {bad} bad" if bad else "")
          + (f", {without} without a reference" if without else "")
          + "".join(f", {len(names)} not compared: no {file}" for file, names in lacking.items()))
    if args.table:
        args.table.write_text(table(kit, rows))
    return SKIPPED if nothing else 1 if bad or not rows else 0


def table(kit, rows):
    """The rows as markdown, one line for each device."""
    # The temperatures of the main corner in order, then the other corners.
    label = lambda r: f"{r.temp:g} C" if r.corner == kit.main_corner else r.corner
    order = lambda r: (r.corner != kit.main_corner, r.corner if r.corner != kit.main_corner else "", r.temp)
    labels = list(dict.fromkeys(label(r) for r in sorted(rows, key=order)))
    show = lambda v: "0" if v == 0 else "< 1e-9" if v < 1e-9 else f"{v:.0e}"
    by_device = {}
    for r in rows:
        by_device.setdefault(r.device.name, []).append(r)
    out = [(HERE / kit.table).with_suffix(".head.md").read_text().rstrip(), ""]
    checks = [r for r in rows if not verdict(kit, r) and not r.ngspice]
    out.append(f"{len(by_device)} devices, {len(rows)} checks: {len(checks)} pass, "
               f"{sum(bool(verdict(kit, r)) for r in rows)} fail, "
               f"{sum(r.ngspice != '' and not verdict(kit, r) for r in rows)} without reference.")
    for name in ("MOSFET", "bipolar", "diode", "resistor", "capacitor"):
        found = {n: rs for n, rs in by_device.items() if device_class(kit, rs[0].device) == name}
        if not found:
            continue
        used = [l for l in labels if any(label(r) == l for rs in found.values() for r in rs)]
        # What a transient or a noise analysis found has a column only if the class had one.
        extra = [part for part in PARTS[1:] if any(getattr(r, part) for rs in found.values() for r in rs)]
        heads = ["device", "ngspice", "Sumac", "current"] + ["DC " + l for l in used] + ["AC"] + extra
        out += ["", f"## {name[0].upper() + name[1:]}s", ""]
        out += ["| " + " | ".join(heads) + " |", "|" + " --- |" * len(heads)]
        for device, rs in sorted(found.items()):
            tested = [r for r in rs if r.dc]
            loads = lambda reasons: "no" if any(reasons) else "yes"
            cells = [device.replace(kit.prefix, ""), loads(r.ngspice for r in rs), loads(r.sumac for r in rs),
                     f"{max(r.current for r in tested):.0e}" if tested else ""]
            for l in used:
                here = [r for r in rs if label(r) == l]
                values = [r.dc.value for r in here if r.dc]
                bad = " **bad**" if any(verdict(kit, r) for r in here) else ""
                cells.append((show(max(values)) if values else "") + bad)
            for part in ["ac"] + extra:
                values = [getattr(r, part).value for r in rs if getattr(r, part)]
                cells.append(show(max(values)) if values else "")
            out.append("| " + " | ".join(cells) + " |")
    return "\n".join(out + [""])


if __name__ == "__main__":
    sys.exit(main())
