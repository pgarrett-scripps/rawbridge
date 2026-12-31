//! Reads public PRIDE RAW files and checks values taken from the oracle's conversion of the same
//! files (pwiz msconvert 3.0.26121, the parity harness's docker image).
//!
//! The files are too large to commit and a RAW file cannot be sliced, so these tests are ignored
//! by default and look for each file under `~/Data/public/rawbridge/thermo/<accession>/`
//! (override the directory with `RAWBRIDGE_PUBLIC_THERMO`). Fetch them from PRIDE (licence CC0,
//! the PRIDE default) with the URLs below, check the SHA-256, then run
//! `cargo test -p rawbridge --features thermo-msconvert --test thermo_public_data -- --ignored`. A missing file fails.
//!
//! | Accession | File | Size | SHA-256 |
//! | --- | --- | --- | --- |
//! | PXD016766 | dq_00096_11cell_90min_sps_A3.raw | 203822033 | 7b24441bf351bd92ccdcd1f051071bd13d61370f85702327c26bf25f6c8cda59 |
//! | PXD070496 | 02309a_GB9-TUM_mod_pY_21_01_01-ETD-1h-R1.raw | 319831298 | c036a80bd93ff34780dae0c31a1d25675f10b88112baf7696835ab4c14fe2802 |
//! | PXD003558 | SILAC_1.raw | 250154388 | d4de8117e5c86bdaf13bc1dcd72d991683f2fe95cd5a080b3f69f8b454b14382 |
//! | PXD066444 | NB_Q_06_tSIM1.raw | 70977980 | e8282429df7fe6ade5b4e7c8bc6736cd3b31a353b5f7b29160f69f235fe96d4d |
//! | PXD066683 | 240612_HA_64.raw | 275086761 | 1d6274ccd018fe4404792a7f2eac1aee0a969af3d482c84f3d59c92f7353bb42 |
//! | PXD021708 | PXP0641_pax8xlink_preomics_plusDNA_BLU3_2018_0093.raw | 627493928 | 851730f22b8bf412efe419f1bafde3b8f7456eed57f1b32b07e880101a549680 |
//! | PXD022452 | 16-1103_Govorun_PGC_M_6_b_ORBI1968.raw | 271162861 | e0e59f289f57984fa85c6a8e45a9eccb82745ab0e9c9dd8168274a28619eca4d |
//! | MSV000096510 | 20220301_OK_75_OK2_50_29_1_neg.raw | 36898341 | c4079f99ff6030e33ddb3fbc543e4d2efd3f63b97d663fc418e2c3d4220285e2 |
//! | PXD015669 | QEHF1_09763_JB.raw | 41680407 | 30e7672320b7c2a1fda487aa6b397f2c32f3633f015415f487e3bb20b65d4f9a |
//! | PXD067389 | 01_TK_THP-1_pool_ADPr_EThcD_mz400-900_CV-85.raw | 145580190 | e33b239cbc47a50df033ee7f4d698f518c5b6dfe3a12c3cdbf49c2fba0a4b757 |
//! | PXD055586 | 01_TK_THP-1_ADPr_inSource_26V.raw | 448266207 | fe03b217f55b6eec58e9cf7114390a8cf5619b9f3368b658575a5f898c7b78ff |
//! | MSV000098360 | 60010_SJ_co-culture_06_frac_f06_FAIMS_19May22_Merry_WBEH-2-04-02.raw | 1045768213 | f006005dc0111934c6bdad6bc990d8dd33187b9bd208bf7648e9f003a1774200 |
//! | PXD072595 | 110724_Plasma_treated_sample_CalCurve_CalH_R02.raw | 12526356 | e63f7bfab01199e293461c46d97c1785d0ab863ad14f44892b79f3a13e328e01 |
//! | PXD064022 | 122323_HbMu_MRM_Assay_Test_B3.raw | 22907117 | e80704c312c0f8c5d1ae94a7b02e949732ced9c205ece7452c6c876ca3b91572 |
//! | PXD020246 | joh_wt2_3-1.RAW | 12236515 | 42b13530d08c483a218db6ea26868a799c31bb2c8b04cc0fa41c52d9237ef5d9 |
//! | MSV000100659 | 190317_796_107_tSIM-GM-Cells-15N-Neg_01.raw | 8012130 | f417a503c0e3e6dcdfec49bf17002f7cfa0c851a18342073ea621b7bd0e09cda |
//! | PXD029089 | ACE_0298_JP01.raw | 108795908 | a8d2f977e411110d7a1f431f3f6a8da19eed7339a673fedaf4fe84fc5a49a592 |
//! | PXD081612 | 25-1010_DI_uPAC50_M9_FAIMS-35-50_DDA120k_Embryo_1E__60min_R1_ORBIA2323.raw | 595416420 | 96856828611375042a2ed590d599829d67f7eb93733778f72fab299b73b428a8 |
//! | PXD000874 | 050802_VanEykJ_ShewngS_MF01.RAW | 22820302 | b2f1b5e76ed97761f08f82d01f49906ab2e76628884182beaf984d622f801926 |
//! | MSV000092002 | IL22-Fc SA8 DIA-PTCR.raw | 6492842 | 1b6909fa88c239226608f14147ec00e654058f0ebf261eeb0309154617f3077f |
//! | MTBLS5657 | 20200612_01_Neg_DOPAEx2_ZH04.RAW | 5902616 | 83b38b0523361a6babcc21bcb2c112250aecd3a3a56fce5ab7f7b3f56a36bf42 |
//! | MTBLS717 | 1 V433+22,5 neg_040419_Recal.raw | 936456 | b72879f6d192976f715433483c382217b262933b3f49370355941e7c18d9b309 |
//! | MTBLS10098 | 174 ab0583_ftms neg 310317_Recal.raw | 620182 | 41c0a0744888349ed7fe9d628625747ebc955c68edb2c9e1f4d54484aaf5007a |
//! | MTBLS1138 | Cer 16657-7-061715-3_1_Recal.raw | 19491853 | 4738a7b120b2a9524b4ac8d1bf9b11cefcae354632b3fc83bcca90bc821935e6 |
//! | PXD057351 | WT_R1.raw | 7276198 | ba1ba8abf3cc3990f9f4ff14a611dac79481e3d5cdbf9ee506ed61ba1dd4a977 |
//! | PXD054661 | tgd1_400ng_R3.raw | 7418496 | 97b414c4624ecb60da3949100fb34714e6b36b84ca157cfeb1037fd2df97c6f3 |
//! | PXD052260 | L0190_T1LR-A.raw | 11883324 | 905522705c3cc8b4166c0ad0dd4256879d8b41a652f7f71d663f2ada1c56edfe |
//! | PXD022314 | I_Silbern_271220017_aSyn15N_Dilutions_13-1.raw | 3279444 | 81de0149cf95a81f5a6f13c30cba962c647b7996f8ffd0874455443d7d2a4b75 |
//! | MSV000102883 | Patisiran_modsense_Ms2_4-_UVPD1p3mJ.raw | 1520319 | 3d145483e39cdda782ea29cfa15eff444ac150fc543875d01743535def230f3a |
//! | MSV000095009 | aLac-333-1_red_1-122p16_8-25fp_CID-PTCR25_120-30_31Jan23_181.raw | 121816801 | 79e01e4186805025847be9c9634108e8bf958a9f8e0f16a48cc098de0009ba80 |
//! | MSV000092002 | IL22-Fc SA15 DIA-PTCR.raw | 9410883 | 59add45373b267e2fa8f0a2b3d3665f4b029227f4a04286bcb0930b212c4591b |
//! | PXD025884 | 20200511_L_MaD_C4_P1_TCEP_IAA_UVPD30_1012_01.raw | 61431594 | eb09aae2730f4bf24eb5686787e7d2a3971cee913971f99e50addd315ac7455a |
//! | PXD043713 | LD_210827_Phosphopeptide_UVPD_pc_300.raw | 81519002 | 8d8d431781d283e2717ade2f727814e1d63c8f7404f3a61113aec25a8d34c4b4 |
//! | PXD041914 | Day_0_rep_3.RAW | 9622524 | 3d599f607b28a1ca63e19efd61c858f86f9e09f8f4ad27e6cfefa5b7ff711739 |
//! | PXD011263 | 170207_P3_TSQ_SK_MLL_GluC_BR1_t1-2.raw | 7012702 | 198a9f263f9e99e7c8ec4f652c6871448b3c8dc55021a60eb5aa1316f704f805 |
//! | PXD014272 | 190307_PM2_TSQ_MA_ME_yodF_CTR_01.raw | 2871846 | 0e9bd7d8da3aa87e54ee106866eca281a46f4601c7a05bf10a942db20e70062c |
//! | PXD008606 | 170103_01FMspik_SRM_03.raw | 30624813 | f91f704a01c5dc437ccca4e7c9b0bfdcd108f09fb5a5c2b6e1e2535ef24ff4f7 |
//! | PXD036704 | Control7_PermNGlycans_MRM_05192021.raw | 6999528 | a276bf08ec9bf80360537bab5b2ba18c4af6c775e3305040b9efa0b62acaa5ed |
//! | PXD036704 | Control10_PermNGlycans_MRM_05192021.raw | 6999610 | dc38fb64b88ff6a86a2ac7c547f37dd9d64dbf4f24fefce0d66bac62452db38e |
//! | PXD006054 | 20160219_jws774_16-459_35315004_WT-1.raw | 11489187 | 1ccb914e66e6ed7289315dc76a3a0a482ee7a72eaa8739f39b75f797b1450800 |
//! | PXD020246 | iota_sp_gr_1-1.RAW | 12243100 | 4c31378e180986002eefbec6d7e0b651d3db94b0b250038c987bd0e31bb0d741 |
//! | PXD059393 | 122723_FactorXIII_Plasma_SIS_300fmol_Plasma63.raw | 11493430 | 18f58b91934d2aefb9cef50c2dd3e344477673b7a3f2616cba05370bce6b7ee2 |
//! | PXD024448 | 20180614_Hypo_dep_04_R1.raw | 4796764 | 589808bb1572f3fac202a42d0c8f1c62f948d065bcbcf0b0760942f30e21201d |
//! | PXD019525 | TQ1682_RAIZ_CS_PEN_BIO3_2.raw | 3868120 | 0c093340a600f3b9b4d5e5796c61d0f0011cf6b2dad2e0cfe0b4a91e01c677b1 |
//! | PXD017262 | Kr_C1_9B.raw | 4226230 | f5bc9f0ee23c569e76ea38c5d30fe71598b829281da952681a719da72e62d2b5 |
//! | GPST000122 | NGlycans_Serum_Fetuin_File1.raw (GlycoPOST) | 28102388 | ea19fe225a38e370f63dcdc7bba4d551706d61f06ec98dc2edc6b8334d7ab819 |
//! | PXD000016 | CHOI_150c.RAW | 16690890 | 50045da38bedb66edd041565d6d575fdf4d827c3b167a1241f8eb77e1064fc76 |
//! | PXD000023 | Jason_EHEC_Intracellular_ITRAQ_01_25.RAW | 17512456 | bf698167f713215d1a2f6705b8ec7e50ca76e649ca180c2710f15d195f91b4e4 |
//! | PXD000117 | 1709wb9svo5_20exl.RAW | 27344805 | 0838e89be6e369849feb4d842c38f237045a576253d902f91b3052f299575142 |
//! | PXD000129 | Dredd_2h_N_1_G091212_0933_c_ymv.RAW | 8649382 | 0446ba8d905159b3874424aabc14e0a50dbb29b5c4ad0b0ce551da872a99e06d |
//! | PXD000238 | Batch2_BS88112Cancerr1-11.RAW | 48679243 | cf7b0543bebfd9fd542831a5b7ec9530f9dcf4e373eb12291a0bf72020d03bda |
//! | PXD000268 | 110907_DML2_25.RAW | 34533886 | 702a2024861283185b288bb5a99964c2e71607f60ccf7894a81351b26540a720 |
//! | PXD000297 | 2DE_2DE_10-2D.raw | 14696049 | 232008709ede756a21cc8f4d907f4577abea4fb2f4deffbcccf0aee656def17e |
//! | PXD000341 | B0101213_012.RAW | 30110716 | 2eca8936ccef5d9dd2e1b27cd401a712f762fe0441bba38184d81349baa2d74e |
//! | PXD000393 | SBEP_YSTB_011_09_20Apr10_Sphinx_10-01-08.raw | 27069533 | 1d99a76fe35733cddfdc631bd43c1d9a1c1dbcb748e81721347f03ef05545619 |
//! | PXD000417 | Sato27_080404005149.RAW | 28163703 | 10d395de5256d73a97e03c5b35044f87216b26cc49daf84d19ed8bdde3a91766 |
//! | PXD000593 | 23103.RAW | 26484886 | 608d84b7f2d176963b4b592fbf9cfa6bd7e2360f2fb049a9974d689a4bec564a |
//! | PXD000689 | 6.RAW | 19583788 | e1de31ed84db627a85030d049186916fd20e13f995ea017f33ad6d66ad76c78c |
//! | PXD000730 | 20071023_KcNuc_Subfr_4_41_43.RAW | 67342460 | b32c524c3f6135b437fd226c2f6bbbda423c547a0a0593118710d7773c46077d |
//! | PXD000763 | 1-7.RAW | 22103636 | d543fb4efa88c22882304bd7bc00ed2a381a13f7e15f145cfbf160ccfbd24da5 |
//! | PXD001020 | C4_02.RAW | 30594897 | 196db9f7a4a17952075f38f22daa89abce3b1ddd9709c2c6f22f5a18d4adfbbe |
//! | PXD001101 | Harrys_20101126_H3255_3SILAC_Erlotinib_f04.RAW | 24792997 | 993394f82c9273532cb0e167307cd84f363ef1b9469dd91135f7a7fbeefedecf |
//! | PXD001156 | Tackett_072010_12.RAW | 17830507 | b3fefc494d48c4c261321f37fef861a92caa724f95db1019fa7d9c33721f0e52 |
//! | PXD001191 | Exp3_FLAG_MKRN1-MG132_IP590.RAW | 67280986 | b32d815ca72b4922ad2253e2d6e511e14b8cf4cb62b23bf0c1c6b676a3a3fe89 |
//! | PXD001383 | 35656.RAW | 22160355 | cbeb53055f2799623ba0acc31f34e18074441e27c405c0b0997e52e467749674 |
//! | PXD000212 | 24797.RAW | 22107134 | ef742d2ae87a9730979ef92220536345a519682f520aa935430a00cff05a86de |
//! | PXD000594 | ingel_5.RAW | 11215638 | 7298a9cde89213e62674b27e0a77557ebba02bf43790c34d085c1759af225419 |
//! | PXD000967 | EH_212216_TN1_MP_11.RAW | 19617153 | 265f54e5e7ce43e0e4283cc306e69d7496362f59456bd532d62d811d6cf58340 |
//! | PXD001199 | PJ_C_DnaA_Ctr_8.RAW | 17568317 | e1f7cec0fb0a85c73559764a94fac566de14fec7911b06aa5e3340b0a394280f |
//! | PXD001340 | 033010Rlr1mycIIrTopBandp48po4chymo.RAW | 43329952 | bdf12fc1628fb7bb98483f357dece6ea3b98f729f969fd90f0a3032ae8859d1a |
//! | PXD001353 | Sample8_AspN.RAW | 19839584 | 342aada7c8fa0ce3f8be87c9f7ade7cb55f7066bfb2757e120d9226087f21c9b |
//! | PXD000312 | Elution_rest_a9.RAW | 36332290 | c3941d9bb84974b35ddba36135f352e1ca369af9d7c10c4025a8d8f130cbb0b8 |
//! | PXD000312 | Elution_rest_a3.RAW | 36695182 | affd2691fb30059042dd827b6a5e1e976080ad7f3919943bdc5c26242677384d |
//! | PXD000192 | 10.23.11TrypDig2_ETD.RAW | 111478861 | 20d2600194529d360d5cd6f13d48fdace85a4bdda189fc7a6e2a78354837e81e |
//! | PXD000474 | 110712_15_phospho_10ETDFT_110min.raw | 218223233 | 339761269a9ddf98b5f6b56beb4b1e5671ac1d5feed8811e308f31cf08f58483 |
//! | PXD006767 | EFM7_lysargiNase_ETD_22032016.raw | 117596940 | b4faf4c75c7ff6d7f6941a2a026a92cab4202d7de60ab4b1b9460cb34f40e96c |
//! | PXD066701 | CW0710_OldFAIMS_500pg__RA8_rep2_ch2_DIA200pg.raw | 585494345 | 208f25a9b19d7d57e606b0eabcade2650fa282ee7a13009760b2fbf173923fb6 |
//! | PXD000187 | AV_120522_Bin4_10.raw | 18581684 | 85e8f780f7445626bf46a37525f76592f8717de2e65333120c5d2b1267a40dbd |
//! | PXD000233 | sample31.RAW | 10971129 | 492b57bf12a72b78a58706405895cb2c5eeb4c006936a0d2ff3174fc81bf2012 |
//! | MSV000081157 | 20151117-GAS_24m_Tm_G2_F25-1_ECD_1.8_35ms_iso_862_width_6_FT_res100k_wsim_700-1200mz_1020scans.raw | 2570950 | 26ab7c0d57e35d5e75fc98a6d09a3e2e6b8d9c7d233b8f8ee0bccb0dfe926bae |
//! | MSV000081157 | 20151208_GAS_G3_6m_F9-2_ECD_4e_60ms_iso_930_3w_FT_res100K_750-1200mz_687scans.raw | 3088726 | 93fc95f1e9892a08cc92b36e2e9f884f6fa815efe94f9d63a09b0ef8cb86dd11 |
//! | MSV000081157 | 20160204_GAS_SOL_Tm_ECD_3.2e_20ms_iso_784.0_FT_res200K_318X10scans.raw | 5592116 | ee02bc3971e71f4df0de23bbbb081ef205ca5531dcb2768d8b46d2d3801dc58c |
//! | MSV000100578 | 08202025_NEB_IST30_30S_iso14-19k_HCDce2_IT50_R100k_TG0.7_IRMPD35%20ms_1.RAW | 311875 | 487657f6b713b1b569bd69362a573f1cc21edba2cbda6c4fd51a27a97e5b5bc4 |
//! | MSV000100578 | 08202025_NEB_IST30_50S_iso19-23k_HCDce2_IT50_R100k_TG0.7_IRMPD35%20ms_1.RAW | 522167 | 2a1af56333d8b30c40b9a62e5755b6f5defdd3600fa54476b04e7c477c30e94a |
//! | MSV000100579 | 07312025_Ecoli-1.3OD_IST30_30S_iso14-19k_HCDce5_IT25_100k_TG0.7_IRMPD25%40ms_5.RAW | 166391 | 1e10b14eaa7ec3cfafd17d34910c5d2f7c93ea58f2cfeb041b0bda2db1d6a8d6 |
//! | MTBLS3415 | arunJ_20210318_o24433_neg_AIF_SOP4_Kar2_1.raw | 246491124 | 8770c79fffefb1159a6c155a307bc10d97e4df1acbb9f3a5907196ab8b4ee959 |
//! | MTBLS4938 | 1[Pool1]n-aif_Neg.raw | 361991970 | 473cc9e7b8a45452eee8bfb049166fc229f59b221f86300a0658869562dcb34d |
//! | Panorama-1795 | 27042023_SP_T52L1_RT0A_P1.raw | 40331006 | e4f71fe8d6cedfb20fe1d25e1a17eab6f3a9a4591d09a646e5f19d4f669b5a25 |
//! | Panorama-2233 | 230905TS-03.raw | 1328324 | 9f11e85205b3c232a1950303d943132d0f616c1880c0d5fc409756b5d2b5392a |
//! | Panorama-2233 | 230906-04.raw | 929774 | 82c1ed30b251d7f67f1a490dedaf8ed5e47dd6049f04325b5110947c987a980a |
//! | Panorama-2233 | 231024-54.raw | 2264560 | bc8df575e81fec4f1601be8b2af5f30c85ad064e6382d07e185b05d06e5f7e63 |
//!
//! URLs: `https://ftp.pride.ebi.ac.uk/pride/data/archive/2022/01/PXD016766/<file>`,
//! `.../2026/02/PXD066701/<file>`, `.../2026/12/PXD070496/<file>`, `.../2026/05/PXD066444/<file>`, `.../2025/07/PXD066683/<file>`,
//! `.../2021/03/PXD021708/<file>`, `.../2021/11/PXD022452/<file>`, `.../2020/02/PXD015669/<file>`, `.../2026/04/PXD067389/<file>`, `.../2024/08/PXD029089/<file>`, `.../2026/11/PXD081612/<file>`, `.../2024/12/PXD055586/<file>`, `.../2026/11/PXD072595/<file>`, `.../2026/04/PXD064022/<file>`; MSV000100659 is on MassIVE (`ftp://massive-ftp.ucsd.edu/`, see the dataset page); MSV000096510 is on MassIVE
//! (CC0): `https://massive.ucsd.edu/ProteoSAFe/DownloadResultFile?file=f.MSV000096510/raw/raw/<file>&forceDownload=true`. The MTBLS files are on MetaboLights:
//! `https://ftp.ebi.ac.uk/pub/databases/metabolights/studies/public/<accession>/FILES/`, in
//! `RAW_FILES/NEG/`, `DESI_VMET2_NEG/`, `RAW_FILES/NEGATIVE/` and the directory itself. The Panorama-2233 files (CC BY 4.0,
//! doi:10.6069/yds0-ar71) are on Panorama Public:
//! `https://panoramaweb.org/_webdav/Panorama%20Public/2026/Group%20Fleury%20-%203AFANDRO/%40files/RawFiles/<file>`; so is the
//! Panorama-1795 file (CC BY 4.0, doi:10.6069/dwv6-za62), in the project's `RawFiles/RT0/`:
//! `https://panoramaweb.org/Panorama%20Public/2024/IIT%20Bombay%20Proteomics%20-%20TNBC-%20cisplatin%20resistant%20metabolomics%20study/project-begin.view`.

