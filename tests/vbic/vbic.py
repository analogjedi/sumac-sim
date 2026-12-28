#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""VBIC transistors in whole analyses, against ngspice.

    vbic.py --ngspice PROGRAM [--work DIR] [-j N] PROGRAM

The tests of the crate sumac-models hold the equations against ngspice at voltages that
ngspice found.  This program runs both simulators on the same netlists: curves that begin at
0 V (C17), small signals (C8, and C9 with an excess phase), the three constant quantities that
direct current does not show (C6), a fast edge (C8), temperatures given in every way (C10),
noise where ngspice has every source right (N2t, N3t), and self-heating at the temperature at
which ngspice has it right (H10, H13, H14).  The cards are those of crates/sumac-models/tests/ngspice/vbic.cir.
Thermal runaway (H15, H16) is judged without ngspice: at how many temperatures the power that a
transistor has to lose is what its thermal resistance takes, counted along a given temperature.

Sumac must find every point.  Where ngspice finds none, only that is checked.  Prints one line
per comparison and the numbers of those that pass.  Exit status 0 if all do, 77 without ngspice.
"""
import argparse
import re
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from itertools import product
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "referee"))
import rawfile  # noqa: E402

DECK = HERE.parent.parent / "crates/sumac-models/tests/ngspice/vbic.cir"
TEMPERATURES = (-40, 27, 125)
# Seconds after which a run is given up.
LIMIT = 50
# Tolerances of both simulators.
OPTIONS = "reltol=1e-9 abstol=1e-15 vntol=1e-11 gmin=1e-15"
# ngspice has a gmin more than this program, inside the collector: 2 gmin times the 10 V across it.
FLOOR = 4e-14
RISE = rawfile.normalise("v(dt)")
SOURCES = ("i(vc)", "i(vb)", "i(vs)")


def cards():
    """The cards of the reference deck: name to the text behind the kind."""
    text = DECK.read_text().replace("\n+", " ")
    return dict(re.findall(r"^\.model (\S+) npn (.*)$", text, re.M))


CARDS = cards()


def run(program, how, netlist, folder):
    """The plots of a netlist, or what went wrong."""
    deck, raw = folder / f"{how}.cir", folder / f"{how}.raw"
    deck.write_text(netlist)
    raw.unlink(missing_ok=True)
    if how == "ngspice":
        command = [program, "-b", "-r", str(raw), str(deck)]
    else:
        command = [program, "run", str(deck), "--raw", str(raw), "--quiet", "--threads", "1"]
    try:
        done = subprocess.run(command, capture_output=True, text=True, errors="replace", timeout=LIMIT, cwd=folder)
    except subprocess.TimeoutExpired:
        return None, f"no answer after {LIMIT} s"
    plots = rawfile.read(raw) if raw.exists() and raw.stat().st_size else []
    raw.unlink(missing_ok=True)
    if done.returncode != 0 or not plots:
        return None, " ".join((done.stderr or done.stdout).split())[-200:]
    return plots, ""


class Case:
    """One netlist. `points` is how many a run must have; `tolerance` is relative to the largest current or voltage of
    a point ("point"), to each value ("value"), or to the swing of a signal ("swing")."""

    def __init__(self, name, card, body, analysis, tolerance, against="point", points=None, floor=0.0, kind="npn",
                 temp=27, signals=SOURCES, options=OPTIONS):
        self.name = name
        self.netlist = (f"{name}\n.model x {kind} {card}\n{body}\n.options {options}\n.temp {temp}\n"
                        f".save {' '.join(signals)}\n{analysis}\n.end\n")
        self.tolerance, self.against, self.points, self.floor = tolerance, against, points, floor
        self.signals = [rawfile.normalise(s) for s in signals]

    def check(self, program, ngspice, work):
        with tempfile.TemporaryDirectory(dir=work) as folder:
            ours, why = run(program, "sumac", self.netlist, Path(folder))
            if ours is None:
                return False, f"no result: {why}"
            theirs, why = run(ngspice, "ngspice", self.netlist, Path(folder))
        ours = self.pick(ours)
        if self.points and len(ours.axis) != self.points:
            return False, f"{len(ours.axis)} points instead of {self.points}"
        if theirs is None:
            return True, f"ngspice finds nothing ({why[-60:]})"
        theirs = self.pick(theirs)
        if self.against == "swing":
            return self.verdict(*self.waves(ours, theirs))
        # A sweep that ngspice gave up is compared as far as it came.
        rows = min(len(ours.axis), len(theirs.axis))
        worst, where = 0.0, ""
        for k in range(rows):
            if abs(ours.axis[k] - theirs.axis[k]) > 1e-9 * abs(theirs.axis[k]) + 1e-12:
                return False, f"row {k} is at {ours.axis[k]} and at {theirs.axis[k]}"
            largest = max(abs(theirs.data[s][k]) for s in self.signals)
            for s in self.signals:
                a, b = ours.data[s][k], theirs.data[s][k]
                size = largest if self.against == "point" else abs(b)
                off = max(0.0, abs(a - b) - self.floor) / size if size else 0.0
                if off > worst:
                    worst, where = off, f"{s} at {abs(ours.axis[k]):.6g}"
        said, text = self.verdict(worst, where)
        return said, text + ("" if rows == len(ours.axis) else f", ngspice stops after {rows} of {len(ours.axis)} points")

    def pick(self, plots):
        """The plot with the signals: a noise analysis gives the totals as another one."""
        return next(p for p in reversed(plots) if all(s in p.data for s in self.signals))

    def verdict(self, worst, where):
        return worst <= self.tolerance, f"off by {worst:.1e} of {self.tolerance:.0e}" + (f" in {where}" if where else "")

    def waves(self, ours, theirs):
        """The largest distance of two waves, at the moments of ngspice."""
        worst, where = 0.0, ""
        for s in self.signals:
            a, b = ours.data[s], theirs.data[s]
            swing, k = max(b) - min(b), 0
            for t, want in zip(theirs.axis, b):
                while k + 2 < len(ours.axis) and ours.axis[k + 1] < t:
                    k += 1
                t0, t1 = ours.axis[k], ours.axis[k + 1]
                got = a[k] + (a[k + 1] - a[k]) * (min(max(t, t0), t1) - t0) / (t1 - t0) if t1 > t0 else a[k]
                if abs(got - want) > worst * swing:
                    worst, where = abs(got - want) / swing, f"{s} at {t:.4g} s"
        return worst, where


class Runaway:
    """Transistors that heat themselves, along the base voltage. The run has to find every point
    up to the first at which no temperature inside the range balances, each has to balance, and
    where it stops the message has to say why."""

    ROWS, RANGE = 51, (-100, 500)
    WORDS = "q1 is held at 500 \u00b0C, the end of the range of its model"

    def __init__(self, card, kind, temp, rth):
        self.name = f"H15, H16 {rth} K/W, {card} {kind} {temp} C"
        self.card, self.kind, self.temp, self.rth = CARDS[card], kind, temp, rth

    def deck(self, more, rth, sweeps):
        sign = -1 if self.kind == "pnp" else 1
        return (f"{self.name}\n.model x {self.kind} {cooled(self.card)} rth={rth}\nq1 c b 0 0 dt x\nvc c 0 {3 * sign}\n"
                f"vb b 0 0\n{more}\n.temp {self.temp}\n.options {OPTIONS}\n"
                f".dc {sweeps}vb {0.5 * sign:g} {1.0 * sign:g} {0.01 * sign:g}\n.end\n")

    def check(self, program, _, work):
        cold, hot = (end - self.temp for end in self.RANGE)
        n = hot - cold + 1
        with tempfile.TemporaryDirectory(dir=work) as folder:
            # All that the transistor turns into heat leaves through the source.
            given, why = run(program, "sumac", self.deck("vt dt 0 0", 1e12, f"vt {cold} {hot} 1 "), Path(folder))
            if given is None:
                return False, f"no result with a given temperature: {why}"
            (Path(folder) / "own.cir").write_text(self.deck("", self.rth, ""))
            command = [program, "run", "own.cir", "--raw", "own.raw", "--quiet", "--threads", "1"]
            done = subprocess.run(command, capture_output=True, text=True, timeout=LIMIT, cwd=folder)
            raw = Path(folder) / "own.raw"
            own = rawfile.read(raw)[0].data if raw.exists() and raw.stat().st_size else {RISE: []}
        heat = [self.rth * i - rise for i, rise in zip(given[0].data["i(vt)"], list(range(cold, hot + 1)) * self.ROWS)]
        def solvable(row):
            along = heat[row * n:(row + 1) * n]
            return any((a > 0) != (b > 0) for a, b in zip(along, along[1:]))
        want = next((row for row in range(self.ROWS) if not solvable(row)), self.ROWS)
        rises = own[RISE]
        if len(rises) != want:
            return False, f"{len(rises)} points, and {want} have a solution"
        if (done.returncode, self.WORDS in done.stderr) != ((0, False) if want == self.ROWS else (1, True)):
            return False, f"status {done.returncode} after {want} points: {' '.join(done.stderr.split())[-200:]}"
        sign = -1 if self.kind == "pnp" else 1
        volts = [sign * (0.5 + 0.01 * row) for row in range(want)]
        power = [-3 * sign * c - v * b for c, b, v in zip(own["i(vc)"], own["i(vb)"], volts)]
        worst = max((abs(rise - self.rth * p) / rise for rise, p in zip(rises, power)), default=0.0)
        return worst <= 1e-6, f"{want} points, off balance by {worst:.1e} of 1e-06, {max(rises, default=0):.0f} K at most"


def cooled(text):
    """A card without what it says about heat and about a temperature of its own."""
    return re.sub(r"\b(rth|cth|selft|dtemp)=\S+ ?", "", text)


def warm(card, more=""):
    """A card for self-heating where ngspice has it right: at tnom, and without the resistance of the substrate, whose heat
    it takes from the wrong node."""
    text = re.sub(r"\b(tnom|rs)=\S+ ?", "", cooled(CARDS[card]))
    return f"{text} tnom=27 cth=1e-11 {more}"


def biased(sign, c, b, s=0.0, ac="b", more=""):
    given = {"c": c, "b": b, "s": s}
    lines = [f"v{n} {n} 0 dc {sign * v:g}{' ac 1' if n == ac else ''}" for n, v in given.items()]
    return "\n".join([f"q1 c b 0 s x {more}".rstrip(), *lines])


def cases():
    kinds = (("npn", 1), ("pnp", -1))
    for card in ("full", "steady", "qs", "sub", "bd", "plain", "bare"):
        text = CARDS[card]
        for kind, sign in kinds:
            # ngspice finds no operating point for a pnp with excess phase.
            if card == "full" and kind == "pnp":
                continue
            for temp in TEMPERATURES:
                def case(name, body, sweep, points, tolerance=1e-7, floor=FLOOR):
                    return Case(f"{name}, {card} {kind} {temp} C", text, body, sweep, tolerance, points=points, floor=floor,
                                kind=kind, temp=temp)
                yield case("C17 Gummel", biased(sign, 2, 0), f".dc vb {-sign} {1.2 * sign:g} {0.02 * sign:g}", 111)
                yield case("C17 Gummel saturated", biased(sign, 0.1, 0), f".dc vb {-sign} {1.2 * sign:g} {0.02 * sign:g}", 111)
                yield case("C17 output, base voltages", biased(sign, 0, 0),
                           f".dc vc 0 {10 * sign} {0.1 * sign:g} vb {0.7 * sign:g} {0.95 * sign:g} {0.05 * sign:g}", 606)
                body = f"q1 c b 0 0 x\nvc c 0 0\nib 0 bb 0\nvb bb b 0\nvs s 0 0\nrs s 0 1"
                yield case("C17 output, base currents", body,
                           f".dc vc 0 {10 * sign} {0.1 * sign:g} ib {1e-6 * sign:g} {11e-6 * sign:g} {2e-6 * sign:g}", 606,
                           tolerance=1e-6)
                if card in ("full", "steady", "bd"):
                    yield case("C17 breakdown", biased(sign, 0, 0), f".dc vb 0 {-5.5 * sign:g} {-0.05 * sign:g}", 111)
                if card == "qs":
                    yield case("C17 far beyond ikf", biased(sign, 1, 0), f".dc vb {0.5 * sign:g} {3 * sign:g} {0.05 * sign:g}", 51)
    sweep = ".ac dec 5 1k 10g"
    for card, kind, sign in [(c, k, s) for c in ("steady", "qs", "sub", "plain") for k, s in kinds] + [("full", "npn", 1)]:
        for c, b in ((2, 0.85), (0.15, 0.85), (2, 1.0)):
            for ac in ("b", "c"):
                name = "C9" if card == "full" else "C8"
                yield Case(f"{name} small signals at the {ac}, {card} {kind}, {c} V {b} V", CARDS[card],
                           biased(sign, c, b, ac=ac), sweep, 1e-4, "value", points=36, floor=1e-13, kind=kind)
    steady = re.sub(r"cb[ec]o=\S+ ?", "", CARDS["steady"])
    for more in ("", "cbeo=5e-14", "cbco=5e-14", "td=1e-11"):
        yield Case(f"C6 small signals {more or 'without cbeo, cbco, td'}", f"{steady} {more}", biased(1, 2, 0.85), sweep, 1e-4,
                   "value", points=36, floor=1e-13)
    # Without the charge qco of the collector: in a transient analysis ngspice 47 takes for its current that of a
    # resistor as well, C/dt times the voltage, so its waves depend on the step ("rhs_current" is missing for Qbcx in
    # vbicload.c).  The other analyses have it right, and are compared above.
    for card, kind, sign in [(c, k, s) for c in ("steady", "qs", "sub", "plain") for k, s in kinds] + [("full", "npn", 1)]:
        volts = " ".join(f"{sign * v:g}" for v in (0.6, 0.95))
        body = f"q1 c b 0 0 x\nvcc p 0 {2 * sign}\nrc p c 500\nvb i 0 pulse({volts} 50p 10p 10p 200p 1n)\nrb i b 50"
        yield Case(f"C8 an edge of 10 ps, {card} {kind}", re.sub(r"qco=\S+", "", CARDS[card]), body, ".tran 0.1p 500p 0 0.1p",
                   1e-3, "swing", kind=kind, signals=("v(c)", "v(b)"), options="reltol=1e-6 abstol=1e-12 vntol=1e-8 gmin=1e-15")
    for name, card, device, temp in [
        ("temp", "steady", "temp=60", 27), ("dtemp", "steady", "dtemp=-15", 27), (".options temp", "steady", "", 85),
        ("dtemp of the model", "plain dtemp=30", "", 27), ("tnom", "plain tnom=-10", "", 27),
        ("dtemp twice and .temp", "plain dtemp=30 tnom=50", "dtemp=7", -20), ("temp and dtemp of the model", "plain dtemp=30",
                                                                              "temp=90", 27)]:
        card, *extra = card.split()
        yield Case(f"C10 {name}", " ".join([CARDS[card], *extra]), biased(1, 2, 0, more=device), ".dc vb 0.3 1.1 0.02", 1e-7,
                   points=41, floor=FLOOR, temp=temp)
    seen = ("v(dt)", "i(vc)", "i(vb)")
    hot = "q1 c b 0 0 dt x\nvc c 0 {c}\nvb b 0 {b}"
    for card, rth in product(("steady", "qs", "sub", "bd", "plain"), (300, 1000)):
        yield Case(f"H10 {rth} K/W, {card}", warm(card, f"rth={rth}"), hot.format(c=3, b=0), ".dc vb 0.6 1.0 0.02", 1e-6, "value",
                   points=21, floor=FLOOR, signals=seen)
    for name, more, extra in (("a resistor beside it", "rth=300", "rt dt 0 300"), ("20 K given", "rth=300", "vt dt 0 20"),
                              ("selft=0", "rth=300 selft=0", "it 0 dt 1u"), ("selft=1", "rth=300 selft=1", "it 0 dt 1u"),
                              ("rth=0", "rth=0", "it 0 dt 1u")):
        yield Case(f"H13 {name}", warm("steady", more), f"{hot.format(c=3, b=0)}\n{extra}", ".dc vb 0.6 1.0 0.02", 1e-6, "value",
                   points=21, floor=FLOOR, signals=seen)
    # No small signals: in ngspice's vbicacld.c the heat has the wrong sign, so that at 1 Hz the rise falls where its own
    # sweep has it rise.  crates/sumac-cli/tests/vbic.rs holds ours against the slope of the sweep.
    for card in ("steady", "sub", "plain"):
        body = "q1 c b 0 0 dt x\nvcc p 0 pulse(2 3 1n 100p 100p 15n 30n)\nrc p c 50\nvb b 0 0.85"
        yield Case(f"H14 a step of the supply, {card}", re.sub(r"qco=\S+", "", warm(card, "rth=300")), body, ".tran 10p 30n 0 10p",
                   1e-3, "swing", signals=("v(dt)", "v(c)"), options="reltol=1e-6 abstol=1e-12 vntol=1e-8 gmin=1e-15")
    for card, kind, temp in product(("steady", "qs", "sub"), ("npn", "pnp"), TEMPERATURES):
        for rth in (300, 1000, 3000, 10000, 30000, 100000):
            yield Runaway(card, kind, temp, rth)
    # ngspice has the noise right for an area of 1 and wbe=1, without re, rs and the parasitic transistor, and in the
    # forward region.  See "Before comparing with ngspice" in docs/manual.md.
    quiet = {card: re.sub(r" re=\S+", "", CARDS[card]) + " kfn=2e-12 afn=1.2 bfn=0.9" for card in ("plain", "qs")}
    for (card, text), (kind, sign), temp in product(quiet.items(), kinds, TEMPERATURES):
        for m in (1, 4):
            for volts in (0.75, 0.85):
                body = (f"q1 c b 0 0 x m={m}\nvcc p 0 {3 * sign}\nrc p c {500 / m:g}\nvb i 0 dc {volts * sign:g} ac 1\n"
                        f"rb i b {2000 / m:g}")
                yield Case(f"N2t noise, {card} {kind}, m={m}, {volts} V, {temp} C", text, body, ".noise v(c) vb dec 5 1 1g", 1e-5,
                           "value", points=46, kind=kind, temp=temp, signals=("onoise_spectrum", "inoise_spectrum"))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--ngspice", help="the program of ngspice 47")
    parser.add_argument("--work", type=Path, default=Path(tempfile.gettempdir()), help="a folder for netlists and results")
    parser.add_argument("-j", "--jobs", type=int, default=4)
    parser.add_argument("--only", default="", help="cases with this text in their names")
    parser.add_argument("program", type=Path)
    args = parser.parse_args()
    if not args.ngspice or not Path(args.ngspice).exists():
        there = f"there is no program {args.ngspice}" if args.ngspice else "name the program of ngspice 47"
        print(f"skipped: it needs ngspice; {there}: --ngspice PROGRAM")
        return 77
    args.work.mkdir(parents=True, exist_ok=True)
    chosen = [c for c in cases() if args.only in c.name]
    with ThreadPoolExecutor(args.jobs) as pool:
        results = list(pool.map(lambda c: c.check(str(args.program.resolve()), args.ngspice, args.work), chosen))
    for case, (good, text) in zip(chosen, results):
        print(f"{'pass' if good else 'WRONG'} {case.name}: {text}")
    alone = [good for case, (good, _) in zip(chosen, results) if isinstance(case, Runaway)]
    if alone:
        print(f"{sum(alone)} of {len(alone)} runs into thermal runaway find every solution and stop as they should")
    against = [good for case, (good, _) in zip(chosen, results) if not isinstance(case, Runaway)]
    print(f"{sum(against)} of {len(against)} comparisons with ngspice pass")
    return 0 if all(alone + against) else 1


if __name__ == "__main__":
    sys.exit(main())
