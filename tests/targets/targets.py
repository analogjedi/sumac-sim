#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Two target circuits whose right answers follow from their own equations: a
successive-approximation converter and a phase-locked loop with its oscillator,
both of SKY130 transistors.

    python3 tests/targets/targets.py --work DIR [--quick] EXE [ENV=VALUE...]

EXE is a sumac command, or an ngspice (known by its name).  One line per check
says PASS, FAIL or HONEST; HONEST means that the simulator refused with an error
where a number was asked for: it ended by itself and said why.  A simulator that
is missing, crashes, is killed, takes too long or ends without a result has not
refused, and that is FAIL.  The exit status is 0 only if every check says
PASS.  Nothing outside --work is written, but for --record; all numbers are in
DIR/results.json.  The SkyWater 130 kit is looked for as by tests/referee, in
SUMAC_REFEREE_ROOT.

--quick is what tools/check runs: the converter at 1e-3 and 1e-4 with fewer
inputs and levels, and the loop at 1e-3 and 1e-4.


Two kinds of checks
-------------------
Each line says which kind it is.

  known answer  The bound follows from the circuit's equations and from what a
                tolerance promises.  It holds for any right simulator, and for
                that reason it is wide: this engine is 4 to 100000 times inside.
  mark          The bound is what this repository's engine did, times a factor,
                plus a floor.  It says nothing about right or wrong.  It says that
                this build is less accurate on these circuits than the one that
                was recorded, or costs more.

marks.txt holds the marks; marks.py has the factor and the floor of each measure
and why.  A value above factor x mark + floor is WORSE and FAIL.  One that is
better by as much is told in a note.  That alone moves no mark: the measures of
accuracy differ from one run to the next, marks.py says by how much, and a mark
taken from a lucky run fails the runs after it.  If the runs beside it are better as
well (--loose 0.98 and --loose 1.02 with --judge-marks), the mark is moved, with
--record, in a commit of its own that says why; --record names the marks that it
moves by more than their factor.  A measure without a mark is FAIL, and so is, in
a run that leaves nothing out, a mark that nothing was measured for.  Counts of
steps and of evaluations stand for the cost, because they are the same on a busy
machine; seconds are printed and never judged.  Marks are for a sumac command and
the standard circuit: tt, 27 C, units of 20 fF, the combined library, nothing
planted.  Every other run is judged by the known answers alone and says so.  The
quick subset and the full run take some numbers differently, so each has marks of
its own.


The converter
-------------
circuits.sar: 8 bits, 1.8 V, 256 ideal unit capacitors of 20 fF, 174 transistors.
The top plate is tied to a common mode of 0.9 V while the bottom plates are at
the input.  The top plate's switch opens first.  From then on nothing conducts
to the top plate, so its charge Q is constant.  With D units at the reference,

    256 C (vtop - 0) - D C vref + q(vtop) = Q = 256 C (vcm - vin) + q(vcm) + q0

where q is the charge of everything nonlinear on that node, the comparator's
gate, a MOS capacitor and the open switch, and q0 is what the switch pushed in as
it opened.  It opened at the same voltages whatever the input is.  The
comparator decides at one voltage vtop = vt.  Therefore the input at which the
decision for D = k turns is

    vin = k vref / 256 + c,   c = vcm - vt + (q(vcm) - q(vt) + q0) / 256 C

and c does not depend on k, however nonlinear q is.  So:

  codes     An input half way between two levels gives the code k at every
            tolerance.  This needs |c| far below half an LSB; the design has
            0.12 LSB, printed as the mean of c.
  levels    The input at which the code turns from k-1 to k is searched for by
            bisection for several k.  The spread S = max c_k - min c_k is zero.
            Different k are decided in different trials, after different
            excursions of the top plate, so a simulator that loses or gains charge
            on a floating node, in the fast edges or between them, spreads them.
  form B    The successive approximation written in Python drives the same
            analog part through the package's co-simulation interface.  The
            codes must be those of form A, and the levels must agree.  This needs
            the C library: SUMAC_LIBRARY, or a libsumac_capi beside EXE.  A line
            that begins with "note" says so if there is none, and names the
            library if there is one.  A library that is named and does not
            load is FAIL.

  top plate The register is replaced by sources that follow a fixed pattern of
            codes.  Whenever a code comes again the top plate must be back at its
            voltage, and it must end where it ends at every tolerance.  See below.

A converter right to 0.002 LSB is no accident of the netlist: see circuits.sar
for what the drivers and the clock have to do with it.

S is zero only as far as nothing conducts to the top plate and every bottom
plate stands at its rail.  Neither is exact.  An open switch leaks, and the leak
of the transistors that are off leaves a plate off its rail: 0.8 uV above ground and
0.08 uV below the reference at 27 C, 104 uV and 21 uV at 125 C with the input in
the middle.  In the typical corner the levels then lie 0.0002 LSB apart at 27 C,
0.0013 at 85 C and 0.006 at 125 C, and 0.027 LSB in the corner ff at 125 C: the
circuit's own doing, and ngspice finds the same.  It is computed and taken out.  With the plates at the
reference off by r and those at ground by g, and the plates off the input by s
when they sampled it, the level k moves by

    ((256 - k) g + k r) / 256 - s - (what left the top plate until k was decided) / 256 C

g, r, s and the current through the open switch come from a DC sweep of a unit
at rest (circuits.plates), which has no steps in time and is solved at 1e-6,
without whatever is planted.  What is left of the 0.027 LSB is 0.0006, in ngspice
0.0005; over -40, 27, 85 and 125 C with tt, ff and ss it is 0.0010 at most.  The
bound stays what it was.  Up to 27 C in the typical corner nothing is taken out: it is
less than a step of the search, and the check then trusts nothing of the simulator.

The bound of S.  A simulator is asked for voltages right to reltol times their
size, plus vntol, 1 uV.  The largest voltage here is the reference, 1.8 V.  A
level is read off one voltage, the top plate at the decision that turns, and a
volt at the input is a volt there (0.985 V: the parasitics take the rest).  So
each c_k may be wrong by e = (1.8 V reltol + 1 uV) / LSB, and the difference of
two of them by 2 e, plus once the width at which the bisection stops (each level is
known to half of it).  In LSB, without that width: 0.51 at 1e-3, 0.051 at 1e-4,
0.0054 at 1e-5 and 0.0008 at 1e-6.  The mean of c is not bounded by this check: an
error that is the same for every k is invisible to it.  A mark holds the mean
against -0.1185 LSB, on which both Sumac engines and ngspice agree at 1e-6.
ngspice gets seven inputs a round, and its decisions can contradict each other: a
higher input is decided as below a level that a lower one is above.  The line
says over how much, and more than the bound of S is FAIL.

