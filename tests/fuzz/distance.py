# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""How far two records of one circuit lie apart, and whether one record balances.

Everything is counted in tolerances.  One tolerance of a quantity is reltol times
the largest magnitude that the quantity has in the reference, plus 1 uV or 1 pA.
"""
from array import array
from bisect import bisect_left, bisect_right
from itertools import accumulate, compress, groupby
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "referee"))
from measure import smooth_at  # noqa: E402

SLACK = 20          # the time that the tube allows, in reltol of the time itself
FIRST = 0.01        # the part of a run in which a time counts as at the end of that part, as the engine's resolution does
VNTOL, ABSTOL = 1e-6, 1e-12
NEAR = 8            # rows on both sides of a short step in which its rounding shows
ROUNDING = 1e-12    # what rounding may do to a recorded voltage, relative
ONE = 64 * sys.float_info.epsilon   # of the time: two rows that are closer have no step between them.  A corner may have two


class Record:
    """The rows of one run: the times, and the columns by name.  `is_point`: for every row whether
    the circuit was solved there, or None if it was at all of them.  The others are there so that
    the straight lines hold the charge, and what a current is in them is no value."""

    def __init__(self, axis, data, is_point=None):
        self.t = array("d", axis)
        self.data = {k: array("d", v) for k, v in data.items()}
        self.is_point = is_point if is_point is None or not all(is_point) else None

    def __len__(self):
        return len(self.t)

    def times(self, factor):
        """The record with every column multiplied by a number."""
        return Record(self.t, {k: [x * factor for x in v] for k, v in self.data.items()}, self.is_point)

    def under(self, names):
        """The record with its columns under other names."""
        return Record(self.t, {names.get(k, k): v for k, v in self.data.items()}, self.is_point)

    def points(self):
        """The record without the rows at which nothing was solved."""
        if self.is_point is None:
            return self
        return Record(compress(self.t, self.is_point), {k: compress(v, self.is_point) for k, v in self.data.items()})


def floor_of(name):
    return ABSTOL if name.startswith("i(") else VNTOL


def area(t, y):
    return sum((b - a) * (p + q) for a, b, p, q in zip(t, t[1:], y, y[1:])) / 2


def steps(t):
    """The lengths of the steps between the rows."""
    return [b - a if b - a > ONE * b else float("inf") for a, b in zip(t, t[1:])]


def short_steps(t):
    """For every row one over the shortest step near it: a formula with a memory carries
    the noise of a short step on over some longer ones."""
    lengths = steps(t)
    return [1 / min(lengths[max(k - NEAR, 0):k + NEAR]) for k in range(len(t))]


def line_at(t, y, s, k=None):
    """The straight line through the rows, at time s.  At a time that two rows
    share, the later one."""
    k = bisect_right(t, s) if k is None else k
    if k <= 0:
        return y[0]
    if k >= len(t):
        return y[-1]
    a, b = t[k - 1], t[k]
    return y[k - 1] + (y[k] - y[k - 1]) * (s - a) / (b - a)


class Windows:
    """For every row of A, the part of B's line within the slack in time.

    The slack is fair at both ends of the run.  Near time 0 a part of the time
    is nothing, so a time in the first hundredth of the run gets the slack that
    the end of that hundredth has.  And behind the end of the run B has no line:
    a row of A that is less than the slack away from it may belong to what B
    would have had later, so it is not judged here.  The last rows are, by
    `at_the_end`."""

    def __init__(self, a, b, slack):
        self.ta, self.tb, self.slack = a, b, slack
        self.here = [bisect_right(b, s) for s in a]
        self.least = FIRST * max(a[-1], b[-1])
        self.stop = min(a[-1], b[-1]) * (1 - slack)

    def rate(self):
        """For every row of A, one over the shortest step near it, in A or in B."""
        a, b = short_steps(self.ta), short_steps(self.tb)
        return [max(r, b[max(k - 1, 0)], b[min(k, len(b) - 1)]) for r, k in zip(a, self.here)]

    def distance(self, ya, yb, noise=0.0, start=0.0):
        """(largest distance of a row of A from B's line within its window, its time).
        `noise` is a charge that over a step makes a current that means nothing;
        rows before `start`, and those within the slack before the end, are not
        looked at."""
        tb = self.tb
        worst, when = 0.0, 0.0
        last = len(tb)
        for s, y, k in zip(self.ta, self.quiet(ya, yb, noise), self.here):
            if k <= 0:
                off = abs(y - yb[0])
            elif k >= last:
                off = abs(y - yb[-1])
            else:
                p, q = yb[k - 1], yb[k]
                off = abs(y - p - (q - p) * (s - tb[k - 1]) / (tb[k] - tb[k - 1]))
            # The window can only bring the two closer, so it is looked at only where it matters.
            if off <= worst or s < start or s > self.stop:
                continue
            off = self.beyond(y, yb, s)
            if off > worst:
                worst, when = off, s
        return worst, when

    def late(self, s):
        """The slack in time at time s."""
        return self.slack * max(s, self.least)

    def beyond(self, y, yb, s):
        """How far a value at time s is from everything that B goes through within the slack."""
        low, high = reach(self.tb, yb, s - self.late(s), s + self.late(s))
        off = max(low - y, y - high, 0.0)
        # Between rows a long step on a smooth curve is no mistake: as in the referee, the
        # line or the cubic through the rows counts, whichever is nearer.
        return min(off, abs(y - smooth_at(self.tb, yb, s))) if off else 0.0

    def quiet(self, ya, yb, noise):
        """A's rows, with those moved onto B's line whose distance from it the noise of their step explains."""
        if not noise:
            return ya
        lines = [line_at(self.tb, yb, s, k) for s, k in zip(self.ta, self.here)]
        return [y if abs(y - line) > noise * r else line for y, line, r in zip(ya, lines, self.rate())]

    def away(self, ya, yb, least, noise=0.0, start=0.0):
        """For every row of A that distance, or 0 where it is no more than `least` and where `distance` does not look."""
        found = []
        for s, y, k in zip(self.ta, self.quiet(ya, yb, noise), self.here):
            here = start <= s <= self.stop and abs(y - line_at(self.tb, yb, s, k)) > least
            off = self.beyond(y, yb, s) if here else 0.0
            found.append(off if off > least else 0.0)
        return found


def reach(t, y, a, b):
    """The least and the largest value of the line through the rows from time a to b."""
    ends, part = [line_at(t, y, a), line_at(t, y, b)], y[bisect_left(t, a):bisect_right(t, b)]
    if len(part):
        ends += [min(part), max(part)]
    return min(ends), max(ends)


def part_of(t, y, a, b):
    """The integral of the line through the rows from time a to b."""
    a, b = max(a, t[0]), min(b, t[-1])
    i, j = bisect_right(t, a), bisect_left(t, b)
    return area([a, *t[i:j], b], [line_at(t, y, a), *y[i:j], line_at(t, y, b)])


def at_the_end(ta, ya, tb, yb, slack, one):
    """How far two quantities are apart at the end of the run.  Where an edge falls
    into the slack in time before the end, it may be there in one run and not yet
    in the other: then an end counts that the other run does not reach within the
    slack.  An edge is a change by more than twice the limit there, or by more than
    the limit in a quarter of that time; what drifts evenly over the run changes by
    the limit in the whole of it."""
    off = abs(ya[-1] - yb[-1])
    if off <= one:
        return off      # which no limit forbids
    for t, y, end in ((ta, ya, yb[-1]), (tb, yb, ya[-1])):
        since, part = t[-1] * (1 - slack), t[-1] * slack / 8
        lo, hi = reach(t, y, since, t[-1])
        changes = [b - a for a, b in (reach(t, y, since + k * part, since + (k + 2) * part) for k in range(7))]
        if hi - lo > 2 * SLACK * one or max(changes) > SLACK * one:
            off = min(off, max(lo - end, end - hi, 0.0))
    return off


class Apart:
    """The largest distance found: `off` tolerances, where and by which measure.  `then`:
    what else there is to say of that place."""

    def __init__(self, off=0.0, name="", measure="", when=0.0):
        self.off, self.name, self.measure, self.when, self.then = off, name, measure, when, ""

    def add(self, off, name, measure, when=0.0):
        if not off <= self.off:
            self.off, self.name, self.measure, self.when = off, name, measure, when

    def __str__(self):
        if not self.name:
            return "no difference"
        shown = self.name if self.name.startswith("i(") or " " in self.name else f"v({self.name})"
        return f"{shown} {self.measure}: {self.off:.3g} tolerances" + (f" at {self.when:.6g} s" if self.when else "") + self.then


def compare(a, b, reltol, names=None, spikes=(), floors=1.0, noise=None, since=0.0):
    """How far record `a` is from reference `b`.  For every quantity:

    end    the last rows;
    area   the areas under the two lines, against the area under the magnitude;
           both with the slack in time of the tube if an edge falls into the end;
    tube   every row of A against B's line within 20 reltol of the row's time, or
           against the cubic through B's rows where that is nearer, and the same
           with A and B exchanged; see Windows for the two ends of the run.
           Currents are looked at from the end of the first step on: the row at
           time 0 holds the state at rest, in which a capacitor takes nothing
           although its source may be moving already.

    `spikes` are currents that contain a charge moved in no time.  The height of
    such a spike is the charge over the length of whatever step was taken, so
    they are judged by their area and their end only.  `floors` multiplies the
    1 uV and 1 pA.  `noise` gives for a current the charge that is lost in the
    rounding of a capacitor's voltage.  Before the time `since` nothing is asked of a
    current.  The end and the tube look at values, so only at points; the area at all rows."""
    worst = Apart()
    pa, pb = a.points(), b.points()
    there = Windows(pa.t, pb.t, SLACK * reltol)
    back = Windows(pb.t, pa.t, SLACK * reltol)
    span = b.t[-1] - b.t[0]
    for name in names or b.data:
        ya, yb = a.data[name], b.data[name]
        floor = floor_of(name) * floors
        size = [abs(v) for v in yb]
        one = reltol * max(size) + floor
        lost = (noise or {}).get(name, 0.0)
        last = min(steps(pa.t[-NEAR:]) + steps(pb.t[-NEAR:]))
        end = at_the_end(pa.t, pa.data[name], pb.t, pb.data[name], SLACK * reltol, one)
        worst.add(max(end - lost / last, 0.0) / one, name, "end", b.t[-1])
        whole = reltol * area(b.t, size) + floor * span
        moved = [running(r.t, y) for r, y in ((a, ya), (b, yb))]
        start = 0.0
        if name.startswith("i("):
            start = max(pa.t[1], pb.t[1], since)
            before = [part_of(r.t, y, 0.0, since) if since else 0.0 for r, y in ((a, ya), (b, yb))]
            moved = [[q - q0 for q in m] if q0 else m for m, q0 in zip(moved, before)]
        end = at_the_end(a.t, moved[0], b.t, moved[1], SLACK * reltol, whole)
        worst.add(max(end - 8 * lost, 0.0) / whole, name, "area")
        if name not in spikes:
            off, when = there.distance(pa.data[name], pb.data[name], lost, start)
            worst.add(off / one, name, "tube", when)
            off, when = back.distance(pb.data[name], pa.data[name], lost, start)
            worst.add(off / one, name, "tube, reference's row", when)
    return worst


def beside(a, b, reltol, name, solved, least, noise=0.0, since=0.0):
    """One way of the tube: the rows of `a` whose value of a quantity is more than `least` away
    from everything that `b` goes through within the slack in time.  Gives the largest such
    distance; and for every stretch of such rows how long it lasts, and by how much the
    integrals of the two lines differ over it, but no more than the integral of what is away.
    In tolerances of the smaller of the two largest magnitudes.

    A row that is False in `solved` may hold a charge and not a value.  In the distance it counts
    only between two others that are away as well, and one that is None not at all.  Rows before
    `since`, and the first of a current, do not count."""
    y, z = a.data[name], b.data[name]
    one = reltol * min(max(map(abs, y)), max(map(abs, z))) + floor_of(name)
    there = Windows(a.t, b.t, SLACK * reltol)
    away = [off / one for off in there.away(y, z, least * one, noise, max(a.t[1], since) if name.startswith("i(") else since)]
    seen = [0.0 if fair is None else off for off, fair in zip(away, solved)]
    largest = max(off if fair or before and after else 0.0 for before, off, after, fair in zip([0.0, *seen], seen, [*seen[1:], 0.0], solved))
    found = []
    for beyond, rows in groupby(range(len(away)), key=lambda k: away[k] > 0.0):
        if beyond:
            rows = list(rows)
            first, last = max(rows[0] - 1, 0), min(rows[-1] + 1, len(away) - 1)
            part = area(a.t[first:last + 1], away[first:last + 1])
            lo, hi = a.t[first] - there.late(a.t[first]), a.t[last] + there.late(a.t[last])
            differ = abs(part_of(a.t, y, lo, hi) - part_of(b.t, z, lo, hi)) / one
            found.append((part / max(away[rows[0]:rows[-1] + 1]), min(part, differ)))
    return largest, found


def balance(t, charges, moved, reltol, rounding, vague=0.0):
    """The largest imbalance over any stretch of at least a tenth of the run.

    `charges[k]` is what has not been accounted for up to row k, `moved[k]` the
    sum of the magnitudes that moved up to there; both start at 0.  One tolerance
    is reltol times what moved in the stretch, plus the charge `vague`.  Returns
    the largest number of tolerances, and the stretch.  `rounding` is a charge
    that says nothing."""
    least = (t[-1] - t[0]) / 10 * (1 - 1e-9)
    best, where = 0.0, (t[0], t[-1])
    # Dinkelbach: with a trial ratio the best pair is found in one pass, and its
    # own ratio is the next trial.
    for sign in (1.0, -1.0):
        while True:
            slope = best * reltol
            level = [sign * q - slope * m for q, m in zip(charges, moved)]
            lowest, low, i, top, pair = level[0], 0, 0, 0.0, None
            for j in range(len(t)):
                while t[j] - t[i] >= least:
                    if level[i] < lowest:
                        lowest, low = level[i], i
                    i += 1
                if i and level[j] - lowest > top:
                    top, pair = level[j] - lowest, (low, j)
            if pair is None:
                break
            i, j = pair
            ratio = (abs(charges[j] - charges[i]) - rounding) / (reltol * (moved[j] - moved[i]) + vague + 1e-300)
            if not ratio > best * (1 + 1e-6):
                break
            best, where = ratio, (t[i], t[j])
    return best, where


def against_all(t, charges, one, rounding, slack=0.0):
    """The largest imbalance over any stretch of at least a tenth of the run, in units of
    `one`, a charge that is the same for all stretches.  `charges` may be a pair, of the
    least and the most that it may be at each row.  With `slack`, each end of a stretch
    may move by that part of its time, as in the tube: a charge that comes a little
    before or after the voltage that shows it is not missing.  The end of the run does
    not move: what is missing there does not come any more."""
    low, high = charges if isinstance(charges, tuple) else (charges, charges)
    lo, hi = low, high
    if slack:
        lo, hi, first = [], [], FIRST * t[-1]
        for s in t:
            late = slack * max(s, first)
            part = slice(bisect_left(t, s - late), bisect_right(t, s + late))
            lo.append(min(low[part]))
            hi.append(max(high[part]))
        lo[-1], hi[-1] = low[-1], high[-1]
    least = (t[-1] - t[0]) / 10 * (1 - 1e-9)
    most, i, low, high = 0.0, 0, float("inf"), float("-inf")
    for j in range(len(t)):
        while t[j] - t[i] >= least:
            low, high = min(low, hi[i]), max(high, lo[i])
            i += 1
        if i:
            most = max(most, lo[j] - low, high - hi[j])
    return max(most - rounding, 0.0) / one


def running(t, y):
    """The integral of the line through the rows, up to each row."""
    return list(accumulate(((b - a) * (p + q) / 2 for a, b, p, q in zip(t, t[1:], y, y[1:])), initial=0.0))


def running_size(t, y):
    """The integral of its magnitude; a line that crosses zero counts as it is."""
    def part(h, p, q):
        if p * q >= 0:
            return h * abs(p + q) / 2
        return h * (p * p + q * q) / (2 * (abs(p) + abs(q)))
    return list(accumulate((part(b - a, p, q) for a, b, p, q in zip(t, t[1:], y, y[1:])), initial=0.0))
