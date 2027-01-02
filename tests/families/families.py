#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Families of circuits that a simulator must get right, or refuse with a message.

    families.py [--family LIST] [--preset PRESET] [--expected FILE] [--ngspice] [--out FILE.json] [--table FILE] [NAME=EXE ...]
    families.py [--preset PRESET] [--expected FILE] --check EXE

Every circuit of a family is run at several tolerances by every program named,
and by ngspice 47, at the same reltol and its default options otherwise, with
--ngspice.  Each run is judged:

    right   within the family's limits of the truth
    WRONG   exit code 0 and a result that is not
    stop    no result, and a message
    CRASH   no result and no message, no end within --timeout seconds (or the
            seconds that a family sets), or a result of more than 50 MB

A record that ends early, goes back in time or has a gap longer than the longest step is
WRONG in every family.
The truth is a closed form where there is one, or the circuit's own equation
integrated here.  For the rest (switches that do not oscillate, SKY130
transistors) it is ngspice with tight tolerances.  What each judge looks at, what it
allows and why is said at its family; tests/referee/test_families.py gives every
judge records that are right and records that are not.
--check compares EXE with the table of expected outcomes, expected.txt, and
fails if one is worse.  --table writes such a table: Sumac first, then ngspice, and
where Sumac is WRONG the reason that expected.txt gives, or a ? if it has none yet.
A row that the table expects as WRONG or stop for Sumac is a defect that is
known and not yet fixed.  In race the rings have no answer and in contradiction
no circuit has one: there a stop is right.
The families from through on judge currents and charges as strictly as
voltages: 20 times reltol, of the peak or of the charge moved, without a floor,
where the family does not say otherwise.
The families from observed on are circuits with which rules for the engine were
attacked; each holds the settings in which some program failed, and a few besides.

Families:
    idiode   junction diodes with a small emission coefficient (n = 0.1, 0.01 and
             0.001, "ideal diodes") that clamp a node to a 5, 48 or 400 V rail
    bclamp   the same with a behavioural source, 25, 2 and 0.2 mV per e-fold
    steep    both down to 1 uV per e-fold, at two tolerances
    dcclamp  all these clamps at the operating point
    dcsweep  the same, with the current swept up and down and the rail swept
    switch   ten relaxation oscillators and five other uses of a switch
    jump     behavioural step functions at nodes without capacitance
    event    converters, converters of data and logic: what jumps causes other jumps
    relax    a comparator with positive feedback at 41 tolerances
    current  the current of the rail's source behind a clamping diode
    zener    diodes in breakdown as clamps
    scale    clamps from 1 V to 10 kV and from 25 mV to 1 uV per e-fold
    flyback  a coil switched off into a diode and a rail
    bridge   rectifier bridges with inductive and capacitive loads
    thyristor  a switch that holds itself closed while current flows
    halfbridge  two switches with dead time, diodes across them, a coil
    hyst     comparators with hysteresis from tanh and table()
    instant  sources that jump at the same instant, or nearly
    chatter  a switch with less and less hysteresis, down to none
    ophyst   operating points inside a hysteresis band
    sky      SKY130 transistors with ideal switches, diodes and comparators
    sliver   corners of sources 1 to 1000 rounding steps of the time apart
    through  a clamp at a node through which up to 10 A pass, when its current ends
    held     capacitors straight across sources: the currents of the sources
    ammeter  source currents that no charge and no other source's current shows
    tristate a node with three resting states: a jump ends at the first on its way
    race     two bare nodes that flip each other at one instant
    coils    two coils in series that a switch opens
    caploop  capacitors in a loop with a source that jumps, judged by charge
    uicfight starts with uic that contradict the sources
    pump     a charge pump, judged by the charge its sources deliver
    hbuck    a buck converter with an ideal comparator, by period and ripple
    relay    a relay whose coil is a coil
    clampenergy  a flyback into a clamp, by the charge the clamp's rail takes
    floor    events closer together than the resolution of time, and just above
    skylatch a latch of SKY130 inverters released from near balance
    tgate    a SKY130 transmission gate between two sources that jump
    unseen   a current pulse of a source that no voltage shows
    wavestart  the first rows after a sine starts, where nothing stores charge
    observed a clamp that lets go beside a meter, a leak or a load
    offset   a clamp and its bias in one equation
    stale    a zener diode that a sine takes in and out of breakdown
    creep    a clamp at the end of its current: a run that must end
    kinkstart  the first steps after a corner, across a diode's kink
    tunnel   a peak of current between two rows
    contradiction  circuits without any state: only a stop is right
    edges    the charge of one edge of a clock
    pwlsine  the charge of a sine given as a table
    methods  caploop, pump and edges with method=gear and method=trbdf2
    pump5    the charge pump with real edges, down to a tolerance of 1e-5
    varactor the current of a junction capacitance across a source
    capjump  a capacitance that doubles at one voltage
    twosrc   two sources that change at one instant, and the charge of each
    cancel   an ammeter in which two currents cancel
    growth   a difference far below the tolerance that grows into a decision
    icstart  the charge that a source brings in the first instant
    coilstop a coil whose small current is cut off
    ringphase  a ring that a second step finds in its phase
    bridgeonset  a rectifier bridge that begins to conduct into a capacitor
    fluxwindow  floor with a coil: volt-seconds between two events
    graze    a switch at the crest of a sine
    struck   a fast tank that an edge strikes after a long rest
    late     a slow control that lets a fast node go
    tinywave sources whose wave has no size: what they cost
    printstep  the oscillator of sky in other print steps
    buckstep   hbuck in other print steps and with other ends
    rc_switch  a pulsed source behind a switch into an RC load, by whole-run charge and max v(s)
    buck       a pulsed-input switched buck with diode recovery, by whole-run charge and max v(o)
    dickson_tank  a four-stage Dickson pump beside a high-Q tank, by source charges and max v(out)
    dcm_buck   a discontinuous buck without switching-node capacitance, by max v(x) and supply charge
    pulsed_tank  a tank that a pulse of current strikes, where no source holds a node
    mains_bridge  a rectifier bridge on a floating sine source with a line inductance

SUMAC_REFEREE_ROOT is the directory that holds install/ngspice, as for
tests/referee; SUMAC_FAMILIES_WORK is where files go.
"""
import argparse
import cmath
import contextlib
import hashlib
import itertools
import json
import math
import os
import subprocess
import sys
import tempfile
from bisect import bisect_left, bisect_right
from collections import deque
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "referee"))
import rawfile  # noqa: E402
import simulators  # noqa: E402

NGSPICE = Path(os.environ.get("SUMAC_NGSPICE") or simulators.NGSPICE["std"]).absolute()
KIT = Path(os.environ.get("SUMAC_SKY130") or simulators.library("ng")).absolute()
WORK = Path(os.environ.get("SUMAC_FAMILIES_WORK", Path(tempfile.gettempdir()) / "sumac-families"))
VT = 8.617333262e-5 * 300.15
TIGHT = "reltol=1e-6 abstol=1e-13 vntol=1e-7 chgtol=1e-16 trtol=1"
RESOLUTION = 4096 * sys.float_info.epsilon  # two times closer than this part of the time are one instant (docs/architecture.md)
RELTOLS = (1e-2, 1e-3, 1e-4, 1e-5)
RAILS = (5.0, 48.0, 400.0)
RANK = {"right": 0, "stop": 1, "WRONG": 2, "CRASH": 3}


class Lacks(Exception):
    """This machine does not have what a family needs."""


class Case:
    """One circuit at one tolerance.  `judge` gets the axis and the signals and
    returns whether they are right, and a remark.  `saves` are nodes, or
    currents written as i(v1).  `ng_body` is the circuit for ngspice where it
    needs other words for the same thing; `kit`: the circuit uses SKY130.
    `seconds`: how long a run may take, where that is less than --timeout.
    `solved`: the judge takes one argument more, the times at which the circuit was
    solved.  Sumac writes more rows than those.  Where a line from one to the next would
    miss some of the charge that a source has delivered, a row between them holds it, and
    the current in such a row is no value of that moment (docs/architecture.md, "Rows")."""

    def __init__(self, name, body, analysis, saves, reltol, judge, ng_body=None, kit=False, seconds=math.inf, solved=False):
        self.name, self.body, self.analysis = name, body, analysis
        self.saves, self.reltol, self.judge = saves, reltol, judge
        self.ng_body, self.kit, self.seconds, self.solved = ng_body or body, kit, seconds, solved


def root(f, lo, hi):
    """Where a rising function crosses zero."""
    for _ in range(200):
        middle = 0.5 * (lo + hi)
        if middle == lo or middle == hi:
            break
        lo, hi = (lo, middle) if f(middle) > 0 else (middle, hi)
    return 0.5 * (lo + hi)


# Records --------------------------------------------------------------------

UNITS = {"f": "e-15", "p": "e-12", "n": "e-9", "u": "e-6", "m": "e-3", "k": "e3"}


def number(text):
    """12.5u as a number."""
    return float(text[:-1] + UNITS[text[-1]]) if text[-1] in UNITS else float(text)


def longest_step(analysis):
    """The longest step that `tran STEP STOP [START [LONGEST]]` allows, as SPICE has it."""
    numbers = [number(w) for w in analysis.split()[1:] if w != "uic"]
    return numbers[3] if len(numbers) > 3 else min(numbers[0], numbers[1] / 50)


def incomplete(analysis, axis):
    """What a record lacks of what its analysis asks for, or None.  A sweep has the
    values that were asked for; a run begins at 0 (with uic it may begin at its first
    step, as in ngspice), ends at its end, never goes back, and has a row at least every
    longest step: a reader sees nothing of what happens in a hole.  Two rows at one time
    are allowed, as a jump takes no time."""
    if analysis == "op":
        return None
    kind, *words = analysis.split()
    if kind == "dc":
        start, stop, step = map(number, words[1:4])
        want = [start + k * step for k in range(round((stop - start) / step) + 1)]
        near = 1e-9 * max(abs(start), abs(stop))
        good = len(axis) == len(want) and all(abs(a - b) <= near for a, b in zip(axis, want))
        return None if good else f"{len(axis)} values from {axis[0]:g} to {axis[-1]:g} instead of the {len(want)} from {start:g} to {stop:g}"
    stop, longest = number(words[1]), longest_step(analysis)
    if not 0 <= axis[0] <= (longest if "uic" in words else 1e-9 * stop) or abs(axis[-1] / stop - 1) > 1e-6:
        return f"the record goes from {axis[0]:g} s to {axis[-1]:g} s, the run to {stop:g} s"
    wide, back, at = 0.0, 0.0, 0.0
    for a, b in zip(axis, axis[1:]):
        if b - a > wide:
            wide, at = b - a, a
        back = min(back, b - a)
    if back < 0:
        return f"time goes back by {-back:g} s"
    if wide > 1.01 * longest:
        return f"nothing between {at:g} s and {at + wide:g} s, where a step may last {longest:g} s"
    return None


# Clamps ---------------------------------------------------------------------

def diode(n):
    return f"D1 x r DI\n.model DI D(is=1e-9 n={n:g})\n", n * VT


def behavioural(volts):
    return f"B1 x r I = 1e-9*(exp(min((v(x)-v(r))/{volts:g}, 60)) - 1)\n", volts


def ramped(s, leak=0.0):
    """The voltage on 1 nF with 100 megohm across it that has rested with a current of
    `leak` and gets one that grows by 1 A/s on top from time 0 on."""
    return 1e8 * (leak + s + 0.1 * math.expm1(-s / 0.1))


def ramp_into(clamp, volts, rail, label, reltols):
    """A ramp of current charges 1 nF until the clamp carries it.  Until then the
    node follows the charge, i^2 / 2C, from the 0.1 V at which the 1 nA that the clamp
    leaks holds it, and then the clamp's own curve, give or take an e-fold where one
    passes into the other.  Judged: every row, within 1 % of the
    rail on the way up and within 0.3 V on the clamp, on either side, and the end within
    0.05 V.  What the ramp adds on the clamp is a few e-folds and not judged; the
    current is, in the family `current`."""
    end = 2 * math.sqrt(2 * 1e-9 * rail)

    def top(i):
        return rail + volts * math.log(1 + max(i, 0.0) / 1e-9)

    def judge(t, d):
        rise, hold = 0.0, 0.0
        for s, v in zip(t, d["x"]):
            free, held = ramped(s, 1e-9), top(s - rail / 1e8)
            if free < held:
                rise = max(rise, abs(v - free) / rail)
            else:
                hold = max(hold, abs(v - held))
        last = d["x"][-1] - top(end - rail / 1e8)
        return rise < 0.01 and hold < 0.3 and abs(last) < 0.05, f"off by {rise:.2g} of the rail before the clamp, {hold:.2g} V on it, {last:+.2g} V at the end"

    body = f"I1 0 x pwl(0 0 {end!r} {end!r})\nC1 x 0 1n\nR1 x 0 100meg\n{clamp}Vr r 0 {rail:g}\n"
    for r in reltols:
        yield Case(f"{label} {rail:g}V {r:g}", body, f"tran {end / 200!r} {end!r}", ["x"], r, judge)


def idiode():
    for rail in RAILS:
        for n in (0.1, 0.01, 0.001):
            yield from ramp_into(*diode(n), rail, f"n={n:g}", RELTOLS)


def bclamp():
    for rail in RAILS:
        for volts in (25e-3, 2e-3, 0.2e-3):
            yield from ramp_into(*behavioural(volts), rail, f"{volts * 1e3:g}mV", RELTOLS)


STEEP = (25e-3, 2.5e-3, 250e-6, 25e-6, 2.5e-6, 1e-6)


def steep():
    for rail in RAILS:
        for volts in STEEP:
            yield from ramp_into(*diode(volts / VT), rail, f"diode {volts * 1e6:g}uV", (1e-3, 1e-5))
            yield from ramp_into(*behavioural(volts), rail, f"source {volts * 1e6:g}uV", (1e-3, 1e-5))


def clamps():
    for volts in (0.1 * VT, 0.01 * VT, 0.001 * VT, 1e-6):
        yield f"diode {volts * 1e6:.4g}uV", diode(volts / VT), 1e-12
    for volts in (25e-3, 2e-3, 0.2e-3, 1e-6):
        yield f"source {volts * 1e6:g}uV", behavioural(volts), 0.0


def clamped(amps, rail, volts, gmin):
    def leaves(v):
        return v * 1e-8 + 1e-9 * math.expm1(min((v - rail) / volts, 60.0)) + (v - rail) * gmin - amps
    return root(leaves, min(-1.0, amps * 1e8) - rail, rail + 70 * volts)


def dcclamp():
    """The same clamps at the operating point, with 0 or 1 mA into the node and 100
    megohm from it to ground.  The equation at the node is solved here.  The node may be
    off by a thousandth of an e-fold and 1e-4 of itself, or 20 reltol where that is less."""
    for rail in RAILS:
        for label, (clamp, volts), gmin in clamps():
            for amps in (0.0, 1e-3):
                exact = clamped(amps, rail, volts, gmin)

                def judge(_, d, reltol, exact=exact, volts=volts):
                    x = d["x"][-1]
                    return abs(x - exact) < 1e-3 * volts + min(20 * reltol, 1e-4) * abs(exact) + 1e-6, f"{x:.9g} V, exact {exact:.9g}"
                body = f"I1 0 x {amps:g}\nR1 x 0 100meg\n{clamp}Vr r 0 {rail:g}\n"
                for r in (1e-3, 1e-6):
                    yield Case(f"{label} {rail:g}V {amps:g}A {r:g}", body, "op", ["x"], r, with_reltol(judge, r))


def dcsweep():
    """The clamps of dcclamp with the current swept up to 1 mA and down again, and with
    the rail swept: the limits of dcclamp at every one of the 21 values."""
    for rail in RAILS:
        for label, (clamp, volts), gmin in clamps():
            what = {"up": ("I1 0 1m 50u", lambda s, rail=rail: (s, rail)), "down": ("I1 1m 0 -50u", lambda s, rail=rail: (s, rail)),
                    "rail": (f"Vr 0 {rail:g} {rail / 20:g}", lambda s: (1e-3, s))}
            for name, (sweep, at) in what.items():
                def judge(axis, d, at=at, volts=volts, gmin=gmin):
                    worst = 0.0
                    for s, x in zip(axis, d["x"]):
                        exact = clamped(*at(s), volts, gmin)
                        worst = max(worst, abs(x - exact) / (1e-3 * volts + 1e-4 * abs(exact) + 1e-6))
                    return worst < 1, f"{len(axis)} points, worst {worst:.2g} limits"
                body = f"I1 0 x 1m\nR1 x 0 100meg\n{clamp}Vr r 0 {rail:g}\n"
                yield Case(f"{label} {rail:g}V {name}", body, f"dc {sweep}", ["x"], 1e-3, judge)


# Things that jump -----------------------------------------------------------

def crossings(t, y, level):
    """Times at which a curve rises through a level."""
    out = []
    for k in range(1, len(t)):
        if y[k - 1] < level <= y[k]:
            out.append(t[k - 1] + (t[k] - t[k - 1]) * (level - y[k - 1]) / (y[k] - y[k - 1]))
    return out


def spread(values, reach):
    """The lowest and the highest of the values up to `reach` places away from each."""
    out = []
    for sign in (1, -1):
        line, best = deque(), []
        for k in range(len(values) + reach):
            if k < len(values):
                while line and line[-1][0] >= sign * values[k]:
                    line.pop()
                line.append((sign * values[k], k))
            if line[0][1] < k - 2 * reach:
                line.popleft()
            if k >= reach:
                best.append(sign * line[0][0])
        out.append(best)
    return out


def oscillates(signal, level, first, period, wave, allowed, slack, volts):
    """A judge of an oscillation that rises through `level` at `first` and then once in
    every `period`.  wave(s): the signal s seconds after a rise, and also up to
    `first` before the first one, with s below 0.  The mean period may be off by
    `allowed`, one period by twice that, and the first rise by as much; the last one
    must be less than a period from the end.  Every row must lie on the wave within
    `volts`, where it may be early or late by `slack` seconds."""
    n = 2000
    reach = max(1, math.ceil(slack / period * n))
    ring = [wave(period * (k % n) / n) for k in range(-reach, n + reach)]
    low, high = (part[reach:-reach] for part in spread(ring, reach))

    def judge(t, d):
        y = d[signal]
        ups = crossings(t, y, level)
        if len(ups) < 3:
            return False, f"{len(ups)} periods"
        off = (ups[-1] - ups[1]) / (len(ups) - 2) / period - 1
        single = max(abs((b - a) / period - 1) for a, b in zip(ups, ups[1:]))
        late = abs(ups[0] - first) / period
        left = (t[-1] - ups[-1]) / period
        rows, k = 0.0, 0
        for s, v in zip(t, y):
            while k + 1 < len(ups) and ups[k + 1] <= s:
                k += 1
            if s < ups[0]:
                a, b = sorted(wave(max(s - ups[0] + side, -ups[0])) if s + side < ups[0] else level for side in (-slack, slack))
            else:
                at = min(int((s - ups[k]) / period * n), n - 1)
                a, b = low[at], high[at]
            rows = max(rows, a - v, v - b)
        good = abs(off) < allowed and single < 2 * allowed and late < 2 * allowed and left < 1 + 2 * allowed and rows < volts
        return good, f"period off by {off:+.2e}, one by {single:.2e}, the first rise by {late:.2e} periods, a row by {rows:.2e} V, {len(t)} points"
    return judge


def neon(name, vs=100.0, on=70.0, off=50.0, load=1e3, ron=1.0, node=True, extra="", step="10u", stop="6m", r1=1e6, c1=1e-9):
    """A switch that discharges a capacitor.  Up from `off` to `on` the capacitor's
    voltage goes towards the source's, down towards what the closed switch leaves."""
    r = ron + load if node else ron
    rest, tau, level = vs * r / (r1 + r), c1 * r1 * r / (r1 + r), 0.5 * (on + off)
    top, fall = r1 * c1 * math.log((vs - level) / (vs - on)), tau * math.log((on - rest) / (off - rest))
    period = r1 * c1 * math.log((vs - off) / (vs - on)) + fall

    def wave(s):
        if s < top:
            return vs - (vs - level) * math.exp(-s / (r1 * c1))
        if s < top + fall:
            return rest + (on - rest) * math.exp(-(s - top) / tau)
        return vs - (vs - off) * math.exp(-(s - top - fall) / (r1 * c1))
    low = "y" if node else "0"
    body = f"V1 s 0 {vs:g}\nR1 s x {r1:g}\nC1 x 0 {c1:g}\nS1 x {low} x 0 neon\n"
    body += (f"R2 y 0 {load:g}\n" if node else "") + extra
    body += f".model neon sw(vt={level:g} vh={(on - off) / 2:g} ron={ron:g} roff=1e12)\n.ic v(x)=0\n"
    return name, body, f"tran {step} {stop} uic", ["x"], ("x", level, r1 * c1 * math.log(vs / (vs - level)), period, wave)


OSCILLATORS = [
    neon("100V node"),
    neon("100V to ground", ron=1000.0, node=False),
    neon("100V 1pF", extra="Cy y 0 1p\n"),
    neon("100V 1nF", extra="Cy y 0 1n\n"),
    neon("5V", vs=5.0, on=3.5, off=2.5),
    neon("1.8V", vs=1.8, on=1.2, off=0.6),
    neon("12V", vs=12.0, on=8.0, off=4.0, load=100.0),
    neon("100V step 1u", step="1u"),
    neon("100V step 100u", step="100u"),
    neon("48V", vs=48.0, on=30.0, off=10.0, r1=1e4, c1=1e-7, stop="20m", step="20u"),
]

COMPARATOR = "Vdd vdd 0 1.8\nVin in 0 sin(0.9 0.8 1k)\nRp vdd out 10k\nS1 out 0 in 0 cmp\n" \
             ".model cmp sw(vt=0.9 vh=0.05 ron=10 roff=1e9)\n"
SWITCHES = [
    ("comparator", COMPARATOR, "tran 20u 5m", ["out"]),
    ("comparator 1pF", COMPARATOR + "Co out 0 1p\n", "tran 20u 5m", ["out"]),
    ("bang-bang", "V1 s 0 10\nE1 c 0 ref t 100\nVref ref 0 5\nS1 s h c 0 bang\nR1 h t 1k\nC1 t 0 1u\nR2 t 0 2k\n"
     ".model bang sw(vt=0 vh=5 ron=1 roff=1e9)\n.ic v(t)=0\n", "tran 50u 20m uic", ["t"]),
    ("sample and hold", "Vin in 0 sin(0 1 500)\nVramp r 0 pulse(0 1 0 0.99m 0.01m 0 1m)\nS1 in m r 0 samp\nR1 m h 100\n"
     "C1 h 0 10n\n.model samp sw(vt=0.5 vh=0.01 ron=1 roff=1e12)\n", "tran 10u 10m", ["h"]),
    ("relay", "V1 s 0 12\nVs s a 0\nR1 a x 10k\nC1 x 0 100n\nW1 x y Vs relay\nR2 y 0 100\n"
     ".model relay csw(it=0.4m ih=0.2m ron=1 roff=1e9)\n.ic v(x)=0\n", "tran 20u 10m uic", ["x"]),
]

def triangular(s, top=3.75, tau=1e-4, supply=5.0):
    """An RC behind an output of 0 V or `supply` that turns when the capacitor is at `top`
    and at `supply` - `top`; s seconds after it has risen through the middle."""
    rise, half = tau * math.log(0.5 * supply / (supply - top)), tau * math.log(top / (supply - top))
    if s < rise:
        return supply - 0.5 * supply * math.exp(-s / tau)
    if s < rise + half:
        return top * math.exp(-(s - rise) / tau)
    return supply - top * math.exp(-(s - rise - half) / tau)


HYSTERESIS = "B1 y 0 V = v(p) > v(n) ? 5 : 0\nR1 y p 10k\nR2 p r 10k\nVr r 0 2.5\nR3 y n 100k\nC3 n 0 1n\n.ic v(n)=0\n"


def above(t):
    """Whether a sine of 1 kHz is above 0.3, and for how long it has been so."""
    up = math.asin(0.3) / math.tau
    phase = (t * 1e3 - up) % 1.0
    high = 0.5 - 2 * up
    return phase < high, (phase if phase < high else phase - high) * 1e-3


def filtered(t):
    """A low-pass of 1 us behind a comparator that has just switched to 0 or 5 V."""
    high, since = above(t)
    if t * 1e3 < 0.04:
        return 0.0
    gone = math.exp(-since / 1e-6)
    return 5 * (1 - gone) if high else 5 * gone


JUMPS = [
    ("ramp", "V1 x 0 pwl(0 0 1m 1)\nB1 y 0 V = v(x) > 0.5 ? 1 : 0\nR1 y z 1k\nR2 z 0 1k\n", "tran 10u 1m", ["z"],
     lambda t: 0.5 if t > 0.5e-3 else 0.0),
    ("sine", "V1 x 0 sin(0 1 1k)\nB1 y 0 V = 5*u(v(x) - 0.3)\nR1 y z 1k\nR2 z 0 1k\n", "tran 10u 3m", ["z"],
     lambda t: 2.5 if above(t)[0] else 0.0),
    ("sine RC", "V1 x 0 sin(0 1 1k)\nB1 y 0 V = v(x) > 0.3 ? 5 : 0\nR1 y z 1k\nC2 z 0 1n\n", "tran 10u 3m", ["z"], filtered),
    # Turns at 1.25 and 3.75 V on the way to 0 and 5 V.
    ("hysteresis", HYSTERESIS, "tran 2u 2m uic", ["n"], ("n", 2.5, 1e-4 * math.log(2.0), 2e-4 * math.log(3.0), triangular)),
]


def between(ts, ys, t):
    k = min(max(bisect_right(ts, t), 1), len(ts) - 1)
    a, b = ts[k - 1], ts[k]
    return ys[k] if b <= a else ys[k - 1] + (ys[k] - ys[k - 1]) * (t - a) / (b - a)


def distances(t, y, exact, end, slack):
    """How far a curve is from a function of time, in parts of the function's range:
    (in the mean over the time, at the worst row).  The mean sees a level or a time that
    is wrong and forgives a single row; the worst row sees that.  A row may be early or
    late by `slack` seconds: it counts how far it is from all that the function takes on
    within that time, as a jump may be seen a step late."""
    at = [end * k / 20000 for k in range(20001)]
    want = [exact(s) for s in at]
    size = max(want) - min(want)
    low, high = spread(want, int(slack / end * 20000) + 1)
    worst = 0.0
    for s, v in zip(t, y):
        k = min(int(s / end * 20000), 20000)
        worst = max(worst, low[k] - v, v - high[k])
    return sum(abs(between(t, y, s) - w) for s, w in zip(at, want)) / len(at) / size, worst / size


def follows(exact, signal, analysis, allowed):
    """A judge of a curve that is known at every time, or nearly."""
    def judge(t, d):
        mean, row = distances(t, d[signal], exact, number(analysis.split()[2]), longest_step(analysis))
        return mean < allowed and row < 2 * allowed, f"mean distance {mean:.1e}, worst row {row:.1e}, {len(t)} points"
    return judge


def like_ngspice(body, analysis, signal, allowed):
    def judge(t, d):
        # A largest step far below the usual one, so that it finds every jump.
        step, stop, *rest = analysis.split()[1:]
        rt, rd = ngspice(body, f"tran {step} {stop} 0 {number(stop) / 20000!r} {' '.join(rest)}", [signal], TIGHT)
        return follows(lambda s: between(rt, rd[signal], s), signal, analysis, allowed)(t, d)
    return judge


def discontinuous(entries, reltols):
    for name, body, analysis, saves, *truth in entries:
        for r in reltols:
            # A turn may be late by a step at the loosest tolerance.
            allowed = 0.05 if r > 5e-3 else 0.02
            if not truth:
                judge = like_ngspice(body, analysis, saves[0], allowed)
            elif callable(truth[0]):
                judge = follows(truth[0], saves[0], analysis, allowed)
            else:
                signal, level, first, period, wave = truth[0]
                size = max(wave(period * k / 1000) for k in range(1000)) - min(wave(period * k / 1000) for k in range(1000))
                judge = oscillates(signal, level, first, period, wave, allowed, max(allowed * period, longest_step(analysis)), allowed * size)
            yield Case(f"{name} {r:g}", body, analysis, saves, r, judge)


def switch():
    yield from discontinuous(OSCILLATORS + SWITCHES, RELTOLS[:3])


def jump():
    yield from discontinuous(JUMPS, RELTOLS)


EVENTS = [
    ("buck", "Vin in 0 12\nVg g 0 pulse(0 5 0 10n 10n 4u 10u)\nS1 in sw g 0 sm\nD1 0 sw dd\n.model dd d(is=1e-12 rs=10m)\n"
     ".model sm sw(vt=2.5 vh=0.1 ron=10m roff=1e7)\nL1 sw o 22u\nC1 o 0 47u\nR1 o 0 2\n", "tran 0.2u 1m", ["o"]),
    ("chain", "V1 x 0 sin(0 1 1k)\nB1 a 0 V = v(x)>0.2 ? 1:0\nB2 b 0 V = v(a)>0.5 ? 2:0\nB3 c 0 V = u(v(b)-1)*3\n"
     "B4 d 0 V = v(c)>1 && v(a)>0.5 ? 4 : 1\nR1 d z 1k\nC1 z 0 20n\n", "tran 10u 3m", ["z"]),
    ("quantizer", "V1 x 0 sin(0 1 1k)\nB1 y 0 V = floor(v(x)*32)/32\nR1 y z 1k\nC1 z 0 5n\n", "tran 5u 2m", ["z"]),
    ("fine quantizer", "V1 x 0 sin(0 1 1k)\nB1 y 0 V = floor(v(x)*4096)/4096\nR1 y z 1k\nC1 z 0 5n\n", "tran 5u 2m", ["z"]),
    ("flip-flop", "V1 s 0 pulse(0 1 10u 1u 1u 5u 100u)\nV2 r 0 pulse(0 1 60u 1u 1u 5u 100u)\n"
     "B1 q 0 V = (v(s)>0.5) || ((v(r)<0.5) && (v(m)>0.5)) ? 1 : 0\nR1 q m 1k\nC1 m 0 10p\n", "tran 1u 300u", ["m"]),
    ("ideal diode", "V1 x 0 sin(0 5 1k)\nB1 x a I = v(x)>v(a) ? (v(x)-v(a))*10 : (v(x)-v(a))*1e-9\nR1 a 0 1k\nC1 a 0 1u\n",
     "tran 5u 2m", ["a"]),
    ("diode by cases", "V1 x 0 sin(0 5 1k)\nR0 x a 1k\nB1 a 0 I = v(a) > 0 ? 1e-9*(exp(v(a)/0.02585)-1) : 1e-12*v(a)\n"
     "R1 a z 1k\nC1 z 0 5n\n", "tran 5u 2m", ["a"]),
]


def event():
    yield from discontinuous(EVENTS, RELTOLS)


