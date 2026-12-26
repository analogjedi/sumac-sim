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
