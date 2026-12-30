# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Run with python3 -B tools/test_apple_host.py. No simulator is required."""
import concurrent.futures
import json
import platform
import subprocess
import sys
import unittest
from pathlib import Path
from unittest import mock

import apple_host as host


class Conditions(unittest.TestCase):
    def test_active_power_profile(self):
        both = "Battery Power:\n lowpowermode 1\nAC Power:\n sleep 0\n powermode 0\n"
        self.assertEqual(host._power("Now drawing from 'AC Power'", both), (True, "automatic"))
        self.assertEqual(host._power("Now drawing from 'Battery Power'", both), (False, "low"))
        self.assertEqual(host._power("Now drawing from 'AC Power'", "AC Power:\n powermode 2"), (True, "high"))

    def test_unknown_power_profile(self):
        ac = "Now drawing from 'AC Power'"
        self.assertEqual(host._power(ac, "Battery Power:\n powermode 0"), (True, None))
        self.assertEqual(host._power(ac, "AC Power:\n powermode 9"), (True, None))
        self.assertEqual(host._power("", "AC Power:\n powermode 0"), (None, None))

    def test_no_battery_ids_or_system_logs(self):
        responses = {
            ("pmset", "-g", "batt"): "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1234567)",
            ("pmset", "-g", "custom"): "AC Power:\n powermode 1",
            ("sysctl", "-n", "hw.perflevel1.name"): "Performance",
            ("sysctl", "-n", "hw.perflevel1.physicalcpu"): "6",
        }
        with mock.patch.object(sys, "platform", "darwin"), \
             mock.patch.object(host, "_read", side_effect=lambda *args: responses.get(args, "")), \
             mock.patch.object(host, "_thermal", return_value=None):
            result = host.snapshot()
        self.assertTrue(result["ac"])
        self.assertTrue(result["low_power"])
        self.assertEqual(result["p_cores"], 6)
        self.assertIsNone(result["e_cores"])
        self.assertIsNone(result["thermal"])
        self.assertNotIn("id=1234567", json.dumps(result))


class IdleWindow(unittest.TestCase):
    def sample(self, before, after):
        with mock.patch.object(host, "cpu_ticks", side_effect=(before, after)), \
             mock.patch.object(host.time, "sleep") as sleep, \
             mock.patch.object(host.time, "monotonic", side_effect=(1.0, 11.1)), \
             mock.patch.object(host.os, "getloadavg", return_value=(2.5, 3.0, 2.0)):
            result = host.idle_window()
        sleep.assert_called_once_with(10)
        self.assertEqual(result["elapsed_s"], 10.1)
        self.assertEqual([result[key] for key in ("load1", "load5", "load15")], [2.5, 3.0, 2.0])
        self.assertTrue(result["utc"].endswith("+00:00"))
        return result["idle_percent"]

    def test_full_interval_including_nice(self):
        self.assertEqual(self.sample((100, 100, 100, 100), (102, 101, 195, 102)), 95.0)

    def test_uint32_wrap(self):
        self.assertEqual(self.sample((0, 0, (1 << 32) - 3, 0), (0, 1, 6, 0)), 90.0)

    def test_missing_or_invalid_readings(self):
        ticks = (100, 100, 100, 100)
        for a, b in ((ticks, None), (None, ticks), (ticks, ticks), (ticks, (99, 100, 110, 100))):
            self.assertIsNone(self.sample(a, b))


class Accounting(unittest.TestCase):
    def test_share_of_combined_cpu_time(self):
        usage = host._split(900, 100, 900, 50)
        self.assertEqual(usage["cpu_ticks"], 1000)
        self.assertEqual(usage["p_ticks"], 950)
        self.assertEqual(usage["e_ticks"], 50)
        self.assertEqual(usage["p_percent"], 95.0)
        self.assertEqual(host._split(1, 1, 0, 0)["p_percent"], 0.0)

    def test_bad_counters_do_not_claim_a_result(self):
        for fields in ((0, 0, 0, 0), (90, 10, 30, 11), (90, 10, 91, 0)):
            result = host._split(*fields)
            self.assertFalse(result["available"])
            self.assertIsNone(result["p_percent"])

    def test_unsupported_accounting_preserves_child_failure(self):
        with mock.patch.object(host, "_after_exit", side_effect=OSError):
            result = host.observe([sys.executable, "-c", "raise SystemExit(7)"], Path.cwd(), 10)
        self.assertFalse(result["available"])
        self.assertEqual(result["returncode"], 7)
        self.assertIn("unavailable", host.render(result))

    def test_timeout_reaps_own_process(self):
        proc = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(10)"])
        with self.assertRaises(subprocess.TimeoutExpired):
            host.wait_usage(proc, timeout=0.05)
        self.assertIsNotNone(proc.returncode)

    @unittest.skipUnless(sys.platform == "darwin" and platform.machine() == "arm64", "Apple silicon only")
    def test_whole_child_counters(self):
        def child(exit_code):
            return host.observe([sys.executable, "-c", "raise SystemExit(%s)" % exit_code], Path.cwd(), 10)
        with concurrent.futures.ThreadPoolExecutor(2) as threads:
            results = list(threads.map(child, (0, 8)))
        for code, result in zip((0, 8), results):
            self.assertEqual(result["returncode"], code)
            if not result["available"]:
                self.skipTest(result["reason"])
            self.assertGreater(result["cpu_ticks"], 0)
            self.assertEqual(result["p_ticks"] + result["e_ticks"], result["cpu_ticks"])
            self.assertIn("Whole process", host.render(result))


if __name__ == "__main__":
    unittest.main()
