# Public designs in ngspice and in Sumac: results

Testbenches from public repositories, for two kits. This part is SkyWater 130;
[GF180MCU](#gf180mcu) is at the end. Sources are in `MANIFEST.md`. The designs
are not committed.

Sumac as it was on 2026-12-23, ngspice 47, and for reference an earlier
engine, which is not published ("old engine"). Run on that day on a 16-core
Apple Silicon Mac that other work was loading (load average 10 to 940).

The engine has been reworked since, and the table has not been made again. Its
times are those of single runs of that engine on a busy machine and say nothing
about the present one. The small decks under "What was found in Sumac" have
been: where Sumac no longer does what is described there, the entry says
"Closed".

## Running it

ROOT holds `deps/open_pdks-sky130A`, `deps/sky130_fd_pr`, `deps/sky130-designs`
and `install/ngspice`. WORK is a scratch directory. SUMAC and OLD are the two
executables. macOS only: each simulator runs under `sandbox-exec`.

    python3 -m unittest discover -s tests/corpus
    mkdir -p WORK/stdcells
    for l in hd hvl; do python3 -I tests/corpus/stdcells.py \
      ROOT/deps/sky130-designs/google_skywater-pdk-libs-sky130_fd_sc_$l \
      WORK/stdcells/sky130_fd_sc_$l.spice; done
    python3 -I tests/corpus/run.py --root ROOT --work WORK --sumac SUMAC --old OLD
    python3 -I tests/corpus/run.py --root ROOT --work WORK --sumac SUMAC --old OLD \
      --reuse --limit 900 efx-top efx-div-f
    python3 -I tests/corpus/report.py WORK/results.json WORK/results-efx-top.json

The first line tests the harness itself and needs no simulator. A run is
given 300 s; the second `run.py` line gives the two long testbenches 900 s.
`--reuse` keeps a finished run only if its deck, ngspice's start-up file, the
files the deck includes and the simulator's executable are unchanged.
`report.py` takes any number of result files; a row of a later file replaces
the row of the same name.

The table below was made this way, with one more step: the run of `efx-div-f`
at reltol 1e-5 did not end in 900 s while the load average was 300 to 940, and
was made again (`--reuse --limit 901 efx-div-f`) at a load average of 12,
where it took 53 s.

## How a row is judged

One row per analysis of a testbench. Each is run in ngspice and in Sumac at
the testbench's own tolerances and again with `reltol=1e-5`, and in the old
engine at its own tolerances.

- The reference is ngspice at `reltol=1e-5` (its default run if that one
  fails). "V err, default" and "V err, 1e-5" are Sumac's two runs against
  that same reference. "ngspice with itself" is ngspice's default run against
  it. The old engine is compared with ngspice's default run.
- `.tran` and `.dc`: the error is the largest distance between the two curves
  as a fraction of the signal's swing. For `.tran` the distance also forgives
  a time shift of the same fraction of the run.
- `.ac` and `.noise`: the largest relative difference at any frequency. What
  is below a millionth of the signal's peak, or a billionth of the largest
  signal of the sweep, counts as rounding.
- `.op`: the difference relative to the value, or to 10 mV and 1 uA if the
  value is smaller.
- The class is decided on the node voltages of the pair at `reltol=1e-5`:
  "agrees" is 1 percent or less. Source currents are reported beside it and do
  not decide, because ngspice's alternate from step to step (see
  `am-cmp-kickback` below). Where voltage sources hold every node that was
  compared, no simulator computed any of those voltages; then the currents
  decide as well and the class says "by currents".
- Only nodes and voltage sources outside subcircuits are compared, the first
  150 nodes and 30 sources. With `uic` the samples before 0.1 percent of the
  stop time are left out.
- † marks a row whose ngspice result contains operating points that ngspice
  could not solve and replaced without an error (see `ldo-rl-casc` below).
- The times are single runs on the loaded machine, ngspice with one thread
  and Sumac with its default of up to eight. They are not a benchmark:
  in most rows ngspice's time is little more than what it needs to read the
  library of the kit, about 15 s for the full one and 4.6 s for the combined
  one.

Three limits of this judgment are known. A time shift of 1 percent of the run
is longer than half a period of an oscillator that runs more than 50 periods,
so such a row cannot fail on its phase or frequency: `am-pll-vco` is that
case, and its period was measured separately. A row of class "agrees" says
that the two simulators agree, not that both are right. And a large "I err" in
a row that agrees was not traced to its cause in every row: the causes that
were seen are ngspice's alternating currents, current spikes at switching
edges, which are as high as the time step lets them be (`hdx-cp`), and
Sumac's last and first samples (`cp-updn`, finding 1; `hdx-vco`, where
Sumac's first step is 1e-16 s and i(v3) falls from 1.42 uA to 0.41 uA within
1.6e-14 s, against 0.26 uA in ngspice's first sample at 1 ps).

## Results

92 rows for 64 testbenches: 48 agree, 4 differ, 8 differ where ngspice differs
from itself too, Sumac fails 3, ngspice fails 25, the harness refuses 4.
"differs (ng too)" means that ngspice's two tolerances differ from each other
by more than 1 percent as well.