use rawbridge::adapters::thermo::ReaderThermo;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::PathBuf;

fn public(accession: &str, name: &str) -> String {
    let base = std::env::var_os("RAWBRIDGE_PUBLIC_THERMO")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").expect("HOME"))
                .join("Data/public/rawbridge/thermo")
        });
    let p = base.join(accession).join(name);
    assert!(p.exists(), "public RAW file missing: {}", p.display());
    p.to_string_lossy().into_owned()
}

fn filter(s: &Spectrum) -> String {
    s.scan_list.scans[0]
        .cv_param(MS_filter_string)
        .value
        .clone()
}

fn spectrum_by_scan(msd: &MSData, scan: u32) -> SpectrumPtr {
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    let i = sl.find(&format!("controllerType=0 controllerNumber=1 scan={scan}"));
    assert!(i < sl.size(), "scan {scan} not found");
    sl.spectrum(i, true).unwrap()
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd016766_rapid_ion_trap_ms2_and_sps_ms3_match_oracle() {
    // Orbitrap Eclipse TMT SPS-MS3 (RAW format 66): ITMS MS2 at rapid scan rate ("r")
    let path = public("PXD016766", "dq_00096_11cell_90min_sps_A3.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    let s = spectrum_by_scan(&msd, 3);
    assert_eq!(
        filter(&s),
        "ITMS + c NSI r d Full ms2 648.2341@cid35.00 [174.0000-1307.0000]"
    );
    let s = spectrum_by_scan(&msd, 4);
    assert_eq!(s.default_array_length, 120);
    assert_eq!(
        filter(&s),
        "ITMS + c NSI r d Full ms2 784.2747@cid35.00 [211.0000-1579.0000]"
    );
    let p = &s.precursors[0];
    assert!(p.activation.has_cv_param(MS_collision_induced_dissociation));
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd070496_chained_ethcd_and_etcid_match_oracle() {
    // ProteomeTools ETD method on an Orbitrap Fusion Lumos: ETD, EThcD and ETciD of one
    // precursor, the supplemental step a reaction word with flag 0x1000 (4107, 4097)
    let path = public("PXD070496", "02309a_GB9-TUM_mod_pY_21_01_01-ETD-1h-R1.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 16724);
    let s = spectrum_by_scan(&msd, 415);
    assert_eq!(
        filter(&s),
        "FTMS + c NSI d Full ms2 766.3613@etd123.04 [100.0000-1543.0000]"
    );
    let s = spectrum_by_scan(&msd, 416);
    assert_eq!(s.default_array_length, 11);
    assert_eq!(
        filter(&s),
        "FTMS + c NSI d sa Full ms2 766.3613@etd123.04@hcd28.00 [100.0000-1543.0000]"
    );
    assert_eq!(s.precursors.len(), 1);
    let a = &s.precursors[0].activation;
    assert!(a.has_cv_param(MS_ETD));
    assert!(a.has_cv_param(MS_beam_type_collision_induced_dissociation));
    assert!(a.has_cv_param(MS_supplemental_beam_type_collision_induced_dissociation));
    assert_eq!(
        a.cv_param(MS_supplemental_collision_energy)
            .value_as::<f64>()
            .unwrap(),
        28.0
    );
    let s = spectrum_by_scan(&msd, 417);
    assert_eq!(
        filter(&s),
        "FTMS + c NSI d sa Full ms2 766.3613@etd123.04@cid35.00 [100.0000-1543.0000]"
    );
    let a = &s.precursors[0].activation;
    assert!(a.has_cv_param(MS_ETD));
    assert!(a.has_cv_param(MS_collision_induced_dissociation));
    assert!(a.has_cv_param(MS_supplemental_collision_induced_dissociation));
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd066444_msx_tsim_spectra_match_oracle() {
    // Q Exactive HF multiplexed tSIM (two 4-range filters sharing 487.2791-489.2791)
    let path = public("PXD066444", "NB_Q_06_tSIM1.raw");
    let config = ReaderConfig {
        sim_as_spectra: true,
        ..ReaderConfig::default()
    };
    let msd = ReaderThermo.read(&path, &[], 0, &config).unwrap();
    let s = spectrum_by_scan(&msd, 1);
    assert!(s.has_cv_param(MS_SIM_spectrum));
    assert_eq!(s.default_array_length, 1505);
    assert_eq!(
        filter(&s),
        "FTMS + p NSI SIM msx ms [352.2183-354.2183, 372.2158-374.2158, 380.7291-382.7291, 487.2791-489.2791]"
    );
    assert_eq!(s.scan_list.scans[0].scan_windows.len(), 4);
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd066444_shared_range_sim_chromatograms_match_oracle() {
    // without simAsSpectra: one SIM chromatogram per range of each filter; the shared range
    // 488.2791 appears once per filter and holds the scans of both (RawFileReader's partial
    // filter "SIM ms [487.2791-489.2791]" matches both filters)
    let path = public("PXD066444", "NB_Q_06_tSIM1.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 2247);
    let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
    let ids: Vec<String> = (0..cl.size())
        .map(|i| cl.chromatogram(i, false).unwrap().identity.id.clone())
        .collect();
    assert_eq!(
        ids,
        [
            "TIC",
            "SIM SIC 353.2183",
            "SIM SIC 373.2158",
            "SIM SIC 381.7291",
            "SIM SIC 488.2791",
            "SIM SIC 353.7103",
            "SIM SIC 373.7078",
            "SIM SIC 382.2211",
            "SIM SIC 488.2791",
        ]
    );
    let lens: Vec<usize> = (1..cl.size())
        .map(|i| cl.chromatogram(i, true).unwrap().default_array_length)
        .collect();
    assert_eq!(lens, [2816, 2816, 2816, 5631, 2815, 2815, 2815, 5631]);
    let c = cl.chromatogram(4, true).unwrap();
    let v = c.get_intensity_array().unwrap();
    // oracle (32-bit): first, second and last points
    assert_eq!(f64::from(v.data[0] as f32), 34_184.070_312_5);
    assert_eq!(f64::from(v.data[1] as f32), 31_586.0);
    assert_eq!(f64::from(v.data[5630] as f32), 336_839.437_5);
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd066683_faims_dda_matches_oracle() {
    // Orbitrap Exploris 480 FAIMS DDA: the CV token comes before the dependent-scan "d"
    let path = public("PXD066683", "240612_HA_64.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 44782);
    let s = spectrum_by_scan(&msd, 1);
    assert_eq!(
        filter(&s),
        "FTMS + c NSI cv=-45.00 Full ms [350.0000-1200.0000]"
    );
    let s = spectrum_by_scan(&msd, 7);
    assert_eq!(s.default_array_length, 9);
    assert_eq!(
        filter(&s),
        "FTMS + c NSI cv=-55.00 d Full ms2 398.2414@hcd28.00 [140.0000-1450.0000]"
    );
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd021708_ms3_without_sps_matches_oracle() {
    // Orbitrap Fusion Lumos crosslink MS2-MS3 (RAW format 66): rapid ITMS MS3 of an HCD
    // fragment, no SPS; the oracle lists the MS2 fragment first, both with charge 2
    let path = public(
        "PXD021708",
        "PXP0641_pax8xlink_preomics_plusDNA_BLU3_2018_0093.raw",
    );
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 69671);
    let s = spectrum_by_scan(&msd, 7);
    assert_eq!(s.default_array_length, 77);
    assert_eq!(
        filter(&s),
        "ITMS + c NSI r d Full ms3 337.1752@cid30.00 404.2268@hcd30.00 [100.0000-819.0000]"
    );
    let targets: Vec<f64> = s
        .precursors
        .iter()
        .map(|p| {
            p.isolation_window
                .cv_param(MS_isolation_window_target_m_z)
                .value_as::<f64>()
                .unwrap()
        })
        .collect();
    assert_eq!(targets, [404.226806640625, 337.175170898438]);
    let charges: Vec<String> = s
        .precursors
        .iter()
        .map(|p| p.selected_ions[0].cv_param(MS_charge_state).value.clone())
        .collect();
    assert_eq!(charges, ["2", "2"]);
}

/// The reader's one precursor of an MS3 scan is the adapter's for the MS3 isolation, the first ion of
/// an SPS scan: the adapter lists the ions of the last stage in reverse, then the MS2 precursor.
#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn ms3_precursor_of_the_library_is_of_the_last_stage() {
    let mut settings = rawbridge::Settings::default();
    settings.thermo.precursors = rawbridge::ThermoPrecursors::Msconvert;
    for (accession, name, ms3, width) in [
        (
            "PXD021708",
            "PXP0641_pax8xlink_preomics_plusDNA_BLU3_2018_0093.raw",
            38774,
            2.0,
        ),
        ("PXD016766", "dq_00096_11cell_90min_sps_A3.raw", 18089, 2.0),
        (
            "MSV000095009",
            "aLac-333-1_red_1-122p16_8-25fp_CID-PTCR25_120-30_31Jan23_181.raw",
            42,
            1850.0,
        ),
    ] {
        let path = public(accession, name);
        let reader = rawbridge::open(&path).unwrap();
        let msconvert = rawbridge::open_with(&path, &settings).unwrap();
        let mut seen = 0;
        for i in 0..reader.len() {
            let ours = reader.get_metadata(i).unwrap();
            if ours.ms_level < 3 {
                continue;
            }
            seen += 1;
            let theirs = msconvert.get_metadata(i).unwrap().precursors;
            let theirs = &theirs[theirs.len() - 2];
            let [ours] = &ours.precursors[..] else {
                panic!("{name} spectrum {i}: {:?}", ours.precursors);
            };
            let (a, b) = (
                ours.isolation_target_mz.unwrap(),
                theirs.isolation_target_mz.unwrap(),
            );
            assert!((a - b).abs() < 1e-6, "{name} spectrum {i}: {a}, not {b}");
            assert_eq!(ours.isolation_lower_offset, Some(width / 2.0));
            assert_eq!(ours.isolation_upper_offset, Some(width / 2.0));
        }
        assert_eq!(seen, ms3, "{name}");
    }
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd022452_wideband_matches_oracle() {
    // LTQ Orbitrap Velos (RAW format 64), CID with wideband activation: the oracle writes the
    // wideband token "w" right after the dependent-scan "d"
    let path = public("PXD022452", "16-1103_Govorun_PGC_M_6_b_ORBI1968.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 28017);
    let s = spectrum_by_scan(&msd, 1);
    assert_eq!(s.default_array_length, 9325);
    assert_eq!(filter(&s), "FTMS + p NSI Full ms [400.00-1800.00]");
    let s = spectrum_by_scan(&msd, 20);
    assert_eq!(s.default_array_length, 17);
    assert_eq!(
        filter(&s),
        "ITMS + c NSI d w Full ms2 736.75@cid35.00 [190.00-1485.00]"
    );
}

/// Reads a copy of `path` after `edit`, with the reader's warnings.
fn read_edited(path: &str, tag: &str, edit: impl FnOnce(&mut Vec<u8>)) -> (MSData, Vec<String>) {
    let mut bytes = std::fs::read(path).unwrap();
    edit(&mut bytes);
    let copy = std::env::temp_dir().join(format!("rb-extras-{tag}-{}.raw", std::process::id()));
    std::fs::write(&copy, bytes).unwrap();
    let (msd, warnings) = rawbridge_msdata::warning::collect(|| {
        ReaderThermo.read(copy.to_str().unwrap(), &[], 0, &ReaderConfig::default())
    });
    // an open file stays readable
    let _ = std::fs::remove_file(&copy);
    (msd.unwrap(), warnings)
}

fn chromatogram_ids(msd: &MSData) -> Vec<String> {
    let list = msd.run.chromatogram_list_ptr.as_ref().unwrap();
    (0..list.size())
        .map(|i| list.chromatogram(i, true).unwrap().identity.id.clone())
        .collect()
}

/// An LC device that cannot be read is left out with one warning; the MS spectra stay. Each edit of
/// the controller table [5, 4, 5, 0, 3] or of a label refused the whole run.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn an_unknown_lc_device_does_not_refuse_the_run() {
    let path = public("MSV000096510", "20220301_OK_75_OK2_50_29_1_neg.raw");
    let raw = rawbridge::adapters::thermo::raw::RawFile::open(std::path::Path::new(&path)).unwrap();
    let addrs: Vec<u64> = raw.controllers.iter().map(|c| c.addr).collect();
    // an entry is (u32 type, u32 number, u64 address)
    let entry = |bytes: &[u8], k: usize| {
        let mut want = (k as u32).to_le_bytes().to_vec();
        want.extend(addrs[k].to_le_bytes());
        (4..1 << 20)
            .find(|&i| bytes[i..].starts_with(&want))
            .unwrap()
            - 4
    };
    let label: Vec<u8> = "CAD_1 pA"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();

    // a device type no file has
    let (msd, warnings) = read_edited(&path, "type", |b| {
        let e = entry(b, 0);
        b[e] = 9;
    });
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("device 0 left out: its type 9"));
    assert_eq!(chromatogram_ids(&msd), ["TIC", "CAD 1", "PDA 1"]);
    assert_eq!(msd.run.spectrum_list_ptr.unwrap().size(), 15581);

    // an analog channel with a label and code no file has together
    let (msd, warnings) = read_edited(&path, "label", |b| {
        let from = addrs[1] as usize;
        let at = (from..b.len())
            .find(|&i| b[i..].starts_with(&label))
            .unwrap();
        b[at] = b'U';
        b[at + 2] = b'V';
    });
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("chromatogram of the LC device 1 left out: "),
        "{warnings:?}"
    );
    assert_eq!(chromatogram_ids(&msd), ["TIC", "PDA 1"]);
    assert_eq!(msd.run.spectrum_list_ptr.unwrap().size(), 15581);

    // a detector whose data are not those of a PDA: the analog device, named one
    let (msd, warnings) = read_edited(&path, "pda", |b| {
        let e = entry(b, 1);
        b[e] = 3;
    });
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("the detector PDA 1 left out: "),
        "{warnings:?}"
    );
    assert_eq!(chromatogram_ids(&msd), ["TIC", "PDA 2"]);
    assert_eq!(msd.run.spectrum_list_ptr.unwrap().size(), 15581);
}

/// The name of the instrument does not decide whether its SRM data are read: a "TSQ Altis" renamed
/// to a model without a file to compare gives the same chromatograms.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn srm_of_another_model_is_read_with_a_warning() {
    let path = public(
        "PXD072595",
        "110724_Plasma_treated_sample_CalCurve_CalH_R02.raw",
    );
    let original = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    let utf16 = |t: &str| -> Vec<u8> { t.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    let (from, to) = (utf16("TSQ Altis"), utf16("TSQ Endur"));
    let (msd, warnings) = read_edited(&path, "model", |b| {
        let mut at = 0;
        while let Some(i) = b[at..].windows(from.len()).position(|w| w == from) {
            b[at + i..at + i + to.len()].copy_from_slice(&to);
            at += i + to.len();
        }
        assert!(at > 0);
    });
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("SRM on \"TSQ Endur\"") && w.contains("not compared")),
        "{warnings:?}"
    );
    let ids = chromatogram_ids(&original);
    assert!(ids.len() > 1);
    assert_eq!(chromatogram_ids(&msd), ids);
    let (a, b) = (
        original.run.chromatogram_list_ptr.unwrap(),
        msd.run.chromatogram_list_ptr.unwrap(),
    );
    for i in 0..a.size() {
        let (a, b) = (
            a.chromatogram(i, true).unwrap(),
            b.chromatogram(i, true).unwrap(),
        );
        assert_eq!(
            arrays(&a.binary_data_array_ptrs),
            arrays(&b.binary_data_array_ptrs)
        );
    }
}

#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn msv000096510_pda_and_cad_match_oracle() {
    // Q Exactive Focus UHPLC-PDA (controller table [5, 4, 5, 0, 3]): the PDA controller (table
    // type 3) gives 10801 absorption spectra after the 4780 MS spectra and the "PDA 1"
    // chromatogram; the type-4 controller, labelled "CAD_1 pA", gives "CAD 1"
    let path = public("MSV000096510", "20220301_OK_75_OK2_50_29_1_neg.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert!(
        msd.file_description
            .file_content
            .has_cv_param(MS_EMR_spectrum)
    );
    let ic = msd.instrument_configuration_ptrs.last().unwrap();
    assert_eq!(ic.id, "IC2");
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(sl.size(), 15581);
    // lock mass on (preamble byte 42 = 0) on most MS1 scans
    assert_eq!(
        filter(&spectrum_by_scan(&msd, 1)),
        "FTMS - c ESI Full lock ms [100.0000-1500.0000]"
    );
    let s = sl.spectrum(4781, true).unwrap();
    assert_eq!(s.identity.id, "controllerType=4 controllerNumber=1 scan=2");
    assert!(s.has_cv_param(MS_EMR_spectrum));
    assert_eq!(s.default_array_length, 310);
    assert_eq!(
        s.cv_param(MS_total_ion_current).value_as::<f64>().unwrap(),
        7363.200055920061
    );
    assert_eq!(
        s.cv_param(MS_highest_observed_wavelength)
            .value_as::<f64>()
            .unwrap(),
        399.080387363181
    );
    let w = s.get_mz_array().unwrap();
    let v = s.get_intensity_array().unwrap();
    assert_eq!(w.data[1], 209.6151468846705);
    assert_eq!(&v.data[..3], [219.0, 242.0, 240.0]);
    let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
    let ids: Vec<String> = (0..cl.size())
        .map(|i| cl.chromatogram(i, false).unwrap().identity.id.clone())
        .collect();
    assert_eq!(ids, ["TIC", "CAD 1", "PDA 1"]);
    let c = cl.chromatogram(1, true).unwrap();
    assert_eq!(c.default_array_length, 10616);
    let t = c.get_time_array().unwrap();
    let v = c.get_intensity_array().unwrap();
    assert_eq!(t.data[0], 0.009250000000000001);
    assert_eq!(f64::from(v.data[0] as f32), f64::from(-2.282801e-7_f32));
    let c = cl.chromatogram(2, true).unwrap();
    assert_eq!(c.default_array_length, 10801);
    let v = c.get_intensity_array().unwrap();
    assert_eq!(f64::from(v.data[1] as f32), 23.752_258_300_781_25);
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd015669_msx_full_ms1_matches_oracle() {
    // Q Exactive HF: 23 multiplexed full MS1 scans ("Full msx ms") among plain full MS1
    let path = public("PXD015669", "QEHF1_09763_JB.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 3247);
    let s = spectrum_by_scan(&msd, 3217);
    assert_eq!(s.default_array_length, 2634);
    assert_eq!(filter(&s), "FTMS + p NSI Full msx ms [375.0000-1500.0000]");
    assert!(s.precursors.is_empty());
    // the two pump controllers (controller table type 2, axis labels "LoadingPump_Pressure
    // bar" and "NC_Pump_Pressure bar"): repeated values dropped, bar to pascal
    let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
    assert_eq!(cl.size(), 3);
    let c = cl.chromatogram(1, true).unwrap();
    assert_eq!(c.identity.id, "Pump Pressure 1");
    assert!(c.has_cv_param(MS_pressure_chromatogram));
    assert_eq!(c.default_array_length, 18506);
    let v = c.get_intensity_array().unwrap();
    assert_eq!(f64::from(v.data[0] as f32), 10_155_000.0);
    let c = cl.chromatogram(2, true).unwrap();
    assert_eq!(c.identity.id, "Pump Pressure 2");
    assert_eq!(c.default_array_length, 29343);
    let t = c.get_time_array().unwrap();
    let v = c.get_intensity_array().unwrap();
    assert_eq!(&t.data[..3], [0.0, 0.0075, 0.007_666_666_666_666_666]);
    assert_eq!(f64::from(v.data[2] as f32), 63_585_000.0);
    assert_eq!(f64::from(v.data[29342] as f32), 51_622_000.0);
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd067389_faims_ethcd_matches_oracle() {
    // Orbitrap Fusion Lumos, FAIMS at one CV with EThcD MS2: "cv=" before "d", "sa" after it
    let path = public(
        "PXD067389",
        "01_TK_THP-1_pool_ADPr_EThcD_mz400-900_CV-85.raw",
    );
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 9823);
    let s = spectrum_by_scan(&msd, 1);
    assert_eq!(s.default_array_length, 448);
    assert_eq!(
        filter(&s),
        "FTMS + p NSI cv=-85.00 Full ms [197.0777-900.0000]"
    );
    let s = spectrum_by_scan(&msd, 29);
    assert_eq!(s.default_array_length, 161);
    assert_eq!(
        filter(&s),
        "FTMS + c NSI cv=-85.00 d sa Full ms2 715.6169@etd62.20 715.6169@hcd22.50 [110.0000-2000.0000]"
    );
}

#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn msv000100659_negative_sim_chromatograms_match_oracle() {
    // Q Exactive negative-mode tSIM: one "- SIM SIC" chromatogram per range, sorted by filter
    // string as RawFileReader lists filters (acquisition order differs), then the pump pressure
    let path = public(
        "MSV000100659",
        "190317_796_107_tSIM-GM-Cells-15N-Neg_01.raw",
    );
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 0);
    let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
    let ids: Vec<String> = (0..cl.size())
        .map(|i| cl.chromatogram(i, false).unwrap().identity.id.clone())
        .collect();
    assert_eq!(
        ids,
        [
            "TIC",
            "- SIM SIC 123.0247",
            "- SIM SIC 137.0404",
            "- SIM SIC 148.0663",
            "- SIM SIC 153.0353",
            "- SIM SIC 167.0146",
            "- SIM SIC 189.0353",
            "- SIM SIC 205.0302",
            "- SIM SIC 224.0724",
            "- SIM SIC 663.1019",
            "Pump Pressure 1",
        ]
    );
    let lens: Vec<usize> = (1..cl.size())
        .map(|i| cl.chromatogram(i, true).unwrap().default_array_length)
        .collect();
    assert_eq!(lens, [122, 122, 122, 122, 123, 123, 123, 123, 122, 57097]);
    let c = cl.chromatogram(1, true).unwrap();
    let v = c.get_intensity_array().unwrap();
    // oracle (32-bit): first, second and last points
    assert_eq!(f64::from(v.data[0] as f32), 104_956.406_25);
    assert_eq!(f64::from(v.data[1] as f32), 137_174.953_125);
    assert_eq!(f64::from(v.data[121] as f32), 139_914.531_25);
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd029089_wideband_rapid_matches_oracle() {
    // Orbitrap Elite, rapid ion-trap CID MS2 with wideband activation: "r d w"
    let path = public("PXD029089", "ACE_0298_JP01.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 16343);
    let s = spectrum_by_scan(&msd, 2);
    assert_eq!(s.default_array_length, 73);
    assert_eq!(
        filter(&s),
        "ITMS + c NSI r d w Full ms2 596.16@cid35.00 [150.00-1205.00]"
    );
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd081612_faims_rapid_ion_trap_matches_oracle() {
    // Orbitrap Ascend, FAIMS -35/-50 V with rapid ion-trap HCD MS2: "cv=" comes before "r"
    let path = public(
        "PXD081612",
        "25-1010_DI_uPAC50_M9_FAIMS-35-50_DDA120k_Embryo_1E__60min_R1_ORBIA2323.raw",
    );
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 69914);
    let s = spectrum_by_scan(&msd, 1);
    assert_eq!(s.default_array_length, 18152);
    assert_eq!(
        filter(&s),
        "FTMS + p NSI cv=-35.00 Full ms [375.0000-1200.0000]"
    );
    let s = spectrum_by_scan(&msd, 3);
    assert_eq!(s.default_array_length, 24);
    assert_eq!(
        filter(&s),
        "ITMS + c NSI cv=-35.00 r d Full ms2 515.1442@hcd30.00 [113.0000-1041.0000]"
    );
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd055586_source_cid_matches_oracle() {
    // Orbitrap Exploris 480 with in-source CID at 26 V on every scan: "sid=26.00" and the
    // source offset voltage come from the scan event's source fragmentation value
    let path = public("PXD055586", "01_TK_THP-1_ADPr_inSource_26V.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 14541);
    let s = spectrum_by_scan(&msd, 1);
    assert_eq!(s.default_array_length, 1882);
    assert_eq!(
        filter(&s),
        "FTMS + p NSI sid=26.00 Full ms [400.0000-1200.0000]"
    );
    let s = spectrum_by_scan(&msd, 6);
    assert_eq!(s.default_array_length, 151);
    assert_eq!(
        filter(&s),
        "FTMS + c NSI sid=26.00 d Full ms2 445.8123@hcd26.00 [110.0000-931.4972]"
    );
    let v = s.scan_list.scans[0].cv_param(MS_offset_voltage);
    assert_eq!(v.value_as::<f64>().unwrap(), 26.0);
}

#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn msv000098360_faims_turbo_and_rapid_match_oracle() {
    // Orbitrap Fusion Lumos FAIMS with ion-trap MS2 at both turbo and rapid rates: "cv=" goes
    // before "t" as before "r"
    let path = public(
        "MSV000098360",
        "60010_SJ_co-culture_06_frac_f06_FAIMS_19May22_Merry_WBEH-2-04-02.raw",
    );
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 121613);
    let s = spectrum_by_scan(&msd, 24);
    assert_eq!(s.default_array_length, 1);
    assert_eq!(
        filter(&s),
        "ITMS + c NSI cv=-40.00 t d Full ms2 543.0909@hcd32.00 [103.0000-1097.0000]"
    );
    let s = spectrum_by_scan(&msd, 925);
    assert_eq!(s.default_array_length, 13);
    assert_eq!(
        filter(&s),
        "ITMS + c NSI cv=-60.00 r d Full ms2 440.2357@hcd32.00 [117.0000-1331.0000]"
    );
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd072595_tsq_srm_chromatograms_match_oracle() {
    // TSQ Altis SRM: no per-scan events, so each scan's event is a template from the table
    // after the error log; one "SRM SIC q1,q3" chromatogram per Q3 range of each SRM filter,
    // sorted, and the pump pressure of the third type-2 controller
    let path = public(
        "PXD072595",
        "110724_Plasma_treated_sample_CalCurve_CalH_R02.raw",
    );
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 0);
    let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
    assert_eq!(cl.size(), 34);
    let c = cl.chromatogram(1, true).unwrap();
    assert_eq!(c.identity.id, "SRM SIC 431.923,357.25");
    assert_eq!(c.default_array_length, 288);
    let t = c.get_time_array().unwrap();
    let v = c.get_intensity_array().unwrap();
    assert_eq!(t.data[0], 13.500189200266668);
    assert_eq!(f64::from(v.data[2] as f32), 104.443_099_975_585_94);
    assert_eq!(
        cl.chromatogram(33, false).unwrap().identity.id,
        "Pump Pressure 3"
    );
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd072595_tsq_srm_as_spectra_match_oracle() {
    // with srmAsSpectra: one SRM spectrum per scan, no analyzer token in the filter (byte 40 = 6)
    let path = public(
        "PXD072595",
        "110724_Plasma_treated_sample_CalCurve_CalH_R02.raw",
    );
    let config = ReaderConfig {
        srm_as_spectra: true,
        ..ReaderConfig::default()
    };
    let msd = ReaderThermo.read(&path, &[], 0, &config).unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(sl.size(), 2010);
    let s = sl.spectrum(0, true).unwrap();
    assert!(s.has_cv_param(MS_SRM_spectrum));
    assert_eq!(s.default_array_length, 4);
    assert_eq!(
        filter(&s),
        "+ c ESI SRM ms2 546.593 [506.271-506.273, 706.351-706.353, 711.349-711.351, 973.509-973.511]"
    );
    let p = &s.precursors[0];
    assert!(p.activation.has_cv_param(MS_collision_induced_dissociation));
    assert!(
        !p.isolation_window
            .has_cv_param(MS_isolation_window_lower_offset)
    );
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd020246_tsq_quantum_raw63_srm_matches_oracle() {
    // TSQ Quantum, RAW format 63: flat peak records, SRM filters listed with numbers
    // compared as numbers (330.681 first, 1131.038 last), collision energies rounded from
    // 15 significant digits ("@cid19.92")
    let path = public("PXD020246", "joh_wt2_3-1.RAW");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
    assert_eq!(cl.size(), 363);
    let c = cl.chromatogram(1, true).unwrap();
    assert_eq!(c.identity.id, "SRM SIC 330.681,276.155");
    assert_eq!(c.default_array_length, 763);
    assert_eq!(
        cl.chromatogram(362, false).unwrap().identity.id,
        "SRM SIC 1131.038,1419.722"
    );
    let config = ReaderConfig {
        srm_as_spectra: true,
        ..ReaderConfig::default()
    };
    let msd = ReaderThermo.read(&path, &[], 0, &config).unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 35098);
    let s = spectrum_by_scan(&msd, 30);
    assert_eq!(
        filter(&s),
        "+ c NSI SRM ms2 488.261@cid19.92 [374.873-375.573, 461.905-462.605, 576.932-577.632, 763.012-763.712]"
    );
    // 7 of the 8-peak reading: the record's peak count is searched, not assumed
    assert_eq!(spectrum_by_scan(&msd, 5968).default_array_length, 7);
}

/// SRM in both polarities (TSQ Altis): msconvert lists the negative chromatogram first and puts its
/// scans in the positive chromatogram of the transition too. The library keeps the polarities
/// apart, and its two chromatograms together are msconvert's positive one.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn srm_in_both_polarities_matches_oracle() {
    for (name, position, count) in [("230905TS-03.raw", 17, 18), ("231024-54.raw", 18, 23)] {
        let path = public("Panorama-2233", name);
        let (msd, warnings) = read_edited(&path, "srm-polarity", |_| {});
        assert!(warnings.is_empty(), "{warnings:?}");
        let list = msd.run.chromatogram_list_ptr.clone().unwrap();
        assert_eq!(list.size(), count);
        let negative = list.chromatogram(1, true).unwrap();
        assert_eq!(negative.identity.id, "- SRM SIC 489.3,454.3");
        assert!(negative.has_cv_param(MS_negative_scan));
        assert_eq!(negative.default_array_length, 26);
        let positive = list.chromatogram(position, true).unwrap();
        assert_eq!(positive.identity.id, "SRM SIC 489.3,454.3");
        assert!(positive.has_cv_param(MS_positive_scan));
        assert_eq!(positive.default_array_length, 626);

        let run = rawbridge::open(&path).unwrap();
        let ours: Vec<_> = run
            .chromatograms()
            .unwrap()
            .iter()
            .map(|c| c.unwrap())
            .filter(|c| c.precursor_mz == Some(489.3) && c.product_mz == Some(454.3))
            .collect();
        let shape: Vec<_> = ours.iter().map(|c| (c.polarity, c.time.len())).collect();
        assert_eq!(
            shape,
            [
                (rawbridge::Polarity::Negative, 26),
                (rawbridge::Polarity::Positive, 600)
            ]
        );
        let mut together: Vec<(f64, f64)> = ours
            .iter()
            .flat_map(|c| c.time.iter().copied().zip(c.values.iter().copied()))
            .collect();
        together.sort_by(|a, b| a.0.total_cmp(&b.0));
        let time = &positive.get_time_array().unwrap().data;
        let values = &positive.get_intensity_array().unwrap().data;
        assert_eq!(together.len(), time.len());
        for (i, (t, v)) in together.iter().enumerate() {
            assert!((t - time[i] * 60.0).abs() < 1e-9 && *v == values[i], "{i}");
        }
    }
}

/// A run stopped before its negative segment (TSQ Altis): msconvert writes the chromatogram of the
/// transition no scan was recorded for, with no points.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn srm_transition_without_scans_has_an_empty_chromatogram() {
    let path = public("Panorama-2233", "230906-04.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    let ids = chromatogram_ids(&msd);
    assert_eq!(ids.len(), 18);
    assert_eq!(
        ids[..3],
        ["TIC", "- SRM SIC 489.3,454.3", "SRM SIC 484.3,141"]
    );
    let list = msd.run.chromatogram_list_ptr.unwrap();
    let points = |i| list.chromatogram(i, true).unwrap().default_array_length;
    assert_eq!((points(1), points(17)), (0, 366));
}

/// The library's SRM precursors are the ones the oracle-verified adapter reads (`--srmAsSpectra`),
/// on every scan. They were found by a byte search for the Q3 mass, which took another
/// transition's Q1 on 7630 of 35098 TSQ Quantum scans and 418 of 11056 TSQ Altis scans.
#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn library_srm_precursors_equal_msconvert() {
    for (accession, name) in [
        ("PXD020246", "joh_wt2_3-1.RAW"),
        ("PXD064022", "122323_HbMu_MRM_Assay_Test_B3.raw"),
        (
            "PXD072595",
            "110724_Plasma_treated_sample_CalCurve_CalH_R02.raw",
        ),
    ] {
        let path = public(accession, name);
        let config = ReaderConfig {
            srm_as_spectra: true,
            ..ReaderConfig::default()
        };
        let msd = ReaderThermo.read(&path, &[], 0, &config).unwrap();
        let list = msd.run.spectrum_list_ptr.clone().unwrap();
        let run = rawbridge::open(&path).unwrap();
        assert_eq!(run.len(), list.size());
        let mut wrong = 0;
        for i in 0..run.len() {
            let ours = run.get_metadata(i).unwrap();
            let theirs = list
                .spectrum_with_detail(i, DetailLevel::FullMetadata)
                .unwrap();
            let precursor = &theirs.precursors[0];
            let mz: f64 = precursor.selected_ions[0]
                .cv_param(MS_selected_ion_m_z)
                .value_as()
                .unwrap();
            let energy: f64 = precursor
                .activation
                .cv_param(MS_collision_energy)
                .value_as()
                .unwrap();
            let p = &ours.precursors[0];
            let same = |a: Option<f64>, b: f64| a.is_some_and(|a| (a - b).abs() < 1e-6);
            if !same(p.selected_mz, mz)
                || !same(p.isolation_target_mz, mz)
                || (energy > 0.0 && !same(p.collision_energy, energy))
                || ours.polarity != rawbridge::Polarity::Positive
            {
                wrong += 1;
            }
        }
        assert_eq!(wrong, 0, "{accession}: scans of {}", run.len());
    }
}

/// Review finding 7: an SRM scan without Q3 ranges fails closed instead of being dropped from
/// both lists. PXD072595 is changed in a copy: the template whose Q3 ranges start
/// [506.271-506.273, ...] gets a range count of 0, its 64 range bytes are taken out and the
/// rest of the template table moves up, padded at the table's end (the data after it is read
/// by absolute address, so it must not move).
#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd072595_srm_scan_without_q3_ranges_fails_closed() {
    let path = public(
        "PXD072595",
        "110724_Plasma_treated_sample_CalCurve_CalH_R02.raw",
    );
    let mut bytes = std::fs::read(&path).unwrap();
    // the template table: 4 bytes after the (empty) error log, then u32 segment count and per
    // segment u32 event count and that many format-66 events (136-byte preamble, 56-byte
    // reactions, 16-byte Q3 ranges, two f64 lists, a 16-byte list and UTF-16 text)
    let raw = rawbridge_thermo::RawFileReader::open_path(&path).unwrap();
    assert_eq!(raw.version, 66);
    let u32_at = |b: &[u8], p: usize| u32::from_le_bytes(b[p..p + 4].try_into().unwrap()) as usize;
    let mut p = raw.run_header.error_log_addr as usize + 4;
    let segments = u32_at(&bytes, p);
    p += 4;
    for _ in 0..segments {
        let events = u32_at(&bytes, p);
        p += 4;
        for _ in 0..events {
            p += 136;
            for item in [56, 16, 8, 8, 16, 2] {
                p += 4 + u32_at(&bytes, p) * item;
            }
        }
    }
    let region_end = p;
    // count 4, then the first range as f64 of f32 (506.271, 506.273): found by its bytes
    let first: Vec<u8> = [506.271f32, 506.273f32]
        .iter()
        .flat_map(|v| f64::from(*v).to_le_bytes())
        .collect();
    let at = bytes
        .windows(first.len())
        .position(|w| w == first.as_slice())
        .expect("range bytes");
    assert!(at < region_end, "range found outside the template table");
    let count_at = at - 4;
    assert_eq!(bytes[count_at..at], 4u32.to_le_bytes());
    bytes[count_at..at].copy_from_slice(&0u32.to_le_bytes());
    bytes.copy_within(at + 64..region_end, at);
    bytes[region_end - 64..region_end].fill(0);
    let dir = std::env::temp_dir().join(format!("rb-srm-noranges-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mutated = dir.join("srm_no_ranges.raw");
    std::fs::write(&mutated, &bytes).unwrap();
    let mutated = mutated.to_string_lossy().into_owned();
    for srm_as_spectra in [false, true] {
        let config = ReaderConfig {
            srm_as_spectra,
            ..ReaderConfig::default()
        };
        // the error may come at open or while reading the lists
        let outcome = ReaderThermo
            .read(&mutated, &[], 0, &config)
            .map_err(|e| e.to_string())
            .and_then(|msd| {
                let sl = msd.run.spectrum_list_ptr.clone().unwrap();
                for i in 0..sl.size() {
                    sl.spectrum(i, false).map_err(|e| e.to_string())?;
                }
                let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
                for i in 0..cl.size() {
                    cl.chromatogram(i, false).map_err(|e| e.to_string())?;
                }
                Ok(())
            });
        let err = outcome.expect_err("an SRM scan without Q3 ranges must fail closed");
        assert!(
            err.contains("without Q3 ranges"),
            "srmAsSpectra={srm_as_spectra}: {err}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Lock-mass profile scans: the chunks' m/z corrections differ, so a zero-intensity point next to
/// a chunk can land below the signal before it. pwiz writes it 1e-5 above that signal.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn mtbls5657_lock_mass_profile_points_match_oracle() {
    let path = public("MTBLS5657", "20200612_01_Neg_DOPAEx2_ZH04.RAW");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    let list = msd.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(list.size(), 138);
    let s = list.spectrum(0, true).unwrap();
    assert_eq!(filter(&s), "FTMS - p ESI Full lock ms [70.0000-1000.0000]");
    let mz = &s.get_mz_array().unwrap().data;
    assert_eq!(
        mz[812..815],
        [
            77.013_535_762_229_32,
            77.013_545_762_229_33,
            77.013_600_099_701_21
        ]
    );
    let run = rawbridge::open_with(&path, &library_profiles()).unwrap();
    assert_eq!(
        run.get(0).unwrap().mz[812..815],
        [
            77.013_535_762_229_32,
            77.013_545_762_229_33,
            77.013_600_099_701_21
        ]
    );
    for i in 0..list.size() {
        let s = list.spectrum(i, true).unwrap();
        let mz = &s.get_mz_array().unwrap().data;
        assert!(mz.is_sorted_by(|a, b| a < b), "spectrum {i}");
    }
}

/// Two chunks of signal touch, and the second one's m/z correction puts its first point below the
/// last point of the first: pwiz writes it 1e-5 above that point (45 scans of this file).
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd029089_touching_chunks_match_oracle() {
    let path = public("PXD029089", "ACE_0298_JP01.raw");
    let expected = [
        407.80209612334784,
        407.8038574035463,
        407.8038674035463,
        407.80488472998945,
    ];
    let run = rawbridge::open_with(&path, &library_profiles()).unwrap();
    assert_eq!(run.get(13).unwrap().mz[1568..1572], expected);
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    let s = spectrum_by_scan(&msd, 14);
    assert_eq!(s.get_mz_array().unwrap().data[1568..1572], expected);
}

/// The padding points of 131 of this file's 6674 profile spectra were up to 13 ppm off: the same
/// rule as in the lock-mass file above.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn gpst000122_padding_points_match_oracle() {
    let path = public("GPST000122", "NGlycans_Serum_Fetuin_File1.raw");
    let run = rawbridge::open_with(&path, &library_profiles()).unwrap();
    let s = run.get(3001).unwrap();
    assert_eq!(s.mz.len(), 308);
    assert_eq!(s.mz[208..210], [192.60331122042254, 192.60332122042254]);
    assert_eq!(s.intensity[209], 0.0);
}

/// The library's settings that keep profile spectra.
fn library_profiles() -> rawbridge::Settings {
    let mut settings = rawbridge::Settings::default();
    settings.thermo.centroid = false;
    settings
}

/// Every m/z of msconvert's `--64` output, bit for bit, for a file with 5, 7 and 4 calibration
/// coefficients: msconvert gives many scans the calibration of an earlier scan, and so do
/// `rawbridge convert` and `profile_calibration = "msconvert"`. By default the library keeps the
/// scan's own.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn profile_mz_has_msconverts_calibration() {
    let mut own = library_profiles();
    own.decode_ms1 = true;
    let mut msconvert = own.clone();
    msconvert.thermo.profile_calibration = rawbridge::ThermoCalibration::Msconvert;
    // (accession, file, spectra, hash of msconvert's m/z, scans whose own calibration is another)
    for (accession, name, spectra, hash, differ) in [
        (
            "Panorama-1795",
            "27042023_SP_T52L1_RT0A_P1.raw",
            4838,
            0xab6a_cbe6_e9e4_db89_u64,
            679,
        ),
        (
            "PXD029089",
            "ACE_0298_JP01.raw",
            16_343,
            0x2fa2_f7f6_f050_b666,
            745,
        ),
        (
            "PXD001353",
            "Sample8_AspN.RAW",
            2267,
            0xdadf_41e9_07ed_9578,
            435,
        ),
    ] {
        let path = public(accession, name);
        let msd = ReaderThermo
            .read(&path, &[], 0, &ReaderConfig::default())
            .unwrap();
        let list = msd.run.spectrum_list_ptr.clone().unwrap();
        let own = rawbridge::open_with(&path, &own).unwrap();
        let msconvert = rawbridge::open_with(&path, &msconvert).unwrap();
        assert_eq!((list.size(), msconvert.len()), (spectra, spectra), "{name}");
        let (mut found, mut reused) = (0_u64, 0);
        for i in 0..spectra {
            let s = list.spectrum(i, true).unwrap();
            let mz = &s.get_mz_array().unwrap().data[..];
            for x in mz {
                found = found
                    .wrapping_mul(1_099_511_628_211)
                    .wrapping_add(x.to_bits());
            }
            assert_eq!(msconvert.get(i).unwrap().mz, mz, "{name} {}", s.identity.id);
            let kept = own.get(i).unwrap().mz;
            assert_eq!(kept.len(), mz.len(), "{name} {}", s.identity.id);
            reused += usize::from(kept != mz);
            assert!(kept.iter().zip(mz).all(|(a, b)| (a / b - 1.0).abs() < 2e-9));
        }
        assert_eq!((found, reused), (hash, differ), "{name}");
    }
}

/// RAW files rewritten by Thermo's RecalOffline (they hold "File recalibrated by RecalOffline"):
/// the new calibration is in the scan events, so profiles and stored centroids are pwiz's.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn recalibrated_offline_files_match_oracle() {
    // (accession, file, spectra, base peak index and m/z in the profile, in the centroids)
    for (accession, name, spectra, profile, centroid) in [
        (
            "MTBLS717",
            "1 V433+22,5 neg_040419_Recal.raw",
            34,
            (2584, 255.232908985841),
            (188, 255.23295),
        ),
        (
            "MTBLS10098",
            "174 ab0583_ftms neg 310317_Recal.raw",
            34,
            (530, 89.02474884653323),
            (39, 89.02488265778963),
        ),
        (
            "MTBLS1138",
            "Cer 16657-7-061715-3_1_Recal.raw",
            143,
            (6910, 481.264986110393),
            (494, 481.26540308606786),
        ),
    ] {
        let path = public(accession, name);
        let msd = ReaderThermo
            .read(&path, &[], 0, &ReaderConfig::default())
            .unwrap();
        let list = msd.run.spectrum_list_ptr.clone().unwrap();
        assert_eq!(list.size(), spectra, "{name}");
        let s = list.spectrum(0, true).unwrap();
        assert_eq!(
            s.get_mz_array().unwrap().data[profile.0],
            profile.1,
            "{name}"
        );
        let run = rawbridge::open_with(&path, &library_profiles()).unwrap();
        assert_eq!(run.get(0).unwrap().mz[profile.0], profile.1, "{name}");
        let run = rawbridge::open(&path).unwrap();
        assert_eq!(run.get(0).unwrap().mz[centroid.0], centroid.1, "{name}");
    }
}

/// A profile chunk that starts before the scan's first bin (stored as -35 and -43): its points
/// came out at m/z 0.00000005, with intensity. They belong at the scan's first stored centroid.
/// pwiz moves the chunk up to bin 1 (m/z 2010.2 and 2027.1 here), so the centroid is the reference.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn msv000092002_chunk_before_the_grid_is_at_the_stored_centroid() {
    let path = public("MSV000092002", "IL22-Fc SA8 DIA-PTCR.raw");
    let profiles = rawbridge::open_with(&path, &library_profiles()).unwrap();
    let centroids = rawbridge::open(&path).unwrap();
    for index in 0..profiles.len() {
        let s = profiles.get(index).unwrap();
        assert!(s.mz.is_sorted_by(|a, b| a < b), "spectrum {index}");
        let first = centroids.get(index).unwrap().mz[0];
        let near = |m: &f64| (m - first).abs() < 0.2;
        let signal = s.mz.iter().zip(&s.intensity);
        assert!(
            signal.filter(|(m, _)| near(m)).any(|(_, &i)| i > 0.0),
            "spectrum {index}: no signal at the first centroid, m/z {first}"
        );
        assert!(s.mz[0] > 1900.0, "spectrum {index}: m/z {}", s.mz[0]);
    }
}

/// "SRM SIC" chromatograms of TSQ models: count, and the id, points, first time
/// and first intensity of one of them, from the oracle. The PXD054661 file was compared
/// only after the decoder was written.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn tsq_altis_plus_and_quantiva_srm_match_oracle() {
    for (accession, name, count, index, id, points, time, value) in [
        (
            "PXD057351",
            "WT_R1.raw",
            353,
            1,
            "SRM SIC 387.864,181.095",
            280,
            9.9588940064,
            4128.630859375,
        ),
        (
            "PXD054661",
            "tgd1_400ng_R3.raw",
            353,
            1,
            "SRM SIC 387.864,181.095",
            284,
            11.9162486304,
            95.3258285522461,
        ),
        (
            "PXD052260",
            "L0190_T1LR-A.raw",
            485,
            1,
            "SRM SIC 345.7,272.165",
            215,
            8.745057110666666,
            71722.0546875,
        ),
        (
            "PXD022314",
            "I_Silbern_271220017_aSyn15N_Dilutions_13-1.raw",
            103,
            1,
            "SRM SIC 442.222,351.131",
            80,
            12.305244443466668,
            129.79298400878906,
        ),
    ] {
        let msd = ReaderThermo
            .read(&public(accession, name), &[], 0, &ReaderConfig::default())
            .unwrap();
        let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
        assert_eq!(cl.size(), count, "{accession}");
        let c = cl.chromatogram(index, true).unwrap();
        assert_eq!(
            (c.identity.id.as_str(), c.default_array_length),
            (id, points),
            "{accession}"
        );
        assert_eq!(c.get_time_array().unwrap().data[0], time, "{accession}");
        let v = c.get_intensity_array().unwrap().data[0];
        assert_eq!(f64::from(v as f32), value, "{accession}");
        if accession == "PXD052260" {
            // two filters share Q1 485.308: the one with a single Q3 range comes first
            let ids: Vec<String> = (152..155)
                .map(|i| cl.chromatogram(i, false).unwrap().identity.id.clone())
                .collect();
            assert_eq!(
                ids,
                [
                    "SRM SIC 485.308,615.382",
                    "SRM SIC 485.308,516.314",
                    "SRM SIC 485.308,743.441"
                ]
            );
        }
    }
}

/// Reaction word 23 is "uvpd" (photodissociation) and 17 is "ptr", for which the oracle writes no
/// activation term. One SPS mass keeps the trailer's charge state.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn uvpd_and_proton_transfer_match_oracle() {
    let read = |accession, name| {
        ReaderThermo
            .read(&public(accession, name), &[], 0, &ReaderConfig::default())
            .unwrap()
    };
    let msd = read("MSV000102883", "Patisiran_modsense_Ms2_4-_UVPD1p3mJ.raw");
    let s = spectrum_by_scan(&msd, 1);
    assert_eq!(
        filter(&s),
        "FTMS - p NSI Full ms2 1689.0000@uvpd2.00 [250.0000-2500.0000]"
    );
    assert!(
        s.precursors[0]
            .activation
            .has_cv_param(MS_photodissociation)
    );
    assert!(!s.precursors[0].activation.has_cv_param(MS_collision_energy));

    // not used while the decoder was written
    for (accession, name, scan, text) in [
        (
            "PXD025884",
            "20200511_L_MaD_C4_P1_TCEP_IAA_UVPD30_1012_01.raw",
            1,
            "FTMS + p NSI sid=15.00 Full ms2 1012.8000@uvpd30.00 [110.0000-2000.0000]",
        ),
        (
            "PXD043713",
            "LD_210827_Phosphopeptide_UVPD_pc_300.raw",
            71,
            "FTMS + c NSI Full ms2 359.0284@uvpd371.04 [68.0000-729.0000]",
        ),
    ] {
        let s = spectrum_by_scan(&read(accession, name), scan);
        assert_eq!(filter(&s), text);
        assert!(
            s.precursors[0]
                .activation
                .has_cv_param(MS_photodissociation)
        );
    }

    let msd = read("MSV000092002", "IL22-Fc SA15 DIA-PTCR.raw");
    let s = spectrum_by_scan(&msd, 3);
    assert_eq!(
        filter(&s),
        "FTMS + p NSI sid=150.00 Full ms2 5530.0000@ptr22.50 [2000.0000-16000.0000]"
    );
    assert!(s.precursors[0].activation.cv_params.is_empty());

    let msd = read(
        "MSV000095009",
        "aLac-333-1_red_1-122p16_8-25fp_CID-PTCR25_120-30_31Jan23_181.raw",
    );
    let s = spectrum_by_scan(&msd, 2);
    assert_eq!(
        filter(&s),
        "FTMS + p ESI sid=25.00 Full ms3 1007.2000@cid30.00 1075.0000@ptr25.00 [500.0000-8000.0000]"
    );
    let ions: Vec<_> = s.precursors.iter().map(|p| &p.selected_ions[0]).collect();
    assert_eq!(
        ions[0].cv_param(MS_charge_state).value_as::<i64>().unwrap(),
        14
    );
    assert!(!ions[1].has_cv_param(MS_charge_state));
}

/// RAW format 57 marks its 4-byte m/z lists with the flag later formats use for 8-byte ones. The
/// list's stored size decides; every scan with peaks was garbage (m/z 1e25) without an error.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd000874_format_57_peaks_match_oracle() {
    let path = public("PXD000874", "050802_VanEykJ_ShewngS_MF01.RAW");
    let run = rawbridge::open(&path).unwrap();
    assert_eq!(run.len(), 15429);
    for (scan, points, first, last) in [
        (1, 2, 50.20684051513672, 50.960975646972656),
        (9584, 1438, 375.3504333496094, 1699.711669921875),
        (13537, 1, 1194.4415283203125, 1194.4415283203125),
    ] {
        let mz = run.get(scan - 1).unwrap().mz;
        assert_eq!(mz.len(), points, "scan {scan}");
        assert_eq!((mz[0], mz[points - 1]), (first, last), "scan {scan}");
    }
}

