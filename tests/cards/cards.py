#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Analyses and sources held against ngspice 47, Xyce 7.10 and closed forms.

    python3 -B tests/cards/cards.py --work DIR EXE

The netlists are in tests/cards/decks and were written for this.  What the two other
simulators make of them is in tests/cards/reference, so neither is needed here;
make_reference.py writes it again.  One line for each check, with PASS or FAIL.  The exit
status is 0 only if every check says PASS.  Nothing outside --work is written.
"""
import argparse
import cmath
import json
import math
import os
import re
import subprocess
import sys
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "referee"))
import rawfile  # noqa: E402

DECKS, REFERENCE = HERE / "decks", HERE / "reference"
# How long one of these runs may take, in seconds.  None takes one, but an emulator is slow.
PATIENCE = 600


# ---- What is taken out of a raw file: for make_reference.py as well

def at(times, values, t):
    """The value on the straight lines between the rows."""
    for k in range(1, len(times)):
        if times[k] >= t:
            t0, t1 = times[k - 1], times[k]
            return values[k] if t1 == t0 else values[k - 1] + (values[k] - values[k - 1]) * (t - t0) / (t1 - t0)
    return values[-1]


def rises(times, values, level):
    """The times at which the values pass the level upwards."""
    return [times[k - 1] + (level - a) / (b - a) * (times[k] - times[k - 1])
            for k, (a, b) in enumerate(zip(values, values[1:]), 1) if a < level <= b]


def sweep(plot):
    return {"v(b)": list(plot.data["b"])}


def period(plot):
    """The mean of the last five periods.  What does not swing that often has none."""
    found = rises(plot.axis, plot.data["b"], 1.5)
    if len(found) < 6:
        return {"period": [math.nan]}
    return {"period": [(found[-1] - found[-6]) / 5]}


# Away from the moments at which the switch changes, which each simulator finds to a step of its own.
THRESHOLD_TIMES = [k * 1e-6 for k in (2, 4, 6.5, 7, 7.5, 9, 12, 15, 18, 20, 23, 26, 29, 32, 34.5, 36, 45, 53, 57, 60)]


def waveform(plot):
    return {"time": THRESHOLD_TIMES, "v(b)": [at(plot.axis, plot.data["b"], t) for t in THRESHOLD_TIMES]}


# ---- Of the sources that draw random numbers

def values_at(plot, name, instants):
    """The values at instants that rise, on the straight lines between the rows."""
    times, values = plot.axis, plot.data[name]
    out, k = [], 1
    for t in instants:
        while times[k] < t and k < len(times) - 1:
            k += 1
        t0, t1 = times[k - 1], times[k]
        # Beside an instant there is a row, which another simulator misses by a rounding.
        part = 1.0 if t1 == t0 else min((t - t0) / (t1 - t0), 1.0)
        out.append(values[k - 1] + part * (values[k] - values[k - 1]))
    return out


def moments(x):
    mean = math.fsum(x) / len(x)
    return mean, math.sqrt(math.fsum((v - mean) ** 2 for v in x) / len(x))


def white(plot):
    """Of the noise of 1 mV on 2 V, all in parts of 1 mV: mean, rms value and what is beyond 2 mV."""
    x = [(v - 2) / 1e-3 for v in values_at(plot, "a", (k * 1e-6 for k in range(1, 100_001)))]
    mean, rms = moments(x)
    return {"mean": [mean], "rms": [rms], "beyond": [sum(abs(v) > 2 for v in x) / len(x)]}


LINES = 4096


def transform(x):
    """The sums over m of x[m] e^(-2 pi i k m / n), for a power of two."""
    n = len(x)
    if n == 1:
        return x
    even, odd = transform(x[::2]), transform(x[1::2])
    turned = [o * cmath.exp(-2j * math.pi * k / n) for k, o in enumerate(odd)]
    return [e + o for e, o in zip(even, turned)] + [e - o for e, o in zip(even, turned)]


def flicker(plot):
    """The slope of each spectrum between lines 4 and 400, and its level against
    2 rms^2 step / (2 sin(pi f step))^exponent over lines 30 to 50."""
    out = {"slope": [], "level": []}
    window = [0.5 - 0.5 * math.cos(2 * math.pi * k / LINES) for k in range(LINES)]
    for name, exponent in (("a", 0.5), ("b", 1.0), ("c", 1.5)):
        x = values_at(plot, name, (k * 1e-6 for k in range(16 * LINES)))
        power = [0.0] * (LINES // 2)
        # Two real pieces in one transform.
        for at_ in range(0, len(x), 2 * LINES):
            z = transform([complex(x[at_ + k], x[at_ + LINES + k]) * window[k] for k in range(LINES)])
            for k in range(1, LINES // 2):
                power[k] += (abs(z[k]) ** 2 + abs(z[-k]) ** 2) / 2
        # One-sided: 2 step |X|^2 / (sum of the squares of the window), the mean of 16.
        density = [2e-6 * p / (0.375 * LINES) / 16 for p in power]
        law = [2e-6 * 1e-6 / (2 * math.sin(math.pi * k / LINES)) ** exponent for k in range(1, LINES // 2)]
        points = [(math.log(k), math.log(density[k])) for k in range(4, 401)]
        mx, my = (sum(p[i] for p in points) / len(points) for i in (0, 1))
        out["slope"].append(sum((a - mx) * (b - my) for a, b in points) / sum((a - mx) ** 2 for a, _ in points))
        out["level"].append(sum(density[k] / law[k - 1] for k in range(30, 51)) / 21)
    return out


def steps(plot):
    """How long the level is down and up in the mean, and the levels away from the edges."""
    times, values = plot.axis, plot.data["a"]
    up, down = rises(times, values, 5e-3), rises(times, [-v for v in values], -5e-3)
    low = [b - a for a, b in zip([0.0] + down, up)]
    high = [b - a for a, b in zip(up, down)]
    between = [v for v in values if not (v == 0 or v == 10e-3)]
    return {"down": [moments(low)[0]], "up": [moments(high)[0]], "changes": [len(up) + len(down)], "on edges": [len(between)]}


def distributions(plot):
    middles = [(k + 0.5) * 1e-6 for k in range(100_000)]
    out = {"mean": [], "deviation": [], "smallest": [], "largest": []}
    for name in "abcd":
        x = values_at(plot, name, middles)
        for key, v in zip(out, (*moments(x), min(x), max(x))):
            out[key].append(v)
    return out


def late(plot):
    return {"until 25 us": values_at(plot, "a", [1e-6 * k for k in range(1, 25)]), "after it": values_at(plot, "a", [30e-6, 34e-6])}


PWL_TIMES = [0.5, 1.75, 3.1, 5.9, 7.7, 9.3, 11.2, 14.9, 21.5, 28.3]


def from_file(plot):
    return {name: values_at(plot, name, PWL_TIMES) for name in "1234"}


def filtered(plot):
    """The largest difference from the exact answer of a low-pass filter with 10 us to straight lines, as a part of 1 V."""
    grid = [k * 1e-6 for k in range(20_001)]
    x, y = values_at(plot, "a", grid), values_at(plot, "b", grid)
    keeps = math.exp(-0.1)
    exact, off = 0.0, 0.0
    for a, b, found in zip(x, x[1:], y[1:]):
        slope = (b - a) * 10  # volts in one time constant
        exact = b - slope + (exact - a + slope) * keeps
        off = max(off, abs(found - exact))
    return {"off": [off]}


SDT_TIMES = [0.24e-3, 0.5e-3, 1.1e-3, 1.7e-3]


def integrals(plot):
    return {f"v({name})": [at(plot.axis, plot.data[name], t) for t in SDT_TIMES] for name in "ab"}


def everything(plot):
    return {"time": list(plot.axis), **{name: list(values) for name, values in plot.data.items()}}


def control(plot):
    """The mean voltage at the oscillator before the reference jumps, and at the end."""
    mean = [at(plot.axis, plot.data["mean"], t) for t in (10e-6, 19e-6, 50e-6, 60e-6)]
    return {"before": [(mean[1] - mean[0]) / 9e-6], "after": [(mean[3] - mean[2]) / 10e-6]}


# ---- Of what is found at an operating point

def by_size(places):
    """In one order whoever lists them: ngspice has the fastest or the slowest first, as it comes."""
    return sorted(places, key=lambda s: (abs(s), s.real, -s.imag))


def small_signals(plots):
    """The transfer function, its two resistances, the sensitivities to resistors and sources, poles, zeros and response,
    each complex number as two."""
    found = {}
    for plot in plots:
        value = {name: values[0] for name, values in plot.data.items()}
        if plot.title.lower() == "transfer function":
            found["gain"] = [value["transfer_function"]]
            found["resistances"] = [v for name, v in sorted(value.items()) if "impedance" in name]
        elif plot.title.lower() == "sensitivity analysis":
            own = re.compile(r"(r\w|v\w+|it)(_m|_scale)?$")
            found["sensitivities"] = {name: v for name, v in sorted(value.items()) if own.match(name)}
        elif plot.title.lower() == "pole-zero analysis":
            for what in ("pole", "zero"):
                places = by_size(v for name, v in value.items() if name.startswith(what))
                found[what + "s"] = [x for s in places for x in (s.real, s.imag)]
        elif plot.title.lower() == "ac analysis":
            name = next(n for n in ("out", "c") if n in plot.data)
            found["frequency"], found["response"] = list(plot.axis), [x for h in plot.data[name] for x in (h.real, h.imag)]
    return found


# These look at all analyses of their netlist, the others at the last.
ALL_PLOTS = (small_signals,)


def taken(name, plots):
    take = CASES[name][0]
    return take(plots if take in ALL_PLOTS else plots[-1])


# Netlist, what is taken out, and who can run it.  ngspice does so only in its PSpice mode, and Xyce has no switch
# with a hysteresis.
CASES = {
    "vswitch_sweep": (sweep, ("ngspice", "xyce")),
    "iswitch_sweep": (sweep, ("ngspice", "xyce")),
    "vswitch_oscillator": (period, ("ngspice",)),
    "vswitch_threshold": (waveform, ("ngspice",)),
    "pwl_file": (from_file, ("xyce",)),
    "noise_white": (white, ("ngspice",)),
    "noise_flicker": (flicker, ("ngspice",)),
    "noise_steps": (steps, ("ngspice",)),
    "noise_random": (distributions, ("ngspice",)),
    "noise_delay": (late, ("ngspice",)),
    "noise_filter": (filtered, ()),
    "sdt_sine": (integrals, ("xyce",)),
    "ddt_sine": (everything, ()),
    "ddt_capacitor": (everything, ()),
    "ddt_inductor": (everything, ()),
    "pll": (control, ()),
    "small_stage": (small_signals, ("ngspice",)),
    "small_opamp": (small_signals, ("ngspice",)),
    "small_tank": (small_signals, ()),
    "ladder": (small_signals, ()),
}


# ---- The checks

def smooth(control, on, off, r_on, r_off):
    """The resistance of a vswitch or an iswitch after the reference of PSpice."""
    x = max(-0.5, min(0.5, (control - (on + off) / 2) / (on - off)))
    return math.exp(math.log(math.sqrt(r_on * r_off)) + math.log(r_on / r_off) * (1.5 * x - 2 * x ** 3))


def worst(got, wanted):
    """The largest difference as a part of the value wanted."""
    if len(got) != len(wanted):
        return math.inf
    return max(abs(a - b) / abs(b) for a, b in zip(got, wanted))


class Suite:
    def __init__(self, exe, work):
        self.exe, self.work, self.verdicts = exe, work, []

    def say(self, good, text):
        self.verdicts.append(bool(good))
        print(f"{'PASS' if good else 'FAIL'}   {text}", flush=True)

    def within(self, what, got, wanted, limit):
        off = worst(got, wanted)
        self.say(off <= limit, f"{what}: {off:.2g} off at most, {limit:g} allowed")

    def run(self, name, *options):
        """What is taken out of the results of a netlist, or None if there are none."""
        raw = self.work / f"{name}.raw"
        raw.unlink(missing_ok=True)
        command = [self.exe, "run", str(DECKS / f"{name}.cir"), "--raw", str(raw), "--quiet", "--threads", "1", *options]
        done = subprocess.run(command, capture_output=True, text=True, errors="replace", stdin=subprocess.DEVNULL, timeout=PATIENCE)
        if done.returncode != 0 or not raw.exists():
            self.say(False, f"{name}: exit code {done.returncode}: {' '.join(done.stderr.split())[-200:]}")
            return None
        found = taken(name, rawfile.read(raw))
        raw.unlink()
        return found

    def reference(self, name, simulator):
        return json.loads((REFERENCE / f"{name}.{simulator}.json").read_text())["numbers"]


def switches(suite):
    controls = [0.5 + 0.125 * k for k in range(17)]
    law = [1e3 / (1e3 + smooth(c, 2, 1, 10, 1e6)) for c in controls]
    for name, simulators in (("vswitch_sweep", ("ngspice", "xyce")), ("iswitch_sweep", ("xyce",))):
        if found := suite.run(name):
            suite.within(f"{name} against the law of PSpice's reference", found["v(b)"], law, 1e-9)
            for simulator in simulators:
                suite.within(f"{name} against {simulator}", found["v(b)"], suite.reference(name, simulator)["v(b)"], 2e-7)
    # ngspice has another law for the switch that a current controls, with kinks at both ends.
    theirs = suite.reference("iswitch_sweep", "ngspice")["v(b)"]
    apart = max(max(a / b, b / a) for a, b in zip(theirs, law))
    suite.say(2 < apart < 4, f"iswitch_sweep: ngspice's own law is another one, up to a factor of {apart:.2f} away")
    if found := suite.run("vswitch_oscillator"):
        suite.within("vswitch_oscillator: period against ngspice", found["period"],
                     suite.reference("vswitch_oscillator", "ngspice")["period"], 0.01)
    if found := suite.run("vswitch_threshold"):
        theirs = suite.reference("vswitch_threshold", "ngspice")["v(b)"]
        # Of the 5 V of the supply.
        off = max(abs(a - b) for a, b in zip(found["v(b)"], theirs)) / 5
        suite.say(off <= 0.01, f"vswitch_threshold against ngspice at {len(theirs)} times: {off:.2g} of the supply off at most, 0.01 allowed")


def files(suite):
    """The points of a file are those of the netlist, and what Xyce makes of them."""
    if found := suite.run("pwl_file"):
        for name, theirs in suite.reference("pwl_file", "xyce").items():
            suite.say(max(abs(a - b) for a, b in zip(found[name], theirs)) < 1e-9, f"pwl_file: node {name} against xyce at {len(theirs)} times")
    text = (DECKS / "pwl_file.cir").read_text()
    points = re.sub(r"[,;\s]+", " ", (DECKS / "pwl_file.csv").read_text())
    results = []
    for name, deck in (("file", text), ("points", text.replace('file "pwl_file.csv"', points))):
        # The same name, because it is part of what is written.
        folder = suite.work / name
        folder.mkdir(exist_ok=True)
        (folder / "pwl.cir").write_text(deck)
        (folder / "pwl_file.csv").write_bytes((DECKS / "pwl_file.csv").read_bytes())
        subprocess.run([suite.exe, "run", "pwl.cir", "--raw", "pwl.raw", "--quiet", "--threads", "1"], cwd=folder, timeout=PATIENCE)
        raw = folder / "pwl.raw"
        results.append(b"".join(l for l in raw.read_bytes().splitlines(True) if not l.startswith(b"Date:")) if raw.exists() else None)
    suite.say(results[0] and results[0] == results[1], "pwl_file: the same bytes as with the points written in the netlist")


def judge_white(n):
    return abs(n["mean"][0]) < 0.015 and abs(n["rms"][0] - 1) < 0.015 and 0.0425 < n["beyond"][0] < 0.0485


def judge_flicker(n):
    slopes = zip(n["slope"], (0.5, 1.0, 1.5))
    return all(abs(s + exponent) < 0.05 for s, exponent in slopes) and all(abs(v - 1) < 0.15 for v in n["level"])


def judge_steps(n):
    return abs(n["down"][0] - 20e-6) < 2e-6 and abs(n["up"][0] - 40e-6) < 4e-6


def judge_distributions(n):
    # With 2 and 3 for the parameters.  Each number may be off by 1.5 % of the first.
    means, deviations = (3, 3, 5, 5), (2 / math.sqrt(3), 2, 2, math.sqrt(2))
    near = all(abs(a - b) < 0.03 for a, b in zip(n["mean"] + n["deviation"], means + deviations))
    return near and n["smallest"][0] > 1 and n["largest"][0] < 5 and n["smallest"][2] > 3 and n["smallest"][3] == 3


def noise(suite):
    """Statistics of what is drawn, for five seeds, and that ngspice's own meet the same limits."""
    for name, judge in (("noise_white", judge_white), ("noise_flicker", judge_flicker), ("noise_steps", judge_steps),
                        ("noise_random", judge_distributions)):
        seen = [suite.reference(name, "ngspice")]
        seen += [suite.run(name, "--param", f"seed={seed}") for seed in range(1, 6)]
        for who, numbers in zip(["ngspice"] + [f"seed {k}" for k in range(1, 6)], seen):
            if numbers:
                shown = " ".join(f"{key} {', '.join(f'{v:.4g}' for v in values)};" for key, values in numbers.items())
                suite.say(judge(numbers), f"{name}, {who}: {shown}")
    if found := suite.run("noise_delay"):
        theirs = suite.reference("noise_delay", "ngspice")
        same = all(v == 4 for v in found["until 25 us"]) and all(abs(v - 4) < 1e-12 for v in theirs["until 25 us"])
        moved = all(n["after it"][0] == n["after it"][1] and 0 < abs(n["after it"][0] - 4) < 0.5 for n in (found, theirs))
        suite.say(same and moved, "noise_delay: 4 V until 25 us and another value after it, as in ngspice")
    if found := suite.run("noise_filter"):
        suite.say(found["off"][0] < 1e-3, f"noise_filter: {found['off'][0]:.2g} V from the exact answer at most, for 1 V rms and 0.001 V allowed")


