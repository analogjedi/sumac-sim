# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Throughput for the same 48 Monte Carlo transients by sweep and by command.

A batch has a multiple of each worker count. Each worker in the second test
launches one command at a time, always with one solver thread. The wall clock
covers the batch, including launches, parsing and writing the waveforms. The
checks of the numbers and the removal of the files are outside it.
"""
import hashlib
import json
import math
import statistics
import struct
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import apple_host

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tests" / "referee"))
import rawfile
sys.path.pop(0)

WIDTHS = (1, 4, 8, 12, 16)
COUNT = 48
MODES = ("sweep", "processes")
STOP = 8e-6
RISE = 20e-9
LIMIT = 10e-6  # Max absolute voltage error at any stored sample for a 1 V input.


def deck(sweep, quick):
    step = "10n" if quick else "0.25n"
    return """Monte Carlo RC settling after a 1 V ramp
.param run=1
.option seed={run} reltol=1e-3 method=trap
.param rx={agauss(1k,50,3)} cx={agauss(1n,100p,3)}
vin in 0 pulse(0 1 0 20n 20n 1 2)
r1 in out {rx}
c1 out 0 {cx}
.save v(out)
""" + f""".tran {step} 8u 0 {step}
.meas tran rdraw param='rx'
.meas tran cdraw param='cx'
""" + (f".step param run 1 {COUNT} 1\n" if sweep else "") + ".end\n"


def exact(t, tau):
    """Convolution of a linear ramp, then a constant, with exp(-t/tau)/tau."""
    if t <= RISE:
        return (t + tau * math.expm1(-t / tau)) / RISE
    return 1 + tau / RISE * math.expm1(-RISE / tau) * math.exp(-(t - RISE) / tau)


def waveform(step, plot, seed, check_error):
    """Hash the ordered numeric data only. The raw title and date can differ."""
    info, = step["plots"]
    if (step["error"] or info["kind"] != "tran" or not info["complete"] or info["rows"] != len(plot.axis)
            or plot.names != ["time", "out"] or len(plot.axis) < 2
            or plot.axis[0] != 0 or abs(plot.axis[-1] - STOP) > 1e-17):
        raise ValueError(f"incomplete transient for seed {seed}")
    draws = {m["name"]: m["value"] for m in step["measures"] if m["why"] is None}
    if set(draws) != {"rdraw", "cdraw"} or not all(x and x > 0 and math.isfinite(x) for x in draws.values()):
        raise ValueError(f"missing R or C for seed {seed}")
    r, c = draws["rdraw"], draws["cdraw"]
    digest = hashlib.sha256(struct.pack("<ddQ", r, c, len(plot.axis)))
    digest.update(plot.axis)
    digest.update(plot.data["out"])
    result = {"seed": seed, "resistance_ohm": r, "capacitance_f": c,
              "rows": len(plot.axis), "sha256": digest.hexdigest()}
    if check_error:
        tau = r * c
        previous, worst = -1.0, 0.0
        for t, y in zip(plot.axis, plot.data["out"]):
            if not (math.isfinite(t) and t > previous and math.isfinite(y)):
                raise ValueError(f"bad transient row for seed {seed}")
            worst = max(worst, abs(y - exact(t, tau)))
            previous = t
        if worst > LIMIT:
            raise ValueError(f"seed {seed} differs from the RC solution by {worst:g} V")
        result["max_abs_error_v"] = worst
    return result


def read_batch(outputs, sweep, reference):
    cases = []
    for path, usage in outputs:
        errors = path.with_suffix(".err").read_text().strip()
        if usage["returncode"] or errors:
            raise RuntimeError(f"{path.stem}: exit {usage['returncode']}, {errors[:500]}")
        report = json.loads(path.with_suffix(".json").read_bytes())
        plots = rawfile.read(path)
        if (report["exit"] or report["warnings"] or len(report["steps"]) != len(plots)
                or len(plots) != (COUNT if sweep else 1)):
            raise ValueError("failed or incomplete Monte Carlo batch")
        for step, plot in zip(report["steps"], plots):
            seed = len(cases) + 1
            if sweep and step["values"] != {"run": seed}:
                raise ValueError(f"out of order sweep at seed {seed}")
            case = waveform(step, plot, seed, reference is None)
            if reference is not None and case["sha256"] != reference[seed-1]["sha256"]:
                raise ValueError(f"seed {seed} differs from the serial sweep")
            cases.append(case)
    if len(cases) != COUNT or len({(x["resistance_ohm"], x["capacitance_f"]) for x in cases}) != COUNT:
        raise ValueError("incomplete or duplicated Monte Carlo draws")
    return cases


def aggregate(samples):
    """Time-weight the P-core share. Missing counters invalidate this whole share."""
    missing = sorted({s["reason"] for s in samples if not s["available"]})
    if missing:
        return dict(available=False, p_percent=None, e_percent=None, reason=", ".join(missing))
    perf, cpu = sum(s["p_ticks"] for s in samples), sum(s["cpu_ticks"] for s in samples)
    return dict(available=True, p_ticks=perf, cpu_ticks=cpu, p_percent=100 * perf / cpu, e_percent=100 * (cpu - perf) / cpu)


def batch(binary, folder, mode, width, reference):
    sweep = mode == "sweep"
    with tempfile.TemporaryDirectory(dir=folder) as tmp:
        def launch(seed):
            apple_host.require_time()
            raw = Path(tmp) / f"{seed}.raw"
            cmd = [str(binary), "run", str(folder / (mode + ".cir")), "--raw", str(raw),
                   "--json", "--threads", str(width if sweep else 1)]
            if not sweep:
                cmd += ["--param", f"run={seed}"]
            with raw.with_suffix(".json").open("wb") as out, raw.with_suffix(".err").open("wb") as err:
                p = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=out, stderr=err)
                return raw, apple_host.wait_usage(p, timeout=120)

        start = time.perf_counter_ns()
        if sweep:
            outputs = [launch(0)]
        else:
            with ThreadPoolExecutor(max_workers=width) as pool:
                outputs = list(pool.map(launch, range(1, COUNT + 1)))
        elapsed = (time.perf_counter_ns() - start) / 1e9
        return elapsed, read_batch(outputs, sweep, reference), aggregate([usage for _, usage in outputs])


def schedule(repeats):
    """Rotate the first width across rounds and alternate which mode goes first."""
    for i in range(repeats):
        offset = (2 * i) % len(WIDTHS)
        for width in WIDTHS[offset:] + WIDTHS[:offset]:
            for mode in MODES if (i + WIDTHS.index(width)) % 2 == 0 else MODES[::-1]:
                yield i + 1, mode, width


def summarize(values):
    return dict(min=min(values), median=statistics.median(values), max=max(values))


def settings(trials, strict):
    summary = []
    for mode in MODES:
        for width in WIDTHS:
            sample = [r for r in trials if r["mode"] == mode and r["workers"] == width]
            counters = [r["usage"] for r in sample]
            # Compare in timer ticks so exactly five percent always fails.
            ns = [round(r["seconds"] * 1e9) for r in sample]
            span, middle = max(ns) - min(ns), statistics.median(ns)
            reasons = []
            if strict:
                if 20 * span >= middle:
                    reasons.append("wall-time spread at least 5% of median")
                if any(not c["available"] for c in counters):
                    reasons.append("missing core counters")
                if width == 1 and any(c["available"] and 100 * c["p_ticks"] < 95 * c["cpu_ticks"]
                                      for c in counters):
                    reasons.append("serial batch below 95% performance-core time")
            summary.append(dict(mode=mode, workers=width, usage=aggregate(counters), reasons=reasons,
                                spread_percent=100 * span / middle,
                                seconds=summarize([r["seconds"] for r in sample]),
                                runs_per_minute=summarize([r["runs_per_minute"] for r in sample])))
    return summary


def run(binary: Path, work: Path, repeats: int, quick: bool = False, strict: bool = False):
    if repeats < 1:
        raise ValueError("repeats must be positive")
    binary, work = Path(binary).resolve(), Path(work).resolve()
    work.mkdir(parents=True, exist_ok=True)
    trials, prior = [], []
    with tempfile.TemporaryDirectory(dir=work) as temp:
        folder = Path(temp)
        for mode in MODES:
            (folder / (mode + ".cir")).write_text(deck(mode == "sweep", quick))
        # One warm-up batch in each mode. Check every row against the closed
        # form once, then compare every bit of every batch with those rows.
        _, reference, _ = batch(binary, folder, "sweep", 1, None)
        batch(binary, folder, "processes", 1, reference)

        def measure(widths):
            for i, mode, width in schedule(repeats):
                if width in widths:
                    seconds, _, usage = batch(binary, folder, mode, width, reference)
                    trials.append(dict(round=i, mode=mode, workers=width, seconds=seconds, usage=usage,
                                       runs_per_minute=60 * COUNT / seconds))

        measure(WIDTHS)
        summary = settings(trials, strict)
        retry = {r["workers"] for r in summary if r["reasons"]}
        if retry:
            # Repeat the pair once. Never mix initial and replacement samples.
            prior = [r for r in trials if r["workers"] in retry]
            trials = [r for r in trials if r["workers"] not in retry]
            measure(retry)
            summary = settings(trials, strict)
    return dict(quick=quick, strict=strict, prior_trials=prior, seeds=COUNT, repeats=repeats, cases=reference,
                deck=deck(True, quick), max_abs_error_v=max(x["max_abs_error_v"] for x in reference),
                limit_v=LIMIT, trials=trials, summary=summary)


def render(data):
    rows = [f"RC settling for {data['seeds']} Monte Carlo seeds, {data['repeats']} timed batches per setting",
            "One .step sweep vs a rolling pool of independent one-thread processes on the same R and C draws.",
            "Wall time includes launch, input and waveform output. One serial warm-up per mode.",
            f"All saved times and voltages match bit for bit. Worst RC error {data['max_abs_error_v'] * 1e6:.4g} µV.",
            "mode       workers   seconds (min / median / max)   runs/min (min / median / max)   P CPU %   E CPU %"]
    if data["quick"]:
        rows.insert(0, "Smoke test at reduced resolution. Exclude from performance comparisons.")
    for row in data["summary"]:
        if row.get("reasons"):
            rows.append(f"{row['mode']:<10} {row['workers']:>7}   out of spec — " + ", ".join(row["reasons"]))
            continue
        t, rate = row["seconds"], row["runs_per_minute"]
        share = row["usage"]["p_percent"]
        pct = "n/a       n/a" if share is None else f"{share:6.1f}    {100 - share:6.1f}"
        rows.append(f"{row['mode']:<10} {row['workers']:>7}   {t['min']:7.4f} / {t['median']:7.4f} / {t['max']:7.4f}"
                    f"   {rate['min']:8.1f} / {rate['median']:8.1f} / {rate['max']:8.1f}   {pct:>6}")
    rows.append("P and E are solver CPU time shares on performance and efficiency cores, including start-up and I/O.")
    rows.append("Median throughput at 16 workers compared with 12 (includes scheduling effects)")
    for mode in MODES:
        rates = {r["workers"]: r["runs_per_minute"]["median"] for r in data["summary"]
                 if r["mode"] == mode and not r.get("reasons")}
        ratio = f"{rates[16] / rates[12]:.3f}x" if 12 in rates and 16 in rates else "withheld"
        rows.append(f"  {mode} {ratio}")
    return "\n".join(rows)
