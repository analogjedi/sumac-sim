# Sumac manual

What Sumac reads, runs and writes, what it refuses, and what it still gets wrong. The [README](../README.md) says what
it is and why it exists; [architecture.md](architecture.md) says how it works inside.

If you read one section, read [Known limits and defects](#known-limits-and-defects). The rule of this engine is "Right,
or an honest stop. Never a wrong waveform with exit code 0." The present record is: of 1,706 cases built to break it,
374 come back wrong with exit code 0. Most of those are currents and charges, and that section says which ones, by how
much, and what you can do about it.

Paste the command blocks in order into one shell, at the root of a clone. That is how we tested them, in zsh on macOS
and in bash on Debian. They need Rust, a C compiler and Python 3. Where one needs more, the line above it says so.

- Start: [Build](#build), [The first five minutes](#the-first-five-minutes)
- Use: [Command line](#command-line), [Netlist dialect](#netlist-dialect), [Devices](#devices), [Time steps and
  tolerances](#time-steps-and-tolerances), [Known limits and defects](#known-limits-and-defects)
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

Four netlists in [`examples/`](../examples) need no foundry kit. Each begins with a comment that says what to look for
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

The last one warns that `v(sw)` jumps. So it does: its switches are ideal. Warnings go to standard error, do not change
the exit code, and are worth reading.

## Command line

`sumac run <deck>` runs every analysis in the netlist. `sumac --version` and `sumac --help` do what they say. There
are no other subcommands. The command prints how many points it computed, and no values: those are in the raw file.
Without `--raw` the results are discarded.

| Exit code | Meaning |
|---|---|
| 0 | every analysis has a result |
| 1 | an error in the netlist, in a file or in an analysis; the message on standard error says where |
| 2 | wrong usage |
| 3 | a bug in the simulator; please [send it](#reporting-a-finding) |
| 130 | stopped with Ctrl-C; the raw file holds what was computed until then |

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
| `--stats FILE` | writes sizes, times and work done, as JSON |
| `--reltol X` | overrides the netlist's relative tolerance (default 1e-3) |
| `--temp C` | overrides the circuit temperature |
| `--param NAME=VALUE` | overrides a top-level `.param`; may be repeated |
| `--bin-width per-finger` or `total` | says which width picks a transistor's model bin (default per-finger, as foundry kits expect) |
| `--threads N` | sets the threads for numerical work; the result has the same bits for any number |
| `--quiet` | leaves out the line for each analysis; warnings and errors still appear |

One example of each:

```sh
"$F" run "$W/rc.cir" --raw "$W/rc.raw"
"$F" run "$W/rc.cir" --stats "$W/rc.json" && cat "$W/rc.json"
"$F" run "$W/rc.cir" --reltol 1e-5
"$F" run "$W/rc.cir" --temp 85
"$F" run "$W/rc.cir" --param rload=2k
"$F" run "$W/rc.cir" --bin-width total
"$F" run "$W/rc.cir" --threads 1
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

## Netlist dialect

A deck means what it means to ngspice in its `hsa` mode, the mode that the SkyWater kit ships. The exceptions are listed
at the top of [`crates/sumac-netlist/src/lib.rs`](../crates/sumac-netlist/src/lib.rs); most of them give a warning or
an error where they matter. The first line is the title: a card on it is not read, and a warning says so. As in ngspice,
a first line that starts with `.inc`, or with `.lib` and names a file and a section, is read all the same. Names ignore
case. Comments are lines that begin with `*`, and what follows `$`, `;` or `//` behind a card. The two tables below were
made by running a deck for each entry.

| Card | What happens |
|---|---|
| `.op`, `.dc` (nested, `temp` as a target), `.ac`, `.noise`, `.tran` (start, longest step, `uic`) | run |
| `.param`, `.func`, `.subckt`/`.ends`, `.model`, `.global`, `.if`/`.elseif`/`.else`/`.endif` | supported |
| `.include`, `.lib file section` | supported, relative to the including file; `~` and `$NAME` are expanded, and a variable that is not set is an error |
| `.ic`, `.nodeset`, `ic=` on C and L | supported. `.ic` holds nodes in the operating point that starts a `.tran`, or sets them with `uic`. `.op`, `.dc` and `.ac` do not look at `.ic`. `ic=` counts only with `uic`; without it, it is ignored in silence. All of this is as in ngspice |
| `ic=` on M, D, Q | on M it is read. On D and Q it is refused; use `.ic` |
| `.temp` | one value; two on a card are refused (sweep with `.dc temp`). Of two cards the last counts, with a warning. Inside a subcircuit the card is refused: ngspice applies it to the whole circuit |
| `.options` | `temp tnom reltol vntol abstol chgtol gmin trtol itl1 itl2 itl4 threads seed scale wnflag`, `method` (`trap`, `gear`, `trbdf2`), `maxord` (order 2 only), `rshunt`, `cshunt`. Given twice, the value that ngspice counts is used and a warning names both places: the first card for `scale`, `seed`, `cshunt` and `wnflag`, the last for the others (details in [ngspice-numerics.md](spec/ngspice-numerics.md), section 1.5). `rseries` is refused. Any other option: **ignored with a warning** |
| `.save`, `.print`, `.plot`, `.probe` | choose what is recorded; without them it is every node voltage and the current of every V, L, E and H. A name that does not exist is skipped with a warning. `@dev[quantity]` records a value inside a device; a quantity the device does not have is refused |
| `.control` ... `.endc` | **skipped with a warning; nothing in it runs**, so `alter`, `alterparam`, `meas` and sweeps written there have no effect. A deck whose analyses are all inside it fails with "no analysis was asked for" |
| `.meas`, `.measure`, `.four`, `.tf`, `.sens`, `.pz`, `.disto`, `.pss`, `.hb`, `.width`, `.csparam` | **ignored with a warning** |
| `.step`, `.alter`, `.data`, `.connect`, `.hdl`, unknown cards | refused |

**Random numbers.** `agauss`, `gauss`, `aunif`, `unif` and `limit` draw from `.options seed=` (1 unless you say
otherwise). The same seed draws the same numbers on every machine, and adding a device does not change those of the
others. A `.param` is drawn once and keeps its value. One run is one sample, so a Monte Carlo series is a loop over
seeds. The numbers are not those of ngspice, their distribution is. In the SkyWater kit the sections `tt_mm` and its kin
give every transistor its mismatch. The section `mc` has no card for some sizes, and there Sumac stops with a message,
as ngspice does.

If you build an application on Sumac, show its warnings to your users: several of these rows change what they think was
run.

## Devices

| Element | Notes |
|---|---|
| R, C, L, K | values, `.model` for R and C, `tc1`, `tc2`, `ic`; on R also `tc=a b` and `noise=0`, on the line or in the model, and `ac=`, another value for `.ac` and `.noise` (refused next to an expression with a voltage or a current in it). Expressions: `r={...}`, `c={...}` and, for a charge, `q={...}`. A resistor makes noise however its value is given. An inductance that depends on a voltage or a current is refused, and so is a coupling beyond 1 |
| V, I | DC, AC, `pulse`, `sin`, `exp`, `pwl`, `sffm`, `am`, `external` (driven by the program). `dc` without a value is 0, with a warning. Refused: `pwl file=`, `trnoise`, `trrandom` |
| E, F, G, H | linear, `poly` (several coefficients without the word are read as `poly(1)`, with a warning), `table` (also between two nodes), `value=`. On G these take `m=`; on E they do not, because any number of copies give the same voltage. Refused by name: `laplace`, the gates and any other form |
| B | behavioral `v=` and `i=`; `time` works, and so does `ddt` in a current. Refused: `idt`, `ddt` in a voltage, `laplace` |
| S, W | switches with a threshold and a hysteresis |
| D | levels 1 and 3 |
| Q | Gummel-Poon (level 1). VBIC and the others are refused |
| M | BSIM4 and BSIM3, see below. Levels 1, 2, 3, VDMOS and all others are refused, and so is a model without a level |
| J, Z, T, O, P, U, Y, A, N | refused: JFET, MESFET, transmission lines, XSPICE code models, compiled Verilog-A |

**BSIM4** is level 14 or 54 with a `version` of 4.5 or 4.6 in the card (any 4.6.x stands for 4.6.5, as in ngspice), and
**`tnoimod=1`**: the default of the model, `tnoimod=0`, is refused, even for analyses without noise. The cards of the
SkyWater kit satisfy this. The other switches of the model, each at its default unless a value is given here:

| Switch | Accepted |
|---|---|
| `mobmod`, `rdsmod`, `rbodymod`, `wpemod`, `paramchk` | 0, 1 |
| `rgatemod` | 0, 3 |
| `binunit` | 1, 2 |
| `capmod` 2, `diomod` 1, `permod` 1, `geomod` 0, `rgeomod` 0, `fnoimod` 1, `tempmod` 0, `mtrlmod` 0, `cvchargemod` 0 | that value only |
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

## Time steps and tolerances

You do not have to know any of this to run a transient. You will want to when you ask how far to trust it.

- **`.tran TSTEP TSTOP [TSTART [TMAX]] [uic]`**. The simulator chooses its own time steps and records every one of them.
  Nothing is put on a grid: TSTEP only limits the steps, which are never longer than TSTEP or a fiftieth of the run,
  whichever is less. TMAX, if you give it, takes the place of that limit.
- **A run that would not end stops by itself.** Every 200,000 points the simulator looks back at the last 5 million. If
  a step there covered, on average, less than a thousandth of the longest step allowed, and if at this pace the rest of
  the run would take more than 100 million points and more than 8 GB, the run stops with
  [`too many points`](#stops-although-there-is-an-answer) and keeps what it has. With more than 24 signals it looks back
  at the last 1 GB instead. If you ask for ten million steps or more, with TSTEP or TMAX, you get them.
- **`--reltol`**, or `.options reltol=`, is the relative tolerance, 1e-3 unless you say otherwise. It bounds the error
  of a step, not that of the result. 1e-4 to 1e-6 are of use when you want to know whether an answer holds. 1e-2 is no
  "fast mode": many of the defects below grow with it.
- **`.options method=`**: `trap`, the trapezoidal rule, is the default. `gear` stands for backward differences of second
  order, `trbdf2` for a two-stage method. Neither rings, and neither is a cure for the defects below.
- **Threads.** By default Sumac takes as many as the circuit can keep busy: one for circuits as small as the examples,
  and never more than eight or than the system grants. The result has the same bits for any number. More than the
  default makes a small circuit slower, because there is not enough to share.

## Known limits and defects

This is the section to read before you believe a waveform. It holds for the version that this manual belongs to.

The record: [`tests/families/expected.txt`](../tests/families/expected.txt) lists 1,706 cases from 66 families of small
circuits. 1,303 come out right, 29 stop with a message and 374 give a wrong result with exit code 0. As a rule, right
means within 20 times `reltol`, which is 2 % at the default tolerance, of a closed form, of the circuit's own equation
or of ngspice at tight tolerances. The circuits were collected because one simulator or another failed on them, so the
share says nothing about yours. The kinds do.

Of the wrong ones six in ten come without any message. The others warn of something, as a rule that a node jumps, but no
warning says that the result is wrong.

### Would you notice?

Run the deck a second time, with a tenth of the tolerance (`--reltol 1e-4`) and a tenth of the longest step (TMAX, the
fourth number of `.tran`), and lay the two plots on top of one another. That is a good habit and no proof. On the 374
wrong cases of our own list the second plot moves away from the first by more than 20 times `reltol` in 265. In the
other 109 the two agree, and both are wrong. A second run at a hundredth and a fiftieth shows only 8 more.

Nor are settings a cure. Of the same 374 cases, this many come out right with

| Setting | Right |
|---|---|
| a tenth, a hundredth, a thousandth of `reltol` | 116, 162, 186 |
| a tenth, a fiftieth of the longest step | 98, 151 |
| a tenth of both | 177 |
| a hundredth of `reltol` and a fiftieth of the longest step | 248 |
| `method=trbdf2`, `method=gear` | 32, 32 |

105 are wrong at every tighter setting that we tried. 84 of them are currents and charges of sources, for which there is
[a meter](#measure-charge-in-the-netlist). The other 21 are pairs of switches whose thresholds lie less than a microvolt
apart, for which there is nothing yet. So it pays to know which kind of trouble you are in.

### Where to be careful

| What you read | Where | How far off | What helps, and what does not |
|---|---|---|---|
| **Charge, energy, efficiency**, added up from the rows of a source's current | sources that drive capacitors through fast edges: charge pumps, gate drivers, switched capacitors, logic supplies | 5 % in a diode doubler with 10 ns edges, 40 % if its clock jumps, 7 % for one edge of 1 ns after a long rest, ten times the charge in a loop of nothing but a source and capacitors | [A meter in the netlist](#measure-charge-in-the-netlist). A tighter tolerance cures the doubler with ordinary diodes and real edges, and makes others worse |
| **The peak of a current** | a rectifier bridge that begins to charge its capacitor; the rail behind a clamp that takes over | 36 % high in the bridge, 5 % at the rail. At `reltol` 1e-2 it is 62 % and 91 % | `--reltol 1e-4`, or a fiftieth of the longest step |
| **A current that flows in a narrow band of voltage**, such as shoot-through or the peak of a tunnel diode | when the voltage crosses the band between two rows | 41 to 73 % of the peak, and up to 23 % of its charge | a tenth of the longest step. No tolerance helps |
| **A node held by a clamp** (zener, diode into a rail, behavioral limiter) on which nothing stores charge | when the milliamperes in the clamp end while amperes pass through the same node | it stays at the clamp's voltage: 400 V instead of 0 V | [10 pF at that node](#give-a-bare-node-its-capacitance), or `--reltol 1e-5`. Not a shorter step |
| **The line between the first rows of a sine** | a sine with a delay, or with a period shorter than the longest step, in a circuit that stores nothing | the first row comes up to four periods late. The rows are right, the line between them is not | a longest step of a tenth of the period. No tolerance helps |
| **The moment at which a switch acts** | a control voltage that creeps, say at 100 V/s | 5 us late, the time in which the control moves by half a millivolt. By then a fast node behind it can be off by half its swing | `--reltol 1e-5`, or a fiftieth of the longest step |
| **A glitch, an overlap, a dead time**: what lies between two events | one ramp operates two switches shortly after one another | too short by the time in which the control moves by 0.1 to 1 mV, which is 0.1 to 1 ns at 1 V/us. Two events closer than that count as one, and the charge or the volt-seconds between them are lost | `--reltol 1e-5` makes the time a hundred times shorter, faster control edges as well |
| **The small current of a coil that a switch cuts off** | nothing at the switch node stores charge | the current does not end at zero but swings to the other side, up to 1.2 times what it was, and the voltage at the node is off by the whole supply | 10 pF at the switch node, or `--reltol 1e-5` |
| **The period of an undamped ring**, and what follows from it | an LC tank, an LC oscillator | 0.3 to 0.5 % too long. The crests are right, but ten periods later a row is off by 22 % of the amplitude, and a second kick finds the ring at the wrong moment: 5 % too high, or 13 % left where it should stop | `--reltol 1e-4` leaves 0.1 %, 1e-5 0.02 %, a longest step of a hundredth of the period 0.03 % |
| **When a latch decides** | cross-coupled inverters released a millivolt or less from balance | up to 2.4 % early | a tenth of the longest step. No tolerance is sure to help |
| **The charge that a source brings at time 0** | a pulse that jumps at exactly 0 s onto a capacitor with a start value | the capacitor starts at 0.53 V instead of 1 V and stays 0.47 V off | let the pulse start 1 ns later |

Three more need a sentence or two. The current of a junction capacitance that hangs straight across a source is 5 % off
at every tolerance while the source ramps. One clamp of the list creeps towards the end of its current in ever smaller
steps, until the run stops with [`too many points`](#stops-although-there-is-an-answer). And a comparator without
hysteresis in a loop chatters, as an ideal one must: a sigma-delta modulator without a clock wrote 1,700 to 17,000 rows
for each microsecond. Ctrl-C ends that. 10 mV of hysteresis made the rows eighty times fewer. An RC of 100 ns behind the
comparator helps too, one of 1 ns makes it worse.

**An operating point that no supply explains.** The kit's equation for the resistor `res_xhigh_po` turns negative at
several hundred volts, so the equations of a circuit can have a second solution, exact and nonsense. In a 3.3 V bias
generator of a public design `.op` finds that one: -693 V at a node, with exit code 0 and no warning, where ngspice finds
0.59 V. If a node lies far outside the supplies, do not use the result, nor what `.ac`, `.noise` or `.tran` make of it.
Let the supplies rise from 0 in a `.tran` instead: there the same circuit settles where it should. A `.nodeset` on two of
its nodes did not help.

### Where noise is off

Without a current a transistor is a resistor. Its noise should be `4kT` times its conductance, and as a closed switch
it should leave `sqrt(kT/C)` on a capacitor, whatever its size: 64.4 uV on 1 pF at 27 C. In weak inversion, with a
voltage across it, it should have the shot noise of its current, `2qI`. The models come near that, each in its own way.
Sumac computes what they say, without a message. The numbers are for the noise power; the voltage is off by the square
root of that.

| Where | Noise power, compared with what it should be |
|---|---|
| BSIM4, closed switch | `Vdsat/(Vdsat+delta)`. `.save @m1[vdsat]` records the first, `delta` is in the card. We asked every BSIM4 transistor of the SkyWater kit, in five corners from -40 to 125 C. Fully on it is 0.93 to 1.00 for `pfet_01v8_lvt`, 0.86 to 0.99 for the RF ones and 0.94 to 1.00 for all others. Below the threshold it is less, down to a quarter, and to a sixth in one of the 20 V transistors |
| BSIM4, weak inversion | It depends on `rnoia` in the card. In the typical corner of the kit at 27 C, for lengths of 1 and 8 um and 5 nA or less, it is 1.9 to 2.6 for `nfet_01v8` and `nfet_01v8_lvt`, 0.7 to 2.2 for `nfet_g5v0d10v5`, 0.8 to 1.6 for the 1.8 V p-channel ones and 0.6 to 0.7 for `pfet_g5v0d10v5` |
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

A row of the raw file holds the current of one instant. The pulse that recharges a capacitor at a jump is one step wide,
and no line through the rows has its area. The charges inside the simulator are right all the same. So let the simulator
add them up:

```text
* v(q) in volts is the charge that vdd has delivered, in nanocoulombs
f1 q 0 vdd 1
cq q 0 1n
.ic v(q)=0
```

`f1` copies the current of `vdd` into a capacitor of 1 nF, and `.ic` empties it at the start. (Without `.ic` there is no
unique operating point, and the run stops and says so.) A diode doubler with 1 nF and 10 nF on a 5 V clock with edges of
10 ns draws 24.21 nC in 85 us:

| `reltol` | added up from the rows of i(vdd) | the meter |
|---|---|---|
| 1e-2 | 27.27 nC | 24.21 nC |
| 1e-3 | 25.46 nC | 24.21 nC |
| 1e-4 | 24.24 nC | 24.21 nC |

(The rows are those of the deck without the meter. Add it, and the steps fall elsewhere: the rows then say 25.05 nC at
1e-3, which is an error of another size and no better.) In every family where we tried it the meter is within 0.5 %, in
most within 0.1 %, and in the loop of capacitors it is right to eight digits. (Behind the rectifier bridge of the table
above it shows 0.8 %, which is the error of the bridge itself.) Energy works the same way, with the power in place of
the current:

```text
b1 0 e i={-v(vdd)*i(vdd)}
ce e 0 1u
.ic v(e)=0
```

Then `v(e)` is the energy in microjoules. [`examples/buck.cir`](../examples/buck.cir) measures its efficiency this way.

### Give a bare node its capacitance

Many circuits of the list are more ideal than anything that was ever soldered: nodes without capacitance, sources that
jump, diodes with an emission coefficient of 0.01. The capacitance that a node has in real life is often the cure. With
10 pF at the clamped node all 49 of the wrong clamps that let go at once come out right, and with 1 pF 36 of them. With
10 pF at the switch node all 8 of the coils do. Where a slow sine takes a zener diode in and out of breakdown, 10 pF
helps in only 4 of 13; a hundredth of the tolerance mends all of these.

The warning `v(sw) jumps at t = ...: no capacitance there is large enough to slow it down` points at such nodes. It
appears once in a run, for the first jump; `--stats` counts them all.

### Leave the fourth number of `.tran` alone

`.tran 10n 6u 0 1` lifts the limit on the step: a habit from other simulators, and a bad one here. The step across a
jump lasts a millionth of the longest step, so a longest step of 1 s makes every jump last 1 us. A switched-capacitor
filter with a period of 500 ns then comes out 3 to 8 mV wrong at every tolerance and with every method. With the default
limit the same deck is right to 0.01 mV. Use the fourth number to make steps shorter, never to set them free.

### Stops although there is an answer

An honest stop is not always a necessary one. These we know:

- **`no unique solution at ...`**, where ngspice picks one of many: a coil straight across a voltage source, a
  transformer driven without any resistance, a capacitive divider, a current source into a capacitor, a floating
  secondary, two coils in parallel. Say which solution you want, with `.ic` or `uic`, or add the milliohm or gigaohm
  that the real circuit has.
- **`devices keep switching back and forth`**, for two ideal comparators that turn each other off at one instant. The
  race has a winner in any real circuit. Here a small capacitor has to pick it.
- **`time step too small at t = 0e0 s; hardest to follow: i(l2)`**, for two tightly coupled coils that start with `uic`,
  a current in one and exactly 0 in the other. Write `ic=1u` for the second one.
- **`time step too small at t = ...`**, for the flyback converter that everybody draws first: an ideal switch, a
  coupling of 1 and a diode without capacitance. Write what the real parts have, a coupling of 0.999 and `cjo=100p` in
  the diode's model. It takes both. We ran converters from 5, 48 and 325 V with print steps of 5 to 50 ns. With
  couplings of 0.9 to 0.999 and a `cjo` of 1 pF to 1 nF all 192 runs came to their end. Without `cjo` 34 of 48 stopped,
  at the moment the switch opens: 4, 7, 11 and 12 of 12 for couplings of 0.9, 0.95, 0.99 and 0.999. With a coupling of
  exactly 1 all 60 runs stopped, with `cjo` and without, at the moment the switch closes. If you cannot change the
  diode, 10 pF from its side of the winding to ground does the same. A capacitor or a snubber at the switch does not,
  and neither does a tighter tolerance or another method.
- **`too many points at t = ...`**, for a run that crawls: at the pace of its last 5 million points the rest would take
  more than 100 million. Two causes are common. One is again a diode without `cjo` at the winding of a transformer, this
  time a diode with a transit time (`tt`). In the circuit that showed us, the two rang with a period of 37 ps, in a run
  of 6.6 ms. Give the diode its `cjo`, it has one in reality: with 1 pF the same run is done after 134,000 points. Of
  the converters above 11 of 48 stopped like this with `tt=5n`, all of them with a print step of 5 ns, and none with
  `tt=5n cjo=1p`. Nine of the eleven would have come to their end, after 6 to 81 million points. The other cause is a
  clamp at a node that stores no charge, where the steps shrink and shrink. There the message does not say what is
  `hardest to follow`. 10 pF from that node to ground cured 44 of 45 such runs, and 100 pF the last one. The raw file
  keeps the points so far, and its end shows what moves so fast.

  If nothing is wrong, give `.tran` the longest step that the message names, and save only what you need: that step
  makes at least 20 million points, 160 MB for each signal. The simulator cannot know that a burst will end: an
  oscillator of 2 GHz that was awake for the first 50 us of a quiet run of 10 ms stopped after 5 of its 9 million
  points. Nor can it know that you do want to watch a ring of 1.5 GHz for a millisecond. But count first: that run has
  240 million points, 10 GB for four signals. With two signals it is not stopped.
- **`the circuit finds no rest ... and oscillates without any time passing`**, for a boost converter whose output
  capacitor has its series resistance on the side of ground. Nothing oscillates there: the search is lost in rounding.
  Of 72 such converters 15 stopped at the default tolerance, all with 220 uF at the output, 50 at `--reltol 1e-4` and 70
  at 1e-5. Put the resistance between the output and the capacitor, or 1 nF from the node between the two to ground:
  then none did.
- **`operating point did not converge`** can mean that the circuit has none that would hold. Check the sign of the
  feedback first: a bandgap reference with the inputs of its amplifier swapped ends this way in 19 of 40 variations, and
  with the right polarity in none or one of 40.

Of the 29 stops in the list, 20 are right, as those circuits have no answer: rings of inverters without any capacitance,
and comparators that contradict themselves.

### Takes parts that cannot exist

- A coupling beyond 1 is refused, but three windings are not checked together. Couplings of 0.9, 0.9 and 0.5 between
  them belong to no transformer. Such a deck runs, its currents grow without limit (we saw 1e146 A after 20 us), and
  exit code 0 is all it says. Only if they leave the range of numbers before the end does it stop. For three windings
  `1 + 2 k12 k23 k13 - k12^2 - k23^2 - k13^2` must not be negative.
- Negative inductances and capacitances are taken as they are.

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
other pivots because a correction was not enough. On our benchmark circuits `renewed` is 0 and `refined` at most 49 in a
run. Many more point to a circuit that is close to singular.

A device or a model option that is not supported is refused by name, and a run that was stopped or failed on its way
leaves a raw file that is marked as incomplete.

## C interface

The header is [`crates/sumac-capi/include/sumac.h`](../crates/sumac-capi/include/sumac.h); read its opening comment.
The libraries are `libsumac_capi.a` and the shared library beside it in `$T/release`. You create a circuit handle, load
a netlist or build elements, run, and read the result. All calls return a status (`SUMAC_OK` is 0), and the handle's
`_error` function gives the message. Units are SI, temperatures Celsius. `sumac_api_version()` tells which interface
the library has, 0.3 here. It will change before 1.0.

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

**Reading vectors.** A result holds plots, one per analysis and two for noise, in the order of the analysis cards in the
netlist. Find a plot by its name, not by a fixed index: `Operating Point`, `DC transfer characteristic`, `AC Analysis`,
`Noise Spectral Density Curves`, `Integrated Noise`, `Transient Analysis`. Two analyses of one kind give two plots of
the same name; `sumac_result_plot_analysis` (in Python `Plot.analysis`) gives the position of the analysis card a plot
is from. Signals are named as in ngspice: `v(out)`, `i(v1)`, `time`, `frequency`, `onoise_spectrum`, `inoise_spectrum`,
`v(onoise_total)`, `v(inoise_total)`. A complex plot (AC) holds alternating real and imaginary parts, `2 * points`
doubles. Pointers live as long as the result.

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

`sweep.py` runs a circuit for a series of values, and `closed_loop.py` steps a transient with a controller written in
Python. An exception has in `warnings` what had been noticed about the netlist before it, and Python 3.11 and later
print that below the message.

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
| `.control` scripts, `.meas` | not run: skipped or ignored with a warning. Sweep and measure from Python or C |
| Vectors `out`, `v1#branch`, `ac1.out` | `v(out)`, `i(v1)`; choose the plot by its name |
| `.save @m.x1...[gm]` | supported for M, D, Q and B, and `[i]` of a V source; a quantity that the device does not have, such as `@r1[i]`, is refused. What the values mean is said below |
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
in the raw file of ngspice, so choose by name, not by position. ngspice's short names (`tran1`, `ac1`) do not exist.

**Noise.** These parts are different in ngspice 47, and in Sumac up to version 0.0.3 unless it says otherwise:

- A resistor whose value is an expression with a voltage in it, like the precision resistors of the SkyWater kit, makes
  thermal noise in ngspice only if `.spiceinit` says `set enable_noisy_r`, and the flicker noise of its model is left
  out even then.
- A junction has `2q|I|` there, also where the current is the small difference of two streams. So a diode at 0 V is
  silent, and a saturated bipolar transistor nearly so: `pnp_05v5_W3p40L3p40` with 1 uA in its base leaves 9.9 uV on
  1 pF, and 64.2 uV in Sumac. The junctions of a MOSFET have no noise at all. (Sumac 0.0.3 had it for BSIM4 only.)
- What flows through `gmin` counts as shot noise there: a diode at 5 V reverse with 1e-16 A has the noise of 5 pA.
- A resistor with `ac=` has the noise current of its DC value there, at the impedance of the other: `1k ac=1meg` leaves
  2 mV on 1 pF instead of 64 uV. A number below 0 takes noise power away there. Sumac gives it none, and gave it that
  of the positive number up to version 0.0.3.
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

builds everything and runs the tests of the workspace. Without `--quick` it goes on: the tests of the Python package and
of the judges and tools themselves, the co-simulation adapters, circuits with known answers, a transient benchmark
against stored converged references, and two target circuits. `--kit` adds every device of the SkyWater 130 kit against
ngspice. `--jobs N` limits build jobs and test threads. When a part fails, the names of what failed in it are printed,
and the exit status is 1.

**Read the table, not only the exit status.** What cannot run here fails nothing, and has not passed either. The table
counts the tests that did not run apart from those that ran and passed, with a line for each thing that was missing. A
part in which nothing ran is `skipped`. The last line has the sum.

What it uses beyond Rust and Python 3, and what it skips without them:

| Missing | Skipped |
|---|---|
| a C or a C++ compiler | all 30 adapter tests |
| Verilator 5.046 or later, Icarus Verilog 13.0 or later ([how to get them](#getting-verilator-and-icarus)) | 22 of them |
| a Python in which [a model can run](#which-python-a-model-runs-in) | 9 of them |
| the SkyWater 130 kit | the benchmark, the target circuits, the kit devices |
| ngspice 47 | the kit devices, and some comparisons inside the workspace tests |

It looks for the kit and for ngspice in the folder that `SUMAC_REFEREE_ROOT` names, by default the one that holds the
clone: the kit at `deps/open_pdks-sky130A/sky130A/`, ngspice at `install/ngspice/bin/ngspice`. Links will do. For the
tests and for `--kit`, `SUMAC_SKY130` (the file `sky130.lib.spice`) and `SUMAC_NGSPICE` (the program) override both
places. `tools/first-run --ngspice` makes such a folder, and with it this is the whole check:

```text
SUMAC_REFEREE_ROOT="$PWD/target/first-run/root" tools/check --kit
```

On an Apple M3 Max, with everything installed, this ends in

```text
summary
  release build        pass       30 s
  workspace tests      pass      390 s  795 ran and passed, 6 ignored
  Python tests         pass        3 s  30 ran and passed
  judge's own tests    pass       11 s  117 ran and passed
  corpus tools' tests  pass        0 s  30 ran and passed
  tools' own tests     pass       47 s  111 ran and passed
  targets' own tests   pass        0 s  51 ran and passed
  adapter tests        pass       75 s  30 ran and passed
  known answers        pass        1 s  3 of 3 checks pass
  benchmark check      pass       70 s  32 of 32 checks pass
  target circuits      pass      150 s  62 of 62 checks pass: 23 of 23 known answers, 39 of 39 marks
  kit devices          pass       22 s  1249 of 1256 checks pass, 7 without a reference
OK: 0 failed, 0 skipped, 12 parts
```

The machine was busy with other work, so take the times for their proportions. The first two contain the building of
Sumac and of its test programs. The results of ngspice for the last part were there from before: they are kept in
`$T/check`. The first time that part waits for 231 runs of ngspice, which took 21 minutes on this machine.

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
with 1 if anything is worse. The references that ngspice computes are kept in the folder that `SUMAC_FAMILIES_WORK`
names, so the first run takes about five minutes and later ones about one. Families that need ngspice or the kit are
skipped by name where there is none; `SUMAC_REFEREE_ROOT` says where both are, as for [the check](#the-check).

**On Linux it reports one case as worse and ends with exit status 1**: `sky: coil n=0.01 0.01`. That is known, and any
other is news to us. `expected.txt` was made with our own build of ngspice 47 on macOS. The case has come out worse on
each Linux that we tried: on arm64 with Debian's build of ngspice and with the one that `tools/first-run` makes, and on
the Intel PC under [Linux](#linux). With Debian's build Sumac's result was the same to the last bit, but the reference
had moved by a few picoseconds, and one row lies on a steep edge. There the recorded current of a diode is 12 % off on
the Mac, 33 % on arm64 with our ngspice and 36 % on the PC, and 20 % are allowed.

One family, here the charge pumps, with every setting printed:

```sh
python3 -B tests/families/families.py --family pump --all sumac="$F"
```

What a judge looks at, what it allows and why is said at its family in `families.py`. The judges have judges, too: one
part of `tools/check` hands each of them records that are right and records in which one thing is wrong. When the engine
has become better, this writes the new table (it needs ngspice and the kit):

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
x86-64-v3 (FMA and AVX2), which processors have had since 2013 to 2015.

* **In this repository** `.cargo/config.toml` sets that level, `cosim/host` included. BMI2, which belongs to the level,
  is left out: test programs compiled to it crash under Rosetta. It is for whole numbers only and changes no result.
* **From another workspace** Cargo does not read that file. If you build these crates there, put the same lines into a
  `.cargo/config.toml` of your own, or set `RUSTFLAGS="-C target-cpu=x86-64-v3 -C target-feature=-bmi2"`. Without FMA
  `sumac-num` does not compile, and says so. A `RUSTFLAGS` that is set replaces the flags of the file, here too.
* **On an older processor** the command stops with a message and exit code 1, and `sumac_circuit_create` gives
  `SUMAC_ERR_UNSUPPORTED` and a null pointer, for which `sumac_circuit_error` has the reason. Rust programs that use
  the crates directly should do what `crates/sumac-cli/src/main.rs` does with `processor::check_or_exit`.
* **Under Rosetta**, with which Docker on a Mac with Apple silicon runs x86-64, both refuse in the same way: use an
  image for arm64 there. Rosetta 2 (macOS 26.0) loses a number where two maxima follow each other in the form to which
  compilers bring `f64::max`. Before `sumac-num` tested for that, a regulator on its threshold came out with 447 rows
  in place of 8,328, its output 55 mV too high, and exit code 0. Under QEMU the same program gives all 8,328, and to the
  last bit those of arm64. The test is `computes` in `crates/sumac-num/src/processor.rs`; it needs no change when Apple
  mends this.

## Linux

Any machine with Docker can run the check in a container:

```text
tools/linux-check                       # this commit, in rust:1.100-bookworm
tools/linux-check BRANCH -- --quick     # another one; what follows -- goes to tools/check
```

It clones the commit freshly into the container, runs `tools/check` there as an ordinary user, passes on its exit
status, keeps the logs and removes the container. Changes that are not committed are not in the clone. `--help` lists
the options.

It was run in these images on an Apple M3 Max, each with 4 processors and 7 GB of memory. A release build does not need
more.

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

**Without a container and an emulator** `tools/first-run --all`, and so the check with the SkyWater kit, has passed on
these machines:

* version 0.0.4 on a PC with an Intel Core i7-13700KF and Ubuntu 22.04, with conda first in the `PATH`;
* version 0.0.3 on GitHub's x86-64 machine with an AMD EPYC 9V74 and Ubuntu 24.04, and on its arm64 machines with
  Ubuntu 24.04 (Neoverse-N2) and with macOS 15 (Apple M1).

That leaves out `--kit`, and none of them had a Verilog simulator that will do. The PC has made up for both: all 30
adapter tests of 0.0.4 pass there with Verilator 5.054, Icarus 13.0 and Ubuntu's Python, and none of the 1256 checks of
kit devices against ngspice 47 is bad. Seven of these have no reference, there as everywhere, because ngspice cannot read
one device of the kit. The [circuit families](#circuit-families) have the verdicts of the Mac there, but for the one case
that is named in that section. The smallest errors that Sumac reaches in the race of `first-run` on the PC are those of
an arm64 machine, in every printed digit.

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
kit device is bad, and the families end with the one case that is [known on Linux](#circuit-families). On 24.04 it was
also tried without git and `lscpu`, from an unpacked archive in a folder with a blank in its name, with
`CARGO_TARGET_DIR` relative and `LANG` set to `de_DE.UTF-8`, beside Ubuntu's own older Rust and ngspice, and by an agent
that had nothing but the prompt in the README. Killed in the middle of a download, of unpacking or of building ngspice
it goes on when it is started again, and without a network it still builds Sumac and runs the examples.

**The same bits?** On one machine, yes: 1, 4 and 8 threads and the default give the same results to the last bit, on
macOS and on Linux. (The raw files differ in the line with the date.) Between machines, nearly:

* macOS against Linux, both arm64: the 12 transient circuits of the benchmark were run with both forms of the kit's
  library. 22 of the 24 runs are identical to the last bit. The other two are those of the switched-capacitor
  integrator, whose input is a sine, and `sin` comes from the system's mathematics library. They take the same number of
  time points, and no signal differs by more than 1e-10 of its swing.
* Linux on x86-64 against Linux on arm64: 15 runs of the benchmark were compared, and they are identical to the last
  bit.
* The sparse solver gives the same solutions to the last bit on macOS, Linux on arm64 and Linux on x86-64, for all 45
  matrices of [sparse-lu.md](spec/sparse-lu.md), section 11. Its scaling asks the system's library for logarithms, so
  this is an observation and not a promise.

What `sumac-num` promises is `exp`, `ln` and a power made from them, independent of the lane width and of the system's
library. That holds for the BSIM4 model (but for one arctangent, of the parameter `minv`) and for random numbers. It
does not cover sines and other functions in sources and in netlist expressions, `x^y` in expressions, the set-up of
BSIM3, bipolar transistors and diodes, or the frequencies of a sweep: these call the system's library, and its last bit
differs between systems. Treat a marginally failing numeric test on a new platform as something to look at, not to
loosen.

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
