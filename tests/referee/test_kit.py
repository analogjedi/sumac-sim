# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Tests of the last line of tests/kit/kit.py, which tools/check puts into its table.
They need neither the kit nor ngspice.

    python3 -B tests/referee/test_kit.py
"""
import contextlib
import io
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "kit"))

import kit  # noqa: E402


def row(name="nfet_01v8", dc=0.0, ac=0.0, **refused):
    """A check of one device, or one that ngspice or Sumac refuses."""
    found = {} if refused else {"dc": kit.Worst(dc, "id"), "ac": kit.Worst(ac, "id")}
    return kit.Row(kit.Device(kit.PREFIX + name, "n01v8", [], ["d", "g", "s", "b"]), "tt", 27.0, **found, **refused)


class Report(unittest.TestCase):
    def last(self, rows, skipped=()):
        with contextlib.redirect_stdout(io.StringIO()) as out:
            status = kit.report(rows, skipped, mock.Mock(verbose=False, table=None))
        return status, out.getvalue().splitlines()[-1]

    def test_what_ngspice_cannot_run_has_not_passed(self):
        self.assertEqual(self.last([row(), row(dc=1e-7, ac=0.02)]), (0, "2 of 2 checks pass"))
        listed = row("special_pfet_pass", ngspice="unknown subckt")
        self.assertEqual(self.last([row(), listed, listed]), (0, "1 of 3 checks pass, 2 without a reference"))

    def test_what_is_bad(self):
        wrong = [row(dc=1e-2), row(ac=1.0), row(sumac="unknown model"), row(ngspice="unknown subckt")]
        self.assertEqual(self.last([row(), *wrong]), (1, "1 of 5 checks pass, 4 bad"))
        # A device that nobody has said how to connect is no check.
        self.assertEqual(self.last([row()], [kit.Device("new", "", [], [], note="?")]), (1, "1 of 1 checks pass, 1 bad"))


if __name__ == "__main__":
    unittest.main()
