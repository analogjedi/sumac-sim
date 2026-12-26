# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Tests of the judge itself.  They need neither a simulator nor the PDK.

    python3 -m unittest discover -s tests/referee
"""
import contextlib
import gzip
import io
import json
import math
import random
import re
import stat
import sys
import tempfile
import unittest
from array import array
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import cases  # noqa: E402
import measure as m  # noqa: E402
import rawfile  # noqa: E402
import referee  # noqa: E402
import simulators as sim  # noqa: E402

# Stands in for the sumac command: an RC charging curve on the agreed command
# line.  `--temp` carries no meaning here, so it is used to inject a fault:
# 27 is right, anything else delays the edge by that many picoseconds.
FAKE_SUMAC = """#!{python}
import json, math, sys
sys.path.insert(0, {here!r})
import rawfile
from array import array
a = sys.argv
assert a[1] == "run"
out, stats = a[a.index("--raw") + 1], a[a.index("--stats") + 1]
late = {late}
t = array("d", [i * 1e-11 for i in range(501)])
v = array("d", [1 - math.exp(-max(0.0, x - late) / 1e-9) for x in t])
rawfile.write(out, "Transient Analysis", ["time", "v(out)"], [t, v])
json.dump({{"load_s": 0.001, "elaborate_s": 0.001, "unknowns": 2,
           "analyses": [{{"type": "tran", "seconds": 0.002, "accepted": 500}}]}}, open(stats, "w"))
