# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Interpolation, error norms and circuit quantities.

A run is judged in two ways.  `deviation` looks at the run's own time points,
where nothing about the run has to be interpolated.  That alone would be blind
to whatever the run stepped over, so `farthest` also asks how far the reference
strays from the run, and the run from the reference, as curves.

The reference may be interpolated with straight lines: it has far shorter steps
than any run it judges, and `thin` drops samples only within a given bound.
Between the points of a run either a straight line or a cubic counts, whichever
is nearer to the reference.  Accurate simulators take long steps, and straight
lines alone would charge them for the length of a step rather than a mistake.
"""
from bisect import bisect_left, bisect_right
import math


def value_at(x, y, t):
    """y at t by linear interpolation; x ascending, ends held."""
    i = bisect_right(x, t)
    if i <= 0:
        return y[0]
    if i >= len(x):
        return y[-1]
    x0, x1 = x[i - 1], x[i]
    return y[i - 1] + (y[i] - y[i - 1]) * ((t - x0) / (x1 - x0))


# Two samples no farther apart than this part of what the four around an interval span are the
# two sides of a jump.  A simulator lengthens its steps by small factors only.
BESIDE = 1e-6


def _piece(x, y, i, t):
    """The cubic through the four samples nearest to the interval i-1 to i, at t, of those
    that no jump separates from it."""
    lo, hi = i - 1, i
    beside = BESIDE * (x[min(i + 1, len(x) - 1)] - x[max(i - 2, 0)])
    if x[hi] - x[lo] > beside:
        for _ in range(2):                # one on either side, or both on one
            if hi - lo < 3 and lo > 0 and x[lo] - x[lo - 1] > beside:
                lo -= 1
            if hi - lo < 3 and hi < len(x) - 1 and x[hi + 1] - x[hi] > beside:
                hi += 1
    xs, ys = x[lo:hi + 1], list(y[lo:hi + 1])
    if len(xs) < 4:
        return value_at(x, y, t)          # too few points, or a jump
    for order in range(1, 4):             # Neville's scheme
        for k in range(4 - order):
            a, b = xs[k], xs[k + order]
            ys[k] = ((t - a) * ys[k + 1] - (t - b) * ys[k]) / (b - a)
    return ys[0]


def smooth_at(x, y, t):
    """y at t by cubic interpolation; ends held."""
    i = bisect_right(x, t)
    if i <= 0:
        return y[0]
    if i >= len(x):
        return y[-1]
    return _piece(x, y, i, t)


def thin(x, y, eps):
    """Drop samples while linear interpolation between the kept ones stays
    within eps of every dropped one.  Returns the kept indices."""
    n = len(x)
    if n <= 2:
        return list(range(n))
    keep = [0]
    a, lo, hi = 0, -math.inf, math.inf
    j = 1
    while j < n:
        dx = x[j] - x[a]
        if dx <= 0:
            # A repeated time: keep both sides of a jump.
            if j - 1 != a:
                keep.append(j - 1)
            keep.append(j)
            a, lo, hi = j, -math.inf, math.inf
            j += 1
            continue
        slope = (y[j] - y[a]) / dx
        if not lo <= slope <= hi:
            # The line to j would miss an earlier sample: end at j - 1.
            a = j - 1
            keep.append(a)
            lo, hi = -math.inf, math.inf
            continue
        lo = max(lo, (y[j] - eps - y[a]) / dx)
        hi = min(hi, (y[j] + eps - y[a]) / dx)
        j += 1
    if keep[-1] != n - 1:
        keep.append(n - 1)
    return keep


def deviation(x, y, ref_x, ref_y):
    """(maximum, rms) of y - reference at the points x.  The rms is weighted by
    the interval each point stands for, so bunched points do not dominate."""
    d = [abs(v - value_at(ref_x, ref_y, t)) for t, v in zip(x, y)]
    if not d:
        raise ValueError("no points to compare")
    worst = max(d)
    total, weight = 0.0, 0.0
    for k in range(len(d) - 1):
        w = abs(x[k + 1] - x[k])
        total += 0.5 * w * (d[k] ** 2 + d[k + 1] ** 2)
        weight += w
    rms = math.sqrt(total / weight) if weight > 0 else math.sqrt(sum(v * v for v in d) / len(d))
    return worst, rms


def _nearest(t, v, x, y, span, swing, best):
    """Distance from the point (t, v) to the polyline (x, y), where `span` in
    time and `swing` in value both count as 1 and the larger part counts.
    `best` is a distance already known to be reachable."""
    def segment(k):
        a0, a1 = (x[k] - t) / span, (x[k + 1] - t) / span
        b0, b1 = (y[k] - v) / swing, (y[k + 1] - v) / swing
        da, db = a1 - a0, b1 - b0
        found = min(max(abs(a0), abs(b0)), max(abs(a1), abs(b1)))
        # Inside the segment the minimum lies where the value fits, or where
        # both parts are equal.
        for top, bottom in ((-b0, db), (b0 - a0, da - db), (-a0 - b0, da + db)):
            if bottom and 0 < top / bottom < 1:
                s = top / bottom
                found = min(found, max(abs(a0 + s * da), abs(b0 + s * db)))
        return found

    at = max(0, min(bisect_right(x, t) - 1, len(x) - 2))
    for direction in (-1, 1):
        k = at
        while 0 <= k < len(x) - 1:
            near = x[k + 1] if direction < 0 else x[k]
            if (t - near) * -direction / span > best:
                break
            best = min(best, segment(k))
            k += direction
    return best


def farthest(x, y, on_x, on_y, span, swing, smooth=False):
    """How far a point of (x, y) can be from the curve (on_x, on_y): 0.01 means
    that all lie within 1 % of `swing` in value or 1 % of `span` in time.
    With `smooth` the curve between its samples may be the straight line or the
    cubic, whichever is nearer."""
    worst = 0.0
    for t, v in zip(x, y):
        d = abs(v - value_at(on_x, on_y, t)) / swing
        if smooth and d > worst:
            d = min(d, abs(v - smooth_at(on_x, on_y, t)) / swing)
        if d > worst:
            worst = max(worst, _nearest(t, v, on_x, on_y, span, swing, d))
    return worst


class Reading:
    """Reads quantities off a sampled waveform, with a cubic or with straight
    lines between the samples.  The cubic is right where the waveform is
    smooth, the straight line next to a sharp corner."""

    def __init__(self, cubic=True):
        self.at = smooth_at if cubic else value_at
        self.between = _piece if cubic else lambda x, y, i, t: value_at(x, y, t)

    def window(self, x, y, start, stop):
        """The samples inside [start, stop], with interpolated end points."""
        i, j = bisect_right(x, start), bisect_left(x, stop)
        xs = [start, *x[i:j], stop]
        ys = [self.at(x, y, start), *y[i:j], self.at(x, y, stop)]
        return xs, ys

    def crossings(self, x, y, level, rising=None, after=-math.inf):
        """Times at which y passes level; rising True, False or None for both."""
        out = []
        for k in range(1, len(x)):
            a, b = y[k - 1] - level, y[k] - level
            up = a < 0 <= b
            down = a > 0 >= b
            if x[k] >= after and ((up and rising is not False) or (down and rising is not True)):
                lo, hi = x[k - 1], x[k]
                for _ in range(50):
                    mid = 0.5 * (lo + hi)
                    if (self.between(x, y, k, mid) < level) == up:
                        lo = mid
                    else:
                        hi = mid
                if hi >= after:
                    out.append(hi)
        return out

    def first_crossing(self, x, y, level, rising, after, what):
        c = self.crossings(x, y, level, rising, after)
        if not c:
            raise ValueError(f"{what}: never {'rises' if rising else 'falls'} through {level} after {after:g}")
        return c[0]

    def one_cycle(self, x, y, level, after):
        """One period of an oscillation, from the first rise through level after
        `after` to the next, with the time in periods.  An oscillator has no
        clock to be late against: any frequency error adds up to an arbitrary
        phase, so its shape is compared cycle on cycle and its frequency on its
        own."""
        c = self.crossings(x, y, level, True, after)
        if len(c) < 2:
            raise ValueError(f"fewer than two rising edges after {after:g} s: not oscillating")
        xs, ys = self.window(x, y, c[0], c[1])
        return [(t - c[0]) / (c[1] - c[0]) for t in xs], ys

    def mean(self, x, y, start, stop):
        """Time average over [start, stop].  The trapezoid rule is not an
        approximation here: for a current into capacitors it returns exactly
        the charge that a simulator with trapezoidal integration has moved."""
        xs, ys = self.window(x, y, start, stop)
        area = sum(0.5 * (ys[k] + ys[k + 1]) * (xs[k + 1] - xs[k]) for k in range(len(xs) - 1))
        return area / (stop - start)

    def peak(self, x, y, start, stop):
        """The maximum over [start, stop].  A long step can straddle it, so both
        sides of the highest sample are searched."""
        xs, ys = self.window(x, y, start, stop)
        k = max(range(len(ys)), key=ys.__getitem__)
        lo, hi = xs[max(k - 1, 0)], xs[min(k + 1, len(xs) - 1)]
        return max(ys[k], *(self.at(x, y, lo + (hi - lo) * j / 32) for j in range(33)))

    def peak_to_peak(self, x, y, start, stop):
        return self.peak(x, y, start, stop) + self.peak(x, [-v for v in y], start, stop)


def loop_quantities(freq, h):
    """Low-frequency gain (dB), unity-gain frequency and phase margin (degrees)
    of an open-loop response h that starts near zero phase."""
    gain_db = [20 * math.log10(abs(v)) for v in h]
    phase, last, turns = [], 0.0, 0.0
    for v in h:
        p = math.degrees(math.atan2(v.imag, v.real))
        if p - last > 180:
            turns -= 360
        elif p - last < -180:
            turns += 360
        last = p
        phase.append(p + turns)
    for k in range(1, len(h)):
        if gain_db[k - 1] >= 0 > gain_db[k]:
            w = gain_db[k - 1] / (gain_db[k - 1] - gain_db[k])
            ugf = 10 ** (math.log10(freq[k - 1]) * (1 - w) + math.log10(freq[k]) * w)
            margin = 180 + phase[k - 1] * (1 - w) + phase[k] * w
            return gain_db[0], ugf, margin
    raise ValueError("gain never crosses 0 dB inside the sweep")
