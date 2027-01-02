# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Tests of the judges of tests/families.  They need neither a simulator nor the PDK.

    python3 -m unittest discover -s tests/referee

For every family a record that is made up here and right must pass, and records in which
one thing is wrong must fail: a level, a moment, a charge, whatever the family is about.
The right records come from formulas and small integrations of this file, which ask the
circuit again and not the judge, so that an error in a judge's truth shows here as well.
Where the truth of a family is ngspice, a made-up reference stands in for it.  A judge that
looks at several things gets a record for each in which that thing alone is wrong.
"""
import functools
import itertools
import math
import os
import subprocess
import sys
import tempfile
import unittest
from bisect import bisect_left
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "families"))

import families  # noqa: E402

VT = 1.380649e-23 * 300.15 / 1.602176634e-19


@functools.lru_cache(maxsize=None)
def settings():
    """Every setting of every family, by its name in expected.txt."""
    return {f"{family}: {case.name}": case for family, cases in families.FAMILIES.items() for case in cases()}


# Making records -------------------------------------------------------------------

def even(stop, step, *more):
    """Times from 0 to stop that are `step` apart or a little less, and those in `more`."""
    n = math.ceil(stop / step * (1 - 1e-9))
    return sorted({stop * k / n for k in range(n + 1)}.union(more))


def soon(at, first, last, n=40):
    """n times after `at`, from `first` to `last` seconds, each farther by one factor."""
    return [at + first * (last / first) ** (k / (n - 1)) for k in range(n)]


def of(t, signals):
    """A record: the times and, by name, what each function of the time says there."""
    return list(t), {name: [f(s) for s in t] for name, f in signals.items()}


def flat(times, given):
    """A current that is even between two neighbours of `times` and moves there what
    given(t) says has been moved by then: (rows, amperes), two rows at every time."""
    rows, amps = [], []
    for a, b in zip(times, times[1:]):
        rows += [a, b]
        amps += [(given(b) - given(a)) / (b - a)] * 2
    return rows, amps


def pieces(step, *parts):
    """A record of signals in parts (from, to, {name: function of the time}), with a row at
    both ends of each."""
    t, d = [], {name: [] for name in parts[0][2]}
    for begin, end, signals in parts:
        n = max(8, math.ceil((end - begin) / step))
        rows = [begin + (end - begin) * k / n for k in range(n)] + [end]
        t += rows
        for name, y in d.items():
            y += [signals[name](s) for s in rows]
    return t, d


def turns(stop, step, legs):
    """A record of signals that go through `legs`, one after the other: (seconds, {name:
    function of the time since the leg began}).  Two rows at every change."""
    t, d, at = [], {}, 0.0
    for lasts, signals in legs:
        n = max(8, math.ceil(lasts / step))
        for k in range(n + 1):
            s = min(lasts * k / n, stop - at)
            t.append(at + s)
            for name, f in signals.items():
                d.setdefault(name, []).append(f(s))
            if at + s >= stop:
                return t, d
        at += lasts
    raise AssertionError("not enough legs")


def stretched(leg, factor):
    """A leg of `turns` that does the same and takes longer."""
    lasts, signals = leg
    return lasts * factor, {name: lambda s, f=f: f(s / factor) for name, f in signals.items()}


# Spoiling them ---------------------------------------------------------------------

def edit(record, signal, change):
    """The record with change(time, value) in the place of one signal's values."""
    t, d = record
    return t, {**d, signal: [change(s, v) for s, v in zip(t, d[signal])]}


def ringing(record, signal, amps):
    """The record with one signal up and down by `amps` from row to row, which moves no charge."""
    t, d = record
    return t, {**d, signal: [v + (-1) ** k * amps for k, v in enumerate(d[signal])]}


def slower(record, factor):
    """The same curves with everything happening later in proportion to the time."""
    t, d = record
    return t, {name: [families.between(t, y, s / factor) for s in t] for name, y in d.items()}


def late(record, seconds):
    """The same curves with everything happening `seconds` later."""
    t, d = record
    return t, {name: [families.between(t, y, max(s - seconds, t[0])) for s in t] for name, y in d.items()}


# Small pieces of circuits --------------------------------------------------------------

def solve(f, lo, hi):
    """Where a rising function is zero."""
    for _ in range(80):
        middle = (lo + hi) / 2
        lo, hi = (lo, middle) if f(middle) > 0 else (middle, hi)
    return (lo + hi) / 2


def junction(amps, e):
    """The current of a diode with `amps` of saturation current and e volts per e-fold."""
    return lambda v: amps * math.expm1(min(v / e, 600.0))


def charging(clamp, rail):
    """1 A/s into 1 nF and 100 megohm with a clamp that takes clamp(v), from rest: times,
    volts and the clamp's current.  Implicit steps, ten for a row, which stay on the clamp
    however steep it is; the ramp's charge is exact."""
    stop = 2 * math.sqrt(2e-9 * rail)
    h = stop / 2000
    v = solve(lambda x: x / 1e8 + clamp(x), -1.0, rail + 1)
    rows = [(0.0, v, clamp(v))]
    for k in range(2000):
        v = solve(lambda x: (x - v) * 1e-9 / h + x / 1e8 + clamp(x) - (k + 0.5) * h, v - 1, 1e4)
        if k % 10 == 9:
            rows.append((stop * (k + 1) / 2000, v, clamp(v)))
    return [list(column) for column in zip(*rows)]


def runge(f, y, h):
    """One step of the fourth-order rule for a list of values that do not ask for the time."""
    k1 = f(y)
    k2 = f([a + h / 2 * b for a, b in zip(y, k1)])
    k3 = f([a + h / 2 * b for a, b in zip(y, k2)])
    k4 = f([a + h * b for a, b in zip(y, k3)])
    return [a + h / 6 * (p + 2 * q + 2 * r + s) for a, p, q, r, s in zip(y, k1, k2, k3, k4)]


class Lines:
    """A source made of straight lines, and as a sum of ramps, one from every corner on."""

    def __init__(self, *points):
        slopes = [0.0] + [(v - u) / (b - a) for (a, u), (b, v) in zip(points, points[1:])] + [0.0]
        self.points = [list(column) for column in zip(*points)]
        self.ramps = [(t, b - a) for (t, _), a, b in zip(points, slopes, slopes[1:])]

    def value(self, t):
        times, volts = self.points
        return volts[0] if t <= times[0] else volts[-1] if t >= times[-1] else families.between(times, volts, t)

    def slope(self, t, before=False):
        return sum(a for s, a in self.ramps if (t > s if before else t >= s))

    def behind(self, t, tau):
        """How far something that follows with a lag of tau seconds is behind it."""
        return sum(-a * tau * math.expm1(-(t - s) / tau) for s, a in self.ramps if t > s)

    def lagged(self, t, tau):
        return self.value(t) - self.behind(t, tau)


