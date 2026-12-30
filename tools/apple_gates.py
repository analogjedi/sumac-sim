# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Predeclared eligibility checks for an Apple silicon measurement session."""
from decimal import Decimal
import statistics

import apple_host as host
import apple_pairs as pairs


IDLE_POLICY = {"up_to_4": 85, "above_4": 95, "seconds": 10}
WIDE_GROUPS = {"scaling", "throughput", "default"}
WIDE_REASON = "less than 95% idle before a setting above four workers"


def wide_allowed(group):
    return (group["idle"][-1]["idle_percent"] or 0) >= IDLE_POLICY["above_4"]


def batch_data(group):
    """Apply the width limit to a display copy, preserving the original attempts."""
    data = group["data"]
    if wide_allowed(group):
        return data
    rows = [dict(row, reasons=row["reasons"] + ([WIDE_REASON] if row["workers"] > 4 else []))
            for row in data["summary"]]
    return dict(data, summary=rows)


def idle(sample=None, wide=False):
    take = sample or host.idle_window
    samples = []
    for _ in range(12):
        host.require_time(10)
        row = take(10)
        samples.append(row)
        # Give a wide setting the first minute to find 95% idle. In the
        # second minute admit the narrow subset and label wider trials diagnostic.
        target = IDLE_POLICY["above_4" if wide and len(samples) <= 6 else "up_to_4"]
        if (row["idle_percent"] or 0) >= target and row["elapsed_s"] >= 10:
            break
    return samples


def health(machine):
    issues = []
    if machine["arch"] != "arm64" or not machine["p_cores"]:
        issues.append("native Apple silicon host unconfirmed")
    if machine["ac"] is not True or machine["low_power"] is not False:
        issues.append("AC power with low-power mode off unconfirmed")
    if machine["thermal"] != "nominal":
        issues.append("thermal state " + str(machine["thermal"]))
    return issues


def gate(bench):
    # Same program and input every time. Check the numerical answer as well.
    return [bench.once("ring31", 1e-4, "sumac", 1, index) for index in range(3)]


def cpu_ok(r):
    cpu = r["cpu"]
    serial = r["threads"] == 1 or (r["threads"] is None and r["case"] != "adder_1000")
    return cpu["available"] and (not serial or cpu["p_percent"] >= 95)


def problems(group, fastest):
    issues = []
    last = group["idle"][-1]
    if (last["idle_percent"] or 0) < IDLE_POLICY["up_to_4"] or last["elapsed_s"] < 10:
        issues.append("no final 10 s interval with 85% idle")
    if group.get("failure"):
        issues.append(group["failure"])
    for moment in ("before", "after"):
        if moment in group:
            issues += health(group[moment])
    gates = [group.get(side, []) for side in ("gate_before", "gate_after")]
    if not all(len(g) == 3 for g in gates):
        return issues + ["incomplete timing controls"]
    rows = gates[0] + gates[1]
    if not all(map(cpu_ok, rows)):
        issues.append("control below 95% performance-core time")
    med = [statistics.median(r["analysis_s"] for r in g) for g in gates]
    if Decimal(str(max(med))) > Decimal("1.03") * Decimal(str(min(med))):
        issues.append("control medians drifted over 3%")
    if Decimal(str(max(med))) > Decimal("1.03") * Decimal(str(fastest)):
        issues.append("control over 3% slower than session best")
    if len({r["wave_sha256"] for r in rows}) != 1:
        issues.append("control waveform changed")
    return sorted(set(issues))


def evaluate(report):
    """Re-evaluate early groups when a later observation sets a new fastest gate."""
    groups = report["groups"]
    medians = [statistics.median(r["analysis_s"] for r in g[k]) for g in groups
               for k in ("gate_before", "gate_after") if len(g.get(k, [])) == 3]
    fastest = min(medians, default=None)
    report["best_control_s"] = fastest
    gates = [r["wave_sha256"] for g in groups for k in ("gate_before", "gate_after") for r in g.get(k, [])]
    for g in groups:
        issues = problems(g, fastest)
        if len(set(gates)) > 1:
            issues.append("control waveform inconsistent across groups")
        if report["mode"] != "measure":
            issues.append("diagnostic session")
        g["reasons"] = issues


