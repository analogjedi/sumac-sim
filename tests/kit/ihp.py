# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""All working devices of IHP's open 130 nm kit SG13G2, for kit.py.

Covered across their deterministic corners and -40, 27 and 125 C:
- cornerMOSlv.lib: sg13_lv_nmos, sg13_lv_pmos, nmoscl_2 and nmoscl_4 (quasi-static PSP 103, rfmode=0);
- cornerMOShv.lib: sg13_hv_nmos and sg13_hv_pmos (quasi-static PSP 103, rfmode=0);
- cornerMOSCAP.lib: sg13_moscap_n and sg13_moscap_p (quasi-static PSP 103);
- cornerHBT.lib: npn13G2, npn13G2l, npn13G2v (4-terminal and _5t 5-terminal VBIC level 9, cold, warm and self-heating),
  and pnpMPA (Gummel-Poon lateral/substrate PNP);
- cornerDIO.lib: dantenna, dpantenna, ddnwpsub, dpwdnw, isolbox (the last three with separate sidewall series
  resistance rsw), schottky_nbl1, and the four pad clamps diodevdd_2kv, diodevdd_4kv, diodevss_2kv, diodevss_4kv;
- cornerCAP.lib: cap_cmim and cap_rfcmim;
- cornerRES.lib: ptap1 and ntap1.

The kit's non-quasi-static RF MOSFET option (rfmode=1, pspnqs103va), polysilicon resistors (R3_CMC), MOS varicap
(MOSVAR) and MOM capacitors (cap_cmomf, cap_cmomi) require models that Sumac does not have yet, and are not part of
this description.