class Judges(unittest.TestCase):
    """test_NAME asks the judge of the family NAME."""

    def check(self, setting, right, **wrong):
        """`right` must pass.  Every record in `wrong` must fail, and because of what it
        says: it is complete, so it is the family's own judge who has to see it."""
        case = settings()[setting]
        self.assertEqual(set(right[1]), set(case.saves))
        verdict, remark = families.judge(case, lambda: right)
        self.assertEqual(verdict, "right", f"{setting}: {remark}")
        self.assertGreater(len(wrong), 1)
        for what, record in wrong.items():
            with self.subTest(setting=setting, wrong=what):
                self.assertIsNone(families.incomplete(case.analysis, record[0]))
                good, remark = case.judge(*record)
                self.assertFalse(good, remark)

    def between_points(self, setting, points, at, signal, amps, **beside):
        """`points` that are right, and in the middle of the step that ends at or after `at` a
        row with `amps` more in `signal`, as Sumac writes it where the line would miss a
        charge.  That is right, but not if it is said to be a point, nor if it adds a charge
        that has not flowed, nor if a point is off.  What `beside` adds to other signals there
        is wrong."""
        t, d = points
        n = bisect_left(t, at)
        half = 0.5 * (t[n - 1] + t[n])
        row = lambda **more: (t[:n] + [half] + t[n:], {name: y[:n] + [0.5 * (y[n - 1] + y[n]) + more.get(name, 0.0)] + y[n:] for name, y in d.items()})
        right = row(**{signal: amps})
        others = {f"{name}_off": (*row(**{signal: amps, name: more}), set(t)) for name, more in beside.items()}
        self.check(setting, (*right, set(t)), a_point=(*right, {*t, half}), nobody_says_what_it_is=right, charge_added=(*row(**{signal: 1e4 * amps}), set(t)),
                   a_point_off=(*edit(right, signal, lambda s, v: v + amps if s == t[n] else v), set(t)), **others)

    def against(self, reference):
        """Until the test ends `reference` is what ngspice says."""
        fake = mock.patch.object(families, "ngspice", lambda *_, **__: reference)
        fake.start()
        self.addCleanup(fake.stop)

    # Clamps

    def ramp_into(self, setting, clamp, rail):
        t, x, _ = charging(clamp, rail)
        right = t, {"x": x}
        self.check(setting, right,
                   never_held=(t, {"x": charging(lambda v: 0.0, rail)[1]}),
                   charge_lost_on_the_way=edit(right, "x", lambda s, v: 0.95 * v if v < 0.95 * rail else v),
                   lets_go_for_a_while=edit(right, "x", lambda s, v: 0.97 * v if 0.8 < s / t[-1] < 0.85 else v),
                   ends_too_low=edit(right, "x", lambda s, v: v - 0.2 if s > 0.99 * t[-1] else v))

    def test_idiode(self):
        for n, rail in ((0.1, 48.0), (0.001, 400.0)):
            law = junction(1e-9, n * VT)
            self.ramp_into(f"idiode: n={n:g} {rail:g}V 0.001", lambda v: law(v - rail), rail)

    def test_bclamp(self):
        law = junction(1e-9, 2e-3)
        self.ramp_into("bclamp: 2mV 48V 0.001", lambda v: law(v - 48), 48.0)

    def test_steep(self):
        law = junction(1e-9, 1e-6)
        self.ramp_into("steep: source 1uV 48V 0.001", lambda v: law(v - 48), 48.0)

    def test_zener(self):
        self.ramp_into("zener: bv=51 nbv=0.1 0.001", lambda v: 1e-3 * math.exp(min((v - 51) / (0.1 * VT), 600.0)), 51.0)

    @staticmethod
    def at_rest(amps, rail, e):
        """The node of dcclamp, by its diode's logarithm."""
        v = 0.0
        for _ in range(50):
            i = amps - v / 1e8 - (v - rail) * 1e-12
            v = rail + e * math.log1p(i / 1e-9) if i > 0 else amps * 1e8 + 0.1
        return v

    def test_dcclamp(self):
        v = self.at_rest(1e-3, 48.0, 0.1 * VT)
        self.check("dcclamp: diode 2586uV 48V 0.001A 0.001", ([0.0], {"x": [v]}), no_drop=([0.0], {"x": [48.0]}), too_high=([0.0], {"x": [v + 0.01]}))

    def test_dcsweep(self):
        t = [k * 5e-5 for k in range(21)]
        x = [solve(lambda v, i=i: v / 1e8 + 1e-9 * math.expm1((v - 48) / (0.1 * VT)) + (v - 48) * 1e-12 - i, 0.0, 49.0) for i in t]
        self.assertAlmostEqual(x[-1], self.at_rest(1e-3, 48.0, 0.1 * VT), 9)
        self.check("dcsweep: diode 2586uV 48V up", (t, {"x": x}),
                   a_value_late=(t, {"x": x[:1] + x[:-1]}), one_value_off=(t, {"x": x[:7] + [x[7] + 0.02] + x[8:]}))

    # Switches and jumps

    def test_switch(self):
        # 100 V behind 1 megohm charge 1 nF to 70 V, and 1001 ohm take it down to 50 V.
        r = 1e6 * 1001 / (1e6 + 1001)
        rest = 100 * r / 1e6
        up = lambda a, b: (1e-3 * math.log((100 - a) / (100 - b)), {"x": lambda s: 100 - (100 - a) * math.exp(-s / 1e-3)})
        down = lambda a, b: (r * 1e-9 * math.log((a - rest) / (b - rest)), {"x": lambda s: rest + (a - rest) * math.exp(-s / (r * 1e-9))})
        steady = lambda: itertools.cycle((down(70, 50), up(50, 70)))
        right = turns(6e-3, 1e-5, itertools.chain([up(0, 70)], steady()))
        self.check("switch: 100V node 0.001", right, too_slow=slower(right, 1.05),
                   a_turn_missed=turns(6e-3, 1e-5, itertools.chain([up(0, 70), down(70, 50), up(50, 85), down(85, 50)], steady())))
        # With a step of a fifth of a period rows say little, but the turns still count.
        pause = lambda volts, lasts: (lasts, {"x": lambda s: volts})
        dies = itertools.chain([up(0, 70)], itertools.islice(steady(), 13), [up(50, 59.9), pause(59.9, 6e-3)])
        idles = itertools.cycle((down(70, 50), stretched(up(50, 70), 1.025)))
        self.check("switch: 100V step 100u 0.001", right, too_slow=turns(6e-3, 1e-5, itertools.chain([up(0, 70)], idles)), all_too_late=late(right, 26e-6),
                   dies=turns(6e-3, 1e-5, dies),
                   one_period_too_long=turns(6e-3, 1e-5, itertools.chain([up(0, 70), down(70, 50), up(50, 70), pause(70, 26e-6)], steady())))

        # Closed from where the sine passes 0.95 V to where it has fallen to 0.85 V.
        turn = math.asin(0.0625) / math.tau
        out = lambda s: 1.8 * 10 / 10010 if 0 < (s * 1e3 - turn) % 1.0 < 0.5 else 1.8
        self.against(of(even(5e-3, 2.5e-7), {"out": out}))
        right = of(even(5e-3, 2e-5), {"out": out})
        self.check("switch: comparator 0.001", right, late=late(right, 6e-5), a_half_wave_missed=edit(right, "out", lambda s, v: 1.8 if s < 1e-3 else v))

    def test_jump(self):
        up = math.asin(0.3) / math.tau
        z = lambda s: 2.5 if up < s * 1e3 % 1.0 < 0.5 - up else 0.0
        right = of(even(3e-3, 1e-5), {"z": z})
        self.check("jump: sine 0.001", right, late=late(right, 4e-5), a_jump_missed=edit(right, "z", lambda s, v: 0.0 if 1e-3 < s < 2e-3 else v),
                   a_little_too_high=edit(right, "z", lambda s, v: v + 0.075), one_row_off=edit(right, "z", lambda s, v: v + 0.2 if 0.201e-3 < s < 0.211e-3 else v))
        rise = lambda a, b: (1e-4 * math.log((5 - a) / (5 - b)), {"n": lambda s: 5 - (5 - a) * math.exp(-s / 1e-4)})
        fall = lambda a, b: (1e-4 * math.log(a / b), {"n": lambda s: a * math.exp(-s / 1e-4)})
        right = turns(2e-3, 2e-6, itertools.chain([rise(0, 3.75)], itertools.cycle((fall(3.75, 1.25), rise(1.25, 3.75)))))
        self.check("jump: hysteresis 0.001", right, too_slow=slower(right, 1.04),
                   turns_too_soon=turns(2e-3, 2e-6, itertools.chain([rise(0, 3.5)], itertools.cycle((fall(3.5, 1.5), rise(1.5, 3.5))))))

    def test_event(self):
        # A sine in 32 steps to the volt behind 5 us.
        t, z = [0.0], [0.0]
        for k in range(20000):
            y = math.floor(32 * math.sin(math.tau * 1e3 * (t[-1] + 5e-8))) / 32
            t.append((k + 1) * 1e-7)
            z.append(y + (z[-1] - y) * math.exp(-0.02))
        self.against((t, {"z": z}))
        right = t[::20], {"z": z[::20]}
        self.check("event: quantizer 0.001", right, late=late(right, 3e-5), stuck_for_a_while=edit(right, "z", lambda s, v: 0.5 if 0.1e-3 < s < 0.4e-3 else v))

    def test_relax(self):
        # The comparator is all but ideal, and its output, 1 kilohm away, carries both
        # dividers: with 5 V behind it the output is at 4.8349 V + 0.00943 v(n).
        g = 1e-3 + 1 / 20e3 + 1 / 100e3
        base, part = (5e-3 + 2.5 / 20e3) / g, 1 / 100e3 / g
        goal, tau = base / (1 - part), 1e-4 / (1 - part)
        turn = (base + 2.5) / 2 / (1 - part / 2)
        n = lambda s, a: goal - (goal - a) * math.exp(-s / tau)
        high = lambda a: (tau * math.log((goal - a) / (goal - turn)), {"o": lambda s: base + part * n(s, a)})
        low = lambda: (high(5 - turn)[0], {"o": lambda s: 5 - base - part * n(s, 5 - turn)})
        legs = lambda: itertools.chain([high(0.0)], itertools.cycle((low(), high(5 - turn))))
        self.assertAlmostEqual(2 * low()[0], 220.457e-6, delta=0.1e-6)
        right = turns(2e-3, 2e-6, legs())
        self.check("relax: 24 2.51e-05", right, too_slow=slower(right, 1.02), too_many_rows=turns(2e-3, 7e-8, legs()),
                   a_row_off=edit(right, "o", lambda s, v: 4.4 if 6e-5 < s < 6.3e-5 else v))

    def test_scale(self):
        x = lambda s: solve(lambda v: v + 2e-6 * math.sinh(max(min(v / 25e-3, 600), -600)) - 30 * math.sin(math.tau * 1e3 * s), -30.0, 30.0)
        right = of(even(2e-3, 1e-5), {"x": x})
        self.check("scale: 25000uV 30V 0.001", right, late=late(right, 1e-6), one_percent_high=edit(right, "x", lambda s, v: 1.01 * v))

    # Currents, coils and bridges

    def test_current(self):
        law = junction(1e-9, 0.1 * VT)
        t, x, i = charging(lambda v: law(v - 48), 48.0)
        right = t, {"x": x, "i(vr)": i}
        self.check("current: n=0.1 48V 0.001", right, charge_lost=edit(right, "i(vr)", lambda s, v: 0.97 * v),
                   alternates=(t, {"x": x, "i(vr)": [v * (1.1 if k % 2 else 0.9) for k, v in enumerate(i)]}),
                   node_too_high=edit(right, "x", lambda s, v: v + 0.1 if v > 48 else v), node_too_low=edit(right, "x", lambda s, v: 0.97 * v if v < 45 else v))

    def flown_back(self, slow=1.0, ring=1.0):
        """`flyback` with 48 V and n = 1.  `slow`: how much longer the diode conducts than
        it should; `ring`: how much is left of the swing that follows."""
        L, C, R = 1e-3, 100e-12, 1e5
        coil = lambda s: 120 - (120 - 1.2e-4) * math.exp(-100 * (s - 1e-6))
        t = even(101e-6, 1e-6)
        x, i = [12.0 if s <= 1e-6 else 0.1 * coil(s) for s in t], [1.2e-4 if s <= 1e-6 else coil(s) for s in t]
        w, z, i1 = 1 / math.sqrt(L * C), math.sqrt(L / C), coil(101e-6)
        drop = lambda a: VT * math.log1p(max(a, 0.0) / 1e-9)
        angle = 0.0
        while x[-1] < 48 + drop(i1):
            angle += 1e-4
            t.append(101e-6 + angle / w)
            x.append(min(12 + (0.1 * i1 - 12) * math.cos(angle) + i1 * z * math.sin(angle), 48 + drop(i1)))
            i.append(i1 * math.cos(angle) - (0.1 * i1 - 12) / z * math.sin(angle))
        while i[-1] > 48 / R:
            [new] = runge(lambda y: [(12 - 48 - drop(y[0] - 48 / R)) / L / slow], [i[-1]], 1e-8)
            t.append(t[-1] + 1e-8)
            i.append(new)
            x.append(48 + drop(new - 48 / R))
        end = t[-1]
        for k in range(1, 20000):
            s = k * 1e-8
            if end + s >= 300e-6:
                break
            swing = ring * 36 * math.exp(-s / (2 * R * C))
            t.append(end + s)
            x.append(12 + swing * math.cos(w * s))
            i.append(1.2e-4 - swing / z * math.sin(w * s))
        return t + [300e-6], {"x": x + [12.0], "i(vm)": i + [1.2e-4]}

    def test_flyback(self):
        right = self.flown_back()
        self.check("flyback: 48V n=1 jump 0.001", right, conducts_too_long=self.flown_back(slow=1.012), no_ring=self.flown_back(ring=0.0),
                   coil_too_weak=edit(right, "i(vm)", lambda s, v: 0.98 * v), overshoots=edit(right, "x", lambda s, v: v + 1 if v > 48 and s < 101.5e-6 else v),
                   current_off_once=edit(right, "i(vm)", lambda s, v: v + 0.05 if 49.5e-6 < s < 50.5e-6 else v),
                   node_off_once=edit(right, "x", lambda s, v: v + 0.5 if 49.5e-6 < s < 50.5e-6 else v),
                   swings_again=edit(right, "x", lambda s, v: v + 5 if 280e-6 < s < 281e-6 else v))
        # With a row every 160 ns of the ring, whose period is 2 us, the lowest one is 3 % of the
        # swing above the trough.
        t, d = right
        leaves = next(k for k in range(len(t)) if t[k] > 101.5e-6 and d["x"][k] < 47)
        keep = [k for k in range(len(t)) if k < leaves or k % 16 == 6 or k == len(t) - 1]
        self.check("flyback: 48V n=1 jump 0.001", ([t[k] for k in keep], {name: [y[k] for k in keep] for name, y in d.items()}),
                   too_deep=edit(right, "x", lambda s, v: 12 - 1.03 * (12 - v) if v < 0 else v), too_flat=edit(right, "x", lambda s, v: 12 - 0.97 * (12 - v) if v < 0 else v))

    def test_bridge(self):
        # 1 kV against 26 mV of drops: |sin| behind 0.1 H and 10 ohm, half a period at a time.
        w, turn = math.tau * 50, 10e-3
        size, lag = 1e3 / math.hypot(10, 0.1 * w), math.atan2(0.1 * w, 10)
        starts = [0.0]
        for _ in range(6):
            starts.append(size * math.sin(lag) + (starts[-1] + size * math.sin(lag)) * math.exp(-1))

        def load_at(s):
            k = min(int(s / turn), 5)
            return size * math.sin(w * (s - k * turn) - lag) + (starts[k] + size * math.sin(lag)) * math.exp(-100 * (s - k * turn))
        source = lambda s: 1e3 * math.sin(w * s)
        e = 0.01 * VT
        right = of(even(60e-3, 50e-6), {"p": lambda s: abs(source(s)) - 2 * e * math.log1p(load_at(s) / 1e-9), "i(vm)": load_at,
                                       "i(v1)": lambda s: -load_at(s) * math.tanh(source(s) / (2 * e))})
        self.check("bridge: L 1000V n=0.01 0.001", right, load_too_high=edit(right, "i(vm)", lambda s, v: 1.01 * v),
                   load_off_once=edit(right, "i(vm)", lambda s, v: v + 5 if 32.98e-3 < s < 33.02e-3 else v),
                   source_leaks=edit(right, "i(v1)", lambda s, v: v + 0.018 * max(right[1]["i(vm)"])),
                   source_turns_late=(right[0], {**right[1], "i(v1)": late(right, 1e-4)[1]["i(v1)"]}),
                   output_negative=edit(right, "p", lambda s, v: v - 30 if 20e-3 < s < 21e-3 else v))

    def test_thyristor(self):
        last = 10e-3 * (1 - math.asin(0.05 * 10.1 / 100) / math.pi)
        k = lambda s, fire=5e-3, last=last: 100 * math.sin(math.tau * 50 * s) / 1.01 if fire <= s % 20e-3 <= last else 0.0
        t = even(60e-3, 20e-6)
        self.check("thyristor: 90deg 10ohm jump 0.001", of(t, {"k": k}), fires_late=of(t, {"k": lambda s: k(s, 5.2e-3)}),
                   never_lets_go=of(t, {"k": lambda s: k(s, last=20e-3)}), one_pulse_missed=of(t, {"k": lambda s: k(s) * (s > 20e-3)}),
                   a_little_too_high=of(t, {"k": lambda s: k(s) + 0.25}), one_row_off=of(t, {"k": lambda s: k(s) + (12e-3 < s < 12.02e-3)}))

    def half_bridge(self):
        """`halfbridge` with n = 1 and nothing at the node."""
        drop = lambda i: VT * math.log1p(max(i, 0.0) / 1e-9)
        phases = ((4e-6, lambda i: 48 - 0.01 * i), (0.2e-6, lambda i: -drop(i)), (5.6e-6, lambda i: -0.01 * i), (0.2e-6, lambda i: -drop(i)))
        t, x, coil, supply, y = [0.0, 0.1e-6], [0.0, 0.0], [0.0, 0.0], [0.0, 0.0], 0.0
        for k in range(30):
            at = 0.1e-6 + k * 10e-6
            for j, (lasts, volts) in enumerate(phases):
                n = round(lasts / 0.08e-6 + 0.5)
                for m in range(n + 1):
                    # The first row of a phase comes 1 ns after the last one of the phase before.
                    if m:
                        [y] = runge(lambda a: [(volts(a[0]) - 4 * a[0]) / 1e-4], [y], lasts / n)
                    s = at + (lasts * m / n if m else 1e-9)
                    if s > 300e-6:
                        continue
                    t.append(s)
                    x.append(volts(y))
                    coil.append(y)
                    supply.append(-y if j == 0 else 0.0)
                at += lasts
        t.append(300e-6)
        return t, {"x": x + x[-1:], "i(vm)": coil + coil[-1:], "i(vdd)": supply + supply[-1:]}

    def test_halfbridge(self):
        right = self.half_bridge()
        begins = lambda s: (s - 0.1e-6) % 10e-6 < 2e-9
        once = lambda s: 55e-6 < s < 55.08e-6
        self.check("halfbridge: n=1 jump no C 0.001", right, coil_too_strong=edit(right, "i(vm)", lambda s, v: 1.01 * v),
                   charge_lost=edit(right, "i(vdd)", lambda s, v: 0.985 * v), supply_off_once=edit(right, "i(vdd)", lambda s, v: v + 0.3 if once(s) else v),
                   no_drop_while_both_are_off=edit(right, "x", lambda s, v: max(v, -0.05)), node_too_high=edit(right, "x", lambda s, v: v + 0.18),
                   node_off_once=edit(right, "x", lambda s, v: v + 0.4 if once(s) else v),
                   spike_above=edit(right, "x", lambda s, v: 60.0 if begins(s) else v), spike_below=edit(right, "x", lambda s, v: -9.0 if begins(s) else v))

    def test_hyst(self):
        # The table turns where its input is at a corner, 25 mV before the 3.75 V that half
        # the output holds, and again 25 mV after 1.25 V.
        rise = lambda a, b: (1e-4 * math.log((5 - a) / (5 - b)), {"n": lambda s: 5 - (5 - a) * math.exp(-s / 1e-4)})
        fall = lambda a, b: (1e-4 * math.log(a / b), {"n": lambda s: a * math.exp(-s / 1e-4)})
        legs = lambda top: itertools.chain([rise(0, top)], itertools.cycle((fall(top, 5 - top), rise(5 - top, top))))
        stop = 10.5 * 2 * fall(3.725, 1.275)[0]
        right = turns(stop, 2e-6, legs(3.725))
        self.check("hyst: table 25000uV no C 0.001", right, turns_at_the_wrong_corner=turns(stop, 2e-6, legs(3.75)),
                   one_row_off=edit(right, "n", lambda s, v: v + 0.1 if 3e-4 < s < 3.02e-4 else v))

    def test_instant(self):
        def x(s, *steps):
            return sum(-math.expm1(-(s - at) / 1e-6) for at in steps if s > at)
        t = even(20e-6, 0.1e-6, 3.3e-6, 3.301e-6)
        right = of(t, {"x": lambda s: x(s, 3.3e-6, 3.301e-6)})
        self.check("instant: RC +1V 1e-09s apart at 3.3us", right, one_jump_lost=of(t, {"x": lambda s: x(s, 3.3e-6)}), late=late(right, 0.05e-6))
        # 1 V behind 10 ohm, 1 uH and 1 nF from 0.3 us on.
        t, y = even(2e-6, 1e-9), [0.0, 0.0]
        ring = []
        for s in t:
            ring.append(y[0])
            if s >= 0.2999e-6:
                y = runge(lambda a: [a[1] / 1e-9, (1 - a[0] - 10 * a[1]) / 1e-6], y, 1e-9)
        self.assertAlmostEqual(max(ring), 1.6046, 3)
        right = t, {"x": ring}
        self.check("instant: RLC at 0.3us 0.001", right, late=late(right, 2e-9), too_weak=edit(right, "x", lambda s, v: 1 + 0.9 * (v - 1) if v > 1 else v))

    def test_chatter(self):
        # 1 mA takes 1 uF up by 1 V/ms, 1 ohm takes it down towards 1 mV within 1 us.
        up = lambda a, b: ((b - a) * 1e-3, {"x": lambda s: a + 1e3 * s})
        down = lambda a, b: (1e-6 * math.log((a - 1e-3) / (b - 1e-3)), {"x": lambda s: 1e-3 + (a - 1e-3) * math.exp(-s / 1e-6)})
        stop = 1.03e-3 + 20 * (up(0.97, 1.03)[0] + down(1.03, 0.97)[0])
        legs = lambda h: itertools.chain([up(0, 1 + h)], itertools.cycle((down(1 + h, 1 - h), up(1 - h, 1 + h))))
        right = turns(stop, stop / 400, legs(0.03))
        tooth = up(0.0, 1.03)[0] + 5 * (up(0.97, 1.03)[0] + down(1.03, 0.97)[0])
        self.check("chatter: h=0.03 ron=1 0.001", right, turns_too_often=turns(stop, stop / 400, legs(0.02)),
                   too_far=turns(stop, stop / 400, legs(0.04)), charge_lost=edit(right, "x", lambda s, v: 0.99 * v if v < 0.9 else v),
                   too_slow=turns(stop, stop / 400, itertools.chain([up(0, 1.03)], itertools.cycle((down(1.03, 0.97), stretched(up(0.97, 1.03), 1.18))))),
                   too_far_once=edit(right, "x", lambda s, v: v + 0.02 if v > 1.02 and abs(s - tooth) < 1e-5 else v))
        # Without hysteresis any pattern is right that stays at 1 V.
        right = of(even(2e-3, 5e-6), {"x": lambda s: min(1e3 * s, 1.0)})
        self.check("chatter: h=0 ron=1 0.001", right, too_far=edit(right, "x", lambda s, v: 1.01 if s > 1e-3 else v),
                   falls=edit(right, "x", lambda s, v: 0.0 if s > 1.5e-3 else v))

    def test_ophyst(self):
        t = even(100e-6, 1e-6)
        high = 2.5 + 2.5 * math.tanh(1.25 / 25e-3)
        right = of(t, {"c": lambda s: high, "p": lambda s: high / 2 + 1.25, "in": lambda s: 2.5})
        self.check("ophyst: tran 25000uV in=2.5", right, no_state=edit(edit(right, "c", lambda s, v: 4.0), "p", lambda s, v: 3.25),
                   changes_its_mind=edit(edit(right, "c", lambda s, v: v if s < 5e-5 else 5 - v), "p", lambda s, v: v if s < 5e-5 else 5 - v),
                   divider_off=edit(right, "p", lambda s, v: v + 0.01), source_off=edit(right, "in", lambda s, v: v + 0.01))
        values = [5.0 * k / 100 for k in range(101)]
        sweep = lambda turn: (values, {"in": values, "c": [5.0 if v < turn else 0.0 for v in values], "p": [3.75 if v < turn else 1.25 for v in values]})
        self.check("ophyst: sweep up 25000uV", sweep(3.2), above_the_band=sweep(4.0), below_the_band=sweep(1.0))
        self.check("ophyst: sweep up 1000uV", sweep(1.3), above_the_band=sweep(3.8), below_the_band=sweep(1.2))
        self.check("ophyst: switch holding itself", ([0.0], {"x": [2.5]}), between_two_states=([0.0], {"x": [3.0]}), off=([0.0], {"x": [2.501]}))

    # Transistors, slivers of time, and clamps with a current through them

    def test_sky(self):
        slow = lambda s: 0.5 - 0.5 * math.cos(math.tau * s / 10e-9)
        curves = {"out": lambda s: 1.8 * slow(s), "y": lambda s: 3.3 * slow(s - 1e-9) ** 2, "i(vr)": lambda s: 1e-4 * slow(s - 3e-9) ** 4}
        self.against(of(even(30e-9, 7e-12), curves))
        right = of(even(30e-9, 20e-12), curves)
        self.check("sky: switch n=1 0.001", right, charge_lost=edit(right, "i(vr)", lambda s, v: 0.98 * v), late=late(right, 0.2e-9),
                   one_row_off=edit(right, "y", lambda s, v: v + 0.2 if 5.01e-9 < s < 5.03e-9 else v), a_little_too_high=edit(right, "out", lambda s, v: v + 0.03))
        right = self.turned("1.2u", 1e-9)
        self.check("sky: oscillator comparison 0.001", right, steps_jump_over_the_chatter=self.turned("1.2u", 1e-9, 1.345),
                   the_rule_keeps_it_alive=slower(right, 1.014))

    @staticmethod
    def turned(stop, step, top=1.355):
        """The oscillator of `sky`, as if its inverters did nothing but follow the
        comparator: 100 ns towards 1.8 V or 0 V, and a turn at `top` or as far from 0 V."""
        rise = lambda a, b: (1e-7 * math.log((1.8 - a) / (1.8 - b)), {"n": lambda s: 1.8 - (1.8 - a) * math.exp(-s / 1e-7)})
        fall = lambda a, b: (1e-7 * math.log(a / b), {"n": lambda s: a * math.exp(-s / 1e-7)})
        return turns(families.number(stop), step, itertools.chain([rise(0, top)], itertools.cycle((fall(top, 1.8 - top), rise(1.8 - top, top)))))

    def test_sliver(self):
        at = 4.9e-6
        beside = at + math.ulp(at)
        t = even(1e-5, 1e-8, at, beside)
        right = of(t, {"i(v1)": lambda s: -(1e-4 + 10 * s)})
        self.check("sliver: ramp corner 1 apart", right, a_spike_in_the_sliver=edit(right, "i(v1)", lambda s, v: -0.2 if s == beside else v),
                   leak_lost=edit(right, "i(v1)", lambda s, v: v + 1e-6))
        slow = lambda size: lambda s: size * math.sin(math.tau * s / 520e-9)
        curves = {"i(vdd)": slow(2e-5), "i(vclk)": slow(-1e-4)}
        self.against(of(even(1e-5, 2e-9), curves))
        right = of(t, curves)
        self.check("sliver: pump corner 1 apart", right, a_spike_in_the_sliver=edit(right, "i(vclk)", lambda s, v: v - 1e-5 if s == beside else v),
                   too_strong=edit(right, "i(vdd)", lambda s, v: v + 5e-6))

    def test_through(self):
        drive = lambda s: 5e-3 * min(max((1.001e-6 - s) / 1e-9, 0.0), 1.0)
        law = junction(1e-9, VT)
        x = lambda s: solve(lambda v: law(v - 400) + v / 1.6e6 - drive(s), 0.0, 401.0)
        t = even(3e-6, 1e-8, 1.0005e-6, 1.001e-6)
        right = of(t, {"1": x, "i(vr)": lambda s: drive(s) - x(s) / 1.6e6})
        self.check("through: rail n=1 1A 0.001", right, does_not_let_go=edit(right, "1", lambda s, v: 400.0 if s > 1e-6 else v),
                   charge_lost=edit(right, "i(vr)", lambda s, v: 0.95 * v), held_too_high=edit(right, "1", lambda s, v: v + 0.1 if s <= 1e-6 else v),
                   flows_on=edit(right, "i(vr)", lambda s, v: 2e-4 if s > 1.1e-6 else v))

    # The currents of sources

    def test_held(self):
        w = math.tau * 1e6
        h = 1 / complex(1, w * 1e-6)
        out = lambda s: abs(h) * math.sin(w * s + math.atan2(h.imag, h.real)) - h.imag * math.exp(-s / 1e-6)
        shown = lambda s: -(1e-9 * w * math.cos(w * s) + (math.sin(w * s) - out(s)) / 1e3)
        right = of(even(5e-6, 0.1e-6), {"out": out, "i(v1)": shown})
        self.check("held: sine trap 0.001", right, too_strong=edit(right, "i(v1)", lambda s, v: 1.03 * v), late=late(right, 10e-9),
                   what_the_resistor_takes_is_lost=edit(right, "i(v1)", lambda s, v: -1e-9 * w * math.cos(w * s)),
                   leaks=edit(right, "i(v1)", lambda s, v: v - 1e-5), node_off_once=edit(right, "out", lambda s, v: v + 0.05 if 2.95e-6 < s < 3.05e-6 else v))
        corners = (0.0, 0.0), (0.5e-6, 0.0), (1.5e-6, 1.0), (2.5e-6, 1.0), (3.5e-6, 0.0), (5e-6, 0.0)
        wave = Lines(*corners[1:5])
        record = lambda step: pieces(step, *((a, b, {"out": lambda s: wave.lagged(s, 1e-6), "i(v1)": lambda s, c=1e-9 * (v - u) / (b - a): -(c + wave.behind(s, 1e-6) / 1e3)})
                                             for (a, u), (b, v) in zip(corners, corners[1:])))
        right = record(0.1e-6)
        self.check("held: edges gear 0.001", right, one_row_off=edit(right, "i(v1)", lambda s, v: v + 1e-4 if 0.95e-6 < s < 1.05e-6 else v),
                   an_edge_lost=edit(right, "i(v1)", lambda s, v: -wave.behind(s, 1e-6) / 1e3 if s < 2e-6 else v))
        self.between_points("held: edges trap 1e-05", record(2e-9), 4e-6, "i(v1)", 1e-6, out=0.01)

    def test_ammeter(self):
        w = math.tau * 1e5
        h = 0.5 / complex(1 + 1e-6, 2e-9 * w)
        size, turn = abs(h), math.atan2(h.imag, h.real)
        shown = lambda farads: lambda s: 1 / (1e6 + 1) + size * (1e-6 * math.sin(w * s + turn) + farads * w * math.cos(w * s + turn))
        right = of(even(1e-5, 0.2e-6), {"i(vs)": shown(1e-9), "i(v1)": lambda s: -shown(2e-9)(s)})
        self.check("ammeter: sine 1A 0.001", right, too_weak=edit(right, "i(vs)", lambda s, v: 0.97 * v), late=late(right, 50e-9),
                   one_capacitor_lost=edit(right, "i(v1)", lambda s, v: -shown(1e-9)(s)))

    # Jumps and races

    def test_tristate(self):
        # What the source has to be for the node to rest at x.  On the way up the node goes
        # where that first reaches the source's voltage, on the way down where it last does.
        x = [-1 + 1e-4 * k for k in range(50001)]
        need = [2 * v - 0.4 * (math.tanh((v - 1) / 50e-3) + math.tanh((v - 1.5) / 50e-3)) for v in x]
        first, last = list(itertools.accumulate(need, max)), list(itertools.accumulate(reversed(need), min))[::-1]
        source = lambda s: 4e3 * min(s, 2e-3 - s)
        up, down = (lambda s, table=table: x[bisect_left(table, source(s))] for table in (first, last))
        node = lambda s: up(s) if s < 1e-3 else down(s)

        def record(node):
            return of(even(2e-3, 2e-6), {"x": node, "s": source, "i(vs)": lambda s: -(source(s) - node(s)) / 1e3})
        # From the lowest state the node goes to the middle one, and not to the highest, where
        # it comes from on the way down.
        self.check("tristate: 50mV step 2u no C 0.001", record(node), past_the_middle_state=record(lambda s: down(s) if s < 1e-3 and 1.1 < up(s) < 1.4 else node(s)),
                   jumps_late=record(lambda s: node(max(s - 2e-5, 0.0))), source_off=edit(record(node), "s", lambda s, v: v + 5e-3),
                   current_off_once=edit(record(node), "i(vs)", lambda s, v: v + 1e-4 if 3e-4 < s < 3.02e-4 else v))

    def test_race(self):
        t = even(2e-6, 1e-8, 1.0001e-6)
        end = lambda a, b: of(t, {"a": lambda s: a if s > 1e-6 else 0.0, "b": lambda s: b if s > 1e-6 else 0.0})
        self.check("race: tanh 10mV 0.9 0.001", end(1.0, 0.0), the_slower_wins=end(0.0, 1.0), undecided=end(0.5, 0.5),
                   moves_before_it_may=edit(end(1.0, 0.0), "b", lambda s, v: 0.1 if s < 0.5e-6 else v))
        self.refuses("race: ring of 3 10mV 0.001", of(even(1e-6, 1e-8), {f"n{k}": lambda s: 0.5 for k in range(3)}))

    def refuses(self, setting, *records):
        """No record passes, whatever it says; a stop with a message is what it is."""
        case = settings()[setting]
        for record in records:
            self.assertEqual(families.judge(case, lambda: record)[0], "WRONG")
        for honest, verdict in ((True, "stop"), (False, "CRASH")):
            self.assertEqual(families.judge(case, mock.Mock(side_effect=families.Stopped("why", honest))), (verdict, "why"))

    def shared(self, flux=1.0):
        """`coils` with 1 mH each, which carry the mean of their two currents when the switch
        has opened.  `flux`: how much of theirs there is then."""
        t = even(4e-4, 1e-6, 101e-6, *soon(101e-6, 1e-12, 1e-7))
        y, now, d = [1.2, 1.2], 1e-6, {"i(l1)": [], "i(l2)": [], "i(v1)": [], "x": []}
        for s in t:
            if s <= 1e-6:
                a, b, x = 1.2, 1.2, 12.0
            elif s <= 101e-6:
                n = max(1, round((s - now) / 1e-7))
                for _ in range(n):
                    y = runge(lambda i: [(12 - 0.1 * (i[0] - i[1])) / 1e-3, (0.1 * (i[0] - i[1]) - 10 * i[1]) / 1e-3], y, (s - now) / n)
                now, (a, b), x = s, y, 0.1 * (y[0] - y[1])
            else:
                a = b = 1.2 + (flux * (y[0] + y[1]) / 2 - 1.2) * math.exp(-(s - 101e-6) / 200e-6)
                x = 12 + (a - 1.2) / 200e-6 * 1e-3
            for name, v in zip(d, (a, b, -a, x)):
                d[name].append(v)
        return t, d

    def test_coils(self):
        right = self.shared()
        self.check("coils: L2=1mH roff=1e+06 0.001", right, flux_appears=self.shared(1.05), charge_lost=edit(right, "i(v1)", lambda s, v: v + 0.04),
                   one_row_off=edit(right, "i(l2)", lambda s, v: v + 0.1 if 49.5e-6 < s < 50.5e-6 else v),
                   node_at_rest_at_once=edit(right, "x", lambda s, v: 12.0 if s > 102e-6 else v))

    # Charges

    def loop(self, amps, sign, more=0.0, c2=1e-9, first=1.0, x=1.0):
        """`caploop`: 1 nF into c2 and 1 megohm, and `more` farads across the source.
        `first`: the part of the first jump's charge that the current's record shows."""
        tau, k = 1e6 * (1e-9 + c2), 1e-9 / (1e-9 + c2)
        volts = lambda s: 0.0 if s <= 1e-6 else 1.0 if s <= 3e-6 else 0.2
        node = lambda s: k * sum(a * math.exp(-(s - at) / tau) for at, a in ((1e-6, 1.0), (3e-6, -0.8)) if s > at)
        given = lambda s: 1e-9 * (volts(s) - node(s)) + more * volts(s) + (first - 1) * (more + k * c2) * (s > 1e-6)
        t, i = flat(even(5e-6, 0.1e-6, 1.000001e-6, 3.000001e-6), given)
        return t, {"x": [x * node(s) for s in t], amps: [sign * a for a in i]}

    def test_caploop(self):
        for setting, amps, sign, more in (("C2=1nF 0.001", "i(b1)", -1, 0.0), ("C2=1nF C0 meter 0.001", "i(vm)", 1, 1e-9)):
            record = functools.partial(self.loop, amps, sign, more)
            self.check(f"caploop: {setting}", record(), charge_lost=record(first=0.0), charge_too_large=record(first=1.05), node_too_low=record(x=0.97),
                       rings=ringing(record(), amps, 7.5e-9))

    def test_uicfight(self):
        # What lies on the node between the two capacitors stays there: 2 nF 0.2 V - 1 nF 0.5 V.
        volts = (1e-9 * 1.2 + 2e-9 * 0.2 - 1e-9 * 0.5) / 3e-9
        right = of(even(5e-6, 0.05e-6), {"x": lambda s: volts * math.exp(-s / 3e-3), "i(vs)": lambda s: -volts / 3e6 * math.exp(-s / 3e-3)})
        self.check("uicfight: C loop 0.001", right, starts_as_given=edit(right, "x", lambda s, v: v if s else 0.2),
                   keeps_what_was_given=edit(right, "x", lambda s, v: v if s == 0 else 0.2), no_current=edit(right, "i(vs)", lambda s, v: 0.0))

    def doubler(self, e, c2, step, supply=1.0, clock=1.0, out=1.0):
        """`pump`: at every edge of the clock one diode levels two capacitors.  `supply` and
        `clock`: how much of the charge of the third falling and the third rising edge the
        records show; `out`: the output in parts of what it should be."""
        def left(v, c, s):
            # y = exp(-v / e) goes to 1 as dy/dt = (1 - y) 1 nA / (c e).
            y = -math.expm1(-1e-9 * s / (c * e)) + math.exp(-min(v / e, 700.0) - 1e-9 * s / (c * e))
            return -e * math.log(y)
        t = even(5e-6, step)
        top, load, by_supply, by_clock = [5.0] * len(t), [5.0 * out] * len(t), [0.0] * len(t), [0.0] * len(t)
        a, b, q1, q2 = 5.0, 5.0, 0.0, 0.0
        for k in range(16):
            at, high = (k + 1) * 5e-6, k % 2 == 0
            both = 1e-9 * c2 / (1e-9 + c2)
            for s in sorted(set(soon(0.0, 1e-13, 5e-6)).union(even(5e-6, step)[1:])):
                if high:
                    # `top` goes up with the clock, and its diode feeds the load.
                    moved = both * (a + 5 - b - left(a + 5 - b, both, s))
                    now = a + 5 - moved / 1e-9, b + moved / c2
                    given = 0.0, moved
                else:
                    moved = 1e-9 * (10 - a - left(10 - a, 1e-9, s))
                    now = a - 5 + moved / 1e-9, b
                    given = moved, -moved
                t.append(at + s)
                top.append(now[0])
                load.append(now[1] * out)
                by_supply.append(q1 + given[0] * (supply if k == 5 else 1.0))
                by_clock.append(q2 + given[1] * (clock if k == 4 else 1.0))
            (a, b), q1, q2 = now, by_supply[-1], by_clock[-1]
        rows, i1 = flat(t, dict(zip(t, by_supply)).__getitem__)
        _, i2 = flat(t, dict(zip(t, by_clock)).__getitem__)
        at = {s: (x, y) for s, x, y in zip(t, top, load)}
        rows[-1] = 85e-6
        nodes = [at[s] for s in rows[:-1]] + [(top[-1], load[-1])]
        return rows, {"top": [x for x, _ in nodes], "out": [y for _, y in nodes], "i(vdd)": [-i for i in i1], "i(vm)": i2}

    def pumps(self, setting, e, c2, step):
        record = functools.partial(self.doubler, e, c2, step)
        self.check(setting, record(), charge_of_an_edge_lost=record(supply=0.0), an_edge_counts_twice=record(clock=2.0), output_too_low=record(out=0.97),
                   supply_rings=ringing(record(), "i(vdd)", 5e-5), clock_rings=ringing(record(), "i(vm)", 5e-5))

    def test_pump(self):
        self.pumps("pump: n=0.1 C2=1nF jump 0.001", 0.1 * VT, 1e-9, 0.1e-6)
        self.pumps("pump: n=1 C2=10nF edge 10ns 0.001", VT, 10e-9, 0.1e-6)

    def test_pump5(self):
        self.pumps("pump5: edge 1ns step 1u 0.0001", 0.1 * VT, 1e-9, 1e-6)

    def test_methods(self):
        record = functools.partial(self.loop, "i(b1)", -1)
        self.check("methods: trbdf2 caploop 0.001", record(), charge_lost=record(first=0.0), node_too_low=record(x=0.97))
        self.pumps("methods: gear pump jump 0.001", 0.1 * VT, 1e-9, 0.1e-6)
        self.edge("methods: trbdf2 edge 10n 0.001", 10e-9, 1e-7)

    # Converters

    def bucks(self, setting, ripple, stop, step, limit):
        """The converter of `buck` with n = 1, whose switch is on until 9.2 V and off until
        `ripple` less."""
        hi, lo, tau, goal = 2.3, 2.3 - ripple / 4, 1e-4 / 4.01, 12 / 4.01
        fall, y = [hi], [hi]
        while y[0] > lo:
            y = runge(lambda i: [-(4 * i[0] + VT * math.log1p(max(i[0], 0.0) / 1e-9)) / 1e-4], y, 1e-9)
            fall.append(y[0])
        off = 1e-9 * (len(fall) - 1 - (lo - fall[-1]) / (fall[-2] - fall[-1]))
        states = lambda coil, on: {"i(l1)": coil, "o": lambda s: 4 * coil(s), "q": lambda s: 5.0 * on, "i(vin)": lambda s: -coil(s) * on}
        up = lambda a: (tau * math.log((goal - a) / (goal - hi)), states(lambda s: goal - (goal - a) * math.exp(-s / tau), 1))
        down = off, states(lambda s: fall[min(round(s / 1e-9), len(fall) - 1)], 0)
        right = turns(stop, step, itertools.chain([up(0.0)], itertools.cycle((down, up(lo)))))
        first = up(0.0)[0]
        t, d = right
        slightly = {name: [v if s <= first else 1.005 * v for s, v in zip(t, d[name])] for name in ("i(l1)", "o", "i(vin)")}
        self.check(setting, right, too_slow=turns(stop, step, itertools.chain([up(0.0)], itertools.cycle((stretched(down, 1 + 5 * limit), up(lo))))),
                   one_turn_taken_back=edit(right, "q", lambda s, v: 5.0 if 0.2 < (s - first) / off < 0.4 else v), levels_off=(t, {**d, **slightly}),
                   load_off_once=edit(right, "o", lambda s, v: 1.03 * v if 0 < s - 0.5 * first < step else v),
                   spike_at_every_turn=(t, {**d, "i(vin)": [-60.0 if s == before else v for before, s, v in zip([-1.0] + t, t, d["i(vin)"])]}))

    def test_hbuck(self):
        case = settings()["hbuck: ripple 0.5V n=1 T/50 0.001"]
        self.bucks("hbuck: ripple 0.5V n=1 T/50 0.001", 0.5, families.number(case.analysis.split()[2]), families.longest_step(case.analysis), 0.037)

    def test_buckstep(self):
        case = settings()["buckstep: 0.5V n=1 T/20 12.5T 0.001"]
        self.bucks("buckstep: 0.5V n=1 T/20 12.5T 0.001", 0.5, families.number(case.analysis.split()[2]), families.longest_step(case.analysis), 0.037)

    def test_relay(self):
        # The coil sees 12 V behind 0.1 ohm with 1 kilohm to ground, or 1 kilohm alone.
        def contact(ohms, start, end):
            upper = lambda i: (12 / ohms - i) / (1 / ohms + 1e-3)
            t, i = [0.0], [start]
            while (i[-1] - end) * (start - end) > 0:
                i += runge(lambda y: [(upper(y[0]) - 100 * y[0]) / 10e-3], i[-1:], 2e-8)
                t.append(t[-1] + 2e-8)
            t[-1] -= 2e-8 * (end - i[-1]) / (i[-2] - i[-1])
            i[-1] = end
            coil = lambda s: families.between(t, i, s)
            return t[-1], {"i(l1)": coil, "x": lambda s: 100 * coil(s), "c": lambda s: upper(coil(s)), "i(vs)": lambda s: -(12 - upper(coil(s))) / ohms}
        case = settings()["relay: 1k +-2V T/50 0.001"]
        cycle = contact(1e9, 0.08, 0.04), contact(0.1, 0.04, 0.08)
        begin = contact(0.1, 0.0, 0.08)
        stop, step = families.number(case.analysis.split()[2]), families.longest_step(case.analysis)
        record = lambda first, *legs: turns(stop, step, itertools.chain([first], itertools.cycle(legs)))
        t, d = right = record(begin, *cycle)
        bounce = begin[0] + 0.2 * cycle[0][0], begin[0] + 0.4 * cycle[0][0]
        turned = [s == before for before, s in zip([-1.0] + t, t)]
        self.check("relay: 1k +-2V T/50 0.001", right, too_slow=record(begin, stretched(cycle[0], 1.5), cycle[1]),
                   bounces=edit(right, "c", lambda s, v: 12.0 if bounce[0] < s < bounce[1] else v),
                   levels_off=record(contact(0.1, 0.0, 0.0804), contact(1e9, 0.0804, 0.0402), contact(0.1, 0.0402, 0.0804)),
                   spike_too_low=(t, {**d, "c": [1.05 * v if new and v < 0 else v for new, v in zip(turned, d["c"])]}),
                   spike_at_every_turn=(t, {**d, "i(vs)": [-2.0 if new else v for new, v in zip(turned, d["i(vs)"])]}),
                   node_off_once=edit(right, "x", lambda s, v: v + 0.3 if 0 < s - 0.5 * begin[0] < 2e-6 else v))

    def test_clampenergy(self):
        coil = lambda s: 120 * -math.expm1(-100 * (s - 1e-6))
        drop = lambda i: VT * math.log1p(max(i, 0.0) / 1e-9)

        def record(slow=1.0, stays=0.0):
            """`stays`: for how long the node is still on the clamp when the current has ended."""
            t = even(101e-6, 1e-6, 1.001e-6)
            i = [coil(s) if s > 1e-6 else 0.0 for s in t]
            x, r, y = [0.1 * a if a else 12.0 for a in i], [0.0] * len(t), i[-1:]
            while y[0] > 0:
                t.append(t[-1] + 2e-8 if len(r) > 120 else 101e-6 + 1e-9)
                y = runge(lambda a: [(12 - 48 - drop(a[0])) / 1e-3 / slow], y, t[-1] - t[-2])
                i.append(max(y[0], 0.0))
                r.append(i[-1])
                x.append(48 + drop(i[-1]) if y[0] > 0 else 12.0)
            if stays:
                t, x, i, r = t + [t[-1] + 1e-9, t[-1] + stays], x[:-1] + [48.0] * 3, i + [0.0] * 2, r + [0.0] * 2
            rest = [s for s in even(300e-6, 1e-6) if s > t[-1]]
            none = [0.0] * len(rest)
            return t + rest, {"x": x + [12.0] * len(rest), "i(l1)": i + none, "i(vr)": r + none}
        right = record()
        once = lambda s: 49.5e-6 < s < 50.5e-6
        self.check("clampenergy: 48V n=1 0.001", right, conducts_too_long=record(slow=1.03), leaks=edit(right, "i(vr)", lambda s, v: v + 0.015),
                   the_first_step_takes_it_all=edit(right, "i(vr)", lambda s, v: v if s < 110e-6 else 0.0), stays_too_long=record(stays=0.64e-6),
                   current_off_once=edit(right, "i(l1)", lambda s, v: v + 0.05 if once(s) else v), node_off_once=edit(right, "x", lambda s, v: v + 0.5 if once(s) else v),
                   clamped_too_high=edit(right, "x", lambda s, v: v + 2 if v > 48 else v))

    def test_floor(self):
        # The window is open for 1000 resolutions of a millisecond.
        w = 1000 * 4096 * 2.0 ** -52 * 1e-3
        t = even(2e-3, 2e-5, 1e-3 + 1e-14)

        def record(w):
            return of(t, {"c": lambda s: -math.expm1(-s) if s <= 1e-3 else 1 - math.exp(-1e-3 - w / 1.002e-12 - (s - 1e-3))})
        self.check("floor: at 0.001s 1000 instants 0.001", record(w), never_open=record(0.0), stays_open=record(1.0), open_too_long=record(1.05 * w))
        # Within the resolution of the time nobody can say which came first.
        case = settings()["floor: at 0.001s 0.3 instants 0.001"]
        for parts, verdict in ((0.0, "right"), (0.3, "right"), (1.0, "right"), (1.5, "WRONG"), (1e9, "WRONG")):
            self.assertEqual(families.judge(case, lambda: record(w * parts / 1000))[0], verdict, f"{parts} resolutions")

    def test_skylatch(self):
        def nodes(first, late=0.0):
            apart = lambda s: 0.9 * math.tanh(1e-3 * math.exp((s - late) / 60e-12))
            return {"a": lambda s: 0.9 + first * apart(s), "b": lambda s: 0.9 - first * apart(s)}
        self.against(of(even(3e-9, 1e-12), nodes(1)))
        t = even(3e-9, 1e-11)
        self.check("skylatch: d=0.001V no C 0.001", of(t, nodes(1)), the_other_wins=of(t, nodes(-1)), decides_late=of(t, nodes(1, 9e-12)),
                   undecided=of(t, {"a": lambda s: 0.9, "b": lambda s: 0.9}),
                   one_row_off=edit(of(t, nodes(1)), "a", lambda s, v: v - 0.1 if 1.995e-9 < s < 2.005e-9 else v))

    def test_tgate(self):
        rest = {"i(vma)": (0.0, 5e-5, 2e-5, -3e-5), "i(vmb)": (0.0, -5e-5, -2e-5, 3e-5)}
        jumps = {"i(vma)": (0.0, 2e-15, -1e-15, -3e-15), "i(vmb)": (0.0, 1e-15, 3e-15, -1e-15)}

        def record(step, ripple, lost=0):
            """What flows at rest and, within a picosecond after each jump, its charge.
            `ripple`: amperes by which the current goes up and down from row to row."""
            t, d = [], {name: [] for name in rest}
            for k in range(4):
                for j, s in enumerate([0.0, 0.5e-12, 1e-12] + even(1e-9, step)[1:]):
                    t.append(k * 1e-9 + s)
                    for name, y in d.items():
                        y.append(rest[name][k] + (-1) ** j * ripple + (jumps[name][k] / 0.5e-12 if j == 1 and k != lost else 0.0))
            return t, d
        # At rest ngspice's rule rings by 0.1 uA; the judge must not ask for that.
        self.against(record(0.25e-12, 1e-7))
        self.check("tgate: w=1um to 0.9V 0.0001", record(1e-11, 0.0), rings=record(1e-11, 1e-6), charge_of_a_jump_lost=record(1e-11, 0.0, lost=2),
                   too_strong_at_rest=edit(record(1e-11, 0.0), "i(vma)", lambda s, v: 1.01 * v))

    # Waves

    def test_unseen(self):
        i = lambda s: 1e-12 / 40e-12 / math.cosh(max(min((s - 1e-9) / 20e-12, 300), -300)) ** 2
        t = even(2.4e-9, 40e-12, *(1e-9 + 2e-12 * k for k in range(-100, 101)))
        right = of(t, {"i(v1)": i})
        self.check("unseen: 1uV 1uF 20ps 0.001", right, not_seen=edit(right, "i(v1)", lambda s, v: 0.0), one_row_of_it=of(even(2.4e-9, 40e-12), {"i(v1)": i}),
                   late=late(right, 5e-12))

    def test_wavestart(self):
        wave = lambda s: math.sin(math.tau * 1e8 * (s - 20e-9)) if s > 20e-9 else 0.0
        t = even(2e-6, 40e-9, *(20e-9 + 0.2e-9 * k for k in range(260)))
        right = of(t, {"a": wave})
        self.check("wavestart: 100MHz 100n direct 0.001", right, first_row_too_late=of([s for s in t if not 20e-9 < s < 33e-9], {"a": wave}),
                   one_row_off=edit(right, "a", lambda s, v: v + 0.01 if 1.03e-6 < s < 1.05e-6 else v))

    # Clamps that let go

    def lets_go(self, setting, law, leak=1 / 1.6e6):
        """5 mA into a clamp at 400 V, which end within a nanosecond."""
        drive = lambda s: 5e-3 * min(max((1.001e-6 - s) / 1e-9, 0.0), 1.0)
        right = of(even(3e-6, 1e-8, *(1e-6 + 1e-10 * k for k in range(11))), {"1": lambda s: solve(lambda v: law(v) + v * leak - drive(s), -1.0, 401.0)})
        self.check(setting, right, does_not_let_go=edit(right, "1", lambda s, v: 400.0), too_late=edit(right, "1", lambda s, v: 400.0 if s < 1.1e-6 else v),
                   one_row_off=edit(right, "1", lambda s, v: v - 10 if 0.5e-6 < s < 0.51e-6 else v))

    def test_observed(self):
        self.lets_go("observed: zener meter 1A 0.001", lambda v: 1e-3 * math.exp(min((v - 400) / VT, 600.0)))
        diode = junction(1e-9, VT)
        self.lets_go("observed: loaded rail leak 10A 0.001", lambda v: diode(v - 400), 1 / 1.6e6 + 1e-9)

    def test_offset(self):
        diode = junction(1e-9, 0.01 * VT)
        self.lets_go("offset: n=0.01 inside 1A 0.001", lambda v: diode(v - 400))

    def test_stale(self):
        e = 0.1 * VT
        law = lambda v: 1e-3 * math.exp(min((v - 48) / e, 600.0)) - 1e-14 * math.exp(min(-v / e, 600.0)) + v / 1e4
        right = of(even(30e-6, 150e-9), {"1": lambda s: solve(lambda v: law(v) - 7.2e-3 * (0.9 + math.sin(math.tau * 1e5 * s)), -1.0, 49.0)})
        self.check("stale: 48V n=0.1 0.1A 0.001", right, late=late(right, 300e-9), clamp_too_high=edit(right, "1", lambda s, v: v * 1.03),
                   one_row_stays=edit(right, "1", lambda s, v: 48.0 if 7.3e-6 < s < 7.5e-6 else v))

    def test_creep(self):
        diode = junction(2.2e-11, 0.1 * VT)
        drive = lambda s: 38e-6 * min(max((1.81e-3 - s) / 0.61e-3, 0.0), 1.0)
        right = of(even(5e-3, 30e-6), {"1": lambda s: solve(lambda v: diode(v - 61) + v / 48e6 - drive(s), -1.0, 62.0)})
        self.check("creep: step 30u 0.001", right, never_lets_go=edit(right, "1", lambda s, v: 61.0), late=late(right, 60e-6))

    def test_kinkstart(self):
        # 3.3 megohm take the node down by 62 V/us, to where the diode carries the rest.
        diode = junction(3.3e-12, VT)
        drive = lambda s: min(max(s - 0.43e-3, 0.0) / 69e-6, 1.0) * 1.3e-3
        node = lambda s: solve(lambda v: drive(s) + v / 3.3e6 - diode(-180 - v), -181.0, 1.0)
        some, dense = even(6.6e-3, 0.132e-3, 0.43e-3), [0.43e-3 + 0.1e-6 * k for k in range(300)]
        right = of(sorted(set(some + dense)), {"1": node})
        self.check("kinkstart: n=1 step 220u 0.001", right, strides_over_the_kink=of(some, {"1": node}),
                   one_row_off=edit(right, "1", lambda s, v: v + 1 if 3e-3 < s < 3.1e-3 else v))

    def test_tunnel(self):
        i = lambda s: -1e-3 / math.cosh((s / 100e-6 - 0.5) / 10e-3) ** 2
        t = even(100e-6, 2e-6, *(50e-6 + 0.05e-6 * k for k in range(-200, 201)))
        right = of(t, {"i(v1)": i})
        self.check("tunnel: W=10mV 0.001", right, one_row_in_the_peak=of(even(100e-6, 2e-6), {"i(v1)": i}), late=late(right, 0.5e-6),
                   not_seen=edit(right, "i(v1)", lambda s, v: 0.0), leaks=edit(right, "i(v1)", lambda s, v: v - 1e-5))

    def test_contradiction(self):
        t = even(1.001e-3, 2e-5)
        self.refuses("contradiction: source alone +1us 0.001", *(of(t, {"y": lambda s: v}) for v in (0.0, 0.5, 1.0)))

    # Charges, one by one

    def driven(self, setting, wave, stop, step, **wrong):
        """A source of straight lines with 1 nF across it and 1 nF behind 1 kilohm."""
        corners = [s for s, _ in wave.ramps if s]
        i = lambda s, before=False: -(1e-9 * wave.slope(s, before) + wave.behind(s, 1e-6) / 1e3)
        t, d = of(even(stop, step, *corners), {"b": lambda s: wave.lagged(s, 1e-6), "i(v1)": i})
        # At a corner the current has the value before it and the one after it.
        for s in reversed(corners):
            k = bisect_left(t, s)
            t.insert(k, s)
            d["b"].insert(k, d["b"][k])
            d["i(v1)"].insert(k, i(s, True))
        right = t, d
        resistor = edit(right, "i(v1)", lambda s, v: v + wave.behind(s, 1e-6) / 1e3)
        self.check(setting, right, what_the_resistor_takes_is_lost=resistor, node_late=(t, {**d, "b": late(right, 0.05e-6)[1]["b"]}),
                   **{what: spoil(right) for what, spoil in wrong.items()})

    def edge(self, setting, wide, step):
        def no_row_at_the_corner(record):
            """The last row before the edge is a step away, and the line from there to the
            first in the edge adds a charge that nothing took."""
            t, d = record
            keep = [k for k, s in enumerate(t) if s != 100e-6]
            return [t[k] for k in keep], {name: [y[k] for k in keep] for name, y in d.items()}
        self.driven(setting, Lines((100e-6, 0.0), (100e-6 + wide, 1.0)), 190e-6, step, no_row_at_the_corner=no_row_at_the_corner,
                    edge_lost=lambda record: edit(record, "i(v1)", lambda s, v: 0.0 if s <= 100e-6 + wide else v))

    def test_edges(self):
        self.edge("edges: edge 10n step 10u 0.001", 10e-9, 1e-7)
        self.edge("edges: edge 1p step 10u 0.0001", 1e-12, 1e-8)

    def test_pwlsine(self):
        points = [(k / 8e6, math.sin(math.tau * (k % 8) / 8)) for k in range(41)]
        self.driven("pwlsine: 8 points 0.001", Lines(*points), 5e-6, 1e-8, a_step_lost=lambda record: edit(record, "i(v1)", lambda s, v: 0.0 if 1e-6 < s < 1.1e-6 else v))

    def test_varactor(self):
        # Between 10 and 30 us the voltage rises by 1 V in 4 us.
        i, none = lambda s: -2.5e5 * 1e-9 / math.sqrt(1 + (s - 10e-6) / 4e-6 / 0.7), lambda s: 0.0
        right = pieces(0.1e-6, (0.0, 10e-6, {"i(v1)": none}), (10e-6, 30e-6, {"i(v1)": i}), (30e-6, 45e-6, {"i(v1)": none}))
        self.check("varactor: ramp m=0.5 0.001", right, linear=edit(right, "i(v1)", lambda s, v: -2.5e5 * 0.45e-9 if v else v),
                   late=late(right, 0.5e-6), leaks=edit(right, "i(v1)", lambda s, v: v - 3e-6),
                   one_row_off=edit(right, "i(v1)", lambda s, v: v - 1e-5 if 19.95e-6 < s < 20.05e-6 else v))
        self.between_points("varactor: ramp m=0.5 0.001", right, 40e-6, "i(v1)", 1e-5)

    def test_capjump(self):
        def record(at):
            return pieces(1e-6, *((a, b, {"i(v1)": lambda s, amps=amps: amps}) for a, b, amps in
                                  ((0.0, 10.37e-6, 0.0), (10.37e-6, at, -1e-5), (at, 110.37e-6, -2e-5), (110.37e-6, 120e-6, 0.0))))
        # Half way up, at 60.37 us, 1 nF become 2 nF.
        self.check("capjump: ramp 0.001", record(60.37e-6), seen_late=record(65e-6), seen_early=record(55e-6), never_seen=record(110e-6))

        ramp = Lines((10.37e-6, 0.0), (110.37e-6, 1.0))
        t, v = even(200e-6, 1e-7, 10.37e-6, 110.37e-6), [0.0]
        for a, b in zip(t, t[1:]):
            middle = ramp.value((a + b) / 2)
            v += runge(lambda y: [(middle - y[0]) / (2e-6 if y[0] > 0.5 else 1e-6)], v[-1:], b - a)
        right = t, {"a": v, "i(v1)": [(y - ramp.value(s)) / 1e3 for s, y in zip(t, v)]}
        self.check("capjump: behind 1k 0.001", right, charge_lost=edit(right, "i(v1)", lambda s, i: 0.97 * i), node_late=edit(right, "a", lambda s, v: 0.97 * v))

    def test_twosrc(self):
        # `series`: both in one loop, 1 nF across them and 1 nF behind 1 kilohm.
        ramp = Lines((1e-6, 0.0), (2e-6, 1.0))
        jump = lambda s: float(s > 1e-6)
        t = even(5e-6, 5e-9, 1e-6 + 1e-13)
        y = lambda s: ramp.lagged(s, 1e-6) - jump(s) * math.expm1(-(s - 1e-6) / 1e-6)
        given = lambda s, part=1.0: 1e-9 * (part * jump(s) + ramp.value(s) + y(s))
        rows, i = flat(t, given)
        _, less = flat(t, lambda s: given(s, 0.0))
        right = rows, {"y": [y(s) for s in rows], "i(b1)": [-a for a in i], "i(v2)": [-a for a in i]}
        self.check("twosrc: series same instant 0.001", right, one_source_does_not_show_the_jump=(rows, {**right[1], "i(v2)": [-a for a in less]}),
                   node_late=(rows, {**right[1], "y": late(right, 0.05e-6)[1]["y"]}),
                   one_row_off=edit(right, "i(b1)", lambda s, v: v + 1e-4 if 2.5e-6 < s < 2.52e-6 else v))

        # `loop`: 1 nF from each to a node that loses what it has with 2 ms.
        ramp = Lines((1.001e-6, 0.0), (2.001e-6, 1.0))
        x = lambda s: (jump(s) * math.exp(-(s - 1e-6) / 2e-3) + ramp.behind(s, 2e-3)) / 2
        t = sorted(t + [1.001e-6, 2.001e-6])
        rows, i1 = flat(t, lambda s: 1e-9 * (jump(s) - x(s)))
        _, i2 = flat(t, lambda s: 1e-9 * (ramp.value(s) - x(s)))
        right = rows, {"x": [x(s) for s in rows], "i(b1)": [-a for a in i1], "i(v2)": [-a for a in i2]}
        self.check("twosrc: loop 1ns later 0.001", right, jump_lost=edit(right, "i(b1)", lambda s, v: 0.0 if s < 1.001e-6 else v),
                   ramp_lost=edit(right, "i(v2)", lambda s, v: 0.0 if s > 1.01e-6 else v), node_too_low=edit(right, "x", lambda s, v: 0.95 * v))

    def test_cancel(self):
        right = of(even(1e-7, 1e-9), {"i(vm)": lambda s: 0.0})
        self.check("cancel: 300V clock 0.001", right, one_capacitor_too_strong=edit(right, "i(vm)", lambda s, v: 3e-8),
                   one_row_off=edit(right, "i(vm)", lambda s, v: 1e-6 * (s == 0.5e-7)),
                   too_many_rows=of(even(1e-7, 4e-12), {"i(vm)": lambda s: 0.0}))

    # What is small first and counts later

    def test_growth(self):
        stop = families.number(settings()["growth: d=1e-09V rising 0.001"].analysis.split()[2])
        supply = Lines((0.0, 3.0), (stop, 3.6))

        def record(rate=1e8, mean=1.0):
            sides = {name: lambda s, sign=sign: supply.lagged(s, 1e-12 / 0.3e-3) / 3 * mean + sign * 0.5e-9 * math.exp(rate * s) for name, sign in (("a", 1), ("b", -1))}
            return of(even(stop, 4e-9), sides)
        right = record()
        self.check("growth: d=1e-09V rising 0.001", right, grows_too_fast=record(rate=1.03e8), grows_too_slowly=record(rate=0.97e8), mean_too_low=record(mean=0.97),
                   one_row_off=edit(right, "a", lambda s, v: v + 0.05 if s == right[0][5] else v))

    def test_icstart(self):
        t = even(1e-3, 1e-6, *soon(0.0, 1e-13, 1e-9, 60), 0.1e-12, 200e-12, 210e-12)
        amps = Lines((0.0, 0.0), (0.1e-12, 0.1), (200e-12, 0.1), (210e-12, 0.0))
        v, lost = [1.0], [1.0]
        for a, b in zip(t, t[1:]):
            n = 20 if b < 1e-9 else 1
            q = sum(amps.value(a + (b - a) * (k + 0.5) / n) for k in range(n)) * (b - a) / n
            v.append(v[-1] * math.exp(-(b - a) / 4.3) + q / 4.3e-12)
            lost.append(lost[-1] + (q / 4.3e-12 if a >= 5e-12 else 0.0))
        self.assertAlmostEqual(v[-1], 5.76628 * math.exp(-1e-3 / 4.3), 5)
        self.check("icstart: at 0 ic uic step 1u 0.001", (t, {"a": v}), what_comes_first_is_lost=(t, {"a": lost}), starts_too_low=(t, {"a": [0.95] + v[1:]}),
                   nothing_comes=(t, {"a": [1.0] * len(t)}))

    # Coils that let go, and rings

    def test_coilstop(self):
        # 8.9 V and later 11.1 V less across 0.19 ohm and 2.8 uH, until 183.01 ns.
        across = Lines((0.0, 0.0), (1e-9, 8.9), (100e-9, 8.9), (101e-9, -11.1))
        coil = lambda s: across.lagged(s, 2.8e-6 / 0.19) / 0.19

        def record(opens=183.01e-9, keeps=0.0):
            t = even(223.01e-9, 0.5e-9, 1e-9, 100e-9, 101e-9, opens, opens + 1e-13)
            return of(t, {"i(l1)": lambda s: coil(s) if s <= opens else keeps * coil(opens) - 1.6e-8,
                          "x": lambda s: min(s / 1e-9, 1.0) * 8.9 - 0.19 * coil(s) if s <= opens else 20.0})
        self.check("coilstop: at -11.2mA 0.001", record(), current_goes_on=record(keeps=1.0), opens_late=record(opens=184.01e-9),
                   node_does_not_follow=edit(record(), "x", lambda s, v: min(v, 9.0)))

    def test_ringphase(self):
        def record(w=1e6, more=1.0, apart=10.25):
            """Each step is a ramp less the same ramp 10 ns later; a ramp of 1 V in 10 ns
            makes s - sin(w s) / w of it, and the coil carries 1 nF times how fast that rises."""
            second = 10e-6 + apart * math.tau / 1e6
            ramps = ((10e-6, 1), (10.01e-6, -1), (second, 1), (second + 10e-9, -1))
            x = lambda s: sum(a * (s - at - more * math.sin(w * (s - at)) / w) for at, a in ramps if s > at) / 10e-9
            i = lambda s: 1e-9 * sum(a * (1 - more * math.cos(w * (s - at))) for at, a in ramps if s > at) / 10e-9
            return of(even(second + 5.6 * math.tau / 1e6, 1e-6, *(s for s, _ in ramps)), {"x": x, "i(l1)": i})
        right = record()
        self.assertAlmostEqual(max(right[1]["x"]), 2 + math.sqrt(2), 2)
        self.check("ringphase: 10.25 periods 0.001", right, period_too_long=record(w=0.995e6), dies_away=record(more=0.95), no_ring=record(more=0.0),
                   current_too_weak=edit(right, "i(l1)", lambda s, v: 0.95 * v))
        # A period that is right within one reltol is good enough, one off by three is not.
        for apart in (10.5, 30.25):
            for w in (1.00099e6, 0.99901e6):
                self.check(f"ringphase: {apart:g} periods 0.001", record(w=w, apart=apart), too_long=record(w=0.997e6, apart=apart), too_short=record(w=1.003e6, apart=apart))

    def test_bridgeonset(self):
        # 10 V at 42.9 kHz, 22 nF and 2.5 kilohm, all four diodes one by one, with the source's
        # ends where what flows into it at one end comes out at the other.
        diode = junction(1e-12, VT)

        def diodes(s, v):
            u = 10 * math.sin(math.tau * 42.9e3 * s)
            a, b = (v + u) / 2, (v - u) / 2
            return diode(a - v), diode(b - v), diode(-a), diode(-b)

        def into(s, v):
            one, two, three, four = diodes(s, v)
            self.assertAlmostEqual(one + two, three + four, delta=1e-9 * (abs(one + two) + 1e-12))
            return (one + two - v / 2500) / 22e-9
        t, p, h = [70e-6 * k / 14000 for k in range(14001)], [0.0], 5e-9
        for s in t[:-1]:
            k1 = into(s, p[-1])
            k2 = into(s + h / 2, p[-1] + h / 2 * k1)
            k3 = into(s + h / 2, p[-1] + h / 2 * k2)
            p.append(p[-1] + h / 6 * (k1 + 2 * k2 + 2 * k3 + into(s + h, p[-1] + h * k3)))
        amps = [diodes(s, v) for s, v in zip(t, p)]
        right = t, {"p": p, "i(v1)": [three - one for one, _, three, _ in amps]}
        self.assertAlmostEqual(-min(right[1]["i(v1)"]), 58.6e-3, delta=0.3e-3)
        self.check("bridgeonset: 22nF 0.001", right, begins_too_high=edit(right, "i(v1)", lambda s, v: 1.5 * v if s < 3e-6 else v),
                   charge_lost=edit(right, "i(v1)", lambda s, v: 0.97 * v), load_too_low=edit(right, "p", lambda s, v: 0.97 * v))
        self.between_points("bridgeonset: 22nF 0.001", right, 60e-6, "i(v1)", 2e-3, p=1.0)

    # When something happens

    def test_fluxwindow(self):
        w = 100000 * 4096 * 2.0 ** -52 * 1e-3
        t = even(2e-3, 2e-5, 1e-3 + 2 * w)

        def record(w):
            # 100 V across 1 uH behind 2 ohm for w seconds.
            return of(t, {"i(l1)": lambda s: 100 * w / 1e-6 * math.exp(-w / 1e-6 - (s - 1e-3)) if s > 1e-3 else 0.0})
        self.check("fluxwindow: at 0.001s 100000 instants 0.001", record(w), never_open=record(0.0), open_too_long=record(1.03 * w), stays_open=record(1e-3))

    def test_graze(self):
        half = math.acos(0.99) / math.tau
        above = lambda s, missed=0: sum(min(max(s * 1e6 - k - (0.25 - half), 0.0), 2 * half) for k in (int(s * 1e6), )) \
            + 2 * half * (int(s * 1e6) - (missed if s > 1e-4 else 0))
        record = lambda missed=0: of(even(200e-6, 0.05e-6), {"c": lambda s: 1e-3 + 1e-3 / 100e-9 * 1e-6 * above(s, missed)})
        right = record()
        self.check("graze: level 0.99 0.0001", right, one_crest_missed=record(1), every_crest_too_short=edit(right, "c", lambda s, v: 1e-3 + 0.99 * (v - 1e-3)),
                   late=late(right, 1e-6), one_row_off=edit(right, "c", lambda s, v: v + 1e-3 if 150.09e-6 < s < 150.11e-6 else v))

    def test_struck(self):
        # 1 uH, 5 times as much reactance as resistance at 1 GHz, 1 V that comes within 1 ps.
        w = math.tau * 1e9
        r, c = w * 1e-6 / 5, 1 / (w * w * 1e-6)

        def record(speed=1.0):
            t, v, y = [0.0, 1e-6], [0.0, 0.0], [0.0, 0.0]
            for k in range(6000):
                u = 0.5 if k == 0 else 1.0
                y = runge(lambda a: [a[1] / c * speed, (u - a[0] - r * a[1]) / 1e-6 * speed], y, 1e-12)
                if k % 10 == 9:
                    t.append(1e-6 + (k + 1) * 1e-12)
                    v.append(y[0])
            more = [s for s in even(3e-6, 50e-9) if s > 1.01e-6]
            some = [s for s in even(1e-6, 50e-9) if 0 < s < 1e-6]
            return t[:1] + some + t[1:] + more, {"c": v[:1] + [0.0] * len(some) + v[1:] + [1.0] * len(more)}
        right = record()
        self.assertGreater(max(right[1]["c"]), 1.7)
        rings = lambda s: 1e-6 < s < 1.01e-6
        t, d = right
        self.check("struck: 1000ps Q=5 step 1u 0.001", right, no_ring=([s for s in t if not rings(s)], {"c": [v for s, v in zip(t, d["c"]) if not rings(s)]}),
                   rings_too_slowly=record(0.9), does_not_come_to_rest=edit(right, "c", lambda s, v: v + 0.03 if s > 2e-6 else v))

    def test_late(self):
        # 10 uA into 1 nF from 1.1 ms on, and until then 10 uV less than 1 V.
        record = lambda opens: of(even(1.15e-3, 1e-5, 1.0005e-3, 1.001e-3, min(opens, 1.15e-3)), {"c": lambda s: 1 - 1e-5 * (s >= 1.001e-3) - 1e4 * max(s - opens, 0.0)})
        self.check("late: return k=100 0.001", record(1.1e-3), lets_go_late=record(1.103e-3), lets_go_early=record(1.09e-3), never_lets_go=record(2e-3))

    # What a run costs, and what the print step may change

    def test_tinywave(self):
        out = lambda s: Lines((0.0, 0.0), (1e-6, 1.0)).lagged(s, 1e-3)
        right = of(even(1e-3, 2e-5, 1e-6), {"out": out})
        self.check("tinywave: sin 0V 0.001", right, too_many_rows=of(even(1e-3, 4e-8), {"out": out}), too_slow=slower(right, 1.1))

    def test_printstep(self):
        right = self.turned("1.2u", 2e-9)
        self.check("printstep: comparison step 2n 0.0001", right, steps_jump_over_the_chatter=self.turned("1.2u", 2e-9, 1.345), too_slow=slower(right, 1.014))

    def test_rc_switch(self):
        curves = {"s": lambda s: 2.5 - 2.5 * math.cos(math.tau * s / 10e-6), "i(v1)": lambda s: -2e-4 * (1 + math.sin(math.tau * s / 10e-6))}
        self.against(of(even(20e-6, 10e-9), curves))
        right = of(even(20e-6, 100e-9), curves)
        self.check("rc_switch: 100pF 10ns 0.001", right, charge_lost=edit(right, "i(v1)", lambda s, v: 1.15 * v),
                   false_peak=edit(right, "s", lambda s, v: 5.2 if 5e-6 < s < 5.2e-6 else v),
                   voltage_low=edit(right, "s", lambda s, v: 0.9 * v))

    def test_buck(self):
        curves = {
            "o": lambda s: 2.0 * (1 - math.exp(-s / 15e-6)),
            "i(v1)": lambda s: -0.25 * (1 - 0.3 * math.cos(math.tau * s / 10e-6)),
        }
        self.against(of(even(60e-6, 20e-9), curves))
        right = of(even(60e-6, 100e-9), curves)
        self.check("buck: R=8.39ohm d=0.551u 0.001", right, charge_lost=edit(right, "i(v1)", lambda s, v: 0.85 * v),
                   false_peak=edit(right, "o", lambda s, v: 2.5 if 10e-6 < s < 10.2e-6 else v),
                   output_off=edit(right, "o", lambda s, v: 0.95 * v))

    def test_dickson_tank(self):
        curves = {
            "out": lambda s: 20.0 - 15.0 * math.exp(-s / 1e-6),
            "i(vdd)": lambda s: -2e-4 * math.exp(-s / 1.5e-6),
            "i(v1)": lambda s: 5e-5 * math.exp(-s / 1.5e-6),
            "i(v2)": lambda s: 8e-5 * math.exp(-s / 1.5e-6),
        }
        self.against(of(even(4e-6, 1e-9), curves))
        right = of(even(4e-6, 1e-9), curves)
        self.check("dickson_tank: 73.2uH 0.001", right, supply_charge_off=edit(right, "i(vdd)", lambda s, v: 1.03 * v),
                   clock_charge_off=edit(right, "i(v1)", lambda s, v: 0.97 * v),
                   peak_off=edit(right, "out", lambda s, v: 1.03 * v))

    def test_dcm_buck(self):
        stop, period = 167.216e-6, 8.3608e-6
        def vx(s):
            ph = (s % period) / period
            return 11.98 if ph < 0.6 else (-0.7 if ph < 0.85 else 8.1)
        def il(s):
            ph = (s % period) / period
            return 0.8 * ph if ph < 0.6 else (0.48 * (0.85 - ph) / 0.25 if ph < 0.85 else 0.0)
        curves = {"x": vx, "o": lambda s: 8.1 * (1 - 0.5 * math.exp(-s / 30e-6)), "i(vi)": lambda s: -0.25 if (s % period) / period < 0.6 else 0.0, "i(l1)": il}
        self.against(of(even(stop, 20e-9), curves))
        right = of(even(stop, 160e-9), curves)
        self.check("dcm_buck: 12V roff=41.9k 0.001", right,
                   false_voltage_peak=edit(right, "x", lambda s, v: 16.99 if s > 140e-6 and v == 8.1 else v),
                   coil_reverses=edit(right, "i(l1)", lambda s, v: -0.05 if s > 140e-6 and v == 0.0 else v),
                   charge_lost=edit(right, "i(vi)", lambda s, v: 0.95 * v),
                   output_off=edit(right, "o", lambda s, v: v + 0.5 if s > 150e-6 else v))

    def test_pulsed_tank(self):
        w, tau = math.tau * 1e6, 50 / (math.pi * 1e6)
        # After the pulse, from two of its rates: 10 mA into 100 ohm up to 0.1 us + 10 ns / 2, and back 0.51 us later.
        def ring(s, f=1.0):
            def one(s): return math.exp(-s / tau) * math.sin(w * f * s) if s > 0 else 0.0
            return one(s - 0.105e-6) - one(s - 0.615e-6)
        right = of(even(40e-6, 20e-9), {"a": ring})
        self.check("pulsed_tank: Q=50 0.001", right, slow=edit(right, "a", lambda s, v: ring(s, 0.998)),
                   too_high=edit(right, "a", lambda s, v: 1.05 * v), zero=edit(right, "a", lambda s, v: 0.0))

    def test_mains_bridge(self):
        def current(s):
            ph = s % 10e-3
            return (-1) ** (int(s / 10e-3)) * 2.6 * math.sin(math.pi * (ph - 3e-3) / 1.5e-3) if 3e-3 < ph < 4.5e-3 else 0.0
        curves = {"p": lambda s: 313.0 * (1 - math.exp(-s / 4e-3)), "i(v1)": current}
        self.against(of(even(60e-3, 2e-6), curves))
        right = of(even(60e-3, 20e-6), curves)
        self.check("mains_bridge: 325V 0.001", right,
                   rings_on=edit(right, "i(v1)", lambda s, v: v + 0.2 * (-1) ** round(s / 20e-6)),
                   crest_off=edit(right, "i(v1)", lambda s, v: 1.1 * v if abs(v) > 2.5 else v),
                   output_off=edit(right, "p", lambda s, v: 1.03 * v))


