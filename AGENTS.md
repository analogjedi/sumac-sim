# For agents

Sumac is a circuit simulator kernel in Rust: fifteen crates, a C interface, a Python package and a command.

## If you were asked to install Sumac, try it or measure it

One command does it all, and it names what is missing:

```sh
python3 tools/first-run --all
```

It builds Sumac, holds four circuits to known answers, downloads the open SkyWater 130 models, builds ngspice 47 to
race against, and runs the whole check. It installs nothing on the system and keeps to `target/`, but for ngspice where
the path of this folder has a blank in it: the report says where that went.

- **Exit status 2** means that it did not begin, and it says why. Mostly something has to be installed first, and then
  it prints the commands. Show the person you work for every command that needs `sudo` or changes their system, wait for
  a yes, and start it again afterwards. `sudo` mostly wants a password, which you cannot type: then let them run that
  command in a terminal of their own. Never ask for the password.
- **On Ubuntu and Debian** this brings all but Rust, so that you ask only once:
  `sudo apt-get update && sudo apt-get install -y build-essential curl zstd python3-dev`. The last one is for models in
  Python that run in the system's, and not needed where uv has a Python of its own. If Rust is missing or too old,
  `first-run` prints the command for it.
- **Python: uv's or the system's, never conda's**, and never install anything into the system's or into a base
  environment. The tools pass over conda's by themselves, also where it comes first in the `PATH`. Do not name it in
  `PYTHON`, and know that `python3 -m venv` makes conda's again where that is the `python3`. "Which Python a model runs
  in" in `docs/manual.md` has the commands for a virtual environment.
- **Models in Verilog** want a newer Verilator and Icarus than Ubuntu has up to 26.04: "Getting Verilator and Icarus" in
  `docs/manual.md` has the commands. Without them our tests of such models do not run, and all else works.
- **It takes longer than most shell tools wait**: 10 to 30 minutes with `--all` on a fast machine and 50 to 95 with few
  cores, most of it our own tests, and a few minutes without. Run it in the background and read what it prints: it says
  what comes, and how long each part took. If your shell ends it, start it again. It keeps what is there already.
- **It needs the network** for the clone, for Rust and for two downloads, whose digests it checks. If your sandbox has
  none, ask for it. It needs no other rights.
- **At the end read `target/first-run/REPORT.md`**, which begins with what was not tested, and tell them, in this order:
  whether Sumac works here; what failed; what did not run, and what it would take; what is known to be wrong on every
  machine ("The record" in `README.md`: trust no charge and no efficiency from `method=gear` or `trbdf2`); how fast it
  is; what they can do next. A test that did not run has not passed: never add it to those that did. The first table of
  the race says how long each simulator takes to get within 2 % of the truth, and who is faster. Keep to its words, also
  where that is ngspice, and give no time without the error beside it. If the report says that the machine was busy, say
  that first, and offer to race again when it is quiet: `python3 tools/first-run --ngspice`.
- **If something failed**, that is worth more to us than a pass. Keep `target/first-run`, change no test, no tolerance
  and no expected number, and offer to write it up as an issue. A person reads it before it is sent.
- **Then ask for a netlist of theirs**: `target/release/sumac run THEIRS.cir --raw out.raw`, and
  `python3 examples/look.py out.raw` shows the result. "Coming from ngspice" in `docs/manual.md` says what is
  different here. If Sumac stops, its message says what it does not know. The SkyWater models are now in
  `target/first-run/root/deps/open_pdks-sky130A/sky130A/libs.tech/ngspice/sky130.lib.spice`.

The rest of this file is for those who want to change the code.

## Build and check

```sh
cargo build --release
cargo test -p sumac-engine
tools/check --quick
tools/check
```

The first gives `target/release/sumac` and `target/release/libsumac_capi.*`, the second runs the tests of one crate, the
third all tests of the workspace, the last everything this machine can run. Two of its parts hold the bipolar model
VBIC 1.2 against ngspice: "VBIC model" one transistor, for which it needs ngspice, and "VBIC circuits" eleven circuits
with stored results. `--kit` adds every device of the SkyWater 130 and GF180MCU kits, SPICE's MOSFET levels 1 to 3 and
the VDMOS on cards of our own, six VBIC cards of our own and the bipolar transistors of IHP's SG13G2 kit, whose three
files lie where `SUMAC_IHP_HBT` says. Read the table that `tools/check` prints, not only its exit status: what was
skipped or did not run has not passed.

## The contract

Right, or an honest stop. Never a wrong waveform with exit code 0. `docs/architecture.md`, "The engine's contract", says
what that asks of the code. Known violations are the rows `WRONG` in `tests/families/expected.txt`. A change may turn
some of them right. It must not add one.

## Where the rules are

- `docs/architecture.md`: how the engine works, and the rules for contributors. Read it before you touch the engine.
- `docs/manual.md`: what Sumac reads, every interface, every option, the known defects.
- MOSFET models: `crates/sumac-bsim4`, and in `crates/sumac-models/src` `bsim3.rs`, `mos1.rs`, `mos2.rs` and
  `mos3.rs`, whose transistor around the channel is in `mosfet.rs`, their old gate capacitances in `meyer.rs` and their
  card, sizes, junctions and noise in `mos_parts.rs`, and `vdmos.rs`, the power MOSFET. A capacitance that is the
  derivative of no charge counts along the way ("Transient analysis" in the architecture). Never use the memory of a
  device for it.
- `tests/kit/classic.lib` has a card for each part of levels 1 to 3 and of the VDMOS. Whoever changes the model adds a
  card there and writes `classic.points` and `classic.md` anew. The head of `classic.md` says how, and names what
  differs from ngspice.
- `CONTRIBUTING.md`: what a pull request needs, and what a sign-off means.
- `THIRD-PARTY.md`: what comes from elsewhere, and on which terms.

## What you must not do

- Add a `Signed-off-by` line, in your name or in anybody's. Only a person can certify where code comes from.
- Loosen a tolerance, edit an expected result or drop a test to make a check pass. If a result moves, show why.
- Report what you did not run. Give the command and its output, and name what failed and what was skipped.
- Copy code whose license does not allow it, or any under the GPL. Bring in foundry data that is under an NDA.
- Use fast-math, make a sum depend on the order of threads, or add a crate from outside.
- Reformat what you do not change: this tree is not formatted with rustfmt.
- Open an issue or a pull request that no human has read.
