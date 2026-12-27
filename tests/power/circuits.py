# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""What is measured in each deck of tests/power/decks.

window   the last whole periods, in seconds
measure  (kind, signal[, scale]): the mean, the crests or the swing in the window;
         the scale is given where the value itself is small against what flows
balance  the supply in volts and the load in ohms: in a converter that has settled the load
         takes 60 to 100 % of what the supply gives
theory   what the textbook says of the first measure, and to what part of it that holds:
         pumps lose I/(f C) for every stage, rectifiers half of their ripple
free     no clock sets the period, so the window holds a part of one: the means move by
         this part with where it begins
kit      needs the SkyWater kit
"""


def c(window, *measure, **more):
    return dict(window=window, measure=list(measure), **more)


CIRCUITS = {
    "buck-schottky": c(20e-6, ("mean", "out"), ("mean", "i(vin)"), balance=(12, 1.65)),
    "buck-sync": c(20e-6, ("mean", "out"), ("mean", "i(vin)"), balance=(12, 0.24)),
    "buck-light-load": c(40e-6, ("mean", "out"), ("mean", "i(vin)"), balance=(12, 100)),
    "buck-parasitics": c(10e-6, ("mean", "out"), ("mean", "i(vsup)"), balance=(12, 1.1)),
    "buck-peak-current": c(25e-6, ("mean", "out"), ("mean", "i(vin)"), balance=(12, 2.5)),
    "buck-voltage-mode": c(20e-6, ("mean", "out"), ("mean", "i(vin)"), balance=(12, 1.65)),
    "buck-hysteretic": c(50e-6, ("mean", "out"), ("mean", "i(vin)"), free=0.003, balance=(5, 1.8)),
    "boost-schottky": c(20e-6, ("mean", "out"), ("mean", "i(vin)")),
    "boost-sync": c(10e-6, ("mean", "out"), ("mean", "i(vin)"), balance=(3.3, 6.8)),
    "boost-nor-latch": c(20e-6, ("mean", "out"), ("mean", "i(vin)"), balance=(5, 22)),
    "buckboost-ideal": c(50e-6, ("mean", "out"), ("mean", "i(vin)")),
    "four-switch": c(25e-6, ("mean", "out"), ("mean", "i(vin)"), balance=(12, 6)),
    "sepic-two-coils": c(40e-6, ("mean", "out"), ("mean", "i(vin)")),
    "sepic-coupled": c(20e-6, ("mean", "out"), ("mean", "i(vin)")),
    "cuk": c(40e-6, ("mean", "out"), ("mean", "i(vin)")),
    "flyback-1meg": c(50e-6, ("mean", "out-sg"), ("mean", "i(vin)"), balance=(48, 9)),
    "flyback-100p": c(50e-6, ("mean", "out-sg"), ("mean", "i(vin)"), balance=(48, 9)),
    "flyback-k1": c(50e-6, ("mean", "out-sg"), ("mean", "i(vin)"), balance=(24, 3.3)),
    "flyback-k1-transit": c(50e-6, ("mean", "out"), ("mean", "i(vin)"), balance=(24, 3.3)),
    "flyback-mains": c(100e-6, ("mean", "out-sg"), ("mean", "i(vbus)"), ("mean", "aux"), balance=(325, 2.8)),
    "forward-reset": c(50e-6, ("mean", "out-sg"), ("mean", "i(vin)"), balance=(48, 1)),
    "forward-two-switch": c(100e-6, ("mean", "out-sg"), ("mean", "i(vbus)")),
    "half-bridge": c(100e-6, ("mean", "out-sg"), ("mean", "i(vbus)")),
    "full-bridge": c(100.0005e-6, ("mean", "out-sg"), ("mean", "i(vin)"), balance=(48, 2.4)),
    "phase-shifted-bridge": c(100e-6, ("mean", "out-sg"), ("mean", "i(vbus)")),
    "push-pull": c(200e-6, ("mean", "out-m"), ("mean", "i(vin)"), balance=(12, 300)),
    "llc": c(99.9999e-6, ("mean", "out-sg"), ("mean", "i(vbus)"), balance=(380, 1.2)),
    "mains-floating": c(20e-3, ("mean", "p-m"), ("min", "p-m"), ("mean", "m", 10.0), theory=(325 * (78e-3 / 25) ** 0.5 * 0.998 - 1.6 - 0.5 * 15e-3 / (100 * 47e-6), 0.08)),
    "mains-centre-tap": c(20e-3, ("mean", "out"), ("min", "out"), theory=(325 * (78e-3 / 25) ** 0.5 * 0.998 - 0.8 - 0.5 * 32e-3 / (100 * 47e-6), 0.12)),
    "mains-doubler": c(16.66667e-3, ("mean", "p-m"), ("min", "p-m"), theory=(2 * (170 - 0.8) - 0.75 * 67e-3 / (60 * 47e-6), 0.02)),
    "three-phase": c(20e-3, ("mean", "x-m"), ("swing", "x-m", 100.0), theory=(3 * 3 ** 0.5 / 3.14159265 * 325 - 2 * 0.9, 0.01)),
    "dickson-switches": c(5e-6, ("mean", "out"), ("mean", "i(vin)"), theory=(5 * 3.3 - 4 * 0.5e-3 / (2e6 * 1e-9), 0.05)),
    "dickson-diodes": c(20e-6, ("mean", "out"), ("mean", "i(vin)"), theory=(4 * (5 - 0.5) - 3 * 1.8e-3 / (1e6 * 100e-9), 0.03)),
    "dickson-mos1": c(1e-6, ("mean", "out"), ("mean", "i(vdd)")),
    "dickson-sky5v": c(0.5e-6, ("mean", "out"), ("mean", "i(vdd)"), kit=True),
    "doubler-cross-switches": c(1e-6, ("mean", "out"), ("mean", "i(vin)"), theory=(1.8 + 1.8 / 1.02 - 0.5 * 0.173e-3 / (10e6 * 100e-12), 0.03)),
    "doubler-cross-sky5v": c(1e-6, ("mean", "out"), ("mean", "i(vdd)"), kit=True),
    "pump-four-phase-sky5v": c(1e-6, ("mean", "out"), ("mean", "i(vdd)"), kit=True),
    "cockcroft-walton": c(200e-6, ("mean", "out"), ("swing", "out", 10.0), theory=(600 - 6 * 0.6 - 0.29e-3 / (50e3 * 10e-9) * (2 / 3 * 27 + 9 / 2 - 3 / 6), 0.02)),
    "gate-driver-mos1": c(1e-6, ("mean", "i(vdd)"), ("mean", "out"), theory=(-5 * 1e-9 * 1e6, 0.03)),
    "gate-driver-bootstrap": c(20e-6, ("mean", "out"), ("mean", "i(vin)"), ("mean", "bst-sw"), balance=(48, 6)),
    "buck-vdmos": c(20e-6, ("mean", "out"), ("mean", "i(vin)"), balance=(12, 1.65)),
    "buck-sync-vdmos": c(20e-6, ("mean", "out"), ("mean", "i(vin)"), balance=(12, 0.24)),
    "boost-vdmos": c(20e-6, ("mean", "out"), ("mean", "i(vin)"), balance=(5, 24)),
    "half-bridge-vdmos": c(20e-6, ("mean", "i(vbus)"), ("swing", "i(l1)"), ("mean", "sw")),
    "flyback-vdmos": c(100e-6, ("mean", "out"), ("mean", "i(vin)"), ("mean", "cl"), balance=(48, 7)),
    "double-pulse-vdmos": c(12e-6, ("mean", "sw"), ("max", "i(ll)"), ("mean", "i(vbus)")),
    "load-switch-pchan": c(4e-3, ("mean", "out"), ("mean", "i(vin)"), ("min", "i(vin)")),
    "buck-integrated-mos3": c(20e-6, ("mean", "out"), ("mean", "i(vdd)"), ("mean", "sw"), balance=(5, 3.6)),
    "double-pulse": c(12e-6, ("mean", "sw"), ("max", "i(ll)"), ("mean", "i(vbus)")),
}