/// RAW formats 57 to 63 read through the library: the MS controller comes from the controller table
/// (PXD000985 lists three pump channels first) and the error log starts with its entry count
/// (PXD000212, PXD001199 and PXD001340 have entries). Counts from pwiz's conversion.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn formats_below_64_open_with_the_oracles_spectrum_count() {
    for (accession, name, spectra) in [
        ("PXD000985", "ORBI09033.RAW", 115),
        ("PXD000212", "24797.RAW", 5152),
        ("PXD000594", "ingel_5.RAW", 3451),
        ("PXD001340", "033010Rlr1mycIIrTopBandp48po4chymo.RAW", 8427),
        ("PXD001353", "Sample8_AspN.RAW", 2267),
        ("PXD000967", "EH_212216_TN1_MP_11.RAW", 7677),
        ("PXD001199", "PJ_C_DnaA_Ctr_8.RAW", 8272),
    ] {
        let run = rawbridge::open(public(accession, name)).unwrap();
        assert_eq!(run.len(), spectra, "{accession}");
        for i in 0..run.len() {
            run.get(i).unwrap();
        }
    }
}

/// SRM of TSQ Altis and Quantiva files opened only after the code was committed: spectra,
/// chromatograms, and the first SRM chromatogram, from the oracle.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn unseen_altis_and_quantiva_srm_match_oracle() {
    for (accession, name, spectra, chromatograms, id, points, time, value) in [
        (
            "PXD059393",
            "122723_FactorXIII_Plasma_SIS_300fmol_Plasma63.raw",
            2588,
            69,
            "SRM SIC 439.571,343.234",
            144,
            4.516496092533333,
            0.0,
        ),
        (
            "PXD024448",
            "20180614_Hypo_dep_04_R1.raw",
            8624,
            294,
            "SRM SIC 383.524,468.245",
            119,
            14.7375032448,
            206.45233154296875,
        ),
        (
            "PXD019525",
            "TQ1682_RAIZ_CS_PEN_BIO3_2.raw",
            5396,
            176,
            "SRM SIC 465.274,375.235",
            120,
            14.986104008000002,
            9432.1923828125,
        ),
        (
            "PXD017262",
            "Kr_C1_9B.raw",
            9600,
            65,
            "SRM SIC 427.475,169.083",
            600,
            1.0001510141333332,
            0.0,
        ),
    ] {
        let path = public(accession, name);
        let msd = ReaderThermo
            .read(&path, &[], 0, &ReaderConfig::default())
            .unwrap();
        let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
        assert_eq!(cl.size(), chromatograms, "{name}");
        let c = cl.chromatogram(1, true).unwrap();
        assert_eq!(
            (c.identity.id.as_str(), c.default_array_length),
            (id, points),
            "{name}"
        );
        assert_eq!(c.get_time_array().unwrap().data[0], time, "{name}");
        let v = c.get_intensity_array().unwrap().data[0];
        assert_eq!(f64::from(v as f32), value, "{name}");
        let config = ReaderConfig {
            srm_as_spectra: true,
            ..ReaderConfig::default()
        };
        let msd = ReaderThermo.read(&path, &[], 0, &config).unwrap();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        assert_eq!(sl.size(), spectra, "{name}");
        sl.spectrum(spectra - 1, true).unwrap();
    }
}

