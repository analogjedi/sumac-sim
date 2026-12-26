# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""The fixed campaign of tools/check: random circuits that the engine passes.

One test for each of the first seeds that expected.txt does not list.  They are
right with half of every limit to spare, so a seed that fails here is a mistake
that the engine did not make before, or no longer an answer at all.  A failure
prints the command that shows the finding again.

    SUMAC_FUZZ_EXE=PROGRAM python3 -B tests/fuzz/seeds/test_seeds.py
"""
import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import fuzz  # noqa: E402

EXE = os.environ.get("SUMAC_FUZZ_EXE")
COUNT, JOBS = 240, 3
LAST, KNOWN = fuzz.expected()
SEEDS = [s for s in range(1, LAST + 1) if s not in KNOWN][:COUNT]
LINES = {}


def setUpModule():
    if not EXE or not Path(EXE).is_file():
        raise RuntimeError(f"nothing was tested: SUMAC_FUZZ_EXE must name the program to test, and is {EXE!r}")
    with tempfile.TemporaryDirectory() as folder:
        fuzz.main(["run", "--exe", EXE, "--seeds", ",".join(map(str, SEEDS)), "--out", folder, "--jobs", str(JOBS), "--quiet"])
        LINES.update((line["seed"], line) for line in fuzz.lines_of(folder))


class Fixed(unittest.TestCase):
    """The tests are made below."""

    def passes(self, seed):
        line = LINES[seed]
        what = [f"{r} {line['relations'][r]['what']}" for r in line["findings"]] or ([f"R0 {line['stop']}"] if "stop" in line else [])
        if what:
            self.fail("\n" + "\n".join(f"FAIL seed {seed} ({' + '.join(line['motifs'])}): {w}\nFAIL {fuzz.again(EXE, seed, w[:2])}" for w in what))


for number in SEEDS:
    setattr(Fixed, f"test_seed_{number}", lambda self, seed=number: self.passes(seed))


if __name__ == "__main__":
    unittest.main()
