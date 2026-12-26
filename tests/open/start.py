#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Judge how transient analyses start where the DC equations leave something open.

    tests/open/start.py [--count N] [--seed N] [--jobs N] [--keep DIR] SUMAC

These are the random circuits of open.py without their controlled sources, so that nothing
grows by itself.  Where such a circuit has a steady state, it starts there and nothing may
move.  Where it has none, the charge of an island or the flux of a ring grows from zero as
the sources feed it: in proportion to the time from the first moment on.  Exit status 1 if
one answer is wrong.
"""
import argparse
import concurrent.futures
import random
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "referee")]
import exact  # noqa: E402
import open as judge  # noqa: E402
import rawfile  # noqa: E402

# Nothing moves by more than this part of the largest voltage or current, and no charge or
# flux is off by more than this part of what adds up to it, or of what a millivolt or a
# milliampere makes.
STILL = 1e-5
EXACT = 1e-6


def farthest(circuit, x, data):
    """What moves most in a circuit that is at rest in `x`."""
    names = circuit.nodes + [f"i({b})" for b in circuit.branches]
    n, found = len(circuit.nodes), (0.0, "nothing moves")
    for group in (range(n), range(n, len(names))):
        largest = max((abs(float(x[k])) for k in group), default=0.0) or 1.0
        for k in group:
            way = max(abs(float(v) - float(x[k])) for v in data[names[k]])
            found = max(found, (way / largest, f"{names[k]} moves by {way:.3g} from {float(x[k]):.6g}"))
    return found


def strangest(circuit, times, data):
    """The law whose charge or flux is farthest from what the sources have fed."""
    names, found = circuit.nodes + [f"i({b})" for b in circuit.branches], (0.0, "all grow as they are fed")
    for z, left in circuit.combined:
        law = [(names[k], float(a)) for k, a in enumerate(exact.times(z, circuit.c, circuit.size)) if a]
        terms = [[a * float(data[name][i]) for name, a in law] for i in range(len(times))]
        largest = max(max(sum(map(abs, t)) for t in terms), 1e-3 * max(abs(a) for _, a in law))
        for t, parts in zip(times, terms):
            fed = -float(left) * t
            wrong = abs(sum(parts) - fed)
            found = max(found, (wrong / largest, f"at {t:.6g} s {sum(parts):.6g} instead of {fed:.6g} in {dict(law)}"))
    return found


def one(program, seed, folder):
    elements = [e for e in judge.random_circuit(random.Random(seed)) if e[0][0] not in "efgh"]
    if judge.field(elements) <= 0:
        return seed, "impossible", "right", ""
    circuit = exact.Circuit(elements)
    kind, answer = judge.expected(circuit)
    if kind == "refused" or not circuit.nodes:
        return seed, kind, "right", ""
    largest = lambda what: max((e[3] for e in elements if e[0][0] == what), default=1.0)
    stop = 20.0 * largest("r") * largest("c")
    deck, raw = folder / f"{seed}.cir", folder / f"{seed}.raw"
    deck.write_text(exact.deck(elements, f".tran {stop / 50.0:.3g} {stop:.6g}"))
    # A row within a step is there for what sources have delivered. Nothing was solved there, and
    # a charge that several nodes share is off by about the tolerance in it.
    done = subprocess.run([str(program), "run", str(deck), "--raw", str(raw), "--points-only", "--threads", "1"],
                          capture_output=True, text=True, timeout=60)
    if ("no steady state" in done.stderr) != (kind == "unsteady"):
        return seed, kind, "WRONG", done.stderr
    if done.returncode:
        # That it stops somewhere on its way is no matter of the start.
        begun = done.returncode == 1 and raw.exists() and len(rawfile.read(str(raw))[0].axis) > 1
        return seed, kind, "stopped" if begun else "WRONG", done.stderr
    plot = rawfile.read(str(raw))[0]
    if kind == "solved":
        wrong, why = farthest(circuit, answer, plot.data)
        return seed, kind, "right" if wrong <= STILL else "WRONG", why
    wrong, why = strangest(circuit, [float(t) for t in plot.axis], plot.data)
    return seed, kind, "right" if wrong <= EXACT else "WRONG", why


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--count", type=int, default=1000, help="number of circuits")
    parser.add_argument("--seed", type=int, default=1, help="that of the first; the others follow")
    parser.add_argument("--jobs", type=int, default=3)
    parser.add_argument("--keep", type=Path, help="where to leave the decks")
    parser.add_argument("sumac", type=Path)
    args = parser.parse_args()
    table = {}
    with tempfile.TemporaryDirectory() as scratch:
        folder = args.keep or Path(scratch)
        folder.mkdir(parents=True, exist_ok=True)
        with concurrent.futures.ProcessPoolExecutor(args.jobs) as pool:
            seeds = range(args.seed, args.seed + args.count)
            for seed, kind, verdict, why in pool.map(one, [args.sumac] * args.count, seeds, [folder] * args.count, chunksize=20):
                table[kind, verdict] = table.get((kind, verdict), 0) + 1
                if verdict != "right":
                    print(f"{verdict} {seed} ({kind}): {why.strip()[:600]}")
    for (kind, verdict), count in sorted(table.items()):
        print(f"{kind:10} {verdict:8} {count:6}")
    wrong = sum(count for (_, verdict), count in table.items() if verdict == "WRONG")
    print(f"{args.count} circuits, {wrong} wrong")
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
