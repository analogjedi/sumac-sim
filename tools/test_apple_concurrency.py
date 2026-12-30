# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Throughput checks without requiring a simulator or Apple hardware."""
import json
import math
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import apple_concurrency as bench


class Throughput(unittest.TestCase):
    def test_design(self):
        self.assertEqual(bench.WIDTHS, (1, 4, 8, 12, 16))
        for n in bench.WIDTHS:
            self.assertEqual(bench.COUNT % n, 0)
        for quick in (True, False):
            single = bench.deck(False, quick)
            self.assertEqual(bench.deck(True, quick).replace(f".step param run 1 {bench.COUNT} 1\n", ""), single)
            self.assertIn("seed={run}", single)
        schedule = list(bench.schedule(5))
        for width in bench.WIDTHS:
            order = [mode for _, mode, n in schedule if n == width]
            self.assertEqual(order[0:2], order[2:4][::-1])
        for i in range(1, 6):
            jobs = [(mode, w) for trial, mode, w in schedule if trial == i]
            self.assertCountEqual(jobs, [(m, w) for m in bench.MODES for w in bench.WIDTHS])

    def test_ramp(self):
        tr = bench.RISE
        self.assertEqual(bench.exact(0, tr), 0)
        self.assertAlmostEqual(bench.exact(tr, tr), math.exp(-1))
        self.assertAlmostEqual(bench.exact(2*tr, tr), 1 - (1 - math.exp(-1))*math.exp(-1))

    def test_cpu_share(self):
        s = dict(available=True, p_ticks=2, cpu_ticks=2)
        p = dict(available=True, p_ticks=1, cpu_ticks=10)
        self.assertEqual(bench.aggregate([s, p])["p_percent"], 25.0)
        missing = dict(available=False, reason="no counters")
        self.assertIsNone(bench.aggregate([s, missing])["p_percent"])

    def test_batch(self):
        step = dict(error=None, values={"run": 1},
                    plots=[dict(complete=True, kind="tran", rows=3)],
                    measures=[dict(name="rdraw", why=None, value=1000),
                              dict(name="cdraw", why=None, value=1e-9)])
        with tempfile.TemporaryDirectory() as d, mock.patch.object(bench, "COUNT", 1):
            path = Path(d) / "test.raw"
            path.with_suffix(".err").write_text("")
            outputs = [(path, {"returncode": 0})]

            def write(t=bench.STOP, offset=0):
                path.with_suffix(".json").write_text(json.dumps(dict(exit=0, warnings=[], steps=[step])))
                times = [0, bench.RISE, t]
                y = [bench.exact(x, 1e-6) for x in times]
                y[1] += offset
                bench.rawfile.write(path, "Transient Analysis", ["time", "v(out)"], [times, y])

            write()
            ref = bench.read_batch(outputs, True, None)
            self.assertLess(ref[0]["max_abs_error_v"], 1e-14)
            bench.read_batch(outputs, False, ref)
            write(offset=1e-15)
            with self.assertRaisesRegex(ValueError, "serial sweep"):
                bench.read_batch(outputs, False, ref)
            for invalid in [dict(t=0), dict(t=math.nan), dict(offset=math.inf), dict(offset=1e-3)]:
                write(**invalid)
                with self.assertRaises(ValueError):
                    bench.read_batch(outputs, True, None)
            step["values"]["run"] = 2
            write()
            with self.assertRaisesRegex(ValueError, "order"):
                bench.read_batch(outputs, True, None)
            step["values"]["run"] = 1
            step["plots"][0]["complete"] = False
            write()
            with self.assertRaisesRegex(ValueError, "incomplete"):
                bench.read_batch(outputs, True, None)

    def test_strict_retry(self):
        calls = {}

        def fake(binary, folder, mode, width, reference):
            key = (mode, width)
            calls[key] = calls.get(key, 0) + 1
            n = calls[key] - int(width == 1)  # Exclude the warm-up.
            share = 95 if width == 1 else 80
            if key == ("sweep", 1):
                # Aggregate exceeds 95%, but one batch falls below it.
                share = 94 if n in (1, 4) else 100
            usage = dict(available=True, cpu_ticks=100, p_ticks=share)
            if key == ("processes", 8) and n == 1:
                usage = dict(available=False, reason="missing counters")
            seconds = 2.0
            if key == ("sweep", 16):
                seconds = 5.25 if n in (3, 6) else 5.0  # Exactly 5% spread.
            if key == ("processes", 4) and n == 2:
                seconds = 2.099  # Just inside 5%.
            return seconds, [{"max_abs_error_v": 1e-8} for _ in range(bench.COUNT)], usage

        with tempfile.TemporaryDirectory() as d, mock.patch.object(bench, "batch", side_effect=fake):
            data = bench.run(Path("unused"), Path(d), 3, strict=True)
        self.assertEqual(len(data["prior_trials"]), 18)
        self.assertEqual(len(data["trials"]), 30)
        self.assertEqual({r["workers"] for r in data["prior_trials"]}, {1, 8, 16})
        for width in bench.WIDTHS:
            for mode in bench.MODES:
                self.assertEqual(calls[mode, width], (6 if width in (1, 8, 16) else 3) + int(width == 1))
            if width in (1, 8, 16):
                order = [r["mode"] for r in data["trials"] if r["workers"] == width]
                self.assertEqual(order[:2], order[2:4][::-1])
        failed = [(r["mode"], r["workers"]) for r in data["summary"] if r["reasons"]]
        self.assertEqual(failed, [("sweep", 1), ("sweep", 16)])
        self.assertEqual(data["summary"][-1]["usage"]["e_percent"], 20)
        report = bench.render(json.loads(json.dumps(data, allow_nan=False)))
        self.assertEqual(report.count("out of spec"), 2)
        self.assertNotIn("5.2500", report)
        self.assertIn("sweep withheld", report)
        self.assertIn("processes 1.000x", report)
        import apple_verify
        apple_verify.check_batch(json.loads(json.dumps(data)), 3)
        data["prior_trials"].pop()
        with self.assertRaisesRegex(ValueError, "batch retry"):
            apple_verify.check_batch(data, 3)

    def test_summary(self):
        def fake(binary, folder, mode, width, reference):
            cases = [{"max_abs_error_v": 1e-8}]
            return 8 / width, cases, dict(available=True, cpu_ticks=8, p_ticks=5)

        with tempfile.TemporaryDirectory() as d, mock.patch.object(bench, "batch", side_effect=fake) as run:
            data = bench.run(Path("unused"), Path(d), 3, quick=True)
            self.assertEqual(run.call_count, 32)
            self.assertEqual(len(data["trials"]), 30)
            self.assertEqual(len(data["summary"]), 10)
            self.assertEqual(data["summary"][0]["runs_per_minute"]["median"], 60 * bench.COUNT / 8)
            report = bench.render(json.loads(json.dumps(data, allow_nan=False)))
            self.assertIn("Smoke test", report)
            self.assertIn("1.333x", report)
            self.assertEqual(list(Path(d).iterdir()), [])
        self.assertEqual(bench.summarize([4, 1, 8]), {"min": 1, "median": 4, "max": 8})


if __name__ == "__main__":
    unittest.main()
