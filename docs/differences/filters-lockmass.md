# filters: lockmassRefiner (S5-lockmass)

Two filters share the name: `--filter lockmassRefiner` (spectra) and `--chromatogramFilter lockmassRefiner` (chromatograms, last section).

Source: `crates/filters/src/spectrum/lockmass_refiner.rs`, ported from pwiz `SpectrumList_LockmassRefiner.cpp` and `filterCreator_lockmassRefiner` at ed8dc8a.

## Non-Waters input: same as pwiz

For every list that is not a Waters raw reader list, pwiz (and the clone) prints `Warning: lockmass refinement for spectrum data was requested, but is unavailable for non-Waters input data. ` to stderr, adds no processing method, and returns the inner spectra with binary data and the wrapper's data processing. In mzML each spectrum then carries `dataProcessingRef` (the default processing id). This is the only output change. The parity cells `pwiz-mzml-*::filter-lockmassRefiner` (Waters-derived mzML included) take this path.

## Waters raw input: a reference m/z fails closed

The Waters reader implements `WatersLockmassSpectrumList` (`crates/rawbridge/src/adapters/waters/spectrum_list.rs`) and registers its list with `register_lockmass_downcast` at start-up. The filter then records `MS:1001485 m/z calibration` plus the userParam `Waters lockmass correction` and routes spectra through the reader. pwiz calls MassLynx (`ApplyLockMass`) there. That correction is not reconstructed, so a non-zero reference m/z is a runtime error. The pwiz test `SpectrumList_LockmassRefinerTest.cpp` needs the correction and is not ported.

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
