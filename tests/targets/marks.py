# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Marks: what this repository's engine achieved on the target circuits, kept in
marks.txt and compared at every run of targets.py, whose description says what
each measure is.  Nothing here starts a simulator; test_targets.py tests it.

A known answer holds for any right simulator, and its bound follows from what a
tolerance promises.  A mark is a number that this engine reached once, and its
bound is a multiple of that.  Every measure is put so that smaller is better:

    WORSE    value > factor x mark + floor           the check fails
    better   factor x value + floor < mark           a note; nobody moves a mark but by --record

The floor is the resolution of the measure: how far it can move although nothing
got worse.  It is derived from the circuit or from the way it is measured, never
from a result.

The factors were held against measurements.  Three builds of one engine that are a
few commits apart differ by 0.3 % at most in every count, by 14 % in the jitter and
by 31 % in the moves.  With reltol moved by up to a tenth either way, which puts
every step elsewhere, the loop's measures at 1e-3 to 1e-5 stay below 1.6 times the
mark, but for one jitter at 2.5; with reltol moved by up to a fifth the measures of
the top plate stay below 1.6 times the mark or within 1 nV.  So 3 leaves honest
changes alone, and a tolerance ten times looser, Gear and trtol=70 are beyond it.

How the measures differ from one run to the next, measured again on this engine.
The counts are steady: within 4 % with reltol moved by a tenth, within 10 % with it
moved by a third.  The measures of accuracy are not.  A change that puts every step a
little elsewhere and asks for nothing else draws another error from the same lot:

    the loop at 1e-3, 40 runs, reltol or trtol moved by no more than 2 %
        jitter 0.68 to 1.89 times the mark, moves 0.35 to 1.55, frequency 0.82 to 1.44
    the top plate, 30 runs a tolerance, reltol times 0.75 to 1.33
        1e-3: return 0.28 to 1.72 times the mark, end 0.04 to 1.12
        1e-4: return 0.30 to 1.51, end 0.52 to 1.44
        1e-5 and 1e-6: 0.2 to 1.4 nV, where the floor is 1 nV

What follows from it:

  The marks that are recorded hold.  Nothing was WORSE in the 120 runs of the top
  plate, nor in the 58 of the loop that are within a tenth of 1e-3 or 1e-4.  Farther
  off, to a quarter, the loop's jitter was WORSE in 3 of 17 runs, at 3.2 to 3.3 times
  its mark.  So a WORSE of the loop's jitter that stands alone, after a change that
  moves the steps by so much, may be a run at the edge of the lot.  Run the two
  beside it, --loose 0.98 and --loose 1.02 with --judge-marks: if one of them is
  WORSE as well, it is no accident.  If neither is, the check has failed all the same
  and the middle one of the three jitters decides: over the 40 runs the median was 1.1
  times the mark and the middle of three neighbours at most 1.5, while a tolerance
  twice as loose gave 2.4 at 1e-3 and 3.1 at 1e-4.  Above 2 the engine is less accurate.

  "better" alone is no news.  It was told for this very engine in 9 of the 30 runs of
  the top plate at 1e-3, once with reltol 1 % tighter, and in 4 of 75 of the loop.  A
  mark moved to such a run fails the runs after it: with the return's mark at the
  9.3 nV of that run, 22 of the 30 are WORSE; with the end's at the 1.6 nV of
  another, 27.  And --record takes one run: 8 of those 30 would be a mark of the
  return that fails another of them, 7 a mark of the end, and 3 of the 40 of the loop
  a mark of the moves.  So before a mark is moved, see that the runs beside it are
  better too, and read what --record says: it names every mark that it moves by more
  than its factor and floor.  Marks taken from the median of several such runs would
  end this; they are not built.

  What the marks do not see.  A tolerance 1.5 times looser passes every mark of the
  quick subset, and one twice as loose fails a single one of the 39, the loop's
  frequency at 1e-3; three times looser fails three.  No measure reads a current, so
  no mark holds what the step control does for the currents of sources, nor the
  loop's ripple, its phase or the 10 us in which it pulls in.