"""


def rc_delay(r, t, d):
    return {"delay_s": (r.first_crossing(t, d["out"], 0.5, True, 0.0, "out"), None)}


class RawFiles(unittest.TestCase):
    def roundtrip(self, binary, cplx):
        with tempfile.TemporaryDirectory() as tmp:
            x = array("d", [0.0, 1.0, 2.5])
            y = [1 + 2j, -3j, 4.5 + 0j] if cplx else array("d", [1.0, -2.0, 3e-15])
            path = Path(tmp) / "a.raw"
            rawfile.write(path, "AC Analysis" if cplx else "Transient Analysis",
                          ["time", "v(Out)"], [x, y], binary=binary)
            p = rawfile.read(path)[0]
            self.assertEqual(list(p.axis), list(x))
            self.assertEqual(list(p.data["out"]), list(y))

    def test_binary_and_ascii_real_and_complex(self):
        for binary in (True, False):
            for cplx in (True, False):
                self.roundtrip(binary, cplx)

    def test_names_agree_between_simulators(self):
        for a, b in [("v(out)", "OUT"), ("i(vdd)", "VDD#branch"), ("vdd#branch", "I(VDD)"),
                     ("v(x1.tail)", "V(X1:TAIL)")]:
            self.assertEqual(rawfile.normalise(a), rawfile.normalise(b))

    def test_operating_point_without_an_axis(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "a.raw"
            rawfile.write(path, "Operating Point", ["v(a)", "v(b)"], [array("d", [1.0]), array("d", [2.0])])
            p = rawfile.read(path)[0]
            self.assertEqual((list(p.data["a"]), list(p.data["b"])), ([1.0], [2.0]))

    def test_truncated_file_is_an_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "a.raw"
            rawfile.write(path, "Transient Analysis", ["time", "v(a)"], [array("d", [0, 1]), array("d", [2, 3])])
            path.write_bytes(path.read_bytes()[:-8])
            with self.assertRaises(ValueError):
                rawfile.read(path)


class Measurements(unittest.TestCase):
    def test_thinning_keeps_its_bound(self):
        random.seed(1)
        for _ in range(20):
            x, y = [0.0], [0.0]
            for _ in range(2000):
                x.append(x[-1] + random.uniform(1e-3, 1.0))
                y.append(y[-1] + random.uniform(-1, 1) * random.choice((0.01, 1.0)))
            eps = random.uniform(0.05, 3.0)
            keep = m.thin(x, y, eps)
            kx, ky = [x[i] for i in keep], [y[i] for i in keep]
            worst = max(abs(m.value_at(kx, ky, t) - v) for t, v in zip(x, y))
            self.assertLessEqual(worst, eps * (1 + 1e-9))
            self.assertLess(len(keep), len(x))

    def test_thinning_keeps_both_sides_of_a_jump(self):
        x, y = [0, 1, 1, 2], [0, 0, 1, 1]
        keep = m.thin(x, y, 1e-3)
        self.assertEqual([x[i] for i in keep].count(1), 2)

    def test_cubic_reading_between_samples(self):
        x = [0.0, 0.7, 1.1, 2.0, 2.4, 3.5]
        y = [v ** 3 - 4 * v for v in x]
        for t in (0.3, 0.9, 1.5, 2.2, 3.0):
            self.assertAlmostEqual(m.smooth_at(x, y, t), t ** 3 - 4 * t, 12)
        r = m.Reading()
        self.assertAlmostEqual(r.crossings(x, y, 0.0, True, 0.5)[0], 2.0, 12)
        at = r.crossings(x, y, 1.0, True, 0.5)[0]
        self.assertAlmostEqual(at ** 3 - 4 * at, 1.0, 12)
        # The minimum of this cubic, at 2/sqrt(3), lies between two samples.
        self.assertAlmostEqual(r.peak(x, [-v for v in y], 0.0, 2.0), 16 / (3 * math.sqrt(3)), 3)

    def test_straight_reading_between_samples(self):
        r = m.Reading(cubic=False)
        self.assertAlmostEqual(r.crossings([0, 1, 2], [0, 4, 0], 1.0)[0], 0.25, 12)
        self.assertEqual(r.peak([0, 1, 2], [0, 4, 0], 0, 2), 4)

    def test_reading_beside_a_jump_takes_samples_from_one_side(self):
        # As a run writes them down: the second row of a jump one rounding of the time later.
        corner = 1e-6
        before = [corner * k / 20 for k in range(21)]
        after = [corner * (1 + 2 ** -52)] + [corner * (1 + k / 20) for k in range(1, 21)]
        x = before + after
        y = [math.sin(2e6 * t) for t in before] + [3 + math.cos(2e6 * t) for t in after]
        for k in range(1, 400):
            t = corner * k / 200
            if abs(t - corner) > 1e-3 * corner:
                truth = math.sin(2e6 * t) if t < corner else 3 + math.cos(2e6 * t)
                self.assertAlmostEqual(m.smooth_at(x, y, t), truth, delta=1e-5)

    def test_reading_does_not_smooth_over_a_jump(self):
        x, y = [0, 1, 1, 2], [0, 0, 1, 1]
        self.assertEqual(m.smooth_at(x, y, 0.9), 0)
        self.assertEqual(m.smooth_at(x, y, 1.5), 1)

    def test_mean_of_a_trapezoidal_capacitor_current_is_its_charge(self):
        # Coarse steps of a trapezoidal integration: i = 2 C dv/h - i before.
        t = [0, 0.3, 0.5, 1.1, 1.6, 2.0]
        v = [math.sin(3 * a) for a in t]
        i = [3.0]
        for k in range(1, len(t)):
            i.append(2 * (v[k] - v[k - 1]) / (t[k] - t[k - 1]) - i[-1])
        self.assertAlmostEqual(m.Reading().mean(t, i, 0, 2.0) * 2.0, v[-1] - v[0], 12)

    def test_deviation_is_taken_at_the_tested_points(self):
        rx = [i / 1000 for i in range(1001)]
        ry = [t * t for t in rx]
        # Three exact samples of the curve: no error, although straight lines
        # between them would be far off.
        self.assertLess(max(m.deviation([0, 0.5, 1], [0, 0.25, 1], rx, ry)), 1e-6)
        top, rms = m.deviation([0, 0.5, 1], [0, 0.35, 1], rx, ry)
        self.assertAlmostEqual(top, 0.1, 6)
        self.assertTrue(0 < rms < top)

    def test_crossings_of_a_sine(self):
        t = [i * 1e-3 for i in range(10001)]
        y = [math.sin(2 * math.pi * 3.0 * v) for v in t]
        for r in (m.Reading(cubic=True), m.Reading(cubic=False)):
            rises, falls = r.crossings(t, y, 0.5, True, 0.1), r.crossings(t, y, 0.5, False, 0.1)
            self.assertEqual((len(rises), len(falls)), (29, 30))
            self.assertAlmostEqual(rises[-1] - rises[0], 28 / 3.0, 5)
            self.assertAlmostEqual(falls[0], (math.pi - math.asin(0.5)) / (2 * math.pi * 3.0), 5)
            with self.assertRaises(ValueError):
                r.first_crossing(t, y, 1.5, True, 0.0, "y")

    def test_loop_quantities_of_a_two_pole_amplifier(self):
        dc, p1, p2 = 1000.0, 1e3, 1e6
        f = [10 ** (k / 100) for k in range(0, 901)]
        h = [dc / ((1 + 1j * v / p1) * (1 + 1j * v / p2)) for v in f]
        gain, ugf, margin = m.loop_quantities(f, h)
        self.assertAlmostEqual(gain, 60.0, 2)
        want = 180 - math.degrees(math.atan(ugf / p1) + math.atan(ugf / p2))
        self.assertAlmostEqual(margin, want, 2)
        self.assertAlmostEqual(abs(dc / ((1 + 1j * ugf / p1) * (1 + 1j * ugf / p2))), 1.0, 3)


class Decks(unittest.TestCase):
    def test_every_case_builds_and_has_one_analysis(self):
        for case in cases.CASES:
            text, kind, line = sim.deck(case, sim.Settings("ngspice", "ng"))
            self.assertIn(kind, ("op", "dc", "ac", "tran"), case.name)
            self.assertEqual(sum(l.strip().lower() == ".end" for l in text.splitlines()), 1)
            self.assertNotIn(".include \"opamp", text)
            self.assertIn("sky130.lib.spice\" tt", text)

    def test_largest_step_is_added_only_on_request(self):
        case = cases.get("buck")
        for who, lib in (("ngspice", "ng"), ("xyce", "comb"), ("sumac", "ng")):
            if lib == "comb" and not sim.XYCE.exists():
                continue                  # the combined library needs the PDK
            usual = sim.deck(case, sim.Settings(who, lib))[2].split()
            tight = sim.deck(case, sim.Settings(who, lib, max_step=5e-11))[2].split()
            self.assertEqual(len(usual), 3, "the netlists leave the largest step to the simulator")
            self.assertEqual(tight, usual + ["0", "5e-11"])

    def test_every_transistor_has_source_and_drain_geometry(self):
        for case in cases.CASES:
            lines, _, _ = sim.body(case, "ng")
            text = "\n".join(lines).replace("\n+", "").lower()
            fets = [l for l in text.splitlines() if l.startswith("x") and re.search("_pr__[np]fet_", l)]
            self.assertTrue(fets, case.name)
            for name in ("ad", "as", "pd", "ps"):
                self.assertTrue(all(f" {name}=" in l for l in fets), f"{case.name}: {name}")

    def test_fingerprint_follows_the_circuit_but_not_its_comments(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "a.cir"
            case = cases.Case("a", [], netlist=str(path))
            prints = []
            for text in ("* one\nR1 a 0 1k\n.op\n.end\n", "* two\nR1 a 0 1k\n.op\n.end\n", "R1 a 0 2k\n.op\n.end\n"):
                path.write_text(text)
                prints.append(sim.fingerprint(case, "ng"))
            self.assertEqual(prints[0], prints[1])
            self.assertNotEqual(prints[0], prints[2])
            case.probes.append(cases.Probe("a"))
            self.assertNotEqual(prints[2], sim.fingerprint(case, "ng"))

    def test_xyce_cannot_be_given_the_ngspice_library(self):
        with self.assertRaises(sim.SimError):
            sim.deck(cases.get("opamp_op"), sim.Settings("xyce", "ng"))

    def test_thread_counts_are_neither_mixed_nor_ignored(self):
        paths = {str(referee.result_path("buck", sim.Settings(who, "comb", threads=n)))
                 for who in ("ngspice", "sumac") for n in (1, 4)}
        self.assertEqual(len(paths), 4)
        if sim.XYCE.exists():
            with tempfile.TemporaryDirectory() as tmp, self.assertRaisesRegex(sim.SimError, "serial"):
                sim.run(cases.get("opamp_op"), sim.Settings("xyce", "comb", threads=4), tmp)

    def test_numbers(self):
        for text, value in [("1meg", 1e6), ("2.5m", 2.5e-3), ("10pF", 1e-11), ("-40", -40), ("1e-9", 1e-9)]:
            self.assertAlmostEqual(sim.number(text), value, delta=abs(value) * 1e-12)

    def test_adder_generator_sizes(self):
        for name, n in (("adder_100", 100), ("adder_1000", 1000), ("adder_1000_rc", 1000), ("adder_10000", 10000)):
            text = cases.get(name).text()
            cell = sum(l.startswith("X") for l in text.split(".ends")[0].splitlines())
            used = sum(l.startswith("Xf") for l in text.splitlines())
            self.assertEqual(cell, 28)
            self.assertLess(abs(cell * used - n), 0.15 * n)


class Outputs(unittest.TestCase):
    def test_unfinished_runs_are_refused(self):
        for line, kind, axis in [(".tran 1n 10n", "tran", [0, 5e-9]), (".dc temp -40 125 5", "dc", [-40.0]),
                                 (".ac dec 10 1 1g", "ac", [1.0, 10.0]), (".op", "op", [0, 0])]:
            with self.assertRaises(sim.SimError):
                sim.check_complete(line, kind, axis)

    def test_ngspice_statistics(self):
        # The expansion time contains the parsing time, and the counters run on
        # from one analysis of a process to the next.
        block = """result {0}
