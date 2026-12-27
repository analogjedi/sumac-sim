# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""The MOSFET levels of SPICE, for kit.py: cards of our own, in classic.lib, and no kit of a foundry.

Every card of classic.lib is a device, built in three sizes and once with a multiplier.  Its name begins with n or p and the
level, or a v for a power transistor, which has no size and three terminals.  To add a card, write it into classic.lib; if it
needs more than a width and a length, say so in MORE, and if a power transistor needs other voltages, in SPECIAL.

ngspice and Sumac differ in some things on purpose.  Each is named here, at the place that allows for it, and explained in
classic.head.md.
"""
import hashlib
import re
from pathlib import Path

from describe import Device, Kit, Setup

LIBRARY = Path(__file__).resolve().parent / "classic.lib"
SIZES = [(10, 1), (2, 10), (100, 0.5)]      # width and length, um
# Level 2 with fast carriers, where ngspice misses the saturation voltage of longer channels: see classic.head.md.
FAST = ("tnom", "fast", "fastshort", "all")
SHORT_SIZES = [(10, 1), (2, 3), (100, 0.5)]
JUNCTIONS = "ad=15p as=20p pd=13u ps=14u"
# The power transistors with nodes of their own behind resistances.
RESISTIVE = ("ohmic", "warm", "quasi", "noise", "100v", "600v")
# Of level 3: cards whose channel has a conductance in saturation or fast carriers.  ngspice's slopes are partly not those of
# its own current there.
STEEP = ("other", "same", "metal", "tnom", "fast", "fastshort", "shorter", "through", "all")
# Junctions that leak, by a law that level 3 of ngspice has and Sumac has not.  At 27 C nothing is seen of it.
LEAKY = ("n3_bare", "p3_bare", "n3_areas", "p3_areas")
# Of level 2: cards whose channel has a conductance in saturation, which has noise in Sumac and not in ngspice.
SLOPING = ("lambda", "other", "same", "metal", "tnom", "junction", "fastshort", "shorter", "through", "all")
MORE = {"sheet": "nrd=2 nrs=3", "areas": JUNCTIONS}


def setup(sign):
    """5 V transistors: drain, gate, source and body.

    From 3 kT/q in reverse on, ngspice takes the current of a junction for its last value and Sumac the exponential.  Beyond
    0.47 V the two are the same within 1e-6 even at 125 C.  So no junction gets a voltage between the two, and all steps
    are half volts.  Closer to the threshold nothing is lost by that: the gate takes smaller steps."""
    s = lambda *v: [sign * x if x else 0.0 for x in v]

    def sweep(rail, a, b, step):
        return (rail, sign * a, sign * b, sign * step * (1 if b > a else -1))
    return Setup(
        "MOSFET", rails=s(3, 4, 0, 0),
        sweeps=[
            # Transfer curves with little and with much voltage.
            sweep(1, -1, 5, 0.25) + sweep(0, 0.05, 5.05, 5),
            # Output curves from a drain junction in forward bias on.
            sweep(0, -0.5, 5, 0.5) + sweep(1, 0, 5, 1.25),
            # The source rises: body effect, then exchanged roles.
            sweep(2, 0, 5, 0.5) + sweep(1, 2.5, 5, 2.5),
            # The body goes down, and up to 0.7 V in forward bias.
            sweep(3, 0, -4, 0.5) + sweep(1, 1, 4, 1.5),
            sweep(3, 0.1, 0.7, 0.1) + sweep(1, 1, 4, 1.5)],
        # Saturated, as a switch, with body effect, off, exchanged, and with the body in forward bias.
        biases=[s(3, 4, 0, 0), s(0.05, 5, 0, 0), s(3, 3, 0, -1.5), s(2, -1, 0, -2), s(0, 4, 2, -1), s(2, 2.5, 0, 0.3)],
        # Saturated, saturated with body effect, and as a switch.
        noise=[(s(4, 2, 0, 0), [0], 1), (s(4, 3, 0, -1), [0], 1), (s(0.5, 5, 0, -1), [0], 1)],
        drive=[(sign * 2.5, sign * 2.5, 90), (sign * 2.5, sign * 2.5, -90), None, (sign * -0.75, sign * 0.25, 90)],
        rest=[s(0, 5, 0, 0)])


def power(sign, highest=20, reverse=True, over=None):
    """A power transistor: drain, gate and source, with the drain at `highest` volts at most.

    `reverse` leaves its channel out where source and drain have changed their roles.  With `over` the drain also goes from
    a little below that voltage to a little above, where the diode breaks down."""
    s = lambda *v: [sign * x if x else 0.0 for x in v]

    def sweep(rail, a, b, step):
        return (rail, sign * a, sign * b, sign * step)
    sweeps = [
        # Transfer curves from deep in the weak inversion on.
        sweep(1, 0, 10, 0.25) + sweep(0, 0.05, highest + 0.05, highest),
        # Output curves, closely where the resistance counts, and up to all the voltage there is.
        sweep(0, 0, 2, 0.1) + sweep(1, 0, 10, 2.5),
        sweep(0, 2, highest, highest / 20 - 0.1) + sweep(1, 0, 10, 2.5),
        # The diode in forward bias, and with it the channel, which conducts backwards.
        sweep(0, -1, 0, 0.05) + sweep(1, 0, 9 if reverse else 1, 4.5)]
    if over:
        sweeps.append(sweep(0, over - 2, over + 0.75, 0.125) + sweep(1, 0, 4, 4))
    # Saturated, as a switch, off, about to turn on, conducting backwards by the diode and by the channel.
    biases = [s(highest / 2, 5, 0), s(0.1, 10, 0), s(highest, 0, 0), s(highest / 2, 2.5, 0), s(-0.8, 0, 0)]
    return Setup(
        "MOSFET", rails=s(highest / 2, 5, 0), sweeps=sweeps, biases=biases + ([s(-0.3, 10, 0)] if reverse else []),
        # Saturated, about to turn on, and as a switch.
        noise=[(s(highest / 2, 5, 0), [0], 1), (s(highest / 2, 2.5, 0), [0], 1), (s(0.1, 10, 0), [0], 1)],
        drive=[(sign * 10, sign * 9.5, 90), (sign * 4, sign * 6, -90), None], period=1e-6,
        rest=[s(0, 10, 0)])


# The conductance of a channel or of a resistance inside a power transistor, siemens.
POWER = 200.0
# The setups of cards that need another than the rest.
SPECIAL = {"lambda": dict(reverse=False), "break": dict(over=60), "100v": dict(highest=80, over=100),
           "600v": dict(highest=400, over=600)}


class Description(Kit):
    title = "the comparison of SPICE's MOSFET levels"
    standard = (LIBRARY,)
    table = "classic.md"
    main_corner, main_temp = "cards", 27.0
    corners, temps = ("cards",), (-40.0, 27.0, 125.0)
    parts = ("currents", "slopes", "noise", "thermal", "charge")
    start = "set num_threads=1\noption noinit\n"
    setups = {"n": setup(1), "p": setup(-1), "nv": power(1), "pv": power(-1)}
    setups |= {f"{kind}_{name}": power(1 if kind == "nv" else -1, **more) for kind in ("nv", "pv") for name, more in SPECIAL.items()}
    # Sumac's three transistors in parallel have three times `gmin`, as three lines have.  ngspice adds it once.
    gmin = "1e-18"
    settled = 1e-15
    # ngspice has no noise of these resistances, and at the gate it is amplified.
    no_noise = {name: "rg and rb have no noise in ngspice" for name in ("nv_ohmic", "pv_ohmic", "nv_100v", "pv_100v", "nv_600v")}
    no_noise |= {f"{kind}3_{card}": "ngspice leaves out the noise of the output conductance, and its transconductance is off"
                 for kind in "np" for card in (*STEEP, "feedback")}
    no_noise |= {f"{kind}2_{card}": "ngspice leaves out the noise of the output conductance" for kind in "np" for card in SLOPING}
    no_thermal = {"n1_noise3": "gdsnoi=1.5 asks for more noise than a conductance has"}
    ac_limit = {"MOSFET": 1e-6}
    noise_limit = {"MOSFET": 1e-6}
    # The output conductance has noise in Sumac.  In saturation that adds the part gds / gm to the power.
    own_noise_limit = {"n1_plain": 0.03, "p1_plain": 0.06,
                       # ngspice has no shot noise of the junctions, which leak at 125 C.
                       "n1_bare": 5e-5, "p1_bare": 5e-5, "n1_junctions": 2e-5, "p1_junctions": 2e-5,
                       "n1_areas": 5e-6, "p1_areas": 5e-6,
                       "n2_bare": 5e-5, "p2_bare": 5e-5, "n2_areas": 5e-6, "p2_areas": 5e-6,
                       # The output conductance again.
                       "nv_lambda": 0.02, "pv_lambda": 0.02}
    # Shot noise of the body diode at 125 C, with the transistor about to turn on.
    own_noise_limit |= {f"{kind}_{card}": 5e-4 for kind in ("nv", "pv")
                        for card in ("bare", "quasi", "gate", "noise", "break")}
    thermal_limit = {"MOSFET": (1e-6, 1e-6)}
    charge_limit = 2e-4
    # Next to nothing goes through the body of this one, and with shorter steps or tighter tolerances ngspice's result moves by
    # as much as the two differ.  Sumac's stays.
    own_charge_limit = {"p1_sheet": 3e-3}

    def models(self, corner, devices):
        # Results are kept under a hash of the deck, so a card that has changed must change the deck.
        return [f'.include "{self.path}"', f"* {hashlib.sha256(self.path.read_bytes()).hexdigest()}"]

    def devices(self):
        """One device for each card, with its sizes."""
        out = []
        for name, kind in re.findall(r"^\.model (\S+) (\S+)", self.path.read_text(), re.M):
            if kind == "vdmos":
                lines = [f"m{{n}} {name}{more}" for more in ("", " dtemp=20", " m=3")]
                known = name if name in self.setups else name[:2]
                out.append(Device(name, known, lines, ["d", "g", "s"], POWER))
                continue
            more = MORE.get(name.partition("_")[2], "")
            sizes = SHORT_SIZES if name[1] == "2" and name.partition("_")[2] in FAST else SIZES
            lines = [f"m{{n}} {name} w={w}u l={l}u {more}".rstrip() for w, l in sizes]
            out.append(Device(name, name[0], lines + [lines[0] + " m=3"], ["d", "g", "s", "b"]))
        return out

    def tested(self, device, corner, temp):
        return not (device.name in LEAKY and temp > 27)

    def settles(self, device):
        """ngspice stops when the nodes behind the resistances move by less than `vntol`, 1e-10 V: 2.5 pA in 40 ohm.  And
        without them when a current moves by less than `abstol`, which a power transistor just about to turn on shows."""
        if device.name[1] == "v":
            return 1e-10 * POWER if device.name.partition("_")[2] in RESISTIVE else 1e-11
        # Where a sweep begins anew, it jumps from an open channel to a closed one, and what weak inversion leaves is not quite
        # that of an operating point by itself, for which the two agree.
        if device.name.endswith("3_all"):
            return 5e-12
        if device.name[1] == "2":
            return {"all": 1e-11, "series": 1e-11, "tnom": 2e-13}.get(device.name[3:], self.settled)
        return 2.5e-12 if device.name.endswith(("_series", "_sheet")) else self.settled

    def beyond_reference(self, device, copy, analysis, at):
        """The noise of a switch: ngspice gives a channel noise by its transconductance alone, but for nlev=3.

        A body in forward bias: ngspice's transconductance of the body is not the slope of its own current there.  The part
        `slopes` holds that bias against the DC currents."""
        if device.name[1] == "v":
            return self.beyond_power(device.name.partition("_")[2], copy, analysis, at)
        level, _, card = device.name[1:].partition("_")
        if level == "2" and card in FAST and analysis != "noise":
            if analysis == "ac":
                # ngspice's slopes are those of a saturation voltage that it has not used.
                return at == 1 or card == "all" and at != 3
            # With the body in forward bias it is off by itself, the sooner the longer the channel.
            return self.forward(device, analysis, at) > (0.25 if copy == 1 else 0.65)
        if analysis == "ac" and level == "3":
            # What it leaves out counts in saturation.  With `delta` the body in forward bias is off as with level 1.
            return card in STEEP and at in (0, 2, 4, 5) or card == "narrow" and at == 5
        if analysis == "ac":
            return at == 5
        if analysis == "noise":
            return at == 2 and not card.endswith("noise3")
        # Next to the threshold the conductance that a saturated channel has at least counts for each of three transistors in
        # Sumac, and once in ngspice.
        return analysis == 5 and device.name == "p3_fastshort" and copy == 3 and at == 1

    def forward(self, device, analysis, at):
        """The larger forward voltage of the two junctions at a point of the sweeps of `setup`, as far as they are for that: the
        fifth is that of the body, and the second begins with the drain on the other side of it."""
        at = at if device.name[0] == "n" else -at
        return {3: -at, 6: at}.get(analysis, 0)

    def beyond_power(self, card, copy, analysis, at):
        """The same for the power transistors.  Copy 1 is warmer than the rest, and copy 2 is three of them."""
        if analysis == "ac":
            # ngspice's transconductance counts `theta` also below the threshold, where its current does not, and leaves out
            # that the resistance of the drain depends on the voltage.  The part `slopes` has both.
            # The slope of its diode in reverse has the first power of a small number where its current has the third, which
            # shows with a large saturation current at 145 C.
            return ((card in ("channel", "100v") and at == 3) or card in ("quasi", "600v")
                    or (card == "diode" and copy == 1 and at in (0, 2, 3)))
        if analysis == "noise":
            # It has no shot noise of the diode, which shows behind a transistor about to turn on if the diode leaks much.
            # A switch is as with level 1.  ngspice computes noise with the temperature of the circuit, takes `|id|^af` of three
            # copies as if they were one, and its transconductance is wrong with `theta` below the threshold, as above.
            return at == 2 or copy == 1 or (card == "noise" and copy == 2) or (card in ("channel", "diode") and at == 1)
        # Three transistors in parallel carry three times `ibv` at the voltage `bv`.
        return analysis == 6 and copy == 2

    def points(self, device, temp):
        """Forty operating points of every card, a dozen of them for each of the sizes and variants."""
        if device.name[1] == "v":
            yield from self.power_points(device, temp)
            return
        grid = [(vd, vg, vs, vb) for vd in (0, 0.5, 4) for vg in (-1, 1.5, 3, 5) for vs in (0, 2.5) for vb in (0, -1, 0.6)]
        sign, at = 1 if device.setup == "n" else -1, self.temps.index(temp)
        count = ([20, 20, 0] if device.name in LEAKY else [12, 16, 12])[at]
        # 29 and the 72 points have no common divisor, so the choice walks through all of them.
        for k in range(count):
            rails = grid[(29 * (3 * k + at) + 7 * len(device.name)) % len(grid)]
            yield k % len(device.lines), [sign * v if v else 0.0 for v in rails]

    def power_points(self, device, temp):
        """The same for a power transistor, which gets its breakdown voltage and a little more, too, if it has one."""
        card, sign = device.name.partition("_")[2], -1 if device.name[0] == "p" else 1
        over = SPECIAL.get(card, {}).get("over", 20)
        grid = [(vd, vg, 0) for vd in (-0.7, -0.2, 0, 0.1, 0.5, 2, 4, over / 2, over - 0.3, over + 0.2)
                for vg in (0, 2, 2.75, 3, 3.5, 4.5, 7, 10)
                # What conducts backwards by the channel with `lambda` is a difference, and so is the breakdown of three.
                if not (card == "lambda" and vd < 0 and vg)]
        at, count = self.temps.index(temp), [12, 16, 12][self.temps.index(temp)]
        for k in range(count):
            rails = grid[(29 * (3 * k + at) + 7 * len(device.name)) % len(grid)]
            copy = k % len(device.lines)
            if copy == 2 and rails[0] > over - 1:
                rails = (over / 2, *rails[1:])
            yield copy, [sign * v if v else 0.0 for v in rails]