"""
import math
import re
from collections import namedtuple
from pathlib import Path

from circuits import N, TREF

FILE = Path(__file__).resolve().with_name("marks.txt")
SUBSETS = ("full", "quick")

ACCURACY, COST = 3.0, 1.25

# The search for a level halves an interval of 0.04 LSB until it is no wider than this.
WIDTH = 0.0005
STEP = 0.04 / 2 ** math.ceil(math.log2(0.04 / WIDTH))

# What the top plate sees at its node: 256 units, and the 1.5 % that the
# comparator, the open switch and the MOS capacitor add.
CTOP = 256 * 20e-15 / 0.985
ABSTOL, VNTOL = 1e-12, 1e-6

# An edge in the ring crosses 1.8 V in two stage delays, a fifth of a period, and
# vntol moves it by that share of it.  A period is ten edges, one after the other.
# In femtoseconds: 4.4, where the jitter of this engine stops falling at 1e-6.
PERIOD = TREF / N
JITTER = 1e15 * VNTOL / 1.8 * PERIOD / 5 * math.sqrt(10)

Rule = namedtuple("Rule", "unit factor floor why")
RULES = {
    # The converter.
    "spread": Rule("LSB", ACCURACY, STEP, "one step of the search for a level"),
    "offset": Rule("LSB", ACCURACY, STEP, "one step of the search for a level"),
    "return": Rule("nV", ACCURACY, 1.0, "the last digit of this voltage on which two simulators agree"),
    "drift": Rule("nV", ACCURACY, 1.0, "the last digit of this voltage on which two simulators agree"),
    "end": Rule("nV", ACCURACY, 1.0, "the last digit of the reference"),
    # The loop.
    "vstar": Rule("uV", ACCURACY, 1.0, "the reference is known to 1 uV"),
    "frequency": Rule("reltol", ACCURACY, 0.1, "V* is found at a tolerance ten times tighter than the tightest one it judges"),
    "jitter": Rule("fs", ACCURACY, JITTER, "vntol in the ten edges of a period, with random signs"),
    "moves": Rule("fs", ACCURACY, JITTER * math.sqrt(2 * N) * 3.7,
                  "that over the 16 periods in which the loop answers, and the range of 20 such numbers"),
    # Both.  A count is exact.
    "steps": Rule("", COST, 0.0, "a count is exact"),
    "evaluations": Rule("", COST, 0.0, "a count is exact"),
}

HEAD = """\
# What this repository's engine achieved on the target circuits, for targets.py to
# compare with.  Made by
#     targets.py --record [--quick] --work DIR SUMAC
# which writes the lines of the subset it ran and leaves the others alone.  Not
# made to be edited, and no check writes it.  A mark is moved in a commit of its own
# that says why.
#
# subset, circuit, tolerance, measure, value, unit.  Smaller is better.
# A value fails if it is above factor x mark + floor:
#
"""


class Bad(Exception):
    """The file of marks is not what it should be."""


def key_text(key):
    subset, circuit, reltol, measure = key
    return f"{subset} {circuit} {reltol} {measure}"


def tolerance(reltol):
    """1e-4 for 0.0001: one spelling for each tolerance."""
    mantissa, _, exponent = f"{reltol:e}".partition("e")
    return f"{float(mantissa):g}e{int(exponent)}"


def written(measure, value):
    """The value as the file holds it."""
    return str(round(value)) if RULES[measure].factor == COST else f"{value:.4g}"


def write(marks):
    """The text of the file for {(subset, circuit, tolerance, measure): value}."""
    about = "".join(f"#   {m:12}{r.factor:g} x + {r.floor:.3g} {r.unit}".rstrip() + f"   {r.why}\n" for m, r in RULES.items())
    lines = sorted(f"{key_text(k)} {written(k[3], v)} {RULES[k[3]].unit}".rstrip() for k, v in marks.items())
    return HEAD + about + "\n" + "\n".join(lines) + "\n"


def read(text):
    marks = {}
    for number, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        words = line.split()
        if len(words) not in (5, 6) or words[0] not in SUBSETS or words[3] not in RULES:
            raise Bad(f"line {number} is not a mark: {line}")
        key, unit = tuple(words[:4]), "".join(words[5:])
        try:
            value = float(words[4])
            standard = tolerance(float(words[2])) == words[2]
        except ValueError:
            raise Bad(f"line {number} has no number where one belongs: {line}") from None
        if unit != RULES[words[3]].unit:
            raise Bad(f"line {number}: {words[3]} is in '{RULES[words[3]].unit}', not in '{unit}'")
        if not (standard and math.isfinite(value) and value >= 0):
            raise Bad(f"line {number}: a tolerance or a value that no run writes: {line}")
        if key in marks:
            raise Bad(f"line {number}: a second mark for {key_text(key)}")
        marks[key] = value
    return marks


def limit(measure, mark):
    return RULES[measure].factor * mark + RULES[measure].floor


def compare(measure, value, mark):
    """'worse', 'better' or 'holds'."""
    if not value <= limit(measure, mark):       # not a number is worse
        return "worse"
    return "better" if limit(measure, value) < mark else "holds"


def judge(taken, marks, subset, complete):
    """Compare what a run measured, {(circuit, tolerance, measure): value}, with
    the marks of its subset.  `complete`: the run was asked for everything that
    the subset holds.  Returns [(verdict, text, numbers)], the verdict PASS, FAIL
    or note."""
    said = []
    marks = {k[1:]: v for k, v in marks.items() if k[0] == subset}
    for key, value in sorted(taken.items()):
        measure = key[2]
        name, unit = key_text((subset, *key)), RULES[measure].unit
        value_text = f"{written(measure, value)} {unit}".rstrip() if math.isfinite(value) else str(value)
        if key not in marks:
            said.append(("FAIL", f"{name}: {value_text}, and there is no mark for it", dict(mark=None, value=value)))
            continue
        mark = marks[key]
        verdict, top = compare(measure, value, mark), limit(measure, mark)
        text = f"{name}: {value_text}, mark {written(measure, mark)}, limit {top:.4g}"
        numbers = dict(mark=mark, value=value, limit=top, compared=verdict)
        said.append(("FAIL" if verdict == "worse" else "PASS", text + (": WORSE" if verdict == "worse" else ""), numbers))
        if verdict == "better":
            said.append(("note", f"{name}: {value_text} is better than the mark {written(measure, mark)} by more than "
                                 "the factor and the floor; one run can be a lucky one, so see marks.py before "
                                 "the mark is moved", {}))
    for key in sorted(set(marks) - set(taken)):
        if complete:
            said.append(("FAIL", f"{key_text((subset, *key))}: there is a mark and nothing was measured", {}))
    return said


def reasons(variant):
    """Why the marks do not apply to a run, as a list of texts; empty if they do.
    `variant` is a dict of what the run was asked for, see targets.py."""
    out = []
    if variant["sim"] != "sumac":
        out.append(f"{variant['sim']} is not this repository's engine")
    if variant["lib"] != "comb":
        out.append(f"library {variant['lib']}")
    if variant["corner"] != "tt":
        out.append(f"corner {variant['corner']}")
    if variant["temp"] != 27.0:
        out.append(f"{variant['temp']:g} C")
    if variant["unit"] != 20e-15:
        out.append(f"unit capacitors of {variant['unit'] * 1e15:g} fF")
    out += [f"--{name}" for name in ("leak", "big", "plant", "method", "max_step") if variant[name] is not None]
    if variant["loose"] != 1.0:
        out.append("--loose")
    return [text.replace("_", "-") for text in out]


def moved(old, taken, subset):
    """What a record of `taken` moves by more than a factor and a floor, as texts:
    the marks that go down so far that a run like the old one would be WORSE, and
    those that go up so far that the old mark would have failed this run."""
    said = []
    for key, value in sorted(taken.items()):
        mark, measure = old.get((subset, *key)), key[2]
        verdict = "holds" if mark is None else compare(measure, value, mark)
        if verdict == "holds":
            continue
        text = (f"{key_text((subset, *key))}: the mark goes from {written(measure, mark)} to "
                f"{written(measure, value)} {RULES[measure].unit}".rstrip())
        if verdict == "better":
            said.append(text + ", down by more than the factor and the floor: a run like the one before would now be "
                               "WORSE, and one run can be a lucky one; see marks.py")
        else:
            said.append(text + ", up by more than the factor and the floor: what the mark caught until now passes")
    return said


def update(old, taken, subset):
    """The marks after a run of one subset was recorded."""
    kept = {k: v for k, v in old.items() if k[0] != subset}
    return {**kept, **{(subset, *k): v for k, v in taken.items()}}
