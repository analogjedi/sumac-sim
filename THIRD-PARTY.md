# Third-party material in Sumac

Sumac is distributed under the Mozilla Public License 2.0 (`LICENSE`), copyright D. Jamie Haas and
contributors (`COPYRIGHT`). This file lists every part of the repository that translates, follows, holds data
from or quotes the work of others: one entry per origin, with the paths, the source and its version, its terms,
the place of its notice and the kind of use. Whatever no entry names was written for Sumac.

The kinds of use:

| Kind | Meaning |
|---|---|
| translation | The file restates third-party code in another language or form: the same formulas, constants and decisions. The terms of that code apply to it besides the MPL. |
| follows | Written for Sumac so that it behaves as a third-party program, a standard or a published method does. No code or text was taken. |
| data from | Data or text copied or reduced from third-party files. |
| computed with | Results that a third-party program computed. |
| quoted | Names and short passages quoted in documents. |

Two programs read this file, so the form of the entries matters. An entry is a section with a line `- Kind:`.
Every name in backquotes on its `- Notice:` line, and every item of its `- Paths:` list, is a path from the root
of the repository; `*` stands for any part of one file name. `crates/sumac/tests/notices.rs` fails when such a
path matches no file, when `LICENSE` is not the text that mozilla.org publishes, when a license text inside a
notice file has changed, when a file of the kind translation does not name the notice file of its entry, or when
a file with data of the SkyWater kit that can hold a comment does not carry the kit's notice.
`tools/licence-headers` leaves the paths of the kinds translation, data from and computed with alone when it
puts the license notice into source files.

What a license permits is a question for a lawyer. Where this file says what terms ask for, it quotes them; where
it draws a conclusion, it says "our reading", and that is the reading of engineers.

## Berkeley BSIM4 equations

- Kind: translation
- Source: BSIM4.5.0 and BSIM4.6.2 with the updates that ngspice numbers 4.6.4 and 4.6.5, by the UC Berkeley BSIM
  Research Group, as they are in ngspice 47, `src/spicelib/devices/bsim4v5` and `src/spicelib/devices/bsim4v6`.
- Terms: the file `B4TERMS_OF_USE` in each of the two folders. "The University of California grants the users
  the right to modify, copy, and redistribute the software and documentation, both within the user's
  organization and externally, subject to the following restrictions": not to charge for the University of
  California code itself, to acknowledge the UC Berkeley BSIM Research Group in the product documentation, to
  obey all U.S. Government restrictions governing redistribution or export, and to reproduce any copyright
  notice on any copy or modification.
- Notice: `crates/sumac-bsim4/LICENSE-BSIM4`, with both files of terms as they are and the notices of the
  source files.
- Paths:
  - `crates/sumac-bsim4/src/batch.rs`
  - `crates/sumac-bsim4/src/card.rs`
  - `crates/sumac-bsim4/src/equations.rs`
  - `crates/sumac-bsim4/src/geometry.rs`
  - `crates/sumac-bsim4/src/lib.rs`
  - `crates/sumac-bsim4/src/report.rs`
  - `crates/sumac-bsim4/src/setup.rs`
  - `crates/sumac-bsim4/src/stamp.rs`
  - `crates/sumac-bsim4/src/values_batch.rs`
  - `crates/sumac-bsim4/src/values_equations.rs`
  - `crates/sumac-bsim4/src/values_stamp.rs`
  - `crates/sumac-bsim4/tests/reference/exact-slopes.patch`
  - `crates/sumac-bsim4/tests/reference/log-limiting.patch`

The equations, the parameters with their defaults, the checks of `paramchk` and the noise are translated:
`equations.rs`, `setup.rs`, `card.rs`, `geometry.rs`, `report.rs`. The thermal noise of the channel departs from the
original on purpose, and the junctions have a shot noise that is not in it; the head of `lib.rs` says how. The
structure around them is Sumac's own (`batch.rs`, `stamp.rs`, `lib.rs`), but which nodes and matrix entries a
transistor has is prescribed by the original, so no line can be drawn through these files and the notice covers them
all. The three `values_*.rs` are generated from them by `crates/sumac-bsim4/make_values.py`. The two patches are
changes to `bsim4v5/b4v5ld.c` of ngspice and quote lines of it.

