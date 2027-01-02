# The working devices of IHP's SG13G2 kit in Sumac and in ngspice 47

Written by `kit.py --kit ihp`; `ihp.py` has the details of the circuits. Change `ihp.head.md` or
the programs, not `ihp.md`.

Every working device of IHP's open 130 nm BiCMOS kit SG13G2 is compared here against ngspice 47
in its deterministic corners at `-40`, `27` and `125 C`, but `mos_sf` and `mos_fs` at `27 C` only:

* **`cornerMOSlv.lib` and `cornerMOShv.lib`**: the 1.2 V and 3.3 V PSP 103 MOSFETs
  (`sg13_lv_nmos`, `sg13_lv_pmos`, `sg13_hv_nmos`, `sg13_hv_pmos`) and the two MOS ESD clamps
  (`nmoscl_2`, `nmoscl_4`) with `rfmode=0` (`psp103va`), across `mos_tt`, `mos_ff`, `mos_ss`,
  `mos_sf` and `mos_fs`.
* **`cornerMOSCAP.lib`**: the two PSP 103 MOS capacitors (`sg13_moscap_n`, `sg13_moscap_p`) in
  `moscap_tt`.
* **`cornerHBT.lib`**: the three SiGe VBIC level-9 NPNs (`npn13G2`, `npn13G2l`, `npn13G2v`, both
  4-terminal and `_5t` 5-terminal, with `selft=0`, `selft=1` and self-heating verification) and the
  Gummel-Poon PNP `pnpMPA`.
* **`cornerDIO.lib`**: all ten diode and well-isolation devices (`dantenna`, `dpantenna`,
  `ddnwpsub`, `dpwdnw`, `isolbox` — including separate sidewall series resistance `rsw` and both
  `xd=0` and `xd=1u` branches — `schottky_nbl1`, and the four ESD clamps `diodevdd_2kv`,
  `diodevdd_4kv`, `diodevss_2kv`, `diodevss_4kv`).
* **`cornerCAP.lib`**: `cap_cmim` and `cap_rfcmim`.
* **`cornerRES.lib`**: `ptap1` and `ntap1`.

For the MOSFETs, the MOS clamps and the MOS capacitors, 72 of the 306 checks, ngspice needs
`psp103.osdi`. Somebody has to compile it from the kit's own Verilog-A
(`libs.tech/verilog-a/psp103`); this table was made with OpenVAF-Reloaded 24.0.3. "The model that
ngspice needs for SG13G2" in `docs/manual.md` has the command and the places where `ihp.py` looks.
Without the file these rows are counted as "not compared", and Sumac still has to run the devices.

Not compared: the sections for mismatch and statistics (`..._mismatch`, `..._stat`, and `mm_ok=1`).
And this comparison does not hold the reverse leakage of the source and drain junctions. A card of
`sg13_lv_nmos` with twice the `ctatbot` or twice the `cbbtbot` passes as well, because what it adds
is less than what small currents may differ by.

A `0` in the columns for DC means that all currents are within that allowance: `3e-14 A`, and
`2e-13 A` for the devices with PSP 103. At `-40 C` the two programs gave `6.89e-12` and `6.87e-12 A`
in a MOS capacitor, and that counts as 0. Both run at `reltol=1e-9` and `abstol=1e-15`, with PSP 103
at `1e-7` and `1e-13`.

The kit's non-quasi-static RF MOSFET option (`rfmode=1`, `pspnqs103va`), polysilicon resistors
(`rsil`, `rppd`, `rhigh`, `r3_cmc`), varicap (`sg13_hv_svaricap`, `mosvar`) and MOM capacitors
(`cap_cmomf`, `cap_cmomi`) need models that Sumac does not have yet, and stop with an error naming
the unsupported model and subcircuit.

On x86-64 Linux ngspice finds no solution in a DC sweep of two of the transistors that heat themselves (`npn13G2l` typ
and `npn13G2` bcs, both warm at 27 C). There they count as "without a reference"; the table below is of a Mac, where
ngspice finds all.

One limit of this page was widened after checks had failed. In *charge* a terminal through which next to nothing flows is
measured against a share of the largest charge of the device, `1e-9` for the other kits and `1e-8` for this one. With
`1e-9` six checks were bad on x86-64 Linux: the pad of a 4 kV clamp moves `2e-13 C` and its substrate diode `6e-23 C`, less
than a thousandth of an electron, and ngspice itself gives `6.4791e-23` on a Mac and `6.4807e-23` there.

Where ngspice 47 differs on `pnpMPA` and `schottky_nbl1`, its Gummel-Poon implementation multiplies
the base-collector saturation current by `area` twice when a card gives `is` without `ibe` and
`ibc` (making the substrate current of `schottky_nbl1` with `w=1u l=2u Nx=2 Ny=2`, where the inner
PNP has `area=8`, eight times too large); `ihp.py` gives ngspice a copy of the subcircuit with
`areab=1 areac=1` on the inner PNP transistor (keeping `isc` and `cjc`'s area factor on
`pnpMPA_mod`), while Sumac runs the published subcircuit unchanged. For a diode with `rsw`,
ngspice 47 gives the sidewall no reverse breakdown (`dpwdnw` at `11 V` reverse carries `4.24 mA` in
Sumac and `0.95 mA` in ngspice 47) and is off by `4` to `70 %` of the peak current in `.tran`;
reverse breakdown is therefore not compared for the three devices with `rsw` (`dpwdnw`, `ddnwpsub`
and `isolbox`), whereas the seven diodes without `rsw` (`dantenna`, `dpantenna`, `schottky_nbl1` and
the four `diodevdd_*` / `diodevss_*` clamps) are swept into reverse breakdown and agree within
`1.2e-6`. On the four diode ESD clamps (`diodevdd_*`, `diodevss_*`), recombination
current `isr` dominates at `-40 C`, where ngspice's AC derivative of `isr` differs from the slope
of its own DC curve by up to `8e-3` (the column *slopes* holds Sumac's AC against ngspice's DC
differences within `4e-5`). At `Vds = 0`, PSP 103's charge-sheet thermal noise factor
`qim / (qim + alpha * phit1)` is up to `3.1 %` above the implicit surface-potential conductance
slope, and `sg13g2_lv_pmos_psp` sets `fnto = 1.85` (`1.85 * 4 k T` even at rest, so `sg13_lv_pmos`
is judged by the *noise* comparison against `psp103.osdi` rather than the `4 k T Re(Y)` equilibrium
bound).
