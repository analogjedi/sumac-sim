# Numeric modes and presets

Two options select how Sumac trades strict cross-platform bit identity and per-step
projection work in transient analysis:

* `numeric` (`strict` or `certified`) selects arithmetic determinism rules.
  **In this version `--numeric=certified` runs the `strict` path unchanged**, prints a
  one-line warning, and records `"numeric":"strict","numeric_asked":"certified"` in
  `--stats`.
* `preset` (`golden`, `accurate` or `fast`) selects whether trapezoidal transient steps
  perform four-solve third-order endpoint projection (`drawn`) and sub-step charge-row
  reconstruction on every step or only across fast events and watched high-Q resonances.
  **In this version `--preset=accurate` runs the `golden` path unchanged**, prints a
  one-line warning, and records `"preset":"golden","preset_asked":"accurate"` in
  `--stats`.

The defaults are `--numeric=strict` and `--preset=golden`. With neither given, every
step, row, message and bit of the results is the same as with both written out, held to the 48-circuit and
4-kit-circuit digests of `tests/bits`.

```sh
sumac run buck.cir
sumac run buck.cir --numeric strict --preset golden
sumac run buck.cir --preset fast --stats buck.json
```

## When not to use `--preset=fast`

**`fast` is a preview.** You have to ask for it, its results may change from one version to the next, and
the list below is part of it: read it before you trust a number from this mode. The default is `golden`.

`fast` takes plain second-order trapezoidal steps where a circuit runs smoothly, and the
default's third-order [drawn steps](architecture.md#drawn-steps) in bursts where something
happens: after source corners, jumps and switch events, when a coil runs out or rings, and
while a resonance with `Q >= 2.5` is being watched. It prints a warning on every transient run. At
the same `reltol` it is better than ngspice 47 as a rule, and less accurate than `golden`.

On 657 random circuits of 32 kinds, a voltage, a frequency or a delay was off by more than
3 %, 1 % or 0.3 % at `reltol` 1e-2, 1e-3 or 1e-4 in this many:

| `reltol` | `fast` | `golden` | ngspice 47 | `fast` off and ngspice not |
| --- | ---: | ---: | ---: | ---: |
| 1e-2 | 31 | 13 | 251 | 3 |
| 1e-3 | 43 | 22 | 241 | 5 |
| 1e-4 | 40 | 7 | 224 | 1 |

**Use `golden` for these.** Numbers are at 1e-3 unless they say otherwise.

* **The frequency of an oscillator.** An LC oscillator whose steps are all drawn (`drawn`
  equals `accepted` in `--stats`) is as good as in `golden`, within 18 to 26 ppm on 18 of
  them. But the watch can let go of one that has settled. The period is then up to 0.2 %
  long: 2 of 8 cross-coupled pairs at 1e-3 and 4 of 8 at 1e-4. No phase lag is reported in
  that case, so a run without `fast_oscillator_phase_rad` may have one. Colpitts
  oscillators are 0.25 to 0.4 % slow. Ring and relaxation oscillators and all runs with
  `stability=0` are not watched.
* **The amplitude of a Colpitts oscillator at 1e-2.** 7 of 21 were more than 3 % off, by up
  to 4 % (`golden` none, ngspice 10). At 1e-3 and 1e-4 it is 1 of 21 each.
* **Class E stages and tanks that a switch strikes and a diode clips.** Of 21 class E
  stages 1, 11 and 18 were off at 1e-2, 1e-3 and 1e-4 (ngspice 7, 13 and 20, `golden`
  none), mostly by little. Of 21 such tanks it was 8, 10 and 9 (ngspice 9, 14 and 18,
  `golden` 0, 4 and 0), by up to 14 % in amplitude.
* **The peak voltage of a switch after the reverse recovery of a diode.** In 8 of 21 half
  bridges it was 1.3 to 5 % off (`golden` 5 of 21, ngspice 13). Discontinuous flybacks
  are hard on all three: 8 of 12 off in a peak (`golden` 5, ngspice 10).
* **The supply charge of logic that a sine drives.** Without corners there are no bursts.
  Over the whole run it was typically 1.5 % off, where `golden` is 0.5 % and ngspice 1.2 %
  off. Logic with clock edges is not affected.