Netlist loading time = 4.5
Subckt and Param expansion time = 0.25
Netlist parsing time = 0.25
Total iterations = {1}
Circuit Equations = 5
Accepted timepoints = {2}
Rejected timepoints = 1
Total analysis time (seconds) = {3}
"""
        first, second = sim.ngspice_stats("Note: x\n" + block.format(0, 12, 4, 0.125) + block.format(1, 20, 7, 0.5))
        self.assertEqual((first["load_s"], first["analysis_s"], first["iterations"], first["rejected"]), (4.75, 0.125, 12, 1))
        self.assertEqual((second["load_s"], second["analysis_s"], second["iterations"], second["rejected"], second["accepted"]),
                         (4.75, 0.375, 8, 0, 3))

    def test_ngspice_giving_up_is_noticed_although_it_exits_with_0(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "out0.raw"
            out.write_text("half a waveform")
            case = cases.get("buck")
            s = sim.Settings("ngspice")
            sim._refuse_failure(case, s, 0, True, "all is well", out)
            with self.assertRaises(sim.SimError) as e:
                sim._refuse_failure(case, s, 0, True, "x\ndoAnalyses: TRAN:  Timestep too small; time = 1e-9\n", out)
            self.assertIn("Timestep too small", str(e.exception))

    def test_xyce_times_past_a_minute(self):
        log = """
  Analysis                                    1     2:57.103 (99.72%)     1:03:48.5 (99.77%)
  Netlist Import                              1        0.492 ( 0.28%)        0.513 ( 0.22%)