class Families(unittest.TestCase):
    """What all families have in common."""

    def test_every_judge_is_tested(self):
        self.assertEqual({name[5:] for name in dir(Judges) if name.startswith("test_")}, set(families.FAMILIES))

    def test_expected_has_every_setting_and_no_other(self):
        for path in (None, families.HERE / "expected-fast.txt"):
            told = families.expected(path)
            self.assertEqual(list(told), list(settings()))
            self.assertLessEqual(max(map(len, told)), 44)
            self.assertLessEqual({outcome for outcome, _ in told.values()}, set(families.RANK))
            self.assertEqual([key for key, (outcome, why) in told.items() if (len(why) > 1) != (outcome in ("WRONG", "CRASH"))], [], "a reason for each WRONG")
        self.assertEqual(sum(len(list(f())) for f in families.FAMILIES.values()), len(settings()), "two settings have one name")

    def test_the_longest_step(self):
        for analysis, seconds in (("tran 1u 1m", 1e-6), ("tran 1m 10m uic", 0.2e-3), ("tran 1u 1m 0 3u", 3e-6)):
            self.assertAlmostEqual(families.longest_step(analysis), seconds, 12)

    def test_what_a_record_lacks(self):
        t = even(1e-3, 1e-5)
        self.assertIsNone(families.incomplete("tran 10u 1m", t))
        self.assertIsNone(families.incomplete("tran 10u 1m", t[:50] + t[49:]), "two rows at one time are allowed")
        self.assertIsNone(families.incomplete("tran 10u 1m uic", t[1:]))
        for what, rows in (("a hole", t[:50] + t[52:]), ("no end", t[:-1]), ("no start", t[1:]), ("goes back", t[:50] + [t[48]] + t[50:]), ("too long", t + [1.01e-3])):
            self.assertIsNotNone(families.incomplete("tran 10u 1m", rows), what)
        values = [0.0, 1.0, 2.0]
        self.assertIsNone(families.incomplete("dc V1 0 2 1", values))
        for rows in (values[:-1], [0.0, 1.1, 2.0], values[::-1]):
            self.assertIsNotNone(families.incomplete("dc V1 0 2 1", rows))
        self.assertIsNone(families.incomplete("op", [0.0]))

    def test_which_rows_are_points(self):
        """Sumac is asked a second time where the judge wants to know, and an engine that does
        not know the option is judged by all its rows."""
        for wants, knows, entries in ((False, True, 2), (True, True, 3), (True, False, 2)):
            case = families.Case("a", "", "tran 10u 1m", ["x"], 1e-3, None, solved=wants)
            asked = []

            def execute(command, folder, seconds):
                asked.append("--points-only" in command)
                if asked[-1] and not knows:
                    return 2, "usage"
                (folder / "out.raw").touch()
                return 0, ""

            result = lambda raw: ([0.0, 1.0], {"x": [0.0, 1.0]}) if asked[-1] else ([0.0, 0.5, 1.0], {"x": [0.0, 7.0, 1.0]})
            with tempfile.TemporaryDirectory() as folder, mock.patch.multiple(families, execute=execute, result=result):
                record = families.sumac("sumac", case, Path(folder), 1)
            self.assertEqual((asked, len(record), len(record[0])), ([False, True][:1 + wants], entries, 3))
            self.assertEqual(record[2:], ({0.0, 1.0},)[:entries - 2])

    def test_the_four_outcomes(self):
        case = families.Case("a", "", "tran 10u 1m", ["x"], 1e-3, lambda t, d: (d["x"][-1] == 1.0, "said"))
        t = even(1e-3, 1e-5)

        def outcome(rows, x):
            return families.judge(case, lambda: (rows, {"x": x}))[0]
        self.assertEqual(outcome(t, [1.0] * len(t)), "right")
        self.assertEqual(outcome(t, [0.0] * len(t)), "WRONG")
        self.assertEqual(outcome(t, [math.nan] + [1.0] * (len(t) - 1)), "WRONG")
        self.assertEqual(outcome(t[:-1], [1.0] * (len(t) - 1)), "WRONG")
        case.judge = lambda t, d: (1 / 0, "")
        self.assertEqual(outcome(t, [1.0] * len(t)), "WRONG")
        for honest, verdict in ((True, "stop"), (False, "CRASH")):
            self.assertEqual(families.judge(case, mock.Mock(side_effect=families.Stopped("why", honest))), (verdict, "why"))

    def python(self, *arguments, **variables):
        """What a Python says that is started in the folder of families.py."""
        env = {k: v for k, v in os.environ.items() if not k.startswith("SUMAC_")}
        env["PYTHON_COLORS"] = "0"  # FORCE_COLOR would color what it says.
        return subprocess.run([sys.executable, "-B", *arguments], cwd=families.HERE, env=dict(env, **variables),
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, encoding="utf-8")

    def test_without_a_program_it_says_what_it_wants(self):
        done = self.python("families.py")
        self.assertEqual(done.returncode, 2, done.stderr)
        self.assertIn("usage: families.py ", done.stderr)
        self.assertIn("name a program, as in --check target/release/sumac", done.stderr)

    def test_paths_that_are_given_from_here(self):
        # Every run has a folder of its own. From there they led nowhere, and right circuits were called worse.
        where = "import families; print(families.simulators.PDK, families.NGSPICE, families.KIT, sep='\\n')"
        found = self.python("-c", where, SUMAC_REFEREE_ROOT="some/where").stdout
        self.assertEqual(found.count(f"{families.HERE}/some/where/"), 3, found)
        named = self.python("-c", where, SUMAC_NGSPICE="ngspice", SUMAC_SKY130="kit.lib").stdout.splitlines()
        self.assertEqual(named[1:], [f"{families.HERE}/ngspice", f"{families.HERE}/kit.lib"])

    def test_tools(self):
        self.assertEqual(families.crossings([0, 1, 2, 3], [0, 2, 0, 2], 1.0), [0.5, 2.5])
        self.assertEqual(families.falls([0, 1, 2, 3], [0, 2, 0, 2], 1.0), [1.5])
        self.assertAlmostEqual(families.trapezoid([0, 1, 1, 2], [0, 1, 3, 3]), 3.5)
        self.assertAlmostEqual(families.trapezoid([0, 1, 1, 2], [0, 1, 3, 3], 0.5, 1.5), 0.375 + 1.5)
        self.assertEqual(families.spread([1, 5, 2, 2, 0], 1), [[1, 1, 2, 0, 0], [5, 5, 5, 2, 2]])
        dip = lambda s: 3 * (s - 2.3) ** 2 - 1
        t = [0.0, 1.0, 2.0, 2.0, 4.0, 5.0]
        self.assertAlmostEqual(families.trough(t, [dip(s) for s in t], 0.0), -1.0)
        self.assertEqual(families.trough([0, 1, 2, 3], [0, 5, 4, 2], 0), 2, "there is no trough")
        self.assertEqual(families.trough([0, 1, 2, 3], [0, 2, 2, 2], 0), 2)
        self.assertAlmostEqual(families.simpson(math.sin, 0.0, math.pi, 200), 2.0, 8)
        self.assertAlmostEqual(families.root(lambda x: x * x - 2, 0.0, 2.0), math.sqrt(2), 14)
        y = 1.0
        for k in range(100):
            y = families.rk4(lambda t, y: -y, 0.0, y, 0.01)
        self.assertAlmostEqual(y, math.exp(-1), 9)


if __name__ == "__main__":
    unittest.main()