def operators(suite):
    """idt(), sdt(), ddt() and laplace against closed forms, and sdt() against Xyce."""
    if found := suite.run("sdt_sine"):
        for name, theirs in suite.reference("sdt_sine", "xyce").items():
            suite.within(f"sdt_sine: {name} against xyce", found[name], theirs, 1e-4)
    w = 2e3 * math.pi

    def against(name, node, wanted, size, limit):
        if found := suite.run(name):
            # The first row is the operating point, where nothing changes yet.
            off = max(abs(v - wanted(t)) for t, v in list(zip(found["time"], found[node]))[1:]) / size
            suite.say(off <= limit, f"{name}: v({node}) is {off:.2g} of {size:.4g} V off at most, {limit:g} allowed")

    against("ddt_sine", "a", lambda t: w * math.cos(w * t), w, 1e-3)
    against("ddt_sine", "b", lambda t: w * math.cos(w * t) * (2 + math.tanh(math.sin(w * t))), 2 * w, 1e-3)

    def charged(t):
        """The voltage at which 1 nF v + 0.8 nC ln(cosh(v)) is 1 mA t."""
        low, high = 0.0, 10.0
        for _ in range(60):
            v = (low + high) / 2
            low, high = (v, high) if v + 0.8 * math.log(math.cosh(v)) < 1e6 * t else (low, v)
        return low

    against("ddt_capacitor", "a", charged, 1.0, 2e-3)
    # The step takes 1 ns and so comes half of that later.
    against("ddt_inductor", "a", lambda t: math.exp(-1e6 * (t - 0.5e-9)) if t >= 1e-9 else t / 1e-9, 1.0, 2e-3)
    if found := suite.run("pll"):
        # 400 kHz at 1 MHz/V.
        before, after = found["before"][0], found["after"][0]
        suite.say(abs(before) < 4e-3 and abs(after - 0.4) < 4e-3,
                  f"pll: {before:.4f} V at the oscillator, and {after:.4f} V after the jump; 0 V and 0.4 V to 0.004 V")


