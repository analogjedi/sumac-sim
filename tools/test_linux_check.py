# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Tests of what tools/linux-check says about the digests of the container.  They need
nothing but Python: no container is started.

    python3 -B tools/test_linux_check.py
"""
import importlib.machinery
import importlib.util
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "linux-check"
COMMIT = "1" * 40


def load():
    loader = importlib.machinery.SourceFileLoader("linux_check", str(SCRIPT))
    module = importlib.util.module_from_spec(importlib.util.spec_from_loader("linux_check", loader))
    loader.exec_module(module)
    return module


def log(path, machine, digests, commit=COMMIT):
    path.write_text(f"commit {commit}\nmachine {machine}\n" + "".join(f"  {n:24} {d * 16}\n" for n, d in digests.items()))
    return path


class SameBits(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.said = load().same_bits
        self.container = log(self.folder / "container.log", "Linux", {"mesh": "a", "noise": "b"})

    def test_equal(self):
        here = log(self.folder / "here.log", "macOS", {"mesh": "a", "noise": "b"})
        self.assertEqual(self.said(self.container, here, COMMIT), (True, "the same bits as on macOS in all 2 decks"))

    def test_a_deck_that_differs(self):
        here = log(self.folder / "here.log", "macOS", {"mesh": "a", "noise": "c"})
        self.assertEqual(self.said(self.container, here, COMMIT), (False, "OTHER BITS than on macOS in 1 of 2 decks: noise"))

    def test_nothing_to_compare_with(self):
        # A digest of another commit, or of changed sources, says nothing about this one.
        for commit in ("2" * 40, COMMIT + " with changes"):
            here = log(self.folder / "here.log", "macOS", {"mesh": "a", "noise": "c"}, commit)
            good, said = self.said(self.container, here, COMMIT)
            self.assertTrue(good)
            self.assertIn("has not run on this machine for 1111111111", said)
        self.assertTrue(self.said(self.container, self.folder / "none.log", COMMIT)[0])
        self.assertEqual(self.said(self.folder / "none.log", here, COMMIT), (True, "no digests of the container"))


if __name__ == "__main__":
    unittest.main()