| testbench | analysis | class | V err, default | V err, 1e-5 | V err, ngspice with itself | I err, default | I err, 1e-5 | I err, ngspice with itself | ngspice s | Sumac s | old engine s |
|---|---|---|---|---|---|---|---|---|---|---|---|
| apll-pfd#0 | tran | ngspice fails | - | - | - | - | - | - | fail | 0.17 | 0.10 |
| apll-div8#0 | tran | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| apll-vco#0 | tran | differs (ng too) | 4e+01 | 4e+01 | 0.07 | 1 | 1 | 0.1 | 0.47 | 0.05 | 0.04 |
| apll-pll#0 | tran | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| cp-updn#0 | tran | agrees | 0.0005 | 0.0002 | 0.01 | 2e+01 | 0.3 | 0.1 | 15.03 | 0.06 | 0.06 |
| cp-out33#0 | tran | agrees | 0.008 | 0.002 | 0.03 | 0.1 | 0.006 | 0.3 | 16.31 | 0.44 | 0.34 |
| cp-post#0 | tran | agrees | 0.002 | 0.0004 | 0.02 | 0.005 | 0.002 | 0.1 | 16.34 | 0.42 | 0.35 |
| opamp2-ac#0 | ac | agrees | 0.0002 | 0.0002 | 0 | 0.0001 | 0.0001 | 0 | 14.94 | 0.11 | 0.08 |
| rdac#0 | tran | agrees | 0.002 | 0.0002 | 0.003 | 0.03 | 0.0003 | 0.003 | 14.63 | 0.11 | 0.10 |
| strongarm | - | harness refuses | - | - | - | - | - | - | - | - | - |
| doubletail | - | harness refuses | - | - | - | - | - | - | - | - | - |
| ldo-rl-casc#0 | dc | differs (ng too) † | 0.9 | 0.9 | 0.9 | 0.5 | 0.5 | 3 | 15.22 | 0.03 | fail |
| ldo-rl-casc#1 | ac | agrees | 1e-09 | 1e-09 | 0 | 1e-06 | 1e-06 | 0 | 16.35 | 0.04 | fail |
| ldo-rl-fc#0 | ac | agrees | 0.0005 | 0.0005 | 0 | 0.0004 | 0.0004 | 0 | 1.60 | 0.04 | 0.04 |
| ldo-rl-fc#1 | dc | agrees | 7e-09 | 2e-09 | 6e-06 | 1e-08 | 1e-08 | 1e-07 | 1.62 | 0.03 | 0.03 |
| ldo-rl-diffpair#0 | dc | agrees | 1e-08 | 5e-09 | 1e-05 | 5e-09 | 5e-09 | 1e-07 | 14.13 | 0.03 | 0.03 |
| ldo-rl-diffpair#1 | ac | agrees | 0.001 | 0.001 | 2e-07 | 0.0002 | 0.0002 | 2e-07 | 17.38 | 0.04 | 0.04 |
| ldo-rl-top#0 | ac | agrees | 0.001 | 0.001 | 0 | 0.004 | 0.004 | 0 | 1.62 | 0.03 | fail |
| ldo-rl-top#1 | dc | differs (ng too) † | 1 | 1 | 1 | 1 | 1 | 1 | 1.94 | 0.03 | fail |
| ldo-rl-top#2 | tran | agrees | 0.004 | 0.002 | 0.03 | 0.002 | 0.002 | 0.02 | 2.11 | 0.09 | fail |
| ldo-rl-top#3 | op | agrees | 1e-10 | 1e-10 | 0 | 9e-10 | 9e-10 | 0 | 1.81 | 0.11 | fail |
| hdx-vco#0 | tran | agrees | 0.0001 | 0.0001 | 0.0001 | 1 | 1 | 0.04 | 0.82 | 0.07 | 0.10 |
| hdx-cp#0 | tran | agrees | 0.007 | 0.002 | 0.08 | 0.3 | 0.3 | 0.1 | 0.80 | 0.08 | 0.07 |
| hdx-pfd#0 | tran | agrees | 0.002 | 0.005 | 0.05 | 0.08 | 0.02 | 0.03 | 1.02 | 0.11 | 0.12 |
| hdx-pll#0 | tran | ngspice fails | - | - | - | - | - | - | limit | limit | limit |
| bgr-jk-op#0 | op | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| bgr-jk-amp#0 | tran | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| bgr-jk-top#0 | tran | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| bgr-jk-top#1 | tran | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| bgr-vsd-temp | - | harness refuses | - | - | - | - | - | - | - | - | - |
| bgr-he-final#0 | dc | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| bgr-he-post#0 | dc | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| he-ota#0 | op | agrees | 9e-09 | 6e-15 | 9e-09 | 2e-11 | 2e-13 | 2e-11 | 15.21 | 0.03 | 0.03 |
| he-ota#1 | ac | agrees | 4e-05 | 4e-05 | 8e-08 | 7e-05 | 7e-05 | 7e-08 | 14.71 | 0.04 | 0.04 |
| efx-lpf#0 | ac | agrees | 3e-08 | 3e-08 | 0 | 6e-09 | 6e-09 | 0 | 4.64 | 0.03 | 0.02 |
| efx-lpf#1 | ac | agrees | 3e-08 | 3e-08 | 0 | 6e-09 | 6e-09 | 0 | 4.54 | 0.03 | 0.03 |
| efx-vco#0 | tran | differs | 0.07 | 0.07 | 0.009 | 0.07 | 0.07 | 0.01 | 14.59 | 12.57 | 4.78 |
| efx-chp-bias#0 | dc | agrees | 4e-12 | 4e-12 | 0 | 5e-11 | 5e-11 | 0 | 5.47 | 0.03 | 0.04 |
| efx-div-f#0 | tran | differs | 0.1 | 0.1 | 0.005 | 0.07 | 0.07 | 0.2 | 42.41 | 143.59 | 32.70 |
| efx-biasgen-noise#0 | op | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| efx-biasgen-noise#1 | noise | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| efx-biasgen-noise#2 | noise | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| efx-biasgen-noise#3 | noise | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| efx-biasgen-noise#4 | noise | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| efx-biasgen-noise#5 | noise | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| efx-top#0 | tran | Sumac fails | - | - | 0.008 | - | - | 0.4 | 485.23 | fail | fail |
| biasgen#0 | dc | Sumac fails | - | - | 0.08 | - | - | 7e-06 | 34.50 | fail | fail |
| jku-sar-conv#0 | tran | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| pmic-ldo-dc#0 | dc | agrees | 8e-08 | 1e-11 | 7e-07 | 1e-10 | 4e-14 | 6e-10 | 0.76 | 0.03 | 0.03 |
| pmic-ldo-ac#0 | dc | agrees | 4e-07 | 6e-11 | 5e-08 | 3e-08 | 5e-12 | 3e-08 | 0.66 | 0.02 | 0.02 |
| pmic-ldo-ac#1 | ac | agrees | 3e-07 | 3e-07 | 2e-10 | 0.0002 | 0.0002 | 2e-10 | 0.64 | 0.02 | 0.02 |
| pmic-ldo-loop#0 | op | agrees | 4e-14 | 4e-14 | 6e-14 | 1e-12 | 1e-12 | 5e-13 | 0.63 | 0.03 | 0.02 |
| pmic-ldo-loop#1 | ac | agrees | 3e-05 | 3e-05 | 9e-13 | 0.0005 | 0.0005 | 8e-08 | 0.63 | 0.02 | 0.02 |
| pmic-ac-ota#0 | op | agrees | 1e-12 | 1e-12 | 4e-11 | 4e-13 | 4e-13 | 3e-12 | 0.63 | 0.02 | 0.02 |
| pmic-ac-ota#1 | ac | agrees | 0.0001 | 0.0001 | 1e-07 | 0.003 | 0.003 | 7e-08 | 0.63 | 0.03 | 0.03 |
| ldo12-start#0 | tran | agrees | 0.004 | 0.002 | 0.09 | 0.04 | 0.02 | 0.9 | 15.03 | 0.24 | 0.14 |
| ldo12-tran#0 | tran | agrees | 0.004 | 0.003 | 0.09 | 0.04 | 0.02 | 0.4 | 17.28 | 0.35 | 0.18 |
| ldo12-bg#0 | op | agrees | 1e-11 | 1e-11 | 3e-11 | 2e-10 | 2e-10 | 3e-11 | 16.72 | 0.04 | 0.05 |
| ldo12-bg#1 | dc | differs (ng too) | 1 | 1 | 0.03 | 0.2 | 0.2 | 0.0005 | 17.44 | 0.21 | 0.25 |
| ldo12-bg#2 | dc | agrees | 0.0002 | 0.0002 | 0.03 | 4e-06 | 4e-06 | 0.0005 | 21.37 | 0.25 | 0.30 |
| ldo12-bg#3 | dc | differs (ng too) † | 0.2 | 0.2 | 0.2 | 0.03 | 0.03 | 0.03 | 18.56 | 0.08 | 0.09 |
| ldo12-ea#0 | op | agrees | 2e-11 | 2e-11 | 1e-12 | 9e-11 | 9e-11 | 8e-11 | 14.82 | 0.04 | 0.03 |
| ldo12-ea#1 | dc | agrees | 9e-06 | 9e-06 | 4e-09 | 3e-09 | 3e-09 | 3e-09 | 16.36 | 0.06 | 0.05 |
| ldo12-ea#2 | ac | agrees | 5e-06 | 5e-06 | 2e-12 | 5e-06 | 5e-06 | 4e-12 | 15.15 | 0.04 | 0.04 |
| ldo12-ea#3 | noise | agrees | 4e-06 | 4e-06 | 1e-06 | - | - | - | 16.13 | 0.08 | 0.07 |
| ldo12-dev#0 | op | ngspice fails | - | - | - | - | - | - | fail | 0.03 | 0.04 |
| ldo12-dev#1 | dc | ngspice fails | - | - | - | - | - | - | fail | 0.03 | 0.04 |
| ldo12-dev#2 | dc | ngspice fails | - | - | - | - | - | - | fail | 0.04 | 0.04 |
| sbcs-dc-vsweep#0 | dc | ngspice fails | - | - | - | - | - | - | fail | 0.55 | 0.22 |
| sbcs-dc-tsweep#0 | dc | differs (ng too), by currents † | 1e-14 | 1e-14 | 3e+02 | 0.9 | 0.9 | 2e+01 | 23.43 | 0.65 | 0.61 |
| sbcs-mc#0 | tran | differs (ng too), by currents | 5e-05 | 5e-05 | 5e-05 | 0.02 | 0.03 | 0.1 | 5.31 | 0.76 | 0.52 |
| sbcs0-dc-vsweep#0 | dc | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| am-pll-vco#0 | tran | agrees | 0.007 | 0.007 | 0.004 | 0.05 | 0.04 | 0.2 | 5.10 | 0.42 | 0.29 |
| am-pll-pfd-cp-resolution#0 | op | agrees, by currents | 0 | 0 | 0 | 0.005 | 0.005 | 9e-12 | 4.64 | 0.03 | 0.03 |
| am-pll-pfd-cp-resolution#1 | tran | differs, by currents | 4e-12 | 4e-12 | 4e-12 | 0.01 | 0.02 | 0.008 | 75.20 | 13.24 | 15.52 |
| am-pll-pfd-cp-resolution#2 | tran | agrees, by currents | 4e-12 | 4e-12 | 4e-12 | 0.007 | 0.007 | 0.003 | 146.97 | 27.65 | 31.36 |
| am-pll-divider-n4#0 | tran | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| am-pll-pll-lock#0 | tran | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| am-pll-jitter-floor#0 | tran | agrees, by currents | 6e-12 | 6e-12 | 6e-12 | 6e-12 | 6e-12 | 6e-12 | 4.92 | 0.12 | 0.10 |
| am-sar-sample#0 | tran | agrees | 0.002 | 0.003 | 0.2 | 0.06 | 0.07 | 0.5 | 4.74 | 0.09 | 0.08 |
| am-sar-cdac#0 | tran | differs (ng too) | 0.09 | 0.09 | 0.1 | 0.7 | 0.7 | 0.4 | 7.18 | 1.90 | 0.93 |
| am-sar-supply#0 | tran | ngspice fails | - | - | - | - | - | - | fail | fail | fail |
| am-bgr-startup#0 | dc | agrees | 9e-07 | 9e-07 | 0.003 | 2e-05 | 2e-05 | 0.002 | 5.17 | 0.04 | 0.05 |
| am-bgr-psrr#0 | ac | agrees | 2e-05 | 2e-05 | 3e-06 | 0.0004 | 0.0004 | 5e-05 | 4.80 | 0.03 | 0.04 |
| am-cmp-regen#0 | tran | agrees | 0.0001 | 0.0001 | 0.0001 | 0.02 | 0.02 | 0.004 | 4.52 | 0.07 | 0.09 |
| am-cmp-kickback#0 | tran | agrees | 0.0001 | 0.0001 | 0.0001 | 0.06 | 0.06 | 0.002 | 15.76 | 0.11 | 0.12 |
| am-cmp-pex#0 | tran | Sumac fails | - | - | 0.001 | - | - | 0.0009 | 15.17 | fail | fail |
| am-ldo-loop#0 | ac | differs | 0.01 | 0.01 | 2e-10 | 0.02 | 0.02 | 2e-10 | 4.58 | 0.03 | 0.03 |
| am-ldo-dropout#0 | tran | agrees | 0.004 | 0.007 | 0.04 | 0.4 | 0.007 | 0.7 | 4.74 | 0.08 | 0.07 |
| am-ldo-enable#0 | tran | agrees | 0.0001 | 0.0001 | 0.0004 | 0.02 | 0.002 | 0.1 | 4.67 | 0.06 | 0.06 |
| am-ldo-enable#1 | op | agrees | 0.0003 | 0.0003 | 5e-16 | 5e-08 | 5e-08 | 3e-08 | 4.55 | 0.03 | 0.03 |
| am-opamp-buf | - | harness refuses | - | - | - | - | - | - | - | - | - |

