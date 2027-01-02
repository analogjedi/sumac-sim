# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Tests of bits.py: what a digest covers, what two logs say about each other, what a
program imports, and that the decks have everything that Sumac knows.

    python3 -B -m unittest discover -s tests/bits
"""
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
sys.path.insert(0, str(HERE))
import bits  # noqa: E402


def raw(names=("time", "v(a)"), rows=((0.0, 1.0), (1.0, 2.0)), title="a deck", date="yesterday", plot="Transient Analysis"):
    head = f"Title: {title}\nDate: {date}   \nPlotname: {plot}\nFlags: real\nNo. Variables: {len(names)}\n"
    head += f"No. Points: {len(rows)}     \nVariables:\n" + "".join(f"\t{k}\t{n}\tvoltage\n" for k, n in enumerate(names))
    return head.encode() + b"Binary:\n" + b"".join(struct.pack(f"<{len(row)}d", *row) for row in rows)


class Digest(unittest.TestCase):
    def digest(self, content, steps=()):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder, "x.raw")
            path.write_bytes(content)
            path.with_suffix(".json").write_text(json.dumps({"deck": "x.cir", "steps": list(steps)}))
            return bits.digest_of(path)

    def test_what_is_measured_and_printed_counts(self):
        nothing = {"measures": [], "tables": [], "fourier": [], "output": []}
        found = {self.digest(raw())}
        for key, one, two in (("measures", [{"value": 2.0}], [{"value": 2.0000000000000004}]), ("tables", [{"data": [[0.0]]}], [{"data": [[-0.0]]}]),
                              ("fourier", [{"thd": 1.0}], [{"thd": 2.0}]), ("output", [{"text": "a"}], [{"text": "b"}])):
            found |= {self.digest(raw(), [nothing, {**nothing, key: value}]) for value in (one, two)}
        self.assertEqual(len(found), 9)
        # What a deck has that asks for none of it.
        self.assertEqual(self.digest(raw(), [{**nothing, "index": 0}]), self.digest(raw()))

    def test_without_the_results_beside_it_there_is_none(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder, "x.raw")
            path.write_bytes(raw())
            self.assertIsNone(bits.digest_of(path))
            path.with_suffix(".json").write_text('{"steps": [')
            self.assertIsNone(bits.digest_of(path))

    def test_title_and_date_do_not_count(self):
        self.assertEqual(self.digest(raw()), self.digest(raw(title="another", date="today")))

    def test_everything_else_does(self):
        # The next number after 2, a zero with a sign, another name, another plot, one more plot.
        others = [raw(rows=((0.0, 1.0), (1.0, 2.0000000000000004))), raw(rows=((-0.0, 1.0), (1.0, 2.0))),
                  raw(names=("time", "v(b)")), raw(plot="DC transfer characteristic"), raw() + raw(),
                  raw(rows=((0.0, 1.0),))]
        digests = {self.digest(content) for content in [raw(), *others]}
        self.assertEqual(len(digests), 1 + len(others))
        self.assertNotIn(None, digests)

    def test_a_file_that_is_not_whole_has_none(self):
        for content in (b"", raw()[:-1], raw()[:40], raw() + b"Title: more"):
            self.assertIsNone(self.digest(content))

    def test_the_total_does_not_depend_on_the_order(self):
        self.assertEqual(bits.total({"a": "1", "b": "2"}), bits.total({"b": "2", "a": "1"}))
        self.assertNotEqual(bits.total({"a": "1", "b": "2"}), bits.total({"a": "2", "b": "1"}))


def log(decks, kit=None, commit="1" * 40, machine="Linux, one", files="0" * 16):
    lines = [f"commit {commit}", f"machine {machine}"]
    lines += [f"  {name:24} {digest * 16}" for name, digest in decks.items()]
    if kit:
        lines += [f"kit files {files}"] + [f"  {'kit/' + name:24} {digest * 16}" for name, digest in kit.items()]
    return "\n".join(lines)


class Compare(unittest.TestCase):
    def test_equal_logs(self):
        a = log({"one": "a", "two": "b"}, {"three": "c"})
        self.assertEqual(bits.compare(a, a.replace("Linux, one", "macOS, two")),
                         (True, "the same bits as on macOS, two in all 3 decks"))

    def test_the_decks_that_differ_are_named(self):
        a, b = log({"one": "a", "two": "b"}, {"three": "c"}), log({"one": "a", "two": "c"}, {"three": "d"}, machine="macOS")
        self.assertEqual(bits.compare(a, b), (False, "OTHER BITS than on macOS in 2 of 3 decks: two, kit/three"))

    def test_a_machine_without_the_kit(self):
        a, b = log({"one": "a"}, {"three": "c"}), log({"one": "a"}, machine="macOS")
        said = "the same bits as on macOS in all 1 decks, those of the kit not compared"
        self.assertEqual(bits.compare(a, b), (True, said))
        self.assertTrue(bits.compare(b, a)[0])

    def test_another_kit(self):
        a, b = log({"one": "a"}, {"three": "c"}), log({"one": "a"}, {"three": "d"}, machine="macOS", files="1" * 16)
        self.assertEqual(bits.compare(a, b), (False, "OTHER BITS than on macOS in 1 of 2 decks: kit/three; "
                                                     "but the files of the two kits are not the same"))

    def test_another_commit_and_a_deck_that_only_one_has(self):
        a, b = log({"one": "a", "two": "b"}), log({"one": "a"}, commit="2" * 40 + " with changes", machine="macOS")
        said = "the same bits as on macOS, which has another commit (2222222222 with changes) in all 1 decks; only one of the two has two"
        self.assertEqual(bits.compare(a, b), (False, said))

    def test_a_log_of_something_else(self):
        self.assertEqual(bits.compare(log({"one": "a"}), "pass a\npass b\n"), (False, "there is no digest of a deck in the other log"))


class Expected(unittest.TestCase):
    def test_expected_file_in_tree_is_well_formed(self):
        expected = bits.parse_expected((HERE / "expected.txt").read_text())
        self.assertIn("digest", expected)
        self.assertIn("kit digest", expected)
        self.assertEqual(expected["digest"][1], len(list((HERE / "decks").glob("*.cir"))))
        self.assertEqual(expected["kit digest"][1], len(list((HERE / "kit").glob("*.cir"))))

    def test_matching_with_and_without_kit(self):
        expected = bits.parse_expected("# comment\ndigest 5179e9c462905ecf of 48 decks\nkit digest 9cada73f240396ce of 4 decks\n")
        self.assertEqual(bits.check_expected({"digest": ("5179e9c462905ecf", 48), "kit digest": ("9cada73f240396ce", 4)},
                                             expected, Path("tests/bits/expected.txt")),
                         (True, [], None))
        self.assertEqual(bits.check_expected({"digest": ("5179e9c462905ecf", 48)},
                                             expected, Path("tests/bits/expected.txt")),
                         (True, [], None))

    def test_differing_digest_names_both_and_says_how_to_update(self):
        expected = bits.parse_expected("digest 5179e9c462905ecf of 48 decks\nkit digest 9cada73f240396ce of 4 decks\n")
        same, lines, note = bits.check_expected({"digest": ("12ce562a3d0c3b03", 48), "kit digest": ("9cada73f240396ce", 4)},
                                                expected, Path("tests/bits/expected.txt"))
        self.assertFalse(same)
        self.assertEqual(lines, [
            "FAIL digest is 12ce562a3d0c3b03 of 48 decks, expected 5179e9c462905ecf of 48 decks (tests/bits/expected.txt)",
            "FAIL if this change is meant to alter the bits, put 'digest 12ce562a3d0c3b03 of 48 decks' in tests/bits/expected.txt",
        ])
        self.assertEqual(note, "OTHER BITS than in tests/bits/expected.txt (update tests/bits/expected.txt if meant)")

    def test_differing_kit_digest_or_deck_count_fails(self):
        expected = bits.parse_expected("digest 5179e9c462905ecf of 48 decks\nkit digest 9cada73f240396ce of 4 decks\n")
        same, lines, _ = bits.check_expected({"digest": ("5179e9c462905ecf", 48), "kit digest": ("0000000000000000", 4)},
                                             expected, Path("tests/bits/expected.txt"))
        self.assertFalse(same)
        self.assertIn("put 'kit digest 0000000000000000 of 4 decks' in tests/bits/expected.txt", lines[1])
        same_count, lines_count, _ = bits.check_expected({"digest": ("5179e9c462905ecf", 49)},
                                                         expected, Path("tests/bits/expected.txt"))
        self.assertFalse(same_count)
        self.assertIn("49 decks, expected 5179e9c462905ecf of 48 decks", lines_count[0])

    def test_missing_kit_line_or_bad_expected_file(self):
        expected = bits.parse_expected("digest 5179e9c462905ecf\n")
        same, lines, _ = bits.check_expected({"digest": ("5179e9c462905ecf", 48), "kit digest": ("9cada73f240396ce", 4)},
                                             expected, Path("expected.txt"))
        self.assertFalse(same)
        self.assertIn("FAIL no expected kit digest in expected.txt", lines[0])
        for bad in ("", "# only comment\n", "kit digest 9cada73f240396ce\n", "digest nothex\n",
                    "digest 5179e9c462905ecf\ndigest 5179e9c462905ecf\n"):
            with self.assertRaises(ValueError):
                bits.parse_expected(bad)


class Kit(unittest.TestCase):
    def test_every_file_that_the_library_reads_counts(self):
        with tempfile.TemporaryDirectory() as folder:
            library = Path(folder, "tech/spice/kit.lib")
            for name, text in (("tech/spice/kit.lib", '.lib tt\n.include "corners/tt.spice"\n.endl\n'),
                               ("tech/spice/corners/tt.spice", ' .INCLUDE "../../../ref/nmos.spice"\n.include "none.spice"\n'),
                               ("ref/nmos.spice", '.include "../tech/spice/corners/tt.spice"\n.model n nmos vth0=0.5\n'),
                               ("tech/spice/notes.spice", "* nobody reads this\n")):
                path = Path(folder, name)
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(text)
            before = bits.kit_files(library)
            self.assertRegex(before, r"^[0-9a-f]{16}$")
            path.write_text("* nor this\n")
            self.assertEqual(bits.kit_files(library), before)
            for name in ("ref/nmos.spice", "tech/spice/corners/tt.spice", "tech/spice/kit.lib"):
                path = Path(folder, name)
                path.write_text(path.read_text() + "* changed\n")
                after = bits.kit_files(library)
                self.assertNotEqual(after, before, name)
                before = after


class Call(unittest.TestCase):
    def test_a_program_that_is_not_there(self):
        done = subprocess.run([sys.executable, "-B", str(HERE / "bits.py"), "no/sumac", "no/library"], capture_output=True, text=True)
        self.assertEqual((done.returncode, done.stdout), (2, ""))
        self.assertIn("there is no file no/sumac", done.stderr)

    def test_bad_expected_file_is_refused(self):
        done = subprocess.run([sys.executable, "-B", str(HERE / "bits.py"), "--expected", "no/expected.txt", "no/sumac", "no/library"],
                              capture_output=True, text=True)
        self.assertEqual((done.returncode, done.stdout), (2, ""))
        self.assertIn("cannot read no/expected.txt", done.stderr)
        with tempfile.TemporaryDirectory() as folder:
            bad = Path(folder, "expected.txt")
            bad.write_text("not a digest\n")
            done = subprocess.run([sys.executable, "-B", str(HERE / "bits.py"), "--expected", str(bad), "no/sumac", "no/library"],
                                  capture_output=True, text=True)
        self.assertEqual((done.returncode, done.stdout), (2, ""))
        self.assertIn("cannot understand line", done.stderr)


class Symbols(unittest.TestCase):
    def test_names(self):
        for symbol, function in (("sin", "sin"), ("_sinf", "sin"), ("sinl", "sin"), ("__exp_finite", "exp"), ("___sincos_stret", "sincos"),
                                 ("_ZGVbN2v_sin", "sin"), ("lgamma_r", "lgamma"), ("_exp2f", "exp2"), ("pow@GLIBC_2.29", "pow"),
                                 ("___powidf2", "powidf2"), ("fmod", "fmod"), ("_signal", None), ("_sigaction", None), ("read", None),
                                 ("_RNvNtCs4_9sumac_num4math3exp", None), ("pthread_self", None)):
            self.assertEqual(bits.meaning(symbol), function, symbol)

    def test_a_program_that_calls_the_system(self):
        compiler = shutil.which(os.environ.get("CC", "cc"))
        if not compiler or os.name == "nt":
            self.skipTest("no C compiler")
        with tempfile.TemporaryDirectory() as folder:
            for name, call, good in (("bad", "sin(x) + pow(x, y)", False), ("good", "fmod(x, y)", True)):
                source = Path(folder, f"{name}.c")
                source.write_text("#include <math.h>\n#include <stdlib.h>\n"
                                  f"int main(int n, char **v) {{ double x = getenv(v[0]) ? 0.5 : n, y = n; return (int)({call}); }}\n")
                program = source.with_suffix("")
                subprocess.run([compiler, "-O1", "-o", str(program), str(source), "-lm"], check=True)
                wrong, said = bits.judge_symbols(program)
                self.assertEqual(wrong, None if good else "calls the mathematics of the system", said)
                names = {bits.meaning(name) for name, _, outside in bits.symbols(program) if outside} - {None}
                self.assertEqual(names, {"fmod"} if good else {"sin", "pow"})
                self.assertIn("getenv", " ".join(said))
                failed = [line for line in said if line.startswith("FAIL ")]
                self.assertEqual(len(failed), 0 if good else 3, said)
                self.assertNotIn("getenv", " ".join(failed))

    def test_a_fused_multiply_add_of_the_system(self):
        # Not every program for macOS or Linux can be made here, so without one: a table of symbols is enough.
        for symbol in ("fma", "_fma", "fma@GLIBC_2.2.5"):
            with mock.patch.object(bits, "symbols", lambda path: [("_malloc", "", True), (symbol, "", True)]):
                wrong, said = bits.judge_symbols(Path("some"))
            self.assertEqual(wrong, "calls the mathematics of the system")
            self.assertIn(f"FAIL some: DOES NOT GIVE THE SAME BITS EVERYWHERE: {symbol}", said)

    def test_a_program_that_cannot_be_read(self):
        # What nobody has looked at does not pass, but on Windows, for which there is no reader.
        with tempfile.TemporaryDirectory() as folder:
            for name, data in (("script", b"#!/bin/sh\n"), ("both", b"\xca\xfe\xba\xbe" + bytes(60)), ("bare", b"\x7fELF\x02\x01" + bytes(58))):
                program = Path(folder, name)
                program.write_bytes(data)
                wrong, said = bits.judge_symbols(program)
                self.assertEqual(len(said), 1, said)
                if os.name != "nt" or name == "bare":
                    self.assertEqual(wrong, "cannot be looked at", said)
                    self.assertTrue(said[0].startswith(f"FAIL {name}: "), said)


class Coverage(unittest.TestCase):
    """The decks have all that the sources list.  Who adds something to Sumac is told here to add it to a deck."""

    decks = "\n".join(path.read_text().lower() for path in sorted((HERE / "decks").glob("*.[ci]*")))

    def source(self, path, begin, end="\n];\n"):
        text = (REPO / path).read_text()
        start = text.index(begin)
        return text[start:text.index(end, start)]

    def missing(self, what, wanted, pattern, text=None):
        self.assertGreater(len(wanted), 1, f"the list of {what} is not found in the source any more")
        lack = [w for w in wanted if not re.search(pattern.format(re.escape(w)), text or self.decks, re.M)]
        self.assertEqual(lack, [], f"no deck in tests/bits/decks has these {what}: add them to one")

    def cards(self, kinds, level=None):
        """The model cards of some kinds, one in each line, for transistors those that name this level."""
        found = re.findall(rf"^\.model [\w.]+ (?:{kinds})\b(.*)", self.decks.replace("\n+", " "), re.M)
        return "\n".join(card for card in found if not level or re.search(rf"\blevel={level}\b", card))

    def test_functions(self):
        table = self.source("crates/sumac-netlist/src/functions.rs", "FUNCTIONS:", "    ]\n")
        self.missing("functions", [n for n, meaning in re.findall(r'\("(\w+)", (\w+)', table) if meaning != "Unsupported"], r"\b{}\(")

    def test_functions_of_results(self):
        commands = (HERE / "decks/commands.cir").read_text()
        table = self.source("crates/sumac-post/src/functions.rs", "pub(crate) fn arguments(", "=> return Err")
        # par() quotes an expression and computes nothing.
        self.missing("functions of results", [n for n in re.findall(r'"(\w+)"', table) if n != "par"], r"\b{}\(", commands)

    def test_measurements(self):
        cards = "\n".join(re.findall(r"^\.meas.*", (HERE / "decks/measures.cir").read_text(), re.M))
        self.missing("measurements", "trig targ when find deriv min max pp min_at max_at avg rms integ".split(), r" {} ", cards)
        self.missing("analyses", ["tran", "ac", "dc", "noise"], r"^\.meas {} ", cards)
        self.missing("cards", [".print", ".four", ".step", ".meas"], r"^{} ", self.decks)

    def test_analyses(self):
        table = self.source("crates/sumac-netlist/src/analysis.rs", "pub(crate) fn is_analysis", "\n}\n")
        # .disto is a word that a .print card may begin with, but no analysis here.
        self.missing("analyses", [n for n in re.findall(r'"(\w+)"', table) if n != "disto"], r"^\.{}\b")
        self.missing("kinds of input and output of .pz", ["vol pz", "cur pz"], r"^\.pz .* {}")
        self.missing("forms of .sens", ["ac dec", "\n"], r"^\.sens [iv]\([\w, ]+\) ?{}")

    def test_operators(self):
        self.missing("operators", ["+", "-", "*", "/", "%", "^", "**", "<", "<=", ">", ">=", "==", "!=", "&&", "||", "!", "?"], "{}")
        self.missing("operators of PSpice", ["&", "|"], r"\w ?{} ?[\w~(]")
        self.missing("operators of PSpice", ["~v", "~("], "{}")

    def test_names_that_nobody_defines(self):
        table = self.source("crates/sumac-netlist/src/scope.rs", "// `temp`, `vt` and `gmin` are PSpice's.", '"time" =>')
        # In braces, in quotes or behind an equals sign, as a word of its own.
        self.missing("names", re.findall(r'"(\w+)"', table), r"[{{'=][^}}\n]*\b{}\b")

    def test_elements(self):
        table = self.source("crates/sumac-netlist/src/elements.rs", "let form = match letter {", "            _ =>")
        self.missing("elements", re.findall(r"'([a-z])'", table), r"^{}\w* ")

    def test_waveforms(self):
        table = self.source("crates/sumac-netlist/src/sources.rs", "SHAPES:")
        self.missing("waveforms", re.findall(r'^    \("(\w+)"', table, re.M), r"\b{}\b")

    def test_analyses(self):
        table = self.source("crates/sumac-netlist/src/analysis.rs", "Ok(Some(match self.keyword", "            _ => return Ok(None)")
        self.missing("analyses", re.findall(r'^            "(\w+)" =>', table, re.M), r"^\.{}\b")
        self.missing("scales", ["dec", "oct", "lin"], r"^\.ac {} ")
        self.missing("ways of a sweep", ["dec v1", "temp list"], r"^dc .*{} ")

    def test_integration_methods(self):
        table = self.source("crates/sumac-netlist/src/controls.rs", "options.method = match", "other =>")
        # The first of the names that a method has.
        self.missing("integration methods", re.findall(r'^ +"(\w+)"', table, re.M), r"method={}\b")

    def test_models(self):
        table = self.source("crates/sumac-circuit/src/lib.rs", "pub enum ModelKind {", "\n}\n")
        self.missing("models", re.findall(r"^    (\w+),", table.lower(), re.M), r"^\.model \w+ {}\b")
        self.missing("transistors", ["version=4.5", "version=4.6", "level=49 version=3.2", "level=8 version=3.2"], "{}")

    def test_options_of_bsim4(self):
        table = self.source("crates/sumac-bsim4/src/card.rs", "const OPTIONS:")
        card = (REPO / "crates/sumac-bsim4/src/card.rs").read_text()
        # Some lists of values have a name, because device lines may choose from them, too.
        for name, values in re.findall(r"const (\w+): &\[f64\] = (&\[[\d., ]+\]);", card):
            table = table.replace(f" {name})", f" {values})")
        wanted = []
        for name, default, supported in re.findall(r'\("(\w+)", ([\d.]+), &\[([\d., ]+)\]\)', table):
            wanted += [f"{name}={float(v):g}" for v in supported.split(",") if float(v) != float(default)]
        self.assertIn("rgeomod=8", wanted)
        self.missing("options of BSIM4", wanted, r"\b{}\b")

    def test_layout_on_the_line_of_a_transistor(self):
        table = self.source("crates/sumac-netlist/src/elements.rs", '("min", "min", AsIs)', "\n    ]")
        lines = "\n".join(re.findall(r"^m\w* .*", self.decks, re.M))
        self.missing("parameters of a transistor", re.findall(r'\("(\w+)", "\w+", AsIs\)', table), r"\b{}=", lines)
        psp = self.source("crates/sumac-netlist/src/elements.rs", "const PSP103: Table", "\n    ]\n};")
        n_lines = "\n".join(re.findall(r"^n\w* .*", self.decks, re.M))
        inst = [n for n in re.findall(r'\("(\w+)", "\w+", AsIs\)', psp) if n not in ("off", "icvds", "icvgs", "icvbs")]
        self.missing("parameters on an N line", inst, r"\b{}=", n_lines)

    def test_parameters_of_models(self):
        # A card of another model does not help: many names are common to several.
        # Limits compute nothing.
        limits = r"\w+_max|[lw](?:min|max)"
        for model, path, table, *kinds in (
            ("diode", "diode", "NAMES", "d"),
            ("bipolar transistor", "bjt", "NAMES", "npn|pnp"),
            ("BSIM3", "bsim3", "NAMES", "nmos|pmos", "(?:8|49)"),
            ("resistor", "linear", "RESISTOR", "r"),
            ("capacitor", "linear", "CAPACITOR", "c"),
            ("switch", "switch", "BY_VOLTAGE", "sw"),
            ("switch by current", "switch", "BY_CURRENT", "csw"),
            ("smooth switch", "switch", "SMOOTH_BY_VOLTAGE", "vswitch"),
            ("smooth switch by current", "switch", "SMOOTH_BY_CURRENT", "iswitch"),
        ):
            entry = self.source(f"crates/sumac-models/src/{path}.rs", f"{table}: Names", "\n};\n")
            names = re.findall(r'"(\w+)"', entry.partition("known: &[")[2].partition("],")[0])
            self.missing(f"parameters of the {model}", [n for n in names if not re.fullmatch(limits, n)], r"\b{} ?=", self.cards(*kinds))
        table = self.source("crates/sumac-models/src/mos_parts.rs", "LEVEL1:")
        names = [n for n in re.findall(r'"(\w+)"', table) if n != "level" and not re.fullmatch(limits, n)]
        self.missing("parameters of level 1", names, r"\b{}=", self.cards("nmos|pmos", "1"))
        card = (REPO / "crates/sumac-bsim4/src/card.rs").read_text()
        for table in ("PLAIN_DEFAULTS", "BINNED_DEFAULTS"):
            start = card.index(table + " {")
            text = re.sub(r"//.*", "", card[start:card.index("\n    }\n", start)])
            self.missing("parameters of BSIM4", re.findall(r"(\w+) = ", text), r"\b{}=", self.cards("nmos|pmos", "54"))
        psp = self.source("crates/sumac-psp103/src/card.rs", "match name {\n                \"level\"", "other => {")
        psp = re.sub(r'"swnqs"\s*=>.*?,', "", psp)
        psp = re.sub(r'"rth"[\s\S]*?return Err[\s\S]*?\}', "", psp)
        psp_names = [n for n in dict.fromkeys(re.findall(r'"([a-z0-9_]+)"', psp)) if n != "level" and not re.fullmatch(limits, n)]
        self.missing("parameters of PSP 103", psp_names, r"\b{}=", self.cards("psp103va"))


class Constants(unittest.TestCase):
    def test_they_are_what_the_script_computes(self):
        script = REPO / "crates/sumac-num/src/real/constants.py"
        done = subprocess.run([sys.executable, "-B", str(script), "--check"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        self.assertEqual(done.returncode, 0, done.stdout)


if __name__ == "__main__":
    unittest.main()
