# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""The exact answer of a linear circuit, without a simulator.

Known are resistors, capacitors, coils and their coupling, the four controlled
sources, independent sources that are constant, pwl, pulse, sin or exp, and
behavioural sources that jump between constants at given times.  Everything else
raises Unknown.

1. The circuit's equations E z' + F z = u(t), z the voltages of the nodes and the
   currents of sources and coils, are written with rational numbers: the values
   of the deck as they stand there.  Elimination, exact again, takes them apart:

       w' = A w + B u          the few states that remain, which never jump
       z  = Z w + D0 u + D1 u'

   D1 is what makes the current of a source at a capacitor.  Where u jumps, D1
   times the jump is the charge that moves in no time.
2. Between two corners of the sources u is a straight line.  What a sine or an
   exponential adds are states of their own.  So one constant matrix M governs
   the time between two events, and the solution is made of exp(M h) and its
   integrals.  They are computed for h = q, 2 q, 4 q ... with 50 digits: by their
   series for the first, by the addition theorem for the others.  All times are
   multiples of q, which is 2^-64 of the run or less.
3. A solution is carried from row to row of a record with these matrices, one for
   each binary digit of the time between two rows, in double precision, or with
   all digits where `exact` asks for that.  An error of a row is carried on in the
   same way, so that it can be told what each step adds to the row that it began
   with, and what comes together in the whole run.
"""
import re
import sys
from decimal import MAX_EMAX, MIN_EMIN, Decimal, localcontext
from fractions import Fraction
from itertools import product
from math import prod
from operator import mul

from distance import ABSTOL, FIRST, SLACK, Apart, against_all, floor_of, running, short_steps

DIGITS = 50
LEVELS = 64         # doublings from the shortest time to the length of the run, at least
SERIES = Decimal("0.01")    # the largest norm of M q
# Two times are one to the engine if they are closer than this part of themselves (time.rs).
# A step that ends at a corner may miss it by one such instant, and so may the corner.
INSTANT = 2 * 4096 * sys.float_info.epsilon
# A jump that the engine has to find is crossed in a step of a millionth of the longest one, or
# of a few instants (docs/architecture.md, "Jumps").  The point before it may be as far away.
CROSSING, FEW = 2e-6, 8


def nearly(t, stop):
    """How far from time t a corner may be and still be at t."""
    return INSTANT * max(t, FIRST * stop)


def crossing(t, stop, longest):
    """How far from time t a jump may be and still be at t, and the longest step that crosses one."""
    return max(FEW * nearly(t, stop), CROSSING * longest)


def slow(t, longest):
    """For every row whether it ends a step that is longer than one that crosses a jump."""
    return [True] + [b - a > crossing(b, t[-1], longest) for a, b in zip(t, t[1:])]


def solved(rec, longest):
    """For every row of a record whether its currents are those of a point that was solved.  The row
    that ends the crossing of a jump, a second row right after a corner and one within a step may be
    written so that the lines hold the charge that moved, and then the currents there are only that
    charge."""
    found = slow(rec.t, longest)
    return found if rec.is_point is None else [a and b for a, b in zip(found, rec.is_point)]


class Unknown(Exception):
    """This is no circuit with an exact answer here."""


# Sources ---------------------------------------------------------------------

class Wave:
    """A source: straight pieces, plus modes that start at a time and die out or swing.

    `corners` is a list of (time, value, slope), each good until the next, the first
    at time 0.  `modes` is a list of (time, decay, angular frequency or None, start
    values, weights): a mode of one state decays, one of two states swings as well."""

    def __init__(self, corners, modes=()):
        self.corners, self.modes = corners, list(modes)
        # A mode that starts at a corner takes up what the straight piece jumps there.
        started = {m[0] for m in self.modes}
        self.jumps = {t: (v + r * (t - a), w) for (a, v, r), (t, w, _) in zip(corners, corners[1:])
                      if v + r * (t - a) != w and t not in started}


def numbers(tail):
    return [Fraction(w) for w in tail.partition("(")[2].rstrip(") ").split()]


def pi(digits):
    """By Machin's formula."""
    with localcontext() as c:
        c.prec = digits + 10

        def arctan(k):
            total = power = Decimal(1) / k
            n = 1
            while abs(power) > Decimal(10) ** -(digits + 8):
                power /= -k * k
                n += 2
                total += power / n
            return total

        return 4 * (4 * arctan(5) - arctan(239))


PI = pi(DIGITS + 10)