/// SRM of TSQ Vantage, Quantum Ultra and Quantum files that were not used while the packet reader
/// was written: spectra, chromatograms, and the first SRM chromatogram, from the oracle.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn tsq_vantage_and_quantum_srm_match_oracle() {
    for (accession, name, spectra, chromatograms, id, points, time, value) in [
        (
            "PXD041914",
            "Day_0_rep_3.RAW",
            20632,
            133,
            "SRM SIC 315.182,471.304",
            356,
            6.001049995422363,
            0.8971098065376282,
        ),
        (
            "PXD011263",
            "170207_P3_TSQ_SK_MLL_GluC_BR1_t1-2.raw",
            13026,
            46,
            "SRM SIC 453.258,276.145",
            1002,
            0.00039999998989515007,
            4.448087215423584,
        ),
        (
            "PXD014272",
            "190307_PM2_TSQ_MA_ME_yodF_CTR_01.raw",
            3424,
            25,
            "SRM SIC 416.548,318.154",
            856,
            0.0003000000142492354,
            2.8032217025756836,
        ),
        (
            "PXD008606",
            "170103_01FMspik_SRM_03.raw",
            54894,
            895,
            "SRM SIC 411.709,288.203",
            276,
            23.58606719970703,
            0.9281944036483765,
        ),
        (
            "PXD036704",
            "Control7_PermNGlycans_MRM_05192021.raw",
            10643,
            148,
            "SRM SIC 787.42,111",
            172,
            20.001182556152344,
            1.7289190292358398,
        ),
        (
            "PXD036704",
            "Control10_PermNGlycans_MRM_05192021.raw",
            10643,
            148,
            "SRM SIC 787.42,111",
            172,
            20.000900268554688,
            2.1414170265197754,
        ),
        (
            "PXD006054",
            "20160219_jws774_16-459_35315004_WT-1.raw",
            27564,
            411,
            "SRM SIC 300.216,175.119",
            157,
            24.02341651916504,
            265.50897216796875,
        ),
        (
            "PXD020246",
            "iota_sp_gr_1-1.RAW",
            35098,
            363,
            "SRM SIC 330.681,276.155",
            763,
            0.0754166692495346,
            3.5516865253448486,
        ),
    ] {
        let path = public(accession, name);
        let msd = ReaderThermo
            .read(&path, &[], 0, &ReaderConfig::default())
            .unwrap();
        let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
        assert_eq!(cl.size(), chromatograms, "{name}");
        let c = cl.chromatogram(1, true).unwrap();
        assert_eq!(
            (c.identity.id.as_str(), c.default_array_length),
            (id, points),
            "{name}"
        );
        assert_eq!(c.get_time_array().unwrap().data[0], time, "{name}");
        let v = c.get_intensity_array().unwrap().data[0];
        assert_eq!(f64::from(v as f32), value, "{name}");
        let config = ReaderConfig {
            srm_as_spectra: true,
            ..ReaderConfig::default()
        };
        let msd = ReaderThermo.read(&path, &[], 0, &config).unwrap();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        assert_eq!(sl.size(), spectra, "{name}");
        sl.spectrum(spectra - 1, true).unwrap();
    }
}

