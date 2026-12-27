# The MOSFET levels of SPICE in Sumac and in ngspice 47

Written by `kit.py --kit classic`; `classic.py` has the details of the circuits and `classic.lib` the
cards. Change `classic.head.md` or the programs, not `classic.md`.

There is no foundry behind these models, so the cards are our own: round numbers, one card of each type
for each part of the model. `plain` has the square law alone, `bare` gives nothing at all, `other`, `same`
and `metal` have everything computed from the process with the three kinds of gate, `tnom` does so at 50 C,
`series` and `sheet` have resistances at drain and source, `junctions` and `areas` have junctions, `gate` has
the oxide and the overlaps, and `noise0` to `noise3` have the four formulas of flicker noise. Each is built
as 10 um / 1 um, 2 um / 10 um and 100 um / 0.5 um, and once with `m=3`. All terminals hang on voltage
sources, whose currents are compared at -40, 27 and 125 C.

The cards of level 2 begin with `n2` and `p2`. `long` has what level 1 has without `lambda`, `lambda` that, and `size` what
diffuses under the gate. One card each has the junctions of a short channel, a narrow channel, the gate that slows the carriers
down (`field`: `ucrit` and `uexp`), `vmax` without and with a channel that becomes shorter (`fast`, `fastshort`), that alone, so
far that the layers of drain and source meet (`through`), and weak inversion. `all` has everything. The cards with `vmax`
have 2 um / 3 um in place of 2 um / 10 um, for the reason below.

The cards of level 3 begin with `n3` and `p3`. `long` has what level 1 has, and `size` what diffuses under the gate and what
masks add. One card each has the junctions of a short channel, a narrow channel, the feedback of the drain (`eta`), `theta`,
`vmax` without and with `kappa` (`fast`, `fastshort`), `kappa` alone, `kappa` so large that the layers of drain and source
meet (`through`), and weak inversion. `all` has everything.

The power transistors begin with `nv` and `pv`. They have no size and three terminals, and each is built once as it
is, once 20 K warmer and once with `m=3`. `bare` has ngspice's own values, `channel` the weak inversion, `theta` and
`mtriode`, `lambda` that alone, `ohmic` and `warm` resistances at every terminal and the laws of temperature, `quasi` the
quasi-saturation, `gate` the capacitances, `diode` the body diode, `break` its breakdown at 60 V, `noise` flicker noise, and
`100v` and `600v` all of it.

* **DC** is an operating point and sweeps through cutoff, saturation and the linear region, with the body
  down and up to 0.7 V in forward bias, and with source and drain exchanged. Power transistors go to 20 V, 80 V or
  400 V and, where the card has a breakdown, from 2 V below to 0.75 V above it; and to 1 V in reverse. The limit is 1e-6, with the
  allowance for rounding that `kit.md` explains.
* **AC** compares the AC currents from 100 kHz to 10 MHz, limit 1e-6. They show Meyer's capacitances.
* **slopes** holds the AC analysis of Sumac, at a frequency of 1e-4 Hz, against the differences of the DC
  currents of ngspice when all terminals move by 0.1 mV, limit 4e-5.
* **noise** is the noise of the drain's current from 1 Hz to 1 GHz, limit 1e-6.
* **thermal** needs no ngspice: without current, the power of the noise is 4kT times the real part of the
  admittance. The limit is 1e-6.
* **charge** is what has gone through each terminal in the course of a transient, a sine of 1 GHz on drain,
  gate and body at once, or of 1 MHz on a power transistor, relative to the most that went through it, limit 2e-4.

`kit.py --kit classic --points tests/kit/classic.points` writes forty operating points of every card as
ngspice gives them. The workspace tests compare those (`classic_points`), and need no ngspice for it.
The last digits that ngspice writes move with what else is in its deck, and the file was made level by level. Written anew as a
whole, 40 of its 5,482 lines differ from it, all within the limits of the comparison.

## What differs, and is not compared

* **A junction between 60 mV and 0.47 V in reverse.** From 3 kT/q in reverse on ngspice takes the current for
  its last value, Sumac the exponential. The two differ by 0.0498 of the saturation current at first, 5e-16 A
  with SPICE's `is` at 27 C. The voltages of this comparison leave that range out.
* **`gmin` with a multiplier.** Three transistors in parallel have three times `gmin`, and `m=3` in Sumac means
  just that. ngspice adds it once. Here `gmin` is 1e-18 S.
* **AC with the body in forward bias.** ngspice's transconductance of the body is not the slope of its own
  current there: with 0.3 V its AC currents are 4 % to 28 % off. The column *slopes* has that bias.
* **The noise of a switch.** With `nlev` 0 to 2 ngspice gives the channel a noise by its transconductance
  alone, so a closed switch is silent. Sumac's channel has the noise of a conductance at 0 V, and the column
  *thermal* shows that. With `nlev=3` ngspice's formula says the same as Sumac's, and is compared.

Of level 2, with `vmax`:

* **The saturation voltage of a long channel, or with the body in forward bias.** It is a root of an equation of the fourth degree,
  and ngspice's formulas for it take the arc tangent for an angle that is beyond its range in some cases. ngspice sees that the
  number is no root, and goes on with the saturation voltage of slow carriers: up to 2 % too much for channels of 5 um and more
  with the body at the source, or 5e-4 of the current. With the body in forward bias that comes sooner, and then it
  jumps to another root: `n2_fast` with 100 um / 0.5 um at 125 C, 3 V at the gate and 4 V at the drain carries 5.7 mA with the
  body at 0.65 V, and 17.1 mA at 0.66 V.
  Sumac solves the equation by Newton's method. The cards with `vmax` are compared with the body up to 0.6 V in forward bias,
  and up to 0.2 V where the channel is 3 um long.
* **Below the threshold without `nfs`.** The same formula gives a saturation voltage below 0 V there, and ngspice's transistor of
  10 um / 1 um conducts 16 uA at 0.4 V, below its threshold of 0.8 V. Sumac's carries nothing. The cards have an `nfs` so small
  that nothing else is seen of it, and with it ngspice is right.
* **AC as a switch.** ngspice's slopes are 6 % to 9 % off there, and those of `all` at every bias. The column *slopes* has them all.

And without `vmax`:

* **`lambda` without `nsub`, in a channel that becomes shorter than 0.25 um.** ngspice's becomes endlessly long at that point, and its
  current jumps to nothing. Sumac's goes on without a jump. None of the cards comes there.
* **Noise** of the output conductance, which ngspice leaves out: the cards that have one are not compared.

Of level 3:

* **AC in saturation.** ngspice's slopes of the channel's current are not those of the current itself where the channel becomes
  shorter with the drain's voltage or its carriers are fast: up to 10 % off, and up to 30 % where the layers of drain and source
  meet. Cut off and as a switch the two agree, and are compared. The column *slopes* has every bias, and there Sumac
  agrees with the differences of ngspice's own DC currents. With `delta` the body in forward bias is off by up to 0.8 %.
* **Noise.** For the same cards ngspice's transconductance is off, and it leaves out the noise of the output conductance. The
  cards without either are compared.
* **Junctions in reverse at 125 C.** ngspice's level 3 has `1 + (3 vt / (e v))^3` in place of 1 there: 4e-4 of the leakage at 0.5 V. The
  cards that leak, `bare` and `areas`, are compared at -40 and 27 C.
* **`m=3` next to the threshold with `vmax`.** The field at the end of the channel is computed from a conductance of at least 1e-12 S.
  Sumac takes that for each transistor, so that `m=3` is three of them in parallel. ngspice takes it for all: at 4.5 nA its
  `m=3` is 0.13 % less than its three transistors.

Of the power transistors:

* **`lambda` in reverse.** Where the channel conducts from source to drain, ngspice's current grows with
  `1 + lambda vds` and a negative `vds`, so it is less than the same transistor carries the other way: 5 % with
  `lambda=0.05` at 0.5 V. Sumac takes the size of `vds`. The cards `lambda` stay out of that corner, all others have none.
* **AC next to the threshold with `theta`, and with quasi-saturation.** ngspice's transconductance counts `theta` below the
  threshold too, where its current does not, and its AC leaves out that the resistance of the drain depends on the
  voltage: up to 1 % and 3 % off. The column *slopes* has both.
* **AC of a leaking body diode at 145 C.** ngspice's slope of the current in reverse has the first power of a number whose
  third is right.
* **Breakdown with `m=3`.** Three transistors in parallel carry three times `ibv` at `bv`. ngspice's `m=3` carries `ibv`.
* **Noise.** ngspice's channel has the noise of its transconductance alone, as with level 1, takes the temperature
  of the circuit for that of the device, counts `|id|^af` of three copies as if they were one, and has no noise of `rg`, `rb`
  and the body diode. Compared are transistors without `rg` and `rb`, as they are and with `m=3`, saturated and about to
  turn on. The column *thermal* has the rest.

## Wider limits, by name

* **noise, `plain`, 0.03 and 0.06.** These cards have `lambda`. Sumac counts the noise of the output conductance,
  and ngspice does not. That is the part `gds/gm` of the power.
* **noise, `bare`, `junctions` and `areas` of levels 1 and 2, 5e-6 to 5e-5.** ngspice has no shot noise of the junctions, which leak at 125 C.
* **thermal, `n1_noise3`: not asked.** Its `gdsnoi=1.5` asks for more noise than a conductance has.
* **charge, `p1_sheet`, 3e-3.** Next to nothing goes through the body of this transistor. With shorter steps
  or tighter tolerances ngspice's result moves by as much as the two differ, and Sumac's stays.
* **noise, `nv_lambda` and `pv_lambda`, 0.02**, for the output conductance, and **5e-4 for the other power transistors** that
  leave the body diode at ngspice's values: its shot noise at 125 C, with the transistor about to turn on.
* **DC of the power transistors.** 1e-10 V in 5 milliohm are 20 nA, and without resistances ngspice's currents are good
  to its `abstol`, 1e-11 A.
* **DC, `all` of level 3, 5e-12 A.** Where a sweep of ngspice begins anew, it jumps from an open channel to a closed one, and
  what weak inversion leaves is some picoamperes off. Its operating point at the same voltages agrees with Sumac's.
* **DC of level 2, `all` and `series`, 1e-11 A, and `tnom`, 2e-13 A,** for the same reason: the operating points agree.
* **DC, `series` and `sheet`.** The nodes behind the resistances are good to 1e-10 V in ngspice, which is
  2.5 pA in 40 ohm.
