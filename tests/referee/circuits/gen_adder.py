# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Netlist generator for the scaling circuits: rows of 4-bit ripple-carry adders.

Each full adder is the 28-transistor mirror adder.  Every adder adds 1111 and
0000 while its carry input toggles, so the carry ripples through all bits and
every gate switches.  Four carry clocks, 500 ps apart, keep the blocks from
switching all at once.

The plain rows share nothing but an ideal supply: their matrix falls apart into
one small block per adder, which flatters any solver that notices.  With
parasitics, supply and ground are resistive meshes and the wires are RC ladders
coupled to their neighbours, as a layout extractor writes them, so every
transistor is tied to every other one.
"""
import sys

BITS = 4
TRANSISTORS_PER_ADDER = 28 * BITS


def _cell():
    lines = [".subckt fa a b ci s co vdd vss"]
    count = 0

    def mos(kind, d, g, s):
        nonlocal count
        count += 1
        model, bulk, w = (("pfet_01v8", "vdd", 1.0) if kind == "p" else ("nfet_01v8", "vss", 0.65))
        # Source and drain geometry as in fets.inc, worked out here because one
        # more level of hierarchy would double the subcircuits of a big netlist.
        area, edge = f"{0.29 * w:.6g}", f"{2 * (w + 0.29):.6g}"
        lines.append(f"X{count} {d} {g} {s} {bulk} sky130_fd_pr__{model} w={w} l=0.15 "
                     f"ad={area} as={area} pd={edge} ps={edge}")

    # carry, inverted
    mos("p", "x", "a", "vdd"); mos("p", "x", "b", "vdd"); mos("p", "cob", "ci", "x")
    mos("p", "y", "a", "vdd"); mos("p", "cob", "b", "y")
    mos("n", "cob", "ci", "z"); mos("n", "z", "a", "vss"); mos("n", "z", "b", "vss")
    mos("n", "cob", "a", "w"); mos("n", "w", "b", "vss")
    # sum, inverted
    for pin in ("a", "b", "ci"):
        mos("p", "u", pin, "vdd")
    mos("p", "sb", "cob", "u")
    mos("p", "v1", "a", "vdd"); mos("p", "v2", "b", "v1"); mos("p", "sb", "ci", "v2")
    mos("n", "sb", "cob", "t")
    for pin in ("a", "b", "ci"):
        mos("n", "t", pin, "vss")
    mos("n", "sb", "a", "r1"); mos("n", "r1", "b", "r2"); mos("n", "r2", "ci", "vss")
    # output inverters
    mos("p", "co", "cob", "vdd"); mos("n", "co", "cob", "vss")
    mos("p", "s", "sb", "vdd"); mos("n", "s", "sb", "vss")
    lines.append(".ends fa")
    assert count == 28
    return lines


def _head(adders, note):
    total = adders * TRANSISTORS_PER_ADDER
    out = [f"* {adders} 4-bit ripple-carry adders, {total} transistors, 1.8 V{note}.",
           "* Expect: each carry edge to reach cout after four carry delays (well",
           "* under 1 ns), sum bits to toggle every 2 ns.",
           '.lib "sky130.lib.spice" tt', *_cell(),
           "Vdd vdd 0 1.8"]
    for k in range(4):
        out.append(f"Vc{k} c{k} 0 pulse(0 1.8 {500 + 500 * k}p 50p 50p 1950p 4n)")
    return out


def _count(transistors):
    """As close to `transistors` MOSFETs as whole adders allow."""
    return max(1, round(transistors / TRANSISTORS_PER_ADDER))


def netlist(transistors):
    adders = _count(transistors)
    out = _head(adders, "") + ["Va va 0 1.8"]
    for n in range(adders):
        carry = f"c{n % 4}"
        for i in range(BITS):
            co = f"co{n}_{i}"
            out.append(f"Xf{n}_{i} va 0 {carry} s{n}_{i} {co} vdd 0 fa")
            carry = co
        out.append(f"Cl{n} {carry} 0 5f")
    out += [".tran 10p 8n", ".end"]
    return "\n".join(out) + "\n"


def extracted(transistors, tiles=3, segments=6):
    """The same adders with supply meshes and wires as a layout has them.

    A cell covers `tiles` x `tiles` mesh points.  The mesh has 2 ohm between
    points and 2 fF of supply decoupling at each; the supply enters at the four
    corners through 1 ohm.  A wire has `segments` pieces of 60 ohm and 0.4 fF,
    each with 0.15 fF to the wire next to it.
    """
    adders = _count(transistors)
    out = _head(adders, ", with mesh and wire parasitics")
    rows, columns = adders * tiles, BITS * tiles

    def point(rail, r, c):
        return f"{rail}{r}_{c}"

    for rail in ("p", "g"):
        for r in range(rows):
            for c in range(columns):
                if c + 1 < columns:
                    out.append(f"R{rail}h{r}_{c} {point(rail, r, c)} {point(rail, r, c + 1)} 2")
                if r + 1 < rows:
                    out.append(f"R{rail}v{r}_{c} {point(rail, r, c)} {point(rail, r + 1, c)} 2")
        for k, (r, c) in enumerate(((0, 0), (0, columns - 1), (rows - 1, 0), (rows - 1, columns - 1))):
            out.append(f"R{rail}c{k} {point(rail, r, c)} {'vdd' if rail == 'p' else '0'} 1")
    for r in range(rows):
        for c in range(columns):
            out.append(f"Cd{r}_{c} {point('p', r, c)} {point('g', r, c)} 2f")

    def wire(name, start, end, beside):
        """An RC ladder from start to end; `beside` names the wire it runs along."""
        here = start
        for k in range(segments):
            after = end if k == segments - 1 else f"{name}_{k}"
            out.append(f"R{name}_{k} {here} {after} 60")
            out.append(f"C{name}_{k} {after} 0 0.4f")
            if beside and k < segments - 1:
                out.append(f"Cx{name}_{k} {after} {beside}_{k} 0.15f")
            here = after

    middle = tiles // 2
    for n in range(adders):
        carry = f"c{n % 4}"
        for i in range(BITS):
            p, g = (point(rail, n * tiles + middle, i * tiles + middle) for rail in ("p", "g"))
            # Inputs tied to the cell's own rails, as in a real tie-off.
            out.append(f"Xf{n}_{i} {p} {g} ci{n}_{i} sx{n}_{i} cx{n}_{i} {p} {g} fa")
            above = f"w{n - 1}_{i}" if n else None
            wire(f"w{n}_{i}", carry, f"ci{n}_{i}", above)
            wire(f"q{n}_{i}", f"sx{n}_{i}", f"s{n}_{i}", f"w{n}_{i}")
            carry = f"cx{n}_{i}"
        wire(f"w{n}_{BITS}", carry, f"co{n}_{BITS - 1}", f"w{n - 1}_{BITS}" if n else None)
        out.append(f"Cl{n} co{n}_{BITS - 1} 0 5f")
    out += [".tran 10p 8n", ".end"]
    return "\n".join(out) + "\n"


if __name__ == "__main__":
    size = int(sys.argv[1])
    sys.stdout.write(extracted(size) if "extracted" in sys.argv[2:] else netlist(size))
