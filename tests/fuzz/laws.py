# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""What the equations of single elements say about the rows of one record.

A row is a point that the simulator solved: the first rule of the engine's contract.
So at every row a source has the voltage that its line in the deck gives it, and at a
node where no charge is stored the currents of all elements add up to nothing, each
computed from the recorded voltages by the element's own equation.  No second run and no
reference is needed, and no error of a step excuses anything.
"""
import math
from bisect import bisect_right
from fractions import Fraction

import exact
from deck import card
from distance import ABSTOL, ROUNDING, VNTOL, Apart

THERMAL = 1.38064852e-23 * 300.15 / 1.6021766208e-19    # volts, at 27 C
GMIN = 1e-12
FAR = 100           # thermal voltages beyond which a current means nothing: simulators go on in a straight line somewhere there
KNEE = 45           # thermal voltages before a breakdown voltage in which the breakdown begins to conduct


def junction(v, vt):
    """The current of an ideal junction in units of its saturation current."""
    return math.expm1(v / vt) if v >= -3 * vt else -1 - (3 * vt / math.e / v) ** 3


class Rows:
    """The rows of a record, seen through the elements of its deck."""

    def __init__(self, deck, rec, reltol, limit):
        self.deck, self.rec, self.reltol, self.limit, self.volts = deck, rec, reltol, limit, {**rec.data, "0": [0.0] * len(rec)}
        stop, longest = rec.t[-1], min(deck.step, deck.stop / 50)
        self.near = [exact.nearly(s, stop) for s in rec.t], [exact.crossing(s, stop, longest) for s in rec.t]
        self.judged = exact.solved(rec, longest)
        if deck.uic:
            self.judged[0] = False

    def between(self, nodes):
        a, b = (self.volts[n] for n in nodes)
        return [p - q for p, q in zip(a, b)]

    def most(self, nodes):
        return max(max(map(abs, self.volts[n])) for n in nodes)

    def given(self, e):
        """The values that a source may have at each row: those shortly before and after it."""
        w = exact.wave(e, Fraction(self.deck.stop))
        corners = [(float(t), float(v), float(r)) for t, v, r in w.corners]
        modes = [(float(t), float(decay), float(turn or 0), start, [float(x) for x in weights]) for t, decay, turn, start, weights in w.modes]
        starts, jumps = [c[0] for c in corners], {float(t) for t in w.jumps}

        def value(s, k):
            t, v, r = corners[k]
            v += r * (s - t)
            for since, decay, turn, start, weights in modes:
                if s > since:
                    h = s - since
                    swing = (math.sin(turn * h), math.cos(turn * h)) if len(start) == 2 else (1.0,)
                    v += math.exp(-decay * h) * sum(x * y for x, y in zip(swing, weights))
                elif len(start) == 1 and s == since:
                    v += weights[0]
            return v

        rows = []
        for s, near, wide in zip(self.rec.t, *self.near):
            here = max(bisect_right(starts, s) - 1, 0)
            found = [value(s, here)]
            for k in (here - 1, here, here + 1):
                if 0 < k < len(starts) and abs(s - starts[k]) <= (wide if starts[k] in jumps else near):
                    found += [value(starts[k], k - 1), value(starts[k], k)]
            rows.append(found)
        return rows

    def sources(self):
        """The largest distance of a source from its own voltage, in tolerances."""
        worst = Apart()
        for e in self.deck.elements:
            if not e.is_voltage or e.nodes[0] == e.nodes[1]:
                continue
            try:
                if e.kind == "E":
                    right = [[float(e.tail.split()[0]) * v] for v in self.between(e.controls)]
                elif e.kind == "H":
                    source, ohms = e.tail.split()[:2]
                    right = [[float(ohms) * i] for i in self.rec.data[f"i({source.lower()})"]]
                else:
                    right = self.given(e)
            except exact.Unknown:
                continue
            own = self.between(e.nodes)
            one = self.reltol * max(max(abs(v) for v in r) for r in right) + VNTOL
            blur = ROUNDING * max(self.most(e.nodes), self.most(e.controls) if e.controls else 0.0)
            for t, y, r, judged in zip(self.rec.t, own, right, self.judged):
                if judged:
                    worst.add(max(min(abs(y - v) for v in r) - blur, 0.0) / one, f"voltage of {e.name.lower()}", "row", t)
        return worst

    def moves(self, y):
        """How far a column moves near each row while the engine crosses a jump."""
        t = self.rec.t
        slopes = [abs(q - p) / max(b - a, 1e-300) for a, b, p, q in zip(t, t[1:], y, y[1:])]
        jumps = [abs(q - p) for p, q in zip(y, y[1:])]
        return [max((min(slopes[j] * wide, jumps[j]) for j in (k - 1, k) if 0 <= j < len(slopes)), default=0.0)
                for k, wide in enumerate(self.near[1])]

    def current(self, e):
        """What flows from the first node of an element to the second at every row, as lists of
        what it may be; an empty list where nothing can be said.  With it what the digits of
        the voltages leave open.  None if the current is not known at all."""
        if e.recorded:
            return [[i] for i in self.rec.data[f"i({e.name.lower()})"]], 0.0
        words = e.tail.split()
        if e.kind == "R":
            return [[v / float(words[0])] for v in self.between(e.nodes)], ROUNDING * self.most(e.nodes) / float(words[0])
        if e.kind == "G":
            return [[float(words[0]) * v] for v in self.between(e.controls)], ROUNDING * self.most(e.controls) * abs(float(words[0]))
        if e.kind == "F":
            return [[float(words[1]) * i] for i in self.rec.data[f"i({words[0].lower()})"]], 0.0
        if e.kind in "IB":
            try:
                return self.given(e), 0.0
            except exact.Unknown:
                return None
        if e.is_switch:
            c = card(self.deck, e)
            if e.kind == "S":
                control, at, width, floor = self.between(e.controls), c["vt"], c["vh"], VNTOL
            else:
                control, at, width, floor = self.rec.data[f"i({words[0].lower()})"], c["it"], c["ih"], ABSTOL
            band, moves = abs(width) + self.limit * (self.reltol * max(map(abs, control)) + floor), self.moves(control)
            # It may be on either side of a threshold that is closer than the limit, or that the
            # control passes so near to this row that the engine cannot tell the two times apart.
            return [[v / r for r in ([c["ron"]] if x - m > at + band else [c["roff"]] if x + m < at - band else [c["ron"], c["roff"]])]
                    for v, x, m in zip(self.between(e.nodes), control, moves)], ROUNDING * self.most(e.nodes) / c["ron"]
        if e.kind == "D":
            c = card(self.deck, e)
            if set(c) - {"is", "n", "bv", "ibv", "nbv"}:
                return None
            vt, least = c["n"] * THERMAL, -max(c.get("bv", math.inf) - KNEE * c.get("nbv", c["n"]) * THERMAL, 0.0)
            rows = [[c["is"] * junction(v, vt) + GMIN * v] if least <= v < FAR * vt else [] for v in self.between(e.nodes)]
            return rows, ROUNDING * self.most(e.nodes) / vt * max((abs(r[0]) for r in rows if r), default=0.0)
        return None

    def balances(self):
        """The largest sum of the currents at a node without storage, in tolerances of the
        largest current there."""
        worst = Apart()
        for n in self.deck.nodes():
            terms, free, known = [], 0.0, True
            for e in self.deck.at(n):
                if e.nodes[0] == e.nodes[1] or e.kind == "K":
                    continue
                found = self.current(e)
                if found is None:
                    known = False
                    break
                terms.append((1.0 if e.nodes[0] == n else -1.0, found[0]))
                free += found[1]
            if not known or len(terms) < 2 or not all(any(rows) for _, rows in terms):
                continue
            sums, most = [], max(min(map(abs, i)) for _, rows in terms for i in rows if i)
            for k in range(len(self.rec)):
                rest = [0.0]
                for sign, rows in terms:
                    rest = [r + sign * i for r in rest for i in rows[k]]
                if rest and self.judged[k]:
                    sums.append((min(map(abs, rest)), self.rec.t[k]))
            if sums:
                off, t = max(sums)
                worst.add(max(off - free, 0.0) / (self.reltol * most + ABSTOL), f"currents at node {n}", "balance", t)
        return worst
