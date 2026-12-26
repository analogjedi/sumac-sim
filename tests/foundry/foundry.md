# The open GF180MCU kit: Sumac and ngspice against the foundry's own simulations

Written by `foundry.py`, which has the details of the circuits; change `foundry.head.md`
or the program, not `foundry.md`.

## What the numbers are

The kit comes with 149 files of currents, capacitances and resistances
(`models/180MCU_SPICE_DATA_clean`) and calls them measured data. 86 of them hold results,
which are all compared here; 54 hold only voltages, and 9 the slopes of the drain
currents. They are results of HSPICE with the foundry's own model cards. 139 of the 190
spreadsheets from which the tables were made name the program, `HSPICE R-2020.12-SP1`; 48
more have a run time and the revision of the cards; the other three, of capacitors, follow
the formula of the cards in all their digits. The numbers say the same: they have no
scatter, six digits of a drain current agree with the cards, and the smallest currents of
the diodes are multiples of 2^-52 A, the last digit of the arithmetic of a computer. So this
page says nothing about silicon. We found no measured data in the public repository.

What the tables give is a third simulator that shares nothing with Sumac or ngspice but
the cards and the published models. 70 of the 82 devices of the kit have such tables.
The others are the 5 V transistors, which use the cards of those for 6 V, the Schottky
diode, `rm4`, the fuse, the four resistors inside the `_dss` transistors, and three older
MIM capacitors.

A number of the foundry counts as good to half of its last printed digit. *Equal* is the
share of the numbers that a program hits within that. The other columns are the relative
difference that remains beyond it: what nine of ten numbers do not exceed, and the
largest. The last column of the tables below says where that is and what Sumac and the
foundry have there.

The tables count comparisons, and there are more of them than numbers of the foundry, which
are 814,574. The slopes and the gains are ours, taken from the foundry's currents, and its
numbers for one density of MIM capacitors stand for four devices each.

## What a designer may expect

* **Transistors for 3.3 V and 6 V**: the drain current of HSPICE in all printed digits, or
  within 2e-5, from 0.1 pA to the largest device, at -40, 25 and 125 C. Gate capacitances
  are within 2e-4, noise within 4e-5, of which 2e-5 is an older value of Boltzmann's constant.
* **Leakage** needs `.options gmin=1e-16`, which the foundry used. With the default of
  1e-12 S, `nfet_03v3` of 10/10 um at vds = 0.05 V and vgs = 0.1 V carries 0.216 pA
  instead of 0.166 pA, in Sumac as in ngspice, and `nfet_03v3_dss`, with two more
  junctions, 0.266 pA.
* **Resistors**: all printed digits (four or five) over size, corner and temperature. The
  noise of the polysilicon ones is within 2e-5, again the constant. In ngspice a resistor with
  an equation is silent unless the start file says `set enable_noisy_r`. The runs for this page
  have that line, and ngspice still leaves out the 1/f noise of these resistors.
* **Capacitors**: the MOS capacitors within 2e-8. The MIM capacitors of 1, 1.5 and 2 fF/um2
  within 3e-5, 2e-4 and 4e-4: the cards for ngspice name two voltage coefficients
  (`c_vcr1`, `c_vcr2`) and do not use them.
* **Bipolar transistors**: currents within 1e-3, the gain within 1e-4 for nine of ten numbers.
  The foundry's thermal voltage is 2.9e-5 smaller, from older values of the constants k and q.
* **Diodes: right at small currents, not at large ones.** `diode_nd2ps_03v3` with 100 um2 and
  40 um at 25 C agrees within 3e-3 up to 3 nA. Sumac and ngspice both give 0.47 uA where the foundry has
  0.45 uA, and 2.9 mA where it has 0.55 mA. The reason is below. Leave a margin where a
  junction conducts, and do not take tunnel or breakdown currents from these cards.
* **Transistors for 10 V**: the foundry's tables belong to an older revision of the cards
  (Rev1a). The NMOS agrees to 1e-5 in saturation and 4e-3 in its linear region, the PMOS to
  2e-2, and to 9e-2 in weak inversion. The noise is within 1e-2.

## Where the programs part from the foundry, and why

Sumac and ngspice agree with each other in all of this; `tests/kit/gf180.md` has that
comparison.

* **Diodes, forward.** The cards limit the current by a knee (`ik`). HSPICE applies it to the
  whole current, ngspice and Sumac only to that of the area, so the side wall goes on without
  a limit, up to 22 times the foundry's current (`diode_nd2ps_06v0` in `diode_ff` at 175 C).
  With one knee for the whole diode all 1344 forward currents above 0.1 pA agree within
  7e-4 from 25 C on, and within 4e-3 at -40 C. `diode_pw2dw` has no side wall current and
  agrees as it is.
* **Diodes, saturation current of the side wall.** HSPICE divides its temperature exponent by
  `n`, ngspice and Sumac do not. The reverse current of `diode_nd2ps_06v0` (n = 1.054) is
  1.8 times the foundry's at 175 C. At 25 C there is no difference.
* **Diodes, tunnel current** (`jtun`, in the three diodes for 3.3 V). ngspice and Sumac divide
  the temperature exponent by `ntun`, HSPICE does not. `diode_nd2ps_03v3` at -3 V has 360
  times the foundry's current at -40 C, the same at 25 C, and a thirtieth at 125 C.
* **Diodes, breakdown.** The foundry's breakdown voltage does not depend on the size of the
  diode, that of the others does. ngspice leaves out the current of the side wall. The foundry's
  `diode_nw2ps_03v3` does not break down at 12.1 V in the heat, that of the cards does.
* **Currents below 0.1 pA** are shown and not judged. Those of the diodes are a few steps of
  2^-52 A, the last digit of the foundry's arithmetic, so most are off by a good part of
  themselves, in both programs. Those of the transistors agree within 2e-4.
* **Leakage of the cards of version 4.6** (6 V PMOS, native NMOS, 10 V). HSPICE lets a junction
  without area leak 1e-14 A. ngspice and Sumac do not, so these currents may differ by 1.1e-14 A.
* **Leakage of the bipolars.** The foundry has some 1e-15 S more between base and collector;
  the currents may differ by 3e-15 A.
* **Collector current where it passes through zero**, near vce = 0.1 V: up to 2e-3, from the
  thermal voltage.
* **Gate capacitances in ngspice** are up to 8e-3 off: some slopes are missing in its BSIM4
  (`crates/sumac-bsim4/tests/reference/exact-slopes.patch`).

## What is left out

* The capacitances of the gate to source and drain of the `_dss` transistors at vds = 0. There
  BSIM4 exchanges source and drain, both capacitances jump by up to 18 %, and behind the
  resistors of these devices rounding decides on which side they are.
* The tables of the 10 V PMOS at -40 and 125 C. Only the resistors in front of it follow the
  temperature there, the transistor is at 27 C in all three.
* The noise of the resistors below 100 Hz. Every curve is 5 % higher at 1 Hz and 0.05 % at 10 Hz,
  the same for all nine resistors, which no parameter of the cards explains.
