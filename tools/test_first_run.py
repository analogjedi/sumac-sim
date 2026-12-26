# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Tests of tools/first-run: what it says is missing, what it refuses to unpack, and what stands in its report.
They need nothing but Python.

    python3 -B tools/test_first_run.py

Some put a copy of tools/first-run into a small repository in a temporary folder, with stand-ins for Rust, the
simulator, ngspice, tools/wp.py and tools/check that say what the real ones say, and with nothing else in the PATH.
The others call its functions.  Nothing is built and nothing is downloaded.
"""
import contextlib
import hashlib
import importlib.machinery
import importlib.util
import io
import json
import os
import platform
import re
import shutil
import signal
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

REPO = Path(__file__).resolve().parent.parent
FIRST_RUN = REPO / "tools/first-run"

# FAKE_FAIL and FAKE_WRONG say what the stand-ins do.
CARGO = """\
import os, platform, subprocess, sys
from pathlib import Path
if "wait" in os.environ.get("FAKE_FAIL", ""):
    child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(100)"])
    Path(os.environ["HOME"], "child").write_text(f"{{child.pid}}\\n")
    child.wait()
if "build" in os.environ.get("FAKE_FAIL", ""):
    print(f"error: home={{os.environ['HOME']}} user={{os.environ['LOGNAME']}} host={{platform.node()}} here={{os.getcwd()}}")
    sys.exit(101)
program = Path(os.environ["CARGO_TARGET_DIR"], "release/sumac")
program.parent.mkdir(parents=True, exist_ok=True)
program.write_text({sumac!r})
program.chmod(0o755)
"""
SUMAC = """\
import os, sys
from pathlib import Path
if sys.argv[1] == "--version":
    sys.exit(print("sumac 0.0.2"))
deck = Path(sys.argv[2]).name
if deck in os.environ.get("FAKE_FAIL", ""):
    sys.exit(f"error: {deck}: no convergence")
swing = [k % 4 in (1, 2) for k in range(64)]
plots = {"rc.cir": [{"time": [0, 5e-6], "out": [0, 0.93 if deck in os.environ.get("FAKE_WRONG", "") else 0.993259]},
                    {"onoise_total": [2.0356e-6]}],
         "bandgap.cir": [{"temp-sweep": [-40, 40, 125], "ref": [1.22201, 1.22394, 1.223]}],
         "ring.cir": [{"time": [k * 399.4e-12 / 4 for k in range(64)], "a": swing}],
         "buck.cir": [{"time": [0, 1e-3], "eta": [0, 0.96749]}]}[deck]
with open(sys.argv[4], "w") as raw:
    for columns in plots:
        rows = list(zip(*columns.values()))
        print("Title: x\\nPlotname: x\\nFlags: real", f"No. Variables: {len(columns)}", f"No. Points: {len(rows)}", "Variables:",
              *(f"\\t{k}\\t{name}\\tvoltage" for k, name in enumerate(columns)), "Values:", sep="\\n", file=raw)
        for k, row in enumerate(rows):
            print(k, *map(float, row), file=raw)
