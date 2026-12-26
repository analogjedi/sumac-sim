# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Turns one netlist into the deck each simulator wants, runs it and collects
waveforms and timing.

Every simulator gets the same circuit and analysis and is asked to keep the
same signals.  The netlists set no largest time step, so each simulator limits
its steps as it does for its users: ngspice and Sumac to the print step or a
fiftieth of the run, whichever is shorter, Xyce not at all.
"""
import hashlib
import json
import os
import re
import subprocess
import time
from dataclasses import dataclass, replace
from pathlib import Path

import cases
import rawfile

HERE = Path(__file__).resolve().parent
# Every run has a folder of its own, so a path from here would not do.
ROOT = Path(os.environ.get("SUMAC_REFEREE_ROOT") or HERE.parents[2]).absolute()
WORK = Path(os.environ.get("SUMAC_REFEREE_WORK", HERE / "_work"))
PDK = ROOT / "deps/open_pdks-sky130A/sky130A/libs.tech"
NGSPICE = {"fast": ROOT / "install/ngspice-fast/bin/ngspice", "std": ROOT / "install/ngspice/bin/ngspice"}
XYCE = ROOT / "install/xyce/bin/Xyce"

# "ng": the library ngspice users run.  "comb": the combined library, the only
# one Xyce can read, so the only place where Xyce may be compared with anything.
LIBS = ("ng", "comb")

# Printed after each analysis of a series, see deck().
MARKER = r"(?m)^result \d+\s*$"

# Tight ngspice settings for references, beyond reltol.
NG_TIGHT = "abstol=1e-13 vntol=1e-7 chgtol=1e-16 trtol=1"


class SimError(Exception):
    pass


@dataclass
class Settings:
    sim: str                   # ngspice, xyce or sumac
    lib: str = "ng"
    reltol: float = 1e-3
    max_step: float = None     # largest time step; None: the simulator's own rule
    tight: bool = False        # reference settings
    gear: bool = False         # Gear integration instead of the trapezoidal rule
    build: str = "std"         # which ngspice; std was as fast or faster
    threads: int = 1
    temp: float = 27.0
    sumac: str = None          # path of the sumac command


@dataclass
class Result:
    axis: list
    data: dict
    stats: dict


def library(lib):
    if lib == "ng":
        return PDK / "ngspice/sky130.lib.spice"
    return combined_library()


def combined_library():
    """The combined library with two repairs, written to the work directory.
    Both make Xyce solve the same transistors that ngspice solves.

    1. PNP: Xyce silently ignores `tref` (ngspice's other name for `tnom`),
       which moves Vbe by 11 mV, and it lacks nkf (the exponent of the
       high-current roll-off) and the temperature coefficients tnf1, tnf2 and
       tikf1.  The copy says `tnom` and drops the four, for ngspice too, whose
       Vbe moves by 1 mV.
    2. MOSFETs: the cards give only the source-side junction parameters.  BSIM4
       defaults the drain side to the source side.  Xyce takes one default, the
       built-in potential of the drain's gate edge, from the drain's own
       sidewall instead, so the copy writes all of them out.  ngspice computes
       the same either way.
    """
    source = PDK / "combined"
    if not source.is_dir():
        raise SimError(f"no combined SKY130 library at {source}; SUMAC_REFEREE_ROOT names the folder that holds deps")
    out = WORK / "comblib"
    out.mkdir(parents=True, exist_ok=True)

    text = (source / "continuous/models_bjt.spice").read_text()
    text, renamed = re.subn(r"(?m)^(\+.*?)\btref(\s*=)", r"\1tnom\2", text)
    text, dropped = re.subn(r"\b(tnf1|tnf2|tikf1|nkf)\s*=\s*('[^']*'|\{[^}]*\}|\S+)", "", text)
    if not renamed or not dropped:
        raise SimError("the combined library's PNP cards are not as expected; check the repair")
    _replace(out / "models_bjt.spice", text)

    text = (source / "continuous/models_fet.spice").read_text()
    twins = {"cjs": "cjd", "mjs": "mjd", "pbs": "pbd", "cjsws": "cjswd", "mjsws": "mjswd",
             "pbsws": "pbswd", "cjswgs": "cjswgd", "mjswgs": "mjswgd", "pbswgs": "pbswgd"}
    names = "|".join(twins)
    repaired, count = [], 0
    for line in text.split("\n"):
        repaired.append(line)
        if line.startswith("+"):
            for key, value in re.findall(rf"(?i)(?<![\w])({names})\s*=\s*(\{{[^}}]*\}}|\S+)", line):
                repaired.append(f"+ {twins[key.lower()]} = {value}")
                count += 1
    if not count:
        raise SimError("the combined library's MOSFET cards are not as expected; check the repair")
    _replace(out / "models_fet.spice", "\n".join(repaired))

    def absolute(match):
        name = match.group(1)
        base = Path(name).name
        path = out / base if base in ("models_bjt.spice", "models_fet.spice") else source / name
        return f'.include "{path}"'

    text = (source / "sky130.lib.spice").read_text()
    text = re.sub(r"(?im)^\.include\s+\"?([^\"\s]+)\"?\s*$", absolute, text)
    top = out / "sky130.lib.spice"
    _replace(top, text)
    return top


def fingerprint(case, lib):
    """Changes with the circuit, with what is measured on it and with the
    repaired model cards, so that stored results of another circuit are not
    taken for results of this one."""
    lines, _, _ = body(case, lib)
    text = "\n".join(l for l in lines if not l.startswith("*") and not l.lower().startswith(".lib"))
    digest = hashlib.sha256((text + cases.definition(case)).encode())
    if lib == "comb":
        for name in ("models_bjt.spice", "models_fet.spice"):
            digest.update((combined_library().parent / name).read_bytes())
    return digest.hexdigest()[:16]


def _replace(path, text):
    """Write a file so that a run in parallel never sees half of it."""
    if path.exists() and path.read_text() == text:
        return
    tmp = path.with_suffix(f".{os.getpid()}.{time.monotonic_ns()}")
    tmp.write_text(text)
    os.replace(tmp, path)


def body(case, lib):
    """The netlist with local includes pasted in and the library located.
    Returns (lines without .end, analysis kind, index of the analysis line)."""
    lines = []

    def paste(text):
        for line in text.splitlines():
            low = line.strip().lower()
            if low.startswith(".include"):
                paste((cases.CIRCUITS / line.split(None, 1)[1].strip().strip('"')).read_text())
            elif low.startswith(".lib") and "sky130.lib.spice" in low:
                lines.append(f'.lib "{library(lib)}" {line.split()[-1]}')
            elif low != ".end":
                lines.append(line)

    paste(case.text())
    found = [(i, m.group(1).lower()) for i, line in enumerate(lines)
             if (m := re.match(r"(?i)\.(op|dc|ac|tran)\b", line))]
    if len(found) != 1:
        raise SimError(f"{case.name}: need exactly one analysis line, found {len(found)}")
    return lines, found[0][1], found[0][0]


def analysis_line(case):
    lines, _, at = body(case, "ng")
    return lines[at]


def print_step(case):
    """The print step of a transient analysis in seconds, else None."""
    f = analysis_line(case).split()
    return number(f[1]) if f[0].lower() == ".tran" else None


def number(text):
    """A SPICE number with its scale suffix."""
    m = re.fullmatch(r"([-+]?[\d.]+(?:e[-+]?\d+)?)(meg|[tgkmunpf])?[a-z]*", text.strip().lower())
    if not m:
        raise SimError(f"cannot read the number '{text}'")
    scale = {None: 1, "t": 1e12, "g": 1e9, "meg": 1e6, "k": 1e3, "m": 1e-3, "u": 1e-6,
             "n": 1e-9, "p": 1e-12, "f": 1e-15}[m.group(2)]
    return float(m.group(1)) * scale


def deck(case, s, repeats=None):
    """(deck text, analysis kind, analysis line) for one run.

    ngspice needs seconds to read the library for milliseconds of analysis, so
    `repeats`, a list of Settings, makes it run one analysis for each in the
    same process.  Each gives exactly what a process of its own would."""
    lines, kind, at = body(case, s.lib)
    written = lines[at]

    def analysis(q):
        if kind != "tran" or not q.max_step:
            return written
        return " ".join(written.split()[:3]) + f" 0 {q.max_step:.6g}"

    wanted = analysis(s)
    names = cases.signals(case)
    plain = [n if n.startswith("i(") else f"v({n})" for n in names]
    if s.sim == "ngspice":
        del lines[at]
        lines += [f".options temp={s.temp:g}" + (f" {case.ref_options or NG_TIGHT}" if s.tight else "")
                  + (" method=gear" if s.gear else ""), ".save " + " ".join(plain), ".control"]
        for k, q in enumerate(repeats or [s]):
            lines += [f"option reltol={q.reltol:g}", analysis(q)[1:], f"echo result {k}", "rusage all",
                      f"write out{k}.raw", "destroy all"]
        lines += ["quit", ".endc"]
    elif s.sim == "xyce":
        if s.lib != "comb":
            raise SimError("Xyce cannot read the ngspice library; use lib comb")
        lines[at] = wanted
        lines.append(f".options device temp={s.temp:g}")
        timeint = " method=gear" if s.gear else ""
        # At 1e-3 nothing is set: Xyce's own defaults are what its users run.
        if s.tight or s.reltol != 1e-3:
            timeint += f" reltol={s.reltol:g}" + (" abstol=1e-9" if s.tight else "")
        if timeint:
            lines.append(".options timeint" + timeint)
        if s.tight or s.reltol < 1e-3:
            extra = " abstol=1e-12" if s.tight else ""
            for package in ("nonlin", "nonlin-tran"):
                lines.append(f".options {package} reltol={s.reltol:g}{extra}")
        kind_word = {"op": "dc"}.get(kind, kind)
        lines.append(f".print {kind_word} format=raw file=out0.raw "
                     + " ".join(p.replace(".", ":") for p in plain))
    else:
        lines[at] = wanted
        lines.append(".save " + " ".join(plain))
    lines.append(".end")
    return "\n".join(lines) + "\n", kind, wanted


def spiceinit(threads):
    """The settings the SKY130 kit ships for ngspice, with the thread count set."""
    return ("set ngbehavior=hsa\nset skywaterpdk\nset ng_nomodcheck\n"
            f"set num_threads={threads}\noption noinit\noption klu\n")


def _execute(command, cwd, timeout, threads):
    """Run a command; returns (exit code, output, wall seconds)."""
    env = dict(os.environ, OMP_NUM_THREADS=str(threads))
    start = time.perf_counter()
    with open(Path(cwd) / "log.txt", "w+b") as out:
        try:
            p = subprocess.run(command, cwd=cwd, env=env, stdout=out, stderr=subprocess.STDOUT,
                               stdin=subprocess.DEVNULL, timeout=timeout)
        except OSError as e:
            raise SimError(f"cannot run {command[0]}: {e}") from None
        except subprocess.TimeoutExpired:
            raise SimError(f"{command[0]}: no result after {timeout} s") from None
        wall = time.perf_counter() - start
        out.seek(0)
        log = out.read().decode("utf-8", "replace")
    return p.returncode, log, wall


def ngspice_stats(log):
    """Times and counts of each analysis of one process.  ngspice adds up over
    the analyses, so each is the difference to the one before."""
    results, before = [], {}
    for part in re.split(MARKER, log)[1:]:
        values = {}
        for line in part.splitlines():
            key, sep, value = line.partition("=")
            if sep:
                try:
                    values[key.strip()] = float(value.split()[0])
                except (ValueError, IndexError):
                    pass

        def since(key):
            return values[key] - before.get(key, 0.0)
        try:
            results.append({
                # The expansion time already contains the "Netlist parsing time".
                "load_s": values["Netlist loading time"] + values["Subckt and Param expansion time"],
                "analysis_s": since("Total analysis time (seconds)"),
                "iterations": int(since("Total iterations")),
                "accepted": int(since("Accepted timepoints")),
                "rejected": int(since("Rejected timepoints")),
                "unknowns": int(values["Circuit Equations"]),
            })
        except KeyError as e:
            raise SimError(f"ngspice did not report {e}") from None
        before = values
    return results


def xyce_stats(log):
    """Wall-clock times and counts from Xyce's timing summary (1 ms resolution)."""
    rows = {}
    # Times past a minute are printed as m:ss.sss or h:mm:ss.
    time_field = r"(?:\d+:)*\d+(?:\.\d+)?"
    row = rf"(?m)^\s+([A-Za-z][A-Za-z ]*?)\s+(\d+)\s+{time_field} \([^)]*\)\s+({time_field}) \("
    for m in re.finditer(row, log):
        count, wall = rows.get(m.group(1), (0, 0.0))
        seconds = 0.0
        for part in m.group(3).split(":"):
            seconds = 60 * seconds + float(part)
        rows[m.group(1)] = (count + int(m.group(2)), wall + seconds)
    if "Analysis" not in rows or "Netlist Import" not in rows:
        raise SimError("Xyce printed no timing summary")

    def count(name):
        return rows.get(name, (0, 0.0))[0]

    return {
        "load_s": sum(rows.get(k, (0, 0.0))[1] for k in
                      ("Netlist Import", "Late Initialization", "Setup Matrix Structure")),
        "analysis_s": rows["Analysis"][1],
        "iterations": count("Jacobian"),
        "accepted": count("Successful Step"),
        "rejected": count("Failed Steps"),
        "evaluations": count("Residual"),
    }


def sumac_stats(path):
    try:
        j = json.loads(Path(path).read_text())
        a = j["analyses"]
        return {
            "load_s": j["load_s"] + j["elaborate_s"],
            "analysis_s": sum(x["seconds"] for x in a),
            "accepted": sum(x.get("accepted", 0) for x in a),
            "rejected": sum(x.get("rejected", 0) for x in a),
            "diverged": sum(x.get("diverged", 0) for x in a),
            "evaluations": sum(x.get("evaluations", 0) for x in a),
            "unknowns": j["unknowns"],
        }
    except (OSError, ValueError, KeyError, TypeError) as e:
        raise SimError(f"sumac --stats output is missing or malformed: {e}") from None


def find_sumac(given=None):
    """The sumac command: the given path, else the release build of this
    repository, where cargo puts it."""
    if given:
        return str(Path(given).resolve())
    built = Path(os.environ.get("CARGO_TARGET_DIR", HERE.parents[1] / "target")) / "release/sumac"
    return str(built.resolve()) if built.exists() else None


def check_complete(analysis, kind, axis):
    """A run that stopped early must not pass for a short, accurate one."""
    f = analysis.split()
    if kind == "tran":
        stop = number(f[2])
        if not axis or axis[-1] < stop * (1 - 1e-6):
            raise SimError(f"transient stopped at {axis[-1] if axis else 0:g} s of {stop:g} s")
        if axis[0] > stop * 1e-3:
            raise SimError(f"transient output starts late, at {axis[0]:g} s")
    elif kind == "dc":
        start, stop, step = (number(v) for v in f[2:5])
        want = int((stop - start) / step + 1e-6) + 1
        if len(axis) != want:
            raise SimError(f"DC sweep gave {len(axis)} points of {want}")
    elif kind == "ac":
        stop = number(f[4])
        if not axis or axis[-1] < stop * (1 - 1e-6):
            raise SimError("AC sweep did not reach its last frequency")
    elif len(axis) != 1:
        raise SimError(f"operating point gave {len(axis)} points")


def run(case, s, workdir, timeout=1800):
    """Run one case once in workdir."""
    result = run_all(case, [s], workdir, timeout)[0]
    if isinstance(result, SimError):
        raise result
    return result


def run_all(case, settings, workdir, timeout=1800):
    """Run a case once for each of `settings`, which may differ in reltol and
    max_step only.  Returns a Result, or the SimError, for each."""
    first = settings[0]
    if any(replace(q, reltol=first.reltol, max_step=first.max_step) != first for q in settings):
        raise SimError("runs of one series may differ in reltol and max_step only")
    workdir = Path(workdir)
    workdir.mkdir(parents=True, exist_ok=True)
    if first.sim == "ngspice":
        return _process(case, settings, workdir, timeout)
    return [r for q in settings for r in _process(case, [q], workdir, timeout)]


def _process(case, settings, workdir, timeout):
    s = settings[0]
    text, kind, analysis = deck(case, s, settings)
    (workdir / "deck.cir").write_text(text)
    outs = [workdir / f"out{k}.raw" for k in range(len(settings))]
    stats_file = workdir / "stats.json"
    for old in (*outs, stats_file):
        old.unlink(missing_ok=True)

    if s.sim == "ngspice":
        (workdir / ".spiceinit").write_text(spiceinit(s.threads))
        command = [str(NGSPICE[s.build]), "-b", "deck.cir"]
    elif s.sim == "xyce":
        if s.threads != 1:
            raise SimError("this Xyce is a serial build and runs on one thread only")
        command = [str(XYCE), "deck.cir"]
    elif s.sim == "sumac":
        exe = find_sumac(s.sumac)
        if not exe:
            raise SimError("no sumac command found; give --sumac PATH")
        if s.gear or s.tight:
            raise SimError("the sumac command line offers no reference settings")
        command = [exe, "run", "deck.cir", "--raw", "out0.raw", "--stats", "stats.json",
                   "--reltol", f"{s.reltol:g}", "--temp", f"{s.temp:g}", "--threads", str(s.threads), "--quiet"]
    else:
        raise SimError(f"unknown simulator '{s.sim}'")

    try:
        code, log, wall = _execute(command, workdir, timeout, s.threads)
        stats = (ngspice_stats(log) if s.sim == "ngspice" else
                 [xyce_stats(log) if code == 0 else {}] if s.sim == "xyce" else
                 [sumac_stats(stats_file) if code == 0 else {}])
    except SimError as e:
        return [e] * len(settings)
    analyses = sum(x.get("analysis_s", 0.0) for x in stats)
    # What ngspice says about analysis k stands before marker k.
    said = re.split(MARKER, log) if s.sim == "ngspice" else [log]
    results = []
    for k, out in enumerate(outs):
        try:
            finished = k < len(stats) and (s.sim == "ngspice" or code == 0)
            _refuse_failure(case, s, code, finished, said[min(k, len(said) - 1)], out)
            axis, data = _signals(case, s, out, kind, analysis)
        except SimError as e:
            results.append(e)
            continue
        # What a process with this analysis alone takes from start to end.
        stats[k]["wall_s"] = wall - analyses + stats[k]["analysis_s"]
        stats[k]["points"] = len(axis)
        results.append(Result(axis, data, stats[k]))
    return results


def _refuse_failure(case, s, code, finished, said, out):
    """ngspice can exit 0 after giving up, so its messages count too."""
    gave_up = s.sim == "ngspice" and re.search(
        r"(?i)timestep too small|simulation\(s\) aborted|singular matrix.*abort", said)
    if finished and out.exists() and not gave_up:
        return
    lines = [line.strip() for line in said.splitlines() if line.strip()]
    reasons = [line for line in lines if re.search(r"(?i)too small|abort|^error|singular|panicked", line)]
    tail = "\n".join(reasons[:4] or lines[-12:])
    raise SimError(f"{s.sim} failed on {case.name} (exit {code}); {out.parent}/log.txt says:\n{tail}")


def _signals(case, s, out, kind, analysis):
    plot = rawfile.read(out)[0]
    axis = list(plot.axis)
    check_complete(analysis, kind, axis)
    data = {}
    for name in cases.signals(case):
        if name not in plot.data:
            raise SimError(f"{s.sim}: {case.name}: no signal '{name}' in the raw file, which has {plot.names[1:]}")
        column = list(plot.data[name])
        if any(v != v or abs(v) == float("inf") for v in column):
            raise SimError(f"{s.sim}: {case.name}: '{name}' contains NaN or infinity")
        data[name] = column
    return axis, data
