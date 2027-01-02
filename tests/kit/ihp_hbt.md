# The bipolar transistors of IHP's SG13G2 kit in Sumac and in ngspice 47

Written by `kit.py --kit ihp_hbt`; `ihp_hbt.py` has the details of the circuits. Change
`ihp_hbt.head.md` or the programs, not `ihp_hbt.md`.

The VBIC cards of the three bipolar transistors of IHP's open SG13G2 kit are read and agree
with ngspice 47 as the table says. With the full kit, `ihp.md` adds `pnpMPA`, all ten diodes,
the taps and the MIM capacitors across three corners; the kit's MOSFETs and polysilicon
resistors need models that Sumac does not have yet.

The cards are those of `cornerHBT.lib`, section `hbt_typ`: `npn13G2`, `npn13G2l` and
`npn13G2v`, and with the ending `_5t` the same with a fifth terminal, whose voltage is the rise
of the temperature in kelvins. Of the kit, which is not part of this repository, three files are
needed: that one, `sg13g2_hbt_mod.lib` and `sg13g2_hbt_stat.lib`. `SUMAC_IHP_HBT` names their
folder. Every transistor is built with `Nx=1` and `Nx=4`, those with a length also longer, and at
three temperatures.

* **DC, AC, slopes and charge** are what they are in `vbic.md`, with the limits 1e-5, 1e-6, 4e-5
  and 1e-4. The current of the fifth terminal is a power, and it decides the first limit:
  ngspice 47 computes the heat of the parasitic transistor at the wrong end of the
  resistance `rs`. All other currents are within 1e-6.
* **The names without an ending** are transistors with `selft=0`, which have the temperature of
  the circuit, some of them 20 K more.
* **warm** are transistors with `selft=1`, which the kit takes for granted: they heat
  themselves. ngspice is right about them only at 27 C, the temperature of the cards, because it
  applies the laws of the temperature twice; and there only at DC and in a transient, because its
  AC analysis has the heat with the wrong sign. The column *slopes* has the small signals.
* **heat** needs no ngspice. A transistor that heats itself has the currents of one that
  does not and is as warm. This is asked at three bias points and all three temperatures, relative to
  the largest current of the transistor. The limit is 1e-6.

The noise is not compared: all these cards have a resistance of the emitter, and with one
ngspice puts the noise of `rbp` at a wrong node. In the transient the base never stands above the
collector, because ngspice has the charge `qco` wrong there.

15 devices, 33 checks: 33 pass, 0 fail, 0 without reference.

## Bipolars

| device | ngspice | Sumac | current | DC -40 C | DC 27 C | DC 125 C | AC | slopes | charge | heat |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| npn13G2 | yes | yes | 1e-02 | < 1e-9 | < 1e-9 | < 1e-9 | 5e-08 | 2e-06 | 6e-07 |  |
| npn13G2, warm | yes | yes | 7e-03 |  | 1e-08 |  |  | 7e-07 | 5e-07 |  |
| npn13G2_5t | yes | yes | 1e-02 | < 1e-9 | < 1e-9 | < 1e-9 | 5e-08 | 2e-06 | 6e-07 |  |
| npn13G2_5t, heat | yes | yes |  |  |  |  |  |  |  | < 1e-9 |
| npn13G2_5t, warm | yes | yes | 9e-03 |  | 2e-06 |  |  | 5e-07 | 6e-07 |  |
| npn13G2l | yes | yes | 3e-02 | 3e-09 | 2e-09 | 1e-09 | 7e-09 | 2e-06 | 6e-07 |  |
| npn13G2l, warm | yes | yes | 2e-02 |  | 8e-09 |  |  | 8e-07 | 5e-07 |  |
| npn13G2l_5t | yes | yes | 3e-02 | 3e-09 | 3e-09 | 1e-09 | 8e-09 | 2e-06 | 6e-07 |  |
| npn13G2l_5t, heat | yes | yes |  |  |  |  |  |  |  | < 1e-9 |
| npn13G2l_5t, warm | yes | yes | 2e-02 |  | 6e-07 |  |  | 6e-07 | 5e-07 |  |
| npn13G2v | yes | yes | 2e-02 | 3e-09 | 3e-09 | < 1e-9 | 1e-08 | 2e-06 | 6e-06 |  |
| npn13G2v, warm | yes | yes | 1e-02 |  | 2e-07 |  |  | 6e-07 | 1e-05 |  |
| npn13G2v_5t | yes | yes | 2e-02 | 2e-09 | 2e-09 | 1e-09 | 1e-08 | 2e-06 | 6e-06 |  |
| npn13G2v_5t, heat | yes | yes |  |  |  |  |  |  |  | < 1e-9 |
| npn13G2v_5t, warm | yes | yes | 2e-02 |  | 3e-07 |  |  | 5e-07 | 4e-06 |  |
