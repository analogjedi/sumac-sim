# Sources of the corpus

The designs are not in this repository. Each one was cloned with
`git clone --depth 1` into its own directory, named in the first column, under
the designs folder that `run.py --root` expects. The license is the one in the
repository's own license file at that commit. Nothing downloaded was run.

## SkyWater 130: `ROOT/deps/sky130-designs/`

Cloned on 2026-12-23. One further repository was cloned and tried, then deleted
with its results because it has no license file.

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

## GF180MCU: `ROOT/deps/gf180mcu/designs/`

Cloned on 2026-12-25, without submodules, and only the netlists, drawings, read-me
and license files of each. Fifteen further repositories were listed and deleted
because they have no license file.

The foundry's repository of models holds no standard cells. Eight testbenches
need those with seven tracks, and take the copy in `EngGhaith_The-Silent-Owl-GF180MCU-WB-LNA`.

| directory | URL | commit | license | used for |
|---|---|---|---|---|
| 2AMLogic_gf180-bandgap | https://github.com/2AMLogic/gf180-bandgap.git | afd432d726d071fa554d7725bd711940767360d8 | Apache-2.0 | testbench |
| 2AMLogic_gf180-charge-pump | https://github.com/2AMLogic/gf180-charge-pump.git | e20bcf6a76227ab1061f0d5f72b5240f029c73e7 | Apache-2.0 | testbench |
| 2AMLogic_gf180-comparator | https://github.com/2AMLogic/gf180-comparator.git | 2bcf4d9aad984f7c72ffcd12025f45ace30afff7 | Apache-2.0 | testbench |
| 2AMLogic_gf180-current-adc | https://github.com/2AMLogic/gf180-current-adc.git | bc6cafb431018936033ff6119b13e3539f7f8af2 | Apache-2.0 | not used |
| 2AMLogic_gf180-current-dac | https://github.com/2AMLogic/gf180-current-dac.git | e6bd2f399f5ce89f4769e8cb491cdf0421a84774 | Apache-2.0 | testbench |
| 2AMLogic_gf180-ldo | https://github.com/2AMLogic/gf180-ldo.git | e9cc25b4a6f9de70da26966c3c0dde2dd5a848f3 | Apache-2.0 | testbench |
| 2AMLogic_gf180-opamp | https://github.com/2AMLogic/gf180-opamp.git | 1d7fda842278f6cde7bf5bb701b37f34b51d26f6 | Apache-2.0 | testbench |
| 2AMLogic_gf180-oscillator | https://github.com/2AMLogic/gf180-oscillator.git | f3055b9a5a7e5a162cf6307b3512bb081637944a | Apache-2.0 | testbench |
| 2AMLogic_gf180-pll | https://github.com/2AMLogic/gf180-pll.git | 4b7736e3a978fc7ac13ca9e7de92eb9d6e7adf4f | Apache-2.0 | testbench |
| 2AMLogic_gf180-rcosc | https://github.com/2AMLogic/gf180-rcosc.git | eae150405ad65219e9337be040569c0496735e92 | Apache-2.0 | testbench |
| 2AMLogic_gf180-sar-adc | https://github.com/2AMLogic/gf180-sar-adc.git | 327e2cbd2fcc45023857a68ba58be6f1fade2e11 | Apache-2.0 | testbench |
| 2AMLogic_gf180-sigma-delta-adc | https://github.com/2AMLogic/gf180-sigma-delta-adc.git | f12416985e4fd0708dc92a46728c33a463eef528 | Apache-2.0 | testbench |
| 2AMLogic_gf180-sram | https://github.com/2AMLogic/gf180-sram.git | 0e7c912fad9d583fb5eec68894837ee7678ba695 | Apache-2.0 | testbench |
| 2AMLogic_gf180-temp-por | https://github.com/2AMLogic/gf180-temp-por.git | c73032d8c7bc14824cec66bdcdc218040d913702 | Apache-2.0 | testbench |
| AdrianSPratama_SSCS-Chipaton-2025_ChipiChapa | https://github.com/AdrianSPratama/SSCS-Chipaton-2025_ChipiChapa.git | 630e7867cea98b29c0c4b381e06cc5e23f47beb2 | GPL-3.0 | not used |
| agurlask_sample-ota_gf180mcuD | https://github.com/agurlask/sample-ota_gf180mcuD.git | d1f492619d5d8f034aa4776227cd323c0ea79fa4 | Apache-2.0 | testbench |
| algofoogle_ttgf0p3-algofoogle-analog | https://github.com/algofoogle/ttgf0p3-algofoogle-analog.git | 9487175b4bb4534759ca5778a43b44f94f0ee698 | Apache-2.0 | testbench |
| AndrewwChon_PLL_MOSbius | https://github.com/AndrewwChon/PLL_MOSbius.git | 76b0660e66a590f8ed2dfb4340336d99e7d913fc | MIT | testbench |
| atuchiya_sscs-chipathon2023 | https://github.com/atuchiya/sscs-chipathon2023.git | b431934983ff4c450398ff37616b1599cd3b1159 | Apache-2.0 | not used |
| AvalonSemiconductors_gf180mcu_as_sc_mcu7t3v3 | https://github.com/AvalonSemiconductors/gf180mcu_as_sc_mcu7t3v3.git | 4f50a39230d8ccbfa518db092690688b48240a5d | Apache-2.0 | testbench |
| baal86_ttgf-analog-openschnapp | https://github.com/baal86/ttgf-analog-openschnapp.git | 386c40ca2dfc49b7ad5ba36a035a24e180d2b0df | Apache-2.0 | not used |
| christoph-weiser_gf180mcu_cw_ip_vref | https://github.com/christoph-weiser/gf180mcu_cw_ip_vref.git | c408a99e7a7f54de128a5ba0d2eb8ed89b720e56 | Apache-2.0 | not used |
| ChrisZonghaoLi_gm_id_gf180mcu | https://github.com/ChrisZonghaoLi/gm_id_gf180mcu.git | 99538878aab1723ce6b2a001140abd533c95ceab | Apache-2.0 | not used |
| d-manigandan_parseval_gf180_pico26 | https://github.com/d-manigandan/parseval_gf180_pico26.git | 8ccf47f849913e9bdac7a100e27a96c0b7e8770c | MIT | not used |
| d-stprix_ttgf-sar6-adc | https://github.com/d-stprix/ttgf-sar6-adc.git | dfa99174dff25a28c50b207a4d6afe768280538e | Apache-2.0 | not used |
| Detronyx-labs_gf180_compact_3v3_io | https://github.com/Detronyx-labs/gf180_compact_3v3_io.git | f44c13eca932d654beebfd2e9983d920f7a66acc | Apache-2.0 | not used |
| ecslewis_ttgf-ece298-analog-op-amp | https://github.com/ecslewis/ttgf-ece298-analog-op-amp.git | 6cf11889a7d67c1d0a31702d1fd44a3fe33d0cdb | Apache-2.0 | not used |
| egorxe_gf180_efuse_compiler | https://github.com/egorxe/gf180_efuse_compiler.git | e77f729373f28eda5d370d66764e81c3b109c31a | Apache-2.0 | not used |
| elnaggar_Open-Silicon-10-Bit-SAR-ADC | https://github.com/elnaggar/Open-Silicon-10-Bit-SAR-ADC.git | 9e45ba2648e5610daedebcf3040a7fbf229115bf | MIT | not used |
| EngGhaith_The-Silent-Owl-GF180MCU-WB-LNA | https://github.com/EngGhaith/The-Silent-Owl-GF180MCU-WB-LNA.git | a88c652121c14ca228fdbdad47c319e49bac7e22 | Apache-2.0 | testbench, cells |
| gojimmypi_ttgf0p3-analog-UART-FSM-TRNG-Lab | https://github.com/gojimmypi/ttgf0p3-analog-UART-FSM-TRNG-Lab.git | 3f7c4a51fe62e0f50f0206838938026e3a5d9cc2 | Apache-2.0 | not used |
| google_globalfoundries-pdk-ip-gf180mcu_fd_ip_sram | https://github.com/google/globalfoundries-pdk-ip-gf180mcu_fd_ip_sram.git | 9c411928870ce15226228fa52ddb6ecc0ea4ffbe | Apache-2.0 | not used |
| google_globalfoundries-pdk-libs-gf180mcu_fd_sc_mcu7t5v0 | https://github.com/google/globalfoundries-pdk-libs-gf180mcu_fd_sc_mcu7t5v0.git | 43beb45e4d323a76239de436db2df6732e9a689b | Apache-2.0 | not used |
| hal000h_tiny-tapeout-gf180mcu-analog-accelerator | https://github.com/hal000h/tiny-tapeout-gf180mcu-analog-accelerator.git | b402e8e21ab061f8eaf43ea1cb9081c85079ad2f | Apache-2.0 | testbench |
| IA-Workshop_tt-chua-analog-gf180 | https://github.com/IA-Workshop/tt-chua-analog-gf180.git | 205a3878328101b2d10d562e722ff6f8197b3e74 | Apache-2.0 | not used |
| iic-jku_gf180mcu-jku-atbs-adc | https://github.com/iic-jku/gf180mcu-jku-atbs-adc.git | f9c76ab8f1523cbbf8cee79e805d7617d35ce3bc | Apache-2.0 | not used |
| iic-jku_gf180mcu-jku-projects | https://github.com/iic-jku/gf180mcu-jku-projects.git | cc726ba054bcbddad4ac27bf33f2f9bae6aef031 | Apache-2.0 | not used |
| ishi-kai_ISHI-KAI_Multiple_Projects_WaferSapce-GF180-2 | https://github.com/ishi-kai/ISHI-KAI_Multiple_Projects_WaferSapce-GF180-2.git | 1a0be37edb4bc61b284135d3fd1d93bf9fba23bf | Apache-2.0 | not used |
| JasonDim_ttgf26c-duth-zerva-comparator-7t | https://github.com/JasonDim/ttgf26c-duth-zerva-comparator-7t.git | 04e2e7d479f6edc1942d5698a99ca3b736da2436 | Apache-2.0 | testbench |
| jonahsaunders_gf180mcu_jonah_saunders_ip__bandgap | https://github.com/jonahsaunders/gf180mcu_jonah_saunders_ip__bandgap.git | 1ca83aab8f73ae0d661eb730c394a03c368d213c | Apache-2.0 | testbench |
| JorgeMarinN_3LFCC_AC3E | https://github.com/JorgeMarinN/3LFCC_AC3E.git | 9d8286eb1b74fd1e224eac6ec46bfa9a07ea33d4 | Apache-2.0 | not used |
| JorgeMarinN_SSCS-Chipathon-2025_AC3E-Chile-team | https://github.com/JorgeMarinN/SSCS-Chipathon-2025_AC3E-Chile-team.git | da0855f307c6eb6a3f9f7b617d9c184bdf74d52f | Apache-2.0 | testbench |
| lakshmikiyer_SSCS_CHIPATHON_2026_CRYPTOACCEL | https://github.com/lakshmikiyer/SSCS_CHIPATHON_2026_CRYPTOACCEL.git | 3f09358678e188e918d719ede8bc00bbebe3f547 | MIT | not used |
| lhrodovalho_gf180mcu_rodovalho_ip__lpopamp | https://github.com/lhrodovalho/gf180mcu_rodovalho_ip__lpopamp.git | 39f39282c7f1703ae4442849b5af6e2e860cdc33 | MIT | testbench |
| madhavgulati277_SSCS-Chipathon-Track-C-MOSbius | https://github.com/madhavgulati277/SSCS-Chipathon-Track-C-MOSbius.git | 2d6766cc5209b2dadaf2241e471af82a001d9c57 | Apache-2.0 | testbench |
| matthewychen_GF180-PLL | https://github.com/matthewychen/GF180-PLL.git | 16a8528ebdb4fa532a164e6e1761dade329a074a | Apache-2.0 | testbench |
| mthudaa_sscs-chipathon2025-LNA | https://github.com/mthudaa/sscs-chipathon2025-LNA.git | 222c401b2b9d02adf947a89baee6142d1661ea86 | MIT | not used |
| nurirfansyah_ttgf26-irfansyah-analog | https://github.com/nurirfansyah/ttgf26-irfansyah-analog.git | ccc83e76fd08b732f00eec7b5cce44c19a4864bd | Apache-2.0 | not used |
| pangavhanehreeshi_EEG-FrontEnd-Developement | https://github.com/pangavhanehreeshi/EEG-FrontEnd-Developement.git | 0d4cbad0e77e6b1ba41d7f7dcf8821575bbe8b15 | Apache-2.0 | not used |
| pcider_tt-pump-efuse | https://github.com/pcider/tt-pump-efuse.git | 59d093a0ff78f6fc0268fe40cf143fd64a664adc | Apache-2.0 | not used |
| Prathik28_gf180-opamp-autosizer | https://github.com/Prathik28/gf180-opamp-autosizer.git | 8292cdd6a872cd6dce2597610d986216bcbdea56 | Apache-2.0 | testbench |
| Prathik28_sar-adc-4bit-gf180 | https://github.com/Prathik28/sar-adc-4bit-gf180.git | ea1eafe51159d35267797fa5d470d1fbf0418839 | Apache-2.0 | testbench |
| proppy_chipathon26-megabytebeat | https://github.com/proppy/chipathon26-megabytebeat.git | 31265080269a73461b7bd502c80a6c63d9b86e8e | Apache-2.0 | not used |
| RajmohanSriram_ldo-warmstart-bo | https://github.com/RajmohanSriram/ldo-warmstart-bo.git | 0590e46b9fe8e3dbc057c93648a23a1a1da5616c | MIT | not used |
| rohanverma94_tt-gf-ladder_vcf | https://github.com/rohanverma94/tt-gf-ladder_vcf.git | e4dcd5b5ea37e557d01c339f1e2d16fc9a91b797 | Apache-2.0 | not used |
| RTimothyEdwards_gf180mcu_ocd_chipalooza | https://github.com/RTimothyEdwards/gf180mcu_ocd_chipalooza.git | 521f53d8e8cb1b22f3beccbf49479959d2d3f790 | Apache-2.0 | not used |
| RTimothyEdwards_gf180mcu_ocd_ip__analog_switches | https://github.com/RTimothyEdwards/gf180mcu_ocd_ip__analog_switches.git | c21d8c0fdd0ee3ca42f8cd496a55ed5afc3d88d1 | Apache-2.0 | not used |
| RTimothyEdwards_gf180mcu_ocd_ip__biasgen | https://github.com/RTimothyEdwards/gf180mcu_ocd_ip__biasgen.git | 96a93f811a10c0b63111a5bd862e3173300802d4 | Apache-2.0 | not used |
| RTimothyEdwards_gf180mcu_ocd_ip__por | https://github.com/RTimothyEdwards/gf180mcu_ocd_ip__por.git | a6f16be7c509820f2bd50f7ac517edb58cf8a3f2 | Apache-2.0 | not used |
| RTimothyEdwards_gf180mcu_ocd_ip_sram | https://github.com/RTimothyEdwards/gf180mcu_ocd_ip_sram.git | f8f374dea28820e217fedb14a0c8e5897416587e | Apache-2.0 | not used |
| RTimothyEdwards_gf180mcu_ocd_sc_rt12t3v3 | https://github.com/RTimothyEdwards/gf180mcu_ocd_sc_rt12t3v3.git | a2f3fb61f7fada1f2000db5b9611b610314b1fda | Apache-2.0 | not used |
| sellicott_gf180-sellicott-VCO | https://github.com/sellicott/gf180-sellicott-VCO.git | 836b13ec79e09ef8d4f37babbc74b14dc35dfd47 | Apache-2.0 | not used |
| sellicott_ttgf26c-digital-clock | https://github.com/sellicott/ttgf26c-digital-clock.git | 589eec1a4fcc12487c999ac92e153c310141465a | Apache-2.0 | not used |
| senturk-mert_data-converters | https://github.com/senturk-mert/data-converters.git | c3e059968d35ff42f6594f53218e0d972ce0ca5e | Apache-2.0 | not used |
| sscs-ose_sscs-chipathon-2024 | https://github.com/sscs-ose/sscs-chipathon-2024.git | 943daf6da47812fff339e6dcdbcc56cb203f2593 | Apache-2.0 | testbench |
| sscs-ose_sscs-chipathon-2025 | https://github.com/sscs-ose/sscs-chipathon-2025.git | 589e2fbba00514411a6194e9e1e1889ea324882e | Apache-2.0 | not used |
| sscs-ose_sscs-chipathon-2026 | https://github.com/sscs-ose/sscs-chipathon-2026.git | daf9b570a457db888d993fcb45cbe95e4b2ecde7 | Apache-2.0 | not used |
| Tomprus00_ttgf-flash-adc-3b | https://github.com/Tomprus00/ttgf-flash-adc-3b.git | 5163160e48d936fb807470ecb18becd1f7615f2d | Apache-2.0 | testbench |
| valrek-sol_analog-perceptron-gf180mcu | https://github.com/valrek-sol/analog-perceptron-gf180mcu.git | b945c71f3e17883eb173d6048969f9b47d4568e1 | Apache-2.0 | testbench |
| xiaohangguo_tcas-i-2022-599-bulk-driven-ldo | https://github.com/xiaohangguo/tcas-i-2022-599-bulk-driven-ldo.git | 7af9b872ca4ea237978337f81b9f52f4d5cb44ca | Apache-2.0 | testbench |
| yutaka-kotani-stj_2026_sscs_gf180 | https://github.com/yutaka-kotani-stj/2026_sscs_gf180.git | d2c334c987451415e0af8b0a8a77cd72be25d100 | MIT | testbench |
