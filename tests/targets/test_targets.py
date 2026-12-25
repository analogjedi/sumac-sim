#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Tests of the checker of the target circuits.  They run no simulator and need
nothing but Python.

    python3 -B tests/targets/test_targets.py
"""
import contextlib
import io
import json
import math
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import circuits  # noqa: E402
import marks     # noqa: E402
import targets   # noqa: E402

JITTER = ("loop", "1e-3", "jitter")
STEPS = ("loop", "1e-3", "steps")
STANDARD = dict(sim="sumac", lib="comb", corner="tt", temp=27.0, unit=20e-15, leak=None, big=None,
                plant=None, method=None, max_step=None, loose=1.0)


def full(**values):
    """Marks of the full subset for measures of one circuit."""
    return {("full", "loop", "1e-3", name): value for name, value in values.items()}


class Compare(unittest.TestCase):
    def test_the_limit_is_factor_times_mark_plus_floor(self):
        for measure, rule in marks.RULES.items():
            for mark in (0.0, 1.0, 1000.0):
                limit = rule.factor * mark + rule.floor
                self.assertEqual(marks.limit(measure, mark), limit)
                self.assertNotEqual(marks.compare(measure, limit, mark), "worse", measure)
                self.assertEqual(marks.compare(measure, limit + 1e-6 * (limit + 1), mark), "worse", measure)

    def test_accuracy_may_be_three_times_the_mark_and_cost_a_quarter_more(self):
        self.assertEqual({r.factor for m, r in marks.RULES.items() if m not in ("steps", "evaluations")}, {marks.ACCURACY})
        self.assertEqual((marks.ACCURACY, marks.COST), (3.0, 1.25))
        self.assertEqual(marks.compare("steps", 1250, 1000), "holds")
        self.assertEqual(marks.compare("steps", 1251, 1000), "worse")

    def test_below_the_floor_nothing_is_worse_or_better(self):
        for measure, rule in marks.RULES.items():
            self.assertEqual(marks.compare(measure, rule.floor, 0.0), "holds", measure)
            self.assertEqual(marks.compare(measure, 0.0, rule.floor), "holds", measure)

    def test_better_by_the_same_factor_and_floor(self):
        rule = marks.RULES["jitter"]
        mark = 3 * 100.0 + rule.floor
        self.assertEqual(marks.compare("jitter", 100.0, mark), "holds")
        self.assertEqual(marks.compare("jitter", 99.9, mark), "better")
        self.assertEqual(marks.compare("steps", 799, 1000), "better")
        self.assertEqual(marks.compare("steps", 800, 1000), "holds")

    def test_what_is_not_a_number_is_worse(self):
        self.assertEqual(marks.compare("jitter", math.nan, 1.0), "worse")
        self.assertEqual(marks.compare("jitter", math.inf, 1.0), "worse")


class Judge(unittest.TestCase):
    def verdicts(self, taken, held, complete=True, subset="full"):
        return [(verdict, text) for verdict, text, _ in marks.judge(taken, held, subset, complete)]

    def test_holds(self):
        (one,) = self.verdicts({JITTER: 1000.0}, full(jitter=1000.0))
        self.assertEqual(one[0], "PASS")

    def test_worse_names_the_mark_the_value_and_the_limit(self):
        (one,) = self.verdicts({STEPS: 1300}, full(steps=1000))
        self.assertEqual(one, ("FAIL", "full loop 1e-3 steps: 1300, mark 1000, limit 1250: WORSE"))

    def test_better_is_a_note_and_passes(self):
        first, second = self.verdicts({STEPS: 100}, full(steps=1000))
        self.assertEqual((first[0], second[0]), ("PASS", "note"))
        self.assertIn("better than the mark", second[1])
        # One run can be a lucky one: the note does not tell to move the mark.
        self.assertIn("see marks.py before the mark is moved", second[1])

    def test_a_record_names_the_marks_that_it_moves_far(self):
        old = full(jitter=1000.0, steps=1000, moves=500.0)
        self.assertEqual(marks.moved(old, {JITTER: 2000.0, STEPS: 1100, ("loop", "1e-3", "moves"): 400.0}, "full"), [])
        down, up = marks.moved(old, {JITTER: 300.0, STEPS: 1300}, "full")
        self.assertTrue(down.startswith("full loop 1e-3 jitter: the mark goes from 1000 to 300 fs, down by more than"), down)
        self.assertIn("one run can be a lucky one", down)
        self.assertTrue(up.startswith("full loop 1e-3 steps: the mark goes from 1000 to 1300, up by more than"), up)
        # A mark that is new, or of the other subset, has moved nowhere.
        self.assertEqual(marks.moved({}, {JITTER: 300.0}, "full"), [])
        self.assertEqual(marks.moved(old, {JITTER: 300.0}, "quick"), [])

    def test_a_measure_without_a_mark_fails(self):
        for complete in (True, False):
            (one,) = self.verdicts({STEPS: 100}, {}, complete)
            self.assertEqual(one[0], "FAIL")
            self.assertIn("no mark", one[1])

    def test_a_mark_that_no_measure_asked_for_fails_a_complete_run_only(self):
        (one,) = self.verdicts({}, full(steps=1000))
        self.assertEqual(one, ("FAIL", "full loop 1e-3 steps: there is a mark and nothing was measured"))
        self.assertEqual(self.verdicts({}, full(steps=1000), complete=False), [])

    def test_the_subsets_do_not_mix(self):
        held = {("quick", *STEPS): 1.0, ("full", *STEPS): 1000.0}
        self.assertEqual([v for v, _ in self.verdicts({STEPS: 1000}, held)], ["PASS"])
        self.assertEqual([v for v, _ in self.verdicts({STEPS: 1000}, held, subset="quick")], ["FAIL"])


class File(unittest.TestCase):
    HELD = {("full", *JITTER): 1540.1, ("quick", *STEPS): 251982.0, ("full", "converter-A", "1e-4", "spread"): 0.0003125,
            ("quick", "loop", "1e-4", "frequency"): 0.0}

    def test_what_is_written_is_read(self):
        text = marks.write(self.HELD)
        back = marks.read(text)
        self.assertEqual(set(back), set(self.HELD))
        for key, value in self.HELD.items():
            self.assertAlmostEqual(back[key], value, delta=1e-3 * value)
        self.assertEqual(marks.write(back), text)

    def test_sorted_and_with_comments(self):
        lines = marks.write(self.HELD).splitlines()
        held = [line for line in lines if line and not line.startswith("#")]
        self.assertEqual(held, sorted(held))
        self.assertEqual(held[0], "full converter-A 1e-4 spread 0.0003125 LSB")
        self.assertIn("quick loop 1e-3 steps 251982", held)
        self.assertTrue(lines[0].startswith("#"))

    def test_lines_that_are_no_marks_are_refused(self):
        good = "full loop 1e-3 jitter 1540 fs"
        self.assertEqual(marks.read(good), {("full", *JITTER): 1540.0})
        for bad in ("full loop 1e-3 jitter 1540", "full loop 1e-3 jitter 1540 ps", "full loop 1e-3 jitter much fs",
                    "full loop 1e-3 jitter nan fs", "full loop 1e-3 jitter -1 fs", "full loop 0.001 jitter 1540 fs",
                    "half loop 1e-3 jitter 1540 fs", "full loop 1e-3 shake 1540 fs", "full loop 1e-3", good + "\n" + good):
            with self.assertRaises(marks.Bad, msg=bad):
                marks.read(bad)

    def test_a_record_leaves_the_other_subset_alone(self):
        new = marks.update(self.HELD, {STEPS: 5.0}, "quick")
        self.assertEqual(new, {**{k: v for k, v in self.HELD.items() if k[0] == "full"}, ("quick", *STEPS): 5.0})

    def test_one_spelling_for_a_tolerance(self):
        self.assertEqual([marks.tolerance(x) for x in (1e-3, 0.0001, 1e-05, 2.5e-6)], ["1e-3", "1e-4", "1e-5", "2.5e-6"])

    def test_the_file_of_the_repository(self):
        text = marks.FILE.read_text()
        held = marks.read(text)
        self.assertEqual(marks.write(held), text, "marks.txt is not as --record writes it")
        self.assertEqual({k[0] for k in held}, set(marks.SUBSETS))
        self.assertEqual({k[3] for k in held}, set(marks.RULES), "a measure without any mark")


class Applies(unittest.TestCase):
    def test_the_standard_circuit(self):
        self.assertEqual(marks.reasons(STANDARD), [])

    def test_everything_else(self):
        for change in (dict(sim="ngspice"), dict(lib="ng"), dict(corner="ff"), dict(temp=85.0), dict(unit=40e-15),
                       dict(leak=1e9), dict(big="4:1.005"), dict(plant="gmin=1e-9"), dict(method="gear"),
                       dict(max_step=2e-8), dict(loose=10.0)):
            self.assertEqual(len(marks.reasons({**STANDARD, **change})), 1, change)


class Program(unittest.TestCase):
    """main() with circuits that measure what a test says."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.marks = self.folder / "marks.txt"
        self.steps, self.known = 1000, "PASS"

        def converter(report, *_):
            report.say(self.known, "a known answer")

        def loop(report, *_):
            report.measure("loop", 1e-3, steps=self.steps)
        for name, stand_in in (("converter", converter), ("loop", loop)):
            self.addCleanup(setattr, targets, name, getattr(targets, name))
            setattr(targets, name, stand_in)
        self.addCleanup(setattr, targets.simulators, "library", targets.simulators.library)
        targets.simulators.library = lambda lib: None

    def main(self, *options, exe="sumac"):
        said, argv = io.StringIO(), sys.argv
        sys.argv = ["targets.py", "--work", str(self.folder / "work"), "--marks", str(self.marks), *options, exe]
        try:
            with contextlib.redirect_stdout(said):
                status = targets.main()
        finally:
            sys.argv = argv
        return status, said.getvalue()

    def recorded(self):
        status, said = self.main("--record")
        self.assertEqual(status, 0, said)

    def test_a_run_that_holds(self):
        self.recorded()
        status, said = self.main()
        self.assertEqual(status, 0)
        self.assertIn("PASS   known answer a known answer\n", said)
        self.assertIn("PASS   mark         full loop 1e-3 steps: 1000, mark 1000, limit 1250\n", said)
        self.assertTrue(said.endswith("2 of 2 checks pass: 1 of 1 known answers, 1 of 1 marks\n"), said)

    def test_a_form_that_does_not_exist_is_refused(self):
        """Left out in silence, it would be a pass that nobody has earned."""
        for forms in ("B", "a,c", ""):
            with self.assertRaises(SystemExit) as end, contextlib.redirect_stderr(io.StringIO()) as said:
                self.main("--forms", forms)
            self.assertEqual(end.exception.code, 2)
            self.assertIn("none of the forms", said.getvalue())

    def test_a_worse_mark_ends_the_run_with_a_status(self):
        self.recorded()
        self.steps = 1300
        status, said = self.main()
        self.assertEqual(status, 1)
        self.assertIn("FAIL   mark         full loop 1e-3 steps: 1300, mark 1000, limit 1250: WORSE\n", said)
        numbers = json.loads((self.folder / "work/results.json").read_text())
        self.assertEqual([n["verdict"] for n in numbers if n.get("kind") == "mark"], ["FAIL"])

    def test_no_file_and_a_damaged_file_fail(self):
        self.assertEqual(self.main()[0], 1)
        self.marks.write_text("full loop 1e-3 steps many\n")
        self.assertEqual(self.main()[0], 1)

    def test_a_file_that_is_empty_no_text_or_says_a_mark_twice_fails_with_a_line(self):
        self.recorded()
        good = self.marks.read_bytes()
        for damaged, words in ((b"", "there is no mark for it"), (b"\xff\xfe" + good, "the marks cannot be read"),
                               (good + b"full loop 1e-3 steps 1000\n", "a second mark for full loop 1e-3 steps")):
            self.marks.write_bytes(damaged)
            status, said = self.main()
            self.assertEqual(status, 1, damaged)
            self.assertIn(words, said)
            self.assertIn("FAIL   mark ", said)

    def test_no_record_over_a_file_that_cannot_be_read(self):
        for damaged in (b"full loop 1e-3 steps many\n", b"\xff\xfe"):
            self.marks.write_bytes(damaged)
            status, said = self.main("--record")
            self.assertEqual(status, 1, damaged)
            self.assertIn("nothing recorded: the marks that are there cannot be read", said)
            self.assertEqual(self.marks.read_bytes(), damaged)

    def test_a_record_that_cannot_be_written_fails_with_a_line(self):
        self.marks = self.folder / "no such folder" / "marks.txt"
        status, said = self.main("--record")
        self.assertEqual(status, 1)
        self.assertIn("FAIL   mark         nothing recorded: ", said)
        self.assertTrue(said.endswith("1 of 2 checks pass: 1 of 1 known answers, 0 of 1 marks\n"), said)

    def test_a_record_says_which_marks_it_moved_far(self):
        self.recorded()
        self.steps = 1100
        status, said = self.main("--record")
        self.assertEqual((status, said.count("the mark goes from")), (0, 0), said)
        self.steps = 700
        status, said = self.main("--record")
        self.assertEqual(status, 0)
        self.assertIn("note   full loop 1e-3 steps: the mark goes from 1100 to 700, down by more than the factor", said)
        self.assertIn("full loop 1e-3 steps 700\n", self.marks.read_text())

    def test_a_run_never_records_unless_told(self):
        self.recorded()
        before = self.marks.read_text()
        for steps in (100, 5000):
            self.steps = steps
            self.main()
            self.assertEqual(self.marks.read_text(), before)

    def test_no_record_after_a_wrong_known_answer(self):
        for known in ("FAIL", "HONEST"):
            self.known = known
            status, said = self.main("--record")
            self.assertEqual(status, 1)
            self.assertIn("nothing recorded: a known answer", said)
            self.assertFalse(self.marks.exists())

    def test_no_record_of_a_part_or_of_a_planted_fault(self):
        for options in (["--only", "loop"], ["--reltol", "1e-3"], ["--forms", "a"], ["--plant", "gmin=1e-9"], ["--temp", "85"],
                        ["--loose", "10", "--judge-marks"]):
            status, said = self.main("--record", *options)
            self.assertEqual(status, 1, options)
            self.assertFalse(self.marks.exists(), options)

    def test_no_record_that_would_drop_a_mark(self):
        self.recorded()
        before = self.marks.read_text() + "full loop 1e-3 jitter 1 fs\n"
        self.marks.write_text(before)
        status, said = self.main("--record")
        self.assertEqual(status, 1)
        self.assertIn("1 marks were not measured, the first is full loop 1e-3 jitter", said)
        self.assertEqual(self.marks.read_text(), before)

    def test_a_variant_is_judged_by_the_known_answers_alone_and_says_so(self):
        self.recorded()
        self.steps = 5000
        for options in (["--method", "gear"], ["--temp", "85"], ["--loose", "10"]):
            status, said = self.main(*options)
            self.assertEqual(status, 0, said)
            self.assertIn("note   marks not applied", said)
            self.assertIn("0 of 0 marks", said)
        status, said = self.main(exe="ngspice")
        self.assertEqual(status, 0, said)
        self.assertIn("ngspice is not this repository's engine", said)

    def test_judge_marks_all_the_same(self):
        self.recorded()
        self.steps = 5000
        self.assertEqual(self.main("--method", "gear", "--judge-marks")[0], 1)

    def test_no_marks(self):
        self.recorded()
        self.steps = 5000
        status, said = self.main("--no-marks")
        self.assertEqual(status, 0)
        self.assertIn("note   marks not applied: --no-marks", said)


