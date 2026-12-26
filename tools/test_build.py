# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Tests of cosim/build.py: which Python it takes for a model, and what it says if
something is missing.  They need nothing but Python.

    python3 -B tools/test_build.py

Every Python here but the one that runs the tests is made up: a script that answers
the question of build.py as those of Ubuntu, of uv and of conda did, with the few
files that each of them has.
"""
import json
import os
import re
import shlex
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

COSIM = Path(__file__).resolve().parent.parent / "cosim"
START = """\
import os, sys
sys.path.insert(0, sys.argv[1])
import build
build.SYSTEM = sys.argv[3:]
sys.executable = os.environ.get("RUN_BY", sys.executable)
sys.exit(build.main(["check", *sys.argv[2].split()]))
"""
ANSWER = """\
import json, sys, sysconfig
its = json.loads(sys.argv[1])
sys.executable, sys.prefix, sys.base_prefix = its["program"], its["prefix"], its["base"]
sys.version, sys.version_info = its["version"] + " (made up)", tuple(map(int, its["version"].split(".")))
sysconfig.get_config_var = its["says"].get
sysconfig.get_path = lambda name: its["says"]["INCLUDEPY"]
exec(sys.argv[sys.argv.index("-c") + 1])
"""


class Build(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name).resolve()

    def put(self, place, text="", program=False):
        path = self.root / place
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        path.chmod(0o755 if program else 0o644)
        return str(path)

    def python(self, place, version="3.13.18", base=None, library="so", header=True):
        """A made-up Python in a folder of its own, or an environment made from the one in the folder `base`."""
        usual, home = version.rsplit(".", 1)[0], base or place
        if not base:
            if library:
                self.put(f"{place}/lib/libpython{usual}.{library}")
            if header:
                self.put(f"{place}/include/python{usual}/Python.h")
        # conda's names a static library whatever it has.
        named = "a" if (self.root / home / "conda-meta").exists() else library or "so"
        program = str(self.root / place / "bin/python3")
        its = {"program": program, "prefix": str(self.root / place), "base": str(self.root / home), "version": version,
               "says": {"LDVERSION": usual, "LDLIBRARY": f"libpython{usual}.{named}", "LIBDIR": str(self.root / home / "lib"),
                        "INCLUDEPY": str(self.root / home / f"include/python{usual}")}}
        answer = self.put("answer.py", ANSWER)
        return self.put(f"{place}/bin/python3", program=True,
                        text=f"#!/bin/sh\nexec {shlex.join([sys.executable, answer, json.dumps(its)])} \"$@\"\n")

    def conda(self, place="conda", **its):
        self.put(f"{place}/conda-meta/history")
        return self.python(place, "3.11.4", **its)

    def uv(self, place, python=None, says="error: No interpreter found in managed installations"):
        """Asked without these options, the real one also gives conda's, an environment, or one that it downloads."""
        needed = "python find --system --managed-python --no-python-downloads --no-project --no-config"
        does = f"echo {shlex.quote(python)}" if python else f"printf '%s\\n' {shlex.quote(says)} >&2; exit 2"
        return self.put(f"{place}/uv", program=True, text=f"""\
#!/bin/sh
if [ "$*" != "{needed}" ]; then echo {self.root}/conda/bin/python3; exit; fi
{does}
""")

    def check(self, path=(), system=(), languages="python", **env):
        """What `build.py check` says and its exit status."""
        path = os.pathsep.join(str(Path(p).parent) for p in path)
        done = subprocess.run([sys.executable, "-B", "-c", START, str(COSIM), languages, *system], capture_output=True, text=True,
                              env={"PATH": path, "HOME": str(self.root / "home"), "CC": sys.executable, **env})
        self.assertNotIn("Traceback", done.stderr)
        return done.stdout + done.stderr, done.returncode

    def assertTakes(self, python, version="3.13.18", also="", **asked):
        self.assertEqual(self.check(**asked), (f"build.py: models in Python run in {python} ({version})\n{also}", 0))

    def test_the_order(self):
        named, env, uvs = self.python("named"), self.python("env"), self.python("uvs")
        system, first, second = self.python("usr", "3.10.12"), self.python("first"), self.python("second")
        there = {"path": [self.uv("tools", uvs), first, second], "system": [system]}
        self.assertTakes(named, PYTHON=named, VIRTUAL_ENV=str(self.root / "env"), **there)
        self.assertTakes(env, VIRTUAL_ENV=str(self.root / "env"), **there)
        self.assertTakes(uvs, **there)
        self.uv("tools")  # without a Python of its own
        self.assertTakes(system, "3.10.12", **there)
        self.assertTakes(first, path=[first, second])

    def test_uv_that_a_shell_does_not_know_yet(self):
        uvs, system = self.python("uvs"), self.python("usr", "3.10.12")
        self.uv("home/.local/bin", uvs)
        self.assertTakes(uvs, path=[system], system=[system])

    def test_condas_is_passed_over(self):
        conda, env = self.conda(), self.python("env", "3.11.4", base="conda")
        system, uvs = self.python("usr", "3.10.12"), self.python("uvs")
        # Whoever has conda has it first in PATH, and `python3 -m venv` makes environments of it.
        self.assertTakes(system, "3.10.12", path=[conda, system], system=[system])
        self.assertTakes(system, "3.10.12", f"build.py: the active virtual environment is passed over: {env} (3.11.4) is conda's\n",
                         path=[env, conda, system], VIRTUAL_ENV=str(self.root / "env"))
        self.assertTakes(uvs, path=[self.uv("tools", uvs), conda], CONDA_PREFIX=str(self.root / "conda"))

    def test_condas_is_taken_only_if_PYTHON_names_it(self):
        conda, system = self.conda(), self.python("usr", "3.10.12")
        also = "build.py: that Python is conda's, with which Sumac is not tested\n"
        self.assertTakes(conda, "3.11.4", also, PYTHON=conda, path=[system], system=[system])

    def test_one_without_a_shared_library_or_header_is_passed_over(self):
        system, static = self.python("usr", "3.10.12", library="", header=False), self.python("static", library="a")
        bare, good = self.python("bare", header=False), self.python("good", "3.9.2", library="so.1.0")
        self.assertTakes(good, "3.9.2", path=[system, static, bare, good], system=[system])

    def test_an_active_environment_that_will_not_do(self):
        # Whoever has activated it expects a model to find its packages.
        self.python("usr", "3.10.12", library="", header=False)
        env, uvs = self.python("env", "3.10.12", base="usr"), self.python("uvs")
        for active, why in ((env, "(3.10.12) has no shared library"), (str(self.root / "gone/bin/python3"), "is not there")):
            for run_by in ({}, {"RUN_BY": uvs}):
                self.assertTakes(uvs, "3.13.18", f"build.py: the active virtual environment is passed over: {active} {why}\n",
                                 path=[self.uv("tools", uvs)], VIRTUAL_ENV=str(Path(active).parents[1]), **run_by)
        # Without one there is no choice to speak of if it is the Python that runs this.
        self.assertEqual(self.check(path=[self.uv("tools", uvs)], RUN_BY=uvs), ("", 0))

    def test_why_uv_gives_none(self):
        for says, told in (("error: No interpreter found in managed installations", "uv has no Python of its own"),
                           # With FORCE_COLOR=1.
                           ("\033[1m\033[31merror\033[39m\033[0m\033[1m:\033[0m No interpreter found in managed installations",
                            "uv has no Python of its own"),
                           # Up to 0.6.5, whatever it has.
                           ("error: unexpected argument '--managed-python' found\n\n  tip: to pass '--managed-python' as a value",
                            "uv is too old to be asked for its own Python, which takes 0.6.8 or later"),
                           # With UV_PYTHON_PREFERENCE=only-system.
                           ("error: the argument `--managed-python` cannot be used with `--python-preference`",
                            "uv names none and says 'error: the argument `--managed-python` cannot be used with `--python-preference`'")):
            said, status = self.check(path=[self.uv("tools", says=says)])
            self.assertEqual(status, 1)
            self.assertIn(f"is not conda's: {told}. Either of these brings one: ", said)

    def test_what_it_says_if_none_will_do(self):
        system, conda = self.python("usr", "3.10.12", library="", header=False), self.conda()
        bare, old = self.python("bare", header=False), self.python("old", "3.8.10")
        said, status = self.check(path=[conda, bare, old, system], system=[system])
        self.assertEqual((status, said.count("\n")), (1, 1), said)
        passed = [f"{system} (3.10.12) has no shared library", f"{conda} (3.11.4) is conda's",
                  f"{bare} (3.13.18) has no Python.h", f"{old} (3.8.10) is not CPython 3.9 or later"]
        self.assertIn("uv is not installed; " + "; ".join(passed), said)
        # Never conda's, and the one that needs no root first.
        self.assertLess(said.index("'uv python install 3.13'"), said.index("'sudo apt-get install python3-dev'"))

    def test_PYTHON_is_an_order(self):
        good, bare = self.python("good"), self.python("bare", header=False)
        for named, why in ((bare, f"{bare} (3.13.18) has no Python.h"), ("nothing", "there is no such program")):
            said, status = self.check(path=[good], system=[good], PYTHON=named)
            self.assertEqual(status, 1)
            # What uv could install would not be looked at.
            self.assertEqual(f"python: PYTHON is '{named}', and {why}. While it is set no other is looked at: unset it, or let "
                             "it name another. The system's on Debian and Ubuntu needs the package python3-dev\n", said)

    def test_where_to_get_a_simulator(self):
        old = self.put("old/verilator", "#!/bin/sh\necho Verilator 5.020 2024-01-01\n", True)
        said, status = self.check(languages="verilator icarus", path=[old])
        self.assertEqual(status, 1)
        self.assertIn("verilator: Verilator 5.046 or later is needed, and this is 5.020. ", said)
        self.assertIn("icarus: Icarus Verilog was not found; 13.0 or later is needed. ", said)
        for title, manual in re.findall(r'"(.+)" in (\S+\.md) says how', said):
            self.assertIn(f"### {title}\n", (COSIM.parent / manual).read_text(encoding="utf-8"))
        self.assertEqual(said.count("says how"), 2)


if __name__ == "__main__":
    unittest.main()