* The noise of `nfet_06v0_dss`: the file with its name holds the curves of `pfet_06v0_dss`.

The foundry's tables turn some signs, and the program turns them back: the voltages of the
capacitance `cgc` of the PMOS, and those of the native NMOS of 0.8 um but for `cgc`. The well
of the p+ resistors is at their positive end.

## Running it

    python3 foundry.py --sumac PROGRAM --ngspice ngspice --library KIT/models/ngspice \
                       --sheets KIT/models/180MCU_SPICE_DATA --table foundry.md

`KIT` is a clone of `globalfoundries-pdk-libs-gf180mcu_fd_pr`. Noise and the 10 V transistors
are only in the spreadsheets; without that folder they are left out. An installed kit from
open_pdks or ciel has none of the foundry's tables.

## All devices but the 10 V transistors

| quantity | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest |
| --- | --- | --- | --- | --- | --- | --- | --- |
| drain current, strong inversion | 527656 | 92 % | 0 | 5e-06 | 92 % | 0 | 5e-06 |
| drain current, weak inversion | 38445 | 80 % | 6e-07 | 2e-05 | 80 % | 6e-07 | 1e-05 |
| transconductance | 44601 | 99 % | 0 | 9e-07 | 99 % | 0 | 9e-07 |
| output conductance | 257556 | 99 % | 0 | 8e-07 | 99 % | 0 | 8e-07 |
| gate capacitance | 32516 | 0 % | 3e-06 | 2e-04 | 0 % | 4e-06 | 8e-03 |
| MOS capacitor | 27936 | 0 % | 2e-08 | 2e-08 | 0 % | 2e-08 | 2e-08 |
| MIM capacitor | 26352 | 0 % | 2e-04 | 4e-04 | 0 % | 2e-04 | 4e-04 |
| resistance | 5334 | 100 % | 0 | 0 | 100 % | 0 | 0 |
| collector current | 11008 | 4 % | 8e-04 | 9e-04 | 4 % | 8e-04 | 9e-04 |
| base current | 11250 | 7 % | 8e-04 | 5e-03 | 7 % | 8e-04 | 5e-03 |
| current gain | 9541 | 5 % | 1e-04 | 4e-03 | 5 % | 1e-04 | 4e-03 |
| collector current at a given base current | 9800 | 53 % | 1e-06 | 2e-03 | 53 % | 1e-06 | 2e-03 |
| diode, forward at 25 C up to 10 pA | 42 | 2 % | 2e-04 | 3e-04 | 0 % | 3e-04 | 4e-04 |
| diode, forward | 1302 | 0 % | 8e+00 | 2e+01 | 0 % | 8e+00 | 2e+01 |
| diode, reverse | 8976 | 0 % | 3e+00 | 4e+02 | 0 % | 3e+00 | 4e+02 |
| diode, breakdown | 3816 | 0 % | 1e+00 | 4e+07 | 0 % | 1e+00 | 4e+07 |
| noise of a transistor | 768 | 4 % | 2e-05 | 4e-05 | 2 % | 2e-05 | 2e-05 |
| noise of a resistor | 144 | 47 % | 2e-05 | 2e-05 | 0 % | 1e+00 | 1e+00 |
| current below 0.1 pA | 44737 | 72 % | 5e-02 | inf | 75 % | 1e-03 | inf |

## Drain current, strong inversion

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| nfet_03v3 | 46701 | 83 % | 2e-07 | 4e-06 | 83 % | 2e-07 | 4e-06 | 0.5/5 um, -40 C, vbs = -3.3 V, vgs = 1.55: 1.8339e-08, foundry 1.83391e-08 A |
| nfet_03v3_dss | 46701 | 83 % | 2e-07 | 5e-06 | 83 % | 2e-07 | 5e-06 | 5/5 um, -40 C, vbs = -3.3 V, vgs = 1.55: 1.64789e-07, foundry 1.6479e-07 A |
| nfet_06v0 | 76637 | 96 % | 0 | 1e-06 | 96 % | 0 | 1e-06 | 5/1 um, -40 C, vbs = -3 V, vgs = 1.65: 7.18177e-07, foundry 7.18178e-07 A |
| nfet_06v0_dss | 76637 | 96 % | 0 | 8e-07 | 96 % | 0 | 8e-07 | 5/10 um, -40 C, vbs = -2.25 V, vgs = 1.5: 5.93343e-08, foundry 5.93344e-08 A |
| nfet_06v0_nvt | 50034 | 98 % | 0 | 1e-07 | 98 % | 0 | 1e-07 | 3/10 um, -40 C, vgs = 6 V, vds = 5.75: 0.000633871, foundry 0.000633872 A |
| nfet_10v0_asym | 54333 | 21 % | 1e-03 | 4e-03 | 21 % | 1e-03 | 4e-03 | 4/0.6 um, 125 C, vbs = -0 V, vgs = 6: 4.04526e-05, foundry 4.03068e-05 A |
| pfet_03v3 | 42094 | 93 % | 0 | 9e-07 | 93 % | 0 | 9e-07 | 0.5/1 um, -40 C, vbs = 3.3 V, vgs = -1.85: 6.23814e-08, foundry 6.23815e-08 A |
| pfet_03v3_dss | 42094 | 94 % | 0 | 8e-07 | 94 % | 0 | 8e-07 | 1/5 um, -40 C, vbs = 3.3 V, vgs = -1.95: 3.07524e-08, foundry 3.07525e-08 A |
| pfet_06v0 | 73379 | 90 % | 0 | 1e-06 | 90 % | 0 | 1e-06 | 5/10 um, 125 C, vbs = 3 V, vgs = -2.05: 5.29933e-08, foundry 5.29934e-08 A |
| pfet_06v0_dss | 73379 | 90 % | 0 | 1e-06 | 90 % | 0 | 1e-06 | 10/5 um, -40 C, vbs = 3 V, vgs = -2.1: 3.59709e-07, foundry 3.5971e-07 A |
| pfet_10v0_asym | 17167 | 0 % | 6e-04 | 2e-02 | 0 % | 6e-04 | 2e-02 | 50/0.6 um, 27 C, vbs = 3 V, vgs = -2.05: 1.06169e-05, foundry 1.07875e-05 A |

