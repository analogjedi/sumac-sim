#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""The time of a flip-flop of 18 VBIC transistors, against ngspice.

    speed.py --ngspice PROGRAM [--runs N] [--work DIR] PROGRAM [PROGRAM ...]

Two netlists of speed/: transistors at the temperature of the circuit, and transistors that heat
themselves.  Both make some 40,000 time points of at most 0.1 ps at reltol 1e-3.  The programs take
turns, with one thread each, and the best run of each counts: processor time, and the time that
passed.  The machine should have nothing else to do.  Both must agree on what the flip-flop does.
Exit status 0 if none of our programs is slower than ngspice.
"""
import argparse
import os
import resource
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "referee"))
import rawfile  # noqa: E402

DECKS = ("flipflop", "flipflop_heat")
LIMIT = 300                 # seconds for one run


def run(command, folder):
    """Processor seconds, seconds and the plot of one run."""
    raw = folder / "out.raw"
    raw.unlink(missing_ok=True)
    before, started = resource.getrusage(resource.RUSAGE_CHILDREN), time.perf_counter()
    done = subprocess.run(command, cwd=folder, capture_output=True, text=True, timeout=LIMIT)
    passed, after = time.perf_counter() - started, resource.getrusage(resource.RUSAGE_CHILDREN)
    if done.returncode or not raw.exists():
        sys.exit(f"{command[0]}: {(done.stderr or done.stdout)[-300:]}")
    return after.ru_utime + after.ru_stime - before.ru_utime - before.ru_stime, passed, rawfile.read(raw)[0]


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--ngspice", required=True)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--work", type=Path, default=Path(tempfile.gettempdir()))
    parser.add_argument("programs", nargs="+", type=lambda p: str(Path(p).resolve()))
    args = parser.parse_args()
    args.work.mkdir(parents=True, exist_ok=True)
    print(f"load of the machine at the start: {os.getloadavg()[0]:.1f}")
    slower = False
    for deck in DECKS:
        path = HERE / "speed" / f"{deck}.cir"
        commands = {args.ngspice: [args.ngspice, "-b", "-r", "out.raw", str(path)]}
        for program in args.programs:
            commands[program] = [program, "run", str(path), "--raw", "out.raw", "--threads", "1", "--quiet"]
        times = {program: [] for program in commands}
        ends = {}
        with tempfile.TemporaryDirectory(dir=args.work) as folder:
            for _ in range(args.runs):
                for program, command in commands.items():
                    used, passed, plot = run(command, Path(folder))
                    times[program].append((used, passed))
                    ends[program] = len(plot.axis), plot.data["sp"][-1] - plot.data["sn"][-1]
        best = {program: [min(t[k] for t in all_runs) for k in (0, 1)] for program, all_runs in times.items()}
        for program, (used, passed) in best.items():
            count, end = ends[program]
            print(f"{deck}, {program}: {used:.2f} s of processor time, {passed:.2f} s, {count} points, "
                  f"{used / best[args.ngspice][0]:.2f} of ngspice")
            slower |= used > best[args.ngspice][0]
            if abs(end - ends[args.ngspice][1]) > 0.005:
                sys.exit(f"{program} ends at {end} V between the outputs, ngspice at {ends[args.ngspice][1]} V")
    return 1 if slower else 0


if __name__ == "__main__":
    sys.exit(main())
