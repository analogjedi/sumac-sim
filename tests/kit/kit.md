# The SkyWater 130 kit in Sumac and in ngspice 47

Written by `kit.py`, which has the details of the circuits; change `kit.head.md`
or the program, not `kit.md`. Every device is built in several sizes and
variants, transistors in the centers of the size bins of their model cards. All its terminals
hang on voltage sources, whose currents are compared at an operating point and
along DC sweeps through all regions of operation. The numbers are the largest
relative difference of any terminal current, gate and body included, over all
sizes and bias points; `current` is the largest current in amperes, to show that
the device was on. The corner is `tt` where a column gives a temperature, and
the temperature 27 C where it gives a corner.

A DC current may differ by 1e-6 of itself, or, if that is more, by

* 1e-14 of the largest current in the same device at the same bias, and the last
  digit of the highest voltage times the largest conductance inside: rounding;
* 0.2 pA (1 pA in 20 V transistors) for each parallel device: ngspice stops as
  soon as currents settle to `abstol`, which is 10 pA. With less it often finds
  no operating point.

A difference inside these bounds counts as 0 where the bounds are wider than
1e-6.

Diodes with a perimeter are not compared beyond 10 V in reverse. In breakdown
ngspice leaves out the current of the sidewall unless the sidewall has a
resistance of its own (`vdsw` in `dioload.c`). Diodes without a perimeter are
compared there. For the same reason the source junctions and the bodies of the
high-voltage transistors stay below breakdown.

## AC

The last column compares AC currents from 100 kHz to 10 MHz at a few bias points
and all temperatures and corners, relative to the largest current of the device.
It has wider limits, because the slopes in ngspice are not all those of its own
DC curves:

* Resistors, limit 0.15: the slope of `pow` with a negative base has the wrong
  sign (see `docs/spec/ngspice-numerics.md`), which `res_high_po` meets below
  1.6 V. `res_high_po_2p85` with w = 0.35, l = 1 at 1 V and -40 C has 5.02 mS in
  the AC analysis of ngspice and 4.4586 mS both along its DC curve and in Sumac.
* Bipolar transistors, limit 0.15: ngspice takes the base resistance for
  constant, although it falls with the base current. `npn_05v5_w1p00l2p00`,
  saturated at 125 C, has a gm of 1.290 mS in the AC analysis of ngspice and
  1.4479 mS both along its DC curve and in Sumac.
* MOSFETs, limit 0.03: some terms are missing in the slopes of BSIM4 and BSIM3.
  `crates/sumac-bsim4/tests/reference/exact-slopes.patch` lists those of
  BSIM4.5. With the patch, `nfet_01v8` agrees to 5e-9 and `pfet_01v8_lvt` to
  3e-9 at 27 C.
* `nfet_g5v0d16v0__base` without `pd` and `ps`, 3e-5: the side wall of a junction
  whose perimeter is shorter than the gate edge has no length in Sumac and a
  negative one in ngspice (section 10.6 of `docs/spec/ngspice-numerics.md`).

## Noise

*noise* compares the noise of the terminal currents of bipolars, diodes and resistors from
1 Hz to 1 GHz, at all three temperatures. The limit is 1e-6, for bipolars 0.03, because the
noise of the base passes through the slope that is missing in ngspice, see above; they are
not compared in saturation, where it counts most. ngspice gives a resistor with an equation,
like all precision resistors of the kit, noise only if its start file says `set
enable_noisy_r`, as here, and forgets a multiplier in it, so it gets two resistors instead
of `m=2`. ngspice also takes what flows through `gmin`, which is there for the solver, for shot
noise of a diode. Sumac does not, so `kit.py` adds it to Sumac's side here.

*thermal* needs no ngspice. A device without current is in equilibrium, and the power of its
noise is 4kT times the real part of the admittance that Sumac's own AC analysis gives. That
is asked of every resistor at 0 V and of every transistor that is switched on and has no
voltage across it. For resistors the limit is 1e-6. Transistors make between 0.86 and 1.00
of that power: the manual has `Ids/Vdseff` where the rule has the slope of the current, and at
0 V the two differ by the factor `Vdsat/(Vdsat + delta)`. With `delta` = 0.01 V, as in most cards,
this is 1 to 3 %, but the cards of the `rf_` transistors have up to 0.097 V.

ngspice cannot judge the noise of the transistors. With `tnoimod=1`, as in all BSIM4 cards of the kit,
the manual takes a part of the noise out of the channel and puts it as a voltage in series with
the source. In the code of version 4.5, which all of these cards but that of `pfet_20v0` ask for,
this voltage is all but lost, and nothing limits the part that is taken out. In ngspice an
`nfet_01v8` of 1/0.15 um at vgs = 1.8 V makes 0.83 of 4kT times its conductance, an
`nfet_g5v0d10v5` of 1/0.5 um at 1.8 V 0.58 of it, and at 3.3 V and 5 V the result is not a number.
The code of version 4.6 has both right, and Sumac takes the whole noise with all cards, as the
manual has it.

