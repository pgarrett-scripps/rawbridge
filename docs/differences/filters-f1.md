# Differences: filters threshold, mzWindow, mzShift, mzPresent (unit S3-F1)

Reference: ProteoWizard msconvert 3.0.26121 at `ed8dc8a`. Code: `crates/filters/src/spectrum/{threshold,mz_window,mz_shift,mz_present}.rs`.

## Measured output differences

None caused by these filters. 104 parity cells were run (2026-12-16) with the mzML reader from
`clone/s1-mzml-read` registered in a scratch build:

- 48 cells from the `filters` cellset (`filter-threshold`, `filter-mzWindow`, `filter-mzPresent`,
  `filter-mzShift` on all 12 pwiz-corpus mzML fixtures);
- 56 cells covering the other argument forms (below) on 4 fixtures (Thermo BSA-FT-HCD, Thermo LTQ Velos,
  Bruker PASEF 6 frames, Waters MSe short).

Every spectrum, chromatogram and metadata list matched at tier A, and the image's `msdiff` agreed. The one
difference in every cell is the reader's own `sourceFile/@location` for the input mzML
(`file:////home/...` against the oracle's `file:///Z:\in`). That belongs to the mzML reader or the
composition root, not to these filters. The 12 error cells exit with the oracle's code and print the
oracle's message.

Argument-form cells (not in the shared manifest; proposed to the coordinator):

```toml
[cellset.filters-s3f1]
cells = [
  { id = "f1-threshold-cat-least", kind = "filter", args = ["--filter", "threshold count-after-ties 5 least-intense 2-"] },
  { id = "f1-threshold-absolute", kind = "filter", args = ["--filter", "threshold absolute 1000 most-intense"] },
  { id = "f1-threshold-bpi", kind = "filter", args = ["--filter", "threshold bpi-relative 0.1 most-intense"] },
  { id = "f1-threshold-tic-least", kind = "filter", args = ["--filter", "threshold tic-relative 0.01 least-intense"] },
  { id = "f1-threshold-ticcut-ms1", kind = "filter", args = ["--filter", "threshold tic-cutoff 0.9 most-intense 1"] },
  { id = "f1-threshold-bad-type", kind = "filter", args = ["--filter", "threshold bogus 5 most-intense"] },
  { id = "f1-mzWindow-narrow", kind = "filter", args = ["--filter", "mzWindow [400.5,401]"] },
  { id = "f1-mzWindow-bad", kind = "filter", args = ["--filter", "mzWindow 400"] },
  { id = "f1-mzShift-da-ms2", kind = "filter", args = ["--filter", "mzShift -1Da msLevels=2"] },
  { id = "f1-mzShift-ppm-ms1", kind = "filter", args = ["--filter", "mzShift 5 ppm msLevels=1"] },
  { id = "f1-mzShift-bad-units", kind = "filter", args = ["--filter", "mzShift 10furlongs"] },
  { id = "f1-mzPresent-exclude", kind = "filter", args = ["--filter", "mzPresent [445.12,500] type=absolute threshold=100 mode=exclude"] },
  { id = "f1-mzPresent-ticcut", kind = "filter", args = ["--filter", "mzPresent [200,300.5] mzTol=20 ppm type=tic-cutoff threshold=0.5 orientation=least-intense"] },
  { id = "f1-mzPresent-bad-type", kind = "filter", args = ["--filter", "mzPresent [100] type=bogus"] },
]
```

## Arrays with a further value per peak

`threshold` keeps the ion mobility (or any other value per peak) of each peak that stays. msconvert 3.0.26121
does not: pwiz's `setXYPlusPairs` increments the value instead of the pointer, so the array holds the last kept
value plus 1 and then zeros (Hela_QC_PASEF first-6-frames, `--combineIonMobilitySpectra`, `threshold count 5
most-intense`: 2.3951, 0, 0, 0, 0). The m/z and intensity arrays are msconvert's.

## pwiz behaviour reproduced on purpose

- Ties in intensity (and in m/z for the final re-sort and for `mzWindow`'s co-sort) are ordered by MSVC
  `std::sort` (`msvc_sort`), as in the Windows oracle.
- `mzShift` shifts every cvParam with m/z units on the spectrum, its scans, and its precursors, including
  the isolation window offsets. It does not shift scan windows, although its help text says it does.
- `mzWindow` drops arrays whose length differs from the m/z array's, puts the m/z array first, and records
  no processing method. The new arrays carry no array-level data processing.

## Fail-closed deviations (pwiz behaviour undefined)

Each of these inputs crashes pwiz or has undefined behaviour. The port returns a runtime error instead, so
only the current file fails.

- `threshold count N` when `defaultArrayLength` exceeds N but the arrays hold N or fewer points, or N < 0:
  pwiz indexes past the end of the array.
- A spectrum without an m/z or intensity array (`threshold`), or without an m/z array (`mzShift` at a
  shifted MS level, `mzWindow` with binary data): pwiz dereferences a null pointer.
- `mzWindow [low,high]` with low > high and data points between high and low: pwiz resizes to a wrapped
  `size_t`. When no point lies between the bounds, the output is empty, as in pwiz.

## Not observable on file input

pwiz's `mzPresent` thresholds a shallow copy of the spectrum, and `mzWindow` co-sorts the inner spectrum's
arrays in place. With an in-memory inner list (pwiz unit tests), that edits the shared arrays. Here the
copies are copy-on-write and the inner list is never modified. File-backed lists re-read each spectrum, so
msconvert output is the same.
