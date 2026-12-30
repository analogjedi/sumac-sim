# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Synthetic checks for the selection rules, ordering and missing data."""
import math
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import apple_gates as gates
import apple_pairs as pairs
import apple_speed as driver


def sample(t=1.0, p=100, width=1, who="sumac"):
    return dict(case="ring31", reltol=1e-3, simulator=who, threads=width, analysis_s=t,
                error=0.01, wave_sha256="one", cpu=dict(available=True, p_percent=p, cpu_ticks=100, p_ticks=p))


def quiet():
    return dict(arch="arm64", p_cores=12, thermal="nominal", ac=True, low_power=False)


def group(a=1, b=1):
    return dict(idle=[dict(idle_percent=95.0, elapsed_s=10)], before=quiet(), after=quiet(),
                gate_before=[sample(a) for _ in range(3)], gate_after=[sample(b) for _ in range(3)])


class HostPolicy(unittest.TestCase):
    def test_wait_then_last_good(self):
        calls = []
        def window(s):
            calls.append(s)
            return dict(idle_percent=95 if len(calls) == 4 else 94.99, elapsed_s=s)
        self.assertEqual(len(gates.idle(window, wide=True)), 4)
        self.assertEqual(calls, [10]*4)
        self.assertEqual(len(gates.idle(lambda s: dict(idle_percent=None, elapsed_s=s))), 12)

    def test_worker_policy(self):
        def floor(s):
            return dict(idle_percent=85, elapsed_s=s)
        self.assertEqual(len(gates.idle(floor)), 1)
        self.assertEqual(len(gates.idle(floor, wide=True)), 7)
        g = group()
        g["idle"] = [floor(10)]
        self.assertFalse(gates.problems(g, 1))
        g["idle"][0]["idle_percent"] = 84.99
        self.assertTrue(gates.problems(g, 1))
        g["idle"][0]["idle_percent"] = 94.99
        self.assertFalse(gates.wide_allowed(g))
        g["idle"][0]["idle_percent"] = 95
        self.assertTrue(gates.wide_allowed(g))

    def test_width_filter(self):
        g = dict(group(), name="scaling", reasons=[])
        g["idle"][0]["idle_percent"] = 86
        rows = [sample(width=w) for w in pairs.WIDTHS]
        g["data"] = [dict(case="chain800", attempts=[rows], rungs={str(w): [] for w in pairs.WIDTHS})]
        got, why = gates.accepted(g)
        self.assertEqual([r["threads"] for r in got], [1,2,4])
        self.assertEqual(len(why), 2)
        g.update(name="default", data=[dict(case="adder_1000", attempts=[rows], reasons=[])])
        self.assertFalse(gates.accepted(g)[0])
        g.update(name="throughput", data=dict(summary=[dict(workers=w, reasons=[]) for w in (1,4,8,12,16)]))
        self.assertEqual([r["workers"] for r in gates.batch_data(g)["summary"] if not r["reasons"]], [1,4])
        self.assertFalse(any(r["reasons"] for r in g["data"]["summary"]))
        g["idle"][0]["idle_percent"] = 95
        self.assertFalse(any(r["reasons"] for r in gates.batch_data(g)["summary"]))

    def test_fastest_is_global(self):
        slow = group(1.04, 1.04)
        report = dict(groups=[slow], mode="measure")
        gates.evaluate(report)
        self.assertEqual(slow["reasons"], [])
        report["groups"].append(group())
        gates.evaluate(report)
        self.assertTrue(slow["reasons"])
        self.assertEqual(report["groups"][1]["reasons"], [])

    def test_gate_limits(self):
        self.assertFalse(gates.problems(group(1, 1.03), 1))
        self.assertTrue(gates.problems(group(1, 1.03001), 1))
        for key, value in [("thermal", "serious"), ("low_power", True), ("ac", None), ("arch", "x86_64")]:
            g = group()
            g["after"][key] = value
            self.assertTrue(gates.problems(g, 1))
        g = group()
        g["gate_after"][1]["cpu"]["p_percent"] = 94.99
        self.assertTrue(gates.problems(g, 1))

    def test_diagnostic_never_published(self):
        g = group()
        gates.evaluate(dict(groups=[g], mode="smoke"))
        self.assertTrue(g["reasons"])
        self.assertFalse(gates.accepted(g)[0])

    def test_rollover_or_changed_control(self):
        g, other = group(), group()
        g["idle"][-1]["elapsed_s"] = 9.999
        self.assertTrue(gates.problems(g, 1))
        other["gate_after"][0]["wave_sha256"] = "other"
        gates.evaluate(dict(groups=[g, other], mode="measure"))
        for row in (g, other):
            self.assertIn("control waveform inconsistent across groups", row["reasons"])


