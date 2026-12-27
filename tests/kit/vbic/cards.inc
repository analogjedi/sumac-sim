* Six VBIC transistors, each as a subcircuit, for vbic.py. The cards were made up for the tests of the model.
*
*   full      every parameter that has an effect differs from its default; without rth, for it has no fifth node
*   full_pnp  the same as a pnp, without the excess phase, with which ngspice 47 has a pnp wrong
*   plain     what a Gummel-Poon card has too, without a resistance of the emitter
*   qs        a long and lightly doped collector: quasi-saturation; without a resistance of the emitter
*   sub       a strong parasitic transistor to the substrate
*   bd        avalanche in the collector junction and breakdown of the base-emitter junction
*
* `charge` is the parameter qco, which ngspice 47 has wrong in a transient analysis.
.lib cards
.subckt full c b e s size=1 dtemp=0 charge=2e-14
q1 c b e s card area={size} dtemp={dtemp}
.model card npn level=4 tnom=35 rcx=12 rci=40 vo=2.2 gamm=3e-12 hrcf=0.8 rbx=15 rbi=45 re=1.5 rs=30 rbp=60
+ is=4e-17 nf=1.01 nr=1.02 fc=0.85 cbeo=2e-15 cje=4e-14 pe=0.85 me=0.35 aje=0.3 cbco=1e-15 cjc=2e-14 cjep=3e-14
+ pc=0.7 mc=0.38 ajc=0.25 cjcp=5e-14 ps=0.65 ms=0.42 ajs=0.4 ibei=5e-19 wbe=0.9 nei=1.015 iben=3e-16 nen=1.9
+ ibci=3e-18 nci=1.03 ibcn=2e-16 ncn=1.85 avc1=2 avc2=12 isp=3e-18 wsp=0.7 nfp=1.04 ibeip=4e-19 ibenp=3e-17
+ ibcip=2e-19 ncip=1.05 ibcnp=4e-17 ncnp=1.95 vef=40 ver=5 ikf=4e-3 ikr=6e-4 ikp=3e-4 tf=8e-12 qtf=0.05 xtf=15
+ vtf=1.5 itf=0.03 tr=5e-10 td=2e-12 xre=0.5 xrbi=0.6 xrci=1.1 xrs=0.9 xvo=0.4 ea=1.13 eaie=1.14 eaic=1.15
+ eais=1.16 eane=1.1 eanc=1.11 eans=1.09 xis=3.2 xii=2.8 xin=2.7 tnf=2e-5 tavc=4e-4 vrt=3 art=0.15 ccso=2e-15
+ qbm=0.2 nkf=0.45 xikf=-0.7 xrcx=0.3 xrbx=0.4 xrbp=0.7 isrr=1.3 xisr=0.2 dear=0.02 eap=1.17 vbbe=4.5 nbbe=1.3
+ ibbe=2e-6 tvbbe1=1e-4 tvbbe2=2e-7 tnbbe=3e-4 kfn=1e-13 afn=1.1 bfn=0.9 dtemp=4 qco={charge}
.ends
.subckt full_pnp c b e s size=1 dtemp=0 charge=2e-14
q1 c b e s card area={size} dtemp={dtemp}
.model card pnp level=4 tnom=35 rcx=12 rci=40 vo=2.2 gamm=3e-12 hrcf=0.8 rbx=15 rbi=45 re=1.5 rs=30 rbp=60
+ is=4e-17 nf=1.01 nr=1.02 fc=0.85 cbeo=2e-15 cje=4e-14 pe=0.85 me=0.35 aje=0.3 cbco=1e-15 cjc=2e-14 cjep=3e-14
+ pc=0.7 mc=0.38 ajc=0.25 cjcp=5e-14 ps=0.65 ms=0.42 ajs=0.4 ibei=5e-19 wbe=0.9 nei=1.015 iben=3e-16 nen=1.9
+ ibci=3e-18 nci=1.03 ibcn=2e-16 ncn=1.85 avc1=2 avc2=12 isp=3e-18 wsp=0.7 nfp=1.04 ibeip=4e-19 ibenp=3e-17
+ ibcip=2e-19 ncip=1.05 ibcnp=4e-17 ncnp=1.95 vef=40 ver=5 ikf=4e-3 ikr=6e-4 ikp=3e-4 tf=8e-12 qtf=0.05 xtf=15
+ vtf=1.5 itf=0.03 tr=5e-10 xre=0.5 xrbi=0.6 xrci=1.1 xrs=0.9 xvo=0.4 ea=1.13 eaie=1.14 eaic=1.15 eais=1.16
+ eane=1.1 eanc=1.11 eans=1.09 xis=3.2 xii=2.8 xin=2.7 tnf=2e-5 tavc=4e-4 vrt=3 art=0.15 ccso=2e-15 qbm=0.2
+ nkf=0.45 xikf=-0.7 xrcx=0.3 xrbx=0.4 xrbp=0.7 isrr=1.3 xisr=0.2 dear=0.02 eap=1.17 vbbe=4.5 nbbe=1.3
+ ibbe=2e-6 tvbbe1=1e-4 tvbbe2=2e-7 tnbbe=3e-4 kfn=1e-13 afn=1.1 bfn=0.9 dtemp=4 qco={charge}
.ends
.subckt plain c b e s size=1 dtemp=0
q1 c b e s card area={size} dtemp={dtemp}
.model card npn level=4 is=3e-17 ibei=4e-19 iben=2e-16 ibci=2e-18 ibcn=1e-15 rcx=20 rbx=30 rbi=60 vef=30 ver=6
+ ikf=5e-3 ikr=1e-3 cje=3e-14 cjc=2e-14 cjcp=4e-14 tf=1e-11 tr=1e-9
.ends
.subckt qs c b e s size=1 dtemp=0 charge=5e-14
q1 c b e s card area={size} dtemp={dtemp}
.model card npn level=9 is=2e-17 ibei=2e-19 iben=1e-16 ibci=3e-18 rcx=25 rci=180 vo=1.6 gamm=2e-11 hrcf=1.7
+ rbx=20 rbi=50 vef=50 ver=7 ikf=3e-3 ikr=5e-4 cje=3e-14 cjc=1.5e-14 tf=6e-12 xtf=8 vtf=2 itf=0.02 ajc=-0.5
+ vrt=4 qbm=1 xrci=1.4 xvo=0.5 qco={charge}
.ends
.subckt sub c b e s size=1 dtemp=0
q1 c b e s card area={size} dtemp={dtemp}
.model card npn level=4 is=5e-17 ibei=5e-19 ibci=8e-18 rcx=30 rci=20 rbx=10 rbi=20 rbp=150 rs=40 isp=2e-16
+ wsp=0.4 nfp=1.02 ikp=5e-5 ibeip=3e-18 ibenp=2e-17 ibcip=4e-18 ibcnp=5e-16 cjep=3e-14 cjcp=8e-14 ajs=0.5
+ aje=0.5 ajc=0.5 tr=2e-10 cje=2e-14 cjc=1e-14 ccso=3e-15 isrr=0.8 ikr=2e-3
.ends
.subckt bd c b e s size=1 dtemp=0
q1 c b e s card area={size} dtemp={dtemp}
.model card npn level=9 is=3e-17 ibei=3e-19 iben=5e-16 ibci=2e-18 rcx=15 rci=50 vo=3 rbx=20 rbi=40 re=3 vef=60
+ ver=4 avc1=2.5 avc2=9 mc=0.3 pc=0.6 cjc=2e-14 cje=4e-14 vbbe=3.2 nbbe=1.4 ibbe=1e-6 tvbbe1=2e-4 wbe=0.8
+ tavc=1e-3
.ends
.endl cards
