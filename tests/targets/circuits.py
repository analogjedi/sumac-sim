# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""The decks of targets.py, made from templates.  What the circuits are for and
why their answers are known stands in targets.py; here is how they are built.

SKY130 transistors come from the benchmark's fets.inc, with their diffusions.
Everything else is an element that every SPICE reads alike: R, C, V with PULSE
or PWL, the voltage-controlled switch, and in the loop a linear G.
"""

GATES = """\
.subckt inv in out vdd wn=1 wp=2 l=0.15 k=1
Xp out in vdd vdd pfet w={wp} l={l} copies={k}
Xn out in 0 0 nfet w={wn} l={l} copies={k}
.ends inv
.subckt nand2 a b out vdd
Xp1 out a vdd vdd pfet w=2 l=0.15
Xp2 out b vdd vdd pfet w=2 l=0.15
Xn1 out a mid 0 nfet w=2 l=0.15
Xn2 mid b 0 0 nfet w=2 l=0.15
.ends nand2
.subckt nor2 a b out vdd
Xp1 mid a vdd vdd pfet w=4 l=0.15
Xp2 out b mid vdd pfet w=4 l=0.15
Xn1 out a 0 0 nfet w=1 l=0.15
Xn2 out b 0 0 nfet w=1 l=0.15
.ends nor2
.subckt nand3 a b c out vdd
Xp1 out a vdd vdd pfet w=2 l=0.15
Xp2 out b vdd vdd pfet w=2 l=0.15
Xp3 out c vdd vdd pfet w=2 l=0.15
Xn1 out a m1 0 nfet w=3 l=0.15
Xn2 m1 b m2 0 nfet w=3 l=0.15
Xn3 m2 c 0 0 nfet w=3 l=0.15
.ends nand3
"""


def head(title, corner):
    return f'* {title}\n.lib "sky130.lib.spice" {corner}\n.include "fets.inc"\n' + GATES


# Circuit 1: the converter ----------------------------------------------------

VREF = 1.8
VCM = 0.9
BITS = 8
LSB = VREF / 2**BITS
SLOT = 20e-9                   # one trial
FIRST = 60e-9                  # start of the first trial
END = FIRST + BITS * SLOT + 2e-9
STROBE_ON, STROBE_OFF = 14e-9, 17e-9   # within a slot


# A bit's bottom plate and what connects it: to the input while phi is high,
# then to the reference or to ground.
SLICE = """\
.subckt slice top in ref phi phib conv convb d vdd k=1 c=20f
C1 top b {c}
Xs1 in phi b 0 nfet w=1 l=0.15 copies={k}
Xs2 in phib b vdd pfet w=2 l=0.15 copies={k}
X1 conv d gp vdd nand2
X2 convb d gn vdd nor2
Xp b gp ref vdd pfet w=1.85 l=0.15 copies={k}
Xn b gn 0 0 nfet w=0.5 l=0.15 copies={k}
.ends slice
"""


def slot(bit):
    """When the trial of a bit starts: bit 7 first."""
    return FIRST + (BITS - 1 - bit) * SLOT


def sar(vin, logic=True, unit=20e-15, leak=None, big=None, corner="tt"):
    """The converter with a constant input.

    A slice for each bit holds 2**bit unit capacitors.  While sampling (top
    switch and phi on, conv off) its bottom plate is at the input; then conv
    connects it to the reference if d is high and to ground if d is low.  The
    drivers and the transmission gates grow with the capacitor, so that every
    slice settles alike.

    The comparator pulls at the top plate while it decides, and the drop of that
    current over the drivers is part of its threshold.  For the threshold to be
    one for all codes, a unit must be as good a conductor at the reference as at
    ground, which sets the widths of the drivers (2 kohm each), and the pull must be
    gentle, which sets the 1 ns edge of the clock.  With drivers of 3.6 and 2 kohm
    and an edge of 100 ps the levels were 0.006 LSB apart, at every tolerance and
    in the right solution.

    logic=True (form A): d is high during the bit's trial and stays high if the
    comparator said so at the strobe, which an ideal switch puts on a 200 fF
    capacitor.  logic=False (form B): the d are sources vd0..vd7 for a program to
    drive.

    leak: a resistor from the top plate to ground.  big: (bit, factor), one
    capacitor made wrong.  Both exist to see the checks fail.
    """
    out = [head("8-bit charge-redistribution converter, bottom-plate sampling", corner)]
    out.append(f"""\