class Samples(unittest.TestCase):
    def test_strict_five_percent(self):
        self.assertTrue(gates.reasons([sample(.098), sample(.1), sample(.103)]))
        self.assertFalse(gates.reasons([sample(.098), sample(.1), sample(.10299)]))
        self.assertTrue(gates.reasons([sample(p=94), sample(), sample()]))
        self.assertFalse(gates.reasons([sample(p=95)]*3))
        self.assertFalse(gates.reasons([sample(p=61, width=12)]*3))

    def test_null_or_zero_never_wins(self):
        for t in (0, -1, math.inf, math.nan):
            with self.assertRaises(ValueError):
                pairs.summary([sample(t)])

    def test_order(self):
        self.assertEqual([pairs.order([1, 2], i) for i in range(3)], [[1, 2], [2, 1], [1, 2]])
        self.assertEqual(pairs.order([1, 2, 4, 8, 12], 3), [8, 12, 1, 2, 4])

    def test_retry_repeats_both_partners(self):
        for bad_again in (True, False):
            calls = []
            def one(case, tol, who, width, i):
                calls.append(who)
                return sample(1.2 if i == 2 and (bad_again or len(calls) <= 6) and who == "ngspice" else 1, who=who)
            cells = gates.series(SimpleNamespace(once=one), "1e-3", 3, lambda _: None, quick=True)
            self.assertEqual([len(x) for x in cells[0]["attempts"]], [6, 6])
            hits, omitted = gates.accepted(dict(name="1e-3", reasons=[], data=cells))
            self.assertEqual(len(hits), 0 if bad_again else 6)
            self.assertEqual(bool(omitted), bad_again)

    def test_scaling_without_denominator(self):
        def one(case, tol, who, width, i):
            return sample(p=80, width=width)
        cells = gates.series(SimpleNamespace(once=one), "scaling", 3, lambda _: None, quick=True)
        self.assertEqual([len(x) for x in cells[0]["attempts"]], [6, 3])
        self.assertFalse(gates.accepted(dict(name="1e-3", reasons=[], data=cells))[0])

    def test_waveform_bits(self):
        row = sample()
        changed = dict(row, wave_sha256="different", threads=4)
        with self.assertRaises(ValueError):
            pairs.check_bits([row, changed])
        pairs.check_bits([row, dict(changed, simulator="ngspice")])

    def test_rings(self):
        template = (pairs.wp.REFEREE / "circuits/ring31.cir").read_text()
        for size in pairs.SIZES:
            ring = pairs.ring(template, size)
            self.assertEqual(2*ring.count(" vdd inv\n") + 4, size)
            self.assertIn(f"Xa n{size//2-1} en n1", ring)
        with self.assertRaises(ValueError):
            pairs.ring(template, 102)

    def test_version_guard(self):
        with patch.object(driver, "command", return_value="ngspice-46"):
            with self.assertRaises(ValueError):
                driver.metadata(None, None, None, None)