def thrown(text):
    """[(time, value from then on)] of a constant or of `(time > t ? v : text)`, the last throw first."""
    m = re.fullmatch(r"\(?time > ([\d.e+-]+) \? ([\d.e+-]+) : (.+?)\)?", text)
    if m:
        return [(Fraction(m.group(1)), Fraction(m.group(2)))] + thrown(m.group(3))
    try:
        return [(Fraction(-1), Fraction(text.strip("()")))]
    except ValueError:
        raise Unknown(f"a behavioural source that is no list of jumps: {text}") from None


def wave(e, stop):
    """The Wave of a source, up to the time `stop`."""
    tail = e.tail.strip()
    form = tail.partition("(")[0].strip().lower()
    if e.kind == "B":
        levels = thrown(re.sub(r"^[viVI]\s*=\s*", "", tail))
        times = sorted({t for t, _ in levels if 0 < t < stop} | {Fraction(0)})
        # At its own time a jump has not come yet; just after it, it has.
        return Wave([(t, next(v for s, v in levels if t > s or t == s and s > 0), Fraction(0)) for t in times])
    if "(" not in tail:
        try:
            return Wave([(Fraction(0), Fraction(tail.split()[-1]), Fraction(0))])
        except (ValueError, IndexError):
            raise Unknown(f"a source that is not known here: {tail}") from None
    n = numbers(tail)
    if form == "pwl":
        points = [q for p, q in zip([None, *zip(n[::2], n[1::2])], zip(n[::2], n[1::2])) if p != q]
        if points[0][0] < 0 or any(a >= b for (a, _), (b, _) in zip(points, points[1:])):
            raise Unknown("a pwl source whose times do not rise from 0")
        corners = [(Fraction(0), points[0][1], Fraction(0))]
        for (a, p), (b, q) in zip(points, points[1:]):
            corners.append((a, p, (q - p) / (b - a)))
        corners.append((points[-1][0], points[-1][1], Fraction(0)))
        return Wave([c for c in corners if c[0] <= stop][points[0][0] == 0:])
    if form == "pulse" and len(n) == 7 and min(n[3:]) > 0:
        low, high, late, rise, fall, width, period = n
        corners, k = [(Fraction(0), low, Fraction(0))], 0
        while late + k * period <= stop:
            t = late + k * period
            for at, corner in ((t, (low, (high - low) / rise)), (t + rise, (high, Fraction(0))),
                               (t + rise + width, (high, (low - high) / fall)), (t + rise + width + fall, (low, Fraction(0)))):
                if at < late + (k + 1) * period and at <= stop:
                    corners.append((at, *corner))
            k += 1
        return Wave(corners[late == 0:])
    if form == "sin" and 3 <= len(n) <= 5:
        middle, swing, freq, late, decay = (n + [Fraction(0)] * 2)[:5]
        return Wave([(Fraction(0), middle, Fraction(0))], [(late, decay, 2 * PI * number(freq), (0, 1), (swing, Fraction(0)))])
    if form == "exp" and len(n) == 6 and n[4] >= n[2]:
        low, high, first, tau, second, tau2 = n
        up = high - low
        return Wave([(Fraction(0), low, Fraction(0)), (first, high, Fraction(0)), (second, low, Fraction(0))][first == 0:],
                    [(first, 1 / tau, None, (1,), (-up,)), (second, 1 / tau2, None, (1,), (up,))])
    raise Unknown(f"a source that is not known here: {tail}")


def number(x, digits=DIGITS + 10):
    """A fraction as a Decimal."""
    with localcontext() as c:
        c.prec, c.Emax, c.Emin = digits, MAX_EMAX, MIN_EMIN
        return Decimal(x.numerator) / x.denominator if isinstance(x, Fraction) else Decimal(x)


# Equations -------------------------------------------------------------------

def add(row, other, c):
    """row += c * other, for rows that are dicts without zeros."""
    for k, v in other.items():
        x = row.get(k, 0) + c * v
        if x:
            row[k] = x
        else:
            row.pop(k, None)


def solve(rows, wanted):
    """Gauss and Jordan.  Of each row that has a column which `wanted` ranks (None: not
    wanted) the best is solved for.  Returns {column: the row, with 1 there} and the
    rows in which no wanted column is left."""
    solved, rest = {}, []
    for row in rows:
        row = dict(row)
        for column in [k for k in row if k in solved]:
            add(row, solved[column], -row[column])
        ranked = [(r, str(k), k) for k, r in ((k, wanted(k)) for k in row) if r is not None]
        if not ranked:
            rest.append(row)
            continue
        column = min(ranked)[2]
        c = 1 / row[column]
        row = {k: v * c for k, v in row.items()}
        for other in solved.values():
            if column in other:
                add(other, row, -other[column])
        solved[column] = row
    return solved, rest


