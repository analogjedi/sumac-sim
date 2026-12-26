# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Runs of a simulator, and the relations that must hold between them.

Each relation takes a deck, runs it once or more and says by how many tolerances
something that must be so is not so.  Only R8 knows the right answer, and only of
linear circuits.
"""
import math
import os
import random
import re
import shutil
import signal
import subprocess
import sys
import time
from bisect import bisect_left, bisect_right
from fractions import Fraction
from itertools import accumulate, cycle
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "referee"))
import rawfile  # noqa: E402
import simulators  # noqa: E402

import exact  # noqa: E402
import laws  # noqa: E402
from deck import GIVEN, Element, Groups, farads, held, is_charged  # noqa: E402
from distance import (ABSTOL, FIRST, ROUNDING, SLACK, VNTOL, Apart, Record, against_all, balance, beside, compare,  # noqa: E402
                      line_at, running, running_size)

LIMIT = 20.0        # tolerances: the limit of the circuit families
ROUNDED = 2.0       # tolerances: where only rounding may differ
# A run is right if it is within LIMIT of its own tolerances of the truth.  So a
# difference proves that one of two runs is wrong only if it is larger than two
# right runs can have: both at reltol, or one of them at reltol / 10.
PAIR, REFINED = 2 * LIMIT, LIMIT + LIMIT / 10
NG_TIGHT = "reltol=1e-6 abstol=1e-13 vntol=1e-7 chgtol=1e-16 trtol=1"   # TIGHT in families.py
ROWS = 60_000       # rows of a record that are read; a longer one is not judged
MOST = 1 << 29      # bytes: a run whose record grows beyond that is ended, for it would fill the disk
LINEAR = set("RCLKEFGHVI")


DISAGREE = "tight runs disagree"            # a note of a verdict
# The tightest tolerance at which the straight lines of a right record hold a flux within
# LIMIT.  Between two rows a line may be off by 3.4, 7.3, 15.6 and 33.7 tolerances at reltol
# 1e-2 to 1e-5, for the steps grow as reltol^(1/3), and its area by two thirds of that.
STRAIGHT = 1e-4


class Halt(Exception):
    """A run without a usable record.  `kind`: 'stop' (exit code above 0 and a
    message, which is the program's right), 'too long' (more rows than this tool
    reads, which says nothing), or 'crash', 'no end', 'not a number', 'cut
    short', which are defects.  `notes`: as those of a Verdict."""

    def __init__(self, kind, text):
        super().__init__(f"{kind}: {text}")
        self.kind, self.text, self.notes = kind, text, {}


def missing(kit, ngspice):
    """What a campaign needs and this machine lacks, as a message, or None."""
    library = Path(os.environ.get("SUMAC_SKY130") or simulators.library("ng"))
    if kit and not library.exists():
        return f"no SkyWater 130 kit at {library}; set SUMAC_SKY130, or SUMAC_REFEREE_ROOT as for tests/referee"
    if ngspice and not simulators.NGSPICE["std"].exists():
        return f"no ngspice at {simulators.NGSPICE['std']}; set SUMAC_REFEREE_ROOT as for tests/referee"
    return None


RUNNING = []        # the program that this process runs now; None while it is being started
TOLD = []           # how to leave, if that was asked for while a program was being started


def end(p):
    """End a program with all that it has started, and nothing else."""
    # Not collected yet, so its number still names the process group that it was
    # given, and no other: also where the program itself has ended and something
    # that it started has not.
    if p.returncode is None:
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass        # nothing of it is left that could be ended (macOS says the second)


def told_to_end(leave):
    """What a process of the fuzzer does with a signal that tells it to end: it ends
    the program that it runs, and leaves by `leave`."""
    def handler(*_):
        if None in RUNNING:
            TOLD.append(leave)      # launch() does it as soon as it knows the program
            return
        for p in RUNNING:
            end(p)
        leave(143)
    return handler


def launch(command, folder, seconds, env=None, record=None):
    """(exit code or None if it did not end, what it said).  The program gets a
    process group of its own, so that it can be ended with all that it has started:
    when its time is up or its record too large, and when this process is on its way out."""
    late = time.monotonic() + seconds
    RUNNING.append(None)
    try:
        p = subprocess.Popen(command, cwd=folder, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                             env=env, start_new_session=True)
    except BaseException:
        RUNNING.pop()
        if TOLD:
            TOLD.pop()(143)
        raise
    RUNNING[-1] = p
    try:
        if TOLD:
            end(p)
            TOLD.pop()(143)
        while True:
            left = late - time.monotonic()
            try:
                said = p.communicate(timeout=max(0.0, min(left, 1.0)))[0]
                return p.returncode, said.decode("utf-8", "replace")
            except subprocess.TimeoutExpired:
                if left <= 1.0 or record and size(record) > MOST:
                    return None, ""
    finally:
        if p.returncode is None:
            end(p)
            p.wait()
            p.stdout.close()
        RUNNING.pop()


def size(path):
    return path.stat().st_size if path.exists() else 0