The top plate.  Three patterns: the code 128 held for eight trials; 128 and 127 in
turn, where every capacitor switches; 192 and 64 in turn, where the plate moves by
0.9 V.  It is read half a nanosecond before the comparator fires.  What leaks out is
known: at 27 C it is gmin, 1 pA for a volt, 3.5 nV a trial; when hot the sweep of
the unit has it.  With that taken out, two readings of one code may differ by

    2 (reltol v + 1 uV) + (reltol M + 1 pA t) / 5.2 pF

The first term is the promise for two voltages.  The second is wide, and it is
where the promise itself is wide.  A simulator accepts a point when the currents at
a node balance to within reltol times the largest of them, plus abstol.  At this
node what does not balance is charge that stays, so at every step a little may come
or go, within the promise, and nothing asks for the sum.  M is the charge that
passes through the largest capacitor that switches, trial by trial: 4.6 pC each
time between 128 and 127.  So 128 and 127 may drift apart by 0.9 mV a trial at 1e-3,
and by the end of the pattern the errors that add up may be three times what the
two readings may.  The line says how much of its limit is that term.  Each return
has a limit of its own, for it grows with the trials between its two readings: each
is judged by its own, the line tells the largest return, and the one nearest to its
limit where that is another, and the mark holds the largest.  The limit can not be made
tighter without asking a simulator for something that the convergence test does
not ask, and whether an engine should be asked for more is a question about the
engine's contract, not about this circuit.  What engines do is far better: at 1e-3
the plate returns within 0.03 uV here, 2.4 uV in the engine before, 26 to 265 uV in
ngspice 47.  The marks hold the engine to that.
  The voltage at the end is held against 0.899521560, 0.892548318 and 0.452824335 V,
which this engine and ngspice 47 give at 1e-6 to within 1 nV; the bound is
the same with one reading, and M counts from the opening of the switch.


The loop
--------
circuits.pll: a 10 MHz reference, a divider by 8 and a detector of transistor
gates, a pump that is a linear conductance, and a current-starved ring of five
stages; 158 transistors.  The supply ramps up in 100 ns, the control voltage
starts at zero, and the loop has settled to a microvolt after 9 us of 12.

  count     In the last 20 reference periods the oscillator makes exactly 160
            rising edges and the divider 20: a locked loop has no other choice.
            The time from the reference's edge to the divider's is steady.
            The loop answers an error of phase within about 2 reference periods
            (its bandwidth is 6e6 rad/s), so what can pile up is what 16
            periods of the oscillator can be wrong by, see jitter.
  control   The oscillator alone, at tight tolerance, gives the control
            voltage V* at which it runs at 80 MHz.  The mean control voltage of
            the loop less V*, times the slope of the frequency there, over 80 MHz,
            is the relative error that the simulator makes in the frequency at
            the loop's tolerance: the loop moves the control voltage until the
            wrong oscillator runs at the right frequency.  The limit has three
            terms.  5 reltol for the loop's run: the factor is the one that
            tests/families has for the period of an oscillator
            with a comparator (hyst).  That rule has a floor of 2e-3, which is
            not taken over: it would allow 20 reltol at 1e-4 and 200 reltol at
            1e-5, and ngspice at 1e-5, wrong by 38 reltol, passed with it.
            5 times the tight tolerance for the run that gave V*.  And the
            ripple that the control voltage must have, times the slope: in each
            reference period the pump puts back at once, on C1, the charge that
            the leak took, V* T / (R C1) = 24 uV, and the mean could be off by
            that if the oscillator listened at the ripple's peak only, 5e-5.
            With Sumac at 1e-6 the loop and V* agree to 1e-6, so the true
            bias is far smaller.  The ripple that a run shows is printed and is
            not what the limit uses: at loose tolerances it is several times
            larger, and that part is the simulator's.  The error is printed in
            units of reltol, too.
            V* comes from the simulator that is judged, so an error of the
            frequency that does not shrink with the tolerance, a wrong
            capacitance for one, moves the loop and V* alike and is not seen
            here.  The next check sees it.
  V*        Both Sumac engines and ngspice 47 with tight options find
            0.848342 V within 2 uV of each other at 1e-6, the closer the tighter they
            are (references.txt).  V* may be off that by what 5
            times the tight tolerance in the frequency is in volts, at 172.9 MHz/V,
            plus the 1 uV: 24 uV at 1e-5 and 3.3 uV at 1e-6.  The number belongs to
            one reading of the kit: its "combined" library as
            tests/referee/simulators.py repairs it (--lib comb), tt, 27 C.  With the
            library that ngspice users run (--lib ng, the default for ngspice) the
            oscillator is another one, 0.850085 V.  The checker holds V* against
            the reference only where it applies, and says so where it does not.
  jitter    The eight periods of the oscillator within one reference period come
            again in the next.  Nothing in the circuit is random, so the standard
            deviation of each of the eight over 20 reference periods is the
            simulator's own.  Its limit: an edge in the ring is the crossing of
            a ramp, and a voltage wrong by reltol times 1.8 V moves it by
            reltol times the time the ramp takes for 1.8 V, which is two stage
            delays (a stage switches when its input is half way).  A period is ten
            stage delays, one after the other, so it can be wrong by at most
            10 x 2 x T/10 x reltol = 2 reltol T, and so can its standard deviation.
            Errors that do not all have one sign stay well below.
"""
import argparse
import inspect
import json
import os
import re
import shutil
import statistics
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "referee")]
import cases      # noqa: E402
import circuits   # noqa: E402
import marks      # noqa: E402
import measure    # noqa: E402
import simulators  # noqa: E402
from circuits import BITS, LSB, N, SLOT, TREF  # noqa: E402
from marks import ABSTOL, CTOP, VNTOL, WIDTH  # noqa: E402

SimError = simulators.SimError
UNDECIDED = "undecided"


class Refused(SimError):
    """An error of the library that is the engine's own refusal."""


def refused(error):
    """Whether a run without a result is an honest stop: the simulator ended by
    itself and said why.  The sumac command ends with status 1 after a netlist
    or analysis error; 2 is wrong usage, 3 a bug in the simulator, 130 an
    interrupt.  ngspice can give up with status 0, so its words count.
    Everything else is a failure: a program that is missing, crashes (a signal
    reads 'exit -11'), panics, takes too long, or ends as if all were well and
    leaves no result."""
    if isinstance(error, Refused):
        return True
    ended = re.match(r"(\w+) failed on \S+ \(exit (\d+)\)", str(error))
    said = str(error).partition(" says:")[2]
    if not ended or "panicked" in said:
        return False
    if ended.group(1) == "sumac":
        return ended.group(2) == "1" and bool(re.search(r"(?im)^error", said))
    return bool(re.search(r"(?im)too small|abort|^error|singular", said))


