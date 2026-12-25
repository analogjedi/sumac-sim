# Sumac architecture

Sumac is a circuit simulator kernel for analog, mixed-signal and switching power
design. It is a library first: a stable C interface, a Python package and a thin
command line sit on top. There is no graphical interface in this repository.

Priorities, in order: correct, robust, fast. A result that is silently wrong is the
worst outcome, so anything not supported is an error that names the culprit. (Output cards
such as `.meas` and unknown `.options` are skipped with a warning.)

## From netlist to waveforms

```
 text ──► Deck ──► Circuit ──► System ──► Simulator ──► waveforms
        read once   flat,      equations   solves them
                    SI units
```

| Crate | Role |
|---|---|
| `sumac-num` | SIMD lanes, automatic derivatives, complex numbers, own `exp` and `ln` |
| `sumac-sparse` | Sparse LU factorization, real and complex |
| `sumac-expr` | Expressions with exact partial derivatives |
| `sumac-circuit` | `Circuit`: flat, evaluated, in SI units. The meeting point of all front ends |
| `sumac-netlist` | SPICE text and process design kits to `Circuit` |
| `sumac-device` | The device interface, `Circuit` to `System`, and checks every model must pass |
| `sumac-models` | Built-in elements and semiconductor models, among the MOSFETs only BSIM3 v3.2, under its own notice |
| `sumac-bsim4` | The BSIM4 v4.5 and v4.6 MOSFET models, under its own notice |
| `sumac-engine` | Operating point, DC sweep, AC, noise, transient |
| `sumac-cosim` | Keeps external digital simulators in step with the engine |
| `sumac` | Convenience layer: run a deck, collect results, write files |
| `sumac-capi`, `python/` | C and Python interfaces |
| `sumac-cli` | The `sumac` command |

`tests/referee` compares Sumac with ngspice and Xyce on real circuits. It is the
judge of both accuracy and speed.

`tests/kit` compares every device of the SkyWater 130 kit with ngspice; its
`kit.md` has the results.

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

A number that is not finite ends in a step that is repeated or in an error that names
the device or the node. It is never a result, and never a panic.

## The engine's contract

1. A point is accepted only if every device was evaluated at exactly that point and the
   currents at every node balance within a tolerance computed from that same evaluation.
   No quantity from another point, such as older derivatives or older currents, may enter
   that balance. One number from other points has a part in the other test, on the size of
   a voltage correction: the voltage it is compared with counts as no smaller than a tenth
   (`REACHED` in `tran.rs`) of the largest value that unknown has had.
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
   the rate of change of a charge. It is the rule and not yet the record: of the 1,706 cases
   in `tests/families`, 374 come back wrong with exit code 0, most of them in currents and
   charges. "Known limits and defects" in [manual.md](manual.md) says which.
4. No stop where ngspice 47 completes at the same `reltol` and default options otherwise, on
   the circuit families in `tests/families`. `expected.txt` there has every case, and what
   ngspice makes of it.
5. Whatever passed before still passes: tests, adapters, known answers, benchmark.

`tests/families/families.py --check sumac` runs the circuits that broke these rules once.

What follows from rule 3:

- **No allowance grows as the step shrinks.** A leftover current is judged as a current,
  against the largest single current at that node in the same evaluation, plus `abstol`.
  The rates of the charges count as currents. Where a source takes the leftover up it is an
  error of that source's current, and the part allowed is `reltol`. "Small as a charge",
  or as a capacitance times a voltage, is no bound: over a step that is short enough, any
  charge is any current. Rounding is not an allowance but arithmetic. It does grow, and the
  shortest step bounds it.
- **Ringing is judged where it shows**, in the rates of the charges. The trapezoidal rule
  can make the current of a capacitor alternate for ever after a jump, a clamp or a short
  step, without a trace in any voltage. Three changes in a row with alternating signs are
  enough to see it, and the rates are then taken from the charges, which are right. The
  error of a step counts the currents of sources, so that what was recorded until then is
  bounded, too.
- **Time has a resolution**, `RESOLUTION` in `time.rs`: 4096 rounding units of the time
  itself, 9e-13 of it. Two times closer than that are one instant, whether they are corners
  of sources, events, the end of the run or a caller's limit, and no step is shorter. In
  the first hundredth of a run an instant is as long as at the end of that hundredth. The
  current of 1 nF across a ramp comes from the difference of two voltages, and at this step
  rounding leaves it right to 1/4096, a quarter of the default `reltol`.