class Runner:
    """Runs decks with one program in one folder, and remembers what came out."""

    def __init__(self, exe, folder, seconds=60.0, ngspice=False):
        self.exe, self.folder, self.seconds, self.ngspice = str(exe), Path(folder), seconds, ngspice
        self.kept, self.count, self.rows, self.tells_points = {}, 0, ROWS, True
        self.folder.mkdir(parents=True, exist_ok=True)
        self.env = dict(os.environ)
        self.env.setdefault("SUMAC_SKY130", str(simulators.library("ng")))

    def forget(self):
        self.kept.clear()

    def run(self, deck, reltol=None):
        """The record, or a Halt raised."""
        reltol = reltol or deck.reltol
        text = deck.text()
        key = (text, reltol)
        if key not in self.kept:
            try:
                self.kept[key] = self.fresh(deck, text, reltol)
            except Halt as e:
                self.kept[key] = e
        found = self.kept[key]
        if isinstance(found, Halt):
            raise found
        return found

    def fresh(self, deck, text, reltol):
        self.count += 1
        path, raw = self.folder / "deck.cir", self.folder / "out.raw"
        path.write_text(text)
        raw.unlink(missing_ok=True)
        command = [self.exe, "run", "deck.cir", "--raw", "out.raw", "--reltol", f"{reltol:g}", "--threads", "1", "--quiet"]
        code, said = launch(command, self.folder, self.seconds, self.env, raw)
        try:
            if code is None:
                how = f"within {self.seconds:g} s" if size(raw) <= MOST else f"within {MOST >> 20} MB of record"
                raise Halt("no end", f"{how} at reltol {reltol:g} and print step {deck.step:g}")
            said = " ".join(line for line in said.splitlines() if not line.startswith("warning:")).strip()
            if code != 0:
                honest = 0 < code < 128 and code != 3 and said and "panicked" not in said
                raise Halt("stop" if honest else "crash", f"exit code {code}: {said[-300:] or 'no message'}")
            if not raw.exists():
                raise Halt("crash", "exit code 0 and no record")
            if size(raw) > 8 * (1 + len(deck.saves())) * self.rows:
                raise Halt("too long", f"more than {self.rows} rows at reltol {reltol:g}")
            rec = usable(raw, deck)
            rec.is_point = self.points(command, raw, rec) if any(n.startswith("i(") for n in deck.saves()) else None
            return rec
        finally:
            raw.unlink(missing_ok=True)
            path.unlink(missing_ok=True)

    def points(self, command, raw, rec):
        """For every row of a record whether the circuit was solved there, or None if it was at all
        of them.  The program does not say so in the file, but it writes a file without the others."""
        if not self.tells_points:
            return None
        raw.unlink()
        code, said = launch([*command, "--points-only"], self.folder, self.seconds, self.env, raw)
        if code != 0:
            # An engine that has no such option has no such rows.
            self.tells_points = "unknown option" not in said
            return None
        times = set(rawfile.read(raw)[-1].axis)
        return None if len(times) == len(rec) else [t in times for t in rec.t]

    def second(self, deck):
        """The record of ngspice with tight tolerances."""
        lines = [f"* {deck.notes.get('title', '')}"]
        if deck.kit:
            lines.append(f'.lib "{self.env["SUMAC_SKY130"]}" tt')
        lines += deck.cards() + [f".options {NG_TIGHT}",
                                 ".save " + " ".join(s if s.startswith("i(") else f"v({s})" for s in deck.saves()),
                                 ".control", deck.analysis(), "write out.raw", "quit", ".endc", ".end"]
        folder = self.folder / "ngspice"
        folder.mkdir(exist_ok=True)
        try:
            (folder / "deck.cir").write_text("\n".join(lines) + "\n")
            (folder / ".spiceinit").write_text(simulators.spiceinit(1) if deck.kit else "set num_threads=1\n")
            _, said = launch([str(simulators.NGSPICE["std"]), "-b", "deck.cir"], folder, self.seconds * 5)
            if not (folder / "out.raw").exists() or re.search("too small|aborted|no convergence", said, re.I):
                raise Halt("stop", "ngspice has no result")
            return usable(folder / "out.raw", deck)
        finally:
            shutil.rmtree(folder, ignore_errors=True)


def usable(raw, deck):
    """The record in the file, if it covers the run and holds nothing but numbers."""
    try:
        plot = rawfile.read(raw)[-1]
    except (ValueError, KeyError, IndexError) as e:
        raise Halt("cut short", f"the record cannot be read: {e}")
    missing = [s for s in deck.saves() if s not in plot.data]
    if missing:
        raise Halt("cut short", f"the record lacks {missing[0]}")
    # Rows are finite and go forward in time, up to the end that was asked for.
    data = {s: plot.data[s] for s in deck.saves()}
    for name, column in [("time", plot.axis), *data.items()]:
        if not math.isfinite(math.fsum(column)) and not all(map(math.isfinite, column)):
            raise Halt("not a number", f"in {name}")
    t = plot.axis
    if any(b < a for a, b in zip(t, t[1:])):
        raise Halt("cut short", "the times of the record go backwards")
    if len(t) < 2 or abs(t[-1] / deck.stop - 1) > 1e-6:
        raise Halt("cut short", f"the record ends at {t[-1] if len(t) else 0:g} s, and the run at {deck.stop:g} s")
    return Record(t, data)


class Verdict:
    """`word`: holds, violated, adds up (the result is beyond the limit, and no step is to
    blame), no verdict, stop, or does not apply.  `off` is None where there is no number,
    as after a crash.  `notes` is what a deck must say
    for the relation to be checked in the same way again.  `proves` is False for a
    violated relation that right runs may violate too: something is not as it
    should be, but no result is shown to be wrong."""

    def __init__(self, word, off=0.0, what="", notes=None, proves=True):
        self.word, self.off, self.what, self.notes = word, off, what, dict(notes or {})
        self.proves = proves or word != "violated"


def spikes(deck):
    """Currents that may contain a charge moved in no time: those of elements in a
    loop of capacitors, diodes, transistors (which are capacitors too) and sources of
    voltage, one of them controlled or behavioural, in a circuit in which something
    jumps."""
    sudden = any(e.jumps or e.is_switch or e.kind == "B" and "tanh(v" in e.tail.replace(" ", "") for e in deck.elements)
    if not sudden:
        return set()
    stiff = [e for e in deck.elements if e.is_voltage or e.kind in "CD" or e.is_transistor]
    found = set()
    for e in stiff:
        if not e.is_voltage:
            continue
        rest = Groups()
        for other in stiff:
            if other is not e:
                for n in other.nodes[1:]:
                    rest.join(other.nodes[0], n)
        if rest.find(e.nodes[0]) == rest.find(e.nodes[1]):
            group = rest.find(e.nodes[0])
            loop = [e] + [o for o in stiff if o is not e and rest.find(o.nodes[0]) == group]
            if any(o.kind in "EHB" for o in loop) and any(o.kind in "CD" or o.is_transistor for o in loop):
                found.add(f"i({e.name.lower()})")
    return found


