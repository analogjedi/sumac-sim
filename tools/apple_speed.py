#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Reproduce the Apple silicon experiments in docs/apple-silicon.md.

Use --prepare ahead of a quiet session to populate only the untimed controls.
The default is a complete run. --smoke exercises every path at reduced size.
"""
import argparse
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import sys
import time

sys.dont_write_bytecode = True
import apple_compare
import apple_concurrency
import apple_extra
import apple_gates as gates
import apple_host as host
import apple_pairs as pairs
import apple_verify

HERE = Path(__file__).resolve().parent
BASE = HERE.parent
DECKS = BASE / "tests/apple/decks"
GROUPS = ("1e-3", "scaling", "extra", "default", "1e-2", "1e-4", "throughput")


def now():
    return dt.datetime.now(dt.timezone.utc).isoformat(timespec="seconds")


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write(file, data):
    temp = file.with_suffix(file.suffix + ".partial")
    temp.write_text(json.dumps(data, indent=1, allow_nan=False) + "\n")
    temp.replace(file)


def command(*args):
    return subprocess.check_output(args, stderr=subprocess.STDOUT, cwd=BASE,
                                   timeout=15, text=True).strip()


def metadata(binary, library, ng, revision):
    version = command(binary, "--version").split()[-1]
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?", version):
        raise ValueError("expected a versioned solver binary")
    if not re.search(r"\bngspice-47\b", command(ng, "-v")):
        raise ValueError("expected ngspice 47 below --root/install/ngspice")
    for path in (binary, library, ng):
        if "arm64" not in command("/usr/bin/file", "-b", path):
            raise ValueError("expected native arm64 builds")
    try:
        head = command("git", "rev-parse", "HEAD")
        if revision:
            revision = command("git", "rev-parse", "--verify", revision + "^{commit}")
    except (OSError, subprocess.SubprocessError):
        if revision:
            raise
        head = None
    return dict(program=version, ngspice=47, engine_revision=revision or head, checkout=head,
                python=sys.version.split()[0], binary_sha256=sha(binary),
                capi_sha256=sha(library), ngspice_sha256=sha(ng),
                scripts={p.name: sha(p) for p in sorted(HERE.glob("apple_*.py"))},
                references={n: sha(pairs.wp.REFEREE / "reference" / (n+".comb.json.gz"))
                            for n in pairs.wp.TRANSIENT})


def bits(binary, library, root, work):
    program = BASE / "tests/bits/bits.py"
    kit = root / "deps/open_pdks-sky130A/sky130A/libs.tech/ngspice/sky130.lib.spice"
    result = subprocess.run([sys.executable, "-B", program, binary, library, "--kit", kit,
                             "--work", work / "checks", "--jobs", "2"],
                            cwd=BASE, capture_output=True, text=True, timeout=300)
    (work / "checks.log").write_text(result.stdout + result.stderr)
    found = re.search(r"digest ([0-9a-f]+) of (\d+) decks; kit digest ([0-9a-f]+) of (\d+) decks",
                      result.stdout)
    if result.returncode or not found:
        raise RuntimeError("determinism check failed, see checks.log")
    return dict(standard=found[1], standard_count=int(found[2]), kit=found[3], kit_count=int(found[4]))


def coverage(g):
    name = g["name"]
    total = {"extra": len(apple_extra.DECKS), "scaling": (len(pairs.SIZES)+1)*len(pairs.WIDTHS),
             "throughput": len(apple_concurrency.WIDTHS)*2}.get(name, len(pairs.wp.TRANSIENT))
    if g["reasons"]:
        return 0, total
    if name == "extra":
        return sum(not c["reasons"] and "failed" not in c["reference"]
                   for c in g["data"]["cases"].values()), total
    if name == "throughput":
        return sum(not s["reasons"] for s in gates.batch_data(g)["summary"]), total
    rows, _ = gates.accepted(g)
    return len({(r["case"], r["threads"] if name == "scaling" else 1) for r in rows}), total


def render(report):
    apple_verify.verify(report)
    gates.evaluate(report)
    h = report["start"]
    meta = report["build"]
    d = report["bits"]
    lines = [f"Sumac on {h['model']} · macOS {h['macos']} · {h['p_cores']}P + {h['e_cores']}E",
             f"{report['mode']} · {report['repeats']} repeats · {h['utc']} to {report.get('ended', 'in progress')}",
             f"Engine Sumac {meta['program']} · ngspice 47 · {meta['engine_revision'] or 'see binary hashes'}",
             f"Reproducibility {d['standard']} on {d['standard_count']} circuits and {d['kit']} on {d['kit_count']} kit circuits.",
             "10 s idle requirement: 85% through four workers, 95% above four. Higher widths otherwise diagnostic only.",
             "Control medians within 3% of one another and session best.",
             "Spread below 5% of median. Single-thread CPU time at least 95% on performance cores.",
             "Times exclude input and output except for throughput. Raw data include failed attempts.",
             "The 13 additional circuits were selected for difficult behavior. Tighter solves can fail on these."]
    if report.get("not_run"):
        lines.append("Not run: " + ", ".join(report["not_run"]))
    if report["mode"] != "measure":
        lines.insert(0, "Diagnostic run. No timings qualify for publication.")
    for group in report["groups"]:
        name = group["name"]
        n, total = coverage(group)
        last = group["idle"][-1]
        idle = last["idle_percent"]
        label = f"{idle:.3f}%" if idle is not None else "unavailable"
        lines.extend(["", "## " + name, f"{n}/{total} qualified comparisons or settings",
                      f"Idle {label} · load averages before and after"])
        for k in ("before", "after"):
            entry = group.get(k)
            if entry:
                lines.append("  " + k + " " + " ".join(f"{entry[x]:.2f}" for x in ("load1","load5","load15"))
                             + f" · {entry['power_mode']} · AC {entry['ac']} · {entry['thermal']}")
        if group["reasons"]:
            lines.append("Withheld. " + ", ".join(group["reasons"]))
            continue
        times = [statistics.median(r["analysis_s"] for r in group[k]) for k in ("gate_before", "gate_after")]
        min_p = min(r["cpu"]["p_percent"] for k in ("gate_before", "gate_after") for r in group[k])
        lines.append(f"Serial ring31 controls, median s {times[0]:.6f} before and {times[1]:.6f} after, "
                     f"best {report['best_control_s']:.6f}, minimum P time {min_p:.2f}%")
        if name == "throughput":
            lines.append(apple_concurrency.render(gates.batch_data(group)))
        elif name == "extra":
            # Preserve all times in JSON. A missing check cannot support a public comparison.
            import copy
            data = copy.deepcopy(group["data"])
            for c in data["cases"].values():
                if "failed" in c["reference"]:
                    c["reasons"].append("no tighter reference (" + c["reference"]["failed"] + ")")
            lines.append(apple_extra.render(data))
        else:
            rows, omitted = gates.accepted(group)
            lines.extend("Withheld. " + reason for reason in omitted)
            if rows:
                lines.append(pairs.render(rows))
    return "\n".join(lines) + "\n"


def run_group(args, report, bench, ng, name):
    work = args.work
    strict = not args.smoke
    print(now(), "starting", name, flush=True)
    idle = gates.idle(wide=name in gates.WIDE_GROUPS) if strict else [host.idle_window(0.2)]
    g = dict(name=name, idle=idle, before=host.snapshot())
    report["groups"].append(g)

    def checkpoint(data):
        g["data"] = data
        write(work / "session.partial.json", report)

    if strict and ((idle[-1]["idle_percent"] or 0) < gates.IDLE_POLICY["up_to_4"] or gates.health(g["before"])):
        print("No qualified idle interval or power state", flush=True)
        g["failure"] = "host unavailable for measurement"
        return
    if shutil.disk_usage(work).free < args.reserve_gb * 10**9:
        raise OSError("disk reserve reached")
    g["gate_before"] = gates.gate(bench)
    best = report.get("best_control_s")
    pre = statistics.median(r["analysis_s"] for r in g["gate_before"])
    if strict and (not all(map(gates.cpu_ok, g["gate_before"])) or (best and pre > 1.03*best)):
        g["failure"] = "opening control already outside allowed timing or P-core share"
        return
    try:
        if name == "throughput":
            checkpoint(apple_concurrency.run(args.binary, work / "batch", args.repeats, args.smoke, strict))
        elif name == "extra":
            checkpoint(apple_extra.run(args.binary, ng, work / "controls", DECKS, args.repeats, args.smoke, strict))
        else:
            checkpoint(gates.series(bench, name, args.repeats, checkpoint, args.smoke, strict))
    finally:
        g["gate_after"] = gates.gate(bench)
        g["after"] = host.snapshot()


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--binary", type=Path, help="native release executable")
    p.add_argument("--library", type=Path, help="corresponding C library, by default beside the program")
    p.add_argument("--work", type=Path, help="dedicated scratch and results directory")
    p.add_argument("--root", type=Path, help="folder containing deps/ and install/")
    p.add_argument("--revision", help="source revision that produced the binaries")
    p.add_argument("--groups", nargs="+", choices=GROUPS, default=list(GROUPS))
    p.add_argument("--repeats", type=int, default=3)
    p.add_argument("--reserve-gb", type=float, default=4)
    p.add_argument("--minutes", type=float, help="end the session after this many minutes")
    mode = p.add_mutually_exclusive_group()
    mode.add_argument("--smoke", action="store_true")
    mode.add_argument("--prepare", action="store_true")
    mode.add_argument("--render", type=Path, help="regenerate the text from a completed session JSON")
    mode.add_argument("--compare", type=Path, nargs=2, metavar=("FIRST", "SECOND"),
                      help="compare qualified independent sessions without pooling their times")
    a = p.parse_args()
    if a.compare:
        print(apple_compare.compare(*(json.loads(path.read_text()) for path in a.compare)), end="")
        return 0
    if a.render:
        print(render(json.loads(a.render.read_text())), end="")
        return 0
    if not all((a.work, a.binary, a.root)):
        p.error("--work, --binary and --root are required")
    if a.smoke:
        a.repeats = 1
        if a.groups == list(GROUPS):
            a.groups = ["1e-3", "default", "scaling", "throughput", "extra"]
    if (a.repeats < 3 and not a.smoke) or len(set(a.groups)) != len(a.groups):
        p.error("use at least three repeats and name each group once")
    a.work, a.binary, a.root = (x.resolve() for x in (a.work, a.binary, a.root))
    a.work.mkdir(parents=True, exist_ok=True)
    target = a.work / "session.json"
    if target.exists() or (a.work / "session.partial.json").exists():
        p.error("choose a fresh work folder, this one already holds a session")
    library = (a.library or a.binary.with_name("lib" + a.binary.name + "_capi.dylib")).resolve()
    ng = a.root / "install/ngspice/bin/ngspice"
    os.environ["LC_ALL"] = "C"
    if shutil.disk_usage(a.work).free < a.reserve_gb*10**9:
        p.error("disk reserve reached")
    meta = metadata(a.binary, library, ng, a.revision)
    bench = pairs.Bench(a.binary, a.root, a.work)
    start = time.monotonic()
    if "extra" in a.groups:
        apple_extra.prepare(a.binary, a.work / "controls", DECKS, a.smoke)
        if not a.smoke:
            apple_extra.prepare(ng, a.work / "controls", DECKS, ng=True)
    digests = bits(a.binary, library, a.root, a.work)
    print("Verified", meta["program"], digests, flush=True)
    if a.prepare:
        return 0
    report = dict(format=2, idle_policy=gates.IDLE_POLICY, mode="smoke" if a.smoke else "measure", requested=a.groups,
                  start=host.snapshot(), build=meta, bits=digests, repeats=a.repeats, groups=[])
    errors = []
    host.deadline = start + a.minutes*60 if a.minutes else None
    for name in a.groups:
        if host.deadline and time.monotonic()+10 >= host.deadline:
            break
        try:
            run_group(a, report, bench, ng, name)
        except host.EndOfWindow:
            if report["groups"] and report["groups"][-1]["name"] == name:
                report["groups"][-1]["failure"] = "incomplete at end of window"
            break
        except Exception as error:
            if not report["groups"] or report["groups"][-1]["name"] != name:
                raise
            print(name, type(error).__name__, error, file=sys.stderr, flush=True)
            report["groups"][-1]["failure"] = type(error).__name__
            errors.append(name)
        gates.evaluate(report)
        write(a.work / "session.partial.json", report)
        g = report["groups"][-1]
        print(now(), name, g["reasons"] or "controls passed", "provisional coverage", coverage(g), flush=True)
    report["ended"] = now()
    gates.evaluate(report)
    report["not_run"] = [name for name in a.groups if name not in {g["name"] for g in report["groups"]}]
    if meta != metadata(a.binary, library, ng, a.revision):
        raise ValueError("software changed during the session")
    write(target, report)
    text = render(report)
    (a.work / "tables.txt").write_text(text)
    print(text)
    if errors:
        return 1
    incomplete = report["not_run"] or any(x != y for x, y in map(coverage, report["groups"]))
    return 3 if incomplete and not a.smoke else 0


if __name__ == "__main__":
    sys.exit(main())
