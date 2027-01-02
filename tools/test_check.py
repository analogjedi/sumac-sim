# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Tests of tools/check: what its table and its last line say.  They need nothing
but Python.

    python3 -B tools/test_check.py

Each test puts a copy of tools/check into a small repository in a temporary folder.
A stand-in for cargo (the variable CARGO names it) and stand-ins for every script
that tools/check starts say what the real ones say, so nothing is built and no
simulator runs.
"""
import os
import re
import shlex
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

CHECK = Path(__file__).resolve().parent / "check"
KIT = "deps/open_pdks-sky130A/sky130A/libs.tech/ngspice/sky130.lib.spice"

# FAKE_EARLY, FAKE_ALL, FAKE_FAIL, FAKE_NONE and FAKE_DIE say what the stand-ins do.
SUMAC = """\
#!{python}
import os, sys
bad = "start" in os.environ.get("FAKE_FAIL", "")
if bad:
    print("error: this processor lacks something", file=sys.stderr)
sys.exit(bad)
"""
CARGO = """\
#!{python}
import os, sys
from pathlib import Path
build, adapters = sys.argv[1] == "build", "--manifest-path" in sys.argv
name = "build" if build else "adapters" if adapters else "workspace"
if build:
    sumac = Path(os.environ["CARGO_TARGET_DIR"], "release", "sumac.exe" if os.name == "nt" else "sumac")
    sumac.parent.mkdir(parents=True, exist_ok=True)
    sumac.write_text({sumac!r})
    sumac.chmod(0o755)
if not build:
    print("PYTHON names", os.environ.get("PYTHON"))
    print("build.py runs in", os.environ.get("PYTHON_FOR_BUILD_PY"))
    if name in os.environ.get("FAKE_EARLY", ""):
        # With this variable the real one prints what a test says behind the name of the test.
        print("test kit_devices ... " * ("RUST_TEST_NOCAPTURE" in os.environ) + "skipped kit_devices: no kit")
        print("skipped kit_devices: no ngspice; set SUMAC_NGSPICE to its path")
        print("skipped: no kit")
        print("in part by_hand: no ngspice; set SUMAC_NGSPICE to its path")
    if name in os.environ.get("FAKE_ALL", ""):
        print(*(f"skipped t{{k}}: verilator: Verilator was not found" for k in range(10)), sep="\\n")
    bad = name in os.environ.get("FAKE_FAIL", "")
    if bad:
        print("test tran::rings ... FAILED")
    if name in os.environ.get("FAKE_DIE", ""):
        print("Fatal Python error: it was started twice")
        print("  process didn't exit successfully: `adapters` (exit status: 1)")
        print("test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured")
        print("the next program" + 40 * "\\n")
        sys.exit(1)
    passed = 0 if name in os.environ.get("FAKE_NONE", "") else 10
    print(f"test result: {{'FAILED' if bad else 'ok'}}. {{passed}} passed; {{int(bad)}} failed; 2 ignored; 0 measured")
sys.exit(name in os.environ.get("FAKE_FAIL", ""))
"""
SUITE = """\
import os, unittest
class Test(unittest.TestCase):
    @unittest.skipIf("python" in os.environ.get("FAKE_ALL", ""), "nothing is there")
    def test_one(self):
        pass
    @unittest.skipIf("python" in os.environ.get("FAKE_EARLY", "") + os.environ.get("FAKE_ALL", ""), "something is missing")
    def test_two(self):
        self.assertNotIn("python", os.environ.get("FAKE_FAIL", ""))
"""
MIXED = """\
import unittest
class Test(unittest.TestCase):
    def test_right(self):
        pass
    def test_wrong(self):
        self.fail()
    def test_broken(self):
        raise KeyError
    def test_broken_too(self):
        raise KeyError
    @unittest.skip("no kit")
    def test_early(self):
        pass
    @unittest.skip("no kit")
    def test_early_too(self):
        pass
