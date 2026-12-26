#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Print the table of RESULTS.md from the results.json that run.py wrote.

    python3 -I tests/corpus/report.py WORK/results.json [WORK/results-ID.json ...]

A row of a later file replaces the row of the same name: that is how the
testbenches that were run again by name, with a longer time limit, get in.
"""

import json
import sys

SHORT = {"differs, ngspice with itself too": "differs (ng too)",
         "refuses or fails": "Sumac fails", "harness refuses": "harness refuses"}


def size(value):
    return "-" if value is None else f"{value:.1g}"


def error(run, key="far"):
    return size(run.get("error", {}).get(key, {}).get("value"))


def seconds(run):
    if not run:
        return "-"
    if run["status"] == "ok":
        return f"{run['seconds']:.2f}"
    return "limit" if run["status"] == "timeout" else "fail"


def main():
    rows = {}
    for name in sys.argv[1:]:
        with open(name) as f:
            rows.update((r["id"], r) for r in json.load(f))
    results = rows.values()
    three = any("old" in r.get("runs", {}) for r in results)
    print("| testbench | analysis | class | V err, default | V err, 1e-5 | V err, ngspice with itself "
          "| V err, Sumac with itself | I err, default | I err, 1e-5 | I err, ngspice with itself "
          "| ngspice s | Sumac s |" + three * " old engine s |")
    print("|" + (12 + three) * "---|")
    doubtful, astray = [], []
    for r in results:
        runs = r.get("runs", {})
        ng, fu, fu5, old = (runs.get(k, {}) for k in ("ng", "fu", "fu5", "old"))
        label = SHORT.get(r["class"], r["class"])
        if r.get("free") == 0 and r["class"].startswith(("agrees", "differs")):
            label += ", by currents"      # voltage sources hold every node that was compared
        points = [runs.get(k, {}).get("substituted", 0) for k in ("ng", "ng5")]
        if any(points) and r["analysis"].startswith("tran"):
            label += " ‡"
            astray.append(f"{r['id']} ({'both' if all(points) else 'default' if points[0] else '1e-5'})")
        elif any(points):
            label += " †"
            doubtful.append(f"{r['id']} ({max(points)})")
        print(f"| {r['id']} | {r.get('analysis', '-').split()[0]} | {label} "
              f"| {error(fu)} | {error(fu5)} | {error(ng)} | {size(fu.get('itself', {}).get('value'))} "
              f"| {error(fu, 'far_current')} | {error(fu5, 'far_current')} | {error(ng, 'far_current')} "
              f"| {seconds(ng)} | {seconds(fu)} |" + three * f" {seconds(old)} |")
    if doubtful:
        print("\n† ngspice could not solve some operating points and gave the end of a short transient "
              "instead, in which the sources have their time-zero values. Its result is no reference at "
              "those points (their number, in the run that has more): " + ", ".join(doubtful) + ".")
    if astray:
        print("\n‡ ngspice found no operating point and began the transient at the end of a short artificial one, "
              "at the tolerance named here. The reference is its other run, if that one found an operating point: "
              + ", ".join(astray) + ".")


if __name__ == "__main__":
    main()
