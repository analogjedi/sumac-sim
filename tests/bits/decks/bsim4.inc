* BSIM4 transistors of no real process: every effect that a card can turn on has a value.
.model nmos_a nmos level=54 version=4.5 tnoimod=1 fnoimod=1 binunit=2 toxe=4.1e-9 toxp=3.7e-9 toxm=4.1e-9 xj=0.13u ndep=5.1e17
+ ngate=2e20 nsd=1e20 vth0=0.47 k1=0.51 k2=-0.021 k3=3 k3b=0.4 w0=1.1u lpe0=55n lpeb=20n vbm=-3 dvt0=3.1 dvt1=0.6
+ dvt2=-0.03 dvt0w=0.1 dvt1w=5.1e6 dvt2w=-0.03 dvtp0=2e-7 dvtp1=0.1 voff=-0.11 voffl=-3e-10 nfactor=1.3 cdsc=2e-4
+ cdscb=1e-5 cdscd=3e-5 cit=1e-5 eta0=0.06 etab=-0.05 dsub=0.5 minv=-0.05 u0=0.031 ua=-3e-10 ub=1.6e-18 uc=5e-11 ud=0
+ up=1e8 lp=8n vsat=9.3e4 a0=1.2 ags=0.4 a1=0.01 a2=0.98 b0=1e-8 b1=1e-8 keta=-0.02 delta=0.012 pclm=0.7
+ pdiblc1=0.3 pdiblc2=0.004 pdiblcb=-0.1 drout=0.5 pscbe1=5e8 pscbe2=1e-6 pvag=0.05 fprout=5 pdits=0.02 pditsd=0.4
+ pditsl=1e5 rdsw=170 prwg=0.1 prwb=-0.05 wr=1 dwg=1e-9 dwb=1e-9 lint=9n wint=6n alpha0=3e-8 alpha1=0.2 beta0=14
+ agidl=2e-10 bgidl=1.9e9 cgidl=0.4 egidl=0.7 cgso=0.21n cgdo=0.21n cgbo=1p cgsl=30p cgdl=30p ckappas=0.6
+ clc=0.1u cle=0.6 cf=80p noff=1.4 voffcv=0.02 acde=0.8 moin=12 dlc=7n dwc=4n jss=1e-4 jsws=2e-11 jswgs=3e-11 njs=1.02
+ xtis=2.7 cjs=1.1m cjsws=0.12n cjswgs=0.2n mjs=0.36 mjsws=0.2 mjswgs=0.4 pbs=0.71 pbsws=0.6 pbswgs=0.7 jtss=1e-7
+ jtssws=1e-12 jtsswgs=1e-12 njts=18 vtss=6 kt1=-0.2 kt1l=1e-9 kt2=-0.02 ute=-1.4 ua1=9e-10 ub1=-7e-19 uc1=-5e-11
+ at=3e4 prt=20 tcj=8e-4 tpb=1e-3 tcjsw=2e-4 tpbsw=1e-3 noia=7e41 noib=4e25 noic=1e9 ef=0.92 lvth0=4e-9 wvth0=2e-9
+ pvth0=1e-15 lu0=1e-10 wvsat=1e-3 rsh=8 dmcg=0.12u dmci=0.12u dmcgt=0.02u saref=1u sbref=1u ku0=-2e-8 kvsat=0.2 kvth0=9e-9
+ lku0=1e-7 llodku0=0.9 wlodku0=1 lkvth0=1e-7 llodvth=1 wlodvth=1 stk2=1e-9 steta0=2e-9
.model nmos_b nmos level=54 version=4.6 tnoimod=1 mobmod=1 rdsmod=1 rgatemod=3 rbodymod=1 wpemod=1 toxe=3.1e-9 vth0=0.41
+ k1=0.47 k2=-0.01 rdw=110 rsw=120 rdwmin=20 rswmin=20 prwg=0.2 rshg=7 xrcrg1=11 xrcrg2=1.1 ngcon=1 xgw=0.1u rbdb=60 rbsb=60 rbpb=45
+ rbps=55 rbpd=55 agidl=1e-10 agisl=2e-10 bgisl=2.1e9 cgisl=0.45 egisl=0.75 kvth0we=0.02 k2we=0.01 ku0we=-0.01 web=0.5
+ wec=0.4 scref=2u lambda=0.1 vtl=2.1e5 xn=3.1 lc=6n paramchk=1 cjs=1m cjsws=0.1n u0=0.029 jtweff=1u njtsd=17 lu0=1e-4
.model pmos_a pmos level=54 version=4.5 tnoimod=1 toxe=4.2e-9 vth0=-0.45 k1=0.55 k2=0.012 u0=0.0095 ua=8e-10 ub=9e-19 uc=-3e-11
+ vsat=1.1e5 a0=1.1 ags=0.2 keta=0.01 pclm=0.9 pdiblc1=0.2 pdiblc2=0.006 eta0=0.08 etab=-0.04 dsub=0.6 voff=-0.12 nfactor=1.4
+ rdsw=310 prwg=0.05 cgso=0.2n cgdo=0.2n cgsl=20p cgdl=20p cjs=1.2m cjsws=0.13n mjs=0.39 pbs=0.8 jss=8e-5 alpha0=1e-9 beta0=20
+ agidl=1e-10 gamma1=0.6 noia=5e40 ef=1.05 lint=8n wint=5n kt1=-0.25 ute=-1.1 lvth0=2e-3 wvth0=-1e-3
