# Running a netlist for many values

A `.step` card runs the whole netlist again for each value of something: a parameter, the temperature, a source, a
resistor, the width of a transistor, a number on a model card. Every step is a run of its own. It has the result, to the
last bit, that you get when you type the value into the netlist and run that. The steps run side by side on as many
cores as there are, and the result does not depend on how many.

[manual.md](manual.md) is the manual of everything else. This page has [an example](#one-example), [what can be
written](#what-can-be-written), [what comes out](#what-comes-out), [the same from Python, C and
Rust](#from-python-c-and-rust), and [what is different from ngspice and LTspice](#what-is-different).

## One example

[`examples/sweep.cir`](../examples/sweep.cir) is an RC low-pass for three resistors at two temperatures:

```text
.param rx=1k
v1 in 0 ac 1 pulse(0 1 0 1n 1n 1 2)
r1 in out {rx} tc1=2m
c1 out 0 1n

.step param rx list 1k 2k 5k
.temp 27 77

.ac dec 100 1k 10meg
.tran 25u
.meas ac corner when vdb(out)=-3.0103
.meas tran rise trig v(out) val=0.1 rise=1 targ v(out) val=0.9 rise=1
```

```sh
"$F" run examples/sweep.cir
"$F" run examples/sweep.cir --raw "$W/sweep.raw" --quiet
python3 examples/look.py "$W/sweep.raw" out 5u
"$F" run examples/sweep.cir --param rx=2k --temp 77
```

The first command runs all six and prints the results of each step below its values. At the end it puts what `.meas`
found into one table:

```text
measurements of all steps
  step    rx  temp        corner          rise
     1  1000    27  1.591550e+05  2.212721e-06
     2  2000    27  7.957748e+04  4.400282e-06
     3  5000    27  3.183099e+04  1.098636e-05
     4  1000    77  1.446863e+05  2.427185e-06
     5  2000    77  7.234315e+04  4.838665e-06
     6  5000    77  2.893727e+04  1.208732e-05
```

Pencil and paper say 1 / (2 pi R C) = 159,155 Hz for the first corner and 1.1 times less for the fourth, because the
resistor grows by 2 permille per kelvin. The third command shows where `v(out)` is after 5 us in each step. The last one
runs step 5 alone.

## What can be written

| Card | Values |
|---|---|
| `.step WHAT start stop step` | even steps, up or down. The stop value is run if the steps meet it. If they do not, a warning says where they end |
| `.step dec WHAT start stop n`, `.step oct WHAT start stop n` | `n` values for each decade or octave, upwards from a start above 0 |
| `.step WHAT list x1 x2 ...` | these values, in this order |
| `.temp t1 t2 ...` | these temperatures, as the outermost loop. A single one is the temperature of the only run, as in ngspice |

| WHAT | What changes |
|---|---|
| `param rload` | the `.param` of this name at the top of the netlist. If there is none, the card itself makes it a parameter |
| `temp` | the temperature of the circuit, in degrees Celsius |
| `r1`, `c1`, `l1`, `v1`, `i1` | the value of the device. For a source that is its DC value: the `ac` part and the waveform stay. Since `.tran` follows the waveform, a warning says that the new value does not count there. Write `pulse(0 {high} ...)` and sweep `param high` |
| `m1[w]`, `r1[tc1]`, `e1[gain]` | a parameter of a device. `@m1[w]` is the same |
| `x1.r1`, `x1.m2[w]` | the same inside a subcircuit. `r.x1.r1`, as ngspice writes it, is the same device |
| `rm(tc1)`, or with its type `npn 2n2222(vaf)` | a parameter of a model card, of all its bins if it has several |

Numbers may be expressions: `.step param rx list {0.9*rx} {rx} {1.1*rx}` takes the value that `rx` has in the netlist. A
value that depends on what another card sweeps is refused, because it would not be one number.

**Several cards** are loops within each other, as many as you like. **The first one changes fastest**, and the
temperatures of a `.temp` card slowest, wherever that card stands. The table above shows it. More than 100,000 steps are
refused: that is a slip of the decimal point, as a rule.

**What cannot be swept** is refused by name. The values in the call of a subcircuit are the case to know: write
`x1 a b amp w={w}` with a `.param w` of your own, and sweep that. The sizes for which a binned model is made (`lmin`,
`lmax`, `wmin`, `wmax`) cannot be swept either. A parameter that nothing uses gives a warning, since then all steps are
the same.

### A Monte Carlo series

`agauss`, `gauss`, `aunif` and `unif` draw from the seed, and a seed can be a parameter:

```sh
cat > "$W/spread.cir" <<'END'
corner frequency with 5 % resistors and 10 % capacitors
.param run=1
.option seed={run}
v1 in 0 ac 1
r1 in out {agauss(1k, 50, 3)}
c1 out 0 {agauss(1n, 100p, 3)}
.step param run 1 100 1
.ac dec 100 10k 1meg
.meas ac corner when vdb(out)=-3.0103
.end
END
"$F" run "$W/spread.cir" | tail -5
"$F" run "$W/spread.cir" --param run=42
```

Run 42 has the same resistor and the same capacitor on every day and every machine. So the sample that the table shows
to be the worst can be looked at alone, as the last line does with run 42.

### Sweeps within one analysis

`.dc` moves a source or the temperature within one circuit and gives one curve. That is not the same as `.step`, which
gives a run for each value. Besides `.dc v1 start stop step` it takes `.dc dec v1 start stop n`, `.dc oct ...` and
`.dc v1 list x1 x2 ...`, also for each of several loops: `.dc v1 0 5 0.1 v2 list 1 1.2 1.8`. A resistor or a parameter
cannot be swept by `.dc`; `.step r1 ...` and `.step param rx ...` do it.

`.tran 5m` and `.tran 0 5m` are LTspice's way to write a transient without a step. The simulator then takes steps of at
most a fiftieth of the run. `.tran 0 5m 0 10u` limits them to 10 us.

## What comes out

- **On standard output** each step has its heading, `step 2 of 6: rx=2000 temp=27`, and below it what a single run
  prints. `--json` prints all of it as one JSON object, `--quiet` prints nothing.
- **`--raw FILE`** gets one plot for each step and analysis, step after step. The title of each ends in the values,
  `... [step 2 of 6: rx=2000 temp=27]`, so ngspice's `load` and `setplot` show which is which. It is a sequence of plots
  as ngspice writes it, not LTspice's own form of a stepped file.
- **`--stats FILE`** has `steps`, with the values and the counts of each.

**One step alone.** `--param rx=2k`, `--temp 77` and `--alter 'r1=2k'` give a value from outside. It takes the place of
all values that a card has for the same thing, and a warning says so. What remains is swept. `--alter` takes everything
that the second table has but parameters and the temperature: `--alter 'm1[w]=3u' --alter 'rm(tc1)=0'`.

**A step that fails** does not stop the others. The message names it, `error: step 2 of 3 (rx=0): ...`, its row in the
table says `failed`, and the exit code is 1. Ctrl-C ends the steps that are running, says how many were not run, and
exits with 130. The raw file then has what was computed until there.

**Cores.** As many steps run at a time as the machine has cores, or as `--threads N` or `.option threads=N` say, and
each of them on one. The raw file and the table are written in the order of the steps, whatever the order in which they
finish. Steps that are done and wait for an earlier one may hold 1 GB of rows. Beyond that no new one is begun until the
earlier one is done.

**What it costs.** The netlist, a foundry kit included, is read once. For each step the circuit is worked out from it
anew, which is why a step cannot differ from its own run. On an Apple M3 Max, on one thread, 1,000 operating points of a
voltage divider take about 0.02 s, and 1,000 transients of a one-transistor amplifier 1.1 s, of which 95 % is the
analysis itself. On 16 threads the latter take 0.13 s. 100 transients of an inverter on the SkyWater kit take 0.24 s on
one thread, and as 100 commands about ten times as long, because each of them reads the kit.

## From Python, C and Rust

`simulate()` does what the netlist asks for and gives the steps. `run()` does a single run and refuses a netlist that
wants several.

```python
import sumac

circuit = sumac.load("examples/sweep.cir")
outcome = circuit.simulate(raw="sweep.raw")     # the file is optional
for step in outcome:
    print(step.values["rx"], step.values["temp"], step.measures["corner"].value, step.result["tran"]["out"][-1])
print(outcome.measure("rise"))                  # one number for each step

circuit.alter("c1", 2e-9)                       # as --alter; param() and temp() are the other two
print(circuit.simulate().measure("corner"))
```

If a step fails, `simulate()` raises its error when all are done. All steps, the good ones too, are in the exception's
`outcome`, and a step's own message in `step.error`.

In C the call is `sumac_circuit_simulate`, which gives a `sumac_outcome`; `sumac_circuit_alter` replaces a value.
`sumac.h` has the functions under "Everything a netlist asks for". In Rust it is `Design::simulate`, or
`Design::simulate_each`, which hands over each step and forgets it, for series that do not fit into memory.

## What is different

**From ngspice.** ngspice 47 has no `.step`. It refuses the card, and a `.temp` with several values it answers with
"Could not set temperature" and one run at 27 C. Its way is a loop in a [`.control` block](control.md). Here both cards do what
LTspice does with them.

**From LTspice.**

- LTspice's help allows three loops. Here there is no limit.
- The stop value is run only if the steps meet it. Where `0.1u` steps lead to `0.3u`, the last value is 0.3u and not the
  number next to it that the machine gets by adding.
- LTspice sweeps parameters, sources, the temperature and models. Resistors, capacitors and inductors by their name, the
  parameters of devices (`m1[w]`) and what is inside a subcircuit (`x1.r1`) are additions.
- Random numbers are the same in every step as long as the seed is. LTspice draws new ones for each step, so its Monte
  Carlo deck with `.step param run 1 100 1` needs [`.option seed={run}`](#a-monte-carlo-series) here. A warning says so.
- `startup`, `steady`, `nodiscard` and `step` on a `.tran` card are refused.
- The raw file is ngspice's, as said above.

**From Xyce.** `.step R1:R ...` is `.step r1 ...` or `.step r1[r] ...` here, and the message says so. `.step data=...`
is refused: write the values behind `list`.
