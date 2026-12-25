#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Judges Sumac against ngspice and Xyce on SKY130 circuits.

  referee.py list
  referee.py reference CASE...          regenerate reference data (ngspice)
  referee.py confirm CASE...            check stored references by other means
  referee.py check [CASE...]            Sumac against the stored references only
  referee.py run CASE... --sim S        accuracy and timing, saved for the report
  referee.py report                     write BASELINE.md from the saved runs

Errors are fractions (0.01 is one percent).  The error of a run is the largest of
  wave X    rms deviation of waveform X at the run's own time points, divided by
            the reference's swing: late edges, wrong levels;
  shape X   the farthest that X strays from the reference, or the reference
            from X, where one swing and one period both count as 1: spikes, and
            events the run stepped over;
  the relative deviation of each derived quantity (delay, frequency, phase
            margin ...).
Oscillators are compared over one cycle, lined up at a rising edge; their
frequency and start-up are derived quantities.

A case passes `check` when Sumac at the default reltol of 1e-3 errs no more
than twice what the better of ngspice and Xyce does at its defaults, or than a
floor (0.001 for operating point, DC and AC, 0.005 for transient) where they
are better still, and never more than 0.05.
"""
import argparse
import gzip
import json
import math
import os
import platform
import statistics
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from dataclasses import replace
from datetime import datetime
from pathlib import Path

import cases
import measure as m
import simulators as sim

HERE = Path(__file__).resolve().parent
REFERENCE = HERE / "reference"
RESULTS = sim.WORK / "results"

# Successive reference levels: (reltol, divisor of the case's ref_step).
LEVELS = [(1e-4, 1), (1e-5, 2), (1e-6, 4), (1e-7, 8)]
# A reference has converged when tightening it once more moves nothing by more.
CONVERGED = 1e-3
THIN = 1e-4              # stored waveforms: largest thinning error, of the swing
AC_LIMIT_HZ = 100e6      # compare AC responses up to here
PASS_FLOOR = {"op": 1e-3, "dc": 1e-3, "ac": 1e-3, "tran": 5e-3}
PASS_CEILING = 0.05


def pass_limit(ref):
    best = min(y["error"] for y in ref["yardstick"].values())
    return min(max(2 * best, PASS_FLOOR[ref["kind"]]), PASS_CEILING)


def kind_of(case):
    return sim.analysis_line(case).split()[0][1:].lower()


# --------------------------------------------------------------- comparing

CUBIC, STRAIGHT = m.Reading(cubic=True), m.Reading(cubic=False)


def derived(case, result, reading=CUBIC):
    """The case's quantities, or the reason they could not be measured."""
    if not case.measures:
        return {}, None
    try:
        return case.measures(reading, result.axis, result.data), None
    except ValueError as e:
        return {}, str(e)


def seen(probe, result):
    """The part of a waveform that is compared."""
    x, y = result.axis, result.data[probe.name]
    return getattr(CUBIC, probe.view[0])(x, y, *probe.view[1:]) if probe.view else (x, y)


def as_reference(case, result):
    """Reduce a run to what is stored and compared against."""
    kind = kind_of(case)
    measures, problem = derived(case, result)
    if problem:
        raise sim.SimError(f"{case.name}: the reference run cannot be measured: {problem}")
    probes = {}
    for p in case.probes:
        x, y = seen(p, result)
        if kind == "ac":
            probes[p.name] = {"x": list(x), "re": [v.real for v in y], "im": [v.imag for v in y],
                              "scale": None}
            continue
        # A single point has no swing: its own size is the scale.
        swing = abs(y[0]) if kind == "op" else max(y) - min(y)
        scale = p.scale or max(swing, p.floor)
        if kind == "tran":
            keep = m.thin(x, y, THIN * scale)
            x, y = [x[i] for i in keep], [y[i] for i in keep]
        probes[p.name] = {"x": [float(f"{v:.10g}") for v in x], "y": [float(f"{v:.10g}") for v in y],
                          "scale": scale}
    return {"kind": kind, "probes": probes,
            "measures": {k: [v, s] for k, (v, s) in measures.items()}}