The transistors with BSIM3 cards (`special_nfet_pass`, `special_nfet_latch`, `special_pfet_pass`,
`special_pfet_latch`, `special_nfet_pass_flash`) have another formula and are left out of *thermal*.

## The model check of ngspice

The start file of the kit contains `set ng_nomodcheck`, and so does the one used
here. BSIM4 then uses every parameter as it is, while the model as published
pulls some back into range (`paramchk = 1`, the default, which no card of the kit
changes). Sumac always does as the card says; it reads neither the start file
nor `.control` blocks. For every device but one this makes no difference: Sumac
agrees with ngspice without the check at all conditions of the table, and with
`kit.py --model-check` in `tt` at 27 C. The exception is `nfet_20v0_reverse_iso`
with `prwg = -0.26` and `rdswmin` below zero at 27 C. Its bare transistor at Vgs = 3 V,
Vbs = -1.5 V carries, in ngspice without the check, 1.00 mA at Vds = -1 V,
0.12 mA at -1.6 V and 12.6 mA at -1.8 V. So the table compares this device with
ngspice with its check on. Sumac prints a warning for each parameter it replaces.

Off the grid of the process there is a second case. ngspice takes a size up to
1 nm beyond the edge of a bin for that bin, unless plain numbers on the line that
calls the subcircuit let it drop the other cards beforehand. Half a nanometer
beyond their edges, 15 cards of `pfet_01v8_hvt` and 7 of `pfet_01v8` have an `a2`
between 1 and 1.006. `pfet_01v8_hvt` with w = 1.68064, l = 0.501 handed down
through the parameters of a subcircuit carries, at Vds = Vgs = -1.8 V, 64.4279 uA
in ngspice without the check and 64.4300 uA with it. Sumac uses 1, as ngspice
with its check does, and says so: over all such sizes of the two devices in `tt`
at 27 C it agrees with that ngspice in all 12232 currents and differs from the
other one in 111, by up to 7.6e-4 of a drain current and 1.6e-2 of a body
current. On all four corners of every bin, reached the same way,
`nfet_20v0_reverse_iso` remains the only device that the check changes.

## Not comparable

* `special_pfet_pass`: ngspice stops with "unknown subckt", because the kit
  writes the name of the subcircuit after the parameters on the line that calls it.
* 16 V transistors with a drain perimeter given, beyond the breakdown of the
  drain. `nfet_g5v0d16v0` (w = 5, l = 2.22, ad = 1.45) at Vds = 16 V, Vbs = -1.34 V
  has a body current of 0.76163 mA with pd = 0 in both programs. With pd = 10.58,
  which makes the junction larger, ngspice gives less, 0.71435 mA; the reason is
  the sidewall mentioned above.
* `pfet_g5v0d16v0` without `ad`, with the solver KLU, which the start file of the
  kit switches on (`option klu`): a diode inside then has an area of zero, and
  ngspice stops with "singular matrix: check node d.x1.dnw2#internal". The runs
  here use the default solver, with which it works.

272 devices, 1256 checks: 1249 pass, 0 fail, 7 without reference.

## MOSFETs