† ngspice could not solve some operating points and gave the end of a short transient instead, in which the sources have their time-zero values. Its result is no reference at those points (their number, in the run that has more): ldo-rl-casc#0 (81), ldo-rl-top#1 (3), ldo12-bg#3 (2), sbcs-dc-tsweep#0 (1).

## After the changes to the netlist reader

Findings 2, 4 and 5 below are closed, except for the level 1 MOSFET, whose
message now names the levels that exist. All 92 rows were run again on
2026-12-23 at a load average of 8 to 14, with one thread for Sumac and
without the old engine; `efx-top` was given 900 s. The other rows kept their
class. The table above is the earlier run.

| testbench | class before | class now | V err, default | V err, 1e-5 | V err, ngspice with itself | ngspice s | Sumac s |
|---|---|---|---|---|---|---|---|
| efx-top#0 | Sumac fails | agrees | 0.002 | 0.002 | 0.009 | 315.58 | 322.92 |
| biasgen#0 | Sumac fails | agrees | 0.001 | 0.001 | 0.08 | 26.22 | 0.21 |
| am-cmp-pex#0 | Sumac fails | agrees | 0.001 | 0.01 | 0.001 | 14.75 | 0.12 |
| apll-vco#0 | differs (ng too) | differs (ng too) | 0.005 | 0.02 | 0.07 | 0.40 | 0.49 |
| sbcs0-dc-vsweep#0 | ngspice fails (Sumac too) | ngspice fails, Sumac runs | - | - | - | fail | 0.27 |
| apll-pfd#0 | ngspice fails, Sumac runs | ngspice fails, Sumac too | - | - | - | fail | fail |

- `am-cmp-pex` runs because of an earlier change: a resistor's model may have
  the parameter `sw_et`.
- `apll-vco` was 40 times the swing off because the wrong `.option scale`
  counted. It is now closer to ngspice at reltol 1e-5 than ngspice's two
  tolerances are to each other.
- `apll-pfd`: with the scale that counts, a transistor is 168 um wide where
  its model ends at 100 um. ngspice stops there too.