ngspice's own file `COPYING` says that its "Modified BSD" license "is adopted for all of its source code, test
and example files except for the files listed below", and the BSIM4 folders are not in that list; each of them
still holds the Berkeley terms. Sumac keeps the Berkeley terms.

## Berkeley BSIM3 equations

- Kind: translation
- Source: BSIM3v3.2.4 by the UC Berkeley BSIM Research Group, as it is in ngspice 47,
  `src/spicelib/devices/bsim3v32` (not the folder `bsim3`, which holds version 3.3.0).
- Terms: the file `B3TERMS_OF_USE` of that folder, with the same four restrictions as for BSIM4.
- Notice: `crates/sumac-models/LICENSE-BSIM3`, with the terms as they are and the notices of the source files.
- Paths:
  - `crates/sumac-models/src/bsim3.rs`

What is said above about ngspice's `COPYING` holds here too.

## VBIC equations

- Kind: translation
- Source: the VBIC 1.2 model of ngspice 47, `src/spicelib/devices/vbic`: `vbicload.c`, `vbictemp.c`, `vbicsetup.c`,
  `vbicmpar.c`, `vbicask.c` and `vbicnoise.c`. Their heads name Thomas L. Quarles (1985), Mathew Lew (`vbicask.c`) and
  Gary W. Ng (1987, `vbicnoise.c`), Colin McAndrew, Motorola, as author of the model (1995), and Dietmar Warning,
  DAnalyse GmbH, for the implementation (2003).
- Terms: "Copyright 1990 Regents of the University of California. All rights reserved.", and the "Modified BSD"
  license of ngspice, which by its file `COPYING` "is adopted for all of its source code, test and example files
  except for the files listed below"; the folder is not in that list. Source must keep the copyright notice, the
  conditions and the disclaimer; binaries must reproduce them "in the documentation and/or other materials provided
  with the distribution"; the names of the holders may not be used to promote products.
- Notice: `crates/sumac-models/LICENSE-VBIC`, with the notices of the files and the license text as it is.
- Paths:
  - `crates/sumac-models/src/vbic.rs`

The parameters with their defaults, the laws of the temperature, the currents and the charges are translated, value by
value. The slopes are not: dual numbers supply them. The network of the excess phase, the scaling of `gmin` with the
size of a transistor and the limiting of junction voltages are Sumac's own. Of the noise the law of the flicker noise
is ngspice's; where each source lies follows from the network, and the shot noise is that of Sumac's other junctions.
Of the self-heating the default of `selft`, the least `cth` and the 1 W/K of a node without heat are ngspice's; the heat
is the sum of current times voltage over the network, and the temperature enters each law once. `vbicacld.c` was read to
find why its small signals differ, and nothing was taken from it. The files of the folder about the safe operating area
(`vbicsoachk.c`) and about KLU (`vbicbindCSC.c`) were not used.

## PSP 103 and JUNCAP 200 equations

- Kind: translation
- Source: PSP 103.8.2 and JUNCAP 200.6.2 Verilog-A reference files (`psp103.va`, `Common103_macrodefs.include`,
  `PSP103_parlist.include`, `PSP103_scaling.include`, `PSP103_macrodefs.include`, `PSP103_module.include`,
  `JUNCAP200_parlist.include`, `JUNCAP200_varlist.include`, `JUNCAP200_InitModel.include`, `JUNCAP200_macrodefs.include`
  and `releasenotesPSP103.8.2.txt`), co-developed by NXP Semiconductors, Delft University of Technology, and CEA
  (with earlier work by NXP Semiconductors and Arizona State University), as distributed in IHP's open SG13G2 kit
  (`https://github.com/IHP-GmbH/IHP-Open-PDK`, `ihp-sg13g2/libs.tech/verilog-a/psp103`).
- Terms: the copyright notice of `psp103.va` and the Silicon Integration Initiative (Si2) Compact Model Coalition
  In-Code Statement in `releasenotesPSP103.8.2.txt`, which grants its license "subject to the following restrictions".
  There are four: not to charge for the "NXP Semiconductors, Delft University of Technology, and CEA-developed code
  itself", though one "may charge for additions, extensions, or support"; to acknowledge the three in the product
  documentation of "any product based on the software"; that source code and documentation passed on "must retain the
  copyright notice, disclaimer, and list of conditions"; and that binaries passed on "must reproduce" the same three "in
  the documentation and/or other materials provided with the distribution".