## Drain current, weak inversion

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| nfet_03v3 | 3738 | 50 % | 3e-06 | 7e-06 | 50 % | 3e-06 | 7e-06 | 0.5/5 um, -40 C, vbs = -3.3 V, vgs = 1.35: 4.77631e-11, foundry 4.77635e-11 A |
| nfet_03v3_dss | 3738 | 51 % | 3e-06 | 2e-05 | 50 % | 3e-06 | 1e-05 | 10/0.5 um, 125 C, vbs = -3.3 V, vgs = 0.55: 1.10616e-13, foundry 1.10614e-13 A |
| nfet_06v0 | 3176 | 85 % | 2e-07 | 1e-06 | 85 % | 2e-07 | 1e-06 | 5/1 um, -40 C, vbs = -3 V, vgs = 1.45: 1.42579e-09, foundry 1.4258e-09 A |
| nfet_06v0_dss | 3176 | 84 % | 2e-07 | 3e-06 | 83 % | 2e-07 | 3e-06 | 10/10 um, -40 C, vbs = -0.75 V, vgs = 0.65: 1.16325e-13, foundry 1.16324e-13 A |
| nfet_06v0_nvt | 1417 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| nfet_10v0_asym | 4610 | 94 % | 0 | 4e-05 | 94 % | 0 | 4e-05 | 50/0.6 um, 125 C, vbs = -3 V, vgs = 1.5: 8.09093e-06, foundry 8.09061e-06 A |
| pfet_03v3 | 6601 | 93 % | 0 | 2e-06 | 93 % | 0 | 2e-06 | 0.5/10 um, -40 C, vbs = 3.3 V, vgs = -1.65: 7.61545e-12, foundry 7.61547e-12 A |
| pfet_03v3_dss | 6601 | 93 % | 0 | 2e-06 | 93 % | 0 | 2e-06 | 10/10 um, -40 C, vbs = 3.3 V, vgs = -1.5: 1.47523e-13, foundry 1.47524e-13 A |
| pfet_06v0 | 4999 | 80 % | 4e-07 | 3e-06 | 80 % | 4e-07 | 3e-06 | 10/5 um, -40 C, vbs = 3 V, vgs = -1.85: 6.3039e-09, foundry 6.30394e-09 A |
| pfet_06v0_dss | 4999 | 80 % | 5e-07 | 3e-06 | 80 % | 5e-07 | 3e-06 | 10/10 um, -40 C, vbs = 3 V, vgs = -1.9: 7.99555e-09, foundry 7.99559e-09 A |
| pfet_10v0_asym | 1506 | 0 % | 6e-02 | 9e-02 | 0 % | 6e-02 | 9e-02 | 50/2 um, 27 C, vbs = 0 V, vgs = -0.4: 2.49638e-12, foundry 2.277e-12 A |

## Transconductance

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| nfet_03v3 | 3997 | 99 % | 0 | 9e-07 | 99 % | 0 | 9e-07 | 0.5/5 um, -40 C, vbs = -0 V, vgs = 0.7: 2.82348e-07, foundry 2.82349e-07 S |
| nfet_03v3_dss | 3997 | 99 % | 0 | 7e-07 | 99 % | 0 | 7e-07 | 10/5 um, -40 C, vbs = -0 V, vgs = 0.7: 6.7327e-06, foundry 6.73271e-06 S |
| nfet_06v0 | 6372 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| nfet_06v0_dss | 6372 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| nfet_06v0_nvt | 4379 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| nfet_10v0_asym | 4998 | 7 % | 4e-03 | 7e-03 | 7 % | 4e-03 | 7e-03 | 10/0.6 um, 125 C, vbs = -0 V, vgs = 5.95: 6.66794e-06, foundry 6.62e-06 S |
| pfet_03v3 | 3700 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| pfet_03v3_dss | 3700 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| pfet_06v0 | 6042 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| pfet_06v0_dss | 6042 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| pfet_10v0_asym | 1580 | 58 % | 2e-04 | 4e-03 | 58 % | 2e-04 | 4e-03 | 50/0.6 um, 27 C, vbs = 0 V, vgs = -1.05: 9.99258e-05, foundry 0.000100284 S |

## Output conductance

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| nfet_03v3 | 22096 | 99 % | 0 | 6e-07 | 99 % | 0 | 6e-07 | 5/1 um, 125 C, vgs = 3.3 V, vds = 2.1: 7.016e-05, foundry 7.017e-05 S |
| nfet_03v3_dss | 22114 | 99 % | 0 | 8e-07 | 99 % | 0 | 8e-07 | 10/5 um, 25 C, vgs = 1.3 V, vds = 0.4: 4.3255e-05, foundry 4.3256e-05 S |
| nfet_06v0 | 37842 | 99 % | 0 | 3e-08 | 99 % | 0 | 3e-08 | 1/10 um, -40 C, vgs = 4 V, vds = 0.2: 3.70046e-05, foundry 3.70047e-05 S |
| nfet_06v0_dss | 37856 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| nfet_06v0_nvt | 25568 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| nfet_10v0_asym | 18806 | 55 % | 2e-03 | 3e-02 | 55 % | 2e-03 | 3e-02 | 10/0.6 um, 125 C, vgs = 6 V, vds = 4.1: 0.000135305, foundry 0.0001392 S |
| pfet_03v3 | 19411 | 99 % | 0 | 5e-07 | 99 % | 0 | 5e-07 | 0.5/5 um, 25 C, vgs = -2.8 V, vds = -1.15: 1.388e-06, foundry 1.3881e-06 S |
| pfet_03v3_dss | 19412 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| pfet_06v0 | 36627 | 99 % | 0 | 7e-09 | 99 % | 0 | 7e-09 | 1/5 um, 125 C, vgs = -5 V, vds = -0.3: 1.00639e-05, foundry 1.0064e-05 S |
| pfet_06v0_dss | 36630 | 99 % | 0 | 1e-07 | 99 % | 0 | 1e-07 | 10/10 um, 25 C, vgs = -3 V, vds = -0.2: 3.97826e-05, foundry 3.97832e-05 S |
| pfet_10v0_asym | 4299 | 34 % | 5e-03 | 9e-03 | 34 % | 5e-03 | 9e-03 | 25/0.6 um, 27 C, vgs = -6 V, vds = -4.8: 0.000284317, foundry 0.00028695 S |

## Gate capacitance

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| nfet_03v3 | 2696 | 0 % | 3e-06 | 6e-06 | 0 % | 4e-06 | 4e-03 | cgs, 0.22/10 um, vgs = 0 V, vds = 0.3: 0.037949, foundry 0.0379492 fF |
| nfet_03v3_dss | 2664 | 0 % | 3e-06 | 6e-06 | 0 % | 1e-05 | 4e-03 | cgs, 0.22/10 um, vgs = 0 V, vds = 0.3: 0.037949, foundry 0.0379492 fF |
| nfet_06v0 | 4372 | 0 % | 3e-06 | 5e-06 | 0 % | 5e-06 | 6e-03 | cgd, 100/10 um, vgs = 4 V, vds = 3.9: 31.8776, foundry 31.8778 fF |
| nfet_06v0_dss | 4340 | 0 % | 3e-06 | 2e-04 | 0 % | 8e-06 | 5e-03 | cgs, 0.3/0.6 um, vgs = 6 V, vds = 2.6: 0.283401, foundry 0.283354 fF |
| nfet_06v0_nvt | 4372 | 0 % | 3e-06 | 5e-06 | 0 % | 3e-06 | 5e-06 | cgc, 0.8/1.8 um, vbs = -1 V, vgs = -5: 0.318362, foundry 0.318364 fF |
| pfet_03v3 | 2696 | 0 % | 3e-06 | 6e-06 | 0 % | 5e-06 | 8e-03 | cgc, 100/10 um, vbs = 3.3 V, vgs = -1.4: 32.4929, foundry 32.4931 fF |
| pfet_03v3_dss | 2664 | 0 % | 2e-06 | 6e-06 | 0 % | 2e-05 | 8e-03 | cgc, 10/10 um, vbs = 3.3 V, vgs = -1.4: 3.24929, foundry 3.24931 fF |
| pfet_06v0 | 4372 | 0 % | 3e-06 | 6e-06 | 0 % | 3e-06 | 6e-06 | cgc, 100/10 um, vbs = 3 V, vgs = -1.9: 495.122, foundry 495.125 fF |
| pfet_06v0_dss | 4340 | 0 % | 3e-06 | 5e-06 | 0 % | 3e-06 | 5e-06 | cgc, 10/10 um, vbs = 3 V, vgs = -1.6: 3.45036, foundry 3.45038 fF |

