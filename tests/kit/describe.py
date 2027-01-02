# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""What a description of a kit is made of.

kit.py compares every device of a kit in ngspice and in Sumac.  What it has to know about a kit stands in one file
with the name of the kit, sky130.py or gf180.py: a class `Description`, derived from Kit below.  It says where the
files lie, which corners and temperatures there are, what to build of every device, on which voltages it hangs, what
ngspice needs and cannot do, and how far the results may lie apart.  A further kit needs one more such file, a
NAME.head.md with the text above its table, and nothing else.
"""
import re
from dataclasses import dataclass, field
from pathlib import Path

CONDUCTANCE = 0.2           # siemens, for a device about which nothing is known
WIRES = 200                 # the plates of a capacitor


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
    given: dict = field(default_factory=dict)    # the parameters of a global model


def logical(lines):
    """The lines of a netlist, continuations joined and comments left out."""
    out = []
    for line in lines:
        text = line.strip()
        if text.startswith("+") and out:
            out[-1] += " " + text[1:]
        elif text and not text.startswith("*"):
            out.append(text)
    return out


def section(path, name):
    """The lines between `.lib name` and `.endl`."""
    text = path.read_text(errors="replace").splitlines()
    start = next(i for i, l in enumerate(text) if re.match(rf"\s*\.lib\s+{name}\s*$", l, re.I))
    stop = next(i for i in range(start, len(text)) if text[i].strip().lower().startswith(".endl"))
    return text[start + 1:stop]


def read_library(path, corner):
    """The subcircuits and the global models of one section of a library, by name."""
    subckts, models = {}, {}

    def read(lines, base):
        inside = None
        for line in logical(lines):
            low = line.lower()
            if m := re.match(r"\.inc(?:lude)?\s+[\"']?([^\"'\s]+)", line, re.I):
                file = base / m.group(1)
                read(file.read_text().splitlines(), file.parent)
            elif m := re.match(r"\.lib\s+[\"']?([^\"'\s]+)[\"']?\s+(\S+)", line, re.I):
                file = base / m.group(1)
                read(section(file, m.group(2)), file.parent)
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
                    models[words[1]] = Definition(words[1], kinds={kind}, given=given)
                    continue
                inside.kinds.add(kind)
                for r in ("rbpb", "rbpd", "rbps", "rbdb", "rbsb"):
                    if number(given.get("rbodymod")) == 1 and r in given:
                        inside.conductance = max(inside.conductance, 1 / max(number(given[r]), 1e-3))
                if number(given.get("rdsmod")) == 1:
                    # Diffusions without resistance count as 0.001 ohm.
                    inside.conductance = 1000.0
                if size := limits(given):
                    inside.bins.append(size)
            elif inside and low.startswith(".param"):
                # Later parameters are often computed; only plain sizes matter.
                for k, v in assignments(low).items():
                    inside.defaults.setdefault(k, v)
            elif inside:
                inside.calls |= set(low.split()[1:])
                inside.passes_w |= bool(re.search(r"\bw\s*=\s*[{']?w\b", low))

    read(section(path, corner), path.parent)
    for d in subckts.values():
        d.calls &= subckts.keys() - {d.name}
    return subckts, models


def limits(given):
    """The sizes that a model card covers, if it says so."""
    size = [given.get(k) for k in ("lmin", "lmax", "wmin", "wmax")]
    return None if None in size else tuple(float(v) for v in size)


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
    kind: str                   # the class: MOSFET, bipolar, diode, resistor or capacitor
    rails: list                 # voltage of each rail at the operating point
    sweeps: list                # (rail, start, stop, step[, rail, start, stop, step])
    biases: list                # rail voltages for AC
    noise: list = ()            # (rail voltages, terminals whose current is looked at, rail with the input)
    drive: list = ()            # (offset, amplitude, phase) of the sine on each rail in a transient
    period: float = 1e-9        # of these sines, seconds
    rest: list = ()             # rail voltages with which the device conducts, but has no voltage across it
    warm: list = ()             # rail voltages at which a transistor that heats itself is held against one as warm


@dataclass
class Device:
    name: str
    setup: str                  # key into the setups
    lines: list                 # descriptions, with {n} for the number
    terminals: list
    conductance: float = CONDUCTANCE
    note: str = ""
    sections: tuple = ()        # where the kit keeps it, for a kit of many sections
    picked: list = None         # the lines that also get AC, noise and a transient

    def probes(self):
        """By default the first and the last of the sizes, and the last variant."""
        n = len(self.lines)
        return self.picked or sorted({0, n // 2, n - 1})


def mosfet_setup(sign, vd, vg):
    s = lambda *v: [sign * x if x else 0.0 for x in v]

    # Only the drain of a high-voltage device stands more than 11 V.
    vs = min(vd, 9)

    def sweep(rail, a, b, n):
        return (rail, sign * a, sign * b, sign * (b - a) / n)
    return Setup(
        "MOSFET",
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
                s(0, -0.2 * vg, 0, -0.05, 0), s(-0.3 * vd, 0.6 * vg, 0, -0.35 * vd, -0.35 * vd)],
        # The current of the drain: saturated, as a switch, at a moderate gate voltage, and barely on.
        noise=[(s(vd, vg, 0, 0, 0), [0], 1), (s(0.05 * vd, vg, 0, 0, 0), [0], 1),
               (s(vd / 2, 0.45 * vg, 0, -0.3, 0), [0], 1), (s(vd / 2, 0.2 * vg, 0, 0, 0), [0], 1)],
        # The gate switches on and off while the drain falls and rises again, as in an inverter; the body moves too.
        drive=[(sign * vd / 2, sign * vd / 2, 90), (sign * vg / 2, sign * vg / 2, -90), None,
               (sign * -0.25, sign * 0.25, 90), None],
        rest=[s(0, vg, 0, 0, 0)])


class Kit:
    """The parts of a description, with what most kits have in common."""
    title = ""                  # as in a sentence
    variable = ""               # the environment variable that says where the files are
    standard = ()               # where they are otherwise, below SUMAC_REFEREE_ROOT
    prefix = ""                 # begins the name of every device; the tables leave it out
    table = ""                  # the table with the results; the text above it is in the same name with .head.md
    main_corner, main_temp = "", 27.0
    corners, temps = (), ()
    parts = ("currents", "thermal")     # what is compared by default, of the parts that kit.py has
    start = "set ngbehavior=hsa\nset num_threads=1\noption noinit\n"    # the start file of ngspice
    setups = {}
    gmin = "1e-12"              # what both programs put in parallel with junctions
    # The other options of both programs, by part, where they are not those of kit.py. They name a gmin of their own.
    options = {}
    own_options = {}            # the same for devices with options of their own, by name; all of one setup have the same
    smaller = ""                # a file that a folder has which `variable` may name though it lacks most of this kit
    own_charge_limit = {}       # devices with a limit of their own for the part `charge`, and why
    # Largest relative difference of an AC current that passes, relative to the largest current of the device.
    ac_limit = {}
    own_ac_limit = {}           # devices with a limit of their own there, and why
    # Largest relative difference of a noise density, in A/sqrt(Hz), that passes.  The classes that are not here are
    # not compared.
    noise_limit = {}
    own_noise_limit = {}        # devices with a limit of their own there, and why
    # By what part the noise power of a device without current may be below and above what its admittance says.  The
    # classes that are not here are not compared.  1e-6 is for the constants, see BOLTZMANN in kit.py.
    thermal_limit = {"resistor": (1e-6, 1e-6)}
    dc_limit = None             # of a current at DC, if it is not that of kit.py
    charge_share = 1e-9         # of the largest charge of a device: what a terminal with less is measured against
    charge_limit = None         # of a charge that has gone through a terminal, if it is not that of kit.py
    # ngspice stops when the currents move by less than `abstol` in an iteration, so its last digits below a part of
    # that mean nothing.
    settled = 2e-13
    no_reference = {}           # what ngspice itself cannot run, and why
    missing = {}                # of these, what it could run if this machine had a certain file: the name of the file
    no_file = {}                # the name of such a file: how to get it, and where it is looked for
    no_noise = {}               # devices whose noise ngspice does not have right, and why
    no_thermal = {}             # devices whose model has its own idea of the noise without current, and why
    with_model_check = set()    # devices for which `set ng_nomodcheck` is left out of the start file

    def __init__(self, path):
        self.path = Path(path).resolve()

    @classmethod
    def find(cls, path):
        """The kit's files at a place that somebody named, or None."""
        return path if path.exists() else None

    def devices(self):
        """What to build of every device of the library."""
        raise NotImplementedError

    def tested(self, device, corner, temp):
        """Whether a device is compared at these conditions."""
        return True

    def models(self, corner, devices):
        """The lines of a deck that load the cards of these devices."""
        raise NotImplementedError

    def options_of(self, device, part):
        """The options of both programs for this device in this part, or None for those of kit.py."""
        return self.own_options.get(device.name, self.options).get(part)

    def ac_limits(self, device):
        """What an AC current of this device may differ by."""
        return self.own_ac_limit.get(device.name) or self.ac_limit.get(self.setups[device.setup].kind)

    def settles(self, device):
        """The current that counts as zero in one parallel device."""
        return self.settled

    def conductance(self, device, copy):
        """The largest conductance inside one device, siemens."""
        # `nrd` stands for some 0.2 ohm in the diffusions.
        return max(device.conductance, 5 if "nrd=" in device.lines[copy] else 0)

    def reference_lines(self, device, line, part):
        """The device lines that ngspice gets, all between the same nodes.  Others than Sumac only where ngspice is
        wrong about this one and right about others that are the same device."""
        # ngspice forgets the multiplier in the noise of a resistor with an equation.
        return singly(line) if part == "noise" and self.setups[device.setup].kind == "resistor" else [line]

    def noise_limits(self, device):
        """What a noise density of this device may differ by."""
        return self.own_noise_limit.get(device.name) or self.noise_limit.get(self.setups[device.setup].kind)

    def as_warm(self, line, rise):
        """The line of a transistor that heats itself, turned into one that does not and is `rise` kelvins warmer."""
        raise NotImplementedError

    def beyond_reference(self, device, copy, analysis, at):
        """Whether ngspice is wrong at this point of an analysis: a voltage in the DC sweep with that number, or a bias
        point of "ac" or "noise".  With "thermal", whether the kit itself keeps the noise from being right."""
        return False


def singly(line):
    """As many lines without a multiplier as the multiplier of this one says."""
    given = re.search(r" m=(\d+)", line)
    return [line.replace(given[0], "")] * int(given[1]) if given else [line]