class System:
    """E z' + F z = v taken apart, for any v on the right side.  `rows` are dicts with
    the columns ("E", j), ("F", j) and (0, i), the last for the input i.  `rank` says
    how gladly the unknown j is kept as a state: the highest are kept."""

    def __init__(self, rows, rank):
        def rate(k):
            return 0 if k[0] == "E" else None

        def constant(k):
            return rank[k[1]] if k[0] == "F" else None

        current, algebraic = rows, []
        for _ in range(len(rank) + 2):
            rates, rest = solve(current, rate)
            if not rest:
                break
            if any(not any(k[0] == "F" for k in row) for row in rest):
                raise Unknown("equations that contradict or repeat each other")
            algebraic += rest
            # What holds at all times may be differentiated.
            current = list(rates.values()) + [{("E", k[1]) if k[0] == "F" else (k[0] + 1, k[1]): v for k, v in row.items()} for row in rest]
        else:
            raise Unknown("equations without a solution")
        bound = solve(algebraic, constant)[0]
        self.states = states = [j for j in rank if ("F", j) not in bound]
        # Every unknown by the states and the inputs with their derivatives.
        z = {j: {k: (-v if k[0] == "F" else v) for k, v in bound["F", j].items() if k != ("F", j)} if ("F", j) in bound
             else {("F", j): Fraction(1)} for j in rank}
        slope = {j: {} for j in states}
        for j in states:
            for k, v in rates["E", j].items():
                if k[0] == "F":
                    add(slope[j], z[k[1]], -v)
                elif k[0] != "E":
                    add(slope[j], {k: 1}, v)
        # y' = A y + b0 v + b1 v' + b2 v'' ... becomes w' = A w + B v by w = y - c0 v - c1 v' ...,
        # with c(n-1) = b(n) + A c(n) and B = b0 + A c0.
        order = max((k[0] for row in slope.values() for k in row if k[0] != "F"), default=0)
        c = {j: {} for j in states}
        for n in range(order, -1, -1):
            above, c = c, {j: {i: v for (k, i), v in slope[j].items() if k == n} for j in states}
            for j in states:
                for (k, i), v in slope[j].items():
                    if k == "F":
                        add(c[j], above[i], v)
            if n:
                for row in z.values():
                    for (k, i), v in list(row.items()):
                        if k == "F":
                            add(row, {(n - 1, m): x for m, x in c[i].items()}, v)
        self.a = {j: {i: v for (k, i), v in slope[j].items() if k == "F"} for j in states}
        self.b, self.z = c, z


def equations(deck):
    """(rows, rank, drive): the circuit by nodal analysis.  The unknowns bear the names
    of the record's columns.  Every row has an input of its own on the right side, and
    `drive` says how much of each source belongs there."""
    rows, drive = {n: {} for n in deck.nodes()}, {}
    stored = {n for e in deck.elements if e.kind == "C" for n in e.nodes}
    rank = {n: 2 if n in stored else 1 for n in rows}

    def current(name):
        return f"i({name.lower()})"

    def ends(nodes):
        return [(n, sign) for n, sign in zip(nodes, (Fraction(1), Fraction(-1))) if n != "0"]

    def flows(e, column, value):
        """A current of `value` times what the column stands for leaves the first node and enters the second."""
        for n, sign in ends(e.nodes):
            add(rows[n], {column: sign}, value)

    for e in deck.elements:
        name, words = current(e.name), e.tail.split()
        if e.kind in "RC":
            for n, sign in ends(e.nodes):
                flows(e, ("E" if e.kind == "C" else "F", n), sign * (Fraction(words[0]) if e.kind == "C" else 1 / Fraction(words[0])))
        elif e.kind == "G":
            for n, sign in ends(e.controls):
                flows(e, ("F", n), sign * Fraction(words[0]))
        elif e.kind == "F":
            flows(e, ("F", current(words[0])), Fraction(words[1]))
        elif e.kind == "I" or e.kind == "B" and not e.is_voltage:
            drive[e.name] = {n: -sign for n, sign in ends(e.nodes)}
        elif e.is_voltage or e.kind == "L":
            rank[name] = 3 if e.kind == "L" else 0
            flows(e, ("F", name), Fraction(1))
            row = rows[name] = {("F", n): sign for n, sign in ends(e.nodes)}
            if e.kind == "E":
                for n, sign in ends(e.controls):
                    add(row, {("F", n): sign}, -Fraction(words[0]))
            elif e.kind == "H":
                add(row, {("F", current(words[0])): Fraction(1)}, -Fraction(words[1]))
            elif e.kind == "L":
                add(row, {("E", name): Fraction(1)}, -Fraction(words[0]))
            else:
                drive[e.name] = {name: Fraction(1)}
        elif e.kind != "K":
            raise Unknown(f"{e.name} is not linear")
    for (one, other), mutual in mutuals(deck).items():
        add(rows[current(one)], {("E", current(other)): Fraction(1)}, -mutual)
        add(rows[current(other)], {("E", current(one)): Fraction(1)}, -mutual)
    for i, row in rows.items():
        row[0, i] = Fraction(1)
    return rows, rank, drive


