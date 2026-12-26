#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Runs the testbenches of testbenches.json in ngspice and Sumac and compares.

    python3 -I tests/corpus/run.py [--kit sky130|gf180] --root ROOT --work DIR --sumac EXE [--old EXE] [ID...]

ROOT holds deps/ (the kits and the downloads) and install/ (ngspice).  Every
simulator run gets a fresh directory, a limit for its time and one for its
files, and a macOS sandbox that denies the network and writes outside that
directory and the temporary folders.
"""
import argparse
import json
import math
import re
import resource
import shutil
import subprocess
import sys
import time
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "referee")]
import clean      # noqa: E402
import measure    # noqa: E402
import rawfile    # noqa: E402

SPICEINIT = "set ngbehavior=hsa\nset ng_nomodcheck\nset num_threads=1\noption noinit\n"
# Where ROOT has the designs for a kit and its models, and what reads the netlists.
KITS = {"sky130": ("deps/sky130-designs", "deps/open_pdks-sky130A/sky130A", clean.Deck),
        "gf180": ("deps/gf180mcu/designs", "deps/gf180mcu/fd_pr/models/ngspice", clean.Gf180)}
LONGEST_FILE = 2_000_000_000         # bytes; a run that does not come to an end stops there


def prepare(args, bench):
    """(cards, analyses, nodes, sources, plotted nodes, notes) of a testbench."""
    designs, models, reader = KITS[bench.get("kit", "sky130")]
    design = args.root / designs / bench["design"]
    deck = reader(design, args.root / models, bench.get("includes"), bench.get("substitute"), args.work / "stdcells")
    if bench.get("models"):               # the design's own runner adds them to the netlist
        deck.models()
    for card in bench.get("add", []):
        deck.add(card, design / bench["path"])
    deck.read(design / bench["path"])
    analyses = bench.get("analyses") or list(dict.fromkeys(deck.analyses))
    if not analyses:
        raise clean.Refused("no analysis: " + "; ".join(deck.notes[:3]))
    # A deck that takes the corner files without the library lacks its switches.
    if (any(re.search(r"/corners/|/libs\.ref/sky130_fd_pr/", c) for c in deck.cards)
            and not any(c.startswith(".lib") for c in deck.cards)
            and not any("mc_mm_switch" in c for c in deck.cards)):
        deck.cards.insert(0, ".param mc_mm_switch=0 mc_pr_switch=0")
        deck.notes.append("added: .param mc_mm_switch=0 mc_pr_switch=0")
    nodes, sources = clean.top_level(deck.cards)
    return deck.cards, analyses, nodes, sources, clean.plotted(deck.outputs, nodes), deck.notes


def deck_text(cards, analysis, save, reltol):
    lines = ["corpus testbench"]
    for card in cards:
        if reltol and re.match(r"(?i)\.opt", card):
            card = re.sub(r"(?i)\breltol\s*=\s*\S+", "", card)
            if len(card.split()) == 1:
                continue
        lines.append(card)
    if reltol:
        lines.append(f".options reltol={reltol:g}")
    if not analysis.startswith("noise"):          # its vectors have other names
        lines.append(".save " + " ".join(save))
    lines += ["." + analysis, ".end"]
    return "\n".join(lines) + "\n"


def spiceinit(text):
    """ngspice's start-up file for a deck.  KLU is its faster solver for the
    large decks, but ngspice 47 refuses a noise analysis with it.  Without
    `enable_noisy_r` it has no noise of a resistor with an equation."""
    start = SPICEINIT + ("set skywaterpdk\n" if "sky130" in text else "")
    return start + ("set enable_noisy_r\n" if re.search(r"(?im)^\.noise\b", text) else "option klu\n")


def limit_files():
    resource.setrlimit(resource.RLIMIT_FSIZE, (LONGEST_FILE, LONGEST_FILE))


def simulate(command, rundir, text, limit):
    """Run one deck.  Returns (status, seconds, message)."""
    shutil.rmtree(rundir, ignore_errors=True)
    rundir.mkdir(parents=True)
    (rundir / "deck.cir").write_text(text)
    (rundir / ".spiceinit").write_text(spiceinit(text))
    profile = ('(version 1)(allow default)(deny network*)(deny file-write*)'
               f'(allow file-write* (subpath "{rundir.resolve()}") (literal "/dev/null")'
               # ngspice needs tmpfile()
               ' (subpath "/private/tmp") (subpath "/private/var/tmp") (subpath "/private/var/folders"))')
    start = time.perf_counter()
    with open(rundir / "log.txt", "wb") as log:
        try:
            code = subprocess.run(["/usr/bin/sandbox-exec", "-p", profile, *command], cwd=rundir,
                                  stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
                                  timeout=limit, preexec_fn=limit_files).returncode
        except subprocess.TimeoutExpired:
            return "timeout", limit, f"no result after {limit} s"
    seconds = time.perf_counter() - start
    said = (rundir / "log.txt").read_text(errors="replace")
    reasons = [l.strip() for l in said.splitlines()
               if re.search(r"(?i)too small|abort|error|singular|panicked|unknown|not supported|cannot|can't", l)]
    message = " | ".join(reasons[:4])[:600]
    gave_up = re.search(r"(?i)timestep too small|simulation\(s\) aborted|doAnalyses: .*(singular|iteration)", said)
    if code or gave_up or not (rundir / "out.raw").exists():
        return f"failed (exit {code})", seconds, message or said[-600:]
    return "ok", seconds, message


def stored(rundir, text, limit, program=None):
    """[status, seconds, message] of the finished run in a folder, if it ran
    this very deck with these settings of ngspice, neither the simulator's
    executable nor a file the deck includes was written since, and it was not
    cut off at a shorter time limit.  Else None."""
    try:
        if (rundir / "deck.cir").read_text() != text or (rundir / ".spiceinit").read_text() != spiceinit(text):
            return None
        kept = json.loads((rundir / "status.json").read_text())
        made = (rundir / "status.json").stat().st_mtime
        used = re.findall(r'(?im)^\.(?:include|lib) "([^"]+)"', text) + ([program] if program else [])
        if any(Path(name).stat().st_mtime > made for name in used):
            return None
    except (OSError, ValueError):         # no finished run there, or a file is gone
        return None
    return None if kept[0] == "timeout" and kept[1] < limit else kept


def substituted(rundir):
    """How many operating points ngspice replaced by the end of a short
    transient ("Transient op"), in which the sources have their time-zero
    values.  Such a point is not a solution of an .op, .dc or .ac card, and a
    transient that begins there may take another way."""
    try:
        return (rundir / "log.txt").read_text(errors="replace").count("Transient op started")
    except OSError:
        return 0


def reference(kind, runs, waves):
    """The run of ngspice that the others are compared with: the one at the
    tight tolerance, unless its transient began at a point that is no operating
    point and that of the default run did not."""
    astray = {tag: kind == "tran" and runs[tag].get("substituted", 0) > 0 for tag in ("ng5", "ng") if tag in waves}
    return min(astray, key=astray.get, default=None)


def load(rundir, analysis):
    """(axis, data) of a finished run, checked for completeness."""
    plot = rawfile.read(rundir / "out.raw")[0]
    axis, data = list(plot.axis), {k: list(v) for k, v in plot.data.items()}
    f = analysis.split()
    if f[0] == "tran" and (not axis or axis[-1] < number(f[2]) * (1 - 1e-6)):
        raise ValueError(f"transient stops at {axis[-1] if axis else 0:g} s of {number(f[2]):g} s")
    for name, column in data.items():
        if any(not (abs(v) < float("inf")) for v in column):
            raise ValueError(f"'{name}' contains NaN or infinity")
    return axis, data


def number(text):
    m = re.fullmatch(r"([-+]?[\d.]+(?:e[-+]?\d+)?)(meg|[tgkmunpf])?[a-z]*", text.lower())
    scale = {None: 1, "t": 1e12, "g": 1e9, "meg": 1e6, "k": 1e3, "m": 1e-3, "u": 1e-6,
             "n": 1e-9, "p": 1e-12, "f": 1e-15}
    return float(m.group(1)) * scale[m.group(2)]


def settled(wave, start):
    """Without the samples before `start`.  With `uic` the sources charge the
    uncharged capacitors in an impulse whose sampled height is set by the first
    time step, which differs between simulators."""
    axis, data = wave
    k = next((i for i, t in enumerate(axis) if t >= start), 0)
    return axis[k:], {name: column[k:] for name, column in data.items()}


def compare(kind, run, ref, names):
    """{signal: (vertical error, curve distance)} of run against ref.  For .tran
    and .dc both are a fraction of the reference's swing, and the curve distance
    also forgives a time shift of the same fraction of the run.  For .ac and
    .noise they are the largest relative difference at any frequency."""
    (x, data), (rx, rdata) = run, ref
    out = {}
    largest = {}                          # of the voltages and of the currents of a sweep
    for name in names:
        if name in rdata:
            largest[is_current(name)] = max(largest.get(is_current(name), 0.0), max(abs(v) for v in rdata[name]))
    for name in names:
        if name not in rdata:
            continue
        if name not in data:
            out[name] = (math.inf, math.inf)
            continue
        y, ry = data[name], rdata[name]
        current = is_current(name)
        floor = 1e-30 if kind == "noise" else 1e-6 if current else 1e-2
        if kind in ("ac", "noise", "op"):
            if len(y) != len(ry):
                out[name] = (math.inf, math.inf)
                continue
            if kind == "op":
                scale = [max(abs(ry[0]), floor)]
            else:
                # Every frequency against the reference's size there, so that a stop band
                # or a noise floor counts at its own size.  What is below a millionth of
                # the signal's peak, or a billionth of the largest signal, is rounding.
                least = max(1e-6 * max(abs(v) for v in ry), 1e-9 * largest[current], 1e-300)
                scale = [max(abs(v), least) for v in ry]
            worst = max(abs(a - b) / s for a, b, s in zip(y, ry, scale))
            out[name] = (worst, worst)
            continue
        swing = max(max(ry) - min(ry), 0.01 * max(abs(v) for v in ry), floor)
        if kind == "dc":
            if len(y) != len(ry):
                out[name] = (math.inf, math.inf)
                continue
            worst = max(abs(a - b) for a, b in zip(y, ry)) / swing
            out[name] = (worst, worst)
            continue
        vertical = measure.deviation(x, y, rx, ry)[0] / swing
        span = rx[-1] - rx[0]
        keep = measure.thin(rx, ry, 1e-4 * swing)
        tx, ty = [rx[k] for k in keep], [ry[k] for k in keep]
        far = measure.farthest(x, y, tx, ty, span, swing, smooth=True)
        far = max(far, measure.farthest(tx, ty, x, y, span, swing, smooth=True))
        out[name] = (vertical, far)
    return out


def is_current(name):
    return name.startswith("i(") or name.endswith("#branch")


def worst(errors, which, among=None):
    items = [(v[which], k) for k, v in errors.items() if among is None or k in among]
    value, name = max(items, default=(None, None))
    return {"value": value, "signal": name}


def one(args, bench):
    results = []
    try:
        cards, analyses, nodes, sources, shown, notes = prepare(args, bench)
    except (clean.Refused, OSError) as e:
        return [{"id": bench["id"], "class": "harness refuses", "message": str(e)}]
    save = [f"v({n})" for n in nodes[:150]] + [f"i({s})" for s in sources[:30]]
    held = clean.held(cards)
    free = sum(n not in held for n in nodes[:150])
    sims = {"ng": [str(args.root / "install/ngspice/bin/ngspice"), "-b", "-r", "out.raw", "deck.cir"]}
    for tag, exe in (("fu", args.sumac), ("old", args.old)):
        if exe:
            sims[tag] = [str(exe), "run", "deck.cir", "--raw", "out.raw", "--stats", "stats.json", "--threads", "1"]
    for k, analysis in enumerate(analyses):
        name = f"{bench['id']}#{k}"
        kind = analysis.split()[0]
        r = {"id": name, "analysis": analysis, "nodes": len(nodes), "free": free, "plotted": shown,
             "cards": len(cards), "notes": notes[:6], "runs": {}}
        waves = {}
        for reltol, label in ((None, ""), (1e-5, "5")):
            text = deck_text(cards, analysis, save, reltol)
            for tag, command in sims.items():
                if tag == "old" and reltol:
                    continue
                if tag != "ng" and r["runs"]["ng"]["status"] != "ok" and r["runs"].get("ng5", {}).get("status") != "ok":
                    if reltol:
                        continue
                rundir = args.work / "runs" / name.replace("#", "_") / (tag + label)
                kept = stored(rundir, text, args.limit, command[0]) if args.reuse else None
                if kept:
                    status, seconds, message = kept
                else:
                    status, seconds, message = simulate(command, rundir, text, args.limit)
                    (rundir / "status.json").write_text(json.dumps([status, seconds, message]))
                if status == "ok":
                    try:
                        waves[tag + label] = load(rundir, analysis)
                    except (ValueError, KeyError, OSError) as e:
                        status, message = "bad output", str(e)
                r["runs"][tag + label] = {"status": status, "seconds": round(seconds, 2),
                                          "message": message}
                if tag == "ng" and status == "ok" and substituted(rundir):
                    r["runs"][tag + label]["substituted"] = substituted(rundir)
        if analysis.startswith("tran") and analysis.split()[-1] == "uic":
            waves = {tag: settled(w, number(analysis.split()[2]) * 1e-3) for tag, w in waves.items()}
        if "fu" in waves and "fu5" in waves:         # how far a tighter tolerance moves Sumac's result
            errors = compare(kind, waves["fu"], waves["fu5"], list(waves["fu5"][1]))
            r["runs"]["fu"]["itself"] = worst(errors, 1, {n for n in errors if not is_current(n)})
        ref = waves.get(reference(kind, r["runs"], waves))
        if ref:
            signals = [n for n in ref[1]]
            for tag, wave in waves.items():
                if wave is ref:
                    continue
                against = ref if tag != "old" else waves.get("ng", ref)
                errors = compare(kind, wave, against, signals)
                volts = {n for n in errors if not is_current(n)}
                r["runs"][tag]["error"] = {
                    "far": worst(errors, 1, volts), "vertical": worst(errors, 0, volts),
                    "far_current": worst(errors, 1, set(errors) - volts),
                    "far_plotted": worst(errors, 1, set(shown)), "vertical_plotted": worst(errors, 0, set(shown))}
        r["class"] = classify(r)
        results.append(r)
        print(summary(r), flush=True)
    return results


def classify(r):
    runs = r["runs"]
    ng = [runs.get(k, {}).get("status") for k in ("ng", "ng5")]
    if "ok" not in ng:
        return "ngspice fails"
    bad = []
    for tag in ("fu", "fu5"):
        run = runs.get(tag)
        if not run or run["status"] == "ok":
            continue
        m = run["message"].lower()
        if "operating point" in m or "converge" in m and "tran" not in m:
            bad.append("no operating point")
        elif run["status"] == "timeout":
            bad.append("timeout")
        elif re.search(r"too small|time ?step|transient", m):
            bad.append("stops in transient")
        else:
            bad.append("refuses or fails")
    if bad:
        return bad[0]
    errors = [decisive(r, runs[t]) for t in ("fu5", "fu") if "error" in runs.get(t, {})]
    # The tight pair decides; the default run is reported beside it.
    if not errors or errors[0] is None:
        return "no comparison"
    if errors[0] <= 0.01:
        return "agrees"
    own = decisive(r, runs["ng"]) if "error" in runs.get("ng", {}) else None
    return "differs, ngspice with itself too" if own is not None and own > 0.01 else "differs"


def decisive(r, run):
    """The error of a run that decides its row: the worst node voltage, and
    where voltage sources hold every node that was compared, the worst source
    current as well.  None if nothing that a simulator computes was compared."""
    volts, amps = (run["error"][key]["value"] for key in ("far", "far_current"))
    if r.get("free", 1):                  # rows of an older results.json have no count
        return volts
    return None if amps is None else max(amps, volts or 0.0)


def summary(r):
    parts = [f"{r['id']:<28} {r['analysis'].split()[0]:<5} {r['class']:<20}"]
    for tag, run in r["runs"].items():
        e = run.get("error", {}).get("far", {}).get("value")
        c = run.get("error", {}).get("far_current", {}).get("value")
        parts.append(f"{tag}:{'ok' if run['status'] == 'ok' else run['status']} {run['seconds']}s"
                     + (f" v={e:.2g}" if e is not None else "")
                     + (f" i={c:.2g}" if c is not None else ""))
    return " ".join(parts)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--kit", choices=KITS, default="sky130")
    p.add_argument("--root", type=Path, required=True)
    p.add_argument("--work", type=Path, required=True)
    p.add_argument("--sumac", type=Path, required=True)
    p.add_argument("--old", type=Path)
    p.add_argument("--benches", type=Path, default=HERE / "testbenches.json")
    p.add_argument("--jobs", type=int, default=3)
    p.add_argument("--limit", type=float, default=300)
    p.add_argument("--clean-only", action="store_true")
    p.add_argument("--reuse", action="store_true",
                   help="compare the runs already in WORK again; run only what is new, was cut off earlier, "
                        "or whose deck, included files or simulator have changed since")
    p.add_argument("ids", nargs="*")
    args = p.parse_args()
    args.root, args.work = args.root.resolve(), args.work.resolve()
    benches = [b for b in json.loads(args.benches.read_text())
               if b.get("kit", "sky130") == args.kit and (not args.ids or b["id"] in args.ids)]
    if args.clean_only:
        for b in benches:
            try:
                cards, analyses, nodes, *_ = prepare(args, b)
                print(f"{b['id']}: {len(cards)} cards, {len(nodes)} nodes, {analyses}")
            except (clean.Refused, OSError) as e:
                print(f"{b['id']}: REFUSED {e}")
        return
    args.work.mkdir(parents=True, exist_ok=True)
    # Processes, not threads: comparing two long waveforms takes as long as running them.
    with ProcessPoolExecutor(args.jobs) as pool:
        results = [r for rs in pool.map(one, [args] * len(benches), benches) for r in rs]
    name = "results.json" if not args.ids else f"results-{args.ids[0]}.json"
    (args.work / name).write_text(json.dumps(results, indent=1, default=str) + "\n")


if __name__ == "__main__":
    main()
