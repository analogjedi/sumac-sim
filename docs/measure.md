# Measurements, tables and spectra

A netlist can ask for more than waveforms: for numbers with `.meas`, for tables with `.print`, for harmonics with
`.four`. This page says what can be written, what exactly is worked out, and where other simulators do something else.
An example to start with is in the [manual](manual.md#measurements-tables-and-spectra).

## `.meas`

```text
.meas ANALYSIS NAME FORM
```

`.measure` is the same card. ANALYSIS is `tran`, `ac`, `dc` or `noise`. If it is left out, as LTspice allows, the card
holds for every one of these that the deck runs. Two analyses of one kind give every result twice, and the heading says
which one it is from. NAME is the name of the result. FORM is one of these:

| Form | The result |
|---|---|
| `trig EVENT targ EVENT` | the way from the first event to the second: a delay, a rise time, a period. Negative if they come in the other order |
| `when SIGNAL=X` | the place at which it happens |
| `find SIGNAL at=X`, `find SIGNAL when SIGNAL2=X` | the value of a signal at that place |
| `deriv SIGNAL at=X`, `deriv SIGNAL when SIGNAL2=X` | its slope there |
| `min SIGNAL`, `max SIGNAL`, `pp SIGNAL` | the lowest value, the highest, the difference of the two |
| `min_at SIGNAL`, `max_at SIGNAL` | the first place at which that value is reached |
| `avg SIGNAL`, `rms SIGNAL`, `integ SIGNAL` | average, root mean square, area |
| `param='EXPRESSION'` | a number worked out of parameters and other results |

An EVENT is `SIGNAL val=X`, or `SIGNAL=X` as LTspice writes it: the signal crosses a level. For `trig` and `targ` it may
also be a named place, `at=X`. Which of several crossings is meant is said by one of `rise=N`, `fall=N` and `cross=N`,
which counts both directions. N counts from 1, or is `last`. Without any of them it is the first crossing. X may be a
signal: `when v(a)=v(b)`.

Where to look is said by

- `td=X`: nothing before this time counts. Each side of `trig` and `targ` has its own.
- `from=X` and `to=X`: with every form but `trig ... targ`, `find ... at` and `param`.
- `trig EVENT targ EVENT` behind `min` to `integ`, as in LTspice: `avg v(out) trig v(clk)=0.5 rise=3 targ v(clk)=0.5
  rise=4` is the average over one period.

A value is a number (`1.5u`), or an expression in quotes or braces of numbers, parameters and other results:
`val='0.9*vdd'`.

**Names.** A result may be used by other cards, above it or below. Where one name is both a parameter and a result,
`param=` means the result and every other place the parameter, as in ngspice. Results that need each other in a circle
fail.

**Nothing to measure.** A measurement that finds nothing has no number. It fails with a sentence that says why, and so
does every one that uses it. This is a result and not an error: the exit code stays 0. A program that reads the results
finds `null` in the JSON and `None` in Python, and never a 0 that looks like a result.

### What exactly is worked out

A signal is worked out at the rows of the analysis, which are the points that the simulator computed, and between two
rows it is a straight line. On these lines everything is exact. A window is cut where it says and not at the next row,
an average is an average over time and not over rows, and a square is integrated as a square. Reaching a level counts as
crossing it, so a peak that just touches is found. A signal that starts on the level does not cross it by leaving.

So the lines are the limit, and you can move it:

- In a `.tran` give a shorter longest step, the fourth number of the card. The filter of the manual's example overshoots
  by 60.468 %. We get 60.35 % with `.tran 1u 200u`, 60.464 % with `.tran 0.1u 200u` and 60.468 % with
  `.tran 0.1u 200u 0 0.01u`.
- In an `.ac` take more points. The lines are straight in frequency. For the same filter 10 points per decade give a
  bandwidth that is 0.7 % too wide and a peak that is 0.9 % too low. With 100 points both are right to 0.02 %.

A `.tran` has [rows at which nothing was solved](manual.md#rows-of-a-transient-analysis). They are there so that the
lines hold the charge that has flowed. So `.meas ... integ`, `avg` and `rms`, `.four` and the function `integ()` take all
rows. Everything that asks what a signal was takes the solved ones only: the other measurements, `.print`, and functions
such as `vecmax()`, `mean()` and `deriv()`. `--points-only` changes the raw file and no measurement.

`integ i(vdd)` is as good as these rows are. In a diode doubler on a 1 MHz clock the charge of the whole run came out
0.35 % too high at the default tolerance, and the mean current over 40 later periods 2.4 %. With `reltol=1e-4` the two
were 0.05 % and 0.26 %. Where that is not enough, let the simulator add up the charge, with [a meter in the
netlist](manual.md#measure-charge-in-the-netlist), and read the meter with `find`.

### In the four analyses

- **`tran`**: places are times.
- **`dc`**: places are values of the swept source. A sweep may run downward: "rise" then means rising along the run, and
  the ends of a window may be written in either order. A second source on the card makes several curves. `min`, `max` and
  `pp` look at all of them, and events are counted on from one curve to the next. An area under several curves is
  refused.
- **`ac`**: places are frequencies in Hz. `v(out)` is a complex number there, and its real part is measured, with a
  warning. You nearly always want `vm(out)`, the magnitude, `vdb(out)`, the magnitude in decibels, or `vp(out)`, the
  phase in radians. A phase jumps from -pi to pi. Between two rows it is followed across that jump, so where a loop is
  at the edge `vp(out)` may read -3.15. `cph(v(out))` is the phase that never jumps, and the better choice for a phase
  margin: `find par('180+180/pi*cph(v(out))') when vdb(out)=0`.
- **`noise`**: the signals are `onoise_spectrum` and `inoise_spectrum`, or `v(onoise)` and `v(inoise)`, in volts per
  root hertz. Noise adds up in squares: `integ` is the noise in volts between two frequencies, and `avg` and `rms` are
  the density that white noise of the same size would have. The totals of the analysis, `onoise_total` and
  `inoise_total`, can be used in `param=`. The analysis draws another curve between its points than a straight line, so
  its total and `integ` differ when the points are few: 2.5 % for a filter with a resonance at 10 points per decade,
  0.03 % at 100. If the two differ, take more points.

## Expressions

Wherever a card names a signal it may name an expression. So may `.print`, `.four` and `.save`.

| | |
|---|---|
| Signals | `v(a)`, `v(a,b)`, `i(v1)`, `@m1[gm]`, `time`, `frequency`, and `a` for `v(a)` |
| Of a complex signal | `vm` magnitude, `vdb` in decibels, `vp` phase, `vr` and `vi` real and imaginary part, `vg` group delay, all of one node or two; `im`, `idb`, `ip`, `ir`, `ii` of a current |
| Operators | `+ - * / ^ %`, `< > <= >= = <>`, `and or not`, `x ? a : b` |
| Functions of each value | `abs mag real imag ph cph db exp ln log log10 sqrt sqr sin cos tan asin acos atan sinh cosh tanh asinh acosh atanh floor ceil nint int sgn u uramp pos`, `min max atan2 pow pwr limit if` |
| Functions of the whole signal | `integ deriv avg` along the scale, `mean stddev vecmin vecmax norm unwrap group_delay` |
| Constants | `pi e c kelvin echarge boltz planck` |
| Your own | what `.func` defines |

- **Blanks.** Without quotes an expression ends at a blank: `max v(a)-v(b)`. With them write
  `par('v(a) - v(b)')`, `'v(a) - v(b)'` or `{v(a) - v(b)}`.
- **Two languages.** Outside quotes the signs are those of ngspice's `let`. Inside quotes, braces and `par()` it is the
  language of `.param`: `**`, `==`, `!=`, `&&`, `||` and `~` (which is `!`) are read as well, and a bare name means a
  parameter before it means a node. `%` is the remainder there; outside quotes it takes the whole parts of both sides
  first, so that `5.7%2` is 1.
- **Choosing.** `x ? a : b` and `if(x,a,b)` choose for each row: `avg par('v(out)>0.9 ? 1 : 0')` is the part of the
  time that `v(out)` is above 0.9 V.
- `pwr(x,y)` of a signal is |x|^y with the sign of x, as in a B source. Of parameters alone it is |x|^y, as in `.param`.
- `log` is the natural logarithm, as in ngspice, and so is `ln`. Angles are in radians.
- `mean` is the sum of the values divided by their number. The rows of a `.tran` do not lie at even distances, so this
  is no average over time. `.meas ... avg` is.
- An expression is worked out at the rows and drawn with straight lines between them. The product of two lines is a
  curve, so a power is a little less exact than its factors.

What a card needs is recorded without a `.save`. The current of a part that is not a source, `i(r1)`, is that of a
source of 0 V which is put in series with its first node, and a warning says so.

## `.print`, `.plot`, `.save`

`.print tran v(a) 'v(a)*i(v1)'` prints a table, after `op`, `dc`, `ac`, `tran`, `noise`, `tf`, `sens` or `pz`. In a `.tran` the
rows lie on the first number of that card, taken from the straight lines between the computed ones; `.tran 5m` and
`.tran 0 5m` have no such number, and there and in all other analyses the table has the computed rows. A complex item
takes two columns. `.print pz all` prints all poles and zeros.

`.plot` draws nothing. Its signals are recorded, and a warning says how to get them.

`.save` with an expression records the signals in it.

## `.four`

`.four 1k v(out) i(v1)` prints the mean, nine harmonics and the total harmonic distortion of each signal over the last
period of every `.tran`, here the last millisecond. The magnitude is the amplitude. The phase is that of a sine, in
degrees. The coefficients are the exact integrals of the straight lines through all computed rows. Take care that the
signal has settled by then, and that the longest step is a small part of the shortest period you ask about.

## From a program

```sh
"$F" run "$W/step.cir" --json | python3 -c 'import json, sys; print(json.load(sys.stdin)["steps"][0]["measures"][0]["value"])'
```

`--json` prints one object with everything but the waveforms: warnings, operating points, measurements, tables and
harmonics of each step of the deck. In Python the same is

```sh
cat > "$W/measure.py" <<'END'
import sys

import sumac

outcome = sumac.load(sys.argv[1]).simulate()
step = outcome[0]
print("overshoot %.2f %%" % float(step.measures["overshoot"]))
for name, m in step.measures.items():
    print(name, m.value, m.why or "")
print(outcome.measure("trise"))      # one value for each step of the deck
END
PYTHONPATH=python CARGO_TARGET_DIR="$T" python3 -B "$W/measure.py" "$W/step.cir"
```

A `Measure` has `value`, `at`, `start`, `stop`, `trig`, `targ` and `why`, a `Table` has `columns`, `units` and
`column(name)`. `outcome.json()` and `outcome.text()` are what the command prints. In C it is
`sumac_circuit_simulate`, and then the functions under "Measurements and tables" in
[`sumac.h`](../crates/sumac-capi/include/sumac.h). Only `simulate` works out these cards. `run`, which gives one
result for one circuit, leaves them out and says so.

## What is different elsewhere

Compared with ngspice 47, on the same circuits:

| What | ngspice 47 | Here |
|---|---|---|
| a window `from=... to=...` | begins and ends at a row, so `avg`, `rms`, `min` and `max` are off by up to one step at each end | is cut where it says |
| a window outside the data, or with nothing in it | 0.0, without a word | the measurement fails and says why |
| a signal that starts on the level | leaving it downward counts as a crossing, leaving it upward does not | neither counts |
| a pulse that rests on the level, `when v(clk)=0` | not found | reaching the level is a fall, leaving it later a rise |
| `min_at` and `max_at` of a value that is reached more than once | the last row that has it | the first place |
| `find vp(out)` where the phase jumps from -pi to pi between two rows | a number between the two, near 0 | goes on beyond -pi |
| `avg` in a `.dc` | the area divided by a width that is one step short | divided by the whole width |
| `deriv`, and `.meas noise` | refused | measured |
| a signal in `param=` | refused | taken at the last row, as in LTspice, with a warning |
| `find` of a complex signal | its real part, without a word | the same, with a warning |
| `.four` | puts the signal on 200 points first | integrates the lines through all rows |

Compared with LTspice:

- In an `.ac` LTspice compares the magnitude, `when v(out)=0.707`. Here, as in ngspice, that is the real part. The
  warning says so. Write `vm(out)`.
- `avg`, `rms` and `integ` of noise mean what LTspice's manual says of them.
- Currents of transistors are `i(q1)`, the one into the first node, and not `Ic(Q1)`.
- `.four 1k 20 v(out)`, with a number of harmonics, gives nine all the same, and says that it leaves the number out.

Xyce's own forms (`err1`, `duty`, `on_time`, `freq`, `four`) and its analyses `tran_cont`, `ac_cont` and `dc_cont` are
not built. Such a measurement fails and says so.
