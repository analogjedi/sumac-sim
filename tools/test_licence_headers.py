# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Tests of tools/licence-headers.  They need nothing but Python, and git for three of them.

    python3 -B tools/test_licence_headers.py

Every test builds a small repository in a temporary folder and runs the tool on
it; the last ones run it on the repository this file is in, without changing it.
"""
import contextlib
import importlib.machinery
import importlib.util
import io
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
TOOL = os.path.join(HERE, "licence-headers")

sys.dont_write_bytecode = True
_loader = importlib.machinery.SourceFileLoader("licence_headers", TOOL)
tool = importlib.util.module_from_spec(importlib.util.spec_from_loader("licence_headers", _loader))
_loader.exec_module(tool)

BLOCK = """/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */
"""
HASH = """# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""
LIST = """# Third-party material

Text before the entries, with a name in backquotes: `src/own.rs`.

## Translated code

- Kind: translation
- Source: somewhere, `src/not_a_path.rs`
- Notice: `NOTICE`
- Paths:
  - `src/theirs.rs`
  - `src/models/*.rs`

A paragraph after the list that names `src/own.rs` again.

## Numbers

- Kind: computed with
- Notice: none
- Paths:
  - `data/*.py`

## Kit

- Kind: data from
- Notice: `NOTICE`
- Paths:
  - `kit/cards.sh`

## Behaviour

- Kind: follows
- Notice: none
- Paths:
  - `src/follows.rs`

## A section without a kind

It names `src/free.rs`, which is no entry.
"""