- `sbcs0-dc-vsweep`: single operating points of ngspice at supplies of 3.6 V
  and 2.4 V have a bias current 0.65 percent below Sumac's at 27 C. That is
  the resistor of `behavioural_r_model_tc.cir` again: at 25 C the two agree
  within 6e-10. At 1.8 V and 1.5 V ngspice finds no operating point and gives
  the end of a short transient instead.

## What was found in Sumac

Ordered by severity: an answer that is wrong without an error comes first.
Each has a deck in `repro/`, run in ngspice 47 and in Sumac. The file and
function named are where the behavior came from on 2026-12-23.

1. **Wrong source currents at the last time point** (`kcl_last_point.cir`,
   `last_point_triangle.cir`). Closed. Was silent. A source corner one rounding step
   before the end time (20 times 500 ns is computed as 9.999999999999999e-6 s)
   gives a last step of 1.7e-21 s, and the currents of that step are reported.
   In `kcl_last_point.cir` the last sample has i(vdd) = -51.2 mA where the
   sample before it and ngspice have -0.11 uA. In `last_point_triangle.cir`
   the answer is known by hand: 4 mA at every time; Sumac ends with 0 A. In
   the corpus: `cp-updn`, i(v1) = -1.004 mA at 10 us (-63 uA at reltol 1e-5;
   ngspice -42 pA). No other transient result of the corpus ends with such a
   step. Voltages are not affected, so the class does not show it; the
   "I err" column does (20 times the swing).
   Where: `Simulator::run_transient` in `crates/sumac-engine/src/lib.rs`
   steps until the end time, and `Stepper::propose` in
   `crates/sumac-engine/src/tran.rs` takes whatever is left as the step, with
   no least size; `Drive::next_corner` in `crates/sumac-engine/src/drive.rs`
   merges corners that are close to the present time, not to the end time.
2. **Two `.option scale` cards** (`scale_twice.cir`). Closed. Was silent. ngspice keeps
   the first, Sumac the last, with no warning. For `.temp` and for the option
   `gmin` both keep the last, and a parameter, model or subcircuit given twice
   gets a warning in Sumac. The kit sets `scale=1.0u`
   (`libs.tech/ngspice/all.spice`), and layouts extracted in 10 nm units set
   `scale=0.01u` after including it. `apll-vco` differs from ngspice by 44
   times the swing because of this (0.9 percent with the design's own card
   removed), and it is why Sumac runs `apll-pfd`, which ngspice rejects.
   Where: `Elaborator::option` in `crates/sumac-netlist/src/controls.rs`.
3. **Source currents ring at reltol 1e-5** (seen in `sbcs-mc`;
   `settled_current.cir` is a small deck of it). Closed. Was silent. From 5 us to 10 us nothing moves in that testbench. At its
   own tolerances Sumac reports a steady i(v_avdd) between -7.2 nA and
   -3.8 nA. At reltol 1e-5 it alternates between -7.18 uA and +7.17 uA at
   every step, as ngspice does at both tolerances (4.0 uA and 4.9 uA either
   way). i(v_isource) at the last time point is +0.36 nA and -3.6 nA in
   Sumac's two runs, -1.4 nA and -3.2 nA in ngspice's; its mean over those
   5 us is 0.46 nA and 0.38 nA in Sumac, 0.40 nA and 0.37 nA in ngspice.
   Where: the choice between the trapezoidal rule and the damped step in
   `Stepper::propose` (`crates/sumac-engine/src/tran.rs`, `pace.rings`).
4. **Netlists that Sumac refuses**, each with a clear error. Closed, the last
   of them, `mosfet_level1.cir`, with the model of SPICE level 1.
   - `resistor_noise_zero.cir`: `noise=0` on a resistor. Stops `efx-top`.
     Where: `params` in `crates/sumac-netlist/src/elements.rs`. With
     ` noise=0` deleted by hand Sumac completes the run: the output frequency
     in each of the five microseconds is within +0.026, -0.014, -0.003, -0.002
     and -0.002 percent of ngspice's.
   - `source_dc_without_value.cir`: `DC` with no value. Stops `biasgen`.
     Where: `read` in `crates/sumac-netlist/src/sources.rs`. With `DC 0`
     written by hand the node voltages are within 0.13 percent of ngspice at
     reltol 1e-5.
   - `resistor_model_unknown.cir`: a resistor model parameter Sumac does not
     know (`sw_et`). Stops `am-cmp-pex`, and makes
     `sky130_fd_pr__res_high_po` unusable with the library file
     `ngspice/sky130.lib.spice`. Where: `Card::read` in
     `crates/sumac-models/src/card.rs`.
   - `unconnected_net.cir`: a net that only passes between subcircuit ports,
     with no device on it. ngspice makes no node for it; Sumac makes one and
     stops because nothing sets its voltage. Stops `sbcs0-dc-vsweep` (the net
     `x` of that design). Where: `Elaborator::call` in
     `crates/sumac-netlist/src/elaborate.rs` makes a node for every net of a
     call.
   - `mosfet_level1.cir`: a level 1 MOSFET model. Where: `lower` in
     `crates/sumac-device/src/system.rs`. No testbench of the corpus has one.
5. **`.option rshunt` is ignored** (`option_rshunt.cir`), with a warning.
   Closed.
   Where: `Elaborator::unknown_option` in
   `crates/sumac-netlist/src/controls.rs`. The `sbcs` testbenches set it.
6. **With `uic`, the sample at t = 0 is all zeros** (`uic_first_sample.cir`),
   including nodes that a voltage source holds. Closed. Where: `start_transient` and
   `run_transient` in `crates/sumac-engine/src/lib.rs`. Xyce writes the same
   sample; ngspice writes none before its first step.
7. **Floating nodes** (`floating_gate.cir`). Closed. Sumac stopped where
   ngspice returns an arbitrary voltage. Now the charge of the node decides:
   it is zero, as after a slow rise of the supply, and a warning says so. ngspice
   gets the same voltage if its supply does rise slowly, and one that is 0.2 mV
   away from its `.op`.

## Differences that were explained

- `am-ldo-loop` (1.1 percent in the node voltages, 1.5 percent in a source
  current): `behavioural_r_model_tc.cir`. Sumac applies
  model temperature coefficients to a voltage-dependent resistor and warns;
  ngspice ignores them. It is deliberate. For `res_xhigh_po` at 27 C it moves
  the resistance by 0.495 percent. Run at 25 C, where the coefficients do
  nothing, the two agree within 1.3e-9. The same effect is the 0.03 percent of
  `am-ldo-enable` and the 0.47 percent in the supply current of
  `am-pll-pfd-cp-resolution`; both vanish at 25 C. Which of the two matches
  silicon was not established.
- `ldo12-bg` temperature sweep upward: the thermal shutdown is bistable.
  Going up in 0.5 C steps Sumac switches once, between 154 and 154.5 C.
  ngspice switches at 136 C and falls back for single points at 143 and
  147 C. Going down both switch back between 136 and 135.5 C (ngspice with
  the same two stray points). Where both are in the same state the reference
  voltage agrees within 5e-11 V. ngspice `.op` at 150 C, started from
  Sumac's solution, returns Sumac's state (tsd = 2.05e-8 V, every node
  within 9 pV): that state solves ngspice's equations too.