## MOS capacitor

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| cap_nmos_03v3 | 2412 | 0 % | 2e-08 | 2e-08 | 0 % | 2e-08 | 2e-08 | 50 x 50 um, moscap_typical, 25 C, v = 0.1: 70.6177, foundry 70.6177 fF |
| cap_nmos_03v3_b | 2412 | 0 % | 2e-08 | 2e-08 | 0 % | 2e-08 | 2e-08 | 50 x 1 um, moscap_ff, 25 C, v = -1.8: 43.4122, foundry 43.4122 fF |
| cap_nmos_06v0 | 4572 | 0 % | 2e-08 | 2e-08 | 0 % | 2e-08 | 2e-08 | 50 x 50 um, moscap_typical, 25 C, v = 0.6: 1666.55, foundry 1666.55 fF |
| cap_nmos_06v0_b | 4572 | 0 % | 2e-08 | 2e-08 | 0 % | 2e-08 | 2e-08 | 1 x 1 um, moscap_ss, 25 C, v = -4.8: 0.473339, foundry 0.473339 fF |
| cap_pmos_03v3 | 2412 | 0 % | 2e-08 | 2e-08 | 0 % | 2e-08 | 2e-08 | 1 x 1 um, moscap_typical, 25 C, v = -2.9: 3.958, foundry 3.958 fF |
| cap_pmos_03v3_b | 2412 | 0 % | 2e-08 | 2e-08 | 0 % | 2e-08 | 2e-08 | 1 x 1 um, moscap_ss, 25 C, v = 0.3: 2.93071, foundry 2.93071 fF |
| cap_pmos_06v0 | 4572 | 0 % | 2e-08 | 2e-08 | 0 % | 2e-08 | 2e-08 | 50 x 50 um, moscap_ff, 25 C, v = 1.2: 83.25, foundry 83.25 fF |
| cap_pmos_06v0_b | 4572 | 0 % | 2e-08 | 2e-08 | 0 % | 2e-08 | 2e-08 | 1 x 1 um, moscap_ff, 25 C, v = 4.6: 0.414011, foundry 0.414011 fF |

## MIM capacitor

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| cap_mim_1f0_m2m3_noshield | 2196 | 0 % | 2e-05 | 3e-05 | 0 % | 2e-05 | 3e-05 | 100 x 5 um, mimcap_ff, 25 C, v = 3: 506.52, foundry 506.535 fF |
| cap_mim_1f0_m3m4_noshield | 2196 | 0 % | 2e-05 | 3e-05 | 0 % | 2e-05 | 3e-05 | 100 x 5 um, mimcap_ff, 25 C, v = 3: 506.52, foundry 506.535 fF |
| cap_mim_1f0_m4m5_noshield | 2196 | 0 % | 2e-05 | 3e-05 | 0 % | 2e-05 | 3e-05 | 100 x 5 um, mimcap_ff, 25 C, v = 3: 506.52, foundry 506.535 fF |
| cap_mim_1f0_m5m6_noshield | 2196 | 0 % | 2e-05 | 3e-05 | 0 % | 2e-05 | 3e-05 | 100 x 5 um, mimcap_ff, 25 C, v = 3: 506.52, foundry 506.535 fF |
| cap_mim_1f5_m2m3_noshield | 2196 | 0 % | 2e-04 | 2e-04 | 0 % | 2e-04 | 2e-04 | 5 x 5 um, mimcap_ff, 175 C, v = -3: 37.6288, foundry 37.6372 fF |
| cap_mim_1f5_m3m4_noshield | 2196 | 0 % | 2e-04 | 2e-04 | 0 % | 2e-04 | 2e-04 | 5 x 5 um, mimcap_ff, 175 C, v = -3: 37.6288, foundry 37.6372 fF |
| cap_mim_1f5_m4m5_noshield | 2196 | 0 % | 2e-04 | 2e-04 | 0 % | 2e-04 | 2e-04 | 5 x 5 um, mimcap_ff, 175 C, v = -3: 37.6288, foundry 37.6372 fF |
| cap_mim_1f5_m5m6_noshield | 2196 | 0 % | 2e-04 | 2e-04 | 0 % | 2e-04 | 2e-04 | 5 x 5 um, mimcap_ff, 175 C, v = -3: 37.6288, foundry 37.6372 fF |
| cap_mim_2f0_m2m3_noshield | 2196 | 0 % | 3e-04 | 4e-04 | 0 % | 3e-04 | 4e-04 | 100 x 5 um, mimcap_ff, 25 C, v = -3: 940.539, foundry 940.962 fF |
| cap_mim_2f0_m3m4_noshield | 2196 | 0 % | 3e-04 | 4e-04 | 0 % | 3e-04 | 4e-04 | 100 x 5 um, mimcap_ff, 25 C, v = -3: 940.539, foundry 940.962 fF |
| cap_mim_2f0_m4m5_noshield | 2196 | 0 % | 3e-04 | 4e-04 | 0 % | 3e-04 | 4e-04 | 100 x 5 um, mimcap_ff, 25 C, v = -3: 940.539, foundry 940.962 fF |
| cap_mim_2f0_m5m6_noshield | 2196 | 0 % | 3e-04 | 4e-04 | 0 % | 3e-04 | 4e-04 | 100 x 5 um, mimcap_ff, 25 C, v = -3: 940.539, foundry 940.962 fF |

## Resistance

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| nplus_s | 279 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| nplus_u | 264 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| npolyf_s | 261 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| npolyf_u | 261 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| nwell | 237 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| pplus_s | 279 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| pplus_u | 264 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| ppolyf_s | 261 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| ppolyf_u | 261 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| ppolyf_u_1k | 255 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| ppolyf_u_1k_6p0 | 255 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| ppolyf_u_2k | 255 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| ppolyf_u_2k_6p0 | 255 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| ppolyf_u_3k | 255 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| rm1 | 258 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| rm2 | 252 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| rm3 | 252 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| tm11k | 240 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| tm30k | 204 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| tm6k | 246 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| tm9k | 240 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |

