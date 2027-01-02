# Sumac architecture

Sumac is a circuit simulator kernel for analog, mixed-signal and switching power
design. It is a library first: a stable C interface, a Python package and a thin
command line sit on top. There is no graphical interface in this repository.

Priorities, in order: correct, robust, fast. A result that is silently wrong is the
worst outcome, so anything not supported is an error that names the culprit. (Unknown
`.options` and cards such as `.disto`, which ask for more, are skipped with a warning.)

## From netlist to waveforms

```
 text ──► Deck ──► Circuit ──► System ──► Simulator ──► waveforms
        read once   flat,      equations   solves them
                    SI units
```

| Crate | Role |
|---|---|
| `sumac-num` | SIMD lanes, automatic derivatives, complex numbers, own `exp` and `ln`, eigenvalues of dense matrices |
| `sumac-sparse` | Sparse LU factorization, real and complex |
| `sumac-expr` | Expressions with exact partial derivatives |
| `sumac-circuit` | `Circuit`: flat, evaluated, in SI units. The meeting point of all front ends |
| `sumac-netlist` | SPICE text and process design kits to `Circuit` |
| `sumac-device` | The device interface, `Circuit` to `System`, and checks every model must pass |
| `sumac-models` | Built-in elements and semiconductor models, among the MOSFETs SPICE's levels 1 to 3 (`mos1.rs`, `mos2.rs` and `mos3.rs`, in the transistor of `mosfet.rs`, with `meyer.rs` and `mos_parts.rs`), the power MOSFET (`vdmos.rs`) and, under its own notice, BSIM3 v3.2 |
| `sumac-bsim4` | The BSIM4 v4.5 and v4.6 MOSFET models, under its own notice |
| `sumac-psp103` | The PSP 103.8 MOSFET model with the junctions of JUNCAP 200, under its own notice |
| `sumac-engine` | Operating point, DC sweep, AC, noise, transient, transfer functions, sensitivities, poles and zeros |
| `sumac-post` | What is made of results: expressions, measurements, tables, spectra. It knows nothing of circuits |
| `sumac-script` | The language of the `.control` block. It knows nothing of circuits either |
| `sumac-cosim` | Keeps external digital simulators in step with the engine |
| `sumac` | Convenience layer: run a deck, collect results, write files |
| `sumac-capi`, `python/` | C and Python interfaces |
| `sumac-cli` | The `sumac` command |

`tests/referee` compares Sumac with ngspice and Xyce on real circuits. It is the
judge of both accuracy and speed.

`tests/kit` compares every device of the SkyWater 130 kit with ngspice; its
`kit.md` has the results. It does the same with GF180MCU (`gf180.md`), with the devices of SG13G2
that work (`ihp.md`; for its PSP 103 MOSFETs ngspice needs a compiled model) and, on cards of our
own, with the MOSFET levels of SPICE and the VDMOS (`classic.lib`, `classic.md`) and with VBIC (`vbic.md`).

## A netlist that asks for many runs

`Deck::steps` turns the `.step` cards, and a `.temp` card with several values, into loops
over plain numbers, the first card innermost. `Design::simulate` runs one step for each
combination (`crates/sumac/src/sweep.rs`).

A step is not a circuit in which something was changed. It is the netlist worked out anew,
with the number in the place of the text that the card had (`crates/sumac-netlist/src/alter.rs`).
`--param`, `--temp` and `--alter` do the same for a single run, through the same code, so a
step and its own run cannot differ, not even in the last bit. The text itself is read once.
Working out a circuit costs little beside that and beside running it: for an inverter on the
SkyWater kit 0.4 ms, where the files take 17 ms to read and a transient of one period 1.7 ms.

Steps know nothing of each other. A few threads take the next one each, and every step runs
on one thread, because sharing out whole steps is always better than sharing out devices.
The caller's thread hands them on in their order, to the raw file, to the report and to the
caller, whichever ends first. A step that has to wait keeps its rows in memory. When 1 GB
waits, no further step begins, and since steps begin in their order, the one that all others
wait for is always among those that run.

What was noticed in several steps is told once. A step that fails is reported under its
values, and the others go on. If not even one step can begin, that is an error of the
netlist, told once and not once for each step.

## Equations

Everything solves `F(x, t) + d/dt Q(x) = 0`, one equation per unknown. Unknowns are
node voltages, internal device voltages, and the currents of voltage sources and
inductors. Unknown 0 is ground: always zero, its equation ignored.

`F` collects currents leaving each node, `Q` the charges. Devices return both, with
separate derivatives `dF/dx` and `dQ/dx`, and know nothing about time steps or
analyses. This one split gives DC (drop `Q`), transient (difference `Q`), AC
(`dF/dx + jw dQ/dx`) and later periodic steady state, all from the same model code.

## Devices

* Linear elements hand over constant matrix entries once and are never evaluated.
* Independent sources add terms that depend on time only.
* All others are evaluated in batches of equal model, several instances per SIMD
  instruction. `DeviceBatch::eval` is a pure function of its arguments: no hidden
  state, no caches.

Model equations are written once, generic over the number type. With `f64` they are
scalar code, with `F64s<4>`, which the engine uses, four transistors at a time, with
`Dual` numbers they return exact derivatives, and with a type that records operations
they can become GPU kernels. The rule that makes this possible: never branch on a value with `if`;
use `cond` or `select`.

If a device was evaluated at limited voltages, it returns the tangent at that point,
extended to the voltages requested. Newton's method then needs no special cases.

An unknown need not be a voltage. The temperature of a transistor that heats itself is an
ordinary node, whose value is the rise in kelvins and whose currents are watts, so that
resistors, capacitors and sources on it need no code of their own. Three things in the model
know better (`RISE` in `compact.rs`): the mark takes the rise and the heat out of the sign
that turns an npn into a pnp; the rise has a bend length of its own in kelvins (`bend_at`),
about 7 K at room temperature, because a millivolt says nothing about a temperature; and it
is held inside the range of the model in every evaluation, which the device reports as
limited. No point counts at which that is so. The equations are those of the cold transistor,
run with numbers that carry their slope in temperature (`Tracked`), so there is no second set
of them to keep in step. If an analysis fails, and only then, the engine asks each device
whether it is held at such an end (`held`), and says what most attempts at a solution ended
with.

Memory that must survive between time points, such as the position of a switch with
hysteresis, lives in arrays owned by the engine. It advances only when a step is
accepted.

In a DC sweep the state goes along from point to point, also if the temperature is
swept, so that a sweep up and down traces a hysteresis loop. Each run of the first
(fastest) sweep is a curve of its own and starts afresh, like an operating point:
the curves of a family do not depend on one another. Operating point, AC and noise
analysis start with nothing to remember. Inside its band a switch is then what `on`
or `off` in the netlist says, in the conductance and in the noise alike, whatever ran
before.

A run can be watched and stopped from outside. `Cancel` is one atomic flag, read
before every Newton iteration, step and frequency, so that setting it is safe in a
signal handler; what was committed or written by then stays valid. The raw file of a
plot is marked as incomplete from its first byte on, and the mark is removed when the
analysis has succeeded, so that a killed run cannot be mistaken for a finished one.

A transient analysis that would not end stops by itself. The loop in
`crates/sumac/src/run.rs`, which serves the command line, C and Python, looks back over
the last 5 million points, or over the last 1 GB of results if they are fewer. It does so
every 200,000 points or every 40 MB. If the steps covered, in the mean, less than 1e-3 of
the longest one, and if at that pace the rest would take more than 1e8 points and 1e9
numbers, that is an honest stop. (A point before the first recorded time counts for two
numbers.) The stretch has to be long, because a burst of fast pulses at the start of a
quiet run looks as if it had no end. A run whose longest step asks for 1e7 points or more
is never stopped. Counts and simulated time decide, never a clock, so that a busy machine
stops a run where an idle one does. A program that proposes and commits the steps itself
is not stopped.

A number that is not finite ends in a step that is repeated or in an error that names the device or
the node. It is never a result, and never a panic. Before the range ends the sums of a step do, so an
unknown beyond 1e200 ends the run with its name (`RUNAWAY`): of one network 1e294 V was right, and from
5e302 V on its rows went up and down by chance. The size alone is looked at. That something grows without
bound is the usual reason and not the only one, so the message does not claim it.

## The engine's contract

1. A point is accepted only if every device was evaluated at exactly that point and the
   currents at every node balance within a tolerance computed from that same evaluation.
   No quantity from another point, such as older derivatives or older currents, may enter
   that balance. One number from other points has a part in the other test, on the size of
   a voltage correction: the voltage it is compared with counts as no smaller than a tenth
   (`REACHED` in `tran/point.rs`) of the largest value that unknown has had.
2. A shortcut that accepts a point without evaluating there is allowed only if it
   computes, from this step's own evaluations, a bound on the imbalance at the accepted
   point that holds for an exponential of any steepness, and that bound is below a stated
   fraction of the tolerance. If no such bound can be made, there is no shortcut. An
   absolute voltage guard such as 2.5 mV is not a bound. Today there is one shortcut:
   circuits without nonlinear devices, where the imbalance is rounding only.