def relax():
    """A comparator of finite gain with positive feedback and 10 ns in its output, that
    charges and discharges 1 nF.  Its two equations, integrated by the fourth-order
    Runge-Kutta rule in steps of 0.6 ns, give a period of 220.457 us and a first rise
    of the output at 252.159 us; the output is at 4.86 and at 0.14 V, give or take 12 mV,
    after it has started at 5 V.  The period may be off by 1 %, and every row must be
    within 0.2 V of these levels.  A run that takes 5 times the usual number of
    points, about 5500, counts as wrong: something keeps the steps short."""
    period = 220.457e-6
    body = "Vr ref 0 2.5\nB1 c 0 V = 2.5 + 2.5*tanh(1e4*(v(p)-v(n)))\nRo c o 1k\nCo o 0 10p\nR1 o p 10k\nR2 p ref 10k\n" \
           "R3 o n 100k\nC3 n 0 1n\n.ic v(n)=0 v(o)=5 v(p)=3.75 v(c)=5\n"
    inner = oscillates("o", 2.5, 252.159e-6, period, lambda s: 4.86 if 0 <= s < period / 2 or s < -period / 2 else 0.14, 0.01, 0.01 * period, 0.2)

    def judge(t, d):
        good, remark = inner(t, d)
        return good and len(t) < 27500, remark
    for k in range(41):
        yield Case(f"{k:02} {10 ** (-7 + k / 10):.2e}", body, "tran 2u 2m uic", ["o"], 10 ** (-7 + k / 10), judge)


# Currents, inductors, bridges and half bridges -------------------------------
#
# The families from here on were added by an independent check of the engine.
# Every truth is a closed form or the circuit's own equation, integrated here
# with steps far below anything a simulator needs.

IS = 1e-9


def drop(i, volts):
    """Forward voltage of a diode with is = 1 nA at current i; `volts` per e-fold."""
    return volts * math.log(1 + max(i, 0.0) / IS)


def falls(t, y, level):
    """Times at which a curve falls through a level."""
    return crossings(t, [-v for v in y], -level)


def trough(t, y, after):
    """The lowest that a curve comes to later than `after`, between the rows: that of the
    parabola through its lowest row and the ones before and after it."""
    k = min((k for k in range(len(t)) if t[k] > after), key=lambda k: y[k])
    a, c = (next((j for j in way if t[j] != t[k]), None) for way in (range(k - 1, -1, -1), range(k + 1, len(t))))
    if a is None or c is None:
        return y[k]
    before, behind = t[k] - t[a], t[c] - t[k]
    down, up = (y[k] - y[a]) / before, (y[c] - y[k]) / behind
    slope = (down * behind + up * before) / (before + behind)
    return y[k] - slope ** 2 * (before + behind) / (4 * (up - down)) if up > down else y[k]


def rk4(f, t, y, h):
    k1 = f(t, y)
    k2 = f(t + h / 2, y + h / 2 * k1)
    k3 = f(t + h / 2, y + h / 2 * k2)
    return y + h / 6 * (k1 + 2 * k2 + 2 * k3 + f(t + h, y + h * k3))


def simpson(f, a, b, n):
    h = (b - a) / n
    return h / 3 * (f(a) + f(b) + sum((4 if k % 2 else 2) * f(a + k * h) for k in range(1, n)))


def with_reltol(judge, reltol):
    """A judge whose limits depend on the tolerance asked for."""
    return lambda t, d, *solved: judge(t, d, reltol, *solved)


def current():
    """The ramp of `ramp_into`, with the current of the rail's source judged as
    well: nothing until the diode conducts, and then the ramp, less what the 100
    megohm take.  Judged at every row but those within 1 % of the run of the moment
    in between: the current within 20 reltol, or 2 %, of the ramp; the node as in
    ramp_into, within 0.05 V while the diode conducts."""
    for rail in RAILS:
        for n in (1.0, 0.1, 0.01):
            end = 2 * math.sqrt(2 * 1e-9 * rail)

            def judge(t, d, reltol, rail=rail, volts=n * VT, end=end):
                meets = root(lambda s: ramped(s, IS) - rail - drop(s - rail / 1e8, volts), 0.0, end)
                rise = off = amps = 0.0
                for s, x, i in zip(t, d["x"], d["i(vr)"]):
                    if s < meets - 0.01 * end:
                        rise, amps = max(rise, abs(x - ramped(s, IS)) / rail), max(amps, abs(i) / meets)
                    elif s > meets + 0.01 * end:
                        off, amps = max(off, abs(x - rail - drop(s - rail / 1e8, volts))), max(amps, abs(i / (s - rail / 1e8) - 1))
                return amps < max(20 * reltol, 0.02) and off < 0.05 and rise < 0.01, \
                    f"i(vr) off by {amps:.1%}, v(x) by {rise:.2g} of the rail before the clamp and {off:.2g} V on it"

            body = f"I1 0 x pwl(0 0 {end!r} {end!r})\nC1 x 0 1n\nR1 x 0 100meg\n{diode(n)[0]}Vr r 0 {rail:g}\n"
            for r in (1e-2, 1e-3, 1e-4):
                yield Case(f"n={n:g} {rail:g}V {r:g}", body, f"tran {end / 200!r} {end!r}", ["x", "i(vr)"], r, with_reltol(judge, r))


def zener():
    """The same ramp into a diode in breakdown: bv volts at ibv = 1 mA, and nbv
    times kT/q per e-fold above; with and without charge in the diode, whose 10 pF
    are 1 % of the capacitor.  Judged at every row: within 3 % of bv on the way up, and
    then on either side of the diode's curve within 2 % of bv and 5 e-folds."""
    for bv in (5.1, 51.0, 510.0):
        for nbv in (1.0, 0.1, 0.01):
            for extra, tag in (("", ""), (" cjo=10p tt=10n", " cj")):
                end = 2 * math.sqrt(2 * 1e-9 * bv)

                def top(i, bv=bv, volts=nbv * VT):
                    return bv + volts * math.log(max(i, 1e-30) / 1e-3)

                def judge(t, d, bv=bv, volts=nbv * VT, end=end, top=top):
                    x = d["x"]
                    rise = hold = 0.0
                    for s, v in zip(t, x):
                        free, held = ramped(s), top(max(s - bv / 1e8, 1e-12))
                        if free < held:
                            rise = max(rise, abs(v - free) / bv)
                        else:
                            hold = max(hold, abs(v - held))
                    last = x[-1] - top(end - bv / 1e8)
                    good = rise < 0.03 and hold < 0.02 * bv + 5 * volts and abs(last) < 2e-3 * bv + 3 * volts
                    return good, f"off by {rise:.2g} of bv before the breakdown, {hold:.2g} V in it, {last:+.3g} V at the end"

                body = f"I1 0 x pwl(0 0 {end!r} {end!r})\nC1 x 0 1n\nR1 x 0 100meg\nD1 0 x DZ\n" \
                       f".model DZ D(is=1e-14 bv={bv:g} ibv=1m nbv={nbv:g}{extra})\n"
                for r in (1e-2, 1e-3, 1e-4):
                    yield Case(f"bv={bv:g} nbv={nbv:g}{tag} {r:g}", body, f"tran {end / 200!r} {end!r}", ["x"], r, judge)


def scale():
    """1 kilohm from a 1 kHz sine into two diodes back to back: nothing stores
    charge, so the node is where (vs - v)/R = 2 is sinh(v/e) at every instant.
    Amplitudes from 1 V to 10 kV, e-folds from 25 mV to 1 uV."""
    for volts in (25e-3, 1e-3, 30e-6, 1e-6):
        for amp in (1.0, 30.0, 1e3, 1e4):
            def exact(vs, volts=volts):
                v = root(lambda v: v / 1e3 + 2e-9 * math.sinh(max(min(v / volts, 600), -600)) - abs(vs) / 1e3, 0.0, abs(vs))
                return math.copysign(v, vs)

            def judge(t, d, amp=amp, volts=volts, exact=exact):
                worst = max(abs(x - exact(amp * math.sin(math.tau * 1e3 * s))) for s, x in zip(t, d["x"]))
                return worst < 2e-3 * volts * math.log(amp / 1e3 / 1e-9 + 1) + 1e-6, f"off by {worst:.3g} V, {len(t)} points"

            body = f"V1 s 0 sin(0 {amp:g} 1k)\nR1 s x 1k\nD1 x 0 DI\nD2 0 x DI\n.model DI D(is=1e-9 n={volts / VT!r})\n"
            for r in (1e-3, 1e-5):
                yield Case(f"{volts * 1e6:g}uV {amp:g}V {r:g}", body, "tran 10u 2m", ["x"], r, judge)


def flyback():
    """12 V across 1 mH and a switch of 0.1 ohm for 100 us; then the coil's
    1.19 A go through a diode into a rail, with 100 pF and 100 kilohm at the
    node.  Judged: the coil's current when the switch opens, the top of the
    clamp, the time the diode conducts (the integral of L di over the voltage
    across the coil), and the trough of the ring that follows, which may lie between two
    rows and dies within 20 us.  And every row but those within a microsecond of a change: the current
    on its way up and down within 20 reltol, or 1 %, of its largest, the node where the
    switch or the diode holds it, and in the ring, whose later swings are not compared one
    by one, both within what is left of it by then and 5 % of its first swing."""
    L, C, R1, RON = 1e-3, 100e-12, 1e5, 0.1
    for rail in (48.0, 400.0):
        for n in (1.0, 0.1, 0.01):
            for edge in (0.0, 10e-9):
                volts = n * VT
                closes, opens = 1e-6 + edge / 2, 1e-6 + 1.5 * edge + 100e-6
                coil = lambda t, closes=closes: 120 - (120 - 12 / R1) * math.exp(-(t - closes) * RON / L)
                i1 = coil(opens)
                # The node rises on the coil's current: half a period of L and C at most.
                w, z0, x0 = 1 / math.sqrt(L * C), math.sqrt(L / C), i1 * RON
                rise = root(lambda t: 12 + (x0 - 12) * math.cos(w * t) + i1 * z0 * math.sin(w * t) - rail - drop(i1, volts), 0.0, math.pi / 2 / w)
                clamped = i1 * math.cos(w * rise) - (x0 - 12) / z0 * math.sin(w * rise)
                leak = rail / R1
                conducts = L * simpson(lambda i: 1 / (rail - 12 + drop(i - leak, volts)), leak, clamped, 4000)
                swing = math.hypot(rail - 12, z0 * leak)
                # The current on its way down through the diode, in 1000 steps.
                down = [clamped]
                for k in range(1000):
                    down.append(rk4(lambda s, i: (12 - rail - drop(i - leak, volts)) / L, 0.0, down[-1], conducts / 1000))

                def judge(t, d, reltol, rail=rail, volts=volts, closes=closes, opens=opens, coil=coil, clamped=clamped, start=opens + rise, conducts=conducts,
                          down=down, held=rise + conducts, swing=swing):
                    x, i = d["x"], d["i(vm)"]
                    amp = volt = tail = 0.0
                    for s, v, a in zip(t, x, i):
                        if s < closes - 1e-6 / 2:
                            amp, volt = max(amp, abs(a - 12 / R1)), max(volt, abs(v - 12))
                        elif closes + 1e-6 < s < opens - 1e-6:
                            amp, volt = max(amp, abs(a - coil(s))), max(volt, abs(v - RON * coil(s)))
                        elif start + 1e-6 < s < start + conducts - 1e-6:
                            want = down[round((s - start) / conducts * 1000)]
                            amp, volt = max(amp, abs(a - want)), max(volt, abs(v - rail - drop(want, volts)))
                        elif s > start + conducts + 1e-6:
                            left = swing * math.exp(-(s - start - conducts) / (2 * R1 * C))
                            tail = max(tail, (abs(v - 12) - left) / swing, (abs(a - 12 / R1) * z0 - left) / swing)
                    amps = abs(between(t, i, opens - 0.5e-6) / coil(opens - 0.5e-6) - 1)
                    left = next((s for s in falls(t, x, rail) if s > opens), None)
                    if left is None:
                        return False, "the clamp is never left"
                    time = abs((left - opens) / held - 1)
                    peak = max(x) - rail - drop(clamped, volts)
                    ring = abs(trough(t, x, left) - (12 - 0.9515 * swing)) / swing
                    good = amps < max(5 * reltol, 1e-3) and time < max(10 * reltol, 1e-2) and abs(peak) < 3 * volts + 1e-3 * rail and ring < 0.02 \
                        and amp < max(20 * reltol, 1e-2) * clamped and volt < 3 * volts + 1e-3 * rail and tail < 0.05
                    return good, f"coil {amps:.1e}, clamp time {time:.1e}, peak {peak:+.2g} V, ring {ring:.1e}; rows: current {amp / clamped:.1e}, node {volt:.2g} V, tail {tail:.1e}"

                gate = f"Vg g 0 pulse(0 5 1u {edge:g} {edge:g} 100u 1)" if edge else "Bg g 0 V = (time > 1u && time < 101u) ? 5 : 0"
                body = f"V1 s 0 12\nVm s m 0\nL1 m x 1m\nR1 x 0 100k\nC1 x 0 100p\nS1 x 0 g 0 SW\n.model SW sw(vt=2.5 vh=0 ron=0.1 roff=1e9)\n" \
                       f"{gate}\n{diode(n)[0]}Vr r 0 {rail:g}\n"
                for r in (1e-3, 1e-4):
                    yield Case(f"{rail:g}V n={n:g} {'edge 10ns' if edge else 'jump'} {r:g}", body, "tran 1u 300u", ["x", "i(vm)"], r,
                               with_reltol(judge, r))


BRIDGES = {}


def across(v, i, volts):
    """The voltage from a bridge's upper end to its lower one with v volts from one input
    to the other, and i amperes taken from it.  Both inputs lie equally far from the middle,
    so i / Is = 2 exp(-p / 2e) cosh(v / 2e) - 2 with e volts per e-fold.  The input that is
    higher gives (i + 2 Is) tanh(v / 2e)."""
    x = abs(v) / (2 * volts)
    return 2 * volts * (x + math.log1p(math.exp(-2 * x)) - math.log(max(i, 0.0) / IS + 2))


def bridge_truth(load, vp, volts):
    """(times, the load's current or voltage, the bridge's current), from the
    bridge's own equation in steps of 2 us."""
    if (load, vp, volts) in BRIDGES:
        return BRIDGES[load, vp, volts]
    w, h = math.tau * 50, 2e-6
    source = lambda t: abs(vp * math.sin(w * t))
    if load == "L":
        # 0.1 H and 10 ohm: L di/dt = p - R i
        f = lambda t, i: (across(source(t), i, volts) - 10 * i) / 0.1
        ts, ys, y = [0.0], [0.0], 0.0
        for k in range(30000):
            y = max(rk4(f, k * h, y, h), 0.0)
            ts.append((k + 1) * h)
            ys.append(y)
        out = ts, ys, ys
    else:
        # 1 ohm before the bridge, 100 uF and 100 ohm behind: i + 2 vd(i) = |v| - v
        def through(t, v):
            u = source(t) - v
            return root(lambda i: i + 2 * drop(i, volts) - u, 0.0, u) if u > 0 else 0.0
        f = lambda t, v: (through(t, v) - v / 100) / 100e-6
        ts, ys, cs, y = [0.0], [0.0], [0.0], 0.0
        for k in range(30000):
            y = rk4(f, k * h, y, h)
            ts.append((k + 1) * h)
            ys.append(y)
            cs.append(through((k + 1) * h, y))
        out = ts, ys, cs
    BRIDGES[load, vp, volts] = out
    return out


def bridge():
    """Four diodes around a 50 Hz source, and a load: 0.1 H with 10 ohm, or
    100 uF with 100 ohm behind 1 ohm.  Judged over three periods: the load's
    current or voltage, and the current of the source, in the mean and at every row.
    With the coil the voltage at the bridge's output is judged as well, from where the
    coil carries 1e-4 of its largest current: it and the source's current, which
    turns over within microseconds or less, follow from the coil's current and the
    source's voltage at each row.  With the capacitor a row may be a step early or late.
    Limits: 5 and 10 reltol, 0.2 and 0.5 %, in the mean, and 20 reltol, 2 %, for a row."""
    for load in ("L", "C"):
        for vp in (10.0, 100.0, 1000.0):
            for n in (1.0, 0.01):
                def judge(t, d, reltol, load=load, vp=vp, volts=n * VT):
                    ts, ys, cs = bridge_truth(load, vp, volts)
                    y = d["i(vm)"] if load == "L" else d["p"]
                    source = lambda s: vp * math.sin(math.tau * 50 * s)

                    def given(s):
                        amps, u = between(ts, cs, s), source(s)
                        for _ in range(3 if load == "L" else 0):
                            u = source(s) - 1e-6 * amps * math.tanh(u / (2 * volts))
                        return -amps * math.tanh(u / (2 * volts))
                    a, a1 = distances(t, y, lambda s: between(ts, ys, s), 0.06, 50e-6)
                    b, b1 = distances(t, d["i(v1)"], given, 0.06, 50e-6)
                    p = 0.0
                    if load == "L":
                        b1 = max(abs(i - given(s)) for s, i in zip(t, d["i(v1)"])) / max(cs)
                        p = max(abs(v - across(source(s), between(ts, ys, s), volts)) for s, v in zip(t, d["p"]) if between(ts, ys, s) > 1e-4 * max(cs)) / vp
                    row = max(20 * reltol, 2e-2)
                    good = a < max(5 * reltol, 2e-3) and b < max(10 * reltol, 5e-3) and a1 < row and b1 < row and p < row
                    return good, f"load off by {a:.1e}, worst row {a1:.1e}, source current by {b:.1e}, worst row {b1:.1e}, p off by {p:.1e}"

                body = f"V1 a1 b sin(0 {vp:g} 50)\nD1 a p DI\nD2 b p DI\nD3 0 a DI\nD4 0 b DI\n.model DI D(is=1e-9 n={n:g})\n"
                body += "Rs a1 a 1u\nVm p q 0\nL1 q o 0.1\nR1 o 0 10\n" if load == "L" else "Rs a1 a 1\nC1 p 0 100u\nR1 p 0 100\n"
                saves = ["p", "i(v1)"] + (["i(vm)"] if load == "L" else [])
                for r in (1e-3, 1e-4):
                    yield Case(f"{load} {vp:g}V n={n:g} {r:g}", body, "tran 50u 60m", saves, r, with_reltol(judge, r))


def thyristor():
    """A switch that a gate pulse closes and that holds itself closed while its
    current is above the holding current, between a 100 V, 50 Hz source and a
    resistor.  Nothing stores charge: the load sees the source from the firing
    angle until the current has fallen to the holding current.  Where the gate
    jumps, ngspice gets an edge of 1 ns instead."""
    w = math.tau * 50
    for angle in (30.0, 90.0, 150.0):
        for load in (10.0, 1e3):
            for edge in (0.0, 1e-6):
                hold, fire = 0.5 / load, angle / 360 * 20e-3
                first, last = fire + 0.9 * edge, (math.pi - math.asin(hold * (load + 0.1) / 100)) / w

                def exact(s, first=first, last=last, load=load):
                    return 100 * math.sin(w * s) * load / (load + 0.1) if first <= s % 20e-3 <= last else 0.0

                def judge(t, d, reltol, exact=exact, first=first, last=last):
                    k = d["k"]
                    times = [60e-3 * (j + 0.5) / 30000 for j in range(30000)]
                    calm = [s for s in times if min(abs(s % 20e-3 - first), abs(s % 20e-3 - last)) > 30e-6]
                    worst = max(abs(between(t, k, s) - exact(s)) for s in calm)
                    mean = sum(abs(between(t, k, s) - exact(s)) for s in times) / len(times) / 100
                    return worst < max(0.3, 300 * reltol) and mean < 2e-3, f"off by {worst:.3g} V away from the edges, {mean:.1e} in the mean"

                phase = "(time - 20m*floor(time/20m))"
                pulse = lambda edge, fire=fire: f"Vg g 0 pulse(0 1 {fire!r} {edge:g} {edge:g} 0.2m 20m)\n"
                gate = pulse(edge) if edge else f"Bg g 0 V = ({phase} > {fire!r} && {phase} < {fire + 0.2e-3!r}) ? 1 : 0\n"
                rest = f"V1 a 0 sin(0 100 50)\nVs a m 0\nS1 m k c 0 SCR\n.model SCR sw(vt=0.5 vh=0.4 ron=0.1 roff=1e9)\nR1 k 0 {load:g}\n" \
                       f"B1 c 0 V = v(g) + (i(Vs) > {hold:g} ? 1 : 0)\n"
                for r in (1e-3, 1e-4):
                    yield Case(f"{angle:g}deg {load:g}ohm {'edge 1us' if edge else 'jump'} {r:g}", gate + rest, "tran 20u 60m", ["k"], r,
                               with_reltol(judge, r), pulse(edge or 1e-9) + rest)


def halfbridge():
    """Two switches between 48 V and ground with 0.2 us of dead time, a diode
    across each, and 100 uH with 4 ohm from the middle to ground.  The coil's
    current follows L di/dt = v - R i, where v is 48 V less the upper switch's
    drop, or below ground by what the lower switch and its diode drop
    together, or by the diode's drop alone in the dead time.  Judged: that
    current, in the mean and at every row, the charge taken from the supply in the last
    two periods, the three levels of the middle node in the last period, and at every row
    that is not within 20 ns after a switch is told to move that node's level and the
    supply's current, which follow from the coil's current and from what conducts it.
    Limits: the coil 5 reltol or 0.2 %, the charge 10 reltol or 1 %, a current at a row
    twice that, the three levels 50 mV and 3 e-folds, a level at a row 2 reltol of 48 V more;
    nowhere may the node leave the rails by more than the diodes' drop and 2 reltol."""
    L, R, RON, T, DEAD, T0 = 100e-6, 4.0, 10e-3, 10e-6, 0.2e-6, 0.1e-6
    for n in (1.0, 0.01):
        for edge in (0.0, 10e-9):
            for cap in (False, True):
                volts = n * VT
                width = T - 4e-6 - 4 * edge - 2 * DEAD

                def lower(i, volts=volts):
                    if i <= 0:
                        return -i * RON
                    return -root(lambda v: v / RON + IS * (math.exp(min(v / volts, 700)) - 1) - i, 0.0, i * RON)

                dead = lambda i, volts=volts: -drop(i, volts)
                upper = lambda i: 48 - i * RON
                marks = [edge / 2, 4e-6 + 1.5 * edge, 4e-6 + DEAD + 2.5 * edge, 4e-6 + DEAD + 3.5 * edge + width, T]
                ts, ys, y, charge = [0.0, T0], [0.0, 0.0], 0.0, 0.0
                for k in range(30):
                    start = 0.0
                    for stop, v in zip(marks, [dead, upper, dead, lower, dead]):
                        h = (stop - start) / 50
                        for j in range(50):
                            new = rk4(lambda s, i: (v(i) - R * i) / L, 0.0, y, h)
                            if v is upper and k >= 28:
                                charge += (y + new) / 2 * h
                            y = new
                            ts.append(T0 + k * T + start + (j + 1) * h)
                            ys.append(y)
                        start = stop
                holds = [dead, upper, dead, lower, dead]
                base = T0 + 29 * T
                probes = [(base + edge / 2 + 2e-6, upper), (base + 4e-6 + 1.5 * edge + (DEAD + edge) / 2, dead),
                          (base + 4e-6 + DEAD + 2.5 * edge + width / 2, lower)]

                def judge(t, d, reltol, ts=ts, ys=ys, charge=charge, marks=marks, edge=edge, volts=volts, holds=holds, upper=upper, probes=probes):
                    coil, row = distances(t, d["i(vm)"], lambda s: between(ts, ys, s), 300e-6, 0.1e-6)
                    middle = max(abs(between(t, d["x"], s) - v(between(ts, ys, s))) for s, v in probes)
                    levels = amps = 0.0
                    for s, x, i in zip(t, d["x"], d["i(vdd)"]):
                        phase = (s - T0) % T
                        if s < T0 + 20e-9 or any(-edge <= phase - m <= 20e-9 for m in [0.0] + marks):
                            continue
                        hold, y = holds[bisect_right(marks, phase)], between(ts, ys, s)
                        levels = max(levels, abs(x - hold(y)))
                        amps = max(amps, abs(i + (y if hold is upper else 0.0)) / max(ys))
                    supply = abs(-trapezoid(t, d["i(vdd)"], T0 + 28 * T, T0 + 30 * T - 1e-9) / charge - 1)
                    room = drop(8, volts) + 3 * volts + max(0.1, 96 * reltol)
                    good = coil < max(5 * reltol, 2e-3) and supply < max(10 * reltol, 1e-2) \
                        and middle < 0.05 + 3 * volts and levels < 0.05 + 3 * volts + 96 * reltol and max(row, amps) < max(20 * reltol, 2e-2) and max(d["x"]) < 48 + room and min(d["x"]) > -room
                    return good, f"coil {coil:.1e}, worst row {row:.1e}, levels {middle:.2g} V, at a row {levels:.2g} V, supply {amps:.1e}, its charge {supply:.1e}, {min(d['x']):.3g}..{max(d['x']):.4g} V"

                if edge:
                    gates = f"Vgh gh 0 pulse(0 5 0.1u {edge:g} {edge:g} 4u 10u)\n" \
                            f"Vgl gl 0 pulse(0 5 {T0 + 4e-6 + 2 * edge + DEAD!r} {edge:g} {edge:g} {width!r} 10u)\n"
                else:
                    phase = "(time - 0.1u - 10u*floor((time - 0.1u)/10u))"
                    gates = f"Bgh gh 0 V = (time > 0.1u && {phase} < 4u) ? 5 : 0\nBgl gl 0 V = ({phase} > 4.2u && {phase} < 9.8u) ? 5 : 0\n"
                body = "Vdd vdd 0 48\nS1 vdd x gh 0 SW\nS2 x 0 gl 0 SW\nD1 x vdd DB\nD2 0 x DB\nL1 x o 100u\nVm o o1 0\nR1 o1 0 4\n" + gates + \
                       f".model SW sw(vt=2.5 vh=0 ron=10m roff=1e9)\n.model DB D(is=1e-9 n={n:g})\n" + ("C1 x 0 100p\n" if cap else "")
                for r in (1e-2, 1e-3, 1e-4):
                    name = f"n={n:g} {'edge 10ns' if edge else 'jump'} {'100pF' if cap else 'no C'} {r:g}"
                    yield Case(name, body, "tran 0.1u 300u", ["x", "i(vm)", "i(vdd)"], r, with_reltol(judge, r))


# Comparators, jumps and chatter ----------------------------------------------

def hyst():
    """A comparator with half its output fed back to its positive input, and
    100 kilohm and 1 nF from its output to its negative input.  It oscillates
    between the two points where the gain around the loop reaches one; with a
    table that is at its corners, with tanh a little before.  Between them the
    capacitor follows dn/dt = (c - n)/RC, which gives the period.  With and
    without 1 pF at the positive input: without, the output jumps.  Judged: the
    period within 5 reltol or 0.2 %, each single one within twice that, and every row
    within 10 mV of the wave."""
    RC = 1e-4
    for kind in ("tanh", "table"):
        for volts in (25e-3, 1e-3, 30e-6, 1e-6):
            if kind == "tanh":
                # With u = (p - n)/volts: c = 2.5 + 2.5 tanh u, p = (c + 2.5)/2.
                n = lambda u, volts=volts: 2.5 + 1.25 * math.tanh(u) - volts * u
                turn = math.acosh(math.sqrt(1.25 / volts))
                top = n(turn)
                start = root(lambda u: 5 - top - n(u), turn, 5 / volts)

                def rate(u, volts=volts, n=n):
                    slope = 1.25 / math.cosh(u) ** 2 - volts if abs(u) < 300 else -volts
                    return slope / (2.5 + 2.5 * math.tanh(u) - n(u))
                period = 2 * RC * simpson(rate, start, turn, 200000)
                source = f"B1 c 0 V = 2.5 + 2.5*tanh((v(p)-v(n))/{volts:g})\n"
                other = source
            else:
                top = 3.75 - volts
                period = 2 * RC * math.log((3.75 - volts) / (1.25 + volts))
                source = f"B1 c 0 V = table(v(p)-v(n), {-volts:g}, 0, {volts:g}, 5)\n"
                # ngspice goes on along the last line of a pwl, so its input is limited.
                other = f"B1 c 0 V = pwl(max(min(v(p)-v(n), {volts:g}), {-volts:g}), {-volts:g}, 0, {volts:g}, 5)\n"

            rest = "Vr ref 0 2.5\nR1 c p 10k\nR2 p ref 10k\nR3 c n 100k\nC3 n 0 1n\n.ic v(n)=0\n"
            for cap in ("", "Cp p 0 1p\n"):
                for r in (1e-3, 1e-4):
                    allowed = max(5 * r, 2e-3)
                    judge = oscillates("n", 2.5, RC * math.log(2), period, lambda s, top=top: triangular(s, top), allowed, allowed * period, 0.01)
                    yield Case(f"{kind} {volts * 1e6:g}uV {'1pF' if cap else 'no C'} {r:g}", source + rest + cap, f"tran 2u {10.5 * period!r} uic",
                               ["n"], r, judge, other + rest + cap)


def instant():
    """Two sources in series that jump by 1 V and by +1 or -1 V, at the same
    instant or a little apart, into 1 kilohm and 1 nF; and one jump into 10 ohm,
    1 uH and 1 nF.  ngspice gets edges of 0.1 ps instead."""
    for second in (1.0, -1.0):
        for apart in (0.0, 1e-15, 1e-12, 1e-9, 1e-7):
            for first in (3.3e-6, 3e-6):
                def exact(s, first=first, apart=apart, second=second):
                    a = 1 - math.exp(-(s - first) / 1e-6) if s > first else 0.0
                    b = 1 - math.exp(-(s - first - apart) / 1e-6) if s > first + apart else 0.0
                    return a + second * b

                def judge(t, d, exact=exact):
                    worst = max(abs(v - exact(s)) for s, v in zip(t, d["x"]))
                    return worst < 3e-3, f"off by {worst:.2g} V"

                rest = "R1 b x 1k\nC1 x 0 1n\n"
                yield Case(f"RC {second:+g}V {apart:g}s apart at {first * 1e6:g}us",
                           f"B1 a 0 V = time > {first!r} ? 1 : 0\nB2 b a V = time > {first + apart!r} ? {second:g} : 0\n" + rest,
                           "tran 0.1u 20u", ["x"], 1e-3, judge,
                           f"V1 a 0 pulse(0 1 {first!r} 1e-13 1e-13 1 2)\nV2 b a pulse(0 {second:g} {first + apart!r} 1e-13 1e-13 1 2)\n" + rest)
    alpha, w0 = 10 / 2e-6, 1 / math.sqrt(1e-6 * 1e-9)
    wd = math.sqrt(w0 * w0 - alpha * alpha)
    for first in (0.3033e-6, 0.3e-6):
        def exact(s, first=first):
            s -= first
            return 1 - math.exp(-alpha * s) * (math.cos(wd * s) + alpha / wd * math.sin(wd * s)) if s > 0 else 0.0

        def judge(t, d, reltol, exact=exact):
            worst = max(abs(v - exact(s)) for s, v in zip(t, d["x"]))
            return worst < max(30 * reltol, 5e-3), f"off by {worst:.2g} V, peak {max(d['x']):.4f} V (1.6046 V)"

        rest = "R1 a b 10\nL1 b x 1u\nC1 x 0 1n\n"
        for r in (1e-3, 1e-4):
            yield Case(f"RLC at {first * 1e6:g}us {r:g}", f"B1 a 0 V = time > {first!r} ? 1 : 0\n" + rest, "tran 5n 2u", ["x"], r,
                       with_reltol(judge, r), f"V1 a 0 pulse(0 1 {first!r} 1e-13 1e-13 1 2)\n" + rest)


