# ngspice 47 numerical behavior: reference for the Sumac engine

Status: how ngspice computes, read from its source as a reference for our tests. Written 2026-12-22, before the engine was built, with later additions. The remarks that begin with "Sumac:" and section 10.4 are what was proposed then; [architecture.md](../architecture.md) describes what was built, and 10.6 lists where Sumac differs on purpose.
Source read: the ngspice 47 release. All line numbers are for that tree.

## 0. How to read this

### 0.1 Evidence tags

| Tag | Meaning |
|---|---|
| (citation only) | Read in the ngspice 47 source at the cited lines. |
| [B] | Also confirmed by running ngspice 46_1. |
| [R] | Also confirmed by a small Python replica written only from this reading: same number of points, rejections and Newton iterations as ngspice 46_1, and values equal to rounding. |
| [A] | My analysis or arithmetic from the cited code. Not executed unless it says so. |
| [U] | Not determined. |

The study was made without an ngspice 47 that runs. Later additions (in 1.2, 9.5 and 9.8) say where one was run. Every file that matters here is textually identical between 46 and 47 except those listed in 0.4, so [B] and [R] carry over to 47 except where 0.4 says otherwise. One exception is general: version 46 discards the result of every device convergence test, version 47 uses it (0.4, 2.4). Iteration counts tagged [B] or [R] therefore carry over only to circuits whose device tests pass trivially: R, C, L, K, V, I, linear E, F, G, H, and diodes and BJTs without `off`. With B sources (also behavioral R, C, L, see 9.1 to 9.3), MOSFETs, VDMOS or `off` devices version 47 can need more iterations. UNVERIFIED by execution.

### 0.2 Path shorthand

| Prefix | Directory |
|---|---|
| `ANA/` | `src/spicelib/analysis/` |
| `DEV/` | `src/spicelib/devices/` |
| `NI/` | `src/maths/ni/` |
| `SP/` | `src/maths/sparse/` |
| `KLU/` | `src/maths/KLU/` |
| `FE/` | `src/frontend/` |
| `INC/` | `src/include/ngspice/` |
| `PAR/` | `src/spicelib/parser/` |

Symbols: `h` = `CKTdelta`, the step being tried. `h1`, `h2` = `CKTdeltaOld[1]`, `[2]`, the previous accepted steps. `x[0]` = value in `CKTstate0` (current), `x[1]`, `x[2]` = one and two accepted points back. `rhs` = `CKTrhs`, `rhsOld` = `CKTrhsOld`.

### 0.3 Build configuration assumed

The numerics depend on compile-time flags. Default `configure` gives:

| Flag | Default | Consequence |
|---|---|---|
| `XSPICE` | on | Different breakpoint code in `dctran.c` (section 6), `rshunt` exists, `minbreak` default differs. |
| `KLU` | compiled in, not selected | Sparse 1.3 is the default solver at run time (`ANA/cktntask.c:143`). |
| `NEWCONV` | always (`INC/macros.h:19`) | Device current tests run in `CKTconvTest`, not inside the load functions. The `#ifndef NEWCONV` blocks in the load functions are dead code. |
| `PREDICTOR` | off | `NI/nipred.c` is not used. The code inside `#ifndef PREDICTOR` in the devices, which extrapolates device voltages, is active. `newtrunc` is unavailable. |
| `NEWPRED`, `NOBYPASS`, `CAPBYPASS`, `NODELIMITING`, `WANT_SENSE2` | off | |
| `XSPICE_EXP` | never defined | Supply ramping (`ramptime`) does not scale the sources. |
| `USE_OMP` | on (`configure.ac:1321-1326`) | BSIM model evaluation is threaded if the compiler supports OpenMP. Without it, as with Apple clang by default, the same code runs on one thread. Stamps are added serially in instance order afterwards (`DEV/bsim4v5/b4v5ld.c:65-83`), so results do not depend on the thread count. |
| `RFSPICE`, `OSDI` | on | |

### 0.4 Differences between ngspice 46 and 47 that matter here

Compared with the tag `ngspice-46` of the upstream repository. Identical: all of `NI/` except `niconv.c` (first row below), `niiter.c` (only frees a message string) and `nipzmeth.c` (pole-zero), all of `SP/`, `ANA/cktop.c`, `ANA/cktload.c`, `ANA/cktterr.c`, `ANA/ckttrunc.c`, `ANA/cktsetbk.c`, `ANA/cktntask.c`, `ANA/traninit.c`, `ANA/dctrcurv.c`, `ANA/acan.c`, `DEV/devsup.c`, all BSIM4v5 files, resistor, capacitor and inductor load and temperature files, `DEV/dio/diotemp.c`, `DEV/bjt/bjttemp.c`. `KLU/klusmp.c` differs only in checks for missing KLU objects. The changes in `ANA/cktsopt.c`, `FE/inp.c`, `FE/inpcom.c` and `FE/outitf.c` do not touch anything described here, except the last row below. Changed but not compared: the noise files of R, diode, BJT, VBIC, HICUM2, JFET and MOS1 to 3, the VDMOS model, and several XSPICE code models (`adc_bridge`, `dac_bridge`, `delay`, `d_source`, `d_state`, `xfer` and others).

| Item | ngspice 46 | ngspice 47 |
|---|---|---|
| **Device convergence tests** (2.4) | executed, but the count is overwritten with the return value 0 (`NI/niiter.c:288`): **no effect** | a failed test means not converged (`NI/niconv.c:82-95`) |
| B source convergence test | at `rhsOld`, always true | at `rhs` (`DEV/asrc/asrcconv.c:34-55`) |
| `pow(a,b)`, `a^b`, `a**b` in B sources, no compatibility mode | `abs(a)^b`: `pow(-8,3) = +512` [B] | `a > 0`: `a^b`. `a < 0`: `a^round(b)` if `b` is an integer within 10 ulp, else 0; so -512. `a = 0`: `pow` gives 0, `^` and `**` give the C result of `pow(0,b)` (`PAR/ptfuncs.c:68-121`). Slope: 7.9 |
| The same with `ngbehavior=hsa`, the mode open_pdks sets (1.5) | `pow(a,b)` is still `abs(a)^b`. `a^b`, `a**b`: `a^round(b)` for `a < 0`, 0 for `a = 0` [B] | `pow(a,b)` as in the row above; `a^b`, `a**b` as in 46 (`PAR/ptfuncs.c:95-105`) |
| `V PULSE`, PW absent or negative | 0 | `tstop` (0 if exactly five values are given) |
| `V PULSE`, PER absent or <= 0 | TR+TF+PW, so it repeats | `tstop`, so it is a single pulse |
| `I PULSE`, value 0 or negative | 0 meant "not given" (PW=0 became `tstop`); negative values accepted | same rules as `V PULSE` |
| `I PWL` | no `r=`/`td=`, old breakpoint code | same as `V PWL` |
| `I SFFM` | TD and PHASEM both read from the 6th value, PHASEC from the 7th; TD not applied | 6th value TD, 7th PHASEM, 8th PHASEC; output 0 up to TD (`DEV/isrc/isrcload.c:227-263`) |
| Transient, last step | equalizing rule could also halve the last step | extra test against `tstop` (`ANA/dctran.c:590-591`) |
| After a transient | `CKTag` kept its last value | `CKTag[0..1]` reset to 0 (`ANA/dctran.c:452`, `:911`, `ANA/optran.c:487`) |
| Diode, BJT, VBIC, JFET, JFET2, MES, MESA, HFET1/2, VDMOS in a DC sweep | charges integrated | no integration (`DEV/dio/dioload.c:661-662`, `DEV/bjt/bjtload.c:800-801`) |
| `C='expression'` (9.2) | 1 F auxiliary capacitor driven by an E source | 1 uF auxiliary capacitor, and 1e15 Ohm across the device (`FE/inpcom.c:6968-6990`) |

The same netlist can therefore give different waveforms in 46 and 47 when a PULSE has fewer than seven values. Always write all seven in conformance decks.

**Some SKY130 poly resistors change value between 46 and 47**, without a compatibility mode and with `hsa`. `res_high_po_0p35`, `_0p69`, `_1p41` and `_2p85` contain `pow(min(abs(v(r0,r1))-k,c),3)` with `k` = 1.7, 1.7, 1.4 and 1.6 V. For `abs(v) < k` the base is negative: 46 computes `abs(x)^3`, 47 computes `x^3`. Resistance in Ohm at 0.1 V and 27 C, no process or mismatch variation, `l` in um:

| Resistor | `l=1`: 46 | `l=1`: 47 | Change | `l=5`: 46 | `l=5`: 47 | Change |
|---|---|---|---|---|---|---|
| `_0p35` | 2073.8 | 1846.3 | -11.0 % | 6314.0 | 6212.2 | -1.6 % |
| `_0p69` | 1093.1 | 946.9 | -13.4 % | 2889.1 | 2859.9 | -1.0 % |
| `_1p41` | 599.1 | 528.6 | -11.8 % | 1427.9 | 1413.8 | -1.0 % |
| `_2p85` | 332.2 | 264.1 | -20.5 % | 715.8 | 702.2 | -1.9 % |
| `_5p73` | 124.5 | 124.5 | 0 | 350.3 | 350.3 | 0 |

The columns for 46 are measured [B], also with `hsa`. The columns for 47 are measured on 46_1 with `ngbehavior=lt`, where `pow()` is the same code as in 47 (compared as text), and agree with the card formula computed by hand; 47 itself was not run. The signed value is what the card says, and Xyce gives it too (`std::pow`, `Xyce/src/UtilityPKG/ExpressionSrc/ast.h:641-652`). In version 47 the wrong slope (7.9) adds an error to the small-signal conductance of these resistors: +14 % for `_2p85` with `l=1` at 0.5 V, +1 % with `l=5`. Sumac: `x^round(b)` for integer `b`, with the exact slope. A difference of this size against version 46 is not a Sumac error. The spot value 15.8379 uA for `res_high_po_0p35` in `sky130-dialect.md` is a version 46 value; the signed power gives 16.0974 uA.

### 0.5 License

ngspice itself is Modified BSD. The files in `KLU/` are LGPL (`COPYING:28-29`). For this document only the ngspice wrapper `KLU/klusmp.c` and the default settings `KLU/klu_defaults.c` were read. The formulas here are described in our own words and in mathematical form; do not paste ngspice code into Sumac without keeping its notice.

### 0.6 The facts that matter most

1. The answer ngspice reports is the solution of the **last but one** linear solve (2.6).
2. Convergence compares two successive solution vectors and, from version 47 on, the device terminal currents (0.4). There is **no Kirchhoff current law residual test** (2.4).
3. The iteration limit is never below 100. `itl4=10` and `itl2=50` do not limit anything (2.2).
4. Every transient point costs at least two complete load, factor and solve passes, also for a linear circuit (2.5).
5. The integration order is 1 or 2, never more, also with `method=gear maxord=6` (6.6).
6. The local truncation error test applies to **device charges and fluxes only**, omits a factor (k+1)!, and then allows `trtol=7` on top. The step it accepts can have a true local error near 5% of the capacitor current (6.8).
7. In practice accuracy comes from `tmax`, which defaults to `tstep` (6.1).
8. `SIN`, `EXP`, `SFFM` and `AM` sources set no breakpoints at all (7.8).
9. If plain Newton fails the order is: diagonal gmin, junction gmin, source stepping, pseudo-transient (section 3). All four are on by default.
10. A DC value written together with a waveform is ignored during `optran` and always ignored in `.tran` (3.8, 7.1).
11. The default `chgtol` weakens the step control for every charge below 1e-14 C. A node between two small SKY130 inverters holds less than that. With the error control alone, a 5-stage SKY130 ring oscillator runs 12.5% slow; with `chgtol=1e-20` the error is 0.18% [B] (6.8, 6.9).
12. S and W switches are always open in `.ac`, whatever the operating point says [B] (8.2).
13. The start file that open_pdks supplies for SKY130 changes the solver, the power functions, the DC sweep method and the BSIM4 parameter check [B] (1.5). With it, DC sweeps do not follow hysteresis (3.10).
14. The SKY130 poly resistors `res_high_po_0p35` to `_2p85` with 1 um length are 11 to 21 % lower in version 47 than in version 46 at 0.1 V (0.4).

## 1. Options and defaults

Defaults are set in `ANA/cktntask.c:93-144`, copied to the circuit by `ANA/cktdojob.c:52-120` at every run. The setter is `ANA/cktsopt.c:30-263`, the name table `ANA/cktsopt.c:264-384`.

### 1.1 Options that affect results

| Option | Default | Exact effect |
|---|---|---|
| `reltol` | 1e-3 | Newton node test, device current test, bypass, LTE (`CKTterr`), AC end tolerance. |
| `abstol` | 1e-12 A | Newton test on branch currents, device current test, `CKTterr`. Also used, dimensionally wrong, as the floor on the divided difference (6.8). |
| `vntol` | 1e-6 V | Newton test on node voltages, bypass. |
| `chgtol` | 1e-14 C | `CKTterr` only: `reltol*max(abs(q), chgtol)/h`. Applied in webers to inductor flux. |
| `trtol` | 7 | Multiplier in `CKTterr`. Forced to 1 when the netlist contains an XSPICE `A` device, unless `set xtrtol=<int>` is given (`ANA/cktdojob.c:81-91`). A value of 1 or less is left alone in both cases. |
| `gmin` | 1e-12 S | Added by the device models across pn junctions. Not a node shunt. |
| `gshunt` | 0 | Diagonal conductance to ground. **Has no effect in a plain run**, see 1.4. |
| `rshunt` | off | Conductance `1/rshunt` from every voltage node, internal device nodes included, to ground, in every analysis. Must be > 1e-30. XSPICE builds only (`ANA/cktsopt.c:244-252`, `ANA/cktsetup.c:122-147`, `ANA/cktload.c:109-115`, `ANA/acan.c:443-448`). Sumac does the same. |
| `cshunt` | -1 (off) | At parse time adds a linear capacitor from every node then known to ground (`PAR/inppas4.c:29-94`). Internal device nodes are created later and get none. Must be > 0 (`FE/inp.c:472-487`). Sumac does the same, and accepts a value given by an expression, which ngspice ignores. |
| `rseries` | off | At parse time puts a resistor in series with every inductor line: L from the first node to a new node, R from there to the second node. Without a value 1 mOhm (`FE/inpcom.c:7745-7820`). Sumac refuses the option. |
| `pivrel` | 1e-3 | Sparse: relative threshold when choosing or re-checking a pivot. KLU: partial pivoting tolerance. |
| `pivtol` | 1e-13 | Sparse: absolute filter on pivot candidates, waived as a last resort (2.7). Ignored with KLU. |
| `itl1` | 100 | Iteration limit for the first operating point attempt. Values below 100 are raised to 100 (2.2). |
| `itl2` | 50 | Passed to every gmin and source step and DC sweep point, where it is raised to 100. Its value still matters in the step control of 3.2, 3.4 and 3.5 (`itl2/4`, `3*itl2/4`). |
| `itl3`, `itl5` | none | Ignored with the warning "currently unsupported" (`ANA/cktsopt.c:83-84`, `:88-89`) [B]. Written with a brace expression (`itl3={x}`) the card becomes an error and the circuit is not run, and so does a card with a brace expression and any unknown option (`PAR/inpdoopt.c:54-58`, `FE/inp.c:1477-1510`) [B]. An unknown option on a card without braces gives no message [B]. |
| `itl4` | 10 | Passed for each time point, where it is raised to 100. No effect below 100. |
| `itl6` | alias | Same as `srcsteps` (`ANA/cktsopt.c:296`). |
| `method` | trap | Accepts any string starting with `trap`, or exactly `gear` (`ANA/cktsopt.c:141-147`). |
| `maxord` | 2 | Clamped to 1..6. `1` gives backward Euler. Values above 2 change nothing (6.6). |
| `xmu` | 0.5 | Trapezoidal weighting. 0 = backward Euler, 0.5 = trapezoidal (6.6). |
| `minbreak` | 0 | 0 means `10*delmin` with XSPICE, `5e-5*tmax` without (`ANA/dctran.c:160-169`). Acts only on analyses started from dot cards (1.5). |
| `temp`, `tnom` | 27 C | Given in Celsius, 273.15 is added (`ANA/cktsopt.c:71-76`). |
| `bypass` | 0 | Integer. Non-zero lets devices reuse the previous evaluation (4.6). |
| `noopiter` | 0 | Skip the first plain Newton attempt (3.1). |
| `gminsteps` | 1 | 0 = no gmin stepping, 1 = dynamic then junction gmin, N > 1 = fixed N-step (3.1). |
| `gminfactor` | 10 | Step factor for gmin stepping. |
| `srcsteps` | 1 | 0 = none, 1 = adaptive (Gillespie), N > 1 = N equal steps. |
| `nodedamping` | 0 | Voltage step damping in DC (2.8). |
| `epsmin` | 1e-28 | Lower limit for the diode saturation current and knee currents. |
| `defl`, `defw` | 1e-4 m | MOSFET defaults. Resistors use their own 10e-6 m. |
| `defad`, `defas` | 0 | Bug: `defas` writes the drain default, the source default cannot be set (`ANA/cktsopt.c:111-113`). |
| `oldlimit` | 0 | Changes limiting in MOS1/2/3/6/9, SOI3 and VDMOS only. BSIM ignores it. Like `minbreak`, acts only on analyses started from dot cards (1.5). |
| `ltereltol`, `lteabstol`, `ltetrtol`, `newtrunc` | 1e-3, 1e-6, 500, 0 | Voltage-based LTE. Only in `PREDICTOR` builds; otherwise a warning is printed (`ANA/cktsopt.c:199-207`). |
| `absdv`, `reldv` | 0.5, 2.0 | Stored, used nowhere. |
| `convlimit`, `convstep`, `convabsstep` | on, 0.25, 0.1 | Input limiting for XSPICE code models only. |
| `ramptime` | 0 | Only sets one breakpoint (`ANA/dctran.c:220-221`). No source is ramped (0.3). |

`delmin` is not an option: `1e-11*tmax` (`ANA/traninit.c:36`).

### 1.2 Limits on component values

- Resistor instance value: `0 <= R < 1e-12` becomes `+1e-12`, `-1e-12 < R < 0` becomes `-1e-12` (`DEV/res/resparam.c:15`, `:43-50`). The limit applies when the value is set, before temperature and `scale`.
- No value and no usable geometry: 1 mOhm (`DEV/res/restemp.c:75-79`).
- Diode saturation current: at least `epsmin` before area scaling (`DEV/dio/diosetup.c:229-231`).
- BSIM4 internal resistances: see the BSIM4 specification; not covered here.
- **BSIM4v5 parameter check** (`DEV/bsim4v5/b4v5check.c`, called for each instance at the end of every temperature calculation, `DEV/bsim4v5/b4v5temp.c:1825`). It tests the binned values, and it changes them instead of only warning:
  - Always: `ckappas`, `ckappad` below 0.02 become 0.02. `cgdo`, `cgso`, `cgbo`, `ntnoi` below 0 become 0. With `tnoimod=1`: `tnoia`, `tnoib`, `rnoia`, `rnoib` below 0 become 0. `mjs`, `mjsws`, `mjswgs`, `mjd`, `mjswd`, `mjswgd` are limited to 0.99. `ngcon` other than 1 or 2 becomes 1. With `wpemod=1`: `scref <= 0` becomes 1e-6; `sca`, `scb`, `scc`, `sc` below 0 become 0.
  - With `paramchk=1`, the default (`DEV/bsim4v5/b4v5set.c:84-85`): `a2 < 0.01` becomes 0.01; `a2 > 1` becomes 1 and sets `a1 = 0`. `prwg`, `rds0`, `rdswmin` below 0 become 0. `rdsw < 0` sets `rdsw` and `rds0` to 0. With `vtl > 0`: `xn < 3` becomes 3 and `lc < 0` becomes 0.
  - 44 conditions end the simulation, for example `pclm <= 0`, `dsub < 0`, `delta < 0`.
  - `set ng_nomodcheck` switches all of this off, the fatal conditions included (`:43`).
  - **The check is skipped when the model name equals, or is the beginning of, the name checked last** (`:46-55`, a static variable; the same in `DEV/bsim4/b4check.c:50-59`, not in BSIM4v6, BSIM4v7 and BSIM3). The changed values live in the size-dependent parameters, which every temperature calculation builds anew (`b4v5temp.c:142-148`). So only one size per model is corrected, that of the last instance in the netlist. In a circuit with a single BSIM4v5 model the correction is gone from the second analysis on.
  - SKY130 `nfet_20v0_reverse_iso` is the only one of the 6085 BSIM4 cards in the copy of the kit read here that violates a limit: `prwg = -0.26`, and because of `prt = 9000` also `rdswmin < 0` below 30 C. (Script [A]: every value-changing rule for card parameters and most fatal ones; nominal values, corners of each bin, -40, 27 and 125 C.) Its MOSFET card alone, w=30u, l=1.5u, 5 V on gate and drain [B]:
    - 27 C: three `op` commands in a row give 9.79, 16.39 and 16.39 mA. Two devices with w=30u and w=30.001u give 16.39 and 9.79 mA in the same `op`. With `ng_nomodcheck` the current is always 16.39 mA.
    - -40 C: the first `op` gives 12.86 mA, the second finds no operating point with any method. With `ng_nomodcheck` the first one fails too, at -30 C and below.
    - Which values the fit of this card expects is UNVERIFIED; the IV files next to it are ngspice output. The model library of open_pdks does not include the device.
  - Sumac: one rule for every size, temperature and analysis, and a message. To match runs made with the start file of open_pdks (1.5), leave the value unchanged. Set `ng_nomodcheck` in reference runs.
  - Every limit gives a message, those of the first group included, and with them the ones that ngspice sets elsewhere: `pbs` to `pbswgd` at least 0.1, `ijthsfwd` and `ijthdfwd` above 0, `kvsat` between -1 and 1, `lc` and `wlod` not negative, with `rdsmod=1` the values of `rdw`, `rsw`, `rdwmin` and `rswmin` at the temperature of the run not negative (`b4v5temp.c:1048-1064`), and for version 4.6 `cjsws`, `cjswd` and `jtweff` not negative. So do the limits on what the temperature makes of the junctions (`b4v5temp.c:199-297`): saturation current densities `jss` to `jswgd` below 0 become 0, about which ngspice says nothing; capacitances `cjs` to `cjswgd` that `tcj`, `tcjsw` or `tcjswg` would make negative become 0; potentials `pbs` to `pbswgd` below 0.01 V become 0.01 V. `set ng_nomodcheck` switches off neither these nor the limits of `rdw` to `rswmin`, which are not part of the check; for them the message of Sumac ends with 'as by ngspice', for the limits of the check with 'as by ngspice without 'set ng_nomodcheck''. With each of them Sumac equals ngspice as closely as for a card in range. ngspice applies most of the others only after it has used the value for the first size, so a run with one transistor shows the difference (run with ngspice 47, one analysis per run): with `cgdo=-1e-10` the AC currents of Sumac differ by 4.3e-3 of the largest from those of ngspice, with or without its check, for 4.5 and 4.6 cards; with `sca`, `scb` or `scc` = -1 on a 4.5 card the DC current differs by 3.7e-2, 2.4e-1 and 1.4e-1. For `mjs` to `mjswgd` above 0.99, `ckappad` below 0.02, `rnoib` below 0, and on a 4.6 card `rnoia` below 0, Sumac equals ngspice with its check as closely as for a card in range. (The noise of a 4.5 card differs on purpose, 10.6. With `rnoia=-0.5` and its check ngspice gives NaN there.) The cards of SKY130 violate none of these limits, as said above.
