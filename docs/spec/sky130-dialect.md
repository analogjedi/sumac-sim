# SKY130 netlist dialect: what the Sumac parser must do

Status: study of 2026-12-22, from which the reader (`crates/sumac-netlist`) was written. The reader does all of the first table of section 12, and of the second Monte Carlo, `.func`, `.if`, `.global`, the comments and `libs.tech/combined`. What it does today is said in "Netlist dialect" in [manual.md](../manual.md) and at the head of `crates/sumac-netlist/src/lib.rs`; how it compares with ngspice 47, device by device, is in `tests/kit/kit.md`.

## 0. Scope, sources, how to read

| Tag | Meaning |
|---|---|
| [R] | Read from source; file:line given |
| [S] | Measured by a throwaway script over every file reachable from the library section |
| [X] | Observed by running ngspice. **The binary run was ngspice-46**; source read is ngspice-47 |
| [B] | Belief / inference. Verify before relying on it |

Path shorthands:
- `PDK` = the repository `sky130_fd_pr` (SkyWater/Google layout)
- `NG` = `src/` in the sources of ngspice 47
- `ODK` = open_pdks build `sky130A`, from https://github.com/fossi-foundation/ciel-releases/releases/tag/sky130-ff08c23db8359afce3f134c454e7930586d0641c (`common.tar.zst` sha256 `7f7e8dcbb7b98ab15a5f9ed0acd3bd3f933f1925171724a9af25b18a1cd6f457`, `sky130_fd_pr.tar.zst` sha256 `a6bdab2e6ff8f8eeb818898b2b4841d9d53fa3dfef6dd2548380ae32f344eb4f`). `ODK/ng` = `libs.tech/ngspice`, `ODK/comb` = `libs.tech/combined`, device files in `libs.ref/sky130_fd_pr/spice`.

"ngspice default" = no `ngbehavior` set. "ngspice hsa" = `set ngbehavior=hsa`, which open_pdks ships in both `spinit` files. **The two modes simulate the same netlist differently** (sections 3, 4, 6). Most users run hsa.

## 1. Library structure

### 1.1 PDK repo (`PDK/models/sky130.lib.spice`, 369 lines) [S]
- Sections: `tt sf ff ss fs ll hh hl lh`. **There is no `mc` section.**
- `ll hh hl lh` use the tt MOS corner with different R/C files.
- Each section body is `.include` lines only. Paths are quoted and relative to the **including file**.
- Per section: 149 files reached (145 contain statements), no duplicate or missing files. Union over sections: 279 files, 1,166,833 lines, 31,016,716 bytes.

### 1.2 One corner (tt), size [S]
| Item | PDK repo | ODK/ng | ODK/comb |
|---|---|---|---|
| Files | 149 | 169 | 118 |
| Physical lines / bytes | ~262,000 / 7.0 MB | not measured | not measured |
| Logical lines (after `+` joining) | 2,671 | 2,942 | 2,639 |
| Characters in logical lines | 5.98 M | 5.85 M | 2.57 M |
| Parameter assignments | 16,467 (14,603 global, 1,864 in subckts) | 14,060 (11,851 global) | 4,041 (1,687 global) |
| `.param` cards | 559 | 700 | not recorded |
| `.model` cards | 1,001 (919 MOS) | 1,019 (925 MOS) | 545 (451 MOS) |
| `.subckt` | 162 | 188 | 221 |

A logical line can be tens of kilobytes. The tokenizer must not have a line length limit.

## 2. Lexical rules

### 2.1 Lines, comments, continuation
| Rule | Detail | Evidence |
|---|---|---|
| Full-line comment | First non-blank char `*`; ngspice also treats `$` and `#` this way, and empty lines | [R] inpcom.c:674 (`inp_stitch_continuation_lines`), 3581 (`inp_stripcomments_line`) |
| Inline comment | `$ ` (486 in PDK union), only when `$` is preceded by space, comma or tab. `;` and `//` are also stripped by ngspice but unused here. Quoted strings are skipped | [R] inpcom.c:3581 |
| Continuation | Leading `+`. **Comment and blank lines between a line and its continuation are skipped** | [R] inpcom.c:674 |
| Empty continuation | `+ ` with nothing after it occurs (first line after `.subckt`) | [S] nfet_01v8 pm3 file |
| Trailing `\\` continuation | Supported by ngspice; not seen in PDK | [R] |
| Tabs | 62 lines in union | [S] |
| Comment blocks that look like code | Spectre `statistics {}` blocks are all `*` comments. Ignore | [S] |

Union physical-line statistics [S]: 1,072,715 continuation lines, 87,188 `*` comments, 537 blank.

### 2.2 Case
Everything is case-insensitive: element letters, dot-cards, parameter names, function names (`AGAUSS`, `agauss`, `EXP`), units. ngspice lowercases every line except `.lib`/`.include` file names [R] (inpcom.c, `inp_casefix` at about line 3476). Preserve file names byte for byte.

### 2.3 Dot-cards used [S]
| Card | PDK union count | Notes |
|---|---|---|
| `.model` | 4,193 | inside and outside `.subckt` |
| `.param` | 830 | many assignments per card |
| `.include` | 266 (+1 broken, 2.7) | quoted in PDK; **unquoted in ODK/comb** |
| `.subckt` / `.ends` | 190 / 190 | |
| `.option` | 1 | `.option scale=1.0u` in `models/all.spice:1-2` |
| `.lib` / `.endl` | top file | `.lib name` opens, `.endl [name]` closes. `.lib file section` selects |

ODK/comb additionally has `.options parser scale=1.0u` (Xyce syntax, `continuous/models_global.spice:22`); ngspice ran the library with it present, without error [X]. Not found anywhere: `.func .if .global .temp .nodeset .csparam`. (`.func` not checked in ODK.)

### 2.4 Numbers and suffixes
- Forms present [S]: `1`, `1.`, `.5`, `-2.5e-3`, `6.255e-015` (950 three-digit exponents), `4.148E-09` (152 capital E), leading-dot (690).
- Suffixes present in PDK: `u` (63), `f` (45), `n` (2). ODK uses `u` and `n` at least.
- ngspice numparam suffixes: `T G K MEG M U N P F A`, case-insensitive; **`M` = milli, `MEG` = 1e6** [R] NG/frontend/numparam/xpressn.c (`parseunit`). Trailing unit letters are ignored (`10uF` = 1e-5) [X].
- `1mil` evaluates to 0.001 inside a numparam expression [X] (the netlist number parser has `mil`; expressions do not). `1x` = 1 [X]. Exponent and suffix combine: `1e3meg` = 1e9, `2.5e-3k` = 2.5 [X].

