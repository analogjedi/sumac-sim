# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Reader for SPICE3 raw files as written by ngspice, Xyce and Sumac."""
from array import array
import sys


class Plot:
    """One analysis: an axis (time, frequency, swept value) and named signals.

    `data[name]` is an array of floats, or of complex numbers for AC.  Names are
    normalised so that the same node has the same name from every simulator.
    `heading` is the title of the netlist, which Sumac ends with the values of
    the step where a netlist is swept: `amplifier [step 2 of 6: rx=2000 temp=27]`.
    """

    def __init__(self, title, names, columns, heading=""):
        self.title = title
        self.heading = heading
        self.names = names
        self.axis = columns[0]
        self.data = dict(zip(names[1:], columns[1:]))


def normalise(name):
    """v(out), OUT and V(X1:A) become out, out and x1.a; currents i(vsource)."""
    n = name.strip().lower().replace(":", ".")
    if n.endswith("#branch"):
        return f"i({n[:-7]})"
    if n.startswith("v(") and n.endswith(")"):
        return n[2:-1]
    return n


def read(path):
    """All plots in the file, in order."""
    with open(path, "rb") as f:
        buf = f.read()
    pos, plots = 0, []

    def line():
        nonlocal pos
        end = buf.find(b"\n", pos)
        if end < 0:
            end = len(buf)
        text = buf[pos:end].decode("latin-1").rstrip("\r")
        pos = end + 1
        return text

    title = ""
    while pos < len(buf):
        head, names = {}, []
        while pos < len(buf):
            text = line()
            key, _, value = text.partition(":")
            key = key.strip().lower()
            if key == "variables" and not value.strip():
                for _ in range(int(head["no. variables"])):
                    names.append(normalise(line().split()[1]))
            elif key in ("values", "binary"):
                break
            elif key:
                head[key] = value.strip()
        else:
            break
        title = head.get("plotname", title)
        nvar, npoint = int(head["no. variables"]), int(head["no. points"])
        cplx = "complex" in head.get("flags", "").lower()
        width = 2 if cplx else 1
        total = nvar * npoint * width
        values = array("d")
        if key == "binary":
            values.frombytes(buf[pos:pos + 8 * total])
            if sys.byteorder == "big":
                values.byteswap()
            pos += 8 * total
        else:
            # Each point is "index value" followed by one value per line.
            per_point = nvar * width + 1
            tokens = []
            while len(tokens) < npoint * per_point and pos < len(buf):
                tokens.extend(line().replace(",", " ").split())
            for p in range(npoint):
                values.extend(float(t) for t in tokens[p * per_point + 1:(p + 1) * per_point])
        if len(values) != total:
            raise ValueError(f"{path}: plot '{title}' is truncated ({len(values)} of {total} numbers)")
        # An operating point, and what is found at one, has no axis; every column is a signal.
        found = title.lower() in ("transfer function", "pole-zero analysis") or title.lower() == "sensitivity analysis" and not cplx
        columns = []
        for v in range(nvar):
            if cplx:
                re = values[2 * v::2 * nvar]
                im = values[2 * v + 1::2 * nvar]
                column = [complex(a, b) for a, b in zip(re, im)]
                if v == 0 and not found:
                    column = array("d", re)
            else:
                column = values[v::nvar]
            columns.append(column)
        if found or title.lower() == "operating point" and names[0] not in ("sweep", "time"):
            names.insert(0, "sweep")
            columns.insert(0, array("d", [0.0] * npoint))
        plots.append(Plot(title, names, columns, head.get("title", "")))
    if not plots:
        raise ValueError(f"{path}: no plot in raw file")
    return plots


def write(path, plotname, names, columns, binary=True):
    """Write one real or complex plot.  Used by the harness's own tests."""
    cplx = any(isinstance(c[0], complex) for c in columns[1:])
    npoint = len(columns[0])
    head = [f"Title: test", f"Plotname: {plotname}", f"Flags: {'complex' if cplx else 'real'}",
            f"No. Variables: {len(names)}", f"No. Points: {npoint}", "Variables:"]
    head += [f"\t{i}\t{n}\tvoltage" for i, n in enumerate(names)]
    with open(path, "wb") as f:
        f.write(("\n".join(head) + ("\nBinary:\n" if binary else "\nValues:\n")).encode())
        for p in range(npoint):
            row = []
            for c in columns:
                z = complex(c[p])
                row.append([z.real, z.imag] if cplx else [z.real])
            if binary:
                f.write(array("d", [v for cell in row for v in cell]).tobytes())
            else:
                cells = [",".join(repr(v) for v in cell) for cell in row]
                f.write((f"{p}\t" + "\n\t".join(cells) + "\n").encode())