class Circuits(unittest.TestCase):
    def test_every_bit_is_up_in_some_levels_and_down_in_others(self):
        for levels in (targets.LEVELS, targets.QUICK_LEVELS):
            for bit in range(circuits.BITS):
                self.assertEqual({k >> bit & 1 for k in levels}, {0, 1}, (levels, bit))

    def test_a_planted_option_stands_before_the_analysis_and_nowhere_else(self):
        simulator = object.__new__(targets.Simulator)
        simulator.options = "gmin=1e-9 method=gear"
        for text in (circuits.sar(0.5), circuits.pll(1e-6), circuits.oscillator(0.85, 1e-6)):
            planted = simulator.deck("x", text, ["out"]).text()
            self.assertEqual(planted.replace(".options gmin=1e-9 method=gear\n", "", 1), text)
            self.assertIn(".options gmin=1e-9 method=gear\n.tran", planted)

    def test_a_pattern_of_codes(self):
        text = circuits.patterned((128, 127) * 4)
        self.assertIn("Vd7 d7 0 pwl(0 0 4.5e-08 0.0 4.52e-08 1.8 8e-08 1.8 ", text)
        self.assertIn("Vd0 d0 0 pwl(0 0 8e-08 0.0 ", text)
        self.assertIn("Vd0 d0 0 0\n", circuits.patterned((128,) * 8))


