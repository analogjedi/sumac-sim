#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Fifty power converters, rectifiers and charge pumps as designers draw them.

    python3 tests/power/power.py [--quick] [--preset PRESET] [--expected FILE] [--reltol 1e-3,1e-4] [-j N] [--only TEXT] PROGRAM

PROGRAM is a sumac command, or an ngspice (known by its name).  Every deck of
tests/power/decks runs at each tolerance.  What is judged are means over the last
whole periods, taken along the straight lines between the rows: the output, the
current of the supply, a crest where the crest is what matters.  A line per run says

  right    every mean is as near to the reference as the tolerance promises, and
           every coil that shares no flux keeps the law of its flux
  WRONG    one is not, and the run said nothing
  stop     the program ended by itself with an error; the message follows
  crawls   no end within the limit

and has the time by the clock, with all that is read before the analysis, and in brackets the
seconds of the analysis by itself, as the program tells them.  Only those compare two programs:
a kit takes one of them longer to read than the whole analysis.

The references come from no run of this engine.  references.txt has them from
ngspice at two tolerances with short longest steps, with the distance between the
two.  circuits.py has beside most of them the value that the textbook's equation
gives with the losses of the parts, or a balance.  A circuit that needs the SkyWater kit
is left out with a word if the kit is not there.

The exit status is 0 if nothing is worse than expected.txt says.  --quick runs every
circuit at 1e-3 only, half a minute of one core; tools/check does that.
"""
import argparse
import concurrent.futures
import json
import math
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "referee"))
sys.path.insert(0, HERE)
import rawfile  # noqa: E402
from circuits import CIRCUITS  # noqa: E402

# A mean may be off by this many reltol.  A tolerance is promised for a step; the
# regulated and the resonant circuits here add up some of them in a period.
SPREAD = 10.0
# The lines between the rows hold the charge of a source, but a voltage may bend between two of
# them.  So the integral of a coil's voltage may be off by this part besides.
BEND = 0.003


def kit():
    path = os.environ.get("SUMAC_SKY130")
    root = os.environ.get("SUMAC_REFEREE_ROOT")
    if not path and root:
        path = os.path.join(root, "deps/open_pdks-sky130A/sky130A/libs.tech/ngspice/sky130.lib.spice")
    return path if path and os.path.exists(path) else None


def lines(path):
    with open(path) as f:
        return f.read().splitlines()


def number(text):
    m = re.match(r"([-+0-9.eE]+?)(meg|[fpnumkg]?)[a-z]*$", text.lower())
    scale = {"": 1, "f": 1e-15, "p": 1e-12, "n": 1e-9, "u": 1e-6, "m": 1e-3, "k": 1e3, "meg": 1e6, "g": 1e9}
    return float(m.group(1)) * scale[m.group(2)]


def coils(text):
    """Coils that share no flux: name, both nodes, inductance."""
    cards = [line.lower().split() for line in text.splitlines()[1:] if line[:1].isalpha()]
    shared = {name for c in cards if c[0][0] == "k" for name in c[1:3]}
    return [(c[0], c[1], c[2], number(c[3])) for c in cards if c[0][0] == "l" and c[0] not in shared]


def terms(expression):
    """'out-sg' and 'i(vin)' as [(sign, signal)]."""
    if expression.startswith("i("):
        return [(1.0, expression)]
    return [(1.0 if k == 0 else -1.0, n) for k, n in enumerate(expression.split("-"))]


def deck_for(name, text, program, reltol, longest, extra=""):
    """The deck with its .save line, and for ngspice its options."""
    c = CIRCUITS[name]
    ng = is_ngspice(program)
    nodes, currents = set(), set()
    for _, expression, *_ in c["measure"]:
        for _, s in terms(expression):
            (currents if s.startswith("i(") else nodes).add(s)
    for coil, a, b, _ in coils(text):
        nodes.update(n for n in (a, b) if n != "0")
        currents.add(f"i({coil})")
    save = [f"v({n})" for n in sorted(nodes)]
    for i in sorted(currents):
        save.append(f"{i[2:-1]}#branch" if ng else i)
    lines = text.replace("@SKY130@", kit() or "").rstrip().splitlines()
    out = []
    for line in lines:
        if line.lower().startswith(".tran") and longest:
            f = [x for x in line.split() if x.lower() != "uic"]
            uic = " uic" if "uic" in line.lower() else ""
            line = f"{f[0]} {f[1]} {f[2]} 0 {longest:g}{uic}"
        if line.lower() == ".end":
            out.append(".save " + " ".join(save))
            if ng:
                out.append(f".options reltol={reltol:g} {extra}")
        out.append(line)
    return "\n".join(out) + "\n"


def is_ngspice(program):
    return "ngspice" in os.path.basename(program)


def run(program, name, reltol, work, limit, longest=0.0, source=None, extra="", preset=None):
    """(state, message, seconds, seconds of the analysis, steps, plot)"""
    text = "\n".join(lines(source or os.path.join(HERE, "decks", name + ".cir")))
    folder = tempfile.mkdtemp(prefix=f"{name}-{reltol:g}-", dir=work)
    try:
        with open(os.path.join(folder, "deck.cir"), "w") as f:
            f.write(deck_for(name, text, program, reltol, longest, extra))
        if is_ngspice(program):
            command = [program, "-b", "deck.cir", "-r", "out.raw"]
        else:
            command = [program, "run", "deck.cir", "--raw", "out.raw", "--reltol", f"{reltol:g}",
                       "--threads", "1", "--quiet", "--stats", "stats"]
            if preset:
                command += ["--preset", preset]
        start = time.monotonic()
        # A file size limit stands behind the time limit: a run that crawls writes much.
        guarded = ["/bin/sh", "-c", 'ulimit -f 4000000; exec "$@"', "sh"] + command
        with open(os.path.join(folder, "log"), "w") as log:
            p = subprocess.Popen(guarded, cwd=folder, stdin=subprocess.DEVNULL, stdout=log, stderr=log)
            try:
                code = p.wait(limit)
            except subprocess.TimeoutExpired:
                p.kill()
                p.wait()
                return "crawls", f"no end after {limit:g} s", limit, None, 0, None
        seconds = time.monotonic() - start
        with open(os.path.join(folder, "log"), errors="replace") as log:
            said = log.read()
        raw = os.path.join(folder, "out.raw")
        stop = float_stop(text)
        plot = None
        if os.path.exists(raw) and os.path.getsize(raw):
            try:
                plot = rawfile.read(raw)[-1]
            except (ValueError, KeyError, IndexError):
                plot = None
        reached = plot is not None and len(plot.axis) and plot.axis[-1] >= stop * (1 - 1e-6)
        if code or not reached:
            spoken = [s.strip() for s in said.splitlines() if s.strip()]
            words = [s for s in spoken if re.search("error|too small|too many|rest at|converge", s, re.I)]
            message = (words or spoken or [f"exit code {code}"])[0 if not is_ngspice(program) else -1]
            return "stop", message[:200], seconds, None, 0, None
        steps = len(plot.axis)
        if is_ngspice(program):
            m = re.search(r"Total analysis time \(seconds\) = ([0-9.eE+-]+)", said)
            analysis = float(m.group(1)) if m else None
        else:
            with open(os.path.join(folder, "stats")) as f:
                tran = [x for x in json.load(f)["analyses"] if x["type"] == "tran"][-1]
            steps, analysis = tran["accepted"], tran["seconds"]
        return "ran", "", seconds, analysis, steps, plot
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def float_stop(text):
    return number(re.search(r"^\.tran\s+\S+\s+(\S+)", text, re.M | re.I).group(1))


def column(plot, expression):
    total = None
    for sign, s in terms(expression):
        d = plot.data[s]
        total = [sign * x for x in d] if total is None else [a + sign * x for a, x in zip(total, d)]
    return total


def integral(axis, values, since, kind="mean"):
    """Along the straight lines from `since` to the end: the mean, the mean size, or the crests."""
    area = size = 0.0
    low, high = math.inf, -math.inf
    for k in range(1, len(axis)):
        t0, t1, v0, v1 = axis[k - 1], axis[k], values[k - 1], values[k]
        if t1 <= since or t1 <= t0:
            continue
        if t0 < since:
            v0 += (v1 - v0) * (since - t0) / (t1 - t0)
            t0 = since
        area += (t1 - t0) * (v0 + v1) / 2
        size += (t1 - t0) * (abs(v0) + abs(v1)) / 2
        low, high = min(low, v0, v1), max(high, v0, v1)
    span = axis[-1] - since
    return {"mean": area / span, "size": size / span, "max": high, "min": low, "swing": high - low}[kind]


def at(axis, values, t):
    for k in range(1, len(axis)):
        if axis[k] >= t:
            w = (t - axis[k - 1]) / (axis[k] - axis[k - 1]) if axis[k] > axis[k - 1] else 1.0
            return values[k - 1] + w * (values[k] - values[k - 1])
    return values[-1]


def measures(name, plot):
    since = plot.axis[-1] - CIRCUITS[name]["window"]
    return [integral(plot.axis, column(plot, e), since, kind) for kind, e, *_ in CIRCUITS[name]["measure"]]


def flux_errors(name, plot, text):
    """Of every coil without a partner: what the voltage over the window and the change of its current differ by, as
    a part of the voltage's size over the window."""
    since = plot.axis[-1] - CIRCUITS[name]["window"]
    out = []
    zero = [0.0] * len(plot.axis)
    for coil, a, b, henry in coils(text):
        va = plot.data.get(a, zero)
        vb = plot.data.get(b, zero)
        v = [x - y for x, y in zip(va, vb)]
        i = plot.data[f"i({coil})"]
        span = plot.axis[-1] - since
        rise = henry * (i[-1] - at(plot.axis, i, since)) / span
        # A choke that rests in a direct current has no voltage to speak of; its current is the measure then.
        size = max(integral(plot.axis, v, since, "size"), henry * integral(plot.axis, i, since, "size") / span)
        out.append((coil, (integral(plot.axis, v, since) - rise) / size if size else 0.0))
    return out