def noise(deck, rec):
    """For every recorded current the charge that rounding may move: a capacitor's
    current is the difference of two voltages, of which a double holds 16 digits,
    over a step that may be a femtosecond."""
    joined, at = Groups(), {}
    for e in deck.elements:
        if e.is_voltage and "0" not in e.nodes:
            joined.join(*e.nodes)
    for e in deck.elements:
        if farads(deck, e):
            top = max(max(map(abs, rec.data[n])) for n in e.nodes if n != "0") if set(e.nodes) != {"0"} else 0.0
            for n in {joined.find(n) for n in e.nodes if n != "0"}:
                at[n] = at.get(n, 0.0) + 8 * sys.float_info.epsilon * farads(deck, e) * top
    return {f"i({e.name.lower()})": sum(at.get(joined.find(n), 0.0) for n in set(e.nodes) if n != "0") for e in deck.elements if e.recorded}


def sudden(deck, rec):
    """The time until which nothing is asked of a current, because charge moves in no time at the start:
    a capacitor has another voltage in the first row than it was given.  Through a diode such a charge
    goes on moving, by the same part of a volt in every decade of time, and so the record has as much
    of it as its second row is early.  It counts from the end of the first window of the tube on."""
    first = {n: c[0] for n, c in rec.data.items()} | {"0": 0.0}
    for e in deck.elements if deck.uic else ():
        if e.kind == "C":
            a, b = e.nodes
            given = deck.initial.get(a, 0.0) - deck.initial.get(b, 0.0) if e.given() is None else e.given()
            size = max(abs(given), *(max(map(abs, rec.data[n])) for n in e.nodes if n != "0"), 0.0)
            if abs(first[a] - first[b] - given) > LIMIT * (deck.reltol * size + VNTOL):
                return SLACK * deck.reltol * FIRST * deck.stop
    return 0.0


def apart(deck, a, b, reltol, names=None, floors=1.0, peaks=()):
    """The distance of two records of a deck, with what the deck says about its currents.
    `peaks`: quantities of which only the area and the end are looked at."""
    since = max(sudden(deck, a), sudden(deck, b))
    return placed(deck, compare(a, b, reltol, names, spikes(deck) | set(peaks), floors, noise(deck, b), since), a, b)


def placed(deck, found, *records):
    """The same finding, which says so if it is at a row that ends a step as short as those
    in which the engine crosses a jump, or the first step of a run that starts from given
    values.  What a node shows there depends on the length of the step."""
    when = found.when
    least = exact.crossing(when, deck.stop, min(5 * deck.step, deck.stop / 50))     # that of the runs of R2, too
    if when and any(e.jumps or e.is_switch for e in deck.elements):
        for t in (rec.t for rec in records):
            k = bisect_left(t, when)
            if 0 < k < len(t) and t[k] == when and t[k] - t[k - 1] <= least:
                found.then = ", while a jump is crossed"
    if deck.uic and not found.then and any(when == rec.t[1] for rec in records):
        found.then = ", in the first step"
    return found


def tight(runner, deck):
    """(run at reltol / 10, run at reltol / 100, the names on which they agree to 20
    tolerances of the looser), or a Verdict that says why there is no reference.

    A voltage on which they disagree leaves no verdict on anything: the circuit
    amplifies errors or has no answer.  A current on which they disagree is left
    out alone, as nothing else follows from it."""
    try:
        a, b = runner.run(deck, deck.reltol / 10), runner.run(deck, deck.reltol / 100)
    except Halt as e:
        if e.kind in ("stop", "too long"):
            return Verdict("no verdict", what=f"a tight run has no result: {e}")
        return Verdict("violated", None, f"tight run: {e}")
    volts = apart(deck, a, b, deck.reltol / 10, deck.nodes())
    if volts.off > LIMIT:
        return Verdict("no verdict", volts.off, f"the tight runs disagree: {volts}", {DISAGREE: True})
    return a, b, deck.nodes() + [n for n in deck.saves() if n.startswith("i(")
                                 and apart(deck, a, b, deck.reltol / 10, [n]).off <= LIMIT]


def left_out(deck, names):
    gone = [n for n in deck.saves() if n not in names]
    return f" (not judged, as the tight runs disagree: {', '.join(gone)})" if gone else ""


def let_go(deck, reltol, sizes, sign):
    """The deck with every given voltage one tolerance off, up or down in turns.  Nodes that a
    source joins move together.  A node without a charge gets a capacitor that is loaded in a
    millionth of the run: without it nothing in the deck says which of several solutions a
    latch takes, and with it the start does."""
    groups, volts, more = held(deck), {}, []
    turns = dict(zip(dict.fromkeys(groups.find(n) for n in deck.initial), cycle((sign, -sign))))
    for g, turn in turns.items():
        nodes = [n for n in deck.nodes() if groups.find(n) == g]
        here = [e for e in deck.elements if set(e.nodes) & set(nodes)]
        siemens = sum(1 / e.value() for e in here if e.kind == "R")
        if siemens and not any(e.kind == "C" or e.is_transistor or is_charged(deck, e) for e in here):
            more.append(Element(f"C{900 + len(more)}", [nodes[0], "0"], [], repr(1e-6 * deck.stop * siemens)))
        volts.update((n, deck.initial[n] + turn * (reltol * sizes[n] + VNTOL)) for n in nodes if n in deck.initial)
    return deck.copy(initial=volts, elements=[*deck.elements, *more])


def settled(runner, deck, measure, found, names):
    """(the distance `found` over `names`, measured again without what no run can know, the
    names that are left, and the words for that).  A latch that is let go near its balance
    falls to a side that the voltages of its start decide.  If two starts that are one
    tolerance off in opposite directions end in different states, then a run at reltol may be
    in either, and nothing that this circuit does proves anything.  Currents alone that
    differ are left out."""
    loose = []
    if deck.initial:
        try:
            sizes = {n: max(map(abs, runner.run(deck, deck.reltol / 10).data[n])) for n in deck.initial}
            up, down = (runner.run(let_go(deck, deck.reltol, sizes, sign), deck.reltol / 10) for sign in (1, -1))
            loose = [n for n in deck.saves() if apart(deck, up, down, deck.reltol, [n]).off > LIMIT]
        except Halt:
            pass
    volts, amps = [f"v({n})" for n in loose if not n.startswith("i(")], [n for n in loose if n.startswith("i(")]
    if not loose or not volts and not set(amps) & set(names):
        return found, names, ""
    rest = [] if volts else [n for n in names if n not in amps]
    return measure(rest) if rest else Apart(), rest, f" (not judged, as a start one tolerance off changes {', '.join(volts or amps)})"