* **The charge of a rectifier with a capacitor behind it, on a sine.** Per period 22 of 80 were
  more than 1 % off, the worst by 8 % (`golden` 11, ngspice 15), and over the whole run 2 of
  80 (`golden` none, ngspice 1). At 1e-2 it was 41 per period and 11 over the run. At 1e-4
  the charge per period of one floating mains bridge in ten was 0.3 to 1 % off (9 of 90),
  where ngspice and `golden` were within 0.3 % on all 30 circuits they were run on.
* **Input current and efficiency of converters whose input filter or leakage rings.** The
  output voltage is good, the efficiency is not. More than 1 % off, and the worst:

  | 15 circuits each | `reltol` | `fast` | `golden` | ngspice 47 |
  | --- | --- | ---: | ---: | ---: |
  | Bucks, 0.2 to 20 nH and 1 uF undamped at the input | 1e-2 | 7, 24 % | 1, 2.7 % | 8, 27 % |
  | | 1e-3 | 8, 23 % | 0, 0.7 % | 6, 27 % |
  | | 1e-4 | 6, 3.6 % | 0, 0.6 % | 6, 24 % |
  | Flybacks | 1e-2 | 3, 14 % | 0, 0.3 % | 14, 150 % |
  | | 1e-3 | 3, 6.5 % | 0, 0.2 % | 6, 28 % |
  | | 1e-4 | 1, 1.1 % | 0, 0.2 % | 3, 17 % |

  Of 43 other flybacks it was 9 at 1e-3, the worst by 10 % (`golden` 1, ngspice 25). Of 50
  resonant converters 25, 17 and 3 were more than 1 % off at 1e-2, 1e-3 and 1e-4 (`golden` 19, 5
  and 0, ngspice 42, 28 and 15), at 1e-3 the worst by 7 %.

  At 1e-3 the mean output was within 0.11 % in the bucks, 0.2 % in the resonant converters
  and 1.2 % in the first 15 flybacks. A
  longest step of 1/400 of the period mended two bucks of the three tried, and not the flyback.
* **The ripple behind a three-phase rectifier.** It scatters by up to 0.8 % of itself at 1e-3 and at 1e-4 on ten
  copies of one circuit with slightly other parts (`golden` 0.14 %). The mean voltage is right.
* **Input current and efficiency in discontinuous conduction, at 1e-2.** Of 80 converters 5
  drew a charge more than 1 % off, the worst by 3 % (`golden` none, ngspice 31). At 1e-3 all
  were within 0.5 %, if nothing rang at their input.