"""
SCRIPT = """\
import os, sys
bad = {name!r} in os.environ.get("FAKE_FAIL", "")
print({bad!r} if bad else {good!r})
sys.exit(bad)
"""
# Says which options it got, as the last line, and checks --expected.
BITS = """\
import os, sys
from pathlib import Path
bad = "bits" in os.environ.get("FAKE_FAIL", "")
other = "other-bits" in os.environ.get("FAKE_FAIL", "")
digest = "fedcba9876543210" if other else "0123456789abcdef"
print("commit 1111")
if bad:
    print("FAIL mesh: 0123456789abcdef in the command with one thread, fedcba9876543210 in the library with 4")
where = sys.argv[sys.argv.index("--expected") + 1]
expected = Path(where).read_text()
mismatch = f"digest {digest} of 26 decks" not in expected
if mismatch:
    print(f"FAIL digest is {digest} of 26 decks, expected 0123456789abcdef of 26 decks ({where})")
    print(f"FAIL if this change is meant to alter the bits, put 'digest {digest} of 26 decks' in {where}")
options = [a for a in sys.argv[1:] if a.startswith("--") or a.endswith((".log", ".spice", ".txt"))]
tail = f"; OTHER BITS than in {where} (update {where} if meant)" * mismatch
print(f"digest {digest} of 26 decks", *options, end=tail + "\\n")
sys.exit(bad or mismatch)
"""
# A comparison of --kit: a kit is there if FAKE_KITS names it, and "classic", our own cards, always.  What it was called with
# goes to a file.  FAKE_KITS can also say that ngspice lacks a file, for some devices of SG13G2 or for all that were asked for.
COMPARISON = """\
import os, sys
name = " ".join([os.path.basename(sys.argv[0]), *sys.argv[1:3]]) if "--kit" in sys.argv else "foundry.py"
with open(os.environ["FAKE_CALLS"], "a") as calls:
    print(*sys.argv, "ROOT=" + os.environ["SUMAC_REFEREE_ROOT"], file=calls)
kit = next(k for k in ("sky130", "gf180", "classic", "vbic", "ihp_hbt", "ihp", "foundry") if k in name)
if kit not in os.environ.get("FAKE_KITS", "").split() + ["classic"]:
    print(f"skipped: the kit {{kit}} is not at some place")
    sys.exit(77)
bad = kit in os.environ.get("FAKE_FAIL", "").split()
if bad:
    print({{"sky130": "tt 27 C nfet_01v8: DC differs by 1.0e-05: terminal d",
           "gf180": "typical -40 C nplus_u: noise differs by 1.0e+00: terminal 1",
           "classic": "cards 27 C n1_gate: AC differs by 1.0e-02: terminal g",
           "vbic": "cards 27 C plain, at rest: thermal differs by 1.0e-03: as is",
           "ihp_hbt": "hbt_typ 27 C npn13G2_5t, warm: DC differs by 1.0e-03: terminal t",
           "ihp": "dio_tt 27 C isolbox: DC differs by 1.0e-03: terminal p",
           "foundry": "nfet_03v3 typical 25 C: drain currents: sumac refuses: no such model"}}[kit])
if kit == "ihp" and "nothing" in os.environ["FAKE_KITS"]:
    print("skipped: ngspice has a result for none of them: no psp103.osdi")
    print("0 of 9 checks pass, 9 not compared: no psp103.osdi")
    sys.exit(77)
if kit == "ihp" and "no_osdi" in os.environ["FAKE_KITS"]:
    print("not compared: sg13_lv_nmos: it has to be compiled")
    print("5 of 9 checks pass" + ", 1 bad" * bad + ", 3 not compared: no psp103.osdi")
elif kit == "foundry":
    print(f"7 comparisons with the foundry, 2 quantities, {{int(bad)}} bad")
else:
    print("6 of 9 checks pass, 1 bad, 2 without a reference" if bad else "7 of 9 checks pass, 2 without a reference")
sys.exit(bad)
"""
# What compares with ngspice alone: it stops where that is not named.
VBIC = """\
import os, sys
if "--ngspice" not in sys.argv:
    print("skipped: it needs ngspice")
    sys.exit(77)