- `ldo-rl-casc` dc, `ldo-rl-top` dc and the supply sweep of `ldo12-bg` (†):
  ngspice could not solve some points of the sweep and wrote the end of a
  short transient instead ("Transient op"), in which the sources have their
  time-zero values, without an error. In `ldo-rl-casc` it did so 16 times at
  its default tolerances and 81 times at reltol 1e-5, and Sumac differs from
  those two runs at 16 and at 81 of the 301 points. Running the sweep in
  pieces places ngspice's substitutions at 0.02, 0.04, 0.05, 0.06 and 0.12 V,
  the first five of the 16. At the other 285 points the two agree within
  0.21 uV. In `ldo-rl-top` it is 3 substitutions and 3 differing points at
  reltol 1e-5 and none at the default tolerances; in `ldo12-bg` 2
  substitutions and 4 differing points of 101 at reltol 1e-5, none at the
  default tolerances. Sumac's two tolerances agree at every point of all
  three.
- `sbcs-dc-tsweep` (†, by currents): a self-biased current source, which has
  an off state. Sumac and each ngspice run give the same bias current at 35
  of the 37 temperatures. At -40 C ngspice lands in the off state at both
  tolerances (0.86 nA instead of 21.2 uA), and at -45 C at reltol 1e-5; at
  -35 C its default run substituted a transient. ngspice `.op` at -40 C
  started from Sumac's solution returns 21.196 uA: Sumac's state is a
  solution there.
- `sbcs-mc` (by currents): finding 3 above. ngspice differs from itself by
  more.
- `am-pll-pfd-cp-resolution`, first transient (by currents): every node of
  this deck is held by a source. The current of the divider input source
  differs by 1.6 percent in the spikes at the clock edges (ngspice with
  itself: 0.8 percent); final values agree to 12 digits.
- `efx-vco` (7 percent): the two oscillate with the same period within 0.005
  percent (4.45507 ns and 4.45484 ns over the second half of the run), but
  not in phase.
- `efx-div-f` (10 percent): the output has the same period, 343.75 ns, in
  ngspice and in Sumac at both tolerances, with its edges at other times.
- `am-sar-cdac` (ngspice with itself too): a glitch at 1 ns on nodes that
  move 10 mV in all. Sumac's two tolerances agree within 0.9 percent at
  every time, ngspice's within 19 percent. The rms difference between Sumac
  and ngspice is 0.27 percent.
- `am-cmp-kickback` (agrees; I err 6 percent): at the end of the run
  ngspice's supply current alternates between -62 uA and -119 uA at every
  step. Sumac gives the mean, -90.15 uA. This is why currents do not decide
  a row that has node voltages.

## Checked outside the harness

- `am-pll-vco` (agrees): the oscillator's period is 3.13314 ns in Sumac and
  3.13477 ns in ngspice: 0.05 percent. The harness's 0.7 percent would have
  passed any phase.
- `hdx-vco` (agrees): the oscillation dies out in both simulators. The row
  does not test an oscillator.
- `ldo12-dev` (ngspice fails on a diode of area zero): with an area and
  perimeter given to the transistor, ngspice solves the operating point and
  agrees with Sumac's result for the deck as written to 6 digits
  (i(vsd) = -0.357531 uA, i(vd2) = -2.58592 mA).
- `sbcs-dc-vsweep` (ngspice fails): ngspice `.op` at supplies of 3.6, 2.4,
  1.5, 1.2 and 1.0 V, started from Sumac's sweep, agrees with it within
  1.2e-4 of the bias current.
- Definitions given twice: a parameter, a model, a subcircuit, `.temp`, `.ic`,
  the option `gmin` and an element name. Sumac keeps what ngspice keeps and
  warns, or refuses where ngspice refuses. `.option scale` was the exception
  (finding 2).
- The cleaned decks of nine testbenches were compared with their sources line
  by line: element lines are passed on unchanged; only includes are rewritten,
  `.param mc_mm_switch=0 mc_pr_switch=0` is added, and the analysis card is
  written.

## Not compared

- Noise: one row (`ldo12-ea`), which agreed within 4e-6 at all 121
  frequencies. It no longer does, on purpose. Sumac now has the noise of
  transistors and of resistors with an equation that ngspice leaves out
  (`docs/spec/ngspice-numerics.md`, section 10.6), and its noise voltage in
  this row is up to 21 percent larger. With `version = 4.62` instead of 4.5 in
  the cards of the kit and `set enable_noisy_r` in `.spiceinit`, ngspice agrees
  with it within 2e-6. The other noise analyses belong to
  `efx-biasgen-noise`, which fails in both simulators because the cell
  library the harness builds has no `sky130_fd_sc_hd__diode_2`.
- `hdx-pll` reached the 300 s limit in ngspice, in Sumac and in the old
  engine.
- ngspice failures are missing subcircuits and models, syntax ngspice 47
  rejects, subcircuits called with the wrong number of nodes, and standard
  cells with transistors narrower than the model bins. ngspice ends several of
  them with a segmentation fault; Sumac names the card.
- The harness refuses `strongarm` and `doubletail` (a source that reads a
  file), `bgr-vsd-temp` (include missing) and `am-opamp-buf` (ambiguous
  include).
- Xyce was used only for the `uic` question. It does not read this kit's
  ngspice library.

## GF180MCU

54 testbenches from 32 public repositories, run on 2026-12-25 in ngspice 47 and
in Sumac (commit 0afee7e), each with one thread, on a busy machine (load
average 8 to 60). The kit is the foundry's repository of models at commit
84d7b62, without a change. ROOT holds `deps/gf180mcu/fd_pr`,
`deps/gf180mcu/designs` and `install/ngspice`:

    python3 -I tests/corpus/run.py --kit gf180 --root ROOT --work WORK --sumac SUMAC
    python3 -I tests/corpus/report.py WORK/results.json