CENTRES = (0, 1, 31, 63, 64, 100, 127, 128, 170, 191, 192, 223, 254, 255)
# Every bit is up in some of the levels and down in others, so that no capacitor
# can be wrong and only look like a gain; in the quick ones by 127 and 128.
LEVELS = (53, 64, 101, 128, 171, 192, 224)
QUICK_CENTRES = (0, 63, 128, 170, 255)
QUICK_LEVELS = (64, 127, 128, 192)
EXPECTED = -0.12    # LSB; where the search for c begins, nothing else
UNIT, GMIN = 20e-15, 1e-12
# The gate of the comparator's input, 2 um by 0.15 um at 8.4 fF/um2 with twice
# 0.35 fF/um of overlap, takes this charge out of the top plate as a trial is
# decided, and gives it back.
KICK = (2 * 0.15 * 8.4e-15 + 2 * 2 * 0.35e-15) * 1.8


def references():
    """Stored values of the standard circuit; the file says which program computed them."""
    lines = (HERE / "references.txt").read_text().splitlines()
    rows = [line.split() for line in lines if line and not line.startswith("#")]
    return {name: float(value) for name, value, _unit in rows}


STORED = references()

# Codes of the eight trials for the return of the top plate.
PATTERNS = {"held": (128,) * 8, "minor": (128, 127) * 4, "major": (192, 64) * 4}
READ_AT = 9.5e-9    # within a trial: half a nanosecond before the comparator's clock
OPENED = 50e-9      # when the top plate's switch begins to open

LOOP_END = 12e-6
FOSC = N / TREF


class Deck(cases.Case):
    """A netlist from a template, in the form the benchmark's tools want."""

    def __init__(self, name, text, saves):
        super().__init__(name, [cases.Probe(s) for s in saves])
        self._text = text

    def text(self):
        return self._text


class Simulator:
    def __init__(self, exe, work, lib, jobs, temp, timeout, loose=1.0, plant=None, method=None, max_step=None):
        self.exe, self.work, self.jobs, self.timeout = exe, work, jobs, timeout
        self.sim = "ngspice" if "ngspice" in Path(exe).name else "sumac"
        self.lib = lib or {"ngspice": "ng", "sumac": "comb"}[self.sim]
        self.temp, self.loose, self.max_step = temp, loose, max_step
        self.options = " ".join(([plant] if plant else []) + ([f"method={method}"] if method else []))
        simulators.WORK = work
        if self.sim == "ngspice":
            simulators.NGSPICE["std"] = Path(exe)
        simulators.library(self.lib)      # written once, before threads want it

    def settings(self, reltol, tight=False):
        reltol *= 1.0 if tight else self.loose
        return simulators.Settings(sim=self.sim, lib=self.lib, reltol=reltol, temp=self.temp, sumac=self.exe,
                                   max_step=self.max_step, tight=tight and self.sim == "ngspice")

    def deck(self, tag, text, saves):
        """The deck with the planted options, if there are any."""
        if self.options:
            head, tran, tail = text.partition("\n.tran")
            text = f"{head}\n.options {self.options}{tran}{tail}" if tran else text
        return Deck(tag, text, saves)

    def run(self, tag, text, saves, reltol, tight=False):
        folder = self.work / tag
        try:
            result = simulators.run(self.deck(tag, text, saves), self.settings(reltol, tight), folder, self.timeout)
            if self.sim == "sumac":
                # The command counts evaluations without derivatives by themselves, the library counts all.
                counts = json.loads((folder / "stats.json").read_text())["analyses"]
                result.stats["evaluations"] += sum(a.get("checks", 0) for a in counts)
            return result
        finally:
            for raw in folder.glob("*.raw"):
                raw.unlink()

    def at_rest(self, text, saves):
        """A run of the circuit as it is, without what was planted."""
        folder = self.work / "at-rest"
        try:
            return simulators.run(Deck("at-rest", text, saves), self.settings(1e-6, tight=True), folder, self.timeout)
        finally:
            for raw in folder.glob("*.raw"):
                raw.unlink()

    def sweep(self, tag, make, source, values, saves, reltol):
        """make(value) for each value: a list of Results or SimErrors.  ngspice
        reads the kit for 5 to 15 s, so it gets one deck and alters the source
        before each analysis."""
        if self.sim == "sumac":
            def one(numbered):
                k, value = numbered
                try:
                    return self.run(f"{tag}-{k}", make(value), saves, reltol)
                except SimError as e:
                    return e
            with ThreadPoolExecutor(self.jobs) as pool:
                return list(pool.map(one, enumerate(values)))
        case, s, folder = self.deck(tag, make(values[0]), saves), self.settings(reltol), self.work / tag
        plain = simulators.deck

        def altered(case, s, repeats=None):
            text, kind, line = plain(case, s, repeats)
            head, *analyses = text.split("option reltol=")
            return head + "".join(f"alter {source} dc = {v!r}\noption reltol={a}"
                                  for v, a in zip(values, analyses, strict=True)), kind, line
        simulators.deck = altered
        try:
            return simulators.run_all(case, [s] * len(values), folder, self.timeout)
        finally:
            simulators.deck = plain
            for raw in folder.glob("*.raw"):
                raw.unlink()


KNOWN, MARK = "known answer", "mark"


class Report:
    def __init__(self):
        self.verdicts, self.numbers = {KNOWN: [], MARK: []}, []
        self.taken = {}         # {(circuit, tolerance, measure): value} for the marks

    def say(self, verdict, text, kind=KNOWN, **numbers):
        self.verdicts[kind].append(verdict)
        self.numbers.append(dict(verdict=verdict, kind=kind, text=text, **numbers))
        print(f"{verdict:6} {kind:12} {text}", flush=True)

    def note(self, text):
        self.numbers.append(dict(verdict="note", text=text))
        print(f"note   {text}", flush=True)

    def measure(self, circuit, reltol, **values):
        for name, value in values.items():
            self.taken[circuit, marks.tolerance(reltol), name] = value

    def right(self, kind=None):
        """Whether every check of a kind passed, or of both."""
        return all(v == "PASS" for k, vs in self.verdicts.items() if kind in (None, k) for v in vs)

    def last_line(self):
        def count(verdicts):
            return f"{verdicts.count('PASS')} of {len(verdicts)}"
        every = [v for vs in self.verdicts.values() for v in vs]
        return (f"{count(every)} checks pass: {count(self.verdicts[KNOWN])} known answers, "
                f"{count(self.verdicts[MARK])} marks")


def effort(results):
    """(analysis seconds, accepted steps, evaluations of the devices) of each run
    that ended.  ngspice counts iterations for the last."""
    return [(r.stats["analysis_s"], r.stats["accepted"], r.stats.get("evaluations", r.stats.get("iterations", 0)))
            for r in results if not isinstance(r, SimError)]


# The converter --------------------------------------------------------------