def finest(runner, deck):
    """The run that shows most of a peak, and its print step: a seventh of the deck's, and with it a
    seventh of the time in which a jump is crossed, at the tightest tolerance that has a result."""
    for step, part in ((deck.step / 7, 100), (deck.step / 7, 10)):
        try:
            return runner.run(deck.copy(step=step), deck.reltol / part), step
        except Halt as e:
            if e.kind not in ("stop", "too long"):
                raise
    return runner.run(deck, deck.reltol / 100), deck.step


def leaps(deck, run):
    """Where a run (a record and its print step) goes over a jump, or over an edge as short: pairs of times,
    from a solved point to the end of the one or two steps after it that are no longer than a crossing."""
    t = run[0].points().t
    slow, last = exact.slow(t, min(run[1], deck.stop / 50)), len(t) - 1
    return [(t[k - 1], t[k + 1] if k < last and not slow[k + 1] else t[k]) for k in range(1, last + 1) if slow[k - 1] and not slow[k]]


def edges(deck):
    """When the straight edges of the independent sources begin, and how long they last."""
    found = []
    for e in deck.elements:
        try:
            corners = exact.wave(e, Fraction(deck.stop)).corners if e.kind in "VI" else []
        except exact.Unknown:
            continue
        found += [(float(a), float(b - a)) for (a, _, slope), (b, _, _) in zip(corners, corners[1:]) if slope]
    return found


def hidden(deck, one, fine):
    """The rows of a run of which the finest says nothing, because it goes over what happens there.

    That is so in an edge of a source as short as the crossing of a jump: all that the finest has there may
    be the charge over the time, where the other run has followed the current.  And it is so after every
    jump if the finest has the longer print step of the two and so needs longer to get over one.  As a
    switch may then close a little earlier or later than in the other run, the time counts from there."""
    t, over = one[0].t, leaps(deck, fine)
    starts, found, late = [a for a, _ in over], set(), 0.0
    if fine[1] > one[1]:
        moments, late = [(a, 0.0) for a, _ in leaps(deck, one) + over], SLACK * deck.reltol
    else:
        moments = edges(deck)
    for a, lasts in moments:
        k = bisect_left(starts, a)
        near = min(over[max(k - 1, 0):k + 1], key=lambda leap: abs(leap[0] - a), default=(math.inf, math.inf))
        little = exact.nearly(a + lasts, deck.stop)
        if abs(near[0] - a) <= max(late * max(a, FIRST * deck.stop), little) and lasts <= near[1] - near[0] + little:
            found.update(range(bisect_right(t, a), bisect_right(t, a + (lasts or near[1] - near[0]) + little)))
    return found


def strays(deck, name, ran, fine):
    """Whether one of some runs is wrong in a quantity, by the finest run of the circuit.
    `ran`: pairs of a record and its print step, and `fine` is such a pair.

    It is wrong if it records a value that the finest does not go through within the slack in
    time.  The current in the row that ends the crossing of a jump is no value: it is written
    so that the lines hold the charge, and is that charge over the length of the crossing.  Nor
    does a row count of which the finest says nothing.

    And it is wrong if one of the two shows a peak that the other does not, and there is too much
    in it.  The line between two rows of a current may be off by one tolerance times the longest
    step (AREA in the rules for the record), so 20 times that may be left out, or be there and not
    in the finest.  Of a voltage, what comes and goes while a jump is crossed may be missing.

    Where a capacitor has another voltage in the first row of the finest than it was given, that
    row shows what the first step has made of the start.  The finest then says nothing of what a
    voltage is before its second row."""
    amps, lost = name.startswith("i("), noise(deck, fine[0]).get(name, 0.0)

    def beyond(one, other, silent=()):
        """What `one` records that `other` does not go through."""
        rec, step = one
        whole = exact.solved(rec, min(step, deck.stop / 50)) if amps else [True] * len(rec)
        for k in silent:
            whole[k] = None
        since = max(sudden(deck, rec), sudden(deck, other[0])) if amps else min(sudden(deck, other[0]), other[0].t[1])
        return beside(rec, other[0], deck.reltol, name, whole, REFINED, lost, since)

    for one in ran:
        longest = min(one[1], deck.stop / 50)
        (off, more), (_, less) = beyond(one, fine, hidden(deck, one, fine)), beyond(fine, one)
        if off or any(charge > LIMIT * longest if amps else lasts > exact.crossing(deck.stop, deck.stop, longest) for lasts, charge in more + less):
            return True
    return False


def violated(deck, measure, found, names, bound, ran, fine, said="", more="", notes=None):
    """The verdict on a distance beyond the limit.  It proves something if it is more than
    `bound`, by which right runs may differ.  But where the tube is what differs, one run may
    only show a peak that the other shows lower, or not at all.  The engine promises that rows
    are right and that the lines of a current hold the charge, and nothing else between two
    rows; how high a peak is shown that is shorter than a step depends on the step.  So the
    tube proves something only if one of the runs strays from the finest, which `fine()` gives."""
    sure, peaks = found, []
    while sure.off > bound and sure.measure.startswith("tube"):
        if strays(deck, sure.name, ran, fine()):
            break
        peaks.append(sure.name)
        sure = measure(names, peaks)
    if sure.off > bound:
        return Verdict("violated", sure.off, f"{said}{sure}{more}", notes)
    why = "only the height of a peak differs" if peaks else f"right runs may differ by {bound:g}"
    return Verdict("violated", found.off, f"{said}{found}, which proves nothing: {why}{more}", notes, False)


