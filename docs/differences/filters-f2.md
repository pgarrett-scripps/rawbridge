# filters (S3-F2: titleMaker, zeroSamples, ETDFilter, MS2Denoise)

Measured against pwiz 3.0.26121 (`ed8dc8a`). Every item below is a case where pwiz has undefined
behaviour (out-of-range reads, null pointer dereferences); rawbridge-filters fails the file instead of
guessing.

- **zeroSamples addMissing on a spectrum with one sample (parity cells
  `pwiz-mzml-bruker-pasef-6frames::filter-zeroSamples-addMissing`, `::f2-zeroSamples-addMissing-3`:
  not tier A).** pwiz `ZeroSampleFiller::fill` reads `x[1]` past the end of a one-element array
  and extrapolates from whatever is on the heap: the oracle writes zero samples at m/z
  ±2.549e60, ±5.098e60, ... around the one real sample (measured on the PASEF MS1 scans
  `frame=6 scan=39` etc.). It also reads `y[end]` / `x[i-1]` when the last sample is still
  non-zero after the forward pass (non-increasing m/z). rawbridge-filters fails the file with
  `[SpectrumList_ZeroSamplesFilter] Error filtering intensity data: [ZeroSampleFiller::fill()] sample rate cannot be inferred at the array end`
  (exit 1; oracle exit 0). Cause: heap garbage cannot be reproduced. With the oracle's garbage
  value substituted (scratch build only), every other spectrum of those cells matched; see the
  S3-F2 report.
- **MS2Denoise on MSn spectra without precursors (parity cells
  `pwiz-mzml-bruker-pasef-6frames::filter-MS2Denoise`, `::f2-MS2Denoise-*`: exit codes match,
  output differs).** pwiz indexes `precursors[0]` on an empty vector; the oracle crashes
  (`[SpectrumWorkerThreads::ctor] unknown exception`, exit 1) after writing the mzML header, so
  a truncated output file is left behind. rawbridge-filters fails with
  `[MS2NoiseFilter] MSn spectrum "frame=1 scan=1" has no precursor` (exit 1) and the converter
  writes no file.
- **Spectra without an m/z or intensity array.** zeroSamples, MS2Denoise and ETDFilter dereference
  `getMZArray()` / `getIntensityArray()` unchecked (crash in pwiz). rawbridge-filters returns a runtime
  error naming the spectrum.
- **m/z and intensity arrays of different length.** MS2Denoise and ETDFilter erase by index in both
  arrays and would run past the shorter one. rawbridge-filters returns a runtime error.
- **ETDFilter with a negative tolerance** can make a removal window inverted (`erase(first > last)`,
  undefined). rawbridge-filters returns `[PrecursorMassFilter] inverted removal window`.

Faithful behaviours that differ from the help text (kept, because the oracle does the same):

- `MS2Denoise`: `multicharge_fragment_relaxation` defaults to false (the help says true).
- `zeroSamples addMissing` without `=N`: pwiz stores -1 as `size_t` and loops `j <= (int)count`,
  so nothing is inserted (the help says the spectrum is filled completely).
- `zeroSamples removeExtra=N` is rejected as `unknown mode "removeExtra"` (the `=N` is stripped
  after the remove-mode test).
- `titleMaker`: `<PrecursorSpectrumId>` stays literal when the first precursor has neither a
  spectrum ID nor an external spectrum ID; `<ScanStartTime...>` and `<IonMobility>` stay literal
  for spectra without scans. `<SourcePath>` for Bruker FID and SCIEX T2D joins location and name
  with `\` (the oracle is a Windows build).