class Bounds(unittest.TestCase):
    def test_a_code_that_stays_moves_only_the_comparators_charge(self):
        relative, absolute = targets.allowance((128,) * 8, 0, 7, False, targets.UNIT)
        self.assertAlmostEqual(relative, 14 * targets.KICK / targets.CTOP)
        self.assertAlmostEqual(absolute, 1e-12 * 140e-9 / targets.CTOP)

    def test_a_code_that_changes_moves_the_charge_of_its_largest_capacitor(self):
        relative, _ = targets.allowance((192, 64) * 4, 0, 1, False, targets.UNIT)
        # Bit 7 goes from the reference to ground and takes the top plate half the reference with it.
        self.assertAlmostEqual(relative, (128 * 20e-15 * 0.9 + 2 * targets.KICK) / targets.CTOP)

    def test_the_slope_at_the_last_point_of_a_parabola(self):
        def f(v):
            return 80e6 + 170e6 * (v - 0.85) - 50e6 * (v - 0.85) ** 2
        for last in (0.80, 0.8483, 0.93):
            v = [0.84, 0.86, 0.87, last]
            self.assertAlmostEqual(targets.slope_at_last(v, [f(x) for x in v]) / 1e6, 170 - 100 * (last - 0.85), places=6)
        self.assertAlmostEqual(targets.slope_at_last([0.84, 0.86], [f(0.84), f(0.86)]) / 1e6, 170, places=6)


