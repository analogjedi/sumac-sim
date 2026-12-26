# Sumac

**The rust-colored SPICE.**

Sumac is an open-source circuit simulator for analog, mixed-signal and switching-power design, written in Rust for
Apple silicon and Linux, with a solver, an engine and a netlist reader of its own. It is a kernel: a library with a C
interface, a Python package and a thin command line. There is no GUI in here, on purpose.

It reads ngspice's dialect and the open SkyWater 130 nm kit, gives the same bits on one thread as on eight, and asks no
license server for permission. One rule outranks all the others:

> **Right, or an honest stop. Never a wrong waveform with exit code 0.**

That is the rule, not yet the record: of 1,706 test cases built to make it lie, 374 still come back wrong with exit
code 0. [The record](#the-record) says what that means for you.

To try it you need Rust 1.89 or later and a C compiler, which Rust links with. The rest is three lines:

```sh
git clone https://github.com/analogjedi/sumac-sim.git && cd sumac-sim
cargo build --release
target/release/sumac run examples/rc.cir --raw rc.raw
```

The head of that netlist says which numbers should come out, and `python3 examples/look.py rc.raw out` draws them. A
bandgap, a ring oscillator and a buck converter are [next to it](examples).

**Or let your agent do it.** Paste this into Claude Code, Codex, Antigravity or whoever else lives in your terminal:

```text
Set up the Sumac circuit simulator on this machine, test it and benchmark it for me.
Clone https://github.com/analogjedi/sumac-sim into this folder, read its AGENTS.md, and follow the section
"If you were asked to install Sumac, try it or measure it". Before you run anything that needs sudo or changes
my system, show me the command and wait for my yes. At the end, explain the report to me.
```

It builds Sumac, checks four circuits against known answers, races ngspice on SkyWater transistors and runs
[the check](docs/manual.md#the-check), which takes 10 to 30 minutes and no hands. (The wrong answers that we know of are
not in it: they have [a test of their own](#the-record).) You get a report with your own processor in it, and it stays
on your machine until you send it. No agent at hand? Then you are the agent: `python3 tools/first-run --all`.

> **Status: early (0.0.4).** Interfaces will change, and nobody has signed off silicon with it. Do not tape out on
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

- **A whole simulator, not a wrapper.** Operating point, DC sweep, AC, noise and transient, on a sparse LU, a Newton
  iteration and a time-step control of its own.
- **Real transistors.** BSIM4 (4.5 and 4.6) and BSIM3 v3.2 with the options that the SkyWater 130 cards use, diodes,
  Gummel-Poon bipolars, switches, controlled and behavioral sources.
- **The same bits every time.** On one machine the result is bit-identical for any number of threads. If two runs
  differ in more than the date, the circuit or the build changed, not the weather.
- **Zero third-party crates.** `cargo build` downloads nothing, because there is nothing to download.
- **Mixed-signal through tools that already exist.** Verilog and SystemVerilog models run in Verilator (5.046 or later)
  or Icarus Verilog (13.0 or later), Python models in Python.

## What it does not do yet

Honesty is cheaper now than later:

- No `.step`, `.meas` or `.control`. `.step` is refused, the others are skipped with a warning.
- MOSFETs are BSIM4 and BSIM3 only, without gate leakage, without the non-quasi-static model and without `tnoimod=0`.
  No level 1 and no VDMOS, so many vendors' power MOSFETs are refused.
- No JFETs, MESFETs, transmission lines, XSPICE code models, VBIC or Verilog-A.
- No Laplace sources, no `idt()`, no `pwl file=` and no transient noise sources.
- No periodic steady state and no harmonic balance.
- The sparse factorization runs on one core. Device models run on several, up to eight by default. Yes, we have read
  our own opening.
- Verilog co-simulation is driven from Rust, not yet from a netlist, the command line, C or Python.
- No GPU. No GUI, and that one is a feature.

A device or a model option that is not supported is refused by name, not quietly ignored:

```text
$ target/release/sumac run amp.cir
error: amp.cir:2: 'j1': JFETs are not supported
$ echo $?
1
```

[The manual](docs/manual.md) has the full list, with what happens to each card and device.

## The record

Agents whose job is to make the engine lie have collected 66 families of small circuits, 1,706 cases in all. This is
what Sumac makes of them:

| Outcome | Cases |
|---|---|
| Right | 1,303 |
| Stops, and says why | 29 |
| Wrong, with exit code 0 | 374 |

They were picked because they hurt, so the share says nothing about your circuit. The kind does. Most of the 374 get a
current or a charge wrong: a plain diode voltage doubler has its output right to about a tenth of a millivolt and takes
5 % too much charge from its supply. A tighter `--reltol` cures that one. Where the diodes are very sharp or the clock
has no edges it does not, and can make it worse. So do not trust an efficiency yet. The manual has
[a meter](docs/manual.md#measure-charge-in-the-netlist) that gets the charge right, and says
[where else to be careful](docs/manual.md#where-to-be-careful). Mending this is the current work.

[`tests/families/expected.txt`](tests/families/expected.txt) lists every case by name, with ngspice's verdict beside
ours, and `families.py` next to it runs them again. (Seven of the 66 families want ngspice or the SkyWater kit, and are
skipped without. The numbers are a Mac's. On Linux one case more is wrong, `sky: coil n=0.01 0.01`.) We publish our
wrong answers as a test that you can run. Ask your vendor for theirs.

## How we check it

- **Every device of the SkyWater 130 kit against ngspice, DC and AC:** 272 devices, 1,249 comparisons, none out of
  tolerance, and 7 more for which ngspice gives no reference. The tolerance is a millionth in DC. In AC it is 3 % for
  MOSFETs and 15 % for resistors and bipolars, because ngspice's slopes are not always those of its own DC curves.
  [The table](tests/kit/kit.md).
- **Circuits with known answers:** the right answer follows from their own equations, as for an 8-bit SAR converter and
  a PLL with a transistor ring oscillator.
- **Converged references:** transient benchmarks against ngspice runs that were tightened until the answer moved by less
  than 0.1 %. Xyce confirms them for the one form of the kit's library that it can read.

`tools/check --kit` runs all of this but the families. The kit is not in this repository, and without it those parts are
skipped. Read the table and not only the exit status: a part that was skipped has not failed, and has not passed either.

Not everything in here is new, and [THIRD-PARTY.md](THIRD-PARTY.md) says exactly what is not. The transistor models are
the BSIM4 and BSIM3 equations of the UC Berkeley BSIM Research Group, restated in Rust: a foundry model is a contract,
not a style choice. No Fortran was harmed, or consulted. We owe ngspice a great deal. It is our referee, our dialect
and, for the transistor models, our source, and where our tables say it is wrong, it ran with the `reltol` of the case
and default options otherwise, on circuits that were built to hurt.

## Agents welcome

Analog design is about to get a lot of new colleagues, and most of them are not people. Sumac is built to be driven by
programs:

- **Exit codes that mean something.** 0: a result. 1: your netlist, your files, or an analysis that failed and said why.
  2: wrong usage. 3: our bug. 130: somebody pressed Ctrl-C. Warnings go to standard error and do not change the code.
- **Machine-readable.** `--stats` writes sizes, times and work done as JSON. Waveforms are SPICE3 raw files.
- **No license server, no seats.** Run one copy or ten thousand. Nobody will call you about it.
- **Scriptable to the core.** Python and C drive the same engine as the command line, and can step a transient from your
  own control loop.

From the root of the repository, with `PYTHONPATH=python`:

```python
import math, sumac

result = sumac.load("examples/rc.cir").run()
print(result["tran"]["out"][-1])   # 0.9932589...
print(1 - math.exp(-5))            # 0.9932620...  the textbook, which forgot the 1 ns rise time
```

Agents that want to change the code start at [AGENTS.md](AGENTS.md).

## Platforms

| Platform | State |
|---|---|
| macOS on Apple silicon | Where it is developed. The full check passes. |
| Linux, arm64 | The full check passes in a container. On GitHub's Ubuntu 24.04 machines it passes without models in Verilog and without every kit device against ngspice. |
| Linux, x86-64 | The full check passes on an Intel Core i7-13700KF with Ubuntu 22.04, models in Verilog and every kit device against ngspice included. On GitHub's Ubuntu 24.04 machines (AMD) 0.0.3 passed it without these two. The errors that our race reaches on the Intel PC are those of an ARM machine in every printed digit. Needs AVX2 and FMA. |
| GPUs | Not yet. Linux first: Apple's have no double precision. |
| Windows | Does not build there today. In the future? Sure. Maybe. Why? |

Under Apple's Rosetta it refuses to start: on macOS 26.0 Rosetta gets our arithmetic wrong, and we'd rather not run than
be wrong. Between two systems the last digits can differ, because part of the mathematics comes from the system's
library.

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
  files, and pass on the notices. The Berkeley models carry terms of their own: read THIRD-PARTY.md before you sell.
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