class FormA:
    name, mark = "form A", "converter-A"

    def __init__(self, simulator, variant):
        self.simulator, self.variant = simulator, variant
        self.points = 7 if simulator.sim == "ngspice" else 1

    def convert(self, inputs, reltol):
        """The code, UNDECIDED or a SimError for each input in LSB, and the effort."""
        saves = ["outp", "outn"] + [f"h{b}" for b in range(BITS)]
        results = self.simulator.sweep("sar", lambda volts: circuits.sar(volts, **self.variant), "vin",
                                       [x * LSB for x in inputs], saves, reltol)
        codes = [r if isinstance(r, SimError) else self.code(r) for r in results]
        return codes, effort(results)

    @staticmethod
    def code(r):
        code = 0
        for b in range(BITS):
            t = circuits.slot(b) + circuits.STROBE_OFF
            apart = measure.value_at(r.axis, r.data["outp"], t) - measure.value_at(r.axis, r.data["outn"], t)
            held = r.data[f"h{b}"][-1]
            if abs(apart) < 1.6 or 0.3 < held < 1.5:
                return UNDECIDED
            code |= (held > 0.9) << b
        return code


class FormB:
    """The register in Python.  Everything the analog part does with time, the
    sampling switches and the comparator's clock, stays in the deck; the program
    reads the comparator at the end of each strobe and sets the bits, with the
    edges of form A."""
    name, mark = "form B", "converter-B"
    points = 1

    def __init__(self, simulator, variant, sumac):
        self.simulator, self.variant, self.sumac = simulator, variant, sumac

    def one(self, x, reltol):
        deck = self.simulator.deck("sarb", circuits.sar(x * LSB, logic=False, **self.variant), ["outp", "outn"])
        settings = self.simulator.settings(reltol)
        text, _, _ = simulators.deck(deck, settings)
        c = self.sumac.loads(text, temp=settings.temp, reltol=settings.reltol, threads=1)
        sim = c.simulation()
        # The process of form A has a time limit, and so has the library.
        limit = threading.Timer(self.simulator.timeout, sim.cancel.request)
        limit.daemon = True
        limit.start()
        try:
            for b in range(BITS):
                sim.control(f"vd{b}", 0.0)
            sim.start(step=1e-9, stop=circuits.END, max_step=settings.max_step)
            edge, code = 200e-12, 0
            # As in form A the first trial is up before the array leaves the input.
            sim.advance(45e-9)
            sim.set(f"vd{BITS - 1}", 1.8, ramp=edge)
            for b in reversed(range(BITS)):
                start = circuits.slot(b)
                if b < BITS - 1:
                    sim.advance(start)
                    sim.set(f"vd{b}", 1.8, ramp=edge)
                    if not code >> (b + 1) & 1:
                        sim.set(f"vd{b + 1}", 0.0, ramp=edge)
                sim.advance(start + circuits.STROBE_OFF)
                apart = sim["outp"] - sim["outn"]
                if abs(apart) < 1.6:
                    return UNDECIDED, sim.counts
                code |= (apart > 0) << b
            return code, sim.counts
        finally:
            limit.cancel()

    def convert(self, inputs, reltol):
        def timed(x):
            start = time.perf_counter()
            try:
                code, counts = self.one(x, reltol)
                return code, (time.perf_counter() - start, counts["accepted"], counts["evaluations"])
            except self.sumac.Cancelled:
                return SimError(f"the library: no result after {self.simulator.timeout:g} s"), None
            except self.sumac.SumacError as e:
                # The engine may refuse a circuit or a step.  Anything else it
                # says through the library is a fault, its own or this program's.
                own = (self.sumac.SolveError, self.sumac.NetlistError, self.sumac.BuildError,
                       self.sumac.UnsupportedError)
                return (Refused if isinstance(e, own) else SimError)(str(e)), None
        # Each conversion has a circuit of its own, and the library lets them run side by side.
        with ThreadPoolExecutor(self.simulator.jobs) as pool:
            done = list(pool.map(timed, inputs))
        return [code for code, _ in done], [w for _, w in done if w]


def python_package(exe):
    """(the package with the library that belongs to EXE, or None; why not;
    whether a library was named at all)."""
    if not os.environ.get("SUMAC_LIBRARY"):
        beside = [p for p in Path(exe).parent.glob("*sumac_capi.*") if p.suffix in (".dylib", ".so", ".dll")]
        if not beside:
            return None, "no libsumac_capi beside EXE and no SUMAC_LIBRARY", False
        os.environ["SUMAC_LIBRARY"] = str(beside[0])
    sys.path.insert(0, str(HERE.parents[1] / "python"))
    try:
        import sumac
    except (ImportError, OSError) as e:
        return None, str(e), True
    return sumac, "", True


def reason(error):
    """The simulator's own words, or what became of it if it said nothing."""
    lines = str(error).splitlines()
    last = (lines[-1] if lines else "").strip()
    return re.sub(r"; \S+ says:$", " and not a word", last)[:160]


def without(error):
    """(verdict, word) for a run that gave no result."""
    return ("HONEST", "refused") if refused(error) else ("FAIL", "no result")


def cost(work):
    if not work:
        return "no run ended"
    seconds, steps = (statistics.median(w[k] for w in work) for k in (0, 1))
    return f"{seconds:.2f} s and {steps:.0f} steps a run"


def check_codes(report, form, centres, reltol):
    codes, work = form.convert([k + 0.5 for k in centres], reltol)
    wrong = {k: c for k, c in zip(centres, codes) if isinstance(c, int) and c != k}
    open_ = [k for k, c in zip(centres, codes) if c == UNDECIDED]
    honest = [c for c in codes if isinstance(c, SimError) and refused(c)]
    broken = [c for c in codes if isinstance(c, SimError) and not refused(c)]
    verdict = "FAIL" if wrong or open_ or broken else "HONEST" if honest else "PASS"
    text = f"converter, {form.name}, {reltol:g}: codes at {len(centres)} centres: {len(wrong)} wrong"
    text += f" {wrong}" if wrong else ""
    text += f", {len(open_)} undecided, {len(honest)} refused"
    text += f" ({reason(honest[0])})" if honest else ""
    text += f", {len(broken)} without a result ({reason(broken[0])})" if broken else ""
    report.say(verdict, f"{text}; {cost(work)}", what="codes", form=form.name, reltol=reltol,
               codes={k: str(c) for k, c in zip(centres, codes)}, work=work)
    if len(work) == len(centres):
        report.measure(form.mark, reltol, steps=statistics.mean(w[1] for w in work),
                       evaluations=statistics.mean(w[2] for w in work))


