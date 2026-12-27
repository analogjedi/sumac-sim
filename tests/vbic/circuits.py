#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Eleven circuits with VBIC transistors, against stored results of ngspice 47.

    circuits.py [--work DIR] [-j N] [--only TEXT] PROGRAM

The circuits are in circuits/, five of our own and six that ask what ngspice's own tests of the
model ask (an amplifier, Gummel curves of a pnp, output curves, a differential amplifier, five
temperatures, noise).  make_references.py computed the results in references/.  Limits: 1e-4 of
the value in DC and AC, 1e-3 of the swing in a transient, 1e-3 of a noise density.

Three things are judged without ngspice, because it has them wrong or not at all:
  - gummel.cir and diffamp.cir, for which ngspice 47 finds no operating point where a pnp has an
    excess phase: the pnp's curves have to be those of the npn that is the same turned round
    (1e-12), and exchanging the two inputs has to exchange the outputs (1e-9);
  - the stage that heats itself away from 27 C, where ngspice applies the temperature laws twice:
    the rise is the thermal resistance times the power, and the currents are those of a cold
    transistor at that temperature;
  - its small signals, in which ngspice has the heat with the wrong sign: at 1 Hz they are the
    slopes of the DC curves.

Every circuit has to give the same bits with 1, 4 and 16 threads.

Prints one line per comparison and the number of those that pass.  Exit status 0 if all do.
"""
import argparse
import json
import re
import shutil
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "referee"))
import rawfile  # noqa: E402

CIRCUITS, REFERENCES = HERE / "circuits", HERE / "references"
# Seconds after which a run is given up. The slowest takes about one.
LIMIT = 600
# Largest differences that pass, by the kind of analysis.
LIMITS = {".op": 1e-4, ".dc": 1e-4, ".ac": 1e-4, ".noise": 1e-3, ".tran": 1e-3}
# A value this small beside the largest of its curve is judged by that one: where a current changes its sign.
NOTHING = 1e-6


def split(text):
    """A netlist without its analyses, and these."""
    lines = text.splitlines()
    asked = [line for line in lines if line.split()[:1] and line.split()[0] in LIMITS]
    return "\n".join(line for line in lines if line not in asked and line != ".end"), asked


def execute(command, folder, raw):
    """The plots that a simulator writes."""
    done = subprocess.run(command, cwd=folder, capture_output=True, text=True, errors="replace", timeout=LIMIT)
    path = folder / raw
    if done.returncode or not path.exists() or not path.stat().st_size:
        raise RuntimeError(" ".join((done.stderr or done.stdout).split())[-300:] or "no result")
    plots = rawfile.read(path)
    path.unlink()
    return [p for p in plots if "integrated" not in p.title.lower()]


class Runner:
    """Runs netlists in folders of their own."""

    def __init__(self, program, work):
        self.program, self.work = str(Path(program).resolve()), work

    def run(self, text, threads=1):
        with tempfile.TemporaryDirectory(dir=self.work) as folder:
            folder = Path(folder)
            shutil.copy(CIRCUITS / "cards.inc", folder)
            (folder / "deck.cir").write_text(text)
            command = [self.program, "run", "deck.cir", "--raw", "out.raw", "--quiet", "--threads", str(threads)]
            return execute(command, folder, "out.raw")

    def same(self, name):
        """Whether 4 and 16 threads give a circuit's results to the last bit."""
        text = (CIRCUITS / f"{name}.cir").read_text()
        one, *others = ([(p.names, p.axis, p.data) for p in self.run(text, threads)] for threads in (1, 4, 16))
        return "the same bits with 1, 4 and 16 threads", all(o == one for o in others), f"{len(one)} analyses"


def at(axis, values, x, k):
    """The value of a wave at `x`, on a straight line between its points, and where to look next."""
    while k + 2 < len(axis) and axis[k + 1] < x:
        k += 1
    x0, x1 = axis[k], axis[k + 1]
    return values[k] + (values[k + 1] - values[k]) * ((min(max(x, x0), x1) - x0) / (x1 - x0) if x1 > x0 else 0), k


def against(reference, plot):
    """The largest difference from a stored result, in parts of what passes, and where it is."""
    kind = reference["analysis"].split()[0]
    axis, worst, where = reference["axis"], 0.0, "nowhere"
    if kind != ".tran" and len(plot.axis) != len(axis):
        return float("inf"), f"{len(plot.axis)} points instead of {len(axis)}"
    if kind != ".tran" and any(abs(abs(x) - abs(y)) > 1e-9 * abs(x) + 1e-12 for x, y in zip(axis, plot.axis)):
        return float("inf"), "another axis"
    for name, stored in reference["signals"].items():
        want = [complex(*v) for v in stored] if kind == ".ac" else stored
        got = plot.data[name]
        largest = max(map(abs, want))
        swing = max(want) - min(want) if kind == ".tran" else 0
        k = 0
        for i, (x, a) in enumerate(zip(axis, want)):
            if kind == ".tran":
                b, k = at(plot.axis, got, x, k)
            else:
                b = got[i]
            size = swing or max(abs(a), NOTHING * largest)
            off = abs(a - b) / size / LIMITS[kind] if a != b else 0.0
            if not off <= worst:
                worst, where = off, f"{name} at {abs(x):.5g}"
    return worst, where


def stored(name, plots):
    """Every analysis of a circuit against ngspice."""
    references = json.loads((REFERENCES / f"{name}.json").read_text())
    if len(references) != len(plots):
        yield "analyses", False, f"{len(plots)} of {len(references)}"
        return
    for reference, plot in zip(references, plots):
        off, where = against(reference, plot)
        limit = LIMITS[reference["analysis"].split()[0]]
        yield reference["analysis"], off <= 1, f"off by {off * limit:.1e} of {limit:.0e} at most, in {where}"