def judged(runner, deck, measure, limit, notes=None, said="", ran=()):
    """The verdict on a distance between two runs at one tolerance.  `measure(names, peaks)`
    gives the distance over some quantities, without the tube of `peaks`.  It counts only
    where the circuit has an answer: where the tight runs disagree, any difference may be
    amplified.  `ran`: the two records, each with its print step."""
    first = measure(deck.saves())
    if first.off <= limit:
        return Verdict("holds", first.off, f"{said}{first}", notes)
    found = tight(runner, deck)
    if isinstance(found, Verdict):
        return Verdict("no verdict", what=f"{said}{first}, but {found.what}", notes=notes)
    sure = measure(found[2])
    if sure.off <= limit:
        return Verdict("no verdict", what=f"{said}{first}, but the tight runs disagree there", notes=notes)
    sure, names, loose = settled(runner, deck, measure, sure, found[2])
    if sure.off <= limit:
        return Verdict("no verdict", what=f"{said}{first}{loose}", notes=notes)
    return violated(deck, measure, sure, names, PAIR, ran, lambda: finest(runner, deck), said, f"{left_out(deck, found[2])}{loose}", notes)


def refine(runner, deck):
    """R1.  The run at reltol against the runs at reltol / 10 and / 100, where these agree."""
    base = runner.run(deck)
    found = tight(runner, deck)
    if isinstance(found, Verdict):
        return at_odds(runner, deck, found) if DISAGREE in found.notes and is_linear(deck) else found

    def nearest(names, peaks=()):
        """Beyond the limit against both, so that neither can accuse alone."""
        return min((apart(deck, base, ref, deck.reltol, names, peaks=peaks) for ref in found[:2]), key=lambda a: a.off)

    off = nearest(found[2])
    if off.off <= LIMIT:
        return Verdict("holds", off.off, f"{off}{left_out(deck, found[2])}")
    sure, names, loose = settled(runner, deck, nearest, off, found[2])
    if sure.off <= LIMIT:
        return Verdict("no verdict", what=f"{off}{loose}")
    ran = [(rec, deck.step) for rec in (base, *found[:2])]
    return or_adds_up(runner, deck, violated(deck, nearest, sure, names, REFINED, ran, lambda: finest(runner, deck), "",
                                             f"{left_out(deck, found[2])}{loose}"))


def is_linear(deck):
    """Whether the circuit is a linear one, with sources that depend on time alone."""
    return all(e.kind in LINEAR or e.kind == "B" and not re.search(r"\b[vi]\(", e.tail.lower()) for e in deck.elements)


def at_odds(runner, deck, found):
    """R1 where the tight runs of a linear circuit disagree on a voltage.  Two right runs
    cannot, so one of them is wrong.  Either one of its steps is, or the errors of steps
    that are all right have added up; the exact answer tells which, if the circuit has one."""
    answer = exact_answer(runner, deck)
    what = f"{found.what}, in a linear circuit"
    if answer.word == "violated" and answer.proves:
        return Verdict("violated", found.off, f"{what}; {answer.what}")
    if answer.word not in ("holds", "violated", "adds up"):
        return Verdict("violated", found.off, f"{what}, which proves nothing: no exact answer tells whether a step is to blame", proves=False)
    return Verdict("adds up", found.off, f"{what}, and no step adds more than {answer.notes['step']:g}")


def or_adds_up(runner, deck, verdict):
    """A verdict on the run at reltol; but where the exact answer says that no step of that run is
    to blame, its errors have added up."""
    if verdict.word == "violated" and verdict.proves and is_linear(deck):
        answer = exact_answer(runner, deck)
        if answer.word == "adds up":
            return Verdict("adds up", verdict.off, f"{verdict.what}, and no step adds more than {answer.notes['step']:g}")
    return verdict


def exact_answer(runner, deck):
    """R8.  Linear circuits only: the run, and those at reltol / 10 and / 100, against the
    exact answer (exact.py).

    The engine promises a budget for each step and none for what the steps of a run add
    up to.  So the answer is carried on from every recorded row to the next, and what the
    step has added must be within the limit: in every run by the tolerance of that run,
    for a defect that does not fall with the tolerance shows best where that is small.
    It proves something if the row is as far from the truth as well.  And the lines of
    the run at reltol must hold the charge that moved.  Where only the whole run is
    beyond the limit, the verdict is `adds up`."""
    try:
        answer = exact.Answer(deck)
        found = []
        for part in (1, 10, 100):
            try:
                rec = runner.run(deck, deck.reltol / part)
            except Halt:
                if part == 1:
                    raise
                continue        # which is what R1 speaks of
            held = exact.Held(answer, rec, deck.reltol / part, noise(deck, rec), LIMIT)
            for measure in (held.step, held.truth, held.wrong):
                placed(deck, measure, rec)
            found.append((deck.reltol / part, held))
    except exact.Unknown:
        return Verdict("does not apply")
    base = found[0][1]
    (tol, wrong), (at, step) = (max(((r, getattr(h, k)) for r, h in found), key=lambda x: x[1].off) for k in ("wrong", "step"))
    notes = {k: float(f"{v:.3g}") for k, v in (("step", step.off), ("truth", base.truth.off), ("area", base.area.off), ("lasting", base.lasting))}

    def named(off, reltol):
        return f"{off}" + (f" in the run at reltol {reltol:g}" if reltol != deck.reltol else "")

    if wrong.off > LIMIT:
        return Verdict("violated", wrong.off, named(wrong, tol), notes)
    if base.area.off > LIMIT:
        little = "" if base.lasting > LIMIT else f", which proves nothing: {base.lasting:.3g} with some slack in time"
        return Verdict("violated", base.area.off, f"{base.area}{little}", notes, base.lasting > LIMIT)
    if step.off > LIMIT:
        return Verdict("violated", step.off, f"{named(step, at)}, which proves nothing: the row is right", notes, False)
    if base.truth.off > LIMIT:
        return Verdict("adds up", base.truth.off, f"{base.truth}, and no step adds more than {step.off:.3g}", notes)
    return Verdict("holds", max(base.truth.off, base.area.off, step.off), f"{base.truth}, {base.area}", notes)


def print_step(runner, deck):
    """R2.  The print step divided by 7 and multiplied by 5."""
    base = runner.run(deck)
    verdicts = []
    for said, step in (("divided by 7", deck.step / 7), ("times 5", min(deck.step * 5, deck.stop))):
        other = runner.run(deck.copy(step=step))
        verdicts.append(judged(runner, deck, lambda names, peaks=(): apart(deck, other, base, deck.reltol, names, peaks=peaks), LIMIT,
                               said=f"print step {said}: ", ran=[(base, deck.step), (other, step)]))
    return max(verdicts, key=lambda v: (v.word == "violated", v.proves, v.word == "no verdict", v.off or 0.0))


