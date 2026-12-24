# reader-uimf

UIMF input (`crates/rawbridge/src/adapters/uimf`, cargo feature `uimf`): the SQLite-based ion mobility TOF format
of Pacific Northwest National Laboratory (PNNL). The pwiz code is ported; the calls it makes to UIMFLibrary.dll are
answered from the SQLite tables, read by rawbridge-bruker's SQLite reader. How the library computes m/z, bin spacing
and drift time was taken from the source of PNNL's open UIMF-Library (ECL-2.0); no code was copied.

## Evidence

`crates/rawbridge/tests/uimf_public_data.rs` compares every spectrum, the TIC and the run metadata with
pwiz 3.0.26121 output at 64-bit, with no differences at a relative tolerance of 1e-10:

| File | Spectra | Covers |
| --- | --- | --- |
| pwiz `BSA_10ugml_CID.UIMF` | 547 | legacy tables, MS1 and MS2 frames, `PressureBack` |
| PNNL `9pep_mix_1uM_4bit_50_12Dec11_encoded.uimf` | 360 | multiplexed acquisition, `RearIonFunnelPressure` |
| PNNL `QC_Shew_16_01_Run-3_25Jul16_Oak_16-03-14_Excerpt.uimf` | 6172 | `Frame_Params` and `Global_Params` tables |
| six variants of the BSA file (`uimf_public/derive.py`) | 547 each | rows out of order; frame types 3 and 4; bin width and TOF correction time; residual calibration coefficients; which pressure normalises the drift time; scans with an empty blob |

The variants are not instrument files: they show what pwiz does with those values, not that such files exist.

## pwiz behaviour kept

These follow msconvert and may surprise a user of the data:

- **Drift times can be wrong by a constant factor.** They are normalised to 4 Torr with the frame's pressure taken
  as Torr. In `BSA_10ugml_CID.UIMF`, `PressureBack` is about 378, evidently mTorr, so its drift times come out about
  100 times too small. A pressure above 100 (UIMF-Library's own limit for mTorr) prints one warning on stderr,
  which msconvert does not.
- **Residual calibration is not applied.** m/z uses `CalibrationSlope` and `CalibrationIntercept` only; the
  coefficients `a2` to `f2` are ignored.
- **Zero intensity points lie very close to their peaks**, about 0.005 of a TOF bin away: pwiz passes the m/z where
  UIMFLibrary expects a bin number.
- **MS2 spectra carry a placeholder precursor**: the middle of the scan window as selected ion, with CID assumed.
- `--combineIonMobilitySpectra` has no effect.

## Fails closed

- Frame type 0 (MS1 in older files): pwiz fails with "invalid frame type".
- No `Frame_Parameters` table: pwiz lists the spectra from it.
- `Frame_Parameters` funnel pressures above 100 (mTorr) when a frame's drift time uses them: msconvert divides them
  by 1000 in every frame but the first, so its own drift times disagree between frames.
- A pressure used for the drift time that is negative or not a number, or a NULL `PressureBack`; a NULL intensity
  blob; a frame stored twice, or a parameter stored twice with different values. msconvert fails on the NULLs, and writes negative or unnormalised drift times for the others.
- TOF intensity types other than ADC; pressure units other than Torr when a pressure is used; a missing start time; a TOF bin beyond the end of the range. No public file verifies these.

## Read with a warning (2026-12-24)

What no spectrum needs does not refuse a run. It is left out, with one warning per cause that names it
(stderr, and `ReadReport.notes` in the library):

- The run's start time, when `DateStarted` is absent or in another format.
- A `NumFrames` that differs from the stored frames (a run stopped early, an excerpt): the stored ones are read.
- The TIC chromatogram leaves out scans without a stored TIC, and frames without scans may lack parameters.

## Memory

Spectra are read one at a time. Opening a file reads it twice, once to check its structure and once to list the scans.