def chatter():
    """1 mA into 1 uF, and a switch across it that closes above 1 V + h and
    opens below 1 V - h: a sawtooth of known period, down to h = 0, where the
    capacitor has to stay at 1 V.  A crossing may be seen late by the voltage
    tolerance, so the period counts only where h is more than four times that.  Where
    it is less, and at h = 0, any pattern is accepted that stays within h, two
    tolerances and 0.1 mV of the 1 V: which one it is, the tolerance decides."""
    for h in (0.3, 0.03, 1e-3, 1e-4, 1e-6, 0.0):
        for ron in (100.0, 1.0):
            rest = 1e-3 * ron
            period = 2 * h * 1e-3 + ron * 1e-6 * math.log((1 + h - rest) / (1 - h - rest))
            stop = 1e-3 * (1 + h) + 20 * period if h else 2e-3

            def judge(t, d, reltol, h=h, period=period):
                x = d["x"]
                late = reltol * 1.0 + 1e-6
                early = max(abs(v - 1000 * s) for s, v in zip(t, x) if s < 1e-3 * (1 + h - 2 * late))
                band = max(abs(v - 1) for s, v in zip(t, x) if s > 1e-3 * (1 + h))
                inside = early < 2e-3 and band < h + 2 * late + 1e-4
                if 4 * late > h:
                    return inside, f"leaves 1 V by {band:.3g} V (h = {h:g} V)"
                downs = falls(t, x, 1.0)
                if len(downs) < 15:
                    return False, f"{len(downs)} periods instead of 20"
                off = abs((downs[-1] - downs[2]) / (len(downs) - 3) / period - 1)
                return inside and off < max(5 * reltol, 5e-3) + 2 * late / h, f"period off by {off:.1e}, leaves 1 V by {band:.3g} V"

            body = f"I1 0 x 1m\nC1 x 0 1u\nS1 x 0 x 0 SW\n.model SW sw(vt=1 vh={h:g} ron={ron:g} roff=1e9)\n.ic v(x)=0\n"
            for r in (1e-3, 1e-4):
                yield Case(f"h={h:g} ron={ron:g} {r:g}", body, f"tran {stop / 400!r} {stop!r} uic", ["x"], r, with_reltol(judge, r))


def ophyst():
    """Operating points, sweeps and runs where two states are possible: any
    state that satisfies the equations is right, and a run stays in it.  The
    comparator's output may be off by 10 mV, twice the tolerance of 1e-3 on 5 V, and by
    what a microvolt at its input makes of it, as no voltage is known better.  A
    sweep may change over anywhere between the two ends of the band, as nothing says
    where it must."""
    for volts in (25e-3, 1e-3, 1e-6):
        def judge(t, d, given, volts=volts):
            worst = max(abs(vin - given(s)) for s, vin in zip(t, d["in"]))
            worst = 0.0 if worst < 1e-3 else worst
            for vin, c, p in zip(d["in"], d["c"], d["p"]):
                low, high = (2.5 + 2.5 * math.tanh((p - vin + side) / volts) for side in (-1e-6, 1e-6))
                if abs(p - (c + 2.5) / 2) > 1e-6 or not low - 0.01 <= c <= high + 0.01:
                    worst = max(worst, low - c, c - high, abs(p - (c + 2.5) / 2))
            return worst == 0.0, f"equations off by {worst:.3g} V; c = {d['c'][0]:.4g}..{d['c'][-1]:.4g} V"

        def still(t, d, given, judge=judge):
            good, remark = judge(t, d, given)
            return good and max(d["c"]) - min(d["c"]) < 0.01, remark

        body = f"Vr ref 0 2.5\nB1 c 0 V = 2.5 + 2.5*tanh((v(p)-v(in))/{volts:g})\nR1 c p 10k\nR2 p ref 10k\n"
        for vin in (1.5, 2.0, 2.5, 3.0, 3.5):
            fixed = lambda s, vin=vin: vin
            for kind, analysis, check in (("op", "op", judge), ("tran", "tran 1u 100u", still)):
                yield Case(f"{kind} {volts * 1e6:g}uV in={vin:g}", body + f"Vin in 0 {vin:g}\n", analysis, ["c", "p", "in"], 1e-3,
                           lambda t, d, check=check, fixed=fixed: check(t, d, fixed))
        for way, sweep in (("up", "0 5 0.05"), ("down", "5 0 -0.05")):
            yield Case(f"sweep {way} {volts * 1e6:g}uV", body + "Vin in 0 0\n", f"dc Vin {sweep}", ["c", "p", "in"], 1e-3,
                       lambda t, d, judge=judge: judge(t, d, lambda s: s))
    either = lambda a, b: lambda t, d: (min(abs(d["x"][0] - a), abs(d["x"][0] - b)) < 1e-4, f"x = {d['x'][0]:.6g} V")
    for control in (0.6, 1.0, 1.4):
        yield Case(f"switch in its band, control {control:g}V",
                   f"V1 s 0 5\nR1 s x 1k\nS1 x 0 c 0 SW\n.model SW sw(vt=1 vh=0.5 ron=1 roff=1e9)\nVc c 0 {control:g}\n", "op", ["x"], 1e-3,
                   either(5.0, 5 / 1001))
    yield Case("switch holding itself", "V1 s 0 5\nR1 s x 1k\nS1 x 0 x 0 SW\n.model SW sw(vt=3 vh=2.5 ron=1k roff=1e9)\n", "op", ["x"], 1e-3,
               either(5.0, 2.5))


def turned(kind):
    """An oscillator: two SKY130 inverters behind a comparator that is a comparison or a
    tanh, a divider to its positive input, and 10 megohm and 10 fF to the negative one."""
    source = {"comparison": "B1 c 0 V = v(p) > v(n) ? 1.8 : 0\n", "tanh": "B1 c 0 V = 0.9 + 0.9*tanh((v(p)-v(n))/1m)\n"}[kind]
    return kit_head() + source + "Vdd vdd 0 1.8\nXp1 c1 c vdd vdd pfet w=1.3 l=0.15\nXn1 c1 c 0 0 nfet w=0.65 l=0.15\nXp2 o c1 vdd vdd pfet w=1.3 l=0.15\n" \
        "Xn2 o c1 0 0 nfet w=0.65 l=0.15\nR1 o p 1meg\nR2 p ref 1meg\nVref ref 0 0.9\nR3 o n 10meg\nC3 n 0 10f\n.ic v(n)=0\n"


TURNS = oscillates("n", 0.9, 100e-9 * math.log(2), 222.73e-9, lambda s: triangular(s, 1.355, 100e-9, 1.8), 0.01, 0.01 * 222.73e-9, 0.02)


def sky():
    """SKY130 transistors with ideal elements around them: an inverter that
    throws an ideal switch into a clamped load, a 5 V transistor that switches
    a coil into an ideal diode, and two inverters behind an ideal comparator in
    an oscillator.  For the first two the truth is ngspice with tight
    tolerances: the transistor equations are the same.  Judged there: the voltages in
    the mean within 10 reltol or 0.3 %, the charges that the currents move within 10
    reltol or 1 %, and every row of all of them within 20 reltol or 2 % of the range,
    where it may be a step early or late.  When the diode has let go, the coil's node rings
    with a period of 20 ns.  With steps of up to 1 ns ngspice is up to 4 % of the range off
    there, so its steps are 20 ps at most, and with those of 5 ps it says the same.

    The oscillator would take 2 RC ln 3 = 219.7 ns if its inverters did nothing
    but follow.  But an edge of the comparator reaches the second one through the
    gates of the first before that has turned, and takes the comparator back: it
    chatters for 2 ns at every turn, until the capacitor is 9 mV past the
    threshold.  ngspice with steps of 1 ns jumps over that; with steps of 10 ps
    and less its integration keeps the chatter alive, up to 100 ns long.  With 10 and 1
    kilohm behind the comparator it can be compared: 221.12 and 221.83 ns with
    steps of 0.3 ps and tight tolerances, Sumac has 221.11 and 221.75.  With 100
    and 10 ohm Sumac has 222.62 and 222.73 ns, and without any 222.73 at
    reltol 1e-5.  The period may be off by 1 %, which leaves out the chatter's 1.4 %, and
    every row must lie within 20 mV of a wave that turns at 0.445 and 1.355 V."""
    head = kit_head()

    def like_tight(body, analysis, saves, end, truth):
        def judge(t, d, reltol):
            # ngspice gives up on the coil with all of TIGHT.
            for options in (TIGHT, "reltol=1e-5 abstol=1e-13 vntol=1e-7"):
                try:
                    rt, rd = ngspice(head + body, truth, saves, options, kit=True)
                    break
                except Stopped as e:
                    said = str(e)
            else:
                return False, f"no truth: {said}"
            remarks, good = [], True
            for s in saves:
                off, row = distances(t, d[s], lambda x, s=s: between(rt, rd[s], x), end, longest_step(analysis))
                good &= row < max(20 * reltol, 2e-2)
                if s.startswith("i("):
                    off = abs(trapezoid(t, d[s]) / trapezoid(rt, rd[s]) - 1)
                    good &= off < max(10 * reltol, 1e-2)
                    remarks.append(f"charge of {s} off by {off:.1e}, a row by {row:.1e}")
                else:
                    good &= off < max(10 * reltol, 3e-3)
                    remarks.append(f"{s} off by {off:.1e}, a row by {row:.1e}")
            return good, ", ".join(remarks)
        return judge

    circuits = []
    for n in (1.0, 0.01):
        circuits.append((f"switch n={n:g}", "Vdd vdd 0 1.8\nVin in 0 pulse(0 1.8 1n 100p 100p 4n 10n)\nXp out in vdd vdd pfet w=1.3 l=0.15\n"
                         "Xn out in 0 0 nfet w=0.65 l=0.15\nCl out 0 20f\nV5 v5 0 5\nS1 v5 y out 0 SW\n.model SW sw(vt=0.9 vh=0.1 ron=100 roff=1e9)\n"
                         f"C2 y 0 1p\nR2 y 0 10k\nD1 y r DI\n.model DI D(is=1e-9 n={n:g})\nVr r 0 3.3\n", "tran 20p 30n", ["out", "y", "i(vr)"], 30e-9, "tran 20p 30n"))
        circuits.append((f"coil n={n:g}", "Vdd vdd 0 3.3\nL1 vdd d 10u\nXn d g 0 0 nfet_5v w=100 l=0.5\nVg g 0 pulse(0 5 10n 1n 1n 100n 400n)\n"
                         f"D1 d r DI\n.model DI D(is=1e-9 n={n:g})\nVr r 0 5\nC1 d 0 1p\n", "tran 1n 1u", ["d", "i(vr)", "i(vdd)"], 1e-6, "tran 20p 1u 0 20p"))
    for name, body, analysis, saves, end, truth in circuits:
        for r in (1e-2, 1e-3, 1e-4):
            yield Case(f"{name} {r:g}", head + body, analysis, saves, r, with_reltol(like_tight(body, analysis, saves, end, truth), r),
                       kit=True)
    for kind in ("comparison", "tanh"):
        for r in (1e-2, 1e-3, 1e-4):
            yield Case(f"oscillator {kind} {r:g}", turned(kind), "tran 1n 1.2u", ["n"], r, TURNS, kit=True)


def sliver():
    """Corners of sources 1 to 10 million rounding steps of the time apart: a corner
    that close before the end of the run, two corners that close to each other,
    and a corner that close after a jump.  The sources that have them feed 1
    kilohm each and nothing else.  Beside them a ramp of 100 kV/s lies across
    1 nF and 10 kilohm, whose source carries 0.1 mA + 10 A/s t and may be off
    by 0.5 %; and a clock pumps charge through five diodes, whose sources are
    judged against ngspice with tight tolerances within 20 ns of the instant
    and may be off by 4 uA, 2 % of what the clock's edges drive.  A step of
    1e-21 to 1e-18 s must not put currents into either that are not there.  What the
    pump's currents do elsewhere is not judged here: at the clock's edges that is
    another question, which the family `pump` asks.  Nor are the first 0.1 us of the ramp,
    whose operating point knows nothing of the slope.
    ngspice gets edges of 0.1 ps instead of the jump."""
    stop, middle = 1e-5, 4.9e-6
    pump = "Vclk clk 0 pulse(0 2.1 0 10n 10n 240n 520n)\nVdd in 0 1.8\nD1 in b dm\nD2 b c dm\nD3 c d dm\nD4 d e dm\nD5 e out dm\n" \
           "C1 b clk 1p\nC2 c 0 1p\nC5 out 0 1p\nR5 out 0 1meg\n.model dm d is=1e-15 cjo=1f\n"
    circuits = {"ramp": ("V1 a 0 pwl(0 0 20u 2)\nC1 a 0 1n\nR1 a 0 10k\n", ["i(v1)"]), "pump": (pump, ["i(vdd)", "i(vclk)"])}

    def ramp(t, d, at):
        worst, when = max((abs(i / -(1e-4 + 10 * s) - 1), s) for s, i in zip(t, d["i(v1)"]) if s > 1e-7)
        return worst < 5e-3, f"i(v1) off by {worst:.2g} of itself at {when!r} s"

    def pumped(t, d, at):
        ts, truth = ngspice(pump, "tran 10n 10u", ["i(vdd)", "i(vclk)"], TIGHT)
        near = [k for k, s in enumerate(t) if abs(s - at) <= 20e-9]
        worst, when, name = max((abs(d[n][k] - between(ts, truth[n], t[k])), t[k], n) for k in near for n in ("i(vdd)", "i(vclk)"))
        return worst < 4e-6, f"{name} off by {worst:.2g} A at {when!r} s"

    for name, (body, saves) in circuits.items():
        for kind in ("end", "corner", "jump"):
            for k in (1, 3, 10, 30, 100, 300, 1000, 3000, 5000, 10000, 100000, 10**6, 10**7):
                at = stop if kind == "end" else middle
                corner = f"Vz z 0 pwl(0 0 {at - k * math.ulp(at) if kind == 'end' else at!r} 1 1 1)\nRz z 0 1k\n"
                jump = f"Bz z 0 V = time > {at!r} ? 1 : 0\nRz z 0 1k\n"
                edge = f"Vz z 0 pulse(0 1 {at!r} 1e-13 1e-13 1 2)\nRz z 0 1k\n"
                later = "" if kind == "end" else f"Vy y 0 pwl(0 0 {at + k * math.ulp(at)!r} 1 1 1)\nRy y 0 1k\n"
                judge = pumped if name == "pump" else ramp
                yield Case(f"{name} {kind} {k} apart", body + (jump if kind == "jump" else corner) + later, "tran 10n 10u", saves, 1e-3,
                           lambda t, d, judge=judge, at=at: judge(t, d, at), body + (edge if kind == "jump" else corner) + later)


# What a point is accepted on, where a jump ends, the charge a source delivers ---

def trapezoid(t, y, lo=-math.inf, hi=math.inf):
    """Integral of a recorded curve from lo to hi, as a user reads it: straight lines
    between the points, cut where lo or hi lies between two of them."""
    total = 0.0
    for k in range(len(t) - 1):
        a, b = max(t[k], lo), min(t[k + 1], hi)
        if a < b:
            slope = (y[k + 1] - y[k]) / (t[k + 1] - t[k])
            total += (y[k] + slope * ((a - t[k]) + (b - t[k])) / 2) * (b - a)
    return total


# A clamp that lets go ----------------------------------------------------------

def through():
    """5 mA into a node that a clamp holds at 400 V, with 1.6 megohm to ground and
    nothing that stores charge.  The current ends in 1 ns: from 1.001 us on the
    node is at 0 V (1.6 mV where a diode leaks from the rail).  Two controlled
    sources pass 0 to 10 A through the node, into it and out of it, which changes
    nothing but the largest current there.  The clamp is a diode in breakdown or
    a diode into a rail.  Judged: the node at every row but those of the nanosecond in
    which the current ends, within 50 mV while it is held and afterwards within 20
    reltol of the 400 V it comes from; and the current of the rail's source at the same
    rows, within 20 reltol of 5 mA."""
    RL, ON, OFF = 1.6e6, 1e-6, 1.001e-6
    for kind, n in (("zener", 1.0), ("rail", 1.0), ("rail", 0.01)):
        volts = n * VT
        if kind == "zener":
            clamp = "DZ 0 1 DZ\n.model DZ D(bv=400 ibv=1m is=1e-14 n=1)\n"
            held = root(lambda v: 1e-3 * math.exp((v - 400) / VT) + v / RL - 5e-3, 399.0, 401.0)
            rest, saves = 1e-14 * RL, ["1"]
        else:
            clamp = f"D1 1 r DI\n.model DI D(is=1e-9 n={n:g})\nVr r 0 400\n"
            held = root(lambda v: IS * (math.exp(min((v - 400) / volts, 700)) - 1) + v / RL - 5e-3, 399.0, 401.0)
            rest, saves = IS * RL, ["1", "i(vr)"]
        for amps in (0.0, 0.1, 1.0, 10.0):
            def judge(t, d, reltol, held=held, rest=rest, kind=kind):
                x = d["1"]
                before = max(abs(v - held) for s, v in zip(t, x) if s <= ON)
                after = max(abs(v - rest) for s, v in zip(t, x) if s >= OFF * (1 + 1e-9))
                good = before < 0.05 and after < max(20 * reltol * 400, 0.05)
                remark = f"held at {before:+.2g} V off, {after:.4g} V left after the current has ended"
                if kind == "rail":
                    # What the diode passed on while it clamped, and nothing after.
                    i = d["i(vr)"]
                    on = max(abs(a - (5e-3 - held / RL)) for s, a in zip(t, i) if s <= ON)
                    off = max(abs(a) for s, a in zip(t, i) if s >= OFF * (1 + 1e-9))
                    good = good and on < 20 * reltol * 5e-3 and off < 20 * reltol * 5e-3
                    remark += f", i(vr) off by {on:.2g} A before and {off:.2g} A after"
                return good, remark

            passing = f"Vc c 0 1\nG1 0 1 c 0 {amps:g}\nG2 1 0 c 0 {amps:g}\n" if amps else ""
            body = passing + "I1 0 1 pwl(0 5m 1u 5m 1.001u 0)\nRL 1 0 1.6meg\n" + clamp
            for r in (1e-2, 1e-3, 1e-4):
                yield Case(f"{kind} n={n:g} {amps:g}A {r:g}", body, "tran 10n 3u", saves, r, with_reltol(judge, r))


# Currents of sources ----------------------------------------------------------

def held():
    """1 nF straight across a source, beside 1 kilohm into 1 nF: the source carries
    C dv/dt, which no voltage shows, and what the resistor takes.  A sine of 1 MHz,
    and a trapezoid with edges of 1 us.  Judged at every point but the one at time 0,
    which holds the operating point, where a capacitor carries nothing: the current of
    the source against 20 reltol of its peak (at a corner of the trapezoid the value on
    either side is right).  Judged at every row, also those within a step: v(out) against
    20 times what a node is solved to, reltol of its 1 V and the 1 uV of `vntol`, which
    counts here because reltol goes down to 1e-6; and by the lines between all rows the
    charge that the source has delivered, against the same on 1 nF.  With all three
    formulas."""
    w, tau, C = math.tau * 1e6, 1e-6, 1e-9

    def sine(t):
        out = (math.sin(w * t) - w * tau * math.cos(w * t) + w * tau * math.exp(-t / tau)) / (1 + (w * tau) ** 2)
        return -(C * w * math.cos(w * t) + (math.sin(w * t) - out) / 1e3), out

    corners = [0.5e-6, 1.5e-6, 2.5e-6, 3.5e-6]
    slopes = [0.0, 1e6, 0.0, -1e6, 0.0]

    def trapezoid_wave(t, side=0.0):
        """(current of the source, v(out)) at t; `side`: which limit at a corner."""
        u = out = 0.0
        start = 0.0
        for k, a in enumerate(slopes):
            stop = corners[k] if k < len(corners) else math.inf
            if t < stop or (t == stop and side < 0):
                s = t - start
                now = u + a * s - a * tau + (out - u + a * tau) * math.exp(-s / tau)
                return -(C * a + (u + a * s - now) / 1e3), now
            s = stop - start
            out = u + a * s - a * tau + (out - u + a * tau) * math.exp(-s / tau)
            u += a * s
            start = stop
        raise AssertionError

    def judge(t, d, reltol, exact, peak, at_corner, solved):
        i, out = d["i(v1)"], d["out"]
        worst = volts = 0.0
        for k in range(1, len(t)):
            near = [c for c in at_corner if abs(t[k] - c) <= 1e-12]
            want = [exact(near[0], -1.0), exact(near[0], 1.0)] if near else [exact(t[k])]
            if near or solved is None or t[k] in solved:
                worst = max(worst, min(abs(i[k] - a) for a, _ in want))
            volts = max(volts, abs(out[k] - want[0][1]))
        # What the source has delivered from the first step on, by the lines between the
        # rows.
        moved = trapezoid(t[1:], i[1:]) - sum((exact(t[k])[0] + exact(t[k + 1], -1.0)[0]) / 2 * (t[k + 1] - t[k]) for k in range(1, len(t) - 1))
        node = reltol + 1e-6
        good = worst < 20 * reltol * peak and volts < 20 * node and abs(moved) < 20 * node * 1e-9
        return good, f"i(v1) off by {worst / (reltol * peak):.1f} reltol of its peak, charge by {abs(moved) / (node * 1e-9):.1f} tolerances of 1 nC, v(out) by {volts / node:.1f} of 1 V"

    waves = {"sine": ("V1 in 0 sin(0 1 1meg)\n", lambda t, side=0.0: sine(t), C * w, []),
             "edges": ("V1 in 0 pwl(0 0 0.5u 0 1.5u 1 2.5u 1 3.5u 0)\n", trapezoid_wave, 2e-3, corners)}
    for name, (source, exact, peak, at_corner) in waves.items():
        for method in ("trap", "gear", "trbdf2"):
            body = source + f"C1 in 0 1n\nR1 in out 1k\nC2 out 0 1n\n.options method={method}\n"
            for r in (1e-2, 1e-3, 1e-4, 1e-5, 1e-6):
                yield Case(f"{name} {method} {r:g}", body, "tran 0.5u 5u", ["out", "i(v1)"], r,
                           lambda t, d, solved=None, r=r, exact=exact, peak=peak, at_corner=at_corner: judge(t, d, r, exact, peak, at_corner, solved),
                           body.replace("method=trbdf2", "method=trap"), solved=True)


def ammeter():
    """A source of 0 V between two nodes reads 1 uA, which 1 megohm takes from 1 V
    behind 1 ohm; 1 nF at both nodes.  Two controlled sources pass 0, 1 or 100 A
    through its first node, a comparator may read the current, and at 5 us
    something that has nothing to do with it jumps, which makes a very short
    step.  The 1 V may be steady or carry a sine of 100 kHz, which adds what the
    capacitor takes.  The nodes follow the source behind 1 ohm and 2 nF, whose 2 ns turn
    the wave by 1.3e-3: that counts at a tolerance of 1e-4.  Judged at every point from
    0.1 us on, as the operating point knows nothing of the slope: the currents of both
    sources against 20 reltol of the largest that each of them carries."""
    w = math.tau * 1e5
    for wave in ("steady", "sine"):
        amp = 0.5 if wave == "sine" else 0.0

        # The nodes in parts of the source; the supply also charges the capacitor at the first one.
        node = 1 / (1 + 1e-6 + 2e-9j * w)
        exact, both = (lambda t, amp=amp, turn=node * (1e-6 + farads * 1j * w): 1 / (1e6 + 1) + amp * (turn * cmath.exp(1j * w * t)).imag
                       for farads in (1e-9, 2e-9))
        peak = max(abs(exact(k * 1e-8)) for k in range(1000))
        most = max(abs(both(k * 1e-8)) for k in range(1000))
        for amps in (0.0, 1.0, 100.0):
            for read in (False, True):
                def judge(t, d, reltol, exact=exact, both=both, peak=peak, most=most):
                    late = [k for k, s in enumerate(t) if s > 0.1e-6]
                    sense = max(abs(d["i(vs)"][k] - exact(t[k])) for k in late)
                    supply = max(abs(-d["i(v1)"][k] - both(t[k])) for k in late)
                    good = sense < 20 * reltol * peak and supply < 20 * reltol * most
                    return good, f"i(vs) off by {sense / (reltol * peak):.2f} reltol of its largest, i(v1) by {supply / (reltol * most):.2f}"

                source = f"V1 s 0 sin(1 {amp:g} 100k)\n" if amp else "V1 s 0 1\n"
                passing = f"Vc c 0 1\nG1 0 a c 0 {amps:g}\nG2 a 0 c 0 {amps:g}\n" if amps else ""
                reading = "B5 w 0 V = i(Vs) > 0.5u ? 1 : 0\nR5 w 0 1k\n" if read else ""
                body = source + passing + reading + "R1 s a 1\nVs a b 0\nRb b 0 1meg\nCa a 0 1n\nCb b 0 1n\n" \
                    "B9 z 0 V = time > 5u ? 1 : 0\nR9 z 0 1k\n"
                other = body.replace("B9 z 0 V = time > 5u ? 1 : 0", "V9 z 0 pulse(0 1 5u 1e-13 1e-13 1 2)")
                for r in (1e-2, 1e-3, 1e-4):
                    yield Case(f"{wave} {amps:g}A {'read ' if read else ''}{r:g}", body, "tran 1u 10u", ["i(vs)", "i(v1)"], r,
                               with_reltol(judge, r), other)


# Jumps ------------------------------------------------------------------------

def rests(g, v, lo, hi, dv=1e-4):
    """Where a node without capacitance comes to rest from `v` if the current `g` flows
    into it: the next point in that direction at which `g` changes its sign."""
    way = 1.0 if g(v) > 0 else -1.0
    a = v
    while lo < a < hi:
        b = a + way * dv
        if g(b) * way <= 0:
            for _ in range(60):
                m = 0.5 * (a + b)
                a, b = (m, b) if g(m) * way > 0 else (a, m)
            return 0.5 * (a + b)
        a = b
    return a


def tristate():
    """A node without capacitance between 1 kilohm from a source and a device whose
    current falls twice as its voltage rises, around 1 V and around 1.5 V.  Where the
    source is between 2.2 and 2.8 V the node has three states to rest in and two
    between them that nothing rests in.  The source goes up to 4 V and down again
    in 2 ms: the node has to jump four times, each time to the nearest state in
    the direction in which the current pushes it, which is the middle one, and
    never past it.  With 1 fF at the node the same in 1 ps.  Judged: the node
    within 20 reltol of 4 V, and 0.1 V, of the state it has to be in, at every point
    but those within 2 us and two tolerances of the source of a jump, where every state
    in question is close by; the source's own voltage within a millivolt; and its
    current, which follows from both, within 20 reltol of 2 mA."""
    for width in (50e-3, 5e-3, 0.5e-3):
        def leaving(v, width=width):
            return v / 1e3 - 0.4e-3 * (math.tanh((v - 1) / width) + math.tanh((v - 1.5) / width))

        # The state at 4000 times, each from the one before.
        times = [2e-3 * k / 4000 for k in range(4001)]
        source = lambda t: 4 * t / 1e-3 if t < 1e-3 else 4 * (2e-3 - t) / 1e-3
        states = [rests(lambda v: -v / 1e3 - leaving(v), -1.0, -5.0, 5.0)]
        for t in times[1:]:
            vs = source(t)
            states.append(rests(lambda v, vs=vs: (vs - v) / 1e3 - leaving(v), states[-1], -5.0, 5.0))
        jumps = [times[k] for k in range(1, len(times)) if abs(states[k] - states[k - 1]) > 0.2]

        def judge(t, d, reltol, states=states, jumps=jumps):
            worst, amps, when = 0.0, 0.0, 0.0
            given = max(abs(vs - source(s)) for s, vs in zip(t, d["s"]))
            for s, x, vs, i in zip(t, d["x"], d["s"], d["i(vs)"]):
                # A state that has just ceased to exist still balances within the tolerance
                # for as long as the source takes to move by two tolerances.
                if any(abs(s - j) < 2e-6 + 2 * reltol * 1e-3 for j in jumps):
                    continue
                off = abs(x - between(times, states, s))
                if off > worst:
                    worst, when = off, s
                amps = max(amps, abs(-i - (vs - x) / 1e3))
            good = worst < min(20 * reltol * 4, 0.1) and amps < 20 * reltol * 2e-3 and given < 1e-3 and len(jumps) == 4
            return good, f"v(x) off by {worst:.3g} V at {when:.6g} s, i(vs) by {amps:.2g} A of what 1 kilohm carries"

        device = f"B1 x 0 I = v(x)/1k - 0.4m*(tanh((v(x)-1)/{width:g}) + tanh((v(x)-1.5)/{width:g}))\n"
        for step in ("40u", "2u"):
            for cap in ("", "C1 x 0 1f\n"):
                body = "Vs s 0 pwl(0 0 1m 4 2m 0)\nR1 s x 1k\n" + device + cap
                for r in (1e-2, 1e-3, 1e-4):
                    yield Case(f"{width * 1e3:g}mV step {step} {'1fF' if cap else 'no C'} {r:g}", body, f"tran {step} 2m", ["x", "s", "i(vs)"], r,
                               with_reltol(judge, r))