def compare(case, result, ref):
    """Errors of a run against reference data."""
    items = {}
    for p in case.probes:
        r = ref["probes"][p.name]
        if ref["kind"] == "tran":
            try:
                x, y = seen(p, result)
            except ValueError:
                items[f"wave {p.name}"] = 1.0
                continue
            items[f"wave {p.name}"] = m.deviation(x, y, r["x"], r["y"])[1] / r["scale"]
            items[f"shape {p.name}"] = max(
                m.farthest(x, y, r["x"], r["y"], case.period, r["scale"]),
                m.farthest(r["x"], r["y"], x, y, case.period, r["scale"], smooth=True))
            continue
        # The same points in every run: the largest deviation of any of them.
        x, y = result.axis, result.data[p.name]
        if len(x) != len(r["x"]) or any(abs(a - b) > 1e-6 * abs(b) for a, b in zip(x, r["x"])):
            raise sim.SimError(f"{case.name}: the points of the sweep differ from the reference")
        if ref["kind"] == "ac":
            pairs = [(v, complex(a, b)) for f, v, a, b in zip(x, y, r["re"], r["im"]) if f <= AC_LIMIT_HZ]
            items[f"wave {p.name}"] = max(abs(v - w) / abs(w) for v, w in pairs)
        else:
            items[f"wave {p.name}"] = max(abs(a - b) for a, b in zip(y, r["y"])) / r["scale"]
    measures, problem = derived(case, result)
    straight, _ = derived(case, result, STRAIGHT)
    for name, (value, scale) in ref["measures"].items():
        read = [q[name][0] for q in (measures, straight) if name in q]
        if not read:
            items[name] = 1.0
        elif scale == "exact":
            items[name] = 0.0 if measures.get(name, (None,))[0] == value else 1.0
        else:
            items[name] = min(abs(v - value) for v in read) / (scale or abs(value) or 1.0)
    worst = max(items, key=items.get)
    return {"error": items[worst], "worst": worst, "items": items,
            "measures": {k: v[0] for k, v in measures.items()}, "problem": problem}


def ref_path(case, lib):
    return REFERENCE / f"{case.name}.{lib}.json.gz"


def load_reference(case, lib):
    path = ref_path(case, lib)
    if not path.exists():
        raise sim.SimError(f"no reference {path.name}; run: referee.py reference {case.name}")
    with gzip.open(path, "rt") as f:
        ref = json.load(f)
    if ref.get("circuit") != sim.fingerprint(case, lib):
        raise sim.SimError(f"{path.name} belongs to an older netlist, model repair or set of measurements; "
                           f"run: referee.py reference {case.name}")
    return ref