/// PXD003558 (Q Exactive): every MS2 scan has "MS2 Isolation Offset:" 0.3. The oracle adds it to the
/// window center in 218 of 31697 scans, those whose monoisotopic m/z is further from the reported
/// m/z than the isolation width plus the offset. `convert` and the library do the same.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd003558_isolation_offset_matches_oracle() {
    let path = public("PXD003558", "SILAC_1.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    let list = msd.run.spectrum_list_ptr.clone().unwrap();
    let run = rawbridge::open(&path).unwrap();
    assert_eq!((list.size(), run.len()), (41650, 41650));
    // scan, window center and selected ion of msconvert 3.0.26121
    for (scan, center, selected) in [
        (1991, 507.764483630657, 507.764473561248),
        (1992, 1051.427050769329, 1051.427050769329),
        (2001, 486.529998779297, 486.529998779297),
        (6079, 460.001281738281, 457.885626935416),
        (7433, 708.174621582031, 708.174621582031),
        (20070, 846.670166015625, 844.367192034798),
        (23351, 632.821704089642, 631.253966254170),
    ] {
        let s = list
            .spectrum_with_detail(scan - 1, DetailLevel::FullMetadata)
            .unwrap();
        let p = &s.precursors[0];
        let value = |v: f64, want: f64, what: &str| {
            assert!(
                (v - want).abs() < 1e-9,
                "scan {scan} {what}: {v}, not {want}"
            );
        };
        value(
            p.isolation_window
                .cv_param(MS_isolation_window_target_m_z)
                .value_as()
                .unwrap(),
            center,
            "center",
        );
        value(
            p.selected_ions[0]
                .cv_param(MS_selected_ion_m_z)
                .value_as()
                .unwrap(),
            selected,
            "selected ion",
        );
        let ours = run.get_metadata(scan - 1).unwrap();
        value(
            ours.precursors[0].isolation_target_mz.unwrap(),
            center,
            "library center",
        );
    }
    let reported = rawbridge_thermo::RawFileReader::open_path(&path).unwrap();
    let moved = (0..run.len())
        .filter(|&i| {
            run.get_metadata(i)
                .unwrap()
                .precursors
                .first()
                .is_some_and(|p| {
                    let event = reported.scan_event_at(i).unwrap();
                    p.isolation_target_mz != Some(event.reactions[0].precursor_mz)
                })
        })
        .count();
    assert_eq!(moved, 218);
}