- **BSIM3 3.2 parameter check** (`DEV/bsim3v32/b3v32check.c`, called for each new size in every temperature calculation, `DEV/bsim3v32/b3v32temp.c:677`). With `paramchk=1`, which is not the default here (`DEV/bsim3v32/b3v32set.c:57-58`), it changes values (`b3v32check.c:323-369`): `a2 < 0.01` becomes 0.01; `a2 > 1` becomes 1 and sets `a1 = 0`; `rdsw < 0` sets `rdsw` and `rds0` to 0; `0 < rds0 < 0.001` becomes 0; `cgdo`, `cgso`, `cgbo` below 0 become 0, the values of their default formulas included, because the overlap capacitances are computed after the check (`b3v32temp.c:683-687`). `set ng_nomodcheck` switches it off. A card with `k1=0.5 k2=0 paramchk=1 a2=0.005`, w = l = 1u, at Vds = 1.8 V, Vgs = 1.5 V, Vbs = -0.5 V carries 1.5219 uA with the check and 0.7696 uA without (run with ngspice 47). No BSIM3 card of SKY130 sets `paramchk`.
  - Sumac: a card with `paramchk=1` gets the same repairs and a message for each; `crates/sumac-models/tests/bsim3.rs` has the numbers of ngspice.

### 1.3 Differences between Sparse 1.3 and KLU

| Aspect | Sparse 1.3 (default) | KLU (`.options klu`) |
|---|---|---|
| Diagonal gmin | Added to the pivot positions after column pre-ordering, so it also lands on the +/-1 entries of voltage source branch equations | Added to structural diagonals of the original matrix |
| Effect of a 0.01 S diagonal gmin on a 5 V source | node = 5/1.01 = 4.9505 V [B] | node = 5.0 V [B] |
| `pivtol` | used | ignored |
| `pivrel` | re-checked at each reorder request | partial pivoting tolerance, checked only at a full factorization |
| Singular refactorization | Request a reorder, then **reload the devices and repeat** (`NI/niiter.c:196-207`) | Full factorization of the same matrix in the same iteration (`NI/niiter.c:161-195`) |
| `.ic`/`.nodeset` on a node without a diagonal entry | entry is created | error `E_NOMEM` after a warning (`ANA/cktic.c:30-45`, `:53-68`) |
| Noise, pole-zero | supported | refused with an error [B for noise] |
| Scaling, ordering | none, Markowitz | row maximum scaling, block triangular form plus AMD (`KLU/klu_defaults.c`) |

`klu_memgrow_factor` is broken: it stores the result of a comparison with 1.2 (`ANA/cktsopt.c:186-188`).

Because of the first row, an operating point found through gmin stepping passes through different intermediate states with the two solvers. The final answer is the same, since the last solve uses `diagGmin = gshunt`.

### 1.4 The two gmins

| Name | Field | Where it goes | Changed by |
|---|---|---|---|
| Junction gmin | `CKTgmin` | Inside device models, in parallel with each pn junction | option `gmin`, `new_gmin` (3.4) |
| Diagonal gmin | `CKTdiagGmin` | Added to every matrix diagonal just before factorization (`KLU/klusmp.c:574-626`, `:757-811`) | only the stepping routines of `ANA/cktop.c` |

`CKTdiagGmin` starts at 0 (`DEV/cktinit.c:77`) and is assigned only in `ANA/cktop.c`. `.options gshunt=G` sets only `CKTgshunt` (`ANA/cktdojob.c:73`), which the stepping routines later copy into `CKTdiagGmin`. Consequences, both [B]:

- If plain Newton converges, `gshunt` is never applied, not in the operating point and not in the transient.
- If a stepping routine ran, `diagGmin = gshunt` stays on for the rest of the run.
- Gillespie source stepping leaves `diagGmin = gmin` on (`ANA/cktop.c:643`), also with `gshunt=0`. A 1 TOhm/1 TOhm divider then shows 0.5 at the operating point and drifts to 0.3333 in the following transient.
- OSDI (Verilog-A) devices receive `max(CKTgmin, CKTdiagGmin)` as their `gmin` (`src/osdi/osdiload.c:41-42`). Diagonal stepping and a leftover `diagGmin` therefore also change their model equations.

Sumac should implement a node shunt as an ordinary element that is either always present or never present.

### 1.5 How option values reach the engine

- Integer options are rounded with `floor(v+0.5)`.
- Duplicates: with several `.options` cards the **last** card wins. Inside one card the **first** occurrence wins: `.options reltol=1e-3 reltol=1e-5` uses 1e-3 [B].
  This holds for the options of `cktsopt.c` (`temp`, `tnom`, `gmin`, the tolerances, `method`, `rshunt`). A card with an expression in braces or single quotes takes the other route described below and is applied **before** all plain cards, wherever it stands; among and inside such cards the last value wins [B].
- Four options are read elsewhere, and there the **first card** wins [B]: `scale` (`FE/inp.c:903-917` runs through the list that `inp_getopts` has reversed, so the first card is set last), `seed` and `cshunt` (`eval_opt`, `FE/inp.c:429-489`, same list), and `wnflag` (`cp_getvar` takes the first match). Inside one card the first `scale`, `seed` or `cshunt` wins, but the last `wnflag`. Only `seed` and `cshunt` give a warning. `scale`, `seed` and `wnflag` with an expression stop the run ("unknown option").
- "First" and "last" refer to the text with every `.include` and `.lib` section in its place. An `.option` card inside a subcircuit counts like any other at its place, unless nothing calls the subcircuit: then it is removed (`FE/inpcom.c:3263-3385`), except in a deck that has an `.if` anywhere. Cards inside `.if` count whatever the condition says; `.temp` respects the condition [B].
- The first line of a deck is its title, and a card on it does not count, with two exceptions [B]: a line that starts with `.inc` is an include like any other, and one that starts with `.lib` and names a file and a section is read as well. ngspice looks for the files while it reads the lines (`FE/inpcom.c:1493`, `:521`) and sets the title aside afterwards. With a blank or a tab before the card, or with `.lib` and a single word, the line is only the title; so are `.param`, `.option`, `.temp`, `.model` and `.global`. 1 V over 1 kOhm in the deck and 1 kOhm in the file named on the first line gave -2 mA, and -1 mA with a blank before the card. Sumac reads the same two cards and warns about every other card on the first line (`crates/sumac-netlist/src/deck.rs`).
- `.temp` wins over every `.option temp`, and the last `.temp` counts (`FE/inp.c:1165-1201`) [B]. That loop runs after the subcircuits have been expanded: a `.temp` inside a subcircuit stands where the subcircuit is called, once for each call that is made, and not where it is written. Of a definition with `.temp 50`, a call of it and a `.temp 100` at the top level, the top-level card counts only if it follows the call, wherever the definition is; 12 arrangements were run, also with two subcircuits and with a call from another subcircuit [B]. A `.temp` in a branch of `.if` that is not taken, or in a subcircuit whose only call is in such a branch, does not count [B].
- Sumac follows all of this (`crates/sumac-netlist/src/options.rs`) and warns about every value that differs from the one that counts, with both places. It departs in five points: an expression is accepted for `scale`, `seed` and `wnflag`; an option inside `.if` counts only if its branch does, with a warning; a card in a subcircuit that nothing calls never counts, with a warning; a `.temp` inside a subcircuit that is called is an error, because the reader keeps the order of the text and not the places of the calls; and a temperature is read like every other number. `.temp 50c`, `.temp 0.05k`, and `.temp p` or `.option temp=p` after `.param p=50`, are 50 C in Sumac. ngspice prints "Could not set temperature to 50c" (for `.option temp=p`: "bad type given for option temp") and runs at 27 C; it reads `.temp {p}`, `.option temp=50c` and `.option temp=0.05k` as 50 C [B].
- `cp_init` runs the command `optran 1 1 1 100n 10u 0`. When a circuit is loaded, those values overwrite `noopiter`, `gminsteps` and `srcsteps` (`ANA/optran.c:85-91`), then the `.options` cards are applied again and win. Options written with a parameter expression in braces take another route: `reltol={x}` works, but `noopiter={x}` has no effect because the `optran` values are written after it [B]. The same holds for `gminsteps` and `srcsteps` [A].
- Options set in `spinit` or `.spiceinit` are applied before those of the circuit: `.options sparse` in a deck overrides `option klu` in the start file [B].
- **The start file of open_pdks for SKY130** (`libs.tech/ngspice/spinit`) contains `set ngbehavior=hsa`, `set ng_nomodcheck`, `set num_threads=8`, `option noinit`, `option klu` and `set skywaterpdk` (read by neither 46 nor 47). The file in `libs.tech/combined` sets only `ngbehavior=hsa` and `ng_nomodcheck`. A run with the first file differs from a default run in four points that change results [B]: KLU instead of Sparse 1.3, so `.noise` is refused (1.3); other rules for powers (0.4, 7.9); DC sweeps that ignore the previous point (3.10); no BSIM4 parameter check (1.2). Record the start file with every reference result.
- An analysis typed as a command (`tran ...`) runs with a copy of the options from which `minbreak`, `oldlimit` and `delmin` are missing (`ANA/cktntask.c:36-88`). With `.options minbreak=0.5u` one test circuit gave 208 points with a `.tran` card and `run`, but 239 with the command `tran`, the same as without the option [B].
- Analyses run in a fixed order, not in file order: AC, DC sweep, OP, TRAN, PZ, TF, DISTO, NOISE, SENS, SP (`ANA/analysis.c:36-59`, `ANA/cktdojob.c:176-213`). `CKTrhsOld` is not cleared between them, so an earlier analysis changes the starting guess of a later one in every place where a device reads `CKTrhsOld` before its first solve.

### 1.6 Physical constants

| Constant | Core (`INC/const.h`) | BSIM4v5 (`DEV/bsim4v5/b4v5temp.c:25-43`, `b4v5ld.c:30-38`) |
|---|---|---|
| q | 1.6021766208e-19 C | 1.60219e-19 C |
| k | 1.38064852e-23 J/K | 1.3806226e-23 J/K |
| k/q | 8.6173303e-5 V/K (computed) | 8.617087e-5 V/K |
| 0 C | 273.15 K | same |
| REFTEMP | 300.15 K | 300.15 K |
| eps0 | 1/(mu0*c^2), mu0 = 4*pi*1e-7 | 8.85418e-12 F/m |
| eps_Si | not used | 1.03594e-10 F/m |
| pi | `M_PI` | 3.141592654 |

`CONSTvt0 = k*300.15/q` = 0.0258649 V in core constants. BSIM models must use their own constants to match the foundry's extraction, so keep these per model, not global.

## 2. The Newton loop

### 2.1 State

- `rhs`, `rhsOld`: two solution vectors, index 0 is ground. Pointers are swapped, not copied.
- `state0..state7`: per-device storage. `state0` is written by the load functions, `state1` is the last accepted time point, and so on. `max(2, maxord)+2` vectors exist (`ANA/cktsetup.c:192-194`), rotated by pointer.
- `mode`: one analysis bit plus one initialization bit (`INC/cktdefs.h:171-199`).

| Analysis bit | Value | Initialization bit | Value |
|---|---|---|---|
| `MODETRAN` | 0x1 | `MODEINITFLOAT` | 0x100 |
| `MODEAC` | 0x2 | `MODEINITJCT` | 0x200 |
| `MODEDCOP` | 0x10 | `MODEINITFIX` | 0x400 |
| `MODETRANOP` | 0x20 | `MODEINITSMSIG` | 0x800 |
| `MODEDCTRANCURVE` | 0x40 | `MODEINITTRAN` | 0x1000 |
| `MODEDC` = the three above | 0x70 | `MODEINITPRED` | 0x2000 |
| `MODEUIC` | 0x10000 | mask `INITF` | 0x3f00 |

### 2.2 The loop

`NIiter(maxIter)`, `NI/niiter.c:28-368`:

```text
if maxIter < 100: maxIter = 100                                  # :38-39
if mode has TRANOP and UIC:                                      # :41-47
    swap(rhs, rhsOld); load(); return OK                         # no solve at all
iterno = 0; ipass = 0
loop:
    noncon = 0
    load()                      # reads rhsOld and states, writes matrix, rhs, state0; may raise noncon
    iterno += 1
    if first time ever: preorder()                               # Sparse column swaps, :94-105
    if INITJCT or (INITTRAN and iterno == 1): reorder = true     # :107-111
    if reorder:
        order_and_factor(pivtol, pivrel, diagGmin)               # error -> return it
        reorder = false
    else:
        factor(diagGmin)
        if singular:
            KLU:    full factorization of the same matrix now; error -> return it
            Sparse: reorder = true; continue                     # reload everything, :196-207
    solve(rhs)                                                   # rhs is now the new iterate
    rhs[0] = rhsOld[0] = 0
    if iterno > maxIter: return E_ITERLIM                        # :271-285
    if noncon == 0 and iterno != 1: noncon = convergence_test()  # 2.4
    else:                           noncon = 1                   # :287-290
    if nodedamping: damp()                                       # 2.8
    # state machine
    INITFLOAT:   if MODEDC and hadNodeset:                       # :326-336
                     if ipass: noncon = ipass
                     ipass = 0
                 if noncon == 0: return OK                       # before the swap
    INITJCT:     mode = INITFIX; reorder = true
    INITFIX:     if noncon == 0: mode = INITFLOAT
                 ipass = 1
    INITSMSIG:   mode = INITFLOAT
    INITTRAN:    if iterno <= 1: reorder = true
                 mode = INITFLOAT
    INITPRED:    mode = INITFLOAT
    swap(rhs, rhsOld)                                            # :363
```

Exact edge cases:

- The limit test comes after the solve and before the convergence test. `maxIter+1` load/factor/solve passes are made and the last one is thrown away even if it had converged.
- The limit counts iterations of this call only.
- After `reorder` is set by the `INITTRAN` branch, the second iteration of the first time point is also an `order_and_factor`.
- On the Sparse singular path the state machine is not advanced: the same initialization mode is loaded again.
- `E_ITERLIM` returns without swapping, so `rhsOld` keeps the second last iterate. Callers that retry must restore their own copy. `ANA/dctran.c` does not (6.3).
- After a failed KLU refactorization the reorder flag stays set (`NI/niiter.c:171`), so the next iteration is a complete factorization too.

### 2.3 Order inside one load

`CKTload`, `ANA/cktload.c:53-180`:

1. Clear `rhs` and the matrix.
2. Call every device type's load in the fixed order of the device table.
3. Add `rshunt` to its diagonals.
4. If `MODEDC`: apply `.nodeset` (only in `INITJCT` and `INITFIX`) and `.ic` (only with `MODETRANOP` and without `UIC`). Section 5.

`diagGmin` is not part of the load. It is added by the factor call.

### 2.4 Convergence test

`NIconvTest`, `NI/niconv.c:20-99`. All conditions must hold, `new = rhs[i]`, `old = rhsOld[i]`:

1. No `new` is NaN.
2. Voltage unknowns: `|new-old| <= reltol*max(|old|,|new|) + vntol`.
3. All other unknowns (branch currents, and also internal unknowns not declared as voltages): `|new-old| <= reltol*max(|old|,|new|) + abstol`.
4. `CKTconvTest` (`ANA/cktop.c:125-146`): each device type with a test function. It stops at the first type that reports non-convergence. In version 46 the result is discarded (0.4).

It is entered only when no device raised `noncon` during the load (its limiter was active) and this is not the first iteration.

Device tests. Common form: `|i_hat - i| > reltol*max(|i_hat|,|i|) + abstol` means not converged (`>=` for some currents, for example all of BSIM4v5 except the body current). `i` is the current evaluated at the limited voltages in `state0`. `i_hat = i + sum(g_k * dv_k)`, with `dv_k` = voltage from `rhsOld` (from `rhs` where the table says so) minus voltage in `state0`.

| Device | Currents tested | Source |
|---|---|---|
| Diode | total current, or bottom and sidewall separately with RSW | `DEV/dio/dioconv.c:36-83` |
| BJT | collector and base | `DEV/bjt/bjtconv.c` |
| BSIM4v5 | drain, source/drain resistor currents (rdsMod), gate-source, gate-drain, gate-bulk tunneling, body. Skipped for `off` devices in `INITFIX` | `DEV/bsim4v5/b4v5cvtest.c:46-198` |
| Other BSIM, BSIMSOI, HiSIM, VBIC, HICUM2 | the same idea, voltages from `rhsOld` | `*cvtest.c`, `vbicconv.c`, `hicum2conv.c` |
| MOS1, 2, 3, 6, 9, SOI3 | drain and bulk current, voltages from **`rhs`** | `DEV/mos1/mos1conv.c:36-94` |
| VDMOS | drain current, voltages from **`rhs`** (the `gm` term has the wrong sign); body diode, voltage from `rhsOld` | `DEV/vdmos/vdmosconv.c:34-107` |
| B source | value of the bare expression (without `tc`, `m`, `srcFact`) at **`rhs`** against its value at `rhsOld` in the last load. Floor `vntol` for V outputs, `abstol` for I outputs | `DEV/asrc/asrcconv.c:34-55` |
| XSPICE models | states registered with `cm_analog_converge`: value now against the value at the previous test. No model shipped with ngspice registers one | `src/xspice/mif/mifconvt.c:105-145` |
| R, C, L, K, V, I, E, F, G, H, switches, JFET, MESFET, HFET, transmission lines | none | |

What this test really does [A]: for the devices that use `rhsOld`, `state0` was computed from the same `rhsOld` in the load just before, so every `dv_k` is zero unless a limiter changed that voltage. The test therefore detects limiting that did not raise `noncon`, namely `fetlim` and `limvds`. It does **not** compare the current at the old iterate with the current at the new one. The tests that read `rhs` (B source, MOS1, 2, 3, 6, 9, SOI3, VDMOS) do compare the two iterates. Nothing checks the residual of the node equations at the final solution.

**`off` devices from version 47 on** [A]: the tests of diode, BJT, VBIC, HICUM2, MOS1, 2, 3, 6, 9, SOI3 and VDMOS have no exception for `off`; those of BSIM, BSIMSOI and HiSIM have one. In `INITFIX` an `off` device is evaluated at 0 V, while its test uses the node voltages. The test fails in every iteration once `g(0)*abs(v)` exceeds `abstol`; for a diode that is `abs(v) > abstol/(gmin + Is/(N*vt))`, 0.72 V with `Is = 1e-14`. The loop then never leaves `INITFIX` and ends with `E_ITERLIM`. Example: 5 V, 1 kOhm, reverse biased diode with `off`. Version 46 takes 5 iterations [B]. A replica of 2.2 with the rule of version 47 takes 336: plain Newton and the first two values of dynamic gmin fail after 101 iterations each. UNVERIFIED by running version 47. Sumac: exempt `off` devices from device tests in `INITFIX`.

Also [A]: `+/-Inf` passes condition 2 and 3, because the tolerance becomes infinite too. Test `is_finite` instead of `!is_nan`.

### 2.5 Initialization states and minimum work

| Start mode | Used by | States visited | Minimum iterations |
|---|---|---|---|
| `INITJCT` | operating point, first DC sweep point; every DC sweep point with `ngbehavior=hs` or `hsa` (3.10) | JCT, FIX, FLOAT | 3; 4 with `.nodeset` (a `.ic` clamp adds none, it is not released inside the operating point) |
| `INITFLOAT` | gmin and source steps after the first | FLOAT, FLOAT | 2 |
| `INITTRAN` | first time point | TRAN, FLOAT | 2 |
| `INITPRED` | all other time points, later DC sweep points | PRED, FLOAT | 2 |

- `INITFIX` repeats until the full convergence test passes. Then at least one `INITFLOAT` iteration follows and must pass too.
- With `hadNodeset` the first `INITFLOAT` pass is forced to be non-converged, because the nodeset clamps have just been released. `hadNodeset` is set in `ANA/cktic.c:46` and never cleared.
- [B][R]: a linear RC circuit with 1007 time steps takes 2014 transient iterations plus 3 for the operating point.

