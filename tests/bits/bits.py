#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""One line of text for all that Sumac computes on this machine.

    bits.py [--kit sky130.lib.spice] [--expected FILE] [--against LOG] PROGRAM LIBRARY
    bits.py --compare LOG LOG

The same commit, netlist and options give the same results, bit for bit, on every
platform that Sumac supports ("Determinism" in docs/architecture.md).  This program
shows whether they do.  It runs every deck in decks/, which between them have every
kind of source, element, model, expression function, integration method and analysis,
and prints a digest of the results of each and ONE digest of them all: two machines
that print the same line compute the same.  What it prints is a log to keep: --against
takes the log of another machine and names the decks whose results differ, --compare
does that with two logs.  With --kit a second digest covers the decks in kit/, which
need the SkyWater 130 kit; a machine without it can compare the first.

A digest covers the names, axes and values of all plots, every bit of them, but not the
date and the title in a raw file.  If a deck measures, prints or has commands, it covers
what comes out of that, too.  It is the beginning of a SHA-256.

Each deck runs twice, in the command with one thread and in the shared library with
four, and both must give the same.  One deck, external.cir, is driven step by step
through the library and the Python package.  At last this program looks at which
functions of the system the command and the library import: none that computes a number
may be among them, unless there is only one right result.

Exit status: 0 if all decks ran, both ways gave the same, no such function is imported,
any --expected digests match and nothing differs from the other log; 1 if not; 2 for a
wrong call.
"""
import argparse
import hashlib
import json
import os
import platform
import re
import struct
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
DRIVEN = "external"
THREADS = 4
# Of the 64 digits of a SHA-256.  Chance makes two results look alike once in 2^64 times.
DIGITS = 16


# Results --------------------------------------------------------------------

def canonical(raw):
    """What a raw file says, without its title and its date, as pieces of bytes."""
    at = 0
    while at < len(raw) or at == 0:
        head = {}
        while True:
            end = raw.find(b"\n", at)
            if end < 0:
                raise ValueError("the raw file ends too early")
            line, at = raw[at:end], end + 1
            key, _, value = line.partition(b":")
            if key == b"Binary":
                break
            if key == b"Variables":
                for _ in range(int(head[b"No. Variables"])):
                    end = raw.index(b"\n", at)
                    # Number, name and kind.
                    yield b" ".join(raw[at:end].split()) + b"\n"
                    at = end + 1
            else:
                head[key] = value.strip()
                if key not in (b"Title", b"Date"):
                    yield key + b": " + value.strip() + b"\n"
        size = 16 if b"complex" in head[b"Flags"] else 8
        length = size * int(head[b"No. Variables"]) * int(head[b"No. Points"])
        values = raw[at:at + length]
        if len(values) != length:
            raise ValueError("the raw file ends too early")
        yield values
        at += length


def shorten(digest):
    return digest.hexdigest()[:DIGITS]


def worked_out(text):
    """What each step of a run has besides waveforms, as bytes: measurements, tables, harmonics
    and what a block of commands printed.  Nothing if the deck asks for none of it.  The text is
    that of --json, whose numbers have all their digits."""
    steps = [{key: step[key] for key in ("measures", "tables", "fourier", "output")} for step in json.loads(text)["steps"]]
    return json.dumps(steps).encode() if any(any(step.values()) for step in steps) else b""


def digest_of(path):
    """The digest of a raw file and of the .json beside it, or None if one is missing or not whole."""
    found, path = hashlib.sha256(), Path(path)
    try:
        for piece in canonical(path.read_bytes()):
            found.update(piece)
        found.update(worked_out(path.with_suffix(".json").read_text()))
    except (OSError, ValueError, KeyError):
        return None
    return shorten(found)


def total(digests):
    """The digest over the digests of several decks, whatever order they are in."""
    text = "".join(f"{name} {digest}\n" for name, digest in sorted(digests.items()))
    return shorten(hashlib.sha256(text.encode()))


# Runs -----------------------------------------------------------------------

def by_command(program, deck, out, threads, env):
    """Run a deck in the command.  Returns what went wrong, or None."""
    done = subprocess.run([str(program), "run", str(deck), "--raw", str(out), "--threads", str(threads), "--json"],
                          env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, errors="replace")
    out.with_suffix(".json").write_text(done.stdout)
    if done.returncode != 0 or not out.exists():
        said = [line for line in done.stderr.splitlines() if line.startswith("error")] or done.stderr.splitlines()
        return f"{said[0] if said else 'it says nothing'} (exit status {done.returncode})"
    return None


def by_library(library, decks, out, env):
    """Run all decks in the shared library, in one other process.  Returns what went wrong for each."""
    work = "".join(f"{name}\t{deck}\n" for name, deck in decks.items())
    done = subprocess.run([sys.executable, "-B", str(HERE / "bits.py"), "--in-library", str(out), str(library)],
                          input=work, env=env, capture_output=True, text=True, errors="replace")
    said = dict(line.split("\t", 1) for line in done.stdout.splitlines() if "\t" in line)
    lost = f"the process with the library ended with status {done.returncode}: {done.stderr.strip()[-300:]}"
    return {name: None if said.get(name) == "done" else said.get(name, lost) for name in decks}


def in_library(library, out):
    """The other process: run the decks that stand in the input."""
    os.environ["SUMAC_LIBRARY"] = str(library)
    sys.path.insert(0, str(REPO / "python"))
    import sumac

    for line in sys.stdin.read().splitlines():
        name, deck = line.split("\t")
        try:
            circuit = sumac.load(deck)
            circuit.option("threads", THREADS)
            if name == DRIVEN:
                drive(circuit, out / f"{name}.raw")
                (out / f"{name}.json").write_text('{"steps": []}')
            else:
                outcome = circuit.simulate(raw=out / f"{name}.raw")
                (out / f"{name}.json").write_text(outcome.json())
            said = "done"
        except sumac.SumacError as error:
            said = " ".join(str(error).split())
        print(f"{name}\t{said}", flush=True)


def drive(circuit, path):
    """Move the source of external.cir step by step, as a program does that computes its value from
    the results, and write all that is seen on the way in the form of a raw file."""
    step, rows = 25e-9, []
    with open(path, "wb") as out:
        sim = circuit.simulation()
        sim.control("vdac", 0.25)
        sim.start(step=1e-9, stop=64 * step)
        level = 0.25
        for k in range(1, 65):
            # Half of the way in steps that are looked at first, half in one go.
            until, middle = k * step, (k - 0.5) * step
            while sim.time < middle:
                end = sim.propose(middle)
                rows.append([end, sim.interpolate("v(b)", 0.5 * (sim.time + end)), *sim.proposed()[1]])
                sim.commit()
            sim.advance(until)
            rows.append([sim.time, 0.0, *sim.values()])
            # Only operations whose results IEEE 754 fixes.
            level = 0.5 * level + (0.75 if sim["v(b)"] < 0.5 else 0.0) + (k * 37 % 64) / 256
            sim.set("vdac", level, ramp=1e-9 if k % 3 else 10e-12)
        names = ["time", "middle", *sim.signals]
        head = f"Plotname: driven\nFlags: real\nNo. Variables: {len(names)}\nNo. Points: {len(rows)}\nVariables:\n"
        head += "".join(f"\t{k}\t{name}\tvalue\n" for k, name in enumerate(names))
        out.write(head.encode() + b"Binary:\n")
        for row in rows:
            out.write(struct.pack(f"<{len(row)}d", *row))


def run_decks(program, library, decks, work, env, jobs):
    """Run every deck in the command and in the library.  Returns {name: digest} and {name: what went wrong}."""
    one, four = work / "command", work / "library"
    for folder in (one, four):
        folder.mkdir(parents=True, exist_ok=True)
        for old in [*folder.glob("*.raw"), *folder.glob("*.json")]:
            old.unlink()
    alone = {name: deck for name, deck in decks.items() if name != DRIVEN}
    with ThreadPoolExecutor(jobs) as pool:
        said = dict(zip(alone, pool.map(lambda n: by_command(program, alone[n], one / f"{n}.raw", 1, env), alone)))
    wrong = {name: what for name, what in said.items() if what}
    for name, what in by_library(library, decks, four, env).items():
        if what:
            wrong.setdefault(name, f"in the library: {what}")
    digests = {}
    for name in decks:
        if name in wrong:
            continue
        found = [digest_of(folder / f"{name}.raw") for folder in ((four,) if name == DRIVEN else (one, four))]
        if None in found:
            wrong[name] = "the raw file is not whole"
            continue
        digests[name] = found[0]
        if len(set(found)) == 2:
            # Which of the two makes the difference?
            by_command(program, decks[name], work / "threads.raw", THREADS, env)
            threads = digest_of(work / "threads.raw") != found[0]
            wrong[name] = (f"{found[0]} in the command with one thread, {found[1]} in the library with {THREADS}: "
                           f"{'the number of threads' if threads else 'which of them it is'} makes a difference")
    return digests, wrong


# What a program imports -----------------------------------------------------

# Functions of mathematics whose results the C standard leaves to the library, by their
# names in C.  All of them may differ between two systems in the last bits.
OPEN = set("""sin cos tan asin acos atan atan2 sincos sinh cosh tanh asinh acosh atanh exp exp2 exp10 pow10 expm1 log log2
log10 log1p pow powi powidf2 powisf2 powr pown rootn compoundn cbrt hypot rsqrt erf erfc lgamma tgamma gamma sinpi cospi tanpi
sincospi asinpi acospi atanpi atan2pi j0 j1 jn y0 y1 yn fmax fmin cexp clog cpow cabs carg csqrt csin ccos ctan casin
cacos catan csinh ccosh ctanh casinh cacosh catanh""".split())
# This one has one right result. But every build has an instruction for it, or a function of its own, so who calls the
# library's has passed sumac_num::math::fma by, and the bits would rest on that library.
OPEN.add("fma")
# Those that have one right result, which IEEE 754 or the C standard defines.
EXACT = set("""fmod remainder remquo rint nearbyint round roundeven lround llround lrint llrint trunc floor ceil sqrt fabs
copysign nextafter nexttoward ldexp scalbn scalbln frexp modf ilogb logb fdim""".split())


# What else can stand around such a name: _sin on macOS, sinf and sinl for other types,
# __exp_finite, __sincos_stret, lgamma_r, and _ZGVbN2v_sin for several numbers at a time.
NAMED = re.compile(rf"(?:_ZGV\w+?_|_*)({'|'.join(sorted(OPEN | EXACT, key=len, reverse=True))})(?:f|l)?(?:_finite|_stret|_r)?")


def meaning(symbol):
    """The function of mathematics that a symbol names, or None."""
    found = NAMED.fullmatch(symbol.split("@")[0])
    return found and found.group(1)


def symbols(path):
    """(name, library or '', whether it is imported) for each symbol of a program for Linux or macOS."""
    data = Path(path).read_bytes()
    if data[:4] == b"\x7fELF" and data[4] == 2 and data[5] == 1:
        return elf(data)
    if data[:4] == b"\xcf\xfa\xed\xfe":
        return mach_o(data)
    raise ValueError("neither a 64-bit program for Linux nor one for macOS")


def text_at(data, at):
    return data[at:data.index(b"\0", at)].decode("latin-1")


def elf(data):
    start, = struct.unpack_from("<Q", data, 0x28)
    size, count = struct.unpack_from("<HH", data, 0x3A)
    # Name, type, flags, address, offset, size, link, info, alignment and size of an entry.
    sections = [struct.unpack_from("<IIQQQQIIQQ", data, start + k * size) for k in range(count)]
    needed, versions = {}, None
    for _, kind, _, _, offset, length, link, _, _, _ in sections:
        if kind == 0x6FFFFFFF:
            versions = struct.unpack_from(f"<{length // 2}H", data, offset)
        elif kind == 0x6FFFFFFE:
            # Which library each version of a symbol comes from.
            names, at = sections[link][4], offset
            while True:
                _, entries, file, first, following = struct.unpack_from("<HHIII", data, at)
                entry = at + first
                for _ in range(entries):
                    _, _, number, _, after = struct.unpack_from("<IHHII", data, entry)
                    needed[number & 0x7FFF] = text_at(data, names + file)
                    entry += after
                if following == 0:
                    break
                at += following
    found = []
    for _, kind, _, _, offset, length, link, _, _, size in sections:
        if kind not in (2, 11):
            continue
        for k in range(1, length // size):
            name, _, _, section = struct.unpack_from("<IBBH", data, offset + k * size)
            name = text_at(data, sections[link][4] + name)
            library = needed.get(versions[k] & 0x7FFF, "") if kind == 11 and versions else ""
            # The full table repeats the imports, without their libraries.
            if name and (section != 0 or kind == 11):
                found.append((name, library, section == 0))
    return found


def mach_o(data):
    count, = struct.unpack_from("<I", data, 16)
    at, found = 32, []
    for _ in range(count):
        command, length = struct.unpack_from("<II", data, at)
        if command == 2:
            table, entries, texts, _ = struct.unpack_from("<IIII", data, at + 8)
            for k in range(entries):
                name, kind = struct.unpack_from("<IB", data, table + 16 * k)
                name = text_at(data, texts + name)
                # Not what is there for a debugger.
                if name and not kind & 0xE0:
                    found.append((name, "", kind & 0x0E == 0))
        at += length
    return found


def judge_symbols(path):
    """(None or what is wrong if the program computes with other functions than its own, lines for the log)"""
    try:
        found = symbols(path)
    except ValueError as error:
        if os.name == "nt":
            return None, [f"{path.name}: not looked at, {error}"]
        return "cannot be looked at", [f"FAIL {path.name}: {error}"]
    if not found:
        return "cannot be looked at", [f"FAIL {path.name}: it has no symbols, so nothing says which functions it calls"]
    # Whatever else comes from the library of mathematics, nobody has looked at yet.
    bad = sorted({name for name, library, outside in found
                  if meaning(name) in OPEN or outside and library.startswith("libm.") and not meaning(name)})
    imported = sorted({name for name, _, outside in found if outside and name not in bad})
    exact = [name for name in imported if meaning(name)]
    rest = [name for name in imported if not meaning(name)]
    lines = [f"{path.name}: it has only one right result, whoever computes it: {name}" for name in exact]
    lines += [f"FAIL {path.name}: DOES NOT GIVE THE SAME BITS EVERYWHERE: {name}" for name in bad]
    if bad:
        lines.append(f"FAIL {path.name}: something calls the mathematics of the system or a power with a whole exponent. "
                     "sumac_num::real and sumac_num::math have functions that are the same everywhere")
    lines.append(f"{path.name}: imported for memory, files, threads, time and the like, computes nothing: " + " ".join(rest))
    return "calls the mathematics of the system" if bad else None, lines


# Logs -----------------------------------------------------------------------

def output(*command):
    try:
        done = subprocess.run(command, cwd=REPO, stdin=subprocess.DEVNULL, capture_output=True, text=True, errors="replace")
    except OSError:
        return None
    return done.stdout.strip() if done.returncode == 0 else None


def commit():
    found = output("git", "rev-parse", "HEAD")
    if not found:
        return "unknown"
    return found + (" with changes" if output("git", "status", "--porcelain", "--untracked-files=no") else "")


def machine():
    """The system, the processor and the compiler."""
    chip = output("sysctl", "-n", "machdep.cpu.brand_string")
    if not chip and os.path.exists("/proc/cpuinfo"):
        chip = re.search(r"^model name\s*: (.*)$", Path("/proc/cpuinfo").read_text(), re.M)
        chip = chip and chip.group(1)
    parts = [platform.platform(), chip, output(os.environ.get("RUSTC", "rustc"), "--version")]
    return ", ".join(p for p in parts if p)


def kit_files(library):
    """A digest of all files that the library of the kit reads: two kits with one name need not be the same.
    Most of them, the transistors among them, are not in the folder of the library."""
    library = Path(library).resolve()
    found, waiting = {}, [library]
    while waiting:
        path = waiting.pop()
        if path in found or not path.is_file():
            continue
        text = path.read_bytes()
        found[path] = hashlib.sha256(text).digest()
        for name in re.findall(rb'^\s*\.include\s+"([^"\n]+)"', text, re.M | re.I):
            waiting.append((path.parent / os.fsdecode(name)).resolve())
    named = {Path(os.path.relpath(path, library.parent)).as_posix(): digest for path, digest in found.items()}
    return shorten(hashlib.sha256(b"".join(f"{name}\n".encode() + named[name] for name in sorted(named))))


def parse(text):
    """The words of a log: {'commit': ..., 'machine': ..., 'decks': {name: digest}, 'kit': {...}}."""
    log = {"commit": "unknown", "machine": "an unknown machine", "decks": {}, "kit": {}, "kit files": None}
    for line in text.splitlines():
        head = re.match(r"(commit|machine|kit files) (.+)$", line)
        deck = re.match(rf"  (kit/)?(\S+) +([0-9a-f]{{{DIGITS}}})$", line)
        if head:
            log[head.group(1)] = head.group(2)
        elif deck:
            log["kit" if deck.group(1) else "decks"][deck.group(2)] = deck.group(3)
    return log


def compare(mine, other):
    """What two logs, as text, say about each other: (whether nothing differs, one sentence)."""
    a, b = parse(mine), parse(other)
    if not a["decks"] or not b["decks"]:
        return False, "there is no digest of a deck in the other log" if a["decks"] else "there is no digest of a deck"
    where = b["machine"]
    if a["commit"] != b["commit"]:
        where += f", which has another commit ({b['commit'][:10]}{' with changes' if 'changes' in b['commit'] else ''})"
    parts = ["decks"] + (["kit"] if a["kit"] and b["kit"] else [])
    prefix = {"decks": "", "kit": "kit/"}
    differ, alone, same = [], [], 0
    for part in parts:
        for name in sorted(set(a[part]) | set(b[part])):
            if name not in a[part] or name not in b[part]:
                alone.append(prefix[part] + name)
            elif a[part][name] != b[part][name]:
                differ.append(prefix[part] + name)
            else:
                same += 1
    if differ:
        said = f"OTHER BITS than on {where} in {len(differ)} of {len(differ) + same} decks: {', '.join(differ)}"
        if "kit" in parts and a["kit files"] != b["kit files"] and all(n.startswith("kit/") for n in differ):
            said += "; but the files of the two kits are not the same"
    else:
        said = f"the same bits as on {where} in all {same} decks"
        said += "" if "kit" in parts or not (a["kit"] or b["kit"]) else ", those of the kit not compared"
    if alone:
        said += f"; only one of the two has {', '.join(alone)}"
    return not differ and not alone, said


EXPECTED_LINE = re.compile(rf"(digest|kit digest)\s+([0-9a-f]{{{DIGITS}}})(?:\s+of\s+(\d+)\s+decks)?")


def parse_expected(text):
    """The expected digests from expected.txt: {'digest': (hex, count_or_None), ...}."""
    found = {}
    for raw_line in text.splitlines():
        line = raw_line.split("#", 1)[0].strip()
        if not line:
            continue
        match = EXPECTED_LINE.fullmatch(line)
        if not match or match.group(1) in found:
            raise ValueError(f"cannot understand line {raw_line.strip()!r}")
        found[match.group(1)] = (match.group(2), int(match.group(3)) if match.group(3) else None)
    if "digest" not in found:
        raise ValueError("there is no 'digest' line")
    return found


def check_expected(actual, expected, where):
    """Compare {what: (digest, count)} against parse_expected().  Returns (ok, FAIL lines, summary note or None)."""
    lines = []
    for what, (got, count) in actual.items():
        got_text = f"{got} of {count} decks"
        if what not in expected:
            lines.append(f"FAIL no expected {what} in {where}")
            lines.append(f"FAIL if this is meant, put '{what} {got_text}' in {where}")
            continue
        want, want_count = expected[what]
        same_count = want_count is None or want_count == count
        if got != want or not same_count:
            want_text = f"{want} of {want_count} decks" if want_count is not None else want
            lines.append(f"FAIL {what} is {got_text}, expected {want_text} ({where})")
            lines.append(f"FAIL if this change is meant to alter the bits, put '{what} {got_text}' in {where}")
    if not lines:
        return True, [], None
    return False, lines, f"OTHER BITS than in {where} (update {where} if meant)"


# ----------------------------------------------------------------------------

def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter,
                                     usage="%(prog)s [options] PROGRAM LIBRARY\n       %(prog)s --compare LOG LOG")
    parser.add_argument("program", type=Path, help="the command 'sumac'")
    parser.add_argument("library", type=Path, help="the shared library sumac_capi")
    parser.add_argument("--kit", type=Path, metavar="FILE", help="sky130.lib.spice of the SkyWater 130 kit")
    parser.add_argument("--expected", type=Path, metavar="FILE", help="expected digests (such as tests/bits/expected.txt)")
    parser.add_argument("--against", type=Path, metavar="LOG", help="what this program printed on another machine")
    parser.add_argument("--compare", action="store_true", help="run nothing, compare two logs")
    parser.add_argument("--work", type=Path, metavar="DIR", help="where to keep the results (default: nowhere)")
    parser.add_argument("--jobs", type=int, default=3, metavar="N", help="runs at a time (default: %(default)s)")
    parser.add_argument("--in-library", type=Path, help=argparse.SUPPRESS)
    given = sys.argv[1:]
    if "--in-library" in given:
        # The process that by_library starts: a folder and the library.
        in_library(Path(given[2]), Path(given[1]))
        return 0
    args = parser.parse_args(given)
    if args.jobs < 1:
        parser.error("--jobs needs a positive number")

    def log_of(path):
        try:
            return path.read_text(errors="replace")
        except OSError as error:
            parser.error(f"cannot read {path}: {error.strerror}")

    if args.compare:
        same, said = compare(log_of(args.program), log_of(args.library))
        print(said)
        return 0 if same else 1
    other = log_of(args.against) if args.against else None
    expected = None
    if args.expected:
        try:
            expected = parse_expected(log_of(args.expected))
        except ValueError as error:
            parser.error(f"{args.expected}: {error}")
    for path in (args.program, args.library, args.kit):
        if path and not path.is_file():
            parser.error(f"there is no file {path}")

    lines = []

    def say(line):
        lines.append(line)
        print(line, flush=True)

    say(f"commit {commit()}")
    say(f"machine {machine()}")
    env = {name: value for name, value in os.environ.items() if name != "SUMAC_SKY130"}
    good, summary, actual = True, [], {}
    with tempfile.TemporaryDirectory() as nowhere:
        work = (args.work or Path(nowhere)).resolve()
        for folder, what, prefix in (("decks", "digest", ""), ("kit", "kit digest", "kit/")):
            if folder == "kit":
                if not args.kit:
                    continue
                env["SUMAC_SKY130"] = str(args.kit.resolve())
                say(f"kit files {kit_files(args.kit)}")
            decks = {path.stem: path for path in sorted((HERE / folder).glob("*.cir"))}
            digests, wrong = run_decks(args.program.resolve(), args.library.resolve(), decks, work / folder, env, args.jobs)
            for name, digest in digests.items():
                say(f"  {prefix + name:24} {digest}")
            for name, what_failed in wrong.items():
                say(f"FAIL {prefix}{name}: {what_failed}")
            good = good and not wrong and len(digests) == len(decks)
            if len(digests) == len(decks):
                kind_total = total(digests)
                actual[what] = (kind_total, len(decks))
                say(f"{what} {kind_total}")
                summary.append(f"{what} {kind_total} of {len(decks)} decks")
            else:
                summary.append(f"no {what}, {len(decks) - len(digests)} of {len(decks)} decks gave no result")
            if wrong:
                summary.append(f"{len(wrong)} FAILED")
    for path in (args.program, args.library):
        wrong, said = judge_symbols(path)
        for line in said:
            say(line)
        if wrong:
            good = False
            summary.append(f"{path.name} {wrong}")
    if expected is not None and actual:
        same, said_lines, note = check_expected(actual, expected, args.expected)
        for line in said_lines:
            say(line)
        if not same:
            good = False
            summary.append(note)
    if other is not None:
        same, said = compare("\n".join(lines), other)
        good = good and same
        summary.append(said)
    print("; ".join(summary))
    return 0 if good else 1


if __name__ == "__main__":
    sys.exit(main())