def mutuals(deck):
    """{(coil, coil): mutual inductance}."""
    found = {}
    for e in deck.elements:
        if e.kind == "K":
            one, other, k = e.tail.lower().split()[:3]
            with localcontext() as c:
                c.prec = DIGITS + 10
                pair = [Decimal(deck.find(n).tail.split()[0]) for n in (one, other)]
                found[one, other] = Fraction((pair[0] * pair[1]).sqrt() * Decimal(k))
    return found


def beginnings(deck, waves):
    """{unknown: value} for what a circuit starts with that is given something.

    Without uic that is what `.ic` says.  With it, a coil has the current of its `ic=`, or
    none, and a capacitor the voltage of its `ic=`, or the one that `.ic` gives its nodes, or
    none.  From these and the first values of the sources the voltages of nodes follow.
    Where they contradict each other, charge moves in no time, and nothing is said of any."""
    if not deck.uic:
        return dict(deck.initial)
    level = {"0": 0.0, **deck.initial}
    ties = [(*e.nodes, float(waves[e.name].corners[0][1])) for e in deck.elements if e.name in waves and e.is_voltage]
    ties += [(*e.nodes, level.get(e.nodes[0], 0.0) - level.get(e.nodes[1], 0.0) if e.given() is None else e.given()) for e in deck.elements if e.kind == "C"]
    known, grown = {"0": 0.0}, True
    while grown:
        grown = False
        for a, b, v in ties:
            if (a in known) != (b in known):
                known.update({a: known[b] + v} if b in known else {b: known[a] - v})
                grown = True
    most = max(map(abs, known.values()))
    if any(a in known and abs(known[a] - known[b] - v) > 1e-9 * most for a, b, v in ties) \
            or any(e.kind in "EH" and set(e.nodes) <= set(known) for e in deck.elements):
        known = {}
    return {**known, **{f"i({e.name.lower()})": e.given() or 0.0 for e in deck.elements if e.kind == "L"}}


# Numbers ---------------------------------------------------------------------

def times(a, b):
    """The product of two matrices, which are lists of rows."""
    columns = list(zip(*b))
    return [[sum(map(mul, row, column)) for column in columns] for row in a]


def plus(*terms):
    """The sum of (factor, matrix) pairs."""
    return [[sum(c * x for (c, _), x in zip(terms, cells)) for cells in zip(*rows)] for rows in zip(*(m for _, m in terms))]