Why two passes are needed structurally: charges and companion currents in `state0` are computed only inside the load, from `rhsOld`. In the `INITPRED` pass a capacitor even copies its old charge (`DEV/cap/capload.c:54-57`). Without a second load the accepted point would store the wrong charge history. An engine that evaluates `q(v)` at the accepted solution removes the second factorization and solve for linear and weakly nonlinear steps.

### 2.6 Which iterate is reported

On success the function returns before the final swap. `rhs` holds the newest solution, `rhsOld` the previous one, at which all devices were last evaluated. Output (`ANA/cktdump.c:41-44`), the DC sweep and the initial transient table all read `rhsOld`. The reported point is thus one Newton step behind the best available solution, but it is exactly consistent with the device currents and charges in `state0`.

For the comparison harness: ngspice values carry an error up to `reltol*|v|+vntol` that Sumac would not have. Differences below about 1e-3 relative at default settings are not evidence of a Sumac error.

### 2.7 Factorization and reordering

Sparse 1.3:

- First factorization: Markowitz ordering with diagonal preference, `pivrel` as relative and `pivtol` as absolute threshold (`SP/spfactor.c:258-298`). `pivtol` only filters candidates; if nothing else is left a smaller pivot is accepted (`SP/spfactor.c:157-167`).
- Later reorder requests: the old order is kept as long as each pivot satisfies `|pivot| > pivrel*max|column below|`. Re-pivoting starts at the first step that fails (`SP/spfactor.c:223-257`). So the reorder at `INITJCT`, `INITFIX` and `INITTRAN` is normally only a checked refactorization.
- Ordinary factorization: frozen order. The only failure is a pivot that is exactly 0.0 (`SP/spfactor.c:370`, `:404`, `:428`). There is no growth or residual check. A pivot of 1e-300 is accepted.

KLU: a reorder is a complete `klu_factor` with partial pivoting; otherwise `klu_refactor` with frozen pivots. The symbolic ordering is computed once.

The operating point does two reorder calls (iterations 1 and 2). A transient without failures adds two more, at iterations 1 and 2 of the first time point, and uses frozen pivots after that, however far the circuit moves.

### 2.8 Node damping (`.options nodedamping`)

`NI/niiter.c:297-324`. Only for `MODETRANOP` or `MODEDCOP`, `iterno > 1`, not yet converged. `d` = largest `|new-old|` over voltage unknowns. If `d > 10` V, every unknown becomes `old + max(10/d, 0.1)*(new-old)`. The factor is at least 0.1, so a step can still exceed 10 V. The matching damping of `state0` does nothing, because the reference copy is taken after the load [A].

### 2.9 First-iteration values by device

Value of the controlling voltages in each initialization state. "limited" = `rhsOld` voltages passed through the limiter with `state0` as the old value.

| Device | INITJCT | INITFIX | INITSMSIG | INITTRAN | INITPRED |
|---|---|---|---|---|---|
| Diode | `Vcrit`; 0 if `off`; IC with UIC | limited; 0 if `off` | `state0` | `state1` | extrapolated, then limited |
| BJT | vbe = `Vcrit`, vbc = 0; 0 if `off`; IC with UIC | limited; 0 if `off` | `state0` | `state1` | extrapolated vbe, vbc, then limited |
| BSIM4v5 | IC values; if all zero: vds = 0.1, vgs = type*vth0 + 0.1, vbs = 0; `off`: 0 | limited; 0 if `off` | `state0` | `state1` | extrapolated, then limited |
| Capacitor | `ic=` value (0 if absent), charge only, no stamp | `rhsOld` | - | `rhsOld`, or `ic=` with UIC | old charge copied |
| Inductor | short circuit | short | short | `rhsOld` current, or `ic=` with UIC | old flux copied |
| B source, behavioral R, C, L | `rhsOld` | `rhsOld` | `rhsOld` | `rhsOld` | `rhsOld`: no extrapolation, no limiting |

Extrapolation (`DEV/devsup.c:814-827`): `v = (1+r)*state1 - r*state2`, `r = h/h1`. `state0 := state1` is set first, so the limiter compares the extrapolated value with the last accepted one. The node vector itself is not extrapolated: `rhsOld` is still the last accepted solution.

In `INITJCT` and `INITTRAN` the diode, BJT and BSIM4v5 loads always raise `noncon`, since their check flag starts at 1 and only a limiter call can clear it. In `INITSMSIG` only BSIM4v5 does; diode and BJT leave the load before the check (`DEV/dio/dioload.c:610-635`, `DEV/bjt/bjtload.c:745-776`). In `INITFIX` the load of an `off` device never raises it, but its device test can fail (2.4).

## 3. DC operating point

### 3.1 Order of methods

`CKTop(firstmode, continuemode, itl1)`, `ANA/cktop.c:26-116`. `firstmode` has `INITJCT`, `continuemode` has `INITFLOAT`.

| Step | Condition | Method |
|---|---|---|
| 1 | not `noopiter` | `NIiter(itl1)` from `INITJCT` |
| 2 | `gminsteps == 1` | `dynamic_gmin`; if it fails and the variable `dyngmin` is not set, `new_gmin` |
| 2' | `gminsteps > 1` | `spice3_gmin` |
| 3 | `srcsteps == 1` | `gillespie_src` |
| 3' | `srcsteps > 1` | `spice3_src` |
| 4 | `optran` not disabled | `OPtran` pseudo-transient |

The first success returns at once. After the last failure the error code of the last method is returned.

All methods call `NIiter(itl2)` for intermediate steps. With `itl2 = 50` the real limit is 100 (2.2), but the step control below uses 50.

### 3.2 Dynamic diagonal gmin

`dynamic_gmin`, `ANA/cktop.c:161-274`. Steps `diagGmin`.

```text
mode = firstmode; rhsOld = 0; state0 = 0; saved = zeros
factor = gminfactor (10)
old = 1e-2; diagGmin = old/factor = 1e-3
target = max(gmin, gshunt)
loop:
    it = iterations used by NIiter(itl2)
    if converged:
        mode = continuemode
        if diagGmin <= target: break                 # success
        saved = (rhsOld, state0)
        if it <= itl2/4   (integer 12): factor = min(factor*sqrt(factor), gminfactor)
        if it >  3*itl2/4 (integer 37): factor = max(sqrt(factor), 1.00005)
        old = diagGmin
        if diagGmin < factor*target: factor = diagGmin/target; diagGmin = target
        else:                        diagGmin /= factor
    else:
        if factor < 1.00005: break                   # failure
        factor = factor^(1/4)
        diagGmin = old/factor
        (rhsOld, state0) = saved
diagGmin = gshunt
return NIiter(itl1)                                  # decides success, also after a failed loop
```

Details:

- `it` counts iterations of the last call. The tests use integer division: 50/4 = 12, 150/4 = 37.
- If the very first step fails, `saved` is still all zeros. The mode bits are not reset to `INITJCT`: the retry starts in the state in which the failed `NIiter` stopped (`INITFIX` or `INITFLOAT`; still `INITJCT` if the matrix was singular in the first iteration).
- Rounding of the repeated division makes the default sequence end with 1e-12 twice: 1e-3, 1e-4, ..., 1e-11, 1e-12, 1e-12 [B][R].
- The final solve starts from `rhsOld` of the last success in `INITFLOAT`.

### 3.3 Fixed-step diagonal gmin

`spice3_gmin`, `ANA/cktop.c:289-346`. `diagGmin = (gshunt==0 ? gmin : gshunt)*gminfactor^N`. Then `N+1` solves `NIiter(itl2)`, dividing by `gminfactor` after each. Stops at the first failure. Then `diagGmin = gshunt` and `NIiter(itl1)` decides. Unlike 3.2 it clears neither `rhsOld` nor `state0`: it starts in `firstmode` from what the failed Newton run left.

### 3.4 Junction gmin ("true gmin")

`new_gmin`, `ANA/cktop.c:349-466`. Same algorithm as 3.2 but it steps `CKTgmin`, the value inside the device models, from 1e-3 down to `max(gmin, gshunt)`. Differences: in the slow case `factor = max(sqrt(factor), 3)`; at the end `CKTgmin = max(gmin, gshunt)`, so a non-zero `gshunt` permanently raises the junction gmin (`ANA/cktop.c:412`, `:443`).

### 3.5 Adaptive source stepping (Gillespie)

`gillespie_src`, `ANA/cktop.c:480-658`. Steps `srcFact` from 0 to 1.

```text
mode = firstmode; srcFact = 0; conv = 0; rhsOld = 0; state0 = 0
NIiter(itl2)
if failed:                                           # gmin stepping with all sources off
    diagGmin = (gshunt <= 0 ? gmin : gshunt)*1e10    # 1e-2
    repeat 11 times: NIiter(itl2); stop on failure; diagGmin /= 10; mode = continuemode
    diagGmin = gshunt
if converged:
    save (rhsOld, state0); raise = 0.001; srcFact = raise
    do:
        it = iterations used by NIiter(itl2); mode = continuemode
        if converged:
            conv = srcFact; save (rhsOld, state0)
            srcFact = conv + raise                   # uses the old raise
            if it <= itl2/4:   raise *= 1.5
            if it >  3*itl2/4: raise *= 0.5
        else:
            if srcFact - conv < 1e-8: break
            raise = min(raise/10, 0.01)
            srcFact = conv                           # solves the converged point again
            restore (rhsOld, state0)
        srcFact = min(srcFact, 1)
    while raise >= 1e-7 and conv < 1
    diagGmin = gmin                                  # left on, see 1.4
srcFact = 1
return conv == 1 ? OK : E_ITERLIM                    # no final solve with itl1
```

- A change of `raise` acts one step late.
- After a failure one solve is spent on a point that is already converged.
- Default sequence in percent when every step is easy [B][R]: 0, 0.1, 0.2, 0.35, 0.575, 0.9125, 1.4188, 2.1781, 3.3172, 5.0258, 7.5887, 11.433, 17.200, 25.849, 38.824, 58.286, 87.479, 100.
- The accepted solution was computed with `diagGmin = gshunt`, and `diagGmin = gmin` is set afterwards. The next analysis step therefore solves a slightly different circuit.

### 3.6 Fixed source stepping

`spice3_src`, `ANA/cktop.c:672-715`: `srcFact = i/N` for `i = 0..N`, `NIiter(itl2)` each, first failure ends it. Neither `rhsOld` nor `state0` is cleared at the start.

### 3.7 What `srcFact` scales

| Element | `.op`, `.dc`, `.ac` operating point | Operating point of `.tran` |
|---|---|---|
| V or I with a DC value | x `srcFact` | x `srcFact` |
| V or I with only a waveform | **not scaled** | x `srcFact` |
| I with a DC value and no waveform | x `srcFact` | x `srcFact`**2** |
| B source, also behavioral R, C, L (9.1 to 9.3) | not scaled | x `srcFact`. A behavioral R is therefore open at `srcFact = 0` [A] |
| E, F, G, H | not scaled | not scaled |
| `.nodeset`, `.ic` clamps | x `srcFact` | x `srcFact` |

Sources: `DEV/vsrc/vsrcload.c:75-83`, `:469-470`; `DEV/isrc/isrcload.c:47-54`, `:69`, `:452-453`; `DEV/asrc/asrcload.c:50-60`; `ANA/cktload.c:128-161`. Source stepping of an `.op` whose supplies are `PULSE` sources without DC values therefore never leaves the full-strength circuit.

### 3.8 Pseudo-transient (`optran`)

`OPtran`, `ANA/optran.c:295-852`. Parameters from `optran 1 1 1 100n 10u 0`: step 100 ns, final time 10 us, ramp 0. The step is capped to `final/50`; step 0 disables the method (`ANA/optran.c:173-185`).

It runs the transient algorithm of section 6 with these differences:

| Item | `optran` |
|---|---|
| Start | `state0` and `rhsOld` as the last failed method left them (with ramp = 0). With ramp > 0 both are cleared and one `NIiter(itl2)` with `srcFact = 0` runs first; its result is not checked (`ANA/optran.c:332-344`) |
| `tmax`, `tstep` | both = step (100 ns) (`ANA/optran.c:363`) |
| First step | `min(final/100, step)/10`, then another /10 at `t=0`: 1 ns by default (`ANA/optran.c:365`, `:518-526`) |
| `saveDelta` | `final/50` |
| Breakpoints | 0 and `final` only. Sources add theirs to the normal table, which is not used |
| Equalizing before a breakpoint | absent (`ANA/optran.c:581-586`) |
| Circuit time | `CKTtime` stays at 0, so all waveforms are frozen at `t=0` |
| Ramp | `srcFact = 0.5*(1-cos(pi*t/ramp))`, not clamped after `t > ramp` (`ANA/optran.c:671`). V sources ignore `srcFact` in `MODETRAN` (`DEV/vsrc/vsrcload.c:469`), so the ramp does nothing for them. I sources without a waveform follow it (`DEV/isrc/isrcload.c:69`), so the result is wrong unless `final/ramp` is an odd integer: 1 V on a 1k/1k divider with 1 mA into its middle gives 0.5 V with ramp 5 us and 0.75 V with 4 us instead of 1.0 V [B]. `srcFact` is not reset at the end: a `.dc` after these two runs gave 0 V and 0.5 V [B] |
| End | returns OK at `t = final` whatever the circuit is doing. No check that it has settled, no final DC solve |
| `delmin`, `minBreak` | 0 for `.op`, `.dc`, `.ac`: the "time step too small" exit comes only when `h` has underflowed to 0, about 350 cuts by 8 later (`ANA/optran.c:814-821`) [A] |
| On failure | `tmax` and `tstep` are not restored (`ANA/optran.c:820`) |

Because the devices run in `MODETRAN`, a source with both a DC value and a waveform is evaluated from its waveform at `t=0`. The same deck gives different operating points depending on which method succeeded: `v1 a 0 dc 1 pulse(0 5 ...)` with a 1:1 divider gives 0.5 V by plain Newton and 0 V through `optran` [B].

An oscillator can end at any point of its cycle [A]. If its period is far below the 100 ns step, the oscillation is not resolved: the 5-stage ring of 6.9 (235 ps) ended up to 0.2 mV away from the unstable DC solution of 0.86983 V, with a different error on each node [B].

### 3.9 After the operating point

`.op` (`ANA/dcop.c:87-116`), `.ac` (`ANA/acan.c:148-150`): mode `INITSMSIG`, one more load at the converged `state0` to fill the small-signal values, no solve. Then the output of `rhsOld`.

### 3.10 DC sweep

`ANA/dctrcurv.c`.

- `h = h1 = step`, so the prediction factor `r` is 1. After the first point `state1 := state0` (`:430-436`). States are rotated before every point (`:284-288`).
- First point of the inner sweep: `INITJCT`. Later points: `INITPRED`, that is linear extrapolation of the device voltages. When an outer loop advances, back to `INITJCT` (`:219-224`).
- Each point: `NIiter(itl2)`; on failure `CKTop(INITJCT)`, which starts with plain Newton from scratch (`:306-314`).
- **With `ngbehavior=hs` or `hsa`, the setting of open_pdks (1.5), every point is solved by `CKTop` from `INITJCT`** (`:297-304`), without regard to the previous point. Such a sweep does not follow hysteresis. BJT Schmitt trigger, input swept from 0 to 3 V and back [B]: in default mode the output switches at 1.64 V upwards and at 0.90 V downwards. With `hsa` both directions give the same values, and between 0.90 and 1.64 V these are the **unstable** solution: the output runs from 4.9 V down to 1.2 V, while the stable values are 0.99 V and 5.0 V. The upward sweep took 3939 iterations instead of 646. `.nodeset` clamps act at every point in this mode [A].
- The next value is `value += step`, so rounding accumulates (`:442-454`). The sweep ends when `sign(step)*(value-stop) > 1000*DBL_EPSILON = 2.2e-13`, an **absolute** tolerance (`:213-263`). A sweep to 1000 V with many steps can lose its last point [A]. A sweep with steps below 2.2e-13 gains points: `.dc i1 0 1e-12 1e-13` gives 13 points instead of 11 [B].
- `CKTtime` is set to the sweep value (`:371-378`).
- Temperature sweeps re-run all temperature processing per point.

### 3.11 Reference counts

Circuit: 5 V source, 1 kOhm, three series diodes with `is=1e-15`, 100 kOhm and 10 uA loads. Newton iterations, ngspice 46_1 and replica equal, voltages equal to 1e-15 [B][R]:

| Method forced | Iterations |
|---|---|
| Plain Newton (also with `itl1=1`) | 11 |
| Dynamic gmin | 44 |
| Fixed gmin, N = 10 | 46 |
| Gillespie source stepping | 95 |
| Fixed source stepping, N = 10 | 73 |
| `optran` | 267 |

The replica needed the Sparse rule of 1.3 (gmin on source branch pivots) to reproduce the count 46.

## 4. Limiting

`DEV/devsup.c`. All functions take the new value from `rhsOld` (or the extrapolation) and the old value from `state0`.

### 4.1 `pnjlim(vnew, vold, vt, vcrit) -> (v, limited)`

`DEV/devsup.c:49-84`:

```text
if vnew > vcrit and |vnew - vold| > 2*vt:
    if vold > 0:
        a = (vnew - vold)/vt
        if a > 0: v = vold + vt*(2 + ln(a - 2))
        else:     v = vold - vt*(2 + ln(2 - a))
    else:         v = vt*ln(vnew/vt)
    limited = true
else if vnew < 0:
    b = vold > 0 ? -vold - 1 : 2*vold - 1
    if vnew < b: v = b; limited = true
    else:        v = vnew; limited = false
else: v = vnew; limited = false
```

This is the modified version by A. Gillespie (comment at `:46-47`), not the SPICE3 form, `vold + vt*ln(1 + a)` for `a > 0` [A, from memory]. Properties [A]:

- For `2 < a < 2 + e^-2 = 2.135` the result is **below** `vold`, and tends to minus infinity as `a` approaches 2 from above. For `a < 3` it is below `vold + 2*vt`. So a request to rise by 2.05 vt is turned into a fall of 1 vt, while a request of 1.99 vt passes unchanged.
- Falling, just past `a = -2`: a request of -2 vt becomes -3.386 vt, larger than asked.
- The function is discontinuous at `|a| = 2` in both directions.
- Large steps: the result grows with `ln(a)`, so a forward step of 1000 vt becomes 8.9 vt.
- `vcrit = vt*ln(vt/(sqrt(2)*Isat))` in the callers.

### 4.2 `fetlim(vnew, vold, vto) -> v`

`DEV/devsup.c:92-151`. `hi = 2*|vold-vto| + 2`, `lo = |vold-vto| + 1`, `vtox = vto + 3.5`, `d = vnew - vold`.

| Old region | Direction | Result |
|---|---|---|
| `vold >= vtox` | `d <= 0`, `vnew >= vtox` | `max(vnew, vold - lo)` |
| | `d <= 0`, `vnew < vtox` | `max(vnew, vto + 2)` |
| | `d > 0` | `min(vnew, vold + hi)` |
| `vto <= vold < vtox` | `d <= 0` | `max(vnew, vto - 0.5)` |
| | `d > 0` | `min(vnew, vto + 4)` |
| `vold < vto` | `d <= 0` | `max(vnew, vold - hi)` |
| | `d > 0`, `vnew <= vto + 0.5` | `min(vnew, vold + lo)` |
| | `d > 0`, `vnew > vto + 0.5` | `vto + 0.5` |

`lo` is Gillespie's definition (comment at `:89-90`). The function gives no signal that it limited.

### 4.3 `limvds(vnew, vold) -> v`

`DEV/devsup.c:20-40`:

| `vold` | Rising | Falling or equal |
|---|---|---|
| `>= 3.5` | `min(vnew, 3*vold + 2)` | `vnew >= 3.5`: unchanged; else `max(vnew, 2)` |
| `< 3.5` | `min(vnew, 4)` | `max(vnew, -0.5)` |

All voltages are absolute numbers chosen for 5 V logic. For a 20 V LDMOS that starts at 0 V, `vds` needs the steps 4, 14, 20. No signal.

### 4.4 `limitlog(new, old, L) -> (v, limited)`

`DEV/devsup.c:156-184`. `new > old+L`: `old + L + log10((new-old)/L)`. `new < old-L`: `old - L - log10((old-new)/L)`. Otherwise unchanged. NaN is replaced by 0 only the first time it occurs in a process. Used for self-heating temperatures, with `L = 100` K in the diode and VBIC and 10 K in VDMOS (`DEV/dio/dioload.c:308`, `DEV/vbic/vbicload.c:670`, `DEV/vdmos/vdmosload.c:272`).

### 4.5 How BSIM4v5 applies them

`DEV/bsim4v5/b4v5ld.c:245-686`. This is the code path for all SKY130 `level=54, version=4.5` MOSFETs (`PAR/inpdomod.c:297-301` maps versions 4.0 to 4.5 to it). One SKY130 device, `pfet_20v0`, has `version = 4.62` and runs in BSIM4v6 instead (`PAR/inpdomod.c:302-304`); its limiter calls are the same as in BSIM4v5 (checked with diff), its equations were not compared [U]. Voltages are multiplied by the type (+1/-1) and referred to the internal source node. Line numbers in the block are those of `DEV/bsim4v5/b4v5ld.c`.

Skipped in `INITSMSIG`, `INITTRAN`, `INITJCT` and for `off` devices in `INITFIX`. Otherwise, `old` = value in `state0`, `von` = threshold from the previous evaluation of this instance:

