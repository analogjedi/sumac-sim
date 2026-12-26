# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Tests of the corpus harness itself.  They need neither a simulator, nor the
kit, nor a download.

    python3 -m unittest discover -s tests/corpus
"""
import argparse
import contextlib
import io
import json
import os
import shutil
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import clean  # noqa: E402
import report  # noqa: E402
import run  # noqa: E402


class Cleaning(unittest.TestCase):
    """A download is untrusted: nothing of it reaches a simulator unread."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name).resolve()
        self.design, self.kit, self.outside = base / "designs/one", base / "kit/sky130A", base / "outside"
        for folder in (self.design / "tb", self.kit, self.outside):
            folder.mkdir(parents=True)

    def clean(self, text, **files):
        for name, content in files.items():
            (self.design / "tb" / name).write_text(content)
        (self.design / "tb/tb.spice").write_text(text)
        deck = clean.Deck(self.design, self.kit)
        deck.read(self.design / "tb/tb.spice")
        return deck

    def test_what_a_simulator_gets(self):
        deck = self.clean(
            "* a title that would be a command: shell touch /tmp/owned\n"
            "*# shell touch /tmp/owned\n"
            "  * an indented comment\n"
            ".lib /home/someone/pdk/sky130A/libs.tech/ngspice/sky130.lib.spice tt\n"
            ".include cell.spice\n"
            "V1 in 0 1.8 ; a comment at the end\n"
            "X1 in out\n"
            "+ cell\n"
            ".save all\n"
            ".control\n"
            "shell touch /tmp/owned\n"
            "tran 1n 1u\n"
            "write out.raw\n"
            "plot v(out)\n"
            "alter V1 dc=2\n"
            ".endc\n"
            ".tran 2n 2u\n"
            ".end\n",
            **{"cell.spice": "* the cell\n.subckt cell a b\nR1 a b 1k\n.ends\n.control\nshell touch /tmp/owned\n.endc\n"})
        self.assertEqual(deck.cards, [
            f'.lib "{self.kit}/libs.tech/ngspice/sky130.lib.spice" tt',
            ".subckt cell a b", "R1 a b 1k", ".ends",
            "V1 in 0 1.8", "X1 in out cell"])
        self.assertEqual(deck.analyses, ["tran 1n 1u", "tran 2n 2u"])
        self.assertNotIn("shell", " ".join(deck.cards + deck.analyses))
        self.assertEqual(clean.top_level(deck.cards), (["in", "out"], ["v1"]))
        self.assertEqual(clean.plotted(deck.outputs, ["in", "out"]), ["out"])

    def test_cards_that_can_run_or_read_something_are_refused(self):
        for card in ("V1 a 0 `id`",
                     ".param x=$(id)",
                     'A1 %v([a]) src\n.model src filesource (file="/etc/passwd")',
                     "A1 [a] [b] p\n.model p d_process (process_file=\"/bin/sh\")",
                     "A1 [a] [b] c\n.model c d_cosim (simulation=\"./evil.so\")",
                     ".model m mystery_device",
                     ".pre_osdi evil.osdi",
                     ".csparam_like x=1",
                     "N1 a 0 evil_osdi_model",
                     "!ls",
                     ".lib sky130.lib.spice"):
            with self.subTest(card=card), self.assertRaises(clean.Refused):
                self.clean("title\n" + card + "\n.op\n.end\n")

    def test_nothing_outside_the_download_is_read(self):
        (self.outside / "secret.spice").write_text("R9 secret 0 1\n")
        for name in ("../../../outside/secret.spice", str(self.outside / "secret.spice")):
            with self.subTest(include=name), self.assertRaises(clean.Refused):
                self.clean(f"title\n.include {name}\n.op\n.end\n")
        (self.design / "tb/link.spice").symlink_to(self.outside / "secret.spice")
        with self.assertRaises(clean.Refused):
            self.clean("title\n.include link.spice\n.op\n.end\n")
        with self.assertRaises(clean.Refused):          # the testbench itself is a link out
            clean.Deck(self.design, self.kit).read(self.design / "tb/link.spice")

    def test_a_path_in_somebodys_home_folder_is_found_without_the_name(self):
        # testbenches.json names such files with /home/someone/, whoever wrote the netlist.
        cells = self.design.parent / "other/spice"
        cells.mkdir(parents=True)
        (cells / "cells.spice").write_text("R7 a 0 7k\n")
        text = "title\n.include /home/{}/projects/cells.spice\n.op\n.end\n"
        for person in ("someone", "another.name"):
            with self.subTest(person=person):
                (self.design / "tb/tb.spice").write_text(text.format(person))
                deck = clean.Deck(self.design, self.kit, {"/home/someone/projects/cells.spice": "@other/spice/cells.spice"})
                deck.read(self.design / "tb/tb.spice")
                self.assertEqual(deck.cards, ["R7 a 0 7k"])

    def test_an_include_that_includes_itself_ends(self):
        with self.assertRaises(clean.Refused):
            self.clean("title\n.include loop.spice\n.op\n.end\n", **{"loop.spice": ".include loop.spice\n"})

    def test_a_script_of_the_control_block_is_not_passed_on(self):
        deck = self.clean("title\nR1 a 0 1\n.control\n.include run.sp\n.endc\n.end\n",
                          **{"run.sp": "shell touch /tmp/owned\nop\nprint v(a)\n"})
        self.assertEqual((deck.cards, deck.analyses), (["R1 a 0 1"], ["op"]))