class Flow:
    """What the states and the modes do while the sources go in straight lines:

        x(h) = P0 x + P1 b p + P2 b r        with p the values of the sources and r their slopes,
        the integral of x over h = P1 x + P2 b p + P3 b r

    where P0 = exp(M h) and P(n+1) is the integral of P(n).  `steps[k]` has these two
    maps for h = q 2^k, as rows that are applied to x, p and r one behind the other."""

    def __init__(self, system, waves, drive, stop):
        self.names, self.system = list(waves), system
        states = system.states
        self.modes = [(s, k) for s in self.names for k in range(len(waves[s].modes))]
        self.place, n = {}, len(states)
        for s, k in self.modes:
            self.place[s, k] = n
            n += len(waves[s].modes[k][3])
        self.size, self.waves = n, waves
        with localcontext() as c:
            c.prec, c.Emax, c.Emin = DIGITS + 40, MAX_EMAX, MIN_EMIN
            zero = Decimal(0)
            b = [[number(sum((sign * system.b[j].get(i, 0) for i, sign in drive[s].items()), Fraction(0)), c.prec) for s in self.names] for j in states]
            m = [[number(system.a[j].get(i, 0), c.prec) for i in states] + [zero] * (n - len(states)) for j in states]
            m += [[zero] * n for _ in range(n - len(states))]
            for (s, k), at in self.place.items():
                _, decay, turn, start, weights = waves[s].modes[k]
                decay = number(decay, c.prec)
                for d, weight in enumerate(weights):
                    for row, inputs in zip(m, b):
                        row[at + d] += inputs[self.names.index(s)] * number(weight, c.prec)
                    m[at + d][at + d] = -decay
                if turn:
                    m[at][at + 1], m[at + 1][at] = turn, -turn
            b += [[zero] * len(self.names) for _ in range(n - len(states))]
            one = [[Decimal(i == j) for j in range(n)] for i in range(n)]
            norm = max((sum(map(abs, row)) for row in m), default=zero) * number(stop, c.prec)
            self.levels = LEVELS
            while norm / 2 ** self.levels > SERIES:
                self.levels += 1
            h = number(stop, c.prec) / 2 ** self.levels
            # The series of the four maps for the shortest time.
            term, maps, k = one, [plus((zero, one))] * 4, 0
            while any(any(row) for row in term) and max(max(map(abs, row), default=zero) for row in term) > Decimal(10) ** -c.prec:
                factor = Decimal(1)
                for i in range(4):
                    maps[i] = plus((1, maps[i]), (factor, term))
                    factor = factor * h / (k + i + 1)
                k += 1
                term = plus((h / k, times(term, m)))
            self.steps, self.exact = [], []
            for k in range(self.levels + 1):
                p0, p1, p2, p3 = maps
                driven = [times(p, b) for p in (p1, p2, p3)] if n else [[], [], []]
                self.exact.append(([x + y + z for x, y, z in zip(p0, driven[0], driven[1])], [x + y + z for x, y, z in zip(p1, driven[1], driven[2])], h))
                self.steps.append(tuple([tuple(map(float, row)) for row in part] for part in self.exact[-1][:2]) + (float(h),))
                maps = [times(p0, p0), plus((1, times(p0, p1)), (1, p1)), plus((1, times(p0, p2)), (h, p1), (1, p2)),
                        plus((1, times(p0, p3)), (h * h / 2, p1), (h, p2), (1, p3))]
                h *= 2

    def carry(self, x, p, r, ticks, exact=False):
        """(x, its integral, p) after so many times the shortest time."""
        whole = [0 * v for v in x]
        steps, k = self.exact if exact else self.steps, 0
        while ticks:
            if ticks & 1:
                ahead, area, h = steps[k]
                y = x + p + r
                whole = [a + sum(map(mul, row, y)) for a, row in zip(whole, area)]
                x = [sum(map(mul, row, y)) for row in ahead]
                p = [a + b * h for a, b in zip(p, r)]
            ticks >>= 1
            k += 1
        return x, whole, p


class Row:
    """The answer at one time.  `sides`: pairs of the values of the unknowns and of their
    integrals from time 0 on; more than one only so close to a corner or a jump that the
    time does not tell which, and then the first is the answer.  `spiked`: the unknowns through which a
    charge went in no time at the row before or since.  `carry(d)`: what becomes of an error
    d of the states on the way from the row before, and its integral over that way."""

    def __init__(self, sides, spiked, carry):
        self.sides, self.spiked, self.carry = sides, spiked, carry