```text
if old.vds >= 0:                                                 # :594-615
    vgs = fetlim(vgs, old.vgs, von)
    vds = vgs - vgd                       # vgd is the unlimited value
    vds = limvds(vds, old.vds)
    vgd = vgs - vds
    rgateMod 3:    vges, vgms = fetlim(.., old.., von) each
    rgateMod 1, 2: vges = fetlim(vges, old.vges, von)
    rdsMod:        vdes = limvds(vdes, old.vdes); vses = -limvds(-vses, -old.vses)
else:                                                            # :616-637
    vgd = fetlim(vgd, old.vgs - old.vds, von)
    vds = vgs - vgd                       # vgs is the unlimited value
    vds = -limvds(-vds, -old.vds)
    vgs = vgd + vds
    gate nodes: same with vged, vgmd, then add vds
    rdsMod:        vdes = -limvds(-vdes, -old.vdes); vses = limvds(vses, old.vses)

vt = CONSTvt0 (27 C, always); vcrit = vt*ln(vt/(sqrt(2)*1e-14)) = 0.7303 V
if vds >= 0:                              # the limited vds,      :639-654
    vbs, C = pnjlim(vbs, old.vbs); vbd = vbs - vds
    if rbodyMod:
        vdbs, C1 = pnjlim(vdbs, old.vdbs); vdbd = vdbs - vds
        vsbs, C2 = pnjlim(vsbs, old.vsbs)
        C = C1 or C2                      # the flag of vbs is discarded
else:                                                            # :655-673
    vbd, C = pnjlim(vbd, old.vbd); vbs = vbd + vds
    if rbodyMod:
        vdbd, C1 = pnjlim(vdbd, old.vdbd); vdbs = vdbd + vds
        vsbd, C2 = pnjlim(vsbs - vds, old.vsbs - old.vds); vsbs = vsbd + vds
        C = C1 or C2
if C and not (off and INITFIX): noncon += 1                      # :3653-3655
```

Points to notice:

- With `rbodyMod=0` the junctions see `vbs`, `vbd`. With `rbodyMod=1` they see `vsbs`, `vdbd`, the voltages of the separate body nodes `sb` and `db` (`b4v5ld.c:685-686`). All 6085 SKY130 BSIM4 cards set `rbodymod=1`, so every one of them has the body network nodes and takes the second branch. Other flags, counted by grep over all card files of the local PDK copy: `rgatemod` 0 (6023) or 3 (62), `rdsmod` 0 (6016) or 1 (69), `capmod=2`, `diomod=1`, `mobmod=0`, `igcmod=igbmod=trnqsmod=acnqsmod=geomod=0`, `binunit=2`.
- `vdbs` is limited as if it were a source junction although no junction sits between `db` and the internal source. With `vds = 1.8` and the drain junction reverse biased this is harmless; the drain junction voltage `vdbd` itself is not limited directly when `vds >= 0`.
- The junction limiter uses 27 C and 1e-14 A for every size and temperature.
- `fetlim` and `limvds` never raise `noncon`. A step they cut is caught only by the device current test (2.4), and only if the current error is larger than the tolerance. In version 46 it is not caught at all (0.4).
- In the two `else` branches `vgd`, `vged`, `vgmd`, `vbd` and `vdbd` enter the limiter as they were formed from the **unlimited** `vds` (`:404-408`). Only `vsbs - vds` uses the limited one (`:665`).
- `von` is not part of `state0`. It is the last computed value, also when a time step is rejected.
- The charge-deficit node of the NQS model (`qdef`) is not limited.

### 4.6 Bypass (`.options bypass=1`)

`b4v5ld.c:497-591`. Not in `INITPRED`. If all voltage changes since `state0` are below `reltol*max+vntol` and all terminal currents predicted linearly are within `reltol*max+abstol`, the previous currents and conductances are reused. Diode and BJT have the same scheme (`DEV/dio/dioload.c:236-276`, `DEV/bjt/bjtload.c:355-404`).

- Voltages compared: `vds`, `vgs`, `vbs`, `vbd`; also `vges` with `rgateMod` 2 and 3 (not with 1), `vgms` with 3, `vdbs`, `vdbd`, `vsbs` with `rbodyMod`, `vses`, `vdes` with `rdsMod` (`:503-531`).
- The charges are **not** evaluated or integrated again: charge and charge current stay as the previous iteration stored them in `state0` (`b4v5ld.c:4163`). An accepted point can therefore carry the charge of the extrapolated voltage, off by up to `(reltol*|v|+vntol)*C` [A].
- Because bypass is excluded in `INITPRED` and most time points need only one more iteration, at most half of the evaluations can be saved.
- On deck T2 of section 11, `bypass=1` leaves all counts unchanged and changes the last v(c) in the 8th digit [B].

### 4.7 Diode and BJT

Diode (`DEV/dio/dioload.c:281-306`): if BV is given and `vd < min(0, -BV + 10*vtb)`, the limiter works on the mirrored voltage `-(vd + BV)` with `vtb = NBV*vt` and the forward `Vcrit`; otherwise `pnjlim(vd, old, N*vt, Vcrit)`.

BJT (`DEV/bjt/bjtload.c:406-423`): `vbe`, `vbc` with plain `vt` (not `NF*vt`, `NR*vt`) and `Vcrit = vt*ln(vt/(sqrt(2)*IS))`. `vsub` with its own `Vcrit` if `ISS` is given, otherwise with the literal 50 V. Any of the three raises `noncon`. After limiting, `vrci = vbc - vbcx` is formed again (`:423`). `vbx` and `vsub` are always taken from `rhsOld`, never extrapolated (`:224-244`, `:334-339`); in `INITTRAN` with `uic`, `vbx = type*(icVBE - icVCE)` and `vsub = 0`.

### 4.8 Charge states of BSIM4v5

Line numbers are those of `DEV/bsim4v5/b4v5ld.c`. Charges and capacitances are computed only in a DC sweep, for AC, in the transient, and in an operating point with `uic` (`:233-236`). In every other operating point the charge currents and the capacitive conductances are 0 (`:3712-3713`, `:4239-4269`).

States, with `Qbs`, `Qbd` = junction charges, positive on the bulk side (`:3529-3646`, `:4165-4179`):

```text
qg    = qgate
qd    = qdrn - Qbd
qs    = qsrc - Qbs                         # stored, never integrated or tested
qb    = qbulk + Qbd + Qbs   (rbodyMod=0)   or  qbulk  (rbodyMod=1)
qbs   = Qbs,  qbd = Qbd                    # own states, integrated only with rbodyMod=1
qgmid                                      # integrated only with rgateMod=3
```

- `qgate`, `qbulk`, `qdrn`, `qsrc` in this block already contain the overlap charges. With `qgdo`, `qgso` = gate-drain and gate-source overlap charge and `CGBO` = gate-bulk overlap capacitance, for `trnqsMod=0` (`:3769-3816`, `:3962-4008`):

```text
rgateMod 0, 1, 2:  qgb = CGBO*vgb;   qgate += qgdo + qgso + qgb;  qbulk -= qgb;  qgmid = 0
rgateMod 3:        qgb = CGBO*vgmb;  qgmid  = qgdo + qgso + qgb;  qbulk -= qgb
vds >= 0:          qdrn = qdrn - qgdo;  qsrc = -(qgate + qgmid + qbulk + qdrn)
vds <  0:          qsrc = qdrn - qgso;  qdrn = -(qgate + qgmid + qbulk + qsrc)
                   # the model was evaluated with drain and source exchanged, so qdrn is
                   # the intrinsic charge of the physical source at this point (:3964)
```

- Junction charges have no FC parameter. For `v < 0` each of the three parts (bottom, sidewall, gate sidewall) gives `C*P*(1 - (1-v/P)^(1-M))/(1-M)`. For `v >= 0` the sum is `v*(C0 + 0.5*v*S)`, with `C0` = sum of the `C` and `S` = sum of the `C*M/P` (`:3549-3596`, `:3599-3645`).
- Each integrated state uses the formula of 6.6 with a zero capacitance argument (`:4212-4234`). The conductances are formed separately as `ag0*C_ij` from the analytic capacitance matrix.
- Norton currents, with `vgb = vgs - vbs` (`:4272-4295`): `ceqqg = iqg - gcggb*vgb + gcgdb*vbd + gcgsb*vbs`, the bulk and drain rows likewise. The source current is not stored; it follows from charge neutrality when stamping.
- In `INITTRAN` the fresh charges are copied to `state1` before the integration and the charge currents after it (`:4194-4210`, `:4308-4326`). The first iteration of the first time step therefore sees zero charge current.
- No integration in a DC sweep (`:4190-4192`).
- LTE test: `qb`, `qg`, `qd`, and with `rbodyMod=1` also `qbs`, `qbd` (6.7).

## 5. `.nodeset`, `.ic`, `uic`

### 5.1 Parsing

`PAR/inppas3.c`: `.nodeset V(n)=x`, `.nodeset all=x`, `.ic V(n)=x`. An unknown node gives a warning and is ignored. Internal device nodes cannot be addressed.

### 5.2 Set-up, once per analysis

`CKTic`, `ANA/cktic.c:14-84`, runs before the operating point:

1. `rhs` is cleared. `rhsOld` is **not**: it still holds the result of an earlier analysis.
2. For each `.nodeset`: `rhsOld[n] = rhs[n] = value`, `hadNodeset = 1`, a diagonal matrix entry is created.
3. For each `.ic`: the same without the flag, and it overrides a nodeset on the same node.
4. With `UIC`: each device that has a `setic` function fills its own missing initial conditions from the node vector. A capacitor without `ic=` gets `rhs[pos] - rhs[neg]`.

### 5.3 The clamp

Applied inside the load after all devices, `ANA/cktload.c:120-174`. For the row of node `n`:

1. All entries of the row in voltage columns are set to 0, including the diagonal, device conductances and `rshunt`. Entries in branch current columns stay (`:182-201`).
2. If the row has a branch current entry (a voltage source, inductor or VCVS touches the node): `rhs[n] = 1e10*value*srcFact`; diagonal `= 1e10` for a nodeset, `+= 1e10` for an `.ic` (the same result after step 1).
3. Otherwise: `rhs[n] = value*srcFact`, diagonal `= 1`. The node is forced exactly.

The row's right-hand side is overwritten, so companion currents into this node are dropped. `diagGmin` is added to the diagonal afterwards by the factor step.

Consequence of 2 [A]: with a stiff source on the node the source wins and the source current becomes `1e10*(value - Vsource)`, up to 1e10 A. Do not copy this. Reject or ignore a clamp on a node that is fixed by voltage sources.

### 5.4 When clamps act and when they are released

| Statement | `.op`, `.dc`, `.ac`, `.noise` | Operating point of `.tran` | `.tran uic` |
|---|---|---|---|
| `.nodeset` | Clamp in `INITJCT` and `INITFIX`, free in `INITFLOAT`. At least one extra iteration follows the release (2.5). | same | initial value of the node, if there is no `.ic` for it |
| `.ic` | Only the starting guess in `rhsOld`, never a clamp | Clamp in **every** iteration, also during gmin and source stepping. Released when the first time step starts. | initial value of the node |

[B]: `.ic` with `.op` changes neither the result nor the iteration count of the test circuit (11 = 11).

At `t = 0` the released nodes violate the node equations; the first step is backward Euler with a very small `h`, so the released current acts as a fast transient. This is the intended SPICE meaning of `.ic`.

`INITJCT` ignores `rhsOld` in junction devices, so a `.nodeset` or `.ic` guess influences the first iteration only through the clamp and through devices that read node voltages directly.

### 5.5 `uic`

1. `CKTop` calls `NIiter`, which swaps the vectors, loads once and returns (`NI/niiter.c:41-47`). No equation is solved. Nodes without `.ic` or `.nodeset` are 0 V.
2. That load runs in `MODETRANOP|MODEUIC|MODEINITJCT`: capacitors store `q = C*ic`, BJT and MOSFET take their `ic=` voltages. A diode always takes the difference of its node values, its own `ic=` is lost (9.5). Inductors do nothing here; their flux is set in the first transient iteration.
3. The transient starts with `MODEUIC` still set, so the first iteration of the first step again uses the element `ic=` values, not the node voltages (`DEV/cap/capload.c:36-45`, `DEV/ind/indload.c:43-50`).
4. The point `t=0` is **not** written to the output (`ANA/dctran.c:416-417`).
5. An extra breakpoint is set at `t = tstep` (`ANA/dctran.c:512-513`).

## 6. Transient

`ANA/traninit.c`, `ANA/dctran.c`, `ANA/ckttrunc.c`, `ANA/cktterr.c`, `ANA/cktsetbk.c`, `ANA/cktclrbk.c`, `NI/nicomcof.c`, `NI/niinteg.c`. Describes the executable with XSPICE. The shared library build has different code around step rejection (`#ifdef SHARED_MODULE`); not analyzed [U].

### 6.1 Parameters of `.tran tstep tstop [tstart [tmax]] [uic]`

| Quantity | Value | Source |
|---|---|---|
| `tmax` if absent or 0 | `tstep` when `tstep < (tstop-tstart)/50` and the variable `nostepsizelimit` is not set; otherwise `(tstop-tstart)/50` | `ANA/traninit.c:29-34` |
| `delmin` | `1e-11*tmax` | `ANA/traninit.c:36` |
| invalid input | `tstep <= 0`, `tstop <= 0` or `tstart >= tstop` stop the run with an error [B] | `ANA/transetp.c:24-47` |
| `minBreak` | `10*delmin = 1e-10*tmax` unless `.options minbreak` is given | `ANA/dctran.c:163-164` |
| first `h` | `min(tstop/100, tstep)/10`, then reduced by rule 6.4 | `ANA/dctran.c:125` |
| initial `saveDelta` | `tstop/50` | `ANA/dctran.c:292` |
| initial `deltaOld[0..6]` | `tmax` | `ANA/dctran.c:285-287` |

`minBreak` is reset from the option at the start of a run (`ANA/cktdojob.c:65`) and computed only when it is 0. With two `.tran` cards in one run the second one keeps the value of the first [A].

### 6.2 Control flow

Line numbers in the block are those of `ANA/dctran.c`.

```text
breaks = {0, tstop}; time = 0; breakFlag = 1
operating point (section 3) in MODETRANOP
order = 1; h = min(tstop/100, tstep)/10; saveDelta = tstop/50
mode = TRAN|INITTRAN; ag[0] = ag[1] = 0; state1 = state0; first = true

ACCEPTED:                                                       # nextTime, :355
    device accept functions                                     # sources add breakpoints here
    if time > breaks[0]: remove breaks[0]
    breakFlag = 0
    if time >= tstart (and time > 0 with uic): output rhsOld
    if time == tstop within 100 ulp: finish
    h = min(h, tmax)                                            # :480
    if time == breaks[0] within 100 ulp or breaks[0]-time <= delmin:       # :489-526
        order = 1
        h = min(h, 0.1*min(saveDelta, breaks[1]-breaks[0]))
        if first: if uic: add breakpoint at tstep
                  h = h/10
    while (breaks[0] <= time+minBreak or equal within 100 ulp)  # :570-581
          and breaks[0] < tstop: remove breaks[0]
    if time+h > breaks[0]:                                      # :583-587
        breakFlag = 1; saveDelta = h; h = breaks[0]-time
    else if not (time+h == tstop within 100 ulp)                # :590-598
         and time+1.9*h > breaks[0]:
        saveDelta = h; h = (breaks[0]-time)/2
    shift deltaOld; rotate states                               # :657-665

    TRY:                                                        # :668
        hTried = h; time += h; deltaOld[0] = h
        compute ag[] for (order, deltaOld)
        converged = NIiter(itl4)
        mode = TRAN|INITPRED
        if first: state2 = state3 = state1
        if not converged:                                       # :725-741
            time -= h; h = h/8; order = 1
            if first: mode = TRAN|INITTRAN
        else if first:
            first = false; goto ACCEPTED                        # no error check, h unchanged
        else:
            hNew = trunc(h, order)                              # 6.8
            if hNew > 0.9*h:                                    # accept, :801-835
                if order == 1 and maxord > 1:
                    hNew = trunc(h, 2)
                    order = hNew > 1.05*h ? 2 : 1
                h = hNew
                goto ACCEPTED
            time -= h; h = hNew                                 # reject, order kept, :884-889
        if h <= delmin:                                         # :899-915
            if hTried > delmin: h = delmin
            else: error "Timestep too small"
        goto TRY
```

### 6.3 Points that are easy to get wrong

- The first two steps have the same length: the first accepted step passes with no error check and `h` is unchanged.
- When the order test fails (`hNew <= 1.05*h`), the order goes back to 1 but the next `h` is still the **order 2** estimate, which is then anywhere in `(0, 1.05h]`. If it is below `0.9*h`, the next step simply starts smaller.
- After a rejection the breakpoint and equalizing rules are not applied again, `breakFlag` keeps its value, and `deltaOld[1..]` stays valid. A step that had been cut to hit a breakpoint and is rejected leaves `saveDelta` at the old large value.
- Non-convergence divides `h` by 8 and drops to order 1; LTE rejection keeps the order.
- `mode` becomes `INITPRED` before the test, so the retry of a non-first step extrapolates again from the last accepted states.
- `state0` of the failed attempt is overwritten, not restored. `rhsOld` is not restored either: the retry starts from the iterate that the failed attempt left. Devices that extrapolate from `state1` and `state2` do not notice. B sources, behavioral R, C, L and switches read it in the first iteration. A B source whose argument has left the domain of `ln` fails again in every retry until the run ends with "Timestep too small" [B].
- **A failed first step changes the initial condition.** The retry runs in `INITTRAN` again. There linear C and L compute charge and flux from `rhsOld` and copy them to `state1` (`DEV/cap/capload.c:49-63`, `DEV/ind/indload.c:45-48`, `:104-107`), and `rhsOld` now holds the failed iterate. Test [B]: a node with 1 pF is at 0 V in the operating point; in the first attempt the Newton iterate alternates between 1 V and -4 V. The first accepted point is -3.33 V, which is backward Euler from -4 V, instead of 0.22 V. The same happens to an inductor current. No message is printed. With `uic` the values come from `ic=` and stay correct. Diode, BJT and MOSFET read `state1` and stay correct.
- `h` never exceeds `tmax`: the cut happens at the top of each step.
- One failed attempt with `h <= delmin` ends the run (`ANA/dctran.c:899-915`). A failed attempt above `delmin` whose new `h` would be at or below it is first repeated with `h = delmin` exactly.

### 6.4 Breakpoints

Table: sorted array `breaks[]`, initially `{0, tstop}`.

Insert, `CKTsetBreak(t)`, `ANA/cktsetbk.c:20-102`:

1. `t` equal to `time` within 3 ulp: ignored.
2. `t < time`: fatal internal error, the simulation stops.
3. Let `b` be the first table entry `> t`. If `b - t <= minBreak`: replace `b` by the earlier `t`.
4. Else if `t - previous <= minBreak`: ignored.
5. Else insert. A new array is allocated and copied each time.
6. If no entry is later than `t`: append `t` if `t - last > minBreak`, else ignore it (`:84-101`).

Rule 3 can replace the `tstop` entry itself. `CKTclrBreak` puts `tstop` back when only two entries are left.

Remove, `CKTclrBreak`, `ANA/cktclrbk.c:18-38`: drop the first entry. If only two are left, `breaks[0] = breaks[1]` and `breaks[1] = tstop`.

Step after a breakpoint: `h = min(h, 0.1*min(saveDelta, gap to the next breakpoint))`. `saveDelta` is the step ngspice wanted before it was cut to reach the breakpoint, so a corner normally costs one decade in step size, then growth by 2 per step: about 4 extra steps to recover, plus the last step before the corner.

Because source corners are requested only when the previous corner has been reached (7.8), "gap to the next breakpoint" sees the end of the ramp but not later corners.

Breakpoints are hit exactly: `time == breaks[0]` bit for bit [A, and checked on 400 random circuits in the replica]. The reason is that a cut step always satisfies `breaks[0] <= 2*time`, which makes the subtraction and the addition exact. This holds only because growth is limited to a factor 2. An engine with faster growth must assign `time = breakpoint`.

### 6.5 Example, `.tran 1n 1u` without source corners

RC low pass driven by `sin(0 1 10meg)`, `tmax = 1 ns` [B][R]. Accepted times: 0, 1e-11, 2e-11, 4e-11, 8e-11, 1.6e-10, 3.2e-10, 6.4e-10, 1.2257807e-9, 2.1182613e-9, then +1 ns each. 1008 points, no rejection, 2017 iterations. The first step is `min(1n, 10n)/10/10 = 10 ps`.

### 6.6 Integration formulas

`NI/nicomcof.c:19-117`, `NI/niinteg.c:17-80`. `i[0]` is the current (or voltage for flux) attached to charge `q[0]`.

| Method, order | Formula |
|---|---|
| any, 1 | `i0 = (q0 - q1)/h` |
| trap, 2 | `i0 = ag0*(q0 - q1) - ag1*i1`, `ag0 = 1/(h*(1-xmu))`, `ag1 = xmu/(1-xmu)`. With `xmu=0.5`: `i0 = 2*(q0-q1)/h - i1` |
| gear, k | `i0 = sum_{j=0..k} ag_j*q_j` |
| gear, 2 | `ag0 = (2h+h1)/(h*(h+h1))`, `ag1 = -(h+h1)/(h*h1)`, `ag2 = h/(h1*(h+h1))` |

Gear coefficients of order k solve, with `s_j = h + h1 + ... + h_(j-1)` (so `s_1 = h`):

```text
sum_{j=0..k} ag_j = 0
sum_{j=1..k} ag_j*(s_j/h)^i = (i == 1 ? -1/h : 0)      for i = 1..k
```