def find_levels(form, ks, reltol):
    """{k: c_k in LSB}, or a SimError if a run was refused, or a text that says
    what was wrong; the work done; and {k: how far apart two decisions were that
    contradict each other, in LSB}.  All k are searched side by side, so that a
    simulator that reads the kit slowly does so a few times only."""
    low, high, found, work, disorder = {}, {}, {}, [], {}
    reach = {k: 0.02 for k in ks}
    while True:
        probes = []
        for k in ks:
            if k in found:
                continue
            if k in low and k in high:
                n = form.points
                probes += [(k, low[k] + (high[k] - low[k]) * (j + 1) / (n + 1)) for j in range(n)]
            else:
                probes += [(k, EXPECTED - reach[k])] if k not in low else []
                probes += [(k, EXPECTED + reach[k])] if k not in high else []
        if not probes:
            return found, work, disorder
        codes, done = form.convert([k + c for k, c in probes], reltol)
        work += done
        for (k, c), code in zip(probes, codes):
            if isinstance(code, SimError):
                return code, work, disorder
            if code == UNDECIDED:
                # Never a code.  Within 70 uV of the threshold it may be the
                # comparator's own limit, and then this is the level.
                if k not in low or k not in high or high[k] - low[k] > 0.02:
                    return f"undecided at an input of {k + c:.4f} LSB", work, disorder
                found[k] = c
            elif code not in (k - 1, k):
                return f"code {code} at an input of {k + c:.4f} LSB", work, disorder
            elif code < k:
                low[k] = max(low.get(k, c), c)
            else:
                high[k] = min(high.get(k, c), c)
        for k in ks:
            if k in found:
                continue
            if k in low and k in high:
                if low[k] > high[k]:
                    # Several inputs of one round: one is decided as above the
                    # level and a higher one as below it.  The level is somewhere between.
                    disorder[k] = low[k] - high[k]
                if high[k] - low[k] <= WIDTH:
                    found[k] = 0.5 * (low[k] + high[k])
            elif reach[k] > 0.4:
                return f"no level within {reach[k]:.2g} LSB of {k + EXPECTED:.2f} LSB", work, disorder
            else:
                reach[k] *= 2.5


def tolerance_lsb(reltol):
    return (circuits.VREF * reltol + VNTOL) / LSB


class AtRest:
    """What leaks do to the converter, from the DC sweep circuits.plates at 1e-6.
    It is the circuit's own doing, so planted faults and --loose stay out of it."""

    def __init__(self, simulator, corner, unit):
        r = simulator.at_rest(circuits.plates(corner), ["xs.b", "xh.b", "xl.b", "i(vtop)"])
        self.axis, self.data, self.unit = r.axis, r.data, unit

    def at(self, name, volts):
        return measure.value_at(self.axis, self.data[name], volts)

    def leak(self, volts):
        """The current out of the top plate at a voltage, in amperes."""
        return -self.at("i(vtop)", volts)

    def level(self, k, c):
        """How far the leaks move the level k, which is at k + c, in LSB."""
        vin = (k + c) * LSB
        ground, reference = self.at("xl.b", vin), self.at("xh.b", vin) - circuits.VREF
        sampled = self.at("xs.b", vin) - vin
        units = 2**BITS
        plates = ((units - k) * ground + k * reference) / units - sampled
        # The top plate stands at the common mode until the first trial, then where
        # each trial puts it, up to the clock of the trial that decides about k.
        charge, code = self.leak(circuits.VCM) * (circuits.FIRST - OPENED), 0
        for b in reversed(range(BITS)):
            trial = code | 1 << b
            charge += self.leak(circuits.VCM - vin + trial * LSB) * (READ_AT if trial == k else SLOT)
            if trial == k:
                break
            code = trial if trial < k else code
        return (plates - charge / (units * self.unit)) / LSB


class NoLeaks:
    """The standard circuit up to 27 C, where the leaks are gmin and move the levels
    by a fifth of a step of the search.  Nothing is taken from the simulator."""

    def leak(self, volts):
        return GMIN * volts

    def level(self, k, c):
        return 0.0


def check_levels(report, form, ks, reltol, rest, other=None):
    """`other`: the levels of form A, for form B to agree with."""
    levels, work, disorder = find_levels(form, ks, reltol)
    title = f"converter, {form.name}, {reltol:g}: "
    if isinstance(levels, SimError):
        verdict, word = without(levels)
        report.say(verdict, title + f"levels: {word} ({reason(levels)})", what="levels", form=form.name, reltol=reltol)
        return None
    if isinstance(levels, str):
        report.say("FAIL", title + f"levels: {levels}", what="levels", form=form.name, reltol=reltol)
        return None
    c = list(levels.values())
    raw, bound = max(c) - min(c), 2 * tolerance_lsb(reltol) + WIDTH
    leaks = {k: rest.level(k, v) for k, v in levels.items()}
    own = [levels[k] - leaks[k] for k in levels]
    spread, moved = max(own) - min(own), max(leaks.values()) - min(leaks.values())
    each = " ".join(f"{k}:{v:+.4f}" for k, v in levels.items())
    apart = max(disorder.values(), default=0.0)
    report.say("PASS" if spread <= bound and apart <= bound else "FAIL",
               f"{title}spread of {len(c)} levels {spread:.4f} LSB (limit {bound:.4f}), "
               + (f"without the {moved:.4f} LSB that the circuit's leaks spread them by ({raw:.4f} with it), " if moved else "")
               + f"mean c {statistics.mean(c):+.4f}; "
               + (f"decisions contradict each other over up to {apart:.4f} LSB (same limit); " if disorder else "")
               + f"{each}; {len(work)} runs, {cost(work)}",
               what="levels", form=form.name, reltol=reltol, spread=spread, bound=bound, mean=statistics.mean(c),
               levels=levels, leaks=leaks, disorder=disorder, work=work)
    report.measure(form.mark, reltol, spread=spread, offset=abs(statistics.mean(c) - STORED["offset"]))
    if other:
        # Two results, each within e of the truth, and two searches.
        apart = max(abs(levels[k] - other[k]) for k in levels if k in other)
        report.say("PASS" if apart <= bound else "FAIL",
                   f"{title}levels within {apart:.4f} LSB of form A's (limit {bound:.4f})",
                   what="agreement", reltol=reltol, apart=apart, bound=bound)
    return levels


def small(volts):
    return f"{1e3 * volts:.3g} mV" if volts >= 1e-3 else f"{1e6 * volts:.3g} uV"


def allowance(pattern, first, last, end, unit):
    """What the convergence test lets a simulator add to the charge of the top
    plate, in volts for a reltol of 1 and in volts for abstol, from the trial
    `first` (-1: from the opening of the switch) to the trial `last`, or on to the
    end of the run."""
    def share(b):
        return unit * 2**b
    moved = 0.0
    for t in range(first + 1, last + 1):
        # The array comes from the input, half the reference here, or from the trial before.
        before = [circuits.VCM if t == 0 else circuits.VREF * (pattern[t - 1] >> b & 1) for b in range(BITS)]
        after = [circuits.VREF * (pattern[t] >> b & 1) for b in range(BITS)]
        top = sum(share(b) * (y - x) for b, (x, y) in enumerate(zip(before, after))) / (unit * 2**BITS)
        moved += max(share(b) * abs(y - x - top) for b, (x, y) in enumerate(zip(before, after)))
    strobes = last - first - (first < 0) + end
    seconds = (circuits.END if end else circuits.FIRST + last * SLOT + READ_AT) - (
        OPENED if first < 0 else circuits.FIRST + first * SLOT + READ_AT)
    ctop = CTOP * unit / UNIT
    return (moved + strobes * 2 * KICK) / ctop, ABSTOL * seconds / ctop


