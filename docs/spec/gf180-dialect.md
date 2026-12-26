# GF180MCU netlist dialect: what the kit asks of a reader

Status: 25 December 2026. Sumac reads the kit as it is published. How to use it is in "GF180MCU" in
[manual.md](../manual.md#gf180mcu); how the devices compare with ngspice 47 and with the foundry's own HSPICE runs is
in `tests/kit/gf180.md` and `tests/foundry/foundry.md`. This page is for whoever changes the reader or the models: it
says what in these files is not as in SKY130, whose page is [sky130-dialect.md](sky130-dialect.md).

The files are those of `models/ngspice` in the foundry's repository `globalfoundries-pdk-libs-gf180mcu_fd_pr` at
84d7b62dc6fb5809ba8db99e76f70d49a7488981. All counts were made by a script over them, and everything said about ngspice
was seen by running ngspice 47 in its `hsa` mode.

## 1. The files

| File | Lines, cards | What is in it |
|---|---|---|
| `design.spice` | 73, 6 | six switches as global `.param` cards: `sw_stat_global=0`, `sw_stat_mismatch=0`, `mc_skew=3`, `res_mc_skew=3`, `cap_mc_skew=3`, `fnoicor=0`. The other files need them |
| `sm141064.spice` | 47,732, 1,789 | everything but the two below: 50 sections, 82 `.subckt` and 272 `.model` cards |
| `sm141064_mim.spice` | 327, 178 | the 12 MIM capacitors that are named by their metals; the `mimcap_*` sections of the file above fetch it |
| `smbb000149.spice` | 794, 307 | the pair of 10 V transistors, with sections of its own |

The longest line has 4,276 characters after its continuation lines are joined. There is one kind of quote for
expressions, `'...'`, no braces, no `.func`, no `.if`, no `.option` and no `.global`. The functions are `agauss`, `sqrt`,
`abs`, `max` and `tanh`; there are 30 conditional expressions `a ? b : c` and one power, written `**`. There is no
`.option scale`, so that sizes carry their unit: `w=1u`, where SKY130 has `w=1`.

**A file calls itself.** Of the 117 `.lib` lines of `sm141064.spice`, 67 are calls, and 63 of them name the file they
stand in: `.lib 'sm141064.spice' nfet_03v3_t` within the section `typical`. The other four fetch the MIM capacitors. Names
are relative to the file.

**A subcircuit that ends under another name.** `.subckt cap_mim_1f5ff` ends with `.ends cap_mim_1f5`, and so do its two
neighbours. Sumac ends the subcircuit, as ngspice does, and gives one warning for each of the three.

**One name, two cards.** `diode_pd2nw_03v3` is a global card in the `diode_*` sections and another one inside the
resistors `pplus_u` and `pplus_s`, for their own junction. Inside, the inner one counts.

## 2. What a netlist writes

| Element | Line | Sizes |
|---|---|---|
| transistor | `x1 d g s b nfet_03v3 w=2u l=0.28u` | `w l nf m ad as pd ps nrd nrs sa sb sd`, and `par` and `dtemp`, which count only for mismatch and not at all |
| resistor in silicon or polysilicon | `x1 a b bulk ppolyf_u r_width=1u r_length=10u` | `r_width r_length m dtemp par s` |
| metal resistor | `x1 a b rm1 r_width=1u r_length=10u` | the same |
| fuse | `x1 a b efuse pblow=1` | 200 ohms, and 900 with `pblow=1` |
| MIM and MOS capacitor | `x1 a b cap_mim_2f0_m4m5_noshield c_width=10u c_length=10u` | `c_width c_length m dtemp par`; the gate of a MOS capacitor is the first node |
| bipolar | `x1 c b e s npn_10p00x10p00`, `x1 c b e pnp_10p00x10p00` | in the name; the pnp has no fourth node, its collector is the substrate |
| diode | `d1 a k diode_nd2ps_03v3 area=100p pj=40u` | `area pj m`: a plain model card, no subcircuit |

**Defaults that are names.** `.subckt ppolyf_u 1 2 3 r_length=l r_width=w` takes `l` and `w` from the place of the call.
A call that gives `w=1u l=10u` does not define them there. Sumac says that the subcircuit has no such parameters, as
ngspice does, and then that `w` is unknown.

**Defaults that are zero.** `ad as pd ps` of all transistors but the 10 V pair are 0 unless the line says otherwise. BSIM4
takes a value that is given at its word, so such a transistor has no junctions to speak of (section 4).

**`m=`** multiplies every element of a subcircuit, whatever the kit does with it. The kit itself hands the word to the
transistor inside `nfet_10v0_asym`, `pfet_10v0_asym` and the four `_dss` transistors, whose resistors stay single:
that is a trap of the kit, in both programs. ngspice stops at `m=` on a MOS capacitor (`unknown parameter (e9)`); in
Sumac it is that many capacitors.

## 3. Sections

A circuit takes `design.spice` and then one section for each class of devices.

| Class | Sections | Devices |
|---|---|---|
| transistors to 6 V | `typical ff ss fs sf statistical` | `nfet_03v3 pfet_03v3 nfet_05v0 pfet_05v0 nfet_06v0 pfet_06v0`, each but those for 5 V also with `_dss`, and `nfet_06v0_nvt` |
| 10 V transistors | the same six in `smbb000149.spice` | `nfet_10v0_asym pfet_10v0_asym` |
| resistors | `res_typical res_ff res_ss res_statistical` | `nplus_u pplus_u nplus_s pplus_s nwell npolyf_u ppolyf_u npolyf_s ppolyf_s ppolyf_u_1k ppolyf_u_2k ppolyf_u_1k_6p0 ppolyf_u_2k_6p0 ppolyf_u_3k rm1 rm2 rm3 rm4 tm6k tm9k tm11k tm30k efuse` |
| bipolars | `bjt_typical bjt_ff bjt_ss bjt_statistical` | four pnp and six npn |
| diodes | `diode_typical diode_ff diode_ss` | nine, `sc_diode` among them |
| MOS capacitors | `moscap_typical moscap_ff moscap_ss` | `cap_nmos_03v3 cap_pmos_03v3 cap_nmos_06v0 cap_pmos_06v0`, each also with `_b` |
| MIM capacitors | `mimcap_typical mimcap_ff mimcap_ss mimcap_statistical` | twelve, such as `cap_mim_2f0_m4m5_noshield`. The older names `cap_mim_1f0ff cap_mim_1f5ff cap_mim_2f0ff` are in the section `cap_mim` and need one of the others with it |

`res_statistical` does not define `rsh_rm4`, so that `rm4` cannot be used with it. `statistical` of the 10 V file needs
that of the other file.

**Statistics.** The spread of the process is in the `*_statistical` sections and acts with `sw_stat_global=1`; the mismatch
of each transistor is in its subcircuit, draws from `agauss`, and acts with `sw_stat_mismatch=1`. Both are `.param` cards
of the circuit that come after `design.spice`. Every call of the subcircuit draws numbers of its own. With 3,000
diode-connected transistors at 20 uA the gate voltage of `nfet_03v3` 2/1 um spreads by 3.95 mV in Sumac and 3.94 mV in
ngspice, that of `pfet_06v0` 4/1 um by 4.53 and 4.56 mV; the sample alone leaves 1.3 % open. Only the transistors to 6 V
and the pnp have a mismatch. `ppolyf_u`, `npolyf_u`, `nplus_u` and `pplus_u` have the place for one, `mis_r`, which is 0. The
mismatch goes by the gate area times `par`, not times `m`.

## 4. What the models need that SKY130 does not

| In the cards | Where | What it means |
|---|---|---|
| `level=54 version=4.5` | 194 of the 200 cards of transistors: 3.3 V, `nfet_05v0`, `nfet_06v0` and their kin | and `version=4.6` in the other 6: `pfet_06v0`, `nfet_06v0_nvt` and the 10 V pair. The two versions differ in ngspice; where Sumac does not follow is in section 10.6 of [ngspice-numerics.md](ngspice-numerics.md) |
| `tnoimod=0` | all transistors | the noise goes by the charge of the channel. A closed switch makes 0.83 to 1.31 of `4kT` times its conductance |
| `rbodymod=0` | all transistors | no resistors in the body, where SKY130 has five |
| `jtss`, `jtssws`, `jtsswgs` and the like | junctions of the transistors, 96 cards of version 4.5 and the 10 V pair | trap-assisted currents, which decide the leakage at a high drain voltage |
| `geomod=1` | the two cards of `pfet_06v0` | the end of the drain is shared, which counts where nobody gives areas; the kit's subcircuits always do |
| `diomod` 2 and 0 | `nfet_10v0_asym` and `pfet_10v0_asym` | the junctions break down, the first with and the second without a limit of the current |
| `level=3` with `jtun`, `ntun`, `ik`, `ikr`, `bv` | diodes | tunnel current, two knees, breakdown |
| a built-in potential of 0.35 V | junction of the npn to the substrate | it passes through zero at 136 C. Sumac holds it at 0.01 V, ngspice has NaN from there on |
| `r='...abs(v(1,2))...'` with a flicker noise model beside it | polysilicon resistors | a source of current as a resistor. ngspice gives it noise only after `set enable_noisy_r`, and no flicker noise |

**A perimeter of 0.** A transistor of a version 4.5 card for which nobody gives `pd` and `ps` has a side wall of `0 - w`.
ngspice leaves it out in reverse bias and goes on with the negative length in forward bias and, in `.ac`, at exactly 0 V.
At `pfet_03v3` 2/0.28 um that takes away 0.30 of the 0.96 fF of the junction, and the capacitance jumps where the voltage
changes its sign. Sumac takes no side wall at all. This shows where a clock drives a node beyond a rail: a glitch at the
output of a flip-flop is 102 mV high here and 106 mV in ngspice, and with `pd` and `ps` equal to `w` on every transistor
102.31 mV in both. A layout has diffusions; write them (`ad=`, `as=`, `pd=`, `ps=`), and the programs agree.

## 5. The installed kits

ciel and open_pdks install the same files, as `gf180mcuD` and its kin, in `libs.tech/ngspice`, with the ending
`.ngspice` until 2025 and `.spice` since. Apart from comments, white space and the order of assignments one thing
differs: nine cards below the polysilicon resistors have `cox=8.85e-05` where the foundry has `cj=8.85e-05`, two names
of one parameter. Designs that were drawn for older kits use names that the published kit does not have: `nmos_3p3`,
`pmos_3p3`, `nmos_6p0`, `pmos_6p0`. They stop with an unknown subcircuit.

## 6. What designs ask for

54 testbenches of 32 public repositories were read (`tests/corpus/MANIFEST.md`). What stopped there, or needed a hand:

| In the netlist | What happens here |
|---|---|
| `.ic` on a node that does not exist, such as a port by its inner name | an error that names a similar node. ngspice warns and drops the card |
| a net that ends at gates: a latch that is an empty subcircuit, an input that is open because the ports are called in another order | a warning that names the net, and the run goes on with the voltage at which it has no charge. ngspice reports a singular matrix and takes what its artificial transient ends with |
| `portnum` and `z0` on a source | refused. ngspice puts `z0` in series in every analysis; a resistor does the same |
| the whole circuit in a `.subckt` that nothing calls, as xschem exports it | an error, because there is nothing to run |
| analyses in `.control` | run, as the [commands](../control.md) say |
