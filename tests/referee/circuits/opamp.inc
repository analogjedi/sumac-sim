* Two-stage Miller op-amp, 1.8 V, NMOS input pair, about 20 uA bias.
* Expect: 60-75 dB DC gain, unity gain near 40 MHz into 2 pF, phase margin
* of roughly 60 degrees with the 1 pF / 1 kohm compensation.
.subckt opamp inp inn out vdd vss ibias
* bias diode: a current pushed into ibias sets all the current sources
X8 ibias ibias vss vss nfet w=5 l=0.5
X5 tail  ibias vss vss nfet w=5 l=0.5 copies=2
* input pair and mirror load
X1 n1 inn tail vss nfet w=5 l=0.5 copies=2
X2 n2 inp tail vss nfet w=5 l=0.5 copies=2
X3 n1 n1 vdd vdd pfet w=5 l=0.5
X4 n2 n1 vdd vdd pfet w=5 l=0.5
* output stage, eight times the mirror current
X6 out n2 vdd vdd pfet w=5 l=0.5 copies=8
X7 out ibias vss vss nfet w=5 l=0.5 copies=8
* Miller compensation with the zero moved by Rz
Cc n2 nz 1p
Rz nz out 1k
.ends opamp