def alike(plot, pairs, sign, limit):
    """Whether one signal of each pair is `sign` times the other, in every point, to a part of the largest."""
    size = max(abs(v) for pair in pairs for v in plot.data[pair[0]])
    off = max(abs(a - sign * b) for x, y in pairs for a, b in zip(plot.data[x], plot.data[y])) / size
    return off <= limit, f"{len(plot.axis)} points, off by {off:.1e} of {limit:.0e}"


def gummel(runner):
    text = (CIRCUITS / "gummel.cir").read_text()
    plot, = runner.run(text)
    good, said = alike(plot, [("i(vcp)", "i(vcn)"), ("i(vbp)", "i(vbn)")], -1, 1e-12)
    yield "a pnp is an npn turned round", good and len(plot.axis) == 101, said


def diffamp(runner):
    text = (CIRCUITS / "diffamp.cir").read_text()
    points = {".op": 1, ".dc": 41, ".ac": 101}
    asked = split(text)[1]
    plots = runner.run(text)
    if len(plots) != len(asked):
        yield "analyses", False, f"{len(plots)} of {len(asked)}"
    for line, plot in zip(asked, plots):
        good, said = alike(plot, [("p1", "n2"), ("n1", "p2")], 1, 1e-9)
        want = points.get(line.split()[0])
        yield f"{line}, inputs exchanged", good and want in (None, len(plot.axis)), said


def hot(runner):
    """The stage that heats itself, by what must hold at any temperature."""
    body = split((CIRCUITS / "hot.cir").read_text())[0].replace("reltol=1e-6", "reltol=1e-9")
    resistance = float(re.search(r"\brth=(\S+)", (CIRCUITS / "cards.inc").read_text())[1])
    # The card is in a file; a second one with the same numbers and no thermal resistance stands in the netlist.
    card = re.search(r"^\.model hot (.*(?:\n\+.*)*)", (CIRCUITS / "cards.inc").read_text(), re.M)[1]
    cold = body.replace("0 0 dt hot", "0 0 cold dtemp={rise}") + "\n.model cold " + re.sub(r"rth=\S+", "", card)
    cold = cold.replace(" v(dt)", "")
    for temp in (-40, 27, 125):
        plot, = runner.run(f"{body}\n.temp {temp}\n.dc vb 0.75 1.0 0.05\n.end\n")
        value = plot.data
        power = [vc * (3 - vc) / 60 - vb * ib
                 for vc, vb, ib in zip(value["c"], value["b"], value["i(vb)"])]
        off = max(abs(rise / (resistance * p) - 1) for rise, p in zip(value["dt"], power))
        yield f"the rise is the resistance times the power, {temp} C", off <= 1e-6, (
            f"up to {max(value['dt']):.1f} K, off by {off:.1e} of 1e-06")
        worst = 0.0
        for k, rise in enumerate(value["dt"]):
            text = cold.replace("{rise}", repr(rise)).replace("dc 0.85", f"dc {plot.axis[k]!r}")
            other, = runner.run(f"{text}\n.temp {temp}\n.op\n.end\n")
            worst = max([worst, *(abs(value[s][k] / other.data[s][0] - 1) for s in ("i(vcc)", "i(vb)"))])
        yield f"as a cold transistor that is as warm, {temp} C", worst <= 1e-6, f"off by {worst:.1e} of 1e-06"
        step = 1e-5
        slow, = runner.run(f"{body}\n.temp {temp}\n.ac dec 5 1 1g\n.end\n")
        curve, = runner.run(f"{body}\n.temp {temp}\n.dc vb {0.85 - step!r} {0.85 + 1.5 * step!r} {step!r}\n.end\n")
        off = 0.0
        for s in ("c", "dt", "i(vcc)", "i(vb)"):
            slope = (curve.data[s][2] - curve.data[s][0]) / (2 * step)
            off = max(off, abs(slow.data[s][0] / slope - 1))
        yield f"small signals at 1 Hz are slopes, {temp} C", off <= 1e-5, f"off by {off:.1e} of 1e-05"


def judge(name, runner):
    """What there is to say about one circuit: what was compared, whether it passes, and how far it is off."""
    try:
        if name in ALONE:
            return [*ALONE[name](runner), runner.same(name)]
        found = list(stored(name, runner.run((CIRCUITS / f"{name}.cir").read_text())))
        return [*found, *(hot(runner) if name == "hot" else []), runner.same(name)]
    except (RuntimeError, subprocess.TimeoutExpired) as error:
        return [("the run", False, str(error))]


# Circuits that ngspice 47 does not run.
ALONE = {"gummel": gummel, "diffamp": diffamp}


def names():
    return sorted(path.stem for path in CIRCUITS.glob("*.cir"))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--work", type=Path, default=Path(tempfile.gettempdir()), help="a folder for netlists and results")
    parser.add_argument("-j", "--jobs", type=int, default=4)
    parser.add_argument("--only", default="", help="circuits with this text in their names")
    parser.add_argument("program", type=Path)
    args = parser.parse_args()
    args.work.mkdir(parents=True, exist_ok=True)
    chosen = [name for name in names() if args.only in name]
    runner = Runner(args.program, args.work)
    with ThreadPoolExecutor(args.jobs) as pool:
        found = list(pool.map(lambda name: judge(name, runner), chosen))
    for name, results in zip(chosen, found):
        for what, good, said in results:
            print(f"{'pass' if good else 'WRONG'} {name}, {what}: {said}")
    verdicts = [good for results in found for _, good, _ in results]
    print(f"{len(chosen)} circuits: {sum(verdicts)} of {len(verdicts)} comparisons pass")
    return 0 if verdicts and all(verdicts) else 1


if __name__ == "__main__":
    sys.exit(main())