## Collector current

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| npn_00p54x02p00 | 1080 | 4 % | 8e-04 | 9e-04 | 4 % | 8e-04 | 9e-04 | vce = 1 V, -40 C, vbe = 0.88: 6.43288e-06, foundry 6.43838e-06 A |
| npn_00p54x04p00 | 1086 | 4 % | 8e-04 | 8e-04 | 4 % | 8e-04 | 8e-04 | vce = 1 V, -40 C, vbe = 0.87: 7.50402e-06, foundry 7.51039e-06 A |
| npn_00p54x08p00 | 1095 | 4 % | 8e-04 | 8e-04 | 4 % | 8e-04 | 8e-04 | vce = 1 V, -40 C, vbe = 0.88: 2.21258e-05, foundry 2.21444e-05 A |
| npn_00p54x16p00 | 1107 | 4 % | 8e-04 | 8e-04 | 4 % | 8e-04 | 8e-04 | vce = 2 V, -40 C, vbe = 0.86: 1.67663e-05, foundry 1.67801e-05 A |
| npn_05p00x05p00 | 1113 | 4 % | 8e-04 | 8e-04 | 4 % | 8e-04 | 8e-04 | vce = 1 V, -40 C, vbe = 0.86: 2.96686e-05, foundry 2.9693e-05 A |
| npn_10p00x10p00 | 1128 | 4 % | 7e-04 | 8e-04 | 4 % | 7e-04 | 8e-04 | vce = 1 V, -40 C, vbe = 0.84: 3.77934e-05, foundry 3.78235e-05 A |
| pnp_05p00x00p42 | 1080 | 4 % | 8e-04 | 9e-04 | 4 % | 8e-04 | 9e-04 | vce = -1 V, -40 C, vbe = -0.88: 6.31665e-06, foundry 6.32204e-06 A |
| pnp_05p00x05p00 | 1107 | 4 % | 8e-04 | 8e-04 | 4 % | 8e-04 | 8e-04 | vce = -2 V, -40 C, vbe = -0.86: 1.80398e-05, foundry 1.80545e-05 A |
| pnp_10p00x00p42 | 1089 | 4 % | 8e-04 | 8e-04 | 4 % | 8e-04 | 8e-04 | vce = -3 V, -40 C, vbe = -0.88: 1.3159e-05, foundry 1.31701e-05 A |
| pnp_10p00x10p00 | 1123 | 4 % | 7e-04 | 8e-04 | 4 % | 7e-04 | 8e-04 | vce = -3 V, -40 C, vbe = -0.84: 2.46814e-05, foundry 2.4701e-05 A |

## Base current

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| npn_00p54x02p00 | 1107 | 8 % | 8e-04 | 8e-04 | 8 % | 8e-04 | 8e-04 | vce = 1 V, 25 C, vbe = 0.81: 2.42814e-06, foundry 2.43017e-06 A |
| npn_00p54x04p00 | 1116 | 8 % | 8e-04 | 8e-04 | 8 % | 8e-04 | 8e-04 | vce = 1 V, 25 C, vbe = 0.8: 3.02609e-06, foundry 3.02861e-06 A |
| npn_00p54x08p00 | 1134 | 8 % | 8e-04 | 8e-04 | 8 % | 8e-04 | 8e-04 | vce = 1 V, 25 C, vbe = 0.8: 5.60524e-06, foundry 5.60979e-06 A |
| npn_00p54x16p00 | 1146 | 8 % | 7e-04 | 8e-04 | 8 % | 7e-04 | 8e-04 | vce = 3 V, -40 C, vbe = 0.87: 5.72383e-06, foundry 5.72837e-06 A |
| npn_05p00x05p00 | 1137 | 7 % | 8e-04 | 8e-04 | 7 % | 8e-04 | 8e-04 | vce = 3 V, 25 C, vbe = 0.77: 5.15836e-06, foundry 5.16246e-06 A |
| npn_10p00x10p00 | 1143 | 7 % | 7e-04 | 8e-04 | 7 % | 7e-04 | 8e-04 | vce = 1 V, 25 C, vbe = 0.75: 7.96548e-06, foundry 7.97162e-06 A |
| pnp_05p00x00p42 | 1101 | 7 % | 8e-04 | 2e-03 | 7 % | 8e-04 | 2e-03 | vce = -3 V, 175 C, vbe = -0.28: 1.81162e-10, foundry 1.80708e-10 A |
| pnp_05p00x05p00 | 1122 | 7 % | 8e-04 | 2e-03 | 7 % | 8e-04 | 2e-03 | vce = -3 V, 175 C, vbe = -0.22: 3.40602e-10, foundry 3.39942e-10 A |
| pnp_10p00x00p42 | 1116 | 8 % | 8e-04 | 5e-03 | 8 % | 8e-04 | 5e-03 | vce = -3 V, 175 C, vbe = -0.26: 1.30329e-10, foundry 1.30979e-10 A |
| pnp_10p00x10p00 | 1128 | 6 % | 8e-04 | 2e-03 | 6 % | 8e-04 | 2e-03 | vce = -3 V, 175 C, vbe = -0.2: 1.17985e-09, foundry 1.18199e-09 A |

## Current gain

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| npn_00p54x02p00 | 915 | 2 % | 1e-04 | 6e-04 | 2 % | 1e-04 | 6e-04 | vce = 1 V, 175 C, vbe = 0.2: 81.252, foundry 81.3001  |
| npn_00p54x04p00 | 931 | 0 % | 1e-04 | 2e-04 | 0 % | 1e-04 | 2e-04 | vce = 1 V, 175 C, vbe = 0.2: 28.9094, foundry 28.9168  |
| npn_00p54x08p00 | 945 | 1 % | 1e-04 | 2e-04 | 1 % | 1e-04 | 2e-04 | vce = 1 V, 175 C, vbe = 0.2: 19.1182, foundry 19.1221  |
| npn_00p54x16p00 | 962 | 2 % | 1e-04 | 2e-04 | 2 % | 1e-04 | 2e-04 | vce = 1 V, 175 C, vbe = 0.2: 13.2177, foundry 13.22  |
| npn_05p00x05p00 | 972 | 1 % | 1e-04 | 2e-04 | 1 % | 1e-04 | 2e-04 | vce = 3 V, 175 C, vbe = 0.75: 8.69319, foundry 8.69145  |
| npn_10p00x10p00 | 1005 | 1 % | 1e-04 | 2e-04 | 1 % | 1e-04 | 2e-04 | vce = 1 V, 175 C, vbe = 0.74: 7.54833, foundry 7.54684  |
| pnp_05p00x00p42 | 915 | 7 % | 2e-04 | 3e-03 | 7 % | 2e-04 | 3e-03 | vce = -3 V, 175 C, vbe = -0.28: 65.6341, foundry 65.8377  |
| pnp_05p00x05p00 | 963 | 12 % | 1e-04 | 2e-03 | 12 % | 1e-04 | 2e-03 | vce = -3 V, 175 C, vbe = -0.22: 59.1928, foundry 59.3401  |
| pnp_10p00x00p42 | 934 | 8 % | 1e-04 | 4e-03 | 8 % | 1e-04 | 4e-03 | vce = -3 V, 175 C, vbe = -0.26: 110.973, foundry 110.486  |
| pnp_10p00x10p00 | 999 | 19 % | 1e-04 | 1e-03 | 19 % | 1e-04 | 1e-03 | vce = -3 V, 175 C, vbe = -0.2: 35.493, foundry 35.448  |