class Gf180(unittest.TestCase):
    """The same rules for a testbench of the other kit, whose model files go by other names."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name).resolve()
        self.design, self.kit = base / "designs/one", base / "kit"
        for folder in (self.design, self.kit):
            folder.mkdir(parents=True)

    def clean(self, text, models=False, **files):
        for name, content in {**files, "tb.spice": text}.items():
            (self.design / name).write_text(content)
        deck = clean.Gf180(self.design, self.kit)
        if models:
            deck.models()
        deck.read(self.design / "tb.spice")
        return deck

    def test_the_local_kit_stands_in_for_every_copy_of_it(self):
        deck = self.clean(
            "title\n"
            ".include /home/someone/gf180mcuC/libs.tech/ngspice/design.ngspice\n"
            ".lib $PDK_ROOT/gf180mcuD/libs.tech/ngspice/sm141064.ngspice typical\n"
            ".lib 'sm141064.spice' typical\n"
            ".lib models/smbb000149.spice ss\n"
            ".include cell.spice\n"
            "X1 out in 0 0 nfet_03v3\n.op\n.end\n",
            **{"cell.spice": ".lib sm141064_mim.ngspice mimcap_typical\nR1 out 0 1k\n",
               "sm141064.spice": "R9 the 0 designs_own_copy\n"})
        self.assertEqual(deck.cards, [
            f'.include "{self.kit}/design.spice"', f'.lib "{self.kit}/sm141064.spice" typical',
            f'.lib "{self.kit}/smbb000149.spice" ss', f'.lib "{self.kit}/sm141064_mim.spice" mimcap_typical',
            "R1 out 0 1k", "X1 out in 0 0 nfet_03v3"])

    def test_the_kit_that_the_designs_own_runner_adds(self):
        netlist = "title\n.lib sm141064.ngspice typical\nX1 out in 0 0 nfet_03v3\n.op\n.end\n"
        cards = self.clean(netlist, models=True).cards
        self.assertEqual(cards[0], f'.include "{self.kit}/design.spice"')
        self.assertEqual(sum(c.startswith(".lib") for c in cards), 6)       # typical is there once
        self.assertEqual(len(self.clean(netlist).cards), 2)

    def test_what_is_neither_kit_nor_design_is_refused(self):
        for card in (".lib sky130.lib.spice tt", ".include missing.spice", ".lib notsm141064.spice typical",
                     ".include design.spice.sh", ".include $PDK_ROOT/other/cells.spice"):
            with self.subTest(card=card), self.assertRaises(clean.Refused):
                self.clean("title\n" + card + "\n.op\n.end\n")

    def test_each_testbench_of_the_list_is_read_for_its_own_kit(self):
        benches = json.loads((run.HERE / "testbenches.json").read_text())
        self.assertLessEqual({b.get("kit", "sky130") for b in benches}, set(run.KITS))
        ids = [b["id"] for b in benches]
        self.assertEqual(len(ids), len(set(ids)))
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            design = root / "deps/gf180mcu/designs/one"
            design.mkdir(parents=True)
            (design / "tb.spice").write_text("title\nX1 out in 0 0 nfet_03v3\nR1 out 0 1k\n.op\n.end\n")
            args = argparse.Namespace(root=root, work=root / "work")
            bench = {"id": "t", "kit": "gf180", "design": "one", "path": "tb.spice", "models": True}
            cards = run.prepare(args, bench)[0]
            self.assertIn(f'.lib "{root}/deps/gf180mcu/fd_pr/models/ngspice/sm141064.spice" typical', cards)
            with self.assertRaises(OSError):              # the same names below the other kit's folder: not there
                run.prepare(args, {**bench, "kit": "sky130", "models": False})


class Analyses(unittest.TestCase):
    def test_every_analysis_of_a_testbench_is_run(self):
        # Only the first three were: that left out the one noise analysis of
        # the corpus that ngspice completes.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            design = root / "deps/sky130-designs/one"
            design.mkdir(parents=True)
            (design / "tb.spice").write_text(
                "title\nV1 in 0 1 ac 1\nR1 in out 1k\nC1 out 0 1n\n.control\nop\ndc v1 0 1 0.1\n"
                "ac dec 10 1 1meg\nop\nnoise v(out) v1 dec 10 1 1meg\ntran 1u 1m\n.endc\n.end\n")
            args = argparse.Namespace(root=root, work=root / "work")
            analyses = run.prepare(args, {"id": "t", "design": "one", "path": "tb.spice"})[1]
            self.assertEqual(analyses, ["op", "dc v1 0 1 0.1", "ac dec 10 1 1meg",
                                        "noise v(out) v1 dec 10 1 1meg", "tran 1u 1m"])
            chosen = run.prepare(args, {"id": "t", "design": "one", "path": "tb.spice", "analyses": ["op"]})[1]
            self.assertEqual(chosen, ["op"])

    def test_ngspice_is_not_told_to_use_klu_for_noise(self):
        # ngspice 47: "Noise simulation is not (yet) supported with 'option KLU'."
        noise = "t\nv1 in 0 1 ac 1\nr1 in out 1k\n.NOISE v(out) v1 dec 10 1 1meg\n.end\n"
        self.assertNotIn("klu", run.spiceinit(noise))
        self.assertIn("option klu", run.spiceinit(noise.replace(".NOISE v(out) v1", ".ac")))
        for text in (noise, "t\n.op\n.end\n"):
            self.assertIn("set ngbehavior=hsa", run.spiceinit(text))

    def test_what_ngspice_is_told_for_a_kit_and_for_noise(self):
        noise = ".noise v(out) v1 dec 10 1 1meg\n"
        for path, skywater in (("kit/sky130A/libs.tech/ngspice/sky130.lib.spice", True), ("kit/ngspice/sm141064.spice", False)):
            start = run.spiceinit(f't\n.lib "{path}" tt\n.op\n.end\n')
            self.assertEqual("set skywaterpdk\n" in start, skywater)
            self.assertNotIn("enable_noisy_r", start)
            # Without it ngspice has no noise of a resistor with an equation: both kits have such resistors.
            self.assertIn("set enable_noisy_r\n", run.spiceinit(f't\n.lib "{path}" tt\n{noise}.end\n'))


class Comparing(unittest.TestCase):
    F = [1.0, 1e3, 1e6]

    def error(self, kind, got, ref):
        return {name: e[1] for name, e in run.compare(kind, (self.F, got), (self.F, ref), list(ref)).items()}

    def test_a_stop_band_counts_at_its_own_size(self):
        ref = {"v(out)": [1 + 0j, 1e-2 + 0j, 1e-4 + 0j]}
        got = {"v(out)": [1 + 0j, 1e-2 + 0j, 2e-4 + 0j]}          # twice the reference, 80 dB down
        self.assertAlmostEqual(self.error("ac", got, ref)["v(out)"], 1.0)
        same = {"v(out)": [1 + 1e-4j, 1e-2 + 0j, 1e-4 + 0j]}
        self.assertAlmostEqual(self.error("ac", same, ref)["v(out)"], 1e-4)

    def test_a_noise_floor_counts_at_its_own_size(self):
        ref = {"onoise_spectrum": [8e-5, 3e-6, 2.7e-7]}
        got = {"onoise_spectrum": [8e-5, 3e-6, 3.0e-7]}
        self.assertAlmostEqual(self.error("noise", got, ref)["onoise_spectrum"], 0.3 / 2.7)

    def test_rounding_does_not_count(self):
        ref = {"v(a)": [1 + 0j, 1 + 0j, 1 + 0j], "v(quiet)": [1e-17 + 0j, 0j, 0j], "i(v1)": [1e-3 + 0j, 1e-3 + 0j, 1e-12 + 0j]}
        got = {"v(a)": [1 + 0j, 1 + 0j, 1 + 0j], "v(quiet)": [0j, 3e-18 + 0j, 0j], "i(v1)": [1e-3 + 0j, 1e-3 + 0j, 3e-12 + 0j]}
        e = self.error("ac", got, ref)
        self.assertLess(e["v(quiet)"], 1e-7)         # a billionth of the largest voltage is the least that counts
        self.assertLess(e["i(v1)"], 3e-3)            # and a millionth of the signal's own peak
        self.assertEqual(self.error("ac", {"v(z)": [0j, 0j, 0j]}, {"v(z)": [0j, 0j, 0j]})["v(z)"], 0.0)

    def test_an_operating_point_keeps_its_floor(self):
        e = run.compare("op", ([0.0], {"v(a)": [2e-4], "i(v1)": [2e-9]}), ([0.0], {"v(a)": [1e-4], "i(v1)": [1e-9]}), ["v(a)", "i(v1)"])
        self.assertAlmostEqual(e["v(a)"][1], 1e-4 / 1e-2)
        self.assertAlmostEqual(e["i(v1)"][1], 1e-9 / 1e-6)

    def test_a_sweep_of_another_length_never_agrees(self):
        e = run.compare("ac", ([1.0, 2.0], {"v(a)": [1 + 0j, 1 + 0j]}), (self.F, {"v(a)": [1 + 0j] * 3}), ["v(a)"])
        self.assertEqual(e["v(a)"][1], float("inf"))


class Reuse(unittest.TestCase):
    def folder(self, tmp, deck, status):
        rundir = Path(tmp) / "fu"
        rundir.mkdir()
        (rundir / "deck.cir").write_text(deck)
        (rundir / ".spiceinit").write_text(run.spiceinit(deck))
        (rundir / "status.json").write_text(json.dumps(status))
        return rundir

    def test_a_result_made_with_other_settings_of_ngspice_is_not_kept(self):
        with tempfile.TemporaryDirectory() as tmp:
            deck = "t\nv1 a 0 1 ac 1\nr1 a 0 1k\n.noise v(a) v1 dec 10 1 1meg\n.end\n"
            rundir = self.folder(tmp, deck, ["failed (exit 1)", 0.1, "Noise simulation is not (yet) supported with 'option KLU'."])
            self.assertEqual(run.stored(rundir, deck, 300)[0], "failed (exit 1)")
            (rundir / ".spiceinit").write_text(run.spiceinit(deck) + "option klu\n")
            self.assertIsNone(run.stored(rundir, deck, 300))

    def test_a_result_is_kept_for_its_own_deck_only(self):
        with tempfile.TemporaryDirectory() as tmp:
            rundir = self.folder(tmp, "t\nr1 a 0 1\n.op\n.end\n", ["ok", 0.1, ""])
            self.assertEqual(run.stored(rundir, "t\nr1 a 0 1\n.op\n.end\n", 300), ["ok", 0.1, ""])
            self.assertIsNone(run.stored(rundir, "t\n.param x=1\nr1 a 0 1\n.op\n.end\n", 300))

    def test_a_run_that_met_a_shorter_limit_is_not_kept(self):
        with tempfile.TemporaryDirectory() as tmp:
            rundir = self.folder(tmp, "t\n", ["timeout", 300, "no result after 300 s"])
            self.assertEqual(run.stored(rundir, "t\n", 300)[0], "timeout")
            self.assertIsNone(run.stored(rundir, "t\n", 900))

    def test_nothing_is_kept_in_an_unfinished_folder(self):
        with tempfile.TemporaryDirectory() as tmp:
            rundir = self.folder(tmp, "t\n", ["ok", 0.1, ""])
            (rundir / "status.json").write_text('["ok", 0.')      # cut off while it was written
            self.assertIsNone(run.stored(rundir, "t\n", 300))
            (rundir / "status.json").unlink()
            self.assertIsNone(run.stored(rundir, "t\n", 300))
            self.assertIsNone(run.stored(Path(tmp) / "absent", "t\n", 300))

    def test_a_library_written_after_the_run_is_not_kept(self):
        # What went wrong: the cell library was built again with other cells,
        # and the failure on the cells it had before stayed in the table.
        with tempfile.TemporaryDirectory() as tmp:
            cells = Path(tmp) / "cells.spice"
            cells.write_text(".subckt inv a y\n.ends\n")
            deck = f't\n.include "{cells}"\n.lib "{cells}" tt\n.op\n.end\n'
            rundir = self.folder(tmp, deck, ["ok", 0.1, ""])
            os.utime(cells, (1000, 1000))
            os.utime(rundir / "status.json", (2000, 2000))
            self.assertEqual(run.stored(rundir, deck, 300), ["ok", 0.1, ""])
            os.utime(cells, (3000, 3000))
            self.assertIsNone(run.stored(rundir, deck, 300))
            cells.unlink()
            self.assertIsNone(run.stored(rundir, deck, 300))

    def test_a_simulator_built_after_the_run_is_not_kept(self):
        with tempfile.TemporaryDirectory() as tmp:
            deck = "t\nr1 a 0 1\n.op\n.end\n"
            rundir = self.folder(tmp, deck, ["ok", 0.1, ""])
            program = Path(tmp) / "sumac"
            program.write_text("")
            os.utime(program, (1000, 1000))
            os.utime(rundir / "status.json", (2000, 2000))
            self.assertEqual(run.stored(rundir, deck, 300, program), ["ok", 0.1, ""])
            os.utime(program, (3000, 3000))
            self.assertIsNone(run.stored(rundir, deck, 300, program))
            self.assertIsNone(run.stored(rundir, deck, 300, Path(tmp) / "absent"))

    def test_a_changed_deck_is_run_again(self):
        # What went wrong: the decks gained a card, and --reuse reported the
        # failures of the decks without it.
        calls, cards = [], [["v1 a 0 1", "r1 a 0 1k"]]

        def simulate(command, rundir, text, limit):
            shutil.rmtree(rundir, ignore_errors=True)
            rundir.mkdir(parents=True)
            (rundir / "deck.cir").write_text(text)
            (rundir / ".spiceinit").write_text(run.spiceinit(text))
            calls.append(rundir.name)
            return "failed (exit 1)", 0.01, "error: unknown parameter 'mc_mm_switch'"

        def prepare(args, bench):
            return cards[0], ["op"], ["a"], ["v1"], [], []

        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(run, "simulate", simulate), \
                mock.patch.object(run, "prepare", prepare), contextlib.redirect_stdout(io.StringIO()):
            args = argparse.Namespace(root=Path(tmp), work=Path(tmp), sumac=Path(tmp) / "sumac",
                                      old=Path(tmp) / "old", reuse=True, limit=300)
            for program in (args.sumac, args.old, args.root / "install/ngspice/bin/ngspice"):
                program.parent.mkdir(parents=True, exist_ok=True)
                program.write_text("")
            run.one(args, {"id": "t"})
            first = len(calls)
            self.assertGreater(first, 0)
            run.one(args, {"id": "t"})
            self.assertEqual(len(calls), first)           # the same deck: nothing runs again
            cards[0] = [".param mc_mm_switch=0"] + cards[0]
            run.one(args, {"id": "t"})
            self.assertEqual(len(calls), 2 * first)       # another deck: every run again


def row(free, volts, amps, own_volts=0.0, own_amps=0.0):
    """A result row as run.one() builds it, with the errors of the tight pair."""
    def error(v, a):
        return {"far": {"value": v, "signal": "v(x)"}, "far_current": {"value": a, "signal": "i(v1)"}}
    return {"free": free, "runs": {"ng": {"status": "ok", "error": error(own_volts, own_amps)},
                                   "ng5": {"status": "ok"},
                                   "fu": {"status": "ok", "error": error(volts, amps), "itself": {"value": 2e-15}},
                                   "fu5": {"status": "ok", "error": error(volts, amps)}}}


class Held(unittest.TestCase):
    def test_nodes_that_only_sources_set(self):
        cards = ["v_avss avss 0 0", "v_en en avss pulse(0 3.3 100n 10n 10n)", "v_avdd avdd avss dc 3.3",
                 "Vtop top EN 1", "xdut avdd avss en out cell", "r1 out 0 1k",
                 ".subckt cell a b c d", "v1 d 0 1", "r2 a d 1k", ".ends",
                 "vsense x y 0", "e1 z 0 out 0 2", "vb GND b 1"]
        self.assertEqual(clean.held(cards), {"avss", "en", "avdd", "top", "b"})

    def test_a_circuit_without_sources(self):
        self.assertEqual(clean.held(["i1 0 a 1m", "r1 a 0 1k"]), set())


class Verdicts(unittest.TestCase):
    def test_node_voltages_decide(self):
        self.assertEqual(run.classify(row(3, 0.004, 0.5)), "agrees")      # currents are reported, not judged
        self.assertEqual(run.classify(row(3, 0.02, 0.0)), "differs")
        self.assertEqual(run.classify(row(3, 0.02, 0.0, own_volts=0.05)), "differs, ngspice with itself too")

    def test_no_agreement_on_nodes_that_sources_hold(self):
        # sbcs-dc-tsweep: five nodes, a source on each; the bias current is off by 0.92 of its range.
        self.assertEqual(run.classify(row(0, 1.3e-14, 0.92)), "differs")
        self.assertEqual(run.classify(row(0, 1.3e-14, 0.92, own_amps=25.0)), "differs, ngspice with itself too")
        self.assertEqual(run.classify(row(0, 1.3e-14, 0.004)), "agrees")
        self.assertEqual(run.classify(row(0, 0.3, 0.004)), "differs")      # a source that is not the same in both

    def test_nothing_computed_is_no_agreement(self):
        self.assertEqual(run.classify(row(0, 1e-14, None)), "no comparison")
        self.assertEqual(run.classify(row(3, None, None)), "no comparison")

    def test_rows_written_before_the_count_of_free_nodes(self):
        old = row(0, 0.004, 0.5)
        del old["free"]
        self.assertEqual(run.classify(old), "agrees")

    def test_the_table_says_what_decided(self):
        rows = [dict(row(0, 1.3e-14, 0.92, own_amps=25.0), id="held#0", analysis="dc temp 125 -55 -5"),
                dict(row(3, 0.004, 0.5), id="free#0", analysis="tran 1n 1u"),
                {"id": "refused", "class": "harness refuses", "message": "forbidden construct"}]
        for r in rows[:2]:
            r["class"] = run.classify(r)
            for tag in r["runs"]:
                r["runs"][tag]["seconds"] = 1.0
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()) as out, \
                mock.patch.object(sys, "argv", ["report.py", str(Path(tmp) / "results.json")]):
            (Path(tmp) / "results.json").write_text(json.dumps(rows))
            report.main()
        table = {line.split("|")[1].strip(): [c.strip() for c in line.split("|")[2:-1]]
                 for line in out.getvalue().splitlines()[2:]}
        self.assertEqual(table["held#0"][:9],
                         ["dc", "differs (ng too), by currents", "1e-14", "1e-14", "0", "2e-15", "0.9", "0.9", "2e+01"])
        self.assertEqual(table["free#0"][:2], ["tran", "agrees"])
        self.assertEqual(table["refused"][:3], ["-", "harness refuses", "-"])
        self.assertEqual({len(cells) for cells in table.values()}, {11})


class Tables(unittest.TestCase):
    def test_every_line_has_as_many_cells_as_the_head(self):
        # The third simulator has a column only where one was run.
        rows = [dict(row(3, 0.004, 0.5), id="free#0", analysis="tran 1n 1u"),
                {"id": "refused", "class": "harness refuses", "message": "forbidden construct"}]
        rows[0]["class"] = run.classify(rows[0])
        for tag in rows[0]["runs"]:
            rows[0]["runs"][tag]["seconds"] = 1.0
        for old, cells in ({}, 12), ({"old": {"status": "ok", "seconds": 2.0}}, 13):
            rows[0]["runs"].update(old)
            with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()) as out, \
                    mock.patch.object(sys, "argv", ["report.py", str(Path(tmp) / "results.json")]):
                (Path(tmp) / "results.json").write_text(json.dumps(rows))
                report.main()
            lines = out.getvalue().splitlines()
            self.assertEqual(len(lines), 4)
            self.assertEqual({line.count("|") - 1 for line in lines}, {cells})
            self.assertEqual("old engine s" in lines[0], bool(old))

    def test_rows_of_a_later_file_replace_those_of_the_first(self):
        # Two testbenches need a longer time limit than the rest: they are run
        # again by name, which writes a second file.
        first = [dict(row(3, None, None), id="slow#0", analysis="tran 1n 5u"),
                 dict(row(3, 0.004, 0.5), id="quick#0", analysis="tran 1n 1u")]
        first[0]["runs"]["fu5"] = {"status": "timeout", "seconds": 300, "message": "no result after 300 s"}
        again = [dict(row(3, 0.07, 0.07), id="slow#0", analysis="tran 1n 5u")]
        for r in first + again:
            r["class"] = run.classify(r)
            for tag in r["runs"]:
                r["runs"][tag].setdefault("seconds", 1.0)
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()) as out, \
                mock.patch.object(sys, "argv", ["report.py", str(Path(tmp) / "a.json"), str(Path(tmp) / "b.json")]):
            (Path(tmp) / "a.json").write_text(json.dumps(first))
            (Path(tmp) / "b.json").write_text(json.dumps(again))
            report.main()
        lines = out.getvalue().splitlines()[2:]
        self.assertEqual([line.split("|")[1].strip() for line in lines], ["slow#0", "quick#0"])
        self.assertEqual([line.split("|")[3].strip() for line in lines], ["differs", "agrees"])


class Reference(unittest.TestCase):
    """ngspice answers a .dc point it cannot solve with the end of a short
    transient, in which the sources have their time-zero values.  Such a point
    is not a solution of the sweep."""

    LOG = ("Warning: Dynamic gmin stepping failed\nNote: Starting true gmin stepping\n"
           "Warning: True gmin stepping failed\nNote: Starting source stepping\n"
           "Warning: source stepping failed\nNote: Transient op started\n"
           "Note: Transient op finished successfully\n")

    def test_substituted_points_are_counted(self):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "log.txt").write_text("Doing analysis at TEMP = 27\n" + 3 * self.LOG + "No. of Data Rows : 201\n")
            self.assertEqual(run.substituted(Path(tmp)), 3)
            (Path(tmp) / "log.txt").write_text("Note: Starting dynamic gmin stepping\nNote: Dynamic gmin stepping completed\n")
            self.assertEqual(run.substituted(Path(tmp)), 0)
            self.assertEqual(run.substituted(Path(tmp) / "absent"), 0)

    def test_the_table_marks_such_a_reference(self):
        rows = [dict(row(1, 0.9, 0.5, own_volts=0.9), id="swept#0", analysis="dc vdd 0 3 0.01"),
                dict(row(1, 0.001, 0.001), id="clean#0", analysis="dc vdd 0 3 0.01")]
        rows[0]["runs"]["ng5"]["substituted"] = 81
        for r in rows:
            r["class"] = run.classify(r)
            for tag in r["runs"]:
                r["runs"][tag]["seconds"] = 1.0
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()) as out, \
                mock.patch.object(sys, "argv", ["report.py", str(Path(tmp) / "results.json")]):
            (Path(tmp) / "results.json").write_text(json.dumps(rows))
            report.main()
        lines = out.getvalue().splitlines()
        self.assertIn("| swept#0 | dc | differs (ng too) † |", lines[2])
        self.assertIn("| clean#0 | dc | agrees |", lines[3])
        self.assertIn("†", lines[-1])
        self.assertIn("swept#0 (81)", lines[-1])

    def test_a_transient_that_began_at_no_operating_point_is_no_reference(self):
        # What went wrong: at 1e-5 ngspice found no operating point of 2am-ldo-startup, began elsewhere and ended
        # 0.08 V away, and the table said that Sumac differs.
        waves = {"ng": 1, "ng5": 2, "fu": 3}
        astray = {"substituted": 1}
        for ng, ng5, right in (({}, {}, "ng5"), ({}, astray, "ng"), (astray, {}, "ng5"), (astray, astray, "ng5")):
            self.assertEqual(run.reference("tran", {"ng": ng, "ng5": ng5}, waves), right)
        self.assertEqual(run.reference("dc", {"ng": {}, "ng5": {"substituted": 3}}, waves), "ng5")
        self.assertEqual(run.reference("tran", {"ng": {}, "ng5": {}}, {"ng": 1}), "ng")
        self.assertIsNone(run.reference("tran", {"ng": {}, "ng5": {}}, {"fu": 3}))

    def test_the_table_names_such_a_transient(self):
        r = dict(row(1, 0.001, 0.001), id="start#0", analysis="tran 1n 1u", **{"class": "agrees"})
        for tag in r["runs"]:
            r["runs"][tag]["seconds"] = 1.0
        r["runs"]["ng5"]["substituted"] = 1
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()) as out, \
                mock.patch.object(sys, "argv", ["report.py", str(Path(tmp) / "results.json")]):
            (Path(tmp) / "results.json").write_text(json.dumps([r]))
            report.main()
        lines = out.getvalue().splitlines()
        self.assertIn("| start#0 | tran | agrees ‡ |", lines[2])
        self.assertIn("start#0 (1e-5)", lines[-1])


if __name__ == "__main__":
    unittest.main()
