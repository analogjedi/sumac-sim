# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Random circuits from motifs.  The same seed gives the same deck everywhere:
the only source of chance is random.Random(seed).random(), and every value is
rounded to two digits, which hides the last bits of a system's logarithm.

A motif is a function that adds elements to a Builder and returns its ports: the
nodes at which it may be joined to another motif.  Its docstring says what it is.
"""
import hashlib
import math
import random
import re

from deck import Deck, Element, Groups, held, ill_posed

MOST_NODES = 12
INSTANT = 2.0 ** -40    # of the time: two times that are closer are one to the engine (time.rs)


def num(x):
    return f"{x:g}"


class Builder:
    """The circuit so far.  `stop` is the length of the run; motifs choose their
    time constants from it.  `level` holds a voltage and a resistance that are
    typical for a node, which the joints between motifs need."""

    def __init__(self, seed):
        self.rng = random.Random(seed)
        self.deck = Deck(notes={"seed": seed})
        self.count, self.level = {}, {}
        self.stop = self.deck.stop = self.log(1e-8, 1e-1)

    # Chance ---------------------------------------------------------------
    def chance(self, p):
        return self.rng.random() < p

    def pick(self, items):
        return items[int(self.rng.random() * len(items))]

    def whole(self, lo, hi):
        return lo + int(self.rng.random() * (hi - lo + 1))

    def log(self, lo, hi):
        """Evenly spread over the decades between lo and hi, two digits."""
        return float(f"{lo * math.exp(self.rng.random() * math.log(hi / lo)):.1e}")

    def even(self, lo, hi):
        return float(f"{lo + (hi - lo) * self.rng.random():.1e}")

    def time(self, lo, hi):
        """A time between two parts of the run."""
        return self.log(lo * self.stop, hi * self.stop)

    def edge(self):
        """The length of an edge: 1 ps to 1 us, and no more than a fiftieth of the run."""
        return self.log(1e-12, min(1e-6, self.stop / 50))

    # Elements -------------------------------------------------------------
    def node(self, volts=1.0, ohms=1e3):
        self.count["node"] = self.count.get("node", 0) + 1
        name = f"n{self.count['node']}"
        self.level[name] = (abs(volts) or 1.0, ohms)
        return name

    def add(self, kind, nodes, tail, controls=()):
        self.count[kind] = self.count.get(kind, 0) + 1
        name = f"{kind}{self.count[kind]}"
        self.deck.elements.append(Element(name, nodes, controls, tail if isinstance(tail, str) else num(tail)))
        return name

    def model(self, name, text):
        full = f"{name}{len(self.deck.models) + 1}"
        self.deck.models[full] = text
        return full

    def diode(self, a, c, n=None, coil=0.0):
        """One in four has a junction capacitance, and half of these a transit time: with a
        transit time alone, what is left of a coil's current when the charge is gone would
        have no way to go.  `coil`: the henries at the diode, with which the capacitance
        shall ring for some hundred periods and no more."""
        n = n or self.pick((1.0, 0.1, 0.01))
        text = f"is={self.log(1e-14, 1e-9):g} n={n:g}"
        if self.chance(0.25):
            least = max(1e-14, (self.stop / 500) ** 2 / coil) if coil else 1e-14
            text += f" cjo={self.log(least, max(1e-9, 30 * least)):g} vj={self.even(0.4, 1.0):g} m={self.pick((0.33, 0.5)):g}"
            if self.chance(0.5):
                text += f" tt={self.log(1e-12, max(1e-11, min(1e-6, self.stop / 100))):g}"
        return self.add("D", (a, c), self.model("DI", f"D({text})"))

    def switch(self, a, b, p, m, at, width=0.0, on=None, off=None):
        on = on or self.log(1e-2, 1e2)
        off = off or self.log(1e7, 1e12)
        return self.add("S", (a, b), self.model("SW", f"sw(vt={at:g} vh={width:g} ron={on:g} roff={off:g})"), (p, m))

    def relay(self, a, b, meter, at, width=0.0):
        """A switch that the current of a source closes."""
        text = f"csw(it={at:g} ih={width:g} ron={self.log(1e-2, 1e2):g} roff={self.log(1e7, 1e12):g})"
        return self.add("W", (a, b), f"{meter} {self.model('CW', text)}")

    # Waves ----------------------------------------------------------------
    def pulse(self, lo, hi, periods=(1, 15)):
        period = self.time(1 / periods[1], 1 / periods[0])
        width = float(f"{period * self.even(0.1, 0.8):.1e}")
        rise, fall = (min(self.edge(), float(f"{period / 50:.1e}")) for _ in range(2))
        delay = 0.0 if self.chance(0.2) else self.time(1e-3, 0.3)
        return f"pulse({lo:g} {hi:g} {delay:g} {rise:g} {fall:g} {width:g} {period:g})"

    def line(self, lo, hi):
        points, t = [(0.0, lo if self.chance(0.7) else hi)], 0.0
        for _ in range(self.whole(1, 5)):
            t = t + self.time(1e-2, 0.3)
            if t > self.stop:
                break
            points.append((t, points[-1][1]))
            t += self.edge() if self.chance(0.6) else self.time(1e-3, 0.3)
            points.append((t, self.pick((lo, hi, float(f"{lo + (hi - lo) * self.rng.random():.2g}")))))
        return "pwl(" + " ".join(f"{t:.15g} {v:g}" for t, v in points) + ")"

    def sine(self, lo, hi, cycles=20):
        late = self.time(1e-3, 0.5) if self.chance(0.6) else 0.0
        return f"sin({(lo + hi) / 2:g} {(hi - lo) / 2:g} {self.log(0.5, cycles) / self.stop:.3g} {late:g})"

    def exponential(self, lo, hi):
        a, tau = self.time(1e-3, 0.3), self.time(1e-4, 0.3)
        return f"exp({lo:g} {hi:g} {a:g} {tau:g} {a + self.time(1e-2, 0.5):.6g} {self.time(1e-4, 0.3):g})"

    def wave(self, lo, hi):
        return self.pick((self.pulse, self.pulse, self.line, self.sine, self.exponential))(lo, hi)

    def jumping(self, *levels):
        """A behavioural value that goes from level to level at chosen times, in no time."""
        t, text = 0.0, num(levels[0])
        for v in levels[1:]:
            t = float(f"{t + self.time(0.03, 0.8 / len(levels)):.4g}")
            text = f"(time > {t:g} ? {v:g} : {text})"
        return f"V = {text}"

    def volts(self):
        return self.log(0.5, 1000.0)


# The motifs ------------------------------------------------------------------

def ladder(b):
    """One to four sections of resistors, coils and capacitors behind a source."""
    volts, ohms = b.volts(), b.log(1.0, 1e6)
    top = b.node(volts, 0.0)
    plain = b.chance(0.2)     # resistors only: nothing but the source sets the steps
    if b.chance(0.8):
        b.add("V", (top, "0"), b.sine(-volts, volts, 300) if plain else b.wave(b.pick((0.0, -volts)), volts))
    else:
        b.level[top] = (volts, ohms)
        b.add("I", ("0", top), b.wave(0.0, float(f"{volts / ohms:.2g}")))
        b.add("R", (top, "0"), ohms)
    at = top
    for _ in range(b.whole(1, 4)):
        to = b.node(volts, ohms)
        r = b.log(ohms / 10, ohms * 10)
        coil = not plain and b.chance(0.3)
        if coil:
            middle = to if b.chance(0.5) else b.node(volts, ohms)
            b.add("L", (at, middle), float(f"{ohms * b.time(1e-3, 0.3):.2g}"))
            if middle != to:
                b.add("R", (middle, to), r)
        else:
            b.add("R", (at, to), r)
        if plain or b.chance(0.3):
            b.add("R", (to, "0"), b.log(ohms / 3, ohms * 100))
        # A coil without a resistor needs one somewhere, or it rings for ever.
        if not plain:
            if coil and b.chance(0.7):
                b.add("R", (to, "0"), b.log(ohms / 3, ohms * 30))
            b.add("C", (to, "0"), float(f"{b.time(1e-3 if coil else 1e-5, 1.0) / ohms:.2g}"))
        at = to
    return [top, at]


def clamp(b):
    """A diode that holds a node at a rail while a current flows into it, with or
    without a capacitor, and with or without two controlled sources that pass a
    large current through the node, which adds up to nothing."""
    rail, amps, sign = b.volts(), b.log(1e-5, 1.0), b.pick((1.0, 1.0, -1.0))
    x, r = b.node(rail, rail / amps), b.node(rail, 0.0)
    peak = sign * amps
    b.add("I", ("0", x), peak if b.chance(0.1) else b.line(0.0, peak) if b.chance(0.6) else b.pulse(0.0, peak, (1, 8)))
    b.add("R", (x, "0"), b.log(3 * rail / amps, 1e4 * rail / amps))
    b.diode(*((x, r) if sign > 0 else (r, x)))
    b.add("V", (r, "0"), sign * rail)
    if b.chance(0.5):
        b.add("C", (x, "0"), float(f"{amps * b.time(1e-5, 0.3) / rail:.2g}"))
    if b.chance(0.5):
        passing(b, x, amps)
    return [x, r]


def passing(b, x, amps):
    c = b.node(1.0, 0.0)
    b.add("V", (c, "0"), "1" if b.chance(0.6) else b.wave(0.0, 1.0))
    gm = b.log(amps, max(10.0, 100 * amps))
    b.add("G", ("0", x), gm, (c, "0"))
    b.add("G", (x, "0"), gm, (c, "0"))


def zener(b):
    """The same with a diode in breakdown to ground."""
    rail, amps = b.volts(), b.log(1e-5, 1.0)
    x = b.node(rail, rail / amps)
    b.add("I", ("0", x), b.line(0.0, amps) if b.chance(0.6) else b.pulse(0.0, amps, (1, 8)))
    b.add("R", (x, "0"), b.log(3 * rail / amps, 1e4 * rail / amps))
    b.add("D", ("0", x), b.model("DZ", f"D(is=1e-14 n=1 bv={rail:g} ibv={b.log(1e-5, 1e-2):g} nbv={b.pick((1.0, 0.1, 0.01)):g})"))
    if b.chance(0.5):
        b.add("C", (x, "0"), float(f"{amps * b.time(1e-5, 0.3) / rail:.2g}"))
    if b.chance(0.5):
        passing(b, x, amps)
    return [x]


def twoswitch(b):
    """Two switches in series between a source and a capacitor: a ramp closes the
    first and, a short time later, opens the second."""
    volts = b.volts()
    s, a, m, c = (b.node(volts, 0.0 if k == 0 else 1e3) for k in range(4))
    r, k1, k2 = b.node(1.0, 0.0), b.node(1.0, 0.0), b.node(1.0, 0.0)
    gap = b.log(1e-13, min(1e-3, b.stop / 5))
    first = b.even(0.2, 0.8)
    slope = 1.0 / b.stop
    b.add("V", (s, "0"), volts)
    b.add("V", (r, "0"), f"pwl(0 0 {b.stop:g} 1)")
    b.add("V", (k1, "0"), first)
    b.add("V", (k2, "0"), f"{first + gap * slope!r}")
    on, off = b.log(0.1, 10.0), b.log(1e11, 1e15)
    ohms = b.log(100.0, 1e5)
    b.switch(s, a, r, k1, 0.0, on=on, off=off)
    b.switch(a, m, k2, r, 0.0, on=on, off=off)
    b.add("R", (m, c), ohms)
    b.add("C", (c, "0"), float(f"{gap * b.log(0.1, 10.0) / ohms:.2g}"))
    if b.chance(0.5):
        b.deck.uic = True
    return [c]


def relax(b):
    """A comparator with hysteresis that charges a capacitor up and down."""
    volts, ohms = b.volts(), b.log(1e2, 1e6)
    out, p, n = b.node(volts, 0.0), b.node(volts, ohms), b.node(volts, ohms)
    half = volts / 2
    if b.chance(0.5):
        b.add("B", (out, "0"), f"V = {half:g} + {half:g}*tanh({b.log(1e2, 1e5) / volts:.2g}*(v({p}) - v({n})))")
    else:
        b.add("B", (out, "0"), f"V = v({p}) > v({n}) ? {volts:g} : 0")
    top = out
    if b.chance(0.5):
        top = b.node(volts, ohms)
        b.add("R", (out, top), ohms / 10)
        b.add("C", (top, "0"), float(f"{b.time(1e-6, 1e-3) / ohms * 10:.2g}"))
    ref = b.node(half, 0.0)
    b.add("V", (ref, "0"), half)
    b.add("R", (top, p), ohms)
    b.add("R", (p, ref), b.log(ohms / 3, ohms * 3))
    b.add("R", (top, n), ohms)
    b.add("C", (n, "0"), float(f"{b.time(0.01, 0.2) / ohms:.2g}"))
    # At rest the comparator would sit in the middle for ever.
    b.deck.uic = True
    b.deck.initial[n] = 0.0
    return [n, ref]


def caploop(b):
    """Capacitors in a loop with a source that jumps or has short edges."""
    volts = b.volts()
    s, x = b.node(volts, 0.0), b.node(volts, 1e4)
    levels = [0.0, volts, b.even(-volts, volts), 0.0][:b.whole(2, 4)]
    if b.chance(0.6):
        b.add("B", (s, "0"), b.jumping(*levels))
    else:
        b.add("V", (s, "0"), b.line(0.0, volts) if b.chance(0.5) else b.pulse(0.0, volts, (1, 6)))
    c1 = b.log(1e-13, 1e-6)
    c2 = b.log(c1 / 30, c1 * 30)
    b.add("C", (s, x), c1)
    b.add("C", (x, "0"), c2)
    ohms = float(f"{b.time(0.01, 100.0) / (c1 + c2):.2g}")
    b.level[x] = (volts, ohms)
    b.add("R", (x, "0"), ohms)
    if b.chance(0.5):
        b.add("C", (s, "0"), b.log(c1 / 30, c1 * 30))
    return [x, s]


def pump(b):
    """A charge pump of one to three stages of diodes and capacitors."""
    volts, c = b.log(1.0, 50.0), b.log(1e-12, 1e-6)
    supply, clock = b.node(volts, 0.0), b.node(volts, 0.0)
    b.add("V", (supply, "0"), volts)
    if b.chance(0.5):
        period, late = b.time(0.05, 0.3), b.time(0.01, 0.05)
        b.add("B", (clock, "0"), f"V = (time - {period:g}*floor(time/{period:g})) > {period / 2 + late:.3g} ? {volts:g} : 0")
    else:
        b.add("V", (clock, "0"), b.pulse(0.0, volts, (3, 20)))
    n, at = b.pick((1.0, 0.1, 0.01)), supply
    ohms = float(f"{b.stop / c:.2g}")
    for _ in range(b.whole(1, 3)):
        top, out = b.node(2 * volts, ohms), b.node(2 * volts, ohms)
        b.add("C", (clock, top), c)
        b.diode(at, top, n)
        b.diode(top, out, n)
        b.add("C", (out, "0"), b.log(c, 30 * c))
        at = out
    b.add("R", (at, "0"), b.log(ohms, 1e4 * ohms))
    return [at, supply]


def rectifier(b):
    """One diode or a bridge of four, into a resistor, with a capacitor or a coil."""
    volts, ohms = b.volts(), b.log(1.0, 1e5)
    n = b.pick((1.0, 0.1, 0.01))
    s = b.node(volts, 0.0)
    wave = b.sine(-volts, volts, 10)
    bridge, out = b.chance(0.4), b.node(volts, ohms)
    load = b.pick(("R", "C", "C", "L"))
    coil = float(f"{ohms * b.time(1e-3, 0.3):.2g}") if load == "L" else 0.0
    if bridge:
        s2 = b.node(volts, ohms)
        b.add("V", (s, s2), wave)
        for a, c in ((s, out), (s2, out), ("0", s), ("0", s2)):
            b.diode(a, c, n, coil)
    else:
        b.add("V", (s, "0"), wave)
        at = s
        if b.chance(0.5):
            at = b.node(volts, ohms)
            b.add("R", (s, at), b.log(ohms / 1000, ohms))
        b.diode(at, out, n, coil)
    if load == "L":
        to = b.node(volts, ohms)
        b.add("L", (out, to), coil)
        b.add("R", (to, "0"), ohms)
        if not bridge and b.chance(0.7):
            b.diode("0", out, n, coil)
    else:
        b.add("R", (out, "0"), ohms)
        if load == "C":
            b.add("C", (out, "0"), float(f"{b.time(1e-3, 1.0) / ohms:.2g}"))
    return [out]


def converter(b):
    """A buck or a boost stage, clocked by a pulse source or, the buck, by a
    comparator with hysteresis that looks at the output."""
    volts, ohms = b.log(3.0, 100.0), b.log(1.0, 1e3)
    cycles = b.whole(4, 25)
    period = float(f"{b.stop / cycles:.2g}")
    supply, x, out, gate = b.node(volts, 0.0), b.node(volts, ohms), b.node(volts, ohms), b.node(5.0, 0.0)
    coil = float(f"{ohms * period * b.log(0.1, 10.0):.2g}")
    cap = float(f"{period * b.log(0.3, 30.0) / ohms:.2g}")
    b.add("V", (supply, "0"), volts)
    on, off = float(f"{ohms * b.log(1e-4, 1e-2):.2g}"), float(f"{ohms * b.log(1e5, 1e9):.2g}")
    n = b.pick((1.0, 0.1, 0.01))
    buck = b.chance(0.6)
    if buck and b.chance(0.5):
        want = float(f"{volts * b.even(0.2, 0.8):.2g}")
        ripple = float(f"{want * b.log(0.01, 0.2):.2g}")
        b.add("B", (gate, "0"), f"V = v({out}) < (v({gate}) > 2.5 ? {want + ripple:.4g} : {want:g}) ? 5 : 0")
        b.deck.uic = True
    else:
        rise = min(b.edge(), float(f"{period / 50:.1e}"))
        b.add("V", (gate, "0"), f"pulse(0 5 0 {rise:g} {rise:g} {period * b.even(0.2, 0.7):.2g} {period:g})")
    if buck:
        b.switch(supply, x, gate, "0", 2.5, on=on, off=off)
        b.diode("0", x, n, coil)
        b.add("L", (x, out), coil)
    else:
        b.add("L", (supply, x), coil)
        b.switch(x, "0", gate, "0", 2.5, on=on, off=off)
        b.diode(x, out, n, coil)
    b.add("R", (out, "0"), ohms)
    if not buck or b.chance(0.7):
        b.add("C", (out, "0"), cap)
    return [out]


def coupled(b):
    """Two coupled coils: a switch interrupts the first, whose voltage a diode
    clamps to a rail, and the second feeds a load through a diode."""
    volts, ohms = b.log(3.0, 100.0), b.log(1.0, 1e4)
    cycles = b.whole(1, 12)
    period = float(f"{b.stop / cycles:.2g}")
    supply, x, y, out, gate, rail = (b.node(v, z) for v, z in
                                     ((volts, 0.0), (volts, ohms), (volts, ohms), (volts, ohms), (5.0, 0.0), (3 * volts, 0.0)))
    ratio = b.log(0.1, 10.0)
    coil = float(f"{ohms * period * b.log(0.1, 10.0):.2g}")
    b.add("V", (supply, "0"), volts)
    b.add("V", (gate, "0"), f"pulse(0 5 {b.time(1e-3, 0.05):g} {min(b.edge(), period / 50):.2g} {min(b.edge(), period / 50):.2g} "
                            f"{period * b.even(0.2, 0.7):.2g} {period:g})")
    b.add("L", (supply, x), coil)
    b.add("L", (y, "0") if b.chance(0.5) else ("0", y), float(f"{coil * ratio * ratio:.2g}"))
    k = b.pick((0.5, 0.9, 0.98, 0.999))
    b.add("K", (), f"L{b.count['L'] - 1} L{b.count['L']} {k}")
    b.switch(x, "0", gate, "0", 2.5, off=float(f"{ohms * b.log(1e3, 1e7):.2g}"), on=float(f"{ohms * b.log(1e-4, 1e-2):.2g}"))
    b.add("V", (rail, "0"), float(f"{volts * b.log(1.5, 20.0):.2g}"))
    b.diode(x, rail, None, coil * (1 - k * k))
    b.diode(y, out, None, coil * (1 - k * k) * ratio * ratio)
    load = float(f"{ohms * ratio * ratio:.2g}")
    b.add("R", (out, "0"), load)
    if b.chance(0.7):
        b.add("C", (out, "0"), float(f"{period * b.log(0.3, 30.0) / load:.2g}"))
    return [out]


def latch(b):
    """Two inverting stages that hold each other, thrown over by pulses of current
    or released from near balance, with capacitors or bare."""
    volts, ohms = b.log(0.5, 20.0), b.log(1e2, 1e5)
    p, q = b.node(volts, ohms), b.node(volts, ohms)
    steep, half = b.log(3.0, 300.0), volts / 2
    for me, other in ((p, q), (q, p)):
        o = b.node(volts, 0.0)
        b.add("B", (o, "0"), f"V = {half:g} - {half:g}*tanh({steep / volts:.3g}*(v({other}) - {half:g}))")
        b.add("R", (o, me), ohms)
    if b.chance(0.6):
        c = float(f"{b.time(1e-5, 0.03) / ohms:.2g}")
        for me in (p, q):
            b.add("C", (me, "0"), c)
    amps = float(f"{volts / ohms * b.even(1.2, 3.0):.2g}")
    for me in (p, q):
        b.add("I", ("0", me), b.pulse(0.0, amps, (1, 4)))
    apart = volts * b.log(1e-6, 0.3)
    b.deck.initial.update({p: float(f"{half + apart:.7g}"), q: float(f"{half - apart:.7g}")})
    b.deck.uic = b.deck.uic or b.chance(0.5)
    return [p, q]


def chain(b):
    """Controlled sources of all four kinds one behind the other, the first of
    which reads the current of a source of 0 V."""
    volts, ohms = b.volts(), b.log(10.0, 1e5)
    s, a = b.node(volts, 0.0), b.node(volts, ohms)
    b.add("V", (s, "0"), b.wave(0.0, volts))
    b.add("R", (s, a), ohms)
    m = b.node(volts, ohms)
    meter = b.add("V", (a, m), "0")
    b.add("R", (m, "0"), b.log(ohms / 10, 10 * ohms))
    if b.chance(0.6):
        b.add("C", (m, "0"), float(f"{b.time(1e-5, 0.3) / ohms:.2g}"))
    at = m
    for kind in [k for k in "EFGH" if b.chance(0.6)] or ["F"]:
        to = b.node(volts, 0.0 if kind in "EH" else ohms)
        if kind == "E":
            b.add("E", (to, "0"), b.log(0.1, 10.0), (at, "0"))
        elif kind == "G":
            b.add("G", ("0", to), float(f"{b.log(0.1, 10.0) / ohms:.2g}"), (at, "0"))
        elif kind == "F":
            b.add("F", ("0", to), f"{meter} {b.log(0.1, 10.0):g}")
        else:
            b.add("H", (to, "0"), f"{meter} {ohms * b.log(0.1, 10.0):.2g}")
        b.add("R", (to, "0"), b.log(ohms / 3, 3 * ohms))
        if b.chance(0.5):
            b.add("C", (to, "0"), float(f"{b.time(1e-5, 0.3) / ohms:.2g}"))
        at = to
    return [m, at]


def microstep(b):
    """A large capacitor between two sources, one of which makes a step of
    microvolts: a pulse of current that no voltage shows."""
    volts, tiny = b.volts(), b.log(1e-7, 1e-4)
    a, x = b.node(volts, 0.0), b.node(tiny, 0.0)
    b.add("V", (a, "0"), volts)
    at, width = b.time(0.1, 0.8), b.time(1e-5, 1e-2)
    b.add("C", (a, x), b.log(1e-9, 1e-4))
    if b.chance(0.6):
        b.add("B", (x, "0"), f"V = {tiny:g}*(0.5 + 0.5*tanh((time - {at:g})/{width:g}))")
    else:
        b.add("V", (x, "0"), f"pwl(0 0 {at:g} 0 {at + width:.8g} {tiny:g})")
    if b.chance(0.3):
        b.add("R", (a, "0"), b.log(1e3, 1e9))
    return [a, x]


def steer(b):
    """The charge pump of a phase-locked loop: two switches send a steady current into a
    filter or past it, one opening as the other closes, and a behavioural source takes
    current out of the filter again."""
    volts, amps = b.log(1.0, 10.0), b.log(1e-6, 1e-2)
    ohms = float(f"{volts / amps:.2g}")
    top, out, rest = b.node(volts, ohms), b.node(volts, ohms), b.node(volts, 0.0)
    clock, five, inner = b.node(5.0, 0.0), b.node(5.0, 0.0), b.node(volts, ohms)
    b.add("V", (rest, "0"), float(f"{volts / 2:g}"))
    b.add("I", (rest, top), amps)
    b.add("V", (clock, "0"), b.pulse(0.0, 5.0, (3, 20)))
    b.add("V", (five, "0"), 5.0)
    on, off = float(f"{ohms * b.log(1e-4, 1e-2):.2g}"), float(f"{ohms * b.log(1e3, 1e7):.2g}")
    b.switch(top, out, clock, "0", 2.5, on=on, off=off)
    b.switch(top, rest, five, clock, 2.5, on=on, off=off)
    if b.chance(0.5):
        b.add("C", (top, "0"), float(f"{b.time(1e-6, 1e-3) / ohms:.2g}"))
    c = float(f"{b.time(0.01, 1.0) / ohms:.2g}")
    b.add("R", (out, inner), b.log(ohms / 30, ohms))
    b.add("C", (inner, "0"), c)
    b.add("C", (out, "0"), float(f"{c * b.log(0.01, 1.0):.2g}"))
    drawn = f"{amps * b.even(0.2, 0.8):.2g}"
    b.add("B", (out, "0"), f"I = {drawn}*tanh(v({out})/{volts / 4:.2g})" if b.chance(0.6) else f"I = v({out})/{ohms:g}*(1 + 0.2*v({out})/{volts:g})")
    return [out]


def breaker(b):
    """A switch that closes when the current of a source is above a threshold, with or
    without hysteresis, and empties a capacitor."""
    volts, ohms, high, load = b.volts(), b.log(10.0, 1e5), b.volts(), b.log(10.0, 1e5)
    s, m, a, x = b.node(volts, 0.0), b.node(volts, ohms), b.node(high, 0.0), b.node(high, load)
    peak = volts / ohms
    b.add("V", (s, "0"), b.wave(b.pick((0.0, -volts)), volts))
    b.add("R", (s, m), ohms)
    meter = b.add("V", (m, "0"), "0")
    b.add("V", (a, "0"), high)
    b.add("R", (a, x), load)
    b.add("C", (x, "0"), float(f"{b.time(1e-4, 0.3) / load:.2g}"))
    b.relay(x, "0", meter, float(f"{peak * b.even(0.2, 0.8):.2g}"), float(f"{peak * b.even(0.01, 0.15):.2g}") if b.chance(0.5) else 0.0)
    return [x]


def precharged(b):
    """Capacitors, and at times a coil, that start with a charge and a current of their own."""
    volts, ohms = b.volts(), b.log(10.0, 1e5)
    p, q = b.node(volts, ohms), b.node(volts, ohms)

    def start(most):
        return f"{most * b.even(-1.0, 1.0):.3g}"

    for n in (p, q):
        b.add("C", (n, "0"), f"{b.time(1e-4, 1.0) / ohms:.2g} ic={start(volts)}")
        b.add("R", (n, "0"), b.log(ohms, 1e3 * ohms))
    if b.chance(0.3):
        # A third one that agrees with the two.
        one, two = (float(b.deck.at(n)[0].tail.split("ic=")[1]) for n in (p, q))
        b.add("C", (p, q), f"{b.time(1e-5, 0.1) / ohms:.2g} ic={one - two:.12g}")
    if b.chance(0.5):
        m = b.node(volts, ohms)
        b.add("L", (p, m), f"{ohms * b.time(1e-3, 0.3):.2g} ic={start(volts / ohms)}")
        b.add("R", (m, q), b.log(ohms / 10, ohms))
    else:
        b.add("R", (p, q), ohms)
    b.deck.uic = True
    return [p, q]


def together(b):
    """Two to four things that happen at one time, or a few of the engine's instants apart:
    corners and jumps of sources, and a switch that a ramp closes just then."""
    volts, ohms = b.volts(), b.log(10.0, 1e5)
    x = b.node(volts, ohms)
    at = b.time(0.1, 0.6)
    b.add("R", (x, "0"), b.log(ohms / 3, 30 * ohms))
    if b.chance(0.7):
        b.add("C", (x, "0"), float(f"{b.time(1e-5, 0.1) / ohms:.2g}"))
    for _ in range(b.whole(2, 3)):
        s, to = b.node(volts, 0.0), b.even(-volts, volts)
        t = at * (1 + b.pick((0, 0, 0.5, 1, 1.5, 3, 10, 100)) * INSTANT)
        if b.chance(0.5):
            b.add("B", (s, "0"), f"V = (time > {t!r} ? {to:g} : 0)")
        else:
            edge = b.edge() if b.chance(0.7) else 3 * INSTANT * t
            b.add("V", (s, "0"), f"pwl(0 0 {t!r} 0 {t + edge!r} {to:g})")
        if b.chance(0.7):
            b.add("R", (s, x), b.log(ohms / 3, 3 * ohms))
        else:
            b.add("C", (s, x), float(f"{b.time(1e-5, 0.1) / ohms:.2g}"))
    if b.chance(0.4):
        r = b.node(1.0, 0.0)
        b.add("V", (r, "0"), f"pwl(0 0 {b.stop!r} 1)")
        b.add("S", (x, "0"), b.model("SW", f"sw(vt={at / b.stop!r} vh=0 ron={b.log(ohms / 1000, ohms):g} roff={ohms * 1e6:g})"), (r, "0"))
    return [x]


def dropper(b):
    """A few volts behind a source of up to 1 kV: a resistor or a capacitor, and a zener
    diode or two diodes to rails that clamp what is left."""
    high, low, amps = b.log(50.0, 1000.0), b.log(0.5, 20.0), b.log(1e-4, 1.0)
    s, x = b.node(high, 0.0), b.node(low, low / amps)
    wave = b.sine(-high, high) if b.chance(0.5) else b.pulse(0.0, high)
    b.add("V", (s, "0"), wave)
    if b.chance(0.7):
        b.add("R", (s, x), float(f"{high / amps:.2g}"))
    else:
        b.add("C", (s, x), float(f"{amps * b.time(0.01, 1.0) / high:.2g}"))
        b.add("R", (s, x), float(f"{100 * high / amps:.2g}"))
    b.add("R", (x, "0"), b.log(low / amps, 1e3 * low / amps))
    if b.chance(0.5):
        b.add("D", ("0", x), b.model("DZ", f"D(is=1e-14 n=1 bv={low:g} ibv={b.log(1e-5, 1e-2):g} nbv={b.pick((1.0, 0.1)):g})"))
    else:
        rail = b.node(low, 0.0)
        b.add("V", (rail, "0"), low)
        b.diode(x, rail)
        b.diode("0", x)
    if b.chance(0.5):
        b.add("C", (x, "0"), float(f"{amps * b.time(1e-4, 0.3) / low:.2g}"))
    return [x]


def pair(b):
    """A pair of bipolar transistors that a source tips over, with a steady current out of
    their emitters."""
    volts, amps, sign = b.log(2.0, 15.0), b.log(1e-5, 1e-2), b.pick((1.0, -1.0))
    ohms = float(f"{volts / amps * b.even(0.2, 0.8):.2g}")
    rail, one, two = b.node(volts, 0.0), b.node(volts, ohms), b.node(volts, ohms)
    base, foot = b.node(0.1, 0.0), b.node(1.0, ohms)
    b.add("V", (rail, "0"), sign * volts)
    text = f"(is={b.log(1e-17, 1e-14):g} bf={b.log(30.0, 300.0):g} vaf={b.log(20.0, 200.0):g}"
    if b.chance(0.7):
        text += f" cje={b.log(1e-14, 1e-12):g} cjc={b.log(1e-14, 1e-12):g} tf={b.log(1e-12, 1e-9):g}"
    model = b.model("QP", ("npn" if sign > 0 else "pnp") + text + ")")
    swing = b.log(0.02, 1.0)
    b.add("V", (base, "0"), b.wave(-swing, swing))
    for c, at in ((one, base), (two, "0")):
        b.add("R", (rail, c), ohms)
        b.add("Q", (c, at, foot), model)
        if b.chance(0.4):
            b.add("C", (c, "0"), float(f"{b.time(1e-5, 0.03) / ohms:.2g}"))
    b.add("I", (foot, "0"), sign * amps)
    return [two]


CARDS = ("level=8 version=3.2 k1=0.5 k2=0", "level=14 version=4.5 tnoimod=1", "level=54 version=4.6 tnoimod=1")


def stage(b):
    """One or two inverters of transistors with model cards of their own, BSIM3 or BSIM4."""
    vdd = b.even(1.2, 3.3)
    supply, at = b.node(vdd, 0.0), b.node(vdd, 0.0)
    b.add("V", (supply, "0"), vdd)
    b.add("V", (at, "0"), b.pulse(0.0, vdd, (1, 6)))
    card = b.pick(CARDS)
    n, p = b.model("MN", f"nmos({card})"), b.model("MP", f"pmos({card})")
    wide, long = b.log(1e-6, 1e-4), b.log(1.5e-7, 1e-6)
    for _ in range(b.whole(1, 2)):
        to = b.node(vdd, 1e4)
        for gate, rail, w in ((n, "0", wide), (p, supply, 2 * wide)):
            b.add("M", (to, at, rail, rail), f"{gate} w={w:g} l={long:g} ad={w * 5e-7:.3g} as={w * 5e-7:.3g} pd={2 * w + 1e-6:.3g} ps={2 * w + 1e-6:.3g}")
        if b.chance(0.6):
            b.add("C", (to, "0"), b.log(1e-15, 1e-11))
        at = to
    return [at]


# With --kit --------------------------------------------------------------------

def fet(b, kind, d, g, s, body, w):
    """A transistor with the area and the perimeter of its drain and source, for
    diffusions 0.29 um long, as tests/referee/circuits/fets.inc has them."""
    area, rim = float(f"{0.29 * w:.4g}"), float(f"{2 * (w + 0.29):.4g}")
    b.add("X", (d, g, s, body), f"sky130_fd_pr__{kind}_01v8 w={w:g} l=0.15 ad={area:g} as={area:g} pd={rim:g} ps={rim:g}")


def inverter(b):
    """One to three inverters behind a source."""
    vdd, at = b.node(1.8, 0.0), b.node(1.8, 0.0)
    b.add("V", (vdd, "0"), "1.8")
    b.add("V", (at, "0"), b.pulse(0.0, 1.8, (1, 4)))
    w = b.even(0.5, 5.0)
    for _ in range(b.whole(1, 3)):
        to = b.node(1.8, 5e3)
        fet(b, "pfet", to, at, vdd, vdd, 2 * w)
        fet(b, "nfet", to, at, "0", "0", w)
        if b.chance(0.5):
            b.add("C", (to, "0"), b.log(1e-16, 1e-13))
        at = to
    return [at]


def gate(b):
    """A transmission gate, both transistors on, between two sources that move."""
    vdd, left, right = b.node(1.8, 0.0), b.node(1.8, 0.0), b.node(1.8, 0.0)
    b.add("V", (vdd, "0"), "1.8")
    b.add("B", (left, "0"), b.jumping(0.0, 1.8, 0.0)) if b.chance(0.5) else b.add("V", (left, "0"), b.line(0.0, 1.8))
    if b.chance(0.5):
        b.add("B", (right, "0"), b.jumping(0.0, b.pick((0.9, 1.8))))
    else:
        b.add("R", (right, "0"), b.log(1e3, 1e6))
        b.add("C", (right, "0"), b.log(1e-16, 1e-13))
    w = b.even(0.5, 10.0)
    fet(b, "nfet", left, vdd, right, "0", w)
    fet(b, "pfet", left, "0", right, vdd, 2 * w)
    return [right]


def kitlatch(b):
    """Two inverters that drive each other, released from near balance."""
    vdd, p, q = b.node(1.8, 0.0), b.node(1.8, 5e3), b.node(1.8, 5e3)
    b.add("V", (vdd, "0"), "1.8")
    w = b.even(0.5, 5.0)
    for me, other in ((p, q), (q, p)):
        fet(b, "pfet", me, other, vdd, vdd, 2 * w)
        fet(b, "nfet", me, other, "0", "0", w)
    if b.chance(0.5):
        c = b.log(1e-16, 3e-14)
        b.add("C", (p, "0"), c)
        b.add("C", (q, "0"), c)
    middle, apart = b.even(0.8, 0.9), b.log(1e-7, 0.1)
    b.deck.initial.update({p: float(f"{middle + apart:.9g}"), q: float(f"{middle - apart:.9g}")})
    return [p, q]


MOTIFS = {f.__name__: f for f in (ladder, clamp, zener, twoswitch, relax, caploop, pump, rectifier, converter, coupled, latch,
                                  chain, microstep, steer, breaker, precharged, together, dropper, pair, stage)}
KIT = {f.__name__: f for f in (inverter, gate, kitlatch)}


# Putting them together ----------------------------------------------------------

def join(b, ports, new):
    """Joins two motifs at one port of each: one node, a resistor, a capacitor or a
    controlled source."""
    one, two = b.pick(ports), b.pick(new)
    (v1, z1), (v2, z2) = b.level[one], b.level[two]
    how = b.pick(("node", "node", "R", "C", "G"))
    if how == "node" and 0.03 < v1 / v2 < 30:
        merged = b.deck.renamed({two: one})
        if ill_posed(merged) is None:
            b.deck.elements, b.deck.initial = merged.elements, merged.initial
            b.level[one] = (max(v1, v2), min(z1, z2))
            return "node"
    ohms = max(z1, z2, 1.0)
    if how == "C":
        b.add("C", (one, two), float(f"{b.time(1e-5, 0.1) / ohms:.2g}"))
        return "C"
    if how == "G" and z2 > 0:
        b.add("G", ("0", two), float(f"{b.log(0.03, 1.0) * v2 / z2 / v1:.2g}"), (one, "0"))
        return "G"
    b.add("R", (one, two), float(f"{ohms * b.log(0.3, 30.0):.2g}"))
    return "R"


def metered(b):
    """Ammeters in series with what the record does not tell, at up to two nodes
    that have a capacitor, so that their charge can be balanced."""
    deck, count = b.deck, 0
    for n in deck.nodes():
        here = deck.at(n)
        dark = [e for e in here if not (e.kind in "RC" or e.recorded)]
        # The kit's transistors are left as they are.
        if not any(e.kind == "C" for e in here) or not dark or any(e.kind == "X" for e in dark):
            continue
        if len(dark) > 3 or len(deck.nodes()) + len(dark) > MOST_NODES or not b.chance(0.7):
            continue
        for e in dark:
            m = b.node(*b.level[n])
            nodes = [m if x == n else x for x in e.nodes]
            deck.elements[deck.elements.index(e)] = Element(e.name, nodes, e.controls, e.tail)
            b.add("V", (n, m), "0")
            if n in deck.initial:
                deck.initial[m] = deck.initial[n]
        count += 1
        if count == 2:
            break


def attempt(b, names):
    ports = []
    for name in names:
        new = {**MOTIFS, **KIT}[name](b)
        if ports:
            join(b, ports, new)
        ports += [p for p in new if p in b.deck.nodes()]


def circuit(seed, motifs=None, kit=False):
    """The deck of a seed.  `motifs`: the names to choose from; by default all, and
    with `kit` those of the kit as well, one of which is then always there."""
    chooser = random.Random(seed)
    names = list(motifs or MOTIFS)
    kits = [n for n in names if n in KIT] or (list(KIT) if kit else [])
    plain = [n for n in names if n not in KIT]
    for again in range(100):
        b = Builder(seed * 1000 + again)
        chosen = []
        for k in range([1, 1, 1, 2, 2, 3][int(chooser.random() * 6)]):
            pool = kits if (k == 0 and kits) or not plain else plain
            chosen.append(pool[int(chooser.random() * len(pool))])
        if any(n in KIT for n in chosen):
            b.stop = b.deck.stop = b.log(1e-9, 1e-7)
        elif "stage" in chosen:
            b.stop = b.deck.stop = b.log(1e-8, 1e-5)
        attempt(b, chosen)
        if len(b.deck.nodes()) > MOST_NODES or ill_posed(b.deck):
            continue
        metered(b)
        deck = b.deck
        # A voltage that a source holds is not given another one.
        fixed = held(deck)
        deck.initial = {n: v for n, v in deck.initial.items() if n in deck.nodes() and fixed.find(n) != fixed.find("0")}
        if b.chance(0.25):
            deck.options["method"] = b.pick(("trap", "gear", "trbdf2"))
        deck.step = float(f"{b.stop / b.log(10.0, 1000.0):.2g}")
        deck.notes = {"title": f"fuzz seed {seed}: {' + '.join(chosen)}", "seed": seed, "motifs": ",".join(chosen),
                      "reltol": b.pick(("0.01", "0.001", "0.0001"))}
        return deck
    raise ValueError(f"seed {seed}: no circuit in 100 attempts")


def digest():
    """A number for the generator: another one if any of the first decks is another.  The variable that names the kit is
    left out, because the public tree has another name for it and the same decks."""
    text = "".join(circuit(s, None, s % 2 == 0).text() for s in range(1, 200))
    return hashlib.sha256(re.sub(r'"\$\{\w+\}"', '"KIT"', text).encode()).hexdigest()[:16]