def pairs(numbers):
    return [complex(re, im) for re, im in zip(numbers[::2], numbers[1::2])]


def operating_points(suite):
    """.tf, .sens and .pz."""
    for name in ("small_stage", "small_opamp"):
        got = suite.run(name)
        if not got:
            continue
        ngspice = suite.reference(name, "ngspice")
        suite.within(f"{name}: transfer function against ngspice", got["gain"], ngspice["gain"], 1e-5)
        suite.within(f"{name}: its two resistances", got["resistances"], ngspice["resistances"], 1e-5)
        ours, theirs = got["sensitivities"], ngspice["sensitivities"]
        # ngspice moves each value by a little, so what is nothing beside the others is rounding there.
        most = max(abs(v) for n, v in theirs.items() if n.endswith("_scale"))
        names = [n for n in ours if not n.startswith("rz")]
        suite.say(set(names) <= set(theirs), f"{name}: ngspice has the {len(names)} sensitivities as well")
        suite.within(f"{name}: the sensitivities", [ours[n] for n in names], [theirs.get(n, math.nan) for n in names], 1e-4)
        suite.say(all(abs(ours[n + "_scale"]) < 1e-9 * most for n in ours if n == "rz"), f"{name}: no current, no sensitivity")
        for what in ("poles", "zeros"):
            suite.within(f"{name}: {len(got[what]) // 2} {what}", pairs(got[what]), pairs(ngspice[what]), 1e-4)
        rebuilt(suite, name, got)
    tank = suite.run("small_tank")
    if tank:
        half = 1.0001e-3 / 2e-9
        fast = -(half + math.sqrt(half * half - 1.1e9))
        suite.within("small_tank: its poles are the roots of 1e-9 s^2 + 1.0001e-3 s + 1.1", tank["poles"][::2], [1.1e9 / fast, fast], 1e-9)
        rebuilt(suite, "small_tank", tank)
    ladder = suite.run("ladder")
    if ladder:
        wanted = [-4e9 * math.sin((2 * k - 1) * math.pi / 802) ** 2 for k in range(1, 201)]
        suite.within("ladder: its 200 poles", pairs(ladder["poles"]), wanted, 1e-8)


def rebuilt(suite, name, got):
    """The response from poles, zeros and its first value."""
    places = [2j * math.pi * f for f in got["frequency"]]
    wanted, poles, zeros = pairs(got["response"]), pairs(got["poles"]), pairs(got["zeros"])
    first, made = places[0], []
    for s in places:
        h = wanted[0]
        for all_of, turn in ((zeros, 1), (poles, -1)):
            for p in all_of:
                h *= ((s - p) / (first - p)) ** turn
        made.append(h)
    suite.within(f"{name}: the response of .ac over {math.log10(got['frequency'][-1] / got['frequency'][0]):.0f} decades, from poles and zeros", made, wanted, 1e-6)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--work", required=True, type=Path)
    parser.add_argument("exe", type=Path)
    args = parser.parse_args()
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    suite = Suite(os.fspath(args.exe.resolve()), work)
    switches(suite)
    files(suite)
    noise(suite)
    operators(suite)
    operating_points(suite)
    good = sum(suite.verdicts)
    print(f"{good} of {len(suite.verdicts)} checks pass")
    return 0 if good == len(suite.verdicts) else 1


if __name__ == "__main__":
    sys.exit(main())