/// RAW formats 57 to 63 through `convert`: spectra, and for the last MS2 scan (with a charge state,
/// where the file has any) the filter string, isolation offset, selected ion m/z and charge from the
/// oracle. The files of PXD000016 to PXD001383 in the first block were not used while the reader
/// was written.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn formats_below_64_ms2_match_oracle() {
    for (accession, name, spectra, scan, text, offset, mz, charge) in [
        (
            "PXD000016",
            "CHOI_150c.RAW",
            2636,
            2627,
            "ITMS + c ESI d Full ms2 536.16@cid35.00 [135.00-550.00]",
            Some(1.0),
            536.163452148438,
            Some(1),
        ),
        (
            "PXD000023",
            "Jason_EHEC_Intracellular_ITRAQ_01_25.RAW",
            3504,
            3502,
            "FTMS + p NSI d Full ms2 373.10@hcd40.00 [100.00-385.00]",
            Some(1.5),
            371.101135253906,
            Some(1),
        ),
        (
            "PXD000117",
            "1709wb9svo5_20exl.RAW",
            2433,
            3849,
            "ITMS + c NSI d Full ms2 430.39@cid35.00 [105.00-875.00]",
            Some(1.0),
            430.391296386719,
            Some(2),
        ),
        (
            "PXD000129",
            "Dredd_2h_N_1_G091212_0933_c_ymv.RAW",
            1899,
            1871,
            "ITMS + c NSI d Full ms2 578.33@cid35.00 [145.00-1170.00]",
            Some(2.0),
            578.32568359375,
            Some(2),
        ),
        (
            "PXD000238",
            "Batch2_BS88112Cancerr1-11.RAW",
            16677,
            16621,
            "ITMS + c NSI d Full ms2 621.71@cid35.00 [160.00-2000.00]",
            Some(1.25),
            621.782836914063,
            Some(13),
        ),
        (
            "PXD000268",
            "110907_DML2_25.RAW",
            1556,
            1528,
            "ITMS + c NSI d Full ms2 418.82@cid35.00 [105.00-850.00]",
            Some(1.0),
            418.817962646484,
            Some(2),
        ),
        (
            "PXD000297",
            "2DE_2DE_10-2D.raw",
            1967,
            1543,
            "ITMS + c NSI d Full ms2 596.62@cid35.00 [150.00-1205.00]",
            Some(1.0),
            596.2392578125,
            Some(2),
        ),
        (
            "PXD000341",
            "B0101213_012.RAW",
            4392,
            3798,
            "ITMS + c NSI d w Full ms2 1582.47@cid35.00 [425.00-2000.00]",
            Some(1.0),
            1582.467407226563,
            Some(3),
        ),
        (
            "PXD000393",
            "SBEP_YSTB_011_09_20Apr10_Sphinx_10-01-08.raw",
            16225,
            16225,
            "ITMS + c NSI d Full ms2 562.05@cid35.00 [140.00-2000.00]",
            None,
            562.049377441406,
            None,
        ),
        (
            "PXD000417",
            "Sato27_080404005149.RAW",
            4447,
            4416,
            "ITMS + c NSI d Full ms2 462.15@cid35.00 [115.00-475.00]",
            Some(1.0),
            462.145935058594,
            Some(1),
        ),
        (
            "PXD000593",
            "23103.RAW",
            5344,
            5344,
            "ITMS + c NSI d Full ms2 439.30@cid35.00 [110.00-890.00]",
            Some(1.0),
            439.299163818359,
            None,
        ),
        (
            "PXD000689",
            "6.RAW",
            2996,
            2994,
            "ITMS + c NSI d Full ms2 448.12@cid35.00 [110.00-460.00]",
            Some(1.0),
            448.119110107422,
            Some(1),
        ),
        (
            "PXD000730",
            "20071023_KcNuc_Subfr_4_41_43.RAW",
            8031,
            6825,
            "ITMS + c NSI d Full ms2 460.25@cid35.00 [115.00-935.00]",
            Some(1.5),
            460.254364013672,
            None,
        ),
        (
            "PXD000763",
            "1-7.RAW",
            3471,
            3471,
            "ITMS + c ESI d Full ms2 391.04@cid35.00 [95.00-1185.00]",
            Some(1.0),
            391.039245605469,
            None,
        ),
        (
            "PXD001020",
            "C4_02.RAW",
            2163,
            2163,
            "ITMS + c NSI d Full ms2 1019.86@cid30.00 [270.00-2000.00]",
            Some(1.5),
            1019.364013671875,
            Some(6),
        ),
        (
            "PXD001101",
            "Harrys_20101126_H3255_3SILAC_Erlotinib_f04.RAW",
            2245,
            1645,
            "ITMS + c NSI d Full ms2 881.79@cid35.00 [230.00-2000.00]",
            Some(1.25),
            881.454284667969,
            Some(3),
        ),
        (
            "PXD001156",
            "Tackett_072010_12.RAW",
            6974,
            6974,
            "ITMS + c ESI d Full ms2 419.05@cid35.00 [105.00-1270.00]",
            Some(1.25),
            419.050628662109,
            None,
        ),
        (
            "PXD001191",
            "Exp3_FLAG_MKRN1-MG132_IP590.RAW",
            16171,
            16171,
            "ITMS + c NSI d w Full ms2 920.78@cid32.00 [240.00-2000.00]",
            Some(1.5),
            920.780883789063,
            None,
        ),
        (
            "PXD001383",
            "35656.RAW",
            8058,
            8058,
            "ITMS + c NSI d Full ms2 464.14@cid35.00 [115.00-940.00]",
            Some(1.0),
            464.144805908203,
            None,
        ),
        (
            "PXD000212",
            "24797.RAW",
            5152,
            5152,
            "ITMS + c NSI d Full ms2 495.07@cid35.00 [125.00-1005.00]",
            Some(1.0),
            495.070739746094,
            None,
        ),
        (
            "PXD000594",
            "ingel_5.RAW",
            3451,
            3449,
            "ITMS + c NSI d Full ms2 428.96@cid35.00 [105.00-440.00]",
            None,
            428.964935302734,
            Some(1),
        ),
        (
            "PXD000874",
            "050802_VanEykJ_ShewngS_MF01.RAW",
            15429,
            15079,
            "ITMS + c NSI d Full ms2 477.28@cid35.00 [120.00-965.00]",
            Some(1.0),
            477.284545898438,
            None,
        ),
        (
            "PXD000967",
            "EH_212216_TN1_MP_11.RAW",
            7677,
            7677,
            "ITMS + c NSI d Full ms2 546.46@cid30.00 [140.00-1650.00]",
            Some(1.5),
            546.461791992188,
            None,
        ),
        (
            "PXD001199",
            "PJ_C_DnaA_Ctr_8.RAW",
            8272,
            8200,
            "ITMS + c NSI d Full ms2 467.77@cid35.00 [115.00-950.00]",
            Some(1.0),
            467.772430419922,
            None,
        ),
        (
            "PXD001340",
            "033010Rlr1mycIIrTopBandp48po4chymo.RAW",
            8427,
            8427,
            "ITMS + c NSI d Full ms2 711.96@cid35.00 [185.00-2000.00]",
            Some(1.450000047684),
            711.957580566406,
            Some(3),
        ),
        (
            "PXD001353",
            "Sample8_AspN.RAW",
            2267,
            1901,
            "ITMS + c NSI d Full ms2 605.35@cid35.00 [155.00-1225.00]",
            Some(2.5),
            605.35107421875,
            Some(2),
        ),
    ] {
        let msd = ReaderThermo
            .read(&public(accession, name), &[], 0, &ReaderConfig::default())
            .unwrap();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        assert_eq!(sl.size(), spectra, "{accession}");
        let s = spectrum_by_scan(&msd, scan);
        assert_eq!(filter(&s), text, "{accession}");
        let p = &s.precursors[0];
        let value = |c: &ParamContainer, id| -> Option<f64> {
            c.has_cv_param(id)
                .then(|| c.cv_param(id).value_as::<f64>().unwrap())
        };
        let found = value(&p.isolation_window, MS_isolation_window_lower_offset);
        assert_eq!(found, offset, "{accession}");
        let ion = &p.selected_ions[0];
        let found = value(ion, MS_selected_ion_m_z).unwrap();
        assert!((found - mz).abs() < 1e-9, "{accession}: {found} {mz}");
        let found = value(ion, MS_charge_state);
        assert_eq!(found, charge.map(f64::from), "{accession}");
    }
}

/// Preamble byte 120 marks supplemental activation: ETD scans with one reaction and the flag are
/// "sa" with a supplemental CID step of energy 0. Enhanced MS1 scans are "E". PXD000192, PXD000474,
/// PXD006767 and the second PXD000312 file were not used while this was written.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn supplemental_activation_and_enhanced_scans_match_oracle() {
    for (accession, name, scan, text) in [
        (
            "PXD000312",
            "Elution_rest_a9.RAW",
            3,
            "ITMS + c NSI d sa Full ms2 403.23@etd100.00 [50.00-1220.00]",
        ),
        (
            "PXD000312",
            "Elution_rest_a3.RAW",
            3,
            "ITMS + c NSI d sa Full ms2 403.18@etd100.00 [50.00-1220.00]",
        ),
        (
            "PXD000192",
            "10.23.11TrypDig2_ETD.RAW",
            323,
            "ITMS + c NSI d sa Full ms2 567.03@etd100.00 [50.00-2000.00]",
        ),
        (
            "PXD000474",
            "110712_15_phospho_10ETDFT_110min.raw",
            23,
            "FTMS + c NSI d sa Full ms2 381.41@etd100.00 [100.00-775.00]",
        ),
        (
            "PXD006767",
            "EFM7_lysargiNase_ETD_22032016.raw",
            2,
            "ITMS + c NSI d sa Full ms2 402.73@etd130.00 [50.00-820.00]",
        ),
    ] {
        let msd = ReaderThermo
            .read(&public(accession, name), &[], 0, &ReaderConfig::default())
            .unwrap();
        let s = spectrum_by_scan(&msd, scan);
        assert_eq!(filter(&s), text);
        let a = &s.precursors[0].activation;
        assert!(a.has_cv_param(MS_electron_transfer_dissociation));
        assert!(a.has_cv_param(MS_supplemental_collision_induced_dissociation));
        let energy = a.cv_param(MS_supplemental_collision_energy);
        assert_eq!(energy.value_as::<f64>().unwrap(), 0.0);
        if accession == "PXD000312" {
            let s = spectrum_by_scan(&msd, 1);
            assert!(filter(&s).starts_with("ITMS + c NSI E Full ms ["));
            assert!(s.has_cv_param(MS_enhanced_resolution_scan));
        }
    }
}

