# The SkyWater 130 kit in Sumac and in ngspice 47

Written by `kit.py`, which has the details of the circuits; change `kit.head.md`
or the program, not `kit.md`. Every device is built in several sizes and
variants, transistors in the centres of the size bins of their model cards. All its terminals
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
calls the subcircuit let it drop the other cards beforehand. Half a nanometre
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

