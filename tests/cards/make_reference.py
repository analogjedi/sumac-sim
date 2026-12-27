#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Write tests/cards/reference again: what ngspice 47 and Xyce 7.10 make of tests/cards/decks.

    python3 -B tests/cards/make_reference.py [NAME ...]

NAME is a netlist without its ending; without one all are run.  ngspice is $SUMAC_NGSPICE,
or install/ngspice/bin/ngspice under $SUMAC_REFEREE_ROOT, or under the folder that holds the
repository; Xyce is install/xyce/bin/Xyce there.  A simulator that is not found is named, and
its files stay as they are.  ngspice reads the switches of PSpice only with
'set ngbehavior=psa', which it takes from a .spiceinit in the folder it is started in.  It
draws other random numbers on every run, so the statistics of the noise come out a little
different each time.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from cards import CASES, DECKS, REFERENCE, rawfile, taken  # noqa: E402

ROOT = Path(os.environ.get("SUMAC_REFEREE_ROOT") or HERE.parent.parent.parent)
PROGRAMS = {
    "ngspice": Path(os.environ.get("SUMAC_NGSPICE") or ROOT / "install/ngspice/bin/ngspice"),
    "xyce": ROOT / "install/xyce/bin/Xyce",
}
OPTIONS = {"ngspice": ["-b", "-r"], "xyce": ["-r"]}
SECONDS = 120


def version(simulator):
    ask = {"ngspice": "--version", "xyce": "-v"}[simulator]
    said = subprocess.run([PROGRAMS[simulator], ask], capture_output=True, text=True).stdout
    found = re.search({"ngspice": r"ngspice-\S+", "xyce": r"Xyce .*"}[simulator], said)
    return found.group(0).strip() if found else "unknown"


def main():
    names = sys.argv[1:] or list(CASES)
    versions = {}
    for simulator, program in PROGRAMS.items():
        if program.is_file():
            versions[simulator] = version(simulator)
        else:
            print(f"left as they are: {simulator} is not at {program}")
    failed = 0
    REFERENCE.mkdir(exist_ok=True)
    for name in names:
        simulators = CASES[name][1]
        for simulator in (s for s in simulators if s in versions):
            with tempfile.TemporaryDirectory() as folder:
                Path(folder, ".spiceinit").write_text("set ngbehavior=psa\n")
                for file in DECKS.glob(f"{name}.*"):
                    Path(folder, file.name).write_bytes(file.read_bytes())
                if simulator == "ngspice":
                    # It stops at the option seed, which it does not have.
                    deck = Path(folder, f"{name}.cir")
                    deck.write_text(deck.read_text().replace(".options seed={seed}\n", ""))
                command = [simulator, *OPTIONS[simulator], f"{name}.raw", f"{name}.cir"]
                done = subprocess.run([PROGRAMS[simulator], *command[1:]], cwd=folder, env={**os.environ, "HOME": folder},
                                      capture_output=True, text=True, errors="replace", stdin=subprocess.DEVNULL, timeout=SECONDS)
                raw = Path(folder, f"{name}.raw")
                if done.returncode != 0 or not raw.exists():
                    print(f"FAIL {name} in {simulator}: exit code {done.returncode}\n{done.stdout[-500:]}{done.stderr[-500:]}")
                    failed += 1
                    continue
                numbers = taken(name, rawfile.read(raw))
            whole = {"netlist": f"{name}.cir", "program": simulator, "version": versions[simulator],
                     "command": " ".join(command) + (", with 'set ngbehavior=psa' in .spiceinit" if simulator == "ngspice" else ""),
                     "numbers": numbers}
            (REFERENCE / f"{name}.{simulator}.json").write_text(json.dumps(whole, indent=1) + "\n")
            print(f"written: {name}.{simulator}.json")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
