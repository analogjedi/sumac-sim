# Sources of the corpus

The designs are not in this repository. Each one was cloned with
`git clone --depth 1` on 2026-12-23 into its own directory, named in the first
column, under the designs folder that `run.py --root` expects
(`ROOT/deps/sky130-designs/`). The license is the one in the repository's own
license file at that commit. Nothing downloaded was run.

One further repository was cloned and tried, then deleted with its results
because it has no license file.

| directory | URL | commit | license | used for |
|---|---|---|---|---|
| 2AMLogic_sky130-bandgap | https://github.com/2AMLogic/sky130-bandgap.git | 6fc351e06d8605945df178cab67fda1895fca0fb | Apache-2.0 | testbench |
| 2AMLogic_sky130-charge-pump | https://github.com/2AMLogic/sky130-charge-pump.git | 43b3c4a0469293a69673fb4127ec263bcce569be | Apache-2.0 | not used |
| 2AMLogic_sky130-comparator | https://github.com/2AMLogic/sky130-comparator.git | 5652dd200bd51177148085dfa4e49403c3f62ca5 | Apache-2.0 | testbench |
| 2AMLogic_sky130-ldo | https://github.com/2AMLogic/sky130-ldo.git | 6d9e0ed468533bbe2eafced2bd6422073f61f144 | Apache-2.0 | testbench |
| 2AMLogic_sky130-opamp | https://github.com/2AMLogic/sky130-opamp.git | 54d44a93599a86765993d6f371793a58a28c5d02 | Apache-2.0 | testbench |
| 2AMLogic_sky130-pll | https://github.com/2AMLogic/sky130-pll.git | 5f84532930415c28770ba02f7188a3b022e92d10 | Apache-2.0 | testbench |
| 2AMLogic_sky130-sar-adc | https://github.com/2AMLogic/sky130-sar-adc.git | c9079fe1a08c894f6a33934652b1af16e6cfa93a | Apache-2.0 | testbench |
| adankvitschal_sky130_ak_ip__cmos_vref | https://github.com/adankvitschal/sky130_ak_ip__cmos_vref.git | 7ed3b0da0dcfd8ceea0c82d9276bfe5624a2df5e | Apache-2.0 | not used |
| amine-belkacem_sky130-opamp-sizing-bench | https://github.com/amine-belkacem/sky130-opamp-sizing-bench.git | c9c316608623d18d0b7c5bb51e6a2e6b81ccfa38 | MIT | not used |
| ashokn414_apll_01v8_sky130 | https://github.com/ashokn414/apll_01v8_sky130.git | 49b8a7f20084759d964f2fb90aee54d36c771245 | Apache-2.0 | testbench |
| Charaan27_avsddcp_1v8_sky130 | https://github.com/Charaan27/avsddcp_1v8_sky130.git | 554b3c5fc4eef133ef05facf6561e5ef43d68806 | Apache-2.0 | testbench |
| chennakeshavadasa_Low-dropout-Voltage-Regulator-LDO-using-SKY130PDK | https://github.com/chennakeshavadasa/Low-dropout-Voltage-Regulator-LDO-using-SKY130PDK.git | e6aadd00cad1c1159174dc0d2c48a0de601c05e7 | MIT | not used |
| chennakeshavadasa_Miller-Compensated-Two-stage-OPAMP-using-SKY130PDK | https://github.com/chennakeshavadasa/Miller-Compensated-Two-stage-OPAMP-using-SKY130PDK.git | 4de4804d548c45fc3788993bf7306f043a2e9e0c | MIT | testbench |
| ChrisZonghaoLi_sky130_comparator_rl | https://github.com/ChrisZonghaoLi/sky130_comparator_rl.git | d406e08360c319c12e9563e2703f9a203f0b58a7 | Apache-2.0 | testbench |
| ChrisZonghaoLi_sky130_ldo_rl | https://github.com/ChrisZonghaoLi/sky130_ldo_rl.git | 95adf17fc59804000ef6dc901241f0d4c7c419a1 | Apache-2.0 | testbench |
| efabless_sky130_ef_ip__power_on_reset | https://github.com/efabless/sky130_ef_ip__power_on_reset.git | de7a9fd892ccb2a4f7c9e77c1ad66bd3f4821704 | Apache-2.0 | not used |
| ejfogleman_sky130_efx_ip__lvdig | https://github.com/ejfogleman/sky130_efx_ip__lvdig.git | 6807d30d27374478f0820e4747c0966d1796e83e | Apache-2.0 / MPL-2.0 | cells or include |
| ejfogleman_sky130_efx_ip__pll96 | https://github.com/ejfogleman/sky130_efx_ip__pll96.git | 8de58834c836ca0cd80bb06492cde8eb125d3de5 | Apache-2.0 / MPL-2.0 | testbench |
| google_skywater-pdk-libs-sky130_fd_sc_hd | https://github.com/google/skywater-pdk-libs-sky130_fd_sc_hd.git | ac7fb61f06e6470b94e8afdf7c25268f62fbd7b1 | Apache-2.0 | cells or include |
| google_skywater-pdk-libs-sky130_fd_sc_hvl | https://github.com/google/skywater-pdk-libs-sky130_fd_sc_hvl.git | 4fd4f858d16c558a6a488b200649e909bb4dd800 | Apache-2.0 | cells or include |
| HDX103_SKY130_PPL | https://github.com/HDX103/SKY130_PPL.git | f560c03f8ef91a6836756cb9ee951829708a4b23 | MIT | testbench |
| hishamelreedy_BandGapReference_sky130 | https://github.com/hishamelreedy/BandGapReference_sky130.git | e8e67f0a2db99cb7d50d68039f69239714ecd5e1 | MIT | testbench |
| JaumeBruguera_SKY__ADC-2497 | https://github.com/JaumeBruguera/SKY__ADC-2497.git | be8147fabb573f2ec5a548799d2ce84b61928f2f | Apache-2.0 | not used |
| johnkustin_bandgapReferenceCircuit | https://github.com/johnkustin/bandgapReferenceCircuit.git | 7f9bb8bf0318db0888ac9a0bc881b0f2f36ea06b | Apache-2.0 | testbench |
| kadomoto-lab_sky130_ip | https://github.com/kadomoto-lab/sky130_ip.git | 92acb45122dbd1a8b05b0b77963302e9c42244a6 | Apache-2.0 | not used |
| lhongyi-ai_sky130-sensor-readout | https://github.com/lhongyi-ai/sky130-sensor-readout.git | 2df95b8f0dcfd27f943b51676a66a210ec27504e | MIT | not used |
| lhrodovalho_sky130_rodovalho_ip__sbcs | https://github.com/lhrodovalho/sky130_rodovalho_ip__sbcs.git | 13b91b5f6abc465b053362096c8bfeba539390ae | GPL-3.0 | testbench |
| mole99_sky130_leo_ip__ota5t | https://github.com/mole99/sky130_leo_ip__ota5t.git | 7c2cd7a68db53ce5ba928d368c51bcd770df820c | Apache-2.0 | not used |
| mtfir_sky130-opamp | https://github.com/mtfir/sky130-opamp.git | a1926f30c16aa4d4d036d2a88d8e15141b39f2fd | MIT | not used |
| nilaymastaadmi_analog-pmic-sky130 | https://github.com/nilaymastaadmi/analog-pmic-sky130.git | 66a09ae0039bb3f2965a46426b9e657cf9294f5e | MIT | testbench |
| premiummayonnaise_ldo-sky130A-its | https://github.com/premiummayonnaise/ldo-sky130A-its.git | de5e0d085b859efd7a6520ad75b28b4e6f2dd979 | MIT | not used |
| QianLei31_OpenADC-Suite | https://github.com/QianLei31/OpenADC-Suite.git | 8ded6f3a9deee11bed1582100b17d3353c303130 | MIT | not used |
| rajinthanr_ttsky_opamp | https://github.com/rajinthanr/ttsky_opamp.git | ed131e245a3a90c55f17c12b8432fd84c90d7f71 | Apache-2.0 | not used |
| RTimothyEdwards_sky130_ef_ip__biasgen | https://github.com/RTimothyEdwards/sky130_ef_ip__biasgen.git | 9d1ceb5dbf2168599f9e55f1053c155cf05de829 | Apache-2.0 | testbench |
| RTimothyEdwards_sky130_ef_ip__rc_osc_500k | https://github.com/RTimothyEdwards/sky130_ef_ip__rc_osc_500k.git | 343f4481b2199efe4ddba48428c89fcf1029ae9a | Apache-2.0 | not used |
| SanskaarUndale21_sar10-cdac-sky130 | https://github.com/SanskaarUndale21/sar10-cdac-sky130.git | 88f57ad010ea1d8a1f4e9dab260b0e2f4c73910d | Apache-2.0 | not used |
| Shivasailanathan-helps_VSD-Bandgap-Workshop---Analog-design | https://github.com/Shivasailanathan-helps/VSD-Bandgap-Workshop---Analog-design.git | 0460b5419ad0535e5b0ebb136718e6152a51e883 | MIT | testbench |
| sonali298_sky130-analog-ldo-pmic | https://github.com/sonali298/sky130-analog-ldo-pmic.git | 52b83bd72418ad1d5ba6c4fa7fc9b87eb051fa76 | MIT | not used |
| Synertax_sky130-sar-adc10 | https://github.com/Synertax/sky130-sar-adc10.git | c552c95d17e55201464c3ff0ffa408afc514df1f | Apache-2.0 | not used |
| thomasfchrr_ldo-sky130 | https://github.com/thomasfchrr/ldo-sky130.git | 4e1f39f1d9eca848eafec5057bdf0ef461daf863 | Apache-2.0 | testbench |
| w32agobot_SKY130_LDO_foldedcascode | https://github.com/w32agobot/SKY130_LDO_foldedcascode.git | 434a058f900f9635f8e380b1af0d78f31841ab26 | Apache-2.0 | not used |
| w32agobot_SKY130_SAR-ADC | https://github.com/w32agobot/SKY130_SAR-ADC.git | 4ae586d7f2125ebc84be04b9db950dde013463f4 | Apache-2.0 | testbench |