### 2.5 Quoting and expression delimiters
| Style | PDK union count | Example |
|---|---|---|
| `{expr}` | 38,188 | `vth0 = {0.519+a*(b/sqrt(l*w*mult))}` |
| `'expr'` | 237 | `c1 c0 a 'czero'` |
| `{"expr"}` (quotes inside braces) | 1 | `dw = {"-tol_nfom/2-nfom_dw/2"}` |
| bare value that is an identifier | 46 `.param`/instance values, plus `w=w l=l m=m mult=mult` on instance lines | |

ODK/comb nests braces (`{a+{b}}`-style values occur) [B for exact forms; a naive strip of the outer braces failed on ODK/comb and succeeded once inner braces were treated as parentheses [S]]. Treat `{ }` and `' '` as grouping at any depth, and `"` inside braces as ignorable.

ngspice rewrites `'...'` to `{...}` and removes a `params:` keyword [R] inpcom.c:3682, ~3877. `params:` does not occur in the PDK.

Spaces around `=` are everywhere (`lmin = 8.0e-06`). Split `key = value` on the `=`, never on whitespace.

### 2.6 Operators and functions [S]
Operators present: `+ - * / **` (once) `> <` `?:` (5), `,` in calls. `^` was not seen.

| Function | PDK union | ODK/ng tt | ODK/comb tt | ngspice numparam semantics [R xpressn.c] |
|---|---|---|---|---|
| sqrt | 15,468 | 3,436 | 324 | |
| v() | 60 | 106 | 65 | behavioural (node voltage), section 7 |
| agauss(nom,abs,sig) | 0 | 3,418 | 340 | `nom + abs/sig*N(0,1)`; returns nom if abs<=0 or sig<=0 |
| gauss(nom,rel,sig) | 0 | 0 | 19 | `nom + nom*rel/sig*N(0,1)` |
| abs, min, max | 38, 25, 6 | 51, 33, 8 | 13, 11, 7 | |
| pow, pwr | 29, 6 | 29, 12 | 0, 5 | numparam: `pow(x,y)` = C `pow` (signed base; negative base with non-integer y is NaN), `pwr(x,y)` = `pow(|x|,y)` (xpressn.c:136-141) |
| exp, log | 12, 3 | 13, 5 | 11, 4 | `log` = **natural** log |
| cosh, tanh | 4, 4 | 6, 6 | 4, 6 | |
| floor | 1 | 1 | 1 | toward -inf; `int` truncates |

`dev/gauss=` appears on 3 lines / 8 keys (MiM caps, `cap_var_lvt`); it is Spectre-style mismatch annotation and ngspice ignored it [X].

**Two evaluators, two semantics.** A `v(...)` expression goes to the B-source evaluator [R NG/spicelib/parser/ptfuncs.c]: `pow(x,y)` with x<0 gives `pow(x,round(y))` if y is within 10 ulp of an integer else 0 (lines 69-87); `pwr(x,y)` = `sign(x)*|x|^y` (lines 125-135); divide adds a fudge term to the denominator (lines 55-60). `pow(0,y)` is 0 even for y=0. The **`^` operator** in a B-source is a third function, `PTpowerH` (inpptree.c:129, ptfuncs.c:90-120): in hsa, x<0 gives `pow(x,round(y))` and x=0 gives 0; in default it behaves like B-source `pow`, except that `0^0` follows C `pow` (1).

