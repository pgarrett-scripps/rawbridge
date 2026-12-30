# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

- Each sample of a file with several methods is described by its own (`SampleTable`), as msconvert does. All
  were described by the first, so a product ion sample could be read as MS1 (MTBLS15115: 7 samples, 7 methods). A
  sample whose method the file does not name is refused, with a warning. `open_method` now only chooses the
  method that `vendor_metadata` describes.
- Product ion scans of a quadrupole (scan type 6) are read, with the precursor m/z the method fixes. They
  were left out with a warning.
- The scans of a method of several periods belong to the experiments of their own period, numbered through all
  periods, as msconvert writes them. Every scan was given to an experiment of the first period, with its scan
  type, polarity and fixed m/z (MTBLS143 SGP: 30 experiments in three periods, all read as experiment 1). When
  the file does not say which scans belong to each period, no spectrum is listed, with a warning.
- `precursor_mz` of a SWATH scan is the centre of its isolation window, which `isolation_window_mz` now
  gives. It was the m/z in the experiment's header, which is not the centre (MTBLS851: 69.015 for 65 to 90). A
  window table that cannot be used leaves it out, with a warning.
- The m/z in the header of a data-dependent experiment is no longer given as the precursor of a run without
  precursor table: it is a placeholder. `extra["data_independent"]` is only on SWATH scans; scans of a fixed
  precursor had it too.
- A precursor ion scan has no `precursor_mz`: the m/z it holds fixed is that of the product, and stays in
  `extra` as `product_mz`. The product was reported as the precursor.
- A charge table (`DDERealTimeDataEx`) that is cut short keeps the charges of its whole records; one missing byte
  removed every charge of the run. `warnings` says how many scans lack their charge, and the same for a cut
  precursor table (`DDERealTimeData`) and for scheduled windows that are fewer than the transitions.
- Each scheduled MRM experiment is read with its own windows. Every experiment was read with those of the
  first, so values of the others were left out (MTBLS14720 e11.wiff).
- The samples after one whose last cycle is incomplete are read. The left-out scans were not counted when
  the next sample's data were looked for in the `.wiff.scan`, so every spectrum of the later samples was refused.

## [0.1.0] - 2026-12-28

- `SciexDataset` has the methods every rawbridge reader has: `open`, `info` (a `RunInfo`: instrument, serial
  number, start time, software, acquisition type), `len`, `is_empty` and `warnings`. The native calls stay
  (`read_spectrum`, `find_spectrum`, `read_trace`), with `runs` and `traces` listing what they take.
  The imaging traits `Dataset` and `FormatReader`, their other methods and the re-exported core are gone.
- Forked from OpenReadout v0.5.0 (f529b57): `openreadout-sciex`, with the `openreadout-core` modules it needs as the crate `rawbridge-core`.
- An unscheduled MRM experiment in the `MassRangeEx` layout reports each transition's 4th value as the `dwell_ms` parameter, not as `expected_rt_min`: it is the dwell time (PressureTrace1.wiff: 33 transitions x (20 ms + 5 ms pause) = the measured 0.825 s cycle). Scheduled experiments are unchanged. The older `MassRange` layout keeps upstream's `dwell_ms` reading, which the cycle time also confirms (Enolase_repeats: 6 x (100 + 5) ms = 0.630 s); ProteoWizard reports that value as a target time.
- Every sample of a multi-sample `.wiff` has its acquisition start (`started_at`, `acquired_at`), read from its own `SampleTable` record and written with the UTC offset found from sample 1; upstream set it for sample 1 only.
- Public fixture tests (`tests/public_fixtures.rs`) on two ProteoWizard SCIEX acquisitions, fetched and SHA-256 checked by `scripts/fetch_public_fixtures.py`.
- Ion-trap (grid) scans with several segments: a segment holds the steps to the next segment's start, not to its own end. Points of enhanced product ion scans past an overlap (99.96-280 then 275.04-1000) had a wrong m/z. Scans whose segments are not in ascending order are refused.
- Enhanced product ion scans after an enhanced resolution scan take their precursor and charge from the right `DDERealTimeData` slot: the enhanced resolution scan has the first one of each cycle.
- `tof_calibration` returns the file-level calibration where `TOFCalibrationData` says to use it (a flag in its head or in the scan's record, a record past the count or without a positive slope), as ProteoWizard does; it returned the scan's own one, or none.
