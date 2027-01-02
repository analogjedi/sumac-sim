# Sumac

**The rust-colored SPICE.**

Sumac is an open-source circuit simulator for analog, mixed-signal and switching-power design, written in Rust for
Apple silicon and Linux, with a solver, an engine and a netlist reader of its own. It is a kernel: a library with a C
interface, a Python package and a thin command line. There is no GUI in here, on purpose.

It reads ngspice's dialect and two open foundry kits, SkyWater's for 130 nm and GlobalFoundries' for 180 nm, gives the
same bits on one thread as on eight and on Linux as on a Mac, and asks no license server for permission. Of a third kit,
IHP's SG13G2, it runs the bipolar transistors, MOSFETs (with the default `rfmode=0`), diodes and MOS and MIM capacitors,
and not yet the polysilicon resistors, varicap or MOM capacitors. One rule outranks all the others:

> **Right, or an honest stop. Never a wrong waveform with exit code 0.**

That is the rule, not yet the record: of 1,798 test cases built to make it lie, 54 still come back wrong with exit
code 0. [The record](#the-record) says what that means for you.

To try it you need Rust 1.89 or later and a C compiler, which Rust links with. The rest is three lines:

```sh
git clone https://github.com/analogjedi/sumac-sim.git && cd sumac-sim
cargo build --release
target/release/sumac run examples/rc.cir --raw rc.raw
```

The head of that netlist says which numbers should come out, and `python3 examples/look.py rc.raw out` draws them. A
bandgap, a ring oscillator and a buck converter are [next to it](examples).

**With a foundry's transistors:** `python3 tools/first-run --kit sky130` fetches the models of SkyWater's kit, checks
them, and prints the lines that run an example. (If that kit is on your machine already, where the tests look, it is
used as it is.) `--kit gf180` does so for GlobalFoundries', `--kit ihp` for IHP's, and `--kit all` for all three. They
have circuits of their own, [two](examples/sky130), [three](examples/gf180) and [two](examples/ihp). One of IHP's is an
amplifier that is good up to 79 GHz, and whose gain is 5.87 for slow signals and 4.94 for fast ones, because its
transistors heat themselves. [The manual](docs/manual.md#three-open-kits) has a table of what works.

**Or let your agent do it.** Paste this into Claude Code, Codex, Antigravity or whoever else lives in your terminal:

```text
Set up the Sumac circuit simulator on this machine, test it and benchmark it for me.
Clone https://github.com/analogjedi/sumac-sim into this folder, read its AGENTS.md, and follow the section
"If you were asked to install Sumac, try it or measure it". Before you run anything that needs sudo or changes
my system, show me the command and wait for my yes. At the end, explain the report to me.
```

It builds Sumac, checks four circuits against known answers, races ngspice on SkyWater transistors and runs [the
check](docs/manual.md#the-check), which takes no hands, 35 to 45 minutes on a fast machine and well over an hour on a small one,
perhaps more than two. (The wrong answers that we know of with the default method are not in it: they have [a test of
their own](#the-record).) You get a report with
your own processor in it, and it stays on your machine until you send it. No agent at hand? Then you are the agent:
`python3 tools/first-run --all`.

> **Status: early (0.1.2).** Interfaces will change, and nobody has signed off silicon with it. Do not tape out on
> this. Yet.

## Why another simulator?

Circuit simulation has a long memory. Much of the field still runs on ideas from Berkeley in the 1970s, when a "deck"
was made of cardboard, and code from the 1980s, begun when a computer had one processor, as a rule. Today's machines
have many cores, wide vector units and deep caches, and the big EDA vendors are busy rebuilding their simulators for
them.

We expect theirs to be fast. Sumac intends to be faster, and until we can show you the netlists you should not believe a
word of that. One thing it is already, and theirs will never be: yours.

The goal, and we know how it sounds, is to be for circuit simulation what the Linux kernel is for operating systems: a
fast, dependable core that other people, and other programs, build on. The version with stars scrolls by at
[sumacsim.com](https://sumacsim.com).

## What it does

- **A whole simulator, not a wrapper.** Operating point, DC sweep, AC, noise, transient, transfer functions,
  sensitivities, poles and zeros, on a sparse LU, a Newton iteration and a time-step control of its own.
- **Real transistors.** BSIM4 (4.5 and 4.6), BSIM3 v3.2 and PSP 103.8 (`psp103va`, with JUNCAP 200) with the options that
  the cards of the three open kits use, SPICE's levels 1 to 3, ngspice's power MOSFET (VDMOS), Gummel-Poon and VBIC 1.2
  bipolars (the latter heat themselves), diodes, switches with a threshold or with PSpice's smooth curve, controlled and
  behavioral sources.
- **Loops written as equations.** `idt`, `sdt` and `ddt` in any behavioral source, and transfer functions in `s` with
  `laplace` on E and G, in every analysis. A regulator or a phase-locked loop with an ideal integrator starts where it
  rests, in `.op` and in `.tran` alike, and says where that is.
- **The deck that lies on your desk.** ngspice netlists with their `.control` blocks, `.meas`, `.print` and `.four`, and
  LTspice's `.step`, whose steps run side by side on all cores.
- **Noise you can see.** White noise, 1/f noise and random steps in a transient analysis, with `trnoise` and
  `trrandom` as in ngspice, but with the same numbers on every run and every machine. Stimuli from a file, too.
- **Long runs without the waveform.** `--cycle-summary` writes the mean, RMS, integral and extremes of each switching
  period to a CSV file while the run goes on, in constant memory. C and Python [can do it as
  well](docs/manual.md#per-cycle-summaries).
- **Two open kits, as they are published.** [SkyWater 130](docs/manual.md#skywater-130) and
  [GF180MCU](docs/manual.md#gf180mcu), with their corners and their statistics. And most of a third:
  [SG13G2](docs/manual.md#sg13g2), its bipolar transistors, MOSFETs (`rfmode=0`), diodes, taps and MOS and MIM
  capacitors, without its polysilicon resistors, varicap and MOM capacitors.
- **The same bits every time.** The result is bit-identical for any number of threads and on every platform below,
  because the engine brings its own mathematics, down to the sine. If two runs differ in more than the date, the circuit
  or the version changed, not the weather.
- **Zero third-party crates.** `cargo build` downloads nothing, because there is nothing to download.
- **Power converters, isolated ones too.** Fifty of them come with the repository, from a buck to a phase-shifted
  bridge. The far side of an isolated one may hang on a megohm: 1 ohm and 1 gigohm there gave the same output.
- **Oscillators that start.** A transient analysis asks which small oscillations grow, follows those it finds from far
  below the tolerance, and says so. An operating point that would not last says so, too.
- **Mixed-signal through tools that already exist.** Verilog and SystemVerilog models run in Verilator (5.046 or later)
  or Icarus Verilog (13.0 or later), Python models in Python.

## What it does not do yet

Honesty is cheaper now than later:

- No `.sp`, neither as a card nor as a command. `plot` draws nothing and says so.
- MOSFETs are BSIM4, BSIM3, PSP 103 (`psp103va`), SPICE's levels 1 to 3 and ngspice's VDMOS only, without BSIM4 gate
  leakage and without non-quasi-static models (`pspnqs103va`). Neither PSP 103 nor a VDMOS heats itself here, so
  `psp103tva` and some vendors' power MOSFETs are refused.
- No non-quasi-static `rfmode=1` MOSFETs, polysilicon resistors, varicap or MOM capacitors of IHP's SG13G2: they need
  `pspnqs103va`, `r3_cmc`, `mosvar` and `cap_cmom*`.
- No JFETs, MESFETs, XSPICE code models or Verilog-A. No transmission lines, and no delays in a transfer function.
- No VBIC 1.3, MEXTRAM or HICUM. Only VBIC bipolars heat themselves, and only with a fifth node.
- No periodic steady state and no harmonic balance.
- The sparse factorization runs on one core. Device models run on several, up to eight by default. Yes, we have read
  our own opening.
- Verilog co-simulation is driven from Rust, not yet from a netlist, the command line, C or Python.
- No GPU. No GUI, and that one is a feature.
- A wrong waveform that real converters can meet is still let through: in a synchronous boost of SkyWater 5 V
  transistors the current of the gate driver's supply can show spikes of thousands of amperes, with exit code 0 beside
  two warnings. The means over whole periods are right. 50 to 100 pF from the switched node and from the output to
  ground cure it, and [the manual](docs/manual.md#where-to-be-careful) says how to recognize it.
- A second one: a steep clamp written as a behavioral source with its bias in the same expression can leave one point of
  a DC sweep where the clamp held it, at 400 V where 1.6 mV is right, with exit code 0 and no warning. A tenth of the
  tolerance or a source of its own for the bias [cures it](docs/manual.md#where-to-be-careful). In a transient analysis
  a clamp much steeper than a diode can let go late at a node with up to some 40 femtofarads, and its node can start
  about 10 % too low, in rare cases with a far larger error. Two worse faults of 0.1.1 have not come back in the circuits that we tried: a clamp that stayed up for good
  with `method=gear` or `trbdf2`, and a node that jumped to as much as 1e77 V.
- Some circuits crawl. That boost can take fifty times as long as in ngspice or not end at all, and one of three PLLs
  with SkyWater flip-flops had no end at `reltol=1e-6`. [What
  helps](docs/manual.md#stops-although-there-is-an-answer).
- An oscillator that grows from less than a microvolt can become visible up to 9 % too early.

A device or a model option that is not supported is refused by name, not quietly ignored:

```text
$ target/release/sumac run amp.cir
error: amp.cir:2: 'j1': JFETs are not supported
$ echo $?
1
```

[The manual](docs/manual.md) has the full list, with what happens to each card and device.

## The record

Agents whose job is to make the engine lie have collected 72 families of small circuits, 1,798 cases in all. This is
what Sumac makes of them:

| Outcome | Cases |
|---|---|
| Right | 1,716 |
| Stops, and says why | 28 |
| Wrong, with exit code 0 | 54 |

They were picked because they hurt, so the share says nothing about your circuit. The kind does. 38 of the 54 ask for
`method=gear` or `method=trbdf2` and then get a charge or a current wrong: the lines between their rows do not hold what
has flowed. With the default method they do, to 0.1 % for each of 30 sources in eight converters, pumps, loops and
references, so you can read an efficiency from the file. What is wrong with the default method is mostly too short for
its steps: a pulse of current that comes and goes between two points, or a diode that takes over right after a corner. A
shorter longest step cures those, a tighter tolerance often does not. The manual says
[where to be careful](docs/manual.md#where-to-be-careful) and what helps.

**Power circuits** have a list of their own, drawn as designers draw them: [50](tests/power) converters, rectifiers
and charge pumps, judged by their means over whole periods. At the default tolerance 48 are right. One is wrong, a charge
pump of six SkyWater transistors whose supply gives 1.7 % less than it should. One stops, a boost converter with a latch
made of two sources that read each other, where ngspice stops as well. With `reltol=1e-4` 49 are right and the latch
still stops. At 1e-5 46 are: the latch stops, and in three the current of the supply is 0.014 to 0.028 % off, which is
more than we allow there.

[`tests/families/expected.txt`](tests/families/expected.txt) lists every case by name, with ngspice's verdict beside
ours, and `families.py` next to it runs them again. (Twelve of the 72 families want ngspice or the SkyWater kit, and are
skipped without. The numbers are a Mac's. A PC with Linux gave the same for the 1,706 cases that version 0.1.0 had.) We
publish our wrong answers as a test that you can run. Ask your vendor for theirs.

**What it costs.** We made it right first, and fast is under way. These are our nine transient benchmarks at the default
tolerance, one thread against one of ngspice 47. All the times here are of 0.1.0 or older. We have none of 0.1.2 to
show, whose engine is no longer quite the same:

- **On an Intel Core i7-13700KF** a build before 0.1.0 took 0.63 to 0.93 times as long as ngspice on six and 1.4 to 1.5
  times on three: a ring oscillator, nine separate 4-bit adders (1,008 transistors together), and a start-up of 400
  steps. 0.1.0 needs 19 to 30 % fewer instructions than that build and has not raced there yet.
- **On an Apple M3 Max** 0.1.0 gave steady times on seven of the nine. It took 0.62 to 0.80 times as long on four, and
  1.2 and 1.5 times on the ring and the adders. On the start-up it took 0.95 times as long, which is no clear win: the
  clocks of the two programs may differ by as much.

On the ring, the adders and the start-up our true error is 0.03 to 0.07 %, and ngspice's is 0.4 to 1.9 %. At
`reltol=1e-4` Sumac took up to 3.8 times as long, on both machines, and is right to 0.01 % on the same three. If the
true error must be below 0.1 %, it took 0.19 to 0.79 times as long on the i7, on the eight that ngspice gets that right.
On the Mac four threads ran the adders 1.73 times as fast as one. ngspice can use several as well. We timed it with one
only, and in trial runs that do not count as measurements it was ahead with four. [The report](docs/apple-silicon.md)
has the times, what was left out, and the command that repeats it.

On small power circuits ngspice is faster. Of the first forty of our list, at the default tolerance, Sumac gets 38 right
and ngspice 26, 25 of them the same. On the 23 of these that need no kit a whole run takes 1.5 times the instructions of
one of ngspice in the mean, up to 4 times, and most often tens of milliseconds. Nor is that all: of nineteen circuits
that nobody had run before, thirteen took 1.7 to 3.6 times as long as in ngspice, oscillators, PLLs, SAR converters and
a boost, and six 0.8 to 1.5 times. (On most of the slow ones ngspice's answer was wrong at that tolerance. On the
slowest, the boost, ours has [the wrong current](docs/manual.md#where-to-be-careful) named above.) [The
table](docs/manual.md#what-it-costs) has the numbers, `--stats` says what kept the steps of your circuit short, and
`tools/wp.py` compares at the same true error.

## How we check it

- **Every device of the SkyWater 130 kit against ngspice, DC and AC:** 272 devices, 1,249 comparisons, none out of
  tolerance, and 7 more for which ngspice gives no reference. The tolerance is a millionth in DC. In AC it is 3 % for
  MOSFETs and 15 % for resistors and bipolars, because ngspice's slopes are not always those of its own DC curves.
  [The table](tests/kit/kit.md).
- **Every device of the GF180MCU kit** in the same way, with noise and charge: 82 devices, 840 comparisons, none out of
  tolerance ([the table](tests/kit/gf180.md)). For 70 of them the foundry has published the results of its own HSPICE
  runs, 814,574 numbers. The transistors for 3.3 and 6 V are within 2e-5 of them in current. The diodes are far off at
  large forward currents and in their leakage, as they are in ngspice, and [this page](tests/foundry/foundry.md) says
  why. That is a comparison with another simulator. It says nothing about silicon.
- **SPICE's MOSFET levels 1 to 3 and the VDMOS against ngspice** on 137 cards of our own at three temperatures: 407
  comparisons of currents, slopes, noise and charge, none out of tolerance, a millionth in DC and AC
  ([the table](tests/kit/classic.md), which also names what differs on purpose).
- **VBIC bipolars against ngspice:** one transistor at a time in 317 comparisons, from sweeps to noise, six cards in all
  regions of operation at three temperatures ([the table](tests/kit/vbic.md)), and eleven circuits. Where ngspice is
  wrong about them, [the manual](docs/manual.md#before-comparing-with-ngspice) says so with numbers.
- **Every working device of IHP's SG13G2 kit against ngspice:** 38 device entries, 306 comparisons across PSP 103
  MOSFETs, MOS clamps and MOS capacitors (`rfmode=0`), bipolars, all ten diodes (into reverse breakdown for the seven
  without `rsw`; ngspice gives a sidewall behind `rsw` no breakdown, so breakdown is not compared on the three with
  `rsw`), taps and MIM capacitors in their deterministic corners at three temperatures (`sf` and `fs` of the MOSFETs
  at 27 C only), none out of tolerance ([the table](tests/kit/ihp.md)). Mismatch and statistics are not compared. For
  72 of the 306, those of the MOSFETs, clamps and MOS capacitors, ngspice needs `psp103.osdi`, which you have to
  compile from the kit's Verilog-A. [The manual](docs/manual.md#the-model-that-ngspice-needs-for-sg13g2) says how, and
  without the file the check counts them as not compared. All 306 were made on a Mac only. On the PC with Linux below
  the file was missing, and for one corner each of two bipolar transistors that heat themselves ngspice found no solution:
  232 were made there, none out of tolerance. One limit for charges is wider for this kit than for the others. We widened it after
  six checks had failed on Linux, and [the page with the table](tests/kit/ihp.md) says why.
- **Designs that other people have published:** testbenches from public SkyWater and GF180MCU repositories, run in both
  simulators at two tolerances. [What came out](tests/corpus/RESULTS.md), and what did not run.
- **Circuits with known answers:** the right answer follows from their own equations, as for an 8-bit SAR converter and
  a PLL with a transistor ring oscillator.
- **50 power circuits** against ngspice with short steps, against what the textbook says with the losses of the parts,
  and against the law of flux in every coil.
- **Other people's netlists, as they come:** of the 4,128 in the distributions of ngspice and Xyce 1,583 run, where 0.0.5
  ran 1,313. [What stops the others](docs/manual.md#what-is-not-there).
- **Oscillations that grow:** natural frequencies of random networks, known from exact arithmetic.
- **Converged references:** transient benchmarks against ngspice runs that were tightened until the answer moved by less
  than 0.1 %. Xyce confirms them for the one form of the kit's library that it can read.

`tools/check --kit` runs all of this but the public designs, and the families only with `--preset fast`, [a
preview](docs/modes.md#when-not-to-use---presetfast) that is less accurate, not with the default. The kits are not in this repository, and
without them those parts are skipped (`tools/first-run --kit all` fetches them). Read the table and not only the exit
status: a part that was skipped has not failed, and has not passed either.

Not everything in here is new, and [THIRD-PARTY.md](THIRD-PARTY.md) says exactly what is not. The transistor models are
the BSIM4 and BSIM3 equations of the UC Berkeley BSIM Research Group and the PSP 103 and JUNCAP 200 equations of NXP
Semiconductors, Delft University of Technology, and CEA, restated in Rust: a foundry model is a contract,
not a style choice. No Fortran was harmed, or consulted. We owe ngspice a great deal. It is our referee, our dialect
and, for the BSIM and VBIC models, our source, and where our tables say it is wrong, it ran with the `reltol` of the case
and default options otherwise, on circuits that were built to hurt.

## Agents welcome

Analog design is about to get a lot of new colleagues, and most of them are not people. Sumac is built to be driven by
programs:

- **Exit codes that mean something.** 0: a result. 1: your netlist, your files, or an analysis that failed and said why.
  2: wrong usage. 3: our bug. 130: somebody pressed Ctrl-C. Warnings go to standard error and do not change the code.
- **Machine-readable.** `--json` prints the results as one JSON object, `--stats` writes sizes, times and work done as
  JSON. Waveforms are SPICE3 raw files.
- **No license server, no seats.** Run one copy or ten thousand. Nobody will call you about it.
- **Scriptable to the core.** Python and C drive the same engine as the command line, and can step a transient from your
  own control loop.

From the root of the repository, with `PYTHONPATH=python`:

```python
import math, sumac

result = sumac.load("examples/rc.cir").run()
print(result["tran"]["out"][-1])   # 0.9932586...
print(1 - math.exp(-5))            # 0.9932620...  the textbook, which forgot the 1 ns rise time
```

Agents that want to change the code start at [AGENTS.md](AGENTS.md).

## Platforms

| Platform | State |
|---|---|
| macOS on Apple silicon | Where it is developed. 0.1.2 passes the full check on an Apple M3 Max. On GitHub's macOS 15 (a virtual Apple M1) 0.1.0 passed it without every kit device against ngspice. |
| Linux, arm64 | On GitHub's Ubuntu 24.04 machines (Neoverse-N2) 0.1.0 passed the check without every kit device against ngspice, and the tests of models in Verilog. The full check last passed at 0.0.4, in a container. |
| Linux, x86-64 | 0.1.2 passes the full check on an Intel Core i7-13700KF with Ubuntu 22.04, models in Verilog included. 72 comparisons of IHP's MOSFETs, MOS clamps and MOS capacitors were not made there, and 2 of its bipolar transistors had no reference. The build for older processors last passed it at 0.1.0. On GitHub's Ubuntu 24.04 machines (Intel Xeon 6973P-C) 0.1.0 passed the same as on arm64. The last version that passed on AMD is 0.0.5. Needs AVX2 and FMA, or for processors with AVX only, made since 2011, [a slower build](docs/manual.md#older-processors). |
| GPUs | Not yet. Linux first: Apple's have no double precision. |
| Windows | Does not build there today. In the future? Sure. Maybe. Why? |

Under Apple's Rosetta it refuses to start: on macOS 26.0 Rosetta gets our arithmetic wrong, and we'd rather not run than
be wrong. The first three rows of the table are built to give the same results to the last bit, and `tools/check` compares
one line of digest with the one that is written down in `tests/bits`.

## Why Rust?

Because the worst bug in a simulator is a plausible number, and safe Rust stops where C would hand you one. Because the
compiler fuses no multiply and add that we did not ask it to. And because "the C-colored SPICE" does not work on a
T-shirt. [The long answer](docs/why-rust.md) has the costs as well.

## One engineer and an army of agents

Full transparency: Sumac was built by an army of AI agents, and the army was driven by me, D. Jamie Haas, an analog and
mixed-signal design engineer since 1997. The goals, the priorities, the final word and the blame are mine. (Blame, not
warranty. The license is clear about that.) The typing is not: agents wrote the code, the tests and most of these words.

So should you trust this code because machines checked it, or because I have been around since 1997? Neither. Read the
tests, run `tools/check`, and send me the circuit that breaks it. [How it was built](docs/how-it-was-built.md) is the
part worth stealing.

## Open, and what that means

Sumac is under the [Mozilla Public License 2.0](LICENSE). In plain language, which is a summary and not the license:

- Use it, embed it, ship it inside closed products, for no fee. Tell your users where to get the source of Sumac's
  files, and pass on the notices. The Berkeley BSIM and CMC PSP 103 models carry terms of their own: read THIRD-PARTY.md
  before you sell.
- If you change Sumac's own files and distribute the result, those files stay open. Your other files are yours.
- Contributors keep their copyright. There is no warranty. The license covers the code, not the name: call your fork
  something else.

There is no paid edition of the engine, just as there is none of the Linux kernel: every solver, model and analysis we
write for it goes here. That is my promise, not something the license enforces.

## Contributing

The most useful contribution right now is a circuit that breaks things: open an issue, and the form asks for what we
need. Code is welcome too, whoever typed it. [CONTRIBUTING.md](CONTRIBUTING.md) is short.

## Why "Sumac"?

It is a spice. It is rust-colored. It contains MAC, as in multiply-accumulate, which is how a solver spends most of its
day, and `su`, which is how you become root. Its North American cousins are pioneer species: among the first to grow on
disturbed ground, and very hard to get rid of.

Poison sumac is a relative, but of another genus. When Sumac notices that it cannot solve your circuit it stops and
tells you where it hurts, which stings less than a wrong answer. Making it always notice is the current work.

Copyright (c) 2026 D. Jamie Haas and contributors. See [LICENSE](LICENSE), [COPYRIGHT](COPYRIGHT) and
[THIRD-PARTY.md](THIRD-PARTY.md).