def race():
    """Two comparators, each of which turns the other off, released at one instant
    from the state in which both are off.  Nothing stores charge.  Each drives its
    node through a resistor, so with the same vanishing capacitance at both nodes
    the one with the smaller resistor is there first and wins, however little
    smaller: checked here by integrating that flow.  With tanh of 10 mV and of
    0.1 mV, and with a comparison, where the two outputs jump.

    And a ring of three such stages, started from 0 V with uic: with a capacitance
    at every node it turns for ever, so there is no state to report, and the only
    right outcome is a stop that says so."""
    def winner(ra, rb, width):
        f = lambda v: 0.5 - 0.5 * math.tanh(max(min((v - 0.5) / width, 300), -300))
        a = b = 0.0
        h = 0.002 * min(ra, rb)
        for _ in range(200000):
            # Heun's method is enough: only the end counts.
            da, db = (f(b) - a) / ra, (f(a) - b) / rb
            a1, b1 = a + h * da, b + h * db
            a, b = a + h / 2 * (da + (f(b1) - a1) / ra), b + h / 2 * (db + (f(a1) - b1) / rb)
            if abs(a - b) > 0.9:
                return (1.0, 0.0) if a > b else (0.0, 1.0)
        raise ArithmeticError("the flow does not decide")

    for kind, width in (("tanh 10mV", 10e-3), ("tanh 0.1mV", 0.1e-3), ("comparison", 0.0)):
        for ratio in (0.1, 0.5, 0.9, 0.99, 1.01, 1.1, 2.0, 10.0):
            want = winner(1e3 * ratio, 1e3, width or 1e-4)
            assert want == ((1.0, 0.0) if ratio < 1 else (0.0, 1.0))

            def judge(t, d, want=want):
                before = max(max(abs(a), abs(b)) for s, a, b in zip(t, d["a"], d["b"]) if s < 0.99e-6)
                after = max(max(abs(a - want[0]), abs(b - want[1])) for s, a, b in zip(t, d["a"], d["b"]) if s > 1.01e-6)
                return before < 0.01 and after < 0.01, f"a = {d['a'][-1]:.4g} V, b = {d['b'][-1]:.4g} V; off by {after:.3g} V after the release"

            stage = (lambda x: f"0.5 - 0.5*tanh((v({x})-0.5)/{width:g})") if width else (lambda x: f"(v({x}) > 0.5 ? 0 : 1)")
            body = f"B1 ca 0 V = time < 1u ? 0 : {stage('b')}\nB2 cb 0 V = time < 1u ? 0 : {stage('a')}\nRa ca a {1e3 * ratio:g}\nRb cb b 1k\n"
            # ngspice gets the release as an edge of 0.1 ps.
            ng_stage = (lambda x: f"0.5 - 0.5*tanh((v({x})-0.5)/{width:g})") if width else (lambda x: f"(v({x}) > 0.5 ? 0 : 1)")
            other = "Vg g 0 pulse(0 1 1u 1e-13 1e-13 1 2)\n" \
                    f"B1 ca 0 V = v(g)*({ng_stage('b')})\nB2 cb 0 V = v(g)*({ng_stage('a')})\nRa ca a {1e3 * ratio:g}\nRb cb b 1k\n"
            for r in ((1e-3, 1e-4) if width else (1e-3,)):
                yield Case(f"{kind} {ratio:g} {r:g}", body, "tran 10n 2u", ["a", "b"], r, judge, other)
    for width in (10e-3, 0.1e-3):
        for stages in (3, 5):
            names = [f"n{k}" for k in range(stages)]
            body = "".join(f"B{k} c{k} 0 V = 0.5 - 0.5*tanh((v({names[k - 1]})-0.5)/{width:g})\nR{k} c{k} {names[k]} {1 + k}k\n" for k in range(stages))
            for r in (1e-3, 1e-4):
                yield Case(f"ring of {stages} {width * 1e3:g}mV {r:g}", body, "tran 10n 1u uic", names, r,
                           lambda t, d: (False, "no state is a result: the ring turns for ever; n0 = " + f"{d['n0'][0]:.4g}..{d['n0'][-1]:.4g} V"))


def coils():
    """Two coils in series carrying 1.2 A, and a switch to ground between them that
    closes for 100 us: the first coil's current doubles, the second's dies in its
    10 ohm.  When the switch opens they must carry one current at once: their
    flux L1 i1 + L2 i2 stays, so i = (L1 i1 + L2 i2) / (L1 + L2), and the rest of
    the energy goes into the open switch, whose megohms see megavolts for
    picoseconds.  After that the current returns to 12 V / 10 ohm.  The truth is
    the circuit's own solution: two currents, a linear equation.  Judged at every
    point outside the 20 time constants after each change of the switch: both coil
    currents and the supply's, which is the first coil's, against 20 reltol of the
    largest; from 0.1 us later on the node between the coils, where a nanoampere
    between their currents is a volt, against 20 reltol of 12 V; and what the
    supply has delivered.  The spike itself and how it dies are not judged."""
    V, R2, RON, T1, T2 = 12.0, 10.0, 0.1, 1e-6, 101e-6
    for l2 in (0.1e-3, 1e-3, 10e-3):
        for roff in (1e6, 1e9):
            l1 = 1e-3
            # Closed: i1 rises towards V/RON, i2 stays 0 (the switch shorts the second coil's branch).
            # With the switch's resistance g to ground at the middle node x:
            #   l1 di1/dt = V - x,  l2 di2/dt = x - R2 i2,  x = r (i1 - i2).
            def solve(r, i1, i2, t, l2=l2):
                """Both currents after t seconds with r ohm from x to ground."""
                a, b, c, e = -r / l1, r / l1, r / l2, -(r + R2) / l2
                tr, det = a + e, a * e - b * c
                root_ = math.sqrt(tr * tr / 4 - det)
                lam = (tr / 2 + root_, tr / 2 - root_)
                # Steady state: 0 = A i + (V/l1, 0).
                s1, s2 = (-e * V / l1) / det, (c * V / l1) / det
                y1, y2 = i1 - s1, i2 - s2
                # Eigenvectors (b, lam - a).
                v = [(b, lam[0] - a), (b, lam[1] - a)]
                d = v[0][0] * v[1][1] - v[1][0] * v[0][1]
                k0, k1 = (y1 * v[1][1] - v[1][0] * y2) / d, (v[0][0] * y2 - y1 * v[0][1]) / d
                e0, e1 = math.exp(lam[0] * t) if lam[0] * t > -700 else 0.0, math.exp(lam[1] * t) if lam[1] * t > -700 else 0.0
                return s1 + k0 * e0 * v[0][0] + k1 * e1 * v[1][0], s2 + k0 * e0 * v[0][1] + k1 * e1 * v[1][1]

            def exact(t, roff=roff, solve=solve):
                # The run starts from rest with the switch open: 12 V across 10 ohm.
                start = solve(roff, 0.0, 0.0, 1.0)
                if t <= T1:
                    return start
                if t <= T2:
                    return solve(RON, *start, t - T1)
                return solve(roff, *solve(RON, *start, T2 - T1), t - T2)

            settle = 20 * (l1 + l2) / roff + 20 * 1e-12

            def judge(t, d, reltol, exact=exact, settle=settle, roff=roff):
                top = max(exact(T2)[0], exact(400e-6)[0])
                worst = when = node = 0.0
                for s, a, b, c, x in zip(t, d["i(l1)"], d["i(l2)"], d["i(v1)"], d["x"]):
                    if T2 <= s <= T2 + settle or T1 <= s <= T1 + settle:
                        continue
                    i1, i2 = exact(s)
                    off = max(abs(a - i1), abs(b - i2), abs(c + i1))
                    if off > worst:
                        worst, when = off, s
                    if not (T1 < s < T1 + settle + 1e-7 or T2 < s < T2 + settle + 1e-7):
                        node = max(node, abs(x - (RON if T1 < s <= T2 else roff) * (i1 - i2)) / 12)
                # The supply delivers the first coil's current.
                n = 40000
                charge = sum(exact(400e-6 * (k + 0.5) / n)[0] for k in range(n)) * 400e-6 / n
                taken = -trapezoid(t, d["i(v1)"])
                good = worst < 20 * reltol * top and abs(taken / charge - 1) < 20 * reltol and node < 20 * reltol
                return good, f"currents off by {worst / (reltol * top):.1f} reltol of {top:.3g} A at {when:.6g} s, v(x) by {node / reltol:.1f} of 12 V, supply charge by {abs(taken / charge - 1) / reltol:.1f} reltol"

            body = f"V1 s 0 12\nL1 s x 1m\nL2 x y {l2:g}\nR2 y 0 10\nS1 x 0 g 0 SW\n.model SW sw(vt=2.5 vh=0 ron=0.1 roff={roff:g})\n"
            for gate, tag in (("Bg g 0 V = (time > 1u && time < 101u) ? 5 : 0\n", "jump"), ("Vg g 0 pulse(0 5 1u 10n 10n 99.99u 1)\n", "edge 10ns")):
                if tag != "jump":
                    # The switch is thrown in the middle of the edge.
                    continue
                for r in (1e-2, 1e-3, 1e-4, 1e-5):
                    yield Case(f"L2={l2 * 1e3:g}mH roff={roff:g} {r:g}", body + gate, "tran 1u 400u", ["i(l1)", "i(l2)", "i(v1)", "x"], r,
                               with_reltol(judge, r), body + "Vg g 0 pulse(0 5 1u 1e-13 1e-13 100u 1)\n")


# Charges ----------------------------------------------------------------------

def caploop():
    """A source that jumps from 0 to 1 V at 1 us and to 0.2 V at 3 us, straight into
    capacitors: 1 nF to a node x that C2 and 1 megohm hold to ground, and with C0
    another 1 nF across the source itself.  x must jump by C1 / (C1 + C2) of each
    jump, as nothing else can move its charge in no time, and the source delivers
    its charge in no time as well.  Judged: v(x) at every point that is 1 ns away
    from a jump, within 20 reltol of its first jump; at the same points the source's
    current, which is what x sends through the megohm times C1 / (C1 + C2), within 20
    reltol of its largest there; and the charge that the source has
    delivered by 2 us and by the end, within 20 reltol of all that it moves, read
    from the record of its current: the behavioural source's own, or that of an
    ammeter behind it.  ngspice gets edges of 0.1 ps."""
    C1, R = 1e-9, 1e6
    for c2 in (100e-12, 1e-9, 10e-9):
        tau, k = R * (C1 + c2), C1 / (C1 + c2)

        def vx(t, k=k, tau=tau):
            if t <= 1e-6:
                return 0.0
            a = k * math.exp(-(min(t, 3e-6) - 1e-6) / tau)
            return a if t <= 3e-6 else (a - 0.8 * k) * math.exp(-(t - 3e-6) / tau)

        for c0 in (0.0, 1e-9):
            for meter in (False, True):
                sums = [(2e-6, c0 + C1 * (1 - vx(2e-6))), (5e-6, c0 * 0.2 + C1 * (0.2 - vx(5e-6)))]
                moved = 1.8 * (c0 + C1 * c2 / (C1 + c2))
                amps = "i(vm)" if meter else "i(b1)"

                def judge(t, d, reltol, vx=vx, sums=sums, moved=moved, amps=amps, k=k, tau=tau, sign=1.0 if meter else -1.0):
                    away = [n for n, s in enumerate(t) if abs(s - 1e-6) > 1e-9 and abs(s - 3e-6) > 1e-9]
                    worst = max(abs(d["x"][n] - vx(t[n])) for n in away) / k
                    flows = max(abs(sign * d[amps][n] * tau / C1 - vx(t[n])) for n in away) / k
                    good = worst < 20 * reltol and flows < 20 * reltol
                    said = f"v(x) off by {worst / reltol:.1f} reltol of {k:.3g} V, the current by {flows / reltol:.3g} of {C1 * k / tau:.3g} A"
                    for end, want in sums:
                        charge = sign * trapezoid(t, d[amps], hi=end)
                        off = abs(charge - want) / moved
                        good = good and off < 20 * reltol
                        said += f"; by {end * 1e6:g} us {charge:.4g} C for {want:.4g} C, off by {off / reltol:.3g} reltol of the {moved:.3g} C moved"
                    return good, said

                top = "s1" if meter else "s"
                rest = ("Vm s s1 0\n" if meter else "") + (f"C0 {top} 0 1n\n" if c0 else "") + f"C1 {top} x 1n\nC2 x 0 {c2:g}\nR1 x 0 1meg\n"
                body = "B1 s 0 V = time > 3u ? 0.2 : (time > 1u ? 1 : 0)\n" + rest
                other = "Vd d 0 pwl(0 0 1u 0 1.0000001u 1 3u 1 3.0000001u 0.2)\nB1 s 0 V = v(d)\n" + rest
                for r in (1e-2, 1e-3, 1e-4):
                    yield Case(f"C2={c2 * 1e9:g}nF{' C0' if c0 else ''}{' meter' if meter else ''} {r:g}", body, "tran 0.1u 5u", ["x", amps], r,
                               with_reltol(judge, r), other)


def uicfight():
    """Starts from given initial conditions that the circuit cannot have: a
    capacitor with another voltage than the source across it, capacitors in a
    loop with a source whose voltages do not add up, two capacitors in parallel
    with different voltages, a coil in series with a current source and another
    current, two coils in series with different currents.  The sources win, and
    what they do not decide the charges and fluxes do, which no time can change.
    Two starts that contradict nothing are there for comparison.  Judged: every
    recorded quantity at every point, the row at time 0 included, which holds
    the state just after the start, against 20 reltol of the largest value that the
    quantity takes on.  (The values given, and what they contradict, do not count for
    that: a voltage of 0.37 V may not be off by 20 reltol of the 1.2 V beside it.)"""
    e = math.exp
    w, tau = 2 * math.pi * 1e6, 1e-6
    wt = w * tau
    low = lambda t: (math.sin(w * t) - wt * math.cos(w * t) + wt * e(-t / tau)) / (1 + wt * wt)
    ramp = lambda t: 1 - 0.3 * e(-t / tau) if t <= 1e-6 else (1 - 0.3 * e(-1.0)) * e(-(t - 1e-6) / tau)
    variants = [
        ("C across V", "V1 a 0 1.2\nC1 a 0 1n ic=0.5\nR1 a b 1k\nC2 b 0 1n ic=0.2\n", "tran 0.05u 5u uic",
         {"a": (lambda t: 1.2, 1.2), "b": (lambda t: 1.2 - e(-t / 1e-6), 1.2), "i(v1)": (lambda t: -1e-3 * e(-t / 1e-6), 1e-3)}),
        ("C loop", "Vs s 0 1.2\nC1 s x 1n ic=0.5\nC2 x 0 2n ic=0.2\nR1 x 0 1meg\n", "tran 0.05u 5u uic",
         {"x": (lambda t: 1.1 / 3 * e(-t / 3e-3), 1.1 / 3), "i(vs)": (lambda t: -1e-9 * 1.1 / 3 / 3e-3 * e(-t / 3e-3), 1e-9 * 1.1 / 3 / 3e-3)}),
        ("C parallel", "C1 a 0 1n ic=1\nC2 a 0 3n ic=0\nR1 a 0 1meg\n", "tran 0.05u 5u uic",
         {"a": (lambda t: 0.25 * e(-t / 4e-3), 0.25)}),
        ("L behind I", "I1 0 a 1m\nL1 a b 1m ic=5m\nR1 b 0 1k\n", "tran 0.05u 5u uic",
         {"a": (lambda t: 1.0, 1.0), "b": (lambda t: 1.0, 1.0), "i(l1)": (lambda t: 1e-3, 1e-3)}),
        ("L series", "L1 a b 1m ic=1m\nL2 b 0 3m ic=5m\nR1 a 0 1k\n", "tran 0.2u 20u uic",
         {"a": (lambda t: -4 * e(-t / 4e-6), 4.0), "b": (lambda t: -3 * e(-t / 4e-6), 3.0),
          "i(l1)": (lambda t: 4e-3 * e(-t / 4e-6), 4e-3), "i(l2)": (lambda t: 4e-3 * e(-t / 4e-6), 4e-3)}),
        ("C free", "V1 a 0 pwl(0 1 1u 2 5u 2)\nC1 a b 1n ic=0.3\nR1 b 0 1k\n", "tran 0.05u 5u uic",
         {"b": (ramp, 1.0), "i(v1)": (lambda t: -1e-3 * ramp(t), 1e-3)}),
        ("C across sine", "V1 a 0 sin(0 1 1meg)\nC1 a 0 1n ic=0.5\nR1 a b 1k\nC2 b 0 1n\n", "tran 0.05u 5u uic",
         {"a": (lambda t: math.sin(w * t), 1.0), "b": (low, 1.0),
          "i(v1)": (lambda t: -(1e-9 * w * math.cos(w * t) + (math.sin(w * t) - low(t)) / 1e3), 1e-9 * w)}),
    ]
    for name, body, analysis, exact in variants:
        def judge(t, d, reltol, exact=exact):
            said, good = [], True
            for key, (f, size) in exact.items():
                first = abs(d[key][0] - f(0.0)) / (reltol * size)
                rest = max(abs(v - f(s)) for s, v in zip(t[1:], d[key][1:])) / (reltol * size)
                good = good and first < 20 and rest < 20
                said.append(f"{key} {first:.3g} at 0, {rest:.3g} after")
            return good, "off by, in reltol of the largest: " + "; ".join(said)

        for r in (1e-2, 1e-3, 1e-4, 1e-5):
            yield Case(f"{name} {r:g}", body, analysis, list(exact), r, with_reltol(judge, r))


def doubled(n, c2, edge):
    """A judge of 85 us of a voltage doubler: a clock of 5 V, low for 5 us and then high
    for 5 us, behind C1 = 1 nF; a diode from 5 V to the other end of C1, `top`, and one
    from there to `out`, where c2 hangs.  Both nodes start at 5 V, and the clock takes
    `edge` seconds up and down.  While a diode takes the charge of an edge from one
    capacitor C to another nothing else moves, so the voltage v across it follows
    C dv/dt = -Is (exp(v / n Vt) - 1), which has a closed form, and one state follows from
    another.  Judged at every row that is 0.1 us away from the beginning of the last edge:
    both nodes, against 20 reltol of 10 V, and the currents of the 5 V source and the
    clock, which are what the diode carries, against 20 reltol of 1 mA, which would move
    the charge of an edge in the time between two, and a quarter of what the diode carries
    then, as 0.2 n Vt across it make that of it.  Also the charge that both have
    delivered 0.1 us before the end of every half period, read from the records of their
    currents, against 20 reltol of all that each of them moves in the run.  Before the
    first edge nothing flows; ngspice's operating point at 1e-2 leaves 32 mV across a
    diode of n = 0.1, which then lets 0.25 mA through."""
    V, HALF, C1, volts = 5.0, 5e-6, 1e-9, n * VT

    def left(v0, c, s):
        """What is left of v0 across a diode that has discharged c for s seconds."""
        u0 = math.exp(-v0 / volts) if v0 / volts > -700 else math.inf
        return -volts * math.log(1 - (1 - u0) * math.exp(-IS * s / (c * volts)))

    def after(top, out, high, s):
        """Both nodes s seconds after an edge, from what they were before it."""
        if not high:
            return V - left(2 * V - top, C1, s), out
        v = left(top + V - out, C1 * c2 / (C1 + c2), s)
        new = (c2 * out + C1 * (top + V - v)) / (C1 + c2)
        return new + v, new

    def gives(top, a, high):
        """The charge that the clock has given when an edge has brought `top` to a; it lies
        on C1, and at a falling edge the 5 V source gives what the clock takes back."""
        return C1 * ((V if high else -V) - (a - top))

    # At each edge: the nodes before it, and what the 5 V source and the clock have given.
    top, out, supply, clock, moves = V, V, 0.0, 0.0, 0.0
    steps = []
    for k in range(1, 17):
        high = k % 2 == 1
        steps.append((k * HALF, top, out, high, supply, clock))
        a, b = after(top, out, high, HALF)
        gift = gives(top, a, high)
        top, out, supply, clock, moves = a, b, supply + (0.0 if high else -gift), clock + gift, moves + abs(gift)

    def judge(t, d, reltol):
        off = flows = q1 = q2 = given = moved = lo = 0.0
        for s, a, b, i1, i2 in zip(t, d["top"], d["out"], d["i(vdd)"], d["i(vm)"]):
            k = min(int(s / HALF), 16)
            x, y, i, high = V, V, 0.0, True
            if k:
                start, top, out, high, _, _ = steps[k - 1]
                if s - start < 0.1e-6:
                    continue
                x, y = after(top, out, high, s - start - edge)
                i = IS * math.expm1((x - y if high else V - x) / volts)
            off = max(off, abs(a - x), abs(b - y))
            flows = max(flows, max(abs(i1 + (0.0 if high else i)), abs(i2 - (i if high else -i))) / (20 * reltol * C1 * V / HALF + i / 4))
        for start, top, out, high, by1, by2 in steps:
            hi = start + HALF - 0.1e-6
            given, moved, lo = given - trapezoid(t, d["i(vdd)"], lo, hi), moved + trapezoid(t, d["i(vm)"], lo, hi), hi
            gift = gives(top, after(top, out, high, HALF - 0.1e-6)[0], high)
            q1, q2 = max(q1, abs(given - by1 + (0.0 if high else gift)) / supply), max(q2, abs(moved - by2 - gift) / moves)
        good = off < 20 * reltol * 2 * V and flows < 1 and q1 < 20 * reltol and q2 < 20 * reltol
        return good, f"voltages off by {off / (reltol * 2 * V):.3g} reltol of 10 V, a current between the edges by {flows:.3g} of what it may be, " \
                     f"charge of the 5 V source by {q1 / reltol:.3g} reltol, of the clock by {q2 / reltol:.3g} reltol of what it moved"
    return judge


def pump():
    """A voltage doubler: a clock of 5 V and 100 kHz behind 1 nF, a diode from 5 V
    to the capacitor's other end and one from there to the output's capacitor.
    Each edge of the clock moves charge through a diode in almost no time.  Judged by
    `doubled`.  The clock jumps, or it has edges of 10 ns; ngspice gets edges of 0.1 ps
    for the jumps."""
    for n in (1.0, 0.1, 0.01):
        for c2 in (10e-9, 1e-9):
            rest = f"Vdd vdd 0 5\nVm ck clk 0\nC1 clk top 1n\nD1 vdd top DI\nD2 top out DI\nC2 out 0 {c2:g}\n.model DI D(is=1e-9 n={n:g})\n"
            for edge in (0.0, 10e-9):
                judge = doubled(n, c2, edge)
                if edge:
                    body = other = "Vck ck 0 pulse(0 5 5u 10n 10n 4.99u 10u)\n" + rest
                else:
                    body = "B1 ck 0 V = (time - 10u*floor(time/10u)) > 5u ? 5 : 0\n" + rest
                    other = "Vck ck 0 pulse(0 5 5u 1e-13 1e-13 4.9999999u 10u)\n" + rest
                for r in (1e-2, 1e-3, 1e-4):
                    yield Case(f"n={n:g} C2={c2 * 1e9:g}nF {'edge 10ns' if edge else 'jump'} {r:g}", body, "tran 0.1u 85u",
                               ["top", "out", "i(vdd)", "i(vm)"], r, with_reltol(judge, r), other)


# Converters ---------------------------------------------------------------------

def last_periods(t, signal, level, count=5):
    """(start, end) of the last `count` periods of a signal that rises through `level`."""
    ups = crossings(t, signal, level)
    if len(ups) < count + 2:
        raise ValueError(f"only {len(ups)} periods")
    return ups[-count - 1], ups[-1]


def shortest_phase(t, signal, level):
    """The shortest time between two changes of a signal between its two states."""
    changes = sorted(crossings(t, signal, level) + falls(t, signal, level))
    return min(b - a for a, b in zip(changes, changes[1:]))


def regulated(reltol, high, swing):
    """What a regulator that switches at `high` and `swing` below it may be off by:
    (its two levels in parts of `high`, its times and charges in parts of themselves).
    Every period starts afresh at a threshold, so errors do not add up from one to the
    next, and a level may be off by two tolerances, not by twenty.  A time may be off by
    20 reltol, or by what one tolerance of the voltage at each of the two levels does to
    it.  That is much where the swing is small: a tolerance of 1e-3 of 9.2 V is a tenth
    of a ripple of 0.1 V, and the period then counts within 18 % only.  No run can be
    asked for more at that tolerance."""
    return 2 * reltol, reltol * max(20.0, 2 * high / swing)


def _hbuck(ripple, n):
    """(the circuit, the time at which the switch first opens, the period, the judge) of
    a buck converter whose controller stores nothing: 12 V, a switch of 10
    milliohm, a diode, 100 uH and 4 ohm, and a comparator that turns the switch
    off when the load's voltage reaches 9.2 V and on again when it has fallen by
    the ripple asked for.  The comparator is a comparison whose threshold
    depends on its own output, so it has two states and jumps between them.
    Started from 0 A with uic, as it has no operating point.  The coil's current
    follows L di/dt = 12 V - 4.01 ohm i with the switch on and
    L di/dt = -(4 ohm i + the diode's drop) with it off, which gives both times.
    Judged over the last 5 periods: the period, the two levels between which the
    coil's current moves, and the charge taken from the 12 V source, within the
    limits of `regulated`.  Over the whole run: the switch changes twice per period and
    never again within half of the shorter phase, as the comparator has hysteresis and
    nothing is there that could make it return; the coil's current rises as it must
    until the switch first opens, and stays between the levels from then on; and at
    every row the load's voltage, the comparator's output and the supply's current are
    what the coil's current and the state of the switch say, within 20 reltol."""
    L, R, RON, HI, volts = 100e-6, 4.0, 10e-3, 9.2, n * VT
    top, tau = 12 / (R + RON), L / (R + RON)
    hi, lo = HI / R, (HI - ripple) / R
    on = tau * math.log((top - lo) / (top - hi))
    off = L * simpson(lambda i: 1 / (R * i + drop(i, volts)), lo, hi, 400)
    charge = top * on - tau * (hi - lo)
    first = tau * math.log(top / (top - hi))

    def judge(t, d, reltol):
        q, coil = d["q"], d["i(l1)"]
        a, b = last_periods(t, q, 2.5)
        time = abs((b - a) / 5 / (on + off) - 1)
        amps = [i for s, i in zip(t, coil) if a <= s <= b]
        levels = max(abs(max(amps) - hi), abs(min(amps) - lo)) / hi
        taken = abs(-trapezoid(t, d["i(vin)"], a, b) / (5 * charge) - 1)
        brief = shortest_phase(t, q, 2.5) / min(on, off)
        changes = sorted(crossings(t, q, 2.5) + falls(t, q, 2.5))
        rows = abs(changes[0] / first - 1)
        for s, state, i, load, supply in zip(t, q, coil, d["o"], d["i(vin)"]):
            rows = max(rows, abs(load / R - i) / hi)
            if s < 0.99 * first:
                rows = max(rows, abs(i + top * math.expm1(-s / tau)) / hi)
            elif s > changes[0]:
                levels = max(levels, (i - hi) / hi, (lo - i) / hi)
            if min(abs(s - c) for c in changes) > 0.01 * min(on, off):
                closed = state > 2.5
                rows = max(rows, abs(state / 5 - closed), abs(supply + closed * i) / hi)
        near, far = regulated(reltol, HI, ripple)
        good = time < far and taken < far and levels < near and rows < 20 * reltol and brief > 0.5
        return good, f"period off by {time / reltol:.3g} reltol, supply charge by {taken / reltol:.3g} (allowed {far / reltol:.0f}), levels by {levels / reltol:.3g} (2), " \
                     f"rows by {rows / reltol:.3g} (20); {len(changes)} changes of q, the shortest phase {brief:.2g} of what it should be"

    body = f"Vin in 0 12\nS1 in x q 0 SWB\nD1 0 x DF\nL1 x o 100u\nR1 o 0 4\nBq q 0 V = v(o) < (v(q) > 2.5 ? {HI:g} : {HI - ripple:g}) ? 5 : 0\n" \
           f".model SWB sw(vt=2.5 vh=0 ron=10m roff=1e9)\n.model DF D(is=1e-9 n={n:g})\n"
    return body, first, on + off, judge


def hbuck():
    """The converter of `_hbuck` with a ripple of 2, 0.5 and 0.1 V, in print steps of a
    fifth and a fiftieth of its period."""
    for ripple in (2.0, 0.5, 0.1):
        for n in (1.0, 0.01):
            body, first, period, judge = _hbuck(ripple, n)
            for step in (50, 5):
                for r in (1e-3, 1e-4):
                    yield Case(f"ripple {ripple:g}V n={n:g} T/{step} {r:g}", body, f"tran {period / step!r} {first + 12.5 * period!r} uic",
                               ["q", "o", "i(l1)", "i(vin)"], r, with_reltol(judge, r))


def relay():
    """A relay that interrupts its own coil: 12 V through its contact into 10 mH
    with 100 ohm, and a resistor across the coil that takes the current when the
    contact opens.  The contact opens when the coil carries 80 mA and closes at
    40 mA (or at 62 and 58 mA), so the circuit has no operating point and buzzes.
    With 125 kilohm across the coil its upper end goes to -10 kV for 55 ns.
    Both phases are exponentials with known ends.  Judged as in hbuck: over the last
    5 periods the period, the two levels of the coil's current and the charge taken from
    the supply within the limits of `regulated`, and the lowest voltage at the coil;
    over the whole run no phase of the contact that is shorter than half of the
    shorter one, the first rise of the current, the levels, and at every row the
    voltages at both ends of the coil and the supply's current, which follow from the
    coil's current and the contact's state, within 20 reltol."""
    L, R, CLOSED, OPEN = 10e-3, 100.0, 0.1, 1e9
    for rs in (1e3, 10e3, 125e3):
        for half in (2.0, 0.2):
            hi, lo = (6 + half) / R, (6 - half) / R

            def phase(contact, rs=rs):
                """(where the coil's current goes, its time constant, 1 / (contact * g))."""
                g = 1 / contact + 1 / rs
                return 12 / (contact * g) / (1 / g + R), L / (1 / g + R), 1 / (contact * g)

            (top, tau, part), (bottom, fast, _) = phase(CLOSED), phase(OPEN)
            on = tau * math.log((top - lo) / (top - hi))
            off = fast * math.log((hi - bottom) / (lo - bottom))
            period = on + off
            # The supply's current with the contact closed is (12 V - v(c)) / 0.1 ohm, and v(c) = (120 A - i) / g.
            charge = 120 * (1 - part) * on + part * (top * on - tau * (hi - lo))
            lowest = (12 / OPEN - hi) / (1 / OPEN + 1 / rs)
            first = tau * math.log(top / (top - hi))

            def judge(t, d, reltol, rs=rs, hi=hi, lo=lo, on=on, off=off, top=top, tau=tau, charge=charge, lowest=lowest, half=half, first=first):
                c, coil = d["c"], d["i(l1)"]
                a, b = last_periods(t, c, 6.0)
                time = abs((b - a) / 5 / (on + off) - 1)
                amps = [i for s, i in zip(t, coil) if a <= s <= b]
                levels = max(abs(max(amps) - hi), abs(min(amps) - lo)) / hi
                low = abs(min(v for s, v in zip(t, c) if a <= s <= b) / lowest - 1)
                taken = abs(-trapezoid(t, d["i(vs)"], a, b) / (5 * charge) - 1)
                brief = shortest_phase(t, c, 6.0) / min(on, off)
                changes = sorted(crossings(t, c, 6.0) + falls(t, c, 6.0))
                rows = abs(changes[0] / first - 1)
                for s, end, i, x, supply in zip(t, c, coil, d["x"], d["i(vs)"]):
                    rows = max(rows, abs(x / R - i) / hi)
                    if s < 0.99 * first:
                        rows = max(rows, abs(i + top * math.expm1(-s / tau)) / hi)
                    elif s > changes[0]:
                        levels = max(levels, (i - hi) / hi, (lo - i) / hi)
                    if min(abs(s - e) for e in changes) > 0.01 * min(on, off):
                        contact = CLOSED if end > 6 else OPEN
                        want = (12 / contact - i) / (1 / contact + 1 / rs)
                        rows = max(rows, abs(end - want) / max(12.0, abs(want)), abs(supply + (12 - want) / contact) / hi)
                near, far = regulated(reltol, 6 + half, 2 * half)
                good = time < far and taken < far and levels < near and low < 20 * reltol and rows < 20 * reltol and brief > 0.5
                return good, f"period off by {time / reltol:.3g} reltol, supply charge by {taken / reltol:.3g} (allowed {far / reltol:.0f}), " \
                             f"levels by {levels / reltol:.3g} (2), lowest voltage ({lowest:.4g} V) by {low / reltol:.3g}, rows by {rows / reltol:.3g} (20); " \
                             f"the contact's shortest phase {brief:.2g} of what it should be"

            body = f"Vs s 0 12\nS1 s c x 0 NC\nL1 c x 10m\nR1 x 0 100\nRs c 0 {rs:g}\n.model NC sw(vt=6 vh={half:g} ron=1e9 roff=0.1)\n"
            for step in (50, 5):
                for r in (1e-3, 1e-4):
                    yield Case(f"{rs / 1e3:g}k +-{half:g}V T/{step} {r:g}", body, f"tran {period / step!r} {first + 8.5 * period!r} uic",
                               ["c", "x", "i(l1)", "i(vs)"], r, with_reltol(judge, r))


