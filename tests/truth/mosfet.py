# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Circuits with MOSFETs of SPICE's level 1 and with power transistors whose answers follow from the equations of the model, for truth.py.

Each function takes `simulate(deck, tag)`, which gives the last plot of a deck or None with the reason, and yields whether an
answer is right, and what it is."""
import math

KT_Q = 1.38064852e-23 * 300.15 / 1.6021766208e-19       # at 27 C, with the constants of ngspice 47
QUIET = ".options gmin=1e-18 reltol={}\n"

# A switch that samples 1 V and 2 V in turn on 1 pF: the input changes while the switch is open, so everything repeats after two
# clock periods and no source should have delivered any charge.  v(qg) and v(qin) are what the sources of clock and input
# have delivered, in fC.
SAMPLER = """* a switch that samples two voltages in turn
.model n nmos level=1 vto=0.7 kp=100u {card} is=1e-20
vin in 0 pulse(1 2 0.75u 10n 10n 0.99u 2u)
vclk g 0 pulse(0 5 0 10n 10n 480n 1u)
m1 in g s 0 n l=1u w=10u
ch s 0 1p
f1 0 qg vclk -1
cqg qg 0 1f
f2 0 qin vin -1
cqin qin 0 1f
.ic v(qin)=0 v(qg)=0 v(s)=1
{options}.tran 1n {stop}
.end
"""


def at(plot, name, t):
    """A signal at a moment, on the line between two points."""
    time, values = plot.axis, plot.data[name]
    k = max(1, min(len(time) - 1, next((k for k, s in enumerate(time) if s >= t), len(time) - 1)))
    return values[k - 1] + (values[k] - values[k - 1]) * (t - time[k - 1]) / (time[k] - time[k - 1])


def inverter(simulate):
    """The transfer curve: where one transistor is saturated and the other is not, a quadratic equation gives the output."""
    vdd, vtn, vtp, kn, kp = 5.0, 0.7, 0.9, 100e-6 * 10, 40e-6 * 15
    ratio = kn / kp
    # Where both are saturated the output jumps.
    switching = (vdd - vtp + vtn * math.sqrt(ratio)) / (1 + math.sqrt(ratio))

    def output(vin):
        pull_up, pull_down = max(vdd - vin - vtp, 0), max(vin - vtn, 0)
        if vin < switching:
            return vdd - pull_up + math.sqrt(pull_up ** 2 - ratio * pull_down ** 2)
        return pull_down - math.sqrt(pull_down ** 2 - pull_up ** 2 / ratio)
    inputs = [0.5, 1.0, 1.7, switching - 0.06, switching + 0.06, 2.8, 3.6, 4.4]
    deck = "* eight inverters\n" + QUIET.format(1e-3) + "vdd vdd 0 5\n"
    deck += f".model n nmos level=1 vto={vtn} kp=100u is=1e-20\n.model p pmos level=1 vto=-{vtp} kp=40u is=1e-20\n"
    for k, vin in enumerate(inputs):
        deck += f"v{k} in{k} 0 {vin!r}\nmn{k} out{k} in{k} 0 0 n w=10u l=1u\nmp{k} out{k} in{k} vdd vdd p w=15u l=1u\n"
    plot, why = simulate(deck + ".op\n.end\n", "inverter")
    if plot is None:
        return None, why
    worst = max(abs(plot.data[f"out{k}"][-1] - output(vin)) for k, vin in enumerate(inputs))
    return worst < 1e-6, f"8 points are within {worst:.1e} V of the closed form"


def ring(simulate):
    """Five inverters in a ring with 100 fF at each stage and no other capacitance: five equations, integrated here."""
    vdd, vtn, vtp, kn, kp, cap = 5.0, 0.7, 0.9, 1e-3, 0.8e-3, 100e-15
    start = [0.0, 5.0, 0.0, 5.0, 0.5]

    def channel(k, over, across):
        """The square law, from the side that has the lower voltage."""
        if over <= 0:
            return 0.0
        return k * (over - across / 2) * across if across < over else k * over * over / 2

    def slope(v):
        return [(channel(kp, vdd - v[k - 1] - vtp, vdd - v[k]) - channel(kn, v[k - 1] - vtn, v[k])) / cap for k in range(5)]

    def period(times):
        """The mean of ten periods, after five."""
        return (times[15] - times[5]) / 10
    h, t, v, crossings = 0.1e-12, 0.0, start, []
    while len(crossings) < 16:
        k1 = slope(v)
        k2 = slope([a + h / 2 * b for a, b in zip(v, k1)])
        k3 = slope([a + h / 2 * b for a, b in zip(v, k2)])
        k4 = slope([a + h * b for a, b in zip(v, k3)])
        new = [a + h / 6 * (b + 2 * c + 2 * d + e) for a, b, c, d, e in zip(v, k1, k2, k3, k4)]
        if v[0] < 2.5 <= new[0]:
            crossings.append(t + h * (2.5 - v[0]) / (new[0] - v[0]))
        t, v = t + h, new
    right = period(crossings)
    found = []
    for tolerance in (1e-3, 1e-4):
        deck = "* a ring of five inverters\n" + QUIET.format(tolerance) + f"vdd vdd 0 {vdd}\n"
        deck += f".model n nmos level=1 vto={vtn} kp=100u is=1e-20\n.model p pmos level=1 vto=-{vtp} kp=40u is=1e-20\n"
        for k in range(5):
            deck += (f"mn{k} s{k} s{(k - 1) % 5} 0 0 n w=10u l=1u\nmp{k} s{k} s{(k - 1) % 5} vdd vdd p w=20u l=1u\n"
                     f"c{k} s{k} 0 100f\n.ic v(s{k})={start[k]}\n")
        plot, why = simulate(deck + f".tran 0.1n {t * 1.05!r} uic\n.end\n", "ring")
        if plot is None:
            return None, why
        time, one = plot.axis, plot.data["s0"]
        times = [time[k - 1] + (time[k] - time[k - 1]) * (2.5 - one[k - 1]) / (one[k] - one[k - 1])
                 for k in range(1, len(time)) if one[k - 1] < 2.5 <= one[k]]
        found.append(period(times) / right - 1 if len(times) > 15 else math.inf)
    return abs(found[1]) < 1e-3, (f"the period of {right * 1e12:.3f} ps is off by the part {found[0]:+.1e} at reltol=1e-3 and by "
                                  f"{found[1]:+.1e} at 1e-4")


def delivered(simulate, card, tolerance):
    """What the sources of clock and input deliver in two clock periods, in fC, from the mean of five times two."""
    deck = SAMPLER.format(card=card, options=QUIET.format(tolerance), stop="12.25u")
    plot, why = simulate(deck, "sampler")
    if plot is None:
        return None, why
    return [(at(plot, name, 12.25e-6) - at(plot, name, 2.25e-6)) / 5 for name in ("qg", "qin")], ""


def balance(simulate):
    """With overlaps alone the gate has a true charge, and what comes back is what went in."""
    found = []
    for tolerance in (1e-3, 1e-5):
        fc, why = delivered(simulate, "cgso=0.5n cgdo=0.5n", tolerance)
        if fc is None:
            return None, why
        found.append(max(map(abs, fc)))
    return found[0] < 0.1 and found[1] < 1e-3, (f"of 1000 fC moved, a source has delivered {found[0]:.1e} fC at reltol=1e-3 and "
                                                f"{found[1]:.1e} fC at 1e-5, true 0")


def pump(simulate):
    """Meyer's capacitances move charge that no transistor moves: from the body into the clock.  Nobody has a closed form for it.
    This number is what ngspice 47 converges to from 1e-5 on; at 1e-3 it says -22.9 fC."""
    right, found = -19.24, []
    for tolerance in (1e-3, 1e-5):
        fc, why = delivered(simulate, "gamma=0.4 phi=0.6 tox=20n", tolerance)
        if fc is None:
            return None, why
        found.append(fc[0])
    good = abs(found[0] / right - 1) < 0.05 and abs(found[1] / right - 1) < 0.005
    return good, f"the clock delivers {found[0]:.2f} fC at reltol=1e-3 and {found[1]:.2f} fC at 1e-5, true {right} fC"


def gate(simulate):
    """With source and body at ground and the drain where the gate puts it, a cycle of the gate ends where it began.  What is
    left is the error of the steps: each takes the way between two points for a straight line."""
    whole, left = 3.9 * 8.854214871e-12 / 20e-9 * 10e-12 * 5, []      # the oxide's capacitance times 5 V
    for tolerance in (1e-3, 1e-5):
        deck = ("* a gate goes up and down a hundred times\n" + QUIET.format(tolerance) +
                ".model n nmos level=1 vto=0.7 kp=100u gamma=0.4 phi=0.6 tox=20n is=1e-20\n"
                "vdd vdd 0 5\nrd vdd d 1k\nvg a 0 pulse(0 5 0.25u 50n 50n 450n 1u)\nrg a g 1k\nm1 d g 0 0 n l=1u w=10u\n"
                "f1 0 qg vg -1\ncqg qg 0 1p\n.ic v(qg)=0\n.tran 10n 100.2u\n.end\n")
        plot, why = simulate(deck, "gate")
        if plot is None:
            return None, why
        left.append(abs(at(plot, "qg", 100.2e-6) - at(plot, "qg", 0.2e-6)) * 1e-12 / 100 / whole)
    return left[0] < 1e-4 and left[1] < 1e-6, (f"a cycle of {whole * 1e15:.1f} fC leaves {left[0]:.1e} of it at reltol=1e-3 and "
                                               f"{left[1]:.1e} at 1e-5, true 0")


def off_stack(simulate):
    """An inverter with both transistors off: junctions and gmin decide about the output.  Without them nothing does."""
    def deck(n, p, gmin):
        return (f"* both off\n.model n nmos level=1 vto=0.7 is={n}\n.model p pmos level=1 vto=-0.7 is={p}\n.options gmin={gmin}\n"
                "vdd vdd 0 5\nmn out 0 0 0 n w=10u l=1u\nmp out vdd vdd vdd p w=10u l=1u\n.op\n.end\n")

    def junction(leaks, v):
        return leaks * math.expm1(v / KT_Q) + 1e-12 * v
    low, high = 0.0, 5.0
    while high - low > 1e-13 * high:
        middle = (low + high) / 2
        # What the transistor above lets through its junction to the supply, less what the one below takes to ground.
        if -junction(3e-14, middle - 5) > -junction(1e-14, -middle):
            low = middle
        else:
            high = middle
    (one, why), (two, more), (three, said) = (simulate(deck(*card), "off-stack") for card in
                                              ((1e-14, 3e-14, 1e-12), (0, 0, 1e-12), (0, 0, 0)))
    if one is None or two is None:
        return None, why or more
    worst = max(abs(one.data["out"][-1] - low), abs(two.data["out"][-1] - 2.5))
    refused = three is None and "v(out)" in said
    return worst < 1e-6 and refused, (f"the levels are within {worst:.1e} V of {low:.6f} V and of 2.5 V, and without leakage "
                                      + ("the run stops and names the node" if refused else "the run invents a level"))


# A power transistor for 100 V, with 10 ohm to 50 V.  Its gate has two capacitances, each a function of its own voltage.
POWER = dict(cgs=1.6e-9, cgdmin=25e-12, cgdmax=1.5e-9, a=0.5)
POWER_CARD = ".model x vdmos vto=3.5 kp=35 " + " ".join(f"{k}={v}" for k, v in POWER.items()) + "\nvdd dd 0 50\nrd dd d 10\n"


def to_drain(v):
    """The charge between gate and drain: the integral of its capacitance from 0 V."""
    low, high, a = POWER["cgdmin"], POWER["cgdmax"], POWER["a"]
    swing = (high - low) / (1 + math.pi / 2)
    u = a * v
    part = abs(u) + math.log1p(math.exp(-2 * abs(u))) - math.log(2) if v > 0 else u * math.atan(u) - math.log1p(u * u) / 2
    return swing / a * part + (high - swing) * v


def gate_curve(simulate):
    """The curve of every data sheet: 1 mA goes into the gate until it has 10 V.  What has gone in is at every point what the
    two capacitances hold, and while the drain falls the gate stands still."""
    deck = "* a gate-charge curve\n" + POWER_CARD + "i1 0 g pwl(0 0 1n 1m)\nm1 d g 0 x\n.ic v(g)=0\n.tran 10n 37u\n.end\n"
    plot, why = simulate(deck, "gate-curve")
    if plot is None:
        return None, why
    held = [POWER["cgs"] * g + to_drain(g - d) for g, d in zip(plot.data["g"], plot.data["d"])]
    given = [1e-3 * (t - 0.5e-9 if t > 1e-9 else t * t / 2e-9) for t in plot.axis]
    worst = max(abs(q - held[0] - i) for i, q in zip(given, held)) / (held[-1] - held[0])
    plateau = [g for g, d in zip(plot.data["g"], plot.data["d"]) if 5 < d < 45]
    flat, end = max(plateau) - min(plateau), plot.data["g"][-1]
    good = worst < 1e-6 and flat < 0.5 and end > 10
    return good, (f"{held[-1] - held[0]:.4g} C are {end:.2f} V, on the way the charge is off by {worst:.1e} of it at most, and the "
                  f"plateau is {flat:.2f} V high")


def power_gate(simulate):
    """The same transistor switches a hundred times: no charge is left over, at any tolerance."""
    left = []
    for tolerance in (1e-3, 1e-5):
        deck = ("* a power transistor switches a hundred times\n" + QUIET.format(tolerance) + POWER_CARD +
                "vg a 0 pulse(0 10 1u 20n 20n 4.98u 10u)\nrg a g 5\nm1 d g 0 x\n"
                "f1 0 qg vg -1\ncqg qg 0 1u\n.ic v(qg)=0\n.tran 20n 1000.9u\n.end\n")
        plot, why = simulate(deck, "power-gate")
        if plot is None:
            return None, why
        whole = POWER["cgs"] * 10 + to_drain(10) - to_drain(-50)
        left.append(abs(at(plot, "qg", 1000.9e-6) - at(plot, "qg", 0.9e-6)) * 1e-6 / whole)
    return max(left) < 1e-6, (f"a hundred cycles of {whole * 1e9:.1f} nC leave {left[0]:.1e} of one at reltol=1e-3 and {left[1]:.1e} at "
                              "1e-5, true 0")


CHECKS = [("level 1 inverter's transfer curve", inverter), ("level 1 ring oscillator", ring),
          ("charge balance of a switched capacitor", balance), ("charge pumped by a gate of level 1", pump),
          ("gate charge over a hundred cycles", gate), ("level 1 inverter with both transistors off", off_stack),
          ("gate-charge curve of a power transistor", gate_curve), ("charge of a power transistor's gate over a hundred cycles", power_gate)]