def references():
    table = {}
    path = os.path.join(HERE, "references.txt")
    if os.path.exists(path):
        for line in lines(path):
            if line.strip() and not line.startswith("#"):
                name, k, value, apart = line.split()[:4]
                table[name, int(k)] = float(value), float(apart)
    return table


def judge(name, reltol, plot, table, allow_flux=True):
    """(verdict, text): every measure in units of what it may be off."""
    worst, text = 0.0, []
    for k, (value, m) in enumerate(zip(measures(name, plot), CIRCUITS[name]["measure"])):
        true, apart = table[name, k]
        scale = max(abs(true), m[2] if len(m) > 2 else 0.0)
        allowed = (SPREAD * reltol + CIRCUITS[name].get("free", 0.0)) * scale + 2 * apart
        off = abs(value - true) / allowed
        worst = max(worst, off if math.isfinite(off) else math.inf)
        text.append(f"{m[0]} {m[1]} = {value:.6g} ({(value - true) / scale * 100:+.3f} %)")
    if allow_flux:
        deck = "\n".join(lines(os.path.join(HERE, "decks", name + ".cir")))
        for coil, error in flux_errors(name, plot, deck):
            if abs(error) > SPREAD * reltol + BEND:
                worst = max(worst, abs(error) / (SPREAD * reltol + BEND))
                text.append(f"flux of {coil} {error * 100:+.3f} %")
    return ("right" if worst <= 1 else "WRONG"), ", ".join(text)


