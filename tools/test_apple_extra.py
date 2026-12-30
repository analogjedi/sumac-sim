# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Tests for the optional thirteen-circuit comparison, without a simulator."""
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest import mock

import apple_extra as extra


class Extra(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.work = Path(folder.name)
        self.binary = self.work / "program"
        self.binary.write_bytes(b"test binary")

    def test_input_identity_and_substitution(self):
        self.assertEqual(len(extra.DECKS), 13)
        deck = self.work / "lc_a.cir"
        deck.write_text('.lib "@SKY@" tt\n')
        with self.assertRaisesRegex(ValueError, "unexpected circuit"):
            extra._template(self.work, "lc_a", {})
        with mock.patch.dict(extra.DECKS, lc_a=hashlib.sha256(deck.read_bytes()).hexdigest()):
            with self.assertRaisesRegex(ValueError, "unresolved"):
                extra._template(self.work, "lc_a", {})
            with self.assertRaisesRegex(ValueError, "invalid include"):
                extra._template(self.work, "lc_a", {"@SKY@": 'bad" path'})
            result = extra._template(self.work, "lc_a", {"@SKY@": "my lib"})
            self.assertEqual(result, '.lib "my lib" tt\n')

    def test_bundled_decks(self):
        decks = extra.REFEREE.parent / "apple/decks"
        for name in extra.DECKS:
            with self.subTest(name=name):
                text = extra._template(decks, name, {"@SKY@": "kit", "@FETS@": "cards"})
                stop, tight = extra._tran(text)
                self.assertGreater(stop, 0)
                self.assertIn(".save ", text)
                self.assertTrue(text.strip().endswith(".end"))
                self.assertEqual(".lib " in tight, name != "pcm")
                self.assertNotIn("@", tight)

    def test_tighter_deck(self):
        stop, card = extra._tran("circuit\n.tran 10n 100n uic\n.end")
        self.assertAlmostEqual(stop, 1e-7)
        self.assertEqual(card, "circuit\n.tran 10n 100n 0 2e-10 uic\n.end")

    def test_measurements(self):
        deck = ".tran 1 10\n*WIN 1 7\n.save v(out) i(vdrv)"
        y = [0, 4, 10]
        p = extra.rawfile.Plot("tran", ["time", "out", "i(vdrv)"], [y, y, [-9, 0, 2]])
        r = extra._measure("boost_b", deck, p)
        self.assertEqual((r["value"], r["max_abs_driver_A"]), (4, 9))
        for t in ([0, 4, 9], [0, 0, 10], [0, 5, float("nan")]):
            p.axis = t
            with self.assertRaises(ValueError):
                extra._measure("boost_b", deck, p)
        p.axis = y
        p.data["i(vdrv)"][1] = float("inf")
        with self.assertRaisesRegex(ValueError, "nonfinite"):
            extra._measure("boost_b", deck, p)

    def test_decisions(self):
        deck = ".tran 1 10\n.save " + " ".join(f"v(h{i})" for i in range(8))
        cols = [[0, 1.8 if i in (1, 7) else 0] for i in range(8)]
        p = extra.rawfile.Plot("tran", ["time"]+[f"h{i}" for i in range(8)], [[0, 10], *cols])
        self.assertEqual(extra._measure("sar_a", deck, p)["value"], 130)
        p.data["h1"][-1] = .9
        with self.assertRaisesRegex(ValueError, "indeterminate"):
            extra._measure("sar_a", deck, p)

    def test_oscillation(self):
        self.assertEqual(extra._period(range(12), [1, 0, 0, 1]*3), 4)
        with self.assertRaisesRegex(ValueError, "no sustained"):
            extra._period(range(12), [0, 0.01]*6)

    def test_partial_or_changed(self):
        sample = dict(value=1., unit="mean_V", points=23, analysis_s=2., warnings=0)
        self.assertIn("failed", extra._summary([sample, dict(failed="timeout")]))
        self.assertIn("failed", extra._summary([sample, dict(sample, points=22)]))
        self.assertIn("failed", extra._summary([sample, dict(sample, wave_sha256="new")]))
        result = extra._summary([sample, dict(sample, analysis_s=1.), dict(sample, analysis_s=4.)])
        self.assertEqual((result["min_s"], result["median_s"], result["max_s"]), (1., 2., 4.))

    def test_cache_separates_binaries(self):
        source = b".tran 1 10"
        (self.work/"pcm.cir").write_bytes(source)
        with mock.patch.dict(extra.DECKS, pcm=hashlib.sha256(source).hexdigest()), \
                mock.patch.object(extra, "_trial", return_value={"value": 7}) as trial:
            for i in range(2):
                extra.prepare(self.binary, self.work, self.work, quick=True)
            trial.assert_called_once()
            self.binary.write_bytes(b"rebuilt program")
            extra.prepare(self.binary, self.work, self.work, quick=True)
            self.assertEqual(trial.call_count, 2)

    def test_extra_integrity(self):
        import apple_verify
        def mock_trial(*args, **kw):
            if kw.get("reference"):
                return dict(value=12, unit="code", wall_s=10, analysis_s=9)
            return dict(value=11, unit="code", points=20, analysis_s=1, warnings=0,
                        usage=dict(available=True, cpu_ticks=100, p_ticks=100, p_percent=100),
                        wave_sha256="code-11")
        version = mock.Mock(returncode=0, stdout=b"ngspice-47 : test")
        with mock.patch.object(extra, "DECKS", {"sar_a": "deck"}), \
                mock.patch.object(extra.subprocess, "run", return_value=version), \
                mock.patch.object(extra, "_inputs", side_effect=lambda *a: ({"sar_a": ".tran 1 10"},
                                                                          {"decks": extra.DECKS})), \
                mock.patch.object(extra, "_trial", side_effect=mock_trial):
            data = extra.run(self.binary, self.binary, self.work, self.work, 3, strict=True)
            apple_verify.check_extra(json.loads(json.dumps(data)), 3)
            c = data["cases"]["sar_a"]
            self.assertNotIn("wall_s", c["reference"])
            self.assertNotIn("analysis_s", c["cross_check"])
            self.assertIn("| sar_a | 12 | 12 | 1.000 |", extra.render(data))
            c["trials"][1]["sumac"]["absolute_error_codes"] = 0
            with self.assertRaisesRegex(ValueError, "SAR error"):
                apple_verify.check_extra(data, 3)

    def test_percent_thresholds(self):
        def measure(t, share):
            return dict(value=1., unit="mean_V", points=23, analysis_s=t, warnings=0,
                        usage=dict(available=True, cpu_ticks=100, p_ticks=share, p_percent=share))
        summary = extra._summary([measure(0.1, 95), measure(0.1, 100), measure(0.105, 99)])
        self.assertEqual(summary["p_percent"], 98)
        self.assertEqual(summary["e_percent"], 2)
        self.assertEqual(summary["spread_pct"], 5)
        self.assertEqual(extra._reasons({"engine": summary}, True), ["engine spread at least 5%"])
        summary = extra._summary([measure(0.1, 95), measure(0.1, 100), measure(0.10499, 99)])
        self.assertEqual(extra._reasons({"engine": summary}, True), [])
        summary = extra._summary([measure(.1, 100), measure(.1, 100), measure(.1, 94)])
        self.assertGreater(summary["p_percent"], 95)
        self.assertEqual(extra._reasons({"engine": summary}, True), ["engine P share below 95%"])
        self.assertEqual(extra._reasons({"engine": summary}, False), [])

    def _strict(self, reject_both):
        def trial(*args, **kwargs):
            if kwargs.get("reference"):
                return dict(value=77.777)
            group, i = divmod(trial.count, 6)
            trial.count += 1
            if group == 0 and i == 2:
                return {"failed": "solver error"}
            usage = dict(available=True, cpu_ticks=100, p_ticks=99, p_percent=99)
            if group == 1 and i == 0 and reject_both:
                usage = {"available": False}
            return dict(value=67.777, unit="mean_V", points=23, analysis_s=7.001, warnings=0,
                        usage=usage, max_abs_driver_A=733.777)
        trial.count = 0
        result = mock.Mock(returncode=0, stdout=b"ngspice-47 : test")
        with mock.patch.object(extra.subprocess, "run", return_value=result), \
                mock.patch.object(extra, "_inputs", return_value=({"boost_b": ".tran 1 10"}, {})), \
                mock.patch.object(extra, "_trial", side_effect=trial):
            table = extra.run(self.binary, self.binary, self.work, self.work, 3, strict=True)
        self.assertEqual(trial.count, 12)
        case = table["cases"]["boost_b"]
        self.assertEqual(len(case["trials"]), 3)
        self.assertEqual(len(case["prior_trials"]), 3)
        self.assertEqual(list(case["prior_trials"][0]), ["sumac", "ngspice"])
        self.assertEqual(list(case["trials"][0]), ["ngspice", "sumac"])
        self.assertTrue(case["prior_reasons"])
        self.assertEqual(case["prior_trials"][1]["ngspice"]["failed"], "solver error")
        self.assertEqual(table["complete"], not reject_both)
        return case, extra.render(table)

    def test_clean_retry(self):
        case, text = self._strict(False)
        self.assertEqual(case["reasons"], [])
        self.assertIn("99.00 | 1.00", text)
        self.assertIn("7.001", text)
        self.assertIn("733.777", text)

    def test_failed_retry_withholds_both_solvers(self):
        case, text = self._strict(True)
        self.assertEqual(case["reasons"], ["ngspice CPU share unavailable"])
        self.assertIn("out of spec", text)
        self.assertIn("CPU share unavailable", text)
        for figure in ("77.777", "67.777", "7.001", "733.777"):
            self.assertNotIn(figure, text)

    def test_order_and_missing_reference(self):
        sample = dict(value=1., unit="mean_V", points=23, analysis_s=2., warnings=0)
        result = mock.Mock(returncode=0, stdout=b"ngspice-47 : test")
        with mock.patch.object(extra.subprocess, "run", return_value=result), \
                mock.patch.object(extra, "_inputs", return_value=({"pcm": ".tran 1 10"}, {})), \
                mock.patch.object(extra, "_trial", side_effect=[dict(failed="timeout")]+[sample.copy() for _ in range(4)]):
            table = extra.run(self.binary, self.binary, self.work, self.work, 2, quick=True)
            entry = table["cases"]["pcm"]
            self.assertEqual([list(pair) for pair in entry["trials"]],
                             [["sumac", "ngspice"], ["ngspice", "sumac"]])
            self.assertIn("no check", extra.render(table))
            self.assertEqual(table["missing_checks"], ["pcm"])
            self.assertNotIn("relative_error_percent", entry["summary"]["sumac"])
            json.dumps(table, allow_nan=False)
        result.stdout = b"ngspice-46"
        with mock.patch.object(extra.subprocess, "run", return_value=result):
            with self.assertRaisesRegex(ValueError, "47"):
                extra.run(self.binary, self.binary, self.work, self.work, 1, quick=True)


if __name__ == "__main__":
    unittest.main()
