# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""The open 180 nm kit of GlobalFoundries, GF180MCU, for kit.py.

Its ngspice files come from the foundry's repository globalfoundries-pdk-libs-gf180mcu_fd_pr (models/ngspice) or from
open_pdks and ciel, which install them as libs.tech/ngspice, until 2025 with the ending .ngspice.  Each class of
devices has its own sections: `typical` for the transistors, `bjt_typical` for the bipolars, and so on.

Every subcircuit and every diode card that a section brings is a device.  A transistor is built at the centre of every
size bin of its cards, on every corner where bins meet, at the far ends of the sizes that are covered, and with
several fingers, a multiplier and given diffusions.
"""
import re

from describe import WIRES, Device, Kit, Setup, limits, mosfet_setup, number, read_library

MAIN, HIGH_VOLTAGE = "sm141064", "smbb000149"
TRANSISTORS = ((MAIN, "{}"),)
# The sections that bring devices; {} is the corner.  `cap_mim` needs the corner parameters of the newer
# capacitors, and no other section of the kit names it.
SECTIONS = [TRANSISTORS, ((HIGH_VOLTAGE, "{}"),), ((MAIN, "bjt_{}"),), ((MAIN, "diode_{}"),), ((MAIN, "res_{}"),),
            ((MAIN, "moscap_{}"),), ((MAIN, "mimcap_{}"),), ((MAIN, "mimcap_{}"), (MAIN, "cap_mim"))]

SETUPS = {}
for _name, _volts in (("03v3", 3.3), ("05v0", 5), ("06v0", 6), ("10v0", 10)):
    SETUPS["n" + _name] = mosfet_setup(1, _volts, _volts)
    SETUPS["p" + _name] = mosfet_setup(-1, _volts, _volts)
for _name, _s in (("npn", 1), ("pnp", -1)):
    SETUPS[_name] = Setup(
        "bipolar", [2 * _s, 0.7 * _s, 0, 0],
        [(1, 0.2 * _s, 0.9 * _s, 0.05 * _s, 0, 0.1 * _s, 3.1 * _s, 1.5 * _s),
         (0, 0, 6 * _s, 0.5 * _s, 1, 0.6 * _s, 0.8 * _s, 0.1 * _s), (2, -0.1 * _s, 3 * _s, 0.31 * _s),
         (1, -3 * _s, 0.6 * _s, 0.6 * _s, 0, 0, 1 * _s, 1 * _s)],
        [[2 * _s, 0.7 * _s, 0, 0], [0.1 * _s, 0.8 * _s, 0, 0], [3 * _s, 0, 0, 0]],
        noise=[([2 * _s, 0.7 * _s, 0, 0], [0, 1], 1), ([0.1 * _s, 0.8 * _s, 0, 0], [0, 1], 1)],
        drive=[(1.6 * _s, 1.4 * _s, 90), (0.4 * _s, 0.4 * _s, -90), None, None])


def diode_setup(breakdown):
    """Anode and cathode.  In reverse to a third beyond the breakdown voltage of the card.  The transient ends at 0 V:
    in forward bias the charge of the sidewall in ngspice is not the integral of its own capacitance.  No bias is 0 V:
    the root in the formula of the knee current begins there, and a step to both sides does not give the slope."""
    return Setup("diode", [-1, 0], [(0, -breakdown * 4 / 3, 1, (breakdown * 4 / 3 + 1) / 32), (0, 0.3, 0.9, 0.05)],
                 [[-3, 0], [0.1, 0], [0.6, 0]], noise=[([0.6, 0], [0], 0), ([-3, 0], [0], 0)],
                 drive=[(-1.5, 1.5, -90), None])


def resistor_setup(low, high):
    """The voltages that the junction below the resistor allows; the third terminal is what lies under it."""
    v = high / 5
    return Setup("resistor", [v, 0, 0], [(0, low, high, (high - low) / 16, 2, min(-v, 0), max(-v, 0), abs(v)),
                                         (1, 0, 3 * v, v)], [[v, 0, 0], [3 * v, 0, 0]],
                 noise=[([v, 0, 0], [0], 0), ([3 * v, 0, 0], [0], 0)], drive=[(v, v, -90), None, None],
                 rest=[[0, 0, 0]])


SETUPS["resistor"] = resistor_setup(-5, 5)
SETUPS["n resistor"] = resistor_setup(-0.4, 5)      # n in the p substrate
SETUPS["p resistor"] = resistor_setup(0.4, -5)      # p in an n well
# The capacitance of a gate changes between 0 and 1 V.
SETUPS["capacitor"] = Setup("capacitor", [1, 0], [(0, -6, 6, 1)],
                            [[v, 0] for v in (-3.3, -0.5, 0, 0.3, 0.6, 0.9, 3.3)], drive=[(0, 3.3, -90), None])

RESISTORS = [(0.8, 1.6), (2, 10), (50, 150)]            # width and length, um
CAPACITORS = [(5, 5), (100, 100), (5, 100)]
DIODES = [(1, 4), (100, 40), (50, 102), (10, 0)]        # area, um2, and perimeter, um


def sizes(bins):
    """Widths and lengths in um.  The cards end 1 or 10 nm beyond the largest size of the process."""
    um = lambda v: float(f"{v * 1e6:.6g}")
    end = lambda v: um(v) // 0.1 / 10
    centres = [(um((lo_w * hi_w) ** 0.5), um((lo_l * hi_l) ** 0.5)) for lo_l, hi_l, lo_w, hi_w in bins]
    corners = [(um(lo_w), um(lo_l)) for lo_l, _, lo_w, _ in bins]
    (w0, l0), (w1, l1) = min(corners), (end(max(b[3] for b in bins)), end(max(b[1] for b in bins)))
    return centres, corners, [(w0, l1), (w1, l0), (w1, l1)]


def transistor(name, bins):
    """All sizes, then the variants of the shortest device 10 um wide."""
    centres, corners, ends = sizes(bins)
    call = f"x{{n}} {name}"
    lines = [f"{call} w={w:g}u l={l:g}u" for w, l in corners + centres + ends]
    short = min(l for _, l in corners)
    # Diffusions as the kit's symbols write them: 0.18 um of silicon beside the gate, for each finger.
    def diffusion(w, nf):
        at_drain, at_source = (nf + 1) // 2, (nf + 2) // 2
        return (f"ad={at_drain * w / nf * 0.18:.5g}p as={at_source * w / nf * 0.18:.5g}p "
                f"pd={2 * at_drain * (w / nf + 0.18):.5g}u ps={2 * at_source * (w / nf + 0.18):.5g}u "
                f"nrd={0.18 / w:.5g} nrs={0.18 / w:.5g}")
    one = f"{call} w=10u l={short:g}u"
    lines += [f"{one} {diffusion(10, 1)}", f"{one} {diffusion(10, 1)} m=3",
              f"{one} {diffusion(10, 1)} sa=0.6u sb=0.8u sd=0.4u",
              f"{call} w=40u l={short:g}u nf=4", f"{call} w=40u l={short:g}u nf=4 {diffusion(40, 4)} m=2"]
    n = len(lines)
    return lines, [0, len(corners) + len(centres) // 2, n - 5, n - 4, n - 1]


class Description(Kit):
    title = "the kit GF180MCU"
    variable = "SUMAC_GF180"
    standard = ("deps/gf180mcu",)
    table = "gf180.md"
    main_corner, main_temp = "typical", 25.0
    corners, temps = ("typical", "ff", "ss", "fs", "sf"), (-40.0, 25.0, 125.0)
    parts = ("currents", "slopes", "noise", "thermal", "charge")
    # Not all slopes in the AC analysis of ngspice are those of its own DC curves, see gf180.md.  The noise of a
    # current passes through the same slopes.
    ac_limit = {"MOSFET": 0.03, "bipolar": 0.03, "diode": 1e-6, "resistor": 1e-6, "capacitor": 1e-6}
    noise_limit = {"MOSFET": 1e-3, "bipolar": 0.03, "diode": 1e-6, "resistor": 1e-6}
    # The Schottky diode has potentials of 0.35 and 0.23 V, and at 125 C the current against the main one counts, whose
    # noise ngspice leaves out.  The p transistor with a wide drain has a diode in the resistor there, and at -40 C all
    # but nothing else is on: ngspice counts what flows through `gmin` in that diode as shot noise.
    own_noise_limit = {"sc_diode": 1e-4, "pfet_03v3_dss": 0.02}
    # With tnoimod=0 the noise comes from the charge in the channel, for which the model takes the length for
    # capacitances, and the conductance has the length for currents.  In the shortest channels of this kit that makes
    # 0.83 to 1.25 of the right power.  So this finds a channel that has lost its noise, and nothing finer.
    thermal_limit = {"resistor": (1e-6, 1e-6), "MOSFET": (0.3, 0.3)}
    # ngspice has the thermal noise of a resistor that has an equation and a model, but not the 1/f noise of the model.
    # The foundry's own curves judge these, see tests/foundry.
    no_noise = {name: "a resistor with an equation and 1/f noise" for name in
                ("npolyf_u", "ppolyf_u", "npolyf_s", "ppolyf_s", "ppolyf_u_1k", "ppolyf_u_2k", "ppolyf_u_1k_6p0",
                 "ppolyf_u_2k_6p0", "ppolyf_u_3k")}
    # The transistors that use cards of version 4.5; the others have version 4.6.
    version_45 = ("nfet_03v3", "pfet_03v3", "nfet_05v0", "nfet_06v0")

    def __init__(self, path):
        super().__init__(path)
        self.setups = dict(SETUPS)

    @classmethod
    def find(cls, path):
        """The folder with the model files: the place itself, or where a clone or an installed kit has it."""
        places = [path, path.parent, path / "models/ngspice", path / "fd_pr/models/ngspice", path / "libs.tech/ngspice"]
        places += [path / f"gf180mcu{x}/libs.tech/ngspice" for x in "DCBA"]
        for place in places:
            if any((place / (MAIN + end)).exists() for end in (".spice", ".ngspice")):
                return place
        return None

    def file(self, name):
        """A model file, with the ending of the newer or the older installed kits."""
        for end in (".spice", ".ngspice"):
            if (self.path / (name + end)).exists():
                return self.path / (name + end)
        raise FileNotFoundError(f"no {name}.spice in {self.path}")

    def tested(self, device, corner, temp):
        # Only the transistors have corners of their own for the n and the p side.
        return corner not in ("fs", "sf") or any(pattern == "{}" for _, pattern in device.sections)

    def models(self, corner, devices):
        lines = [f'.include "{self.file("design")}"']
        for name, pattern in dict.fromkeys(s for d in devices for s in d.sections):
            lines.append(f'.lib "{self.file(name)}" {pattern.format(corner)}')
        return lines

    def conductance(self, device, copy):
        # `rd2` in the drain of the 10 V transistors is never below 0.01 ohm for each finger.
        fingers = float((re.search(r"\bnf=(\d+)", device.lines[copy]) or [0, 1])[1])
        return 100 * fingers if device.setup[1:] == "10v0" else super().conductance(device, copy)

    def reference_lines(self, device, line, part):
        """With tnoimod=0 ngspice takes the resistance of one finger for all in the noise of a card of version 4.5, but
        not in that of version 4.6.  So it gets as many transistors of one finger there."""
        if part != "noise" or device.name not in self.version_45:
            return super().reference_lines(device, line, part)
        fingers = int((re.search(r" nf=(\d+)", line) or [0, 1])[1])
        share = {k: 1 / fingers for k in ("w", "ad", "as", "pd", "ps", "nf")} | {"nrd": fingers, "nrs": fingers}
        return [re.sub(r"\b(\w+)=([\d.]+)", lambda g: f"{g[1]}={float(g[2]) * share.get(g[1], 1):.8g}", line)] * fingers

    def beyond_reference(self, device, copy, analysis, at):
        """In breakdown ngspice leaves out the current of the sidewall, see sky130.py.  The foundry's own results
        have it.  The diode without perimeter covers that region.

        A saturated bipolar with 0.8 V at the base has a base resistance that falls as fast as the current rises.
        ngspice takes it for constant in AC and noise, and its slopes are up to a quarter off those of its own DC
        curves.  The part `slopes` holds that bias against the DC curves.

        The noise of several fingers is wrong too, and for some no other line says the same.  With a wider drain, see
        `reference_lines`, the kit gives the fingers to the transistor alone and not to the resistors beside it.  In the
        10 V transistors ngspice forgets the fingers in the noise of the resistor with an equation, and the capacitances
        that the kit puts beside them do not grow with the fingers.

        Where a resistor has an equation and no model, the kit writes `dtemp` into the equation and does not tell the
        resistor, whose noise is then that of the circuit's temperature."""
        if analysis == "thermal":
            return "dtemp=" in device.lines[copy] and device.name not in self.no_noise
        if analysis in ("ac", "noise") and device.setup in ("npn", "pnp"):
            return at == 1
        if analysis == "noise" and "nf=" in device.lines[copy]:
            wider = device.name.endswith("_dss") and device.name[:-4] in self.version_45
            return wider or device.setup[1:] == "10v0"
        if not device.setup.startswith("diode") or analysis != 2 or "pj=0u" in device.lines[copy]:
            return False
        return at < -0.9 * float(device.setup.split()[1])

    def devices(self):
        out, cards, seen = [], {}, set()
        for sections in SECTIONS:
            name, pattern = sections[-1]
            subckts, models = read_library(self.file(name), pattern.format(self.main_corner))
            for card in models.values():
                if size := limits(card.given):
                    cards.setdefault(card.name.partition(".")[0], []).append(size)
            for d in list(subckts.values()) + list(models.values()):
                if d.name in seen or limits(d.given):
                    continue
                seen.add(d.name)
                out.append(self.device(d, sections, cards))
        return out

    def device(self, d, sections, cards):
        """What to build of one subcircuit or diode card."""
        call = f"x{{n}} {d.name}"
        build = lambda setup, lines, **more: Device(d.name, setup, lines, d.ports, sections=sections, **more)
        if d.ports[:4] == ["d", "g", "s", "b"]:
            # The 5 V transistors use the cards of those for 6 V, and those with a wider drain the cards of the others.
            own = d.name.replace("05v0", "06v0").replace("_dss", "")
            lines, picked = transistor(d.name, d.bins or cards[own])
            return build(d.name[0] + d.name.split("_")[1], lines, picked=picked)
        if d.name.startswith(("npn_", "pnp_")):
            # Above 136 C the built-in potential of the npn's junction to the substrate is negative, and its
            # capacitance in ngspice is not a number.
            return build(d.name[:3], [call, call + " m=2", call + f" dtemp={-20 if d.name[0] == 'n' else 20}"])
        if d.kinds == {"d"} and not d.ports:
            # The card of the Schottky diode computes the voltage, 17 V in the typical corner.
            breakdown = number(d.given.get("bv")) or 17
            self.setups[f"diode {breakdown:g} V"] = diode_setup(breakdown)
            lines = [f"d{{n}} {d.name} area={a}p pj={p}u" for a, p in DIODES]
            # Only the one without a perimeter is compared in breakdown, see `beyond_reference`.
            lines += [lines[3] + " m=2", lines[1] + " m=2"]
            return Device(d.name, f"diode {breakdown:g} V", lines, ["1", "2"], sections=sections)
        if d.name == "efuse":
            return build("resistor", [call, call + " pblow=1", call + " pblow=0.5"])
        if "wr" in d.defaults:
            lines = [f"{call} wr={w}u lr={l}u" for w, l in ((0.22, 0.48), (10, 1.78), (100, 3.78))]
            return build(d.name[0] + " resistor", lines + [lines[1] + " m=2"])
        if "r_width" in d.defaults:
            lines = [f"{call} r_width={w}u r_length={l}u" for w, l in RESISTORS]
            kind = {"nplus": "n resistor", "nwell": "n resistor", "pplus": "p resistor"}.get(d.name[:5], "resistor")
            return build(kind, lines + [f"{lines[1]} {more}" for more in ("m=2", "s=3 dtemp=20")])
        if "c_width" in d.defaults:
            lines = [f"{call} c_width={w}u c_length={l}u" for w, l in CAPACITORS]
            lines += [lines[0] + " dtemp=20"]
            # ngspice makes a line that it cannot read itself of `m` on a capacitance with an equation.
            equation = d.name.startswith(("cap_nmos", "cap_pmos"))
            return build("capacitor", lines + ([] if equation else [lines[0] + " m=2"]), conductance=WIRES)
        return build(None, [], note="no rule to connect it")