class Answer:
    """The exact answer of a deck.  `names` are the unknowns, called as in the record."""

    def __init__(self, deck):
        rows, rank, drive = equations(deck)
        self.stop, self.names = Fraction(deck.stop), list(rank)
        self.longest = min(deck.step, deck.stop / 50)
        self.waves = {e.name: wave(e, self.stop) for e in deck.elements if e.name in drive}
        self.system = system = System(rows.values(), rank)
        self.states = [self.names.index(j) for j in system.states]
        self.flow = flow = Flow(system, self.waves, drive, self.stop)
        self.shortest = self.stop / 2 ** flow.levels
        # {time: [(source, the place of a mode that begins or None, value, slope, whether the source jumps)]}
        self.events = {}
        for i, (name, w) in enumerate(self.waves.items()):
            for at, value, slope in w.corners:
                self.events.setdefault(round(at / self.shortest), []).append((i, None, value, slope, at in w.jumps))
            for k, (at, _, _, start, _) in enumerate(w.modes):
                if at <= self.stop:
                    self.events.setdefault(round(at / self.shortest), []).append((i, flow.place[name, k], start, None, False))
        self.drive, self.given = drive, bool(deck.uic or deck.initial)
        begins = beginnings(deck, self.waves)
        self.initial = {j: begins[j] for j in system.states if j in begins}
        with localcontext() as c:
            c.prec, c.Emax, c.Emin = DIGITS + 40, MAX_EMAX, MIN_EMIN
            out, jump = [], []
            for u in self.names:
                parts = [{s: sum((sign * system.z[u].get((k, i), 0) for i, sign in drive[s].items()), Fraction(0)) for s in self.waves} for k in range(4)]
                if any(parts[2].values()) or any(parts[3].values()):
                    raise Unknown("an answer that holds the second derivative of a source")
                d0, d1 = ([number(part[s], c.prec) for s in self.waves] for part in parts[:2])
                row = [number(system.z[u].get(("F", j), 0), c.prec) for j in system.states] + [Decimal(0)] * (flow.size - len(system.states))
                hop = [Decimal(0)] * flow.size
                for (s, k), at in flow.place.items():
                    i = flow.names.index(s)
                    _, decay, turn, start, weights = self.waves[s].modes[k]
                    g = [number(x, c.prec) for x in weights]
                    decay = number(decay, c.prec)
                    rates = [-decay * g[0]] if turn is None else [-decay * g[0] - turn * g[1], turn * g[0] - decay * g[1]]
                    for d, (weight, rate) in enumerate(zip(g, rates)):
                        row[at + d] = d0[i] * weight + d1[i] * rate
                        hop[at + d] = d1[i] * weight
                out.append(row + d0 + d1)
                jump.append(hop + d1)
        self.out, self.jump = out, jump
        # (time, the nodes of the source, the value before and after it, the unknowns through which charge goes in no time)
        self.jumps = [(float(t), deck.find(name).nodes, float(v), float(w), {k for k, row in enumerate(jump) if row[flow.size + i]})
                      for i, (name, wave) in enumerate(self.waves.items()) for t, (v, w) in wave.jumps.items()]

    def rest(self):
        """The states before time 0: nothing changes, and the sources have their first values."""
        system, drive, first = self.system, self.drive, {s: w.corners[0][1] for s, w in self.waves.items()}
        rows = []
        for j in system.states:
            row = {("F", i): v for i, v in system.a[j].items()}
            level = -sum((first[s] * sign * system.b[j].get(i, 0) for s in self.waves for i, sign in drive[s].items()), Fraction(0))
            if level:
                row[0, 0] = level
            rows.append(row)
        found, rest = solve(rows, lambda k: 0 if k[0] == "F" else None)
        if rest or len(found) < len(rows):
            raise Unknown("no single state of rest")
        return [found["F", j].get((0, 0), Fraction(0)) for j in system.states]

    def started(self, values):
        """The states of a row at time 0, given as {unknown: value}.  A circuit that starts
        from given voltages starts from what its record has there."""
        first = [w.corners[0][1:] for w in self.waves.values()]
        y = [float(v) for v, _ in first] + [float(r) for _, r in first]
        return [values[self.names[k]] - sum(map(mul, map(float, self.out[k][self.flow.size:]), y)) for k in self.states]

    def along(self, t, start=None, exact=False):
        """A Row for each of the rising times t.  `start`: the states at time 0, if the
        circuit is not at rest there."""
        flow, n = self.flow, self.flow.size
        convert = (lambda v: number(Fraction(v) if isinstance(v, int) else v)) if exact else float
        out, jump = ([[convert(x) for x in row] for row in m] for m in (self.out, self.jump))
        tick, stop, events = convert(self.shortest), float(self.stop), sorted(self.events.items())

        # A state: its time, the states and modes, (since, value, slope) of the sources, and the integrals.
        def sources(now, held):
            return [v + r * ((now - since) * tick) for since, v, r in held], [r for _, _, r in held]

        def moved(state, at):
            now, x, held, whole = state
            if at <= now:
                return state
            (p, r), h = sources(now, held), (at - now) * tick
            x, area, _ = flow.carry(x, p, r, at - now, exact)
            y = area + [a * h + b * h * h / 2 for a, b in zip(p, r)] + [b * h for b in r]
            return at, x, held, [a + sum(map(mul, row, y)) for a, row in zip(whole, out)]

        def thrown(state, changes):
            """One event: what the sources and modes are from now on."""
            now, x, held, whole = state
            before, x, held = x + sources(now, held)[0], list(x), list(held)
            for i, place, value, slope, _ in changes:
                if place is None:
                    held[i] = now, convert(value), convert(slope)
                else:
                    x[place:place + len(value)] = map(convert, value)
            y = [a - b for a, b in zip(x + sources(now, held)[0], before)]
            return now, x, held, [a + sum(map(mul, row, y)) for a, row in zip(whole, jump)]

        def seen(state):
            now, x, held, whole = state
            p, r = sources(now, held)
            y = x + p + r
            return [sum(map(mul, row, y)) for row in out], whole

        def window(s):
            """How far from s a corner and a jump may be and still be at s, in ticks."""
            return [int(Fraction(x) / self.shortest) for x in (nearly(float(s), stop), crossing(float(s), stop, float(self.longest)))]

        def others(at, open_):
            """What the row may show as well: each source for itself may have taken some of the
            events that are open, one after the other, and not the rest."""
            whose = {}
            for k, i in open_:
                whose.setdefault(i, []).append(k)
            if prod(len(v) + 1 for v in whose.values()) <= 64:
                choices = [{(k, i) for i, m in zip(whose, taken) for k in whose[i][:m]} for taken in product(*(range(len(v) + 1) for v in whose.values()))]
            else:
                choices = [set(open_[:m]) for m in range(len(open_) + 1)]
            begin, was = past[0] if past else (due, state)
            for taken in [c for c in choices if c != {(k, i) for k, i in open_ if k < due}]:
                other = was
                for k in range(begin, max(due, open_[-1][0] + 1)):
                    when, changes = events[k]
                    now = [c for c in changes if ((k, c[0]) in taken if (k, c[0]) in open_ else when <= at)]
                    if now:
                        other = thrown(moved(other, min(when, at)), now)
                yield seen(moved(other, at))

        x = [convert(v) for v in (self.rest() if start is None else start)]
        state = 0, x + [convert(0)] * (n - len(x)), [(0, convert(w.corners[0][1]), convert(0)) for w in self.waves.values()], [convert(0)] * len(self.names)
        due, last, past, recent = 0, 0, [], []
        for s in t:
            at, near = round(Fraction(s) / self.shortest), window(s)
            steps = []
            while due < len(events) and events[due][0] <= at:
                now, changes = events[due]
                steps.append(now - state[0])
                state = moved(state, now)
                past.append((due, state))
                recent.append(due)
                state = thrown(state, changes)
                due += 1
            steps.append(at - state[0])
            state = moved(state, at)
            # Events so near that the engine may have taken them already, or not yet.
            close = [(k, i) for k in (*(k for k, _ in past), *range(due, min(due + 8, len(events))))
                     for i, _, _, _, jumps in events[k][1] if abs(events[k][0] - at) <= near[jumps]]
            past = [(k, was) for k, was in past if close and k >= close[0][0]]
            sides = [seen(state)] + (list(others(at, sorted(set(close)))) if close else [])
            # A charge that goes in no time does so at the last row or since, or right after this one.
            recent = [k for k in recent if events[k][0] >= last]
            spiked = {u for k in {*recent, *(k for k, _ in close)} for i, _, _, _, jumps in events[k][1] if jumps for u, row in enumerate(jump) if row[n + i]}
            last = at - near[True]

            def carry(d, steps=tuple(steps)):
                d, area, m = list(d), [0.0] * len(d), len(d)
                for ticks in steps:
                    k = 0
                    while ticks:
                        if ticks & 1:
                            ahead, over, _ = flow.steps[k]
                            area = [a + sum(map(mul, row, d)) for a, row in zip(area, over)]
                            d = [sum(map(mul, row, d)) for row in ahead[:m]]
                        ticks >>= 1
                        k += 1
                return d, area

            yield Row(sides, spiked, carry)


