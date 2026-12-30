# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Paired analysis timers and a thread ladder, sharing the work-precision referee."""
from array import array
from hashlib import sha256
from pathlib import Path
from statistics import median
import json
import math
import os
import subprocess
import sys
import time

import apple_host
import wp

TOLS = (1e-3, 1e-2, 1e-4)
WIDTHS = (1, 2, 4, 8, 12)
SIZES = (100, 200, 400, 800)


def configure(root, work):
    """Use a shared read-only kit, with all transformed files below work."""
    sys.path.insert(0, str(wp.REFEREE))
    import cases, referee, simulators
    # Same driver works in a source export with a different package name.
    name, = [key for key in simulators.Settings.__annotations__ if hasattr(simulators, "find_" + key)]
    simulators.ROOT = root
    simulators.WORK = work / "models"
    simulators.PDK = root / "deps/open_pdks-sky130A/sky130A/libs.tech"
    simulators.NGSPICE["std"] = root / "install/ngspice/bin/ngspice"
    return name, cases, referee, simulators


def ring(template, size):
    """Four MOS in the NAND and two in each inverter. Odd total stage count."""
    if size < 8 or size % 4:
        raise ValueError("need an odd-stage ring")
    stages = size // 2 - 1
    prefix = template.split("\nX1 n1 n2 vdd inv\n")[0]
    if prefix == template or prefix.count("Xa n31 en n1 vdd nand") != 1:
        raise ValueError("ring31 fixture changed")
    lines = [f"* {size} transistors, {stages} stages",
             prefix[prefix.index(".lib"):].replace("Xa n31 ", f"Xa n{stages} ")]
    lines.extend(f"X{i} n{i} n{i+1} vdd inv" for i in range(1, stages))
    lines.extend([".tran 10p 20n", ".end", ""])
    return "\n".join(lines)


def wave_hash(result):
    digest = sha256()
    for key, values in [("time", result.axis), *sorted(result.data.items())]:
        digest.update(f"{key} {len(values)}\n".encode())
        a = array("d", values)
        if sys.byteorder != "little":
            a.byteswap()
        digest.update(a.tobytes())
    return digest.hexdigest()


def order(names, index):
    # AB then BA. For the ladder rotate the starting width on every repeat.
    i = index % len(names)
    return names[i:] + names[:i]


def summary(rows):
    t = [r["analysis_s"] for r in rows]
    if not all(math.isfinite(x) and x > 0 for x in t):
        raise ValueError("missing or invalid analysis time")
    use = [r["cpu"] for r in rows]
    ticks = sum(u["cpu_ticks"] for u in use) if all(u["available"] for u in use) else 0
    return dict(n=len(t), median_s=median(t), min_s=min(t), max_s=max(t),
                over_min_pct=100*(median(t)/min(t)-1),
                spread_pct=100*(max(t)-min(t))/median(t),
                p_pct=100*sum(u["p_ticks"] for u in use)/ticks if ticks else None,
                worst_error=max((r["error"] for r in rows if "error" in r), default=None),
                waveform_count=len({r["wave_sha256"] for r in rows}))