Vdd vdd 0 1.8
Vref ref 0 {VREF}
Vcm cm 0 {VCM}
Vin in 0 {vin!r}
* The top plate's switch opens first, then the switches of the bottom plates.
* When those are off, conv connects the first trial to the reference, and 1.5 ns
* later convb the rest to ground.  The top plate thus never goes below ground,
* where its open switch would conduct and the charge would be gone.
Vtop phit 0 pulse(1.8 0 50n 1n 1n 1 2)
Vphi phi 0 pulse(1.8 0 54n 200p 200p 1 2)
Vphib phib 0 pulse(0 1.8 54n 200p 200p 1 2)
Vconv conv 0 pulse(0 1.8 56n 200p 200p 1 2)
Vconvb convb 0 pulse(1.8 0 57.5n 200p 200p 1 2)
Xtop top phit cm 0 nfet_lvt w=4 l=0.15
* a nonlinear capacitor on the top plate: a gate, about 1 % of the array
Xpar 0 top 0 0 nfet w=5 l=1
{SLICE}* the unit that ends the array is always at ground
Xt top in ref phi phib conv convb 0 vdd slice k=1 c={unit!r}
""")
    for b in range(BITS):
        c = unit * 2**b * (big[1] if big and big[0] == b else 1.0)
        out.append(f"X{b} top in ref phi phib conv convb d{b} vdd slice k={2**b} c={c!r}\n")
    if leak:
        out.append(f"Rleak top 0 {leak!r}\n")
    out.append("""\
* StrongARM latch: outp stays high when the common mode is above the top plate,
* which means that the input is above the trial and the bit stays.  Every node
* inside is reset, so that a decision knows nothing of the one before.
Xc0 tail clk 0 0 nfet w=4 l=0.15
Xc1 p cm tail 0 nfet w=2 l=0.15
Xc2 q top tail 0 nfet w=2 l=0.15
Xc3 outn outp p 0 nfet w=2 l=0.15
Xc4 outp outn q 0 nfet w=2 l=0.15
Xc5 outn outp vdd vdd pfet w=2 l=0.15
Xc6 outp outn vdd vdd pfet w=2 l=0.15
Xc7 outn clk vdd vdd pfet w=2 l=0.15
Xc8 outp clk vdd vdd pfet w=2 l=0.15
Xc9 p clk vdd vdd pfet w=1 l=0.15
Xc10 q clk vdd vdd pfet w=1 l=0.15
Xc11 tail clk vdd vdd pfet w=1 l=0.15
Xi1 outn keep vdd inv
Xi2 outp drop vdd inv
""")
    out.append(f"Vclk clk 0 pulse(0 1.8 {FIRST + 10e-9!r} 1n 1n 7n {SLOT!r})\n")
    if logic:
        out.append(f"""\
Vrst rst 0 pulse(1.8 0 40n 200p 200p 1 2)
.model hold sw(vt=0.9 vh=0 ron=1k roff=1e12)
""")
        for b in range(BITS):
            # The first trial is up before conv: the array then goes from the
            # input straight to it.
            start = 45e-9 if b == BITS - 1 else slot(b)
            out.append(f"""\
Vt{b} t{b} 0 pulse(0 1.8 {start!r} 200p 200p {slot(b) + SLOT - start - 200e-12!r} 1)
Vs{b} s{b} 0 pulse(0 1.8 {slot(b) + STROBE_ON!r} 200p 200p {STROBE_OFF - STROBE_ON - 200e-12!r} 1)
S{b} keep h{b} s{b} 0 hold
Sr{b} h{b} 0 rst 0 hold
Ch{b} h{b} 0 200f
Xo{b} t{b} h{b} db{b} vdd nor2
Xb{b} db{b} d{b} vdd inv
""")
    else:
        out += [f"Vd{b} d{b} 0 0\n" for b in range(BITS)]
    out.append(f".tran 1n {END!r}\n.end\n")
    return "".join(out)


def patterned(pattern, vin=VCM, **variant):
    """Form B with sources that follow a fixed pattern of codes, one for each
    trial, whatever the comparator says.  The first is up at 45 ns, as in form A,
    the others at the start of their trials."""
    text = sar(vin, logic=False, **variant)
    for b in range(BITS):
        points, level = ["0 0"], 0
        for trial, code in enumerate(pattern):
            want = code >> b & 1
            if want != level:
                t = 45e-9 if trial == 0 else FIRST + trial * SLOT
                points += [f"{t!r} {VREF * level!r}", f"{t + 200e-12!r} {VREF * want!r}"]
                level = want
        if len(points) > 1:
            source = f"Vd{b} d{b} 0 "
            assert source + "0\n" in text
            text = text.replace(source + "0\n", f"{source}pwl({' '.join(points)})\n")
    return text


def plates(corner="tt"):
    """What the transistors' leaks do to the converter, without a converter: a DC
    sweep of the input over one slice in each of its three connections, at the
    input (b in xs), at the reference (xh) and at ground (xl).  A slice of k units
    has k times the drivers, so its plate stands where that of one unit does.
    i(vtop) is the current into the open switch of the top plate, which here is
    at the voltage of the sweep."""
    return head("a unit of the converter at rest in its three connections", corner) + SLICE + f"""\