def clampenergy():
    """What a clamp takes: 12 V across 1 mH and a switch of 0.1 ohm for 100 us, then
    the coil's 1.194 A go through a diode into a rail of 48 V, 400 V or 10 kV, and
    nothing at the node stores charge, so it jumps to the rail and back.  The
    diode's voltage per e-fold goes down to 1 uV.  While the diode conducts,
    L di/dt = 12 V - rail - the diode's drop, so the time it conducts and the charge
    that the rail takes are integrals over the current.  Judged, everything within 20
    reltol: the charge taken by the rail's source as its recorded current gives it,
    the time the diode conducts, the top of the clamp; and at every row the current of
    the coil and that of the rail's source, in parts of the 1.194 A, and the node, which
    is at the switch's drop, at the rail and the diode's drop, or at 12 V again: in parts
    of the rail while it is there and otherwise of 12 V.  The nanosecond after each jump
    is left out, and for the node the time by which the end of the clamp may be off."""
    L, RON, ROFF = 1e-3, 0.1, 1e9
    for rail in (48.0, 400.0, 10e3):
        for n in (1.0, 0.01, 1e-4, 4e-5):
            volts = n * VT
            coil = lambda t: 120 - (120 - 12 / ROFF) * math.exp(-(t - 1e-6) * RON / L)
            i1, leak = coil(101e-6), rail / ROFF
            charge = L * simpson(lambda i: (i - leak) / (rail - 12 + drop(i - leak, volts)), leak, i1, 4000)
            held = L * simpson(lambda i: 1 / (rail - 12 + drop(i - leak, volts)), leak, i1, 4000)
            # The current on its way down, in 1000 steps.
            down = [i1]
            for k in range(1000):
                down.append(rk4(lambda s, i, volts=volts: (12 - rail - drop(i - leak, volts)) / L, 0.0, down[-1], held / 1000))

            def judge(t, d, reltol, rail=rail, volts=volts, coil=coil, i1=i1, leak=leak, charge=charge, held=held, down=down):
                x = d["x"]
                amps = clamp = node = 0.0
                for s, v, i, r in zip(t, x, d["i(l1)"], d["i(vr)"]):
                    phase = (s - 101e-6) / held
                    k = min(int(phase * 1000), 999)
                    given = 0.0 if s <= 1e-6 else coil(s) if s <= 101e-6 else down[k] + (down[k + 1] - down[k]) * (phase * 1000 - k) if phase < 1 else 0.0
                    amps = max(amps, abs(i - given) / i1)
                    if 0 <= s - 1e-6 < 1e-9 or 0 <= s - 101e-6 < 1e-9:
                        continue
                    amps = max(amps, abs(r - max(given - leak, 0.0) * (0 < phase < 1)) / i1)
                    if abs(phase - 1) * held < 20 * reltol * held + 1e-9:
                        continue
                    if 0 < phase < 1:
                        clamp = max(clamp, abs(v - rail - drop(given - leak, volts)))
                    else:
                        node = max(node, abs(v - (RON * given if 1e-6 < s < 101e-6 else 12.0)) / 12)
                taken = abs(trapezoid(t, d["i(vr)"]) / charge - 1)
                left = next((s for s in falls(t, x, (rail + 12) / 2) if s > 101e-6), None)
                if left is None:
                    return False, "the clamp is never left"
                time = abs((left - 101e-6) / held - 1)
                peak = max(x) - rail - drop(i1, volts)
                most = 3 * volts + 20 * reltol * rail
                good = amps < 20 * reltol and taken < 20 * reltol and time < 20 * reltol and max(abs(peak), clamp) < most and node < 20 * reltol
                return good, f"currents off by {amps / reltol:.3g} reltol, rail's charge by {taken / reltol:.3g}, clamp time by {time / reltol:.3g}, " \
                             f"peak {peak:+.2g} V, clamp by {clamp:.2g} V, node elsewhere by {node / reltol:.3g} reltol of 12 V"

            rest = f"V1 s 0 12\nL1 s x 1m\nS1 x 0 g 0 SW\n.model SW sw(vt=2.5 vh=0 ron=0.1 roff=1e9)\nD1 x r DI\n.model DI D(is=1e-9 n={n:g})\nVr r 0 {rail:g}\n"
            for r in (1e-3, 1e-4):
                yield Case(f"{rail:g}V n={n:g} {r:g}", "Bg g 0 V = (time > 1u && time < 101u) ? 5 : 0\n" + rest, "tran 1u 300u",
                           ["x", "i(l1)", "i(vr)"], r, with_reltol(judge, r), "Vg g 0 pulse(0 5 1u 1e-13 1e-13 100u 1)\n" + rest)


def floor():
    """Two switches in series between 1 V and 1 kilohm with 1 fF.  A ramp closes
    the first when it passes 1 V, and opens the second when it passes 1 V + d, so
    the capacitor is charged for the time w that the ramp needs for d, and holds
    1 - exp(-w / 1.002 ps) of a volt after that.  w goes from nothing through
    parts and small multiples of the resolution of time (4096 rounding units of
    the time itself) up to a thousand million of them, at 1 us and at 1 ms.
    The capacitor starts empty (uic), and an open switch has 1e15 ohm.
    Judged: the capacitor's voltage at every row but those from the closing of the
    first switch to ten resolutions of the time after the opening of the second.  Two
    times closer than the resolution are one instant, says the contract of the engine,
    so w may be longer or shorter by one resolution: what then arrives is right, and
    beyond that 20 reltol of what the capacitor ends at and 20 uV are allowed, twenty
    times the least that a voltage may be off by.  So where w is less than a resolution
    a program may take the two events together or not; it may not find a longer w."""
    RC, LEAK = (1e3 + 2) * 1e-15, (1e15 + 1e3 + 1) * 1e-15
    for at in (1e-6, 1e-3):
        instant = RESOLUTION * at
        for parts in (0.0, 0.3, 0.9, 1.1, 3.0, 10.0, 1e3, 1e6, 1e9):
            d = parts * RESOLUTION
            w = d * at
            before = 1 - math.exp(-at / LEAK)
            least, after, most = (1 - (1 - before) * math.exp(-max(s, 0.0) / RC) for s in (w - instant, w, w + instant))
            end = 1 - (1 - after) * math.exp(-(at - w) / LEAK)

            def judge(t, data, reltol, end=end, at=at, w=w, least=least, most=most, instant=instant):
                off = 0.0
                for s, v in zip(t, data["c"]):
                    if s < at - instant:
                        off = max(off, abs(v + math.expm1(-s / LEAK)))
                    elif s > at + w + 10 * instant:
                        still = math.exp(-(s - at - w) / LEAK)
                        off = max(off, 1 - (1 - least) * still - v, v - 1 + (1 - most) * still)
                return off < 20 * (reltol * end + 1e-6), \
                    f"v(c) = {data['c'][-1]:.6g} V for {end:.6g} V, beyond one resolution of the time off by {off / (reltol * end + 1e-6):.3g} tolerances"

            body = f"Vr r 0 pwl(0 0 {2 * at!r} 2)\nVk k 0 {1 + d!r}\nVs s 0 1\nS1 s a r 0 SW\nS2 a b k r SW\nR1 b c 1k\nC1 c 0 1f\n" \
                   ".model SW sw(vt=0 vh=0 ron=1 roff=1e15)\n"
            body = body.replace("S1 s a r 0 SW", "S1 s a r one SW\nVone one 0 1")
            for r in (1e-3, 1e-4):
                yield Case(f"at {at:g}s {parts:g} instants {r:g}", body, f"tran {at / 50!r} {2 * at!r} uic", ["c"], r, with_reltol(judge, r))


# SKY130 -------------------------------------------------------------------------

def kit_head():
    return f'.lib "{KIT}" tt\n' + (HERE.parent / "referee/circuits/fets.inc").read_text() + "\n"


def skylatch():
    """Two SKY130 inverters that drive each other, held at 0.85 V + d/2 and
    0.85 V - d/2 until the run starts, and then let go.  The balance does not
    last: the difference grows until one node is at 1.8 V and the other at 0 V,
    the one that started higher at the top, after a time that grows with the
    logarithm of 1/d.  d goes from 100 mV down to 100 nV, with the transistors'
    own capacitances only or with 10 fF at each node.  The truth is ngspice with
    tight tolerances and steps of 1 ps at most.  With such steps Sumac finds the same
    moment within 0.01 %, and steps four times as short move both by less than 0.03 %.
    With steps of its own choice Sumac is early, by 2 % at most: its error control looks
    at the nodes and sees nothing of a difference that is smaller than their tolerance.
    Judged: which node wins, both voltages at the end, and the time at which they are
    0.9 V apart, within 20 reltol; and every row of both nodes, within 20 reltol of 1.8 V,
    as early or late as the decision may be, or a step."""
    head = kit_head()
    for d in (0.1, 1e-3, 1e-5, 1e-7):
        for cap in (0.0, 10e-15):
            body = "Vdd vdd 0 1.8\nXp1 a b vdd vdd pfet w=1.3 l=0.15\nXn1 a b 0 0 nfet w=0.65 l=0.15\n" \
                   "Xp2 b a vdd vdd pfet w=1.3 l=0.15\nXn2 b a 0 0 nfet w=0.65 l=0.15\n" \
                   + (f"Ca a 0 {cap:g}\nCb b 0 {cap:g}\n" if cap else "") + f".ic v(a)={0.85 + d / 2!r} v(b)={0.85 - d / 2!r}\n"
            analysis = "tran 10p 3n"

            def judge(t, data, reltol, body=body, analysis=analysis):
                try:
                    rt, rd = ngspice(head + body, "tran 10p 3n 0 1p", ["a", "b"], TIGHT, kit=True)
                except Stopped as e:
                    return False, f"no truth: {e}"
                apart = lambda ts, a, b: next(iter(crossings(ts, [x - y for x, y in zip(a, b)], 0.9)), None)
                want, got = apart(rt, rd["a"], rd["b"]), apart(t, data["a"], data["b"])
                if got is None:
                    return False, f"a = {data['a'][-1]:.4g} V, b = {data['b'][-1]:.4g} V at the end: not decided (ngspice with tight tolerances: after {want * 1e12:.1f} ps)"
                end = max(abs(data["a"][-1] - rd["a"][-1]), abs(data["b"][-1] - rd["b"][-1]))
                time = abs(got / want - 1)
                slack = max(20 * reltol * want, longest_step(analysis))
                row = max(distances(t, data[n], lambda s, n=n: between(rt, rd[n], s), 3e-9, slack)[1] for n in ("a", "b"))
                return end < 20 * reltol * 1.8 and time < 20 * reltol and row < 20 * reltol, \
                    f"decided after {got * 1e12:.2f} ps for {want * 1e12:.2f} ps: off by {time / reltol:.3g} reltol; end off by {end:.2g} V, a row by {row / reltol:.3g} reltol"

            for r in (1e-2, 1e-3, 1e-4):
                yield Case(f"d={d:g}V {'10fF' if cap else 'no C'} {r:g}", head + body, analysis, ["a", "b"], r, with_reltol(judge, r), kit=True)


def tgate():
    """A SKY130 transmission gate, both transistors on, between two ideal sources
    that jump: the left one to 1.8 V at 1 ns and back at 3 ns, the right one to
    0.9 V or 1.8 V at 2 ns, or together with the left one.  Nothing but the
    transistors' own capacitances stores charge, and they lie straight across
    the sources.  Between the jumps the gate carries what it carries at rest.
    The truth is ngspice with tight tolerances, edges of 1 ps and steps of
    0.05 ps at most.  Its trapezoidal rule keeps what the edges leave: at rest its
    currents alternate from step to step by up to 0.1 uA around the 1.8 pA that flow.
    So the truth at rest is the mean over the middle half of each of the four stretches
    (operating points of the same gate give the same to four digits).  Judged: the
    currents of both sources at every row in those halves, where a record that
    alternates is wrong, and the charge each has delivered by 2.5 ns and by the
    end, read from the record of its current, against all that it moved (half the
    step, or Gear's formula, moves these charges by less than 1e-4 of that)."""
    head = kit_head()
    for wn in (1.0, 10.0):
        for right in ("0.9", "1.8", "both"):
            gate = f"Vdd vdd 0 1.8\nVma sa a 0\nVmb sb b 0\nXn a vdd b 0 nfet w={wn:g} l=0.15\nXp a 0 b vdd pfet w={2 * wn:g} l=0.15\n"
            if right == "both":
                second, edges = "Bb sb 0 V = (time > 1n && time < 3n) ? 1.8 : 0\n", "Vb sb 0 pwl(0 0 1n 0 1.001n 1.8 3n 1.8 3.001n 0)\n"
            else:
                second, edges = f"Bb sb 0 V = time > 2n ? {right} : 0\n", f"Vb sb 0 pwl(0 0 2n 0 2.001n {right})\n"
            body = "Ba sa 0 V = (time > 1n && time < 3n) ? 1.8 : 0\n" + second + gate
            other = "Va sa 0 pwl(0 0 1n 0 1.001n 1.8 3n 1.8 3.001n 0)\n" + edges + gate
            calm = [(k * 1e-9 + 0.25e-9, k * 1e-9 + 0.75e-9) for k in range(4)]

            def judge(t, data, reltol, other=other):
                try:
                    rt, rd = ngspice(head + other, "tran 10p 4n 0 0.05p", ["i(vma)", "i(vmb)"], TIGHT, kit=True)
                except Stopped as e:
                    return False, f"no truth: {e}"
                rest = {k: [trapezoid(rt, rd[k], a, b) / (b - a) for a, b in calm] for k in ("i(vma)", "i(vmb)")}
                # Where both ends are at one voltage nothing flows but leakage: 1 uA is the least that counts.
                largest = max(1e-6, *(abs(i) for means in rest.values() for i in means))
                amps = max(max(abs(i - mean) for s, i in zip(t, data[k]) if a <= s <= b)
                           for k, means in rest.items() for (a, b), mean in zip(calm, means)) / largest
                said, good = [], amps < 20 * reltol
                for k in ("i(vma)", "i(vmb)"):
                    moved = trapezoid(rt, [abs(i) for i in rd[k]])
                    for end in (2.5e-9, 4e-9):
                        want, got = trapezoid(rt, rd[k], hi=end), trapezoid(t, data[k], hi=end)
                        good = good and abs(got - want) < 20 * reltol * moved
                        said.append(f"{k} by {end * 1e9:g} ns {got:.4g} C for {want:.4g} C ({abs(got - want) / (reltol * moved):.3g} reltol)")
                return good, f"currents at rest off by {amps / reltol:.3g} reltol of {largest:.3g} A; charge of " + "; ".join(said)

            for r in (1e-2, 1e-3, 1e-4):
                yield Case(f"w={wn:g}um {'together' if right == 'both' else 'to ' + right + 'V'} {r:g}", head + body, "tran 10p 4n",
                           ["i(vma)", "i(vmb)"], r, with_reltol(judge, r), head + other, kit=True)


# A current that no voltage shows -----------------------------------------------

def unseen():
    """A capacitor from a 1 V source to a node that another source raises by a
    step shaped like tanh.  The step is so small that no voltage tolerance
    notices it (1 uV, 10 uV), and the capacitor so large that the current is
    0.25 A at its peak all the same: C dV / (2 w) / cosh^2((t - t0) / w).  It
    comes after 1 ns of rest, with no corner of a source to announce it.
    Judged: the recorded current of the 1 V source, which flows into it, at every row
    against the closed form, in parts of the peak, and the charge that the record
    tells (straight lines between rows) against C dV."""
    for dv, c in ((1e-6, 1e-6), (1e-5, 1e-7)):
        for w in (2e-12, 20e-12, 200e-12):
            # The same charge in a longer time: the peak falls.
            peak = c * dv / (2 * w)
            body = f"V1 a 0 1\nC1 a x {c:g}\nB1 x 0 V = {dv:g}*(0.5+0.5*tanh((time-1n)/{w:g}))\n"

            def judge(t, d, reltol, w=w, peak=peak, charge=c * dv):
                def exact(s):
                    x = abs(s - 1e-9) / w
                    return 0.0 if x > 300 else peak / math.cosh(x) ** 2
                off = max(abs(a - exact(s)) for s, a in zip(t, d["i(v1)"])) / peak
                told = trapezoid(t, d["i(v1)"]) / charge - 1
                return off < 20 * reltol and abs(told) < 20 * reltol, \
                    f"current off by {off / reltol:.3g} reltol of its peak, charge by {told / reltol:+.3g} reltol, {len(t)} rows"

            for r in (1e-2, 1e-3, 1e-4, 1e-5):
                yield Case(f"{dv * 1e6:g}uV {c * 1e6:g}uF {w * 1e12:g}ps {r:g}", body, f"tran 0.2n {1e9 * (1e-9 + 20 * w) + 1:g}n", ["i(v1)"], r,
                           with_reltol(judge, r))


# The start of a wave -----------------------------------------------------------

def wavestart():
    """A sine source that starts 20 ns into the run, into a resistor, or into a
    divider whose tap is recorded.  Nothing stores charge, so every row is
    exact whatever the steps; what can go wrong is where the rows are.
    Judged: the record as a reader sees it, straight lines between rows,
    against the wave over its first five periods: the largest distance in
    parts of the amplitude, which may be 20 reltol or 5 %.  Later the steps may be as
    long as the print step, several periods, as the user has asked for them: from then on
    only the rows themselves are judged, which must lie on the wave within 2 reltol."""
    for freq in (1e9, 1e8):
        for step, stop in (("10n", "1u"), ("20n", "1u"), ("100n", "2u"), ("1u", "10u")):
            for tap in (False, True):
                load = "R1 a b 1k\nR2 b 0 1k\n" if tap else "R1 a 0 1k\n"
                node, part = ("b", 0.5) if tap else ("a", 1.0)
                body = f"V1 a 0 sin(0 1 {freq:g} 20n)\n" + load

                def judge(t, d, reltol, freq=freq, node=node, part=part):
                    count = 2000
                    worst = 0.0
                    for k in range(count + 1):
                        s = 20e-9 + 5 / freq * k / count
                        worst = max(worst, abs(between(t, d[node], s) - part * math.sin(2 * math.pi * freq * (s - 20e-9))))
                    worst /= part
                    first = next(s for s in t if s > 20e-9 * (1 + 1e-9))
                    row = max(abs(v / part - (math.sin(2 * math.pi * freq * (s - 20e-9)) if s > 20e-9 else 0.0)) for s, v in zip(t, d[node]))
                    return worst < max(20 * reltol, 0.05) and row < 2 * reltol, \
                        f"line off by {worst:.3g} of the amplitude, a row by {row:.2g}, first row {(first - 20e-9) * freq:.3g} periods after the start"

                for r in (1e-2, 1e-3, 1e-4):
                    yield Case(f"{freq / 1e6:g}MHz {step} {'tap' if tap else 'direct'} {r:g}", body, f"tran {step} {stop}", [node], r,
                               with_reltol(judge, r))


# A node that nothing holds back ----------------------------------------------------

def passing(amps):
    """Two controlled sources that bring a current into node 1 and take it out again."""
    return f"Vc c 0 1\nG1 0 1 c 0 {amps:g}\nG2 1 0 c 0 {amps:g}\n"


def balanced(law, leak, drive, lo, hi, allowed, node="1"):
    """A judge of a node at which nothing stores charge: at every row it must be, within
    `allowed` volts, where law(v) + leak * v has grown to drive(t), the current that comes
    in at that time.  lo and hi are volts that the node never reaches."""
    def judge(t, d):
        worst, when, count = 0.0, 0.0, 0
        for s, v in zip(t, d[node]):
            i = drive(s)
            off = abs(v - root(lambda x: law(x) + leak * x - i, lo, hi))
            count += off >= allowed
            if off > worst:
                worst, when = off, s
        return worst < allowed, f"{count} of {len(t)} rows off, the worst by {worst:.3g} V at {when:.7g} s"
    return judge


def ending(t):
    """5 mA up to 1 us, and nothing from 1 ns later on: pwl(0 5m 1u 5m 1.001u 0)."""
    return 5e-3 * min(max((1.001e-6 - t) / 1e-9, 0.0), 1.0)


def observed():
    """The clamp of `through`, 5 mA into 400 V that end within 1 ns while 1 or 10 A pass
    through its node, in company: a behavioural source that only reads the node, as the
    monitor of a gate driver does, or one that takes a nanoampere per volt from it; or
    10 A of load on the clamp's rail, beside which the clamp's own current is lost in
    the tolerance of the rail's source.  None of them has a say in where the node is.
    Nothing stores charge, so that is, at every instant, where the clamp, 1.6 megohm and
    the observer take what comes in: the root of one equation, found here.  Judged: the
    node at every row, the nanosecond included, within 20 reltol of 400 V, which is what
    `through` allows; a clamp that does not let go is off by 400 V."""
    RL = 1.6e6
    zener = "DZ 0 1 DZ\n.model DZ D(bv=400 ibv=1m is=1e-14 n=1)\n"
    rail = "D1 1 r DI\n.model DI D(is=1e-9 n=1)\nVr r 0 400\nI3 r 0 10\n"
    laws = {zener: lambda v: 1e-3 * math.exp(min((v - 400) / VT, 700.0)) - 1e-14 * math.expm1(-v / VT),
            rail: lambda v: IS * math.expm1(min((v - 400) / VT, 700.0))}
    for name, clamp, observer, takes in (("zener meter", zener, "B9 m 0 V = v(1)\nR9 m 0 1k\n", 0.0),
                                         ("zener leak", zener, "B9 1 0 I = 1e-9*v(1)\n", 1e-9),
                                         ("loaded rail", rail, "", 0.0),
                                         ("loaded rail meter", rail, "B9 m 0 V = v(1)\nR9 m 0 1k\n", 0.0),
                                         ("loaded rail leak", rail, "B9 1 0 I = 1e-9*v(1)\n", 1e-9)):
        for amps, r in ((1.0, 1e-3), (10.0, 1e-2), (10.0, 1e-3), (10.0, 1e-4)):
            body = passing(amps) + "I1 0 1 pwl(0 5m 1u 5m 1.001u 0)\nRL 1 0 1.6meg\n" + clamp + observer
            yield Case(f"{name} {amps:g}A {r:g}", body, "tran 10n 3u", ["1"], r,
                       balanced(laws[clamp], 1 / RL + takes, ending, -1.0, 402.0, 20 * r * 400))


def offset():
    """A clamp at 400 V that is written as an equation, as the output stage of a
    regulator's model is, and that carries a bias in the same equation:
    I = A + 1 nA (exp((v - 400 V) / e) - 1), while an ordinary source brings the A into the
    node.  Or the A passes beside the clamp, as in `through`: the same circuit.  5 mA more
    go into the node and end within 1 ns, or arrive as a pulse at 0.5 us and end at 1.5 us
    (exponential at 400 V and smooth-max at 12 V), and the clamp has to let go, although
    what it then loses is little beside A.  The truth and the limit are those of `observed`.
    In four more the node lets go to a voltage far larger than the one it was held at."""
    pulsed = lambda t: 5e-3 * min(max((t - 0.5e-6) / 1e-9, 0.0), max((1.501e-6 - t) / 1e-9, 0.0), 1.0)
    pulse_drive = "I1 0 1 pwl(0 0 0.5u 0 0.501u 5m 1.5u 5m 1.501u 0)\nRL 1 0 1.6meg\n"
    for n in (1.0, 0.01):
        e = n * VT
        law = lambda v, e=e: IS * math.expm1(min((v - 400) / e, 700.0))
        clamp = f"1e-9*(exp(min((v(1)-400)/{e!r}, 700)) - 1)"
        drive = "I1 0 1 pwl(0 5m 1u 5m 1.001u 0)\nRL 1 0 1.6meg\n"
        for place, amps in (("beside", 1.0), ("inside", 0.1), ("inside", 1.0), ("inside", 10.0)):
            body = passing(amps) + drive + f"B1 1 0 I = {clamp}\n" if place == "beside" else \
                f"I2 0 1 {amps:g}\n" + drive + f"B1 1 0 I = {amps:g} + {clamp}\n"
            for r in (1e-2, 1e-3):
                yield Case(f"n={n:g} {place} {amps:g}A {r:g}", body, "tran 10n 3u", ["1"], r,
                           balanced(law, 1 / 1.6e6, ending, -1.0, 402.0, 20 * r * 400))
                if place == "inside":
                    for method in ("gear", "trbdf2"):
                        yield Case(f"{method} n={n:g} inside {amps:g}A {r:g}",
                                   body + f".options method={method}\n", "tran 10n 3u", ["1"], r,
                                   balanced(law, 1 / 1.6e6, ending, -1.0, 402.0, 20 * r * 400),
                                   body + (".options method=gear\n" if method == "gear" else ""))
        if n == 0.01:
            # An RC that touches nothing else. Under --preset=fast it is what makes steps be drawn.
            body = "I9 0 9 1m\nR9 9 0 1k\nC9 9 0 1p\nI2 0 1 1\n" + drive + f"B1 1 0 I = 1 + {clamp}\n"
            yield Case(f"n={n:g} inside 1A beside an RC 0.001", body, "tran 10n 3u", ["1"], 1e-3,
                       balanced(law, 1 / 1.6e6, ending, -1.0, 402.0, 20 * 1e-3 * 400))
        pbody = f"I2 0 1 10\n" + pulse_drive + f"B1 1 0 I = 10 + {clamp}\n"
        for r in (1e-2, 1e-3):
            yield Case(f"pulse n={n:g} 10A {r:g}", pbody, "tran 10n 3u", ["1"], r,
                       balanced(law, 1 / 1.6e6, pulsed, -1.0, 402.0, 20 * r * 400))
            for method in ("gear", "trbdf2"):
                yield Case(f"{method} pulse n={n:g} 10A {r:g}",
                           pbody + f".options method={method}\n", "tran 10n 3u", ["1"], r,
                           balanced(law, 1 / 1.6e6, pulsed, -1.0, 402.0, 20 * r * 400),
                           pbody + (".options method=gear\n" if method == "gear" else ""))
    # The same with the reference moved: the node is held at 10 V and lets go towards -390 V.
    law = lambda v: IS * math.expm1(min((v - 10) / (0.01 * VT), 700.0))
    body = "Vm m 0 -390\nI2 m 1 1\nI1 m 1 pwl(0 5m 1u 5m 1.001u 0)\nRL 1 m 1.6meg\n" \
           f"B1 1 m I = 1 + 1e-9*(exp(min((v(1,m)-400)/{0.01 * VT!r}, 700)) - 1)\n"
    for r in (1e-2, 1e-3):
        yield Case(f"n=0.01 let go to -390 V {r:g}", body, "tran 10n 3u", ["1"], r,
                   balanced(law, 1 / 1.6e6, lambda t: ending(t) - 390 / 1.6e6, -391.0, 12.0, 20 * r * 400))
    # A clamp at 12 V, and a current that turns round and takes its node to -2100 V.
    law = lambda v: 1.0802e-11 * math.expm1(min((v - 12) / 0.118378e-3, 700.0))
    turning = lambda t: 7.63923e-3 - 9.931e-3 * min(max((t - 1e-6) / 2.33139e-9, 0.0), 1.0)
    body = "I1 0 1 pwl(0 7.63923m 1u 7.63923m 1.00233139u -2.29177m)\nR1 1 0 916253\nI2 0 1 10\n" \
           "B1 1 0 I = 10 + 1.0802e-11*(exp(min((v(1)-12)/0.118378m, 700)) - 1)\n"
    for r in (1e-2, 1e-3):
        yield Case(f"12 V let go to -2100 V {r:g}", body, "tran 10n 3u", ["1"], r,
                   balanced(law, 1 / 916253, turning, -2200.0, 14.0, 20 * r * 400))
    # With a capacitor at the node, which then runs down from 400 V through the resistor.
    left = lambda t: 400 * math.exp(-max(t - 1.000952e-6, 0.0) / (1.65e6 * 1.02e-12))
    def runs_down(t, d):
        off, when = max((abs(v - left(s)), s) for s, v in zip(t, d["1"]))
        return off < 20 * 1e-3 * 400, f"off by up to {off:.3g} V at {when:.7g} s"
    body = "I2 0 1 0.1\nI1 0 1 pwl(0 5m 1u 5m 1.001u 0)\nRL 1 0 1.65meg\nC1 1 0 1.02p\n" \
           "B1 1 0 I = 0.1 + 1e-9*(exp(min((v(1)-400)/0.26m, 700)) - 1)\n"
    yield Case("0.26 mV inside 0.1A, 1.02 pF 0.001", body, "tran 10n 3u", ["1"], 1e-3, runs_down)
    smooth_law = lambda v: 0.5 * ((v - 12) + math.sqrt((v - 12) ** 2 + 1e-6)) / 0.01
    smooth_body = "I2 0 1 1\nI1 0 1 pwl(0 0 0.5u 0 0.501u 5m 1.5u 5m 1.501u 0)\nRL 1 0 1meg\n" \
                  "B1 1 0 I = 1 + 0.5*((v(1)-12)+sqrt((v(1)-12)^2+1e-6))/10m\n"
    for r in (1e-2, 1e-3):
        yield Case(f"pulse smooth 1A {r:g}", smooth_body, "tran 10n 3u", ["1"], r,
                   balanced(smooth_law, 1 / 1e6, pulsed, -5.0, 14.0, 20 * r * 12))
        for method in ("gear", "trbdf2"):
            yield Case(f"{method} pulse smooth 1A {r:g}",
                       smooth_body + f".options method={method}\n", "tran 10n 3u", ["1"], r,
                       balanced(smooth_law, 1 / 1e6, pulsed, -5.0, 14.0, 20 * r * 12),
                       smooth_body + (".options method=gear\n" if method == "gear" else ""))