- **Where there is no continuous solution the engine jumps** instead of stopping: at a
  start from given initial conditions, after every event, and at a fold where no step
  however short has a solution. It goes to the state that the same circuit would reach with
  a vanishing capacitance from every node to ground, while charges and fluxes are held. If
  nothing comes to rest there, that is an honest stop that names the node. Every such jump
  is counted in the statistics (`jumps`), and the first one in a run gives a warning with
  the node and the time. [Folds](#folds) says how it is done.
- **With `uic` the row at time 0 is the state just after it**, found in the same way from
  the values given. Where they contradict the sources, the sources win, charge moves in no
  time, and one warning names the elements.

A netlist may name environment variables in the paths of the files it includes. That is a
feature for users, not a switch for developers: no environment variable changes what the
engine computes.

A row of `expected.txt` that says `stop` for Sumac where ngspice has a result breaks rule 4,
and one that says `WRONG` breaks rule 3. Each such row is a known defect that is not fixed
yet, and the check counts them. It fails when a row gets worse and says so when one gets
better. That speaks for the circuits in the families and no others. Two limits are known:

- A comparator without any delay that drives transistors chatters where its own edge couples
  back to its input. The engine follows every one of these edges (`sky`, about 580 in 2 ns),
  because the circuit has them. ngspice's default step passes over them.
- A circuit without an operating point stops at once with a message that says so, and has to
  be started with `uic`.

## Determinism

Each device writes to fixed places in shared output arrays. Each matrix entry and
each equation has a list of places to add up, always in the same order. The result
is bit-identical for any number of threads, and each sum has one writer, so there is
nothing to lock.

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
be judged by the derivatives only if they were taken at the same point.

Junctions limit how far one iteration may take them up their exponential, each by its
own `n kT/q`.

## Transient analysis

A step is **proposed**, may be inspected, and is then **committed** or replaced by a
shorter proposal. Nothing of a proposal is visible until it is committed.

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
3. Evaluate the devices again at the corrected point, values only, and iterate. A point
   is accepted if, evaluated there,
   * the correction still asked for is at most a tenth of the tolerance and 1e-4 of the
     value, by derivatives that are new or have just predicted a correction, or the
     change since the committed point, to within half of it. (The value counts as no
     smaller than a tenth of the largest that the unknown has had. This is the only
     number from other points, and it never excuses a current.) And
   * at every node the current left over is at most `7 reltol` of the largest current
     there, 5 % at most, plus `abstol` and rounding. A constant resistance inside a device
     hands it on to the node outside. Where a voltage source holds the node, the source's
     current takes it up, exactly. What is judged there is that current: the correction it
     still asks for, once the charges have moved to where they are kept, is at most
     `reltol` of it, and less where the derivatives behind it are old and in doubt.

   The correction is not added: the result is the point where the devices were evaluated.
   Linear circuits are the exception, being solved exactly.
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
   for lengths in between.
7. Correct the charges, not the voltages, for what was left over, so that nothing adds up
   over many steps. The correction is taken as a whole: changed at single nodes, it would
   leave the plates of a capacitor with different charges.

After the step the rates of the charges are looked at for ringing. If four in a row show
it, they are replaced by the slopes of the parabola through the last three charges.

Unknowns inside devices are eliminated before the matrix is factored, exactly.

Steps end at corners of source waveforms. Expressions that contain the time are bounded
over the coming step by interval arithmetic, so that no pulse passes unseen between two
points. The first step after a corner is an L-stable Runge-Kutta step of two stages with
an error estimate; then trapezoidal or second-order Gear integration takes over.

`.options method=` chooses the formula: `trap`, the trapezoidal rule, is the default;
`gear` stands for backward differences of second order, which do not ring and are less
accurate; `trbdf2` takes two stages in every step, does not ring and is as accurate as
`trap` for about twice the work.

### Jumps

Switches, and behavioral sources with comparisons, `u`, `sgn`, rounding, remainders or
tables with two values at one point, have *states* between which their equations jump. No
step can be solved across a jump, and none is.

1. A device can be evaluated *held*: in the state its memory names, whatever the voltages
   ask for. It reports the state they ask for. Held devices are smooth.
2. Switches are always held within a step. Behavioral sources are held when a step
   without that fails, or shows a jump larger than a step's error may be: most
   changes of formula are between two that meet, as in a diode written by cases, and
   nobody has to stop for those.
3. If a held device would have to leave its state within the step, the step is solved
   again so that it ends just after that moment. The lateness allowed is the time in
   which no unknown moves by more than its tolerance. The moment comes from interpolation
   and is found in one or two tries on smooth waveforms.
4. The step is committed there, in the old state. The change takes the next step, which
   is very short, a millionth of the longest one. If that makes another device change,
   another such step follows. After that the waveforms start afresh, as after a corner.
   Contract 1 holds at every one of these points for the state the devices are in.
5. A thousand changes in a row without progress are a contradiction, as in
   `y = y > 0.5 ? 0 : 1`. The run stops and names the unknown that moves most.

### Folds

A comparator with hysteresis made of `tanh`, or a half bridge whose coil current has just
lost its path, has equations without any jump in them, and yet no solution that continues the
last one. Shorter steps do not help. When a step fails down to a millionth of the longest one,
and after each event and at a start with `uic`, `follow.rs` looks for the state on the other
side:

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
   word. Contract 1 holds after a jump as anywhere else.

If nothing has to move, one solution shows it, and nothing is counted. A thousand steps
without rest are the honest stop.

At a start with `uic` this is done for two lengths of the first step, and the values at time 0
follow by extrapolation, so that no charge that flowed in between is left in the row at 0.

Corners as in `min`, `max`, `abs`, `limit` and continuous tables are no jumps. The error
control deals with them, and with regeneration that is fast but smooth, as in a comparator
of finite gain.

A co-simulation sees none of this. It is offered steps that end where the engine wants
them to, and learns of committed values only.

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
* No fast-math, no unordered floating-point sums.
* A crate without `unsafe` code says `#![forbid(unsafe_code)]` and keeps it that way.
  New `unsafe` code in the others says beside it why it is sound.
* Do not copy code whose license does not allow it. Learn the behavior, cite the
  paper, write your own.
* Confidential foundry files never enter this repository, its tests or its issue
  tracker.
