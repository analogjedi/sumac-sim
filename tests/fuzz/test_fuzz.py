#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Tests of the fuzzer: planted defects are found by the relation that should
see them, and the same program without the defect is not accused.

    SUMAC_FUZZ_EXE=/path/to/sumac python3 -B tests/fuzz/test_fuzz.py

Without that variable nothing is tested, and that is a failure.
"""
import contextlib
import io
import json
import math
import os
import re
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from collections import Counter
from decimal import Decimal, localcontext
from fractions import Fraction
from pathlib import Path
from unittest import mock

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import exact  # noqa: E402
import fuzz  # noqa: E402
import generate  # noqa: E402
import kinds  # noqa: E402
import laws  # noqa: E402
import relations  # noqa: E402
from deck import card, ill_posed, parse  # noqa: E402
from distance import Record, against_all, balance, compare, short_steps  # noqa: E402
from relations import Halt, Runner, apart, begun, check, missing, record_balances  # noqa: E402
from shrink import shrink  # noqa: E402

EXE = os.environ.get("SUMAC_FUZZ_EXE", "")


def setUpModule():
    if not EXE or not Path(EXE).is_file():
        raise RuntimeError(f"nothing was tested: SUMAC_FUZZ_EXE must name the program to test, and is {EXE!r}")


# A program that runs the real one and then spoils its record.  `spoil` gets the
# deck's text, the tolerance, the times and the columns by name.
STANDIN = '''#!{python} -B
import subprocess, sys
sys.path.insert(0, {referee!r})
import rawfile
words = sys.argv[1:]
code = subprocess.run([{exe!r}, *words]).returncode
if code:
    sys.exit(code)
raw = words[words.index("--raw") + 1]
reltol = float(words[words.index("--reltol") + 1])
deck = open(words[1]).read()
plot = rawfile.read(raw)[-1]
t, d = list(plot.axis), {{k: list(v) for k, v in plot.data.items()}}
{spoil}
rawfile.write(raw, "Transient Analysis", ["time", *d], [t, *d.values()])
'''

# Only the run at the deck's own tolerance is spoiled, so that the tight runs show it.
LOOSE = "if reltol > 5e-4:\n    "

SQUARE = """* a square wave behind a resistor and a capacitor
*! seed=1
*! reltol=0.001
V1 n1 0 pulse(0 1 2e-05 1e-07 1e-07 5e-06 1)
R1 n1 n2 1000
C1 n2 0 1e-09
R2 n2 0 10000
R3 n2 n3 1000
C2 n3 0 1e-10
.tran 1e-07 5e-05
.end
"""


class Planted(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.folder = Path(self.temporary.name)
        self.deck = parse(SQUARE)

    def tearDown(self):
        self.temporary.cleanup()

    def program(self, spoil):
        path = self.folder / "standin"
        path.write_text(STANDIN.format(python=sys.executable, referee=str(HERE.parent / "referee"), exe=str(Path(EXE).resolve()), spoil=spoil))
        path.chmod(0o755)
        return Runner(path, self.folder / "work", 60)

    def flagged(self, relation, spoil, deck=None):
        """The defect is seen by the relation, and nothing is without the defect."""
        deck = deck or self.deck
        clean = check(self.program("pass"), deck, relation)
        self.assertEqual(clean.word, "holds", clean.what)
        found = check(self.program(spoil), deck, relation)
        self.assertEqual(found.word, "violated", found.what)
        return found

    def test_one_current_five_percent_too_large(self):
        found = self.flagged("R4", 'd["i(v1)"] = [1.05 * i for i in d["i(v1)"]]')
        self.assertIn("node n1", found.what)

    def test_rows_that_are_missing(self):
        # The whole pulse falls into the gap, so only the reference's rows show it.
        found = self.flagged("R1", LOOSE + "keep = [k for k, s in enumerate(t) if not 1.95e-5 < s < 4.5e-5]\n"
                                   "    t, d = [t[k] for k in keep], {n: [v[k] for k in keep] for n, v in d.items()}")
        self.assertIn("reference's row", found.what)

    def test_an_event_one_percent_late(self):
        # 1 % of the time is 100 reltol at 1e-4; at 1e-2 it is one, and within the slack.
        late = "if reltol > {}:\n    first = next(k for k, s in enumerate(t) if s >= 2e-5)\n" \
               "    for n in d:\n        d[n] = [v[first] if 2e-5 <= s < 2.02e-5 else v[k] for k, s in enumerate(t) for v in [d[n]]]"
        tight = self.deck.copy(notes={**self.deck.notes, "reltol": "0.0001"})
        self.flagged("R1", late.format("5e-5"), tight)
        loose = self.deck.copy(notes={**self.deck.notes, "reltol": "0.01"})
        self.assertEqual(check(self.program(late.format("5e-3")), loose, "R1").word, "holds")

    def test_thirty_tolerances_after_a_time(self):
        found = self.flagged("R1", LOOSE + 'd["n3"] = [v + 30 * reltol * max(d["n3"]) * (s > 4.7e-5) for s, v in zip(t, d["n3"])]')
        self.assertTrue(20 < found.off < 40, found.off)
        ten = check(self.program(LOOSE + 'd["n3"] = [v + 10 * reltol * max(d["n3"]) * (s > 4.7e-5) for s, v in zip(t, d["n3"])]'), self.deck, "R1")
        self.assertEqual(ten.word, "holds", ten.what)

    def test_a_record_that_is_cut_short(self):
        found = self.flagged("R0", "n = len(t) // 2\nt, d = t[:n], {k: v[:n] for k, v in d.items()}")
        self.assertIn("cut short", found.what)

    def test_not_a_number_and_a_crash_and_no_end(self):
        self.assertIn("not a number", self.flagged("R0", 'd["n2"][-1] = float("nan")').what)
        # Not SIGSEGV, for which macOS opens a dialog and writes a report; the fuzzer takes any end by a signal for a crash.
        self.assertIn("crash", self.flagged("R0", "import os, signal\nos.kill(os.getpid(), signal.SIGKILL)").what)
        slow = self.program("import time\ntime.sleep(60)")
        slow.seconds = 2.0
        self.assertIn("no end", check(slow, self.deck, "R0").what)
        # A run that writes and writes is ended before the disk is full.
        endless = self.program("import time\nwith open(raw, 'ab') as f:\n    while True:\n"
                               "        f.write(bytes(1 << 17))\n        f.flush()\n        time.sleep(0.01)")
        with mock.patch.object(relations, "MOST", 1 << 20):
            self.assertIn("no end: within 1 MB of record", check(endless, self.deck, "R0").what)

    def test_an_end_that_only_another_run_lacks(self):
        # The run at reltol is right.  One with an ammeter, with another print step or with a tighter tolerance never ends.
        for relation, when in (("R5", '"Vmeter" in deck'), ("R2", '".tran 1e-07 " not in deck'), ("R1", "reltol < 5e-4")):
            slow = self.program(f"import time\nif {when}:\n    time.sleep(60)")
            slow.seconds = 2.0
            self.assertEqual(check(slow, self.deck, "R0").word, "holds")
            found = check(slow, self.deck, relation)
            self.assertEqual((found.word, found.proves, "no end" in found.what), ("violated", True, True), found.what)
            self.assertEqual(kinds.kind(self.deck, found.what), "creep")
            # Who repeats it with fewer elements puts the ammeter to the same one.
            self.assertEqual("meter" in found.notes, relation == "R5")

    def test_an_honest_stop_is_no_finding(self):
        stop = check(self.program('sys.exit("cannot go on")'), self.deck, "R1")
        self.assertEqual(stop.word, "stop", stop.what)
        silent = check(self.program("sys.exit(1)"), self.deck, "R0")
        self.assertEqual(silent.word, "violated", silent.what)

    def test_what_depends_on_the_print_step(self):
        # Two right runs may be 40 tolerances apart, so 30 prove nothing.
        found = self.flagged("R2", 'if ".tran 1e-07 " not in deck:\n    d["n2"] = [1.03 * v for v in d["n2"]]')
        self.assertFalse(found.proves, found.what)
        found = self.flagged("R2", 'if ".tran 1e-07 " not in deck:\n    d["n2"] = [1.05 * v for v in d["n2"]]')
        self.assertTrue(found.proves, found.what)

    def test_what_depends_on_the_order(self):
        found = self.flagged("R3", 'if "R1 n1 n2" not in deck:\n    d = {n: [1.004 * x for x in v] for n, v in d.items()}')
        self.assertFalse(found.proves, found.what)

    def test_what_proves_nothing_is_counted_apart(self):
        # Renamed nodes begin with q.  The exit code is that of the findings that prove something.
        for tolerances, code, where in ((10, 0, "weak"), (50, 1, "findings")):
            exe = self.program(f'if " q" in deck:\n    d = {{n: [(1 + {tolerances} * reltol) * x for x in v] for n, v in d.items()}}').exe
            out = self.folder / where
            words = ["run", "--exe", exe, "--seeds", "1:3", "--motifs", "ladder", "--relations", "R3", "--jobs", "2", "--quiet", "--out", str(out)]
            self.assertEqual(fuzz.main(words), code)
            for line in map(json.loads, (out / "seeds.jsonl").read_text().splitlines()):
                self.assertEqual({k: line[k] for k in ("weak", "findings")}, {"weak": [], "findings": [], where: ["R3"]})
            said = io.StringIO()
            with contextlib.redirect_stdout(said):
                fuzz.main(["show", str(out)])
            self.assertIn("3 seeds, 3 with a finding, 0 with weak ones only" if code else "3 seeds, 0 with a finding, 3 with weak ones only", said.getvalue())
            deck = next(iter((out / "decks").iterdir()))
            self.assertEqual(fuzz.main(["replay", str(deck), "--exe", exe, "--relation", "R3"]), code)

    def test_an_ammeter_that_lies(self):
        self.flagged("R5", 'if "Vmeter" in deck:\n    d["i(vmeter)"] = [1.05 * i for i in d["i(vmeter)"]]',
                     self.deck.copy(notes={**self.deck.notes, "meter": "R1"}))

    def test_an_ammeter_that_disturbs(self):
        self.flagged("R5", 'if "Vmeter" in deck:\n    d["n3"] = [0.95 * v for v in d["n3"]]')

    def test_what_does_not_scale(self):
        self.flagged("R6", 'd["n3"] = [v + 0.01 for v in d["n3"]]')

    def test_a_defect_of_two_elements_shrinks_to_them(self):
        extra = "".join(f"R{k} n2 m{k} {k}00\nC{k} m{k} 0 {k}e-11\n" for k in range(4, 9))
        deck = parse(SQUARE.replace(".tran", extra + ".tran"))
        runner = self.program(LOOSE + 'if "C2 " in deck and "R1 " in deck:\n        n = next(n for n in d if n[0] != "i")\n'
                                      '        d[n] = [v + 30 * reltol * max(map(abs, d[n])) * (s > 3e-5) for s, v in zip(t, d[n])]')

        def fails(other):
            runner.forget()
            return check(runner, other, "R1").word == "violated"

        self.assertTrue(fails(deck))
        small, _ = shrink(deck, fails, 400)
        names = {e.name for e in small.elements}
        # A source that makes something move is what they need.
        self.assertTrue({"R1", "C2"} <= names, names)
        self.assertLessEqual(len(names), 3, names)
        self.assertIsNone(ill_posed(small))

    def test_tight_runs_that_disagree(self):
        # In a linear circuit one of them is wrong.  A diode may amplify an error, so nothing is said.
        spoil = 'if 5e-5 < reltol < 5e-4:\n    d["n3"] = [1.01 * v for v in d["n3"]]'
        found = self.flagged("R1", spoil)
        self.assertIn("the tight runs disagree", found.what)
        self.assertTrue(found.proves, found.what)
        bent = parse(SQUARE.replace(".tran", "D1 n3 0 DI1\n.model DI1 D(is=1e-12)\n.tran"))
        self.assertEqual(check(self.program(spoil), bent, "R1").word, "no verdict")
        # A source without an exact answer: errors that add up cannot be told from a wrong step.
        smooth = parse(SQUARE.replace(".tran", "B1 n9 0 V = 1e-05*(0.5 + 0.5*tanh((time - 2e-05)/1e-06))\nR9 n9 0 1000\n.tran"))
        found = check(self.program(spoil), smooth, "R1")
        self.assertEqual((found.word, found.proves), ("violated", False), found.what)
        self.assertIn("no exact answer", found.what)

    def test_one_step_that_is_wrong(self):
        # 30 tolerances in one row, at rest, where all that is added stands alone.
        found = self.flagged("R8", 'k = next(k for k, s in enumerate(t) if s > 1.5e-5)\nd["n3"][k] += 30 * reltol * max(d["n3"])')
        self.assertTrue(found.proves and 28 < found.off < 32, found.what)

    def test_shrinking_does_not_make_a_source_look_at_itself(self):
        # Two controlled sources pass a current through a clamped node.  Joined to
        # the node that it looks at, such a source is a resistance, and with the
        # wrong sign a negative one: a circuit that fails for a reason of its own.
        deck = parse("* a clamp with a passing current\n*! seed=1\n*! reltol=0.001\n"
                     "I1 0 n1 pulse(0 0.001 1e-06 1e-08 1e-08 1e-05 1)\nR1 n1 0 1e+07\nD1 0 n1 DZ1\n"
                     "V2 n2 0 1\nR2 n2 n3 1000\nR3 n3 0 1000\nG1 0 n1 n3 0 0.5\nG2 n1 0 n3 0 0.5\n"
                     ".model DZ1 D(is=1e-14 n=1 bv=100 ibv=0.001 nbv=0.1)\n.tran 1e-07 2e-05\n.end\n")
        def fails(other):
            # As long as the source is there and looks at something.
            return any(e.name == "G1" and len(set(e.controls)) == 2 for e in other.elements)

        small, _ = shrink(deck, fails, 400)
        self.assertTrue(fails(small))
        self.assertEqual([e.line() for e in small.elements if set(e.watched()) & set(e.nodes) - {"0"}], [])


class Smaller(unittest.TestCase):
    def test_what_an_element_can_do_without(self):
        deck = deck_of("V1 n1 0 5\nR1 n1 n2 1000\nD1 n2 0 DI1\nC1 n2 0 1e-12 ic=2\n.model DI1 D(is=1e-12 n=1 cjo=1e-12 vj=0.7 m=0.5 tt=1e-9)")
        small, _ = shrink(deck, lambda d: d.find("D1") is not None and d.find("C1") is not None, 400)
        self.assertEqual(small.models["DI1"].split("(")[0], "D")
        self.assertEqual(set(card(small, small.find("D1"))), {"is", "n"})
        self.assertIsNone(small.find("C1").given())


def deck_of(lines, stop="1e-05", reltol="0.001", step="1e-07"):
    return parse(f"* a circuit\n*! seed=1\n*! reltol={reltol}\n{lines}\n.tran {step} {stop}\n.end\n")


class Misread(Runner):
    """The real program, given another circuit than the one that it is judged by."""

    def __init__(self, folder, old="", new=""):
        super().__init__(Path(EXE).resolve(), folder, 60)
        self.old, self.new = old, new

    def run(self, deck, reltol=None):
        text = deck.text()
        assert not self.old or text.count(self.old) == 1
        return super().run(parse(text.replace(self.old, self.new)) if self.old else deck, reltol)


class ScalesThatAreOff(unittest.TestCase):
    """A few per cent on a time, a threshold or a voltage scale, which every run of the
    program shares, so that no comparison of two of its runs shows it."""

    RING = deck_of("V1 n1 0 pulse(0 1 1e-06 1e-08 1e-08 2e-05 1)\nR1 n1 n2 70\nL1 n2 n3 1e-05\nC1 n3 0 1e-09\nR2 n3 0 1000")
    SINE = deck_of("V1 n1 0 sin(0 3 1e6 0)\nR1 n1 n2 1000\nC1 n2 0 1e-09")
    BENT = deck_of("V1 n1 0 sin(0 10 1e5 0)\nR1 n1 n2 10\nD1 n2 n3 DI1\nL1 n3 n4 0.001\nR2 n4 0 100\nD2 0 n3 DI1\n"
                   "V2 n5 0 pwl(0 0 5e-05 5)\nS1 n4 n6 n5 0 SW2\nR3 n6 0 100\n"
                   ".model DI1 D(is=1e-12 n=1)\n.model SW2 sw(vt=2.5 vh=0 ron=1 roff=1e+09)", "5e-05")
    RELAY = deck_of("V1 n1 0 sin(0 5 2e5 0)\nR1 n1 n2 1000\nV2 n2 0 0\nV3 n3 0 3\nR2 n3 n4 1000\nW1 n4 0 V2 CW1\n"
                    ".model CW1 csw(it=0.002 ih=0 ron=10 roff=1e+08)")
    # Where a diode of BENT turns off, its tight runs are up to 26 tolerances apart at some frequencies
    # and then R1 has no verdict. At 1.02e5 Hz they agree.
    PLANTED = ((RING, "L1 n2 n3 1e-05", "L1 n2 n3 1.03e-05", "R8,R9"), (RING, "C1 n3 0 1e-09", "C1 n3 0 0.97e-09", "R8"),
               (SINE, "sin(0 3 1e6", "sin(0 3 1.01e6", "R8,R10"), (BENT, "L1 n3 n4 0.001", "L1 n3 n4 0.00103", "R9"),
               (BENT, "is=1e-12 n=1)", "is=1e-12 n=1.03)", "R10"), (BENT, "vt=2.5", "vt=2.625", "R10"),
               (BENT, "sin(0 10 1e5", "sin(0 10 1.02e5", "R10"), (RELAY, "it=0.002", "it=0.0021", "R10"))

    def test_they_are_seen(self):
        with tempfile.TemporaryDirectory() as folder:
            for deck in (self.RING, self.SINE, self.BENT, self.RELAY):
                for relation in ("R1", "R8", "R9", "R10"):
                    found = check(Misread(folder), deck, relation)
                    self.assertIn(found.word, ("holds", "does not apply"), f"{relation}: {found.what}")
            for deck, old, new, relations in self.PLANTED:
                for relation in relations.split(","):
                    found = check(Misread(folder, old, new), deck, relation)
                    self.assertEqual((found.word, found.proves), ("violated", True), f"{old} -> {new}, {relation}: {found.what}")
                # Which is what the comparisons of runs do not see.
                self.assertEqual(check(Misread(folder, old, new), deck, "R1").word, "holds", new)


class Generator(unittest.TestCase):
    def text(self, seeds, kit=False):
        return "".join(generate.circuit(s, None, kit).text() for s in seeds)

    def test_the_same_seed_gives_the_same_deck(self):
        # Also in another process with another order of its hashes.
        code = f"import sys; sys.path.insert(0, {str(HERE)!r}); import generate; print(generate.digest(), end='')"
        texts = {subprocess.run([sys.executable, "-B", "-c", code], capture_output=True, text=True, check=True,
                                env={**os.environ, "PYTHONHASHSEED": h}).stdout for h in ("1", "2")}
        self.assertEqual(len(texts), 1)
        # The same on every machine and version.  A change of the generator changes
        # this number: put the new one here, expect other seeds to find things, and
        # write seeds/expected.txt anew.
        self.assertEqual(texts.pop(), "bbe2b096377ee3f8")

    def test_decks_are_well_posed_and_can_be_read_back(self):
        motifs = Counter()
        for s in range(1, 400):
            deck = generate.circuit(s, None, s % 4 == 0)
            motifs.update(deck.notes["motifs"].split(","))
            self.assertIsNone(ill_posed(deck), s)
            self.assertTrue(1 <= len(deck.nodes()) <= generate.MOST_NODES, s)
            self.assertEqual(parse(deck.text()).text(), deck.text())
        self.assertEqual(set(motifs), {*generate.MOTIFS, *generate.KIT})

    def test_every_kind_of_element_is_made(self):
        # Each at least once in a hundred circuits.
        count, last = Counter(), 1000
        for s in range(1, last + 1):
            deck = generate.circuit(s)
            found, corners = set(), []
            for e in deck.elements:
                found |= {e.kind} | ({f"{e.kind} ic="} if e.given() is not None else set())
                if e.kind == "I" and "(" not in e.tail:
                    found.add("a steady current")
                if e.kind == "B" and not e.is_voltage:
                    found.add("a behavioural current")
                if e.kind == "D":
                    found |= {"D " + word for word in card(deck, e)}
                if e.kind in "QM":
                    found.add(re.match(r"\w+\((?:level=\d+)?", deck.models[e.model()]).group())
                if e.kind in "VB" and e.is_voltage:
                    try:
                        w = exact.wave(e, Fraction(deck.stop))
                    except exact.Unknown:
                        continue
                    corners.append({float(c[0]) for c in w.corners if c[0]})
                    if max(abs(c[1]) for c in w.corners) >= 400 and any(x.kind == "D" for x in deck.elements):
                        found.add("400 V and a diode")
            if any(abs(a - b) <= 10 * generate.INSTANT * a for k, one in enumerate(corners) for two in corners[k + 1:] for a in one for b in two):
                found.add("two events within ten instants")
            count.update(found)
        for what in [*"RCLVIDBFHEGSWQMK", "C ic=", "L ic=", "D bv", "D cjo", "D tt", "npn(", "pnp(", "nmos(level=8", "nmos(level=14", "nmos(level=54",
                     "a steady current", "a behavioural current", "400 V and a diode", "two events within ten instants"]:
            self.assertGreaterEqual(count[what], last / 100, what)

    # One circuit for each kind of element that the first version of the generator did not have.
    READ = {
        "currents": "I1 0 n1 0.001\nR1 n1 0 1000\nC1 n1 0 1e-09\nB1 n1 0 I = 0.0005*tanh(v(n1)/0.5)\nV1 n2 0 pulse(0 1 1e-06 1e-07 1e-07 3e-06 1)\nR2 n2 n1 2000",
        "W": "V1 n1 0 sin(0 5 2e5 0)\nR1 n1 n2 1000\nV2 n2 0 0\nV3 n3 0 3\nR2 n3 n4 1000\nC1 n4 0 1e-10\nW1 n4 0 V2 CW1\n"
             ".model CW1 csw(it=0.002 ih=0.0005 ron=10 roff=1e+08)",
        "ic=": "C1 n1 0 1e-09 ic=3\nC2 n2 0 2e-09 ic=-1\nR1 n1 n2 500\nL1 n2 n3 0.0001 ic=0.002\nR2 n3 0 100",
        "charged diode": "V1 n1 0 sin(0 5 2e5 0)\nR1 n1 n2 1000\nD1 n2 0 DI1\n.model DI1 D(is=1e-12 n=1 cjo=5e-11 vj=0.7 m=0.5 tt=2e-07)",
        "Q": "V1 n1 0 5\nV2 n2 0 sin(0 0.1 2e5 0)\nR1 n1 n3 2000\nQ1 n3 n2 n4 QP1\nQ2 n1 0 n4 QP1\nI1 n4 0 0.001\n"
             ".model QP1 npn(is=1e-15 bf=100 vaf=50 cje=1e-12 cjc=1e-12 tf=1e-10)",
        "Q pnp": "V1 n1 0 -5\nV2 n2 0 sin(0 0.1 2e5 0)\nR1 n1 n3 2000\nQ1 n3 n2 n4 QP1\nQ2 n1 0 n4 QP1\nI1 n4 0 -0.001\n.model QP1 pnp(is=1e-15 bf=100 vaf=50)",
        **{f"M {card}": "V1 n1 0 1.8\nV2 n2 0 pulse(0 1.8 1e-06 1e-08 1e-08 3e-06 1)\n"
                        "M1 n3 n2 0 0 MN1 w=2e-06 l=2e-07 ad=1e-12 as=1e-12 pd=5e-06 ps=5e-06\n"
                        "M2 n3 n2 n1 n1 MP2 w=4e-06 l=2e-07 ad=2e-12 as=2e-12 pd=9e-06 ps=9e-06\nC1 n3 0 1e-13\n"
                        f".model MN1 nmos({card})\n.model MP2 pmos({card})" for card in generate.CARDS},
    }

    def test_ngspice_reads_the_same_deck(self):
        # And gives the same: so both read every parameter, and as the same thing.
        lack = missing(False, True)
        if lack:
            self.skipTest(lack)
        with tempfile.TemporaryDirectory() as folder:
            runner = Runner(Path(EXE).resolve(), folder, 60)
            for what, lines in self.READ.items():
                deck = deck_of(lines)
                deck.uic = "ic=" in lines
                theirs = runner.second(deck)
                found = apart(deck, begun(runner.run(deck, 1e-5), theirs.t[0]), theirs, 1e-3)
                self.assertLess(found.off, 20, f"{what}: {found}")

    def test_the_engine_runs_nearly_all_of_them(self):
        with tempfile.TemporaryDirectory() as folder:
            runner = Runner(Path(EXE).resolve(), folder, 60)
            words = Counter()
            said = []
            for s in range(1, 101):
                v = check(runner, generate.circuit(s), "R0")
                runner.forget()
                words[v.word] += 1
                if v.word != "holds":
                    said.append(f"seed {s}: {v.what}")
        self.assertGreaterEqual(words["holds"], 95, "\n".join(said))


class Distances(unittest.TestCase):
    T = [k / 1000 for k in range(1001)]

    def record(self, f, t=None):
        t = t or self.T
        return Record(t, {"x": [f(s) for s in t]})

    def test_a_record_and_itself(self):
        a = self.record(lambda s: s * s)
        self.assertEqual(compare(a, a, 1e-3).off, 0.0)

    def test_tolerances_are_counted_against_the_largest_value(self):
        a, b = self.record(lambda s: 2.02), self.record(lambda s: 2.0)
        self.assertAlmostEqual(compare(a, b, 1e-3).off, 0.02 / (2e-3 + 1e-6), 6)

    def test_a_pulse_that_was_stepped_over(self):
        pulse = self.record(lambda s: float(0.5 < s < 0.51))
        flat = self.record(lambda s: 0.0, [0.0, 0.2, 0.9, 1.0])
        found = compare(flat, pulse, 1e-4)
        self.assertGreater(found.off, 9000)

    def test_an_edge_that_is_a_little_late(self):
        def step(at):
            return self.record(lambda s: float(s >= at), sorted([*self.T, at, at - 1e-9]))
        self.assertLess(compare(step(0.505), step(0.5), 1e-3).off, 20)
        self.assertGreater(compare(step(0.55), step(0.5), 1e-3).off, 500)

    def test_an_edge_at_the_very_end(self):
        def step(at):
            return self.record(lambda s: float(s >= at), sorted([*self.T, at, at - 1e-9]))
        self.assertLess(compare(step(0.985), step(0.995), 1e-3).off, 20)
        self.assertGreater(compare(step(0.9), step(0.995), 1e-3).off, 500)

        # One run has an edge just before the end, which the other has just after it, and it is only 30 tolerances high.
        flat = self.record(lambda s: 1.0)
        for at, seen in ((0.985, False), (0.9, True)):
            late = self.record(lambda s: 1.0 + 0.03 * (s >= at), sorted([*self.T, at, at - 1e-9]))
            for a, b in ((late, flat), (flat, late)):
                self.assertEqual(compare(a, b, 1e-3).off > 29, seen)
                self.assertEqual(compare(a, b, 1e-3).off > 20, seen)

        # An edge of 1 V that is 10 tolerances further in one run than in the other: nothing, also where 2 are the limit.
        def rise(at):
            return self.record(lambda s: min(max((s - at) / 0.01, 0.0), 1.0))

        self.assertLess(compare(rise(0.9951), rise(0.995), 1e-3).off, 1)

    def test_a_step_at_time_0_that_is_one_step_late(self):
        # 20 reltol of the time are nothing there, but the engine's own first step has a length.
        def step(at):
            return self.record(lambda s: float(s > 0), [0.0, at, *self.T[1:]])
        self.assertLess(compare(step(1e-9), step(1e-5), 1e-3).off, 20)
        self.assertLess(compare(step(1e-5), step(1e-9), 1e-3).off, 20)
        # The slack ends at 20 reltol of a hundredth of the run, 2e-4 here.
        self.assertGreater(compare(step(5e-4), step(1e-9), 1e-3).off, 500)
        self.assertGreater(compare(step(1e-9), step(5e-4), 1e-3).off, 500)

    def test_an_oscillation_that_is_ahead_at_the_end(self):
        # The slack at the end is 0.02.  What the first run has reached there, the second would have reached later.
        def wave(ahead):
            return self.record(lambda s: math.sin(20 * math.pi * s * (1 + ahead)))
        for a, b in ((0.01, 0.0), (0.0, 0.01)):
            self.assertLess(compare(wave(a), wave(b), 1e-3).off, 20)
        self.assertGreater(compare(wave(0.04), wave(0.0), 1e-3).off, 100)
        # A row in the slack before the end is judged by no line, but the end itself is.
        drift = self.record(lambda s: 1.0 + 2.0 * max(s - 0.985, 0.0))
        self.assertAlmostEqual(compare(drift, self.record(lambda s: 1.0), 1e-3).off, 30.0, 0)

    def test_a_long_step_on_a_smooth_curve(self):
        a = self.record(lambda s: s * s, [k / 10 for k in range(11)])
        self.assertLess(compare(a, self.record(lambda s: s * s), 1e-3).off, 5)

    def test_a_spike_is_judged_by_its_charge(self):
        def spike(width, charge):
            return Record([0.0, 0.5, 0.5 + width, 0.5 + 2 * width, 1.0], {"i(v1)": [0.0, 0.0, charge / width, 0.0, 0.0]})
        self.assertLess(compare(spike(1e-9, 1.0), spike(1e-6, 1.0), 1e-3, spikes={"i(v1)"}).off, 1)
        self.assertGreater(compare(spike(1e-9, 1.0), spike(1e-6, 1.0), 1e-3).off, 100)
        self.assertGreater(compare(spike(1e-9, 0.9), spike(1e-6, 1.0), 1e-3, spikes={"i(v1)"}).off, 50)

    def test_a_row_that_is_no_point_counts_for_its_charge_only(self):
        # A current of 1 A.  With a row of 1.1 A in a step of 0.1 s the lines hold 0.5 % more charge.
        steady = Record([0.0, 0.1, 1.0], {"i(v1)": [1.0, 1.0, 1.0]})

        def off(value, is_point):
            row = Record([0.0, 0.4, 0.42, 0.5, 1.0], {"i(v1)": [1.0, 1.0, value, 1.0, 1.0]}, [True, True, is_point, True, True])
            self.assertEqual(len(row.points()), 4 + is_point)
            found = compare(row, steady, 1e-3)
            return found.measure, round(found.off)
        self.assertEqual(off(1.1, False), ("area", 5))
        self.assertEqual(off(1.1, True), ("tube", 100))
        self.assertEqual(off(1.5, False), ("area", 25))

    def test_balance_finds_the_worst_stretch(self):
        # 1 % of what moves between 0.4 and 0.6 is missing, and nothing else.
        t = self.T
        missing = [0.01 * min(max(s - 0.4, 0.0), 0.2) for s in t]
        off, (a, b) = balance(t, missing, t, 1e-3, 0.0)
        self.assertAlmostEqual(off, 10.0, 3)
        self.assertTrue(0.399 <= a < b <= 0.601 and b - a >= 0.0999, (a, b))
        self.assertEqual(balance(t, [0.0] * len(t), t, 1e-3, 0.0)[0], 0.0)


    def test_a_charge_against_all_that_moved(self):
        # 0.03 of the 1 that moves is missing from 0.5 on; or only for 0.015, which is within 20 reltol of the time.
        t = self.T
        gone = [0.03 * (s > 0.5) for s in t]
        self.assertAlmostEqual(against_all(t, gone, 1e-3, 0.0), 30.0, 6)
        self.assertAlmostEqual(against_all(t, gone, 1e-3, 0.0, 0.02), 30.0, 6)
        late = [0.03 * (0.5 < s <= 0.515) for s in t]
        self.assertAlmostEqual(against_all(t, late, 1e-3, 0.0), 30.0, 6)
        self.assertEqual(against_all(t, late, 1e-3, 0.0, 0.02), 0.0)
        longer = [0.03 * (0.5 < s <= 0.55) for s in t]
        self.assertAlmostEqual(against_all(t, longer, 1e-3, 0.0, 0.02), 30.0, 6)
        # What is missing at the end of the run does not come any more.
        last = [0.03 * (s > 0.99) for s in t]
        self.assertAlmostEqual(against_all(t, last, 1e-3, 0.0, 0.02), 30.0, 6)


def made_up(t, **columns):
    """A record; i_v1 stands for i(v1)."""
    return Record(t, {n.replace("_", "(") + ")" * ("_" in n): v for n, v in columns.items()})


class Told:
    """In place of a program: a record made up for the test, or a function that makes
    one for a tolerance."""

    def __init__(self, record):
        self.record = record

    def run(self, deck, reltol=None):
        return self.record(reltol or deck.reltol) if callable(self.record) else self.record


class LetGo:
    """In place of a program: a latch of n1 and n2, with n5 and n6 behind ammeters at n2, that falls to
    the side that is higher at the start.  The program is some tolerances wrong about that if the
    print step is shorter than 0.1 us.  If it is not, a latch without a capacitor stays where it is."""

    def __init__(self, wrong):
        self.wrong = wrong

    def run(self, deck, reltol=None):
        first, second = deck.initial["n1"], sum(deck.initial[n] for n in ("n2", "n5", "n6")) / 3
        up = first - second > self.wrong * 5 * (reltol or deck.reltol) * (deck.step < 1e-7)
        high, low = (5.0 * x for x in (up, not up))
        if deck.step >= 1e-7 and not any(e.kind == "C" for e in deck.elements):
            high, low = first, second
        rows = {n: [start, end, end] for n, start, end in (("n1", first, high), ("n3", high, high), ("n4", low, low),
                                                           *((n, second, low) for n in ("n2", "n5", "n6")))}
        return made_up([0.0, 1e-9, 1e-5], i_b1=[0.0] * 3, i_b2=[0.0] * 3, i_v1=[0.0] * 3, i_v2=[0.0] * 3, **rows)


class MadeUp(unittest.TestCase):
    """A ramp of 0.1 V/us from 20 us on across 1 nF: 0.1 mA."""

    DECK = parse("* a ramp across a capacitor\n*! seed=1\n*! reltol=0.001\n"
                 "V1 n1 0 pwl(0 0 2e-05 0 1e-04 8)\nC1 n1 0 1e-09\n.tran 1e-06 0.0001\n.end\n")

    def verdict(self, first, amps):
        """R4 on a record whose voltages are exact, with a step of `first` seconds after the corner."""
        t = [0.0, 1e-5, 2e-5, 2e-5 + first] + [k * 1e-6 for k in range(22, 101)]
        return record_balances(Told(made_up(t, n1=[1e5 * max(s - 2e-5, 0.0) for s in t], i_v1=[amps(s) for s in t])), self.DECK)

    def test_a_corner_in_a_record_that_is_exact_at_every_row(self):
        # The line from the corner to the next row leaves out a triangle.  However short that step is, the
        # triangle is a third of what has moved until then; but of what moves in the run it is 0.4 % or less.
        for first in (1.2e-6, 1e-8):
            found = self.verdict(first, lambda s: -1e-4 * (s > 2e-5))
            self.assertEqual((found.word, found.proves), ("violated", False), found.what)
            self.assertTrue(found.off > 300 and found.notes["whole"] < 5, found.what)

    def test_a_charge_that_is_missing(self):
        # The same corner, and no current for 5 us, which is 6 % of all that moves.
        found = self.verdict(1e-8, lambda s: -1e-4 * (s > 2e-5 and not 5e-5 < s < 5.5e-5))
        self.assertEqual((found.word, found.proves), ("violated", True), found.what)
        self.assertTrue(20 < found.notes["lasting"] <= found.notes["whole"] < found.off, found.what)

    def test_a_resistor_at_a_node_that_jumps(self):
        # Two switches are closed together for 0.24 ps, and 3.7 fF behind 100 Ohm take up 1.93 V.  Then n2 falls back from 4 V in
        # the 50 fs in which the engine crosses that jump.  The area under this line never flowed, which is no mistake of
        # the record.  A capacitor that has lost 0.5 V at the end is one.
        lines = "V1 n1 0 4\nV2 n4 0 1\nS1 n1 n2 n4 0 SW1\nR1 n2 n3 100\nC1 n3 0 3.7e-15\n.model SW1 sw(vt=0.5 vh=0 ron=1 roff=1e12)"
        after = 1e-6 + 1e-17 + 3.7e-15 * 1.93 * 100 / (4 - 1.93 / 2)
        t = [0.0, 1e-6, 1e-6 + 1e-17, after, after + 5e-14, 2e-6, 1e-5]
        for end, words in ((1.93, ("holds", True)), (1.43, ("violated", True))):
            record = made_up(t, n1=[4.0] * 7, n2=[0.0, 0.0, 4.0, 4.0, 1.93, 1.93, end], n3=[0.0, 0.0, 0.0, 1.93, 1.93, 1.93, end],
                             n4=[1.0] * 7, i_v1=[0.0] * 7, i_v2=[0.0] * 7)
            found = record_balances(Told(record), deck_of(lines, reltol="0.0001"))
            self.assertEqual((found.word, found.proves), words, found.what)

    def by_step(self, rows, deck=deck_of("V1 n1 0 1\nR1 n1 0 1"), stops=False):
        """R2 on records that a function of the print step makes: lists of (time, voltage, current).
        `stops`: the tight runs with a short print step have no result."""
        class ByStep:
            def run(self, deck, reltol=None):
                if stops and reltol and deck.step < 1e-7:
                    raise Halt("stop", "time step too small")
                t, volts, amps = zip(*rows(deck.step))
                return made_up(t, n1=volts, i_v1=amps)
        found = check(ByStep(), deck, "R2")
        return found.word, found.proves, found.what

    def test_a_peak_whose_height_is_that_of_a_step(self):
        # 1 A, and at 1 us a charge of 0.1 pC in no time.  That is a peak as high as the crossing of the jump is short.  In the
        # area over the run this and all that follows makes 5 tolerances or less.
        def rows(step, after=1.0, pulse=0.0, alone=0.0):
            a = 1e-6 * min(step, 2e-7)
            found = [(0.0, 1.0), (1e-6, 1.0), (1e-6 + a, 1.0 + 1e-13 / a), (1e-6 + 2 * a, after), (1e-6 + 1e-9, after), (1e-6 + 2e-9, 1.0), (2e-6, 1.0)]
            if pulse:
                found += [(2e-6 + 1e-10, 1.1), (2e-6 + pulse, 1.1), (2e-6 + pulse + 1e-10, 1.0)]
            found += [(3e-6, 1.0), (3e-6 + 1e-14, 1.0 + alone), (3e-6 + 1e-9, 1.0), (1e-5, 1.0)]
            return [(t, 1.0, -amps) for t, amps in found]

        for proves, case in (
                (False, rows),
                # The current is too low for 1 ns.
                (True, lambda step: rows(step, after=0.9 if step > 1e-7 else 1.0)),
                # A pulse that one run does not show: 1 nC, or 50 nC, where 2 nC are 20 tolerances over a longest step.
                (False, lambda step: rows(step, pulse=1e-8 * (step <= 1e-7))), (True, lambda step: rows(step, pulse=5e-7 * (step <= 1e-7))),
                # A row that only one run has, and that ends a crossing where nothing jumps: 0.5 nC, or 50 nC.
                (False, lambda step: rows(step, alone=1.0 * (step > 1e-7))), (True, lambda step: rows(step, alone=100.0 * (step > 1e-7)))):
            found = self.by_step(case)
            self.assertEqual(found[:2], ("violated", proves), found[2])

    def test_what_the_finest_run_goes_over(self):
        # A source rises within 0.02 ps, and meanwhile its current of 1 A is 2 A and then 2.1 A.  The run with the short print
        # step has 2 A in every row there, and so many rows.  With one or two it has only told what charge moved.
        edge, deck = 2e-14, deck_of("V1 n1 0 pwl(0 0 1e-06 0 1.00000002e-06 1)\nC1 n1 0 2e-14\nR1 n1 0 1")
        for many, proves in ((1, False), (2, False), (4, True)):
            def rows(step):
                there = [(k / many, 2.0) for k in range(1, many + 1)] if step < 1e-7 else [(0.2, 2.02), (0.4, 2.05), (0.6, 2.1), (0.8, 2.1), (1.0, 2.1)]
                found = [(0.0, 0.0, 1.0), (1e-6, 0.0, 1.0), *((1e-6 + part * edge, part, amps) for part, amps in there)]
                return found + [(1e-6 + 2 * edge, 1.0, 1.0), (2e-6, 1.0, 1.0), (1e-5, 1.0, 1.0)]
            found = self.by_step(rows, deck)
            self.assertEqual(found[:2], ("violated", proves), f"{many} rows: {found[2]}")

    def test_a_finest_run_with_longer_steps(self):
        # A switch closes, and 100 A fall by e in 0.05 ps.  The run with the short print step gets over that in 14 fs and shows
        # 76 A.  The finest needs 100 fs, for with that print step no tight run has a result, and shows 14.5 A.  It accuses the
        # other only of what comes later: of a current that is 30 A too high for 0.4 ps.  The switch may close 0.1 ns later in
        # one of them, and one of them may follow what happens in steps that are longer than it needs to get over a jump.
        for late, high, first, proves in ((1e-10, 0.0, 0.0, False), (1e-10, 30.0, 0.0, True), (0.0, 0.0, 3.5e-14, False), (0.0, 30.0, 3.5e-14, True)):
            def rows(step):
                start, short = 1e-6 + late * (step < 1e-7), first and step < 1e-7
                later = [k * first for k in range(1, 12)] if short else [1e-6 * min(step, 2e-7) + k * 5e-15 for k in range(81)]
                found = [(start + t, 1.0, 1.0 + 100.0 * math.exp(-t / 5e-14) + high * (step < 1e-7)) for t in later]
                return [(0.0, 1.0, 1.0), (start, 1.0, 1.0), *found, (1.001e-6, 1.0, 1.0), (2e-6, 1.0, 1.0), (1e-5, 1.0, 1.0)]
            found = self.by_step(rows, stops=True)
            self.assertEqual(found[:2], ("violated", proves), found[2])

    def test_a_voltage_that_is_there_for_no_time(self):
        # Where a jump is crossed in 0.1 ps, a run need not show 2 V that last for 0.1 ps.  It must show those of 20 ps.
        for lasts, proves in ((1e-13, False), (2e-11, True)):
            def rows(step):
                more = [(1e-6 + 1e-14, 2.0, 0.0), (1e-6 + lasts, 2.0, 0.0)] if step < 1e-7 else []
                return [(0.0, 1.0, 0.0), (1e-6, 1.0, 0.0), *more, (1e-6 + 1.1 * lasts, 1.0, 0.0), (1e-5, 1.0, 0.0)]
            found = self.by_step(rows)
            self.assertEqual(found[:2], ("violated", proves), found[2])

    def test_a_start_that_the_finest_run_does_not_show(self):
        # The run with the short print step has 1 V at time 0, which is what its first step of 10 ps has made of the 0 V that
        # the capacitor was given.  Another run may well record 0.5 V in between, but not after that step; and not at all if
        # the capacitor was given the 1 V.
        for given, when, proves in (("", 1e-13, False), ("", 2e-11, True), (" ic=1", 1e-13, True)):
            def rows(step):
                start = [(0.0, 1.0, 0.0), (1e-11, 1.0, 0.0)] if step < 1e-7 else [(0.0, 0.5, 0.0), (when, 0.5, 0.0), (3e-11, 1.0, 0.0)]
                return [*start, (1e-5, 1.0, 0.0)]
            found = self.by_step(rows, deck_of(f"V1 n1 0 1\nR1 n1 0 1\nC1 n1 0 1e-09{given}", stop="1e-05 uic"))
            self.assertEqual(found[:2], ("violated", proves), found[2])

    def test_a_start_that_moves_charge_in_no_time(self):
        # What a diode takes from a capacitor in no time goes on moving, here by 0.1 nC in every e-fold of time.  So a record
        # has more of it if its first step is shorter: 4 % between two print steps.  That is a finding where the capacitor
        # starts as it was given, and not where it does not.  A current that is wrong later is one in any case.
        def rows(step, late=0.0):
            t = [0.0, 1e-9 * step, *(10 ** (k / 8) for k in range(-120, -40)), 1.1e-6, 1e-5]
            return [(s, 1.0, -1e-10 / s - late * (1e-6 < s < 5e-6) if s else 0.0) for s in t]

        for given, late, words in ((" ic=1", 0.0, ("violated", True)), ("", 0.0, ("holds", True)), ("", 1e-3, ("violated", True))):
            deck = deck_of(f"V1 n1 0 1\nR1 n1 0 1\nC1 n1 0 1e-09{given}", stop="1e-05 uic")
            found = self.by_step(lambda step: rows(step, late * (step > 1e-7)), deck)
            self.assertEqual(found[:2], words, found[2])

    def test_a_coil_that_is_cut_off(self):
        # 20 mA stop within the two steps that cross a jump, and the voltage between their rows holds the flux; or half of it.
        for part, words in ((1.0, ("holds", True)), (0.5, ("violated", True))):
            high = part * 0.13 * 0.02 / 1e-13
            record = made_up([0.0, 1e-6, 1e-6 + 1e-13, 1e-6 + 2e-13, 2e-6, 1e-5],
                             n1=[0.0, 0.0, -high, 0.0, 0.0, 0.0], i_l1=[0.02, 0.02, 0.01, 0.0, 0.0, 0.0])
            found = relations.flux_balances(Told(record), deck_of("I1 0 n1 0.02\nL1 n1 0 0.13"))
            self.assertEqual((found.word, found.proves), words, found.what)


class Undecided(unittest.TestCase):
    def test_a_latch_that_is_let_go_near_its_balance(self):
        lines = "\n".join(f"B{k} n{k + 2} 0 V = 2.5 - 2.5*tanh(5*(v(n{3 - k}) - 2.5))\nR{k} n{k + 2} n{k} 1000" for k in (1, 2))
        lines += "\nV1 n2 n5 0\nV2 n2 n6 0"
        charged = lines + "".join(f"\nC{k} n{k} 0 1e-12" for k in (1, 2, 5, 6))
        # How many tolerances the sides are apart at the start, and how many the program is wrong.  One and a half
        # are taken away where both sides start one tolerance off, the second with all three of its nodes.
        for body, off, wrong, word in ((charged, 0.1, 1, "no verdict"), (charged, 1.4, 2, "no verdict"), (charged, 10, 1, "holds"),
                                       (charged, 10, 15, "violated"), (lines, 0.1, 0, "no verdict"), (lines, 10, 0, "violated")):
            first, second = 2.5 + 0.0025 * off, 2.5 - 0.0025 * off      # one tolerance is 5 mV at reltol 1e-3
            deck = deck_of(f"{body}\n.ic v(n1)={first} v(n2)={second} v(n5)={second} v(n6)={second}")
            found = check(LetGo(wrong), deck, "R2")
            self.assertEqual((found.word, found.proves), (word, True), found.what)
            if word == "no verdict":
                self.assertIn("a start one tolerance off changes v(", found.what)


class Exact(unittest.TestCase):
    """The exact answer against formulas."""

    RC = "R1 n1 n2 1000\nC1 n2 0 1e-09"      # 1 us
    LC = "L1 n1 n2 0.001\nC1 n2 0 1e-09\nR1 n1 0 1000"     # 1e6 radians per second

    def answers(self, deck, right, places, times=None, **how):
        """`right(t)` gives some unknowns at a time, and their integrals under the name with a star."""
        answer = exact.Answer(deck)
        t = [deck.stop * k / 97 for k in range(98)] if times is None else times
        rows = list(answer.along(t, **how))
        due = [right(s) for s in t]
        for name in due[0]:
            k = answer.names.index(name.strip("*"))
            got = [row.sides[0][name.endswith("*")][k] for row in rows]
            size = max(abs(d[name]) for d in due)
            worst = max(abs(g - d[name]) for g, d in zip(got, due))
            self.assertLess(worst, size * 10 ** type(size)(-places), name)

    def test_a_ramp_into_a_capacitor_to_forty_digits(self):
        # All times are powers of two or sums of them, so that nothing has to be rounded.
        bend, stop = Decimal(2) ** -19, Decimal(2) ** -17
        deck = deck_of(f"V1 n1 0 pwl(0 0 {bend} 4 1 4)\n{self.RC}", stop)

        def right(s):
            tau, slope = Decimal("1e-6"), 4 / bend

            def ramp(t):
                return slope * (t - tau * (1 - (-t / tau).exp())) if t > 0 else Decimal(0)
            v = ramp(s) - ramp(s - bend)
            # The charge that the source has delivered is the one that the capacitor holds.
            return {"n2": v, "i(v1)*": -v * Decimal("1e-9"), "i(v1)": (v - slope * min(s, bend)) / 1000}

        with localcontext() as c:
            c.prec = 60
            self.answers(deck, right, 40, [stop * k / 128 for k in range(129)], exact=True)
        self.answers(deck, lambda s: {n: float(v) for n, v in right(Decimal(s)).items()}, 12)

    def test_a_sine_into_a_capacitor(self):
        def right(t, w=2 * math.pi * 1e6, tau=1e-6):
            x = w * tau
            return {"n2": 3 * (math.sin(w * t) - x * math.cos(w * t) + x * math.exp(-t / tau)) / (1 + x * x)}
        self.answers(deck_of(f"V1 n1 0 sin(0 3 1e6 0)\n{self.RC}"), right, 11)
        late = deck_of(f"V1 n1 0 sin(0 3 1e6 2.5e-06)\n{self.RC}")
        self.answers(late, lambda t: right(max(t - 2.5e-6, 0.0)), 11)

    def test_an_exponential_into_a_capacitor(self):
        def rise(t, tau=2e-6, rc=1e-6):
            return 5 * (1 - (tau * math.exp(-t / tau) - rc * math.exp(-t / rc)) / (tau - rc)) if t > 0 else 0.0
        self.answers(deck_of(f"V1 n1 0 exp(0 5 1e-06 2e-06 4e-06 2e-06)\n{self.RC}"), lambda t: {"n2": rise(t - 1e-6) - rise(t - 4e-6)}, 11)

    def test_a_ringing_that_goes_on_for_sixteen_hundred_periods(self):
        # A ramp of 100 V/s: the voltage swings around it, and the current around C times the slope.
        deck = deck_of(f"V1 n1 0 pwl(0 0 0.01 1)\n{self.LC}", "0.01")
        self.answers(deck, lambda t: {"n2": 100 * (t - math.sin(1e6 * t) * 1e-6), "i(l1)": 1e-7 * (1 - math.cos(1e6 * t))}, 10)

    def test_a_jump_into_two_capacitors(self):
        deck = deck_of("B1 n1 0 V = (time > 4e-06 ? 5 : 0)\nC1 n1 n2 1e-09\nC2 n2 0 4e-09\nR1 n2 0 1000")
        self.answers(deck, lambda t: {"n2": (t > 4e-6) * math.exp((4e-6 - t) / 5e-6), "n1": 5.0 * (t > 4e-6)}, 12)
        answer = exact.Answer(deck)
        at, after = answer.along([4e-6, 4.0001e-6])
        # The charge moves in no time, so the time of the jump has two sides, and the row after it has the charge.
        self.assertEqual(sorted(round(w[answer.names.index("i(b1)")] * 1e9, 12) for _, w in at.sides), [-4.0, 0.0])
        self.assertIn(answer.names.index("i(b1)"), after.spiked)

    def test_a_coil_that_feeds_another(self):
        # 1 A/us into 1 mH, 0.4 mH between them, 0.64 mH on 100 Ohm.
        deck = deck_of("I1 0 n1 pwl(0 0 1e-05 10)\nR1 n1 0 1e+09\nL1 n1 0 0.001\nL2 n2 0 0.00064\nK1 L1 L2 0.5\nR2 n2 0 100")
        self.answers(deck, lambda t: {"n2": 400 * (1 - math.exp(-t * 100 / 0.00064))}, 5)

    def test_two_things_at_nearly_one_time(self):
        # An edge that lasts three instants, and a jump one instant after its begin.  The row at the
        # end of the crossing may show the jump or not, but the edge is over.
        at = 2.0 ** -20
        jump, end, row = (at * (1 + k * generate.INSTANT) for k in (1, 3, 7))
        deck = deck_of(f"B1 n1 0 V = (time > {jump!r} ? 1 : 0)\nV1 n2 0 pwl(0 0 {at!r} 0 {end!r} 2)\nR1 n1 n3 1000\nR2 n2 n3 1000\nR3 n3 0 1000",
                       repr(8 * at))
        answer = exact.Answer(deck)
        k = [answer.names.index(n) for n in ("n1", "n2", "n3")]
        sides = [[round(v[j], 9) for j in k] for v, _ in next(answer.along([row])).sides]
        self.assertEqual(sides, [[1.0, 2.0, 1.0], [0.0, 2.0, round(2 / 3, 9)]])

    def test_capacitors_that_start_with_a_charge(self):
        # 3 V and -1 V on 1 nF and 2 nF, joined by 500 Ohm: 1/3 V in the end, 1/3 us.
        deck = deck_of("C1 n1 0 1e-09 ic=3\nC2 n2 0 2e-09 ic=-1\nR1 n1 n2 500")
        deck.uic = True
        answer = exact.Answer(deck)
        self.assertEqual(answer.initial, {"n1": 3.0, "n2": -1.0})
        self.answers(deck, lambda t: {"n1": 1 / 3 + 8 / 3 * math.exp(-t * 3e6), "n2": 1 / 3 - 4 / 3 * math.exp(-t * 3e6)}, 12,
                     start=answer.started({"n1": 3.0, "n2": -1.0}))

    def test_what_a_circuit_starts_with(self):
        def begins(lines, uic=True, **initial):
            deck = deck_of(lines)
            deck.uic, deck.initial = uic, initial
            return exact.Answer(deck).initial
        # A capacitor to a source that holds 5 V, one between two nodes, and a coil.
        lines = "V1 n1 0 5\nC1 n1 n2 1e-09 ic=2\nC2 n3 n2 1e-09{}\nR1 n2 0 1\nR2 n3 0 1\nL1 n3 n4 1e-06{}\nR3 n4 0 1"
        self.assertEqual(begins(lines.format(" ic=1", " ic=0.5")), {"n2": 3.0, "n3": 4.0, "i(l1)": 0.5})
        self.assertEqual(begins(lines.format("", "")), {"n2": 3.0, "n3": 3.0, "i(l1)": 0.0})
        self.assertEqual(begins("C1 n1 0 1e-09\nR1 n1 0 1", n1=2.0), {"n1": 2.0})
        self.assertEqual(begins("C1 n1 0 1e-09\nR1 n1 0 1", False, n1=2.0), {"n1": 2.0})
        # Two capacitors side by side with two voltages: the charge finds its own way, and nothing is said.
        self.assertEqual(begins("C1 n1 0 1e-09 ic=1\nC2 n1 0 1e-09 ic=2\nR1 n1 0 1"), {})

    def test_what_has_no_exact_answer_here(self):
        for line in ("D1 n1 0 DI1", "S1 n1 0 n2 0 SW1", "B1 n3 0 V = v(n1)*v(n2)", "B1 n3 0 V = 2*tanh(time/1e-6)", "V2 n3 0 sffm(0 1 1e6 1 1e5)"):
            with self.assertRaises(exact.Unknown, msg=line):
                exact.Answer(deck_of(f"V1 n1 0 1\n{self.RC}\n{line}"))
        for lines in ("V1 n1 0 1\nV2 n1 0 1\nR1 n1 0 1", "I1 0 n1 1\nC1 n1 0 1"):
            with self.assertRaises(exact.Unknown, msg=lines):
                exact.Answer(deck_of(lines)).rest()

    def ringing(self, off, rows=20.0):
        """A program whose rows are right but for a time scale that is `off(reltol)` too
        slow, and which makes `rows` rows in a radian at reltol 1e-3."""
        def record(reltol):
            n = int(rows * 100 * (reltol / 1e-3) ** (-1 / 3))
            t = [1e-4 * k / n for k in range(n + 1)]
            late = [s * (1 - off(reltol)) for s in t]
            swing = [1e-5 * (1 - math.cos(1e6 * s)) for s in late]
            return made_up(t, n1=[1e4 * s for s in t], n2=[1e4 * (s - math.sin(1e6 * a) * 1e-6) for s, a in zip(t, late)],
                           i_v1=[-i - 10 * s for i, s in zip(swing, t)], i_l1=swing)
        deck = deck_of(f"V1 n1 0 pwl(0 0 0.0001 1)\n{self.LC}", "0.0001")
        return Told(record), deck

    def test_errors_that_add_up_and_errors_of_a_step(self):
        # Exact rows are right.  A time scale that is 5 % off at reltol 1e-3, and less off as the tolerance falls and
        # the steps get shorter, makes no step wrong.  One that stays 5 % off does, where the tolerance is small.
        program, deck = self.ringing(lambda reltol: 0.0)
        found = check(program, deck, "R8")
        self.assertEqual(found.word, "holds", found.what)
        program, deck = self.ringing(lambda reltol: 0.05 * (reltol / 1e-3) ** (2 / 3))
        for relation in ("R8", "R1"):
            found = check(program, deck, relation)
            self.assertEqual(found.word, "adds up", found.what)
        # The same where the tight runs are right, and where a second simulator is.
        right, _ = self.ringing(lambda reltol: 0.0)
        program, deck = self.ringing(lambda reltol: 0.05 * (reltol / 1e-3) ** 4)
        program.ngspice, program.second = True, right.run
        for relation in ("R1", "R7"):
            found = check(program, deck, relation)
            self.assertEqual(found.word, "adds up", found.what)
        program, deck = self.ringing(lambda reltol: 0.05)
        found = check(program, deck, "R8")
        self.assertEqual((found.word, found.proves), ("violated", True), found.what)
        self.assertIn("step", found.what)

    def test_an_old_error_at_a_jump(self):
        # A node that is 45 tolerances too high, by one for each of 45 steps, goes down by 30 at a jump.
        # The row that ends the crossing is then nearer to the node before the jump than after it.  It still
        # shows the state after it, and the next step adds nothing.
        deck = deck_of("V1 n1 0 1\nR3 n1 0 1000\nR1 n1 n2 1e+06\nC1 n2 0 9.7e-10\nC2 n2 n3 3e-11\n"
                       "B1 n3 0 V = (time > 7e-06 ? -1 : 0)\nR4 n3 0 1000")
        t = sorted([k * 1e-7 for k in range(101) if k != 70] + [7e-6, 7e-6 + 1e-13, 7e-6 + 2e-13])
        down = [float(s > 7e-6) for s in t]
        spike = [3e-11 * 0.97 / 1e-13 * (s == 7e-6 + 1e-13) for s in t]

        def record(reltol):
            volts = [1 + reltol * min(s / 1e-7, 45.0) - 0.03 * x for s, x in zip(t, down)]
            return made_up(t, n1=[1.0] * len(t), n2=volts, n3=[-x for x in down], i_v1=[-1e-3 - (1 - v) / 1e6 for v in volts],
                           i_b1=[1e-3 * x + s for x, s in zip(down, spike)])

        found = check(Told(record), deck, "R8")
        self.assertEqual(found.word, "adds up", found.what)

    def test_a_charge_that_the_rows_do_not_show(self):
        # The current of a capacitor across a source with a corner: exact at every row, but the first
        # row after the corner comes late, and the line to it holds 40 % of a charge that never moved.
        deck = deck_of("V1 n1 0 pwl(0 0 4e-06 0 8e-06 1 1 1)\nC1 n1 0 1e-09")
        for first, word in ((4e-9, "holds"), (3.2e-6, "violated")):
            t = sorted([0.0, 4e-6, 4e-6 + first, 8e-6, 8e-6 + 4e-9, 1e-5] + [1e-7 * k for k in range(100) if not 40 <= k <= 40 + first * 1e7])
            amps = [-2.5e-4 * (4e-6 < s <= 8e-6 + 1e-12) for s in t]
            found = check(Told(made_up(t, n1=[min(max(s - 4e-6, 0.0) / 4e-6, 1.0) for s in t], i_v1=amps)), deck, "R8")
            self.assertEqual(found.word, word, found.what)
        self.assertIn("i(v1) area", found.what)

    def test_rows_that_hold_a_charge(self):
        # A ramp into 1 kOhm and 1 nF, and a jump into another such pair.  Every row is exact, but the one that
        # follows the corner at once and the one that ends the crossing of the jump: there the current is what
        # makes the lines hold the charge that moves in the next microsecond, a tenth less or more than it is.
        deck = deck_of("V1 n1 0 pwl(0 0 2e-06 0 1e-05 0.8)\nR1 n1 n2 1000\nC1 n2 0 1e-09\n"
                       "B1 n3 0 V = (time > 7e-06 ? 0.1 : 0)\nR2 n3 n4 1000\nC2 n4 0 1e-09")
        deck.notes["meter"] = "R1"

        def rise(s):
            return 1 - math.exp(-max(s, 0.0) / 1e-6)

        def record(corner, jump):
            t = sorted([k * 1e-7 for k in range(101) if not (20 <= k < 30 or 70 <= k < 80)] + [2e-6, 2e-6 + corner, 7e-6, 7e-6 + jump])
            after = [k + 1 for k, s in enumerate(t) if s in (2e-6, 7e-6)]
            ramp, step = [1e-4 * rise(s - 2e-6) for s in t], [1e-4 * (s > 7e-6) * (1 - rise(s - 7e-6)) for s in t]
            volts = [1e5 * max(s - 2e-6, 0.0) for s in t]
            columns = dict(n1=volts, n2=[v - 1000 * i for v, i in zip(volts, ramp)], n3=[0.1 * (s > 7e-6) for s in t],
                           n4=[0.1 * rise(s - 7e-6) for s in t], meter=volts)
            for amps, k, volt in zip((ramp, step), after, ("n2", "n4")):
                q = 1e-9 * (columns[volt][k + 1] - columns[volt][k])
                amps[k] = 2 * q / (t[k + 1] - t[k]) - amps[k + 1]
            return Told(made_up(t, i_v1=[-i for i in ramp], i_b1=[-i for i in step], i_vmeter=ramp, **columns))

        rounding = 2e-6 * sys.float_info.epsilon
        for relation in ("R8", "R10", "R5"):
            found = check(record(rounding, 1e-13), deck, relation)
            self.assertEqual(found.word, "holds", found.what)
            # Later than that the row is a point like any other.
            found = check(record(1e-10, 1e-13), deck, relation)
            self.assertEqual((found.word, found.proves), ("violated", True), relation)
        # Between the two rows of the corner there is no step whose rounding could excuse a current.
        self.assertAlmostEqual(max(short_steps([0.0, 2e-6, 2e-6 + rounding, 3e-6])) * 1e-6, 1.0)


class Laws(unittest.TestCase):
    """Records that are made up from the elements' equations."""

    def test_the_flux_of_a_coil(self):
        # 1 V that comes and goes across 1 mH: 1 us of it makes 1 mA.  Then one of two steps with the voltage gone.
        deck = deck_of("V1 n1 0 pulse(0 1 1e-06 1e-06 1e-06 4e-06 1)\nL1 n1 0 0.001")
        t = [k * 1e-8 for k in range(1001)]
        volts = [min(max(s - 1e-6, 0.0) * 1e6, 1.0, max(7e-6 - s, 0.0) * 1e6) for s in t]
        amps = [0.0]
        for p, q in zip(volts, volts[1:]):
            amps.append(amps[-1] + (p + q) / 2 * 1e-8 / 0.001)
        for lost, word in ((0, "holds"), (15, "violated")):
            wrong = [v * (not 300 <= k < 300 + lost) for k, v in enumerate(volts)]
            found = check(Told(made_up(t, n1=wrong, i_v1=[-i for i in amps], i_l1=amps)), deck, "R9")
            self.assertEqual((found.word, found.proves), (word, True), found.what)
        self.assertIn("flux of l1", found.what)

    def test_the_law_of_a_diode_and_of_a_source(self):
        deck = deck_of("V1 n1 0 sin(0 5 1e5 0)\nR1 n1 n2 1000\nD1 n2 0 DI1\n.model DI1 D(is=1e-12 n=1)")
        t = [k * 1e-7 for k in range(101)]

        def record(emission=1.0, frequency=1e5):
            volts, middle = [5 * math.sin(2 * math.pi * frequency * s) for s in t], []
            for v in volts:
                low, high = min(v, 0.0), max(v, 0.0)
                for _ in range(200):
                    x = (low + high) / 2
                    too_much = 1e-12 * math.expm1(x / (emission * laws.THERMAL)) + 1e-12 * x > (v - x) / 1000
                    low, high = (low, x) if too_much else (x, high)
                middle.append(low)
            return made_up(t, n1=volts, n2=middle, i_v1=[(x - v) / 1000 for v, x in zip(volts, middle)])

        self.assertLess(check(Told(record()), deck, "R10").off, 1e-3)
        found = check(Told(record(emission=1.01)), deck, "R10")
        self.assertEqual((found.word, found.what[:19]), ("violated", "currents at node n2"), found.what)
        found = check(Told(record(frequency=1.01e5)), deck, "R10")
        self.assertEqual((found.word, found.what[:13]), ("violated", "voltage of v1"), found.what)

    def test_the_threshold_of_a_switch(self):
        # The control goes from 0 V to 5 V, and the switch closes some tolerances of it too late or too early.
        deck = deck_of("V1 n1 0 5\nV2 n2 0 pwl(0 0 1e-05 5)\nS1 n1 n3 n2 0 SW1\nR1 n3 0 1000\n.model SW1 sw(vt=2.5 vh=0 ron=1 roff=1e+09)")
        t = [k * 1e-8 for k in range(1001)]

        def program(off):
            def record(reltol):
                ohms = [1.0 if 5e5 * s > 2.5 + off * 5 * reltol else 1e9 for s in t]
                amps = [5 / (r + 1000) for r in ohms]
                return made_up(t, n1=[5.0] * len(t), n2=[5e5 * s for s in t], n3=[1000 * i for i in amps],
                               i_v1=[-i for i in amps], i_v2=[0.0] * len(t))
            return Told(record)

        for off, word in ((0, "holds"), (15, "holds"), (25, "violated"), (-25, "violated")):
            found = check(program(off), deck, "R10")
            self.assertEqual(found.word, word, f"{off} tolerances: {found.what}")

    def test_what_it_says_nothing_of(self):
        # A capacitor's current is no function of one row, and a behavioural source may be anything.
        deck = deck_of("V1 n1 0 1\nR1 n1 n2 1000\nC1 n2 0 1e-09\nB1 n3 0 V = v(n2)*v(n1)\nR2 n3 0 1000")
        t = [0.0, 5e-6, 1e-5]
        found = check(Told(made_up(t, n1=[1.0] * 3, n2=[0.0, 7.0, 3.0], n3=[4.0, 8.0, 0.0], i_v1=[0.0] * 3, i_b1=[0.0] * 3)), deck, "R10")
        # What it does say: the current of B1 is not the one of R2.
        self.assertEqual((found.word, found.what[:19]), ("violated", "currents at node n3"), found.what)


