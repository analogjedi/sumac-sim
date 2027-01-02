# Sumac 0.1.0 on the Apple M3 Max

**28 December 2026 · macOS 26.0 · 12 performance cores and 4 efficiency cores**

Version 0.1.0 was measured. Every part of 0.1.1 that computes a waveform is the
same, and 0.1.1 itself was not timed. The engine of 0.1.2 has changed a little,
and this page has no times of it.

**One thread each, `reltol=1e-3`, against ngspice 47.** Seven of our nine
benchmark circuits gave steady times in two sessions. Sumac took 0.62 to 0.80
times as long as ngspice on four of them. On a fifth, the bandgap startup, it
took 0.95 times as long, which is no clear win, because
[the two clocks may differ by as much](#what-the-times-include). It took 1.22
to 1.24 times as long on the ring oscillator and 1.48 to 1.49 times on the
adders. Its error was the smaller one on all seven.

**At `reltol=1e-4`** ngspice took less time on four of eight circuits. Sumac did
on the other four, on the bandgap startup again without a clear win. Sumac took
3.5 times as long on the ring and 3.8 times on the adders.

**On thirteen more circuits, chosen because they had been slow,** ngspice was
faster on every one. Sumac took **1.684 to 3.609 times** as long. The boost at
the upper end also has [a wrong current](#where-ngspice-was-faster).

**Four threads** ran nine separate 4-bit adders, 1,008 transistors together,
1.73 times as fast as one thread. ngspice can use several threads too. We timed
it with one. In [trial runs that do not count](#thread-scaling) it was ahead
with four.

[First session](apple-silicon/a.txt) · [Independent repeat](apple-silicon/b.txt) ·
[Repeatability](apple-silicon/repeatability.txt) · [Reproduction](#repeat-the-experiment)

![One-thread timing ratios and reference errors for the seven qualifying SKY130 cases](apple-silicon/one-thread.svg)

## One-thread transient analysis

These are **median analysis milliseconds** at `reltol=1e-3`, three trials per
simulator per session. A and B were run separately on the same Mac. The measured
waveforms of each solver were bit-identical between sessions on all seven rows.

| SKY130 circuit | Sumac A | ngspice A | Sumac B | ngspice B | Sumac error | ngspice error |
|---|---:|---:|---:|---:|---:|---:|
| Bandgap startup | 8.620 | 9.083 | 8.629 | 9.114 | 0.048% | 1.9% |
| Buck converter | 1720.682 | 2382.600 | 1716.322 | 2348.880 | 0.010% | 0.52% |
| PLL charge pump | 26.618 | 33.727 | 26.636 | 33.139 | 0.014% | 1.1% |
| Dickson pump | 68.873 | 91.454 | 68.871 | 92.324 | 0.12% | 0.48% |
| Clocked comparator | 24.664 | 39.915 | 24.777 | 40.073 | 0.038% | 0.48% |
| 31-stage ring | 385.488 | 311.937 | 384.037 | 315.163 | 0.067% | 1.0% |
| Nine 4-bit adders | 3100.308 | 2087.640 | 3104.167 | 2095.630 | 0.031% | 0.41% |

The adders are the case `adder_1000` in the detailed tables. They have 1,008
transistors in nine blocks that share nothing but ideal sources.

**The error** is the largest of several unlike numbers: the rms distance of a
waveform from the reference as a part of the signal's swing, the farthest
distance between the two curves as a part of swing and period, and the relative
deviation of quantities such as a delay, a frequency or a ripple. For ngspice
the largest one is a start-up time on the ring, a delay on the comparator and
the ripple on the PLL charge pump. **The reference** is ngspice 47 itself at tight
settings, tightened until nothing moved by more than 0.1%. The last tightening
moved these seven by 0.010 to 0.063%, and the stored curves are thinned to 0.01%
of the swing. So an error near 0.01% is as fine as the reference is, and says no
more than that.

Each session qualified eight of the nine benchmarks. The op-amp step
exceeded the spread limit in A and the switched-capacitor integrator in B.
Sumac took less time on both where they did qualify, 0.622 times as long in B
and 0.537 times in A. The table takes the intersection. The largest change in
either engine's median on those seven was **1.77%** rounded.

At `1e-4` eight circuits qualified twice. These are Sumac's times divided by
ngspice's.

| SKY130 circuit | Ratio A | Ratio B | Sumac error | ngspice error |
|---|---:|---:|---:|---:|
| Dickson pump | 0.765 | 0.739 | 0.01% | 0.086% |
| Switched-capacitor integrator | 0.828 | 0.834 | 0.02% | 0.33% |
| Buck converter | 0.838 | 0.849 | 0.01% | 0.023% |
| Bandgap startup | 0.993 | 0.954 | 0.01% | 0.14% |
| Clocked comparator | 1.036 | 1.036 | 0.02% | 0.47% |
| PLL charge pump | 1.288 | 1.299 | 0.01% | 0.42% |
| 31-stage ring | 3.481 | 3.521 | 0.01% | 0.99% |
| Nine 4-bit adders | 3.813 | 3.823 | 0.01% | 0.41% |

On the ring and the adders ngspice's error hardly changes from `1e-3` to `1e-4`,
and its time grows by 5 to 17%. Sumac's error falls to the floor of the
reference, and its time grows to 2.7 to 3.3 times.

At `1e-2` the opening control in B exceeded the 3% limit before a single
paired trial ran. The failed control remains in B. A separate, predeclared
[supplement C](apple-silicon/supplement.txt) ran that entire group once,
with control medians of 1.282425 s and 1.279597 s. Each also passed against
B's best of 1.255948 s. The A–C comparison qualified eight pairs, six with
a lower median time for Sumac, at 0.496 to 1.072 times ngspice's time. The
op-amp step exceeded the spread limit in C. C does not change any A–B comparison.

## Where ngspice was faster

The deliberately difficult set has thirteen circuits. All of them passed the
rules for a steady time in both sessions, and ngspice was faster on all of them.
Sumac took **1.684 to 3.609 times** as long. The last two columns
compare one quantity with an untimed, tighter Sumac solve.

| Circuit | Ratio A | Ratio B | Quantity | Sumac off by | ngspice off by |
|---|---:|---:|---|---:|---:|
| `boost_b`, synchronous boost | 3.609 | 3.561 | mean output | no check | no check |
| `lc_a`, LC oscillator | 2.968 | 3.013 | period | 0.0013% | 5.5% |
| `pll_a`, PLL | 2.831 | 2.842 | mean control voltage | no check | no check |
| `lc_b`, LC oscillator | 2.772 | 2.779 | period | 0.0016% | 5.4% |
| `gring_c`, gated ring | 2.614 | 2.687 | period | 0.0094% | 15.8% |
| `pll_beh2`, PLL with a behavioral VCO | 2.539 | 2.555 | mean control voltage | no check | no check |
| `pierce`, crystal oscillator | 2.407 | 2.421 | period | 0.0018% | 4.2% |
| `late_lc`, LC oscillator switched on late | 2.012 | 2.021 | period | 0.0019% | 5.8% |
| `pcm`, buck with current control | 2.007 | 1.998 | mean output | 0.0009% | 0.16% |
| `gring_a`, gated ring | 1.864 | 1.871 | period | 0.021% | 15.3% |
| `sar_a`, SAR converter | 1.805 | 1.864 | code | 0 | 0 |
| `sar_b`, SAR converter | 1.740 | 1.768 | code | 0 | 1 code |
| `code_0`, SAR converter | 1.684 | 1.730 | code | 0 | 0 |

**Checked** means that the tighter Sumac solve exists for that one quantity. It
does not mean that a limit was applied: ngspice's periods count as qualified
although they are 4.2 to 15.8% too long. On the six oscillators and `pcm` an
equally tight ngspice solve agrees with the tight Sumac solve to 0.0032% or
better. The three SAR converters have only Sumac's own check. One quantity
cannot validate every point on a waveform.

**Three circuits have no check at all**, the boost and the two PLLs, because the
tighter Sumac solve did not finish in 40 seconds. That rule leaves out circuits
on which Sumac is slow. The detailed tables print no ratio for these three, so
they end at 3.013 and do not show the worst one. The two programs also disagree
on the mean control voltage of the PLLs: 0.925 V in Sumac against 0.803 V in
ngspice on `pll_a`, and 0.800 V against 0.603 V on `pll_beh2`. This report has
no reference that says which is right. In an earlier run, not part of these
sessions, ngspice at `1e-4` gave 0.800 V on `pll_beh2` as well.

**Sumac's boost driver current is wrong.** The mean output voltages agree, 4.557 V
in both programs, but the peak current through `Vdrv` was about 3,775 A in
Sumac and 0.565 A in ngspice. Sumac prints two warnings about a voltage that
jumps, and ends with exit code 0. This is a known defect. The manual says
[when it happens and what helps](manual.md#where-to-be-careful). The mean alone
conceals it, so inspect `max_abs_driver_A` in the raw records before using this case.

### SAR caveat and reproduction

The two default solves on [sar_b](../tests/apple/decks/sar_b.cir) differ by
one code. The tighter Sumac solve supports its own default decision. With
the tighter reference settings below, ngspice 47 stopped at **80 ns** of
222 ns on `vt7#branch`, reported a timestep of `1.25e-22` seconds and exited
with status **zero**. The driver rejects an incomplete plot even when the
process returns success. **The physical decision is unresolved.** The
three SAR checks in the detailed tables use Sumac's own refinement. Their
code differences do not establish an accuracy ranking.

To see the stop diagnostic directly, use the same installed kit and ngspice
as the benchmark. From the project root with a fresh output directory, run

```sh
python3 -B - <<'PY'
import os, subprocess, sys
from pathlib import Path
sys.path.insert(0, "tools")
import apple_speed as driver

root = Path("target/first-run/root").resolve()
out = Path("target/sar-b-check").resolve()
out.mkdir(parents=True)
driver.pairs.configure(root, out)
extra = driver.apple_extra
text = extra._template(driver.DECKS, "sar_b", extra._models()[0])
tight = extra._tran(text)[1].rstrip().removesuffix(".end")
(out / "deck.cir").write_text(tight + ".options reltol=1e-6 " + extra.sim.NG_TIGHT +
                              "\n.control\nrun\nrusage all\nwrite out.raw\nquit\n.endc\n.end\n")
(out / ".spiceinit").write_text(extra.sim.spiceinit(1))
p = subprocess.run([root / "install/ngspice/bin/ngspice", "-b", "deck.cir"],
                   cwd=out, env=dict(os.environ, OMP_NUM_THREADS="1", LC_ALL="C"))
print("exit status", p.returncode)
PY
```

## Thread scaling

Each cell below is serial time divided by threaded time on **Sumac alone**.
Both sessions agreed on every gain shown. Each width produced exactly the
same saved waveform as one thread.

| Circuit | 2 threads A | 2 threads B | 4 threads A | 4 threads B |
|---|---:|---:|---:|---:|
| Ring, 100 MOS | 1.221× | 1.224× | 1.273× | 1.270× |
| Ring, 200 MOS | 1.330× | 1.327× | 1.449× | 1.397× |
| Ring, 400 MOS | 1.339× | 1.302× | 1.647× | 1.617× |
| Ring, 800 MOS | 1.411× | 1.410× | 1.703× | 1.734× |
| Nine 4-bit adders, 1,008 MOS | 1.395× | 1.397× | 1.734× | 1.730× |

Four threads cut the adders from about 3.11 s to 1.80 s in A and from 3.10 s to
1.79 s in B. **This is not a comparison with ngspice.** The ngspice build used
here has OpenMP and can use several threads as well. In these sessions it was
timed with one only. In trial runs on a busy Mac, which do not count as
measurements, ngspice took about 1.3 s on the adders with four threads and Sumac
about 2.0 s. The adders are also a favorable case. Their nine blocks do not
depend on one another. The same adders tied together by supply meshes and wires,
`adder_1000_rc`, were not measured.

On the seven smaller benchmarks that passed both automatic-thread tests,
default versus forced serial was close to parity. The largest repeatable gain
was about 1%. The adders' automatic setting needs a quieter desktop.

## Many runs at once

This measures the machine and independent runs more than it measures Sumac. The
circuit is one resistor and one capacitor, drawn 48 times from seeds. One run
takes about 29 ms with the start of the program, and the Mac has twelve
performance cores. Any program that runs on one thread should gain about as much.
ngspice was not measured this way.

The times are **wall times** of the 48 runs. Four independent processes
delivered **3.806×** the serial throughput in A and **3.807×** in B. A single
`.step` command with four workers gained 2.011× in A. In B it was faster than
one worker as well, but its times spread by 34% in the second attempt, so that
gain does not count as repeated. In A four separate processes did more runs per
minute than one `.step` command with four workers. Every saved sample on both
paths passed the analytic RC check and all runs matched the serial sweep bit for bit.

| Method | Workers | Runs/min A | Runs/min B |
|---|---:|---:|---:|
| Independent commands | 1 | 2,068.9 | 2,067.9 |
| Independent commands | 4 | 7,874.5 | 7,872.3 |
| Single `.step` | 1 | 2,531.2 | 2,495.9 |
| Single `.step` | 4 | 5,090.7 | Withheld |

The 8-, 12- and 16-worker trials remain diagnostics. **There is no supported
conclusion about whether the efficiency cores help or hurt.**

## Second attempts

A setting that fails the spread rule is run once more, and the second attempt
counts. The text tables do not mark it. The JSON keeps both. In the paired,
thread and default groups 10 circuits were repeated in A, 9 in B and 2 in C.
None of the thirteen difficult circuits was. These results in this report are
second attempts:

* At `1e-3` the adders in A. The first attempt gave a ratio of 1.353 with a
  spread of 10.2% for ngspice, the second 1.485.
* At `1e-3` the PLL charge pump in B. The first attempt gave 0.878 with spreads of
  11.9% for Sumac and 7.7% for ngspice, the second 0.804.
* At `1e-4` the bandgap startup and the adders in B, first 0.987 and 3.710.
* At `1e-2` the Dickson pump and the PLL charge pump in A, and the bandgap startup
  in C.
* Four threads on the rings of 200 and 400 in A and of 100 and 400 in B, and the
  serial time of the ring of 400 in B.
* Four independent commands in B, repeated because the `.step` command with four
  workers was uneven. The first attempt gave 7,873.7 runs per minute.

## Measurement record

The desktop stayed in use with three agent applications open. It was at least
85% idle in the last ten seconds before each group. In A and B those final readings
ranged from 85.357% to 88.279% for the groups that count. A group waits for such a
reading, up to twelve times, and earlier ones in the same waits went down to 78.009%.

The rule had asked for 95%. On 28 December at 17:28 UTC, with the desktop at
about 86% and no quieter hour in sight, it was changed to 85% through four workers
and 95% above four. That was before the first trial of a measuring session. Short
trial runs of the tool, which also print times, had been made earlier that day.
The [idle screen](apple-silicon/screening.json) began at 17:30 UTC, still with the
old rule. It recorded twelve ten-second intervals below 95% and ran **no timed
pair**. Session A began at 17:33 UTC. A, B and C all use the new rule. The
benchmark records every rejection and retry, load averages, power state,
controls, CPU residency and waveform digests. The raw files include timings
that did not qualify. A and B used the same cached untimed refinements.
All timed trials were fresh.

| Session | Record | Tables | Purpose |
|---|---|---|---|
| A | [JSON](apple-silicon/a.json) | [Text](apple-silicon/a.txt) | First full session |
| B | [JSON](apple-silicon/b.json) | [Text](apple-silicon/b.txt) | Independent repetition of A |
| C | [JSON](apple-silicon/c.json) | [Text](apple-silicon/c.txt) | Only the unstarted `1e-2` pairs |

Sumac 0.1.0 was built for `aarch64-apple-darwin` with Rust 1.100.1, the
locked release profile, fat LTO and one codegen unit. The engine source
revision `75ee79a` maps to public release `b5d3f80`, tree `3584ae80`.
The driver revision was `0ce41d3`. The revisions `75ee79a` and `0ce41d3` are of
the repository in which Sumac is developed and cannot be found in the public one.
The hashes of the programs and of the raw-file reader in the JSON are from there too
and differ from those of a public checkout. The JSON identifies the actual CLI, C
library, comparator, scripts and references by SHA-256. A clean release export
with the benchmark files added passed all 181 tool tests and the driver
smoke test. The same export reproduced the tables.

The native ngspice 47 build used Apple clang 17.0.0, `-O2`, CIDER, readline,
`--disable-debug`, OpenMP via `-Xpreprocessor -fopenmp` and Homebrew
`libomp`. The driver takes the comparator from the specified installation root.
The two programs were not built with equal care: Sumac has link-time optimization
and ngspice does not. The script that ngspice ships for M2 Macs adds
`-march=native` and `--enable-predictor`. No build with those flags was part of
these sessions.

The M3 Max matched the release check on the Intel i7 for both determinism
digests, `da4dd59881ada416` on 47 circuits and `9cada73f240396ce` on four
kit circuits. These compare outputs across machines. All timing ratios in
this report use the M3 Max alone.

To verify this evidence without a simulation, run from the repository root

```sh
d=docs/apple-silicon
for s in a b c; do
  python3 -B tools/apple_speed.py --render "$d/$s.json" | cmp - "$d/$s.txt" || exit 1
done
python3 -B tools/apple_speed.py --compare "$d/a.json" "$d/b.json" | cmp - "$d/repeatability.txt"
python3 -B tools/apple_speed.py --compare "$d/a.json" "$d/c.json" | cmp - "$d/supplement.txt"
python3 -B tools/plot_apple_speed.py | cmp - "$d/one-thread.svg"
(cd "$d" && shasum -a 256 -c SHA256SUMS.txt)
```

## Repeat the experiment

Use a native Apple silicon shell, a release build of the CLI and C library, the
SKY130A kit used by the referee, and native ngspice **47**. The existing
[setup instructions](manual.md#the-first-five-minutes) cover the prerequisites.
For a fresh public checkout, `python3 tools/first-run --all` prepares the kit
and ngspice under `target/first-run/root` by default. A local installation
with the same `deps/` and `install/` layout also works. The measurement tool
uses Python's standard library and makes no downloads.

Build the programs with `cargo build --locked --release -p sumac-cli -p sumac-capi`.
Close other jobs, connect AC power and turn off low-power mode. Allow the
machine to cool. From the checkout, run

```sh
python3 -B tools/apple_speed.py --binary target/release/sumac \
  --root target/first-run/root --work target/apple-first
```

Each timed session needs its own work directory. The driver keeps the raw
record in `session.json` and writes `tables.txt`. Code 3 means that the report
is partial. A rejected setting, an unavailable control or an expired budget
can cause that exit. Read the reasons before using the results. Code 1 means
an execution error. A partial checkpoint alone is never a completed session.

* `--prepare` runs untimed checks ahead of a quiet reservation. Run the command
  again without that flag, using the same directory. A changed input invalidates
  the corresponding cached control. Timed trials are never read from that cache.
* `--smoke` uses fewer cases or samples and labels the result diagnostic.
* `--minutes 59` caps a prepared run. `--reserve-gb 45` checks available space at
  startup and before each group. `--groups 1e-3 scaling` selects just two groups.
* For an independent repeat use a new directory, for example
  `target/apple-second`, with the same binaries, scripts and inputs.

Regenerate tables and compare two complete records without a simulator or kit.

```sh
python3 -B tools/apple_speed.py --render target/apple-first/session.json
python3 -B tools/apple_speed.py --compare target/apple-first/session.json target/apple-second/session.json
python3 -B -m unittest discover -s tools -p 'test_apple_*.py'
```

## What the times include

The nine SKY130 transients in [the work–precision tool](../tools/wp.py) use
the same **combined** library and reference checks for both simulators. This
includes the referee's PNP and MOS card adjustments. Neither simulator gets
a custom maximum step. Each applies its own integration rules at the specified
relative tolerance. Equal `reltol` does **not** imply equal waveform error.
Read the [error](#one-thread-transient-analysis) beside each time. The raw record
includes the individual errors, the worst check, circuit fingerprint and waveform
digest. The two recurring Sumac library warnings concern a value containing
blanks for `swx_vth0_mm` and an ignored `parser` option.

We start a fresh process per trial and record **analysis time** as each program
reports it, from the Sumac statistics and from ngspice's `Total analysis time`.
Both are wall clocks. Both leave out process startup, reading the kit and input
expansion. They do not count quite the same work:

* ngspice's clock includes setting up its matrix and devices. It stops before the
  raw file is written.
* Sumac's clock starts after that setup. It includes writing the raw file, because
  the rows are written as they arrive. The line "Times exclude input and output"
  in the text tables is therefore wrong for Sumac.

One difference favors Sumac and the other ngspice. Neither was measured in
these sessions. They matter where an analysis takes milliseconds. On the bandgap startup
Sumac's margin is 0.46 ms in A and 0.49 ms in B, and the setup that its clock
leaves out may be as large as that. On the other four circuits where Sumac took
less time the smallest margin is 6.5 ms.

The raw record also keeps elapsed process time. ngspice uses KLU,
the SKY130 compatibility settings, `num_threads=1` and `OMP_NUM_THREADS=1`.
The paired tests set one Sumac thread. The default comparison omits the thread
flag and removes the OpenMP thread override. Of the nine cases, only the adders
normally use multiple threads by default.

The thread ladder uses the adders and four NAND-enabled rings built from the
same inverter and NAND as `ring31`. The four-device NAND plus the inverter
pairs give 100, 200, 400 and 800 MOSFETs. The run asks for 1, 2, 4, 8 and 12
threads, rotating the starting width on each round. The requested width is a
limit. The ladder checks device count and switching for the four new rings.
They have no converged external waveform reference. Changing the width must
preserve every recorded time and voltage bit for bit.

The [thirteen extra decks](../tests/apple/decks) were chosen for prior slow or
difficult runs. Twelve use the original SKY130 library and one uses ideal
switches. Their selection favors stress cases. At `reltol=1e-3`
the two solvers run the same transient and save the same signals. The table
reports the period in the last marked window, the final SAR code, or a voltage
average integrated over the stated window. The error column measures the
difference from an untimed Sumac solve at `1e-6` with one tenth of the usual
step ceiling. A separate ngspice solve uses the same tighter relative tolerance
and ceiling, with the referee's tight absolute tolerances and `trtol=1`.
A 40-second limit applies to each refinement. Without a Sumac refinement the
tables print no ratio for that pair, though its times stay in the JSON. A
missing ngspice cross-check is marked. Agreement on one quantity cannot establish
waveform accuracy. Inspect the boost driver's peak current as well as its output
voltage.

**Throughput** uses a different clock. We time the complete batch of 48
independent RC settling transients including launch, parsing and waveform
output, once as a single `.step` command and once as a rolling pool of one-thread
processes. Each mode gets a serial warm-up. The same seeded Gaussian resistor
and capacitor draws run at widths 1, 4, 8, 12 and 16 in rotating order. Every
saved sample from the serial sweep must be within 10 µV of the analytic ramp
response. Every other run must match the draws, times and voltages exactly.
The checks run outside the timer. Runs per minute are 2,880 divided by batch
seconds. The 16-to-12 ratio includes scheduler and contention effects. It
cannot isolate the contribution of the efficiency cores.

## Which numbers count

1. Before each group, sample Mach CPU ticks over ten seconds. Require at least
   85% idle through four workers and 95% idle above four. A mixed group
   seeks 95% for six intervals, then accepts 85% for up to six more. The final
   interval determines eligibility. If below 95%, all wider settings and the
   automatic adder are diagnostics only. The same 95% rule applies to their
   use as a denominator. Record one-, five-
   and fifteen-minute load averages. The averages lag the work, so the decision
   uses idle time. Check native architecture, AC, low-power mode off and nominal
   thermal state at both ends of the group.
2. Run the same one-thread Sumac `ring31` at `reltol=1e-4` three times before
   and three times after each group. Both medians must be within 3% of each
   other and the fastest control median of the whole session. Recheck earlier
   groups at the end. A changed control waveform disqualifies the session.
3. macOS schedules the threads. Measure user plus system CPU time on performance
   cores from Darwin's `proc_pid_rusage` v6 counters at process exit before
   reaping the child. Each single-thread trial or serial batch must spend at
   least 95% of CPU time there. Report pooled P and E time shares for each
   setting. The counters cover the whole process, including input and output.
   Batch shares sum the children's CPU time. They exclude the Python driver.
4. Alternate the order of each pair across three trials. Require
   `(maximum − minimum) / median < 5%` on each side. Retry a failed pair once,
   keeping the entire first attempt in JSON. For the ladder retry only failed
   widths. No comparison may use a failed denominator. A rejected group or
   setting stays in the raw record with its reason.
5. Compare independent sessions without pooling. Require matching build
   metadata and digests, non-overlapping sessions, and identical waveforms
   on common qualified rows. Mark a comparison stable only if each side's
   larger median is within 5% of its smaller median and both sessions agree
   on which side is faster. A tie does not establish a winner. All comparisons
   describe these workloads on this CPU. There is no GPU path in this test.
6. No limit is applied to the error. On the nine benchmarks a run is refused if
   its error is not a finite number or the referee reports a problem. On the
   thirteen difficult circuits the difference in one quantity is reported, and no
   difference disqualifies a pair. The times say how long a program took, not
   whether its answer is good enough.
