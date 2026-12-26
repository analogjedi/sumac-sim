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
PARTS = ["release build", "workspace tests", "Python tests", "judge's own tests", "corpus tools' tests",
         "tools' own tests", "targets' own tests", "adapter tests", "known answers", "benchmark check", "target circuits"]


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
        for suite in ("python/tests", "tests/referee", "tests/corpus", "tools", "tests/targets"):
            self.put(f"{suite}/test_it.py", SUITE)
        self.put("cosim/build.py", "")
        self.put("tests/truth/truth.py", SCRIPT.format(name="truth", good="3 of 3 checks pass", bad="FAIL one\n2 of 3 checks pass"))
        self.put("tests/referee/referee.py", SCRIPT.format(name="referee", good="pass a\npass b", bad="pass a\nFAIL b"))
        self.put("tests/targets/targets.py", SCRIPT.format(
            name="targets", good="9 of 9 checks pass: 4 of 4 known answers, 5 of 5 marks",
            bad="FAIL   mark         loop 1e-3 jitter: WORSE\n8 of 9 checks pass: 4 of 4 known answers, 4 of 5 marks"))
        self.put("tests/kit/kit.py", SCRIPT.format(
            name="devices", good="1249 of 1256 checks pass, 7 without a reference",
            bad="tt 27 C nfet_01v8: DC differs by 1.0e-02\n1248 of 1256 checks pass, 1 bad, 7 without a reference"))

    def put(self, name, text):
        path = self.repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        return path

    def check(self, *options, early="", all_="", fail="", none="", die="", kit=True, runner="", **more):
        """(exit status, {part: (verdict, detail)}, last line, all of the output)."""
        if kit:
            file = self.root / KIT
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text("")
        env = {k: v for k, v in os.environ.items() if not k.startswith("SUMAC_") and k != "PYTHON"}
        env.update(CARGO=str(self.cargo), CARGO_TARGET_DIR=str(self.root / "target"), SUMAC_REFEREE_ROOT=str(self.root),
                   # Any program that exists will do for the compilers.
                   CC=sys.executable, CXX=sys.executable, FAKE_EARLY=early, FAKE_ALL=all_, FAKE_FAIL=fail,
                   FAKE_NONE=none, FAKE_DIE=die, SUMAC_RUNNER=runner, **more)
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
        self.assertEqual(last, "OK: 0 failed, 0 skipped, 11 parts")

    def test_tests_that_did_not_run_are_counted_apart(self):
        # Cargo says that they passed. One that misses two things says so twice and is one; one without a name is one.
        status, table, last, output = self.check(early="workspace")
        self.assertEqual(status, 0)
        self.assertEqual(table["workspace tests"], ("pass", "8 ran and passed, 1 of them only in part, 2 ignored, 2 did not run\n"
                                                    "- no kit\n- no ngspice; set SUMAC_NGSPICE to its path"))
        self.assertEqual(last, "OK: 0 failed, 0 skipped, 11 parts; 2 tests did not run, see the table")
        self.assertEqual(output.index("- no kit") - output.rindex("\n", 0, output.index("- no kit")),
                         output.index("8 ran and") - output.rindex("\n", 0, output.index("8 ran and")))

    def test_those_of_all_parts_add_up(self):
        _, table, last, _ = self.check(early="workspace adapters python")
        self.assertEqual(table["Python tests"], ("pass", "1 ran and passed, 1 did not run\n- something is missing"))
        # Two each in the two runs of cargo, one in each of the five Python suites.
        self.assertEqual(last, "OK: 0 failed, 0 skipped, 11 parts; 9 tests did not run, see the table")

    def test_a_part_in_which_nothing_ran_has_not_passed(self):
        status, table, last, _ = self.check(all_="adapters python")
        self.assertEqual(status, 0)  # It has not failed either.
        self.assertEqual(table["adapter tests"],
                         ("skipped", "0 ran and passed, 2 ignored, 10 did not run\n- verilator: Verilator was not found"))
        self.assertEqual(table["Python tests"],
                         ("skipped", "0 ran and passed, 2 did not run\n- nothing is there\n- something is missing"))
        self.assertEqual(last, "OK: 0 failed, 6 skipped, 11 parts; 20 tests did not run, see the table")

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
        self.assertEqual(last, "FAILED: 1 failed, 0 skipped, 11 parts")

    def test_a_program_that_does_not_start(self):
        status, table, last, _ = self.check(fail="start")
        self.assertEqual(status, 1)
        self.assertEqual(table["release build"], ("FAIL", "it does not start: this processor lacks something"))
        self.assertEqual({row for part, row in table.items() if part != "release build"},
                         {("skipped", "the program does not start")})
        self.assertEqual(last, "FAILED: 1 failed, 10 skipped, 11 parts")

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
        for what in ("sumac --version", "truth.py", "referee.py", "targets.py", "discover -s tests/corpus"):
            self.assertIn(what, started)
        self.assertNotIn("cargo", started)
        self.assertRegex(started, r"targets\.py .*--timeout")

    def test_failing_tests_are_named(self):
        status, table, last, output = self.check(fail="workspace python")
        self.assertEqual(status, 1)
        self.assertEqual(table["workspace tests"], ("FAIL", "10 ran and passed, 1 failed, 2 ignored"))
        self.assertEqual(table["Python tests"], ("FAIL", "1 ran and passed, 1 failed"))
        self.assertIn("-- failed in tests:\n   tran::rings\n", output)
        self.assertEqual(last, "FAILED: 6 failed, 0 skipped, 11 parts")

    def test_a_suite_with_every_kind_of_result(self):
        self.put("tests/corpus/test_it.py", MIXED)
        status, table, last, _ = self.check()
        self.assertEqual(status, 1)
        self.assertEqual(table["corpus tools' tests"], ("FAIL", "1 ran and passed, 3 failed, 2 did not run\n- no kit"))
        self.assertEqual(last, "FAILED: 1 failed, 0 skipped, 11 parts; 2 tests did not run, see the table")

    def test_variables_that_change_what_a_test_program_prints(self):
        # Many who run checks by a machine set the first. Python colors its results since 3.14.
        for asked in ({"early": "workspace python"}, {"fail": "workspace python"}):
            plain = self.check(**asked)
            self.assertEqual(self.check(**asked, FORCE_COLOR="1", RUST_TEST_NOCAPTURE="1")[:3], plain[:3])

    def test_the_devices_of_the_kit(self):
        ngspice = {"SUMAC_NGSPICE": sys.executable}
        _, table, last, _ = self.check("--kit", **ngspice)
        self.assertEqual(table["kit devices"], ("pass", "1249 of 1256 checks pass, 7 without a reference"))
        self.assertEqual(last, "OK: 0 failed, 0 skipped, 12 parts")
        status, table, _, output = self.check("--kit", fail="devices", **ngspice)
        self.assertEqual((status, table["kit devices"]),
                         (1, ("FAIL", "1248 of 1256 checks pass, 1 bad, 7 without a reference")))
        self.assertIn("-- failed in kit-devices:\n   tt 27 C nfet_01v8: DC differs by 1.0e-02\n", output)

    def test_a_test_program_that_dies_says_why(self):
        # It names no test, and the programs after it push it out of the end of the log.
        status, table, last, output = self.check(die="adapters")
        self.assertEqual(status, 1)
        self.assertEqual(table["adapter tests"][0], "FAIL")
        self.assertIn("-- failed in adapters:\n   Fatal Python error: it was started twice\n   process didn't exit", output)
        self.assertEqual(last, "FAILED: 1 failed, 0 skipped, 11 parts")

    def test_a_failure_and_tests_that_did_not_run(self):
        _, _, last, _ = self.check(fail="truth", early="workspace")
        self.assertEqual(last, "FAILED: 1 failed, 0 skipped, 11 parts; 2 tests did not run, see the table")

    def test_a_run_without_a_test_fails(self):
        # A suite without a test ends with status 0 where Python is older than 3.12, and a run
        # of cargo that tested nothing does so always: neither has shown anything.
        (self.repo / "tests/corpus/test_it.py").unlink()
        status, table, last, _ = self.check(none="workspace")
        self.assertEqual(status, 1)
        self.assertEqual(table["corpus tools' tests"], ("FAIL", "0 ran and passed"))
        self.assertEqual(table["workspace tests"], ("FAIL", "0 ran and passed, 2 ignored"))
        self.assertEqual(last, "FAILED: 2 failed, 0 skipped, 11 parts")

    def test_skipped_parts(self):
        status, table, last, _ = self.check(kit=False)
        self.assertEqual(status, 0)
        self.assertEqual([p for p, (verdict, _) in table.items() if verdict == "skipped"], ["benchmark check", "target circuits"])
        self.assertEqual(last, "OK: 0 failed, 2 skipped, 11 parts")

    def test_quick(self):
        status, table, last, _ = self.check("--quick", early="workspace")
        self.assertEqual((status, list(table)), (0, PARTS))
        self.assertEqual(table["targets' own tests"], ("skipped", "--quick"))
        self.assertEqual(last, "OK: 0 failed, 9 skipped, 11 parts; 2 tests did not run, see the table")

    def test_a_build_that_fails(self):
        status, table, last, _ = self.check(fail="build")
        self.assertEqual(status, 1)
        self.assertEqual(table["target circuits"], ("skipped", "the build failed"))
        self.assertEqual(last, "FAILED: 1 failed, 10 skipped, 11 parts")


if __name__ == "__main__":
    unittest.main()
