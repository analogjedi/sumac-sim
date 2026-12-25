* Bandgap reference built on the parasitic PNP, 1.8 V.
* An amplifier holds nodes a and b equal, so R1 carries dVbe/R1 = VT ln(8)/R1.
* That PTAT current, mirrored into R2 on top of one Vbe, gives about 1.2 V.
* Resistors are ideal (no temperature coefficient), transistors are SKY130.
.subckt bandgap vref vdd pg a b
* current mirrors
X1 a    pg vdd vdd pfet w=4 l=2 copies=2
X2 b    pg vdd vdd pfet w=4 l=2 copies=2
X3 vref pg vdd vdd pfet w=4 l=2 copies=2
* one diode-connected PNP against eight in parallel
Xq1 0 0 a  sky130_fd_pr__pnp_05v5_W3p40L3p40
R1 b be8 5.4k
Xq8 0 0 be8 sky130_fd_pr__pnp_05v5_W3p40L3p40 m=8
R2 vref be3 50k
Xq3 0 0 be3 sky130_fd_pr__pnp_05v5_W3p40L3p40
* amplifier: low-threshold NMOS pair because a and b sit near 0.7 V.
* At low current a is above b, which must pull pg down: a drives that side.
Xa1 m1 b tail 0 nfet_lvt w=8 l=1 copies=4
Xa2 pg a tail 0 nfet_lvt w=8 l=1 copies=4
Xa3 m1 m1 vdd vdd pfet w=4 l=2
Xa4 pg m1 vdd vdd pfet w=4 l=2
* Tail current: follows the bandgap current.  Wide devices, because at 125 C
* only 0.15 V is left between the tail and ground.
Xt0 nb pg vdd vdd pfet w=4 l=2 copies=2
Xt1 nb nb 0 0 nfet w=8 l=1 copies=2
Xt2 tail nb 0 0 nfet w=8 l=1 copies=2
* start-up: while a is low, s is high and pulls the mirror gates down.
* Once the core conducts, the sense device wins over the long weak PMOS.
Xs0 s 0 vdd vdd pfet w=0.42 l=8
Xs1 s a 0 0 nfet w=4 l=0.5
Xs2 pg s 0 0 nfet w=1 l=1
* compensation and the load on the output
Cc vdd pg 5p
Cl vref 0 5p
.ends bandgap