Companion model for all devices: `geq = ag0*dq/dv`, `ceq = i0 - ag0*q0`. The Norton current stamped is `ceq` (plus `ag0*q0 - geq*v` in devices with nonlinear charge).

**The order never exceeds 2.** The only place that raises it is the 1 to 2 test in `ANA/dctran.c:822-833`. `method=gear maxord=6` gives the identical point sequence as `maxord=2` [B]. Orders 3 to 6 are dead code.

Trapezoidal ringing: no damping exists other than the one order-1 step after each breakpoint or non-convergence. `xmu < 0.5` damps but the LTE coefficient stays that of the trapezoidal rule.

### 6.7 Which quantities are controlled

`CKTtrunc`, `ANA/ckttrunc.c:20-57`: `hNew = min(2*h, min over devices of trunc_i)`. Only devices with a `trunc` function take part, and only through these states:

| Device | States tested |
|---|---|
| C | charge |
| L | flux (including mutual terms) |
| Diode | total charge: diffusion, depletion, sidewall and overlap in one state; the sidewall state if RSW is given; `TT*v(qp)` if VP and TT(T) are not 0 (`DEV/dio/diotrunc.c:23-26`) |
| BJT | qbe, qbc, qsub, and qbcx with the quasi-saturation model. **Not** qbx (the external B-C part) |
| MOS1 | qgs, qgd, qgb |
| BSIM3 | qb, qg, qd |
| BSIM4v5 | qb, qg, qd; qcdump with `trnqsMod`; qbs, qbd with `rbodyMod`; qgmid with `rgateMod=3` (`DEV/bsim4v5/b4v5trunc.c:39-49`) |
| OSDI | all reactive states, plus the model's `bound_step` (`src/osdi/osditrunc.c:15-42`) |
| S (voltage-controlled switch) | predicted control value, see 9.8 |
| W (current-controlled switch) | nothing: the function exists but never acts (9.8) |
| V, I, B, E, F, G, H, R | nothing |
| Transmission lines | own rules, not covered here [U] |

Node voltages are never tested. A node without charge can move arbitrarily far in one step. A behavioral C or L (9.2, 9.3) is tested only through its auxiliary element.

### 6.8 The error formula

`CKTterr(q, i)`, `ANA/cktterr.c:24-77`, order k = current order:

```text
volttol   = abstol + reltol*max(|i0|, |i1|)
chargetol = reltol*max(|q0|, |q1|, chgtol)/h
tol       = max(volttol, chargetol)
dd        = divided difference of order k+1 of q over the last k+2 points
C         = trap: k=1: 0.5, k=2: 0.08333333333
            gear: k=1: 0.5, k=2: 0.2222222222
del       = trtol*tol/max(abstol, C*|dd|)
hNew      = k == 1 ? del : sqrt(del)
```

(The table holds gear values up to order 6: 0.1363636364, 0.096, 0.07299270073, 0.05830903790.)

What the numbers mean [A, confirmed numerically]:

- `dd = q^(k+1)/(k+1)!`, but the formula uses it as if it were the derivative. The true local error per unit time is `C*h^k*q^(k+1) = (k+1)!*C*h^k*dd`: **2 times** the estimate at order 1, **6 times** at order 2.
- Together with `trtol = 7` and the acceptance rule `hNew > 0.9*h`, an accepted order-2 step can have a true local error of `6*7/0.81 = 52` times `tol`. With `reltol = 1e-3` this is 5% of the branch current. At order 1: `2*7/0.9 = 15.6` times `tol`.
- The error of the resulting capacitor current, for exact history, is 2 (order 1), 12 (trap) and 9 (gear 2, equal steps) times the estimate.
- `max(abstol, C*|dd|)` compares amperes with coulombs per second squared or cubed. It only prevents division by zero.
- `chgtol` acts through `chargetol`: the estimate is always allowed to be at least `trtol*reltol*chgtol = 7e-17 C` per step, in true error up to 5.2e-16 C. On a 1 fF node that is **0.5 V**. For every charge below 1e-14 C, that is every node below 10 fF at 1 V, the tolerance is loosened by the factor `chgtol/|q|`.

Measured with ngspice 46_1 [B]: RC low pass, RC = 10 ps, 1 V 1 GHz sine, 20 periods, `tmax` = 20 ns:

| C | `chgtol=1e-14` (default): points, max error | `chgtol=1e-20`: points, max error |
|---|---|---|
| 1 pF | 157, 0.012 V | 161, 0.012 V |
| 10 fF | 157, 0.009 V | 161, 0.012 V |
| 1 fF | **38, 0.39 V** | 162, 0.012 V |
| 0.1 fF | **20, waveform lost** (about one point per period) | 161, 0.012 V |

Real SKY130 nodes are in this range. An inverter with W = 1 um and 2 um, L = 0.15 um, biased at 0.9 V, has 3.4 fF at its input and 1.6 fF at its output [B]. A node between two of them holds about 9e-15 C at 1.8 V, less than `chgtol`. Only `tmax` protects it.

### 6.9 Accuracy in practice

1 V step with 1 ns rise at 10 ns, ngspice 46_1 against the exact solution [B]. RC = 1 kOhm, 100 pF. RLC = 2 Ohm, 1 uH, 1 nF in series (Q = 15.8, period 199 ns), output across C. `tstop = 3 us`.

| `tmax` | Options | RC: points, max error | RLC: points, max error |
|---|---|---|---|
| 3 us (LTE alone) | defaults | 33, 14 mV | 131, **627 mV** |
| 3 us | `method=gear` | 34, 26 mV | 189, 695 mV |
| 3 us | `trtol=1` | 39, 4.0 mV | 282, 159 mV |
| 3 us | `reltol=1e-4` | 42, 3.1 mV | 327, 122 mV |
| 3 us | `reltol=1e-5 trtol=1` | 84, 0.25 mV | 1331, 7.4 mV |
| 3 us | `reltol=1e-6 trtol=1 abstol=1e-15 chgtol=1e-18 vntol=1e-9` | 145, 0.057 mV | 2932, 1.6 mV |
| 10 ns (= `tstep`, default) | defaults | 320, 0.28 mV | 322, 95 mV |
| 10 ns | `method=gear` | 320, 1.1 mV | 324, 319 mV |

The same comparison on a SKY130 circuit [B]: 5-stage ring oscillator from the inverters above (deck T10 in section 11), 5 ns, period averaged after 1 ns. Three tight runs (trap with `tmax` 0.05 ps and 0.1 ps, gear with 0.05 ps) agree on 235.4943 ps within 3e-7 relative.

| `tmax` | Options | Accepted points | Rejected | Iterations | Period error |
|---|---|---|---|---|---|
| 5 ns (LTE alone) | defaults | 131 | 32 | 874 | **+12.5 %** |
| 5 ns | `method=gear` | 314 | 99 | 1648 | +5.4 % |
| 5 ns | `trtol=1` | 549 | 201 | 2588 | +1.2 % |
| 5 ns | `chgtol=1e-16` | 722 | 337 | 3275 | +0.77 % |
| 5 ns | `chgtol=1e-18` | 1253 | 455 | 5039 | +0.37 % |
| 5 ns | `chgtol=1e-20` | 2584 | 987 | 8777 | +0.18 % |
| 5 ns | `chgtol=1e-18 trtol=1` | 4441 | 1561 | 13794 | +0.001 % |
| 10 ps | defaults | 508 | 0 | 1821 | +1.3 % |
| 5 ps | defaults | 1008 | 0 | 3025 | +0.33 % |
| 1 ps | defaults | 5008 | 0 | 10369 | +0.025 % |

With `tmax` of 10 ps or less not a single step is rejected: `tmax` alone decides the result. For a PLL this error is a frequency error of the oscillator. Correct error control (`chgtol=1e-18 trtol=1`) is more accurate than the fixed 1 ps grid with fewer points, but needs more iterations because of its rejections.

Conclusions for the harness:

- Never treat ngspice at default options as the truth. Generate references with `reltol=1e-6`, `trtol=1`, small `chgtol` and a `tmax` at least 1000 times shorter than the fastest period of interest.
- To compare algorithms, run both at default options and compare each with the tight reference.

### 6.10 End of the run and output

- `tstop` is in the breakpoint table, so the last point is at `tstop` exactly. The test uses 100 ulp.
- Every accepted point with `time >= tstart` is written, raw, with no interpolation. `tstep` has no influence on the output grid.
- `tstart` is **not** a breakpoint. The first stored point is the first accepted point at or after it: `.tran 1n 1u 0.5u` starts at 5.0028e-7 s in the test circuit of 6.5 [B].
- `.options interp` (`FE/outitf.c:1497-1789`) writes linear interpolation at `tstart + k*tstep`, but at most one grid point per accepted step. If steps are longer than `tstep`, grid points are missing: `.tran 10n 1u 0 100n` gives 14 rows instead of 101 [B].
- The values written are `rhsOld`, one Newton iterate behind (2.6).
- After `stop`/pause the run resumes in `INITPRED` with the saved step.
- `set autostop` ends the run early, once all `.meas` conditions are met (`ANA/dctran.c:430-453`). `stop when time=x` adds a breakpoint at `x` (`:206-215`).
- `rusage` counters: `accept` counts accepted points including `t=0`, `rejected` counts failed attempts, `tranpoints` counts all attempts, so `tranpoints = accept + rejected` (`ANA/dctran.c:282`, `:398`, `:711`, `:729`, `:885`) [B].

## 7. Independent sources

`DEV/vsrc/vsrcload.c:75-475`, `DEV/vsrc/vsrcacct.c`, `DEV/vsrc/vsrcpar.c`. The formulas in `DEV/isrc/isrcload.c` are the same in version 47 (checked with diff). `tstep` and `tstop` are the `.tran` values; both are 0 when no `.tran` has been set up [A].

### 7.1 Which value is used when

| Analysis state | Source with DC value and waveform | Only waveform | Only DC |
|---|---|---|---|
| `.op`, `.dc`, operating point of `.ac` (`MODEDCOP`, `MODEDCTRANCURVE`) | DC value x `srcFact` | waveform at `t=0`, not scaled | DC x `srcFact` |
| Operating point of `.tran` | **waveform at `t=0`** x `srcFact`; the DC value is ignored | same | DC x `srcFact` (current source: `srcFact` squared) |
| `.tran` and `optran` | waveform at `CKTtime` | same | DC |

The DC sweep changes the DC value and sets the "given" flag, so a swept source always uses it.

### 7.2 PULSE(V1 V2 TD TR TF PW PER NP)

| Parameter | Default and edge rule |
|---|---|
| TD | 0. May be negative |
| TR, TF | absent, 0 or negative: `tstep` |
| PW | absent or negative: `tstop`. Exactly five values given (up to TF): 0. PW = 0 is accepted |
| PER | absent, 0 or negative: `tstop` |
| NP (8th) | number of pulses if > 0. With compatibility mode `xs` it is a phase in degrees |

```text
t = time - TD
if NP > 0 and t > NP*PER: return V1
if t > PER: t -= PER*floor(t/PER)              # strictly greater
if t <= 0 or t >= TR+PW+TF: V1
else if TR <= t <= TR+PW:   V2
else if t < TR:             V1 + (V2-V1)*t/TR
else:                       V2 + (V1-V2)*(t-(TR+PW))/TF
```

In mode `xs`: `t` is first reduced by `d = fmod(phase/360, 1)*PER`, lowered by `PER` until `d <= 0`, `t += d`.

If `PER < TR+PW+TF` the pulse is cut by the folding and jumps at the period boundary.

Values from 46 to 47 changed; see 0.4.

### 7.3 SIN(VO VA FREQ TD THETA PHASE)

FREQ absent or 0: `1/tstop`. TD, THETA, PHASE default 0. PHASE in degrees, `p = PHASE*pi/180`.

```text
t = time - TD
t <= 0: VO + VA*sin(p)
t > 0:  VO + VA*sin(FREQ*t*2*pi + p)*exp(-t*THETA)
```

There is no reduction of the argument, so the accuracy of `sin` at large `t` depends on the C library.

### 7.4 EXP(V1 V2 TD1 TAU1 TD2 TAU2)

Absent or 0: TD1 = `tstep`, TAU1 = `tstep`, TD2 = `TD1 + tstep`, TAU2 = `tstep`. **TD1 = 0 cannot be given**: it becomes `tstep`. In Sumac a delay that is given as 0 is 0; one that is absent has the same value as here, and so has TD2 = 0 after a TD1 above 0, as nothing falls before it rises.

```text
t <= TD1: V1
t <= TD2: V1 + (V2-V1)*(1 - exp(-(t-TD1)/TAU1))
else:     V1 + (V2-V1)*(1 - exp(-(t-TD1)/TAU1)) + (V1-V2)*(1 - exp(-(t-TD2)/TAU2))
```

### 7.5 PWL(t1 v1 t2 v2 ...) r=TR td=TD

```text
t = time - TD
t <= t1: v1
t > tn:  without r: vn
         with r:    t = tr + ((t - tr) mod (tn - tr))
find the first i >= 2 with t_i >= t; v = v_(i-1) + (t - t_(i-1))/(t_i - t_(i-1))*(v_i - v_(i-1))
```

- `r < -0.5` switches repetition off. Otherwise `r` must be exactly equal to one of the time values and smaller than `tn`; anything else is an error (`DEV/vsrc/vsrcpar.c:128-166`). `r=0` therefore works only if the list contains `t=0`.
- The first match in the search has `t_i >= t`, so at a repeated time point (a vertical step) the value is the one **before** the step, and just after it the one after the step. Equal time values never cause a division by zero, except when `t` is NaN [A].
- Equal or decreasing times give only a warning (`:114-120`).
- `r=` must follow the list. Written before `pwl(...)` it is ignored without a message (`:139-143`).
- The search is linear from the start at every call: O(number of points) per device load. Long PWL stimuli are slow.
- At the wrap point `t = tn` the value is `vn`, just after it the value at `tr`. If they differ, the waveform jumps.

### 7.6 SFFM(VO VA FC MDI FM TD PHASEM PHASEC)

Defaults: FC `5/tstop`, MDI 90, FM `500/tstop` (also if 0), TD, PHASEM, PHASEC 0. MDI is limited to `[0, FC/FM]`, with a warning printed once per process. In the formulas here and in 7.7 `pm` and `pc` are PHASEM and PHASEC (degrees) times `pi/180`.

```text
t = time - TD
t <= 0: 0                                      # not VO [B]
t > 0:  VO + VA*sin(2*pi*FC*t + pc + MDI*sin(2*pi*FM*t + pm))
```

### 7.7 AM(VO VMO VMA FM FC TD PHASEM PHASEC)

Defaults: VMA 1, FM `5/tstop`, FC `500/tstop`, others 0. This argument order and the formula differ from the older SPICE `AM(VA VO MF FC TD)` form [A, from memory].

```text
t = time - TD
t <= 0: 0                                      # not VO [B]
t > 0:  VO + (VMO + VMA*sin(2*pi*FM*t + pm))*sin(2*pi*FC*t + pc)
```

For both SFFM and AM the output jumps from 0 to `VO` right after `TD`, and there is no breakpoint for it.

### 7.8 Breakpoints

Requested in the accept function, called after each accepted point, including `t=0`.

| Source | Breakpoints |
|---|---|
| V PULSE | TD, TD+TR, TD+TR+PW, TD+TR+PW+TF, TD+PER, and so on. Always only the next one |
| V PWL, I PWL | next time value |
| I PULSE | same corners, different code, see below |
| **SIN, EXP, SFFM, AM** | **none**: not for TD, not for TD1, TD2, not for the start of a sine (`DEV/vsrc/vsrcacct.c:155-173`) |
| TRNOISE | every sample time TS, and every RTS switching time. I source: the next TS is requested only from a point flagged `CKTbreak` that lies on a multiple of TS (`DEV/isrc/isrcacct.c:282-297`) |
| TRRANDOM | TD if TD > 0, then every TS (`DEV/vsrc/vsrcacct.c:303-328`) |

Algorithm for V PULSE (`DEV/vsrc/vsrcacct.c:48-153`), with `next` = stored threshold, initially -1:

```text
if NP > 0 and time-TD > NP*PER: nothing
if time >= next:
    t = time - TD; if t >= PER: t -= PER*floor(t/PER)        # here >=, in 7.2 it is >
    a = t + minBreak
    wait = a < 0:           -t
           a < TR:          TR - t
           a < TR+PW:       TR+PW - t
           a < TR+PW+TF:    TR+PW+TF - t
           else:            PER - t
    setBreak(time + wait); next = time + wait - minBreak
```

So corners closer than `minBreak` to the current time are skipped in favor of the next one. PWL uses the same pattern (`:175-224`). After the end of a non-repeating PWL, `next = tstop`.

**`next` is reset to -1 only in the device set-up** (`DEV/vsrc/vsrcset.c:34`), that is once per job, not per analysis. A second transient in the same job misses every corner before the old threshold: of two identical `.tran` cards the first gave 256 points with exact corners, the second 208 points and no source breakpoints at all [B]. When `optran` solved the `.op` of the same job, the following `.tran` lost the first corner (nearest point 1.028 us instead of 1.0 us) [B]. The I source PWL of version 47 uses the same pattern, but its threshold is never set to -1, so it also survives from one `tran` command to the next [A]. Sumac: reset source state at the start of every transient.

For a repeating PWL no corner is requested at the wrap point itself. The next request comes after the following accepted point [A].

The breakpoint time is computed as `time + wait`, not from the nominal corner formula, so its error is about one rounding per period and grows slowly with the number of periods. Sumac should compute corner k of period n directly as `TD + n*PER + offset_k`.

I PULSE (`DEV/isrc/isrcacct.c:51-163`) uses the older scheme: a new corner is requested only if the current point is flagged as a breakpoint (`CKTbreak`) and lies within `1e-7*PW` of a corner. Consequences [A, reproduced only in the replica]:

- With `PW = 0` the tolerance is 0. At the end of the rise the request is for `TR + PW`, the current time, and is ignored. All later corners are lost, and the pulse is found only by the LTE control.
- The flag is set only when the step was cut to a breakpoint. A step that lands on a corner by chance does not count.

Do not copy this. Use one corner generator for V and I.

### 7.9 Stamps and signs

- Voltage source: branch current is positive when it flows from the positive node **through the source** to the negative node. Branch row: `v_pos - v_neg = value`.
- Current source `I a b value`: current flows from `a` through the source to `b`, i.e. `rhs[a] -= m*value`, `rhs[b] += m*value`. In the code the first card node is bound to the field called `negNode` (`DEV/isrc/isrc.c:48-51`, `isrcdefs.h:30-31`, `isrcload.c:457-458`).
- Of V and I only the current source has a multiplier `m`. B sources have one too.
- Voltage sources declared as RF ports (`portnum`, `z0`) have a series resistance in `.sp` and, in this version, stamp a conductance in all analyses (`DEV/vsrc/vsrcload.c:51-65`). Not analyzed further [U].
- B sources (`DEV/asrc/asrcload.c:41-60`): value times `f = 1 + tc1*dT + tc2*dT^2`, with `dT = T - 300.15 K`, a fixed reference and not `tnom` (T = instance `temp`, else circuit temperature plus `dtemp`). With `reciproctc=1` the factor is `1/f`. Then times `m` (`1/m` with `reciprocm=1`), and times `srcFact` in `MODETRANOP`.
- B source expressions, edge cases (`PAR/ptfuncs.c`, `PAR/ifeval.c`, `PAR/inpptree.c`), [B] unless marked:
  - A division adds `gmin*1e-20` to the magnitude of the denominator.
  - `exp(x)` is 1e99 for `x > 227.956`. `ln(0)` and `log10(0)` are -1e99. The slopes of `sqrt` and `ln` at 0 are 1e32.
  - `ln`, `log10` and `sqrt` of a negative number make the load fail, which ends `NIiter` like non-convergence. Any function result that overflows does the same (`PAR/ifeval.c:110-129`) [A].
  - `log` is the natural logarithm, like `ln`. `u(0) = 0.5`. `temper` is the circuit temperature, not that of the instance [A].
  - `pwl()` continues both end segments linearly. With a descending list the value is right, but the slope comes from a wrong segment (`PAR/ptfuncs.c:380-402`).
  - Powers: values see 0.4; `pwr(a,b)` is `sign(a)*abs(a)^b`. Slopes for a constant exponent `b` use the same code in both versions (`PAR/inpptree.c:335-353`, `:647-654`, `:714-722`):
    - `pow(a,b)`, and `^`, `**` without a compatibility mode: `b*sign(a)*abs(a)^(b-1)`. This fits the `abs(a)^b` of version 46. In version 47 the **sign is wrong for a negative base and an odd exponent**.
    - `pwr(a,b)`, and `^`, `**` with `hsa` or `lt`: `b*pow(a,b-1)` with the `pow()` of that version. In version 46 `pwr` is right, but `^` and `**` with `hsa` have the wrong sign for a negative base and an even exponent. In version 47 `^` and `**` with `hsa` are right, but for a negative base the slope of **`pwr` has the wrong sign for an even exponent and is 0 for a non-integer one**.
    - Measured at `v(a) = -2` [B]. Version 46 with `hsa`: `v(a)**2` has slope +4 instead of -4. Version 46 with `lt`, whose `pow()` is that of version 47: `pow(v(a),3)` is -8 with slope -12 instead of 12, `pwr(v(a),2)` has slope -4 instead of 4, `pwr(v(a),1.5)` has slope 0 instead of 2.12.
    - A wrong slope gives wrong AC results and slow or no convergence, but not a wrong converged DC value. `res_high_po_2p85`, `l=1`, 2 mA, `reltol=1e-9`: 11 iterations with the `pow()` of 47, 6 with that of 46 [B]. Safe in every mode and version is a base that cannot be negative, such as `sgn(x)*pow(abs(x),b)` [B for 46], or a product.
    - `.param` expressions, and braces without node voltages, follow other rules, the same in 46 and 47 (`FE/numparam/xpressn.c:136-141`, `:786-813`) [B]: `pow(x,b)` keeps the sign, `pwr(x,b)` is `abs(x)^b`, and `x**b`, `x^b` are `abs(x)^b`, but keep the sign with `hsa` or `lt`. Compared with B sources in version 46, `pow` and `pwr` have exchanged their meaning.
    - In Xyce `pwr` is the same function as `pow`, and the signed form is called `pwrs` (`Xyce/src/UtilityPKG/ExpressionSrc/ExpressionLexer.l:585-589`).