Vdd vdd 0 1.8
Vref ref 0 {VREF}
Vcm cm 0 {VCM}
Vin in 0 0
Xs 0 in ref vdd 0 0 vdd 0 vdd slice
Xh 0 in ref 0 vdd vdd 0 vdd vdd slice
Xl 0 in ref 0 vdd vdd 0 0 vdd slice
Vtop top in 0
Xtop top 0 cm 0 nfet_lvt w=4 l=0.15
.dc Vin 0 {VREF} {LSB!r}
.end
"""


# Circuit 2: the loop ----------------------------------------------------------

FREF = 10e6
N = 8
TREF = 1 / FREF
ICP = 20e-6

# A ring of five inverters whose current comes from mirrors.  The current is a
# fixed part through Rmin, so that the ring runs at a control voltage of zero,
# and a part that a transistor with a resistor at its source makes from vc.
OSCILLATOR = """\
.subckt vco vc out vdd
Rmin pb 0 90k
Xi pb vc src 0 nfet w=4 l=0.5
Ri src 0 16k
Xpb pb pb vdd vdd pfet w=4 l=0.5
Xpm nb pb vdd vdd pfet w=4 l=0.5
Xnb nb nb 0 0 nfet w=2 l=0.5
X1 n5 n1 pb nb vdd stage
X2 n1 n2 pb nb vdd stage
X3 n2 n3 pb nb vdd stage
X4 n3 n4 pb nb vdd stage
X5 n4 n5 pb nb vdd stage
Xo1 n5 o1 vdd inv wn=0.65 wp=1.3
Xo2 o1 o2 vdd inv wn=0.65 wp=1.3
Xo3 o2 out vdd inv wn=1 wp=2
.ends vco
.subckt stage in out pb nb vdd
Xp1 sp pb vdd vdd pfet w=4 l=0.5
Xp2 out in sp vdd pfet w=2 l=0.15
Xn2 out in sn 0 nfet w=1 l=0.15
Xn1 sn nb 0 0 nfet w=2 l=0.5
Cl out 0 15f
.ends stage
"""

LOGIC = """\
* a flip-flop that divides by two: master and slave of transmission gates
.subckt half clk q vdd
Xc1 clk cb vdd inv
Xc2 cb c vdd inv
Xg1 qb cb m 0 nfet w=1 l=0.15
Xg2 qb c m vdd pfet w=2 l=0.15
Xi1 m mb vdd inv
Xi2 mb mf vdd inv
Xg3 mf c m 0 nfet w=1 l=0.15
Xg4 mf cb m vdd pfet w=2 l=0.15
Xg5 mb c s 0 nfet w=1 l=0.15
Xg6 mb cb s vdd pfet w=2 l=0.15
Xi3 s q vdd inv
Xi4 q qb vdd inv
Xg7 qb cb s 0 nfet w=1 l=0.15
Xg8 qb c s vdd pfet w=2 l=0.15
.ends half
* the 7474 with its data input high: q rises with clk and falls with clr
.subckt edge clk clr q vdd
Xa1 n4 n2 n1 vdd nand2
Xa2 n1 clk clr n2 vdd nand3
Xa3 n2 clk n4 n3 vdd nand3
Xa4 n3 clr n4 vdd nand2
Xa5 n2 qb q vdd nand2
Xa6 q n3 clr qb vdd nand3
.ends edge
"""

SUPPLY = "Vdd vdd 0 pwl(0 0 100n 1.8)\n"


def oscillator(vc, stop, step=1e-9, corner="tt"):
    """The oscillator alone at a fixed control voltage, loaded as in the loop."""
    return head("current-starved ring oscillator, control voltage forced", corner) + OSCILLATOR + LOGIC + SUPPLY + f"""\
Vc vc 0 {vc!r}
Xosc vc osc vdd vco
Xd1 osc q1 vdd half
.tran {step!r} {stop!r}
.end
"""


def pll(stop, step=1e-9, r2=14e3, c1=3.5e-12, c2=50e-12, corner="tt", leak=1e9):
    """The locked loop.  The pump is a linear conductance from the detector's
    two outputs: equal currents both ways by construction, nothing at lock but
    the difference of two equal pulses, and nothing that jumps.  A resistor of
    1 Gohm gives the control voltage its zero at the start; at lock it takes
    0.8 nA from a pump of 20 uA."""
    return head("integer-N loop, 10 MHz in, 80 MHz out", corner) + OSCILLATOR + LOGIC + SUPPLY + f"""\
Vref ref 0 pulse(0 1.8 200n 200p 200p {0.5 * TREF - 200e-12!r} {TREF!r})
Xosc vc osc vdd vco
Xd1 osc q1 vdd half
Xd2 q1 q2 vdd half
Xd3 q2 div vdd half
* phase and frequency detector: both outputs high clears both
Xu ref clr up vdd edge
Xd div clr dn vdd edge
Xr1 up dn r1 vdd nand2
Xr2 r1 r2 vdd inv l=0.5
Xr3 r2 clr vdd inv l=0.5
Gup 0 vc up 0 {ICP / 1.8!r}
Gdn vc 0 dn 0 {ICP / 1.8!r}
C1 vc 0 {c1!r}
R2 vc vz {r2!r}
C2 vz 0 {c2!r}
Rleak vc 0 {leak!r}
.tran {step!r} {stop!r}
.end
"""
