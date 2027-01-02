# Sumac manual

What Sumac reads, runs and writes, what it refuses, and what it still gets wrong. The [README](../README.md) says what
it is and why it exists; [architecture.md](architecture.md) says how it works inside.

If you read one section, read [Known limits and defects](#known-limits-and-defects). The rule of this engine is "Right,
or an honest stop. Never a wrong waveform with exit code 0." The present record is: of 1,798 cases built to break it,
54 come back wrong with exit code 0. Of these 38 belong to `method=gear` and `trbdf2`, which you have to ask for. That
section says what they are and what the others are, how far off, and what you can do about it.

Paste the command blocks in order into one shell, at the root of a clone. That is how we tested them, in zsh on macOS
and in bash on Debian. They need Rust, a C compiler and Python 3. Where one needs more, the line above it says so.

- Start: [Build](#build), [The first five minutes](#the-first-five-minutes)
- Use: [Command line](#command-line), [Netlist dialect](#netlist-dialect), [Measurements, tables and
  spectra](#measurements-tables-and-spectra), [Transfer functions, sensitivities, poles and
  zeros](#transfer-functions-sensitivities-poles-and-zeros), [Devices](#devices), [Many values in one
  netlist](#many-values-in-one-netlist), [Commands in the netlist](#commands-in-the-netlist), [Three open
  kits](#three-open-kits): [SkyWater 130](#skywater-130), [GF180MCU](#gf180mcu), [SG13G2](#sg13g2),
  [Time steps and tolerances](#time-steps-and-tolerances), [Known limits and defects](#known-limits-and-defects)
- Program: [C interface](#c-interface), [Python](#python), [Swift and Apple packaging](#swift-and-apple-packaging),
  [Verilog and Python models](#verilog-and-python-models), [Coming from ngspice](#coming-from-ngspice)
- Check: [The check](#the-check), [Circuit families](#circuit-families), [Measuring](#measuring),
  [Processors](#processors), [Linux](#linux)
- [Reporting a finding](#reporting-a-finding), [License](#license)

## Build

Sumac builds on macOS (Apple silicon) and on Linux (arm64, and x86-64 with FMA and AVX2; see
[Processors](#processors) and [Linux](#linux)). It needs Rust 1.89 or later and a C compiler, which Rust
links with. It uses no crates from outside, so nothing is downloaded.

```sh
T="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --release
F="$T/release/sumac"
W="$T/try"
mkdir -p "$W"
"$F" --version
```

`F` is the program and `W` a folder for what we are about to try. The rest of this manual uses both.

## The first five minutes

**With one command:** `python3 tools/first-run` does what this section and the last one say, checks the numbers,
downloads the models of the SkyWater 130 kit and times five of the circuits of our benchmark, in a few minutes. With
`--all` it also builds ngspice 47 to race against and runs [the check](#the-check), which makes it 35 to 45 minutes on a
fast machine. On GitHub's, with three or four threads, 0.1.0 took 51 to 94, and the tests have grown since. It installs nothing, names what is missing, keeps to
`target` (but for ngspice, where the path has a blank in it), and ends with a report in `target/first-run`, whose first
lines say what was not tested here. The rest of this section goes by hand.

Five netlists in [`examples/`](../examples) need no foundry kit. Each begins with a comment that says what to look for
and which number comes out. `examples/look.py` shows a raw file without a viewer: as a table, as a picture in letters,
or as the value of one signal at one place.

```sh
"$F" run examples/rc.cir --raw "$W/first.raw"
python3 examples/look.py "$W/first.raw"
python3 examples/look.py "$W/first.raw" out
python3 examples/look.py "$W/first.raw" out 159.155k
```

The last line looks at the corner frequency, where a low-pass owes you 0.7071 and 45 degrees:

```text
AC Analysis: out is 0.707107, -45.000 degrees at frequency 159155
```

The others:

```sh
for name in bandgap ring buck; do
    "$F" run "examples/$name.cir" --raw "$W/$name.raw"
    python3 examples/look.py "$W/$name.raw"
done
```

| Netlist | Circuit | The number to look for |
|---|---|---|
| [rc.cir](../examples/rc.cir) | RC low-pass: transient, AC, noise | v(out) ends at 0.99326 V, and the noise is sqrt(kT/C) = 2.036 uV rms |
| [bandgap.cir](../examples/bandgap.cir) | a bandgap reference, -40 to 125 C | v(ref) stays between 1.2220 V and 1.2239 V |
| [ring.cir](../examples/ring.cir) | a CMOS ring oscillator on a small BSIM4 card | the period is 399.4 ps |
| [buck.cir](../examples/buck.cir) | a buck converter, 5 V to 1.8 V, that measures its own efficiency | 96.75 % |
| [sweep.cir](../examples/sweep.cir) | the low-pass again, for three resistors at two temperatures | the corner of the fourth run is 144.686 kHz; the command prints it |

The buck converter warns that `v(sw)` jumps. So it does: its switches are ideal. Warnings go to standard error, do not
change the exit code, and are worth reading.

Seven more are made of a foundry's transistors, in [`examples/sky130/`](../examples/sky130),
[`examples/gf180/`](../examples/gf180) and [`examples/ihp/`](../examples/ihp). Each needs its kit, which one command
fetches: [three open kits](#three-open-kits).

## Command line

`sumac run <deck>` does what the netlist asks for: the commands of its [`.control` block](#commands-in-the-netlist),
every analysis in it, and all of this again for each value of a [sweep](#many-values-in-one-netlist). `sumac --version` and `sumac --help` do what they say. There are no other
subcommands. The command prints the operating point, the results that the netlist asks for, and one line for every other
analysis. The waveforms go to the raw file, and only if you ask for it with `--raw`.

| Exit code | Meaning |
|---|---|
| 0 | every analysis has a result, in every step of a sweep |
| 1 | an error in the netlist, in a file, in an analysis or in a command; the message on standard error says where, and in which step. Also `quit N` in a `.control` block, if N is not 0 |
| 2 | wrong usage |
| 3 | a bug in the simulator; please [send it](#reporting-a-finding) |
| 130 | stopped with Ctrl-C; the raw file holds what was computed until then |

Messages, warnings and notes go to standard error. A warning says that the results may not be what you want. A note says
what is good to know and no reason to worry, such as [what decided](#what-direct-current-leaves-open) about a node that
no direct current reaches, or that [an oscillator is at rest](#a-state-that-does-not-last). There is one of a kind at
most in a run, but each analysis speaks for itself about a state that does not last, and so does each step of a sweep.

```sh
cat > "$W/rc.cir" <<'END'
rc low pass
.param rload=1k
v1 in 0 dc 1 ac 1 pulse(0 1 0 1n 1n 1 2)
r1 in out {rload} tc1=1e-3
c1 out 0 1n
.op
.ac dec 5 1k 1meg
.tran 10n 5u
.end
END
"$F" --help
"$F" run "$W/rc.cir"
```

Numbers may carry SPICE suffixes (`10u`, `2meg`).

| Option | What it does |
|---|---|
| `--raw FILE` | writes the results as a binary raw file, which ngspice reads with `load` |
| `--points-only` | leaves out the rows of a transient analysis at which the circuit was not solved; see [Rows of a transient analysis](#rows-of-a-transient-analysis) |
| `--stats FILE` | writes sizes, times and work done, as JSON, and [what kept the steps short](#what-keeps-the-steps-short) |
| `--numeric strict` or `certified` | selects cross-platform bit-identical arithmetic (`strict`, default) or `certified` (today the same as `strict`, with a warning); see [modes.md](modes.md) |
| `--preset golden`, `accurate` or `fast` | selects third-order drawn steps and charge rows (`golden`, default; `accurate` today runs `golden`, with a warning) or plain second-order trapezoidal steps on smooth stretches with drawn bursts and charge rows after corners, jumps, switches and coil reflections (`fast`, a preview); see [modes.md](modes.md) |
| `--reltol X` | overrides the netlist's relative tolerance (default 1e-3) |
| `--temp C` | overrides the circuit temperature |
| `--param NAME=VALUE` | overrides a top-level `.param`; may be repeated |
| `--alter NAME=VALUE` | overrides a value of the netlist: of a device (`r1=2k`), a parameter of one (`'m1[w]=3u'`) or of a model (`'rm(tc1)=1m'`); may be repeated |
| `--bin-width per-finger` or `total` | says which width picks a transistor's model bin (default per-finger, as foundry kits expect) |
| `--threads N` | sets the threads: the steps of a sweep run side by side on them, a single run uses them for its devices. The result has the same bits for any number |
| `--json` | prints the results as one JSON object, for a program to read |
| `--quiet` | prints no results and no notes; warnings and errors still appear |
| `--write-outside` | lets the netlist write files outside the current folder |
| `--include DIR` or `-I DIR` | looks for `.include` and `.lib` files in `DIR` as well; may be repeated |
| `--cycle-summary FILE` | streams per-cycle summaries of one `.tran` analysis to `FILE` as CSV without keeping the waveform; combine with `--cycle-period T`, `--cycle-source NAME` or `--cycle-trigger SIG --cycle-level X` (and optional `--cycle-edge rise\|fall\|cross`, `--cycle-origin T`, `--cycle-holdoff T`, `--cycle-periods N`, `--cycle-signal SIG`) |

One example of each:

```sh
"$F" run "$W/rc.cir" --raw "$W/rc.raw"
"$F" run "$W/rc.cir" --raw "$W/rc.raw" --points-only
"$F" run "$W/rc.cir" --stats "$W/rc.json" && cat "$W/rc.json"
"$F" run "$W/rc.cir" --reltol 1e-5
"$F" run "$W/rc.cir" --temp 85
"$F" run "$W/rc.cir" --param rload=2k
"$F" run "$W/rc.cir" --alter 'r1[tc1]=0' --alter c1=2n
"$F" run "$W/rc.cir" --bin-width total
"$F" run "$W/rc.cir" --threads 1
"$F" run "$W/rc.cir" --json
"$F" run "$W/rc.cir" --quiet
"$F" run "$W/rc.cir" -I "$W" --quiet
```

`--raw`, `--stats` and `--cycle-summary` refuse to overwrite the deck or a file it includes; so do the C and Python ways
of writing a raw file. A run that is refused leaves no file and does not touch an older one. One that ran but computed
nothing says so and leaves no raw or cycle file, not even an older one, whose results would look like its own.

`--preset fast` is a preview: you have to ask for it, and its results may change from version to version.
Do not use it to measure the frequency of an oscillator, class E stages, source currents at one instant, RMS
currents or switching energies, nor the input current and efficiency of flybacks, resonant converters and bucks with an
undamped input filter: of 15 such bucks 8 were more than 1 % off in efficiency at 1e-3, the worst by 23 %, with the output voltage
right. Of 50 resonant converters 17 were, the worst by 7 %. Rectifiers behind line inductors and resonant converters
gain nothing from it. As a rule they take the same work; of 877 rectifiers 26 took more than 1.5 times as much at 1e-3,
the worst 35 times.
[modes.md](modes.md#when-not-to-use---presetfast) gives the measured limits.

**With the SkyWater 130 kit.** The kit is not in this repository. We use the open_pdks build `sky130A`, release
[ff08c23d](https://github.com/fossi-foundation/ciel-releases/releases/tag/sky130-ff08c23db8359afce3f134c454e7930586d0641c)
of [ciel](https://github.com/fossi-foundation/ciel). `SKY130` below is the folder in it that holds `sky130.lib.spice`.
File names in a netlist may contain `$NAME` and `${NAME}` from the environment. This block needs the kit.
`python3 tools/first-run --kit sky130` fetches it. If that or a plain `tools/first-run` has downloaded it, say
`export SUMAC_REFEREE_ROOT="$PWD/target/first-run/root"` first:

```sh
export SKY130="${SUMAC_REFEREE_ROOT:-$PWD/..}/deps/open_pdks-sky130A/sky130A/libs.tech/ngspice"
cat > "$W/inv.cir" <<'END'
sky130 inverter
.lib "${SKY130}/sky130.lib.spice" tt
vdd vdd 0 1.8
vin in 0 pulse(0 1.8 1n 100p 100p 4n 10n)
xp out in vdd vdd sky130_fd_pr__pfet_01v8 w=2 l=0.15
xn out in 0 0 sky130_fd_pr__nfet_01v8 w=1 l=0.15
cl out 0 10f
.tran 10p 10n
.end
END
"$F" run "$W/inv.cir" --raw "$W/inv.raw"
```

The widths and lengths are in micrometers, because the kit sets `.option scale=1.0u`. More about this kit is
[below](#skywater-130), and so are [GF180MCU](#gf180mcu), the open 180 nm kit of GlobalFoundries, and the working
devices of IHP's [SG13G2](#sg13g2).

## Netlist dialect

A deck means what it means to ngspice in its `hsa` mode, the mode that the SkyWater kit ships. The exceptions are listed
at the top of [`crates/sumac-netlist/src/lib.rs`](../crates/sumac-netlist/src/lib.rs); most of them give a warning or
an error where they matter. The first line is the title: a card on it is not read, and a warning says so. As in ngspice,
a first line that starts with `.inc`, or with `.lib` and names a file and a section, is read all the same. Names ignore
case. Comments are lines that begin with `*`, and what follows `$`, `;` or `//` behind a card. The two tables below were
made by running a deck for each entry.

| Card | What happens |
|---|---|
| `.op`, `.ac`, `.noise` | run |
| `.dc` | runs, with loops within loops, over sources and `temp`. Also LTspice's `.dc dec v1 start stop n`, `.dc oct ...` and `.dc v1 list x1 x2 ...`, which ngspice refuses |
| `.tran` | runs, with start, longest step and `uic`. Also LTspice's `.tran TSTOP` and `.tran 0 TSTOP`, which ngspice refuses. Its words `startup`, `steady`, `nodiscard` and `step` are refused |
| `.step` | runs the netlist once for each value: [Many values in one netlist](#many-values-in-one-netlist). ngspice has no such card |
| `.param`, `.func`, `.subckt`/`.ends`, `.model`, `.global`, `.if`/`.elseif`/`.else`/`.endif` | supported. An `.ends` with another name than its `.subckt` ends it all the same, with a warning. If it is the name of a subcircuit further out, an `.ends` is missing, and that is an error |
| `.include`, `.lib file section` | supported, relative to the including file and then in the folders of `-I`; `~` and `$NAME` are expanded, and a variable that is not set is an error |
| `.ic`, `.nodeset`, `ic=` on C and L | supported. `.ic` holds nodes in the operating point that starts a `.tran`, or sets them with `uic`. `.op`, `.dc` and `.ac` do not look at `.ic`. `ic=` counts only with `uic`; without it, it is ignored in silence. All of this is as in ngspice |
| `ic=` on M, D, Q | on M it is read: the voltages where the search for an operating point begins, and no more. On D and Q it is refused; use `.ic` |
| `.temp` | one value is the temperature. Several are a run for each of them, as in LTspice; ngspice takes none of them and stays at 27 C. Of two cards the last counts, with a warning. Inside a subcircuit the card is refused: ngspice applies it to the whole circuit |
| `.options` | `temp tnom reltol vntol abstol chgtol gmin trtol itl1 itl2 itl4 threads seed scale wnflag`, `method` (`trap`, `gear`, `trbdf2`), `numeric` (`strict`, `certified`), `preset` (`golden`, `accurate`, `fast`, which is a preview; see [modes.md](modes.md)), `maxord` (order 2 only), `rshunt`, `cshunt`, `stability` ([0, 1 or 2](#a-state-that-does-not-last)). Given twice, the value that ngspice counts is used and a warning names both places: the first card for `scale`, `seed`, `cshunt` and `wnflag`, the last for the others (details in [ngspice-numerics.md](spec/ngspice-numerics.md), section 1.5). `rseries` is refused. `defl`, `defw`, `defad`, `defas` and `defm` are for MOSFETs of levels 1 to 3 that do not say theirs, and `scale` does not count for them. Any other option: **ignored with a warning** |
| `.save`, `.probe` | choose what is recorded; without them it is every node voltage and the current of every V, L, E and H. A name that does not exist is skipped with a warning. `@dev[quantity]` records a value inside a device; a quantity the device does not have is refused |
| `.meas`, `.measure`, `.print`, `.four`, `.fourier` | [measurements, tables and spectra](#measurements-tables-and-spectra) of signals and expressions, which are recorded for them as well |
| `.plot` | records its signals. Nothing is drawn, and a warning says so |
| `.control` ... `.endc` | carried out: [Commands in the netlist](#commands-in-the-netlist) |
| `.csparam` | hands a number of the netlist to the `.control` block |
| `.tf`, `.sens`, `.pz` | run: [Transfer functions, sensitivities, poles and zeros](#transfer-functions-sensitivities-poles-and-zeros). A `.sens` card with `objfunc=`, `acobjfunc=`, `objvars=` or `param=` is written for Xyce, where it means something else: **ignored with a warning** |
| `.disto`, `.sp`, `.pss`, `.hb`, `.width`, `.osdi` | **ignored with a warning** |
| `.alter`, `.data`, `.connect`, `.hdl`, unknown cards | refused |

**Random numbers.** `agauss`, `gauss`, `aunif`, `unif` and `limit`, and the sources [`trnoise` and
`trrandom`](#noise-over-time), draw from `.options seed=` (1 unless you say otherwise). The same seed draws the same
numbers on every machine, and adding a device does not change those of the others. A `.param` is drawn once and keeps
its value. One run is one sample, so a Monte Carlo series is a [sweep over the seed](#many-values-in-one-netlist). The
numbers are not those of ngspice, their distribution is. In the SkyWater kit the sections `tt_mm` and its kin give every
transistor its mismatch. The section `mc` has no card for some sizes, and there Sumac stops with a message, as ngspice
does.

**Expressions** have the operators of ngspice, and those of PSpice beside them: `&`, `|` and `~` are `&&`, `||` and `!`.
`temp` (or `temper`) is the temperature of the circuit in degrees Celsius, `vt` is `k T / q` in volts and `gmin` the
option of that name. A parameter of yours with one of these names comes first. `^` is the power.

If you build an application on Sumac, show its warnings to your users: several of these rows change what they think was
run.

## Measurements, tables and spectra

Ask the netlist for the number you are after, and the command prints it. A filter that rings:

```sh
cat > "$W/step.cir" <<'END'
step response of a filter
.param vdd=1
v1 in 0 pulse(0 {vdd} 10u 1n) ac 1
r1 in a 1k
l1 a out 10m
c1 out 0 1n
.tran 0.1u 200u
.ac dec 100 1k 1meg
.meas tran trise trig v(out) val='0.1*vdd' rise=1 targ v(out) val='0.9*vdd' rise=1
.meas tran peak max v(out)
.meas tran overshoot param='100*(peak/vdd-1)'
.meas tran settled when v(out)='1.02*vdd' fall=last
.meas ac bandwidth when vdb(out)=-3 fall=1
.end
END
"$F" run "$W/step.cir"
```

```text
measurements, transient analysis
  trise     =  3.668483e-06   trig 1.146132e-05   targ 1.512980e-05
  peak      =  1.604636e+00   at 2.002394e-05
  overshoot =  6.046360e+01
  settled   =  8.317113e-05
measurements, AC analysis
  bandwidth =  7.679491e+04
```

On paper the overshoot is 60.468 % and the bandwidth 76,785 Hz.

| Card | What it gives |
|---|---|
| `.meas tran NAME trig v(a) val=0.5 rise=1 targ v(b) val=0.5 fall=1` | the time from one event to another; `cross=`, `rise=` and `fall=` count from 1 or are `last`, `td=` says from when |
| `.meas tran NAME when v(a)=0.5 fall=last` | when it happens |
| `.meas tran NAME find v(b) at=1u`, `... find v(b) when v(a)=0.5` | the value of a signal at that moment; `deriv` in place of `find` gives its slope |
| `.meas tran NAME avg v(a) from=1u to=2u` | the average over a window; also `rms`, `integ`, `min`, `max`, `pp`, and `min_at`, `max_at` for the place |
| `.meas tran NAME param='expression'` | a number made of parameters and other results |
| `.meas ac`, `.meas dc`, `.meas noise` | the same along frequency or along the swept source. Write `vm(out)`, `vdb(out)` or `vp(out)` (in radians) for a signal of an AC analysis |
| `.print tran v(a) 'v(a)*i(v1)'` | a table of signals and expressions |
| `.four 1k v(a)` | harmonics and distortion over the last period |

What a measurement does not find has no value. It is printed as `failed` with the reason, and the exit code stays 0; in
the JSON of `--json` it is `null`. Signals are straight lines between the computed points, and everything is exact on
those lines. If a number has to be better than they are, shorten the longest step or take more points per decade.

[measure.md](measure.md) has the rest: every form, the expressions, what is different from ngspice and LTspice, and how
to get at the numbers from C and Python. `integ i(vdd)` gives the charge that a supply delivers, as well as [the
rows](#rows-of-a-transient-analysis) hold it; [a meter](#measure-charge-in-the-netlist) is better still.

### Per-cycle summaries

For a long switching or oscillating run whose waveform you do not need to keep, `--cycle-summary FILE` streams one row
per cycle and per requested signal to a CSV file in constant memory:

```sh
"$F" run examples/buck.cir --cycle-summary "$W/buck.csv" --cycle-source vg --cycle-signal 'v(out)' --cycle-signal 'i(l1)'
```

The file has sixteen columns and closes with one `#` status line:

```text
cycle,t_start,t_end,points,complete,signal,integ,avg,rms,min,min_at,max,max_at,pp,first,last
0,0,0.0000005,39,1,v(out),0.0000000091557...,0.018311...,0.021987...,0.0000000096774...,0,0.039470...,0.0000005,0.039470...,0.0000000096774...,0.039470...
...
# end of run: complete
```

`integ`, `avg` and `rms` integrate the straight lines through all rows (`POINT`, `AFTER`, `WITHIN`), whereas `min`,
`min_at`, `max`, `max_at`, `pp`, `first` and `last` read the solved rows (`POINT`, `AFTER`) alone, matching `.meas` over
`[t_start, t_end]`. `complete` is `1` for a full cycle and `0` for an open cycle cut short by the end of the run, the end
of the last pulse of a `PULSE` with a count, a row limit or a step failure (cancelling with Ctrl-C stops without writing
an open cycle). Because an ordinary run often ends inside
a cycle (`complete=0`), check the closing line as well as the exit code: a failed or interrupted run ends with
`# end of run: INCOMPLETE, stopped at t = ...`, and a file without an `# end of run:` line comes from a process that was
killed or ran out of disk. Ordinary CSV readers treat that closing `#` line as a data row unless told to skip `#`
comments (such as `comment='#'`), so check it and drop it before reading the rows:

```python
lines = Path("buck.csv").read_text().splitlines()
assert lines.pop() == "# end of run: complete"  # then csv.DictReader(lines)
```

Know the limits:

- Give one of `--cycle-period T` (at most `1e9` cycles over the run), `--cycle-source NAME` (an independent `PULSE`,
  undamped `SIN` or repeating `PWL` source; `--cycle-origin` defaults to its delay, or `delay + repeat_from` for `PWL`,
  and a `PULSE` with a finite pulse count starts no cycle after its last pulse), or `--cycle-trigger SIG --cycle-level X`
  (with optional `--cycle-edge rise|fall|cross`, default `rise`; `--cycle-origin T`; `--cycle-holdoff T`;
  `--cycle-periods N`, default `1`).
- `--cycle-trigger` and `--cycle-signal` name recorded signals (`v(out)`, `i(v1)`, `@m1[id]`), not expressions; add
  `.save` if the trigger is not recorded by default. When `--cycle-signal` is omitted, every recorded signal except
  `time` is summarised.
- A crossing counts only after the trigger signal has moved away from `--cycle-level` by more than `vntol` (for a
  voltage) or `abstol` (for a current; other units have no floor). Signals that swing less than that around the level
  give no cycles, and a decaying wave ends in a trailing partial cycle once its swing falls below it; a warning at the
  end of the run names how many crossings were left out and which option (`vntol` or `abstol`) to lower if smaller
  swings matter. If a circuit rests with noise larger than the floor before its wave starts, give `--cycle-origin` after
  the quiet part or pick a level away from rest. Because streaming sees only `|level|` and the rows from `--cycle-origin`
  up to the current step (not a larger peak later in the run or before `--cycle-origin`), a wave that grazes
  `--cycle-level` within floating-point rounding or chatters around a noisy level can touch a row later or earlier than
  whole-run `.meas`. If no cycle is recorded, a warning names the trigger and the searched
  time window.
- `.step`, a `.temp` list, a `.control` block, any second analysis and an unknown or unrecorded trigger or signal name
  are refused before the first step without touching an older CSV file. Because no waveform is kept in memory, `.meas`,
  `.print` and `.four` cards are not worked out, and a warning names every skipped card. A host that steps by hand
  (`Simulation` / `sumac_sim`) gets no cycle summaries.

## Transfer functions, sensitivities, poles and zeros

Three analyses that look at the circuit around its operating point. Each is a card and, without the dot, a
[command](#commands-in-the-netlist). The names of the results are those of ngspice.

| Card | What comes out |
|---|---|
| `.tf v(out) v1`, `.tf v(a,b) v1`, `.tf i(vm) i1` | `transfer_function`, how the output follows the DC value of the source; `v1#input_impedance`; `output_impedance_at_v(out)`, or `vm#output_impedance` for a current |
| `.sens v(out)` | how the output follows the value of each resistor and each independent source: `r1` for each ohm, `v1` for each volt |
| `.sens v(out) ac dec 10 1 1meg` | the same over frequency, as complex numbers, for R, C, L and the `ac` magnitude of the sources (`v1_acmag`) |
| `.pz in 0 out 0 vol pz` | `pole(1)`, `pole(2)` ..., `zero(1)` ... in rad/s, of the way from the voltage between the first two nodes to the voltage between the other two. With `cur` a current into the first node is the input, `pol` and `zer` ask for one of the two only |

**`.tf`** gives the slope that a DC sweep has at this point; `ac=` of a resistor does not count. A resistance is `inf`
where no direct current flows, as into an ideal gate; JSON has no word for that, and `--json` writes `null`. An output
on a level that no direct current sets, behind a capacitor, has no transfer function, and an error says so.

**`.sens`** gives exact derivatives, from one more solution of the equations; no value is moved by a small amount. Three
numbers belong to a resistor: `r1` in volts for each ohm, `r1_scale`, which is that times the value, and `r1_m`, by the
number of copies `m=`. `r1_scale` divided by 100 is what one percent more does. With `ac=` on a resistor its value does
nothing over frequency, and `r1_ac` stands for that number. Two limits:

- There are no sensitivities for the parameters of transistors, diodes and their models, nor for controlled sources and
  couplings. A note tells how many are left out.
- The form with `ac` works in circuits of R, C, L, K, linear controlled sources and independent sources only. With a
  transistor each resistor would move the operating point as well, and that part is not built. It is refused with the
  names of the devices.

**`.pz`** lists every natural frequency of the circuit with the input in place, the slowest first and of a pair the one
with the positive imaginary part first. What the output does not see is listed too, among the poles and among the
zeros in the same place. `pole(1)` and `zero(2)` can be used in expressions. The operating point and the capacitances
of the devices are those of `.ac`. Its limits:

- 1,500 unknowns, which are nodes, those inside devices included, and the currents of sources and coils. The time grows
  with about the third power, and zeros take most of it. An RC ladder, a source and 1,450 times 1 kilohm in series and 1
  pF to ground, has 1,452 unknowns. On a busy Apple M3 Max its poles took 8 s, and poles and zeros 3.6 minutes, with the
  output in the middle of the ladder. With 400 sections it was 0.4 s and 1.8 s.
- **A pole or zero that is listed is right to 0.1 % of its size.** Nearly all are right to nine digits. Those that lie
  in one place and depend on each other, as with equal stages one behind the other and each isolated from the next, are
  only as sharp as their number allows: of a pair 1e-8 of their size may be off, of three 1e-5, of four 2e-4 and of
  five 1e-3. Those are simple stages; two like fast zeros of a full VBIC card were 5e-6 off. For each number `.pz`
  finds how far off it may be, from the determinant of the circuit's equations at that place and the distances to all
  others. If that is more than 0.1 % for any of them there is an error and no list. The error names the place, how many
  lie there and how far off they may be. As a rule six equal stages are refused, five with some gains, and so are eight
  whose time constants differ by 0.1 % from one to the next, or twenty by 5 %. The estimate has a margin and may be up
  to nine times too large where stages are nearly equal, so a list that is right to 0.01 % can be refused. In 64,000
  random chains of 4 to 24 stages with known poles or zeros none was listed that was off by more than 0.1 %. Equal
  cells side by side, as in an array or a mesh, hide nothing and are listed.
- Every number is confirmed in the equations of the circuit, and the whole list against their determinant. If poles
  or zeros cannot be confirmed there is an error and no list as well. That happens for the zeros behind some thirty
  sections of a network of resistors and capacitors, and with values that no real circuit has beside each other. If
  it is the zeros that are refused, `pol` instead of `pz` still lists the poles.
- What the equations cannot show is a value that was lost before they were made, and this is not in the 0.1 %. Where
  two devices between the same nodes cancel to the tenth digit, a pole or zero that hangs on what is left has six digits
  or less. Where the conductances at one node lie more than 1e12 apart, as those of 1 ohm and 10 teraohms, the slow pole
  that hangs on the smallest may be off by more than 0.1 %, or be listed as zero.
- What is faster than 1e20 rad/s may be missing. A VBIC transistor has charges that fall exponentially with its
  voltages, down to 1e-87 F, and frequencies as high that mean nothing.

## Devices

| Element | Notes |
|---|---|
| R, C, L, K | values, `.model` for R and C, `tc1`, `tc2`, `ic`, and on C `scale=`; on R also `tc=a b` and `noise=0`, on the line or in the model, `t_abs=` in the model, the temperature of all resistors that have it in degrees Celsius (-273.15 makes one without noise; `temp=` on the line comes first), and `ac=`, another value for `.ac` and `.noise` (refused next to an expression with a voltage or a current in it). Expressions: `r={...}`, `c={...}` and, for a charge, `q={...}`. A resistor makes noise however its value is given. An inductance that depends on a voltage or a current is refused, and so is a coupling beyond 1 |
| V, I | DC, AC, `pulse`, `sin`, `exp`, `pwl`, `sffm`, `am`, [`trnoise`, `trrandom`](#noise-over-time), `external` (driven by the program). `dc` without a value is 0, with a warning. Two values of a `pwl` at one time are an edge of a thousandth of the time to the next point, with a warning. The points may come [from a file](#points-from-a-file). Refused by name: `pat`, `lfsr`, `portnum`, `z0`, `pwr` |
| E, F, G, H | linear, `poly` (several coefficients without the word are read as `poly(1)`, with a warning), `table` (also between two nodes), `value=`, and on E and G [`laplace`](#transfer-functions). On G these take `m=`; on E they do not, because any number of copies give the same voltage. Refused by name: `laplace` with lists of coefficients, the gates and any other form |
| B | behavioral `v=` and `i=`; `time` works, and so do [`ddt`, `idt` and `sdt`](#integrals-and-derivatives) anywhere. Refused: `idtmod`, `delay`, `laplace` |
| S, W | with a model of type `sw` or `csw`: a threshold and a hysteresis. With one of type `vswitch` or `iswitch`: the smooth switch of PSpice, whose resistance goes from `roff` at `voff` (`ioff`) to `ron` at `von` (`ion`) along a curve without a corner. It has no state, so `on` and `off` do nothing, with a warning. A `vswitch` with `vt` or `vh`, or an `iswitch` with `it` or `ih`, is read as `sw` or `csw`. Refused: `control=`, `.model ... switch`, and the parameters `vhon`, `vhoff`, `ihon`, `ihoff` and `td` |
| D | levels 1 and 3, including sidewall series resistance `rsw` |
| Q | Gummel-Poon (level 1) and [VBIC 1.2](#vbic) (level 4 or 9, as ngspice numbers it), with three, four or five nodes; the fifth, for VBIC only, is the rise of the temperature. Refused are VBIC 1.3 (Xyce's levels 11 and 12), MEXTRAM and HICUM |
| M | BSIM4 and BSIM3, see below, [SPICE's level 1](#mosfet-level-1), which is also what a card without a level means, [level 2](#mosfet-level-2), [level 3](#mosfet-level-3), and ngspice's power MOSFET, [`.model NAME vdmos`](#power-mosfets-vdmos), with three nodes. Every other level is refused by name, and so is the self-heating of a VDMOS |
| N | [PSP 103.8 (`psp103va`)](#psp-103-psp103va) with four nodes (`d g s b`), quasi-static (`swnqs=0`) without self-heating. Every other Verilog-A model (`pspnqs103va`, `psp103tva`, `r3_cmc`, `mosvar`, `cap_cmom*`) is refused by name |
| J, Z, T, O, P, U, Y, A | refused: JFET, MESFET, transmission lines, XSPICE code models |

**BSIM4** is level 14 or 54 with a `version` of 4.5 or 4.6 in the card (any 4.6.x stands for 4.6.5, as in ngspice). The
switches of the model, each at its default unless a value is given here:

| Switch | Accepted |
|---|---|
| `mobmod`, `rdsmod`, `rbodymod`, `wpemod`, `paramchk`, `tnoimod` | 0, 1 |
| `rgatemod` | 0, 3 |
| `diomod` | 0, 1, 2 |
| `geomod`, `rgeomod`, in the card or on the line | 0 to 10, 0 to 8 |
| `binunit` | 1, 2 |
| `capmod` 2, `permod` 1, `fnoimod` 1, `tempmod` 0, `mtrlmod` 0, `cvchargemod` 0 | that value only |
| `igcmod`, `igbmod` (gate leakage), `acnqsmod`, `trnqsmod` (non-quasi-static) | 0 only |

**BSIM3** is level 8 or 49 with `version=3.2`, `k1` and `k2` in the card, and `mobmod=1`, `capmod=3` and `noimod` 1 or
2, which are what it takes if the card does not say.

A switch with a value that is not there is refused by its name. Unknown parameters of devices and models are errors, and
so is an unknown parameter on a subcircuit call (`x1 a b sub frob=2`), which ngspice ignores without a word when the
subcircuit has parameters. What the symbols of a kit hand to every device only gives a warning, if the subcircuit has
parameters at all: the sizes `w l nf ad as pd ps nrd nrs sa sb sd`, `b=0`, and `mf` or `mult` equal to 1 or to `m`. A net that
no device is on is left out, as in ngspice.

**VBIC** has [a section of its own](#vbic).

**What makes noise in `.noise`**, each at the temperature of its device and for all of its `m` copies:

| Device | Noise |
|---|---|
| R | `4kT/R` with the resistance at the operating point, a number or an equation, or with that of `ac=`. No thermal noise if it is 0 or below, and a warning says so. Flicker noise with `kf` and `af` in its model |
| S, W | `4kT` times the conductance that the switch has |
| D, Q of level 1 | shot noise of each junction and, in Q, of the current through the base; flicker noise with `kf` and `af`; the series resistances |
| Q of level 4 and 9 | thermal noise of the seven resistances; shot noise of each of the five junctions and of what crosses the base of the transistor and of its parasitic one; flicker noise of the three base-emitter currents (`ibe`, `ibex`, `ibep`) with `kfn`, `afn` and `bfn`. The avalanche current has no noise of its own |
| M, N | thermal and flicker noise of the channel by the equations of its model; the resistances that the model puts at drain, source, gate and body; shot noise of the two junctions (and in `psp103va` correlated induced gate noise when `swign=1`, shot noise of gate tunneling and impact ionization, and thermal and flicker noise of the edge transistor when `swedge=1`). In levels 1 to 3 the thermal noise of the channel is `4kT (2/3) (gm + gds (1+2a)/(1+a))` with `a = 1 - vds/vdsat`, 0 in saturation. At 0 V that is `4kT gds`. `nlev` chooses the flicker formula, and `gdsnoi` counts with `nlev=3`. A VDMOS has the same thermal noise, flicker noise by `kf` and `af`, that of all its resistances and the shot noise of its diode |

Sources, controlled ones included, `gmin` and `rshunt` make none. But `rshunt` is a resistor for `.ac`, so with
`rshunt=1e6` a node of 1 megohm has half of its noise power. BSIM4 transistors have more thermal noise than in ngspice,
and there is [a table](#before-comparing-with-ngspice) of how much.

**Shot noise** counts both directions. A current through a junction is the difference of two streams, and the noise is
`2q` times their sum. From some tenths of a volt on that is `2q|I|`. At 0 V, where the current is nothing, it is `4kT`
times the conductance, as in a resistor. In a bipolar transistor the same holds for what crosses the base.

**The totals** `onoise_total` and `inoise_total` are the noise from the start to the stop frequency. The steps decide
which frequencies are printed, not how well the noise is added up: where the spectrum bends, or has a peak between two
points, Sumac looks at more frequencies there. A smooth spectrum with 20 points a decade needs none, one with 10 some
15 % more. The result is right to half a percent. Up to 10,000 more are tried. If that is not enough, a warning speaks
of `more resonances than could be followed`. Give the sweep more points then.

Where the noise is off, and by how much, stands among the [known limits](#where-noise-is-off).

### MOSFET level 1

The first model of SPICE, by H. Shichman and D. A. Hodges: the square law, with the body effect and `lambda`. A card of
type `nmos` or `pmos` with `level=1` or without a level is one. It computes what ngspice 47 computes, but for [what this
table names](#before-comparing-with-ngspice).

On the line: `l` and `w`, 100 um each if nobody gives them; `ad`, `as`, `pd`, `ps`, 0; `nrd` and `nrs`, 1; `m`, `temp`,
`dtemp`, `off` and `ic=vds,vgs,vbs`. On the card:

| Parameters | Default | |
|---|---|---|
| `vto` (or `vt0`), `kp`, `gamma`, `phi`, `lambda` | 0 V, 2e-5 A/V^2, 0, 0.6 V, 0 | threshold, transconductance, body effect, twice the Fermi potential, slope in saturation |
| `tox`, `nsub`, `nss`, `tpg`, `u0` (or `uo`) | none, none, 0, 1, 600 cm^2/Vs | oxide in m, doping per cm^3, charge of the surface per cm^2, kind of gate, mobility. With `tox`, `kp` follows from `u0`, and with `nsub` besides, `gamma`, `phi` and `vto` do, unless they are given |
| `ld`, `cgso`, `cgdo`, `cgbo` | 0 | how far drain and source each reach under the gate, m; overlaps in F/m of the width and, for `cgbo`, of the length |
| `rd`, `rs`, `rsh` | 0 | resistances of drain and source in ohm, or by the square with `nrd` and `nrs`. A given `rd` or `rs` counts, also if it is 0 |
| `is`, `js`, `cbd`, `cbs`, `cj`, `cjsw`, `mj`, `mjsw`, `pb`, `fc` | 1e-14 A, 0, 0, 0, 0, 0, 0.5, 0.5, 0.8 V, 0.5 | the two junctions. `js` counts only if the line gives both `ad` and `as`. `mj` and `mjsw` go up to 2, but not within 0.001 of 1, where the formula of the charge divides by zero |
| `kf`, `af`, `nlev`, `gdsnoi` | 0, 1, 2, 1 | noise |
| `rg`, `rb`, `rds` | 0, 0, none | PSpice's: resistances in series with gate and body, and from drain to source behind `rd` and `rs`, ohm. With `rds=0` there is none |
| `n`, `tt`, `jssw`, `pbsw` | 1, 0 s, 0 A/m, `pb` | PSpice's: slope and transit time of the junctions, saturation current by their perimeters, which counts as `js` does, and potential of their side walls |
| `tnom` | that of `.options` | temperature of the parameters, Celsius |
| `l`, `w` | none | size of the transistors that give none, as in Xyce. ngspice ignores them there, and a warning says so |

Without `tox` the gate has its overlaps and nothing else. Names that only levels 2 and 3 have, as `theta` and `vmax`,
are read and not used, with a warning, as in ngspice. A name that none of the three has stops the run.

`lmin`, `lmax`, `wmin` and `wmax`, in metres, say for which sizes a card is made, at levels 1 to 3 as on every MOSFET card. Of
cards named `nch.1`, `nch.2` and so on that give all four, a transistor of `nch` gets the one that fits its `l` and `w`, and
an error if none does. A card that is named directly is taken in any case. If the `l` or `w` on the line is outside
those limits that the card gives, a warning says so: `model 'nch' is made for l = 1 to 5 um, not for l = 20 um`. A size that comes from the
card or from `.options defl` and `defw` is not compared. ngspice 47 ignores the four at these levels, and stops at such numbered cards.

What is PSpice's in the table is on many vendors' cards for power transistors, of all three levels. It counts here. ngspice
passes over it, and `model 'irf': as in PSpice, and not as in ngspice, these count: rg, n` says so. Without `rg` a power transistor
switches as fast as its driver, so two results that differ in the edges may differ for that. `capop` and `acm` of
HSPICE are taken where they are 0, which is what is computed here, and refused by name with any other value.

`.save @m1[...]` knows `id ibd ibs vgs vds vbs vbd von vth vdsat gm gds gmbs gmb gbd gbs cgs cgd cgb cbd cbs`, with the
signs of ngspice. The charges of the gate are left out, because they [depend on the
way](#the-gate-of-level-1-moves-charge-that-no-transistor-moves). So are the currents of the terminals and the power,
because a part of them charges the device: a source of 0 V in series has them.

### MOSFET level 2

SPICE's model from the charge below the channel, integrated along it: the body counts at every place of the channel, so the channel is
saturated sooner than by the square law. With it come a mobility that falls with the gate's voltage, carriers that become as fast
as they can, a threshold that depends on length and width, weak inversion, and a channel that gets shorter in
saturation. It computes what ngspice 47 computes, but for [what this table names](#before-comparing-with-ngspice).

```spice
m1 out in 0 0 n2 w=10u l=0.8u ad=20p as=20p pd=14u ps=14u
.model n2 nmos level=2 vto=0.7 tox=15n nsub=4e16 u0=600 ucrit=4e4 uexp=0.12 vmax=6e4 neff=2.5 xj=0.2u ld=0.05u nfs=3e11
```

The line, the junctions, the resistances, the noise and what `.save` knows are those of [level 1](#mosfet-level-1), and so
is the gate, which [moves charge](#the-gate-of-level-1-moves-charge-that-no-transistor-moves). These differ or are new:

| Parameters | Default | |
|---|---|---|
| `tox`, `mjsw` | 1e-7 m, 0.33 | oxide, so that `kp` follows from `u0` always, unless it is given; grading of the side walls |
| `ucrit`, `uexp` | 1e4 V/cm, 0 | loss of mobility by the gate: from which field in the silicon on, and by which power of it. With `uexp=0` there is none |
| `vmax` | 0 m/s | the greatest speed of the carriers. With 0 there is none. `u0` counts with it, at every temperature the one on the card |
| `lambda` | 0 1/V | how much the channel gets shorter with `vds`. Without it, or with 0, that follows from `nsub`, if the card has it |
| `neff` | 1 | with `vmax`, how much more charge than `nsub` there is where the channel gets shorter |
| `xj` | 0 m | depth of the junctions, which lowers the threshold of a short channel. It needs `nsub` |
| `delta` | 0 | what a narrow channel adds to the threshold |
| `nfs` | 0 per cm^2 | fast surface states. With them the channel conducts below the threshold, without them it does not |

The names of level 3 that level 2 does not have (`eta`, `theta`, `kappa`, `wd`, `xl`, `xw`, `delvto` and a few more) are read and not used,
with a warning, as in ngspice. So is `utra`, which some old cards of all three levels give: no level uses it, in ngspice either.

### MOSFET level 3

SPICE's semi-empirical model for channels of some micrometres: the square law with a mobility that falls with the gate's
voltage, carriers that become as fast as they can, a threshold that depends on length, width and drain voltage, weak inversion, and a channel that gets
shorter in saturation. It computes what ngspice 47 computes, but for [what this table
names](#before-comparing-with-ngspice).

```spice
m1 out in 0 0 n3 w=10u l=0.8u ad=20p as=20p pd=14u ps=14u
.model n3 nmos level=3 vto=0.7 tox=15n nsub=4e16 u0=600 xj=0.2u ld=0.05u vmax=1.6e5 theta=0.08 eta=0.03 kappa=0.4 nfs=3e11
```

The line, the junctions, the resistances, the noise and what `.save` knows are those of [level 1](#mosfet-level-1), and so
is the gate, which [moves charge](#the-gate-of-level-1-moves-charge-that-no-transistor-moves). Of the names on the card
`lambda` is read and not used, with a warning, as in ngspice. These differ or are new:

| Parameters | Default | |
|---|---|---|
| `tox`, `mjsw` | 1e-7 m, 0.33 | oxide, so that `kp` follows from `u0` always, unless it is given; grading of the side walls |
| `theta`, `vmax` | 0 1/V, 0 m/s | loss of mobility by the gate; the greatest speed of the carriers. With 0 there is none |
| `eta` | 0 | static feedback: how much the drain's voltage lowers the threshold |
| `kappa` | 0.2 | how much the channel gets shorter in saturation. It needs `nsub` |
| `xj` | 0 m | depth of the junctions, which lowers the threshold of a short channel. It needs `nsub` |
| `delta` | 0 | what a narrow channel adds to the threshold |
| `nfs` | 0 per cm^2 | fast surface states. With them the channel conducts below the threshold, without them it does not |
| `wd`, `xl`, `xw`, `delvto` (or `delvt0`) | 0 m, 0 m, 0 m, 0 V | how far the field oxide reaches in on each side; what masks add to length and width; what is added to the threshold |

`alpha` and `xd` stop the run, as they do in ngspice. The older form behind ngspice's `.options badmos3`, whose current jumps
at saturation, is not there, and a warning says so. The current of this one is continuous there and at the threshold, but its
slope is not everywhere, and neither is that of ngspice.

### Power MOSFETs: VDMOS

ngspice's `.model NAME vdmos`, for which many vendors publish cards. The square law, with a weak inversion below the
threshold, a gate whose capacitance to the drain follows the voltage between them, resistances at every terminal, and the
diode from source to drain that such a transistor has by its construction. It computes what ngspice 47 computes, but for
[what this table names](#before-comparing-with-ngspice).

```spice
m1 out g 0 irx dtemp=20
.model irx vdmos vto=3.5 kp=35 rd=12m rs=5m rg=2 cgs=1.6n cgdmin=25p cgdmax=1.5n a=0.5 rb=6m bv=100 cjo=1n tt=60n
```

The word `pchan` makes it a p-channel, and `vdmosn` and `vdmosp` are read as types too. On the line: `m`, `temp`,
`dtemp`, `off` and `ic=vds,vgs`. There is no width and no length. A fourth node is taken for a body and connected to
nothing, as in ngspice, and a warning says so unless it is the source. On the card:

| Parameters | Default | |
|---|---|---|
| `vto` (or `vth0`), `kp`, `lambda`, `theta`, `mtriode` | 3 V, 20 A/V^2, 0, 0, 1 | threshold, transconductance, slope in saturation, loss of mobility, and what `vds` counts below saturation. A p-channel has -3 V and 10 A/V^2 |
| `ksubthres`, `subshift` | 0.1 V, 0 V | weak inversion: how far the gate moves for a factor of e^2 in the current, and by how much the threshold is shifted for it |
| `rd`, `rs`, `rg`, `rb`, `rds` | 0, 0, 0, 0, 1e15 ohm | in series with drain, source, gate and body diode; from drain to source |
| `rq`, `vq` | none | quasi-saturation: `rd` grows by `rq vds/(vds + vq)`. It needs both, and an `rd` |
| `cgs`, `cgdmin`, `cgdmax`, `a` | 1.4 nF, 20 pF, 2 nF, 1 | the capacitances of the gate. That to the drain goes from `cgdmin` far below 0 V to `cgdmax` far above, `a` says how fast |
| `is`, `n`, `tt`, `cjo`, `vj`, `m`, `fc`, `bv`, `ibv`, `nbv`, `eg`, `xti` | 1e-14 A, 1, 0, 0.5 nF, 0.8 V, 0.5, 0.5, none, 1e-10 A, 1, 1.11 eV, 3 | the body diode, with the names of a diode |
| `tcvth` (or `vtotc`), `mu` (or `bex`), `texp0`, `texp1`, `tksubthres1`, `tksubthres2`, `trd1`, `trd2`, and the same with `rs`, `rg`, `rb` | 0, -1.5, none, 0.3, 0 | temperature: threshold in V/K, exponents of `kp`, `rd` and `rq`, and polynomials. `rd` follows `texp0` if that is given, else its polynomial |
| `kf`, `af`, `tnom` | 0, 1, that of `.options` | flicker noise, temperature of the parameters |

`mfg`, `vds`, `ron` and `qg` are notes for people and dropped, as in ngspice. The limits (`vds_max`, `id_max` and so on)
and what only self-heating has (`rthjc`, `rthca`, `cthj`) are read and not used, with a warning. So are `subthres` and
`subslope`, which are LTspice's: weak inversion follows `ksubthres` and `subshift`, as in ngspice, and the current
below the threshold is not the one that LTspice gives. Refused by name:
self-heating (the flag `thermal`, or five nodes) and the soft recovery `vp`.

Both capacitances of the gate depend on their own voltage alone, so they are charges, and Sumac takes them as such: a
hundred cycles of 36 nC left 1e-13 of one behind at the default tolerance. What [level 1
does](#the-gate-of-level-1-moves-charge-that-no-transistor-moves) cannot happen here.

`.save @m1[...]` knows `id vgs vds von vth gm gds cgs cgd cds idio qdio rd rs`, `rd` with the part of the
quasi-saturation. The currents of the terminals, the power and the charges of the gate are left out.

### PSP 103 (`psp103va`)

An `N` element `n1 d g s b name [w=] [l=] [nf=] [mult=] ...` whose `.model NAME psp103va` card describes a surface-potential
MOSFET is PSP 103.8.2 with JUNCAP 200.6.2 source and drain junctions, as co-developed by NXP Semiconductors, Delft
University of Technology, and CEA and used by IHP's open [SG13G2](#sg13g2) kit in ngspice (`rfmode=0`). `.option scale`
does not scale `w`, `l`, `as`, `ad`, `ps` or `pd` on `N` lines, matching ngspice's OSDI interface.

```spice
n1 d g s b nch w=1u l=0.13u nf=2 mult=1 as=0.36p ad=0.19p ps=2.68u pd=1.76u ngcon=2 dta=0
.model nch psp103va type=1 swgeo=1 swigate=1 swimpact=1 swgidl=1 swjuncap=3 swign=1 qmc=1 toxo=2.24n vfbo=-0.94
```

Supported switches and features:

- `type` (`1` for n-channel, `-1` for p-channel), local, global and binning scaling (`swgeo` `0`, `1` and `2`, including
  numbered `.model name.1` bins with `lmin`, `lmax`, `wmin`, `wmax`), STI mechanical stress (`sa`, `sb`, `sd`) and
  well-proximity effect (`sca`, `scb`, `scc`, `sc`), instance overrides `delvto`, `factuo`, `delvtoedge`, `factuoedge`,
  `dta` / `trise`, `mult` and `m`;
- poly-depletion, quantum-mechanical correction (`qmc`), non-uniform doping (`swnud` `0`, `1`, `2`), separate CV
  threshold shift (`swdelvtac` `0`, `1`), charge-model velocity saturation and partitioning (`swqsat`, `swqpart`),
  gate tunneling (`swigate` `0`, `1`, `2`), impact ionization (`swimpact` `0`, `1`), GIDL/GISL (`swgidl` `0`, `1`),
  edge transistor (`swedge` `0`, `1`), parasitic gate/source/drain/bulk/well/junction resistances (`rg`, `rse`, `rde`,
  `rbulk`, `rwell`, `rjuns`, `rjund`), full and express JUNCAP 200.6.2 (`swjuncap` `0` to `3`, `swjunasym` `0`, `1`,
  `swjunexp` `0`, `1`), and correlated induced gate and drain thermal noise (`swign` `0`, `1`).

Refused by name: non-quasi-static `swnqs` other than `0` (and `.model ... pspnqs103va`), and self-heating
(`.model ... psp103tva`, or self-heating parameters `rth*` / `cth*`). Safe-operating-area parameters (`swsoa`, `vgs_max` and its kin) are
read without printing SOA warnings. An `N` line has exactly four nodes.

A parameter outside the range that the Verilog-A gives it is an error, as in ngspice, on the card and on the device
alike: `l` and `w` below 1 nm, `as` or `mult` below 0, `ngcon` outside 1 to 2, `toxo` below 0.1 nm, `pbot` outside 0.05
to 0.95 and so on. The message names the device or the model, the parameter, its value and what is allowed. The kit's
transistors pass their `l`, `w`, `ng` and `m` on, so the same holds for them.

`.save @n1[...]` knows the operating-point quantities of the Verilog-A by their names there:

| Names | What they are |
|---|---|
| `ide ige ise ibe` | the whole currents into drain, gate, source and body |
| `ids idedge iavl igidl igisl` | the channel alone, the edge transistor, avalanche, and the leakage that the gate induces at drain and source |
| `igs igd igb igcs igcd` | tunnelling from the gate to source, drain and body, and the parts of the first two that go through the channel |
| `idb isb` | from drain and source to the body |
| `ijs ijd`, with `bot`, `sti` or `gat` behind them | the junctions, and their bottom, STI edge and gate edge: `ijsbot` |
| `vgs vds vsb vth vts vto vgt vdss vsat` | voltages; threshold at this bias, without the influence of the drain, and at 0 V; `vgs-vth`; saturation voltage; `vds-vdss` |
| `gm gds gmb gjs gjd` | conductances; `gds` has the drain junction in it, `gmb` has not |
| `cgg cgd cgs cgb cdd cdg cds cdb css csg csd csb cbb cbg cbd cbs` | capacitances of the channel, with the inner fringes and without overlaps and junctions |
| `cgsol cgdol` | overlap and outer fringe at source and drain |
| `cjs cjd`, with `bot`, `sti` or `gat` behind them | capacitances of the junctions |
| `weff leff` | the effective size of one finger |
| `u rout vearly beff fug rg` | `gm/gds`, `1/gds`, `ide/gds`, `2 ide/vgt^2`, unity-gain frequency, resistance of the gate |
| `sid sfl fknee sqrtsfw sqrtsff` | thermal noise and 1/f noise at 1 Hz in A^2/Hz, the frequency where they meet, and both as a voltage at the gate (1/f at 1 kHz) |
| `sig cigid sigs sigd siavl ssi sdi sfledge` | noise of the gate by induction and its correlation, of tunnelling, avalanche, junctions and edge transistor |
| `ctype sdint tk` | type, -1 while drain and source have changed places, temperature in K |

They mean what they mean there. All is in the polarity of an n-channel transistor, and for a negative `vds` drain and
source change places: `vds` is never negative, and `vgs`, `ijs` or `cgsol` belong to the terminal that acts as the source.
Currents, conductances, capacitances and noise densities are those of all fingers, `mult` and `m` together. `gjs` and
`gjd` of a p-channel transistor are negative, as in the Verilog-A.

Three names are our own: `id` is `ide`, `gmbs` is `gmb`, and `cgtot` is the whole capacitance of the gate, `cgg` and the
overlaps together, which is what `.ac` shows. ngspice 47 does not divide `rout` and `rg` by `m`. We do, as the Verilog-A
asks. Not there are `sidedge`, for which the Verilog-A gives the root of what it names, the constants of the junctions
(`cjosbot`, `vbisbot`, `idsatsbot` and their kin) and the scaled parameters (`lp_...`).

### VBIC

A bipolar transistor `q1 c b e [s [dt]] name [area] [m=] [temp=] [dtemp=] [off]` whose model has level 4 or 9 is VBIC 1.2,
npn or pnp, by the equations of ngspice 47: with the parasitic transistor of the substrate, quasi-saturation, avalanche
at the collector, breakdown of the base-emitter junction, and excess phase (`td`). Without a substrate node the
substrate is grounded. All currents and charges, and `gmin` across its junctions, scale with `area` times `m`.

```spice
.model fast npn level=4 is=1e-17 ibei=1e-19 iben=1e-16 rcx=10 rci=60 vo=2 gamm=2e-11 re=2 rbi=50
+ cje=3e-14 cjc=2e-14 tf=6p ikf=5m vef=60 ver=5
q1 out in 0 0 fast area=2
```

The card knows the names that ngspice knows, 109 with these defaults. They are ngspice's, not those of the model's
definition: **a card that leaves out `rci`, `rbi`, `rbp` or `hrcf` means 0.1, 0.1 and 0.1 ohm and 1 here and in ngspice,
and 0 in simulators that follow the definition.** A resistance that is given counts as 0.01 ohm at least.

| Group | Names and defaults |
|---|---|
| Resistances | `rcx=0 rci=0.1 vo=0 gamm=0 hrcf=1 rbx=0 rbi=0.1 re=0 rs=0 rbp=0.1` |
| Transport current | `is=1e-16 nf=1 nr=1 isrr=1 vef=0 ver=0 ikf=0 ikr=0 nkf=0.5 qbm=0` |
| Base current | `ibei=1e-18 wbe=1 nei=1 iben=0 nen=2 ibci=1e-16 nci=1 ibcn=0 ncn=2` |
| Avalanche, breakdown | `avc1=0 avc2=0 vbbe=0 nbbe=1 ibbe=1e-6` |
| Parasitic transistor | `isp=0 wsp=1 nfp=1 ikp=0 ibeip=0 ibenp=0 ibcip=0 ncip=1 ibcnp=0 ncnp=2` |
| Charges | `fc=0.9 cbeo=0 cje=0 pe=0.75 me=0.33 aje=-0.5 cbco=0 cjc=0 qco=0 cjep=0 pc=0.75 mc=0.33 ajc=-0.5 vrt=0 art=0.1 cjcp=0 ps=0.75 ms=0.33 ajs=-0.5 ccso=0` |
| Transit times | `tf=0 qtf=0 xtf=0 vtf=0 itf=0 tr=0 td=0` |
| Temperature | `tnom=27 dtemp=0 ea=1.12 eaie=1.12 eaic=1.12 eais=1.12 eane=1.12 eanc=1.12 eans=1.12 eap=1.12 dear=0 xis=3 xii=3 xin=3 xisr=0 xikf=0 xvo=0 xre=0 xrbi=0 xrci=0 xrs=0 xrcx=0 xrbx=0 xrbp=0 tnf=0 tavc=0 tvbbe1=0 tvbbe2=0 tnbbe=0` |
| Self-heating | `rth=0 cth=0 selft`, which without a value counts as 1 |
| Flicker noise, `kfn I^afn / f^bfn` in each unit of `area` times `m` | `kfn=0 afn=1 bfn=1` |
| Read, without effect, as in ngspice | `vers=1.2 vref=0 ebbe=0` |

These twelve mean the same as another: `bvbc` is `vbc_max`, `bvbe` `vbe_max`, `bvce` `vce_max`, `bvsub` `vsub_max`,
`cbc0` `cbco`, `cbe0` `cbeo`, `qc0` `qco`, `tref` `tnom`, `v0` `vo`, `xrb` `xrbx`, `xrc` `xrcx` and `xv0` `xvo`. Seven
limits of ngspice's warnings about the safe operating area are read and have no effect: `vbe_max`, `vbc_max`, `vce_max`,
`vsub_max`, `vbefwd`, `vbcfwd` and `vsubfwd`. There are no such warnings here.
A card without `tnom` means 27 C, as in ngspice: `.options tnom` counts for the other models and not for this one.

**A transistor heats itself** when its model has `rth` above 0, `selft` is absent or 1, and it has a fifth node. The node
is the rise of its temperature in kelvins, above that of the circuit, `temp` or `dtemp`: a "volt" on it is a kelvin, an
"ampere" a watt, an ohm 1 K/W and a farad 1 J/K. Nothing else need hang on it. The power of every current in the
transistor flows in, `rth` leads it away and `cth` stores it, both for each unit of `area` times `m`; a `cth` under 1e-12
counts as that, as in ngspice. Resistors and capacitors between such nodes make a thermal network, and a source sets
the rise.

```spice
.model warm npn level=4 is=1e-17 ibei=1e-19 rth=300 cth=1e-11
q1 c1 b1 0 0 t1 warm
q2 c2 b2 0 0 t2 warm
rcouple t1 t2 500
.save v(t1) v(t2)
```

**Without the node it does not heat itself, as in ngspice 47**, and Sumac says so once for each model. Other simulators
heat it in that case. If nothing heats a transistor that has the node, `rth=0` or `selft=0`, the node is held at 0 with
1 W/K, also as in ngspice, and the transistor does not see it. A source on such a node would set a temperature that
nothing follows, so a warning names the source and the transistor and says what to set. ngspice says nothing there.

The model is made for -100 C to 500 C, or less where a law of the card ends sooner (`tnf` can take `nf` through 0, and
`tavc` `avc2`). A run in which a transistor would leave that range stops and names it. What stands in the result until
then is right: at every point the heat that flows in is the power of the transistor. A transistor with a high `rth` may
have two temperatures at one bias, or none; which of two is found is said as little as for any circuit with several
operating points.

`@q1[...]` gives `ic ib ie is vbe vbc p gm go gpi gmu gx cbe cbex cbc cbcx cbep cbcp qbe qbc`. As in
ngspice's VBIC, `ic`, `ib` and `ie` flow into their terminals and `is` flows out of the substrate terminal.

| Message | What it means |
|---|---|
| `model 'n' has level=11, which is not supported: that is VBIC 1.3 as Xyce numbers it; VBIC 1.2 is level 4 or 9` | another model, with other parameters. The same for 10 and 12 |
| `parameter 'abk' of model 'n': VBIC 1.3 is not supported` | a name that only version 1.3 has, or `vers` above 1.2 |
| `parameter 'selft' of model 'n': a value other than 0 and 1 is not supported` | |
| `model 'n' has an unknown parameter 'bf': it belongs to the Gummel-Poon model, level 1, and this card has level=4` | and the other way round `it belongs to the VBIC model, which needs level=4` |
| `a fifth node, for temperature, needs a VBIC model, level 4 or 9; model 'n' is not one` | Gummel-Poon has no self-heating |
| `source 'vt' has no effect on q1, whose thermal node 't1' it is on: the transistor does not heat itself, because its model 'n' has selft = 0. With selft = 1 there its temperature follows the node; ...` | a warning; the run goes on with `q1` at the temperature of the circuit. One line for each node; `and 3 more` stands for further transistors on it. A resistor there draws no warning |
| `q1 is held at 500 °C, the end of the range of its model (-100 °C to 500 °C): the transistor runs away thermally, or its thermal resistance or the source on its thermal node asks for more` | stands behind the message of an analysis that failed, for `q1` or whichever it is. With more heat than the resistance leads away there is no solution |
| `the temperature is 510 Celsius, and a transistor that heats itself has a model for -100 to 500 Celsius` | the circuit itself is outside the range |
| `parameter 're' of model 'n': a negative resistance is not supported` | |
| `parameter 'avc2' of model 'n': the value -2 is not supported, it must be 0 or more` | a value for which the equations are not made. A negative `avc2` lets the avalanche grow without bounds in saturation |
| `initial voltages are not supported here; set them on the nodes with .ic` | `ic`, `icvbe`, `icvce` on the line |

**Speed.** A flip-flop of emitter-coupled logic with 18 of these transistors, some 40,000 time points at `reltol=1e-3`,
takes 58 % of the time of ngspice 47, and 87 % when every transistor heats itself, with one thread and at the same
length of steps ([speed.py](../tests/vbic/speed.py)).

**What was compared.** Eleven circuits, among them a bandgap core, a mirror, a differential pair, a stage that heats
itself and a follower near breakdown, agree with stored results of ngspice 47 within 1e-4 at DC and in AC and 1e-3 of
the swing in a transient ([circuits.py](../tests/vbic/circuits.py)); where ngspice finds no operating point they are
held against their own symmetry. Six cards, each in all regions of operation at -40, 27 and 125 C, agree within 1e-6 at
DC and in AC ([vbic.md](../tests/kit/vbic.md)).

The VBIC cards of the three bipolar transistors of IHP's open SG13G2 kit are read and agree with ngspice 47 as
[the table](../tests/kit/ihp_hbt.md) says, and so do its quasi-static PSP 103 MOSFETs, MOS clamps and MOS capacitors:
[see SG13G2](#sg13g2).

### Points from a file

`v1 in 0 pwl file=ramp.csv` takes the times and values of a `pwl` from a file. `pwl file ramp.csv` and brackets
around it mean the same, quotes are needed only for a name with blanks, and `td=` and `r=` may follow. The file is
looked for as `.include` looks for its own, first beside the netlist that names it, and the case of its name counts. It
holds a time and a value in turn, written as in a netlist (`1n`, `-2.5m`, `3e-9`) and separated by blanks, tabs,
commas, semicolons or ends of lines. Lines that begin with `*`, `#` or `;` are comments. The result is the same, bit for
bit, as with the points in the netlist, two values at one time included.

Refused, with the name of the file and the line where there is one: a file that is not there or is no text, one without
points or with an odd count of numbers, a line with three numbers or another odd count above one, as in a table of three
columns or with `1,5` for 1.5, times that go back, and a word that is no number, such as a heading. If all lines have
four numbers, or six, they are read as two or three points each, and a warning says so. So is a time with a plus sign:
LTspice counts it from the time before, others from 0. `repeat`, `time_scale_factor` and `value_scale_factor` of LTspice
are refused as well.

### Noise over time

Two waveforms of V and I are made of random numbers. Both are added to the DC value of the source, and both are nothing
but that value in `.op`, `.dc`, `.ac` and `.noise`. The numbers are left out from the end: what is not there is 0, unless
the table says something else.

| Waveform | What it is |
|---|---|
| `trnoise(rms step exponent rms2 height capture emission)` | white noise, 1/f noise and random steps, added up. Samples lie at the multiples of `step`, the one at time 0 is 0, and between them the value goes in a straight line |
| `trrandom(type step delay a b)` | another random value after each `step`; the first one comes at `delay` (0), and until then it is `b` (0). `a` is 1 if left out. The type is 1 for even odds between `b-a` and `b+a`, 2 for a normal distribution with the standard deviation `a` and the mean `b`, 3 for an exponential one with the mean `a`, plus `b`, and 4 for a Poisson distribution with the mean `a`, up to 500, plus `b` |

- **White noise:** each sample is normally distributed with the standard deviation `rms`. To stand for a density of `S`
  V^2/Hz up to `1/(2 step)`, take `rms = sqrt(S / (2 step))`: 1 kohm at 27 degrees and steps of 1 ns need 91 uV. Well
  below that frequency the density is `2 rms^2 step`.
- **1/f noise:** its density is `2 rms2^2 step / (2 sin(pi f step))^exponent`, or `2 rms2^2 step / (2 pi f
  step)^exponent` at low frequencies. The exponent lies between 0 and 2, both excluded.
- **Steps:** the value is higher by `height` from each capture to the next emission. `capture` and `emission` are the
  mean times that it stays low and high; the times themselves are distributed exponentially.
- **Edges:** a new level or value is reached in a thousandth of the time that it stays, with `trrandom` in the step of
  `.tran` if that is shorter.
- **Every sample costs a time step** at least, and so does every random value. Choose `step` for the bandwidth of the
  circuit, not for the looks of the waveform: behind an RC low-pass filter, white noise with a step of a tenth of RC has
  2.3 % less rms than noise of that density without a limit, and with half of RC 10 % less.
- **An amplitude without a step is refused.** ngspice then runs without the noise and does not say so.

The numbers belong to the seed, the full name of the source and their place in it, as with
[the other random numbers](#netlist-dialect). Another source, another order of the cards or a longer run changes none of
them, and two instances of a subcircuit get different ones. `.options seed=2` gives another sample, and
[a sweep over the seed](#many-values-in-one-netlist) as many as you like.

### Integrals and derivatives

| Function | What it is |
|---|---|
| `idt(x)` | the integral of `x` over time. In a loop it starts where the loop rests, else at 0 |
| `idt(x, ic)` | the integral of `x` from the start of the transient analysis, plus `ic`, a number or an expression of parameters |
| `sdt(x)` | `idt(x, 0)`: the integral of PSpice and Xyce, which is 0 at every operating point |
| `ddt(x)` | the derivative of `x` |

They work in `v=` and `i=` of B, in `value=` and `table` of E and G, and in `r=`, `c=` and `q=`, at any place in an
expression and within each other: `b1 osc 0 v=sin(idt(2*pi*(10meg+1meg*v(ctl)), 0))` is an oscillator of 1 MHz/V whose
phase starts at 0. In `.op` and `.dc` a derivative is 0, and an integral is `ic`, or 0 without one, unless it is [part
of a loop](#integrals-in-a-loop). `.ac` has `1/(2 pi f)` at -90 degrees and `2 pi f` at +90. A sweep that contains 0 Hz
stops there if nothing in the circuit holds the integral.

Each integral or derivative is the voltage of a node of its own, which can be saved: the first `idt` or `sdt` of `b1` is
`v(b1#idt1)`, without its `ic`, and the first `ddt` is `v(b1#ddt1)`. A `ddt` that is a term of a current, alone or with a
constant factor, needs no such node: it is a charge.

- **How exact:** an integral follows `reltol`, and is at least as close as if `x` were off by 1 uV (`vntol`) all along.
  So give small quantities a scale: `1e-9*idt(1e9*x)`. What stays below `abstol`, 1e-12 for each second, is not followed
  at all.
- **A derivative wants its scale, too.** Its node is a voltage and is judged as one, to `vntol`, but `ddt(v(x))` is in
  volts per second: a node at rest that settles by nanovolts makes hundreds of them, and following those can end in
  `time step too small`. A constant factor makes volts of it. Written next to a single `ddt()`, one that holds no other,
  it counts as written inside: `1n*ddt(v(x))` is `ddt(1n*v(x))` to the last bit, and `v(b1#ddt1)` is then the derivative
  with its factor. So are `ddt(v(x))/1g` and `1n*(ddt(v(x)) + v(y))`. Behind something that varies it stays outside:
  `v(y)*1n*ddt(v(x))` does not count so, `1n*ddt(v(x))*v(y)` does. A factor in another source, as in
  `b1 d 0 v=ddt(v(x))` and `b2 y 0 v=1n*v(d)`, does not help `b1`: of 120 random transistor stages written so, 15
  stopped at a `reltol` of 1e-3 and 47 at 1e-5, and with the factor in `b1` none.
- **The factor also sets the scale to which the derivative is judged.** The node of the current
  `1p*ddt(v(x))*(1+v(x)/10)` has amperes for volts, and is held to `vntol`, 1 uV of the scaled value: that is 1 uA.
- **A derivative of a derivative** is taken as written: no factor before it, between the two or in it is moved.
  `1u*1u*ddt(ddt(v(x)))` follows `reltol`. For sines from 1 kHz to 100 MHz, scaled to 1 V, it was off by 0.3 to 0.4 % at
  1e-3 and by 0.11 % at most at 1e-5. But its inner node is the bare `ddt(v(x))`, and that can still stop at a node at
  rest: of 40 random transistor stages with such a second derivative 34 came to their end within 20 s at a `reltol` of
  1e-3, 28 at 1e-4 and 19 at 1e-5, and most of the others stopped. Then write the scale inside by hand,
  `ddt(1u*ddt(1u*v(x)))`, or use two sources, `b1 d 0 v=1u*ddt(v(x))` and `b2 y 0 v=1u*ddt(v(d))`. Either way it was 40,
  39 and 36. For the `1u` take about the time in which the signal changes, so that the inner node moves by far more than
  `vntol`. With the whole factor in the inner one, `ddt(ddt(1p*v(x)))`, it may move by nanovolts, which no tolerance
  guards. That was off by up to 4 % at 1e-3, and once gave spikes of 69 kV at 1e-5. At 1e-6 leave the factors outside:
  with the same sines the other two forms had no end after a minute.
- **A derivative in a charge** is the inner one of two, because the capacitor derives its `q=` once more. So
  `q='1p*ddt(v(x))'` is taken as written as well, with the same care for a node at rest.
- **The first row** of a transient analysis has the derivative of the operating point, 0. The second has the true one.
- **After a corner** of `x`, `ddt(x)` with the trapezoidal rule can ring from step to step as the current of a capacitor
  does; `method=trbdf2` or `gear` damps that. Where `x` itself jumps, its derivative is as high as the step is short,
  and a warning names the jump. `ddt(ddt(x))` jumps so where `ddt(x)` has a step, also at the start.
- `.print` and `.meas` do not know these functions. Save the node, or use `integ` and `deriv` of `.meas`.

### Integrals in a loop

A regulator with an ideal integrator, `idt(x)` or a transfer function with a pole at 0 Hz as in `1/s`, rests where
nothing is integrated any more. `.op` and `.dc` find that place, `.ac`, `.noise`, `.tf`, `.sens` and `.pz` are taken
there, and a transient analysis without `uic` starts there: its first row is the operating point, as in every SPICE.
`b1 g 0 v=idt(1meg*(v(ref)-v(fb)))` drives the base of a pass transistor until `v(fb)` is `v(ref)`. A note gives the
value of the integral.

- **To start elsewhere, say so.** `idt(x, 0)` and `sdt(x)` have a start of their own: the integral is held there in
  every analysis, a loop through it is open, and a transient analysis starts from it. `.ic v(b1#idt1)=5.9` starts the
  transient analysis there and leaves `.op` alone. `uic` starts every integral at its `ic`, at what `.ic` says or at
  0. So a loop that is locked and then disturbed needs nothing, and one that pulls in from 0 needs one of the three.
- **A held integral is exactly its start**: `idt(x, 0) > 0` is false in `.op`. `.tf` and `.sens` note that a loop is
  open, and the small signals come with a warning if the circuit does not rest there.
- **If there are several such places,** it is as a rule the one nearest to the start of the integral, and that may be
  one where the circuit does not stay: `idt(1meg*(v(a)*(1-v(a))+1u))` rests at 1 V and at -1 uV, and is found at
  -1 uV. A note says that the operating point is not stable, and a transient analysis that starts there says so at
  t = 0 and stays there until something disturbs it. Give the integral a start to see it move.
- **Where no such place is found**, the integral is held at 0. `.op` and `.dc` name it in a warning, small signals do
  if some device is not linear, and a transient analysis notes that it starts there. A converter that switches is
  such a circuit: its compensator starts at 0, or where `.ic` says. Of a loop that does not rest as a whole each
  integral is tried alone, until ten of them have not rested either. `1/(s+1m)` in place of `1/s` has an operating
  point in every case.
- **Switches and models.** A loop that closes through the control of a switch is a loop, with a hard switch (`sw`,
  `csw`) as with a smooth one. Through a hard one the search seldom arrives, because what is integrated has two
  values and neither is 0; the warning names the integral. A loop that closes through a Verilog or Python model is
  not seen: its integral is held at its start, and nothing says so.
- **Behind a charge pump**, where the loop also goes through a node that only current sources and capacitors reach,
  the pump decides: the integral is where the pump gives no current, and that is the locked state of a phase-locked
  loop modelled by its phases. A start of its own must agree with the pump. `sdt(x)` for both phases does, or
  `.ic v(b1#idt1)=20` where the loop locks at 20 V: the pumped node is then where the phase stays with the reference, so
  the run starts in lock. Any other start leaves that node undecided, and the run stops with
  `cannot hold v(b1#idt1), an integral over time, at 0 V: nothing decides about v(vc) then`. Name the node too, as in
  `.ic v(b1#idt1)=0 v(vc)=0`, or start with `uic`.
- **`.ic` for another node of a loop** has the say. A loop that would have to move that node, such as the output of a
  regulator or the pumped node, does not rest, unless it does so at just that voltage: the integral starts at 0, and a
  note says so. Any other loop rests with the node where `.ic` holds it. With 0.1 V at the capacitor behind the resistor
  of a loop filter, the phase is where the pump gives the current of that resistor.
- **An integral in no loop**, such as the phase of an oscillator that runs freely, never rests. It is held at its start.
- **An oscillator in a phase-locked loop** that is written in time, `sin(idt(...))`, has a phase that grows for ever,
  and its loop rests only where the oscillator stands still. Give that phase a start, `idt(x, 0)` or `sdt(x)`: then
  the loop is open at the operating point and the run starts with the oscillator at its free frequency. Without one
  the search may find the oscillator standing still, in `.op` and at the start of `.tran`; the note with the value
  of the integral is the sign of it. A loop modelled by its phases rests in lock if the phase of the reference rests, as
  that of a voltage source does. If that is a running `idt(2*pi*1meg)`, the loop without a start rests with its
  oscillator at 0 Hz, and pulls in from there: write `sdt` for both phases.

### Transfer functions

```text
e1 out 0 laplace {v(in)} = {1/(1+s*1u)}
g1 0 out laplace {v(ref)-v(fb)} = {gm*(1+s/wz)/(s*(1+s/wp))}
e2 out 0 in 0 laplace=1/(1+s/w0+(s/w0)^2)
```

The first form, of PSpice, takes any expression that a B source takes, with or without the `=`. The second, of LTspice,
takes the voltage between two nodes. Both give the same bits. The function may have numbers, parameters, your own
functions, `s`, `+ - * /`, brackets and whole powers. It must be a ratio of polynomials, of a degree up to 10 below and
not higher above. Everything else is refused by name: `exp(-s*td)` and other delays, `sqrt(s)`, a numerator of higher
degree. In a transfer function `s` is always this variable, also if a parameter has the name.

It becomes as many integrators as the denominator has powers. So it works in every analysis, and each power costs an
unknown: a node `v(e1#s1)`, `v(e1#s2)` and so on. In `.op` and `.dc` the output is `H(0)` times the input. With a pole
at 0 Hz, as in `1/s`, the output is an integral, and what is said of [integrals in a loop](#integrals-in-a-loop) holds
for it: the operating point of a closed loop is where it rests. A transient analysis starts there too. A transfer
function has no start of its own: `uic` starts it at 0, and `.ic v(e1#s1)=...` where you say, in the scale of that node,
which the note of `.op` shows. In `.ac` a transfer function is right to 12 digits, up to degree 10 with poles spread over
nine decades. The sources and their integrators make no noise and load no node.

## Many values in one netlist

`.step` runs the netlist again for each value of something, side by side on as many cores as there are:

```sh
cat > "$W/steps.cir" <<'END'
a divider and its load
.param rload=1k
v1 in 0 5
r1 in out 1k tc1=1m
r2 out 0 {rload}
.op
.print op v(out)
.step param rload list 1k 3k
.step v1 5 10 5
.temp 27 127
.end
END
"$F" run "$W/steps.cir"
"$F" run "$W/steps.cir" --raw "$W/steps.raw" --quiet
"$F" run "$W/steps.cir" --param rload=3k --alter v1=10 --temp 127
```

Eight runs. The first card changes fastest, the temperatures slowest. The last line runs the eighth step alone, and
gives the same bits as the sweep.

| Card | What it does |
|---|---|
| `.step WHAT start stop step` | even steps. If they do not meet the stop value, that is not run, and a warning says so |
| `.step dec WHAT start stop n`, `.step oct ...` | `n` values for each decade or octave |
| `.step WHAT list x1 x2 ...` | these values |
| `.temp t1 t2 ...` | these temperatures |

`WHAT` is `param rload`, `temp`, a source, a resistor, a capacitor or an inductor (`v1`, `r1`, `x1.c2`), a parameter of
a device (`m1[w]`) or of a model (`rm(tc1)`, `npn 2n2222(vaf)`). For a Monte Carlo series let the seed be a parameter:
`.option seed={run}` and `.step param run 1 100 1`.

Each step has its own plots in the raw file. Their titles end in the values, as in `[step 2 of 8: rload=3000 v1=5
temp=27]`. A step that fails does not stop the others, and makes the exit code 1.

ngspice has no `.step`: there a deck does this with a loop in a `.control` block. LTspice has it, with the same meaning.
[sweeps.md](sweeps.md) has all of it: what cannot be swept, the output, Python and C, the cost, and every difference.

## Commands in the netlist

Between `.control` and `.endc` stand commands, in the language of ngspice. Use them where the next run depends on the
last one, as in this search for the load that leaves 1 V:

```sh
cat > "$W/search.cir" <<'END'
a load for 1 V
v1 in 0 5
r1 in out 1k
r2 out 0 10k
.control
let tries = 0
repeat 50
  op
  let tries = tries + 1
  if abs(v(out)-1) < 1u
    break
  end
  let better = @r2[resistance]/v(out)
  alter r2 = better
end
print tries v(out) @r2[resistance]
.endc
.end
END
"$F" run "$W/search.cir"
```

```text
tries = 1.200000e+01
v(out) = 1.000001e+00
@r2[resistance] = 2.500002e+02
```

On paper it is 1 kOhm / 4 = 250 Ohm.

| Commands | What they do |
|---|---|
| `op`, `dc`, `ac`, `tran`, `noise`, `run` | an analysis, written like its card; `run` does the cards of the netlist |
| `alter r1 = 2k`, `altermod nch vth0 = 0.4`, `option temp = 85` | change the circuit for the analyses that follow |
| `let x = v(out)/2`, `print x`, `meas tran peak max v(out)` | work out numbers, print them, [measure](#measurements-tables-and-spectra) |
| `if`, `else`, `while`, `repeat`, `foreach`, `break`, `end` | decide and repeat |
| `set r = 2k`, `$r`, `$&x`, `echo` | texts, and the value of a number as a text |
| `write`, `wrdata`, `echo ... > file` | write files |
| `linearize`, `fft`, `fourier`, `setplot`, `quit 1` | even time steps, spectra, choosing among the results, ending with an exit code |

- After the block come the analyses that stand as cards in the netlist, unless the block ends with `quit` or has done
  them with `run`. So does ngspice.
- **A block stays in its folder.** It starts no other program. It writes only in the folder in which you started
  `sumac` and below, never over the netlist or the files of the options, and `--write-outside` allows other places.
  Whatever else lies in that folder it may overwrite, so give a stranger's netlist an empty one.
- A command that fails says so with its line, the block goes on, and the exit code is 1. ngspice leaves it at 0.
- `plot` and its kin draw nothing. A warning says so once and names the command that writes the data.

[control.md](control.md) has the whole language, Python and C, and every difference from ngspice.

## Three open kits

Three foundries have published the models of a process. None of them is in this repository, and one command fetches each:

```sh
python3 tools/first-run --kit all
export SUMAC_REFEREE_ROOT="$T/first-run/root"
```

`--kit sky130`, `--kit gf180` and `--kit ihp` fetch one. The files come from the places in the table, each with a SHA-256
that is written down in `tools/first-run`, and go below `target/first-run/root/deps`, where the tests find them when
`SUMAC_REFEREE_ROOT` names that `root`. It builds nothing and needs no Rust. For SkyWater's archives it needs `zstd`,
unless Python is 3.14 or later. Without it `--kit all` fetches the other two and ends with exit code 2. A SkyWater kit
that is already where the tests look is used as it is, and not checked. A file that you have changed is not touched. At
the end it prints the lines that run an example. (`tools/check --kit` is something else: it fetches nothing and holds
the devices of the kits that are there against ngspice.)

| | SkyWater SKY130 | GlobalFoundries GF180MCU | IHP SG13G2 |
|---|---|---|---|
| Fetch it | `--kit sky130`, 21 MB; `tools/first-run` alone does so too | `--kit gf180`, 0.8 MB | `--kit ihp`, 0.4 MB |
| What you get | the open_pdks build 1.0.547 of `sky130A` | the four model files of the foundry's repository at commit 84d7b62 | the 38 model files for ngspice of IHP's repository at commit e73adb4 |
| **What works** | **all of it**: 272 devices run, and 271 of them are compared with ngspice | **all of it**: 82 devices are compared with ngspice | **its bipolar transistors, MOSFETs (`rfmode=0`), diodes, taps, MOS and MIM capacitors** |
| **What does not** | | | non-quasi-static RF MOSFETs (`rfmode=1`), resistors of polysilicon, varicap and MOM capacitors: they need models that Sumac does not have yet, and stop with an error |
| In the netlist | `.lib "$SKY130/sky130.lib.spice" tt` | `.include "$GF180/design.spice"`, then `.lib "$GF180/sm141064.spice" typical` | `.lib "$IHP/cornerMOSlv.lib" mos_tt`, or `.lib "$IHP/cornerHBT.lib" hbt_typ` for the npn |
| Sizes | micrometers without a unit: `w=1 l=0.15` | with a unit: `w=1u l=0.28u` | npn by the number of emitters, `Nx=4`; the rest with a unit, as in [the list](#sg13g2) |
| Corners | `tt ff ss sf fs` | `typical ff ss sf fs`, and a section for [each class](#gf180mcu) of the other devices | `mos_tt mos_ff mos_ss mos_sf mos_fs`, `hbt_typ hbt_bcs hbt_wcs`, and a file for [each class](#sg13g2) of devices |
| Monte Carlo: the process | section `mc` | section `statistical` with `.param sw_stat_global=1` | the sections that end in `_stat` |
| Monte Carlo: mismatch | the sections that end in `_mm` | section `statistical` with `.param sw_stat_mismatch=1` | the sections that end in `_mismatch`, **and `mm_ok=1` on every MOSFET, npn and MIM capacitor** (`sg13_moscap_*` defaults to `mm_ok=1`) |
| Examples | [ring, amplifier](../examples/sky130) | [ring, amplifier, charge pump](../examples/gf180) | [ring, amplifier](../examples/ihp) |

`SKY130`, `GF180` and `IHP` are names of ours for the folder with the models. The blocks below set them. For Monte Carlo
each `seed` is one sample: `.option seed={run}` with `.step param run 1 100 1`, see
[many values in one netlist](#many-values-in-one-netlist).

## SkyWater 130

```sh
export SKY130="${SUMAC_REFEREE_ROOT:-$PWD/..}/deps/open_pdks-sky130A/sky130A/libs.tech/ngspice"
for name in ring opamp; do
    "$F" run "examples/sky130/$name.cir" --raw "$W/sky_$name.raw"
done
```

| Netlist | Circuit | The number to look for |
|---|---|---|
| [ring.cir](../examples/sky130/ring.cir) | eleven inverters at 1.8 V | the period is 518.5 ps, 739.6 ps with `ss` and 388.1 ps with `ff` |
| [opamp.cir](../examples/sky130/opamp.cir) | a two-stage operational amplifier: operating point, AC, noise | a gain of 4508, 14.5 MHz of bandwidth, 405 nV/sqrt(Hz) at 1 kHz |

ngspice 47 gives the same numbers. Of the white noise it has less, 28.1 instead of 28.8 nV/sqrt(Hz) at 1 MHz, for
[a reason](#before-comparing-with-ngspice).

**Take the kit as open_pdks installs it**, which is what `tools/first-run` fetches and what ciel installs. Google's own
repository `sky130_fd_pr` holds the models in an earlier form, in which a line lacks its dot: there every corner stops,
here with `'include' needs 2 nodes, but has 1 (is this '.include' without its dot?)` and in ngspice 47 with `Not enough
parameters for i source`. Of the two forms that open_pdks installs, `libs.tech/ngspice` is the one that all our
comparisons use. `libs.tech/combined` is read too, with warnings: the inverter [above](#command-line) falls 48.4 ps
after its input with it and 47.1 ps with the other.

**Corners.** `tt`, `ff`, `ss`, `sf` and `fs` are the transistors. A second pair of letters is for resistors and
capacitors, `ss_hh` for instance. The first letter of the pair is the resistors, the second the capacitors, `l` is low
and `h` high. `ll`, `hh`, `hl` and `lh` alone have typical transistors. Each has a twin with mismatch, such as `tt_mm`.

**Traps of the kit:**

- **A size with a unit is a million times too small**: `w=1u` is a millionth of a micrometer. The run stops with
  `model 'sky130_fd_pr__nfet_01v8__model' has no card for l = 0.15 um, w = 0.000001 um`.
- **A transistor has no drain and source areas unless you write them** (`ad as pd ps`, in micrometers too). Without them
  the ring above has a period of 445 ps instead of 518.5.
- **`m=4` has the mismatch of one transistor, not of four**, unless the line says `mult=4` as well, as the symbols of the
  kit write it. A pair of `nfet_01v8` 2/0.5 with 10 uA in each unit had an offset of 6.0 mV (one sigma, 200 samples of
  `tt_mm`) alone and with `m=4`, and 3.0 mV with `m=4 mult=4`.
- **The section `mc` has the spread of the process and no mismatch.** `.param mc_mm_switch=1` below the `.lib` line adds
  that. It also has no cards for some sizes, `nfet_01v8` 2/0.5 for one, and stops there, in ngspice as well.
- **Do not expect the noise that you had from ngspice**: [the table](#before-comparing-with-ngspice) says how much of the
  white noise is missing there, for each kind of transistor.

**What was compared.** Every device but one against ngspice 47, over sizes, corners and temperatures: 1,249 checks, none
bad ([kit.md](../tests/kit/kit.md)). The one is `special_pfet_pass`: its 7 checks have no reference, because ngspice
cannot read it. The dialect of the files is in [sky130-dialect.md](spec/sky130-dialect.md).

## GF180MCU

The open 180 nm kit of GlobalFoundries has 82 devices: transistors for 3.3, 5, 6 and 10 V, resistors, bipolar
transistors, diodes, MOS and MIM capacitors. Sumac reads it as it is published.

**Where it is.** The models are the folder `models/ngspice` of the foundry's repository
[globalfoundries-pdk-libs-gf180mcu_fd_pr](https://github.com/fossi-foundation/globalfoundries-pdk-libs-gf180mcu_fd_pr);
we used it at commit 84d7b62. `python3 tools/first-run --kit gf180` fetches the four files that a simulation needs from
there. A kit that ciel or open_pdks installs has the same files in `gf180mcuD/libs.tech/ngspice`, in older releases with
the ending `.ngspice`. The kit is not in this repository. This block needs it:

```sh
export GF180="${SUMAC_REFEREE_ROOT:-$PWD/..}/deps/gf180mcu/fd_pr/models/ngspice"
cat > "$W/gfinv.cir" <<'END'
gf180mcu inverter
.include "${GF180}/design.spice"
.lib "${GF180}/sm141064.spice" typical
vdd vdd 0 3.3
vin in 0 pulse(0 3.3 1n 100p 100p 4n 10n)
xp out in vdd vdd pfet_03v3 w=2u l=0.28u ad=0.88p as=0.88p pd=4.88u ps=4.88u
xn out in 0 0 nfet_03v3 w=1u l=0.28u ad=0.44p as=0.44p pd=2.88u ps=2.88u
cl out 0 10f
.tran 10p 10n
.end
END
"$F" run "$W/gfinv.cir" --raw "$W/gfinv.raw"
```

**How to include it.** `design.spice` comes first; it sets switches that the other files need. Then comes one section
for each class of devices that the circuit uses, from `sm141064.spice`, and for the 10 V transistors from
`smbb000149.spice`. Sizes have their unit, as above. The names and terminals of all devices are in
[gf180-dialect.md](spec/gf180-dialect.md).

| Devices | Sections |
|---|---|
| transistors | `typical`, `ff`, `ss`, `fs`, `sf`, `statistical` |
| resistors | `res_typical`, `res_ff`, `res_ss`, `res_statistical` |
| bipolar transistors | `bjt_typical`, `bjt_ff`, `bjt_ss`, `bjt_statistical` |
| diodes | `diode_typical`, `diode_ff`, `diode_ss` |
| MOS capacitors | `moscap_typical`, `moscap_ff`, `moscap_ss` |
| MIM capacitors | `mimcap_typical`, `mimcap_ff`, `mimcap_ss`, `mimcap_statistical`; with one of them `cap_mim`, if a design uses the older names such as `cap_mim_2f0ff` |

For Monte Carlo take the `statistical` sections and set `.param sw_stat_global=1` for the spread of the process,
`.param sw_stat_mismatch=1` for that between transistors, or both. Each `seed` is one sample.

**The kit knows no mismatch of resistors, capacitors, npn and 10 V transistors.** Only the transistors up to 6 V and the
pnp have one. Two resistors or two MIM capacitors that are drawn alike are alike in every sample, so that a converter made
of them looks perfect. `ppolyf_u`, `npolyf_u`, `nplus_u` and `pplus_u` take a relative mismatch of your own, here 1 %, with
`sw_stat_mismatch=1`: `mis_r='agauss(0,0.01,1)'`.

**Three circuits** to begin with. Each netlist says what it is and how its numbers come about.

```sh
for name in ring opamp doubler; do
    "$F" run "examples/gf180/$name.cir" --raw "$W/gf_$name.raw"
done
```

| Netlist | Circuit | The number to look for |
|---|---|---|
| [ring.cir](../examples/gf180/ring.cir) | eleven inverters at 3.3 V | the period is 1.020 ns, 1.242 ns with `ss` and 0.856 ns with `ff` |
| [opamp.cir](../examples/gf180/opamp.cir) | a two-stage operational amplifier: operating point, AC, noise | a gain of 44407, 13.2 MHz of bandwidth, 247 nV/sqrt(Hz) at 1 kHz |
| [doubler.cir](../examples/gf180/doubler.cir) | a charge pump of 6 V transistors | 5.67 V out of 3 V, with an efficiency of 93 % |

ngspice 47 gives the same numbers.

**What was compared.** Every device in every corner that it has, at -40, 25 and 125 C, against ngspice 47: 840 checks,
none bad, with currents in DC within 1e-6 ([gf180.md](../tests/kit/gf180.md)). 54 testbenches from 32 public
repositories, a converter, amplifiers, regulators and phase-locked loops among them
([RESULTS.md](../tests/corpus/RESULTS.md)). And the numbers that the foundry publishes with the kit, 814,574
for 70 of the devices. The kit calls them measured. They are results of HSPICE with the foundry's own cards, so that
they say how the cards are meant and nothing about silicon ([foundry.md](../tests/foundry/foundry.md)):

| Compared with the foundry's own HSPICE runs | Difference |
|---|---|
| drain current of the transistors for 3.3 and 6 V | 2e-5 at most, from 0.1 pA on |
| their gate capacitance, their noise | 2e-4, 4e-5 |
| resistors, over size, corner and temperature | none in the printed digits |
| MOS capacitors, MIM capacitors | 2e-8, 4e-4 |
| bipolar transistors | 1e-3 of the current |
| diodes, forward | 3e-3 at 25 C and small currents. **At large ones up to 22 times too much**, because the foundry limits the current of the side wall and ngspice and Sumac do not |
| diodes, reverse and in breakdown | **do not rely on them.** The leakage of `diode_nd2ps_03v3` at -3 V is right at 25 C, 360 times the foundry's at -40 C and a thirtieth of it at 125 C. ngspice has the same |
| transistors for 10 V | up to 2e-2, and 9e-2 for the PMOS in weak inversion. These tables were made with an older revision of the cards |

**Traps of the kit.** They are there in ngspice as well:

- **`m=` on a transistor for 10 V or on one whose name ends in `_dss`** is not that many transistors. Four 10 V
  transistors written as `m=4` carry half the current. Use `nf=` with the whole width.
- **A transistor has no drain and source areas unless you write them** (`ad as pd ps`); only the 10 V pair has defaults.
  Without them the ring above runs at 0.84 ns, 18 % too fast. Sumac and ngspice differ there too, by a few percent of a
  glitch, because ngspice then takes a negative capacitance for the side wall in forward bias.
- **Leakage** drowns in the default `gmin`. Set `.options gmin=1e-16`, as the foundry did.
- **A closed switch** has 0.83 to 1.31 times the noise that belongs to its resistance: see [where noise is off](#where-noise-is-off).
- **`m=4` has the mismatch of one transistor, not of four**, unless the line says `par=4` as well. `nf=` with the whole
  width has the right one.
- **Resistors, capacitors and diodes without a unit are taken in metres, and nothing says so.** `r_width=2 r_length=10` is
  a resistor of 2 m by 10 m, whose resistance is nearly right and whose flicker noise and capacitance are not. Only transistors
  have a largest size.
- `dtemp=` on a transistor does nothing. `rm4` has no value in `res_statistical`.

**If it stops:**

| Message | What is missing |
|---|---|
| `unknown parameter 'sw_stat_mismatch'` | `design.spice`, before the sections |
| `unknown subcircuit 'ppolyf_u'`, `unknown model 'diode_nd2ps_03v3'` | the section of that class, here `res_typical` and `diode_typical` |
| `unknown parameter 'mc_c_cox_2p0ff'` | a `mimcap_` section next to `cap_mim` |
| `model 'nfet_03v3' has no card for l = 280000 um` | the unit: `l=0.28u`, not `l=0.28` |
| a warning `no direct current reaches v(...), and nothing but gates or a single terminal is connected there` | a connection. Often an input hangs in the air, or a subcircuit is called with its ports in another order. The run goes on without it, with a voltage at which that net has no charge: [what direct current leaves open](#what-direct-current-leaves-open) |
| `the circuit has no elements` | a line that calls the subcircuit: xschem writes the drawing as a `.subckt` |

To compare with ngspice, put `set ngbehavior=hsa` in its `.spiceinit`, and `set enable_noisy_r` for the noise of the
resistors. It stops at `m=` on a MOS capacitor. More is [below](#before-comparing-with-ngspice).

## SG13G2

The open 130 nm BiCMOS kit of IHP, made for its fast bipolar transistors of silicon and germanium alongside 1.2 V and
3.3 V CMOS. **Sumac runs its bipolar transistors, its MOSFETs, MOS clamps and MOS capacitors (with the default
`rfmode=0`, using built-in [PSP 103.8](#psp-103-psp103va)), its diodes, its taps and its MIM capacitors.** Its
non-quasi-static RF MOSFET option (`rfmode=1`, `pspnqs103va`), polysilicon resistors (`r3_cmc`), MOS varicap (`mosvar`)
and MOM capacitors (`cap_cmom*`) do not run yet and stop with an error. IHP itself calls the open kit early access and
not intended for production.

```sh
export IHP="${SUMAC_REFEREE_ROOT:-$PWD/..}/deps/ihp-sg13g2/ihp-sg13g2/libs.tech/ngspice/models"
for name in ring amplifier; do
    "$F" run "examples/ihp/$name.cir" --raw "$W/ihp_$name.raw"
done
```

| Netlist | Circuit | The number to look for |
|---|---|---|
| [ring.cir](../examples/ihp/ring.cir) | eleven inverters of 1.2 V MOSFETs | the period is 584.7 ps, 717.0 ps with `mos_ss` and 475.1 ps with `mos_ff` |
| [amplifier.cir](../examples/ihp/amplifier.cir) | a differential pair of npn with followers: operating point, AC | a gain of 4.94 at 1 GHz, 3 dB less at 79.0 GHz, and 5.87 at 1 kHz, because the transistors heat themselves |

ngspice 47 gives the same numbers, but for the gain at 1 kHz: the traps below say why. For the ring it needs [a compiled
model](#the-model-that-ngspice-needs-for-sg13g2).

| File, sections | Devices that work | Devices that stop with an error |
|---|---|---|
| `cornerMOSlv.lib`: `mos_tt`, `mos_ss`, `mos_ff`, `mos_sf`, `mos_fs` | `sg13_lv_nmos`, `sg13_lv_pmos`, `nmoscl_2`, `nmoscl_4` (all with `rfmode=0`) | `rfmode=1` (`pspnqs103va`) |
| `cornerMOShv.lib`: `mos_tt`, `mos_ss`, `mos_ff`, `mos_sf`, `mos_fs` | `sg13_hv_nmos`, `sg13_hv_pmos` (`rfmode=0`) | `rfmode=1` (`pspnqs103va`), `sg13_hv_svaricap` |
| `cornerMOSCAP.lib`: `moscap_tt` | `sg13_moscap_n`, `sg13_moscap_p` | |
| `cornerHBT.lib`: `hbt_typ`, `hbt_bcs`, `hbt_wcs` | `npn13G2`, `npn13G2l`, `npn13G2v`, each also with the ending `_5t`, and `pnpMPA` | |
| `cornerDIO.lib`: `dio_tt`, `dio_ss`, `dio_ff` | `dantenna`, `dpantenna`, `ddnwpsub`, `dpwdnw`, `isolbox`, `schottky_nbl1`, `diodevdd_2kv`, `diodevdd_4kv`, `diodevss_2kv`, `diodevss_4kv` | |
| `cornerCAP.lib`: `cap_typ`, `cap_bcs`, `cap_wcs` | `cap_cmim`, `cap_rfcmim` | `cap_cmomi`, `cap_cmomf` |
| `cornerRES.lib`: `res_typ`, `res_bcs`, `res_wcs` | `ptap1`, `ntap1` | `rsil`, `rhigh`, `rppd` |

A netlist may name the files of devices that do not work, as long as it uses none of these devices. This one has every
device that works, with its nodes in their order and its sizes:

```sh
cat > "$W/ihp_devices.cir" <<'END'
every device of SG13G2 that works
.lib cornerMOSlv.lib mos_tt
.lib cornerMOShv.lib mos_tt
.lib cornerMOSCAP.lib moscap_tt
.lib cornerHBT.lib hbt_typ
.lib cornerDIO.lib dio_tt
.lib cornerCAP.lib cap_typ
.lib cornerRES.lib res_typ
vc c 0 1.2
vb b 0 0.85
ve e 0 0.8
va a 0 dc 0.5 ac 1
vdd vdd 0 1.2
vddh vddh 0 3.3
* MOSFETs: drain, gate, source, bulk (1.2 V lv and 3.3 V hv, default rfmode=0)
xm1 vdd  a 0    0    sg13_lv_nmos w=1u l=0.13u ng=1
xm2 0    a vdd  vdd  sg13_lv_pmos w=2u l=0.13u ng=1
xm3 vddh a 0    0    sg13_hv_nmos w=1u l=0.45u ng=1
xm4 0    a vddh vddh sg13_hv_pmos w=2u l=0.4u  ng=1
* MOS ESD clamps (VDD, VSS) and MOS capacitors (gate, substrate or n-well)
xcl1 vdd 0 nmoscl_2
xcl2 vdd 0 nmoscl_4
xmc1 a   0 sg13_moscap_n w=2u l=2u
xmc2 a vdd sg13_moscap_p w=2u l=2u
* npn: collector, base, emitter, substrate. With _5t the rise of the temperature comes last.
xq1 c b 0 0    npn13G2     Nx=4
xq2 c b 0 0    npn13G2l    Nx=2 le=2.5u
xq3 c b 0 0    npn13G2v    Nx=2 le=2.5u
xq4 c b 0 0 t4 npn13G2_5t  Nx=4
xq5 c b 0 0 t5 npn13G2l_5t Nx=2 le=2.5u
xq6 c b 0 0 t6 npn13G2v_5t Nx=2 le=2.5u
* pnp: collector, base, emitter, and no substrate
xq7 0 0 e pnpMPA a=2p p=6u ac=13.33p pc=14.64u
* antenna diodes: anode, cathode
xd1 a 0 dantenna  w=1u l=1u
xd2 a 0 dpantenna w=1u l=1u
* deep n well, isolated p well, and the whole isolation box (isosub, NWell, substrate)
xd3  vdd 0   ddnwpsub w=5u l=5u
xd3b 0   vdd dpwdnw   w=5u l=5u
xd3c 0   vdd 0 isolbox w=5u l=5u xd=1u
* Schottky diode: anode, cathode, substrate. Nx times Ny of them are side by side.
xd4 a 0 0 schottky_nbl1 w=0.3u l=1u Nx=1 Ny=1
* protection of a pad: supply, pad, ground
xd5 vdd a 0 diodevdd_2kv
xd6 vdd a 0 diodevdd_4kv
xd7 vdd a 0 diodevss_2kv
xd8 vdd a 0 diodevss_4kv
* MIM capacitors: top plate, bottom plate, and for the second one the substrate
xc1 a 0   cap_cmim   w=10u l=10u
xc2 a 0 0 cap_rfcmim w=10u l=10u wfeed=3u
* taps: the metal, and the substrate or the well. Only R counts: w and l change nothing.
xr1 a 0 ptap1 R=100
xr2 a 0 ntap1 R=100
.op
.ac lin 1 1g 1g
.end
END
"$F" run "$W/ihp_devices.cir" -I "$IHP" --raw "$W/ihp_devices.raw"
```

**Traps of the kit:**

- **`m=` on an npn does nothing**, and nothing says so: `npn13G2 Nx=4 m=2` has the current of `npn13G2 Nx=4`, in ngspice
  too. `Ny=` does nothing either, nor does `le=` on `npn13G2`. Take a larger `Nx`, or write the line twice. On the other
  devices of the list `m=2` is two of them.
- **Write `ng` as a whole number.** With `ng='wt/wf'` the quotient of 5u and 0.5u is 10.000000000000002. The kit takes that
  for an odd number of fingers, and the capacitance of the drain junction is 8 % too large, without a message. Of 320
  even pairs of width and finger 41 are hit here and 38 in ngspice, mostly others. `ng='nint(wt/wf)'` is right in both.
- **Mismatch is zero unless the line of a MOSFET, an npn or a MIM capacitor says `mm_ok=1`**, also in the sections that
  end in `_mismatch`, and nothing says so (only `sg13_moscap_n` and `sg13_moscap_p` default to `mm_ok=1`). Two
  `npn13G2 Nx=1` with 100 uA had the same voltage in all of 200 samples of `hbt_typ_mismatch`, and one that differed by
  1.4 mV (one sigma) with `mm_ok=1`; `sg13_lv_*`, `sg13_hv_*`, `cap_cmim` and `cap_rfcmim` in their `_mismatch` sections
  need `mm_ok=1` in the same way. These sections have no spread of the process, and those that end in `_stat` have no
  mismatch.
- **`pnpMPA` has no mismatch at all**: two of them with 10 uA had the same voltage in all of 200 samples of
  `hbt_typ_mismatch`. It does not heat itself either. `Nx`, `mm_ok` and `selft` on its line stop the run, and of its
  sizes `p` and `pc` change nothing.
- **Its own netlists name the libraries without a folder**, `.lib cornerHBT.lib hbt_typ`, because the start file of the kit
  tells ngspice where they are. Sumac reads no start file: pass `-I "$IHP"` on the command line (or `include_dirs` in
  code), or write `.lib "$IHP/cornerHBT.lib" hbt_typ`.
- **A line `pre_osdi ...` or `osdi ...` in a `.control` block** (or `.osdi` in the netlist) loads compiled models in
  ngspice. Here it gives a warning and goes on with exit code 0 when the circuit uses only built-in models (including
  `psp103va`); instantiating a device that needs an unimplemented model still stops with exit code 1.
- **The npn heat themselves**, unless their line says `selft=0`. `v(x1.t)` is the rise in kelvins. **ngspice 47 has
  the heat with the wrong sign in its AC analysis**: 4.27 for the gain at 1 kHz of the amplifier above, where the slope of
  its own DC sweep is 5.87. Compare with `selft=0`, or at frequencies that the heat cannot follow. More is
  [below](#before-comparing-with-ngspice).
- **Diodes with `rsw` (`dpwdnw`, `ddnwpsub` with `xd` above 0, `isolbox`) differ in ngspice 47** in transient and in
  reverse breakdown: ngspice is off by 4 to 70 % of the peak current for every diode with `rsw` in `.tran` (against two
  separate diodes in ngspice itself, which Sumac matches), and gives that sidewall no reverse breakdown (`dpwdnw`
  10 um by 10 um at 11 V reverse carries 4.24 mA here and 0.95 mA there). With a card of your own, give `ns` beside `rsw` before you
  compare: without `ns`, ngspice 47 leaves `rsw` out of the sidewall's current in DC as well (`is=1e-14 jsw=1e-15 rs=10
  rsw=40`, `area=1 pj=4`, 1 V: 36.5 mA whatever `rsw` is; 50.0 mA here, and from two separate diodes there). The kit's
  cards give it.
- **`pnpMPA` and `schottky_nbl1` carry an `area`-squared slip in ngspice 47**: its Gummel-Poon model multiplies the
  base-collector saturation current by `area` twice when a card gives `is` without `ibe` and `ibc`. On `schottky_nbl1`
  with `w=1u l=2u Nx=2 Ny=2` (`area=8` on its inner PNP) the substrate current is eight times too large there (1.08 nA
  instead of 0.136 nA).
- The cards name 1.6 V as the most between collector and emitter of `npn13G2`. No message comes when it is more.
- `cornerDIO.lib` gives a warning about `.ends diodevdd_4kv_mod`. It is a slip in the kit and changes nothing.

**What was compared.** Every working device against ngspice 47 in all deterministic corners, at -40, 27 and 125 C, but
for `sf` and `fs` of the MOSFETs and MOS clamps, which ran at 27 C only: 38 device entries, 306 checks of currents,
slopes, noise, thermal noise, charge and self-heating, on a Mac, none bad ([ihp.md](../tests/kit/ihp.md), and
[ihp_hbt.md](../tests/kit/ihp_hbt.md) for the three-file HBT subset). For 72 of them, those of the PSP 103 devices,
ngspice needs a compiled model, [`psp103.osdi`](#the-model-that-ngspice-needs-for-sg13g2). On a PC with x86-64 Linux,
which had no such file, 232 of the other 234 were made, none bad: for two of the npn that heat themselves, `npn13G2l` in
`hbt_typ` and `npn13G2` in `hbt_bcs`, ngspice finds no solution there. **One limit was widened after a check had
failed.** On that processor six checks of the charge in the 4 kV pad clamps were bad. There a substrate diode moves
6e-23 C, less than a thousandth of an electron, and ngspice itself gives another fourth digit than on the Mac. For this
kit a charge is now measured against at least 1e-8 of the largest one of the device, for the other kits against 1e-9.
Not compared are the sections for mismatch and statistics (`..._mismatch`, `..._stat`, and `mm_ok=1`), and the
comparison does not hold the reverse leakage of the source and drain junctions: currents may differ by 2e-13 A, and a
card with twice the tunneling in these junctions passes as well. `pnpMPA` and `schottky_nbl1` are compared against a
copy of their subcircuit with `areab=1 areac=1` on the inner PNP (putting `dev_a` back on `isc` and `cjc` of
`pnpMPA_mod`) while Sumac runs the published card. The seven diodes without `rsw` (`dantenna`, `dpantenna`,
`schottky_nbl1` and the four pad clamps) are swept into reverse breakdown and agree within 1.2e-6; breakdown is not
compared for `dpwdnw`, `ddnwpsub` and `isolbox`, where ngspice gives the sidewall no breakdown.

**If it stops:**

| Message | What it means |
|---|---|
| `models of type 'pspnqs103va' are not supported (needed for 'sg13g2_lv_nmos_psp_rf' in subcircuit 'sg13_lv_nmos')`, `'r3_cmc'`, `'mosvar'`, `'cap_cmomf'` | `rfmode=1`, or a device of the last column |
| `cannot find 'cornerHBT.lib' (looked in '.')` | the folder: pass `-I "$IHP"` or write `"$IHP/cornerHBT.lib"` |

## Time steps and tolerances

You do not have to know any of this to run a transient. You will want to when you ask how far to trust it.

- **`.tran TSTEP TSTOP [TSTART [TMAX]] [uic]`**. The simulator chooses its own time steps and records every one of them.
  Nothing is put on a grid: TSTEP only limits the steps, which are never longer than TSTEP or a fiftieth of the run,
  whichever is less. TMAX, if you give it, takes the place of that limit. `.tran TSTOP` and `.tran 0 TSTOP` leave TSTEP
  out, and a fiftieth of the run remains. Without TMAX the first step after a corner of a source may be longer, if only a
  longer one gets the current of the source right. Only the longest step bounds what may begin and end unseen between two
  points. So use TMAX to make steps shorter, not to set them free.
- **A run that would not end stops by itself.** Every 200,000 points the simulator looks back at the last 5 million. If
  a step there covered, on average, less than a thousandth of the longest step allowed, and if at this pace the rest of
  the run would take more than 100 million points and more than 8 GB, the run stops with
  [`too many points`](#stops-although-there-is-an-answer) and keeps what it has. With more than 24 signals it looks back
  at the last 1 GB instead. If you ask for ten million steps or more, with TSTEP or TMAX, you get them.
- **`--reltol`**, or `.options reltol=`, is the relative tolerance, 1e-3 unless you say otherwise. It bounds the error
  of a step, not that of the result. 1e-4 to 1e-6 are of use when you want to know whether an answer holds. 1e-2 is no
  "fast mode": it saved 3 to 35 % of the work on nine benchmarks and had up to ten times the error
  ([What it costs](#what-it-costs)). Nor does a looser one buy time: no value may be further than 5 % of its size from
  where the last points said it would be, and a ring oscillator takes the same 4,150 to 4,200 steps at 1e-2 and at 1e-1.
- **`.options method=`**: `trap`, the trapezoidal rule, is the default. `gear` stands for backward differences of second
  order, `trbdf2` for a two-stage method. Neither rings. But the lines between their rows do not hold the charge that
  has flowed, and most of our [known wrong results](#known-limits-and-defects) are theirs.
- **Threads.** By default Sumac takes as many as the circuit can keep busy: one for circuits as small as the examples,
  and never more than eight or than the system grants. The result has the same bits for any number. More than the
  default makes a small circuit slower, because there is not enough to share. A sweep is another matter: by default it
  takes every core there is, one for each step.

### Rows of a transient analysis

The rows are not evenly spaced, and with `method=trap`, the default, there are more of them than the simulator made
steps:

* one at the end of every step, where the circuit was solved;
* where a current jumps at a corner of a source, a second one with what flows just after the corner, one rounding of
  the time later;
* one within a step, where the straight line from one point to the next would miss some of the charge that a source
  has delivered. Where a switch or a comparator jumps, it makes a short pulse of the charge that moves, and the height
  of the pulse has no other meaning: 10 fC in 1e-14 s are 1 A. Only currents that are recorded ask for such rows.

What that means for whoever reads the file:

* **Averages and charges from the file are right.** Draw straight lines between all rows and take the area, as every
  waveform viewer does. The mean currents of 30 sources in eight circuits (converters, pumps, a loop, a reference)
  come out within 0.083 % at the default `reltol` of 1e-3 and within 0.013 % at 1e-4. That holds for a time of 64 steps
  or more, such as a few periods of a switching regulator. Over 10 steps it may be some `reltol` more: 0.8 % for half a
  period of a sine at 1e-3. For a current that is small against what the same source delivered shortly before, put a
  source of 0 V into its branch and read that.
* **Two kinds of averages are less right than that.** A current that conduction turns round within a step: the current
  that a sine gives to a bridge of diodes with a constant load was up to 4.1 % too small in the mean at 1e-3 and 1.8 %
  at 1e-4, and by 1.7 % and 0.4 % in the middle one of 540 bridges. How much it is depends on where the steps happen to
  end. A largest step of a thousandth of the period brings it to 0.2 %, and a [meter](#measure-charge-in-the-netlist)
  helps, which was within 0.7 % at 1e-3. And a power or an rms value of waves, which comes from a product and misses what both
  signals bend between the rows: with a print step as long as the period a sine gives a resistor 2.3 % too little power
  at 1e-3, 0.19 % at 1e-4 and 0.02 % at 1e-5, and with one of a fiftieth 0.26 % at 1e-3. The power of a constant supply
  is as right as its current.
* **A current says the same whatever else you record.** Another current adds rows, but it moves neither the lines nor the
  charge of the first one. Up to version 0.0.5 that was not so: in three separate branches that settle at nearly the same time,
  recording the first one moved the charge of the second one behind its edge by 1.9 % at 1e-2. That holds for the currents
  of sources. A voltage or the current of a coil has on the rows that a current asks for the value of the curve, so it is
  a little nearer to the curve there with that current recorded than without: the rms value of a sine with a
  print step as long as its period comes out 1.17 % too small alone at 1e-3, and 0.92 % with the current of its source.
* **A row within a step is no measurement of that moment.** The current there is as high as the charge needs. In a
  first step after a corner that may be a third of the peak away from what flows.
* **For the value of a signal at a moment use `--points-only`**: a peak current, a delay, two files compared row by row.
  The steps are the same, and every row is one at which the circuit was solved. Averages from such a file are worse, up
  to 5 % off in the same circuits, at 1e-3 and at 1e-4.

Which rows are points is said by `Plot::marks` in Rust, `Plot.marks` in Python and `sumac_result_marks` in C.
`Plot::only_points` in Rust leaves the others out.

A program that steps by hand, with `sumac_sim_propose` and `sumac_sim_commit` or `Simulation` in Python and Rust, sees
the points and no other rows. An average that it forms from them is as far off as one from a file with `--points-only`.
Where that matters, run the analysis as a whole.

### Which tolerance

The default, `reltol=1e-3`, is meant for most circuits. It is not enough for two kinds:

* **Oscillators and filters of coils and capacitors, and crystals.** An oscillation that nothing drives loses some of
  its amplitude to the method. A tank of quality 1e5 is 22 % low after 2000 periods at 1e-3, 0.44 % at 1e-4 and 0.01 %
  at 1e-5. (Its period is right to 25 millionths at 1e-3.) A driven resonator of quality 1e4 reads 26 % low at 1e-3 and
  0.65 % at 1e-4. An LC oscillator with little gain to spare swings 2.4 to 3.7 % too low at 1e-3 and 0.1 % at 1e-4. Use
  `reltol=1e-4` or less, or give `.tran` a largest step of a fiftieth of the period. An oscillator whose transistors
  switch, as a ring, does not need that. Whether an oscillator *starts* no longer hangs on the tolerance: one that grows
  from far below it [is followed](#a-state-that-does-not-last). A crystal oscillator of 10 MHz with a quality of 5000
  grows 1.9 % too slowly at 1e-3 and 1.0 % at 1e-4, and reaches 1.98 V and 2.005 V from peak to peak, where 2.006 V are
  right. With `method=gear` it ends at 1.69 V at 1e-3 and with `trbdf2` at 1.88 V.
* **What conducts for less than a step.** A diode that stores no charge and conducts for 3 % of each period was missed
  altogether at 1e-3 in one circuit and 95 % low in another, and no message says so. At 1e-4 the two were 28 % and 0.3 %
  off. Give a largest step that is shorter than the pulse.

If a number matters, run once more with a tolerance ten times tighter and see whether it stays. From the default that is
1e-4, and that is the step to take. 1e-6 is for small circuits: [some others do not
end](#stops-although-there-is-an-answer) with it, and a PLL of SkyWater gates took 2 times as long at 1e-4 as at the
default, 5 times at 1e-5 and 15 times at 1e-6.

### What keeps the steps short

The time of a transient analysis is its number of steps times what one step costs. So where a run takes too long, ask
first what sets the length of its steps. `--stats FILE` counts it, for each transient analysis:

```text
"accepted":430, ...
"set_by":{"end":5,"longest":389, ... ,"refused":2,"half":5,"look_ahead":0,"error":24,"growth":2,"device":0,"restart":3},
"error_term":{"miss":173,"guard":56,"currents_moved":5,"volts_over":0,"currents_over":5,"break":191,"not_drawn":0}
```

That is an operational amplifier that settles, at the default tolerance. 389 of its 430 steps are as long as they may be.
`set_by` counts every accepted step once, so its numbers add up to `accepted`. Where several things limit a step, the
one that made it shortest counts.

| `set_by` | The step was as long as it was because of | What helps |
|---|---|---|
| `longest` | the longest step allowed: TMAX, or TSTEP, or a fiftieth of the run | a larger TSTEP or TMAX, if [nothing short](#where-to-be-careful) can hide in a longer step. A looser tolerance changes nothing |
| `error` | the error of the step before | see `error_term` below |
| `growth` | the same error, but a step may be 2.5 times as long as the one before it, no more | nothing: the steps are getting longer |
| `refused` | a longer one from the same point that failed | many of them mean that something abrupt happens that no source announces |
| `end`, `half`, `restart` | a corner of a source or the end of the run: a step ends there, the one before it covers half of what was left, and the one after it begins anew | fewer corners. An edge has two, and so has a ramp that a program drives |
| `wave` | a source, such as a sine, that moves on a curve which a longer step would cut | nothing |
| `look_ahead` | the same in an expression that contains `time` | a source with a waveform in its place, whose corners are known |
| `event`, `device`, `jump`, `settling` | a switch or a comparator: the search for the moment at which it changes, the way to its threshold, the jump, and the one step after it | fewer of these changes. A switch that chatters wants hysteresis |
| `held`, `growing` | an oscillation that grows, though no tolerance shows it yet: see [below](#a-state-that-does-not-last) | `.options stability=0`, if you are sure that it is of no interest |

`error_term` says which part of the estimated error was the largest in each of the same steps, whatever set their length:

* `miss`: how far the solution is from where the last points said it would be. At a loose tolerance this is a fixed
  limit: no value may be further than 5 % of its size from there, whatever `reltol` is. So a tolerance looser than 1e-2
  buys no time. A ring oscillator of 31 stages takes 4,148 steps at 1e-2, 4,169 at 3e-2 and 4,195 at 1e-1.
* `guard` and `currents_moved`: how far the last correction of a step moved a voltage, or the current of a source.
* `break`: the current of a source has a bend within the step. An error of that kind falls only as fast as the step
  does, so these steps shrink the most when the tolerance is tightened.
* `volts_over` and `currents_over`: what the method itself leaves out, in the voltages and in the currents of sources.
* `not_drawn`: a step that has no such estimate. That is every step with `method=gear` and `trbdf2`, a jump and the step
  after it, and a first step after a corner if the estimate of its two stages was the larger one.

With mostly `error` at the default tolerance the steps are what the tolerance costs. `reltol=1e-2` then saves what
[the table](#what-it-costs) says, and has the larger error for it.

### What a step costs

The other half is what one step costs. The same file counts the work by its kind. Three numbers decide in a circuit of
a few parts: evaluations of the devices (`evaluations` with their derivatives, `checks` without), matrices that were
factored (`factorizations`) and sets of linear equations that were solved with one of them (`solves`). The last two are
also there by what they were for:

| `solves_for` | What was solved for |
|---|---|
| `ahead` | the guess for the end of a step: where straight lines lead from its beginning |
| `correction` | Newton's correction at a point where the devices were evaluated. In a circuit of straight lines this is the point itself |
| `slope`, `moved` | the slopes at the end of a step, and the movement to the state that has them |
| `third`, `back` | what the trapezoidal rule leaves out, and how much of the movement is taken back for it |
| `estimate` | the error of a step that is not drawn, and of one of two stages |
| `rounding` | what the last digits of the charges do to the currents of sources |
| `after` | what flows just after a corner of a source |

| `factorizations_for` | The matrix was new because of |
|---|---|
| `derivatives` | new derivatives of the devices |
| `length` | another length of the step, or another matrix in between |
| `growth` | the question whether something grows faster than the step can follow; `growth_asked` counts how often it came up |
| `signs` | the search for what changed the signs of the pivots |
| `after` | what flows just after a corner of a source |

`tested` counts the points that were put to the test whether they are a solution, and `passed` those that were; a circuit
of straight lines has none. `kept_slopes` are the steps drawn with the derivatives and the matrix of a point before; a
circuit with a MOSFET of levels 1 to 3 that has a gate oxide has none. `rows_after` and `rows_within` are the rows
written beside those of the points: with what flows just after a corner, and within a step. `question_factorizations`
and `question_solves` are what the questions [about states that do not last](#a-state-that-does-not-last) took, with
complex numbers; they are in none of the others.

### What it costs

Seconds of the analysis alone, without reading the netlist and the kit, on an Intel Core i7-13700KF with Ubuntu 22.04.
Both simulators had one thread, pinned to the same fast core, and ran in turn; the numbers are medians of 5 or 20 runs.
All nine circuits have SkyWater transistors. **The seconds of Sumac are of a build before 0.1.0.** Version 0.1.0 takes
19 to 30 % fewer instructions for the same analyses at the default tolerance and has not raced on this processor; the
errors are its own. The engine has changed a little since, and there are no times of 0.1.2 here. On an Apple M3 Max it
has raced: [see below](#on-apple-silicon). The error is the largest distance from a converged reference, as a part of
the signal's scale. The last two columns are Sumac's time over ngspice's at two other tolerances:

| Circuit | ngspice 47 | Sumac | ratio at 1e-3 | error, ngspice | error, Sumac | ratio at 1e-2 | at 1e-4 |
|---|---|---|---|---|---|---|---|
| ring oscillator, 31 stages | 307 ms | 420 ms | 1.37 | 1.0 % | 0.067 % | 1.19 | 3.82 |
| clocked comparator | 41 ms | 29 ms | 0.71 | 0.48 % | 0.038 % | 0.61 | 1.15 |
| charge pump, 4 stages | 99 ms | 79 ms | 0.80 | 0.48 % | 0.12 % | 0.77 | 0.78 |
| buck converter | 2394 ms | 1871 ms | 0.78 | 0.52 % | 0.010 % | 0.83 | 0.91 |
| switched-capacitor integrator | 195 ms | 123 ms | 0.63 | 0.40 % | 0.13 % | 0.59 | 0.90 |
| charge pump of a PLL | 34 ms | 32 ms | 0.93 | 1.1 % | 0.014 % | 0.76 | 1.42 |
| operational amplifier, a step | 8.0 ms | 6.7 ms | 0.84 | 0.44 % | 0.015 % | 0.81 | 0.87 |
| bandgap reference, start | 8.5 ms | 12.5 ms | 1.48 | 1.9 % | 0.048 % | 1.49 | 1.38 |
| nine separate 4-bit adders, 1,008 transistors | 2252 ms | 3287 ms | 1.46 | 0.41 % | 0.031 % | 1.05 | 3.69 |

The times of the adders are from an earlier race than the others; the two builds took equally long to 3 % when they ran
in turn.

* **A tolerance is a matter of error first and of time second.** Counted in instructions of the analysis, `reltol=1e-2`
  saves 3 to 35 % of the work of the default, least on the operational amplifier and the bandgap reference, and has 1.2 to
  10 times the error. `reltol=1e-4` takes 1.1 to 3.3 times the work and is right to 0.02 % on all nine. On the ring and
  on the adder ngspice's error stays at 1.0 and 0.4 % from 1e-2 to 1e-4, because its longest step decides there. That is
  why it hardly takes longer at a tighter tolerance, and Sumac does.
* **At the same small error Sumac is faster.** `tools/wp.py` tried both simulators at 1e-2, 1e-3 and 1e-4, each with
  the longest step of its own rule and with a quarter of the print step. Where the error must be below 0.1 %, the
  fastest setting of that build of Sumac took 0.19 to 0.79 times as long as the fastest of ngspice on eight of the
  nine, and ngspice does not get there on the charge pump of the PLL. Where 1 % will do, it took 0.56 to 0.81 times as
  long on six, 0.98 times on the ring, 1.18 times on the bandgap reference, and 1.05 times on the adders. Where 3 % will
  do, the ring took 1.19 and the bandgap reference 1.50 times as long.
* **Small power circuits are where ngspice is faster.** Of the first forty in `tests/power`, all but those with VDMOS
  and MOSFETs of levels 1 to 3, both are right on 25 at the default tolerance, 23 of them without a kit. On these 23
  0.1.0 takes 1.7 times ngspice's instructions for the analysis in the mean, and 1.5 times with the start of the
  program: less on two, 1.07 to 1.9 times on fourteen, 2 to 4 times on seven. (Seconds are from the build before: 11 to
  268 ms for 4 to 121 ms on 19 circuits, and seconds on two with transformers that ring.) The numbers of steps are
  mostly close; a transformer that rings takes 1.9 to 2.6 times as many. But for each step Sumac solves its equations
  about eight times and factors a matrix nearly three times, to draw the line between the rows and to know its error,
  where ngspice solves about three times. In a circuit with a handful of parts that is most of the work: a step takes
  1.6 times the instructions of one of ngspice. Two things help. `reltol=1e-2` takes 0.80 of the instructions in the
  mean over 36 of the forty, from 0.38 to 1.00, and 37 are right with it instead of 38. And a small run uses one core,
  so many of them are done soonest next to each other.
* **On circuits that nobody had run before ngspice is faster as well, as a rule.** Nineteen of them, drawn as a designer
  would and mostly with SkyWater and GF180 transistors, ran at the default tolerance in both simulators, one thread
  each, three times in turn on an Apple M3 Max that had other work to do; these are medians of the analysis alone, of
  0.1.0. On thirteen Sumac took 1.7 to 3.6 times as long: a boost 3.6, two LC oscillators and one that is switched on
  late 3.1, 2.8 and 2.0, two PLLs 2.9 and 2.6, two gated ring oscillators 2.6 and 1.9, a crystal oscillator 2.4, a
  converter with current control 2.0, and three runs of SAR converters 1.7 to 1.9. On six, four bucks, a ring oscillator
  and a sigma-delta modulator, it took 0.8 to 1.5 times as long. For ten of the thirteen there is a reference, Sumac at
  1e-6 with a tenth of the longest step. ngspice was wrong on eight of these at the default: the six oscillators made 4
  to 14 % too few periods, a SAR converter gave another code, and in the converter with current control the control
  voltage was half of what it should be. The boost has no such excuse: it is the one with [the
  spikes](#where-to-be-careful).
* **With the default number of threads** only the adders are given more than one of the nine. Their time with that
  number is still to be measured, because the Mac was not quiet enough for it; with two and four threads it is
  [below](#on-apple-silicon). In a build before 0.1.0 rings of 100, 200, 400 and 800 transistors took 0.93, 0.83, 0.68
  and 0.57 of the time of one thread with the default.

### On Apple silicon

Version 0.1.0 and ngspice 47 on an Apple M3 Max with 12 performance and 4 efficiency cores and macOS 26.0, in two
sessions on 28 December 2026. The desktop was in use, and at least 85 % idle in the ten seconds before each group of
runs. The times are those of the analysis alone: medians of three runs, taken in turn. The two clocks do not count quite
the same. ngspice's includes setting up the matrix and the devices, and Sumac's includes writing the raw file.

**One thread each, `reltol=1e-3`, the nine circuits of the table above.** Seven gave steady times in both sessions. On
four of them Sumac took 0.62 to 0.80 times as long as ngspice: the comparator, the buck converter, the charge pump of 4
stages and that of the PLL. On the start of the bandgap reference it took 0.95 times as long. That is half a
millisecond, and the two clocks may differ by as much in what they count. On the ring oscillator it took 1.22 to 1.24
times as long, and on the adders 1.48 to 1.49 times. The operational amplifier and the integrator varied by more than
5 % in one session each and are left out. The error against the converged reference was 0.01 to 0.12 % for Sumac on the
seven, and 0.41 to 1.9 % for ngspice. At `reltol=1e-4` each took less time on four of eight, Sumac on the bandgap
reference again without a clear win, and Sumac took 3.5 times as long on the ring and 3.8 times on the adders.

**The thirteen slow circuits from above, timed again.** ngspice was faster on all of them: Sumac took 1.68 to 3.61
times as long. On the six oscillators among them ngspice's period was 4.2 to 15.8 % too long at this tolerance, and
Sumac's was right to 0.03 %. Three SAR converters could be checked only against Sumac's own tighter run, because
ngspice [stops at tight settings](#before-comparing-with-ngspice). Two PLLs and the boost have no reference, as our own
tighter run did not end within 40 s: only their times are compared. The boost is the slowest of the thirteen, and its
result is wrong: the current of its driver's supply shows spikes of 3,775 A where ngspice has 0.57 A, with exit code 0
([where to be careful](#where-to-be-careful)).

**More threads.** The adders ran 1.40 times as fast on two threads and 1.73 times as fast on four as on one, with the
same bits in the result. Nothing but ideal sources ties the nine to each other, which suits threads. Rings of 100 to 800
transistors gained 1.27 to 1.73 times with four. ngspice can use several threads as well. We timed it with one only, so
this is no comparison of the two. In trial runs on a busy Mac, which do not count as measurements, ngspice was ahead on
the adders with four threads each: about 1.3 s against 2.0 s.

**Many runs at once.** Four Sumac processes side by side finished 3.81 times as many runs per minute as one, on a
circuit of one resistor and one capacitor. That says more about the machine than about Sumac, and ngspice was not
tried. A single `.step` run with four workers gained 2.01 times in the first session and was too uneven in the second to
count. For eight workers and more the desktop was never quiet enough, so there are no numbers.

[The report](apple-silicon.md) has every time, what was left out and why, and the command that repeats it.

### A state that does not last

An oscillator at rest satisfies all equations, and so does a latch at its balance. The smallest disturbance ends it.
Sumac asks whether small deviations grow, at the operating point of `.op`, `.ac` and `.noise` and at the start of
`.tran`, and says so in a line. (Where a solution was put aside because a resistor is negative there, nobody asks about
it.)

```text
note: the operating point is not stable: v(m1) would oscillate at 10.03 MHz and grow by e in 73.6 us (also v(out0), v(out)).
warning: ac: this analysis describes a state that does not last: v(m1) would oscillate at 10.03 MHz and grow by e in 73.6 us.
note: t = 0: the state is not stable: v(m1) would oscillate at 10.03 MHz and grow by e in 73.6 us. Steps are held to 3.26 ns to follow it. A circuit that nothing disturbs stays at rest: give it a kick.
```

The node is the one that would move most, the frequency is the one at which the oscillation starts (at full swing it may
be another one), and the time is the one in which it grows by a factor of 2.7. What it means depends on what you have
drawn:

- **You wanted an oscillator.** This says that it starts, and how fast. From a microvolt to a volt it takes 14 of
  these times. Without the line there is not enough gain. In `.tran` it starts only if something disturbs it: let the
  supply come up with a `pwl` or `pulse`, or add a small one, `ikick 0 in pulse(0 1n 0 1n 1n 10n 1)`. With nothing of
  the kind the waveform is a straight line at the balance, and that is the exact solution.
- **You wanted an amplifier, a regulator or a reference.** It oscillates or runs away, and the small-signal results
  belong to a state that the circuit leaves. If a frequency is named, look for the loop through the named nodes: it lacks
  phase margin there. If the line says `would run away`, the feedback is positive at direct current: the inputs of an
  amplifier may be swapped. A bandgap reference with that mistake can have an operating point at 1.245 V, as good as the
  right one, and the line says `v(vref) would run away, growing by e in 129 ns`.
- **You wanted a latch, a comparator or a trigger.** The operating point is the balance between its two sides. That is
  where metastability begins, and the time is its time constant. Set a side with `.nodeset`, or with `.ic` for `.tran`.

A transient analysis goes on asking, for at most 5 % of its work, and at least four times in a run and once at its end.
While an oscillation grows, or a sharp resonance is about to, the steps are short enough to take away no more than 2 %
of its growth, however small it is. Then a line says

```text
note: t = 6.28 us: an oscillation at 40.04 MHz begins to grow at v(a). Steps are held to 722 ps to follow it.
note: t = 5.62 us: a resonance at 40.04 MHz at v(a) is losing its damping. Steps are held to 1.00 ns to keep what is left of it.
note: t = 5.00 ms: the run ends in a state that is not stable: v(xa.nz) would oscillate at 6.844 MHz and grow by e in 860 ns. Its steps of up to 54.1 us cannot show that. Give .tran a longest step of 4.87 ns and a later end.
```

The second is no fault. A resonance whose damping goes down may begin to grow later, and what is left of the last
disturbance is what it will grow from. Following costs steps: 30 for each period of the crystal oscillator above, in all
1.3 million for 3 ms. The third says that the flat line which you see is not what the circuit would do. If you know that
an oscillation does not matter, `.options stability=0` asks nothing and follows nothing.

| `.options stability=` | |
|---|---|
| 0 | never ask |
| 1 | the default: a question may take 400 factorizations of the matrix. Most take 30 to 60 |
| 2 | 20,000 of them. `.op` then also says if there was no answer |

What the lines do not promise:

- **No line is no proof.** In 19,200 random circuits whose natural frequencies are known exactly no growing one was
  overlooked, but it is not excluded. Where one was counted and not found, `.op`, `.ac` and `.noise` say nothing unless
  `stability=2`. So they do where the work was not enough, as with a hundred LC sections in a row, and nothing that
  grows was found until then. `.tran` warns then: `whether an oscillation grows here was not decided`. Take a largest
  step of a thirtieth of the shortest period that matters.
- A large capacitance that belongs to a device, as the junction of a diode with `cjo=10u`, may hide what is fast in a
  part that hardly anything ties to ground. `.tran` then names the frequency up to which it has looked: `whether an
  oscillation faster than 1.59 GHz grows here was not looked at`. Capacitors with a fixed value hide nothing, whatever
  their size.
- A `.dc` sweep does not ask. Nor does anybody say whether a stable operating point is the one that you mean: a circuit
  may have several.
- What grows by less than 10 % until the end of a transient analysis is not mentioned there.
- An oscillation without a sharp resonance, as that of an RC oscillator whose gain comes up slowly, is noticed at the
  next question only, up to a fifth of the run later, and what was left to grow from may be gone by then. One that lives
  only at the peaks of a signal, as in an emitter follower that drives a cable, may fall between two questions, and
  nothing says so. Take a longest step of a thirtieth of its period.
- A resistor with a value of its own for `.ac` (`ac=`) counts with its ordinary one: the question is about the circuit,
  not about the analysis.

In C, `sumac_sim_stability` and `sumac_sim_growing` answer the question for any state of a simulation that is stepped
by hand, in Python `Simulation.stability()`. The lines are among the warnings in both: of a run, of `simulate()` with its
sweep or its `.control` block, where the same line comes once, and of a simulation that is stepped. `--json` does not
have the notes; they go to standard error. `--stats` counts the questions (`questions`, and `short_questions` about
resonances that are watched) and the steps that were shorter for their sake (`limited_steps`).

## Known limits and defects

This is the section to read before you believe a waveform. It holds for the version that this manual belongs to.

The record: [`tests/families/expected.txt`](../tests/families/expected.txt) lists 1,798 cases from 72 families of small
circuits. 1,716 come out right, 28 stop with a message and 54 give a wrong result with exit code 0. As a rule, right
means within 20 times `reltol`, which is 2 % at the default tolerance, of a closed form, of the circuit's own equation
or of ngspice at tight tolerances. The circuits were collected because one simulator or another failed on them, so the
share says nothing about yours. The kinds do.

38 of the wrong ones use `method=gear` or `method=trbdf2`, which you have to ask for, and are right with the default
method. That leaves 16. Of the 54, 18 warn of something, as a rule that a node jumps, but no warning says that the
result is wrong. Of the 16 only 2 do.

The count leaves out what was found by other means: [steep clamps](#where-to-be-careful) in a DC sweep or with up to
some 40 femtofarads, and switches whose control barely passes the threshold.

**Wrong in 0.1.1, mended since:** a steep clamp in a behavioral source with its bias in the same expression could stay
at 400 V after the current into it had gone, where 1.6 mV is right, with exit code 0. It took `method=gear` or `trbdf2`,
or a charge beside it whose expression contains `time`. Of 1,000 random clamps of that kind 133, 89 and 146 stayed up in
0.1.1 at 1e-3, and none does now, at 1e-3 or at 1e-4. [One point of a DC sweep](#where-to-be-careful) can still be wrong
so.

**Wrong in 0.1.1, half mended since:** when the current into a steep clamp falls, its node could jump to as much as
1e77 V and stay there, with exit code 0. We saw it with the default method and clamps written as behavioral sources,
mostly 3 to 100 times as steep as a diode, as `exp((v(1)-400)/0.26m)` is, but in 1 of 150 random ones as steep as a diode.
Of 21 variants of one such circuit 6 did so at 1e-2, 2 at 1e-3 and none at 1e-4. That jump is gone. What is left is
[a start about 10 % too low](#where-to-be-careful) in the same circuits.

### Would you notice?

Run the deck a second time, with a tenth of the tolerance (`--reltol 1e-4`) and a tenth of the longest step (TMAX, the
fourth number of `.tran`), and lay the two plots on top of one another. That is a good habit and no proof. On the 54
wrong cases of our own list the second plot moves away from the first by more than 20 times `reltol` in 46. In the other
8 the two agree, and both are wrong. A second run at a hundredth and a fiftieth shows one more of them. (1e-4 is the
step to take. At 1e-6 [some circuits do not end](#stops-although-there-is-an-answer).)

Nor are settings a cure. This many of these cases come out right with

| Setting | of the 16 with the default method | of the 38 with `gear` and `trbdf2` |
|---|---|---|
| a tenth, a hundredth, a thousandth of `reltol` | 4, 6, 8 | 11, 21, 20 |
| a tenth, a fiftieth of the longest step | 14, 16 | 7, 13 |
| a tenth of both | 16 | 17 |
| a hundredth of `reltol` and a fiftieth of the longest step | 16 | 25 |
| the default method | | 38 |

So the longest step is the better cure of the two, and it pays to know which kind of trouble you are in.

### Where to be careful

| What you read | Where | How far off | What helps, and what does not |
|---|---|---|---|
| **Charge, energy, efficiency** from the rows of a file made with `method=gear`, `method=trbdf2` or `--points-only`. (With the default method and all rows they are right, [but for two kinds of averages](#rows-of-a-transient-analysis).) | sources that drive capacitors through fast edges: charge pumps, gate drivers, switched capacitors, logic supplies | with `gear` and `trbdf2` 15 to 42 % for one period of a diode doubler with 10 ns edges, up to three times the charge if its clock jumps, 18 to 24 % in a loop of nothing but a source and capacitors; with `--points-only` up to 5 % | the default method and all rows, or [a meter in the netlist](#measure-charge-in-the-netlist) |
| **The current of a gate driver's supply in a synchronous boost of SkyWater 5 V transistors. A wrong waveform with exit code 0, which Sumac does not refuse yet** | a wide `pfet_g5v0d10v5` turns on while its body diode carries the current of a coil, as at the end of the dead time. Its areas are on the card, and that does not help | spikes of thousands of amperes: `i(vdrv)` of one boost went from -3,775 to 1,093 A, where ngspice 47 has 0.57 A at most, and its output jumped by 0.12 V between two rows. Of 40 random variants 21 had such spikes, up to 29,000 A. All of the 21, and none of the other 19, had two warnings: `v(e) jumps`, and `its charge is not held there`. Means over whole periods are right: output and input within 0.15 % of ngspice 47. [Such a run is slow, or has no end](#stops-although-there-is-an-answer) | 50 to 100 pF from the switched node to ground, and from the output as well: with 50 pF and with 100 pF none of the 40 had a spike. No tolerance helps: at 1e-4 the spikes are as high |
| **A clamp that has let go, in a DC sweep. One point can stay where the clamp held it, with exit code 0 and no warning.** | a steep clamp in a behavioral source whose expression also holds a large bias: `I = 10 + 1e-9*(exp(min((v(1)-400)/0.0259,700))-1)`, with `.dc I1 5m -1m -1m` for the current into it. A transient analysis of it is right | 400.28 V at the point with 0 A, where 1.6 mV is right, at 1e-2 and 1e-3. ngspice 47 has 400.33 V and is wrong as well | `--reltol 1e-4`, or the bias in a source of its own: the sweep was right with either |
| **A clamp much steeper than a diode at a node with up to some 40 femtofarads. It can let go late, with exit code 0 and no warning.** | a behavioral clamp at 12 V with a factor of e for every 0.12 mV, and a current that is taken away from it within nanoseconds; a clamp 10 to 200 times as steep as a diode with up to 40 fF | it lets go about half a nanosecond late, and the error is large at that moment: 12 V with 1 fF at the end of a ramp of 2.3 ns where -505 V is right. A microsecond later the node was within 7 V. Of 400 random clamps of that kind 98 were more than 10 V off at some instant around the release at 1e-3, 19 at 1e-4. ngspice 47 was so in 280 at 1e-3. Some such circuits stop instead, with `too many points at t = ...` | `--reltol 1e-4`, which was right on the circuit above and on the one that stops, but not on all |
| **A node behind a very steep clamp, with a capacitor. It can start about 10 % too low, with exit code 0 and no warning.** | a behavioral clamp 10 to 100 times as steep as a diode lets go at a corner of a current source, with about 1 pF at its node: `I = 0.1 + 1e-9*(exp(min((v(1)-400)/0.26m,700))-1)`. In the default and with `--preset fast` | the first row behind the corner has 362 V where 400 V are right, and the node runs down from there, so the error lasts until the clamp conducts again. Of 21 variants of one circuit 15 did so at 1e-2, 9 at 1e-3 and none at 1e-4; with `fast` 14, 6 and none. Clamps as steep as a diode are rarely hit: 3 of 200 at 1e-2, and 4 with `fast`. ngspice 47 was more than 8 V off in 10 of the 21 at 1e-3, by up to 294 V. One of some 4,800 random clamps near this one went to -790 V at 1e-2 | `--reltol 1e-4`: all 21 were right. A tenth of the longest step did not help, a fiftieth did |
| **What flows for less than a step**: the tip of a rectifier's current, shoot-through, the peak of a tunnel diode | no charge is stored where it flows, and the voltage passes through its band between two rows | 41 to 73 % of the tunnel diode's peak, and up to 23 % of its charge. A diode that conducts for 3 % of each period was missed altogether at 1e-3, and 28 % off at 1e-4 | a longest step that is shorter than the pulse. A tolerance alone is no cure |
| **The small current that a diode still carries** between two edges of a clock | charge pumps and doublers of diodes, at the default tolerance | at 1e-3 in 20 of 600 random pumps, and in 200 of 5,998, it is off by more than our own limit, which is a quarter of itself and 2 % of the mean current of the source; at the worst of the 600 by 7 times that. At 1e-4 in none of the 600, by the same limit. (Version 0.0.5 has 18 of the 600 and 193 of the 5,998. ngspice 47 is outside the limit at 1e-3 in 413 of the 600) | `--reltol 1e-4`. A longest step of a tenth of the print step still left 5 of the 600 |
| **An oscillator whose bias comes up late** | a bias that rises over a few steps of many periods each. Sumac asks at once what grows where an independent source of the netlist gets to where it stays, and then 60 of 60 random LC oscillators with two bipolar transistors swing. It does not notice that moment with a B source that has `time` in it, nor when five other sources have come to rest before | the oscillator can stay a flat line, with exit code 0: of the same 60 at 1e-3, 11 swing with the B source, and 12 behind five other sources. Version 0.0.5 has the same 11 and 12 | a longest step of a twentieth of a period: all 60 swing in both cases |
| **An oscillator that is switched on in bursts** | a bias that comes and goes over steps of many periods | of the same 60 with a bias that is on for a third of the run 55 were flat lines in both bursts. In bursts of a fifteenth of the run 8 were flat | a longest step of a twentieth of a period: all 60 swing |
| **What a device does and takes back** within one step | a comparator or an expression with a comparison that passes its threshold twice before the step ends | of 32 changes in one circuit 28 happened at 1e-3 and 20 at 1e-5, and what they drive ended 30 % and 14 % too low | a longest step that is shorter than the pulse. No tolerance helps |
| **A switch whose control barely passes its threshold.** An S or W switch can miss it, without a message | the control rises above the threshold by less than about half a percent of it and falls again, all within one step, as the top of a sine does | with a threshold of 1 V at 1e-3, of 20 sines of 50 Hz the switch missed 14 that rose 0.1 % above it, 5 at 0.3 %, 3 at 0.5 % and none at 1 %. ngspice 47 missed 16, 5, 2 and none | `--reltol 1e-5`, with which none was missed, or a longest step of a hundredth of the period. At 1e-4 9 were missed at 0.1 % and 2 at 0.3 % |
| **The line behind the first row after a corner** | a diode or a clamp takes over within microseconds after a corner of a source, and nothing stores charge | the rows are right, but the line from one to the next is off by 73 to 79 % of the swing at 1e-2 and 1e-3 and by 41 % at 1e-4 | a tenth of the longest step, or `--reltol 1e-5` |
| **An oscillation that has to grow** | nothing disturbs the circuit; or its gain comes up slowly and it has no sharp resonance; or a [warning](#a-state-that-does-not-last) says that it was not decided whether something grows | it stays at rest. In the first case a note says so, in the second one does if the circuit is still like that at the end | a kick when it is awake, or a longest step of a thirtieth of the period |
| **The time at which an oscillator starts** | it grows from a residue below `vntol`, 1 uV | up to 9 % early in a Colpitts oscillator with the kit's npn, or 55 ns: its swing passed 0.1 V at 541, 547 and 560 ns at 1e-3, 1e-4 and 1e-6, where 587 to 598 ns are right. (ngspice 47 had 810 ns at 1e-3 and 772 ns at 1e-6) | a longest step of 5 ps, a hundredth of the print step: 587, 598 and 595 ns. A tighter tolerance hardly helps |
| **The ringing of a tank that nothing drives**, after hundreds of periods | an LC tank, a crystal after a kick | the period is right to 0.002 %, but at 1e-3 the amplitude is 1 % low after 100 periods, 22 % after 2,000, and nothing is left after 3,900 | `--reltol 1e-4`, or a longest step of a fiftieth of the period |
| **The ringing of a coil with a transistor or a diode**, which nothing drives. It dies much too early, without a message | the capacitance of the tank is a drain or a junction, which bends with the voltage | 1 uH at the drain of a 3.3 V MOSFET of SG13G2, period 1.9 ns: at 1e-3 0.56 V peak to peak are left after 100 periods and nothing after 140, where 4.15 and 3.25 V are right. ngspice 47 has 4.66 and 3.84 V. With a diode 2.03 and 0.76 V instead of 2.44 and 1.39 V | `--reltol 1e-4` (4.03 and 3.06 V), or a longest step of a fortieth of the period |
| **Which of two comparators acts first** | both watch one node without any capacitance, which jumps past both thresholds in no time, and the first one would take their input away from the second | the second one acts as well: always with thresholds 10 % apart or less, in 8 of 12 cases with 30 % | [10 pF at that node](#give-a-bare-node-its-capacitance). No tolerance helps |
| **Charge balance with MOSFETs of levels 1 to 3** | switched capacitors, sample and hold | the gate [pumps charge](#the-gate-of-level-1-moves-charge-that-no-transistor-moves). A node that such a gate alone holds by its charge has a level that is a convention, and a warning says so | BSIM3 or BSIM4. No tolerance helps, because the model is like that |
| **The droop of a held voltage beside milliohms** | milliohms join the very capacitors that hold it, and the leak is less than five times one last digit of the voltage, 2.2e-16 of it, across that resistance. No warning | of 38 random chains with 0.17 to 9.5 milliohm the 12 with more leak are right within 0.4 %; of the 26 others 5 are 4 to 15 % off and 6 do not droop at all, all eleven with more than a milliohm. 260 pF at 30 V with 1.5 milliohm lost 1.7e-11 A and drooped by 4.10 V in place of 3.74 V, and at 1500 V with 2.4 milliohm 3.6e-12 A moved nothing. ngspice 47 has the first 6 % and the second 80 % too large | leave the resistance out: then all eleven are right within 1e-4. With 1 ohm in its place two were still 6 and 16 % off. No tolerance and no shorter step helps |
| **What lies between two events** that are closer than 5e-12 of the time since 0 s | two edges or switches 1 fs apart after 1 ms | they come out 4.9 fs apart | a tenth of the longest step |

A switch or a comparator acts within a picosecond after its control has passed the threshold: 0.7 to 1.0 ps late with
controls of 100 V/s to 1 MV/s. One without hysteresis in a loop chatters, as an ideal one must: a sigma-delta modulator
without a clock wrote 2,300 to 35,000 rows for each microsecond. Ctrl-C ends that. 10 mV of hysteresis made the rows 65
to 100 times fewer. An RC of 100 ns behind the comparator made them ten times fewer in one of two loops, one of 10 ns
did not help, and with one of 1 ns the run did not end in 100 seconds.

**A step in a supply current where an output passes the rail** belongs to the model, not to the solver. The output of a
fast inverter overshoots the supply, or undershoots ground, through the gate capacitance and comes back. As it passes
the rail, drain and source of the transistor there change places. BSIM4 counts its voltages from the one that acts as
the source, and what depends on them, above all the threshold and the charge of the body, is not symmetric. The charges
meet at 0 V and their slopes do not, so the current jumps. In an inverter of `pfet_01v8` 2/0.15 and `nfet_01v8` 1/0.15
with 10 fF and edges of 40 ps, `i(vdd)` goes from 26.6 to 38.1 uA in no time at all, where its peak is 433 uA. Half of
the step is gone after 25 fs, when the resistors that the SkyWater card has in the body have carried the charge over.
Without them (`rbodymod=0`) 0.7 uA is all that shows. ngspice 47 has the same step within 0.5 %, if it is made to take
steps of 1 fs with `method=gear`. A real transistor is the same from both ends and has no such step. For you it means:

* You see it with `--reltol 1e-4` or tighter, or with short steps. At the default the lines between the rows pass it by.
* Two runs that put it 1e-21 s apart differ there by its whole height, 2.7 % of the peak in this circuit, and
  **no shorter step makes that less**. Compare such runs by peak, charge and delay: with longest steps from 4 ps to
  0.125 ps at `reltol=1e-6` the peak stayed within 0.0001 % and the charge within 0.00001 %.
* At `reltol=1e-6` and with long steps the warning `v(in) jumps` can appear at that moment, although `v(in)` hangs on a
  source. It is the current that jumps, and the results were right.

**Resistors with less than 0 ohms.** The equation of a kit for a resistor is made for some volts. That of `res_xhigh_po`
in the SkyWater kit turns negative at several hundred, so the equations of a circuit can have a second solution, exact and
nonsense, such as -699 V in a bias generator with a 3.3 V supply. Sumac puts such a solution aside and searches again. If
it finds no other, a warning names the resistors: do not use the result then. It cannot judge a circuit in which a
resistor with an equation has less than 0 ohms at 0 V already, as a negative resistance that is meant. There
the first solution counts, without a word.

### The gate of level 1 moves charge that no transistor moves

This model gives the gate three capacitances (J. E. Meyer's) that are not the derivatives of a charge. Sumac integrates
them as they are defined, along the path of the simulation. A cycle of voltages can then leave charge moved between
terminals. A 10 um / 1 um switch with 20 nm oxide that samples 1 V and 2 V in turn on 1 pF moves 19.2 fC per two clock
periods from the body into the clock source: 9.6 nA at 1 MHz through an insulator.

| `reltol` | Sumac | ngspice 47 |
|---|---|---|
| 1e-3, the default | 19.23 fC | 22.9 fC |
| 1e-4 | 19.23 fC | not measured |
| 1e-5 | 19.23 fC | 19.24 fC |

With a constant input nothing is moved (below 0.001 fC). The same holds where source and body stay where they are: a
gate that went up and down a hundred times kept all but 6e-6 of the charge of a cycle at the default tolerance. For
switched-capacitor circuits use BSIM3 or BSIM4, whose gates have charges.

### Power converters

`tests/power` has 50 converters, rectifiers and charge pumps as designers draw them. What is judged are means over
the last whole periods: the output, the current of the supply, a crest where that is what counts. They must be within 10
times `reltol` of a reference with short steps.

| `reltol` | Right | Wrong | Stops |
|---|---|---|---|
| 1e-3, the default | 48 | 1 | 1 |
| 1e-4 | 49 | 0 | 1 |
| 1e-5 | 46 | 3 | 1 |

- The one that is wrong at 1e-3 is a charge pump of six SkyWater transistors, `doubler-cross-sky5v`. Its supply gives
  1.7 % less than at 1e-4 and its output is 0.2 % low: every period adds its error to the last.
- The three at 1e-5 have the current of their supply 0.014 to 0.028 % off, and all voltages right: `flyback-mains`,
  `phase-shifted-bridge` and `dickson-sky5v`. A tolerance below 1e-4 buys little in such a circuit.
- `boost-nor-latch` stops at every tolerance, at 0 s. [The section on stops](#stops-although-there-is-an-answer) says
  why and what helps.

Seven of them have [power MOSFETs](#power-mosfets-vdmos) for switches: bucks, a boost, a half bridge, a flyback, a load
switch and a double pulse at 400 V and 20 A, in which a body diode recovers. They are right at all three tolerances.

**Two grounds.** The far side of an isolated converter needs some way to ground: a resistor of up to a megohm, and best
10 pF beside it, less than most transformers have between their windings. A flyback had 7.545 to 7.547 V at its output
whether 1 ohm or 1 gigohm lay between its grounds, at 1e-3, 1e-4 and 1e-6. Other circuits stop on the way without the 10
pF, as a rule with 10 megohms or more. Tied by something else, it may stop at 0 s. [Both are among the known
stops](#stops-although-there-is-an-answer).

**Notes about resonances.** A converter is another circuit after every edge of its switches. Of the 50 none gets a
note or a warning about [a state that does not last](#a-state-that-does-not-last), at 1e-3 or at 1e-4.

### Where noise is off

Without a current a transistor is a resistor. Its noise should be `4kT` times its conductance, and as a closed switch
it should leave `sqrt(kT/C)` on a capacitor, whatever its size: 64.4 uV on 1 pF at 27 C. In weak inversion, with a
voltage across it, it should have the shot noise of its current, `2qI`. The models come near that, each in its own way.
Sumac computes what they say, without a message. The numbers are for the noise power; the voltage is off by the square
root of that.

| Where | Noise power, compared with what it should be |
|---|---|
| BSIM4 with `tnoimod=1`, closed switch | `Vdsat/(Vdsat+delta)`. `.save @m1[vdsat]` records the first, `delta` is in the card. We asked every BSIM4 transistor of the SkyWater kit, in five corners from -40 to 125 C. Fully on it is 0.93 to 1.00 for `pfet_01v8_lvt`, 0.86 to 0.99 for the RF ones and 0.94 to 1.00 for all others. Below the threshold it is less, down to a quarter, and to a sixth in one of the 20 V transistors |
| BSIM4 with `tnoimod=0`, closed switch | 0.83 to 1.31 for the transistors of GF180MCU, all of which have such cards, and 0.57 to 0.98 for `nfet_10v0_asym` (-40 to 125 C, gate at 30 % of the supply or more). The model takes the noise from the charge of the channel and not from its conductance. On 1 pF, 10 um wide and as short as they come, they leave 0.74 to 1.21 of `kT/C`. ngspice has the same numbers, and the foundry's own HSPICE curves follow from the same formula |
| BSIM4 with `tnoimod=1`, weak inversion | It depends on `rnoia` in the card. In the typical corner of the kit at 27 C, for lengths of 1 and 8 um and 5 nA or less, it is 1.9 to 2.6 for `nfet_01v8` and `nfet_01v8_lvt`, 0.7 to 2.2 for `nfet_g5v0d10v5`, 0.8 to 1.6 for the 1.8 V p-channel ones and 0.6 to 0.7 for `pfet_g5v0d10v5` |
| BSIM3, closed switch | 0.17 to 1.7 when it is fully on, for the five transistors of the kit with such cards: `special_nfet_latch`, `special_nfet_pass`, `special_nfet_pass_flash`, `special_pfet_latch`, `special_pfet_pass`. ngspice has the same numbers |
| BSIM3, below the threshold | **Up to many thousand times too much.** An open `special_nfet_pass` leaves 9 mV on 1 pF and 165 mV on 5 fF, where `sqrt(kT/C)` is 64 uV and 0.9 mV. The model takes the noise from a charge there that has little to do with its current. ngspice has the same numbers |
| BSIM3 and BSIM4, currents into the body by impact ionization (`isub`) and by leakage under the gate (`igidl`, `igisl`) | None of their shot noise, as in ngspice. An `nfet_g5v0d10v5` 1/0.5 with 5 V at its drain and 2 V at its gate sends 6.6 uA into its body, with 0.10 pA per root of a hertz where `2qI` is 1.45 pA. At its drain that is 15 % of the power, and 0.1 % with 3.3 V and 1.5 V |
| Bipolar transistor, saturated, as a closed switch | 0.69 to 1.17 with the cards of the kit, because the emission coefficients `nf` and `nr` are not 1 there. VBIC: 0.83 to 1.03 with the cards of our tests, for the same reason and where the collector is flooded (`gamm`). With both at 1 it is right |

Two more limits have nothing to do with the bias:

- **A resonance can hide between the points of the sweep.** It is found by its flanks. If they make less than 1 % of the
  noise power at the frequencies around it, it can be missed in the totals. In a trial over eight decades that hid up to
  2.5 % of the total voltage at a quality factor of 1000, and up to 60 % at 100,000. More points find it.
- **The two ends of a long closed switch are not quite alike** at frequencies at which the channel itself is a
  capacitor, because the capacitances of BSIM4 4.5 are not. A `pfet_g5v0d10v5` 5/20 at -1.25 V leaves 60.7 uV on 1 pF at
  one end and 59.8 uV at the other, and `.ac` differs in the same way.

### Measure charge in the netlist

With the default method the straight lines between all rows of a source's current have the area of the charge that it
has delivered, and you can add them up. Four things take that away: `method=gear` and `method=trbdf2`, `--points-only`,
a current that is small against what the same source delivered shortly before, and one that conduction turns round within
a step. The charges inside the simulator are right all the same. So let the simulator add them up:

```text
* v(q) in volts is the charge that vdd has delivered, in nanocoulombs
f1 q 0 vdd 1
cq q 0 1n
.ic v(q)=0
```

`f1` copies the current of `vdd` into a capacitor of 1 nF, and `.ic` empties it at the start. (Without `.ic` [a
rule](#what-direct-current-leaves-open) decides what is in it, and a warning says so.) A diode doubler (`is=1e-9`) with
1 nF and 10 nF on a 5 V clock, `pulse(0 5 5u 10n 10n 4.99u 10u)`, draws 24.21 nC in `.tran 1u 85u`:

| `reltol` | all rows of i(vdd) | with `--points-only` | with `method=gear` | with `method=trbdf2` | the meter |
|---|---|---|---|---|---|
| 1e-2 | 24.39 nC | 34.23 nC | 25.88 nC | 27.37 nC | 24.21 nC |
| 1e-3 | 24.23 nC | 24.37 nC | 24.77 nC | 25.68 nC | 24.21 nC |
| 1e-4 | 24.21 nC | 24.27 nC | 24.15 nC | 24.28 nC | 24.21 nC |

The meter is right to 0.1 % at each of these tolerances, also with `trbdf2`. With `gear` it is 0.4 % off at 1e-2 and 0.2
% at 1e-3. Energy works the same way, with the power in place of the current:

```text
b1 0 e i={-v(vdd)*i(vdd)}
ce e 0 1u
.ic v(e)=0
```

Then `v(e)` is the energy in microjoules. [`examples/buck.cir`](../examples/buck.cir) measures its efficiency this way.

### Give a bare node its capacitance

Many circuits are more ideal than anything that was ever soldered: nodes without capacitance, sources that jump,
comparators without delay. The engine crosses a jump in no time, along the way that a vanishing capacitance at every
node would take, and that need not be what the real parts do. The warning `v(sw) jumps at t = ...: no capacitance there
is large enough to slow it down` points at such nodes. It appears once in a run, for the first jump; `--stats` counts
them all (`jumps`), together with charges that a jump did not hold (`unheld`), changes of state whose moment was not
found (`events_not_located`) and first steps that may have passed over something (`blind_first_steps`).

**Do not read the peak of a source's current in a run that says** `v(e) moves by ... tolerances while the jump at t =
... s lasts: its charge is not held there`. A capacitor or a device has then been charged in the time that a jump takes,
1e-17 s or so, and the rows around it show that charge as a current: any number of amperes for next to no time, in the
file of `--points-only` as well. The averages over whole periods are right. In a synchronous boost converter of
SkyWater's 5 V transistors, one of which turns on while its body diode carries the coil's current, the supply of the
gate drivers showed 3,775 A at the default tolerance, where ngspice 47 has 0.57 A. The warning comes once, for the first
of them; `unheld` in `--stats` says how many there were. The cure is a capacitance where the real circuit has one: with
100 pF each from the switching node and from the output to ground, less than 0.1 pF for each 10 um of transistor, the
same run showed 0.45 A and took a quarter of the time.

With `uic` the row at 0 s is the state just after the given voltages and the sources have met. Every source has its
value, and nodes that only capacitors join keep their charge together. Where the sources leave no way to keep a charge, as a
controlled voltage source across capacitors whose given voltages contradict it, the charge moves in no time through
whatever conducts, and the run says so: `v(4) moves by ... tolerances while the jump at t = 0e0 s lasts: its charge is not
held there`. The number can be very large, as the node does go that far while the charge passes a resistor. A
charge that leaks away within 1e-18 s is told in the same words. Up to 0.0.5 such a start could give a row at 0 s
of 1e12 V, and later rows that were wrong by 40 % of the signal, with exit code 0: at `reltol` 1e-3, 14 of 182 random linear
networks, most of them with a controlled source, began more than 1 % off. Now none does, and the farthest is off by 7e-7 of its
largest voltage. Of 265 others with several sources and faster parts 264 began within 6e-4. In the last one a node of 0.15 pF at 4
milliohm began 39 % off and was right after 2e-15 s: no crossing shorter than 8e-15 s had an end there. The warning named it.

Two things to know about a charge that a source forces:

- **A diode beside it makes the row at 0 s rough.** In circuits that we made for it the row was up to 0.1 V off where the diode
  carries the charge, and a diode without `bv` can be left at a megavolt for some 1e-16 s, because nothing in its card
  forbids that. From 1e-12 s on all of 320 runs were within 0.4 % of their largest voltage. The warning is there in each case.
- **A source that steps later can force charge as well**, for instance `v={(time>10n)?2:0}` in series with a follower across a
  capacitor. The voltage of the impulse, 2.6e12 V there, is in the rows of that instant. `reltol` is relative to the largest
  value that a node has had, so it asks next to nothing of that node from then on; the capacitors and coils around it keep
  theirs. A ring that a pulse set off 1 us later was 3.6 % of its swing off at `reltol` 1e-3, 0.2 % at 1e-4 and 0.04 % at
  1e-5, where the circuit without the step gives 0.4 %, 0.1 % and 0.02 %. A step of 1 ps, or 1 pF at the node, lowers the peak
  and does not help. A tighter `reltol` does.

Where the order of events matters, give the node the capacitance that it has in real life. With 10 pF at the input of
the two comparators in the table above all of these circuits come out right.

### Stops although there is an answer

An honest stop is not always a necessary one. These we know:

- **`no unique solution ...`**, where neither currents nor charges decide. [The next
  section](#what-direct-current-leaves-open) says when. Say which solution you want, with `.ic` or `uic`, or add the
  milliohm or gigaohm that the real circuit has.
- **`devices keep switching back and forth`**, for two ideal comparators that turn each other off at one instant. The
  race has a winner in any real circuit. Here a small capacitor has to pick it. A latch made of two sources that read
  each other stops at 0 s in the same way: put 1 kohm and 10 pF between one source and what the other one reads.
- **`operating point did not converge`, for two behavioral sources that drive each other without a resistance**, which
  make an ideal latch. No start helps, not even `.nodeset`, with which ngspice 47 finds the state. 100 ohm behind the
  output of each source cures it.
- **The same for a 3.3 V MOSFET of SG13G2 at 125 C with more than about 11 V** between drain and source, three times
  what it is made for: 2 of 2,400 random bias points stopped, and ngspice 47 finds both. One of them, at 11.1 V, stops
  at 1e-6 only.
- **`time step too small at t = 0e0 s`** after a start with `uic`, in a circuit with a controlled voltage source. 5 of 210
  random linear networks stop so at `reltol` 1e-3, all with a source of gain 2. The one that we looked at has a loop whose
  gain is above 1 for fast changes, as a capacitor ties the node that controls the source to its output. With a gain of
  0.9 it runs, and with 1.1 it says `the circuit finds no rest`, which is most likely the right name for the other
  stop as well. ngspice 47 runs it. 1 pF from nodes to ground did not help.
- **`time step too small at t = ...`**, for two behavioral voltage sources that read each other's output and nothing
  else, such as a comparator with hysteresis made of them: they stop where they should switch. A resistor between one
  source and the node that the other one reads cures it. Coils that start with `uic` and a coupling of 0.9999999 or more
  may stop like this at 0 s: 10 of 399 random circuits with such coils did at the default tolerance, 23 at 1e-5.
- **`operating point did not converge`, for a converter with ideal switches whose compensator acts at once**, as type 2 and
  3 do: with the output at 0 V the switch is on, the output of the operating point is then too high, and with that the
  switch is off. There is no operating point. ngspice prints a state of a transient analysis in its place and goes on.
  Write `uic`: a buck of 500 kHz then settles at 5.000 V.
- **The same at 0 s, for a converter that starts with a current in its coils** and a tolerance of 1e-4 or less. The coil
  has to hand its current to another one through a diode in no time, at voltages of 1e10 V. 3 of 48 flybacks with a
  coupling of exactly 1 still stopped at 1e-4, none at the default; before, 9 and 14 did not get through. Start the coils
  without a current, or write what the real parts have: a coupling of 0.999, which cured all three, or 10 milliohms in the
  diode, which cured two.
  A longest step given to `.tran` brings the stop back: the first step may be no longer either. A flyback with a coupling
  of 1 that runs without one stopped at 1e-4 with 2 ns and at 1e-3 with 0.1 ns. Leave it out, or write 0.999.
- **The same at 0 s, for a part with large capacitors that something else than resistors ties to ground weakly**: a
  current source of a microampere, a controlled source behind a megohm, a switch of a megohm. If resistors alone tie it,
  the engine finds its level from them. With such a source in place 5 of 15 circuits stopped at `reltol` 1e-3 or 1e-6 where
  1 megohm stood between the two grounds. 1 kohm there cured all five.
- **The same in the middle of a run, for a supply that floats behind a very large resistance** and has a large capacitor
  across it, while something fast happens. The current of the capacitor is known to 16 digits, and at steps of a
  nanosecond the last of them moves a gigohm by volts. An amplifier on such a supply, with 0.1 uF to 47 mF across it and
  9 V that came up in 1 us, never stopped with 30 megohms or less to ground (144 runs), but did in 5 of 36 runs with 100
  megohms and in 33 of 36 with a gigohm. The faster and the larger, the sooner: a 27 MHz oscillator on 47 mF stopped
  with 10 megohms and not with 3, one of 2 GHz on 47 mF with 1 megohm and not with 100 kilohms. 10 pF from the floating
  side to ground, which every real one has, cured all of them.
- **`too many points at t = ...`**, for a run that crawls: at the pace of its last 5 million points the rest would take
  more than 100 million. As a rule something swings far faster than the run is long: a comparator without hysteresis
  that chatters, or the body of a BSIM4 transistor with `rbodymod=1` and no junction areas, which can go round with a
  period of 10 fs after a start with `uic`. The raw file keeps the points so far, and its end shows what moves so fast.
  Two cases from power circuits, with what ended the run each time that we tried it:

  - A diode with a transit time and no junction capacitance (`tt=20n` and no `cjo`) behind a winding with leakage. The two
    ring at 1 THz and hundreds of volts, and nothing in the netlist damps it. Write `cjo`: 1 pF is enough. ngspice's
    steps pass over the ringing, and its output was 39 % too high for it.
  - SkyWater transistors that conduct into their wells, as in a charge pump that drives its nodes 0.7 V below ground: the
    model swings within femtoseconds there. Give the transistors the areas of drain and source (`ad`, `as`, `pd`, `ps`),
    the internal nodes 50 fF of wiring, or the clocks 200 ohm instead of 20. Where only a source with a corner drives such a
    transistor, `method=gear` helps as well.
  - A wide SkyWater 5 V p transistor that turns on while its body diode carries the current of a coil: the end of the
    dead time of a synchronous boost. The run crawls through that moment. A boost took 5.1 s where ngspice took 1.4 s.
    The 21 of 40 random variants that met it took 6 to 48 times as long as ngspice, and the other 19 took 0.8 to 0.9
    times as long. One more took 4 minutes for 60 us. One transistor 10 um wide with 1.17 mA had come to 41 % of its
    60 ns after two minutes, where ngspice needs 2 ms. What comes out has [spikes that are wrong](#where-to-be-careful).
    50 to 100 pF from the switched node to ground, and from the output as well, brought the boost to 1.2 s, and moved
    its output by 0.4 % at most; the single transistor ran in 2 ms with 50 fF at both. 200 ohm at the gate cured these
    two as well, but not a third circuit, and took 2.4 % from the output of the boost. The areas of drain and source do
    not help here.
  - A PLL with flip-flops of SkyWater gates at a `reltol` of 1e-6. Of three that we have, two came to their end, after
    22 s and 182 s. The third stood at 1.5 us of its 5 us after 200 s, with 393,000 of its 454,000 points within one
    nanosecond. At 1e-4 the three took 2.9, 4.7 and 22 s, and ngspice 47 took 2.2, 3.0 and 17 s. Check such circuits at
    1e-4, or at 1e-5, where they took 7.7, 11 and 63 s. A single flip-flop that divides a clock by two is no such case:
    at 1e-6 it took 0.1 to 1.8 s with each of 20 clocks from 10 to 200 MHz.

  If nothing is wrong, give `.tran` the longest step that the message names, and save only what you need: that step
  makes at least 20 million points, 160 MB for each signal. The simulator cannot know that a burst will end: an
  oscillator of 2 GHz that was awake for the first 50 us of a quiet run of 10 ms stopped at 19 us, after 5 of its 13
  million points. Nor can it know that you do want to watch a ring of 1.5 GHz for a millisecond. But count first: at 100
  points for each period that is 150 million points, or 1.2 GB for each signal.
- **Currents in milliohm branches are known to their rounding, not to `abstol`.** One last digit of 30 V is 1.8e-12 A in
  2 milliohm, and `abstol` asks for 1e-12 A. Vendors write such resistances, next to package inductances, into the subcircuits
  of power transistors. A point is taken where every current that is left over is within the rounding of its own equation
  and the current of a branch is off by no more than the sum at its end rounds by. In our runs that was up to 8.4e-12 A. Up
  to 0.0.5 these circuits crawled while nothing happened, or stopped at 0 s after a start with `uic`: a gate charge test of
  such a transistor at `reltol` 1e-4 took 58,101 steps and 6.3 s, now 1,461 and 0.04 s, and a half bridge of two 82,066,
  now 14,941. The voltages are as near to a run at `reltol` 1e-6 as before: within 6.3e-5 and 1.8e-4 of the largest swing.
- **A run that still crawls** has a voltage that rounding moves by more than its tolerance. We made one of milliohms that hang
  on 10 gigohm at 1.5 kV: 6,572 points at `reltol` 1e-5 and 133 at 1e-3. A voltage gets no allowance. `--stats` tells such a run by
  its `diverged`: 713 there. `.options abstol=1e-10` took it to 245 points; where it does not help, leave out the milliohms
  or ask for a coarser `reltol`.
- **`operating point did not converge`** can mean that the circuit has none that would hold. Check the sign of the
  feedback first.
  But it also comes where there is one, as in a model of an operational amplifier whose output stage is made of `TABLE`
  sources that rise by an ampere within a millivolt. ngspice's example `OP_MCP6041.cir`, an inverting amplifier, stopped
  so at 4 of 9 input voltages between -0.2 and 0.2 V, and ngspice at none. It happens with bipolar transistors in the
  input stage as well as with those of level 1.

Of the 28 stops in the list, 20 are right, as those circuits have no answer: rings of inverters without any capacitance,
and comparators that contradict themselves. The other 8 are races of two ideal comparators. ngspice stops in all 28.

### What direct current leaves open

The level of a node that only capacitors or gates link with the rest follows from no direct current, and neither does
the current round a ring of coils and voltage sources. There one rule decides: no net charge and no net flux, as after a
slow rise of all sources from zero. ("Operating point" in [architecture.md](architecture.md) has the details.) A note
names the nodes and coils. Where a connection may be missing, at a net with nothing but gates or a single terminal, or
in a circuit without any ground, it is a warning. So it is where charge that a controlled source has passed on decides:
`no direct current fixes the level v(out) = 5 MV` says what came out and which source it was. C and Python hand on the
warnings, not the notes.

The rule does not reach these circuits. They stop with `no unique solution`, and the message says what to change:

- Sources that depend on the circuit feed a ring, or several nodes in unequal parts, and the proportions change with the
  operating point. Then what charge or flux is left at the end depends on the way there.
- Neither currents nor charges decide, as where a gain or a negative resistance exactly cancels a resistor or another
  gain at a node without any capacitance, or where coils in one ring have a coupling of 1.
- The capacitance of an element at such a node is an expression, `C='...'`, and its charge would have to decide. Give
  the charge itself, `Q='...'`.
- A behavioral source that could hold a node does not react at the operating point, because it is at a limit (`limit`,
  `if`, `min`). ngspice finds some answer.

Know this about the rule:

- Values count as they are written. 0.001 S takes back all that 1 kOhm gives, but 0.000333333 S leaves something of 3
  kOhm, and that little decides, with large voltages.
- `.ic` at nodes that nothing links with ground sets the voltages between them, not their level. The note says which of
  them is at 0 V.
- What a controlled source brings to such a node during the rise counts if its gain is a number in the netlist, and does
  not if it depends on the operating point, as that of a transistor. An integrator of 1 mS and 1 nF behind a coupling
  capacitor of 1 uF with 1 MOhm to ground, at 5 V, rests at 5 MV with `g1 0 out m 0 1m`, and at 0 V with
  `b1 0 out i='1m*tanh(v(m))'`. `.tran` starts at the same voltages, but at 0 V in both cases if the input of the
  integrator is only 1 fV off, because then there is no steady state.
- Where such parts feed one another through controlled sources and there is no steady state, more than one state is
  without charge. Which of them `.tran` starts from may depend on the order of the cards. The warning says that
  something moves for ever; `.ic` or `uic` give a start of your own.

Three errors that come with exit code 0 have to do with such parts, or nearly:

- A node that nothing but a behavioral source with a dead zone holds may end at 1e10 V or more. With `i1 b 0 20n`,
  `r1 b x R1`, `r2 b y R2` and `b1 0 b i='max(0,-v(x)-0.7)*1m'`, v(b) is -0.70002 V. Of 147 such circuits 23 gave up to
  8e11 V, and which of them depends on the order of the cards. Around 0 V nothing but rounding decides, and at such a
  voltage rounding hides the 20 nA. A resistor to ground or `.option rshunt=1e12` cured all of them, `.nodeset` did not.
  ngspice 47 has the same trouble.
- `.ac` and `.noise` lose a small admittance beside a large one at the same node. Where a floating part of 7 mOhm hangs
  on 1e-17 F at 50 Hz, `.ac` gives 0.15 V instead of 1.35 V (ngspice 47: 0.45 V). Behind 1 GOhm beside 1 nF at 100 MHz
  it was 0.11 V off at 1 V.
- In `.tran` the level of a floating part drifts. The currents at its nodes cancel to about 1e-16 of conductance times
  voltage, and what is left charges the few picofarads that the part has. A 5 V supply with wires of 1 mOhm that floats
  at 500 V, with 1 pF to each side, sinks by 11 mV in 1 ms and by 10 V in 1 s although nothing moves (ngspice 47 with
  `uic` from the same voltages: 29 mV and 58 V). Tolerances change nothing. Wires of 100 mOhm made it 60 times smaller,
  200 pF 100 times.

### A resistance that turns negative

Kits write some resistors as an expression, `r={...}`, that fits at a few volts and is negative at some hundred, and two
of them in series can have a second operating point there, in which they feed each other. An operating point with such a
resistance below 0 is put aside, and the search goes on, if the resistance is positive where all voltages and
currents are 0. `the resistance of r2 (-2 kOhm with 20 V across it) is negative at the operating point` means that no
other one was found and this one was taken: look at the voltages there and lead the search with a `.nodeset`, or write
the device as a behavioral source if it is meant to deliver power. A transient analysis asks at its start only: a
resistance that turns negative on the way delivers power without a word. If nothing else bounds what then grows, the
run stops beyond 1e200 V, A or K, before the numbers end: `v(a) has reached 1.2e200 at t = ... s, and beyond 1e200
nothing is computed`. The size alone decides that. A circuit that is meant to have such numbers in it, as
`b1 a 0 v=1e210*v(in)`, stops with the same message although nothing grows there: write it in smaller units.

### What is taken without a question

- `^` is the power, as in ngspice, and not the exclusive or that it is in PSpice and Xyce: `(v(a)>1) ^ (v(b)>1)` is
  then 1 where both hold or the second does not. Write `!=` between two comparisons for an exclusive or. A warning
  says so where `^` stands between two conditions.
- A division by 0 inside an expression divides by 1e-12: `v(o)/ddt(v(o))` is 2e12 in `.op` where `v(o)` is 2 V. So
  does a remainder, `%`. A warning names the first source that does so at a solution, once in each analysis. A branch of
  a condition that is not taken does not count. Written with numbers alone, a division by 0 is an error, but for the
  spread in `agauss` and `gauss` where their third argument is 0: then nothing is drawn, and nobody asks for it.
- What else has no value gets the nearest one that has, and nothing says so: the root of a negative number is 0, and
  `ln(0)` is about -708. 0 to a negative power is 0, as in HSPICE. A resistor whose expression gives 0 ohms has 1e-12 ohms,
  and one of `1/(1-v(en))`, an open switch where `v(en)` is 1 V, has 1e12.
- `trnoise` and `trrandom` draw the same numbers in every run, also in two `tran` commands of one block, until the seed
  is another one or a [`reset`](control.md) stands between them. ngspice draws others each time. The distributions are
  the same, the values are not.
- A time in a `pwl` of the netlist that has a plus sign counts from 0, as in ngspice. LTspice counts it from the time
  before.
- `exp(x)` goes on as a straight line from x = 228 on, where it reaches 1e99, with the slope that it has there:
  `exp(300)` is 7.3e100 and not 1.9e130, and nothing says so. `sinh` and `cosh` do the same, and powers do not:
  `10**120` is 1e120. Written with numbers alone, `{exp(300)}` is right. ngspice 47 keeps `exp` at 1e99 from there on.
- Negative inductances and capacitances are taken as they are. (Couplings that no coils can have are refused, also where
  only three or more windings together show it.)
- An operating point is a solution of the DC equations. Whether [it would last](#a-state-that-does-not-last) is looked
  at, but not whether it is the one you mean, if there are several.

### What is not there

Of the 4,128 netlists in the distributions of ngspice 47 and of Xyce's regression suite 1,583 end with exit code 0 within
30 seconds: 178 of ngspice's 611 and 1,405 of Xyce's 3,517. Version 0.0.5 ran 1,313. That counts netlists that run, not
right results. Most of the others want words that only Xyce has, versions and options of BSIM3 and BSIM4 that are not
here, or models that are not here, such as those for silicon on insulator.

- Of the older MOSFET models only levels 1 to 3 and VDMOS, and a VDMOS does not heat itself. Of 307 netlists from the
  distributions of ngspice and Xyce that use SPICE's levels 1 to 3 or a VDMOS, 173 run to their end within a minute,
  which says nothing about whether each result is right, and version 0.0.5 ran none. Of the 100 with nothing but level
  1, 45 stop: for transmission lines, for cards and spellings that only Xyce has, and two for [the reason
  above](#stops-although-there-is-an-answer). Of the 75 with nothing but level 2, 42 run to their end, six need longer
  than the minute that each had, and 27 stop. One of 692 transistors had not ended after nine minutes, where ngspice 47
  took eight, and one is an amplifier that oscillates at 40 MHz for 400 ms, which ngspice's steps of 100 us jump over.
  The 27 stop for these reasons: a memory of a thousand transistors because no operating point is found, where ngspice
  finds one, a multiplier with a node that nothing decides, where ngspice stops too, and the rest for cards and
  spellings that only Xyce has and for files that ask for no analysis. Of the 60 with nothing but level 3, 13 stop, and
  none for the model: eight for cards and spellings that only Xyce has, three for a port named twice or an `.ends` too
  many, one for a BSIM4 card without a version, one for a code model of XSPICE. Of ngspice's 43 with nothing but VDMOS,
  14 stop: five for self-heating, three for JFETs, one because it changes a transistor that it does not have, where
  ngspice says so and goes on. Xyce calls its power MOSFET level 18. That is another model, and refused.
- No delay in a transfer function, as in `exp(-s*1n)`, no lists of coefficients in one, no `idtmod()` and no third
  argument of `idt()`. `sin(idt(...))` serves for a phase that grows without end: after 1,000 periods of an oscillator
  whose frequency is swept slowly it was right to 2e-9 rad at the default tolerance.
- The cards, devices and source forms that the [two](#netlist-dialect) [tables](#devices) call refused or ignored.
- VBIC transistors without a fifth node do not heat themselves, the avalanche current has no noise of its own, there are
  no warnings about the safe operating area, and VBIC 1.3 is refused. No other model heats itself.
- No sensitivities for the parameters of transistors and diodes, and none over frequency in a circuit that has any.
  `.pz` stops at 1,500 unknowns, and earlier where rounding is in the way. The
  [section](#transfer-functions-sensitivities-poles-and-zeros) on both says more.
- No periodic steady state and no harmonic balance.
- The 1/f noise of a source is made before the run, up to 2,097,152 samples (stop time divided by step), and as many
  random steps. What needs more is refused. At that limit it took 200 MB and less than two seconds here. A program that
  starts an analysis with a later stop time than any `.tran` card has is told so.
- `.save @device[quantity]` knows the quantities of MOSFETs, diodes, bipolar transistors and behavioral sources. Of R, C,
  L, V, I, E, F, G and H elements it knows the current, `@r1[i]`.
- The matrix is factored on one core. Device models run on several.
- Verilog co-simulation is driven from Rust, not from a netlist, the command line, C or Python. Its own limits are in
  [`cosim/README.md`](../cosim/README.md).
- No Windows: `sumac-cosim` will not build there, and nobody has tried the rest.

### What is checked in every run

The sparse solver checks every solution, equation by equation, and either meets the bound stated in
[sparse-lu.md](spec/sparse-lu.md), section 4.9, or reports failure. `--stats` says how often that took more than a
solve: `refined` counts the solutions that had to be corrected, `renewed` the matrices that were factored again with
other pivots because a correction was not enough. On nine of our benchmark circuits, at tolerances from 1e-2 to 1e-5,
`renewed` is 0 and `refined` at most 7 in a run. Many more point to a circuit that is close to singular.

A device or a model option that is not supported is refused by name, and a run that was stopped or failed on its way
leaves a raw file that is marked as incomplete.

## C interface

The header is [`crates/sumac-capi/include/sumac.h`](../crates/sumac-capi/include/sumac.h); read its opening comment.
The libraries are `libsumac_capi.a` and the shared library beside it in `$T/release`. You create a circuit handle, load
a netlist or build elements, run, and read the result. All calls return a status (`SUMAC_OK` is 0), and the handle's
`_error` function gives the message. Units are SI, temperatures Celsius. `sumac_api_version()` tells which interface
the library has, 0.7 here. It will change before 1.0.

**Threads.** Different handles may be used from different threads at once; one handle by one thread at a time. A call on
a handle that is in use (from another thread, a signal handler or a callback of its run) gives `SUMAC_ERR_STATE`. The
arrays of a finished result may be read by any number of threads. The library may start worker threads of its own
(`sumac_circuit_set_option(c, "threads", n)`), and reads netlists on a helper thread with a 32 MiB stack. Numeric modes
and transient presets (`"numeric"` with `SUMAC_NUMERIC_*`, `"preset"` with `SUMAC_PRESET_*`) are described in
[modes.md](modes.md).

**Errors arrive in two stages.** `sumac_circuit_load_file` / `_string` read the text and report what cannot be read.
What the circuit cannot contain (an unsupported device or model, for instance) is reported by the first call that uses
it: `sumac_circuit_run` or `sumac_sim_create`. Check both. If one fails, `sumac_circuit_warning` has what had been
noticed about the netlist until then, and the cause is often there: a card that was skipped, or taken for the title.

**Built by calls**, a circuit follows the rules of a netlist: the substrate of a bipolar transistor is ground where only
three nodes are given, and `sumac_circuit_device_control` refuses to couple a coil with itself.

**Stopping and watching.** `sumac_circuit_set_cancel` attaches a flag to a circuit; `sumac_cancel_request` stops the
run from any thread or a signal handler, and the result holds what was computed until then. `sumac_sim_set_cancel` does
the same for stepping. The library only reads the flag; you reset it. `sumac_circuit_set_progress` sets a function that
is told how far the run is.

**Everything a netlist asks for.** `sumac_circuit_run` does a single run. It refuses a netlist with a `.step`, and
leaves out a `.control` block with a warning. `sumac_circuit_simulate` does the block and all steps, and gives a
`sumac_outcome` with the values, the result and the error of each step and the lines that the block printed.
`sumac_circuit_alter` puts a number in the place of one in the netlist, as `--alter` does, and `sumac_circuit_steps`
tells the values without running anything. The status is that of the first step that failed; the outcome is there all
the same, with what the others found.

**A long transient in little memory.** Three functions do a single `.tran` with the steps and the rows of
`sumac_circuit_run`, to the last bit. A circuit that asks for another analysis as well is refused.

* `sumac_circuit_tran_stream` keeps no waveform. It hands the rows to a function of yours as they are found, in blocks
  of a size that you choose: the time, the signals that you name, and for each row a mark that says [what it
  is](#rows-of-a-transient-analysis). 64 KiB hold 451 rows of 18 columns. Every block but the last is full. If the run
  fails, is cancelled or comes to a limit, your function has had every row until then, and the status says that it is
  not all. A number other than 0 from your function ends the run.
* `sumac_circuit_tran_cycles` summarises each cycle while the analysis runs and keeps no waveform either, whether the
  cycles are marked by a fixed period, by a repeating `PULSE`, undamped `SIN` or repeating `PWL` source (`"@vclk"`), or
  by crossings of a recorded signal through a threshold. Each cycle hands ten numbers (`SUMAC_CYCLE_*`) for every
  requested signal to your function, matching `.meas` over that cycle's window (`complete` is 1 for whole cycles and 0
  for a trailing cycle that the end of the run, a row limit or a failure cut short; cancelling hands out no open cycle): `INTEG`, `AVG` and
  `RMS` integrate the straight lines through all rows (`POINT`, `AFTER`, `WITHIN`), whereas `MIN`, `MIN_AT`, `MAX`,
  `MAX_AT`, `PP`, `FIRST` and `LAST` look at solved rows (`POINT`, `AFTER`) alone. Know the two things a record cannot
  see: `MIN`, `MAX` and `PP` do not visit `WITHIN` charge-accounting turns and can miss a peak between two solved points
  (`AVG` and `INTEG` stand beside them from all rows); and a conduction pulse narrower than a step that moves no stored
  charge leaves no trace in any row unless `TMAX` is shorter than the pulse, while on a step where a switch jumps, `RMS`
  of a source current integrates the jump-crossing step. For a constant supply `V`, the energy delivered in a cycle is
  `V` times `INTEG` (with the sign of SPICE source currents).
* `sumac_circuit_tran_bounded` gives an ordinary result with no more rows or bytes than you allow. A run that has more
  ends there with an error. The result holds the rows until then, and its plot is marked as incomplete.

No row is ever thinned out. A row takes 8 bytes for each column and 1 for its mark. The limits count that and nothing
else: the circuit and the solver need their own room, some megabytes for a converter with a dozen transistors. To have
the whole waveform in a file, `sumac_circuit_run` with a `raw_path` and no result needs no more memory either, and
neither does `sumac run --raw` for a netlist without `.meas` and without a `.control` block.

Take the marks seriously. A charge is the area under the lines between **all** rows, and the line from the last row of a
block to the first of the next belongs to it. A peak or a level is read at the rows marked `SUMAC_ROW_POINT` alone.
[`examples/stream.c`](../examples/stream.c) does both for each cycle of a pulsed load:

```sh
cc -std=c11 -Wall -Wextra -I crates/sumac-capi/include examples/stream.c "$T/release/libsumac_capi.a" \
  -o "$W/stream" -lpthread -lm
"$W/stream"
```

**Reading vectors.** A result holds plots, one per analysis and two for noise, in the order of the analysis cards in the
netlist. Find a plot by its name, not by a fixed index: `Operating Point`, `DC transfer characteristic`, `AC Analysis`,
`Noise Spectral Density Curves`, `Integrated Noise`, `Transient Analysis`, `Transfer Function`, `Sensitivity Analysis`,
`Pole-Zero Analysis`. Two analyses of one kind give two plots of the same name; `sumac_result_plot_analysis` (in Python
`Plot.analysis`) gives the position of the analysis card a plot is from. Signals are named as in ngspice: `v(out)`,
`i(v1)`, `time`, `frequency`, `onoise_spectrum`, `inoise_spectrum`, `v(onoise_total)`, `v(inoise_total)`. A complex plot
(AC, `.pz`, `.sens` with `ac`) holds alternating real and imaginary parts, `2 * points` doubles. Pointers live as long
as the result.

**Is it stable?** `sumac_sim_stability` says whether the circuit [can stay](#a-state-that-does-not-last) in the state
that it is in, and `sumac_sim_growing` gives frequency, rate and signals of each deviation that grows. What a run has to
say about that is among its warnings. An application should show them: an oscillator at rest looks like a result.

**Stepping and co-simulation.** `sumac_sim_propose` solves a step without committing it, so the caller can look
(`sumac_sim_interpolate`), shorten it, and only then `sumac_sim_commit`. Committed time never goes back.
`sumac_sim_control` hands an independent source to the program and `sumac_sim_set_source` moves it along a ramp;
sources marked `external` in the netlist are handed over from the start (`sumac_sim_external` lists them). This is how
a digital model or a controller written in the host language is coupled in. The first step at either end of a ramp is so
short that the lines between the steps follow a fast load round the corner. That costs some 7 steps at each end at the
default tolerance, and fewer where one ramp goes on into the next with nearly the same slope. The steps that a host
commits are part of the answer: one that commits very short steps of its own choosing, down to 1e-19 s, in a relaxation
oscillator moves its edges by tens of nanoseconds and sometimes by a whole period, with status 0. The C interface does
not expose the Verilog co-simulation of `cosim/`; [cosim.md](spec/cosim.md) describes that protocol (sections 4 and 9).

A program that does all of this:

```sh
cat > "$W/demo.c" <<'END'
#include <stdio.h>
#include <stdlib.h>
#include "sumac.h"

/* Stop with the handle's message if a call failed. */
static void check(int status, const char *message) {
    if (status != SUMAC_OK) {
        fprintf(stderr, "status %d: %s\n", status, message);
        exit(1);
    }
}
#define C(call) check((call), sumac_circuit_error(c))
#define R(call) check((call), sumac_result_error(r))
#define S(call) check((call), sumac_sim_error(s))

static const char *netlist =
    "rc\n"
    "v1 in 0 dc 1 ac 1 pulse(0 1 0 1n 1n 1 2)\n"
    "r1 in out 1k\n"
    "c1 out 0 1n\n"
    ".op\n"
    ".dc v1 0 1 0.5\n"
    ".ac dec 1 1k 1meg\n"
    ".noise v(out) v1 dec 10 1 1g\n"
    ".tran 10n 5u\n"
    ".end\n";

int main(void) {
    sumac_circuit *c = NULL;
    sumac_result *r = NULL;
    check(sumac_circuit_create(&c), "cannot create");
    /* From a file instead: sumac_circuit_load_file(c, "rc.cir"). */
    C(sumac_circuit_load_string(c, netlist, "rc.cir"));
    C(sumac_circuit_set_option(c, "threads", 1));
    C(sumac_circuit_run(c, NULL, SUMAC_RAW_BINARY, &r));

    size_t plots = 0;
    R(sumac_result_plot_count(r, &plots));
    for (size_t p = 0; p < plots; p++) {
        const char *title, *error, *name, *unit;
        size_t signals, points;
        int is_complex;
        const double *x;
        R(sumac_result_plot_name(r, p, &title));
        R(sumac_result_plot_error(r, p, &error));
        R(sumac_result_plot_shape(r, p, &signals, &points, &is_complex));
        printf("%s, %zu points%s%s%s\n", title, points, is_complex ? ", complex" : "",
               error[0] ? ", incomplete: " : "", error);
        for (size_t k = 0; k < signals; k++) {
            R(sumac_result_signal(r, p, k, &name, &unit));
            R(sumac_result_data(r, p, k, &x));
            if (is_complex)
                printf("  %-16s [%s] last = %g %+gj\n", name, unit, x[2 * points - 2], x[2 * points - 1]);
            else
                printf("  %-16s [%s] last = %g\n", name, unit, x[points - 1]);
        }
        /* By name; case is ignored. */
        size_t out;
        if (sumac_result_find(r, p, "V(OUT)", &out) == SUMAC_OK)
            printf("  v(out) is signal %zu\n", out);
    }
    sumac_result_free(r);

    /* Step a transient by hand and drive v1 from the program. */
    sumac_sim *s = NULL;
    size_t node;
    double t = 0, v = 0, edge = 1e-6, level = 1.0;
    C(sumac_sim_create(c, &s));
    S(sumac_sim_signal_index(s, "v(out)", &node));
    S(sumac_sim_control(s, "v1", 0.0));
    S(sumac_sim_start(s, 10e-9, 4e-6, 0.0, 0));
    while (t < 4e-6) {
        S(sumac_sim_propose(s, edge > t ? edge : 4e-6, &t));
        S(sumac_sim_commit(s, 0));
        if (t == edge) {
            S(sumac_sim_set_source(s, "v1", level, 1e-9));
            level = 1.0 - level;
            edge += 1e-6;
        }
    }
    S(sumac_sim_value(s, node, &v));
    printf("stepped: v(out) = %.4f V at %g s\n", v, t);
    sumac_sim_free(s);

    /* A mistake: a status and a message. */
    int status = sumac_circuit_set_option(c, "frobnicate", 1);
    printf("status %d: %s\n", status, sumac_circuit_error(c));
    sumac_circuit_free(c);
    return 0;
}
END
cc -std=c11 -Wall -Wextra -I crates/sumac-capi/include "$W/demo.c" "$T/release/libsumac_capi.a" -o "$W/demo" -lpthread -lm
"$W/demo"
```

On Linux with a C library older than glibc 2.34 add `-ldl` to the `cc` line.

## Python

The package in `python/` calls the shared library with `ctypes`, and numpy is optional. There is nothing to install: put
the folder on `PYTHONPATH`. (The package of the same name on PyPI is somebody else's work and has nothing to do with
circuits.) It looks for the library in `SUMAC_LIBRARY`, beside the package, in `CARGO_TARGET_DIR` and in `target/`, and
refuses one whose interface has another version.

```sh
cat > "$W/demo.py" <<'END'
import sumac

netlist = """rc
v1 in 0 dc 1 ac 1 pulse(0 1 0 1n 1n 1 2)
r1 in out 1k
c1 out 0 1n
.op
.ac dec 1 1k 1meg
.tran 10n 5u
.end
"""
result = sumac.loads(netlist, name="rc.cir").run()   # sumac.load(path) for a file
print("v(out) at the end:", result["tran"]["out"][-1])
print("AC at the last frequency:", result["ac"]["out"][-1])

c = sumac.Circuit("divider")                          # built in code
c.V("v1", "in", "0", dc=2.0)
c.R("r1", "in", "out", 1e3)
c.R("r2", "out", "0", 1e3)
c.op()
print("divider:", c.run()["op"]["out"][0])

try:
    sumac.loads("t\nj1 d g 0 m\n.op\n.end\n").run()
except sumac.SumacError as error:
    print(type(error).__name__, "-", error)
END
PYTHONPATH=python CARGO_TARGET_DIR="$T" python3 -B "$W/demo.py"
CARGO_TARGET_DIR="$T" python3 -B python/examples/sweep.py
CARGO_TARGET_DIR="$T" python3 -B python/examples/closed_loop.py
```

`run()` does a single run. For a long single `.tran` whose waveform you do not need to keep, `cycles(signals, ...)`
summarises each cycle by `period=`, `source=` or `trigger=` / `level=`, either streaming each `Cycle` to `receive=` in
constant memory (returning `False` stops the run with `sumac.Cancelled`) or returning a list of them:

```text
for cy in sumac.load("examples/buck.cir").cycles(["v(out)", "i(l1)"], source="vg"):
    print(cy.index, cy.complete, cy["v(out)"].avg, cy["i(l1)"].rms)
```

For a netlist with a `.step` or a `.control` block there is `simulate()`, which gives one
step after the other ([sweeps.md](sweeps.md#from-python-c-and-rust) and
[control.md](control.md#from-python-c-and-rust) have examples). `sweep.py` runs a circuit that is built in code for a
series of values, and `closed_loop.py` steps a transient with a controller written in Python. `Circuit.warnings` has the
warnings of the last run and what it says about [states that do not last](#a-state-that-does-not-last);
`circuit.simulation().stability()` asks for one. An exception has in `warnings` what had been noticed about the netlist
before it, and Python 3.11 and later print that below the message.

In a circuit that is built in code, `None` can stand for a node in `BJT(..., substrate=None, thermal=None)` only. It
means left out there, and the substrate is then ground. For any other node it is an error. Two things that C has are not
in the package yet:

* a power MOSFET (VDMOS) that is built in code. Write it in a netlist, for `sumac.load` or `sumac.loads`;
* [rows that are handed out in blocks, or a limit on how many are kept](#c-interface). `run(raw=path, keep=False)`
  writes a long run to a file and keeps nothing in memory.

## Swift and Apple packaging

`tools/apple/build-xcframework.sh` makes `Sumac.xcframework` (static library, `sumac.h`, module map) for
`import Sumac`. `tools/apple/smoke.sh` also compiles `tools/apple/smoke/main.swift` against it with `swiftc` and runs
it: load from a string, transient, read waveforms, step with a controlled source, and see a refusal. This block needs a
Mac with the Xcode command line tools:

```sh
tools/apple/smoke.sh
```

The framework is written to `$T/apple/`, or to a directory given as the argument, which may not be in the source tree. A
program needs nothing beyond the system libraries that Swift links anyway. Away from macOS both scripts print a line
that begins with `skipped`, make nothing and exit with 0.

`--target` adds slices: `aarch64-apple-ios`, `aarch64-apple-ios-sim`, `aarch64-apple-ios-macabi` (Mac Catalyst). Each
needs the Rust standard library for that target. A Homebrew Rust has only the Mac's own, so these three were **not built
or tested**; the script stops and says which library is missing. With rustup one would run:

```text
rustup target add aarch64-apple-ios aarch64-apple-ios-sim aarch64-apple-ios-macabi
tools/apple/build-xcframework.sh --target aarch64-apple-darwin --target aarch64-apple-ios --target aarch64-apple-ios-sim
```

Nobody has run Sumac on iOS yet. What a reading of the code says about it:

* No third-party crates and no C code in the library, so nothing else has to be cross-built.
* The kernel library starts no processes and loads no libraries. Verilog and Python co-simulation (`sumac-cosim`,
  `cosim/`) does both (`dlopen`; Icarus runs `vvp` with `posix_spawn`) and is not part of `sumac-capi`. It would not
  work in an iOS app as it is. The Rust standard library itself references `fork`, `posix_spawn` and `dlopen`, so these
  symbols show up in `nm` all the same.
* Files are touched only when asked: `_load_file`, `.include` and `.lib`, and raw output. Paths must lie in the app's
  sandbox; `~` and `$NAME` in netlist file names are read from the environment. The SkyWater kit would have to be
  bundled with the app.
* Threads: up to 8 workers by default, plus a netlist-reading thread with a 32 MiB stack reservation. An app may want
  `set_option(c, "threads", n)`.
* A run can be stopped from another thread (`sumac_circuit_set_cancel`).
* One Xcode caveat: the module map sits at the top of the headers folder, which clashes if an app links a second static
  xcframework that does the same.

## Verilog and Python models

Digital models run in Verilator (5.046 or later) or Icarus Verilog (13.0 or later), Python models in Python. The kernel
keeps them in step with the analog side, and never hands them a voltage that it might have to take back.
[`cosim/README.md`](../cosim/README.md) compares the three and has the examples: a SAR converter, a PLL and a digital
pulse-width modulator. Today this is driven from Rust only. The host has a cargo workspace of its own, so give it a
target folder of its own. This block needs both Verilog simulators and a C++ compiler:

```sh
CARGO_TARGET_DIR="$T/cosim" cargo run --release --manifest-path cosim/host/Cargo.toml -- sar verilator
CARGO_TARGET_DIR="$T/cosim" cargo run --release --manifest-path cosim/host/Cargo.toml -- sar icarus
```

`python3 cosim/build.py check` says what is missing here for each of the three. The variables `VERILATOR`, `IVERILOG`
and `VVP` name the programs of the simulators, if they are not in the `PATH`. Whoever sets one of them wants it tested,
so the tests that need it fail then where they would be skipped otherwise.

### Which Python a model runs in

Our tools need nothing but the standard library, and any Python from 3.9 on runs them. A model runs inside the process
of the simulator. That takes a Python with a shared library and `Python.h`, and with the packages that the model
imports. `build.py` takes the first of these that has the first two:

1. the one that the variable `PYTHON` names, and then no other;
2. the virtual environment that is activated;
3. the one that [uv](https://docs.astral.sh/uv), 0.6.8 or later, has installed;
4. on Linux the system's, `/usr/bin/python3`. On Debian and Ubuntu it needs the package `python3-dev`;
5. a `python3` in the `PATH`.

It says which one that is, if it is not the one that runs it, and why it passes over an environment that is activated. If
none will do, it says why not. The model keeps to its Python, with its standard library and its packages, whatever is
first in the `PATH` later.

**Packages** go into a virtual environment, and not into the system's Python. With uv, which needs no root:

```text
uv python install 3.13
uv venv --managed-python .venv
. .venv/bin/activate
uv pip install numpy
```

Activate it before you install anything: otherwise uv may take an environment of conda's that is active. With the
system's Python, for which Debian and Ubuntu want the package `python3-venv` as well:

```text
/usr/bin/python3 -m venv .venv
. .venv/bin/activate
pip install numpy
```

Build the model while it is active. Or name it: `PYTHON=.venv/bin/python3 python3 cosim/build.py ...`.

**conda's Python is not taken** unless `PYTHON` names it, and we do not test it. It names a library that is not there,
it stands first in the `PATH` of whoever has conda, and its libraries get mixed with those of the system. What
`python3 -m venv` makes is an environment of the Python that runs it: where that is conda's, so is the environment, and
it is passed over as well.

**One process holds one Python.** A second model that was built for another version is refused, and the message names
both. Build all models of a simulation with the same one.

### Getting Verilator and Icarus

Homebrew has both in versions that will do, and so have Debian unstable and Ubuntu from 26.10 on. There this is all:

```text
sudo apt-get install -y build-essential python3-dev verilator iverilog
```

Up to 26.04 Ubuntu's own packages are too old, and `build.py` refuses them ([why](#linux)): 22.04 has Verilator 4.038
and Icarus 11.0, 24.04 has 5.020 and 12.0, 26.04 has 5.032 and 12.0. There they are built from their sources, and not
taken from conda. What that needs comes from Ubuntu, and this step takes root:

```text
sudo apt-get update
sudo apt-get install -y build-essential git autoconf flex bison gperf help2man perl python3-dev zlib1g-dev libfl-dev
```

The rest does not. The sources come from the two projects' own pages on GitHub, and everything stays in one folder:

```text
V="$HOME/verilog"
mkdir -p "$V/src"
git clone --depth 1 -b v13_0 https://github.com/steveicarus/iverilog.git "$V/src/iverilog"
(cd "$V/src/iverilog" && sh autoconf.sh && ./configure --prefix="$V" && make -j4 && make install)
git clone --depth 1 -b v5.054 https://github.com/verilator/verilator.git "$V/src/verilator"
(cd "$V/src/verilator" && autoconf && ./configure --prefix="$V" && make -j4 && make install)
```

Then say where they are, in every shell from which `build.py`, the tests or the examples are to find them, and test:

```text
export VERILATOR="$V/bin/verilator" IVERILOG="$V/bin/iverilog" VVP="$V/bin/vvp"
python3 cosim/build.py check &&
CARGO_TARGET_DIR="$PWD/target/cosim" cargo test --release --manifest-path cosim/host/Cargo.toml -- --test-threads=4
```

The tests start only if nothing is missing, because cargo calls a test `ok` that found something missing and did not
run. `tools/check` counts those apart.

Building both took four minutes with four processors of a busy Apple M3 Max, in a container of Ubuntu 24.04. The folder
grows to 2.9 GB. The programs do not need `"$V/src"`, which is 2.5 GB of that, and `rm -rf "$V"` removes all but the
packages of the first step.

## Coming from ngspice

Sumac reads ngspice's dialect and names signals as ngspice does, so most decks and most scripts that read raw files
work as they are. What differs:

| ngspice habit | With Sumac |
|---|---|
| `.control` scripts | [carried out](#commands-in-the-netlist), but for pictures and other programs; a command that fails makes the exit code 1: [the differences](control.md#what-is-different) |
| `.meas`, `.print`, `.four` | work. Windows are cut where they say, and a measurement that finds nothing says so instead of 0: [the differences](measure.md#what-is-different-elsewhere) |
| Vectors `out`, `v1#branch`, `ac1.out` | work in a `.control` block. In the raw file, in C and in Python: `v(out)`, `i(v1)`; choose the plot by its name |
| `.save @m.x1...[gm]` | supported for M, N, D, Q and B, and `[i]` of V, L, E, H, R, C, I, F and G elements (for the last five a source of 0 V is added in series, which a warning names); a quantity that the device does not have, such as `@r1[p]`, is refused. What the values mean is said below |
| ngspice left in its default mode | the SkyWater kit expects `set ngbehavior=hsa`, and so does Sumac; see below |

And if you replace the ngspice shared library in a program:

| ngspice habit | With Sumac |
|---|---|
| One global circuit, `destroy all`, `remcirc` | independent handles; free them |
| `ngSpice_Circ` with a list of lines | `sumac_circuit_load_string` with one string |
| `run`, then a log scanned for errors | status and message; warnings from `sumac_circuit_warning_count` and `_warning` |
| Complex data as structures | interleaved doubles |
| `V1 a 0 0 external` with `GetVSRCData` | read as in ngspice. Step the transient with `sumac_sim_...` and move the source with `sumac_sim_set_source`; `sumac_circuit_run` refuses a `.tran` with such a source. Without the keyword: `sumac_circuit_source_external` or `sumac_sim_control` |
| `GetSyncData` to shorten a step | `sumac_sim_propose` with a limit |
| `bg_halt` | `sumac_cancel_request` |

### Before comparing with ngspice

**Tolerances.** Neither simulator at its default tolerances is a reference for the other. Tighten both until they stop
moving, and compare then. In `tests/families` the settings that count as tight for ngspice are
`reltol=1e-6 abstol=1e-13 vntol=1e-7 chgtol=1e-16 trtol=1`.

**Exit code 0 does not say that ngspice got to the end.** With these settings and a tenth of the usual longest step
ngspice 47 stopped at 80 ns of 222 ns in a SAR converter of SkyWater transistors,
[`sar_b.cir`](../tests/apple/decks/sar_b.cir), with a message about the time step and exit code 0. Two more SAR
converters failed there with exit code 0 as well. So look at the last time in its raw file before you take it for a
reference.

**Libraries for PSpice.** ngspice reads `vswitch`, `iswitch`, `&`, `|`, `~`, `temp`, `vt`, `gmin` and `t_abs` after
`set ngbehavior=psa` in its start file only. Sumac always does. `vswitch` gives the same numbers as there. `iswitch`
does not: between its limits ngspice 47 takes a straight line in the logarithm of the resistance, with a corner at each
end, and Sumac the curve of PSpice's reference, as Xyce 7.10 does. With `ron=10 roff=1meg` before a resistor of 1 kohm
the voltages were up to a factor of 3.0 apart, a fifth of the way from `ioff` to `ion`.

**Mode.** The SkyWater kit is written for ngspice in `hsa` mode: the start file that it ships says `set ngbehavior=hsa`.
Sumac reads every deck that way. In its default mode ngspice 47 can take another card of a binned model for a
transistor whose length or width lies on the edge between two bins. We compared 224 diode-connected SkyWater transistors
with mismatch, at 10 uA. Sumac and the `hsa` mode agree within 3e-15 V. The default mode differs on 14 of them by 0.24
to 0.60 mV: they are all the p transistors 0.5 um long, and that length is such an edge. To compare, put
`set ngbehavior=hsa` in `.spiceinit`.

**Plots.** Sumac runs the analyses, and orders the plots, as the cards stand in the netlist. ngspice 47 runs them by
kind: a deck with `.tran .noise .dc .ac .op` gives AC, DC, operating point, transient, noise. The names are the same as
in the raw file of ngspice, so choose by name, not by position. ngspice's short names (`tran1`, `ac1`) are not in the
raw file; `--json` and `Step.plot_names` in Python have them.

**What direct current leaves open**: the level of a node that only capacitors or gates link with the rest, and the
current round a ring of coils and voltage sources. Sumac follows [one rule](#what-direct-current-leaves-open). ngspice
47 prints that its matrix is singular, then helps itself with conductances to ground or with a short artificial
transient, and takes what that ends with. Its `.op` can contradict its own `.ac`:

| Circuit | Sumac | ngspice 47 |
|---|---|---|
| 2 V across 1 pF and 3 pF in series | 0.5 V between them, and a quarter of the signal in `.ac` | 0 V, and a quarter in `.ac` |
| a transmission gate with a floating gate, `tests/corpus/repro/floating_gate.cir` | 0.998943 V at the gate | 0.999135 V, and 0.998943 V if the supply rises slowly |
| 1 mA into 1 uF | `.op` is an error, as there is no steady state; `.tran` starts at 0 V, with a warning | 0.01 V at the start of `.tran` |
| 1 V across 1 mH | the same, and starts at 0 A | 0.01 A at the start of `.tran` |

**Noise.** These parts are different in ngspice 47, and in Sumac up to version 0.0.3 unless it says otherwise:

- A resistor whose value is an expression with a voltage in it, like the precision resistors of both open kits, makes
  thermal noise in ngspice only if `.spiceinit` says `set enable_noisy_r`, and the flicker noise of its model is left
  out even then.
- A junction has `2q|I|` there, also where the current is the small difference of two streams. So a diode at 0 V is
  silent, and a saturated bipolar transistor nearly so: `pnp_05v5_W3p40L3p40` with 1 uA in its base leaves 9.9 uV on
  1 pF, and 64.2 uV in Sumac. The junctions of a MOSFET have no noise at all. (Sumac 0.0.3 had it for BSIM4 only.)
- What flows through `gmin` counts as shot noise there: a diode at 5 V reverse with 1e-16 A has the noise of 5 pA.
- A resistor with `ac=` has the noise current of its DC value there, at the impedance of the other: `1k ac=1meg` leaves
  2 mV on 1 pF instead of 64 uV. A number below 0 takes noise power away there. Sumac gives it none, and gave it that
  of the positive number up to version 0.0.3.
- With `tnoimod=0` and a `version` of 4.5, as in seven of the 13 transistors of GF180MCU, ngspice takes the drain
  resistance of one finger for all. A closed switch `nfet_03v3` with three fingers of 4 um lacks up to 48 % of its noise
  power there, one with a single finger nothing.
- The totals are the area between the printed points there. With `dec 5 1 20k` the last of them is at 15.8 kHz, and a
  tank with a quality factor of 100 comes out as twice its noise with 10 points a decade.

**The thermal noise of transistors is larger than in ngspice, and your earlier results with the SkyWater kit were too
good.** Nearly all of its cards are BSIM4 of version 4.5. The code of that version loses a part of the channel's noise,
by a slip that contradicts its own manual. ngspice runs that code, and Sumac up to version 0.0.3 had the same slip. A
transistor in saturation lacks `(rnoib/rnoia)^2` of the power of its white noise, two numbers of its card, and less when
the gate is driven far up. We measured this at 27 C, with the gate at 35 to 60 % of the supply, lengths from the
shortest to 8 um and more than 1 nS in the channel. The numbers are those of Sumac 0.0.3, and ngspice had the same at
the ten points that we ran in both:

| Transistor | White noise power missing in ngspice 47 | Multiply the white noise voltage that you had by |
|---|---|---|
| `nfet_01v8`, `nfet_01v8_lvt` | 4 to 8 % | 1.02 to 1.04 |
| `pfet_01v8`, `pfet_01v8_lvt` | 18 to 24 % | 1.10 to 1.15 |
| `pfet_01v8_hvt` | 38 to 41 % | 1.27 to 1.30 |
| `nfet_g5v0d10v5` | 23 % | 1.14 |
| `pfet_g5v0d10v5` | 36 to 41 % | 1.25 to 1.30 |

Flicker noise is the same in both. As an example of a whole circuit, the error amplifier of an LDO in our corpus
(`ldo12-ea`) has 523 uV of output noise from 1 Hz to 1 MHz. Sumac 0.0.3 said 459 uV, and a tenth of the difference is
the noise of its resistors.

A closed switch can lose all of its noise. This is what one leaves on 1 pF, up to 1 THz at 27 C:

| Closed switch, gate voltage | must be | Sumac | Sumac up to 0.0.3 | ngspice 47 | Xyce 7.10 |
|---|---|---|---|---|---|
| `nfet_g5v0d10v5` 1/0.5, 5 V | 64.4 uV | 63.8 uV | 0.1 uV | NaN | 154.7 uV |
| the same, 3.3 V | 64.4 uV | 63.5 uV | 0.1 uV | NaN | 78.6 uV |
| the same, 1.8 V | 64.4 uV | 62.9 uV | 48.9 uV | 48.9 uV | 48.8 uV |
| `nfet_01v8` 1/0.15, 1.8 V | 64.4 uV | 63.5 uV | 58.6 uV | 58.6 uV | 57.9 uV |
| `nfet_01v8_lvt` 1/0.15, 1.8 V | 64.4 uV | 63.4 uV | 55.3 uV | 55.3 uV | 54.8 uV |
| `pfet_01v8` 1/0.15, -1.8 V | 64.4 uV | 63.9 uV | 60.1 uV | 60.1 uV | 59.3 uV |
| `pfet_g5v0d10v5` 1/0.5, -5 V | 64.4 uV | 64.2 uV | 59.6 uV | 59.6 uV | 58.9 uV |

Two more things differ. Below 1 nS for each finger, that is below some 50 pA, ngspice makes the white noise of a BSIM4
channel too small whatever its version: at 7 pA an `nfet_01v8` 1/8 has 14 % of it. And with a card of version 4.6, which
is that of `pfet_20v0` in this kit, a transistor without current is far too loud in ngspice at high frequencies, whether
it is off or a long closed switch or a capacitor. The reasons are in [ngspice-numerics.md](spec/ngspice-numerics.md),
section 10.6.

**VDMOS.** On 23 cards of our own at -40, 27 and 125 C, up to 400 V and into breakdown, the currents and capacitances are
those of ngspice 47 within a millionth ([the table](../tests/kit/classic.md)). What differs:

| What | ngspice 47 | Sumac |
|---|---|---|
| the channel conducts from source to drain, with `lambda` | `1 + lambda vds` with a negative `vds`: 5 % less current than the other way, with `lambda=0.05` at 0.5 V | the size of `vds` counts, and both ways carry the same |
| far above the threshold | overflows at 709 times `ksubthres` | does not |
| charge of the gate | adds up steps with the mean of two capacitances | the charge of the two capacitances |
| `.ac` with quasi-saturation | leaves out that the resistance of the drain depends on the voltage: up to 3 % off | has it |
| `.ac` below the threshold with `theta` | the transconductance counts `theta` where the current does not: up to 1 % off | the slope of the current |
| `m=3` | `ibv` once, `gmin` once, flicker noise by the current of all three | as for three transistors |
| noise | that of the transconductance alone: a closed switch is silent. None of `rg`, `rb` and the diode, and `dtemp` does not count | all of them, at the temperature of the device |
| self-heating (`thermal`), soft recovery (`vp`) | there | refused by name |
| `cgdmax` below `cgdmin`, `bv=0`, `eg` below 0.1 eV | taken, or replaced with a warning | an error |

Of ngspice's own 18 examples for the VDMOS, 14 run to their end here. Their DC curves are within 0.05 % of ngspice's, but
for one that has `lambda` in reverse (0.5 %), and the node voltages of the four without a loop that switch are within 0.5 %
of their swing. `dcdc.sp`, a regulated converter, stopped after 10 of its 30 ms in ngspice 47, and ran through here. Up to
there the means of its output are within 0.02 % of each other.

**MOSFET level 1.** On 30 cards at -40, 27 and 125 C the currents and capacitances are those of ngspice 47 within a
millionth ([the table](../tests/kit/classic.md)). What differs:

| What | ngspice 47 | Sumac |
|---|---|---|
| a junction with more than 3 kT/q in reverse | carries all of its saturation current from there on, a jump of 5 %: 5e-16 A with the default `is` | the exponential law everywhere |
| `rd=0` or `rs=0` together with `rsh` | leaves the drain or the source unconnected: 0 A | no resistance there: 834 uA with `rd=0 rsh=10`, `kp=100u`, `vto=0.7`, W/L = 10 and 2 V on gate and drain |
| `rsh` with `nrd=0` | divides by zero, and the operating point fails | no resistance at that end |
| `l - 2 ld` of 0 or less | a warning, then a transistor of negative length | an error |
| charge of the gate | adds up steps with the mean of two capacitances: 19 % off its own converged value in [the switch above](#the-gate-of-level-1-moves-charge-that-no-transistor-moves), at the default tolerance | follows the way between two points |
| `.ac` with the body in forward bias | the transconductance of the body is not the slope of its own current: 4 to 28 % off at 0.3 V | the slope |
| `gmin` of a transistor with `m=3` | once | three times, as for three transistors |
| noise of a closed switch on 1 pF, where `sqrt(kT/C)` is 64.4 uV | 5e-5 uV, because the channel's noise is `(8/3)kT gm`; 64.1 uV with `nlev=3` | 64.1 uV with every `nlev` |
| noise of the junctions | none | shot noise |
| a parameter that it does not know | a warning | an error that names it |
| `rg`, `rb`, `rds`, `n`, `tt`, `jssw`, `pbsw` | passed over with a warning: ideal gate, `n=1`, no stored charge | count, as in PSpice, and a note says so |
| `lmin`, `lmax`, `wmin`, `wmax`, here and at levels 2 and 3 | ignored with a warning. Numbered cards are not found, and the run stops | choose among numbered cards, and warn where a size is outside |

**MOSFET level 2.** On 42 cards at -40, 27 and 125 C the currents and capacitances are those of ngspice 47 within a millionth
([the table](../tests/kit/classic.md)). What stands above about `rd=0` with `rsh`, `gmin`, the length, the charge of the
gate, noise and unknown names holds here, too. What else differs:

| What | ngspice 47 | Sumac |
|---|---|---|
| `vmax` without `nfs`, below the threshold | conducts: 16 uA at 0.4 V with a threshold of 0.8 V, `kp=50u`, `vmax=1e5` and W/L = 10 | nothing |
| the saturation voltage with `vmax` in channels of 5 um and more | that of slow carriers, up to 2 % too large, where its formula for the root of an equation misses it: 5e-4 of the current | the root |
| the same with the body more than 0.2 V in forward bias | off in shorter channels too, and near 0.7 V up to 3 times the current, with a jump | the root |
| `lambda` without `nsub`, where less than 0.25 um of the channel is left | the current falls to nothing with a jump | no jump |
| `.ac`, `.tf` and `.pz` with `vmax` | the conductance of the output is not the slope of its own current. An amplifier of eight such transistors has a gain of 12,622 in the `.dc` of both programs, and of 6,988 in ngspice's `.ac` at 1 Hz | the slope: 12,277 at 1 Hz, where the capacitor begins to count |
| `lambda`, `gamma`, `vmax`, `uexp`, `xj`, `nfs` or `delta` below 0; `ucrit` or `neff` of 0 | taken | an error |

**MOSFET level 3.** On 42 cards at -40, 27 and 125 C the currents and capacitances are those of ngspice 47 within a millionth
([the table](../tests/kit/classic.md)). What stands about level 1 with `rd=0` and `rsh`, `gmin`, the length, the charge of the gate, the body
in forward bias, noise and unknown names holds here, too. What else differs:

| What | ngspice 47 | Sumac |
|---|---|---|
| a junction in reverse | `1 + (3 vt / (e v))^3` in place of 1, 4e-4 of the leakage at 0.5 V and 125 C | the exponential law |
| `.ac`, `.tf` and `.pz` in saturation, where the channel gets shorter or `vmax` is given | the conductance of the output is not the slope of its own current: up to 10 % off, and 30 % where the layers of drain and source meet | the slope |
| `m=3` with `vmax`, some nanoamperes above the threshold | 0.13 % less current than three transistors | as three transistors |
| `badmos3` | the older form | a warning, and the newer form |
| `vmax`, `xj`, `nfs`, `delta`, `theta` or `kappa` below 0 | taken | an error |

**VBIC.** At the node voltages that ngspice 47 finds, the terminal currents agree within 1e-9 of the largest one, from
-40 to 125 C. Three habits of ngspice 47 are kept, and other simulators have others:

- A card with `rth` whose transistor has no fifth node does not heat it: 4.86 mA at 0.85 V and 3 V, where the same one
  with the node is 5.1 K warmer and carries 5.69 mA.
- What `rci`, `rbi`, `rbp` and `hrcf` are on a card that leaves them out is [not what the model's definition says](#vbic).
  A transistor with `area=10` carries 360 mA at 0.95 V and 0.3 V without them on its card, and 364 mA with all four at 0.
- A `cth` under 1e-12 J/K counts as 1e-12 J/K, and a fifth node that nothing heats has 1 W/K to ground: a source of 15 K
  on it gives 15 W.

Four things in ngspice 47 are to be known before whole circuits are compared:

- With `qco` above 0 its transient analysis is wrong while the collector is flooded: a term is missing where the charge
  under `qco` is stamped, so the result moves with the step. A transistor that was switched off out of saturation in
  10 ps had 0.899 V at its collector 40 ps later there and 0.692 V here, and with a longest step of 0.1 ps instead of
  0.02 ps ngspice stopped. Without `qco` both agree within 4e-4 of the swing.
- A pnp with `td` above 0 has wrong currents, or no operating point: 3.01 mA where the npn with the same card has
  0.0567 mA. Here the pnp is the mirror of the npn.
- `dtemp` on the line next to `temp` is added again by every further analysis of one circuit: `temp=60 dtemp=10` gives
  0.648 mA in the first `op`, as at 70 C, and 1.056 mA in the second, as at 80 C. Here both are at 70 C.
- With `td`, its `@q1[gm]` and `@q1[go]` leave out the delayed part of the current. Here they are the slopes of `ic` at
  rest.

The noise of a VBIC transistor is the same in both, within 1e-6 of the density from 1 Hz to 1 GHz, in the forward
region with an `area` of 1 and a card with `wbe=1` and without `re`, `rs` and the parasitic transistor (`isp`, `ibeip`).
Everywhere else ngspice 47 leaves something out or has it in the wrong place. The numbers are for the noise power of a
stage with one transistor at 27 C:

- The noise of `rbp` lies between the two ends of `re` there instead of `bp` and `cx`. **With `re` above 0 and no `rbp` on
  the card, whose default is 0.1 ohm, that is far too much**: a stage with `re=2` at 0.8 V has 24 % more noise. Without
  `re` the noise of `rbp` is not there at all.
- The noise of `rs` and of the current through the base of the parasitic transistor (`iccp`) is computed and left out of
  the density, though not out of the totals. For a saturated transistor with `isp=2e-16` that was 30 %.
- The base current that `wbe` below 1 puts outside `rbi` (`ibex`) has neither shot nor flicker noise. With `wbe=0.5` 19 %
  is missing, and 49 % at 10 Hz with `kfn=2e-12`.
- The current through the base makes the noise of its net amount, and the junctions of the collector (`ibc`) and of the
  substrate (`ibcp`) make none. In the forward region that is the same. A saturated stage lacks 51 %.
- Flicker noise grows with `m` and not as it should with `area`: with `afn=1.2` a transistor with `area=4` has 32 % more
  at 10 Hz than four side by side, which is the factor `4^(afn-1)`.
- `dtemp` on the card does not reach the noise of the resistances: with `dtemp=100` 6 % is missing. On the line of the
  transistor it does.

**Self-heating** agrees within 1e-7 at `tnom`, from 0.6 to 1.0 V with 300 and 1,000 K/W, up to a rise of 113 K. In these
six cases ngspice 47 is to be read with care:

- It applies the laws of the temperature twice, from `tnom` to the circuit and from there to the transistor. Only the
  plain powers and exponentials come out right. With `tnf`, `tavc`, `tvbbe1` or `tnbbe` its warm transistor is another one
  than its own with `dtemp` at the same temperature: 0.08 % less current at 125 C and a rise of 7.9 K. Here they are
  the same.
- In `.ac`, and so in `.noise`, the heat has the wrong sign. At 1 Hz the rise of one transistor falls by 0.749 K for each
  volt more at the collector, while its own `.dc` has it grow by 0.850 K. Here both say 0.850 K.
- With `tr` above 0 its transient analysis moves with the step when a transistor leaves saturation, and gets worse with
  shorter steps. In a stage that is 1.2 K warmer than the circuit the collector was at 319.8 mV, 0.57 ns after the input
  began to fall, with a longest step of 10 ps, at 308.7 mV with 0.5 ps and at 305.7 mV with 0.1 ps. Here it is at 319.7
  to 319.9 mV at a `reltol` from 1e-3 to 1e-6, and without self-heating both have 321 mV.
- A pnp gets a wrong rise, 0.816 K instead of 0.0138 K, or no operating point. Here it is the mirror of the npn, and the
  rise of both is positive.
- With `rs` and a current in the substrate a part of the heat is lost, `rs` times the square of that current: 18.2 uW
  with 40 ohms and 0.67 mA, 2.5e-4 of the rise.
- A transistor that does not heat itself may take the rise of one that does, whichever ngspice computed before it: with
  `selft=0` and a fifth node 3.02 mA instead of 2.64 mA, and with neither a fifth node nor `rth` on its card 4.37 mA
  instead of 1.60 mA beside one that is 30 K warmer. Alone, or in another order on the netlist, it is right.

The temperature of the noise is that of the device here, and that of the circuit in ngspice: a stage whose noise comes
from a base resistance of 2 kohm in a transistor 100 K warmer has 74 nV/sqrt(Hz) here and 64 there. Outside of -100 to
500 C ngspice goes on, to 127 mA at 627 C for a transistor whose sweep ends here at 427 C, the last step inside the range,
with a message.

An unknown name on a VBIC card is an error here; ngspice warns and goes on. The `gmin` of a transistor scales with its
size here and does not there: off at 3 V and with the default of 1e-12 S, a transistor with `area=10` passes 90 pA here
and 9 pA there. One more `gmin` inside the collector is left out here, which for a saturated transistor and a `gmin` of
1e-6 S is 5e-5 of its current.

**All other differences** that are meant are in [ngspice-numerics.md](spec/ngspice-numerics.md), section 10.6.

**Saved device values** have the names and, in `.op` and `.dc`, for MOSFETs also the values of ngspice. They differ on
purpose here:

* Conductances of diodes and bipolar transistors (`gd`, `gm`, `gpi` and so on) are those of the device. In a transient
  analysis ngspice adds terms of its integration method: for a diode with 5 ns transit time that is off, `gd` was 9.3e-8
  S in Sumac and 4.9e-2 S in ngspice, at the same 0.32 V.
* Capacitances of a MOSFET with respect to body and source are the derivatives of the charges. Those of ngspice are not
  quite (0.08 to 0.9 % off its own charges in the cases checked).
* `is` of a Gummel-Poon transistor is the current that flows into the substrate terminal. ngspice gives another sign and
  amount: -3.0001e-12 A in Sumac, +2.0001e-12 A in ngspice, where a source in series carries 3.0001e-12 A.
* In `.ac` they are the values at the operating point, at every frequency.
* `id` of a diode and `ic`, `ib`, `ie`, `is` of a bipolar transistor are refused in a deck with `.tran`, because the
  device knows only the part of the current that does not charge it. Put a 0 V source in series.

## The check

One command, one table, one exit status:

```sh
tools/check --quick
```

builds everything, runs the tests of the workspace and prints one digest over the results of some small circuits.
Without `--quick` it goes on: the tests of the Python package and of the judges and tools themselves, the co-simulation
adapters, circuits with known answers, what libraries of other simulators use, waveforms from files, the statistics of
the noise sources, transfer functions, sensitivities, poles and zeros (`tests/cards`: against formulas and stored
results of ngspice and Xyce), 50 power converters, rectifiers and charge pumps (`tests/power`: against ngspice with
short steps, textbooks and the law of flux), once with the default and once with `--preset fast`, the
[circuit families](#circuit-families) with `--preset fast`, the VBIC transistor against ngspice and eleven circuits of it against
stored results of ngspice (`tests/vbic`), random circuits that
[leave something open](#what-direct-current-leaves-open) (`tests/open`: against exact fractions, against what their
sources feed, and against slow rises), a transient benchmark against stored converged references, and two target
circuits. `--kit` adds every device of the SkyWater 130 kit and of GF180MCU against ngspice, SPICE's MOSFET levels 1 to 3
and the VDMOS and six VBIC transistors on cards of our own and the working devices of IHP's SG13G2 kit too, and those
of GF180MCU against the results that its foundry has published. `--jobs N` limits build jobs and test threads. When a part
fails, the names of what failed in it are printed, and the exit status is 1.

**Read the table, not only the exit status.** What cannot run here fails nothing, and has not passed either. The table
counts the tests that did not run apart from those that ran and passed, with a line for each thing that was missing. A
part in which nothing ran is `skipped`. The last line has the sum.

Two parts belong to the fuzzer, [`tests/fuzz`](../tests/fuzz/README.md): its own tests, and 240 random circuits that the
engine passes. A circuit that fails prints the command that shows it again. The fuzzer's README says what a finding
proves, and how to hold another engine against the thousand seeds whose outcome is known.

**One line says whether two machines compute the same.** The same commit gives the same results on every supported
platform, bit for bit ("Determinism" in [architecture.md](architecture.md)), and the part `same bits` prints a digest
over all of them: 48 small circuits in `tests/bits/decks` cover every source, element, model, integration method and
analysis, every function of expressions and of results, measurements, tables and a block of commands. Each runs in the
command with one thread and in the shared library with four. A second digest covers four circuits that need the SkyWater
kit, so that a machine without it can compare the first. If the line of another machine differs, its log
`target/check/same-bits.log` tells where:

```text
tools/check --quick --same-bits-as THEIR.log               # names the circuits that differ, and fails
python3 -B tests/bits/bits.py --compare THEIR.log MY.log   # the same for two logs that are there already
```

Then look at `cargo test --release -p sumac-num --test same_bits`. Its hashes never change: where one of them fails,
the processor, the emulator or the compiler computes something else than all others do. If they pass, there is a new way
to other bits in the source, and the first circuit that differs says where. The two digests stand in
`tests/bits/expected.txt`, and the part fails if others come out. A change of the engine that is meant to move a step
changes them, and writes the new ones there. The same part reads what the command and the library import from the
system. It fails if that includes a function of mathematics whose last bit is left to whoever writes the library, such
as `sin`; `fmod`, which macOS lends, is exact by its definition.

What it uses beyond Rust and Python 3, and what it skips without them:

| Missing | Skipped |
|---|---|
| a C or a C++ compiler | all 30 adapter tests |
| Verilator 5.046 or later, Icarus Verilog 13.0 or later ([how to get them](#getting-verilator-and-icarus)) | 22 of them |
| a Python in which [a model can run](#which-python-a-model-runs-in) | 9 of them |
| the SkyWater 130 kit | the benchmark, the target circuits, its devices, its two examples |
| the GF180MCU kit | its devices, the foundry's results, and inside the workspace tests one comparison, the three examples and what this manual says of them |
| the SG13G2 kit | its working devices, its two examples and what this manual says of it |
| `psp103.osdi`, [a model that ngspice needs](#the-model-that-ngspice-needs-for-sg13g2) | 72 of the 306 checks of the SG13G2 kit, those of its MOSFETs, MOS clamps and MOS capacitors, and three of the workspace tests |
| ngspice 47 | the VBIC transistor and its cards against it, SPICE's MOSFET levels 1 to 3 and the VDMOS, the devices of the kits, and some comparisons inside the workspace tests |

It looks for the kits and for ngspice in the folder that `SUMAC_REFEREE_ROOT` names, by default the one that holds the
clone: SkyWater 130 at `deps/open_pdks-sky130A/sky130A/`, GF180MCU at `deps/gf180mcu/fd_pr/` as a clone of the foundry's
repository or at `deps/gf180mcu/gf180mcuD/` as an installed kit, a clone of SG13G2 at `deps/ihp-sg13g2/` (or its three
HBT files `cornerHBT.lib`, `sg13g2_hbt_mod.lib` and `sg13g2_hbt_stat.lib` in `deps/ihp-sg13g2-models/`), ngspice at `install/ngspice/bin/ngspice`. Links will
do. For the tests and for `--kit`, `SUMAC_SKY130` (the file `sky130.lib.spice`), `SUMAC_GF180` (the clone, the
installed kit, or the folder with the model files in it), `SUMAC_IHP_HBT` (the folder with the three files, or a clone
of the kit; with the three files alone the part "IHP devices" is skipped), `SUMAC_PSP103_OSDI` ([a
file](#the-model-that-ngspice-needs-for-sg13g2)) and `SUMAC_NGSPICE` (the program) override these places. Only the
foundry's repository has its results.
`tools/first-run --ngspice` makes such a folder with ngspice and the SkyWater kit, and `tools/first-run --kit all` puts
the [other kits](#three-open-kits) into it. Then this is the whole check, but for the results of GF180MCU's foundry:

```text
SUMAC_REFEREE_ROOT="$PWD/target/first-run/root" tools/check --kit
```

On an Apple M3 Max, with everything installed but the spreadsheets of GF180MCU's foundry, the last state before version
0.1.2 ended in

```text
summary
  release build            pass      123 s  
  workspace tests          pass     1633 s  1712 ran and passed, 6 ignored
  same bits                pass        3 s  digest 5b9344d6d1a80bae of 48 decks; kit digest 9cada73f240396ce of 4 decks
  Python tests             pass        5 s  54 ran and passed
  fuzzer's own tests       pass       90 s  78 ran and passed
  fuzzer's fixed seeds     pass       39 s  240 ran and passed
  judge's own tests        pass       18 s  123 ran and passed
  corpus tools' tests      pass        0 s  38 ran and passed
  tools' own tests         pass       89 s  203 ran and passed, 1 did not run
                                            - this Python has no filter for archives
  targets' own tests       pass        0 s  51 ran and passed
  digests' own tests       pass        1 s  38 ran and passed
  kit tools' tests         FAIL        3 s  50 ran and passed, 1 failed
  foundry tool's tests     pass        1 s  10 ran and passed
  power judge's tests      pass        1 s  10 ran and passed
  adapter tests            pass       98 s  30 ran and passed
  known answers            pass        2 s  11 of 11 checks pass
  analyses and sources     pass       16 s  65 of 65 checks pass
  open circuits            pass       14 s  2000 circuits, 3920 decks, 0 wrong; 1000 circuits, 0 wrong; 100 circuits, 0 wrong
  power circuits           pass        7 s  50 runs: 48 right, 1 WRONG, 1 stop; 0 worse than expected
  power circuits (fast)    pass        7 s  50 runs: 48 right, 1 WRONG, 1 stop; 0 worse than expected
  circuit families (fast)  pass      274 s  of 1798 settings 0 are worse than expected, 5 better and 0 not in expected-fast.txt
  VBIC model               pass       21 s  317 of 317 comparisons with ngspice pass
  VBIC circuits            pass        1 s  11 circuits: 43 of 43 comparisons pass
  benchmark check          pass       98 s  32 of 32 checks pass
  target circuits          pass      174 s  62 of 62 checks pass: 23 of 23 known answers, 39 of 39 marks
  SKY130 devices           pass     1077 s  1249 of 1256 checks pass, 7 without a reference
  GF180 devices            pass       78 s  840 of 840 checks pass
  classic devices          pass       25 s  407 of 407 checks pass
  VBIC cards               pass        2 s  33 of 33 checks pass
  IHP bipolars             pass        7 s  33 of 33 checks pass
  IHP devices              pass       34 s  306 of 306 checks pass
  GF180 foundry            pass       17 s  1060868 comparisons with the foundry, 184 quantities, 58831 without a limit, without noise and the 10 V transistors, 0 bad
FAILED: 1 failed, 0 skipped, 32 parts; 1 tests did not run, see the table
```

The one failure is not one of Sumac. A test of the kit tools looked for `psp103.osdi` beside the kit and found the
one that `SUMAC_PSP103_OSDI` named. It passes in 0.1.2, with that variable and without it. The machine was busy with other
work, so take the times for their proportions. The second line contains the building of the tests. The part for the
devices of the SkyWater kit ran ngspice more than a thousand times, which is most of its 1077 seconds. Seven checks of
that kit have no reference, because ngspice cannot read one device of it. The test that did not run wants a newer Python
than the one that comes with macOS.

The counts grow as tests are added. The ignored tests measure time or want something that is not in the repository, such
as a folder of matrices or a patched ngspice.

**ngspice does not give the same digits on every platform**, and Sumac does. For the six VBIC cards at -40 C, 35 of 36
plots of ngspice 47 differ between its builds for arm64 and x86-64. Mostly it is the last digits of a current, but not
where a current is the small difference of large ones: behind 0.1 ohm at 5 V, 6.1 nA were off by 1.2e-13 A, 20 parts in a
million. So the comparisons of devices with ngspice allow what the last digit of the highest voltage makes in the
largest conductance inside the device. That is less than 1e-12 A for these cards, so a part in 100,000 of a milliampere
still fails. The limits stand at the head of each table in `tests/kit`.

**The VBIC transistor** runs in ngspice 47 and here on the same netlists: sweeps, small signals, noise and a fast edge, at
-40, 27 and 125 C. `tests/vbic/vbic.py` prints a line for each, and says where ngspice finds no answer. Self-heating is
compared at `tnom`. Thermal runaway needs no ngspice: 108 sweeps, npn and pnp, with 300 to 100,000 K/W, have to find a
solution at every point up to the first at which none exists, and to stop there with the reason. Where one exists is
counted along a temperature that a source gives.

`tests/vbic/circuits.py` needs no ngspice: its results for the eleven circuits are stored, and
`tests/vbic/make_references.py` computes them anew. For two circuits ngspice finds no operating point. There a pnp has
to be the mirror of an npn, and a differential amplifier has to agree with itself when its inputs change places. Every
circuit gives the same bits with 1, 4 and 16 threads.

**The target circuits** are a SAR converter and a phase-locked loop on SkyWater transistors, and every line that
`tests/targets/targets.py` prints is one of two kinds. A *known answer* has a bound that follows from the circuit and
the tolerance, and holds for any right simulator. A *mark* is a number that this engine has achieved, kept in
`tests/targets/marks.txt`. A build whose error is more than three times its mark, or whose steps or evaluations are more
than 1.25 times it, fails with `WORSE`: it is less accurate on these circuits than the engine before it, or costs more.
Then

- a change that is meant to trade one for the other moves the mark, in a commit of its own that says why:
  `tests/targets/targets.py --record --work DIR PROGRAM` for the full run, and the same with `--quick` for what
  `tools/check` runs;
- anything else is a regression, also if all known answers pass.

How sharp these marks are was measured, and it is less than one would wish: a tolerance three times looser fails three
of the 39 marks, one that is twice as loose a single one. `tests/targets/marks.py` has the numbers, and
`targets.py --help` says how faults are planted to test the checker.

### The model that ngspice needs for SG13G2

ngspice 47 has no PSP 103 of its own. It loads a compiled one, `psp103.osdi`, and IHP's kit has the Verilog-A for it and
not the file. Without it the part "IHP devices" says `72 not compared: no psp103.osdi` behind the checks that pass, and
the last line of `tools/check` repeats the number. Sumac still has to run these devices.

The source is the folder `ihp-sg13g2/libs.tech/verilog-a/psp103` of IHP's repository. `--kit ihp` fetches the models
only, so take a clone. We compiled it with OpenVAF-Reloaded 24.0.3, which is a program of its own, in the folder
`verilog-a`:

```text
openvaf-r -D__NGSPICE__ -o psp103.osdi psp103/psp103.va
```

The kit's own `openvaf-compile-va.sh` does this for all its models and puts the files into `libs.tech/ngspice/osdi`,
beside the folder with the models. The checks take the file that `SUMAC_PSP103_OSDI` names, else the one in that place,
else `install/ngspice/lib/ngspice/psp103.osdi` in the folder of `SUMAC_REFEREE_ROOT`.

## Circuit families

The wrong answers have a check of their own, because their job is to be wrong until somebody mends them:

```sh
python3 -B tests/families/families.py --check "$F"
```

It runs all 72 families, compares every verdict with `expected.txt`, names what is worse and what is better, and exits
with 1 if anything is worse. Where Sumac is wrong, the list says why. The references that ngspice computes are kept in
the folder that `SUMAC_FAMILIES_WORK` names, so the first run takes about five minutes and later ones about one.
Families that need ngspice or the kit are skipped by name where there is none; `SUMAC_REFEREE_ROOT` says where both
are, as for [the check](#the-check). `expected.txt` was made with our own build of ngspice 47 on macOS. On a PC with
Ubuntu 22.04 every verdict on the 1,706 cases that version 0.1.0 had was the same. (Up to version 0.0.4 one case was
worse on every Linux, `sky: coil n=0.01 0.01`: the current of a diode on a steep edge.)

One family, here the charge pumps, with every setting printed:

```sh
python3 -B tests/families/families.py --family pump --all sumac="$F"
```

What a judge looks at, what it allows and why is said at its family in `families.py`. The judges have judges, too: one
part of `tools/check` hands each of them records that are right and records in which one thing is wrong. When the engine
has become better, this writes the new table (it needs ngspice and the kit). It keeps the reasons, and puts a `?` where
one has to be written:

```text
python3 -B tests/families/families.py --ngspice --table tests/families/expected.txt sumac="$F"
```

## Measuring

Small circuits whose answer follows from the equations, and the list of the benchmark:

```sh
python3 -B tests/truth/truth.py --work "$W/truth" "$F"
python3 -B tests/referee/referee.py list
```

With the kit:

```sh
ROOT="${SUMAC_REFEREE_ROOT:-$PWD/..}"
(cd tests/referee && SUMAC_REFEREE_ROOT="$ROOT" SUMAC_REFEREE_WORK="$W/referee" python3 -B referee.py check --lib ng,comb --sumac "$F")
python3 -B tools/wp.py --work "$W/wp" --cases ring31 --reltols 1e-3 --repeats 3 new="$F"
```

`referee.py` compares waveforms with stored converged references. With `run` and `report` it also measures accuracy and
time against ngspice and Xyce and writes the tables to `BASELINE.md` beside it; none is published here, because the last
one was made with an engine that has changed since. `wp.py` measures the solver's time at equal *true* error, which is
the only fair way to compare the speed of two simulators; give it two builds as `old=PATH new=PATH`. Timing on a shared
machine needs interleaved repeats and the load average, and it records both.

## Processors

Sumac computes with fused multiply-add everywhere: the proof that a solution of the sparse solver is good rests on it
([sparse-lu.md](spec/sparse-lu.md), section 4.9). Every AArch64 processor has it. On x86-64 a build needs the level
x86-64-v3 (FMA and AVX2), which processors have had since 2013 to 2015. One that has AVX only, made since 2011, needs
[a build of its own](#older-processors).

* **In this repository** `.cargo/config.toml` sets that level, `cosim/host` included. BMI2, which belongs to the level,
  is left out: test programs compiled to it crash under Rosetta. It is for whole numbers only and changes no result.
* **From another workspace** Cargo does not read that file. If you build these crates there, put the same lines into a
  `.cargo/config.toml` of your own, or set `RUSTFLAGS="-C target-cpu=x86-64-v3 -C target-feature=-bmi2"`. Without FMA
  `sumac-num` does not compile, and says so. A `RUSTFLAGS` that is set replaces the flags of the file, here too.
* **On a processor that lacks what the build needs** the command stops with a message and exit code 1, and
  `sumac_circuit_create` gives `SUMAC_ERR_UNSUPPORTED` and a null pointer, for which `sumac_circuit_error` has the
  reason. Rust programs that use the crates directly should do what `crates/sumac-cli/src/main.rs` does with
  `processor::check_or_exit`.
* **Under Rosetta**, with which Docker on a Mac with Apple silicon runs x86-64, both refuse in the same way: use an
  image for arm64 there. Rosetta 2 (macOS 26.0) loses a number where two maxima follow each other in the form to which
  compilers bring `f64::max`. Before `sumac-num` tested for that, a regulator on its threshold came out with 447 rows
  in place of 8,328, its output 55 mV too high, and exit code 0. Under QEMU the same program gives all 8,328, and to the
  last bit those of arm64. The test is `computes` in `crates/sumac-num/src/processor.rs`; it needs no change when Apple
  mends this.

### Older processors

Intel's Sandy Bridge and Ivy Bridge (2011 to 2013) have AVX, but neither FMA nor AVX2. For these, and others like them:

```sh
export RUSTFLAGS="-C target-cpu=x86-64-v2 -C target-feature=+avx --cfg sumac_software_fma"
cargo build --release
```

`tools/first-run` does so by itself where it finds such a processor and `RUSTFLAGS` is not set. `tools/check` and
`cargo test` need the variable. Keep it set: without it cargo builds everything again, for the newer processors.

`--cfg sumac_software_fma` puts a function of our own (`crates/sumac-num/src/software_fma.rs`) in the place of the
instruction. It rounds once, as the instruction does, so the results have the same bits as everywhere else, and the
digests of `tools/check` can be compared. It costs time: on an Apple M3 Max, which can run both, the nine transient
benchmarks took 3.5 to 6.2 times as long with it, 5.1 times in the geometric mean. A laptop of 2012 (Core i7-3820QM, Ivy
Bridge, 2.7 GHz, Arch Linux) with the engine of version 0.0.5 took 10.3 s for the ring of 31 stages and 81 s for the
thousand transistors, one thread, in as many steps and evaluations as a processor with the instruction. Where there is a
choice, use the usual build. Nothing takes this one by accident, because without the flag `sumac-num` still does not
compile for a processor without FMA. Without AVX the command stops with a message, as above.

The flag alone, `RUSTFLAGS="--cfg sumac_software_fma"`, does the same on arm64. That is of use only to test the function
with all circuits there are, on a processor whose own instruction can say what is right.

## Linux

Any machine with Docker can run the check in a container:

```text
tools/linux-check                       # this commit, in rust:1.100-bookworm
tools/linux-check BRANCH -- --quick     # another one; what follows -- goes to tools/check
```

It clones the commit freshly into the container, runs `tools/check` there as an ordinary user, passes on its exit
status, keeps the logs and removes the container. If this machine has checked the same commit, it also compares the
digests of the two. Changes that are not committed are not in the clone. `--help` lists the options.

It was run in these images on an Apple M3 Max, each with 4 processors and 7 GB of memory. A release build does not need
more. The table was made with the engine before the present step control. The present one has passed on macOS and on the
machines below. In these images it has not been run, but for the adapter tests in `debian:sid-slim`.

| Image, platform | Rust | Python | C compiler | glibc | Result |
|---|---|---|---|---|---|
| `rust:1.100-bookworm` (Debian 12), arm64 | 1.100.1 | 3.11 | GCC 12.2 | 2.36 | passes |
| `rust:1.89-bookworm` (Debian 12), arm64 | 1.89.0 | 3.11 | GCC 12.2 | 2.36 | passes |
| `debian:sid-slim`, arm64, with Verilator 5.048, Icarus 13.0, ngspice 47 | 1.99.1 | 3.14 | GCC 16.2 | 2.44 | passes, nothing skipped |
| `rust:1.89-slim-bullseye` (Debian 11), arm64 | 1.89.0 | 3.9 | GCC 10.2 | 2.31 | passed, without adapter tests; its packages are no longer offered |
| `rust:1.100-slim-bookworm`, x86-64, tested through QEMU 7.2 | 1.100.1 | 3.11 | GCC 12.2 | 2.36 | passes, without the adapter tests of Verilator and Icarus |

So the lowest versions seen to work are those of the fourth line. The adapters want newer ones:

* **Verilator 5.046** is the first with `--sched-zero-delay`. Debian 12 has 5.006, Debian 13 and Ubuntu 26.04 have
  5.032, and Ubuntu 26.10 has 5.048 ([what to do before that](#getting-verilator-and-icarus)).
* **Icarus 13.0**: 12.0 (Debian 13, Ubuntu 24.04 and 26.04) and 11.0 (Debian 12, Ubuntu 22.04) do not report that an
  output goes from Z to 1, so `build.py` refuses them. Neither may be let through for the models that do work: the
  waveform would be wrong without an error.
* **Python** needs a shared library and `Python.h`: [which one is taken](#which-python-a-model-runs-in).
* **glibc 2.34** is needed for a simulator process to be shielded from files that the program around it has open. With
  an older one it inherits them, and the test for that cannot pass. There, a C program also needs `-ldl` to link.

The third line of the table was made with

```text
tools/linux-check --image debian:sid-slim --install "cargo git python3-dev g++ make verilator iverilog ngspice" -- --kit
```

and the last one with

```text
tools/linux-check --platform linux/amd64 --image rust:1.100-slim-bookworm --install "git python3 python3-dev g++ make"
```

On an arm64 machine that command gives only the compilers to what Docker uses there, and all that is tested to QEMU,
because Rosetta computes wrong numbers (see [Processors](#processors)). One target circuit takes 39 minutes that way, so
`tools/check` allows more time when it tests through an emulator.

**On a real x86-64 processor** 0.1.2 passed the whole check with `--kit`, all 32 parts: on a PC with an Intel Core
i7-13700KF and Ubuntu 22.04, in the usual build. The digests were those of the Mac. For the SG13G2 kit 232 of the 306
comparisons were made, and none was bad: 72 wanted `psp103.osdi`, which was not there, and [for two](#sg13g2) ngspice
finds no solution on that processor. Seven tests did not run: four of the workspace, which wanted that file or GF180MCU
where `tools/first-run` puts it, and three of the tools, which wanted clippy, a Mac, or the kits as clones.

**Version 0.1.0** passed it there as well, all the 29 parts that it had, in the usual build and in the one for [older
processors](#older-processors): on a PC with an Intel Core i7-13700KF, with Ubuntu 22.04, GCC 11.4, Rust 1.101,
Verilator 5.054 and Icarus 13.0. The digests were those of the Mac in both builds. None of the 1,256 comparisons of the
SkyWater kit's devices with ngspice was bad, none of the 840 of the GF180MCU kit's, and none of those with its foundry's
results. Two tests did not run there: one looks for the GF180MCU kit where `tools/first-run` puts it, and clippy is not
installed on that machine. The families are no part of that check. Their verdicts there are the ones in the list, in
both builds. (Seven of the comparisons have no reference, there as everywhere, because ngspice cannot read one device of
the kit.) Version 0.1.1 has not been run on that PC, and 0.1.2 not in the build for older processors.

**Without a container and an emulator** `tools/first-run --all`, and so the check with the SkyWater kit but without
every kit device against ngspice, has passed on these machines:

* version 0.1.0 on GitHub's machines, on 30 December 2026: Ubuntu 24.04 on x86-64 (Intel Xeon 6973P-C, 51 minutes) and
  on arm64 (Neoverse-N2, 56 minutes), and macOS 15 on a virtual Apple M1 (94 minutes). On each 23 parts passed, none
  failed and none was skipped. 26 tests did not run, most of them of models in Verilog, for which those machines have no
  simulator that will do;
* the same version there in containers of Debian unstable, on x86-64 and arm64, with Verilator 5.048 and Icarus 13.0:
  all 30 adapter tests, so the models in Verilog and Python, and nothing else;
* version 0.0.5 on GitHub's Ubuntu 24.04 with an AMD processor. No later version has run on one: GitHub picks the
  machine, and the last time it was the Intel;
* version 0.0.4 on a PC with an Intel Core i7-13700KF and Ubuntu 22.04, with conda first in the `PATH`.

**Also tried**, on Debian unstable with everything installed: a clone that cannot be written to, in a folder with a
blank in its name, with the build elsewhere (`CARGO_TARGET_DIR`); a user that `/etc/passwd` does not know; `TMPDIR` not
set; `LANG` and `LC_ALL` set to `de_DE.UTF-8`, where the decimal point is a comma. All of the check passes with nothing
skipped. With `setlocale` called first the command gives the same results to the last bit, and the tests of the C
interface and of the Python package pass. On Debian 12 the check passes with one processor (`--cpus 1`), and with
ngspice 47 built from its source `--kit` gives the same results as on macOS, from a kit on a file system that tells
upper from lower case. With `TMPDIR` on a place that cannot be written to the check fails and says why: Rust's doc
tests, one test of the command and `iverilog` need a temporary folder.

**`tools/first-run`** was tried on bare arm64 containers of Ubuntu 22.04, 24.04 and 26.04, which have Python 3.10, 3.12
and 3.14 but neither a compiler nor Rust. The commands that it prints were all they needed, and `--all` ends well on
each of them; on macOS 26 `--ngspice` does. On 22.04 `--all` was also tried with conda first in the `PATH`: models in
Python then run in Ubuntu's own. The two commands that its report names for the rest were run there too: no check of a
kit device is bad, and of the families one case was worse, as [on every Linux](#circuit-families) then. On 24.04 it was
also tried without git and `lscpu`, from an unpacked archive in a folder with a blank in its name, with
`CARGO_TARGET_DIR` relative and `LANG` set to `de_DE.UTF-8`, beside Ubuntu's own older Rust and ngspice, and by an agent
that had nothing but the prompt in the README. Killed in the middle of a download, of unpacking or of building ngspice
it goes on when it is started again, and without a network it still builds Sumac and runs the examples.

**The same bits?** Yes: the same commit gives the same results on macOS, on Linux on arm64 and on Linux on x86-64, bit
for bit, with any number of threads. What that covers says "Determinism" in [architecture.md](architecture.md). The
digests of `same bits` have shown it on an Apple M3 Max with macOS and on the PC above, for version 0.1.0 and for the
state just before 0.1.2: they agree in all 48 circuits, which were 47 in 0.1.0, and in the four that need the kit. (The
logs that we kept of GitHub's machines do not have the digests.) What a netlist measures and prints has been compared
between numbers of threads, not yet between machines. The engine before the present step control, with the same
mathematics, was compared at more length, with macOS on the M3 Max as the reference. "Same" means every bit of all
names, axes and values, and the same steps, evaluations, messages and exit status:

| | Linux on arm64 | Linux on x86-64 |
|---|---|---|
| How | Debian 12, Rust 1.100.1 and 1.89.0 | Debian 12, Rust 1.100.1, through QEMU 7.2 |
| `same bits` of `tools/check` | same | same |
| the 16 circuits of the benchmark, each with both libraries | 32 of 32 same | 32 of 32 same |
| the families of hard circuits, as many as there were | 1,399 of 1,399 same | 1,399 of 1,399 same |
| the devices of the SkyWater kit | 1,256 of 1,256 same | 1,256 of 1,256 same |
| the runs of the target circuits (`--quick`) | 94 of 94 same | 94 of 94 same |
| the 45 matrices of [sparse-lu.md](spec/sparse-lu.md), section 11 (`bench --bits`) | 45 of 45 same | 45 of 45 same |

Some 2,500 circuits that were written or drawn at random to find a difference gave none either. They are not in the
repository. With 1, 2, 3, 5 and 8 threads the 32 runs of the benchmark are the same on macOS. A build without
optimisation and one for exactly that processor (`-C target-cpu=native`) give the same digests too. Neither the program
nor the library for x86-64 has an instruction whose result is up to the maker of the processor, like the estimates
`rcpps` and `rsqrtps` or the x87 unit's `fsin`.

None of this would hold with the functions of the systems. Of 200,000 arguments `tan` has another last bit on macOS than
on Linux for 35 %, `sin` for 2 %; `hypot` differs between Linux on arm64 and on x86-64 for 13 %; and `acosh` of Rust
itself between versions 1.89 and 1.100 for 44 %, by up to 512 units in the last place. That is why Sumac has its own
(`crates/sumac-num/src/real.rs`), and why a numeric test that fails on one platform only is a defect to be found:
Sumac, the compiler or the processor computes something else there.

What looks at results has bits of its own. The averages that `tests/targets` prints differ in the 15th digit between
Python 3.11 and Python 3.12 or later, whose `sum()` makes up for rounding, although the raw files are the same.

**Threads.** A processor limit of a container counts: with `--cpus 4` on 16 processors Sumac uses at most 4.

**Windows** was never tried, and `sumac-cosim` uses `std::os::unix` and will not build there.

## Reporting a finding

A finding is useful when somebody else can repeat it. Open an
[issue](https://github.com/analogjedi/sumac-sim/issues/new/choose); the form asks for all of this:

1. **The deck**: the whole netlist, as small as still shows it, and any files that it includes (name the kit and the
   corner).
2. **The command**: the exact command line or calls, the commit (`git rev-parse HEAD`), the platform, and any `SUMAC_`
   variables that are set.
3. **What you expected, and why**: from the circuit equations or a closed form where possible; otherwise from ngspice 47
   or another simulator with its settings, run again at a tighter tolerance to show that its answer has converged.
4. **What came out**: the message, or the signal, time and value.

A wrong number without an error is the most serious kind: say so in the first line. If you send the mending as well,
[CONTRIBUTING.md](../CONTRIBUTING.md) says how. A defect that we know and have not mended yet gets a row in
`tests/families/expected.txt`, where everybody can see it.

## License

Sumac is under the Mozilla Public License 2.0 ([`LICENSE`](../LICENSE)), copyright D. Jamie Haas and contributors
([`COPYRIGHT`](../COPYRIGHT)). [`THIRD-PARTY.md`](../THIRD-PARTY.md) lists every part that translates the work of
others, follows it or holds data from it, with its terms and the place of its notice. **What follows describes those
texts for somebody who builds the kernel into an application. It was written by engineers and is not legal advice: read
the texts, and have a lawyer read them before you ship.**

**What the MPL asks.** It goes file by file.

* Sumac's files stay under the MPL, with your changes to them (section 3.1). Section 1.10 counts as a modification also
  "any new file in Source Code Form that contains any Covered Software", so a file of yours into which you copy a part
  of one of Sumac's is under the MPL too. If you distribute the kernel inside a built application, the source of these
  files "must also be made available", and you "must inform recipients of the Executable Form how they can obtain a copy
  of such Source Code Form by reasonable means in a timely manner, at a charge no more than the cost of distribution to
  the recipient" (section 3.2). In our reading, publishing your changed copy of the repository and naming its address in
  the application is one way to do that.
* Your own files need not be published. Section 3.3: "You may create and distribute a Larger Work under terms of Your
  choice, provided that You also comply with the requirements of this License for the Covered Software." An application
  that reaches the kernel through the C interface (from C, C++ or Swift) or through the Python package, from files of
  its own, is such a work in our reading, and may be closed.
* The license notices in the files stay as they are (section 3.4), and the license you give for the application may not
  take away what the MPL gives its recipients for Sumac's files (section 3.2).

**What the Berkeley BSIM terms add.** The BSIM4 and BSIM3 transistor models are translations of code developed by the
UC Berkeley BSIM Research Group, and every build of the kernel contains them (`crates/sumac-bsim4`,
`crates/sumac-models/src/bsim3.rs`).
Their terms are in `crates/sumac-bsim4/LICENSE-BSIM4` and `crates/sumac-models/LICENSE-BSIM3`. They allow one "to
modify, copy, and redistribute the software and documentation, both within the user's organization and externally",
under four restrictions, of which three need something done:

* "In any product based on the software, the users agree to acknowledge the UC Berkeley BSIM Research Group that
  developed the software. This acknowledgment shall appear in the product documentation." So the documentation of the
  application names the group.
* "The users agree not to charge for the University of California code itself but may charge for additions, extensions,
  or support." What this means for an application that is sold and contains the kernel is a question for a lawyer, and
  it has not been answered.
* "The users agree to reproduce any copyright notice which appears on the software on any copy or modification of such
  made available to others." In our reading the two files above therefore go with the application.

The fourth is "to obey all U.S. Government restrictions governing redistribution or export of the software".

**What the Si2 Compact Model Coalition terms for PSP 103 and JUNCAP 200 add.** The PSP 103.8.2 MOSFET and JUNCAP 200.6.2
junction model (`crates/sumac-psp103`) is a translation of the Verilog-A reference files co-developed by NXP
Semiconductors, Delft University of Technology, and CEA (with earlier work by NXP Semiconductors and Arizona State
University). Their copyright notice and the Silicon Integration Initiative (Si2) Compact Model Coalition In-Code
Statement stand verbatim in `crates/sumac-psp103/LICENSE-PSP103`. The statement grants "a perpetual, irrevocable,
worldwide, non-exclusive, royalty-free license" and the right "to modify, copy, and redistribute the software and
documentation, both within the user's organization and externally", under four restrictions:

* "The users agree not to charge for the NXP Semiconductors, Delft University of Technology, and CEA-developed code
  itself but may charge for additions, extensions, or support." What this means for an application that is sold and
  contains the kernel is a question for a lawyer, as with the Berkeley terms, and it has not been answered.
* "In any product based on the software, the users agree to acknowledge NXP Semiconductors, Delft University of
  Technology, and CEA that developed the software. This acknowledgement shall appear in the product documentation." So
  the documentation of the application names the three.
* "Redistributions to others of source code and documentation must retain the copyright notice, disclaimer, and list of
  conditions." So the file stays with the source.
* "Redistributions to others in binary form must reproduce the copyright notice, disclaimer, and list of conditions in
  the documentation and/or other materials provided with the distribution." In our reading the text of the file therefore
  goes with the application.

**Other notices that go with a built kernel**, in our reading: the license of ngspice, parts of which the kernel
restates or follows, asks that "Redistributions in binary form must reproduce the above copyright notice, this list of
conditions and the following disclaimer in the documentation and/or other materials provided with the distribution"
(`crates/sumac-models/LICENSE-VBIC`, `crates/sumac-bsim4/NOTICE`, `crates/sumac-models/NOTICE`,
`crates/sumac-circuit/NOTICE`), and the logarithm keeps the notice of Sun Microsystems (`crates/sumac-num/NOTICE`). The
files `LICENSE-SKY130` concern test data only, which no build of the kernel contains.

In short, and in our reading, an application that contains the kernel shows, where its users find such things: that it
contains Sumac under the MPL and where the source of Sumac as it was built is to be had; the acknowledgments of the UC
Berkeley BSIM Research Group and of NXP Semiconductors, Delft University of Technology, and CEA; and the text of
`LICENSE`, of `COPYRIGHT` and of the notice files that `COPYRIGHT` names, except the three for test data.