#### numparam precedence and power [R xpressn.c; X]
From tightest: unary; `^ **`; `* / % \`; `+ -`; comparisons; `&&`; `||`; `?:`.

| Expression | ngspice default result | Note |
|---|---|---|
| `-2^2` | -4 | |
| `2^3^2` | 64 | left associative |
| `(-8)^(1/3)` | 2 (**hsa: 1**) | default `^` = `pow(fabs(x),y)`; hsa with x<0 is `pow(x,round(y))` (xpressn.c ~786) |
| `(-2)^3` | 8 (**hsa: -8**) | same |
| `0^0` | 1 (**hsa: 0**) | hsa returns 0 whenever the base is 0 |
| `pow(-2,3)` / `pwr(-2,3)` | -8 / 8 | same in both modes (xpressn.c:136-141) |
| `a*-b` | error "wrongly determined negation" | |
| `a*-b+2` (a=2,b=3) | **4** (correct: -4) | silent ngspice bug: the sign lands on the next number |

No `*-identifier` pattern was found in the PDK tt files [S], so implementing unary minus correctly is safe.

### 2.7 Two broken lines in the PDK repo [S, X]
1. `PDK/cells/nfet_05v0_nvt/sky130_fd_pr__nfet_05v0_nvt.pm3.spice:16` reads `include "sky130_fd_pr__esd_nfet_05v0_nvt.pm3"` (dot missing). It parses as a current source and **every corner fails to load** in ngspice: `Not enough parameters for i source`. Commenting out that line makes the library load.
2. `PDK/models/r+c.mrp1monte.spice:33` lacks the `r` prefix: `sky130_fd_pr__res_generic_po r0 r1 sky130_fd_pr__res_generic_po__monte r = {r_tot} tc1r = {tc1} tc2r = {tc2}`. It parses as a switch (`s`). Loading succeeds; instantiating `res_generic_po` fails with `Unable to find definition of model`.

ODK/ng loads in both ngspice modes without these failures [X] (a search of ODK for the two exact bad patterns found none).

## 3. Parameters and scoping

### 3.1 What the PDK actually needs [S]
Checked on all 9 repo sections: global names are unique (14,594 to 14,603, **zero redefinitions**), zero forward references at global level, zero undefined names, zero duplicate subckt names, no subckt parameter shadows a global, no local forward references. **The repo library needs no user-defined globals.**

Reference kinds from subckt bodies: global 14,822; local 11,647; formal 77; `temper` 93.

User netlists are not so polite; implement the ngspice rules below.

### 3.2 ngspice resolution rules
| Situation | Behaviour | Evidence |
|---|---|---|
| Same global assigned twice | last wins | [R] inpcom.c:5466 `inp_sort_params`; [X] |
| Forward reference between params in one scope | resolved by dependency sort; cycle (depth > 1000) is an error | [R] same; [X] |
| `.param` anywhere inside a subckt | hoisted to the top of the subckt and **turned into a formal parameter** | [R] inpcom.c:5630, 5577 |
| Instance override of such a parameter, even a derived one (`j={k*2}`, instance `j=7`) | override wins | [X] |
| Instance passes a name the subckt does not have | **silently dropped** | [R] inpcom.c ~4148; [X] |
| Instance passes params to a subckt that declares none | error `Mismatch: 0 formal but N actual params` | [X] |
| Argument expression on an X line | evaluated **in the child scope** (`.param l=1` in child, `x0 ... w={l*2} l=0.5` gives w = 1.0 from the child's l) | [R] numparam `nupa_subcktcall`; [X] |
| Name not local | looked up through the caller chain (dynamic, not lexical, scoping) | [R] numparam scope stack |
| Numeric literal vs expression arguments | literals are bound first, then expressions in formal order (not instance-line order) | [R] numparam; [X] |
| Param containing `agauss` (and similar) | converted to a zero-argument function: **re-drawn at each use** | [R] inpcom.c:1151, 8240; [X] two resistors using the same `s` got 1002.41 and 1020.13 |
| `{s*1}` where `s` is such a param, defined globally | drawn once; same in both instances | [X] |
| Param containing `temper` | also converted to a function, evaluated at analysis temperature | [R] inpcom.c:8018, 7463 |

The PDK drops parameters in practice: many internal `X` lines pass `m=` to subckts that have no `m` (nfet_01v8_lvt, pfet_01v8, the whole RF family) [S]. A strict "unknown parameter" error would reject the PDK.

A call with a parameter that the subcircuit does not have: ngspice says nothing and ignores it if the subcircuit has parameters of its own, and stops if it has none. `x1 a b nfet widht=2` thus runs with the default width. Sumac refuses such a call and names the parameter. The exceptions are what the kit and its schematic symbols pass in practice: `m`, which multiplies the devices inside; the sizes `w l nf ad as pd ps nrd nrs sa sb sd`; and `mf` and `mult` if they are 1 or equal to `m`. The last two groups are ignored with a warning.

### 3.3 Required subckt parameter features
- Defaults on the `.subckt` line (`w=1 l=1 mult=1`), and on `.param` cards inside the body. Both forms are formals.
- Defaults may reference other parameters (`nrd = {0.14/w}` in ODK/comb).
- Values may be bare parameter names (`sb=sb_cadfixedvalue_nvhv`).
- Parameters named `as` occur. Do not reserve it.
- Parameter names are very long and contain `__` (`sky130_fd_pr__nfet_01v8__vth0_slope_spectre`). Intern them.

## 4. FET subckts and model binning

### 4.1 Shape (PDK repo) [S]
```
.subckt  sky130_fd_pr__nfet_01v8 d g s b
+ 
.param  l = 1 w = 1 ad = 0 ... sa = 0 sb = 0 sd = 0 mult = 1 nf = 1.0
msky130_fd_pr__nfet_01v8 d g s b sky130_fd_pr__nfet_01v8__model l = {l} w = {w} ... nf = {nf}
.model sky130_fd_pr__nfet_01v8__model.0 nmos
+ ... lmin = .. lmax = .. wmin = .. wmax = ..
+ toxe = {4.148e-09+sky130_fd_pr__nfet_01v8__toxe_slope_spectre*(4.148e-09*1.0*(sky130_fd_pr__nfet_01v8__toxe_slope/sqrt(l*w*mult)))}
+ vth0 = {0.519+..._vth0_slope_spectre*(..._vth0_slope/sqrt(l*w*mult))}
.model ...__model.1 nmos ...
.ends
```
- The M line names the **base** name; cards are `base.0, base.1, ...`. Some RF groups do not start at 0.
- Neither `mult` nor `m` is passed to the M device.
- The model card follows the M line: model references must be resolved after the whole scope is read.
- 74 M lines carry `l w ad as pd ps nrd nrs sa sb sd nf`; 5 lack `sa..nf`.
- HV (`g5v0d16v0`) subckts wrap a second subckt (`xmain1 ... __base`) plus behavioural drain resistor and two diodes; defaults include `delvto mf m sa sb sd mult`.
- 51 binned groups and 919 MOS cards in repo tt; `nfet_01v8` 180, `pfet_01v8_hvt` 198, `pfet_01v8` 108, `nfet_01v8_lvt` 88. File header comments about bin counts are stale (says 63 for `nfet_01v8`).
- **Model names are scoped to the subckt.** The same base name (`sky130_fd_pr__rf_*__model`) is used by 2-5 different RF subckts, each with its own cards and indices [S]. Look bins up inside the instantiating subckt's scope first; 51 groups means 51 (subckt, base) pairs, only 30 distinct base names.
- HV wrappers pass `sb=sb_cadfixedvalue_nvhv` (1.585) or `sb_cadfixedvalue_pvhv` (1.19) to the inner FET, not 0 [S].
- No two bins of a group overlap in their interiors; neighbours **share edges** (635 touching pairs for `nfet_01v8`). Many bins are slivers about 10 nm wide or less (RF, ESD, NVT).

### 4.2 Instance dependence of model cards [S, numeric evaluation at two different (l,w,mult,nf) points]
| Library section | MOS cards | Numerically constant | Instance dependent |
|---|---|---|---|
| repo tt (nominal) | 919 | **919** | 0 |
| ODK/ng tt | 925 | **925** | 0 |
| ODK/ng tt_mm | 925 | 29 | `toxe` 891, `vth0` 707, `voff` 626, `nfactor` 331, `tox` 5 |
| ODK/comb tt | 451 | 93 (see note) | `rsh` 358 (depends on `w`, `nf`) |
| ODK/comb tt_mm | 451 | 20 (see note) | `rsh` 358, `toxe` 68, `vth0` 65, `voff` 47, `nfactor` 28, `tox` 5 |

Every repo card textually references `l, w, mult`, but the terms are multiplied by `*_slope_spectre = 0.0` (global, set in the device `.pm3.spice` / corner files). Constant folding removes the dependence.

Note on ODK/comb: the script behind the [S] numbers could not resolve a handful of `sky130_fd_pr__nfet_05v0_nvt__*` names referenced by some cards; they are defined only in `*.corner.spice` files that the combined `tt` section does not appear to include. Not checked in ngspice. Unresolved names in never-instantiated subckts must not be fatal.

### 4.3 Bin selection rule in ngspice [R NG/spicelib/parser/inpgmod.c]
`inp2m.c` first tries an exact model name; only if that fails does `INPgetModBin` run (line 254).

```
require l and w on the M instance line
scale  = variable "scale"  else 1
wnflag = variable "wnflag" else (hs or spe mode ? 1 : 0)
if instance has nf:
    if instance has wnflag:  div = (wnflag_inst != 0) ? nf : 1
    else:                    div = (wnflag != 0)      ? nf : 1