bad = "transistor" in os.environ.get("FAKE_FAIL", "")
print("WRONG C17 Gummel: off by 1.0e+00" * bad)
print(f"{8 - bad} of 8 comparisons with ngspice pass")
sys.exit(bad)
"""
PARTS = ["release build", "workspace tests", "same bits", "Python tests", "fuzzer's own tests", "fuzzer's fixed seeds",
         "judge's own tests", "corpus tools' tests", "tools' own tests", "targets' own tests", "digests' own tests",
         "kit tools' tests", "foundry tool's tests", "power judge's tests", "adapter tests", "known answers",
         "analyses and sources", "open circuits", "power circuits", "power circuits (fast)", "circuit families (fast)",
         "VBIC model", "VBIC circuits", "benchmark check",
         "target circuits"]
KITS = ["SKY130 devices", "GF180 devices", "classic devices", "VBIC cards", "IHP bipolars", "IHP devices", "GF180 foundry"]


class Check(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.repo = self.root / "repository"
        self.put("tools/check", CHECK.read_text())
        sumac = SUMAC.format(python=sys.executable)
        self.cargo = self.put("cargo", CARGO.format(python=sys.executable, sumac=sumac))
        self.cargo.chmod(0o755)
        for suite in ("python/tests", "tests/fuzz", "tests/fuzz/seeds", "tests/referee", "tests/corpus", "tools", "tests/targets",
                      "tests/bits", "tests/kit", "tests/foundry", "tests/power"):
            self.put(f"{suite}/test_it.py", SUITE)
        for script in ("tests/kit/kit.py", "tests/foundry/foundry.py"):
            self.put(script, COMPARISON.format())
        self.calls = self.root / "calls"
        self.put("cosim/build.py", "")
        self.put("tests/bits/bits.py", BITS)
        self.put("tests/bits/expected.txt", "digest 0123456789abcdef of 26 decks\n")
        self.put("tests/truth/truth.py", SCRIPT.format(name="truth", good="3 of 3 checks pass", bad="FAIL one\n2 of 3 checks pass"))
        self.put("tests/cards/cards.py", SCRIPT.format(name="cards", good="8 of 8 checks pass", bad="FAIL   a sweep: off\n7 of 8 checks pass"))
        for judge in ("open", "start", "rise"):
            self.put(f"tests/open/{judge}.py", SCRIPT.format(
                name=judge, good="100 circuits, 0 wrong", bad="WRONG 7: v(a) = 1 instead of 2\n100 circuits, 1 wrong"))
        self.put("tests/power/power.py", SCRIPT.format(
            name="converters", good="40 runs: 38 right, 1 WRONG, 1 stop; 0 worse than expected",
            bad="FAIL llc 0.001 stop\n40 runs: 37 right, 1 WRONG, 2 stop; 1 worse than expected"))
        self.put("tests/families/families.py", SCRIPT.format(
            name="families", good="of 1730 settings 0 are worse than expected, 0 better and 0 not in expected-fast.txt",
            bad="WORSE than expected (right): ringphase: 10.5 periods 0.01: ('WRONG', 'off')\nof 1730 settings 1 are worse than expected, 0 better and 0 not in expected-fast.txt"))
        self.put("tests/vbic/vbic.py", VBIC)
        self.put("tests/vbic/circuits.py", SCRIPT.format(
            name="mirror", good="11 circuits: 5 of 5 comparisons pass",
            bad="WRONG mirror, .dc: off by 2.0e-04\n11 circuits: 4 of 5 comparisons pass"))
        self.put("tests/referee/referee.py", SCRIPT.format(name="referee", good="pass a\npass b", bad="pass a\nFAIL b"))
        self.put("tests/targets/targets.py", SCRIPT.format(
            name="targets", good="9 of 9 checks pass: 4 of 4 known answers, 5 of 5 marks",
            bad="FAIL   mark         loop 1e-3 jitter: WORSE\n8 of 9 checks pass: 4 of 4 known answers, 4 of 5 marks"))

    def put(self, name, text):
        path = self.repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        return path

    def check(self, *options, early="", all_="", fail="", none="", die="", kit=True, runner="",
              kits="sky130 gf180 vbic ihp_hbt ihp foundry", ngspice=True, **more):
        """(exit status, {part: (verdict, detail)}, last line, all of the output)."""
        if kit:
            file = self.root / KIT
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text("")
        env = {k: v for k, v in os.environ.items() if not k.startswith("SUMAC_") and k != "PYTHON"}
        env.update(CARGO=str(self.cargo), CARGO_TARGET_DIR=str(self.root / "target"), SUMAC_REFEREE_ROOT=str(self.root),
                   # Any program that exists will do for the compilers.
                   CC=sys.executable, CXX=sys.executable, FAKE_EARLY=early, FAKE_ALL=all_, FAKE_FAIL=fail,
                   FAKE_NONE=none, FAKE_DIE=die, FAKE_KITS=kits, FAKE_CALLS=str(self.calls), SUMAC_RUNNER=runner, **more)
        if ngspice:
            env["SUMAC_NGSPICE"] = sys.executable
        done = subprocess.run([sys.executable, "-B", str(self.repo / "tools/check"), *options], env=env,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, universal_newlines=True)
        lines = done.stdout.splitlines()
        self.assertIn("summary", lines, done.stdout)
        table = {}
        for line in lines[lines.index("summary") + 1:-1]:
            missing = re.match(r"\s{30,}(- .*)$", line)
            if missing:
                table[part] = table[part][0], table[part][1] + "\n" + missing.group(1)
                continue
            part, verdict, rest = re.match(r"  (.+?)\s+(pass|FAIL|skipped)\s*(.*)$", line).groups()
            table[part] = verdict, re.sub(r"^\d+ s\s*", "", rest)
        return done.returncode, table, lines[-1], done.stdout

    def test_all_parts_pass(self):
        status, table, last, _ = self.check()
        self.assertEqual(status, 0)
        self.assertEqual(list(table), PARTS)
        self.assertEqual({verdict for verdict, _ in table.values()}, {"pass"})
        self.assertEqual(table["workspace tests"][1], "10 ran and passed, 2 ignored")
        self.assertEqual(table["Python tests"][1], "2 ran and passed")
        self.assertEqual(table["target circuits"][1], "9 of 9 checks pass: 4 of 4 known answers, 5 of 5 marks")
        self.assertEqual(last, "OK: 0 failed, 0 skipped, 25 parts")

    def test_both_kits(self):
        status, table, last, _ = self.check("--kit")
        self.assertEqual((status, list(table)), (0, PARTS + KITS))
        self.assertEqual([table[k] for k in KITS], [("pass", "7 of 9 checks pass, 2 without a reference")] * 6 +
                                                   [("pass", "7 comparisons with the foundry, 2 quantities, 0 bad")])
        self.assertEqual(last, "OK: 0 failed, 0 skipped, 32 parts")
        last = f"--ngspice {sys.executable} ROOT={self.root.resolve()}"
        self.assertEqual([line.endswith(last) for line in self.calls.read_text().splitlines()], [True] * 7)

    def test_a_kit_that_is_not_there(self):
        status, table, last, output = self.check("--kit", kits="gf180")
        self.assertEqual(status, 0)
        self.assertEqual([table[k] for k in KITS], [
            ("skipped", "the kit sky130 is not at some place"), ("pass", "7 of 9 checks pass, 2 without a reference"),
            ("pass", "7 of 9 checks pass, 2 without a reference"),
            ("skipped", "the kit vbic is not at some place"), ("skipped", "the kit ihp_hbt is not at some place"),
            ("skipped", "the kit ihp is not at some place"),
            ("skipped", "the kit foundry is not at some place")])
        self.assertEqual(last, "OK: 0 failed, 5 skipped, 32 parts")
        self.assertNotIn("-- failed", output)

    def test_devices_that_were_not_compared(self):
        """Where ngspice lacks a file for some devices the table says how many and which file, and so does the last line."""
        kits = "sky130 gf180 vbic ihp_hbt ihp foundry "
        status, table, last, _ = self.check("--kit", kits=kits + "no_osdi")
        self.assertEqual(status, 0)
        self.assertEqual(table["IHP devices"], ("pass", "5 of 9 checks pass, 3 not compared: no psp103.osdi"))
        self.assertEqual(last, "OK: 0 failed, 0 skipped, 32 parts; 3 checks of devices were not made, see the table")
        status, table, last, _ = self.check("--kit", kits=kits + "nothing")
        self.assertEqual(status, 0)
        self.assertEqual(table["IHP devices"], ("skipped", "ngspice has a result for none of them: no psp103.osdi"))
        self.assertEqual(last, "OK: 0 failed, 1 skipped, 32 parts")

    def test_kits_without_ngspice(self):
        """The foundry's results need none."""
        status, table, _, _ = self.check("--kit", ngspice=False)
        self.assertEqual(status, 0)
        self.assertEqual([table[k][0] for k in KITS], ["skipped"] * 6 + ["pass"])
        self.assertNotIn("--ngspice", self.calls.read_text())

    def test_a_device_that_fails_is_named(self):
        for kit, part, said in (("sky130", KITS[0], "tt 27 C nfet_01v8: DC differs"),
                                ("gf180", KITS[1], "typical -40 C nplus_u: noise differs"),
                                ("classic", KITS[2], "cards 27 C n1_gate: AC differs"),
                                ("vbic", KITS[3], "cards 27 C plain, at rest: thermal differs"),
                                ("ihp_hbt", KITS[4], "hbt_typ 27 C npn13G2_5t, warm: DC differs"),
                                ("ihp", KITS[5], "dio_tt 27 C isolbox: DC differs"),
                                ("foundry", KITS[6], "nfet_03v3 typical 25 C: drain currents: sumac refuses")):
            status, table, last, output = self.check("--kit", fail=kit)
            self.assertEqual(status, 1)
            self.assertEqual([p for p, (verdict, _) in table.items() if verdict == "FAIL"], [part])
            self.assertRegex(output, rf"-- failed in \S+:\n   {said}")
            self.assertRegex(table[part][1], "1 bad")
            self.assertEqual(last, "FAILED: 1 failed, 0 skipped, 32 parts")

    def test_tests_that_did_not_run_are_counted_apart(self):
        # Cargo says that they passed. One that misses two things says so twice and is one; one without a name is one.
        status, table, last, output = self.check(early="workspace")
        self.assertEqual(status, 0)
        self.assertEqual(table["workspace tests"], ("pass", "8 ran and passed, 1 of them only in part, 2 ignored, 2 did not run\n"
                                                    "- no kit\n- no ngspice; set SUMAC_NGSPICE to its path"))
        self.assertEqual(last, "OK: 0 failed, 0 skipped, 25 parts; 2 tests did not run, see the table")
        self.assertEqual(output.index("- no kit") - output.rindex("\n", 0, output.index("- no kit")),
                         output.index("8 ran and") - output.rindex("\n", 0, output.index("8 ran and")))

    def test_those_of_all_parts_add_up(self):
        _, table, last, _ = self.check(early="workspace adapters python")
        self.assertEqual(table["Python tests"], ("pass", "1 ran and passed, 1 did not run\n- something is missing"))
        # Two each in the two runs of cargo, one in each of the eleven Python suites.
        self.assertEqual(last, "OK: 0 failed, 0 skipped, 25 parts; 15 tests did not run, see the table")

    def test_a_part_in_which_nothing_ran_has_not_passed(self):
        status, table, last, _ = self.check(all_="adapters python")
        self.assertEqual(status, 0)  # It has not failed either.
        self.assertEqual(table["adapter tests"],
                         ("skipped", "0 ran and passed, 2 ignored, 10 did not run\n- verilator: Verilator was not found"))
        self.assertEqual(table["Python tests"],
                         ("skipped", "0 ran and passed, 2 did not run\n- nothing is there\n- something is missing"))
        self.assertEqual(last, "OK: 0 failed, 12 skipped, 25 parts; 32 tests did not run, see the table")

    def test_the_python_of_the_models_is_left_to_build_py(self):
        # Whoever names one with PYTHON gets it, conda's too, and conda's may well be the one that runs this.
        self.check()
        log = (self.root / "target/check/adapters.log").read_text()
        self.assertIn("PYTHON names None\n", log)
        # Any will do to run build.py itself, and there may be no python3 in the PATH.
        self.assertIn(f"build.py runs in {sys.executable}\n", log)

    def test_a_failing_part(self):
        status, table, last, output = self.check(fail="targets")
        self.assertEqual(status, 1)
        self.assertEqual([p for p, (verdict, _) in table.items() if verdict != "pass"], ["target circuits"])
        self.assertEqual(table["target circuits"], ("FAIL", "8 of 9 checks pass: 4 of 4 known answers, 4 of 5 marks"))
        self.assertIn("-- failed in targets:\n   FAIL   mark         loop 1e-3 jitter: WORSE\n", output)
        self.assertEqual(last, "FAILED: 1 failed, 0 skipped, 25 parts")

    def test_a_failing_judge_of_three(self):
        status, table, _, output = self.check(fail="rise")
        self.assertEqual(status, 1)
        self.assertEqual(table["open circuits"], ("FAIL", "100 circuits, 0 wrong; 100 circuits, 0 wrong; 100 circuits, 1 wrong"))
        self.assertIn("-- failed in open-circuits-rise:\n   WRONG 7: v(a) = 1 instead of 2\n", output)

    def test_a_program_that_does_not_start(self):
        status, table, last, _ = self.check(fail="start")
        self.assertEqual(status, 1)
        self.assertEqual(table["release build"], ("FAIL", "it does not start: this processor lacks something"))
        self.assertEqual({row for part, row in table.items() if part != "release build"},
                         {("skipped", "the program does not start")})
        self.assertEqual(last, "FAILED: 1 failed, 24 skipped, 25 parts")

    def test_programs_go_through_the_runner(self):
        log = self.root / "log"
        runner = self.put("runner", f"""\
import subprocess, sys
with open({str(log)!r}, "a") as log:
    print(*sys.argv[1:], file=log)
sys.exit(subprocess.run(sys.argv[1:]).returncode)
""")
        status, table, _, _ = self.check(runner=f"{shlex.quote(sys.executable)} {shlex.quote(str(runner))}")
        self.assertEqual((status, {verdict for verdict, _ in table.values()}), (0, {"pass"}))
        started = log.read_text()
        for what in ("sumac --version", "bits.py", "truth.py", "cards.py", "open.py", "start.py", "rise.py", "power.py",
                     "families.py", "vbic.py", "circuits.py", "referee.py",
                     "targets.py", "discover -s tests/corpus"):
            self.assertIn(what, started)
        self.assertNotIn("cargo", started)
        self.assertRegex(started, r"targets\.py .*--timeout")
        self.assertRegex(started, r"power\.py .*--limit")
        self.assertRegex(started, r"families\.py .*--timeout")

    def test_a_switch_that_differs_from_other_simulators(self):
        status, table, _, output = self.check(fail="cards")
        self.assertEqual((status, table["analyses and sources"]), (1, ("FAIL", "7 of 8 checks pass")))
        self.assertIn("-- failed in analyses-and-sources:\n   FAIL   a sweep: off\n", output)

    def test_a_power_circuit_that_got_worse(self):
        status, table, _, output = self.check(fail="converters")
        self.assertEqual((status, table["power circuits"]),
                         (1, ("FAIL", "40 runs: 37 right, 1 WRONG, 2 stop; 1 worse than expected")))
        self.assertEqual(table["power circuits (fast)"],
                         ("FAIL", "40 runs: 37 right, 1 WRONG, 2 stop; 1 worse than expected"))
        self.assertIn("-- failed in power:\n   FAIL llc 0.001 stop\n", output)

    def test_a_fast_family_that_got_worse(self):
        status, table, _, output = self.check(fail="families")
        self.assertEqual((status, table["circuit families (fast)"]),
                         (1, ("FAIL", "of 1730 settings 1 are worse than expected, 0 better and 0 not in expected-fast.txt")))
        self.assertIn("-- failed in families-fast:\n   WORSE than expected (right): ringphase: 10.5 periods 0.01", output)

    def test_a_transistor_that_differs_from_ngspice(self):
        self.assertEqual(self.check()[1]["VBIC model"], ("pass", "8 of 8 comparisons with ngspice pass"))
        status, table, _, output = self.check(fail="transistor")
        self.assertEqual((status, table["VBIC model"]), (1, ("FAIL", "7 of 8 comparisons with ngspice pass")))
        self.assertIn("-- failed in vbic:\n   WRONG C17 Gummel: off by 1.0e+00\n", output)
        status, table, last, _ = self.check(ngspice=False)
        self.assertEqual((status, table["VBIC model"][0]), (0, "skipped"))
        self.assertEqual(last, "OK: 0 failed, 1 skipped, 25 parts")

    def test_a_circuit_of_transistors_that_differs(self):
        # Its references are stored: it needs no ngspice.
        self.assertEqual(self.check(ngspice=False)[1]["VBIC circuits"], ("pass", "11 circuits: 5 of 5 comparisons pass"))
        status, table, _, output = self.check(fail="mirror")
        self.assertEqual((status, table["VBIC circuits"]), (1, ("FAIL", "11 circuits: 4 of 5 comparisons pass")))
        self.assertIn("-- failed in vbic-circuits:\n   WRONG mirror, .dc: off by 2.0e-04\n", output)

    def test_same_bits(self):
        # The digest stands in the table, --quick has it too, and without the kit there is one digest less.
        _, table, _, _ = self.check("--quick", kit=False)
        self.assertEqual(table["same bits"], ("pass", "digest 0123456789abcdef of 26 decks --work --expected tests/bits/expected.txt"))
        self.assertIn("--kit", self.check()[1]["same bits"][1])
        status, table, _, output = self.check(fail="bits")
        self.assertEqual((status, table["same bits"][0]), (1, "FAIL"))
        self.assertIn("-- failed in same-bits:\n   FAIL mesh: 0123456789abcdef in the command with one thread", output)

    def test_other_bits_than_expected(self):
        status, table, _, output = self.check("--quick", fail="other-bits", kit=False)
        self.assertEqual((status, table["same bits"][0]), (1, "FAIL"))
        self.assertIn("OTHER BITS than in tests/bits/expected.txt (update tests/bits/expected.txt if meant)", table["same bits"][1])
        self.assertIn("FAIL digest is fedcba9876543210 of 26 decks, expected 0123456789abcdef of 26 decks (tests/bits/expected.txt)", output)
        self.assertIn("put 'digest fedcba9876543210 of 26 decks' in tests/bits/expected.txt", output)

    def test_same_bits_as_another_machine(self):
        log = self.put("other.log", "commit 1111\n")
        _, table, _, _ = self.check("--quick", "--same-bits-as", str(log), kit=False)
        copy = self.root.resolve() / "target/check/same-bits-other.log"
        self.assertEqual(table["same bits"],
                         ("pass", f"digest 0123456789abcdef of 26 decks --work --expected tests/bits/expected.txt --against {copy}"))
        self.assertEqual(copy.read_text(), log.read_text())
        done = subprocess.run([sys.executable, "-B", str(self.repo / "tools/check"), "--same-bits-as", str(self.root / "no.log")],
                              env=dict(os.environ, CARGO_TARGET_DIR=str(self.root / "target")), stderr=subprocess.PIPE, text=True)
        self.assertEqual(done.returncode, 2)
        self.assertIn("--same-bits-as: there is no file", done.stderr)

    def test_failing_tests_are_named(self):
        status, table, last, output = self.check(fail="workspace python")
        self.assertEqual(status, 1)
        self.assertEqual(table["workspace tests"], ("FAIL", "10 ran and passed, 1 failed, 2 ignored"))
        self.assertEqual(table["Python tests"], ("FAIL", "1 ran and passed, 1 failed"))
        self.assertIn("-- failed in tests:\n   tran::rings\n", output)
        self.assertEqual(last, "FAILED: 12 failed, 0 skipped, 25 parts")

    def test_a_suite_with_every_kind_of_result(self):
        self.put("tests/corpus/test_it.py", MIXED)
        status, table, last, _ = self.check()
        self.assertEqual(status, 1)
        self.assertEqual(table["corpus tools' tests"], ("FAIL", "1 ran and passed, 3 failed, 2 did not run\n- no kit"))
        self.assertEqual(last, "FAILED: 1 failed, 0 skipped, 25 parts; 2 tests did not run, see the table")

    def test_variables_that_change_what_a_test_program_prints(self):
        # Many who run checks by a machine set the first. Python colors its results since 3.14.
        for asked in ({"early": "workspace python"}, {"fail": "workspace python"}):
            plain = self.check(**asked)
            self.assertEqual(self.check(**asked, FORCE_COLOR="1", RUST_TEST_NOCAPTURE="1")[:3], plain[:3])

    def test_a_test_program_that_dies_says_why(self):
        # It names no test, and the programs after it push it out of the end of the log.
        status, table, last, output = self.check(die="adapters")
        self.assertEqual(status, 1)
        self.assertEqual(table["adapter tests"][0], "FAIL")
        self.assertIn("-- failed in adapters:\n   Fatal Python error: it was started twice\n   process didn't exit", output)
        self.assertEqual(last, "FAILED: 1 failed, 0 skipped, 25 parts")

    def test_a_failure_and_tests_that_did_not_run(self):
        _, _, last, _ = self.check(fail="truth", early="workspace")
        self.assertEqual(last, "FAILED: 1 failed, 0 skipped, 25 parts; 2 tests did not run, see the table")

    def test_a_run_without_a_test_fails(self):
        # A suite without a test ends with status 0 where Python is older than 3.12, and a run
        # of cargo that tested nothing does so always: neither has shown anything.
        (self.repo / "tests/corpus/test_it.py").unlink()
        status, table, last, _ = self.check(none="workspace")
        self.assertEqual(status, 1)
        self.assertEqual(table["corpus tools' tests"], ("FAIL", "0 ran and passed"))
        self.assertEqual(table["workspace tests"], ("FAIL", "0 ran and passed, 2 ignored"))
        self.assertEqual(last, "FAILED: 2 failed, 0 skipped, 25 parts")

    def test_skipped_parts(self):
        status, table, last, _ = self.check(kit=False)
        self.assertEqual(status, 0)
        self.assertEqual([p for p, (verdict, _) in table.items() if verdict == "skipped"], ["benchmark check", "target circuits"])
        self.assertEqual(last, "OK: 0 failed, 2 skipped, 25 parts")

    def test_quick(self):
        status, table, last, _ = self.check("--quick", early="workspace")
        self.assertEqual((status, list(table)), (0, PARTS))
        self.assertEqual(table["targets' own tests"], ("skipped", "--quick"))
        self.assertEqual(last, "OK: 0 failed, 22 skipped, 25 parts; 2 tests did not run, see the table")

    def test_a_build_that_fails(self):
        status, table, last, _ = self.check("--kit", fail="build")
        self.assertEqual((status, list(table)), (1, PARTS + KITS))
        for part in ("target circuits", *KITS):
            self.assertEqual(table[part], ("skipped", "the build failed"))
        self.assertEqual(last, "FAILED: 1 failed, 31 skipped, 32 parts")


if __name__ == "__main__":
    unittest.main()
