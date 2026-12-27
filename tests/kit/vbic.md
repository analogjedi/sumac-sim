# Six VBIC transistors of our own in Sumac and in ngspice 47

Written by `kit.py --kit vbic`; `vbic.py` has the details of the circuits and
`vbic/cards.inc` the cards. Change `vbic.head.md` or the programs, not `vbic.md`.

The cards were made up for these tests: `full` and its mirror `full_pnp` set every parameter
that has an effect, `plain` is what a Gummel-Poon card could say, `qs` has a long collector
that fills with carriers, `sub` a strong parasitic transistor to the substrate, and `bd` an
avalanche in the collector and a breakdown between base and emitter. Each is built once, with
`area=4 m=3` and 25 K warmer than the circuit. All four terminals hang on voltage sources, at
-40, 27 and 125 C. The numbers are the largest relative difference of any terminal current over
all sizes and bias points; `current` is the largest current in amperes.

* **DC** is an operating point and sweeps through all regions of operation: forward,
  saturated, reverse, with the substrate forward biased and with the emitter up to 5 V above
  the base. The limit is 1e-6, with the allowance for rounding that `kit.md` explains.
  The largest conductance inside decides that allowance. A card that leaves out `rci` or `rbp`
  has 0.1 ohm there, and with `area=4 m=3` the last digit of 5 V is then 1.1e-13 A. That is
  rounding of ngspice: on arm64 the currents of all four terminals of `plain` add up to
  8.8e-14 A at 5 V, -40 C and 6.1 nA, on x86-64 the collector was 1.2e-13 A off, and Sumac has
  the same bits on both.
* **AC** compares the AC currents of both programs from 100 kHz to 10 MHz. The limit is 1e-6.
* **slopes** holds the AC analysis of Sumac, at a frequency of 1e-4 Hz, against the
  differences of the DC currents of ngspice when all terminals move by 0.1 mV. The limit,
  4e-5, is ten times what the curvature of an exponential leaves there at -40 C.
* **noise** is that of the currents of collector and base from 1 Hz to 1 GHz. The limit is 1e-3.
* **thermal** needs no ngspice. A device without current is in equilibrium, and the power of its
  noise is 4kT times the real part of its admittance. The limit is 1e-5; 3.5e-7 of it is the
  difference between the value of Boltzmann's constant from 2014, which Sumac and ngspice
  have, and that of today.
* **charge** is what has gone through each terminal in the course of a transient, a sine of
  1 GHz on all terminals at once, relative to the most that went through it. The limit is 1e-3.

Both programs run with a `gmin` of 1e-18 S, and without any for `thermal`. ngspice does not
multiply it with the size of a transistor, and has one more of them inside the collector;
Sumac does and has not. At the usual 1e-12 S the difference is far below any current that
matters, and far above the leakage of these cards.

## What ngspice cannot say

* **The noise of `full`, `full_pnp`, `sub` and `bd`.** ngspice 47 leaves out the noise of the
  resistance `rs`, of the parasitic transistor and of the outer part of the base current, and
  puts that of `rbp` at a wrong node where there is a resistance of the emitter.
  `tests/vbic/vbic.py` compares what it does have, source by source.
* **The noise where the collector junction conducts.** ngspice has no shot noise of its
  current. So the noise is taken at 3 V.
* **A transient with `qco`.** That charge of the collector is wrong there. The rows with `qco=0`
  leave it out. Its capacitance, in AC, is compared with the others.
* **The excess phase `td` of a pnp.** `full_pnp` does without.

That a transistor heats itself is not looked at here, because ngspice is right about it only in
part: `tests/vbic/vbic.py` has the comparison, and `ihp_hbt.md` that with cards of a foundry.

11 devices, 33 checks: 33 pass, 0 fail, 0 without reference.

## Bipolars

| device | ngspice | Sumac | current | DC -40 C | DC 27 C | DC 125 C | AC | slopes | noise | thermal | charge |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| bd | yes | yes | 5e-01 | 6e-08 | 5e-08 | 6e-08 | 7e-08 | 3e-06 |  |  | 1e-05 |
| bd, at rest | yes | yes |  |  |  |  |  |  |  | 2e-06 |  |
| full | yes | yes | 4e-01 | 3e-09 | 3e-09 | 1e-08 | 2e-09 | 2e-06 |  |  |  |
| full, qco=0 | yes | yes |  |  |  |  |  |  |  |  | 1e-04 |
| full_pnp | yes | yes | 4e-01 | 4e-09 | 1e-07 | 2e-08 | 2e-09 | 3e-06 |  |  |  |
| full_pnp, qco=0 | yes | yes |  |  |  |  |  |  |  |  | 1e-04 |
| plain | yes | yes | 4e-01 | 1e-07 | 2e-08 | 6e-08 | 6e-08 | 3e-06 | 7e-04 |  | 5e-06 |
| plain, at rest | yes | yes |  |  |  |  |  |  |  | 2e-06 |  |
| qs | yes | yes | 2e-01 | 8e-09 | 4e-08 | 2e-08 | 1e-07 | 5e-06 | 6e-07 |  |  |
| qs, qco=0 | yes | yes |  |  |  |  |  |  |  |  | 2e-04 |
| sub | yes | yes | 1e+00 | 6e-08 | 1e-08 | 1e-08 | 1e-09 | 3e-05 |  |  | 3e-05 |
