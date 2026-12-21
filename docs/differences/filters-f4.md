# Differences: filters MS2Deisotope, scanSumming, chargeStatePredictor (unit S3-F4)

Reference: ProteoWizard msconvert 3.0.26121 at `ed8dc8a`. Code:
`crates/filters/src/spectrum/{ms2_deisotope,scan_summing,charge_state_predictor}.rs` and their
submodule directories.

## Measured output differences

None caused by these filters. Measured 2026-12-16 in a scratch build (`clone/integration` + this branch +
`clone/s1-mzml-read` with the mzML reader registered + `clone/s0-parity`), on the 12 pwiz-corpus mzML
fixtures: 148 cells with a cached oracle (all default-argument cells plus the argument-form cells below on
7 fixtures; the other 79 argument-form cells on agilent, bruker-pasef, bruker-tsf, ltqvelos and waters-mse
were still being seeded).

- 119 cells tier A on every spectrum, chromatogram and metadata list, and the image's `msdiff` agrees,
  once the reader's own `sourceFile/@location` is masked (`file:////home/...` with four slashes against
  the oracle's `file:///Z:\in`; the harness's mask expects three). That difference belongs to the mzML
  reader or composition root and is in every cell.
- 28 error cells (bad keyword, minCharge > maxCharge, unused key=value, leftover text) are tier C: same
  exit code and same message.
- 1 cell, `bruker-pasef-6frames::scanSumming`: both sides fail the run with the same pwiz error
  (`ms2 index points to null precursorGroupPtr`, exit 1), but the oracle leaves a partial mzML (header
  up to `<spectrumList>`) and the candidate leaves no file. That is the converter's error handling
  (rawbridge_cli::convert), not the filter.

Argument-form cells (not in the shared manifest; proposed to the coordinator):

```toml
[cellset.filters-s3f4]
cells = [
  { id = "f4-MS2Deisotope", kind = "filter", args = ["--filter", "MS2Deisotope"] },
  { id = "f4-MS2Deisotope-hires", kind = "filter", args = ["--filter", "MS2Deisotope hi_res"] },
  { id = "f4-MS2Deisotope-hires-legacy", kind = "filter", args = ["--filter", "MS2Deisotope hi_res 0.01"] },
  { id = "f4-MS2Deisotope-hires-mzTol", kind = "filter", args = ["--filter", "MS2Deisotope hi_res mzTol=0.01"] },
  { id = "f4-MS2Deisotope-Poisson", kind = "filter", args = ["--filter", "MS2Deisotope Poisson"] },
  { id = "f4-MS2Deisotope-Poisson-charges", kind = "filter", args = ["--filter", "MS2Deisotope Poisson minCharge=2 maxCharge=5"] },
  { id = "f4-MS2Deisotope-err-keyword", kind = "filter", args = ["--filter", "MS2Deisotope foo"] },
  { id = "f4-MS2Deisotope-err-charges", kind = "filter", args = ["--filter", "MS2Deisotope Poisson minCharge=4"] },
  { id = "f4-scanSumming", kind = "filter", args = ["--filter", "scanSumming"] },
  { id = "f4-scanSumming-tols", kind = "filter", args = ["--filter", "scanSumming precursorTol=0.5 scanTimeTol=30 ionMobilityTol=0.05"] },
  { id = "f4-scanSumming-wide", kind = "filter", args = ["--filter", "scanSumming precursorTol=2000 scanTimeTol=0 ionMobilityTol=0"] },
  { id = "f4-scanSumming-sumMs1", kind = "filter", args = ["--filter", "scanSumming sumMs11"] },
  { id = "f4-scanSumming-err", kind = "filter", args = ["--filter", "scanSumming foo=1"] },
  { id = "f4-chargeStatePredictor", kind = "filter", args = ["--filter", "chargeStatePredictor"] },
  { id = "f4-chargeStatePredictor-override", kind = "filter", args = ["--filter", "chargeStatePredictor overrideExistingCharge=true"] },
  { id = "f4-chargeStatePredictor-override-fixed", kind = "filter", args = ["--filter", "chargeStatePredictor overrideExistingCharge=true minMultipleCharge=3 maxMultipleCharge=3 singleChargeFractionTIC=0.5"] },
  { id = "f4-chargeStatePredictor-maxKnown", kind = "filter", args = ["--filter", "chargeStatePredictor maxKnownCharge=1 maxMultipleCharge=4"] },
  { id = "f4-chargeStatePredictor-makeMS2", kind = "filter", args = ["--filter", "chargeStatePredictor overrideExistingCharge=true makeMS2=true"] },
  { id = "f4-chargeStatePredictor-err", kind = "filter", args = ["--filter", "chargeStatePredictor foo"] },
]
```

## pwiz behaviour reproduced on purpose