"""
# What tools/wp.py wrote once, with other numbers and one run that failed.
RUN = {"step": 1.0, "worst": "delay_7_s", "steps": 1931, "rejected": 31, "evaluations": 833, "unknowns": 68}
RACE = {"load_start": [0.1, 0.2, 0.3], "load_end": [0.4, 0.3, 0.3], "threads": 1, "repeats": 3, "cases": {
    "strongarm": {
        "sumac": [
            {**RUN, "reltol": 1e-3, "error": 2.89e-3, "time_s": 0.0197, "wall_s": 0.21},
            {**RUN, "reltol": 1e-4, "error": 1.59e-3, "time_s": 0.0416, "wall_s": 0.23}],
        "ngspice": [
            {**RUN, "reltol": 1e-3, "error": 4.85e-3, "time_s": 0.0478, "wall_s": 1.52},
            {**RUN, "reltol": 1e-4, "error": 4.72e-3, "time_s": 0.0540, "wall_s": 1.53}],
        "ratio:sumac/ngspice": "0.41x at <=0.03, 0.41x at <=0.01, only baseline reaches <=0.003"},
    "dickson": {
        "sumac": [
            {**RUN, "reltol": 1e-3, "error": 4.75e-3, "time_s": 0.15, "wall_s": 0.4},
            {**RUN, "reltol": 1e-4, "error": 2.2e-4, "time_s": 0.2, "wall_s": 0.5}],
        "ngspice": [
            {"reltol": 1e-3, "step": 1.0, "failed": "ngspice failed on dickson (exit 1)"},
            {**RUN, "reltol": 1e-4, "error": 8.14e-4, "time_s": 0.1, "wall_s": 1.6}]},
    "sc_integrator": {
        "sumac": [{**RUN, "reltol": 1e-3, "error": 2.23e-3, "time_s": 0.262, "wall_s": 0.4}],
        "ngspice": [{**RUN, "reltol": 1e-3, "error": 4.01e-3, "time_s": 0.241, "wall_s": 1.7}]},
    "ring31": {
        "sumac": [{**RUN, "reltol": 1e-3, "error": 1.39e-3, "time_s": 0.4138, "wall_s": 0.6}],
        "ngspice": [{**RUN, "reltol": 1e-3, "error": 1.02e-2, "time_s": 0.3819, "wall_s": 1.9}]},
    "adder_1000": {
        "sumac": [{**RUN, "reltol": 1e-3, "error": 3.74e-4, "time_s": 3.0322, "wall_s": 3.6}],
        "ngspice": [{**RUN, "reltol": 1e-3, "error": 4.13e-3, "time_s": 4.291, "wall_s": 6.1}]}}}
WP = """\
import json, os, sys
race = json.loads({race!r})
wanted = sys.argv[sys.argv.index("--cases") + 1].split(",")
race["cases"] = {{name: runs for name, runs in race["cases"].items() if name in wanted}}
if "race" in os.environ.get("FAKE_FAIL", ""):
    sys.exit("nothing was measured for: " + ", ".join(wanted))
open(sys.argv[sys.argv.index("--out") + 1], "w").write(json.dumps(race))
"""
CHECK = """\
import os, signal, sys
bad = "check" in os.environ.get("FAKE_FAIL", "")
if "cut" in os.environ.get("FAKE_FAIL", ""):
    os.kill(os.getppid(), signal.SIGKILL)
logs = os.environ["CARGO_TARGET_DIR"] + "/check/"
print(f"== build: running, log in {logs}build.log\\n== tests: running, log in {logs}tests.log")
if bad:
    print("-- failed in tests:\\n   tran::rings\\n-- end of the log:\\ntest result: FAILED")
print("\\nsummary\\n  release build        pass       37 s  \\n  workspace tests      " + ("FAIL" if bad else "pass")
      + "      392 s  763 ran and passed, 6 ignored")
print("  adapter tests        pass       19 s  8 ran and passed, 22 did not run\\n" + 41 * " " + "- verilator: Verilator was not found")
print("  kit devices          skipped           it needs the kit and ngspice")
print(f"{'FAILED' if bad else 'OK'}: {int(bad)} failed, 1 skipped, 4 parts; 22 tests did not run, see the table")
sys.exit(bad)
"""
# What the report sends somebody to. It says how it was called: "there" for a file that is, and so for the kit and ngspice.
REST = """\
import os, sys
from pathlib import Path
root = os.environ["SUMAC_REFEREE_ROOT"]
needs = [root + "/deps/open_pdks-sky130A/sky130A/libs.tech/ngspice/sky130.lib.spice", root + "/install/ngspice/bin/ngspice"]
print(Path(sys.argv[0]).name, *(("there" if Path(a).exists() else a) if "/" in a else a for a in [*sys.argv[1:], *needs]))
"""
BUILD = """\
import os, sys
if "models" in os.environ.get("FAKE_FAIL", ""):
    sys.exit(print(f"python: no Python was found: {os.environ['HOME']}/miniconda3/bin/python3 (3.11.4) is conda's") or 1)
