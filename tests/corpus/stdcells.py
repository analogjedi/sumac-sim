#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Builds the standard cell netlist that open_pdks would install, from the
cell netlists of google/skywater-pdk-libs-sky130_fd_sc_*, for testbenches that
include it.  Sizes are written `w=650000u` there, meaning 0.65 um under the
kit's `scale=1u`.  Only subcircuit cards are copied; anything else is refused.

    python3 -I tests/corpus/stdcells.py DOWNLOAD OUTPUT
"""
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from clean import FORBIDDEN, Refused, logical_lines  # noqa: E402


def size(match):
    return f"{match.group(1)}={float(match.group(2)) / 1e6:.9g}"


def main(download, output):
    out = []
    for cell in sorted(Path(download).glob("cells/*/*.spice")):
        if cell.is_symlink() or cell.name.count(".") != 1:
            continue
        lines = logical_lines(cell.read_text(errors="replace"))
        if not lines or not lines[0].lower().startswith(".subckt"):
            continue
        # Antenna diodes would need open_pdks' device form.
        if any("sky130_fd_pr__diode" in line for line in lines):
            continue
        for line in lines:
            word = line.split()[0].lower()
            if FORBIDDEN.search(line) or not (word in (".subckt", ".ends") or word[0] in "xrcdm"):
                raise Refused(f"{cell.name}: {line[:80]}")
            out.append(re.sub(r"\b([wl])=([0-9.e+]+)u\b", size, line))
    Path(output).write_text("\n".join(out) + "\n")
    print(f"{sum(l.startswith('.subckt') for l in out)} cells")


if __name__ == "__main__":
    main(*sys.argv[1:3])