* **Source currents at one instant, RMS currents and switching energies.** See
  [source currents](#source-currents-and-charges-in-fast).
* **A clamp 10 to 100 times as steep as a diode, driven by current sources alone.** Where it
  lets go its node can start about 10 % too low. Of 200 random circuits `fast` was wrong in
  141 at 1e-2 and 45 at 1e-3 (ngspice in 146 and 157). `golden` has the error, too: see
  [where to be careful](manual.md#where-to-be-careful). At 1e-4 all of 21 variants were right.
* **Latches near their balance, and decision times.**

**Where `fast` does not pay.** What a diode leaves ringing in a leakage or a line inductance is
drawn until it has died away, as in `golden`. Such circuits gain little, and a few cost much
more. Instructions of random circuits against `golden`: the mean, the share that took more
than 1.5 times as many, and the worst.

| Circuits | Number | 1e-2 | 1e-3 | 1e-4 |
| --- | ---: | ---: | ---: | ---: |
| Rectifiers behind a choke | 877; 200 at 1e-4 | 1.08, 4 %, **17** | 1.12, 3 %, **35** | 0.99, 1 %, 2.7 |
| Flybacks, `k` of 0.95 to 0.9999 | 100 | 0.90, 6 %, 1.9 | 0.89, 2 %, 1.7 | 0.87, 0, 1.2 |
| Resonant converters | 100 | 1.04, 0, 1.5 | 1.02, 0, 1.3 | 1.03, 0, 1.5 |
| Bridges on a floating mains source | 50 | 0.99, 0, 1.3 | 0.99, 0, 1.1 | 0.98, 0, 1.1 |
| Bipolar multivibrators | 60 | 0.84, 0, 1.0 | 1.00, 0, 1.1 | 0.98, 0, 1.2 |
| `three-phase` in `tests/power` | 1 | 1.2 | 1.8 | 1.2 |
| `flyback-mains` in `tests/power` | 1 | 1.2 | 1.0 | 1.2 |

Of the 877 rectifiers 9 took more than 3 times as many at 1e-3 and 5 at 1e-2. At 1e-4 one
with a choke at its output, which is not in the table, took 71 times as many. In the four
worst that we looked into, the watch on resonances held nearly every step short. `golden`
has the same watch and falls into the same hole about as often, up to 20 times as dear as
`fast`, but on other circuits: 2 % more or less of `L` and `C` decide. Where `fast` seems
slow, compare `accepted` in `--stats` with a run in `golden`.
Tanks that are watched from end to end cost the same in both, and so does what rings between the pulses of
a converter in burst mode: one took 17 % more solutions than `fast` would need without the watch.

**Where it fits.** Switched capacitors, SAR converters, the voltages of bucks, charge pumps,
LDOs, bandgaps and clocked logic, where you read voltages and the charge of a supply over the whole run. On
the nine benchmarks ([What it costs](manual.md#what-it-costs)) `fast` takes 0.77 to 0.98 of
`golden`'s instructions at 1e-2 (geometric mean 0.86), 0.77 to 0.97 at 1e-3 (0.85) and 0.49
to 0.97 at 1e-4 (0.74), with voltages and times within 0.29 % of tight runs at 1e-3
(`golden` 0.14 %). On the circuits of `tests/power` the mean is 0.82, 0.84 and 0.83
at the three. These are instructions of the whole program, reading the netlist included.

## What holds in every mode, and what `fast` trades away

In the default mode (`preset=golden`), Sumac enforces
[The engine's contract](architecture.md#the-engines-contract) (*"Right, or an honest
stop. Never a wrong waveform with exit code 0"*), with known limits recorded in
`tests/families/expected.txt` and `tests/power/expected.txt`.

Under `preset=fast`, point acceptance, event location, post-event drawn bursts and
runaway stopping stay in force:

* **Binary64 point acceptance (`Stepper::accepts` in `tran/point.rs`).** Every accepted
  point evaluates all nonlinear devices in binary64, checks Newton's remaining update
  and voltage-space second-correction support on undeclared nonlinear laws (`offset`),
  verifies nodal KCL balance across every node, and checks voltage-source currents
  (`sources_settled`).
* **Corners, jumps, state changes and coil reflections.** Source corners,
  time-expression look-ahead, switch/comparator event location (`events_not_located`,
  `blind_first_steps`), discontinuous jump solving with held charges and fluxes, and
  drawn post-event bursts (with `AFTER` and `WITHIN` rows) after corners, jumps, switch
  transitions, two refusals and single coil flux-rate reflections (`coilstop`,
  `rc_switch`, `buck`, `dcm_buck`) remain active.
* **Stability watch and regenerative growth.** Pivot-sign screening, stability-watch
  questions (`rest/watch.rs`) using the exact plain-trapezoidal bilinear growth limit
  (with `WITHIN` rows preserved while `fast_draws` draws high-Q modes, `dickson_tank`),
  and positive-real step taming (`growth`) remain active under `stability`.
* **Deterministic runaway stopping.** Point, sample and pace bounds (`runaway` in
  `crates/sumac/src/run.rs`) stop non-terminating runs independent of machine load.

What `preset=fast` trades away on smooth undrawn stretches — third-order smooth accuracy,
continuous single-step projection of smooth nonlinear capacitance currents, sixth-order
class-C or low-Q oscillator phase fidelity, and sub-step `WITHIN` rows away from bursts
and watched resonances — is always announced by one warning on standard error (and in
host `warnings` lists) and recorded in `tests/families/expected-fast.txt` and
`tests/power/expected-fast.txt`, checked by `tools/check` alongside `ngspice 47`'s
outcome at the same `reltol`.

## Numeric modes

### `--numeric=strict`

The default. The same commit, netlist and options give identical results, bit for bit,
on macOS on arm64, Linux on arm64 and Linux on x86-64 (including the software-FMA build
for AVX-only processors), with any thread count from `1` to `256`.

Results are the names, axes and values of the plots and what Sumac computes from them
(excluding raw-file `Date:` lines and wall-clock durations). The rules are those of
[Determinism](architecture.md#determinism): `sumac_num::real` and `Lane` functions,
`sumac_num::math::fma`, fixed summation order, and `usual_rounding` hardware checks.
Because `rest/watch.rs` triggers stability questions from a weighted counter of
evaluations, factorizations and linear solves, any `strict` optimization that spares
work must still credit that schedule counter identically (as `kept_slopes` does) while
reporting actual work in `--stats`.

### `--numeric=certified`

**In this version `--numeric=certified` runs the `strict` path unchanged, prints
`warning: numeric=certified runs the strict path in this version`, and writes
`"numeric":"strict","numeric_asked":"certified"` in `--stats`.**

The option name and C/Python constants (`SUMAC_NUMERIC_CERTIFIED`,
`sumac.NUMERIC_CERTIFIED`) are defined now so callers do not break when hardware-native
and bounded-shortcut paths land under `certified`. When `certified` becomes a separate
execution path, it will require same-machine, same-binary, same-thread-count bit
repeatability while permitting hardware FMA/SIMD rounding, evaluation skipping under a
verified exponential bend bound, and binary32-preconditioned linear solves refined in
binary64 to `verify.rs`'s equation-by-equation residual bound, keeping binary64 charges,
nodal KCL balances and `Stepper::accepts` unchanged.

## Transient presets

The three presets apply to `method=trap` (the default). `method=gear` and
`method=trbdf2` never draw steps or insert `WITHIN` rows, and never run `SourceTracker`;
combining `preset=fast` with `method=gear` or `method=trbdf2` changes no byte of the run,
prints `preset=fast has no effect with method=gear` (or `method=trbdf2`), and records
`"preset":"golden","preset_asked":"fast"` in `--stats`. Similarly, a circuit whose
capacitance depends explicitly on `time` (`q = f(time)`) is undrawn even in `golden`,
and `golden` keeps its own watch schedule and bytes on those circuits (`time_charge_osc`
in `tests/bits`).

### `--preset=golden`

The default: [the drawn step](architecture.md#drawn-steps) and
[the rows](architecture.md#rows) of `method=trap`.

Writing the circuit equations as `F(x, t) + dQ(x)/dt = 0` with Jacobians `G` and `C`,
step `h`, mean charge slope `D = (Q_1 - Q_0) / h`, trapezoidal rates `r`, source
time-slopes `w`, and step matrix `A = G + 2 C / h`, drawing an interior step uses four
linear solves with `A` (`tran/drawn.rs`) for endpoint slopes `p`, rate-manifold shift
`z`, three-rate divided difference `v` (`third`), and pullback `y` (`over`). Moving the
end by `z - y` projects fast settling modes (`tau << h`) to rest in one step, cancels
the `O(h^3)` smooth truncation error (third-order global accuracy and sixth-order
`0.0119 (w h)^6` per-step amplitude loss on oscillations), and detects sub-step source
current breaks via `u = z + h^2 v / 4` (`Breaks`). Emitted output includes `POINT` rows,
`AFTER` rows at current jumps, and `WITHIN` charge-turn rows whenever straight lines
between points would miss more than `reltol` of a recorded source's charge over roughly
64 steps (`Account`).

### `--preset=accurate`

**In this version `--preset=accurate` runs the `golden` path unchanged, prints
`warning: preset=accurate runs the golden path in this version`, and writes
`"preset":"golden","preset_asked":"accurate"` in `--stats`.**

The name (`SUMAC_PRESET_ACCURATE`, `sumac.PRESET_ACCURATE`) is reserved for sparing
projection work only when state movement, source-current movement (in `amps` scales) and
the divided-difference right-hand side of `third` (`v`) are provably below a fraction of
`SETTLED` tolerances — because small `p` and `z` alone do not bound `third` (for
`C_0 = 1 nF`, `h = 100 ns` and rate history `1 mA, 0, 0` with zero drive slope,
`p = z = 0` while `y = h I_0 / (44 C_0) = 2.27 mV`).

### `--preset=fast`

On circuits with capacitive or inductive storage and time-invariant charge laws, `fast`
draws steps and emits `AFTER`/`WITHIN` rows only where fast transients or watched high-Q
resonances require them, and runs plain second-order trapezoidal steps without the four
`drawn` solves (`p`, `z`, `third`, `y`) or `WITHIN` rows on smooth stretches in between:

* **Drawn bursts after events and coil reflections.** `fast` enters a drawn burst
  (`fast_burst`) at `t = 0`, at every source corner, discontinuous jump, device state
  change, or pair of consecutive step refusals, and whenever an accepted undrawn
  trapezoidal attempt reverses a coil's flux rate in a single step (`rate_reflected` in
  `tran.rs`, preventing false `v(x) > Vi` reflections when a discontinuous-conduction
  coil runs out into an open diode and switch with `L / roff << h`, also where the step
  before has ended while the diode let go). Each burst step uses
  `draw_first` / `drawn` and `tran/rows.rs` (`AFTER` rows at corner `C dV/dt` jumps and
  inductive jump impulses, plus `WITHIN` charge-turn rows), and exits onto plain
  trapezoidal steps once the step is `quiet` (`since >= 2`) or two multi-point drawn
  steps pass with zero refusals, unchanged device memory, and no remaining boundary-layer
  spike (`|z - y| > 0.3 |x_1 - x_0|` above tolerance in `fast_spike_active`). Purely
  algebraic circuits, in which nothing can store charge or flux, never enter drawn bursts.
* **Coils that ring.** A diode that lets go has no corner, and plain trapezoidal steps do not
  damp what it leaves ringing in a leakage or a line inductance: the error estimate then
  follows it to the end of the run. Where the voltage of a coil turns round three times in
  undrawn steps, each time after about as many steps as a ring takes that the error
  estimate follows, `fast` draws until the step has become eight times as long (`ringing`
  and `damps` in `tran.rs`). A few drawn steps in between do not end the count. Where drawing does not make the steps longer, it
  stops after 32 to 512 steps and waits four times as long before it tries again.
* **Watched high-Q oscillations, ringing and growth.** While `Watch` tracks a high-Q
  oscillating mode (`im > 0`, `|re| <= 0.2 im`), `fast_draws` keeps `drawn` and `WITHIN`
  rows active (`dickson_tank`). On undrawn stretches, four-rate alternating-sign
  detection (`RINGS` in `tran.rs`) resets ringing trapezoidal charge rates from the
  parabola through the last three charges; positive real exponential growth (`s > 0`) is
  held to `s h <= 2 followed_fast_trap(reltol) = 2 sqrt(9 reltol)` (`growth`); and
  growing oscillations `s = rate + j w` are held by `rest/watch.rs` to
  `w h <= 2 sqrt(GROWTH / (1 - GROWTH))` (`0.2857 rad` for `GROWTH = 0.02`, matching
  the exact bilinear modulus `|(1 + s h / 2) / (1 - s h / 2)|`).
* **What changes on smooth undrawn stretches.** Interior undrawn steps are second-order
  (`-h^3 x''' / 12` local error), non-coil fast modes (`tau << h`) excited smoothly
  without a corner or switch event reflect with `(1 - h / (2 tau)) / (1 + h / (2 tau))`
  until the four-rate guard resets rates, and undrawn oscillating modes lag phase by
  `w h - 2 atan(w h / 2)` per step.

## Source currents and charges in `fast`

Write `Q_0, Q_1` for node charges at the ends of an undrawn trapezoidal step `h` and
`r_0, r_1` for their rates.

### 1. Whole-run charge vs instantaneous current, RMS current and energy

On an uninterrupted undrawn trapezoidal step across a voltage-source cut,
`r_1 = 2 (Q_1 - Q_0) / h - r_0`, so `(h / 2) (r_0 + r_1) = Q_1 - Q_0`. Together with
drawn bursts and `AFTER`/`WITHIN` rows across corners and switch closures, whole-run
supply charge is usually close on switched-RC and converter decks (`rc_switch`, `buck`,
`dickson_tank`, `dcm_buck`), but nothing guarantees it: see
[above](#when-not-to-use---presetfast) for sine-driven logic, rectifiers and light loads.
Rows between the ends of undrawn steps would not help, because the charge that such a step
moves is already what the straight line gives. And:

1. **Instantaneous current, RMS current and switching energy are not held.** Across
   undrawn steps, any residual capacitive rate offset `d_0 = r_0 - q'(t_0)` alternates
   as `(-1)^k d_0`, and narrow sub-step current shapes are replaced by fewer straight
   segments. The RMS current of a half-wave rectifier was up to 3.9 % off at 1e-3
   (`golden` 1.9 %, ngspice 4.1 %). Use `golden` (or set `TMAX` shorter than the edge)
   whenever instantaneous source current, RMS current or switching loss is measured.
2. **`q_mismatch_c` is an internal trajectory accounting residual, not a correction.**
   `SourceGraph` cuts only at nodes tied directly by voltage-imposing sources; any
   resistor, switch or transistor channel in series lies inside the conductive cut term
   `F`. Adding `q_mismatch_c` to `charge_c` therefore recovers only the single-trajectory
   rate-restart residual at the cut boundary, **not** the true physical charge error
   (across `71` tested switching runs, `charge_c + q_mismatch_c` was closer to tight
   reference truth on `20` and worse on `51`).
3. **`undrawn_bound_c` is a diagnostic monotone-step variation sum, not an error bound.**
   `undrawn_bound_c = sum_{undrawn steps} (h / 2) |F_1 - F_0| + |q_mismatch_c|` measures
   how much conductive cut current varied across undrawn steps on this trajectory under a
   monotone-step assumption. On multi-cycle converters it grows with total switched
   current swing, while on non-monotone sub-step pulses or unprojected nonlinear
   capacitance swings the true error against a tight reference can exceed
   `undrawn_bound_c` by up to `10^4` times.

### 2. What `--stats` and warnings report

1. **Row marks (`Plot::marks`, `sumac_result_marks`, `sumac_chunk`).**
   `fast` emits `SUMAC_ROW_POINT` (`0`) on every solved step, plus `SUMAC_ROW_AFTER`
   (`1`) and `SUMAC_ROW_WITHIN` (`2`) on drawn burst steps, jumps and watched high-Q
   drawn steps (never on undrawn smooth steps).
2. **Statistics (`--stats FILE`, `sumac_result_stats_json`, `Result.stats`).**
   `SourceTracker` runs strictly when `preset=fast` and `method=trap` (adding zero work
   under `golden`, `gear` or `trbdf2`). Every transient report in `analyses` records what
   actually ran (`"numeric"` and `"preset"`), `"numeric_asked"` or `"preset_asked"` when
   the requested value differed, `"drawn"` (number of drawn steps), `"undrawn_sources"`
   (`true` when at least one recorded source current had `undrawn_steps > 0`, even if
   `fast_draws` also drew part of the run), `"fast_oscillator_phase_rad"` accumulated
   strictly over undrawn steps while `Watch` tracked an oscillating mode, and
   `"source_charges"` for whole runs (`sumac run`, `Design::run`, `sumac_circuit_run`,
   `sumac_circuit_simulate`) that record at least one source current:

   ```json
   {
     "type": "tran",
     "numeric": "strict",
     "preset": "fast",
     "drawn": 62,
     "undrawn_sources": true,
     "fast_oscillator_phase_rad": 0.642,
     "source_charges": {
       "i(vdd)": {
         "charge_c": -1.24e-6,
         "q_mismatch_c": 1.2e-11,
         "undrawn_bound_c": 4.1e-7
       }
     }
   }
   ```

   * `charge_c` is the area under the straight lines through all emitted rows (honoring
     `--points-only` and `.tran` `TSTART > 0`).
   * `q_mismatch_c` and `undrawn_bound_c` are the single-trajectory cut-restart residual
     and monotone-step variation sum of the recorded window. The residual also contains what
     `AFTER` and `WITHIN` rows have already put right, so it may be many times the error
     of `charge_c`, or a fraction of it.
   * **When bounds are `null`.** Whenever no undrawn step was measured — in `golden`
     (with or without `--points-only`), under `method=gear` or `method=trbdf2`, when
     every recorded step of a `fast` run was drawn, or when a voltage source lies in a
     loop of non-steady current unknowns (such as parallel voltage sources or across a
     `k = 1` ideal-transformer winding) — both `q_mismatch_c` and `undrawn_bound_c` are
     `null`, never `0.0`.
   * **Which recorded signals appear in `source_charges` (`signals.rs`,
     `source_charges.rs`).** Voltage-imposing branch currents (`V`, `E`, `H`, behavioral
     `V`, and `0 V` ammeter sources inserted for `.save i(...)` or `.save @b[i]`) are
     classified in one linear-time `O(N + E)` bridge pass into ground-tree cuts,
     floating bridges (accumulating both sides independently across the full run and
     taking the smaller full-run variation sum), or loops (`null`). Direct
     device-current saves on behavioral current sources (`Save::Internal(b, "i")`) are
     tracked directly with `F = I`, `r = 0`.
   * **Stepping hosts (`Simulation`, `sumac_sim`).** A program that steps a transient
     analysis by hand does not produce `Result` statistics or `source_charges`; it
     receives the `preset=fast` warning (updated with `"watched oscillation phase lag up
     to ... rad (... cycles)"` when present) through `Simulation::warnings` /
     `sumac_sim_warning`.
3. **Transient warning.** Every transient run with `preset=fast` and `method=trap` prints
   one warning: plain second-order steps on smooth stretches, the lag of oscillators (with
   `"watched oscillation phase lag up to ... rad (... cycles)"` where `Watch` has measured
   one on undrawn steps), and that source currents may be off while their charge over the
   run is usually close, but not guaranteed. It does not say when a run is slower than in
   `golden`.

## Option names and precedence

No environment variable selects a numeric mode or preset. Names ignore ASCII case
everywhere (`fast`, `FAST`, `Fast`):

* **Command line (`crates/sumac-cli/src/main.rs`).**
  `--numeric strict|certified` (`--numeric=...`) and `--preset golden|accurate|fast`
  (`--preset=...`). Unknown or missing values exit with code `2`. The last flag on the
  command line wins and overrides `.options` cards in the netlist.
* **Netlist `.options` (`crates/sumac-netlist/src/options.rs`, `controls.rs`).**
  `.options numeric=strict|certified preset=golden|accurate|fast`. Duplicate cards warn
  naming both locations (last plain card wins); typos suggest the closest valid name;
  comma-separated lists such as `.options preset=fast,golden` are refused.
* **`.control` blocks (`crates/sumac/src/session.rs`).**
  `option numeric=strict|certified` and `option preset=golden|accurate|fast` apply to
  all subsequent `run` and `tran` commands in the block (overriding command-line flags
  until `reset`), and each analysis records its own mode in `--stats`.
* **Rust and C (`crates/sumac-circuit`, `crates/sumac/src/design.rs`,
  `crates/sumac-capi/include/sumac.h`, C interface `0.7`).**
  `Design::set_option` and `sumac_circuit_set_option` take `"numeric"`
  (`SUMAC_NUMERIC_STRICT = 0`, `SUMAC_NUMERIC_CERTIFIED = 1`) and `"preset"`
  (`SUMAC_PRESET_GOLDEN = 0`, `SUMAC_PRESET_ACCURATE = 1`, `SUMAC_PRESET_FAST = 2`).
* **Python (`python/sumac/_circuit.py`).**
  `sumac.load(..., numeric="strict", preset="fast")`, `sumac.loads(...)` and
  `Circuit.option("preset", "fast")` accept case-insensitive strings or integer
  constants (`NUMERIC_*`, `PRESET_*`), and raise `TypeError` for `None` or when a `bool`
  is passed for `"numeric"` or `"preset"` (boolean values for other options such as
  `stability=False` remain accepted).

## How these modes are tested

* **Default invariance.** `tests/bits` checks the 48-deck digest (including
  `time_charge_osc.cir` with `q = f(time)` beside a growing tank) and the 4-deck SKY130
  kit digest. Automated tests in `crates/sumac/tests/modes.rs`,
  `crates/sumac-cli/tests/cli.rs`, `crates/sumac-capi/tests/program.c` and
  `python/tests/test_sumac.py` verify byte-for-bit raw-file equality (ignoring `Date:`)
  and identical `Watch` question counts across default, `strict`+`golden`, `certified`
  and `accurate`.
* **Mechanism and bound tests.** Unit and integration tests cover the exact bilinear
  growth ceiling `Watch::longest`, four-class linear-time `SourceGraph` classification,
  `SourceTracker` `go_back` and `discard` rollbacks, `TSTART > 0` and mid-step host
  start alignment, `--points-only` and `gear`/`trbdf2` `null` bounds, stepping-host
  warnings (`Simulation` and `sumac_sim`), `.control` `option preset=fast`,
  `gear`/`trbdf2` no-effect warnings, Python `stability=False` vs boolean `preset`
  rejection, undrawn smooth rate alternation, `coilstop`, regenerative `growth`,
  `offset` steep clamps, switched-RC whole-run charge (`rc_switch`), watched tank +
  Dickson pump `WITHIN` rows (`dickson_tank`), discontinuous-conduction buck peak
  clamping (`dcm_buck`), drawn bursts where no source holds a node (`pulsed_tank`,
  `mains_bridge`), a resonant converter whose leakage rings, and the steps and solves that
  `golden` took before there was a `fast`.
* **Torture families and power converters (`tools/check`).** `tools/check` runs
  `tests/families/families.py` against `tests/families/expected-fast.txt` and
  `tests/power/power.py` against `tests/power/expected-fast.txt` under `--preset fast`,
  failing on any regression against the recorded table. Across all `1,798` settings (`72`
  families) in `tests/families`, `fast` gets `1,659` `right`, `28` `stop` and `111` `WRONG`
  on an Apple M3 Max (the recorded table still allows it five more)
  (`golden`: `1,716` `right`, `28` `stop`, `54` `WRONG`; `ngspice 47`: `894` `right`, `68`
  `stop`, `836` `WRONG`). All differences between `golden` and `fast` (`58` settings moving
  from `right` to `WRONG` and `1` in `offset` from `WRONG` to `right`) lie in the `10`
  families below:

  | Family | Settings | `golden` `right` | `fast` `right` | `ngspice 47` `right` | What moves in `fast` |
  | --- | ---: | ---: | ---: | ---: | --- |
  | `current` | 27 | 27 | 17 | 0 | Rail source current `i(vr)` behind a clamp on undrawn stretches |
  | `sky` | 18 | 18 | 14 | 0 | Rail/supply currents `i(vr)`, `i(vdd)` across smooth CMOS transitions |
  | `sliver` | 78 | 78 | 76 | 73 | `1`-point backward-Euler `~8e-18 s` corner-sliver step on `i(vclk)` (`6 uA`) |
  | `coils` | 24 | 24 | 22 | 0 | Tail of `1.9 MV` open-switch decay (`23` and `38 reltol` of `12 V`, limit `20`) |
  | `pump` | 36 | 36 | 35 | 8 | One `1e-3` setting where smooth diode conduction omits `WITHIN` turns |
  | `unseen` | 24 | 24 | 2 | 4 | Sub-microvolt capacitive current pulse `i(v1)` without corner or switch |
  | `offset` | 64 | 62 | 62 | 11 | `n=1 inside 0.1A 0.001` avoids `8.01 V` (`8.00 V` limit) row `1 ps` after release; with an unrelated RC in the circuit one row, `5 ps` after the clamp has let go, is `43.5 V` off; `0.26 mV inside 0.1A` starts `38 V` too low in both |
  | `varactor` | 10 | 10 | 7 | 5 | Smooth nonlinear junction-capacitance swing `i(v1)` without `WITHIN` rows |
  | `capjump` | 9 | 9 | 3 | 3 | Behavioural capacitance-jump current `i(v1)` without state-memory event |
  | `bridgeonset` | 10 | 10 | 3 | 0 | Smooth `50 Hz` bridge-rectifier onset current and half-period charge `i(v1)` |

  Across the `100` runs (`1e-3` and `1e-4`) of `tests/power`, `fast` gets `94` `right`,
  `2` `stop` (`boost-nor-latch`, as in `golden`) and `4` `WRONG`: `flyback-1meg` at `1e-4`
  (mean input current `0.68 %` off, limit `0.24 %`), `three-phase` at `1e-4` (ripple `0.66 %` off, where `golden` is right) and `doubler-cross-sky5v` at `1e-3` and `1e-4`, which
  is also `WRONG` at `1e-3` in `golden`.