print("build.py: models in Python run in /usr/bin/python3 (3.10.12)", file=sys.stderr)
"""


def load():
    """tools/first-run as a module, although its name is not one."""
    loader = importlib.machinery.SourceFileLoader("first_run", str(FIRST_RUN))
    module = importlib.util.module_from_spec(importlib.util.spec_from_loader("first_run", loader))
    with mock.patch.object(sys, "dont_write_bytecode", True):
        loader.exec_module(module)
    return module


class Whole(unittest.TestCase):
    """All of it, among stand-ins."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        # A blank in the way, as many people have one.
        self.home = Path(folder.name).resolve() / "home/zaphod"
        self.repo = self.home / "my things/repository"
        self.path = self.home / "path"
        for name in ("tools/first-run", "examples/look.py", "tests/referee/rawfile.py", "tests/referee/cases.py",
                     "tests/referee/measure.py"):
            self.put(self.repo / name, (REPO / name).read_text(encoding="utf-8"))
        self.put(self.repo / "Cargo.toml", '[workspace.package]\nrust-version = "1.89"\n')
        self.put(self.repo / "tools/wp.py", WP.format(race=json.dumps(RACE)))
        self.put(self.repo / "tools/check", CHECK)
        self.put(self.repo / "cosim/build.py", BUILD)
        self.path.mkdir()

    def put(self, path, text):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path

    def program(self, path, text):
        self.put(path, f"#!{sys.executable}\n{text}").chmod(0o755)

    def rust(self, version, folder=None):
        sumac = f"#!{sys.executable}\n{SUMAC}"
        self.program((folder or self.path) / "cargo", CARGO.format(sumac=sumac))
        self.program((folder or self.path) / "rustc", f"print('rustc {version} (82e1608df 2023-12-21)')")

    def everything(self):
        """A machine that has all that is needed, the kit and ngspice included."""
        self.rust("1.100.1")
        for name in ("cc", "c++", "make", "zstd"):
            self.program(self.path / name, f"print('{name} 1.0')")
        self.put(self.repo.parent / "deps/open_pdks-sky130A/sky130A/libs.tech/ngspice/sky130.lib.spice", "")
        self.program(self.repo.parent / "install/ngspice/bin/ngspice", "print('** ngspice-47 : Circuit level simulation program')")

    def start(self, *options, path=None, target=None, fail="", wrong=""):
        env = {k: v for k, v in os.environ.items()
               if not k.startswith(("SUMAC_", "CARGO", "RUST")) and k not in ("USER", "LNAME", "USERNAME")}
        env.update(HOME=str(self.home), LOGNAME="zaphod", PATH=str(self.path) if path is None else path,
                   FAKE_FAIL=fail, FAKE_WRONG=wrong)
        env.update({"CARGO_TARGET_DIR": target} if target else {})
        return subprocess.Popen([sys.executable, "-B", str(self.repo / "tools/first-run"), *options], env=env, cwd=str(self.home),
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8")

    def run_it(self, *options, target=None, **more):
        """(exit status, output, report)."""
        with self.start(*options, target=target, **more) as run:
            output = run.communicate()[0]
        report = (self.home / target if target else self.repo / "target") / "first-run/REPORT.md"
        return run.returncode, output, report.read_text(encoding="utf-8") if report.exists() else None

    def parts(self, report):
        """{part: (result, detail)} of the table of a report."""
        rows = re.findall(r"^\| ([\w ]+) \| (right|FAILED|not run) \| (.*) \| \d+ (?:s|min) \|$", report, re.M)
        return {name: (result, detail) for name, result, detail in rows}

    def test_a_machine_that_has_everything(self):
        self.everything()
        status, output, report = self.run_it("--all")
        self.assertEqual(status, 0, output)
        self.assertEqual({name: result for name, (result, _) in self.parts(report).items()},
                         dict.fromkeys(["build", "examples", "transistor models", "ngspice", "race", "whole check"], "right"))
        self.assertIn("| ring.cir | ring oscillator, period | 399.4 ps | 399.4 ps |", report)
        self.assertIn("| clocked comparator, 8 decisions | 19.7 ms | 0.29 % | 0.001 | 47.8 ms | 0.48 % | 0.001 | Sumac, 2.4 times |", report)
        self.assertIn("OK: 0 failed, 1 skipped, 4 parts; 22 tests did not run, see the table\n```\n", report)
        self.assertIn("from files without a commit.", report)
        self.assertIn("10 to 30 minutes", output)
        self.assertRegex(output, r"OK, after \d+ s\. The report is ")

    def test_the_report_begins_with_what_was_not_tested(self):
        self.everything()
        beginning = "\n\nNot tested on this machine:\n\n"
        devices = "- every device of the kit against ngspice, and the rest of the check with it: "
        rows = "- adapter tests: 8 ran and passed, 22 did not run\n  - verilator: Verilator was not found\n"
        for options, gaps in (("--all",), rows + "- kit devices: it needs the kit and ngspice\n"), \
                (("--quick",), "- time and error on transistors: `tools/first-run` without `--quick`\n"
                               "- the tests of this repository: `tools/first-run --check`, 10 to 30 minutes\n"):
            self.assertIn(beginning + gaps + devices, self.run_it(*options)[2])
        report = self.run_it("--all", fail="build")[2]
        self.assertIn(beginning + "- examples: because of the build\n", report)
        self.assertLess(report.index(beginning), report.index("| Processor |"))

    def test_what_the_report_sends_somebody_to_runs_as_it_stands(self):
        self.everything()
        for name in ("tools/check", "tests/families/families.py"):
            self.program(self.repo / name, REST)
        for target in (None, str(self.home / "else where")):
            env = {k: v for k, v in os.environ.items() if k != "CARGO_TARGET_DIR"}
            env.update({"CARGO_TARGET_DIR": target} if target else {})
            # Before the kit and ngspice are there both commands would test next to nothing, and end well.
            report = self.run_it("--quick", target=target)[2]
            self.assertEqual(report.count(": first `tools/first-run --ngspice`, then `SUMAC_REFEREE_ROOT="), 2, report)
            report = self.run_it("--ngspice", "--jobs", "3", target=target)[2]
            said = [subprocess.run(["sh", "-c", command], cwd=str(self.repo), env=env, stdout=subprocess.PIPE,
                                   stderr=subprocess.STDOUT, encoding="utf-8").stdout
                    for command in re.findall("^- .*: `(SUMAC_REFEREE_ROOT=[^`]+)`", report, re.M)]
            self.assertEqual(said, ["check --kit --jobs 3 there there\n", "families.py --check there there there\n"], report)

    def test_the_python_of_the_models(self):
        # It need not be the one that runs this.
        self.everything()
        self.assertIn("| Python for models | /usr/bin/python3 (3.10.12) |\n", self.run_it("--quick")[2])
        self.assertIn("| Python for models | no Python was found: ~/miniconda3/bin/python3 (3.11.4) is conda's |\n",
                      self.run_it("--quick", fail="models")[2])

    def test_all_that_is_missing_is_named_at_once(self):
        status, output, report = self.run_it("--all", path="")
        self.assertEqual((status, report), (2, None), output)
        for what in ("a C compiler", "a C++ compiler", "make", "curl", "Rust 1.89 or later\n"):
            self.assertIn(what, output)
        self.assertEqual("zstd" in output, load().zstd_in_python() is None, output)
        self.rust("1.75.0")
        self.program(self.path / "apt-get", "")
        status, output, report = self.run_it("--all")
        self.assertEqual((status, report), (2, None), output)
        self.assertRegex(output, r"apt-get update && (sudo )?apt-get install -y build-essential (zstd )?curl\n")
        self.assertIn("Rust 1.89 or later (this is 1.75)\n      curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs", output)

    def test_a_rust_that_is_too_old(self):
        self.everything()
        self.rust("1.75.0")
        self.program(self.path / "rustup", "")
        status, output, _ = self.run_it("--quick")
        self.assertEqual(status, 2)
        self.assertIn("(this is 1.75)\n      rustup update stable && rustup default stable\n", output)
        # The installer of Rust puts it here, and the PATH of a shell that was open before does not have it.
        self.rust("1.101.0", self.home / ".cargo/bin")
        status, output, report = self.run_it("--quick")
        self.assertEqual(status, 0, output)
        self.assertIn("| Rust | rustc 1.101.0 ", report)

    def test_a_wrong_number(self):
        self.everything()
        status, output, report = self.run_it("--all", wrong="rc.cir")
        self.assertEqual(status, 1)
        self.assertIn("| rc.cir | RC low-pass, v(out) after 5 us | 0.99326 V | 0.93000 V WRONG |", report)
        self.assertIn("| buck.cir | buck converter 5 V to 1.8 V, efficiency | 96.75 % | 96.75 % |", report)
        self.assertEqual(self.parts(report)["examples"], ("FAILED", "1 of 6 numbers are not those in the netlists"))
        self.assertIn("FAILED: examples, after ", output)

    def test_a_part_that_fails_does_not_cost_the_others(self):
        self.everything()
        status, output, report = self.run_it("--all", fail="ring.cir race check")
        self.assertEqual(status, 1)
        self.assertEqual({name: result for name, (result, _) in self.parts(report).items()},
                         {"build": "right", "examples": "FAILED", "transistor models": "right", "ngspice": "right",
                          "race": "FAILED", "whole check": "FAILED"})
        self.assertIn("| ring.cir | ring oscillator, period | 399.4 ps | no number WRONG |", report)
        self.assertIn("error: ring.cir: no convergence", report)
        self.assertIn("nothing was measured for: adder_1000", report)
        # The logs of what failed are named: .github/workflows/check.yml prints them.
        self.assertIn("target/check/tests.log\n-- failed in tests:\n   tran::rings\n", report)
        self.assertNotIn("target/check/build.log", report)
        self.assertIn("FAILED: 1 failed, 1 skipped, 4 parts; 22 tests did not run, see the table\n```\n", report)
        self.assertIn("FAILED: examples, race, whole check, after ", output)

    def test_the_report_names_nobody(self):
        self.everything()
        status, output, report = self.run_it("--all", fail="build")
        self.assertEqual(status, 1)
        self.assertEqual({result for result, _ in self.parts(report).values()}, {"FAILED", "not run"})
        self.assertIn("error: home=~ user=USER host=HOST here=.\n" if platform.node() else "error: home=~ user=USER", report)
        self.assertNotIn(str(self.home), report)
        for name in ("zaphod", *filter(None, [platform.node()])):
            # As a word of its own: a computer called i7 may have a Core i7-1260P in it.
            self.assertNotRegex(report, rf"(?<![\w-]){re.escape(name)}(?![\w-])")

    def test_the_report_of_a_run_that_was_ended(self):
        self.everything()
        status, _, report = self.run_it("--all", fail="cut")
        self.assertEqual(status, -signal.SIGKILL)
        self.assertEqual(self.parts(report)["race"][0], "right")
        self.assertEqual(self.parts(report)["whole check"], ("not run", "this run has not got there"))

    def test_a_short_run_does_not_cost_the_report_of_a_long_one(self):
        self.everything()
        _, _, long = self.run_it("--all")
        _, _, short = self.run_it("--quick")
        self.assertNotIn("whole check", short)
        kept = list((self.repo / "target/first-run").glob("REPORT-*.md"))
        self.assertEqual([k.read_text(encoding="utf-8") for k in kept], [long])

    @unittest.skipUnless(shutil.which("ps"), "there is no ps")
    def test_an_interrupted_run_leaves_nothing_behind_that_runs(self):
        self.everything()
        (self.path / "ps").symlink_to(shutil.which("ps"))
        sign = self.home / "child"
        with self.start("--quick", fail="wait") as run:
            while run.poll() is None and not (sign.exists() and sign.read_text().endswith("\n")):
                time.sleep(0.01)
            # A second one at the same time would get into its way.
            status, output, _ = self.run_it("--quick")
            self.assertEqual(status, 2)
            self.assertIn("Another tools/first-run is at work", output)
            run.send_signal(signal.SIGTERM)
            output = run.communicate()[0]
        self.assertEqual(run.returncode, 128 + signal.SIGTERM, output)
        self.assertIn("Interrupted. Start it again: it keeps what is there.", output)
        state = "S"
        for _ in range(100):
            state = subprocess.run(["ps", "-o", "stat=", "-p", sign.read_text().strip()], stdout=subprocess.PIPE,
                                   encoding="utf-8").stdout.strip()
            if state[:1] in ("", "Z"):  # Dead, and perhaps nobody has asked how it ended.
                break
            time.sleep(0.05)
        self.assertIn(state[:1], ("", "Z"))

    def test_a_relative_target_folder(self):
        # It counts from where the command was given, for all that is started from there.
        self.everything()
        status, output, _ = self.run_it("--all", target="elsewhere/of this")
        self.assertEqual(status, 0, output)
        self.assertTrue((self.home / "elsewhere/of this/first-run/REPORT.md").exists())
        self.assertFalse((self.repo / "target").exists())


class Parts(unittest.TestCase):
    """Its functions."""

    def test_the_kit_that_it_has_downloaded_is_its_own(self):
        # Taken for one of the machine's, it would be deleted to make room for a link to it.
        own = self.tool.ROOT / self.tool.KIT / self.tool.LIBRARY
        own.parent.mkdir(parents=True)
        own.write_text("models")
        (self.folder / "deps").mkdir()
        (self.folder / self.tool.KIT).symlink_to(self.tool.ROOT / self.tool.KIT)
        for root in (self.tool.ROOT, self.folder):
            with mock.patch.dict(os.environ, SUMAC_REFEREE_ROOT=str(root)):
                self.assertEqual(self.tool.kit(mock.Mock())[0], "SkyWater 130 nm, open_pdks 1.0.547, there from before")
            self.assertEqual(own.read_text(), "models")

    def test_a_link_to_the_kit_of_the_machine_does_not_lead_to_itself(self):
        # The first run finds a kit and links to it, and the second is told to look where that link is.
        theirs = self.folder / self.tool.KIT / self.tool.LIBRARY
        theirs.parent.mkdir(parents=True)
        theirs.write_text("models")
        for root, said in ((self.folder, "found on this machine"), (self.tool.ROOT, "there from before")):
            with mock.patch.dict(os.environ, SUMAC_REFEREE_ROOT=str(root)):
                self.assertIn(said, self.tool.kit(mock.Mock())[0])
            self.assertEqual((self.tool.ROOT / self.tool.KIT / self.tool.LIBRARY).read_text(), "models")

    def test_the_families_come_out_the_same_on_every_system(self):
        # Up to 0.0.4 one case was worse on Linux, and the report had to say so.
        said = []
        for system in ("linux", "darwin"):
            with mock.patch.object(sys, "platform", system):
                said.append("\n".join(self.tool.untested(mock.Mock(quick=False, check=False, jobs=None), [])))
        self.assertEqual(*said)
        self.assertIn("tests/families/families.py --check", said[0])
        self.assertNotIn("worse", said[0])

    def test_a_processor_without_fma(self):
        older = self.tool.OLDER
        for has, before, after in (("avx avx2 fma", None, None), ("avx", None, older), ("avx avx2", None, older),
                                   ("avx", "-C opt-level=2", "-C opt-level=2")):
            with mock.patch.dict(os.environ):
                os.environ.pop("RUSTFLAGS", None)
                os.environ.update({"RUSTFLAGS": before} if before else {})
                self.tool.fit_the_processor(has.split())
                self.assertEqual(os.environ.get("RUSTFLAGS"), after, has)
        with self.assertRaises(self.tool.Missing):
            self.tool.fit_the_processor(["sse4_2"])
        self.assertIn(older, (REPO / "docs/manual.md").read_text(encoding="utf-8"))

    def test_no_more_jobs_than_the_memory_holds(self):
        for memory, threads, jobs in ((15.5, 20, 10), (31.1, 20, 20), (7.6, 16, 5), (62, 8, 8), (0.9, 4, 1)):
            self.assertEqual(self.tool.jobs_for(memory, threads), jobs)

    def test_what_a_container_may_use(self):
        self.tool.LIMITS = self.folder
        whole = self.tool.memory()
        with mock.patch.object(os, "cpu_count", return_value=16):
            self.assertEqual(self.tool.threads(), 16)  # Not every system has these files.
            for processors, memory, threads, most in (("400000 100000\n", "1073741824\n", 4, 1), ("150000 100000\n", "max\n", 2, whole),
                                                      ("max 100000\n", "max\n", 16, whole), ("3200000 100000\n", "max\n", 16, whole)):
                (self.folder / "cpu.max").write_text(processors)
                (self.folder / "memory.max").write_text(memory)
                self.assertEqual((self.tool.threads(), self.tool.memory()), (threads, min(most, whole)))

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name).resolve()
        self.tool = load()
        self.tool.WORK = self.folder / "a blank/first-run"
        self.tool.ROOT = self.tool.WORK / "root"
        self.tool.WORK.mkdir(parents=True)
        self.site = self.folder / "site"
        self.site.mkdir()
        silence = contextlib.redirect_stdout(io.StringIO())
        silence.__enter__()
        self.addCleanup(silence.__exit__, None, None, None)

    def test_a_download_with_a_wrong_digest(self):
        (self.site / "file").write_bytes(b"not what was promised")
        with self.assertRaises(self.tool.Failed) as failed:
            self.tool.fetch([self.site.as_uri() + "/"], {"file": hashlib.sha256(b"right").hexdigest()})
        self.assertIn("its SHA-256 differs, so it was deleted", failed.exception.more)
        self.assertEqual(list(self.tool.WORK.iterdir()), [])

    def test_a_download_after_an_interrupted_one(self):
        (self.site / "file").write_bytes(b"right")
        (self.tool.WORK / "file.part").write_bytes(b"rig")
        (self.tool.WORK / "file").write_bytes(b"put here by hand, and wrong")
        sites = [(self.folder / "nowhere").as_uri() + "/", self.site.as_uri() + "/"]
        self.tool.fetch(sites, {"file": hashlib.sha256(b"right").hexdigest()})
        self.assertEqual([p.name for p in self.tool.WORK.iterdir()], ["file"])
        self.assertEqual((self.tool.WORK / "file").read_bytes(), b"right")
        self.tool.fetch([], {"file": hashlib.sha256(b"right").hexdigest()})  # There now, so nothing is asked for.

    def archive(self, name, files):
        with tarfile.open(self.site / name, "w:gz") as tar:
            for path, text in files.items():
                member = tarfile.TarInfo(path)
                member.size, member.mode = len(text), 0o755
                tar.addfile(member, io.BytesIO(text.encode()))
        return self.site / name

    @unittest.skipUnless(hasattr(tarfile, "data_filter"), "this Python has no filter for archives")
    def test_an_archive_that_wants_out(self):
        for path in ("../outside", str(self.folder / "outside")):
            archive = self.archive("bad.tar.gz", {"inside": "", path: ""})
            with contextlib.suppress(self.tool.Failed):
                self.tool.unpack(archive, self.folder / "in")
                self.assertTrue(path.startswith("/"))  # Python takes the / away and puts it inside.
            self.assertFalse((self.folder / "outside").exists())
        with self.assertRaisesRegex(self.tool.Failed, "bad.tar.gz was not unpacked: "):
            self.tool.unpack(self.archive("bad.tar.gz", {"../outside": ""}), self.folder / "in")

    @unittest.skipUnless(shutil.which("sh"), "there is no shell")
    def test_ngspice_after_an_interrupted_build_and_with_a_blank_in_the_path(self):
        archive = self.archive("ngspice-47.tar.gz", {"ngspice-47/configure": "#!/bin/sh\necho \"$1\" > prefix\n"})
        path = self.folder / "path"
        path.mkdir()
        (path / "make").write_text("#!/bin/sh\n[ \"$1\" = install ] || exit 0\nread -r prefix < prefix\nprefix=${prefix#--prefix=}\n"
                                   "mkdir -p \"$prefix/bin\"\nprintf '#!/bin/sh\\necho ngspice-47\\n' > \"$prefix/bin/ngspice\"\n"
                                   "chmod +x \"$prefix/bin/ngspice\"\n")
        (path / "make").chmod(0o755)
        temporary = self.folder / "temporary"
        temporary.mkdir()
        # What such a run leaves: half of the source, and a link to an ngspice that is gone.
        (self.tool.WORK / "ngspice-build-1/ngspice-47").mkdir(parents=True)
        own = self.tool.ROOT / self.tool.NGSPICE
        own.parent.mkdir(parents=True)
        own.symlink_to(self.folder / "gone")
        options = mock.Mock(jobs=1)
        with mock.patch.dict(os.environ, PATH=f"{path}{os.pathsep}{os.environ['PATH']}", SUMAC_REFEREE_ROOT=str(self.folder)), \
                mock.patch.object(tempfile, "tempdir", str(temporary)), \
                mock.patch.multiple(self.tool, NGSPICE_FROM=[self.site.as_uri() + "/"],
                                    NGSPICE_FILE={archive.name: hashlib.sha256(archive.read_bytes()).hexdigest()}):
            said = self.tool.ngspice(options)[0]
            self.assertEqual(self.tool.ngspice(options)[0], "ngspice 47, there from before")
        self.assertEqual(said, f"ngspice 47, built from its source with -O2, and is in {own.resolve().parents[1]}, "
                               "because the path of target has a blank or the like in it")
        self.assertEqual(own.resolve().parents[3], temporary)
        self.assertEqual([p.name for p in own.resolve().parents[2].iterdir()], ["ngspice"])
        self.assertFalse((self.tool.WORK / "ngspice-build-1").exists())

    def tables(self, race, loads=(0.1, 0.4)):
        titles = {"strongarm": "comparator", "dickson": "multiplier", "sc_integrator": "integrator", "ring31": "ring",
                  "adder_1000": "adders"}
        lines, wrong = self.tool.race_tables(race["cases"], titles, loads)
        return "\n".join(lines) + "\n", wrong

    def test_the_table_of_the_race(self):
        text, wrong = self.tables(json.loads(json.dumps(RACE)))
        self.assertIn("""\
| Circuit | Sumac | Sumac: its error | Sumac: reltol | ngspice | ngspice: its error | ngspice: reltol | Faster |
| --- | --- | --- | --- | --- | --- | --- | --- |
| comparator | 19.7 ms | 0.29 % | 0.001 | 47.8 ms | 0.48 % | 0.001 | Sumac, 2.4 times |
| multiplier | 150 ms | 0.47 % | 0.001 | 100 ms | 0.081 % | 0.0001 | ngspice, 1.5 times |
| integrator | 262 ms | 0.22 % | 0.001 | 241 ms | 0.40 % | 0.001 | even |
| ring | 414 ms | 0.14 % | 0.001 | 382 ms | 1.02 % | 0.001 | even |
| adders | 3.03 s | 0.037 % | 0.001 | 4.29 s | 0.41 % | 0.001 | Sumac, 1.4 times |
""", text)
        self.assertIn("| multiplier | 0.001 | 0.47 % | 150 ms | 400 ms | failed |  |  |\n"
                      "| multiplier | 0.0001 | 0.022 % | 200 ms | 500 ms | 0.081 % | 100 ms | 1.60 s |\n", text)
        self.assertIn("ngspice failed: multiplier at reltol 0.001: ngspice failed on dickson (exit 1)\n", text)
        self.assertNotIn("baseline", text)
        self.assertNotIn("busy", text)
        self.assertEqual(wrong, [])

    def test_a_race_that_we_do_not_finish(self):
        race = json.loads(json.dumps(RACE))
        race["cases"]["strongarm"]["sumac"][0] = {"reltol": 1e-3, "step": 1.0, "failed": f"see {self.tool.WORK}/log.txt"}
        race["cases"]["ring31"]["sumac"][0]["error"] = 0.031
        race["cases"]["ring31"]["ngspice"][0]["error"] = 0.025
        race["cases"]["sc_integrator"]["sumac"][0]["error"] = 0.015  # It counts in the race, and is a finding.
        race["cases"]["dickson"]["ngspice"][1]["error"] = 0.03
        race["cases"]["adder_1000"] = {}
        with mock.patch.object(self.tool, "TARGET", self.tool.WORK.parent):
            text, wrong = self.tables(race)
        self.assertEqual(wrong, ["comparator at reltol 0.001: see target/first-run/log.txt",
                                 "integrator at reltol 0.001: off by 1.50 %, where at most 1.00 % was ever seen",
                                 "ring at reltol 0.001: off by 3.10 %, where at most 1.00 % was ever seen", "adders: not measured"])
        self.assertIn("| comparator | 41.6 ms | 0.16 % | 0.0001 | 47.8 ms | 0.48 % | 0.001 | Sumac, 1.1 times |\n", text)
        self.assertIn("| multiplier | 150 ms | 0.47 % | 0.001 | not reached | none | none | only Sumac got there |\n", text)
        self.assertIn("| integrator | 262 ms | 1.50 % | 0.001 | 241 ms | 0.40 % | 0.001 | even |\n", text)
        self.assertIn("| ring | not reached | none | none | not reached | none | none | neither got there |\n", text)

    def test_the_fastest_run_that_is_near_enters(self):
        # Of three settings the loosest is the fastest, but does not count if it is too far off; and one that is
        # tighter and faster does. Every circuit gets the same settings, with both programs.
        run = {"reltol": 1e-3, "error": 5e-3, "time_s": 0.2}
        loose, tight = {"reltol": 1e-2, "error": 1.9e-2, "time_s": 0.1}, {"reltol": 1e-4, "error": 1e-3, "time_s": 0.15}
        self.assertIs(self.tool.best([loose, run, tight]), loose)
        self.assertIs(self.tool.best([{**loose, "error": 2.1e-2}, run, tight]), tight)
        self.assertIsNone(self.tool.best([{**loose, "error": 2.1e-2}, {"reltol": 1e-3, "failed": "no"}]))
        self.assertEqual({reltols for _, reltols, _ in self.tool.RACES}, {"1e-2,1e-3,1e-4"})

    def test_a_race_on_a_busy_machine(self):
        # At the start or at the end.
        for loads in ((1000, 0.1), (0.1, 1000)):
            self.assertIn("**This machine was busy with other work (load average up to 1000,", self.tables(RACE, loads)[0])

    def test_a_race_without_ngspice(self):
        text, wrong = self.tables({"cases": {"ring31": {"sumac": RACE["cases"]["ring31"]["sumac"]}}})
        self.assertIn("| Circuit | reltol | Sumac: error | Sumac: computing | Sumac: whole run |\n", text)
        self.assertNotIn("Faster", text)
        self.assertEqual(wrong, [])


if __name__ == "__main__":
    unittest.main()