- Notice: `crates/sumac-psp103/LICENSE-PSP103`, with the copyright notice and
  the Si2 Compact Model Coalition In-Code Statement as they are.
- Paths:
  - `crates/sumac-psp103/src/batch.rs`
  - `crates/sumac-psp103/src/card.rs`
  - `crates/sumac-psp103/src/equations.rs`
  - `crates/sumac-psp103/src/juncap.rs`
  - `crates/sumac-psp103/src/lib.rs`
  - `crates/sumac-psp103/src/macros.rs`
  - `crates/sumac-psp103/src/report.rs`
  - `crates/sumac-psp103/src/scaling.rs`

The parameter lists with their defaults and ranges, the local, global and binning scaling rules, the mechanical stress
and well-proximity adaptations, the temperature scaling, the surface-potential, current, charge and noise equations of
quasi-static PSP 103.8.2 (`psp103va`), and the full and express junction models of JUNCAP 200.6.2 are translated into
branchless SIMD Rust using dual numbers for derivatives. The batch layout, node collapsing and step limiting are
Sumac's own.

## ngspice: limiting of Newton steps

- Kind: translation
- Source: ngspice 47, `src/spicelib/devices/devsup.c`, functions `DEVfetlim`, `DEVlimvds` and `DEVpnjlim`. The
  file begins with three lines: "Copyright 1990 Regents of the University of California. All rights reserved.",
  "Author: 1985 Thomas L. Quarles" and "Modified: 2000 AlansFixes".
- Terms: the "Modified BSD" license of ngspice (its file `COPYING`): source must keep the copyright notice, the
  conditions and the disclaimer; binaries must reproduce them "in the documentation and/or other materials
  provided with the distribution"; the names of the holders may not be used to promote products.
- Notice: `crates/sumac-bsim4/NOTICE`, with the license text as it is.
- Paths:
  - `crates/sumac-bsim4/src/limiting.rs`

The three functions have the same decisions and constants as the originals, written without branches. The BSIM3
model in `crates/sumac-models` calls them.

## ngspice: device models and source waveforms

- Kind: follows
- Source: ngspice 47, `src/spicelib/devices/dio`, `bjt`, `mos1`, `mos2`, `mos3`, `vdmos`, `sw`, `csw`, `res`, `cap`, `ind`, `vsrc`, `isrc`
  and `asrc`, and `DEVqmeyer` and `DevCapVDMOS` in `src/spicelib/devices/devsup.c`. They go back to SPICE3 of
  the University of California, Berkeley; the VDMOS was made from it by Holger Vogt (2018) and Dietmar Warning (2020).
- Terms: the "Modified BSD" license of ngspice, as above.
- Notice: `crates/sumac-models/NOTICE`, `crates/sumac-circuit/NOTICE`, each with the license text as it is.
- Paths:
  - `crates/sumac-models/src/behavior.rs`
  - `crates/sumac-models/src/bjt.rs`
  - `crates/sumac-models/src/card.rs`
  - `crates/sumac-models/src/diode.rs`
  - `crates/sumac-models/src/junction.rs`
  - `crates/sumac-models/src/linear.rs`
  - `crates/sumac-models/src/meyer.rs`
  - `crates/sumac-models/src/mos1.rs`
  - `crates/sumac-models/src/mos2.rs`
  - `crates/sumac-models/src/mos3.rs`
  - `crates/sumac-models/src/mos_parts.rs`
  - `crates/sumac-models/src/mosfet.rs`
  - `crates/sumac-models/src/switch.rs`
  - `crates/sumac-models/src/vdmos.rs`
  - `crates/sumac-circuit/src/source.rs`

These files give the same results as ngspice for the same model cards and are tested against it. The equations
and the meaning of every parameter were taken from the source files of ngspice; the code is Sumac's own, with
another structure (devices evaluated in batches, derivatives by dual numbers) and partly other formulas, such as
the excess phase of the bipolar transistor, the noise of the MOSFET's channel, the sum of what its gate takes up, the charges of a VDMOS, and the limiting of junction voltages. Whether following equations
this closely makes a file a derived work is not for engineers to say, so the notice and the license text of
ngspice are kept with both crates.