class Case(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp(prefix="licence-headers-test-")
        self.addCleanup(shutil.rmtree, self.root)
        self.put("THIRD-PARTY.md", LIST)

    def put(self, rel, content, mode=None):
        path = os.path.join(self.root, rel)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as f:
            f.write(content if isinstance(content, bytes) else content.encode("utf-8"))
        if mode is not None:
            os.chmod(path, mode)
        return path

    def get(self, rel):
        with open(os.path.join(self.root, rel), "rb") as f:
            return f.read().decode("utf-8")

    def everything(self):
        found = {}
        for folder, _, files in os.walk(self.root):
            for name in files:
                with open(os.path.join(folder, name), "rb") as f:
                    found[os.path.relpath(os.path.join(folder, name), self.root)] = f.read()
        return found

    def run_tool(self, *args):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            status = tool.main(["--root", self.root, *args])
        return status, out.getvalue() + err.getvalue()

    def verdicts(self, *args):
        """The status of a run with --list and what it says about each file.  It may change none."""
        before = self.everything()
        status, out = self.run_tool("--list", *args)
        after = self.everything()
        for found in before, after:
            for name in [n for n in found if n.split(os.sep)[0] == ".git"]:
                del found[name]
        self.assertEqual(after, before, "--list changed a file")
        table = {}
        for line in out.split("\n\n")[0].splitlines():
            table[line[14:]] = line[:13].strip()
        return status, table

    def applied(self):
        """What --list says about each file, and before it the status of the run that then changes files."""
        table = self.verdicts()[1]
        return self.run_tool()[0], table

    def added(self, rel, before, after):
        """The tool turns `before` into `after`, and leaves `after` as it is."""
        self.put(rel, before)
        status, out = self.run_tool()
        self.assertEqual(status, 0, out)
        self.assertEqual(self.get(rel), after)
        status, out = self.run_tool()
        self.assertEqual(status, 0, out)
        self.assertEqual(self.get(rel), after)
        self.assertEqual(self.run_tool("--check")[0], 0)


class Placing(Case):
    def test_rust_file_that_begins_with_its_description(self):
        self.added("src/own.rs", "//! What it does.\n\nfn main() {}\n", BLOCK + "\n//! What it does.\n\nfn main() {}\n")

    def test_rust_attribute_is_not_taken_for_an_interpreter_line(self):
        self.added("src/own.rs", "#![allow(dead_code)]\nfn f() {}\n", BLOCK + "\n#![allow(dead_code)]\nfn f() {}\n")

    def test_c_file_that_begins_with_a_comment(self):
        self.added("a.h", "/* A header.\n * More. */\n#ifndef A\n#endif\n",
                   BLOCK + "\n/* A header.\n * More. */\n#ifndef A\n#endif\n")

    def test_no_second_empty_line(self):
        self.added("a.c", "\nint x;\n", BLOCK + "\nint x;\n")

    def test_every_language_with_block_comments(self):
        for name in ("a.rs", "a.c", "a.h", "a.cpp", "a.hpp", "a.swift", "a.v", "a.sv", "a.metal", "A.RS"):
            with self.subTest(name):
                self.added(os.path.join("src", name), "x\n", BLOCK + "\nx\n")

    def test_a_file_whose_name_does_not_say_what_it_is(self):
        self.added("cosim/systemc/standin/systemc", "// Declarations only.\n#include <cstdint>\n",
                   BLOCK + "\n// Declarations only.\n#include <cstdint>\n")

    def test_python_file_that_begins_with_its_description(self):
        self.added("a.py", '"""What it does."""\nimport os\n', HASH + '"""What it does."""\nimport os\n')

    def test_python_below_the_interpreter_line(self):
        self.added("a.py", '#!/usr/bin/env python3\n"""What it does."""\n', "#!/usr/bin/env python3\n" + HASH + '"""What it does."""\n')

    def test_python_below_the_encoding_line(self):
        self.added("a.py", "#!/usr/bin/env python3\n# -*- coding: utf-8 -*-\nimport os\n",
                   "#!/usr/bin/env python3\n# -*- coding: utf-8 -*-\n" + HASH + "\nimport os\n")
        self.added("b.py", "# vim: set fileencoding=latin-1 :\nx = 1\n", "# vim: set fileencoding=latin-1 :\n" + HASH + "\nx = 1\n")

    def test_python_that_begins_with_a_comment_of_its_own(self):
        self.added("a.py", "# Settings.\nx = 1\n", HASH + "\n# Settings.\nx = 1\n")

    def test_shell_script(self):
        self.added("a.sh", "#!/bin/sh\n# Builds it.\nset -e\n", "#!/bin/sh\n" + HASH + "\n# Builds it.\nset -e\n")
        self.added("b.sh", "#!/bin/sh\n\nset -e\n", "#!/bin/sh\n" + HASH + "\nset -e\n")

    def test_a_file_that_is_one_line_without_an_end(self):
        self.added("a.sh", "#!/bin/sh", "#!/bin/sh\n" + HASH)
        self.added("b.rs", "fn f() {}", BLOCK + "\nfn f() {}")

    def test_script_without_an_ending(self):
        self.added("tools/run", "#!/usr/bin/env python3\nimport os\n", "#!/usr/bin/env python3\n" + HASH + "\nimport os\n")
        self.added("tools/go", "#! /bin/bash -e\necho\n", "#! /bin/bash -e\n" + HASH + "\necho\n")
        self.added("tools/s", "#!/usr/bin/env -S python3 -B\nx = 1\n", "#!/usr/bin/env -S python3 -B\n" + HASH + "\nx = 1\n")

    def test_line_ends_of_the_file_are_kept(self):
        self.added("a.rs", "fn f() {}\r\nfn g() {}\r\n", BLOCK.replace("\n", "\r\n") + "\r\nfn f() {}\r\nfn g() {}\r\n")

    def test_mark_at_the_start_of_the_file_stays_first(self):
        self.added("a.c", "\ufeffint x;\n", "\ufeff" + BLOCK + "\nint x;\n")

    def test_permissions_are_kept(self):
        path = self.put("a.sh", "#!/bin/sh\necho\n", mode=0o755)
        other = self.put("b.py", "x = 1\n", mode=0o640)
        self.assertEqual(self.run_tool()[0], 0)
        self.assertEqual(stat.S_IMODE(os.stat(path).st_mode), 0o755)
        self.assertEqual(stat.S_IMODE(os.stat(other).st_mode), 0o640)
        self.assertTrue(self.get("a.sh").startswith("#!/bin/sh\n# This Source Code Form"))

    def test_nothing_is_left_behind(self):
        self.put("src/a.rs", "fn f() {}\n")
        self.run_tool()
        self.assertEqual(sorted(self.everything()), ["THIRD-PARTY.md", "src/a.rs"])


class Recognising(Case):
    def unchanged(self, rel, content, verdict="has it"):
        self.put(rel, content)
        before = self.everything()
        status, table = self.applied()
        self.assertEqual(table[rel], verdict)
        self.assertEqual(self.everything(), before)
        return status

    def test_the_notice_in_the_other_comment_forms(self):
        lines = "".join("// " + line + "\n" for line in tool.NOTICE)
        self.assertEqual(self.unchanged("a.rs", lines + "\nfn f() {}\n"), 0)
        self.assertEqual(self.unchanged("b.rs", "//! " + "\n//! ".join(tool.NOTICE) + "\nfn f() {}\n"), 0)
        self.assertEqual(self.unchanged("c.c", "/*\n * " + "\n * ".join(tool.NOTICE) + "\n */\nint x;\n"), 0)
        self.assertEqual(self.unchanged("d.c", "/* " + " ".join(tool.NOTICE) + " */\nint x;\n"), 0)

    def test_the_notice_below_another_comment(self):
        self.assertEqual(self.unchanged("a.c", "/* What it is. */\n\n" + BLOCK + "int x;\n"), 0)
        self.assertEqual(self.unchanged("a.py", "#!/usr/bin/env python3\n# What it is.\n#\n" + HASH + "x = 1\n"), 0)

    def test_the_notice_with_the_older_address(self):
        self.assertEqual(self.unchanged("a.c", BLOCK.replace("https://", "http://") + "\nint x;\n"), 0)

    def test_the_notice_as_data_is_not_a_notice(self):
        # A program that holds the words, as this one does, still lacks the notice.
        text = 'const NOTICE: &str = "\\\n' + "\n".join(tool.NOTICE) + '\n";\n'
        self.added("a.rs", text, BLOCK + "\n" + text)
        text = 'NOTICE = """\n' + "\n".join("# " + line for line in tool.NOTICE) + '\n"""\n'
        self.added("a.py", "import os\n" + text, HASH + "\nimport os\n" + text)

    def test_a_changed_notice_is_not_the_notice(self):
        self.put("a.c", BLOCK.replace("v. 2.0", "v. 1.1") + "\nint x;\n")
        self.assertEqual(self.verdicts("--check")[1]["a.c"], "add")

    def test_a_notice_far_down_is_not_at_the_head(self):
        self.put("a.py", "x = 1\n" + HASH)
        self.assertEqual(self.verdicts("--check")[1]["a.py"], "add")

    def test_generated_files_are_left_alone(self):
        self.assertEqual(self.unchanged("a.rs", "// Generated from b.rs by make.py: the same.\nfn f() {}\n", "generated"), 0)
        self.assertEqual(self.unchanged("b.py", "#!/usr/bin/env python3\n# @generated\nx = 1\n", "generated"), 0)
        self.assertEqual(self.unchanged("c.h", "/* Made by a program. DO NOT EDIT. */\n", "generated"), 0)
        # Only where a file begins.
        self.put("d.rs", "fn f() {}\n\n\n\n\n// The table is generated by g().\n")
        self.assertEqual(self.verdicts("--check")[1]["d.rs"], "add")

    def test_empty_files_are_left_alone(self):
        self.assertEqual(self.unchanged("a.py", "", "empty"), 0)
        self.assertEqual(self.unchanged("b.rs", "\n\n", "empty"), 0)

    def test_kinds_that_take_no_notice(self):
        for name in ("a.cir", "b.inc", "b.lib", "p.csv", "q.pwl", "c.md", "d.toml", "Cargo.lock", "e.json", "f.txt", "g.patch", ".gitignore",
                     "LICENSE", "LICENSE-BSIM4", "NOTICE", "COPYRIGHT", "h.golden", "i.inst", "chart.svg"):
            with self.subTest(name):
                self.assertEqual(self.unchanged(os.path.join("x", name), "* title\n.end\n", "no notice"), 0)
        self.assertEqual(self.unchanged("x/j.raw", b"\xff\xfe\x00binary", "no notice"), 0)
        self.assertEqual(self.unchanged("x/k.json.gz", b"\x1f\x8b\x08\x00\xff", "no notice"), 0)


class Refusing(Case):
    def refused(self, rel, content, verdict):
        self.put(rel, content)
        self.put("src/fine.rs", "fn f() {}\n")
        before = self.everything()
        status, table = self.verdicts("--check")
        self.assertEqual((status, table[rel]), (1, verdict))
        self.assertEqual(self.everything(), before)
        # Without --check the others get the notice, this one stays, and the status says so.
        status, out = self.run_tool()
        self.assertEqual(status, 1, out)
        self.assertIn(rel, out)
        self.assertEqual(self.get(rel).encode("utf-8"), before[rel])
        self.assertTrue(self.get("src/fine.rs").startswith(BLOCK))

    def test_a_file_with_a_copyright_line_of_its_own(self):
        self.refused("src/taken.c", "/* Copyright (c) 1999 Somebody Else. */\nint x;\n", "other notice")

    def test_other_forms_of_a_notice(self):
        for k, head in enumerate((
                "// Copyright 2020 The Authors\n",
                "// SPDX-License-Identifier: Apache-2.0\n",
                "/*\n * (c) 2011 A Company\n */\n",
                "// Author: somebody\n//\n// All rights reserved.\n",
                "// Permission is hereby granted, free of charge, to any person\n",
                "// under the terms of the GNU General Public License as published\n",
                "// under the terms of the GNU Lesser General Public Licence\n",
                '"""A module.\n\nCopyright \u00a9 2015 Somebody\n"""\n',
                "// Redistribution and use in source and binary forms, with or without\n")):
            with self.subTest(head):
                rel = f"src/taken{k}.py" if head.startswith('"') else f"src/taken{k}.rs"
                self.put(rel, head + "x\n")
                self.assertEqual(self.verdicts("--check")[1][rel], "other notice")

    def test_words_about_licences_are_not_a_notice(self):
        self.put("a.rs", "//! Reads the licence and checks who holds the copyright, the kit's\n"
                         "//! authors (licensed under the Apache License 2.0).\nfn f() {}\n")
        self.assertEqual(self.verdicts("--check")[1]["a.rs"], "add")

    def test_a_copyright_line_far_down_does_not_count(self):
        self.put("a.rs", "fn f() {}\n" * 40 + "// Copyright 1993 by Somebody.\n")
        self.assertEqual(self.verdicts("--check")[1]["a.rs"], "add")

    def test_a_kind_the_tool_does_not_know(self):
        self.refused("src/a.go", "package main\n", "unknown kind")

    def test_a_script_for_an_interpreter_the_tool_does_not_know(self):
        self.refused("tools/run", "#!/usr/bin/env node\nconsole.log(1)\n", "unknown kind")

    def test_a_file_without_ending_that_is_no_script(self):
        self.refused("tools/data", "1 2 3\n", "unknown kind")


class Others(Case):
    def test_listed_files_are_left_alone(self):
        own = ("src/own.rs", "src/follows.rs", "src/free.rs", "src/not_a_path.rs", "src/models/deep/a.rs",
               "data/sub/a.py", "kit/cards.py", "other/src/theirs.rs", "src/theirs.rs.py")
        theirs = ("src/theirs.rs", "src/models/a.rs", "src/models/b.rs", "data/make.py", "kit/cards.sh")
        for rel in own + theirs:
            self.put(rel, "x\n")
        before = self.everything()
        status, table = self.applied()
        self.assertEqual(status, 0)
        for rel in own:
            self.assertEqual(table[rel], "add", rel)
            self.assertNotEqual(self.everything()[rel], before[rel], rel)
        for rel in theirs:
            self.assertEqual(table[rel], "of others", rel)
            self.assertEqual(self.everything()[rel], before[rel], rel)

    def test_a_listed_file_is_left_alone_whatever_it_holds(self):
        self.put("src/theirs.rs", "// Copyright (c) 1999 Somebody Else.\nfn f() {}\n")
        self.put("src/models/a.rs", b"\xff\xfe not text")
        self.assertEqual(self.verdicts("--check"), (0, {"THIRD-PARTY.md": "no notice", "src/theirs.rs": "of others",
                                                        "src/models/a.rs": "of others"}))

    def test_the_entries_are_read_as_the_test_of_the_notices_reads_them(self):
        self.assertEqual(tool.entries(LIST), [
            ("Translated code", "translation", ["src/theirs.rs", "src/models/*.rs"]),
            ("Numbers", "computed with", ["data/*.py"]),
            ("Kit", "data from", ["kit/cards.sh"]),
            ("Behaviour", "follows", ["src/follows.rs"]),
        ])

    def test_a_star_stands_for_part_of_one_name(self):
        self.assertTrue(tool.pattern("a/*.rs").match("a/b.rs"))
        self.assertTrue(tool.pattern("a/x_*.golden").match("a/x_tt.golden"))
        self.assertFalse(tool.pattern("a/*.rs").match("a/b/c.rs"))
        self.assertFalse(tool.pattern("a/*.rs").match("a/b.rs.bak"))
        self.assertFalse(tool.pattern("a/b.rs").match("a/bxrs"))
        self.assertFalse(tool.pattern("a/b.rs").match("x/a/b.rs"))


class Trouble(Case):
    def nothing_done(self, message):
        self.put("src/a.rs", "fn f() {}\n")
        before = self.everything()
        for args in ((), ("--check",)):
            status, out = self.run_tool(*args)
            self.assertEqual(status, 2, out)
            self.assertIn(message, out)
            self.assertEqual(self.everything(), before)

    def test_without_the_list_nothing_is_done(self):
        os.unlink(os.path.join(self.root, "THIRD-PARTY.md"))
        self.nothing_done("THIRD-PARTY.md cannot be read")

    def test_a_list_without_entries(self):
        self.put("THIRD-PARTY.md", "# Third-party material\n\n## Nothing\n\nNo entries here.\n")
        self.nothing_done("has no entry")

    def test_a_kind_that_is_not_known(self):
        self.put("THIRD-PARTY.md", LIST.replace("- Kind: follows", "- Kind: borrowed"))
        self.nothing_done("'borrowed'")

    def test_a_source_file_that_is_not_text(self):
        self.put("src/b.rs", b"fn f() {} // \xff\xfe\n")
        self.nothing_done("src/b.rs is not text")

    @unittest.skipIf(os.name != "posix" or os.geteuid() == 0, "needs permissions that hold")
    def test_a_file_that_cannot_be_read(self):
        self.put("src/b.rs", "fn g() {}\n", mode=0o000)
        self.addCleanup(os.chmod, os.path.join(self.root, "src/b.rs"), 0o600)
        self.put("src/a.rs", "fn f() {}\n")
        for args in ((), ("--check",)):
            status, out = self.run_tool(*args)
            self.assertEqual(status, 2, out)
            self.assertIn("nothing was changed", out)
            self.assertEqual(self.get("src/a.rs"), "fn f() {}\n")

    @unittest.skipIf(os.name != "posix" or os.geteuid() == 0, "needs permissions that hold")
    def test_a_file_that_cannot_be_written(self):
        self.put("a/x.rs", "fn f() {}\n")
        self.put("b/y.rs", "fn g() {}\n")
        self.put("c/z.rs", "fn h() {}\n")
        os.chmod(os.path.join(self.root, "b"), 0o500)
        self.addCleanup(os.chmod, os.path.join(self.root, "b"), 0o700)
        status, out = self.run_tool()
        self.assertEqual(status, 2, out)
        self.assertIn("b/y.rs cannot be written", out)
        self.assertIn("1 of 3 files were changed before it", out)
        self.assertTrue(self.get("a/x.rs").startswith(BLOCK))
        self.assertEqual(self.get("b/y.rs"), "fn g() {}\n")
        self.assertEqual(self.get("c/z.rs"), "fn h() {}\n")
        self.assertEqual(sorted(os.listdir(os.path.join(self.root, "b"))), ["y.rs"])


class Checking(Case):
    def test_check_changes_nothing_and_says_what_is_missing(self):
        self.put("src/a.rs", "fn f() {}\n")
        self.put("src/b.rs", BLOCK + "\nfn g() {}\n")
        self.put("tools/x.py", "x = 1\n")
        self.put("deck.cir", "* title\n")
        before = self.everything()
        status, out = self.run_tool("--check")
        self.assertEqual(status, 1)
        self.assertEqual(self.everything(), before)
        self.assertIn("lack the notice: 2 files", out)
        self.assertIn("src/a.rs", out)
        self.assertIn("tools/x.py", out)
        self.assertNotIn("src/b.rs", out)
        self.assertIn("have the notice: 1 files", out)
        self.assertIn("take no notice: 2 files", out)

    def test_list_changes_nothing_either(self):
        # It did once: asked what the tool would do, it did it, to 248 files.
        self.put("src/a.rs", "fn f() {}\n")
        self.put("src/b.rs", BLOCK + "\nfn g() {}\n")
        self.put("tools/x.py", "x = 1\n")
        before = self.everything()
        for args in (("--list",), ("--list", "--check"), ("--check", "--list")):
            status, out = self.run_tool(*args)
            self.assertEqual(status, 1, args)
            self.assertEqual(self.everything(), before, args)
            self.assertIn("add           src/a.rs\n", out)
            self.assertIn("has it        src/b.rs\n", out)
            self.assertIn("add           tools/x.py\n", out)
            self.assertIn("lack the notice: 2 files", out)
            self.assertNotIn("notice added", out)
        self.put("src/a.rs", BLOCK + "\nfn f() {}\n")
        self.put("tools/x.py", HASH + "\nx = 1\n")
        self.assertEqual(self.run_tool("--list")[0], 0)

    def test_as_a_program_list_changes_nothing(self):
        self.put("src/a.rs", "fn f() {}\n")
        run = subprocess.run([sys.executable, "-B", TOOL, "--root", self.root, "--list"], capture_output=True, text=True)
        self.assertEqual(run.returncode, 1, run.stderr)
        self.assertIn("add           src/a.rs\n", run.stdout)
        self.assertEqual(self.get("src/a.rs"), "fn f() {}\n")

    def test_after_a_run_the_check_passes_and_a_second_run_changes_nothing(self):
        for rel, content in (("src/a.rs", "//! A.\n"), ("b.py", "#!/usr/bin/env python3\nx = 1\n"), ("c.sh", "#!/bin/sh\n"),
                             ("d.h", "#pragma once\n"), ("e.sv", "module m; endmodule\n"), ("f.swift", "print(1)\n")):
            self.put(rel, content)
        self.assertEqual(self.run_tool("--check")[0], 1)
        status, out = self.run_tool()
        self.assertEqual(status, 0, out)
        self.assertIn("notice added: 6 files", out)
        once = self.everything()
        self.assertEqual(self.run_tool("--check")[0], 0)
        status, out = self.run_tool()
        self.assertEqual(status, 0)
        self.assertNotIn("notice added", out)
        self.assertEqual(self.everything(), once)

    def test_as_a_program(self):
        self.put("src/a.rs", "fn f() {}\n")
        run = subprocess.run([sys.executable, "-B", TOOL, "--root", self.root, "--check"], capture_output=True, text=True)
        self.assertEqual(run.returncode, 1, run.stderr)
        self.assertIn("lack the notice: 1 files", run.stdout)
        self.assertEqual(subprocess.run([sys.executable, "-B", TOOL, "--root", self.root], capture_output=True).returncode, 0)
        self.assertEqual(subprocess.run([sys.executable, "-B", TOOL, "--root", self.root, "--check"],
                                        capture_output=True).returncode, 0)
        self.assertTrue(os.access(TOOL, os.X_OK), "tools/licence-headers is not executable")

    def test_links_are_not_followed(self):
        outside = tempfile.mkdtemp(prefix="licence-headers-test-")
        self.addCleanup(shutil.rmtree, outside)
        target = os.path.join(outside, "far.rs")
        with open(target, "w") as f:
            f.write("fn far() {}\n")
        os.makedirs(os.path.join(self.root, "src"))
        os.symlink(target, os.path.join(self.root, "src", "link.rs"))
        status, table = self.applied()
        self.assertEqual((status, table["src/link.rs"]), (0, "not a file"))
        with open(target) as f:
            self.assertEqual(f.read(), "fn far() {}\n")


@unittest.skipUnless(shutil.which("git"), "git is not installed")
class WithGit(Case):
    def git(self, *args):
        subprocess.run(["git", "-C", self.root, *args], check=True, capture_output=True)

    def test_only_tracked_files_are_touched(self):
        self.git("init", "-q")
        self.put("src/a.rs", "fn f() {}\n")
        self.put("src/new.rs", "fn g() {}\n")
        self.put("target/debug/build.rs", "fn h() {}\n")
        self.git("add", "THIRD-PARTY.md", "src/a.rs")
        status, table = self.applied()
        self.assertEqual(status, 0)
        self.assertEqual(table, {"THIRD-PARTY.md": "no notice", "src/a.rs": "add"})
        self.assertTrue(self.get("src/a.rs").startswith(BLOCK))
        self.assertEqual(self.get("src/new.rs"), "fn g() {}\n")
        self.assertEqual(self.get("target/debug/build.rs"), "fn h() {}\n")

    def test_a_tracked_file_that_was_deleted(self):
        self.git("init", "-q")
        self.put("src/a.rs", "fn f() {}\n")
        self.git("add", "THIRD-PARTY.md", "src/a.rs")
        os.unlink(os.path.join(self.root, "src/a.rs"))
        self.assertEqual(self.applied(), (0, {"THIRD-PARTY.md": "no notice"}))

    def test_a_folder_inside_a_repository_is_walked(self):
        self.git("init", "-q")
        self.put("sub/THIRD-PARTY.md", LIST)
        self.put("sub/src/a.rs", "fn f() {}\n")
        self.put("sub/target/b.rs", "fn g() {}\n")
        self.put("sub/.hidden/c.rs", "fn h() {}\n")
        sub = os.path.join(self.root, "sub")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            listed = tool.main(["--root", sub, "--list"])
            status = tool.main(["--root", sub])
        self.assertEqual((listed, status), (1, 0))
        self.assertEqual(sorted(line[14:] for line in out.getvalue().split("\n\n")[0].splitlines()),
                         ["THIRD-PARTY.md", "src/a.rs"])
        self.assertTrue(self.get("sub/src/a.rs").startswith(BLOCK))
        self.assertEqual(self.get("sub/target/b.rs"), "fn g() {}\n")
        self.assertEqual(self.get("sub/.hidden/c.rs"), "fn h() {}\n")


class ThisRepository(unittest.TestCase):
    """The tool and the list of third-party material of this repository agree."""

    ROOT = os.path.dirname(HERE)

    def setUp(self):
        if not os.path.exists(os.path.join(self.ROOT, "THIRD-PARTY.md")):
            self.skipTest("not inside the repository")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.status = tool.main(["--root", self.ROOT, "--check", "--list"])
        self.out = out.getvalue()
        self.table = {line[14:]: line[:13].strip() for line in self.out.split("\n\n")[0].splitlines()}

    def test_the_tool_can_decide_about_every_file(self):
        self.assertIn(self.status, (0, 1), self.out)
        undecided = sorted(rel for rel, verdict in self.table.items() if verdict in ("unknown kind", "other notice"))
        self.assertEqual(undecided, [])

    def test_translations_and_generated_files_are_left_alone(self):
        for rel in ("crates/sumac-bsim4/src/equations.rs", "crates/sumac-bsim4/src/values_equations.rs",
                    "crates/sumac-bsim4/src/limiting.rs", "crates/sumac-models/src/bsim3.rs",
                    "crates/sumac-num/src/math.rs"):
            self.assertEqual(self.table.get(rel), "of others", rel)

    def test_what_follows_others_is_the_projects_own(self):
        for rel in ("crates/sumac-netlist/src/lib.rs", "crates/sumac-models/src/diode.rs",
                    "cosim/icarus/vpi_ieee1364.h", "cosim/systemc/standin/systemc"):
            self.assertIn(self.table.get(rel), ("add", "has it"), rel)

    def test_files_that_had_the_notice_are_recognised(self):
        for rel in ("cosim/icarus/engine.c", "cosim/python/sumac_cosim.py", "crates/sumac-capi/include/sumac.h",
                    "python/sumac/__init__.py", "tools/licence-headers", "tools/test_licence_headers.py"):
            self.assertEqual(self.table.get(rel), "has it", rel)

    def test_netlists_and_data_take_no_notice(self):
        for rel, verdict in self.table.items():
            if rel.endswith((".cir", ".inc", ".csv", ".pwl", ".md", ".toml", ".lock", ".json", ".gz", ".raw", ".f64", ".golden", ".inst")):
                self.assertIn(verdict, ("no notice", "of others"), rel)


if __name__ == "__main__":
    unittest.main()