## Collector current at a given base current

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| npn_00p54x02p00 | 1220 | 46 % | 2e-06 | 3e-04 | 46 % | 2e-06 | 3e-04 | ib = 3 uA, 125 C, vce = 0.1: -6.01564e-07, foundry -6.01369e-07 A |
| npn_00p54x04p00 | 1220 | 48 % | 1e-06 | 2e-03 | 48 % | 1e-06 | 2e-03 | ib = 1 uA, 125 C, vce = 0.1: 4.18396e-08, foundry 4.19221e-08 A |
| npn_00p54x08p00 | 1220 | 50 % | 1e-06 | 1e-03 | 50 % | 1e-06 | 1e-03 | ib = 1 uA, 175 C, vce = 0.1: -5.65951e-08, foundry -5.65252e-08 A |
| npn_00p54x16p00 | 1220 | 49 % | 1e-06 | 1e-03 | 49 % | 1e-06 | 1e-03 | ib = 1 uA, 175 C, vce = 0.1: 5.49737e-08, foundry 5.505e-08 A |
| npn_05p00x05p00 | 1220 | 65 % | 7e-07 | 1e-04 | 65 % | 7e-07 | 1e-04 | ib = 1 uA, 175 C, vce = 0.1: 9.69471e-07, foundry 9.69606e-07 A |
| npn_10p00x10p00 | 1220 | 66 % | 7e-07 | 9e-05 | 66 % | 7e-07 | 9e-05 | ib = 1 uA, 175 C, vce = 0.1: 2.05145e-06, foundry 2.05163e-06 A |
| pnp_05p00x00p42 | 620 | 44 % | 4e-06 | 3e-04 | 44 % | 4e-06 | 3e-04 | ib = -1 uA, 125 C, vce = -0.2: 2.75196e-07, foundry 2.75101e-07 A |
| pnp_05p00x05p00 | 620 | 56 % | 4e-06 | 1e-03 | 56 % | 4e-06 | 1e-03 | ib = -9 uA, -40 C, vce = -0.1: -7.04264e-07, foundry -7.04934e-07 A |
| pnp_10p00x00p42 | 620 | 45 % | 4e-06 | 1e-03 | 45 % | 4e-06 | 1e-03 | ib = -9 uA, 125 C, vce = -0.2: -1.01058e-06, foundry -1.01171e-06 A |
| pnp_10p00x10p00 | 620 | 54 % | 7e-06 | 5e-04 | 54 % | 7e-06 | 5e-04 | ib = -1 uA, 25 C, vce = -0.1: 1.38364e-07, foundry 1.38299e-07 A |

## Diode, forward at 25 C up to 10 pA

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| diode_dw2ps | 6 | 0 % | 2e-04 | 2e-04 | 0 % | 2e-04 | 2e-04 | 100 um2, 40 um, diode_ss, 25 C, v = 0.18: 2.35643e-13, foundry 2.35686e-13 A |
| diode_nd2ps_03v3 | 6 | 0 % | 3e-04 | 3e-04 | 0 % | 3e-04 | 3e-04 | 100 um2, 40 um, diode_typical, 25 C, v = 0.22: 1.51945e-13, foundry 1.5199e-13 A |
| diode_nd2ps_06v0 | 6 | 0 % | 2e-04 | 2e-04 | 0 % | 2e-04 | 2e-04 | 100 um2, 40 um, diode_ss, 25 C, v = 0.22: 2.53085e-13, foundry 2.53145e-13 A |
| diode_nw2ps_03v3 | 6 | 16 % | 2e-04 | 2e-04 | 0 % | 2e-04 | 2e-04 | 100 um2, 40 um, diode_typical, 25 C, v = 0.22: 1.08998e-12, foundry 1.09016e-12 A |
| diode_nw2ps_06v0 | 6 | 0 % | 1e-04 | 1e-04 | 0 % | 1e-04 | 1e-04 | 100 um2, 40 um, diode_ss, 25 C, v = 0.2: 4.92338e-13, foundry 4.92398e-13 A |
| diode_pd2nw_03v3 | 6 | 0 % | 3e-04 | 3e-04 | 0 % | 4e-04 | 4e-04 | 100 um2, 40 um, diode_ss, 25 C, v = 0.22: 1.12503e-13, foundry 1.12535e-13 A |
| diode_pd2nw_06v0 | 6 | 0 % | 2e-04 | 2e-04 | 0 % | 3e-04 | 3e-04 | 100 um2, 40 um, diode_ss, 25 C, v = 0.22: 1.1559e-13, foundry 1.15616e-13 A |

## Diode, forward

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| diode_dw2ps | 84 | 0 % | 5e+00 | 1e+01 | 0 % | 5e+00 | 1e+01 | 50 um2, 102 um, diode_ff, 175 C, v = 0.59: 0.00458329, foundry 0.00042489 A |
| diode_nd2ps_03v3 | 186 | 0 % | 8e+00 | 1e+01 | 0 % | 8e+00 | 1e+01 | 50 um2, 102 um, diode_ff, 175 C, v = 0.74: 0.0151888, foundry 0.00102628 A |
| diode_nd2ps_06v0 | 186 | 0 % | 1e+01 | 2e+01 | 0 % | 1e+01 | 2e+01 | 50 um2, 102 um, diode_ff, 175 C, v = 0.74: 0.0159352, foundry 0.000704611 A |
| diode_nw2ps_03v3 | 186 | 0 % | 8e+00 | 1e+01 | 0 % | 8e+00 | 1e+01 | 50 um2, 102 um, diode_ff, 175 C, v = 0.61: 0.00888623, foundry 0.000574907 A |
| diode_nw2ps_06v0 | 162 | 0 % | 1e+01 | 2e+01 | 0 % | 1e+01 | 2e+01 | 50 um2, 102 um, diode_ff, 125 C, v = 0.68: 0.00889869, foundry 0.000381938 A |
| diode_pd2nw_03v3 | 186 | 0 % | 6e+00 | 1e+01 | 0 % | 6e+00 | 1e+01 | 50 um2, 102 um, diode_ff, 175 C, v = 0.74: 0.0163317, foundry 0.00146706 A |
| diode_pd2nw_06v0 | 186 | 0 % | 7e+00 | 1e+01 | 0 % | 7e+00 | 1e+01 | 50 um2, 102 um, diode_ff, 175 C, v = 0.74: 0.0123072, foundry 0.000910785 A |
| diode_pw2dw | 126 | 0 % | 6e-04 | 7e-04 | 0 % | 6e-04 | 7e-04 | 100 um2, 40 um, diode_ss, -40 C, v = 0.79: 9.184e-06, foundry 9.18999e-06 A |

