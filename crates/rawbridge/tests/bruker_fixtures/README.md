# reader-bruker test fixtures

Slices of public timsTOF runs, each released under CC0 (Creative Commons Public Domain) on
PRIDE. Each slice keeps a contiguous range of frames of the original run, renumbered from 1,
with the frame blocks of `analysis.tdf_bin` copied byte for byte. ddaPASEF frames whose
precursors come from an MS1 frame before the range are left out. `chromatography-data.sqlite`
is not included. The slices were cut by `../tools/slice_tdf.py`. The `.perscan.tsv` and
`.combined.tsv` files are per-frame digests (`../tools/oracle_digest.py`) of pwiz msconvert
3.0.26121 (`proteowizard/pwiz-skyline-i-agree-to-the-vendor-licenses:3.0.26121-ed8dc8a`). The
oracle was run on the slice with `--mzML`, and with `--mzML --combineIonMobilitySpectra`.

| Fixture | Source (PRIDE file) | Instrument, mode | Frames kept | Source `analysis.tdf` SHA-256 |
| --- | --- | --- | --- | --- |
| `PXD036134_EV1106_frames_327-343.d` | PXD036134, `210903_EV1106_30SPD_DDA_HeLaYeast_50ng15p625ng_1_S1-C1_1_587.d.zip` | timsTOF Pro 2, ddaPASEF, schema 3.5 | 327-343. Frame 341 (slice frame 15) has no peaks as acquired. | `f79eb0792cead0578acdaffc30f7ca71ba12db963ab92707d2d932ccf9e810c9` |
| `PXD070049_Ultra_ddaPASEF_frames_7521-7536.d` | PXD070049, `LFQ_Ultra_PASEF_15min_250pg_Condition_A_REP1.d.zip` | timsTOF Ultra, ddaPASEF, schema 3.8 | 7521-7536, without 7522-7525 | `86d746f8d6514424aacc0ad1a158027a0d1d5c1013f6ab52f4cf8d507255e6f6` |
| `PXD039066_SCP_ddaPASEF_frames_12033-12049.d` | PXD039066, `Diluted_Peptides_HeLa.zip` member `HeLa_Con7_156pg_R2_I50_L25_Slot1-46_1_3164.d` | timsTOF SCP, ddaPASEF, schema 3.7 | 12033-12049, without 12034-12035 | `f0439b70b58ed96d50c902fef9a63453da8df732441a1f2c29326c9f85e722d1` |

Do not regenerate or edit these files to make a test pass. A mismatch means the reader is
wrong, or the expectation was never justified.