def check_plate(report, simulator, variant, reltol, rest, known):
    """The return and the end of the top plate.  `known`: the stored end values are
    those of this circuit."""
    unit = variant["unit"]

    def one(name):
        try:
            return simulator.run(f"plate-{name}-{marks.tolerance(reltol)}", circuits.patterned(PATTERNS[name], **variant),
                                 ["top"], reltol)
        except SimError as e:
            return e
    with ThreadPoolExecutor(simulator.jobs) as pool:
        results = dict(zip(PATTERNS, pool.map(one, PATTERNS)))
    returns, ends, drift = [], [], None
    for name, r in results.items():
        pattern = PATTERNS[name]
        title = f"converter, top plate, {reltol:g}: codes {pattern[0]} and {pattern[1]} in turn: "
        if name == "held":
            title = f"converter, top plate, {reltol:g}: code {pattern[0]} held: "
        if isinstance(r, SimError):
            verdict, word = without(r)
            report.say(verdict, f"{title}{word} ({reason(r)})", what="plate", pattern=name, reltol=reltol)
            continue
        top = [measure.value_at(r.axis, r.data["top"], circuits.FIRST + k * SLOT + READ_AT) for k in range(BITS)]
        end = r.data["top"][-1]
        # What leaks out from the first reading to each of the others.
        lost = [0.0]
        for a, b in zip(top, top[1:]):
            lost.append(lost[-1] + rest.leak(0.5 * (a + b)) * SLOT / (CTOP * unit / UNIT))
        reading = reltol * max(map(abs, top)) + VNTOL
        # Each return has a limit of its own.  `off` is the one nearest to its limit, which
        # decides, and `widest` the largest, which the line tells and the mark holds.
        off, share, adds, widest = 0.0, 0.0, 0.0, 0.0
        for k, code in enumerate(pattern):
            first = pattern.index(code)
            if k > first:
                relative, absolute = allowance(pattern, first, k, False, unit)
                piles = reltol * relative + absolute
                this = abs(top[k] - top[first] + lost[k] - lost[first])
                widest = max(widest, this)
                if this / (2 * reading + piles) >= share:
                    off, share, adds = this, this / (2 * reading + piles), piles
        bound = 2 * reading + adds
        text = f"returns within {1e6 * widest:.4f} uV"
        if widest > off:
            text += f", nearest to its limit the one of {1e6 * off:.4f} uV"
        text += f" (limit {small(bound)}, {small(adds)} of it for errors that add up)"
        numbers = dict(off=off, bound=bound, adds=adds, widest=widest, top=top, end=end)
        good = off <= bound
        if name == "held":
            slope, leak = (top[-1] - top[0]) / (BITS - 1), lost[-1] / (BITS - 1)
            drift = abs(slope + leak)
            text += f", drifts {1e9 * slope:+.2f} nV a trial where the leak takes {-1e9 * leak:+.2f}"
            numbers.update(slope=slope, leak=leak)
        else:
            returns.append(widest)
        text += f"; ends at {end:.9f} V"
        if known:
            relative, absolute = allowance(pattern, -1, BITS - 1, True, unit)
            far, most = end - STORED[f"end-{name}"], reading + 1e-9 + reltol * relative + absolute
            good = good and abs(far) <= most
            ends.append(abs(far))
            text += f", {1e6 * far:+.4f} uV from the reference (limit {small(most)})"
            numbers.update(far=far, most=most)
        report.say("PASS" if good else "FAIL", f"{title}{text}; {cost(effort([r]))}".replace(" a run", ""),
                   what="plate", pattern=name, reltol=reltol, **numbers)
    work = effort(results.values())
    if len(work) == len(PATTERNS):
        report.measure("converter-plate", reltol, drift=1e9 * drift, steps=sum(w[1] for w in work),
                       evaluations=sum(w[2] for w in work), **{"return": 1e9 * max(returns)})
        if ends:
            report.measure("converter-plate", reltol, end=1e9 * max(ends))


def converter(report, simulator, variant, reltols, quick, forms, known):
    centres, ks = (QUICK_CENTRES, QUICK_LEVELS) if quick else (CENTRES, LEVELS)
    a, b = FormA(simulator, variant), None
    if "b" in forms and simulator.sim == "sumac":
        package, why, named = python_package(simulator.exe)
        if package:
            b = FormB(simulator, variant, package)
            # It may be another build than EXE: say what is judged.
            report.note(f"converter, form B runs in the library {os.environ['SUMAC_LIBRARY']}")
        elif named:
            # The caller meant form B to run: without it the table would be shorter and still all PASS.
            report.say("FAIL", f"converter, form B: the library does not load: {why[:300]}", what="library")
        else:
            report.note(f"converter, form B not run: {why}")
    rest = NoLeaks()
    if simulator.temp > 27.0 or variant["corner"] != "tt":
        try:
            rest = AtRest(simulator, variant["corner"], variant["unit"])
        except SimError as e:
            verdict, word = without(e)
            report.say(verdict, f"converter: what the leaks do to it: {word} ({reason(e)})", what="leaks")
            return
    if not known:
        report.note("converter, top plate: this is not the circuit whose end values are stored; they are not judged")
    for r in reltols:
        check_plate(report, simulator, variant, r, rest, known)
        levels = None
        if "a" in forms:
            check_codes(report, a, centres, r)
            levels = check_levels(report, a, ks, r, rest)
        if b:
            check_codes(report, b, centres, r)
            check_levels(report, b, ks, r, rest, levels)


# The loop --------------------------------------------------------------------

READ = measure.Reading(cubic=True)


def rises(r, name, after=0.0):
    return READ.crossings(r.axis, r.data[name], 0.9, True, after)


def frequency(simulator, vc, corner, reltol, work):
    """The oscillator alone.  It has settled 200 ns after the supply."""
    r = simulator.run("oscillator", circuits.oscillator(vc, 1e-6, corner=corner), ["osc"], reltol, tight=True)
    work += effort([r])
    t = rises(r, "osc", 0.3e-6)
    if len(t) < 10:
        raise SimError(f"the oscillator alone made {len(t)} edges in 700 ns")
    return (len(t) - 1) / (t[-1] - t[0])