## ngspice: the smooth switch of PSpice

- Kind: follows
- Source: ngspice 47, `src/xspice/icm/xtradev/pswitch/cfunc.mod`, the code model that ngspice puts in the place of a
  switch with a `vswitch` card in its PSpice mode. Its authors are Holger Vogt and Yurii Demchyna. The law is the one
  that the reference manual of PSpice documents.
- Terms: the head of the file says "Copyright 2020 The ngspice team" and "3-Clause BSD".
- Notice: `crates/sumac-models/NOTICE`, with the text of the "Modified BSD" license of ngspice, which is this one.
- Paths:
  - `crates/sumac-models/src/switch.rs`

One formula was taken, the resistance between the two limits; its derivative and the code are Sumac's own. For
`iswitch` ngspice uses another model with another law, which is not used here.

## ngspice and N. J. Kasdin: noise and random values over time

- Kind: follows
- Source: ngspice 47, `src/spicelib/devices/vsrc/vsrcload.c` and `vsrcacct.c` for what the numbers of `trnoise` and
  `trrandom` mean and when a value changes, `src/include/ngspice/1-f-code.h` for the four distributions, and
  `src/frontend/trannoise/1-f-code.c` for the coefficients of the 1/f filter. The last one follows N. J. Kasdin,
  "Discrete simulation of colored noise and stochastic processes and 1/f^a power law noise generation", Proceedings of
  the IEEE 83 (5), 1995, pages 802 to 827, and so does Sumac.
- Terms: `vsrcload.c` and `vsrcacct.c` say "Copyright 1990 Regents of the University of California", `1-f-code.c` says
  "Copyright: Holger Vogt, 2008", and `1-f-code.h` has no head. None of them names a license, so the "Modified BSD"
  license of ngspice holds, as above.
- Notice: `crates/sumac-circuit/NOTICE`, with the license text as it is.
- Paths:
  - `crates/sumac-circuit/src/chance.rs`
  - `crates/sumac-netlist/src/flicker.rs`

The meaning of the numbers and one formula, the coefficients, were taken. The sum is another one than in ngspice, causal
and not circular, and the random numbers come from Sumac's own generator.

## ngspice: netlist language and numerical behavior

- Kind: follows
- Source: ngspice 47, by running it and by reading `src/frontend/inpcom.c`, `inp.c`, `subckt.c`,
  `src/frontend/numparam/xpressn.c`, `src/spicelib/parser`, `src/spicelib/analysis`, `src/maths/ni` and the
  device folders; `docs/spec/sky130-dialect.md` and `docs/spec/ngspice-numerics.md` give the file and line for
  each rule. The runs that these two documents report were made with ngspice 46 where they do not name
  version 47; both say so at their head, and the second lists in its section 0.4 what differs between the two.
