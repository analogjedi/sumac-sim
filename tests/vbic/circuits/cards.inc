* Cards of the circuits in this folder. They were made up for them; the values lie where those of real cards lie.
* A small npn of a fast process.
.model fast npn level=4 rcx=8 rci=30 vo=1.2 gamm=2e-12 hrcf=1 rbx=25 rbi=60 re=3 rs=40 rbp=80 is=2e-17 nf=1.005
+ nr=1.01 fc=0.85 cbeo=1e-15 cje=1.2e-14 pe=0.85 me=0.3 cbco=5e-16 cjc=6e-15 pc=0.65 mc=0.35 cjep=4e-15 cjcp=1e-14
+ ps=0.6 ms=0.35 ibei=2e-19 wbe=0.9 iben=1e-16 nen=1.9 ibci=1e-18 ibcn=1e-16 ncn=1.8 avc1=2 avc2=14 isp=1e-18 wsp=0.8
+ ibeip=1e-19 vef=60 ver=4 ikf=6e-3 ikr=5e-4 ikp=2e-4 tf=2e-12 qtf=0.05 xtf=8 vtf=1.5 itf=0.02 tr=3e-10 xrcx=0.4
+ xrci=0.7 xrbx=0.3 xrbi=0.5 xre=0.2 xrs=0.9 xvo=0.3 xikf=-0.5 xis=3.2 xii=3 ea=1.14 eaie=1.15 eaic=1.13 tnf=2e-5
* The same with an excess phase, and a slower pnp with one.
.model late npn level=4 rcx=8 rci=30 vo=1.2 gamm=2e-12 rbx=25 rbi=60 re=3 rs=40 rbp=80 is=2e-17 nf=1.005 cje=1.2e-14
+ pe=0.85 me=0.3 cjc=6e-15 pc=0.65 mc=0.35 cjep=4e-15 cjcp=1e-14 ibei=2e-19 iben=1e-16 nen=1.9 ibci=1e-18 isp=1e-18
+ vef=60 ver=4 ikf=6e-3 ikr=5e-4 ikp=2e-4 tf=2e-12 xtf=8 vtf=1.5 itf=0.02 tr=3e-10 td=8e-13
.model slow pnp level=4 rcx=30 rci=60 vo=1.5 gamm=5e-12 rbx=40 rbi=90 re=5 rs=60 rbp=100 is=1e-17 nf=1.01 cje=2e-14
+ pe=0.8 me=0.35 cjc=1.5e-14 pc=0.6 mc=0.4 cjep=9e-15 cjcp=3e-14 ibei=2e-19 iben=3e-16 nen=1.9 ibci=2e-18 isp=2e-18
+ vef=35 ver=5 ikf=2e-3 ikr=3e-4 ikp=1e-4 tf=2e-11 xtf=4 vtf=2 itf=0.01 tr=1e-9 td=6e-12
* The npn with every voltage and current turned round is that pnp.
.model swol npn level=4 rcx=30 rci=60 vo=1.5 gamm=5e-12 rbx=40 rbi=90 re=5 rs=60 rbp=100 is=1e-17 nf=1.01 cje=2e-14
+ pe=0.8 me=0.35 cjc=1.5e-14 pc=0.6 mc=0.4 cjep=9e-15 cjcp=3e-14 ibei=2e-19 iben=3e-16 nen=1.9 ibci=2e-18 isp=2e-18
+ vef=35 ver=5 ikf=2e-3 ikr=3e-4 ikp=1e-4 tf=2e-11 xtf=4 vtf=2 itf=0.01 tr=1e-9 td=6e-12
* Without re, rs, a parasitic transistor and an outer part of the base current: ngspice has every noise source right.
.model quiet npn level=4 is=2e-17 ibei=2e-19 iben=1e-16 nen=1.9 ibci=1e-18 rcx=10 rci=30 vo=1.2 gamm=2e-12 rbx=25
+ rbi=60 vef=60 ver=4 ikf=6e-3 ikr=5e-4 cje=1.2e-14 cjc=6e-15 cjcp=1e-14 tf=2e-12 xtf=8 vtf=1.5 itf=0.02 tr=3e-10
+ kfn=4e-14 afn=1.2 bfn=0.95
* A long and lightly doped collector, soon full of carriers.
.model flood npn level=4 is=2e-17 ibei=2e-19 iben=1e-16 ibci=3e-18 rcx=5 rci=120 vo=1.6 gamm=2e-11 hrcf=1.7 qco=5e-14
+ rbx=6 rbi=20 re=0.5 vef=50 ver=7 ikf=3e-3 ikr=5e-4 cje=3e-14 cjc=1.5e-14 tf=6e-12 xtf=8 vtf=2 itf=0.02 xrci=1.4
* One that heats itself.
.model hot npn level=4 is=5e-17 ibei=4e-19 iben=2e-16 ibci=2e-18 rcx=5 rci=20 vo=2 gamm=5e-12 rbx=10 rbi=30 re=1
+ vef=50 ver=5 ikf=2e-2 ikr=2e-3 cje=4e-14 cjc=2e-14 tf=4e-12 xtf=5 vtf=2 itf=0.05 tr=5e-10 xrci=0.8 xrbi=0.4 ea=1.14
+ eaie=1.12 tnf=3e-5 rth=800 cth=2e-11
* A collector junction that multiplies early.
.model early npn level=4 is=3e-17 ibei=3e-19 iben=5e-16 ibci=2e-18 rcx=15 rci=50 vo=3 rbx=20 rbi=40 re=3 vef=60 ver=4
+ avc1=2.5 avc2=9 mc=0.3 pc=0.6 cjc=2e-14 cje=4e-14 wbe=0.8 tavc=1e-3
