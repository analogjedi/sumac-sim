# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Operating points of linear circuits in exact numbers, by the rule for what the DC
equations leave open (docs/architecture.md, "Operating point").

A linear circuit is `G x + s + C dx/dt = 0`, one equation for each node and for each
branch with a current of its own.  This asks nothing but the matrix: which combinations
`w` of the equations contain no unknown at DC, `w G = 0`?  Each of them says that the
charge or flux `w C x` never changes, unless something is left over in `w s`.  It was zero
in the beginning, so `w C x = 0` is one more equation.  With these equations there may be
more such combinations, as in a chain of integrators.

Islands and rings are only looked for to know how the program should name them.

All numbers are integers with a common factor for each row, so nothing is ever rounded.
Values are what the netlist says: 0.001 is a thousandth.
"""
import math
from fractions import Fraction


def root(x):
    """The square root of a fraction, rounded if it is none."""
    parts = math.isqrt(x.numerator), math.isqrt(x.denominator)
    exact = parts[0] ** 2 == x.numerator and parts[1] ** 2 == x.denominator
    return Fraction(*parts) if exact else Fraction(math.sqrt(x))


def whole(row):
    """The same row up to a factor, in integers without a common divisor."""
    m = math.lcm(*(x.denominator for x in row)) if row else 1
    row = [int(x * m) for x in row]
    d = math.gcd(*row)
    return [x // d for x in row] if d > 1 else row


def reduce(rows, cols):
    """Bring rows into the form in which each has the only entry in some column, looking at
    the first `cols` columns.  Returns the rows, those without such a column last, and
    these columns."""
    rows, pivots = [whole(r) for r in rows], []
    for c in range(cols):
        done = len(pivots)
        k = next((k for k in range(done, len(rows)) if rows[k][c]), None)
        if k is None:
            continue
        rows[done], rows[k] = rows[k], rows[done]
        p = rows[done]
        for i, r in enumerate(rows):
            if i != done and r[c]:
                a, b = p[c], r[c]
                g = math.gcd(a, b)
                a, b = a // g, b // g
                r = [a * x - b * y for x, y in zip(r, p)]
                d = math.gcd(*r)
                rows[i] = [x // d for x in r] if d > 1 else r
        pivots.append(c)
    return rows, pivots


def left_null(rows, cols):
    """A basis of the combinations of `rows` that vanish, in reduced form, with a one in a
    column of its own each."""
    n = len(rows)
    made = [list(r) + [Fraction(int(i == k)) for k in range(n)] for i, r in enumerate(rows)]
    found, pivots = reduce(made, cols)
    basis, at = reduce([r[cols:] for r in found[len(pivots):]], n)
    return [[Fraction(x, r[c]) for x in r] for r, c in zip(basis, at)], at


def times(w, rows, cols):
    """The combination `w` of the rows."""
    total = [Fraction(0)] * cols
    for a, r in zip(w, rows):
        if a:
            total = [t + a * x if x else t for t, x in zip(total, r)]
    return total


def deck(elements, *cards):
    """The netlist of a circuit, with the elements in the order in which they are given."""
    lines = ["* " + " ".join(cards)]
    for e in elements:
        kind = e[0][0]
        if kind == "k":
            lines.append(f"{e[0]} {e[2]} {e[3]} {e[1]!r}")
        elif kind in "vi":
            lines.append(f"{e[0]} {e[1]} {e[2]} dc {e[3]!r}")
        elif kind in "eg":
            lines.append(f"{e[0]} {e[1]} {e[2]} {e[4]} {e[5]} {e[3]!r}")
        elif kind in "fh":
            lines.append(f"{e[0]} {e[1]} {e[2]} {e[4]} {e[3]!r}")
        else:
            lines.append(f"{e[0]} {e[1]} {e[2]} {e[3]!r}")
    return "\n".join([*lines, *cards, ".end", ""])


class Refused(Exception):
    """No unique solution, whatever is assumed.  Holds why, and whether something would rise
    for ever in any case."""


class Unsteady(Exception):
    """Something rises for ever."""


class Circuit:
    """Elements are tuples: a name, whose first letter says what it is, nodes, a value, and
    for controlled sources and couplings the names or nodes that they refer to.  Ground is
    node 0, the others are numbered as the netlist names them first."""

    def __init__(self, elements):
        self.elements = elements
        nodes, branches = [], []
        for e in elements:
            kind = e[0][0]
            for n in (e[1:3] if kind != "k" else []) + (e[4:6] if kind in "eg" else []):
                if n not in nodes and n != "0":
                    nodes.append(n)
            if kind in "vleh":
                branches.append(e[0])
        self.nodes, self.branches = nodes, branches
        self.size = len(nodes) + len(branches)
        self.place = {n: k for k, n in enumerate(nodes)}
        self.place.update({b: len(nodes) + k for k, b in enumerate(branches)})
        zero = lambda: [[Fraction(0)] * self.size for _ in range(self.size)]
        # Conductances, capacitances and sources, and the structure without controlled ones, in
        # which every conductor counts as 1 S, so that no negative one cancels another.
        self.g, self.c, self.s, self.structure = zero(), zero(), [Fraction(0)] * self.size, zero()
        self.crossing = []
        for e in elements:
            self.add(e)

    def put(self, matrices, row, col, value):
        if row != "0" and col != "0":
            for m in matrices:
                m[self.place[row]][self.place[col]] += Fraction(value)

    def add(self, e):
        name, kind = e[0], e[0][0]
        both, only = (self.structure, self.g), (self.g,)
        value = Fraction(repr(e[1 if kind == "k" else 3]))

        def transfer(m, p, n, a, b, value):
            for row, col, sign in ((p, a, 1), (p, b, -1), (n, a, -1), (n, b, 1)):
                self.put(m, row, col, sign * value)

        def conductor(p, n):
            transfer((self.structure,), p, n, p, n, 1)

        if kind in "vleh":
            _, p, n = e[:3]
            for row, col, sign in ((p, name, 1), (n, name, -1), (name, p, 1), (name, n, -1)):
                self.put(both, row, col, sign)
        if kind == "r":
            conductor(e[1], e[2])
            transfer(only, e[1], e[2], e[1], e[2], 1 / value)
        elif kind == "c":
            transfer((self.c,), e[1], e[2], e[1], e[2], value)
        elif kind == "l":
            self.put((self.c,), name, name, -value)
        elif kind == "k":
            la, lb = (next(Fraction(repr(x[3])) for x in self.elements if x[0] == l) for l in e[2:4])
            mutual = value * root(la * lb)
            self.put((self.c,), e[2], e[3], -mutual)
            self.put((self.c,), e[3], e[2], -mutual)
        elif kind == "v":
            self.s[self.place[name]] -= value
        elif kind == "i":
            for node, sign in ((e[1], 1), (e[2], -1)):
                if node != "0":
                    self.s[self.place[node]] += sign * value
        elif kind == "g":
            # A current that follows from the voltage between its own ends is that of a conductor.
            if {e[4], e[5]} == {e[1], e[2]}:
                conductor(e[1], e[2])
            transfer(only, e[1], e[2], e[4], e[5], value)
        elif kind == "e":
            self.put(only, name, e[4], -value)
            self.put(only, name, e[5], value)
        elif kind == "f":
            self.put(only, e[1], e[4], value)
            self.put(only, e[2], e[4], -value)
        elif kind == "h":
            self.put(only, name, e[4], -value)

    # The rule.

    def solve(self):
        """Values of all unknowns.  Raises one of the two exceptions above if there are none.
        Leaves the nodes that count as ground in `ties`, and the combinations found in
        `combined`, with what is left over in each."""
        n = self.size
        self.ties = self.ground()
        self.regions = self.find_regions()
        laws, self.combined = [], []
        while True:
            null, _ = left_null(self.g + laws, n)
            fresh = []
            for z in null:
                law = times(z[:n], self.c, n)
                if len(reduce(laws + fresh + [law], n)[1]) > len(laws) + len(fresh):
                    fresh.append(law)
                    self.combined.append((z[:n], sum(a * b for a, b in zip(z, self.s))))
            if not fresh:
                break
            laws += fresh
        right = [[-x] for x in self.s] + [[Fraction(0)]] * len(laws)
        singular = len(reduce(self.g + laws, n)[1]) < n
        if singular:
            raise Refused("nothing decides", self.rises())
        # The same with laws instead of equations that the others contain already.
        instead = reduce([z for z, _ in self.combined], n)[1]
        system = [a + b for k, (a, b) in enumerate(zip(self.g + laws, right)) if k not in instead]
        rows, _ = reduce(system, n)
        x = [Fraction(rows[k][n], rows[k][k]) for k in range(n)]
        if any(left for _, left in self.combined):
            raise Unsteady()
        return x

    def ground(self):
        """Take the first node of what nothing links with ground as ground: neither the sum of
        the currents into such a part nor that of its charges contains an unknown.  Returns
        these nodes, and leaves those in `noticed` whose level changes something else, and
        in `everywhere` whether nothing is linked with ground at all.  Refuses voltage
        sources alone in a ring, too."""
        n, regions, loose, self.noticed, inside = self.size, self.find_regions(), [], set(), set()
        vectors = [w for w, _, _ in regions]
        combinations, _ = left_null([times(w, self.g, n) + times(w, self.c, n) for w in vectors], 2 * n)
        for u in combinations:
            w = times(u, vectors, n)
            if not any(w[self.place[b]] for b in self.branches) and set(w) <= {0, 1}:
                if self.sources_across(w):
                    raise Refused("a current that cannot return", False)
                inside |= {k for k in range(len(self.nodes)) if w[k]}
                loose.append(min(k for k in range(len(self.nodes)) if w[k]))
                if any(sum(a for a, x in zip(row, w) if x) for m in (self.g, self.c) for row in m):
                    self.noticed.add(self.nodes[loose[-1]])
        self.everywhere = len(inside) == len(self.nodes)
        for w, _, fed in regions:
            if not fed and self.names(w, "vh") and not any(w[:len(self.nodes)]) and not self.names(w, "l"):
                raise Refused("a ring of voltage sources", False)
        for t in loose:
            for m in (self.structure, self.g):
                m[t][t] += 1
        return [self.nodes[t] for t in loose]

    def rises(self):
        """Whether some combination of the equations contains no unknown and is not zero."""
        return any(sum(a * b for a, b in zip(z, self.s)) for z in left_null(self.g, self.size)[0])

    # How the program should name what it finds.

    def find_regions(self):
        """Islands and rings: combinations of equations that contain no unknown but by way of
        controlled sources, each with an equation that is in no other one, and whether there
        are such sources.  Those without come first.  A ring has a coil of its own, if any."""
        n, nodes = self.size, len(self.nodes)
        order = [*range(nodes), *sorted(range(nodes, n), key=lambda k: self.branches[k - nodes][0] != "l")]
        back = [order.index(k) for k in range(n)]

        def tidy(rows):
            rows, at = reduce([[r[k] for k in order] for r in rows], n)
            rows = [[Fraction(x, r[p]) for x in r] for r, p in zip(rows, at)]
            return [[r[k] for k in back] for r in rows], [order[p] for p in at]

        every, _ = left_null(self.structure, n)
        combinations, _ = left_null([times(w, self.g, n) for w in every], n)
        free, at = tidy([times(u, every, n) for u in combinations])
        # The rest, without the equations that stand for the first ones.
        rest = [[x - y for x, y in zip(w, times([w[p] for p in at], free, n))] for w in every]
        rest, more = tidy([w for w in rest if any(w)])
        return [(w, p, False) for w, p in zip(free, at)] + [(w, p, True) for w, p in zip(rest, more)]

    def open_things(self):
        """The nodes and coils that nothing at all reaches, and those that any law is about."""
        of = lambda w: {self.name(k) for k in range(self.size) if w[k] and self.name(k)[0] in "nl"}
        nothing, laws = set(), set()
        for w, _, fed in self.regions:
            nothing |= set() if fed else of(w)
            laws |= of(w)
        for z, _ in self.combined:
            laws |= of(z)
        return nothing, laws

    def movement(self):
        """What the charge or flux in each equation takes at time 0, when everything that can
        settle has settled.  From then on each unknown is a polynomial in the time: x0 + x1 t
        if what is left over makes something move evenly, and one of a higher order behind
        two integrators in a row, where a voltage rises faster and faster."""
        n = self.size
        for order in range(1, n + 1):
            # G x + C x' + s = 0, for each power of the time.
            rows = [[Fraction(0)] * (n * (order + 1)) + [-self.s[i] if k == 0 else Fraction(0)]
                    for k in range(order + 1) for i in range(n)]
            for k in range(order + 1):
                for i in range(n):
                    rows[k * n + i][k * n:(k + 1) * n] = self.g[i]
                    if k < order:
                        rows[k * n + i][(k + 1) * n:(k + 2) * n] = [(k + 1) * c for c in self.c[i]]
            # The laws hold at time 0.
            rows += [times(z, self.c, n) + [Fraction(0)] * (n * order + 1) for z, _ in self.combined]
            rows, pivots = reduce(rows, n * (order + 1))
            if any(r[-1] for r in rows[len(pivots):]):
                continue
            assert len(pivots) == n * (order + 1), "more than one movement"
            speed = [Fraction(r[-1], r[p]) for r, p in zip(rows, pivots)][n:2 * n]
            return [sum(c * v for c, v in zip(row, speed)) for row in self.c]

    def takes(self, members):
        """What flows into the island of these nodes, or the voltage that stands across the
        ring of these coils, one for each way to go round it.  An empty list if there is no
        such ring."""
        taken = self.movement()
        if min(members)[0] == "n":
            return [-sum(taken[self.place[m]] for m in members)]
        coils = [k for k in range(self.size) if self.name(k)[0] == "l"]
        rings = [[w[k] for k in coils] for w, _, _ in self.regions]
        found = []
        for signs in range(1 << len(members) - 1):
            signs = {m: 1 - 2 * (signs >> k & 1) for k, m in enumerate(sorted(members))}
            wanted = [Fraction(signs.get(self.name(k), 0)) for k in coils]
            if any(u[-1] for u in left_null(rings + [wanted], len(coils))[0]):
                found.append(sum(sign * taken[self.place[m]] for m, sign in signs.items()))
        return found

    def sources_across(self, w):
        """Independent current sources that drive something across the border of `w`."""
        inside = {n for n in self.nodes if w[self.place[n]]}
        return [e[0] for e in self.elements if e[0][0] == "i" and e[3] and (e[1] in inside) != (e[2] in inside)]

    def name(self, k):
        return (self.nodes + self.branches)[k]

    def names(self, w, kinds):
        """Branches of these kinds that take part in a combination."""
        return {b for b in self.branches if b[0] in kinds and w[self.place[b]]}