def reordered(deck, seed):
    """The same circuit with its lines in another order and other names for its nodes."""
    rng = random.Random(seed)

    def shuffled(items):
        return [x for _, _, x in sorted(((rng.random(), k, x) for k, x in enumerate(items)), key=lambda p: p[:2])]

    nodes = deck.nodes()
    names = dict(zip(nodes, (f"q{k}" for k in shuffled(range(len(nodes))))))
    other = deck.renamed(names)
    return other.copy(elements=shuffled(other.elements), models=dict(shuffled(other.models.items()))), names


def order(runner, deck):
    """R3.  Shuffled lines and other names: only rounding may differ."""
    base = runner.run(deck)
    seed = int(deck.notes.get("shuffle", deck.notes.get("seed", 1)))
    other, names = reordered(deck, seed)
    back = {b: a for a, b in names.items()}
    rec = runner.run(other).under(back)
    return judged(runner, deck, lambda names, peaks=(): apart(deck, rec, base, deck.reltol, names, peaks=peaks), ROUNDED,
                  {"shuffle": seed}, ran=[(base, deck.step), (rec, deck.step)])


def known(e):
    """Whether the current of an element follows from the record."""
    return e.kind in "RC" or e.recorded


def record_balances(runner, deck):
    """R4.  At nodes where every current is recorded or follows from recorded
    voltages, what the sources delivered is what the capacitors took and the
    resistors carried, over every stretch of at least a tenth of the run.

    One tolerance is reltol times all the charge that moved there.  A capacitor
    whose voltage is an unknown of the circuit adds the charge of one tolerance
    of that voltage: its charge is computed from the recorded voltage and cannot
    be known better.  In the same way a resistor adds, for every step over which
    its voltage changes by less than one tolerance, what that change makes in
    charge: such a change may have come anywhere in the step.  Its voltage may
    also jump while the engine crosses a jump, and the line between those two rows
    has an area that never flowed: half the change times the step is taken off.
    An element between nodes that sources hold adds nothing.  The notes give the
    number without these allowances as `strict`.

    A stretch in which little moves accuses a record that is exact at every row,
    by the triangle that its lines leave out at a corner.  So the same imbalance
    is also counted against all the charge that moved at the node in the whole
    run, which is what the circuit families judge: `whole` in the notes, and
    `lasting` for what is left of it when each end of a stretch may move by the
    slack in time of the tube.  A finding within the limit by `lasting` proves
    no wrong result: every charge there may be told to 20 reltol of itself."""
    nodes = [n for n in deck.nodes() if len(deck.at(n)) > 1 and all(known(e) for e in deck.at(n))]
    if not nodes:
        return Verdict("does not apply")
    rec = runner.run(deck)
    t, span = rec.t, rec.t[-1] - rec.t[0]
    volts, fixed, accounts = {**rec.data, "0": [0.0] * len(t)}, held(deck), []
    slow = exact.slow(t, min(deck.step, deck.stop / 50))
    for n in nodes:
        account = Account(f"charge at node {n}", len(t), ABSTOL * span)
        for e in deck.at(n):
            if e.nodes[0] == e.nodes[1]:
                continue
            sign = 1.0 if e.nodes[0] == n else -1.0
            if e.recorded:
                account.flows(t, rec.data[f"i({e.name.lower()})"], sign)
                continue
            a, b = volts[e.nodes[0]], volts[e.nodes[1]]
            across = [p - q for p, q in zip(a, b)]
            top = max(max(map(abs, a)), max(map(abs, b)))
            one = 0.0 if fixed.find(e.nodes[0]) == fixed.find(e.nodes[1]) else deck.reltol * top + VNTOL
            if e.kind == "R":
                account.flows(t, across, sign, 1 / e.value(), top, one, slow)
            else:
                account.stores(across, sign * e.value(), top, one)
        accounts.append(account)
    return judged_accounts(t, accounts, deck.reltol)


class Account:
    """What has not been accounted for up to each row, and what has moved: charge at a
    node, or the flux of a coil.  `loose` and `vague` are what the tolerances of the
    recorded values leave open, `rounding` what their digits do."""

    def __init__(self, name, rows, rounding):
        self.name, self.rest, self.moved, self.loose = name, [0.0] * rows, [0.0] * rows, [0.0] * rows
        self.vague, self.rounding = 0.0, rounding

    def add(self, amounts, sizes, sign):
        for k, (q, m) in enumerate(zip(amounts, sizes)):
            self.rest[k] += sign * q
            self.moved[k] += m

    def flows(self, t, y, sign, factor=1.0, top=0.0, one=0.0, slow=None):
        """What the area under a column carries, times a factor.  `one`: a tolerance of the column.
        A change below that may have come anywhere in its step.  So may any change in a step that is
        False in `slow`, for it crosses a jump.  That makes half the change times the step at most:
        in all, not per tolerance."""
        amounts, sizes = ([factor * q for q in f(t, y)] for f in (running, running_size))
        self.add(amounts, sizes, sign)
        self.rounding += ROUNDING * (factor * top * (t[-1] - t[0]) if top else sizes[-1])
        if one:
            for k in range(1, len(t)):
                step, change = factor * (t[k] - t[k - 1]), abs(y[k] - y[k - 1])
                if change <= one:
                    self.loose[k] += step * change
                elif slow and not slow[k]:
                    self.loose[k] += step * change / 2 / LIMIT

    def stores(self, y, factor, top, one):
        """What a capacitor or a coil takes up as the column changes."""
        sizes = accumulate((abs(factor * (q - p)) for p, q in zip(y, y[1:])), initial=0.0)
        self.add([factor * (v - y[0]) for v in y], sizes, 1.0)
        self.rounding += ROUNDING * abs(factor) * top
        self.vague += abs(factor) * one


