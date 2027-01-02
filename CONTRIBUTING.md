# Contributing

Break it, show us, and if you send code, sign for it. The rest is detail.

## What helps most: a circuit that breaks it

A netlist that gets a wrong answer is worth more than a patch, and one that gets no answer is nearly as good. Open an
[issue](https://github.com/analogjedi/sumac-sim/issues/new/choose). The form asks for

- the smallest netlist that shows it,
- what you expected, and how you know,
- your platform and the commit you built (`git rev-parse HEAD`).

"How you know" is the part that counts: a closed form, a hand calculation, a measurement, or another simulator whose
tolerance was tightened until the answer stopped moving. The wrong answers we know of are listed in
[`tests/families/expected.txt`](tests/families/expected.txt). If yours looks like one of them and comes from real work,
send it anyway: it tells us which to mend first.

Publish only what is yours to publish. Nothing that you have under an NDA belongs in an issue, a patch or a test,
however good the bug is. If the circuit needs a foundry's model, try to show the problem with the open SkyWater 130 kit
or with a model card that you made up.

## Code

The rules are in [docs/architecture.md](docs/architecture.md#rules-for-contributors). The ones that people meet first:

- [The contract](docs/architecture.md#the-engines-contract) outranks everything: right, or an honest stop.
- No fast-math, no unordered floating-point sums, and none of the system's mathematics: `real::sin(x)` in place of
  `x.sin()`. The result has the same bits for any number of threads and on every platform, and a test looks for calls
  that would change that.
- A new device model passes `sumac_device::testing::check_batch` at many bias points and agrees with a reference at
  identical voltages.
- Copy no code whose license does not allow it, and none under the GPL. Learn the behavior, cite the paper, write your
  own. What does come from elsewhere gets an entry in [THIRD-PARTY.md](THIRD-PARTY.md).
- The crates depend on nothing outside this repository. Ask before you change that.
- New source files get the license notice from `tools/licence-headers`. `git add` them first: it sees what git tracks.
- This tree is not formatted with rustfmt. Switch off "format on save", or your patch will be about everything.
  `cargo clippy` runs through and has opinions that we have not followed. It is not part of the check, but for the methods
  in `clippy.toml`, which the tests of `tools/` look for.

## The check

```sh
tools/check --quick
tools/check
```

The first command builds and runs the workspace tests, the second runs everything, and `--kit` adds comparisons with
ngspice: every device of the SkyWater 130 and GF180MCU kits, SPICE's MOSFET levels 1 to 3, the VDMOS and VBIC on cards
of our own, and the working devices of IHP's SG13G2 kit, for whose MOSFETs ngspice needs [a compiled
model](docs/manual.md#the-model-that-ngspice-needs-for-sg13g2). (GF180MCU is also held against what its foundry has
published.) It needs Python 3 besides Rust, and the first run takes some minutes, most of them compiling. What needs
Verilator, Icarus Verilog, ngspice or a kit is skipped where they are missing, and [the manual](docs/manual.md) says
where it looks for them. `python3 tools/first-run --kit all` fetches the kits. Paste the table into the pull request,
skipped parts and all.

The families of hard circuits are run by a program of their own. For one family, here a charge pump:

```sh
python3 -B tests/families/families.py --family pump --check target/release/sumac
```

If your change moves a result, say so, and say how you know that the new one is right. A tolerance that was loosened
until the test passed is a bug report with extra steps.

## Patches typed by agents

They are welcome: agents typed most of this code. There is one condition: a human has read the patch, knows where it
comes from, signs it off and answers for it. A sign-off is a statement by a person, so an agent never adds one, not in
its own name and not in yours. The Linux kernel has
[the same rule](https://docs.kernel.org/process/coding-assistants.html).

## Sign-off

There is no contributor license agreement. You keep your copyright, your contribution is under the license of the file
it goes into, as a rule the [Mozilla Public License 2.0](LICENSE), and we ask for one line at the end of every commit
message:

```text
Signed-off-by: Your Name <you@example.com>
```

`git commit -s` adds it. With that line you certify the text below, the Developer Certificate of Origin, word for word
as [developercertificate.org](https://developercertificate.org/) has it. It says that you have the right to pass this
code on and that you know the record of it is public. That goes for the name and the address in the line, too.

```text
Developer Certificate of Origin
Version 1.1

Copyright (C) 2004, 2006 The Linux Foundation and its contributors.

Everyone is permitted to copy and distribute verbatim copies of this
license document, but changing it is not allowed.


Developer's Certificate of Origin 1.1

By making a contribution to this project, I certify that:

(a) The contribution was created in whole or in part by me and I
    have the right to submit it under the open source license
    indicated in the file; or

(b) The contribution is based upon previous work that, to the best
    of my knowledge, is covered under an appropriate open source
    license and I have the right under that license to submit that
    work with modifications, whether created in whole or in part
    by me, under the same open source license (unless I am
    permitted to submit under a different license), as indicated
    in the file; or

(c) The contribution was provided directly to me by some other
    person who certified (a), (b) or (c) and I have not modified
    it.

(d) I understand and agree that this project and the contribution
    are public and that a record of the contribution (including all
    personal information I submit with it, including my sign-off) is
    maintained indefinitely and may be redistributed consistent with
    this project or the open source license(s) involved.
```