A row is judged [as above](#how-a-row-is-judged), with these additions:

- ngspice begins a transient at the end of a short artificial one, and says so
  only in its log, if it finds no operating point. That is another start. Where
  it happened at reltol 1e-5 and not at the default tolerance, the reference is
  the default run. ‡ marks these rows.
- "V err, Sumac with itself" is Sumac's default run against its own run at
  reltol 1e-5.
- In a `.noise` deck ngspice gets `set enable_noisy_r`. Without it the kit's
  polysilicon resistors make no noise there.
- Three testbenches are there twice, as they come and with one more card: a
  `.nodeset` (`bulkldo-tran-start`) or a resistor from every node to ground
  (`mos-rvco-shunt`, `pll-post-shunt`). The other changes to the netlists are
  the notes in `testbenches.json`. Ten testbenches write the names of an older
  kit, and nine runs are shorter than their authors have them.

80 rows for 57 entries: 62 agree, 2 differ, 10 differ where ngspice differs
from itself too, 1 has no operating point at reltol 1e-5 in either, Sumac
stops in 2 that ngspice runs, and in 3 both stop. At the default tolerance no
transient that agrees is more than 1 percent from the reference in Sumac; in
ngspice 8 of the 30 are, by up to 47 percent.

| testbench | analysis | class | V err, default | V err, 1e-5 | V err, ngspice with itself | V err, Sumac with itself | I err, default | I err, 1e-5 | I err, ngspice with itself | ngspice s | Sumac s |
|---|---|---|---|---|---|---|---|---|---|---|---|
| opamp-autosizer#0 | op | agrees | 5e-14 | 5e-14 | 1e-15 | 0 | 2e-14 | 2e-14 | 4e-14 | 0.07 | 0.04 |
| opamp-autosizer#1 | ac | agrees | 0.0002 | 0.0002 | 2e-14 | 3e-15 | 0.0002 | 0.0002 | 2e-14 | 0.07 | 0.03 |
| opamp-autosizer#2 | tran | agrees | 9e-05 | 9e-05 | 9e-05 | 0.0001 | 0.1 | 0.004 | 0.1 | 0.09 | 0.02 |
| sar4-adc#0 | tran | differs (ng too) | 0.02 | 0.02 | 0.08 | 0.01 | 0.02 | 0.007 | 0.04 | 8.43 | 3.53 |
| sar4-ramp#0 | tran | differs (ng too) | 0.02 | 0.02 | 0.07 | 0.006 | 0.007 | 0.007 | 0.04 | 32.54 | 19.16 |
| flash-flash#0 | tran | agrees | 0.0001 | 0.0001 | 0.001 | 0.0001 | 0.02 | 0.001 | 0.01 | 11.68 | 2.77 |
| flash-comparator#0 | tran | agrees | 0.0008 | 0.0009 | 0.003 | 0.001 | 0.06 | 0.01 | 0.09 | 8.31 | 1.23 |
| flash-buffer#0 | tran | agrees | 9e-05 | 9e-05 | 9e-05 | 9e-05 | 0.002 | 0.002 | 0.001 | 0.11 | 0.04 |
| flash-buffer#1 | dc | agrees | 1e-09 | 1e-10 | 4e-07 | 1e-09 | 8e-10 | 2e-10 | 4e-07 | 0.09 | 0.03 |
| flash-encoder#0 | tran | agrees | 0.0005 | 0.0005 | 0.002 | 0.0008 | 0.02 | 0.02 | 0.05 | 5.48 | 1.39 |
| flash-sr-latch#0 | tran | agrees | 0.0003 | 0.0005 | 0.0007 | 0.0007 | 0.03 | 0.004 | 0.03 | 0.48 | 0.15 |
| flash-tt-um-tomprus00-flas#0 | tran | agrees | 0.0001 | 0.0001 | 0.02 | 0.0001 | 0.02 | 0.001 | 0.01 | 13.45 | 4.43 |
| cmp7t#0 | op | agrees | 1e-08 | 5e-12 | 1e-08 | 1e-08 | 8e-10 | 8e-10 | 1e-09 | 0.10 | 0.03 |
| cmp7t#1 | dc | agrees | 1e-06 | 2e-08 | 5e-05 | 1e-06 | 9e-09 | 9e-09 | 5e-07 | 0.18 | 0.04 |
| cmp7t#2 | tran | agrees | 0.0001 | 0.0001 | 0.0001 | 0.0001 | 0.01 | 0.007 | 0.006 | 0.11 | 0.05 |
| buck-driver#0 | tran | agrees | 0.004 | 0.0005 | 0.01 | 0.004 | 0.4 | 0.4 | 0.06 | 8.34 | 2.28 |
| cmos-vco#0 | tran | agrees | 0.003 | 0.002 | 0.004 | 0.003 | 0.2 | 0.2 | 4 | 1.72 | 1.49 |
| mos-rvco#0 | tran | Sumac fails ‡ | - | - | 0.5 | - | - | - | 2 | 13.34 | fail |
| mos-rvco-shunt#0 | tran | differs (ng too) | 0.9 | 0.08 | 0.3 | 1 | 0.09 | 0.04 | 1 | 1.63 | 0.90 |
| mos-vco#0 | tran | differs (ng too) | 0.04 | 0.2 | 0.04 | 0.2 | 0.2 | 0.01 | 0.01 | 33.57 | 6.90 |
| mos-cp#0 | tran | agrees | 7e-09 | 7e-09 | 8e-09 | 2e-11 | 3e-08 | 3e-08 | 5e-08 | 0.63 | 0.24 |
| mos-ota#0 | op | agrees | 9e-13 | 9e-13 | 1e-08 | 0 | 9e-09 | 9e-09 | 3e-08 | 0.09 | 0.05 |
| mos-ota#1 | dc | agrees | 1e-06 | 1e-06 | 3e-05 | 8e-08 | 9e-08 | 9e-08 | 3e-06 | 0.11 | 0.05 |
| mos-nolclk#0 | tran | agrees | 2e-12 | 2e-12 | 2e-12 | 2e-12 | 1e-07 | 1e-07 | 1e-08 | 12.01 | 2.00 |
| csringosc#0 | tran | no operating point ‡ | 0.02 | - | - | - | 0.007 | - | - | 3.23 | 0.85 |
| pll-post#0 | tran | Sumac fails ‡ | - | - | 0.0006 | - | - | - | 0.9 | 8.95 | fail |
| pll-post-shunt#0 | tran | agrees | 5e-11 | 5e-11 | 4e-11 | 4e-12 | 2e-05 | 5e-09 | 2e-05 | 10.09 | 0.90 |
| lpopamp-open-ac#0 | op | agrees | 9e-12 | 9e-12 | 5e-12 | 4e-16 | 2e-08 | 2e-08 | 1e-06 | 4.63 | 1.23 |
| lpopamp-open-ac#1 | ac | agrees | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 4.57 | 1.22 |
| lpopamp-tran-step-large#0 | tran | differs (ng too) | 0.004 | 0.02 | 0.1 | 0.01 | 0.04 | 0.03 | 0.4 | 6.46 | 2.00 |
| lpopamp-tran-sine#0 | tran | agrees | 0.003 | 0.003 | 0.002 | 0.0001 | 0.01 | 0.003 | 0.002 | 30.20 | 5.57 |
| lpopamp-noise#0 | noise | agrees | 0.0001 | 0.0001 | 1e-10 | 1e-13 | - | - | - | 2.89 | 1.49 |
| lvlshifter#0 | tran | agrees | 0.0001 | 0.0001 | 0.005 | 0.0002 | 0.003 | 0.002 | 0.6 | 0.12 | 0.03 |
| ota-proto#0 | op | agrees | 2e-08 | 2e-08 | 2e-08 | 0 | 5e-08 | 5e-08 | 2e-08 | 0.09 | 0.05 |
| ota-proto#1 | ac | agrees | 0.0005 | 0.0005 | 0.0004 | 0 | 3 | 3 | 6e+01 | 0.11 | 0.07 |
| cim-ro#0 | tran | agrees | 0.0001 | 0.0001 | 0.0001 | 0.0001 | 0.005 | 0.02 | 0.005 | 28.67 | 3.34 |
| cim-cim#0 | tran | agrees | 0.006 | 0.006 | 0.5 | 0.004 | 0.03 | 0.02 | 0.03 | 0.12 | 0.05 |
| cim-sa#0 | tran | agrees | 0.003 | 0.007 | 0.2 | 0.01 | 0.005 | 0.004 | 0.05 | 0.44 | 0.08 |
| cim-mma#0 | tran | agrees | 0.0001 | 0.0001 | 0.0001 | 0.0001 | 0.01 | 0.01 | 0.0001 | 0.41 | 0.05 |
| cim-top#0 | op | ngspice fails | - | - | - | - | - | - | - | fail | fail |
| cim-top#1 | tran | ngspice fails | - | - | - | - | - | - | - | fail | fail |
| cim-top#2 | tran | ngspice fails | - | - | - | - | - | - | - | fail | fail |
| mb-pll#0 | tran | differs ‡ | 0.08 | 0.09 | - | 0.003 | 0.3 | 0.3 | - | 3.31 | 1.15 |
| perceptron#0 | tran | agrees | 5e-08 | 2e-08 | 4e-08 | 5e-08 | 3e-08 | 3e-08 | 6e-08 | 0.95 | 0.12 |
| perceptron#1 | ac | agrees | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0.11 | 0.02 |
| perceptron#2 | dc | agrees | 7e-06 | 7e-06 | 9e-06 | 2e-08 | 5e-09 | 5e-09 | 9e-09 | 0.31 | 0.02 |
| perceptron#3 | dc | agrees | 1e-08 | 1e-08 | 5e-06 | 0 | 1e-08 | 1e-08 | 1e-08 | 0.19 | 0.02 |
| perceptron#4 | dc | agrees | 3e-06 | 3e-06 | 3e-05 | 2e-08 | 1e-08 | 1e-08 | 2e-08 | 0.29 | 0.03 |
| bulkldo-tran#0 | tran | differs (ng too) | 1 | 1 | 0.02 | 0.0005 | 1 | 1 | 0.02 | 0.14 | 0.03 |
| bulkldo-tran-start#0 | tran | differs (ng too) | 0.08 | 0.08 | 0.02 | 0.0003 | 0.009 | 0.005 | 0.02 | 0.14 | 0.04 |
| adc-col#0 | tran | agrees | 0.002 | 0.003 | 0.003 | 0.003 | 0.02 | 0.02 | 0.001 | 7.47 | 1.70 |
| adc-col#1 | op | agrees | 2e-06 | 2e-06 | 6e-07 | 1e-07 | 1e-08 | 1e-08 | 2e-08 | 0.06 | 0.02 |
| lna-core#0 | op | agrees | 7e-22 | 7e-22 | 0 | 0 | 1e-08 | 1e-08 | 0 | 0.09 | 0.03 |
| lna-core#1 | ac | agrees | 0.0002 | 0.0002 | 0 | 0 | 0.0003 | 0.0003 | 0 | 0.06 | 0.02 |
| avalon-nand#0 | tran | agrees | 6e-14 | 6e-14 | 6e-14 | 6e-14 | 3e-11 | 3e-11 | 0 | 0.06 | 0.02 |
| bgr-js-post#0 | op | agrees | 1e-10 | 1e-10 | 0 | 0 | 3e-09 | 3e-09 | 0 | 0.11 | 0.04 |
| bgr-js-post#1 | ac | agrees | 0.0003 | 0.0003 | 0 | 0 | 0.0004 | 0.0004 | 0 | 0.11 | 0.04 |
| bgr-js-post#2 | dc | agrees | 9e-08 | 9e-08 | 0 | 0 | 9e-09 | 9e-09 | 0 | 5.39 | 0.97 |
| mosbius-inv#0 | op | agrees | 4e-13 | 4e-13 | 0 | 0 | 2e-10 | 2e-10 | 0 | 0.06 | 0.02 |
| mosbius-inv#1 | tran | agrees | 0.0001 | 0.0001 | 0.0001 | 0.0001 | 0.002 | 0.002 | 0.0001 | 0.16 | 0.06 |
| 2am-bgr-startup#0 | tran | agrees | 0.001 | 0.0008 | 0.002 | 0.001 | 0.001 | 0.001 | 0.002 | 0.29 | 0.09 |
| 2am-bgr-noise#0 | op | agrees | 9e-08 | 5e-08 | 1e-08 | 4e-08 | 2e-08 | 2e-08 | 2e-08 | 0.20 | 0.06 |
| 2am-bgr-noise#1 | noise | agrees | 0.009 | 0.009 | 0.003 | 7e-05 | - | - | - | 0.30 | 0.06 |
| 2am-ldo-amp-ac#0 | op | agrees | 3e-09 | 3e-09 | 1e-09 | 2e-12 | 2e-08 | 2e-08 | 1e-08 | 0.24 | 0.07 |
| 2am-ldo-amp-ac#1 | ac | agrees | 8e-05 | 8e-05 | 4e-07 | 3e-08 | 0.0003 | 0.0003 | 8e-06 | 0.21 | 0.09 |
| 2am-ldo-startup#0 | tran | differs ‡ | 0.07 | 0.08 | - | 0.01 | 0.3 | 0.3 | - | 5.40 | 1.54 |
| 2am-opamp-step#0 | tran | agrees | 0.0001 | 0.0001 | 0.0001 | 0.0001 | 0.1 | 0.008 | 0.02 | 0.17 | 0.06 |
| 2am-sd-ota-ac#0 | op | agrees | 6e-05 | 6e-05 | 5e-05 | 3e-11 | 2e-10 | 2e-10 | 0 | 0.10 | 0.04 |
| 2am-sd-ota-ac#1 | ac | agrees | 0.008 | 0.008 | 0.01 | 6e-07 | 6e+10 | 6e+10 | 6e-07 | 0.11 | 0.03 |
| 2am-sd-ota-settle#0 | tran | agrees | 0.003 | 0.0004 | 0.07 | 0.003 | 0.02 | 0.009 | 0.4 | 17.08 | 11.60 |
| 2am-cp-startup#0 | tran | agrees | 0.0004 | 8e-05 | 8e-05 | 0.0004 | 0.01 | 0.003 | 0.3 | 2.09 | 0.38 |
| 2am-por-ramp#0 | tran | agrees | 0.0008 | 0.0004 | 0.02 | 0.001 | 0.002 | 0.002 | 0.5 | 7.00 | 3.02 |
| 2am-idac-cs#0 | dc | agrees, by currents | 1e-15 | 1e-15 | 0 | 0 | 5e-15 | 5e-15 | 0 | 0.06 | 0.02 |
| 2am-sram-read-snm#0 | dc | agrees | 6e-09 | 1e-10 | 1e-06 | 6e-09 | 8e-09 | 7e-10 | 2e-07 | 0.14 | 0.03 |
| 2am-sar-cmp#0 | tran | differs (ng too) | 0.001 | 0.4 | 0.4 | 0.4 | 0.03 | 0.09 | 0.1 | 1.57 | 0.28 |
| 2am-cmp-regen#0 | tran | differs (ng too) | 0.5 | 0.5 | 0.5 | 0.5 | 0.03 | 0.03 | 0.09 | 2.77 | 0.64 |
| 2am-rcosc#0 | op | agrees | 7e-11 | 7e-11 | 7e-13 | 0 | 2e-10 | 2e-10 | 1e-10 | 0.15 | 0.12 |
| 2am-rcosc#1 | tran | differs (ng too) | 0.007 | 0.02 | 0.03 | 0.01 | 0.04 | 0.05 | 0.6 | 1.51 | 0.83 |
| 2am-osc-xtal#0 | tran | agrees | 0.0005 | 0.0004 | 0.04 | 0.0005 | 0.03 | 0.01 | 0.3 | 2.07 | 0.35 |
| 2am-pll-top#0 | tran | agrees | 0.005 | 0.002 | 0.1 | 0.006 | 0.4 | 0.4 | 0.4 | 13.11 | 12.02 |

‡ ngspice found no operating point and began the transient at the end of a
short artificial one, at the tolerance named here. The reference is its other
run, if that one found an operating point: mos-rvco#0 (both), csringosc#0
(1e-5), pll-post#0 (both), mb-pll#0 (1e-5), 2am-ldo-startup#0 (1e-5).

### The rows that differ: who comes to whom

Both programs were run again with a tenth of the tolerance and a tenth of the
step, and further where that did not settle it. In no row did Sumac come to
ngspice's result while ngspice stood still.

| Row | What differs | What was found |
|---|---|---|
| `2am-ldo-startup`, `mb-pll` | a regulator's start, 0.076; a PLL's oscillator, 0.085 | The reference is ngspice's default run (‡), and it moves. At reltol 1e-3 with a tenth of the step and at 1e-4 it comes to Sumac's result: `vout_full` after 100 us is 0.2445 V in all of them and 0.3222 V in the run from the artificial start; the PLL's `row12` is 0.0015 apart at 1e-4 with a tenth of the step |
| `mos-rvco-shunt` | the period of a ring oscillator | Sumac: 13.952 ns at 1e-3, 14.002 at 1e-4, 14.011 at 1e-5. ngspice: 13.342, 13.934 and 13.998. Its default run is 4.7 percent fast |
| `2am-rcosc`, `mos-vco` | the phase of an oscillator | The period is the same, 24.2677 ns and 194.362 ns. The start is 1.6 ns and 1 ns apart, because a latch begins between its two states, where the first rounding error decides |
| `2am-sar-cmp`, `2am-cmp-regen` | a comparator's outputs before the first clock, 0.4 and 0.5 | The latch at the output begins at 1.366 V, between its states, and falls to either side. From the first clock on the two agree within 0.003 |
| `bulkldo-tran` | everything: 0.50 V at the output or -0.32 V | The regulator has two operating points and the deck does not say which. When the supply rises from 0 V both programs end at 0.50 V. With a `.nodeset` for that state (`bulkldo-tran-start`) 0.079 remains on one node, for the reason below |
| `sar4-adc`, `sar4-ramp`, `bulkldo-tran-start` | glitches, 0.02 and 0.08 | None of the transistors has `pd` and `ps`. ngspice then takes a negative side wall, `0 - w`, in forward bias, and Sumac takes none (`docs/spec/ngspice-numerics.md`, section 10.6). A `pfet_03v3` of 2/0.28 um loses 0.30 of its 0.96 fF that way. With `pd` and `ps` equal to the width in both programs the glitch of the converter's flip-flop is 2.1023 V in both, and the regulator's 0.079 becomes 0.0001. What is left in the converter is ngspice's step: node `d2` at 90.865 ns is 1.697, 1.677 and 1.671 V there with steps of 10, 5 and 1 ps, and 1.667, 1.670 and 1.670 V here |
| `lpopamp-tran-step-large` | one spike of 13.5 mV, by 0.2 mV | On a bias line, 2 ns wide. ngspice's own two runs are 0.1 apart |
| `csringosc` | no reference at 1e-5 | ngspice begins at the artificial start, Sumac stops with "no operating point". All currents there are picoamperes, and what rounding leaves in those through its wires of 5 ohm, 1e-17 A, moves a node by 0.1 mV: no iteration meets a tolerance of 3e-5 or less. At 1e-4 the two are 0.14 mV apart on one node |

Three rows agree and still have a cause worth knowing:

- `2am-bgr-noise`: 0.9 percent more noise here at low frequencies. It is the
  flicker noise that the kit gives its polysilicon resistors, and that ngspice
  leaves out for a resistor with an equation, `enable_noisy_r` or not. With
  `kf=0` in those models the two agree within 2e-4.
- `cim-cim` and `cim-sa`: 0.006 at reltol 1e-5. With a thirtieth of the step
  ngspice is 0.0001 from Sumac in the second (before: 0.0064), and with a
  twentieth of the step and a tenth of the tolerance 0.001 in the first.
- `2am-sd-ota-ac`: a source in series with 1e9 F, the usual way to open a loop
  for `.ac`. Sumac gives it a current of 440 A where 3 uA flow. That is
  rounding: the current is what remains of 6e18 siemens times the difference
  of two voltages that are equal to 16 digits. ngspice loses such currents too.
  In a circuit of seven elements neither has a correct digit above 1 kHz if
  the capacitor and the inductor have 1e6 F and 1e6 H or more. The node
  voltages are right.

### What stops

- `mos-rvco` and `pll-post` stopped in the version of this table with `no
  unique solution`, and start now. In both a net ends at gates and capacitors
  and has no path for direct current. In the first the subcircuit of the latch
  that should drive `q` and `qb` is empty. The second calls the extracted loop
  with its ports in another order than its definition, so that `vout` hangs on
  an input. Sumac says so, and lets the charge decide about the voltage of
  such a net, as after a slow rise of all sources. ngspice finds no operating
  point (‡) and simulates on from an artificial start, where such a net has
  another voltage. The rest comes out alike: at reltol 1e-5 the oscillator of
  `mos-rvco` has a period of 13.944 ns in Sumac and 13.931 ns in ngspice
  (13.943 and 13.488 at the default), and `vout` of `pll-post` is 1.326 and
  1.324 V, while its node `vpad` lies 1.4 V apart. `.options rshunt=1e15` lets
  both programs begin at the same operating point: `pll-post-shunt` agrees
  within 5e-11, `mos-rvco-shunt` is in the table above.
- `cim-top` calls a circuit of 45 ports with 53 nodes. Sumac says so, ngspice
  47 ends with a segmentation fault.
- As published, three testbenches are inside a subcircuit that nothing calls.
  Both programs ran them as an empty circuit without a word. Sumac now stops
  and says that the circuit has no elements.
- Sumac has no `portnum=` on a source, and refuses an `.ic` for a node that
  does not exist. ngspice 47 stops at `m=` on a MOS capacitor and, with its
  solver KLU, in `lvlshifter`, `2am-pll-top` and at some `.nodeset` cards. The
  notes in `testbenches.json` say which of the decks were changed for that.

### Not compared

- Of the 71 repositories in the manifest 39 gave no testbench. 18 of them have
  no netlist at all, only drawings, layouts or digital designs.
- Two testbenches of buck converters need the standard cells with nine tracks,
  of which no complete copy was found.
- No large circuit: the most devices are 3,184 (`lpopamp`), the most unknowns
  2,057 (`2am-pll-top`). Nine runs were cut to what ngspice does in a minute.
- Two noise analyses only. More is in `tests/kit/gf180.md`, device by device.
