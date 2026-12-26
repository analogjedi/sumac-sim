# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Tests of the comparison with the foundry, with made-up numbers.  They need neither a simulator nor the kit.

    python3 -m unittest discover -s tests/foundry
"""
import argparse
import contextlib
import csv
import io
import math
import re
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "kit"), str(HERE.parent / "referee")]
import foundry as F  # noqa: E402
import rawfile  # noqa: E402
import test_kit  # noqa: E402

PMOS = """.subckt pfet_03v3 d g s b w=1u l=1u nf=1 m=1
m0 d g s b pfet_03v3 w=w l=l
.ends
.model pfet_03v3.0 pmos level=14 version=4.5 lmin=2.8e-7 lmax=1.001e-5 wmin=2.2e-7 wmax=1.0001e-4
.endl typical"""


def current(name, given, volts, temp):
    """The current into the first terminal of a made-up device.  Every size and voltage and the temperature count."""
    heat = 1 + 0.002 * (temp - 25)
    if "fet" in name:
        sign = -1 if name[0] == "p" else 1
        vd, vg, vs, vb = (sign * v for v in volts)
        on = math.exp(8 * (vg - vs - 3.3)) + 1e-11
        square = given["w"] / given["l"] * (1 + 0.1 * (vb - vs))
        return sign * square * 1e-3 * heat * on * (vd - vs) * (1 - 0.05 * (vd - vs))
    return (volts[0] - volts[1]) * given["r_width"] / given["r_length"] / (100 * heat)


def simulate(text, runs, *_, wrong=lambda name, k, i, v: v, body=True):
    """Stands in for both programs: it reads the circuit that the tool wrote.  `wrong` changes a result, and without
    `body` the program forgets the voltage of the body."""
    temp = float(re.search(r"temp=(\S+)", text)[1])
    given_sources, devices = {}, {}
    for line in text.splitlines():
        words = line.split()
        if re.match(r"v\w+ ", line):
            given_sources[words[0]] = [words[1], words[2], float(words[3])]
        elif re.match(r"x\d+ ", line):
            given = {k: float(v.rstrip("u")) for k, _, v in (w.partition("=") for w in words if "=" in w)}
            nodes = [w for w in words[1:] if "=" not in w]
            devices[nodes[0]] = (nodes[-1], given, nodes[:-1])

    def voltage(node):
        if node == "0":
            return 0.0
        low, value = next((s[1], s[2]) for s in sources.values() if s[0] == node or s[1] == node and s[2] == 0)
        if low == node:         # a meter: the voltage comes from its other side
            return voltage(next(s[0] for s in sources.values() if s[1] == node))
        return voltage(low) + value

    def meters():
        out = {}
        for name, (high, low, _) in sources.items():
            for node, sign in ((low, 1), (high, -1)):
                if node in devices:
                    kind, given, nodes = devices[node]
                    volts = [voltage(n) for n in nodes]
                    out[name] = sign * current(kind, given, volts if body else volts[:3] + [0.0], temp)
        return out

    plots = []
    for k, run in enumerate(runs):
        kind, *sweep = run.split()
        sources = {name: list(s) for name, s in given_sources.items()}      # as they are before every analysis
        inner, outer = (sweep[:4], sweep[4:]) if kind == "dc" else ([], [])
        steps = lambda s: [float(s[1]) + i * float(s[3]) for i in range(F.tool.points(s))] if s else [None]
        axis, points = [], []
        for b in steps(outer):
            for a in steps(inner):
                for source, value in ((inner, a), (outer, b)):
                    if source:
                        sources[source[0]][2] = value
                axis.append(a or 0.0)
                points.append(meters())
        columns = [[wrong(name, k, i, p[name]) for i, p in enumerate(points)] for name in points[0]]
        plots.append(rawfile.Plot(kind, ["sweep"] + [f"i({name})" for name in points[0]], [axis] + columns))
    return plots


class MadeUp(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        main = test_kit.MAIN.replace(".endl typical", PMOS)
        self.library = test_kit.made_up_kit(self.folder / "models/ngspice", main)
        self.data = self.library.parent / F.DATA
        for name, sign in (("nfet_03v3", 1), ("pfet_03v3", -1)):
            rows = []
            for temp in (25, 125):
                for w, l in ((10.0, 0.28), (0.5, 10.0)):
                    points = [(0.05, 0.1 * g, -0.825 * b) for g in range(34) for b in range(5)]
                    points += [(0.05 * d, g, 0.0) for d in range(2, 67) for g in (1.1, 2.2, 3.3)]
                    for vds, vgs, vbs in points:
                        volts = [sign * vds, sign * vgs, 0.0, sign * vbs]
                        found = abs(current(name, {"w": w, "l": l}, volts, temp))
                        # Three digits of the voltages and six of the current, as the foundry prints them.
                        vds, vgs, _, vbs = (f"{v:.3g}" for v in volts)
                        rows.append([w, l, "typical", temp, vds, vgs, vbs, f"{found:.6g}"])
            head = ["W (um)", "L (um)", "corner", "temp", "vds", "vgs", "vbs", "id"]
            self.write(f"MOS_iv/{name}_meas_id.csv", head, rows)
        rows = [["nplus_u", "typical", l, w, 1.0, temp, f"{100 * (1 + 0.002 * (temp - 25)):.4g}"]
                for w, l in ((1.0, 10.0), (0.5, 20.0)) for temp in (-40, 25, 125)]
        head = ["device", "corner", "length", "width", "voltage", "temp", "res"]
        self.write("RES_r/nplus_u_res_meas.csv", head, rows)

    def write(self, name, head, rows):
        path = self.data / name
        path.parent.mkdir(parents=True, exist_ok=True)
        with open(path, "w", newline="") as f:
            csv.writer(f).writerows([head, *rows])

    def main(self, sumac=simulate, ngspice=None, only="c", more=()):
        """The exit status and the words of the tool, when its programs answer like this."""
        def run(text, runs, sim, *rest):
            answer = sumac if sim == "sumac" else ngspice
            return answer if isinstance(answer, str) else answer(text, runs, sim, *rest)
        words = ["foundry.py", "--sumac", "none", "--library", str(self.library), "--only", only, *more]
        out = io.StringIO()
        # There are no made-up numbers for the bipolars.
        with mock.patch.object(sys, "argv", words + (["--ngspice", "none"] if ngspice else [])), \
                mock.patch.object(F.tool, "simulate", run), mock.patch.object(F, "bipolars", lambda *_: []), \
                contextlib.redirect_stdout(out):
            return F.main(), out.getvalue()

    def off(self, wrong):
        return lambda *a: simulate(*a, wrong=wrong)


class Comparison(MadeUp):
    def test_the_same_numbers(self):
        status, text = self.main(more=["--verbose"])
        self.assertEqual(status, 0, text)
        # The line that tools/check shows says what was not there.
        self.assertRegex(text, r"(?m)^\d+ comparisons with the foundry, 11 quantities, \d+ without a limit, without noise and the 10 V "
                               r"transistors, 0 bad$")
        with contextlib.redirect_stdout(io.StringIO()) as out:
            F.report({"sumac": {}, "ngspice": {}}, {}, self.folder, argparse.Namespace(only="x", table=None))
        self.assertEqual(out.getvalue(), "0 comparisons with the foundry, 0 quantities, 0 without a limit, 0 bad\n")
        for quantity in ("drain current, strong inversion", "drain current, weak inversion", "current below 0.1 pA"):
            self.assertRegex(text, rf"pfet_03v3: {quantity}, \d+ points: 100% equal")
        self.assertIn("nplus_u: resistance, 6 points: 100% equal", text)

    def test_what_must_not_pass(self):
        last = {}

        def late(name, k, i, v):
            """The result of the point before."""
            before, last[name, k] = last.get((name, k), v), v
            return before
        for what, wrong, said in (
                ("0.02 % more", lambda name, k, i, v: v * 1.0002, "nfet_03v3: drain current, strong inversion"),
                ("the other sign", lambda name, k, i, v: -v, "nfet_03v3: drain current, weak inversion"),
                ("one point", lambda name, k, i, v: v * 1.001 if i == 30 else v, ": 1.0e-03 from the foundry"),
                ("some points a little", lambda name, k, i, v: v * (1 + 5e-5 * (i % 4 == 0)), "one point in ten"),
                ("not a number", lambda name, k, i, v: math.nan if i == 0 else v, "not a number"),
                ("a resistor", lambda name, k, i, v: v * 1.01 if name == "v1" else v, "nplus_u: resistance"),
                ("one point late", late, "from the foundry")):
            status, text = self.main(self.off(wrong))
            self.assertEqual(status, 1, what)
            self.assertIn(said, text, what)

    def test_a_voltage_that_does_not_arrive(self):
        status, text = self.main(lambda *a: simulate(*a, body=False))
        self.assertEqual(status, 1)
        self.assertIn("vbs = ", text)

    def test_who_refuses(self):
        status, text = self.main("no such model")
        self.assertEqual(status, 1)
        self.assertIn("nfet_03v3 typical 25 C: drain currents: sumac refuses: no such model", text)
        # One circuit is enough, although all other numbers agree.
        status, text = self.main(lambda text, *rest: "too hot" if "temp=-40" in text else simulate(text, *rest))
        self.assertEqual(status, 1)
        self.assertRegex(text, "resistors typical -40 C: sumac refuses: too hot\n.* 11 quantities, .*, 1 bad")
        # The verdict is on Sumac, but nobody should think that ngspice had run.
        status, text = self.main(ngspice="singular matrix")
        self.assertEqual(status, 0)
        self.assertIn("nfet_03v3 typical 25 C: drain currents: ngspice refuses: singular matrix", text)

    def test_nothing_to_compare(self):
        status, text = self.main(only="nothing")
        self.assertEqual(status, 1)
        self.assertRegex(text, "^no .*SPICE_DATA: noise and the 10 V transistors are left out\n0 comparisons with the")
        # Without --only every quantity has to be there.
        status, text = self.main(only="")
        self.assertEqual(status, 1)
        self.assertIn("no numbers of the foundry: MIM capacitor", text)
        self.assertNotIn("no numbers of the foundry: noise", text)
        self.assertEqual(self.main(more=["--data", str(self.folder / "nowhere")])[0], F.tool.SKIPPED)
        self.library = self.folder / "nowhere"
        with self.assertRaisesRegex(SystemExit, "the kit GF180MCU is not at"):
            self.main()

    def test_the_page(self):
        with mock.patch.object(F, "HERE", self.folder):
            (self.folder / "foundry.head.md").write_text("The text above.\n")
            more = self.off(lambda name, k, i, v: v * 1.0002)
            self.main(more, simulate, more=["--table", str(self.folder / "page.md")])
        page = (self.folder / "page.md").read_text()
        self.assertTrue(page.startswith("The text above.\n\n## All devices"))
        self.assertRegex(page, r"(?m)^\| drain current, strong inversion \| \d+ "
                               r"\| 0 % \| 2e-04 \| 2e-04 \| 100 % \| 0 \| 0 \|$")
        # Three digits of a resistance do not show so little.
        self.assertIn("| nplus_u | 6 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |", page)
        self.assertRegex(page, r"(?m)^\| nfet_03v3 \| .* A \|$")


class Reading(unittest.TestCase):
    def test_half_of_the_last_digit(self):
        half = lambda *texts: [v.half for v in F.printed(texts)]
        self.assertEqual(half("1.80955e-14"), [0.5e-19])
        # 2.5 stands for 2.50000, because its neighbour has five digits.
        self.assertEqual(half("2.5", "2.53071", "0"), [0.5e-5, 0.5e-5, 0])
        # Another power of ten has another last digit.
        self.assertEqual(half("25.3071", "2.53071"), [0.5e-4, 0.5e-5])

    def test_the_grid_behind_three_digits(self):
        for start, step, n in ((0.05, 0.05, 66), (0, -0.825, 5), (-0.05, -0.05, 66), (0, 1 / 30, 91), (-0.5, 0.05, 71)):
            values = [float(f"{start + i * step:.3g}") for i in range(n)]
            grid = F.grid(values[::-1])
            self.assertEqual(grid[2], n)
            self.assertAlmostEqual(grid[0], start, 9)
            self.assertAlmostEqual(grid[1], step, 9)
            self.assertEqual([F.place(v, grid) for v in values], list(range(n)))
        self.assertIsNone(F.place(0.17, (0.05, 0.05, 66)))
        self.assertIsNone(F.place(3.35, (0.05, 0.05, 66)))
        with self.assertRaisesRegex(ValueError, "no even grid"):
            F.grid([0, 0.1, 0.17, 0.3])

    def test_joining_keeps_what_is_not_a_number(self):
        for parts in ((math.nan, 0.5), (0.5, math.nan)):
            whole = F.Found()
            for value in parts:
                more = F.Found()
                more.add(value, lambda: "here")
                whole.join(more)
            self.assertNotEqual(whole.largest, whole.largest)
            self.assertIn("not a number", F.verdict("diode, forward", "a diode", whole))

    def test_a_spreadsheet(self):
        """Two tables of noise beside the list of sizes: text in a list of its own, empty cells left out."""
        words = ["W (um)", "L (um)", "device", "vds/vgs/vbs", "freq", "typical", "fnoicor=1", "nmos_3p3",
                 "0.1 / 0.8 / 0"]

        def cell(at, v):
            return f'<c r="{at}" t="s"><v>{words.index(v)}</v></c>' if v in words else f'<c r="{at}"><v>{v}</v></c>'

        rows = [{"A": "W (um)", "B": "L (um)"}, {"A": 10, "B": 0.28}, {"A": 10, "B": 10}]
        for first in (4, 10):
            column = lambda k: chr(64 + first + k)
            for k, head in enumerate(["device", "vds/vgs/vbs", "freq", "typical", "fnoicor=1"]):
                rows[0][column(k)] = head
            rows[1].update({column(0): "nmos_3p3", column(1): "0.1 / 0.8 / 0", column(2): 1, column(3): 1.5e-12,
                            column(4): 2.5e-12})
            rows[2].update({column(2): 10, column(3): 1.5e-13, column(4): 2.53071e-13})
        lines = ["".join(cell(f"{c}{n}", v) for c, v in row.items()) for n, row in enumerate(rows, 1)]
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "made_up.xlsx"
            with zipfile.ZipFile(path, "w") as book:
                book.writestr("xl/sharedStrings.xml", "".join(f"<si><t>{w}</t></si>" for w in words))
                book.writestr("xl/worksheets/sheet1.xml", "".join(f"<row>{line}</row>" for line in lines))
            found = F.cells(path)
        self.assertEqual(F.sheet_sizes(found), [(10, 0.28), (10, 10)])
        one, two = F.sheet_tables(found)
        self.assertEqual(one, two)
        head, texts, body = one
        self.assertEqual((head[2:], texts), (["freq", "typical", "fnoicor=1"], ["nmos_3p3", "0.1 / 0.8 / 0"]))
        self.assertEqual(body, [[1, 1.5e-12, 2.5e-12], [10, 1.5e-13, 2.53071e-13]])
        self.assertAlmostEqual(body[1][1].half / 0.5e-18, 1)


if __name__ == "__main__":
    unittest.main()
