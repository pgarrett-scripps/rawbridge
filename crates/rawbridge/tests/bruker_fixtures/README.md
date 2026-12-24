# reader-bruker test fixtures

Slices of public timsTOF runs, each released under CC0 (Creative Commons Public Domain) on
PRIDE or MassIVE. Each slice keeps a contiguous range of frames of the original run, renumbered from 1,
with the frame blocks of `analysis.tdf_bin` copied byte for byte. ddaPASEF frames whose
precursors come from an MS1 frame before the range are left out. `chromatography-data.sqlite`
is not included. The slices were cut by `../tools/slice_tdf.py`. The `.perscan.tsv` and
`.combined.tsv` files are per-frame digests (`../tools/oracle_digest.py`) of pwiz msconvert
3.0.26121 (`proteowizard/pwiz-skyline-i-agree-to-the-vendor-licenses:3.0.26121-ed8dc8a`). The
oracle was run on the slice with `--mzML`, and with `--mzML --combineIonMobilitySpectra`.

| Fixture | Source | Instrument, mode | Frames kept | Source `analysis.tdf` SHA-256 |
| --- | --- | --- | --- | --- |
| `PXD036134_EV1106_frames_327-343.d` | PXD036134, `210903_EV1106_30SPD_DDA_HeLaYeast_50ng15p625ng_1_S1-C1_1_587.d.zip` | timsTOF Pro 2, ddaPASEF, schema 3.5 | 327-343. Frame 341 (slice frame 15) has no peaks as acquired. | `f79eb0792cead0578acdaffc30f7ca71ba12db963ab92707d2d932ccf9e810c9` |
| `PXD070049_Ultra_ddaPASEF_frames_7521-7536.d` | PXD070049, `LFQ_Ultra_PASEF_15min_250pg_Condition_A_REP1.d.zip` | timsTOF Ultra, ddaPASEF, schema 3.8 | 7521-7536, without 7522-7525 | `86d746f8d6514424aacc0ad1a158027a0d1d5c1013f6ab52f4cf8d507255e6f6` |
| `PXD039066_SCP_ddaPASEF_frames_12033-12049.d` | PXD039066, `Diluted_Peptides_HeLa.zip` member `HeLa_Con7_156pg_R2_I50_L25_Slot1-46_1_3164.d` | timsTOF SCP, ddaPASEF, schema 3.7 | 12033-12049, without 12034-12035 | `f0439b70b58ed96d50c902fef9a63453da8df732441a1f2c29326c9f85e722d1` |
| `PXD037766_SyS_frames_601-611.d` | PXD037766, `20220923_TIMS03_PaSk_SA_4prot_200fmol_Evo05_3min_IM0713_classical_SyS_4MS_wCE_S4-G3_1_32594.d.zip` (zip SHA-256 `85686b38dd7da8c549ed0ec78bb6a01970d4eec9e01718fd8984c9f0284665fa`) | timsTOF Pro, Synchro-PASEF (927 windows per group over 927 scans), schema 3.6 | 601-611 | `06d0ec5eb1d9520a2aaf8368334a454ae002ef24040aee01f14f9977f907b269` |
| `PXD036594_prm_frames_3204-3224.d` | PXD036594, `prm.zip` member `prm/PRM_PQ500-C5eq_100min_Slot2-39_1_4830.d` (read by HTTP range requests: the member's `analysis.tdf` whole, the first 445432369 bytes of `analysis.tdf_bin`) | timsTOF Pro, prm-PASEF (MsMsType 10), schema 3.5 | 3204-3224 | `61a9580cffb13d40703b9fd61a5b7e2bf84d7701e4a95307c524604a54b52e6d` |
| `MSV000098263_recalibrated_frames_163-172.d` | MassIVE MSV000098263, `raw/Reframw-Tof-raw/P1-D2_A.d` | timsTOF Pro 2, ddaPASEF, schema 3.8, recalibrated: `calibration.sqlite` with 3 states (m/z ModelType 1), cut to the kept frames | 163-172 | `5ba951b2dd64518abd25b39b8a95ade3978a516c7f648571d8197f27c49b7810`; `calibration.sqlite` `cb882e8516c2123b640cb0baba28dc17b628ed43838955e2737c8dd387d2c376` |

The oracle was run on a writable copy of the recalibrated slice: Bruker's library ignores
`calibration.sqlite` in a read-only folder, without a message.

Do not regenerate or edit these files to make a test pass. A mismatch means the reader is
wrong, or the expectation was never justified.

`lc_traces/chromatography-data.sqlite` is not from a run: five made-up LC traces, three of which cannot be
written (unknown unit, unknown type, a cut chunk). The tests put it beside a run to check that these
are left out and the spectra are still read.