def reasons(rows):
    """Single-thread placement is a per-run limit, never an average."""
    issues = []
    for (_, _, name, width), samples in pairs.grouped(rows).items():
        label = f"{name} {width or 'default'}"
        if samples["waveform_count"] != 1:
            issues.append(label + " waveform changed")
        lo, mid, hi = [Decimal(str(samples[k])) for k in ("min_s", "median_s", "max_s")]
        if hi - lo >= Decimal("0.05") * mid:
            issues.append(label + " spread at least 5%")
    if not all(map(cpu_ok, rows)):
        issues.append("missing CPU counters or a serial run below 95% P time")
    return issues


def series(bench, kind, repeats, emit, quick=False, strict=True):
    """Keep the discarded first set whenever a set is repeated.

    A paired test retries both programs. A scaling test retries the affected
    rung, preserving the serial reference and every earlier observation.
    """
    if kind == "scaling":
        names = ["chain100"] if quick else [f"chain{n}" for n in pairs.SIZES] + ["adder_1000"]
        widths = [1, 2] if quick else list(pairs.WIDTHS)
        variants = [("sumac", w) for w in widths]
    else:
        names = ["opamp_step"] if quick else pairs.wp.TRANSIENT
        variants = [("sumac", 1), ("sumac", None) if kind == "default" else ("ngspice", 1)]
    tol = float(kind) if kind not in ("default", "scaling") else 1e-3
    cells = []
    for j, name in enumerate(names):
        cell = dict(case=name, reltol=tol, attempts=[])
        cells.append(cell)
        redo = variants
        for attempt in range(2 if strict else 1):
            rows = []
            cell["attempts"].append(rows)
            for i in range(repeats):
                for who, width in pairs.order(redo, i+j+attempt):
                    row = bench.once(name, tol, who, width, i)
                    rows.append(row)
                    print(kind, name, who, width, attempt+1, i+1, row["analysis_s"], flush=True)
                    emit(cells)
            if kind != "scaling":
                redo = variants if reasons(rows) else []
            else:
                redo = [(who, w) for who, w in redo if reasons([r for r in rows if r["threads"] == w])]
            if not redo:
                break
        all_rows = [r for seq in cell["attempts"] for r in seq]
        pairs.check_bits(all_rows)
        if kind != "scaling":
            cell["reasons"] = reasons(rows)
        else:
            cell["rungs"] = {}
            for _, width in variants:
                group = latest(cell, width)
                cell["rungs"][str(width)] = reasons(group)
        emit(cells)
    return cells


def latest(cell, width):
    for rows in reversed(cell["attempts"]):
        samples = [r for r in rows if r["threads"] == width]
        if samples:
            return samples
    raise ValueError("missing rung")


def accepted(group):
    """Exclude failed pairs, and comparisons with a failed denominator."""
    result, excluded = [], []
    if group["reasons"]:
        return [], group["reasons"]
    for cell in group["data"]:
        name = cell["case"]
        if "rungs" in cell:
            if cell["rungs"]["1"]:
                excluded.append(name + " serial reference: " + ", ".join(cell["rungs"]["1"]))
                continue
            for w, why in cell["rungs"].items():
                if int(w) > 4 and not wide_allowed(group):
                    excluded.append(f"{name} ×{w}: " + WIDE_REASON)
                elif why:
                    excluded.append(f"{name} ×{w}: " + ", ".join(why))
                else:
                    result += latest(cell, int(w))
        elif group["name"] == "default" and name == "adder_1000" and not wide_allowed(group):
            excluded.append(name + " auto: " + WIDE_REASON)
        elif cell["reasons"]:
            excluded.append(name + ": " + ", ".join(cell["reasons"]))
        else:
            result += cell["attempts"][-1]
    return result, excluded