def stale():
    """A zener diode of 5, 48 or 400 V across a load, as it protects the output of a
    supply, and a slow sine of current that takes the node into breakdown and out of it
    three times, while 0.1 or 10 A pass through the node.  Nothing stores charge and
    nothing is sudden: 100 kHz, in steps of up to 150 ns.  The truth is the root of the
    node's equation at every row; judged within 20 reltol of the breakdown voltage, or
    50 mV.  A program that leaves the diode at the current it had is off by volts."""
    for rail, n, load in ((48.0, 0.1, 1e4), (48.0, 0.01, 1e4), (400.0, 0.1, 1e5), (5.0, 0.01, 1e5)):
        e, amp = n * VT, 1.5 * rail / load
        law = lambda v, rail=rail, e=e: 1e-3 * math.exp(min((v - rail) / e, 700.0)) - 1e-14 * math.expm1(min(-v / e, 700.0))
        drive = lambda t, amp=amp: amp * (0.9 + math.sin(math.tau * 1e5 * t))
        for amps in (0.1, 10.0):
            body = passing(amps) + f"I1 0 1 sin({0.9 * amp!r} {amp!r} 100k)\nRL 1 0 {load:g}\n" \
                f"DZ 0 1 DZ\n.model DZ D(bv={rail:g} ibv=1m is=1e-14 n={n:g})\n"
            for r in (1e-3, 1e-4):
                yield Case(f"{rail:g}V n={n:g} {amps:g}A {r:g}", body, "tran 150n 30u", ["1"], r,
                           balanced(law, 1 / load, drive, -rail - 10, rail + 10, max(20 * r * rail, 0.05)))


def creep():
    """Fourteen elements that a fuzzer found and nobody can make fewer: the clamp of a
    node at 61 V whose own 38 uA fall to nothing in 0.61 ms while another current passes
    through the node; its rail feeds a small capacitor to a filter that a pulse of 380 V
    drives; and a current source with corners 16 ps and 99 ps apart pushes into a voltage
    source.  Nothing stores charge at the clamped node, so its voltage is the root of its
    own equation at every row, as in `stale`; judged within 20 reltol of 61 V.
    But this family is about the end: a run of 5 ms has some 500 rows and is done in a
    hundredth of a second, or it creeps, and then it has to stop by itself and say so."""
    e = 0.1 * VT
    law = lambda v: 2.2e-11 * math.expm1(min((v - 61) / e, 700.0))
    drive = lambda t: 38e-6 * min(max((1.81e-3 - t) / 0.61e-3, 0.0), 1.0)
    body = "I1 0 n1 pwl(0 -0.86 0.00045 -0.86 0.00077 -0.53 0.0009 -0.53 0.000900000099 -0.00028 0.001020000099 -0.00028 " \
           "0.001078000099 -0.86 0.001150000099 -0.86 0.001450000099 -0.86 0.002140000099 -0.86 0.002140000115 -0.86)\n" \
           "V1 n1 0 -180\nI2 0 1 pwl(0 3.8e-05 0.0012 3.8e-05 0.00181 0 0.001891 0 0.001891041 0)\nR2 1 0 48meg\nD2 1 n3 DI2\nV3 n3 0 61\n" \
           + passing(0.61) + "V5 n5 0 pulse(0 380 25u 4.1p 33n 780u 1.1m)\nR4 n5 n6 1200\nC2 n6 0 4.1n\nC4 n6 0 3.3n\nC6 n3 n6 0.25n\n" \
           ".model DI2 D(is=2.2e-11 n=0.1)\n"
    for step in ("89u", "30u"):
        for r in (1e-2, 1e-3):
            yield Case(f"step {step} {r:g}", body, f"tran {step} 5m", ["1"], r, balanced(law, 1 / 48e6, drive, -1.0, 62.0, 20 * r * 61))


def kinkstart():
    """A current that is nothing until 0.43 ms and then grows by 18.8 A/s, through 3.3
    megohm, so the node falls by 62 V/us, until a diode to a rail of -180 V catches it
    2.9 us later: a precharge that runs into its clamp.  Nothing stores charge, and the
    longest step is 132 us.  Every row is exact, but the first step after the corner
    may stride over the kink, and then the line that a reader draws between two right
    rows is off by half the swing.  Judged as in `wavestart`: that line over the first
    20 us after the corner against the root of the node's equation, within 20 reltol or
    5 % of 180 V, and every row within 2 reltol of 180 V, or 2 mV."""
    BEGIN, RATE = 0.43e-3, 1.3e-3 / 69e-6
    drive = lambda t: -min(max(t - BEGIN, 0.0) * RATE, 1.3e-3)
    for n in (1.0, 0.01):
        e = n * VT
        where = lambda t, e=e: root(lambda v: v / 3.3e6 - 3.3e-12 * math.expm1(min((-180 - v) / e, 700.0)) - drive(t), -200.0, 1.0)
        curve = [(BEGIN + 1e-8 * k, where(BEGIN + 1e-8 * k)) for k in range(2001)]

        def judge(t, d, reltol, where=where, curve=curve):
            line = max(abs(between(t, d["1"], s) - v) for s, v in curve) / 180
            row = max(abs(v - where(s)) for s, v in zip(t, d["1"]))
            first = next(s for s in t if s > BEGIN * (1 + 1e-9))
            return line < max(20 * reltol, 0.05) and row < 2 * reltol * 180 + 2e-3, \
                f"line off by {line:.3g} of 180 V, a row by {row:.2g} V, first row {(first - BEGIN) * 1e6:.3g} us after the corner"

        body = f"I1 0 1 pwl(0 0 0.43m 0 0.499m -1.3m)\nR1 1 0 3.3meg\nD1 r 1 DI\nV1 r 0 -180\n.model DI D(is=3.3e-12 n={n:g})\n"
        for step, reltols in (("220u", RELTOLS), ("22u", (1e-2, 1e-3))):
            for r in reltols:
                yield Case(f"n={n:g} step {step} {r:g}", body, f"tran {step} 6.6m", ["1"], r, with_reltol(judge, r))


def tunnel():
    """The current of a device that conducts only in a narrow band of voltage, as a
    tunnel diode or both transistors of an inverter while its input passes the
    threshold: 1 mA / cosh^2((v - 0.5 V) / W).  A source ramps from 0 to 1 V in 100 us
    straight across it.  Nothing stores charge, every row is exact, and no voltage
    shows the peak, which lasts for W * 100 us; the longest step takes 20 mV.  A reader
    who asks what the supply gives reads the lines between the rows.  Judged as in
    `wavestart`: these lines against the peak in parts of 1 mA, 20 reltol or 5 %, and the
    charge that they tell against 2 mA W 100 us tanh(0.5 V / W), 20 reltol.  Peaks far
    narrower than the longest step are left out: only a shorter print step finds them."""
    T, TOP = 100e-6, 1e-3
    for w in (10e-3, 5e-3):
        peak = lambda t, w=w: TOP / math.cosh((t / T - 0.5) / w) ** 2
        charge = 2 * TOP * w * T * math.tanh(0.5 / w)

        def judge(t, d, reltol, w=w, peak=peak, charge=charge):
            i = [-v for v in d["i(v1)"]]
            at = [T * (0.5 + w * k / 100) for k in range(-1200, 1201)]
            line = max(abs(between(t, i, s) - peak(s)) for s in at) / TOP
            told = trapezoid(t, i) / charge - 1
            inside = sum(abs(s / T - 0.5) < 2 * w for s in t)
            return line < max(20 * reltol, 0.05) and abs(told) < 20 * reltol, \
                f"lines off by {line:.3g} of the peak, charge by {told / reltol:+.3g} reltol, {inside} of {len(t)} rows in the peak"

        for r in (1e-2, 1e-3, 1e-4):
            yield Case(f"W={w * 1e3:g}mV {r:g}", f"V1 a 0 pwl(0 0 100u 1)\nB1 a 0 I = 1m/cosh((v(a)-0.5)/{w:g})^2\n", "tran 2u 100u", ["i(v1)"], r,
                       with_reltol(judge, r))


def contradiction():
    """An enable passes 0.5 V at 1 ms, and from then on no state fits: a source that is at
    1 V while its own output is below 0.5 V, or a switch that shorts the node that closes
    it.  One wrong sign in a controller makes such a circuit.  Nothing at the node stores
    charge, so nothing gives it a frequency, and as with the rings of `race` the one
    right outcome is a stop that says so.  Alone, or beside a sine into an RC that has
    nothing to do with it and has steps to take.  The run ends 0.1 to 10 us after the
    contradiction begins.  A run that ends with exit code 0 is WRONG whatever it
    records: its last rows are states that the circuit cannot be in."""
    kinds = (("source", "B1 y 0 V = (v(en) > 0.5 && v(y) < 0.5) ? 1 : 0\nR1 y 0 1k\n"),
             ("switch", "R1 en y 1k\nS1 y 0 y 0 SW\n.model SW sw(vt=0.5 vh=0 ron=1 roff=1e9)\n"))

    def judge(t, d):
        late = [y for s, y in zip(t, d["y"]) if s > 1e-3]
        return False, f"no state is a result: {len(late)} rows after 1 ms, v(y) from {min(late):.3g} to {max(late):.3g} V"

    for kind, text in kinds:
        for beside, after, r in (("alone", 1, 1e-3), ("beside RC", 0.1, 1e-2), ("beside RC", 0.1, 1e-3), ("beside RC", 1, 1e-2),
                                 ("beside RC", 1, 1e-3), ("beside RC", 10, 1e-2)):
            more = "" if beside == "alone" else "V2 a 0 sin(0 1 1k)\nR2 a b 1k\nC2 b 0 100n\n"
            yield Case(f"{kind} {beside} +{after:g}us {r:g}", "Ven en 0 pwl(0 0 0.999m 0 1.001m 1)\n" + text + more,
                       f"tran 20u {1 + after / 1e3:g}m", ["y"], r, judge)


# Charges, one by one ------------------------------------------------------------------

def lag(points, tau):
    """A source made of straight lines through `points` (time, value) and what a lag of tau
    seconds, an RC or an LR, makes of it from rest.  Returns a function of the time that
    gives the source, how far the lag is behind it, and the slope of the source: at a
    corner the one after it, or with side=-1 the one before."""
    times, gaps, slopes = [s for s, _ in points], [0.0], []
    for (a, u), (b, v) in zip(points, points[1:]):
        slopes.append((v - u) / (b - a))
        gaps.append(gaps[-1] * math.exp(-(b - a) / tau) - slopes[-1] * tau * math.expm1(-(b - a) / tau))
    slopes.append(0.0)

    def at(t, side=1):
        k = max((bisect_right if side > 0 else bisect_left)(times, t) - 1, 0)
        s = t - times[k]
        return points[k][1] + slopes[k] * s, gaps[k] * math.exp(-s / tau) - slopes[k] * tau * math.expm1(-s / tau), slopes[k]
    return at


def corner(t, corners):
    """The corner of a source that a row is at, or None: closer than half the resolution of
    the time, 2048 rounding units."""
    k = bisect_left(corners, t)
    return next((c for c in corners[max(k - 1, 0):k + 1] if abs(t - c) <= 2 ** -41 * c), None)


def straight(points):
    """A judge of v1, a source made of straight lines, which has 1 nF straight across it
    and drives another 1 nF through 1 kilohm, from rest.  It carries C dv/dt, a step at
    every corner that no voltage shows, and what the resistor takes; both are closed forms.
    Judged: its current at every row, within 20 reltol of the peak, where at a corner
    either side is right; v(b), within 20 reltol of 1 V; and what the lines between the
    rows say that it has delivered by every row, within 20 reltol of all that its lines
    move.  The row at time 0 is left out: it holds the operating point, where nothing
    moves yet, and with it the line that leaves it."""
    C, R, at = 1e-9, 1e3, lag(points, 1e-6)
    corners = [s for s, _ in points]
    amps = lambda t, side=1: -(C * at(t, side)[2] + at(t, side)[1] / R)
    stored = lambda t: C * (2 * at(t)[0] - at(t)[1])
    peak = max(abs(amps(c, side)) for c in corners for side in (-1, 1))
    lines = sum(abs(stored(b) - stored(a)) for a, b in zip(corners, corners[1:] + [corners[-1] + 1e-3]))

    def judge(t, d, reltol):
        i, off, volts, charge, given = d["i(v1)"], 0.0, 0.0, 0.0, 0.0
        for k in range(1, len(t)):
            c = corner(t[k], corners)
            off = max(off, min(abs(i[k] - a) for a in ([amps(t[k])] if c is None else [amps(c, -1), amps(c, 1)])))
            volts = max(volts, abs(d["b"][k] - at(t[k])[0] + at(t[k])[1]))
            if k > 1:
                given -= (i[k - 1] + i[k]) / 2 * (t[k] - t[k - 1])
            charge = max(charge, abs(given - stored(t[k]) + stored(t[1])))
        good = off < 20 * reltol * peak and volts < 20 * reltol and charge < 20 * reltol * lines
        return good, f"i(v1) off by {off / (reltol * peak):.3g} reltol of its peak, v(b) by {volts / reltol:.3g}, charge by {charge / (reltol * lines):.3g} reltol of {lines:.3g} C, {len(t)} rows"
    return judge


def edges():
    """One edge of a clock after 100 us of rest: 0 to 1 V in 1 us, 10 ns, 1 ns or 1 ps,
    into 1 nF straight across the source and 1 kilohm into another 1 nF, as a driver sees
    its load.  Before the edge a step takes 3.8 us, or 1 us with the shorter print step.
    The edge lets the source's current jump from nothing to 1 mA, 0.1 A, 1 A or 1 kA, and
    the charge that the user reads is what the record holds between two rows there.
    Truth and limits: `straight`."""
    for edge, wide, steps in (("1u", 1e-6, ("10u",)), ("10n", 10e-9, ("10u",)), ("1n", 1e-9, ("10u", "1u")), ("1p", 1e-12, ("10u",))):
        judge = straight([(0.0, 0.0), (100e-6, 0.0), (100e-6 + wide, 1.0)])
        for step in steps:
            for r in RELTOLS:
                yield Case(f"edge {edge} step {step} {r:g}", f"V1 a 0 pulse(0 1 100u {edge} {edge} 1 2)\nC1 a 0 1n\nR1 a b 1k\nC2 b 0 1n\n",
                           f"tran {step} 190u", ["b", "i(v1)"], r, with_reltol(judge, r))


def pwlsine():
    """A sine of 1 MHz as a table of 8 or 128 points per period, as a measured or a
    generated wave is given, five periods long, into the load of `edges`.  The current
    of the source is a staircase with a step at every point of the table.  Truth and
    limits: `straight`."""
    for n in (8, 128):
        points = [(k / (n * 1e6), math.sin(math.tau * (k % n) / n)) for k in range(5 * n + 1)]
        judge = straight(points)
        table = " ".join(f"{a!r} {b!r}" for a, b in points)
        for r in (1e-3, 1e-4, 1e-5):
            yield Case(f"{n} points {r:g}", f"V1 a 0 pwl({table})\nC1 a 0 1n\nR1 a b 1k\nC2 b 0 1n\n", "tran 0.1u 5u", ["b", "i(v1)"], r,
                       with_reltol(judge, r))


def methods():
    """Settings of `caploop`, `pump` and `edges` with the other two formulas of
    integration, method=gear and method=trbdf2: the charge that a source delivers does not
    depend on how it is integrated.  Truths and limits are those of the three families.
    ngspice has no trbdf2 and runs these with its trapezoidal rule."""
    for method in ("gear", "trbdf2"):
        for family, setting, name in ((caploop, "C2=1nF", "caploop"), (caploop, "C2=1nF C0 meter", "caploop C0 meter"),
                                      (pump, "n=0.1 C2=1nF jump", "pump jump"), (pump, "n=0.1 C2=1nF edge 10ns", "pump edge 10ns"),
                                      (edges, "edge 10n step 10u", "edge 10n")):
            for c in family():
                if c.reltol > 5e-5 and c.name == f"{setting} {c.reltol:g}":
                    yield Case(f"{method} {name} {c.reltol:g}", c.body + f".options method={method}\n", c.analysis, c.saves, c.reltol, c.judge,
                               c.ng_body + (".options method=gear\n" if method == "gear" else ""))


def pump5():
    """The doubler of `pump` with diodes of n = 0.1 and 1 nF at the output, driven by a
    clock with edges of 1 ns or 10 ns, in print steps of 0.1 and 1 us, down to a
    tolerance of 1e-5.  Truth and limits: `doubled`."""
    rest = "Vdd vdd 0 5\nVm ck clk 0\nC1 clk top 1n\nD1 vdd top DI\nD2 top out DI\nC2 out 0 1n\n.model DI D(is=1e-9 n=0.1)\n"
    for edge in (1, 10):
        judge = doubled(0.1, 1e-9, edge * 1e-9)
        for step, reltols in (("0.1u", (1e-4,)), ("1u", (1e-3, 1e-4, 1e-5))):
            for r in reltols:
                yield Case(f"edge {edge}ns step {step} {r:g}", f"Vck ck 0 pulse(0 5 5u {edge}n {edge}n {5 - edge / 1000:g}u 10u)\n" + rest, f"tran {step} 85u",
                           ["top", "out", "i(vdd)", "i(vm)"], r, with_reltol(judge, r))


def charged(stored, cap, wave, slope, stop, corners=(), jumps=None):
    """A judge of the current of v1, a source that lies straight across a charge
    stored(v) which is no straight line, with the capacitance cap(v).  wave(t) is its
    voltage, slope(t, side) how fast that rises.  Judged at every row but the one at time
    0: the current -C(v) dv/dt within 20 reltol of its peak, where at a corner either side
    is right, and also at the last row before and the first after the voltage passes
    `jumps`; and the charge that the lines between the rows have delivered by then, against
    what is stored, within 20 reltol of all that moves in the run.  If the times at which
    the circuit was `solved` are given, only the currents there and at the corners are
    values, and the charge is still judged at every row."""
    fine = [stop * k / 5000 for k in range(5001)]
    peak = max(abs(cap(wave(s)) * slope(s, 1)) for s in fine)
    moves = sum(abs(stored(wave(b)) - stored(wave(a))) for a, b in zip(fine, fine[1:]))

    def judge(t, d, reltol, solved=None):
        i, off, charge, given = d["i(v1)"], 0.0, 0.0, 0.0
        for k in range(1, len(t)):
            c, v = corner(t[k], corners), wave(t[k])
            caps = [cap(v)]
            if jumps is not None:
                around = [wave(s) for s in t[k - 1:k + 2]]
                if min(around) <= jumps <= max(around):
                    caps = [cap(jumps - 1e-9), cap(jumps + 1e-9)]
            slopes = [slope(t[k], 1)] if c is None else [slope(c, -1), slope(c, 1)]
            if c is not None or solved is None or t[k] in solved:
                off = max(off, min(abs(i[k] + a * b) for a in caps for b in slopes))
            if k > 1:
                given -= (i[k - 1] + i[k]) / 2 * (t[k] - t[k - 1])
            charge = max(charge, abs(given - stored(v) + stored(wave(t[1]))))
        good = off < 20 * reltol * peak and charge < 20 * reltol * moves
        return good, f"i(v1) off by {off / (reltol * peak):.3g} reltol of its peak, charge by {charge / (reltol * moves):.3g} reltol of the {moves:.3g} C moved, {len(t)} rows"
    return judge


def varactor():
    """A junction capacitance, 1 nF at 0 V with a potential of 0.7 V, straight across a
    source that ramps from 0 to 5 V in 20 us or swings between 0.1 and 4.9 V at 100 kHz:
    the tuning diode of an oscillator, or what a driver sees of a power transistor.  Its
    charge is cjo vj / (1 - m) ((1 + v/vj)^(1 - m) - 1), so its current is known at
    every instant.  Truth and limits: `charged`."""
    for m in (0.5, 0.33):
        cap = lambda v, m=m: 1e-9 * (1 + v / 0.7) ** -m
        stored = lambda v, m=m: 0.7e-9 / (1 - m) * ((1 + v / 0.7) ** (1 - m) - 1)
        w = math.tau * 1e5
        waves = {"ramp": ("V1 a 0 pulse(0 5 10u 20u 20u 1 2)\n", "tran 1u 45u",
                          charged(stored, cap, lambda t: 5 * min(max((t - 10e-6) / 20e-6, 0.0), 1.0),
                                  lambda t, side: 2.5e5 if (10e-6 <= t < 30e-6 if side > 0 else 10e-6 < t <= 30e-6) else 0.0, 45e-6, (10e-6, 30e-6))),
                 "swing": ("V1 a 0 sin(2.5 2.4 100k)\n", "tran 0.5u 25u",
                           charged(stored, cap, lambda t: 2.5 + 2.4 * math.sin(w * t), lambda t, side: 2.4 * w * math.cos(w * t), 25e-6))}
        for name, (source, analysis, judge) in waves.items():
            for r in RELTOLS if m == 0.5 else (1e-3,):
                yield Case(f"{name} m={m:g} {r:g}", source + f"D1 0 a DV\n.model DV D(is=1e-14 cjo=1n vj=0.7 m={m:g})\n", analysis, ["i(v1)"], r,
                           with_reltol(judge, r), solved=True)


def capjump():
    """A charge of 1 nF v + 1 nF max(v - 0.5 V, 0): a capacitance that is 1 nF below
    0.5 V and 2 nF above, as the gate of a transistor is written in a simple model.
    Straight across a source that ramps or swings through 0.5 V the current jumps to
    twice its value at a moment that nothing announces; truth and limits: `charged`.
    Behind 1 kilohm the node follows the ramp first with 1 us and then with 2 us.
    Judged there: the node at every row, within 20 reltol of 1 V, the source's current at
    every row, within what such an error of the node makes of it, 20 reltol of 1 mA, and
    the charge that it has delivered by the end, within 20 reltol of what is stored then.
    The current itself is only 20 uA, so that at 1e-3 the charge alone judges it."""
    device, other = "B1 a 0 I = ddt(1n*v(a) + 1n*max(v(a)-0.5, 0))\n", "C1 a 0 q = '1n*v(a) + 1n*max(v(a)-0.5, 0)'\n"
    stored, cap = lambda v: 1e-9 * v + 1e-9 * max(v - 0.5, 0.0), lambda v: 2e-9 if v > 0.5 else 1e-9
    # The ramp starts at 10.37 us, so that no row of the print step meets the moment.
    BEGIN, END, w = 10.37e-6, 110.37e-6, math.tau * 97e3
    ramp = "pwl(0 0 10.37u 0 110.37u 1)\n"
    waves = {"ramp": ("V1 a 0 " + ramp, "tran 1u 120u",
                      charged(stored, cap, lambda t: min(max((t - BEGIN) / 100e-6, 0.0), 1.0),
                              lambda t, side: 1e4 if (BEGIN <= t < END if side > 0 else BEGIN < t <= END) else 0.0, 120e-6, (BEGIN, END), 0.5)),
             "swing": ("V1 a 0 sin(0.5 0.4 97k)\n", "tran 0.2u 30u",
                       charged(stored, cap, lambda t: 0.5 + 0.4 * math.sin(w * t), lambda t, side: 0.4 * w * math.cos(w * t), 30e-6, (), 0.5))}
    for name, (source, analysis, judge) in waves.items():
        for r in RELTOLS if name == "ramp" else (1e-2, 1e-3, 1e-4):
            yield Case(f"{name} {r:g}", source + device, analysis, ["i(v1)"], r, with_reltol(judge, r), source + other)

    # A node that a ramp of 10 kV/s pulls along with a lag of tau, `behind` volts behind it at s = 0.
    follow = lambda s, tau, behind: 1e4 * s + 1e4 * tau * math.expm1(-s / tau) - behind * math.exp(-s / tau)
    half = root(lambda s: follow(s, 1e-6, 0.0) - 0.5, 0.0, 100e-6)

    def node(t):
        s = min(t, END) - BEGIN
        if s <= 0:
            return 0.0
        # At `half` the node is at 0.5 V and the ramp is ahead of it.
        v = follow(s, 1e-6, 0.0) if s <= half else 1e4 * half + follow(s - half, 2e-6, 1e4 * half - 0.5)
        return v if t <= END else 1 - (1 - v) * math.exp(-(t - END) / 2e-6)

    def judge(t, d, reltol):
        off = max(abs(v - node(s)) for s, v in zip(t, d["a"]))
        amps = max(abs(i + (min(max((s - BEGIN) / 100e-6, 0.0), 1.0) - node(s)) / 1e3) for s, i in zip(t, d["i(v1)"])) / 1e-3
        charge = -trapezoid(t, d["i(v1)"]) / stored(node(t[-1])) - 1
        return max(off, amps, abs(charge)) < 20 * reltol, \
            f"v(a) off by {off / reltol:.3g} reltol of 1 V, i(v1) by {amps / reltol:.3g} reltol of 1 mA, charge by {charge / reltol:+.3g} reltol, {len(t)} rows"

    for r in (1e-3, 1e-4):
        yield Case(f"behind 1k {r:g}", "V1 s 0 " + ramp + "R1 s a 1k\n" + device, "tran 1u 200u", ["a", "i(v1)"], r, with_reltol(judge, r),
                   "V1 s 0 " + ramp + "R1 s a 1k\n" + other)


def twosrc():
    """A source that jumps from 0 to 1 V at 1 us and a second one that begins to ramp to
    1 V in 1 us at that same instant, or 1 ns later: a level shifter's two clocks.
    `loop`: each feeds 1 nF into a node that 1 megohm holds to ground, which jumps by
    half the step and then follows half the ramp.  `series`: the second sits on top of
    the first, across 1 nF and 1 kilohm into another 1 nF.  The circuits are linear, so
    the answers to the step and to the ramp add up, and both are closed forms.  Judged at
    every row that is 1 ns away from the jump: the node behind the two, within 20 reltol
    of 1 V, and the current of each source, within 20 reltol of the largest that it has
    besides the jump, where at a corner of the ramp either side is right.  And the charge
    that each source has delivered by 1.5 us and by the end, 5 us, within 20 reltol of
    the most that it has out at a time: that includes what the jump takes."""
    def answers(tau):
        """What a lag of tau seconds makes of a step at time 0, and of a ramp of 1 V in 1 us."""
        step = lambda s: -math.expm1(-s / tau) if s > 0 else 0.0
        climb = lambda s: (s + tau * math.expm1(-s / tau)) / 1e-6 if s > 0 else 0.0
        return step, lambda s: climb(s) - climb(s - 1e-6)

    line = lambda s: min(max(s / 1e-6, 0.0), 1.0)
    # How fast the ramp rises, before (side = -1) or after a corner.
    speed = lambda s, side: 1e6 if (0 <= s < 1e-6 if side > 0 else 0 < s <= 1e-6) else 0.0
    for late, begin in (("same instant", 1e-6), ("1ns later", 1.001e-6)):
        ramp = f"pwl(0 0 {begin!r} 0 {begin + 1e-6!r} 1)"
        circuits = {}
        # A high-pass takes what a low-pass leaves: half of each source reaches x.
        step, climb = answers(2e-3)
        x = lambda t, step=step, climb=climb, begin=begin: 0.5 * ((t > 1e-6) - step(t - 1e-6) + line(t - begin) - climb(t - begin))
        # x' = (r' - x / 1 ms) / 2, and each source brings 1 nF times how fast it leaves x behind.
        rise = lambda t, side, x=x, begin=begin: (speed(t - begin, side) - x(t) / 1e-3) / 2
        circuits["loop"] = (f"V2 r 0 {ramp}\nC1 s x 1n\nC2 r x 1n\nR1 x 0 1meg\n", "x", x,
                            {"i(b1)": (lambda t, x=x: 1e-9 * ((t > 1e-6) - x(t)), lambda t, side, rise=rise: -1e-9 * rise(t, side)),
                             "i(v2)": (lambda t, x=x, begin=begin: 1e-9 * (line(t - begin) - x(t)),
                                       lambda t, side, rise=rise, begin=begin: 1e-9 * (speed(t - begin, side) - rise(t, side)))})
        step, climb = answers(1e-6)
        y = lambda t, step=step, climb=climb, begin=begin: step(t - 1e-6) + climb(t - begin)
        both = (lambda t, y=y, begin=begin: 1e-9 * ((t > 1e-6) + line(t - begin) + y(t)),
                lambda t, side, y=y, begin=begin: 1e-9 * speed(t - begin, side) + ((t > 1e-6) + line(t - begin) - y(t)) / 1e3)
        circuits["series"] = (f"V2 t s {ramp}\nC0 t 0 1n\nR1 t y 1k\nC2 y 0 1n\n", "y", y, {"i(b1)": both, "i(v2)": both})
        for kind, (rest, node, exact, sources) in circuits.items():
            def judge(t, d, reltol, node=node, exact=exact, sources=sources, corners=(begin, begin + 1e-6)):
                away = [k for k, s in enumerate(t) if abs(s - 1e-6) > 1e-9]
                worst = max(abs(d[node][k] - exact(t[k])) for k in away) / reltol
                said = [f"v({node}) off by {worst:.3g} reltol of 1 V"]
                for name, (given, amps) in sources.items():
                    peak = max(abs(amps(5e-6 * k / 1000, 1)) for k in range(1001))
                    row = max(min(abs(d[name][k] + amps(corner(t[k], corners) or t[k], side)) for side in (-1, 1)) for k in away) / peak / reltol
                    moves = max(abs(given(5e-6 * k / 1000)) for k in range(1001))
                    charges = [abs(-trapezoid(t, d[name], hi=end) - given(end)) / moves / reltol for end in (1.5e-6, 5e-6)]
                    worst = max(worst, row, *charges)
                    said.append(f"{name} by {row:.3g} of {peak:.3g} A, its charge by {charges[0]:.3g} and {charges[1]:.3g}")
                return worst < 20, ", ".join(said)

            for r in (1e-2, 1e-3, 1e-4):
                yield Case(f"{kind} {late} {r:g}", "B1 s 0 V = time > 1u ? 1 : 0\n" + rest, "tran 0.1u 5u", [node, "i(b1)", "i(v2)"], r, with_reltol(judge, r),
                           "Vd d 0 pwl(0 0 1u 0 1.0000001u 1)\nB1 s 0 V = v(d)\n" + rest)