class Leaks(unittest.TestCase):
    """How far a level moves, with leaks that are known."""

    def at_rest(self, ground=0.0, reference=0.0, sampled=0.0, current=0.0, unit=targets.UNIT):
        rest = object.__new__(targets.AtRest)
        rest.axis, rest.unit = [0.0, 1.8], unit
        rest.data = {"xl.b": [ground] * 2, "xh.b": [1.8 + reference] * 2, "xs.b": [sampled, 1.8 + sampled],
                     "i(vtop)": [-current] * 2}
        return rest

    def test_plates_off_their_rails(self):
        one = circuits.LSB
        self.assertAlmostEqual(self.at_rest(ground=one).level(64, -0.12), 192 / 256)
        self.assertAlmostEqual(self.at_rest(reference=-one).level(64, -0.12), -64 / 256)
        self.assertAlmostEqual(self.at_rest(sampled=one).level(64, -0.12), -1)

    def test_a_leak_out_of_the_top_plate(self):
        # Bit 7 is decided 9.5 ns into the first trial, bit 0 in the eighth.
        for k, seconds in ((128, 19.5e-9), (64, 39.5e-9), (53, 159.5e-9)):
            self.assertAlmostEqual(self.at_rest(current=1e-9).level(k, -0.12) * circuits.LSB, -1e-9 * seconds / (256 * 20e-15))

    def test_a_leak_moves_units_of_another_size_by_as_much_less(self):
        # --unit 40e-15: twice the capacitance holds the same charge at half the voltage.
        twice = self.at_rest(current=1e-9, unit=2 * targets.UNIT).level(53, -0.12)
        self.assertAlmostEqual(twice * circuits.LSB, -1e-9 * 159.5e-9 / (256 * 40e-15))
        self.assertAlmostEqual(self.at_rest(ground=circuits.LSB, unit=2 * targets.UNIT).level(64, -0.12), 192 / 256)

    def test_the_sweep_is_read_for_the_units_of_the_variant(self):
        sweep = types.SimpleNamespace(axis=[0.0, 1.8], data={})
        simulator = types.SimpleNamespace(at_rest=lambda deck, saves: sweep)
        self.assertEqual(targets.AtRest(simulator, "tt", 40e-15).unit, 40e-15)

    def test_the_converter_asks_for_the_sweep_of_its_own_corner_and_units(self):
        class Asked(Exception):
            pass

        def at_rest(simulator, corner, unit):
            raise Asked(corner, unit)
        hot = types.SimpleNamespace(sim="sumac", temp=125.0, jobs=1)
        variant = dict(unit=40e-15, leak=None, corner="ff")
        with mock.patch.object(targets, "AtRest", at_rest), self.assertRaises(Asked) as caught:
            targets.converter(targets.Report(), hot, variant, [1e-3], True, ["a"], False)
        self.assertEqual(caught.exception.args, ("ff", 40e-15))

    def test_the_standard_circuit_takes_nothing_from_the_simulator(self):
        self.assertEqual(targets.NoLeaks().level(128, -0.12), 0.0)
        self.assertEqual(targets.NoLeaks().leak(0.9), 0.9e-12)