- Terms: the "Modified BSD" license of ngspice for most of these files. Of the exceptions that `COPYING` lists,
  these were read: `src/frontend/numparam` ("LGPLv2 or newer"); two files of `src/maths/KLU` ("LGPLv2"), namely
  `klusmp.c`, the wrapper of ngspice, and `klu_defaults.c`, the default settings; `src/maths/sparse` ("unnamed
  MIT license"); `src/osdi` ("MPLv2.0"); and `src/xspice` ("public domain").
- Notice: `crates/sumac-netlist/NOTICE`. No license text is attached, because nothing of the text of ngspice is
  in these files (our reading: behavior is not covered by its licenses).
- Paths:
  - `crates/sumac-netlist/src/*.rs`
  - `crates/sumac-expr/src/functions.rs`
  - `crates/sumac-device/src/shunt.rs`
  - `crates/sumac/src/raw.rs`
  - `docs/spec/ngspice-numerics.md`
  - `docs/spec/sky130-dialect.md`

The reader accepts the netlists that ngspice accepts in the mode the SKY130 kit asks for and gives the same
values; the raw files are in the format ngspice reads and writes; options such as `rshunt` mean what they mean
there. The two documents describe the rules in their own words and as formulas, with the names of functions and
variables of ngspice as references. A comparison of every run of six words in the tracked files with the whole
source of ngspice 47 found, outside the license texts and the BSIM parameter names, only runs of digits, single
letters and everyday phrases; no function of `src/frontend/numparam` has its name in the reader, apart from
words of the netlist language (`agauss`, `gauss`, `aunif`, `unif`, `limit`, `ternary_fcn`) and the words
formula, keyword and message.

## FDLIBM logarithm

- Kind: translation
- Source: FDLIBM, `e_log.c` ("@(#)e_log.c 1.3 95/01/18", https://www.netlib.org/fdlibm/e_log.c), function
  `__ieee754_log`.
- Terms: "Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved. Developed at SunSoft, a Sun
  Microsystems, Inc. business. Permission to use, copy, modify, and distribute this software is freely granted,
  provided that this notice is preserved."
- Notice: `crates/sumac-num/NOTICE`, and next to the code in the source file.
- Paths:
  - `crates/sumac-num/src/math.rs`

Only the core of `ln` is concerned: the two parts of ln 2, the seven coefficients and the grouping of the terms
are those of the original, digit for digit. The reduction of the argument, the special cases, `exp` (which has
the two parts of ln 2 in common with `e_exp.c` and nothing else) and the tests were written for Sumac.

## SkyWater SKY130 process design kit

- Kind: data from
- Source: the open-source kit of SkyWater Technology and Google (https://github.com/google/skywater-pdk; device
  models in https://github.com/google/skywater-pdk-libs-sky130_fd_pr), in the form open_pdks installs as
  `sky130A`. `docs/spec/sky130-dialect.md`, section 0, names the build that was read for the netlist reader;
  which build each data file was made from is not recorded in the files.
- Terms: Apache License 2.0, "Copyright 2020 The SkyWater PDK Authors" (2022 on seven files of the "combined"
  models, its library files among them). Section 4 asks that recipients get a copy of the license, that changed
  files say they were changed, and that the notices be kept.
- Notice: `crates/sumac-bsim4/LICENSE-SKY130`, `crates/sumac-models/LICENSE-SKY130`,
  `crates/sumac-netlist/LICENSE-SKY130`, each with the license text as it is and with what was changed. The
  three reference files and the four circuits also carry the copyright line, the name of the license and what
  was changed in comments of their own. The data files of the netlist reader cannot: every line of them is read
  as data.
- Paths:
  - `crates/sumac-bsim4/tests/reference/limiting.txt`
  - `crates/sumac-bsim4/tests/reference/sky130.txt`
  - `crates/sumac-bsim4/tests/reference/version46.txt`
  - `crates/sumac-models/tests/ngspice/bjt.cir`
  - `crates/sumac-models/tests/ngspice/bsim3.cir`
  - `crates/sumac-models/tests/ngspice/diode.cir`
  - `crates/sumac-models/tests/ngspice/passive.cir`
  - `crates/sumac-netlist/tests/data/sky130_*.golden`
  - `crates/sumac-netlist/tests/data/sky130_*.inst`

These files hold model cards of the kit with every expression evaluated, or what ngspice made of the kit's
subcircuits. The kit itself is not in the repository: tests and benchmarks that need it look for it outside
(`SUMAC_SKY130`, `SUMAC_REFEREE_ROOT`). A comparison of every run of six words in the tracked files with the
netlists, model libraries, scripts and documents of the kit found its text in these files and, as single lines,
in `docs/spec/sky130-dialect.md` (see the quotations below). Elsewhere names of its devices occur, such as
`sky130_fd_pr__nfet_01v8` in the circuits under `tests/referee/circuits`, in `tests/kit` and in the documents,
and the tests of the netlist reader have inputs written in the manner of its model cards, with values of their
own.

The kit as open_pdks installs it also holds schematic symbols for xschem (`libs.tech/xschem`, "Copyright 2021
Stefan Frederik Schippers", Apache License 2.0). A transistor symbol computes the areas and perimeters of drain
and source for a diffusion 0.29 um long. Four files give transistors the same areas and perimeters, by formulas
written anew: `tests/referee/circuits/fets.inc`, `tests/referee/circuits/gen_adder.py`,
`crates/sumac-bsim4/tests/reference/generate.py` and `crates/sumac-netlist/tests/speed.rs`. No line of the
symbols is in the repository.

## GlobalFoundries GF180MCU process design kit

- Kind: quoted
- Source: the foundry's repository of device models,
  https://github.com/fossi-foundation/globalfoundries-pdk-libs-gf180mcu_fd_pr, at commit
  84d7b62dc6fb5809ba8db99e76f70d49a7488981.
- Terms: Apache License 2.0, "Copyright 2022 GlobalFoundries PDK Authors".
- Notice: none; no file and no model card of the kit is in the repository.
- Paths:
  - `docs/spec/gf180-dialect.md`
  - `crates/sumac/tests/side_walls.rs`
  - `tests/foundry/foundry.md`
  - `tests/foundry/test_foundry.py`
  - `tests/kit/test_kit.py`

Tests and comparisons that need the kit look for it outside (`SUMAC_GF180`, `SUMAC_REFEREE_ROOT`) and are
skipped where it is not. What is here of it: the names of its devices, sections and parameters; single lines, as the
head of a subcircuit, in the page about its dialect and in the inputs of the tests of the two tools; from the
results that the foundry publishes with the kit one drain current, in `side_walls.rs`, and in `foundry.md` how far
Sumac and ngspice are from all of them. A comparison of every run of six words in the files that name the kit with
the text of its netlists and documents found nothing else. The circuits in `examples/gf180` were written for Sumac.
`tools/first-run --kit gf180` fetches four files of the kit and its license from the address above. It holds their names
and their SHA-256.

## Results computed with ngspice and Xyce

- Kind: computed with
- Source: ngspice 47 for all of them. Xyce (development build 202612221755, Release-7.10.0-270-g69b9878) for
  confirming half of the references of the benchmark, which ngspice computed, for its own error at default
  options, which is kept with them, for one observation in `tests/corpus/RESULTS.md` (`uic`), and for the
  references in `tests/cards/reference` whose names say so.
  `tests/targets/references.txt` says for each of its few numbers what ngspice and what Sumac found.
- Terms: ngspice is under its "Modified BSD" license, Xyce under the GNU General Public License, "either
  version 3 of the License, or (at your option) any later version". Our reading: numbers that a program
  computes are not covered by the license of the program, and no text of either program is in these files.
- Notice: `crates/sumac-bsim4/NOTICE`, `crates/sumac-models/NOTICE`, `crates/sumac-circuit/NOTICE`,
  `crates/sumac-netlist/NOTICE`; the files in the folder tests at the root say at their head, or the
  programs beside them say, how they were made.
- Paths:
  - `crates/sumac-bsim4/tests/reference/*.f64`
  - `crates/sumac-bsim4/tests/reference/*.txt`
  - `crates/sumac-models/tests/ngspice/*.raw`
  - `crates/sumac-circuit/tests/ngspice/waves.raw`
  - `crates/sumac-netlist/tests/data/*.golden`
  - `crates/sumac/tests/pspice.rs`
  - `tests/cards/reference/*.json`
  - `tests/referee/reference/*.json.gz`
  - `tests/kit/kit.md`
  - `tests/kit/gf180.md`
  - `tests/kit/classic.md`
  - `tests/kit/classic.points`
  - `tests/kit/vbic.md`
  - `tests/kit/ihp.md`
  - `tests/kit/ihp_hbt.md`
  - `tests/vbic/references/*.json`
  - `tests/foundry/foundry.md`
  - `tests/corpus/RESULTS.md`
  - `tests/families/expected.txt`
  - `tests/families/expected-fast.txt`
  - `tests/power/references.txt`
  - `tests/targets/references.txt`

Where the circuits use the SKY130 or the GF180MCU kit, the results also depend on its models; see the entries
above.

`tests/kit/ihp_hbt.md` and `tests/kit/ihp.md` hold differences between two programs that read files of IHP's open
SG13G2 kit (Apache-2.0, "Copyright 2023 IHP PDK Authors", https://github.com/IHP-GmbH/IHP-Open-PDK at commit
e73adb4045731ddec21634146d536380057f6a26). None of its cards or files is in this repository. `tools/first-run --kit
ihp` fetches its 38 model files for ngspice and its license from there, and holds their names and their SHA-256.
The circuits in `examples/ihp` and `examples/sky130` were written for Sumac. The six cards in
`tests/kit/vbic` and those in `tests/vbic` were made up for the tests.

## Public designs used as a test corpus

- Kind: data from
- Source: 42 public repositories of circuit designs for SKY130 and 71 for GF180MCU, each named in
  `tests/corpus/MANIFEST.md` with its address, the commit that was read and its license.
- Terms: of those for SKY130 Apache-2.0 for 27, MIT for 12, Apache-2.0 and MPL-2.0 for 2, and the GNU General
  Public License 3 for one (`lhrodovalho_sky130_rodovalho_ip__sbcs`). Of those for GF180MCU Apache-2.0 for 62, MIT
  for 8, and the GNU General Public License 3 for one, of which no testbench was taken
  (`AdrianSPratama_SSCS-Chipaton-2025_ChipiChapa`).
- Notice: `tests/corpus/MANIFEST.md`.
- Paths:
  - `tests/corpus/MANIFEST.md`
  - `tests/corpus/testbenches.json`
  - `tests/corpus/RESULTS.md`

The designs are not in the repository and were never run as programs. What is here of them: the names of their
repositories and files, the placeholders of their testbenches with the values chosen for them, absolute paths
that some of their netlists contain and that have to be mapped to files of the corpus (those in the home folder
of a design's author are written with `/home/someone`), and what Sumac and ngspice computed from them. No
netlist text was copied; the circuits in `tests/corpus/repro` were written for Sumac to show single defects.

## IEEE 1364 (Verilog procedural interface)

- Kind: follows
- Source: IEEE Std 1364-2005, clause 27 and annex G.
- Terms: the standard is a copyrighted document of the IEEE. The file declares the types, constants and
  functions that a program needs to be loaded by a Verilog simulator; no header of a simulator was used.
- Notice: `cosim/icarus/vpi_ieee1364.h`, at its head.
- Paths:
  - `cosim/icarus/vpi_ieee1364.h`

The file has 277 runs of six words, its comments counted. It shares 16 of them with the VPI header of Icarus
Verilog 13, 7 with the one of Verilator 5 and 17 with the stand-in header of ngspice 47. Without comments it
has 190 and shares 18, 44 and 17: the names and the order of the members of structures that the standard
prescribes. The module that uses it, `cosim/icarus/sumac_vpi.c`, shares none with the VPI modules of ngspice.

## IEEE 1666 (SystemC)

- Kind: follows
- Source: IEEE Std 1666-2011.
- Terms: as for IEEE 1364. The file holds declarations only, for compiling the adapter where SystemC is not
  installed; it is not a part of the adapter and nothing of the SystemC library is in the repository.
- Notice: `cosim/systemc/standin/systemc`, at its head.
- Paths:
  - `cosim/systemc/standin/systemc`

## Published methods

- Kind: follows
- Source: papers, each named where its method is used: Gilbert and Peierls 1988, Eisenstat and Liu 1992,
  Amestoy, Davis and Duff 1996, Tarjan 1972, Duff 1981, Duff and Koster, Hager 1984 and Higham for the sparse
  solver; the Gummel-Poon model; the trapezoidal rule, Gear's method and TR-BDF2 for time integration.
- Terms: none that we know of. Our reading: a method is not covered by copyright, its code is, and no code was
  taken.
- Notice: none; the source files name the papers.
- Paths:
  - `crates/sumac-sparse/src/*.rs`
  - `crates/sumac-engine/src/tran.rs`
  - `crates/sumac-models/src/bjt.rs`

The sparse solver was written from the papers (`docs/spec/sparse-lu.md` forbids opening KLU, BTF and NICSLU
while working on it). Its files were compared with the copies of KLU, BTF, AMD and COLAMD of SuiteSparse that
Trilinos and ngspice hold, with KLU2 and Basker in Trilinos, and with Sparse 1.3 in ngspice: the runs of six
words that both have are runs of digits and phrases such as "the condition number of the matrix".

## Public-domain methods and physical constants

- Kind: follows
- Source: SplitMix64 (Sebastiano Vigna) and the FNV-1a hash (Fowler, Noll and Vo), both dedicated to the public
  domain by their authors; xorshift generators (Marsaglia 2003) and the polar method for normal numbers
  (Marsaglia and Bray 1964), both published; CODATA 2014 values of physical constants, as ngspice has them.
- Terms: none.
- Notice: none; the source files name the methods.
- Paths:
  - `crates/sumac-num/src/random.rs`
  - `crates/sumac-sparse/src/testing.rs`
  - `crates/sumac-circuit/src/constants.rs`
  - `crates/sumac-bsim4/src/setup.rs`

Each is a few lines written for Sumac around published constants. The same generators are in some tests.

## Quotations in the documents

- Kind: quoted
- Source: the documents under `docs/spec` describe other programs from their sources and documents and quote
  names, messages and short passages: ngspice 47; Xyce (its C interface and what its files say about
  co-simulation); SuiteSparse, published papers and the manuals of compilers; and the two open kits, of whose
  netlists `docs/spec/sky130-dialect.md` and `docs/spec/gf180-dialect.md` quote single lines as examples (the head
  of a subcircuit, an instance, the beginning of a model card).
- Terms: those of each program. Among the files of ngspice that `docs/spec/cosim.md` describes is
  `src/xspice/verilog/vpi.c`, which carries the GNU General Public License 2 or later. Our reading:
  descriptions in one's own words, with names and short quotations, are not copies.
- Notice: none; each document names its sources where it uses them.
- Paths:
  - `docs/spec/cosim.md`
  - `docs/spec/gf180-dialect.md`
  - `docs/spec/gpu-portability.md`
  - `docs/spec/ngspice-numerics.md`
  - `docs/spec/sky130-dialect.md`
  - `docs/spec/sparse-lu.md`

## Developer Certificate of Origin

- Kind: quoted
- Source: Developer Certificate of Origin, version 1.1, https://developercertificate.org/.
- Terms: "Copyright (C) 2004, 2006 The Linux Foundation and its contributors. Everyone is permitted to copy and
  distribute verbatim copies of this license document, but changing it is not allowed."
- Notice: `CONTRIBUTING.md`, with the text as it is.
- Paths:
  - `CONTRIBUTING.md`

The block of text at the end of that file is the certificate, word for word. The rest of the file was written for
Sumac.

## Xyce

Nothing in the repository is taken from Xyce, which is under the GNU General Public License, version 3 or later.
The numeric constants and every run of six words of the tracked files were compared with its source and its
regression suite. No constant is shared with Xyce alone. The runs of words that both have are: the license texts
and notices that the notice files hold, which Xyce holds as well; names of BSIM parameters with their values, in
the order in which model cards give them; lines of the Berkeley BSIM4 code in the two patches, which Xyce has in
its own BSIM4 model and which reached Sumac from ngspice (above); names, parameters with their defaults and formulas
of PSP 103 and JUNCAP 200 in `crates/sumac-psp103` and in the cards of `tests/bits/decks/cards.cir`, which Xyce has in
code that comes from the Verilog-A of the same authors and which reached Sumac from the files in IHP's kit (above);
lines of netlists such as `l 0 0 w 0 0`; runs
of digits; and phrases that manuals of SPICE simulators have in common, such as "flows from the positive node
through". Xyce occurs in three ways: `tests/referee` runs it, when it is installed, as a second simulator to
compare with; `docs/spec/cosim.md` describes its C interface; a few documents name it.

## Programs that are used and not included

Sumac's crates depend on no crate outside this repository (`Cargo.lock`), and the Python package on the standard
library alone, with numpy used when it is installed. The adapters under `cosim` build models against programs
that the user installs: Icarus Verilog, whose `vvp` loads the VPI module and is under the GNU General Public
License; Verilator, whose runtime becomes a part of each model library and is under the GNU Lesser General Public
License 3 or the Artistic License 2.0; Python; and SystemC. None of their files is here. `cosim/README.md` says
the same.

## What is not here

The repository holds no file and no data of a foundry kit other than the open SKY130 kit, of the open GF180MCU
kit no more than its entry above says, and of IHP's open SG13G2 kit the names of its devices, files, sections and
parameters and a few single values that tests, examples and the manual mention: every data file is in one of the entries. The rule is in
`docs/architecture.md`: "Confidential foundry files never enter this repository, its tests or its issue tracker."