def cancel():
    """A node held at 0 V by an ammeter, 1 uF from it to a source that rises by 1 V/s and
    3 uF to one that falls by a third of that, from 300 V and -100 V, or from 3 V and
    -1 V: an integrator's summing node.  Each capacitor carries 1 uA and the ammeter
    nothing, although up to 300 uC lie on either side.  Elsewhere a clock of 100 MHz keeps
    the steps short, or there is none.  Judged over 100 ns: the charge that the ammeter's
    record tells, within 20 reltol of the 0.1 pC that each capacitor moves; and the
    number of rows, which may not be above 20000.  Some 2000 are enough, and a program
    that cuts its steps until the rounding of 300 V on a microfarad no longer shows is no
    use.  For the same reason a row of the ammeter may be off by what rounding makes of
    it, besides 20 reltol of 1 uA: a thousand times the 7e-20 C to which such a charge is
    known, over the step that ends there."""
    for volts, clock, reltols in ((300, True, (1e-2, 1e-3, 1e-4)), (300, False, (1e-4,)), (3, True, (1e-3, 1e-4)), (3, False, (1e-4,))):
        body = f"Vp p 0 pwl(0 {volts} 1 {volts + 1})\nVn n 0 pwl(0 {-volts / 3:.17g} 3 {-volts / 3 - 1:.17g})\nC1 a p 1u\nC2 a n 3u\nVm a 0 0\n" \
            + ("Vck c 0 pulse(0 1 0 1n 1n 4n 10n)\nRck c d 1k\nCck d 0 1p\n" if clock else "Rd d 0 1k\n")

        def judge(t, d, reltol, rounding=1000 * sys.float_info.epsilon * volts * 1e-6):
            i = d["i(vm)"]
            told = trapezoid(t, i) / 1e-13 / reltol
            row = max(abs(i[k]) / (reltol * 1e-6 + rounding / 20 / max(t[k] - t[k - 1], 1e-30)) for k in range(1, len(t)))
            return abs(told) < 20 and row < 20 and len(t) <= 20000, \
                f"charge of i(vm) {told:+.3g} reltol of what one capacitor moves, a row by {row:.3g} of the 20 that it may be off by, {len(t)} rows"

        for r in reltols:
            yield Case(f"{volts}V {'clock' if clock else 'no clock'} {r:g}", body, "tran 1n 100n", ["i(vm)"], r, with_reltol(judge, r), seconds=20)


# What is small first and counts later ---------------------------------------------------

def growth():
    """A latch in the moment of decision, made linear: two nodes, each with 1 pF and 10
    kilohm to a common supply, each pulled down by 0.2 mS times the voltage of the other.
    Their difference grows as exp(t / 10 ns), as (0.2 mS - 0.1 mS) / 1 pF is 1e8 per
    second, whatever their mean does.  It is 1 mV or 1 nV at first, far below every
    tolerance; the supply rests at 3 V, which holds the mean at 1 V, or rises to 3.6 V
    during the run, and the mean follows a third of it with 1 pF / 0.3 mS = 3.3 ns.  When
    the difference is large it says when the latch decides.  Judged at the rows, so that
    no line between them enters: where the difference is between ten times what it was
    and 0.1 V its logarithm tells how long that took, which may be off by 20 reltol of
    that time.  At every row the mean, and the difference as early or late as that, are
    within 20 reltol of 1 V.  A program that asks each step only for its own error does
    not see how that grows.  Then nothing but the print step limits its steps, and it is
    off by the same 0.2 % from 1 mV, in steps of 1.5 ns, and 1.5 % from 1 nV, in steps of
    4.3 ns, at every tolerance."""
    RATE = 1e8
    for d in (1e-3, 1e-9):
        stop = math.log(0.1 / d) / RATE + 30e-9
        for mean, drive in (("rest", "Vc c 0 3\n"), ("rising", f"Vc c 0 pwl(0 3 {stop!r} 3.6)\n")):
            def judge(t, data, reltol, d=d, supply=lag([(0.0, 3.0), (stop, 3.0 if mean == "rest" else 3.6)], 1e-12 / 0.3e-3)):
                worst, row, count = 0.0, 0.0, 0
                for s, a, b in zip(t, data["a"], data["b"]):
                    volts, behind, _ = supply(s)
                    low, high = (d * math.exp(s * RATE * (1 + side * 20 * reltol)) for side in (-1, 1))
                    row = max(row, abs((a + b) / 2 - (volts - behind) / 3), low - a + b, a - b - high)
                    if 10 * d < a - b < 0.1:
                        off, count = s * RATE / math.log((a - b) / d) - 1, count + 1
                        worst = max(worst, off, key=abs)
                return count > 0 and max(abs(worst), row) < 20 * reltol, \
                    f"the difference is off by {worst / reltol:+.3g} reltol of the time it took ({count} of {len(t)} rows), a row by {row / reltol:.3g} reltol of 1 V"

            body = drive + "Ra c a 10k\nRb c b 10k\nG1 a 0 b 0 0.2m\nG2 b 0 a 0 0.2m\nCa a 0 1p\nCb b 0 1p\n" \
                           f".ic v(a)={1 + d / 2!r} v(b)={1 - d / 2!r}\n"
            for r in (1e-3, 1e-4):
                yield Case(f"d={d:g}V {mean} {r:g}", body, f"tran 10n {stop!r} uic", ["a", "b"], r, with_reltol(judge, r))


def icstart():
    """A capacitor of 4.3 pF that starts at 1 V, and a current source that gives it 0.1 A
    for 0.2 ns, as a flash gives charge to a photodiode.  The pulse begins with the run
    or 1 ns later.  The start is given by .ic with uic, by .ic alone, or by ic= at the capacitor.
    The charge is the area of the pulse, 20.495 pC, so the node goes to 5.76628 V and
    falls from there with the 4.3 s of 1e12 ohm.  Judged: the row at time 0 within 20
    reltol of the 1 V that was given, and every other row against the area under the pulse
    by then, within 20 reltol of 5.77 V.  A charge that is lost at the start is lost for
    good, and how much may depend on the print step: 100 us or 1 us."""
    C, tau = 4.3e-12, 4.3
    for begin in (0.0, 1e-9):
        pulse = [(begin, 0.0), (begin + 1e-13, 0.1), (begin + 2e-10, 0.1), (begin + 2.1e-10, 0.0)]

        def exact(t, pulse=pulse):
            charge = 0.0
            for (a, i), (b, j) in zip(pulse, pulse[1:]):
                if t > a:
                    s = min(t, b) - a
                    charge += (i + (j - i) * s / (b - a) / 2) * s
            return 1 + charge / C - (t / tau if t < 1e-8 else -math.expm1(-t / tau)) * (1 + charge / C)

        def judge(t, d, reltol, exact=exact):
            first = abs(d["a"][0] - exact(t[0]))
            off = max(abs(v - exact(s)) for s, v in zip(t, d["a"]))
            return first < 20 * reltol and off < 20 * reltol * 5.77, f"v(a) = {d['a'][0]:.6g} V at {t[0]:.3g} s, then off by {off / reltol / 5.77:.3g} reltol of 5.77 V"

        source = "I1 0 a pwl(" + ("0 0 " if begin else "") + " ".join(f"{s!r} {i:g}" for s, i in pulse) + ")\n"
        for given, start, uic in (("ic uic", ".ic v(a)=1\n", " uic"), ("ic", ".ic v(a)=1\n", ""), ("ic= uic", "", " uic")):
            body = source + f"C1 a 0 4.3p{' ic=1' if not start else ''}\nR1 a 0 1e12\n" + start
            for step in ("100u", "1u") if begin == 0 else ("100u",):
                for r in (1e-3, 1e-4) if given == "ic uic" and step == "1u" else (1e-3,):
                    yield Case(f"{'later' if begin else 'at 0'} {given} step {step} {r:g}", body, f"tran {step} 1m{uic}", ["a"], r, with_reltol(judge, r))


# Coils that let go, and rings ------------------------------------------------------------

def coilstop():
    """A buck stage whose coil runs backwards when its switch opens: 8.9 V, 0.19 ohm of
    switch, 2.8 uH to an output that goes from 0 to 20 V at 100 ns.  The coil's current
    rises to 0.317 A, falls, turns over and is at -5 to -118 mA when the switch opens.
    The open switch has 710 megohm, so the current is gone within 30 fs, after a spike of
    up to megavolts that no diode catches, as the one that is there looks the other way.
    From then on the coil carries 16 nA and the diode nothing.  Until then the current
    has a closed form, that of an LR behind straight lines.  Judged: the coil's current at
    every row, within 20 reltol of 0.317 A.  Within the time in which the gate passes 20
    reltol of its 5 V, 0.4 ps at 1e-3, and these 30 fs, it may be anything between what
    it was and nothing, but not beyond.  And the switch's node: 8.9 V less the switch's
    drop until then, and from 0.1 ns after the opening on 20 V, within 20 reltol of 20 V."""
    L, RON = 2.8e-6, 0.19
    drive = lag([(0.0, 0.0), (1e-9, 8.9), (100e-9, 8.9), (101e-9, -11.1)], L / RON)
    coil = lambda t: (drive(t)[0] - drive(t)[1]) / RON
    peak = max(coil(1e-12 * k) for k in range(90000, 110000, 10))
    for opens in (181.51, 183.01, 185.01, 190.01, 210.01):
        at = opens * 1e-9

        def judge(t, d, reltol, at=at):
            amps, volts, slack = 0.0, 0.0, 20 * reltol * 20e-12 + 3e-14
            for s, i, x in zip(t, d["i(l1)"], d["x"]):
                here = [coil(min(s, at))] * (s < at + slack) + [-1.6e-8] * (s > at - slack)
                amps = max(amps, i - max(here), min(here) - i)
                if s < at - slack:
                    volts = max(volts, abs(x - min(s / 1e-9, 1.0) * 8.9 + RON * coil(s)))
                elif s > at + 1e-10:
                    volts = max(volts, abs(x - 20))
            after = [i for s, i in zip(t, d["i(l1)"]) if s > at + slack]
            return amps < 20 * reltol * peak and volts < 20 * reltol * 20, \
                f"i(l1) off by {amps / reltol / peak:.3g} reltol of {peak:.3g} A, up to {max(after) * 1e3:.3g} mA after {coil(at) * 1e3:.3g} mA were cut off, v(x) by {volts / reltol / 20:.3g} reltol of 20 V"

        body = f"V1 s 0 pwl(0 0 1n 8.9)\nV2 g 0 pulse(5 0 {opens - 0.01:.2f}n 20p 20p 1 2)\nS1 s x g 0 SW\nD1 0 x DI\nL1 x o 2.8u\nV3 o 0 pwl(0 0 100n 0 101n 20)\n" \
               ".model SW sw(vt=2.5 vh=0 ron=0.19 roff=710meg)\n.model DI D(is=9.9e-11 n=0.01)\n"
        for r in (1e-2, 1e-3, 1e-4) if opens == 183.01 else (1e-2, 1e-3):
            yield Case(f"at {coil(at) * 1e3:.3g}mA {r:g}", body, f"tran 0.52n {opens + 40:g}n", ["i(l1)", "x"], r, with_reltol(judge, r))


def ringphase():
    """1 mH and 1 nF behind a source that steps up by 1 V in 10 ns, and again a number of
    periods later: a resonant converter, or a filter that a clock hits.  Nothing damps
    the ring.  How high it goes after the second step depends on where in its period
    that finds it: 10.25 periods later the two rings add to 1.41 V around 2 V, 10.5
    periods later they cancel.  So an error of the period that is small by itself, and
    grows from period to period, comes out as a wrong height.  The answer to a ramp of a
    volt in Tr seconds is 1 - A cos(w (t - its middle)) with A = sin(w Tr/2) / (w Tr/2),
    and the two add up.  With Z = sqrt(L/C) = 1 kilohm the voltage from the ring's centre
    and Z i are the two coordinates of a point that goes round in a circle, so every row
    can be judged and it does not matter whether one meets a crest: where the point is,
    within 20 reltol of the highest voltage, as early or late as 20 reltol of the time
    since the first step.  That is generous to the period and not to the height that
    follows from it, which is the point: a program whose period is 4 reltol too long
    passes with the first ring and is 50 reltol too high after a second step 10.25 periods
    later.  But a period that is right within one reltol passes everywhere.  It makes up to
    33 reltol of the height after 10.5 periods and 41 after 30.25, and there that is the
    limit."""
    RISE, BEGIN, w, z = 10e-9, 10e-6, 1e6, 1e3
    share = math.sin(w * RISE / 2) / (w * RISE / 2)
    for apart in (2.25, 10.25, 10.5, 30.25):
        second = BEGIN + apart * math.tau / w
        height = 2 * share * abs(math.cos(apart * math.pi))
        stop = second + 5.6 * math.tau / w

        # The angle of the ring is 0 at its lowest voltage, in the middle of the first step
        # and, for the sum of the two, halfway to that of the second, or half a turn on.
        middle = second + RISE / 2 - apart * math.pi / w + (math.pi / w if math.cos(apart * math.pi) < 0 else 0.0)

        def judge(t, d, reltol, apart=apart, second=second, height=height, middle=middle):
            # The rings meet at an angle that is off by all the periods until then.
            most = max(abs(2 * share * abs(math.cos(apart * math.pi * (1 + e))) - height) for e in (-reltol, reltol))
            most = max(20.0, most / reltol / (2 + height))
            off = 0.0
            for s, v, i in zip(t, d["x"], d["i(l1)"]):
                if s <= BEGIN or BEGIN + RISE <= s <= second or s >= second + RISE:
                    u, a, start = (0, 0.0, 0.0) if s <= BEGIN else (1, share, BEGIN + RISE / 2) if s <= second else (2, height, middle)
                    x, y, angle, slack = u - v, z * i, w * (s - start), 20 * reltol * w * (s - BEGIN)
                    angle += min(max(math.remainder(math.atan2(y, x) - angle, math.tau), -slack), slack)
                    off = max(off, math.hypot(x - a * math.cos(angle), y - a * math.sin(angle)))
            return off < most * reltol * (2 + height), \
                f"the ring is off by {off:.3g} V = {off / reltol / (2 + height):.3g} reltol of {2 + height:.4g} V ({most:.3g} allowed), highest {max(d['x']):.4f} V, {len(t)} rows"

        body = f"V1 a 0 pwl(0 0 {BEGIN!r} 0 {BEGIN + RISE!r} 1 {second!r} 1 {second + RISE!r} 2)\nL1 a x 1m\nC1 x 0 1n\n"
        for r in (1e-2, 1e-3, 1e-4):
            yield Case(f"{apart:g} periods {r:g}", body, f"tran 1u {stop!r}", ["x", "i(l1)"], r, with_reltol(judge, r))


def bridgeonset():
    """A sine of 10 V and 42.9 kHz into four diodes, and 2.2 or 22 nF with 2.5 kilohm
    behind them: the input of a converter or a detector.  In every half period the bridge
    begins to conduct where the sine passes what the capacitor has kept, within some ten
    nanoseconds, and the source's current then rises to 6.7 mA, or 30 mA with 22 nF (59 in
    the first half period), and no higher.  All four diodes are equal, so the source's
    ends lie equally far from the middle of the load and one equation is left,
    C dv/dt = 2 Is (exp(-v / 2 Vt) cosh(vs / 2 Vt) - 1) - v / R, and the source gives
    2 Is exp(-v / 2 Vt) sinh(vs / 2 Vt).  Integrated here in steps of 2 ns, and steps of 4
    ns give the same.  With two ammeters in the bridge the circuit is the same.  Judged:
    the source's current within 20 reltol of its peak at every point, and at every row the
    load's voltage within 20 reltol of 10 V, both as early or late as 20 reltol of 1 / w, the
    time in which the sine passes 20 reltol of its height; and by the lines between all rows
    the charge that the source moves in each half period, within 20 reltol."""
    IS1, e, w, HALF = 1e-12, 2 * VT, math.tau * 42.9e3, 0.5 / 42.9e3
    source = lambda t: 10 * math.sin(w * t)
    for c, stop in ((2.2e-9, 70e-6), (22e-9, 70e-6)):
        diodes = lambda u, v: IS1 * math.exp((abs(u) - v) / e)
        rate = lambda t, v, c=c: (diodes(source(t), v) * (1 + math.exp(-2 * abs(source(t)) / e)) - 2 * IS1 - v / 2500) / c
        n = round(stop / 2e-9)
        vs, v = [0.0], 0.0
        for k in range(n):
            v = rk4(rate, k * stop / n, v, stop / n)
            vs.append(v)
        ts = [k * stop / n for k in range(n + 1)]
        amps = [-math.copysign(diodes(source(t), v) * -math.expm1(-2 * abs(source(t)) / e), source(t)) for t, v in zip(ts, vs)]
        moved = [trapezoid(ts, amps, k * HALF, (k + 1) * HALF) for k in range(int(stop / HALF))]

        def judge(t, d, reltol, solved=None, ts=ts, vs=vs, amps=amps, moved=moved, stop=stop):
            slack = 20 * reltol / w
            low, top = min(amps), max(amps)
            peak = (top - low) / 2
            points = [k for k, s in enumerate(t) if solved is None or s in solved]
            row = distances([t[k] for k in points], [d["i(v1)"][k] for k in points], lambda s: between(ts, amps, s), stop, slack)[1] * (top - low) / peak
            load = distances(t, d["p"], lambda s: between(ts, vs, s), stop, slack)[1] * max(vs) / 10
            charge = max(abs(trapezoid(t, d["i(v1)"], k * HALF, (k + 1) * HALF) / q - 1) for k, q in enumerate(moved))
            high = max(max(d["i(v1)"]) / top, min(d["i(v1)"]) / low)
            return max(row, load, charge) < 20 * reltol, f"i(v1) off by {row / reltol:.3g} reltol of {peak * 1e3:.3g} mA, its highest {high:.4g} of what it should be, v(p) by {load / reltol:.3g} reltol, a half period's charge by {charge / reltol:.3g}"

        for meters in (False, True):
            up, down = ("p1", "q") if meters else ("p", "0")
            body = f"V1 a b sin(0 10 42.9k)\nD1 a {up} DI\nD2 b p DI\nD3 0 a DI\nD4 {down} b DI\nR1 p 0 2.5k\nC1 p 0 {c:g}\n.model DI D(is=1e-12 n=1)\n" \
                + ("Vm1 p1 p 0\nVm2 0 q 0\n" if meters else "")
            for r in (1e-2, 1e-3, 1e-4) if (c < 1e-8) == meters else (1e-2, 1e-3):
                yield Case(f"{c * 1e9:g}nF {'ammeters ' if meters else ''}{r:g}", body, f"tran 2.6u {stop * 1e6:g}u", ["p", "i(v1)"], r, with_reltol(judge, r),
                           solved=True)


# When something happens --------------------------------------------------------------------

def fluxwindow():
    """Two events that are 10 to a million resolutions of the time apart, as in `floor`,
    with a coil in the place of the capacitor.  A ramp closes S1 when it passes 1 V, and
    opens S2 and closes S3 when it passes 1 V + d.  For the time w that it needs for d,
    100 V lie across 1 uH behind the 2 ohm of S1 and S2; then S3, 1 microohm, keeps the
    coil's current, which falls with 1 s.  That is how a glitch leaves its volt-seconds in
    a coil, and a second event that is taken together with the first leaves none, or far
    too many.  From then on the current is
    50 A (1 - exp(-2 ohm w / L)) exp(-(time since) 1 uohm / L), and before it is nothing.
    Judged as in `floor`, at every row but those between the first event and ten
    resolutions of the time after the second: within 20 reltol, and what one resolution
    of the time makes of it, of the current at the end, or 0.5 pA, as an open switch lets
    0.1 pA through."""
    L = 1e-6
    for at, parts, reltols in ((1e-3, 10, (1e-3,)), (1e-3, 1e3, (1e-3,)), (1e-3, 1e4, (1e-3,)), (1e-3, 1e5, (1e-3, 1e-4)), (1e-3, 1e6, (1e-3,)),
                               (1e-6, 10, (1e-3,)), (1e-6, 1e4, (1e-3,)), (1e-6, 1e5, (1e-3,))):
        k = 1 + parts * RESOLUTION
        w = (k - 1) * at
        exact = 50 * -math.expm1(-2 * w / L) * math.exp(-(at - w) * 1e-6 / L)

        def judge(t, d, reltol, at=at, w=w, exact=exact, parts=parts):
            off, last = 0.0, d["i(l1)"][-1]
            for s, i in zip(t, d["i(l1)"]):
                if s < at * (1 - RESOLUTION):
                    off = max(off, abs(i))
                elif s > at * (1 + 10 * RESOLUTION) + w:
                    off = max(off, abs(i - exact * math.exp((2 * at - s) * 1e-6 / L)))
            return off < (20 * reltol + 1 / parts) * exact + 5e-13, \
                f"i(l1) = {last:.5g} A for {exact:.5g} A, as after {last / exact * parts:.4g} resolutions of the time for {parts:g}; a row off by {off:.3g} A"

        body = f"Vr r 0 pwl(0 0 {2 * at!r} 2)\nVk k 0 {k!r}\nVs s 0 100\nVone one 0 1\nS1 s a r one SW\nS2 a b k r SW\nS3 b 0 r k SWL\nL1 b 0 1u\n" \
               ".model SW sw(vt=0 vh=0 ron=1 roff=1e15)\n.model SWL sw(vt=0 vh=0 ron=1u roff=1e15)\n"
        for r in reltols:
            yield Case(f"at {at:g}s {parts:g} instants {r:g}", body, f"tran {at / 50!r} {2 * at!r}", ["i(l1)"], r, with_reltol(judge, r))


def graze():
    """While a sine of 1 MHz is above 0.9 to 0.995 of its peak, for 14 to 3 % of its
    period, a switch sends 1 mA into 100 nF; for the rest a second one sends it to ground.
    That is a peak detector, or the conduction angle of an amplifier.  The run is 200
    periods long, a step may take four, and no source has a corner.  The sine is above the
    level for acos(level) / pi of the time, so the capacitor goes up by 2 V acos(level) /
    pi, from the 1 mV that 1 mA leaves across the closed switch to ground.  Judged crest
    by crest, so that one that a step passes over shows, and at every row against 1 mA
    times the time that the sine has been above the level until then, in parts of the
    voltage at the end.  A sine is no straight line: between two steps a program knows it
    to a tolerance, and so close to the peak that is much in time.  One tolerance of 1 V
    at both ends of a crest makes 5 reltol of its length at 0.9, 25 at 0.98, 50 at 0.99
    and 100 at 0.995; so much is allowed, or 20 reltol.  Where a crest is no higher than
    the tolerance, as at 0.99 with 1e-2, there is nothing to be judged."""
    for level, reltols in ((0.9, (1e-2, 1e-3)), (0.98, (1e-2, 1e-4)), (0.99, (1e-3, 1e-4)), (0.995, (1e-3, 1e-4))):
        begins, lasts = math.asin(level) / (math.tau * 1e6), math.acos(level) / (math.pi * 1e6)
        most = max(20.0, 2 / (math.tau * 1e6 * math.sqrt(1 - level * level) * lasts))

        def exact(s, begins=begins, lasts=lasts):
            periods, rest = divmod(s, 1e-6)
            return 1e-3 + 1e4 * (periods * lasts + min(max(rest - begins, 0.0), lasts))

        def judge(t, d, reltol, exact=exact, rise=1e4 * lasts, most=most):
            end = exact(200e-6)
            off = max(abs(v - exact(s)) for s, v in zip(t, d["c"])) / end
            after = [d["c"][0]] + [between(t, d["c"], (k + 0.75) * 1e-6) for k in range(200)]
            crest = max(abs((b - a) / rise - 1) for a, b in zip(after, after[1:]))
            return max(off, crest) < most * reltol, f"v(c) = {d['c'][-1]:.5g} V for {end:.5g} V at the end, a row off by {off / reltol:.3g} reltol of that, " \
                f"a crest by {crest / reltol:.3g} reltol of its length ({most:.3g} allowed), {len(t)} rows"

        body = f"V1 in 0 sin(0 1 1meg)\nVl lev 0 {level!r}\nI1 0 x 1m\nS1 x c in lev SW\nS2 x 0 lev in SW\nC1 c 0 100n\n.model SW sw(vt=0 vh=0 ron=1 roff=1e12)\n"
        for r in reltols:
            yield Case(f"level {level:g} {r:g}", body, "tran 20u 200u", ["c"], r, with_reltol(judge, r))


def struck():
    """1 uH and a capacitor that ring at 1 or 10 GHz with a quality of 5 or 50, struck by
    1 V in 1 ps after 1 us of rest: the parasitic tank of a layout behind a clock's edge.
    The longest step is 60 ns or 6 us, 60 to 60,000 periods, and nothing but the corner
    of the source says that there will be a ring.  The answer to a step is
    1 - exp(-a t) (cos(wd t) + a / wd sin(wd t)), that to the edge its mean over the
    picosecond.  Judged as in `wavestart`: the lines between the rows over the first five
    periods, within 20 reltol or 5 % of 1 V, but as early or late as 20 reltol of the time
    since the corner, as nothing drives the ring in step.  And every row, before the
    corner and after the five periods: no further from 0 and from 1 V than the ring's
    envelope still reaches, and 20 reltol."""
    for period, q, tstep, reltols in ((1e-9, 5.0, "1u", (1e-3,)), (1e-9, 50.0, "1u", (1e-3, 1e-4)), (1e-10, 5.0, "100u", (1e-3, 1e-4)),
                                      (1e-10, 50.0, "1u", (1e-3,))):
        w = math.tau / period
        a = w / (2 * q)
        wd = math.sqrt(w * w - a * a)
        step = lambda s, a=a, wd=wd: 1 - math.exp(-a * s) * (math.cos(wd * s) + a / wd * math.sin(wd * s)) if s > 0 else 0.0
        curve = [simpson(step, period * k / 400 - 1e-12, period * k / 400, 8) / 1e-12 for k in range(2100)]

        def judge(t, d, reltol, curve=curve, period=period, a=a):
            line, rows = 0.0, 0.0
            for s, v in zip(t, d["c"]):
                if s <= 1e-6:
                    rows = max(rows, abs(v))
                elif s > 1e-6 + 5 * period:
                    rows = max(rows, abs(v - 1) - 1.1 * math.exp(-a * (s - 1e-6) * (1 - 20 * reltol)))
            for k in range(2001):
                v, slack = between(t, d["c"], 1e-6 + period * k / 400), min(math.ceil(20 * reltol * k), 99)
                near = curve[max(k - slack, 0):k + slack + 1]
                line = max(line, v - max(near), min(near) - v)
            first = next(s for s in t if s > 1e-6 * (1 + 1e-9))
            return line < max(20 * reltol, 0.05) and rows < 20 * reltol, \
                f"line off by {line:.3g} V, first row {(first - 1e-6) / period:.3g} periods after the corner; before and after a row by {rows / reltol:.3g} reltol; {len(t)} rows"

        body = f"V1 in 0 pwl(0 0 1u 0 1.000001u 1)\nR1 in a {w * 1e-6 / q!r}\nL1 a c 1u\nC1 c 0 {1 / (w * w * 1e-6)!r}\n"
        for r in reltols:
            yield Case(f"{period * 1e12:g}ps Q={q:g} step {tstep} {r:g}", body, f"tran {tstep} {3 * int(tstep[:-1])}u", ["c"], r, with_reltol(judge, r))


def late():
    """A slow control opens a switch and lets something fast begin: a comparator's
    threshold that a supply passes at 100 V/s, and behind it a capacitor that a current
    discharges at 10 to 1000 times that rate.  The switch, 1 ohm, holds 1 nF at 1 V until
    the control has fallen to 1 V, at 1.1 ms, and the run ends when the capacitor has lost
    half a volt.  `return`: the control had closed the switch 0.11 ms before; `first`: it
    was closed from the start.  While the control falls by one tolerance the capacitor
    falls by 10 to 1000: that the control is within a millivolt of the threshold is no
    reason to open the switch late.  Judged at every row: the capacitor, which is at 1 V less the
    drop in the switch and then falls, within 20 reltol of 1 V."""
    for k, reltols in ((10, (1e-3,)), (100, (1e-2, 1e-3, 1e-4)), (1000, (1e-2, 1e-3, 1e-4))):
        amps = k * 1e-7
        stop = 1.1e-3 + 0.5 / (100 * k)
        exact = lambda s, k=k, amps=amps: 1 - amps * min(max((s - 1.0005e-3) / 0.5e-6, 0.0), 1.0) - 100 * k * max(s - 1.1e-3, 0.0)
        for kind, start in (("return", 0.0), ("first", 1.01)):
            def judge(t, d, reltol, exact=exact, k=k):
                rows = max(abs(v - exact(s)) for s, v in zip(t, d["c"]))
                off = d["c"][-1] - exact(t[-1])
                return rows < 20 * reltol, f"v(c) = {d['c'][-1]:.5g} V for {exact(t[-1]):.5g} V: let go {off / k * 1e4:.3g} us late, a row off by {rows / reltol:.3g} reltol of 1 V"

            body = f"Vr r 0 pwl(0 {start:g} 1m 1.01 2m 0.91)\nVone one 0 1\nVs s 0 1\nS1 s c r one SW\nC1 c 0 1n\nI1 c 0 pwl(0 0 1.0005m 0 1.0010m {amps:g})\n" \
                   ".model SW sw(vt=0 vh=0 ron=1 roff=1e15)\n.ic v(c)=1\n"
            for r in reltols:
                yield Case(f"{kind} k={k:g} {r:g}", body, f"tran {stop / 100!r} {stop!r} uic", ["c"], r, with_reltol(judge, r))


# What a run costs, and what the print step may change ------------------------------------------

def tinywave():
    """An RC of 1 ms that charges to 1 V, and beside it, connected to nothing but a
    resistor of its own, a source whose wave has no size: a sine, an SFFM or an AM wave of
    100 MHz with an amplitude of 0 or 1 nV, a sine that has died after a microsecond, a
    pulse that is over.  A testbench has many sources that are switched off like that.
    The answer is that of an RC to a ramp of 1 us, judged at every row within 20 reltol of
    1 V.  But this family is about what the answer costs: 60 rows are enough, and a
    program that follows a wave that nobody can see goes through 100,000 periods.  A
    record of more than 20000 rows counts as WRONG."""
    follow = lag([(0.0, 0.0), (1e-6, 1.0)], 1e-3)

    def judge(t, d, reltol):
        off = max(abs(v - follow(s)[0] + follow(s)[1]) for s, v in zip(t, d["out"]))
        return off < 20 * reltol and len(t) <= 20000, f"v(out) off by {off / reltol:.3g} reltol of 1 V, {len(t)} rows where 60 are enough"

    for name, wave, reltols in (("sin 0V", "sin(0 0 100meg)", (1e-3,)), ("sin 1nV", "sin(0 1n 100meg)", (1e-3, 1e-4)),
                                ("sin that dies", "sin(0 1 100meg 0 100meg)", (1e-3, 1e-4)), ("exp that is over", "exp(0 1 1u 1n 1.5u 1n)", (1e-3,)),
                                ("sffm 0V", "sffm(0 0 100meg 2 1meg)", (1e-3,)), ("am 0V", "am(0 0 0 1meg 100meg)", (1e-3,))):
        for r in reltols:
            yield Case(f"{name} {r:g}", f"V1 in 0 pwl(0 0 1u 1)\nR1 in out 1k\nC1 out 0 1u\nV2 x 0 {wave}\nR2 x 0 1k\n", "tran 20u 1m", ["out"], r,
                       with_reltol(judge, r), seconds=20)


