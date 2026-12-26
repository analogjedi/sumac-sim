# Sumac manual

What Sumac reads, runs and writes, what it refuses, and what it still gets wrong. The [README](../README.md) says what
it is and why it exists; [architecture.md](architecture.md) says how it works inside.

If you read one section, read [Known limits and defects](#known-limits-and-defects). The rule of this engine is "Right,
or an honest stop. Never a wrong waveform with exit code 0." The present record is: of 1,706 cases built to break it,
53 come back wrong with exit code 0. Of these 38 belong to `method=gear` and `trbdf2`, which you have to ask for. That
section says what they are and what the others are, how far off, and what you can do about it.

Paste the command blocks in order into one shell, at the root of a clone. That is how we tested them, in zsh on macOS
and in bash on Debian. They need Rust, a C compiler and Python 3. Where one needs more, the line above it says so.

- Start: [Build](#build), [The first five minutes](#the-first-five-minutes)
- Use: [Command line](#command-line), [Netlist dialect](#netlist-dialect), [Measurements, tables and
  spectra](#measurements-tables-and-spectra), [Devices](#devices), [Many values in one
  netlist](#many-values-in-one-netlist), [Commands in the netlist](#commands-in-the-netlist), [GF180MCU](#gf180mcu),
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
`--all` it also builds ngspice 47 to race against and runs [the check](#the-check), which makes it 10 to 30 minutes. It
installs nothing, names what is missing, keeps to `target` (but for ngspice, where the path has a blank in it), and ends
with a report in `target/first-run`, whose first lines say what was not tested here. The rest of this section goes by
hand.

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

Three more are made of a foundry's transistors: a ring oscillator, an operational amplifier and a charge pump, in
[`examples/gf180/`](../examples/gf180). They need the kit [GF180MCU](#gf180mcu).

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
| `--stats FILE` | writes sizes, times and work done, as JSON |
| `--reltol X` | overrides the netlist's relative tolerance (default 1e-3) |
| `--temp C` | overrides the circuit temperature |
| `--param NAME=VALUE` | overrides a top-level `.param`; may be repeated |
| `--alter NAME=VALUE` | overrides a value of the netlist: of a device (`r1=2k`), a parameter of one (`'m1[w]=3u'`) or of a model (`'rm(tc1)=1m'`); may be repeated |
| `--bin-width per-finger` or `total` | says which width picks a transistor's model bin (default per-finger, as foundry kits expect) |
| `--threads N` | sets the threads: the steps of a sweep run side by side on them, a single run uses them for its devices. The result has the same bits for any number |
| `--json` | prints the results as one JSON object, for a program to read |
| `--quiet` | prints no results and no notes; warnings and errors still appear |
| `--write-outside` | lets the netlist write files outside the current folder |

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
```

`--raw` and `--stats` refuse to overwrite the deck or a file it includes; so do the C and Python ways of writing a raw
file. A run that is refused leaves no file and does not touch an older one. One that ran but computed nothing says so
and leaves no raw file, not even an older one, whose results would look like its own.

**With the SkyWater 130 kit.** The kit is not in this repository. We use the open_pdks build `sky130A`, release
[ff08c23d](https://github.com/fossi-foundation/ciel-releases/releases/tag/sky130-ff08c23db8359afce3f134c454e7930586d0641c)
of [ciel](https://github.com/fossi-foundation/ciel). `SKY130` below is the folder in it that holds `sky130.lib.spice`.
File names in a netlist may contain `$NAME` and `${NAME}` from the environment. This block needs the kit. If
`tools/first-run` has downloaded it, say `export SUMAC_REFEREE_ROOT="$PWD/target/first-run/root"` first:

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

The widths and lengths are in micrometers, because the kit sets `.option scale=1.0u`.

**With GF180MCU**, the open 180 nm kit of GlobalFoundries: see [below](#gf180mcu).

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
| `.include`, `.lib file section` | supported, relative to the including file; `~` and `$NAME` are expanded, and a variable that is not set is an error |
| `.ic`, `.nodeset`, `ic=` on C and L | supported. `.ic` holds nodes in the operating point that starts a `.tran`, or sets them with `uic`. `.op`, `.dc` and `.ac` do not look at `.ic`. `ic=` counts only with `uic`; without it, it is ignored in silence. All of this is as in ngspice |
| `ic=` on M, D, Q | on M it is read. On D and Q it is refused; use `.ic` |
| `.temp` | one value is the temperature. Several are a run for each of them, as in LTspice; ngspice takes none of them and stays at 27 C. Of two cards the last counts, with a warning. Inside a subcircuit the card is refused: ngspice applies it to the whole circuit |
| `.options` | `temp tnom reltol vntol abstol chgtol gmin trtol itl1 itl2 itl4 threads seed scale wnflag`, `method` (`trap`, `gear`, `trbdf2`), `maxord` (order 2 only), `rshunt`, `cshunt`, `stability` ([0, 1 or 2](#a-state-that-does-not-last)). Given twice, the value that ngspice counts is used and a warning names both places: the first card for `scale`, `seed`, `cshunt` and `wnflag`, the last for the others (details in [ngspice-numerics.md](spec/ngspice-numerics.md), section 1.5). `rseries` is refused. Any other option: **ignored with a warning** |
| `.save`, `.probe` | choose what is recorded; without them it is every node voltage and the current of every V, L, E and H. A name that does not exist is skipped with a warning. `@dev[quantity]` records a value inside a device; a quantity the device does not have is refused |
| `.meas`, `.measure`, `.print`, `.four`, `.fourier` | [measurements, tables and spectra](#measurements-tables-and-spectra) of signals and expressions, which are recorded for them as well |
| `.plot` | records its signals. Nothing is drawn, and a warning says so |
| `.control` ... `.endc` | carried out: [Commands in the netlist](#commands-in-the-netlist) |
| `.csparam` | hands a number of the netlist to the `.control` block |
| `.tf`, `.sens`, `.pz`, `.disto`, `.pss`, `.hb`, `.width` | **ignored with a warning** |
| `.alter`, `.data`, `.connect`, `.hdl`, unknown cards | refused |

**Random numbers.** `agauss`, `gauss`, `aunif`, `unif` and `limit` draw from `.options seed=` (1 unless you say
otherwise). The same seed draws the same numbers on every machine, and adding a device does not change those of the
others. A `.param` is drawn once and keeps its value. One run is one sample, so a Monte Carlo series is a [sweep over
the seed](#many-values-in-one-netlist). The numbers are not those of ngspice, their distribution is. In the SkyWater kit
the sections `tt_mm` and its kin give every transistor its mismatch. The section `mc` has no card for some sizes, and
there Sumac stops with a message, as ngspice does.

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

## Devices

| Element | Notes |
|---|---|
| R, C, L, K | values, `.model` for R and C, `tc1`, `tc2`, `ic`; on R also `tc=a b` and `noise=0`, on the line or in the model, and `ac=`, another value for `.ac` and `.noise` (refused next to an expression with a voltage or a current in it). Expressions: `r={...}`, `c={...}` and, for a charge, `q={...}`. A resistor makes noise however its value is given. An inductance that depends on a voltage or a current is refused, and so is a coupling beyond 1 |
| V, I | DC, AC, `pulse`, `sin`, `exp`, `pwl`, `sffm`, `am`, `external` (driven by the program). `dc` without a value is 0, with a warning. Two values of a `pwl` at one time are an edge of a thousandth of the time to the next point, with a warning. Refused: `pwl file=`, `trnoise`, `trrandom` |
| E, F, G, H | linear, `poly` (several coefficients without the word are read as `poly(1)`, with a warning), `table` (also between two nodes), `value=`. On G these take `m=`; on E they do not, because any number of copies give the same voltage. Refused by name: `laplace`, the gates and any other form |
| B | behavioral `v=` and `i=`; `time` works, and so does `ddt` in a current. Refused: `idt`, `ddt` in a voltage, `laplace` |
| S, W | switches with a threshold and a hysteresis |
| D | levels 1 and 3 |
| Q | Gummel-Poon (level 1). VBIC and the others are refused |
| M | BSIM4 and BSIM3, see below. Levels 1, 2, 3, VDMOS and all others are refused, and so is a model without a level |
| J, Z, T, O, P, U, Y, A, N | refused: JFET, MESFET, transmission lines, XSPICE code models, compiled Verilog-A |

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
parameters at all: the sizes `w l nf ad as pd ps nrd nrs sa sb sd`, and `mf` or `mult` equal to 1 or to `m`. A net that
no device is on is left out, as in ngspice.

**What makes noise in `.noise`**, each at the temperature of its device and for all of its `m` copies:

| Device | Noise |
|---|---|
| R | `4kT/R` with the resistance at the operating point, a number or an equation, or with that of `ac=`. No thermal noise if it is 0 or below, and a warning says so. Flicker noise with `kf` and `af` in its model |
| S, W | `4kT` times the conductance of the state that the switch is in |
| D, Q | shot noise of each junction and, in Q, of the current through the base; flicker noise with `kf` and `af`; the series resistances |
| M | thermal and flicker noise of the channel by the equations of its model; the resistances that the model puts at drain, source, gate and body; shot noise of the two junctions |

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

## GF180MCU

The open 180 nm kit of GlobalFoundries has 82 devices: transistors for 3.3, 5, 6 and 10 V, resistors, bipolar
transistors, diodes, MOS and MIM capacitors. Sumac reads it as it is published.

**Where it is.** The models are the folder `models/ngspice` of the foundry's repository
[globalfoundries-pdk-libs-gf180mcu_fd_pr](https://github.com/fossi-foundation/globalfoundries-pdk-libs-gf180mcu_fd_pr);
we used it at commit 84d7b62. A kit that ciel or open_pdks installs has the same files in `gf180mcuD/libs.tech/ngspice`,
in older releases with the ending `.ngspice`. The kit is not in this repository. This block needs it:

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
  "fast mode": the charge of the doubler [below](#measure-charge-in-the-netlist) is 16 % too high with it.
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
  waveform viewer does. The mean currents of 32 sources in eight circuits (converters, pumps, a loop, a reference)
  come out within 0.083 % at the default `reltol` of 1e-3 and within 0.013 % at 1e-4. That holds for a time of 64 steps
  or more, such as a few periods of a switching regulator. Over 10 steps it may be some `reltol` more: 0.8 % for half a
  period of a sine at 1e-3. For a current that is small against what the same source delivered shortly before, put a
  source of 0 V into its branch and read that.
* **Two kinds of averages are less right than that.** A current that conduction turns round within a step: the current
  that a sine gives to a bridge of diodes with a constant load was up to 2.5 % too small in the mean at 1e-3 and 1.0 %
  at 1e-4. A largest step of a thousandth of the period helps, and so does a [meter](#measure-charge-in-the-netlist),
  which was within 0.4 % at 1e-3. And a power or an rms value of waves, which comes from a product and misses what both
  signals bend between the rows: with a print step as long as the period a sine gives a resistor 2.3 % too little power
  at 1e-3, 0.19 % at 1e-4 and 0.02 % at 1e-5, and with one of a fiftieth 0.26 % at 1e-3. The power of a constant supply
  is as right as its current.
* **A row within a step is no measurement of that moment.** The current there is as high as the charge needs. In a
  first step after a corner that may be a third of the peak away from what flows.
* **For the value of a signal at a moment use `--points-only`**: a peak current, a delay, two files compared row by row.
  The steps are the same, and every row is one at which the circuit was solved. Averages from such a file are worse, up
  to 5 % off in the same circuits, at 1e-3 and at 1e-4.

The C and Python interfaces hand on all rows and do not say yet which of them are points. In Rust, `Plot::marks` says
it, and `Plot::only_points` leaves the others out.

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

If a number matters, run once more with a tolerance ten times tighter and see whether it stays.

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

The record: [`tests/families/expected.txt`](../tests/families/expected.txt) lists 1,706 cases from 66 families of small
circuits. 1,625 come out right, 28 stop with a message and 53 give a wrong result with exit code 0. As a rule, right
means within 20 times `reltol`, which is 2 % at the default tolerance, of a closed form, of the circuit's own equation
or of ngspice at tight tolerances. The circuits were collected because one simulator or another failed on them, so the
share says nothing about yours. The kinds do.

38 of the wrong ones use `method=gear` or `method=trbdf2`, which you have to ask for, and are right with the default
method. That leaves 15. Of the 53, 18 warn of something, as a rule that a node jumps, but no warning says that the
result is wrong. Of the 15 only 2 do.

### Would you notice?

Run the deck a second time, with a tenth of the tolerance (`--reltol 1e-4`) and a tenth of the longest step (TMAX, the
fourth number of `.tran`), and lay the two plots on top of one another. That is a good habit and no proof. On the 53
wrong cases of our own list the second plot moves away from the first by more than 20 times `reltol` in 45. In the other
8 the two agree, and both are wrong. A second run at a hundredth and a fiftieth shows one more of them.

Nor are settings a cure. This many of these cases come out right with

| Setting | of the 15 with the default method | of the 38 with `gear` and `trbdf2` |
|---|---|---|
| a tenth, a hundredth, a thousandth of `reltol` | 3, 5, 7 | 11, 21, 20 |
| a tenth, a fiftieth of the longest step | 14, 15 | 7, 13 |
| a tenth of both | 15 | 17 |
| a hundredth of `reltol` and a fiftieth of the longest step | 15 | 25 |
| the default method | | 38 |

So the longest step is the better cure of the two, and it pays to know which kind of trouble you are in.

### Where to be careful

| What you read | Where | How far off | What helps, and what does not |
|---|---|---|---|
| **Charge, energy, efficiency** from the rows of a file made with `method=gear`, `method=trbdf2` or `--points-only`. (With the default method and all rows they are right, [but for two kinds of averages](#rows-of-a-transient-analysis).) | sources that drive capacitors through fast edges: charge pumps, gate drivers, switched capacitors, logic supplies | with `gear` and `trbdf2` 15 to 42 % for one period of a diode doubler with 10 ns edges, up to three times the charge if its clock jumps, 18 to 24 % in a loop of nothing but a source and capacitors; with `--points-only` up to 5 % | the default method and all rows, or [a meter in the netlist](#measure-charge-in-the-netlist) |
| **What flows for less than a step**: the tip of a rectifier's current, shoot-through, the peak of a tunnel diode | no charge is stored where it flows, and the voltage passes through its band between two rows | 41 to 73 % of the tunnel diode's peak, and up to 23 % of its charge. A diode that conducts for 3 % of each period was missed altogether at 1e-3, and 28 % off at 1e-4 | a longest step that is shorter than the pulse. A tolerance alone is no cure |
| **What a device does and takes back** within one step | a comparator or an expression with a comparison that passes its threshold twice before the step ends | of 32 changes in one circuit 28 happened at 1e-3 and 20 at 1e-5, and what they drive ended 30 % and 14 % too low | a longest step that is shorter than the pulse. No tolerance helps |
| **The line behind the first row after a corner** | a diode or a clamp takes over within microseconds after a corner of a source, and nothing stores charge | the rows are right, but the line from one to the next is off by 73 to 79 % of the swing at 1e-2 and 1e-3 and by 41 % at 1e-4 | a tenth of the longest step, or `--reltol 1e-5` |
| **An oscillation that has to grow** | nothing disturbs the circuit; or its gain comes up slowly and it has no sharp resonance; or a [warning](#a-state-that-does-not-last) says that it was not decided whether something grows | it stays at rest. In the first case a note says so, in the second one does if the circuit is still like that at the end | a kick when it is awake, or a longest step of a thirtieth of the period |
| **The ringing of a tank that nothing drives**, after hundreds of periods | an LC tank, a crystal after a kick | the period is right to 0.002 %, but at 1e-3 the amplitude is 1 % low after 100 periods, 22 % after 2,000, and nothing is left after 3,900 | `--reltol 1e-4`, or a longest step of a fiftieth of the period |
| **Which of two comparators acts first** | both watch one node without any capacitance, which jumps past both thresholds in no time, and the first one would take their input away from the second | the second one acts as well: always with thresholds 10 % apart or less, in 8 of 12 cases with 30 % | [10 pF at that node](#give-a-bare-node-its-capacitance). No tolerance helps |
| **What lies between two events** that are closer than 5e-12 of the time since 0 s | two edges or switches 1 fs apart after 1 ms | they come out 4.9 fs apart | a tenth of the longest step |

A switch or a comparator acts within a picosecond after its control has passed the threshold: 0.7 to 1.0 ps late with
controls of 100 V/s to 1 MV/s. One without hysteresis in a loop chatters, as an ideal one must: a sigma-delta modulator
without a clock wrote 2,300 to 35,000 rows for each microsecond. Ctrl-C ends that. 10 mV of hysteresis made the rows 65
to 100 times fewer. An RC of 100 ns behind the comparator made them ten times fewer in one of two loops, one of 10 ns
did not help, and with one of 1 ns the run did not end in 100 seconds.

**Resistors with less than 0 ohms.** The equation of a kit for a resistor is made for some volts. That of `res_xhigh_po`
in the SkyWater kit turns negative at several hundred, so the equations of a circuit can have a second solution, exact and
nonsense, such as -699 V in a bias generator with a 3.3 V supply. Sumac puts such a solution aside and searches again. If
it finds no other, a warning names the resistors: do not use the result then. It cannot judge a circuit in which a
resistor with an equation has less than 0 ohms at 0 V already, as a negative resistance that is meant. There
the first solution counts, without a word.

### Power converters

`tests/power` has forty converters, rectifiers and charge pumps as designers draw them. What is judged are means over
the last whole periods: the output, the current of the supply, a crest where that is what counts. They must be within 10
times `reltol` of a reference with short steps.

| `reltol` | Right | Wrong | Stops |
|---|---|---|---|
| 1e-3, the default | 38 | 1 | 1 |
| 1e-4 | 39 | 0 | 1 |
| 1e-5 | 35 | 3 | 2 |

- The one that is wrong at 1e-3 is a charge pump of six SkyWater transistors, `doubler-cross-sky5v`. Its supply gives
  1.7 % less than at 1e-4 and its output is 0.2 % low: every period adds its error to the last.
- The three at 1e-5 have the current of their supply 0.014 to 0.028 % off, and all voltages right: `flyback-mains`,
  `phase-shifted-bridge` and `dickson-sky5v`. A tolerance below 1e-4 buys little in such a circuit.
- `boost-nor-latch` stops at every tolerance, and `half-bridge` at 1e-5, both at 0 s. [The section on
  stops](#stops-although-there-is-an-answer) says why and what helps.

**Two grounds.** The far side of an isolated converter needs some way to ground: a resistor of up to a megohm, and best
10 pF beside it, less than most transformers have between their windings. A flyback had 7.545 to 7.547 V at its output
whether 1 ohm or 1 gigohm lay between its grounds, at 1e-3, 1e-4 and 1e-6. Other circuits stop on the way without the 10
pF, as a rule with 10 megohms or more. Tied by something else, it may stop at 0 s. [Both are among the known
stops](#stops-although-there-is-an-answer).

**Notes about resonances.** A converter is another circuit after every edge of its switches. Of the forty none gets a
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
| Bipolar transistor, saturated, as a closed switch | 0.69 to 1.17 with the cards of the kit, because the emission coefficients `nf` and `nr` are not 1 there. With both at 1 it is right |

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
1 nF and 10 nF on a 5 V clock of 100 kHz with edges of 10 ns draws 24.21 nC in `.tran 1u 85u`:

| `reltol` | all rows of i(vdd) | with `--points-only` | with `method=gear` | with `method=trbdf2` | the meter |
|---|---|---|---|---|---|
| 1e-2 | 24.38 nC | 34.19 nC | 25.88 nC | 27.37 nC | 24.21 nC |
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
- **`time step too small at t = ...`**, for two behavioral voltage sources that read each other's output and nothing
  else, such as a comparator with hysteresis made of them: they stop where they should switch. A resistor between one
  source and the node that the other one reads cures it. Coils that start with `uic` and a coupling of 0.9999999 or more
  may stop like this at 0 s: 10 of 399 random circuits with such coils did at the default tolerance, 23 at 1e-5.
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

  If nothing is wrong, give `.tran` the longest step that the message names, and save only what you need: that step
  makes at least 20 million points, 160 MB for each signal. The simulator cannot know that a burst will end: an
  oscillator of 2 GHz that was awake for the first 50 us of a quiet run of 10 ms stopped at 19 us, after 5 of its 13
  million points. Nor can it know that you do want to watch a ring of 1.5 GHz for a millisecond. But count first: at 100
  points for each period that is 150 million points, or 1.2 GB for each signal.
- **`operating point did not converge`** can mean that the circuit has none that would hold. Check the sign of the
  feedback first.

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
resistance that turns negative on the way delivers power without a word.

### What is taken without a question

- Negative inductances and capacitances are taken as they are. (Couplings that no coils can have are refused, also where
  only three or more windings together show it.)
- An operating point is a solution of the DC equations. Whether [it would last](#a-state-that-does-not-last) is looked
  at, but not whether it is the one you mean, if there are several.

### What is not there

- The cards, devices and source forms that the [two](#netlist-dialect) [tables](#devices) call refused or ignored.
- No periodic steady state and no harmonic balance.
- `@device[quantity]` exists for MOSFETs, diodes, bipolar transistors, behavioral sources and voltage sources only.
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
the library has, 0.4 here. It will change before 1.0.

**Threads.** Different handles may be used from different threads at once; one handle by one thread at a time. A call on
a handle that is in use (from another thread, a signal handler or a progress callback) gives `SUMAC_ERR_STATE`. The
arrays of a finished result may be read by any number of threads. The library may start worker threads of its own
(`sumac_circuit_set_option(c, "threads", n)`), and reads netlists on a helper thread with a 32 MiB stack.

**Errors arrive in two stages.** `sumac_circuit_load_file` / `_string` read the text and report what cannot be read.
What the circuit cannot contain (an unsupported device or model, for instance) is reported by the first call that uses
it: `sumac_circuit_run` or `sumac_sim_create`. Check both. If one fails, `sumac_circuit_warning` has what had been
noticed about the netlist until then, and the cause is often there: a card that was skipped, or taken for the title.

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

**Reading vectors.** A result holds plots, one per analysis and two for noise, in the order of the analysis cards in the
netlist. Find a plot by its name, not by a fixed index: `Operating Point`, `DC transfer characteristic`, `AC Analysis`,
`Noise Spectral Density Curves`, `Integrated Noise`, `Transient Analysis`. Two analyses of one kind give two plots of
the same name; `sumac_result_plot_analysis` (in Python `Plot.analysis`) gives the position of the analysis card a plot
is from. Signals are named as in ngspice: `v(out)`, `i(v1)`, `time`, `frequency`, `onoise_spectrum`, `inoise_spectrum`,
`v(onoise_total)`, `v(inoise_total)`. A complex plot (AC) holds alternating real and imaginary parts, `2 * points`
doubles. Pointers live as long as the result.

**Is it stable?** `sumac_sim_stability` says whether the circuit [can stay](#a-state-that-does-not-last) in the state
that it is in, and `sumac_sim_growing` gives frequency, rate and signals of each deviation that grows. What a run has to
say about that is among its warnings. An application should show them: an oscillator at rest looks like a result.

**Stepping and co-simulation.** `sumac_sim_propose` solves a step without committing it, so the caller can look
(`sumac_sim_interpolate`), shorten it, and only then `sumac_sim_commit`. Committed time never goes back.
`sumac_sim_control` hands an independent source to the program and `sumac_sim_set_source` moves it along a ramp;
sources marked `external` in the netlist are handed over from the start (`sumac_sim_external` lists them). This is how
a digital model or a controller written in the host language is coupled in. The C interface does not expose the Verilog
co-simulation of `cosim/`; [cosim.md](spec/cosim.md) describes that protocol (sections 4 and 9).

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

`run()` does a single run. For a netlist with a `.step` or a `.control` block there is `simulate()`, which gives one
step after the other ([sweeps.md](sweeps.md#from-python-c-and-rust) and
[control.md](control.md#from-python-c-and-rust) have examples). `sweep.py` runs a circuit that is built in code for a
series of values, and `closed_loop.py` steps a transient with a controller written in Python. `Circuit.warnings` has the
warnings of the last run and what it says about [states that do not last](#a-state-that-does-not-last);
`circuit.simulation().stability()` asks for one. An exception has in `warnings` what had been noticed about the netlist
before it, and Python 3.11 and later print that below the message.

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
| `.save @m.x1...[gm]` | supported for M, D, Q and B, and `[i]` of a V source; a quantity that the device does not have, such as `@r1[i]`, is refused. A `.control` block may ask for the current of a resistor all the same. What the values mean is said below |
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

**All other differences** that are meant are in [ngspice-numerics.md](spec/ngspice-numerics.md), section 10.6.

**Saved device values** have the names and, in `.op` and `.dc`, for MOSFETs also the values of ngspice. They differ on
purpose here:

* Conductances of diodes and bipolar transistors (`gd`, `gm`, `gpi` and so on) are those of the device. In a transient
  analysis ngspice adds terms of its integration method: for a diode with 5 ns transit time that is off, `gd` was 9.3e-8
  S in Sumac and 4.9e-2 S in ngspice, at the same 0.32 V.
* Capacitances of a MOSFET with respect to body and source are the derivatives of the charges. Those of ngspice are not
  quite (0.08 to 0.9 % off its own charges in the cases checked).
* `is` of a bipolar transistor is the current that flows into the substrate terminal. ngspice gives another sign and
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
adapters, circuits with known answers, forty power converters, rectifiers and charge pumps (`tests/power`: against
ngspice with short steps, textbooks and the law of flux), random circuits that
[leave something open](#what-direct-current-leaves-open) (`tests/open`: against exact fractions, against what their
sources feed, and against slow rises), a transient benchmark against stored converged references, and two target
circuits. `--kit` adds every device of the SkyWater 130 kit and of GF180MCU against ngspice, and those of GF180MCU
against the results that its foundry has published. `--jobs N` limits build jobs and test threads. When a part fails, the
names of what failed in it are printed, and the exit status is 1.

**Read the table, not only the exit status.** What cannot run here fails nothing, and has not passed either. The table
counts the tests that did not run apart from those that ran and passed, with a line for each thing that was missing. A
part in which nothing ran is `skipped`. The last line has the sum.

Two parts belong to the fuzzer, [`tests/fuzz`](../tests/fuzz/README.md): its own tests, and 240 random circuits that the
engine passes. A circuit that fails prints the command that shows it again. The fuzzer's README says what a finding
proves, and how to hold another engine against the thousand seeds whose outcome is known.

**One line says whether two machines compute the same.** The same commit gives the same results on every supported
platform, bit for bit ("Determinism" in [architecture.md](architecture.md)), and the part `same bits` prints a digest
over all of them: 32 small circuits in `tests/bits/decks` cover every source, element, model, integration method and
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
to other bits in the source, and the first circuit that differs says where. The digests themselves are pinned nowhere:
every change of the engine that moves a step changes them. The same part reads what the command and the library import
from the system. It fails if that includes a function of mathematics whose last bit is left to whoever writes the
library, such as `sin`; `fmod`, which macOS lends, is exact by its definition.

What it uses beyond Rust and Python 3, and what it skips without them:

| Missing | Skipped |
|---|---|
| a C or a C++ compiler | all 30 adapter tests |
| Verilator 5.046 or later, Icarus Verilog 13.0 or later ([how to get them](#getting-verilator-and-icarus)) | 22 of them |
| a Python in which [a model can run](#which-python-a-model-runs-in) | 9 of them |
| the SkyWater 130 kit | the benchmark, the target circuits, its devices |
| the GF180MCU kit | its devices, the foundry's results, and inside the workspace tests one comparison, the three examples and what this manual says of them |
| ngspice 47 | the devices of both kits, and some comparisons inside the workspace tests |

It looks for the kits and for ngspice in the folder that `SUMAC_REFEREE_ROOT` names, by default the one that holds the
clone: SkyWater 130 at `deps/open_pdks-sky130A/sky130A/`, GF180MCU at `deps/gf180mcu/fd_pr/` as a clone of the foundry's
repository or at `deps/gf180mcu/gf180mcuD/` as an installed kit, ngspice at `install/ngspice/bin/ngspice`. Links will
do. For the tests and for `--kit`, `SUMAC_SKY130` (the file `sky130.lib.spice`), `SUMAC_GF180` (the clone, the
installed kit, or the folder with the model files in it) and `SUMAC_NGSPICE` (the program) override these places. Only
the foundry's repository has its results.
`tools/first-run --ngspice` makes such a folder with all of this but GF180MCU. Clone that into it, or name it with
`SUMAC_GF180`, and this is the whole check:

```text
SUMAC_REFEREE_ROOT="$PWD/target/first-run/root" tools/check --kit
```

On an Apple M3 Max, with everything installed but the spreadsheets of GF180MCU's foundry, this ends in

```text
summary
  release build         pass       46 s
  workspace tests       pass      703 s  1277 ran and passed, 6 ignored
  same bits             pass        2 s  digest 65c844633d005bad of 33 decks; kit digest 9f003b37b65f90b0 of 4 decks
  Python tests          pass        4 s  45 ran and passed
  fuzzer's own tests    pass       67 s  78 ran and passed
  fuzzer's fixed seeds  pass       30 s  240 ran and passed
  judge's own tests     pass       11 s  117 ran and passed
  corpus tools' tests   pass        0 s  38 ran and passed
  tools' own tests      pass       51 s  122 ran and passed
  targets' own tests    pass        0 s  51 ran and passed
  digests' own tests    pass        0 s  30 ran and passed
  kit tools' tests      pass        2 s  34 ran and passed
  foundry tool's tests  pass        0 s  10 ran and passed
  power judge's tests   pass        0 s  6 ran and passed
  adapter tests         pass       58 s  30 ran and passed
  known answers         pass        0 s  3 of 3 checks pass
  open circuits         pass       11 s  2000 circuits, 3920 decks, 0 wrong; 1000 circuits, 0 wrong; 100 circuits, 0 wrong
  power circuits        pass        8 s  40 runs: 38 right, 1 WRONG, 1 stop; 0 worse than expected
  benchmark check       pass      119 s  32 of 32 checks pass
  target circuits       pass      214 s  62 of 62 checks pass: 23 of 23 known answers, 39 of 39 marks
  SKY130 devices        pass       33 s  1249 of 1256 checks pass, 7 without a reference
  GF180 devices         pass       45 s  840 of 840 checks pass
  GF180 foundry         pass        6 s  1060868 comparisons with the foundry, 184 quantities, 58831 without a limit, without noise and the 10 V transistors, 0 bad
OK: 0 failed, 0 skipped, 23 parts
```

The machine was busy with other work, so take the times for their proportions. A first build takes minutes longer. The
parts for the devices of the two kits found the results of ngspice from an earlier run in `$T/check`. The first time
they wait for ngspice, which took about 20 minutes here for the SkyWater kit alone. Seven of its checks have no
reference, because ngspice cannot read one device of the kit.

The counts grow as tests are added. The ignored tests measure time or want something that is not in the repository, such
as a folder of matrices or a patched ngspice.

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

## Circuit families

The wrong answers have a check of their own, because their job is to be wrong until somebody mends them:

```sh
python3 -B tests/families/families.py --check "$F"
```

It runs all 66 families, compares every verdict with `expected.txt`, names what is worse and what is better, and exits
with 1 if anything is worse. Where Sumac is wrong, the list says why. The references that ngspice computes are kept in
the folder that `SUMAC_FAMILIES_WORK` names, so the first run takes about five minutes and later ones about one.
Families that need ngspice or the kit are skipped by name where there is none; `SUMAC_REFEREE_ROOT` says where both
are, as for [the check](#the-check). `expected.txt` was made with our own build of ngspice 47 on macOS. On a PC with
Ubuntu 22.04 every verdict was the same. (Up to version 0.0.4 one case was worse on every Linux, `sky: coil n=0.01 0.01`:
the current of a diode on a steep edge.)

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
* **On a processor that lacks what the build needs** the command stops with a message and exit code 1, and `sumac_circuit_create` gives
  `SUMAC_ERR_UNSUPPORTED` and a null pointer, for which `sumac_circuit_error` has the reason. Rust programs that use
  the crates directly should do what `crates/sumac-cli/src/main.rs` does with `processor::check_or_exit`.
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
digests of `tools/check` can be compared. It costs time: where there is a choice, use the usual build. Nothing takes this
one by accident, because without the flag `sumac-num` still does not compile for a processor without FMA. Without AVX
the command stops with a message, as above.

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
PC below, and has not been run in these images yet.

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

**On a real x86-64 processor** the whole check passes with `--kit`, all 23 parts of it: on a PC with an Intel Core
i7-13700KF, with Ubuntu 22.04, GCC 11.4, Rust 1.101, Verilator 5.054 and Icarus 13.0. The digests are those of the Mac,
and none of the 1,256 comparisons of the kit's devices is bad. The families are no part of that check. Their
verdicts there are the ones in the list.
(Seven of the comparisons have no reference, there as everywhere, because ngspice cannot read one device of the kit.)

**Without a container and an emulator** `tools/first-run --all`, and so the check with the SkyWater kit, has passed on
these machines:

* version 0.0.4 on a PC with an Intel Core i7-13700KF and Ubuntu 22.04, with conda first in the `PATH`;
* version 0.0.4 on GitHub's machines: x86-64 (AMD) and arm64 with Ubuntu 24.04, where the models in Verilog ran as well,
  and Apple silicon with macOS 15.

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
for bit, with any number of threads. What that covers says "Determinism" in [architecture.md](architecture.md). This
version has shown it with the digests of `same bits`, on an Apple M3 Max with macOS and on the PC above: they agree in
all 33 circuits and in the four that need the kit. What a netlist measures and prints has been compared between numbers of
threads, not yet between machines. The engine before the present step control, with the same mathematics, was compared
at more length, with macOS on the M3 Max as the reference. "Same" means every bit of all names, axes and values, and the
same steps, evaluations, messages and exit status:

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

**Other notices that go with a built kernel**, in our reading: the license of ngspice, parts of which the kernel
restates or follows, asks that "Redistributions in binary form must reproduce the above copyright notice, this list of
conditions and the following disclaimer in the documentation and/or other materials provided with the distribution"
(`crates/sumac-bsim4/NOTICE`, `crates/sumac-models/NOTICE`, `crates/sumac-circuit/NOTICE`), and the logarithm keeps
the notice of Sun Microsystems (`crates/sumac-num/NOTICE`). The files `LICENSE-SKY130` concern test data only, which no
build of the kernel contains.

In short, and in our reading, an application that contains the kernel shows, where its users find such things: that it
contains Sumac under the MPL and where the source of Sumac as it was built is to be had; the acknowledgment of the UC
Berkeley BSIM Research Group; and the text of `LICENSE`, of `COPYRIGHT` and of the notice files that `COPYRIGHT` names,
except the three for test data.
