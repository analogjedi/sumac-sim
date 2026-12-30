# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Cross-check a completed measurement session before making a table."""
from collections import Counter
import math

import apple_concurrency as batch
import apple_extra as extra
import apple_gates as gates
import apple_pairs as pairs


def require(ok, what):
    if not ok:
        raise ValueError("inconsistent benchmark data: " + what)


def check_cells(kind, data, repeats):
    ladder = kind == "scaling"
    names = [f"chain{n}" for n in pairs.SIZES] + ["adder_1000"] if ladder else pairs.wp.TRANSIENT
    require([c["case"] for c in data] == names, kind + " case list")
    tol = 1e-3 if ladder or kind == "default" else float(kind)
    for c in data:
        attempts = c["attempts"]
        require(1 <= len(attempts) <= 2 and c["reltol"] == tol, "attempts or tolerance")
        variants = ([("sumac", w) for w in pairs.WIDTHS] if ladder else
                    [("sumac", 1), ("sumac", None) if kind == "default" else ("ngspice", 1)])
        for i, rows in enumerate(attempts):
            keys = [(r["simulator"], r["threads"], r["repeat"]) for r in rows]
            require(all(r["case"] == c["case"] and r["reltol"] == tol for r in rows), "row settings")
            expected = [(s, w, n) for s, w in variants for n in range(repeats)]
            require(Counter(keys) == Counter(expected), "missing, extra or duplicate trial")
            for row in rows:
                if "errors" in row:
                    require(max(row["errors"].values()) == row["error"], "reported error")
                else:
                    require(row["case"].startswith("chain"), "no reference")
            if ladder:
                variants = [(s, w) for s, w in variants if gates.reasons([r for r in rows if r["threads"] == w])]
            elif not gates.reasons(rows):
                variants = []
            require((i == 1) or bool(variants) == (len(attempts) == 2), "unexpected retry decision")
        pairs.check_bits([r for seq in attempts for r in seq])
        if ladder:
            require(c["rungs"] == {str(w): gates.reasons(gates.latest(c, w)) for w in pairs.WIDTHS},
                    "thread eligibility")
        else:
            require(c["reasons"] == gates.reasons(attempts[-1]), "pair eligibility")


def check_extra(data, repeats):
    require(data["strict"] and not data["quick"] and set(data["cases"]) == set(extra.DECKS), "extra inputs")
    require(data["inputs"]["decks"] == extra.DECKS, "extra circuit signatures")
    require(data["threads"] == 1 and data["repeats"] == repeats and data["reltol"] == 1e-3
            and data["reference_reltol"] == 1e-6 and data["reference_max_step_factor"] == .1,
            "extra settings")
    for name, c in data["cases"].items():
        ref = c["reference"]
        for check in (ref, c["cross_check"]):
            require("failed" in check or math.isfinite(check["value"]), "extra control")
        for prefix in (["prior_", ""] if "prior_trials" in c else [""]):
            trials = c[prefix+"trials"]
            require(len(trials) == repeats, "extra repeats")
            for pair in trials:
                require(set(pair) == {"sumac", "ngspice"}, "incomplete pair")
                for r in pair.values():
                    if "failed" in r:
                        continue
                    require(math.isfinite(r["analysis_s"]) and r["analysis_s"] > 0
                            and math.isfinite(r["value"]) and r["wave_sha256"], "extra trial")
                    if "failed" in ref:
                        continue
                    require(r["unit"] == ref["unit"], "different quantities")
                    delta = abs(r["value"] - ref["value"])
                    if name in extra.SAR:
                        require(delta == r["absolute_error_codes"], "extra SAR error")
                    elif ref["value"]:
                        require(100*delta/abs(ref["value"]) == r["relative_error_percent"], "extra error")
            summary = {k: extra._summary([p[k] for p in trials]) for k in ("sumac", "ngspice")}
            require(c[prefix+"summary"] == summary, "extra summary")
            reasons = extra._reasons(summary, True)
            require(c[prefix+"reasons"] == reasons, "extra eligibility")
            if prefix:
                require(bool(reasons), "retry of a passing pair")
        require(not c["reasons"] or "prior_trials" in c, "skipped retry")


def check_batch(data, repeats):
    require(data["strict"] and not data["quick"] and data["seeds"] == batch.COUNT, "batch inputs")
    trials = data["trials"]
    keys = [(r["round"], r["mode"], r["workers"]) for r in trials]
    require(Counter(keys) == Counter(batch.schedule(repeats)), "batch schedule")
    require(all(math.isclose(t["runs_per_minute"], 60 * batch.COUNT / t["seconds"]) for t in trials),
            "batch throughput")
    require(data["summary"] == batch.settings(trials, True), "batch summary")
    prior = data["prior_trials"]
    retry = {r["workers"] for r in prior}
    first = [t for t in trials if t["workers"] not in retry] + prior
    require(Counter((r["round"], r["mode"], r["workers"]) for r in first) == Counter(keys), "batch retry")
    require(retry == {r["workers"] for r in batch.settings(first, True) if r["reasons"]}, "batch eligibility")
    require(len(data["cases"]) == batch.COUNT and max(c["max_abs_error_v"] for c in data["cases"])
            == data["max_abs_error_v"] <= batch.LIMIT, "batch error")


def verify(report):
    require(report["format"] == 2 and report.get("ended"), "expected completed v2 session")
    require(report["idle_policy"] == gates.IDLE_POLICY, "different idle policy")
    require(report["mode"] in ("smoke", "measure"), "unknown session type")
    names = [g["name"] for g in report["groups"]]
    require(names + report["not_run"] == report["requested"] and len(set(names)) == len(names), "session groups")
    if report["mode"] == "smoke":
        return
    n = report["repeats"]
    require(all(name in ("1e-3", "1e-2", "1e-4", "default", "scaling", "extra", "throughput")
                for name in report["requested"]), "unknown group")
    require(n >= 3, "too few repeats")
    for g in report["groups"]:
        if g.get("failure"):
            continue
        require(g.get("after") and g.get("before"), "incomplete host record")
        for seq in (g["gate_before"], g["gate_after"]):
            require(len(seq) == 3 and all(r["case"] == "ring31" and r["threads"] == 1 and
                    r["simulator"] == "sumac" and r["reltol"] == 1e-4 for r in seq), "timing control")
            pairs.summary(seq)
        if g["name"] == "extra":
            require(g["data"]["inputs"]["binary_sha256"] == report["build"]["binary_sha256"]
                    and g["data"]["ngspice_sha256"] == report["build"]["ngspice_sha256"], "extra programs")
            check_extra(g["data"], n)
        elif g["name"] == "throughput":
            check_batch(g["data"], n)
        else:
            check_cells(g["name"], g["data"], n)