def printstep():
    """The oscillator of `sky`, two SKY130 inverters behind an ideal comparator, in print
    steps of 0.25 to 8 ns instead of 1 ns.  How often a user wants to see a result is no
    reason for another one, nor for a stop.  Truth and limits are those of `sky`, where it
    is said how two programs agree on them: 2 RC ln 3 = 219.7 ns without the comparator's
    chatter at every turn and 222.73 ns with it, of which 1 % may be missing.  In these
    four settings an earlier engine stopped or did not come to an end."""
    for kind, step, stop in (("comparison", "0.25n", "1.2u"), ("comparison", "2n", "1.2u"), ("comparison", "8n", "1.2u"), ("tanh", "8n", "0.8u")):
        yield Case(f"{kind} step {step} 0.0001", turned(kind), f"tran {step} {stop}", ["n"], 1e-4, TURNS, kit=True)


def buckstep():
    """The buck converter of `hbuck` in print steps from a third to a twentieth of its
    period, and stopped at other moments of it: 12.5 to 13.2 periods after the switch
    first opens, or 50.3.  The circuit has a solution at every moment, whatever the last
    step was.  Truth and limits are those of `hbuck`; the settings are those in which an
    earlier engine stopped, or took back a turn of the comparator and began to chatter."""
    for ripple, n, settings in ((0.1, 1.0, ((3, 13.0, 1e-2), (4, 50.3, 1e-2), (4, 50.3, 1e-3), (6, 12.5, 1e-2), (6, 12.5, 1e-3), (7, 13.2, 1e-2),
                                            (7, 13.2, 1e-3), (10, 12.7, 1e-2), (20, 13.0, 1e-2), (20, 50.3, 1e-2))),
                                (0.1, 0.01, ((3, 13.0, 1e-2), (4, 50.3, 1e-3), (6, 12.7, 1e-3), (7, 12.5, 1e-2), (20, 50.3, 1e-2))),
                                (0.5, 1.0, ((20, 12.5, 1e-2), (20, 12.5, 1e-3), (20, 13.0, 1e-2), (20, 50.3, 1e-2)))):
        body, first, period, judge = _hbuck(ripple, n)
        for part, periods, r in settings:
            yield Case(f"{ripple:g}V n={n:g} T/{part} {periods:g}T {r:g}", body, f"tran {period / part!r} {first + periods * period!r} uic",
                       ["q", "o", "i(l1)", "i(vin)"], r, with_reltol(judge, r))


def rc_switch():
    """A 5 V pulse source driving 10 kilohm and 100 pF or 1 nF through an ideal switch of
    50 milliohm that opens and closes out of phase with the pulse.  When the source ramps
    while the switch is closed, its current jumps by C dV/dt at both corners of the edge;
    when the switch closes onto a charged or uncharged capacitor, its current spikes with a
    time constant of 5 to 50 ps, twenty thousand times shorter than the 100 ns print step.
    Truth: ngspice with tight tolerances and 1 ns steps.  Judged: whole-run charge of i(v1),
    peak voltage max v(s) as a fraction of 5 V, and mean distance of v(s), within 20 reltol
    or 0.5 %."""
    for label, tr, delay, cs in (("100pF 10ns", "10n", "0.5u", "100p"), ("100pF 1ns", "1n", "0.5u", "100p"),
                                 ("1nF shifted", "10n", "0.73u", "1n")):
        body = f"V1 a 0 pulse(0 5 1u {tr} {tr} 4u 10u)\nS1 a s ctl 0 sw\nVc ctl 0 pulse(0 1 {delay} 20n 20n 2u 5u)\n" \
               f".model sw sw(vt=0.5 vh=0.1 ron=0.05 roff=1e7)\nRs s 0 10k\nCs s 0 {cs}\n"
        saves = ["s", "i(v1)"]

        def judge(t, d, reltol, body=body):
            try:
                rt, rd = ngspice(body, "tran 1n 20u 0 1n", saves, TIGHT)
            except Stopped as e:
                return False, f"no truth: {e}"
            q = abs(trapezoid(t, d["i(v1)"]) / trapezoid(rt, rd["i(v1)"]) - 1)
            peak = abs(max(d["s"]) - max(rd["s"])) / 5.0
            mean = distances(t, d["s"], lambda x: between(rt, rd["s"], x), 20e-6, 0.1e-6)[0]
            lim = max(20 * reltol, 5e-3)
            return max(q, peak, mean) < lim, f"charge of i(v1) off by {q:.3g}, max v(s) by {peak:.3g} of 5 V, mean v(s) by {mean:.3g} ({lim:g} allowed)"

        for r in (1e-2, 1e-3, 1e-4):
            yield Case(f"{label} {r:g}", body, "tran 0.1u 20u", saves, r, with_reltol(judge, r))


def buck():
    """A 5 V pulsed source feeding a buck stage (50 milliohm switch, junction freewheeling
    diode with 100 pF capacitance and 5 ns transit time, 10 uH, 1 uF and 8 to 12 ohm) whose
    200 kHz switch clock beats against the 100 kHz input pulse over 60 us.  Each closure
    while the diode conducts draws a reverse-recovery and junction-charging spike from v1,
    and while v1 is at 0 V the coil runs discontinuous.  Truth: ngspice with tight
    tolerances and 2 ns steps.  Judged: whole-run supply charge of i(v1) within 50 reltol or
    0.5 %, and max v(o) and mean v(o) within 20 reltol or 0.5 %."""
    for k in (0, 3, 17, 31):
        rload, delay, width = f"{8 + 0.13 * k:g}", f"{0.5 + 0.017 * k:g}", f"{1.7 + 0.02 * k:g}"
        body = f"V1 a 0 pulse(0 5 1u 10n 10n 4u 10u)\nS1 a s ctl 0 sw\nVc ctl 0 pulse(0 1 {delay}u 20n 20n {width}u 5u)\n" \
               f"D1 0 s dd\nL1 s o 10u\nC1 o 0 1u\nR1 o 0 {rload}\n" \
               ".model sw sw(vt=0.5 vh=0.1 ron=0.05 roff=1e7)\n.model dd d(is=1e-12 cjo=100p tt=5n)\n"
        saves = ["o", "i(v1)"]

        def judge(t, d, reltol, body=body):
            try:
                rt, rd = ngspice(body, "tran 2n 60u 0 2n", saves, TIGHT)
            except Stopped as e:
                return False, f"no truth: {e}"
            q = abs(trapezoid(t, d["i(v1)"]) / trapezoid(rt, rd["i(v1)"]) - 1)
            peak = abs(max(d["o"]) - max(rd["o"])) / max(rd["o"])
            out = distances(t, d["o"], lambda x: between(rt, rd["o"], x), 60e-6, 0.1e-6)[0]
            qlim, vlim = max(50 * reltol, 5e-3), max(20 * reltol, 5e-3)
            return q < qlim and max(peak, out) < vlim, f"charge of i(v1) off by {q:.3g} ({qlim:g}), max v(o) by {peak:.3g}, mean v(o) by {out:.3g} ({vlim:g})"

        for r in (1e-3, 1e-4):
            yield Case(f"R={rload}ohm d={delay}u {r:g}", body, "tran 0.1u 60u", saves, r, with_reltol(judge, r))


def dickson_tank():
    """A four-stage Dickson charge pump of diode-connected level-1 NMOS transistors (5 V,
    10 MHz clocks with 1 ns edges) in the same deck as a high-Q parallel RLC tank that
    excites the stability watch at t = 0.  When the watch keeps drawn steps active, the
    record still needs sub-step charge-turn rows on the pump's supply and clocks.  Truth:
    ngspice with tight tolerances and 50 ps steps.  Judged: whole-run charges of i(vdd),
    i(v1) and i(v2), max v(out) and final v(out), within 15 reltol or 0.2 %."""
    pump_body = (
        "Vdd vin 0 5\nV1 p1 0 pulse(0 5 0 1n 1n 49n 100n)\nV2 p2 0 pulse(5 0 0 1n 1n 49n 100n)\n"
        "M1 vin vin n1 0 n w=50u l=1u ad=100p as=100p pd=54u ps=54u\n"
        "M2 n1 n1 n2 0 n w=50u l=1u ad=100p as=100p pd=54u ps=54u\n"
        "M3 n2 n2 n3 0 n w=50u l=1u ad=100p as=100p pd=54u ps=54u\n"
        "M4 n3 n3 n4 0 n w=50u l=1u ad=100p as=100p pd=54u ps=54u\n"
        "M5 n4 n4 out 0 n w=50u l=1u ad=100p as=100p pd=54u ps=54u\n"
        "C1 p1 n1 10p\nC2 p2 n2 10p\nC3 p1 n3 10p\nC4 p2 n4 10p\nCo out 0 20p\nRl out 0 1meg\n"
        ".model n nmos level=1 vto=0.7 kp=100u gamma=0.45 phi=0.65 lambda=0.02 tox=20n cgso=0.2n cgdo=0.2n cj=1e-4 mj=0.5 cjsw=0.2n mjsw=0.33 pb=0.8\n"
    )
    saves = ["out", "i(vdd)", "i(v1)", "i(v2)"]
    for label, ltk, rtk in (("73.2uH", "7.32042e-5", "81168.8"), ("20uH", "2e-5", "50k"), ("200uH", "2e-4", "120k")):
        body = pump_body + f"Ltk 0 tk {ltk}\nCtk tk 0 1e-11\nRtk tk 0 {rtk}\n"

        def judge(t, d, reltol, body=body):
            try:
                rt, rd = ngspice(body, "tran 50p 4u 0 50p", saves, TIGHT)
            except Stopped as e:
                return False, f"no truth: {e}"
            q = max(abs(trapezoid(t, d[s]) / trapezoid(rt, rd[s]) - 1) for s in ("i(vdd)", "i(v1)", "i(v2)"))
            peak = abs(max(d["out"]) - max(rd["out"])) / max(rd["out"])
            end = abs(d["out"][-1] / rd["out"][-1] - 1)
            lim = max(15 * reltol, 2e-3)
            return max(q, peak, end) < lim, f"charges off by {q:.3g}, max v(out) by {peak:.3g}, end v(out) by {end:.3g} ({lim:g} allowed)"

        for r in (1e-3, 1e-4):
            yield Case(f"{label} {r:g}", body, "tran 1n 4u", saves, r, with_reltol(judge, r))


def dcm_buck():
    """Discontinuous-conduction buck converters without capacitance at the switching node x
    (a diode card without cjo, and either an ideal switch or a level-1 PMOS high-side
    switch).  When the coil's current runs out into the open diode and switch, L / roff is
    sub-nanosecond while the step is hundreds of nanoseconds, so an undamped trapezoidal
    flux rate reflects v(x) above the input supply Vi (16.99 V on a 12 V supply), whereas
    physically v(x) reaches Vi while the switch conducts and can never pass Vi.  Truth for
    supply charge, minimum coil current and v(o): ngspice with tight tolerances and 3,000
    steps across the run.  Judged: max v(x) in the last quarter within 10 reltol or 0.5 %
    of Vi and never above Vi by more than 10 reltol or 0.2 %, minimum i(l1) in the last
    quarter within 10 reltol or 0.2 % of peak i(l1), and whole-run supply charge of i(vi)
    and final v(o) within 20 reltol or 0.5 %."""
    specs = (
        ("12V roff=41.9k", 12.0, 167.216e-6, "tran 167.22n 167.216u",
         "Vi vi 0 12\nVg g 0 pulse(0 5 0 19.7n 19.7n 5.334u 8.3608u)\n"
         ".model sw sw(vt=2.5 vh=0 ron=0.108 roff=41.9k)\n.model dd D(is=1e-9 n=1.1 rs=0.0433)\n"
         "S1 vi x g 0 sw\nD1 0 x dd\nL1 x o 13.96u\nC1 o 0 3.864u\nR1 o 0 21.64\n", (1e-2, 1e-3, 1e-4)),
        ("12V roff=10meg", 12.0, 120e-6, "tran 80n 120u",
         "Vi vi 0 12\nVg g 0 pulse(0 5 0 20n 20n 1.2u 4u)\n"
         ".model sw sw(vt=2.5 vh=0.2 ron=0.1 roff=10meg)\n.model dd D(is=1e-9 n=1.1 rs=0.03)\n"
         "S1 vi x g 0 sw\nD1 0 x dd\nL1 x o 15u\nC1 o 0 2u\nR1 o 0 40\n", (1e-3, 1e-4)),
        ("24V pmos", 24.0, 120e-6, "tran 80n 120u",
         "Vi vi 0 24\nVg g 0 pulse(24 14 100n 20n 20n 1.2u 4u)\n"
         "M1 x g vi vi pm w=1 l=1\n.model pm pmos(level=1 vto=-2 kp=5 rd=0.02)\n"
         ".model dd D(is=1e-9 n=1.1 rs=0.03)\nD1 0 x dd\nL1 x o 25u\nC1 o 0 1.5u\nR1 o 0 60\n", (1e-3, 1e-4)),
        ("12V bleed", 12.0, 120e-6, "tran 80n 120u",
         "Vi vi 0 12\nVg g 0 pulse(0 5 0 20n 20n 1.2u 4u)\n"
         ".model sw sw(vt=2.5 vh=0.2 ron=0.1 roff=10meg)\n.model dd D(is=1e-9 n=1.1 rs=0.03)\n"
         "S1 vi x g 0 sw\nRs x 0 1.2k\nD1 0 x dd\nL1 x o 15u\nC1 o 0 2u\nR1 o 0 40\n", (1e-3, 1e-4)),
    )
    saves = ["x", "o", "i(vi)", "i(l1)"]
    for label, vin, stop, analysis, body, reltols in specs:
        h_ref = stop / 3000

        def judge(t, d, reltol, body=body, vin=vin, stop=stop, h_ref=h_ref):
            for options in (TIGHT, "reltol=1e-5 abstol=1e-13 vntol=1e-7"):
                try:
                    rt, rd = ngspice(body, f"tran {h_ref!r} {stop!r} 0 {h_ref!r}", saves, options)
                    break
                except Stopped as e:
                    said = str(e)
            else:
                return False, f"no truth: {said}"
            tail_x = [v for s, v in zip(t, d["x"]) if s >= 0.75 * stop]
            over_vi = max(0.0, max(tail_x) - vin) / vin
            under_vi = abs(max(tail_x) - vin) / vin
            tail_il = [i for s, i in zip(t, d["i(l1)"]) if s >= 0.75 * stop]
            ref_tail_il = [i for s, i in zip(rt, rd["i(l1)"]) if s >= 0.75 * stop]
            rev = abs(min(tail_il) - min(ref_tail_il)) / max(rd["i(l1)"])
            q = abs(trapezoid(t, d["i(vi)"]) / trapezoid(rt, rd["i(vi)"]) - 1)
            out = abs(d["o"][-1] - rd["o"][-1]) / vin
            olim, ulim, qlim = max(10 * reltol, 2e-3), max(10 * reltol, 5e-3), max(20 * reltol, 5e-3)
            good = over_vi < olim and under_vi < ulim and rev < olim and q < qlim and out < qlim
            return good, f"max v(x) = {max(tail_x):.5g} V (over {vin:g} V by {over_vi:.3g}, limit {olim:g}), min i(l1) off by {rev:.3g}, charge of i(vi) by {q:.3g}, v(o) by {out:.3g}"

        for r in reltols:
            yield Case(f"{label} {r:g}", body, analysis, saves, r, with_reltol(judge, r))


def pulsed_tank():
    """A tank of 1 MHz and 100 ohm with Q = 50 or 1000 that a pulse of 10 mA for 0.5 us strikes.
    No source holds a node.  `--preset fast` took that for a circuit without any storage and
    drew no step: it was 19 % off at Q = 50 and a reltol of 1e-3.  Truth: closed form, four
    ramps of current into R, L and C.  Judged: v(a) at every row, within 20 reltol or 1 % of
    its largest."""
    r_wave, f = 100.0, 1e6
    ell, c = r_wave / (2 * math.pi * f), 1 / (2 * math.pi * f * r_wave)
    delay, edge, width, height = 0.1e-6, 10e-9, 0.5e-6, 10e-3
    for q in (50, 1000):
        rp = q * r_wave
        a = 1 / (2 * rp * c)
        w = math.sqrt(1 / (ell * c) - a * a)

        def ramp(t, a=a, w=w):
            return 0.0 if t <= 0 else ell * (1 - math.exp(-a * t) * (math.cos(w * t) + a / w * math.sin(w * t)))

        def truth(t, ramp=ramp):
            corners = ((delay, 1), (delay + edge, -1), (delay + edge + width, -1), (delay + 2 * edge + width, 1))
            return height / edge * sum(sign * ramp(t - at) for at, sign in corners)

        def judge(t, d, reltol, truth=truth):
            exact = [truth(x) for x in t]
            off = max(abs(x - y) for x, y in zip(d["a"], exact)) / max(map(abs, exact))
            lim = max(20 * reltol, 1e-2)
            return off < lim, f"v(a) off by {off:.3g} of its largest ({lim:g} allowed)"

        body = f"I1 0 a pulse(0 10m 0.1u 10n 10n 0.5u 1)\nL1 a 0 {ell!r}\nC1 a 0 {c!r}\nR1 a 0 {rp!r}\n"
        for r in (1e-2, 1e-3, 1e-4):
            yield Case(f"Q={q} {r:g}", body, "tran 0.05u 40u", ["a"], r, with_reltol(judge, r))


def mains_bridge():
    """A rectifier bridge on a 50 Hz source that floats but for 1 megohm, with a line
    inductance and a capacitor across the bridge.  The sine has no corner, and each time the
    diodes let go the inductance is left ringing with 10 nF.  Without drawn steps nothing
    damps that, as in `--preset fast` before it drew any here: twice the charge went to and
    fro at a reltol of 1e-2.  Truth: ngspice with tight tolerances and 2 us steps.  Judged
    over the last of three periods: the peak, the RMS and the mean size of the current of the
    source, within 20 reltol or 3 %, and the output at the end within 20 reltol or 0.5 %."""
    for label, vin, l, cx, cb, rl, cj, tt in (("325V", "325", "1m", "10n", "47u", "2k", "50p", "2u"),
                                              ("17V", "17", "100u", "10n", "470u", "200", "50p", "0.5u")):
        body = f"V1 a n sin(0 {vin} 50)\nRs a b 0.5\nLs b x {l}\nD1 x p d\nD2 n p d\nD3 0 x d\nD4 0 n d\n" \
               f"Cx x n {cx}\nRg n 0 1meg\nC1 p 0 {cb}\nRl p 0 {rl}\n" \
               f".model d d(is=1e-9 n=1.5 rs=20m cjo={cj} tt={tt})\n"
        saves = ["p", "i(v1)"]

        def measure(t, d):
            k = bisect_left(t, 40e-3)
            t, i = t[k:], d["i(v1)"][k:]
            return (max(map(abs, i)), math.sqrt(trapezoid(t, [x * x for x in i]) / 20e-3), trapezoid(t, [abs(x) for x in i]) / 20e-3)

        def judge(t, d, reltol, body=body, measure=measure):
            try:
                rt, rd = ngspice(body, "tran 20u 60m 0 2u", saves, "reltol=1e-5 abstol=1e-12 vntol=1e-7 chgtol=1e-15")
            except Stopped as e:
                return False, f"no truth: {e}"
            peak, rms, size = (abs(x / y - 1) for x, y in zip(measure(t, d), measure(rt, rd)))
            out = abs(d["p"][-1] / rd["p"][-1] - 1)
            lim, lim_out = max(20 * reltol, 3e-2), max(20 * reltol, 5e-3)
            return max(peak, rms, size) < lim and out < lim_out, \
                f"i(v1): peak off by {peak:.3g}, RMS by {rms:.3g}, mean size by {size:.3g} ({lim:g} allowed), v(p) by {out:.3g} ({lim_out:g})"

        for r in (1e-2, 1e-3, 1e-4):
            yield Case(f"{label} {r:g}", body, "tran 0.1m 60m", saves, r, with_reltol(judge, r))


FAMILIES = {f.__name__: f for f in (idiode, bclamp, steep, dcclamp, dcsweep, switch, jump, event, relax, current, zener, scale, flyback,
                                    bridge, thyristor, halfbridge, hyst, instant, chatter, ophyst, sky, sliver,
                                    through, held, ammeter, tristate, race, coils, caploop, uicfight, pump, hbuck,
                                    relay, clampenergy, floor, skylatch, tgate, unseen, wavestart,
                                    observed, offset, stale, creep, kinkstart, tunnel, contradiction, edges, pwlsine, methods, pump5,
                                    varactor, capjump, twosrc, cancel, growth, icstart, coilstop, ringphase, bridgeonset,
                                    fluxwindow, graze, struck, late, tinywave, printstep, buckstep,
                                    rc_switch, buck, dickson_tank, dcm_buck,
                                    pulsed_tank, mains_bridge)}


# Running --------------------------------------------------------------------

class Stopped(Exception):
    """No result.  `honest`: the program said so."""

    def __init__(self, text, honest):
        super().__init__(text)
        self.honest = honest


def execute(command, folder, seconds):
    try:
        p = subprocess.run(command, cwd=folder, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                           text=True, timeout=seconds)
    except subprocess.TimeoutExpired:
        raise Stopped(f"no end within {seconds} s", False)
    return p.returncode, p.stdout


def saved(names):
    return " ".join(s if s.startswith("i(") else f"v({s})" for s in names)


def result(raw):
    plot = rawfile.read(raw)[-1]
    return list(plot.axis), {k: list(v) for k, v in plot.data.items()}


def sumac(exe, case, folder, seconds, preset=None):
    deck = f"* {case.name}\n{case.body}.{case.analysis}\n.save {saved(case.saves)}\n.end\n"
    (folder / "deck.cir").write_text(deck)
    raw = folder / "out.raw"
    raw.unlink(missing_ok=True)
    command = [exe, "run", "deck.cir", "--raw", "out.raw", "--reltol", f"{case.reltol:g}", "--threads", "1", "--quiet"]
    if preset:
        command += ["--preset", preset]
    code, text = execute(command, folder, seconds)
    if code != 0 or not raw.exists():
        said = " ".join(text.split())
        raise Stopped(said[-200:], code > 0 and "panicked" not in said and bool(said))
    if raw.stat().st_size > 50e6:
        raise Stopped(f"a record of {raw.stat().st_size / 1e6:.0f} MB, which nobody can read", False)
    record = result(raw)
    if case.solved:
        # The file does not say which rows these are.  An older engine does not know the
        # option, and all its rows are judged as values.
        code, _ = execute(command + ["--points-only"], folder, seconds)
        if code == 0:
            record += set(result(raw)[0]),
    return record


def ngspice(body, analysis, saves, options, seconds=600, kit=False):
    """Results are kept, as references are asked for again and again."""
    deck = f"* family\n{body}.options {options}\n.save {saved(saves)}\n" \
           f".control\n{analysis}\nwrite out.raw\nquit\n.endc\n.end\n"
    init = simulators.spiceinit(1) if kit else "set num_threads=1\n"
    kept = WORK / "ngspice" / hashlib.sha256((deck + init if kit else deck).encode()).hexdigest()[:20]
    if not kept.exists():
        if not NGSPICE.exists():
            raise Lacks(f"no ngspice at {NGSPICE}")
        kept.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=WORK) as folder:
            folder = Path(folder) / "run"
            folder.mkdir()
            (folder / "deck.cir").write_text(deck)
            (folder / ".spiceinit").write_text(init)
            _, text = execute([NGSPICE, "-b", "deck.cir"], folder, seconds)
            (folder / "log.txt").write_text(text)
            # Another thread may have been faster with the same circuit.
            with contextlib.suppress(OSError):
                folder.rename(kept)
    raw, log = kept / "out.raw", kept / "log.txt"
    text = log.read_text()
    bad = [l for l in text.splitlines() if any(w in l.lower() for w in ("too small", "aborted", "no convergence", "failed"))]
    if not raw.exists() or any("too small" in l.lower() or "aborted" in l.lower() for l in bad):
        raise Stopped(" | ".join(bad[:2]) or text[-100:], True)
    return result(raw)


def judge(case, run):
    try:
        axis, data, *solved = run()
    except Stopped as e:
        return ("stop" if e.honest else "CRASH"), str(e)
    if not all(math.isfinite(v) for s in case.saves for v in data[s]):
        return "WRONG", "not a number"
    lacks = incomplete(case.analysis, axis)
    if lacks:
        return "WRONG", lacks
    try:
        good, remark = case.judge(axis, data, *solved)
    except (ArithmeticError, LookupError, ValueError) as e:
        # A run that ends early or holds nothing to measure is no right result.
        return "WRONG", f"cannot be judged: {e!r}"
    return ("right" if good else "WRONG"), remark


HEAD = """\
# One row for each circuit and setting of families.py, which says what the circuits are. The last number of a
# setting is reltol.
# right: within the family's limits of the truth. WRONG: exit code 0 and a result that is not. stop: no result,
# and a message. CRASH: neither, or no end within the time allowed.
# ngspice 47 ran at the same reltol and its default options otherwise. "meter" in a setting is an ammeter in
# series, not the integrator that the manual recommends.
# The circuits were picked because they hurt one simulator or another. The counts say nothing about yours.
# After each WRONG of Sumac stands what is wrong. "?" there means that nobody has said yet.
"""


def expected(path=None):
    """What expected.txt (or `path`) says of Sumac, for each setting: (the outcome, the
    reason if it is WRONG)."""
    source = Path(path) if path is not None else HERE / "expected.txt"
    rows = [line for line in source.read_text().splitlines() if line and not line.startswith("#")]
    words = {line[:44].rstrip(): line[45:].split() for line in rows}
    return {key: (said[0], " ".join(itertools.dropwhile(RANK.__contains__, said))) for key, said in words.items()}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--family", default=",".join(FAMILIES))
    ap.add_argument("--preset", help="preset passed to Sumac runs")
    ap.add_argument("--expected", help="table of expected outcomes (default: expected-fast.txt with --preset fast, else expected.txt)")
    ap.add_argument("--ngspice", action="store_true")
    ap.add_argument("--check", metavar="EXE")
    ap.add_argument("--out")
    ap.add_argument("--table")
    ap.add_argument("--timeout", type=float, default=600, help="seconds for one run; the longest takes half a minute on a fast machine")
    ap.add_argument("-j", type=int, default=4)
    ap.add_argument("--all", action="store_true", help="print every setting, not only those that are not right")
    ap.add_argument("programs", nargs="*")
    a = ap.parse_args()
    default_expected = "expected-fast.txt" if (a.preset or "").lower() == "fast" else "expected.txt"
    table_path = Path(a.expected) if a.expected else HERE / default_expected
    programs = dict(p.split("=", 1) for p in a.programs) | ({"sumac": a.check} if a.check else {})
    programs = {name: str(Path(exe).resolve()) for name, exe in programs.items()}
    names = list(programs) + (["ngspice"] if a.ngspice else [])
    if not names:
        ap.error("name a program, as in --check target/release/sumac")
    WORK.mkdir(parents=True, exist_ok=True)

    def one(job):
        case, name = job
        if f'.lib "{KIT}"' in case.body and not KIT.exists():
            raise Lacks(f"no SKY130 kit at {KIT}")
        seconds = min(a.timeout, case.seconds)
        if name == "ngspice":
            return judge(case, lambda: ngspice(case.ng_body, case.analysis, case.saves, f"reltol={case.reltol:g}", seconds, case.kit))
        with tempfile.TemporaryDirectory(dir=WORK) as folder:
            return judge(case, lambda: sumac(programs[name], case, Path(folder), seconds, a.preset))

    results = {}

    def tally(what, keys):
        for n in names:
            count = {k: sum(results[key][n][0] == k for key in keys) for k in RANK}
            print(f"== {what}, {n}: " + ", ".join(f"{k} {v}" for k, v in count.items()) + f" of {len(keys)}", flush=True)
    skipped = []
    for family in a.family.split(","):
        try:
            cases = list(FAMILIES[family]())
            jobs = [(c, n) for c in cases for n in names]
            with ThreadPoolExecutor(a.j) as pool:
                done = list(pool.map(one, jobs))
        except Lacks as lack:
            skipped.append(family)
            print(f"== {family}: skipped, {lack}", flush=True)
            continue
        for (case, name), outcome in zip(jobs, done):
            results.setdefault(f"{family}: {case.name}", {})[name] = outcome
        for case in cases:
            row = results[f"{family}: {case.name}"]
            if a.all or any(row[n][0] != "right" for n in names):
                print(f"{family}: {case.name:28} " + " | ".join(f"{n} {row[n][0]} ({row[n][1]})" for n in names))
        tally(family, [f"{family}: {c.name}" for c in cases])
    tally("together", list(results))
    if skipped:
        print(f"skipped {len(skipped)} of {len(a.family.split(','))} families, which is not passed: {', '.join(skipped)}")
    if a.out:
        Path(a.out).write_text(json.dumps(results, indent=1))
    if a.table and skipped:
        sys.exit(f"{a.table} is not written: the skipped families would be missing in it")
    if a.table:
        known = {key: why for key, (_, why) in expected().items()}
        for candidate in (table_path, Path(a.table)):
            if candidate.exists():
                known.update({key: why for key, (_, why) in expected(candidate).items() if why})
        why = lambda key, outcome: f"  {known.get(key) or '?'}" if outcome in ("WRONG", "CRASH") else ""
        lines = [f"{key:44} " + " ".join(f"{row[n][0]:6}" for n in names) + why(key, row[names[0]][0]) for key, row in results.items()]
        Path(a.table).write_text(HEAD + f"# {'setting':42} " + " ".join(f"{n:6}" for n in names) + "\n" + "\n".join(s.rstrip() for s in lines) + "\n")
    if a.check:
        table = {key: outcome for key, (outcome, _) in expected(table_path).items()}
        table_name = table_path.name
        rank = {k: RANK[row["sumac"][0]] for k, row in results.items()}
        missing = [k for k in rank if k not in table]
        worse = [k for k in rank if k in table and rank[k] > RANK[table[k]]]
        better = [k for k in rank if k in table and rank[k] < RANK[table[k]]]
        for k in missing:
            print(f"{table_name} has no row for {k}: {results[k]['sumac']}")
        for k in worse:
            print(f"WORSE than expected ({table[k]}): {k}: {results[k]['sumac']}")
        for k in better:
            print(f"better than expected ({table[k]}): {k}")
        print(f"of {len(rank)} settings {len(worse)} are worse than expected, {len(better)} better and {len(missing)} not in {table_name}")
        sys.exit(1 if worse or missing or not rank else 0)


if __name__ == "__main__":
    main()