3. Right, or an honest stop. A run either returns results within tolerance of the truth,
   or stops with a non-zero exit code and a message that names the node or device and the
   time. Never a wrong result with exit code 0. This is meant for everything that is recorded:
   the voltages of nodes, the currents of sources and inductors, and every current that is
   the rate of change of a charge. What it comes to in a transient analysis, and what is not
   promised there, is said [below](#what-a-transient-analysis-promises). It is the rule and
   not yet the record: of the 1,798 cases in `tests/families`, 54 come back wrong with exit
   code 0. "Known limits and defects" in [manual.md](manual.md) says which.
4. No stop where ngspice 47 completes at the same `reltol` and default options otherwise, on
   the circuit families in `tests/families`. `expected.txt` there has every case, and what
   ngspice makes of it.
5. Whatever passed before still passes: tests, adapters, known answers, benchmark.

`tests/families/families.py --check sumac` runs the circuits that broke these rules once.

What follows from rule 3:

- **One test decides about every point**, whatever way led there: a look ahead with the
  derivatives of the step before, Newton's method, the damped search or the crossing of a
  jump. It is `accepts` in `tran/point.rs`. The correction that Newton's method still asks for
  at the point is at most a tenth of the tolerance of every unknown and 1e-4 of its value, but
  for a current that [rounding alone](#rounding-beside-milliohms) keeps from being told better. It
  is at most an eighth of the *bend length* of every device it reaches: the voltage over which
  the derivatives of that device change by a factor of e, which the device declares. Something
  speaks for the derivatives behind it: they were taken at the point, or within a 25th of a
  bend length of it, or they have just foretold another correction to within a fifth. The
  currents balance. The currents that sources take up are right to their own tolerance, or as
  right as rounding lets them be. Neither a small correction nor a balance is enough by itself:
  beside a large current that passes a node a clamp may be wrong by any factor and the currents
  still balance, and derivatives from far up an exponential make every correction small.

  A solution then lies within a fifth of the tolerance under three hypotheses: the equations
  are continuous there, the bend lengths are true, and the circuit does not amplify what the
  derivatives miss, 30 % on average over twice the correction. The third is proven for one
  device at a node. A loop with gain may break it, and that is not looked at. A behavioural
  source does not know its bend length. There the correction may change none of the currents,
  charges and voltages that its law gives by more than an eighth of itself, which proves less:
  see the limits below.
- **No allowance grows as the step shrinks.** A leftover current is judged as a current,
  against the largest single current at that node in the same evaluation, plus `abstol`.
  The rates of the charges count as currents. Where a source takes the leftover up it is an
  error of that source's current, and the part allowed is `reltol`. "Small as a charge",
  or as a capacitance times a voltage, is no bound: over a step that is short enough, any
  charge is any current. Rounding is not an allowance but arithmetic. It does grow, and the
  shortest step bounds it. What it makes of a charge is counted as for 1 V at least, because
  the laws of devices have voltages of their own. In the estimate of a step's error it counts
  for the current of a source that has refused sixteen steps, and none that long has passed.
  How the currents of two coupled coils differ is told by the flux that leaks between them, a
  small difference of two large numbers. So such a current counts as no smaller than what
  rounding of the shared flux makes of it (`SHARED` in `tran.rs`), and that is never more than
  a hundredth of what the other coil makes there.
- **Ringing is judged where it shows**, in the rates of the charges. The trapezoidal rule
  by itself can make the current of a capacitor alternate for ever after a jump, a clamp or
  a short step, without a trace in any voltage. That is why its steps are
  [drawn](#drawn-steps). With the other methods three changes in a row with alternating
  signs are enough to see it, and the rates are then taken from the charges, which are
  right. The error of a step counts the currents of sources, so that what was recorded until
  then is bounded, too.
- **Time has a resolution**, `RESOLUTION` in `time.rs`: 4096 rounding units of the time
  itself, 9e-13 of it. Two times closer than that are one instant, whether they are corners
  of sources, changes of state, the end of the run or a caller's limit, and no step is
  shorter. Where a corner follows on a change of state after less than two instants, no step
  ends between them, and the change is taken at the corner. In the first hundredth of a run an
  instant is as long as at the end of that hundredth. The current of 1 nF across a ramp comes
  from the difference of two voltages, and at this step rounding leaves it right to 1/4096, a
  quarter of the default `reltol`. The voltage of a coil is a rate, too. So a step that starts
  afresh, as after a corner or a change of state, is first tried with ten instants at least, or
  with as many as it takes to know a rate to a tenth of `reltol`.
- **A device changes its state at its own moment.** A switch or a comparison takes effect at
  most one instant after the waveforms that control it pass its threshold, never before, and
  changes further apart than an instant are taken one after the other. Two that are closer are
  one. A change that moves nothing by more than its tolerance has no moment of its own and
  falls where a step ends. These are the exceptions:
  - A device that goes back to the state it has just left, before anything that stores charge
    or flux has moved by four tolerances, may be late: by the time in which no unknown moves by
    more than its tolerance, and in which the change, had it been in time, would have moved no
    node that stores charge and no current of a coil by more than that. The second of these does
    not count if the change would have been undone by then, as in a regulator without
    hysteresis: that one comes and goes, late each time, and one makes up for the other.
  - So may a device whose moment has not been found in six attempts, because its thresholds lie
    closer together than a step can tell apart, and one that time makes change its state while a
    jump is crossed, if a crossing that ends there comes to no rest. Both are counted
    (`events_not_located`), and the first time in a run they are reported.
  - A behavioural source that contains the time makes its changes late by up to the time in
    which a jump is crossed.
- **No step passes over the wave of a source.** Between two rows a `sin`, `exp`, `sffm` or `am`
  source stays within a part of its size of the straight line between its values there: 10 %,
  2.4 % and 0.52 % at `reltol` 1e-2, 1e-3 and 1e-4. Its size is what the netlist gives, for a
  sine that grows that at the end of the step. `pulse`, `pwl`, `trnoise` and `trrandom` are straight
  between their corners, where steps end. An expression that contains the time is bounded over the coming
  step by interval arithmetic. What the circuit itself makes right after a corner cannot be
  bounded like that. If one of the next three steps turns out to need a sixteenth of the first
  one's length, the first may have passed over something: that is counted
  (`blind_first_steps`), and the first time in a run it is reported. Left out are first steps
  below a thousandth of the longest one, or of a fiftieth of the run, those that found every
  node within ten tolerances of where it was expected, and steps that nothing but the current of
  a source has made shorter.
- **Where there is no continuous solution the engine jumps** instead of stopping: at a
  start from given initial conditions, after every change of state, and at a fold where no step
  however short has a solution. It goes to the state that the same circuit would reach with
  a vanishing capacitance from every node to ground, while charges and fluxes are held. If
  nothing comes to rest there, that is an honest stop that names the node. Every such jump
  by more than one tolerance is counted in the statistics (`jumps`), and the first one in a run
  gives a warning with the node and the time. What a current goes on moving meanwhile is no
  jump. [Folds](#folds) says how it is done.
- **How long the engine takes to cross a jump decides nothing.** It takes a millionth of the
  longest step at first, or of a fiftieth of the run if that is less, and at most eight times
  as long as a crossing that has ended where this one begins and was made short to hold a
  charge. If conduction moves a node that stores charge by more than two tolerances in that
  time, the jump is crossed again in an eighth of it, down to eight instants. The same goes for
  the current of a coil in a state that another device leaves at once, as when one switch hands
  a coil over to the next. Nodes at an ideal transformer, two coils that share all of their
  flux, are left out, because it hands charge on in no time. Nodes inside devices are not held.
  They have time constants of their own, and count as being at rest again.
  Where a faster crossing has no end, or nothing leads on from there, a longer one is taken, up
  to 64 times the first. What has moved further all the same is counted (`unheld`), and the
  first time in a run it is reported, unless it is still on its way after eight instants: so
  much time has then gone by. If time makes another device change its state while a jump is
  crossed, through whatever other sources, the crossing ends there if it can.
- **With initial conditions the row at time 0 is the state just after it**, found in the same
  way from the values that `uic` or `.ic` give. Charges and fluxes are what these say, to 1e-4
  of a tolerance and whatever the print step, and what the sources deliver comes after that row.
  The first step does not pass over anything that runs away from there, as far as the signs of
  the pivots tell: a latch that begins a little to one side of its balance goes to that side.
  Just after means eight instants. A node that loses its charge faster than that is counted and
  reported like any other that a jump does not hold. A coil that loses its current faster does
  not keep it. Where no step leads on from that row, the circuit jumps from there. Where the
  values contradict the sources, the sources win, and charge and flux move in no time. With
  `uic` one warning names all values that are off by more than ten tolerances in that row.
- **A tolerance is promised for a step, not for a run.** It is `reltol` of the largest value
  that the unknown has had so far, plus `vntol` or `abstol`. What the errors of all steps come
  to at the end depends on the circuit: a filter forgets them, an oscillator adds them up in
  its phase, and a capacitor that nothing discharges in its charge. No multiple of `reltol` is
  promised for a run. A ring of 1 mH and 1 nF without loss, struck by a second edge 10.25 periods
  after the first, should swing to 3.4142 V and swings to 3.4094 V at 1e-3, 1.4 tolerances less,
  and to 3.4141 V at 1e-4. A ring that turns for thousands of periods loses more: see
  [below](#what-a-transient-analysis-promises).

### What a transient analysis promises

This holds for `method=trap`, the default.

Promised:

- Every row that is a point ([Rows](#rows)) is one at which the equations of a step were solved
  and which passed the test of a point: the devices were evaluated within the limits of that
  test, and at that evaluation the currents added up at every node. The equations of a step are
  those of the trapezoidal rule with its end moved to the state whose charges move as the
  differentiated equations say ([Drawn steps](#drawn-steps)). A step whose end could not be moved
  is the rule's, and the next one starts afresh.
- A node that only charge ties down keeps its charge from step to step, to the leftover of the
  test of a point.
- A tolerance is `reltol` times the largest value that the quantity has had, plus its floor. For
  the current of a source the largest value does not contain what flowed in a jump or in the
  first moment of a run from given voltages.
- Rows that are no points are these and only these. The second row of a corner holds what is
  there just after it. A row within a step holds no value but the place where the straight lines
  hold the charge that has flowed. In a jump that is a value, too: its charge over the time it
  takes, which is what flows from its beginning to its end.
- No step passes over a wave of a source by more than 10 %, 2.4 % and 0.52 % of its amplitude at
  `reltol` 1e-2, 1e-3 and 1e-4.

Measured, not proven:

- Between corners the method is of third order in voltages and in the currents of sources. On the
  gate of a transistor behind 10 ohm the worst point of the source's current outside the first
  step of an edge is within 0.51, 0.12 and 0.14 tolerances at `reltol` 1e-4, 1e-5 and 1e-6, and 95
  of 100 points are within 0.1 tolerances at 1e-3; behind a source with an expression within 2.4.
- The area under the straight lines between the rows of a source's current is the charge that it
  has delivered: the worst of 30 sources in eight circuits is 0.083 % off at `reltol` 1e-3 and
  0.013 % at 1e-4. That holds for a stretch of 64 steps or more, and was measured for whole periods
  of 20 steps or more. Over fewer steps the area may be off by several `reltol` of what flows in
  them: a half period of a sine in 10 steps by 0.8 % at 1e-3, as without the rows. A current that
  is small against what the same source delivered shortly before is right to `reltol` of the larger
  one only. An ammeter in its branch, a source of 0 V, makes it right by itself.
- No arrangement of steps was found in which an oscillation gains: 80000 cycles of 2 to 5 unequal
  steps and 6000 walks of 2000 steps on the method's own formula.
- A mode that grows is followed so that the logarithm of its growth in a step is right to 0.3 % at
  `reltol` 1e-3: a latch of 11 ps decided within 0.13 ps of its time.
- 1716 of the 1798 settings of the test families are right. 28 stop with a message: these
  circuits have no state to report, and ngspice stops there as well. The 54 that are wrong are
  named with their reasons in `tests/families/expected.txt`; 38 of them belong to `gear` and
  `trbdf2`.

Not promised:

- Within the first step after a corner, a jump or a kink, a current is right in charge and in
  time, not in value. A row within a step holds the charge that has flowed, not the value at that
  moment. The line through it is as a rule nearer to what flows than the line without it, but in a
  first step after a corner its height may be a third of the peak off.
- An oscillation that nothing drives loses `0.012 (w h)^6` of its amplitude per step, which is a
  quality factor of `n^5/235` with n steps a period. A tank of quality 1e5 is 22 % low after 2000
  periods at `reltol` 1e-3, 0.44 % at 1e-4 and 0.01 % at 1e-5; a driven resonator of quality 1e4
  reads 26 % low at 1e-3 and 0.65 % at 1e-4. A resonator needs `reltol` 1e-4 or less, or a largest
  step of a fiftieth of its period. Only for one that grows, or is about to, are the steps shorter
  ([What grows](#what-grows)).
- What begins and ends between two points and leaves no trace at either of them is not seen, and
  nothing says so: a device without charge that conducts for less than a step. A diode that
  conducts for 3 % of each period was 95 % low at `reltol` 1e-3 and 0.3 % at 1e-4. Only the largest
  step of the deck bounds it.
- A current that breaks or turns round within a step because of what conducts and not of what
  is stored, as the supply of a transistor without capacitances: nothing says what the line misses
  there. In 540 bridges of diodes between a sine and a constant current the charge from the sine was
  up to 4.1 % too small at `reltol` 1e-3 and up to 1.8 % at 1e-4, in half of them by more than 1.7 %
  and 0.4 %. What one bridge misses depends on where the steps happen to end. A largest step of a
  thousandth of the period brings it to 0.2 %. Where the rest of the circuit asks for short steps,
  less is missed: a mains rectifier with 0.1 ohm in the line and a choke of 0.5 H was within 0.1 %.
  A pulse of such a current that is shorter than the steps around it is worse: where the edges of a
  clock lift a node 51 mV over the threshold of a transistor, for a hundredth of the period, the
  charge from its supply is up to 110 % too large at 1e-3, 27 % at 1e-4 and 3.2 % at 1e-5, and
  within 0.5 % with such a largest step.
- What moves by more than a tolerance within one instant (9.09e-13 of the time) is taken for a
  jump and reported once by a warning that names the time. Rows closer to it than the edge is long
  are right to one instant of time, not to a tolerance of value.
- A device whose charge jumps has no current at that moment.
- A quantity that has become small is known only to the tolerance of its largest value, and an
  oscillation smaller than the tolerance of its node is followed only while it grows or is on its
  way to, and only if a question has found it ([What grows](#what-grows)).
- A quantity that is the second derivative of a wave of a source is of first order.
- With `gear` and `trbdf2`, and in a circuit with a capacitor whose charge contains the time,
  steps are not drawn. The current of a source then alternates around its value, and the lines
  between the rows miss what they miss.

A netlist may name environment variables in the paths of the files it includes. That is a
feature for users, not a switch for developers: no environment variable changes what the
engine computes.

A row of `expected.txt` that says `stop` for Sumac where ngspice has a result breaks rule 4,
and one that says `WRONG` breaks rule 3. The check fails when a row gets worse and says so
when one gets better. Of the 1,798 rows 1,716 are right today. 28 stop, and ngspice has nothing
to report in them either: comparators and rings of stages that drive each other without any
charge (`race`, 16), and circuits whose equations contradict each other (`contradiction`, 12).
54 are wrong:

- 38 with `gear` and `trbdf2` (`methods`, 24, and `held`, 14). Their steps are not drawn, and
  the area under the lines between their rows is not the charge that has moved.
- 6 of `kinkstart`: where a diode takes over within microseconds after a corner, and nothing
  stores charge, the line behind the first row after the corner misses 41 to 79 % of what is there.
- 6 of `tunnel`: a current that flows only in a narrow band of voltage. Its peak comes out 41 to
  73 % too low, as two points are farther apart than the band is wide.
- 2 of `floor`: two events 1.1 instants apart come out up to 5.4 instants apart.
- 2 of `offset`: one row, 1 ps after a clamp has let go, is 8.01 V off where 8.00 V are allowed; and behind a
  clamp as steep as `exp(v / 0.26 mV)` with 1 pF at its node the first drawn step starts 38 V too low.

All this speaks for the circuits in the families and no others. These limits are known:

- **A device that changes its state and back within one step goes unnoticed**, because only
  the end of a step is compared with its beginning. A source `sin(100*v(b)) > 0.5` behind 1 kilohm
  and 1 nF makes 28 changes instead of 32 after a step of 1 V at `reltol` 1e-3 and 20 at 1e-5, and
  2 us after it its output behind another such filter is 0.196 V and 0.243 V instead of 0.282 V.
  Only the longest step bounds it.
- **A constant hides a wall in the same behavioural law, in a DC sweep.** `I = 10 + 1e-9*(exp((v(1)-400)/25.9m) - 1)`,
  whose 10 A come from another source, stays at 400 V at the point of the sweep where the current
  that has held it there is gone, and 1.6 mV is right. A behavioural source has no bend length, and
  the test that stands in for one compares with all of its current. A `reltol` of 1e-4 or the
  constant part in a source of its own cures it. Transient analyses had the same with `gear` and
  `trbdf2` up to 0.1.1; of 1,000 random clamps none stays up now.
- **A bend length is what a device declares.** That of a diode is exact. Transistors declare
  half of the shortest voltage in their exponentials, because products of these bend up to 1.4
  times as fast. Where two formulas of a model meet with different slopes there is none: where
  the drain and the source of a BSIM3 or BSIM4 transistor change places, at 0 V across a BSIM4
  junction whose perimeter is given as 0, and where a diode begins to break down.
- **A jump ends where the engine's path ends.** That a state is one of rest is told by the sign
  of a determinant, which sees an odd number of directions in which the circuit runs away and
  not an even one: two nodes without charge that push each other around in a spiral land in
  its middle.
- **What happens in no time has no order of its own.** Where one jump makes several devices ask
  for another state, all of them get it together once it is crossed. Only at a start and at a fold do
  comparisons change in the order in which the engine's path comes to their thresholds, and those
  within a hundredth of the way change together. Real delays may decide otherwise. Two comparators
  that keep themselves on share an input that an ideal switch connects to 1 V: at 0.5 V the first
  one pulls the input down, and the second one, with its threshold at 0.55 V, is on as well, as it
  is in ngspice. With 10 pF at the input it stays off. States that change together may also go
  back and forth until the run stops, where one change after the other would come to rest: a
  comparator without delay whose input moves with its output, and whose level a second source
  makes from that output. ngspice stops there as well.
- **A node that a source holds feels no stray capacitance**, and a jump of sources alone has no
  path that could be followed. A comparator with hysteresis made of two behavioural voltage
  sources that read each other, and nothing else, stops with `time step too small` where it
  should switch: in 146 of 192 runs that were tried, where ngspice goes on. A resistor between
  one source and the node that the other one reads cures it.
- **Nobody runs it twice.** A circuit that makes something large of a difference below the
  tolerance, like `skylatch`, is not recognized. Where a decision hangs on that, compare with a run at
  a tenth of `reltol`.
- An oscillator can stay too long on a branch that has lost its stability, because the step
  that finds the way off it comes later, or leave it too early where it chatters (see below). Of a
  hundred random ones of SKY130 transistors behind an ideal comparator, at `reltol` 1e-4 to 1e-2,
  one had an edge off by 1.3 % of the period and four by 0.4 to 0.7 %, against a run at 1e-5. In 91
  others no edge was off by more than 0.35 %. Two did not oscillate, and in two the run at 1e-5
  had no end in 150 s.
- **A question about growth may be wrong or late.** An even number of sharp resonances between
  two samples may be counted for modes that grow. In 19,200 random networks every count was
  right with the samples that the engine takes, and in 6,000 with very large capacitors 5 were too
  high, by two that nobody found: `.tran` says there that it is not decided. With three other sets of samples 3 of 57,510
  counts were too high, and none of the three was named; one was too low, where the samples
  began at 1 rad/s and not at 1e-3. So a miss is not excluded, and there is no proof. In about 1
  of 1,300 networks a mode is counted and not found; `.tran` then says that it is not decided. A
  ladder of a hundred LC sections takes thousands of factorizations, or has no answer if it has
  almost no loss. A pair that comes across the axis from deep in the left half plane, with a
  quality below 5 at the last whole question, is not watched and is found at the next one, up to
  a hundred times its work or 0.219 of the run later. One that comes and goes again between two
  questions, as in a follower that oscillates only at the peaks of its signal, may be missed
  without a word. What was below the tolerances before that, and might have been its beginning,
  is gone.
- **What swings inside a device is followed**, however fast. The body of a BSIM4 transistor with
  `rbodymod=1` and no junction areas hangs on resistors and on the charge of its channel alone. That
  charge does not grow with the voltage everywhere, and in 5 of 400 random amplifiers of five such
  transistors, started with `uic`, the body went round in it with a period of 5 to 10 fs. A run of a
  nanosecond then has no end in practice, and the command stops it (see above). ngspice's steps, as long
  as the print step, pass over it. With the junctions of a layout it dies away in some thousand steps
  there, and without `rbodymod` there is none. The junctions do not help where a well is about 0.8 V
  forward: there the model of the SKY130 transistors stores less charge as the voltage rises. A
  p-channel transistor with its source 0.8 V above its well, behind 1 ohm and 1 pF, met the swing at
  every corner of a source, where the first step was shortened for the current of the source alone. A
  longer one is tried there now (see "Transient analysis"), and at `reltol` 1e-4 the run takes 478 steps
  instead of 3.9 million. At 1e-5 no first step is short enough for the voltages and long enough for
  the current, and the run still has no end in practice. So has a pump of 5 V transistors that conduct
  into their wells, whose voltages themselves take part. 20 ohm in the way of the source help.
- **Rule 3 is broken where a wide SKY130 5 V p-channel transistor turns on while its body diode carries
  the current of a coil**, as at the end of the dead time of a synchronous boost. The engine crosses
  what the model does there within femtoseconds by jumps whose charge no node holds, and the current of
  the gate driver's supply then has rows of thousands of amperes, with exit code 0 and two warnings that
  do not say so: in 21 of 40 random boosts, up to 29,000 A where at most 0.9 A are right. The means over
  whole periods hold. Other such circuits crawl without an end. 50 pF from the switched node and the
  output to ground cured all 40. A run must either follow this or stop, and today it does neither.
- **At a very tight tolerance a circuit of many flip-flops may not go on.** Of three PLLs with
  flip-flops of SKY130 gates two end at a `reltol` of 1e-6, and one is still at 1.5 us of its 5 us after
  200 s: 393,000 of its 454,000 points lie within one nanosecond there. At 1e-5 it takes 11 s. This breaks
  rule 4, though not in the families.
- **The residue from which an oscillation grows is not kept to a tolerance** when it is smaller than
  `vntol`. The swing of a Colpitts oscillator of a bipolar transistor became visible at 541 to 560 ns at
  `reltol` 1e-3 to 1e-6, and with steps held to 5 ps at 587 to 598 ns.
- A behavioural source that rounds its input to levels makes two steps for every level that
  is larger than a tolerance, however little that means for anything else.
- A comparator without any delay that drives transistors chatters where its own edge couples
  back to its input. The engine follows every one of these edges (`sky`, about 580 in 2 ns),
  because the circuit has them. ngspice's default step passes over them. How long the chatter
  lasts hangs on less than a tolerance. In the one oscillator where that showed, the crest was
  1.3747 V instead of 1.3828 V at 1e-3 before the steps were drawn. Now it is right to 0.1 mV at
  1e-3 to 1e-5 and 5 mV low at 1e-2, which proves nothing for another circuit.
- A circuit without a steady state, such as a current into a capacitor, has no operating
  point: `.op` and `.dc` stop at once and say what would rise for ever. A transient analysis
  of it runs. What the DC equations merely leave open is no reason to stop: see
  [the rule](#what-the-dc-equations-leave-open).

## Determinism

**The promise.** The same commit, netlist and options give the same results, bit for
bit, on every platform that Sumac supports: macOS on Apple silicon, Linux on arm64 and
Linux on x86-64, with any number of threads and with every supported compiler version.

So a processor, an emulator, a compiler or a library that computes something else shows
at once, a fault that is reported from another machine can be repeated exactly, and two
people compare their results by comparing one line: the digest that `tools/check` prints
in its part `same bits` (`tests/bits/bits.py`).

*Results* are the names, axes and values of all plots, in a raw file as in the library.
The date in the head of a raw file is not one of them. A zero among the values has no
sign, and what is not a number has one form. The *netlist* is the file with all that it
includes, the models too. Another commit may give other bits: whatever changes a step or
the order of a sum does.

It does not cover:

* what a program computes that is co-simulated from outside, in Verilog, Python or
  another language, with the mathematics of its own system and compiler;
* sources and digital inputs that a caller drives. The same values at the same instants
  give the same results, but which values and when is up to the caller;
* where a run ends that somebody stops, and statistics of time.

Four things make it true.

1. **IEEE 754 fixes the results of `+`, `-`, `*`, `/`, the square root and fused
   multiply-add**, and Rust neither rearranges nor fuses them by itself. It fixes nothing
   about `sin`, `exp` or `pow`: every system has a library of its own for them, and the
   compiler works out what it can beforehand, with yet another one. Sumac computes
   them itself from the operations that are fixed. `sumac_num::real` has them for a
   single number, to within 0.501 units in the last place. `sumac_num::math` has the
   `exp` and `ln` of the device models, to about one unit, with the same bits in every
   lane width. No function of the system's mathematics is left in what is built, but for
   the remainder of a division (`%`), which is exact.
2. **The order of every sum is fixed.** Each device writes to fixed places in shared
   output arrays. Each matrix entry and each equation has a list of places to add up,
   always in the same order. The result is bit-identical for any number of threads, and
   each sum has one writer, so there is nothing to lock.
3. **What the processors do differently is not used**: which of 0 and -0 is the larger
   one (`sumac_num::math::max` and `min` decide it), and the sign of `0 / 0`
   (`sumac_num::math::NAN`). On arm64 the sign of a zero is also up to the compiler. LLVM
   breaks the standard there in `-(a * b + c)`, if that is fused, and in `0 - x` limited
   by a constant. So no result shows the sign of a zero (`Counted` in
   `crates/sumac/src/run.rs`), and in a device model nothing else may depend on it.
4. **A process that computes in another way is refused.** A library that was built with
   `-ffast-math` may tell the processor to take very small numbers for zero as soon as it
   is loaded, and Sumac may be a guest in such a process. It looks before every run,
   and before every step of a simulation that somebody else drives or takes part in
   (`sumac_num::math::usual_rounding`).

A parallel section takes the threads that come. The main thread starts on the work at once, and
when it has all been given out the section is closed: a worker that has not got a core by
then is not waited for (`pool.rs`). One that loses its core in the middle of a piece has to
be, and then the main thread works alone for ten times as long as it has waited. On a busy
machine more threads therefore cost little, although they may not help.

## Operating point

Newton's method first, then in turn: conductances from every node to ground, reduced
to nothing; an artificial transient; sources turned up from zero. The final solution
always satisfies the original equations without any of these aids.

A small update proves nothing: beside a steep diode it is small where the currents are
far from balance. A solution counts only if the devices, evaluated at that very point,
balance at every node to `reltol` of the largest current that a device sends into it,
plus `abstol` and what rounding does to the sum. The currents are the devices' own, not
conductance times potential, which can be large where none flows. What rounding does may
be judged by the derivatives only if they were taken at the same point. The solution also has
to pass the test that every point of a transient has to pass (see the contract), and more than
that: the correction that is left may change no derivative by more than `reltol`, because AC
and noise analysis hand the derivatives on as results. If only rounding is left of the
imbalance, or the corrections no longer shrink, no other point is any better, and it counts.

Junctions limit how far one iteration may take them up their exponential, each by its
own `n kT/q`.

The equations can have a solution that the circuit does not have. The expression of a
resistor in a kit is made for some volts, and gives less than 0 ohms at some hundred. A
solution is put aside if a resistor with an expression has less than 0 ohms there, and more
where all voltages and currents are 0. The search begins again with these resistors held at
their resistance at rest, and with those that are negative then. Then their expressions take
over, all at once if that works, and else in smaller parts. If that leads to no solution
without a negative resistor, the first one is the result, and a warning names the resistors.
Where the first solution has none, nothing of this happens, and not a bit changes.

Where the ohms of such a resistor grow faster than the volts across it, it carries the less
the more volts it has, and Newton's method can run away with a node between two of them. Out
there only rounding is left of any imbalance, and the test above holds at any voltage. So a
solution with more volts than the voltage sources have together, in which such a resistor has
a million times its ohms at rest, has to pass another: the rounding of the currents at the
nodes, put through the matrix, may move no voltage by more than a hundredth of itself.
Otherwise the search goes on, and if it finds nothing, there is `no unique solution`.

### What the DC equations leave open

At DC, charges and fluxes do not show. So the equations say nothing about the level of an
**island**, nodes that only capacitance links with the rest, such as the middle of a
capacitive divider or a floating gate. Nor do they say anything about the current round a
**ring** of coils and voltage sources without resistance, such as a transformer at a source.
But something else does. If a sum `w F` of equations depends on no unknown, then `w Q` is
conserved: it changes only by what sources feed in. For an island `w` is 1 at each of its
nodes, and `w Q` is its charge. For a ring `w` is 1 or -1 at each branch, and `w Q` is the
flux through it, mutual inductances included.

**The operating point satisfies all other equations and has `w Q = 0` for every such law.**
It is what a slow rise of all sources from zero leads to in a circuit that was empty. That
holds for charges that are not linear, too. They count from what the model gives for zero
volts. From there a transient analysis starts at rest, and small signals at low frequencies
go on where the operating point ends.

- If `w F` is not zero, but for the rounding of the sum, there is **no steady state**: a
  current feeds an island, or a voltage stands across a ring of coils. `.op` and `.dc` end
  with an error that says which, and what would rise for ever. A transient analysis starts
  with that charge or flux zero, as if everything were switched on at time 0, and gives a
  warning. What belongs to the movement is there from its first moment, such as the voltage
  at a coil that is open and coupled to one whose current grows (`steady.rs`). AC and noise
  analysis do the same if small signals are the same at every moment of the rise, and end
  with the error otherwise. They look at the whole movement, a polynomial in the time: behind
  two integrators in a row, a voltage stands still at first and then rises faster and faster.
- **What nothing at all links with ground** has no level, such as the secondary of a
  transformer. The node of it that the netlist names first is taken as 0 V. That changes
  nothing else, unless a source or a switch depends on such a node: then it is a warning, not
  a note. So it is for a circuit that has no ground anywhere. A current fed into such a part
  could not return, and is an error in every analysis.
- Voltage sources in parallel, a ring of voltage sources alone and current sources in series
  are refused, with the names of the sources.
- **An integral over time**, `idt()` in an expression or a transfer function with a pole at 0 Hz,
  is a node with a capacitor and a source of current (`behavior.rs` and `laplace.rs` of the
  reader), and so an island. No law decides about it: the reader names it in
  `Circuit::integrals`, and a DC solution first holds it at 0 V. `.ic` holds other nodes through
  1e10 S, which would leave 0.6 V where the phase of a 1 GHz oscillator flows in, so the equation
  of a held integral is replaced by the one that says its value. Then `op/integrals.rs` lets go
  of the integrals that depend on themselves, one strongly connected group of the DC equations
  after the other: they move by backward Euler steps of growing length while everything else
  follows at once, so of several places of rest it is one to which time leads, as a rule the
  nearest, though a long step may end at one where the circuit does not stay. The last step is
  Newton's method on the DC equations alone. A place that only rounding or `gmin` makes is none.
  A group without a place of rest stays held, as does each integral with a given start
  (`Circuit::given_integrals`), and an operating point warns if something flows into one of such
  a group. A transient analysis without `uic` starts from the same solution, in which one that
  `.ic` names (`Circuit::started_integrals`) is a number like those with a given start. If
  nothing decides about some node while the integrals are held, a charge pump feeds it, as a
  rule: then the integrals of the loop are let go at once, and the equations say where they are.
  If those have a start of their own, the pump may agree with it. The node is then where the
  integrals stay with the pump: the slopes are those of a very short step in time, their values
  the starts. Rounding hides a node that is left open, so every solution with integrals is asked
  for one. A node of `.ic` that no longer follows it when a loop is let go keeps the loop from its
  rest.
  A switch is part of such a loop with all its nodes, because a hard one has no slope towards its
  control. In a transient analysis the least tolerance of such a node is `vntol` times the length
  of the run, if that is less than a second.
- `.ic` at a node of an island takes the place of its law, and the charge that follows from
  it is conserved from then on. `.nodeset` decides nothing. `rshunt` gives every node a path
  to ground. With `uic` there is no operating point.
- A note says for which nodes and coils a law decided, once for all analyses, and how to
  choose otherwise. `--quiet` hides notes. It is a warning, which nothing hides, for an island
  with nothing but gates or a single terminal: a mistyped name of a net leaves just that. And
  it is one wherever charge or flux that a controlled source has passed on counts in a law. An
  integrator behind a coupling capacitor may rest at 5 MV, and only the imagined rise says why.
  This warning names the level that came out and the source. Where the equations decide
  everything there is no law, and every result is the same to the last bit as without the rule.

Structure alone finds islands and rings (`open.rs`), in nearly linear time: conductors are
joined into sets, and each branch without resistance that closes a ring gives one. Which
terminals of a device exchange currents at DC and which only charge is declared by its batch
(`DeviceBatch::paths`; whoever says nothing is taken for a conductor between all of them).

**Controlled sources** may feed an island, as in an integrator or behind a charge pump, and
then it is a question about the rank of a matrix whether the DC equations decide about it.
`open/exact.rs` answers it with exact numbers, never by the size of a pivot. Linear elements
count as they are written in the netlist, modulo a prime; whatever depends on the operating
point is a random number, another one in each of two copies, so that a result that is the same
in both does not depend on it. How large a result is, 32 digits beside it tell: with 16, a
weight would lose its digits where 1 mOhm and 1 GOhm meet. This gives the weights of all charges
that count: what flows into a capacitor may pass a current mirror and end in the island. With
the same weights the voltages cancel in the sum of the currents, so what feeds the law is a sum
of sources, if there is no expression in it. Then it is not taken from the solution: at 1e14 V,
rounding makes 10 A in 1 mOhm. The search also finds laws that no structure shows, where a gain
just cancels what a resistor does, and chains of them, such as an integrator behind another one.
If weights change with the operating point, then the end of a slow rise depends on the way
there. An island then counts alone, with its own charge, if all its nodes take part alike.
Everything else stays refused, as is a circuit where neither currents nor charges decide. So is
one where a law decides about an island with a capacitance given by an expression, because
`C='...'` does not say what the charge is.

Where nothing is open and nothing could cancel, the search is one look at each element, and
that is all. A controlled source with a constant gain, or a negative resistance, takes one
factorization in exact numbers when the circuit is built. Only circuits with thousands of
integrators, or of islands with sources of their own, feel more than that: the time grows with
the square of their number (0.2 s for 1000 of them), but not with that of the nodes in one.

A law **takes the place** of one of the equations that say the same thing twice
(`op/laws.rs`). It is not added to them, and it is summed charge by charge, so that 1 aF
counts beside a megasiemens within the island. Which equation it is matters, because all that
rounding leaves over in the others ends there: 1 mOhm at 400 V would move a node behind 1 TOhm
by volts, and an amplifier would make more of it. So it is the one of the node where the
largest conductances meet, and if devices turn out to conduct a million times more elsewhere
in the island, the laws are placed again. What remains is borne by the equation in which
rounding does most, and those that were replaced are checked like all others
(`op/laws/rounding.rs`). The DC problem then has a matrix pattern of its own. All ways to a
solution work with it: shunts and the artificial transient, too, are applied to the other
equations. The words of all messages are in `open/words.rs`.

`tests/open` holds three judges. `open.py` compares thousands of random linear circuits with
exact fractions, in which it finds the null vectors of the whole matrix instead of islands
and rings, two orders of cards each. `start.py` follows such circuits in transient analyses:
one with a steady state stays there, and in one without the charge of each law grows as the
sources feed it, from the first moment on. `rise.py` compares random circuits with
transistors, junctions, switches and nonlinear charges with the end of a slow rise.

`tests/power` holds 50 converters, rectifiers and charge pumps as designers draw them. What counts there is the mean
over the last whole periods: it adds up the errors of thousands of steps, and shows a run that is smooth and wrong.

## Transient analysis

A step is **proposed**, may be inspected, and is then **committed** or replaced by a
shorter proposal. Nothing of a proposal is visible until it is committed, and nothing remains of
one that is replaced: whoever steps by hand may look as often and as far ahead as he likes, and what he
commits has the bits of a run that never looked. Only the counts of the statistics tell. What a proposal
changes on its way it gives back (`Stepper::discard`), down to the pivots that it chose for its matrices and to the
point from which it went back to the beginning of a jump. A limit may come so soon that no jump that begins at the
committed point can be over by then. The circuit waits there as it is, and the jump begins that much later.

1. Predict the solution from the last three points.
2. Evaluate all devices there and solve for the correction. Derivatives are taken anew,
   unless those of an earlier step worked well or no voltage is more than 1 mV from where
   they were taken. In that case the evaluation is saved: Newton's method starts from the
   committed point, whose currents are known, and the result is corrected by what the
   curvature of the devices added in the step before. This is only a guess, and point 3
   treats it as one. Where devices bend smoothly it is good enough to be accepted, and
   the step takes one evaluation. The currents and charges it starts from are those of
   the committed point itself. Those of the solution are a last correction away, and
   mixing the two would cost a second evaluation in most steps.
3. Evaluate the devices again at the corrected point, values only, and iterate until the
   point passes the test of the contract. The currents that count in it:
   * At every node the current left over is at most `7 reltol` of the largest current
     there, 5 % at most, plus `abstol` and rounding. A constant resistance inside a device
     hands it on to the node outside.
   * Where a voltage source holds the node, the source's current takes it up, exactly. What
     is judged there is that current: the correction it still asks for, once the charges have
     moved to where they are kept, is at most `reltol` of it, and less where the derivatives
     behind it are old and in doubt. The imbalance of a law that fixes a voltage is in volts,
     and is judged as a voltage.

   The correction is not added: the result is the point where the devices were evaluated.
   Linear circuits are the exception, being solved exactly. The currents of sources are the
   other one, since they belong to the charges of the corrected solution. One that holds a
   node by itself gets what the balance of that node leaves for it. One that takes up nothing,
   as that of a behavioural or a controlled source with a voltage of its own, takes the last
   correction. Without that, a wave of 19 nV across 170 nF began with a current of the wrong sign.
4. If corrections grow, or the prediction lies so far up an exponential that the first
   one exceeds ten times the voltages themselves, start again from the last committed
   point with *careful* steps: a correction is shortened until the same derivatives ask
   for a smaller one after it (Deuflhard's natural monotonicity test). That needs values
   only, and no knowledge of the devices. It gives up when the corrections grow a
   hundredfold: a comparator is about to flip, and there is no solution so far ahead.
   Then the step is shortened.
5. Judge the step. The third derivative of the charges gives the current that the method
   gets wrong; the matrix of the step turns that into voltages, and into currents of
   sources, which count with a small weight. A current that jumps, as where a transistor's
   capacitance does, would refuse a step of any length: the moment is located to half of
   the step that it refused, and crossed. Three tenths of the distance between solution and
   prediction are a lower limit for every step, because a source without memory has no
   charge that would tell of its bends; and that distance may not exceed a twentieth of the
   largest value, however loose `reltol` is.
6. Compare the signs of the pivots with those that go with short steps. A sign that
   changed belongs to a growing mode that the step would turn round, as in a latch that
   decides: shorten. Pairs of changes that cancel are told apart by factoring the matrix
   for lengths in between. After given initial conditions the first step has nothing before
   it to compare with. It is compared with the shortest possible one, before it is taken.
7. Correct the charges, not the voltages, for what was left over, so that nothing adds up
   over many steps. The correction is taken as a whole: changed at single nodes, it would
   leave the plates of a capacitor with different charges. For the same reason the rate of a
   charge is complete before any other current is added to it. If each end were rounded in its
   own way, 10 uF would charge two nodes that hang on a megohm by 0.1 V in a step of 0.1 ps.
   The currents of sources go with the charges, as they are what brings them. Without that a
   source by an expression that puts 19 nV across 170 nF had a current of the wrong sign.

A part of the circuit that only a large resistor ties to ground, such as the secondary side of an isolated
converter, needs more than that. In a step of 1e-17 s 47 uF are 1e13 S, and rounding leaves more of that in
the matrix than a megohm conducts; and the last digit of the charge of 47 uF at 12 V is a current of 10 mA.
Such a side was lifted by kilovolts, or the run stopped with `time step too small`. So, for capacitors
of 1 nF or more between two nodes that no resistor ties firmly to ground (`joined.rs`):

- Charges are counted from the last point, not from zero.
- The matrix has the voltage across the capacitor as its unknown, in place of the voltage at one end. That
  puts the capacitor in one place of the matrix, where it need not cancel against anything.
- If nothing but resistors ties such a part to the others, their currents add up to zero, whatever goes on
  inside. Every solution of the linear equations is lifted to where they do. What rounding of all other
  charges makes of the level is gone then, and between 1 kohm and 1 gigohm a run takes the same steps.
- One node of such a part stands for its level in the matrix, and the voltages of the others are counted
  from there. The equation of that node is the sum over the part, and it is put together from the resistors
  alone (and, while a jump is followed, from what holds the nodes). Added up from all entries it would hold the
  rounding of every smaller capacitor and diode inside, 1e-9 S in a step of 1e-17 s, as much as a gigohm
  conducts. Before that was so, an output of 7.5 V came to 13.9 V without a word where 10 megohm tied it.

No tolerance has a part in this. Other circuits take none of these ways, and their results stay the same to
the last bit.

Some capacitances are the derivative of no charge: the first MOSFET models of SPICE give the gate three
capacitances (Meyer's), each a function of several voltages, and what flows into them from one point to another
depends on the way. The equations of the engine have only charges that are functions of the unknowns. So
such a device **counts along the way** (`DeviceBatch::counts_along`): beside the unknowns it is given those of a
*place*, and it returns what every one of its branches takes up on the straight line from the place to the
unknowns, with the exact slopes of that. For a capacitance `C` it is Simpson's
rule, `(C(place) + 4 C(middle) + C(here))/6` times the change of its voltage; for a true charge the difference of
its two values. Where the capacitance has a corner on the way, as where a transistor turns off, the rule goes over
eight pieces (`meyer::taken`): the first step after an edge often goes over all of that, and no tolerance made it
shorter. The place is

| Analysis | Place | Why |
|---|---|---|
| `.tran` | the last accepted point; at first the operating point, or the point that `uic` gives | the sum over the steps is the integral along the way of the simulation |
| `.op`, `.dc`, and what direct current leaves open | all unknowns at 0 V | an answer that depends on the point alone |
| `.ac`, `.noise`, and the question what grows | the point itself | the slopes are the capacitances of that point, and there is no charge |

Charges are counted from the last point then, as above. The engine adds up what flowed at every accepted point,
so that the step control, the corrections and the drawn steps see a charge like any other, and a refused step
leaves nothing behind. The place moves when a point is accepted and nowhere else. If no
[drawing](#drawn-steps) of a step is found, its solution stands as it was before, and with it the charges of
these devices: those of the last place that was tried would move the next step's start. What leaves one end of a
branch enters the other: charge is moved, never made. Never use the memory of a device for this: the engine
takes a change of that for a switch that flips.

With Gear's formula and TR-BDF2 the rates of the charges are looked at for ringing after the
step. If four in a row show it, they are replaced by the slopes of the parabola through the
last three charges.

Unknowns inside devices are eliminated before the matrix is factored, exactly. For the two patterns that
the transistors of the SkyWater and GF180MCU kits have, but for those of SkyWater for 16 V and for radio
frequencies, the plan of that elimination is compiled into the program (`fixed.rs`). A batch takes it only if
the plan made at run time is the same one, and no number changes. A device says with `never_stores` which
entries of its Jacobian never have a capacitance, and the compiled sums leave these out.

A step solves its linear equations about eight times. With a handful of devices the work is not in the
numbers but in getting to them, so circuits of up to 128 matrix entries in devices, and matrices of up to 64
rows without larger fronts, have the places of these numbers in plain lists (`few.rs`, `plan/short.rs`): the
sums of currents and charges over the equations, the matrices of the devices and their elimination, and the
substitution. What is zero whatever the voltages are, such as the charge of a resistor, is in no list. The
operations and their order are those of the kernels for large circuits, and tests hold both to the same bits.
In circuits with more entries the blocks are ahead: the lists took 2 to 30 % more instructions on nine of them.

Every solution is put back into its equations, and counts only if what is missing from each is within 253 units
of rounding of the sum of the magnitudes of its terms. This cost four times as much as the substitution. So the
first look takes a lower bound of that sum which is there anyway: the largest value of what is left on the way
through the equation (`verify.rs`). If what is missing is small beside this, it is small beside the sum, and
that is a proof. Where the bound is not enough the whole test decides, so the answers are the same. After a
correction the first question is again whether the solution is good. How bad it was before is asked only if it is
not.

Steps end at corners of source waveforms. Expressions that contain the time are bounded
over the coming step by interval arithmetic, so that no pulse passes unseen between two
points. The first step after a corner is an L-stable Runge-Kutta step of two stages with
an error estimate; then trapezoidal or second-order Gear integration takes over.

When the host starts or ends a ramp on an external source, both stages of the first step
could land after a fast load has settled. Then they agree at the end of the step, while the line
from the previous point misses the bend. So the first step at such a corner, and any longer
one that is tried for the current of a source, is at most as long as the source takes to leave
its old course by one tolerance of its swing. If the slope changes by `D`, that is
`(reltol * swing + vntol) / |D|` for a voltage source, and with `abstol` for a current source.
Where a new command cuts a ramp short or follows it without a pause, `D` is the difference of the
two slopes and the larger swing counts. So a controller that follows a smooth curve pays little.
A swing within the absolute tolerance sets no limit. The shortest limit on a bus applies once, and
no step is shorter than any first step may be. Then ordinary error control sets the pace, which
is 2.5 times as long a step each time at most: a ramp costs some 7 more steps at each
end at a `reltol` of 1e-3 and 10 at 1e-5, also where the load is slow and would not have needed them.

This limit applies to externally driven sources. A source with a waveform in the netlist can
still need a shorter step near a corner. In the test of 20 ohms and 2 fF behind
a 1.8 V ramp of 500 ps, at `reltol=1e-5`, a single step over the ramp ended
within 1 nV, but the line between its ends missed the rise by 143 microvolts, 8 tolerances.
The external ramp and a `pwl` with the next proposal limited to 5 fs past each
corner agree to within 1 microvolt on both grids (`tests/attack.rs` in
`sumac-engine`). This is a test of one circuit. It gives no bound for all loads: where a diode
without capacitance takes over in the middle of a ramp there is no corner, and what
`sumac_sim_interpolate` says there has been up to 6 tolerances off.

The current of a source may settle within femtoseconds after a corner. Then the error of a first
step falls the longer it is, and rises as it is shortened, until it follows what settles. So if a
step was refused for such a current alone, and the next, shorter one is worse, one four times as
long as the first is tried, and again as long as the error more than halves. It has to pass the same
test as every step. It may be longer than the interval between points, but not than a largest step
that the netlist names.

`.options method=` chooses the formula: `trap`, the trapezoidal rule with drawn steps, is the
default and of third order; `gear` stands for backward differences of second order, which do
not ring and are less accurate; `trbdf2` takes two stages in every step, does not ring and is
of second order as well.

### Rounding beside milliohms

One last digit of 30 V is 1.8e-12 A in 2 milliohm, more than `abstol`. Newton's correction of the
current of a package inductance next to it stays at some 1e-12 A, whatever is done, where a tenth of
`abstol` is asked for. Every such point was refused, the step cut, and the run went on in steps of
picoseconds. Two floors, each the rounding of the very equation that it is for, end that:

- **The node that stands for a part on resistors** (see [above](#transient-analysis)) has the sum of
  the equations of all nodes of the part in a time step. What rounding leaves at each of them is
  found there. So its rounding is the sum of theirs: 16 epsilon times the gross terms of those rows,
  and no more (`Equations::rounding`).
- **A correction that rounding has made** may be larger than a tenth of the tolerance
  (`Stepper::rounding_made`). The derivatives have to be those of this very point, two corrections
  in a row have to have failed to halve, and what is left over at every node has to be within the
  rounding of its own row. Even so only the current of a branch may be off, and by no more than the
  rounding of the sum of the currents at one of its two ends. That sum is the equation that says how
  large it is. A voltage gets nothing: behind a gigohm the same rounding is volts, and without this
  limit voltages 17 tolerances off passed in circuits made to try it.

All other tests of a point stay as they are. In a gate charge test and a half bridge of such
transistors one point in 20 to 25 passes like this. The largest current that was off was off by
8.4e-12 A, 4.7 last digits of 30 V in 2 milliohm; the leftovers reached 0.99 of the rounding of
their rows. Neither floor does without the other: with the first alone a run at `reltol` 1e-3 took
more points than with none, 12,619 for 7,555.

### What grows

A state that satisfies all equations need not last. With `G` and `C`, the derivatives of
currents and charges there, a small deviation moves as `exp(s t)` where `det(G + s C) = 0`,
and the state cannot stand if such an `s` lies in the right half plane. `rest.rs` finds out in
two parts.

- **The count.** The argument of the determinant is followed once around the right half plane,
  from 1e-3 to 1e16 rad/s; it turns once for each zero. As one number it could not be
  followed, because it turns hundreds of times where there are hundreds of RC sections. It is
  the sum of the arguments of the pivots of a complex factorization, and these turn seldom. So
  one sample for each decade is the beginning, and another one is put between two in which a
  pivot turns by more than 45 degrees, or where its size bends as by two resonances. Two
  samples are compared only if they have the same choice of pivots. The contour leans to the
  right by a billionth of the frequency, because a tank without loss lies on the axis itself.
  The matrices are real, so the products with them are. And a turn or a size that is only compared
  is compared, not computed: within a margin that covers the rounding of both ways the argument
  itself is computed, so every such decision is the one that the arguments give.
  At 1e15 rad/s 47 uF beside a node count for 5e10 S. Were they added to what a megohm to ground
  conducts, the sign of that pivot would be as good as thrown. So the matrices are put together
  in other unknowns: where a linear capacitor of 100 pF or more links two nodes, one of them
  counts by its voltage above the other, and what the capacitor holds goes there and nowhere
  else (`joined.rs`). That moves no root. The capacitance of a device is not kept apart like
  this. Where a pivot that turns is nothing but rounding beside one, the contour ends nearer, where that
  pivot counts again, but never below 1e10 rad/s. So it does where a pivot beyond 1e12 rad/s
  cannot be followed at all. An answer that ends below 1e12 rad/s says so, and never
  that nothing grows.
- **The names.** Every mode that was counted is found by inverse iteration with vectors for
  both sides, first where the argument fell. If one is missing, the half plane is taken apart
  into rings, which are counted, too, until each is found. A mode is one if it satisfies its
  equations to 1e-8, and it grows if it lies farther right than rounding of the matrix could
  have moved it. The iteration begins with random currents, not voltages: 1000 F that were charged
  to a random voltage would outweigh all that swings. Messages and steps rest on modes that were found, never on the count.
  If the count takes too much work, up to eight modes are looked for where the argument fell until
  then, and those that grow are named all the same.

A circuit takes 30 to 60 factorizations as a rule and may take 400. `tests/rest/nets.py` makes
random networks with natural frequencies from exact arithmetic, and
`crates/sumac/tests/rest.rs` has 173 of them with the hardest that were found. With one to three
capacitors of 1 uF to 10 kF among the small ones, 5 of 6,000 counts were too high, none was too low, one had no
answer, and in 13 networks a mode was counted and not found.

`.op`, `.ac` and `.noise` ask at the operating point. A transient analysis asks at its start,
and again at a committed point when it has worked a hundred times as much as the last question
took. In between it asks where up to four modes are that grow or are sharp and near the axis,
one factorization each, when it has worked twenty times as much as that takes. All questions
but the first may take 5 % of the work, counted in evaluations, factorizations and solutions
and not in seconds. Work for proposals that are given up does not count, so a caller who looks
ahead gets the same steps.

Short runs would never ask again by that rule: a regulator whose load came up in 53 steps, and
that oscillated from then on, was a flat line. So a whole question is also asked whenever 0.219
of the run has gone by without one, and one at the end. These do not count for the share. There
are no more of them after one that had no answer, nor after 2e8 operations: a circuit of 10,000
nodes is only asked by its share. A factorization is counted as so many solutions as it has
operations for them, because in a large circuit it is much more work than in a small one. In a
run of a few hundred steps they are 5 to 25 % of the instructions. If the state at the end is
one from which an oscillation grows that the last steps are too long to show, a note says so.

A step of the length `h` takes away `0.0119 (w h)^6` of an oscillation, and with `gear` and
`trbdf2` `0.25 (w h)^4` and `0.0037 (w h)^4`. While a mode grows, no step is so long that this
is more than 2 % of what the mode gains in it, or longer than 0.3 of the time in which it
grows by e. The same holds, with its rate of loss, for a watched mode that is on its way: a
straight line through its last two rates gets to zero before the run ends, and before it has lost
36 powers of e, after which nothing is left that rounding would not hide. For these the steps
cannot rely on errors: they see nothing below the tolerances, and an oscillation that they
pass over is calmed by the formula. Where nothing grows, no step changes.

A converter has another circuit after every edge, and a line through the rate of one and that of the
next leads nowhere. So a resonance is said to be losing its damping only after four questions in a
row agree and nine tenths of its rate are gone. If one was on its way eight times and then was
not, steps are held only for what grows, until something has grown. And where a watched mode
cannot be found again, because its circuit has changed too much from one step to the next, all
modes are asked for at once, up to eight times in a run. The bias of an oscillator that comes up
within 100 ps does that, and a fifth of the run later nothing would be left to grow from.

When the next question is due hangs on the work of the run. A step drawn with kept derivatives
counts there as if it had taken new ones: else the questions come later the less a step costs, and a
VCO whose bias comes up in 200 ns stayed a flat line.

By its work alone a run would still ask too late where a bias comes up over a few steps of many
periods each. So a whole question is also asked at the corner after which a source does not move any
more. What it brought up is then what it will be, and what the corner has excited is still there.
Four such corners of a run count, and the one after which all sources rest. The last edge of a clock
does not. These questions have an allowance of 2e8 operations of their own, and no other question
comes later for them. Of 60 random bipolar LC oscillators that are switched on like this, with steps
of 20 to 100 periods, 5 swung without this rule and all 60 do with it, also beside a clock or a sine
that goes on. Straight lines whose last points only repeat a value rest where that value begins
(`Wave::stays`). The rule knows independent sources only and counts five corners in all: with a bias
from a B source with `time` in it 11 of the 60 swing, and 12 when five other sources have come to
rest before. It does not help one that is switched on in bursts: of the same 60, 5 swing in the
first burst. Nor does a source count that is controlled from outside, because it may move at any
time.

What this does not do: disturb a circuit. One that starts at an unstable operating point stays
there, which is the exact solution, and a note says so.

### Drawn steps

The trapezoidal rule finds good charges and poor currents: its rate at the end of a step is
twice the slope of the charge over the step less the rate at the beginning, so an error comes
back with the other sign in every step. Where a source holds a node, its current is such a
rate, and no voltage shows that it is wrong. But the state at a moment says by itself how fast
its charges move, through the currents of the devices. So with `method=trap` the solution of the
rule is moved a little, onto the state whose charges move as fast as smooth waves let them
(`tran/drawn.rs`, whose head has the equations).

- The slopes of all unknowns at the end of the step come from the equations differentiated.
  What the rates of the rule differ from them is turned into a movement of the state by the
  matrix of the step. What settles within the step is moved all the way, a smooth wave two
  thirds of it, which makes the step one of third order, and what grows never so far that it
  turns round: a latch must not be pushed to its other side.
- The rule and its drawing are found in one iteration. A drawn state is a point like any other:
  the devices are evaluated there, and it has to pass the tests of point 3 above. Besides, the
  capacitances that the movement was found with have to hold there.
- It costs four solutions with the matrix of the step and no evaluation. The matrix is
  factored anew for every length of step.
- Once a state is drawn, the way to it is tried with values only, as long as no device is more than
  half of its bend length from where the derivatives were taken. How large the correction is does
  not matter, nor how far the derivatives are sure to hold: the test that a point has to pass is the
  same, and there they count only if they have just foretold a correction to within a fifth. But
  that test asks whether the point solves the equations of the drawing, and not whether the drawing
  is right, which was made with the same derivatives. So a first step after a corner, and one whose
  drawing moves the state by more than four tolerances over `trtol`, take new ones beyond an eighth.
  The half is measured and not derived. Of 180 voltage doublers at a `reltol` of 1e-3, 5 have a
  current between the edges that is off by more than it may be. With an eighth everywhere it is 18,
  with a half everywhere 26, and with the two exceptions and a whole bend length 28.
  With VBIC transistors as the diodes, with and without a thermal node, it is 4, and 5 with an
  eighth. In 700 random circuits of VBIC transistors, 451 of them with self-heating, the rms
  errors with a half and with an eighth are the same within 1 % in the mean.
- After a step whose error was below 0.03, where 1.5 passes, and while no device is further than a
  25th of its bend length from where its derivatives were taken, the next step is first drawn with the
  derivatives and the factors at hand. The devices are evaluated at its end by values, and it has to
  pass the same test of a point. It counts only if these derivatives have foretold the current of
  every source over the step to `reltol` of what flows there now, if its own error is below 0.03
  again, that of a current that breaks included, if the way to the drawn state stays within the 25th,
  and if nothing grows. Else the derivatives are taken where the look ahead led, and the step is drawn as if this had
  not been tried. So the kept derivatives never shorten a step, nor keep the next one from growing.
  They may be off by 8 %, and a current that is drawn with a capacitance is off by as much. Its error
  is judged by the largest there has been, so without the first of these conditions every second step
  between the edges of a pump's clock had a current 4 % off. That an error found with them is not
  wrong by a factor of 50 is measured and not proven. Between events this halves the evaluations with derivatives.
  A circuit with a gate of levels 1 to 3 keeps none (`Equations::counts_along`): what such a gate stores
  is counted along the way of a step, so its capacitances belong to that way and not to the place where
  it ends. Of 100 random switched capacitors at 1e-3 the largest error was at least doubled in six, up to 16 %
  of the range, with all derivatives kept, and in seven, up to 18 %, with only those of short ways.
- The movement is an estimate of the error. Its size counts, for the voltages and, with a smaller
  weight, for the currents of sources. The scale of such a current is the largest it has had, but
  not in a jump or at the start, where it is as large as the moment is short; or, if that is more,
  the largest single one at the nodes that it flows into. A source with an expression has these in
  its batch. What rounding of the charges does to a current is taken off first, in steps that pass
  as well: the shorter a step is, the more there is of it, and steps that it keeps from growing
  would stay short. A device finds the charge at one terminal from those at the others, so none is
  known better than the largest of them, nor than what a volt puts on its capacitances: at 0 V the
  charge of a junction is what two numbers close to 1 differ by. Nor is a voltage that a source
  gives known better than the numbers that it is the sum of. And the rates that a step begins with
  are as rough as the last two steps were short. A step in which the current of a source breaks,
  as where a clamp begins to conduct, is recognised by the rule and the drawing disagreeing about
  the charge, and the moment is searched for.
- Which of these terms was the largest is counted for every step, and so is what set the length of the
  step (`error_term` and `set_by` of `Stats`, which `--stats` writes; the manual says what they
  mean). Whoever adds a term or a limit gives it a name there, or the count puts it down to another.
- So is what each solution and each matrix was for (`solves_for` and `factorizations_for`). Whoever
  adds a solution names it with a `SolveFor`; the names add up to `solves`, and a test says so. These
  are numbers that are added up and nothing else. No clock is read where the kind of the work changes:
  in a step of a small circuit it changes about 110 times, and reading a counter of
  the processor so often made a step look 2.4 times as expensive as it is.
- A first step of two stages is drawn in the same way. Its currents are judged, too, which the
  voltages do not do: a clamp holds them. If something in the drawn end is three times as
  large as ever before (`LOST`), one Newton step of the undrawn equations has to leave it about where it
  is, or the undrawn end is kept. Just behind a very steep clamp the derivatives from before it ask for
  1e77 V, and next to that every later correction looks small. But a clamp at 12 V may also let go
  to -2100 V, and that is a solution. An end that is 10 % off passes: see `offset` in `tests/families`.
- A mode that grows is followed up to 0.6 of its time constants in a step at a `reltol` of 1e-3,
  and less at a tighter one. While it is smaller than the tolerances no error shows it, but how
  it grows is when a latch decides. The matrix of a step that is longer by as much has other
  signs of its pivots than that of a short one if something grows faster than that. This costs a
  matrix, but one answer holds until some device has moved by an eighth of its bend length.
- After a jump one step of the same length lets everything settle that has jumped, with all
  devices held. Its rates are those of the state it ends in.
- A step with a past that cannot be drawn has a corner inside that nobody announced. Its
  voltages are right. What follows starts afresh, and says what flows at that corner.
- A step that begins with the rates of the one before, because longer ones with a past have failed twice,
  is drawn as well. If that fails, for whatever reason and in whatever circuit, its rates may alternate:
  an error in those that it began with is in them with the other sign, however short it is. So the next
  one takes two stages, which do not ask for them. Before that was so, each step of a switched capacitor
  beside a behavioural source, whose equation rounding did not let come out, passed a gate current that
  was 4 % off on to the next, all with a past were refused for it, and the steps shrank to the resolution
  of time. The rule asks for no such source: it moves some steps of a flyback converter and of a half
  bridge that have none, without harm.
- A charge that contains the time itself, as that of a capacitor whose value is an expression
  of the time, moves without any voltage, and the straight lines know nothing of it. A circuit
  with such a capacitor is not drawn at all.

### Rows

Whoever reads the result draws straight lines between its rows, and what a source delivers is
the area below these lines. With `method=trap` there are more rows than steps, so that the lines
say what is there and what has flowed (`tran/rows.rs`). Every row says what it is (`Mark`):

- **A point.** Every committed point has a row. The circuit was solved there.
- **After a corner.** Where currents jump at a corner, a second row follows one rounding of the
  time later, with what flows just after it. Between coils with a coupling of exactly 1 the equations for
  that moment may be singular but for rounding. Then there is no such row.
- **Within a step.** Nothing was solved there. With this row the lines hold the charge that the
  sources have delivered in the step. It does not say what flows at that moment.

A step may be long where a current bends, and the line between its ends then misses some of what
flows. The mean current of a source over a drawn step is known: the drawing says how far the
charges have moved, and that much has flowed. So every source has an account of what the lines
have missed in the last 64 steps or so. When that comes to more than `reltol` of what the source has
delivered in them, the step gets a row within that holds its own part. With both kinds a buck
converter has 20 % more rows than points at `reltol` 1e-3 and 40 % at 1e-4.

- In a smooth step the row stands in the middle and lies a third farther from the line than the
  curve does. In a first step after a corner it stands where the first of the two stages has
  ended. Where a current has settled or jumped on the way, the row says when: every source turns at
  a place of its own, and on that row the others stand on their own lines. A device that turns leads
  from one current to another, and the row has one of these two.
- What the lines say of a source's current does not hang on what else is written down (`Way`). Over a
  step it goes straight from its beginning to its turn and straight to the end, and its beginning is the
  second row of the corner only if this current jumps there itself. The rows are the times of all these ways
  together, and on each of them every current is on its own. So another signal adds rows, but it moves
  neither a line nor a charge. The value at a turn comes from the time where its row is written, so
  the area is the charge to rounding, and a value that has to lie between those at the ends does.
  Currents that turn at nearly the same time share a row because the places are on a grid that is the same for
  all, `4 reltol` of the way to the nearer end wide.
- All other unknowns, voltages and the currents of coils, have on such a row the value that the method
  has for them there. That is nearer to the curve than the line, so they do gain by a row that a
  current has asked for, and the rms value of a sine in 18 steps differs by 0.26 % at `reltol` 1e-3.
- A jump takes a step of its own, and so does what settles after it. The current in such a step is
  the charge that moves over its length, all the way. The row stands right after the beginning, and
  the lines hold the charge whatever flows before and after, also where jumps follow each other at
  once. It is on no account: how much flows in a jump says nothing about what flows after it.
- Something has to stand behind what the line misses. That is either what the lines miss of the
  charges at the nodes, or the current itself, if its last three points and the drawing say the
  same and it bends evenly. Where neither does, there is no row. Nor does rounding ask for one.
- The mean is no more than what flows. In a step with a past it lies between the currents at both
  ends if the current goes one way, and in a first step between the values that its stages have
  met. What that cuts off is not made up for. Where a diode opens at the end of an edge of a clock
  the point may be some `reltol` of the voltage off, the capacitor takes up the rest in the next
  steps, and the lines count it twice. The mean current that 360 doublers with a load drew from
  their supply was within 0.2 % of what the load and the capacitors took in nine of ten at `reltol`
  1e-3, more than 1 % off in six and 2.4 % at most. At 1e-4 it was 0.15 % at most.
- Only what is written down asks for rows. A run that records no current has none within its steps.
- A row is handed out when the next step is committed, and the rows of a jump when a step leads on
  from where it has ended. Until then the jump may be taken back and crossed once more.

The steps know nothing of this: the points and the counts are the same with and without rows.
`--points-only` leaves the others out of the file, and `Sink::points_only` and
`Plot::only_points` do that for a caller in Rust. With `gear` and `trbdf2` the rows are the points.

### Jumps

Switches with a threshold, and behavioral sources with comparisons, `u`, `sgn`, rounding, remainders or
tables with two values at one point, have *states* between which their equations jump. No
step can be solved across a jump, and none is.

1. A device can be evaluated *held*: in the state its memory names, whatever the voltages
   ask for. It reports the state they ask for. Held devices are smooth. A law with several
   comparisons reports the states that it would have as a whole: in
   `v(in) < (v(out) > 2.5 ? 45 : 43) ? 50 : 0` the first one depends on the second.
2. Switches are always held within a step. Behavioral sources are held when a step
   without that fails, or shows a jump larger than a step's error may be: most
   changes of formula are between two that meet, as in a diode written by cases, and
   nobody has to stop for those.
3. If a held device would have to leave its state within the step, the step is solved
   again so that it ends one instant after that moment, and until only rounding is left of the
   correction: a tenth of a tolerance is much more than a waveform moves in an instant, and
   would let the device change its mind. The moment comes from interpolation and is found in one
   or two tries on smooth waveforms. The contract says when a change may be later than that.
4. The step is committed there, in the old state. The change takes the next step, which
   is very short: see the contract. If that makes another device change, another such step
   follows. After that the waveforms start afresh, as after a corner, with `method=trap` after one
   more step of that length in which everything settles. Contract 1 holds at every one of these
   points for the state the devices are in.
5. All devices that ask for another state get it at the same time. A thousand changes in a row
   without progress are a contradiction, as in `y = y > 0.5 ? 0 : 1`. The run stops and names
   the unknown that moves most.

### Folds

A comparator with hysteresis made of `tanh`, or a half bridge whose coil current has just
lost its path, has equations without any jump in them, and yet no solution that continues the
last one. Shorter steps do not help. When the shortest step fails, after each change of state
and at a start with initial conditions, `follow.rs` looks for the state on the other side:

1. Every node gets a capacitance to ground, all equal and vanishing. In a pseudo-time of its
   own the circuit follows `dv/ds = -(sum of the currents that leave the node)`, by backward
   Euler steps under error control. Real charges and fluxes are held, except for what flows in
   the one short step of true time.
2. The way is followed and not only its end sought. Newton's method from the old point might
   land on any solution, also on one that no capacitance would rest at. The sign of the
   determinant tells such a state apart.
3. A source that jumps is turned from its old value to the new one gradually, but faster than
   anything else moves.
4. At rest the capacitances are taken away, and the ordinary test for a time step has the last
   word. Contract 1 holds after a jump as anywhere else. If it finds another state, the way is
   followed once more from the first rest: where one coil takes over the current of another, the
   nodes go to 1e10 V and back, and a rest is only as exact as a small part of its way.
5. A behavioural source that is not held may change its state on the way, as an ideal comparator
   does whose input a start takes across the threshold. But Newton's method looks beyond
   thresholds that the circuit never reaches, and a comparator that has once flipped may hold
   itself. So a change counts only if the source asks for it at the end of the same step with
   every device held. What it moves at once is as much in every shorter step: where the way up to
   it is short, the circuit sets out anew from there. After 16 such changes all devices are held
   until the circuit rests, and change together then.

If nothing has to move, one solution shows it, and nothing is counted. A thousand steps
without rest are the honest stop.

At a start with initial conditions a charge that only conduction can change stays what the
given voltages say, and all others follow from two crossings, one twice as fast as the other,
so that what flows meanwhile is not taken for a jump. The row at 0 is then found from these
charges in rounds: each begins with less by what the one before had too much, and leaves the
part of the error that flows during a crossing. If that is more than a tenth, the crossing is
too long and a shorter one is tried. Longer ones are tried where one has no
end: the first, as with transistors in a run of nanoseconds, or a later one that was too short
for the voltages at which coils exchange their currents. The currents that moving sources drive through capacitors,
and the voltages across coils, come from the slopes of the waves at that moment.

A charge that every crossing moves by as much, however short it is, is not moved by conduction: the
sources force it, as a controlled voltage source does across capacitors whose given voltages
contradict it. It moves in no time through whatever conducts, and a shorter crossing only
raises the voltage that drives it. So it is not held, no node gets back what it was given, and the
charges come from three more arrivals, on a straight line back to time 0 through the last two. The run says that this
charge was not held, and counts it under `unheld`. A charge that leaks faster than the shortest
crossing looks the same and is told with the same words.

A shorter crossing is taken only while its rounds leave less than half of what those of the longer one left, if
that one is within the two tolerances that every jump has. What flows falls with the length of the
crossing, and the rounding of the capacitors' terms rises as it shrinks, up to volts at 1e-22 s. A trial that fails leaves nothing behind, not
even that a careful search has found nothing: a crossing of another length is another problem.

Corners as in `min`, `max`, `abs`, `limit` and continuous tables are no jumps. The error
control deals with them, and with regeneration that is fast but smooth, as in a comparator
of finite gain.

A co-simulation sees none of this. It is offered steps that end where the engine wants
them to, and learns of committed values only.

## From waveforms to numbers

The cards `.meas`, `.print` and `.four` are kept as text in `Circuit::after`, with the
parameters and functions that they name, and their signals are recorded. The engine never
hears of them. After the run `crates/sumac/src/after.rs` works them out, and `report.rs`
turns a finished step into text and JSON. The command, C and Python all take both from
there, so that there is one format and not four.

`sumac-post` does the work and sees results only through two traits: a `Plotted` is a set
of vectors over one scale, a `Scope` finds plots, parameters and functions by name. A signal
is the straight lines through its rows, and every measurement is exact on these lines. That
leaves one error, which belongs to the rows, and which a shorter step makes smaller. Not all
rows are alike: `Plotted::rows` may say of each whether it was solved or lies within a step.
Sums such as `avg` and `integ` take them all, because together they hold what has flowed.
Values, places and tables take the solved ones only, and so do functions such as `vecmax`:
in a row within a step two currents need not add up to the third.

A measurement that finds nothing is a result with a reason in the place of its number. It is
never 0.

## A netlist that gives commands

The reader hands a `.control` block on as lines with their places (`crates/sumac-netlist/src/block.rs`).
`sumac-script` makes statements of them and carries them out. It has the variables, the plots and
the loops, and for everything else it asks a `Host`: run this analysis, replace this value, write this
file. In the library that is `crates/sumac/src/session.rs`, in the tests of the language it is a
stand-in that solves nothing.

A changed value goes the way of `--alter` and of a step: the netlist is worked out anew with the
other number in it. So an analysis after an `alter` gives the bits of a deck in which the number
was typed, and no command can leave the circuit in a state that no deck describes. The cost is that
of a step: the circuit is worked out once for each analysis that follows a change.

Where a block may write is decided in one place, `Session::place`. Nothing in `sumac-script` opens
a file, and nothing in either starts a program. A test looks for that in the source.

## Co-simulation

Digital simulators cannot go back in time, so they are granted time only when the
analog solution is certain to reach it, and see committed values only. Crossings of
logic thresholds are located by shortening the step. Digital outputs drive external
sources through finite ramps. `docs/spec/cosim.md` has the protocol and a proof that
no digital event can land in the analog past.

## GPUs

The processor's double-precision result is the reference. Apple GPUs have no double
precision, and by our estimate emulating it loses to the processor cores (nobody has
measured it yet), so the first GPU target is Linux with native double precision. The device interface is
already a function over flat arrays with deterministic assembly, which is what a GPU
needs. See `docs/spec/gpu-portability.md`.

## Rules for contributors

* A new model must pass `sumac_device::testing::check_batch` at many bias points and
  agree with a reference at identical voltages.
* No fast-math, no unordered floating-point sums. The order of a hash table, an unstable
  sort of equal keys, an address, the clock and the number of threads may decide how fast
  a result comes, never what it is.
* Compute nothing with the mathematics of the system. `x.sin()`, `x.exp()`, `x.powf(y)`,
  `x.powi(3)` and `x.hypot(y)` of an `f64` have other last bits on another system, and
  so has a constant that is written with them. Write `real::sin(x)`, with `sumac_num::real`,
  or code that is generic over `Lane`, whose `exp`, `ln` and `powf` are our own. Where
  both numbers may be zero, write `math::max(x, 0.0)`: `f64::max` leaves the sign open.
  A test names the lines that do otherwise (`crates/sumac/tests/mathematics.rs`).
* A new source, model, parameter, function, method or analysis goes into a deck of
  `tests/bits/decks`, so that the digest covers it. `tests/bits/test_bits.py` names many of
  those that are missing.
* C and C++ that compute are compiled with `-ffp-contract=off` (`cosim/build.py`): on
  arm64 a compiler fuses products and sums unasked, on x86-64 it does not.
* A crate without `unsafe` code says `#![forbid(unsafe_code)]` and keeps it that way.
  New `unsafe` code in the others says beside it why it is sound.
* Do not copy code whose license does not allow it. Learn the behavior, cite the
  paper, write your own.
* Confidential foundry files never enter this repository, its tests or its issue
  tracker.
