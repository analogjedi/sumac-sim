# For agents

Sumac is a circuit simulator kernel in Rust: thirteen crates, a C interface, a Python package and a command.

## Build and check

```sh
cargo build --release
cargo test -p sumac-engine
tools/check --quick
tools/check
```

The first gives `target/release/sumac` and `target/release/libsumac_capi.*`, the second runs the tests of one crate, the
third all tests of the workspace, the last everything this machine can run. `--kit` adds every SkyWater 130 device. Read
the table that `tools/check` prints, not only its exit status: a part that was skipped has not passed.

## The contract

Right, or an honest stop. Never a wrong waveform with exit code 0. `docs/architecture.md`, "The engine's contract", says
what that asks of the code. Known violations are the rows `WRONG` in `tests/families/expected.txt`. A change may turn
some of them right. It must not add one.

## Where the rules are

- `docs/architecture.md`: how the engine works, and the rules for contributors. Read it before you touch the engine.
- `docs/manual.md`: what Sumac reads, every interface, every option, the known defects.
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
