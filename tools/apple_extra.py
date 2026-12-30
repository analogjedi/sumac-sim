# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""The thirteen extra transients selected in advance for their long run times.

Use tests/apple/decks for the original .cir templates. No circuit or model
is downloaded. Keep their SKY130 corner library, save lists and .tran cards
unchanged for both engines. Only the untimed check uses a smaller step.
"""
from bisect import bisect_right, bisect_left
import hashlib
import json
import math
import os
from pathlib import Path
import re
import statistics
import subprocess
import sys
import tempfile
import time

from apple_pairs import wave_hash

REFEREE = Path(__file__).resolve().parents[1] / "tests" / "referee"
sys.path.insert(0, str(REFEREE))
import rawfile
import simulators as sim
sys.path.pop(0)


# Pin the actual inputs. In particular, a similarly named deck with a control
# block must never be sent to a simulator as part of this test.
DECKS = {
    "lc_a": "9e23e2968be878b3db656462b8f1e4d3ca76c55b6878e2faa1db9acc5cf0335b",
    "lc_b": "68f03b5e95f32f14fd2be4bde00bfbc12545c5dd0b0a7f9608f45104dcefed64",
    "pierce": "3c651493c2f1a704fef295a934a04751bf13111739f5990f5e474c414d0e9256",
    "late_lc": "38614f7f3cdfc2a471d56b4bc0aea3f451e9181c470562f9588ae64871fcabd4",
    "gring_a": "86a174937476ec6bebcbf9a3694b6656d7b81d7e6282648d3ad61d336425c83d",
    "gring_c": "b0b7c34584d02d709efd2c746b557f2d8624ac7a6ea54e4551c48c449cae91ad",
    "sar_a": "07051375f5084f7dbe06c015441bfe7cec4d635593da8892e8dc50a5c7e11d1d",
    "sar_b": "9b1c0a94fdfa4ae235754e2487e6a8f03945311a608658cdff3cb1fbe14b4547",
    "code_0": "1ef52202b48cb70aee45d991202319e315337654e80d8dbe49aca4d8c8ffce10",
    "pll_a": "c4ef5e1e6980f3757e32aea2fe5c8eea078abfd0509325d36bce541dec0e79b4",
    "pll_beh2": "94acd0e541167ba8a2598c153efb550726a69e3049ae0bbf0859ff8b33dc5138",
    "boost_b": "d35dc96c580889ac4ffaae4aa74cc3fc61c495750efdc419dcad5b32be0fd6ac",
    "pcm": "c973514ad80689aea55d77e4f067af17f479cb57824b92e75e11e9b30ec1761a",
}
PERIOD = {"lc_a": "p", "lc_b": "p", "pierce": "o", "late_lc": "p",
          "gring_a": "out", "gring_c": "out"}
SAR = {"sar_a", "sar_b", "code_0"}
TIMEOUT = 120
REF_TIMEOUT = 40


def _hash(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _models():
    sky = (sim.PDK / "ngspice/sky130.lib.spice").resolve()
    fets = REFEREE / "circuits/fets.inc"
    if not sky.is_file() or sky.parent.name != "ngspice" or sky.parent.parent.name != "libs.tech":
        raise ValueError("expected the SKY130A libs.tech/ngspice/sky130.lib.spice file")
    # A changed include can move a decision by one bit without touching the
    # entry file. Fingerprint the device trees as well as the wrapper.
    root = sky.parents[2]
    key = hashlib.sha256()
    for folder in (sky.parent, root / "libs.ref/sky130_fd_pr"):
        if not folder.is_dir():
            raise ValueError("incomplete SKY130 model installation")
        for path in sorted(folder.rglob("*")):
            if path.is_file():
                key.update(path.relative_to(root).as_posix().encode() + b"\0")
                key.update(hashlib.sha256(path.read_bytes()).digest())
    return {"@SKY@": sky, "@FETS@": fets}, {"sky_sha256": key.hexdigest(), "fets_sha256": _hash(fets)}


def _template(decks, name, paths):
    payload = (decks / (name + ".cir")).read_bytes()
    if hashlib.sha256(payload).hexdigest() != DECKS[name]:
        raise ValueError(f"{name}: unexpected circuit contents")
    text = payload.decode()
    for token, path in paths.items():
        if any(c in str(path) for c in '"\n\r'):
            raise ValueError("invalid include path")
        text = text.replace(token, str(path))
    if "@SKY@" in text or "@FETS@" in text:
        raise ValueError(f"{name}: unresolved include")
    return text


def _tran(text):
    line, = [s for s in text.splitlines() if s.lower().startswith(".tran ")]
    step, stop, *tail = line.split()[1:]
    if tail not in ([], ["uic"]):
        raise ValueError("unexpected transient settings")
    cap = min(sim.number(step), sim.number(stop) / 50) / 10
    refined = f".tran {step} {stop} 0 {cap:.12g}" + (" uic" if tail else "")
    return sim.number(stop), text.replace(line, refined)


def _period(t, y):
    lo, hi = min(y), max(y)
    mid = (lo + hi) / 2
    band = (hi - lo) * 0.1
    edges = []
    armed = False
    crossing = None
    for i, v in enumerate(y):
        if v <= mid - band:
            armed = True
        elif armed:
            if y[i-1] <= mid < v:
                crossing = t[i-1] + (mid-y[i-1])/(v-y[i-1]) * (t[i]-t[i-1])
            if v >= mid + band and crossing is not None:
                edges.append(crossing)
                armed, crossing = False, None
    if hi-lo < 0.05 or len(edges) < 3:
        raise ValueError("no sustained oscillation")
    return (edges[-1]-edges[0]) / (len(edges)-1)


def _measure(name, text, plot):
    stop = sim.number(re.search(r"(?m)^\.tran \S+ (\S+)", text)[1])
    t = plot.axis
    if (len(t) < 2 or not math.isclose(t[-1], stop, rel_tol=1e-9)
            or any(a >= b for a, b in zip(t, t[1:]))):
        raise ValueError("incomplete time grid")
    expected = {rawfile.normalise(x) for x in re.search(r"(?m)^\.save (.*)$", text)[1].split()}
    if not expected.issubset(plot.data) or not all(all(map(math.isfinite, col))
                                                  for col in [t, *plot.data.values()]):
        raise ValueError("missing or nonfinite signal")
    if name in SAR:
        hold = [plot.data["h"+str(i)][-1] for i in range(8)]
        if any(0.45 < v < 1.35 for v in hold):
            raise ValueError("indeterminate SAR bit")
        return {"value": sum(1 << i for i, v in enumerate(hold) if v > 0.9), "unit": "code"}

    a, b = map(sim.number, re.findall(r"(?m)^\*WIN (.*)$", text)[-1].split())
    if not t[0] <= a < b <= stop * (1 + 1e-12):
        raise ValueError("incomplete measurement window")
    signal = PERIOD.get(name, "vz" if name.startswith("pll") else "out")
    y = plot.data[signal]
    # Interpolate both ends before integrating or locating edges.
    i, j = bisect_right(t, a), min(len(t)-1, bisect_left(t, b))

    def at(k, x):
        return y[k-1] + (y[k]-y[k-1]) * ((x-t[k-1])/(t[k]-t[k-1]))

    times = [a, *t[i:j], b]
    values = [at(i, a), *y[i:j], at(j, b)]
    if name in PERIOD:
        value, unit = _period(times, values), "period_s"
    else:
        area = math.fsum((times[k]-times[k-1])*(values[k]+values[k-1])/2
                         for k in range(1, len(times)))
        value, unit = area/(b-a), "mean_V"
    result = {"signal": signal, "window_s": [a, b], "value": value, "unit": unit}
    if name == "boost_b":
        result["max_abs_driver_A"] = max(map(abs, plot.data["i(vdrv)"]))
    return result


def _trial(binary, work, name, text, ng=False, reference=False):
    # Fresh output files each time. A timed-out process can leave a partial
    # plot, and a zero exit status on its own does not establish completion.
    timeout = REF_TIMEOUT if reference else TIMEOUT
    if ng:
        options = "reltol=1e-6 " + sim.NG_TIGHT if reference else "reltol=1e-3"
        text = text.rstrip().removesuffix(".end") + (
            f".options {options}\n.control\nrun\nrusage all\nwrite out.raw\nquit\n.endc\n.end\n")
        cmd = [binary, "-b", "deck.cir"]
    else:
        cmd = [binary, "run", "deck.cir", "--raw", "out.raw", "--stats", "stats.json",
               "--reltol", "1e-6" if reference else "1e-3", "--threads", "1"]
    with tempfile.TemporaryDirectory(dir=work) as tmp:
        cwd = Path(tmp)
        (cwd / "deck.cir").write_text(text)
        if ng:
            (cwd / ".spiceinit").write_text(sim.spiceinit(1))
        result = {}
        try:
            env = dict(os.environ, OMP_NUM_THREADS="1", LC_ALL="C")
            if not reference:
                import apple_host
            with (cwd / "log").open("wb") as log:
                start = time.monotonic()
                proc = subprocess.Popen(cmd, cwd=cwd, stdout=log, stderr=subprocess.STDOUT,
                                        stdin=subprocess.DEVNULL, env=env)
                try:
                    if reference:
                        proc.wait(timeout)
                    else:
                        result["usage"] = apple_host.wait_usage(proc, timeout)
                finally:
                    if proc.poll() is None:
                        proc.kill()
                        proc.wait()
                result["wall_s"] = time.monotonic() - start
            output = (cwd / "log").read_text(errors="replace")
            result["warnings"] = len(re.findall(r"(?im)^warning", output))
            if proc.returncode or re.search(r"(?im)^error|timestep too small|simulation aborted", output):
                return dict(result, failed=f"solver error, exit {proc.returncode}")
            if ng:
                match, = re.findall(r"Total analysis time \(seconds\) = (\S+)", output)
                seconds = float(match)
            else:
                analysis, = json.loads((cwd / "stats.json").read_text())["analyses"]
                seconds = analysis["seconds"]
            if not math.isfinite(seconds) or seconds <= 0:
                raise ValueError("invalid time")
            plot, = rawfile.read(cwd / "out.raw")
            result.update(points=len(plot.axis), analysis_s=seconds)
            result.update(_measure(name, text, plot))
            result["wave_sha256"] = wave_hash(plot)
        except subprocess.TimeoutExpired:
            result["failed"] = f"timeout ({timeout} s)"
        except (ValueError, KeyError, IndexError, OSError, TypeError, ArithmeticError) as error:
            # Deck contents, local paths and host diagnostics stay out of public JSON.
            result["failed"] = "missing or invalid output (" + type(error).__name__ + ")"
        return result


def _inputs(binary, work, decks, quick):
    work.mkdir(parents=True, exist_ok=True)
    paths, models = ({}, {}) if quick else _models()
    names = ("pcm",) if quick else DECKS
    circuits = {n: _template(decks, n, paths) for n in names}
    signature = dict(models, binary_sha256=_hash(binary), tool_sha256=_hash(Path(__file__)),
                     reader_sha256=_hash(Path(rawfile.__file__)),
                     decks={n: DECKS[n] for n in names})
    return circuits, signature


def _write(file, data):
    tmp = file.with_suffix(".tmp")
    tmp.write_text(json.dumps(data, indent=2, allow_nan=False) + "\n")
    tmp.replace(file)


def prepare(binary, work, decks, quick=False, ng=False):
    """Cache only the untimed controls, including explicit failures. A fresh
    work folder forces a new control run. Never reuse any measured trials."""
    circuits, signature = _inputs(binary, work, decks, quick)
    signature.update(ngspice=ng, simulator_sha256=_hash(Path(sim.__file__)))
    path = work / (("ng-" if ng else "") + ("pcm-reference.json" if quick else "extra-references.json"))
    cache = json.loads(path.read_text()) if path.exists() else {}
    if cache.get("inputs") != signature:
        cache = {"inputs": signature, "references": {}}
    for name, text in circuits.items():
        if name not in cache["references"]:
            engine = "ngspice" if ng else "Sumac"
            print(f"Checking {name} with a smaller step on {engine}", flush=True)
            check = _trial(binary.resolve(), work, name, _tran(text)[1], reference=True, ng=ng)
            for field in ("wall_s", "analysis_s"):
                check.pop(field, None)
            cache["references"][name] = check
            _write(path, cache)
    return cache["references"]


def run(binary, ngspice, work, decks, repeats, quick=False, strict=False):
    """Time paired runs in alternating order, keeping every outcome."""
    if repeats < 1:
        raise ValueError("at least one trial required")
    ngspice = ngspice.resolve()
    version = subprocess.run([ngspice, "-v"], stdin=subprocess.DEVNULL,
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=10)
    if version.returncode or not re.search(rb"ngspice-47\b", version.stdout):
        raise ValueError("the extra transients require ngspice 47")
    checks = prepare(binary, work, decks, quick)
    cross = prepare(ngspice, work, decks, ng=True) if not quick else {}
    circuits, signature = _inputs(binary, work, decks, quick)
    report = dict(reltol=1e-3, reference_reltol=1e-6, reference_max_step_factor=0.1,
                  quick=quick, strict=strict, threads=1, repeats=repeats, inputs=signature,
                  ngspice_sha256=_hash(ngspice), cases={}, complete=False)
    report["load_before"] = os.getloadavg()
    checkpoint = work / ("pcm-trials.json" if quick else "extra-trials.json")
    for i, (name, text) in enumerate(circuits.items()):
        print(f"Extra transient {name} ({i+1}/{len(circuits)})", flush=True)
        ref = checks[name]
        case = dict(reference=ref, cross_check=cross.get(name), trials=[])
        report["cases"][name] = case
        for attempt in range(2 if strict else 1):
            if attempt:
                # Never combine a favorable half of one trial set with another.
                for field in ("trials", "summary", "reasons"):
                    case["prior_"+field] = case.pop(field)
                case["trials"] = []
            for repeat in range(repeats):
                pair = {}
                case["trials"].append(pair)
                for label in (("sumac", "ngspice") if (i+repeat+attempt*repeats) % 2 == 0 else ("ngspice", "sumac")):
                    ng = label == "ngspice"
                    sample = _trial(ngspice if ng else binary.resolve(), work, name, text, ng=ng)
                    pair[label] = sample
                    if "failed" not in sample and "failed" not in ref:
                        delta = abs(sample["value"] - ref["value"])
                        if name in SAR:
                            sample["absolute_error_codes"] = delta
                        elif ref["value"]:
                            sample["relative_error_percent"] = 100 * delta / abs(ref["value"])
                    _write(checkpoint, report)
            case["summary"] = {key: _summary([p[key] for p in case["trials"]])
                               for key in ("sumac", "ngspice")}
            case["reasons"] = _reasons(case["summary"], strict)
            _write(checkpoint, report)
            if not case["reasons"]:
                break
    report["load_after"] = os.getloadavg()
    report["complete"] = all(not case["reasons"] for case in report["cases"].values())
    report["missing_checks"] = [n for n, r in checks.items() if "failed" in r]
    _write(checkpoint, report)
    return report


def _summary(samples):
    errors = [p["failed"] for p in samples if "failed" in p]
    if errors:
        return {"failed": f"{len(errors)}/{len(samples)} failed ({errors[0]})"}
    times = [p["analysis_s"] for p in samples]
    result = dict(min_s=min(times), median_s=statistics.median(times), max_s=max(times),
                  warnings=sum(p["warnings"] for p in samples))
    # Decimal avoids accepting exactly 5% when binary subtraction rounds low.
    from decimal import Decimal
    t = [Decimal(str(x)) for x in times]
    result["spread_pct"] = float(100 * (max(t)-min(t)) / statistics.median(t))
    result["count"] = len(samples)
    shares = [p.get("usage", {}) for p in samples]
    if all(u.get("available") and u.get("cpu_ticks", 0) and u.get("p_ticks") is not None
           and u.get("p_percent") is not None and 0 <= u["p_percent"] <= 100 for u in shares):
        pct = 100 * sum(u["p_ticks"] for u in shares) / sum(u["cpu_ticks"] for u in shares)
        result.update(p_percent=pct, e_percent=100-pct, min_p_percent=min(u["p_percent"] for u in shares))
    keys = ("value", "unit", "points", "max_abs_driver_A", "wave_sha256")
    if len({tuple(p.get(k) for k in keys) for p in samples}) != 1:
        result["failed"] = "waveform or row count changed"
    else:
        result.update({k: samples[0][k] for k in keys + ("absolute_error_codes", "relative_error_percent")
                       if k in samples[0]})
    return result


def _reasons(summary, strict):
    reasons = []
    for label, s in summary.items():
        if "failed" in s:
            reasons.append(f"{label} {s['failed']}")
        elif strict:
            if s["count"] < 2:
                reasons.append(f"{label} no repeat")
            if s["spread_pct"] >= 5:
                reasons.append(f"{label} spread at least 5%")
            if "min_p_percent" not in s:
                reasons.append(f"{label} CPU share unavailable")
            elif s["min_p_percent"] < 95:
                reasons.append(f"{label} P share below 95%")
    return reasons


def _format(sample):
    if "failed" in sample:
        return sample["failed"]
    interval = "{median_s:.6g} [{min_s:.6g}, {max_s:.6g}]".format(**sample)
    value = sample["value"]
    err = "no check"
    if "absolute_error_codes" in sample:
        err = f"{sample['absolute_error_codes']} codes"
    elif "relative_error_percent" in sample:
        err = f"{sample['relative_error_percent']:.4g}%"
    shares = ("{p_percent:.2f} | {e_percent:.2f}".format(**sample)
              if "p_percent" in sample else "— | —")
    return f"{interval} | {value:.7g} ({err}) | {sample['warnings']} | {shares}"


def render(data):
    lines = [
        "Extra circuits · PCM smoke test" if data["quick"] else
        "Thirteen circuits selected for earlier slow runs, a deliberately difficult sample",
        f"One thread, reltol {data['reltol']:g}. Trials per solver {data['repeats']}. "
        "The simulation order alternates.",
        "Original SKY130 library where used. Analysis seconds exclude loading the kit.",
        "The check compares one observable to a tighter Sumac solve (reltol 1e-6,",
        "one tenth the step ceiling). It cannot bound waveform error or rank speeds.",
        "Last marked window, rising mid-swing period in seconds for oscillators,",
        "mean V(vz) for PLLs, mean V(out) for converters. SAR reads h7…h0 at stop.",
        "Warn counts are total warning lines across the measured runs.",
        "P and E are shares of whole-process CPU time pooled over the final trials.",
        ("Each trial needs at least 95% P. Each solver needs (max − min)/median below 5%. "
         "A failed pair gets one complete retry." if data.get("strict") else "Exploratory measurements."),
        "",
        "| Case | Quantity | Tighter solve | Engine | Median [min, max] s | Value (difference) | Warn | P % | E % |",
        "|---|---|---:|---|---:|---:|---:|---:|---:|",
    ]
    for name, case in data["cases"].items():
        if case.get("reasons"):
            reason = ", ".join(case["reasons"])
            lines.append(f"| {name} | out of spec | — | {reason} | — | — | — | — | — |")
            continue
        ref = case["reference"]
        unit = "code" if name in SAR else "period (s)" if name in PERIOD else "mean (V)"
        check = ref["failed"] if "failed" in ref else f"{ref['value']:.7g}"
        for key, label in (("sumac", "Sumac"), ("ngspice", "ngspice 47")):
            s = case["summary"][key]
            detail = _format(s) if "failed" not in s else s["failed"] + " | — | — | — | —"
            lines.append(f"| {name} | {unit} | {check} | {label} | {detail} |")
    if "boost_b" in data["cases"] and not data["cases"]["boost_b"].get("reasons"):
        lines += ["", "The boost mean can hide a large current spike. Check the driver waveform."]
        for key, label in (("sumac", "Sumac"), ("ngspice", "ngspice 47")):
            s = data["cases"]["boost_b"]["summary"][key]
            if "max_abs_driver_A" in s:
                lines.append(f"{label} maximum recorded |I(vdrv)| across the run was "
                             f"{s['max_abs_driver_A']:.6g} A.")
    if not data["quick"]:
        lines += ["", "Separate untimed cross-check of the selected observable at reltol 1e-6 and 0.1× step.",
                  "ngspice also uses the referee’s tight absolute tolerances and trtol=1.",
                  "The first table uses the Sumac refinement for both differences. Neither refinement proves the answer.",
                  "t/ng is the ratio of analysis medians at reltol 1e-3. Above one means ngspice was faster.",
                  "", "| Case | Tight Sumac | Tight ngspice | t/ng |", "|---|---:|---:|---:|"]
        def display(r):
            if not r:
                return "unavailable"
            return r["failed"] if "failed" in r else f"{r['value']:.8g}"
        for name, c in data["cases"].items():
            if c.get("reasons") or "failed" in c["reference"]:
                continue
            s = c["summary"]
            ratio = s["sumac"]["median_s"] / s["ngspice"]["median_s"]
            lines.append(f"| {name} | {display(c['reference'])} | {display(c['cross_check'])} | {ratio:.3f} |")
    return "\n".join(lines)