class Kinds(unittest.TestCase):
    """What a finding looks like."""

    def test_the_decks_that_were_found(self):
        for path in sorted((HERE / "found").glob("*.cir")):
            text = path.read_text()
            what = re.search(r"(is violated|add up): (.*)", text)
            if what.group(1) == "is violated":
                self.assertEqual(kinds.kind(parse(text), what.group(2)), path.stem.partition("-")[0], what.group(2))
            else:
                self.assertEqual(path.stem, "ringphase")

    def test_the_words_of_the_newer_relations(self):
        deck = deck_of("B1 n1 0 V = (time > 1e-06 ? 1 : 0)\nR1 n1 n2 1000\nC1 n2 0 1e-12\nL1 n2 n3 1e-06\nR2 n3 0 1000\nC2 n1 0 1e-12\nV2 n4 0 1\nR3 n4 0 1")
        for what, word in (("voltage of b1 row: 25 tolerances at 1.1e-06 s", "late"), ("voltage of v2 row: 25 tolerances at 1.1e-06 s", "law"),
                           ("currents at node n4 balance: 1e+05 tolerances at 1e-06 s", "law"), ("flux of l1 from 0 s to 1e-06 s: 99 tolerances", "coilstop"),
                           ("v(n1) step: 22 tolerances at 1.1e-06 s", "late"), ("v(n2) start: 30 tolerances at 1e-12 s", "icstart"),
                           ("print step times 5: v(n2) tube: 30 tolerances at 1e-06 s, while a jump is crossed", "crossing"),
                           ("the tight runs disagree: v(n2) end: 47 tolerances, in a linear circuit; i(b1) area: 99 tolerances", "held")):
            self.assertEqual(kinds.kind(deck, what), word, what)

    def test_the_newer_elements(self):
        # A diode with a junction capacitance at a source, a transistor, and a switch that a current closes.
        deck = deck_of("V1 n1 0 sin(0 5 2e5 0)\nV2 n2 n1 0\nD1 n2 0 DI1\nV3 n3 0 exp(0 1 1e-6 1e-8 2e-6 1e-8)\nR1 n4 0 100\nQ1 n4 n3 0 QP1\n"
                       "V4 n5 0 3\nR2 n5 n6 1000\nC1 n6 0 1e-10\nW1 n6 n7 V2 CW1\nV5 n7 0 0\n"
                       ".model DI1 D(is=1e-12 n=1 cjo=1e-10 vj=0.7 m=0.5)\n.model QP1 npn(is=1e-15 bf=100)\n"
                       ".model CW1 csw(it=0.001 ih=0 ron=10 roff=1e+08)")
        for name, word in (("i(v1)", "held"), ("i(v3)", "tgate"), ("i(v5)", "floor"), ("v(n3)", "wavestart")):
            self.assertEqual(kinds.kind(deck, f"{name} tube: 50 tolerances at 1e-06 s"), word, name)
        # With uic the first row after time 0 has what is wrong at time 0.
        deck = deck_of("C1 n1 0 1e-12 ic=3\nR1 n1 0 1000")
        self.assertEqual(kinds.kind(deck, "v(n1) step: 50 tolerances at 1e-12 s"), "?")
        deck.uic = True
        self.assertEqual(kinds.kind(deck, "v(n1) step: 50 tolerances at 1e-12 s"), "icstart")

    def test_what_hangs_behind_an_ammeter(self):
        # A diode with an ammeter into a capacitor, behind a source with an edge and behind a sine.
        for wave, word in (("pulse(0 5 1e-7 1e-9 1e-9 1e-6 2e-6)", "pump"), ("sin(0 5 1e6 0)", "bridgeonset")):
            deck = parse(f"* a rectifier\n*! seed=1\nV1 n1 0 {wave}\nD1 n1 n2 DI\nV2 n2 n3 0\nC1 n3 0 1e-9\nR1 n3 0 1e4\n"
                         ".model DI D(is=1e-12)\n.tran 1e-8 1e-5\n")
            for x in ("v1", "v2"):
                self.assertEqual(kinds.kind(deck, f"i({x}) tube: 50 tolerances at 1e-06 s"), word)
            self.assertEqual(kinds.kind(deck, "v(n2) tube: 50 tolerances"), "icstart")
            self.assertEqual(kinds.kind(deck, "v(n2) tube: 50 tolerances at 1e-06 s"), "pump")
            self.assertEqual(kinds.kind(deck, "v(n1) tube: 50 tolerances at 1e-06 s"), "wavestart")
            self.assertEqual(kinds.kind(deck, "no end: within 60 s at reltol 0.01"), "creep")

    def test_the_nodes_between(self):
        # A pump, a coil whose current a diode takes over from a switch, and a current that follows a voltage.
        deck = deck_of("V1 n1 0 pulse(0 5 1e-7 1e-9 1e-9 1e-6 2e-6)\nC1 n1 n2 1e-12\nD1 0 n2 DI1\nR1 n2 0 1e+05\n"
                       "V2 n3 0 1\nL1 n3 n4 1e-06\nS1 n4 0 n1 0 SW1\nD2 n4 n5 DI2\nV3 n5 0 5\nG1 0 n6 n2 0 0.001\nV4 n6 0 0\n"
                       ".model DI1 D(is=1e-12 n=1)\n.model DI2 D(is=1e-12 n=1 cjo=1e-12 vj=0.7 m=0.5)\n.model SW1 sw(vt=2.5 vh=0 ron=1 roff=1e+08)")
        for name, word in (("v(n2)", "pump"), ("v(n4)", "coilstop"), ("i(v3)", "pump"), ("i(v4)", "pump")):
            self.assertEqual(kinds.kind(deck, f"{name} tube: 50 tolerances at 1e-06 s"), word, name)
        self.assertEqual(kinds.kind(deck, "i(v2) tube: 50 tolerances at 1e-06 s"), "?")
        deck.uic = True
        self.assertEqual(kinds.kind(deck, "v(n2) tube: 50 tolerances at 1e-08 s, in the first step"), "icstart")