class Bench:
    def __init__(self, binary, root, work, timeout=300):
        self.binary, self.work, self.timeout = binary, work, timeout
        self.engine, self.cases, self.referee, self.sim = configure(root, work)
        self.byname = {c.name: c for c in self.cases.CASES}
        self.refs = {}
        for name in wp.TRANSIENT:
            self.refs[name] = self.referee.load_reference(self.byname[name], "comb")
        for size in SIZES:
            n = size // 2 - 1
            case = self.cases.Case(f"chain{size}", [self.cases.Probe(f"n{n}")])
            text = ring(self.byname["ring31"].text(), size)
            case.text = lambda text=text: text
            self.byname[case.name] = case

    def once(self, name, reltol, who, threads, index):
        apple_host.require_time()
        case = self.byname[name]
        ng = who == "ngspice"
        if ng and threads != 1:
            raise ValueError("paired ngspice must be single threaded")
        args = {} if ng else {self.engine: str(self.binary)}
        settings = self.sim.Settings("ngspice" if ng else self.engine, lib="comb",
                                     reltol=reltol, threads=threads or 1, **args)
        observed = {}

        def execute(command, cwd, timeout, threads_arg):
            # Keep model parsing and raw-file I/O outside the analysis timer.
            env = dict(os.environ, OMP_NUM_THREADS=str(threads_arg))
            if threads is None:
                at = command.index("--threads")
                del command[at:at+2]
                env.pop("OMP_NUM_THREADS", None)
            with (Path(cwd) / "log.txt").open("w+b") as f:
                start = time.perf_counter()
                p = subprocess.Popen(command, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                                     stdout=f, stderr=subprocess.STDOUT)
                cpu = apple_host.wait_usage(p, timeout)
                wall = time.perf_counter() - start
                f.seek(0)
                log = f.read().decode("utf-8", "replace")
            if cpu["returncode"] != 0:
                raise RuntimeError(f"{who} failed on {name}, see its process log")
            observed["cpu"] = cpu
            observed["warnings"] = sum(line.lower().startswith("warning") for line in log.splitlines())
            return cpu["returncode"], log, wall

        folder = self.work / "pairs" / f"{name}-{who}-{reltol:g}-{threads or 'auto'}"
        # The referee is serial here. Restore its regular launcher even on failure.
        prior = self.sim._execute
        try:
            self.sim._execute = execute
            result = self.sim.run(case, settings, folder, timeout=self.timeout)
        finally:
            self.sim._execute = prior
        axis = result.axis
        if (not all(map(math.isfinite, axis)) or any(b <= a for a, b in zip(axis, axis[1:]))
                or len(axis) < 2):
            raise ValueError(f"invalid time axis on {name}")
        row = dict(case=name, reltol=reltol, simulator=who, threads=threads, repeat=index,
                   wave_sha256=wave_hash(result), **result.stats, **observed)
        if name in self.refs:
            c = self.referee.compare(case, result, self.refs[name])
            if not math.isfinite(c["error"]) or c["problem"]:
                raise ValueError(f"{name} comparison failed: {c['problem']}")
            row.update(error=c["error"], worst=c["worst"], errors=c["items"],
                       circuit=self.refs[name]["circuit"])
        else:
            v, = result.data.values()
            if max(v) < 1.6 or min(v) > 0.2:
                raise ValueError(f"{name} did not switch")
            row["swing_v"] = max(v)-min(v)
            row["devices"] = json.loads((folder / "stats.json").read_text())["devices"]
            if row["devices"] != int(name[len("chain"):])+2:
                raise ValueError("unexpected transistor count or missing source")
        return row


def grouped(rows):
    cells = {}
    for row in rows:
        key = (row["case"], row["reltol"], row["simulator"], row["threads"])
        cells.setdefault(key, []).append(row)
    return {k: summary(v) for k, v in cells.items()}


def check_bits(rows):
    baseline = {}
    for r in rows:
        k = r["case"], r["reltol"], r["simulator"]
        if baseline.setdefault(k, r["wave_sha256"]) != r["wave_sha256"]:
            raise ValueError(f"inconsistent waveform on {k}")


def render(rows):
    check_bits(rows)
    cells = grouped(rows)
    out = ["Circuit          tol     solver   threads   n     min ms   median ms     max ms  med/min-1    span%   P CPU%   E CPU%     err %   t/t1"]
    for key in sorted(cells, key=lambda k:(k[0], -k[1], k[2], k[3] or 99)):
        name, tol, who, width = key
        r = cells[key]
        ref = cells.get((name, tol, "ngspice", 1)) or cells.get((name, tol, "sumac", 1))
        percent = lambda v: f"{v:8.4g}" if v is not None else "      --"
        error = r["worst_error"]
        out.append(f"{name:16} {tol:.0e}  {who:8} {str(width or 'default'):>7} {r['n']:3} "
                   f"{r['min_s']*1e3:10.4f} {r['median_s']*1e3:11.4f} {r['max_s']*1e3:10.4f} "
                   f"{r['over_min_pct']:8.2f}% {r['spread_pct']:7.2f} {percent(r['p_pct'])} {percent(100-r['p_pct'] if r['p_pct'] is not None else None)} {percent(100*error if error is not None else None)} "
                   f"{r['median_s']/ref['median_s']:6.3f}")
    out.append("t/t1 uses ngspice 47 in the paired test and one Sumac thread in the scaling tests.")
    out.append("Span is (max − min) / median as a percentage.")
    out.append("P and E show the shares of whole-process CPU time on performance and efficiency cores.")
    out.append("Error is the referee's largest scaled discrepancy. The extra rings check switching and identical waveforms across widths only.")
    return "\n".join(out)
