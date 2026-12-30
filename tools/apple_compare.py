# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Compare independent sessions. The common set is the intersection, never the faster trial."""
from datetime import datetime

import apple_gates as gates
import apple_pairs as pairs
from apple_verify import require, verify


def cells(group):
    """Map stable IDs to numerator, denominator, and two waveform signatures.

    Pair times are Sumac/ngspice. Scaling is serial/parallel time. Throughput
    uses the inverse wall time so a higher factor also means a speedup.
    """
    if group["reasons"]:
        return {}
    data = group["data"]
    name = group["name"]
    out = {}
    if name == "extra":
        for key, c in data["cases"].items():
            if c["reasons"] or "failed" in c["reference"]:
                continue
            a, b = (c["summary"][solver] for solver in ("sumac", "ngspice"))
            out[key] = a["median_s"], b["median_s"], (a["wave_sha256"], b["wave_sha256"])
        return out
    if name == "throughput":
        data = gates.batch_data(group)
        times = {(r["mode"], r["workers"]): r["seconds"]["median"]
                 for r in data["summary"] if not r["reasons"]}
        for (mode, w), t in times.items():
            for base in ([1, 12] if w == 16 else [1]):
                if (mode, base) in times and w != base:
                    out[f"{mode} {w}/{base}"] = times[mode, base], t, data["cases"]
        return out
    rows, _ = gates.accepted(group)
    stats = pairs.grouped(rows)
    waves = {(r["case"], r["simulator"], r["threads"]): r["wave_sha256"] for r in rows}
    for (case, tol, who, width), s in stats.items():
        if who != "sumac":
            continue
        if name in ("scaling", "default"):
            if width == 1:
                continue
            first, second = ("sumac", 1), (who, width)
            key = f"{case} {width or 'auto'}/1"
        else:
            first, second = (who, width), ("ngspice", 1)
            key = case
        out[key] = (stats[case, tol, first[0], first[1]]["median_s"], stats[case, tol, second[0], second[1]]["median_s"],
                    (waves[case, first[0], first[1]], waves[case, second[0], second[1]]))
    return out


def compare(a, b):
    for report in (a, b):
        verify(report)
        require(report["mode"] == "measure", "diagnostic session")
        gates.evaluate(report)
    require(datetime.fromisoformat(a["ended"]) <= datetime.fromisoformat(b["start"]["utc"])
            and a["start"]["utc"] != b["start"]["utc"], "need separate sessions in time order")
    for field in ("bits", "build", "repeats"):
        require(a[field] == b[field], "different " + field)
    for field in ("arch", "model", "macos", "p_cores", "e_cores", "power_mode"):
        require(a["start"].get(field) == b["start"].get(field), "different host " + field)
    ga, gb = [{g["name"]: g for g in r["groups"]} for r in (a, b)]
    lines = ["Independent repeat on " + a["start"]["model"],
             "First session " + a["start"]["utc"] + " · second " + b["start"]["utc"],
             "Both sessions must qualify independently. Medians stay separate.",
             "Paired and extra rows show Sumac / ngspice time. Below 1 means Sumac was faster.",
             "Scaling, default and throughput show speedup over the named baseline. Above 1 is a gain.",
             "Drift is the larger of the two changes in median seconds, relative to the smaller median.",
             "Stable requires at most 5% drift and agreement about the faster side. The full tables give errors."]
    for name in dict.fromkeys(a["requested"] + b["requested"]):
        lines += ["", "## " + name]
        if name not in ga or name not in gb:
            lines.append("Not run in both sessions.")
            continue
        x, y = cells(ga[name]), cells(gb[name])
        common = sorted(x.keys() & y.keys())
        lines.append(f"Common comparisons {len(common)}. Eligible in first {len(x)}, second {len(y)}.")
        if not common:
            continue
        lines.append("case                      first     second    drift      stable")
        stable = []
        for k in common:
            left, right, bits = x[k]
            left2, right2, bits2 = y[k]
            require(bits == bits2, "waveform changed between sessions for " + k)
            drift = max(max(m, n) / min(m, n) - 1 for m, n in ((left, left2), (right, right2)))
            r, s = left / right, left2 / right2
            ok = drift <= .05 + 1e-12 and (r-1)*(s-1) > 0
            if ok:
                stable.append((r, s))
            lines.append(f"{k:24} {r:7.3f}x   {s:7.3f}x   {100*drift:6.2f}%    {'yes' if ok else 'no'}")
        lines.append(f"Stable comparisons {len(stable)} of {len(common)}.")
        if stable and name not in ("scaling", "default", "throughput"):
            wins = sum(r < 1 for r, _ in stable)
            lines.append(f"Lower median time on the stable subset, Sumac {wins}, ngspice {len(stable)-wins}.")
            ratios = [r for row in stable for r in row]
            lines.append(f"Range of stable time ratios over both sessions {min(ratios):.3f} to {max(ratios):.3f}.")
    return "\n".join(lines) + "\n"