- **`ddt(x)` is not a proper derivative** (`PAR/ptfuncs.c:427-476`) [B]. It returns the difference quotient of the **previous** accepted step, so it is one step late, and 0 at the first two points, in DC and in AC. It adds nothing to the Jacobian: `i=C*ddt(v)` fed through a resistor R diverges for `R*C > h/2` (stable at 0.48*h, divergent at 0.52*h). After a rejected attempt it keeps the time of that attempt: the value stays frozen until the simulation passes this time, and the next one is divided by a wrong time difference. In a pulse test with 5 rejections 9 of 68 points were wrong, by up to a factor of 2. Sumac: treat the argument as a charge state with the integration formula of 6.6.

### 7.10 Other source types

TRNOISE: linear interpolation between random samples spaced TS, plus DC value; at `t=0` only the DC value (`DEV/vsrc/vsrcload.c:403-426`). TRRANDOM: value held between updates, plus DC. SOUND: sound file, new in 47. EXTERNAL: shared library callback. Random sequences cannot be compared between simulators.

## 8. AC analysis

`ANA/acan.c`, `NI/niaciter.c`, parser `PAR/inp2dot.c:177-240`.

### 8.1 Card defaults (parser)

A warning is printed and the run continues:

- `N < 1` becomes 10.
- `fstart < 0` becomes 1 Hz. `fstart = 0` is accepted for `lin` and is an error for `dec` and `oct`.
- `fstop < fstart` becomes `1000*fstart`: `.ac dec 10 1000 1` sweeps 1 kHz to 1 MHz [B].

### 8.2 Linearization

1. Operating point through `CKTop` in `MODEDCOP`, all methods of section 3. Skipped with option `noopac` if the circuit is linear.
2. One load in `INITSMSIG` at the stored `state0` voltages. Devices store their conductances and capacitances. No solve.
3. For each frequency: clear the complex matrix, every device adds `g + j*omega*C`, `rshunt` is added, `diagGmin` is **not**. Factor, solve. Everything is loaded again at each frequency although only `omega` changes.
4. If a netlist expression uses `hertz`, steps 1 and 2 are repeated for each frequency (`ANA/acan.c:251-306`).

Capacitances are the derivatives of the charges used in the transient, so AC and small-signal transient agree, with these exceptions:

- **Switches (S, W) are always open in AC.** In `INITSMSIG` the switch copies its state from `state1`, which is still zero after an operating point (`DEV/sw/swload.c:62-64`, `DEV/csw/cswload.c:58-60`). A 1k/1k divider with the lower resistor being a closed switch gives 0.5 in `.op` and 1.0 in `.ac`, also with the instance flag `on` and after a transient [B].
- Resistors with `ac=` use that value. In noise analysis it carries the noise to the output, but the thermal noise current is that of the DC value, `4kT/r` [B]. Sumac: 10.6.
- The BJT substrate junction conductance is missing (9.7).

### 8.3 Frequency points

`ANA/acan.c:72-117`, `:195-206`, `:242`, `:366-380`:

| Type | Step | Tolerance `ftol` |
|---|---|---|
| `dec`, `fstop/10 < fstart` | ratio `exp(ln(10)/N)`; 1 if `fstart == fstop` | `ratio*fstop*reltol` |
| `dec`, otherwise | `n = floor(abs(log10(fstop/fstart))*N)`, ratio `exp(ln(fstop/fstart)/n)` | same |
| `oct` | ratio `exp(ln(2)/N)` | same |
| `lin`, N >= 3 | difference `(fstop-fstart)/(N-1)` | `difference*reltol` |
| `lin`, N <= 2 | 0: one point only, at `fstart` | 0 |

```text
f = fstart
while f <= fstop + ftol:
    solve at omega = 2*pi*f
    f = f*ratio   or   f = f + difference
    if ratio == 1 or difference == 0: stop
```

Consequences:

- Values accumulate rounding: 31 points from 1 Hz to 1 kHz end at 1000.0000000000020 Hz [B].
- `dec` over one decade or more hits `fstop` and has exactly `n+1` points. The ratio is slightly larger than `10^(1/N)` when the range is not a whole number of decades. `dec 3 1k 50k` has 6 points, ratio 2.186724, last point 50 kHz [B].
- `dec` over less than a decade and `oct` do **not** hit `fstop`: `oct 2 1k 5k` ends at 4 kHz, `dec 10 1k 1.5k` has 2 points [B].
- With `reltol = 1e-3` and `N >= 2302` points per decade the tolerance is wider than one step and extra points beyond `fstop` appear: `dec 2304 1 1000` gives 6914 points up to 1001.0 Hz [B].
- `lin 2` gives one point [B].
- The point count depends on `reltol`.
- `.noise` takes `10^(1/N)` for every `dec` range, so there the points do not hit `fstop` either: `dec 3 1k 50k` has 6 points, the last one at 46.4 kHz. Its totals end at that point, too [B].

Sumac: `f_k = fstart*10^(k/N)` for `dec`, with 2 for `oct`, computed directly, in `.ac` and in `.noise` alike. The last point is the last of these that is not above `fstop`. The totals of `.noise` go up to `fstop` all the same (10.6). For a point-by-point comparison of `.ac` compare values at the ngspice frequencies.

### 8.4 Solver use

The pivot order is chosen at the first frequency only and then kept for the whole sweep, unless a pivot becomes exactly zero (`NI/niaciter.c:127-156`). A sweep that starts at a very low frequency therefore orders the matrix with nearly no capacitive terms. No residual check. A second AC analysis in the same job keeps the order of the first: the request for the first ordering is set when the matrix is initialized (`NI/nireinit.c:49`), not at the start of each AC analysis.

After the sweep `rhsOld` holds the real part of the last AC solution. An analysis that runs later in the same job starts from it (1.5).

## 9. Elements

Notation: `T` device temperature in K, `Tn` = `TNOM`, `dT = T - Tn`, `r = T/Tn`, `vt = k*T/q`, `vtn = k*Tn/q`, `Tr = 300.15 K`, `m` multiplier. Unless noted, an instance `temp=` replaces the circuit temperature and then `dtemp=` is ignored.

### 9.1 Resistor

`DEV/res/restemp.c:60-111`, `DEV/res/resload.c`.

```text
R0 = given value (limits: 1.2)
     else, if L*W*RSH > 0:  RSH*(L - 2*SHORT)/(W - 2*NARROW)
     else model R, else 1e-3 Ohm
f  = tce given: 1.01^(tce*dT);  else 1 + tc1*dT + tc2*dT^2
G  = m/(R0*f*scale)
```

- `G` is not limited after the temperature factor. A factor of 0 or below gives infinite or negative conductance.
- `L` and `W` are multiplied by the option `scale` when they are read.
- Instance `tc1`, `tc2`, `tce` override the model values.
- `ac=` value: used in AC only, with the same factor.
- The current reported in `.options savecurrents` uses `rhsOld`.
- `R='expression'` becomes a B source `i = v(a,b)/(expression)` if the text after the nodes contains `v(`, `i(`, `temper`, `hertz` or `time` (`FE/inpcom.c:5850-5868`, `:6826-6894`). Only `tc1`, `tc2` and `m` survive. `dtemp`, `scale`, `ac` and TNOM are ignored [B], also `temp` and `tce` [A]. `dT` counts from 300.15 K. Such a resistor has no thermal noise unless `noisy=1` is given or `enable_noisy_r` is set (`:6857-6874`). In the local SKY130 copy these are: `rend` and the body resistor of all `res_high_po_*` and `res_xhigh_po*`, `rpwres` of `res_iso_pw`, the drift resistor `rldd` of all 20 V FETs, and the gate resistor `rg` of `cap_var_lvt`, `cap_var_hvt`, `rf_nfet_01v8_lvt`, `rf_pfet_01v8` and `rf_pfet_01v8_mvt`; see `sky130-dialect.md`.

### 9.2 Capacitor

`DEV/cap/captemp.c:54-94`, `DEV/cap/capload.c:30-81`.

```text
C0 = given value, else model CAP, else CJ*(W-NARROW)*(L-SHORT) + 2*CJSW*((L-SHORT)+(W-NARROW))
C  = C0*(1 + tc1*dT + tc2*dT^2)*scale
q  = C*v
```

- `m` multiplies the stamps, not the stored charge. So `chgtol` and `abstol` in the LTE apply to **one** unit, not to the whole device.
- Active only in transient, AC and the operating point of a transient. In `.op` and `.dc` it is absent from the matrix.
- Defaults of the geometry form: W = model DEFW, 10 um if absent. L = 0; DEFL is read but not used. Without CJ and with THICK > 0, `CJ = DI*eps0/THICK`, or `epsSiO2/THICK` if DI is absent. DEL sets NARROW and SHORT to `2*DEL` unless they are given (`DEV/cap/capsetup.c:37-97`, `captemp.c:54-56`).
- Linear only. `C='expression'` (same trigger as in 9.1) and every `Q='expression'` become circuits with a B source (`FE/inpcom.c:6907-6999`). `C=` is an **incremental** capacitance: `i = m*C(x)*dv/dt`, not `d(C*v)/dt`. `Q=` gives `i = m*dQ/dt`. In both, `tc1` and `tc2` act **inverted**: `tc1=1m` at 100 K above 300.15 K divides the capacitance by 1.1 [B]. The LTE test sees only the auxiliary element. For `C=` that is the charge of a 1 uF capacitor, so `chgtol` has practically no effect; for `Q=` it is the flux of a 1 H inductor, which equals Q [A].
- In the `INITPRED` iteration `q0 = q1` is loaded although the matrix has `geq` (2.5).

### 9.3 Inductor

`DEV/ind/indtemp.c:50-79`, `DEV/ind/indload.c`.

```text
L      = L0*(1 + tc1*dT + tc2*dT^2)*scale
flux   = (L/m)*i                      # i is an unknown of the matrix
branch : v_pos - v_neg - req*i = veq,  req = ag0*L/m,  veq = v0 - ag0*flux0
DC     : req = veq = 0, a short circuit
```

`L0` = instance value; else `nt^2*Lspec` if the instance gives `nt`; else the model value `ind`; else `nt_model^2*Lspec`. `Lspec = mu*mu0*csect/length` times Lundin's correction factor, with `csect = pi*dia^2/4` if `dia` is given (`DEV/ind/indtemp.c:54-61`, `indsetup.c:60-85`).

`L='expression'` (same trigger as in 9.1) becomes a B source, `v = L(x)/m*di/dt`. Here `tc1`, `tc2` act normally, but `dT` counts from 300.15 K (`FE/inpcom.c:7007-7050`).

Every inductor has a branch current unknown. A loop of inductors and voltage sources is singular in DC.

LTE uses `CKTterr` on the flux: `chgtol` is then in webers and `abstol` in volts. The floor `trtol*reltol*chgtol = 7e-17 Wb` corresponds to 70 nA in 1 nH, harmless; the limit `reltol*|v|` on the voltage dominates.

### 9.4 Mutual inductance

`DEV/ind/muttemp.c:50-56`, `DEV/ind/indload.c:52-83`.

```text
M = k*sqrt(|L1*L2|)                   # temperature adjusted L, m not included
flux1 += M*i2;  flux2 += M*i1
matrix(br1,br2) -= M*ag0;  matrix(br2,br1) -= M*ag0
```

- With `m != 1` on a coupled inductor, `L/m` and `M` do not match, so the effective coupling factor is wrong [A].
- The matrix entries are also added in DC, with whatever `ag0` holds. It is 0 at program start; version 47 resets it after a completed transient, but not after a pause (`ANA/dctran.c:452-459`) [A].
- `|k| > 1` or a system that is not positive definite gives only a warning, and none with `indverbosity=0` (`muttemp.c:58`, `:166-204`).

### 9.5 Diode

`DEV/dio/diosetup.c`, `diotemp.c`, `dioload.c`. Verified numerically against the binary: current, conductance, capacitance and charge equal within 8.2e-14 relative for three model cards, three temperatures and 14 bias points from -14 V to 0.95 V, including the deviations listed below [B].

**Geometry**, `diosetup.c:313-366`. Neither `w` nor `l`: AREA and PJ from instance or model. `level=3` with `w` and `l`: `AREA = (w+XW)*(l+XW)*m*scale^2` and `PJ` likewise contains `m`; later everything is multiplied by `m` **again**. With `m=4` the current is 16 times instead of 4 times [B]. `level=1` with `w`, `l`: ignored, AREA = 1. Level 2 is rejected. If `w` or `l` is given, an absent instance AREA is 1 and an absent PJ is 0; the model values are not used. Series resistances: `RS/(AREA*m)` and `RSW/(PJ*m)`, both with TRS1 and TRS2 (`diotemp.c:253-269`).

**Saturation currents** (`F(X, N, E)` is the temperature factor):

```text
Is   = IS*AREA*m*F(XTI, N, 1)             IS  >= epsmin
Isw  = JSW*PJ*m*F(XTI, NS, 1)             NS = 1 if not given, also when N differs
Irec = ISR*AREA*m*F(XTI, NR, 1)           only if ISR is given
Itun = JTUN*AREA*m*F(XTITUN, NTUN, KEG)   Itsw = JTUNSW*PJ*m*(same factor)
tlev 0, 1: F(X,N,E) = exp((r-1)*E*EG/(N*vt) + (X/N)*ln(r))
tlev 2:    F(X,N,E) = exp(E*EG(Tn)/(N*vtn) - E*EG(T)/(N*vt) + (X/N)*ln(r))
           EG(t) = EG - GAP1*t^2/(t + GAP2)
```

**Current**, `V` = junction voltage, `vte = N*vt`, `vtb = NBV*vt` (NBV defaults to N), `e` = 2.71828...

```text
V >= -3*vte:         Ib = Is*(exp(V/vte) - 1)
-BV <= V < -3*vte:   Ib = -Is*(1 + (3*vte/(e*V))^3)      g = 3*Is*(3*vte/(e*V))^3/V
V < -BV:             Ib = -Is*exp(-(BV + V)/vtb)         only if BV is given, else the cubic form goes on
```

The cubic branch replaces the constant `-Is` of the textbook. It joins the exponential with equal value (`-Is*(1 - e^-3)`) and equal slope at `-3*vte` and gives a small conductance in reverse. There is no smoothing at `-BV`, but BV is adjusted so that the current matches:

```text
BV0 = BV - TCV*dT (tlev 0)   or   BV*(1 - TCV*dT) (tlev 1, 2)
Ibv = m*IBV (level 1)        or   IBV*AREA*m (level 3)
It  = Is + Isw
if Ibv < It*BV0/vt: BV(T) = BV0
else: x = BV0 - vtb*ln(1 + Ibv/It)
      repeat up to 25 times: x = BV0 - vtb*ln(Ibv/It + 1 - x/vt)
          stop if |It*(exp((BV0-x)/vtb) - 1 + x/vt) - Ibv| <= reltol*Ibv
      BV(T) = x
```

The result depends on `reltol`. For the SKY130 diode cards (`BV=11.7`, `IBV=1.06e-3`, AREA 10, PJ 14) it is 10.805 V [B].

**Sidewall**: same three regions. With NS given: own `vts = NS*vt`. Without NS: `vte` for the exponential, but NS = 1 in the temperature factor.

**Recombination** (ISR given): for `V >= -3*vte`: `Irec*(exp(V/(NR*vt)) - 1)*((1 - V/VJ)^2 + 0.005)^(M/2)`, added to `Ib`. Below: the value at `-3*vte`, constant.

**Tunneling**: `-Itun*(exp(-V/(NTUN*vt)) - 1)`, sidewall likewise, in all regions, without exponent limit.

**High injection**: `Ib > 1e-18` and IKF given and `V >= -3*vte`: `Ib/(1 + sqrt(Ib/IKF))`. Reverse with IKR likewise, for `Ib < -1e-18`. `Ib` here includes recombination and tunneling. Sidewall with IKP in every region where its current is above 1e-18 A (`dioload.c:485-509`). This is not the usual `sqrt(IKF/(IKF+I))` form. IKF and IKR scale with AREA*m, IKP with PJ*m (`diosetup.c`).

**Total**: `I = Ib + Isw_total + gmin*V`.

**Charge**: bottom, `FCV = FC*VJ`:

```text
V < FCV:  q = VJ*CJ*(1 - a^(1-M))/(1-M),  C = CJ*a^-M,  a = 1 - V/VJ
V >= FCV: q = CJ*F1 + (CJ/F2)*(F3*(V-FCV) + M/(2*VJ)*(V^2-FCV^2)),  C = (CJ/F2)*(F3 + M*V/VJ)
F1 = VJ*(1-(1-FC)^(1-M))/(1-M),  F2 = (1-FC)^(1+M),  F3 = 1 - FC*(1+M)
```

Sidewall the same with VJSW, MJSW, FCS. Diffusion: `TT*I`, where `I` is the **total** DC current with `gmin*V`, sidewall and tunneling included. Overlap: `(Cmetal + Cpoly)*V`, level 3 only, with `Cmetal = m*epsSiO2/XOM*(WM*scale + XM)*(LM*scale + XM)` and `Cpoly` the same with XOI, WP, LP, XP (`diosetup.c:355-360`). A given XOM or XOI is converted from Angstrom to meter, the default 1e4 is **not** (`diompar.c:277-284`, `diosetup.c:293-298`). Without XOM and XOI the overlap is therefore practically 0.

Two variants, read from the source only (UNVERIFIED by execution):

- RSW given: the sidewall junction has its own node behind RSW, its own `gmin`, and no breakdown: its current is 0 for `V < -BV`. With NS it uses its own voltage. Without NS its current is computed from the **bottom** voltage (`dioload.c:334-373`, `:385-389`, `:426-430`, `:449-457`).
- Soft recovery (VP and TT(T) not 0): extra node `qp` with `v(qp)/VP + d(TT*v(qp))/dt = (TT/VP)*I`, extra diode current `(1-VP)/TT*d(TT*v(qp))/dt`, and no diffusion part in the junction charge. `I` is the total DC current (`dioload.c:564-581`, `:844-865`).

**Temperature of junction capacitance**: `tlevc = 0`:

```text
eg(t)  = 1.16 - 7.02e-4*t^2/(t+1108)       (with tlev 2: EG(t) above)
P(t)   = -2*(k*t/q)*(1.5*ln(t/Tr) + q*(-eg(t)/(2*k*t) + 1.1150877/(2*k*Tr)))
V0     = (VJ - P(Tn))/(Tn/Tr)
VJ(T)  = P(T) + (T/Tr)*V0
CJ(T)  = CJ*[1 + M*(4e-4*(T-Tr) - (VJ(T)-V0)/V0)]/[1 + M*(4e-4*(Tn-Tr) - (VJ-V0)/V0)]
```

The constants 1.1150877 (band gap at 300.15 K) and 4e-4 are fixed. `M` in these formulas is already temperature adjusted: `M*(1 + TM1*dT + TM2*dT^2)`. MJSW is not adjusted.

`tlevc = 1`: `VJ(T) = VJ - TPB*(T-Tr)`, `CJ(T) = CJ*(1 + CTA*(T-Tr))`, `VJSW - TPHP*(T-Tr)`, `CJSW*(1 + CTP*(T-Tr))`. **The reference is 300.15 K, not TNOM.** The SKY130 diode cards use `tlevc=1` with `tref=30`, so the 3 K offset applies there.

`TT*(1 + TTT1*dT + TTT2*dT^2)`, `RS*(1 + TRS1*dT + TRS2*dT^2)`.

**Series resistance and area**: the conductance between the terminal and the junction is `AREA*m/RS(T)` (`diotemp.c:254-258`); PJ does not enter. The inner node exists whenever RS of the card is not 0 (`diosetup.c:374-386`). With AREA = 0 the conductance is 0, and the junction hangs with its sidewall, its overlap capacitance and its `gmin` on a node that nothing else reaches: the default solver finds no current, KLU stops with "singular matrix". Run with ngspice 47, `is=1e-14 jsw=1e-10 rs=10`, `area=0 pj=1e-6`: 0 A at 0.8 V and at -16 V, where the same diode without `rs` carries 2.7083 mA and -16.0001 pA. A diode with `area=0 pj=0` and no RS still carries `gmin*V`: -16 pA at -16 V. Sumac leaves out a diode without area behind a series resistance, and says so if that diode has a perimeter or an overlap capacitance. It also leaves out a diode of no size without RS, **where it has 0 A and ngspice has `gmin*V`**. `crates/sumac-models/tests/diode.rs` has the numbers.

**Defects to know when comparing** (do not copy; add a compatibility switch only if needed):