class Plate(unittest.TestCase):
    """The returns of the top plate, with readings that a test gives."""

    def check(self, minor, reltol=1e-3):
        tops = {"held": [0.9] * 8, "minor": minor, "major": [0.45, 1.35] * 4}

        def run(name, deck, saves, reltol):
            times = [circuits.FIRST + k * circuits.SLOT + targets.READ_AT for k in range(circuits.BITS)]
            return types.SimpleNamespace(axis=times, data={"top": tops[name.split("-")[1]]},
                                         stats={"analysis_s": 0.0, "accepted": 1, "evaluations": 1})
        report, dry = targets.Report(), types.SimpleNamespace(leak=lambda volts: 0.0)
        said = io.StringIO()
        with contextlib.redirect_stdout(said):
            targets.check_plate(report, types.SimpleNamespace(jobs=1, run=run), dict(unit=targets.UNIT, leak=None, corner="tt"),
                                reltol, dry, False)
        line = [text for text in said.getvalue().splitlines() if "codes 128 and 127" in text]
        return report, line[0]

    def test_each_return_has_a_limit_of_its_own(self):
        # At 1e-3 the code 128 may come back 3.58 mV off after two trials and 7.1 mV off after six.
        report, line = self.check([0.9, 0.893, 0.904, 0.893, 0.9, 0.893, 0.9, 0.893])
        self.assertTrue(line.startswith("FAIL "), line)
        report, line = self.check([0.9, 0.893, 0.9, 0.893, 0.9, 0.893, 0.904, 0.893])
        self.assertTrue(line.startswith("PASS "), line)
        # 3.4 mV after two trials is the nearest to its limit; 5 mV after six is more than that limit and within its own.
        report, line = self.check([0.9, 0.893, 0.9034, 0.893, 0.9, 0.893, 0.905, 0.893])
        self.assertTrue(line.startswith("PASS "), line)

    def test_the_largest_return_is_told_and_marked(self):
        # 3 mV after six trials is the largest; 2.5 mV after two is nearer to its limit.
        report, line = self.check([0.9, 0.893, 0.9025, 0.893, 0.9, 0.893, 0.903, 0.893])
        self.assertIn("returns within 3000.0000 uV, nearest to its limit the one of 2500.0000 uV (limit 3.58 mV,", line)
        self.assertAlmostEqual(report.taken["converter-plate", "1e-3", "return"], 3e6, places=3)
        self.assertTrue(line.startswith("PASS "), line)
        # Where the largest is the nearest, too, the line says one number.
        report, line = self.check([0.9, 0.893, 0.9025, 0.893, 0.9, 0.893, 0.9, 0.893])
        self.assertIn("returns within 2500.0000 uV (limit 3.58 mV,", line)
        self.assertAlmostEqual(report.taken["converter-plate", "1e-3", "return"], 2.5e6, places=3)


class Search(unittest.TestCase):
    class Form:
        points = 7

        def __init__(self, wrong):
            self.wrong = wrong      # inputs in LSB that are decided the other way

        def convert(self, inputs, reltol):
            # One level, at 63.882 LSB.
            codes = [64 if x > 63.882 else 63 for x in inputs]
            return [127 - c if any(abs(x - w) < 1e-4 for w in self.wrong) else c for x, c in zip(inputs, codes)], []

    def test_decisions_in_order(self):
        levels, _, disorder = targets.find_levels(self.Form([]), [64], 1e-3)
        self.assertAlmostEqual(levels[64], -0.118, delta=marks.WIDTH)
        self.assertEqual(disorder, {})

    def test_decisions_that_contradict_each_other_are_told(self):
        # Between -0.14 and -0.10 the inputs of a round are 0.005 apart: -0.13 is decided as above
        # the level, and -0.12, which is higher, rightly as below it.
        levels, _, disorder = targets.find_levels(self.Form([63.87]), [64], 1e-3)
        self.assertAlmostEqual(disorder[64], 0.01, places=6)


if __name__ == "__main__":
    unittest.main()
