# Changelog

All notable changes to rawbridge-waters (formerly sage-plus-waters) are recorded here. Versions follow semantic versioning.

## [Unreleased]

## [0.1.0] - 2026-12-30

### Changed

- `WatersRawDataset` has the methods every rawbridge reader has: `open`, `info` (a `RunInfo`: instrument, serial
  number, start time, software, acquisition type), `len`, `is_empty` and `warnings`. The native calls stay
  (`read_spectrum`, `find_spectrum`, `read_trace`), with `runs` and `traces` listing what they take.
  The imaging traits `Dataset` and `FormatReader`, their other methods and the re-exported core are gone. So is
  `set_lock_mass`; msconvert's lock mass correction is in the `rawbridge` crate.

### Fixed

- Drift bins: points stored with intensity 0 are left out, and a drift-summed intensity above 2^21 may be rounded to 21
  significant bits; such scans were refused. New: `drift::sum_bins`, `drift::is_stored_sum`.
- `.STS` fields `SetMass` and `CollisionEnergy` (files of 2001) are the Set Mass and the Collision Energy; such a DDA
  run was refused. New: `StatsLayout::collision_energy_field`, `StatsLayout::named_field`.
- 8-byte values: the flag below the 24-bit mass is no longer part of the mass.
- Values that decide m/z, intensity or precursor no longer fall back to a default when they are missing or
  unexpected; opening the directory (or reading the scan) is an unsupported-feature error: a calibration
  line that cannot be applied or is missing for a TOF function, mixed index flags, an index that does not
  step through the data, unreadable sidecars or scan statistics, a TOF MS/MS function without Set Mass,
  value bits of unknown meaning. Scan statistics are checked for MS/MS functions and function 2 only.
- Functions of a type without mass spectra (neutral loss, voltage scans and others) are not listed as spectra; opening
  such a run is no error. A lock-spray reference function without a known calibration is left out, an
  unreadable `_extern.inf` is not used; `WatersRawDataset::warnings` tells.
- Quadrupole "MS2" functions (type 11) are MS2 with the function's set mass, not MS1.

- `_CHROMS.INF`: the analog channel count is the number of records that tile the file after
  the header, not the u16 at byte 2. QC_LCMS2-2_23_268-1-1.raw (pwiz test data) has 1 there
  and four records, so channels 2-4 were named `CHRO002`-`CHRO004` with no unit. A table whose
  records do not tile the file is ignored.

### Added

- `WatersRawDataset::left_out_references`: number and scan count of the lock-spray reference functions left out for
  want of a known calibration.
- `WatersRawDataset::raw_points(function, scan) -> Result<RawPoints>`: one scan's points in
  storage order (stored mass, calibrated m/z, intensity, 12-byte point flags), for callers that
  apply their own lock-mass correction. `WatersRawDataset` and `RawPoints` are now documented.

- Fork of OpenReadout v0.5.0 (`f529b57`): `openreadout-waters`, with the parts of `openreadout-core`
  it uses as the crate `rawbridge-core`, re-exported as `rawbridge_waters::openreadout_core`.