def expected(path=None):
    table = {}
    path = path or os.path.join(HERE, "expected.txt")
    if os.path.exists(path):
        for line in lines(path):
            if line.strip() and not line.startswith("#"):
                name, reltol, state = line.split()[:3]
                table[name, float(reltol)] = state
    return table


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("program")
    p.add_argument("--quick", action="store_true")
    p.add_argument("--preset", help="preset passed to Sumac runs")
    p.add_argument("--expected", help="expected outcomes file (default: expected-fast.txt with --preset fast, else expected.txt)")
    p.add_argument("--reltol", default="1e-3,1e-4")
    p.add_argument("-j", type=int, default=4)
    p.add_argument("--only", default="")
    p.add_argument("--limit", type=float, default=60.0, help="seconds for one run")
    p.add_argument("--work", help="folder for the runs, made if it is not there; a temporary one otherwise")
    a = p.parse_args()
    program = os.path.abspath(a.program)
    default_expected = "expected-fast.txt" if (a.preset or "").lower() == "fast" else "expected.txt"
    table, wanted = references(), expected(a.expected or os.path.join(HERE, default_expected))
    reltols = [1e-3] if a.quick else [float(x) for x in a.reltol.split(",")]
    names = [n for n in CIRCUITS if a.only in n ]
    if not kit():
        left = [n for n in names if CIRCUITS[n].get("kit")]
        names = [n for n in names if n not in left]
        if left:
            print("left out, no SkyWater kit:", ", ".join(left))
    worse, counts = 0, {}
    if a.work:
        os.makedirs(a.work, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=a.work) as work, concurrent.futures.ThreadPoolExecutor(a.j) as pool:

        def one(job):
            name, reltol = job
            state, text, seconds, analysis, steps, plot = run(program, name, reltol, work, a.limit, preset=a.preset)
            if state == "ran":
                state, text = judge(name, reltol, plot, table)
            return name, reltol, state, text, seconds, analysis, steps

        for name, reltol, state, text, seconds, analysis, steps in pool.map(one, [(n, r) for n in names for r in reltols]):
            counts[state] = counts.get(state, 0) + 1
            before = wanted.get((name, reltol), "right")
            mark = ""
            if state != before and not is_ngspice(program):
                worse += state != "right"
                mark = f"  better, was {before}" if state == "right" else f"  WORSE, was {before}"
            # tools/check looks for what begins with one of these words.
            word = "FAIL " if "WORSE" in mark else ""
            alone = f"({analysis:.3f} s)" if analysis is not None else ""
            print(f"{word}{name:26} {reltol:<7g} {state:7} {steps:9d} steps {seconds:6.1f} s {alone:>12}  {text}{mark}", flush=True)
    said = ", ".join(f"{counts[k]} {k}" for k in ("right", "WRONG", "stop", "crawls") if k in counts)
    print(f"{sum(counts.values())} runs: {said}; {worse} worse than expected")
    return 1 if worse else 0


if __name__ == "__main__":
    sys.exit(main())