def judged_accounts(t, accounts, reltol):
    """The verdict on some balances: R4 says what its notes mean."""
    worst, strict, whole, lasting = Apart(), 0.0, 0.0, 0.0
    for x in accounts:
        strict = max(strict, balance(t, x.rest, x.moved, reltol, x.rounding)[0])
        moved = [m + q / reltol for m, q in zip(x.moved, accumulate(x.loose))]
        off, (a, b) = balance(t, x.rest, moved, reltol, x.rounding, x.vague)
        worst.add(off, x.name, f"from {a:.6g} s to {b:.6g} s")
        one = reltol * moved[-1] + x.vague + 1e-300
        whole = max(whole, against_all(t, x.rest, one, x.rounding))
        lasting = max(lasting, against_all(t, x.rest, one, x.rounding, SLACK * reltol))
    notes = {"strict": float(f"{strict:.3g}"), "whole": float(f"{whole:.3g}"), "lasting": float(f"{lasting:.3g}")}
    if worst.off <= LIMIT:
        return Verdict("holds", worst.off, str(worst), notes)
    little = "" if lasting > LIMIT else f", which proves nothing: {lasting:.3g} against all that moved there in the run"
    return Verdict("violated", worst.off, f"{worst}{little}", notes, lasting > LIMIT)


def flux_balances(runner, deck):
    """R9.  The flux of every coil changes by the voltage across it, over every stretch of at
    least a tenth of the run: the same balance as R4's, with the voltage in place of the
    current of a source, and the coil's current, and those of the coils that are coupled
    with it, in place of a capacitor's voltage.  The line of a voltage through a jump is
    judged here: a coil whose current is cut off has its flux in no other place.

    A coil that is 3 % wrong makes 10 tolerances at reltol 1e-3 and 100 at 1e-4.  So the
    tight run at 1e-4 is judged as well."""
    coils = {e.name.lower(): e for e in deck.elements if e.kind == "L" and e.nodes[0] != e.nodes[1]}
    if not coils:
        return Verdict("does not apply")
    verdicts = [flux_in(deck, coils, runner.run(deck), deck.reltol)]
    part = max((k for k in (1, 10, 100) if deck.reltol / k > 0.99 * STRAIGHT), default=1)
    if part > 1:
        try:
            v = flux_in(deck, coils, runner.run(deck, deck.reltol / part), deck.reltol / part)
            v.what += f" (the run at reltol {deck.reltol / part:g})"
            verdicts.append(v)
        except Halt:
            pass        # which is what R1 speaks of
    return max(verdicts, key=lambda v: (v.word == "violated", v.proves, v.off))


def flux_in(deck, coils, rec, reltol):
    """The balance of flux in one record."""
    t, span = rec.t, rec.t[-1] - rec.t[0]
    volts, accounts = {**rec.data, "0": [0.0] * len(t)}, []
    for name, e in coils.items():
        account = Account(f"flux of {name}", len(t), VNTOL * span)
        a, b = volts[e.nodes[0]], volts[e.nodes[1]]
        top = max(max(map(abs, a)), max(map(abs, b)))
        account.flows(t, [p - q for p, q in zip(a, b)], 1.0, 1.0, top, reltol * top + VNTOL)
        linked = [(name, e.value())] + [(two if one == name else one, float(m)) for (one, two), m in exact.mutuals(deck).items() if name in (one, two)]
        for other, henries in linked:
            y = rec.data[f"i({other})"]
            most = max(map(abs, y))
            account.stores(y, -henries, most, reltol * most + ABSTOL)
        accounts.append(account)
    return judged_accounts(t, accounts, reltol)


def device_laws(runner, deck):
    """R10.  At every row a source has the voltage that its line gives it, and where no
    charge is stored the currents of the elements balance, each computed from the recorded
    voltages by the element's own equation (laws.py).  This is the first rule of the
    contract, so it holds in the tight runs as well, by their own tolerances."""
    worst, at = Apart(), deck.reltol
    for part in (1, 10, 100):
        try:
            rec = runner.run(deck, deck.reltol / part)
        except Halt:
            if part == 1:
                raise
            continue
        rows = laws.Rows(deck, rec, deck.reltol / part, LIMIT)
        for found in (rows.sources(), rows.balances()):
            if found.off > worst.off:
                worst, at = found, deck.reltol / part
    if worst.off <= LIMIT:
        return Verdict("holds", worst.off, str(worst))
    return Verdict("violated", worst.off, str(worst) + (f" in the run at reltol {at:g}" if at != deck.reltol else ""))


def with_meter(deck, name):
    """The deck with a source of 0 V between an element and its first node."""
    e = deck.find(name)
    here, meter = "meter", "Vmeter"
    moved = Element(e.name, (here, *e.nodes[1:]), e.controls, e.tail)
    elements = [moved if x is e else x for x in deck.elements]
    # The new node starts where its neighbour starts, or a capacitor behind it would begin empty.
    initial = {**deck.initial, **({here: deck.initial[e.nodes[0]]} if e.nodes[0] in deck.initial else {})}
    return deck.copy(elements=elements + [Element(meter, (e.nodes[0], here), (), "0")], initial=initial)


def ammeter(runner, deck):
    """R5.  A source of 0 V in series with one element: the voltages stay, and it
    reads the element's current, where that is known."""
    base = runner.run(deck)
    choice = [e.name for e in deck.elements if e.kind not in "KX"]
    name = deck.notes.get("meter")
    if not (name and deck.find(name)):
        rng = random.Random(int(deck.notes.get("seed", 1)) * 7919 + 5)
        name = choice[int(rng.random() * len(choice))]
    e, notes, other = deck.find(name), {"meter": name}, with_meter(deck, name)
    try:
        rec = runner.run(other)
    except Halt as halt:
        halt.notes = notes
        raise
    reading = rec.data["i(vmeter)"]
    own, floor = None, ABSTOL
    if e.recorded:
        own = rec.data[f"i({e.name.lower()})"]
    elif e.kind == "R":
        volts = dict(rec.data)
        volts["0"] = [0.0] * len(rec)
        a, b, r = volts["meter"], volts[e.nodes[1]], e.value()
        own = [(p - q) / r for p, q in zip(a, b)]
        # Two voltages that are nearly the same have few digits left between them.
        floor += ROUNDING * max(max(map(abs, a)), max(map(abs, b))) / r / deck.reltol
    if own is not None:
        one = deck.reltol * max(map(abs, own)) + floor
        # The row that ends the crossing of a jump holds a charge over a time, not a state of the circuit.
        solved = laws.Rows(other, rec, deck.reltol, LIMIT).judged
        off, when = max((abs(p - q) / one, t) for p, q, t, whole in zip(reading, own, rec.t, solved) if whole)
        if off > LIMIT:
            # Two readings of one current in one record: no reference is needed.
            return Verdict("violated", off, f"the ammeter behind {name} does not read its current: {off:.3g} tolerances at {when:.6g} s", notes)
    return judged(runner, deck, lambda _, peaks=(): compare(rec, base, deck.reltol, deck.nodes(), peaks), LIMIT, notes,
                  f"ammeter behind {name}: ", [(base, deck.step), (rec, deck.step)])


