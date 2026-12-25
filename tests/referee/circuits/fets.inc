* SKY130 transistors with the area and the perimeter of drain and source, as the
* kit's schematic symbols write them for diffusions 0.29 um long.
* The kit's own default is zero. That leaves out two thirds of the junction
* capacitance or more (the ring oscillator here would run 18 % too fast) and,
* because the models then subtract the gate edge from a perimeter of zero, makes
* the rest jump at 0 V, exactly where logic nodes rest.
* The squares of series resistance (nrd, nrs) are left to the library: the
* combined one fits its sheet resistance to its own default for them.
* w in um is one device, copies the number of them side by side. It is not
* called m, mult or nf: ngspice looks up such an argument inside the kit's own
* subcircuit first and would find the kit's value of the same name there.
.subckt nfet d g s b w=1 l=0.15 copies=1
X1 d g s b sky130_fd_pr__nfet_01v8 w={w} l={l} m={copies}
+ ad={0.29*w} as={0.29*w} pd={2*(w+0.29)} ps={2*(w+0.29)}
.ends nfet
.subckt pfet d g s b w=1 l=0.15 copies=1
X1 d g s b sky130_fd_pr__pfet_01v8 w={w} l={l} m={copies}
+ ad={0.29*w} as={0.29*w} pd={2*(w+0.29)} ps={2*(w+0.29)}
.ends pfet
* low threshold
.subckt nfet_lvt d g s b w=1 l=0.15 copies=1
X1 d g s b sky130_fd_pr__nfet_01v8_lvt w={w} l={l} m={copies}
+ ad={0.29*w} as={0.29*w} pd={2*(w+0.29)} ps={2*(w+0.29)}
.ends nfet_lvt
* thick oxide: 5 V on the gate, 10.5 V on the drain
.subckt nfet_5v d g s b w=1 l=0.5 copies=1
X1 d g s b sky130_fd_pr__nfet_g5v0d10v5 w={w} l={l} m={copies}
+ ad={0.29*w} as={0.29*w} pd={2*(w+0.29)} ps={2*(w+0.29)}
.ends nfet_5v
.subckt pfet_5v d g s b w=1 l=0.5 copies=1
X1 d g s b sky130_fd_pr__pfet_g5v0d10v5 w={w} l={l} m={copies}
+ ad={0.29*w} as={0.29*w} pd={2*(w+0.29)} ps={2*(w+0.29)}
.ends pfet_5v