| device | ngspice | Sumac | current | DC -40 C | DC 27 C | DC 125 C | DC ff | DC fs | DC sf | DC ss | AC | thermal |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| cap_vpp_11p3x11p8_l1m1m2m3m4_shieldm5_nhv__base | yes | yes | 1e-02 | < 1e-9 | 2e-08 | 3e-09 | 3e-09 | < 1e-9 | 2e-09 | < 1e-9 | 5e-06 | 2e-03 |
| esd_nfet_01v8 | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | 1e-09 | 1e-08 | < 1e-9 | 2e-09 | 1e-09 | 6e-04 | 4e-02 |
| esd_nfet_g5v0d10v5 | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | 9e-09 | < 1e-9 | < 1e-9 | 1e-08 | < 1e-9 | 3e-08 | 3e-02 |
| esd_pfet_g5v0d10v5 | yes | yes | 3e-02 | 6e-09 | 1e-09 | 1e-08 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-08 | 5e-06 | 4e-03 |
| nfet_01v8 | yes | yes | 2e-02 | 5e-09 | 2e-09 | 9e-09 | 3e-09 | 1e-09 | 3e-09 | 7e-09 | 2e-04 | 3e-02 |
| nfet_01v8_lvt | yes | yes | 2e-02 | 1e-08 | < 1e-9 | 6e-09 | 3e-09 | 3e-09 | 1e-09 | < 1e-9 | 3e-04 | 3e-02 |
| nfet_03v3_nvt | yes | yes | 6e-03 | 1e-08 | 4e-09 | < 1e-9 |  |  |  |  | 3e-08 | 1e-02 |
| nfet_05v0_nvt | yes | yes | 7e-03 | 4e-09 | 2e-09 | 1e-08 | 1e-08 | 6e-09 | 1e-08 | 1e-08 | 2e-07 | 3e-03 |
| nfet_20v0 | yes | yes | 2e-02 | < 1e-9 | < 1e-9 | < 1e-9 |  |  |  |  | 7e-08 | 3e-03 |
| nfet_20v0_iso | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | 2e-09 |  |  |  |  | 8e-08 | 1e-02 |
| nfet_20v0_nvt | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | < 1e-9 |  |  |  |  | 2e-05 | 1e-02 |
| nfet_20v0_reverse_iso | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 |  |  |  |  | 4e-06 | 2e-02 |
| nfet_20v0_zvt | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | < 1e-9 |  |  |  |  | 2e-04 | 3e-02 |
| nfet_g5v0d10v5 | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | 2e-08 | 2e-08 | 6e-09 | 9e-09 | 4e-09 | 2e-04 | 2e-02 |
| nfet_g5v0d16v0 | yes | yes | 4e-02 | 8e-08 | 1e-07 | 5e-08 |  |  |  |  | 5e-07 | 9e-04 |
| nfet_g5v0d16v0__base | yes | yes | 2e-01 | 5e-08 | 4e-08 | 9e-08 |  |  |  |  | 3e-05 | 3e-03 |
| pfet_01v8 | yes | yes | 6e-03 | 5e-09 | 2e-09 | 7e-09 | 5e-09 | 3e-09 | 1e-08 | 2e-09 | 2e-03 | 2e-02 |
| pfet_01v8_hvt | yes | yes | 4e-03 | 1e-08 | 3e-09 | 3e-09 | 1e-09 | 2e-09 | 8e-09 | 7e-09 | 2e-03 | 2e-02 |
| pfet_01v8_lvt | yes | yes | 5e-03 | 2e-09 | 3e-09 | 2e-09 | 2e-09 | 3e-09 | 4e-09 | 2e-09 | 5e-03 | 5e-02 |
| pfet_01v8_mvt | yes | yes | 1e-03 | 2e-09 | 5e-09 | 8e-09 | 6e-09 | 7e-09 | 9e-09 | 4e-09 | 1e-04 | 1e-02 |
| pfet_20v0 | yes | yes | 2e-02 | < 1e-9 | < 1e-9 | < 1e-9 |  |  |  |  | < 1e-9 | 2e-03 |
| pfet_g5v0d10v5 | yes | yes | 2e-02 | 6e-09 | 5e-09 | < 1e-9 | 2e-09 | < 1e-9 | 1e-09 | 4e-09 | 8e-05 | 6e-03 |
| pfet_g5v0d16v0 | yes | yes | 8e-03 | < 1e-9 | < 1e-9 | < 1e-9 |  |  |  |  | 3e-04 | 2e-03 |
| pfet_g5v0d16v0__base | yes | yes | 9e-03 | < 1e-9 | < 1e-9 | < 1e-9 |  |  |  |  | 3e-04 | 5e-03 |
| rf_nfet_01v8_bm02 | yes | yes | 3e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-03 | 1e-01 |
| rf_nfet_01v8_bm02w1p65l0p15 | yes | yes | 4e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 9e-04 | 7e-02 |
| rf_nfet_01v8_bm02w1p65l0p18 | yes | yes | 3e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 4e-04 | 5e-02 |
| rf_nfet_01v8_bm02w1p65l0p25 | yes | yes | 3e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-04 | 4e-02 |
| rf_nfet_01v8_bm02w3p00 | yes | yes | 4e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 9e-04 | 1e-01 |
| rf_nfet_01v8_bm02w3p00l0p15 | yes | yes | 7e-03 | < 1e-9 | < 1e-9 | 1e-08 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 8e-04 | 7e-02 |
| rf_nfet_01v8_bm02w3p00l0p18 | yes | yes | 6e-03 | < 1e-9 | < 1e-9 | 9e-08 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-04 | 7e-02 |
| rf_nfet_01v8_bm02w3p00l0p25 | yes | yes | 5e-03 | < 1e-9 | < 1e-9 | 3e-08 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-04 | 6e-02 |
| rf_nfet_01v8_bm02w5p00 | yes | yes | 7e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 9e-04 | 1e-01 |
| rf_nfet_01v8_bm02w5p00l0p15 | yes | yes | 1e-02 | < 1e-9 | < 1e-9 | 4e-08 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 8e-04 | 7e-02 |
| rf_nfet_01v8_bm02w5p00l0p18 | yes | yes | 1e-02 | < 1e-9 | < 1e-9 | 6e-08 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-04 | 7e-02 |
| rf_nfet_01v8_bm02w5p00l0p25 | yes | yes | 9e-03 | < 1e-9 | < 1e-9 | 2e-08 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 9e-05 | 6e-02 |
| rf_nfet_01v8_bm04 | yes | yes | 3e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 9e-04 | 9e-02 |
| rf_nfet_01v8_bm04w1p65l0p15 | yes | yes | 7e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 8e-04 | 7e-02 |
| rf_nfet_01v8_bm04w1p65l0p18 | yes | yes | 6e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-04 | 7e-02 |
| rf_nfet_01v8_bm04w1p65l0p25 | yes | yes | 6e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-04 | 6e-02 |
| rf_nfet_01v8_bm04w3p00 | yes | yes | 4e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 9e-04 | 9e-02 |
| rf_nfet_01v8_bm04w3p00l0p15 | yes | yes | 1e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 8e-04 | 7e-02 |
| rf_nfet_01v8_bm04w3p00l0p18 | yes | yes | 1e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-04 | 6e-02 |
| rf_nfet_01v8_bm04w3p00l0p25 | yes | yes | 1e-02 | < 1e-9 | < 1e-9 | 7e-08 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 9e-05 | 5e-02 |
| rf_nfet_01v8_bm04w5p00 | yes | yes | 7e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 9e-04 | 9e-02 |
| rf_nfet_01v8_bm04w5p00l0p15 | yes | yes | 2e-02 | < 1e-9 | < 1e-9 | 8e-08 | < 1e-9 | < 1e-9 | 6e-08 | < 1e-9 | 8e-04 | 7e-02 |
| rf_nfet_01v8_bm04w5p00l0p18 | yes | yes | 2e-02 | < 1e-9 | < 1e-9 | 3e-08 | < 1e-9 | < 1e-9 | 2e-07 | < 1e-9 | 3e-04 | 6e-02 |
| rf_nfet_01v8_bm04w5p00l0p25 | yes | yes | 2e-02 | < 1e-9 | < 1e-9 | 2e-08 | 1e-07 | < 1e-9 | 5e-08 | < 1e-9 | 9e-05 | 5e-02 |
| rf_nfet_01v8_lvt_af02w0p42l0p15 | yes | yes | 1e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 2e-02 |
| rf_nfet_01v8_lvt_af02w0p84l0p15 | yes | yes | 2e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 2e-02 |
| rf_nfet_01v8_lvt_af02w3p00l0p15 | yes | yes | 7e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-04 | 2e-02 |
| rf_nfet_01v8_lvt_af04w0p84l0p15 | yes | yes | 4e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 2e-02 |
| rf_nfet_01v8_lvt_af04w3p00l0p15 | yes | yes | 1e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-04 | 2e-02 |
| rf_nfet_01v8_lvt_af08w0p84l0p15 | yes | yes | 8e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 2e-02 |
| rf_nfet_01v8_lvt_af08w3p00l0p15 | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-04 | 2e-02 |
| rf_nfet_01v8_lvt_bm02 | yes | yes | 3e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-03 | 1e-01 |
| rf_nfet_01v8_lvt_bm02w3p00 | yes | yes | 5e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-03 | 1e-01 |
| rf_nfet_01v8_lvt_bm02w5p00 | yes | yes | 1e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-03 | 7e-02 |
| rf_nfet_01v8_lvt_bm02w5p00l0p18 | yes | yes | 9e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 6e-04 | 8e-02 |
| rf_nfet_01v8_lvt_bm02w5p00l0p25 | yes | yes | 8e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 7e-02 |
| rf_nfet_01v8_lvt_bm04 | yes | yes | 3e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-03 | 1e-01 |
| rf_nfet_01v8_lvt_bm04w3p00 | yes | yes | 5e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-03 | 8e-02 |
| rf_nfet_01v8_lvt_bm04w5p00 | yes | yes | 1e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-03 | 8e-02 |
| rf_nfet_01v8_lvt_bm04w5p00l0p18 | yes | yes | 8e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 4e-04 | 7e-02 |
| rf_nfet_01v8_lvt_bm04w5p00l0p25 | yes | yes | 8e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 6e-04 | 6e-02 |
| rf_nfet_g5v0d10v5_bm02 | yes | yes | 9e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 4e-08 | 2e-02 |
| rf_nfet_g5v0d10v5_bm02w3p00l0p50 | yes | yes | 9e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 5e-08 | 2e-02 |
| rf_nfet_g5v0d10v5_bm02w5p00 | yes | yes | 1e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 8e-04 | 2e-02 |
| rf_nfet_g5v0d10v5_bm02w5p00l0p50 | yes | yes | 1e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 6e-08 | 2e-02 |
| rf_nfet_g5v0d10v5_bm04 | yes | yes | 9e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 7e-04 | 2e-02 |
| rf_nfet_g5v0d10v5_bm04w3p00l0p50 | yes | yes | 2e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 4e-08 | 2e-02 |
| rf_nfet_g5v0d10v5_bm04w5p00 | yes | yes | 1e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 7e-04 | 2e-02 |
| rf_nfet_g5v0d10v5_bm04w5p00l0p50 | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 5e-08 | 2e-02 |
| rf_nfet_g5v0d10v5_bm04w7p00 | yes | yes | 2e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 4e-08 | 2e-02 |
| rf_nfet_g5v0d10v5_bm04w7p00l0p50 | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 5e-08 | 2e-02 |
| rf_nfet_g5v0d10v5_bm10 | yes | yes | 9e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 7e-04 | 2e-02 |
| rf_nfet_g5v0d10v5_bm10w3p00l0p50 | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 4e-08 | 2e-02 |
| rf_nfet_g5v0d10v5_bm10w5p00 | yes | yes | 1e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 7e-04 | 2e-02 |
| rf_nfet_g5v0d10v5_bm10w5p00l0p50 | yes | yes | 7e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 5e-08 | 2e-02 |
| rf_nfet_g5v0d10v5_bm10w7p00 | yes | yes | 1e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 7e-04 | 2e-02 |
| rf_nfet_g5v0d10v5_bm10w7p00l0p50 | yes | yes | 1e-01 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 5e-08 | 2e-02 |
| rf_pfet_01v8_af02w0p84l0p15 | yes | yes | 9e-04 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-04 | 1e-02 |
| rf_pfet_01v8_af02w1p68l0p15 | yes | yes | 2e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-04 | 1e-02 |
| rf_pfet_01v8_af02w3p00l0p15 | yes | yes | 3e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-04 | 1e-02 |
| rf_pfet_01v8_af02w5p00l0p15 | yes | yes | 5e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 1e-02 |
| rf_pfet_01v8_af04w1p68l0p15 | yes | yes | 3e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-04 | 1e-02 |
| rf_pfet_01v8_bm02 | yes | yes | 9e-04 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-02 | 7e-02 |
| rf_pfet_01v8_bm02w1p65l0p15 | yes | yes | 2e-03 | < 1e-9 | < 1e-9 | 2e-07 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 6e-02 |
| rf_pfet_01v8_bm02w1p65l0p18 | yes | yes | 1e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 6e-02 |
| rf_pfet_01v8_bm02w1p65l0p25 | yes | yes | 8e-04 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 6e-02 |
| rf_pfet_01v8_bm02w3p00 | yes | yes | 1e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 7e-03 | 1e-01 |
| rf_pfet_01v8_bm02w3p00l0p15 | yes | yes | 3e-03 | < 1e-9 | < 1e-9 | 8e-08 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 1e-01 |
| rf_pfet_01v8_bm02w3p00l0p18 | yes | yes | 2e-03 | < 1e-9 | < 1e-9 | 6e-08 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 1e-01 |
| rf_pfet_01v8_bm02w3p00l0p25 | yes | yes | 1e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 5e-02 |
| rf_pfet_01v8_bm02w5p00 | yes | yes | 2e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 9e-04 | 1e-01 |
| rf_pfet_01v8_bm02w5p00l0p15 | yes | yes | 5e-03 | < 1e-9 | < 1e-9 | 2e-08 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 8e-02 |
| rf_pfet_01v8_bm02w5p00l0p18 | yes | yes | 4e-03 | < 1e-9 | < 1e-9 | 5e-08 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 6e-02 |
| rf_pfet_01v8_bm02w5p00l0p25 | yes | yes | 2e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 6e-02 |
| rf_pfet_01v8_bm04 | yes | yes | 8e-04 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 9e-04 | 7e-02 |
| rf_pfet_01v8_bm04w1p65l0p15 | yes | yes | 3e-03 | < 1e-9 | < 1e-9 | 6e-08 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 6e-02 |
| rf_pfet_01v8_bm04w1p65l0p18 | yes | yes | 2e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 5e-02 |
| rf_pfet_01v8_bm04w1p65l0p25 | yes | yes | 2e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 6e-02 |
| rf_pfet_01v8_bm04w3p00 | yes | yes | 1e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 9e-04 | 1e-01 |
| rf_pfet_01v8_bm04w3p00l0p15 | yes | yes | 6e-03 | < 1e-9 | < 1e-9 | 1e-07 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-04 | 1e-01 |
| rf_pfet_01v8_bm04w3p00l0p18 | yes | yes | 4e-03 | < 1e-9 | < 1e-9 | 7e-08 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 1e-01 |
| rf_pfet_01v8_bm04w3p00l0p25 | yes | yes | 3e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 4e-02 |
| rf_pfet_01v8_bm04w5p00 | yes | yes | 2e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-03 | 1e-01 |
| rf_pfet_01v8_bm04w5p00l0p15 | yes | yes | 9e-03 | < 1e-9 | < 1e-9 | 6e-08 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 8e-02 |
| rf_pfet_01v8_bm04w5p00l0p18 | yes | yes | 7e-03 | < 1e-9 | < 1e-9 | 1e-07 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 6e-02 |
| rf_pfet_01v8_bm04w5p00l0p25 | yes | yes | 5e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 6e-02 |
| rf_pfet_01v8_mvt_af02w0p84l0p15 | yes | yes | 1e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-04 | 1e-02 |
| rf_pfet_01v8_mvt_af02w1p68l0p15 | yes | yes | 2e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 9e-03 |
| rf_pfet_01v8_mvt_af04w1p68l0p15 | yes | yes | 4e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-04 | 9e-03 |
| special_nfet_01v8 | yes | yes | 2e-02 | 5e-09 | 2e-09 | 9e-09 | 3e-09 | 1e-09 | 3e-09 | 7e-09 | 2e-04 | 3e-02 |
| special_nfet_latch | yes | yes | 4e-04 | 4e-09 | < 1e-9 | 5e-09 | 7e-09 | 4e-09 | 8e-09 | 3e-09 | 8e-08 |  |
| special_nfet_pass | yes | yes | 4e-04 | < 1e-9 | 3e-09 | 1e-08 | 1e-09 | 1e-09 | 2e-09 | 3e-09 | 2e-07 |  |
| special_nfet_pass_flash | yes | yes | 1e-02 | 2e-09 | 2e-08 | 2e-09 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 6e-08 |  |
| special_nfet_pass_lvt | yes | yes | 7e-04 | 2e-09 | 1e-09 | 4e-09 | 4e-09 | 3e-09 | 4e-09 | 3e-09 | 1e-05 | 4e-02 |
| special_pfet_01v8_hvt | yes | yes | 4e-03 | 1e-08 | 3e-09 | 3e-09 | 1e-09 | 2e-09 | 8e-09 | 7e-09 | 2e-03 | 2e-02 |
| special_pfet_latch | yes | yes | 2e-04 | < 1e-9 | 2e-09 | 4e-09 | 4e-09 | 3e-09 | 2e-09 | 2e-09 | 1e-07 |  |
| special_pfet_pass | no | yes |  |  |  |  |  |  |  |  |  |  |