"""
        self.assertAlmostEqual(sim.xyce_stats(log)["analysis_s"], 3828.5)

    def test_xyce_statistics(self):
        log = """
Xyce                                         1        0.002 (100.0%)        0.900 (100.0%)
  Analysis                                   1        0.001 (43.79%)        0.500 (39.93%)
      Nonlinear Solve                       66        0.000 (24.49%)        0.001 (19.19%)
        Jacobian                            66        0.000 ( 1.80%)        0.000 ( 1.46%)
      Successful Step                       61        0.000 ( 4.31%)        0.000 ( 2.74%)
      Failed Steps                           4        0.000 ( 0.05%)        0.000 ( 0.05%)
  Netlist Import                             1        0.000 (16.74%)        0.200 (14.86%)
  Late Initialization                        1        0.000 ( 8.78%)        0.050 ( 7.35%)
"""
        s = sim.xyce_stats(log)
        self.assertEqual((s["analysis_s"], s["accepted"], s["rejected"], s["iterations"]), (0.5, 61, 4, 66))
        self.assertAlmostEqual(s["load_s"], 0.25)


class Judgement(unittest.TestCase):
    """The comparison, on waveforms whose error is known: ten pulses of 1.8 V,
    1 ns apart, with 50 ps edges."""

    EDGE, PERIOD, STOP = 50e-12, 1e-9, 10e-9

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        path = Path(tmp.name) / "a.cir"
        path.write_text("R1 out 0 1\n.tran 10p 10n\n.end\n")
        self.case = cases.Case("a", [cases.Probe("out")], netlist=str(path), period=self.PERIOD)
        t = self.grid(20000)
        self.ref = referee.as_reference(self.case, sim.Result(t, {"out": [self.pulse(v) for v in t]}, {}))

    def grid(self, n):
        return [self.STOP * k / n for k in range(n + 1)]

    def pulse(self, t, late=0.0, gain=1.0, missing=None):
        k = math.floor((t - 0.2e-9 - late) / self.PERIOD)
        u = t - 0.2e-9 - late - k * self.PERIOD
        if k < 0 or k == missing:
            return 0.0
        half = self.PERIOD / 2
        up = u / self.EDGE if u < self.EDGE else 1.0 if u < half else max(0.0, 1 - (u - half) / self.EDGE)
        return 1.8 * gain * up

    def judge(self, t, y):
        return referee.compare(self.case, sim.Result(t, {"out": y}, {}), self.ref)["items"]

    def test_the_right_answer(self):
        t = self.grid(1000)
        self.assertLess(max(self.judge(t, [self.pulse(v) for v in t]).values()), 1e-9)

    def test_late_edges_count_in_periods(self):
        t = self.grid(10000)
        for late in (2e-12, 10e-12, 25e-12):
            e = self.judge(t, [self.pulse(v, late=late) for v in t])
            # A steep edge moved by a hundredth of a period is a hundredth away.
            self.assertAlmostEqual(e["shape out"] / (late / self.PERIOD), 20 / 21, 1)
            # The rms sees each of 20 edges off by late/EDGE for EDGE seconds.
            self.assertAlmostEqual(e["wave out"] / (late / self.EDGE * math.sqrt(20 * self.EDGE / self.STOP)), 1.0, 0)

    def test_wrong_level(self):
        t = self.grid(1000)
        self.assertAlmostEqual(self.judge(t, [self.pulse(v, gain=1.01) for v in t])["shape out"], 0.01, 4)

    def test_missing_pulse(self):
        t = self.grid(1000)
        e = self.judge(t, [self.pulse(v, missing=5) for v in t])
        self.assertGreater(min(e.values()), 0.2)

    def test_pulses_that_were_stepped_over(self):
        # Every point of such a run is right; what is wrong is what it lacks.
        t = [v for v in self.grid(1000) if not 5.2e-9 < v < 5.76e-9]
        e = self.judge(t, [self.pulse(v) for v in t])
        self.assertLess(e["wave out"], 1e-9)
        self.assertGreater(e["shape out"], 0.5)
        t = [v for v in self.grid(1000) if self.pulse(v) == 0]
        self.assertGreater(self.judge(t, [0.0] * len(t))["shape out"], 0.9)

    def test_spike(self):
        t = self.grid(1000)
        y = [self.pulse(v) for v in t]
        y[545] += 0.18                      # one point, a tenth of the swing
        e = self.judge(t, y)
        self.assertLess(e["wave out"], 5e-3)
        self.assertAlmostEqual(e["shape out"], 0.1, 6)

    def test_long_accurate_steps_are_not_an_error(self):
        wave = lambda v: 0.9 + 0.9 * math.sin(2 * math.pi * 1e9 * v)
        fine, coarse = self.grid(20000), self.grid(200)
        ref = referee.as_reference(self.case, sim.Result(fine, {"out": [wave(v) for v in fine]}, {}))
        e = referee.compare(self.case, sim.Result(coarse, {"out": [wave(v) for v in coarse]}, {}), ref)
        self.assertLess(e["error"], 3e-4)

    def test_oscillator_is_judged_by_shape_and_frequency_apart(self):
        def measures(r, t, d):
            rises = r.crossings(t, d["out"], 0.9, True, 1e-9)
            return {"frequency": ((len(rises) - 1) / (rises[-1] - rises[0]), None)}
        case = cases.Case("o", [cases.Probe("out", view=("one_cycle", 0.9, 5e-9))],
                          netlist=self.case.netlist, measures=measures, period=1.0)

        def run(f, n):
            t = self.grid(n)
            return sim.Result(t, {"out": [0.9 + 0.9 * math.tanh(3 * math.sin(2 * math.pi * f * v)) for v in t]}, {})
        ref = referee.as_reference(case, run(1e9, 40000))
        for error in (0.0, 1e-3, 1e-2):
            e = referee.compare(case, run(1e9 * (1 + error), 1000), ref)["items"]
            self.assertAlmostEqual(e["frequency"], error, 5)
            self.assertLess(max(e["wave out"], e["shape out"]), 1e-3)
        case = cases.get("ring31")
        still = sim.Result([0, 2e-8], {"n1": [1.8, 1.8], "i(vdd)": [0.0, 0.0]}, {})
        ref = {"kind": "tran", "probes": {"n1": ref["probes"]["out"]}, "measures": {"frequency_hz": [7e8, None]}}
        e = referee.compare(case, still, ref)
        self.assertEqual((e["items"], e["error"]), ({"wave n1": 1.0, "frequency_hz": 1.0}, 1.0))
        self.assertIn("does not oscillate", e["problem"])


class Verdict(unittest.TestCase):
    """`check` against a stored reference, with a stand-in for sumac."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        root = Path(self.tmp.name)
        (root / "rc.cir").write_text('* rc\n.lib "sky130.lib.spice" tt\nV1 in 0 1\nR1 in out 1k\n'
                                     "C1 out 0 1p\n.tran 10p 5n\n.end\n")
        case = cases.Case("rc", [cases.Probe("out")], netlist=str(root / "rc.cir"), measures=rc_delay, period=5e-9)
        saved = (cases.CASES[:], referee.REFERENCE, sim.WORK)

        def restore():
            cases.CASES[:], referee.REFERENCE, sim.WORK = saved
        self.addCleanup(restore)
        cases.CASES.append(case)
        referee.REFERENCE, sim.WORK = root / "reference", root / "work"
        t = [i * 1e-12 for i in range(5001)]
        exact = sim.Result(t, {"out": [1 - math.exp(-x / 1e-9) for x in t]}, {})
        data = referee.as_reference(case, exact)
        data.update(yardstick={"ngspice": {"error": 1e-4}}, convergence={"converged": True},
                    circuit=sim.fingerprint(case, "ng"))
        referee.save_json(referee.ref_path(case, "ng"), data)
        self.root = root

    def fake(self, late):
        path = self.root / "sumac"
        here = str(Path(__file__).resolve().parent)
        path.write_text(FAKE_SUMAC.format(python=sys.executable, here=here, late=late))
        path.chmod(path.stat().st_mode | stat.S_IEXEC)
        return str(path)

    def verdict(self, late):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = referee.check(["rc"], ["ng"], self.fake(late), 1)
        return code, out.getvalue()

    def test_right_answer_passes(self):
        code, text = self.verdict(0.0)
        self.assertEqual(code, 0, text)

    def test_late_edge_fails_and_is_named(self):
        code, text = self.verdict(5e-11)
        self.assertEqual(code, 1, text)
        self.assertIn("delay_s", text)

    def test_a_reference_of_another_circuit_is_refused(self):
        path = self.root / "rc.cir"
        path.write_text(path.read_text().replace("1k", "2k"))
        code, text = self.verdict(0.0)
        self.assertEqual(code, 1, text)
        self.assertIn("older netlist", text)

    def test_a_poor_yardstick_does_not_excuse_a_poor_answer(self):
        def limit(kind, **errors):
            return referee.pass_limit({"yardstick": {k: {"error": v} for k, v in errors.items()}, "kind": kind})
        self.assertEqual(limit("tran", ngspice=0.3), 0.05)
        self.assertEqual(limit("tran", ngspice=0.3, xyce=0.01), 0.02)
        self.assertEqual(limit("op", ngspice=1e-9), 1e-3)

    def test_runs_reach_the_report(self):
        """From the command line to the table, with the largest step changed for
        the case that has one and an analysis that has none left alone."""
        flat = self.root / "flat.cir"
        flat.write_text('* flat\n.lib "sky130.lib.spice" tt\nR1 out 0 1k\n.op\n.end\n')
        cases.CASES[:] = [cases.CASES[-1], cases.Case("flat", [cases.Probe("out")], netlist=str(flat))]
        self.assertEqual(referee.step_limits(cases.get("rc"), "own,4,0.25"), [None, 4e-11, 2.5e-12])
        self.assertEqual(referee.step_limits(cases.get("flat"), "4,0.25"), [])
        with mock.patch.object(referee, "RESULTS", self.root / "results"):
            for steps in ("own", "4"):
                with contextlib.redirect_stdout(io.StringIO()) as said, contextlib.redirect_stderr(io.StringIO()):
                    code = referee.main(["run", "rc", *(["flat"] if steps == "4" else []), "--sim", "sumac",
                                         "--lib", "ng", "--steps", steps, "--sumac", self.fake(0.0)])
                self.assertEqual((code, said.getvalue().count("\n")), (0, 1), said.getvalue())
            runs, stale = referee.saved_runs()
        self.assertEqual(([r["max_step"] for r in runs], stale), ([None, 4e-11], []))
        self.assertTrue(all(r["built"] for r in runs), "the report must name the build that was timed")
        self.assertLess(max(r["error"] for r in runs), 1e-3)

    def test_the_race_is_won_at_equal_accuracy(self):
        """The fastest run that reached the target counts, whatever its settings."""
        case = cases.CASES[-1]
        cases.CASES[:] = [case]
        ref = referee.load_reference(case, "ng")
        ref.update(confirm=[], yardstick={"ngspice": {"error": 1e-4}, "xyce": {"error": 1e-4}},
                   convergence={"converged": True, "levels": [{"change": 1e-5}]})

        def run(reltol, step, error, seconds):
            stats = {"load_s": 0.0, "analysis_s": seconds, "wall_s": seconds, "accepted": 1, "rejected": 0}
            return {"case": "rc", "sim": "sumac", "lib": "comb", "reltol": reltol, "max_step": step, "error": error,
                    "build": "std", "threads": 1, "repeats": 1, "load_before": 1.0, "load_after": 1.0, "stats": stats}
        runs = [run(1e-3, None, 5e-2, 0.1), run(1e-3, 2.5e-12, 5e-3, 0.7), run(1e-4, None, 2e-3, 2.0),
                run(1e-5, None, 5e-4, 0.9), dict(run(1e-6, None, 0.0, 0.0), failed="sumac\nno\n"),
                dict(run(1e-3, None, 5e-2, 0.05), threads=4)]
        path = self.root / "BASELINE.md"
        with mock.patch.object(referee, "load_reference", lambda *_: ref), \
                mock.patch.object(referee, "saved_runs", lambda: (runs, [])):
            referee.report(path)
        text = path.read_text()
        race = text.split("## Speed at equal accuracy")[1].split("##")[0]
        self.assertIn("| rc | sumac | 0.700 (0.001, 0.25) | 0.700 (0.001, 0.25) | 0.900 (1e-05) | 0.900 (1e-05) |", race)
        self.assertIn("1e-06: FAILED", text)
        self.assertIn("| rc | comb | - | 0.100 | 0.050 | 1-1 |", text, "one and four threads are kept apart")

    def test_reference_is_reproducible_byte_for_byte(self):
        path = self.root / "a.json.gz"
        referee.save_json(path, {"a": 1})
        first = path.read_bytes()
        referee.save_json(path, {"a": 1})
        self.assertEqual(path.read_bytes(), first)
        self.assertEqual(json.loads(gzip.decompress(first)), {"a": 1})


if __name__ == "__main__":
    unittest.main()