# A record against the answer --------------------------------------------------

def across(rec, nodes):
    """The voltage between two nodes at every row."""
    a, b = (rec.data[n] if n != "0" else [0.0] * len(rec) for n in nodes)
    return [p - q for p, q in zip(a, b)]


class Held:
    """How far a record is from the answer, in tolerances:

    step   the most that one step adds to the row it began with: the answer is carried
           on from that row, as it is recorded, and compared with the next;
    truth  the largest distance of a row from the answer that begins with the run;
    wrong  the most that one step adds where the row is as far from the truth, too;
    area   the largest difference between the charge under the lines of a current and
           the charge that moved, over any stretch of a tenth of the run or more,
           against all that moved in the run; `lasting`: what is left of it when the ends
           of the stretch may move by the slack in time of the tube.  Where the errors of
           the steps have added up to more than `limit`, what the rows are off by is taken
           out of the charge first.

    A circuit that starts from given voltages starts from what its record has at time 0.
    That is right if it is what was given, for the voltages and currents that are free."""

    def __init__(self, answer, rec, reltol, lost, limit):
        names, columns = answer.names, [rec.data[n] for n in answer.names]
        amps, stop = [n.startswith("i(") for n in names], rec.t[-1]
        first = answer.started({n: c[0] for n, c in zip(names, columns)}) if answer.given else None
        rows = list(answer.along(rec.t, first))
        size = [max(abs(v[k]) for row in rows for v, _ in row.sides) for k in range(len(names))]
        one = [reltol * m + floor_of(n) for m, n in zip(size, names)]
        states = answer.states
        out = [[float(x) for x in row[:len(states)]] for row in answer.out]
        # What the digits of a double leave of the sum that makes an unknown.
        blur = [8 * sys.float_info.epsilon * sum(abs(c) * size[j] for c, j in zip(row, states)) for row in out]
        rate, points = short_steps(rec.t), solved(rec, float(answer.longest))
        # A jump that the engine crosses too late shows in the voltage of its source.  The current
        # of the step that crosses it is a charge over the length of that step, whenever it comes.
        ahead = [(t, across(rec, nodes), (v + w) / 2, w > v, found) for t, nodes, v, w, found in answer.jumps if found]
        self.step, self.truth, self.wrong, self.area, self.lasting = Apart(), Apart(), Apart(), Apart(), 0.0
        for name, value in answer.initial.items():
            j = names.index(name)
            for measure in (self.truth, self.step, self.wrong):
                measure.add(abs(columns[j][0] - value) / one[j], name, "start", rec.t[1])
        away = [[0.0] * len(rows) for _ in names]
        d = [0.0] * len(states)
        for i, (t, row) in enumerate(zip(rec.t, rows)):
            carried, spiked = row.carry(d)[0], row.spiked
            for jump in [j for j in ahead if j[0] <= t]:
                _, volts, middle, up, found = jump
                spiked = spiked | found
                if (volts[i] > middle) == up:
                    ahead.remove(jump)
            most = [0.0] * len(row.sides)       # what the step has added at the most, for each side
            for k, column in enumerate(columns):
                # The row at time 0 is the state at rest, where a capacitor takes nothing.
                if k in spiked or amps[k] and (i == 0 or not points[i]):
                    continue
                y, due = column[i], sum(map(mul, out[k], carried))
                free = blur[k] + lost.get(names[k], 0.0) * rate[i]
                away[k][i] = min((y - v[k] for v, _ in row.sides), key=abs)
                off = max(abs(away[k][i]) - free, 0.0) / one[k]
                added = [max(abs(y - v[k] - due) - free, 0.0) / one[k] for v, _ in row.sides]
                own, most = min(added), list(map(max, most, added))
                self.truth.add(off, names[k], "row", t)
                self.step.add(own, names[k], "step", t)
                self.wrong.add(min(off, own), names[k], "step", t)
            # The row shows one state.  Its error goes on from the side that the step before it leads to.
            shown = row.sides[most.index(min(most))][0]
            d = [columns[j][i] - shown[j] for j in states]
        # The charge that an error of one tolerance of every state moves until it has died out.
        n, (_, over, _) = len(states), answer.flow.steps[-1]
        for k, name in enumerate(names):
            if amps[k]:
                added = self.truth.off > limit >= self.wrong.off
                lines = running(rec.t, [y - e for y, e in zip(columns[k], away[k])] if added else columns[k])
                debts = [[q - w[k] for _, w in row.sides] for q, row in zip(lines, rows)]
                moved = sum(abs(b.sides[0][1][k] - a.sides[0][1][k]) for a, b in zip(rows, rows[1:]))
                vague = sum(abs(sum(c * over[i][j] for i, c in enumerate(out[k]))) * one[state] for j, state in enumerate(states[:n]))
                whole = reltol * moved + vague + ABSTOL * stop
                debt, lasting = (against_all(rec.t, (list(map(min, debts)), list(map(max, debts))), whole, 8 * lost.get(name, 0.0), slack)
                                 for slack in (0.0, SLACK * reltol))
                self.area.add(debt, name, "area")
                self.lasting = max(self.lasting, lasting)
