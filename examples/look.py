#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Look at a raw file without a viewer.

    python3 examples/look.py FILE.raw             a table: first, lowest, highest and last value of every signal,
                                                  and the period of those that swing until the end
    python3 examples/look.py FILE.raw SIGNAL      a picture of one signal, in letters
    python3 examples/look.py FILE.raw SIGNAL X    its value at one time, frequency or temperature

The names are those of the table: out for v(out), i(v1) for the current through v1. X may be written as 1.5u.
The results of an AC analysis are complex numbers: the table and the picture show their magnitude.
Where the netlist sweeps something, each step has plots of its own, and they are shown one after the other.
It needs nothing but Python 3.
"""

import cmath
import math
import os
import re
import sys

# The reader of raw files that the tests use as well.
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "tests", "referee"))
sys.dont_write_bytecode = True

import rawfile  # noqa: E402

WIDTH, HEIGHT = 72, 16
SUFFIXES = {"meg": 1e6, "t": 1e12, "g": 1e9, "k": 1e3, "m": 1e-3, "u": 1e-6, "n": 1e-9, "p": 1e-12, "f": 1e-15}


def number(text):
    for suffix, scale in SUFFIXES.items():
        if text.lower().endswith(suffix):
            return float(text[: -len(suffix)]) * scale
    return float(text)


def real(values):
    return [abs(v) if isinstance(v, complex) else v for v in values]


def value_at(x, y, where):
    """On the straight line between two rows, or None outside the plot."""
    for k in range(1, len(x)):
        a, b = x[k - 1], x[k]
        if a <= where <= b or b <= where <= a:
            return y[k] if a == b else y[k - 1] + (y[k] - y[k - 1]) * (where - a) / (b - a)
    return None


def period(x, y):
    """The time between the last two crossings of the middle on the way up, or None if the
    last quarter of the run has fewer than three."""
    late = next(k for k in range(len(x)) if x[k] >= x[0] + 0.75 * (x[-1] - x[0]))
    whole = max(y) - min(y)
    x, y = x[late:], y[late:]
    if max(y) - min(y) <= whole / 100:
        return None  # at rest, but for the last digits
    middle = (min(y) + max(y)) / 2
    up = [
        x[k - 1] + (x[k] - x[k - 1]) * (middle - y[k - 1]) / (y[k] - y[k - 1])
        for k in range(1, len(y))
        if y[k - 1] < middle <= y[k]
    ]
    return up[-1] - up[-2] if len(up) > 2 else None


def table(plot):
    names = plot.names[1:]
    wide = max(map(len, names))
    print(f"  {'':{wide}} {'first':>12} {'lowest':>12} {'highest':>12} {'last':>12}")
    for name in names:
        y = real(plot.data[name])
        swings = plot.names[0] == "time" and period(plot.axis, y)
        row = " ".join(f"{v:12.6g}" for v in (y[0], min(y), max(y), y[-1]))
        print(f"  {name:{wide}} {row}" + (f"   period {swings:.6g} s" if swings else ""))


def picture(plot, name):
    x, y = list(plot.axis), real(plot.data[name])
    logarithmic = plot.names[0] == "frequency" and x[0] > 0
    if logarithmic:
        x = [math.log(v) for v in x]
    low, high = min(y), max(y)
    if low == high or x[0] == x[-1]:
        print(f"  {name} is {y[0]:.6g} everywhere")
        return
    # The rows and the lines between them, so that a narrow pulse is seen as well.
    columns = [[] for _ in range(WIDTH)]
    for k in range(1, len(x)):
        (a, ya), (b, yb) = sorted(((x[j] - x[0]) / (x[-1] - x[0]) * (WIDTH - 1), y[j]) for j in (k - 1, k))
        columns[round(a)].append(ya)
        columns[round(b)].append(yb)
        for c in range(math.ceil(a), math.floor(b) + 1):
            columns[c].append(ya if a == b else ya + (yb - ya) * (c - a) / (b - a))
    rows = [[" "] * WIDTH for _ in range(HEIGHT)]
    for c, values in enumerate(columns):
        bottom, top = (round((v - low) / (high - low) * (HEIGHT - 1)) for v in (min(values), max(values)))
        for r in range(bottom, top + 1):
            rows[HEIGHT - 1 - r][c] = "*"
    for r, row in enumerate(rows):
        label = {0: f"{high:.6g}", HEIGHT - 1: f"{low:.6g}"}.get(r, "")
        print(f"{label:>12} |{''.join(row).rstrip()}")
    left, right = f"{plot.axis[0]:g}", f"{plot.axis[-1]:g}"
    middle = plot.names[0] + (", logarithmic" if logarithmic else "")
    print(f"{'':12} +{'-' * WIDTH}\n{'':14}{left}{middle:^{WIDTH - len(left) - len(right)}}{right}")


def title(plot):
    """The kind of analysis, and in a sweep the values of the step."""
    step = re.search(r"\[(step \d+ of \d+: .*)\]$", plot.heading)
    return f"{plot.title}, {step[1]}" if step else plot.title


def main(file, signal=None, where=None):
    plots = rawfile.read(file)
    signal = signal and rawfile.normalise(signal)
    if signal and not any(signal in p.data for p in plots):
        raise ValueError(f"no signal '{signal}'; there are {', '.join(sorted({n for p in plots for n in p.data}))}")
    found = False
    for plot in plots:
        x = plot.axis
        if signal and signal not in plot.data:
            continue
        if where is not None:
            v = value_at(x, plot.data[signal], number(where))
            if v is not None:
                found = True
                phase = f", {math.degrees(cmath.phase(v)):.3f} degrees" if isinstance(v, complex) else ""
                print(f"{title(plot)}: {signal} is {abs(v) if phase else v:.6g}{phase} at {plot.names[0]} {number(where):g}")
        elif len(x) == 1:
            # An operating point, or the noise over all frequencies: nothing to draw.
            print(f"{title(plot)}:")
            for name, v in ([] if plot.names[0] == "sweep" else [(plot.names[0], x)]) + list(plot.data.items()):
                if signal in (None, name):
                    print(f"  {name} {real(v)[0]:.6g}")
        else:
            print(f"{title(plot)}: {len(x)} rows, {plot.names[0]} from {x[0]:g} to {x[-1]:g}")
            picture(plot, signal) if signal else table(plot)
    if where is not None and not found:
        raise ValueError(f"no plot with '{signal}' has a row on both sides of {where}")


if __name__ == "__main__":
    if not 2 <= len(sys.argv) <= 4 or sys.argv[1] in ("-h", "--help"):
        raise SystemExit(__doc__)
    try:
        main(*sys.argv[1:])
    except (OSError, ValueError) as e:
        raise SystemExit(f"error: {e}")