## Diode, reverse

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| diode_dw2ps | 804 | 0 % | 5e-02 | 6e-02 | 0 % | 5e-02 | 6e-02 | 50 um2, 102 um, diode_ff, 175 C, v = -0.23: 3.45331e-09, foundry 3.66076e-09 A |
| diode_nd2ps_03v3 | 1668 | 0 % | 3e+02 | 4e+02 | 0 % | 3e+02 | 4e+02 | 100 um2, 40 um, diode_ff, -40 C, v = -3.03: 2.53976e-09, foundry 7.00684e-12 A |
| diode_nd2ps_06v0 | 912 | 0 % | 8e-01 | 8e-01 | 0 % | 8e-01 | 8e-01 | 50 um2, 102 um, diode_ff, 175 C, v = -9.79: 1.08517e-09, foundry 6.07264e-10 A |
| diode_nw2ps_03v3 | 1722 | 0 % | 3e+00 | 4e+00 | 0 % | 3e+00 | 4e+00 | 100 um2, 40 um, diode_ss, 125 C, v = -9.79: 1.53277e-08, foundry 2.86628e-09 A |
| diode_nw2ps_06v0 | 936 | 0 % | 4e-04 | 3e-03 | 0 % | 4e-04 | 3e-03 | 50 um2, 102 um, diode_typical, 175 C, v = -0.28: 4.35395e-09, foundry 4.36815e-09 A |
| diode_pd2nw_03v3 | 1302 | 0 % | 2e+01 | 2e+01 | 4 % | 2e+01 | 2e+01 | 100 um2, 40 um, diode_ss, -40 C, v = -9.27: 1.94595e-11, foundry 1.16973e-12 A |
| diode_pd2nw_06v0 | 876 | 0 % | 6e-02 | 6e-02 | 0 % | 6e-02 | 6e-02 | 50 um2, 102 um, diode_typical, 175 C, v = -7.32: 3.66283e-10, foundry 3.45409e-10 A |
| diode_pw2dw | 756 | 0 % | 4e-04 | 4e-03 | 0 % | 4e-04 | 4e-03 | 50 um2, 102 um, diode_ss, 175 C, v = -0.26: 4.3674e-10, foundry 4.38296e-10 A |

## Diode, breakdown

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| diode_dw2ps | 684 | 0 % | 5e-02 | 1e+00 | 0 % | 1e-01 | 1e+00 | 100 um2, 40 um, diode_ss, 25 C, v = -30.98: 6.57598e-08, foundry 3.85754e-05 A |
| diode_nd2ps_03v3 | 432 | 0 % | 1e+00 | 1e+00 | 0 % | 1e+00 | 1e+00 | 100 um2, 40 um, diode_ff, 175 C, v = -9.92: 0.000326663, foundry 0.0272355 A |
| diode_nd2ps_06v0 | 324 | 0 % | 8e-01 | 9e-01 | 0 % | 8e-01 | 1e+00 | 50 um2, 102 um, diode_ff, 25 C, v = -11.35: 3.73572e-09, foundry 5.01581e-08 A |
| diode_nw2ps_03v3 | 432 | 0 % | 2e+06 | 4e+07 | 0 % | 1e+06 | 4e+07 | 100 um2, 40 um, diode_ff, 175 C, v = -12.13: 0.236979, foundry 5.62445e-09 A |
| diode_nw2ps_06v0 | 300 | 0 % | 1e+00 | 1e+00 | 0 % | 1e+00 | 1e+00 | 50 um2, 102 um, diode_ss, 25 C, v = -14.36: 2.94381e-10, foundry 2.14935e-07 A |
| diode_pd2nw_03v3 | 504 | 0 % | 7e+00 | 2e+01 | 0 % | 6e+00 | 2e+01 | 100 um2, 40 um, diode_typical, -40 C, v = -9.53: 2.41455e-11, foundry 1.45128e-12 A |
| diode_pd2nw_06v0 | 408 | 0 % | 3e-01 | 7e-01 | 0 % | 6e-01 | 9e-01 | 50 um2, 102 um, diode_ff, 25 C, v = -10.83: 1.32309e-08, foundry 4.52396e-08 A |
| diode_pw2dw | 732 | 2 % | 5e-03 | 3e-01 | 2 % | 5e-03 | 3e-01 | 50 um2, 102 um, diode_ff, 25 C, v = -15.17: 1.18541e-06, foundry 1.79434e-06 A |

## Noise of a transistor

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| nfet_03v3 | 96 | 2 % | 1e-05 | 2e-05 | 2 % | 1e-05 | 2e-05 | 10/10 um, vds, vgs, vbs = 0.1 / 0.8 / 0 V, fnoicor=1, f = 1e+05: 1.97978e-15, foundry 1.97974e-15 V2/Hz |
| nfet_03v3_dss | 96 | 4 % | 1e-05 | 2e-05 | 4 % | 1e-05 | 2e-05 | 10/10 um, vds, vgs, vbs = 0.1 / 0.8 / 0 V, fnoicor=1, f = 1e+05: 1.9807e-15, foundry 1.98066e-15 V2/Hz |
| nfet_06v0 | 96 | 0 % | 1e-05 | 2e-05 | 0 % | 1e-05 | 2e-05 | 10/10 um, vds, vgs, vbs = 3 / 1 / 0 V, fnoicor=0, f = 1e+05: 5.29818e-16, foundry 5.29808e-16 V2/Hz |
| nfet_06v0_nvt | 96 | 0 % | 4e-05 | 4e-05 | 0 % | 1e-05 | 2e-05 | 10/1.8 um, vds, vgs, vbs = 6 / 6 / 0 V, fnoicor=1, f = 1e+05: 1.64432e-14, foundry 1.6444e-14 V2/Hz |
| nfet_10v0_asym | 48 | 4 % | 7e-04 | 6e-03 | 4 % | 7e-04 | 6e-03 | 25/0.6 um, vds, vgs, vbs = 0.1 / 3 / 0 V, fnoicor=0, f = 1e+05: 5.60665e-15, foundry 5.63802e-15 V2/Hz |
| pfet_03v3 | 96 | 1 % | 2e-05 | 2e-05 | 1 % | 2e-05 | 2e-05 | 10/10 um, vds, vgs, vbs = -1.8 / -1.8 / -0 V, fnoicor=0, f = 1e+05: 7.15059e-16, foundry 7.15044e-16 V2/Hz |
| pfet_03v3_dss | 96 | 2 % | 2e-05 | 2e-05 | 2 % | 2e-05 | 2e-05 | 10/10 um, vds, vgs, vbs = -1.8 / -1.8 / -0 V, fnoicor=0, f = 1e+05: 7.15458e-16, foundry 7.15443e-16 V2/Hz |
| pfet_06v0 | 96 | 15 % | 2e-05 | 2e-05 | 5 % | 2e-05 | 2e-05 | 10/10 um, vds, vgs, vbs = -3 / -3 / -0 V, fnoicor=0, f = 1e+05: 6.11617e-16, foundry 6.11605e-16 V2/Hz |
| pfet_06v0_dss | 96 | 11 % | 2e-05 | 2e-05 | 2 % | 2e-05 | 2e-05 | 10/10 um, vds, vgs, vbs = -0.1 / -1 / -0 V, fnoicor=1, f = 1e+05: 1.3691e-14, foundry 1.36907e-14 V2/Hz |
| pfet_10v0_asym | 48 | 0 % | 8e-03 | 9e-03 | 0 % | 8e-03 | 9e-03 | 25/0.6 um, vds, vgs, vbs = -0.1 / -0.86 / -0 V, fnoicor=0, f = 1e+05: 2.69421e-15, foundry 2.6695e-15 V2/Hz |