class Campaign(unittest.TestCase):
    def test_the_list_of_what_the_engine_does(self):
        last, known = fuzz.expected()
        self.assertTrue(set(known) <= set(range(1, last + 1)))
        for what in known.values():
            words = [x.partition(":") for x in what.split()]
            self.assertTrue(what in ("near", "stop") or all(r in relations.RELATIONS and k in kinds.KINDS for r, _, k in words), what)

    def test_a_campaign_against_a_list(self):
        # Six seeds with the real program.  What it makes of them is a matter for seeds/test_seeds.py: here they get the
        # outcomes that a list has, and then two of them others.
        known = {2: "R4:held R8:caploop", 3: "near", 5: "stop", 6: "R1:pump"}
        with tempfile.TemporaryDirectory() as folder:
            self.addCleanup(setattr, fuzz, "EXPECTED", fuzz.EXPECTED)
            fuzz.EXPECTED = Path(folder) / "expected.txt"
            fuzz.EXPECTED.write_text(fuzz.HEAD.format(last=6, made=generate.digest(), rules=fuzz.RULES) + "".join(f"{s:<5} {known[s]}\n" for s in known))
            fuzz.main(["run", "--exe", EXE, "--quiet", "--jobs", "2", "--seeds", "1:6", "--out", folder])
            record = Path(folder) / "seeds.jsonl"
            lines = [json.loads(x) for x in record.read_text().splitlines()]

            def compared(*words):
                record.write_text("".join(json.dumps(x) + "\n" for x in lines))
                said = io.StringIO()
                with contextlib.redirect_stdout(said):
                    return fuzz.main(["compare", folder, *words]), said.getvalue()

            for line in lines:
                what = known.get(line["seed"], "")
                looks = dict(x.split(":") for x in what.split() if ":" in x)
                line.update(findings=list(looks), looks=looks)
                line["relations"] = {r: {**v, "verdict": "holds", "off": 15.0 if what == "near" else 0.0} for r, v in line["relations"].items()}
                line.pop("stop", None)
                if what == "stop":
                    line["stop"] = "it finds no solution"
            code, said = compared()
            self.assertEqual(code, 0, said)
            self.assertIn("6 seeds: 0 worse, 0 better, 6 as expected", said)
            text = fuzz.EXPECTED.read_text()
            self.assertEqual(compared("--write")[0], 0)
            self.assertEqual(fuzz.EXPECTED.read_text(), text)
            lines[0].update(findings=["R2"], looks={"R2": "pump"})
            lines[-1].update(findings=[], looks={})
            code, said = compared()
            self.assertEqual(code, 1, said)
            self.assertIn(f"replay 1 --relation R2 --exe {Path(EXE).resolve()}", said)
            self.assertIn("6 seeds: 1 worse, 1 better, 4 as expected", said)

    def test_a_campaign_goes_on_where_it_was_cut_off(self):
        with tempfile.TemporaryDirectory() as folder:
            whole, cut = Path(folder) / "whole", Path(folder) / "cut"
            words = ["--exe", EXE, "--quiet", "--jobs", "2", "--motifs", "ladder,microstep,clamp"]
            fuzz.main(["run", *words, "--seeds", "1:12", "--out", str(whole)])
            fuzz.main(["run", *words, "--seeds", "1:5", "--out", str(cut)])
            record = cut / "seeds.jsonl"
            record.write_text(record.read_text()[:-40])
            fuzz.main(["run", *words, "--seeds", "1:12", "--out", str(cut)])
            self.assertEqual(record.read_text(), (whole / "seeds.jsonl").read_text())
            self.assertEqual([json.loads(x)["seed"] for x in record.read_text().splitlines()], list(range(1, 13)))
            self.assertEqual(sorted(p.name for p in Path(folder).iterdir()), ["cut", "whole"])
            self.assertFalse((whole / "work").exists())
            self.assertEqual(fuzz.main(["show", str(whole)]), 0)