Where ngspice 47 differs on pnpMPA and schottky_nbl1, its Gummel-Poon card without ibe and ibc multiplies the
base-collector saturation current by the area twice; reference_lines compares against an identical subcircuit with
areab=1 areac=1 on the inner PNP transistor (and isc and cjc multiplied by dev_a on pnpMPA_mod so their area scaling is
unchanged).
"""
import os
import re
from pathlib import Path

from describe import Device, Kit, Setup, mosfet_setup
import ihp_hbt

CORNER_SECTIONS = {
    "moslv": {"typ": "mos_tt", "bcs": "mos_ff", "wcs": "mos_ss", "sf": "mos_sf", "fs": "mos_fs"},
    "moshv": {"typ": "mos_tt", "bcs": "mos_ff", "wcs": "mos_ss", "sf": "mos_sf", "fs": "mos_fs"},
    "moscap": {"typ": "moscap_tt"},
    "hbt": {"typ": "hbt_typ", "bcs": "hbt_bcs", "wcs": "hbt_wcs"},
    "dio": {"typ": "dio_tt", "bcs": "dio_ff", "wcs": "dio_ss"},
    "cap": {"typ": "cap_typ", "bcs": "cap_bcs", "wcs": "cap_wcs"},
    "res": {"typ": "res_typ", "bcs": "res_bcs", "wcs": "res_wcs"},
}

OSDI, OSDI_VARIABLE = "psp103.osdi", "SUMAC_PSP103_OSDI"

PSP_DEVICES = (
    "sg13_lv_nmos", "sg13_lv_pmos", "sg13_hv_nmos", "sg13_hv_pmos",
    "sg13_moscap_n", "sg13_moscap_p", "nmoscl_2", "nmoscl_4",
)


def subckt_without_ngspice_area_bug(path, subckt_name):
    """Copy `subckt_name` from `path` as `<subckt_name>_ref` with `areab=1 areac=1` on its inner PNP transistor,
    working around ngspice 47's Gummel-Poon `area * area_bc` bug on `is` when `ibe` and `ibc` are omitted while keeping
    `is(T)`'s `n=1` temperature law and `isc`/`cjc`'s `dev_a` scaling intact."""
    text = path.read_bytes().decode("latin-1")
    out, inside = [], False
    for line in text.splitlines():
        s = line.strip()
        low = s.lower()
        if not inside and low.startswith(f".subckt {subckt_name.lower()}"):
            inside = True
            out.append(re.sub(rf"(?i)\b{re.escape(subckt_name)}\b", f"{subckt_name}_ref", s, count=1))
        elif inside:
            if low.startswith(".ends"):
                out.append(f".ends {subckt_name}_ref")
                break
            if low.startswith("q"):
                s = f"{s} areab=1 areac=1"
            elif re.match(r"(?i)^\+\s*(isc|cjc)\s*=", s):
                # In pnpMPA_mod, isc and cjc divide by (dev_a) to cancel areac=dev_a; restore that factor for areac=1.
                s = s.replace("/(dev_a)", "")
            out.append(s)
    assert out, f"no .subckt {subckt_name} in {path}"
    return out


def hbt_setup(terminals):
    base = ihp_hbt.setup(terminals)
    # At -40 C in hbt_bcs, vbe=0.88 V sits on the steep quasi-saturation bend where finite-difference step 1e-4 V has
    # 7e-5 curvature (while AC agrees to 2e-8); 0.84 V stays in strong forward conduction across all three corners.
    biases = list(base.biases[:-1]) + [[1.2, 0.84, 0, 0, 10][:terminals]]
    return Setup("bipolar", base.rails, base.sweeps, biases, drive=base.drive)


def psp_mosfet_setup(sign, vd, vg):
    base = mosfet_setup(sign, vd, vg)
    s = lambda *v: [sign * x if x else 0.0 for x in v]
    # Also compare noise at negative vds (exchanged drain/source and reverse triode), where PSP 103's Verilog-A
    # multiplies Sfl and Sfledge by sigVds = -1 and ngspice 47 + OpenVAF takes |power|.
    noise = list(base.noise) + [
        (s(0, vg, vd, 0, 0), [0, 2], 1),
        (s(-0.3 * vd, 0.6 * vg, 0, -0.35 * vd, -0.35 * vd), [0], 1),
    ]
    return Setup(base.kind, base.rails, base.sweeps, base.biases, noise=noise, drive=base.drive, rest=base.rest)


SETUPS = {
    "lvnmos": psp_mosfet_setup(1, 1.2, 1.2),
    "lvpmos": psp_mosfet_setup(-1, 1.2, 1.2),
    "hvnmos": psp_mosfet_setup(1, 3.3, 3.3),
    "hvpmos": psp_mosfet_setup(-1, 3.3, 3.3),
    # Two-terminal grounded-gate NMOS ESD clamps (VDD, VSS): forward drain-bulk conduction below 0 V and off-state clamp above 0 V.
    "moscl": Setup(
        "MOSFET", [1.2, 0],
        [(0, -0.75, 1.5, 0.15)],
        [[1.2, 0], [0.4, 0], [-0.3, 0], [-0.65, 0]],
        noise=[([1.2, 0], [0], 0), ([-0.55, 0], [0], 0)],
        drive=[(0.35, 0.85, -90), None],
        rest=[[0, 0]],
    ),
    # Two-terminal PSP 103 MOS capacitors (G, SUB or NW): swept from accumulation through depletion into inversion.
    "moscap": Setup(
        "capacitor", [1.2, 0],
        [(0, -1.2, 1.2, 0.2)],
        [[-1.2, 0], [-0.4, 0], [0, 0], [0.4, 0], [0.8, 0], [1.2, 0]],
        drive=[(0, 1.2, -90), None],
        # A hundred times as long as for the others.  With 1 ns ngspice 47 had no end after 8 minutes in the deck for typ at
        # -40 C.  That hides nothing: with one capacitor in a deck, both of them in four sizes at 27 C, the charges agree
        # within 4.2e-6 at 1 ns and within 3.3e-6 at 100 ns.
        period=1e-7,
    ),
    "cold": hbt_setup(4),
    "4 terminals, warm": hbt_setup(4),
    "5 terminals, warm": hbt_setup(5),
    "heat": ihp_hbt.Description.setups["heat"],
    # pnpMPA: collector, base, emitter (3 terminals, PNP).
    "pnp": Setup(
        "bipolar", [-1.2, -0.75, 0],
        [(1, -0.3, -0.9, -0.05, 0, -0.1, -1.5, -0.7), (0, 0, -1.6, -0.2, 1, -0.65, -0.85, -0.1),
         (2, 0.1, -1.0, -0.11)],
        [[-1.2, -0.75, 0], [-0.15, -0.8, 0], [-1.2, 0, 0]],
        noise=[([-1.2, -0.75, 0], [0, 1], 1)],
        drive=[(-1.0, -0.4, 90), (-0.45, -0.4, -90), None],
    ),
    # Two-terminal diodes without perimeter rsw (dantenna, dpantenna), swept from reverse breakdown (-13.5 V) to forward.
    # Noise is compared in forward conduction: in reverse bias the sub-attoampere current is dominated by ngspice's
    # spurious shot noise on gmin.
    "diode_area": Setup(
        "diode", [-1.0, 0],
        [(0, -13.5, 0.9, 0.3), (0, 0.3, 0.85, 0.05)],
        [[-3.0, 0], [0.2, 0], [0.65, 0]],
        noise=[([0.65, 0], [0], 0), ([0.78, 0], [0], 0)],
        drive=[(-1.5, 1.5, -90), None],
    ),
    # dpwdnw (anode=isosub, cathode=NWell): keep reverse bias above breakdown (-9.7 V), where ngspice omits pj.
    "diode_pw": Setup(
        "diode", [-1.0, 0],
        [(0, -6.0, 0.85, 0.25), (0, 0.3, 0.85, 0.05)],
        [[-3.0, 0], [0.2, 0], [0.65, 0]],
        noise=[([0.65, 0], [0], 0), ([0.78, 0], [0], 0)],
        drive=[(-1.5, 1.5, -90), None],
    ),
    # ddnwpsub (cathode=NWell, anode=bn): terminal 0 is cathode, terminal 1 is anode.
    "diode_nw": Setup(
        "diode", [1.5, 0],
        [(0, -0.85, 6.0, 0.25), (0, -0.85, -0.3, 0.05)],
        [[3.0, 0], [-0.2, 0], [-0.65, 0]],
        noise=[([-0.65, 0], [0], 0), ([-0.78, 0], [0], 0)],
        drive=[(1.5, 1.5, -90), None],
    ),
    # isolbox (isosub, NWell, bn): back-to-back p-well/deep-n-well and deep-n-well/p-sub junctions.
    "isolbox": Setup(
        "diode", [0, 1.5, 0],
        [(0, -2.0, 2.2, 0.3, 1, 1.5, 3.0, 1.5), (1, -0.75, 4.0, 0.25)],
        [[0, 2.0, 0], [0.65, 0, -0.5], [-1.0, 2.5, 0]],
        noise=[([0.65, 0, -0.65], [0, 1], 0), ([0.75, 0, -0.75], [1], 1)],
        drive=[(0.2, 0.5, 90), (1.8, 0.8, -90), None],
    ),
    # schottky_nbl1 (A, C, S): includes reverse breakdown sweep up to V(C) = 20 V.
    "schottky": Setup(
        "diode", [0.35, 0, -0.5],
        [(0, -2.0, 0.65, 0.1, 2, 0, -1.5, -1.5), (1, -0.5, 20.0, 0.5)],
        [[0.35, 0, -0.5], [-1.5, 0, -0.5], [0.5, 0.1, -0.5]],
        noise=[([0.35, 0, -0.5], [0, 1], 0)],
        drive=[(0.1, 0.35, -90), None, (-0.5, 0.2, 30)],
    ),
    # ESD pad clamps (VDD, PAD, VSS): forward clamping plus reverse breakdown sweeps across VDD-PAD and PAD-VSS.
    "esd": Setup(
        "diode", [3.3, 1.65, 0],
        [(1, -0.8, 4.1, 0.175), (0, 1.2, 3.6, 0.6, 1, -0.7, 4.0, 4.7),
         (0, 0.0, 12.0, 0.5, 1, 0.0, 0.0, 1.0), (1, 0.0, 12.0, 0.5, 0, 12.5, 12.5, 1.0)],
        [[3.3, 1.65, 0], [3.3, 4.0, 0], [3.3, -0.7, 0]],
        noise=[([3.3, 4.0, 0], [1], 1), ([3.3, -0.7, 0], [1], 1)],
        drive=[(3.3, 0, 0), (1.65, 2.2, -90), None],
    ),
    # MIM capacitors: cap_cmim (2 terminals) and cap_rfcmim (3 terminals, with RF parasitic RLC network).
    "cmim": Setup(
        "capacitor", [1.0, 0],
        [(0, -3.0, 3.0, 1.5)],
        [[0, 0], [1.5, 0]],
        drive=[(0, 1.5, -90), None],
    ),
    "rfcmim": Setup(
        "capacitor", [1.0, 0, 0],
        [(0, -3.0, 3.0, 1.5)],
        [[0, 0, 0], [1.5, 0, -0.5]],
        drive=[(0, 1.5, -90), None, (-0.5, 0.2, 90)],
    ),
    # Taps: ptap1 and ntap1 (2-terminal linear resistors).
    "tap": Setup(
        "resistor", [1.0, 0],
        [(0, -2.0, 2.0, 0.5)],
        [[0.5, 0], [1.5, 0]],
        noise=[([1.0, 0], [0], 0)],
        drive=[(0, 1.5, -90), None],
        rest=[[0, 0]],
    ),
}


def find_psp103_osdi(models_path):
    """Compiled psp103.osdi for ngspice 47 if present on this machine, or None.  The variable, the folder `osdi` beside the
    models and the folders in the roots are those of crates/sumac-psp103/tests/ngspice_osdi.rs, too."""
    if named := os.environ.get(OSDI_VARIABLE):
        if not Path(named).is_file():
            raise LookupError(f"{OSDI_VARIABLE} names '{named}', which is not a file")
        return Path(named).resolve()
    roots = [Path(os.environ["SUMAC_REFEREE_ROOT"])] if os.environ.get("SUMAC_REFEREE_ROOT") else []
    roots += list(models_path.parents) + list(Path(__file__).resolve().parents)
    candidates = [
        models_path.parent / "osdi/psp103.osdi",
        models_path.parent / "openvaf/psp103.osdi",
    ]
    for root in dict.fromkeys(roots):
        candidates += [
            root / "deps/openvaf-r/osdi-ihp/psp103.osdi",
            root / "install/ngspice/lib/ngspice/psp103.osdi",
        ]
    if ngspice := os.environ.get("SUMAC_NGSPICE"):
        candidates.append(Path(ngspice).resolve().parent.parent / "lib/ngspice/psp103.osdi")
    return next((p.resolve() for p in candidates if p.is_file()), None)


class Description(Kit):
    title = "the working devices of IHP's kit SG13G2"
    variable = "SUMAC_IHP_HBT"
    standard = ("deps/ihp-sg13g2", "deps/ihp-sg13g2-models")
    table = "ihp.md"
    smaller = "cornerHBT.lib"   # the three files of `ihp_hbt`, which the same variable may name
    main_corner = "typ"
    corners, temps = ("typ", "bcs", "wcs", "sf", "fs"), (-40.0, 27.0, 125.0)
    parts = ("currents", "slopes", "noise", "thermal", "charge", "heat")
    options = {part: "reltol=1e-9 abstol=1e-15 vntol=1e-11 gmin=1e-18" for part in ("currents", "slopes", "noise", "thermal")} | {
        "charge": "reltol=1e-5 abstol=1e-13 vntol=1e-8 gmin=1e-18"}
    settled = 3e-14
    # The PSP devices get wider ones, for machines that nobody has tried yet: ngspice runs them from a compiled model, whose
    # last digits are the compiler's.  On an Apple M3 Max all 306 checks pass with the values above, too.
    own_options = dict.fromkeys(PSP_DEVICES, options | {
        part: "reltol=1e-7 abstol=1e-13 vntol=1e-10 gmin=1e-18" for part in ("currents", "slopes", "noise", "thermal")})
    dc_limit = 1e-5
    charge_limit = 1e-4
    # The pad of a 4 kV clamp moves 2e-13 C and its substrate diode 6e-23 C, less than a thousandth of an electron.
    # There ngspice itself gives 6.4791e-23 on a Mac and 6.4807e-23 on Linux.  A diode that is missing still shows as 0.03.
    charge_share = 1e-8
    # On the diode ESD clamps, ngspice's AC derivative of diode recombination current isr is off by up to 0.8 % at -40 C
    # (`slopes` checks our AC slopes against DC differences to 4e-5).
    ac_limit = {"MOSFET": 1e-5, "bipolar": 1e-5, "diode": 0.01, "capacitor": 1e-6, "resistor": 1e-6}
    own_ac_limit = dict.fromkeys(("sg13_moscap_n", "sg13_moscap_p"), 1e-5)     # that of the MOSFETs, which they are
    noise_limit = {"MOSFET": 1e-5, "bipolar": 1e-5, "diode": 0.015, "resistor": 1e-6}
    # At Vds=0, PSP 103's charge-sheet factor qim / (qim + alpha * phit1) gives up to 1.031 of the exact implicit
    # surface-potential slope d(dps)/d(Vds) (plus 2q|Igd| gate-tunneling shot noise at 125 C), while sg13g2_lv_pmos_psp
    # explicitly sets fnto=1.85 (1.85 * 4kT even at Vds=0).
    thermal_limit = {"resistor": (1e-6, 1e-6), "MOSFET": (5e-3, 0.035)}
    no_thermal = {"sg13_lv_pmos": "fnto=1.85 on sg13g2_lv_pmos_psp asks for 1.85 times 4kT even at Vds=0"}
    # VBIC cards with emitter resistance have rbp noise placed at the wrong node in ngspice.
    no_noise = {f"{name}{end}{warm}": "VBIC card with emitter resistance"
                for name in ihp_hbt.NAMES for end in ("", "_5t") for warm in ("", ihp_hbt.WARM)}
    # On x86-64 Linux ngspice finds no solution at some point of a DC sweep for two of them (npn13G2l typ, npn13G2 bcs, both
    # at 27 C), whatever its tolerances and iterations; on a Mac it does for all.  Where it does, they are compared, and
    # the part `heat` holds what heats itself against what is as warm, without ngspice.
    warm_no_reference = {f"{name}{end}{ihp_hbt.WARM}": "ngspice does not find every point where a VBIC transistor heats itself"
                         for name in ihp_hbt.NAMES for end in ("", "_5t")}
    no_reference = dict(warm_no_reference)
    no_file = {OSDI: f"ngspice needs {OSDI}, compiled from the kit's Verilog-A by OpenVAF-Reloaded; put it into the folder "
                     f"osdi beside the folder with the models, or name it with {OSDI_VARIABLE}"}
    setups = SETUPS

    def __init__(self, path, osdi=False):
        super().__init__(path)
        found = find_psp103_osdi(self.path) if osdi is False else osdi
        if found:
            nqs = Path(found).with_name("psp103_nqs.osdi")
            extra = f"osdi {nqs}\n" if nqs.is_file() else ""
            self.start = Kit.start + f"osdi {found}\n{extra}"
            self.no_reference = dict(self.warm_no_reference)
        else:
            self.start = Kit.start
            self.no_reference = self.warm_no_reference | dict.fromkeys(PSP_DEVICES, f"ngspice needs a compiled {OSDI}")
            self.missing = dict.fromkeys(PSP_DEVICES, OSDI)

    @classmethod
    def find(cls, path):
        """The folder with the full ngspice model set of SG13G2 (not the 3-file HBT subset)."""
        for place in (path, path / "ihp-sg13g2/libs.tech/ngspice/models", path / "libs.tech/ngspice/models"):
            if (place / "cornerDIO.lib").exists() and (place / "cornerHBT.lib").exists():
                return place
        return None

    def devices(self):
        out = []
        for name, setup in (("sg13_lv_nmos", "lvnmos"), ("sg13_lv_pmos", "lvpmos")):
            out.append(Device(
                name, setup,
                [f"x{{n}} {name} w=0.15u l=0.13u",
                 f"x{{n}} {name} w=1u l=0.13u",
                 f"x{{n}} {name} w=0.15u l=10u",
                 f"x{{n}} {name} w=10u l=10u",
                 f"x{{n}} {name} w=4u l=0.13u ng=4",
                 f"x{{n}} {name} w=3u l=0.5u ng=3 m=2 trise=15",
                 f"x{{n}} {name} w=2u l=0.26u as=1p ad=1p ps=5u pd=5u m=2"],
                ["d", "g", "s", "b"], sections=("moslv",),
            ))
        for name, setup, lmin in (("sg13_hv_nmos", "hvnmos", "0.45u"), ("sg13_hv_pmos", "hvpmos", "0.4u")):
            out.append(Device(
                name, setup,
                [f"x{{n}} {name} w=0.3u l={lmin}",
                 f"x{{n}} {name} w=1u l={lmin}",
                 f"x{{n}} {name} w=0.3u l=10u",
                 f"x{{n}} {name} w=10u l=10u",
                 f"x{{n}} {name} w=4u l={lmin} ng=4",
                 f"x{{n}} {name} w=3u l=1u ng=3 m=2 trise=15",
                 f"x{{n}} {name} w=2u l=0.6u as=1p ad=1p ps=5u pd=5u m=2"],
                ["d", "g", "s", "b"], sections=("moshv",),
            ))
        for name in ("nmoscl_2", "nmoscl_4"):
            out.append(Device(
                name, "moscl",
                [f"x{{n}} {name}", f"x{{n}} {name} m=2"],
                ["VDD", "VSS"], sections=("moslv",),
            ))
        for name, sub in (("sg13_moscap_n", "SUB"), ("sg13_moscap_p", "NW")):
            out.append(Device(
                name, "moscap",
                [f"x{{n}} {name} w=0.3u l=0.13u",
                 f"x{{n}} {name} w=1u l=1u",
                 f"x{{n}} {name} w=10u l=10u",
                 f"x{{n}} {name} w=2u l=5u m=3"],
                ["G", sub], sections=("moscap",),
            ))
        for d in ihp_hbt.Description(self.path).devices():
            d.sections = ("hbt",)
            out.append(d)
        out.append(Device(
            "pnpMPA", "pnp",
            ["x{n} pnpMPA a=2p p=6u ac=13.33p pc=14.64u",
             "x{n} pnpMPA a=8p p=12u ac=30p pc=24u",
             "x{n} pnpMPA a=4p p=8u ac=20p pc=18u m=2"],
            ["c", "b", "e"], sections=("hbt",),
        ))
        for name in ("dantenna", "dpantenna"):
            out.append(Device(
                name, "diode_area",
                [f"x{{n}} {name} w=0.78u l=0.78u", f"x{{n}} {name} w=5u l=5u", f"x{{n}} {name} w=2u l=10u m=3"],
                ["1", "2"], sections=("dio",),
            ))
        out.append(Device(
            "dpwdnw", "diode_pw",
            ["x{n} dpwdnw w=3u l=3u", "x{n} dpwdnw w=10u l=10u", "x{n} dpwdnw w=6u l=12u mf=2"],
            ["isosub", "NWell"], sections=("dio",),
        ))
        out.append(Device(
            "ddnwpsub", "diode_nw",
            ["x{n} ddnwpsub w=3u l=3u xd=0", "x{n} ddnwpsub w=10u l=10u xd=1u", "x{n} ddnwpsub w=6u l=12u xd=1u mf=2"],
            ["NWell", "bn"], sections=("dio",),
        ))
        out.append(Device(
            "isolbox", "isolbox",
            ["x{n} isolbox w=3u l=3u xd=0", "x{n} isolbox w=10u l=10u xd=1u", "x{n} isolbox w=6u l=12u xd=1u mf=2"],
            ["isosub", "NWell", "bn"], sections=("dio",),
        ))
        out.append(Device(
            "schottky_nbl1", "schottky",
            ["x{n} schottky_nbl1 w=0.3u l=1u Nx=1 Ny=1",
             "x{n} schottky_nbl1 w=1u l=2u Nx=2 Ny=2",
             "x{n} schottky_nbl1 w=0.5u l=1u Nx=2 Ny=1 m=2"],
            ["A", "C", "S"], sections=("dio",),
        ))
        for name in ("diodevdd_2kv", "diodevdd_4kv", "diodevss_2kv", "diodevss_4kv"):
            out.append(Device(
                name, "esd",
                [f"x{{n}} {name}", f"x{{n}} {name} m=3"],
                ["VDD", "PAD", "VSS"], sections=("dio",),
            ))
        out.append(Device(
            "cap_cmim", "cmim",
            ["x{n} cap_cmim w=7u l=7u", "x{n} cap_cmim w=30u l=30u", "x{n} cap_cmim w=10u l=20u m=3"],
            ["PLUS", "MINUS"], conductance=WIRES_CMIM, sections=("cap",),
        ))
        out.append(Device(
            "cap_rfcmim", "rfcmim",
            ["x{n} cap_rfcmim w=7u l=7u wfeed=2u",
             "x{n} cap_rfcmim w=30u l=30u wfeed=6u",
             "x{n} cap_rfcmim w=15u l=20u wfeed=3u m=2"],
            ["PLUS", "MINUS", "bn"], conductance=WIRES_CMIM, sections=("cap",),
        ))
        for name in ("ptap1", "ntap1"):
            out.append(Device(
                name, "tap",
                [f"x{{n}} {name} R=262.8", f"x{{n}} {name} R=50", f"x{{n}} {name} R=100 m=3"],
                ["1", "2"], sections=("res",),
            ))
        return out

    def tested(self, device, corner, temp):
        if not all(corner in CORNER_SECTIONS[s] for s in device.sections):
            return False
        if corner in ("sf", "fs") and temp != self.main_temp:
            return False
        return temp == self.main_temp or not device.name.endswith(ihp_hbt.WARM)

    def settles(self, device):
        return 2e-13 if device.name in PSP_DEVICES else self.settled

    def as_warm(self, line, rise):
        return ihp_hbt.Description.as_warm(self, line, rise)

    def models(self, corner, devices):
        kinds = dict.fromkeys(s for d in devices for s in d.sections)
        files = {
            "moslv": "cornerMOSlv.lib", "moshv": "cornerMOShv.lib", "moscap": "cornerMOSCAP.lib",
            "hbt": "cornerHBT.lib", "dio": "cornerDIO.lib", "cap": "cornerCAP.lib", "res": "cornerRES.lib",
        }
        out = [f'.lib "{self.path / files[k]}" {CORNER_SECTIONS[k][corner]}' for k in kinds]
        names = {d.name for d in devices}
        if "pnpMPA" in names:
            out += subckt_without_ngspice_area_bug(self.path / "sg13g2_hbt_mod.lib", "pnpMPA")
        if "schottky_nbl1" in names:
            out += subckt_without_ngspice_area_bug(self.path / "sg13g2_dschottky_nbl1_mod.lib", "schottky_nbl1")
        return out

    def reference_lines(self, device, line, part):
        if device.name in ("pnpMPA", "schottky_nbl1"):
            return [re.sub(rf"\b{device.name}\b", f"{device.name}_ref", line, count=1)]
        return super().reference_lines(device, line, part)

    def beyond_reference(self, device, copy, analysis, at):
        return analysis == "ac" and device.name.endswith(ihp_hbt.WARM)


# cap_cmim has a 55 mohm plate series resistor (~18.2 S).
WIRES_CMIM = 25.0
