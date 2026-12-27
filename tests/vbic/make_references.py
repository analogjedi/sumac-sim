#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Computes the stored results of circuits.py with ngspice 47.

    make_references.py --ngspice PROGRAM [NAME ...]

Every analysis runs by itself, because ngspice 47 changes some things from one analysis to the
next, with the options in the netlist.  Of a transient about 400 of ngspice's own points are kept.
"""
import argparse
import json
import shutil
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
from circuits import ALONE, CIRCUITS, REFERENCES, execute, names, split  # noqa: E402

KEPT = 400


def number(x):
    """Ten digits: a hundred thousand times finer than what is asked of a comparison."""
    return [number(x.real), number(x.imag)] if isinstance(x, complex) else float(f"{x:.10g}")


def compute(ngspice, name):
    body, asked = split((CIRCUITS / f"{name}.cir").read_text())
    found = []
    for analysis in asked:
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            shutil.copy(CIRCUITS / "cards.inc", folder)
            # With .save ngspice keeps nothing of a noise analysis and refuses it.
            lines = [x for x in body.splitlines() if not (analysis.startswith(".noise") and x.startswith(".save"))]
            (folder / "deck.cir").write_text("\n".join([*lines, analysis, ".end", ""]))
            plot = execute([ngspice, "-b", "-r", "out.raw", "deck.cir"], folder, "out.raw")[0]
        every = max(1, len(plot.axis) // KEPT) if analysis.startswith(".tran") else 1
        rows = sorted({*range(0, len(plot.axis), every), len(plot.axis) - 1})
        pick = lambda values: [number(values[k]) for k in rows]
        axis = plot.axis if analysis.startswith((".dc", ".tran")) else [abs(x) for x in plot.axis]
        found.append({"analysis": analysis, "axis": pick(axis), "signals": {n: pick(v) for n, v in plot.data.items()}})
        print(f"{name}, {analysis}: {len(plot.axis)} points, {len(rows)} kept")
    return found


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--ngspice", required=True)
    parser.add_argument("names", nargs="*")
    args = parser.parse_args()
    REFERENCES.mkdir(exist_ok=True)
    for name in args.names or [n for n in names() if n not in ALONE]:
        text = json.dumps(compute(args.ngspice, name), separators=(",", ":")).replace('},{"analysis"', '},\n{"analysis"')
        (REFERENCES / f"{name}.json").write_text(text + "\n")


if __name__ == "__main__":
    main()