def scaled_source(tail, k):
    """A source's text with its values, and not its times, multiplied by k."""
    form, bracket, inside = tail.partition("(")
    if not bracket:
        words = tail.split()
        return " ".join(words[:-1] + [repr(float(words[-1]) * k)])
    numbers = inside.rstrip(") ").split()
    values = range(1, len(numbers), 2) if form.strip().lower() == "pwl" else range(2)
    for n in values:
        numbers[n] = repr(float(numbers[n]) * k)
    return f"{form}({' '.join(numbers)})"


def scaling(runner, deck):
    """R6.  Linear circuits only: all sources times k give all results times k.  The
    absolute tolerances of the program are multiplied by k as well: they are the
    only thing about the run that would not scale."""
    if not all(e.kind in LINEAR for e in deck.elements):
        return Verdict("does not apply")
    base = runner.run(deck)
    if "factor" in deck.notes:
        k = float(deck.notes["factor"])
    else:
        rng = random.Random(int(deck.notes.get("seed", 1)) * 7919 + 6)
        k = float(f"{10 ** (6 * rng.random() - 3):.2g}")
    other = deck.copy(elements=[e.with_tail(scaled_source(e.tail, k)) if e.kind in "VI" else
                                e.with_tail(GIVEN.sub(f"ic={e.given() * k!r}", e.tail)) if e.given() is not None else e for e in deck.elements],
                      initial={n: v * k for n, v in deck.initial.items()},
                      options={**deck.options, "vntol": f"{1e-6 * k:g}", "abstol": f"{1e-12 * k:g}", "chgtol": f"{1e-14 * k:g}"})
    rec, ref = runner.run(other), base.times(k)
    return judged(runner, deck, lambda names, peaks=(): apart(other, rec, ref, deck.reltol, names, k, peaks), ROUNDED,
                  {"factor": k}, f"sources times {k:g}: ", [(base, deck.step), (rec.times(1 / k), deck.step)])


def begun(rec, since):
    """The record from a time on.  ngspice records no row at time 0 when it starts with uic."""
    k = bisect_left(rec.t, since)
    if rec.t[k] == since:
        return Record(rec.t[k:], {n: v[k:] for n, v in rec.data.items()}, rec.is_point and rec.is_point[k:])
    return Record([since, *rec.t[k:]], {n: [line_at(rec.t, v, since), *v[k:]] for n, v in rec.data.items()},
                  rec.is_point and [True, *rec.is_point[k:]])


def second_simulator(runner, deck):
    """R7.  ngspice with tight tolerances as a second reference, where it reads the
    deck with the same meaning: no switch, nothing that jumps."""
    if not runner.ngspice or any(e.jumps or e.is_switch for e in deck.elements):
        return Verdict("does not apply")
    base = runner.run(deck)
    try:
        ref = runner.second(deck)
    except Halt as e:
        return Verdict("no verdict", what=str(e))

    def away(names, peaks=()):
        return apart(deck, begun(base, ref.t[0]), ref, deck.reltol, names, peaks=peaks)

    off = away(deck.saves())
    if off.off <= LIMIT:
        return Verdict("holds", off.off, str(off))
    found = tight(runner, deck)
    if isinstance(found, Verdict):
        return Verdict("no verdict", what=f"{off}, but {found.what}")
    between = apart(deck, begun(found[1], ref.t[0]), ref, deck.reltol)
    if between.off > LIMIT:
        return Verdict("no verdict", between.off, f"the two references disagree: {between}", {"references disagree": True})
    # If the tight run is right, ngspice is as far from the truth as from that run.
    bound = LIMIT + LIMIT / 100 + between.off
    sure, names, loose = settled(runner, deck, away, off, deck.saves())
    if sure.off <= LIMIT:
        return Verdict("no verdict", what=f"{off}{loose}")
    return or_adds_up(runner, deck, violated(deck, away, sure, names, bound, [(base, deck.step)], lambda: (ref, 0.0), "against ngspice: ", loose))


def runs(runner, deck):
    """R0.  The run ends, with a record that covers it and holds only numbers, or
    with an exit code above 0 and a message."""
    try:
        rec = runner.run(deck)
    except Halt as e:
        return Verdict({"stop": "stop", "too long": "no verdict"}.get(e.kind, "violated"), None, str(e))
    return Verdict("holds", 0.0, f"{len(rec)} rows")


RELATIONS = {"R0": runs, "R1": refine, "R2": print_step, "R3": order, "R4": record_balances, "R5": ammeter,
             "R6": scaling, "R7": second_simulator, "R8": exact_answer, "R9": flux_balances, "R10": device_laws}
TITLES = {"R0": "run", "R1": "refine", "R2": "print step", "R3": "order and names", "R4": "record balances",
          "R5": "ammeter", "R6": "linear scaling", "R7": "second simulator", "R8": "exact answer", "R9": "flux balances", "R10": "device laws"}


def check(runner, deck, relation):
    """The verdict of one relation on one deck; a run that fails is part of it.  R0 looks at
    the run at reltol alone: what any other run does wrong is a finding of the relation that
    asked for it."""
    try:
        return RELATIONS[relation](runner, deck)
    except Halt as e:
        if e.kind in ("stop", "too long"):
            return Verdict("stop" if e.kind == "stop" else "no verdict", what=str(e))
        return Verdict("violated", None, str(e), e.notes)