## Bipolars

| device | ngspice | Sumac | current | DC -40 C | DC 27 C | DC 125 C | AC | noise |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| npn_05v5_w1p00l1p00 | yes | yes | 2e-03 | 1e-09 | 9e-09 | 4e-08 | 1e-04 | 4e-03 |
| npn_05v5_w1p00l2p00 | yes | yes | 4e-03 | < 1e-9 | 1e-08 | < 1e-9 | 1e-01 | 4e-03 |
| npn_11v0_w1p00l1p00 | yes | yes | 7e-03 | 2e-09 | 2e-09 | 4e-09 | 8e-03 | 2e-02 |
| pnp_05v5_w0p68l0p68 | yes | yes | 7e-04 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-03 | 4e-03 |
| pnp_05v5_w3p40l3p40 | yes | yes | 9e-03 | < 1e-9 | < 1e-9 | 3e-09 | 6e-02 | 2e-03 |

## Diodes

| device | ngspice | Sumac | current | DC -40 C | DC 27 C | DC 125 C | AC | noise |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| model diode_pd2nw_05v5 | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-07 |
| model diode_pd2nw_05v5_hvt | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-07 |
| model diode_pd2nw_05v5_lvt | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-07 |
| model diode_pd2nw_11v0 | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-07 |
| model diode_pw2nd_05v5 | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-07 |
| model diode_pw2nd_05v5__extended_drain | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-07 |
| model diode_pw2nd_05v5_lvt | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-07 |
| model diode_pw2nd_05v5_nvt | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-07 |
| model diode_pw2nd_11v0 | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-07 |
| model model__parasitic__diode_ps2dn | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-07 |
| model model__parasitic__diode_ps2dn__extended_drain | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-07 |
| model model__parasitic__diode_ps2nw | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-07 |
| model model__parasitic__diode_pw2dn | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-09 | 2e-07 |
| model model__parasitic__diode_pw2dn__extended_drain | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-09 | 2e-07 |
| model nfet_20v0_nvt__parasitic__diode_ps2dn | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-07 |
| model nfet_20v0_zvt__parasitic__diode_ps2dn__extended_drain | yes | yes | 5e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| model pfet_20v0__parasitic__diode_pw2dn | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-07 |
| model pfet_g5v0d16v0__parasitic__diode_pw2dn | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-07 |
| diode_pd2nw_05v5 | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-07 |
| diode_pd2nw_05v5_hvt | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-07 |
| diode_pd2nw_05v5_lvt | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-07 |
| diode_pd2nw_11v0 | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-07 |
| diode_pw2nd | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-07 |
| diode_pw2nd_05v5 | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-07 |
| diode_pw2nd_05v5_lvt | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-07 |
| diode_pw2nd_05v5_nvt | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-07 |
| diode_pw2nd_11v0 | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 2e-07 |

