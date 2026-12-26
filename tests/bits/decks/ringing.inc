* Two resonances behind a step: a filter with a coupled trap.
V1 in 0 pulse(0 1 10n 0.7n 0.9n 150n 320n)
R1 in a 7
L1 a b 1.3u
C1 b 0 33p
L2 c 0 2.9u
K1 L1 L2 0.27
C2 c 0 12p
R2 c 0 3.3k
R3 b 0 1.8k
D1 b d dm
C3 d 0 3p
R4 d 0 27k
.model dm d(is=1e-14 n=1.03 rs=2 cjo=1.1p vj=0.71 m=0.41 tt=0.9n)
.tran 1n 500n
