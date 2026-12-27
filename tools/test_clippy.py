# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Whether the crates call what clippy.toml forbids.  It needs cargo and clippy.

    python3 -B tools/test_clippy.py

A search of the text would not do: `x.mul_add(y, z)` is right for the lanes of the
device models, and only the compiler knows which x is a plain number.  All other
opinions of clippy are switched off.
"""
import os
import re
import subprocess
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
CARGO = os.environ.get("CARGO", "cargo")


class Clippy(unittest.TestCase):
    def test_no_forbidden_method_is_called(self):
        try:
            there = subprocess.run([CARGO, "clippy", "--version"], cwd=REPO, capture_output=True).returncode == 0
        except OSError:
            there = False
        if not there:
            self.skipTest("cargo clippy: not installed")
        done = subprocess.run([CARGO, "clippy", "--workspace", "--all-targets", "--keep-going", "--", "-A", "clippy::all",
                               "-D", "clippy::disallowed_methods"], cwd=REPO, env=dict(os.environ, CARGO_TERM_COLOR="never"),
                              capture_output=True, text=True, errors="replace")
        found = re.findall(r"use of a disallowed method `(.+)`\n +--> (\S+)", done.stderr)
        self.assertEqual(sorted(set(found)), [], "see clippy.toml")
        self.assertEqual(done.returncode, 0, done.stderr[-3000:])


if __name__ == "__main__":
    unittest.main()