## Resistors

| device | ngspice | Sumac | current | DC -40 C | DC 27 C | DC 125 C | AC | noise | thermal |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| model mrcl1 | yes | yes | 6e-01 | 0 | 0 | 0 | < 1e-9 | 0 | 3e-07 |
| model mrcn | yes | yes | 3e-02 | 0 | 0 | 0 | < 1e-9 | 0 | 3e-07 |
| model mrcp | yes | yes | 8e-03 | 0 | 0 | 0 | < 1e-9 | < 1e-9 | 3e-07 |
| model mrcp1 | yes | yes | 4e-02 | 0 | 0 | 0 | < 1e-9 | 0 | 3e-07 |
| model mrcrdlcon | yes | yes | 1e+03 | 0 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| model mrcvia | yes | yes | 1e+00 | 0 | 0 | 0 | < 1e-9 | 0 | 3e-07 |
| model mrcvia2 | yes | yes | 2e+00 | 0 | 0 | 0 | < 1e-9 | 0 | 3e-07 |
| model mrcvia3 | yes | yes | 2e+00 | 0 | 0 | 0 | < 1e-9 | 0 | 3e-07 |
| model mrcvia4 | yes | yes | 2e+01 | 0 | < 1e-9 | 0 | < 1e-9 | < 1e-9 | 3e-07 |
| model short | yes | yes | 5e+02 | 0 | 0 | 0 | 0 | 0 | 3e-07 |
| model res_generic_l1 | yes | yes | 1e+00 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| model res_generic_m1 | yes | yes | 1e+02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| model res_generic_m2 | yes | yes | 1e+02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| model res_generic_m3 | yes | yes | 3e+02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| model res_generic_m4 | yes | yes | 3e+02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| model res_generic_m5 | yes | yes | 6e+02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| model res_generic_nd | yes | yes | 1e-01 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| model res_generic_nd__hv | yes | yes | 1e-01 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| model res_generic_nw | yes | yes | 8e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 0 | 3e-07 |
| model res_generic_pd | yes | yes | 7e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| model res_generic_pd__hv | yes | yes | 7e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| model res_generic_po | yes | yes | 3e-01 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| model res_generic_r1 | yes | yes | 3e+03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| short | yes | yes | 1e+03 | 0 | 0 | 0 | 0 | < 1e-9 | 3e-07 |
| model__parasitic__res_po | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |  | 0 |
| res_generic_nd | yes | yes | 1e-01 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 7e-09 | 3e-07 |
| res_generic_nd__hv | yes | yes | 1e-01 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 6e-09 | 3e-07 |
| res_generic_pd | yes | yes | 1e-01 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| res_generic_pd__hv | yes | yes | 2e-01 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-08 | 4e-07 |
| res_generic_po | yes | yes | 3e-01 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| res_high_po | yes | yes | 3e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| res_high_po_0p35 | yes | yes | 3e-03 | < 1e-9 | < 1e-9 | < 1e-9 | 6e-02 | < 1e-9 | 3e-07 |
| res_high_po_0p69 | yes | yes | 6e-03 | < 1e-9 | < 1e-9 | < 1e-9 | 7e-02 | < 1e-9 | 3e-07 |
| res_high_po_1p41 | yes | yes | 1e-02 | < 1e-9 | < 1e-9 | < 1e-9 | 4e-02 | < 1e-9 | 3e-07 |
| res_high_po_2p85 | yes | yes | 2e-02 | < 1e-9 | < 1e-9 | < 1e-9 | 1e-01 | < 1e-9 | 3e-07 |
| res_high_po_5p73 | yes | yes | 4e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| res_iso_pw | yes | yes | 4e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| res_xhigh_po | yes | yes | 1e-02 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| res_xhigh_po_0p35 | yes | yes | 7e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| res_xhigh_po_0p69 | yes | yes | 7e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| res_xhigh_po_1p41 | yes | yes | 7e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| res_xhigh_po_2p85 | yes | yes | 7e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| res_xhigh_po_5p73 | yes | yes | 7e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |
| res_xhigh_po__base | yes | yes | 7e-03 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | < 1e-9 | 3e-07 |