def save_json(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    text = json.dumps(data, separators=(",", ":"))
    if path.suffix == ".gz":
        # No file name or time in the header: unchanged data, unchanged bytes.
        path.write_bytes(gzip.compress(text.encode(), 9, mtime=0))
    else:
        path.write_text(json.dumps(data, indent=1))


# -------------------------------------------------------------- references

def ref_settings(case, lib, level):
    reltol, divisor = LEVELS[level]
    step = case.ref_step / divisor if case.ref_step else None
    return sim.Settings("ngspice", lib, reltol, step, tight=True)


def converge(case, lib):
    """Tighten ngspice until the answer stops changing."""
    history, previous = [], None
    for level in range(len(LEVELS)):
        s = ref_settings(case, lib, level)
        result = sim.run(case, s, sim.WORK / case.name / f"ref-{lib}-{level}", timeout=3600)
        current = as_reference(case, result)
        if previous:
            change = compare(case, result, previous)
            history.append({"reltol": s.reltol, "max_step": s.max_step, "change": change["error"],
                            "worst": change["worst"], "points": result.stats["points"]})
            if change["error"] <= CONVERGED:
                return current, history, True
        previous = current
    return current, history, False


def make_reference(name):
    case = cases.get(name)
    lines = []
    for lib in sim.LIBS:
        ref, history, ok = converge(case, lib)
        last = history[-1]
        ref["circuit"] = sim.fingerprint(case, lib)
        ref["convergence"] = {"converged": ok, "levels": history, "ngspice_build": sim.Settings("ngspice").build}
        lines.append(f"{name} {lib}: converged={ok} last change {last['change']:.2e} ({last['worst']})")
        # What the established simulators achieve with their defaults.  Xyce
        # reads the combined library only; the circuits are the same, so its
        # error there also serves as a yardstick for the other library.
        ref["yardstick"] = {"ngspice": _yardstick(case, ref, "ngspice", lib)}
        if lib == "comb":
            ref["yardstick"]["xyce"] = xyce = _yardstick(case, ref, "xyce", lib)
            other = load_reference(case, "ng")
            other["yardstick"]["xyce"] = xyce
            save_json(ref_path(case, "ng"), other)
        ref["confirm"] = []
        save_json(ref_path(case, lib), ref)
        lines += [f"{name} {lib}: {who} at default settings errs {y['error']:.2e} ({y['worst']})"
                  for who, y in ref["yardstick"].items()]
    return "\n".join(lines)


def _yardstick(case, ref, who, lib):
    result = sim.run(case, sim.Settings(who, lib), sim.WORK / case.name / f"yard-{who}-{lib}", timeout=3600)
    c = compare(case, result, ref)
    return {"error": c["error"], "worst": c["worst"]}


def confirm(name):
    """Try to move the combined library's reference: tighten its tolerance and
    its step one at a time, integrate by another rule, use another simulator."""
    case = cases.get(name)
    ref = load_reference(case, "comb")
    level = len(ref["convergence"]["levels"])
    s = ref_settings(case, "comb", level)
    trials = [("tolerance / 10", replace(s, reltol=s.reltol / 10))]
    if case.ref_step:
        trials += [("step / 2", replace(s, max_step=s.max_step / 2)), ("Gear", replace(s, gear=True))]
    trials += [("Xyce", replace(s, sim="xyce"))]
    if case.slow:
        trials = [("Xyce", replace(ref_settings(case, "comb", 1), sim="xyce"))]
    ref["confirm"], lines = [], []
    for what, q in trials:
        entry = {"what": what, "reltol": q.reltol, "max_step": q.max_step}
        try:
            c = compare(case, sim.run(case, q, sim.WORK / name / f"confirm-{what.split()[0]}", timeout=3600), ref)
            entry.update(error=c["error"], worst=c["worst"], items=c["items"])
            lines.append(f"{name}: {what} moves it by {c['error']:.2e} ({c['worst']})")
        except sim.SimError as e:
            entry["failed"] = str(e)[:600]
            lines.append(f"{name}: {what} FAILED: {str(e)[:300]}")
        ref["confirm"].append(entry)
        save_json(ref_path(case, "comb"), ref)
    return "\n".join(lines)


# -------------------------------------------------------------------- runs

def label_of(who, build, threads):
    """Tells runs apart that must not be taken for one another."""
    if who == "ngspice":
        return f"ngspice-{build}-t{threads}"
    return who if threads == 1 else f"{who}-t{threads}"


def result_path(name, s):
    step = f".step{s.max_step:g}" if s.max_step else ""
    return RESULTS / f"{name}.{label_of(s.sim, s.build, s.threads)}.{s.lib}.{s.reltol:g}{step}.json"


def measure_runs(name, settings, repeats):
    """Run a series of settings `repeats` times over; accuracy from the first
    round, times as medians."""
    case, first = cases.get(name), settings[0]
    ref = load_reference(case, first.lib)
    before = os.getloadavg()[0]
    results = sim.run_all(case, list(settings) * repeats, sim.WORK / name / result_path(name, first).stem)
    after = os.getloadavg()[0]
    records = []
    for k, s in enumerate(settings):
        rounds = results[k::len(settings)]
        record = {"case": name, "sim": s.sim, "lib": s.lib, "reltol": s.reltol, "max_step": s.max_step,
                  "build": s.build, "threads": s.threads, "repeats": repeats, "circuit": ref["circuit"],
                  "load_before": before, "load_after": after}
        if s.sim == "sumac":
            # The build time now: the file may be a newer one when the report is written.
            command = record["command"] = sim.find_sumac(s.sumac)
            record["built"] = datetime.fromtimestamp(os.path.getmtime(command)).strftime("%Y-%m-%d %H:%M")
        failed = [r for r in rounds if isinstance(r, sim.SimError)]
        if failed:
            record["failed"] = str(failed[0])
        else:
            record.update(compare(case, rounds[0], ref))
            stats = [r.stats for r in rounds]
            record["stats"] = {key: statistics.median(x[key] for x in stats) for key in stats[0]}
            record["spread"] = {key: [min(x[key] for x in stats), max(x[key] for x in stats)]
                                for key in ("load_s", "analysis_s", "wall_s")}
        save_json(result_path(name, s), record)
        records.append(record)
    return records


def one_line(r):
    step = f" step <= {r['max_step']:g}" if r["max_step"] else ""
    who = f"{r['case']:16} {r['sim']:8} {r['lib']:5} reltol {r['reltol']:<7g}{step}"
    if "failed" in r:
        return f"{who} FAILED: {r['failed'].splitlines()[0]}"
    s = r["stats"]
    problem = f"  [{r['problem']}]" if r.get("problem") else ""
    return (f"{who} error {r['error']:.2e} ({r['worst']}), load {s['load_s']:.3f} s, "
            f"analysis {s['analysis_s']:.3f} s, wall {s['wall_s']:.3f} s, steps {s['accepted']:.0f}{problem}")


def check(names, libs, sumac, threads):
    """Sumac against the stored references: needs no other simulator."""
    exe = sim.find_sumac(sumac)
    if not exe:
        print("no sumac command found; give --sumac PATH or build it in release mode")
        return 2
    print(f"checking {exe}")
    failed = 0
    for name in names:
        case = cases.get(name)
        for lib in libs:
            try:
                ref = load_reference(case, lib)
                limit = pass_limit(ref)
                s = sim.Settings("sumac", lib, sumac=exe, threads=threads)
                result = sim.run(case, s, sim.WORK / name / f"check-{lib}")
                c = compare(case, result, ref)
                ok = c["error"] <= limit
                note = "" if ref["convergence"]["converged"] else " (reference not converged)"
                print(f"{'pass' if ok else 'FAIL'} {name:16} {lib:5} error {c['error']:.2e} "
                      f"limit {limit:.2e} ({c['worst']}), {result.stats['analysis_s']:.3f} s{note}")
                if c["problem"]:
                    print(f"     {c['problem']}")
            except sim.SimError as e:
                ok = False
                print(f"FAIL {name:16} {lib:5} {e}")
            failed += not ok
    print(f"{failed} failed")
    return 1 if failed else 0


# ------------------------------------------------------------------ report

def conditions():
    def ask(*command):
        try:
            return subprocess.run(command, capture_output=True, text=True).stdout.strip()
        except OSError:
            return "unknown"

    version = next((l for l in ask(str(sim.NGSPICE["std"]), "-v").splitlines() if "ngspice-" in l), "?")
    return [f"Machine: {ask('sysctl', '-n', 'machdep.cpu.brand_string')}, {os.cpu_count()} cores, "
            f"{platform.system()} {platform.release()}. The machine was shared; load averages are listed.",
            f"ngspice: {version.strip('* ')}. Xyce: {ask(str(sim.XYCE), '-v')}."]


def fmt(value, spec=".2e"):
    return "-" if value is None else format(value, spec)


def saved_runs():
    """The saved runs that belong to the current circuits, and the stale ones."""
    current, stale, digests = [], [], {}
    for path in sorted(RESULTS.glob("*.json")):
        r = json.loads(path.read_text())
        key = (r["case"], r["lib"])
        if key not in digests:
            try:
                digests[key] = load_reference(cases.get(key[0]), key[1])["circuit"]
            except (sim.SimError, SystemExit):
                digests[key] = None
        (current if r.get("circuit") == digests[key] else stale).append(r)
    return current, stale


def report(path):
    records, stale = saved_runs()
    for r in records:
        r["label"] = label_of(r["sim"], r["build"], r["threads"])
    for name in sorted({r["case"] for r in stale}):
        print(f"left out: saved runs of {name} for an older circuit or without a reference", file=sys.stderr)
    # Runs with the simulator's own rule for the largest step.
    by = {(r["case"], r["label"], r["lib"], r["reltol"]): r for r in records if not r["max_step"]}
    names = [c.name for c in cases.CASES]
    main_ng = "ngspice-std-t1"
    columns = [(main_ng, "ng"), (main_ng, "comb"), ("xyce", "comb")]
    if any(k[1] == "sumac" for k in by):
        columns += [("sumac", "ng"), ("sumac", "comb")]

    out = ["# Baseline results", "",
           "Written by `referee.py report` from the runs saved in `_work/results`; do not edit by hand.",
           "", "## Conditions", ""]
    out += [f"* {c}" for c in conditions()]
    for command, built in sorted({(r["command"], r["built"]) for r in records if "command" in r}):
        shown = os.path.relpath(command, sim.ROOT) if command.startswith(str(sim.ROOT)) else command
        out.append(f"* Sumac: {shown}, built {built}.")
    out += ["* Libraries: `ng` is libs.tech/ngspice/sky130.lib.spice, `comb` is libs.tech/combined with the two",
            "  repairs described in `simulators.combined_library`, both section tt, 27 C unless swept.",
            "  Their currents differ by several percent: compare only within one column.",
            "* ngspice: ngbehavior=hsa, skywaterpdk, ng_nomodcheck, KLU, 1 thread unless noted; `std` is the plain",
            "  -O2 build, `fast` has its release script's flags (-march=native -O2, predictor).  Measured apart from",
            "  these runs: a build without OpenMP is at most 5 % faster at one thread; the older Sparse solver is up to",
            "  12 % faster than KLU on the small circuits, 17 % slower on ring31, four times slower on adder_1000_rc.",
            "* Xyce: serial Release build, default options at reltol 1e-3; other levels set timeint reltol (and,",
            "  below 1e-3, the nonlinear solver's).  ngspice levels change reltol only; Sumac is given `--reltol`.",
            "* Largest time step: each simulator's own rule unless noted, which is the netlist's print step for",
            "  ngspice and Sumac and no limit for Xyce.",
            "* References: ngspice at reltol 1e-4, 1e-5, ... with the largest step halved each time and abstol 1e-13,",
            "  vntol 1e-7, chgtol 1e-16, trtol 1 (buck looser, see cases.py).",
            "* Load is each program's own figure for reading and expanding the netlist and library; analysis is its",
            "  own figure for the solution, wall-clock (for Xyce and Sumac it includes writing the output, for",
            "  ngspice not; a few signals are kept, so this is small); wall is the whole process.  Medians.",
            "", "## Reference quality", "",
            "`change` is how far the last tightening moved the answer; below 1e-3 counts as converged.  The next",
            "columns try to move the final comb reference: its tolerance or its largest step tightened alone, Gear",
            "integration, and Xyce at the same tolerance and step.  `default` is the error of ngspice and Xyce as",
            "their users run them, from which the pass limit for Sumac follows (see referee.py).", "",
            "| case | change ng | change comb | tolerance / 10 | step / 2 | Gear | Xyce | worst item (Xyce) "
            "| default ngspice ng | comb | default Xyce | limit ng | comb |", "|---" * 13 + "|"]
    for name in names:
        case = cases.get(name)
        try:
            refs = {lib: load_reference(case, lib) for lib in sim.LIBS}
        except sim.SimError as e:
            out.append(f"| {name} | {e} |" + " |" * 11)
            continue
        cells = [name]
        for lib in sim.LIBS:
            c = refs[lib]["convergence"]
            cells.append(fmt(c["levels"][-1]["change"]) + ("" if c["converged"] else " NOT CONVERGED"))
        tried = {x["what"]: x for x in refs["comb"]["confirm"]}
        for what in ("tolerance / 10", "step / 2", "Gear", "Xyce"):
            x = tried.get(what)
            cells.append("-" if not x else "failed" if "failed" in x else fmt(x["error"]) + (
                f" (reltol {x['reltol']:g})" if case.slow else ""))
        cells.append(tried.get("Xyce", {}).get("worst", ""))
        cells += [fmt(refs[lib]["yardstick"]["ngspice"]["error"]) for lib in sim.LIBS]
        cells.append(fmt(refs["comb"]["yardstick"]["xyce"]["error"]))
        cells += [fmt(pass_limit(refs[lib])) for lib in sim.LIBS]
        out.append("| " + " | ".join(cells) + " |")

    heads = [f"{'ngspice' if s.startswith('ngspice') else s} ({l})" for s, l in columns]
    out += ["", "## Default settings (reltol 1e-3)", "",
            "Each cell: error; analysis seconds; load seconds.", "",
            "| case | " + " | ".join(heads) + " |", "|---" * (len(columns) + 1) + "|"]
    for name in names:
        cells = [name]
        for who, lib in columns:
            r = by.get((name, who, lib, 1e-3))
            if not r:
                cells.append("not run")
            elif "failed" in r:
                cells.append("FAILED")
            else:
                s = r["stats"]
                cells.append(f"{r['error']:.1e}; {s['analysis_s']:.3f}; {s['load_s']:.2f}")
        out.append("| " + " | ".join(cells) + " |")

    out += ["", "## Work done at default settings", "",
            "Time points kept / rejected / Newton iterations; wall seconds of the whole process.", "",
            "| case | " + " | ".join(heads) + " | repeats | load average |",
            "|---" * (len(columns) + 3) + "|"]
    for name in names:
        cells, loads, repeats = [name], [], set()
        for who, lib in columns:
            r = by.get((name, who, lib, 1e-3))
            if not r or "failed" in r:
                cells.append("-")
                continue
            s = r["stats"]
            work = s.get("iterations", s.get("evaluations", 0))
            cells.append(f"{s['accepted']:.0f}/{s['rejected']:.0f}/{work:.0f}; {s['wall_s']:.2f}")
            loads += [r["load_before"], r["load_after"]]
            repeats.add(r["repeats"])
        cells.append(",".join(str(v) for v in sorted(repeats)) or "-")
        cells.append(f"{min(loads):.0f}-{max(loads):.0f}" if loads else "-")
        out.append("| " + " | ".join(cells) + " |")

    targets = [3e-2, 1e-2, 3e-3, 1e-3]
    out += ["", "## Speed at equal accuracy (combined library)", "",
            "For each target error, the shortest analysis time (seconds) among the settings tried that reached it;",
            "in brackets the reltol and, where the simulator's own rule was replaced, the largest step as a multiple",
            "of the netlist's print step.  `-`: none did.  This is the table to optimise for: at equal reltol the",
            "simulators differ in accuracy by up to two orders of magnitude.", "",
            "| case | simulator | " + " | ".join(f"error <= {t:g}" for t in targets) + " |",
            "|---" * (len(targets) + 2) + "|"]
    curves = ["", "## Error against time (combined library)", "",
              "| case | simulator | reltol (step): error, analysis seconds |", "|---|---|---|"]
    who_list = [w for who, l in columns if l == "comb"
                for w in ((who,) if who == "xyce" else (who, "sumac-t4" if who == "sumac" else "ngspice-std-t4"))]
    for name in names:
        print_step = sim.print_step(cases.get(name))

        def setting(r):
            return f"{r['reltol']:g}" + (f", {r['max_step'] / print_step:g}" if r["max_step"] else "")
        for who in who_list:
            points = [r for r in records if (r["case"], r["label"], r["lib"]) == (name, who, "comb")]
            points.sort(key=lambda r: (-r["reltol"], -(r["max_step"] or 1e9)))
            # Four threads get a row only where they were tried at several settings.
            if not points or (who.endswith("t4") and len(points) < 2):
                continue
            label = who.split("-")[0] + (" 4 threads" if who.endswith("t4") else "")
            cells = [name, label]
            for t in targets:
                good = [(r["stats"]["analysis_s"], setting(r)) for r in points if "failed" not in r and r["error"] <= t]
                cells.append("{:.3f} ({})".format(*min(good)) if good else "-")
            out.append("| " + " | ".join(cells) + " |")
            curve = "; ".join(f"{setting(r)}: " + ("FAILED" if "failed" in r else
                              f"{r['error']:.1e}, {r['stats']['analysis_s']:.3f}") for r in points)
            curves.append(f"| {name} | {label} | {curve} |")
    out += curves

    others = {k[1] for k in by} - {main_ng, "xyce", "sumac"}
    if others:
        shown = sorted(others | {main_ng, "sumac"}, key=lambda w: (not w.startswith("ngspice"), w))
        out += ["", "## Builds and thread counts (reltol 1e-3)", "",
                "Analysis seconds; `t4` is four threads, everything else in this report runs on one.  Xyce is a",
                "serial build.", "",
                "| case | lib | " + " | ".join(shown) + " | load average |", "|---" * (len(shown) + 3) + "|"]
        for name in names:
            for lib in sim.LIBS:
                rows = {w: by.get((name, w, lib, 1e-3)) for w in shown}
                if not any(rows[w] for w in others):
                    continue
                cells = [f"{r['stats']['analysis_s']:.3f}" if r and "failed" not in r else "-" for r in rows.values()]
                loads = [v for r in rows.values() if r for v in (r["load_before"], r["load_after"])]
                out.append(f"| {name} | {lib} | " + " | ".join(cells) + f" | {min(loads):.0f}-{max(loads):.0f} |")

    failures = [r for r in records if "failed" in r]
    if failures:
        out += ["", "## Failed runs", ""]
        for r in failures:
            why = " / ".join(l.strip() for l in r["failed"].splitlines()[1:4])
            step = f", step {r['max_step']:g}" if r["max_step"] else ""
            out.append(f"* {r['case']}, {r['label']}, {r['lib']}, reltol {r['reltol']:g}{step}: {why[:300]}")
    path.write_text("\n".join(out) + "\n")


def step_limits(case, wanted):
    """The largest steps that `--steps` asks for, in seconds; None stands for the
    simulator's own rule.  Analyses without time steps know only that one."""
    own = sim.print_step(case)
    return [None if f == "own" else float(f) * own for f in wanted.split(",") if own or f == "own"]


def main(argv=None):
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument("command", choices=["list", "reference", "confirm", "check", "run", "report"])
    a.add_argument("cases", nargs="*", help="case names; default all")
    a.add_argument("--sim", default="ngspice,xyce,sumac", help="comma list")
    a.add_argument("--lib", default=None, help="ng, comb or ng,comb")
    a.add_argument("--reltol", default="1e-3", help="comma list")
    a.add_argument("--steps", default="own", help="comma list of largest time steps as multiples of the netlist's "
                   "print step; own: the simulator's own rule")
    a.add_argument("--repeats", type=int, default=1)
    a.add_argument("--build", default="std", choices=list(sim.NGSPICE))
    a.add_argument("--threads", type=int, default=1, choices=range(1, 5))
    a.add_argument("--jobs", type=int, default=1, choices=range(1, 5),
                   help="cases run side by side; keep 1 when times matter")
    a.add_argument("--sumac", help="path of the sumac command")
    a.add_argument("--no-sumac", action="store_true", help="leave sumac out although a build exists")
    a.add_argument("--output", default=str(HERE / "BASELINE.md"))
    args = a.parse_args(argv)
    names = args.cases or [c.name for c in cases.CASES]
    for n in names:
        cases.get(n)
    libs = args.lib.split(",") if args.lib else None
    if libs and set(libs) - set(sim.LIBS):
        a.error(f"--lib must be among {', '.join(sim.LIBS)}")

    if args.command == "list":
        for c in cases.CASES:
            print(f"{c.name:16} {kind_of(c):5} {c.about}")
        return 0
    if args.command == "check":
        return check(names, libs or ["ng"], args.sumac, args.threads)
    if args.command == "report":
        report(Path(args.output))
        return 0

    with ThreadPoolExecutor(args.jobs) as pool:
        if args.command in ("reference", "confirm"):
            action = make_reference if args.command == "reference" else confirm

            def build(name):
                try:
                    return action(name), True
                except sim.SimError as e:
                    return f"{name}: FAILED: {e}", False
            failed = 0
            for text, ok in pool.map(build, names):
                print(text, flush=True)
                failed += not ok
            return 1 if failed else 0

        sims = args.sim.split(",")
        if "sumac" in sims and not args.no_sumac and sim.find_sumac(args.sumac):
            print(f"sumac is {sim.find_sumac(args.sumac)}", file=sys.stderr)
        if args.no_sumac and "sumac" in sims:
            sims.remove("sumac")
        if "sumac" in sims and not sim.find_sumac(args.sumac):
            print("sumac not found: running without it", file=sys.stderr)
            sims.remove("sumac")
        jobs = []
        for name in names:
            steps = step_limits(cases.get(name), args.steps)
            for who in sims if steps else []:
                for lib in libs or (["comb"] if who == "xyce" else ["comb", "ng"]):
                    jobs.append((name, [sim.Settings(who, lib, float(tol), step, build=args.build,
                                                     threads=args.threads, sumac=args.sumac)
                                        for tol in args.reltol.split(",") for step in steps]))
        failed = 0
        for records in pool.map(lambda j: measure_runs(j[0], j[1], args.repeats), jobs):
            for r in records:
                print(one_line(r), flush=True)
                failed += "failed" in r
        return 1 if failed else 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except sim.SimError as e:
        sys.exit(f"referee: {e}")