/// The library's activation and the methods in its filter string, against the oracle's activation
/// terms: plain ETD, EThcD, ETciD, and supplemental activation stored as one ETD reaction in
/// formats 63, 64 and 66.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn library_separates_etd_ethcd_and_etcid() {
    use rawbridge::Dissociation as D;
    let lumos = "02309a_GB9-TUM_mod_pY_21_01_01-ETD-1h-R1.raw";
    let lys = "EFM7_lysargiNase_ETD_22032016.raw";
    let phospho = "110712_15_phospho_10ETDFT_110min.raw";
    let etcid = vec![D::Etd, D::SupplementalCid];
    for (accession, name, scan, activation, methods) in [
        ("PXD070496", lumos, 415, vec![D::Etd], "@etd"),
        (
            "PXD070496",
            lumos,
            416,
            vec![D::Etd, D::SupplementalHcd],
            "sa @etd @hcd",
        ),
        ("PXD070496", lumos, 417, etcid.clone(), "sa @etd @cid"),
        ("PXD006767", lys, 2, etcid.clone(), " sa @etd"),
        ("PXD000474", phospho, 23, etcid.clone(), " sa @etd"),
        (
            "PXD000192",
            "10.23.11TrypDig2_ETD.RAW",
            323,
            etcid.clone(),
            " sa @etd",
        ),
        (
            "PXD000312",
            "Elution_rest_a9.RAW",
            3,
            etcid.clone(),
            " sa @etd",
        ),
    ] {
        let run = rawbridge::open(public(accession, name)).unwrap();
        let s = run.get(scan - 1).unwrap();
        assert!(s.native_id.ends_with(&format!(" scan={scan}")));
        assert_eq!(s.precursors[0].activation, activation, "{accession} {scan}");
        let filter = s.filter_string.unwrap();
        for method in methods.split_whitespace() {
            assert!(filter.contains(method), "{accession} {scan}: {filter}");
        }
        assert_eq!(filter.contains(" sa "), methods.contains("sa"), "{filter}");
        assert_eq!(
            filter.contains("@hcd"),
            methods.contains("@hcd"),
            "{filter}"
        );
        assert_eq!(
            filter.contains("@cid"),
            methods.contains("@cid"),
            "{filter}"
        );
    }
}

/// An Orbitrap Astral MS2 scan with two centroids stored out of order: msconvert keeps the stored
/// order, the library returns the peaks in m/z order.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd066701_centroids_stored_out_of_order() {
    let file = "CW0710_OldFAIMS_500pg__RA8_rep2_ch2_DIA200pg.raw";
    let path = public("PXD066701", file);
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    let s = spectrum_by_scan(&msd, 17138);
    let (low, high) = (559.2518310546875, 559.2518920898438);
    let mz = &s.get_mz_array().unwrap().data;
    assert_eq!((mz.len(), &mz[618..620]), (1017, &[high, low][..]));
    let intensity = &s.get_intensity_array().unwrap().data;
    let (of_low, of_high) = (intensity[619], intensity[618]);
    assert!(of_low != of_high);

    let s = rawbridge::open(&path).unwrap().get(17137).unwrap();
    assert_eq!((s.mz.len(), &s.mz[618..620]), (1017, &[low, high][..]));
    assert_eq!(s.intensity[618..620], [of_low as f32, of_high as f32]);
    assert!(s.mz.is_sorted());
}

/// A server's error message inside the centroid list, as an interrupted download left it in a copy
/// of PXD015669 QEHF1_10931_JB.raw (scans 1204 and 1669): the centroids are refused, and the
/// profile, which is stored apart, reads as before. msconvert writes the damaged centroids.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn damaged_centroids_are_refused_and_the_profile_is_read() {
    let good = public("PXD029089", "ACE_0298_JP01.raw");
    let dir = std::env::temp_dir().join(format!("rawbridge-damaged-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("damaged.raw");
    let mut bytes = std::fs::read(&good).unwrap();
    // from the 101st of the 266 centroids of scan 14
    let message = b"<Error><Code>ConnectionClosedException</Code><Message>Premature end of \
        Content-Length delimited message body (expected: 2,879,389,775; received: 53,096,431)\
        </Message><ErrorMessage/><RequestId/></Error>";
    bytes[159_235..159_235 + message.len()].copy_from_slice(message);
    std::fs::write(&path, bytes).unwrap();

    let run = rawbridge::open(&path).unwrap();
    let error = run.get(13).unwrap_err();
    assert!(run.get(14).is_ok());
    let profile = rawbridge::open_with(&path, &library_profiles()).unwrap();
    let profile = profile.get(13).unwrap();
    let expected = rawbridge::open_with(&good, &library_profiles()).unwrap();
    let expected = expected.get(13).unwrap();
    let centroids = rawbridge::open(&good).unwrap().get(13).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(format!("{error:?}").contains("m/z order"), "{error:?}");
    assert_eq!(profile.mz, expected.mz);
    assert_eq!(centroids.mz.len(), 266);
}

/// HCD scans whose isolation window is not around an ion (second reaction tag word 1): all-ion
/// fragmentation (MTBLS3415, MTBLS4938) and windows of 4000 to 5000 m/z on a Q Exactive UHMR. The
/// laser activation in the names of the MSV files is not in the scan: msconvert writes HCD.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn hcd_over_a_range_matches_oracle() {
    let ir = "HCDce2_IT50_R100k_TG0.7_IRMPD35%20ms_1.RAW";
    let small = format!("08202025_NEB_IST30_30S_iso14-19k_{ir}");
    let large = format!("08202025_NEB_IST30_50S_iso19-23k_{ir}");
    let ecoli =
        "07312025_Ecoli-1.3OD_IST30_30S_iso14-19k_HCDce5_IT25_100k_TG0.7_IRMPD25%40ms_5.RAW";
    for (accession, name, scan, text, offset, mz) in [
        (
            "MTBLS3415",
            "arunJ_20210318_o24433_neg_AIF_SOP4_Kar2_1.raw",
            2,
            "FTMS - p NSI Full ms2 853.3500@hcd30.00 [106.7000-1600.0000]",
            746.650024414063,
            853.349975585938,
        ),
        (
            "MTBLS4938",
            "1[Pool1]n-aif_Neg.raw",
            2,
            "FTMS - p ESI Full ms2 1200.0000@hcd25.00 [146.7000-1080.0000]",
            1000.0,
            1200.0,
        ),
        (
            "MSV000100579",
            ecoli,
            1,
            "FTMS + p NSI Full ms2 16500.0000@hcd5.00 [500.0000-40000.0000]",
            2500.0,
            16500.0,
        ),
        (
            "MSV000100578",
            &small,
            1,
            "FTMS + p NSI Full ms2 16500.0000@hcd2.00 [500.0000-40000.0000]",
            2500.0,
            16500.0,
        ),
        (
            "MSV000100578",
            &large,
            1,
            "FTMS + p NSI Full ms2 21000.0000@hcd2.00 [500.0000-40000.0000]",
            2000.0,
            21000.0,
        ),
    ] {
        let msd = ReaderThermo
            .read(&public(accession, name), &[], 0, &ReaderConfig::default())
            .unwrap();
        let s = spectrum_by_scan(&msd, scan);
        assert_eq!(filter(&s), text);
        let p = &s.precursors[0];
        let value = |c: &ParamContainer, id| c.cv_param(id).value_as::<f64>().unwrap();
        for id in [
            MS_isolation_window_lower_offset,
            MS_isolation_window_upper_offset,
        ] {
            assert!((value(&p.isolation_window, id) - offset).abs() < 1e-9);
        }
        let target = value(&p.isolation_window, MS_isolation_window_target_m_z);
        assert!((target - mz).abs() < 1e-9);
        let selected = value(&p.selected_ions[0], MS_selected_ion_m_z);
        assert!((selected - mz).abs() < 1e-9);
        assert!(
            p.activation
                .has_cv_param(MS_beam_type_collision_induced_dissociation)
        );
    }
}

/// ECD on an LTQ FT (format 62): alone, and after two CID steps as MS4. The library names the
/// activation of the MS2 scan.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn msv000081157_ecd_matches_oracle() {
    let ms2 = "20151117-GAS_24m_Tm_G2_F25-1_ECD_1.8_35ms_iso_862_width_6_FT_res100k_wsim_700-1200mz_1020scans.raw";
    for (name, text) in [
        (
            ms2,
            "FTMS + p ESI sid=5.00 Full ms2 865.00@ecd1.80 [235.00-2000.00]",
        ),
        (
            "20160204_GAS_SOL_Tm_ECD_3.2e_20ms_iso_784.0_FT_res200K_318X10scans.raw",
            "FTMS + p ESI Full ms4 786.00@cid0.00 786.00@cid0.00 785.70@ecd3.20 [215.00-2000.00]",
        ),
        (
            "20151208_GAS_G3_6m_F9-2_ECD_4e_60ms_iso_930_3w_FT_res100K_750-1200mz_687scans.raw",
            "FTMS + p ESI sid=10.00 Full ms4 932.00@cid0.00 932.00@cid0.00 932.00@ecd4.00 [200.00-2000.00]",
        ),
    ] {
        let path = public("MSV000081157", name);
        let msd = ReaderThermo
            .read(&path, &[], 0, &ReaderConfig::default())
            .unwrap();
        let s = spectrum_by_scan(&msd, 1);
        assert_eq!(filter(&s), text);
        let ecd = |p: &Precursor| p.activation.has_cv_param(MS_electron_capture_dissociation);
        assert_eq!(s.precursors.iter().filter(|p| ecd(p)).count(), 1);
        // msconvert also lists the two stages that isolated the ion without fragmenting it
        let level = if name == ms2 { 2 } else { 4 };
        assert_eq!(s.precursors.len(), level - 1);
        let s = rawbridge::open(&path).unwrap().get(0).unwrap();
        assert_eq!((usize::from(s.ms_level), s.precursors.len()), (level, 1));
        assert_eq!(s.precursors[0].activation, [rawbridge::Dissociation::Ecd]);
        let last = text
            .split_once("@ecd")
            .unwrap()
            .0
            .rsplit(' ')
            .next()
            .unwrap();
        let mz = s.precursors[0].isolation_target_mz.unwrap();
        assert_eq!(format!("{mz:.2}"), last);
    }
}

/// LCQ Deca XP (format 57): centroid scans, and zoom scans stored as profile.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd000187_lcq_deca_xp_matches_oracle() {
    let path = public("PXD000187", "AV_120522_Bin4_10.raw");
    // as `rawbridge convert`: a scan without a matching instrument configuration is an error
    let config = ReaderConfig {
        unknown_instrument_is_error: true,
        ..ReaderConfig::default()
    };
    let msd = ReaderThermo.read(&path, &[], 0, &config).unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 3176);
    for (scan, text, points, mz, intensity) in [
        (
            1,
            "+ c NSI Full ms [300.00-1600.00]",
            830,
            [300.10968017578125, 303.05377197265625],
            [64983.0, 304465.0],
        ),
        (
            2,
            "+ p NSI d Z ms [608.00-618.00]",
            2000,
            [608.0050048828125, 608.0100048828125],
            [3270.0, 4825.0],
        ),
        (
            5,
            "+ c NSI d w Full ms2 699.74@cid35.00 [180.00-1410.00]",
            251,
            [208.41952514648438, 220.80374145507812],
            [7402.0, 10148.0],
        ),
    ] {
        let s = spectrum_by_scan(&msd, scan);
        assert_eq!(filter(&s), text);
        let found = &s.get_mz_array().unwrap().data;
        assert_eq!(found.len(), points);
        assert!(found.iter().zip(mz).all(|(a, b)| (a - b).abs() < 1e-9));
        assert_eq!(s.get_intensity_array().unwrap().data[..2], intensity);
    }
    // the base peak of the scan index; msconvert writes it 2^32 lower, 155,163,648
    let s = spectrum_by_scan(&msd, 2574);
    assert_eq!(s.get_intensity_array().unwrap().data[225], 4_450_130_944.0);
}

/// The model "LCQ", which msconvert does not know: the library reads it, `rawbridge convert`
/// refuses it as msconvert does. Values from msconvert's `--ignoreUnknownInstrumentError`.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd000233_lcq_is_read_by_the_library_only() {
    let path = public("PXD000233", "sample31.RAW");
    let s = rawbridge::open(&path).unwrap().get(0).unwrap();
    assert_eq!(s.mz.len(), 787);
    assert_eq!(s.mz[..2], [270.28106689453125, 271.9754638671875]);
    assert_eq!(s.intensity[..2], [18365.0, 66321.0]);
    // as `rawbridge convert` reads without `--ignoreUnknownInstrumentError`
    let convert = ReaderConfig {
        unknown_instrument_is_error: true,
        ..ReaderConfig::default()
    };
    let error = ReaderThermo.read(&path, &[], 0, &convert).err().unwrap();
    assert!(
        error.to_string().contains("model(LCQ) name(LCQ)"),
        "{error}"
    );
}

/// The numbers of a spectrum's or chromatogram's arrays.
fn arrays(ptrs: &[BinaryDataArrayPtr]) -> Vec<&[f64]> {
    ptrs.iter().map(|a| &a.data[..]).collect()
}

/// The library names the analyzer msconvert writes for TSQ scans, whose events are templates, and for
/// LCQ scans, whose events name none. "LCQ" is a model msconvert does not know: with
/// `--ignoreUnknownInstrumentError` its analyzer is a linear ion trap, and so it is here.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn library_mass_analyzer_of_tsq_and_lcq_equals_msconvert() {
    for (accession, name, analyzer) in [
        ("PXD020246", "joh_wt2_3-1.RAW", "quadrupole"),
        (
            "PXD064022",
            "122323_HbMu_MRM_Assay_Test_B3.raw",
            "quadrupole",
        ),
        (
            "PXD072595",
            "110724_Plasma_treated_sample_CalCurve_CalH_R02.raw",
            "quadrupole",
        ),
        ("PXD000187", "AV_120522_Bin4_10.raw", "quadrupole ion trap"),
        (
            "PXD000233",
            "sample31.RAW",
            "radial ejection linear ion trap",
        ),
    ] {
        let path = public(accession, name);
        let config = ReaderConfig {
            srm_as_spectra: true,
            ..ReaderConfig::default()
        };
        let msd = ReaderThermo.read(&path, &[], 0, &config).unwrap();
        let list = msd.run.spectrum_list_ptr.clone().unwrap();
        let run = rawbridge::open(&path).unwrap();
        for ours in run.headers().map(|s| s.unwrap()) {
            let theirs = list.spectrum(list.find(&ours.native_id), false).unwrap();
            let theirs = rawbridge::spectrum_from_msconvert(&theirs);
            assert_eq!(
                ours.mass_analyzer, theirs.mass_analyzer,
                "{name} {}",
                ours.native_id
            );
            let got = ours.mass_analyzer.as_ref().map(|a| a.name());
            assert_eq!(got, Some(analyzer), "{name} {}", ours.native_id);
        }
    }
}

