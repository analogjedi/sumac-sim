#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Make the reference tables for the BSIM4 tests with ngspice.

    python3 -I generate.py --ngspice PATH/ngspice --library PATH/sky130.lib.spice

Extracts SKY130 model cards, writes small self-contained decks that load in
milliseconds, runs ngspice with very tight tolerances, and stores what it found
in `sky130.txt` / `sky130.f64`, `options.txt` / `options.f64`, `version46.txt` /
`version46.f64` and `selectors.txt` / `selectors.f64` next to this script. The `.txt`
files describe the transistors and the columns; the `.f64` files hold the numbers as
little-endian doubles, so nothing is lost to rounding.

`limiting.txt` / `limiting.f64` take an ngspice built with `log-limiting.patch`:

    python3 -I generate.py --logging-ngspice PATH/ngspice --library PATH/sky130.lib.spice

Only the Python standard library is needed.
"""

import argparse
import math
import os
import re
import struct
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from sky130_cards import Library  # noqa: E402

COMMON = ".option gmin=1e-12 itl1=1000 itl2=1000 "
# The voltage tolerances decide. The one for currents only has to stay above the
# rounding noise of a contact resistance: 24 S times one ulp of 5 V is 2e-14 A.
TIGHT = COMMON + "reltol=1e-12 vntol=1e-14 abstol=1e-13"
# In noise analysis ngspice adds inner nodes behind 1000 S if there is no
# contact resistance. One ulp of 2.5 V across those is 4e-13 A, and that is a
# nanovolt across the load.
WITH_LOAD = COMMON + "reltol=1e-9 vntol=1e-10 abstol=1e-11"
NOTICE = """\
# Reference results from ngspice for the tests of sumac-bsim4.
# Made by generate.py; do not edit by hand.
#
# The model cards come from the SkyWater SKY130 process design kit:
#   Copyright 2020 The SkyWater PDK Authors
#   Licensed under the Apache License, Version 2.0; you may obtain a copy of the
#   License at https://www.apache.org/licenses/LICENSE-2.0
# Changes: expressions were evaluated for the nominal process (section tt), so
# that every parameter is a plain number.
"""

# Quantities to record besides voltages and terminal currents. Of the 16
# capacitances, those of the source row and column follow from the others.
INTERNALS = (
    "id gm gds gmbs ibd ibs gbd gbs isub igidl igisl vth vdsat vdseff vgsteff "
    "cgg cgd cgb cdg cdd cdb cbg cbd cbb capbd capbs qg qb qd qs cgdo cgso gcrg"
).split()
# In a DC sweep ngspice's version 4.6 leaves the charges out and reports zeros.
# There the admittances have to do.
WITHOUT_CHARGES = "id gm gds gmbs ibd ibs gbd gbs isub igidl igisl vth vdsat vdseff vgsteff gcrg".split()


def bin_card(lib, subckt, l, w, nf):
    """The card ngspice picks for a transistor, sizes in micrometres."""
    found = []
    for name in lib.subckts[subckt]["cards"]:
        kind, p = lib.card(subckt, name, l=l, w=w, nf=nf)
        length, width = l * 1e-6, w * 1e-6 / nf
        if p["lmin"] <= length * (1 + 1e-9) < p["lmax"] and p["wmin"] <= width * (1 + 1e-9) < p["wmax"]:
            found.append((name, kind, p))
    if len(found) != 1:
        raise SystemExit(f"{subckt} l={l} w={w}: {len(found)} bins match")
    return found[0]


def schematic(l, w, nf):
    """Instance parameters as the SkyWater schematic symbols compute them."""
    f = w / nf
    drains, sources = int((nf + 1) / 2), int((nf + 2) / 2)
    return {
        "l": l * 1e-6,
        "w": w * 1e-6,
        "nf": nf,
        "ad": drains * f * 0.29 * 1e-12,
        "as": sources * f * 0.29 * 1e-12,
        "pd": 2 * drains * (f + 0.29) * 1e-6,
        "ps": 2 * sources * (f + 0.29) * 1e-6,
        "nrd": 0.29 / w,
        "nrs": 0.29 / w,
    }


# subcircuit, voltage range, [(l, w, nf, further instance parameters)]
SKY130 = [
    ("nfet_01v8", 1.95, [
        (0.15, 0.42, 1, {}), (0.15, 1, 1, {}), (0.5, 2, 1, {}), (0.25, 10, 4, {"m": 3}), (8, 1, 1, {}),
        (0.15, 2, 2, {"sa": 0.5e-6, "sb": 0.8e-6, "sd": 0.28e-6, "delvto": 0.013, "mulu0": 0.97}),
        (0.15, 1, 1, {"ad": 0, "pd": 0}),
    ]),
    ("pfet_01v8", 1.95, [
        (0.15, 0.55, 1, {}), (0.15, 1.12, 1, {"delvto": -0.02}), (0.35, 6, 2, {}), (1, 5, 1, {}), (8, 7, 1, {}),
    ]),
    ("nfet_01v8_lvt", 1.95, [(0.15, 1, 1, {}), (0.5, 3, 1, {}), (0.18, 9, 3, {}), (4, 7, 1, {})]),
    ("pfet_01v8_hvt", 1.95, [(0.15, 1.12, 1, {}), (0.15, 0.36, 1, {}), (0.5, 4, 2, {}), (8, 5, 1, {})]),
    ("nfet_g5v0d10v5", 5.5, [(0.5, 0.42, 1, {}), (0.5, 5, 1, {}), (0.6, 14, 2, {}), (4, 1, 1, {})]),
    ("pfet_g5v0d10v5", 5.5, [(0.5, 0.42, 1, {}), (0.5, 5, 1, {}), (1, 30, 2, {}), (8, 1, 1, {})]),
    ("nfet_g5v0d16v0__base", 5.5, [
        (0.7, 5, 1, {"ad": 0, "pd": 0, "sa": 0.28e-6, "sb": 1.585e-6}), (2.2, 20, 1, {}),
    ]),
    ("pfet_g5v0d16v0__base", 5.5, [(0.66, 10, 1, {}), (2.16, 50, 1, {})]),
    ("rf_nfet_01v8_bm02", 1.95, [
        (0.15, 1.65, 1, {"ad": 0.231e-12, "pd": 1.93e-6, "as": 0.462e-12, "ps": 3.86e-6,
                         "nrd": 72.8, "nrs": 36.4, "m": 2}),
        (0.18, 1.65, 1, {"ad": 0.495e-12, "pd": 3.9e-6, "as": 0, "ps": 0, "nrd": 36.4, "nrs": 0, "m": 2}),
    ]),
    ("rf_pfet_01v8_bm02", 1.95, [(0.18, 1.65, 1, {"nrd": 72.8, "nrs": 36.4})]),
    ("rf_nfet_g5v0d10v5_bm10", 5.5, [(0.5, 3.01, 1, {})]),
]


def sky130_transistors(lib):
    all_ = []
    for short, vmax, sizes in SKY130:
        subckt = "sky130_fd_pr__" + short
        for l, w, nf, extra in sizes:
            name, kind, p = bin_card(lib, subckt, l, w, nf)
            instance = schematic(l, w, nf)
            instance.update(extra)
            card = name.replace("sky130_fd_pr__", "")
            all_.append({"card": card, "kind": kind, "params": p, "instance": instance, "vmax": vmax, "group": short})
    return all_


BASIC = {"level": 54, "version": 4.5, "tnoimod": 1}
# Cards that leave almost everything at its default, each with a few parameters
# that switch on an equation the SKY130 cards do not use: name, polarities, card
# parameters, instance parameters.
OPTION_CARDS = [
    ("defaults", "np", {}, {}),
    ("mobility_1", "np", {"mobmod": 1, "ud": 1e12}, {}),
    ("no_coulomb", "n", {"ud": 0}, {}),
    ("doping_gamma", "n", {"gamma1": 0.6, "gamma2": 0.3, "vbm": -4, "xt": 1.2e-7}, {}),
    ("doping_vbx", "p", {"ndep": 3e17, "nsub": 2e16, "vbx": 1.5, "vbm": 5}, {}),
    ("k1_only", "n", {"k1": 0.45}, {}),
    ("k2_only", "p", {"k2": 0.01}, {}),
    ("flat_band", "np", {"vfb": -0.9, "k1": 0.5, "k2": -0.02}, {}),
    ("both_vfb_vth0", "n", {"vfb": -0.95, "vth0": 0.55, "k1": 0.5, "k2": -0.02}, {}),
    ("oxides", "n", {"toxe": 4e-9, "toxp": 3.5e-9, "toxm": 3.8e-9, "ngate": 8e19, "phin": 0.05}, {}),
    ("oxide_dtox", "p", {"toxp": 3e-9, "dtox": 0.5e-9, "ngate": 1e20}, {}),
    ("per_cubic_metre", "n", {"ndep": 2.4e23, "nsd": 2e26, "ngate": 9e25, "k1": 0.5, "k2": 0}, {}),
    ("source_velocity", "np", {"vtl": 1.2e5, "xn": 4, "lc": 8e-9}, {"l": 0.2e-6}),
    ("overshoot", "np", {"lambda": 2e-5, "vsat": 9e4}, {"l": 0.2e-6}),
    ("pocket", "n", {"dvtp0": 2e-7, "dvtp1": 0.4, "minv": 0.3, "voffl": -1e-9}, {}),
    ("early_voltages", "np",
     {"pdits": 0.06, "pditsl": 4e5, "pditsd": 0.9, "fprout": 200, "pvag": 1.5, "pdiblcb": 0.2, "delta": 0.02,
      "pscbe1": 3e8, "pscbe2": 3e-6}, {"l": 0.3e-6}),
    ("negative_corners", "n", {"pvag": -8, "pdiblcb": 0.5, "keta": 0.3, "etab": 0.6, "dvt2": 0.4}, {"l": 0.25e-6}),
    ("saturation_up", "n", {"a1": 0.12, "a2": 0.7}, {}),
    ("saturation_down", "p", {"a1": -0.08, "a2": 0.9}, {}),
    ("bulk_charge", "n", {"ags": 0.3, "b0": 1e-7, "b1": 1e-8, "a0": 1.4}, {}),
    ("narrow", "n", {"dvt0w": 1.1, "dvt2w": -0.02, "k3b": 2, "dwg": 2e-9, "dwb": 3e-9}, {"w": 0.4e-6}),
    ("ionisation", "np", {"alpha0": 1e-7, "alpha1": 0.4, "beta0": 14}, {"l": 0.4e-6}),
    ("leakage", "np", {"agidl": 2e-9, "bgidl": 1.9e9, "cgidl": 0.4, "egidl": 0.4}, {}),
    ("no_rds", "n", {"rdsw": 0}, {}),
    ("rds_channel", "p", {"rdsw": 400, "rdswmin": 20, "prwg": 0.3, "prwb": 0.1, "wr": 0.9, "prt": 30}, {}),
    ("rds_outside", "np",
     {"rdsmod": 1, "rdw": 150, "rsw": 90, "rdwmin": 10, "rswmin": 20, "prwg": 0.4, "prwb": 0.15, "rsh": 8, "prt": 20,
      "ngate": 1e20, "vfbsdoff": 0.05, "tvfbsdoff": 1e-3}, {"nrd": 1.5, "nrs": 2, "nf": 2}),
    ("diffusion_squares", "n", {"rsh": 12}, {"nrd": 2, "nrs": 0}),
    ("body_network", "n", {"rbodymod": 1, "rbdb": 20, "rbpb": 70, "rbsb": 30, "rbps": 40, "rbpd": 1e-4}, {}),
    ("gate_network", "np",
     {"rgatemod": 3, "rshg": 5, "ngcon": 2, "xgw": 0.1e-6, "xgl": 0.02e-6, "xrcrg1": 9, "xrcrg2": 1.3}, {"nf": 2}),
    ("everything_resistive", "n", {"rgatemod": 3, "rbodymod": 1, "rdsmod": 1, "rsh": 5}, {"nrd": 1, "nrs": 1}),
    ("split_even", "n", {"xpart": 0.5}, {}),
    ("split_drain_none", "np", {"xpart": 1}, {}),
    ("no_intrinsic_charge", "n", {"xpart": -1}, {}),
    ("overlap", "p",
     {"cgdo": 2e-10, "cgso": 3e-10, "cgbo": 1e-12, "cgdl": 1.5e-10, "cgsl": 1e-10, "ckappas": 0.7, "ckappad": 0.5,
      "cf": 5e-11}, {}),
    ("overlap_length", "n", {"dlc": 5e-9, "dwc": 3e-9, "cgdl": 1e-11, "clc": 2e-7, "cle": 0.7}, {}),
    ("charge_shape", "n", {"acde": 0.6, "moin": 11, "noff": 1.3, "voffcv": 0.03}, {}),
    ("junctions", "np",
     {"jss": 3e-5, "jsws": 2e-11, "jswgs": 1e-11, "jsd": 5e-5, "njs": 1.1, "njd": 1.05, "xtis": 2.5, "ijthsfwd": 1e-3,
      "cjs": 8e-4, "cjsws": 3e-10, "cjswgs": 2e-10, "cjd": 9e-4, "mjs": 0.4, "mjsws": 0.5, "mjswgd": 0.2, "pbs": 0.8,
      "pbsws": 0.9, "pbswgd": 0.6, "tcj": 1e-3, "tcjsw": 5e-4, "tcjswg": 7e-4, "tpb": 1.5e-3, "tpbsw": 1e-3,
      "tpbswg": 1e-3}, {}),
    ("traps", "n",
     {"jtss": 2e-4, "jtssws": 3e-10, "jtsswgs": 1e-9, "jtsd": 1e-4, "njts": 22, "njtssw": 18, "tnjts": 0.1,
      "xtss": 0.1, "vtss": 6, "vtsswgs": 4}, {}),
    ("temperature", "np",
     {"kt1l": 1e-9, "ua1": 2e-9, "uc1": -5e-11, "ud1": 1e13, "at": 4e4, "ute": -1.3, "tvoff": 2e-3, "up": 0.1,
      "lp": 1e-7}, {}),
    ("stress", "np",
     {"ku0": 2e-8, "kvsat": 0.3, "tku0": 0.1, "kvth0": 3e-9, "lkvth0": 1e-8, "wkvth0": 2e-8, "pkvth0": 1e-15,
      "llodvth": 1.1, "wlodvth": 0.9, "lku0": 1e-8, "wku0": 1e-8, "pku0": 1e-15, "llodku0": 1, "wlodku0": 1,
      "wlod": 1e-8, "stk2": 1e-9, "lodk2": 1.2, "steta0": 1e-9, "lodeta0": 0.8, "saref": 1.2e-6, "sbref": 1.5e-6},
     {"sa": 0.4e-6, "sb": 0.9e-6, "sd": 0.3e-6, "nf": 3}),
    ("well_distance", "n", {"wpemod": 1, "kvth0we": 2e-3, "k2we": 1e-3, "web": 100, "wec": -50, "scref": 1.1e-6},
     {"sc": 2e-6}),
    ("well_integrals", "p", {"wpemod": 1, "kvth0we": -3e-3, "k2we": 1e-3, "web": 100, "wec": -50},
     {"sca": 0.5, "scb": 0.02, "scc": 0.004}),
    # The same values out of range, pulled back into it and used as they are.
    ("checked", "n", {"paramchk": 1, "a1": 0.1, "a2": 1.2, "prwg": -0.1}, {}),
    ("unchecked", "n", {"paramchk": 0, "a1": 0, "a2": 1.2, "prwg": -0.1}, {}),
    ("layout_1", "n", {"dmcg": 0.2e-6, "dmci": 0.15e-6, "dmcgt": 0.02e-6}, {"nf": 1}),
    ("layout_2", "p", {"dmcg": 0.2e-6, "dmci": 0.15e-6, "dwj": 1e-8}, {"nf": 2}),
    ("layout_3", "n", {"dmcg": 0.2e-6}, {"nf": 3}),
    ("layout_4", "n", {"dmcg": 0.2e-6, "dmci": 0.15e-6}, {"nf": 4}),
    ("size_offsets", "n",
     {"xl": 1e-8, "xw": -2e-8, "lint": 1e-8, "wint": 2e-8, "ll": 1e-15, "lw": 2e-15, "lwl": 1e-21, "wl": 1e-15,
      "ww": 1e-15, "wwl": 1e-21, "lln": 1, "lwn": 1.05, "llc": 2e-15, "wwc": 3e-15, "dwj": 1e-8}, {"nf": 2}),
    ("binning_um", "n",
     {"binunit": 1, "lvth0": 0.02, "wvth0": -0.01, "pvth0": 0.003, "lk1": 0.02, "k1": 0.5, "k2": -0.01, "wu0": 1e-3,
      "lvsat": 2e3, "pua": 1e-11, "lcgdl": 1e-12, "wckappad": 0.05, "lnsd": 1e19}, {"l": 0.4e-6, "w": 1.2e-6}),
    ("binning_m", "p",
     {"binunit": 2, "lvth0": 2e-8, "wvth0": -1e-8, "pvth0": 3e-15, "lnfactor": 3e-7, "wvoff": 1e-9, "leta0": 1e-8,
      "wdrout": 1e-8, "lpclm": 1e-7}, {"l": 0.4e-6, "w": 1.2e-6}),
    # Derived quantities with a sign that nobody intends, but that binning
    # produces next to the sizes the card was fitted for.
    ("dibl_rout_negative", "np", {"pdiblc1": 0.1, "pdiblc2": -0.05}, {"l": 0.5e-6}),
    ("dibl_rout_zero", "n", {"pdiblc1": 0, "pdiblc2": 0}, {}),
    ("rdsw_negative", "n", {"binunit": 2, "rdsw": 100, "lrdsw": -6e-5, "rdswmin": 20, "prt": 400}, {"l": 0.4e-6}),
    ("back_scattering", "n", {"vtl": 1.2e5, "xn": 1.5}, {"l": 0.2e-6}),
    # Limits that hold whatever paramchk says.
    ("always_checked", "n",
     {"paramchk": 0, "mjs": 1.2, "mjsws": 1.1, "mjswgd": 0.99, "tnoia": -0.5, "rnoib": -0.1}, {}),
]


# What version 4.6 does differently.
VERSION_46_CARDS = [
    ("defaults_46", "np", {}, {}),
    ("coulomb_46", "np", {"ud": 1e14}, {}),
    ("coulomb_mobility_1_46", "n", {"ud": 1e14, "mobmod": 1}, {}),
    # Version 4.5 has no current at one gate voltage with such a threshold.
    ("negative_threshold_46", "np", {"ud": 1e14, "vth0": -0.4}, {}),
    ("overshoot_46", "np", {"lambda": 2e-5, "vsat": 9e4}, {"l": 0.2e-6}),
    ("source_leakage_46", "np", {"agisl": 3e-9, "bgisl": 1.7e9, "cgisl": 0.3, "egisl": 0.3}, {}),
    ("drain_leakage_46", "n", {"agidl": 3e-9, "bgidl": 1.7e9, "cgidl": 0.3, "egidl": 0.3, "agisl": 0}, {}),
    ("both_leakages_46", "np",
     {"agidl": 2e-9, "bgidl": 1.9e9, "cgidl": 0.4, "egidl": 0.4, "agisl": 5e-9, "bgisl": 1.5e9, "cgisl": 0.7,
      "egisl": 0.2}, {}),
    ("same_leakage_46", "n",
     {"binunit": 2, "agidl": 2e-9, "lagidl": 5e-16, "bgidl": 1.9e9, "wbgidl": 100, "cgidl": 0.4, "egidl": 0.4,
      "pegidl": 1e-14}, {"l": 0.4e-6}),
    ("avalanche_off_46", "n", {"pscbe1": -1e8, "pscbe2": 3e-6}, {"l": 0.3e-6}),
    ("oxide_46", "np", {"epsrox": 3.7}, {}),
    ("no_junctions_46", "n", {}, {"ad": 0, "as": 0, "pd": 0, "ps": 0}),
    ("short_perimeters_46", "p", {"jsws": 1e-11, "cjsws": 3e-10}, {"ad": 1e-12, "as": 2e-12, "pd": 1e-6, "ps": 9e-6}),
    ("junction_limits_46", "n", {"ijthsfwd": 0, "ijthdfwd": -1, "cjsws": -1e-10}, {"as": 2e-12, "ps": 9e-6}),
    ("traps_46", "np",
     {"jtss": 2e-4, "jtssws": 3e-10, "jtsswgs": 1e-9, "jtsd": 1e-4, "njts": 22, "njtssw": 18, "tnjts": 0.1,
      "njtsd": 17, "njtsswd": 21, "njtsswgd": 19, "tnjtsd": 0.05, "tnjtsswd": 0.02, "tnjtsswgd": 0.03,
      "jtweff": 2e-6, "xtss": 0.1, "vtss": 6, "vtsswgs": 4}, {}),
    ("noise_46", "np", {"rnoia": 0.7, "rnoib": 0.9, "tnoib": 9, "rsh": 40}, {"nrd": 1, "nrs": 2, "l": 0.3e-6}),
]


# The values of `diomod`, `tnoimod`, `geomod` and `rgeomod` that no SKY130 card uses. The
# breakdown lies where the bias points reach it, and that of `diomod = 0`, which nothing
# limits, just within.
BREAKDOWN = {"jss": 1e-5, "jsws": 1e-11, "njs": 1.05, "njd": 1.1, "xjbvs": 0.7, "xjbvd": 3}
SELECTOR_CARDS = [
    ("limited", "np", dict(BREAKDOWN, diomod=2, bvs=1.4, bvd=1.1, ijthsfwd=1e-3, ijthsrev=1e-4, ijthdrev=2e-3), {}),
    ("limited_defaults", "n", {"diomod": 2, "bvs": 2.2}, {"nf": 2}),
    ("limited_early", "n", dict(BREAKDOWN, diomod=2, bvs=0.3, bvd=0.6), {}),
    ("limited_resistive", "n", dict(BREAKDOWN, diomod=2, bvs=1.4, rbodymod=1, rgatemod=3, rdsmod=1), {"nf": 2}),
    ("resistanceless", "np", dict(BREAKDOWN, diomod=0, bvs=4.2, bvd=4.1), {}),
    ("resistanceless_whole", "n", {"diomod": 0, "xjbvs": 0}, {}),
    ("charge_noise", "np", {"tnoimod": 0, "ntnoi": 1.4}, {}),
    ("charge_noise_short", "np", {"tnoimod": 0, "rsh": 12, "xpart": 1, "k1": 0.6, "keta": -0.1, "clc": 3e-7},
     {"l": 0.3e-6, "nf": 2, "nrd": 2, "nrs": 1}),
    ("charge_noise_no_rds", "n", {"tnoimod": 0, "rdsw": 0}, {"nf": 3}),
    ("charge_noise_outside", "np", {"tnoimod": 0, "rdsmod": 1, "rdw": 150, "rsw": 90, "rsh": 8},
     {"nrd": 1.5, "nrs": 2, "nf": 2}),
    ("charge_noise_everything", "n", {"tnoimod": 0, "rdsmod": 1, "rgatemod": 3, "rbodymod": 1}, {"nf": 2}),
]
LAYOUT = {
    "dmcg": 0.2e-6, "dmci": 0.15e-6, "dmdg": 0.11e-6, "dmcgt": 0.02e-6, "dwj": 1e-8, "rsh": 30, "jsws": 1e-11,
    "cjswgs": 1e-10, "tnoimod": 0, "rdsw": 0,
}


def layouts():
    """Every `geomod` with odd and even numbers of fingers, and with `min`. A resistance goes
    with it, but not where ngspice counts other ends for the resistance than for the area: a
    merged end at a node that has none, or none where there are two, and two ends for the one
    of a single finger with `geomod` 9 and 10."""
    cards = [("ends", "n", LAYOUT, {"geomod": 0, "rgeomod": 1})]
    for geomod in range(1, 11):
        for nf, few in ((1, 0), (2, 0), (2, 1), (3, 0), (4, geomod % 2)):
            merged = {4: (), 5: (1,), 6: (), 7: (0,), 8: ()}.get(geomod, (0, 1))
            contacts = 1 if (nf % 2 and (nf > 1 or geomod < 9)) or (nf % 2 == 0 and few in merged) else 0
            instance = {"geomod": geomod, "rgeomod": contacts, "nf": nf, "min": few}
            if geomod == 3:
                instance["nrs"] = 0.5  # counts before the drawing
            cards.append(("ends", "n", LAYOUT, instance))
    cards.append(("ends_on_card", "p", dict(LAYOUT, geomod=1, rgeomod=1), {"nf": 2}))
    cards.append(("contacts_on_line", "n", {"tnoimod": 0, "rgatemod": 3, "rshg": 5}, {"xgw": 0.2e-6, "ngcon": 2}))
    # Without a length a merged end does not count.
    cards.append(("ends_without_dmdg", "n", dict(LAYOUT, dmdg=0, rsh=3000), {"geomod": 4, "rgeomod": 1, "nf": 3}))
    return cards


def option_transistors(cards=OPTION_CARDS, basic=BASIC):
    all_ = []
    for name, polarities, params, extra in cards:
        for polarity in polarities:
            p = dict(basic)
            p.update(params)
            # The numbers above are written for NMOS.
            if polarity == "p":
                for n in ("vth0", "lvth0", "wvth0", "pvth0"):
                    if n in p:
                        p[n] = -p[n]
            instance = {"l": 1e-6, "w": 4e-6, "nf": 1}
            instance.update(extra)
            all_.append({
                "card": f"{name}_{polarity}", "kind": polarity + "mos", "params": p, "instance": instance, "vmax": 2.5,
                "group": name,
            })
    return all_


def halton(index, base):
    f, r = 1.0, 0.0
    while index > 0:
        f /= base
        r += f * (index % base)
        index //= base
    return r


def bias_points(t, n, offset, turn=0):
    """Voltages of d, g, s, b for n points. Half are typical corners, beginning
    with number `turn`; the others are spread over all quadrants, with drain and
    source exchanged and with body bias either way."""
    v, sign = t["vmax"], (1 if t["kind"] == "nmos" else -1)
    typical = [
        (v, v, 0, 0),  # on
        (0.05, v, 0, 0),  # triode
        (0, 0.5 * v, 0, 0),  # no drain voltage at all
        (v, 0, 0, 0),  # off
        (v, -0.3 * v, 0, 0),  # gate-induced leakage
        (0.5 * v, 0.2 * v, 0, -0.5 * v),  # below threshold, reverse body bias
        (0, v, v, 0),  # drain and source exchanged
        (0, -v, 0, 0),  # accumulation
        (0.4 * v, 0.6 * v, 0, 0.5),  # forward body bias
        (1e-6, 0.7 * v, 0, 0),  # nearly no drain voltage
        (0.3 * v, 0.8 * v, 0.3 * v + 1e-3, 0),  # slightly reversed
        (-0.7, 0.5 * v, 0, 0),  # drain junction conducts
    ]
    points = [typical[(turn + i) % len(typical)] for i in range(n // 2)]
    k = offset
    while len(points) < n:
        k += 1
        s = 0.0 if k % 2 else halton(k, 2) * v
        d = halton(k, 3) * v
        g = s + (halton(k, 5) * 1.4 - 0.3) * v
        b = min(s, d) + 0.5 - halton(k, 7) * (0.8 * v + 0.5)
        points.append(tuple(round(x, 4) for x in (d, g, s, b)))
    return [tuple(sign * x for x in p) for p in points]


def number(x):
    return repr(float(x))


def device_lines(k, t):
    """Model and transistor number k, between nodes d<k> g<k> s<k> b<k>."""
    items = [f"{n}={number(v)}" for n, v in t["params"].items()]
    lines = [f".model mod{k} {t['kind']} ("]
    lines += ["+ " + " ".join(items[i : i + 6]) for i in range(0, len(items), 6)]
    lines.append("+ )")
    lines.append(f"m{k} d{k} g{k} s{k} b{k} mod{k}")
    lines += [f"+ {n}={number(v)}" for n, v in t["instance"].items()]
    return lines


def run(ngspice, lines, where, tolerances=TIGHT):
    deck, raw = os.path.join(where, "deck.cir"), os.path.join(where, "out.raw")
    with open(deck, "w") as f:
        f.write("\n".join(lines + [tolerances, ".end"]) + "\n")
    if os.path.exists(raw):
        os.remove(raw)
    r = subprocess.run([ngspice, "-b", "-r", raw, deck], cwd=where, capture_output=True, text=True, timeout=30)
    log = r.stdout + r.stderr
    for bad in ("rror", "failed", "singular", "Fatal", "unrecognized", "nknown"):
        if bad in log:
            raise SystemExit(f"ngspice is unhappy:\n{log[-4000:]}")
    return read_raw(raw)


def read_raw(path):
    """Plots of a binary raw file as (name, {variable: [values]})."""
    with open(path, "rb") as f:
        data = f.read()
    plots, at = [], 0
    while at < len(data):
        end = data.index(b"Binary:\n", at) + len(b"Binary:\n")
        head = data[at:end].decode().splitlines()

        def field(key):
            return next(line for line in head if line.startswith(key)).split(":", 1)[1].strip()

        n_var, n_pts = int(field("No. Variables")), int(field("No. Points"))
        parts = 2 if "complex" in field("Flags") else 1
        first = head.index("Variables:") + 1
        names = [line.split()[1] for line in head[first : first + n_var]]
        n = n_var * n_pts * parts
        values = struct.unpack(f"<{n}d", data[end : end + 8 * n])
        at = end + 8 * n
        columns = {}
        for i, name in enumerate(names):
            if parts == 2:
                columns[name] = [
                    complex(values[(p * n_var + i) * 2], values[(p * n_var + i) * 2 + 1]) for p in range(n_pts)
                ]
            else:
                columns[name] = [values[p * n_var + i] for p in range(n_pts)]
        plots.append((field("Plotname"), columns))
    return plots


INNER = ["drain", "source", "gate", "midgate", "dbody", "body", "sbody"]


def inner_nodes(k, columns):
    return [n for n in INNER if f"v(m{k}#{n})" in columns]


def dc_tables(ngspice, transistors, temp, points, where, quantities=INTERNALS):
    """All transistors at once, each at its own bias points: one row per point."""
    count = len(points[0])
    lines = ["* dc", "vt t 0 0"]
    for k, t in enumerate(transistors):
        for i, node in enumerate("dgsb"):
            table = ", ".join(f"{j}, {number(p[i])}" for j, p in enumerate(points[k]))
            lines.append(f"b{node}{k} n{node}{k} 0 v = pwl(v(t), {table})")
            lines.append(f"v{node}{k} n{node}{k} {node}{k} 0")
        lines += device_lines(k, t)
        # Not ".save all": that leaves out nodes called "#drain" and "#source"
        # without a word. Inner nodes that do not exist are ignored here.
        lines.append(".save " + " ".join(f"v({n}{k}) i(v{n}{k})" for n in "dgsb"))
        lines.append(".save " + " ".join(f"v(m{k}#{n})" for n in INNER))
        lines.append(".save " + " ".join(f"@m{k}[{q}]" for q in quantities))
    lines += [f".temp {temp}", f".dc vt 0 {count - 1} 1"]
    [(_, columns)] = run(ngspice, lines, where)
    internals = {}
    for name in columns:
        m = re.search(r"@m(\d+)\[(\w+)\]", name)
        if m:
            internals[int(m[1]), m[2]] = columns[name]
    tables = []
    for k in range(len(transistors)):
        inner = inner_nodes(k, columns)
        names = ["v(%s)" % n for n in "dgsb"] + [f"v(#{n})" for n in inner] + [f"i({n})" for n in "dgsb"] + quantities
        data = [columns[f"v({n}{k})"] for n in "dgsb"]
        data += [columns[f"v(m{k}#{n})"] for n in inner]
        data += [columns[f"i(v{n}{k})"] for n in "dgsb"]
        data += [internals[k, q] for q in quantities]
        tables.append((names, [list(row) for row in zip(*data)]))
    return tables


def ac_tables(ngspice, transistors, points, frequency, where):
    """Admittance matrix at the terminals: currents into d, g, s, b for a volt at
    d, at g and at b in turn."""
    # At zero drain voltage capacitances jump, and rounding would decide on which
    # side of the jump ngspice is.
    points = [[(d + 1e-3 if d == s else d, g, s, b) for d, g, s, b in p] for p in points]
    rows = [[] for _ in transistors]
    for j in range(len(points[0])):
        found = [[] for _ in transistors]
        volts = None
        for driven in "dgb":
            lines = ["* ac"]
            for k, t in enumerate(transistors):
                for i, node in enumerate("dgsb"):
                    ac = " ac 1" if node == driven else ""
                    lines.append(f"v{node}{k} {node}{k} 0 dc {number(points[k][j][i])}{ac}")
                lines += device_lines(k, t)
            lines += [".save all", ".temp 27", f".ac lin 1 {frequency} {frequency}"]
            plots = run(ngspice, lines, where)
            columns = next(c for name, c in plots if name.startswith("AC"))
            for k in range(len(transistors)):
                for node in "dgsb":
                    # ngspice counts current through the source, not into the device.
                    y = -columns[f"i(v{node}{k})"][0]
                    found[k] += [y.real, y.imag]
        for k in range(len(transistors)):
            rows[k].append(list(points[k][j]) + found[k])
    names = ["v(%s)" % n for n in "dgsb"]
    names += [f"{part}y({r}{c})" for c in "dgb" for r in "dgsb" for part in ("re", "im")]
    return [(names, r) for r in rows]


NOISE_PARTS = "rd rs rg rbps rbpd rbpb rbsb rbdb id 1overf".split()


def noise_table(ngspice, t, points, temp, load, frequencies, where):
    """Noise at the drain, which a resistor connects to its supply. One row per
    bias and frequency, contributions in V/sqrt(Hz)."""
    rows = []
    for p in points:
        for f in frequencies:
            lines = ["* noise", f"vd dd 0 {number(p[0])}", f"rload dd d0 {number(load)}"]
            lines += [f"vg g0 0 {number(p[1])} ac 1", f"vs s0 0 {number(p[2])}", f"vb b0 0 {number(p[3])}"]
            lines += device_lines(0, t)
            lines += [f".temp {temp}", f".noise v(d0) vg lin 1 {number(f)} {number(f)} 1"]
            plots = run(ngspice, lines, where, WITH_LOAD)
            columns = next(c for name, c in plots if name.startswith("Noise Spectral"))
            rows.append(list(p) + [f, load] + [columns[f"onoise.m0.{part}"][0] for part in NOISE_PARTS])
    names = ["v(supply)", "v(g)", "v(s)", "v(b)", "frequency", "load"] + NOISE_PARTS
    return names, rows


LOGGED = "vds vgs vbs vgms vdbs vsbs vdes vses".split()


def limiting_tables(logging_ngspice, transistors, points, where):
    """Steps of Newton's method: threshold voltage and voltages of the iteration
    before, voltages asked for, voltages used. Two rows for each combination of
    restricted voltages and direction of current that occurs."""
    log = os.path.join(where, "limiting.log")
    os.environ["LIMITING_LOG"] = log
    dc_tables(logging_ngspice, transistors, 27, points, where)
    del os.environ["LIMITING_LOG"]
    seen, rows, n = {}, [[] for _ in transistors], len(LOGGED)
    with open(log) as f:
        for line in f:
            name, *numbers = line.split()
            row = [float(x) for x in numbers]
            old, asked, used = row[1 : 1 + n], row[1 + n : 1 + 2 * n], row[1 + 2 * n :]
            kind = (name, old[0] < 0, used[0] < 0, tuple(a != u for a, u in zip(asked, used)))
            seen[kind] = seen.get(kind, 0) + 1
            if seen[kind] <= 2:
                rows[int(name[len("mod") :])].append(row)
    names = ["vth"] + [f"{when}({v})" for when in ("old", "asked", "used") for v in LOGGED]
    return [(names, r) for r in rows]


class Writer:
    def __init__(self, base, notice):
        self.base, self.text, self.numbers, self.cards, self.layouts = base, [notice.rstrip()], [], set(), {}

    def card(self, t):
        if t["card"] in self.cards:
            return
        self.cards.add(t["card"])
        items = [f"{n} {number(v)}" for n, v in t["params"].items()]
        self.text.append(f"card {t['card']} {t['kind']}")
        self.text += ["  " + " ".join(items[i : i + 6]) for i in range(0, len(items), 6)]

    def table(self, kind, t, temp, names, rows):
        self.card(t)
        layout = " ".join(names)
        if layout not in self.layouts:
            self.layouts[layout] = len(self.layouts)
            self.text.append(f"columns {self.layouts[layout]} {layout}")
        for row in rows:
            for name, x in zip(names, row):
                # The channel noise formula turns negative in deep triode for
                # some cards, and ngspice then takes a square root of it.
                if not math.isfinite(x) and not (kind == "noise" and name == "id"):
                    raise SystemExit(f"{t['card']}: {name} is {x}")
        instance = " ".join(f"{n} {number(v)}" for n, v in t["instance"].items())
        self.text.append(f"{kind} {t['card']} {temp} {self.layouts[layout]} {len(rows)} {len(self.numbers)} {instance}")
        for row in rows:
            self.numbers += row

    def close(self):
        with open(self.base + ".txt", "w") as f:
            f.write("\n".join(self.text) + "\n")
        with open(self.base + ".f64", "wb") as f:
            f.write(struct.pack(f"<{len(self.numbers)}d", *self.numbers))
        print(f"{self.base}: {len(self.text)} lines, {len(self.numbers)} numbers")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--ngspice")
    parser.add_argument("--logging-ngspice")
    parser.add_argument("--library", required=True)
    tables = "sky130,options,version46,selectors"
    parser.add_argument("--tables", default=tables, help="which ones to make with --ngspice")
    parser.add_argument("--output", default=HERE, help="directory for the tables")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as where:
        if args.ngspice:
            for name in args.tables.split(","):
                kinds = {"sky130": sky130, "options": options, "version46": version_46, "selectors": selectors}
                kinds[name](args, where)
        if args.logging_ngspice:
            limiting(args, where)


def dc(out, args, transistors, temps, n, where, quantities=INTERNALS):
    for i, temp in enumerate(temps):
        points = [bias_points(t, n, 100 * i + 7 * k, 6 * i) for k, t in enumerate(transistors)]
        for t, (names, rows) in zip(transistors, dc_tables(args.ngspice, transistors, temp, points, where, quantities)):
            out.table("dc", t, temp, names, rows)


def sky130(args, where):
    transistors = sky130_transistors(Library(args.library, "tt"))
    out = Writer(os.path.join(args.output, "sky130"), NOTICE)
    dc(out, args, transistors, (-40, 27, 125), 20, where)

    # Small-signal and noise behaviour of one short transistor of each kind.
    seen, some = set(), []
    for t in transistors:
        if t["group"] not in seen:
            seen.add(t["group"])
            some.append(t)
    points = [bias_points(t, 10, 31 * k) for k, t in enumerate(some)]
    for t, (names, rows) in zip(some, ac_tables(args.ngspice, some, points, 1e9, where)):
        out.table("ac", t, 27, names, rows)
    for t in some:
        sign, v = (1 if t["kind"] == "nmos" else -1), t["vmax"]
        points = [(v, 0.6 * v, 0, 0), (0.1 * v, v, 0, -0.2 * v), (0.2 * v, v, 0.8 * v, 0)]
        points = [tuple(sign * x for x in p) for p in points]
        for temp in (27, 100):
            names, rows = noise_table(args.ngspice, t, points, temp, 2e3, (1.0, 1e6, 3e9), where)
            out.table("noise", t, temp, names, rows)
    out.close()


def options(args, where):
    notice = "# Reference results from ngspice for equations that the SKY130 cards do not use.\n"
    out = Writer(os.path.join(args.output, "options"), notice + "# Made by generate.py; do not edit by hand.")
    transistors = option_transistors()
    dc(out, args, transistors, (27, 90), 12, where)
    some = [t for t in transistors if t["group"] in (
        "defaults", "mobility_1", "rds_outside", "gate_network", "everything_resistive", "split_drain_none", "overlap",
        "junctions", "well_distance", "unchecked", "always_checked")]
    points = [bias_points(t, 8, 31 * k) for k, t in enumerate(some)]
    for t, (names, rows) in zip(some, ac_tables(args.ngspice, some, points, 1e9, where)):
        out.table("ac", t, 27, names, rows)
    for t in some:
        sign, v = (1 if t["kind"] == "nmos" else -1), t["vmax"]
        points = [tuple(sign * x for x in p) for p in [(v, 0.6 * v, 0, 0), (0.2 * v, v, 0.8 * v, 0)]]
        names, rows = noise_table(args.ngspice, t, points, 27, 2e3, (1.0, 1e9), where)
        out.table("noise", t, 27, names, rows)
    out.close()


def version_46(args, where):
    """The one SKY130 card of version 4.6, and cards for what is new in it."""
    lib = Library(args.library, "tt")
    out = Writer(os.path.join(args.output, "version46"), NOTICE)
    name, kind, p = bin_card(lib, "sky130_fd_pr__pfet_20v0", 0.5, 30, 1)
    drain_off = {"ad": 0, "pd": 0, "as": 8.7e-12, "ps": 60.58e-6, "nrd": 2, "nrs": 2}
    real = [{"card": name.replace("sky130_fd_pr__", ""), "kind": kind, "params": p,
             "instance": dict(schematic(0.5, 30, 1), **drain_off), "vmax": vmax, "group": "pfet_20v0"}
            for vmax in (5.5, 16)]
    dc(out, args, real, (-40, 27, 125), 20, where, WITHOUT_CHARGES)
    others = option_transistors(VERSION_46_CARDS, dict(BASIC, version=4.62))
    dc(out, args, others, (27, 90), 12, where, WITHOUT_CHARGES)
    points = [bias_points(t, 8, 31 * k) for k, t in enumerate(real[:1] + others)]
    for t, (names, rows) in zip(real[:1] + others, ac_tables(args.ngspice, real[:1] + others, points, 1e9, where)):
        out.table("ac", t, 27, names, rows)
    for t in real[:1] + [t for t in others if t["group"] in ("coulomb_46", "both_leakages_46", "noise_46")]:
        sign, v = (1 if t["kind"] == "nmos" else -1), t["vmax"]
        points = [tuple(sign * x for x in p) for p in [(v, 0.6 * v, 0, 0), (0.1 * v, v, 0, 0), (0.2 * v, v, 0.8 * v, 0)]]
        names, rows = noise_table(args.ngspice, t, points, 27, 2e3, (1.0, 1e9), where)
        out.table("noise", t, 27, names, rows)
    out.close()


def selectors(args, where):
    """Breakdown, layout and noise from the charge, for both versions."""
    notice = "# Reference results from ngspice for selectors that the SKY130 cards do not use.\n"
    out = Writer(os.path.join(args.output, "selectors"), notice + "# Made by generate.py; do not edit by hand.")
    for version, quantities in ((4.5, INTERNALS), (4.62, WITHOUT_CHARGES)):
        basic = dict(BASIC, version=version)
        junctions = option_transistors(SELECTOR_CARDS, basic)
        drawn = option_transistors(layouts(), basic)
        for t in junctions + drawn:
            if version != 4.5:
                t["card"] += "_46"
            elif t["group"] == "charge_noise_short":
                # In the noise of version 4.5 ngspice takes the resistance of one finger for
                # that of all, so only one finger can be compared.
                t["instance"]["nf"] = 1
        dc(out, args, junctions, (-40, 27, 125), 16, where, quantities)
        dc(out, args, drawn, (27,), 6, where, quantities)
        some = [t for t in junctions if not t["group"].startswith("charge")] + drawn
        points = [bias_points(t, 6, 31 * k, k) for k, t in enumerate(some)]
        for t, (names, rows) in zip(some, ac_tables(args.ngspice, some, points, 1e9, where)):
            out.table("ac", t, 27, names, rows)
        for t in junctions + drawn[1:4] + drawn[-3:-1]:
            sign, v = (1 if t["kind"] == "nmos" else -1), t["vmax"]
            points = [(v, 0.6 * v, 0, 0), (0.1 * v, v, 0, -0.2 * v), (v, 0.15 * v, 0, 0), (0.2 * v, v, 0.8 * v, 0)]
            points = [tuple(sign * x for x in p) for p in points]
            for temp in (-40, 27, 125):
                names, rows = noise_table(args.ngspice, t, points, temp, 2e3, (1e6, 1e9), where)
                out.table("noise", t, temp, names, rows)
    out.close()


def limiting(args, where):
    """Transistors of every shape, sent through large steps."""
    shapes = ("defaults", "diffusion_squares", "rds_outside", "body_network", "gate_network", "everything_resistive")
    transistors = [t for t in option_transistors() if t["group"] in shapes]
    seen = set()
    for t in sky130_transistors(Library(args.library, "tt")):
        if t["group"] in ("nfet_01v8", "pfet_01v8", "rf_nfet_01v8_bm02") and t["group"] not in seen:
            seen.add(t["group"])
            transistors.append(t)
    out = Writer(os.path.join(args.output, "limiting"), NOTICE)
    points = [bias_points(t, 60, 13 * k, k) for k, t in enumerate(transistors)]
    for t, (names, rows) in zip(transistors, limiting_tables(args.logging_ngspice, transistors, points, where)):
        out.table("limiting", t, 27, names, rows)
    out.close()


if __name__ == "__main__":
    main()