def free_running(simulator, corner, reltol):
    """(V*, slope there in Hz/V, effort): where the oscillator alone runs at N
    times the reference, by the secant rule."""
    v, work = [0.84, 0.86], []
    f = [frequency(simulator, x, corner, reltol, work) for x in v]
    while abs(f[-1] / FOSC - 1) > 1e-6 and len(v) < 8:
        v.append(v[-1] + (FOSC - f[-1]) * (v[-1] - v[-2]) / (f[-1] - f[-2]))
        f.append(frequency(simulator, v[-1], corner, reltol, work))
    if abs(f[-1] / FOSC - 1) > 1e-6:
        raise SimError(f"no control voltage for {FOSC:g} Hz found: {f[-1]:g} Hz at {v[-1]:g} V")
    slope = slope_at_last(v, f)
    return v[-1] + (FOSC - f[-1]) / slope, slope, work


def slope_at_last(v, f):
    """The slope at the last point of the parabola through the first two points
    and the last: at 0.80 or 0.93 V it is not what it is between 0.84 and 0.86 V."""
    first = (f[1] - f[0]) / (v[1] - v[0])
    if v[-1] in v[:2]:
        return first
    second = ((f[-1] - f[1]) / (v[-1] - v[1]) - first) / (v[-1] - v[0])
    return first + second * (2 * v[-1] - v[0] - v[1])


def locked(r):
    """What the last 20 reference periods hold."""
    ref, osc, div = (rises(r, n) for n in ("ref", "osc", "div"))
    if len(ref) < 23:
        raise SimError(f"{len(ref)} reference edges")
    # The last edge of the reference may lack its partner.
    ref = ref[-22:-1]
    # At lock the edges of all three nearly coincide.  They are counted from a
    # moment between two edges of the oscillator.
    a, b = (t + 0.4 / FOSC for t in (ref[0], ref[-1]))
    out = {"osc": sum(a < t <= b for t in osc), "div": sum(a < t <= b for t in div),
           "vc": READ.mean(r.axis, r.data["vc"], a, b),
           "ripple": READ.peak_to_peak(r.axis, r.data["vc"], a, b)}
    late = [min((d - t for d in div), key=abs, default=TREF) for t in ref]
    out["phase"], out["moves"] = statistics.mean(late), max(late) - min(late)
    first = next((k for k, t in enumerate(osc) if t > a), len(osc))
    if first + 20 * N < len(osc):
        periods = [[osc[first + N * j + i + 1] - osc[first + N * j + i] for j in range(20)] for i in range(N)]
        out["jitter"] = max(statistics.stdev(p) for p in periods)
    return out


def check_star(report, star, slope, tight, work):
    """V* against the stored one."""
    # 5 reltol for the period of an oscillator, as in the control check, and the 1 uV
    # to which the reference is known.
    off, limit = star - STORED["vstar"], 5 * tight * FOSC / abs(slope) + 1e-6
    report.say("PASS" if abs(off) <= limit else "FAIL",
               f"oscillator, {tight:g}: V* {star:.7f} V, {1e6 * off:+.2f} uV from the reference (limit {1e6 * limit:.1f}); {cost(work)}",
               what="star", reltol=tight, star=star, off=off, limit=limit)
    report.measure("oscillator", tight, vstar=1e6 * abs(off))


def loop(report, simulator, corner, reltols, quick, known):
    """The oscillator's V* and the loops run side by side, as many as --jobs says."""
    tight = 1e-5 if quick or simulator.sim == "ngspice" else 1e-6

    def one(r):
        return simulator.run(f"pll-{marks.tolerance(r)}", circuits.pll(LOOP_END, corner=corner),
                             ["vc", "osc", "div", "ref"], r)
    with ThreadPoolExecutor(simulator.jobs) as pool:
        # The longest first, so that they do not wait for each other at the end.
        star = pool.submit(free_running, simulator, corner, tight)
        runs = {r: pool.submit(one, r) for r in sorted(reltols)}
        judge_loop(report, star, runs, reltols, tight, known)


def judge_loop(report, free, runs, reltols, tight, known):
    period = 1 / FOSC
    filt = {name: p.default for name, p in inspect.signature(circuits.pll).parameters.items()}
    try:
        star, slope, work = free.result()
        report.note(f"loop: the oscillator alone at {tight:g} runs at 80 MHz with {star:.6f} V, "
                    f"slope {slope / 1e6:.1f} MHz/V")
        if known:
            check_star(report, star, slope, tight, work)
        else:
            report.note(f"oscillator: the reference of V*, {STORED['vstar']} V, is for the combined library, tt and 27 C; not judged")
        report.measure("oscillator", tight, steps=statistics.mean(w[1] for w in work),
                       evaluations=statistics.mean(w[2] for w in work))
    except SimError as e:
        star, slope = None, e
        if known:
            verdict, word = without(e)
            report.say(verdict, f"oscillator, {tight:g}: no V*: {word} ({reason(e)})", what="star", reltol=tight)
    for r in reltols:
        title = f"loop, {r:g}: "
        try:
            result = runs[r].result()
            m = locked(result)
        except SimError as e:
            verdict, word = without(e)
            for what in ("count", "control voltage", "jitter"):
                report.say(verdict, f"{title}{what}: {word} ({reason(e)})", what=what, reltol=r)
            continue
        work = effort([result])
        done = cost(work).replace(" a run", "")
        report.measure("loop", r, steps=work[0][1], evaluations=work[0][2], moves=1e15 * m["moves"])
        allowed = 2 * r * period
        good = m["osc"] == 20 * N and m["div"] == 20 and m["moves"] <= 2 * N * allowed
        report.say("PASS" if good else "FAIL",
                   f"{title}{m['osc']} edges of the oscillator and {m['div']} of the divider in 20 periods (160 and 20); "
                   f"divider {m['phase'] * 1e12:.2f} ps after the reference, moves {m['moves'] * 1e15:.1f} fs "
                   f"(limit {2 * N * allowed * 1e15:.0f}); {done}", what="count", reltol=r, **m,
                   seconds=result.stats["analysis_s"], steps=result.stats["accepted"])
        if star is None:
            # An oscillator that stands still, or runs at 80 MHz nowhere, is a wrong answer.
            report.say(without(slope)[0], f"{title}control voltage: no V* ({reason(slope)})", what="control", reltol=r)
        else:
            error = (m["vc"] - star) * slope / FOSC
            # The loop's run, the run that gave V*, and the ripple that the circuit must have, if the
            # oscillator listened at its peak only: what the leak took in a period comes back at once on C1.
            limit = 5 * r + 5 * tight + star * TREF / (filt["leak"] * filt["c1"]) * abs(slope) / FOSC
            report.measure("loop", r, frequency=abs(error) / r)
            # A loop that is not locked has no frequency error to speak of.
            report.say("PASS" if good and abs(error) <= limit else "FAIL",
                       f"{title}mean control voltage {m['vc']:.6f} V, V* {star:.6f} V: frequency error {error:+.2e} "
                       f"or {error / r:+.2f} reltol (limit {limit:.1e}), ripple {m['ripple'] * 1e6:.0f} uV", what="control", reltol=r,
                       vc=m["vc"], star=star, slope=slope, error=error, limit=limit)
        if "jitter" not in m:
            report.say("FAIL", f"{title}jitter: too few edges", what="jitter", reltol=r)
        else:
            report.measure("loop", r, jitter=1e15 * m["jitter"])
            report.say("PASS" if m["jitter"] <= allowed else "FAIL",
                       f"{title}largest deviation of the eight periods {m['jitter'] * 1e15:.1f} fs, {m['jitter'] / period:.1e} "
                       f"of a period (limit {allowed * 1e15:.0f} fs)", what="jitter", reltol=r, jitter=m["jitter"])