- `MS2Deisotope`: the tolerance is constructed before `hi_res` is read
  (`MZTolerance mzt(hires ? 0.01 : 0.5)` with `hires` still false), so the default is 0.5 m/z in every
  mode. The help text's 0.01 default for `hi_res` is never applied.
- `MS2Deisotope`: the legacy `hi_res <number>` form is accepted only as the first token after `hi_res`
  (pwiz's `whileLoopCnt == 0`), and keywords are not tied to modes (`Poisson mzTol=0.3` is accepted and
  `mzTol` is then unused). Its processing method is empty (pwiz's `describe` is all comments), so an
  empty `processingMethod` with only `order` and `softwareRef` is appended.
- `MS2Deisotope` Markey mode: intensities are ordered with MSVC `std::sort` (`msvc_sort`), so ties
  resolve as on the Windows oracle. Poisson mode reproduces the chain building, KL and SSE scoring
  exactly, including chains that are copied before extension.
- `scanSumming`: the token `sumMs1` is parsed as `parseKeyValuePair<bool>(arg, "sumMs1", false)`: the
  value is the text right after the token, cast with pwiz's `lexical_cast<bool>` (false only for `0` or
  `false`). So `sumMs11` is true, `sumMs10` is false and `sumMs1=false` is **true** (the value text is
  `=false`). The scan time tolerance is compared with the raw `scan start time` value whatever its unit.
  Groups are keyed by precursor m/z in a `std::map`, so a new group with the same m/z as an existing key
  replaces it in the search map (the old group still produces its spectrum). Median scan time, ion
  mobility and precursor m/z are written with `lexical_cast<string>` (17 significant digits, e.g.
  `20.100000000000001`). The output spectra keep their input `dataProcessingRef` (pwiz never sets
  `dataProcessingPtr` here) while the method is still added to the list's data processing.
- `scanSumming`: an MS2 spectrum (ms level > 1) without a selected ion m/z is in no group and fails the
  run with `[SpectrumList_ScanSummer::spectrum()] Error summing precursor sub-scans: ms2 index points to
  null precursorGroupPtr`, as on the oracle (Bruker PASEF fixture).
- `chargeStatePredictor`: the "remove possible charge states if overriding" branches in pwiz can never
  run (overriding already erased all charge params), and they are left out. The charge-param erase loop
  keeps pwiz's order of "old charge state" userParams. Peaks are ordered by m/z with `msvc_sort`. Adds no
  processing method and leaves `dataProcessingRef` alone.
- `chargeStatePredictor` ETD SVM: multiply charged spectra with ETD activation (and `makeMS2=false`) are
  classified with pwiz's nine embedded LIBSVM models. The models are pwiz's base64 strings verbatim
  (`charge_state_predictor/models/*.b64`), decoded at first use with a base64 and zlib decoder written
  for this crate (Adler-32 verified) and read from the boost text archive. Prediction is a port of
  LIBSVM 3.0 `svm_predict_probability`. All 43 cases of `SpectrumList_ChargeStateCalculatorTest.cpp`
  (10 of them ETD SVM cases) pass. `makeMS2=true` is the simple MakeMS2 intensity ratio; it never uses
  the SVM.

## Possible last-bit differences (none measured)

- ETD SVM probabilities use `exp`, and Poisson deisotoping uses `exp`, `pow` and `log10`, from the
  platform C library; the oracle uses Wine's CRT. A result could only change if a probability sits within
  one ulp of the 0.98 threshold, or a KL/SSE score within one ulp of its cutoff.
- The model archives store doubles with 17 significant digits; Rust's parser is correctly rounded.

## Fail-closed deviations (pwiz behaviour undefined)

Each of these inputs crashes pwiz or has undefined behaviour. The port returns a runtime error instead.

- `MS2Deisotope`: an MSn spectrum with a selected ion but no m/z or intensity array (pwiz dereferences a
  null pointer); Markey mode with m/z and intensity arrays of different lengths (pwiz reads past the
  shorter one).
- `scanSumming`: a spectrum with a precursor m/z but no scan (pwiz reads `scans[0]`); a summed spectrum
  whose first precursor has no selected ion; m/z or intensity arrays that are not among the first two
  binary arrays (pwiz's extra-array removal could erase them); a sub-scan without arrays or with fewer
  intensities than m/z values.
- `chargeStatePredictor` ETD SVM: if rounding ever produced a feature count other than 45, pwiz would
  read past `featureScale` (its size check is a compiled-out `BOOST_ASSERT`); the port errors.

## Not covered

- MS2 spectra with ETD activation in the corpus that reach the SVM are only those of
  `pwiz-mzml-thermo-bsa-ft-etd` with `overrideExistingCharge=true`; the unit tests cover 10 more
  spectra from the pwiz test.