## Noise of a resistor

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| npolyf_s | 16 | 31 % | 2e-05 | 2e-05 | 0 % | 1e+00 | 1e+00 | 50/150 um, 1 mA, f = 1e+04: 6.66915e-22, foundry 6.66902e-22 A2/Hz |
| npolyf_u | 16 | 50 % | 1e-05 | 2e-05 | 0 % | 1e+00 | 1e+00 | 50/150 um, 1 mA, f = 1e+05: 1.80035e-23, foundry 1.80031e-23 A2/Hz |
| ppolyf_s | 16 | 18 % | 2e-05 | 2e-05 | 0 % | 1e+00 | 1e+00 | 50/150 um, 1 mA, f = 1e+04: 6.27501e-22, foundry 6.27489e-22 A2/Hz |
| ppolyf_u | 16 | 37 % | 1e-05 | 2e-05 | 0 % | 1e+00 | 1e+00 | 50/150 um, 1 mA, f = 1e+05: 1.57062e-23, foundry 1.57059e-23 A2/Hz |
| ppolyf_u_1k | 16 | 62 % | 2e-05 | 2e-05 | 0 % | 1e+00 | 1e+00 | 50/150 um, 1 mA, f = 1e+05: 5.5066e-24, foundry 5.50649e-24 A2/Hz |
| ppolyf_u_1k_6p0 | 16 | 62 % | 2e-05 | 2e-05 | 0 % | 1e+00 | 1e+00 | 50/150 um, 1 mA, f = 1e+05: 5.5066e-24, foundry 5.50649e-24 A2/Hz |
| ppolyf_u_2k | 16 | 50 % | 2e-05 | 2e-05 | 0 % | 1e+00 | 1e+00 | 50/150 um, 1 mA, f = 1e+04: 3.0848e-24, foundry 3.08474e-24 A2/Hz |
| ppolyf_u_2k_6p0 | 16 | 50 % | 2e-05 | 2e-05 | 0 % | 1e+00 | 1e+00 | 50/150 um, 1 mA, f = 1e+04: 3.0848e-24, foundry 3.08474e-24 A2/Hz |
| ppolyf_u_3k | 16 | 62 % | 1e-05 | 1e-05 | 0 % | 1e+00 | 1e+00 | 50/150 um, 1 mA, f = 1e+05: 1.85941e-24, foundry 1.85938e-24 A2/Hz |

## Current below 0.1 pA

| device | numbers | Sumac: equal | nine of ten | largest | ngspice: equal | nine of ten | largest | the largest of Sumac |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| diode_dw2ps | 894 | 0 % | 4e-01 | inf | 16 % | 6e-01 | inf | 100 um2, 40 um, diode_ff, -40 C, v = 0.18: 2.11005e-17, foundry 0 A |
| diode_nd2ps_03v3 | 180 | 0 % | 4e+02 | 4e+02 | 9 % | 4e+02 | 4e+02 | 100 um2, 40 um, diode_ff, -40 C, v = -1.21: 2.94984e-13, foundry 7.77156e-16 A |
| diode_nd2ps_06v0 | 1044 | 0 % | 4e-01 | 1e+00 | 16 % | 6e-01 | 2e+00 | 100 um2, 40 um, diode_ss, 25 C, v = -8.49: 9.24072e-16, foundry 4.44089e-16 A |
| diode_nw2ps_03v3 | 126 | 0 % | 3e+00 | 3e+00 | 8 % | 3e+00 | 3e+00 | 100 um2, 40 um, diode_ff, -40 C, v = -0.3: 3.50496e-14, foundry 8.40994e-15 A |
| diode_nw2ps_06v0 | 1068 | 0 % | 4e-01 | 1e+00 | 32 % | 5e-01 | 2e+00 | 100 um2, 40 um, diode_ss, 25 C, v = -7.48: 9.53011e-16, foundry 4.44089e-16 A |
| diode_pd2nw_03v3 | 474 | 0 % | 2e+01 | 2e+01 | 10 % | 2e+01 | 2e+01 | 100 um2, 40 um, diode_ff, -40 C, v = -3.81: 2.01491e-13, foundry 1.19904e-14 A |
| diode_pd2nw_06v0 | 996 | 0 % | 4e-01 | inf | 16 % | 6e-01 | inf | 100 um2, 40 um, diode_ff, -40 C, v = -8.75: 8.75e-16, foundry 0 A |
| diode_pw2dw | 858 | 0 % | 4e-01 | 1e+00 | 16 % | 5e-01 | 2e+00 | 100 um2, 40 um, diode_ss, 25 C, v = -8.66: 9.10318e-16, foundry 4.44089e-16 A |
| nfet_03v3 | 3936 | 95 % | 0 | 5e-06 | 95 % | 0 | 5e-06 | 0.5/10 um, -40 C, vbs = -3.3 V, vgs = 1.2: 6.049e-14, foundry 6.04903e-14 A |
| nfet_03v3_dss | 3936 | 36 % | 5e-05 | 2e-04 | 39 % | 7e-05 | 2e-04 | 10/5 um, 125 C, vbs = -3.3 V, vgs = 0.3: 1.06721e-14, foundry 1.06694e-14 A |
| nfet_06v0 | 3647 | 98 % | 0 | 5e-07 | 98 % | 0 | 5e-07 | 5/5 um, -40 C, vbs = -3 V, vgs = 1.25: 3.63822e-14, foundry 3.63823e-14 A |
| nfet_06v0_dss | 3647 | 47 % | 3e-05 | 9e-05 | 49 % | 2e-05 | 1e-04 | 10/0.7 um, -40 C, vbs = -3 V, vgs = 0.7: 1.06101e-14, foundry 1.06091e-14 A |
| nfet_06v0_nvt | 425 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| nfet_10v0_asym | 4177 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| npn_00p54x02p00 | 237 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| npn_00p54x04p00 | 222 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| npn_00p54x08p00 | 195 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| npn_00p54x16p00 | 171 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| npn_05p00x05p00 | 174 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| npn_10p00x10p00 | 153 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| pfet_03v3 | 5680 | 99 % | 0 | 1e-06 | 99 % | 0 | 1e-06 | 1/10 um, -40 C, vbs = 3.3 V, vgs = -1.55: 9.13723e-14, foundry 9.13725e-14 A |
| pfet_03v3_dss | 5680 | 63 % | 1e-05 | 5e-05 | 65 % | 2e-05 | 7e-05 | 10/10 um, -40 C, vbs = 2.475 V, vgs = -0.9: 1.0505e-14, foundry 1.05044e-14 A |
| pfet_06v0 | 5082 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| pfet_06v0_dss | 5082 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| pfet_10v0_asym | 2367 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| pnp_05p00x00p42 | 243 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| pnp_05p00x05p00 | 195 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| pnp_10p00x00p42 | 219 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
| pnp_10p00x10p00 | 173 | 100 % | 0 | 0 | 100 % | 0 | 0 | none |
