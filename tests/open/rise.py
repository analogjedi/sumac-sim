#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Judge the operating points of circuits that are not linear and leave something open,
such as floating gates: they must be what a slow rise of all sources from zero leads to.

    tests/open/rise.py [--count N] [--seed N] [--jobs N] [--ngspice PROGRAM] [--keep DIR] SUMAC

Random circuits with transistors, junctions, switches and charges given by expressions run
four times: for the operating point; from the empty circuit, with all sources rising slowly
from zero; from the operating point with all sources at rest, where nothing may move; and
with sources that swing and come back, where every charge must come back, too.  With
--ngspice, that program makes the slow rise as well.  Exit status 1 if anything differs.
"""
import argparse
import concurrent.futures
import random
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "referee"))
import rawfile  # noqa: E402

# The rise takes a millisecond, and no time constant is above a few microseconds.
RISE = 1e-3
# ngspice takes it for a charge that flows in at the start.
CONSTANT = "+3e-15"
MODELS = {
    "n4": "nmos level=54 version=4.5 tnoimod=1 toxe=2n vth0=0.4 cgso=2e-10 cgdo=2e-10",
    "p4": "pmos level=54 version=4.5 tnoimod=1 toxe=2n vth0=-0.4 cgso=2e-10 cgdo=2e-10",
    "n3": "nmos level=49 version=3.2 tox=4n vth0=0.45 k1=0.5 k2=0 capmod=3 cgso=2e-10 cgdo=2e-10",
    "p3": "pmos level=49 version=3.2 tox=4n vth0=-0.45 k1=0.5 k2=0 capmod=3 cgso=2e-10 cgdo=2e-10",
    "d": "d is=1e-15 cjo=20f vj=0.7 m=0.4 rs=10 tt=10p",
    "s": "sw vt=0.6 vh=0 ron=1k roff=1meg",
}


def random_circuit(r):
    """Cards without sources, and the sources as (name, node, volts).  Nodes: `s` held by a
    source, `d` behind a resistor, `f` floating.  What floats has nothing but charge."""
    held = [f"s{k}" for k in range(r.randint(1, 3))]
    driven = [f"d{k}" for k in range(r.randint(1, 4))]
    floating = [f"f{k}" for k in range(r.randint(1, 4))]
    sources = [(f"v{n}", n, r.choice([1.8, 1.8, 1.2, 0.9, 0.5, -0.4])) for n in held]
    solid = held + driven + ["0"]
    cards, count = [], [0]

    def add(kind, text):
        count[0] += 1
        cards.append(f"{kind}{count[0]} {text}")

    def model(name, more=""):
        # ngspice 47 mixes up the parameters of BSIM3 devices of several sizes that share a
        # model, so each device has its own.
        cards.append(f".model {name}_{count[0]} {MODELS[name]}{more}")

    farad = lambda: r.choice([1, 2, 5, 10, 50]) * r.choice([1e-16, 1e-15, 1e-14])
    for d in driven:
        add("r", f"{d} {r.choice(held)} {r.choice(['1k', '5k', '20k', '100k'])}")
    for _ in range(r.randint(1, 5)):
        kind = r.choice("np")
        bulk = "0" if kind == "n" else held[0]
        if kind == "p" and sources[0][2] < 1.0:
            continue
        gate = r.choice(floating * 3 + solid)
        name, size = kind + r.choice("34"), f"w={r.choice([1, 2, 10])}u l={r.choice([0.15, 0.5, 1])}u"
        size += r.choice(["", "", " m=3"])
        add("m", f"{r.choice(driven)} {gate} {bulk} {bulk} {name}_{count[0] + 1} {size}")
        # Nodes inside the device: behind the resistance of the gate, and around the body.
        inside = [" rgatemod=3 rshg=10 xrcrg1=12", " rbodymod=1", " rdsmod=1", " rgatemod=3 rbodymod=1 rdsmod=1"]
        model(name, r.choice(["", "", *inside]) if name[1] == "4" else "")
    for f in floating:
        add("c", f"{f} {r.choice(solid)} {farad():.3g}")
    for _ in range(r.randint(1, 5)):
        a, b = r.sample(floating + solid, 2)
        add("c", f"{a} {b} {farad():.3g}")
    for _ in range(r.choice([0, 1, 1, 2])):
        # A junction or a film whose capacitance depends on the voltage.  What a formula
        # gives for no voltage at all is no charge that ever flowed.
        a, b = r.choice(floating), r.choice(solid)
        v = f"v({a},{b})"
        form = r.choice([f"({v}+0.1*{v}**2)", f"tanh(2*{v})", f"({v}+{v}**3)"])
        add("c", f"{a} {b} Q='{farad():.3g}*{form}{CONSTANT}'")
    if r.random() < 0.5:
        a, b = r.choice(driven), r.choice(solid)
        if a != b:
            add("d", f"{a} {b} d_{count[0] + 1}")
            model("d")
    if len(floating) > 1 and r.random() < 0.5:
        a, b = r.sample(floating, 2)
        if r.random() < 0.5:
            add("r", f"{a} {b} {r.choice(['1k', '1meg'])}")
        else:
            add("s", f"{a} {b} {r.choice(held)} 0 s_{count[0] + 1}")
            model("s")
    if r.random() < 0.4:
        # Coils in parallel: the flux tells how the current divides.
        a, b = r.choice(driven), r.choice(["0", held[0]])
        for _ in range(2):
            add("l", f"{a} {b} {r.choice(['1u', '2u', '5u'])}")
        coils = [c.split()[0] for c in cards[-2:]]
        if r.random() < 0.5:
            add("k", f"{coils[0]} {coils[1]} {r.choice([0.3, 0.9, -0.5])}")
    return cards, sources


def deck(cards, sources, shape, *analysis):
    lines = ["open circuit", *cards]
    lines += [f"{name} {node} 0 {shape(volts)}" for name, node, volts in sources]
    return "\n".join([*lines, *analysis, ".end", ""])


def simulate(command, folder, name, text):
    path, raw = folder / f"{name}.cir", folder / f"{name}.raw"
    path.write_text(text)
    raw.unlink(missing_ok=True)
    ngspice = "ngspice" in Path(command[0]).name
    call = [*command, "-b", "-r", raw.name, path.name] if ngspice else \
        [*command, "run", path.name, "--raw", raw.name, "--threads", "1", "--reltol", "1e-6"]
    try:
        done = subprocess.run(call, capture_output=True, text=True, timeout=30, stdin=subprocess.DEVNULL, cwd=folder)
    except subprocess.TimeoutExpired:
        return None, "took too long"
    if not raw.exists() or not ngspice and done.returncode:
        return None, done.stderr or done.stdout
    return rawfile.read(str(raw))[-1], done.stderr


def worst(plot, point, reference):
    """The largest difference between a point of a plot and other values, in volts, and where."""
    nodes = [n for n in reference if not n.startswith("i(") and n in plot.data]
    return max(((abs(plot.data[n][point] - reference[n]), n) for n in nodes), default=(0.0, ""))


def one(sumac, ngspice, seed, folder):
    r = random.Random(seed)
    cards, sources = random_circuit(r)
    options = ".option reltol=1e-6 abstol=1e-15 chgtol=1e-19"
    dc = lambda v: f"dc {v}"
    found = []

    def rests(*cards_too):
        op, said = simulate([sumac], folder, f"{seed}.op", deck(cards, sources, dc, *cards_too, ".op"))
        return op and {n: float(v[0]) for n, v in op.data.items()}, said

    x, said = rests()
    if x is None:
        return seed, "no operating point: " + said.strip()[:300], found
    if "no direct current reaches" not in said:
        return seed, "no note about an island", found
    ramp = lambda v: f"pwl(0 0 {RISE} {v})"
    analysis = f".tran {RISE / 200} {1.1 * RISE} uic"
    rise = deck(cards, sources, ramp, options, analysis)
    theirs = deck([c.replace(CONSTANT, "") for c in cards], sources, ramp, options, analysis)
    still = deck(cards, sources, dc, f".tran {RISE / 200} {RISE}")
    swing = lambda v: f"dc {v} pwl(0 {v} 1u {0.3 * v} 3u {1.2 * v} 5u {-0.2 * v} 8u {v})"
    back = deck(cards, sources, swing, ".tran 50n 40u")
    # An operating point need not be better than the tolerance of 1e-6, and may move by what
    # that leaves.
    for name, text, program, tolerance in (
        ("rise", rise, [sumac], 1e-4),
        ("still", still, [sumac], 1e-6),
        ("back", back, [sumac], 1e-4),
        ("ngspice", theirs, [ngspice], 1e-3),
    ):
        if program[0]:
            plot, said = simulate(program, folder, f"{seed}.{name}", text)
            if name == "ngspice" and (plot is None or plot.axis[-1] < RISE):
                found.append(("ngspice gave up", 0.0, ""))
                continue
            if plot is None:
                found.append((name, float("inf"), "stopped: " + said.strip()[:200]))
                continue
            points = range(len(plot.axis)) if name == "still" else [-1]
            difference, node = max(worst(plot, k, x) for k in points)
            if difference > tolerance and name != "still":
                # A circuit that can rest in two states must have another one there.
                guess = " ".join(f"v({n})={v[-1]:.9g}" for n, v in plot.data.items() if not n.startswith("i(") and n in x)
                other, _ = rests(f".nodeset {guess}")
                if other and worst(plot, -1, other)[0] < tolerance:
                    found.append(("another state", 0.0, ""))
                    continue
            wrong = f"v({node}) is {difference:.3g} V beside {x[node]:.9g} V" if difference > tolerance else ""
            found.append((name, difference, wrong))
    return seed, "", found


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--count", type=int, default=100, help="number of circuits")
    parser.add_argument("--seed", type=int, default=1, help="that of the first; the others follow")
    parser.add_argument("--jobs", type=int, default=3)
    parser.add_argument("--ngspice", help="a program that makes the slow rise as well")
    parser.add_argument("--keep", type=Path, help="where to leave the decks")
    parser.add_argument("sumac")
    args = parser.parse_args()
    args.sumac = str(Path(args.sumac).resolve())
    bad, largest, count = 0, {}, {}
    with tempfile.TemporaryDirectory() as scratch:
        folder = args.keep or Path(scratch)
        folder.mkdir(parents=True, exist_ok=True)
        with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
            seeds = range(args.seed, args.seed + args.count)
            for seed, why, found in pool.map(lambda s: one(args.sumac, args.ngspice, s, folder), seeds):
                wrong = [f"{name}: {text}" for name, _, text in found if text]
                if why or wrong:
                    bad += 1
                    print(f"WRONG {seed}: {why}{'; '.join(wrong)}")
                for name, difference, _ in found:
                    if difference < float("inf"):
                        largest[name] = max(largest.get(name, 0.0), difference)
                        count[name] = count.get(name, 0) + 1
    for name, difference in sorted(largest.items()):
        print(f"{name:16} {count[name]:5}  differs by at most {difference:.3g} V")
    print(f"{args.count} circuits, {bad} wrong")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