else: div = 1
L = l * scale
W = w / div * scale
candidates: BSIM3*, BSIM4*, HiSIM* models whose name is <base>.<digits>
match: in_range(L, lmin, lmax) && in_range(W, wmin, wmax)
in_range(v,a,b) = |v-a| < 1e-9 || |v-b| < 1e-9 || (a < v && v < b)      // lines 239-250
```
- Limits are **inclusive with 1e-9 absolute tolerance (1 nm)** in this function.
- Model-card limits are not multiplied by `scale` (they are in metres).
- First match in the model list wins. `INPmakeMod` prepends (inpmkmod.c:28-62), so **the last-defined matching card wins**. Duplicate names are ignored.
- **Exactly 1 nm beyond an edge the choice hangs on the last bit.** The size on the M line passes through `INPevaluate`, which multiplies the digits by a power of ten (`NG/spicelib/parser/inpeval.c`), so `1.001` arrives as 1.0010000000000001 and `1.001e-6 - 1e-6 < 1e-9` is false, while with the nearest double of 1.001 it is true. ngspice 47 run on `pfet_01v8_hvt` with sizes handed down through a subcircuit's parameters, so that nothing is pruned: with l = 1.001, w = 3.001 or w = 5.001 it takes the card of the bin the size lies in, with l = 0.501 that of the bin below. Sumac converts numbers exactly and takes the card below in all four. At w = 0.75008, l = 1.001 its drain current is then 5.7e-5 smaller at Vds = Vgs = -1.8 V and 1.1e-4 smaller at Vgs = -0.5 V. Sizes on the 5 nm grid of the process never sit 1 nm from an edge.

**In hs/spe mode a second, different rule runs first** [R NG/frontend/subckt.c:623-706, inpcom.c:931-1008 `inp_get_w_l_x`]. It is keyed on the **`X` line that calls the subckt, not on the M line inside it**:
```
on each X line, before numparam runs, read the text after " w=", " l=", " nf=" with the plain SPICE number parser
  w or l missing, or any of w/l/nf not a literal number (w={wn}, w='3', w=w) -> no pruning for this call
  nf missing -> nf = 1   (the subckt's own nf default is NOT consulted)
if w > 0 and l > 0: delete from the subckt copy every .model that has all of " lmin=" " lmax=" " wmin=" " wmax=" and fails
  csl = (float)scale * (float)l
  csw = (float)scale * (float)w / (float)nf        // nf divides regardless of wnflag
  keep if csl >= (float)lmin && csl < (float)lmax && csw >= (float)wmin && csw < (float)wmax   // half open, no tolerance
```
The surviving cards then go through `INPgetModBin` above, using the **M line's** w, l, nf. Consequences [X]:
- `x1 ... dev w=3 l=0.15` where the subckt defaults `nf=2`: pruning keeps only the W=3 bin, the M line then asks for W=1.5, and the load fails with `could not find a valid modelname`.
- `w={4}` on the X line skips pruning, so the inclusive 1e-9 rule applies (with W/nf, because wnflag=1) and all bins are materialised. `w=4` literal prunes half-open. **The same geometry can load or fail depending on how it is written.**
- Internal X lines of the form `w={w}` / `w=w` (HV `g5v0d16v0` base devices) are never pruned. Internal RF X lines with literal `w = 1.65` are.
- The comparison is **single precision**. `1e-6f*0.65f < 6.5e-7f`, so in hsa a `w=0.65 l=0.15` `nfet_01v8` does *not* go to the bin whose `wmin` is 0.65: it gets `model.98` (`wmin=0.64 wmax=0.65`). Repo tt edge values (um) where the float product falls below the limit: W 0.1405 0.295 0.52 0.65 0.82 1.675 1.685 5.055 7.095 16.505 17.505 20.355 21.505 26.505 40.315; L 0.655 0.895 [S]. With no bin below, the device is rejected: `special_nfet_pass_lvt w=0.295 l=0.15` loads in default and fails in hsa. For `w=0.65` the current difference was below 1e-5 relative (cards agree at the shared edge).

### 4.4 Observed differences [X]
Toy bins: .0 L 0.1-0.2 W 1-2; .1 L 0.2-0.4 W 1-2; .2 L 0.1-0.4 W 2-4 (um, scale=1u). All hsa rows assume literal numbers on the X line (4.3).

| Case | default | hsa |
|---|---|---|
| l=0.2 (shared edge) | .1 (later defined) | .1 (lower-inclusive) |
| l=0.4, w=4 (global max) | accepted | **fails** |
| w=0.9995 or l=0.0999 (0.5 nm / 0.1 nm below min) | accepted | **fails** |
| w=3 nf=2 | .2 (W=3) | .0 (W=1.5) |

With the real PDK:
- `nfet_01v8 w=4 l=0.15 nf=4`, Vgs=Vds=1.8: **1.89781 mA default, 2.00419 mA hsa** (5.6% different bin).
- `nfet_01v8 w=100 l=0.15` (upper `wmax`): simulates in default (41.09 mA), **fails to load in hsa**.
- 11 other edge geometries gave identical currents in both modes (6 digits).

So: bin width key is total W in default mode and W/nf in hsa (W and nf as written on the X line for pruning, on the M line for the final lookup). open_pdks ships hsa, so W/nf is what SKY130 users actually get.

## 5. `.option scale`

- Set once in the repo, in `models/all.spice` (`.option scale=1.0u`), which the `.lib` sections do reach; also `ODK/ng/all.spice:2` and `ODK/comb/continuous/models_global.spice:21`.
- In hs/spe mode ngspice pre-scans `.option` lines for `scale=` before expansion (needed for 4.3) [R NG/frontend/inp.c ~871-935]; in all modes options become variables at deck setup (~1375-1400).
- It is **global**: it applies to the user's own devices too, not only PDK ones. Instance `w=1` means 1 um.

| Device | Scaled by `scale` | Scaled by `scale^2` | Not scaled | Evidence |
|---|---|---|---|---|
| M (BSIM4v5, the device used for `version=4.5`) | w, l, ps, pd, **sa, sb, sd, sc** | as, ad | nrd, nrs, nf, m, sca, scb, scc, **model lmin..wmax** | [R] bsim4v5/b4v5par.c:35-113; [X] `sa=2` read back as 2e-6 |
| M (BSIM4v6, the device used for `version=4.6`) | w, l, ps, pd | as, ad | **sa, sb, sd, sc**, nrd, nrs, nf, m | [R] bsim4v6/b4v6par.c:37-114; ngspice 47 run with `scale=1u`, w=2, l=0.5, nf=2, `ku0=-4.5e-8 kvth0=1.1e-8 saref=sbref=1.81e-6`, Vds = 1.8 V, Vgs = 1.2 V: 152.419 uA with `sa=0.3 sb=0.4 sd=0.2`, 140.717 uA with `sa=0.3e-6 sb=0.4e-6 sd=0.2e-6`, which is also what all sizes in metres without `scale` give |
| M (BSIM3v32) | w, l, ps, pd | as, ad | nrd, nrs, m. **Has no sa/sb/sd**: passing `sa=` is `unknown parameter (sa)` | [R] bsim3v32/b3v32par.c; [X] |
| R | w, l | | r value, tc | [R] res/resparam.c:26-63 |
| C | w, l | | c value | [R] cap/capparam.c:27-54 |
| D | level 3: area/pj **derived from w,l**, metal/poly dimensions | | **area= and pj= given directly** | [R] dio/diosetup.c:330-337; [X] `area=5 pj=11` stayed 5 and 11 |
| Q | nothing | | area | [R] no `scale` in bjt/bjtparam.c |

`sa sb sd` must be scaled: they are lengths in the stress model. FET defaults are 0, but HV wrappers pass `sb` = 1.585 / 1.19 (um), and stress is evaluated once `sa>0 && sb>0 && (nf==1 || (nf>1 && sd>0))` [R bsim4v5/b4v5temp.c:1335]. Do not copy this from `bsim4/b4par.c` (BSIM4.8), which does **not** scale sa/sb/sd. Neither does the code of version 4.6: **Sumac scales them for 4.6 cards too and so differs from ngspice 47 there**, 140.717 uA instead of 152.419 uA in the run of the table. No card of the kit is touched: `pfet_20v0`, its only 4.6 device, passes no `sa sb sd` to its transistor. The BSIM3 cards' subckts accordingly do not pass `sa sb sd nf`. PDK diodes pass `area`/`pj` computed from unscaled um values (`area='ad/2'`), and the diode model parameters are written to match: e.g. `cj = '0.0013459*1e-12*...'`, `cjsw = '3.6001e-011*1e-6*...'` [R cells/diode_pw2nd_05v5/*.model.spice].

## 6. `m` and `mult`

### 6.1 `mult`
An ordinary subckt parameter. In FET subckts it appears **only** in mismatch terms (`1/sqrt(l*w*mult)`). `mult=4` does not change the current [X]. It does not parallel a resistor either (`res_high_po_0p35` with `mult=4` gave identical current) [X]. Some HV resistors multiply `R` by `mult`. Schematic tools emit both `mult=N` and `m=N` [B].

### 6.2 `m` on X lines [R NG/frontend/inpcom.c:4216-4395]
ngspice does not treat `m` structurally. It rewrites text:
1. A subckt that receives `m` gets `params: m=1` added and ` m={m}` appended to every body line **except** those whose first letter is one of `* v e h a k n o p s t u w y`, `.model` cards, and B sources with `v=`. So R, C, D, M, Q and nested `X` lines all get it. In hs mode an existing ` m=` is multiplied; otherwise the appended one wins.
2. Which subckts "receive m" is found in a single forward pass over X lines, so it depends on **textual order**: an `X ... m=` line that comes before the subckt definitions propagates all the way down; one that comes after them may not.

Results [X]:
| Case | Result |
|---|---|
| definitions first (either order), then top `x1 ... mid m=4`; `mid` calls `leaf`, `leaf` has parameters | **m silently lost**, both modes (1 mA, not 4) |
| same, `leaf` has no parameters | hard error `Mismatch: 0 formal but 1 actual params`, either definition order |
| the `x1 ... mid m=4` line written before both definitions | correct 4x |
| device `m=2` inside, `m=4` on X | default: 4x. hsa: 8x |
| PDK: `x1 ... nfet_01v8 m=4` | 2.00418 mA = 4 x 501.046 uA, correct |
| PDK: user subckt wrapping `nfet_01v8_lvt`, instantiated `m=4` | 571.433 uA = one device. **m lost**, default and hsa, repo and ODK/ng and ODK/comb |
| same with `nfet_01v8` wrapper, alone in deck | **lost** |
| same, but another top-level line passes `m=` straight to `nfet_01v8` | wrapper `m` now works |

This is a bug, not a dialect feature. Sumac should multiply `m` through the hierarchy and report a compatibility note.

## 7. Non-FET devices

### 7.1 Element forms [S]
Union element counts (repo): r 360, c 250, x 114, m 79, d 8, i 1 (broken include), q 1, s 1 (broken resistor). ODK/ng tt: r 372, c 253, x 117, m 57, d 41, q 6. ODK/comb tt: r 470, c 323, x 151, m 60, d 25, q 6. **No L, K, E, F, G, H, V, I, B elements** in any of them.

| Form | Count (repo union) | Example |
|---|---|---|
| `C n1 n2 c='expr'` | 238 | |
| `C n1 n2 'expr'` | 9 | |
| `C n1 n2 'expr' tc1 = 0 tc2 = 0.0` | 2 | cap_mim |
| `C n1 n2 q='...v(..)...'` (charge) | 1 | `cg c0 p2 q=...` in cap_var_lvt |
| `R n1 n2 r=...` | 322 | |
| `R n1 n2 'expr'` | 19 | |
| `R n1 n2 r=.. tc1=.. tc2=..` | 8 | |
| `R n1 n2 'r1' tc1={..} tc2={..}` | 5 | `rldd_nvhv d d1 R='(1/w)*rdiff*mult' ...` |
| `R n1 n2 model w={w} l={l}` | 4 | |
| `R n1 n2 model r={..} tc1=.. tc2=..` | 2 | `rend1 r0 t1 reshead r = {rhead} ...` |
| `R n1 n2 short` | ODK/comb | model name `short` |
| `D n1 n2 model area='..' pj='..'` | 8 | `area = 'w*l*0.5' pj = 'w+l'` |
| `Q c b e s model` | 1 | 4 nodes; ODK/ng repeats node names |
| `X nodes... subname k=v ...` | 114 | |

ODK extras: `m = {m}` on R and `m=m` on D (20 V devices), `delvto={expr}` on M (ODK/comb), diodes wrapped in subckts.

Node count for R/C/D/Q with optional model must be decided by looking up the model name, as SPICE always has.

### 7.2 Model types and parameters (repo union) [S]
| Type / level | Cards | Parameters used | Expressions in |
|---|---|---|---|
| `nmos`/`pmos` level=54 (BSIM4 4.5) | 1,865 + 2,240 | 363 / 384 distinct names | toxe vth0 voff nfactor (all), lint wint k2 vsat ua ub rdsw u0 a0 keta ags b0 b1, stress (wlod kvth0 lkvth0 wkvth0 ku0 lku0 wku0 kvsat) |
| level=49 (BSIM3 3.2) | 4 nmos, 2 pmos | 146 | |
| `d` level=3 | 12 | area cj cjsw cta ctp eg gap1 gap2 ibv ik ikr js jsw level lm lp mj mjsw n pb php rs tcv tlevc tm1 tm2 tpb tphp tref trs ttt1 ttt2 vb wm wp xm xoi xom xp xti xw | cj cjsw ik ikr |
| `c` | 43 | capsw cox tc1 tc2 tnom w | cox capsw w |
| `r` | 26 | dw isnoisy p2 p3 q2 q3 res rsh sw_et tc1 tc1r tc2 tc2r tnom tref | several, incl. ternaries |
| `pnp` level=1 | 1 | af bf br cjc cje cjs eg fc ikf ikr irb is isc ise iss kf level mjc mje mjs nc ne nf nkf nr ns ptf rb rbm rc re tf tikf1 tnf1 tnf2 tr tref vaf var vjc vje vjs vtf xcjc xtb xtf xti | is bf nf |

ODK/ng adds `npn` (3). The `pfet_g5v0d16v0` cards (`__model_base.0/.1`, in the repo and ODK/ng) are written `level = 5.400000e+1`, `version = 4.500000e+0`, `binunit = 2.000000e+0`: ordinary **BSIM4 level 54**, not level 5 (there is no level-5 card). Parse `level` as a full number, never as a leading integer, and match `version` numerically or by the `4.5` prefix [R inpdomod.c case 14/54; S].

BSIM mode flags in the repo union (value: card count, others are the majority value): version 4.5 (4,105), 3.2 (6); binunit=2; capmod=2 (BSIM3 cards 3); mobmod=0 on **every BSIM4 card** (the 6 `mobmod=1` are the BSIM3 cards, in `special_pfet_pass`, `special_nfet_pass`, `special_nfet_pass_flash`, `special_nfet_latch`); rdsmod=0 (69 BSIM4 cards are 1); rgatemod=0 (62 are 3); igcmod=igbmod=geomod=acnqsmod=trnqsmod=tempmod=0; diomod=rbodymod=permod=fnoimod=tnoimod=1; **tnom=30** (MOS; `reshead` uses tnom=25). So Sumac's first BSIM4 needs: rgatemod 3, rdsmod 1. Its BSIM3 needs mobmod 1.

`binunit=2` (any value other than 1) means `Inv_L = 1/Leff`, `Inv_W = 1/Weff`, `Inv_LW = 1/(Leff*Weff)` in metres; `binunit=1`, the default, uses `1e-6/Leff`, `1e-6/Weff`, `1e-12/(Leff*Weff)` [R bsim4v5/b4v5temp.c:450-460, b4v5set.c:82].

`isnoisy`, `sw_et` are not obviously ngspice parameters; ngspice loaded the cards [X]. Accept unknown model parameters with a warning.

`dw` on an R model is an alias for `narrow` [R res/res.c:47-48]: `R = rsh*(L-2*short)/(W-2*narrow)` [R res/restemp.c ~68]. All of L, W, short, narrow are in metres. Verified: `res_generic_nd w=1 l=10` has `dw = -nfom_dw/2 = -0.0085u` (`nfom_dw = 0.017u`), so R = 120*10u/(1u-2*(-0.0085u)) = 1179.94 ohm, i.e. current 851.126 uA at the test bias [X].

### 7.3 Voltage, temperature dependence
- `v()` in values: `res_xhigh_po` body resistor `r = {... v(t1,t2) ... v(r0,sub) ...}`; `res_high_po_0p35` `r = {... abs(v(r0,r1)) ...}`; `cap_var_lvt` charge `q='... v() ...'`. These must become behavioural devices with analytic derivatives.
- `temper`: 23 lines in the repo (RF cells, varactor `rg_tcmult`, `res_high_po_0p35`), 31 in ODK/ng. It must be bound at analysis temperature, so it cannot be constant folded across a temperature sweep.
- `tc1 tc2` on instances and `tc1r tc2r` on models: yes. `dtemp`, `time`, `hertz`: not found.

ngspice turns these into other devices [R inpcom.c ~6825-7040]:
- `R ... {expr with v()}` becomes `B: i = v(n1,n2)/(expr)` (with tc and m handling, `reciproctc=1`); it is **noiseless** unless `noisy=1` or `enable_noisy_r`.
- `C ... C={expr}` becomes a 6-element macro (VCCS, 1e-9 ohm, 1 uF, ammeter, 1e15 ohm, B source). `C ... q={expr}` becomes VCCS + 1 H inductor + B source.

Sumac should stamp `q(v)` and `i(v)` natively. Macro expansion adds nodes and artificial stiffness, so waveforms may differ from ngspice within tolerance [B].

Current spot values for regression (repo tt with broken include commented, ngspice default) [X]: `nfet_01v8 w=1 l=0.15` Vgs=Vds=1.8: 501.046 uA. `nfet_01v8_lvt`: 571.433 uA. `cap_mim_m3_1 w=10 l=10`: 206.58 fF. `res_xhigh_po_0p35`: 3.42981 uA; `res_high_po_0p35` at 0.1 V: 15.8379 uA (their geometry/bias were defaults of my test deck; re-derive before using as golden values). ODK/comb gives 475.551 uA and 543.073 uA for the two FETs: **the two model sets are about 5% apart**.

## 8. What the user or wrapper must define

### 8.1 PDK repo
Nothing. It loads as is apart from the two broken lines (2.7). Statistical behaviour:
- Mismatch: `*_slope_spectre` default 0.0 per device; `mismatch.corner.spice` gives the `*_slope` values. There is no random function in the repo library, so enabling requires the user to override each `_spectre` global, e.g. with `agauss(0,1,1)` [B].
- There is no `mc` section and no `mc_mm_switch` / `mc_pr_switch`.

Netlists written for open_pdks that set `mc_mm_switch=1` will silently have no effect on the repo library [B].

### 8.2 open_pdks
The section sets the switches itself:

| Section | ODK/ng | ODK/comb |
|---|---|---|
| `tt` etc. | `mc_mm_switch=0 mc_pr_switch=0` | `MC_MM_SWITCH=0 MC_PR_SWITCH=0 corner_factor=1 process_mc_factor=1 mismatch_factor=1` |
| `tt_mm` etc. | `mc_mm_switch=1` | `MC_MM_SWITCH=1`, rest as above |
| `mc` | `mc_mm_switch=0 mc_pr_switch=1` + `parameters/critical.spice`, `parameters/montecarlo.spice` | `MC_PR_SWITCH=1` + continuous parameter and model files |

ODK/ng has 51 sections: `tt sf ff ss fs ll hh hl lh`, `{sf,ff,ss,fs}_{ll,hh,hl,lh}`, `_mm` variants of all, and `mc`. ODK/comb has a similar set.

- `mismatch_factor` scales mismatch, `process_mc_factor` process MC, `corner_factor` corners (combined only).
- Mismatch draws are written **inside `.model` expressions** (`vth0 = {0.519+MC_MM_SWITCH*AGAUSS(0,1.0,1)*(slope/sqrt(l*w*mult))}`), 23,116 occurrences of `AGAUSS(0,1.0,1)` in ODK. Each textual occurrence in each card copy draws independently [B, consistent with 3.2 and per-instance card copies].
- Process MC: `.param x = 0.0 + MC_PR_SWITCH*AGAUSS(0,sigma,1)` in `parameters/critical.spice` (67 matching lines). Under the function rule in 3.2 such a param is re-drawn per use in ngspice [B for this library; X for the toy]. That would decorrelate "process" variation. Sumac should draw global params **once per run**.
- ODK `spinit` also sets `skywaterpdk`, `ng_nomodcheck`, `num_threads=8`, `option noinit`, `option klu`. None affect syntax except `ngbehavior=hsa`.
- `ng_nomodcheck` changes results of one device at sizes inside its bins and on their edges, `nfet_20v0_reverse_iso`, whose card has negative `prwg` and `rdswmin` [X]. Sumac follows `paramchk` of the card, whose default repairs them, and warns. A size up to 1 nm beyond an edge (4.3) can get the card of the bin next to it; 15 cards of `pfet_01v8_hvt` and 7 of `pfet_01v8` then have `a2` up to 1.006, which the check sets to 1. See `tests/kit/kit.md`.
- `option klu` makes ngspice 47 stop at `pfet_g5v0d16v0` without `ad`: a diode inside then has no area, so the node behind its series resistance is isolated ("singular matrix") [X]. Sumac leaves out a diode without area and perimeter. With `pd` and no `ad` the diodes of the 16 V transistors have a perimeter behind that open circuit: ngspice with its default solver finds no current in them, and Sumac leaves them out with a warning. `pfet_g5v0d16v0` (w = 27.545, l = 0.66, `pd=10.58`) with its drain 0.75 V above the body: 228.667 uA into the body in both; with the perimeter connected it would be 1.5197 mA.

## 9. Cost and model materialisation in ngspice

`modtranslate` renames every `.model` in each expanded subckt copy to `instpath:name` [R NG/frontend/subckt.c:1741; devmodtranslate :1814]. Brace expressions on those cards are evaluated per copy.

| Mode | Cards materialised per FET instance |
|---|---|
| default | **all bins**: 180 for `nfet_01v8`, 88 for `nfet_01v8_lvt` [X: `listing e` shows `x1:sky130_fd_pr__nfet_01v8__model.N`]. `rem_unused_mos_models` is compiled only under `REM_UNUSED` [R inp.c ~2680] |
| hs/spe, literal w and l on the X line | the matching bin only (1) [R subckt.c:623-706; X] |
| hs/spe, expression on the X line | **all bins** (180 for `nfet_01v8` with `w={0.65}`) [X] |

Each card is 360+ parameters. Listing of about 9 FET instances was 4.9 MB [X].

100 identical `nfet_01v8` instances (machine heavily loaded; treat as rough) [X]: default 5.50 s user CPU, 186 MB max RSS; hsa 5.07 s user, 123 MB. One-instance load was about 4.6 s wall and 120 MB, so library parsing dominates at this size. Scaling to 10k instances was not measured.

**What Sumac needs**: parse once; keep cards as templates; select the bin before evaluating anything; share one evaluated card among all instances with the same inputs. In nominal simulation that is at most one evaluated card per (group, bin) (4.2). With mismatch, share the base card and keep per-instance deltas for at most `toxe vth0 voff nfactor tox` (ODK/ng), plus `rsh` for ODK/comb.

## 10. open_pdks variants: syntax differences from the repo

| Feature | repo `models/` | ODK/ng | ODK/comb |
|---|---|---|---|
| Entry file | `models/sky130.lib.spice` | `libs.tech/ngspice/sky130.lib.spice` | `libs.tech/combined/sky130.lib.spice` |
| Device files | `cells/*/` | `../../../libs.ref/sky130_fd_pr/spice/` | `continuous/*.spice` plus some legacy files |
| `.include` quoting | quoted | quoted | **unquoted** |
| Sections | 9 | 51 | many, incl `_mm`, `mc` |
| `agauss`/`gauss` | none | yes (in `.model`) | yes (subckt params and `.model`) |
| Mismatch mechanism | `_spectre` multipliers | `MC_MM_SWITCH*AGAUSS` | same, plus `delvto={swx_vth*f(w,l)}` on M |
| MOS model names | `<device>__model.N` | same style | shorter, e.g. `nshort_model.N`; 40-56 cards per main group |
| Bins | discrete, narrow | discrete | "continuous": fewer, wide bins (e.g. L 8 um-20.2 um) |
| Model instance dependence | none when nominal | none when nominal | `rsh` depends on w, nf even when nominal |
| Devices | as 7.1 | + npn, `m` on R/D | + `short` resistors, diode subckts, `.options parser scale` |

The combined README says it replaces the repo `models/` and orphans the `.pm3` files.

Xyce-format files were not examined.

## 11. Parser traps

1. `$` starts a comment only after whitespace or comma. `$` inside a name is legal SPICE.
2. Comments and blank lines may sit between a statement and its `+` continuation.
3. `+` with nothing after it.
4. The first char `*` comments; a leading space before `*` or `.` must still be handled.
5. `M` suffix is milli; `MEG` is mega; unit tails ignored; 3-digit exponents.
6. `key = value` with spaces; values may be `{..}`, `'..'`, `{".."}`, number, or bare identifier.
7. Unquoted and quoted include paths; resolve relative to the including file; keep case.
8. `.param` inside a subckt is a formal parameter, overridable by the caller.
9. Argument expressions on X lines evaluate in the child scope in ngspice.
10. Unknown instance parameters must be tolerated (PDK passes `m` to subckts without it).
11. `.model` may follow its use; binned lookup needs exact name first, then `name.<digits>`.
12. Shared bin edges: two candidates match. Choose deterministically.
13. `W=100u` sits exactly on the global `wmax`: a half-open test rejects a legal device.
14. Geometry compare needs a tolerance: `1.0*1e-6` is not bit-equal to `1.0e-06`.
15. `.option scale` must be known before bin selection, wherever it appears in the file tree.
16. Model `lmin..wmax` are in metres and are not scaled.
17. `area`/`pj` on diodes are not scaled; `ad as pd ps` on MOS are.
18. `v()` inside R/C values changes the element into a behavioural one; decide after parameter substitution.
19. `temper` cannot be folded at parse time.
20. `log` is natural log. `pwr` differs between the two ngspice evaluators.
21. `a*-b`: implement correctly; do not copy ngspice.
22. `agauss` draw identity: define it (per global param: once per run; per model-card expression: once per instance per textual occurrence).
23. Missing-dot include and missing-`r` resistor in the repo (2.7). A lenient mode must report them with file and line, never silently build a source or switch.
24. Cards referring to undefined params may exist in unused subckts (4.2 note): evaluate lazily.
25. `level = 5.400000e+1` is level 54, not 5 (7.2). Separately, a `.model` of a level you do not implement may sit in an unused subckt: error only on instantiation.
26. ngspice hsa prunes bins from the literal `w l nf` on the X line, in single precision (4.3). Decide which of this to reproduce; comparing with ngspice on shared edges or minimum widths will otherwise show differences.
27. Model names are per-subckt; RF subckts reuse base names (4.1).

## 12. Feature ranking

### Must have (to load SKY130, repo and open_pdks)
| Feature | Why |
|---|---|
| `.lib` sections, `.include`, `.param`, `.model`, `.subckt/.ends`, `.option scale` | structure |
| Continuation, comments, case folding, suffixes, `{}`/`''` expressions | every file |
| Functions: sqrt abs min max pow pwr exp log cosh tanh floor agauss gauss; ternary, comparisons | section 2.6 |
| Subckt parameters with defaults, derived params, scoping of section 3 | every device |
| Binned model selection with `scale`, `nf`, `wnflag`, tolerance | every FET |
| BSIM4 4.5 (incl. rdsmod 1, rgatemod 3, stress, noise), BSIM3 3.2 (incl. mobmod 1) | devices |
| Diode level 3, Gummel-Poon BJT (NPN and PNP, 4 terminal), R and C models with geometry and tc | devices |
| Behavioural R(v), C q(v), `temper` | HV, precision resistors, varactor |
| Hierarchical `m`, `mult` as plain param | sizing |
| Compatibility switch for bin width: W/nf (hsa, default for SKY130) vs total W | results differ by percent |
| Card sharing and lazy evaluation | load time and memory |

### Later
| Feature | Why it can wait |
|---|---|
| Monte Carlo (`mc`, `_mm` sections) | nominal works without; but design the draw model now |
| `.func .if .global`, `params:` keyword, `;` and `//` comments, `\\` continuation | unused by SKY130; cheap, needed for user netlists |
| `dev/gauss` annotations | ngspice ignores them |
| ODK/comb (`libs.tech/combined`) | after ODK/ng and repo; needs `delvto` expressions, `short` resistors |
| Spectre `statistics` blocks, Xyce dialect | not SPICE input |

(`;` and `//` are cheap enough to do on day one.)

## 13. Not determined
- Behaviour of ngspice **47** at runtime (ran 46).
- Whether hsa loads the repo (non open_pdks) library identically in all corners; only selected tt decks were run.
- Whether any `_mm` or `mc` section runs correctly; none was simulated.
- Whether ngspice 47 built on another architecture rounds the single-precision bin comparison (4.3) the same way (observed on arm64 only).
- Measured once and not again: ODK/ng and ODK/comb counts and instance-dependence (4.2), the 9-section global-name checks (3.1), `agauss` re-draw behaviour (3.2, 8.2), `mult` and PDK-wrapper `m` currents (6), the 4.4 real-PDK currents, the 7.3 spot values, timing and memory (9), element counts (7.1).
- BSIM4 parameter handling differences between ngspice and Spectre/HSPICE (device-model spec territory).
- Whether Spectre/HSPICE bin on W/nf for this PDK ([B]: yes, that is what hsa imitates).
- Scaling of load time and memory at large instance counts.
