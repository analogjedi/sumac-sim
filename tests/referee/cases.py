# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""The benchmark circuits: which signals are compared and which quantities are
derived from them.

Every derived quantity carries the number its error is divided by, so that all
errors are fractions and can be compared: 0.01 is one percent.
"""
import importlib.util
import inspect
from dataclasses import dataclass
from pathlib import Path

import measure as m

CIRCUITS = Path(__file__).resolve().parent / "circuits"


@dataclass
class Probe:
    name: str
    view: tuple = None        # compare only this part: a method of Reading that
                              # returns (axis, values), and its arguments
    scale: float = None       # divide errors by this; default: reference swing
    floor: float = 0.05       # smallest swing used as a scale, volts or amps


@dataclass
class Case:
    name: str
    probes: list
    netlist: str = None
    generator: tuple = None   # (script, function, size) instead of a netlist file
    measures: object = None   # function(reading, axis, data) -> {name: (value, scale)}
    also: tuple = ()          # signals the measures need beyond the compared ones
    period: float = None      # transient: the time that counts as 100 %, one
                              # cycle of the stimulus or of the oscillation
    ref_step: float = None    # largest step of the first reference level
    ref_options: str = None   # ngspice's absolute tolerances for references,
                              # if not the usual ones
    about: str = ""
    slow: bool = False        # a tight run takes many minutes

    def text(self):
        if self.generator:
            script, function, size = self.generator
            spec = importlib.util.spec_from_file_location(script[:-3], CIRCUITS / script)
            module = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(module)
            return getattr(module, function)(size)
        return (CIRCUITS / self.netlist).read_text()


def rel(value):
    """A quantity whose error is taken relative to its own size."""
    return (value, None)


def opamp_ac(r, f, d):
    gain, ugf, margin = m.loop_quantities(f, d["out"])
    # 8.686 dB is a factor of e, so the error reads as a relative gain error.
    return {"dc_gain_db": (gain, 8.686), "unity_gain_hz": rel(ugf), "phase_margin_deg": (margin, 90.0)}


def opamp_step(r, t, d):
    out = d["out"]
    up = r.first_crossing(t, out, 0.9, True, 50e-9, "out")
    down = r.first_crossing(t, out, 0.9, False, up, "out")
    # The input starts to fall at 251 ns: every simulator has a point there.
    high = r.at(t, out, 251e-9)
    return {"rise_delay_s": rel(up - 50.5e-9), "fall_delay_s": rel(down - 251.5e-9),
            "high_v": (high, 0.2), "overshoot_v": (r.peak(t, out, 50e-9, 251e-9) - high, 0.2)}


def strongarm(r, t, d):
    out = {}
    diff = [p - n for p, n in zip(d["outp"], d["outn"])]
    apart = [abs(v) for v in diff]
    for k in range(8):
        edge = 1.025e-9 + 2e-9 * k            # middle of the rising clock edge
        sample = edge + 0.9e-9                # just before the clock falls
        v = r.at(t, diff, sample)
        out[f"decision_{k}"] = (1.0 if v > 0.9 else -1.0 if v < -0.9 else 0.0, "exact")
        done = r.first_crossing(t, apart, 0.9, True, edge, f"comparator cycle {k}")
        out[f"delay_{k}_s"] = rel(done - edge)
    return out


def bandgap_temp(r, temp, d):
    v = d["vref"]
    centre = r.at(temp, v, 27.0)
    spread = max(v) - min(v)
    return {"vref_27c_v": rel(centre), "tempco_ppm_per_k": rel(spread / centre / (temp[-1] - temp[0]) * 1e6)}


def bandgap_startup(r, t, d):
    v = d["vref"]
    final = v[-1]
    if final < 0.8:
        raise ValueError(f"bandgap did not start: vref ends at {final:.3f} V")
    return {"final_v": rel(final), "t90_s": rel(r.first_crossing(t, v, 0.9 * final, True, 0.0, "vref"))}


def ring31(r, t, d):
    rises = r.crossings(t, d["n1"], 0.9, True, 0.5e-9)
    if len(rises) < 5:
        raise ValueError(f"the ring does not oscillate: {len(rises)} rising edges")
    # The first rise of n1 ends the first trip round the ring; en rises at 225 ps.
    # The current is averaged over whole periods, wherever a drifting phase has
    # put them.
    start, stop = rises[2], rises[-1]
    return {"frequency_hz": rel((len(rises) - 3) / (stop - start)), "first_trip_s": rel(rises[0] - 225e-12),
            "supply_current_a": rel(-r.mean(t, d["i(vdd)"], start, stop))}


def chargepump_pll(r, t, d):
    vc = d["vc"]
    return {"vc_end_v": (r.at(t, vc, 200e-9), 0.1),
            "step_per_cycle_v": rel((r.at(t, vc, 192e-9) - r.at(t, vc, 92e-9)) / 10),
            "cp_ripple_v": rel(r.peak_to_peak(t, d["cp"], 190e-9, 200e-9))}


def dickson(r, t, d):
    v = d["out"]
    final = r.mean(t, v, 3.9e-6, 4e-6)
    return {"vout_v": rel(final), "ripple_v": rel(r.peak_to_peak(t, v, 3.9e-6, 4e-6)),
            "t90_s": rel(r.first_crossing(t, v, 0.9 * final, True, 0.0, "out"))}


def sc_integrator(r, t, d):
    v = d["out"]
    return {"swing_v": rel(r.peak_to_peak(t, v, 1e-6, 10e-6)),
            "out_5us_v": (r.at(t, v, 5.24e-6), 0.08), "out_10us_v": (r.at(t, v, 9.99e-6), 0.08)}


def buck(r, t, d):
    v, i = d["out"], d["i(vin)"]
    vout = r.mean(t, v, 18e-6, 20e-6)
    iin = -r.mean(t, i, 18e-6, 20e-6)
    return {"vout_avg_v": rel(vout), "ripple_v": rel(r.peak_to_peak(t, v, 19e-6, 20e-6)),
            "startup_peak_v": rel(r.peak(t, v, 0.0, 20e-6)), "input_current_a": rel(iin),
            # Power stage only: the gate drivers have their own supply.
            "efficiency": (vout * vout / 3.0 / (3.3 * iin), 1.0)}


def adder(r, t, d):
    # Carry clock 0 rises at 500 ps (50 ps edge) and ripples to the last bit.
    done = r.first_crossing(t, d["co0_3"], 0.9, True, 0.5e-9, "co0_3")
    return {"carry_delay_s": rel(done - 0.525e-9), "supply_current_a": rel(-r.mean(t, d["i(vdd)"], 0.0, 8e-9))}


def _p(*names, **kw):
    return [Probe(n, **kw) for n in names]


def _adders(name, function, size, about, probes=(), **kw):
    last = max(1, round(size / 112)) - 1
    return Case(name, _p("co0_3", "s0_3", *([f"co{last}_3"] if last else []), *probes),
                generator=("gen_adder.py", function, size), measures=adder, also=("i(vdd)",),
                period=2e-9, ref_step=10e-12, about=about, **kw)


CASES = [
    Case("opamp_op", _p("out", "ib", "x1.tail", "x1.n1", "x1.n2", scale=1.8) + _p("i(vdd)", floor=1e-9),
         netlist="opamp_op.cir", about="two-stage op-amp, operating point"),
    Case("opamp_ac", _p("out"), netlist="opamp_ac.cir", measures=opamp_ac, about="open-loop gain and phase"),
    Case("opamp_step", _p("out"), netlist="opamp_step.cir", measures=opamp_step, period=200e-9, ref_step=0.4e-9,
         about="unity-gain step response"),
    Case("strongarm", _p("outp", "outn"), netlist="strongarm.cir", measures=strongarm, period=2e-9, ref_step=4e-12,
         about="clocked comparator, 8 decisions"),
    Case("bandgap_op", _p("vref", "a", "b", "pg", scale=1.8) + _p("i(vdd)", floor=1e-9),
         netlist="bandgap_op.cir", about="bandgap operating point"),
    Case("bandgap_temp", _p("vref", scale=1.2), netlist="bandgap_temp.cir", measures=bandgap_temp,
         about="bandgap, -40 to 125 C"),
    Case("bandgap_startup", _p("vref", "pg"), netlist="bandgap_startup.cir", measures=bandgap_startup,
         period=5e-6, ref_step=40e-9, about="bandgap start-up on a supply ramp"),
    Case("ring31", _p("n1", view=("one_cycle", 0.9, 10e-9)), netlist="ring31.cir",
         measures=ring31, also=("i(vdd)",), period=1.0, ref_step=4e-12, about="31-stage ring oscillator"),
    Case("chargepump_pll", _p("cp", "vc"), netlist="chargepump_pll.cir", measures=chargepump_pll, period=10e-9,
         ref_step=40e-12, about="PLL charge pump into a loop filter"),
    Case("dickson", _p("out", "n4"), netlist="dickson.cir", measures=dickson, period=50e-9, ref_step=200e-12,
         about="4-stage voltage multiplier, 5 V devices"),
    Case("sc_integrator", _p("out", "inn"), netlist="sc_integrator.cir", measures=sc_integrator, period=500e-9,
         ref_step=1e-9, about="switched-capacitor integrator"),
    Case("buck", _p("out") + _p("sw", view=("window", 19.8e-6, 20e-6)), netlist="buck.cir", measures=buck,
         also=("i(vin)",), period=100e-9, ref_step=200e-12, about="buck converter, 200 cycles",
         # The usual 1e-13 A is lost in the rounding of a circuit of amperes
         # and nanocoulombs: ngspice cuts its step to nothing.
         ref_options="abstol=1e-10 vntol=1e-6 chgtol=1e-14 trtol=1"),
    _adders("adder_100", "netlist", 100, "ripple adders, about 100 transistors"),
    _adders("adder_1000", "netlist", 1000, "ripple adders, about 1000 transistors"),
    _adders("adder_1000_rc", "extracted", 1000, "the same with supply meshes and wire parasitics", ["p13_4"]),
    _adders("adder_10000", "netlist", 10000, "ripple adders, about 10000 transistors", slow=True),
]


def get(name):
    for c in CASES:
        if c.name == name:
            return c
    raise SystemExit(f"unknown case '{name}'; known: {', '.join(c.name for c in CASES)}")


def definition(case):
    """Everything about a case besides its netlist that a stored reference
    depends on, as text."""
    source = inspect.getsource(case.measures) if case.measures else ""
    return repr((case.probes, case.period, source))


def signals(case):
    return [p.name for p in case.probes] + list(case.also)
