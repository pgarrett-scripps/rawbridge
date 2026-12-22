# Changelog

All notable changes to rawbridge-waters (formerly sage-plus-waters) are recorded here. Versions follow semantic versioning.

## [0.1.0] - 2026-12-22

### Fixed

- Values that decide m/z, intensity or precursor no longer fall back to a default when they are missing or
  unexpected; opening the directory (or reading the scan) is an unsupported-feature error: a calibration
  line that cannot be applied or is missing for a TOF function, mixed index flags, an index that does not
  step through the data, unreadable sidecars or scan statistics, a TOF MS/MS function without Set Mass,
  a function type without a known MS level, value bits of unknown meaning.
- Quadrupole "MS2" functions (type 11) are MS2 with the function's set mass, not MS1.

- `_CHROMS.INF`: the analog channel count is the number of records that tile the file after
  the header, not the u16 at byte 2. QC_LCMS2-2_23_268-1-1.raw (pwiz test data) has 1 there
  and four records, so channels 2-4 were named `CHRO002`-`CHRO004` with no unit. A table whose
  records do not tile the file is ignored.

### Added

- `WatersRawDataset::raw_points(function, scan) -> Result<RawPoints>`: one scan's points in
  storage order (stored mass, calibrated m/z, intensity, 12-byte point flags), for callers that
  apply their own lock-mass correction. `WatersRawDataset` and `RawPoints` are now documented.

- Fork of OpenReadout v0.5.0 (`f529b57`): `openreadout-waters` as `sage-plus-waters`, with the
  parts of `openreadout-core` it uses vendored as `sage_plus_waters::openreadout_core`.