def judge_by_marks(report, args, why):
    """Compares with the marks, or writes them, or says why neither is done.
    `why`: the reasons for which they do not apply."""
    path = Path(args.marks)
    subset = "quick" if args.quick else "full"
    complete = not (args.only or args.reltol or args.forms != "a,b")
    held, unread = {}, None
    try:
        held = marks.read(path.read_text())
    except (OSError, ValueError, marks.Bad) as e:     # ValueError: bytes that are no text
        unread = e
    if args.record:
        obstacles = why + ([] if complete else ["--only, --reltol or --forms leaves something out"])
        if not report.right(KNOWN):
            obstacles.append("a known answer is wrong or missing")
        if unread and path.exists():
            obstacles.append(f"the marks that are there cannot be read: {unread}")
        lost = [k for k in held if k[0] == subset and k[1:] not in report.taken]
        if lost:
            # Without the library, for one, form B is not run.  A mark is never dropped silently.
            obstacles.append(f"{len(lost)} marks were not measured, the first is {marks.key_text(min(lost))}; "
                             "delete their lines first if that is meant")
        if obstacles:
            report.say("FAIL", f"nothing recorded: {'; '.join(obstacles)}", MARK)
            return
        try:
            path.write_text(marks.write(marks.update(held, report.taken, subset)))
        except OSError as e:
            report.say("FAIL", f"nothing recorded: {e}", MARK)
            return
        report.note(f"{len(report.taken)} marks of the {subset} subset written to {path}")
        for text in marks.moved(held, report.taken, subset):
            report.note(text)
        return
    if args.no_marks:
        report.note("marks not applied: --no-marks")
        return
    if why and not args.judge_marks:
        report.note(f"marks not applied, they are for the standard circuit and this engine: {', '.join(why)}")
        return
    if unread:
        report.say("FAIL", f"the marks cannot be read: {unread}", MARK)
        return
    for verdict, text, numbers in marks.judge(report.taken, held, subset, complete):
        if verdict == "note":
            report.note(text)
        else:
            report.say(verdict, text, MARK, **numbers)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--work", required=True)
    ap.add_argument("--quick", action="store_true")
    ap.add_argument("--only", choices=("converter", "loop"))
    ap.add_argument("--reltol", help="tolerances, with commas between them")
    ap.add_argument("--forms", default="a,b", help="of the converter: a, b or a,b")
    ap.add_argument("--lib", choices=simulators.LIBS, help="library of the kit: ng is ngspice's default, comb Sumac's")
    ap.add_argument("--jobs", type=int, default=2, help="sumac processes at a time (2)")
    ap.add_argument("--timeout", type=float, default=1800,
                    help="seconds for one process, or for one conversion in the library")
    ap.add_argument("--corner", default="tt")
    ap.add_argument("--temp", type=float, default=27.0)
    ap.add_argument("--marks", default=str(marks.FILE), metavar="FILE", help="the marks to compare with (marks.txt beside this file)")
    ap.add_argument("--no-marks", action="store_true", help="known answers only")
    ap.add_argument("--record", action="store_true",
                    help="write the marks of this subset from this run instead of comparing; refused if a known answer is wrong")
    damage = ap.add_argument_group(
        "to test the checker: faults planted to see that the checks can fail, and changes to see that they do not when they should not")
    damage.add_argument("--plant", metavar="OPTIONS", help="text for a .options line in every transient deck, e.g. 'gmin=1e-9 trtol=70'")
    damage.add_argument("--method", choices=("trap", "gear"), help="the method of integration, as .options method=")
    damage.add_argument("--max-step", type=float, metavar="SECONDS", help="the largest time step, in place of the print step of 1 ns")
    damage.add_argument("--judge-marks", action="store_true",
                        help="judge by the marks although this is not the standard circuit or something is planted")
    damage.add_argument("--loose", type=float, default=1.0,
                        help="run at the tolerance times this and judge as if it were the tolerance")
    damage.add_argument("--unit", type=float, default=20e-15, help="unit capacitor of the converter in farads")
    damage.add_argument("--leak", type=float, help="ohms from the top plate to ground")
    damage.add_argument("--big", help="BIT:FACTOR, one capacitor of a wrong size")
    ap.add_argument("exe")
    ap.add_argument("env", nargs="*")
    a = ap.parse_args()
    for form in set(a.forms.split(",")) - {"a", "b"}:
        ap.error(f"--forms: '{form}' is none of the forms a and b")
    os.environ.update(e.split("=", 1) for e in a.env)
    work = Path(a.work).resolve()
    work.mkdir(parents=True, exist_ok=True)
    exe = shutil.which(a.exe) or a.exe
    simulator = Simulator(str(Path(exe).resolve()), work, a.lib, a.jobs, a.temp, a.timeout, a.loose,
                          a.plant, a.method, a.max_step)
    why = marks.reasons({**vars(a), "sim": simulator.sim, "lib": simulator.lib})
    # The stored voltages belong to the circuit, whoever simulates it and whatever is planted.
    same = simulator.lib == "comb" and a.corner == "tt" and a.temp == 27.0
    variant = {"unit": a.unit, "leak": a.leak, "corner": a.corner}
    if a.big:
        bit, factor = a.big.split(":")
        variant["big"] = (int(bit), float(factor))
    given = [float(r) for r in a.reltol.split(",")] if a.reltol else None

    report = Report()
    if a.only != "loop":
        converter(report, simulator, variant, given or ([1e-3, 1e-4] if a.quick else [1e-3, 1e-4, 1e-5, 1e-6]),
                  a.quick, a.forms.split(","), same and a.unit == UNIT)
    if a.only != "converter":
        loop(report, simulator, a.corner, given or ([1e-3, 1e-4] if a.quick else [1e-3, 1e-4, 1e-5]), a.quick, same)
    if not report.verdicts[KNOWN]:
        # Asked for a form that could not run, or for none: nothing was shown to be right.
        report.say("FAIL", "no check was run")
    judge_by_marks(report, a, why)
    (work / "results.json").write_text(json.dumps(report.numbers, indent=1))
    print(report.last_line())
    return 0 if report.right() else 1


if __name__ == "__main__":
    sys.exit(main())
