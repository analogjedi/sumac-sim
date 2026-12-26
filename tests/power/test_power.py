# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""The references obey laws that no simulator has a part in, and the judge sees what is wrong."""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import power  # noqa: E402
from circuits import CIRCUITS  # noqa: E402


class References(unittest.TestCase):
    def test_every_measure_has_one(self):
        table = power.references()
        want = {(n, k) for n, c in CIRCUITS.items() for k in range(len(c["measure"]))}
        self.assertEqual(want, set(table))
        self.assertEqual(sorted(CIRCUITS), sorted(f[:-4] for f in os.listdir(os.path.join(power.HERE, "decks"))))

    def test_the_load_takes_less_than_the_supply_gives(self):
        table = power.references()
        for name, c in CIRCUITS.items():
            if "balance" in c:
                volts, ohms = c["balance"]
                part = table[name, 0][0] ** 2 / ohms / (-volts * table[name, 1][0])
                self.assertTrue(0.6 < part < 1.0, f"{name}: {part}")

    def test_the_textbook_agrees(self):
        table = power.references()
        for name, c in CIRCUITS.items():
            if "theory" in c:
                value, part = c["theory"]
                self.assertLess(abs(table[name, 0][0] / value - 1), part, f"{name}: {table[name, 0][0]} and {value}")


class Judge(unittest.TestCase):
    class Plot:
        def __init__(self, axis, data):
            self.axis, self.data = axis, data

    def test_means_follow_the_lines(self):
        axis, values = [0.0, 1.0, 1.0, 3.0], [0.0, 2.0, 4.0, 0.0]
        self.assertAlmostEqual(power.integral(axis, values, 0.0), 5 / 3)
        self.assertAlmostEqual(power.integral(axis, values, 2.0), 1.0)

    def test_a_coil_that_breaks_its_law_is_seen(self):
        # 1 V on 1 uH for 20 us are 20 A more, not 30.
        name = "buck-schottky"
        deck = "t\nl1 sw a 1u\n"
        axis = [0.0, 380e-6, 400e-6]
        for rise, off in ((20.0, 0.0), (30.0, -0.5)):
            plot = self.Plot(axis, {"sw": [1.0] * 3, "a": [0.0] * 3, "i(l1)": [0.0, 5.0, 5.0 + rise]})
            ((coil, error),) = power.flux_errors(name, plot, deck)
            self.assertEqual(coil, "l1")
            self.assertAlmostEqual(error, off)

    def test_what_is_expected_is_a_circuit_that_is_not_right(self):
        for (name, _), state in power.expected().items():
            self.assertIn(name, CIRCUITS)
            self.assertIn(state, ("WRONG", "stop", "crawls"))


if __name__ == "__main__":
    unittest.main()