| Defect | Where | Effect |
|---|---|---|
| Sidewall breakdown uses a variable that is 0 unless RSW is given | `dioload.c:449-457` | With JSW given and NS not given, the sidewall carries no breakdown current. For the SKY130 card, area 10, pj 14, at -11.7 V: -8.297 mA, and 2.30 mA more would be expected [B] |
| Derivative of the recombination factor lacks `1/VJ` and is multiplied by the factor twice | `dioload.c:398-401` | Slower Newton convergence, wrong AC conductance with ISR |
| Sidewall charge above `FCS*VJSW` uses F1 of the bottom junction | `dioload.c:559` | Charge step at the transition |
| With RSW the sidewall state stores capacitance instead of charge | `dioload.c:596-597` | Wrong sidewall current in transient |
| `ic=` is overwritten by the difference of the node `.ic` values, because the "given" flag is never set | `diogetic.c:28-32`, `dioparam.c:62-63` | With `uic` and only `ic=`, the diode starts at 0 V [B] |
| `m` squared for level 3 with `w`, `l` | `diosetup.c:335-366` | see above [B] |
| Self-heating derivatives for `tlev=2` have a wrong denominator, tunneling ones lack KEG | `diotemp.c:132-133`, `:152`, `:160`, `:168`, `:179` | Newton only |

### 9.6 BJT (Gummel-Poon), DC and charge

`DEV/bjt/bjtload.c:425-750`. `ibe`, `ibc` are normalized to the transport current. Verified against the binary with all quantities within 7.3e-14 relative, T = 27, 100, -40 C, 6 bias points, AREA = 1 [B].

```text
Region rule for every junction with factor n: V >= -3*n*vt: I*(exp(V/(n*vt)) - 1), else the cubic form of 9.5
ibe  = IS_be*f(vbe, NF)          ibc  = IS_bc*f(vbc, NR)
iben = ISE*f(vbe, NE) + gmin*vbe ibcn = ISC*f(vbc, NC) + gmin*vbc
q1 = 1/(1 - vbc/VAF - vbe/VAR)
q2 = ibe/IKF + ibc/IKR
qb = q1*(1 + s)/2,  a = max(0, 1 + 4*q2),  s = sqrt(a), or a^NKF if NKF is given
     a = 0: s = 1, not 0 [B] (bjtload.c:571-578)
     without IKF and IKR: qb = q1
ic = (ibe - ibc)/qb - ibc/BR - ibcn
ib = ibe/BF + iben + ibc/BR + ibcn
rbb = RBM + (RB-RBM)/qb                                          # IRB = 0
      RBM + 3*(RB-RBM)*(tan(z)-z)/(z*tan(z)^2)                   # IRB given
      z = (-1 + sqrt(1 + 14.59025*x))/(2.4317*sqrt(x)),  x = max(ib/IRB, 1e-9)
```

Constants 14.59025 and 2.4317 approximate `144/pi^2` and `24/pi^2`. If RBM is not given, RBM = RB. The dependence of `rbb` on bias is not in the Jacobian.

`q1` has no protection: it goes through infinity and changes sign when `vbc/VAF + vbe/VAR` reaches 1.

Substrate junction: with ISS given `ISS*(exp(min(709, vsub/(NS*vt))) - 1) + gmin*vsub` above `-3*NS*vt`, cubic below; without ISS only `gmin`. NPN is vertical (substrate to **internal** collector), PNP lateral (substrate to **internal** base) by default (`bjtsetup.c:521-527`); `subs=` overrides.

Charges:

```text
vbe > 0 and TF != 0:
    ftf = XTF*exp(vbc/(1.44*VTF))*(ibe/(ibe + ITF))^2       # factors left out if VTF or ITF is 0
    ibe' = ibe*(1 + ftf)/qb                                  else ibe' = ibe
qbe  = TF*ibe' + Qdep(vbe; CJE, VJE, MJE, FC)
qbc  = TR*ibc  + Qdep(vbc; CJC*XCJC, VJC, MJC, FC)
qbx  =           Qdep(vbx; CJC*(1-XCJC), VJC, MJC, FC)        # vbx = external base to internal collector
qsub = Qdep(vsub; CJS, VJS, MJS) for vsub < 0,  CJS*vsub*(1 + MJS*vsub/(2*VJS)) for vsub >= 0
```

`Qdep` is the diode depletion charge. The cross derivative `d(qbe)/d(vbc)` is stamped as a transcapacitance. `qbx` is not part of the LTE test and `vbx` is not limited.

Excess phase (PTF), second order Weil approximation with fixed backward Euler: `td = PTF*(pi/180)*TF`, `a = 3h/td`, `b = 3(h/td)^2`, `d = 1 + a + b`:

```text
ix0 = (ix1*(1 + h/h1 + a) - ix2*h/h1)/d + (b/d)*ibe/qb       # replaces ibe/qb in ic
```

In `INITTRAN` `ix1 = ix2 = ibe/qb` (`bjtload.c:601-605`). `td` uses TF without its temperature factor (`bjttemp.c:56-57`). This recursion is used in the transient only and is not covered by the LTE. AC rotates `gm+go` by the exact phase `td*omega` (`bjtacld.c:57-63`).

Quasi-saturation (RCI given), Kull form, `K(v) = sqrt(1 + GAMMA*exp(v/vt))`, `vrci > 0`:

```text
Iohm = (vrci + vt*(K(vbci) - K(vbcx) - ln((1+K(vbci))/(1+K(vbcx)))))/RCI
Irci = Iohm/(1 + |vrci|/VO) + gmin*vrci;   Qbci = QCO*K(vbci);   Qbcx = QCO*K(vbcx)
vrci <= 0: Irci = vrci/RCI + gmin*vrci, Qbci = Qbcx = 0
```

The charges jump from `QCO*K` to 0 at `vrci = 0`, and the derivative at `DEV/bjt/bjtload.c:519` divides by `1+K(vbci)` instead of `1+K(vbcx)`. Not checked by execution.

### 9.7 BJT temperature and area

`DEV/bjt/bjttemp.c:40-333`.

```text
F  = (r-1)*EG/vt + XTI*ln(r)
IS(T)  = AREA*IS*exp(F)
IBE and IBC both given: IS_be = AREA*IBE*exp(F/NF), IS_bc = AREAx*IBC*exp(F/NR)
otherwise:              IS_be = IS(T),              IS_bc = AREAx*IS(T)      <- area squared
BF(T)  = BF*r^XTB  (tlev 0),  BF*(1 + XTB*dT)  (tlev 1),  or BF*(1 + TBF1*dT + TBF2*dT^2) if given; BR alike
ISE(T) = AREA*ISE*exp(F/NE)/b,  ISC(T) = AREAx*ISC*exp(F/NC)/b,   b = r^XTB or 1 + XTB*dT
AREAx  = AREAB (vertical) or AREAC (lateral); both default to AREA
CJE, CJC, CJS, VJE, VJC, VJS: diode formulas of 9.5; tlevc = 1 uses T - TNOM here (the diode uses T - 300.15)
MJE, MJC, MJS: linear and quadratic coefficients, then limited to 0.999
VAF, VAR, IKF, IKR, NF, NR, NE, NC, NS, RC, RE, RB, RBM, IRB, ITF, TF, TR: factor 1 + t1*dT + t2*dT^2
Vcrit  = vt*ln(vt/(sqrt(2)*IS(T)))
```

**The base-collector saturation current scales with area squared** unless IBE and IBC are both given (`bjttemp.c:179`, `:198-202`; `bjtsetup.c:414-419`). Measured in reverse operation, `is=1e-15`: `area=1`: -17.81 uA; `area=3`: -160.3 uA (9 times); `area=3 areab=1 areac=1`: 3 times [B]. This affects saturated or reverse-operated transistors with `area != 1`, and the transport current is no longer reciprocal. `m=` is not affected. Devices with `vbc <= 0`, for example in a bandgap core, are not noticeably affected.

Other area rules: IKF, IKR, IRB, ITF and CJE times AREA; RC, RE, RB, RBM divided by AREA; CJC times AREAx; CJS times AREAC (vertical) or AREAB (lateral); ISS like CJS if IBE and IBC are given, else times AREA; RCI, VO, GAMMA, QCO not scaled (`bjttemp.c:83-129`, `:203-228`, `:275`, `:291-294`, `:310-313`).

`tlev = 3`: `IS(T) = AREA*IS^(1 + TIS1*dT + TIS2*dT^2)`. IBE and IBC use the same coefficients, ISE, ISC and ISS their own (TISE1/2, TISC1/2, TISS1/2), each as an exponent of the same form (`:183-196`, `:250-253`). For `tlev` 2 and 3 the factor `b` is not computed: BF and BR without TBF1/2, TBR1/2 use the value left by the instance processed before, 1 at first (`:31`, `:231-243`).

Quasi-saturation parameters: RCI at least 0.01, defaults VO 10, GAMMA 1e-11, QCO 0. With `quasimod=1`: `RCI*r^CN` (CN 2.42 for NPN, 2.2 for PNP), `VO*r^D` (D 0.87, 0.52), `GAMMA*r^XTI*exp(-VG*(1-r)/vt)` with VG 1.206 (`bjttemp.c:215-229`, `bjtsetup.c:163-175`, `:364-381`).

Other points: `bjtacld.c` stamps the substrate capacitance but not the substrate junction conductance; `tlev = 2` leaves all currents unset; ISS uses whichever temperature factor was computed last: `exp(F/NR)` if IBE and IBC are given, else `exp(F)` (`bjttemp.c:181-182`).

Defaults (`bjtsetup.c`): IS 1e-16, BF 100, BR 1, NF, NR 1, NE 1.5, NC 2, ISE, ISC 0 (a value > 1e-4 is taken as a multiple of IS), VJE, VJC, VJS 0.75, MJE, MJC 0.33, MJS 0, XCJC 1, FC 0.5 (limited to 0.9999), EG 1.11, XTI 3, XTB 0, NKF 0.5 (limited to 1), NS 1.

### 9.8 Switches

`DEV/sw/swload.c`, `swtrunc.c`. `Ron` default 1 Ohm, `Goff` default `gmin` (its value at set-up). The current-controlled switch (`DEV/csw/cswload.c`) follows the same rules with a current, with the exceptions listed below.

- Two states and an abrupt change of conductance. On above `VT + |VH|`, off below `VT - |VH|`. In between: with `VH > 0` the previous state is kept. With `VH < 0` the state changes on **entering** the band and is then kept (`swload.c:76-92`).
- **`VH = 0` runs through the branch for `VH < 0`** (`:69`, `:76`), so a control voltage exactly equal to VT toggles the switch. With the defaults VT = VH = 0 and a control voltage of 0 V the operating point shows a closed switch [B].
- The stored state has four codes: 0 off, 1 on, 2 off inside the band, 3 on inside the band. With `VH <= 0`, entering the band turns 0 into 3 and 1 into 2 in `INITFLOAT` (`:81-91`), but 0 into 1 and 1 into 0 in `INITTRAN` and `INITPRED` (`:113-121`).
- In `INITJCT` and `INITFIX` the switch keeps its initial state (`off` unless the instance says `on`), whatever the control voltage is. The true state is found in `INITFLOAT`.
- A change of the state **code** in `INITFLOAT` raises `noncon`, also when the conductance stays the same (`:94-97`).
- Step control, `swtrunc.c:21-47`: with `dv = control(now) - control(previous)` moving towards the threshold `ref`: `hNew <= h*(0.75*|ref - v| + 0.05)/|dv|`. `ref = VT + VH` for code 0 and a rising control, `VT - VH` for codes 1, 2, 3 and a falling control. A switch that is off inside the band (code 2) gets no limit on its way up. The constant 0.05 V is absolute. The value enters the acceptance test of 6.2, so it can also reject the step.
- **The current-controlled switch has no step control.** The line that stores its control value is commented out (`cswload.c:132`), so `cswtrunc.c` always sees a change of 0. Control ramp 0 to 1 in 100 us, threshold 0.5, `.tran 1u 100u 0 100u`: S has points at 32.26 us and 50.565 us, W at 20.48, 40.96 and 70.48 us [B].
- Other differences of the current-controlled switch: in `INITFLOAT` with IH > 0 it keeps the state of `state1`, S that of `state0` (`cswload.c:71`, `swload.c:75`); in `INITTRAN` and `INITPRED` with IH <= 0 it writes codes 3 and 2 instead of 1 and 0 (`cswload.c:117-122`).
- **In a DC sweep the kinds of switch start a curve differently.** The states are rotated before every point (`ANA/dctrcurv.c:285-288`), so `state1` is the point before, across the curves of a nested sweep as well, and every curve begins in `INITJCT` (`:221`, run by `NIiter` at `:306`). S with VH > 0 keeps inside the band what that pass has just set (`swload.c:75`): each curve starts afresh. W with IH > 0 keeps `state1` (`cswload.c:71`), and both switches with a hysteresis of zero or less decide from `state1` (`swload.c:83-88`, `cswload.c:82-87`): a curve that begins inside the band goes on from the last point of the curve before, and W with IH > 0 is open at the first point of the analysis even if the instance says `on`. Confirmed by running ngspice 47 with `.dc vx 0.5 0.9 0.2 vd 0 1 1` and all eight combinations of S or W, hysteresis 0.2 or -0.2, with and without `on`. Sumac starts every curve afresh, like an operating point, for every switch.
- No breakpoint, no order reduction and no step cut happens when the switch changes. The step in which it changes uses the trapezoidal rule across the discontinuity.
- In AC it is always open (8.2).

For power converters this is the weakest part of ngspice: the switching instant is only found to within one time step.

## 10. Where ngspice loses accuracy or time

Each entry: what the code does, what it costs, what Sumac should do. All conclusions are [A] unless another tag is given.

### 10.1 Accuracy

1. **Local error control is weak and partly blind** (6.8). Missing factorial, `trtol=7`, a charge floor of 7e-17 C per step, no test of node voltages, no test of `qbx`. Measured at default options with a large `tmax`: 0.63 V error on a 1 V step into an LC circuit, 0.39 V error of a 1 V, 1 GHz sine on a 1 fF node, and 12.5% period error of a SKY130 ring oscillator [B] (6.9).
   Sumac: use the exact error constants (BE `h^2/2*q''`, trap `h^3/12*q'''`, variable step forms), estimate the error on node voltages by a predictor-corrector difference or on charge per node, normalize by node capacitance times a voltage tolerance, and do not depend on `tmax`. Keep `tmax` as an option only.
2. **The reported solution is one Newton iterate old** (2.6). Sumac: report the newest solution and evaluate charges there.
3. **No current balance test** (2.4). The voltage difference test passes on slowly converging iterations and on high-impedance nodes. Sumac: test the residual per node against `reltol*sum|i| + abstol` in addition to the update test, and reject non-finite values.
4. **Charge conservation in switched-capacitor circuits**: the stored charge belongs to the old iterate while the node equation was balanced with the linearized charge of the new one. To first order the mismatch per step on a node is `(C + h*G)*(v_new - v_old)`, bounded only by the Newton tolerance, that is about 1e-3 of the charge at default options. Quadratic convergence usually makes it much smaller, but nothing guarantees it. Sumac: residual form with charges evaluated at the accepted solution; test the residual in coulombs on capacitive nodes.
5. **Trapezoidal ringing**: one backward Euler step after a source corner is the only damping. A switch, diode turn-off or MOSFET commutation inside a step gives no order reduction. Sumac: detect events, or offer TR-BDF2 or gear 2 as the default for switching circuits.
6. **Switching instants are not located** (9.8). In a converter with a 10 ns step each switching edge can be wrong by up to 10 ns. The current-controlled switch has no step control at all. Sumac: treat threshold crossings of S, W, comparators and digital inputs as events and find them by interpolation.
7. **Waveforms without breakpoints**: SIN with delay, EXP, SFFM, AM (7.8). Sumac: breakpoints at every delay, plus a step limit of a fraction of the period for periodic sources.
8. **Frozen pivots** with an exact-zero test only (2.7). Growth can destroy digits without any message. Sumac: monitor pivot growth or do one residual check, with one step of iterative refinement; refactor with pivoting when the test fails.
9. **Accumulated rounding** in AC frequencies, DC sweep values and periodic breakpoints (8.3, 3.10, 7.8). Sumac: compute from the index.
10. **AC of switches is wrong** (8.2) [B].
11. **Temperature and limiting constants** fixed at 27 C (4.5, 9.5). It affects convergence at 125 C or -40 C, and with `tlevc=1` also the result.

### 10.2 Time

1. **Two full iterations per point at least** (2.5). For a linear circuit exactly half of the work is unnecessary. For mildly nonlinear steps the second factorization only confirms the first. Sumac: after the first solve evaluate the residual at the new solution. If it passes, accept. This replaces a factorization and solve by one function evaluation, and that evaluation gives the charges needed for the history.
2. **The Jacobian is always rebuilt and refactored**, also when nothing changed: idle digital parts, linear networks, constant step size. Sumac: keep the factorization while `h` and the conductances change little (modified Newton); separate the linear part of the matrix and copy it; activate device groups by voltage change.
3. **Bypass is off** by default, and when on it is excluded in the predictor iteration (4.6). At most half of the evaluations can be saved. Sumac: decide by comparing the predicted voltages with those of the last evaluation.
4. **Default `tmax = tstep`** forces a dense grid. Deck T1 of section 11: 1008 points and 0.65 mV maximum error with the default; 86 points, 31 rejected attempts and 11 mV error with `tmax = tstop` [B]. The default hides the weak error control at 12 times the cost. Users pick `tstep` for plotting. Sumac: separate output grid and internal steps; output by interpolation of the integration polynomial.
5. **Step growth of at most 2, restart at one tenth after each breakpoint** (6.4). A converter with 4 corners per period spends most of its points on these restarts. Sumac: scale the restart step with the actual solution derivative after the event.
6. **Non-convergence costs `h/8` and order 1**, and the retry starts from the same prediction (6.3). With the iteration floor of 100 (2.2) a hopeless step burns 101 full iterations first. Sumac: watch the convergence rate, give up after a few diverging iterations, reduce `h` by 2 to 4.
7. **Source stepping repeats converged points** and spends about 17 steps on easy circuits (3.5). Sumac: continuation with a predictor along the path.
8. **AC reloads every device at every frequency** (8.2). Sumac: keep `G` and `C` and form `G + j*omega*C` by a vector operation. Frequencies are independent and suited to threads and GPUs.
9. **Model evaluation dominates**: in the 10-transistor ring of 6.9 the load takes 73 to 75% of the transient time, 0.50 us per BSIM4v5 instance and iteration on one thread [B, version 46_1 without OpenMP on an Apple M3 Max, other jobs running]. This is the number to beat per core.
10. **Data layout**: linked lists per model and instance, and with Sparse 1.3 a linked list per matrix element. Each load follows pointers for every stamp. Sumac: structure of arrays per model card and a precomputed index list for the stamps (see `gpu-portability.md`, `sparse-lu.md`).
11. **Small constant costs**: `state0` is copied in every iteration for a damping option that is off (`NI/niiter.c:247-251`); each breakpoint insertion allocates a new array; PWL is searched from the start.

### 10.3 Robustness

1. **`pnjlim` is discontinuous** and moves a rising voltage down for `2 < dV/vt < 2.135` (4.1). A cycle of period 2 near that step size is possible. Sumac: use a continuous, monotonic function, for example `vold + vt*(1 + ln(dV/vt))` for `dV > vt`, which matches the unlimited voltage in value and slope at `dV = vt`.
2. **Limiting without a convergence flag** in `fetlim`, `limvds` and the discarded `vbs` flag with `rbodyMod=1` (4.5). Sumac: every limiter reports whether it changed the voltage.
3. **Absolute voltage constants** (3.5 V, 2 V, 4 V) in the FET limiters do not suit 1.8 V, 5 V and 20 V devices in one circuit. Sumac: derive them from the device rating or from `vth`.
4. **The gmin leftovers** (1.4): the transient may run with another circuit than the operating point. Sumac: the final solve of every method uses exactly the final circuit.
5. **Source stepping does not scale** waveform-only sources in `.op` or controlled sources (3.7). Sumac: scale every independent source, in every analysis.
6. **`optran` accepts whatever state exists at 10 us** (3.8). Sumac: require the residual of the DC equations to pass before an operating point is accepted.
7. **`delmin` below the resolution of time**: `delmin = 1e-11*tmax`, and doubles near `tstop` are 1.1e-16 to 2.2e-16 times `tstop` apart. For `tstop/tmax` above about 1e5, for example 1 ms with 10 ns steps, `time + delmin` rounds back to `time`. An accepted step of that size changes the state but not the time. Below that ratio `h` is already rounded coarsely [A]. Sumac: set the minimum step from the resolution of `time`, keep `h` as the primary variable and store time as a compensated sum.
8. **A failed first time step changes the initial charges** of linear C and L without a message (6.3) [B]. Sumac: keep the last accepted solution in its own vector and start every retry from it.
9. **DC sweeps in `hs` and `hsa` mode return unstable solutions** of bistable circuits (3.10) [B]. Sumac: continue every sweep point from the previous one, in every mode.
10. **The BSIM4v5 parameter check depends on the call history** (1.2) [B]: the same `op`, repeated, can give another current or fail. Sumac: device parameters are a function of card, size and temperature only.

### 10.4 Suggested defaults for Sumac

| Item | ngspice | Sumac proposal |
|---|---|---|
| Convergence | update + device currents at old iterate | update + node residual at new iterate |
| Reported point | previous iterate | newest iterate |
| Iteration limit | 100 minimum | 10 to 15 in transient, divergence test |
| LTE | charge, `trtol=7` | node based, correct constants, safety factor near 1 |
| Method | trap | trap for continuous, TR-BDF2 or gear 2 for switching; event restart |
| Step growth | 2 | 2 to 4 with `time = breakpoint` assignment |
| `tmax` | `tstep` | `(tstop-tstart)/50` and source period limits |
| Output | raw points | raw points, or exact grid by polynomial interpolation |
| Constants | per core and per model | per model family, never mixed |

### 10.5 ngspice-compatible mode

To reproduce ngspice step by step, for regression and debugging, an engine must copy all of these. Each one affects the step sequence, the iteration count or the printed values:

- iteration loop 2.2 including the forced second iteration and output of `rhsOld`;
- the device tests of 2.4 if version 47 is the reference; version 46 ignores their result;
- `rhsOld` left as it is after a failed attempt, also in the first step (6.3);
- `pnjlim` 4.1 exactly, with the old value from `state0`;
- device voltage extrapolation, not node extrapolation, in `INITPRED`, with old charges copied in linear C and L;
- the LTE formula 6.8 including the missing factorial, and `min(2h, ...)`;
- the order test 6.2, including the use of the order 2 step when the order returns to 1;
- breakpoint rules 6.4 with `minBreak = 1e-10*tmax`;
- the source accept functions 7.8, called at `t=0` too;
- no new charge integration for bypassed devices, if `bypass=1` is used (4.6);
- gmin on voltage source pivots if the Sparse counts of gmin stepping are to match (1.3).

A 900-line Python program with exactly these rules reproduces the point count, the rejected steps and the iterations of ngspice 46_1 on all decks of section 11. The one known difference is a current source with `PW=0`: version 46 reads it as `tstop`, the replica follows version 47 (0.4) [R].

### 10.6 Where Sumac differs on purpose

These are decisions, not gaps. What concerns the reading of a deck is listed at the top of `crates/sumac-netlist/src/lib.rs`.

- **Stress distances of BSIM4 4.6 cards.** `sa`, `sb`, `sd` and `sc` are lengths, and `.option scale` applies to them as it does for version 4.5. ngspice 47 scales them for 4.5 and not for 4.6. No device of the SKY130 kit passes them to a 4.6 card (`sky130-dialect.md`, section 5).
- **A perimeter that is shorter than the edge along the gate leaves no side wall, whatever the version of the BSIM4 card.** `ps` and `pd` include that edge. ngspice keeps the difference at 0 from version 4.6 on; before that it goes on with a negative length, in forward bias. Where a card has more capacitance per metre of side wall than of gate edge, a junction without area then has a negative capacitance, and by the equations the body behind its resistors runs away within femtoseconds. ngspice takes steps that are too long to show it; Sumac's own were not. The 5 V transistors of SKY130 are such cards, and their subcircuits hand on `ps = pd = 0` where nobody gives them. One warning for each run names the first transistor and says how many there are, but not one whose area is 0, too: that kit writes this itself where diodes stand for the junctions, and a netlist from a layout where a neighbour counts the diffusion. With an area of 0 and a perimeter that is too short nobody has given a junction, and before version 4.6 it has no trap-assisted current along the gate (`jtsswgs`) either. ngspice comes to the same where side wall and gate edge leak alike, because the negative length takes that current away again [B]. So does the foundry's HSPICE for `pfet_03v3` of GF180MCU: 1.0335e-14 A in the drain at 125 Celsius. From version 4.6 on ngspice has the current there [B], and so has Sumac.
- **The resistance of the diffusions counts the same ends as their area** (`geomod`, `rgeomod`; chapter "Layout-Dependent Parasitics" of the manual, which has two tables, a drawing and no formula). Areas, perimeters and, with `rgeomod=1`, resistances were compared with ngspice for all values of `geomod`, 1 to 7 fingers and both values of `min` [B]. Areas and perimeters agree. The resistances agree, but for two cases in which ngspice contradicts its own areas: an even number of fingers with merged ends (`geomod` 4 to 8; up to 22 % of the drain current in the layouts tried), and `geomod` 9 and 10, which are meant for an even number of fingers, with a single one (5 to 10 %).
- **`rgeomod` 2 to 8 work in every version.** Versions 4.5 and 4.6 of ngspice know 0 and 1 only, say so and go on with another value [B]. Sumac has the contacts of the manual's table, with the resistances that ngspice's version 4.8 shows. Where `rgeomod` says that the diffusion at an end is merged and `geomod` that it is not, the transistor is refused.
- **Limits of the reverse junction current are repaired as the manual says** (`diomod` 0 and 2; note 8 of its appendix): `bvs`, `xjbvs`, `ijthsrev` and those of the drain that are out of range get their default, with a message, in every version. ngspice does so in version 4.5; in 4.6 it makes them 0 [B]. With `diomod=0`, which has no limiting resistance, the exponential goes on as a straight line where the current is exp(100) times the saturation current: no result is there, but Newton's method may pass by.
- **Noise of a transistor with several fingers, `tnoimod=0`, version 4.5.** The manual adds the resistance `Rds` of the lightly doped drain to the channel's in equation (10.10). ngspice takes that of one finger for all of them, and 4 fingers of 0.3 um with `rdsw=200` make 3.08 times the noise of one [B]. In Sumac they make 4 times the noise, as 4 transistors do, and as in ngspice's version 4.6.
- **Thermal noise of the channel, BSIM4, `tnoimod=1`.** Sumac follows the manual (BSIM4.3.0, equations 9.2.3 to 9.2.6) for every card, ngspice for 4.6 cards only. The model turns a part of the channel's noise into a voltage in series with the source, of `4kT*theta^2*Vdseff/Ids`, so that the gate feels it, and leaves `4kT*Vdseff/Ids*((Gds+beta*(Gm+Gmbs))^2 - theta^2*(Gm+Gds+Gmbs)^2)` in the channel. While gate and body are held, the drain gets `4kT*Vdseff/Ids*(Gds+beta*(Gm+Gmbs))^2` from both together, whatever `theta` is. The voltage adds to the noise of the source resistance, whose conductance `gs` counts `1 + theta^2*gs*Vdseff/Ids` times. The code of version 4.5 divides by this instead (`DEV/bsim4v5/b4v5noi.c:184-188`), so that the part is lost. Nor does it limit `theta`, so that less than nothing can be left for the channel (`:322-333`), and the result is NaN. The code of version 4.6 multiplies, and holds `theta` at or below 0.9 and `0.9*beta` (`DEV/bsim4/b4noi.c:184-204`). Sumac does so for both versions. With `version=4.62` written into the cards of SKY130, ngspice 47 and Sumac agree within 1e-6 at ten points in saturation, and within 2e-6 from 1 Hz to 1 MHz in the output noise of a whole circuit (`ldo12-ea` in `tests/corpus`, with `enable_noisy_r` set). With the cards as they are ngspice has too little noise: [manual.md](../manual.md#before-comparing-with-ngspice) says how much. At `Vds=0` the model itself makes `Vdsat/(Vdsat+delta)` of `4kT*Gds`, because `Vdseff` starts with that slope. This is not changed.
- **Thermal noise of a weak channel, BSIM4, `tnoimod=1`.** All versions of the code take `Ids/Vdseff` as at least 1 nS a finger in the formulas above (`DEV/bsim4v5/b4v5ld.c:1995-1996`, `DEV/bsim4/b4ld.c:2188-2189`). The manual does not say so. Sumac takes the value as it is, for every card. In ngspice an `nfet_01v8` 1/8 of SKY130 has 14 % of its noise at 7 pA and 53 % at 23 pA. The limit has a second effect: it is all that stops the voltage in series with the source, which grows as the channel vanishes, up to some 1 uV per root of a hertz. It shakes the overlap and the junction capacitance as well. In ngspice with a 4.6 card an open switch `nfet_01v8` 10/0.15 leaves 161 uV on 1 pF up to 1 GHz and 1.6 mV up to 100 GHz, where `sqrt(kT/C)`, 64 uV, is the most that can be. A channel induces noise in the gate through its own charge. So `theta` falls with that charge below threshold here, as `Vgsteff/(2*Vt)`. This rule is Sumac's own; it makes no difference to the noise of the drain current. In the SKY130 kit only `pfet_20v0` has a 4.6 card.
- **A channel without current sends no thermal noise into its gate, BSIM4, `tnoimod=1`.** By the manual and in the code of both versions the voltage in series with the source, `4kT*theta^2*Vdseff/Ids`, is there at every drain voltage. In a channel without current that contradicts the second law: it is a resistor in equilibrium, and by the equations of the model there is no loss in its gate, so that a noise there would be out of nothing. It would also matter which end is called the source. The effect grows with the capacitance of the channel. In ngspice with cards of version 4.6 a closed `pfet_g5v0d10v5` 5/20 at -1.25 V leaves 764 uV on 1 pF up to 100 GHz, and 214 uV with drain and source exchanged, where 64 uV is the most that can be [B]. Sumac multiplies `theta` by `Vds/Vdsat` below saturation, for every card: 60.7 and 59.8 uV. In saturation nothing changes, and the noise of the drain current is the same at every voltage. This rule is Sumac's own.
- **Shot noise is that of both directions.** The current through a junction is the difference of two streams, with the ratio `exp(qV/kT)`, and its noise goes with their sum: `2q|I|*coth(q|V|/2kT)`, which is `2q|I|` from some tenths of a volt on and `4kT*dI/dV` at 0 V. What crosses the base of a bipolar transistor has `2q*(IF+IR+IS_F+IS_R)/qb`, from the emitter and from the collector together. ngspice has `2q|I|` of the difference, and in a bipolar transistor `2q|Ic|` and `2q|Ib|` of the sums over its junctions, so that a diode at 0 V is silent and a saturated transistor nearly so [B]. In ngspice the current through `gmin` counts as well; here it does not.
- **Shot noise of the junctions of a transistor.** Each junction of a BSIM3 and a BSIM4 transistor has that noise, too. ngspice has none [B]. It matters where the channel is off.
- **`ac=` on a resistor is its value in `.noise` as well.** The thermal noise is `4kT` over that value, at which the noise also travels. ngspice takes `4kT/r` of the DC value: `1k ac=1meg` on 1 pF gives 2.0 mV, where `sqrt(kT/C)` is 64 uV [B].
- **A resistance of 0 or below makes no thermal noise**, whether it is a number, an equation or the value of `ac=`, and a message at the run names the resistor. ngspice takes `4kT/R` for a number with its sign, so that it takes noise power away from the others, and gives an equation nothing [B].
- **The totals of `.noise` go from `fstart` to `fstop`, whatever the steps are.** ngspice adds the areas under straight lines in logarithmic axes between the printed points and ends at the last of them [B]. Sumac takes five neighbors at a time. Where the whole and its halves differ by more than 4 % and 1 %, or the five span more than a decade, it asks for the noise in between and does each half in the same way. Up to 10,000 more frequencies are asked for, and if that is not enough a message says so. The result is within 0.4 % of the power for tanks with quality factors from 0.3 to a million. A tank with `Q = 100` and 1 nF comes out as `sqrt(kT/C)`, 2.036 uV, for any sweep. In ngspice it is 3.99 uV with 10 points a decade and 0.59 uV with 1000 [B].
- **A resistor with an equation makes noise like every other resistor.** `r1 a b r={...v(a)...}` becomes a source of current here as in ngspice (9.1). ngspice gives it noise only if its line says `noisy=1` or the variable `enable_noisy_r` is set, and then the thermal noise of one copy at the temperature of the circuit: `m`, the temperature on the line and the model, with its flicker noise and its `noise=0`, do not count [B]. In Sumac it always has `4kT/R`, with `R` the value of the equation at the operating point, for `m` copies at their own temperature, and the flicker noise `kf*|I|^af/(W*L*f)` of its model with the sizes on its line. `noise=0` switches both off. Where the equation comes out at 0 or below there is no thermal noise, and a message at the run names the resistor. The precision resistors of SKY130 and GF180MCU are made like this. Their thermal noise agrees with that of ngspice with the variable set. The foundry's own numbers for GF180MCU have the noise, too: 36 curves of 9 poly resistors follow from the published cards within 2.1e-5 from 100 Hz on, where ngspice as it comes shows between 1e-6 and 0.64 of the power, and those of `nfet_03v3_dss`, which has such resistors without a model, within 1.9e-5 instead of 3.7e-4.
- **`noise=0` on a resistor or in its card** switches off thermal and flicker noise, `noise=1` changes nothing. ngspice reads the word as the same switch; the line goes before the card [B].
- **The built-in potential of diodes and bipolar transistors stays at 0.01 V or above**, as BSIM3 and BSIM4 have it for theirs, with a message. A potential of 0.35 V, like that of the substrate junction of GF180MCU's npn transistors, passes through zero at 136 Celsius. In ngspice charge and capacitance of the junction are NaN from there on [B].
- **A diode without area and perimeter, and without series resistance, is an open circuit.** ngspice leaves `gmin` across it, 16 pA at 16 V (9.5).
- **Every curve of a nested DC sweep starts afresh, for every kind of switch.** In ngspice some kinds go on from the last point of the curve before (9.8).
- **Limits of the BSIM4 parameters hold for every size and every analysis**, and each gives a message (1.2).

## 11. Conformance decks

Results of ngspice 46_1, macOS arm64, Sparse 1.3, `ngspice -n -b`. "Points" is the number of accepted points including `t=0`, and equals the number of stored rows except in T7. "Iterations" is the total including the operating point. Version 47 should give the same: all PULSE sources have seven values, none of T1 to T9 contains a device whose convergence test can fail (0.4), and the replica, which uses the last-step rule of version 47 (0.4), matches every row [R]. Times agree with the replica to 2e-13 relative, except T2-be and T2-tr, where rounding differences grow to 4e-9.

```text
T1   v1 a 0 sin(0 1 10meg)
     r1 a b 1k
     c1 b 0 1p
     .tran 1n 1u

T2   v1 a 0 pulse(-5 5 10n 2n 3n 40n 100n)
     r1 a b 50
     d1 b c dx
     c1 c 0 100p
     r2 c 0 1k
     .model dx d(is=1e-14 rs=2 cjo=2p tt=5n vj=0.8 m=0.4 bv=20 ibv=1e-4)
     .tran 1n 400n

T3   v1 a 0 pulse(0 1 5n 1n 1n 20n 60n)
     r1 a b 10
     l1 b 0 100n
     l2 c 0 400n
     k1 l1 l2 0.9
     r2 c 0 200
     c2 c 0 5p
     .tran 0.5n 200n

T5b  i1 0 a pulse(0 1m 0.3u 1u 1u 1u 4u)
     r1 a 0 1k
     c1 a 0 10p
     .tran 0.1u 20u 0 1u

T6   v1 a 0 pwl(0 0 1u 1 1.5u 1 2u 0 3u 0) r=1u td=0.2u
     r1 a b 1k
     c1 b 0 50p
     .tran 0.1u 12u

T7   r1 a 0 1k
     c1 a 0 1n ic=1
     l1 a b 10u ic=1m
     r2 b 0 5
     c2 b 0 2n
     .tran 10n 5u uic

T8   v1 a 0 dc 0
     r1 a b 100
     d1 b 0 dx            (model of T2)
     .dc v1 -25 2 0.25

T9   v1 a 0 dc 2
     r1 a b 1k
     c1 b 0 1n
     l1 b c 1u
     r2 c 0 1k
     .ic v(b)=0.25
     .tran 10n 3u
```

| Deck | Options | Points | Rejected | Iterations | Value at the last point |
|---|---|---|---|---|---|
| T1 | | 1008 | 0 | 2017 | v(b) = -6.2603165433767e-02 |
| T2 | | 478 | 15 | 1125 | v(c) = 2.3532984306419 |
| T2-g | `method=gear` | 501 | 27 | 1218 | v(c) = 2.3530049608304 |
| T2-g6 | `method=gear maxord=6` | 501 | 27 | 1218 | same as T2-g |
| T2-be | `maxord=1` | 787 | 223 | 2154 | v(c) = 2.3557100 |
| T2-tr | `trtol=1 reltol=1e-4` | 761 | 122 | 2049 | v(c) = 2.3552663 |
| T3 | | 461 | 4 | 931 | v(b) = 0.24168926423669, v(c) = 0.44871681795521 |
| T5b | | 181 | 28 | 419 | v(a) = -3.745e-09 |
| T6 | | 233 | 19 | 505 | v(b) = 0.49994601015010 |
| T7 | | 511 stored, 512 accepted | 0 | 1022 | v(a) = 2.4013821776493e-02 |
| T8 | | 109 | - | 240 | v(b) = 0.74565331720657 at 2 V, -20.254618387929 at -25 V |
| T9 | | 308 | 0 | 617 | v(b) = 0.99815245536528 |

First accepted times: T1, see 6.5; T2: 0, 1e-11, 2e-11, 4e-11, 8e-11 (first step `min(4n, 1n)/10/10`); T3: 5e-12, 1e-11, 2e-11, 4e-11; T7 with `uic`: the first stored point is 1e-10.

Operating point deck for 3.11:

```text
     v1 a 0 dc 5
     r1 a b 1k
     d1 b c dx
     d2 c d dx
     d3 d 0 dx
     c1 c 0 1n
     r2 d e 100k
     i1 0 e dc 10u
     d4 e 0 dx
     c2 e 0 1p
     .model dx d(is=1e-15 n=1 cjo=1p)
     .op
```

v(b) = 2.22325488886795, v(c) = 1.48216551348980, v(d) = 0.741076138111642. Options that force one method: `noopiter` (dynamic gmin); `noopiter gminsteps=10`; `noopiter gminsteps=0` (Gillespie); `noopiter gminsteps=0 srcsteps=10`; `noopiter gminsteps=0 srcsteps=0` (optran).

SKY130 deck T10, the ring oscillator of 6.9 and the only deck here with MOSFETs. `P` is the root of the PDK copy:

```text
     .param mc_mm_switch=0 mc_pr_switch=0
     .include P/models/parameters/lod.spice
     .option scale=1.0u
     .include P/cells/nfet_01v8/sky130_fd_pr__nfet_01v8__tt.corner.spice
     .include P/cells/nfet_01v8/sky130_fd_pr__nfet_01v8__mismatch.corner.spice
     .include P/cells/pfet_01v8/sky130_fd_pr__pfet_01v8__tt.corner.spice
     .include P/cells/pfet_01v8/sky130_fd_pr__pfet_01v8__mismatch.corner.spice
     .subckt inv a y vdd vss
     xn y a vss vss sky130_fd_pr__nfet_01v8 w=1 l=0.15 ad=0.29 as=0.29 pd=2.58 ps=2.58
     xp y a vdd vdd sky130_fd_pr__pfet_01v8 w=2 l=0.15 ad=0.58 as=0.58 pd=4.58 ps=4.58
     .ends
     vdd vdd 0 1.8
     x1 n1 n2 vdd 0 inv
     x2 n2 n3 vdd 0 inv
     x3 n3 n4 vdd 0 inv
     x4 n4 n5 vdd 0 inv
     x5 n5 n1 vdd 0 inv
     .ic v(n1)=0
     .tran 1p 5n
```

- Transient: period and counts in 6.9. The replica has no MOSFET model, so these are [B] only.
- Operating point without the `.ic` line and with 1 fF added at n3: all five nodes at 0.86983 V, supply current 127.2 uA. Iterations: plain 6, `noopiter` 30, `noopiter gminsteps=0` 62, `noopiter gminsteps=0 srcsteps=0` 226 [B].

How to compare Sumac with ngspice on real circuits:

1. Reference run with `reltol=1e-6 abstol=1e-15 vntol=1e-9 chgtol=1e-18 trtol=1` and a small `tmax`; both engines must converge to the same waveform.
2. Compare on the union of both time grids with linear interpolation, and exclude a window of one step around source corners.
3. Judge delays, settled values, ripple, charge per cycle and duty cycle instead of point-by-point differences in fast edges.
4. Avoid in reference decks: PULSE with fewer than seven values, `EXP` with TD1 = 0, SFFM/AM delays, `.options gshunt`, diodes `level=3` with both `w`, `l` and `m`, BJTs with `area` not 1 in saturation, AC with S or W switches, `.ic` on source nodes, a switch control voltage exactly at VT with VH = 0, `off` devices, several transient analyses in one job, `optran` with a ramp, `pow`, `pwr` or `^` with a negative base (this includes the SKY130 resistors `res_high_po_0p35` to `_2p85`, 0.4), `ddt()`, behavioral C or Q with `tc1` or `tc2`.
5. Fix the start file: run with `-n`, or with one known `.spiceinit`, and set `ng_nomodcheck`. The open_pdks file changes the solver, the power rules, the DC sweep method and the BSIM4 parameter check (1.5). Do not use `hs` or `hsa` for DC sweeps of circuits with hysteresis or latches.

## 12. Not verified

- Results tagged [B] come from 46_1 unless they name version 47. The device convergence tests, which count only from version 47 on, were therefore never exercised. Their effect on `off` devices (2.4) and on the iteration and step counts of the SKY130 circuits (6.9, 11) is UNVERIFIED.
- Behavioral R, C, L, Q and B source functions were run at a few points only (7.9, 9.1 to 9.3).
- Switch W: only the default hysteresis and one ramp were run.
- BSIM4v5 behavior (limiting, bypass, charge states) was read from the source. The ring oscillator of 6.9 was run, but it tests only the step control and the total result. No single limiting or charge rule of 4.5 to 4.8 was isolated in a run. BSIM4v6, used by the SKY130 `pfet_20v0`, was compared only in its limiter calls.
- `new_gmin` (3.4), the Kull model, excess phase, the RSW diode branch, diode soft recovery and self-heating: source reading only.
- AC results of the element equations were not compared numerically, only the frequency grids and the switch state.
- Shared library build (`libngspice`): the step rejection path with `sharedsync` and external sources was not analyzed. It matters if the harness drives ngspice through the library.
- XSPICE event-driven simulation: event queue, temporary breakpoints, hybrid models. Only the parts that act on every transient are described.
- Transmission lines, JFET, MESFET, MOS1-9, BSIM3, HiSIM, VBIC, noise, pole-zero, distortion and sensitivity analyses.
- Windows builds define `PREDICTOR` in their fixed configuration header (`visualc/src/include/ngspice/config.h:494`). They could give other step sequences. Not tested.
- RF port sources in normal analyses (7.9).
- KLU numerics beyond the wrapper file.