/// The library's filter string, dissociation methods and collision energy are msconvert's for the same
/// ion, and so is the isolation width where the event has one.
///
/// Three known differences: msconvert writes no term for proton transfer (PTR), the general
/// "photodissociation" for UVPD, and the ETD reaction time as the collision energy of EThcD and
/// ETciD.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn library_filter_activation_and_energy_equal_msconvert() {
    use rawbridge::Dissociation as D;
    // (accession, file, dissociation methods that must occur)
    let files: &[(&str, &str, &[D])] = &[
        (
            "PXD016766",
            "dq_00096_11cell_90min_sps_A3.raw",
            &[D::Cid, D::Hcd],
        ),
        (
            "PXD021708",
            "PXP0641_pax8xlink_preomics_plusDNA_BLU3_2018_0093.raw",
            &[D::Cid, D::Hcd],
        ),
        ("PXD029089", "ACE_0298_JP01.raw", &[D::Cid]),
        (
            "PXD000023",
            "Jason_EHEC_Intracellular_ITRAQ_01_25.RAW",
            &[D::Cid, D::Hcd],
        ),
        ("PXD000212", "24797.RAW", &[D::Cid]),
        ("PXD000874", "050802_VanEykJ_ShewngS_MF01.RAW", &[D::Cid]),
        ("PXD000238", "Batch2_BS88112Cancerr1-11.RAW", &[D::Cid]),
        ("PXD000187", "AV_120522_Bin4_10.raw", &[D::Cid]),
        (
            "PXD000312",
            "Elution_rest_a9.RAW",
            &[D::Etd, D::SupplementalCid],
        ),
        (
            "PXD070496",
            "02309a_GB9-TUM_mod_pY_21_01_01-ETD-1h-R1.raw",
            &[D::Etd, D::SupplementalHcd],
        ),
        (
            "PXD067389",
            "01_TK_THP-1_pool_ADPr_EThcD_mz400-900_CV-85.raw",
            &[D::Etd, D::SupplementalHcd],
        ),
        ("PXD066683", "240612_HA_64.raw", &[D::Hcd]),
        ("PXD055586", "01_TK_THP-1_ADPr_inSource_26V.raw", &[D::Hcd]),
        (
            "PXD066701",
            "CW0710_OldFAIMS_500pg__RA8_rep2_ch2_DIA200pg.raw",
            &[D::Hcd],
        ),
        (
            "MSV000096510",
            "20220301_OK_75_OK2_50_29_1_neg.raw",
            &[D::Hcd],
        ),
        (
            "MSV000098979",
            "A_1_neg_2100u15c_BEH130_18Jul2025.raw",
            &[D::Hcd],
        ),
        (
            "MSV000102883",
            "Patisiran_modsense_Ms2_4-_UVPD1p3mJ.raw",
            &[D::Uvpd],
        ),
        (
            "MSV000081157",
            "20151117-GAS_24m_Tm_G2_F25-1_ECD_1.8_35ms_iso_862_width_6_FT_res100k_wsim_700-1200mz_1020scans.raw",
            &[D::Ecd],
        ),
        (
            "MSV000081157",
            "20160204_GAS_SOL_Tm_ECD_3.2e_20ms_iso_784.0_FT_res200K_318X10scans.raw",
            &[D::Ecd],
        ),
        (
            "MSV000095009",
            "aLac-333-1_red_1-122p16_8-25fp_CID-PTCR25_120-30_31Jan23_181.raw",
            &[],
        ),
        (
            "PXD072595",
            "110724_Plasma_treated_sample_CalCurve_CalH_R02.raw",
            &[D::Cid],
        ),
        ("PXD020246", "joh_wt2_3-1.RAW", &[D::Cid]),
        ("PXD008606", "170103_01FMspik_SRM_03.raw", &[D::Cid]),
        ("PXD066444", "NB_Q_06_tSIM1.raw", &[D::Hcd]),
    ];
    let ptr = D::Other("proton transfer charge reduction".into());
    let mut wrong = Vec::new();
    for (accession, name, methods) in files {
        let path = public(accession, name);
        let config = ReaderConfig {
            sim_as_spectra: true,
            srm_as_spectra: true,
            ..ReaderConfig::default()
        };
        let msd = ReaderThermo.read(&path, &[], 0, &config).unwrap();
        let list = msd.run.spectrum_list_ptr.clone().unwrap();
        let run = rawbridge::open(&path).unwrap();
        let mut seen = Vec::new();
        // some 500 scans over the run, neighbours together
        let step = (run.len() / 5).max(1);
        let picks = (0..run.len()).filter(|i| i % step < 100);
        let mut bad = std::collections::BTreeMap::new();
        for i in picks {
            let ours = run.get_metadata(i).unwrap();
            let theirs = list.spectrum(list.find(&ours.native_id), false).unwrap();
            let theirs = rawbridge::spectrum_from_msconvert(&theirs);
            let mut check = |field: &'static str, ok: bool, what: String| {
                if !ok {
                    let id = &ours.native_id;
                    bad.entry(field).or_insert((0, format!("{id}: {what}"))).0 += 1;
                }
            };
            check(
                "filter string",
                ours.filter_string == theirs.filter_string,
                format!("{:?} {:?}", ours.filter_string, theirs.filter_string),
            );
            let Some(p) = ours.precursors.first() else {
                continue;
            };
            let target = p.isolation_target_mz.unwrap();
            let q = theirs
                .precursors
                .iter()
                .find(|q| (q.isolation_target_mz.unwrap() - target).abs() < 0.01)
                .unwrap();
            let mut activation = q.activation.clone();
            for method in &mut activation {
                if *method == D::Other("photodissociation".into()) {
                    *method = D::Uvpd;
                }
            }
            let etd = activation.contains(&D::Etd);
            if etd {
                activation.retain(|m| !matches!(m, D::Cid | D::Hcd));
            }
            if activation.is_empty() {
                activation.push(ptr.clone());
            }
            let methods = format!("{:?} {activation:?}", p.activation);
            check("activation", p.activation == activation, methods);
            seen.extend(p.activation.clone());
            if !etd {
                let energy = q.collision_energy.filter(|e| *e > 0.0);
                let energies = format!("{:?} {energy:?}", p.collision_energy);
                check("collision energy", p.collision_energy == energy, energies);
            }
        }
        for method in *methods {
            if !seen.contains(method) {
                bad.insert("not seen", (1, format!("{method:?}")));
            }
        }
        if !bad.is_empty() {
            wrong.push(format!("{accession} {name}: {bad:#?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Which collision energies are normalized, in either source of precursors: the energy the trailer
/// states under "HCD Energy:" (a list, for a stepped one), unless it is also the energy in volts. The
/// two are equal by chance on some scans of a run with a normalized energy (PXD003558 scan 1880).
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn normalized_collision_energies() {
    // (accession, file, scan, energies in msconvert's order, the first being the library's own)
    for (accession, name, scan, energies) in [
        ("PXD003558", "SILAC_1.raw", 1880, vec![(27.0, true)]),
        (
            "MSV000096510",
            "20220301_OK_75_OK2_50_29_1_neg.raw",
            18,
            vec![(30.0, true)],
        ),
        (
            "MTBLS3415",
            "arunJ_20210318_o24433_neg_AIF_SOP4_Kar2_1.raw",
            2,
            vec![(30.0, true)],
        ),
        (
            "MSV000098979",
            "A_1_neg_2100u15c_BEH130_18Jul2025.raw",
            454,
            vec![(20.0, true)],
        ),
        (
            "MSV000100579",
            "07312025_Ecoli-1.3OD_IST30_30S_iso14-19k_HCDce5_IT25_100k_TG0.7_IRMPD25%40ms_5.RAW",
            1,
            vec![(5.0, false)],
        ),
        (
            "MSV000100578",
            "08202025_NEB_IST30_30S_iso14-19k_HCDce2_IT50_R100k_TG0.7_IRMPD35%20ms_1.RAW",
            1,
            vec![(2.0, false)],
        ),
        ("PXD029089", "ACE_0298_JP01.raw", 2, vec![(35.0, false)]),
        // MS2 by CID, 30 as well; only the HCD energy is stated as normalized
        (
            "PXD021708",
            "PXP0641_pax8xlink_preomics_plusDNA_BLU3_2018_0093.raw",
            367,
            vec![(30.0, true), (30.0, false)],
        ),
    ] {
        let path = public(accession, name);
        let mut settings = rawbridge::Settings::default();
        let ours = |s: &rawbridge::Settings| {
            let run = rawbridge::open_with(&path, s).unwrap();
            let s = run.get_metadata(scan - 1).unwrap();
            assert!(s.native_id.ends_with(&format!(" scan={scan}")));
            s.precursors
                .iter()
                .map(|p| {
                    (
                        p.collision_energy.unwrap(),
                        p.collision_energy_is_normalized,
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(ours(&settings), energies[..1], "{accession} reader");
        settings.thermo.precursors = rawbridge::ThermoPrecursors::Msconvert;
        assert_eq!(ours(&settings), energies, "{accession} msconvert");
    }
}

/// The supplemental step's energy, not the ETD reaction time (123.04 ms), is the collision energy
/// of EThcD.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn ethcd_collision_energy_is_the_supplemental_one() {
    let path = public("PXD070496", "02309a_GB9-TUM_mod_pY_21_01_01-ETD-1h-R1.raw");
    let mut settings = rawbridge::Settings::default();
    for precursors in [
        rawbridge::ThermoPrecursors::Reader,
        rawbridge::ThermoPrecursors::Msconvert,
    ] {
        settings.thermo.precursors = precursors;
        let run = rawbridge::open_with(&path, &settings).unwrap();
        for (scan, energy) in [(415, None), (416, Some(28.0)), (417, Some(35.0))] {
            let s = run.get_metadata(scan - 1).unwrap();
            assert_eq!(
                s.precursors[0].collision_energy, energy,
                "{scan} {precursors:?}"
            );
        }
    }
}

/// The trailer's one charge of a scan with several SPS masses is not the first mass's: msconvert
/// writes none. With one SPS mass, and without SPS, it is the ion's. A monoisotopic m/z far from the
/// ion isolated is reset, as msconvert does.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn ms3_charge_and_monoisotopic_mz_are_the_isolated_ions() {
    let count = |accession: &str, name: &str| {
        let run = rawbridge::open(public(accession, name)).unwrap();
        let [mut ms3, mut charged, mut far] = [0usize; 3];
        for s in run
            .headers()
            .map(|s| s.unwrap())
            .filter(|s| s.ms_level == 3)
        {
            let p = &s.precursors[0];
            let shift = p.selected_mz.unwrap() - p.isolation_target_mz.unwrap();
            ms3 += 1;
            charged += usize::from(p.charge.is_some());
            far += usize::from(!(-3.0..=2.5).contains(&shift));
        }
        (ms3, charged, far)
    };
    let sps = count("PXD016766", "dq_00096_11cell_90min_sps_A3.raw");
    assert_eq!(sps, (18089, 0, 0));
    let one = count(
        "MSV000095009",
        "aLac-333-1_red_1-122p16_8-25fp_CID-PTCR25_120-30_31Jan23_181.raw",
    );
    assert_eq!((one.0, one.2), (42, 0));
    assert!(one.1 > 0);
    let chain = count(
        "PXD021708",
        "PXP0641_pax8xlink_preomics_plusDNA_BLU3_2018_0093.raw",
    );
    assert_eq!(chain, (38774, 38774, 0));
}

/// IRMPD, reaction word 29, on an Orbitrap Chromium, which msconvert reads with
/// `--ignoreUnknownInstrumentError` only: `@modeC` in the filter string, and CID with the reaction's
/// energy. The library names the method; 19 is a laser power in percent, no collision energy.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn msv000099804_irmpd_matches_oracle() {
    for (name, text, energy) in [
        (
            "ADH_MS2_IRMPD_19prct.raw",
            "FTMS + p NSI sid=150.00 Full ms2 5900.5000@modeC19.00 [600.0000-8000.0000]",
            19.0,
        ),
        (
            "PK_nTD_IRMPD_3ms_20prct.raw",
            "FTMS + p NSI sid=150.00 Full ms2 7029.0000@modeC20.00 [600.0000-8000.0000]",
            20.0,
        ),
    ] {
        let path = public("MSV000099804", name);
        let msd = ReaderThermo
            .read(&path, &[], 0, &ReaderConfig::default())
            .unwrap();
        let s = spectrum_by_scan(&msd, 1);
        assert_eq!(filter(&s), text);
        let theirs = rawbridge::spectrum_from_msconvert(&s);
        assert_eq!(
            theirs.precursors[0].activation,
            [rawbridge::Dissociation::Cid]
        );
        assert_eq!(theirs.precursors[0].collision_energy, Some(energy));
        let ours = rawbridge::open(&path).unwrap().get(0).unwrap();
        assert_eq!(ours.filter_string.as_deref(), Some(text));
        assert_eq!(
            ours.precursors[0].activation,
            [rawbridge::Dissociation::Irmpd]
        );
        assert_eq!(ours.precursors[0].collision_energy, None);
    }
}

/// The precursor scan of ion-trap MS2 scans is the survey scan, as in msconvert, not the zoom scan
/// recorded between them.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn precursor_scan_is_the_survey_scan_not_the_zoom_scan() {
    for (accession, name, expected) in [
        ("PXD000187", "AV_120522_Bin4_10.raw", 1059),
        ("PXD000297", "2DE_2DE_10-2D.raw", 340),
        ("PXD000594", "ingel_5.RAW", 1479),
    ] {
        let path = public(accession, name);
        let msd = ReaderThermo
            .read(&path, &[], 0, &ReaderConfig::default())
            .unwrap();
        let list = msd.run.spectrum_list_ptr.clone().unwrap();
        let run = rawbridge::open(&path).unwrap();
        let mut ms2 = 0;
        let headers = run.headers().map(|s| s.unwrap());
        for ours in headers.filter(|s| s.ms_level == 2) {
            let theirs = list.spectrum(list.find(&ours.native_id), false).unwrap();
            assert_eq!(
                ours.precursors[0].spectrum_ref.as_deref(),
                Some(theirs.precursors[0].spectrum_id.as_str()),
                "{name} {}",
                ours.native_id
            );
            ms2 += 1;
        }
        assert_eq!(ms2, expected, "{name}");
    }
}

/// The spectra of a photodiode array detector are counted as left out.
#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn pda_spectra_are_reported_as_excluded() {
    let path = public("MSV000096510", "20220301_OK_75_OK2_50_29_1_neg.raw");
    let run = rawbridge::open(&path).unwrap();
    assert_eq!(run.len(), 4780);
    let report = run.read_report();
    let pda = report.excluded.iter().find(|(why, _)| why.contains("PDA"));
    assert_eq!(pda.map(|(_, n)| *n), Some(10801), "{:?}", report.excluded);
}