class SavedEvidence(unittest.TestCase):
    def setUp(self):
        def trial(name, tol, who, width, index):
            return dict(sample(who=who, width=width), case=name, reltol=tol, repeat=index, errors={"out": .01})
        with patch("builtins.print"):
            cells = gates.series(SimpleNamespace(once=trial), "1e-3", 3, lambda _: None)
        g = dict(group(), name="1e-3", data=cells)
        for row in g["gate_before"] + g["gate_after"]:
            row["reltol"] = 1e-4
        for x in ("after","before"):
            g[x].update(power_mode="automatic", load1=1, load5=1, load15=1)
        self.report = dict(format=2, idle_policy=gates.IDLE_POLICY, mode="measure", repeats=3, start=dict(quiet(), model="Test", macos="x",
                      e_cores=4, utc="start"), ended="end", groups=[g], requested=["1e-3"], not_run=[],
                      build=dict(program="0.1.0", engine_revision=None), bits=dict(standard="x", kit="y",
                      standard_count=47, kit_count=4))
        self.cell = cells[0]

    def test_valid_render(self):
        text = driver.render(self.report)
        self.assertIn("9/9", text)
        self.assertIn("adder_1000", text)

    def test_truncated_series(self):
        self.cell["attempts"][0].pop()
        with self.assertRaisesRegex(ValueError, "missing"):
            driver.render(self.report)

    def test_shifted_time_without_retry(self):
        self.cell["attempts"][0][0]["analysis_s"] *= .8
        with self.assertRaisesRegex(ValueError, "retry"):
            driver.render(self.report)

    def test_hidden_p_core_drop(self):
        self.cell["attempts"][0][0]["cpu"]["p_percent"] = 94
        with self.assertRaises(ValueError):
            driver.render(self.report)

    def test_bad_reference(self):
        self.cell["attempts"][0][0]["error"] = 0
        with self.assertRaisesRegex(ValueError, "reported error"):
            driver.render(self.report)

    def test_ineligible_control(self):
        self.report["groups"][0]["gate_after"][0]["cpu"]["p_percent"] = 94.9
        text = driver.render(self.report)
        self.assertIn("0/9", text)
        self.assertNotIn("adder_1000", text)

    def replicated(self):
        import copy
        self.report["start"]["utc"] = "2026-01-01T12:00:00+00:00"
        self.report["ended"] = "2026-01-01T13:00:00+00:00"
        for c in self.report["groups"][0]["data"]:
            for r in c["attempts"][0]:
                if r["simulator"] == "ngspice":
                    r["analysis_s"] = 2
        other = copy.deepcopy(self.report)
        other["start"]["utc"] = "2026-01-01T13:30:00+00:00"
        other["ended"] = "2026-01-01T14:30:00+00:00"
        return other

    def test_independent(self):
        second = self.replicated()
        compare = driver.apple_compare.compare
        result = compare(self.report, second)
        self.assertIn("Stable comparisons 9 of 9", result)
        self.assertIn("Sumac 9, ngspice 0", result)
        with self.assertRaisesRegex(ValueError, "separate"):
            compare(self.report, self.report)
        second["build"]["program"] = "0.1.1"
        with self.assertRaisesRegex(ValueError, "different build"):
            compare(self.report, second)

    def test_no_pooling(self):
        second = self.replicated()
        group = second["groups"][0]
        for r in group["data"][0]["attempts"][0]:
            r["analysis_s"] *= 1.06
        compare = driver.apple_compare.compare
        self.assertIn("Stable comparisons 8 of 9", compare(self.report, second))
        group["after"]["ac"] = False
        self.assertIn("Common comparisons 0", compare(self.report, second))
        group["after"]["ac"] = True
        for r in group["data"][1]["attempts"][0]:
            r["wave_sha256"] = "other"
        with self.assertRaisesRegex(ValueError, "waveform changed"):
            compare(self.report, second)

    def test_budget(self):
        with patch.object(gates.host, "deadline", 0):
            with self.assertRaises(gates.host.EndOfWindow):
                gates.idle(lambda _: self.fail("window already closed"))

if __name__ == "__main__":
    unittest.main()
