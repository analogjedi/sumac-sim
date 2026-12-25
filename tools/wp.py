#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Work-precision yardstick for Sumac experiments.

Runs each benchmark case with each variant of the sumac command at several
tolerances, measures the TRUE error against the converged reference, and
reports the solver time needed to reach a given true error.  That, not speed
at equal option settings, is the number that decides an experiment.

    python3 tools/wp.py --work DIR [--cases a,b,..] [--reltols 1e-2,1e-3,1e-4,1e-5] [--steps 1,4]
          [--repeats 3] [--threads 1] [--timeout 600] [--out FILE.json]
          [--ngspice] NAME=EXE[,ENV=VALUE...] [NAME=EXE...]

--steps lists largest time steps as multiples of the netlist's print step; 1 is
each simulator's own rule.  As in the tables of referee.py, the result is, for
each target error, the shortest analysis time among the settings tried that
reached it.  Allow steps above 1 when a method is meant to take long steps.

The first variant is the baseline.  ENV=VALUE pairs are put in the environment
of that variant's runs only, so one binary can serve several variants.
--ngspice adds ngspice 47 as a variant (its analysis time excludes its 5 s
library load).  Runs of the variants are interleaved, repeated, and the median
time is used; the machine's load average is recorded, because it is shared.

Run it as python3 tools/wp.py.  It uses tests/referee of this repository, with
its references; override with --referee.  The SKY130 kit, ngspice and Xyce are
looked for under --root, or SUMAC_REFEREE_ROOT, or else in the folder that holds
this repository, as tools/check does.  Nothing
outside --work is written.
"""
import argparse, json, os, statistics, sys
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
REFEREE = HERE.parent / "tests" / "referee"
TRANSIENT = ["ring31", "strongarm", "dickson", "buck", "sc_integrator", "chargepump_pll",
             "opamp_step", "bandgap_startup", "adder_1000"]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--work", required=True)
    ap.add_argument("--cases", default=",".join(TRANSIENT))
    ap.add_argument("--reltols", default="1e-2,1e-3,1e-4,1e-5")
    ap.add_argument("--steps", default="1")
    ap.add_argument("--repeats", type=int, default=3)
    ap.add_argument("--threads", type=int, default=1)
    ap.add_argument("--timeout", type=float, default=600)
    ap.add_argument("--out")
    ap.add_argument("--ngspice", action="store_true")
    ap.add_argument("--referee", default=str(REFEREE))
    ap.add_argument("--root", default=os.environ.get("SUMAC_REFEREE_ROOT") or HERE.parent.parent,
                    help="folder holding deps/ (the SKY130 kit) and install/ (ngspice, Xyce); "
                         "default: SUMAC_REFEREE_ROOT, or the folder that holds the repository")
    ap.add_argument("variants", nargs="*")
    a = ap.parse_args()

    work = Path(a.work).resolve()
    work.mkdir(parents=True, exist_ok=True)
    os.environ["SUMAC_REFEREE_ROOT"] = str(Path(a.root).resolve())
    os.environ["SUMAC_REFEREE_WORK"] = str(work / "_work")
    sys.path.insert(0, a.referee)
    import cases, referee, simulators as sim

    variants = []
    for v in a.variants:
        name, _, rest = v.partition("=")
        exe, *env = rest.split(",")
        if not Path(exe).exists():
            sys.exit(f"{name}: no such file {exe}")
        variants.append((name, str(Path(exe).resolve()), dict(e.split("=", 1) for e in env)))
    if a.ngspice:
        variants.append(("ngspice", None, {}))
    if not variants:
        sys.exit("give at least one NAME=EXE, or --ngspice")

    byname = {c.name: c for c in cases.CASES}
    reltols = [float(x) for x in a.reltols.split(",")]
    mults = [float(x) for x in a.steps.split(",")]
    load0 = os.getloadavg()
    report = {"load_start": load0, "threads": a.threads, "repeats": a.repeats, "cases": {}}
    print(f"load average at start {load0[0]:.1f}; {a.repeats} repeats, median time; threads {a.threads}", flush=True)

    unmeasured = []
    for cname in a.cases.split(","):
        case = byname[cname]
        try:
            ref = referee.load_reference(case, "comb")
        except Exception as e:
            print(f"{cname}: no reference: {' '.join(str(e).split())[:120]}", flush=True)
            unmeasured.append(cname)
            continue
        rows = {}
        for reltol, mult in [(r, m) for r in reltols for m in mults]:
            limit = None if mult == 1 else mult * sim.print_step(case)
            for rep in range(a.repeats):
                for name, exe, env in variants:          # interleaved on purpose
                    key = (name, reltol, mult)
                    row = rows.setdefault(key, {"times": [], "walls": [], "error": None, "worst": None, "fail": None})
                    if row["fail"]:
                        continue
                    if exe is None:
                        s = sim.Settings(sim="ngspice", lib="comb", reltol=reltol, max_step=limit, build="std", threads=a.threads)
                    else:
                        s = sim.Settings(sim="sumac", lib="comb", reltol=reltol, max_step=limit, sumac=exe, threads=a.threads)
                    saved = {k: os.environ.get(k) for k in env}
                    os.environ.update(env)
                    try:
                        r = sim.run(case, s, work / f"{cname}-{name}-{reltol:g}-{mult:g}", timeout=a.timeout)
                        c = referee.compare(case, r, ref)
                        st = r.stats
                        row["times"].append(st.get("analysis_s", float("nan")))
                        row["walls"].append(st.get("wall_s", float("nan")))
                        row.update(error=c["error"], worst=c["worst"], steps=st.get("accepted"),
                                   rejected=st.get("rejected"), evals=st.get("evaluations"),
                                   unknowns=st.get("unknowns"))
                    except Exception as e:
                        row["fail"] = " ".join(str(e).split())[:300]
                    finally:
                        for k, v in saved.items():
                            if v is None:
                                os.environ.pop(k, None)
                            else:
                                os.environ[k] = v
        out = {}
        for (name, reltol, mult), row in rows.items():
            if row["fail"]:
                print(f"{cname:16} {name:12} reltol {reltol:7.0e} step x{mult:g}: FAILED {row['fail']}", flush=True)
                out.setdefault(name, []).append({"reltol": reltol, "step": mult, "failed": row["fail"]})
                continue
            t = statistics.median(row["times"])
            print(f"{cname:16} {name:12} reltol {reltol:7.0e} step x{mult:<4g}: true error {row['error']:.2e} ({row['worst']:<20}) "
                  f"time {t:9.4f} s (min {min(row['times']):.4f})  steps {row.get('steps')}  rejected {row.get('rejected')}  "
                  f"evaluations {row.get('evals')}", flush=True)
            out.setdefault(name, []).append({"reltol": reltol, "step": mult, "error": row["error"], "worst": row["worst"],
                                              "time_s": t, "times": row["times"], "steps": row.get("steps"),
                                              "rejected": row.get("rejected"), "evaluations": row.get("evals"),
                                              "unknowns": row.get("unknowns"), "wall_s": statistics.median(row["walls"])})
        report["cases"][cname] = out
        if all(row["fail"] for row in rows.values()):
            unmeasured.append(cname)
        base = variants[0][0]
        for name, _, _ in variants[1:]:
            line = equal_error(out.get(base, []), out.get(name, []))
            print(f"{cname:16} {base} time / {name} time at equal true error: {line}", flush=True)
            report["cases"][cname][f"ratio:{base}/{name}"] = line
    report["load_end"] = os.getloadavg()
    print(f"load average at end {report['load_end'][0]:.1f}", flush=True)
    if a.out:
        Path(a.out).write_text(json.dumps(report, indent=1))
    if unmeasured:
        # A comparison that measured nothing must not look like one that found no difference.
        sys.exit(f"nothing was measured for: {', '.join(unmeasured)}")


TARGETS = (3e-2, 1e-2, 3e-3, 1e-3, 3e-4)


def best(points, target):
    """Shortest time among the settings that reached `target`, as the tables of referee.py do."""
    times = [p["time_s"] for p in points if "error" in p and p["error"] <= target]
    return min(times) if times else None


def equal_error(base, other):
    """base_time / other_time for each target error.  Above 1 means `other` is faster."""
    parts = []
    for target in TARGETS:
        tb, to = best(base, target), best(other, target)
        if tb and to:
            parts.append(f"{tb / to:.2f}x at <={target:g}")
        elif tb or to:
            parts.append(f"only {'baseline' if tb else 'other'} reaches <={target:g}")
    return ", ".join(parts) if parts else "neither reaches any target"


if __name__ == "__main__":
    main()