# A program that never ends, and neither does the one that it starts.  Each leaves
# its process number behind as the name of a file.  With `leaves`, the program
# itself ends at once and what it started goes on, with the program's output open.
SLEEPER = '''#!{python} -B
import os, subprocess, sys, time
second = "second" in sys.argv
if not second:
    subprocess.Popen([sys.executable, "-B", __file__, "second"])
open(os.path.join({numbers!r}, str(os.getpid())), "w").close()
if second or not {leaves}:
    time.sleep(600)
'''


class Ended(unittest.TestCase):
    """What the fuzzer has started does not outlive it."""

    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.folder = Path(self.temporary.name)
        self.numbers = self.folder / "numbers"
        self.numbers.mkdir()
        self.program = self.sleeper("sleeper", False)

    def sleeper(self, name, leaves):
        program = self.folder / name
        program.write_text(SLEEPER.format(python=sys.executable, numbers=str(self.numbers), leaves=leaves))
        program.chmod(0o755)
        return program

    def tearDown(self):
        # Whatever a failed test has left running is its own, and ends here.
        for number in self.running():
            os.kill(number, signal.SIGKILL)
        self.temporary.cleanup()

    def started(self):
        return [int(p.name) for p in self.numbers.iterdir()]

    def running(self):
        found = []
        for number in self.started():
            try:
                os.kill(number, 0)
                found.append(number)
            except ProcessLookupError:
                pass
        return found

    def soon(self, so, seconds=30.0):
        end = time.monotonic() + seconds
        while not so() and time.monotonic() < end:
            time.sleep(0.05)
        return so()

    def test_a_run_over_its_time_is_ended_with_what_it_started(self):
        for program in (self.program, self.sleeper("leaver", True)):
            for p in self.numbers.iterdir():
                p.unlink()
            with self.assertRaises(Halt) as caught:
                Runner(program, self.folder / "work", 3).run(parse(SQUARE))
            self.assertEqual(caught.exception.kind, "no end")
            self.assertEqual(len(self.started()), 2)
            self.assertTrue(self.soon(lambda: not self.running()), f"{program.name}: still running: {self.running()}")

    def fuzz(self, words, ignored=None):
        """Start fuzz.py and wait until the programs of `words` run."""
        for p in self.numbers.iterdir():
            p.unlink()
        # A test that runs with Ctrl-C switched off, or under nohup, would hand that on.
        usual = ((signal.SIGINT, signal.default_int_handler), (signal.SIGHUP, signal.SIG_DFL))
        before = [(sign, signal.signal(sign, how)) for sign, how in usual]
        try:
            fuzz = subprocess.Popen([sys.executable, "-B", str(HERE / "fuzz.py"), *words], stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                    preexec_fn=ignored and (lambda: signal.signal(ignored, signal.SIG_IGN)))
        finally:
            for sign, how in before:
                signal.signal(sign, how)
        self.addCleanup(fuzz.wait)
        self.addCleanup(fuzz.kill)
        runs = 2 if words[0] == "run" else 1
        self.assertTrue(self.soon(lambda: len(self.started()) >= 2 * runs, 60.0), "the programs were not started")
        return fuzz

    def told(self, words, sign):
        """(exit code, what it said) of fuzz.py when it gets the signal."""
        fuzz = self.fuzz(words)
        fuzz.send_signal(sign)
        said = fuzz.communicate(timeout=60)[0].decode()
        self.assertTrue(self.soon(lambda: not self.running()), f"still running after signal {sign}: {self.running()}")
        self.assertNotIn("Traceback", said)
        return fuzz.returncode, said

    def replay(self):
        deck = self.folder / "deck.cir"
        deck.write_text(SQUARE)
        return ["replay", str(deck), "--exe", str(self.program), "--relation", "R0", "--timeout", "600"]

    def test_a_campaign_that_is_told_to_end_leaves_nothing_running(self):
        for sign, code in ((signal.SIGTERM, 143), (signal.SIGINT, 130), (signal.SIGHUP, 143)):
            out = self.folder / f"campaign{sign}"
            words = ["run", "--exe", str(self.program), "--seeds", "1:6", "--jobs", "2", "--timeout", "600", "--quiet", "--out", str(out)]
            self.assertEqual(self.told(words, sign)[0], code)
            self.assertFalse((out / "work").exists())
            self.assertEqual((out / "seeds.jsonl").read_text(), "")

    def test_a_replay_that_is_told_to_end_leaves_nothing_running(self):
        for sign, code in ((signal.SIGTERM, 143), (signal.SIGINT, 130), (signal.SIGHUP, 143)):
            self.assertEqual(self.told(self.replay(), sign), (code, "fuzz.py: interrupted\n" if code == 130 else ""))

    def test_a_signal_that_is_ignored_stays_ignored(self):
        # As under nohup: the hangup is not for this process.
        fuzz = self.fuzz(self.replay(), signal.SIGHUP)
        fuzz.send_signal(signal.SIGHUP)
        time.sleep(1.0)
        self.assertIsNone(fuzz.poll())
        self.assertEqual(len(self.running()), 2)
        fuzz.send_signal(signal.SIGTERM)
        self.assertEqual(fuzz.wait(timeout=60), 143)
        fuzz.stdout.close()
        self.assertTrue(self.soon(lambda: not self.running()), f"still running: {self.running()}")


if __name__ == "__main__":
    if not EXE:
        sys.exit("test_fuzz.py: nothing was tested: SUMAC_FUZZ_EXE must name the program to test")
    unittest.main()