## Capacitors

| device | ngspice | Sumac | current | DC -40 C | DC 27 C | DC 125 C | AC |
| --- | --- | --- | --- | --- | --- | --- | --- |
| model mcl1d | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcl1f | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcl1p1 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm1d | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm1f | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm1l1 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm1p1 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm2d | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm2f | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm2l1 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm2m1 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm2p1 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm3d | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm3f | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm3l1 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm3m1 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm3m2 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm3p1 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm4d | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm4f | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm4l1 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm4m1 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm4m2 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm4m3 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm4p1 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm5d | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm5f | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm5l1 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm5m1 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm5m2 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm5m3 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm5m4 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcm5p1 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcp1f | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcrdld | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcrdlf | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcrdll1 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcrdlm1 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcrdlm2 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcrdlm3 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcrdlm4 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcrdlm5 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| model mcrdlp1 | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| cap_mim_m3_1 | yes | yes | 0e+00 | 0 | 0 | 0 | 4e-08 |
| cap_mim_m3_2 | yes | yes | 0e+00 | 0 | 0 | 0 | 4e-08 |
| cap_var_hvt | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| cap_var_lvt | yes | yes | 0e+00 | 0 | 0 | 0 | < 1e-9 |
| cap_vpp_02p7x06p1_m1m2m3m4_shieldl1_fingercap | yes | yes | 1e-14 | 0 | 0 | 0 | 3e-09 |
| cap_vpp_02p7x11p1_m1m2m3m4_shieldl1_fingercap | yes | yes | 1e-14 | 0 | 0 | 0 | < 1e-9 |
| cap_vpp_02p7x21p1_m1m2m3m4_shieldl1_fingercap | yes | yes | 4e-15 | 0 | 0 | 0 | < 1e-9 |
| cap_vpp_02p7x41p1_m1m2m3m4_shieldl1_fingercap | yes | yes | 2e-15 | 0 | 0 | 0 | < 1e-9 |
| cap_vpp_02p9x06p1_m1m2m3m4_shieldl1_fingercap2 | yes | yes | 1e-14 | 0 | 0 | 0 | < 1e-9 |
| cap_vpp_04p4x04p6_m1m2_noshield_o1nhv | yes | yes | 4e-15 | 0 | 0 | 0 | < 1e-9 |
| cap_vpp_04p4x04p6_m1m2_noshield_o1phv | yes | yes | 4e-15 | 0 | 0 | 0 | 1e-09 |
| cap_vpp_04p4x04p6_m1m2m3_shieldl1 | yes | yes | 1e-13 | 0 | 0 | 0 | 3e-08 |
| cap_vpp_04p4x04p6_m1m2m3_shieldl1m5_floatm4 | yes | yes | 1e-13 | 0 | 0 | 0 | 2e-08 |
| cap_vpp_05p9x05p9_m1m2m3m4_shieldl1_wafflecap | yes | yes | 2e-14 | 0 | 0 | 0 | 6e-09 |
| cap_vpp_06p8x06p1_l1m1m2m3_shieldpom4 | yes | yes | 9e-14 | 0 | 0 | 0 | 9e-08 |
| cap_vpp_06p8x06p1_m1m2m3_shieldl1m4 | yes | yes | 9e-14 | 0 | 0 | 0 | 1e-08 |
| cap_vpp_08p6x07p8_l1m1m2_noshield_o1 | yes | yes | 7e-15 | 0 | 0 | 0 | 3e-09 |
| cap_vpp_08p6x07p8_m1m2m3_shieldl1 | yes | yes | 3e-14 | 0 | 0 | 0 | 9e-08 |
| cap_vpp_08p6x07p8_m1m2m3_shieldl1m5_floatm4 | yes | yes | 2e-14 | 0 | 0 | 0 | 1e-07 |
| cap_vpp_11p3x11p3_m1m2m3m4_shieldl1_wafflecap | yes | yes | 1e-14 | 0 | 0 | 0 | 2e-09 |
| cap_vpp_11p3x11p8_l1m1m2m3m4_shieldm5_nhv | yes | yes | 5e-14 | 0 | 0 | 0 | 1e-07 |
| cap_vpp_11p5x11p7_l1m1m2m3_shieldm4 | yes | yes | 1e-13 | 0 | 0 | 0 | 5e-08 |
| cap_vpp_11p5x11p7_l1m1m2m3_shieldpom4 | yes | yes | 9e-14 | 0 | 0 | 0 | 5e-08 |
| cap_vpp_11p5x11p7_l1m1m2m3m4_shieldm5 | yes | yes | 4e-14 | 0 | 0 | 0 | 4e-08 |
| cap_vpp_11p5x11p7_l1m1m2m3m4_shieldpom5 | yes | yes | 3e-14 | 0 | 0 | 0 | 6e-08 |
| cap_vpp_11p5x11p7_l1m1m2m3m4_shieldpom5_x | yes | yes | 4e-14 | 0 | 0 | 0 | 6e-08 |
| cap_vpp_11p5x11p7_m1m2m3_shieldl1 | yes | yes | 1e-13 | 0 | 0 | 0 | 1e-08 |
| cap_vpp_11p5x11p7_m1m2m3_shieldl1m5_floatm4 | yes | yes | 7e-14 | 0 | 0 | 0 | 3e-08 |
| cap_vpp_11p5x11p7_m1m2m3m4_shieldl1m5 | yes | yes | 6e-14 | 0 | 0 | 0 | 7e-08 |
| cap_vpp_11p5x11p7_m1m2m3m4_shieldm5 | yes | yes | 4e-14 | 0 | 0 | 0 | 9e-08 |
| cap_vpp_11p5x11p7_m1m4_noshield | yes | yes | 4e-14 | 0 | 0 | 0 | 7e-08 |
| cap_vpp_44p7x23p1_pol1m1m2m3m4m5_noshield | yes | yes | 6e-14 | 0 | 0 | 0 | 2e-08 |
