# filters: lockmassRefiner (S5-lockmass)

Two filters share the name: `--filter lockmassRefiner` (spectra) and `--chromatogramFilter lockmassRefiner` (chromatograms, last section).

Source: `crates/filters/src/spectrum/lockmass_refiner.rs`, ported from pwiz `SpectrumList_LockmassRefiner.cpp` and `filterCreator_lockmassRefiner` at ed8dc8a.

## Non-Waters input: same as pwiz

For every list that is not a Waters raw reader list, pwiz (and the clone) prints `Warning: lockmass refinement for spectrum data was requested, but is unavailable for non-Waters input data. ` to stderr, adds no processing method, and returns the inner spectra with binary data and the wrapper's data processing. In mzML each spectrum then carries `dataProcessingRef` (the default processing id). This is the only output change. The parity cells `pwiz-mzml-*::filter-lockmassRefiner` (Waters-derived mzML included) take this path.

## Waters raw input

The Waters reader implements `WatersLockmassSpectrumList` (`crates/rawbridge/src/adapters/waters/spectrum_list.rs`) and registers its list with `register_waters_lockmass_downcast` at start-up. The filter then records `MS:1001485 m/z calibration` plus the userParam `Waters lockmass correction` and routes spectra through the reader. pwiz calls MassLynx (`ApplyLockMass`) there. The reader computes the correction itself (`RawData::lock_mass_factors`), by a rule found only from what pwiz 3.0.26121 writes: `lmgt.inf` (a factor per lock mass scan) and the corrected spectra, on real runs and on made-up lock mass scans.

1. For each scan of the lock mass function, the points of all its scans within 5 minutes are summed (equal single-precision m/z).
2. Within the reference m/z +- `tol`, the measured m/z is the centroid of the tallest peak: the contiguous points higher than 20% of the way from its foot to its top, weighted by the height above that level.
3. The factor is reference / measured (the measured m/z in single precision), linear in retention time between lock mass scans.
4. A lock mass scan whose peak is weak gets no factor, as in pwiz (the first scan of ATEHLSTLSEK_profile.raw, 231 counts). pwiz's exact limit is not known: up to 900 summed counts it never used a peak, and it used every one of at least 1100 counts per summed scan. The reader leaves out peaks up to 900 counts, uses those from 2200 per scan, and refuses the run in between.
5. All m/z, the selected ion m/z and the isolation target are multiplied by it. Intensities and chromatograms stay as they are.

| Data | Factors equal to pwiz's | Largest difference |
|---|---|---|
| 30 made-up peak shapes | within 0.15 ppm | 0.15 ppm |
| PXD028735 SYNAPT XS run A (used to find the rule) | 66 of 86 | 0.12 ppm |
| PXD028735 run B | 66 of 87 | 0.24 ppm |

**Corrected spectra against pwiz: median m/z difference 0.000 ppm, largest 0.21 ppm** (1.39 million non-zero points in windows of runs A and B). Cause: pwiz rounds the measured lock mass to single precision, where one step is 0.11 ppm at m/z 556. The reader rounds too, but its centroid differs slightly from pwiz's, so it sometimes lands on a neighbouring value. The factors above therefore differ by whole steps.

Refused, because no pwiz output shows a rule: a run without a lock mass function, centroid data or a centroid lock mass function (the rule fits only 23 of 33 factors of PXD084819), data stored already calibrated, SONAR, MRM functions, a spectrum whose polarity differs from the lock mass function's, a reference m/z without a peak, and a weak lock mass peak (rule 4). pwiz itself returns uncorrected spectra without a warning in some of these (PXD026505, HDMSe_Short_noLM, Minimal_DDA).

`peakPicking` vendor mode 8 (vendor centroiding after lockmass) is not supported: there `peakPicking vendor` runs the local maximum picker ([DIFFERENCES.md](../DIFFERENCES.md#vendor-peak-picking)). `spectrum_centroided` on the refiner is no longer called by the peak picker.

## Chromatogram filter: same as pwiz

Source: `crates/filters/src/chromatogram/lockmass_refiner.rs`, ported from pwiz `ChromatogramList_LockmassRefiner.cpp` and `filterCreator_lockmassRefiner` in `ChromatogramListFactory.cpp` at ed8dc8a.

**The filter changes no chromatogram data, in pwiz or here.** pwiz hands the lockmass m/z values and tolerance to `ChromatogramList_Waters::chromatogram`, which never reads them and makes no MassLynx lockmass call. Nothing therefore has to fail closed. What it does:

- Every chromatogram gets the wrapper's data processing (`dataProcessingRef` in mzML). This is the only change in mzML output.
- For a Waters raw list that data processing also records `m/z calibration` / `Waters lockmass correction`. mzML output does not show it, because the spectra's data processing with the same id is written; `--text` output does. The record is pwiz's: no m/z was corrected.
- For any other list, including a Waters list below another chromatogram filter, it prints `Warning: lockmass refinement for chromatogram data was requested, but is unavailable for non-Waters input data. `
- `mz`, `mzNegIons` (default: `mz`) and `tol` must all be positive. Otherwise the conversion fails with `[ChromatogramListFactory::wrap()] Error creating filter.` The spectrum filter differs: it accepts `mzNegIons` alone.

Checked against pwiz 3.0.26121 with `lockmassRefiner mz=615.38 tol=0.1` on ATEHLSTLSEK_profile.raw, 091204_NFDM_008.raw, 160109_Mix1_calcurve_070.raw (MRM) and 160109_Mix1_calcurve_070.mzML, and after `index 0-3`: every spectrum and chromatogram matches (tier A or B), and so do the warnings and the `mz=0` error.

`ChromatogramList_LockmassRefinerTest.cpp` is ported as `waters_reference.rs` `chromatogram_lockmass_refiner`, with one change. pwiz never runs the test's body: its Jamfile passes 091204_NFDM_008.raw and the body only takes ATEHLSTLSEK_profile.raw. Run, its first assertion (the whole document equals the lockmass-corrected target) could not hold, because this filter leaves the spectra uncorrected (the target's m/z are shifted by 2.2 ppm; the test's precision is 1e-6). The port asserts that the chromatograms equal the target's and that the spectra differ.
